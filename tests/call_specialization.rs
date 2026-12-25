use std::fmt::Write;
use tsuzuri::{analyze, analyze_modules, llvm};

fn body<'a>(ir: &'a str, name: &str) -> &'a str {
    ir.split("\n\n")
        .find(|block| {
            block.starts_with("define ")
                && block.lines().next().unwrap().contains(&format!("@{name}("))
        })
        .unwrap_or_else(|| panic!("missing {name}"))
}

#[test]
fn known_continuations_use_direct_workers_and_entry_block_storage() {
    let module = analyze_modules(&[
        ("Main.tz", "def run :: i64 -> i64\nfn run offset = Identity { let! x = 20; return x + offset }\nrun 22"),
        ("Identity.tc", include_str!("fixtures/computations/Identity.tc")),
    ])
    .unwrap();
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    let worker = body(&ir, "tz.fn.Main.run");
    assert!(worker.contains("@tz.specialized."));
    assert!(!worker.contains("@tz.alloc("));
    // Storage, if the worker has any, is in the entry block; `offset` and `x` are values (PB16).
    let first_non_alloca = worker
        .lines()
        .find(|line| line.starts_with("  ") && !line.contains(" = alloca "))
        .and_then(|line| worker.find(line))
        .unwrap();
    assert!(
        worker
            .rfind("alloca")
            .is_none_or(|slot| slot < first_non_alloca)
    );
    assert_eq!(ir, llvm::emit(&module, llvm::Entry::Library).unwrap());
    llvm::emit_target(&module, llvm::Entry::Library, true).unwrap();
}

#[test]
fn standard_maybe_result_continuations_use_allocation_free_workers() {
    let module = analyze(
        "def option :: i64 -> i64
         fn option offset = Maybe.get (Maybe { let! x = Some 20; return x + offset })
         def result :: i64 -> i64
         fn result offset =
             let value: Result<i64, i64> = Result { let! x = Ok 20; return x + offset }
             Result.get value",
    )
    .unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        // PM29: standard `Maybe { ... }` and `Result { ... }` lower directly to `match` with zero
        // continuation lambdas, zero specialization workers, zero heap allocations, and zero indirect calls.
        assert!(!ir.contains("@tz.fn.$lambda."), "wasm={wasm}");
        let mut visited = std::collections::BTreeSet::new();
        let mut pending = Vec::new();
        for name in ["option", "result"] {
            let fn_body = body(&ir, &format!("tz.fn.Main.{name}"));
            assert!(!fn_body.contains("@tz.specialized."), "{name} wasm={wasm}");
            pending.push(format!("tz.fn.Main.{name}"));
        }
        while let Some(name) = pending.pop() {
            if !visited.insert(name.clone()) {
                continue;
            }
            for line in body(&ir, &name)
                .lines()
                .filter(|line| line.contains("call "))
            {
                let (_, call) = line.split_once("call ").unwrap();
                let (_, target) = call.split_once('@').expect("no indirect callback");
                let target = target.split('(').next().unwrap();
                assert_ne!(target, "tz.alloc", "{name}: {line}");
                assert_ne!(target, "tz.closure.clone", "{name}: {line}");
                if target.starts_with("tz.") {
                    pending.push(target.to_owned());
                }
            }
        }
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
    }
}

#[test]
fn owned_captures_and_dynamic_effectful_cases_use_their_correct_paths() {
    let module = analyze_modules(&[
        (
            "Optimization.tz",
            include_str!("fixtures/computations/Optimization.tz"),
        ),
        ("Skew.tc", include_str!("fixtures/computations/Skew.tc")),
    ])
    .unwrap();
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    for name in [
        "opt_read_array",
        "opt_read_string",
        "opt_pipeline",
        "opt_initializer",
        "opt_mutual",
    ] {
        assert!(
            body(&ir, &format!("tz.fn.Optimization.{name}")).contains("@tz.specialized."),
            "{name}",
        );
    }
    for name in ["opt_consumed_string", "opt_mutable_bound_array"] {
        let worker = body(&ir, &format!("tz.fn.Optimization.{name}"));
        assert!(worker.contains("i1 true)"), "{name}");
        assert!(!worker.contains("@tz.specialized."), "{name}");
        // The closure points to a static descriptor, which names the apply wrapper.
        let descriptor = worker
            .lines()
            .find_map(|line| {
                let (_, target) = line.split_once("ptr @")?;
                let target = target.split(',').next()?;
                target.starts_with("tz.desc.").then_some(target)
            })
            .expect("a captured closure has a descriptor");
        let definition = ir
            .lines()
            .find(|line| line.starts_with(&format!("@{descriptor} = ")))
            .expect("the descriptor is defined");
        let wrapper = definition
            .split_once("ptr @")
            .and_then(|(_, target)| target.split(',').next())
            .filter(|target| target.starts_with("tz.apply."))
            .expect("a descriptor starts with its apply wrapper");
        assert!(
            body(&ir, wrapper).contains("call ptr @tz.env.clone."),
            "{name}"
        );
    }
    let replaced = body(&ir, "tz.fn.Optimization.opt_callee_replaced");
    assert!(replaced.contains("@tz.closure.clone"));
    assert!(!replaced.contains("@tz.specialized."));
    let count = ir
        .matches("define internal fastcc i64 @tz.specialized.")
        .count();
    assert!(count > 0 && count < 100);
    assert_eq!(ir, llvm::emit(&module, llvm::Entry::Library).unwrap());
}

#[test]
fn only_unobserved_single_use_copies_are_transferred() {
    let module = analyze(
        "def once :: [i64] -> [i64]\nfn once values = values
         def observed :: [i64] -> [i64]\nfn observed values = {
             let copy = values;
             assert (values.length == copy.length);
             copy
         }",
    )
    .unwrap();
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert!(!body(&ir, "tz.fn.Main.once").contains("@tz.alloc("));
    assert!(body(&ir, "tz.fn.Main.observed").contains("@tz.alloc("));
}

#[test]
fn stores_single_scalar_captures_without_an_environment_allocation() {
    for scalar in ["bool", "i8", "i16u", "i32", "i64u", "i128u", "f32", "f64"] {
        let module = analyze(&format!(
            "def make :: bool -> {scalar} -> (unit -> {scalar})\nfn make flag value = if flag then \\unused -> value else \\unused -> value"
        )).unwrap();
        for wasm in [false, true] {
            let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
            let make = body(&ir, "tz.fn.Main.make");
            let width = match scalar {
                "i128u" => 128,
                "i64u" | "f64" => 64,
                _ => 32,
            };
            let fits = width <= if wasm { 32 } else { usize::BITS };
            assert_eq!(make.contains("inttoptr"), fits, "{scalar} wasm={wasm}");
            assert_eq!(make.contains("@tz.alloc("), !fits, "{scalar} wasm={wasm}");
            assert_eq!(
                ir,
                llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
            );
        }
    }
}

#[test]
fn specialization_budget_falls_back_instead_of_growing_unbounded() {
    let mut source = String::from(
        "def apply :: (i64 -> i64) -> i64 -> i64\nfn apply body value = body value
         def probe :: i64 -> i64\nfn probe offset = {\nlet values = [offset];\nlet mut total = 0;\n",
    );
    for value in 0..520 {
        writeln!(
            source,
            "total = total + apply (x -> x + values[0]) {value};"
        )
        .unwrap();
    }
    source.push_str("total\n}");
    let module = analyze(&source).unwrap();
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    let specialized_calls = body(&ir, "tz.fn.Main.probe")
        .lines()
        .filter(|line| line.contains("call ") && line.contains("@tz.specialized."))
        .count();
    assert_eq!(specialized_calls, llvm::Limits::default().per_body);
    assert_eq!(ir, llvm::emit(&module, llvm::Entry::Library).unwrap());
}

/// The callee text of a `call` line: everything between `call ` and the argument list.
fn callee(line: &str) -> &str {
    let (_, call) = line.split_once("call ").unwrap();
    call.split_once('(').map_or(call, |(callee, _)| callee)
}

/// Every function that `roots` reach through calls. Each call on the way names its callee and the
/// callees never allocate, clone a closure, or go through a closure wrapper.
fn reachable_workers(ir: &str, roots: &[&str]) -> std::collections::BTreeSet<String> {
    let mut visited = std::collections::BTreeSet::new();
    let mut pending: Vec<String> = roots.iter().map(|name| (*name).to_owned()).collect();
    while let Some(name) = pending.pop() {
        if !visited.insert(name.clone()) {
            continue;
        }
        for line in body(ir, &name)
            .lines()
            .filter(|line| line.contains("call "))
        {
            let callee = callee(line);
            let (_, target) = callee
                .split_once('@')
                .unwrap_or_else(|| panic!("{name}: indirect call: {line}"));
            assert_ne!(target, "tz.alloc", "{name}: {line}");
            assert_ne!(target, "tz.closure.clone", "{name}: {line}");
            assert!(!target.starts_with("tz.apply."), "{name}: {line}");
            if target.starts_with("tz.") {
                pending.push(target.to_owned());
            }
        }
    }
    visited
}

#[test]
fn standard_let_chain_workers_are_direct_and_allocation_free() {
    // PM29: multi-stage standard `Maybe` / `Result` `let!` chains lower directly to `match`
    // without emitting any continuation lambdas, specialization workers, or heap allocations.
    let module = analyze(
        "def run :: i64 -> i64
         fn run offset = Maybe.get (Maybe { let! x = Some 20; let! y = Some (x + offset); return x + y })
         def checked :: i64 -> i64
         fn checked offset =
             let value: Result<i64, i64> = Result { let! x = Ok 20; let! y = Ok (x + offset); return x + y }
             Result.get value",
    )
    .unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert!(!ir.contains("@tz.fn.$lambda."), "wasm={wasm}");
        for name in ["run", "checked"] {
            let root = format!("tz.fn.Main.{name}");
            assert!(!body(&ir, &root).contains("@tz.specialized."), "{name}");
            reachable_workers(&ir, &[&root]);
        }
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
    }
}

