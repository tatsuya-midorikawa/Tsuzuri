use tsuzuri::{analyze, llvm};

fn emit(source: &str, wasm: bool) -> String {
    let module = analyze(source)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
}

/// Both notations and the parenthesis-free argument forms must reach the same typed tree.
fn same_ir(sources: &[&str]) {
    for wasm in [false, true] {
        let expected = emit(sources[0], wasm);
        assert!(expected.contains(" @tz.fn.Main."), "{expected}");
        for source in &sources[1..] {
            assert_eq!(
                expected,
                emit(source, wasm),
                "wasm={wasm}\n{}\n{source}",
                sources[0]
            );
        }
    }
}

fn accepts(source: &str) {
    emit(source, false);
}

fn rejects(source: &str, code: &str, message: &str) {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
    assert!(
        error.message.contains(message),
        "{source}\n{}",
        error.message
    );
}

#[test]
fn keyword_and_symbol_notations_lower_identically() {
    same_ir(&[
        "fn f(x: i64) -> i64 { let r = &x; *r }",
        "fn f(x: i64) -> i64 { let r = ref x; deref r }",
    ]);
    same_ir(&[
        "fn f() -> i64 { let mut x = 1; let r = &mut x; *r = *r + 2; x }",
        "fn f() -> i64 { let mut x = 1; let r = ref mut x; deref r = deref r + 2; x }",
    ]);
    same_ir(&[
        "fn f() -> i64 { let mut x = 1; let r = &mut x; let s = &mut *r; *s = 2; let t = &*r; *t }",
        "fn f() -> i64 { let mut x = 1; let r = ref mut x; let s = ref mut r; deref s = 2; let t = ref r; deref t }",
    ]);
    same_ir(&[
        "record P { x: i64, y: i64 }\nfn f(p: &P, xs: &[i64]) -> i64 { let a = &p.x; let b = &xs[1]; *a + *b }",
        "record P { x: i64, y: i64 }\nfn f(p: ref P, xs: ref [i64]) -> i64 { let a = ref p.x; let b = ref xs[1]; deref a + deref b }",
    ]);
    same_ir(&[
        "fn replace(text: &mut string) -> unit { *text = \"changed\"; }\nfn f() -> i64 { let mut s = \"x\"; replace(&mut s); s.length }",
        "fn replace(text: ref mut string) -> unit { deref text = \"changed\"; }\nfn f() -> i64 { let mut s = \"x\"; replace(ref mut s); s.length }",
    ]);
}

#[test]
fn implicit_arguments_lower_like_explicit_borrows() {
    let declarations = "def add :: &mut i64 -> i64 -> unit\nfn add r n = *r = *r + n\n\
                        def read :: &i64 -> i64\nfn read r = *r\n\
                        def value :: i64 -> i64\nfn value n = n\n";
    same_ir(&[
        &format!(
            "{declarations}def f :: i64\nfn f = {{ let mut x = 1; add (&mut x) 2; let r = &mut x; add (&mut *r) 3; let v = read (&*r); add (&mut *r) v; let n = value (*r); read (&x) + n }}"
        ),
        &format!(
            "{declarations}def f :: i64\nfn f = {{ let mut x = 1; add (ref mut x) 2; let r = ref mut x; add (ref mut r) 3; let v = read ref r; add (ref mut r) v; let n = value (deref r); read ref x + n }}"
        ),
        &format!(
            "{declarations}def f :: i64\nfn f = {{ let mut x = 1; add x 2; let r = ref mut x; add r 3; let v = read r; add r v; let n = value r; read x + n }}"
        ),
    ]);
}

#[test]
fn implicit_arguments_accept_reference_returning_calls() {
    let declarations = "def loan :: ref mut i64 -> ref mut i64\nfn loan r = r\n\
                        def read :: ref i64 -> i64\nfn read r = deref r\n\
                        def value :: i64 -> i64\nfn value n = n\n";
    same_ir(&[
        &format!(
            "{declarations}def f :: i64\nfn f = {{ let mut n = 3; let first = read (ref (loan (ref mut n))); let second = value (deref (loan (ref mut n))); first + second + n }}"
        ),
        &format!(
            "{declarations}def f :: i64\nfn f = {{ let mut n = 3; let first = read (loan n); let second = value (loan n); first + second + n }}"
        ),
    ]);
    accepts(
        "def mark :: ref mut i64 -> unit\nfn mark r = deref r = 2\n\
         let twice = r -> { mark r; mark r; }\nlet mut n = 1\ntwice n\nn",
    );
}

