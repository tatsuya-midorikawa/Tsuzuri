# G64: macOS arm64 の runner で、フロントエンドの解析を実行するテストのプロセスが、メモリーの破損と見られる異常終了をする

| 項目 | 内容 |
| --- | --- |
| ID | G64 |
| 優先度 | P2（2026-11-21〜12-05 に、`targets (darwin-arm64, tests-1)` の完了した 144 回のうち 3 回、別々の検査で起きた。2026-10-22 にも 1 回あった（「調査の記録（2026-12-06）」）。どれも解析の途中のプロセスの異常終了で、コンパイラの解析にメモリーの破損があるなら、言語サーバーと `tsuzuri check` も同じ経路を通る） |
| 規模 | S（次の発生の crash report と標準エラーを読む調査。原因が分かった場合の修正は、その内容で見積もる） |
| 依存 | [G57](_completed/G57-analysis-determinism-test-aborts-without-stderr.md)（理由を CI に残す手順） |
| 後続 | – |
| 関連 | [PB04](../_perfs/_completed/PB04-parallel-frontend.md)（`tsuzuri-frontend` のスレッド）, [PB20](../_perfs/_completed/PB20-dependency-package-analysis-and-object-cache.md)（2 回目と 3 回目の実行が含む、共通の解析の経路の計数の記録） |
| 状態 | blocked（手順 2 は 2026-12-06 に実施し、手元では再現しなかった。今回の条件の sanitizer も誤りを報告しなかった。手順 1 の次の発生の crash report か、手順 4 の 150 回の完了を待つ。「調査の記録（2026-12-06）」。2026-12-11 に、コンパイラの子プロセスが標準エラーに何も書かずに失敗した候補が 1 回あり、150 回は記録の手順を広げた `main` の run #863 から数え直す。2026-12-23 の時点で 26 回。「判断」の 2026-12-17・2026-12-18・2026-12-23 の項） |
| 起票 | 2026-12-05（G57 の実装で、原因を確定できなかった部分を分けて起票。HEAD `5b98b898`） |
| 承認 | 不要（調査。修正がコンパイラの振る舞いを変える場合は、その内容で判断する） |
| 主な影響ファイル | 未定（原因による。候補は `crates/tsuzuri-diagnostics/src/parallel.rs` と、解析の各段） |

## 現状

[G57](_completed/G57-analysis-determinism-test-aborts-without-stderr.md) の「観測」と「頻度」に記録した 3 回と、2026-12-06 に過去の実行から見つけた 2026-10-22 の 1 回の異常終了の原因は、確定していない。

| 日付 | 実行 | 検査 | 終了 | 標準エラー |
| --- | --- | --- | --- | --- |
| 2026-10-22 | PR（`feat/list-fsharp-compat`） | `cargo test` の `tests/array_fsharp.rs` のテストバイナリ（8 件のうち 5 件の通過の後） | SIGABRT | なし（2026-12-06 に過去の実行から発見） |
| 2026-11-27 | PR #149 | `tsuzuri::capabilities std_table_file_lists_the_88_functions` | 8.1 秒で SIGABRT | `tsuzuri-frontend` のスレッドで、std の安全性の前提の検査 `ptr::offset_from_unsigned requires self >= origin`（`core/src/ptr/non_null.rs:898`）が失敗し、巻き戻さない panic で中止 |
| 2026-12-03 | PR #193 | `tsuzuri tests::examples_and_fixtures_analyze_identically_on_every_thread_count_2_of_2` | 3.9 秒で SIGABRT | なし |
| 2026-12-05 | `main` の `083ef0cd` | `tsuzuri tests::editor_diagnostics_with_the_named_std_modules_are_those_with_every_std_module` | 146.3 秒で SIGABRT | なし |
| 2026-12-11（候補。原因が同じかは確かめていない） | `main` の `cce17115`（run 48888790366 の attempt 1） | `tsuzuri::suite_types effects_trap::ir_trap_sites_are_covered_by_the_rule_6_of_6` が起動した `tsuzuri` の子プロセス（`tests/fixtures/alloc_contracts` の LLVM IR の出力） | 子プロセスが失敗した。終了ステータスは残っていない | なし（子プロセスの標準エラーが空） |

