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
    // Ascending beyond_last insertions stay single-layer up to SINGLE_LIMIT (1,024), then split into 3 chunks (512+512+1).
    for k in 0i64 ..< 1024 do
        map = Map.change (k * 2) (\_ -> Maybe.Some k) map
    let single_full_ok = Map.chunk_count (ref map) == 1 && Map.len (ref map) == 1024 && Map.invariants_hold (ref map)
    map = Map.change 2048 (\_ -> Maybe.Some 1024) map
    let split_tail_ok = Map.chunk_count (ref map) == 3 && Map.invariants_hold (ref map)
    // Tail single-entry chunk deletion via None -> 2 chunks (512+512).
    map = Map.change 2048 (\_ -> Maybe.None) map
    let delete_tail_ok = Map.chunk_count (ref map) == 2 && Map.len (ref map) == 1024 && Map.invariants_hold (ref map)
    // Interior insertion on a full 1,024-entry single-layer map splits into 257 + 256 + 512 (3 chunks), then removals merge.
    let mut mid: Map<i64, i64> = Map.empty()
    for k in 0i64 ..< 1024 do
        mid = Map.change (k * 2) (\_ -> Maybe.Some k) mid
    mid = Map.change 1 (\_ -> Maybe.Some 99) mid
    let mid_split_ok = Map.chunk_count (ref mid) == 3 && Map.invariants_hold (ref mid)
    for idx in 0i64 ..= 255 do
        mid = Map.change (2 + idx * 4) (\_ -> Maybe.None) mid
    let before_merge = Map.chunk_count (ref mid) == 3 && Map.invariants_hold (ref mid)
    mid = Map.change 0 (\_ -> Maybe.None) mid
    let merged_ok = Map.chunk_count (ref mid) == 2 && Map.len (ref mid) == 768 && Map.invariants_hold (ref mid)
    // Drain head chunks completely in a multi-chunk map (1,280 -> 3 chunks -> 2 -> 1 -> 0).
    let mut multi: Map<i64, i64> = Map.empty()
    for k in 0i64 ..< 1280 do
        multi = Map.change k (\_ -> Maybe.Some (k + 1)) multi
    let start_multi_ok = Map.chunk_count (ref multi) == 3 && Map.invariants_hold (ref multi)
    for k in 0i64 ..< 512 do
        multi = Map.change k (\_ -> Maybe.None) multi
    let head_del1_ok = Map.chunk_count (ref multi) == 2 && Map.len (ref multi) == 768 && Map.invariants_hold (ref multi)
    for k in 512i64 ..< 1024 do
        multi = Map.change k (\_ -> Maybe.None) multi
    let head_del2_ok = Map.chunk_count (ref multi) == 1 && Map.len (ref multi) == 256 && Map.invariants_hold (ref multi)
    // After returning to 1 chunk, Map.change can grow back up to SINGLE_LIMIT (1,024) as a single layer.
    for k in 0i64 ..< 768 do
        multi = Map.change k (\_ -> Maybe.Some (k + 1)) multi
    let regrow_ok = Map.chunk_count (ref multi) == 1 && Map.len (ref multi) == 1024 && Map.invariants_hold (ref multi)
    for k in 0i64 ..< 768 do
        multi = Map.change k (\_ -> Maybe.None) multi
    for k in 1024i64 ..< 1280 do
        multi = Map.change k (\_ -> Maybe.None) multi
    let empty_ok = Map.is_empty (ref multi) && Map.chunk_count (ref multi) == 0 && Map.invariants_hold (ref multi)
    Test.is_true (single_full_ok && split_tail_ok && delete_tail_ok && mid_split_ok && before_merge && merged_ok && start_multi_ok && head_del1_ok && head_del2_ok && regrow_ok && empty_ok)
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
