//! M05: the Objective-C exception boundary. A member of an `extern class` or `extern category`, or
//! an `extern def`, whose result is `Result<R, ObjC.Exception>` catches an Objective-C object that
//! the host throws during the call and returns it as `Error`. The call goes through a `noinline`
//! helper, the only function of the program with a personality; every other path is unchanged.
//!
//! The expected shapes are written by hand from the ticket and from clang's `@catch (id e)`
//! (`landingpad { ptr, i32 } catch ptr @OBJC_EHTYPE_id`, `objc_begin_catch`, a retain, then
//! `objc_end_catch`). `tests/objc_exceptions.mjs` throws and catches against libobjc on a Mac.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use tsuzuri::check::effects::{self, Effect, EffectSet};
use tsuzuri::check::{CheckedModule, Type, TypedExprKind};
use tsuzuri::diagnostic::{Diagnostic, DiagnosticKind};
use tsuzuri::target::{Platform, PlatformScope, Triple};
use tsuzuri::{analyze, llvm};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_tsuzuri")
}

fn temp_project(label: &str, files: &[(&str, &str)]) -> PathBuf {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let root = std::env::temp_dir().join(format!(
        "tsuzuri-m05-{label}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&root).unwrap();
    for (path, text) in files {
        fs::write(root.join(path), text).unwrap();
    }
    root
}

fn accepts(source: &str) -> CheckedModule {
    analyze(source).unwrap_or_else(|e| panic!("{source}\n{}: {}", e.code, e.message))
}

fn check_err(source: &str) -> Diagnostic {
    analyze(source).expect_err(source)
}

fn assert_kind(source: &str, kind: DiagnosticKind) -> Diagnostic {
    let error = check_err(source);
    assert_eq!(
        error.kind,
        Some(kind.id()),
        "{source}\n{}: {}",
        error.code,
        error.message
    );
    error
}

fn apple(module: &CheckedModule, entry: llvm::Entry) -> String {
    let _guard = PlatformScope::enter(Platform::new(Some(Triple::Aarch64AppleDarwin)));
    let ir = llvm::emit(module, entry).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    // The IR is deterministic and declares each symbol once.
    assert_eq!(ir, llvm::emit(module, entry).unwrap());
    assert!(
        llvm::duplicate_declarations(&ir).is_empty(),
        "{:?}",
        llvm::duplicate_declarations(&ir)
    );
    ir
}

/// The lines of the definition whose `define` line contains `name`, without the braces.
fn body<'a>(ir: &'a str, name: &str) -> Vec<&'a str> {
    let mut lines = ir.lines().skip_while(|line| {
        !(line.starts_with("define ") && line.contains(name) && line.ends_with('{'))
    });
    assert!(lines.next().is_some(), "no definition of {name}\n{ir}");
    lines.take_while(|line| *line != "}").collect()
}

/// The `define` lines of `ir` that carry a personality.
fn personalities(ir: &str) -> Vec<&str> {
    ir.lines()
        .filter(|line| line.starts_with("define ") && line.contains(" personality "))
        .collect()
}

