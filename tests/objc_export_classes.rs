//! M03 Phase 1 + Phase 2: Objective-C classes defined in Tsuzuri (`extern class export`,
//! `extern protocol`, `with`, `override`, `optional`, `Name.Super.m`, `ObjC.set_state`, and
//! struct-by-value IMPs).
//!
//! Expected IR shapes and `@encode` strings are written by hand from Clang 21's output for
//! `arm64-apple-macosx12.0 -fobjc-arc -fno-objc-msgsend-selector-stubs -S -emit-llvm`.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use tsuzuri::check::CheckedModule;
use tsuzuri::diagnostic::{Diagnostic, DiagnosticKind};
use tsuzuri::parser::parse;
use tsuzuri::syntax::SourceKind;
use tsuzuri::target::{Platform, PlatformScope, Triple};
use tsuzuri::{analyze, analyze_modules, formatter, llvm};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_tsuzuri")
}

fn temp_project(label: &str, files: &[(&str, &str)]) -> PathBuf {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let root = std::env::temp_dir().join(format!(
        "tsuzuri-m03-{label}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&root).unwrap();
    for (path, text) in files {
        let full = root.join(path);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(full, text).unwrap();
    }
    root
}

fn accepts(source: &str) -> CheckedModule {
    analyze(source).unwrap_or_else(|e| panic!("{source}\n{}: {}", e.code, e.message))
}

fn check_err(source: &str) -> Diagnostic {
    analyze(source).expect_err(source)
}

fn rejects(source: &str, kind: DiagnosticKind) {
    let error = check_err(source);
    assert_eq!(
        error.kind,
        Some(kind.id()),
        "{source}\n{}: {}",
        error.code,
        error.message
    );
    assert_eq!(error.code, kind.code(), "{source}");
}

fn apple(module: &CheckedModule, entry: llvm::Entry) -> String {
    let _guard = PlatformScope::enter(Platform::new(Some(Triple::Aarch64AppleDarwin)));
    let ir = llvm::emit(module, entry).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    assert_eq!(ir, llvm::emit(module, entry).unwrap());
    assert!(
        llvm::duplicate_declarations(&ir).is_empty(),
        "{:?}",
        llvm::duplicate_declarations(&ir)
    );
    ir
}

fn body<'a>(ir: &'a str, name: &str) -> Vec<&'a str> {
    let mut lines = ir.lines().skip_while(|line| {
        !(line.starts_with("define ") && line.contains(name) && line.ends_with('{'))
    });
    assert!(lines.next().is_some(), "no definition of {name}\n{ir}");
    lines.take_while(|line| *line != "}").collect()
}

fn at(lines: &[&str], needle: &str) -> usize {
    lines
        .iter()
        .position(|line| line.contains(needle))
        .unwrap_or_else(|| panic!("no line with {needle}\n{}", lines.join("\n")))
}

const BASE: &str = "\
@trusted
extern class NSObject : ObjC.Object {
    class \"new\" new_ :: unit -> Self
    \"hash\" hash :: unit -> i64u
    \"isEqual:\" is_equal :: Maybe<ref ObjC.Object> -> bool
}
";

#[test]
fn parses_and_formats_export_classes_and_protocols_idempotently() {
    let src = format!(
        "{BASE}\
@trusted
extern \"TzCounting\" protocol Counting {{
    \"countBy:\" count_by :: i64 -> i64
    optional \"resetCount\" reset_count :: unit -> unit
}}

@trusted
extern \"TzSubCounting\" protocol SubCounting : Counting {{
    \"total\" total :: unit -> i64
}}

@trusted
extern \"TzCounter\" class export sync TzCounter : NSObject with SubCounting {{
    override \"isEqual:\" is_equal :: Maybe<ref ObjC.Object> -> bool = on_is_equal
    \"countBy:\" count_by :: i64 -> i64 = on_count_by
    \"total\" total :: unit -> i64 = on_total
}}

def on_is_equal :: ref TzCounter -> i64 -> Maybe<ref ObjC.Object> -> bool = \\self _tok other ->
    TzCounter.Super.is_equal self other

def on_count_by :: ref TzCounter -> i64 -> i64 -> i64 = \\_self _tok delta -> delta
def on_total :: ref TzCounter -> i64 -> i64 = \\_self _tok -> 0

def use_contextual_names :: unit -> i64 = \\() ->
    let override = 10
    let optional = 20
    let protocol = 12
    override + optional + protocol
"
    );
    let _ = accepts(&src);
    let formatted = formatter::format_source("Main.tz", &src, SourceKind::Code)
        .unwrap()
        .formatted;
    assert_eq!(
        formatted,
        formatter::format_source("Main.tz", &formatted, SourceKind::Code)
            .unwrap()
            .formatted
    );
    let _ = accepts(&formatted);

    // Existing export-on-extern function diagnostics stay unchanged.
    let err = parse("extern \"foo\" export def f :: unit -> unit").unwrap_err();
    assert_eq!(
        err.kind,
        Some(DiagnosticKind::ExportOnExternDeclaration.id())
    );
    let err = parse("export extern \"foo\" def f :: unit -> unit").unwrap_err();
    assert_eq!(
        err.kind,
        Some(DiagnosticKind::ExportOnExternDeclaration.id())
    );
}

