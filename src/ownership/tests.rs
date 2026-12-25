use super::*;

#[cfg(test)]
mod allocation_tests {
    #[test]
    fn scalar_recheck_elision_excludes_borrowing_calls_and_bindings() {
        let module = crate::analyze(
            "def scalar :: i64 -> i64 = \\x -> x + 1\n\
             def branch :: i64 -> i64 = \\x -> if x > 0 then x else -x\n\
             def ignored :: ref i64 -> i64 = \\_x -> 1\n\
             def call :: i64 -> i64 = \\x -> scalar x\n\
             def read :: ref i64 -> i64 = \\x -> *x\n\
             def binding :: i64 -> i64 = \\x -> { let y = x; y }",
        )
        .unwrap();
        for (name, expected) in [
            ("scalar", true),
            ("branch", true),
            ("ignored", true),
            ("call", false),
            ("read", false),
            ("binding", false),
        ] {
            let function = module
                .functions
                .iter()
                .find(|function| function.name == name)
                .unwrap();
            assert_eq!(super::ownership_free(&function.body), expected, "{name}");
        }
    }
}

#[cfg(test)]
mod later_use_tests {
    use super::*;

    #[test]
    fn finds_the_use_after_and_before_a_span_and_honors_the_budget() {
        let source = "def f :: i64 -> i64 = \\x -> 1 + x + 2\n\ndef g :: bool -> i64 -> i64 = \\c x -> if c then 3 else x\n\ndef h :: i64 -> i64 = \\x ->\n    let mut total = 0\n    for i in 0 .. 2 do\n        total = total + x + 4\n    total\n";
        let module = crate::analyze(source).unwrap();
        let function = |name: &str| {
            module
                .functions
                .iter()
                .find(|function| function.name == name)
                .unwrap()
        };
        // The holder is the last parameter, `x`.
        let x = |name: &str| function(name).parameters.last().unwrap().id;
        let at = |text: &str| {
            let start = source.find(text).unwrap();
            Span::new(start, start + 1).in_source(0)
        };
        let find = |name: &str, after: Span, held: bool, mut budget: usize| {
            let holders = BTreeSet::from([x(name)]);
            find_later_use(
                &function(name).body,
                &holders,
                after,
                (Span::default(), false),
                held,
                &mut budget,
            )
        };
        let used = |text: &str| {
            let start = source.find(text).unwrap();
            Span::new(start, start + 1).in_source(0)
        };
        assert_eq!(
            find("f", at("1 +"), false, LATER_USE_NODES),
            Some((used("x + 2"), false, x("f")))
        );
        // Before the access and with no loop around it, no use keeps the borrow alive.
        assert_eq!(find("f", at("2\n"), false, LATER_USE_NODES), None);
        // The other arm of an `if` does not run after this one.
        assert_eq!(find("g", at("3 else"), false, LATER_USE_NODES), None);
        // The next iteration of the loop runs the use again, unless a held argument keeps it.
        assert_eq!(
            find("h", at("4\n"), false, LATER_USE_NODES),
            Some((used("x + 4"), true, x("h")))
        );
        assert_eq!(find("h", at("4\n"), true, LATER_USE_NODES), None);
        assert_eq!(find("f", at("1 +"), false, 0), None);
        assert_eq!(
            find_later_use(
                &function("f").body,
                &BTreeSet::new(),
                at("1 +"),
                (Span::default(), false),
                false,
                &mut LATER_USE_NODES.clone()
            ),
            None
        );
    }
}

#[cfg(test)]
mod event_tests {
    use super::*;

    /// The event sink (G26 phase 5) only records: every body of every shipped project checks
    /// with the same result, diagnostics and constraints with and without it.
    #[test]
    fn ownership_sink_does_not_change_diagnostics() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut projects = Vec::new();
        for directory in ["examples", "tests/fixtures"] {
            for entry in std::fs::read_dir(root.join(directory)).unwrap() {
                let path = entry.unwrap().path();
                if path.join("Main.tz").is_file() || path.join("Tsuzuri.toml").is_file() {
                    projects.push(path);
                }
            }
        }
        projects.sort();
        let mut checked = 0;
        for path in projects {
            let Ok(project) = crate::driver::Project::load(&path) else {
                continue;
            };
            let Ok(module) = project.analyze_all() else {
                continue;
            };
            let facts = [false, true].map(|infer| call_facts(&module, infer));
            for (id, function) in module.functions.iter().enumerate() {
                for infer in [false, true] {
                    let facts = &facts[usize::from(infer)];
                    let run = |events: Option<&mut Vec<OwnershipEvent>>| {
                        let mut recovered = Vec::new();
                        let result = check_body(
                            &module,
                            function.parameters.iter(),
                            &function.body,
                            infer,
                            facts,
                            function.is_once,
                            module.user_drops.values().any(|drop| *drop == id),
                            facts.contract(&module, id),
                            &mut recovered,
                            None,
                            events,
                        );
                        (
                            result.map_err(|error| (error.code, error.span, error.message.clone())),
                            recovered
                                .into_iter()
                                .map(|error| (error.code, error.span, error.message.clone()))
                                .collect::<Vec<_>>(),
                        )
                    };
                    let mut events = Vec::new();
                    assert_eq!(
                        run(None),
                        run(Some(&mut events)),
                        "{} {}",
                        path.display(),
                        function.name
                    );
                }
            }
            checked += 1;
        }
        assert!(checked >= 20, "only {checked} projects were checked");
    }
}

#[cfg(test)]
mod retention_tests {
    use super::*;

    /// A31, step 4: a program in which some function stores a value that may hold loans with a
    /// seed (`Array.write` of a function here, in a function that no other one calls, in a partial
    /// application, or in the instance of `Array.set` that a pipeline calls) keeps the facts of the
    /// functions that store nothing, as the same program with the store of an `i64` does. A28's
    /// eighth review dropped every fact of such a program (`untracked_loan_store`), until A31
    /// tracked the stores of the seeds.
    #[test]
    fn a_tracked_store_anywhere_keeps_the_facts() {
        let functions = "def a28_pass :: ref i64 -> own (unit -> i64) -> (unit -> i64)\nfn a28_pass _key f = f\n";
        for (store, seeded) in [
            (
                "def a28_store :: own (unit -> i64) -> i64\nfn a28_store g =\n    let mut arr = [\\() -> 0]\n    Array.write 0 g (ref mut arr)\n    arr[0] ()\n",
                true,
            ),
            (
                "def a28_store :: own (unit -> i64) -> i64\nfn a28_store g =\n    let mut arr = [\\() -> 0]\n    let w = Array.write 0 g\n    w (ref mut arr)\n    arr[0] ()\n",
                true,
            ),
            (
                "def a28_store :: own (unit -> i64) -> i64\nfn a28_store g =\n    let mut arr = [\\() -> 0]\n    ref mut arr |> Array.set 0 g\n    arr[0] ()\n",
                true,
            ),
            (
                "def a28_store :: own (unit -> i64) -> i64\nfn a28_store g =\n    let mut arr = [0]\n    Array.write 0 (g ()) (ref mut arr)\n    arr[0]\n",
                false,
            ),
        ] {
            let source = format!(
                "{functions}{store}let one = 1\nlet a = a28_pass (ref one) (\\() -> 42)\na () + a28_store (\\() -> 1)"
            );
            let module = crate::analyze(&source).unwrap();
            let pass = module
                .functions
                .iter()
                .position(|function| function.name == "a28_pass")
                .unwrap();
            for infer in [false, true] {
                let facts = call_facts(&module, infer);
                assert_eq!(facts.seeded, seeded && !infer, "{source} {infer}");
                assert_eq!(
                    facts.retained[pass].as_deref(),
                    Some(&[false, true][..]),
                    "{source} {infer}"
                );
                assert_eq!(
                    facts.contract(&module, pass).lends_mutable,
                    Some(false),
                    "{source} {infer}"
                );
            }
        }
    }

