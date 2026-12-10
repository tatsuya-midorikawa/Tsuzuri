# G87: `tests/net.mjs` の `tzroutine` の `pr26-keepalive` が、CI の linux-x64 で不安定に signal による終了になる

| 項目 | 内容 |
| --- | --- |
| ID | G87 |
| 優先度 | P3（`vscode.yml` の `package (ubuntu-24.04, linux-x64)` の `Net sockets and WebAssembly` が、変更と無関係に失敗する。確認できた発生は 2026-12-08〜12-10 に 2 回で、失敗したジョブの再実行が必要になる） |
| 規模 | S（トラップの位置を特定し、検査を時間に依存しない形にするか、ランタイムの誤りなら修正する） |
| 依存 | [PR26](../_perfs/_completed/PR26-posix-netpoller-edge-triggered-batch-wakeup-and-local-timers.md) |
| 後続 | – |
| 関連 | [G77](_completed/G77-net-pr11-harness-accept-clock-flaky-on-macos.md), [G78](_completed/G78-net-e25-portable-connect-burst-traps-on-macos.md)（同じ `tests/net.mjs` の、時間に依存する検査の修正） |
| 状態 | todo |
| 起票 | 2026-12-10（バッチトレイン 12 の PR #279 の CI で発生。G80 を含まない `main` でも同じ失敗があったので、分離して起票） |
| 承認 | 不要（原因が検査の側にある場合。ランタイムの側にあった場合は、その内容で別に判断する） |
| 主な影響ファイル | `tests/net.mjs` |

## 現状

- 失敗の形は 2 回とも同じである。`tests/net.mjs` の `tzroutine` のブロックの `pr26-keepalive` のプログラムが、終了コードを持たずに終わる（signal による終了）。標準出力と標準エラーは空である。

```text
AssertionError [ERR_ASSERTION]: /tmp/tsuzuri-net-…/pr26-keepalive/program-O02
null !== 0
```

- 発生の記録（どちらも `vscode.yml` の `package (ubuntu-24.04, linux-x64)`）:

| 日時（UTC） | run | コミット | プログラム |
| --- | --- | --- | --- |
| 2026-12-08 03:54 | 47979322187（`main`） | `2531fa48` | `program-O33` |
| 2026-12-10 05:42 | 48478478373（PR #279、1 回目） | `dbd0219e` | `program-O02` |

- 2 回目の実行では、同じジョブの `sockets`・`portable`・`runtime`・`alloc` のブロックは通過し、linux-arm64・darwin-arm64・Windows の同じ step も通過した。失敗したジョブだけを再実行すると（同じコミット、attempt 2）、通過した。
- 1 回目は G80（ソケット表の使用中の数）を含まない `main` で起きているので、G80 が原因ではない。
- プログラムは、32 本の接続のそれぞれで、`Net.accept`・`Net.connect`・`Net.read`・`Net.write` に 5,000 ms の期限を付け、結果を `Result.get` で取り出す。期限切れは `Result.get` のトラップになり、`assert ((Result.get eof).length == 0)` もトラップしうる。トラップは何も出力しない。どの位置でトラップしたか、原因が runner の負荷による期限切れか、ランタイム（edge-triggered の netpoller、io_uring と epoll の切り替え）の起床の取りこぼしかは、確かめていない。

## 進め方

1. プログラムに段階の印と、想定外の結果のエラー番号の出力（`Debug.print`。標準エラーに出て、`tests/net.mjs` が失敗のメッセージに含める）を足し、次の発生でトラップの位置が分かるようにする。
2. linux-x64（CI の runner か、負荷を掛けた container）で繰り返し、失敗の頻度と位置を記録する。`TSUZURI_MAXPROCS` が 1 と 4 のどちらで起きるかも記録する。
3. 原因が期限切れなら、検査を時間に依存しない形にする（G77・G78 と同じ方針。時間の余裕を足すだけの修正は採らない）。原因が起床の取りこぼしなら、ランタイムの修正と回帰テストを行う。

## 受け入れ条件

- [ ] トラップの位置と理由を、このチケットに記録している。
- [ ] linux-x64 で `node tests/net.mjs <tsuzuri> tzroutine` が 50 回続けて通過する。

## 対象外

- `tests/net.mjs` のほかのブロックの期限（発生の記録が無い）。