#[test]
fn implicit_arguments_cover_places_functions_and_pipelines() {
    let declarations = "def apply :: ('a -> 'b) -> 'a -> 'b\nfn apply f x = f x\n\
                        def add :: ref i64 -> i64 -> i64\nfn add r n = deref r + n\n";
    same_ir(&[
        &format!(
            "{declarations}def f :: i64\nfn f = {{ let text = \"hello\"; let length = String.length; let count = apply length (ref text); let increment = add (ref count); increment (ref text |> length) }}"
        ),
        &format!(
            "{declarations}def f :: i64\nfn f = {{ let text = \"hello\"; let length = String.length; let count = apply length text; let increment = add count; increment (text |> length) }}"
        ),
    ]);
    let declarations = "record Box { text: string }\n";
    same_ir(&[
        &format!(
            "{declarations}def f :: i64\nfn f = {{ let box = Box {{ text: \"record\" }}; let array = [\"array\"]; let list = [|\"list\"|]; String.length (ref box.text) + String.length (ref array[0]) + String.length (ref list[0]) }}"
        ),
        &format!(
            "{declarations}def f :: i64\nfn f = {{ let box = Box {{ text: \"record\" }}; let array = [\"array\"]; let list = [|\"list\"|]; String.length box.text + String.length array[0] + String.length list[0] }}"
        ),
    ]);
    same_ir(&[
        "def f :: i64\nfn f = { let text = \"\\u{1f600}\"; let bytes = u8\"\\u{1f600}\"; let copied = clone_string ref text; String.length ref text + Utf8String.length ref bytes + copied.length + text.length }",
        "def f :: i64\nfn f = { let text = \"\\u{1f600}\"; let bytes = u8\"\\u{1f600}\"; let copied = clone_string text; String.length text + Utf8String.length bytes + copied.length + text.length }",
    ]);
    same_ir(&[
        "def f :: i64\nfn f = { let text = \"lambda\"; (\\(value: ref string) -> value.length) (ref text) }",
        "def f :: i64\nfn f = { let text = \"lambda\"; (\\(value: ref string) -> value.length) text }",
    ]);
    let declarations = "class Size<'a> { def size :: ref 'a -> i64 }\n\
                        instance Size<string> { fn size text = text.length }\n";
    same_ir(&[
        &format!(
            "{declarations}def f :: i64\nfn f = {{ let text = \"class\"; Size.size ref text }}"
        ),
        &format!("{declarations}def f :: i64\nfn f = {{ let text = \"class\"; Size.size text }}"),
    ]);
}

#[test]
fn implicit_arguments_preserve_inference_and_owned_parameters() {
    accepts(
        "def read :: ref 'a -> 'a\nfn read r = deref r\n\
         def relay :: 'a -> 'a\nfn relay x = read x\n\
         let n: i32 = relay 42\nn",
    );
    accepts(
        "def identity :: 'a -> 'a\nfn identity x = x\n\
         def narrow :: i32 -> [i32] -> i32\nfn narrow n values = n + values[0]\n\
         narrow (identity 20) (identity [22])",
    );
    rejects(
        "def take :: string -> i64\nfn take text = text.length\n\
         let text = \"owned\"\nlet n = take text\ntext.length + n",
        "E1012",
        "moved",
    );
    rejects(
        "def identity :: 'a -> 'a\nfn identity x = x\n\
         let mut n = 1\nlet r = ref mut n\nlet moved = identity r\nderef r",
        "E1012",
        "moved",
    );
    rejects("let n = 1\nlet r: ref i64 = n\n0", "E1003", "ref i64");
    rejects(
        "def read :: i64 -> i64\nfn read n = n\nlet n = 1\nread ref n",
        "E1003",
        "expected i64",
    );
    // A27: a call passed to a `ref` parameter whose result comes from its argument borrows that
    // argument, so `s` is not moved; a `let` takes `id s` by value and moves it.
    let identity = "def identity :: 'a -> 'a\nfn identity x = x\n";
    same_ir(&[
        &format!(
            "{identity}def f :: i64\nfn f = {{ let s = \"text\"; String.length (identity s) + s.length }}"
        ),
        &format!(
            "{identity}def f :: i64\nfn f = {{ let s = \"text\"; String.length (identity (ref s)) + s.length }}"
        ),
    ]);
    rejects(
        &format!(
            "{identity}def f :: i64\nfn f = {{ let s = \"text\"; let t = identity s; String.length t + s.length }}"
        ),
        "E1012",
        "moved",
    );
}

