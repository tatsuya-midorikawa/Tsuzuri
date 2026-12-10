# G82: `Net.close`・`File.close` が、進行中のシステムコールがある間は、OS の記述子を閉じる前に成功を返す

| 項目 | 内容 |
| --- | --- |
| ID | G82 |
| 優先度 | P3（起こるのは、あるスレッドか tzroutine が記述子へのシステムコールの中にいる間に、別のスレッドが同じハンドルを閉じ、直後に同じ資源を使い直すプログラムに限られる。誤った送受信・読み書きは起きず、一時的なエラーになる） |
| 規模 | M（閉じる側が、遅延した close の完了を待つ仕組みを、tzroutine の P を保持したまま待たない形で入れる） |
| 依存 | [G79](_completed/G79-file-handle-resolve-then-use-race-on-concurrent-close.md), [G80](_completed/G80-net-socket-resolve-then-use-race-on-concurrent-close.md) |
| 後続 | – |
| 関連 | [G83](_completed/G83-net-poll-fallback-wait-not-woken-by-close.md) |
| 状態 | todo |
| 起票 | 2026-12-10（バッチトレイン 12 の G80 の独立レビューで指摘。G79・G80 はチケットの仕様どおり「使用中の数が 0 になった時点で閉じる」形で実装したので、分離して起票） |
| 承認 | 要（`close` が待つ形に変えると、`close` の所要時間と、エラーの報告の内容が変わる） |
| 改善する劣位 | Go（`internal/poll.FD.Close` は、非ブロッキングの記述子では、参照が無くなって実際に閉じられるまで `csema` で待つ）比: `close` が成功を返した時点で、記述子がまだ開いていることがある |
| 主な影響ファイル | `src/runtime/net.c`, `src/runtime/os.c`, `src/runtime/os-windows.h`, `tests/net.mjs`, `tests/os_runtime.c`, `docs/language.md`, `docs/architecture.md` |

## 現状

- G80: `src/runtime/net.c` の `tz_net_close_slot` は、項目の使用中の数（`pins`）が 0 でなければ 0 を返し、`tz_net_close_handle` は成功を返す。記述子は、最後の `tz_net_unpin` が閉じる。
- G79: `src/runtime/os.c`・`src/runtime/os-windows.h` の `tz_os_close_now` は、項目の使用中の数（`uses`）が 0 でなければ成功を返す。記述子は、最後の `tz_os_release_file` が閉じ、OS の close のエラーは報告先が無いので捨てる。
- そのため、次のことが起こりうる（どれも実行での再現は確かめていない。コードの読解による）。
  - tzroutine A が listener への `accept4` の中にいるか、pin を数えた直後に OS のスケジューラーに止められている間に、tzroutine B が `Net.close listener` と、同じポートへの `Net.listen` を続けて呼ぶと、B は `AddressInUse` を受ける。G80 より前は起きなかった。
  - `Net.send_file` は、unpin が `TZ_BLOCKING_EXIT` の後にあるので、窓は、その tzroutine が P を得るまで続く。
  - `File.close` の直後の、同じファイルの削除・改名・排他オープン。Windows で失敗するかは、利用者の `File.open` の共有モードによる（確かめていない）。
- 窓は、待機を挟まないシステムコール 1 回と、その間に pin を持つスレッドが止められている時間である。文書（`docs/language.md` の `Net` と `File` の段落）は、記述子が進行中の呼び出しの後に閉じることと、`Net` の再 `bind` が `AddressInUse` になりうることを書いている。

## 進め方

1. 上の 3 つの場合を、計装で窓に入る決定的な検査（G80 の `tz_g80_orders`、G79 の `tests/os_runtime.c` と同じ方式）で再現し、記録する。
2. 閉じる側が、遅延した close の完了を待つ形を設計する。条件は次のとおり。
   - tzroutine は、待つ間 P を手放す（`TZ_BLOCKING_ENTER`）。P が 1 つのとき、pin を持つ側が P を待ち、閉じる側が P を持ったまま待つ形にしない。
   - 項目の再利用（別の世代の close）と取り違えない。
   - 即時の経路（使用中の数が 0）に、ロック・時計の呼び出し・システムコールを足さない（PR11 の計装ハーネス）。
   - ブロックする読み取り（パイプ・標準入力）の中の `File` は、`close` が無期限に待つことになる。待たずに今の形を保つか、待つかを、ここで決める。
3. 待つ形にした場合、OS の close のエラーを `close` の呼び出しに返せるかを判断する。

## 受け入れ条件

- [ ] 手順 1 の検査が、修正の前に失敗し、修正の後に通過する。
- [ ] PR11 の計装ハーネス（即時の送受信でロックと時計の呼び出しが 0 回）と、G79 の確保 0 回の検査が通過する。
- [ ] P が 1 つの構成で、並行の `close` と送受信がデッドロックしない（TZ08 の検査に足す）。
- [ ] `docs/language.md` と `Tsuzuri-Reference` の、`close` の後の記述子の状態の記述を、新しい動作に合わせている。

## 対象外

- 待機の中の呼び出しを `close` が起こすこと（netpoller を使わない待機は [G83](_completed/G83-net-poll-fallback-wait-not-woken-by-close.md)）。
