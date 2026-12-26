//! A20 Phase 6: an attributed function that calls a function-typed parameter is checked where it
//! is called, against the effects of the function that the call passes.

use tsuzuri::analyze;

const MAIN: &str = "def main :: unit -> i32 = \\() -> 0\n";
const APPLY: &str = "@no_alloc\ndef apply :: (i64 -> i64) -> i64 -> i64 = \\f x -> f x\n";

fn check(source: &str) -> Result<(), (String, Option<&'static str>, String)> {
    let source = format!("{source}{MAIN}");
    match analyze(&source) {
        Ok(_) => Ok(()),
        Err(error) => {
            assert_eq!(error.code, "E1031", "{source}\n{}", error.message);
            let at = source[error.span.start..error.span.end].to_owned();
            Err((error.message.clone(), error.kind, at))
        }
    }
}

#[test]
fn higher_order_no_alloc_accepts_a_pure_lambda() {
    check(&format!(
        "{APPLY}def user :: i64 -> i64 = \\n -> apply (\\y -> y + 1) n\n"
    ))
    .unwrap();
    check(&format!("{APPLY}def double :: i64 -> i64 = \\y -> y * 2\ndef user :: i64 -> i64 = \\n -> apply double n\n")).unwrap();
}

#[test]
fn higher_order_no_alloc_rejects_an_allocating_lambda() {
    let (message, kind, at) = check(&format!(
        "{APPLY}def user :: i64 -> i64 = \\n -> apply (\\y -> (Array.init y (\\i -> i)).length) n\n"
    ))
    .unwrap_err();
    assert_eq!(kind, Some("effect_alloc_in_no_alloc"), "{message}");
    assert!(
        message.starts_with("'Main.apply' is marked '@no_alloc' but this call reaches"),
        "{message}"
    );
    assert!(at.starts_with("apply"), "{at}");
}

#[test]
fn forwarded_parameter_moves_the_obligation() {
    check(&format!(
        "{APPLY}@no_alloc\ndef forward :: (i64 -> i64) -> i64 -> i64 = \\f x -> apply f x + 1\n\
         def user :: i64 -> i64 = \\n -> forward (\\y -> y + 1) n\n"
    ))
    .unwrap();
    let (message, kind, _) = check(&format!(
        "{APPLY}def forward :: (i64 -> i64) -> i64 -> i64 = \\f x -> apply f x + 1\n"
    ))
    .unwrap_err();
    assert_eq!(kind, Some("effect_unknown_callee"));
    assert!(
        message.contains("add '@no_alloc' to 'Main.forward' so that its callers are checked"),
        "{message}"
    );
}

#[test]
fn dyn_call_is_unknown() {
    let (message, kind, _) = check(
        "class Shape<'a> {\n    def area :: ref 'a -> i64\n}\nrecord Square { side: i64 }\n\
         instance Shape<Square> {\n    fn area square = square.side * square.side\n}\n\
         @no_alloc\ndef measure :: ref dyn Shape -> i64 = \\shape -> Shape.area shape\n",
    )
    .unwrap_err();
    assert_eq!(kind, Some("effect_unknown_callee"));
    assert!(
        message.contains("uses dynamic dispatch ('dyn')"),
        "{message}"
    );
}

#[test]
fn closed_callers_need_no_obligation() {
    check(&format!(
        "{APPLY}@no_alloc\ndef user :: i64 -> i64 = \\n -> apply (\\y -> y * n) n\n"
    ))
    .unwrap_err();
    check(&format!(
        "{APPLY}@no_alloc\ndef user :: i64 -> i64 = \\n -> apply (\\y -> y * 3) n\n"
    ))
    .unwrap();
}

