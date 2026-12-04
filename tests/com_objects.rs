//! Integration tests for W26 COM objects in Tsuzuri (Phases 1–3):
//! `I.Methods`, `Com.object` (single & multi-interface), `Com.anchor_error`, expanded callback
//! types (`ref J`, `Maybe<ref J>`, `ref mut T`, `Result<J, i32>`, `@c_layout` `ref R` / `ref mut R`,
//! by-value `@c_layout R`, `@count` `ref mut [i16u]` / `ref mut [R]`), deterministic vtable/thunk/
//! `IUnknown` IR, and diagnostics.

use tsuzuri::check::{Builtin, CheckedModule, Type};
use tsuzuri::llvm::{self, Entry};
use tsuzuri::target::{Platform, PlatformScope, Triple};

fn analyze_ok(source: &str) -> CheckedModule {
    tsuzuri::analyze(source).unwrap_or_else(|err| {
        panic!(
            "expected success, got {} ({:?}): {}",
            err.code, err.kind, err.message
        )
    })
}

fn analyze_err(source: &str) -> tsuzuri::diagnostic::Diagnostic {
    tsuzuri::analyze(source).expect_err("expected compilation error")
}

fn analyze_modules_ok(modules: &[(&str, &str)]) -> CheckedModule {
    tsuzuri::analyze_modules(modules).unwrap_or_else(|err| {
        panic!(
            "expected success, got {} ({:?}): {}",
            err.code, err.kind, err.message
        )
    })
}

fn analyze_modules_err(modules: &[(&str, &str)]) -> tsuzuri::diagnostic::Diagnostic {
    tsuzuri::analyze_modules(modules).expect_err("expected compilation error")
}

#[test]
fn methods_record_follows_the_interface() {
    let source = r#"
@trusted
extern interface IBase : Com.IUnknown "11111111-2222-4333-8444-555555555555" {
    reset :: unit -> i32
}

@trusted
extern interface ITicker : IBase "1c3f6a52-9b0d-4e7a-8f21-5d6c7b8a9e03" {
    tick :: i32 -> i32
    last :: ref mut i32 -> i32
}

def on_reset :: ref ITicker -> i64 -> i32 = \_self _tok -> 0
def on_tick :: ref ITicker -> i64 -> i32 -> i32 = \_self _tok step -> step
def on_last :: ref ITicker -> i64 -> ref mut i32 -> i32 = \_self _tok out ->
    deref out = 7
    0

def main :: unit -> i32 = \() ->
    let m: ITicker.Methods = ITicker.Methods {
        last: FnPtr.of on_last,
        tick: FnPtr.of on_tick,
        reset: FnPtr.of on_reset,
    }
    // `I.Methods` is Copy: passing to two `Com.object` calls works without move errors.
    let _a: ITicker = Com.object 1 m
    let _b: ITicker = Com.object 2 m
    0
"#;
    let module = analyze_ok(source);
    let rec = module
        .records
        .iter()
        .find(|r| r.name == "Main.ITicker.Methods")
        .expect("synthesized Main.ITicker.Methods record");
    assert_eq!(rec.com_methods_for.as_deref(), Some("Main.ITicker"));
    let field_names: Vec<&str> = rec.fields.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(field_names, vec!["reset", "tick", "last"]);
    // `reset :: unit -> i32` drops the `unit` param in `FnPtr<(ref ITicker -> i64 -> i32)>`.
    let Type::FnPtr(ref reset_fn) = rec.fields[0].1 else {
        panic!("expected FnPtr");
    };
    let Type::Function(ref reset_params, ref reset_ret) = **reset_fn else {
        panic!("expected Function");
    };
    assert_eq!(reset_params.len(), 2);
    assert_eq!(**reset_ret, Type::I32);
}

#[test]
fn methods_name_is_reserved_and_cross_module_visibility_matches_interface() {
    let err = analyze_err(
        r#"
@trusted
extern interface IBad : Com.IUnknown "1c3f6a52-9b0d-4e7a-8f21-5d6c7b8a9e03" {
    Methods :: unit -> i32
}
def main :: unit -> i32 = \() -> 0
"#,
    );
    assert_eq!(err.code, "E1001");
    assert_eq!(err.kind, Some("interface_member_reserved"));

    // Cross-module public interface: `Api.ITicker.Methods` resolves cleanly.
    let ok = analyze_modules_ok(&[
        (
            "Api.tz",
            r#"
@trusted
extern interface ITicker : Com.IUnknown "1c3f6a52-9b0d-4e7a-8f21-5d6c7b8a9e03" {
    tick :: i32 -> i32
}
"#,
        ),
        (
            "Main.tz",
            r#"
def on_tick :: ref Api.ITicker -> i64 -> i32 -> i32 = \_self _tok x -> x
def main :: unit -> i32 = \() ->
    let _t: Api.ITicker = Com.object 1 (Api.ITicker.Methods { tick: FnPtr.of on_tick })
    0
"#,
        ),
    ]);
    assert!(ok.com.interfaces.contains_key("Api.ITicker"));

    // Cross-module private interface: `Api.ISecret.Methods` is rejected as private (`E1022`).
    let priv_err = analyze_modules_err(&[
        (
            "Api.tz",
            r#"
@trusted
private extern interface ISecret : Com.IUnknown "1c3f6a52-9b0d-4e7a-8f21-5d6c7b8a9e03" {
    tick :: i32 -> i32
}
"#,
        ),
        (
            "Main.tz",
            r#"
def on_tick :: ref Api.ISecret -> i64 -> i32 -> i32 = \_self _tok x -> x
def main :: unit -> i32 = \() ->
    let _t = Api.ISecret.Methods { tick: FnPtr.of on_tick }
    0
"#,
        ),
    ]);
    assert_eq!(priv_err.code, "E1022");
}

