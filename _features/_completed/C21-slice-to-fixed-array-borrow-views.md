# C21: スライスからの固定長配列参照のゼロコピー切り出し（`Array.sub_fixed`・`Array.sub_fixed_mut`・`try_as_fixed`）

| 項目 | 内容 |
| --- | --- |
| ID | C21 |
| 優先度 | P2（1 回の境界検査でスライスから `ref [T; N]` / `ref mut [T; N]` を切り出し、後続 N 要素の境界検査全除去と LLVM 自動ベクトル化を引き出す） |
| 規模 | M |
| 依存 | [A16](A16-fixed-arrays.md), [C03](C03-slices.md), [C08](C08-mutable-slices.md), ([A41](A41-fixed-array-mutable-slice.md)) |
| 後続 | – |
| 関連 | [D18](D18-unaligned-byte-word-load-store.md), [PR15](../../_perfs/_completed/PR15-loop-slack-margin-bounds-proofs.md), [A45](../A45-fixed-array-const-expr-length-and-byte-limit.md), [A49](../A49-const-generic-function-specialization.md) |
| 状態 | done（2026-12-08） |
| 起票 | 2026-12-07（`roux-webserver` の h2c 9B フレームヘッダ解析・HTTP 定型ヘッダ書出し・バイナリ構造体読み書きの機械語分析から起票） |
| 承認 | 委任で決定（2026-12-08。公開組み込み 4 関数 `Array.try_as_fixed`・`Array.try_as_fixed_mut`・`Array.sub_fixed`・`Array.sub_fixed_mut` に統一し、`Array.write`／`Array.split_at_mut` と同じく `std/Array.tz` ラッパーなしの直接組み込みとして実装） |
| 改善する劣位 | [A16](A16-fixed-arrays.md) と [A41](A41-fixed-array-mutable-slice.md) で「固定長配列 `[T; N]` → スライス」方向の変換はあるが、逆方向の「スライス `ref [T]` / `ref mut [T..]` → 固定長配列参照 `ref [T; N]` / `ref mut [T; N]`」をゼロコピーで得る手段がない |
| 主な影響ファイル | `src/check.rs`, `src/check/builtins.rs`, `src/polymorph.rs`, `src/llvm.rs`, `src/llvm_bulk.rs`, `src/effects.rs`, `src/pinned_rules.rs`, `src/ownership/checker_body.rs`, `src/ownership_control.rs`, `src/ownership/call_facts.rs`, `tests/fixed_arrays.rs`, `tests/std_argument_order.rs`, `docs/language/03-types-and-memory.md`, `docs/architecture/04-ownership-and-lowering.md` |

## 目的

[A41](A41-fixed-array-mutable-slice.md) のちょうど逆方向（Rust の `slice::first_chunk::<N>` / `<&[T; N]>::try_from(slice)` に相当）として、共有スライス `ref ['a]` および排他スライス `ref mut ['a..]` の任意オフセットから **要素コピーゼロ・ヒープ確保ゼロ・境界検査 1 回のみ** で固定長配列参照 `ref ['a; N]` / `ref mut ['a; N]` を取得する組み込み API を提供する。

## 現状

- プロトコルやバイナリフォーマットの処理では、可変長バッファの特定位置に固定サイズの構造がある場面が非常に多い（例: HTTP/2 の **9 バイト固定フレームヘッダ**、WebSocket の 2〜14B ヘッダ、UUID 16B、SHA-256 32B、HTTP 日付 29B、SSE チャンクの固定プレフィックス書き出し）。
- 現在スライス `buf: ref [ubyte]` や `out: ref mut [ubyte..]` に対して複数バイトを読み書きすると、たとえ先頭で `if pos + 9 <= buf.length` と書いていても、式が少しでも複雑になったり関数を跨いだりすると `buf[pos]`、`buf[pos + 1]`、…、`buf[pos + 8]` の各アクセスに個別の境界検査が残り、さらに途中にトラップブロックが挟まるせいで **LLVM の LoadStoreVectorizer / SLP Vectorizer が連続バイトストアを単一の 64-bit / 128-bit ストアへ融合できなくなる**。
- 一方、固定長配列参照 `hdr: ref [ubyte; 9]` や `dst: ref mut [ubyte; 16]` が一度手に入れば、コンパイラは静的に長さが `9` / `16` であることを知っているため、`0..8` の定数添字アクセスは **境界検査 0 回** になり、LLVM は隣接する定数ストア列を自動的に単一の即値 `movabs` + `str` / `stp` 命令へ融合する！