/// Review of #63: a call through an immutable alias or a partial application is a call of the
/// attributed function, so the callback it passes is checked as at a direct call.
#[test]
fn alias_and_partial_calls_check_their_callbacks() {
    const ALLOCATING: &str = "(\\y -> (Array.init y (\\i -> i)).length)";
    for body in [
        format!("\\n ->\n    let invoke = apply\n    invoke {ALLOCATING} n"),
        format!("\\n ->\n    let bound = apply {ALLOCATING}\n    bound n"),
        format!("\\n ->\n    let invoke = apply\n    let again = invoke\n    again {ALLOCATING} n"),
    ] {
        let (message, kind, _) =
            check(&format!("{APPLY}def user :: i64 -> i64 = {body}\n")).unwrap_err();
        assert_eq!(kind, Some("effect_alloc_in_no_alloc"), "{body}\n{message}");
    }
    check(&format!(
        "{APPLY}def user :: i64 -> i64 = \\n ->\n    let invoke = apply\n    invoke (\\y -> y + 1) n\n"
    ))
    .unwrap();
}

/// Review of #63: an attributed function that takes a function inside an aggregate (here an
/// `Owned.Function`) still has its callers checked.
#[test]
fn owned_function_parameters_are_checked_at_their_callers() {
    let wrapper = "@no_trap\ndef run :: ref Owned.Function<i64, i64> -> i64 -> i64 = \\f x -> Owned.call f x\n";
    let (message, kind, _) = check(&format!(
        "{wrapper}def user :: i64 -> i64 = \\n ->\n    let f = Owned.function (\\y -> 10 / y)\n    run (ref f) n\n"
    ))
    .unwrap_err();
    assert!(
        matches!(
            kind,
            Some("effect_trap_in_no_trap" | "effect_unknown_callee")
        ),
        "{kind:?}: {message}"
    );
}

/// Review of #63: a function that calls its 65th parameter cannot record it in the bit set, so the
/// call is one that the analysis cannot follow, and an attribute that needs it is refused.
#[test]
fn a_call_of_a_parameter_beyond_64_is_not_followed() {
    let parameters: Vec<String> = (0..65).map(|index| format!("p{index}")).collect();
    let types = vec!["i64"; 64].join(" -> ");
    let source = format!(
        "@no_alloc\ndef wide :: {types} -> (i64 -> i64) -> i64 = \\{} -> {} 1\n",
        parameters.join(" "),
        parameters[64]
    );
    let (message, kind, _) = check(&source).unwrap_err();
    assert_eq!(kind, Some("effect_unknown_callee"), "{message}");
}

/// Review of #63: a call of a value that is one of several known functions (the branches of an
/// `if` or a `match`) checks the callback against each of them.
#[test]
fn branches_of_a_called_value_check_their_callbacks() {
    const ALLOCATING: &str = "(\\y -> (Array.init y (\\i -> i)).length)";
    for body in [
        format!("\\n -> (if n > 0 then apply else apply) {ALLOCATING} n"),
        format!(
            "\\n ->\n    let invoke = if n > 0 then apply else apply\n    invoke {ALLOCATING} n"
        ),
        format!(
            "\\n ->\n    let invoke =\n        match n with\n        | 0 -> apply\n        | _ -> apply\n    invoke {ALLOCATING} n"
        ),
    ] {
        let (message, kind, _) =
            check(&format!("{APPLY}def user :: i64 -> i64 = {body}\n")).unwrap_err();
        assert_eq!(kind, Some("effect_alloc_in_no_alloc"), "{body}\n{message}");
    }
    check(&format!(
        "{APPLY}def user :: i64 -> i64 = \\n -> (if n > 0 then apply else apply) (\\y -> y + 1) n\n"
    ))
    .unwrap();
}