#[test]
fn known_local_function_values_call_directly() {
    let module = analyze(
        "def add3 :: i64 -> i64 -> i64 -> i64
         fn add3 a b c = a + b + c
         def let_twice :: i64 -> i64 -> i64
         fn let_twice a b = { let add = \\x -> x + a; add (add b) }
         def let_plain :: i64 -> i64
         fn let_plain b = { let inc = \\x -> x + 1; inc (inc b) }
         def partial :: i64 -> i64
         fn partial x = { let f = add3 1 2; f (f x) }",
    )
    .unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        for name in ["let_twice", "let_plain", "partial"] {
            let function = body(&ir, &format!("tz.fn.Main.{name}"));
            let direct = function
                .lines()
                .filter(|line| line.contains("call "))
                .filter(|line| {
                    let callee = callee(line);
                    callee.contains("@tz.specialized.") || callee.contains("@tz.fn.")
                })
                .count();
            // Both calls name the lambda or its worker; neither goes through the closure's code pointer.
            assert!(direct >= 2, "{name} wasm={wasm}: {function}");
            assert!(!function.contains("call i64 %"), "{name} wasm={wasm}");
        }
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
    }
}

fn returns(function: &str) -> usize {
    function
        .lines()
        .filter(|line| line.starts_with("  ret "))
        .count()
}

#[test]
fn union_results_return_through_one_slot() {
    let module = analyze(
        "union Color = Red | Green | Blue
         union Chain = End | Link of (i64 * Chain)
         def make :: bool -> i64 -> Maybe<i64>
         fn make flag value = if flag then Some value else None
         def pick :: i64 -> Result<i64, string>
         fn pick n = match n with | 0 -> Error \"zero\" | _ -> Ok (n * 2)
         def pass :: bool -> Maybe<i64> -> Maybe<i64>
         fn pass flag found = if flag then found else None
         def pair :: ref mut i64 -> ref i64 -> Maybe<i64> =
             \\a b -> if (deref a) > (deref b) then Some (deref a) else None
         def window :: ref mut [i64..] -> ref [i64] -> i64 -> Maybe<i64> =
             \\out input i -> if i < 0 then None else Some input[i]
         def helper :: i64 -> Maybe<i64>
         fn helper x = Some (x * 3)
         def wrap :: bool -> i64 -> Maybe<i64>
         fn wrap flag x = if flag then helper x else None
         def hold :: bool -> i64 -> Maybe<i64>
         fn hold flag x = if flag then { let r = helper x; r } else None
         record Holder { value: Maybe<i64> }
         def holder :: i64 -> Holder
         fn holder x = Holder { value: Some x }
         def read_param :: bool -> Holder -> Maybe<i64>
         fn read_param flag h = if flag then h.value else None
         def read_call :: bool -> i64 -> Maybe<i64>
         fn read_call flag x = if flag then (holder x).value else None
         def read_local :: bool -> i64 -> Maybe<i64>
         fn read_local flag x = if flag then { let h = holder x; h.value } else None
         def single :: i64 -> Maybe<i64>
         fn single x = Some (x + 1)
         def scalar :: bool -> i64
         fn scalar flag = if flag then 1 else 2
         def color :: i64 -> Color
         fn color n = if n == 0 then Red elif n == 1 then Green else Blue
         def chain :: i64 -> Chain
         fn chain n = if n == 0 then End else Link (n, End)
         def big :: bool -> Maybe<[i64; 200]>
         fn big flag = if flag then Some (FixedArray.init (\\i -> i)) else None",
    )
    .unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        // Two exits that build a value, or read it from a parameter (or a field of one), share one slot
        // and one `ret`. `pair` and `window` have the parameters that make `facts::apply` put scope
        // declarations in front of the body, which moves every `ret` down.
        for name in ["make", "pick", "pass", "pair", "window", "read_param"] {
            let function = body(&ir, &format!("tz.fn.Main.{name}"));
            assert_eq!(
                function.matches("%tz.return.slot = alloca").count(),
                1,
                "{name} wasm={wasm}: {function}"
            );
            assert_eq!(function.matches("tz.return:\n").count(), 1, "{name}");
            assert_eq!(returns(function), 1, "{name} wasm={wasm}: {function}");
            // The slot is an entry-block allocation, like the other static frames.
            let first_non_alloca = function
                .lines()
                .find(|line| line.starts_with("  ") && !line.contains(" = alloca "))
                .and_then(|line| function.find(line))
                .unwrap();
            assert!(
                function.find("%tz.return.slot = alloca").unwrap() < first_non_alloca,
                "{name}"
            );
        }
        for name in ["pair", "window"] {
            let function = body(&ir, &format!("tz.fn.Main.{name}"));
            assert!(
                function.contains("noalias.scope.decl"),
                "{name}: {function}"
            );
        }
        // An exit that may hold the result of a call (a call, a local bound to one, or a field of either),
        // one exit, a scalar or bare-tag result, a recursive union, and a result bigger than the slot limit
        // keep their plain `ret`s.
        for (name, exits) in [
            ("wrap", 2),
            ("hold", 2),
            ("read_call", 2),
            ("read_local", 2),
            ("single", 1),
            ("helper", 1),
            ("scalar", 2),
            ("color", 3),
            ("chain", 2),
            ("big", 2),
        ] {
            let function = body(&ir, &format!("tz.fn.Main.{name}"));
            assert!(!function.contains("tz.return"), "{name} wasm={wasm}");
            assert_eq!(returns(function), exits, "{name} wasm={wasm}: {function}");
        }
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
    }
}

#[test]
fn tail_forwarding_to_a_cycle_keeps_every_ret() {
    // LLVM makes a sibling call or a loop out of `ret (call f)` only; a slot would hide the call. The
    // recursion can run through a local that holds the call (`even_l`, `self_local`) or through a closure
    // that is passed as an argument to functions that are in no cycle by themselves (`guard`, `Maybe.bind`).
    let module = analyze(
        "def rec even_m :: i64 -> Maybe<i64> = \\n -> if n == 0 then Some 1 else odd_m (n - 1)
         and odd_m :: i64 -> Maybe<i64> = \\n -> if n == 0 then None else even_m (n - 1)
         def rec even_l :: i64 -> Maybe<i64> = \\n -> if n == 0 then Some 1 else { let r = odd_l (n - 1); r }
         and odd_l :: i64 -> Maybe<i64> = \\n -> if n == 0 then None else { let r = even_l (n - 1); r }
         def rec self_local :: i64 -> Maybe<i64>
         fn rec self_local n = if n == 0 then Some 7 else { let r = self_local (n - 1); r }
         def guard :: i64 -> (i64 -> Maybe<i64>) -> Maybe<i64>
         fn guard n k = if n < 0 then None else Maybe.bind k (Some (n - 1))
         def rec descend :: i64 -> Maybe<i64>
         fn rec descend n = if n == 0 then Some 7 else guard n (\\m -> descend m)
         def rec count_down :: i64 -> Maybe<i64>
         fn rec count_down n = if n == 0 then Some 7 else Maybe.bind (\\m -> count_down m) (Some (n - 1))
         def apply_to :: (i64 -> Maybe<i64>) -> i64 -> Maybe<i64>
         fn apply_to f x = if x < 0 then None else f x
         def wrap :: bool -> i64 -> Maybe<i64>
         fn wrap flag x = if flag then even_m x else None",
    )
    .unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        // A function in a cycle, a call of one, a call of an unknown function, a local that holds a call,
        // and a callee that receives the closure of its recursion.
        for name in [
            "even_m",
            "odd_m",
            "even_l",
            "odd_l",
            "self_local",
            "guard",
            "descend",
            "count_down",
            "apply_to",
            "wrap",
        ] {
            let function = body(&ir, &format!("tz.fn.Main.{name}"));
            assert!(!function.contains("tz.return"), "{name} wasm={wasm}");
            assert_eq!(returns(function), 2, "{name} wasm={wasm}: {function}");
        }
        // The workers that the closures are specialized into keep their calls as well.
        assert!(ir.contains("@tz.specialized."), "wasm={wasm}");
        assert_eq!(calls_stored_in_a_slot(&ir), Vec::<String>::new());
        let function = body(&ir, "tz.fn.Main.even_m");
        let lines: Vec<_> = function.lines().collect();
        let call = lines
            .iter()
            .position(|line| line.contains("call ") && line.contains("@tz.fn.Main.odd_m("))
            .unwrap();
        let value = lines[call].split(" = ").next().unwrap().trim();
        assert!(lines[call + 1].starts_with("  ret "), "{function}");
        assert!(lines[call + 1].ends_with(value), "{function}");
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
    }
}

/// The functions of `ir` that store the result of a call into their return slot, which hides the call
/// from LLVM's tail-call formation.
fn calls_stored_in_a_slot(ir: &str) -> Vec<String> {
    let mut found = Vec::new();
    for block in ir
        .split("\n\n")
        .filter(|block| block.starts_with("define "))
    {
        let lines: Vec<_> = block.lines().collect();
        for line in &lines {
            let Some((operand, _)) = line
                .strip_prefix("  store ")
                .and_then(|rest| rest.split_once(", ptr %tz.return.slot"))
            else {
                continue;
            };
            let definition = format!("  {} = ", operand.split_whitespace().last().unwrap());
            if lines.iter().any(|candidate| {
                candidate
                    .strip_prefix(&definition)
                    .is_some_and(|value| value.starts_with("call "))
            }) {
                found.push(format!("{}: {line}", lines[0]));
            }
        }
    }
    found
}

#[test]
fn no_call_result_leaves_through_a_slot_in_real_programs() {
    // The Maybe and Result builders, the computation fixtures and the slot fixture exercise most
    // of the exit shapes; a slot is used somewhere in each of the first three.
    let computations = analyze_modules(&[
        (
            "Main.tz",
            include_str!("../benchmarks/computations/Main.tz"),
        ),
        (
            "Checked.tc",
            include_str!("../benchmarks/computations/Checked.tc"),
        ),
        (
            "Delayed.tc",
            include_str!("../benchmarks/computations/Delayed.tc"),
        ),
        (
            "Fold.tc",
            include_str!("../benchmarks/computations/Fold.tc"),
        ),
        (
            "Identity.tc",
            include_str!("../benchmarks/computations/Identity.tc"),
        ),
    ])
    .unwrap();
    let maybe_result = analyze(include_str!("fixtures/maybe_result/Main.tz")).unwrap();
    let return_slot = analyze(include_str!("fixtures/return_slot/Main.tz")).unwrap();
    for (name, module, uses_slot) in [
        ("benchmarks/computations", computations, false),
        ("fixtures/maybe_result", maybe_result, true),
        ("fixtures/return_slot", return_slot, true),
    ] {
        for wasm in [false, true] {
            let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
            assert_eq!(
                calls_stored_in_a_slot(&ir),
                Vec::<String>::new(),
                "{name} wasm={wasm}"
            );
            assert_eq!(
                ir.contains("%tz.return.slot = alloca"),
                uses_slot,
                "{name} wasm={wasm}"
            );
        }
    }
}

