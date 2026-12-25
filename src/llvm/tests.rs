use super::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analyze;

    #[test]
    fn common_header_declarations_change_only_with_their_version() {
        // Headers of one version skip each other's copy of the block, so its text is a contract:
        // a change to it raises `COMMON_DECLARATIONS_VERSION` and then updates this hash.
        let mut hash = crate::cache::Sha256::new();
        hash.update(host_abi::common_declarations().as_bytes());
        assert_eq!(
            (host_abi::COMMON_DECLARATIONS_VERSION, hash.hex()),
            (
                1,
                String::from("f59c00550f4ae1620c1e4071a9e0f92c09e80c68e7149d4ba5dbdcbff56809c2")
            ),
            "the common declarations of the C header changed: raise COMMON_DECLARATIONS_VERSION"
        );
    }

    #[test]
    fn allocation_stats_declaration_changes_only_with_its_guard() {
        // The headers of two `--allocator counting` libraries skip each other's copy of the struct
        // by its guard alone, so its text is a contract too: a new shape renames the guard (the
        // two shapes then clash instead of one library reading the other's layout) and updates this.
        let text = host_abi::ALLOCATION_STATS_PROTOTYPE;
        let start = text.find("#ifndef ").unwrap();
        let end = start + text[start..].find("#endif\n").unwrap();
        let mut hash = crate::cache::Sha256::new();
        hash.update(&text.as_bytes()[start..end]);
        assert_eq!(
            hash.hex(),
            "f387c925f041a7d096eeba0f45f8bb7877675a7bc1ef494c23b938ae934daf02",
            "tsuzuri_allocation_stats changed: rename TSUZURI_ALLOCATION_STATS_DEFINED"
        );
    }

    #[test]
    fn net_imports_name_only_the_declared_primitives() {
        let ir = "declare i64 @tsuzuri_net_open(ptr, i32, i64, i64, i64, i64)\n\
                  declare void @tsuzuri_net_unwatch(i64)\n\
                  declare i64 @other(i64)\n\
                  define i64 @tsuzuri_net_open_like() {\n  call i64 @tsuzuri_net_open(ptr null, i32 0, i64 0, i64 0, i64 0, i64 0)\n}\n";
        let lowered = with_net_imports(ir);
        assert!(lowered.contains(
            "declare i64 @tsuzuri_net_open(ptr, i32, i64, i64, i64, i64) \"wasm-import-module\"=\"tsuzuri_net\" \"wasm-import-name\"=\"open\"\n"
        ));
        assert!(lowered.contains(
            "declare void @tsuzuri_net_unwatch(i64) \"wasm-import-module\"=\"tsuzuri_net\" \"wasm-import-name\"=\"unwatch\"\n"
        ));
        // Calls, definitions, and other declarations stay as they are.
        assert!(lowered.contains("declare i64 @other(i64)\n"));
        assert!(lowered.contains(
            "define i64 @tsuzuri_net_open_like() {\n  call i64 @tsuzuri_net_open(ptr null"
        ));
        assert_eq!(lowered.matches("wasm-import-module").count(), 2);
        assert_eq!(with_net_imports("no declarations\n"), "no declarations\n");
    }

    /// Workers 1 and 12 are called once, 2 twice, 3 only by itself and 4 by itself and by another
    /// function; 1 and 12 differ only in their last digit.
    const CLOSURE_FUNCTIONS: &str = "\
define internal i64 @tz.fn.$lambda.1(i64 %arg0) nounwind memory(none) alwaysinline {\nentry:\n  ret i64 %arg0\n}\n\n\
define internal i64 @tz.apply.$lambda.1.0(i64 %argument, ptr %env, i1 %borrow) nounwind alwaysinline {\nentry:\n  %v = call i64 @tz.fn.$lambda.1(i64 %argument)\n  ret i64 %v\n}\n\n\
define internal i64 @tz.fn.$lambda.2(i64 %arg0) nounwind alwaysinline {\nentry:\n  ret i64 %arg0\n}\n\n\
define internal i64 @tz.apply.$lambda.2.0(i64 %argument, ptr %env, i1 %borrow) nounwind alwaysinline {\nentry:\n  %v = call i64 @tz.fn.$lambda.2(i64 %argument)\n  ret i64 %v\n}\n\n\
define internal i64 @tz.fn.$lambda.3(i64 %arg0) nounwind alwaysinline {\nentry:\n  %v = call i64 @tz.fn.$lambda.3(i64 %arg0)\n  ret i64 %v\n}\n\n\
define internal i64 @tz.fn.$lambda.4(i64 %arg0) nounwind alwaysinline {\nentry:\n  %v = call i64 @tz.fn.$lambda.4(i64 %arg0)\n  ret i64 %v\n}\n\n\
define internal i64 @tz.fn.$lambda.12(i64 %arg0) nounwind alwaysinline {\nentry:\n  ret i64 %arg0\n}\n\n\
define internal i64 @tz.apply.$lambda.12.0(i64 %argument, ptr %env, i1 %borrow) nounwind alwaysinline {\nentry:\n  %v = call i64 @tz.fn.$lambda.12(i64 %argument)\n  ret i64 %v\n}\n\n\
define internal i64 @tz.fn.Main.named(i64 %arg0) nounwind alwaysinline {\nentry:\n  ret i64 %arg0\n}\n\n\
define i64 @tz_user(i64 %x) {\nentry:\n  %a = call i64 @tz.fn.$lambda.1(i64 %x)\n  %b = call i64 @tz.fn.$lambda.2(i64 %a)\n  %c = call i64 @tz.fn.$lambda.2(i64 %b)\n  %d = call i64 @tz.fn.$lambda.12(i64 %c)\n  %e = call i64 @tz.fn.$lambda.4(i64 %d)\n  ret i64 %e\n}\n";

    #[test]
    fn a_lambda_worker_named_by_several_calls_is_not_forced_inline() {
        let limited = limit_worker_inlining(CLOSURE_FUNCTIONS.to_owned());
        let inlined = |ir: &str| {
            ir.lines()
                .filter(|line| line.starts_with("define ") && line.contains(" alwaysinline"))
                .map(|line| line.split('(').next().unwrap().rsplit(' ').next().unwrap())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            inlined(&limited),
            [
                "@tz.fn.$lambda.1",
                "@tz.apply.$lambda.1.0",
                "@tz.apply.$lambda.2.0",
                "@tz.fn.$lambda.3",
                "@tz.fn.$lambda.12",
                "@tz.apply.$lambda.12.0",
                "@tz.fn.Main.named",
            ]
        );
        // Only the attribute of the two workers goes: the rest of the text is the same.
        assert_eq!(
            limited,
            CLOSURE_FUNCTIONS
                .replacen(
                    "@tz.fn.$lambda.2(i64 %arg0) nounwind alwaysinline",
                    "@tz.fn.$lambda.2(i64 %arg0) nounwind",
                    1
                )
                .replacen(
                    "@tz.fn.$lambda.4(i64 %arg0) nounwind alwaysinline",
                    "@tz.fn.$lambda.4(i64 %arg0) nounwind",
                    1
                )
        );
        assert_eq!(limit_worker_inlining(limited.clone()), limited);
        let plain =
            "define internal i64 @tz.fn.Main.f(i64 %x) nounwind {\nentry:\n  ret i64 %x\n}\n";
        assert_eq!(limit_worker_inlining(plain.to_owned()), plain);
        // The adapter of lambda 10 is not an adapter of lambda 1.
        let other = "define internal i64 @tz.fn.$lambda.1(i64 %x) nounwind alwaysinline {\nentry:\n  ret i64 %x\n}\n\n\
define internal i64 @tz.apply.$lambda.10.0(i64 %a, ptr %env, i1 %borrow) nounwind {\nentry:\n  %v = call i64 @tz.fn.$lambda.1(i64 %a)\n  ret i64 %v\n}\n\n\
define i64 @tz_user(i64 %x) {\nentry:\n  %v = call i64 @tz.fn.$lambda.1(i64 %x)\n  ret i64 %v\n}\n";
        assert!(!limit_worker_inlining(other.to_owned()).contains(" alwaysinline"));
    }

    #[test]
    fn closure_inlining_is_removed_from_adapters_and_lambda_workers_only() {
        let stripped = without_closure_inlining(CLOSURE_FUNCTIONS.to_owned());
        for line in stripped.lines().filter(|line| {
            line.starts_with("define ")
                && (line.contains("@tz.apply.") || line.contains("@tz.fn.$lambda."))
        }) {
            assert!(!line.contains(" alwaysinline"), "{line}");
        }
        assert_eq!(stripped.matches(" alwaysinline").count(), 1);
        assert!(stripped.contains("@tz.fn.Main.named(i64 %arg0) nounwind alwaysinline {"));
        assert_eq!(
            stripped.len() + 8 * " alwaysinline".len(),
            CLOSURE_FUNCTIONS.len()
        );
        assert_eq!(without_closure_inlining(stripped.clone()), stripped);
    }

    #[test]
    fn single_thread_public_allocator_removes_trap_hooks_and_is_idempotent() {
        let prefix = "define i32 @main() {\nentry:\n  ret i32 0\n}\n";
        let mut ir = format!("{prefix}{}", host_abi::native_allocator());
        let mut syms = crate::runtime_cache::RuntimeSymbols::collect(&ir);
        assert!(syms.contains("tsuzuri_trap_hooks"));
        assert!(syms.contains("tz.abi.alloc"));
        assert!(syms.contains("tz.abi.free"));
        assert!(syms.contains("tz.abi.take"));
        single_thread_public_allocator_in_place(&mut ir, Some(&mut syms));
        let expected = format!("{prefix}{}", host_abi::allocator());
        assert_eq!(ir, expected);
        assert!(!syms.contains("tsuzuri_trap_hooks"));
        assert!(!syms.contains("tz.abi.alloc"));
        assert!(!syms.contains("tz.abi.free"));
        assert!(syms.contains("tz.abi.take"));
        assert!(syms.contains("tsuzuri_alloc"));
        assert!(syms.contains("tsuzuri_free"));
        assert_eq!(syms, crate::runtime_cache::RuntimeSymbols::collect(&ir));

        // Idempotent when called a second time.
        let again = ir.clone();
        single_thread_public_allocator_in_place(&mut ir, Some(&mut syms));
        assert_eq!(ir, again);

        // Also handles `--trap-info` IR where `with_frame_pointers` annotated every `define`.
        let mut fp_ir =
            traps::with_frame_pointers(&format!("{prefix}{}", host_abi::native_allocator()));
        let mut fp_syms = crate::runtime_cache::RuntimeSymbols::collect(&fp_ir);
        single_thread_public_allocator_in_place(&mut fp_ir, Some(&mut fp_syms));
        assert_eq!(
            fp_ir,
            traps::with_frame_pointers(&format!("{prefix}{}", host_abi::allocator()))
        );
        assert_eq!(
            fp_syms,
            crate::runtime_cache::RuntimeSymbols::collect(&fp_ir)
        );

        // Leaves non-matching IR untouched.
        let custom = "@tsuzuri_trap_hooks = weak hidden global [5 x ptr] zeroinitializer, align 8\n\
                      define weak ptr @tsuzuri_alloc(i64 %size) nounwind {\nentry:\n  ret ptr null\n}\n";
        let mut untouched = custom.to_owned();
        let mut untouched_syms = crate::runtime_cache::RuntimeSymbols::collect(&untouched);
        single_thread_public_allocator_in_place(&mut untouched, Some(&mut untouched_syms));
        assert_eq!(untouched, custom);
        assert!(untouched_syms.contains("tsuzuri_trap_hooks"));
    }

    /// `without_always_inline` as it was first written: it looked at every line.
    fn without_always_inline_line_by_line(
        ir: &str,
        mut strip: impl FnMut(&str) -> bool,
    ) -> Option<String> {
        let mut offsets = Vec::new();
        let mut start = 0;
        for line in ir.split_inclusive('\n') {
            if line.starts_with("define ")
                && let Some(position) = line.find(ALWAYS_INLINE)
                && traps::callable(line, true).is_some_and(|call| strip(call.name))
            {
                offsets.push(start + position);
            }
            start += line.len();
        }
        if offsets.is_empty() {
            return None;
        }
        let mut output = String::with_capacity(ir.len());
        let mut copied = 0;
        for offset in offsets {
            output.push_str(&ir[copied..offset]);
            copied = offset + ALWAYS_INLINE.len();
        }
        output.push_str(&ir[copied..]);
        Some(output)
    }

    /// `limit_worker_inlining` as it was first written: it looked at every line and searched it for
    /// the worker.
    fn limit_worker_inlining_line_by_line(ir: String) -> String {
        if !ir.contains(WORKER) {
            return ir;
        }
        let mut references = BTreeMap::<&str, usize>::new();
        let mut owner = "";
        for line in ir.lines() {
            if line.starts_with("define ") {
                owner = traps::callable(line, true).map_or("", |call| call.name);
                continue;
            }
            for (start, _) in line.match_indices(WORKER) {
                let digits = line[start + WORKER.len()..]
                    .bytes()
                    .take_while(u8::is_ascii_digit)
                    .count();
                let worker = &line[start..start + WORKER.len() + digits];
                let own_adapter = owner
                    .strip_prefix("@tz.apply.$lambda.")
                    .and_then(|rest| rest.strip_prefix(&worker[WORKER.len()..]))
                    .is_some_and(|rest| rest.starts_with('.'));
                if !own_adapter {
                    *references.entry(worker).or_default() += 1;
                }
            }
        }
        without_always_inline_line_by_line(&ir, |symbol| {
            references.get(symbol).is_some_and(|&count| count > 1)
        })
        .unwrap_or(ir)
    }

    #[test]
    fn the_search_of_the_text_for_workers_finds_what_a_pass_over_the_lines_finds() {
        // The only `$` of the symbol is at the offset that the search subtracts.
        assert_eq!(WORKER.matches('$').count(), 1);
        assert_eq!(WORKER.find('$'), Some(WORKER_DOLLAR));
        for text in [
            CLOSURE_FUNCTIONS,
            "",
            "define i64 @tz.fn.$lambda.1() alwaysinline {\n}\n",
            // Several references in a line, one at the start of a line, `$` too near the start, and
            // text that is not ASCII in front of a `$`.
            "define internal i64 @tz.fn.$lambda.7(i64 %a) alwaysinline {\n}\n\
define i64 @tz_user(i64 %x) {\n  %p = select i1 %c, ptr @tz.fn.$lambda.7, ptr @tz.fn.$lambda.7\n\
@tz.fn.$lambda.7\n$lambda.7\n.$lambda.7 @tz.fn$lambda.7\néé$lambda.7 ééé@tz.fn.$lambda.7(\n\
  %q = call i64 @tz.fn.$lambda.(i64 %x) @tz.fn.$lambda.x @tz.fn.$lambda.7x\n}\n",
            "define internal i64 @tz.fn.$lambda.1(i64 %a) alwaysinline {\r\n}\r\n\
define i64 @f() {\r\n  call @tz.fn.$lambda.1()\r\n  call @tz.fn.$lambda.1()\r\n}\r\n",
            // The first line is a `define` line, the last has no line end, and the adapter is the
            // owner of the references that follow it up to the next `define`.
            "define internal i64 @tz.apply.$lambda.1.0(i64 %a) alwaysinline {\n  call @tz.fn.$lambda.1()\n\
}\n  call @tz.fn.$lambda.1()\ndefine i64 @f() {\n  call @tz.fn.$lambda.1()",
            "define i64 @f() {\n  call @tz.fn.$lambda.1() ; @tz.fn.$lambda.1",
        ] {
            assert_eq!(
                limit_worker_inlining(text.to_owned()),
                limit_worker_inlining_line_by_line(text.to_owned()),
                "{text}"
            );
        }
        // Text that is made of the lines that the emitter writes around workers, in any order.
        let lines = [
            "define internal i64 @tz.fn.$lambda.{n}(i64 %arg0) nounwind alwaysinline {",
            "define internal i64 @tz.apply.$lambda.{n}.{k}(i64 %a, ptr %env, i1 %b) nounwind alwaysinline {",
            "define internal i64 @\"tz.apply.$lambda.{n}.{k}\"(i64 %a) nounwind alwaysinline {",
            "define internal i64 @tz.fn.Main.f$mono.{n}(i64 %x) nounwind alwaysinline {",
            "define i64 @tz_user(i64 %x) {",
            "define i64 @tz_other(ptr %p) personality ptr @tz.fn.$lambda.{n} {",
            "  %v = call i64 @tz.fn.$lambda.{n}(i64 %x)",
            "  %p = select i1 %c, ptr @tz.fn.$lambda.{n}, ptr @tz.fn.$lambda.{k}",
            "  store ptr @tz.fn.$lambda.{n}, ptr %slot",
            "  %w = call i64 @tz.fn.Main.f$mono.{n}(i64 %x)",
            "  %é = call i64 @tz.apply.$lambda.{n}.0(i64 %x) ; é$lambda.{k}",
            "@tz.fn.$lambda.{n}",
            "  ret i64 %v",
            "}",
            "",
        ];
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = |bound: usize| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            usize::try_from(state >> 33).unwrap() % bound
        };
        let mut changed = 0;
        for _ in 0..4000 {
            let mut text = String::new();
            for _ in 0..5 + next(36) {
                let line = lines[next(lines.len())]
                    .replace("{n}", &(1 + next(4)).to_string())
                    .replace("{k}", &next(2).to_string());
                text.push_str(&line);
                text.push('\n');
            }
            if next(4) == 0 {
                text.pop();
            }
            let limited = limit_worker_inlining(text.clone());
            assert_eq!(
                limited,
                limit_worker_inlining_line_by_line(text.clone()),
                "{text}"
            );
            changed += usize::from(limited != text);
        }
        assert!(changed > 100, "{changed} of the texts lose an attribute");
    }

    #[test]
    fn the_search_of_the_text_for_the_attribute_finds_what_a_pass_over_the_lines_finds() {
        type Selection = fn(&str) -> bool;
        let selections: [(&str, Selection); 4] = [
            ("closures", |symbol| {
                symbol.starts_with("@tz.apply.") || symbol.starts_with("@tz.fn.$lambda.")
            }),
            ("ending in 1 or 3", |symbol| symbol.ends_with(['1', '3'])),
            ("all", |_| true),
            ("none", |_| false),
        ];
        // The stripped text and the symbols that were asked about, in order, are the same.
        let check = |text: &str| {
            for (name, strip) in selections {
                let (mut asked, mut asked_in_lines) = (Vec::new(), Vec::new());
                let stripped = without_always_inline(text, |symbol| {
                    asked.push(symbol.to_owned());
                    strip(symbol)
                });
                let in_lines = without_always_inline_line_by_line(text, |symbol| {
                    asked_in_lines.push(symbol.to_owned());
                    strip(symbol)
                });
                assert_eq!(stripped, in_lines, "{name}: {text}");
                assert_eq!(asked, asked_in_lines, "{name}: {text}");
            }
        };
        for text in [
            CLOSURE_FUNCTIONS,
            "",
            " alwaysinline",
            "\n alwaysinline\n",
            "define i64 @f1() alwaysinline {\n}",
            "define i64 @f1() alwaysinline alwaysinline {\n}\n",
            // Lines that are not definitions, a quoted name with parentheses, text that is not ASCII
            // and the line ends of Windows.
            "attributes #0 = { alwaysinline }\ndeclare i64 @g1() alwaysinline\n  call i64 @f1() alwaysinline\n\
define i64 @\"q (r1)\"(i64 %x) alwaysinline {\n}\ndefine i64 @é1(i64 %x) alwaysinline é {\r\n}\r\n",
            "define i64 @f3(i64 %x) alwaysinline {\r\n  %é = add i64 %x, 1 ; alwaysinline\r\n}\r\n",
        ] {
            check(text);
        }
        let lines = [
            "define internal i64 @tz.fn.Main.f{n}(i64 %x) nounwind alwaysinline {",
            "define internal i64 @tz.fn.$lambda.{n}(i64 %x) nounwind alwaysinline {",
            "define internal i64 @tz.apply.$lambda.{n}.0(i64 %a) nounwind alwaysinline alwaysinline {",
            "define i64 @tz_user{n}(i64 %x) alwaysinline {",
            "define i64 @\"q (r){n}\"(i64 %x) nounwind alwaysinline {",
            "define i64 @tz_plain{n}(i64 %x) {",
            "declare i64 @tz_declared{n}() alwaysinline",
            "attributes #0 = { alwaysinline nounwind }",
            "  call i64 @tz.fn.Main.f{n}(i64 %x) alwaysinline",
            "  ret i64 %v ; é alwaysinline é",
            " alwaysinline",
            "}",
            "",
        ];
        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = |bound: usize| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            usize::try_from(state >> 33).unwrap() % bound
        };
        let mut changed = 0;
        for _ in 0..3000 {
            let mut text = String::new();
            for _ in 0..3 + next(30) {
                text.push_str(&lines[next(lines.len())].replace("{n}", &(1 + next(4)).to_string()));
                text.push('\n');
            }
            if next(4) == 0 {
                text.pop();
            }
            check(&text);
            changed += usize::from(without_always_inline(&text, |_| true).is_some());
        }
        assert!(changed > 1000, "{changed} of the texts lose an attribute");
    }

    #[test]
    fn emits_explicit_tail_loop_and_checked_arithmetic() {
        let module = analyze(
            "fn rec sum(n: i64, acc: i64) -> i64 {
                if n == 0 { acc / 2 } else { sum(n - 1, acc + n) }
             }
             export fn run() -> i64 { sum(100, 0) }
             run()",
        )
        .unwrap();
        let ir = emit(&module, Entry::Console).unwrap();
        let body = ir
            .split("define internal fastcc i64 @tz.fn.Main.sum(")
            .nth(1)
            .unwrap()
            .split("\n}")
            .next()
            .unwrap();
        assert!(!body.contains("call fastcc i64 @tz.fn.Main.sum"));
        assert!(ir.contains("phi i64"));
        assert!(ir.contains("call void @llvm.trap()"));
        assert!(ir.contains("define i64 @tz_run()"));
        assert!(ir.contains("define i32 @main()"));
        // PR69 Phase 2 proves `n >= 1` on the back edge from caller `sum(100, 0)`, so `n - 1`
        // carries `nsw`, while `acc + n` remains unchecked wrapping addition.
        assert!(body.contains("sub nuw nsw i64 %p0, 1"), "{body}");
        assert!(body.contains("add i64 %p1, %p0"), "{body}");
        assert_eq!(ir, emit(&module, Entry::Console).unwrap());
        let unchecked = emit_with_range_flags(
            &module,
            EmitOptions {
                entry: Entry::Console,
                wasm: false,
                wasm_simd128: false,
                debug_output: false,
                runtime_objects: false,
                allocator: Allocator::default(),
                f16: F16Path::default(),
            },
            RangeFlags::Off,
        )
        .unwrap();
        let unchecked_body = unchecked
            .split("define internal fastcc i64 @tz.fn.Main.sum(")
            .nth(1)
            .unwrap()
            .split("\n}")
            .next()
            .unwrap();
        assert!(!unchecked_body.contains(" nsw "));
        assert!(!unchecked_body.contains(" nuw "));
    }

    #[test]
    fn puts_array_storage_before_the_tail_loop() {
        let module = analyze(
            "fn rec f(n: i64, a: [i64]) -> i64 {
                let first = a[n & 1];
                if n == 0 { first } else { f(n - 1, [first, 2]) }
             }",
        )
        .unwrap();
        let ir = emit(&module, Entry::Library).unwrap();
        assert!(ir.find("alloca").unwrap() < ir.find("br label %loop").unwrap());
        let body = ir
            .split("define internal fastcc i64 @tz.fn.Main.f(")
            .nth(1)
            .unwrap()
            .split("\n}")
            .next()
            .unwrap();
        assert!(!body.contains("call fastcc i64 @tz.fn.Main.f"));
    }

    #[test]
    fn finds_the_programs_whose_stack_can_overflow() {
        let recursive =
            |source: &str| has_recursion(&emit(&checked(source), Entry::Console).unwrap());
        assert!(recursive(
            "fn rec depth(n: i64) -> i64 { if n == 0 { 0 } else { depth(n - 1) * 3 + n } }
             export fn run() -> i64 { depth(10) }
             run()"
        ));
        assert!(recursive(
            "fn rec even(n: i64) -> bool { if n == 0 { true } else { odd(n - 1) } }
             fn rec odd(n: i64) -> bool { if n == 0 { false } else { even(n - 1) } }
             export fn run() -> i64 { if even(10) { 1 } else { 0 } }
             run()"
        ));
        // A tail call becomes a loop, and a program without calls to itself has nothing to exhaust.
        assert!(!recursive(
            "fn rec sum(n: i64, acc: i64) -> i64 { if n == 0 { acc } else { sum(n - 1, acc + n) } }
             export fn run() -> i64 { sum(100, 0) }
             run()"
        ));
        assert!(!recursive("export fn run() -> i64 { 6 * 7 }\nrun()"));
        // Only the program's own functions count, whatever the text around them looks like.
        assert!(!has_recursion(
            "define internal i64 @tsuzuri_soft_format(i64 %x) {\nentry:\n  %v = call i64 @tsuzuri_soft_format(i64 %x)\n  ret i64 %v\n}\n"
        ));
        assert!(has_recursion(
            "define internal i64 @tz.fn.A(i64 %x) {\nentry:\n  %v = call i64 @tz.apply.B(i64 %x)\n  ret i64 %v\n}\n\
             define internal i64 @tz.apply.B(i64 %x) {\nentry:\n  %v = tail call i64 @tz.fn.A(i64 %x)\n  ret i64 %v\n}\n"
        ));
    }

    #[test]
    fn emits_portable_bool_abi_and_c_header() {
        let module = analyze("export fn invert(x: bool) -> bool { !x }").unwrap();
        let ir = emit(&module, Entry::Library).unwrap();
        assert!(ir.contains("define i32 @tz_invert(i32 %arg0)"));
        assert!(ir.contains("icmp ne i32 %arg0, 0"));
        assert!(header(&module).contains("int32_t tz_invert(int32_t arg0);"));
        assert!(emit(&module, Entry::Console).is_err());
    }

    fn checked(source: &str) -> CheckedModule {
        analyze(source)
            .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message))
    }

    fn library(source: &str) -> String {
        let module = checked(source);
        let ir = emit(&module, Entry::Library).unwrap();
        assert_eq!(ir, emit(&module, Entry::Library).unwrap(), "{source}");
        ir
    }

    #[test]
    fn emits_distinct_string_literals_and_indexing() {
        let ir = library(
            "def wide :: i64 -> i16u\nfn wide index = { let text = \"A😀\"; text[index] }\n\
             def narrow :: i64 -> i8u\nfn narrow index = { let text = u8\"A😀\"; text[index] }\n\
             def moved :: utf8string\nfn moved = { let text = u8\"A😀\"; text }\n\
             def ordered :: string -> string -> bool\nfn ordered left right = left < right\n\
             def same :: utf8string -> utf8string -> bool\nfn same left right = left == right",
        );
        assert!(ir.contains("constant [3 x i16] [i16 65, i16 55357, i16 56832]"));
        assert!(ir.contains("constant [5 x i8] c\"\\41\\F0\\9F\\98\\80\""));
        for (function, element) in [("wide", "i16"), ("narrow", "i8")] {
            let start = format!("define internal fastcc {element} @tz.fn.Main.{function}(");
            let body = ir
                .split(&start)
                .nth(1)
                .unwrap()
                .split("\n}")
                .next()
                .unwrap();
            assert!(body.contains("icmp ult i64"));
            assert!(body.contains(&format!("getelementptr inbounds {element},")));
            assert!(body.contains(&format!("load {element},")));
        }
        assert!(ir.contains("call %tz.utf8string @tz.utf8string.new("));
        assert!(ir.contains("call i32 @tz.string.compare("));
        assert!(ir.contains("call i1 @tz.utf8string.equal("));
        assert_eq!(ir.matches("declare void @llvm.trap()").count(), 1);
    }

    #[test]
    fn emits_utf16_display_and_ascii_parse() {
        let ir = library(
            "let bytes = u8\"42\"\n\
             let text = Display.display ref bytes\n\
             let consumed = str bytes\n\
             let number = str 42\n\
             let parsed: Maybe<f64> = Parse.parse ref number\n\
             let truth = str true\n\
             let parsed_bool: Maybe<bool> = Parse.parse ref truth\n0",
        );
        for (name, consumed) in [("display", false), ("str", true)] {
            let start = format!("define internal %tz.string @tz.builtin.{name}.utf8string(");
            let body = ir
                .split(&start)
                .nth(1)
                .unwrap()
                .split("\n}")
                .next()
                .unwrap();
            assert!(body.contains("call %tz.string @tz.string.from_valid_utf8("));
            assert_eq!(body.contains("call void @tz.free(ptr %data)"), consumed);
        }
        // An integer is shown by the integer formatter, which writes into a stack buffer whose
        // start the call computes; a float is parsed by the numeric runtime from an ASCII copy.
        assert!(ir.contains("call i32 @tz.integer.format(ptr %end, i64 %wide, i1 true)"));
        assert!(ir.contains("call %tz.string @tz.string.from_ascii(ptr %text, i64 %length)"));
        assert!(ir.contains("constant [4 x i16] [i16 116, i16 114, i16 117, i16 101]"));
        assert!(ir.contains("call i1 @tz.string.to_ascii(ptr %buffer, ptr %data, i64 %length)"));
        assert!(ir.contains("br i1 %ascii, label %parse, label %none"));
        assert!(ir.contains("call i32 @tsuzuri_soft_parse(ptr %slot, ptr %buffer, i64 %count"));
        assert_eq!(ir.matches("declare void @llvm.trap()").count(), 1);
    }

    #[test]
    fn applies_multi_argument_constrained_builtins_like_functions() {
        let add = "define internal i32 @tz.builtin.Int.test_add.i32(i32 %x, i32 %y) nounwind";
        for source in [
            "export def f :: i32 -> i32\nfn f x = Int.test_add x 1i32",
            "export def f :: i32 -> i32\nfn f x = {\n    let add = Int.test_add x;\n    add 2i32\n}",
            "export def f :: i32 -> i32\nfn f x = x |> Int.test_add 3i32",
            "def twice :: (i32 -> i32 -> i32) -> i32 -> i32\nfn twice g x = g x x\n\
             export def f :: i32 -> i32\nfn f x = twice Int.test_add x",
        ] {
            let ir = library(source);
            assert_eq!(ir.matches(add).count(), 1, "{source}\n{ir}");
            assert!(ir.contains("add i32 %x, %y"), "{source}");
        }
        // A generic higher-order function receives one instance per type.
        let ir = library(
            "def apply :: ('a -> 'a -> 'a) -> 'a -> 'a\nfn apply g x = g x x\n\
             export def small :: i32 -> i32\nfn small x = apply Int.test_add x\n\
             export def large :: i64 -> i64\nfn large x = apply Int.test_add x\n\
             export def again :: i32 -> i32\nfn again x = Int.test_add x x",
        );
        assert_eq!(ir.matches(add).count(), 1, "{ir}");
        assert_eq!(
            ir.matches("define internal i64 @tz.builtin.Int.test_add.i64(i64 %x, i64 %y)")
                .count(),
            1,
            "{ir}"
        );
        let error = analyze("def f :: f64 -> f64\nfn f x = Int.test_add x x").unwrap_err();
        assert_eq!(error.code, "E1005", "{}", error.message);
    }

    #[test]
    fn solves_unsigned_and_widened_builtin_results_at_call_sites() {
        let ir = library(
            "export def unsigned :: i32 -> i32u\nfn unsigned x = Int.test_unsigned x\n\
             export def widen :: i32 -> i64\nfn widen x = Int.test_widen x\n\
             def widen_unsigned :: i64u -> i128u\nfn widen_unsigned x = x |> Int.test_widen\n\
             let defaulted: i64 = Int.test_widen 1\nlet long: i128 = Int.test_widen 1il\n0",
        );
        for definition in [
            "define internal i32 @tz.builtin.Int.test_unsigned.i32(i32 %x) nounwind",
            "define internal i64 @tz.builtin.Int.test_widen.i32(i32 %x) nounwind",
            "define internal i128 @tz.builtin.Int.test_widen.i64u(i64 %x) nounwind",
            "define internal i128 @tz.builtin.Int.test_widen.i64(i64 %x) nounwind",
        ] {
            assert_eq!(ir.matches(definition).count(), 1, "{definition}\n{ir}");
        }
        assert!(ir.contains("sext i32 %x to i64"));
        assert!(ir.contains("zext i64 %x to i128"));
        for (source, code, message) in [
            (
                "def f :: i32 -> i32\nfn f x = Int.test_unsigned x",
                "E1003",
                "",
            ),
            ("let x: i128 = Int.test_widen 1\n0", "E1003", ""),
            (
                "def f :: i128 -> i128\nfn f x = Int.test_widen x",
                "E1005",
                "128-bit integers have no wider integer type",
            ),
            (
                "def f :: Integer<'a> => 'a -> 'a\nfn f x = {\n    let _ = Int.test_widen x;\n    x\n}",
                "E1015",
                "generic code cannot use it",
            ),
            (
                "def f :: f64 -> f64\nfn f x = Int.test_unsigned x",
                "E1005",
                "Integer<f64>",
            ),
        ] {
            let error = analyze(source).expect_err(source);
            assert_eq!(error.code, code, "{source}\n{}", error.message);
            assert!(
                error.message.contains(message),
                "{source}\n{}",
                error.message
            );
        }
    }

    #[test]
    fn emits_one_unreachable_instance_per_result_type() {
        let ir = library(
            "export def f :: bool -> i64\nfn f b = if b then 1 else unreachable ()\n\
             export def g :: bool -> i64\nfn g b = if b then 2 else unreachable ()\n\
             def h :: bool -> string\nfn h b = if b then \"x\" else unreachable ()\n\
             def u :: bool -> utf8string\nfn u b = if b then u8\"x\" else unreachable ()",
        );
        for definition in [
            "define internal i64 @tz.builtin.unreachable.i64(i8 %unit) noreturn nounwind",
            "define internal %tz.string @tz.builtin.unreachable.string(i8 %unit) noreturn nounwind",
            "define internal %tz.utf8string @tz.builtin.unreachable.utf8string(i8 %unit) noreturn nounwind",
        ] {
            assert_eq!(ir.matches(definition).count(), 1, "{definition}\n{ir}");
        }
        let library = library("export def answer :: i64\nfn answer = 42");
        assert!(!library.contains("@tz.builtin."), "{library}");
        assert!(!library.contains("@tz.fn.Math."), "{library}");
        assert!(!library.contains("@tz.string."), "{library}");
        assert!(!library.contains("@tz.utf8string."), "{library}");
    }

    const HEAP_LIMIT_LINES: [&str; 3] = [
        "  %fits = icmp ule i64 %size, 16777184",
        "  %within = icmp ule i32 %end, 16777216",
        "  %fits = icmp ule i64 %new_size, 16777184",
    ];

    #[test]
    fn passes_insert_before_a_personality() {
        // M05: the stack probe goes before the personality of a boundary's helper (and before the
        // debug location or the brace of any other header, as before).
        let helper = "define internal { i1, ptr } @tz.objc.boundary.0(ptr %a0) noinline nounwind personality ptr @__objc_personality_v0 {\nentry:\n  ret { i1, ptr } zeroinitializer\n}\n";
        assert!(with_stack_probes(helper.to_owned(), true).starts_with(
            "define internal { i1, ptr } @tz.objc.boundary.0(ptr %a0) noinline nounwind \"probe-stack\"=\"inline-asm\" personality ptr @__objc_personality_v0 {\n"
        ));
        for (header, at) in [
            ("define void @f() nounwind personality ptr @p {", Some(25)),
            ("define void @f() nounwind !dbg !7 {", Some(25)),
            ("define void @f() nounwind {", Some(25)),
        ] {
            assert_eq!(header_insertion(header), at, "{header}");
        }
        // The helper brackets its invoke and declares the bracket's functions: the pass that
        // brackets extern calls does not declare them a second time.
        let ir = "declare void @tsuzuri_tz_blocking_enter()\ndeclare void @tsuzuri_tz_blocking_exit()\ndeclare void @ext()\ndefine internal void @h() {\nentry:\n  call void @tsuzuri_tz_blocking_enter()\n  call void @tsuzuri_tz_blocking_exit()\n  call void @ext()\n  ret void\n}\n";
        let output = with_blocking_externs(
            ir.to_owned(),
            &BTreeSet::from(["ext".to_owned()]),
            &BTreeSet::new(),
        );
        assert!(duplicate_declarations(&output).is_empty(), "{output}");
        assert!(output.contains("  call void @tsuzuri_tz_blocking_enter()\n  call void @ext()\n  call void @tsuzuri_tz_blocking_exit()\n"));
    }

    #[test]
    fn pr36_stack_probes_skip_non_concurrent_source_and_exports() {
        let ir = "\
define i64 @tz_pure(i64 %x) nounwind {\nentry:\n  ret i64 %x\n}\n\
define i64 @tz_spawn(i64 %x) nounwind {\nentry:\n  ret i64 %x\n}\n\
define internal fastcc i64 @tz.fn.Main.pure_helper(i64 %x) nounwind {\nentry:\n  ret i64 %x\n}\n\
define internal fastcc i64 @tz.fn.Main.worker(i64 %x) nounwind {\nentry:\n  ret i64 %x\n}\n\
define internal ptr @tz.alloc(i64 %n) nounwind {\nentry:\n  ret ptr null\n}\n";
        let probed = BTreeSet::from(["@tz_spawn".to_owned(), "@tz.fn.Main.worker".to_owned()]);
        let exports = BTreeSet::from(["tz_pure".to_owned(), "tz_spawn".to_owned()]);
        let out = with_stack_probes_for(ir.to_owned(), true, Some((&probed, &exports)));
        assert!(
            out.contains("define i64 @tz_pure(i64 %x) nounwind {\n"),
            "{out}"
        );
        assert!(
            out.contains(
                "define i64 @tz_spawn(i64 %x) nounwind \"probe-stack\"=\"inline-asm\" {\n"
            ),
            "{out}"
        );
        assert!(
            out.contains("define internal fastcc i64 @tz.fn.Main.pure_helper(i64 %x) nounwind {\n"),
            "{out}"
        );
        assert!(
            out.contains(
                "define internal fastcc i64 @tz.fn.Main.worker(i64 %x) nounwind \"probe-stack\"=\"inline-asm\" {\n"
            ),
            "{out}"
        );
        assert!(
            out.contains(
                "define internal ptr @tz.alloc(i64 %n) nounwind \"probe-stack\"=\"inline-asm\" {\n"
            ),
            "{out}"
        );
    }

    #[test]
    fn ga25_stack_probes_hoist_entry_allocas_for_unprobed_scoped_functions() {
        let ir = concat!(
            "define i32 @main() {\n",
            "entry:\n",
            "  %r = call i64 @f()\n",
            "  %b = alloca [40 x i8], align 16\n",
            "  ret i32 0\n",
            "}\n",
            "define internal fastcc i64 @tz.fn.Main.pure() nounwind {\n",
            "entry:\n",
            "  %r = call i64 @f()\n",
            "  %s = alloca i64, align 8\n",
            "  ret i64 %r\n",
            "}\n",
        );
        let probed = BTreeSet::new();
        let exports = BTreeSet::new();
        for probe in [true, false] {
            let out = with_stack_probes_for(ir.to_owned(), probe, Some((&probed, &exports)));
            assert!(
                !out.contains("probe-stack"),
                "probe={probe} must not add attribute to unscoped targets:\n{out}"
            );
            assert!(
                out.contains(
                    "define i32 @main() {\nentry:\n  %b = alloca [40 x i8], align 16\n  %r = call i64 @f()\n  ret i32 0\n}\n"
                ),
                "probe={probe}:\n{out}"
            );
            assert!(
                out.contains(
                    "define internal fastcc i64 @tz.fn.Main.pure() nounwind {\nentry:\n  %s = alloca i64, align 8\n  %r = call i64 @f()\n  ret i64 %r\n}\n"
                ),
                "probe={probe}:\n{out}"
            );
        }
    }

    #[test]
    fn unique_declarations_keep_the_first_and_leave_clean_ir_unchanged() {
        // IR without a repeated symbol is returned byte for byte, with or without a final newline.
        for clean in [
            "",
            "declare i32 @f(i32)\ndeclare void @g()\n",
            "declare i32 @f(i32)\ndeclare void @g()",
            "; comment\n\n  declare i32 @indented(i32)\ndefine i32 @f(i32 %x) {\n  ret i32 %x\n}\r\n",
            "declare i32 @\"quoted\"(i32)\ndeclare i32 @\"quoted\"(i32)\n",
        ] {
            assert!(duplicate_declarations(clean).is_empty(), "{clean:?}");
            assert_eq!(unique_declarations(clean.to_owned()), clean);
        }
        // The first declaration stays whatever its attributes are; the other lines keep their order.
        let repeated = "; head\ndeclare i32 @f(i32)\n\ndefine i32 @h(i32 %x) {\n  ret i32 %x\n}\n\
                        declare void @g()\ndeclare i32 @f(i32) #3\n; tail\ndeclare void @g() #4\ndeclare i32 @k(i32) #3";
        assert_eq!(duplicate_declarations(repeated), ["f", "g"]);
        assert_eq!(
            unique_declarations(repeated.to_owned()),
            "; head\ndeclare i32 @f(i32)\n\ndefine i32 @h(i32 %x) {\n  ret i32 %x\n}\n\
             declare void @g()\n; tail\ndeclare i32 @k(i32) #3"
        );
        // A repeat with a different attribute group, or Windows line endings, is still a repeat.
        let windows = "declare i32 @f(i32) #1\r\ndeclare i32 @f(i32)\r\nret\r\n";
        assert_eq!(duplicate_declarations(windows), ["f"]);
        assert_eq!(
            unique_declarations(windows.to_owned()),
            "declare i32 @f(i32) #1\r\nret\r\n"
        );
        // A `declare` and a `define` of one name are not this function's business.
        let mixed = "declare i32 @f(i32)\ndefine i32 @f(i32 %x) {\n  ret i32 %x\n}\n";
        assert!(duplicate_declarations(mixed).is_empty());
        assert_eq!(unique_declarations(mixed.to_owned()), mixed);
    }

    #[test]
    fn number_formatting_keeps_the_generated_intrinsic_declarations() {
        // A float is shown by the numeric runtime, which declares `llvm.smin.i32` too; an
        // integer is not (it has a runtime of its own, without declarations).
        let ir = library(
            "def run :: i32 -> i32 -> f64 -> string\n\
             fn run left right x = {\n    let low = Int.min left right;\n    str (x + (low as f64))\n}",
        );
        // The runtime of the number formatting is linked, and it declares `llvm.smin.i32` too.
        assert!(ir.contains("define weak hidden i32 @tsuzuri_soft_format("));
        assert!(duplicate_declarations(&ir).is_empty());
        // The generated code's declaration wins; the runtime's carried an attribute group.
        assert_eq!(
            ir.matches("declare i32 @llvm.smin.i32(i32, i32)\n").count(),
            1
        );
        assert!(!ir.contains("declare i32 @llvm.smin.i32(i32, i32) #"));
    }

    #[test]
    fn integers_are_shown_without_the_numeric_runtime() {
        let ir = library(
            "def run :: i32 -> i8u -> i128 -> string\n\
             fn run left right wide = str left + str right + str wide",
        );
        assert!(ir.contains("define internal i32 @tz.integer.format("));
        assert!(ir.contains("define internal i32 @tz.integer.format128("));
        assert!(ir.contains("call i32 @tz.integer.format(ptr %end, i64 %wide, i1 true)"));
        assert!(ir.contains("call i32 @tz.integer.format(ptr %end, i64 %wide, i1 false)"));
        assert!(ir.contains("call i32 @tz.integer.format128(ptr %end, i128 %x, i1 true)"));
        // Nothing of the numeric runtime: no formatter and no intrinsic declaration.
        assert!(!ir.contains("tsuzuri_soft_"), "{ir}");
        assert!(!ir.contains("tsuzuri_bid"), "{ir}");
        // A float or a decimal, parsed or shown, still links it.
        for source in [
            "def run :: f64 -> string\nfn run x = str x",
            "def run :: string -> Maybe<f64>\nfn run text = Parse.parse ref text",
            "def run :: string -> Maybe<d64>\nfn run text = Parse.parse ref text",
        ] {
            let emitted = library(source);
            assert!(
                emitted.contains("tsuzuri_soft_") || emitted.contains("tsuzuri_bid"),
                "{source}"
            );
        }
    }

    #[test]
    fn the_integer_runtime_avoids_the_words_that_tests_search_for() {
        // The tests that forbid fast-math flags search IR text for these words, and the tests of
        // the numeric runtime for its symbols; the integer runtime is part of that text.
        let runtime = include_str!("../runtime/integer.ll");
        for word in [
            "fast",
            "contract",
            "reassoc",
            "fmuladd",
            "tsuzuri_soft_",
            "llvm.fma",
        ] {
            assert!(!runtime.contains(word), "{word}");
        }
    }

    #[test]
    fn runtime_pieces_end_with_a_newline() {
        // The emitter joins the runtime pieces as they are (`RuntimeSymbols::append`, `push_str`),
        // and the passes that read the IR line by line take a function for a line that starts with
        // `define ` and its end for a line that is `}`. A piece that ended without a line break
        // would put the next piece on the line of its last brace (`}define ...`), where those passes
        // miss the function (TZ15).
        let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/runtime");
        let mut pieces: Vec<std::path::PathBuf> = std::fs::read_dir(&directory)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "ll"))
            .collect();
        pieces.sort();
        assert!(pieces.len() > 30, "{pieces:?}");
        let unterminated: Vec<String> = pieces
            .iter()
            .filter(|path| !std::fs::read(path).unwrap().ends_with(b"\n"))
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert!(
            unterminated.is_empty(),
            "runtime pieces without a final newline: {unterminated:?}"
        );
    }

    #[test]
    fn integers_are_parsed_and_formatted_by_spec_without_the_numeric_runtime() {
        let ir = library(
            "def narrow :: &string -> Maybe<i8>\nfn narrow text = Parse.parse text\n\
             def unsigned :: &string -> Maybe<i32u>\nfn unsigned text = Parse.parse text\n\
             def whole :: &string -> Maybe<i64>\nfn whole text = Parse.parse text\n\
             def wide :: &string -> Maybe<i128u>\nfn wide text = Parse.parse text\n\
             def specs :: i32 -> i8u -> i128u -> string\n\
             fn specs a b c = $\"{a:+}{b:x}{c:b}\"",
        );
        // The parser reads the UTF-16 text itself and stores the result as an i64 (an i128 for a
        // 128-bit integer), which the load narrows.
        assert!(ir.contains(
            "call i1 @tz.integer.parse(ptr %data, i64 %length, i32 8, i1 true, ptr %slot)"
        ));
        assert!(ir.contains(
            "call i1 @tz.integer.parse(ptr %data, i64 %length, i32 32, i1 false, ptr %slot)"
        ));
        assert!(ir.contains(
            "call i1 @tz.integer.parse(ptr %data, i64 %length, i32 64, i1 true, ptr %slot)"
        ));
        assert!(
            ir.contains(
                "call i1 @tz.integer.parse128(ptr %data, i64 %length, i1 false, ptr %slot)"
            )
        );
        assert!(ir.contains("%value = trunc i64 %wide to i8\n"));
        assert!(ir.contains("%value = trunc i64 %wide to i32\n"));
        assert!(ir.contains("%value = load i64, ptr %slot\n"));
        assert!(ir.contains("%value = load i128, ptr %slot\n"));
        // The format specs take the value extended to 64 bits, or the i128, and the flags of a hole.
        assert!(ir.contains("call i32 @tz.integer.spec(ptr "), "{ir}");
        assert!(ir.contains("call i32 @tz.integer.spec128(ptr "), "{ir}");
        assert!(ir.contains("i1 true, i32 1)"), "plus: {ir}");
        assert!(ir.contains("i1 false, i32 48)"), "hexadecimal: {ir}");
        assert!(ir.contains("i1 false, i32 96)"), "binary: {ir}");
        // No numeric runtime, no ASCII copy of the text, and no 4 KiB buffer for it.
        assert!(!ir.contains("tsuzuri_soft_"), "{ir}");
        assert!(!ir.contains("call i1 @tz.string.to_ascii("), "{ir}");
        // Float format specs select dedicated entry points statically (PM25).
        let emit_with_objects = |source: &str| {
            let module = analyze(source).unwrap();
            emit_with_options(
                &module,
                EmitOptions {
                    entry: Entry::Library,
                    wasm: false,
                    wasm_simd128: false,
                    debug_output: false,
                    runtime_objects: true,
                    allocator: Allocator::default(),
                    f16: F16Path::Soft,
                },
            )
            .unwrap()
        };
        let fixed_small = emit_with_objects("def run :: f64 -> string\nfn run x = $\"{x:.2}\"");
        assert!(
            fixed_small.contains("call i32 @tsuzuri_soft_format_fixed_small("),
            "{fixed_small}"
        );
        assert!(
            !fixed_small.contains("call i32 @tsuzuri_soft_format_spec(")
                && !fixed_small.contains("call i32 @tsuzuri_soft_format_fixed(")
                && !fixed_small.contains("call i32 @tsuzuri_soft_format_exponent("),
            "{fixed_small}"
        );
        assert!(!fixed_small.contains("tz.integer."), "{fixed_small}");

        let fixed_wide = emit_with_objects("def run :: f64 -> string\nfn run x = $\"{x:.23f}\"");
        assert!(
            fixed_wide.contains("call i32 @tsuzuri_soft_format_fixed("),
            "{fixed_wide}"
        );
        assert!(
            !fixed_wide.contains("call i32 @tsuzuri_soft_format_spec(")
                && !fixed_wide.contains("call i32 @tsuzuri_soft_format_fixed_small("),
            "{fixed_wide}"
        );

        let fixed_f128 = emit_with_objects("def run :: f128 -> string\nfn run x = $\"{x:.6f}\"");
        assert!(
            fixed_f128.contains("call i32 @tsuzuri_soft_format_fixed("),
            "{fixed_f128}"
        );
        assert!(
            !fixed_f128.contains("call i32 @tsuzuri_soft_format_fixed_small(")
                && !fixed_f128.contains("call i32 @tsuzuri_soft_format_spec("),
            "{fixed_f128}"
        );

        let exponent = emit_with_objects("def run :: f64 -> string\nfn run x = $\"{x:.3e}\"");
        assert!(
            exponent.contains("call i32 @tsuzuri_soft_format_exponent("),
            "{exponent}"
        );
        assert!(
            !exponent.contains("call i32 @tsuzuri_soft_format_spec(")
                && !exponent.contains("call i32 @tsuzuri_soft_format_fixed("),
            "{exponent}"
        );

        let shortest_plus = emit_with_objects("def run :: f64 -> string\nfn run x = $\"{x:+}\"");
        assert!(
            shortest_plus.contains("call i32 @tsuzuri_soft_format_spec("),
            "{shortest_plus}"
        );
    }

    #[test]
    fn wasm_heap_limit_lines_are_unique() {
        let heap = include_str!("../runtime/heap-wasm.ll");
        let heap64 = include_str!("../runtime/heap-wasm64.ll");
        let threads = include_str!("../runtime/heap-wasm-threads.ll");
        for target in HEAP_LIMIT_LINES {
            assert_eq!(heap.lines().filter(|line| *line == target).count(), 1);
            assert_eq!(threads.lines().filter(|line| *line == target).count(), 0);
            let target64 = target.replace("i32 %end", "i64 %end");
            assert_eq!(heap64.lines().filter(|line| *line == target64).count(), 1);
        }
        assert!(!heap64.contains("i32 %end"));
    }

    #[test]
    fn wasm_heap_limit_above_2_gib_compares_the_remaining_room() {
        let heap = include_str!("../runtime/heap-wasm.ll");
        let rewritten = with_wasm_heap_limit(heap.to_owned(), 4294901760);
        assert!(rewritten.contains(
            "  %end = add i32 %begin, %needed\n  %room = sub i32 4294901760, %begin\n  %within = icmp ule i32 %needed, %room\n"
        ));
        assert_eq!(rewritten.matches("4294901728\n").count(), 2);
        assert_eq!(rewritten.lines().count(), heap.lines().count() + 1);
        let at_2_gib = with_wasm_heap_limit(heap.to_owned(), 1 << 31);
        assert!(at_2_gib.contains("  %within = icmp ule i32 %end, 2147483648\n"));
        let heap64 = include_str!("../runtime/heap-wasm64.ll");
        let rewritten = with_wasm_heap_limit(heap64.to_owned(), 1 << 34);
        assert!(rewritten.contains("  %within = icmp ule i64 %end, 17179869184\n"));
        assert_eq!(rewritten.matches("17179869152\n").count(), 2);
        assert_eq!(rewritten.lines().count(), heap64.lines().count());
    }

    #[test]
    fn heap_traps_are_only_in_the_allocation_entry_points() {
        // `traps::runtime_kind` names these functions: a trap in a helper would be a numeric runtime trap.
        for (name, heap) in [
            ("heap-wasm.ll", include_str!("../runtime/heap-wasm.ll")),
            ("heap-wasm64.ll", include_str!("../runtime/heap-wasm64.ll")),
        ] {
            for function in heap.split("\ndefine ").skip(1) {
                let header = function.lines().next().unwrap();
                let traps = function.matches("call void @llvm.trap()").count() > 0;
                let allocation = header.contains("@tz.alloc(") || header.contains("@tz.realloc(");
                assert_eq!(traps, allocation, "{name}: {header}");
            }
            for entry in ["@tz.alloc(", "@tz.free(", "@tz.realloc("] {
                let defines = heap
                    .lines()
                    .filter(|line| line.starts_with("define ") && line.contains(entry))
                    .count();
                assert_eq!(defines, 1, "{name}: {entry}");
            }
        }
    }

    #[test]
    fn threads_heap_traps_report_allocation_failures() {
        let source = "export def make :: i64 -> i64\nfn make count = { let values = new [i64](count, n -> n); values[count - 1] }";
        let module = checked(source);
        let sources = [TrapSource {
            path: "Main.tz",
            text: source,
        }];
        let options = EmitOptions {
            entry: Entry::Library,
            wasm: true,
            debug_output: false,
            runtime_objects: false,
            wasm_simd128: false,
            allocator: Allocator::System,
            f16: F16Path::Soft,
        };
        let output = emit_wasm_build(
            &module,
            options,
            &sources,
            None,
            true,
            true,
            false,
            false,
            false,
            false,
            false,
            false,
            &|_| TrapNumbering::Dense,
            WasmNotes::default(),
        )
        .unwrap()
        .0;
        // The wrappers of the threads runtime and the unlocked heap define each entry point once.
        for name in [
            "tz.alloc",
            "tz.free",
            "tz.realloc",
            "tz.heap.alloc.unlocked",
            "tz.heap.free.unlocked",
            "tz.heap.realloc.unlocked",
        ] {
            let defines = output
                .ir
                .lines()
                .filter(|line| line.starts_with("define ") && line.contains(&format!("@{name}(")))
                .count();
            assert_eq!(defines, 1, "{name}");
        }
        // The trap of the unlocked functions is an allocation failure, not a numeric runtime trap.
        for (name, prefix) in [
            ("tz.heap.alloc.unlocked", "define internal noalias ptr "),
            ("tz.heap.realloc.unlocked", "define internal ptr "),
        ] {
            let body = output
                .ir
                .split(&format!("{prefix}@{name}("))
                .nth(1)
                .unwrap()
                .split("\n}")
                .next()
                .unwrap();
            let reports = body
                .lines()
                .filter(|line| line.contains("@tz.trap.report("))
                .count();
            // The heap runs under the context of its caller: the site is the caller's plus the kind.
            let kinds: Vec<u32> = body
                .lines()
                .filter_map(|line| {
                    line.trim()
                        .strip_prefix("%tz.trap.")?
                        .split_once(" = add i32 %tz.context, ")?
                        .1
                        .parse()
                        .ok()
                })
                .collect();
            assert_eq!(reports, 1, "{name}");
            assert_eq!(kinds, [TrapKind::AllocationFailure as u32], "{name}");
        }
    }

    #[test]
    fn ga77_heap_fits_emits_allocation_size_trap_and_with_cap_span() {
        let source = "\
@inline(never)
def neg_new :: i64 -> i64
fn neg_new n =
    let t = new [i64](n, \\i -> i * 2)
    let mut s = 0
    for x in t do s = s + x
    s

@inline(never)
def neg_cap :: i64 -> i64
fn neg_cap n =
    let t = {
        let mut b = Vec.with_cap n;
        for i in 0 ..< 3 do Vec.push_mut i (ref mut b);
        Vec.to_array b
    }
    let mut s = 0
    for x in t do s = s + x
    s

@inline(never)
def neg_cap_flat :: i64 -> i64
fn neg_cap_flat n =
    let mut b = Vec.with_cap n
    for i in 0 ..< 3 do Vec.push_mut i (ref mut b)
    let t = Vec.to_array b
    let mut s = 0
    for x in t do s = s + x
    s

export def run_all :: i64 -> i64 = \\n -> neg_new n + neg_cap n + neg_cap_flat n
";
        let module = checked(source);
        let sources = [TrapSource {
            path: "Main.tz",
            text: source,
        }];
        let new_start = source.find("new [i64](n, \\i -> i * 2)").unwrap();
        let new_end = new_start + "new [i64](n, \\i -> i * 2)".len();
        let cap1_start = source.find("Vec.with_cap n;").unwrap();
        let cap1_end = cap1_start + "Vec.with_cap n".len();
        let cap2_start = source.rfind("Vec.with_cap n").unwrap();
        let cap2_end = cap2_start + "Vec.with_cap n".len();

        for wasm in [false, true] {
            let options = EmitOptions {
                entry: Entry::Library,
                wasm,
                debug_output: false,
                runtime_objects: false,
                wasm_simd128: false,
                allocator: Allocator::System,
                f16: F16Path::Soft,
            };
            let output = emit_with_trap_info_finished(
                &module,
                options,
                &sources,
                &|_| TrapNumbering::Dense,
                Finish {
                    simplify: true,
                    ..Finish::default()
                },
            )
            .unwrap();
            let body = output
                .ir
                .split("define internal i8 @tz.builtin.$wasm.__heap_fits.")
                .nth(1)
                .and_then(|s| s.split("\n}").next())
                .expect("missing @tz.builtin.$wasm.__heap_fits definition");
            let reports = body
                .lines()
                .filter(|line| line.contains("@tz.trap.report("))
                .count();
            let kinds: Vec<u32> = body
                .lines()
                .filter_map(|line| {
                    line.trim()
                        .strip_prefix("%tz.trap.")?
                        .split_once(" = add i32 %tz.context, ")?
                        .1
                        .parse()
                        .ok()
                })
                .collect();
            assert_eq!(reports, 1, "wasm={wasm}:\n{body}");
            assert_eq!(
                kinds,
                [TrapKind::AllocationSize as u32],
                "wasm={wasm}:\n{body}"
            );
            if wasm {
                assert!(
                    body.contains("@tz.wasm.heap_fits("),
                    "wasm __heap_fits must check @tz.wasm.heap_fits:\n{body}"
                );
            }
            for (label, start, end) in [
                ("new", new_start, new_end),
                ("cap", cap1_start, cap1_end),
                ("cap_flat", cap2_start, cap2_end),
            ] {
                assert!(
                    output
                        .trap_sites
                        .iter()
                        .any(|site| site.kind == TrapKind::AllocationSize
                            && site.span.start == start
                            && site.span.end == end),
                    "wasm={wasm} {label}: missing AllocationSize site {start}..{end} in {:?}",
                    output.trap_sites
                );
                assert!(
                    !output
                        .trap_sites
                        .iter()
                        .any(|site| site.kind == TrapKind::NumericRuntime
                            && site.span.start >= start
                            && site.span.end <= end),
                    "wasm={wasm} {label}: unexpected NumericRuntime site in {start}..{end}: {:?}",
                    output.trap_sites
                );
            }
        }
    }

    #[test]
    fn stack_checks_follow_static_allocas_in_every_definition() {
        let ir = "@text = constant [8 x i8] c\"define {\"\ndeclare void @external()\ndefine internal i64 @a(i64 %x) nounwind {\nentry:\n  ret i64 %x\n}\ndefine void @b() {\n  ret void\n}\ndefine i32 @c() {\n0: ; entry\n  ret i32 0\n}\ndefine i32 @tsuzuri_overflow_count() nounwind {\nentry:\n  ret i32 1\n}\n";
        let call = "  call void @tz.stack.check()\n";
        for bounds in [
            StackBounds::Main,
            StackBounds::Workers,
            StackBounds::Switched,
        ] {
            let workers = bounds != StackBounds::Main;
            let checked = with_stack_checks(ir.to_owned(), bounds);
            // Only the bounds that the host sets once are invariant (Copilot on #90).
            assert_eq!(
                checked.matches("!invariant.load").count(),
                if bounds == StackBounds::Workers { 2 } else { 0 }
            );
            assert!(checked.contains(&format!("nounwind {{\nentry:\n{call}  ret i64 %x")));
            assert!(checked.contains(&format!("@b() {{\n{call}  ret void")));
            assert!(checked.contains(&format!("@c() {{\n0: ; entry\n{call}  ret i32 0")));
            assert_eq!(checked.matches(call).count(), 3);
            assert_eq!(
                checked
                    .matches("define internal void @tz.stack.check()")
                    .count(),
                1
            );
            assert!(checked.contains("add i32 %base, 4096"));
            assert_eq!(
                checked.contains("@tsuzuri_stack_top = addrspace(1) global i32 0"),
                workers
            );
            assert!(checked.replace(call, "").starts_with(ir));
            assert_eq!(
                checked
                    .matches("declare ptr @llvm.frameaddress.p0(i32 immarg)")
                    .count(),
                1
            );
        }
        let allocas = "define void @d(i64 %n) {\nentry:\n  %slot = alloca i64, align 16\n  store i64 %n, ptr %slot\n  %buffer = alloca [128 x i8], align 16\n  %dynamic = alloca i8, i64 %n, align 16\n  br label %next\nnext:\n  %late = alloca i8, align 1\n  ret void\n}\n";
        assert!(with_stack_checks(allocas.to_owned(), StackBounds::Main).starts_with(&format!(
            "define void @d(i64 %n) {{\nentry:\n  %slot = alloca i64, align 16\n  %buffer = alloca [128 x i8], align 16\n{call}  store i64 %n, ptr %slot\n  %dynamic = alloca i8, i64 %n, align 16\n  br label %next\nnext:\n  %late = alloca i8, align 1\n  ret void\n}}\n"
        )));
    }

    #[test]
    fn wasm_heap_limit_default_is_identity() {
        let heap = include_str!("../runtime/heap-wasm.ll");
        for text in [heap.to_owned(), heap.replace('\n', "\r\n")] {
            assert_eq!(with_wasm_heap_limit(text.clone(), 16777216), text);
        }
    }

    #[test]
    fn wasm_heap_limit_rewrites_whole_lines_only() {
        let constant =
            "@s = private constant [39 x i8] c\"  %within = icmp ule i32 %end, 16777216\"";
        let heap = format!("{constant}\n{}", include_str!("../runtime/heap-wasm.ll"));
        for (text, ending) in [(heap.clone(), "\n"), (heap.replace('\n', "\r\n"), "\r\n")] {
            let rewritten = with_wasm_heap_limit(text.clone(), 67108864);
            let (first, body) = rewritten.split_once(ending).unwrap();
            assert_eq!(first, constant);
            for line in [
                "  %fits = icmp ule i64 %size, 67108832",
                "  %within = icmp ule i32 %end, 67108864",
                "  %fits = icmp ule i64 %new_size, 67108832",
            ] {
                assert_eq!(
                    body.matches(&format!("{line}{ending}")).count(),
                    1,
                    "{line}"
                );
            }
            assert!(!body.contains("16777184") && !body.contains("16777216"));
            assert_eq!(
                rewritten.matches(ending).count(),
                text.matches(ending).count()
            );
            assert_eq!(rewritten.matches('\n').count(), text.matches('\n').count());
            let restored = rewritten
                .replace("67108832", "16777184")
                .replace("67108864", "16777216");
            assert_eq!(restored, text);
        }
    }

    /// `canonical_type` and `mangled_type` are injective on codegen identities (A29): every type
    /// below differs from another only in purity, the parameter conventions (stored as written, so
    /// `[Read]` and `[Read, Own]` differ), reference mutability, the shared kind, the dyn markers
    /// and region, a fixed length, or integer signedness, and each also appears as the argument of
    /// a record, a `Vec`, and a function. Types whose identities differ are spelled differently,
    /// and the convention variants of a type have its identity and spelling.
    #[test]
    fn canonical_types_are_injective_and_mangled_types_are_identifiers() {
        use crate::check::{DynType, FunctionParameters, ParameterConvention};
        use ParameterConvention::{Mut, Own, Read};
        // The anonymous union synthesizes its declarations (A24).
        let module =
            analyze("record Box<'a> { value: 'a }\ndef f :: (i64 | string) -> i64 = \\v -> 0\n0")
                .unwrap();
        let record = module
            .records
            .iter()
            .position(|record| record.name == "Main.Box")
            .unwrap();
        let anonymous = |members: Vec<Type>| {
            let id = module
                .unions
                .iter()
                .position(|union| union.name == format!("$anonymous.Union${}", members.len()))
                .unwrap();
            Type::Union(id, members.into())
        };
        let function = |types: Vec<Type>, conventions: &[ParameterConvention], pure, result| {
            Type::Function(
                std::sync::Arc::new(FunctionParameters {
                    types,
                    conventions: conventions.into(),
                    pure,
                }),
                std::sync::Arc::new(result),
            )
        };
        let mut leaves = vec![
            Type::I64,
            Type::Integer(64, false),
            Type::I32,
            Type::F64,
            Type::Binary(32),
            Type::Decimal(64),
            Type::Bool,
            Type::Unit,
            Type::Char,
            Type::Utf8Char,
            Type::String,
            Type::Utf8String,
            Type::Handle("Main.File".into(), HandleKind::Owned),
            Type::Tuple(Vec::new()),
            Type::Tuple(vec![Type::I64]),
            Type::Tuple(vec![Type::I64, Type::I64]),
        ];
        for members in [
            vec![Type::I64, Type::String],
            vec![Type::I64, Type::Bool],
            vec![Type::Bool, Type::I64],
            vec![Type::I64, Type::Bool, Type::String],
            vec![Type::Bool, Type::Record(record, vec![Type::I64].into())],
            vec![Type::Tuple(vec![Type::I64, Type::I64]), Type::Unit],
        ] {
            leaves.push(anonymous(members));
        }
        for length in [2, 3] {
            leaves.push(Type::FixedArray(
                Box::new(Type::I64),
                Box::new(Type::Length(length)),
            ));
        }
        for classes in [&["Main.Show"][..], &["Main.Show", "Main.Size"]] {
            for markers in 0..8 {
                leaves.push(Type::Dyn(Box::new(DynType {
                    classes: classes.iter().map(|name| (*name).into()).collect(),
                    copy: markers & 1 != 0,
                    send: markers & 2 != 0,
                    borrowed: markers & 4 != 0,
                })));
            }
        }
        for pure in [false, true] {
            for conventions in [
                &[][..],
                &[Read],
                &[Mut],
                &[Own],
                &[Own, Read],
                &[Read, Own],
                &[Read, Read],
                &[Own, Mut],
            ] {
                leaves.push(function(
                    vec![Type::I64, Type::String],
                    conventions,
                    pure,
                    Type::I64,
                ));
            }
            leaves.push(function(vec![Type::I64], &[], pure, Type::I64));
            leaves.push(function(Vec::new(), &[], pure, Type::I64));
            // A curried result stays nested only when one of the two is pure.
            leaves.push(function(
                vec![Type::I64],
                &[],
                pure,
                function(vec![Type::I64], &[], !pure, Type::I64),
            ));
        }
        let mut types = leaves.clone();
        for leaf in &leaves {
            types.push(Type::Reference(Box::new(leaf.clone()), false));
            types.push(Type::Reference(Box::new(leaf.clone()), true));
            for kind in SharedKind::ALL {
                types.push(Type::Shared(Box::new(leaf.clone()), kind));
            }
            types.push(Type::Array(Box::new(leaf.clone())));
            types.push(Type::ArrayView(Box::new(leaf.clone())));
            types.push(Type::List(Box::new(leaf.clone())));
            types.push(Type::Vec(Box::new(leaf.clone())));
            types.push(Type::Once(Box::new(leaf.clone())));
            types.push(Type::Record(record, vec![leaf.clone()].into()));
            types.push(function(vec![leaf.clone()], &[], false, Type::Unit));
            types.push(function(vec![leaf.clone()], &[Read], true, Type::Unit));
            types.push(function(Vec::new(), &[], false, leaf.clone()));
        }
        for ty in &types {
            let identity = codegen_identity(ty);
            assert_eq!(codegen_identity(&identity), identity);
            assert_eq!(
                canonical_type(ty, &module),
                canonical_type(&identity, &module)
            );
        }
        let distinct: BTreeSet<Type> = types.iter().map(codegen_identity).collect();
        let mut canonical = BTreeMap::new();
        let mut mangled = BTreeMap::new();
        for ty in &distinct {
            let name = canonical_type(ty, &module);
            if let Some(other) = canonical.insert(name.clone(), ty) {
                panic!("{other:?} and {ty:?} are both spelled {name}");
            }
            let symbol = mangled_type(ty, &module);
            assert!(
                symbol
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '$' | '.' | '_')),
                "{symbol} is not an LLVM identifier"
            );
            if let Some(other) = mangled.insert(symbol.clone(), ty) {
                panic!("{other:?} and {ty:?} are both mangled {symbol}");
            }
        }
        assert!(distinct.len() > 500, "{} types", distinct.len());
        // `$` in the synthesized names is followed by a lowercase letter or a digit (A24).
        assert_eq!(
            mangled_type(&anonymous(vec![Type::I64, Type::String]), &module),
            "$anonymous.Union$2$Li64$Cstring$R"
        );
        // Functions with the default purity keep their spelling.
        assert_eq!(
            canonical_type(&function(vec![Type::I64], &[], false, Type::I64), &module),
            "fn[i64->i64]"
        );
        assert_eq!(
            mangled_type(&function(vec![Type::I64], &[], true, Type::I64), &module),
            "pure.fn$Li64$Ai64$R"
        );
        assert_eq!(
            canonical_type(
                &function(
                    vec![Type::I64, Type::String],
                    &[Own, Mut],
                    false,
                    Type::Unit
                ),
                &module
            ),
            "fn[i64,string->unit]"
        );
        // The convention variants are one identity, nested in a record too; purity stays apart.
        let boxed = |ty: Type| Type::Record(record, vec![ty].into());
        let read = boxed(function(vec![Type::String], &[Read], false, Type::I64));
        let plain = boxed(function(vec![Type::String], &[], false, Type::I64));
        let pure = boxed(function(vec![Type::String], &[Read], true, Type::I64));
        assert_ne!(read, plain);
        assert_eq!(codegen_identity(&read), plain);
        assert_eq!(
            codegen_identity(&pure),
            boxed(function(vec![Type::String], &[], true, Type::I64))
        );
        assert_ne!(codegen_identity(&pure), plain);
    }

    #[test]
    fn windows_trap_report_falls_back_to_the_debugger() {
        let source = "def divide :: i64 -> i64\nfn divide x = 10 / x\ndivide 0\n";
        let module = analyze(source).unwrap();
        let sources = [TrapSource {
            path: "Main.tz",
            text: source,
        }];
        let options = EmitOptions {
            entry: Entry::Console,
            wasm: false,
            debug_output: false,
            runtime_objects: false,
            wasm_simd128: false,
            allocator: Allocator::System,
            f16: F16Path::Soft,
        };
        for numbering in [TrapNumbering::Dense, TrapNumbering::Stable] {
            for debug_info in [false, true] {
                for optimized in [false, true] {
                    if !debug_info && optimized {
                        continue;
                    }
                    let base = if debug_info {
                        emit_with_debug_info_numbered(
                            &module,
                            options,
                            &sources,
                            optimized,
                            true,
                            &|_| numbering,
                        )
                        .unwrap()
                        .ir
                    } else {
                        emit_with_trap_info_numbered(&module, options, &sources, &|_| numbering)
                            .unwrap()
                            .ir
                    };
                    assert!(!base.contains("@GetStdHandle"));
                    assert!(!base.contains("@tz.debugger.write("));
                    let win = windows_abi(base.clone(), &module, true);
                    assert_eq!(win, windows_abi(base.clone(), &module, true));
                    assert_eq!(win, windows_abi(base.replace('\n', "\r\n"), &module, true));
                    let win_obj = windows_abi(base.clone(), &module, false);
                    assert_eq!(win_obj, windows_abi(base, &module, false));
                    assert!(win.contains("call void @tsuzuri_trap_install()"));
                    assert!(win.contains("define internal i32 @tz.trap.veh(ptr %info)"));
                    assert!(win.contains("call void @llvm.trap()"));
                    assert!(!win_obj.contains("call void @llvm.trap()"));
                    assert!(win_obj.contains("call void @tz.trap.fail(i32 0)"));
                    for line in win.lines().filter(|line| line.starts_with("define ")) {
                        assert!(line.contains(" uwtable"), "missing uwtable: {line}");
                    }
                    assert!(win.contains("call ptr @GetStdHandle(i32 -12)"));
                    assert!(!win.contains("call i64 @write(i32 2,"));
                    assert!(win.contains("call i64 @write(i32 1,"));
                    assert!(win.contains("define internal i64 @write("));
                    assert_eq!(
                        win.matches("define internal void @tz.debugger.write(")
                            .count(),
                        1
                    );
                    for declaration in [
                        "declare ptr @GetStdHandle(i32)",
                        "declare i32 @WriteFile(ptr, ptr, i32, ptr, ptr)",
                        "declare void @OutputDebugStringW(ptr)",
                        "declare i32 @MultiByteToWideChar(i32, i32, ptr, i32, ptr, i32)",
                        "declare void @RaiseFailFastException(ptr, ptr, i32)",
                        "declare ptr @AddVectoredExceptionHandler(i32, ptr)",
                        "declare i32 @SetThreadStackGuarantee(ptr)",
                    ] {
                        assert_eq!(win.matches(declaration).count(), 1, "{declaration}");
                    }
                }
            }
        }
        let def_main_src = "def divide :: i64 -> i64\nfn divide x = 10 / x\ndef main :: unit -> i32 = \\() -> (divide 0) as i32\n";
        let def_main_mod = analyze(def_main_src).unwrap();
        let def_main_base = emit_with_trap_info_numbered(
            &def_main_mod,
            options,
            &[TrapSource {
                path: "Main.tz",
                text: def_main_src,
            }],
            &|_| TrapNumbering::Dense,
        )
        .unwrap()
        .ir;
        let def_main_win = windows_abi(def_main_base, &def_main_mod, true);
        assert!(!def_main_win.contains("call i64 @write("));
        assert!(!def_main_win.contains("define internal i64 @write("));
    }

    #[test]
    fn darwin_trap_report_asks_the_runtime() {
        // M19: what the two writers share is the loop of TRAP_WRITE, byte for byte.
        let tail = |text: &'static str| &text[text.find("loop:\n").unwrap()..];
        assert_eq!(tail(traps::TRAP_WRITE), tail(traps::TRAP_WRITE_DARWIN));
        let options = EmitOptions {
            entry: Entry::Console,
            wasm: false,
            debug_output: false,
            runtime_objects: false,
            wasm_simd128: false,
            allocator: Allocator::System,
            f16: F16Path::Soft,
        };
        let body_of = |writer: &'static str| &writer[writer.find('\n').unwrap() + 1..];
        let check = |base: String| {
            assert!(!base.contains("tsuzuri_report_"));
            assert_eq!(base.matches(body_of(traps::TRAP_WRITE)).count(), 1);
            let darwin = darwin_report(base.clone());
            assert_eq!(darwin, darwin_report(base.clone()));
            assert_eq!(darwin, darwin_report(darwin.clone()));
            assert!(duplicate_declarations(&darwin).is_empty());
            assert_eq!(darwin.matches(body_of(traps::TRAP_WRITE_DARWIN)).count(), 1);
            assert!(!darwin.contains(body_of(traps::TRAP_WRITE)));
            let start = darwin.find("define internal void @tz.trap.write(").unwrap();
            let body = &darwin[start..start + darwin[start..].find("\n}\n").unwrap()];
            assert!(body.contains("%choice = call i32 @tsuzuri_report_to_log()"));
            assert!(body.contains("call void @tsuzuri_report_log(i32 0, ptr %data, i64 %length)"));
            assert!(body.contains("call i64 @write(i32 2, ptr %pointer, i64 %remaining)"));
            for declaration in traps::DARWIN_REPORT_DECLARATIONS {
                assert_eq!(
                    darwin.lines().filter(|line| *line == declaration).count(),
                    1,
                    "{declaration}"
                );
            }
            assert_eq!(
                darwin.matches("declare i64 @write(i32, ptr, i64)").count(),
                1
            );
            // Nothing but the writer's body and the two declarations differs.
            let mut restored = darwin.replacen(
                body_of(traps::TRAP_WRITE_DARWIN),
                body_of(traps::TRAP_WRITE),
                1,
            );
            for declaration in traps::DARWIN_REPORT_DECLARATIONS {
                restored = restored.replacen(&format!("{declaration}\n"), "", 1);
            }
            assert_eq!(restored, base);
            // PB22: the driver's form keeps the names of the text, and reads the same text without them.
            let mut tracked = base.clone();
            let mut symbols = crate::runtime_cache::RuntimeSymbols::collect(&base);
            darwin_report_in_place(&mut tracked, Some(&mut symbols));
            assert_eq!(tracked, darwin);
            assert_eq!(
                symbols,
                crate::runtime_cache::RuntimeSymbols::collect(&darwin)
            );
        };
        let source = "def divide :: i64 -> i64\nfn divide x = 10 / x\ndivide 0\n";
        let module = analyze(source).unwrap();
        let sources = [TrapSource {
            path: "Main.tz",
            text: source,
        }];
        for numbering in [TrapNumbering::Dense, TrapNumbering::Stable] {
            for debug_info in [false, true] {
                for optimized in [false, true] {
                    if !debug_info && optimized {
                        continue;
                    }
                    let emit = || {
                        if debug_info {
                            emit_with_debug_info_numbered(
                                &module,
                                options,
                                &sources,
                                optimized,
                                true,
                                &|_| numbering,
                            )
                            .unwrap()
                            .ir
                        } else {
                            emit_with_trap_info_numbered(&module, options, &sources, &|_| numbering)
                                .unwrap()
                                .ir
                        }
                    };
                    let base = emit();
                    assert_eq!(darwin_report(base.clone()), darwin_report(emit()));
                    check(base);
                    // What the driver emits for an executable: on Unix the writer's line has the frame
                    // pointer attribute of the report that writes the chain of frames (B10).
                    let native = emit_native_build_numbered(
                        &module,
                        options,
                        &sources,
                        debug_info.then_some(optimized),
                        true,
                        &|_| numbering,
                    )
                    .unwrap()
                    .ir;
                    check(native);
                }
            }
        }
        // W12: without --trap-info, the report of a callback that is called after `main` has the writer too.
        let callback = "@trusted\nextern \"atexit\" def c_atexit :: (unit -> unit) -> i32\n\n\
def bye :: unit -> unit = \\() -> ()\n\n\
def main :: unit -> i32 = \\() ->\n    let _r = c_atexit bye\n    0\n";
        let module = analyze(callback).unwrap();
        let base = emit_with_options(&module, options).unwrap();
        assert!(base.contains("define internal void @tz.callback.after_main()"));
        check(base);
        // IR without the writer comes back as it is: a library's, and an executable's that cannot report.
        for (source, entry) in [
            (
                "export def answer :: i64 -> i64\nfn answer x = x + 1\n",
                Entry::Library,
            ),
            ("let x = 40\nx + 2\n", Entry::Console),
        ] {
            let module = analyze(source).unwrap();
            let plain = emit_with_options(&module, EmitOptions { entry, ..options }).unwrap();
            assert!(!plain.contains("@tz.trap.write("));
            assert_eq!(darwin_report(plain.clone()), plain);
        }
    }

    #[test]
    fn windows_write_shim_reports_a_failed_setmode() {
        let source =
            "export def answer :: i64\nfn answer = { let value = 42; Debug.print (&value); value }";
        let module = analyze(source).unwrap();
        let options = EmitOptions {
            entry: Entry::Library,
            wasm: false,
            debug_output: false,
            runtime_objects: false,
            wasm_simd128: false,
            allocator: Allocator::System,
            f16: F16Path::Soft,
        };
        let win = emit_with_export_style(&module, options, ExportStyle::Dllexport).unwrap();
        assert!(win.contains("define internal i64 @write("));
        assert!(win.contains("%bad_mode = icmp eq i32 %mode, -1"));
        assert!(win.contains("ret i64 -1"));
        let posix = emit_with_options(&module, options).unwrap();
        assert_eq!(
            windows_abi(posix.replace('\n', "\r\n"), &module, false),
            win
        );
        let sources = [TrapSource {
            path: "Main.tz",
            text: source,
        }];
        let trap_posix =
            emit_with_trap_info_numbered(&module, options, &sources, &|_| TrapNumbering::Dense)
                .unwrap()
                .ir;
        let trap_win = windows_abi(trap_posix.clone(), &module, true);
        assert!(trap_win.contains("call void @tz.debugger.write("));
        assert_eq!(
            windows_abi(trap_posix.replace('\n', "\r\n"), &module, true),
            trap_win
        );
    }

    #[test]
    fn windows_shared_libraries_define_the_allocator_strongly() {
        for raw in [
            host_abi::allocator().to_owned(),
            host_abi::native_allocator(),
        ] {
            assert!(raw.lines().any(|line| line.starts_with(WEAK_ALLOC_HEADER)));
            assert!(raw.lines().any(|line| line.starts_with(WEAK_FREE_HEADER)));
            let exported = with_exported_allocator(raw.clone(), true);
            assert!(exported.contains("define dllexport ptr @tsuzuri_alloc(i64 %size) nounwind {"));
            assert!(
                exported.contains("define dllexport void @tsuzuri_free(ptr %value) nounwind {")
            );
            assert!(!exported.contains("define weak ptr @tsuzuri_alloc("));
            assert!(!exported.contains("define weak void @tsuzuri_free("));
            if raw.contains("@tsuzuri_trap_hooks = weak ") {
                assert!(exported.contains("@tsuzuri_trap_hooks = weak "));
            }
            let posix_exported = with_exported_allocator(raw.clone(), false);
            assert!(posix_exported.contains("define ptr @tsuzuri_alloc(i64 %size) nounwind {"));
            assert!(posix_exported.contains("define void @tsuzuri_free(ptr %value) nounwind {"));
            assert!(!posix_exported.contains("dllexport"));
            assert!(!posix_exported.contains("define weak ptr @tsuzuri_alloc("));
            assert!(!posix_exported.contains("define weak void @tsuzuri_free("));
            if raw.contains("@tsuzuri_trap_hooks = weak ") {
                assert!(posix_exported.contains("@tsuzuri_trap_hooks = weak "));
            }
        }

        let module = analyze(
            "export def make_tag :: i64 -> [ubyte]\nfn make_tag n = Array.init n (\\i -> (65 + i) as ubyte)\n",
        )
        .unwrap();
        let options = EmitOptions {
            entry: Entry::Library,
            wasm: false,
            debug_output: false,
            runtime_objects: false,
            wasm_simd128: false,
            allocator: Allocator::Small,
            f16: F16Path::Soft,
        };
        let base = emit_with_options(&module, options).unwrap();
        let win_obj = windows_abi(base.clone(), &module, false);
        assert!(win_obj.contains(
            "define hidden ptr @tz.weak.tsuzuri_alloc(i64 %size) nounwind uwtable comdat {"
        ));
        assert!(
            win_obj.contains("@tsuzuri_alloc = weak alias ptr (i64), ptr @tz.weak.tsuzuri_alloc")
        );
        assert!(win_obj.contains(
            "define hidden void @tz.weak.tsuzuri_free(ptr %value) nounwind uwtable comdat {"
        ));
        assert!(
            win_obj.contains("@tsuzuri_free = weak alias void (ptr), ptr @tz.weak.tsuzuri_free")
        );
        let win_dll = windows_abi(with_exported_allocator(base, true), &module, false);
        assert!(
            win_dll.contains("define dllexport ptr @tsuzuri_alloc(i64 %size) nounwind uwtable {")
        );
        assert!(
            win_dll.contains("define dllexport void @tsuzuri_free(ptr %value) nounwind uwtable {")
        );
        assert!(!win_dll.contains("@tz.weak.tsuzuri_alloc"));
        assert!(!win_dll.contains("@tz.weak.tsuzuri_free"));
        assert!(win_dll.contains("define hidden void @tz.weak.tsuzuri_small_stats("));
        assert!(win_dll.contains(
            "@tsuzuri_small_stats = weak hidden alias void (ptr), ptr @tz.weak.tsuzuri_small_stats"
        ));
        assert!(win_dll.contains("@tz.weak.tsuzuri_small_shared = hidden global"));
        assert!(win_dll.contains(
            "@tsuzuri_small_shared = weak hidden alias ptr, ptr @tz.weak.tsuzuri_small_shared"
        ));
        assert!(win_dll.contains("@__multi3 = weak hidden alias "));
    }

    #[test]
    fn windows_executables_omit_dllexport() {
        let source = "export def add_one :: i64 -> i64 = \\x -> x + 1\n\
                      def main :: unit -> i32 = \\() -> (add_one 0) as i32\n";
        let module = analyze(source).unwrap();
        let options = EmitOptions {
            entry: Entry::Library,
            wasm: false,
            debug_output: false,
            runtime_objects: false,
            wasm_simd128: false,
            allocator: Allocator::System,
            f16: F16Path::Soft,
        };
        let base = emit_with_options(&module, options).unwrap();
        assert!(base.contains("define i64 @tz_add_one("), "{base}");
        assert!(base.contains("define i32 @tsuzuri_main()"), "{base}");

        let win_exe = windows_abi(base.clone(), &module, true);
        assert!(!win_exe.contains("dllexport"), "{win_exe}");

        let win_lib = windows_abi(base, &module, false);
        assert!(
            win_lib.contains("define dllexport i64 @tz_add_one("),
            "{win_lib}"
        );
        assert!(
            win_lib.contains("define dllexport i32 @tsuzuri_main()"),
            "{win_lib}"
        );
    }

    #[test]
    fn windows_overflow_report_falls_back_to_the_debugger() {
        let source = "export def grow :: i32u -> i32u = \\x -> x * 3i32u\n\
                      def main :: unit -> i32 = \\() -> if grow 4000000000i32u == 3410065408i32u then 0 else 1\n";
        let module = analyze(source).unwrap();
        let trap_sources = [TrapSource {
            path: "./Main.tz",
            text: source,
        }];
        for entry in [Entry::Console, Entry::Library] {
            let options = EmitOptions {
                entry,
                wasm: false,
                debug_output: false,
                runtime_objects: false,
                wasm_simd128: false,
                allocator: Allocator::System,
                f16: F16Path::Soft,
            };
            for trap_info in [false, true] {
                for optimized in [false, true] {
                    let _scope = crate::overflow::Scope::enter(vec![crate::overflow::Source {
                        path: "./Main.tz".into(),
                        text: source.into(),
                        reported: true,
                    }]);
                    let posix = if trap_info {
                        if optimized {
                            emit_with_debug_info_numbered(
                                &module,
                                options,
                                &trap_sources,
                                true,
                                true,
                                &|_| TrapNumbering::Dense,
                            )
                            .unwrap()
                            .ir
                        } else {
                            emit_with_trap_info_numbered(&module, options, &trap_sources, &|_| {
                                TrapNumbering::Dense
                            })
                            .unwrap()
                            .ir
                        }
                    } else {
                        emit_with_options(&module, options).unwrap()
                    };
                    if !trap_info {
                        assert!(posix.contains(overflow_emit::OVERFLOW_WRITE));
                    }
                    assert!(!posix.contains("@GetStdHandle"));
                    assert!(duplicate_declarations(&posix).is_empty());

                    let executable = entry == Entry::Console;
                    let win = windows_abi(posix.clone(), &module, executable);
                    assert_eq!(win, windows_abi(posix.clone(), &module, executable));
                    assert_eq!(
                        win,
                        windows_abi(posix.replace('\n', "\r\n"), &module, executable)
                    );
                    assert!(duplicate_declarations(&win).is_empty());
                    assert!(
                        win.contains("call void @tz.trap.write(ptr %data, i64 %length)"),
                        "{win}"
                    );
                    assert_eq!(
                        win.matches("define internal void @tz.overflow.write(")
                            .count(),
                        1
                    );
                    assert_eq!(
                        win.matches("define internal void @tz.trap.write(").count(),
                        1
                    );
                    assert_eq!(
                        win.matches("define internal void @tz.debugger.write(")
                            .count(),
                        1
                    );
                    for declaration in [
                        "declare ptr @GetStdHandle(i32)",
                        "declare i32 @WriteFile(ptr, ptr, i32, ptr, ptr)",
                        "declare void @OutputDebugStringW(ptr)",
                        "declare i32 @MultiByteToWideChar(i32, i32, ptr, i32, ptr, i32)",
                    ] {
                        assert_eq!(win.matches(declaration).count(), 1, "{declaration}");
                    }
                    assert!(!win.contains("call i64 @write("));
                    assert!(!win.contains("define internal i64 @write("));
                    assert!(!win.contains("declare i32 @_write("));
                }
            }
        }
    }

    #[test]
    fn pb14_standalone_wasm_prunes_unreached_public_functions_and_keeps_object_roots() {
        let user = [
            (
                "Lib.tz",
                "def used :: i64 -> i64 = \\x -> x + 1\ndef unused :: i64 -> i64 = \\x -> x * 99\nexport def exported :: i64 -> i64 = \\x -> used x\n",
            ),
            ("Main.tz", "Lib.used 41\n"),
        ];
        let module = crate::analyze_modules(&user).unwrap();
        let sources: Vec<TrapSource<'_>> = user
            .iter()
            .copied()
            .map(|(path, text)| TrapSource { path, text })
            .collect();
        let options = EmitOptions {
            entry: Entry::Library,
            wasm: true,
            wasm_simd128: true,
            debug_output: false,
            runtime_objects: false,
            allocator: Allocator::System,
            f16: F16Path::Soft,
        };
        let standalone = emit_wasm_build(
            &module,
            options,
            &sources,
            None,
            false,
            false,
            false,
            false,
            false,
            true,
            false,
            false,
            &|_| TrapNumbering::Dense,
            WasmNotes::default(),
        )
        .unwrap()
        .0;
        assert!(standalone.ir.contains("@tz.fn.Lib.used("));
        assert!(standalone.ir.contains("@tz_exported("));
        assert!(!standalone.ir.contains("@tz.fn.Lib.unused("));

        let object_ir = emit_with_options(&module, options).unwrap();
        assert!(object_ir.contains("@tz.fn.Lib.unused("));
    }

    #[test]
    fn pb14_wasm_mega_caller_marks_large_callees_noinline_without_touching_small_helpers() {
        let mut text = String::new();
        for m in 0..8 {
            for f in 0..8 {
                let _ = writeln!(
                    text,
                    "private def h_{m}_{f} :: i64 -> i64 = \\x -> ((x * 31 + {m}) + ({f} * 17)) - (x / 2)"
                );
            }
            let _ = writeln!(text, "def big_{m} :: i64 -> i64 = \\seed ->");
            text.push_str("    let mut s = seed\n");
            for f in 0..8 {
                let _ = writeln!(text, "    s = h_{m}_{f} s + h_{m}_{f} (s + 1)");
            }
            text.push_str("    s\n");
        }
        text.push_str("export def total :: i64 -> i64 = \\seed ->\n    let mut acc = 0\n");
        for m in 0..8 {
            let _ = writeln!(text, "    acc = acc + big_{m} seed");
        }
        text.push_str("    acc\n");

        let module = crate::analyze(&text).unwrap();
        let wasm_ir = emit_target(&module, Entry::Library, true).unwrap();
        let native_ir = emit_target(&module, Entry::Library, false).unwrap();
        for m in 0..8 {
            let header = format!("@tz.fn.Main.big_{m}(");
            let wasm_line = wasm_ir
                .lines()
                .find(|line| line.starts_with("define internal ") && line.contains(&header))
                .unwrap();
            assert!(
                wasm_line.contains(" noinline "),
                "expected noinline on large WASM callee: {wasm_line}"
            );
            let native_line = native_ir
                .lines()
                .find(|line| line.starts_with("define internal ") && line.contains(&header))
                .unwrap();
            assert!(!native_line.contains(" noinline "));
        }
        let small_line = wasm_ir
            .lines()
            .find(|line| {
                line.starts_with("define internal ") && line.contains("@tz.fn.Main.h_0_0(")
            })
            .unwrap();
        assert!(
            !small_line.contains(" noinline"),
            "small helpers stay inlineable: {small_line}"
        );
    }

    /// A program with lambdas and strings, for the tests of PB22.
    const PB22_SOURCE: &str = "def run :: i64u -> i64u = \\seed ->\n    let offset = seed % 7\n    let add = \\value -> value + offset\n    add (add seed)\n\ndef main :: unit -> i32 = \\() ->\n    let text = \"n\" + str (run 5i64u)\n    do! IO.puts text\n    0\n";

    fn names(ir: &str) -> Option<crate::runtime_cache::RuntimeSymbols> {
        Some(crate::runtime_cache::RuntimeSymbols::collect(ir))
    }

    #[test]
    fn finished_emission_matches_the_passes_it_replaces() {
        // PB22: what the driver did to the whole text afterwards, the emitter does as it writes the text, and the
        // names that it returns are the names of that text.
        let module = checked(PB22_SOURCE);
        let sources = [TrapSource {
            path: "Main.tz",
            text: PB22_SOURCE,
        }];
        let native = EmitOptions {
            entry: Entry::Console,
            wasm: false,
            debug_output: false,
            runtime_objects: false,
            wasm_simd128: false,
            allocator: Allocator::System,
            f16: F16Path::Soft,
        };
        let suppress = Finish {
            suppress_closure_inlining: true,
            ..Finish::default()
        };
        let (plain, symbols) = emit_finished(&module, native, Finish::default()).unwrap();
        assert!(plain.contains(" alwaysinline"));
        assert_eq!(symbols, names(&plain));
        let (stripped, symbols) = emit_finished(&module, native, suppress).unwrap();
        assert_eq!(stripped, without_closure_inlining(plain));
        assert_eq!(symbols, names(&stripped));
        for optimized in [false, true] {
            let debug = |finish| {
                emit_with_debug_info_finished(
                    &module,
                    native,
                    &sources,
                    optimized,
                    false,
                    &|_| TrapNumbering::Dense,
                    finish,
                )
                .unwrap()
            };
            let (output, symbols) = debug(suppress);
            assert_eq!(
                output.ir,
                without_closure_inlining(debug(Finish::default()).0.ir)
            );
            assert_eq!(symbols, names(&output.ir));
        }
        let traps = |finish| {
            emit_with_trap_info_finished(
                &module,
                native,
                &sources,
                &|_| TrapNumbering::Dense,
                finish,
            )
            .unwrap()
            .ir
        };
        assert_eq!(
            traps(suppress),
            without_closure_inlining(traps(Finish::default()))
        );
        // The notes of a WebAssembly build open the text, the one of simd128 first.
        let wasm = EmitOptions {
            wasm: true,
            ..native
        };
        let (bare, _) = emit_finished(&module, wasm, Finish::default()).unwrap();
        let simd128 = "; wasm-feature: simd128; compile this IR with -msimd128\n";
        let tail_call = "; wasm-feature: tail-call; compile this IR with -mtail-call\n";
        for (notes, text) in [
            (
                WasmNotes {
                    simd128: true,
                    tail_call: false,
                },
                simd128.to_owned(),
            ),
            (
                WasmNotes {
                    simd128: false,
                    tail_call: true,
                },
                tail_call.to_owned(),
            ),
            (
                WasmNotes {
                    simd128: true,
                    tail_call: true,
                },
                format!("{simd128}{tail_call}"),
            ),
        ] {
            let finish = Finish {
                notes,
                ..Finish::default()
            };
            let (noted, symbols) = emit_finished(&module, wasm, finish).unwrap();
            assert_eq!(noted, format!("{text}{bare}"));
            assert_eq!(symbols, names(&noted));
            // The size that chooses the numbering of the trap sites leaves the notes out, as before PB22, when the
            // driver added them after the instrumentation.
            let sizes = std::cell::RefCell::new(Vec::new());
            let numbering = |bytes: usize| {
                sizes.borrow_mut().push(bytes);
                TrapNumbering::Dense
            };
            for finish in [Finish::default(), finish] {
                let traced =
                    emit_with_trap_info_finished(&module, wasm, &sources, &numbering, finish)
                        .unwrap();
                assert_eq!(traced.ir.starts_with(&text), finish.notes == notes);
                emit_with_debug_info_finished(
                    &module, wasm, &sources, false, true, &numbering, finish,
                )
                .unwrap();
                emit_wasm_build(
                    &module,
                    wasm,
                    &sources,
                    None,
                    true,
                    false,
                    false,
                    false,
                    notes.tail_call,
                    false,
                    false,
                    false,
                    &numbering,
                    finish.notes,
                )
                .unwrap();
            }
            let sizes = sizes.into_inner();
            assert_eq!(sizes.len(), 6);
            assert_eq!(sizes[..3], sizes[3..], "{notes:?}");
        }
    }

    #[test]
    fn line_searches_agree_with_lines() {
        for text in [
            "", "a", "a\n", "b\nab\n", "ab\nb", "b\r\nx", "xb\nbx\n", "b\rb\n", "a\nb\r",
            "a\n\nb\n",
        ] {
            for line in ["a", "b", "ab", "x"] {
                assert_eq!(
                    has_line(text, line),
                    text.lines().any(|candidate| candidate == line),
                    "{text:?} {line:?}"
                );
            }
        }
        assert_eq!(lines_holding("a x\nb\nx x\n", "x"), [0..4, 6..10]);
        assert_eq!(
            lines_holding("x", "x"),
            vec![std::ops::Range { start: 0, end: 1 }]
        );
    }

    #[test]
    fn repeated_declarations_leave_once() {
        // The lines of the text, without a `declare` line whose symbol a line above declares, as before PB22.
        let reference = |ir: &str| {
            let mut declarations = BTreeSet::new();
            let mut output = ir
                .lines()
                .filter(|line| {
                    !line.starts_with("declare ")
                        || declarations.insert(
                            line.split_once('@')
                                .unwrap()
                                .1
                                .split('(')
                                .next()
                                .unwrap()
                                .to_owned(),
                        )
                })
                .collect::<Vec<_>>()
                .join("\n");
            output.push('\n');
            output
        };
        for text in [
            "declare i64 @f(i64)\ndefine i64 @g() {\n  ret i64 0\n}\ndeclare i64 @f(i64)\ndeclare void @h()\n",
            "declare i64 @f(i64)\r\ndeclare i64 @f(i64)\r\n",
            "x\ndeclare i64 @f(i64)\ndeclare i64 @f(i64)",
            "no declarations\n",
            " declare i64 @f(i64)\ndeclare i64 @f(i64)\ndeclare i64 @f(i64)\n",
            "declare i64 @f\ndeclare i64 @f(i64)\n",
        ] {
            assert_eq!(
                without_repeated_declarations(text.to_owned()),
                reference(text),
                "{text:?}"
            );
        }
    }

    #[test]
    fn switching_net_imports_keep_the_names_of_the_text() {
        let ir = "declare i64 @tsuzuri_net_open(ptr, i32)\ndeclare void @tsuzuri_net_close(i64)\n\
                  define i64 @f() {\n  %r = call i64 @tsuzuri_net_open(ptr null, i32 0)\n  ret i64 %r\n}";
        let mut text = ir.to_owned();
        let mut symbols = names(ir).unwrap();
        with_switching_net_imports_in_place(&mut text, Some(&mut symbols));
        assert_eq!(Some(symbols), names(&text));
        assert!(text.starts_with(
            "declare i64 @tz.jspi.net.open(ptr, i32) \"wasm-import-module\"=\"tsuzuri_net\" \"wasm-import-name\"=\"open\"\n\
             declare void @tz.jspi.net.close(i64) \"wasm-import-module\"=\"tsuzuri_net\" \"wasm-import-name\"=\"close\"\n\
             define i64 @f() {\n"
        ));
        // The wrappers follow the text, which gets a line end first.
        assert!(text.contains("  ret i64 %r\n}\ndefine hidden i64 @tsuzuri_net_open(ptr %a0, i32 %a1) noinline nounwind {\n"));
        assert!(
            text.contains("define hidden void @tsuzuri_net_close(i64 %a0) noinline nounwind {\n")
        );
        assert!(text.ends_with("  ret void\n}\n"));
    }

    #[test]
    fn gpu_host_edits_the_declarations_in_place() {
        let ir = "declare i32 @tsuzuri_gpu_open(i32, i32)\ndefine i32 @f() {\n  %r = call i32 @tsuzuri_gpu_open(i32 0, i32 0)\n  ret i32 %r\n}\n";
        for webgpu in [false, true] {
            let mut text = ir.to_owned();
            let mut symbols = names(ir).unwrap();
            with_wasm_gpu_host_in_place(&mut text, webgpu, Some(&mut symbols));
            assert_eq!(text, with_wasm_gpu_host(ir.to_owned(), webgpu));
            assert_eq!(Some(symbols), names(&text));
            assert_eq!(text.contains("\"wasm-import-name\"=\"open\""), webgpu);
            assert_eq!(
                text.contains("define internal i32 @tsuzuri_gpu_open("),
                !webgpu
            );
        }
        // A text that names no GPU function is not searched.
        let plain = "declare i32 @other(i32, i32)\n";
        let mut text = plain.to_owned();
        with_wasm_gpu_host_in_place(&mut text, true, names(plain).as_mut());
        assert_eq!(text, plain);
    }

    #[test]
    fn pb28_unreached_functions_do_not_change_emitted_ir() {
        // PB28 Phase 1: adding unreached functions that specialize generics, lift lambdas,
        // instantiate type classes, reference static constants, use anonymous unions, or drop
        // user Drop types must leave the emitted IR of native executables, standalone WASM
        // modules, and test runners byte-for-byte identical across debug and trap-info modes.
        let kept_lib = "\
record Pair<'a, 'b> { left: 'a, right: 'b }

record Guard { id: i64 }

instance Drop<Guard> {
    fn drop _g = ()
}

record UnusedGuard<'a> { value: 'a }