#[test]
fn implicit_arguments_preserve_borrow_safety() {
    let mark = "def mark :: ref mut i64 -> unit\nfn mark r = deref r = 2\n";
    for source in [
        "let n = 1\nmark n\nn",
        "let mut n = 1\nlet shared = ref n\nmark shared\nn",
        "record Box { n: i64 }\nlet mut box = Box { n: 1 }\nmark box.n\n0",
        "let mut values = [1]\nmark values[0]\n0",
        "let mut values = [|1|]\nmark values[0]\n0",
        "let mut n = 1\nlet shared = ref n\nmark n\nderef shared",
    ] {
        rejects(&format!("{mark}{source}"), "E1014", "");
    }
    let both = "def both :: ref mut i64 -> ref mut i64 -> unit\nfn both left right = ()\n";
    for source in [
        "let mut n = 1\nboth n n\nn",
        "let mut n = 1\nlet r = ref mut n\nboth r r\nn",
    ] {
        rejects(&format!("{both}{source}"), "E1014", "live borrow");
    }
    rejects(
        "def take :: string -> i64\nfn take text = text.length\n\
         let text = \"owned\"\nlet r = ref text\ntake r",
        "E1012",
        "cannot move a non-Copy value out of a reference",
    );
    rejects(
        "def identity :: ref string -> ref string\nfn identity text = text\n\
         let escaped = { let text = \"local\"; identity text }\nescaped.length",
        "E1013",
        "does not live long enough",
    );
    rejects(
        "def add :: ref mut i64 -> i64 -> unit\nfn add r n = deref r = deref r + n\n\
         let mut n = 1\nlet later = add n\nlater 2\nn",
        "E1005",
        "cannot capture",
    );
    rejects(
        "def keep :: ref string -> i64 -> i64\nfn keep text n = text.length + n\n\
         let escaped = { let text = \"local\"; keep text }\nescaped 0",
        "E1013",
        "does not live long enough",
    );
    for argument in ["&r", "r"] {
        accepts(&format!(
            "def read :: ref ref i64 -> i64\nfn read r = deref deref r\ndef f :: i64\nfn f = {{ let n = 42; let r = ref n; read {argument} }}"
        ));
    }
}

#[test]
fn prefix_arguments_need_no_parentheses() {
    let declarations = "def add :: &mut i64 -> i64 -> unit\nfn add r n = *r = *r + n\n\
                        def read :: &i64 -> i64\nfn read r = *r\n";
    same_ir(&[
        &format!(
            "{declarations}def f :: i64\nfn f = {{ let mut x = 1; add (&mut x) 2; let r = &mut x; add (&mut *r) 3; let v = read (&*r); add (&mut *r) v; read (&x) }}"
        ),
        &format!(
            "{declarations}def f :: i64\nfn f = {{ let mut x = 1; add &mut x 2; let r = &mut x; add &mut *r 3; let v = read &*r; add &mut *r v; read &x }}"
        ),
        &format!(
            "{declarations}def f :: i64\nfn f = {{ let mut x = 1; add (ref mut x) 2; let r = ref mut x; add (ref mut r) 3; let v = read ref r; add (ref mut r) v; read ref x }}"
        ),
    ]);
    same_ir(&[
        "def pick :: i64 -> i64 -> i64\nfn pick a b = a - b\ndef f :: &i64 -> i64\nfn f r = pick (*r) 1",
        "def pick :: i64 -> i64 -> i64\nfn pick a b = a - b\ndef f :: &i64 -> i64\nfn f r = pick *r 1",
        "def pick :: i64 -> i64 -> i64\nfn pick a b = a - b\ndef f :: &i64 -> i64\nfn f r = pick (deref r) 1",
    ]);
    // Spaced or unspaced operators stay binary; only a tight prefix after whitespace is an argument.
    same_ir(&[
        "fn f(a: i64, b: i64) -> i64 { (a * b) + (a & b) }",
        "fn f(a: i64, b: i64) -> i64 { a*b + (a&b) }",
        "fn f(a: i64, b: i64) -> i64 { a * b + (a & b) }",
    ]);
    same_ir(&[
        "fn f(a: bool, b: bool) -> bool { a && b }",
        "fn f(a: bool, b: bool) -> bool { a &&b }",
    ]);
    // At the head of an expression a symbol prefix still covers the whole application.
    same_ir(&[
        "def get :: &i64 -> &i64\nfn get r = r\ndef f :: &i64 -> i64\nfn f r = *(get r)",
        "def get :: &i64 -> &i64\nfn get r = r\ndef f :: &i64 -> i64\nfn f r = *get r",
        "def get :: &i64 -> &i64\nfn get r = r\ndef f :: &i64 -> i64\nfn f r = deref (get r)",
    ]);
}

