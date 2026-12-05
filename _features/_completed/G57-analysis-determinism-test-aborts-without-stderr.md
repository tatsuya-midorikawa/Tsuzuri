# G57: `src/lib.rs` の解析の検査が、macOS arm64 の runner で標準エラーを残さずに SIGABRT で終了することがある

| 項目 | 内容 |
| --- | --- |
| ID | G57 |
| 優先度 | P2（2026-12-05 に P3 から変更。2 日で 2 回、別の検査で観測した。どちらも約 50 分の `targets.yml` の job を失敗させ、2 回目はマージ後の `main` の job の再実行を要した。2 回目の検査は言語サーバーと同じ `analyze_inputs_for_editor` を通るので、コンパイラの解析が異常終了しているなら利用者にも影響する。再実行で通過し、手元では再現していないので、次に起きたときに原因を読める状態にする） |
| 規模 | S（`.github/workflows/targets.yml` の macOS の job に、失敗時の crash report を残す手順を足す。原因が分かった場合の修正は別に見積もる） |
| 依存 | – |
| 後続 | [G64](../G64-macos-test-process-heap-corruption-abort.md)（原因の調査。次の発生の crash report を読む） |
| 関連 | [PB20](../../_perfs/_completed/PB20-dependency-package-analysis-and-object-cache.md)（1 回目を観測した PR）, [PB31](../../_perfs/_completed/PB31-debug-map-for-the-debug-test-runner.md)（2 回目を観測した `main` のマージ）, [PB04](../../_perfs/_completed/PB04-parallel-frontend.md)（検査が確かめる並列の解析）, [G59](../G59-vsc-integration-test-discovery-failed-without-stderr-on-windows.md)（標準エラーを残さない失敗の別の観測） |
| 状態 | done（2026-12-05。macOS の job は、失敗した手順の後に cargo のテストバイナリの crash report をログに表示して artifact に残し、darwin-arm64 の Rust のテストは libmalloc の誤りを標準エラーに書く。原因は確定せず、G64 に分けた） |
| 起票 | 2026-12-04（PB20 の PR #193 の 1 回目の CI で観測。利用者の指示（2026-12-04）で、PB20 のチケットの記録とは別に起票） |
| 更新 | 2026-12-05（2 回目の観測を追記し、優先度を P3 から P2 に変更。利用者の指示（2026-12-05）） |
| 承認 | 不要（CI の記録の追加と調査。コンパイラの振る舞いは変えない。原因がコンパイラにあった場合の修正は、その内容で判断する） |
| 主な影響ファイル | `.github/workflows/targets.yml`, `.github/instructions/ci.instructions.md` |

## 観測

### 1 回目（2026-12-04、PR #193）

- PR #193（PB20）の先頭 `fc183af3` の `targets.yml`（run 47144445448）で、job `targets (darwin-arm64, tests-1)`（job 144388483184）の `cargo nextest run --locked --workspace --profile ci` が、4,040 件のうち 1 件の失敗で終わった。環境変数 `RUST_MIN_STACK` は `4194304` である。
- 失敗したのは `tsuzuri tests::examples_and_fixtures_analyze_identically_on_every_thread_count_2_of_2`（`src/lib.rs`）で、開始から 3.879 秒で signal 6（SIGABRT）により終了した。nextest の出力は次のとおりで、標準エラーの節がない（nextest は空の出力の節を出さない）。

  ```text
       SIGABRT [   3.879s] ( 776/4040) tsuzuri tests::examples_and_fixtures_analyze_identically_on_every_thread_count_2_of_2
    stdout ───

      running 1 test

      (test aborted with signal 6: SIGABRT)
  ```