#[test]
fn rejects_syntax_and_modifier_placement_errors() {
    rejects(
        &format!(
            "{BASE}\n@trusted\nextern class export Bad : NSObject {{\n    \"ping\" ping :: unit -> unit\n}}\n"
        ),
        DiagnosticKind::ObjcExportMemberWithoutImpl,
    );
    rejects(
        &format!(
            "{BASE}\n@trusted\nextern class Plain : NSObject {{\n    override \"hash\" hash :: unit -> i64u\n}}\n"
        ),
        DiagnosticKind::MisplacedOverride,
    );
    rejects(
        &format!(
            "{BASE}\n@trusted\nextern class Plain : NSObject {{\n    optional \"ping\" ping :: unit -> unit\n}}\n"
        ),
        DiagnosticKind::MisplacedOptional,
    );
    rejects(
        "@trusted\nextern protocol P = i64\n",
        DiagnosticKind::ExternProtocolSyntax,
    );
    rejects(
        &format!(
            "{BASE}\n@trusted\nextern class export Bad : NSObject {{\n    @returns_retained\n    \"make\" make :: unit -> NSObject = on_make\n}}\ndef on_make :: ref Bad -> i64 -> NSObject = \\_s _t -> Bad.new_ ()\n"
        ),
        DiagnosticKind::MisplacedReturnsRetainedAttribute,
    );
}

