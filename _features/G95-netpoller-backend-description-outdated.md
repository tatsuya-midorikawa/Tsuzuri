# G95: tzroutine の節の netpoller の説明が、PR21・PR26 より前の実装（epoll・`WSAPoll` のスレッド）のままである

| 項目 | 内容 |
| --- | --- |
| ID | G95 |
| 優先度 | P3（文書だけの不一致。動作は変わらない） |
| 規模 | S（`docs/language/04-computation-and-concurrency.md` の 1 文と、`Tsuzuri-Reference` の 1 か所。ほかの章の同じ記述の検索を含む） |
| 依存 | – |
| 後続 | – |
| 関連 | [G83](_completed/G83-net-poll-fallback-wait-not-woken-by-close.md)（作業中に発見）, [PR26](../_perfs/_completed/PR26-posix-netpoller-edge-triggered-batch-wakeup-and-local-timers.md) |
| 状態 | todo |
| 起票 | 2026-12-10（バッチトレイン 13 の G83 の文書の更新で発見。G83 が変えた段落ではないので、分離して起票） |
| 承認 | 不要（文書を実装に合わせる） |
| 主な影響ファイル | `docs/language/04-computation-and-concurrency.md`, `docs/language.md`, `Tsuzuri-Reference` の `docs/stdlib/sys/net.md` |

## 現状

- `docs/language/04-computation-and-concurrency.md` の「OS を待つ呼び出し（TZ08）」の項は、netpoller を「macOS は kqueue、Linux は epoll、Windows は `WSAPoll` のスレッド」と書いている（`grep -n "WSAPoll" docs/language/04-computation-and-concurrency.md`）。
- 実装は、Windows が IOCP、Linux が io_uring（使えないときと `TSUZURI_NETPOLL=epoll` のときは epoll）である（`src/runtime/tzroutine.c` の `tzr_netpoll_open`）。`.github/workflows/vscode.yml` の Windows の step のコメントは、G84 で IOCP に直した。
- 同じ古い文が、`Tsuzuri-Reference` の `docs/stdlib/sys/net.md` の tzroutine の節にもある（報告による）。

## 進め方

1. `src/runtime/tzroutine.c` で、ホストごとの netpoller の実装と、切り替えの条件（`TSUZURI_NETPOLL`、io_uring が使えないカーネル）を確かめる。
2. `docs/language/`・`docs/architecture/` の分割章と `Tsuzuri-Reference` を `kqueue|epoll|WSAPoll|IOCP|io_uring` で検索し、実装と合わない記述をすべて直す。`node scripts/gen-docs.mjs` で単一ファイルを合成する。

## 受け入れ条件

- [ ] `docs/language.md` と `Tsuzuri-Reference` の netpoller の説明が、5 つのホストの実装と一致している。

## 対象外

- netpoller の実装の変更。