#[test]
fn keyword_forms_take_exactly_one_operand() {
    let mark = "def mark :: ref mut i64 -> i64 -> unit\nfn mark r n = deref r = n\n";
    rejects(
        &format!("{mark}let mut value = 0\nmark ref mut value 1\nvalue"),
        "E0002",
        "write '(ref mut value)'",
    );
    accepts(&format!(
        "{mark}let mut value = 0\nmark (ref mut value) 1\nvalue"
    ));
    let get = "def get :: ref i64 -> ref i64\nfn get r = ref r\n";
    rejects(
        &format!("{get}let x = 1\nderef get ref x"),
        "E0002",
        "write '(deref get)'",
    );
    accepts(&format!("{get}let x = 1\nderef (get ref x)"));
    accepts(&format!("{get}let x = 1\nlet r = ref x\nderef get(r)"));
    rejects("let x = 1\nlet r = ref x (x)\n0", "E0002", "'ref' takes");
    // The last argument, operators, casts, and assignment may follow a keyword form.
    accepts(
        "def replace :: ref mut string -> unit\nfn replace text = deref text = \"new\"\n\
         let mut s = \"old\"\nreplace ref mut s\nlet r = ref s\nlet n = 2i32\n(deref r).length + deref ref n as i64",
    );
}

#[test]
fn keyword_ref_reborrows_statically_known_references() {
    // `ref r` on `ref mut T` is a shared reborrow, so the exclusive reference stays usable.
    accepts(
        "def f :: i64\nfn f = { let mut x = 1; let r = ref mut x; let s = ref r; let v = deref s; deref r = v + 1; x }",
    );
    // A reborrow keeps one level: `ref rr` on `ref ref i64` is `&*rr`, still `ref ref i64`.
    rejects(
        "let v = 5l\nlet r = ref v\nlet rr = &r\nlet back: ref i64 = ref rr\n0",
        "E1003",
        "expected i64, found ref i64",
    );
    accepts("let v = 5\nlet r = ref v\nlet rr = &r\nlet back: &&i64 = ref rr\n0");
    rejects(
        "let value = 1\nlet r = ref value\nlet m = ref mut r\n0",
        "E1014",
        "shared reference",
    );
    rejects(
        "let value = 1\nlet m = ref mut value\n0",
        "E1014",
        "'ref mut'",
    );
    // A type variable is a value type: `ref x` borrows `x: 'a` rather than reborrowing it.
    accepts(
        "def size :: ref 'a -> i64\nfn size r = 8\ndef f :: 'a -> i64\nfn f x = size ref x\ndef g :: i64\nfn g = f 1",
    );
    rejects(
        "def apply :: ('a -> 'b) -> 'a -> 'b\nfn apply f x = f x\nlet v = 1\nlet r = ref v\nlet g = p -> deref (ref p)\napply g r",
        "E1015",
        "'ref' must know",
    );
    // A lambda argument is checked after the others, so `p` is known to be a reference here.
    accepts(
        "def apply :: ('a -> 'b) -> 'a -> 'b\nfn apply f x = f x\nlet v = 1\nlet r = ref v\napply (p -> deref (ref p)) r",
    );
    accepts(
        "def apply :: ('a -> 'b) -> 'a -> 'b\nfn apply f x = f x\nlet v = 1\napply (p -> deref (ref p)) v",
    );
    accepts(
        "def apply :: (ref i64 -> i64) -> ref i64 -> i64\nfn apply f x = f x\nlet v = 1\nlet r = ref v\napply (p -> deref (ref p)) r",
    );
}

