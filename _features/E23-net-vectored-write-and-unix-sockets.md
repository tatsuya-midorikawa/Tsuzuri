# E23: スキャッタ・ギャザー送信 `Net.write_vectored`（`writev` / `WSASend`）と Unix ドメインソケット（`AF_UNIX`）

| 項目 | 内容 |
| --- | --- |
| ID | E23 |
| 優先度 | P2（大ペイロード送信時のフレーミング結合コピーを排除し、同一ホスト上の DB・キャッシュ・IPC 通信の RTT を半減させる） |
| 規模 | L |
| 依存 | [E09](_completed/E09-network.md), ([E22](_completed/E22-net-buffer-io-and-nodelay.md)) |
| 後続 | – |
| 関連 | [PR11](../_perfs/_completed/PR11-net-sync-io-fast-path.md), [TZ08](_completed/TZ08-blocking-calls-netpoller.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roc-redis` を参考にした Redis 実装と `hiredis`・`redis-rs` の I/O 比較から起票） |
| 承認 | 要確認（Unix ソケットの型設計: 別型 `UnixStream` / `UnixListener` か `TcpStream` 共有か、および `write_vectored` の引数型の確定） |
| 改善する劣位 | ヘッダと大きなバイナリ値を 1 回の送信にまとめる際に毎回連続バッファへの事前結合コピーが必要であり、またローカル Redis / PostgreSQL / Docker / LSP 連携で使われる Unix ドメインソケットが `std/Net.tz` にない |
| 主な影響ファイル | `std/Net.tz`, `src/runtime/net.c`, `src/check/builtins.rs`, `src/llvm/emitter_builtins.rs`, `tests/net_api.rs`, `tests/net.mjs`, `tests/windows.mjs`, `tests/std_argument_order.rs`, `docs/language.md`, `docs/architecture.md` |

## 目的

1. 複数のバイトバッファを事前連結なしに 1 回のカーネル呼び出し（POSIX `writev` / Windows `WSASend`）で全バイト送信する **`Net.write_vectored`** を提供する。
2. macOS・Linux・Windows（Windows 10 1803 以降の Winsock `AF_UNIX` ストリーム）の全 5 ホストで一貫して動作する **Unix ドメインストリームソケット** を提供する。

## 現状

- Redis の `SET key <4MiB payload> PX 86400001` や HTTP レスポンス（ステータス行＋ヘッダ＋ボディ）を送る際、複数回 `Net.write` を呼ぶと余分なシステムコールとパケット分割が発生し、1 回にまとめようとすると 4 MiB のペイロードを含む連続配列を毎回確保・コピーする必要がある。
- また [E09](_completed/E09-network.md) では Unix ドメインソケットが対象外のまま残されており、ローカルホスト上の Redis（`/tmp/redis.sock`）・PostgreSQL（`.s.PGSQL.5432`）・Docker Engine（`/var/run/docker.sock`）へ接続できず、TCP ループバックより 30〜50% 低い RTT も活用できない。

## 仕様（案）

- **1. `Net.write_vectored`**:
  - 複数のバイト配列／スライスを受け取り、合計バイト数がすべて送られるまで deadline 内で `writev`（POSIX、`IOV_MAX` を超える場合は複数バッチに自動分割し、部分送信時はオフセットを進めて継続）または `WSASend`（Windows、`WSABUF` 配列）を繰り返す。
  - 空チャンクはスキップし、全チャンク合計が 0 バイトなら何も送らず `Ok ()`。SIGPIPE 抑止（Linux `MSG_NOSIGNAL` または `sendmsg`、macOS `SO_NOSIGPIPE`）を既存の `tz_net_send_stream` と完全に一致させる（**重要**: Linux の `writev` 自体はフラグを取れないため、`MSG_NOSIGNAL` を付けるために POSIX 側は **`sendmsg` + `msghdr.msg_iov`** を使うこと！これによりピア切断時に `SIGPIPE` でプロセスが死なない不変条件を守れる）。
- **2. Unix ドメインストリームソケット（`AF_UNIX`）**:
  - 型設計の選択肢（着手前に確定）：
    - **案 A（専用型 `UnixStream`・`UnixListener`）**: IP アドレスを持たないため `stream_local_addr` がダミー IP を返す不自然さがなく、型安全。`connect_unix`・`bind_unix`・`accept_unix`・`read` / `write`（または `UnixStream` 用関数）・`close_unix`・`with_unix_connection` を提供。
    - **案 B（`Address` またはストリーム共有）**: 送受信関数を共通化できる一方、`peer_addr` の表現が変わる。案 A の方が既存の `TcpStream { id, local: Address, peer: Address }` の型・ABI を 1 byte も変えずに済む。
  - パス検証: 空パス・NUL バイト含有パス・OS の `sun_path` 上限（macOS 104 bytes、Linux / Windows 108 bytes の有効終端長）超過はシステムコール前に厳密に `InvalidInput` とする。Windows のパスエンコーディング（UTF-8 `sun_path`）と長い一時ディレクトリ下でのテストパス長に配慮する（`.github/instructions/ci.instructions.md` 準拠）。
  - 抽象名前空間ソケット（Linux 固有の先頭 NUL）は 5 ホスト間の可搬性がないため受け付けない（NUL 拒否で統一）。
  - TZ08 のネットポーラー待機・並行クローズ起床・タイムアウト契約は `TcpStream` と完全に同一とする。

## 設計

1. `src/runtime/net.c` に `sendmsg`（POSIX、`MSG_NOSIGNAL` 付き `iovec`）／`WSASend`（Windows、`WSABUF`）を用いた部分送信再開ループを実装する（スタック上に小規模 `iovec[16]` を置き、それを超える場合のみ一時確保または分割送信）。
2. `AF_UNIX` 用の `sockaddr_un` 構築（5 ホスト対応、`SO_NOSIGPIPE` / `SOCK_CLOEXEC` / `O_NONBLOCK` / `FIONBIO` 設定）とソケット表種別 `TZ_NET_UNIX_STREAM` / `TZ_NET_UNIX_LISTENER` を追加する。
3. ケイパビリティ監査（`tsuzuri audit`、[E15](_completed/E15-trust-boundary-and-capabilities.md)）で Unix ソケット操作がネットワーク／ファイルシステム権限として適切に報告されることを確認する。
4. `docs/language.md`・`Tsuzuri-Reference`・`tests/std_argument_order.rs` を更新する。

## テスト計画

- `write_vectored`: 空配列、空チャンク混在、`IOV_MAX`（1024）超のチャンク数、数 MiB の複数チャンク（カーネル送信バッファ飽和による部分送信再開経路の強制通過）、切断済みピアへの送信（`SIGPIPE` で死なず `ConnectionReset` になること）を 5 ホストで検証する。
- Unix ソケット: 短い一時ディレクトリ（`/tmp` / `%TEMP%` 直下の短いファイル名）での `bind` → `connect` → 双方向送受信 → `shutdown` → `close`、タイムアウト、上限長超過パス・NUL 含有パスの `InvalidInput`、存在しないパスの `NotFound` を macOS・Linux・Windows で検証する。

## 受け入れ条件

- [ ] `Net.write_vectored` が部分送信再開・`IOV_MAX` 超過・ピア切断時の `SIGPIPE` 抑止を含め全 5 ホストで正しく動作する。
- [ ] Unix ドメインソケットが macOS・Linux・Windows（x64 / arm64）で一貫したエラー分類・タイムアウト・TZ08 協調待機とともに動作する。
- [ ] `tsuzuri audit`・`sh scripts/check-runtime-includes.sh`・`tests/std_argument_order.rs`・`docs/language.md`・`Tsuzuri-Reference` が更新・通過している。

## 対象外

- Unix ドメインデータグラム（`SOCK_DGRAM`）およびファイル記述子パッシング（`SCM_RIGHTS`、Windows 非対応のため対象外）。
