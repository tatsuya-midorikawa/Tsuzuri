# E24: ストリーム共通のバッファ付き I/O 層（`BufReader`・`BufWriter`）

| 項目 | 内容 |
| --- | --- |
| ID | E24 |
| 優先度 | P2（細かい送受信のシステムコール回数を激減させ、パケット境界跨ぎの 1 バイト状態機械を手書きせずにプロトコル実装できる） |
| 規模 | M |
| 依存 | [E08](_completed/E08-os-api.md), [E09](_completed/E09-network.md), [E22](_completed/E22-net-buffer-io-and-nodelay.md), [C08](_completed/C08-mutable-slices.md), ([D25](_completed/D25-simd-byte-search-memchr-memmem.md)) |
| 後続 | – |
| 関連 | [E23](_completed/E23-net-vectored-write-and-unix-sockets.md), [C14](_completed/C14-vec-bulk-extend-and-slice-views.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roc-redis` を参考にした Redis デコーダの分割チャンク処理 SLOC 分析と `redis-rs` のバッファ I/O 調査から起票） |
| 承認 | 要確認（モジュール名 `BufIo` または `Net`/`File` 別・型クラス抽象の有無、および上限サイズ超過時のエラー型の確定） |
| 改善する劣位 | `Net`・`File` に標準のバッファ付き Reader / Writer がなく、少バイト読み書きで毎回システムコールが発生し、さらにプロトコル側でチャンク境界跨ぎ専用の 1 バイト状態機械（約 250 SLOC）を自前実装する必要がある |
| 主な影響ファイル | `std/BufIo.tz`（新規、または `std/Net.tz` / `std/File.tz`）, `src/stdlib.rs`, `tests/net.mjs`, `tests/os.mjs`, `tests/std_argument_order.rs`, `tests/std_examples.rs`, `docs/language.md`, `docs/architecture.md` |

## 目的

[E22](_completed/E22-net-buffer-io-and-nodelay.md) の `Net.read_into` / `Net.write_slice`（および `File` のバイト読み書き）の上に、固定長再利用バッファを用いた **`BufReader`**（先読み・未消費スライス覗き見 `peek`・デリミタ読み取り `read_until`・定長読み取り `read_exact`）と **`BufWriter`**（小書き込みのコアレッシング＋`flush`、大チャンクのバイパス送信）を標準提供し、システムコール回数とプロトコルパーサの記述量を大幅に削減する。

## 現状

- `std/Net.tz` と `std/File.tz` はすべて生のシステムコール直結であり、Rust の `std::io::{BufReader, BufWriter}` や Go の `bufio.Reader` / `bufio.Writer` に相当するバッファ層が存在しない。
- 今回の Redis クライアント実装では、TCP の `recv` が `\r` と `\n` の間や数値ヘッダの途中で分割された場合を正しく扱うためだけに、`Decoder.tz` の中に高速パスとは別の 1 バイト状態機械（`step_byte`・`ReadingLine`・`WantBulkCarriageReturn` 等、約 250 SLOC）を実装する必要があった。
- `bufio.Reader` 相当のバッファ層が未消費データをバッファ先頭へ `copy_within`（[C13](_completed/C13-array-bulk-memcpy-and-copy-within.md)）して次チャンクを `read_into` してくれれば、大半のテキスト／バイナリプロトコルはバッファ上の連続スライス `peek` + `consume` だけで完結し、SLOC が 30〜45% 減る。
- またパイプライン送信側でも、`BufWriter` があれば多数の小さなコマンドを 1 本の送信バッファへ直接書き込んで 1 回の `write_slice` でフラッシュでき、コマンドごとの中間 `[ubyte]` 配列確保が不要になる。

## 仕様（案）

1. **対象の抽象化方針（着手前に確定）**:
   - **案 A（具象ストリーム対応または軽量クラス `ByteRead` / `ByteWrite`）**: `Net.TcpStream`（および [E23](_completed/E23-net-vectored-write-and-unix-sockets.md) の `UnixStream`）・`File.Handle`・インメモリ `[ubyte]`（単体テスト用！）のいずれに対しても同じ `BufReader` / `BufWriter` でプロトコルコードを書けると、ソケットなしでプロトコル単体テストが書ける大きな利点がある。単相化で仮想呼び出しコストはゼロになる。
2. **`BufReader` の主な操作**:
   - `with_capacity :: own i64 -> own 'r -> BufReader<'r>`（既定 `new` は 8 KiB または 16 KiB）
   - `buffered :: ref BufReader<'r> -> ref [ubyte]`（現在バッファ内にある未消費スライス `[pos ..< filled]` をヒープ確保ゼロで覗き見る）
   - `consume :: own i64 -> ref mut BufReader<'r> -> unit`（`pos` を進める）
   - `fill_buf`（空なら 1 回読み込み、既に未消費データがあるとき／さらに継ぎ足したい `fill_more` を区別して提供）
   - `read_exact :: ref mut [ubyte..] -> ref mut BufReader<'r> -> ...`（指定バイト数が揃うまで読み込むか `UnexpectedEof`）
   - `read_until :: own ubyte -> own i64 -> ref mut Vec<ubyte> -> ref mut BufReader<'r> -> ...`（**セキュリティ上重要**: 悪意あるピアが区切り文字を送らずメモリ枯渇させるのを防ぐため、`max_bytes` 上限引数を必須または設定可能にし、[D25](_completed/D25-simd-byte-search-memchr-memmem.md) の `Bytes.find_byte` で高速スキャンする！）
3. **`BufWriter` の主な操作**:
   - `with_capacity :: own i64 -> own 'w -> BufWriter<'w>`
   - `write_bytes :: ref [ubyte] -> ref mut BufWriter<'w> -> ...`（バッファ空きに収まれば `memcpy` のみでシステムコール **0 回**。バッファ容量を超える大きな `data` が来た場合は、[E23](_completed/E23-net-vectored-write-and-unix-sockets.md) の `write_vectored` または flush＋直接送信でバッファコピーをバイパスする）
   - `write_byte :: own ubyte -> ref mut BufWriter<'w> -> ...`
   - `flush :: ref mut BufWriter<'w> -> ...`
   - **注意（エラー安全性）**: `Drop` での暗黙 `flush` は書き込み失敗やタイムアウトを握り潰す原因になるため、明示的な `flush` / `into_inner` 契約を明確に文書化する。

## 設計

1. [C13](_completed/C13-array-bulk-memcpy-and-copy-within.md)（`Array.copy_within` / `blit`）・[E22](_completed/E22-net-buffer-io-and-nodelay.md)（`Net.read_into` / `write_slice`）・[D25](_completed/D25-simd-byte-search-memchr-memmem.md)（`Bytes.find_byte`）を組み合わせて純粋な Tsuzuri 標準モジュールとして実装する（ランタイム C コードを増やさずに構築可能）。
2. D-59（ハンドル先頭免除か対象末尾かを `MODULES` 表で明確化）および G34 の実行可能ドキュメント例を整備する。
3. `docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- 1 バイトずつ細切れに返すモック／ループバックソケットに対し、`read_exact`・`read_until`（上限超過エラー・EOF・空行・バッファ容量跨ぎを含む）が正確に動作し、定常状態で追加バッファ確保が起きないことを検証する。
- 100 回の小書き込みを `BufWriter` に行い `flush` した際、下位ストリームへの実際の `write` 呼び出しが 1 回（容量超過時は最小回数）に集約されることを検証する。

## 受け入れ条件

- [ ] `BufReader` と `BufWriter` により、再利用バッファ上での先読み・`read_exact`・上限付き `read_until`・書き込みコアレッシングが動作する。
- [ ] 任意のチャンク分割境界でデータの欠落・重複・上限突破が起きないことがテストされている。
- [ ] `tests/std_argument_order.rs`・`docs/language.md`・`Tsuzuri-Reference` が更新・通過している。

## 対象外

- 暗黙のバックグラウンドフラッシュスレッド。