/// Custom builder + `chains` independent functions, each with its own two-`let!` chain
/// (about 8 specialized workers each) so the 1,024-worker specialization budget is exercised
/// independently of PM29's direct `match` lowering for standard `Maybe` / `Result`.
fn chain_modules(chains: usize) -> Vec<(&'static str, String)> {
    let builder = String::from(
        "def Return :: own 'a -> Maybe<'a> = \\value -> Maybe.Some value
         def Bind :: own Maybe<'a> -> own ('a -> Maybe<'b>) -> Maybe<'b> = \\value next ->
             match value with | Maybe.Some x -> next x | Maybe.None -> Maybe.None
         def BindReturn :: own Maybe<'a> -> own ('a -> 'b) -> Maybe<'b> = \\value next ->
             match value with | Maybe.Some x -> Maybe.Some (next x) | Maybe.None -> Maybe.None
         def Delay :: own (unit -> Maybe<'a>) -> (unit -> Maybe<'a>) = \\body -> body
         def Run :: own (unit -> Maybe<'a>) -> Maybe<'a> = \\body -> body ()\n",
    );
    let mut source = String::from(
        "def pick :: i64 -> i64 -> Maybe<i64>
         fn pick state salt = if (state & 7) == 0 then None else Some (state ^ salt)\n",
    );
    for index in 0..chains {
        writeln!(
            source,
            "def step{index} :: i64 -> i64
             fn step{index} state = Maybe.or (-1) (Opt {{ let! a = pick (state + {index}) 1; let! b = pick a 2; return a + b }})"
        )
        .unwrap();
    }
    vec![("Opt.tc", builder), ("Main.tz", source)]
}

/// The ids of the worker definitions, in the order the IR defines them.
fn worker_ids(ir: &str) -> Vec<usize> {
    ir.lines()
        .filter(|line| line.starts_with("define "))
        .filter_map(|line| line.split_once("@tz.specialized."))
        .map(|(_, rest)| rest.split('(').next().unwrap().parse().unwrap())
        .collect()
}

#[test]
fn exhausted_worker_budget_completes_chains_instead_of_cutting_all_of_them() {
    // 600 chains fit within the raised 16,384-worker program ceiling, so every chain completes;
    // the exhausted-ceiling depth-first fallback is covered by unit tests with smaller limits.
    let files = chain_modules(600);
    let refs: Vec<(&str, &str)> = files.iter().map(|(n, s)| (*n, s.as_str())).collect();
    let module = analyze_modules(&refs).unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        for index in [0, 50, 599] {
            let root = format!("tz.fn.Main.step{index}");
            assert!(
                body(&ir, &root).contains("@tz.specialized."),
                "{index} wasm={wasm}"
            );
            reachable_workers(&ir, &[&root]);
        }
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
    }
}

#[test]
fn workers_within_the_budget_are_emitted_in_request_order() {
    let files = chain_modules(45);
    let refs: Vec<(&str, &str)> = files.iter().map(|(n, s)| (*n, s.as_str())).collect();
    let module = analyze_modules(&refs).unwrap();
    let ir = llvm::emit_target(&module, llvm::Entry::Library, false).unwrap();
    let ids = worker_ids(&ir);
    assert!(ids.len() > 200 && ids.len() < 1024, "{}", ids.len());
    assert!(ids.windows(2).all(|pair| pair[0] + 1 == pair[1]), "{ids:?}");
    reachable_workers(&ir, &["tz.fn.Main.step0", "tz.fn.Main.step44"]);
}

#[test]
fn higher_order_builtins_inline_direct_calls_without_closure_alloc() {
    let portable = analyze(
        "def update_loop :: own [i64] -> i64 -> i64 -> i64 -> i64 -> [i64]
         fn update_loop mut values a b c d = {
             for i in 0 ..< values.length do
                 values = Array.update i (\\x -> x + a + b + c + d) values;
             values
         }
         def update_piped :: own [i64] -> i64 -> i64 -> i64 -> i64 -> [i64]
         fn update_piped values a b c d =
             values |> Array.update 0 (\\x -> x + a + b + c + d)
         def update_via_helper :: (i64 -> i64) -> own [i64] -> [i64]
         fn update_via_helper f values = Array.update 0 f values
         def call_helper :: own [i64] -> i64 -> i64 -> i64 -> i64 -> [i64]
         fn call_helper values a b c d =
             update_via_helper (\\x -> x + a + b + c + d) values
         def mutex_read :: ref Mutex<i64> -> i64 -> i64 -> i64 -> i64 -> i64
         fn mutex_read lock a b c d =
             Mutex.with_lock lock (\\slot -> { deref slot = deref slot + a + b + c + d; deref slot })
         def locked_thread :: i64 -> i64 -> i64 -> i64 -> i64
         fn locked_thread a b c d =
             Routine.with_locked_thread (\\() -> a + b + c + d)",
    )
    .unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&portable, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&portable, llvm::Entry::Library, wasm).unwrap()
        );
        for name in [
            "update_loop",
            "update_piped",
            "call_helper",
            "mutex_read",
            "locked_thread",
        ] {
            let root = format!("tz.fn.Main.{name}");
            let fn_ir = body(&ir, &root);
            assert!(!fn_ir.contains("@tz.alloc("), "{name} wasm={wasm}\n{fn_ir}");
            assert!(
                !fn_ir.contains("@tz.builtin.Array.update"),
                "{name} wasm={wasm}\n{fn_ir}"
            );
            assert!(
                !fn_ir.contains("@tz.builtin.Mutex.with_lock"),
                "{name} wasm={wasm}\n{fn_ir}"
            );
            assert!(
                !fn_ir.contains("@tz.builtin.Routine.with_locked_thread"),
                "{name} wasm={wasm}\n{fn_ir}"
            );
            for line in fn_ir.lines().filter(|line| line.contains("call ")) {
                let target = callee(line);
                assert!(
                    target.contains('@'),
                    "{name} wasm={wasm} indirect call: {line}\n{fn_ir}"
                );
            }
        }
    }

    let native_only = analyze(
        "def rw_ops :: ref RwMutex<i64> -> i64 -> i64 -> i64 -> i64 -> i64
         fn rw_ops lock a b c d = {
             let _ = RwMutex.with_write lock (\\slot -> { deref slot = deref slot + a + b + c + d; () });
             RwMutex.with_read lock (\\slot -> deref slot + a + b + c + d)
         }
         def once_op :: ref OnceValue<i64> -> i64 -> i64 -> i64 -> i64 -> i64
         fn once_op cell a b c d =
             deref (OnceValue.get cell (\\() -> a + b + c + d))
         def anchor_ops :: i64 -> i64 -> i64 -> i64 -> i64 -> i64
         fn anchor_ops token a b c d = {
             let _ = Anchor.update (\\v -> v + a + b + c + d) token;
             match Anchor.read (\\(v: ref i64) -> deref v + a + b + c + d) token with
             | Result.Ok n -> n
             | Result.Error _ -> -1
         }
         def anchor_shared_op :: i64 -> i64 -> i64 -> i64 -> i64 -> i64
         fn anchor_shared_op token a b c d =
             match Anchor.read_shared (\\(v: ref i64) -> deref v + a + b + c + d) token with
             | Result.Ok n -> n
             | Result.Error _ -> -1",
    )
    .unwrap();
    let ir = llvm::emit_target(&native_only, llvm::Entry::Library, false).unwrap();
    assert_eq!(
        ir,
        llvm::emit_target(&native_only, llvm::Entry::Library, false).unwrap()
    );
    for name in ["rw_ops", "once_op", "anchor_ops", "anchor_shared_op"] {
        let fn_ir = body(&ir, &format!("tz.fn.Main.{name}"));
        assert!(!fn_ir.contains("@tz.alloc("), "{name}\n{fn_ir}");
        for line in fn_ir.lines().filter(|line| line.contains("call ")) {
            assert!(
                callee(line).contains('@'),
                "{name} indirect call: {line}\n{fn_ir}"
            );
        }
    }
}

#[test]
fn objc_autorelease_pool_direct_call_drops_captures_before_pop() {
    use tsuzuri::target::{Platform, PlatformScope, Triple};
    let _guard = PlatformScope::enter(Platform::new(Some(Triple::Aarch64AppleDarwin)));
    let module = analyze(
        "def pooled :: own string -> i64 -> i64 -> i64 -> i64 -> i64
         fn pooled text a b c d =
             ObjC.pool (\\() -> text.length + a + b + c + d)",
    )
    .unwrap();
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert_eq!(ir, llvm::emit(&module, llvm::Entry::Library).unwrap());
    let fn_ir = body(&ir, "tz.fn.Main.pooled");
    assert!(!fn_ir.contains("@tz.alloc("), "{fn_ir}");
    let lines: Vec<&str> = fn_ir.lines().collect();
    let push = lines
        .iter()
        .position(|line| line.contains("call ptr @objc_autoreleasePoolPush()"))
        .expect("pool push");
    let drop = lines
        .iter()
        .position(|line| line.contains("call void @tz.free(ptr "))
        .expect("capture drop");
    let pop = lines
        .iter()
        .position(|line| line.contains("call void @objc_autoreleasePoolPop(ptr "))
        .expect("pool pop");
    assert!(push < drop && drop < pop, "{fn_ir}");
    assert!(
        lines[push + 1..drop]
            .iter()
            .any(|line| line.contains("call fastcc i64 @tz.")),
        "{fn_ir}"
    );
    for line in &lines {
        if line.contains("call ") {
            assert!(callee(line).contains('@'), "indirect call: {line}\n{fn_ir}");
        }
    }
}

