# E24: ストリーム共通のバッファ付き I/O 層（`BufReader`・`BufWriter`）

| 項目 | 内容 |
| --- | --- |
| ID | E24 |
| 優先度 | P2（細かい送受信のシステムコール回数を激減させ、パケット境界跨ぎの 1 バイト状態機械を手書きせずにプロトコル実装できる） |
| 規模 | M |
| 依存 | [E08](E08-os-api.md), [E09](E09-network.md), [E22](E22-net-buffer-io-and-nodelay.md), [C08](C08-mutable-slices.md), ([D25](D25-simd-byte-search-memchr-memmem.md)) |
| 後続 | – |
| 関連 | [E23](../E23-net-vectored-write-and-unix-sockets.md), [C14](C14-vec-bulk-extend-and-slice-views.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-redis` を参考にした Redis デコーダの分割チャンク処理 SLOC 分析と `redis-rs` のバッファ I/O 調査から起票） |
| 承認 | 承認済み（実装時委任で確定） |
| 改善する劣位 | `Net`・`File` に標準のバッファ付き Reader / Writer がなく、少バイト読み書きで毎回システムコールが発生し、さらにプロトコル側でチャンク境界跨ぎ専用の 1 バイト状態機械（約 250 SLOC）を自前実装する必要がある |
| 主な影響ファイル | `std/ByteStream.tt`（新規）, `std/BufIo.tz`（新規）, `crates/tsuzuri-stdlib/src/lib.rs`, `src/stdlib.rs`, `tests/buf_io.rs`（新規）, `tests/net.mjs`, `tests/os.mjs`, `tests/std_argument_order.rs`, `tests/std_examples.rs`, `docs/language/02-io-trap-debug-test.md` |

## 目的

[E22](E22-net-buffer-io-and-nodelay.md) の `Net.read_into` / `Net.write_slice`（および `File` のバイト読み書き）の上に、固定長再利用バッファを用いた **`BufReader`**（先読み・未消費スライス覗き見 `peek`・デリミタ読み取り `read_until`・定長読み取り `read_exact`）と **`BufWriter`**（小書き込みのコアレッシング＋`flush`、大チャンクのバイパス送信）を標準提供し、システムコール回数とプロトコルパーサの記述量を大幅に削減する。

## 現状

- `std/Net.tz` と `std/File.tz` はすべて生のシステムコール直結であり、Rust の `std::io::{BufReader, BufWriter}` や Go の `bufio.Reader` / `bufio.Writer` に相当するバッファ層が存在しない。
- 今回の Redis クライアント実装では、TCP の `recv` が `\r` と `\n` の間や数値ヘッダの途中で分割された場合を正しく扱うためだけに、`Decoder.tz` の中に高速パスとは別の 1 バイト状態機械（`step_byte`・`ReadingLine`・`WantBulkCarriageReturn` 等、約 250 SLOC）を実装する必要があった。
- `bufio.Reader` 相当のバッファ層が未消費データをバッファ先頭へ `copy_within`（[C13](C13-array-bulk-memcpy-and-copy-within.md)）して次チャンクを `read_into` してくれれば、大半のテキスト／バイナリプロトコルはバッファ上の連続スライス `peek` + `consume` だけで完結し、SLOC が 30〜45% 減る。
- またパイプライン送信側でも、`BufWriter` があれば多数の小さなコマンドを 1 本の送信バッファへ直接書き込んで 1 回の `write_slice` でフラッシュでき、コマンドごとの中間 `[ubyte]` 配列確保が不要になる。

## 仕様（案）

1. **対象の抽象化方針（着手前に確定）**:
   - **案 A（具象ストリーム対応または軽量クラス `ByteRead` / `ByteWrite`）**: `Net.TcpStream`（および [E23](../E23-net-vectored-write-and-unix-sockets.md) の `UnixStream`）・`File.Handle`・インメモリ `[ubyte]`（単体テスト用！）のいずれに対しても同じ `BufReader` / `BufWriter` でプロトコルコードを書けると、ソケットなしでプロトコル単体テストが書ける大きな利点がある。単相化で仮想呼び出しコストはゼロになる。
2. **`BufReader` の主な操作**:
   - `with_capacity :: own i64 -> own 'r -> BufReader<'r>`（既定 `new` は 8 KiB または 16 KiB）
   - `buffered :: ref BufReader<'r> -> ref [ubyte]`（現在バッファ内にある未消費スライス `[pos ..< filled]` をヒープ確保ゼロで覗き見る）
   - `consume :: own i64 -> ref mut BufReader<'r> -> unit`（`pos` を進める）
   - `fill_buf`（空なら 1 回読み込み、既に未消費データがあるとき／さらに継ぎ足したい `fill_more` を区別して提供）
   - `read_exact :: ref mut [ubyte..] -> ref mut BufReader<'r> -> ...`（指定バイト数が揃うまで読み込むか `UnexpectedEof`）
   - `read_until :: own ubyte -> own i64 -> ref mut Vec<ubyte> -> ref mut BufReader<'r> -> ...`（**セキュリティ上重要**: 悪意あるピアが区切り文字を送らずメモリ枯渇させるのを防ぐため、`max_bytes` 上限引数を必須または設定可能にし、[D25](D25-simd-byte-search-memchr-memmem.md) の `Bytes.find_byte` で高速スキャンする！）
3. **`BufWriter` の主な操作**:
   - `with_capacity :: own i64 -> own 'w -> BufWriter<'w>`
   - `write_bytes :: ref [ubyte] -> ref mut BufWriter<'w> -> ...`（バッファ空きに収まれば `memcpy` のみでシステムコール **0 回**。バッファ容量を超える大きな `data` が来た場合は、[E23](../E23-net-vectored-write-and-unix-sockets.md) の `write_vectored` または flush＋直接送信でバッファコピーをバイパスする）
   - `write_byte :: own ubyte -> ref mut BufWriter<'w> -> ...`
   - `flush :: ref mut BufWriter<'w> -> ...`
   - **注意（エラー安全性）**: `Drop` での暗黙 `flush` は書き込み失敗やタイムアウトを握り潰す原因になるため、明示的な `flush` / `into_inner` 契約を明確に文書化する。

## 設計

1. [C13](C13-array-bulk-memcpy-and-copy-within.md)（`Array.copy_within` / `blit`）・[E22](E22-net-buffer-io-and-nodelay.md)（`Net.read_into` / `write_slice`）・[D25](D25-simd-byte-search-memchr-memmem.md)（`Bytes.find_byte`）を組み合わせて純粋な Tsuzuri 標準モジュールとして実装する（ランタイム C コードを増やさずに構築可能）。
2. D-59（ハンドル先頭免除か対象末尾かを `MODULES` 表で明確化）および G34 の実行可能ドキュメント例を整備する。
3. `docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- 1 バイトずつ細切れに返すモック／ループバックソケットに対し、`read_exact`・`read_until`（上限超過エラー・EOF・空行・バッファ容量跨ぎを含む）が正確に動作し、定常状態で追加バッファ確保が起きないことを検証する。
- 100 回の小書き込みを `BufWriter` に行い `flush` した際、下位ストリームへの実際の `write` 呼び出しが 1 回（容量超過時は最小回数）に集約されることを検証する。

## 受け入れ条件

- [x] `BufReader` と `BufWriter` により、再利用バッファ上での先読み・`read_exact`・上限付き `read_until`・書き込みコアレッシングが動作する。
- [x] 任意のチャンク分割境界でデータの欠落・重複・上限突破が起きないことがテストされている。
- [x] `tests/std_argument_order.rs`・`docs/language/02-io-trap-debug-test.md` が更新・通過している（`docs/language.md` の統合生成および `Tsuzuri-Reference` 同期はバッチ統合フェーズで一括反映）。

## 決定事項（実装時、委任で決定）

1. **モジュール構成・単相化ストリーム抽象（`ByteStream`＋`BufIo`）**:
   - 型クラス宣言モジュール `std/ByteStream.tt` に `ByteRead<'r>`（`read_into :: ref mut [ubyte..] -> ref mut 'r -> Result<i64, Os.Error>`）および `ByteWrite<'w>`（`write_some :: ref [ubyte] -> ref mut 'w -> Result<i64, Os.Error>`・`flush_stream :: ref mut 'w -> Result<unit, Os.Error>`）を定義し、オプトイン標準モジュール `std/BufIo.tz` に `BufReader<'r>`・`BufWriter<'w>`・`Cursor`・`TcpTimeout`・`Error` および標準インスタンス（`File.Handle`・`Net.TcpStream`・`TcpTimeout`・`Cursor`・`Vec<ubyte>`）を実装した。
   - すべての公開関数は D-59 の対象末尾規約（`BufReader`・`BufWriter`・`Cursor`・`TcpTimeout`・`Error` を末尾引数に配置）に完全準拠し、G34 の実行可能ドキュメントテスト（`BufIo` 35 件、`ByteStream` 2 件）を備えた。
2. **エラー型とバッファ状態整合性**:
   - `BufIo.Error` は `IoError of Os.Error | UnexpectedEof | LimitExceeded | WriteZero` の 4 バリアントとし、`Display` と `Err` を実装した。
   - `fill_more` は未消費スライスを `Array.copy_within` で先頭へ圧縮してから空き領域へ追記読み込みを行い、下位の `IoError`（タイムアウト等）やバッファ満杯時の `LimitExceeded` でも既存の未消費バイト列を先頭に完全保持する。
   - `read_until` は D25 の SIMD `Bytes.find_byte` を用いて最大 `max_bytes` バイトまで走査し、上限超過時は `max_bytes` バイトのみを消費・追記して `LimitExceeded` を返却し、後続バイトを欠落・重複なくバッファ内に残す。`read_line` はチャンク境界跨ぎの `\r\n` および `\n` を末尾から除去する。
   - `BufWriter` は `Drop` を実装せず（`IO` の `let!` 継続跨ぎを阻害せず暗黙フラッシュの失敗握り潰しも防止）、`flush` 中に下位 `write_some` が部分書き込み後にエラーまたは `Ok 0`（`WriteZero`）を返した場合は未送信の末尾バイト列を先頭へ圧縮保持し、`writer_into_inner` は失敗時に `Error (err, writer)` で未送信データ付き `BufWriter` を返却する。

## 検証・計測結果

- `cargo fmt --all -- --check`: 通過。
- `cargo clippy --locked --workspace --lib --bins -- -D warnings`: 通過。
- `cargo nextest run --locked --test suite_stdlib`: 315/315 通過（`buf_io` での Native / `wasm32` `-O0`・`-O3` チャンク境界網羅・CRLF/LF・10,000 バイト大行・`LimitExceeded`・部分書き込み後エラー復帰・`WriteZero`・`@no_alloc` 検査・定常状態 `Alloc.since == 0`、`std_argument_order`、`std_examples`、`std_tags` を含む）。
- `tsuzuri test --doc std --filter BufIo.` / `--filter ByteStream.`: 35/35 および 2/2 通過。
- `node tests/os.mjs target/debug/tsuzuri`: Native および WASI（`-O0`・`-O3`、`Alloc.since == 0` 検証含む）通過。
- `node tests/net.mjs target/debug/tsuzuri portable` / `alloc`: ループバック TCP での細切れ `\r\n` 受信・大行・100 コマンド集約送信（`Alloc.since == 0`）・`TcpTimeout` タイムアウト後の未消費バッファ保持と再開を含め `-O0`・`-O3` 通過。

## 対象外

- 暗黙のバックグラウンドフラッシュスレッド。