    /// A28: the facts are the least fixed point of the checks of the bodies. A pair of mutually
    /// recursive functions that only pass `text` on keeps it temporary; a pair in which one
    /// captures it retains it in both.
    #[test]
    fn parameter_retention_is_the_least_fixed_point_of_the_bodies() {
        let module = crate::analyze(
            "def a28_pass :: ref i64 -> own (unit -> i64) -> (unit -> i64)\nfn a28_pass _key f = f\n\
             def a28_keep :: ref string -> (unit -> i64)\nfn a28_keep text = \\() -> String.len text\n\
             def rec a28_ping :: i64 -> ref string -> own (unit -> i64) -> (unit -> i64)\nfn rec a28_ping n text f = if n == 0 then f else a28_pong (n - 1) text f\n\
             def rec a28_pong :: i64 -> ref string -> own (unit -> i64) -> (unit -> i64)\nfn rec a28_pong n text f = a28_ping n text f\n\
             def rec a28_up :: i64 -> ref string -> (unit -> i64)\nfn rec a28_up n text = if n == 0 then \\() -> 0 else a28_down (n - 1) text\n\
             def rec a28_down :: i64 -> ref string -> (unit -> i64)\nfn rec a28_down n text = if n == 0 then \\() -> String.len text else a28_up n text\n\
             let one = 1\nlet text = \"abc\"\n\
             let a = a28_pass (ref one) (\\() -> 1)\nlet b = a28_keep (ref text)\n\
             let c = a28_ping 2 (ref text) (\\() -> 2)\nlet d = a28_up 2 (ref text)\n\
             a () + b () + c () + d ()",
        )
        .unwrap();
        for infer in [false, true] {
            let facts = call_facts(&module, infer);
            let retained = |name: &str| {
                let id = module
                    .functions
                    .iter()
                    .position(|function| function.name == name)
                    .unwrap_or_else(|| panic!("{name}"));
                facts.retained[id].as_deref().map(<[bool]>::to_vec)
            };
            assert_eq!(retained("a28_pass"), Some(vec![false, true]));
            // `a28_keep text = \() -> ...` takes its `()` too, so `a28_keep (ref text)` is a partial
            // application, which keeps every argument's loans without facts.
            assert_eq!(retained("a28_keep"), None);
            assert_eq!(retained("a28_ping"), Some(vec![false, false, true]));
            assert_eq!(retained("a28_pong"), Some(vec![false, false, true]));
            assert_eq!(retained("a28_up"), Some(vec![false, true]));
            assert_eq!(retained("a28_down"), Some(vec![false, true]));
        }
    }

    /// A28 review: a body that lends an exclusive borrow to `Array.write` keeps `text`, which the
    /// write stores in its array, in its result. A28 gave such a body no facts; since A31 the
    /// checks of the instances apply the store facts and keep the facts, and the inference, which
    /// applies none, keeps A28's rule for a body that may store. A body that only reads its array
    /// keeps its facts in both.
    #[test]
    fn a_body_that_lends_an_exclusive_borrow_keeps_what_the_write_stores() {
        let module = crate::analyze(
            "def a28_stash :: ref string -> own (unit -> i64) -> (unit -> i64)\nfn a28_stash text g =\n    let mut arr = [g]\n    Array.write 0 (\\() -> String.len text) (ref mut arr)\n    arr[0]\n\
             def a28_piped :: ref string -> own (unit -> i64) -> (unit -> i64)\nfn a28_piped text g =\n    let mut arr = [g]\n    ref mut arr |> Array.set 0 (\\() -> String.len text)\n    arr[0]\n\
             def a28_read :: ref string -> own (unit -> i64) -> (unit -> i64)\nfn a28_read _text g =\n    let arr = [g]\n    arr[0]\n\
             let text = \"abc\"\n\
             let a = a28_stash (ref text) (\\() -> 1)\nlet b = a28_piped (ref text) (\\() -> 2)\nlet c = a28_read (ref text) (\\() -> 3)\n\
             a () + b () + c ()",
        )
        .unwrap();
        for infer in [false, true] {
            let facts = call_facts(&module, infer);
            let retained = |name: &str| {
                let id = module
                    .functions
                    .iter()
                    .position(|function| function.name == name)
                    .unwrap_or_else(|| panic!("{name}"));
                facts.retained[id].as_deref().map(<[bool]>::to_vec)
            };
            assert_eq!(retained("a28_stash"), Some(vec![true, true]), "{infer}");
            assert_eq!(retained("a28_piped"), Some(vec![true, true]), "{infer}");
            assert_eq!(retained("a28_read"), Some(vec![false, true]), "{infer}");
            let lending = |name: &str| {
                let id = module
                    .functions
                    .iter()
                    .position(|function| function.name == name)
                    .unwrap_or_else(|| panic!("{name}"));
                facts.lending.facts[id]
            };
            assert_eq!(lending("a28_stash"), infer, "{infer}");
            assert_eq!(lending("a28_piped"), infer, "{infer}");
            assert!(!lending("a28_read"), "{infer}");
        }
    }

    /// A28 review (5th round): a body that passes its `Mutex` to a lock builtin keeps what the
    /// callback stores there in its result, whatever the callback's form. The lock runs a function
    /// value, code whose body the analysis does not see (`opaque_calls`, which A31 keeps), so the
    /// body has no facts and reads nothing through in both modules (A31's store facts put what the
    /// callback stores in `m` as well). An `Atomic<i64>` holds no borrow, so a body that only counts
    /// with one keeps its facts and its read-through.
    #[test]
    fn a_body_that_lends_a_mutable_cell_keeps_what_the_callback_stores() {
        let module = crate::analyze(
            "def a28_put :: ref string -> ref mut [(unit -> i64)] -> unit\nfn a28_put text slot = Array.write 0 (\\() -> String.len text) slot\n\
             def a28_locked :: ref string -> own (unit -> i64) -> (unit -> i64)\nfn a28_locked text g =\n    let m = Mutex.create [g]\n    Mutex.with_lock (ref m) (a28_put text)\n    let arr = Mutex.into_inner m\n    arr[0]\n\
             def a28_counted :: ref string -> own (unit -> i64) -> (unit -> i64)\nfn a28_counted _text g =\n    let c = Atomic.create 0i64\n    let _n = Atomic.fetch_add (ref c) 1i64\n    g\n\
             let text = \"abc\"\n\
             let a = a28_locked (ref text) (\\() -> 1)\nlet b = a28_counted (ref text) (\\() -> 2)\n\
             a () + b ()",
        )
        .unwrap();
        for infer in [false, true] {
            let facts = call_facts(&module, infer);
            let retained = |name: &str| {
                let id = module
                    .functions
                    .iter()
                    .position(|function| function.name == name)
                    .unwrap_or_else(|| panic!("{name}"));
                facts.retained[id].as_deref().map(<[bool]>::to_vec)
            };
            assert_eq!(retained("a28_locked"), Some(vec![true, true]), "{infer}");
            assert_eq!(retained("a28_counted"), Some(vec![false, true]), "{infer}");
            let id = |name: &str| {
                module
                    .functions
                    .iter()
                    .position(|function| function.name == name)
                    .unwrap_or_else(|| panic!("{name}"))
            };
            assert!(facts.lending.facts[id("a28_locked")], "{infer}");
            assert!(facts.lending.reads[id("a28_locked")], "{infer}");
            assert!(!facts.lending.facts[id("a28_counted")], "{infer}");
            assert!(!facts.lending.reads[id("a28_counted")], "{infer}");
        }
    }