- workspace の crate は `unsafe_code = "forbid"` を継承するが、この lint は外部の依存には及ばない。`tsuzuri` のテストに入る外部の crate は、`rustc_apfloat`・`serde_json` と、その依存の `bitflags`・`smallvec`・`itoa`・`memchr`・`serde_core`・`zmij` である（HEAD `5b98b898` の `cargo tree --locked -p tsuzuri -e normal,dev`）。workspace の安全な Rust のコードでスライスの反復子の前提が崩れるのは、std、外部の依存、ツールチェーン、実行環境のいずれかの不具合によるメモリーの破損と見るのが自然である。
- GitHub の macOS 15.8.2 の runner で確かめたとおり、libmalloc はヒープの誤り（二重解放など）を検出すると、標準エラーが端末でなければ何も書かずに SIGABRT で終了する（G57）。標準エラーのない 3 回（2026-10-22 を含む）は、この形と一致する。確かめてはいない。
- aarch64-apple-darwin の rustc は大きなフレームにスタックのプローブを入れるので、スタックがガードページを飛び越えて別の領域を壊す経路は除外した（G57。手元の rustc 1.98 で確かめた。CI の rustc は、4 回の発生で 1.99.1〜1.100.1 だった）。
- Linux と Windows の job では観測していない。

G57 の手順により、次に起きたときは、nextest の出力の標準エラーの節に libmalloc の文（`MallocDebugReport=crash`）が、job のログと artifact `crash-reports-darwin-arm64-tests-1` に crash report（`asi`、シグナルの送り手、全スレッドのバックトレース）が残る。

## 進め方

1. `main` と PR の `targets (darwin-arm64, tests-1)` で次に signal による終了が起きたら、`.github/instructions/ci.instructions.md` の G57 の項のとおりに、nextest の標準エラーと crash report を読む。異常終了したスレッドの関数の列（`malloc_report` か、std の検査か、ほかか）と、ほかのスレッドが実行していた解析の段を記録する。外部の依存の関数が列にあれば、その run の `Cargo.lock` の版と、`cargo tree` の feature の構成も記録する。検査が起動した `tsuzuri` の子プロセスが、標準エラーに何も書かずに失敗した場合も同じに扱い、検査の失敗メッセージの終了ステータスと、`tsuzuri` 本体の crash report を読む（「判断」の 2026-12-17 の項）。
2. 手元で、異常終了した検査を libmalloc の検査を強めた条件（`MallocScribble=1`、`MallocGuardEdges=1`、`MallocCheckHeapStart`・`MallocCheckHeapEach`）で繰り返し、再現するかを確かめる。回数と条件を記録する。
3. 原因が分かったら修正し、再現する入力か条件を回帰テストにする。原因がツールチェーンや runner にあった場合は、その報告先と回避策を記録する。
4. 起きないまま `targets (darwin-arm64, tests-1)` の完了が 150 回（G57 の集計の期間の回数）を超えたら、回数を記録して閉じる。数え始めの run は、「判断」の 2026-12-17 の項で改めた。

## 調査の記録（2026-12-06）

手順 2 を実施し、CI の過去の実行を集計し直した。原因は確定せず、手順 3 には進めない。手順 1 の次の発生か、手順 4 の回数を待つ。

### CI の発生の再集計

`targets.yml` の run（2026-10-11〜12-05、再実行の回を含む）のうち、darwin-arm64 で Rust のテストを実行する job を数えた。2026-11 の途中までは `targets (darwin-arm64)` の 1 つの job が、その後は `targets (darwin-arm64, tests-1)` が Rust のテストを実行している（2026-10-22 の発生は `cargo test`、G57 の 3 回は nextest の実行）。

| 期間 | 完了した job | signal による終了 |
| --- | --- | --- |
| 2026-10-11〜11-20 | 194 | 1（2026-10-22） |
| 2026-11-21〜12-05（G57 の集計） | 144 | 3 |
| G57 の手順が入った後（2026-12-05 12:58 UTC の run 47522490691 から） | 7 | 0 |