#[test]
fn rejects_member_override_protocol_and_super_type_errors() {
    // Missing `override` when base declares same selector.
    rejects(
        &format!(
            "{BASE}\n@trusted\nextern class export C : NSObject {{\n    \"hash\" hash :: unit -> i64u = on_hash\n}}\ndef on_hash :: ref C -> i64 -> i64u = \\_s _t -> 0i64u\n"
        ),
        DiagnosticKind::ObjcMissingOverride,
    );
    // `override` when base has no such selector.
    rejects(
        &format!(
            "{BASE}\n@trusted\nextern class export C : NSObject {{\n    override \"nope\" nope :: unit -> i64 = on_nope\n}}\ndef on_nope :: ref C -> i64 -> i64 = \\_s _t -> 0\n"
        ),
        DiagnosticKind::ObjcOverrideWithoutBase,
    );
    // `override` signature mismatch.
    rejects(
        &format!(
            "{BASE}\n@trusted\nextern class export C : NSObject {{\n    override \"hash\" hash :: unit -> i64 = on_hash\n}}\ndef on_hash :: ref C -> i64 -> i64 = \\_s _t -> 0\n"
        ),
        DiagnosticKind::ObjcOverrideMismatch,
    );
    // Class method on exported class is unsupported.
    rejects(
        &format!(
            "{BASE}\n@trusted\nextern class export C : NSObject {{\n    class \"shared\" shared :: unit -> i64 = on_shared\n}}\ndef on_shared :: ref C -> i64 -> i64 = \\_s _t -> 0\n"
        ),
        DiagnosticKind::ObjcExportClassMethodUnsupported,
    );
    // Method family (`init*`, `copy*`, `mutableCopy*`, `new*`) and `dealloc` are unsupported.
    for (sel, name) in [
        ("init", "init_"),
        ("copyWithZone:", "copy_z"),
        ("dealloc", "dealloc_"),
    ] {
        let sig = if sel.ends_with(':') {
            "i64 -> unit"
        } else if sel == "init" {
            "unit -> C"
        } else {
            "unit -> unit"
        };
        let impl_sig = if sel.ends_with(':') {
            "ref C -> i64 -> i64 -> unit = \\_s _t _z -> ()"
        } else if sel == "init" {
            "ref C -> i64 -> C = \\_s _t -> C.new_ ()"
        } else {
            "ref C -> i64 -> unit = \\_s _t -> ()"
        };
        rejects(
            &format!(
                "{BASE}\n@trusted\nextern class export C : NSObject {{\n    \"{sel}\" {name} :: {sig} = imp\n}}\ndef imp :: {impl_sig}\n"
            ),
            DiagnosticKind::ObjcExportFamilyUnsupported,
        );
    }
    // Reserved member name `Super`.
    rejects(
        &format!(
            "{BASE}\n@trusted\nextern class export C : NSObject {{\n    \"superVal\" Super :: unit -> i64 = imp\n}}\ndef imp :: ref C -> i64 -> i64 = \\_s _t -> 0\n"
        ),
        DiagnosticKind::ObjcMemberReserved,
    );
    // `ObjC.Object` (`id`) is not a concrete runtime superclass for `extern class export` (allocating
    // a root class without `NSObject`'s `isa` ivar would place `tz_state` at offset 0).
    rejects(
        "@trusted\nextern class export TzRoot : ObjC.Object\n",
        DiagnosticKind::ObjcClassBaseNotClass,
    );
    // Duplicate runtime name across two exported classes.
    rejects(
        &format!(
            "{BASE}\n@trusted\nextern \"SameRt\" class export A : NSObject\n@trusted\nextern \"SameRt\" class export B : NSObject\n"
        ),
        DiagnosticKind::DuplicateObjcRuntimeName,
    );
    // Duplicate selector within one exported class.
    rejects(
        &format!(
            "{BASE}\n@trusted\nextern class export C : NSObject {{\n    \"ping\" ping_a :: unit -> i64 = imp\n    \"ping\" ping_b :: unit -> i64 = imp\n}}\ndef imp :: ref C -> i64 -> i64 = \\_s _t -> 0\n"
        ),
        DiagnosticKind::DuplicateObjcSelector,
    );
    // Wrong implementation function type (`objc_impl_type`).
    rejects(
        &format!(
            "{BASE}\n@trusted\nextern class export C : NSObject {{\n    \"ping\" ping :: unit -> i64 = imp\n}}\ndef imp :: ref C -> i64 = \\_s -> 0\n"
        ),
        DiagnosticKind::ObjcImplType,
    );
    // Owned object parameter in IMP (`objc_impl_type`).
    rejects(
        &format!(
            "{BASE}\n@trusted\nextern class export C : NSObject {{\n    \"take:\" take :: NSObject -> unit = imp\n}}\ndef imp :: ref C -> i64 -> NSObject -> unit = \\_s _t _o -> ()\n"
        ),
        DiagnosticKind::ObjcImplType,
    );
    // Generic function bound as `= impl` (`fnptr_argument` / static callback rule).
    rejects(
        &format!(
            "{BASE}\n@trusted\nextern class export C : NSObject {{\n    \"id:\" ident :: i64 -> i64 = poly\n}}\ndef poly :: 'a -> 'b -> 'c -> 'c = \\_a _b x -> x\n"
        ),
        DiagnosticKind::FnptrArgument,
    );
    // Protocol cycle, non-protocol in `with`, missing required member, mismatched member, calling optional.
    rejects(
        "@trusted\nextern protocol A : B\n@trusted\nextern protocol B : A\n",
        DiagnosticKind::ObjcProtocolBaseCycle,
    );
    rejects(
        &format!("{BASE}\n@trusted\nextern class export C : NSObject with NSObject\n"),
        DiagnosticKind::ObjcProtocolNotProtocol,
    );
    rejects(
        &format!(
            "{BASE}\n@trusted\nextern protocol P {{\n    \"need\" need :: unit -> i64\n}}\n@trusted\nextern class export C : NSObject with P\n"
        ),
        DiagnosticKind::ObjcProtocolMemberMissing,
    );
    rejects(
        &format!(
            "{BASE}\n@trusted\nextern protocol P {{\n    \"need\" need :: unit -> i64\n}}\n@trusted\nextern class export C : NSObject with P {{\n    \"need\" need :: unit -> bool = imp\n}}\ndef imp :: ref C -> i64 -> bool = \\_s _t -> true\n"
        ),
        DiagnosticKind::ObjcProtocolMemberMismatch,
    );
    rejects(
        "@trusted\nextern protocol P {\n    optional \"maybeDo\" maybe_do :: unit -> unit\n}\ndef call_opt :: ref P -> unit = \\p -> P.maybe_do p\n",
        DiagnosticKind::ObjcOptionalMemberCalled,
    );
    // `ObjC.upcast` to non-conforming protocol (`objc_not_conforming`) and `ObjC.downcast` to protocol (`objc_target_not_class`).
    rejects(
        &format!(
            "{BASE}\n@trusted\nextern protocol P\ndef bad_up :: ref NSObject -> ref P = \\o -> ObjC.upcast o\n"
        ),
        DiagnosticKind::ObjcNotConforming,
    );
    rejects(
        &format!(
            "{BASE}\n@trusted\nextern protocol P\ndef bad_down :: ref NSObject -> Maybe<P> = \\o -> ObjC.downcast o\n"
        ),
        DiagnosticKind::ObjcTargetNotClass,
    );
    // `Name.Super` outside exported impl and for unknown base member.
    rejects(
        &format!(
            "{BASE}\n@trusted\nextern class export C : NSObject {{\n    override \"hash\" hash :: unit -> i64u = imp\n}}\ndef imp :: ref C -> i64 -> i64u = \\_s _t -> 0i64u\ndef outside :: ref C -> i64u = \\c -> C.Super.hash c\n"
        ),
        DiagnosticKind::ObjcSuperOutsideExportClass,
    );
    rejects(
        &format!(
            "{BASE}\n@trusted\nextern class export C : NSObject {{\n    \"ownOnly\" own_only :: unit -> i64 = imp\n}}\ndef imp :: ref C -> i64 -> i64 = \\s _t -> C.Super.own_only s\n"
        ),
        DiagnosticKind::ObjcSuperUnknownMember,
    );
    // `ObjC.set_state` on non-export class (`objc_state_target_not_export_class`).
    rejects(
        &format!("{BASE}\ndef bad_state :: ref NSObject -> unit = \\o -> ObjC.set_state 1 o\n"),
        DiagnosticKind::ObjcStateTargetNotExportClass,
    );
}

