//! M23 Phase 1: Objective-C object out-parameters (`ref mut Maybe<C>`, C's `C * __autoreleasing *`)
//! of `extern def` and of the members of `extern class`, lowered as ARC's pass-by-writeback.
//!
//! The expected shapes are written by hand from clang's lowering of the same calls
//! (`clang -target arm64-apple-macosx12.0 -fobjc-arc -fno-objc-msgsend-selector-stubs -O0 -S
//! -emit-llvm`, ticket section 現状 6): the place's object goes to a temporary without a retain,
//! the call takes the temporary, and `objc_storeStrong(place, temporary)` writes back.
//! `tests/objc_out_params.mjs` runs the calls against a host and Foundation on a Mac.

use tsuzuri::check::CheckedModule;
use tsuzuri::diagnostic::{Diagnostic, DiagnosticKind};
use tsuzuri::target::{Platform, PlatformScope, Triple};
use tsuzuri::{analyze, llvm};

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
    // The IR is deterministic.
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

/// The position of the first line of `lines` that contains `needle`.
fn at(lines: &[&str], needle: &str) -> usize {
    lines
        .iter()
        .position(|line| line.contains(needle))
        .unwrap_or_else(|| panic!("no line with {needle}\n{}", lines.join("\n")))
}

/// The SSA name that `line` defines (`%v12 = ...`).
fn defined(line: &str) -> &str {
    line.trim_start()
        .split_once(" = ")
        .unwrap_or_else(|| panic!("no value in {line}"))
        .0
}

const CLASSES: &str = "\
@trusted
extern class NSObject : ObjC.Object

@trusted
extern class NSError : NSObject {
    code :: unit -> i64
}

@trusted
extern class NSString : NSObject

@trusted
extern class NSArray : NSObject

@trusted
extern class NSData : NSObject

@trusted
extern class sync TzShared : NSObject

@trusted
extern class NSFileManager : NSObject {
    class \"defaultManager\" default_manager :: unit -> Self
    \"contentsOfDirectoryAtPath:error:\" contents_of_directory :: ref NSString -> ref mut Maybe<NSError> -> Maybe<NSArray>
}

@trusted
extern class NSURL : NSObject {
    \"getResourceValue:forKey:error:\" resource_value :: ref mut Maybe<ObjC.Object> -> ref NSString -> ref mut Maybe<NSError> -> bool
}

@trusted
extern class NSJSONSerialization : NSObject {
    class \"JSONObjectWithData:options:error:\" parse :: ref NSData -> i64u -> ref mut Maybe<NSError> -> Maybe<ObjC.Object>
}

@trusted
extern \"tzout_fail\" def fail :: ref mut Maybe<NSError> -> bool
";

fn with_classes(rest: &str) -> String {
    format!("{CLASSES}\n{rest}")
}

#[test]
fn accepts_object_out_parameters() {
    let module = accepts(&with_classes(
        "\
@trusted
extern \"tzout_peek\" def peek :: ref mut Maybe<NSString> -> i64 -> bool

// One symbol with `ref mut i64` and with an out-parameter: both are one pointer (W14).
@trusted
extern \"tzout_raw\" def raw :: ref mut i64 -> bool

@trusted
extern \"tzout_raw\" def typed :: ref mut Maybe<NSError> -> bool

// An out-parameter between other arguments, and one that the caller lends on (`ref mut`).
def resource :: ref NSURL -> ref NSString -> ref mut Maybe<NSError> -> bool = \\url -> \\key -> \\error ->
    let mut value: Maybe<ObjC.Object> = None
    NSURL.resource_value url (ref mut value) key error

def parse :: ref NSData -> i64 = \\data ->
    let mut error: Maybe<NSError> = None
    let parsed = NSJSONSerialization.parse data 0 (ref mut error)
    if Maybe.is_some (ref parsed) then 0 else 1

export def run :: i64 = \\() ->
    let mut error: Maybe<NSError> = None
    let mut text: Maybe<NSString> = None
    let mut word = 0
    let manager = NSFileManager.default_manager ()
    let a = fail (ref mut error)
    let b = peek (ref mut text) 3
    let c = raw (ref mut word)
    let d = typed (ref mut error)
    let key: NSString = ObjC.literal \"k\"
    let items = NSFileManager.contents_of_directory (ref manager) (ref key) (ref mut error)
    if a && b && c && d && Maybe.is_some (ref items) then 1 else 0
",
    ));
    // The member's out-parameter is one C argument of its selector.
    let resource = module
        .functions
        .iter()
        .find(|function| function.name == "resource")
        .expect("resource");
    assert_eq!(resource.signature.parameters.len(), 3);
}