/// Whether the function that stands for `display` (a member) or is named `name` (an extern
/// function) is a boundary, and its C result.
fn boundary_of(module: &CheckedModule, name: &str) -> (bool, String) {
    let types = module.types();
    module
        .functions
        .iter()
        .find_map(|function| match &function.body.kind {
            TypedExprKind::HostCall(import, _)
                if function.name == name
                    || import
                        .objc
                        .as_ref()
                        .is_some_and(|send| send.display == name) =>
            {
                Some((
                    import.objc_boundary,
                    import.c_result(&function.signature.result).display(&types),
                ))
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("no extern function {name}"))
}

const THROWER: &str = "\
@trusted
extern class NSObject : ObjC.Object

@trusted
extern class TzThrower : NSObject {
    class \"new\" make :: unit -> Self
    boom :: unit -> Result<unit, ObjC.Exception>
    value :: unit -> Result<i64, ObjC.Exception>
    \"copyMaybe\" copy_maybe :: unit -> Result<Maybe<Self>, ObjC.Exception>
    class \"make\" make_boundary :: unit -> Result<Self, ObjC.Exception>
    plain :: unit -> i64
}

@trusted
extern \"tzhost_value\" def host_value :: i64 -> Result<i64, ObjC.Exception>

@trusted
extern \"tzhost_unit\" def host_unit :: unit -> Result<unit, ObjC.Exception>
";

fn with_thrower(rest: &str) -> String {
    format!("{THROWER}\n{rest}")
}

const USE_ALL: &str = "\
def describe :: Result<unit, ObjC.Exception> -> string = \\r ->
    match r with
    | Ok () -> \"ok\"
    | Error e -> $\"{ObjC.exception_name (ref e)}: {ObjC.exception_reason (ref e)}\"

export def run :: i64 = \\() ->
    let thrower = TzThrower.make ()
    let text = describe (TzThrower.boom (ref thrower))
    let value =
        match TzThrower.value (ref thrower) with
        | Ok v -> v
        | Error _ -> -1
    let copied =
        match TzThrower.copy_maybe (ref thrower) with
        | Ok (Maybe.Some _) -> 1
        | Ok Maybe.None -> 2
        | Error _ -> 3
    let made =
        match TzThrower.make_boundary () with
        | Ok _ -> 1
        | Error _ -> 0
    let hosted =
        match host_value 1 with
        | Ok v -> v
        | Error _ -> 0
    let unit =
        match host_unit () with
        | Ok () -> 0
        | Error _ -> 1
    let again = String.length (describe (TzThrower.boom (ref thrower)))
    String.length text + again + value + copied + made + hosted + unit + TzThrower.plain (ref thrower)
";

#[test]
fn boundary_result_is_accepted_only_on_extern_results() {
    let module = accepts(&with_thrower(USE_ALL));
    for (name, c_result) in [
        ("TzThrower.boom", "unit"),
        ("TzThrower.value", "i64"),
        ("TzThrower.copy_maybe", "Maybe<Main.TzThrower>"),
        ("TzThrower.make_boundary", "Main.TzThrower"),
        ("host_value", "i64"),
        ("host_unit", "unit"),
    ] {
        assert_eq!(
            boundary_of(&module, name),
            (true, c_result.to_owned()),
            "{name}"
        );
    }
    assert_eq!(
        boundary_of(&module, "TzThrower.plain"),
        (false, "i64".to_owned())
    );
    // `copy` names a family: the boundary's object result is +1 like the plain member's.
    let retained = module
        .functions
        .iter()
        .find_map(|function| match &function.body.kind {
            TypedExprKind::HostCall(import, _) => import
                .objc
                .as_ref()
                .filter(|send| send.display == "TzThrower.copy_maybe")
                .map(|send| send.retained),
            _ => None,
        });
    assert_eq!(retained, Some(true));

    // In ordinary code the type is an ordinary type: a field, a match, a function of `Result`.
    accepts(&with_thrower(
        "\
record Outcome { result: Result<i64, ObjC.Exception>, tag: i64 }

def keep :: unit -> Outcome = \\() -> Outcome { result: host_value 0, tag: 1 }

def mapped :: unit -> Result<i64, ObjC.Exception> = \\() -> host_value 2 |> Result.map (\\v -> v + 1)

def failed :: Result<i64, ObjC.Exception> -> bool = \\r ->
    match r with
    | Ok _ -> false
    | Error e ->
        let _object: ObjC.Object = ObjC.upcast_owned e
        true
",
    ));

    // Another error type is no boundary: the message of today's rule.
    let other = assert_kind(
        "@trusted\nextern \"f\" def f :: i64 -> Result<i64, i32>\n",
        DiagnosticKind::UnsupportedExternSignature,
    );
    assert!(
        other
            .message
            .starts_with("extern parameters support scalars"),
        "{}",
        other.message
    );
    // `R` follows the rules of the position: no nested `Result` (one that holds the object is
    // an Objective-C type out of place), no buffer result of a member.
    assert_kind(
        "@trusted\nextern \"f\" def f :: i64 -> Result<Result<i64, i32>, ObjC.Exception>\n",
        DiagnosticKind::UnsupportedExternSignature,
    );
    assert_kind(
        "@trusted\nextern \"f\" def f :: i64 -> Result<Result<i64, ObjC.Exception>, ObjC.Exception>\n",
        DiagnosticKind::ObjcObjectPosition,
    );
    assert_kind(
        "@trusted\nextern class A : ObjC.Object {\n    items :: unit -> Result<[i64], ObjC.Exception>\n}\n",
        DiagnosticKind::ObjcMemberType,
    );
    assert_kind(
        "@trusted\nextern class A : ObjC.Object {\n    items :: unit -> Result<i64, i32>\n}\n",
        DiagnosticKind::ObjcMemberType,
    );
    // `@last_error` pairs the C result with the error code: no boundary there.
    assert_kind(
        "@trusted\n@last_error\nextern \"f\" def f :: i64 -> Result<i64, ObjC.Exception>\n",
        DiagnosticKind::LastErrorResultShape,
    );
    // Only a boundary makes an `ObjC.Exception`: no host return value, member result, `Ok`
    // payload or data symbol is one (`Maybe` included).
    for source in [
        "@trusted\nextern \"f\" def f :: unit -> ObjC.Exception\n",
        "@trusted\nextern \"f\" def f :: unit -> Maybe<ObjC.Exception>\n",
        "@trusted\nextern \"f\" def f :: unit -> Result<ObjC.Exception, ObjC.Exception>\n",
        "@trusted\nextern \"f\" def f :: unit -> Result<Maybe<ObjC.Exception>, ObjC.Exception>\n",
        "@trusted\nextern class A : ObjC.Object {\n    last :: unit -> ObjC.Exception\n}\n",
        "@trusted\nextern class A : ObjC.Object {\n    last :: unit -> Result<Maybe<ObjC.Exception>, ObjC.Exception>\n}\n",
        "@trusted\nextern \"host_last\" view def last :: unit -> ObjC.Exception\n",
        "@trusted\nextern \"host_last\" view def last :: unit -> Maybe<ObjC.Exception>\n",
    ] {
        assert_kind(source, DiagnosticKind::ObjcObjectPosition);
    }
    // M01's positions: an export, a callback, a `@c_layout` field.
    for source in [
        "export def f :: i64 -> Result<i64, ObjC.Exception> = \\n -> Ok n\n",
        "export def f :: ref ObjC.Exception -> i64 = \\e -> 0\n",
        "@trusted\nextern \"f\" def f :: (ObjC.Exception -> unit) -> unit\n",
    ] {
        assert_kind(source, DiagnosticKind::ObjcObjectPosition);
    }
    // The object that a boundary caught has no class: no extern class derives from it, and no
    // downcast makes one.
    assert_kind(
        "@trusted\nextern class Mine : ObjC.Exception\n",
        DiagnosticKind::ObjcClassBaseNotClass,
    );
    assert_kind(
        "def f :: ref ObjC.Object -> bool = \\o ->\n    let found: Maybe<ObjC.Exception> = ObjC.downcast o\n    match found with\n    | Maybe.Some _ -> true\n    | Maybe.None -> false\n",
        DiagnosticKind::ObjcTargetNotClass,
    );
    // A caught object is borrowed by an extern function like any object, and its class can be
    // asked for with a downcast.
    accepts(&with_thrower(
        "\
@trusted
extern class NSException : NSObject

@trusted
extern \"tzhost_log\" def log :: ref ObjC.Exception -> unit

def report :: ref ObjC.Exception -> bool = \\e ->
    log e
    let found: Maybe<NSException> = ObjC.downcast e
    match found with
    | Maybe.Some _ -> true
    | Maybe.None -> false
",
    ));
}

#[test]
fn aliases_and_qualified_results_keep_the_family() {
    // The family of a boundary's member is decided on its resolved `R`: an alias of the error,
    // an alias of the whole `Result` and the qualified `std::Result` are the same boundary, with
    // the +1 result of `copy` and `new` and the consumed receiver of `init`.
    let module = accepts(
        "\
type Ex = ObjC.Exception
type Made = Result<NSObject, ObjC.Exception>

@trusted
extern class NSObject : ObjC.Object {
    \"copyAliased\" copy_aliased :: unit -> Result<NSObject, Ex>
    class \"newMade\" new_made :: unit -> Made
    \"initQualified\" init_qualified :: unit -> std::Result<Maybe<Self>, ObjC.Exception>
    \"copySelf\" copy_self :: unit -> std::Result<Self, ObjC.Exception>
    \"describe\" describe :: unit -> Result<NSObject, Ex>
    \"copyPlain\" copy_plain :: unit -> Plain
    \"initPlain\" init_plain :: unit -> Maybe<Plain>
    \"newQualified\" new_qualified :: unit -> std::Maybe<NSObject>
}

type Plain = NSObject
",
    );
    let types = module.types();
    let member = |name: &str| {
        module
            .functions
            .iter()
            .find_map(|function| match &function.body.kind {
                TypedExprKind::HostCall(import, _)
                    if import
                        .objc
                        .as_ref()
                        .is_some_and(|send| send.display == format!("NSObject.{name}")) =>
                {
                    Some((
                        import.objc_boundary,
                        import.objc.as_ref().unwrap().retained,
                        function
                            .signature
                            .parameters
                            .first()
                            .map(|receiver| receiver.display(&types)),
                    ))
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("no member {name}"))
    };
    assert_eq!(
        member("copy_aliased"),
        (true, true, Some("ref Main.NSObject".to_owned()))
    );
    assert_eq!(member("new_made"), (true, true, Some("unit".to_owned())));
    assert_eq!(
        member("init_qualified"),
        (true, true, Some("Main.NSObject".to_owned()))
    );
    assert_eq!(
        member("copy_self"),
        (true, true, Some("ref Main.NSObject".to_owned()))
    );
    // No family: the +0 result is retained after the send.
    assert_eq!(
        member("describe"),
        (true, false, Some("ref Main.NSObject".to_owned()))
    );
    // Found with M05 and fixed for every member: before, an object result written through an
    // alias or as `std::Maybe` hid the family (a `copy` result was retained a second time and
    // leaked; an `init` borrowed the receiver that it consumes).
    assert_eq!(
        member("copy_plain"),
        (false, true, Some("ref Main.NSObject".to_owned()))
    );
    assert_eq!(
        member("init_plain"),
        (false, true, Some("Main.NSObject".to_owned()))
    );
    assert_eq!(
        member("new_qualified"),
        (false, true, Some("ref Main.NSObject".to_owned()))
    );
}

#[test]
fn boundary_lowers_to_invoke_only_where_declared() {
    let module = accepts(&with_thrower(USE_ALL));
    let ir = apple(&module, llvm::Entry::Library);
    // Only the helpers have a personality; they are `noinline` and keep `nounwind`.
    let helpers = personalities(&ir);
    assert!(!helpers.is_empty(), "{ir}");
    for header in &helpers {
        assert!(header.starts_with("define internal "), "{header}");
        assert!(header.contains(" @tz.objc.boundary."), "{header}");
        assert!(
            header.ends_with(" noinline nounwind personality ptr @__objc_personality_v0 {"),
            "{header}"
        );
    }
    // One helper for each shape of call: `boom` and `host_unit` call different functions; the
    // members with the same C types share theirs.
    let numbers: Vec<&str> = helpers
        .iter()
        .map(|header| {
            let at = header.find("@tz.objc.boundary.").unwrap();
            header[at..].split('(').next().unwrap()
        })
        .collect();
    let calls: Vec<&str> = ir
        .lines()
        .filter(|line| line.contains("call ") && line.contains("@tz.objc.boundary."))
        .collect();
    assert!(calls.len() > numbers.len(), "{}", calls.join("\n"));
    for number in &numbers {
        assert!(
            calls
                .iter()
                .any(|call| call.contains(&format!("{number}("))),
            "{number}"
        );
        let lines = body(&ir, &format!("{number}("));
        let invokes: Vec<&&str> = lines
            .iter()
            .filter(|line| line.contains("invoke "))
            .collect();
        assert_eq!(invokes.len(), 1, "{}", lines.join("\n"));
        assert!(invokes[0].ends_with(" to label %ok unwind label %catch"));
        // The landing pad catches Objective-C objects only, and retains the object between
        // `objc_begin_catch` and `objc_end_catch`, with nothing else in between.
        let pad = lines
            .iter()
            .position(|line| line.contains("landingpad"))
            .unwrap();
        assert_eq!(
            lines[pad].trim(),
            "%lp = landingpad { ptr, i32 } catch ptr @OBJC_EHTYPE_id"
        );
        assert_eq!(
            lines[pad + 2].trim(),
            "%object = call ptr @objc_begin_catch(ptr %raw)"
        );
        assert_eq!(
            lines[pad + 3].trim(),
            "%kept = call ptr @objc_retain(ptr %object)"
        );
        assert_eq!(lines[pad + 4].trim(), "call void @objc_end_catch()");
        // The only call that may throw is the invoke: no other call to the host.
        for line in &lines {
            if line.contains("call ") {
                assert!(
                    line.contains("@objc_begin_catch")
                        || line.contains("@objc_retain(")
                        || line.contains("@objc_end_catch")
                        || line.contains("@objc_retainAutoreleasedReturnValue"),
                    "{line}"
                );
            }
        }
        assert!(!lines.iter().any(|line| line.contains("resume ")));
    }
    // A +0 object result is retained by the bundle of the invoke itself.
    assert!(
        ir.lines().any(|line| line.contains("invoke ptr @objc_msgSend(")
            && line.contains("[ \"clang.arc.attachedcall\"(ptr @llvm.objc.retainAutoreleasedReturnValue) ] to label %ok")),
        "{ir}"
    );
    // The C function of an extern boundary is called with its own type, and is declared once,
    // without `nounwind` (which would turn the invoke into a call).
    assert!(ir.contains("invoke i64 @tzhost_value(i64 %a0) to label %ok unwind label %catch"));
    for declaration in [
        "declare i32 @__objc_personality_v0(...)",
        "declare ptr @objc_begin_catch(ptr)",
        "declare void @objc_end_catch()",
        "@OBJC_EHTYPE_id = external global { ptr, ptr, ptr }",
        "declare ptr @objc_msgSend(ptr, ptr, ...)",
        "declare i64 @tzhost_value(i64)",
    ] {
        assert_eq!(
            ir.lines().filter(|line| *line == declaration).count(),
            1,
            "{declaration}\n{ir}"
        );
    }
    assert!(!ir.lines().any(|line| line.starts_with("declare")
        && line.contains("nounwind")
        && line.contains("objc_msgSend")));
    // The functions that call a helper keep their headers: no personality, still `nounwind`.
    for line in ir
        .lines()
        .filter(|line| line.starts_with("define ") && line.contains("@tz.fn."))
    {
        assert!(!line.contains("personality"), "{line}");
        assert!(line.contains("nounwind"), "{line}");
    }
    // A program without a boundary has none of it, Objective-C or not.
    for source in [
        "export def run :: i64 = \\() -> 1\n",
        "@trusted\nextern class NSObject : ObjC.Object {\n    class \"new\" make :: unit -> Self\n    hash :: unit -> i64\n}\n\nexport def run :: i64 = \\() ->\n    let o = NSObject.make ()\n    NSObject.hash (ref o)\n",
    ] {
        let ir = apple(&accepts(source), llvm::Entry::Library);
        for absent in [
            "personality",
            "landingpad",
            "invoke ",
            "OBJC_EHTYPE_id",
            "tz.objc.boundary",
            "objc_begin_catch",
        ] {
            assert!(!ir.contains(absent), "{absent}\n{ir}");
        }
    }
}

#[test]
fn boundary_shares_declarations_with_the_program() {
    // The program's own declarations of the runtime functions and of the type information are
    // used as they are (one `declare`, one global); the compiler calls them with its own types.
    let source = with_thrower(
        "\
@trusted
extern \"objc_end_catch\" def end_catch :: unit -> unit

@trusted
extern \"objc_begin_catch\" def begin_catch :: i64 -> i64

@trusted
extern \"OBJC_EHTYPE_id\" address def ehtype :: unit -> ExternAddr

export def run :: i64 = \\() ->
    end_catch ()
    let _a = ehtype ()
    let _b = begin_catch 0
    match host_value 1 with
    | Ok v -> v
    | Error _ -> 0
",
    );
    let ir = apple(&accepts(&source), llvm::Entry::Library);
    assert_eq!(
        ir.lines()
            .filter(|line| line.starts_with("declare") && line.contains("@objc_end_catch("))
            .count(),
        1,
        "{ir}"
    );
    assert_eq!(
        ir.lines()
            .filter(|line| line.starts_with("declare") && line.contains("@objc_begin_catch("))
            .count(),
        1,
        "{ir}"
    );
    assert_eq!(
        ir.lines()
            .filter(|line| line.starts_with("@OBJC_EHTYPE_id = "))
            .count(),
        1,
        "{ir}"
    );
    assert!(ir.contains("%object = call ptr @objc_begin_catch(ptr %raw)"));
}

#[test]
fn only_an_apple_target_reaches_a_boundary() {
    let reached = accepts(&with_thrower(
        "export def run :: i64 = \\() ->\n    match host_value 1 with\n    | Ok v -> v\n    | Error _ -> 0\n",
    ));
    let wasm = llvm::emit_target(&reached, llvm::Entry::Library, true).unwrap_err();
    assert_eq!(wasm.kind, Some(DiagnosticKind::AbiNativeOnly.id()));
    assert_eq!(wasm.code, "E1008");
    for triple in [
        Triple::X86_64LinuxGnu,
        Triple::Aarch64LinuxGnu,
        Triple::X86_64WindowsMsvc,
    ] {
        let _guard = PlatformScope::enter(Platform::new(Some(triple)));
        let other = llvm::emit(&reached, llvm::Entry::Library).unwrap_err();
        assert_eq!(other.kind, Some(DiagnosticKind::AbiAppleOnly.id()));
        assert_eq!(other.code, "E1008");
    }
    // A declaration that no code reaches builds anywhere.
    let declared = accepts(
        "@trusted\nextern \"tzhost_value\" def host_value :: i64 -> Result<i64, ObjC.Exception>\n\nexport def run :: i64 = \\() -> 1\n",
    );
    llvm::emit_target(&declared, llvm::Entry::Library, true).unwrap();
    let _guard = PlatformScope::enter(Platform::new(Some(Triple::X86_64LinuxGnu)));
    llvm::emit(&declared, llvm::Entry::Library).unwrap();
}

#[test]
fn a_boundary_is_a_blocking_call_where_the_scheduler_runs() {
    // In a program that spawns, the helper brackets the invoke: enter before it, exit at the
    // start of the returned path and after the retain of the caught object (M10 D11). The pass
    // that brackets extern calls does not bracket the helper's call or its runtime calls again.
    let source = with_thrower(
        "\
@trusted
extern \"tzhost_other\" def other :: unit -> i64

@trusted
extern class main TzView : NSObject {
    \"show\" show :: unit -> Result<unit, ObjC.Exception>
}

def work :: unit -> i64 = \\() ->
    let n = other ()
    match host_value n with
    | Ok v -> v
    | Error _ -> 0

def main :: unit -> i32 = \\() ->
    tzroutine {
        let _n = work ()
    }
    0
",
    );
    let ir = apple(&accepts(&source), llvm::Entry::Console);
    let helper = personalities(&ir);
    assert_eq!(helper.len(), 1, "{ir}");
    let lines = body(&ir, "@tz.objc.boundary.0(");
    assert_eq!(lines[1].trim(), "call void @tsuzuri_tz_blocking_enter()");
    assert!(
        lines[2].contains("invoke i64 @tzhost_value("),
        "{}",
        lines[2]
    );
    let end_catch = lines
        .iter()
        .position(|line| line.contains("call void @objc_end_catch()"))
        .unwrap();
    assert_eq!(
        lines[end_catch + 1].trim(),
        "call void @tsuzuri_tz_blocking_exit()"
    );
    let ok = lines.iter().position(|line| *line == "ok:").unwrap();
    assert_eq!(
        lines[ok + 1].trim(),
        "call void @tsuzuri_tz_blocking_exit()"
    );
    assert_eq!(
        lines
            .iter()
            .filter(|line| line.contains("@tsuzuri_tz_blocking_"))
            .count(),
        3,
        "{}",
        lines.join("\n")
    );
    // The call of the helper is not a blocking call of its own; the other extern call is.
    let all: Vec<&str> = ir.lines().collect();
    let call = all
        .iter()
        .position(|line| line.contains("call { i1, ptr, i64 } @tz.objc.boundary.0("))
        .unwrap();
    assert!(
        !all[call - 1].contains("@tsuzuri_tz_blocking_enter"),
        "{}",
        all[call - 1]
    );
    let host = all
        .iter()
        .position(|line| line.contains("call i64 @tzhost_other()"))
        .unwrap();
    assert!(
        all[host - 1].contains("@tsuzuri_tz_blocking_enter"),
        "{}",
        all[host - 1]
    );
    for declaration in [
        "declare void @tsuzuri_tz_blocking_enter()",
        "declare void @tsuzuri_tz_blocking_exit()",
    ] {
        assert_eq!(
            ir.lines().filter(|line| *line == declaration).count(),
            1,
            "{declaration}"
        );
    }
    // Every function that the program spawns into probes its stack; the probe goes before the
    // personality, which LLVM reads after the attributes.
    assert!(
        helper[0].ends_with(
            " noinline nounwind \"probe-stack\"=\"inline-asm\" personality ptr @__objc_personality_v0 {"
        ),
        "{}",
        helper[0]
    );

    // A program whose code never runs on a tzroutine has no bracket at all.
    let library = apple(
        &accepts(&with_thrower(
            "export def run :: i64 = \\() ->\n    match host_value 1 with\n    | Ok v -> v\n    | Error _ -> 0\n",
        )),
        llvm::Entry::Library,
    );
    assert!(!library.contains("tsuzuri_tz_blocking"), "{library}");

    // A message to a `main` class is sent on the main thread, which holds no P: no bracket.
    let main_class = apple(
        &accepts(&with_thrower(
            "\
@trusted
extern class main TzView : NSObject {
    \"show\" show :: unit -> Result<unit, ObjC.Exception>
}

def show :: ref TzView -> i64 = \\view ->
    match TzView.show view with
    | Ok () -> 0
    | Error _ -> 1

def main :: unit -> i32 = \\() ->
    tzroutine {
        let _n = 1
    }
    0
",
        )),
        llvm::Entry::Console,
    );
    for helper in personalities(&main_class) {
        let at = helper.find("@tz.objc.boundary.").unwrap();
        let name = helper[at..].split('(').next().unwrap();
        let lines = body(&main_class, &format!("{name}("));
        assert!(
            !lines
                .iter()
                .any(|line| line.contains("@tsuzuri_tz_blocking_")),
            "{}",
            lines.join("\n")
        );
    }

    // `Parallel.*` runs helper tzroutines too.
    let parallel = apple(
        &accepts(&with_thrower(
            "\
def main :: unit -> i32 = \\() ->
    let values = Parallel.map (\\n ->
        match host_value n with
        | Ok v -> v
        | Error _ -> 0) [1, 2, 3]
    if Array.length values == 3 then 0 else 1
",
        )),
        llvm::Entry::Console,
    );
    let lines = body(&parallel, "@tz.objc.boundary.0(");
    assert_eq!(lines[1].trim(), "call void @tsuzuri_tz_blocking_enter()");
}

#[test]
fn a_boundary_writes_an_out_parameter_back_only_when_the_call_returns() {
    // M23 with M05: the object out-parameter's temporary is stored (`objc_storeStrong`) on the
    // returned path only; the caught path leaves the place as it was. Where the scheduler runs,
    // the caller brackets the helper's call with the writeback (the helper has no bracket of
    // its own), and the caught path leaves the bracket at once.
    let source = |main: &str| {
        format!(
            "\
@trusted
extern class NSObject : ObjC.Object

@trusted
extern class TzErr : NSObject

@trusted
extern class TzThrower : NSObject {{
    \"write:error:\" write_out :: i64 -> ref mut Maybe<TzErr> -> Result<bool, ObjC.Exception>
}}

@trusted
extern \"tzhost_out\" def host_out :: ref mut Maybe<TzErr> -> Result<i64, ObjC.Exception>

def work :: ref TzThrower -> i64 = \\thrower ->
    let mut place: Maybe<TzErr> = Maybe.None
    let a =
        match TzThrower.write_out thrower 1 (ref mut place) with
        | Ok _ -> 1
        | Error _ -> 2
    let b =
        match host_out (ref mut place) with
        | Ok v -> v
        | Error _ -> 3
    a + b

{main}"
        )
    };
    let spawning = apple(
        &accepts(&source(
            "def main :: unit -> i32 = \\() ->\n    tzroutine {\n        let _n = 1\n    }\n    0\n",
        )),
        llvm::Entry::Console,
    );
    let library = apple(
        &accepts(&source("export def run :: i64 = \\() -> 0\n")),
        llvm::Entry::Library,
    );
    for (ir, bracketed) in [(&spawning, true), (&library, false)] {
        // The helpers have no bracket of their own and store nothing.
        for header in personalities(ir) {
            let at = header.find("@tz.objc.boundary.").unwrap();
            let name = header[at..].split('(').next().unwrap();
            let lines = body(ir, &format!("{name}("));
            assert!(
                !lines
                    .iter()
                    .any(|line| line.contains("@tsuzuri_tz_blocking_")
                        || line.contains("@objc_storeStrong")),
                "{}",
                lines.join("\n")
            );
        }
        // The member's send lowers in `work`; the extern function's call in its own function.
        for function in ["@tz.fn.Main.work(", "@tz.fn.Main.host_out("] {
            let lines = body(ir, function);
            let calls: Vec<usize> = lines
                .iter()
                .enumerate()
                .filter(|(_, line)| line.contains(" @tz.objc.boundary."))
                .map(|(index, _)| index)
                .collect();
            assert_eq!(calls.len(), 1, "{}", lines.join("\n"));
            let call = calls[0];
            assert_eq!(
                lines[call - 1].trim() == "call void @tsuzuri_tz_blocking_enter()",
                bracketed,
                "{}",
                lines[call - 1]
            );
            // `br i1 %caught, label %<catch>, label %<ok>`; the caught block comes first.
            let branch = (call..lines.len())
                .find(|&index| lines[index].trim_start().starts_with("br i1 "))
                .unwrap();
            let labels: Vec<&str> = lines[branch]
                .split("label %")
                .skip(1)
                .map(|label| label.trim_end_matches(", ").trim())
                .collect();
            let start = |label: &str| {
                lines
                    .iter()
                    .position(|line| *line == format!("{label}:"))
                    .unwrap()
            };
            let (caught, returned) = (start(labels[0]), start(labels[1]));
            assert!(caught < returned);
            let caught_block = &lines[caught..returned];
            assert!(
                !caught_block
                    .iter()
                    .any(|line| line.contains("@objc_storeStrong")),
                "{}",
                caught_block.join("\n")
            );
            assert_eq!(
                caught_block
                    .iter()
                    .filter(|line| line.contains("call void @tsuzuri_tz_blocking_exit()"))
                    .count(),
                usize::from(bracketed),
                "{}",
                caught_block.join("\n")
            );
            let join = (returned..lines.len())
                .find(|&index| lines[index].contains(" = phi "))
                .unwrap();
            let returned_block = &lines[returned..join];
            let store = returned_block
                .iter()
                .position(|line| line.contains("call void @objc_storeStrong("))
                .unwrap_or_else(|| panic!("{}", returned_block.join("\n")));
            let exit = returned_block
                .iter()
                .position(|line| line.contains("call void @tsuzuri_tz_blocking_exit()"));
            if bracketed {
                assert!(exit.unwrap() > store, "{}", returned_block.join("\n"));
            } else {
                assert!(exit.is_none(), "{}", returned_block.join("\n"));
            }
        }
    }
    // An out-parameter never yields an `ObjC.Exception`: only a boundary makes one.
    assert_kind(
        "@trusted\nextern \"f\" def f :: ref mut Maybe<ObjC.Exception> -> bool\n",
        DiagnosticKind::ObjcObjectPosition,
    );
}

#[test]
fn header_passes_insert_before_the_personality() {
    // The boundary's helper in a program that spawns (`"probe-stack"`), with debug information
    // and frame pointers: every pass keeps the attributes and the section before `personality`,
    // and the object builds.
    let root = temp_project(
        "headers",
        &[(
            "Main.tz",
            &with_thrower(
                "\
def work :: unit -> i64 = \\() ->
    match host_value 1 with
    | Ok v -> v
    | Error _ -> 0

def main :: unit -> i32 = \\() ->
    tzroutine {
        let _n = work ()
    }
    0
",
            ),
        )],
    );
    for args in [
        vec!["--emit", "llvm"],
        vec!["--emit", "llvm", "-g"],
        vec!["--emit", "llvm", "-g", "-O0"],
        vec!["--emit", "object"],
        vec!["--emit", "object", "-O0"],
    ] {
        if !cfg!(target_os = "macos") && args.contains(&"object") {
            continue;
        }
        let out = root.join(if args.contains(&"object") {
            "out.o"
        } else {
            "out.ll"
        });
        let output = Command::new(bin())
            .arg("build")
            .arg(&root)
            .args(&args)
            .args(["--target", "aarch64-apple-darwin", "-o"])
            .arg(&out)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{args:?}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        if args.contains(&"llvm") {
            let ir = fs::read_to_string(&out).unwrap();
            let helpers = personalities(&ir);
            assert_eq!(helpers.len(), 1, "{args:?}");
            let header = helpers[0];
            let personality = header.find(" personality ").unwrap();
            assert!(
                header.find("\"probe-stack\"").unwrap() < personality,
                "{header}"
            );
            if let Some(frame) = header.find("\"frame-pointer\"") {
                assert!(frame < personality, "{header}");
            }
            if let Some(debug) = header.find(" !dbg ") {
                assert!(personality < debug, "{header}");
            }
        }
    }
    let _ = fs::remove_dir_all(root);
}

#[test]
fn the_readers_have_the_effect_extern_and_need_ffi() {
    let source = "def name :: ref ObjC.Exception -> string = \\e -> ObjC.exception_name e\n\ndef reason :: ref ObjC.Exception -> string = \\e -> ObjC.exception_reason e\n";
    let module = accepts(source);
    let summary = effects::summarize(
        &module,
        effects::Options::new(effects::Scope::All, EffectSet::ALL),
    )
    .unwrap();
    for name in ["name", "reason"] {
        let id = module
            .functions
            .iter()
            .position(|function| function.name == name)
            .unwrap();
        let found = summary.summary(id).effects;
        assert!(found.contains(Effect::Extern), "{name}");
        assert!(found.contains(Effect::Alloc), "{name}");
        assert!(!found.contains(Effect::Pinned), "{name}");
    }
    let impure = check_err(&format!("pure {source}"));
    assert_eq!(impure.code, "E1029", "{}", impure.message);
    // `ObjC.Exception` is `sync`: a function that only holds one is not pinned, and a value of it
    // may go to a tzroutine.
    accepts(
        "\
def keep :: own ObjC.Exception -> unit = \\e ->
    tzroutine {
        let _text = ObjC.exception_reason (ref e)
    }
",
    );
    // The type of the readers.
    let module =
        accepts("def f :: ref ObjC.Exception -> string = \\e -> ObjC.exception_reason e\n");
    let types = module.types();
    let f = module.functions.iter().find(|f| f.name == "f").unwrap();
    assert_eq!(
        f.signature.parameters[0].display(&types),
        "ref ObjC.Exception"
    );
    assert_eq!(f.signature.result, Type::String);

    let root = temp_project(
        "ffi",
        &[
            (
                "Tsuzuri.toml",
                "[package]\nname = \"exceptions\"\nversion = \"0.1.0\"\n\n[capabilities]\nallow = []\n",
            ),
            (
                "Main.tz",
                "def reason :: ref ObjC.Exception -> string = \\e -> ObjC.exception_reason e\n\ndef main :: unit -> i32 = \\() -> 0\n",
            ),
        ],
    );
    let output = Command::new(bin())
        .arg("check")
        .arg(&root)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{text}");
    assert!(
        text.contains(
            "the root package may not use capability 'ffi' ('ObjC.exception_reason'); add \"ffi\" to allow in [capabilities]"
        ),
        "{text}"
    );
    // The built-in function has no declaration of the program: no `W1010`.
    assert!(!text.contains("W1010"), "{text}");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn the_readers_ask_the_runtime_and_copy_units() {
    let root = temp_project(
        "readers",
        &[(
            "Main.tz",
            &with_thrower(
                "\
export def run :: i64 = \\() ->
    match host_value 1 with
    | Ok v -> v
    | Error e -> String.length (ObjC.exception_name (ref e)) + String.length (ObjC.exception_reason (ref e))
",
            ),
        )],
    );
    let out = root.join("out.ll");
    let output = Command::new(bin())
        .arg("build")
        .arg(&root)
        .args(["--emit", "llvm", "--target", "aarch64-apple-darwin", "-o"])
        .arg(&out)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let ir = fs::read_to_string(&out).unwrap();
    for name in ["exception_name", "exception_reason"] {
        let lines = body(&ir, &format!("@tz.builtin.ObjC.{name}("));
        let text = lines.join("\n");
        // The class is looked up at run time: no class reference, no CoreFoundation link.
        assert!(
            text.contains("call ptr @objc_lookUpClass(ptr @tz.objc.exception.class)"),
            "{text}"
        );
        assert!(text.contains("call i1 @objc_opt_isKindOfClass("), "{text}");
        // The text is retained by the bundle and released after the copy.
        assert!(
            text.contains(
                "[ \"clang.arc.attachedcall\"(ptr @llvm.objc.retainAutoreleasedReturnValue) ]"
            ),
            "{text}"
        );
        assert!(text.contains("call void @objc_release("), "{text}");
        // `-getCharacters:range:` with the NSRange by value, as clang passes it.
        assert!(text.contains(", [2 x i64] %"), "{text}");
        assert_eq!(
            text.contains("@class_respondsToSelector"),
            name == "exception_reason",
            "{text}"
        );
    }
    assert!(ir.contains("@tz.objc.exception.class = private unnamed_addr constant [12 x i8] c\"NSException\\00\", align 1"));
    for selector in [
        "name",
        "reason",
        "description",
        "length",
        "getCharacters:range:",
    ] {
        assert!(
            ir.contains(&format!(
                "c\"{selector}\\00\", section \"__TEXT,__objc_methname"
            )),
            "{selector}"
        );
    }
    assert!(!ir.contains("OBJC_CLASS_$_NSException"));
    let _ = fs::remove_dir_all(root);
}