#[test]
fn reference_types_accept_keywords_and_double_ampersand() {
    rejects("let x: ref ref mut i64 = 1\n0", "E1003", "ref ref mut i64");
    rejects("let x: &&mut i64 = 1\n0", "E1003", "ref ref mut i64");
    rejects("let x: & &i64 = 1\n0", "E1003", "ref ref i64");
    rejects(
        "let x: ref (i64 -> i64) = 1\n0",
        "E1003",
        "ref (i64 -> i64)",
    );
    rejects(
        "let x: ref mut [|ref string|] * ref Vec<i64> = 1\n0",
        "E1003",
        "(ref mut [|ref string|] * ref Vec<i64>)",
    );
    same_ir(&[
        "def f :: &mut [i64] -> &i64 -> i64\nfn f xs r = xs.length + *r",
        "def f :: ref mut [i64] -> ref i64 -> i64\nfn f xs r = xs.length + deref r",
    ]);
}

#[test]
fn diagnostics_guide_between_notations() {
    rejects(
        "def mark :: ref mut i64 -> unit\nfn mark r = deref r = 3\nlet mut value = 0\nmark mut value\nvalue",
        "E0002",
        "write 'ref mut x'",
    );
    rejects("let x = 3\nlet y = 2 *x\ny", "E1005", "'a * b'");
    rejects("let x = 3\nlet r = &x\nlet y = x &r\ny", "E1005", "'a & b'");
    let error = analyze("let x = 3\nlet r = &x\nlet y = x (*r)\ny").unwrap_err();
    assert_eq!(error.code, "E1005");
    assert!(!error.message.contains("spaces"), "{}", error.message);
    rejects(
        "let x = 3\nderef x",
        "E1005",
        "'deref' requires a reference",
    );
    rejects("let x = 3\n*x", "E1005", "dereference requires a reference");
}

#[test]
fn keyword_forms_work_in_pattern_arguments_and_guards() {
    let above = "def (|Above|_|) :: &i64 -> i64 -> bool\nfn (|Above|_|) limit n = n > *limit\n";
    same_ir(&[
        &format!(
            "{above}def f :: i64 -> i64\nfn f n = {{ let limit = 3; match n with | Above (&limit) -> 1 | _ -> 0 }}"
        ),
        &format!(
            "{above}def f :: i64 -> i64\nfn f n = {{ let limit = 3; match n with | Above (ref limit) -> 1 | _ -> 0 }}"
        ),
        &format!(
            "{above}def f :: i64 -> i64\nfn f n = {{ let limit = 3; match n with | Above limit -> 1 | _ -> 0 }}"
        ),
    ]);
    let positive = "def positive :: &i64 -> bool\nfn positive r = *r > 0\n";
    same_ir(&[
        &format!(
            "{positive}def classify :: i64 -> i64\nfn classify x\n    | positive (&x) -> 1\n    | otherwise -> 0"
        ),
        &format!(
            "{positive}def classify :: i64 -> i64\nfn classify x\n    | positive ref x -> 1\n    | otherwise -> 0"
        ),
        &format!(
            "{positive}def classify :: i64 -> i64\nfn classify x\n    | positive x -> 1\n    | otherwise -> 0"
        ),
    ]);
}

#[test]
fn ref_and_deref_are_reserved_words() {
    for source in [
        "let ref = 1\n0",
        "def deref :: i64 -> i64\nfn deref x = x\n0",
        "record R { ref: i64 }\n0",
    ] {
        rejects(source, "E0002", "expected an identifier");
    }
    accepts("let ref_count = 1\nlet dereference = 2\nlet refs = 3\nref_count + dereference + refs");
    let error =
        tsuzuri::analyze_modules(&[("ref.tz", "def one :: i64\nfn one = 1"), ("Main.tz", "0")])
            .expect_err("keyword module name");
    assert_eq!(error.code, "E1011", "{}", error.message);
}