#[test]
fn rejects_the_forms_outside_the_out_parameter() {
    // `ref mut C`: the callee may leave it nil or write nil, and `__strong` in-out is not a form.
    rejects(
        &with_classes("@trusted\nextern \"tzout_inout\" def inout :: ref mut NSError -> bool\n"),
        DiagnosticKind::ObjcInoutObject,
    );
    rejects(
        &with_classes(
            "@trusted\nextern class TzWriter : NSObject {\n    \"write:\" write :: ref mut NSError -> bool\n}\n",
        ),
        DiagnosticKind::ObjcInoutObject,
    );
    // A borrowed object or a number inside the `Maybe`: the rule of `Maybe` at the C ABI.
    rejects(
        &with_classes(
            "@trusted\nextern \"tzout_borrowed\" def borrowed :: ref mut Maybe<ref NSError> -> bool\n",
        ),
        DiagnosticKind::AbiNullablePayload,
    );
    rejects(
        &with_classes(
            "@trusted\nextern \"tzout_number\" def number :: ref mut Maybe<i64> -> bool\n",
        ),
        DiagnosticKind::AbiNullablePayload,
    );
    // The positions where the callee's side would write: none takes the out-parameter.
    rejects(
        &with_classes("export def give :: ref mut Maybe<NSError> -> bool = \\error -> false\n"),
        DiagnosticKind::ObjcObjectPosition,
    );
    rejects(
        &with_classes(
            "@trusted\nextern \"tzout_each\" def each :: (ref mut Maybe<NSError> -> unit) -> unit\n",
        ),
        DiagnosticKind::ObjcObjectPosition,
    );
    // `FnPtr<F>` takes only a C-callable `F`, which no `ref mut` is, before any Objective-C rule.
    rejects(
        &with_classes(
            "@trusted\nextern \"tzout_each\" def each :: FnPtr<ref mut Maybe<NSError> -> unit> -> unit\n",
        ),
        DiagnosticKind::FnptrSignature,
    );
    // The same place twice in one call is two exclusive borrows (W13).
    let twice = check_err(&with_classes(
        "\
@trusted
extern \"tzout_two\" def two :: ref mut Maybe<NSError> -> ref mut Maybe<NSError> -> bool

export def run :: bool = \\() ->
    let mut error: Maybe<NSError> = None
    two (ref mut error) (ref mut error)
",
    ));
    assert_eq!(twice.code, "E1014", "{}", twice.message);
}

#[test]
fn the_selector_counts_an_out_parameter_once() {
    let error = check_err(&with_classes(
        "@trusted\nextern class TzWriter : NSObject {\n    \"write:with:\" write :: ref mut Maybe<NSError> -> bool\n}\n",
    ));
    assert_eq!(
        error.kind,
        Some(DiagnosticKind::ObjcSelectorArity.id()),
        "{}",
        error.message
    );
    assert!(
        error.message.contains("passes 1 C argument"),
        "{}",
        error.message
    );
    accepts(&with_classes(
        "@trusted\nextern class TzWriter : NSObject {\n    \"write:error:\" write :: i64 -> ref mut Maybe<NSError> -> bool\n}\n",
    ));
}