#[test]
fn pr55_generic_pipeline_specialization_iter_fold_and_user_hofs() {
    let module = analyze(
        "def apply2 :: (i64 -> i64 -> i64) -> i64 -> i64 -> i64
         fn apply2 f a b = f a b

         def apply3 :: (i64 -> i64 -> i64 -> i64) -> i64 -> i64 -> i64 -> i64
         fn apply3 f a b c = f a b c

         def apply2_curried :: (i64 -> i64 -> i64) -> i64 -> i64 -> i64
         fn apply2_curried f a b = (f a) b

         def apply2_piped :: (i64 -> i64 -> i64) -> i64 -> i64 -> i64
         fn apply2_piped f a b = b |> f a

         def fold_iter :: i64 -> [i64] -> i64
         fn fold_iter n big_arr =
             let total = Iter.range 0 n |> Iter.fold (\\acc i -> acc + big_arr[i]) 0
             total + big_arr.length

         def user_hofs :: [i64] -> i64 -> i64
         fn user_hofs big_arr x =
             let r2 = x |> apply2 (\\a b -> a + b + big_arr[0]) 10
             let r3 = x |> apply3 (\\a b c -> a + b + c + big_arr[0]) 10 20
             let rc = x |> apply2_curried (\\a b -> a * 2 + b + big_arr[0]) 5
             let rp = x |> apply2_piped (\\a b -> a * 3 + b + big_arr[0]) 5
             r2 + r3 + rc + rp + big_arr.length",
    )
    .unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap(),
            "deterministic IR (wasm={wasm})"
        );
        for name in ["fold_iter", "user_hofs"] {
            let root = format!("tz.fn.Main.{name}");
            assert!(
                body(&ir, &root).contains("@tz.specialized."),
                "{name} wasm={wasm} must specialize:\n{}",
                body(&ir, &root)
            );
            let mut visited = std::collections::BTreeSet::new();
            let mut pending = vec![root];
            while let Some(cur) = pending.pop() {
                if !visited.insert(cur.clone()) {
                    continue;
                }
                let Some(fn_ir) = ir.split("\n\n").find(|blk| {
                    blk.starts_with("define ")
                        && blk.lines().next().unwrap().contains(&format!("@{cur}("))
                }) else {
                    continue;
                };
                for line in fn_ir.lines().filter(|line| line.contains("call ")) {
                    let target_text = callee(line);
                    let (_, target) = target_text
                        .split_once('@')
                        .unwrap_or_else(|| panic!("wasm={wasm} {cur}: indirect call: {line}"));
                    assert_ne!(target, "tz.alloc", "wasm={wasm} {cur}: {line}");
                    assert_ne!(target, "tz.closure.clone", "wasm={wasm} {cur}: {line}");
                    assert!(
                        !target.starts_with("tz.apply."),
                        "wasm={wasm} {cur}: {line}"
                    );
                    if target.starts_with("tz.") {
                        pending.push(target.to_owned());
                    }
                }
            }
        }
    }
}

#[test]
fn pr55_pipe_evaluation_order_and_execution_native_and_wasm() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    let source = r#"
def combine :: (i64 -> i64 -> i64) -> i64 -> i64 -> i64
fn combine f a b = f a b

def combine3 :: (i64 -> i64 -> i64 -> i64) -> i64 -> i64 -> i64 -> i64
fn combine3 f a b c = f a b c

def combine_curried :: (i64 -> i64 -> i64) -> i64 -> i64 -> i64
fn combine_curried f a b = (f a) b

def combine_piped :: (i64 -> i64 -> i64) -> i64 -> i64 -> i64
fn combine_piped f a b = b |> f a

def make_adder :: i64 -> (i64 -> i64)
fn make_adder a = \b -> a + b

test "pipe evaluates lhs before rhs arguments" =
    let state = Atomic.create 0
    let step = \cell expected next val -> {
        let prev = Atomic.load cell;
        assert (prev == expected);
        Atomic.store cell next;
        val
    }
    let res =
        step (ref state) 0 1 100
        |> combine (\x y -> x * 10 + y) (step (ref state) 1 2 5)
    assert (res == 150)
    assert (Atomic.load (ref state) == 2)

test "pipe evaluates lhs overflow exception before rhs side effect" =
    let ran = Atomic.create 0
    let touch = \cell -> { Atomic.store cell 1; 1 }
    let max_i64 = 9223372036854775807
    let outcome =
        try
            (@checked (max_i64 + 1)) |> combine (\a b -> a + b) (touch (ref ran))
        with
        | e is OverflowException -> e
    match outcome with
    | Result.Error _ -> ()
    | Result.Ok _ -> assert false
    assert (Atomic.load (ref ran) == 0)

test "iter fold and user multi-arg hofs via pipe and curried apply" =
    let big = [10, 20, 30, 40, 50]
    let sum = Iter.range 0 big.length |> Iter.fold (\acc i -> acc + big[i]) 0
    assert (sum == 150)
    let r2 = 7 |> combine (\a b -> a * 10 + b + big[2]) 3
    let r3 = 7 |> combine3 (\a b c -> a + b + c + big[1]) 3 5
    let rc = 7 |> combine_curried (\a b -> a * 4 + b + big[0]) 3
    let rp = 7 |> combine_piped (\a b -> a * 5 + b + big[4]) 3
    assert (r2 == 67)
    assert (r3 == 35)
    assert (rc == 29)
    assert (rp == 72)
    assert ((5 |> make_adder 10) == 15)
"#;
    let module = analyze(source).unwrap();
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &module,
                &TestOptions {
                    target,
                    optimization,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|e| panic!("{target:?} -O{optimization}: {}", e.message));
            assert_eq!(report.results.len(), 3, "{target:?} -O{optimization}");
            for result in &report.results {
                assert!(
                    result.failure.is_none(),
                    "{target:?} -O{optimization} {}: {:?}\n{}",
                    result.case.name,
                    result.failure,
                    result.output
                );
            }
        }
    }
}

#[test]
fn pr55_soundness_regressions_borrowed_records_early_return_match_move_and_deref() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    // 1. Bug 1 (later_mutates forwarding of borrowed record callback), Bug 2 (record_wrapper_field_param
    //    with early return), Bug 3 (Match last-use moves_binding with borrowed capture), Bug 4
    //    (deref r of ref Record parameter with Drop capture).
    let source = r#"
record DropTok { weight: i64, log: Arc<Atomic<i64>> }
instance Drop<DropTok> {
    fn drop tok =
        let _ = Atomic.fetch_add (Arc.get (ref tok.log)) tok.weight
        ()
}

record Mapper { arr: [i64], f: i64 -> i64 }

def helper_mapper :: own Mapper -> i64 -> i64
fn helper_mapper m k = (m.f k) + m.arr[0]

def side_effect :: ref mut i64 -> i64
fn side_effect r = { deref r = deref r + 1; deref r }

def outer_mapper :: own Mapper -> ref mut i64 -> i64
fn outer_mapper m r = helper_mapper m (side_effect r)

record CondMapper { x: i64, f: i64 -> i64 }

def make_cond_mapper :: own (i64 -> i64) -> bool -> CondMapper
fn make_cond_mapper f cond =
    CondMapper {
        x: if cond then return CondMapper { x: 0, f: \n -> n } else 1,
        f: f
    }

def run_cond_mapper :: own CondMapper -> i64 -> i64
fn run_cond_mapper m v = (m.f v) + m.x

record ArrBox { arr: [i64], tag: i64 }

def consume_arr :: own [i64] -> i64
fn consume_arr xs = xs.length

def apply2_box :: (i64 -> i64) -> i64 -> i64
fn apply2_box f k = f k

def use_mapper_val :: own Mapper -> i64
fn use_mapper_val m = (m.f 1) + m.arr[0]

def forward_deref :: ref Mapper -> i64
fn forward_deref r = use_mapper_val (deref r)

test "bug1: record-carried borrowed callback passed with mutating later arg does not SIGABRT" =
    let mut cell = 10
    let cap_arr = [100, 200, 300]
    let m = Mapper { arr: [7, 8], f: \n -> n + cap_arr[0] + cap_arr[1] }
    let res = outer_mapper m (ref mut cell)
    assert (cell == 11)
    assert (res == 11 + 100 + 200 + 7)

test "bug2: record wrapper with early return does not drop caller stack closure" =
    let cap = [40, 50, 60]
    let r_true = run_cond_mapper (make_cond_mapper (\n -> n + cap[0] + cap[1]) true) 5
    let r_false = run_cond_mapper (make_cond_mapper (\n -> n + cap[0] + cap[1]) false) 5
    assert (r_true == 5)
    assert (r_false == 5 + 40 + 50 + 1)

test "bug3: capture_values_borrowing respects Match last-use moves_binding" =
    let b = ArrBox { arr: [100, 101, 102, 103], tag: 7 }
    let res = apply2_box (\x -> x + b.arr[0] + b.arr[1] + b.arr[2] + b.arr[3]) (
        match b with
        | ArrBox { arr: xs, tag: _ } ->
            let _n = consume_arr xs
            let clobber = Array.init 4 (\i -> 999999 + i)
            clobber[0] - 999999 - 3
    )
    assert (res == 403)

test "bug4: forwarding deref of ref Record does not leak cloned closure captures" =
    let log = Arc.new (Atomic.create 0)
    let res = {
        let tok = Arc.new (DropTok { weight: 42, log: Arc.share (ref log) });
        let cap = [10, 20];
        let m = Mapper { arr: [5], f: \n -> n + cap[0] + (Arc.get (ref tok)).weight };
        forward_deref (ref m)
    }
    assert (res == 1 + 10 + 42 + 5)
    // Both original `m` and the `deref r` clone must drop their Arc handles so DropTok runs once (+42, not 0).
    assert (Atomic.load (Arc.get (ref log)) == 42)
"#;
    let module = analyze(source).unwrap();
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &module,
                &TestOptions {
                    target,
                    optimization,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|e| panic!("{target:?} -O{optimization}: {}", e.message));
            assert_eq!(report.results.len(), 4, "{target:?} -O{optimization}");
            for result in &report.results {
                assert!(
                    result.failure.is_none(),
                    "{target:?} -O{optimization} {}: {:?}\n{}",
                    result.case.name,
                    result.failure,
                    result.output
                );
            }
        }
    }

    // 2. Bug 1b: Exhausting the per-body specialization budget (256) while forwarding a record with
    //    `borrowed_field_paths` into an unspecialized callee must clone the borrowed closure field
    //    rather than moving a stack closure into an owning callee (no SIGABRT / UAF).
    let mut budget_source = String::from(
        "record Mapper { arr: [i64], f: i64 -> i64 }
         def leaf :: own Mapper -> i64 -> i64
         fn leaf m k = (m.f k) + m.arr[0]
         def outer :: own Mapper -> i64 -> i64
         fn outer m k = leaf m (k + 1)
         def run_one :: (i64 -> i64) -> i64 -> i64
         fn run_one f x = f x
         test \"bug1b: budget-exhausted forwarding of borrowed record closure stays memory-safe\" =
             let mut acc = 0\n",
    );
    for i in 0..256 {
        writeln!(
            budget_source,
            "             acc = acc + run_one (\\v -> v + {i}) 1"
        )
        .unwrap();
    }
    budget_source.push_str(
        "             let cap = [30, 40, 50]
             let m = Mapper { arr: [7], f: \\n -> n + cap[0] + cap[1] }
             let r = outer m 5
             assert (r == 6 + 30 + 40 + 7)
             assert (acc > 0)\n",
    );
    let budget_module = analyze(&budget_source).unwrap();
    for target in [Target::Native, Target::Wasm32] {
        let report = run_tests(
            &budget_module,
            &TestOptions {
                target,
                optimization: 0,
                ..Default::default()
            },
        )
        .unwrap_or_else(|e| panic!("budget {target:?}: {}", e.message));
        assert_eq!(report.results.len(), 1);
        assert!(
            report.results[0].failure.is_none(),
            "budget {target:?}: {:?}\n{}",
            report.results[0].failure,
            report.results[0].output
        );
    }
}