/// G63: a plain `extern class` that writes `with P` declares, on itself or a superclass, every
/// required member of `P` and of its base protocols, with the protocol's types.
#[test]
fn plain_extern_classes_check_protocol_conformance() {
    const Q: &str = "extern protocol Q {\n    \"q\" q :: unit -> i64\n}\n";
    // The ticket's two classes: the upcast to `Q` must not hide the missing member.
    let missing = check_err(&format!(
        "{BASE}{Q}extern class Thing : NSObject with Q\ndef f :: ref Thing -> unit = \\t ->\n    let _ = Q.q (ObjC.upcast t)\n    ()\n"
    ));
    assert_eq!(
        missing.kind,
        Some(DiagnosticKind::ObjcProtocolMemberMissing.id()),
        "{}",
        missing.message
    );
    assert_eq!(missing.code, "E1008");
    assert!(
        missing.message.contains("extern class 'Main.Thing'")
            && missing.message.contains("selector 'q'"),
        "{}",
        missing.message
    );
    let mismatch = check_err(&format!(
        "{BASE}{Q}extern class Thing2 : NSObject with Q {{\n    \"q\" q :: unit -> i32\n}}\n"
    ));
    assert_eq!(
        mismatch.kind,
        Some(DiagnosticKind::ObjcProtocolMemberMismatch.id()),
        "{}",
        mismatch.message
    );
    assert_eq!(mismatch.code, "E1003");
    assert!(
        mismatch.message.contains("'unit -> i32'") && mismatch.message.contains("'unit -> i64'"),
        "{}",
        mismatch.message
    );
    // A required member of a base protocol is required too.
    rejects(
        &format!(
            "{BASE}{Q}extern protocol R : Q {{\n    \"r\" r :: unit -> bool\n}}\nextern class T : NSObject with R {{\n    \"r\" r :: unit -> bool\n}}\n"
        ),
        DiagnosticKind::ObjcProtocolMemberMissing,
    );
    // A superclass member of the wrong type does not satisfy the protocol.
    rejects(
        &format!(
            "{BASE}{Q}extern class Base : NSObject {{\n    \"q\" q :: unit -> bool\n}}\nextern class T : Base with Q\n"
        ),
        DiagnosticKind::ObjcProtocolMemberMismatch,
    );
    // An instance member does not satisfy a required class method.
    rejects(
        &format!(
            "{BASE}extern protocol M {{\n    class \"make\" make :: unit -> Self\n}}\nextern class T : NSObject with M {{\n    \"make\" make :: unit -> T\n}}\n"
        ),
        DiagnosticKind::ObjcProtocolMemberMissing,
    );
    // A category is a namespace of its own; its members do not satisfy the class's protocols.
    rejects(
        &format!(
            "{BASE}{Q}extern class T : NSObject with Q\nextern category Extra : T {{\n    \"q\" q :: unit -> i64\n}}\n"
        ),
        DiagnosticKind::ObjcProtocolMemberMissing,
    );
    // Accepted: members on the class, on a superclass (`NSObject.hash`), through base protocols,
    // a class method returning `Self`, and optional members left out.
    accepts(&format!(
        "{BASE}{Q}extern protocol H {{\n    \"hash\" hash :: unit -> i64u\n    optional \"extra\" extra :: unit -> unit\n}}\nextern protocol R : Q, H {{\n    class \"make\" make :: unit -> Self\n}}\nextern class Base : NSObject {{\n    \"q\" q :: unit -> i64\n}}\nextern class T : Base with R {{\n    class \"make\" make :: unit -> Self\n}}\nextern class U : NSObject with Q, H {{\n    \"q\" q :: unit -> i64\n}}\ndef g :: ref T -> ref U -> i64 = \\t u -> Q.q (ObjC.upcast t) + Q.q (ObjC.upcast u)\n"
    ));
    // An exception boundary (M05) changes only how a call is lowered: a member declared with
    // `Result<R, ObjC.Exception>` implements the protocol's `R`, and the other way round.
    accepts(&format!(
        "{BASE}{Q}extern protocol V {{\n    \"v\" v :: unit -> Result<unit, ObjC.Exception>\n}}\nextern class T : NSObject with Q, V {{\n    \"q\" q :: unit -> Result<i64, ObjC.Exception>\n    \"v\" v :: unit -> unit\n}}\n"
    ));
    rejects(
        &format!(
            "{BASE}{Q}extern class T : NSObject with Q {{\n    \"q\" q :: unit -> Result<i32, ObjC.Exception>\n}}\n"
        ),
        DiagnosticKind::ObjcProtocolMemberMismatch,
    );
    // Nullability as Clang allows in an override: the class may return `T` for the protocol's
    // `Maybe<T>` and take `Maybe<ref T>` for its `ref T`, not the other way round.
    const N: &str = "extern protocol N {\n    \"d\" d :: unit -> Maybe<NSObject>\n    \"s:\" s :: ref NSObject -> unit\n}\n";
    accepts(&format!(
        "{BASE}{N}extern class T : NSObject with N {{\n    \"d\" d :: unit -> NSObject\n    \"s:\" s :: Maybe<ref NSObject> -> unit\n}}\n"
    ));
    for members in [
        "    \"d\" d :: unit -> NSString\n    \"s:\" s :: ref NSObject -> unit\n",
        "    \"d\" d :: unit -> Maybe<NSObject>\n    \"s:\" s :: ref NSString -> unit\n",
    ] {
        rejects(
            &format!(
                "{BASE}extern class NSString : NSObject\n{N}extern class T : NSObject with N {{\n{members}}}\n"
            ),
            DiagnosticKind::ObjcProtocolMemberMismatch,
        );
    }
    const W: &str = "extern protocol W {\n    \"d\" d :: unit -> NSObject\n    \"s:\" s :: Maybe<ref NSObject> -> unit\n}\n";
    for members in [
        "    \"d\" d :: unit -> Maybe<NSObject>\n    \"s:\" s :: Maybe<ref NSObject> -> unit\n",
        "    \"d\" d :: unit -> NSObject\n    \"s:\" s :: ref NSObject -> unit\n",
    ] {
        rejects(
            &format!("{BASE}{W}extern class T : NSObject with W {{\n{members}}}\n"),
            DiagnosticKind::ObjcProtocolMemberMismatch,
        );
    }
    // `Self` of a protocol in another module stands for a private class of this module, which
    // that module cannot name.
    const PROTO: &str = "extern protocol P {\n    \"value\" value :: unit -> Self\n}\n";
    let error = analyze_modules(&[
        (
            "Main.tz",
            "private extern class C : ObjC.Object with Proto.P {\n    \"value\" value :: unit -> i64\n}\n",
        ),
        ("Proto.tz", PROTO),
    ])
    .expect_err("a private class whose member is not `Self`");
    assert_eq!(
        error.kind,
        Some(DiagnosticKind::ObjcProtocolMemberMismatch.id()),
        "{}: {}",
        error.code,
        error.message
    );
    // (A private class whose member names the class is `E1022` by itself: G66.)
    analyze_modules(&[
        (
            "Main.tz",
            "extern class D : ObjC.Object with Proto.P {\n    \"value\" value :: unit -> Self\n}\n",
        ),
        ("Proto.tz", PROTO),
    ])
    .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
}