#[test]
fn com_object_diagnostics_and_abi_restrictions() {
    // 0-method `IEmpty.Methods` still cannot cross `export def` ABI (`E1008`).
    let abi_err = analyze_err(
        r#"
@trusted
extern interface IEmpty : Com.IUnknown "1c3f6a52-9b0d-4e7a-8f21-5d6c7b8a9e03" {
}
export def bad :: IEmpty.Methods -> i32 = \_m -> 0
"#,
    );
    assert_eq!(abi_err.code, "E1008");

    // Non-Methods argument to `Com.object` -> `E1005` (`com_target_not_interface`).
    let non_iface = analyze_err(
        r#"
def main :: unit -> i32 = \() ->
    let _x: i32 = Com.object 1 42
    0
"#,
    );
    assert_eq!(non_iface.code, "E1005");
    assert_eq!(non_iface.kind, Some("com_target_not_interface"));

    // Direct call requirement for `Com.object`.
    let partial = analyze_err(
        r#"
@trusted
extern interface ITicker : Com.IUnknown "1c3f6a52-9b0d-4e7a-8f21-5d6c7b8a9e03" {
    tick :: i32 -> i32
}
def main :: unit -> i32 = \() ->
    let _f: ITicker.Methods -> ITicker = Com.object 1
    0
"#,
    );
    assert_eq!(partial.code, "E1008");
    assert_eq!(partial.kind, Some("com_builtin_not_called"));

    // Phase 2: duplicate interface in tuple -> `E1008` (`com_duplicate_interface`).
    let dup = analyze_err(
        r#"
@trusted
extern interface IA : Com.IUnknown "11111111-1111-4111-8111-111111111111" {
    a :: i32 -> i32
}
def fa :: ref IA -> i64 -> i32 -> i32 = \_s _t x -> x
def main :: unit -> i32 = \() ->
    let m = IA.Methods { a: FnPtr.of fa }
    let _obj: IA = Com.object 1 (m, m)
    0
"#,
    );
    assert_eq!(dup.code, "E1008");
    assert_eq!(dup.kind, Some("com_duplicate_interface"));

    // Phase 2: base and derived in same tuple -> `E1008` (`com_redundant_interface`).
    let redundant = analyze_err(
        r#"
@trusted
extern interface IBase : Com.IUnknown "11111111-1111-4111-8111-111111111111" {
    a :: i32 -> i32
}
@trusted
extern interface IDerived : IBase "22222222-2222-4222-8222-222222222222" {
    b :: i32 -> i32
}
def fa_base :: ref IBase -> i64 -> i32 -> i32 = \_s _t x -> x
def fa_der :: ref IDerived -> i64 -> i32 -> i32 = \_s _t x -> x
def fb_der :: ref IDerived -> i64 -> i32 -> i32 = \_s _t x -> x
def main :: unit -> i32 = \() ->
    let mb = IBase.Methods { a: FnPtr.of fa_base }
    let md = IDerived.Methods { a: FnPtr.of fa_der, b: FnPtr.of fb_der }
    let _obj: IDerived = Com.object 1 (md, mb)
    0
"#,
    );
    assert_eq!(redundant.code, "E1008");
    assert_eq!(redundant.kind, Some("com_redundant_interface"));

    // Phase 2: more than 8 interfaces -> `E1017` (`interface_limit`).
    let mut nine_src = String::new();
    for i in 1..=9 {
        nine_src.push_str(&format!(
            "@trusted\nextern interface I{i} : Com.IUnknown \"0000000{i}-1111-4111-8111-111111111111\" {{\n    f{i} :: i32 -> i32\n}}\ndef impl{i} :: ref I{i} -> i64 -> i32 -> i32 = \\_s _t x -> x\n"
        ));
    }
    nine_src.push_str("def main :: unit -> i32 = \\() ->\n    let _obj: I1 = Com.object 1 (");
    let entries: Vec<String> = (1..=9)
        .map(|i| format!("I{i}.Methods {{ f{i}: FnPtr.of impl{i} }}"))
        .collect();
    nine_src.push_str(&entries.join(", "));
    nine_src.push_str(")\n    0\n");
    let limit_err = analyze_err(&nine_src);
    assert_eq!(limit_err.code, "E1017");
    assert_eq!(limit_err.kind, Some("interface_limit"));

    // Unimplementable W25 method (`Result<ZString, i32>`) still compiles when only declared/called,
    // and fails cleanly with `E1008` (`fnptr_signature`) when passed to `Com.object`.
    let zstr_ok = analyze_ok(
        r#"
@trusted
extern interface IShellItem : Com.IUnknown "43826d1e-e718-42ee-bc55-a1e261c37bfe" {
    get_display_name :: i32u -> Result<ZString, i32>
}
def main :: unit -> i32 = \() -> 0
"#,
    );
    assert!(zstr_ok.com.interfaces.contains_key("Main.IShellItem"));

    // Thread confinement (W19): `Com.object` produces a `local` handle and cannot be spawned.
    let pinned_err = analyze_err(
        r#"
@trusted
extern interface ITicker : Com.IUnknown "1c3f6a52-9b0d-4e7a-8f21-5d6c7b8a9e03" {
    tick :: i32 -> i32
}
def on_tick :: ref ITicker -> i64 -> i32 -> i32 = \_s _t x -> x
def make_one :: unit -> unit = \() ->
    let _t: ITicker = Com.object 1 (ITicker.Methods { tick: FnPtr.of on_tick })
    ()
def main :: unit -> i32 = \() ->
    tzroutine { make_one () }
    0
"#,
    );
    assert_eq!(pinned_err.code, "E1013");

    // `Com.anchor_error` is pure and usable as a function value.
    let pure_ok = analyze_ok(
        r#"
pure def map_err :: Anchor.Error -> i32 = \e -> Com.anchor_error e
def main :: unit -> i32 = \() ->
    let r: Result<i32, Anchor.Error> = Result.Error Anchor.Error.Stale
    match Result.map_error Com.anchor_error r with
    | Ok v -> v
    | Error hr -> map_err Anchor.Error.Busy + hr
"#,
    );
    assert_eq!(Builtin::ComObject.name(), "Com.object");
    assert_eq!(Builtin::ComAnchorError.name(), "Com.anchor_error");
    let _ = pure_ok;
}