## 仕様（案）

既存の `[T; N]` 型推論（戻り値の型注釈や束縛先の型注釈 `let Some (hdr: ref [ubyte; 9]) = ...` から `N` が自然に単一化される仕組み — 追加の構文拡張なしで現行の A16 型検査器のまま動作する！）を活用し、D-59（対象スライスを最後の引数）に従って以下を提供する：

1. **安全な `Maybe` 返却版（`@no_alloc`・`@no_copy`・`@no_trap`・`pure`）**:
   - `Array.try_as_fixed :: ref ['a] -> Maybe<ref ['a; N]>`（`slice.length == N` のときのみ `Some`、それ以外は `None`）
   - `Array.try_as_fixed_mut :: ref mut ['a..] -> Maybe<ref mut ['a; N]>`（`slice.length == N` のときのみ `Some`）
   - `Array.sub_fixed :: own i64 -> ref ['a] -> Maybe<ref ['a; N]>`（`0 <= start && start <= slice.length - N` のとき `[start ..< start + N]` を指す `Some (ref ['a; N])`、範囲外はトラップせず `None`）
   - `Array.sub_fixed_mut :: own i64 -> ref mut ['a..] -> Maybe<ref mut ['a; N]>`（排他スライス版）
2. **トラップ版（確定オフセット向け、`@no_alloc`・`@no_copy`）**:
   - 必要に応じて `Array.fixed_at :: own i64 -> ref ['a] -> ref ['a; N]` / `fixed_at_mut`（範囲外は `TrapKind::BoundsCheck`）も併設できるか着手時に整理する。
3. **メモリ表現と niche 最適化（ゼロコスト保証）**:
   - Tsuzuri の `ref ['a; N]` と `ref mut ['a; N]` はサイズ `N` が型に含まれるため、実行時表現は長さフィールドを持たない**単一の非 Null ポインタ `ptr`（8 bytes）** である！
   - したがって `Maybe<ref ['a; N]>` / `Maybe<ref mut ['a; N]>` も `PM01` の非 Null ポインタ niche 最適化により **8 バイトの単一ポインタ（`None` = `null`、`Some p` = `gep(data, start)`）** となり、構造体の詰め直しすら発生しない！
4. **所有権・借用規則（A31 整合）**:
   - 返された `ref ['a; N]` / `ref mut ['a; N]` は元のスライス（およびその土台配列）の借用をそのまま引き継ぐ。
   - `ref mut ['a; N]` を通じて要素へ借用を含む値を書き込んだ場合、A31 の格納借用規則により元のスライス所有者へ借用が記録される。

## 設計

