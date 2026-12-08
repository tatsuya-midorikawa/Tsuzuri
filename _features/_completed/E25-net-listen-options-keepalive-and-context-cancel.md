# E25: `Net` サーバー向けリスナー設定（`backlog`・`SO_REUSEPORT`）・TCP Keep-Alive・`Context` 連動キャンセル

| 項目 | 内容 |
| --- | --- |
| ID | E25 |
| 優先度 | P2（高並行接続バースト時の SYN ドロップ防止・マルチアクセプタ拡張・半開接続検知・グレースフルシャットダウンを標準 `Net` で完結させる） |
| 規模 | M |
| 依存 | [E09](E09-network.md), [TZ07](TZ07-context-errgroup.md), [TZ08](TZ08-blocking-calls-netpoller.md), ([E22](E22-net-buffer-io-and-nodelay.md)) |
| 後続 | – |
| 関連 | [E23](../E23-net-vectored-write-and-unix-sockets.md), [PR21](../../_perfs/_completed/PR21-netpoller-windows-iocp-and-linux-io-uring.md), [PR26](../../_perfs/_completed/PR26-posix-netpoller-edge-triggered-batch-wakeup-and-local-timers.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roux-webserver` の `Churn` 高並列接続ワークロード検証と `src/runtime/net.c`・`std/Context.tz` の連携調査から起票） |
| 承認 | 承認済み（実装時委任で確定） |
| 改善する劣位 | `src/runtime/net.c` の `listen` バックログが `128` 固定で変更できず、マルチコア accept 用の `SO_REUSEPORT`・長寿命 SSE/WebSocket 用の `SO_KEEPALIVE` がなく、また `TZ07` の `Context` キャンセルで待機中の `accept` / `read` / `write` / `connect` を中断する標準手段がない |
| 主な影響ファイル | `std/Net.tz`, `src/runtime/net.c`, `src/check/builtins.rs`, `src/llvm/emitter_builtins.rs`, `tests/net_api.rs`, `tests/net.mjs`, `tests/windows.mjs`, `tests/std_argument_order.rs`, `docs/language.md`, `docs/architecture.md` |

## 目的

[E22](E22-net-buffer-io-and-nodelay.md)（`read_into`・`write_slice`・`set_nodelay`）および [E23](../E23-net-vectored-write-and-unix-sockets.md)（`write_vectored`・`AF_UNIX`）と重ならないサーバー運用・制御面のミッシングリンクとして、以下 3 点を `std/Net.tz` に追加する：

1. **リスナー構成オプション `Net.ListenOptions` と `Net.bind_with`**（`backlog` 指定と安全な `reuse_port`）。
2. **TCP Keep-Alive 設定 `Net.set_keepalive`**（長寿命 SSE / HTTP/2 / コネクションプールの死活監視）。
3. **`Context`（[TZ07](TZ07-context-errgroup.md)）との統合キャンセル・デッドライン連携**（サーバーのグレースフルシャットダウンやリクエストスコープ期限の一元伝播）。

## 現状

- **`listen` バックログ 128 固定の限界**:
  - `src/runtime/net.c` の `tz_net_bind_listener` は `listen(fd, 128)`（`SOMAXCONN` ではなくリテラル `128`）にハードコードされている。`roux-webserver` の `Churn` や数千並列接続バーストでは、バックログが 128 だと OS の SYN / accept キュー溢れによる再送タイムアウト（1 秒ストール）が起きるため、Rust / Go / C の本番サーバーは `1024`〜`4096`（または `SOMAXCONN`）を設定している。
  - また Linux（および BSD/macOS）でコアごとの専用 accept ループや無停止リロードを行う `SO_REUSEPORT` を設定する手段がない。
- **TCP Keep-Alive 不在**:
  - `/sse` のような一方向ストリームやアイドル Keep-Alive 接続では、NAT 切断や対向クラッシュを検知するために `SO_KEEPALIVE`（およびアイドル秒数 `TCP_KEEPIDLE` / `TCP_KEEPALIVE`）が不可欠だが、[E22](E22-net-buffer-io-and-nodelay.md) は `TCP_NODELAY` のみを対象としている。
- **`Context` と `Net` の分断**:
  - [TZ07](TZ07-context-errgroup.md) で Go 相当の `Context`（キャンセル伝播と絶対時刻 `deadline`）が導入されたにもかかわらず、`Net` の全関数は依然として相対ミリ秒 `Maybe<i64>` しか受け取らない。そのため親 `Context` がキャンセルされたときにブロック中の `Net.accept` や `Net.read` を起こすには、利用者が毎回別 `tzroutine` を立てて `Context.done` を待ちソケットを強制 `Net.close` するボイラープレートを書く必要がある。

## 仕様（案）

D-59 の `Net` モジュール規則（ハンドル第 1 引数、`bind_with` はオプション → アドレス順）および 5 ホストの一貫性原則に従う：

1. **`Net.ListenOptions` と `Net.bind_with`**:
   - `record ListenOptions { backlog: i64, reuse_port: bool }`（`Net.default_listen_options` は `{ backlog: 1024, reuse_port: false }` 等。既存の `Net.bind` も既定バックログを `128` → `1024` / `SOMAXCONN` 相当へ改善可能か確認し、`backlog <= 0` は `InvalidInput` とする）。
   - **重要（5 ホスト間の `reuse_port` セマンティクス安全性）**:
     - Linux では `SO_REUSEPORT` が同一 UID ソケット間のカーネル負荷分散を行う。macOS / BSD でも `SO_REUSEPORT` が利用可能（負荷分散挙動の差は文書化）。
     - **Windows には `SO_REUSEPORT` が存在せず、Windows の `SO_REUSEADDR` は別プロセスのポート乗っ取り（セキュリティ脆弱性！）を許す全く別の危険な意味を持つ**（現在は `SO_EXCLUSIVEADDRUSE` 等で保護されているか確認すること！）。したがって `AGENTS.md` の「要求されたバックエンド／機能が使えない場合は黙って別経路にせずエラーにする」原則に従い、Windows（および WASI）で `reuse_port: true` が明示指定された場合は決して `SO_REUSEADDR` にすり替えず、明確な `Os.Error`（`Unsupported` / `InvalidInput`）を返して文書化する！
2. **TCP Keep-Alive（`Net.set_keepalive`）**:
   - `Net.set_keepalive :: own TcpStream -> own Maybe<i64> -> IO<Result<unit, Os.Error>>`
     - `None`: `SO_KEEPALIVE = 0`（無効化）。
     - `Some idle_ms`（`idle_ms >= 1000` 等、範囲外は `InvalidInput`）: `SO_KEEPALIVE = 1` に加え、Linux `TCP_KEEPIDLE`、macOS `TCP_KEEPALIVE`、Windows `SIO_KEEPALIVE_VALS`（`WSAIoctl` `tcp_keepalive` 構造体）で全 5 ホスト共通にアイドル開始時間を設定する！
3. **`Context` 連動キャンセル・デッドライン**:
   - 方式 A（`Context` 対応オーバーロード `Net.connect_ctx`・`accept_ctx`・`read_ctx` / `read_into_ctx`・`write_slice_ctx`）または方式 B（ストリーム／リスナーへのキャンセルトークン紐付け、あるいは `tzr_netpoll_wait` が `Context` のキャンセル状態と `Context.deadline` を直接監視してソケットを閉じずに `TimedOut` / `Cancelled` で起床させる仕組み）：
     - **ソケットを破壊せずに待機だけを中断できること**（特に `accept_ctx` でシャットダウン通知を受けたり、1 リクエストの読み取りだけをタイムアウトさせてログを出してからグレースフルに `408 Request Timeout` を返してクローズする場合に極めて有用！）。
     - 既にキャンセル済みの `Context` を渡した場合はシステムコールを発行せず即座にエラーで返る。

## テスト計画

- `Net.bind_with { backlog: 2048, reuse_port: false }` で 512 並列同時 `connect` バーストが 1 件も取りこぼさず受理されることを全 5 ホストで検証する。
- `reuse_port: true` が Linux / macOS で 2 つのリスナーの同一ポートバインドを許可し、Windows で安全にエラーを返す（不正な `SO_REUSEADDR` ポート乗っ取りを起こさない）ことを検証する。
- `Net.set_keepalive (Some 5000)` / `None` が macOS・Linux・Windows のすべてで成功し、不正値 `Some 0` / `Some (-1)` が `InvalidInput` になることを検証する。
- `Context.with_cancel` で別 `tzroutine` から `cancel()` を呼んだ瞬間に、ブロック中の `accept` / `read` が数ミリ秒以内に起床して終了することを全 5 ホスト（および `--wasm-feature jspi` 対象範囲）で検証する。

## 受け入れ条件

- [x] `Net.ListenOptions` / `Net.bind_with`・`Net.set_keepalive`・`Context` キャンセル連携が全 5 ホストで設計どおり一貫動作する。
- [x] Windows で `SO_REUSEADDR` によるポートハイジャック脆弱性を絶対に導入しないことがテストで保証されている。
- [x] `sh scripts/check-runtime-includes.sh`・`tests/std_argument_order.rs`・`docs/language.md`（分割章 `docs/language/02-io-trap-debug-test.md`）・`docs/architecture/02-build-cache-and-platform.md` が更新・通過している（統合生成および `Tsuzuri-Reference` 同期はバッチ統合フェーズで一括反映）。

## 決定事項（実装時、委任で決定）

1. **`ListenOptions`・`bind_with`・`with_listener_with` および 5 ホスト間の `SO_REUSEPORT` 安全性契約**:
   - `record ListenOptions { backlog: i64, reuse_port: bool } deriving (Eq)`、`pure def default_listen_options :: ListenOptions`（`{ backlog: 1024, reuse_port: false }`）、`def bind_with :: own ListenOptions -> own Address -> IO<Result<TcpListener, Os.Error>>`、`def with_listener_with` を追加した。
   - `backlog <= 0` はシステムコール前に確定的に `InvalidInput`（`code == 0`）を返却する。Windows で `backlog > 200` が指定された場合は Winsock の正整数 200 クランプを回避するため `SOMAXCONN_HINT(min(backlog, 65535))` を使用する。
   - Windows および `--wasm-feature net` で `reuse_port: true` が要求された場合は、`SO_REUSEADDR` へ一切フォールバックせず（Windows は常に `SO_EXCLUSIVEADDRUSE` を維持）、確定的に `InvalidInput`（Windows は `WSAENOPROTOOPT`）を返却する。Linux・macOS では `SO_REUSEADDR` と併せて `SO_REUSEPORT` を設定する。
2. **`Net.set_keepalive` の 5 ホスト統一インターフェース**:
   - `def set_keepalive :: own TcpStream -> own Maybe<i64> -> IO<Result<unit, Os.Error>>` を追加した（`Net.__option` の `operation == 2`）。
   - `None` は `SO_KEEPALIVE = 0` で無効化し、`Some idle_ms`（`1..=2147483647` ミリ秒、範囲外は `InvalidInput`／`code == 0`）は `SO_KEEPALIVE = 1` に加え、Linux `TCP_KEEPIDLE`・macOS `TCP_KEEPALIVE`（ミリ秒から秒へ切り上げ、カーネル上限へクランプ）・Windows `WSAIoctl(SIO_KEEPALIVE_VALS)`（ミリ秒直接指定、プローブ間隔 1,000 ms）・Node.js WASM `socket.setKeepAlive(true, idle_ms)` を設定する。
3. **`Context` 連動 I/O と非破壊即時起床アーキテクチャ**:
   - `Context` は `Drop` を実装し未実行 `IO` クロージャへ捕捉できない（`E1005`）ため、`connect_ctx`・`accept_ctx`・`read_ctx`・`read_into_ctx`・`write_ctx`・`write_slice_ctx`・`recv_from_ctx` は `ref Context` を直接借用して実行する即時関数（`Result<T, Os.Error>`）とした。これにより `read_into_ctx` + `write_slice_ctx` の定常ループでヒープ確保数 `Alloc.since == 0` を達成した。
   - `src/runtime/tzroutine.c` の `tzr_ctx` にスタック常駐の `tzr_ctx_netwait` 双方向リストと `TZR_NW_CANCELED` 状態を追加し、`Context.cancel`（子孫コンテキストへの伝播を含む）およびデッドライン満了時に `kqueue` / `epoll` / `io_uring` / Windows `IOCP`（および `--wasm-feature jspi --wasm-feature net` の `ctx_wake`）の待機者をソケットを一切破壊せずに即時起床させる（キャンセル時は `Os.Interrupted`、期限満了時は `TimedOut`）。事前キャンセル・期限切れ `Context` はシステムコールを発行せず即座に返却する。

## 検証結果

- `cargo fmt --all -- --check`・`cargo clippy --workspace --lib --bins -- -D warnings`・`sh scripts/check-runtime-includes.sh`（69 ファイル）: 通過。
- `tsuzuri test --doc std --filter Net.`: 43/43 通過。
- `cargo nextest run --locked --lib -E "test(/pure_rules|stdlib/)"`: 17/17 通過。
- `cargo nextest run --locked --test suite_stdlib -E "test(/net_api|std_argument_order|std_examples|std_tags/)"`: 49/49 通過（`e25_listen_options_keepalive_and_context_cancel` で `-O0`・`-O3` 双方 `allocs=0` 確認）。
- `cargo nextest run --locked --test suite_types -E "test(/capabilities|effects_alloc/)"`: 42/42 通過。
- `node tests/net.mjs target/debug/tsuzuri.exe`: 512 並列同時 `connect` バースト全件受理、Windows `reuse_port` 拒否・排他保護、`set_keepalive`、`Context.cancel` 非破壊即時起床を含め `-O0`・`-O3` 全ケース通過。
- `node tests/net_wasm.mjs target/debug/tsuzuri.exe`: Node.js JSPI `-O0`・`-O3` 全ケース（`e25_ctx_and_options` 含む）通過。

## 対象外

- TLS ハンドシェイク統合（M14 と同様、暗号スタックは別パッケージ方針）。