#[test]
fn emits_registration_imps_super_and_phase2_structs_matching_clang() {
    let src = format!(
        "{BASE}\
@c_layout
record CGPoint {{ x: f64, y: f64 }}

@c_layout
record CGSize {{ width: f64, height: f64 }}

@c_layout
record CGRect {{ origin: CGPoint, size: CGSize }}

@c_layout
record NSRange {{ location: i64u, length: i64u }}

@trusted
extern \"TzProto\" protocol Proto {{
    \"makePeer\" make_peer :: unit -> Maybe<NSObject>
}}

@trusted
extern \"TzBase\" class export Base : NSObject with Proto {{
    override \"isEqual:\" is_equal :: Maybe<ref ObjC.Object> -> bool = base_eq
    \"makePeer\" make_peer :: unit -> Maybe<NSObject> = base_peer
    \"intrinsicContentSize\" intrinsic_size :: unit -> CGSize = base_size
    \"selectedRange\" selected_range :: unit -> NSRange = base_range
    \"drawRect:\" draw_rect :: CGRect -> unit = base_draw
}}

@trusted
extern \"TzAlpha\" class export Alpha : Base {{
    override \"hash\" hash :: unit -> i64u = alpha_hash
}}

def base_eq :: ref Base -> i64 -> Maybe<ref ObjC.Object> -> bool = \\self _tok other ->
    Base.Super.is_equal self other

def base_peer :: ref Base -> i64 -> Maybe<NSObject> = \\_self _tok ->
    Maybe.Some (NSObject.new_ ())

def base_size :: ref Base -> i64 -> CGSize = \\_self _tok ->
    CGSize {{ width: 12.5, height: 40.0 }}

def base_range :: ref Base -> i64 -> NSRange = \\_self _tok ->
    NSRange {{ location: 7i64u, length: 3i64u }}

def base_draw :: ref Base -> i64 -> CGRect -> unit = \\_self _tok _rect -> ()

def alpha_hash :: ref Alpha -> i64 -> i64u = \\self _tok ->
    Alpha.Super.hash self + 1i64u

export def use_alpha :: i32 -> i64 = \\_ ->
    let a = Alpha.new_ ()
    ObjC.set_state 99 (ref a)
    let p: ref Proto = ObjC.upcast (ref a)
    let _ = Proto.make_peer p
    let back: Maybe<Alpha> = ObjC.downcast p
    match back with
    | Maybe.Some x -> Alpha.hash (ref x) as i64
    | Maybe.None -> 0
