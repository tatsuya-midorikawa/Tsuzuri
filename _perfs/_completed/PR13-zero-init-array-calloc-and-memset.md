# PR13: ゼロ初期化・均一バイト初期化配列（`Array.zero_create`・`new [T](n, \_ -> 0)`）の `@calloc`・`@llvm.memset` 直接下降

| 項目 | 内容 |
| --- | --- |
| ID | PR13 |
| 分類 | 実行速度・メモリ効率（配列初期確保時の不要な物理ページゼロ書き込みとスカラー初期化ループの除去） |
| 優先度 | P1（圧縮・伸長・数値計算・画像／通信バッファの大規模作業配列確保でページフォルトと `_bzero` 時間を大幅に削減する） |
| 規模 | M |
| 依存 | [PM05](PM05-small-allocator.md), [F13](../../_features/_completed/F13-custom-allocators.md), ([C13](../../_features/_completed/C13-array-bulk-memcpy-and-copy-within.md)) |
| 後続 | – |
<<<<<<< HEAD:_perfs/PR13-zero-init-array-calloc-and-memset.md
| 関連 | [PM06](_completed/PM06-allocation-elimination.md), [PR12](_completed/PR12-flat-array-slice-memcpy-and-memcmp.md), [C16](../_features/_completed/C16-vec-extend-from-within-and-word-push.md) |
| 状態 | todo |
=======
| 関連 | [PM06](PM06-allocation-elimination.md), [PR12](PR12-flat-array-slice-memcpy-and-memcmp.md), [C16](../../_features/C16-vec-extend-from-within-and-word-push.md) |
| 状態 | done |
>>>>>>> c0968cea (PR13: lower zero-init and uniform-byte arrays to calloc and memset [skip ci]):_perfs/_completed/PR13-zero-init-array-calloc-and-memset.md
| 起票 | 2026-12-07（`roc-deflate` を参考にした DEFLATE 実装と `libdeflate` v1.25 の比較・ARM64 逆アセンブルから起票） |
| 承認 | 不要（観測される配列要素値・確保失敗トラップ・F13 アロケーター統計の契約を一切変えない内部下降最適化） |
| 改善する劣位 | `Array.zero_create n` や `new [ubyte](n, \_ -> 0ubyte)` が `@tz.alloc`（`@malloc`）＋1 要素ずつの `store` ループへ下降し、`-O3` でも全仮想ページを即座にユーザー空間で `_bzero` して物理ページフォルトを起こし、`-O0`／`--backend fast` では数千万回のスカラー代入ループになる |
| 主な影響ファイル | `src/llvm/emitter_expr.rs`, `src/runtime/heap-native.ll`, `src/runtime/heap-small.ll`, `src/runtime/heap-count.ll`, `src/runtime/wasm.ll`, `tests/arrays.rs`, `tests/allocators.mjs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | 数十 KiB〜数十 MiB の `Array.zero_create`／`new [T](n, \_ -> c)` の確保＋部分書き込みベンチマーク（native `-O3`・`-O0`・`--backend fast`・WASM、最大 RSS と経過時間） |

## 目的

`new [T](length, \_ -> constant)`（およびそのラッパーである `Array.zero_create`）において、要素初期化式がインデックスに依存しないビットパターン定数である場合にスカラー `phi` ループを廃止し、全ビット 0 初期化では OS の遅延ゼロページ（Copy-on-Write zero page）を活用できる `@tz.calloc`（`calloc`）へ、小サイズや非ゼロ均一バイト初期化では `@llvm.memset` へ直接下降させる。

## 現状

- `src/llvm/emitter_expr.rs`（`TypedExprKind::NewArray`）は、初期化ラムダが `\_ -> 0ubyte` や `\_ -> Default.default ()` のような自明なゼロ定数であっても、無条件に `@tz.alloc`（`@malloc`）を呼んだ後に 4 基本ブロックのスカラー `store` ループ（`self.array_loop`）を出力している。
- `roc-deflate` 相当の DEFLATE 実装を Silesia コーパス（`mozilla` 51 MB 等）でプロファイル・逆アセンブルしたところ、以下の問題が確認された：
  1. `CompressFast` で 3 箇所、`CompressOptimal` で 14 箇所の `_bzero` 呼び出しが生成され、最大 50 MB の出力バッファや 6 MB の `match_cache`・2.4 MB の DP ノード配列を確保するたびに、実際には圧縮結果が到達しない末尾領域まで全ページをユーザー空間でゼロ書き込みしてページフォルトを発生させていた。
  2. `-O0` や `--backend fast`、あるいは複合要素型（`(i32u * i32u)` やゼロ初期化レコード）では LLVM の LoopIdiomRecognize が効かず、要素数分のスカラー分岐ループがそのまま実行される。

## 仕様（案）

- **1. 全ビット 0 定数（Zero-initialized `NewArray`）の検出条件**:
  - `NewArray(length, initializer)` の `initializer` が副作用・捕捉を持たないラムダ `\_ -> expr`（または定数 `Default.default ()` にインライン展開される既知呼び出し）であり、`expr` が以下の「全ビット 0 表現」と厳密に一致する場合に適用する：
    - 整数リテラル `0`（全整数幅・符号有無）、`bool` の `false`、`char` / `utf8char` の `'\0'`、固定小数点 `0`。
    - 2 進浮動小数点の **`+0.0`**（**注意**: `-0.0` は最上位符号ビットが `1` のため全ビット 0 ではなく、対象から厳密に除外する）。
    - 全フィールド／全要素が再帰的に「全ビット 0 表現」であるタプル・平たいレコード・固定長配列（パディングバイトは 0 で埋めて問題ない）。
- **2. `@tz.calloc` への下降**:
  - ランタイムの各ヒープ実装（`heap-native.ll`・`heap-small.ll`・`heap-count.ll`・カスタム／freestanding・WASM）に `@tz.calloc(i64 %size)` を用意する：
    - `system` アロケーター（`heap-native.ll`）: `size == 0` 扱いを既存 `@tz.alloc`（最小 1 バイト確保・null 検査トラップ）と完全に一致させた上で `@calloc(1, actual_size)` を呼ぶ。これにより macOS / Linux / Windows のシステムアロケーターは大サイズ確保でカーネルのゼロマップページを返し、未アクセス末尾ページの物理メモリ消費と `_bzero` をゼロにする。
    - `small` アロケーター（`heap-small.ll`）・`Alloc` カウンタ（`heap-count.ll`）・WASM 線形メモリ: 既存のサイズクラス／統計カウント規則（`Alloc.count`・`Alloc.bytes`）を 1 バイトも狂わせないよう、小サイズスラブは確保＋`@llvm.memset.p0.i64(..., 0, ...)`、大サイズは `calloc` 経路へ接続する。
- **3. 非ゼロ均一バイト初期化の `@llvm.memset` 下降**:
  - 要素型が `i8` / `i8u` / `bool` であり、初期化ラムダがインデックス非依存の定数式 `\_ -> byte_val`（例: `new [ubyte](n, \_ -> 0xFFubyte)` や `new [bool](n, \_ -> true)`）である場合は、`@tz.alloc` 後にスカラー ループではなく単一の `@llvm.memset.p0.i64` を発行する。
- **4. 境界・トラップ不変条件**:
  - `length < 0` や `length * elem_size` オーバーフロー時のトラップ（`allocate_array` の既存ガード）および `length == 0` 時の非 null 最小確保契約を 100% 維持する。

## 設計

1. `src/llvm/emitter_expr.rs` に、型付き式がインデックス引数を参照せず「全ビット 0 定数」または「1 バイト定数」であるかを判定する純粋ヘルパーを追加する（浮動小数点の `to_bits() == 0` で `-0.0` を確実に弾く）。
2. `src/runtime/heap-*.ll` と `wasm.ll` に `@tz.calloc` を追加し、`sh scripts/check-runtime-includes.sh` および F13 のアロケーター統計・freestanding モードとの整合を確認する。
3. `--backend fast` でも同様にランタイムのゼロ初期化確保ヘルパーまたは `memset` が使われることを確認する。

## テスト計画

- `Array.zero_create`（`i64`, `ubyte`, `f64`, `bool`, `(i64 * f64)`）および `new [ubyte](n, \_ -> 0xFFubyte)` の全要素値を native（全 5 ホスト）および WASM の `-O0`・`-O3`・`--allocator small`・`Alloc.count` 有効下で検証する。
- **境界・意味論保護テスト（必須）**:
  - `new [f64](4, \_ -> -0.0)` が `calloc` に誤下降せず、`1.0 / arr[0] == -inf`（負のゼロの符号ビット保持）が保たれること。
  - `length == 0` および `length < 0`（トラップ）の動作が従来と完全一致すること。
  - インデックス `i` を参照する `new [i64](n, \i -> i)` や副作用を持つラムダが従来ループを維持すること。
- 64 MiB の `Array.zero_create` 後に先頭 4 KiB のみ書き込むベンチマークで、変更前後の実行時間と最大 RSS を比較記録する。

## 受け入れ条件

- [x] 全ビット 0 の `NewArray`／`Array.zero_create` がスカラー `store` ループを生成せず `@tz.calloc`（または `@llvm.memset`）へ下降する。
- [x] `-0.0` の符号ビット、`length <= 0` の境界動作、`--allocator small` および `Alloc.count`／`Alloc.bytes` の計測値が 100% 維持される。
- [x] `sh scripts/check-runtime-includes.sh` と native / WASM（`-O0`・`-O3`・`--backend fast`）の全テストが通過し、IR 出力が決定的である。

## 実装結果

- **定数初期化配列の直接下降（`src/llvm/emitter_expr.rs`）**: `TypedExprKind::NewArray` において、捕捉・副作用・添字参照を持たない定数初期化子（ワイルドカード `\_ -> expr` が展開する無条件 `Match` および `Default.default()` を含む）を検出し、全ビット 0 表現（整数 `0`・`false`・`+0.0`・`unit`・空配列／空リスト・`drop_flag` 無しの平たいレコード／タプル／固定長配列、`Rational` を除く `Builtin::Default`）を `@tz.calloc` へ、整数・`bool` の非ゼロ均一バイト定数（`0xFFubyte`・`true`・`-1i8` 等）を `@tz.alloc`＋`@llvm.memset` へ直接下降した。`-0.0`（`0x8000000000000000`）・`r64`（`{0, 1}`）・ユーザー `Drop` 付きレコード・添字依存ラムダは確実に除外し、`length < 0`・オーバーフローのトラップと `length == 0` 時の 1 バイト最小確保契約を維持している。
- **オンデマンド `@tz.calloc` ランタイム（`src/llvm.rs`, `src/llvm_traps.rs`）**: `@tz.calloc` 参照時のみ各ターゲット・アロケーターに応じた `@tz.calloc` を重複宣言なしで連結する（native `system`・`counting`・`small` の 512 バイト超は libc `@calloc(1, size)`、`small` の 512 バイト以下スラブ・`host`／`--freestanding`・`--trap-mode return`・WebAssembly・`extern "calloc"` 共存時は `@tz.alloc`＋`@llvm.memset`）。OOM トラップ分類は `TrapKind::AllocationFailure` に統一。
- **計測（macOS arm64、64 MiB `Array.zero_create`＋先頭 4 KiB 書込み）**:
  - 単発確保 RSS: `-O0` で従来スカラー初期化ループ **65.69 MiB**（4,372 page reclaims）→ `@tz.calloc` **1.69 MiB**（276 page reclaims、**-97.4% RSS**）、`-O3` でも **1.70 MiB**（277 page reclaims）。
  - 64 MiB × 100 反復 `-O0` 実行時間: 24,988 ms → 1,340 ms（**18.6× 高速化**）。
- **検証**: `tests/arrays.rs`（全ターゲット／全アロケーター IR・`-0.0`・`r64`・ユーザー `Drop`・`extern "calloc"` 共存）、`tests/allocator.mjs`（native／WASM `-O0`・`-O3` の `counting`・`small`・`host` 実行および負長トラップ）、`tests/small_allocator.mjs`、`tests/extern_view.mjs`、`sh scripts/check-runtime-includes.sh` すべて通過。

## 対象外

- 未初期化のまま要素を露出する `unsafe` 配列生成 API（安全性を損なうため導入しない）。