/// Review of #63: an attributed function that calls the functions it is given may only be
/// called with them. Stored, returned, passed on or captured, its later calls would pass
/// functions that nothing checks, so the use is refused where the value leaves.
#[test]
fn attributed_functions_that_call_their_parameters_do_not_escape() {
    const NO_TRAP: &str = "@no_trap\ndef apply :: (i64 -> i64) -> i64 -> i64 = \\f x -> f x\n";
    const RUNNER: &str = "record Runner { run: (i64 -> i64) -> i64 -> i64 }\n";
    for program in [
        format!(
            "{RUNNER}def make :: unit -> Runner = \\() -> Runner {{ run: apply }}\n\
             def user :: i64 -> i64 = \\n -> (make ()).run (\\y -> 10 / y) n\n"
        ),
        "def get :: unit -> ((i64 -> i64) -> i64 -> i64) = \\() -> apply\n".to_owned(),
        "def twice :: ((i64 -> i64) -> i64 -> i64) -> i64 = \\g -> g (\\y -> 10 / y) 0\n\
         def user :: unit -> i64 = \\() -> twice apply\n"
            .to_owned(),
        format!(
            "{RUNNER}def make :: unit -> Runner = \\() ->\n    let invoke = apply\n    Runner {{ run: invoke }}\n"
        ),
        "def user :: i64 -> i64 = \\n ->\n    let invoke = apply\n    let later = \\y -> invoke (\\z -> 10 / z) y\n    later n\n"
            .to_owned(),
    ] {
        let source = format!("{NO_TRAP}{program}");
        let (message, kind, at) = check(&source).unwrap_err();
        assert_eq!(kind, Some("effect_unknown_callee"), "{source}\n{message}");
        assert!(
            message.starts_with(
                "'Main.apply' is marked '@no_trap' and calls the functions it is given, but here it is used as a value whose calls are not checked"
            ),
            "{message}"
        );
        assert!(at == "apply", "{source}\n{at}");
    }
    // A partial application that supplies the callback leaves nothing unchecked, and a value
    // that is only called is checked at each call.
    check(&format!(
        "{NO_TRAP}record Step {{ run: i64 -> i64 }}\n\
         def make :: unit -> Step = \\() -> Step {{ run: apply (\\y -> y + 1) }}\n\
         def user :: i64 -> i64 = \\n ->\n    let invoke = apply\n    let bound = invoke (\\y -> y * 2)\n    invoke (\\y -> y) (bound n)\n"
    ))
    .unwrap();
    check(&format!(
        "{NO_TRAP}def user :: i64 -> i64 = \\n -> n |> apply (\\y -> y - 1)\n"
    ))
    .unwrap();
}

/// Review 3 of #63: aliases that use their source twice (`let b = if c then a else a`) are
/// followed once each, so a chain of them is checked in time linear in its length.
#[test]
fn chains_of_branching_aliases_are_followed_once() {
    let program = |callback: &str| {
        let mut body = "\\c n ->\n    let a0 = apply\n".to_owned();
        for level in 1..=40 {
            let previous = level - 1;
            body.push_str(&format!(
                "    let a{level} = if c then a{previous} else a{previous}\n"
            ));
        }
        body.push_str(&format!("    a40 {callback} n\n"));
        format!("{APPLY}def user :: bool -> i64 -> i64 = {body}")
    };
    check(&program("(\\y -> y + 1)")).unwrap();
    let (message, kind, _) =
        check(&program("(\\y -> (Array.init y (\\i -> i)).length)")).unwrap_err();
    assert_eq!(kind, Some("effect_alloc_in_no_alloc"), "{message}");
}

