# E26: カーネル内ゼロコピーファイル送信 `Net.send_file`（Linux/macOS `sendfile`・Windows `TransmitFile` と透過フォールバック）

| 項目 | 内容 |
| --- | --- |
| ID | E26 |
| 優先度 | P3（静的ファイル配信・メディア配信・オブジェクトストレージ転送でユーザ空間へのページコピーとコンテキストスイッチを完全に除去する） |
| 規模 | M |
| 依存 | [E08](_completed/E08-os-api.md), [E09](_completed/E09-network.md), [TZ08](_completed/TZ08-blocking-calls-netpoller.md), ([E22](_completed/E22-net-buffer-io-and-nodelay.md)) |
| 後続 | – |
| 関連 | [E23](_completed/E23-net-vectored-write-and-unix-sockets.md), [E24](_completed/E24-buffered-io-reader-and-writer.md), [PR21](../_perfs/_completed/PR21-netpoller-windows-iocp-and-linux-io-uring.md), [PR26](../_perfs/_completed/PR26-posix-netpoller-edge-triggered-batch-wakeup-and-local-timers.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roux-webserver` 検証を踏まえた Web サーバーさらなる高速化施策として起票） |
| 承認 | 要確認（公開シグネチャ、ファイルカーソル位置を動かさない `offset` 明示方式、およびケイパビリティ監査の `fs` + `net` 要件の確定） |
| 改善する劣位 | ファイルを TCP ストリームへ送るには `File` からユーザ空間バッファへ `read` してから `Net.write` で再度カーネルへコピーするしかなく、ページキャッシュから NIC へのゼロコピー DMA 転送（`sendfile` / `TransmitFile`）が使えない |
| 主な影響ファイル | `std/Net.tz`, `std/File.tz`, `src/runtime/net.c`, `src/runtime/os.c`, `src/check/builtins.rs`, `src/llvm/emitter_builtins.rs`, `src/audit.rs`, `tests/net.mjs`, `tests/windows.mjs`, `tests/std_argument_order.rs`, `docs/language.md`, `docs/architecture.md` |

## 目的

オープン済みの `File.Handle` の指定オフセット区間 `[offset ..< offset + count]` を、ユーザ空間バッファを一切確保・経由せずカーネル内のページキャッシュから `TcpStream`（および [E23](_completed/E23-net-vectored-write-and-unix-sockets.md) 完了時は `UnixStream`）へ直接転送する **`Net.send_file`** を全 5 ホスト共通の意味論で提供する。

## 現状

- Go の `net.TCPConn.ReadFrom(*os.File)` や Rust / Nginx / Envoy の静的アセット配信・ストレージノード間レプリケーションは、OS の `sendfile(2)` / `TransmitFile` によってカーネル空間〜ユーザ空間間のメモリコピー 2 回分とシステムコール往復を完全にバイパスしている。
- 現行の Tsuzuri では `File.read_bytes` でファイル全体をヒープ `[ubyte]` に読み込むか、チャンクごとに `read` → `Net.write` を回す必要があり、大きなファイル配信でメモリ帯域とヒープ確保が発生する。

## 仕様（案）

D-59 の資源ハンドル規則および全 5 ホストの意味論統一に従う：

1. **公開シグネチャ（案）**:
   - `Net.send_file :: own TcpStream -> ref File.Handle -> own i64 -> own i64 -> own Maybe<i64> -> IO<Result<i64, Os.Error>>`
     - 引数: `stream`・`file`・`offset`（`>= 0`）・`count`（`>= 0`、最大送出バイト数）・`timeout_ms`。
     - `count == 0` のときは `offset >= 0` とハンドル有効性のみ確認して何も送らず `Ok 0` を返す。`offset < 0` または `count < 0` は `InvalidInput`。
     - **ファイル記述子のシーク位置の不変性（重要！）**: 複数の `tzroutine` が 1 つの読み取り専用 `File.Handle`（例: 共有アセットファイルやログセグメント）を同時に `ref File.Handle` で共有して別々のクライアントへ `send_file` できるよう、**`File.Handle` の現在シークオフセットを変更しない（`pread` と同じ位置独立セマンティクス）** とする！
       - Linux `sendfile(out_fd, in_fd, &off, count)`: `&off`（非 NULL ポインタ）を渡すとカーネルはファイルテーブルの現在オフセットを一切変更せず `off` 位置から読む（POSIX スレッドセーフ！）。
       - macOS `sendfile(in_fd, out_fd, off, &len, NULL, 0)`: 元々オフセット引数指定でありファイル位置を変更しない！
       - Windows `TransmitFile`: `OVERLAPPED` 構造体の `Offset` / `OffsetHigh` に `offset` を指定する（1 回の呼び出し上限 `2 GiB - 1` を超える場合は内部ループで分割送信し、共有ハンドル競合がないよう必要に応じて `pread` / `ReadFile` オーバーラップと整合させる）。
     - ファイル終端（EOF）に達した場合は、それまでに送信完了した合計バイト数 `sent`（`0 <= sent <= count`）を `Ok sent` として返す（途中でピアが切断した場合は `ConnectionReset` / `BrokenPipe`、`SIGPIPE` は必ず抑止する！）。
2. **透過フォールバック（`AGENTS.md` 移植性規則準拠）**:
   - 特殊なファイルシステム（`procfs` / `tmpfs` の一部や暗号化 FS）や `--wasm-feature net` 環境など、カーネル `sendfile` が `EINVAL` / `ENOSYS` / `EOPNOTSUPP` を返す入力ハンドルに対しては、ランタイム内部でスタック／小チャンクバッファを用いた位置独立読み取り（`pread` / `ReadFile`）＋ソケット送信ループへ**透過的にフォールバック**し、どのファイル種別でも同じ結果が得られることを保証する。
3. **非ブロッキング `tzroutine` ネットポーラー統合（TZ08）**:
   - ソケット送信バッファが満杯で `EAGAIN` になった場合、OS スレッド `M` をブロックせず既存の `tzr_netpoll_wait`（`write = 1`）で協調待機し、タイムアウトおよび並行 `Net.close` 契約を `Net.write` と 100% 一致させる。
4. **権限監査（`tsuzuri audit`、E15）**:
   - ネットワーク送信とファイル読み取りの双方を行うため、必要な capability に `net`（および `File.Handle` 取得側で要求される `fs`）が漏れなく記録されるようにする。

## テスト計画

- 空ファイル、0 バイト指定、中間オフセット切り出し（HTTP `Range: bytes=100-499` 相当！）、ファイルサイズを超える `count` 指定（EOF までの正確なバイト数が返ること）、16 MiB（ソケット送信バッファを超えて複数回の `EAGAIN` 再開を確実に通るサイズ）の転送で、受信側バイト列が元ファイルと SHA-256 単位で 100% 一致することを全 5 ホスト（`darwin-arm64`, `linux-x64`, `linux-arm64`, `win32-x64`, `win32-arm64`）で検証する。
- **並行共有テスト（必須）**: 1 つの `File.Handle` に対して 8 本の `tzroutine` が異なる `offset` を同時に `send_file` し、互いにシーク位置を壊さず全ストリームが正確なデータを最後まで受信できることを検証する。
- 切断済みソケットへの `send_file` で `SIGPIPE` 終了せず `Os.Error` が返ること、タイムアウトと並行 `Net.close` が機能することを検証する。

## 受け入れ条件

- [ ] `Net.send_file` が Linux / macOS / Windows の全 5 ホストでカーネルゼロコピー API（非対応 fd は透過フォールバック）を用いて正確に動作する。
- [ ] `File.Handle` のシーク位置を破壊せず複数 `tzroutine` から安全に並行送信でき、`Alloc.count` のヒープ確保が `0` 回である。
- [ ] TZ08 協調待機・`SIGPIPE` 抑止・`tsuzuri audit`・`sh scripts/check-runtime-includes.sh`・`docs/language.md`・`Tsuzuri-Reference` が通過する。

## 対象外

- カーネル TLS（`kTLS` + `sendfile`）：TLS パッケージ自体が別リポジトリ管理（M14）のため対象外。
