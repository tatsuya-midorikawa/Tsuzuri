# G96: `tests/os.mjs` の POSIX と WASI の部分を、どのワークフローも実行していない

| 項目 | 内容 |
| --- | --- |
| ID | G96 |
| 優先度 | P3（`File` の確保 0 回の検査（G79）の POSIX の側と、WASI の `File` の経路が、手動の実行だけに依存している。`src/runtime/os.c` の POSIX の分岐の退行を、CI が検出しない） |
| 規模 | S（ワークフローの step の追加と、出た失敗の修正） |
| 依存 | – |
| 後続 | – |
| 関連 | [G82](_completed/G82-close-returns-before-deferred-descriptor-close.md)（作業中に発見）, [G79](_completed/G79-file-handle-resolve-then-use-race-on-concurrent-close.md), [G84](_completed/G84-net-runtime-block-not-run-on-windows-ci.md)（`tests/net.mjs` の同じ種類の欠落） |
| 状態 | todo |
| 起票 | 2026-12-10（バッチトレイン 13 の G82 の検証の範囲を確かめる際に発見。ワークフローの変更は G82 の範囲の外なので、分離して起票） |
| 承認 | 不要（検査の追加。ランタイムの動作は変えない） |
| 主な影響ファイル | `.github/workflows/ci.yml` か `.github/workflows/targets.yml`, `tests/os.mjs`, `tests/platforms.mjs` |

## 現状

- `grep -rn "os\.mjs" .github/workflows/` の結果は、`windows.yml` と `vscode.yml` の Windows の step の 2 か所だけである。Linux と macOS のジョブは `tests/os.mjs` を実行しない。
- `tests/os.mjs` は、native の `File`・`Dir`・`Process` などの E2E と、`--allocator counting` による確保の回数の検査（E27・G79）、WASI の経路を含む。POSIX と WASI の部分が CI で最後に通った記録は確かめていない。
- G82 は `src/runtime/os.c` の POSIX の分岐（条件変数での待機、`S_ISREG` の分類）を変えた。POSIX の側の確認は、Rust のテスト `os_api::a_close_during_a_read_or_write_does_not_reach_another_file`（`tests/os_runtime.c`）が担い、`tests/os.mjs` は担っていない。

## 進め方

1. Linux と macOS で `node tests/os.mjs <tsuzuri>` を実行し、結果を記録する（WASI の部分に必要な実行環境も確かめる）。
2. 失敗が検査の側にあれば直す。ランタイムの側にあれば、その内容で別に判断する。
3. `ci.yml` の `suites`（linux-x64）に足す。macOS と linux-arm64 は、`targets.yml` の既存の E2E の step に足すかを、所要時間を見て決める。`tests/platforms.mjs` の網羅の検査を合わせる。

## 受け入れ条件

- [ ] linux-x64 の CI が `tests/os.mjs` を実行し、通過する。
- [ ] macOS での実行の結果（CI に足すか、足さない理由）を、このチケットに記録している。

## 対象外

- `tests/os.mjs` の検査の追加。