#[test]
fn higher_order_builtins_execute_with_zero_closure_allocs_and_exact_semantics() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    let portable = "\
record Tracked { value: i64, log: Arc<Atomic<i64>> }
instance Drop<Tracked> {
    fn drop item = {
        let _ = Atomic.fetch_add (Arc.get (ref item.log)) item.value;
        ()
    }
}

def bump_and_return :: ref mut i64 -> own [i64] -> [i64]
fn bump_and_return slot values = {
    deref slot = deref slot + 100;
    values
}

test \"Array.update loop with >16B captures allocates zero\" =
    let mut xs = new [i64](8, \\i -> i)
    let a = 1i64
    let b = 2i64
    let c = 3i64
    let d = 4i64
    let e = 5i64
    let f = 6i64
    let start = Alloc.snapshot ()
    for i in 0 ..< xs.length do
        xs = Array.update i (\\x -> x + a + b + c + d + e + f) xs
    let used = Alloc.since start
    Test.is_true (used.allocs == 0 && used.frees == 0 && xs[0] == 21 && xs[7] == 28)

test \"Array.update preserves left-to-right evaluation order and pipe\" =
    let mut k = 10i64
    let xs = Array.update 0 (\\x -> x + k + 1 + 2 + 3) (bump_and_return (ref mut k) [5i64])
    let ys = xs |> Array.update 0 (\\x -> x + k + 1 + 2 + 3)
    Test.is_true (k == 110 && ys[0] == 137)

test \"Array.update non-Copy string elements and shared Copy arrays\" =
    let s1 = \"pre_\" + \"a\"
    let s2 = \"_suf\"
    let a = 1i64
    let b = 2i64
    let c = 3i64
    let d = 4i64
    let shared = [10i64, 20i64]
    let updated_shared = Array.update 1 (\\v -> v + a + b + c + d) shared
    let mut unique = [\"p\", \"q\"]
    unique = Array.update 0 (\\v -> s1 + v + s2) unique
    Test.is_true (shared[1] == 20 && updated_shared[1] == 30 && unique[0] == \"pre_ap_suf\" && unique[1] == \"q\")

test \"Array.update user Drop element drop order and leak freedom\" =
    let log = Arc.new (Atomic.create 0i64)
    let log_ref = ref log
    let start = Alloc.snapshot ()
    {
        let mut items = [Tracked { value: 7, log: Arc.share log_ref }, Tracked { value: 11, log: Arc.share log_ref }];
        let a = 1i64;
        let b = 2i64;
        let c = 3i64;
        let d = 4i64;
        items = Array.update 0 (\\old -> Tracked { value: old.value + a + b + c + d, log: Arc.share log_ref }) items;
        Test.is_true (Atomic.load (Arc.get log_ref) == 7);
        let _ = items.length;
        ()
    }
    let used = Alloc.since start
    Test.is_true (Atomic.load (Arc.get log_ref) == 7 + 17 + 11 && used.allocs == used.frees)

test \"Mutex.with_lock and Routine.with_locked_thread allocate zero for >16B captures\" =
    let lock = Mutex.create 10i64
    let a = 1i64
    let b = 2i64
    let c = 3i64
    let d = 4i64
    let e = 5i64
    let start = Alloc.snapshot ()
    let r1 = Mutex.with_lock (ref lock) (\\slot -> {
        deref slot = deref slot + a + b + c + d + e;
        deref slot
    })
    let r2 = Routine.with_locked_thread (\\() -> a + b + c + d + e + r1)
    let used = Alloc.since start
    Test.is_true (used.allocs == 0 && used.frees == 0 && r1 == 25 && r2 == 40)
";
    let module = analyze(portable).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &module,
                &TestOptions {
                    target,
                    optimization,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|e| panic!("{target:?} -O{optimization}: {}: {}", e.code, e.message));
            assert_eq!(report.results.len(), 5);
            for result in &report.results {
                assert!(
                    result.failure.is_none(),
                    "{target:?} -O{optimization} {}: {:?}\n{}",
                    result.case.name,
                    result.failure,
                    result.output
                );
            }
        }
    }

    let native_sync = "\
test \"RwMutex, OnceValue, and Anchor allocate zero for >16B captures\" =
    let rw = RwMutex.create 10i64
    let cell: OnceValue<i64> = OnceValue.create ()
    let anchor = Anchor.create 20i64
    let token = Anchor.token (ref anchor)
    let shared = Anchor.create_shared 30i64
    let shared_token = Anchor.shared_token (ref shared)
    let a = 1i64
    let b = 2i64
    let c = 3i64
    let d = 4i64
    let e = 5i64
    let start = Alloc.snapshot ()
    let w = RwMutex.with_write (ref rw) (\\slot -> { deref slot = deref slot + a + b + c + d + e; deref slot })
    let r = RwMutex.with_read (ref rw) (\\slot -> deref slot + a + b + c + d + e)
    let o1 = deref (OnceValue.get (ref cell) (\\() -> a + b + c + d + e + 100))
    let o2 = deref (OnceValue.get (ref cell) (\\() -> a + b + c + d + e + 999))
    let u = Anchor.update (\\v -> v + a + b + c + d + e) token
    let ar = Anchor.read (\\(v: ref i64) -> deref v + a + b + c + d + e) token
    let sr = Anchor.read_shared (\\(v: ref i64) -> deref v + a + b + c + d + e) shared_token
    let stale = Anchor.read (\\(v: ref i64) -> deref v + a + b + c + d + e) 999999i64
    let used = Alloc.since start
    let ok_u = match u with | Result.Ok _ -> true | Result.Error _ -> false
    let ok_ar = match ar with | Result.Ok n -> n == 50 | Result.Error _ -> false
    let ok_sr = match sr with | Result.Ok n -> n == 45 | Result.Error _ -> false
    let ok_stale = match stale with | Result.Ok _ -> false | Result.Error _ -> true
    Test.is_true (used.allocs == 0 && used.frees == 0 && w == 25 && r == 40 && o1 == 115 && o2 == 115 && ok_u && ok_ar && ok_sr && ok_stale)
";
    let native_module =
        analyze(native_sync).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for optimization in [0, 3] {
        let report = run_tests(
            &native_module,
            &TestOptions {
                target: Target::Native,
                optimization,
                ..Default::default()
            },
        )
        .unwrap_or_else(|e| panic!("native -O{optimization}: {}: {}", e.code, e.message));
        assert_eq!(report.results.len(), 1);
        assert!(
            report.results[0].failure.is_none(),
            "native -O{optimization}: {:?}\n{}",
            report.results[0].failure,
            report.results[0].output
        );
    }

    let domain_source = "\
test \"Domain.run with >16B captures succeeds and traps safely\" =
    let a = 10i64
    let b = 20i64
    let c = 30i64
    let d = 40i64
    let text1 = \"hello_\" + \"domain\"
    let text2 = \"trap_\" + \"capture\"
    let text3 = \"oob_\" + \"capture\"
    let ok = Domain.run (\\() -> a + b + c + d + text1.length)
    let trapped = Domain.run (\\() -> {
        let n = a + b + c + d + text2.length;
        assert (n < 0);
        n
    })
    let oob = Domain.run (\\() -> {
        let xs = [1i64, 2i64];
        let ys = Array.update 5 (\\x -> { assert false; x + a + b + c + d + text3.length }) xs;
        ys[0]
    })
    let ok_res = match ok with | Result.Ok v -> v == 112 | Result.Error _ -> false
    let trap_res = match trapped with | Result.Ok _ -> false | Result.Error f -> f.kind == 0
    let oob_res = match oob with | Result.Ok _ -> false | Result.Error f -> f.kind == 3
    Test.is_true (ok_res && trap_res && oob_res)
";
    let domain_module =
        analyze(domain_source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for optimization in [0, 3] {
        let report = run_tests(
            &domain_module,
            &TestOptions {
                target: Target::Native,
                optimization,
                ..Default::default()
            },
        )
        .unwrap_or_else(|e| panic!("domain -O{optimization}: {}: {}", e.code, e.message));
        assert_eq!(report.results.len(), 1);
        assert!(
            report.results[0].failure.is_none(),
            "domain -O{optimization}: {:?}\n{}",
            report.results[0].failure,
            report.results[0].output
        );
    }
}

#[test]
fn pr69_callback_specialized_recursive_worker_and_original_both_loop() {
    let source = r#"
def rec my_fold_rec :: own (i64 -> i64 -> i64) -> own i64 -> own i64 -> ref [i64] -> i64
fn rec my_fold_rec f acc i xs =
    if i >= xs.length then acc
    else my_fold_rec f (f acc xs[i]) (i + 1) xs

export def run_known :: ref [i64] -> i64
fn run_known xs = my_fold_rec (\acc v -> acc + v) 0 0 xs

def run_unknown :: own (i64 -> i64 -> i64) -> ref [i64] -> i64
fn run_unknown f xs = my_fold_rec f 0 0 xs
"#;
    let module = analyze(source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        let known = body(&ir, "tz.fn.Main.run_known");
        let start = known
            .find("@tz.specialized.")
            .unwrap_or_else(|| panic!("expected specialized worker\n{known}"));
        let worker_sym = known[start..]
            .split('(')
            .next()
            .unwrap()
            .trim_start_matches('@');
        let worker = body(&ir, worker_sym);
        assert!(worker.contains("br label %loop"), "wasm={wasm}\n{worker}");
        assert!(
            !worker
                .lines()
                .any(|line| line.contains("call ") && line.contains("@tz.specialized.")),
            "wasm={wasm}\n{worker}"
        );
        let orig = body(&ir, "tz.fn.Main.my_fold_rec");
        assert!(orig.contains("br label %loop"), "wasm={wasm}\n{orig}");
        assert!(
            !orig
                .lines()
                .any(|line| line.contains("call ") && line.contains("@tz.fn.Main.my_fold_rec(")),
            "wasm={wasm}\n{orig}"
        );
    }
}

