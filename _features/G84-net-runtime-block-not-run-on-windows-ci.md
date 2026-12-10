# G84: `tests/net.mjs` の `runtime` のブロックが、Windows の CI で実行されない

| 項目 | 内容 |
| --- | --- |
| ID | G84 |
| 優先度 | P3（`src/runtime/net.c` の Windows の分岐のうち、PR11 のロックなしの解決と、G80 の使用中の数（pin）の検査が、Windows では 1 回も実行されていない。Windows の CI が示すのは、コンパイルと、送受信の機能の経路までである） |
| 規模 | S（`.github/workflows/vscode.yml` の Windows の step に `runtime` を足し、出た失敗を直す。sanitizer の build は Windows では外す） |
| 依存 | [G80](_completed/G80-net-socket-resolve-then-use-race-on-concurrent-close.md), [PR11](../_perfs/_completed/PR11-net-sync-io-fast-path.md) |
| 後続 | [G83](G83-net-poll-fallback-wait-not-woken-by-close.md)（Windows での確認） |
| 関連 | [G77](_completed/G77-net-pr11-harness-accept-clock-flaky-on-macos.md) |
| 状態 | todo |
| 起票 | 2026-12-10（バッチトレイン 12 の G80 の独立レビューで指摘。ワークフローの変更は G80 の範囲の外なので、分離して起票） |
| 承認 | 不要（検査の追加。ランタイムの動作は変えない） |
| 主な影響ファイル | `.github/workflows/vscode.yml`, `tests/net.mjs` |

## 現状

- `.github/workflows/vscode.yml` の `Net sockets and WebAssembly on Windows` は `address resolve portable tzroutine` を、`Net sockets with the LLVM MSVC toolchain` は `resolve portable tzroutine` を実行する。`runtime` のブロックは、POSIX の step だけが実行する。ほかのワークフローは `tests/net.mjs` を実行しない。
- `tests/net.mjs` の `posixOnlyBlocks` は `sockets` と `alloc` だけで、`runtime` は入っていない。ブロックを指定せずに Windows で実行すると、`runtime` も走る。`runtime` のハーネスには Windows の分岐（`WSAPoll`、`Sleep` など）がある。
- `runtime` が Windows で最後に通った記録は確かめていない。G80 では、計装の対象の文字列が行末（CRLF）に依存する点だけを直した（`net.c` の行末を LF にそろえてから計装する）。
- G80 のチケットの受け入れ条件「Windows で通過」は、この理由で未確認（`[ ]`）のまま閉じてある。
- あわせて、`alloc` のブロックの通過の文言「freed every result and the handle table」は、PR11 より前の表現である。PR11 の後の表（chunk）は移動も解放もせず、この検査が同時に開くソケットは数個なので、確保される表は無い。

## 進め方

1. Windows の実機か CI（`ci:vscode` のラベルを付けた PR）で、`node tests/net.mjs <tsuzuri> runtime` を MinGW と MSVC の両方の toolchain で実行し、結果を記録する。sanitizer の build は、Windows では `TSUZURI_NO_SANITIZERS` で外す。
2. 失敗が検査の側（ハーネスの Windows の分岐）にあれば直す。ランタイムの側（`net.c` の Windows の分岐）にあれば、その内容で別に判断する。
3. 通過したら、`vscode.yml` の Windows の 2 つの step に `runtime` を足す。step の説明のコメントを合わせる。
4. `alloc` のブロックの文言を、今の表の形に合わせる。

## 受け入れ条件

- [ ] `vscode.yml` の Windows の step が `runtime` を実行し、通過する（MinGW・MSVC）。
- [ ] G80 のチケットの Windows の受け入れ条件に、この結果へのリンクを足している。

## 対象外

- `sockets`・`alloc` のブロックの Windows への移植（POSIX の記述子と sanitizer に依存する）。
