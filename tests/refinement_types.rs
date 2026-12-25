//! A60: Zero-cost refinement types (`{ v: T | P }`), nominal `@newtype`, static contracts
//! (`@refines` / `@returns`), `@no_trap` integration, division / `@checked` trap elision, and
//! integer niche compression (`Maybe<@newtype>`).

use tsuzuri::check::CheckedModule;
use tsuzuri::llvm::{Allocator, EmitOptions, Entry, F16Path, RangeFlags};
use tsuzuri::syntax::SourceKind;
use tsuzuri::{analyze, formatter, llvm};

const MAIN: &str = "def main :: unit -> i32 = \\() -> 0\n";

fn accepts(source: &str) -> CheckedModule {
    analyze(source).unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message))
}

fn rejects(source: &str, code: &str, kind: &str) -> tsuzuri::diagnostic::Diagnostic {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
    assert_eq!(error.kind, Some(kind), "{source}\n{}", error.message);
    error
}

fn emit_ir(source: &str, flags: RangeFlags) -> String {
    let module = accepts(source);
    let _platform = crate::common::platform(false);
    let options = EmitOptions {
        entry: Entry::Library,
        wasm: false,
        debug_output: false,
        runtime_objects: false,
        wasm_simd128: false,
        allocator: Allocator::System,
        f16: F16Path::Soft,
    };
    llvm::emit_with_range_flags(&module, options, flags).unwrap()
}

fn ir_fn_body<'a>(ir: &'a str, needle: &str) -> &'a str {
    let start = ir
        .find(needle)
        .unwrap_or_else(|| panic!("function containing '{needle}' not found in IR:\n{ir}"));
    let rest = &ir[start..];
    let end = rest.find("\n}\n").map_or(rest.len(), |i| i + 3);
    &rest[..end]
}

// ============================================================================
// Phase 1: `@newtype`, companion APIs, formatter, derives, FFI, zero-cost IR
// ============================================================================

#[test]
fn formats_refinement_types_newtype_and_static_contracts_idempotently() {
    let source = "\
@newtype
type Port = { v: i32 | v >= 1 && v <= 65535 } deriving (Eq, Ord)

type PosI32 = { v: i32 | v > 0 }

def at :: i64 -> ref [i32] -> i32 = \\i xs ->
    @refines i >= 0 && i < xs.length
    @returns \\r -> r == r
    xs[i]

def read_ref :: ref { v: i32 | v > 0 } -> i32 = \\x -> deref x
";
    let first = formatter::format_source("Main.tz", source, SourceKind::Code)
        .expect("first format")
        .formatted;
    let second = formatter::format_source("Main.tz", &first, SourceKind::Code)
        .expect("second format")
        .formatted;
    assert_eq!(first, second, "formatter must be idempotent");
    assert!(first.contains("@newtype"));
    assert!(first.contains("{ v: i32 | v >= 1 && v <= 65535 }"));
    assert!(first.contains("@refines i >= 0 && i < xs.length"));
    assert!(first.contains("@returns \\r -> r == r"));
    assert!(first.contains("ref { v: i32 | v > 0 }"));
}

