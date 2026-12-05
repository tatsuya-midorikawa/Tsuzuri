# G64: macOS arm64 の runner で、フロントエンドの解析を実行するテストのプロセスが、メモリーの破損と見られる異常終了をする

| 項目 | 内容 |
| --- | --- |
| ID | G64 |
| 優先度 | P2（2026-11-21〜12-05 に、`targets (darwin-arm64, tests-1)` の完了した 144 回のうち 3 回、別々の検査で起きた。どれも解析の途中のプロセスの異常終了で、コンパイラの解析にメモリーの破損があるなら、言語サーバーと `tsuzuri check` も同じ経路を通る） |
| 規模 | S（次の発生の crash report と標準エラーを読む調査。原因が分かった場合の修正は、その内容で見積もる） |
| 依存 | [G57](_completed/G57-analysis-determinism-test-aborts-without-stderr.md)（理由を CI に残す手順） |
| 後続 | – |
| 関連 | [PB04](../_perfs/_completed/PB04-parallel-frontend.md)（`tsuzuri-frontend` のスレッド）, [PB20](../_perfs/_completed/PB20-dependency-package-analysis-and-object-cache.md)（2 回目と 3 回目の実行が含む、共通の解析の経路の計数の記録） |
| 状態 | todo |
| 起票 | 2026-12-05（G57 の実装で、原因を確定できなかった部分を分けて起票。HEAD `5b98b898`） |
| 承認 | 不要（調査。修正がコンパイラの振る舞いを変える場合は、その内容で判断する） |
| 主な影響ファイル | 未定（原因による。候補は `crates/tsuzuri-diagnostics/src/parallel.rs` と、解析の各段） |

## 現状

[G57](_completed/G57-analysis-determinism-test-aborts-without-stderr.md) の「観測」と「頻度」に記録した 3 回の異常終了の原因は、確定していない。

| 日付 | 実行 | 検査 | 終了 | 標準エラー |
| --- | --- | --- | --- | --- |
| 2026-11-27 | PR #149 | `tsuzuri::capabilities std_table_file_lists_the_88_functions` | 8.1 秒で SIGABRT | `tsuzuri-frontend` のスレッドで、std の安全性の前提の検査 `ptr::offset_from_unsigned requires self >= origin`（`core/src/ptr/non_null.rs:898`）が失敗し、巻き戻さない panic で中止 |
| 2026-12-03 | PR #193 | `tsuzuri tests::examples_and_fixtures_analyze_identically_on_every_thread_count_2_of_2` | 3.9 秒で SIGABRT | なし |
| 2026-12-05 | `main` の `083ef0cd` | `tsuzuri tests::editor_diagnostics_with_the_named_std_modules_are_those_with_every_std_module` | 146.3 秒で SIGABRT | なし |

- workspace の crate は `unsafe_code = "forbid"` を継承するが、この lint は外部の依存には及ばない。`tsuzuri` のテストに入る外部の crate は、`rustc_apfloat`・`serde_json` と、その依存の `bitflags`・`smallvec`・`itoa`・`memchr`・`serde_core`・`zmij` である（HEAD `5b98b898` の `cargo tree --locked -p tsuzuri -e normal,dev`）。workspace の安全な Rust のコードでスライスの反復子の前提が崩れるのは、std、外部の依存、ツールチェーン、実行環境のいずれかの不具合によるメモリーの破損と見るのが自然である。
- GitHub の macOS 15.8.2 の runner で確かめたとおり、libmalloc はヒープの誤り（二重解放など）を検出すると、標準エラーが端末でなければ何も書かずに SIGABRT で終了する（G57）。標準エラーのない 2 回は、この形と一致する。確かめてはいない。
- aarch64-apple-darwin の rustc（1.98）は大きなフレームにスタックのプローブを入れるので、スタックがガードページを飛び越えて別の領域を壊す経路は除外した（G57）。
- Linux と Windows の job では観測していない。

G57 の手順により、次に起きたときは、nextest の出力の標準エラーの節に libmalloc の文（`MallocDebugReport=crash`）が、job のログと artifact `crash-reports-darwin-arm64-tests-1` に crash report（`asi`、シグナルの送り手、全スレッドのバックトレース）が残る。

## 進め方

1. `main` と PR の `targets (darwin-arm64, tests-1)` で次に signal による終了が起きたら、`.github/instructions/ci.instructions.md` の G57 の項のとおりに、nextest の標準エラーと crash report を読む。異常終了したスレッドの関数の列（`malloc_report` か、std の検査か、ほかか）と、ほかのスレッドが実行していた解析の段を記録する。外部の依存の関数が列にあれば、その run の `Cargo.lock` の版と、`cargo tree` の feature の構成も記録する。
2. 手元で、異常終了した検査を libmalloc の検査を強めた条件（`MallocScribble=1`、`MallocGuardEdges=1`、`MallocCheckHeapStart`・`MallocCheckHeapEach`）で繰り返し、再現するかを確かめる。回数と条件を記録する。
3. 原因が分かったら修正し、再現する入力か条件を回帰テストにする。原因がツールチェーンや runner にあった場合は、その報告先と回避策を記録する。
4. 起きないまま `targets (darwin-arm64, tests-1)` の完了が 150 回（G57 の集計の期間の回数）を超えたら、回数を記録して閉じる。

## 受け入れ条件

- [ ] 次の発生の crash report と標準エラーから、異常終了した場所と理由を、このチケットに記録している（起きなかった場合は、4. の回数と結果）。
- [ ] 原因が分かった場合は、修正と回帰テストがある。

## 対象外

- G57 が足した CI の手順の変更（理由が読めない形で起きた場合だけ、このチケットで直す）。