#[test]
fn callback_wrapper_and_com_object_ir_all_phases() {
    let source = r#"
@c_layout
record PointL {
    x: i32,
    y: i32,
}

@c_layout
record Variant {
    vt: i16u,
    reserved1: i16u,
    reserved2: i16u,
    reserved3: i16u,
    data: i64,
    extra: i64,
}

@c_layout
record TsRunInfo {
    count: i32u,
    kind: i32,
}

@trusted
extern interface ITicker : Com.IUnknown "1c3f6a52-9b0d-4e7a-8f21-5d6c7b8a9e03" {
    tick :: i32 -> i32
    last :: ref mut i32 -> i32
    child :: Maybe<ref ITicker> -> Result<ITicker, i32>
    maybe_child :: unit -> Result<Maybe<ITicker>, i32>
}

@trusted
extern interface IExtra : Com.IUnknown "2c3f6a52-9b0d-4e7a-8f21-5d6c7b8a9e04" {
    prop :: i32 -> ref Variant -> ref mut Variant -> i32
    drag :: PointL -> ref mut i32u -> i32
    @count(1, i32u)
    @count(2, i32u)
    get_text :: ref mut [i16u] -> ref mut [TsRunInfo] -> i32
}

def on_tick :: ref ITicker -> i64 -> i32 -> i32 = \_self tok step ->
    match Anchor.update (\(n: i64) -> n + (step as i64)) tok with
    | Ok _ -> 0
    | Error e -> Com.anchor_error e

def on_last :: ref ITicker -> i64 -> ref mut i32 -> i32 = \_self tok out ->
    match Anchor.read (\(n: ref i64) -> deref n) tok with
    | Ok n ->
        deref out = n as i32
        0
    | Error e -> Com.anchor_error e

def on_child :: ref ITicker -> i64 -> Maybe<ref ITicker> -> Result<ITicker, i32> = \self _tok other ->
    match other with
    | Some o -> Ok (Com.clone o)
    | None -> Ok (Com.clone self)

def on_maybe_child :: ref ITicker -> i64 -> Result<Maybe<ITicker>, i32> = \_self _tok ->
    Ok None

def on_prop :: ref IExtra -> i64 -> i32 -> ref Variant -> ref mut Variant -> i32 = \_self _tok _id input out ->
    deref out = deref input
    0

def on_drag :: ref IExtra -> i64 -> PointL -> ref mut i32u -> i32 = \_self _tok pt eff ->
    deref eff = (pt.x + pt.y) as i32u
    0

def on_get_text :: ref IExtra -> i64 -> ref mut [i16u] -> ref mut [TsRunInfo] -> i32 = \_self _tok buf runs ->
    if buf.length > 0 then
        Array.write 0 65i16u buf
    if runs.length > 0 then
        Array.write 0 (TsRunInfo { count: 1i32u, kind: 0 }) runs
    0

def main :: unit -> i32 = \() ->
    let zero: i64 = 0
    let state = Anchor.create zero
    let tok = Anchor.token (ref state)
    let m1 = ITicker.Methods {
        tick: FnPtr.of on_tick,
        last: FnPtr.of on_last,
        child: FnPtr.of on_child,
        maybe_child: FnPtr.of on_maybe_child,
    }
    let m2 = IExtra.Methods {
        prop: FnPtr.of on_prop,
        drag: FnPtr.of on_drag,
        get_text: FnPtr.of on_get_text,
    }
    let _single: ITicker = Com.object tok m1
    let _multi: ITicker = Com.object tok (m1, m2)
    0
"#;
    let module = analyze_ok(source);

    // Emit deterministically on every supported native target triple.
    for triple in Triple::ALL {
        let triple_name = triple.name();
        let _guard = PlatformScope::enter(Platform::new(Some(triple)));
        let ir1 = llvm::emit(&module, Entry::Console).unwrap();
        let ir2 = llvm::emit(&module, Entry::Console).unwrap();
        assert_eq!(
            ir1, ir2,
            "COM object IR must be deterministic on {triple_name}"
        );
        // Single `declare ptr @malloc(i64)` and `declare void @free(ptr)`.
        assert_eq!(
            ir1.matches("declare ptr @malloc(i64)").count(),
            1,
            "{triple_name}"
        );
        assert_eq!(
            ir1.matches("declare void @free(ptr)").count(),
            1,
            "{triple_name}"
        );
        // Single-interface AddRef/Release + multi-interface AddRef/Release + QI + vtables + thunks.
        assert!(
            ir1.contains("define internal i32 @tz.com.object_add_ref(ptr %this)"),
            "{triple_name}"
        );
        assert!(
            ir1.contains("define internal i32 @tz.com.object_release(ptr %this)"),
            "{triple_name}"
        );
        assert!(
            ir1.contains("define internal i32 @tz.com.add_ref.2.1(ptr %this)"),
            "{triple_name}"
        );
        assert!(
            ir1.contains("define internal i32 @tz.com.release.2.1(ptr %this)"),
            "{triple_name}"
        );
        assert!(ir1.contains("@tz.com.vtable."), "{triple_name}");
        assert!(ir1.contains("@tz.com.thunk."), "{triple_name}");
        assert!(
            ir1.contains("-2147467261"),
            "E_POINTER check in thunks ({triple_name})"
        );
        assert!(
            ir1.contains("-2147467262"),
            "E_NOINTERFACE in QI ({triple_name})"
        );
        // All 4 `Com.anchor_error` HRESULTs emitted.
        assert!(
            ir1.contains("-2147417848"),
            "RPC_E_DISCONNECTED ({triple_name})"
        );
        assert!(ir1.contains("-2147418113"), "E_UNEXPECTED ({triple_name})");
        assert!(
            ir1.contains("-2147417842"),
            "RPC_E_WRONG_THREAD ({triple_name})"
        );
        assert!(
            ir1.contains("-2147483634"),
            "E_ILLEGAL_METHOD_CALL ({triple_name})"
        );
    }

    // WASM build reaching `Com.object` is rejected with `E1008` (`abi_native_only`).
    let wasm_err = llvm::emit_target(&module, Entry::Library, true).unwrap_err();
    assert_eq!(wasm_err.code, "E1008");
    assert_eq!(wasm_err.kind, Some("abi_native_only"));

    // WASM build reaching a W26 native-only callback (`FnPtr<(ref mut i32 -> i32)>`) is also `abi_native_only`.
    let wasm_cb = analyze_ok(
        r#"
def bump :: ref mut i32 -> i32 = \p ->
    deref p = deref p + 1
    0
export def take_cb :: i64 =
    let _fp: FnPtr<(ref mut i32 -> i32)> = FnPtr.of bump
    42
"#,
    );
    let wasm_cb_err = llvm::emit_target(&wasm_cb, Entry::Library, true).unwrap_err();
    assert_eq!(wasm_cb_err.code, "E1008");
    assert_eq!(wasm_cb_err.kind, Some("abi_native_only"));
}
