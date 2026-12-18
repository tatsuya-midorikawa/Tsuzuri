# GA55: テストランナーの起動が、並列に動くほかのテストの子プロセスと競合して ETXTBSY（Text file busy）で失敗し、`E2002` になる

| 項目 | 内容 |
| --- | --- |
| ID | GA55 |
| 分類 | 不具合（テストの実行。並列の実行でまれに失敗する） |
| 優先度 | P3（CI のジョブがまれに失敗し、再実行で通る。利用者の 1 回の `tsuzuri test` では起きにくい） |
| 規模 | S |
| 依存 | [PW08](../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md) |
| 後続 | [PW10](../_perfs/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) |
| 関連 | [PW08](../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md)（マージの後の `main` の CI で見つけた。Wave 8 の変更とは関係しない） |
| 親 | [PW10](../_perfs/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) |
| 状態 | todo |
| 起票 | 2026-12-18（PR #342 のマージの後の `main`（`1a5cc5bd`）の `targets.yml` で 1 回失敗し、再実行で通った。原因の見込みは、ソースと `tests/toolchain.rs` の同じ競合への対処から求めた。独立レビューは未実施） |
| 承認 | 不要（テストランナーの起動の再試行。結果は変えない） |
| 影響 | 同じプロセスの複数のスレッドでテストを走らせる使い方（`cargo test` と `cargo nextest` の Rust のテスト、常駐のビルドサーバー） |
| 主な影響ファイル | `src/test_runner.rs`（`run_captured`） |
| 再現 | 「現状」を参照（まれにしか起きない） |

## 現状

- `main` の `1a5cc5bd` の `targets.yml`（run 50256266282）のジョブ `targets (linux-arm64, tests-1)` の段階「Rust tests in one process per binary (cargo test)」で、`suite_types` の `anonymous_unions::nested_literal_elements_check_each_body_once` が次のエラーで失敗しました。同じツリーの PR #342 の実行と、このジョブの再実行では通りました。

```text
E2002: cannot start test runner: Text file busy (os error 26)
```

- このエラーは、`src/test_runner.rs` の `run_captured` が `command.spawn()` に失敗したときに作られます。`spawn` は 1 回だけ呼ばれ、失敗はそのまま `E2002`（`ExternalToolNotRunnable`）になります。
- 原因の見込み: このプロセスがテストランナーの実行ファイルを書き込み用に開いている間に、別のスレッド（並列に動くほかのテスト）が子プロセスを fork すると、子プロセスは exec するまでその記述子を持ち続けます。その間に実行ファイルを起動すると、Linux は ETXTBSY を返します。`tests/toolchain.rs` は、コンパイラの複写で起きる同じ競合を、`ErrorKind::ExecutableFileBusy` のときに 10 ms おきに 100 回まで再試行して避けています。

## 進め方

1. テストランナーの実行ファイルを、このプロセスが書き込む箇所（リンクの出力の取り込み、キャッシュからの復元など）を確かめ、原因の見込みを確かめる。
2. `run_captured` で、`TSUZURI_RUNNER` を通さない起動（`foreign` が偽）の `spawn` が `ErrorKind::ExecutableFileBusy` で失敗したときに、`tests/toolchain.rs` と同じく短い間隔で上限つきで再試行する。上限を超えたら、今と同じ `E2002` にする。
3. Linux で、書き込み用に開いたままの実行ファイルを、別のスレッドが少し後に閉じる検査を足し、起動が成功することを確かめる。確認: `node scripts/slot.mjs -- cargo nextest run --locked --lib driver::test_runner::`。

## 受け入れ条件

- [ ] `run_captured` が、`ExecutableFileBusy` の `spawn` の失敗を上限つきで再試行し、上限を超えたときは今と同じ `E2002` を返す。
- [ ] Linux で、書き込み用に開いた実行ファイルを後から閉じる検査が通る。
- [ ] `TSUZURI_RUNNER` を通した起動の失敗（`E2001`）は変わらない。