- 同じ job の `…_1_of_2` は 76.4 秒で通過した。`…_2_of_2` は、その所要時間に比べて早い段階（3.9 秒）で終了している。どのプロジェクトの解析中だったかは、出力がないので分かっていない。解析のスレッド数に関するほかの検査（`the_frontend_cache_holds_the_same_bytes_and_counts_on_every_thread_count` など）も通過した。
- 同じ PR の次の先頭 `b523f50e`（差分は `src/package_summary.rs` の診断の種類の参照位置と文書）の同じ job は、再実行なしで通過した。`main` の `d84ef4c9`（PB20 のマージ）と `423d4d7d` の同じ job も通過した。
- 手元（macOS arm64、Apple M1 Max、PB20 のブランチ）では再現していない。試したのは、`cargo nextest run --lib` の該当 2 件を 6 回、テストバイナリの直接の実行を 20 回（4 並列、標準エラーを保存）、`--lib --profile ci -j 3` の全 804 件を 1 回である。
- この検査は、`examples/` と `tests/fixtures/` の各プロジェクトを `driver::Project::load` で読み、`analyze_inputs_with` を逐次（`Parallelism::SEQUENTIAL`）と並列（`Parallelism::eager(8)`）で 1 回ずつ実行して、結果の文字列が同じことを確かめる。キャッシュは使わない（`None`）。PB20 の縮小解析（`analyze_reduced`）は通らず、PB20 の変更のうち通るのは、プログラム全体の計数の記録だけである。
- [A31](A31-in-place-writes-keep-stored-borrows.md) の実装記録にある同じ検査の 1 件の失敗は、実行中にフィクスチャーを編集していたことによる `assert` の失敗で、この異常終了とは別の事象である。

### 2 回目（2026-12-05、`main` の `083ef0cd`）

- `main` の `083ef0cd`（PB31 のマージ）の push で起動した `targets.yml`（run 47486515126 の 1 回目）で、job `targets (darwin-arm64, tests-1)`（job 145569325875）の `cargo nextest run --locked --workspace --profile ci` が、4,084 件のうち 1 件の失敗で終わった。runner の image は `macos-15-arm64` の `20261130.0572.1`、`RUST_MIN_STACK` は `4194304` である。
- 失敗したのは `tsuzuri tests::editor_diagnostics_with_the_named_std_modules_are_those_with_every_std_module`（`src/lib.rs`）で、開始から 146.308 秒で SIGABRT により終了した。1 回目と同じく、標準エラーの節がない。

  ```text
       SIGABRT [ 146.308s] ( 896/4084) tsuzuri tests::editor_diagnostics_with_the_named_std_modules_are_those_with_every_std_module
    stdout ───

      running 1 test
      test tests::editor_diagnostics_with_the_named_std_modules_are_those_with_every_std_module has been running for over 60 seconds

      (test aborted with signal 6: SIGABRT)
  ```

- nextest の打ち切りではない。`--profile ci` が実行を打ち切るのは 15 分（`.config/nextest.toml` の `slow-timeout` の `period = "60s"`、`terminate-after = 15`）で、打ち切った場合の表示は `TIMEOUT` である。
- 同じ検査は、同じ job の再実行（run の 2 回目、job 145605610576）で 230.609 秒で通過した。1 回目の観測の job では 305.565 秒で通過している。146 秒は検査の途中である。
- この検査は、opt-in の std モジュールの名前から作った 1,000 件を超える探索の行をプロジェクトの文字列にまとめ、2〜8 本（`available_parallelism`。スタックは 8 MiB）の作業スレッドで、各プロジェクトを `analyze_inputs_for_editor`（`Parallelism::fixed(1)`）で 2 回（名前から選んだ std モジュールと、std の全モジュール）解析する。`analyze_inputs_for_editor` は、言語サーバー（`src/lsp.rs`）の診断と同じ経路である。
- 実行の時刻の重なりは、2 回で異なる。1 回目は、3 つの重い解析の検査（この検査、`…_1_of_2`、`…_2_of_2`）が同時に動いている間に、開始から 3.9 秒の `…_2_of_2` が終了した。2 回目は、`…_1_of_2`（61.0 秒）と `…_2_of_2`（62.8 秒）が通過し終えてから約 49 秒後に、この検査が終了した。
- 2 回とも同じ job だが、macOS で Rust のテストの全体を実行する job はこれだけ（`targets.yml` の `matrix.group == 'tests-1' && matrix.host == 'darwin-arm64'` の手順）なので、job が同じことは手掛かりにならない。
- `083ef0cd` の変更（PB31）は、デバッグ用のテストランナー、CLI の旗、VS Code 拡張で、解析の経路を変えていない。

### 3 回目（2026-11-27、PR #149。実装の際に過去の実行から発見）