#[test]
fn gb01_jump_after_specialized_record_argument_balances_drops_and_allocations() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    let source = r#"
record Report { size: i64, format: i64 -> i64 }
record Titled { title: string, format: i64 -> i64 }
record Wide { rows: [i64], a: i64, b: i64, c: i64, d: i64, e: i64, f: i64, g: i64 }
record Sheet { wide: Wide, format: i64 -> i64 }
record Nested { report: Report, note: string }
record Two { left: i64 -> i64, right: i64 -> i64, note: string }
record Handle { id: i64, log: Arc<Atomic<i64>> }
instance Drop<Handle> {
    fn drop h =
        let _ = Atomic.fetch_add (Arc.get (ref h.log)) h.id
        ()
}
record Opened { handle: Handle, format: i64 -> i64 }

def report :: own [i64] -> own (i64 -> i64) -> Report = \numbers format -> Report { size: numbers.length, format: format }
def titled :: ref string -> own (i64 -> i64) -> Titled = \name format -> Titled { title: name + " (a long title for the heap)", format: format }
def sheet :: own Wide -> own (i64 -> i64) -> Sheet = \wide format -> Sheet { wide: wide, format: format }
def nested :: own Report -> own string -> Nested = \r note -> Nested { report: r, note: note + "!" }
def shared :: own Rc<[i64]> -> own (i64 -> i64) -> Report = \cells format -> Report { size: (Rc.get (ref cells)).length, format: format }
def taken :: own Handle -> own (i64 -> i64) -> Report = \handle format -> Report { size: handle.id, format: format }
def opened :: i64 -> own Arc<Atomic<i64>> -> own (i64 -> i64) -> Opened = \id log format -> Opened { handle: Handle { id: id, log: log }, format: format }

def show :: own Report -> i64 -> i64 = \r extra -> r.format (r.size + extra)
def show_at :: i64 -> own Report -> i64 = \extra r -> r.format (r.size + extra)
def show_titled :: own Titled -> i64 -> i64 = \r extra -> r.format (r.title.length + extra)
def show_titled_at :: i64 -> own Titled -> i64 = \extra r -> r.format (r.title.length + extra)
def show_left :: own Two -> i64 -> i64 = \r extra -> r.left (r.note.length + extra)
def show_sheet :: own Sheet -> i64 -> i64 = \r extra -> r.format (r.wide.rows.length + extra)
def show_nested :: own Nested -> i64 -> i64 = \r extra -> r.report.format (r.report.size + r.note.length + extra)
def show_opened :: own Opened -> i64 -> i64 = \r extra -> r.format (r.handle.id + extra)
def fill :: i64 -> i64 -> [i64] = \count n -> Array.create count n
def text :: i64 -> string = \n -> "a text that is long enough for the heap " + str n

def by_raise :: i64 -> i64 = \n ->
    let table = fill 2 10
    match (try show (report (fill 5 0) (\x -> x + table[1])) (@checked (n % 2 * 4611686018427387904 * 2)) with | e -> e) with
    | Ok v -> v
    | Error _ -> -1
def by_continue :: i64 -> i64 = \n ->
    let mut sum = 0
    for i in 0 ..< 2 do
        let table = fill 2 10
        sum = sum + show (report (fill 5 0) (\x -> x + table[1])) ({ if n % 2 == 1 then continue; i })
    sum
def by_break :: i64 -> i64 = \n ->
    let mut sum = 0
    for i in 0 ..< 2 do
        let table = fill 2 10
        sum = sum + show (report (fill 5 0) (\x -> x + table[1])) ({ if n % 2 == 1 then break; i })
    sum
def by_let_else :: i64 -> i64 = \n ->
    let table = fill 2 10
    let m = if n % 2 == 1 then None else Some n
    show (report (fill 5 0) (\x -> x + table[1])) ({ let (Some k) = m else { return -1 }; k })
def by_pipe :: i64 -> i64 = \n ->
    let table = fill 2 10
    report (fill 5 0) (\x -> x + table[1]) |> show_at ({ if n % 2 == 1 then return -1; n })
def two_wrappers :: i64 -> i64 = \n ->
    let table = fill 2 10
    show_nested (nested (report (fill 5 0) (\x -> x + table[1])) (text n)) ({ if n % 2 == 1 then return -1; n })
def in_literal :: i64 -> i64 = \n ->
    let table = fill 2 10
    show_nested (Nested { report: report (fill 5 0) (\x -> x + table[1]), note: ({ if n % 2 == 1 then return -1; text n }) }) n
def owned_capture :: i64 -> i64 = \n ->
    let s = text n
    show (report (fill 5 0) (\x -> x + s.length)) ({ if n % 2 == 1 then return -1; n })
def makes_part :: i64 -> i64 = \n ->
    let table = fill 2 10
    let name = text n
    show_titled (titled (ref name) (\x -> x + table[1])) ({ if n % 2 == 1 then return -1; n })
def gets_wide :: i64 -> i64 = \n ->
    let table = fill 2 10
    let wide = Wide { rows: fill 5 0, a: 1, b: 2, c: 3, d: 4, e: 5, f: 6, g: 7 }
    show_sheet (sheet wide (\x -> x + table[1])) ({ if n % 2 == 1 then return -1; n })
def share :: ref Rc<[i64]> -> i64 -> i64 = \cells n ->
    let table = fill 2 10
    show (shared (Rc.share cells) (\x -> x + table[1])) ({ if n % 2 == 1 then return -1; n })
def with_rc :: i64 -> i64 = \n ->
    let cells = Rc.new (fill 5 7)
    let v = share (ref cells) n
    let other = fill 5 9
    v * 100 + (Rc.get (ref cells))[0] * 10 + other[0]
def closes_taken :: i64 -> i64 = \n ->
    let log = Arc.new (Atomic.create 0)
    let v = {
        let table = fill 2 10;
        show (taken (Handle { id: 7, log: Arc.share (ref log) }) (\x -> x + table[1])) ({ if n % 2 == 1 then return 0 - Atomic.load (Arc.get (ref log)) * 100 - 1; n })
    }
    v * 1000 + Atomic.load (Arc.get (ref log))
def closes_opened :: i64 -> i64 = \n ->
    let log = Arc.new (Atomic.create 0)
    let v = {
        let table = fill 2 10;
        show_opened (opened 8 (Arc.share (ref log)) (\x -> x + table[1])) ({ if n % 2 == 1 then return -1; n })
    }
    let count = Atomic.load (Arc.get (ref log))
    v * 1000 + count
def pass_on :: own Report -> i64 -> i64 = \r n -> show r ({ if n % 2 == 1 then return -1; n })
def passes_on :: i64 -> i64 = \n ->
    let table = fill 2 10
    pass_on (Report { size: 5, format: \x -> x + table[1] }) n
def pass_raise :: own Report -> i64 -> i64 = \r n ->
    match (try show r (@checked (n % 2 * 4611686018427387904 * 2)) with | e -> e) with
    | Ok v -> v
    | Error _ -> -1
def passes_raise :: i64 -> i64 = \n ->
    let table = fill 2 10
    pass_raise (Report { size: 5, format: \x -> x + table[1] }) n
def pass_renamed :: own Titled -> i64 -> i64 = \r n ->
    let q = r
    q |> show_titled_at ({ if n % 2 == 1 then return -1; n })
def passes_renamed :: i64 -> i64 = \n ->
    let table = fill 2 10
    pass_renamed (Titled { title: text n, format: \x -> x + table[1] }) n
def pass_two :: own Two -> i64 -> i64 = \r n -> show_left r ({ if n % 2 == 1 then return -1; n })
def passes_two :: i64 -> i64 = \n ->
    let table = fill 2 10
    pass_two (Two { left: \x -> x + table[1], right: \x -> x - table[1], note: text n }) n

def balanced :: own (i64 -> i64) -> i64 -> i64 -> bool = \f n expected ->
    let start = Alloc.snapshot ()
    let value = f n
    let spent = Alloc.since start
    value == expected && spent.allocs == spent.frees

test "by_raise 3" = assert (balanced (\n -> by_raise n) 3 (-1))
test "by_raise 4" = assert (balanced (\n -> by_raise n) 4 15)
test "by_continue 3" = assert (balanced (\n -> by_continue n) 3 0)
test "by_continue 4" = assert (balanced (\n -> by_continue n) 4 31)
test "by_break 3" = assert (balanced (\n -> by_break n) 3 0)
test "by_break 4" = assert (balanced (\n -> by_break n) 4 31)
test "by_let_else 3" = assert (balanced (\n -> by_let_else n) 3 (-1))
test "by_let_else 4" = assert (balanced (\n -> by_let_else n) 4 19)
test "by_pipe 3" = assert (balanced (\n -> by_pipe n) 3 (-1))
test "by_pipe 4" = assert (balanced (\n -> by_pipe n) 4 19)
test "two_wrappers 3" = assert (balanced (\n -> two_wrappers n) 3 (-1))
test "two_wrappers 4" = assert (balanced (\n -> two_wrappers n) 4 61)
test "in_literal 3" = assert (balanced (\n -> in_literal n) 3 (-1))
test "in_literal 4" = assert (balanced (\n -> in_literal n) 4 60)
test "owned_capture 3" = assert (balanced (\n -> owned_capture n) 3 (-1))
test "owned_capture 4" = assert (balanced (\n -> owned_capture n) 4 50)
test "makes_part 3" = assert (balanced (\n -> makes_part n) 3 (-1))
test "makes_part 4" = assert (balanced (\n -> makes_part n) 4 83)
test "gets_wide 3" = assert (balanced (\n -> gets_wide n) 3 (-1))
test "gets_wide 4" = assert (balanced (\n -> gets_wide n) 4 19)
test "with_rc 3" = assert (balanced (\n -> with_rc n) 3 (-21))
test "with_rc 4" = assert (balanced (\n -> with_rc n) 4 1979)
test "passes_on 3" = assert (balanced (\n -> passes_on n) 3 (-1))
test "passes_on 4" = assert (balanced (\n -> passes_on n) 4 19)
test "passes_raise 3" = assert (balanced (\n -> passes_raise n) 3 (-1))
test "passes_raise 4" = assert (balanced (\n -> passes_raise n) 4 15)
test "passes_renamed 3" = assert (balanced (\n -> passes_renamed n) 3 (-1))
test "passes_renamed 4" = assert (balanced (\n -> passes_renamed n) 4 55)
test "passes_two 3" = assert (balanced (\n -> passes_two n) 3 (-1))
test "passes_two 4" = assert (balanced (\n -> passes_two n) 4 55)
test "closes_taken 4" = assert (closes_taken 4 == 21007)
test "closes_opened 4" = assert (closes_opened 4 == 22008)
def closes_taken_ret :: ref Arc<Atomic<i64>> -> i64 -> i64 = \log n ->
    let table = fill 2 10
    show (taken (Handle { id: 7, log: Arc.share log }) (\x -> x + table[1])) ({ if n % 2 == 1 then return -1; n })
