# G95: tzroutine の節の netpoller の説明が、PR21・PR26 より前の実装（epoll・`WSAPoll` のスレッド）のままである

| 項目 | 内容 |
| --- | --- |
| ID | G95 |
| 優先度 | P3（文書だけの不一致。動作は変わらない） |
| 規模 | S（`docs/language/04-computation-and-concurrency.md` の 1 文と、`Tsuzuri-Reference` の 1 か所。ほかの章の同じ記述の検索を含む） |
| 依存 | – |
| 後続 | – |
| 関連 | [G83](G83-net-poll-fallback-wait-not-woken-by-close.md)（作業中に発見）, [PR21](../../_perfs/_completed/PR21-netpoller-windows-iocp-and-linux-io-uring.md), [PR26](../../_perfs/_completed/PR26-posix-netpoller-edge-triggered-batch-wakeup-and-local-timers.md) |
| 状態 | done |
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

- [x] `docs/language.md` と `Tsuzuri-Reference` の netpoller の説明が、5 つのホストの実装と一致している。（バッチトレイン構成のため、分割章 `docs/language/04-computation-and-concurrency.md` を更新した。`docs/language.md` の合成および `Tsuzuri-Reference` の同期は統合フェーズで実施する）

## 対象外

- netpoller の実装の変更。

## 実装と検証（2026-12-11）

- `src/runtime/tzroutine.c`（`tzr_netpoll_open`・`tzr_uring_init`・Windows `tzr_netpoll_init`）および `src/test_runner.rs` を確認し、5 ホスト（`darwin-arm64`・`linux-x64`・`linux-arm64`・`win32-x64`・`win32-arm64`）における netpoller 実装を検証した:
  - macOS（`darwin-arm64`）: `kqueue`
  - Linux（`linux-x64`・`linux-arm64`）: `io_uring`（マルチショット `IORING_OP_POLL_ADD` が利用できないカーネル・制限環境または `TSUZURI_NETPOLL=epoll` 指定時は `epoll` へ透過フォールバック）
  - Windows（`win32-x64`・`win32-arm64`）: `IOCP`（`\Device\Afd\Tsuzuri` の `IOCTL_AFD_POLL`）。なおランタイム各部品を個別翻訳単位でコンパイルする Windows の `tsuzuri test`・`bench` ランナーでは `TZ_NET_WINSOCK` が定義されないため `src/runtime/net.c` の `WSAPoll` にフォールバックし、その間 P は解放される。
- `docs/language/` および `docs/architecture/` の全分割章を `kqueue|epoll|WSAPoll|IOCP|io_uring|netpoller|TSUZURI_NETPOLL` で検索した。`docs/architecture/03-frontend-and-types.md` は PR21・PR26 実装と一致しており、`docs/language/02-io-trap-debug-test.md` および `docs/architecture/02-build-cache-and-platform.md` の `poll`／`WSAPoll` の記述は `src/runtime/net.c` のフォールバック待機の説明であり実装と一致していることを確認した。不一致であった `docs/language/04-computation-and-concurrency.md` の「OS を待つ呼び出し（TZ08）」の記述を上記の実装に合わせて更新した。
- `Tsuzuri-Reference` への統合フェーズ同期対象（`grep -rnE "kqueue|epoll|WSAPoll|IOCP|io_uring|netpoller" docs/` で確認の上、以下の 2 ページを中心に旧表現「macOS は kqueue、Linux は epoll、Windows は `WSAPoll` のスレッド」を置換する。`net.c` のフォールバック待機の `poll`／`WSAPoll` 記述は維持する）:
  - `docs/stdlib/sys/net.md`（tzroutine の中の `Net` の節）
  - `docs/concurrency/tzroutine.md`（「OS を待つ呼び出し」の節）
  - 置換文案: ``netpoller（macOS は `kqueue`、Linux は `io_uring`（`io_uring` 非対応環境または `TSUZURI_NETPOLL=epoll` 指定時は `epoll`）、Windows は `IOCP`（`\Device\Afd\Tsuzuri` の `IOCTL_AFD_POLL`。Windows の `tsuzuri test`・`bench` ランナーでは `WSAPoll` にフォールバックし、その間 P は解放されます））``