#[test]
fn newtype_companion_api_nominal_distinction_and_boundary_errors() {
    // Valid `@newtype` usage: make, try_make, get, get_ref, unrefined `@newtype`, deriving.
    accepts(&format!(
        "\
@newtype
type Port = {{ v: i32 | v >= 1 && v <= 65535 }} deriving (Eq, Ord, Hash, Display)

@newtype
type Percent = {{ v: i32 | v >= 0 && v <= 100 }} deriving (Eq, Default)

@newtype
type UserId = i32 deriving (Eq, Ord, Default)

def test_port :: unit -> i32 = \\() ->
    let p = Port.make 8080
    let r = Port.get_ref (ref p)
    let v = deref r
    let q = match Port.try_make 443 with
        | Some x -> Port.get x
        | None -> 1
    let u = UserId.make 42
    v + q + UserId.get u
{MAIN}"
    ));

    // Nominal distinction: `Port` cannot be passed as `i32` or `UserId`.
    let err = analyze(&format!(
        "\
@newtype
type Port = {{ v: i32 | v >= 1 && v <= 65535 }}
def take_i32 :: i32 -> i32 = \\x -> x
def bad :: Port -> i32 = \\p -> take_i32 p
{MAIN}"
    ))
    .expect_err("Port must not unify with i32");
    assert_eq!(err.code, "E1003");

    // Out-of-range `Port.make 0` fails with `E1003 refinement_unproven`.
    rejects(
        &format!(
            "\
@newtype
type Port = {{ v: i32 | v >= 1 && v <= 65535 }}
def bad :: unit -> Port = \\() -> Port.make 0
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );

    // Direct record literal construction and `.value` field access are rejected (`E1022`).
    let err = analyze(&format!(
        "\
@newtype
type Port = {{ v: i32 | v >= 1 && v <= 65535 }}
def bad :: unit -> Port = \\() -> Port {{ value: 0 }}
{MAIN}"
    ))
    .expect_err("direct @newtype construction must fail");
    assert_eq!(err.code, "E1022");

    // `deriving (Default)` fails when default value `0` violates refinement (`E1025`).
    rejects(
        &format!(
            "\
@newtype
type Port = {{ v: i32 | v >= 1 && v <= 65535 }} deriving (Default)
{MAIN}"
        ),
        "E1025",
        "newtype_default_violates_refinement",
    );

    // Invalid `@newtype` declarations (`E0002 invalid_newtype_declaration`).
    rejects(
        &format!("@newtype\nrecord Bad {{ x: i32 }}\n{MAIN}"),
        "E0002",
        "invalid_newtype_declaration",
    );
    rejects(
        &format!("@newtype\ntype BadRef = ref i32\n{MAIN}"),
        "E0002",
        "invalid_newtype_declaration",
    );

    // User `Drop` on `@newtype` rejected (`E1016`).
    let err = analyze(&format!(
        "\
@newtype
type Token = i32
instance Drop<Token> {{
    fn drop _ = ()
}}
{MAIN}"
    ))
    .expect_err("user Drop on @newtype must fail");
    assert_eq!(err.code, "E1016");

    // FFI ingress rejects refined types and refined `@newtype` (`E1008 refined_type_in_ffi`).
    rejects(
        &format!(
            "\
@newtype
type Port = {{ v: i32 | v >= 1 && v <= 65535 }}
export def accept_port :: Port -> i32 = \\p -> Port.get p
{MAIN}"
        ),
        "E1008",
        "refined_type_in_ffi",
    );
    rejects(
        &format!(
            "\
extern \"get_pos\" def get_pos :: unit -> {{ v: i32 | v > 0 }}
{MAIN}"
        ),
        "E1008",
        "refined_type_in_ffi",
    );

    // `const` evaluation enforces refinement on `Port.make`.
    accepts(
        "\
@newtype
type Port = { v: i32 | v >= 1 && v <= 65535 }
const HTTP: Port = Port.make 80
def main :: unit -> i32 = \\() -> Port.get HTTP - 80
",
    );
    rejects(
        &format!(
            "\
@newtype
type Port = {{ v: i32 | v >= 1 && v <= 65535 }}
const BAD: Port = Port.make 0
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );
}

#[test]
fn newtype_and_refinements_erase_to_zero_cost_ir_and_single_monomorphization() {
    let source = "\
@newtype
type Port = { v: i32 | v >= 1 && v <= 65535 }

type PosI32 = { v: i32 | v > 0 }

def arr_len<'a> :: ref ['a] -> i64 = \\xs -> xs.length

def make_port :: unit -> Port = \\() -> Port.make 8080

def main :: unit -> i32 = \\() ->
    let a: [i32] = [1, 2, 3]
    let b: [PosI32] = [1, 2, 3]
    let c: [Port] = [Port.make 80, Port.make 443]
    let n = arr_len (ref a) + arr_len (ref b) + arr_len (ref c)
    let p = make_port ()
    (n as i32) + Port.get p - 8088
";
    let ir = emit_ir(source, RangeFlags::Proven);
    // `make_port` returns raw `i32` (zero tag / zero struct wrapper).
    assert!(
        ir.contains("i32 @tz.fn.Main.make_port("),
        "Port must erase to bare i32 in IR:\n{ir}"
    );
    // `[i32]`, `[PosI32]`, and `[Port]` share ONE single monomorphization of `arr_len`.
    let mono_defs = ir
        .lines()
        .filter(|line| line.starts_with("define ") && line.contains("Main.arr_len"))
        .count();
    assert_eq!(
        mono_defs, 1,
        "expected a single monomorphized arr_len across [i32], [PosI32], and [Port], got {mono_defs}:\n{ir}"
    );
}

// ============================================================================
// Phase 2: Structural `{ v: T | P }`, flow narrowing, wrap & IEEE 754 soundness
// ============================================================================

#[test]
fn structural_refinements_flow_narrowing_and_alias_try_make() {
    accepts(&format!(
        "\
type PosI32 = {{ v: i32 | v > 0 }}
type BigI32 = {{ v: i32 | v > 10 }}
type Bounded = {{ w: PosI32 | w <= 100 }}

record Window {{
    len: {{ v: i64 | v > 0 }},
}}

def widen :: BigI32 -> PosI32 = \\x -> x
def forget :: PosI32 -> i32 = \\x -> x

def flow_if :: i32 -> PosI32 = \\x ->
    if x > 0 then x else 1

def flow_match :: i32 -> PosI32 = \\x ->
    match x with
    | n when n > 0 -> n
    | _ -> 1

def flow_assert :: i32 -> PosI32 = \\x ->
    assert (x > 0)
    x

def flow_alias_try_make :: i32 -> PosI32 = \\x ->
    match PosI32.try_make x with
    | Some v -> v
    | None -> 1

def nested_ok :: unit -> Bounded = \\() -> 50

def record_field_ok :: unit -> PosI32 = \\() ->
    let w = Window {{ len: 10 }}
    if w.len > 0 then 1 else 0

def unannotated_mut_stays_plain :: unit -> i64 = \\() ->
    let mut x = 1
    x = -5
    x

def annotated_mut_ok :: unit -> i32 = \\() ->
    let mut x: PosI32 = 1
    x = 2
    x

def aligned_ok :: {{ v: i32 | v % 4 == 0 }} -> {{ v: i32 | (v &&& 3) == 0 }} = \\x -> x
{MAIN}"
    ));

    // Unproven refinement widening fails.
    rejects(
        &format!(
            "\
type NonNeg = {{ v: i32 | v >= 0 }}
type Pos = {{ v: i32 | v > 0 }}
def bad :: NonNeg -> Pos = \\x -> x
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );

    // Reassignment to annotated `let mut` violating predicate fails.
    rejects(
        &format!(
            "\
type Pos = {{ v: i32 | v > 0 }}
def bad :: unit -> i32 = \\() ->
    let mut x: Pos = 1
    x = 0
    x
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );

    // Mutable reference invariance rejects lending refined `let mut` as unrefined `ref mut`.
    rejects(
        &format!(
            "\
type Pos = {{ v: i32 | v > 0 }}
def clobber :: ref mut i32 -> unit = \\r -> deref r = 0
def bad :: unit -> i32 = \\() ->
    let mut x: Pos = 1
    clobber (ref mut x)
    x
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );
}

#[test]
fn bitwidth_wrap_and_ieee754_nan_and_vec_mutation_soundness() {
    // 32-bit wrap: `PosI32 + PosI32` can wrap to negative -> MUST reject!
    rejects(
        &format!(
            "\
type Pos = {{ v: i32 | v > 0 }}
def bad_add :: Pos -> Pos -> Pos = \\a b -> a + b
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );

    // Bounded non-wrapping addition -> MUST accept!
    accepts(&format!(
        "\
type Small = {{ v: i32 | v >= 1 && v <= 1000 }}
type Pos = {{ v: i32 | v > 0 }}
def ok_add :: Small -> Small -> Pos = \\a b -> a + b
{MAIN}"
    ));

    // IEEE 754: `x != 0.0` does NOT exclude `NaN` -> MUST reject!
    rejects(
        &format!(
            "\
def bad_nan :: {{ x: f64 | x != 0.0 }} -> {{ x: f64 | !Math.is_nan x }} = \\x -> x
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );

    // IEEE 754: finite closed interval implies finite and non-NaN -> MUST accept!
    accepts(&format!(
        "\
def ok_unit :: {{ x: f64 | x >= 0.0 && x <= 1.0 }} -> {{ x: f64 | Math.is_finite x && !Math.is_nan x }} = \\x -> x
{MAIN}"
    ));

    // Vec mutation invalidates length-dependent facts!
    rejects(
        &format!(
            "\
def at_vec :: i64 -> ref Vec<i32> -> i32 = \\i v ->
    @refines i >= 0 && i < v.length
    deref (Vec.at i v)

def bad_vec_mut :: unit -> i32 = \\() ->
    let mut v: Vec<i32> = Vec.empty()
    Vec.push_mut 10 (ref mut v)
    assert (v.length > 0)
    Vec.clear_mut (ref mut v)
    at_vec 0 (ref v)
{MAIN}"
        ),
        "E1003",
        "refinement_precondition_unproven",
    );

    // Unsupported predicate expression -> `E1033 refinement_predicate_unsupported`.
    rejects(
        &format!(
            "\
def helper :: i32 -> bool = \\x -> x > 0
type Bad = {{ v: i32 | helper v }}
def f :: Bad -> i32 = \\x -> x
{MAIN}"
        ),
        "E1033",
        "refinement_predicate_unsupported",
    );

    // Excessive nesting depth -> `E1017 refinement_solver_limit`.
    let deep = format!("{}(v > 0)", "!".repeat(70));
    rejects(
        &format!("type Deep = {{ v: i32 | {deep} }}\ndef f :: Deep -> i32 = \\x -> x\n{MAIN}"),
        "E1017",
        "refinement_solver_limit",
    );
}

// ============================================================================
// Phase 3: `@refines` / `@returns`, D-59 `@no_trap`, currying soundness
// ============================================================================

#[test]
fn static_contracts_enable_no_trap_and_eliminate_bounds_checks() {
    let source = "\
@no_trap
def at :: i64 -> ref [i32] -> i32 = \\i xs ->
    @refines i >= 0 && i < xs.length
    xs[i]

@no_trap
def dot_pair :: ref [i32] -> ref [i32] -> i32 = \\xs ys ->
    @refines xs.length == ys.length
    let mut acc: i32 = 0
    for i in 0 ..< xs.length do
        acc = acc + xs[i] * ys[i]
    acc

@no_trap
def clamp_index :: i64 -> ref [i32] -> i64 = \\i xs ->
    @refines xs.length > 0
    @returns \\r -> r >= 0 && r < xs.length
    if i < 0 then 0
    elif i >= xs.length then xs.length - 1
    else i

@no_trap
def safe_lookup :: i64 -> ref [i32] -> i32 = \\i xs ->
    @refines xs.length > 0
    let idx = clamp_index i xs
    xs[idx]

def use_pipeline :: ref [i32] -> i32 = \\xs ->
    if xs.length > 0 then xs |> at 0 else 0

def main :: unit -> i32 = \\() ->
    let xs = [10, 20, 30]
    let ys = [1, 2, 3]
    let a = at 1 (ref xs)
    let b = dot_pair (ref xs) (ref ys)
    let c = safe_lookup 99 (ref xs)
    let d = use_pipeline (ref xs)
    a + b + c + d - 200
";
    let ir = emit_ir(source, RangeFlags::Proven);
    // Static contracts never emit runtime `$requires` / `$ensures` calls.
    assert!(
        !ir.contains("@tz.builtin.$requires"),
        "unexpected runtime requires in IR"
    );
    assert!(
        !ir.contains("@tz.builtin.$ensures"),
        "unexpected runtime ensures in IR"
    );
    // Bounds check is completely eliminated inside `Main.at`!
    let at_body = ir_fn_body(&ir, "@tz.fn.Main.at(");
    assert!(
        !at_body.contains("tsuzuri_trap")
            && !at_body.contains("tz.trap")
            && !at_body.contains("llvm.trap"),
        "expected bounds check elided in Main.at:\n{at_body}"
    );
}

#[test]
fn static_contracts_reject_unproven_calls_exits_and_partial_application() {
    // Unproven `@refines` at call site -> `E1003 refinement_precondition_unproven`.
    rejects(
        &format!(
            "\
def at :: i64 -> ref [i32] -> i32 = \\i xs ->
    @refines i >= 0 && i < xs.length
    xs[i]
def bad :: ref [i32] -> i32 = \\xs -> at 0 xs
{MAIN}"
        ),
        "E1003",
        "refinement_precondition_unproven",
    );

    // Unproven `@returns` on exit path -> `E1003 refinement_postcondition_unproven`.
    rejects(
        &format!(
            "\
def bad_ret :: i64 -> i64 = \\x ->
    @returns \\r -> r > 0
    x
{MAIN}"
        ),
        "E1003",
        "refinement_postcondition_unproven",
    );

    // Multi-parameter `@refines` partial application & function escape -> `E1005`.
    rejects(
        &format!(
            "\
def at :: i64 -> ref [i32] -> i32 = \\i xs ->
    @refines i >= 0 && i < xs.length
    xs[i]
def bad_partial :: unit -> (ref [i32] -> i32) = \\() -> at 0
{MAIN}"
        ),
        "E1005",
        "dependent_refinement_partial_application",
    );
    rejects(
        &format!(
            "\
def at :: i64 -> ref [i32] -> i32 = \\i xs ->
    @refines i >= 0 && i < xs.length
    xs[i]
def bad_escape :: unit -> (i64 -> ref [i32] -> i32) = \\() -> at
{MAIN}"
        ),
        "E1005",
        "dependent_refinement_partial_application",
    );

    // Single-parameter `@refines` allows partial application after the refined arg is checked!
    accepts(&format!(
        "\
def add_pos :: i32 -> i32 -> i32 = \\a b ->
    @refines a > 0
    a + b
def ok_partial :: unit -> (i32 -> i32) = \\() -> add_pos 5
{MAIN}"
    ));
    rejects(
        &format!(
            "\
def add_pos :: i32 -> i32 -> i32 = \\a b ->
    @refines a > 0
    a + b
def bad_partial_arg :: unit -> (i32 -> i32) = \\() -> add_pos (-1)
{MAIN}"
        ),
        "E1003",
        "refinement_precondition_unproven",
    );
}

// ============================================================================
// Phase 4: Division trap elision, `@checked` elision, `Maybe<@newtype>` IntNiche
// ============================================================================

#[test]
fn phase4_elides_div_traps_checked_overflow_and_compresses_maybe_newtype() {
    let source = "\
@newtype
type Port = { v: i32 | v >= 1 && v <= 65535 }

@newtype
type PosI32 = { v: i32 | v > 0 }

@no_trap
def fast_div :: i32 -> PosI32 -> i32 = \\a d ->
    a / PosI32.get d

@no_trap
def fast_checked_add :: { v: i32 | v >= 0 && v <= 100 } -> { v: i32 | v >= 0 && v <= 100 } -> i32 = \\a b ->
    @checked (a + b)

def wrap_port :: i32 -> Maybe<Port> = \\x ->
    Port.try_make x

def main :: unit -> i32 = \\() ->
    let d = PosI32.make 4
    let q = fast_div 100 d
    let s = fast_checked_add 40 60
    let p = match wrap_port 8080 with
        | Some port -> Port.get port
        | None -> 0
    q + s + p - 8205
";
    let ir_proven = emit_ir(source, RangeFlags::Proven);
    let ir_audit = emit_ir(source, RangeFlags::Audit);

    // 1. Division trap elided in `fast_div` under `Proven`, kept in `Audit`!
    let div_proven = ir_fn_body(&ir_proven, "@tz.fn.Main.fast_div(");
    assert!(
        !div_proven.contains("tsuzuri_trap")
            && !div_proven.contains("tz.trap")
            && !div_proven.contains("llvm.trap"),
        "expected division trap elided in Main.fast_div (Proven):\n{div_proven}"
    );
    let div_audit = ir_fn_body(&ir_audit, "@tz.fn.Main.fast_div(");
    assert!(
        div_audit.contains("tsuzuri_trap")
            || div_audit.contains("tz.trap")
            || div_audit.contains("llvm.trap"),
        "expected audit trap in Main.fast_div (Audit):\n{div_audit}"
    );

    // 2. `@checked` overflow check elided in `fast_checked_add` under `Proven`!
    let chk_proven = ir_fn_body(&ir_proven, "@tz.fn.Main.fast_checked_add(");
    assert!(
        !chk_proven.contains("with.overflow"),
        "expected @checked overflow intrinsic elided in Main.fast_checked_add (Proven):\n{chk_proven}"
    );
    assert!(
        chk_proven.contains("add nsw i32"),
        "expected plain `add nsw i32` in Main.fast_checked_add (Proven):\n{chk_proven}"
    );

    // 3. `Maybe<Port>` compressed to bare 4-byte `i32` with sentinel `65536`!
    assert!(
        ir_proven.contains("i32 @tz.fn.Main.wrap_port(i32"),
        "expected Maybe<Port> to lower to bare i32 return type:\n{ir_proven}"
    );
    let wrap_body = ir_fn_body(&ir_proven, "@tz.fn.Main.wrap_port(");
    assert!(
        wrap_body.contains("65536") || ir_proven.contains("65536"),
        "expected non-zero niche sentinel 65536 for Maybe<Port>:\n{ir_proven}"
    );
}

#[test]
fn wasm_ir_preserves_zero_cost_erasure_and_maybe_port_niche() {
    let source = "\
@newtype
type Port = { v: i32 | v >= 1 && v <= 65535 }

@no_trap
def at :: i64 -> ref [i32] -> i32 = \\i xs ->
    @refines i >= 0 && i < xs.length
    xs[i]

def wrap_port :: i32 -> Maybe<Port> = \\x -> Port.try_make x

def main :: unit -> i32 = \\() ->
    let xs = [10, 20]
    match wrap_port 80 with
    | Some p -> Port.get p + at 1 (ref xs) - 100
    | None -> 1
";
    let module = accepts(source);
    let _platform = crate::common::platform(false);
    let options = EmitOptions {
        entry: Entry::Library,
        wasm: true,
        debug_output: false,
        runtime_objects: false,
        wasm_simd128: false,
        allocator: Allocator::System,
        f16: F16Path::Soft,
    };
    let ir = llvm::emit_with_range_flags(&module, options, RangeFlags::Proven).unwrap();
    assert!(
        ir.contains("i32 @tz.fn.Main.wrap_port(i32"),
        "expected WASM Maybe<Port> to lower to bare i32:\n{ir}"
    );
    assert!(
        ir.contains("65536"),
        "expected WASM Maybe<Port> sentinel 65536:\n{ir}"
    );
    let at_body = ir_fn_body(&ir, "@tz.fn.Main.at(");
    assert!(
        !at_body.contains("tsuzuri_trap")
            && !at_body.contains("tz.trap")
            && !at_body.contains("llvm.trap"),
        "expected WASM bounds check elided in Main.at:\n{at_body}"
    );
}

#[test]
fn docgen_and_api_diff_reflect_newtype_and_static_contracts() {
    let base = std::env::temp_dir().join(format!("tsuzuri_a60_apidiff_{}", std::process::id()));
    let old_dir = base.join("old");
    let new_dir = base.join("new");
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&old_dir).unwrap();
    std::fs::create_dir_all(&new_dir).unwrap();
    let old_src = "\
@newtype
type Port = { v: i32 | v >= 1 && v <= 65535 } deriving (Eq)

def at :: i64 -> ref [i32] -> i32 = \\i xs ->
    @refines i >= 0 && i < xs.length
    @returns \\r -> r >= 0
    xs[i]
";
    // Adding an extra `@refines` (stricter precondition) and removing `@returns` (weaker postcondition)
    // must be classified as breaking changes by `api-diff`.
    let new_src = "\
@newtype
type Port = { v: i32 | v >= 1 && v <= 65535 } deriving (Eq)

def at :: i64 -> ref [i32] -> i32 = \\i xs ->
    @refines i >= 0 && i < xs.length
    @refines xs.length >= 2
    xs[i]
";
    std::fs::write(old_dir.join("Lib.tz"), old_src).unwrap();
    std::fs::write(new_dir.join("Lib.tz"), new_src).unwrap();
    let old_proj = tsuzuri::driver::Project::load_for_api(&old_dir).unwrap();
    let new_proj = tsuzuri::driver::Project::load_for_api(&new_dir).unwrap();
    let old_api = tsuzuri::api_diff::api(&old_proj).unwrap();
    let new_api = tsuzuri::api_diff::api(&new_proj).unwrap();
    let report = tsuzuri::api_diff::compare(&old_api, &new_api);
    assert!(
        report.breaking() > 0,
        "expected breaking API changes when adding @refines and removing @returns: {report:?}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn executes_all_phases_natively_under_proven_audit_and_fast_backend() {
    let dir = std::env::temp_dir().join(format!("tsuzuri_a60_e2e_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let fixture = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/refinement_types/Main.tz"),
    )
    .unwrap();
    let test_src = format!(
        "{fixture}\n\
test \"a60_all_phases\" =\n\
\x20   assert (port_roundtrip 0 == -1)\n\
\x20   assert (port_roundtrip 1 == 1)\n\
\x20   assert (port_roundtrip 8080 == 8080)\n\
\x20   assert (port_roundtrip 65535 == 65535)\n\
\x20   assert (port_roundtrip 65536 == -1)\n\
\x20   assert (port_const_and_ref 8080 == 8080)\n\
\x20   assert (port_const_and_ref 443 == 443)\n\
\x20   assert (maybe_port_niche 0 == 0)\n\
\x20   assert (maybe_port_niche 80 == 160)\n\
\x20   assert (maybe_port_niche 65536 == 0)\n\
\x20   assert (indexed_sum (-5) == 310)\n\
\x20   assert (indexed_sum 2 == 330)\n\
\x20   assert (indexed_sum 99 == 340)\n\
\x20   assert (div_and_checked 100 4 == 129)\n\
\x20   assert (div_and_checked (-2147483648) 2 == -1073741822)\n\
\x20   assert (div_and_checked 100 0 == 100)\n\
\x20   assert (div_and_checked 100 (-1) == 100)\n\
\x20   assert (tail_sum_entry 1000000 == 1000000)\n\
\x20   assert (non_empty_array_nt 10 == 22)\n\
\x20   assert (alias_try_make_small (-1) == -1)\n\
\x20   assert (alias_try_make_small 500 == 510)\n\
\x20   assert (alias_try_make_small 1001 == -1)\n\
\x20   assert (fix_div_entry 7 == 7)\n"
    );
    std::fs::write(dir.join("Main.tz"), test_src).unwrap();

    let bin = env!("CARGO_BIN_EXE_tsuzuri");
    for (label, extra_args, env_flags) in [
        ("proven", vec![], None),
        ("audit", vec![], Some("audit")),
        ("fast", vec!["--backend", "fast"], None),
    ] {
        let mut cmd = std::process::Command::new(bin);
        cmd.arg("test").arg(&dir).args(&extra_args);
        if let Some(flag) = env_flags {
            cmd.env("TSUZURI_RANGE_FLAGS", flag);
        }
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "mode '{label}' failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn copilot_round1_soundness_and_edge_cases() {
    // #2: User-written instance methods on `@newtype` cannot access representation (`E1022`)
    //     or bypass refinement validation (`E1003`).
    rejects(
        &format!(
            "\
@newtype
type Port = {{ v: i32 | v >= 1 && v <= 65535 }}
instance Default<Port> {{
    fn default = Port {{ value: 0 }}
}}
{MAIN}"
        ),
        "E1022",
        "opaque_type_representation",
    );
    rejects(
        &format!(
            "\
@newtype
type Port = {{ v: i32 | v >= 1 && v <= 65535 }}
instance Default<Port> {{
    fn default = Port.make 0
}}
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );

    // #3 & #4: `deriving (Arbitrary)` rejects disjunctions with holes and non-interval predicates,
    //          while accepting contiguous proved intervals and unrefined `@newtype`s.
    rejects(
        &format!(
            "\
@newtype
type Gap = {{ v: i32 | (v >= 1 && v <= 2) || (v >= 4 && v <= 5) }} deriving (Arbitrary)
{MAIN}"
        ),
        "E1025",
        "deriving_unavailable",
    );
    rejects(
        &format!(
            "\
@newtype
type Even = {{ v: i32 | v % 2 == 0 }} deriving (Arbitrary)
{MAIN}"
        ),
        "E1025",
        "deriving_unavailable",
    );
    accepts(&format!(
        "\
@newtype
type Port = {{ v: i32 | v >= 1 && v <= 65535 }} deriving (Arbitrary)
@newtype
type UserId = i64 deriving (Arbitrary)
{MAIN}"
    ));

    // #5: Union payload refinements (both generic `Maybe<{ v: i32 | v > 0 }>` and declared cases).
    rejects(
        &format!(
            "\
def bad :: unit -> Maybe<{{ v: i32 | v > 0 }}> = \\() -> Some 0
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );
    accepts(&format!(
        "\
def ok_some :: unit -> Maybe<{{ v: i32 | v > 0 }}> = \\() -> Some 5
def ok_none :: unit -> Maybe<{{ v: i32 | v > 0 }}> = \\() -> None
def use_pos :: Maybe<{{ v: i32 | v > 0 }}> -> {{ v: i32 | v > 0 }} = \\m ->
    match m with
    | Some x -> x
    | None -> 1
{MAIN}"
    ));
    rejects(
        &format!(
            "\
union Packet =
    | Port of {{ v: i32 | v >= 1 && v <= 65535 }}
    | Empty
def bad_pkt :: unit -> Packet = \\() -> Port 0
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );
    accepts(&format!(
        "\
union Packet =
    | Port of {{ v: i32 | v >= 1 && v <= 65535 }}
    | Empty
def ok_pkt :: unit -> Packet = \\() -> Port 80
def read_pkt :: Packet -> {{ v: i32 | v >= 1 }} = \\p ->
    match p with
    | Port n -> n
    | Empty -> 1
{MAIN}"
    ));

    // #6: Forward-referenced `@newtype` compiles cleanly and self-referential reports an error
    //     without panicking.
    accepts(&format!(
        "\
@newtype
type Outer = Inner
@newtype
type Inner = i32
def unwrap_both :: Outer -> i32 = \\o -> Inner.get (Outer.get o)
{MAIN}"
    ));
    assert!(
        analyze(&format!(
            "\
@newtype
type SelfLoop = SelfLoop
{MAIN}"
        ))
        .is_err(),
        "self-referential @newtype must fail cleanly without panicking"
    );

    // #7: `erase_newtypes_in_arg` preserves `FunctionParameters` purity/conventions on unrelated
    //     generic instantiations when a `@newtype` exists in the module.
    accepts(&format!(
        "\
@newtype
type Port = {{ v: i32 | v >= 1 && v <= 65535 }}
def id<'a> :: own 'a -> 'a = \\x -> x
pure def pure_inc :: i32 -> i32 = \\x -> x + 1
def take_ref :: ref [i32] -> i64 = \\xs -> xs.length
def use_ids :: unit -> i32 = \\() ->
    let p: pure (i32 -> i32) = pure_inc
    let f = id p
    let g = id take_ref
    let xs = [1, 2, 3]
    f (g (ref xs) as i32)
{MAIN}"
    ));

    // #8: Predicate arithmetic respects bit-width wrap (both checking and niche computation).
    rejects(
        &format!(
            "\
def bad_wrap :: unit -> {{ v: i32 | v + 1 > 0 }} = \\() -> 2147483647
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );
    let niche_wrap_src = "\
@newtype
type W = { v: i8 | v + 127 <= 0 }
def check_w :: i8 -> Maybe<W> = \\x -> W.try_make x
def main :: unit -> i32 = \\() ->
    match check_w 1i8 with
    | Some w -> W.get w as i32
    | None -> -1
";
    let ir_w = emit_ir(niche_wrap_src, RangeFlags::Proven);
    assert!(
        !ir_w.contains("i8 @tz.fn.Main.check_w(i8"),
        "wrapping i8 predicate must not select a niche sentinel:\n{ir_w}"
    );

    // #9: Right shift masks count with `bits - 1` and distinguishes arithmetic vs logical shift.
    rejects(
        &format!(
            "\
def bad_shift :: {{ v: i32 | v < 0 }} -> {{ v: i32 | v == -1 }} = \\x -> x >>> 32
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );
    accepts(&format!(
        "\
def ok_ashr31 :: {{ v: i32 | v < 0 }} -> {{ v: i32 | v == -1 }} = \\x -> x >>> 31
{MAIN}"
    ));

    // #10: Mutating the source local invalidates stale `try_make` origin links.
    rejects(
        &format!(
            "\
type Pos = {{ v: i32 | v > 0 }}
def bad_origin :: unit -> Pos = \\() ->
    let mut x: i32 = 1
    let m = Pos.try_make x
    x = -1
    match m with
    | Some _ -> x
    | None -> 1
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );

    // #11: Field assignment validates against declared record field refinements (Edition::LATEST).
    let bad_field_src = format!(
        "\
record BoxPos {{
    value: {{ v: i32 | v > 0 }},
}}
def bad_field_assign :: unit -> i32 = \\() ->
    let mut b = BoxPos {{ value: 1 }}
    b.value = 0
    b.value
{MAIN}"
    );
    let err_field = tsuzuri::analyze_modules_with_edition(
        &[("Main", bad_field_src.as_str())],
        tsuzuri::syntax::Edition::LATEST,
    )
    .expect_err("field assignment violating refinement must fail");
    assert_eq!(err_field.code, "E1003", "{}", err_field.message);
    assert_eq!(
        err_field.kind,
        Some("refinement_unproven"),
        "{}",
        err_field.message
    );
    let ok_field_src = format!(
        "\
record BoxPos {{
    value: {{ v: i32 | v > 0 }},
}}
def ok_field_assign :: unit -> {{ v: i32 | v > 0 }} = \\() ->
    let mut b = BoxPos {{ value: 1 }}
    b.value = 5
    b.value
{MAIN}"
    );
    tsuzuri::analyze_modules_with_edition(
        &[("Main", ok_field_src.as_str())],
        tsuzuri::syntax::Edition::LATEST,
    )
    .unwrap_or_else(|e| panic!("valid field assignment failed: {}: {}", e.code, e.message));

    // #12: `for i = 3 downto 1 do` derives descending bounds without making body unreachable.
    rejects(
        &format!(
            "\
@newtype
type Pos = {{ v: i32 | v > 0 }}
def bad_downto :: unit -> i32 = \\() ->
    for i = 3 downto 1 do
        let _ = Pos.make 0
        ()
    0
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );
    accepts(&format!(
        "\
@newtype
type Pos64 = {{ v: i64 | v > 0 }}
def ok_downto :: unit -> i64 = \\() ->
    let mut acc: i64 = 0
    for i = 3 downto 1 do
        let p = Pos64.make i
        acc = acc + Pos64.get p
    acc
{MAIN}"
    ));

    // #13: Short-circuit `&&` does not leak facts from an unevaluated RHS.
    rejects(
        &format!(
            "\
def bad_short_circuit :: i32 -> {{ v: i32 | v > 0 }} = \\x ->
    let _ = false && {{ assert (x > 0); true }}
    x
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );

    // #14: `RecordUpdate` validates replaced fields against `record_field_refinements`.
    rejects(
        &format!(
            "\
record R {{
    n: {{ v: i32 | v > 0 }},
}}
def bad_update :: unit -> R = \\() ->
    let r = R {{ n: 1 }}
    {{ r with n = 0 }}
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );

    // #15: Left-to-right call argument snapshotting prevents later argument mutations from
    //      forging earlier `@refines` preconditions.
    rejects(
        &format!(
            "\
def use_pos :: i32 -> unit -> i32 = \\d u ->
    @refines d > 0
    100 / d
def bad_arg_order :: unit -> i32 = \\() ->
    let mut d: i32 = 0
    use_pos d ({{ d = 1; () }})
{MAIN}"
        ),
        "E1003",
        "refinement_precondition_unproven",
    );

    // #16: Indirect calls enforce `Func` parameter shapes and propagate return shapes.
    rejects(
        &format!(
            "\
def bad_indirect :: ({{ v: i32 | v > 0 }} -> i32) -> i32 = \\f -> f 0
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );
    rejects(
        &format!(
            "\
def bad_indirect_pipe :: ({{ v: i32 | v > 0 }} -> i32) -> i32 = \\f -> 0 |> f
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );
    accepts(&format!(
        "\
def ok_indirect :: ({{ v: i32 | v > 0 }} -> {{ v: i32 | v > 10 }}) -> {{ v: i32 | v > 5 }} = \\f ->
    f 1
{MAIN}"
    ));

    // #17: Non-literal tuple obligations are not silently accepted.
    rejects(
        &format!(
            "\
def bad_tuple :: (i32 * i32) -> ({{ v: i32 | v > 0 }} * i32) = \\p -> p
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );
    accepts(&format!(
        "\
def ok_tuple :: ({{ v: i32 | v > 10 }} * i32) -> ({{ v: i32 | v > 0 }} * i32) = \\p -> p
{MAIN}"
    ));

    // #18: Partial conjunction (`x > 0 && helper x`) does not negate reduced predicate into else.
    rejects(
        &format!(
            "\
def helper :: i32 -> bool = \\x -> x == 42
def bad_else :: i32 -> {{ v: i32 | v <= 0 }} = \\x ->
    if x > 0 && helper x then 0 else x
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );

    // #19: `docgen` / `api-diff` preserve float literals in refinement predicates.
    let base = std::env::temp_dir().join(format!("tsuzuri_a60_floatdoc_{}", std::process::id()));
    let old_dir = base.join("old");
    let new_dir = base.join("new");
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&old_dir).unwrap();
    std::fs::create_dir_all(&new_dir).unwrap();
    let old_float_src = "def f :: { v: f64 | v > 0.0 } -> f64 = \\x -> x\n";
    let new_float_src = "def f :: { v: f64 | v > 1.0 } -> f64 = \\x -> x\n";
    let parsed_old = tsuzuri::parser::parse(old_float_src).unwrap();
    let main_md = tsuzuri::docgen::render_module("Main", &parsed_old);
    assert!(
        main_md.contains("{ v: f64 | v > 0.0 }"),
        "expected float literal preserved in docgen:\n{main_md}"
    );
    std::fs::write(old_dir.join("Lib.tz"), old_float_src).unwrap();
    std::fs::write(new_dir.join("Lib.tz"), new_float_src).unwrap();
    let old_proj = tsuzuri::driver::Project::load_for_api(&old_dir).unwrap();
    let new_proj = tsuzuri::driver::Project::load_for_api(&new_dir).unwrap();
    let old_api = tsuzuri::api_diff::api(&old_proj).unwrap();
    let new_api = tsuzuri::api_diff::api(&new_proj).unwrap();
    let report = tsuzuri::api_diff::compare(&old_api, &new_api);
    assert!(
        report.breaking() > 0,
        "expected float bound change (0.0 -> 1.0) detected as breaking by api-diff: {report:?}"
    );
    let _ = std::fs::remove_dir_all(&base);

    // #1: Resident incremental analysis revalidates edited bodies of refinement-bearing functions
    //     and newly-added local refinement annotations identically to cold analysis.
    let mut resident = tsuzuri::resident::ResidentState::new();
    let warm = |resident: &mut tsuzuri::resident::ResidentState, source: &str| {
        let _scope = tsuzuri::resident::Scope::enter(resident);
        tsuzuri::analyze_modules_with_edition(&[("Main", source)], tsuzuri::syntax::Edition::LATEST)
    };
    let v1 =
        "def f :: unit -> { v: i32 | v > 0 } = \\() -> 1\ndef main :: unit -> i32 = \\() -> f ()\n";
    let v2 =
        "def f :: unit -> { v: i32 | v > 0 } = \\() -> 0\ndef main :: unit -> i32 = \\() -> f ()\n";
    warm(&mut resident, v1).unwrap();
    let err2 = warm(&mut resident, v2).unwrap_err();
    assert_eq!(err2.code, "E1003");
    assert_eq!(err2.kind, Some("refinement_unproven"));

    let mut resident2 = tsuzuri::resident::ResidentState::new();
    let plain_v1 = "def f :: unit -> i32 = \\() -> 1\ndef main :: unit -> i32 = \\() -> f ()\n";
    let local_ref_v2 = "def f :: unit -> i32 = \\() ->\n    let x: { v: i32 | v > 0 } = 0\n    x\ndef main :: unit -> i32 = \\() -> f ()\n";
    warm(&mut resident2, plain_v1).unwrap();
    let err3 = warm(&mut resident2, local_ref_v2).unwrap_err();
    assert_eq!(err3.code, "E1003");
    assert_eq!(err3.kind, Some("refinement_unproven"));
}

#[test]
fn copilot_round2_soundness_and_edge_cases() {
    // #1: Generic record argument refinements (`Box<{ v: i32 | v > 0 }>`).
    rejects(
        &format!(
            "\
record Box<'a> {{
    value: 'a,
}}
def bad_box :: unit -> Box<{{ v: i32 | v > 0 }}> = \\() -> Box {{ value: 0 }}
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );
    accepts(&format!(
        "\
record Box<'a> {{
    value: 'a,
}}
def ok_box :: unit -> Box<{{ v: i32 | v > 0 }}> = \\() -> Box {{ value: 5 }}
def read_box :: Box<{{ v: i32 | v > 0 }}> -> {{ v: i32 | v > 0 }} = \\b -> b.value
{MAIN}"
    ));

    // #2: Checked linear offset arithmetic handles `i128::MIN` without panicking or overflowing.
    accepts(&format!(
        "\
def extreme_i128 :: {{ v: i128 | v >= 0 && v + (-170141183460469231731687303715884105728i128) < 0 }} -> i128 = \\x -> x
{MAIN}"
    ));

    // #3: Remainder targets outside `(-k, k)` or with incompatible signs are rejected.
    rejects(
        &format!(
            "\
def bad_rem_oob :: {{ v: i32 | v >= 0 && v % 4 == 0 }} -> {{ v: i32 | v % 4 == 4 }} = \\x -> x
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );
    rejects(
        &format!(
            "\
def bad_rem_sign :: {{ v: i32 | v >= 0 && v % 4 == 1 }} -> {{ v: i32 | v % 4 == -3 }} = \\x -> x
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );

    // #4: Fixed-point division/multiplication are not modeled as unscaled raw integer ops.
    rejects(
        &format!(
            "\
def bad_fix_div :: {{ v: fix64<2> | v == 1.00 }} -> {{ v: fix64<2> | v == 0.01 }} = \\x -> x / 1.00
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );

    // #5: Ordinary records with refined fields deriving `Default` are validated and rejected
    //     when the underlying default violates the field refinement.
    rejects(
        &format!(
            "\
record RefinedDefault {{
    value: {{ v: i32 | v > 0 }},
}} deriving (Default)
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );

    // #6: `local_shapes` are joined across branches instead of leaking from the last-checked arm.
    rejects(
        &format!(
            "\
def bad_branch_shape :: bool -> ({{ v: i32 | v > 0 }} * i32) -> (i32 * i32) -> ({{ v: i32 | v > 0 }} * i32) = \\flag p q ->
    let mut t = p
    if flag then
        t = q
    else
        t = p
    t
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );

    // #7: Reassigning a mutable collection clears stale `local_elem_shapes`.
    rejects(
        &format!(
            "\
def bad_elem_reassign :: [{{ v: i32 | v > 0 }}] -> {{ v: i32 | v > 0 }} = \\ys ->
    let mut xs = ys
    xs = [0]
    xs[0]
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );

    // #8: Mutable borrows of refined record fields enforce refinement invariance (Edition::LATEST).
    let bad_field_borrow_src = format!(
        "\
record R {{
    value: {{ v: i32 | v > 0 }},
}}
def clobber :: ref mut i32 -> unit = \\p ->
    deref p = 0
def bad_borrow :: unit -> {{ v: i32 | v > 0 }} = \\() ->
    let mut r = R {{ value: 1 }}
    clobber (ref mut r.value)
    r.value
{MAIN}"
    );
    let err_fb = tsuzuri::analyze_modules_with_edition(
        &[("Main", bad_field_borrow_src.as_str())],
        tsuzuri::syntax::Edition::LATEST,
    )
    .expect_err("ref mut borrow of refined field passed to unrefined ref mut must fail");
    assert_eq!(err_fb.code, "E1003", "{}", err_fb.message);
    assert_eq!(
        err_fb.kind,
        Some("refinement_unproven"),
        "{}",
        err_fb.message
    );

    // #9: Pipeline evaluates and snapshots LHS before RHS arguments.
    rejects(
        &format!(
            "\
def use_pos_pipe :: unit -> i32 -> i32 = \\u d ->
    @refines d > 0
    100 / d
def bad_pipe_order :: unit -> i32 = \\() ->
    let mut d: i32 = 0
    d |> use_pos_pipe ({{ d = 1; () }})
{MAIN}"
        ),
        "E1003",
        "refinement_precondition_unproven",
    );

    // #10: Unapplied function values check covariant return refinements even when unrefined.
    rejects(
        &format!(
            "\
def zero :: unit -> i32 = \\() -> 0
def bad_fn_val :: unit -> (unit -> {{ v: i32 | v > 0 }}) = \\() -> zero
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );

    // #11: Non-lambda `new [i32](len, init)` enforces `init`'s return refinement.
    rejects(
        &format!(
            "\
def zero_at :: i64 -> i32 = \\i -> 0
def bad_new_arr :: unit -> [{{ v: i32 | v > 0 }}] = \\() -> new [i32](1, zero_at)
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );
    accepts(&format!(
        "\
def pos_at :: i64 -> {{ v: i32 | v > 0 }} = \\i -> 1
def ok_new_arr :: unit -> [{{ v: i32 | v > 0 }}] = \\() -> new [i32](1, pos_at)
{MAIN}"
    ));

    // #12: `try ... with` does not leak facts asserted after a potentially throwing operation.
    rejects(
        &format!(
            "\
def bad_try :: i32 -> {{ v: i32 | v > 0 }} = \\x ->
    let _ = try
        let _ = @checked (2147483647i32 + 1i32)
        assert (x > 0)
        0
    with
    | e is Exception.OverflowException -> e
    x
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );

    // #13: Const-generic parameters (`const N: i64`) work inside `@newtype` refinement predicates.
    accepts(&format!(
        "\
@newtype
type Buffer<const N: i64> = {{ xs: [i32; N] | xs.length == N }}
def make_buf3 :: unit -> Buffer<3> = \\() -> Buffer.make [1, 2, 3]
{MAIN}"
    ));

    // #14: `deriving (Default)` for refined `bool` `@newtype` evaluates `false` against predicate.
    accepts(&format!(
        "\
@newtype
type Disabled = {{ v: bool | !v }} deriving (Default)
{MAIN}"
    ));
    rejects(
        &format!(
            "\
@newtype
type Enabled = {{ v: bool | v }} deriving (Default)
{MAIN}"
        ),
        "E1025",
        "newtype_default_violates_refinement",
    );
}

#[test]
fn copilot_round3_soundness_and_edge_cases() {
    // #1: Exported functions cannot declare static `@refines` preconditions.
    rejects(
        &format!(
            "\
export def div_exp :: i32 -> i32 -> i32 = \\a d ->
    @refines d > 0
    a / d
{MAIN}"
        ),
        "E1008",
        "refined_type_in_ffi",
    );

    // #2: Direct casts to refined types cannot silently discard predicates.
    rejects(
        &format!(
            "\
def bad_cast :: unit -> i32 = \\() -> 0i32 as {{ v: i32 | v > 0 }}
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );
    rejects(
        &format!(
            "\
type Pos = {{ v: i32 | v > 0 }}
def bad_cast_alias :: unit -> i32 = \\() -> 0i32 as Pos
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );

    // #3: Alias expansion resolves predicate constants in the declaring module and substitutes
    // const generic arguments while respecting binder scope.
    let lib_src = "\
const LIMIT: i64 = 10
type Small = { v: i64 | v < LIMIT }
type Below<const N: i64> = { v: i64 | v < N }
";
    let main_bad_const = format!(
        "\
const LIMIT: i64 = 100
def bad :: unit -> Lib.Small = \\() -> 50
{MAIN}"
    );
    let err = tsuzuri::analyze_modules(&[("Lib", lib_src), ("Main", &main_bad_const)])
        .expect_err("Lib.Small must use Lib.LIMIT (10), not Main.LIMIT (100)");
    assert_eq!(err.code, "E1003", "{}", err.message);
    assert_eq!(err.kind, Some("refinement_unproven"), "{}", err.message);

    let main_ok_const = format!(
        "\
const LIMIT: i64 = 100
def ok :: unit -> Lib.Small = \\() -> 5
def ok_below :: unit -> Lib.Below<10> = \\() -> 9
def ok_sym<const K: i64> :: Lib.Below<K> -> {{ v: i64 | v < K }} = \\x -> x
{MAIN}"
    );
    tsuzuri::analyze_modules(&[("Lib", lib_src), ("Main", &main_ok_const)])
        .expect("Lib.Small and Lib.Below must accept valid values");

    let main_bad_below = format!(
        "\
def bad_below :: unit -> Lib.Below<10> = \\() -> 15
{MAIN}"
    );
    let err2 = tsuzuri::analyze_modules(&[("Lib", lib_src), ("Main", &main_bad_below)])
        .expect_err("Lib.Below<10> must reject 15");
    assert_eq!(err2.code, "E1003", "{}", err2.message);
    assert_eq!(err2.kind, Some("refinement_unproven"), "{}", err2.message);

    // #4: `@newtype` rejects nested structural refinements instead of silently discarding them.
    rejects(
        &format!(
            "\
@newtype
type PositiveArray = [{{ v: i32 | v > 0 }}]
{MAIN}"
        ),
        "E0002",
        "invalid_newtype_declaration",
    );

    // #5: Generic record/union wrapping `Maybe<@newtype>` preserves instantiated niche layout in IR.
    let box_port_src = "\
@newtype
type Port = { v: i32 | v >= 1 && v <= 65535 }

record Box<'a> { value: Maybe<'a> }

union Wrap<'a> =
    | W of Maybe<'a>
    | Empty

def make_port_box :: unit -> Box<Port> = \\() ->
    Box { value: Some (Port.make 80) }

def make_i32_box :: unit -> Box<i32> = \\() ->
    Box { value: Some 80 }

def make_port_wrap :: unit -> Wrap<Port> = \\() ->
    W (Some (Port.make 80))

def read_port_box :: Box<Port> -> i32 = \\b ->
    match b.value with
    | Some p -> Port.get p
    | None -> 0

def main :: unit -> i32 = \\() ->
    let bp = make_port_box ()
    let _bi = make_i32_box ()
    let _wp = make_port_wrap ()
    read_port_box bp - 80
";
    let box_ir = emit_ir(box_port_src, RangeFlags::Proven);
    assert!(
        box_ir.contains("Box$phys") && box_ir.contains("= type { i32 }"),
        "expected specialized physical Box<Port> record type {{ i32 }}:\n{box_ir}"
    );
    let make_port_box_ir = ir_fn_body(&box_ir, "@tz.fn.Main.make_port_box(");
    assert!(
        make_port_box_ir.contains("insertvalue %tz.record.Main.Box$phys")
            && make_port_box_ir.contains(", i32 80, 0"),
        "expected specialized physical Box<Port> record holding bare niche i32:\n{make_port_box_ir}"
    );
    let make_i32_box_ir = ir_fn_body(&box_ir, "@tz.fn.Main.make_i32_box(");
    assert!(
        !make_i32_box_ir.contains("Box$phys"),
        "expected ordinary Box<i32> to retain generic Box layout:\n{make_i32_box_ir}"
    );
    let make_port_wrap_ir = ir_fn_body(&box_ir, "@tz.fn.Main.make_port_wrap(");
    assert!(
        make_port_wrap_ir.contains("i32 80"),
        "expected specialized physical Wrap<Port> union holding bare niche i32:\n{make_port_wrap_ir}"
    );

    // #6: Float/rational predicate comparisons respect target numeric precision.
    rejects(
        &format!(
            "\
def bad_f32_prec :: {{ x: f32 | x == 0.1 }} -> {{ x: f32 | x < 0.1000000001 }} = \\x -> x
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );
    rejects(
        &format!(
            "\
def bad_r64_prec :: {{ x: r64 | x == 9007199254740992.0 }} -> r64 = \\x -> x
{MAIN}"
        ),
        "E1033",
        "refinement_predicate_unsupported",
    );
    accepts(&format!(
        "\
def ok_r64_zero :: {{ x: r64 | x != 0.0 }} -> {{ x: r64 | x != 0.0 }} = \\x -> x
{MAIN}"
    ));

    // #7: Literal-only integer arithmetic preserves operand width and wrapping semantics.
    rejects(
        &format!(
            "\
def bad_i8_wrap :: {{ v: i8 | v == (127i8 + 1i8) }} -> {{ v: i32 | v > 0 }} = \\x -> 0
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );
    accepts(&format!(
        "\
def ok_i8_wrap :: {{ v: i8 | v == (127i8 + 1i8) }} -> {{ v: i8 | v < 0 }} = \\x -> x
{MAIN}"
    ));

    // #8: `TypedExprKind::Float` encoded bits are decoded according to `expr.ty`.
    accepts(&format!(
        "\
def ok_f64_lit :: unit -> {{ v: f64 | v > 0.0 }} = \\() -> 1.0
def ok_f32_lit :: unit -> {{ v: f32 | v > 0.0 }} = \\() -> 1.0f
def ok_f16_lit :: unit -> {{ v: f16 | v > 0.0 }} = \\() -> 1.0hf
def ok_d64_zero :: unit -> {{ v: d64 | v >= 0.0 }} = \\() -> 0.0m
{MAIN}"
    ));
    rejects(
        &format!(
            "\
def bad_f64_lit :: unit -> {{ v: f64 | v > 0.0 }} = \\() -> 0.0
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );

    // #9: Mutations from earlier failed `match` guards carry into subsequent arms.
    rejects(
        &format!(
            "\
def bad_guard_mut :: unit -> {{ v: i32 | v > 0 }} = \\() ->
    let mut x: i32 = 1
    match 0 with
    | 0 when {{ x = 0; false }} -> 1
    | _ -> x
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );

    // #10: `ForRange` snapshots `start`/`step`/`finish` immediately as each is evaluated.
    rejects(
        &format!(
            "\
def bad_for_bound :: unit -> unit = \\() ->
    let mut first: i64 = -1
    for i in first .. {{ first = 0; 1 }} do
        let _: {{ v: i64 | v >= 0 }} = i
        ()
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );

    // #11: `NewArray` lambda initializer invalidates mutable captures inside & after the fill.
    rejects(
        &format!(
            "\
def bad_init_after :: unit -> {{ v: i32 | v > 0 }} = \\() ->
    let mut x: i32 = 1
    let _ = new [i32](1, \\_ -> {{ x = 0; 0 }})
    x
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );
    rejects(
        &format!(
            "\
def bad_init_repeat :: unit -> [{{ v: i32 | v > 0 }}] = \\() ->
    let mut x: i32 = 1
    new [i32](2, \\_ -> {{ let r = x; x = 0; r }})
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );

    // #12: Function-input contravariance is enforced even when converting to unrefined `i32 -> i32`.
    rejects(
        &format!(
            "\
def forget :: ({{ v: i32 | v > 0 }} -> i32) -> (i32 -> i32) = \\f -> f
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );
    accepts(&format!(
        "\
def ok_cov :: (i32 -> {{ v: i32 | v > 0 }}) -> (i32 -> i32) = \\f -> f
def ok_contra :: (i32 -> i32) -> ({{ v: i32 | v > 0 }} -> i32) = \\f -> f
{MAIN}"
    ));

    // #13: Record const arguments are substituted into declared field refinements.
    accepts(&format!(
        "\
record R<const N: i64> {{ data: [i32; N], value: {{ v: i32 | v < N }} }}
def ok_rec :: unit -> R<2> = \\() -> R {{ data: [1, 2], value: 1 }}
def ok_read :: R<2> -> {{ v: i32 | v < 2 }} = \\r -> r.value
{MAIN}"
    ));
    rejects(
        &format!(
            "\
record R<const N: i64> {{ data: [i32; N], value: {{ v: i32 | v < N }} }}
def bad_rec :: unit -> R<2> = \\() -> R {{ data: [1, 2], value: 2 }}
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );
    rejects(
        &format!(
            "\
record R<const N: i64> {{ data: [i32; N], value: {{ v: i32 | v < N }} }}
def bad_read<const M: i64> :: R<2> -> {{ v: i32 | v < M }} = \\r -> r.value
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );

    // #14: `i128::MIN` divisor in `%` does not panic in overflow-checked builds.
    rejects(
        &format!(
            "\
def bad_i128_rem :: i128 -> {{ v: i128 | v % (-170141183460469231731687303715884105728i128) == 0 }} = \\x -> x
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );

    // #15: Positive `Math.is_nan` facts are tracked through assumptions, aliases, and joins.
    accepts(&format!(
        "\
def same_nan :: {{ v: f64 | Math.is_nan v }} -> {{ v: f64 | Math.is_nan v }} = \\x ->
    let y = x
    y
def join_nan :: bool -> {{ v: f64 | Math.is_nan v }} -> {{ v: f64 | Math.is_nan v }} -> {{ v: f64 | Math.is_nan v }} = \\c a b ->
    if c then a else b
{MAIN}"
    ));
    rejects(
        &format!(
            "\
def bad_join_nan :: bool -> {{ v: f64 | Math.is_nan v }} -> f64 -> {{ v: f64 | Math.is_nan v }} = \\c a b ->
    if c then a else b
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );

    // #16: Early `return` inside `NewArray` initializer checks against element shape.
    accepts(&format!(
        "\
def ok_init_ret :: unit -> [{{ v: i32 | v > 0 }}] = \\() ->
    new [i32](1, \\_ -> return 1)
{MAIN}"
    ));
    rejects(
        &format!(
            "\
def bad_init_ret :: unit -> [{{ v: i32 | v > 0 }}] = \\() ->
    new [i32](1, \\_ -> return 0)
{MAIN}"
        ),
        "E1003",
        "refinement_unproven",
    );
}
