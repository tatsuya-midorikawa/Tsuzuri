# PR12: 平たい `Copy` 配列の複製・スライス実体化の `@llvm.memcpy` 下降と構造的 `Eq`/`Ord` の `memcmp` 化

| 項目 | 内容 |
| --- | --- |
| ID | PR12 |
| 分類 | 実行速度（配列・スライス複製およびバイト列比較のコード生成） |
| 優先度 | P1（プロトコルパーサのペイロード切り出し・検証・文字列／バイト列処理全般に直結） |
| 規模 | M |
| 依存 | [C03](../_features/_completed/C03-slices.md), [A11](../_features/_completed/A11-borrowed-comparisons.md), ([C13](../_features/C13-array-bulk-memcpy-and-copy-within.md)) |
| 後続 | – |
| 関連 | [PM07](_completed/PM07-copy-elision.md), [PR05](_completed/PR05-utf-simd.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roc-redis` を参考にした Redis 実装と `redis-rs` 1.6.0 の比較・LLVM IR 検査から起票） |
| 承認 | 不要（値・NaN／`-0.0`・トラップ・評価順序を一切変えない内部コード生成の最適化） |
| 改善する劣位 | `deref slice`（`Array.sub`／`Array.copy` の本体）や `Array.append`／`Array.concat` が 1 要素ずつのスカラー `phi` ループを生成し、`[ubyte] == [ubyte]` 等の配列等値比較も `@memcmp` を使わず要素ループになる |
| 主な影響ファイル | `src/llvm.rs`, `src/llvm_bulk.rs`, `src/llvm/emitter_expr.rs`, `tests/arrays.rs`, `tests/array_bulk.rs`, `tests/slices.rs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | バイト・整数スライスの切り出し（`Array.sub`）・連結（`Array.append`/`concat`）・等値比較（`==`）の `-O0`・`-O3`・`--backend fast`・WASM ベンチマーク |

## 目的

[C13](../_features/C13-array-bulk-memcpy-and-copy-within.md)（`Array.blit`・`Array.fill`・`Array.copy_within`）と補完関係にあるコンパイラ内部の配列生成・比較経路を最適化し、以下を実現する。

1. 平たい `Copy` 要素型の配列複製・共有スライスからの `deref`（`Array.copy`・`Array.sub`・`Array.take`・`Array.skip` の実体）・`Array.append`・`Array.concat` を、要素ループではなく `@llvm.memcpy` へ直接下降する。
2. ビット表現と値等価が 1 対 1 に対応する要素型の配列 `Eq`（および `ubyte` 配列の辞書順 `Ord`）を、長さ比較＋`@memcmp` へ直接下降する。

## 現状

- Redis デコーダ実装の LLVM IR（`tz-redis.ll` の `@tz.fn.Decoder.slice_copy`）を確認したところ、`deref (ref chunk[start ..< start + len])` が確保後に 4 基本ブロックの 1 バイトずつの `load i8` / `store i8` ループを生成していた。
- 単純な関数単体かつ `-O3` では LLVM の LoopIdiomRecognize が `_memcpy` に置換できる場合があるが、`-O0`・`--backend fast`・WASM・複雑な周囲制御や複合要素型ではスカラーコピーのまま残る。一方、`src/llvm_bulk.rs` には既に `vector_copy_slots` による安全な `@llvm.memcpy` 発行ヘルパーが存在する。
- また `[i8u] == [i8u]`（`BulkString` ペイロード検証や共用体の `deriving (Eq)` 内部）も 1 要素ずつのループで出力されており、SIMD 最適化された libc / ランタイムの `memcmp` が使われていない。

## 仕様（案）

- **`@llvm.memcpy` 下降の対象条件**:
  - 要素型 `T` が `Copy` であり、内部に所有ヒープポインタやクローン処理を要するフィールドを持たない（`clone_value` が恒等コピーである平たい型: 整数・浮動小数点・`bool`・`char`・`utf8char`・それらのタプル／平たいレコード／固定長配列）。
  - 長さ `0` のときはヌル／ダミーポインタを `@llvm.memcpy` に渡さないよう `vector_copy_slots` と同じ `bytes != 0` 分岐（または非 null 保証）を守る。
- **`@memcmp` 下降の対象条件（意味論の厳守）**:
  - **等値比較 `Eq`（`==` / `!=`）**: パディングバイトを持たず、かつ全ビット表現が正規化されておりビット一致 ⇔ `Eq` 一致が成り立つ型に**厳密に限定**する。
    - 対象: `i8`/`i16`/`i32`/`i64`/`i128` および符号なし版、`char`、`utf8char`、および `i8`/`i8u` の固定長配列（`bool` は `0`/`1` 表現が保証されるが念のため確認）。
    - **除外（絶対に `memcmp` にしない型）**: 浮動小数点（`NaN != NaN` かつ `+0.0 == -0.0`）・10 進浮動小数点（コホート差）・有理数・ユーザー定義 `Eq` を持つ型・パディングを含むタプル／レコード／共用体。
  - **順序比較 `Ord`（`<` / `<=` / `>` / `>=`）**: エンディアンと符号に依存しない **`i8u`（`ubyte`）配列のみ**（共通長 `min(len_a, len_b)` の `@memcmp` → 0 なら長さ比較）を対象とし、マルチバイト整数や符号付き `i8` は従来ループを維持する。
  - WebAssembly ターゲットでも既存のランタイム `@memcmp` 宣言（`llvm_preempt.rs` 等と整合）がリンクされることを確認する。

## 設計

1. `Type` に「恒等バイトコピー可能（trivially copyable）」判定と「バイト列 `memcmp` 等価可能（unique-representation byte-comparable）」判定を明示的な網羅 `match` で定義する。
2. `src/llvm/` の配列クローン・スライス `deref`・`ArrayConcat`（および `std/Array.tz` の `append` 経路）を `vector_copy_slots` 経由の `@llvm.memcpy` に接続する。
3. 構造的配列比較生成部を拡張し、条件を満たす配列 `Eq` と `[ubyte]` `Ord` で長さ確認＋`@memcmp` を出力する（`unique_declarations` で宣言重複を防ぐ）。

## テスト計画

- 空配列・1 要素・非整列スライス・長いバイト配列（4 KiB〜1 MiB）の複製・連結・`==`・`<` を native（全 5 ホスト）および WASM の `-O0`・`-O3` で検証する。
- **境界・意味論保護テスト（必須）**: `[f64]` の `[0.0] == [-0.0]`（`true`）・`[nan] == [nan]`（`false`）、符号付き `[i8]` の `[-1i8] < [0i8]`（`true`、符号なし `memcmp` 誤適用なら逆転するケース）、パディングを持つタプル配列の `==` がすべて正しく動作することを検証する。
- `--emit llvm` で `[ubyte]` のスライス `deref` に `@llvm.memcpy`、`==` に `@memcmp` が出力されることを確認する。

## 受け入れ条件

- [ ] 平たい `Copy` 型のスライス `deref`（`Array.sub`／`Array.copy`）・`Array.concat` が `@llvm.memcpy` を出力する。
- [ ] `[ubyte]` 等の正規整数配列の `==`／`!=` と `[ubyte]` の順序比較が `@memcmp` を出力する。
- [ ] 浮動小数点（NaN・符号付きゼロ）・符号付き整数順序・パディング含有型・ユーザー定義 `Eq` の意味論が 100% 保たれる。
- [ ] native / WASM の `-O0`・`-O3` 全テストが通り、IR 出力が決定的である。

## 対象外

- `Array.blit`・`Array.fill`・`Array.copy_within` の API と下降（[C13](../_features/C13-array-bulk-memcpy-and-copy-within.md) の範囲）。