def closes_opened_ret :: ref Arc<Atomic<i64>> -> i64 -> i64 = \log n ->
    let table = fill 2 10
    show_opened (opened 8 (Arc.share log) (\x -> x + table[1])) ({ if n % 2 == 1 then return -1; n })
test "closes_taken_once_on_return" =
    let log = Arc.new (Atomic.create 0)
    assert (closes_taken_ret (ref log) 3 == -1)
    assert (Atomic.load (Arc.get (ref log)) == 7)
test "closes_opened_once_on_return" =
    let log = Arc.new (Atomic.create 0)
    assert (closes_opened_ret (ref log) 3 == -1)
    assert (Atomic.load (Arc.get (ref log)) == 8)
"#;
    let module = analyze(source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &module,
                &TestOptions {
                    target,
                    optimization,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|e| panic!("{target:?} -O{optimization}: {}", e.message));
            assert_eq!(report.results.len(), 34, "{target:?} -O{optimization}");
            for result in &report.results {
                assert!(
                    result.failure.is_none(),
                    "{target:?} -O{optimization} {}: {:?}\n{}",
                    result.case.name,
                    result.failure,
                    result.output
                );
            }
        }
    }

    // Verify specialization and stack-allocated closure environment remain intact in repro A.
    let repro_a = r#"
record Report { size: i64, format: i64 -> i64 }
def report :: own [i64] -> own (i64 -> i64) -> Report = \numbers format -> Report { size: numbers.length, format: format }
def show :: own Report -> i64 -> i64 = \r extra -> r.format (r.size + extra)
def half :: i64 -> Maybe<i64> = \n -> if n % 2 == 0 then Some (n / 2) else None
def fill :: i64 -> i64 -> [i64] = \count n -> Array.create count n
export def run :: i64 -> i64 = \n ->
    let table = fill 2 10
    show (report (fill 5 0) (\x -> x + table[1])) (match half n with | Some h -> h | None -> return -1)
"#;
    let mod_a = analyze(repro_a).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    let ir_a = llvm::emit_target(&mod_a, llvm::Entry::Library, false).unwrap();
    let run_body = body(&ir_a, "tz.fn.Main.run");
    assert!(run_body.contains("@tz.specialized."), "{run_body}");
    assert!(!run_body.contains("@tz.alloc"), "{run_body}");
}

#[test]
fn gc55_dyn_dispatch_keeps_callback_env_on_heap_and_clones_captures() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    let views_tt = r#"class View<'a> {
    def scale :: ref 'a -> (i64 -> i64) -> i64
    def tag :: ref 'a -> own string -> i64 -> string
}
"#;
    let repro_main = r#"record Slider { at: i64 }

instance Views.View<Slider> {
    fn scale s f = f s.at
    fn tag s text n = $"{text}{s.at + n}"
}

def main :: Array<string> -> i32 = \args ->
    let a = args.length + 3
    let b = args.length + 4
    let view: dyn Views.View = Dyn.of (Slider { at: 5 })
    let tags = Array.map (Views.View.tag (ref view) $"number {a} of the sliders: ") [1, 2]
    do! IO.puts $"{tags[0]} / {tags[1]}"
    do! IO.puts (Views.View.scale (ref view) (\x -> x * a + b))
    0
"#;
    let repro_mod = tsuzuri::analyze_modules(&[("Views.tt", views_tt), ("Main.tz", repro_main)])
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    let ir = llvm::emit_target(&repro_mod, llvm::Entry::Console, false).unwrap();
    let main_body = body(&ir, "tz.fn.Main.main");
    assert!(
        !main_body.contains("alloca { i64, i64 }"),
        "callback env for dyn method must not be stack-allocated:\n{main_body}"
    );
    assert!(
        main_body.contains(
            "@tz.alloc(i64 ptrtoint (ptr getelementptr ({ i64, i64 }, ptr null, i32 1) to i64))"
        ),
        "callback env for dyn method must be heap-allocated:\n{main_body}"
    );

    // Record holding a callback field passed by value to a dyn method, storing a callback into
    // a mutable slice, and balanced alloc/free checks.
    let style_src = r#"class View<'a> {
    def scale :: ref 'a -> (i64 -> i64) -> i64
    def tag :: ref 'a -> own string -> i64 -> string
    def with_style :: ref 'a -> own Style -> i64
    def store_cb :: ref 'a -> (i64 -> i64) -> ref mut [(i64 -> i64)..] -> unit
}
record Style { width: i64, f: i64 -> i64 }
record Slider { at: i64 }
instance View<Slider> {
    fn scale s f = f s.at
    fn tag s text n = $"{text}{s.at + n}"
    fn with_style s style = style.width + style.f s.at
    fn store_cb _s f slots = Array.write 0 f slots
}
test "gc55 style and partial tag" =
    let before = Alloc.snapshot ()
    let ok = {
        let a = 3;
        let b = 4;
        let view: dyn View = Dyn.of (Slider { at: 5 });
        let tags = Array.map (View.tag (ref view) $"number {a} of the sliders: ") [1, 2];
        let scaled = View.scale (ref view) (\x -> x * a + b);
        let styled = View.with_style (ref view) (Style { width: 0, f: \x -> x * a + b });
        let mut slots: [i64 -> i64] = [\x -> x];
        View.store_cb (ref view) (\x -> x * a + b) (ref mut slots[0..]);
        let stored = slots[0] 5;
        tags[0] == "number 3 of the sliders: 6"
            && tags[1] == "number 3 of the sliders: 7"
            && scaled == 19
            && styled == 19
            && stored == 19
    }
    let delta = Alloc.since before
    assert ok
    assert (delta.allocs == delta.frees)
"#;
    let style_mod = analyze(style_src).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    let style_ir = llvm::emit_target(&style_mod, llvm::Entry::Library, false).unwrap();
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &style_mod,
                &TestOptions {
                    target,
                    optimization,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|e| panic!("{target:?} -O{optimization}: {}", e.message));
            assert_eq!(report.results.len(), 1);
            assert!(
                report.results[0].failure.is_none(),
                "{target:?} -O{optimization}: {:?}\n{}\n{style_ir}",
                report.results[0].failure,
                report.results[0].output
            );
        }
    }
}

#[test]
fn gb91_a_own_callback_drop_order_matches_spec_without_dropping_specialization() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    let source = r#"
record Lock { id: i64, log: Arc<Atomic<i64>> }
instance Drop<Lock> {
    fn drop lock =
        let log = Arc.get (ref lock.log)
        Atomic.store log (Atomic.load log * 10 + lock.id)
}
record Job { run: i64 -> i64, held: Lock }

def lock :: ref Arc<Atomic<i64>> -> i64 -> Lock = \log id ->
    Lock { id: id, log: Arc.share log }
def read_log :: ref Arc<Atomic<i64>> -> i64 = \log -> Atomic.load (Arc.get log)

@inline(never)
def visit :: own (i64 -> i64) -> ref Lock -> i64 = \f other -> f other.id

@inline(never)
def pass :: own Lock -> own (i64 -> i64) -> i64 = \first f -> f first.id

@inline(never)
def pass_two :: own (i64 -> i64) -> own (i64 -> i64) -> i64 = \f g -> f 1 + g 2

@inline(never)
def take_job :: own Job -> i64 = \job -> job.run job.held.id

@inline(never)
def inner :: own (i64 -> i64) -> i64 = \f -> f 1

@inline(never)
def outer :: own (i64 -> i64) -> ref Arc<Atomic<i64>> -> i64 = \f log ->
    let a = inner f
    let slot = Arc.get log
    Atomic.store slot (Atomic.load slot * 10 + 9)
    a

@inline(never)
def early_pass :: own Lock -> own (i64 -> i64) -> bool -> i64 = \first f stop ->
    if stop then return f first.id
    0

@inline(never)
def branch_outer :: own (i64 -> i64) -> bool -> ref Arc<Atomic<i64>> -> i64 = \f call_it log ->
    let a = if call_it then inner f else 0
    let slot = Arc.get log
    Atomic.store slot (Atomic.load slot * 10 + 9)
    a

@inline(never)
def both_via_worker :: own (i64 -> i64) -> i64 = \f -> pass_two f f

def keep_specialized_visit :: i64 -> i64 = \k ->
    let log = Arc.new (Atomic.create 0)
    visit (\x -> x + k) (lock (ref log) 2)

