# E22: `Net` のバッファ再利用送受信（`Net.read_into`・`Net.write_slice`）と `TCP_NODELAY` 設定

| 項目 | 内容 |
| --- | --- |
| ID | E22 |
| 優先度 | P1（ソケット通信ごとの受信ヒープ確保と送信バッファ消費をなくし、小パケット低遅延通信の Nagle 遅延を解消する） |
| 規模 | M |
| 依存 | [E09](E09-network.md), [C08](C08-mutable-slices.md) |
| 後続 | ([E23](../E23-net-vectored-write-and-unix-sockets.md)) |
| 関連 | [C14](C14-vec-bulk-extend-and-slice-views.md), [D19](D19-utf8string-zero-copy-bytes-and-validation.md), [PR11](../../_perfs/_completed/PR11-net-sync-io-fast-path.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-redis` を参考にした Redis 実装と `std/Net.tz`・`src/runtime/net.c` の検証から起票） |
| 承認 | 承認済み（実装時委任で確定） |
| 改善する劣位 | `Net.read` が毎回新規 `[ubyte]` をヒープ確保＋`memcpy` し、`Net.write` が `own [ubyte]` を消費するため送受信バッファを再利用できない。また `TCP_NODELAY` を設定する手段がない |
| 主な影響ファイル | `std/Net.tz`, `src/runtime/net.c`, `src/runtime/os-wasi.c`（`--wasm-feature net` 対応時）, `src/check/builtins.rs`, `src/llvm/emitter_builtins.rs`, `src/ownership/call_facts.rs`, `tests/net_api.rs`, `tests/net.mjs`, `tests/net_wasm.mjs`, `tests/std_argument_order.rs`, `docs/language.md`, `docs/architecture.md` |

## 目的

`std/Net.tz` に以下 3 つの基本機能を追加し、高スループット・低遅延なクライアント／サーバー実装をヒープ確保ゼロで書けるようにする。

1. 呼び出し元が用意した排他スライス `ref mut [ubyte..]` へ直接 `recv` する **`Net.read_into`**。
2. 共有スライス `ref [ubyte]` を消費・コピーせずに送信する **`Net.write_slice`**。
3. TCP ストリームの Nagle アルゴリズムを切り替え・取得する **`Net.set_nodelay`**（および **`Net.nodelay`**）。

## 現状

- `std/Net.tz`（498 行）の `Net.read` は `src/runtime/net.c`（838 行 `tz_net_receive_stream`）を呼び、64 KiB 以下の読み込みでも毎回スタックバッファへ `recv` した直後に `tsuzuri_alloc(count)` + `memcpy` で新規配列を作って返している。
- `std/Net.tz`（511 行）の `Net.write` は内部の `write_with` が `ref [ubyte]` を取っているにもかかわらず公開シグネチャが `own [ubyte]` になっており、再利用バッファの一部スライスや静的バイト列（`"PING\r\n"B`、`Utf8String.as_bytes`）をそのまま渡すと暗黙コピーまたは消費が起きる。
- [E09](E09-network.md) でソケットオプションが対象外だったため `TCP_NODELAY` を有効化できず、実ネットワーク越しに小さなコマンドを分割送信するプロトコルで Nagle + Delayed ACK（最大 40〜200 ms 遅延）を回避できない。

## 仕様（案）

`Net` モジュールは D-59 の資源ハンドル免除（`TcpStream` ハンドルが第 1 引数）に従っているため、既存 `Net.read`・`Net.write` と完全に揃えた引数順とする：

1. **`Net.read_into :: own TcpStream -> ref mut [ubyte..] -> own Maybe<i64> -> IO<Result<i64, Os.Error>>`**
   - `buffer.length == 0` のときはソケットを読まず `InvalidInput`（既存 `Net.read` の `count < 1` と同じ。あるいは `Ok 0` にするかは EOF `Ok 0` との混同を避けるため `Net.read` 同様 `1 <= buffer.length <= 16777216` を要求し範囲外は `InvalidInput` とするのが安全で一貫する）。
   - 到着した最大 `buffer.length` バイトを `buffer` の先頭から直接 `recv` で書き込み、読み取ったバイト数 `n`（`0` はストリーム終端 EOF）を `Ok n` で返す。ヒープ確保・中間 `memcpy` は **0 回**。
   - タイムアウト・中断・並行クローズ（TZ08）の振る舞いは `Net.read` と完全同一。
   - **重要（借用寿命と `IO` 遅延実行の健全性）**: `Net.read_into` は `IO<...>` 値を返す関数だが、`ref mut [ubyte..]` をサンク内に保持して関数の外へ `IO` 値を持ち出すとダングリングになり得る。Tsuzuri の既存の借用・キャプチャ規則（参照を引数に取る関数や `Capture` 境界）と照合し、もし `IO` ラッパー越しに `ref mut` を保持できない場合は、(a) `IO` アクションではなく直接の `Net.read_into` にするか、(b) `IO` の region / 借用規則と整合する形（例: `do!` / `let!` 即時実行または `Vec` 所有渡し `(Vec<ubyte> * Result<i64, Os.Error>)` との比較）を着手時に確認して最も安全で使いやすい形を採る。
2. **`Net.write_slice :: own TcpStream -> ref [ubyte] -> own Maybe<i64> -> IO<Result<unit, Os.Error>>`**
   - 同様に `ref [ubyte]` の借用寿命と `IO` 返却の整合を確認する（`let! sent = Net.write_slice stream slice timeout` で一時コピーなしに送信できる形にする）。
3. **`Net.set_nodelay :: own TcpStream -> own bool -> IO<Result<unit, Os.Error>>`**（および **`Net.nodelay :: own TcpStream -> IO<Result<bool, Os.Error>>`**）
   - macOS / Linux / Windows の全 5 ホストで `setsockopt(fd, IPPROTO_TCP, TCP_NODELAY, ...)` / `getsockopt` を呼ぶ。クローズ済みハンドルは `InvalidInput`。
   - `--wasm-feature net`（WASI / Node ホスト）での対応可否を確認し、ホスト側で設定可能な場合は接続し、非対応環境は `E09` / `Os` の規約に沿った明確なエラーまたは仕様を文書化する。

## 設計

1. `ref [ubyte]` / `ref mut [ubyte..]` を取る `IO` 関数の所有権・キャプチャ規則を `src/check/`・`src/ownership/` で確認し、ダングリング参照が絶対に起きない API 形式を確定する。
2. `src/runtime/net.c` に直接バッファへ `tz_net_receive` する `tsuzuri_net_read_into` と `tsuzuri_net_setopt` / `getopt`（`TCP_NODELAY`）を追加する（`sh scripts/check-runtime-includes.sh` で確認）。
3. `src/check/builtins.rs`・`src/llvm/emitter_builtins.rs`・`std/Net.tz` を更新し、`tests/std_argument_order.rs`・`docs/language.md`・`Tsuzuri-Reference` を揃える。

## テスト計画

- ループバック TCP で 1 本の固定バッファを使い回して `read_into` / `write_slice` を 1,000 回繰り返した際、ループ内のヒープ確保増加が最小（バッファ確保 0 回）であり、分割チャンク・EOF（`0`）・タイムアウト・`buffer.length == 0`（`InvalidInput`）・クローズ済みストリームが正しく動くことを検証する。
- `set_nodelay true` → `nodelay` が `Ok true`、`set_nodelay false` → `nodelay` が `Ok false` を返すことを macOS・Linux・Windows で確認する。
- **安全性テスト（必須）**: 局所配列の排他スライスを渡した未実行の `IO` 値をスコープ外へ返して解放後メモリへ書き込もうとするコードが `E1013` 等で確実にコンパイル拒否されることを検証する。

## 受け入れ条件

- [x] 再利用バッファへのゼロ確保読み込み、`ref [ubyte]` からの非消費送信、`TCP_NODELAY` の設定・取得が全 5 ホストで動作する。
- [x] 借用安全性（未実行アクションの寿命脱出防止・並行クローズ TZ08）が完全に保たれている。
- [x] `sh scripts/check-runtime-includes.sh`・`tests/std_argument_order.rs`・`docs/language.md`（分割章 `docs/language/02-io-trap-debug-test.md`）・`docs/architecture/02-build-cache-and-platform.md` が更新・通過している（`docs/language.md`・`docs/architecture.md` の統合生成および `Tsuzuri-Reference` 同期はバッチ統合フェーズで一括反映）。

## 決定事項（実装時、委任で決定）

1. **公開 API シグネチャと借用・ゼロ確保設計**:
   - `Net` は D-59 の資源ハンドル免除に従い、`TcpStream` を第 1 引数とする。
   - `Net.read_into :: own TcpStream -> ref mut [ubyte..] -> own Maybe<i64> -> Result<i64, Os.Error>`
   - `Net.write_slice :: own TcpStream -> ref [ubyte] -> own Maybe<i64> -> Result<unit, Os.Error>`
   - `Net.set_nodelay :: own TcpStream -> own bool -> IO<Result<unit, Os.Error>>`
   - `Net.nodelay :: own TcpStream -> IO<Result<bool, Os.Error>>`
   - `IO<'a>`（`record IO<'a> { work: unit -> 'a }`）の再利用可能クロージャは `Capture` 制約により `ref mut [ubyte..]` を捕捉できず（`E1005`）、かつ複数キャプチャの `IO` サンク構築はヒープ確保を伴う。そのため `Net.read_into`・`Net.write_slice` は直接 `Result<..., Os.Error>` を返却する設計とし、排他借用の静的安全性と `Alloc.since == 0` を同時に達成した。
2. **空スライスおよび `INT_MAX` 超スライスの境界仕様**:
   - `Net.read_into` は最初にタイムアウト範囲（`1..=2147483647` または `None`）およびハンドル有効性を検証する。クローズ済みハンドルは空スライスであっても `InvalidInput`（`EBADF`）、範囲外タイムアウトは `InvalidInput`（code 0）を返却する。
   - オープン状態のストリームに長さ 0 のスライスを渡した場合は `recv` を実行せず即座に `Result.Ok 0` を返却する（`Net.write` の空スライス仕様と整合し、`NULL` ポインタ参照も回避）。
   - `Net.read` と異なり内部バッファを確保しないため 16 MiB 上限は設けず、1 回の `recv` 長さを `TZ_NET_MAX_RECV = 1 << 30`（1 GiB、Windows `INT_MAX`・macOS `uio_resid`・Linux `MAX_RW_COUNT` の全上限未満）へクランプすることで `INT_MAX` 超スライスを安全に処理する。
3. **コンパイラ組み込みプリミティブおよび WASM 対応**:
   - `Net.__read_into`（`@tsuzuri_net_read_into(i64, ptr, i64, i64)`、`alloc: false`, `diverge: true`, `Capability::Net`）と `Net.__option`（`@tsuzuri_net_option(i32, i64, i64)`、`alloc: false`, `diverge: false`, `Capability::Net`）を追加した。返却値は成功時非負（`read_into` は `0..=buffer.length`、`option` は `0`/`1`）、失敗時負の状態 `-((kind << 32) | code)` とし、LLVM 境界で `BoundsCheck` ガードを行う。
   - `--wasm-feature net`（`src/runtime/bindings-net.mjs`）では `read_into`（`WebAssembly.Suspending`、中断後に `memoryOf(owner)` を再取得して直接書き込み）および `option`（`socket.setNoDelay` の同期呼び出しと状態保持）を実装した。

## 検証・計測結果

- **ヒープ確保数計測（`tests/net_api.rs::e22_zero_alloc_read_into_write_slice_and_nodelay`、`--allocator counting`、`-O0`・`-O3`）**:
  - 固定 64 バイト送受信バッファを再利用し、ループバック TCP で `Net.write_slice` + `Net.read_into` を 1,000 往復実行した結果、`Alloc.since` は **`allocs = 0`、`bytes = 0`** を確認（`-O0`・`-O3` 双方）。
  - 併せて `set_nodelay`/`nodelay` 往復、空スライス（`Ok 0` / `Ok ()`）、37 バイト分割受信、タイムアウト後の継続通信、範囲外タイムアウト（`InvalidInput`）、EOF（`Ok 0`）、クローズ済みハンドル（`EBADF`）、および tzroutine 上の並行クローズ起床（TZ08）を通過。
- **借用安全性および `@no_alloc` 検証（`tests/net_api.rs::e22_buffer_io_and_nodelay_ir_and_borrow_safety`）**:
  - `Net.read_into` + `Net.write_slice` を呼ぶ `@no_alloc` 関数がコンパイル通過。
  - 局所配列スライスを未実行 `IO` サンクや部分適用へ脱出させる 5 パターンが `E1005` / `E1014` / `E1013` で静的に拒否されることを確認。
- **テストスイート・静的検証**:
  - `cargo clippy --workspace --lib --bins -- -D warnings`: 通過。
  - `cargo nextest run --locked --test suite_stdlib -E 'test(net_api) | test(std_argument_order) | test(std_examples) | test(std_tags)'`: 48/48 通過。
  - `cargo nextest run --locked --test suite_types -E 'test(effects_alloc::) | test(capabilities::)'`: 35/35 通過。
  - `tsuzuri test --doc std --filter Net.`: 32/32 通過。
  - `node tests/net.mjs target/debug/tsuzuri.exe`: 全ブロック（address 3,200 入力、resolve 894 入力、tzroutine、portable、runtime）通過。
  - `node tests/net_wasm.mjs target/debug/tsuzuri.exe`: Node.js 26 JSPI `-O0`・`-O3` 全ケース（`buffer_io_nodelay` 含む）通過。
  - `sh scripts/check-runtime-includes.sh`: 69 ファイル通過。
  - クロスコンパイル検証: `cargo check --all-targets --target x86_64-unknown-linux-gnu`・`aarch64-apple-darwin` 通過。C ランタイム `src/runtime/net.c` を `clang`（MSVC）および `zig cc -std=c11 -Wall -Wextra -Werror` で全 5 ホスト（`x86_64-linux-gnu`・`aarch64-linux-gnu`・`aarch64-macos`・`x86_64-windows-gnu`・`aarch64-windows-gnu`）で警告ゼロコンパイル確認、`tests/net_runtime.c` も POSIX 3 ターゲットで警告ゼロ確認。

## 対象外

- スキャッタ・ギャザー送信 `write_vectored` と Unix ドメインソケット（[E23](../E23-net-vectored-write-and-unix-sockets.md) で扱う）。