#[test]
fn lowers_like_arc_writeback() {
    let ir = apple(
        &accepts(&with_classes(
            "\
export def run :: i64 = \\() ->
    let mut error: Maybe<NSError> = None
    let failed = fail (ref mut error)
    let manager = NSFileManager.default_manager ()
    let path: NSString = ObjC.literal \"/nonexistent\"
    let items = NSFileManager.contents_of_directory (ref manager) (ref path) (ref mut error)
    match error with
    | Maybe.Some e -> NSError.code (ref e) + (if failed && Maybe.is_none (ref items) then 1 else 0)
    | Maybe.None -> 0
",
        )),
        llvm::Entry::Library,
    );
    // An `extern def` is called through its function, whose argument is the borrowed place.
    let lines = body(&ir, "@tz.fn.Main.fail(");
    let entry_end = |lines: &[&str]| {
        lines
            .iter()
            .skip(1)
            .position(|line| !line.starts_with("  "))
            .map_or(lines.len(), |i| i + 1)
    };
    // The C function: copy-in without a retain, the call with the temporary, the writeback.
    let call = at(&lines, "call i32 @tzout_fail(ptr ");
    // The temporary is an alloca of the entry, like W13's slots.
    assert!(
        lines[..call.min(entry_end(&lines))]
            .iter()
            .any(|line| line.contains("= alloca ptr, align 8")),
        "{}",
        lines.join("\n")
    );
    let temporary = lines[call]
        .split("@tzout_fail(ptr ")
        .nth(1)
        .and_then(|rest| rest.split(')').next())
        .unwrap();
    assert!(
        lines[call - 1].starts_with("  store ptr ")
            && lines[call - 1].ends_with(&format!("ptr {temporary}")),
        "{}",
        lines[call - 2..=call + 2].join("\n")
    );
    assert!(
        lines[call - 2].contains("= load ptr, ptr "),
        "{}",
        lines[call - 2]
    );
    let reload = lines[call + 1];
    assert_eq!(
        reload.trim_start(),
        format!("{} = load ptr, ptr {temporary}", defined(reload)),
        "{reload}"
    );
    assert!(
        lines[call + 2].starts_with("  call void @objc_storeStrong(ptr ")
            && lines[call + 2].ends_with(&format!(", ptr {})", defined(reload))),
        "{}",
        lines[call + 2]
    );
    // No null check of the written object and no retain of the copy-in.
    assert!(
        !lines[call - 2..=call + 2]
            .iter()
            .any(|line| line.contains("icmp"))
    );
    assert!(
        !lines[..call]
            .iter()
            .any(|line| line.contains("@objc_retain("))
    );
    // A member is sent where it is called: the bundle is on the call, the writeback right
    // after it, and the conversion of the result after the writeback.
    let lines = body(&ir, "@tz.fn.Main.run(");
    let send = at(&lines, "@tz.objc.selref.1");
    assert!(
        lines[..send.min(entry_end(&lines))]
            .iter()
            .any(|line| line.contains("= alloca ptr, align 8")),
        "{}",
        lines.join("\n")
    );
    let message = send
        + lines[send..]
            .iter()
            .position(|line| line.contains("call ptr @objc_msgSend("))
            .unwrap();
    assert!(
        lines[message].ends_with(
            "[ \"clang.arc.attachedcall\"(ptr @llvm.objc.retainAutoreleasedReturnValue) ]"
        ),
        "{}",
        lines[message]
    );
    assert!(
        lines[message + 2].starts_with("  call void @objc_storeStrong(ptr "),
        "{}",
        lines[message..=message + 2].join("\n")
    );
    assert_eq!(
        ir.lines()
            .filter(|line| *line == "declare void @objc_storeStrong(ptr, ptr)")
            .count(),
        1
    );
    assert!(tsuzuri::llvm::uses_objc(&ir));
}

#[test]
fn shares_a_declaration_and_keeps_the_order() {
    // The program's own `extern \"objc_storeStrong\"` keeps its line, and the compiler calls the
    // symbol with its own function type.
    let ir = apple(
        &accepts(&with_classes(
            "\
@trusted
extern \"objc_storeStrong\" def store_raw :: ref mut i64 -> i64 -> unit

@trusted
extern \"tzout_both\" def both :: ref mut Maybe<NSError> -> ref mut Maybe<NSString> -> bool

export def run :: i64 = \\() ->
    let mut word = 0
    store_raw (ref mut word) 0
    let mut error: Maybe<NSError> = None
    let mut text: Maybe<NSString> = None
    if both (ref mut error) (ref mut text) then word else 1
",
        )),
        llvm::Entry::Library,
    );
    let declarations: Vec<&str> = ir
        .lines()
        .filter(|line| line.starts_with("declare") && line.contains("@objc_storeStrong("))
        .collect();
    assert_eq!(declarations.len(), 1, "{declarations:?}");
    assert!(!declarations[0].contains("(ptr, ptr)"), "{declarations:?}");
    // Two out-parameters write back in the order of the declaration.
    let lines = body(&ir, "@tz.fn.Main.both(");
    let call = at(&lines, "@tzout_both(");
    let first = lines[call]
        .split("@tzout_both(ptr ")
        .nth(1)
        .unwrap()
        .split(',')
        .next()
        .unwrap()
        .to_owned();
    assert!(
        lines[call + 1].ends_with(&format!("load ptr, ptr {first}")),
        "{}",
        lines[call + 1]
    );
    assert!(
        lines[call + 2].contains("@objc_storeStrong(ptr "),
        "{}",
        lines[call + 2]
    );
    assert!(
        lines[call + 4].contains("@objc_storeStrong(ptr "),
        "{}",
        lines[call + 4]
    );
}