/// Review 3 of #63: `new [T](n, f)` and `new [|T|](n, f)` call the initializer with each index,
/// so a function that passes its parameter there has its callers' functions checked.
#[test]
fn collection_initializers_are_calls_of_the_initializer() {
    for (ty, new) in [
        ("[i64]", "new [i64](1, f)"),
        ("[|i64|]", "new [|i64|](1, f)"),
    ] {
        let fill = |attribute: &str| {
            format!("@{attribute}\ndef fill :: (i64 -> i64) -> {ty} = \\f -> {new}\n")
        };
        let (message, kind, at) = check(&format!(
            "{}def user :: unit -> {ty} = \\() -> fill (\\i -> 1 / i)\n",
            fill("no_trap")
        ))
        .unwrap_err();
        assert_eq!(kind, Some("effect_trap_in_no_trap"), "{new}\n{message}");
        assert!(at.starts_with("fill"), "{new}\n{at}");
        let (message, kind, at) = check(&format!(
            "{}def rec spin :: i64 -> i64 = \\i -> spin i\ndef user :: unit -> {ty} = \\() -> fill spin\n",
            fill("terminates")
        ))
        .unwrap_err();
        assert_eq!(
            kind,
            Some("effect_diverge_in_terminates"),
            "{new}\n{message}"
        );
        assert!(at.starts_with("fill"), "{new}\n{at}");
        check(&format!(
            "{}def user :: unit -> {ty} = \\() -> fill (\\i -> i + 1)\n",
            fill("no_trap")
        ))
        .unwrap();
    }
}

/// PR52 Item A: adapting a named function reference (user `def`, generic `def`, or builtin) to a
/// read callback emits a non-capturing adapter and therefore satisfies `@no_alloc`; an allocating
/// named function or a partial application still fails with `E1031`.
#[test]
fn named_function_read_callback_adapter_satisfies_no_alloc() {
    let check_current = |source: &str| -> Result<(), (String, Option<&'static str>)> {
        let source = format!("{source}{MAIN}");
        match tsuzuri::analyze_current(&source) {
            Ok(_) => Ok(()),
            Err(error) => {
                assert_eq!(error.code, "E1031", "{source}\n{}", error.message);
                Err((error.message.clone(), error.kind))
            }
        }
    };
    check_current(
        "def fold_own :: own i64 -> own i64 -> i64 = \\total value -> total + value * 3\n\
         def pick_second :: own 'a -> own 'a -> 'a = \\_ b -> b\n\
         def add_gen :: Add<'a> => own 'a -> own 'a -> 'a = \\a b -> a + b\n\
         @no_alloc\n\
         def sum_array :: ref [i64] -> i64 = \\xs -> Array.fold fold_own 0i64 xs\n\
         @no_alloc\n\
         def sum_generic :: ref [i64] -> i64 = \\xs -> Array.fold add_gen 0i64 xs\n\
         @no_alloc\n\
         def last_generic :: ref [i64] -> i64 = \\xs -> Array.fold pick_second 0i64 xs\n\
         @no_alloc\n\
         def max_array :: ref [i64] -> i64 = \\xs -> Array.fold Int.max 0i64 xs\n\
         @no_alloc\n\
         def sum_list :: ref [|i64|] -> i64 = \\ys -> List.fold fold_own 0i64 ys\n",
    )
    .unwrap();

    // Direct-call-only externs and builtins must still be rejected with E1008 even when adapted
    // by callback_adapter in 2027 edition.
    for (label, source, expected_kind) in [
        (
            "extern view",
            "record Point { x: i32 }\n\
             @trusted\n\
             extern view def read_pt :: ExternAddr -> Point\n\
             def read_all :: ref [ExternAddr] -> [Point] = \\xs -> Array.map read_pt xs\n",
            "extern_view_call_form",
        ),
        (
            "extern data",
            "@trusted\n\
             extern \"sym\" view def read_sym :: unit -> i32\n\
             def read_all :: ref [unit] -> [i32] = \\xs -> Array.map read_sym xs\n",
            "extern_view_call_form",
        ),
        (
            "ObjC.retain",
            "extern class TzProbe : ObjC.Object\n\
             def f :: unit -> (TzProbe -> TzProbe) = \\() -> ObjC.retain\n",
            "objc_builtin_not_called",
        ),
        (
            "ObjC message send",
            "extern class NSString : ObjC.Object {\n\
                 length :: unit -> i64u\n\
             }\n\
             def f :: unit -> (NSString -> i64u) = \\() -> NSString.length\n",
            "objc_method_not_called",
        ),
        (
            "Com.clone",
            "extern interface IA : Com.IUnknown \"6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011\" {}\n\
             def f :: unit -> (IA -> IA) = \\() -> Com.clone\n",
            "com_builtin_not_called",
        ),
        (
            "Com vtable method",
            "extern interface IA : Com.IUnknown \"6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011\" {\n\
                 ping :: unit -> i32\n\
             }\n\
             def f :: unit -> (IA -> i32) = \\() -> IA.ping\n",
            "com_method_not_called",
        ),
    ] {
        let err = tsuzuri::analyze_current(&format!("{source}{MAIN}")).unwrap_err();
        assert_eq!(err.code, "E1008", "{label}: {}", err.message);
        assert_eq!(err.kind, Some(expected_kind), "{label}: {}", err.message);
    }

    let (message, kind) = check_current(
        "def fold_alloc :: own i64 -> own i64 -> i64 = \\total value -> total + (Array.init value (\\i -> i)).length\n\
         @no_alloc\n\
         def sum_alloc :: ref [i64] -> i64 = \\xs -> Array.fold fold_alloc 0i64 xs\n",
    )
    .unwrap_err();
    assert_eq!(kind, Some("effect_alloc_in_no_alloc"), "{message}");

    let (message, kind) = check_current(
        "def fold_with :: own i64 -> own i64 -> own i64 -> i64 = \\k total value -> total + value * k\n\
         @no_alloc\n\
         def sum_partial :: own i64 -> ref [i64] -> i64 = \\k xs ->\n    let f = fold_with k\n    Array.fold f 0i64 xs\n",
    )
    .unwrap_err();
    assert_eq!(kind, Some("effect_alloc_in_no_alloc"), "{message}");

    let (message, kind) = check_current(
        "def fold_with_ref :: own i64 -> own i64 -> ref i64 -> i64 = \\k total value -> total + deref value * k\n\
         @no_alloc\n\
         def sum_partial_ref :: own i64 -> ref [i64] -> i64 = \\k xs -> Array.fold (fold_with_ref k) 0i64 xs\n",
    )
    .unwrap_err();
    assert_eq!(kind, Some("effect_alloc_in_no_alloc"), "{message}");
}

