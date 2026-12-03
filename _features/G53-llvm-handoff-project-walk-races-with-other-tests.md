# G53: `llvm_handoff::pruning_keeps_the_ir_of_every_project_valid` が、プロジェクトのディレクトリの走査中に消えたディレクトリで落ちることがある

| 項目 | 内容 |
| --- | --- |
| ID | G53 |
| 優先度 | P3（テストの不安定さ。コンパイラの出力には関係しない。全体の `cargo nextest run --locked --workspace` が 1 件の失敗で終わり、流し直しになる） |
| 規模 | S（`tests/llvm_handoff.rs` の走査、または走査される場所に一時ディレクトリを作るテストの側） |
| 依存 | – |
| 後続 | – |
| 関連 | [PB03](../_perfs/_completed/PB03-llvm-handoff.md) |
| 状態 | todo |
| 起票 | 2026-12-03（PB23 の最終の検証で観測。PB23 のブランチ `b69bebcf`（`main` の `8b1be958` の上）、macOS arm64、共有機で 1 分の load average は 130〜160） |
| 主な影響ファイル | `tests/llvm_handoff.rs` |

## 観測

- `cargo nextest run --locked --workspace` の 1 回で、`tsuzuri::suite_codegen llvm_handoff::pruning_keeps_the_ir_of_every_project_valid_1_of_3` が落ちた（3,991 件のうち、この 1 件だけ）。同じブランチの数時間前の全体の実行（3,990 件）と、このテストだけの再実行では通った。
- 失敗の内容: `tests/llvm_handoff.rs:475` の `std::fs::read_dir(directory).unwrap()`（`sorted_entries`）が `Os { code: 2, kind: NotFound }` で panic し、`:655` の scoped thread の panic になった。
- このテストは `examples/`・`tests/fixtures/`・`benchmarks/` の下を 2 段まで走査する（`project_directories`）。親の一覧に出たディレクトリを、次の `read_dir` の前に `is_dir()` で確かめてから読む。

## 推定される原因（確かめていない）

- 同時に動く別のテスト（または同じ worktree で動く別の作業）が、走査される 3 つのディレクトリの下に、短い時間だけ存在するディレクトリを作って消している。親の一覧と `is_dir()` の後、`read_dir` の前に消えると `NotFound` になる。どのディレクトリが消えたかは、panic の文面に出ないので分かっていない。
- PB23 の変更（`build` の `--debug-map`）は、この 3 つのディレクトリに何も書かない。

## 進め方

1. `sorted_entries` の失敗にディレクトリのパスを出して、消えたディレクトリを特定する。
2. 走査される場所に一時ディレクトリを作るテストがあれば、作る場所を `target/` か OS の一時ディレクトリに移す。なければ、走査の側で、一覧の後に消えたディレクトリを読み飛ばす（プロジェクトの集合がテストの実行中に変わらないことを別に確かめる）。

## 受け入れ条件

- [ ] 消えたディレクトリと、それを作った側を記録する。
- [ ] 全体の `cargo nextest run --locked --workspace` を負荷のある機械で繰り返して、このテストが落ちない（回数を記録する）。