- 2026-10-22 の 1 回: PR（`feat/list-fsharp-compat`、`0e5fb9d1`）の run 39753431365 の 1 回目、job 119739891293。`cargo test` が実行した `tests/array_fsharp.rs` のテストバイナリが、8 件のうち 5 件の通過の後に `signal: 6, SIGABRT` で終了した。標準エラーには何も残っていない。同じ run の 2 回目は通過した。この検査の解析の入口（`analyze`）は `Parallelism::library()` を使う。当時の main（`57fb661b`）でもその既定は逐次（`SEQUENTIAL`）で、`TSUZURI_THREADS` を設定しないこの手順では、PB04 の `tsuzuri-frontend` のスレッドは作られない。libtest は、1 つのプロセスの中の複数のスレッドで検査を同時に実行する。
- 4 回の発生の環境は共通しない。

  | 日付 | rustc | macOS | runner の image |
  | --- | --- | --- | --- |
  | 2026-10-22 | 1.99.1 | 15.7.9 | `macos-15-arm64` 20260907.0337.1 |
  | 2026-11-27 | 1.100.0 | 15.8.2 | 20261118.0550.1 |
  | 2026-12-03 | 1.100.1 | 15.8.2 | 20261130.0572.1 |
  | 2026-12-05 | 1.100.1 | 15.8.2 | 20261130.0572.1 |

- 集計から分かったこと（4 回が同じ原因かは確かめていない。次の 3 つの除外は、4 回が同じ原因である場合に限る。原因が別なら、後の 3 回について rustc 1.100・nextest・PB04 の関与は除外できない）:
  - 同じ原因なら、rustc 1.100 の退行ではない（2026-10-22 は 1.99.1）。
  - 同じ原因なら、nextest に固有ではない（2026-10-22 は `cargo test`）。
  - 同じ原因なら、PB04 の作業スレッド（`tsuzuri-frontend`）に限る問題ではない（2026-10-22 の検査はそのスレッドを作らない）。
  - 4 回に共通するのは、macOS arm64 の runner で、Rust のテストの 1 つのプロセスの中の複数のスレッドが同時に解析をしていたことだけである。
  - 2026-10-11〜11-20 の頻度（194 回のうち 1 回）と 2026-11-21〜12-05 の頻度（144 回のうち 3 回）の差は、回数が少なく、偶然の範囲を出ない。

### 手元での再現（手順 2）

環境: MacBookPro18,2（Apple M1 Max、10 コア、64 GiB）、macOS 27.2.1、rustc 1.98.1（Homebrew）、HEAD `578a5f21`、dev profile。テストバイナリをリポジトリの root から直接、`RUST_MIN_STACK=4194304` と `RUST_BACKTRACE=1` で、表の数ずつ同時に実行した。capabilities の検査は、いまは `suite_types` のテストバイナリに入っている（`capabilities::std_table_file_lists_the_88_functions`）。

| 検査 | 回数（同時実行数） | libmalloc の設定 | 結果 |
| --- | --- | --- | --- |
| `capabilities::std_table_file_lists_the_88_functions` | 40（4） | `MallocScribble=1`、`MallocGuardEdges=1`、`MallocCheckHeapStart=100000`、`MallocCheckHeapEach=100000`、`MallocCheckHeapAbort=1` | 40 回とも通過（平均 64.0 秒） |
| `capabilities::std_table_file_lists_the_88_functions` | 100（4） | `MallocScribble=1`、`MallocGuardEdges=1` | 100 回とも通過（平均 38.3 秒） |
| `tests::examples_and_fixtures_analyze_identically_on_every_thread_count_2_of_2` | 12（3） | 同上 | 12 回とも通過（平均 113.2 秒） |
| `tests::examples_and_fixtures_analyze_identically_on_every_thread_count_1_of_2` | 6（3） | 同上 | 6 回とも通過（平均 114.8 秒） |
| `tests::editor_diagnostics_with_the_named_std_modules_are_those_with_every_std_module` | 4（2） | 同上 | 4 回とも通過（平均 208.8 秒） |

手元の libmalloc は、これらの設定を受け付けた（起動時に、大きな確保の前後の保護ページ、解放した領域の上書き、10 万回ごとのヒープの検査を有効にしたことを標準エラーに書く）。実行の間に、これらのテストバイナリの crash report は増えなかった。

### sanitizer