/// GB54: function values carried inside an exclusive slice `ref mut [(T -> U)..]` (directly, in a
/// record field, or in a union such as `Maybe`) make the callee open to effect checking.
#[test]
fn callbacks_in_exclusive_slices_are_checked_for_effects() {
    let check_rejected = |label: &str, source: &str, expected_at: &str| {
        let err = tsuzuri::analyze_current(source)
            .expect_err(&format!("{label}: expected E1031\n{source}"));
        assert_eq!(err.code, "E1031", "{label}: {}", err.message);
        assert_eq!(
            err.kind,
            Some("effect_unknown_callee"),
            "{label}: {}",
            err.message
        );
        let at = &source[err.span.start..err.span.end];
        assert!(
            at.contains(expected_at),
            "{label}: expected span containing {expected_at:?}, got {at:?}\n{}",
            err.message
        );
    };

    check_rejected(
        "direct index no_trap and terminates",
        r#"@no_trap
@terminates
def first :: ref mut [(i64 -> i64)..] -> i64 = \hooks ->
    if hooks.length > 0 then hooks[0] 1 else 0

def main :: Array<string> -> i32 = \args ->
    let zero = args.length
    let mut hooks: [i64 -> i64] = [\x -> x / zero]
    do! IO.puts (first (ref mut hooks))
    0
"#,
        "hooks[0]",
    );
    check_rejected(
        "try_at_mut with no_alloc, no_trap, terminates",
        r#"@no_alloc
@no_trap
@terminates
def first :: ref mut [(i64 -> i64)..] -> i64 = \hooks ->
    match Array.try_at_mut 0 hooks with
    | Some hook -> (deref hook) 1
    | None -> 0

def main :: unit -> i32 = \() -> 0
"#,
        "hook",
    );
    check_rejected(
        "forwarded function value placed into array and passed to slice callee",
        r#"def first :: ref mut [(i64 -> i64)..] -> i64 = \hooks ->
    if hooks.length > 0 then hooks[0] 1 else 0

@no_trap
def apply :: (i64 -> i64) -> i64 = \hook ->
    let mut hooks: [i64 -> i64] = [hook]
    first (ref mut hooks)

def main :: unit -> i32 = \() -> 0
"#,
        "first",
    );
    check_rejected(
        "record field holding exclusive slice of callbacks",
        r#"record Table {r} { hooks: ref mut {r} [(i64 -> i64)..], size: i64 }

@no_trap
def first :: mut Table -> i64 = \table ->
    if table.hooks.length > 0 then table.hooks[0] 1 else 0

def main :: unit -> i32 = \() -> 0
"#,
        "table.hooks[0]",
    );
    check_rejected(
        "Maybe holding exclusive slice of callbacks",
        r#"@no_trap
def first :: Maybe<ref mut [(i64 -> i64)..]> -> i64 = \slot ->
    match slot with
    | Some hooks -> if hooks.length > 0 then hooks[0] 1 else 0
    | None -> 0

def main :: unit -> i32 = \() -> 0
"#,
        "hooks[0]",
    );

    // Closed callers and non-callback exclusive slices remain accepted.
    tsuzuri::analyze_current(
        r#"def first :: ref mut [(i64 -> i64)..] -> i64 = \hooks -> if hooks.length > 0 then hooks[0] 1 else 0

@no_trap
def known :: i64 -> i64 = \n ->
    let mut hooks = [\x -> x + n]
    first (ref mut hooks)

@no_trap
def sum :: ref mut [i64..] -> i64 = \xs ->
    let mut total = 0
    for x in xs do total = total + x
    total

def main :: unit -> i32 = \() ->
    let mut xs = [1, 2]
    do! IO.puts $"{known 2} {sum (ref mut xs)}"
    0
"#,
    )
    .unwrap();
}