"
    );
    let module = accepts(&src);
    let ir = apple(&module, llvm::Entry::Library);

    // Exactly one global_ctors entry for `@tz.objc.register_classes`.
    assert_eq!(ir.matches("@llvm.global_ctors").count(), 1, "{ir}");
    assert!(
        ir.contains(
            "@llvm.global_ctors = appending global [1 x { i32, ptr, ptr }] [{ i32, ptr, ptr } { i32 65535, ptr @tz.objc.register_classes, ptr null }]"
        ),
        "{ir}"
    );

    // Topological registration order: `TzBase` (root) MUST register before `TzAlpha` (derived),
    // even though `"TzAlpha" < "TzBase"` alphabetically!
    let ctor = body(&ir, "@tz.objc.register_classes");
    let reg_base = at(&ctor, "@tz.objc.name.TzBase");
    let reg_alpha = at(&ctor, "@tz.objc.name.TzAlpha");
    assert!(reg_base < reg_alpha, "{ctor:#?}");
    // Only the root exported class `TzBase` adds the `tz_state` ivar; `TzAlpha` copies its offset.
    assert_eq!(
        ctor.iter()
            .filter(|line| line.contains("@class_addIvar("))
            .count(),
        1,
        "{ctor:#?}"
    );

    // `@encode` strings match Clang 21 arm64 byte-for-byte.
    assert!(ir.contains("c\"B24@0:8@16\\00\""), "{ir}");
    assert!(ir.contains("c\"@16@0:8\\00\""), "{ir}");
    assert!(ir.contains("c\"{CGSize=dd}16@0:8\\00\""), "{ir}");
    assert!(ir.contains("c\"{NSRange=QQ}16@0:8\\00\""), "{ir}");
    assert!(
        ir.contains("c\"v48@0:8{CGRect={CGPoint=dd}{CGSize=dd}}16\\00\""),
        "{ir}"
    );

    // Object-returning IMP calls `@objc_autoreleaseReturnValue` before returning (+0 Cocoa rule).
    let peer_imp = body(&ir, "@tz.callback.objc-imp.TzBase.make_peer");
    assert!(
        peer_imp
            .iter()
            .any(|line| line.contains("call ptr @objc_autoreleaseReturnValue(")),
        "{peer_imp:#?}"
    );

    // Phase 2 ABI shapes match Clang's reference (`{ double, double }`, `[2 x i64]`, `[4 x double]`).
    assert!(
        ir.contains("define internal { double, double } @tz.callback.objc-imp.TzBase.intrinsic_size(ptr %self, ptr %cmd)"),
        "{ir}"
    );
    assert!(
        ir.contains("define internal [2 x i64] @tz.callback.objc-imp.TzBase.selected_range(ptr %self, ptr %cmd)"),
        "{ir}"
    );
    assert!(
        ir.contains("define internal void @tz.callback.objc-imp.TzBase.draw_rect(ptr %self, ptr %cmd, [4 x double] %arg0)"),
        "{ir}"
    );

    // `Super` lowers to `{ ptr, ptr }` with `@tz.objc.class.<Self>` and `@objc_msgSendSuper2`.
    assert!(ir.contains("call i64 @objc_msgSendSuper2("), "{ir}");
    assert_eq!(
        ir.matches("declare ptr @objc_msgSendSuper2(").count(),
        1,
        "{ir}"
    );

    // Exported class references load `@tz.objc.class.TzAlpha`, NOT `OBJC_CLASS_$_TzAlpha`.
    assert!(!ir.contains("OBJC_CLASS_$_TzAlpha"), "{ir}");
    assert!(!ir.contains("OBJC_CLASS_$_TzBase"), "{ir}");
    assert!(ir.contains("load ptr, ptr @tz.objc.class.TzAlpha"), "{ir}");
}

#[test]
fn coexists_with_user_declared_libobjc_externs_and_gates_non_apple_targets() {
    let src = format!(
        "{BASE}\
@trusted
@count(4, none)
extern \"class_addMethod\" def raw_add_method :: i64 -> i64 -> i64 -> ref utf8string -> i8u

@trusted
extern \"TzCoexist\" class export C : NSObject {{
    \"ping\" ping :: unit -> i64 = on_ping
}}

def on_ping :: ref C -> i64 -> i64 = \\_s _t -> 7

def main :: unit -> i32 = \\() ->
    let c = C.new_ ()
    (C.ping (ref c) - 7) as i32
"
    );
    let module = accepts(&src);
    let ir = apple(&module, llvm::Entry::Console);
    assert_eq!(
        ir.matches("declare ").filter(|_| true).count(),
        ir.lines().filter(|l| l.starts_with("declare ")).count()
    );
    assert_eq!(
        ir.lines()
            .filter(|line| line.contains("@class_addMethod(") && line.starts_with("declare "))
            .count(),
        1,
        "{ir}"
    );
    // Console entry emits `@tz.main.done` check even without `FnPtr`.
    assert!(ir.contains("@tz.main.done = internal global i32 0"), "{ir}");

    let root = temp_project("gates", &[("Main.tz", &src)]);
    // `check` succeeds without knowing the target.
    let ok = Command::new(bin())
        .args(["check"])
        .arg(&root)
        .output()
        .unwrap();
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );

    // `wasm32` rejects with `abi_native_only`.
    let wasm_err = llvm::emit_target(&module, llvm::Entry::Library, true).unwrap_err();
    assert_eq!(wasm_err.kind, Some(DiagnosticKind::AbiNativeOnly.id()));

    // `linux` rejects with `abi_apple_only`.
    {
        let _guard = PlatformScope::enter(Platform::new(Some(Triple::X86_64LinuxGnu)));
        let linux_err = llvm::emit(&module, llvm::Entry::Library).unwrap_err();
        assert_eq!(linux_err.kind, Some(DiagnosticKind::AbiAppleOnly.id()));
    }

    // `--trap-mode return` rejects with `option_conflict` (`E2000`).
    let trap_ret = Command::new(bin())
        .args([
            "build",
            "--trap-mode",
            "return",
            "--target",
            "aarch64-apple-darwin",
            "--emit",
            "object",
            "--json",
            "-o",
        ])
        .arg(root.join("out.o"))
        .arg(&root)
        .output()
        .unwrap();
    assert!(!trap_ret.status.success());
    let trap_out = format!(
        "{}{}",
        String::from_utf8_lossy(&trap_ret.stdout),
        String::from_utf8_lossy(&trap_ret.stderr)
    );
    assert!(trap_out.contains("\"option_conflict\""), "{trap_out}");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn audit_capabilities_doc_api_diff_domain_and_main_thread() {
    let src = format!(
        "{BASE}\
@trusted
extern \"TzUiProto\" protocol UiProto {{
    \"refresh\" refresh :: unit -> i64
}}