    /// A28 review (6th round): a body that hands a borrowing value to code that the analysis does not
    /// see (a function-valued parameter, a builtin that runs its callback, a named function that
    /// does either) has no facts and reads nothing through. A body that calls a closure with `()`
    /// has no facts either, since the closure may store what it captured, but it still reads
    /// through. A body that only passes a function value on keeps its facts.
    #[test]
    fn a_body_that_calls_unseen_code_has_no_facts() {
        let module = crate::analyze(
            "def a28_calls :: own ((unit -> i64) -> unit) -> ref string -> own (unit -> i64) -> (unit -> i64)\nfn a28_calls w text r =\n    w (\\() -> String.len text)\n    r\n\
             def a28_thunk :: own (unit -> unit) -> own (unit -> i64) -> (unit -> i64)\nfn a28_thunk t r =\n    t ()\n    r\n\
             def a28_iter :: own ((unit -> i64) -> unit) -> ref string -> own (unit -> i64) -> (unit -> i64)\nfn a28_iter w text r =\n    let arr = [\\() -> String.len text]\n    Array.iter w (ref arr)\n    r\n\
             def a28_through :: own ((unit -> i64) -> unit) -> ref string -> own (unit -> i64) -> (unit -> i64)\nfn a28_through w text r = a28_calls w text r\n\
             def a28_plain :: ref string -> own (unit -> i64) -> (unit -> i64)\nfn a28_plain _text g = g\n\
             let text = \"abc\"\n\
             let a = a28_calls (\\_ -> ()) (ref text) (\\() -> 1)\nlet b = a28_thunk (\\() -> ()) (\\() -> 2)\n\
             let c = a28_iter (\\_ -> ()) (ref text) (\\() -> 3)\nlet d = a28_through (\\_ -> ()) (ref text) (\\() -> 4)\n\
             let e = a28_plain (ref text) (\\() -> 5)\n\
             a () + b () + c () + d () + e ()",
        )
        .unwrap();
        let id = |name: &str| {
            module
                .functions
                .iter()
                .position(|function| function.name == name)
                .unwrap_or_else(|| panic!("{name}"))
        };
        for infer in [false, true] {
            let facts = call_facts(&module, infer);
            let retained = |name: &str| facts.retained[id(name)].as_deref().map(<[bool]>::to_vec);
            assert_eq!(
                retained("a28_calls"),
                Some(vec![true, true, true]),
                "{infer}"
            );
            assert_eq!(retained("a28_thunk"), Some(vec![true, true]), "{infer}");
            assert_eq!(
                retained("a28_iter"),
                Some(vec![true, true, true]),
                "{infer}"
            );
            assert_eq!(
                retained("a28_through"),
                Some(vec![true, true, true]),
                "{infer}"
            );
            assert_eq!(retained("a28_plain"), Some(vec![false, true]), "{infer}");
            for name in ["a28_calls", "a28_iter", "a28_through"] {
                assert!(facts.lending.reads[id(name)], "{name} {infer}");
            }
            assert!(facts.lending.facts[id("a28_thunk")], "{infer}");
            assert!(!facts.lending.reads[id("a28_thunk")], "{infer}");
            assert!(!facts.lending.facts[id("a28_plain")], "{infer}");
        }
    }

    /// A28, seventh review: dropping a value runs its `Drop.drop`, which may store what the value
    /// holds where the result reaches it. When a `Drop.drop` of the module makes a store that the
    /// check does not track, the parameters whose loans a value of a type that may run code when it
    /// is dropped holds are retained: a moved-in parameter that is never used, a local made from a
    /// borrowed parameter, and a value handed to a callee that drops it. A borrowed one is not
    /// dropped, and a parameter whose loans no such value holds stays temporary. Without such a
    /// `Drop.drop` (the second module), the same functions keep the facts from before.
    #[test]
    fn a_dropped_value_keeps_the_loans_that_it_holds() {
        let functions = "def a28_unused :: own Stash -> own (unit -> i64) -> (unit -> i64)\nfn a28_unused _s r = r\n\
             def a28_local :: own ((unit -> i64) -> unit) -> ref string -> own (unit -> i64) -> (unit -> i64)\nfn a28_local w text r =\n    let _held = Stash { w: w, f: \\() -> String.len text }\n    r\n\
             def a28_consume :: own Stash -> unit\nfn a28_consume _s = ()\n\
             def a28_consumes :: own Stash -> own (unit -> i64) -> (unit -> i64)\nfn a28_consumes s r =\n    a28_consume s\n    r\n\
             def a28_key :: ref string -> own Stash -> own (unit -> i64) -> (unit -> i64)\nfn a28_key _key s r =\n    let _held = s\n    r\n\
             def a28_lent :: ref string -> ref Stash -> own (unit -> i64) -> (unit -> i64)\nfn a28_lent _key _s r = r\n\
             let text = \"abc\"\n\
             let s = a28_unused (Stash { w: \\_ -> (), f: \\() -> 1 }) (\\() -> 1)\n\
             let l = a28_local (\\_ -> ()) (ref text) (\\() -> 2)\n\
             let c = a28_consumes (Stash { w: \\_ -> (), f: \\() -> 3 }) (\\() -> 3)\n\
             let k = a28_key (ref text) (Stash { w: \\_ -> (), f: \\() -> 4 }) (\\() -> 4)\n\
             let held = Stash { w: \\_ -> (), f: \\() -> 5 }\n\
             let b = a28_lent (ref text) (ref held) (\\() -> 5)\n\
             s () + l () + c () + k () + b ()";
        let stash = "record Stash { w: (unit -> i64) -> unit, f: unit -> i64 }\n";
        // The first `Drop.drop` calls a function value that it holds (code that the analysis does
        // not see), the second does nothing.
        for (drop, storing) in [
            (
                "instance Drop<Stash> {\n    fn drop s = { let w = s.w; let g = s.f; w g }\n}\n",
                true,
            ),
            ("instance Drop<Stash> {\n    fn drop _s = ()\n}\n", false),
        ] {
            let module = crate::analyze(&format!("{stash}{drop}{functions}")).unwrap();
            let id = |name: &str| {
                module
                    .functions
                    .iter()
                    .position(|function| function.name == name)
                    .unwrap_or_else(|| panic!("{name}"))
            };
            for infer in [false, true] {
                let facts = call_facts(&module, infer);
                assert_eq!(facts.lending.drops_store, storing, "{infer}");
                let retained =
                    |name: &str| facts.retained[id(name)].as_deref().map(<[bool]>::to_vec);
                assert_eq!(
                    retained("a28_unused"),
                    Some(vec![storing, true]),
                    "{storing} {infer}"
                );
                assert_eq!(
                    retained("a28_local"),
                    Some(vec![storing, storing, true]),
                    "{storing} {infer}"
                );
                assert_eq!(
                    retained("a28_consumes"),
                    Some(vec![storing, true]),
                    "{storing} {infer}"
                );
                assert_eq!(
                    retained("a28_key"),
                    Some(vec![false, storing, true]),
                    "{storing} {infer}"
                );
                assert_eq!(
                    retained("a28_lent"),
                    Some(vec![false, false, true]),
                    "{storing} {infer}"
                );
            }
        }
    }

    /// A28 review: when the checks run out, the functions still to check and their callers keep
    /// all their arguments' loans, and every other function keeps the facts of the fixed point.
    #[test]
    fn an_exhausted_budget_discards_only_the_unsettled_facts() {
        let module = crate::analyze(
            "def a28_pass :: ref i64 -> own (unit -> i64) -> (unit -> i64)\nfn a28_pass _key f = f\n\
             def rec a28_up :: i64 -> ref string -> (unit -> i64)\nfn rec a28_up n text = if n == 0 then \\() -> 0 else a28_down (n - 1) text\n\
             def rec a28_down :: i64 -> ref string -> (unit -> i64)\nfn rec a28_down n text = if n == 0 then \\() -> String.len text else a28_up n text\n\
             def a28_top :: ref string -> (unit -> i64)\nfn a28_top text = a28_up 1 text\n\
             let one = 1\nlet text = \"abc\"\n\
             let a = a28_pass (ref one) (\\() -> 1)\nlet d = a28_top (ref text)\n\
             a () + d ()",
        )
        .unwrap();
        let closed = closed_returns(&module);
        let lending = lending_bodies(&module, false);
        let full = parameter_retention(&module, &closed, &lending, false);
        let id = |name: &str| {
            module
                .functions
                .iter()
                .position(|function| function.name == name)
                .unwrap_or_else(|| panic!("{name}"))
        };
        let [pass, up, down, top] = ["a28_pass", "a28_up", "a28_down", "a28_top"].map(id);
        assert_eq!(full[pass].as_deref(), Some(&[false, true][..]));
        assert_eq!(full[top].as_deref(), Some(&[true][..]));
        assert!(
            parameter_retention_within(&module, &closed, &lending, false, Some(0))
                .iter()
                .all(Option::is_none)
        );
        let mut partial = false;
        for budget in 1..16 {
            let facts = parameter_retention_within(&module, &closed, &lending, false, Some(budget));
            for (function, fact) in facts.iter().enumerate() {
                assert!(
                    fact.is_none() || *fact == full[function],
                    "{budget} {function}"
                );
            }
            // The callers of an unsettled function are unsettled.
            if facts[up].is_none() || facts[down].is_none() {
                assert!(facts[top].is_none(), "{budget}");
            }
            partial |= facts[pass].is_some() && facts[up].is_none();
        }
        assert!(
            partial,
            "some budget settles `a28_pass` but not the recursive pair"
        );
    }