#[test]
fn retains_a_canonical_i64_result_before_the_writeback() {
    // One symbol with an `i64` result and with an object result (W14): the canonical result is
    // `i64`, which cannot carry the bundle. With an out-parameter its `inttoptr` and retain come
    // before the writeback, whose release could free a result that only the previous object kept
    // alive; without one the order is M01's (writeback, then `inttoptr` and retain).
    let ir = apple(
        &accepts(&with_classes(
            "\
@trusted
extern \"tzout_make\" def make_raw :: ref mut i64 -> i64

@trusted
extern \"tzout_make\" def make :: ref mut Maybe<NSError> -> TzShared

@trusted
extern \"tzout_make\" def make_word :: ref mut i64 -> TzShared

export def run :: i64 = \\() ->
    let mut word = 0
    let mut error: Maybe<NSError> = None
    let raw = make_raw (ref mut word)
    let object = make (ref mut error)
    let other = make_word (ref mut word)
    raw + word
",
        )),
        llvm::Entry::Library,
    );
    // The out-parameter call: inttoptr, retain, then the writeback.
    let lines = body(&ir, "@tz.fn.Main.make(");
    let typed = at(&lines, "call i64 @tzout_make(");
    assert!(
        lines[typed + 1].contains("inttoptr i64 "),
        "{}",
        lines[typed + 1]
    );
    assert!(
        lines[typed + 2].contains("call ptr @objc_retainAutoreleasedReturnValue(ptr "),
        "{}",
        lines[typed + 2]
    );
    assert!(
        lines[typed + 4].contains("call void @objc_storeStrong(ptr "),
        "{}",
        lines[typed + 4]
    );
    // The `ref mut i64` call: the writeback of the scalar, then inttoptr and retain (M01).
    let lines = body(&ir, "@tz.fn.Main.make_word(");
    let word = at(&lines, "call i64 @tzout_make(");
    assert!(
        lines[word + 1].contains("load i64, ptr "),
        "{}",
        lines[word + 1]
    );
    assert!(
        lines[word + 3].contains("inttoptr i64 "),
        "{}",
        lines[word + 3]
    );
    assert!(
        lines[word + 4].contains("call ptr @objc_retainAutoreleasedReturnValue(ptr "),
        "{}",
        lines[word + 4]
    );
}

#[test]
fn the_writeback_is_inside_the_blocking_call() {
    // M10: the written object is autoreleased, and the scheduler of an Objective-C image pops the
    // pool of a tzroutine that gives its thread back. The call and the writeback are one blocking
    // call; the pass that brackets extern calls does not bracket the call a second time.
    let ir = apple(
        &accepts(&with_classes(
            "\
@trusted
extern \"tzout_fail_shared\" def fail_shared :: ref mut Maybe<TzShared> -> bool

def work :: unit -> i64 = \\() ->
    let mut error: Maybe<TzShared> = None
    let failed = fail_shared (ref mut error)
    if failed then 1 else 0

def main :: unit -> i32 = \\() ->
    tzroutine {
        let _n = work ()
    }
    0
",
        )),
        llvm::Entry::Console,
    );
    let lines = body(&ir, "@tz.fn.Main.fail_shared(");
    let call = at(&lines, "@tzout_fail_shared(ptr ");
    assert!(
        lines[call - 1].contains("call void @tsuzuri_tz_blocking_enter()"),
        "{}",
        lines[call - 3..=call + 3].join("\n")
    );
    assert!(
        !lines[call - 2].contains("@tsuzuri_tz_blocking_enter"),
        "{}",
        lines[call - 2]
    );
    assert!(
        lines[call + 2].contains("@objc_storeStrong(ptr "),
        "{}",
        lines[call + 2]
    );
    assert!(
        lines[call + 3].contains("call void @tsuzuri_tz_blocking_exit()"),
        "{}",
        lines[call + 3]
    );
}

#[test]
fn only_an_apple_target_reaches_an_out_parameter() {
    let module = accepts(&with_classes(
        "\
export def run :: bool = \\() ->
    let mut error: Maybe<NSError> = None
    fail (ref mut error)
",
    ));
    let wasm = llvm::emit_target(&module, llvm::Entry::Library, true).unwrap_err();
    assert_eq!(wasm.kind, Some(DiagnosticKind::AbiNativeOnly.id()));
    assert_eq!(wasm.code, "E1008");
    for triple in [Triple::X86_64LinuxGnu, Triple::Aarch64LinuxGnu] {
        let _guard = PlatformScope::enter(Platform::new(Some(triple)));
        let other = llvm::emit(&module, llvm::Entry::Library).unwrap_err();
        assert_eq!(other.kind, Some(DiagnosticKind::AbiAppleOnly.id()));
        assert_eq!(other.code, "E1008");
    }
}

#[test]
fn the_header_passes_a_pointer_to_the_object_pointer() {
    let module = accepts(
        "\
@trusted
extern class NSObject : ObjC.Object

@trusted
extern class NSError : NSObject

@trusted
extern def tzout_write :: ref mut Maybe<NSError> -> bool
",
    );
    let _guard = PlatformScope::enter(Platform::new(Some(Triple::Aarch64AppleDarwin)));
    let header = llvm::header(&module);
    let line = header
        .lines()
        .find(|line| line.contains("tzout_write("))
        .unwrap_or_else(|| panic!("{header}"));
    assert!(line.contains("*arg0)"), "{line}");
    assert!(line.contains("tz_handle_"), "{line}");
}