- PR #149（M01・M02）の先頭 `04929c88` の `targets.yml`（run 45988940999 の 1 回目）で、job `targets (darwin-arm64, tests-1)`（job 140471554462）の nextest が、3,712 件のうち 1 件の失敗で終わった。同じ run の再実行（2 回目）で通過した。
- 失敗したのは `tsuzuri::capabilities std_table_file_lists_the_88_functions`（`tests/capabilities.rs`。std の全体を解析して関数ごとの権限の表を作る）で、開始から 8.113 秒で SIGABRT により終了した。この回は標準エラーが残っている。

  ```text
     stderr ───

       thread 'tsuzuri-frontend' (91491) panicked at /rustc/0ef1bc386059596dada8fb65b50425aab2ea637a/library/core/src/ptr/non_null.rs:898:32:
       unsafe precondition(s) violated: ptr::offset_from_unsigned requires `self >= origin`

       This indicates a bug in the program. This Undefined Behavior check is optional, and cannot be relied on for safety.
       note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
       thread caused non-unwinding panic. aborting.

       (test aborted with signal 6: SIGABRT)
  ```

- `tsuzuri-frontend` は、並列のフロントエンド（PB04）の作業スレッドの名前である（`crates/tsuzuri-diagnostics/src/parallel.rs`）。std のスライスの反復子などの前提（終端が先頭より後ろにある）が崩れたことを、debug のビルドの検査が見つけた。
- この実行は PB20 のマージ（2026-12-04）より前で、PB20 の変更を含まない。

### 頻度（2026-11-21〜12-05）

- `targets.yml` の直近 200 回の run（2026-11-21〜12-05。再実行の回を含む）で、job `targets (darwin-arm64, tests-1)` は 152 回実行され、133 回成功、11 回失敗、8 回取り消しだった。完了した 144 回のうち、signal で終了したテストがあったのは上の 3 回（約 2%）で、ほかの 8 回は signal によらない失敗（検査の失敗かビルドの失敗）だった。
- そのうち `main` の push の実行は 63 回で、signal による終了は 2 回目の 1 回だった。

## 推定される原因（確かめていない。調査は G64）

- Rust の panic、スタックの枯渇（`has overflowed its stack`）、`abort` を伴うランタイムのエラーは、どれも終了の前に標準エラーへ文を書く。標準エラーが空だったので、文を書かない経路で終了したか、書いた文が取り込まれなかったかの、どちらかである。
- libmalloc は、文を書かない経路の 1 つである。`malloc(3)` の `MallocDebugReport` の記述のとおり、libmalloc は、ヒープの誤りで中止するときの文を、標準エラーが端末のときだけ書く。GitHub の macOS 15.8.2 の runner で、二重解放をする C のプログラムを標準エラーをパイプにして実行すると、標準エラーは 0 バイトのまま SIGABRT（status 134）で終了し、`MallocDebugReport=crash` を設定すると `malloc: *** error for object …: pointer being freed was not allocated` を書いて同じく終了した。crash report の `asi` は `abort() called` だけで、異常終了したスレッドの関数の列に `malloc_report` と `___BUG_IN_CLIENT_OF_LIBMALLOC_POINTER_BEING_FREED_WAS_NOT_ALLOCATED` が残った。標準エラーのない 2 回は、この形と一致する（手元の macOS 27.2 の libmalloc は、同じ誤りで SIGTRAP になり、`MallocDebugReport=crash` でも何も書かない）。
- 3 回目は、標準エラーのある異常終了で、解析の作業スレッドの中で std の反復子の前提が崩れていた。workspace の crate は `unsafe_code = "forbid"` を継承するが、この lint は外部の依存には及ばない。`tsuzuri` のテストに入る外部の crate は、`rustc_apfloat`・`serde_json` と、その依存の `bitflags`・`smallvec`・`itoa`・`memchr`・`serde_core`・`zmij` である（HEAD `5b98b898` の `cargo tree --locked -p tsuzuri -e normal,dev`）。workspace の安全な Rust のコードでこの前提が崩れるのは、メモリーが壊れた場合（std、外部の依存、ツールチェーン、実行環境のいずれかの不具合）に限られる。ヒープが壊れていれば、libmalloc の検出（1 回目と 2 回目の形）と std の検査（3 回目の形）のどちらにもなりうる。同じ原因かどうかは確かめていない。
- スタックの枯渇で別の領域を壊す経路は除外した。aarch64-apple-darwin の rustc（1.98、`-C opt-level=1`）は、1 MiB の配列を置く関数の先頭に、4 KiB ごとにスタックを触れるプローブ（`sub sp, sp, #1, lsl #12` と `str xzr, [sp]`）を入れるので、スタックはガードページを飛び越えない。1 回目の逐次の解析は検査のスレッド（`RUST_MIN_STACK` の 4 MiB）、2 回目は 8 MiB の作業スレッド、3 回目は `tsuzuri-frontend` のスレッドで、ガードページに当たれば標準エラーに文が出る。
- 3 回は別々の検査で、3 回目は別のテストバイナリ（`capabilities`）なので、特定の検査の入力に固有の原因である可能性は低い。共通点は、std の全体や多数のプロジェクトのフロントエンドの解析を、複数のスレッドで実行する検査であることだけである。終了の時点（開始から 8.1 秒、3.9 秒、146 秒）と、ほかの重い検査との重なりは一致しない。
- PB20 の関与は、3 回が同じ原因なら否定される。3 回目の実行は PB20 のマージより前で、PB20 の変更を含まない。1 回目と 2 回目は PB20 を含み、PB20 は共通の解析の経路にも計数の記録（`package_summary::note`）を足しているので、同じ原因かどうかが分かるまでは否定しきれない。