    /// A31, review round 2: the functions that the sink flags read are checked first
    /// (`flag_sites`); when the checks run out before the others are checked, those others store
    /// anything, as an unsettled function does, and every budget gives facts that are either the
    /// fixed point's or `top`.
    #[test]
    fn an_exhausted_budget_before_the_other_bodies_leaves_them_storing_anything() {
        let module = crate::analyze(
            "def a31_put :: own (unit -> i64) -> ref mut [(unit -> i64)..] -> unit\nfn a31_put f target = Array.write 0 f target\n\
             def a31_writer :: ref Mutex<[unit -> i64]> -> ((unit -> i64) -> unit)\nfn a31_writer m = \\g -> Mutex.with_lock m (\\slot -> Array.write 0 g slot)\n\
             let m = Mutex.create [\\() -> 0]\nlet w = a31_writer (ref m)\nw (\\() -> 1)\n\
             let mut a = [\\() -> 1]\na31_put (\\() -> 2) (ref mut a)\na[0] () + Mutex.with_lock (ref m) (\\slot -> slot[0] ())",
        )
        .unwrap();
        let closed = closed_returns(&module);
        let lending = lending_bodies(&module, false);
        let put = module
            .functions
            .iter()
            .position(|function| function.name == "a31_put")
            .expect("a31_put");
        let full = joint_facts(&module, &closed, &lending, false, None, None);
        assert_eq!(
            full.stores[put],
            StoreFacts {
                stores: BTreeSet::from([(0, Part::Value, 1)]),
                ..StoreFacts::default()
            }
        );
        let mut topped = false;
        for budget in 0..24 {
            let facts = joint_facts(&module, &closed, &lending, false, Some(budget), None);
            for (function, stores) in facts.stores.iter().enumerate() {
                assert!(
                    stores.top || *stores == full.stores[function],
                    "{budget} {function}: {stores:?}"
                );
            }
            topped |= facts.stores[put].top;
        }
        assert!(topped, "some budget runs out before `a31_put` is checked");
    }

    /// A31: the store facts of the bodies. `Array.write`'s generated function stores its value
    /// into its view; `put` and the instance of `Array.set` inherit that; `copy_first` stores what
    /// it reads through `source` (`Part::Contents`); `rotate` writes back its own contents (no
    /// fact); `apply` calls its function-valued parameter with its array (a higher-order fact); a
    /// body that only reads stores nothing. The abstract bodies of the inference have no facts.
    /// A31, review round 1: the flags that widen what a call of a function value that the check
    /// does not see may store come from the function values that the module makes.
    #[test]
    fn the_sink_flags_follow_the_function_values_of_the_module() {
        let flags = |source: &str| {
            let module = crate::analyze(source).unwrap_or_else(|error| {
                panic!("{source}\n{}: {}", error.code, error.message);
            });
            let facts = call_facts(&module, false);
            (
                facts.sinks,
                facts.owned_sinks,
                facts.reference_sinks,
                facts.owned_types.len(),
            )
        };
        // A lambda that stores its argument where a reference that it captured reaches.
        assert_eq!(
            flags(
                "let m = Mutex.create [\\() -> 0]\nlet mr = ref m\n\
                 let w = \\g -> Mutex.with_lock mr (\\slot -> Array.write 0 g slot)\n\
                 w (\\() -> 1)\nMutex.with_lock (ref m) (\\slot -> slot[0] ())"
            ),
            (true, false, false, 0)
        );
        // A partial application of a builtin that runs a callback with the lock that it binds.
        assert_eq!(
            flags(
                "let m = Mutex.create [\\() -> 0]\nlet lock = Mutex.with_lock (ref m)\n\
                 lock (\\slot -> Array.write 0 (\\() -> 1) slot)\nMutex.with_lock (ref m) (\\slot -> slot[0] ())"
            ),
            (true, false, false, 0)
        );
        // A lambda that owns the cell that it writes: its type is the one that a call must not
        // lose sight of.
        assert_eq!(
            flags(
                "def a31_mk :: own Arc<Mutex<[unit -> i64]>> -> ((unit -> i64) -> unit)\n\
                 fn a31_mk a = \\g -> Mutex.with_lock (Arc.get (ref a)) (\\slot -> Array.write 0 g slot)\n\
                 let w = a31_mk (Arc.new (Mutex.create [\\() -> 0]))\nw (\\() -> 1)\n0"
            ),
            // The lambda. The callback that it gives the lock holds `g`, whose type no owner
            // has and which can hold no owner, so it is no holder of one.
            (true, true, false, 1)
        );
        // A lambda that holds such an owner reaches its cell: its type joins them.
        assert_eq!(
            flags(
                "def a31_mk :: own Arc<Mutex<[unit -> i64]>> -> ((unit -> i64) -> unit)\n\
                 fn a31_mk a = \\g -> Mutex.with_lock (Arc.get (ref a)) (\\slot -> Array.write 0 g slot)\n\
                 let w = a31_mk (Arc.new (Mutex.create [\\() -> 0]))\nlet h = \\() -> w (\\() -> 1)\nh ()\n0"
            ),
            (true, true, false, 2)
        );
        // A lambda that only reads the cell that it owns stores nothing.
        assert_eq!(
            flags(
                "def a31_reader :: own Arc<Mutex<[unit -> i64]>> -> (unit -> i64)\n\
                 fn a31_reader a = \\() -> Mutex.with_lock (Arc.get (ref a)) (\\slot -> slot[0] ())\n\
                 let mut arr = [\\() -> 1]\nArray.set 0 (\\() -> 2) (ref mut arr)\n\
                 let r = a31_reader (Arc.new (Mutex.create [\\() -> 0]))\nr () + arr[0] ()"
            ),
            (false, false, false, 0)
        );
        // A function that keeps the reference that it gets, in a function that it stores.
        assert_eq!(
            flags(
                "def a31_keep :: ref string -> ref mut [(unit -> i64)..] -> unit\n\
                 fn a31_keep s slot = Array.write 0 (\\() -> String.len s) slot\n\
                 let text = \"abc\"\nlet mut arr = [\\() -> 1]\na31_keep (ref text) (ref mut arr)\narr[0] ()"
            ),
            (false, false, true, 0)
        );
    }

