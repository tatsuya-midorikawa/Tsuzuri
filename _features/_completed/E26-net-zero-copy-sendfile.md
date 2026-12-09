# E26: カーネル内ゼロコピーファイル送信 `Net.send_file`（Linux/macOS `sendfile`・Windows `TransmitFile` と透過フォールバック）

| 項目 | 内容 |
| --- | --- |
| ID | E26 |
| 優先度 | P3（静的ファイル配信・メディア配信・オブジェクトストレージ転送でユーザ空間へのページコピーとコンテキストスイッチを完全に除去する） |
| 規模 | M |
| 依存 | [E08](E08-os-api.md), [E09](E09-network.md), [TZ08](TZ08-blocking-calls-netpoller.md), ([E22](E22-net-buffer-io-and-nodelay.md)) |
| 後続 | – |
| 関連 | [E23](E23-net-vectored-write-and-unix-sockets.md), [E24](E24-buffered-io-reader-and-writer.md), [PR21](../../_perfs/_completed/PR21-netpoller-windows-iocp-and-linux-io-uring.md), [PR26](../../_perfs/_completed/PR26-posix-netpoller-edge-triggered-batch-wakeup-and-local-timers.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roux-webserver` 検証を踏まえた Web サーバーさらなる高速化施策として起票） |
| 承認 | 委任で決定（2026-12-09。公開シグネチャ、`offset` 明示方式、capability の要件は「決定事項」の 1〜3） |
| 改善する劣位 | ファイルを TCP ストリームへ送るには `File` からユーザ空間バッファへ `read` してから `Net.write` で再度カーネルへコピーするしかなく、ページキャッシュから NIC へのゼロコピー DMA 転送（`sendfile` / `TransmitFile`）が使えない |
| 主な影響ファイル | `std/Net.tz`, `src/runtime/net.c`, `src/runtime/os.c`, `src/runtime/os-windows.h`, `src/check/builtins.rs`, `src/check/checker_expr.rs`, `src/llvm_io.rs`, `src/capabilities.rs`, `src/llvm_tzroutine_stack.rs`, `tests/net.mjs`, `tests/net_runtime.c`, `tests/net_api.rs`, `tests/audit.rs`, `tests/fixtures/net_portable/Main.tz`, `docs/language.md`, `docs/architecture.md`（起票時の `std/File.tz`・`src/llvm/emitter_builtins.rs`・`src/audit.rs`・`tests/windows.mjs`・`tests/std_argument_order.rs` は変更不要だった。「決定事項」の 6） |

## 目的

オープン済みの `File.Handle` の指定オフセット区間 `[offset ..< offset + count]` を、ユーザ空間バッファを一切確保・経由せずカーネル内のページキャッシュから `TcpStream`（および [E23](E23-net-vectored-write-and-unix-sockets.md) 完了時は `UnixStream`）へ直接転送する **`Net.send_file`** を全 5 ホスト共通の意味論で提供する。

## 現状

- Go の `net.TCPConn.ReadFrom(*os.File)` や Rust / Nginx / Envoy の静的アセット配信・ストレージノード間レプリケーションは、OS の `sendfile(2)` / `TransmitFile` によってカーネル空間〜ユーザ空間間のメモリコピー 2 回分とシステムコール往復を完全にバイパスしている。
- 現行の Tsuzuri では `File.read_bytes` でファイル全体をヒープ `[ubyte]` に読み込むか、チャンクごとに `read` → `Net.write` を回す必要があり、大きなファイル配信でメモリ帯域とヒープ確保が発生する。

## 仕様

実装前に、既存の `Net`・`File` の慣行に合わせて起票時の案を次のとおり最新化した（理由は「決定事項」）。D-59 の資源ハンドル規則および全 5 ホストの意味論統一に従う：

1. **公開シグネチャ**:
   - `Net.send_file :: own TcpStream -> own File.Handle -> own i64 -> own i64 -> own Maybe<i64> -> Result<i64, Os.Error>`
   - `Net.send_file_unix :: own UnixStream -> own File.Handle -> own i64 -> own i64 -> own Maybe<i64> -> Result<i64, Os.Error>`
     - 起票時の案は `ref File.Handle` と `IO<Result<i64, Os.Error>>` だった。`File.Handle` は `Copy` のハンドルで `File.read_into` も `own Handle` を取ること、ヒープ確保 0 回の受け入れ条件は `read_into`・`write_slice`・`write_vectored` と同じ「直接実行して `Result` を返す」形でしか満たせないことから改めた。
     - 引数: `stream`・`file`・`offset`（`>= 0`）・`count`（`>= 0`、最大送出バイト数）・`timeout_ms`。
     - `count == 0` のときは `offset >= 0` とハンドル有効性のみ確認して何も送らず `Ok 0` を返す。`offset < 0`・`count < 0`・範囲外の `timeout_ms` は `InvalidInput`（`code` 0）。閉じたストリーム、閉じたファイル、`File.Read` で開いていないファイルも `InvalidInput`。`offset` がファイルの長さ以上なら `Ok 0`。
     - **ファイル記述子のシーク位置の不変性（重要！）**: 複数の `tzroutine` が 1 つの読み取り専用 `File.Handle`（例: 共有アセットファイルやログセグメント）を同時に共有して別々のクライアントへ `send_file` できるよう、**`File.Handle` の現在シークオフセットを変更しない（`pread` と同じ位置独立セマンティクス）** とする！
       - Linux `sendfile(out_fd, in_fd, &off, count)`: `&off`（非 NULL ポインタ）を渡すとカーネルはファイルテーブルの現在オフセットを一切変更せず `off` 位置から読む（POSIX スレッドセーフ！）。
       - macOS `sendfile(in_fd, out_fd, off, &len, NULL, 0)`: 元々オフセット引数指定でありファイル位置を変更しない！
       - Windows `TransmitFile`: `OVERLAPPED` 構造体の `Offset` / `OffsetHigh` に `offset` を指定する（1 回の呼び出しは 1 GiB までで、超える分は内部ループで分割送信する）。同期ハンドルへの位置指定の `ReadFile` はハンドルの位置を動かし、`TransmitFile` も Windows の版によって動かすので、呼び出しごとに `ReOpenFile` で同じファイルの別のファイルオブジェクトを作り、それを送る。呼び出し元のハンドルの位置には触れない。
     - ファイル終端（EOF）に達した場合は、それまでに送信完了した合計バイト数 `sent`（`0 <= sent <= count`）を `Ok sent` として返す（途中でピアが切断した場合は `Net.error_kind` が `ConnectionReset`、`SIGPIPE` は必ず抑止する！）。`Net.write` と同じく、途中で失敗したときに送れた量は分からない。位置を指定して読めないハンドル（パイプ・端末）は `Error`。
2. **透過フォールバック（`AGENTS.md` 移植性規則準拠）**:
   - 特殊なファイルシステム（`procfs` / `tmpfs` の一部や暗号化 FS）やデバイスなど、カーネル `sendfile` が `EINVAL` / `ENOSYS` / `EOPNOTSUPP` / `ENOTSUP`（macOS）を返す入力ハンドル、および Windows で `TransmitFile` が使えないソケット（`UnixStream` は常に）に対しては、ランタイム内部でスタックの 16 KiB バッファを用いた位置独立読み取り（`pread` / 位置指定の `ReadFile`）＋ソケット送信ループへ**透過的にフォールバック**し、どのファイル種別でも同じ結果が得られることを保証する。
   - WebAssembly は対象外で、`send_file` に到達する wasm32 のビルドは `E2000`（`--wasm-feature net` と `--wasm-host wasi` は併用できず、ソケットと `File.Handle` の両方を持つビルドがないため。「決定事項」の 4）。
3. **非ブロッキング `tzroutine` ネットポーラー統合（TZ08）**:
   - POSIX では、ソケット送信バッファが満杯で `EAGAIN` になった場合、OS スレッド `M` をブロックせず既存の `tzr_netpoll_wait`（`write = 1`）で協調待機し、タイムアウトおよび並行 `Net.close` 契約を `Net.write` と一致させる（並行 `Net.close` で終わった呼び出しは `InvalidInput`／`EBADF`）。
   - Windows の `TransmitFile` は完了まで戻らない要求で、準備完了の通知がない。その待ちはファイル I/O と同じ「OS を待つ呼び出し」（`TZ_BLOCKING_ENTER`／`EXIT`。P はほかの tzroutine に渡る）とし、期限が来たら `CancelIoEx` で取り消す。並行 `Net.close` は要求を中断させ、呼び出しは `InvalidInput`／`EBADF` で終わる（「決定事項」の 5）。
4. **権限監査（`tsuzuri audit`、E15）**:
   - `send_file`・`send_file_unix` は `net`。ファイルの `fs`（標準入力は `stdio`）は、`File.Handle` を作る `File.open`（`File.stdin`）の側に付く。`File.read_into`・`write_slice` と同じ規則で、`fs` を持たないパッケージも、渡されたハンドルを送れる。

## テスト計画

- 空ファイル、0 バイト指定、中間オフセット切り出し（HTTP `Range: bytes=100-499` 相当！）、ファイルサイズを超える `count` 指定（EOF までの正確なバイト数が返ること）、16 MiB（ソケット送信バッファを超えて複数回の `EAGAIN` 再開を確実に通るサイズ）の転送で、受信側バイト列が元ファイルと SHA-256 単位で 100% 一致することを全 5 ホスト（`darwin-arm64`, `linux-x64`, `linux-arm64`, `win32-x64`, `win32-arm64`）で検証する。
- **並行共有テスト（必須）**: 1 つの `File.Handle` に対して 8 本の `tzroutine` が異なる `offset` を同時に `send_file` し、互いにシーク位置を壊さず全ストリームが正確なデータを最後まで受信できることを検証する。
- 切断済みソケットへの `send_file` で `SIGPIPE` 終了せず `Os.Error` が返ること、タイムアウトと並行 `Net.close` が機能することを検証する。

## 受け入れ条件

- [x] `Net.send_file` が Linux / macOS / Windows の全 5 ホストでカーネルゼロコピー API（非対応 fd は透過フォールバック）を用いて正確に動作する（macOS は手元で `tests/net.mjs portable`・`tests/net_runtime.c`・`tests/net_api.rs` を実行。Linux は `tests/net_runtime.c` を arm64 のコンテナで実行。Windows の `TransmitFile` の経路は MinGW のヘッダーでのコンパイルまでで、実行は CI の `vscode.yml`（`net.mjs portable`）で確かめる）。
- [x] `File.Handle` のシーク位置を破壊せず複数 `tzroutine` から安全に並行送信でき、ヒープ確保が `0` 回である（`Alloc.snapshot`／`since` で 50 回の送受信が `allocs == 0 && bytes == 0`、`@no_alloc` の関数から呼べる）。
- [x] TZ08 協調待機・`SIGPIPE` 抑止・`tsuzuri audit`・`sh scripts/check-runtime-includes.sh`・`docs/language.md`・`Tsuzuri-Reference` が通過する（`docs/language.md`・`docs/architecture.md` は分割章ファイルを更新し、合成はバッチトレインの統合時に行う。`Tsuzuri-Reference` は同じトレインで同期する）。

## 対象外

- カーネル TLS（`kTLS` + `sendfile`）：TLS パッケージ自体が別リポジトリ管理（M14）のため対象外。

## 決定事項（実装時、委任で決定。2026-12-09）

承認欄の「要確認」は、ユーザーの委任（設計判断は最善の選択肢を採る）で次のとおり決めた。

1. **公開シグネチャ**: `own File.Handle` と、`IO` に包まない `Result<i64, Os.Error>` にした（仕様の 1）。引数の順序は起票時の案のまま（`stream`・`file`・`offset`・`count`・`timeout_ms`。資源ハンドルが先頭の D-59 の例外）。`UnixStream` 用は E23 の命名に合わせた `send_file_unix` で、ランタイムの入口は同じ（`Net.__send_file` の `op` 0／1）。`_ctx` の変種は起票時の範囲にないので足していない。
2. **`offset` 明示・位置独立**: 起票時の案のとおり。`File.Handle` の現在位置は読まず、動かさない。Windows は `ReOpenFile` で別のファイルオブジェクトを作ってこれを守る（1 回の呼び出しにつきファイルを開く・閉じる 2 回のシステムコールが増える）。
3. **capability**: `send_file`・`send_file_unix` は `net` だけ。`fs` はハンドルを作る側（仕様の 4）。
4. **WebAssembly は `E2000`**: 起票時の案は `--wasm-feature net` でのフォールバックを挙げていたが、その構成では `File.open` が `E2000` で、`File.Handle` を作れない。存在しない機能（Node.js のグルーのファイル API）を新設せず、OS API の既存の検査が `E2000` にする。
5. **Windows の待ち**: `TransmitFile` には準備完了を待つ形がないので、netpoller ではなくブロッキング呼び出しとして待つ（仕様の 3）。クライアント版の Windows は同時に進める `TransmitFile` を 2 個に制限するので、並行送信は順番に処理される（結果は同じ）。`TransmitFile` は `WSAIoctl(SIO_GET_EXTENSION_FUNCTION_POINTER)` で取り、`mswsock` のリンク入力を増やさない。Windows の `UnixStream` は、プロバイダーが `TransmitFile` を受ける保証がないので常にフォールバックの経路にした。
6. **実装の置き場**: ファイルの表は `os.c`、送信は `net.c` で、`net.c` から `os.c` を参照しない（runner は部分ごとに別の翻訳単位）。組み込み `Net.__send_file` の lowering が `tsuzuri_os_file_raw` と `tsuzuri_net_send_file` の 2 つの呼び出しを出し、IR が両方の部分を名指しする。std の `Net` だけが `File.Handle` の番号を読める例外を `record_storage` に足した（`std/File.tz` に公開の取り出し関数を足さないため）。`tests/windows.mjs` には `Net` の検査がなく、Windows の `Net` は `vscode.yml` が `tests/net.mjs` の `portable` を MinGW と MSVC で実行して確かめているので、検査はそこに足した。
7. **エラーの統一**: macOS の `sendfile` は、途中で相手が切れると `ENOTCONN` を返す。ストリームのハンドルは接続済みのソケットにしか付かないので、`send` と同じ `EPIPE`（Windows は `WSAENOTCONN` を `WSAESHUTDOWN`）として報告し、`Net.error_kind` を `ConnectionReset` に揃えた。Linux の `sendfile` は `MSG_NOSIGNAL` を取れず `SIGPIPE` を起こす（コンテナで確認）ので、`os.c` の書き込みと同じ方法（そのスレッドで保留にして取り除く）で抑止する。
8. **テストの照合**: 起票時の「SHA-256 単位で一致」は、std に SHA-256 がないので、受信側が全 byte をファイルの位置から決まる式と比べる検査にした（ファイルは Node.js・Rust・C の側で同じ式から作る）。一致の判定としては同じ強さである。
9. **独立レビューの反映（2026-12-09、実装の後）**: 次の 6 点を直し、`tests/net_runtime.c` に検査を足した（修正前の失敗は、それぞれ手元で観測した）。
   - Linux の `sendfile` は、一部を送ってから相手の切断に当たると byte 数を返しつつ `SIGPIPE` を起こす（相手が全部読んで閉じた後の 1 MiB の送信で、修正前はプロセスが signal 13 で終了した）。`count` に満たない結果でも保留の `SIGPIPE` を取り除く。
   - ソケットの空きを待つ間に `File.close` と別の `File.open` が同じ記述子の番号を別のファイルに与えると、修正前は別のファイルの内容を送って成功を返した。この時点では、POSIX は最初に待つ前に `F_DUPFD_CLOEXEC` で呼び出し専用の記述子を作る形にした（10 で、ハンドルの解決と同時に取る形へ改めた）。
   - Linux は、ファイルシステムの最大長（ext4 は 16 TiB）以上の `offset` で `sendfile` が `EOVERFLOW` を返す。ファイルの終わりとして `Ok 0` にする。
   - macOS の `sendfile` は、ソケットが満杯だとファイルの終わりより先に `EAGAIN` を返し、送るものがないのに待って `TimedOut` になりえた。進まなかった `EAGAIN` では `fstat` で終わりを確かめる。
   - Windows は、`closesocket` で中断された `TransmitFile` の `WSAENOTSOCK` を「直接は送れない」に数えていて、閉じたソケットの番号へバッファの経路で送りえた。`WSAENOTSOCK` を一覧から外し（閉じたソケットにしか出ない）、どのホストでも、バッファの経路へ切り替える前にソケットが開いていることを確かめる。
   - Windows は、送信中に切り詰められたファイルで、後の `TransmitFile` の要求が終わりを越えて失敗しえた。要求ごとに `GetFileSizeEx` で収め直す（確かめた直後の切り詰めは `Error` になりうる。文書に書いた）。
   - 直さず文書に制限として書いたもの: Windows の `ReOpenFile` は、開いた後に削除・置換されたファイルと、読み取りの共有なしで開かれたファイルで失敗する（位置を動かさない別の方法がない）。
10. **ファイルの参照をハンドルの解決と同時に取る（2026-12-10、PR のレビューの指摘）**: 9 の 2 点目（最初の待機の前の複製）では、ハンドルの解決から最初の送信までと、待機を挟まない送信の合間に、ほかのスレッドの `File.close` と `File.open` が同じ記述子の番号を別のファイルに与える窓が残っていた。取得を `os.c` に移し、ファイルの表のロックの中で参照を取る形に改めた: lowering は `tsuzuri_os_file_acquire`（POSIX は `F_DUPFD_CLOEXEC`。Windows はロックの中で `DuplicateHandle`、ロックの外で `ReOpenFile`）・`tsuzuri_net_send_file`・`tsuzuri_os_file_release` の 3 つの呼び出しを出す。`net.c` の待機前の複製と `ReOpenFile` は取り除き、`net.c` は記述子を所有しない。代わりに、呼び出しごとのシステムコールが POSIX で 2 回増える（6 の `tsuzuri_os_file_raw` はこの 2 つの関数に置き換わった）。`ReOpenFile` の失敗は `os.c` の Win32 のエラー表で写るので、共有の違反は `PermissionDenied` になる。検査は、送信の最初の byte が届いた後で `File.Handle` を閉じて別のファイルを開いても元のファイルだけが届くこと（`tests/net.mjs` の `portable` と `tests/net_api.rs`。取得を借用に戻すと失敗することを確かめた）と、IR で送信が取得と解放の間にあること（`tests/net_api.rs`）。ロックの中の取得そのもの（解決と複製の間に割り込めないこと）は実行では突けないので、コードの構造で示している。
11. **バッファの経路の読み取りの後でソケットを確かめ直す（2026-12-10、PR のレビューの指摘）**: バッファの経路は、ソケットを見てから送るまでの間にファイルを読む。その間にほかの tzroutine がストリームを閉じ、別の接続が同じ記述子の番号を得ると、修正前はファイルの byte をその接続へ送って成功を返した（`tests/net_runtime.c` で、読み取りの中で閉じて開き直す差し替えにより観測した）。読み取りの直後に `tz_net_still_open` で確かめ、閉じていれば閉じたハンドルを報告する。ソケットを呼び出しの終わりまで保持する形（使用中の close を遅らせる表の再設計）と、送信の断片の合間の窓は、`Net.write`・`write_slice`・`write_vectored` も同じ形なので、この範囲に含めない（別チケット）。
12. **Windows の時間切れの後のストリーム（2026-12-10、CI の結果）**: バッチトレイン 10（PR #274）の CI で、`e26-portable` が Windows の 3 経路（MinGW x64・Arm64、MSVC x64）で失敗した。検査に段階の標識とエラー番号の出力を足して（PR #275）、時間切れになった `send_file` の後の同じストリームへの `send_file` が `WSAECONNABORTED`（10053）で終わることを観測した: Windows は、取り消した送信（期限での `CancelIoEx`）の接続を中断させる。`TransmitFile` には準備完了を待つ形がなく（5）、取り消さずに期限を守る方法がないので、動作は変えずに契約として文書に書いた: 時間切れの後のストリームは、どのホストでも閉じるものとする（POSIX は開いたままだが、送れた量が分からないのは同じ）。検査は、時間切れの後の送信が Windows で `ConnectionReset` の種類になることを確かめ、並行する `Net.close` の検査には別の接続を使う。段階 1〜7（範囲の送信、確保 0 回、位置の不変、ファイルの終わり、16 MiB の全体、8 並行、引数とハンドルの拒否、時間切れ）は、Windows の 3 経路で最初の CI から通過していた。
13. **期限の起点は `Net.write` と同じ（2026-12-10、PR #275 のレビューの指摘への判断）**: 「期限をファイルの参照の取得の前から数え、読み取りの後にも確かめる」という指摘は採らない。`net.c` の期限は PR11 の遅延の形（最初の試みで終わる呼び出しは時計を読まず、続きを送るか待つ時点で起点を取る）で、`send_file` は `Net.write` と同じ `tz_net_timer` をそのまま使う。起点を前に出すと、即時に終わる呼び出しに時計の呼び出しが 1 回増え、`write` と起点が食い違う。ファイルの操作（`File.read`・`read_into`）には時間制限がなく、期限が打ち切るのはソケットの待ちである。この点を `docs/language.md`・std のコメント・`Tsuzuri-Reference` に明記した。

## CI での確認（2026-12-10）

- Windows（MinGW の x64・Arm64、MSVC の x64）: PR #275 の `vscode.yml`（実行 48379804973）で、`tests/net.mjs` の `portable` の `e26-portable`（12 の段階）が `-O0`・`-O3`、P 1 個・4 個で通過した。`tsuzuri_os_file_acquire` の `DuplicateHandle` と `ReOpenFile`、`TransmitFile` の完了待ち、期限での `CancelIoEx`（その後の接続の中断は「決定事項」の 12）、並行 `Net.close` での中断、相手が切れたときの `ConnectionReset`、Windows の `UnixStream` のバッファの経路を含む。
- Linux（x64・arm64）の Tsuzuri のプログラムとしての実行（netpoller との組み合わせ）: 同じ実行の `portable` と、`ci.yml` の `tests/net_api.rs` の `e26_send_file_sends_ranges_without_allocating` が通過した。ランタイム単体（`tests/net_runtime.c`）は Linux arm64 のコンテナで、ファイルを overlayfs と ext4 に置いて通した。
- 実行で確かめていないもの: Windows の、送信中に切り詰められたファイル（要求ごとの `GetFileSizeEx`）と、`File.open` の後に削除・置換されたファイルの `ReOpenFile` の失敗。どちらもコードの読解と文書の記述までである。