instance Drop<UnusedGuard<'a>> {
    fn drop _g = ()
}

const Base: [i64] = [3, 5, 8]

def id :: 'a -> 'a = \\x -> x

def compute :: i64 -> i64 = \\n ->
    let f = \\k -> k + Base[1]
    let pair = Pair { left: id (f n), right: id \"ok\" }
    let g = Guard { id: pair.left }
    g.id + String.len pair.right
";
        let unreached_extra = "\
def dead_one :: i64 -> i64 = \\x ->
    let bump = \\v -> v * 7 + Base[0]
    let u: (i64 | string) = if x > 0 then bump x else \"zero\"
    let dg = UnusedGuard { value: Pair { left: x, right: true } }
    let _ = id true
    let _ = id [1i64, 2i64]
    let len = match u with
        | :? i64 as n -> n
        | :? string as s -> String.len s
    len + dg.value.left

def dead_two :: string -> string = \\s ->
    let wrap = \\t -> id t + \"!\"
    wrap s
";
        let main_source = "\
def main :: unit -> i32 = \\() ->
    do! IO.puts (str (Lib.compute 4))
    0

export def entry_val :: i64 -> i64 = \\n -> Lib.compute n

test \"checks compute\" =
    assert (Lib.compute 4 == 11)
";
        let reduced_lib = format!("{kept_lib}\n");
        let full_lib = format!("{kept_lib}\n{unreached_extra}");
        let reduced_sources = [("Main.tz", main_source), ("Lib.tz", reduced_lib.as_str())];
        let full_sources = [("Main.tz", main_source), ("Lib.tz", full_lib.as_str())];
        let reduced = crate::analyze_modules(&reduced_sources).unwrap();
        let full = crate::analyze_modules(&full_sources).unwrap();
        fn make_traps<'a>(sources: &[(&'a str, &'a str)]) -> Vec<TrapSource<'a>> {
            sources
                .iter()
                .map(|&(path, text)| TrapSource { path, text })
                .chain(
                    crate::stdlib::sources_for(sources.iter().map(|(_, text)| *text))
                        .into_iter()
                        .map(|(path, text)| TrapSource { path, text }),
                )
                .collect()
        }
        let reduced_traps = make_traps(&reduced_sources);
        let full_traps = make_traps(&full_sources);

        let native_opts = EmitOptions {
            entry: Entry::Console,
            wasm: false,
            wasm_simd128: false,
            debug_output: false,
            runtime_objects: false,
            allocator: Allocator::System,
            f16: F16Path::Soft,
        };
        for debug in [None, Some(false), Some(true)] {
            for trap_info in [false, true] {
                for suppress in [false, true] {
                    let a = emit_native_build_with_inlining(
                        &reduced,
                        native_opts,
                        &reduced_traps,
                        debug,
                        trap_info,
                        suppress,
                        false,
                        false,
                        &|_| TrapNumbering::Dense,
                    )
                    .unwrap()
                    .0;
                    let b = emit_native_build_with_inlining(
                        &full,
                        native_opts,
                        &full_traps,
                        debug,
                        trap_info,
                        suppress,
                        false,
                        false,
                        &|_| TrapNumbering::Dense,
                    )
                    .unwrap()
                    .0;
                    assert_eq!(
                        a.ir, b.ir,
                        "native executable IR differed (debug={debug:?}, trap_info={trap_info}, suppress={suppress})"
                    );
                    assert_eq!(a.trap_sites, b.trap_sites);
                }
            }
        }

        let wasm_opts = EmitOptions {
            entry: Entry::Library,
            wasm: true,
            wasm_simd128: false,
            debug_output: false,
            runtime_objects: false,
            allocator: Allocator::System,
            f16: F16Path::Soft,
        };
        for debug in [None, Some(false)] {
            for trap_info in [false, true] {
                let a = emit_wasm_build(
                    &reduced,
                    wasm_opts,
                    &reduced_traps,
                    debug,
                    trap_info,
                    false,
                    false,
                    false,
                    false,
                    true,
                    false,
                    false,
                    &|_| TrapNumbering::Dense,
                    WasmNotes::default(),
                )
                .unwrap()
                .0;
                let b = emit_wasm_build(
                    &full,
                    wasm_opts,
                    &full_traps,
                    debug,
                    trap_info,
                    false,
                    false,
                    false,
                    false,
                    true,
                    false,
                    false,
                    &|_| TrapNumbering::Dense,
                    WasmNotes::default(),
                )
                .unwrap()
                .0;
                assert_eq!(
                    a.ir, b.ir,
                    "standalone WASM IR differed (debug={debug:?}, trap_info={trap_info})"
                );
                assert_eq!(a.trap_sites, b.trap_sites);
            }
        }

        for wasm in [false, true] {
            let a = emit_test_runner_with(
                &reduced,
                &[0],
                TestRunnerOptions {
                    wasm,
                    debug: (!wasm).then_some((&reduced_traps, false)),
                    trap_sources: (!wasm).then_some(&reduced_traps),
                    ..TestRunnerOptions::default()
                },
            )
            .unwrap();
            let b = emit_test_runner_with(
                &full,
                &[0],
                TestRunnerOptions {
                    wasm,
                    debug: (!wasm).then_some((&full_traps, false)),
                    trap_sources: (!wasm).then_some(&full_traps),
                    ..TestRunnerOptions::default()
                },
            )
            .unwrap();
            assert_eq!(a, b, "test runner IR differed (wasm={wasm})");
        }
    }

    #[test]
    fn pb28_emitted_generic_types_with_dyn_fields_define_tz_dyn() {
        // PB28 review regression: when a kept declaration instantiates a generic record or union
        // whose field or payload holds `dyn` (with no `Dyn.of` in any function), the pruned native
        // and standalone WASM builds must still emit `%tz.dyn = type { ptr, ptr }`.
        let record_case = "\
record Carrier<'a> { marker: 'a, shown: dyn Display }

record Holder { carrier: Carrier<i64> }

def main :: unit -> i32 = \\() -> 0

export def answer :: i64 = 0
";
        let union_case = "\
union DynBox<'a> =
    | Hold of ('a * dyn Display)

record Wrap { boxed: DynBox<i64> }

def main :: unit -> i32 = \\() -> 0

export def answer :: i64 = 0
";
        let native_opts = EmitOptions {
            entry: Entry::Console,
            wasm: false,
            wasm_simd128: false,
            debug_output: false,
            runtime_objects: false,
            allocator: Allocator::System,
            f16: F16Path::Soft,
        };
        let wasm_opts = EmitOptions {
            entry: Entry::Library,
            wasm: true,
            wasm_simd128: false,
            debug_output: false,
            runtime_objects: false,
            allocator: Allocator::System,
            f16: F16Path::Soft,
        };
        for (name, source) in [("record", record_case), ("union", union_case)] {
            let module = crate::analyze(source).unwrap();
            let traps = [TrapSource {
                path: "Main.tz",
                text: source,
            }];
            let native_ir = emit_native_build_with_inlining(
                &module,
                native_opts,
                &traps,
                None,
                false,
                false,
                false,
                false,
                &|_| TrapNumbering::Dense,
            )
            .unwrap()
            .0
            .ir;
            assert!(
                native_ir.contains("%tz.dyn = type { ptr, ptr }"),
                "{name} native IR omitted %tz.dyn definition:\n{native_ir}"
            );
            let wasm_ir = emit_wasm_build(
                &module,
                wasm_opts,
                &traps,
                None,
                false,
                false,
                false,
                false,
                false,
                true,
                false,
                false,
                &|_| TrapNumbering::Dense,
                WasmNotes::default(),
            )
            .unwrap()
            .0
            .ir;
            assert!(
                wasm_ir.contains("%tz.dyn = type { ptr, ptr }"),
                "{name} wasm IR omitted %tz.dyn definition:\n{wasm_ir}"
            );
        }
        // Conversely, a generic record with a `dyn` field that is instantiated only inside an
        // unreached function must not leak `%tz.dyn` into the pruned build.
        let unreached_only_base = "\
record DeadCarrier<'a> { marker: 'a, shown: dyn Display }

def main :: unit -> i32 = \\() -> 0
";
        let unreached_only_full = format!(
            "{unreached_only_base}\n\
def unused :: i64 -> i64 = \\x ->\n\
    let c = DeadCarrier {{ marker: x, shown: Dyn.of x }}\n\
    c.marker\n"
        );
        let base_mod = crate::analyze(unreached_only_base).unwrap();
        let full_mod = crate::analyze(&unreached_only_full).unwrap();
        let base_traps = [TrapSource {
            path: "Main.tz",
            text: unreached_only_base,
        }];
        let full_traps = [TrapSource {
            path: "Main.tz",
            text: &unreached_only_full,
        }];
        let base_ir = emit_native_build_with_inlining(
            &base_mod,
            native_opts,
            &base_traps,
            None,
            false,
            false,
            false,
            false,
            &|_| TrapNumbering::Dense,
        )
        .unwrap()
        .0
        .ir;
        let full_ir = emit_native_build_with_inlining(
            &full_mod,
            native_opts,
            &full_traps,
            None,
            false,
            false,
            false,
            false,
            &|_| TrapNumbering::Dense,
        )
        .unwrap()
        .0
        .ir;
        assert!(!full_ir.contains("%tz.dyn = type"), "{full_ir}");
        assert_eq!(base_ir, full_ir);
    }

    fn emit_with_limits(module: &CheckedModule, limits: Limits) -> (String, SpecializationStats) {
        let concurrency = ConcurrencyTraits::of(module);
        let mut stats = SpecializationStats::default();
        let (ir, _, _, _, _) = emit_program_in(
            module,
            Entry::Library,
            false,
            None,
            false,
            Instrumentation {
                specialization_limits: Some(limits),
                ..Instrumentation::default()
            },
            concurrency,
            Drain::InRequestOrder,
            None,
            &mut stats,
        )
        .unwrap();
        let (ir, stats) = if !stats.exhausted {
            (ir, stats)
        } else {
            stats = SpecializationStats::default();
            let (ir, _, _, _, _) = emit_program_in(
                module,
                Entry::Library,
                false,
                None,
                false,
                Instrumentation {
                    specialization_limits: Some(limits),
                    ..Instrumentation::default()
                },
                concurrency,
                Drain::DepthFirst,
                None,
                &mut stats,
            )
            .unwrap();
            (ir, stats)
        };
        (ir, stats)
    }

    fn function_ir<'a>(ir: &'a str, name: &str) -> &'a str {
        let needle = format!("@{name}(");
        let start = ir
            .lines()
            .scan(0usize, |offset, line| {
                let here = *offset;
                *offset += line.len() + 1;
                Some((here, line))
            })
            .find(|(_, line)| line.starts_with("define ") && line.contains(&needle))
            .map(|(offset, _)| offset)
            .unwrap_or_else(|| panic!("missing function {name}"));
        let rest = &ir[start..];
        let end = rest.find("\n}\n").map(|idx| idx + 3).unwrap_or(rest.len());
        &rest[..end]
    }

    #[test]
    fn specialization_limits_per_body_refuse_in_source_order() {
        let mut source = String::from(
            "def apply :: (i64 -> i64) -> i64 -> i64\n\
             fn apply body value = body value\n\
             def probe :: i64 -> i64\n\
             fn probe offset = {\n\
             let mut total = 0;\n",
        );
        for index in 0..6 {
            writeln!(
                source,
                "total = total + apply (\\x -> x + {index} + offset) {index};"
            )
            .unwrap();
        }
        source.push_str("total\n}\n");
        let module = analyze(&source).unwrap();
        let (ir, stats) = emit_with_limits(
            &module,
            Limits {
                per_body: 4,
                program: 64,
            },
        );
        let probe = function_ir(&ir, "tz.fn.Main.probe");
        let calls: Vec<&str> = probe
            .lines()
            .filter(|line| {
                line.contains("call ")
                    && (line.contains("@tz.specialized.") || line.contains("@tz.fn.Main.apply("))
            })
            .collect();
        assert_eq!(calls.len(), 6, "{probe}");
        for (idx, line) in calls.iter().enumerate() {
            if idx < 4 {
                assert!(line.contains("@tz.specialized."), "call {idx}: {line}");
            } else {
                assert!(line.contains("@tz.fn.Main.apply("), "call {idx}: {line}");
            }
        }
        assert!(!stats.exhausted);
        assert_eq!(stats.refusals.len(), 2, "{stats:?}");
        assert!(
            stats
                .refusals
                .iter()
                .all(|refusal| refusal.limit == RefusalLimit::Body),
            "{stats:?}"
        );
    }

    #[test]
    fn specialization_limits_program_ceiling_completes_first_functions() {
        let mut source = String::from(
            "def step_call :: (i64 -> i64) -> i64 -> i64\n\
             fn step_call f x = f x\n\
             def chain :: (i64 -> i64) -> (i64 -> i64) -> i64 -> i64\n\
             fn chain f g x = step_call g (step_call f x)\n",
        );
        for index in 0..8 {
            writeln!(
                source,
                "def run{index} :: i64 -> i64\n\
                 fn run{index} x = chain (\\a -> a + {index}) (\\b -> b * 2 + {index}) x"
            )
            .unwrap();
        }
        let module = analyze(&source).unwrap();
        let (ir, stats) = emit_with_limits(
            &module,
            Limits {
                per_body: 256,
                program: 3,
            },
        );
        assert!(stats.exhausted);
        assert_eq!(stats.workers, 3);
        assert!(function_ir(&ir, "tz.fn.Main.run0").contains("@tz.specialized."));
        assert!(!function_ir(&ir, "tz.fn.Main.run7").contains("@tz.specialized."));
        assert!(
            !stats.refusals.is_empty()
                && stats
                    .refusals
                    .iter()
                    .all(|refusal| refusal.limit == RefusalLimit::Program),
            "{stats:?}"
        );
        let (again_ir, again_stats) = emit_with_limits(
            &module,
            Limits {
                per_body: 256,
                program: 3,
            },
        );
        assert_eq!(ir, again_ir);
        assert_eq!(stats, again_stats);
    }

    #[test]
    fn specialization_limits_parallel_and_sequential_agree() {
        let mut source = String::from(
            "def apply :: (i64 -> i64) -> i64 -> i64\n\
             fn apply body value = body value\n",
        );
        for index in 0..70 {
            writeln!(
                source,
                "def f{index} :: i64 -> i64\n\
                 fn f{index} x = apply (\\v -> v + {index}) (x + 1) + apply (\\v -> v + {index} + 100) x + apply (\\v -> v + {index} + 200) x"
            )
            .unwrap();
        }
        let module = analyze(&source).unwrap();
        let limits = Limits {
            per_body: 2,
            program: 1024,
        };
        let (seq_ir, seq_stats) = emit_with_limits(&module, limits);
        let (par_ir, par_stats) = {
            let _cli = crate::parallel::CommandLineScope::enter();
            emit_with_limits(&module, limits)
        };
        assert_eq!(par_ir, seq_ir);
        assert_eq!(par_stats, seq_stats);
        assert_eq!(par_stats.refusals.len(), 70);
        assert!(
            par_stats
                .refusals
                .iter()
                .all(|refusal| refusal.limit == RefusalLimit::Body)
        );
    }

    #[test]
    fn specialization_limits_preserved_across_nested_parallel_emitter() {
        let source = "\
            def apply :: (i64 -> i64) -> i64 -> i64
            fn apply body value = body value
            def run :: i64 -> i64
            fn run x =
                let a = apply (\\v -> v + 1) x
                let b = apply (\\v -> v + 2) x
                let xs = Parallel.map (\\i -> i + 1) [1, 2, 3, 4]
                let c = apply (\\v -> v + 3) (a + b + xs[0])
                c";
        let module = analyze(source).unwrap();
        let (ir, stats) = emit_with_limits(
            &module,
            Limits {
                per_body: 2,
                program: 1024,
            },
        );
        assert!(
            ir.contains("@tz.parallel.chunk."),
            "expected nested parallel emitter:\n{ir}"
        );
        assert!(
            stats
                .refusals
                .iter()
                .any(|refusal| refusal.limit == RefusalLimit::Body),
            "expected third distinct specialization after Parallel.map to hit body limit: {stats:?}"
        );
    }

    #[test]
    fn list_cons_tail_handoff_survives_last_use_budget_exhaustion() {
        let mut lines = vec![
            "def f :: own [|string|] -> i64 -> [|string|] = \\xs flag ->".to_owned(),
            "    let mut k = 0".to_owned(),
        ];
        // Nest 12 `while` loops: each runs `loop_round` up to 3 times (initial empty head, fixpoint,
        // recording), so `LastUses::BUDGET` (100,000 visits) is exhausted cleanly in milliseconds.
        const DEPTH: usize = 12;
        for level in 0..DEPTH {
            let indent = "    ".repeat(level + 1);
            lines.push(format!("{indent}while flag < 0 do"));
        }
        lines.push(format!("{}k = k + 2", "    ".repeat(DEPTH + 1)));
        lines.extend([
            "    let _ = k".to_owned(),
            "    match xs with".to_owned(),
            "        | [||] -> xs".to_owned(),
            "        | _ :: rest -> rest".to_owned(),
            "f [|\"a\", \"b\"|] 0".to_owned(),
        ]);
        let body = lines.join("\n");
        let module = crate::analyze_with_edition(&body, crate::syntax::Edition::E2027).unwrap();
        let function = module.functions.iter().find(|f| f.name == "f").unwrap();
        // Force enough branches inside a loop if needed, confirming `LastUses` exhausts its budget.
        assert!(
            last_use::LastUses::with_budget(function, &module, true, last_use::BUDGET).is_none(),
            "test function must exhaust LastUses budget"
        );
        let ir = emit(&module, Entry::Console).unwrap();
        let f_ir = function_ir(&ir, "tz.fn.Main.f");
        assert!(
            f_ir.contains("store %tz.list zeroinitializer"),
            "expected owning non-Copy tail handoff to zero the moved subject slot:\n{f_ir}"
        );
    }

    #[test]
    fn gd66_all_parse_buffers_match_to_ascii_limit() {
        let source = r#"
def parse_all :: ref string -> bool = \s ->
    let a: Maybe<f16> = Parse.parse s
    let b: Maybe<f32> = Parse.parse s
    let c: Maybe<f64> = Parse.parse s
    let d: Maybe<f128> = Parse.parse s
    let e: Maybe<d32> = Parse.parse s
    let f: Maybe<d64> = Parse.parse s
    let g: Maybe<d128> = Parse.parse s
    let h: Maybe<fix64<2>> = Parse.parse s
    let i: Maybe<fix128<2>> = Parse.parse s
    let j: Maybe<r64> = Parse.parse s
    let k: Maybe<r128> = Parse.parse s
    Maybe.is_some (ref a) && Maybe.is_some (ref b) && Maybe.is_some (ref c)
        && Maybe.is_some (ref d) && Maybe.is_some (ref e) && Maybe.is_some (ref f)
        && Maybe.is_some (ref g) && Maybe.is_some (ref h) && Maybe.is_some (ref i)
        && Maybe.is_some (ref j) && Maybe.is_some (ref k)
export def run :: ref string -> bool = \s -> parse_all s
"#;
        let module = crate::analyze(source).unwrap();
        let ir = emit(&module, Entry::Library).unwrap();
        let mut count = 0usize;
        for chunk in ir.split("\ndefine ").skip(1) {
            let header = chunk.lines().next().unwrap_or("");
            if header.contains("@tz.builtin.parse.") {
                count += 1;
                let body = chunk.split("\n}\n").next().unwrap_or(chunk);
                assert!(
                    body.contains("%buffer = alloca [4096 x i8], align 16"),
                    "parse helper buffer must be 4096 bytes:\ndefine {header}\n{body}"
                );
                assert!(
                    !body.contains("%buffer = alloca [1024 x i8]"),
                    "parse helper must not use 1024-byte buffer:\ndefine {header}\n{body}"
                );
            }
        }
        assert_eq!(count, 11, "expected all 11 Parse helpers in IR");
    }

    #[test]
    fn windows_debug_write_preserves_free_context_argument() {
        let ir = "\
define internal void @tz.debug.write(%tz.utf8string %text, i32 %tz.context) nounwind {
entry:
  %data = extractvalue %tz.utf8string %text, 0
  call void @tz.free(ptr %data, i32 %tz.context)
  ret void
bad:
  %tz.trap.0 = add i32 %tz.context, 1
  call void @tz.trap.report(i32 %tz.trap.0)
  call void @llvm.trap()
  unreachable
}
";
        let (out, replaced) = super::replace_windows_debug_write(ir.to_string());
        assert!(replaced);
        assert!(out.contains(
            "define internal void @tz.debug.write(%tz.utf8string %text, i32 %tz.context) nounwind {"
        ));
        assert!(out.contains("  call void @tz.free(ptr %data, i32 %tz.context)\n"));
        assert!(!out.contains("  call void @tz.free(ptr %data)\n"));
    }

    #[test]
    fn gd29_windows_extern_deduplicates_runtime_declarations() {
        let names = [
            (
                "RaiseFailFastException",
                "i64 -> i64 -> i32u -> unit",
                "f 0 0 1i32u",
            ),
            ("GetStdHandle", "i32 -> i64", "let _ = f (-11i32)"),
            (
                "WriteFile",
                "i64 -> i64 -> i32u -> i64 -> i64 -> i32",
                "let _ = f 0 0 0i32u 0 0",
            ),
            ("OutputDebugStringW", "i64 -> unit", "f 0"),
            (
                "MultiByteToWideChar",
                "i32 -> i32 -> i64 -> i32 -> i64 -> i32 -> i32",
                "let _ = f 0 0 0 0 0 0",
            ),
            ("_get_osfhandle", "i32 -> i64", "let _ = f 0"),
            (
                "_set_thread_local_invalid_parameter_handler",
                "i64 -> i64",
                "let _ = f 0",
            ),
            ("SetThreadStackGuarantee", "i64 -> i32", "let _ = f 0"),
            (
                "AddVectoredExceptionHandler",
                "i32 -> i64 -> i64",
                "let _ = f 1 0",
            ),
        ];
        let _plat = crate::target::PlatformScope::enter(crate::target::Platform::new(Some(
            crate::target::Triple::X86_64WindowsMsvc,
        )));
        for (sym, sig, call) in names {
            for debug_on in [false, true] {
                for trap_info in [false, true] {
                    for executable in [false, true] {
                        let dbg = if debug_on {
                            "    Debug.print (ref \"x\")\n"
                        } else {
                            ""
                        };
                        let source = if executable {
                            format!(
                                "@link(\"kernel32\")\nextern \"{sym}\" def f :: {sig}\ndef main :: unit -> i32 = \\() ->\n    {call}\n{dbg}    1 / 0\n"
                            )
                        } else {
                            format!(
                                "@link(\"kernel32\")\nextern \"{sym}\" def f :: {sig}\nexport def run :: i32 -> i32\nfn run x =\n    if x < 0 then\n        {call}\n{dbg}    10 / x\n"
                            )
                        };
                        let module = analyze(&source).unwrap();
                        let entry = if executable {
                            Entry::Console
                        } else {
                            Entry::Library
                        };
                        let opts = EmitOptions {
                            entry,
                            wasm: false,
                            debug_output: false,
                            runtime_objects: false,
                            wasm_simd128: false,
                            allocator: Allocator::System,
                            f16: F16Path::Soft,
                        };
                        let instrumented = if trap_info {
                            let sources = [TrapSource {
                                path: "Main.tz",
                                text: &source,
                            }];
                            emit_with_trap_info(&module, opts, &sources).unwrap().ir
                        } else {
                            emit_with_options(&module, opts).unwrap()
                        };
                        let out = windows_abi(instrumented, &module, executable);
                        assert!(
                            out.lines().any(|line| {
                                line.starts_with("declare dllimport ")
                                    && line.contains(&format!("@{sym}("))
                            }),
                            "{sym} debug={debug_on} trap={trap_info} exe={executable}: user dllimport missing:\n{out}"
                        );
                        let dups = duplicate_declarations(&out);
                        assert!(
                            dups.is_empty(),
                            "{sym} debug={debug_on} trap={trap_info} exe={executable}: duplicates {dups:?}\n{out}"
                        );
                    }
                }
            }
        }
    }
}