    #[test]
    fn store_facts_follow_what_the_bodies_store() {
        let module = crate::analyze(
            "def a31_put :: own (unit -> i64) -> ref mut [(unit -> i64)..] -> unit\nfn a31_put f target = Array.write 0 f target\n\
             def a31_copy_first :: ref [(unit -> i64)] -> ref mut [(unit -> i64)..] -> unit\nfn a31_copy_first source target = Array.write 0 source[0] target\n\
             def a31_rotate :: ref mut [(unit -> i64)..] -> unit\nfn a31_rotate arr =\n    let second = arr[1]\n    Array.write 0 second arr\n\
             def a31_apply :: own (ref mut [(unit -> i64)..] -> i64) -> ref mut [(unit -> i64)..] -> i64\nfn a31_apply g arr = g arr\n\
             def a31_read :: ref [(unit -> i64)] -> i64\nfn a31_read arr = arr[0] ()\n\
             let mut a = [\\() -> 1, \\() -> 2]\n\
             let b = [\\() -> 3]\n\
             a31_put (\\() -> 4) (ref mut a)\n\
             a31_copy_first (ref b) (ref mut a)\n\
             a31_rotate (ref mut a)\n\
             Array.set 1 (\\() -> 5) (ref mut a)\n\
             a31_apply (\\x -> x[0] ()) (ref mut a) + a31_read (ref b)",
        )
        .unwrap();
        let id = |name: &str| {
            module
                .functions
                .iter()
                .position(|function| function.name == name)
                .unwrap_or_else(|| panic!("{name}"))
        };
        let facts = call_facts(&module, false);
        let stores = |name: &str| facts.stores[id(name)].clone();
        let only = |entries: &[(usize, Part, usize)]| StoreFacts {
            stores: entries.iter().copied().collect(),
            ..StoreFacts::default()
        };
        assert_eq!(stores("a31_put"), only(&[(0, Part::Value, 1)]));
        assert_eq!(stores("a31_copy_first"), only(&[(0, Part::Contents, 1)]));
        assert_eq!(stores("a31_rotate"), StoreFacts::default());
        assert_eq!(stores("a31_read"), StoreFacts::default());
        assert_eq!(
            stores("a31_apply"),
            StoreFacts {
                calls: BTreeSet::from([HigherOrderCall {
                    callee: 0,
                    path: Vec::new(),
                    // `arr` is a reference itself, to an array of function values: a store
                    // may reach through it (`target`), and it holds no function value of a type
                    // that owns the cell that it writes (no such function value here). Its type
                    // is the parameter's, as the body sees it (`Source::ty`).
                    arguments: vec![Source {
                        parameters: BTreeSet::from([(1, Part::Value)]),
                        lent: true,
                        hides: false,
                        target: true,
                        ty: Some(module.functions[id("a31_apply")].parameters[1].ty.clone()),
                        contents: Some(BTreeSet::from([(1, Part::Contents)])),
                        ..Source::default()
                    }],
                }]),
                ..StoreFacts::default()
            }
        );
        // No function value of this program stores into what its environment reaches.
        assert!(facts.seeded);
        assert_eq!(
            (facts.sinks, facts.owned_sinks, facts.reference_sinks),
            (false, false, false)
        );
        // The instance of `Array.set` that the program calls, and `Array.write`'s generated
        // function, store their value into their view.
        let set: Vec<usize> = module
            .functions
            .iter()
            .enumerate()
            .filter(|(_, function)| {
                function.module.ends_with("Array")
                    && function.name.starts_with("set")
                    && function.parameters.len() == 3
                    && matches!(&function.parameters[1].ty, Type::Function(..))
            })
            .map(|(id, _)| id)
            .collect();
        assert!(
            !set.is_empty(),
            "the instance of Array.set: {:?}",
            module
                .functions
                .iter()
                .filter(|function| function.name.contains("set"))
                .map(|function| function.qualified_name())
                .collect::<Vec<_>>()
        );
        for set in set {
            assert_eq!(facts.stores[set], only(&[(1, Part::Value, 2)]));
        }
        let write = module
            .functions
            .iter()
            .position(|function| {
                function.module == "$builtin"
                    && matches!(&function.body.kind, E::Call(callee, _)
                        if matches!(&callee.kind, E::Function(crate::check::FunctionRef::Builtin(instance))
                            if instance.builtin == crate::check::Builtin::ArrayWrite)
                        && matches!(&function.parameters[1].ty, Type::Function(..)))
            })
            .expect("the generated function of Array.write");
        assert_eq!(facts.stores[write], only(&[(1, Part::Value, 2)]));
        let abstract_facts = call_facts(&module, true);
        assert!(abstract_facts.stores.iter().all(StoreFacts::is_empty));
    }

    #[test]
    fn dyn_slot_store_facts_follow_only_the_methods_vtable_slot() {
        let source = r#"
class Keeper<'a> {
    def keep :: ref 'a -> ref string -> ref mut [ref string..] -> unit
}
class Reader<'a> {
    def read :: ref 'a -> ref string -> ref mut [ref string..] -> unit
}
record Slot { at: i64 }
record Nothing { at: i64 }
instance Keeper<Slot> { fn keep k name table = Array.write k.at name table }
instance Reader<Nothing> { fn read _k _name _table = () }
def main :: unit -> i32 = \() ->
    let base = "base"
    let mut table = [ref base]
    let keeper: dyn Keeper = Dyn.of (Slot { at: 0 })
    Keeper.keep (ref keeper) (ref base) (ref mut table[0..])
    let reader: dyn Reader = Dyn.of (Nothing { at: 0 })
    Reader.read (ref reader) (ref base) (ref mut table[0..])
    0
"#;
        let module = crate::analyze(source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
        let facts = call_facts(&module, false);
        let dispatch_of = |name: &str| {
            module
                .functions
                .iter()
                .position(|function| {
                    matches!(function.body.kind, E::DynDispatch { .. })
                        && function.name.ends_with(&format!(".{name}"))
                })
                .unwrap_or_else(|| panic!("missing DynDispatch for {name}"))
        };
        let keep = dispatch_of("keep");
        let read = dispatch_of("read");
        assert!(!facts.stores[keep].top);
        assert_eq!(
            facts.stores[keep].stores,
            BTreeSet::from([(1, Part::Value, 2)])
        );
        assert!(!facts.stores[read].top);
        assert!(facts.stores[read].is_empty());

        let curried = r#"
class Keeper<'a> {
    def keep :: ref 'a -> ref string -> ref mut [ref string..] -> i64 -> unit
}
class Reader<'a> {
    def read :: ref 'a -> ref string -> ref mut [ref string..] -> i64 -> unit
}
record Slot { at: i64 }
record Nothing { at: i64 }
instance Keeper<Slot> {
    fn keep k name table =
        Array.write k.at name table
        \_level -> ()
}
instance Reader<Nothing> { fn read _k _name _table _level = () }
def main :: unit -> i32 = \() ->
    let base = "base"
    let mut table = [ref base]
    let mut other = [ref base]
    let keeper: dyn Keeper = Dyn.of (Slot { at: 0 })
    Keeper.keep (ref keeper) (ref base) (ref mut table[0..]) 1
    let reader: dyn Reader = Dyn.of (Nothing { at: 0 })
    Reader.read (ref reader) (ref base) (ref mut other[0..]) 1
    0