@trusted
extern \"TzUiView\" class export main UiView : NSObject with UiProto {{
    \"refresh\" refresh :: unit -> i64 = on_refresh
}}

def on_refresh :: ref UiView -> i64 -> i64 = \\_self _tok -> 42

export def make_ui :: i32 -> i64 = \\_ ->
    let v = UiView.new_ ()
    UiView.refresh (ref v)
"
    );
    let module = accepts(&src);
    let ir = apple(&module, llvm::Entry::Library);

    // `@main` exported class IMP checks main thread on entry (`@tz.main_thread.check`).
    let imp = body(&ir, "@tz.callback.objc-imp.TzUiView.refresh");
    assert!(
        imp.iter()
            .any(|line| line.contains("call void @tz.main_thread.check()")),
        "{imp:#?}"
    );

    // `Domain.run` is rejected when an exported Objective-C class is present (`E2000`).
    let dom_src = format!(
        "{BASE}\
@trusted
extern \"TzDomView\" class export DomView : NSObject {{
    \"ping\" ping :: unit -> i64 = on_ping
}}
def on_ping :: ref DomView -> i64 -> i64 = \\_s _t -> 1
def main :: unit -> i32 = \\() ->
    match Domain.run (\\() -> 0) with
    | Result.Ok v -> v as i32
    | Result.Error _ -> 1