#[test]
fn explicit_ref_rvalue_promotes_to_statement_temporary() {
    use std::fs;
    use std::path::Path;
    use std::process::Command;

    // 1. Place borrows produce identical IR in both notations and across native/wasm.
    same_ir(&[
        "def read :: &string -> i64\nfn read s = s.length\ndef f :: i64\nfn f = { let s = \"place\"; read (&s) }",
        "def read :: ref string -> i64\nfn read s = s.length\ndef f :: i64\nfn f = { let s = \"place\"; read (ref s) }",
    ]);

    // 2. Explicit `ref <rvalue>` (and `&<rvalue>` in edition 2026) works in multi-arg generic class
    //    methods, slice/array builders, arithmetic rvalues, tuples, match scrutinees, and relay calls.
    same_ir(&[
        "def id :: &string -> &string\nfn id s = s\ndef f :: &string -> bool\nfn f suite = Eq.eq suite (&\"std\") && (id (&(\"a\" + \"b\"))).length == 2",
        "def id :: ref string -> ref string\nfn id s = s\ndef f :: ref string -> bool\nfn f suite = Eq.eq suite (ref \"std\") && (id (ref (\"a\" + \"b\"))).length == 2",
    ]);

    // 3. Negative soundness cases: statement/block/branch/function escapes, A31 store escapes,
    //    drop-order inversions, and `ref mut <rvalue>` must all be rejected.
    for (source, code) in [
        // Returning a borrow of `ref <rvalue>` from a function (direct or relayed).
        (
            "def bad :: Vec<i64> -> ref [i64]\nfn bad v = ref (Vec.to_array v)\n0",
            "E1013",
        ),
        (
            "def id :: ref [i64] -> ref [i64]\nfn id xs = xs\ndef bad :: Vec<i64> -> ref [i64]\nfn bad v = id (ref (Vec.to_array v))\n0",
            "E1013",
        ),
        // Carrying `ref <rvalue>` across statements via `let`.
        (
            "let v = Vec.of_array [9]\nlet r = ref (Vec.to_array v)\nr[0]",
            "E1013",
        ),
        ("let r = ref \"hello\"\nr.length", "E1013"),
        // Escaping a block or conditional branch.
        (
            "let s = \"ok\"\nlet n = String.length (if true then ref (\"a\" + \"b\") else ref s)\nn",
            "E1013",
        ),
        (
            "let n = String.length ({ let p = \"a\"; ref (p + \"b\") })\nn",
            "E1013",
        ),
        // A31 store escape into an outer local `Vec` or through a `ref mut` parameter.
        (
            "def mk :: unit -> string\nfn mk _ = \"x\" + \"y\"\nlet mut out: Vec<ref string> = Vec.of_array []\nVec.push_mut (ref (mk ())) (ref mut out)\n0",
            "E1013",
        ),
        (
            "def mk :: unit -> string\nfn mk _ = \"x\" + \"y\"\ndef bad :: ref mut Vec<ref string> -> unit\nfn bad out = Vec.push_mut (ref (mk ())) out\n0",
            "E1013",
        ),
        // Select guard storing a `ref <rvalue>` temporary into an outer binding or container
        // before the send expression, even when every arm overwrites that binding/container.
        (
            "let seed = \"seed\"\n\
             let mut slot = ref seed\n\
             let ch: Channel<i64> = Channel.make 1\n\
             let out = select\n\
                 | send (String.length slot) to ch when ({ slot = ref (\"a\" + \"b\"); true }) -> { slot = ref seed; 1 }\n\
                 | default -> { slot = ref seed; 0 }\n\
             out + String.length slot\n",
            "E1013",
        ),
        (
            "let mut bag: Vec<ref string> = Vec.of_array []\n\
             let ch: Channel<i64> = Channel.make 1\n\
             let out = select\n\
                 | send (String.length bag[0]) to ch when ({ Vec.push_mut (ref (\"a\" + \"b\")) (ref mut bag); true }) -> { bag = Vec.of_array []; 1 }\n\
                 | default -> { bag = Vec.of_array []; 0 }\n\
             out + bag.length\n",
            "E1013",
        ),
        // Reverse drop-order violation between two statement-lived temporaries (`Holder` made 1st
        // drops 2nd, after `mk ()` made 2nd drops 1st).
        (
            "record Holder { cell: Mutex<[unit -> i64]> }\n\
             instance Drop<Holder> { fn drop h = { let _ = Mutex.with_lock (ref h.cell) (\\s -> s[0] ()); () } }\n\
             def id_h :: ref Holder -> ref Holder\nfn id_h h = h\n\
             def id_s :: ref string -> ref string\nfn id_s s = s\n\
             def tie :: ref Holder -> ref string -> i64\n\
             fn tie h s = { Mutex.with_lock (ref h.cell) (\\slot -> Array.write 0 (\\() -> s.length) slot); 0 }\n\
             tie (id_h (ref (Holder { cell: Mutex.create [\\() -> 0] }))) (id_s (ref (String.repeat 2 (ref \"abcd\"))))\n",
            "E1013",
        ),
        // `ref mut <rvalue>` remains rejected.
        (
            "def mark :: ref mut [i64] -> unit\nfn mark xs = ()\nlet v = Vec.of_array [1]\nmark (ref mut (Vec.to_array v))\n0",
            "E1013",
        ),
        (
            "def bump :: ref mut i64 -> unit\nfn bump r = deref r = deref r + 1\nbump (ref mut (1 + 2))\n0",
            "E1013",
        ),
    ] {
        let error = analyze(source).expect_err(source);
        assert_eq!(
            error.code, code,
            "{source}\n{}: {}",
            error.code, error.message
        );
    }

    // 4. End-to-end execution across native and wasm32 at -O0 and -O3 with zero leaks and exact
    //    reverse drop order for user `Drop` temporaries.
    let program = r#"record Droppable { id: i64, log: Arc<Mutex<i64>> }
instance Drop<Droppable> {
    fn drop d =
        let id = d.id
        Mutex.with_lock (Arc.get (ref d.log)) (\st -> { deref st = deref st * 10 + id; () })
}

def id_ref :: ref 'a -> ref 'a = \r -> r
def pick_ch { r } :: ref string -> ref { r } Channel<i64> -> ref { r } Channel<i64> = \_ ch -> ch
def sum_slice :: ref [i64] -> i64 = \xs -> Array.fold (\acc x -> acc + x) 0 xs
def add_ref :: ref i64 -> i64 = \r -> deref r + 100
def pair_ids :: (ref Droppable * ref Droppable) -> i64 = \(a, b) -> a.id * 10 + b.id

test "a48 rvalue ref zero leaks and drop order" =
    let mut v: Vec<i64> = Vec.of_array [10]
    Vec.push_mut 20 (ref mut v)
    Vec.push_mut 30 (ref mut v)
    let suite = "std"
    let ch: Channel<i64> = Channel.make 1
    let start = Alloc.snapshot ()
    let ok_eq = Eq.eq (ref suite) (ref "std") && !Eq.eq (ref suite) (ref "ext")
    let built = sum_slice (id_ref (ref (Vec.to_array (Vec.clone (ref v)))))
    let lit_sum = sum_slice (id_ref (ref [4i64, 5i64, 6i64]))
    let arith = add_ref (ref (20 + 22))
    let matched = match ref (Maybe.Some (suite + "!")) with
        | Some s -> s.length
        | None -> 0
    let mut loop_acc = 0
    let mut i = 0
    while i < 3 && Eq.eq (ref "go") (ref ("g" + "o")) do
        loop_acc = loop_acc + (id_ref (ref [i + 1, 10])).length
        i = i + 1
    let sel = select
        | recv _ from pick_ch (ref ("skip" + "!")) (ref ch) when Eq.eq (ref "no") (ref ("y" + "es")) -> 99
        | send 7 to ch when Eq.eq (ref "ok") (ref ("o" + "k")) -> 7
        | default -> 0
    let _ = Channel.recv ch
    let used = Alloc.since start
    assert (ok_eq && built == 60 && lit_sum == 15 && arith == 142 && matched == 4 && loop_acc == 6 && sel == 7)
    assert (used.allocs == used.frees)

    let log = Arc.new (Mutex.create 0)
    let log_ref = ref log
    let mk = \id -> Droppable { id: id, log: Arc.share log_ref }
    let seen = pair_ids (ref (mk 1), ref (mk 2))
    let order = Mutex.with_lock (Arc.get log_ref) (\st -> deref st)
    assert (seen == 12 && order == 21)

    let log2 = Arc.new (Mutex.create 0)
    let log2_ref = ref log2
    let mk2 = \id -> Droppable { id: id, log: Arc.share log2_ref }
    let tag_of = \(d: ref Droppable) -> d.id
    let tbl = (match tag_of (ref (mk2 1)) with | 0 -> 10 | 1 -> 20 | 2 -> 30 | 3 -> 40 | _ -> 50) + (mk2 2).id
    let tbl_order = Mutex.with_lock (Arc.get log2_ref) (\st -> deref st)
    assert (tbl == 22 && tbl_order == 12)
"#;
    struct Scratch(std::path::PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/scratch")
        .join("a48");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let _scratch = Scratch(root.clone());
    fs::write(root.join("Main.tz"), program).unwrap();
    for target in ["native", "wasm32"] {
        for opt in ["-O0", "-O3"] {
            let output = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
                .args(["test", root.to_str().unwrap(), "--target", target, opt])
                .env("TSUZURI_CACHE_DIR", root.join("cache"))
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "target={target} opt={opt}\nstdout={}\nstderr={}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }
    // Two-phase borrows (A47): implicit, keyword `ref mut`, and symbolic `&mut` produce identical IR.
    let two_phase_decls = "record Env { n: i64 }\ndef read_env :: &Env -> i64\nfn read_env e = e.n\ndef step :: &mut Env -> i64 -> unit\nfn step e v = *e = Env { n: v + 1 }\n";
    same_ir(&[
        &format!(
            "{two_phase_decls}def f :: i64\nfn f = {{ let mut e = Env {{ n: 5 }}; step (&mut e) (read_env (&e)); step (&mut e) e.n; e.n }}"
        ),
        &format!(
            "{two_phase_decls}def f :: i64\nfn f = {{ let mut e = Env {{ n: 5 }}; step (ref mut e) (read_env (ref e)); step (ref mut e) e.n; e.n }}"
        ),
        &format!(
            "{two_phase_decls}def f :: i64\nfn f = {{ let mut e = Env {{ n: 5 }}; step e (read_env e); step e e.n; e.n }}"
        ),
    ]);
}

#[test]
fn element_exclusive_borrows_lower_identically_across_notations_in_2027() {
    use tsuzuri::syntax::Edition;
    let decls = "record Item { count: i64 }\ndef bump :: ref mut i64 -> unit = \\r -> deref r = deref r + 1\ndef touch :: ref mut Item -> unit = \\it -> it.count = it.count + 10\n";
    let variants = [
        format!(
            "{decls}def f :: ref mut [Item..] -> [i64; 2] -> i64 = \\items fix_in -> {{ let mut xs = [1, 2]; let mut fix = fix_in; bump (ref mut xs[0]); bump (ref mut fix[1]); touch (ref mut items[0]); bump (ref mut items[0].count); xs[0] + fix[1] + items[0].count }}"
        ),
        format!(
            "{decls}def f :: ref mut [Item..] -> [i64; 2] -> i64 = \\items fix_in -> {{ let mut xs = [1, 2]; let mut fix = fix_in; bump xs[0]; bump fix[1]; touch items[0]; bump items[0].count; xs[0] + fix[1] + items[0].count }}"
        ),
    ];
    for wasm in [false, true] {
        let expected_mod = tsuzuri::analyze_with_edition(&variants[0], Edition::E2027).unwrap();
        let expected = llvm::emit_target(&expected_mod, llvm::Entry::Library, wasm).unwrap();
        for variant in &variants[1..] {
            let module = tsuzuri::analyze_with_edition(variant, Edition::E2027).unwrap();
            let actual = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
            assert_eq!(expected, actual, "wasm={wasm}\n{variant}");
        }
    }
}