/// GC35 C: calling a function value obtained through a runtime handle (`Channel.try_recv`,
/// `Anchor.read_shared`, `Anchor.read`) is rejected under effect attributes.
#[test]
fn calls_of_functions_from_channels_and_anchors_are_rejected() {
    for (label, source) in [
        (
            "Channel.try_recv Owned.Function",
            r#"@no_trap
def run_next :: ref Channel<Owned.Function<i64, i64>> -> i64 = \queue ->
    match Channel.try_recv queue with
    | Channel.Item work -> Owned.call (ref work) 1
    | _ -> 0
def main :: unit -> i32 = \() -> 0
"#,
        ),
        (
            "Anchor.read_shared function field",
            r#"record Button { run: i64 -> i64 }
@no_trap
def click :: i64 -> Result<i64, Anchor.Error> = \key ->
    Anchor.read_shared (\(b: ref Button) -> b.run 1) key
def main :: unit -> i32 = \() -> 0
"#,
        ),
        (
            "Anchor.read function value under @no_trap",
            r#"record Button { run: i64 -> i64 }
@no_trap
def click :: i64 -> Result<i64, Anchor.Error> = \key ->
    Anchor.read (\(b: ref Button) -> b.run 1) key
def main :: unit -> i32 = \() -> 0
"#,
        ),
        (
            "Anchor.read function value under @terminates",
            r#"record Button { run: i64 -> i64 }
@terminates
def click :: i64 -> Result<i64, Anchor.Error> = \key ->
    Anchor.read (\(b: ref Button) -> b.run 1) key
def main :: unit -> i32 = \() -> 0
"#,
        ),
    ] {
        let err = tsuzuri::analyze_current(source)
            .expect_err(&format!("{label}: expected E1031\n{source}"));
        assert_eq!(err.code, "E1031", "{label}: {}", err.message);
        assert_eq!(
            err.kind,
            Some("effect_unknown_callee"),
            "{label}: {}",
            err.message
        );
    }
}
