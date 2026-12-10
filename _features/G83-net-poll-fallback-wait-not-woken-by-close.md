# G83: netpoller を使わない `Net` の待機（`poll`）が、`Net.close` で起床せず、再利用された記述子の番号を待ちうる

| 項目 | 内容 |
| --- | --- |
| ID | G83 |
| 優先度 | P3（誤った送受信は起きない。待機の後に `tz_net_still_open` と pin が、閉じたハンドルを見つける。期限の無い待機が、`close` の後も、その番号の次の準備まで戻らない） |
| 規模 | M（`poll` の待機を `close` から起こす経路を、POSIX と Windows で入れる） |
| 依存 | [G80](_completed/G80-net-socket-resolve-then-use-race-on-concurrent-close.md), [TZ08](_completed/TZ08-blocking-calls-netpoller.md) |
| 後続 | – |
| 関連 | [G82](G82-close-returns-before-deferred-descriptor-close.md) |
| 状態 | todo |
| 起票 | 2026-12-10（バッチトレイン 12 の G80 の実装と独立レビューで発見。G80 の範囲は「待機を挟まない合間」なので、分離して起票） |
| 承認 | 不要（文書が書いている動作「待っている呼び出しは `close` で `InvalidInput` を返す」を、netpoller を使わない待機にも広げる） |
| 主な影響ファイル | `src/runtime/net.c`, `src/runtime/tzroutine.c`, `tests/net.mjs`, `docs/language.md`, `docs/architecture.md` |

## 現状

- `src/runtime/net.c` の `tz_net_wait_ctx` は、netpoller の hook（`tzr_netpoll_wait_ctx` など）が -1 を返すと、`tz_net_poll`（`poll`、Windows は `WSAPoll`）で待つ。hook が -1 を返すのは、tzroutine でないスレッドの `Context` を取らない呼び出し、`syscall_depth > 0` の中の待機、同じ向きの待機者がすでにいるソケットへの 2 人目の待機、などである。
- この `poll` は、別のスレッドが記述子を閉じても起床しない。
  - darwin-arm64 の実測（2026-12-10、G80 の作業中）: `poll(fd, 3000 ms)` の最中に別スレッドが `close(fd)` しても起床せず、3,001 ms（UDP）と 3,004 ms（listener）で時間切れになった。
  - Linux も同じ動作として知られている（実行では確かめていない）。Windows の `WSAPoll` は確かめていない。
- そのため、期限の無い待機（`timeout` が -1）は、`Net.close` の後も戻らない。期限のある待機は、期限で戻って `InvalidInput`（`EBADF`）を返す。
- さらに、`EAGAIN` の後から `poll` までの間にハンドルが閉じられ、別のソケットが同じ番号を得ると、`poll` はそのソケットの準備か期限まで待つ（コードの読解による。実行での再現は確かめていない）。
- `docs/language.md` の `Net` の段落は、G80 で「`close` で起こされるのは netpoller で待つ tzroutine。それ以外の待機は、期限かその番号の次の準備で戻って `InvalidInput`」と、今の動作のとおりに書いてある。

## 進め方

1. 期限の無い `Net.read` を tzroutine でないスレッドで待たせ、別のスレッドが `Net.close` する検査を書き、戻らないことを記録する（検査は期限つきの監視で失敗させる）。同じ向きの 2 人目の待機者の場合も足す。
2. `close` が `poll` の待機を起こす形を決める。候補: 待機を `close` の通知用の記述子（`pipe`・`eventfd`、Windows は event）と合わせて `poll` する。待機の登録を netpoller に一本化し、2 人目の待機者も netpoller で待てるようにする。`close` の前に `shutdown` を呼ぶ形は、UDP と listener で起床しないので採らない。
3. 即時の経路（待機に入らない送受信）に、ロック・時計の呼び出し・システムコールを足さない（PR11 の計装ハーネス）。
4. 文書の `Net` の段落を、新しい動作に合わせる。

## 受け入れ条件

- [ ] 手順 1 の検査が、修正の前に失敗し、修正の後に macOS・Linux で通過する（Windows は、`runtime` のブロックが CI で走るようになってから。[G84](G84-net-runtime-block-not-run-on-windows-ci.md)）。
- [ ] PR11 の計装ハーネスが通過する。
- [ ] `docs/language.md` と `Tsuzuri-Reference` の、待機と `close` の記述を、新しい動作に合わせている。

## 対象外

- `close` が、遅延した記述子の close の完了を待つこと（[G82](G82-close-returns-before-deferred-descriptor-close.md)）。
- `--wasm-feature net` の Node.js のグルー。