## 進め方

1. `.github/instructions/ci.instructions.md` を読んでから、`targets.yml` の macOS の job に、nextest の手順が失敗したときだけ動く手順を足す。`~/Library/Logs/DiagnosticReports/` にあるテストバイナリ（名前が `tsuzuri-` で始まるもの）の crash report を、ログへ出すか artifact として残す。GitHub の macOS の runner が、テストのプロセスの crash report をこの場所に書くかどうかは確かめていない。書かない場合は、signal で終了したテストだけを `--no-capture` で 1 回実行し直して、その標準エラーをログに残す形にする。
2. 手元で、CI に近い条件（`RUST_MIN_STACK=4194304`、`--profile ci`、`--workspace` の全体の実行の中）で繰り返し、再現するかを確かめる。観測した 2 つの検査（`examples_and_fixtures_analyze_identically_on_every_thread_count_*` と `editor_diagnostics_with_the_named_std_modules_are_those_with_every_std_module`）は、同時に実行する条件でも繰り返す。回数と機械の負荷を記録する。
3. 原因が分かったら、このチケットに記録して修正する。コンパイラの解析の不具合だった場合は、再現する入力を回帰テストにする。原因が検査の側（スレッドの生成、機械の資源）にあった場合は、検査を直す。
4. 再現せず、1. の手順を入れた後の `main` の実行でも起きない場合は、観測した実行の回数を記録して閉じる。次に起きたときは、残った crash report から調べ直す。

## 方針の最新化（2026-12-05、実装前）

- 受け入れ条件の 3 つ目の「分からなかった場合は、1. の手順を入れた後の `main` の実行の回数と結果を記録している」は、手順を入れる PR の中では満たせない（手順は `main` にマージされてから動く）。そこで、手順を入れる前の頻度（「頻度」の 152 回）を記録し、手順を入れた後の `main` の実行の観察と原因の調査は [G64](../G64-macos-test-process-heap-corruption-abort.md) に移した。

## 決定事項

- **D1（理由の残し方）**: 再実行ではなく crash report を残す。GitHub の `macos-15`（macOS 15.8.2）の runner で、cargo のテストバイナリ、C のプログラム、別のプロセスから SIGABRT を送られた `sleep` を異常終了させ、ReportCrash が 1 秒以内に `~/Library/Logs/DiagnosticReports/` へ `.ips` を書くこと、シグナルの送り手を区別できること（`kill` を受けた `sleep` の `termination.byProc` は `bash`）、関数の名前まで解決されたバックトレースがあることを確かめた（使い捨てのブランチの run。確認の後に run とブランチを削除した）。約 2% の頻度の異常終了は 1 回の再実行ではほぼ再現しないので、再実行の形は採らなかった。
- **D2（libmalloc の文）**: darwin-arm64 の「Rust tests」の手順に `MallocDebugReport=crash` を設定する。`crash` は中止の直前の文だけを標準エラーに書くので、通常の実行の出力は変わらない。runner で、二重解放の文が、標準エラーをパイプにした実行で書かれることを確かめた（「推定される原因」の 2 つ目）。fast の group の手順は 3 つのホストで動くので、macOS だけの変数を足さなかった。
- **D3（選ぶ報告）**: crash report の実行ファイルのパス（`procPath`）は伏せ字（`/Users/USER/*/…`）になるので、プロセス名で選ぶ。cargo のテストバイナリの名前 `<名前>-<16 桁の 16 進>` に合うものだけを選ぶ。進め方の 1. の「名前が `tsuzuri-` で始まるもの」では、3 回目の `capabilities-…` のような統合テストのバイナリを落とす。わざとトラップするコンパイル済みのプログラムの報告は、名前が合わないので選ばない。
- **D4（範囲と表示）**: crash report の手順は、`targets.yml` の macOS のすべての job で、どれかの手順が失敗した後（`failure() && runner.os == 'macOS'`）に動かす。fast の group も darwin-arm64 でライブラリのテストを実行し、成功した job では動かないので費用はない。ログには `exception`・`termination`・`asi` と異常終了したスレッドの関数の列だけを出し、全スレッドを含む報告の全体は artifact `crash-reports-<host>-<group>` に残す。報告は異常終了から 1 秒以内に書かれた（D1）が、失敗した手順の最後に終了したテストの報告を取り逃がさないよう、走査の前に 5 秒待つ（PR のレビューの 2 往復目）。

