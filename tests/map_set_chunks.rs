//! Table-model property tests for chunked ordered containers, at both optimization levels.

use std::process::Command;
use tsuzuri::analyze;
use tsuzuri::driver::{Target, TestOptions, run_tests};

#[test]
fn property_tests_pass_at_o0_and_o3() {
    for level in ["-O0", "-O3"] {
        let output = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["test", "tests/fixtures/map_set_chunks", level])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success(),
            "{level}\n{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            stdout.contains("5 passed; 0 failed; 0 ignored"),
            "{level}\n{stdout}"
        );
    }
}

#[test]
fn map_change_preserves_chunk_split_merge_and_head_delete_invariants() {
    let source = r#"test "Map.change splits merges and deletes chunks while maintaining invariants" =
    let mut map: Map<i64, i64> = Map.empty()
    // Ascending beyond_last insertions across chunk boundary (512 -> 2 chunks).
    for k in 0i64 ..< 513 do
        map = Map.change (k * 2) (\_ -> Maybe.Some k) map
    let split_tail_ok = Map.chunk_count (ref map) == 2 && Map.invariants_hold (ref map)
    // Tail single-entry chunk deletion via None -> back to 1 chunk.
    map = Map.change 1024 (\_ -> Maybe.None) map
    let delete_tail_ok = Map.chunk_count (ref map) == 1 && Map.len (ref map) == 512 && Map.invariants_hold (ref map)
    // Interior insertion splits 512-entry chunk into 257 + 256 (2 chunks), then removals trigger shrink/merge.
    map = Map.change 1 (\_ -> Maybe.Some 99) map
    let mid_split_ok = Map.chunk_count (ref map) == 2 && Map.invariants_hold (ref map)
    for idx in 0i64 ..= 255 do
        map = Map.change (2 + idx * 4) (\_ -> Maybe.None) map
    let before_merge = Map.chunk_count (ref map) == 2 && Map.invariants_hold (ref map)
    map = Map.change 0 (\_ -> Maybe.None) map
    let merged_ok = Map.chunk_count (ref map) == 1 && Map.len (ref map) == 256 && Map.invariants_hold (ref map)
    // Drain head chunk completely in a multi-chunk map, then drain remaining entries to empty.
    let mut multi: Map<i64, i64> = Map.empty()
    for k in 0i64 ..< 768 do
        multi = Map.change k (\_ -> Maybe.Some (k + 1)) multi
    for k in 0i64 ..< 512 do
        multi = Map.change k (\_ -> Maybe.None) multi
    let head_del_ok = Map.chunk_count (ref multi) == 1 && Map.len (ref multi) == 256 && Map.invariants_hold (ref multi)
    for k in 512i64 ..< 768 do
        multi = Map.change k (\_ -> Maybe.None) multi
    let empty_ok = Map.is_empty (ref multi) && Map.chunk_count (ref multi) == 0 && Map.invariants_hold (ref multi)
    Test.is_true (split_tail_ok && delete_tail_ok && mid_split_ok && before_merge && merged_ok && head_del_ok && empty_ok)
"#;
    let module =
        analyze(source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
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
            .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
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
