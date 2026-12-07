# PR21: tzroutine ネットポーラーの OS ネイティブ完了型・高スケーラブル I/O 化（Windows `IOCP`・Linux `io_uring`）

| 項目 | 内容 |
| --- | --- |
| ID | PR21 |
| 分類 | 実行速度・並行スケーラビリティ（多数の並行ソケット待機・送受信のシステムコールと起床コスト削減） |
| 優先度 | P3（Windows での多数接続時の $O(N)$ `WSAPoll` ボトルネックを解消し、Linux での並列ソケット I/O のシステムコール遷移を削減する） |
| 規模 | XL |
| 依存 | [TZ08](../_features/_completed/TZ08-blocking-calls-netpoller.md), [E09](../_features/_completed/E09-network.md), ([PR11](_completed/PR11-net-sync-io-fast-path.md)) |
| 後続 | – |
| 関連 | [E22](../_features/E22-net-buffer-io-and-nodelay.md), [E23](../_features/E23-net-vectored-write-and-unix-sockets.md) |
| 状態 | todo |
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

- [ ] Phase 1: Windows ネットポーラーが `WSAPoll`＋UDP kick を廃止して IOCP の $O(1)$ 通知で動作し、並行接続スケーラビリティが改善する。
- [ ] Phase 2: Linux で `io_uring` 利用可能時にシステムコール数が削減され、非対応／制限環境では `epoll` へ透過フォールバックする。
- [ ] TZ08 の並行クローズ安全性・TSan / ASan・`sh scripts/check-runtime-includes.sh` がすべて通過する。

## 対象外

- ユーザー向け公開 API への OS 固有リング操作の露出。