## 実装した内容

- `.github/workflows/targets.yml`: 「Rust tests」（darwin-arm64、tests-1）の `env` に `MallocDebugReport: crash`。job の末尾に、手順「Crash reports of the Rust test binaries (G57)」と `actions/upload-artifact@v7`（`if-no-files-found: ignore`）。
- `.github/instructions/ci.instructions.md`: 標準エラーのない signal による終了の読み方（手順と artifact の名前、手順は成功するので `gh run view --log-failed` に出ないこと、報告は検査の名前を持たないので時刻で nextest の行と合わせること）。

## 検証

- 手元（macOS 27.2、Apple M1 Max）で、異常終了させた cargo のテストバイナリの報告だけを、手順のスクリプトが選んで表示することを確かめた（同じ時刻の C のプログラムの報告は選ばない）。
- runner（`macos-15`、macOS 15.8.2、bash 3.2.57、jq 1.8.2）で、同じスクリプトと `actions/upload-artifact@v7` が、cargo のテストバイナリの報告だけを選んで表示し、artifact（4,843 バイト）にすることを確かめた。
- `node tests/platforms.mjs`、`node scripts/check-pr-ready.mjs`。
- 手元の繰り返し（macOS 27.2、Apple M1 Max、`RUST_MIN_STACK=4194304`、`--profile ci`、HEAD `5b98b898`。ほかの作業と共有した機械で、load average は 1 分の値）:
  - 観測した 3 つの検査（`examples_and_fixtures_analyze_identically_on_every_thread_count_1_of_2`・`…_2_of_2`・`editor_diagnostics_with_the_named_std_modules_are_those_with_every_std_module`）を同時に実行する組を、`--stress-count 10`（既定の並列数）で 10 回（30 回の実行、490 秒、load average 7.0 → 62.5）と、`-j 3`（runner の 3 コアに合わせる）で 20 回（60 回の実行、1,063 秒、33.1 → 59.1）。
  - `cargo nextest run --locked --workspace --profile ci` を 1 回（4,126 件、803 秒、20.0 → 33.1）。
  - すべて通過し、signal による終了はなかった。同じ時間に同じ機械で書かれた crash report は 96 件（わざとトラップするコンパイル済みのプログラムなど。ほかの作業の分を含む）で、手順の選び方に合ったのは、確認のためにわざと異常終了させた cargo のテストバイナリの 1 件だけだった（D3）。

## 受け入れ条件

- [x] macOS の job でテストが signal で終了したとき、その理由を読める情報（crash report か、標準エラーを取り込んだ再実行の出力）が CI に残る（D1・D2。runner で確認）。
- [x] 手元の繰り返しの回数と条件、再現の有無を、このチケットに記録している（「検証」）。
- [x] 原因が分かった場合は修正と回帰テストがあり、分からなかった場合は、手順を入れる前の `targets (darwin-arm64, tests-1)` の実行の回数と結果を記録し、手順を入れた後の観察と調査を後続のチケットに移している（方針の最新化。G64）。

## 対象外

- nextest の出力の形式や、`--profile ci` の上限の変更。
- Linux・Windows の job の crash dump の収集（3 回とも macOS arm64 で起きた）。