"#;
        let curried_mod =
            crate::analyze(curried).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
        let curried_facts = call_facts(&curried_mod, false);
        let curried_dispatch_of = |name: &str| {
            curried_mod
                .functions
                .iter()
                .position(|function| {
                    matches!(function.body.kind, E::DynDispatch { .. })
                        && function.name.ends_with(&format!(".{name}"))
                })
                .unwrap_or_else(|| panic!("missing DynDispatch for {name}"))
        };
        assert!(curried_facts.stores[curried_dispatch_of("keep")].top);
        assert!(!curried_facts.stores[curried_dispatch_of("read")].top);
        assert!(curried_facts.stores[curried_dispatch_of("read")].is_empty());
    }

    /// A31, review round 4 (findings 2, 5 and 6): the provenance scan looks at each expression
    /// once, so a chain of calls that pass their argument on costs one look per call, not twice
    /// as many at each level; the facts settle through the callers, so a chain of functions
    /// declared before their callees costs one scan of each body, not one pass over all of them
    /// per function of the chain; and a mutable parameter, which the body may assign, counts as
    /// fresh.
    #[test]
    fn the_owner_provenance_looks_at_each_expression_once_and_follows_the_callers() {
        let registry = "def make_registry :: unit -> ((unit -> i64) -> i64)\nfn make_registry _u =\n    let cell = Arc.new (Mutex.create [\\() -> 0])\n    \\f -> Mutex.with_lock (Arc.get (ref cell)) (\\slot -> { Array.write 0 f slot; 1 })\n";
        let index = |module: &CheckedModule, name: &str| {
            module
                .functions
                .iter()
                .position(|function| function.name == name)
                .unwrap()
        };
        let depth = 24;
        let mut nested = "reg".to_owned();
        for _ in 0..depth {
            nested = format!("pass ({nested})");
        }
        let source = format!(
            "{registry}def pass :: ((unit -> i64) -> i64) -> ((unit -> i64) -> i64)\nfn pass h = h\ndef run :: i64 -> i64\nfn run n =\n    let reg = make_registry ()\n    let h = {nested}\n    h (\\() -> n)\nrun 5"
        );
        let module = crate::analyze(&source).unwrap();
        let facts = owner_facts(&module);
        assert!(facts[index(&module, "make_registry")].fresh);
        assert_eq!(
            facts[index(&module, "pass")],
            Own {
                values: BTreeSet::from([0]),
                ..Own::default()
            }
        );
        let run = &module.functions[index(&module, "run")];
        let parameters = run
            .parameters
            .iter()
            .enumerate()
            .map(|(index, parameter)| (parameter.id, index));
        let mut scan = OwnerScan::new(&module, &facts, parameters);
        scan.own(&run.body);
        assert!(scan.visits <= 3 * depth + 16, "{} looks", scan.visits);
        let h = scan
            .env
            .iter()
            .find(|(_, (own, _))| own.fresh)
            .map(|(id, _)| *id);
        assert!(h.is_some(), "the copies of the registry are fresh");

        let chain = 120;
        let mut source = registry.to_owned();
        for at in 1..chain {
            source.push_str(&format!(
                "def f{at} :: unit -> ((unit -> i64) -> i64)\nfn f{at} u = f{} u\n",
                at + 1
            ));
        }
        source.push_str(&format!(
            "def f{chain} :: unit -> ((unit -> i64) -> i64)\nfn f{chain} u = make_registry u\nlet h = f1 ()\nh (\\() -> 1)"
        ));
        let module = crate::analyze(&source).unwrap();
        let (facts, scans) = owner_facts_counted(&module);
        assert!(facts[index(&module, "f1")].fresh);
        assert!(
            scans <= 3 * module.functions.len(),
            "{scans} scans of {} functions",
            module.functions.len()
        );

        for (source, name) in [
            (
                "def renew :: ((unit -> i64) -> i64) -> ((unit -> i64) -> i64)\nfn renew mut a = { a = make_registry (); a }\nrenew (\\_f -> 1) (\\() -> 1)",
                "renew",
            ),
            (
                "def pick :: ((unit -> i64) -> i64) -> ((unit -> i64) -> i64) -> ((unit -> i64) -> i64)\nfn pick mut a b = { a = b; a }\npick (\\_f -> 1) (make_registry ()) (\\() -> 1)",
                "pick",
            ),
        ] {
            let module = crate::analyze(&format!("{registry}{source}")).unwrap();
            assert!(owner_facts(&module)[index(&module, name)].fresh, "{source}");
        }
    }

    /// A31, after review round 9: a function that keeps a shared borrow of a part of what its
    /// `ref mut` parameter points at in that same value records the entry in `shared_some` (and,
    /// in the safe order of the parts, in `ordered`), and the module's `self_borrow_types` holds
    /// the parameter's target type with whether every such entry is ordered; a function that
    /// stores nothing of the kind adds nothing.
    #[test]
    fn shared_self_borrows_through_exclusive_references_are_facts_of_the_module() {
        let holder = "record Holder { cell: Mutex<[unit -> i64]> }\ninstance Drop<Holder> {\n    fn drop h = do! IO.puts (str (Mutex.with_lock (ref h.cell) (\\b -> b[0] ())))\n}\n";
        let target = "def target :: ref mut Pair -> i64\nfn target p = { let t = ref p.s; Mutex.with_lock (ref p.h.cell) (\\b -> Array.write 0 (\\() -> String.len t) b); 0 }\ndef plain :: ref mut Pair -> i64\nfn plain p = String.len (ref p.s)\n";
        // No call: the facts are those of the bodies, whichever order the program checks.
        let run = "0";
        for (pair, ordered) in [
            ("record Pair { s: string, h: Holder }\n", false),
            ("record Pair { h: Holder, s: string }\n", true),
        ] {
            let source = format!("{holder}{pair}{target}{run}");
            let module = crate::analyze(&source)
                .unwrap_or_else(|error| panic!("{source}\n{}", error.message));
            let facts = call_facts(&module, false);
            let id = |name: &str| {
                module
                    .functions
                    .iter()
                    .position(|function| function.name == name)
                    .unwrap_or_else(|| panic!("{name}"))
            };
            let stores = &facts.stores[id("target")];
            let entry = (0, Part::Value, 0);
            assert!(stores.shared_some.contains(&entry), "{stores:?}");
            assert_eq!(stores.ordered.contains(&entry), ordered, "{stores:?}");
            assert_eq!(facts.stores[id("plain")].shared_some, BTreeSet::new());
            let Type::Reference(pair_type, true) = &module.functions[id("target")].parameters[0].ty
            else {
                panic!("target takes a ref mut Pair");
            };
            assert_eq!(
                facts.self_borrow_types,
                BTreeMap::from([((**pair_type).clone(), ordered)])
            );
            assert!(!facts.self_borrow_any);
        }
    }

    /// A31, review round 7 (finding 9): the parameter that a local bound by nested OR patterns is
    /// part of is found with one look at each local, not one for each way through the
    /// alternatives (their number to the power of the depth), and the answer is the one that the
    /// walk without the memo gives.
    #[test]
    fn the_parameter_path_looks_at_each_local_once() {
        let cases = 12;
        let levels = 3;
        let alternatives = |var: &str| -> String {
            (0..cases)
                .map(|i| format!("C{i} {var}"))
                .collect::<Vec<_>>()
                .join(" | ")
        };
        let names = ["p", "v0", "v1", "v2"];
        let mut body =
            "(match v2 with | Leaf use -> use (\\() -> 1) + use (\\() -> 2) | _ -> 0)".to_owned();
        for level in (0..levels).rev() {
            body = format!(
                "(match {} with | {} -> {body} | Leaf _ -> 0)",
                names[level],
                alternatives(names[level + 1])
            );
        }
        // A function that writes in place, so that the module has store facts at all.
        let mut source = "def keep :: own (unit -> i64) -> ref mut [(unit -> i64)..] -> unit\nfn keep f slot = Array.write 0 f slot\nunion U =\n".to_owned();
        for i in 0..cases {
            source.push_str(&format!("    | C{i} of U\n"));
        }
        source.push_str(&format!(
            "    | Leaf of ((unit -> i64) -> i64)\ndef go :: own U -> i64\nfn go p =\n    {body}\nlet mut arr = [\\() -> 0]\nkeep (\\() -> 1) (ref mut arr)\ngo (C0 (C1 (C2 (Leaf (\\f -> f ()))))) + arr[0] ()"
        ));
        let module = crate::analyze(&source).unwrap();
        let facts = call_facts(&module, false);
        let id = module
            .functions
            .iter()
            .position(|function| function.name == "go")
            .unwrap();
        let function = &module.functions[id];
        let mut recovered = Vec::new();
        let checker = start_checker(
            &module,
            function.parameters.iter(),
            &function.body,
            &[],
            false,
            &facts,
            function.is_once,
            false,
            facts.contract(&module, id),
            &mut recovered,
            None,
            None,
        );
        let local = checker
            .declarations
            .values()
            .find(|local| local.name == "use")
            .copied()
            .expect("the pattern local");
        let expression = TypedExpr {
            kind: E::Local(local.id),
            ty: local.ty.clone(),
            span: local.span,
        };
        assert_eq!(
            checker.parameter_path(&expression, 0),
            Some((0, vec![PAYLOAD; levels + 1]))
        );
        let steps = checker.parameter_path_steps.get();
        assert!(
            steps <= 4 * (cases + 1) * (levels + 2),
            "{steps} steps for {cases} cases and {levels} levels"
        );
        // Asked again, and from a depth that leaves the walk no room, the kept answers agree with
        // the limit.
        assert_eq!(
            checker.parameter_path(&expression, 0),
            Some((0, vec![PAYLOAD; levels + 1]))
        );
        assert_eq!(
            checker.parameter_path(&expression, STORE_SUBSTITUTION_DEPTH),
            None
        );
    }

    /// A31, review round 5 (finding 2): the answers of the provenance scan of a check are kept by
    /// the address of the expression, and the check also asks about expressions that it makes for
    /// a moment (`Checker::capture_loans`): the next one may take the address of the last. The
    /// scan keeps only the answers for the expressions of its body (`OwnerScan::lasting_in`), so
    /// the second question about one place in memory, now holding the registry, is not answered
    /// with what the first found for a capture-less lambda.
    #[test]
    fn the_owner_provenance_forgets_the_expressions_made_for_a_moment() {
        let source = "def make_registry :: unit -> ((unit -> i64) -> i64)\nfn make_registry _u =\n    let cell = Arc.new (Mutex.create [\\() -> 0])\n    \\f -> Mutex.with_lock (Arc.get (ref cell)) (\\slot -> { Array.write 0 f slot; 1 })\ndef run :: i64 -> i64\nfn run n =\n    let reg = make_registry ()\n    let plain = \\(f: unit -> i64) -> f () + n\n    plain (\\() -> 1) + reg (\\() -> 2)\nrun 5";
        let module = crate::analyze(source).unwrap();
        let facts = owner_facts(&module);
        let run = module
            .functions
            .iter()
            .find(|function| function.name == "run")
            .unwrap();
        let mut locals = BTreeMap::new();
        let mut pending = vec![&run.body];
        while let Some(expression) = pending.pop() {
            if let E::Block { bindings, .. } = &expression.kind {
                for (local, _) in bindings {
                    locals.insert(local.name.clone(), local.clone());
                }
            }
            pending.extend(expression.children());
        }
        let (plain, reg) = (&locals["plain"], &locals["reg"]);
        let parameters = run
            .parameters
            .iter()
            .enumerate()
            .map(|(index, parameter)| (parameter.id, index));
        let mut scan = OwnerScan::new(&module, &facts, parameters).lasting_in(&run.body);
        scan.walk(&run.body);
        let mut moment = TypedExpr {
            kind: E::Local(plain.id),
            ty: plain.ty.clone(),
            span: run.body.span,
        };
        assert!(scan.query(&moment).is_none(), "a capture-less lambda");
        moment.kind = E::Local(reg.id);
        moment.ty = reg.ty.clone();
        assert!(
            scan.query(&moment).fresh,
            "the registry at the same address"
        );
        // The expressions of the body keep their answers; the others are forgotten.
        let body = std::ptr::from_ref(&run.body) as usize;
        assert!(!scan.memo.contains_key(&body));
        scan.query(&run.body);
        assert!(scan.memo.contains_key(&body));
        assert!(scan.scratch.is_empty());
    }

    /// A31, review round 5 (finding 1): the types of the owners and of the sinks are closed under
    /// the holders (`HolderReach`) by looking at a holder again only when a type that its held
    /// function values give after some arguments joins the set. A chain of closures that each
    /// capture the one before at a longer curried type (`\(u: i64) -> h`) joined one type per pass
    /// over all the holders, with a copy and a comparison of every suffix of every held type in
    /// each pass. The closure agrees with those passes (`owned_suffix`) on holders of curried and
    /// flattened types, tuples, arrays, references, dyn values and `Owned.Function`s.
    #[test]
    fn closing_the_types_under_the_holders_follows_the_types_that_join() {
        let depth = 100;
        let mut source = "def make_registry :: unit -> ((unit -> i64) -> i64)\nfn make_registry _u =\n    let cell = Arc.new (Mutex.create [\\() -> 0])\n    \\f -> Mutex.with_lock (Arc.get (ref cell)) (\\slot -> { let old = slot[0]; Array.write 0 f slot; old () })\ndef run :: i64 -> i64\nfn run n =\n    let h0 = make_registry ()\n".to_owned();
        for at in 1..=depth {
            source.push_str(&format!("    let h{at} = \\(u{at}: i64) -> h{}\n", at - 1));
        }
        source.push_str("    h0 (\\() -> n)\nrun 5");
        let module = crate::analyze(&source).unwrap();
        let facts = call_facts(&module, false);
        assert!(facts.owned_sinks);
        let run = module
            .functions
            .iter()
            .find(|function| function.name == "run")
            .unwrap();
        let mut closures = 0;
        let mut pending = vec![&run.body];
        while let Some(expression) = pending.pop() {
            // The closures of the chain, not the thunk `\() -> n` that `h0` gets.
            if let (E::Closure(..), Type::Function(parameters, _)) =
                (&expression.kind, &expression.ty)
                && parameters.types.first() != Some(&Type::Unit)
            {
                closures += 1;
                assert!(
                    facts.owned_types.contains(&sink_type(&expression.ty)),
                    "{:?}",
                    expression.ty
                );
            }
            pending.extend(expression.children());
        }
        assert_eq!(closures, depth);

        let types = module.types();
        let int = Type::Integer(64, true);
        let function = |parameters: Vec<Type>, result: Type| {
            Type::Function(
                std::sync::Arc::new(crate::check::FunctionParameters {
                    types: parameters,
                    conventions: Box::default(),
                    pure: false,
                }),
                std::sync::Arc::new(result),
            )
        };
        let thunk = function(vec![Type::Unit], int.clone());
        // A chain of holders, listed from the last: each holds the one before.
        let mut chain = vec![function(vec![thunk.clone()], int.clone())];
        for _ in 0..depth {
            let last = chain.last().unwrap().clone();
            chain.push(function(vec![int.clone()], last));
        }
        let holders: Vec<(Type, Vec<Type>)> = (1..chain.len())
            .rev()
            .map(|at| (sink_type(&chain[at]), vec![chain[at - 1].clone()]))
            .collect();
        let reach = HolderReach::new(&holders, &types);
        // The held types are suffixes of one another: one path of the trie, a node for each
        // parameter, rather than a copy of every suffix of every held type.
        assert_eq!(reach.trie.nodes.len(), chain.len());
        let entries: usize = reach.watchers.values().map(Vec::len).sum();
        let mut set = BTreeSet::from([sink_type(&chain[0])]);
        let looks = reach.close(&holders, &mut set);
        assert_eq!(set.len(), chain.len());
        assert!(
            looks <= entries + reach.owned.len() + reach.dynamic.len(),
            "{looks} looks at {entries} entries"
        );

        // The passes of the closure before, as the reference.
        let passes = |holders: &[(Type, Vec<Type>)], set: &mut BTreeSet<Type>| loop {
            let dynamic = set.iter().any(|ty| matches!(ty, Type::Dyn(_)));
            let mut grew = false;
            for (ty, held) in holders {
                if set.contains(ty) {
                    continue;
                }
                let reaches = held.iter().any(|value| {
                    types.reaches(value, |part| match part {
                        Type::Function(..) => owned_suffix(part, usize::MAX, set),
                        Type::Dyn(_) => dynamic,
                        _ => part.is_owned_function(&types),
                    })
                });
                if reaches {
                    set.insert(ty.clone());
                    grew = true;
                }
            }
            if !grew {
                break;
            }
        };
        let owned_function = types
            .records
            .iter()
            .position(|record| record.name == "Owned.Function")
            .map(|id| Type::Record(id, Box::new([Type::Unit, int.clone()])));
        let dynamic = Type::Dyn(Box::new(crate::check::DynType {
            classes: Box::new([Box::from("Show")]),
            copy: false,
            send: false,
            borrowed: false,
        }));
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = |bound: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            usize::try_from(seed % bound as u64).unwrap()
        };
        let atoms = [int.clone(), Type::Unit, Type::Bool, Type::String];
        let mut functions: Vec<Type> = Vec::new();
        for _ in 0..40 {
            let count = 1 + next(3);
            let parameters = (0..count)
                .map(|_| match next(4) {
                    0 if !functions.is_empty() => functions[next(functions.len())].clone(),
                    1 => Type::Reference(Box::new(atoms[next(atoms.len())].clone()), false),
                    _ => atoms[next(atoms.len())].clone(),
                })
                .collect();
            let result = match next(4) {
                0 if !functions.is_empty() => functions[next(functions.len())].clone(),
                1 => dynamic.clone(),
                _ => atoms[next(atoms.len())].clone(),
            };
            functions.push(function(parameters, result));
        }
        let (mut grew, mut stayed) = (0, 0);
        for round in 0..200 {
            let held = |next: &mut dyn FnMut(usize) -> usize| {
                let one = functions[next(functions.len())].clone();
                match next(7) {
                    0 => Type::Tuple(vec![int.clone(), one]),
                    1 => Type::Array(Box::new(one)),
                    2 => Type::Reference(Box::new(one), false),
                    3 => dynamic.clone(),
                    4 => owned_function.clone().unwrap_or(one),
                    _ => one,
                }
            };
            let holders: Vec<(Type, Vec<Type>)> = (0..1 + next(12))
                .map(|_| {
                    let ty = sink_type(&functions[next(functions.len())]);
                    let held = (0..1 + next(2)).map(|_| held(&mut next)).collect();
                    (ty, held)
                })
                .collect();
            let mut start = BTreeSet::new();
            for _ in 0..next(3) {
                let chosen = sink_type(&functions[next(functions.len())]);
                // A suffix of a chosen type, or a result.
                let chosen = match (&chosen, next(3)) {
                    (Type::Function(parameters, result), 0) if parameters.types.len() > 1 => {
                        function(parameters.types[1..].to_vec(), (**result).clone())
                    }
                    (Type::Function(_, result), 1) => (**result).clone(),
                    _ => chosen,
                };
                start.insert(chosen);
            }
            let reach = HolderReach::new(&holders, &types);
            let known = start.len();
            let (mut closed, mut expected) = (start.clone(), start);
            reach.close(&holders, &mut closed);
            passes(&holders, &mut expected);
            assert_eq!(closed, expected, "round {round}: {holders:?}");
            grew += usize::from(expected.len() > known);
            stayed += usize::from(holders.iter().any(|(ty, _)| !expected.contains(ty)));
        }
        // Both outcomes occur often enough for the comparison to mean something.
        assert!(
            grew >= 20 && stayed >= 20,
            "{grew} grew, {stayed} left holders out"
        );
    }

    #[test]
    fn gd62_list_move_and_mutual_facts_stay_settled_without_failed_flags() {
        let pick_src = "\
def pick :: own [|string|] -> ref string -> ref mut [ref string..] -> string = \\words tag slot ->
    Array.write 0 tag slot
    match words with
    | first :: _ -> first
    | [||] -> \"none\"
def main :: unit -> i32 = \\() ->
    let base = \"base\"
    let tag = String.repeat 8 (ref \"TAG-\")
    let mut slot = [ref base]
    let _ = pick [|\"one\", \"two\"|] (ref tag) (ref mut slot[0..])
    0
";
        let module = crate::analyze_with_edition(pick_src, crate::syntax::Edition::E2028).unwrap();
        let facts = call_facts(&module, false);
        let pick = module
            .functions
            .iter()
            .position(|f| f.name == "pick")
            .unwrap();
        assert!(
            facts.failed.iter().all(|&f| !f),
            "pick failed: {:?}",
            facts.failed
        );
        assert!(!facts.stores[pick].top);
        assert_eq!(
            facts.stores[pick].stores,
            BTreeSet::from([(1, Part::Value, 2)]),
            "{:?}",
            facts.stores[pick]
        );

        let pop_first = "\
def len :: Maybe<ref string> -> i64 = \\m ->
    match m with
    | Some s -> s.length
    | None -> 0
def rec pop :: bool -> ref mut Vec<ref string> -> Maybe<ref string> = \\refill stack ->
    if refill then
        let word = \"word\"
        let mut seen = [ref word]
        keep (ref word) (ref mut seen[0..]) stack
    Vec.pop_mut stack
and keep :: ref string -> ref mut [ref string..] -> ref mut Vec<ref string> -> unit = \\name slot stack ->
    let a = pop false stack
    let b = pop false stack
    if len a + len b < name.length then Array.write 0 name slot
def main :: unit -> i32 = \\() ->
    let base = \"base\"
    let tag = String.repeat 8 (ref \"TAG-\")
    let mut slot = [ref base]
    let mut stack: Vec<ref string> = Vec.empty()
    keep (ref tag) (ref mut slot[0..]) (ref mut stack)
    0
";
        let keep_first = "\
def len :: Maybe<ref string> -> i64 = \\m ->
    match m with
    | Some s -> s.length
    | None -> 0
def rec keep :: ref string -> ref mut [ref string..] -> ref mut Vec<ref string> -> unit = \\name slot stack ->
    let a = pop false stack
    let b = pop false stack
    if len a + len b < name.length then Array.write 0 name slot
and pop :: bool -> ref mut Vec<ref string> -> Maybe<ref string> = \\refill stack ->
    if refill then
        let word = \"word\"
        let mut seen = [ref word]
        keep (ref word) (ref mut seen[0..]) stack
    Vec.pop_mut stack
def main :: unit -> i32 = \\() ->
    let base = \"base\"
    let tag = String.repeat 8 (ref \"TAG-\")
    let mut slot = [ref base]
    let mut stack: Vec<ref string> = Vec.empty()
    keep (ref tag) (ref mut slot[0..]) (ref mut stack)
    0
";
        for src in [pop_first, keep_first] {
            let module = crate::analyze_with_edition(src, crate::syntax::Edition::E2028).unwrap();
            let facts = call_facts(&module, false);
            let keep = module
                .functions
                .iter()
                .position(|f| f.name == "keep")
                .unwrap();
            assert!(
                facts.failed.iter().all(|&f| !f),
                "keep failed: {:?}",
                facts.failed
            );
            assert!(!facts.stores[keep].top);
            assert_eq!(
                facts.stores[keep].stores,
                BTreeSet::from([(0, Part::Value, 1)]),
                "{:?}",
                facts.stores[keep]
            );
        }
    }

    #[test]
    fn gd63_recursive_route_share_returns_stays_none_in_both_orders() {
        let forward_first = "\
record Hub { on: Mutex<[unit -> i64]> }
def fire :: ref Rc<Hub> -> i64 = \\hub -> Mutex.with_lock (ref (Rc.get hub).on) (\\on -> on[0] ())
def rec forward :: ref Rc<Hub> -> i64 -> Rc<Hub> = \\hub depth ->
    if depth > 3 then route hub 0 else Rc.new (Hub { on: Mutex.create [\\() -> 1 + fire hub] })
and route :: ref Rc<Hub> -> i64 -> Rc<Hub> = \\hub depth ->
    if depth == 0 then Rc.share hub else forward hub depth
def main :: unit -> i32 = \\() ->
    let inner = Rc.new (Hub { on: Mutex.create [\\() -> 40] })
    let mut hubs = [Rc.new (Hub { on: Mutex.create [\\() -> 0] })]
    Array.write 0 (route (ref inner) 1) (ref mut hubs[0..])
    0
";
        let route_first = "\
record Hub { on: Mutex<[unit -> i64]> }
def fire :: ref Rc<Hub> -> i64 = \\hub -> Mutex.with_lock (ref (Rc.get hub).on) (\\on -> on[0] ())
def rec route :: ref Rc<Hub> -> i64 -> Rc<Hub> = \\hub depth ->
    if depth == 0 then Rc.share hub else forward hub depth
and forward :: ref Rc<Hub> -> i64 -> Rc<Hub> = \\hub depth ->
    if depth > 3 then route hub 0 else Rc.new (Hub { on: Mutex.create [\\() -> 1 + fire hub] })
def main :: unit -> i32 = \\() ->
    let inner = Rc.new (Hub { on: Mutex.create [\\() -> 40] })
    let mut hubs = [Rc.new (Hub { on: Mutex.create [\\() -> 0] })]
    Array.write 0 (route (ref inner) 1) (ref mut hubs[0..])
    0
";
        for src in [forward_first, route_first] {
            let module = crate::analyze_with_edition(src, crate::syntax::Edition::E2028).unwrap();
            let facts = call_facts(&module, false);
            let route = module
                .functions
                .iter()
                .position(|f| f.name == "route")
                .unwrap();
            assert_eq!(facts.share_returns[route], None, "{src}");
            assert_eq!(facts.direct_share_returns[route], None, "{src}");
        }
    }
}