nightly の `rustc 1.102.0-nightly (61893d563 2026-12-04)` で、`-Zbuild-std --target aarch64-apple-darwin` により std も計測して、lib のテストバイナリと `suite_types` を作った（dev profile）。

- AddressSanitizer（`detect_leaks=0`、`halt_on_error=1`）: lib の 820 件はすべて通過し、ヒープの誤りの報告はなかった。1 回目の実行（`--test-threads 4`、`RUST_MIN_STACK=4194304`）は、799 件を終えた後、`tests::the_deepest_accepted_nesting_is_checked_the_same_on_workers` のテストのスレッドがスタックを使い切って止まった（AddressSanitizer の `stack-overflow`）。所有権の検査の `Checker::eval` と `Checker::eval_value` の相互再帰で、計測が `eval_value` のフレームを約 26 KB に広げたためである。この検査は入れ子の深さの上限を確かめるもので、計測しないビルドでは CI でも手元でも通る。また、Rust のスタックの枯渇は標準エラーに文を書いてから中止するので、CI の標準エラーのない異常終了とは形が違う。残る 21 件（上の 3 つの lib の検査を含む）は `RUST_MIN_STACK=67108864` で実行して、すべて通過した（1,125 秒）。capabilities の検査は単独で実行して通過した（57 秒）。`suite_types` の全体（555 件、`--test-threads 4`）は、1 件に 60 秒以上かかるため、199 件を実行したところで止めた。199 件とも通過し、報告はなかった。
- ThreadSanitizer: `capabilities::std_table_file_lists_the_88_functions`（121 秒）、lib の `thread_count` を名前に含む 12 件（625 秒）、`tests::editor_diagnostics_with_the_named_std_modules_are_those_with_every_std_module`（2,788 秒）は、どれも通過し、報告はなかった。

外部の crate（`rustc_apfloat`・`smallvec`・`serde_json`・`memchr`・`zmij` など）か std の `unsafe` のコードが、これらの検査の入力でヒープの範囲外の書き込み、解放後の使用、二重解放をするなら AddressSanitizer が、データ競合をするなら ThreadSanitizer が検出する。今回の計測条件（nightly 1.102 の rustc と std、手元の macOS 27.2.1、上の検査と回数）では、どちらも検出対象の誤りを報告しなかった。結論はこの条件に限る。CI の版（1.99.1〜1.100.1）の rustc と std での振る舞い、sanitizer が検出しない種類の誤り、スレッドの実行の順序に依存して稀に発生する誤り、runner の環境（macOS 15 の VM と、その libmalloc）に固有の誤りは、この結果では除外できない。

### 判断（委任で決定）