1. `src/check/builtins.rs` に `[T; N]`（`Type::FixedArray(elem, len)`、具体化時に定数 `N` が確定していることを `polymorph.rs` でも検証）を返す組み込みを追加する。
2. `src/llvm_bulk.rs` で `start >= 0 && N <= slice.length && start <= slice.length - N`（オーバーフロー安全な符号なし比較 1〜2 命令）を検査し、真なら `getelementptr inbounds T, ptr %data, i64 %start` を `Some` として返し、偽なら `None`（または `BoundsCheck` トラップ）を出力する。
3. `src/ownership/call_facts.rs` に借用伝播規則を追加し、`tests/std_argument_order.rs`・`docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- `let Some (hdr: ref [ubyte; 9]) = Array.sub_fixed pos buf` で HTTP/2 風ヘッダを読むコードと、`let Some (dst: ref mut [ubyte; 8]) = Array.sub_fixed_mut pos out` で 8 バイト定数を書くコードが native / WASM × `-O0` / `-O3` で一致し、`Alloc.count` が `0` であることを検証する。
- 境界値（`N = 0`、`start = -1`、`start = len - N`、`start = len - N + 1`、`start = i64::MAX`）でオーバーフロー誤判定なく正確に `Some` / `None` が返ることを検証する。
- `-O3` 生成 IR において、`hdr[0]`〜`hdr[8]` の定数添字アクセスに境界検査トラップブロックが 1 つも残らず、連続定数バイト書き込みが単一ワードストアに融合されることを確認する。
- A31 安全性テスト（`sub_fixed_mut` で得た `ref mut [ref i64; 2]` に局所参照を書いて外へ逃がす不正コードが `E1013` になること、および借用中の元配列変更が `E1014` になること）を検証する。

## 受け入れ条件

- [x] `try_as_fixed`・`try_as_fixed_mut`・`sub_fixed`・`sub_fixed_mut` がゼロコピー・確保ゼロ・単一境界検査で動作する。
- [x] 切り出した固定長配列参照への定数添字アクセスで境界検査が 0 回になり、A31 / C08 の借用安全性が完全に保たれる。
- [x] `tests/std_argument_order.rs`・`docs/language.md`・`Tsuzuri-Reference` が更新・通過している（分割章ソース `docs/language/03-types-and-memory.md`・`docs/architecture/04-ownership-and-lowering.md` を更新。合成はバッチトレイン統合時に実施）。

## 対象外

- アライメントの異なる別要素型へのトランスミュート（`[ubyte]` → `[i32u; 4]` のような型変換はエンディアンとアライメント安全性を損なうため行わず、マルチバイト整数読み書きは [D18](D18-unaligned-byte-word-load-store.md) の `Bytes.load_*` / `store_*` を使う）。

## 実装・検証結果

- **設計判断**:
  1. トラップ版（`fixed_at` / `fixed_at_mut`）は併設せず、`Maybe` 返却版 4 関数（`Array.try_as_fixed`・`Array.try_as_fixed_mut`・`Array.sub_fixed`・`Array.sub_fixed_mut`）に絞って API 面積を最小化した。ネイティブでは `PM01` の `Niche::NullPointer` により単一 `ptr` で返却されるためオーバーヘッドは 0 である。
  2. `Array.write`・`Array.split_at_mut`・`FixedArray.init` と同じく公開コンパイラ組み込みとして実装し、`-O0` での余分なラッパー呼び出しを除くとともに `FamilyKind::FixedArrayElement` による戻り値長 `N` の自然な型推論と `BuiltinInstance.types` による長さ別の単相化を統一した。
  3. `Maybe<ref mut T>` について、`Validation::check` で `std::Maybe` の直接排他参照ペイロード（参照先 `T` がさらに排他参照を含まないもの）を許可し、非 `Copy` アフィン値・A31 格納追跡・`match` の `None` 枝での一時借用即時解放を整えた（配列要素・レコードフィールド・`Result` 等への格納禁止は従来どおり維持）。
  4. `N = 0` かつ空配列 `[]`（`{ ptr null, i64 0 }`）の境界ケースでネイティブの `Niche::NullPointer`（`null` = `None`）と衝突しないよう、`count == 0` のときのみ `null` ポインタを要素型アライメントの非 Null ダングリングポインタへ置換し、Native / WebAssembly 間の完全一致を保証した。
- **検証結果**:
  - `cargo fmt --all -- --check`・`cargo clippy --locked --workspace --lib --bins -- -D warnings` 通過。
  - `tests/fixed_arrays.rs`（`slice_to_fixed_array_borrow_views_zero_copy_ir_and_safety`）で HTTP/2 9B ヘッダ読み取り・8B 定数書き込み・`N = 0` を含む境界値・`Alloc.since == 0`・`-O0` 定数添字の境界検査 0 件・`clang -O3` での単一 `store <8 x i8>` ベクトルストア融合および `@llvm.trap` 0 件・A31 局所参照格納 `E1013`／競合変更 `E1014`／二重移動 `E1012` を Native / WASM `-O0`・`-O3` で検証通過。
  - `tests/std_argument_order.rs` 全 13 件・`tests/borrowed_records.rs` 全 27 件・`node tests/features.mjs target/debug/tsuzuri fixed_arrays` 全 27 ケース＋トラップ 8 件通過。
