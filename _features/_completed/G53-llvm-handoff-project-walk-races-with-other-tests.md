# G53: `llvm_handoff::pruning_keeps_the_ir_of_every_project_valid` が、プロジェクトのディレクトリの走査中に消えたディレクトリで落ちることがある

| 項目 | 内容 |
| --- | --- |
| ID | G53 |
| 優先度 | P3（テストの不安定さ。コンパイラの出力には関係しない。全体の `cargo nextest run --locked --workspace` が 1 件の失敗で終わり、流し直しになる） |
| 規模 | S（`tests/llvm_handoff.rs` の走査、または走査される場所に一時ディレクトリを作るテストの側） |
| 依存 | – |
| 後続 | – |
| 関連 | [PB03](../../_perfs/_completed/PB03-llvm-handoff.md) |
| 状態 | done（2026-12-04） |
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

- [x] 消えたディレクトリと、それを作った側を記録する（「原因」）。
- [x] このテストが、走査中の知識グラフの発行で落ちない。全体の `cargo nextest run --locked --workspace` の繰り返しは 1 回だけ実行し、残りは、原因の競合を意図して起こす再現試験 20 回に置き換えた（「実装と検証」。全体の実行は 1 回に約 19 分かかり、競合は発行と走査の時刻が重なった回にしか起きないので、回数を重ねても起きなかった回と区別できない）。

## 原因（2026-12-04 に再現して確認）

- 消えたディレクトリは、知識グラフ（G27）の発行のステージングである。再現した失敗の文面は `…/benchmarks/control/target/tz/.tsuzuri-64640-0/previous-0/brief: No such file or directory (os error 2)` で、panic の位置は起票時と同じ `tests/llvm_handoff.rs:475`（`sorted_entries`）と `:655`（scoped thread）だった。
- 作る側はコンパイラ自身である。プロジェクトをその場で解析するコマンドは、既定でそのプロジェクトの `target/tz/kg` に知識グラフを書く。`kg::write::publish`（`src/kg/write.rs`）は、`target/tz/` の中に一時ディレクトリ `.tsuzuri-<pid>-<n>` を作り、その中の `next/` にファイルを書き、古い `kg` を `previous-<n>/` へ移してから `next/` を `kg` に改名し、最後に一時ディレクトリを削除する。
- 同じ `cargo nextest` の実行の中でこのコマンドを実行するのは、主に `tests/common/ir_scan.rs` の `emit`（`tsuzuri build <dir> --emit llvm --trap-info`）である。`effects_trap::ir_trap_sites_are_covered_by_the_rule_*` と `effects_alloc_conservative::rule_is_at_least_as_conservative_as_the_ir_*` の各スライスが、`examples/` と `tests/fixtures/` の `Main.tz` を持つ全プロジェクトに対して、その場で実行する。新しい worktree での全体の実行 1 回の後、`examples/` の 9 個と `tests/fixtures/` の 174 個のプロジェクトに `target/tz/kg` ができていた（発行の印の `publication` の pid はプロジェクトごとに異なり、別々のプロセスの発行である）。知識グラフは、ソースとコンパイラが変わらなければ書き直さないので、コンパイラを作り直した後の最初の実行で発行が集中する。
- 走査の側（`project_sources`）は、プロジェクトの下のすべてのディレクトリを再帰で読んでいた。`target/tz/` の一覧に出たステージングを、`is_dir()` で確かめてから `read_dir` で読むまでの間に、発行の側が改名か削除を終えると `NotFound` になる。
- コンパイラのモジュールの探索（`src/driver/project.rs` の `collect_sources`）は、`.` で始まる名前と、知識グラフの印（`.tsuzuri-kg`）を持つディレクトリを読まない。テストの走査だけが、生成物まで読んでいた。

## 実装と検証（2026-12-04）

- 「進め方」の 2 のうち、作る場所を移す案は採らなかった。作る側はテストの一時ディレクトリではなく、コンパイラの既定の出力先（G27 の `target/tz/kg`）である。
- `tests/llvm_handoff.rs` の `sorted_entries`（`project_directories` と `project_sources` の両方が使う）を 2 点変えた。
  - `read_dir` の失敗の文面に、ディレクトリのパスを出す（「進め方」の 1）。
  - `.` で始まる名前と `target` を一覧から除く。`target` を除くのは `tests/copy_inventory.rs`・`tests/effects_alloc_conservative.rs`・`tests/mcp_knowledge.rs` の走査と同じで、`.` で始まる名前を除くのは `tests/copy_inventory.rs` とコンパイラのモジュールの探索と同じである。
- 消えたディレクトリを読み飛ばす形（`NotFound` の無視）にはしていない。走査が読むのは、リポジトリが管理するパスだけになった。それが消えるのは異常なので、パスを添えて失敗する。
- プロジェクトの集合は変わらない。`git ls-files examples tests/fixtures benchmarks` に、`.` で始まる名前か `target` を経路に含むファイルは 0 件である。変更の前後で、3 つのスライスの出力は同じだった（137・134・123 個のプログラム、411・401・367 回のビルド）。
- 回帰テスト `llvm_handoff::the_sources_of_a_project_leave_out_generated_directories` を足した（Copilot のレビューの指摘）。一時ディレクトリのプロジェクトに `Main.tz`・`Geometry/Point.tz` と、`target/tz/kg/`・`target/tz/.tsuzuri-1-0/next/`・`.tsuzuri-1-1/` の下のソースを置き、`project_sources` が前の 2 つだけを返すことを確かめる。除外を外すと 5 つを返して失敗する（確認済み）。時刻の重なりに依らない。
- 再現試験: 4 つのプロセスが `examples/hello`・`examples/control`・`examples/point`・`tests/fixtures/kg_basic`・`tests/fixtures/unions`・`benchmarks/control`・`benchmarks/apps` に `tsuzuri kg build <dir> --force` を繰り返す間に、`cargo nextest run --locked --test suite_codegen llvm_handoff::pruning_keeps` を繰り返した（macOS arm64、M1 Max。ほかの 2 つの worktree のビルドとテストが同時に動いていた）。
  - 変更前（パスの表示だけを足した状態）: 6 回のうち 1 回が、上の文面で失敗した。
  - 変更後: 20 回のうち 20 回が成功した。
- `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings` が成功。全体の `cargo nextest run --locked --workspace` は 1 回実行し、4,041 件が成功した（4 件は skip。回帰テストを足す前の状態）。回帰テストを足した後は、`cargo nextest run --locked --test suite_codegen llvm_handoff::` の 16 件が成功した。
- コンパイラ・生成コード・診断は変えていない。`docs/language.md` と言語リファレンス（Tsuzuri-Reference）に、更新するページはない。
- 変更したファイル: `tests/llvm_handoff.rs`、このチケット、`_features/README.md`。
