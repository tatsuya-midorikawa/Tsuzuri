# G57: `src/lib.rs` の解析の検査が、macOS arm64 の runner で標準エラーを残さずに SIGABRT で終了することがある

| 項目 | 内容 |
| --- | --- |
| ID | G57 |
| 優先度 | P2（2026-12-05 に P3 から変更。2 日で 2 回、別の検査で観測した。どちらも約 50 分の `targets.yml` の job を失敗させ、2 回目はマージ後の `main` の job の再実行を要した。2 回目の検査は言語サーバーと同じ `analyze_inputs_for_editor` を通るので、コンパイラの解析が異常終了しているなら利用者にも影響する。再実行で通過し、手元では再現していないので、次に起きたときに原因を読める状態にする） |
| 規模 | S（`.github/workflows/targets.yml` の macOS の job に、失敗時の crash report を残す手順を足す。原因が分かった場合の修正は別に見積もる） |
| 依存 | – |
| 後続 | – |
| 関連 | [PB20](../_perfs/_completed/PB20-dependency-package-analysis-and-object-cache.md)（1 回目を観測した PR）, [PB31](../_perfs/_completed/PB31-debug-map-for-the-debug-test-runner.md)（2 回目を観測した `main` のマージ）, [PB04](../_perfs/_completed/PB04-parallel-frontend.md)（検査が確かめる並列の解析）, [G59](_completed/G59-vsc-integration-test-discovery-failed-without-stderr-on-windows.md)（標準エラーを残さない失敗の別の観測） |
| 状態 | todo |
| 起票 | 2026-12-04（PB20 の PR #193 の 1 回目の CI で観測。利用者の指示（2026-12-04）で、PB20 のチケットの記録とは別に起票） |
| 更新 | 2026-12-05（2 回目の観測を追記し、優先度を P3 から P2 に変更。利用者の指示（2026-12-05）） |
| 承認 | 不要（CI の記録の追加と調査。コンパイラの振る舞いは変えない。原因がコンパイラにあった場合の修正は、その内容で判断する） |
| 主な影響ファイル | `.github/workflows/targets.yml`, `src/lib.rs`（検査の本体。原因が分かった場合） |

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
- [A31](_completed/A31-in-place-writes-keep-stored-borrows.md) の実装記録にある同じ検査の 1 件の失敗は、実行中にフィクスチャーを編集していたことによる `assert` の失敗で、この異常終了とは別の事象である。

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

## 推定される原因（確かめていない）

- Rust の panic、スタックの枯渇（`has overflowed its stack`）、`abort` を伴うランタイムのエラーは、どれも終了の前に標準エラーへ文を書く。標準エラーが空だったので、文を書かない経路（C ライブラリやスレッドのライブラリの中の `abort`。macOS はこの種の理由を crash report に書く）で終了したか、書いた文が取り込まれなかったかの、どちらかである。どちらかは分かっていない。
- 1 回目の逐次の解析は、検査のスレッド（スタックは `RUST_MIN_STACK` の 4 MiB）で実行される。2 回目の解析は、スタックが 8 MiB の作業スレッドで実行される。深い再帰でスタックが枯渇した場合は、上のとおり標準エラーに文が出るはずなので、どちらの観測とも合わない。
- 2 回目は 1 回目とは別の検査が同じ形で終了したので、特定の検査の入力に固有の原因である可能性は低い。
- PB20 に由来するかどうかは判断できていない。1 回目は PB20 のブランチ、2 回目は PB20 のマージ（`d84ef4c9`）より後の `main` で、どちらの実行も PB20 の変更を含む。PB20 は、縮小解析だけでなく、共通の解析の経路にもプログラム全体の計数の記録（`package_summary::note`。`src/effects.rs` の効果の走査など）を足している。2 回目の `main` に加わった PB31 が解析を変えていないことは、PB20 の関与を否定する根拠にならない。
- 2 回の共通点は、同じテストバイナリ（`tsuzuri` のライブラリのテスト、`src/lib.rs` の `tests`）の中で、多数のプロジェクトのフロントエンドの解析を複数のスレッドで実行する検査であることだけである。終了の時点（開始から 3.9 秒と 146 秒）と、ほかの重い検査との重なりは一致しない。

## 進め方

1. `.github/instructions/ci.instructions.md` を読んでから、`targets.yml` の macOS の job に、nextest の手順が失敗したときだけ動く手順を足す。`~/Library/Logs/DiagnosticReports/` にあるテストバイナリ（名前が `tsuzuri-` で始まるもの）の crash report を、ログへ出すか artifact として残す。GitHub の macOS の runner が、テストのプロセスの crash report をこの場所に書くかどうかは確かめていない。書かない場合は、signal で終了したテストだけを `--no-capture` で 1 回実行し直して、その標準エラーをログに残す形にする。
2. 手元で、CI に近い条件（`RUST_MIN_STACK=4194304`、`--profile ci`、`--workspace` の全体の実行の中）で繰り返し、再現するかを確かめる。観測した 2 つの検査（`examples_and_fixtures_analyze_identically_on_every_thread_count_*` と `editor_diagnostics_with_the_named_std_modules_are_those_with_every_std_module`）は、同時に実行する条件でも繰り返す。回数と機械の負荷を記録する。
3. 原因が分かったら、このチケットに記録して修正する。コンパイラの解析の不具合だった場合は、再現する入力を回帰テストにする。原因が検査の側（スレッドの生成、機械の資源）にあった場合は、検査を直す。
4. 再現せず、1. の手順を入れた後の `main` の実行でも起きない場合は、観測した実行の回数を記録して閉じる。次に起きたときは、残った crash report から調べ直す。

## 受け入れ条件

- [ ] macOS の job でテストが signal で終了したとき、その理由を読める情報（crash report か、標準エラーを取り込んだ再実行の出力）が CI に残る。
- [ ] 手元の繰り返しの回数と条件、再現の有無を、このチケットに記録している。
- [ ] 原因が分かった場合は修正と回帰テストがあり、分からなかった場合は、1. の手順を入れた後の `main` の実行の回数と結果を記録している。

## 対象外

- nextest の出力の形式や、`--profile ci` の上限の変更。
- Linux・Windows の job の crash dump の収集（2 回とも macOS arm64 で起きた）。