test "gb91_a drop orders" =
    let yes = true

    // visit, lambda vs chosen
    let log = Arc.new (Atomic.create 0)
    let owner = Arc.new (lock (ref log) 1)
    let _ = visit (\x -> x + (Arc.get (ref owner)).id) (lock (ref log) 2)
    assert (read_log (ref log) == 12)

    let log = Arc.new (Atomic.create 0)
    let owner = Arc.new (lock (ref log) 1)
    let _ = visit (if yes then (\x -> x + (Arc.get (ref owner)).id) else (\x -> x)) (lock (ref log) 2)
    assert (read_log (ref log) == 12)

    // pass, lambda and local name
    let log = Arc.new (Atomic.create 0)
    let owner = Arc.new (lock (ref log) 2)
    let _ = pass (lock (ref log) 1) (\x -> x + (Arc.get (ref owner)).id)
    assert (read_log (ref log) == 21)

    let log = Arc.new (Atomic.create 0)
    let owner = Arc.new (lock (ref log) 2)
    let g = pass
    let _ = g (lock (ref log) 1) (\x -> x + (Arc.get (ref owner)).id)
    assert (read_log (ref log) == 21)

    // record field callback
    let log = Arc.new (Atomic.create 0)
    let owner = Arc.new (lock (ref log) 1)
    let _ = take_job (Job { run: \x -> x + (Arc.get (ref owner)).id, held: lock (ref log) 2 })
    assert (read_log (ref log) == 12)

    // left argument also a function value
    let log = Arc.new (Atomic.create 0)
    let o1 = Arc.new (lock (ref log) 1)
    let o2 = Arc.new (lock (ref log) 2)
    let _ = pass_two (\x -> x + (Arc.get (ref o1)).id) (\x -> x + (Arc.get (ref o2)).id)
    assert (read_log (ref log) == 21)

    // forwarded callback drops before "after inner" (9)
    let log = Arc.new (Atomic.create 0)
    let owner = Arc.new (lock (ref log) 1)
    let _ = outer (\x -> x + (Arc.get (ref owner)).id) (ref log)
    assert (read_log (ref log) == 19)

    // early return inside callee
    let log = Arc.new (Atomic.create 0)
    let owner = Arc.new (lock (ref log) 2)
    let _ = early_pass (lock (ref log) 1) (\x -> x + (Arc.get (ref owner)).id) true
    assert (read_log (ref log) == 21)

    // callback passed only on one branch
    let log = Arc.new (Atomic.create 0)
    let owner = Arc.new (lock (ref log) 1)
    let _ = branch_outer (\x -> x + (Arc.get (ref owner)).id) true (ref log)
    assert (read_log (ref log) == 19)

    let log = Arc.new (Atomic.create 0)
    let owner = Arc.new (lock (ref log) 1)
    let _ = branch_outer (\x -> x + (Arc.get (ref owner)).id) false (ref log)
    assert (read_log (ref log) == 91)

    // same function value passed twice in one call (via owning worker)
    let log = Arc.new (Atomic.create 0)
    let owner = Arc.new (lock (ref log) 1)
    let _ = both_via_worker (\x -> x + (Arc.get (ref owner)).id)
    assert (read_log (ref log) == 1)

    // Array.foldr with callback capturing an Arc<Lock>
    let log = Arc.new (Atomic.create 0)
    let owner = Arc.new (lock (ref log) 1)
    let s = Array.foldr (\acc x -> acc + deref x + (Arc.get (ref owner)).id) 0 [10, 20]
    assert (s == 32)
    assert (read_log (ref log) == 1)
"#;
    let module = analyze(source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    let ir = llvm::emit_target(&module, llvm::Entry::Library, false).unwrap();
    let keep = body(&ir, "tz.fn.Main.keep_specialized_visit");
    assert!(
        keep.contains("@tz.specialized."),
        "non-drop-code visit callback must stay specialized:\n{keep}"
    );
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &module,
                &TestOptions {
                    target,
                    optimization,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|e| panic!("{target:?} -O{optimization}: {}", e.message));
            assert_eq!(report.results.len(), 1);
            assert!(
                report.results[0].failure.is_none(),
                "{target:?} -O{optimization}: {:?}\n{}",
                report.results[0].failure,
                report.results[0].output
            );
        }
    }
}

#[test]
fn gb91_reserves_worker_capacity_before_evaluating_nested_arguments() {
    let mut source = String::from(
        "record Boxed { v: i64 }\n\
         instance Drop<Boxed> { fn drop _ = () }\n\
         def apply :: (i64 -> i64) -> i64 -> i64 = \\f x -> f x\n\
         def apply_outer :: own Boxed -> (i64 -> i64) -> i64 -> i64 = \\b f x -> b.v + f x\n",
    );
    for i in 0..256 {
        writeln!(source, "def h{i} :: i64 -> i64 = \\x -> x + {i}").unwrap();
    }
    source.push_str("def run :: i64 -> i64 = \\n ->\n    let mut acc = 0\n");
    for i in 0..255 {
        writeln!(source, "    acc = acc + apply h{i} 1").unwrap();
    }
    source.push_str(
        "    let s = $\"item-{n}\"\n\
         \x20   acc + apply_outer (Boxed { v: n }) (\\x -> x + s.length) (apply h255 1)\n\
         test \"budget boundary\" =\n\
         \x20   assert (run 10 == 32913)\n",
    );
    let module = analyze(&source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
    }
    use tsuzuri::driver::{Target, TestOptions, run_tests};
    let report = run_tests(
        &module,
        &TestOptions {
            target: Target::Native,
            optimization: 0,
            ..Default::default()
        },
    )
    .unwrap_or_else(|e| panic!("{}", e.message));
    assert_eq!(report.results.len(), 1);
    assert!(
        report.results[0].failure.is_none(),
        "{:?}\n{}",
        report.results[0].failure,
        report.results[0].output
    );
}

#[test]
fn gb91_rule2_transfers_capture_with_stack_backed_field() {
    let source = r#"
record Lock { id: i64, log: Arc<Atomic<i64>> }
instance Drop<Lock> {
    fn drop self =
        let atom = Arc.get (ref self.log)
        Atomic.store atom (Atomic.load atom * 10 + self.id)
}
record Bundle { owner: Arc<Lock>, xs: [i64] }
def make_lock :: i64 -> ref Arc<Atomic<i64>> -> Lock = \id log -> Lock { id, log: Arc.share log }
def read :: own Bundle -> i64 -> i64 = \b x -> x + b.xs[0] + (Arc.get (ref b.owner)).id
def pass :: own Lock -> own (i64 -> i64) -> i64 = \l f -> l.id + f 10
def read_log :: ref Arc<Atomic<i64>> -> i64 = \log -> Atomic.load (Arc.get log)

def run_cases :: unit -> unit = \() ->
    let log1 = Arc.new (Atomic.create 0)
    assert (pass (make_lock 1 (ref log1)) (read (Bundle { owner: Arc.new (make_lock 2 (ref log1)), xs: [0] })) == 13)
    assert (read_log (ref log1) == 21)

    let log2 = Arc.new (Atomic.create 0)
    let b = Bundle { owner: Arc.new (make_lock 2 (ref log2)), xs: [0] }
    assert (pass (make_lock 1 (ref log2)) (read b) == 13)
    assert (read_log (ref log2) == 21)

test "gb91 rule2 stack-backed capture drop order" =
    let start = Alloc.snapshot ()
    run_cases ()
    let used = Alloc.since start
    assert (used.allocs == used.frees)
"#;
    let module = analyze(source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    use tsuzuri::driver::{Target, TestOptions, run_tests};
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &module,
                &TestOptions {
                    target,
                    optimization,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|e| panic!("{target:?} -O{optimization}: {}", e.message));
            assert_eq!(report.results.len(), 1);
            assert!(
                report.results[0].failure.is_none(),
                "{target:?} -O{optimization}: {:?}\n{}",
                report.results[0].failure,
                report.results[0].output
            );
        }
    }
}

#[test]
fn gb91_rule1_capture_order_and_forwarded_early_return() {
    let source = r#"
record Lock { id: i64, log: Arc<Atomic<i64>> }
instance Drop<Lock> {
    fn drop self =
        let atom = Arc.get (ref self.log)
        Atomic.store atom (Atomic.load atom * 10 + self.id)
}
def make_lock :: i64 -> ref Arc<Atomic<i64>> -> Lock = \id log -> Lock { id, log: Arc.share log }
def read_log :: ref Arc<Atomic<i64>> -> i64 = \log -> Atomic.load (Arc.get log)
def add2 :: own Arc<Lock> -> own Arc<Lock> -> i64 -> i64 = \a b x -> (Arc.get (ref a)).id + (Arc.get (ref b)).id + x
def read1 :: own Arc<Lock> -> i64 -> i64 = \a x -> (Arc.get (ref a)).id + x
def visit :: own (i64 -> i64) -> ref Lock -> i64 = \f l -> f l.id
def visit2 :: own (i64 -> i64) -> own (i64 -> i64) -> i64 = \f g -> f 10 + g 20
def inner :: own (i64 -> i64) -> i64 -> i64 = \f x -> f x
def fwd_move :: own Lock -> own (i64 -> i64) -> bool -> i64 = \l f stop ->
    l.id + inner f ({ if stop then return 0; 1 })
def fwd_clone :: own Lock -> own (i64 -> i64) -> bool -> i64 = \l f stop ->
    l.id + inner f ({ if stop then return 0; f 2 })

def run_cases :: unit -> unit = \() ->
    let log1 = Arc.new (Atomic.create 0)
    assert (visit (add2 (Arc.new (make_lock 1 (ref log1))) (Arc.new (make_lock 2 (ref log1)))) (ref (make_lock 3 (ref log1))) == 6)
    assert (read_log (ref log1) == 123)

    let log2 = Arc.new (Atomic.create 0)
    assert (visit2 (add2 (Arc.new (make_lock 1 (ref log2))) (Arc.new (make_lock 2 (ref log2)))) (add2 (Arc.new (make_lock 3 (ref log2))) (Arc.new (make_lock 4 (ref log2)))) == 40)
    assert (read_log (ref log2) == 3412)

    let log3 = Arc.new (Atomic.create 0)
    assert (fwd_move (make_lock 1 (ref log3)) (read1 (Arc.new (make_lock 2 (ref log3)))) true == 0)
    assert (read_log (ref log3) == 21 || read_log (ref log3) == 12)

    let log4 = Arc.new (Atomic.create 0)
    assert (fwd_move (make_lock 1 (ref log4)) (read1 (Arc.new (make_lock 2 (ref log4)))) false == 4)
    assert (read_log (ref log4) == 21 || read_log (ref log4) == 12)

    let log5 = Arc.new (Atomic.create 0)
    assert (fwd_clone (make_lock 1 (ref log5)) (read1 (Arc.new (make_lock 2 (ref log5)))) true == 0)
    assert (read_log (ref log5) == 21 || read_log (ref log5) == 12)

    let log6 = Arc.new (Atomic.create 0)
    assert (fwd_clone (make_lock 1 (ref log6)) (read1 (Arc.new (make_lock 2 (ref log6)))) false == 7)
    assert (read_log (ref log6) == 21 || read_log (ref log6) == 12)

test "gb91 rule1 capture order and forwarded early return" =
    let start = Alloc.snapshot ()
    run_cases ()
    let used = Alloc.since start
    assert (used.allocs == used.frees)
"#;
    let module = analyze(source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    use tsuzuri::driver::{Target, TestOptions, run_tests};
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &module,
                &TestOptions {
                    target,
                    optimization,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|e| panic!("{target:?} -O{optimization}: {}", e.message));
            assert_eq!(report.results.len(), 1);
            assert!(
                report.results[0].failure.is_none(),
                "{target:?} -O{optimization}: {:?}\n{}",
                report.results[0].failure,
                report.results[0].output
            );
        }
    }
}
