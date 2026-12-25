//! M04 Phase 1 + Phase 2: Objective-C / Apple C Blocks (`ObjC.Block<F>`, `ObjC.block`,
//! `ObjC.dup_block`, `ObjC.call`, Block arguments on `extern def` / `extern class` /
//! `extern class export`, and Block results via `objc_retainBlock`).

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use tsuzuri::check::CheckedModule;
use tsuzuri::check::effects::{self, Effect, EffectSet};
use tsuzuri::diagnostic::{Diagnostic, DiagnosticKind};
use tsuzuri::target::{Platform, PlatformScope, Triple};
use tsuzuri::{analyze, llvm};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_tsuzuri")
}

fn temp_project(label: &str, files: &[(&str, &str)]) -> PathBuf {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let root = std::env::temp_dir().join(format!(
        "tsuzuri-m04-{label}-{}-{}",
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

const NSOBJECT: &str = "\
@trusted
extern class NSObject : ObjC.Object {
    class \"new\" new_ :: unit -> Self
}
";

#[test]
fn rejects_invalid_block_types_positions_and_call_forms() {
    // Non-function type argument to `ObjC.Block<T>` (`E1005` `objc_block_not_function`), even inside `Anchor` or generic records.
    rejects(
        "def f :: ObjC.Block<i64> -> unit = \\_b -> ()\n",
        DiagnosticKind::ObjcBlockNotFunction,
    );
    rejects(
        "def f :: Anchor<ObjC.Block<i64>> -> unit = \\_a -> ()\n",
        DiagnosticKind::ObjcBlockNotFunction,
    );
    rejects(
        "record Holder<'a> { item: Maybe<ObjC.Block<'a>> }\ndef f :: Holder<i64> -> unit = \\_h -> ()\n",
        DiagnosticKind::ObjcBlockNotFunction,
    );

    // First parameter of `f` in `ObjC.block f key` is not `i64` (`E1003` `objc_block_function_type`).
    rejects(
        "def bad :: i32 -> unit = \\_x -> ()\ndef make :: unit -> ObjC.Block<(unit -> unit)> = \\() -> ObjC.block bad 0\n",
        DiagnosticKind::ObjcBlockFunctionType,
    );

    // Lambda, partial application, local function, or generic function in `ObjC.block` (`E1008` `fnptr_argument`).
    rejects(
        "def make :: unit -> ObjC.Block<(unit -> unit)> = \\() -> ObjC.block (\\_tok -> ()) 0\n",
        DiagnosticKind::FnptrArgument,
    );
    rejects(
        "def add :: i64 -> i64 -> i64 = \\a b -> a + b\ndef make :: unit -> ObjC.Block<(unit -> i64)> = \\() -> ObjC.block (add 1) 0\n",
        DiagnosticKind::FnptrArgument,
    );
    rejects(
        "def poly :: 'a -> 'a = \\x -> x\ndef make :: unit -> ObjC.Block<(unit -> i64)> = \\() -> ObjC.block poly 0\n",
        DiagnosticKind::FnptrArgument,
    );

    // Unsupported types in `F` (`@c_layout` struct by value, buffer, object result) -> `E1008` `objc_block_type`.
    rejects(
        "@c_layout\nrecord Pair { a: f64, b: f64 }\ndef f :: ObjC.Block<(Pair -> unit)> -> unit = \\_b -> ()\n",
        DiagnosticKind::ObjcBlockType,
    );
    rejects(
        "def f :: ObjC.Block<(ref string -> unit)> -> unit = \\_b -> ()\n",
        DiagnosticKind::ObjcBlockType,
    );
    rejects(
        &format!("{NSOBJECT}\ndef f :: ObjC.Block<(unit -> NSObject)> -> unit = \\_b -> ()\n"),
        DiagnosticKind::ObjcBlockType,
    );

    // Owned `ObjC.Block<F>` as `extern def` or member argument -> `E1008` `objc_owned_object_argument`.
    rejects(
        "@trusted\nextern \"take_blk\" def take_blk :: ObjC.Block<(unit -> unit)> -> unit\n",
        DiagnosticKind::ObjcOwnedObjectArgument,
    );

    // `export def`, `@c_layout` field, `FnPtr`, and `extern view` -> `E1008` `objc_object_position`.
    rejects(
        "export def exp_blk :: ObjC.Block<(unit -> unit)> -> i64 = \\_b -> 0\n",
        DiagnosticKind::ObjcObjectPosition,
    );
    rejects(
        "@c_layout\nrecord Bad { b: ObjC.Block<(unit -> unit)> }\n",
        DiagnosticKind::ObjcObjectPosition,
    );
    rejects(
        "def f :: FnPtr<(ref ObjC.Block<(unit -> unit)> -> unit)> -> unit = \\_p -> ()\n",
        DiagnosticKind::ObjcObjectPosition,
    );
    rejects(
        "record Wrap { b: ObjC.Block<(unit -> unit)> }\n@trusted\nextern view def read_wrap :: ExternAddr -> Wrap\n",
        DiagnosticKind::ObjcObjectPosition,
    );

    // `ObjC.call` used as function value or partially applied -> `E1008` `objc_block_not_called`.
    rejects(
        "def f :: ref ObjC.Block<(i64 -> i64 -> i64)> -> (i64 -> i64) = \\b -> ObjC.call b 1\n",
        DiagnosticKind::ObjcBlockNotCalled,
    );
    rejects(
        "def f :: unit -> i64 = \\() ->\n    let _g: ref ObjC.Block<(i64 -> i64)> -> (i64 -> i64) = ObjC.call\n    0\n",
        DiagnosticKind::ObjcBlockNotCalled,
    );

    // Expected signature mismatch (`E1003` `type_mismatch`).
    rejects(
        "def step :: i64 -> i64 -> unit = \\_t _x -> ()\ndef make :: unit -> ObjC.Block<(i32 -> unit)> = \\() -> ObjC.block step 0\n",
        DiagnosticKind::TypeMismatch,
    );
}

#[test]
fn enforces_non_copy_send_sync_and_capture_rules() {
    // Not Copy: using an owned Block twice fails ownership checking.
    let err = check_err(
        "def tick :: i64 -> unit = \\_t -> ()\ndef twice :: unit -> ObjC.Block<(unit -> unit)> * ObjC.Block<(unit -> unit)> = \\() ->\n    let b = ObjC.block tick 0\n    (b, b)\n",
    );
    assert_eq!(err.code, "E1012");

    // Staged function with intermediate `let` returning a closure cannot be passed to `ObjC.block` (`E1008` `fnptr_argument`).
    rejects(
        "def staged_let :: i64 -> (unit -> i64) = \\tok ->\n    let y = tok + 1\n    \\() -> y\ndef bad :: unit -> i64 = \\() ->\n    let b = ObjC.block staged_let 0\n    ObjC.call (ref b) ()\n",
        DiagnosticKind::FnptrArgument,
    );
    // Reusable function cannot capture `ObjC.Block<F>` (`E1005` `capture_exclusive_in_reusable_function`).
    rejects(
        "def tick :: i64 -> unit = \\_t -> ()\ndef bad :: unit -> (unit -> unit) = \\() ->\n    let b = ObjC.block tick 0\n    \\() -> ObjC.call (ref b) ()\n",
        DiagnosticKind::CaptureExclusiveInReusableFunction,
    );

    // `Send` and `Sync`: moving into `tzroutine` and `Owned.function`, and sharing via `Arc`, all succeed!
    let src = "\
def tick :: i64 -> i64 -> i64 = \\tok x -> tok + x

def send_and_share :: unit -> i64 = \\() ->
    let b1 = ObjC.block tick 10
    let b2 = ObjC.dup_block (ref b1)
    let shared = Arc.new b1
    let shared2 = Arc.share (ref shared)
    let ch: Channel<i64> = Channel.make 1
    let sig = Channel.share ch
    tzroutine {
        let v1 = ObjC.call (Arc.get (ref shared2)) 5
        let v2 = ObjC.call (ref b2) 7
        Channel.send sig (v1 + v2)
    }
    let once_fn = Owned.function (\\() -> ObjC.call (Arc.get (ref shared)) 1)
    let v3 = Owned.call (ref once_fn) ()
    match Channel.recv ch with
    | Maybe.Some s -> s + v3
    | Maybe.None -> -1
";
    let module = accepts(src);
    let summary = effects::summarize(
        &module,
        effects::Options::new(effects::Scope::All, EffectSet::ALL),
    )
    .unwrap();
    let fn_id = module
        .functions
        .iter()
        .position(|f| f.name == "send_and_share")
        .unwrap();
    let fn_effects = summary.summary(fn_id).effects;
    assert!(fn_effects.contains(Effect::Extern));
    assert!(fn_effects.contains(Effect::Alloc));
}

#[test]
fn emits_clang_compatible_literal_descriptors_wrappers_and_phase2_calls() {
    // Pure C Block program (no ObjC classes/selectors/`objc_retainBlock`) emits NO Objective-C
    // module flags (`!llvm::uses_objc(&ir)`), coexists with user `_Block_copy`, and shares one
    // descriptor for two Blocks of identical signature while keeping `FnPtr.of` and `ObjC.block`
    // wrappers distinct.
    let c_only_src = "\
@trusted
extern \"_Block_copy\" def user_raw_block_copy :: i64 -> i64

@trusted
extern \"c_submit\" def c_submit :: ref ObjC.Block<(unit -> unit)> -> Maybe<ref ObjC.Block<(unit -> unit)>> -> unit

def on_tick_a :: i64 -> unit = \\_tok -> ()
def on_tick_b :: i64 -> unit = \\_tok -> ()

export def run_c_blocks :: i64 -> i64 = \\tok ->
    let fp: FnPtr<(i64 -> unit)> = FnPtr.of on_tick_a
    let _ = fp
    let b1 = ObjC.block on_tick_a tok
    let b2 = ObjC.block on_tick_b tok
    c_submit (ref b1) (Maybe.Some (ref b2))
    c_submit (ref b1) Maybe.None
    user_raw_block_copy 0
";
    let c_mod = accepts(c_only_src);
    let c_ir = apple(&c_mod, llvm::Entry::Library);
    assert!(
        !llvm::uses_objc(&c_ir),
        "Block-only program must not carry Objective-C module flags or force -lobjc:\n{c_ir}"
    );
    assert!(
        c_ir.contains("@_NSConcreteStackBlock = external global ptr"),
        "{c_ir}"
    );
    assert!(c_ir.contains("store i32 -1073741824, ptr "), "{c_ir}");
    assert_eq!(
        c_ir.matches("@tz.objc.block.descriptor.").count(),
        3,
        "1 def + 2 uses of descriptor.0:\n{c_ir}"
    );
    assert!(
        c_ir.contains(
            "@tz.objc.block.signature.0 = private unnamed_addr constant [6 x i8] c\"v8@?0\\00\""
        ),
        "{c_ir}"
    );
    assert!(
        c_ir.contains("@tz.objc.block.descriptor.0 = private unnamed_addr constant { i64, i64, ptr, ptr } { i64 0, i64 40, ptr @tz.objc.block.signature.0, ptr @tz.objc.block.layout }"),
        "{c_ir}"
    );
    // Single `_Block_copy` declaration even when user also declared `extern "_Block_copy"`.
    assert_eq!(
        c_ir.lines()
            .filter(|l| l.starts_with("declare ") && l.contains("@_Block_copy("))
            .count(),
        1,
        "{c_ir}"
    );
    assert_eq!(
        c_ir.lines()
            .filter(|l| l.starts_with("declare ") && l.contains("@_Block_release("))
            .count(),
        1,
        "{c_ir}"
    );
    // `on_tick_a` gets BOTH `@tz.callback.Main.on_tick_a` (`FnPtr.of`) and `@tz.callback.objc-block.Main.on_tick_a` (`ObjC.block`).
    assert!(
        c_ir.contains("define internal void @tz.callback.Main.on_tick_a(i64 %arg0)"),
        "{c_ir}"
    );
    let blk_wrap = body(&c_ir, "@tz.callback.objc-block.Main.on_tick_a");
    assert!(
        blk_wrap
            .iter()
            .any(|l| l.contains("getelementptr inbounds i8, ptr %block, i64 32")),
        "{blk_wrap:#?}"
    );

    // Full Objective-C + Phase 2 (`enumerate` signature `"v32@?0@8Q16^B24"`, `+0` `objc_retainBlock`
    // vs `@returns_retained`, M03 IMP taking `ref ObjC.Block<F>`, nested Block `M14` D10, and `ObjC.call`).
    let full_src = format!(
        "{NSOBJECT}\
@trusted
extern \"host_get_plus0_block\" def host_get_plus0_block :: unit -> ObjC.Block<(i64 -> i64)>

@trusted
@returns_retained
extern \"host_new_plus1_block\" def host_new_plus1_block :: unit -> Maybe<ObjC.Block<(i64 -> i64)>>

@trusted
extern \"TzFetcher\" class export Fetcher : NSObject {{
    \"fetchWithCompletion:\" fetch :: ref ObjC.Block<(bool -> unit)> -> unit = on_fetch
}}

def on_fetch :: ref Fetcher -> i64 -> ref ObjC.Block<(bool -> unit)> -> unit = \\_self _tok done ->
    let copy = ObjC.dup_block done
    ObjC.call (ref copy) true

def on_enum :: i64 -> Maybe<ref ObjC.Object> -> i64u -> ref mut bool -> unit = \\_tok _obj idx stop ->
    if idx == 1i64u then
        deref stop = true
    else
        ()

def on_nested :: i64 -> ref ObjC.Block<(i64 -> i64)> -> i64 = \\_tok inner ->
    ObjC.call inner 21

export def exercise_phase2 :: i64 -> i64 = \\tok ->
    let eb = ObjC.block on_enum tok
    let mut stop = false
    ObjC.call (ref eb) Maybe.None 1i64u (ref mut stop)
    let b0 = host_get_plus0_block ()
    let _ = host_new_plus1_block ()
    let nb = ObjC.block on_nested tok
    ObjC.call (ref nb) (ref b0)
"
    );
    let full_mod = accepts(&full_src);
    let full_ir = apple(&full_mod, llvm::Entry::Library);
    assert!(llvm::uses_objc(&full_ir), "{full_ir}");
    assert!(full_ir.contains("c\"v32@?0@8Q16^B24\\00\""), "{full_ir}");
    assert!(full_ir.contains("c\"q16@?0@?8\\00\""), "{full_ir}");
    assert!(full_ir.contains("c\"v24@0:8@?16\\00\""), "{full_ir}");
    // Only `host_get_plus0_block` calls `@objc_retainBlock`, NOT `@returns_retained` `host_new_plus1_block`!
    assert_eq!(
        full_ir.matches("call ptr @objc_retainBlock(").count(),
        1,
        "{full_ir}"
    );
    // `on_enum` wrapper reads 1-byte `i8` for `ref mut bool` and writes back `zext i1 ... to i8`.
    let enum_wrap = body(&full_ir, "@tz.callback.objc-block.Main.on_enum");
    assert!(
        enum_wrap.iter().any(|l| l.contains("load i8, ptr %arg2")),
        "{enum_wrap:#?}"
    );
    assert!(
        enum_wrap.iter().any(|l| l.contains("store i8 ")),
        "{enum_wrap:#?}"
    );
}

#[test]
fn gates_wasm_linux_trap_return_and_domain() {
    let src = "\
def tick :: i64 -> unit = \\_tok -> ()
def main :: unit -> i32 = \\() ->
    let b = ObjC.block tick 0
    ObjC.call (ref b) ()
    0
";
    let module = accepts(src);
    let ir = apple(&module, llvm::Entry::Console);
    // Console entry with `ObjC.block` alone still emits `@tz.main.done` W12 guard!
    assert!(ir.contains("@tz.main.done = internal global i32 0"), "{ir}");

    let wasm_err = llvm::emit_target(&module, llvm::Entry::Library, true).unwrap_err();
    assert_eq!(wasm_err.kind, Some(DiagnosticKind::AbiNativeOnly.id()));

    {
        let _guard = PlatformScope::enter(Platform::new(Some(Triple::X86_64LinuxGnu)));
        let linux_err = llvm::emit(&module, llvm::Entry::Library).unwrap_err();
        assert_eq!(linux_err.kind, Some(DiagnosticKind::AbiAppleOnly.id()));
    }

    // Even a function that only holds `None : Maybe<ObjC.Block<...>>` without calling `ObjC.block`
    // is gated on non-Apple targets and on `--trap-mode return`.
    let none_only = "\
def hold :: unit -> i32 = \\() ->
    let m: Maybe<ObjC.Block<(unit -> unit)>> = Maybe.None
    match m with
    | Maybe.Some _ -> 1
    | Maybe.None -> 0
def main :: unit -> i32 = \\() -> hold ()
";
    let none_mod = accepts(none_only);
    let wasm_err2 = llvm::emit_target(&none_mod, llvm::Entry::Library, true).unwrap_err();
    assert_eq!(wasm_err2.kind, Some(DiagnosticKind::AbiNativeOnly.id()));

    let root = temp_project("trap-ret", &[("Main.tz", none_only)]);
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
    let out = format!(
        "{}{}",
        String::from_utf8_lossy(&trap_ret.stdout),
        String::from_utf8_lossy(&trap_ret.stderr)
    );
    assert!(out.contains("\"option_conflict\""), "{out}");
    let _ = fs::remove_dir_all(&root);

    // Ownership edge cases:
    // 1. Clang's `ObjCMethodDecl::getMethodFamily` excludes `BlockPointerType` (`isObjCObjectPointerType()`
    //    is false), so `copyHandler`, `newOptHandler`, and `initHandler` returning `ObjC.Block<F>` are
    //    all `+0` (`objc_retainBlock`), while explicit `@returns_retained` suppresses `objc_retainBlock`.
    // 2. Exception boundary returning `+0` `Result<ObjC.Block<F>, ObjC.Exception>` retains inside the
    //    helper's blocking interval (`@objc_retainBlock` before `tsuzuri_tz_blocking_exit`).
    // 3. `+0` Block return with an object out-parameter (`ref mut Maybe<NSError>`) retains BEFORE
    //    `@objc_storeStrong` writeback, both for direct `ptr` returns and canonical `i64` returns.
    // 4. `@returns_retained` Block return on `extern def` without other ObjC keeps `!has_objc`.
    let pure_retained = accepts(
        "\
@trusted
@returns_retained
extern \"c_new_block\" def c_new_block :: unit -> ObjC.Block<(i64 -> i64)>
export def use_retained :: i64 = \\() ->
    let b = c_new_block ()
    ObjC.call (ref b) 7
",
    );
    let pure_retained_ir = apple(&pure_retained, llvm::Entry::Library);
    assert!(!llvm::uses_objc(&pure_retained_ir), "{pure_retained_ir}");
    assert!(
        !pure_retained_ir.contains("@objc_retainBlock"),
        "{pure_retained_ir}"
    );

    let edge_mod = accepts(
        "\
@trusted
extern class NSObject : ObjC.Object
@trusted
extern class NSError : NSObject
@trusted
extern class TzFactory : NSObject {
    class \"copyHandler\" copy_handler :: unit -> ObjC.Block<(i64 -> i64)>
    class \"newOptHandler\" new_opt_handler :: unit -> Maybe<ObjC.Block<(i64 -> i64)>>
    @returns_retained
    class \"copyRetained\" copy_borrowed :: unit -> ObjC.Block<(i64 -> i64)>
    \"initHandler\" init_handler :: unit -> ObjC.Block<(i64 -> i64)>
    class \"riskyHandler\" risky_handler :: unit -> Result<ObjC.Block<(i64 -> i64)>, ObjC.Exception>
    class \"handlerWithError:\" handler_err :: ref mut Maybe<NSError> -> ObjC.Block<(i64 -> i64)>
}
@trusted
extern \"c_canon_blk\" def c_canon_i64 :: ref mut Maybe<NSError> -> i64
@trusted
extern \"c_canon_blk\" def c_canon_blk :: ref mut Maybe<NSError> -> ObjC.Block<(i64 -> i64)>
@trusted
extern \"c_risky_blk\" def c_risky_blk :: unit -> Result<ObjC.Block<(i64 -> i64)>, ObjC.Exception>

def unit_implicit :: i64 -> i64 = \\tok -> tok + 1
def unit_explicit :: i64 -> unit -> i64 = \\tok () -> tok + 2
def unit_staged :: i64 -> (unit -> i64) = \\tok -> (\\() -> tok + 3)

export def test_unit_blocks :: i64 = \\() ->
    let b1 = ObjC.block unit_implicit 10
    let b2 = ObjC.block unit_explicit 20
    let b3 = ObjC.block unit_staged 30
    ObjC.call (ref b1) () + ObjC.call (ref b2) () + ObjC.call (ref b3) ()

def test_family :: ref TzFactory -> i64 = \\f ->
    let a = TzFactory.copy_handler ()
    let _ = TzFactory.new_opt_handler ()
    let c = TzFactory.init_handler f
    ObjC.call (ref a) 1 + ObjC.call (ref c) 2

export def test_borrowed_override :: i64 = \\() ->
    let b = TzFactory.copy_borrowed ()
    ObjC.call (ref b) 3

export def test_boundary_and_out :: i64 = \\() ->
    tzroutine { () }
    let r1 = match TzFactory.risky_handler () with
        | Result.Ok b -> ObjC.call (ref b) 4
        | Result.Error _ -> 0
    let r1b = match c_risky_blk () with
        | Result.Ok b -> ObjC.call (ref b) 4
        | Result.Error _ -> 0
    let mut e1: Maybe<NSError> = Maybe.None
    let b2 = TzFactory.handler_err (ref mut e1)
    let mut e2: Maybe<NSError> = Maybe.None
    let _ = c_canon_i64 (ref mut e2)
    let b3 = c_canon_blk (ref mut e2)
    r1 + r1b + ObjC.call (ref b2) 5 + ObjC.call (ref b3) 6
",
    );
    let edge_ir = apple(&edge_mod, llvm::Entry::Library);
    // `test_family`: `copy_handler`, `new_opt_handler`, and `init_handler` are all `+0` under
    // Clang ARC (`BlockPointerType` has no method family): 3 `objc_retainBlock` calls.
    let (_, fam_rest) = edge_ir.split_once("@tz.fn.Main.test_family(").unwrap();
    let (fam_body, _) = fam_rest.split_once("\n}\n").unwrap();
    assert_eq!(
        fam_body.matches("@objc_retainBlock(").count(),
        3,
        "{fam_body}"
    );
    // `@returns_retained` suppresses `objc_retainBlock` (0 calls).
    let (_, ovr_rest) = edge_ir
        .split_once("@tz.fn.Main.test_borrowed_override(")
        .unwrap();
    let (ovr_body, _) = ovr_rest.split_once("\n}\n").unwrap();
    assert_eq!(
        ovr_body.matches("@objc_retainBlock(").count(),
        0,
        "{ovr_body}"
    );
    // Exception boundary helper retains the +0 Block inside its `ok:` block BEFORE `blocking_exit`.
    let (_, bnd_rest) = edge_ir
        .split_once("define internal { i1, ptr, ptr } @tz.objc.boundary.0(")
        .unwrap();
    let (bnd_body, _) = bnd_rest.split_once("\n}\n").unwrap();
    let (_, ok_part) = bnd_body.split_once("\nok:\n").unwrap();
    let retain_pos = ok_part.find("@objc_retainBlock(").expect(ok_part);
    let exit_pos = ok_part.find("@tsuzuri_tz_blocking_exit()").expect(ok_part);
    assert!(retain_pos < exit_pos, "{bnd_body}");
    // In `test_boundary_and_out`: `risky_handler` has 0 caller-side `objc_retainBlock`, while
    // `handler_err` (ptr) and `c_canon_blk` (canonical i64) each retain BEFORE `@objc_storeStrong`.
    let (_, out_rest) = edge_ir
        .split_once("@tz.fn.Main.test_boundary_and_out(")
        .unwrap();
    let (out_body, _) = out_rest.split_once("\n}\n").unwrap();
    assert_eq!(
        out_body.matches("@objc_retainBlock(").count(),
        1,
        "{out_body}"
    );
    assert!(
        out_body.find("@objc_retainBlock(").unwrap() < out_body.find("@objc_storeStrong(").unwrap(),
        "{out_body}"
    );
    let (_, canon_rest) = edge_ir
        .split_once(
            "define internal fastcc %\"tz.record.ObjC.Block[fn[i64->i64]]\" @tz.fn.Main.c_canon_blk(",
        )
        .unwrap();
    let (canon_body, _) = canon_rest.split_once("\n}\n").unwrap();
    assert_eq!(
        canon_body.matches("@objc_retainBlock(").count(),
        1,
        "{canon_body}"
    );
    assert!(
        canon_body.find("@objc_retainBlock(").unwrap()
            < canon_body.find("@objc_storeStrong(").unwrap(),
        "{canon_body}"
    );
    // Zero-argument Block wrappers handle both `i64 -> R` (1 Tsuzuri arg) and `i64 -> unit -> R` (passes `i8 0`).
    let (_, wrap_imp_rest) = edge_ir
        .split_once("@tz.callback.objc-block.Main.unit_implicit(ptr %block)")
        .unwrap();
    let (wrap_imp_body, _) = wrap_imp_rest.split_once("\n}\n").unwrap();
    assert!(
        wrap_imp_body.contains("call fastcc i64 @tz.fn.Main.unit_implicit(i64 "),
        "{wrap_imp_body}"
    );
    let (_, wrap_exp_rest) = edge_ir
        .split_once("@tz.callback.objc-block.Main.unit_explicit(ptr %block)")
        .unwrap();
    let (wrap_exp_body, _) = wrap_exp_rest.split_once("\n}\n").unwrap();
    assert!(wrap_exp_body.contains(", i8 0)"), "{wrap_exp_body}");
    // `extern def` boundary `c_risky_blk` also retains inside `@tz.objc.boundary.1` before `blocking_exit`.
    let (_, bnd1_rest) = edge_ir
        .split_once("define internal { i1, ptr, ptr } @tz.objc.boundary.1(")
        .unwrap();
    let (bnd1_body, _) = bnd1_rest.split_once("\n}\n").unwrap();
    let (_, ok1_part) = bnd1_body.split_once("\nok:\n").unwrap();
    assert!(
        ok1_part.find("@objc_retainBlock(").unwrap()
            < ok1_part.find("@tsuzuri_tz_blocking_exit()").unwrap(),
        "{bnd1_body}"
    );
}

#[test]
fn gd27_parallel_emission_preserves_block_state_and_signatures() {
    let prog_one = r#"
def add :: i64 -> i64 -> i64 = \token n -> token + n

def through_block :: i64 -> i64 = \n ->
    let block: ObjC.Block<(i64 -> i64)> = ObjC.block add n
    ObjC.call (ref block) 1

def main :: Array<string> -> i32 = \_args ->
    let mut ages: Map<i64, i64> = Map.empty()
    ages = Map.insert 1 41 ages
    match Map.get 1 (ref ages) with
    | Some age -> do! IO.puts $"{through_block age}"
    | None -> do! IO.puts "none"
    0
"#;
    let prog_two = r#"
@trusted
extern class NSObject : ObjC.Object {
    class "new" make :: unit -> Self
    hash :: unit -> i64u
}
@trusted
extern "_Block_signature" def signature_f :: ref ObjC.Block<(f64 -> f64)> -> i64
@trusted
extern "_Block_signature" def signature_i :: ref ObjC.Block<(i64 -> i64)> -> i64
@trusted
extern "puts" def puts :: i64 -> i32

def half :: i64 -> f64 -> f64 = \_token x -> x / 2.0
def add :: i64 -> i64 -> i64 = \token n -> token + n

def first :: unit -> unit = \() ->
    let object = NSObject.make ()
    let block: ObjC.Block<(f64 -> f64)> = ObjC.block half 0
    if NSObject.hash (ref object) > 0i64u then
        let _ = puts (signature_f (ref block))
        ()

def second :: unit -> unit = \() ->
    let block: ObjC.Block<(i64 -> i64)> = ObjC.block add 1
    let _ = puts (signature_i (ref block))
    ()

def main :: Array<string> -> i32 = \_args ->
    let mut ages: Map<i64, i64> = Map.empty()
    ages = Map.insert 1 41 ages
    match Map.get 1 (ref ages) with
    | Some age -> do! IO.puts $"{age}"
    | None -> do! IO.puts "none"
    first ()
    second ()
    0
"#;
    for (label, source, expected_descs) in [("one", prog_one, 1usize), ("two", prog_two, 2usize)] {
        let module = accepts(source);
        let _plat = PlatformScope::enter(Platform::new(Some(Triple::Aarch64AppleDarwin)));
        let sequential = llvm::emit(&module, llvm::Entry::Console).unwrap();
        let parallel = {
            let _cli = tsuzuri::parallel::CommandLineScope::enter();
            llvm::emit(&module, llvm::Entry::Console).unwrap()
        };
        assert_eq!(parallel, sequential, "GD27 {label} parallel vs sequential");
        for idx in 0..expected_descs {
            let marker = format!("@tz.objc.block.descriptor.{idx} =");
            assert_eq!(
                parallel.matches(&marker).count(),
                1,
                "GD27 {label} missing or duplicate {marker}"
            );
        }
    }
}