"
    );
    let dom_root = temp_project("dom", &[("Main.tz", &dom_src)]);
    let dom_res = Command::new(bin())
        .args([
            "build",
            "--emit",
            "object",
            "--target",
            "aarch64-apple-darwin",
            "--json",
            "-o",
        ])
        .arg(dom_root.join("dom.o"))
        .arg(&dom_root)
        .output()
        .unwrap();
    assert!(!dom_res.status.success());
    let dom_out = format!(
        "{}{}",
        String::from_utf8_lossy(&dom_res.stdout),
        String::from_utf8_lossy(&dom_res.stderr)
    );
    assert!(dom_out.contains("\"option_conflict\""), "{dom_out}");
    let _ = fs::remove_dir_all(&dom_root);

    // `audit`, `doc`, and `api-diff` succeed and surface `TzUiView` / `TzUiProto`.
    let root = temp_project(
        "tools",
        &[
            (
                "Tsuzuri.toml",
                "[package]\nname = \"uiprobe\"\nversion = \"0.1.0\"\nedition = \"2028\"\n",
            ),
            ("Main.tz", &src),
        ],
    );
    let audit = Command::new(bin())
        .args(["audit", "--json"])
        .arg(&root)
        .output()
        .unwrap();
    assert!(
        audit.status.success(),
        "{}",
        String::from_utf8_lossy(&audit.stderr)
    );
    let audit_json = String::from_utf8_lossy(&audit.stdout);
    assert!(audit_json.contains("\"TzUiView\""), "{audit_json}");

    let doc_out = root.join("docs");
    let doc = Command::new(bin())
        .args(["doc"])
        .arg(&root)
        .arg("-o")
        .arg(&doc_out)
        .output()
        .unwrap();
    assert!(
        doc.status.success(),
        "{}",
        String::from_utf8_lossy(&doc.stderr)
    );

    let v2 = temp_project(
        "tools-v2",
        &[
            (
                "Tsuzuri.toml",
                "[package]\nname = \"uiprobe\"\nversion = \"0.1.0\"\nedition = \"2028\"\n",
            ),
            (
                "Main.tz",
                &src.replace(
                    "\"refresh\" refresh :: unit -> i64",
                    "\"refresh2\" refresh :: unit -> i64",
                ),
            ),
        ],
    );
    let diff = Command::new(bin())
        .args(["api-diff", "--json"])
        .arg(&root)
        .arg(&v2)
        .output()
        .unwrap();
    assert!(
        !diff.status.success(),
        "changing selector should be detected as API diff"
    );
    let diff_out = String::from_utf8_lossy(&diff.stdout);
    assert!(diff_out.contains("UiView"), "{diff_out}");

    // Adding a required protocol member is breaking, while adding an `optional` protocol member is compatible.
    let proto_orig =
        "extern \"TzUiProto\" protocol UiProto {\n    \"refresh\" refresh :: unit -> i64\n}";
    assert!(src.contains(proto_orig));
    let v_req = temp_project(
        "tools-proto-req",
        &[
            (
                "Tsuzuri.toml",
                "[package]\nname = \"uiprobe\"\nversion = \"0.1.0\"\nedition = \"2028\"\n",
            ),
            (
                "Main.tz",
                &src.replace(
                    proto_orig,
                    "extern \"TzUiProto\" protocol UiProto {\n    \"refresh\" refresh :: unit -> i64\n    \"requiredExtra\" required_extra :: unit -> i64\n}",
                ),
            ),
        ],
    );
    let diff_req = Command::new(bin())
        .args(["api-diff", "--json"])
        .arg(&root)
        .arg(&v_req)
        .output()
        .unwrap();
    assert!(
        !diff_req.status.success(),
        "adding a required protocol selector must be breaking"
    );

    let v_opt = temp_project(
        "tools-proto-opt",
        &[
            (
                "Tsuzuri.toml",
                "[package]\nname = \"uiprobe\"\nversion = \"0.1.0\"\nedition = \"2028\"\n",
            ),
            (
                "Main.tz",
                &src.replace(
                    proto_orig,
                    "extern \"TzUiProto\" protocol UiProto {\n    \"refresh\" refresh :: unit -> i64\n    optional \"layoutHeight\" layout_height :: unit -> i64\n}",
                ),
            ),
        ],
    );
    let diff_opt = Command::new(bin())
        .args(["api-diff", "--json"])
        .arg(&root)
        .arg(&v_opt)
        .output()
        .unwrap();
    assert!(
        diff_opt.status.success(),
        "adding an optional protocol selector must be compatible: {}",
        String::from_utf8_lossy(&diff_opt.stdout)
    );

    // Reordering unchanged protocol selectors is compatible (not a layout/order break).
    let v_ord1 = temp_project(
        "tools-proto-ord1",
        &[
            (
                "Tsuzuri.toml",
                "[package]\nname = \"uiprobe\"\nversion = \"0.1.0\"\nedition = \"2028\"\n",
            ),
            (
                "Main.tz",
                &src.replace(
                    proto_orig,
                    "extern \"TzUiProto\" protocol UiProto {\n    \"refresh\" refresh :: unit -> i64\n    optional \"layoutHeight\" layout_height :: unit -> i64\n}",
                ),
            ),
        ],
    );
    let v_ord2 = temp_project(
        "tools-proto-ord2",
        &[
            (
                "Tsuzuri.toml",
                "[package]\nname = \"uiprobe\"\nversion = \"0.1.0\"\nedition = \"2028\"\n",
            ),
            (
                "Main.tz",
                &src.replace(
                    proto_orig,
                    "extern \"TzUiProto\" protocol UiProto {\n    optional \"layoutHeight\" layout_height :: unit -> i64\n    \"refresh\" refresh :: unit -> i64\n}",
                ),
            ),
        ],
    );
    let diff_ord = Command::new(bin())
        .args(["api-diff", "--json"])
        .arg(&v_ord1)
        .arg(&v_ord2)
        .output()
        .unwrap();
    assert!(
        diff_ord.status.success(),
        "reordering protocol selectors must be compatible: {}",
        String::from_utf8_lossy(&diff_ord.stdout)
    );
    let _ = fs::remove_dir_all(&v_ord1);
    let _ = fs::remove_dir_all(&v_ord2);

    // Private implementation functions (and their transitive private callees) on `extern class export`
    // are rooted in library and filtered-test emission as well as console executables.
    let reach_src = "\
@trusted
extern class NSObject : ObjC.Object
@trusted
extern class export TzLibView : NSObject {
    \"compute:\" compute :: i64 -> i64 = on_compute
}
private def secret_leaf :: i64 -> i64 = \\x -> x * 3 + 1
private def on_compute :: ref TzLibView -> i64 -> i64 -> i64 = \\_s _t x -> secret_leaf x
test \"unrelated\" =
    assert (1 + 1 == 2)
";
    let reach_mod = accepts(reach_src);
    {
        let _guard = PlatformScope::enter(Platform::new(Some(Triple::Aarch64AppleDarwin)));
        let lib_ir = llvm::emit(&reach_mod, llvm::Entry::Library).unwrap();
        assert!(
            lib_ir.contains("@tz.fn.Main.on_compute(")
                && lib_ir.contains("@tz.fn.Main.secret_leaf("),
            "{lib_ir}"
        );
        let test_ir = llvm::emit_test_runner(&reach_mod, &[0], false).unwrap();
        assert!(
            test_ir.contains("@tz.fn.Main.on_compute(")
                && test_ir.contains("@tz.fn.Main.secret_leaf("),
            "{test_ir}"
        );
    }

    // Capability policy without `ffi` denies an `extern class export`.
    let denied = temp_project(
        "cap-deny",
        &[
            (
                "Tsuzuri.toml",
                "[package]\nname = \"uiprobe\"\nversion = \"0.1.0\"\nedition = \"2028\"\n\n[capabilities]\nallow = []\n",
            ),
            ("Main.tz", &src),
        ],
    );
    let cap_res = Command::new(bin())
        .args(["check"])
        .arg(&denied)
        .output()
        .unwrap();
    assert!(!cap_res.status.success());

    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&v2);
    let _ = fs::remove_dir_all(&v_req);
    let _ = fs::remove_dir_all(&v_opt);
    let _ = fs::remove_dir_all(&denied);
}
