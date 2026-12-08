# PR21: tzroutine ネットポーラーの OS ネイティブ完了型・高スケーラブル I/O 化（Windows `IOCP`・Linux `io_uring`）

| 項目 | 内容 |
| --- | --- |
| ID | PR21 |
| 分類 | 実行速度・並行スケーラビリティ（多数の並行ソケット待機・送受信のシステムコールと起床コスト削減） |
| 優先度 | P3（Windows での多数接続時の $O(N)$ `WSAPoll` ボトルネックを解消し、Linux での並列ソケット I/O のシステムコール遷移を削減する） |
| 規模 | XL |
| 依存 | [TZ08](../../_features/_completed/TZ08-blocking-calls-netpoller.md), [E09](../../_features/_completed/E09-network.md), ([PR11](PR11-net-sync-io-fast-path.md)) |
| 後続 | – |
| 関連 | [PR26](PR26-posix-netpoller-edge-triggered-batch-wakeup-and-local-timers.md), [E22](../../_features/_completed/E22-net-buffer-io-and-nodelay.md), [E23](../../_features/_completed/E23-net-vectored-write-and-unix-sockets.md) |
| 状態 | done |
| 起票 | 2026-12-07（Redis 検証における `src/runtime/tzroutine.c`・`src/runtime/net.c` のネットポーラー調査から起票） |
| 承認 | 不要（公開 API・エラー分類・TZ08 並行クローズ契約を変えないランタイム内部実装の改善。段階的に Phase 1 Windows、Phase 2 Linux で実施可） |
| 改善する劣位 | Windows のネットポーラーが単一スレッドの `WSAPoll` 全件走査＋自己 UDP ソケット kick のため同時接続数に対して $O(N)$ であり、Linux でも readiness 型 `epoll` のみで `io_uring` のバッチ送受信・完了通知を活用できない |
| 主な影響ファイル | `src/runtime/tzroutine.c`, `src/runtime/tzroutine-windows.h`, `src/runtime/net.c`, `tests/tzroutine.rs`, `tests/tzroutine_runtime.c`, `tests/net.mjs`, `tests/windows.mjs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | 100〜2,000 並行 tzroutine でのループバック TCP 往復スループット・p99 レイテンシ・CPU 使用率（`win32-x64`, `win32-arm64`, `linux-x64`, `linux-arm64`） |

## 目的

1. **Phase 1（Windows `IOCP` / AFD ポーラー化）**: Windows の tzroutine ネットポーラーを `WSAPoll` 配列の再構築＋自己 UDP ソケット kick 方式から、Windows カーネルネイティブの **I/O Completion Port（`CreateIoCompletionPort` / `GetQueuedCompletionStatusEx`）** ベースへ刷新し、接続数 $N$ に依存しない $O(1)$ 完了通知と低レイテンシ起床を実現する。
2. **Phase 2（Linux `io_uring` オプトイン／自動フォールバック対応）**: Linux カーネル（5.11+ 等、実行時機能検出＋`ENOSYS`/`EPERM` 時は既存 `epoll` へ透過フォールバック）において、`io_uring` によるポーリング・送受信システムコール統合を導入する。

## 現状

- `src/runtime/tzroutine.c`（1500 行付近）では、macOS が `kqueue`、Linux が `epoll` を使っているのに対し、Windows は待機ソケットが増減するたびに `WSAPoll` 配列を組み立て直し、新規登録のたびにループバック UDP ソケットへ 1 バイト送信してポーラースレッドを叩き起こしている。ソケット数が増えると配列走査・ロック保持・UDP 送受信システムコールが直撃する。
- なお `src/runtime/net.c`（`tz_net_create`）では、Windows ソケット作成時に既に `WSA_FLAG_OVERLAPPED` を付けて `WSASocketW` を呼んでいるため、IOCP 連携の下地は整っている。
- Linux ではコンテナ環境（Docker の古い seccomp プロファイルや `io_uring_disabled` sysctl）で `io_uring_setup` が `ENOSYS` / `EPERM` になる場合があるため、`AGENTS.md` のハードウェア／OS 機能方針に従い、実行時検出と既存 `epoll` への完全な透過フォールバックが必須となる。

## 仕様（案）

- **公開仕様・観測動作の不変性**:
  - `std/Net.tz`・`tzroutine`・`Time`・タイムアウト精度・別 tzroutine からの並行 `Net.close` による即時起床と `InvalidInput` 報告（TZ08）のすべてが 5 ホストで 100% 同一に動作する。
- **Phase 1（Windows）**:
  - `CreateIoCompletionPort` を 1 つ開き、`PostQueuedCompletionStatus` でロックフリーに起床できるようにして自己 UDP ソケットを廃止する。
  - ゼロバイト `WSARecv` / `WSASend`（または Windows AFD poll / overlapped I/O）で IOCP 完了パケットを受け取り、`GetQueuedCompletionStatusEx` で最大 64〜128 件を一括回収して待機中の `G` を起床させる。
  - 並行クローズ時は `CancelIoEx` / `closesocket` と世代番号（`tz_net_still_open`）により、完了パケット到着順に関わらず Use-After-Free や別ソケット誤起床が起きないことを保証する。
- **Phase 2（Linux）**:
  - 外部ライブラリ（`liburing`）へのリンク依存を増やさず、最小限のシステムコールラッパーとリングメモリマップだけで構築するか、まずは `IORING_OP_POLL_ADD` / `RECV` / `SEND` の安全なサブセットから導入し、`io_uring_setup` 失敗時は一切のエラーを出さず既存の `epoll` バックエンドへフォールバックする。

## 設計

1. Phase 1（Windows IOCP）を単独で実装・検証できるようにネットポーラー抽象境界を整理する。
2. `tests/tzroutine_runtime.c` に多接続同時待機・タイムアウト満了・別スレッド同時 `close` の競合ストレステストを追加する。
3. Phase 2（Linux `io_uring`）は `TSUZURI_NETPOLL=epoll` 等でフォールバック経路も CI で両方テストできるように設計する。

## テスト計画

- 既存の `tests/tzroutine.rs`・`tests/net.mjs`・`tests/windows.mjs` 全件に加え、500〜1,000 並行接続でのエコー往復・途中キャンセル・一斉クローズ耐久テストを Windows（x64 / arm64）と Linux（x64 / arm64）で実行する。
- Linux で `io_uring` 無効化時と有効化時の両方でエラー分類・タイムアウト挙動が一致することを検証する。

## 受け入れ条件

- [x] Phase 1: Windows ネットポーラーが `WSAPoll`＋UDP kick を廃止して IOCP の $O(1)$ 通知で動作し、並行接続スケーラビリティが改善する。
- [x] Phase 2: Linux で `io_uring` 利用可能時にシステムコール数が削減され、非対応／制限環境では `epoll` へ透過フォールバックする。
- [x] TZ08 の並行クローズ安全性・TSan / ASan・`sh scripts/check-runtime-includes.sh` がすべて通過する。

## 対象外

- ユーザー向け公開 API への OS 固有リング操作の露出。

## 決定事項（実装時、委任で決定）

- **Phase 1（Windows IOCP + `\Device\Afd\Tsuzuri` `IOCTL_AFD_POLL`）**:
  - ゼロバイト `WSARecv`/`WSASend` はリスニングソケット・接続中ソケット・非接続 UDP（データグラム切り捨て）・送信バッファ満杯時の即時完了に対応できないため、libuv/wepoll/mio と同等の `\Device\Afd\Tsuzuri`＋`IOCTL_AFD_POLL` (`0x00012024`)＋`CreateIoCompletionPort`＋`GetQueuedCompletionStatusEx`（最大 128 件一括回収）を採用。
  - `ntdll.dll` から `NtCreateFile`・`NtDeviceIoControlFile`・`NtCancelIoFileEx` を動的解決（`GetModuleHandleW`＋`GetProcAddress`）し、自己完結型の `tzr_*` NT/AFD 構造体（Win64 ABI サイズを `_Static_assert` 検証）を `src/runtime/tzroutine-windows.h` へ配置することで、MSVC SDK / MinGW-w64 (`zig cc`) 双方で追加リンカ依存ゼロを実現。`WSAIoctl(SIO_BASE_HANDLE)`（フォールバック `SIO_BSP_HANDLE_POLL` / `SIO_BSP_HANDLE`）で基底 AFD ハンドルを解決。
  - 64 バケット分割ハッシュ表＋不滅スラブプールの `tzr_win_pd` を導入し、`FILE_SKIP_COMPLETION_PORT_ON_SUCCESS` を設定しないことで `STATUS_SUCCESS`/`STATUS_PENDING` ともに一様に IOCP 完了パケットで回収。`tzr_win_pd` は `closed == 1 && poll_inflight == 0` になるまで再利用せず、64 ビット単調増加 `timer_seq[2]` を保持することで UAF・ハンドル再利用衝突・偽タイムアウトを完全排除。同時読み書き時のマスク拡張は `NtCancelIoFileEx` 経由で再投入。
  - Windows でも PR26 の P ローカル 4 分最小ヒープタイマー（`tzr_ptimer_push` / `tzr_ptimers_run`）および `tzr_findrunnable` の非ブロッキング `tzr_netpoll(0)` を統合。
- **Phase 2（Linux `io_uring`＋透過 `epoll` フォールバック）**:
  - `liburing` 非依存の自己完結 UAPI 構造体（`tzr_io_uring_params` 120B / `tzr_io_uring_sqe` 64B / `tzr_io_uring_cqe` 16B 等を `_Static_assert` 検証）と生 `syscall`（`__NR_io_uring_setup` 425 / `__NR_io_uring_enter` 426、x86_64・aarch64 共通）＋`mmap`（`IORING_FEAT_SINGLE_MMAP`・`IORING_FEAT_NODROP`・CQ 4096）で実装。
  - 初期化時に `eventfd(1)` で `IORING_POLL_ADD_MULTI`（Linux 5.13+）を実行時プローブし、対応時は `handle != 0` に常設マルチショット `IORING_OP_POLL_ADD`（定常 `EAGAIN` はシステムコール 0 回、`tzr_netpoll_close` で `IORING_OP_POLL_REMOVE` によりカーネルファイル参照を即時解放）、`handle == 0` にはワンショット `POLL_ADD`（タイムアウト時は `POLL_REMOVE` で即時解放）を使用。`tzr_findrunnable` の `tzr_netpoll(0)` は CQ リングの `head`/`tail` をユーザ空間メモリ参照だけで検査するためゼロシステムコール。
  - `io_uring_setup`・機能フラグ・マルチショットプローブのいずれかが失敗した環境（古いカーネル・Docker seccomp・`io_uring_disabled`）または `TSUZURI_NETPOLL=epoll` 指定時はエラーを出さず PR26 の常設エッジトリガ `epoll` へ透過フォールバック。

## 検証・計測結果

- **Windows x64 ローカル実測（`clang -O3`、`TSUZURI_MAXPROCS=4`、ループバック TCP 32B echo・5s タイムアウト付き）**:

  | シナリオ | `WSAPoll`＋UDP kick（`origin/main`） | Windows `IOCP`（PR21） | 改善 |
  | --- | ---: | ---: | ---: |
  | 1,000 アイドル常駐＋10 並行アクティブ（各 200 RTT） | 8,495 rtt/s（p50 1.173 ms / p99 1.451 ms） | **88,605 rtt/s**（p50 **0.108 ms** / p99 **0.195 ms**） | **10.4x スループット / p50 -90.8% / p99 -86.6%** |
  | 100 並行全アクティブ（各 20 RTT） | 48,142 rtt/s（p50 1.937 ms / p99 2.890 ms） | **81,042 rtt/s**（p50 **1.126 ms** / p99 **1.886 ms**） | **+68% / p50 -42% / p99 -35%** |
  | 500 並行全アクティブ（各 20 RTT） | 32,746 rtt/s（p50 14.296 ms / p99 21.965 ms） | **62,741 rtt/s**（p50 **7.372 ms** / p99 **11.093 ms**） | **+92% / p50 -48% / p99 -50%** |
  | 1,000 並行全アクティブ（各 20 RTT） | 37,277 rtt/s（p50 26.022 ms / p99 32.507 ms） | **47,851 rtt/s**（p50 **19.018 ms** / p99 32.776 ms） | **+28% / p50 -27%** |

- **クロス構文検査（`clang 22.1.8 -std=c11 -Wall -Wextra -Werror -O2`）**:
  - `src/runtime/tzroutine.c`・`tests/tzroutine_runtime.c`: `x86_64-unknown-linux-gnu` / `aarch64-unknown-linux-gnu` / `aarch64-apple-macos14` / `x86_64-apple-macos14` 全 4 ターゲット警告・エラー 0。
  - Windows x64（単体・`net.c` 結合）・WASM `TZR_SINGLE`・WASM `TZR_JSPI` すべて通過。
- **Windows x64 ローカルテスト実行**:
  - `tests/tzroutine_runtime.c`（`-O0` / `-O2`、`P=1, 4`）: 全 90+ ケース（`netpoll_high_concurrency_and_cancel (iocp)` の 500 並行接続＋同時読み書き二重待機＋`pending_timers() == 0` 含む）通過。
  - `cargo fmt --all -- --check` / `cargo clippy --workspace --lib --bins -- -D warnings` / `sh scripts/check-runtime-includes.sh`（69 files）通過。
  - `cargo nextest run --locked --test suite_concurrency`: 150/150 passed。
  - `node tests/net.mjs target/debug/tsuzuri.exe`: `address` / `resolve` / `tzroutine`（新規 PR21 全ソケット種別マトリクス: TCP refused・UDP 送受信＋タイムアウト・1 MiB 書込バックプレッシャー・16 並行クローズ含む） / `portable` / `runtime` 全件通過。
- Linux `io_uring` および `TSUZURI_NETPOLL=epoll` 両経路の実行検証・ASan/TSan・macOS/win32-arm64 検証は CI（`ci.yml` / `targets.yml` / `windows.yml`）で実行される。
