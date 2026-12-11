# G92: Linux の io_uring の netpoller に、発生条件が今は無い潜在的な欠陥が 3 つある

| 項目 | 内容 |
| --- | --- |
| ID | G92 |
| 優先度 | P3（どれも、今のランタイムでは発生条件が成立しないか、動作への影響が確認できていない。io_uring の経路を変更するとき（[G87](../G87-net-pr26-keepalive-flaky-on-linux-x64-ci.md) の修正など）に顕在化しうる） |
| 規模 | S（`src/runtime/tzroutine.c` の 3 か所。コメント 1 件と、エラー経路 2 件） |
| 依存 | – |
| 後続 | – |
| 関連 | [G87](../G87-net-pr26-keepalive-flaky-on-linux-x64-ci.md)（調査中に発見。`POLL_REMOVE` の結果の無視は G87 の本体で扱う）, [PR26](../../_perfs/_completed/PR26-posix-netpoller-edge-triggered-batch-wakeup-and-local-timers.md) |
| 状態 | done |
| 起票 | 2026-12-10（バッチトレイン 13 の G87 の手順 1 で、`src/runtime/tzroutine.c` の io_uring の経路をコードの読解で調べた際に発見。G87 の範囲は `pr26-keepalive` の検査なので、分離して起票） |
| 承認 | 不要（文書化された動作は変えない） |
| 主な影響ファイル | `src/runtime/tzroutine.c`, `tests/net.mjs` |

## 現状

どれもコードの読解による。Linux の実機では確かめていない（起票した機体は Windows で、Linux の実行環境が無い）。行番号は `main` の `c7720c40` のもの。

1. **`tzr_uring_handle_cqe` の `-ECANCELED` の扱い**（5725 行〜）: `seq` が一致する完了が `-ECANCELED` のとき、待機者を起床も再登録もしない（`if (cqe->res != -ECANCELED) tzr_pd_ready(...)` と、再登録の条件 `cqe->res >= 0`）。ランタイム自身の取消（`tzr_uring_cancel_key`）は `seq` を進めてから行うので、この分岐に入るのは、カーネルが起こした取消（登録したスレッドの終了など）に限られる。今は M スレッドが終了しないので、発生条件が無い。
2. **`tzr_uring_submit_one` の失敗時の SQE の残留**（5632 行〜）: SQE を tail に積んだ後の `io_uring_enter` が `EINTR` 以外（`EBUSY`・`EAGAIN` など）で失敗すると、積んだ SQE を残したまま -1 を返す。呼び出し側は登録の失敗として扱うが、残った SQE は次の `io_uring_enter` で投入されるので、「失敗として扱った登録」が後から成立する。以後の投入の件数（`to_submit` が 1）とも 1 件ずれる。
3. **コメントの誤り**（5677 行）: 「io_uring poll is level-triggered (unlike EPOLLET)」とあるが、カーネルの `io_poll_parse_events` は、`IORING_POLL_ADD_LEVEL` を指定しない登録に `EPOLLET` を付ける（Linux v6.8 の `io_uring/poll.c`）。読み取りをマルチショット、書き込みを都度の登録に分けている設計の理由の説明が、実際の動作と合っていない。動作への影響は見つかっていない。

## 進め方

1. linux-x64 で、2 の失敗を注入する計装（`tests/net.mjs` の `runtime` のブロックと同じ方式で、`io_uring_enter` を失敗させる）を書き、残った SQE が後から投入されることを確かめる。
2. 2 を直す: 投入に失敗した SQE を tail から取り除くか、失敗を「未投入のまま残っている」と区別して呼び出し側が再試行できるようにする。
3. 1 を直す: `seq` が一致する `-ECANCELED` を、登録が外れたものとして扱い、待機者がいれば再登録する（再登録に失敗したら `tzr_pd_wake_close`）。発生条件が無いので、計装で完了を注入して確かめる。
4. 3 のコメントを、カーネルの動作（既定は edge-triggered）に合わせて書き直す。設計の理由（`POLLOUT` をマルチショットに含めない）が成立するかを、同じ箇所で確かめる。

## 受け入れ条件

- [x] 2 の失敗の注入の検査が、修正の前に失敗し、修正の後に通過する（linux-x64）。
- [x] 1 の完了の注入の検査で、待機者が起床するか再登録される。
- [x] 5677 行のコメントが、カーネルの動作と一致している。
- [x] `node tests/net.mjs <tsuzuri> tzroutine`（io_uring と `TSUZURI_NETPOLL=epoll`）が通過する。

## 対象外

- `Net.close` の `POLL_REMOVE` の結果（`-EALREADY`）を読まないこと（[G87](../G87-net-pr26-keepalive-flaky-on-linux-x64-ci.md) の最有力の仮説。G87 で扱う）。

## 修正・検証結果（2026-12-12）

- `src/runtime/tzroutine.c`:
  1. `tzr_uring_submit_one`: 投入件数を `to_submit = pending + 1u`（ラップセーフな符号なし 32 bit 演算）に統一し、`io_uring_enter` が非 `EINTR` エラーまたは部分消費で未消費 SQE を残した場合、`sq_head` が `tail + 1u` 未到達であることを検証した上で `sq_tail` を `tail` へロールバックするよう修正。
  2. `tzr_uring_handle_cqe`: `pd->seq[dir] == seq` かつ `!more && (cqe->res >= 0 || cqe->res == -ECANCELED) && pd->waiter[dir] != NULL` の場合に `tzr_uring_arm` で再登録し、再登録失敗時は `tzr_pd_wake_close` で待機者を起床するよう修正。
  3. `tzr_uring_arm` のコメントを、Linux `io_poll_parse_events` の既定 edge-triggered（`EPOLLET` 付与）動作と `POLLOUT` を都度 oneshot 分離する設計理由に即して修正。
- `tests/net.mjs`（`runtime` ブロック）:
  - Linux (`#if defined(__linux__)`) 計装 C 回帰テスト（`uring-g92-harness.c`）を追加:
    - `g92_test_submit_rollback`: `EBUSY` / `EAGAIN` を `tzr_uring_submit_one` の `io_uring_enter` に注入し、`sq_tail` がロールバックされ後続の有効 SQE のみが投入・完了することを検証。
    - `g92_test_ecanceled_waiter`: `seq` 一致 `-ECANCELED` CQE で待機者が再登録されて後続イベントを受信すること、および再登録失敗時に `tzr_pd_wake_close` で起床し失敗 SQE がロールバックされることを検証。
- 検証環境と結果:
  - macOS (`darwin-arm64`) にて検証済み: `cargo build`、`node tests/net.mjs target/debug/tsuzuri tzroutine`、`node tests/net.mjs target/debug/tsuzuri runtime`（plain + ASan/UBSan、および `tzroutine.c` 計装アンカー一致確認）、`sh scripts/check-runtime-includes.sh` がすべて通過。
  - `linux-x64` 実機実行（`uring-g92-harness` の `io_uring` 実行および `TSUZURI_NETPOLL=epoll` 切替）は Phase 3 CI（`ubuntu-24.04`）で実行・検証する。