- 原因は確定しないので、手順 3 の修正と回帰テストには進めない。状態を blocked にして、手順 1 の次の発生の crash report か、手順 4 の 150 回を待つ。手順 4 の回数は、G57 の手順が入った run 47522490691（2026-12-05 12:58 UTC）から数え、2026-12-06 の時点で 7 回である。
- 手元の調査のために CI の設定は変えない。`MallocScribble` などを `targets (darwin-arm64, tests-1)` に常設すると、macOS の 5 つの runner の時間を毎回増やす（手元で `MallocScribble=1` と `MallocGuardEdges=1` を設定すると、capabilities の検査が 6.5 秒から 7.6 秒に、約 16% 遅くなった。G65）。G57 の crash report は、異常終了したスレッドのバックトレースをすでに残す。
- 次に発生したときに読む手順は、手順 1 と `.github/instructions/ci.instructions.md` の G57 の項のとおりである。
- 2026-12-09 の再集計: run 47522490691 から 2026-12-09 12:21 UTC の run 48300689964 までの `targets.yml` の 72 個の run（再実行の回を含む）で、`targets (darwin-arm64, tests-1)` の完了は 47 回（成功 42、失敗 5）、signal による終了は 0 回である。失敗の 5 回は、どれも PR の branch（`train/batch-2-all` が 2 回、`train/batch-7-all`、`train/batch-8-all`、`perf/pb28-dependency-body-skipping-in-builds`）の検査の panic（nextest の終了コード 100）で、crash report は無い。150 回に達していないので、状態は blocked のままにする。
- 2026-12-17 の再集計: run 47522490691 から、2026-12-16 22:32 UTC に完了した run 49908188273 までの `targets.yml` の run（再実行の回を含む）で、`targets (darwin-arm64, tests-1)` の完了は 98 回（成功 89、失敗 9）である。ほかにキャンセルが 2 回、実行中が 1 回ある。2026-12-09 より後に増えた失敗は 4 回で、どのログにも `SIGABRT`・`SIGSEGV`・`SIGBUS`・`signal:` の文字列はない。3 回は PR の branch の検査の失敗である（`train/batch-11-all` の run 48416282752 と `train/batch-16-all` の run 48859024873 は nextest の終了コード 100 で crash report が無く、`train23/all` の run 49160742040 は検査の panic）。残りの 1 回（`main` の run 48888790366、2026-12-11 の push、attempt 1）は、検査 `effects_trap::ir_trap_sites_are_covered_by_the_rule_6_of_6` の失敗である（4,474 件通過、1 件失敗、nextest の終了コード 100）。この検査が起動した `tsuzuri` の子プロセスが、`tests/fixtures/alloc_contracts` の LLVM IR を出さずに失敗し、標準エラーは空だった。attempt 2 は通過した（次の項）。2026-12-09 の再集計と同じ範囲（run 48300689964 まで）を数え直すと 48 回（成功 43、失敗 5）で、当時の記録より成功が 1 回多い。差の理由は確かめていない。150 回に達していないので、状態は blocked のままにする。
- 2026-12-17: Wave 5（親 [PW05](../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md)）が、このチケットを条件付きの子チケットとして引き受けた。Wave 5 の着手時と締めくくり時に同じ数え方で数え直し、150 回を超えて signal による終了が無ければ手順 4 で閉じ、signal による終了があれば手順 1〜3 を進める。どちらでもなければ、blocked のまま Wave 5 から外す（PW05 の「`G64` の扱い」）。手順 1 は Wave 5 の着手を待たず、発生した時点で読む（crash report の artifact は、保存期間を過ぎると読めなくなる）。150 回の数え始めは、次の 3 つの項で改めた。
- 2026-12-17 の訂正: 上の再集計は、はじめ run 48888790366 を「nextest の Summary は 4,475 件すべて通過で、失敗の理由は確かめていない」と書いていた。読んだのは attempt 2（成功）のログだった。`gh run view --job <job id> --log-failed` は、再実行した run では最新の attempt のログを返す。attempt ごとのログは `gh api repos/{owner}/{repo}/actions/jobs/<job id>/logs` で読む。
- 2026-12-17 の評価（run 48888790366 の attempt 1）: この 1 回は、このチケットの現象の候補である。コンパイラは、通常のエラーでも panic でも標準エラーに文を書く。何も書かずに失敗するのは、signal による終了（libmalloc が何も書かずに送る SIGABRT など。「現状」）と見るのが自然である。ただし確定はできない。`tests/common/ir_scan.rs` の検査は子プロセスの標準エラーだけを表示して終了ステータスを表示せず、G57 の crash report の収集は cargo のテストバイナリ（名前が `-<16 桁の 16 進数>` で終わるもの）だけを対象にして、`tsuzuri` 本体の report を拾わないためである。これまでの 4 回はテストのプロセス自身の異常終了で、子プロセスの失敗はこの 1 回が初めてである。
- 2026-12-17 の判断（利用者の承認）: この 1 回の説明がつかないので、手順 4 の回数では閉じない。150 回は、終了ステータスと `tsuzuri` 本体の crash report を残す変更が `main` に入った最初の runから数え直す。その変更（検査の失敗メッセージへの終了ステータスの追加と、crash report の収集の対象への `tsuzuri` 本体の追加）は、理由が読めない形で起きた場合に当たるので、このチケットで行う（「対象外」）。CI の時間は増やさない。数え始めの run の番号は、変更が `main` に入った後にこの節へ書く。
- 2026-12-17 の変更（PR #334）: `tests/common/ir_scan.rs` の `emit` の失敗メッセージに、子プロセスの終了ステータスを足した（signal による終了は `signal: 6 (SIGABRT)`、通常の失敗は `exit status: 1` と表示される）。`targets.yml` の crash report の手順は、名前を `Crash reports of the Rust test binaries and the compiler (G57, G64)` に改め、`tsuzuri` 本体の report も表示して artifact に入れる。どちらも、失敗した検査と失敗した手順の後だけで動くので、CI の時間は増えない。ほかの検査は変えていない（`tests/*.rs` には、`status.success()` を確かめる箇所が 576 ある）。それらの検査で起きた場合は、`tsuzuri` 本体の crash report で確かめる。crash report を作らない終了（SIGKILL など【推定】）は、`ir_scan::emit` を通る検査でしか区別できない。150 回の数え始めは、この変更の squash コミットを含む `main` の最初の `targets.yml` の run である。run の番号は、Wave 5 の着手時の再集計（PW05 の実装手順 1）で求めて、この節に書く。
- 2026-12-18 の再集計（Wave 5 の締めくくり。PW05 の実装手順 7）: 150 回の数え始めは、PR #334 の squash コミット `97017e1f` を含む `main` の最初の `targets.yml` の run #863（run 49954983681、2026-12-17 01:56 UTC の push）である。Wave 5 の着手時（2026-12-17）の再集計で、この run を数え始めにした。そのときの完了は #863 の 1 回で、経路 C を選んだ。締めくくりの再集計では、#863 から 2026-12-17 16:05 UTC までの `targets.yml` の run（すべてのブランチ。再実行の回を含む）は #863 の 1 個だけで、`targets (darwin-arm64, tests-1)` の完了は 1 回（成功 1、失敗 0）である。signal による終了と、`tsuzuri` の子プロセスの理由の分からない失敗は、どちらも 0 回である。150 回まで、あと 149 回である。経路 A・B の条件に当たらないので経路 C のままとし、このチケットを Wave 5 から外した（「親」の欄を削り、「後続」の欄から PW05 を外した）。状態は blocked のままで、手順 1 の次の発生か、#863 からの完了が 150 回を超えるのを待つ。
- 2026-12-23 の再集計（GitHub Actions API による確認）: `targets.yml` の run `#863`（`49954983681`、`main` `97017e1f`、2026-12-17 01:56 UTC）から run `#898`（`50872001044`、`main`、2026-12-21 18:41 UTC）までの計 36 個の run のうち、skipped が 8 個、cancelled が 2 個（`#868`・`#879`）、`targets (darwin-arm64, tests-1)` を実行して完了した run は 26 個である。再実行（attempt 2）の重複排除について、`#871`（`50256266282`）と `#894`（`50808438770`）は attempt 2 で既に成功していた `targets (darwin-arm64, tests-1)` を同一の `started_at` / `completed_at` で再利用しているため、独立した完了件数は **26 回**（成功 24、失敗 2）である。失敗 2 回はいずれも PR ブランチの通常の Rust テスト assertion panic（nextest 終了コード 100、crash report 0 件）であり、内訳は次のとおり。
  - `#880`（`50649731821`、job `156288476915`、`train/pw07-2`、2026-12-20）: `llvm::unit_tests::tests::list_cons_tail_handoff_survives_last_use_budget_exhaustion`（`src/llvm/tests.rs:2858:9` で panic）。
  - `#887`（`50717279585`、job `156501217812`、`train/pw09-all`、2026-12-21）: `tests::accepts_named_targets_and_rejects_unknown_ones`（`src/main.rs:8606:9` で panic）と `tests::docs_requires_output_and_rejects_build_options`（`src/main.rs:7372:13` で panic）。
  signal による終了（`SIGABRT`・`SIGSEGV`・`SIGBUS`・`signal:`）、`tsuzuri` 子プロセスの理由不明な失敗、crash report artifact はいずれも 0 件である。150 回まで残り 124 回。手順 1〜3 および手順 4 のトリガーを満たさないため、状態は `blocked` のまま維持する（注: バッチトレイン依頼時の「GA64」表記は本チケット `G64` を指す）。

## 受け入れ条件

- [ ] 次の発生の crash report と標準エラーから、異常終了した場所と理由を、このチケットに記録している（起きなかった場合は、4. の回数と結果）。
- [ ] 原因が分かった場合は、修正と回帰テストがある。

## 対象外

- G57 が足した CI の手順の変更（理由が読めない形で起きた場合だけ、このチケットで直す）。
