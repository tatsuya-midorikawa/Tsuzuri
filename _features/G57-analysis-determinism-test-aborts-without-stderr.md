# G57: `tests::examples_and_fixtures_analyze_identically_on_every_thread_count_2_of_2` が、macOS arm64 の runner で標準エラーを残さずに SIGABRT で終了することがある

| 項目 | 内容 |
| --- | --- |
| ID | G57 |
| 優先度 | P3（観測は 1 回。再実行で通過し、手元では再現しない。コンパイラの解析が異常終了した可能性を否定できていないので、次に起きたときに原因を読める状態にする） |
| 規模 | S（`.github/workflows/targets.yml` の macOS の job に、失敗時の crash report を残す手順を足す。原因が分かった場合の修正は別に見積もる） |
| 依存 | – |
| 後続 | – |
| 関連 | [PB20](../_perfs/_completed/PB20-dependency-package-analysis-and-object-cache.md)（観測した PR）, [PB04](../_perfs/_completed/PB04-parallel-frontend.md)（検査が確かめる並列の解析） |
| 状態 | todo |
| 起票 | 2026-12-04（PB20 の PR #193 の 1 回目の CI で観測。利用者の指示（2026-12-04）で、PB20 のチケットの記録とは別に起票） |
| 承認 | 不要（CI の記録の追加と調査。コンパイラの振る舞いは変えない。原因がコンパイラにあった場合の修正は、その内容で判断する） |
| 主な影響ファイル | `.github/workflows/targets.yml`, `src/lib.rs`（検査の本体。原因が分かった場合） |

## 観測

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

## 推定される原因（確かめていない）

- Rust の panic、スタックの枯渇（`has overflowed its stack`）、`abort` を伴うランタイムのエラーは、どれも終了の前に標準エラーへ文を書く。標準エラーが空だったので、文を書かない経路（C ライブラリやスレッドのライブラリの中の `abort`。macOS はこの種の理由を crash report に書く）で終了したか、書いた文が取り込まれなかったかの、どちらかである。どちらかは分かっていない。
- 逐次の解析は、検査のスレッド（スタックは `RUST_MIN_STACK` の 4 MiB）で実行される。深い再帰でスタックが枯渇した場合は、上のとおり標準エラーに文が出るはずなので、観測とは合わない。
- 失敗した実行は、PB20 の変更を含むコンパイラだった。PB20 の変更が原因である可能性は、同じ検査が次の先頭と `main` で通過していることと、縮小解析の経路を通らないことから低いと見ているが、否定はできていない。

## 進め方

1. `.github/instructions/ci.instructions.md` を読んでから、`targets.yml` の macOS の job に、nextest の手順が失敗したときだけ動く手順を足す。`~/Library/Logs/DiagnosticReports/` にあるテストバイナリ（名前が `tsuzuri-` で始まるもの）の crash report を、ログへ出すか artifact として残す。GitHub の macOS の runner が、テストのプロセスの crash report をこの場所に書くかどうかは確かめていない。書かない場合は、signal で終了したテストだけを `--no-capture` で 1 回実行し直して、その標準エラーをログに残す形にする。
2. 手元で、CI に近い条件（`RUST_MIN_STACK=4194304`、`--profile ci`、`--workspace` の全体の実行の中）で繰り返し、再現するかを確かめる。回数と機械の負荷を記録する。
3. 原因が分かったら、このチケットに記録して修正する。コンパイラの解析の不具合だった場合は、再現する入力を回帰テストにする。原因が検査の側（スレッドの生成、機械の資源）にあった場合は、検査を直す。
4. 再現せず、1. の手順を入れた後の `main` の実行でも起きない場合は、観測した実行の回数を記録して閉じる。次に起きたときは、残った crash report から調べ直す。

## 受け入れ条件

- [ ] macOS の job でテストが signal で終了したとき、その理由を読める情報（crash report か、標準エラーを取り込んだ再実行の出力）が CI に残る。
- [ ] 手元の繰り返しの回数と条件、再現の有無を、このチケットに記録している。
- [ ] 原因が分かった場合は修正と回帰テストがあり、分からなかった場合は、1. の手順を入れた後の `main` の実行の回数と結果を記録している。

## 対象外

- nextest の出力の形式や、`--profile ci` の上限の変更。
- Linux・Windows の job の crash dump の収集（今回の事象は macOS arm64 だけで起きた）。
