# NC12: C FFI 数値可変バッファ拡張と外部 BLAS / LAPACK 明示バックエンド

| 項目 | 内容 |
| --- | --- |
| ID | NC12 |
| 優先度 | P2（大規模行列積・分解でネイティブ最高速を得るための外部数値ライブラリ接続基盤） |
| 規模 | L（`abi.rs` の数値バッファ拡張＋`Linalg.*_blas` の明示オプトイン接続） |
| 依存 | [W13](W13-extern-ref-mut-and-mutable-buffers.md), [NC01](NC01-complex-and-extended-math.md), [NC08](NC08-linalg-core-and-einsum.md) |
| 後続 | [NC14](../NC14-python-buffer-protocol-and-dlpack-bindings.md) |
| 状態 | done（2026-11-29。「実装と検証（2026-11-29）」） |
| 起票 | 2026-11-24（[GUIDE D-65](../GUIDE.md#d-65-数値計算基盤と-numpy-互換機能案-c-ハイブリッドnc01nc14)。HEAD `27069465` で確認） |
| 承認 | 承認済み（D-65 の委任で決定、2026-11-29。D1・D2 と、「方針の最新化」の D3〜D12） |
| 手本にする既存実装 | [W13](W13-extern-ref-mut-and-mutable-buffers.md)（`ref mut [T..]` と `@count`）、`src/abi.rs`（`Buffer`）、`src/llvm_imports.rs`（`host_call`）、`std/Matrix.tz`（`mul` vs `mul_fma` の明示分離） |
| 主な影響ファイル | `src/abi.rs`、`src/llvm_abi.rs`、`src/llvm_imports.rs`、`src/llvm.rs`、`src/check.rs`、`src/bindings.rs`（WASM バインディングの `Buffer` 網羅マッチ）、`src/bindings_native.rs`、`src/driver.rs`、`src/stdlib.rs`、`std/Blas.tz`（新規）、`std/Lapack.tz`（新規）、`tests/ffi_numeric_buffers.rs`（新規）、`tests/ffi_extensions.mjs`、`tests/host_bindings.mjs`、`tests/blas_lapack.mjs`（新規）、`tests/blas_lapack_reference.c`（新規）、`benchmarks/run-blas.mjs`（新規）、`spec/rules/ABI.md`、`docs/language.md`、`docs/benchmarks.md`、別リポジトリ Tsuzuri-Reference の `docs/compiler/native-interop.md`・`docs/stdlib/numeric/blas-lapack.md`（新規） |

## 実装者向け早見

- 範囲:
  1. **C FFI 数値バッファ型の拡充**: [W13](W13-extern-ref-mut-and-mutable-buffers.md) が `ref mut [T..]` へ追加する `i64`/`f64`/`ubyte`/`i16u`/`i32`/`i32u` に加えて、`f32`・`i8`・`i16`・`i64u`・`Complex<f32>`・`Complex<f64>` を `ref [T]` および `ref mut [T..]` の C FFI バッファ（コピーなしポインタ渡し、W13 の `@count` 対応）として受理するようにする。これにより CBLAS (`cblas_sgemm`, `cblas_dgemm`, `cblas_cgemm`, `cblas_zgemm`)・LAPACKE (`LAPACKE_dgesdd`, `LAPACKE_dgesv` 等)・FFTW を Tsuzuri の `@trusted extern` からゼロコピーで直接呼べるようになる。
  2. **明示的 BLAS / LAPACK バックエンドの提供**: 決定論的な純 Tsuzuri 経路（`Linalg.matmul`, `Linalg.svd`, `Linalg.solve` 等）とは明確に名前を分けたオプトイン経路（または外部パッケージ／ビルド時リンク構成による `Linalg.matmul_blas` 等）を設計・提供し、未リンク・未検出時に黙って純 Tsuzuri へフォールバックせず明示エラーを返す（AGENTS.md「明示要求した利用不可バックエンドはエラー報告」）。
- 最初に読む: ① [W13](W13-extern-ref-mut-and-mutable-buffers.md) 全文 ② `src/abi.rs` の `Buffer` ③ 仕様 1〜2。
- 最初に書くテスト: `tests/ffi_numeric_buffers.rs`（`ref [f32]`・`ref mut [f32..]`・`ref [Complex<f64>]`・`ref mut [Complex<f64>..]` の IR がコピーなしで `ptr` を渡すこと、WASM では `abi_native_only` `E1008` になること）。
- 触ってはいけない: 既定のビルドに BLAS/LAPACK リンク依存を混入させること（既定バイナリ・WASM の依存ゼロを厳守）。純 Tsuzuri の `Matrix.mul` / `Linalg.matmul` の決定論ビット契約。
- 完了の見分け方: Tsuzuri から CBLAS の `cblas_dgemm` / `cblas_sgemm` / `cblas_zgemm` を `@trusted extern` でゼロコピー呼び出しでき、参照 C 実装と同等の GFLOP/s かつ `Linalg.matmul`（純 Tsuzuri）と許容誤差内で一致する。

## 目的

現状の [abi.rs](../../src/abi.rs) は `Buffer` に `I64`・`F64`・`UByte`・`String`・`Utf8String` の読み取り専用のみを持ち、`f32` や `Complex` の配列・可変出力バッファを C 関数へ渡せないため、OpenBLAS・Apple Accelerate・Intel MKL・FFTW といった既存の高度最適化 C ライブラリと連携できない。C FFI の数値バッファを拡張することで、Tsuzuri 本体の依存ゼロ性を損なわずに、大規模線形代数で BLAS/LAPACK 級の性能を引き出せるようにする。

## 着手条件と停止条件

### 着手条件

- [W13](W13-extern-ref-mut-and-mutable-buffers.md)（`ref mut [T..]` と `@count`）、[NC01](NC01-complex-and-extended-math.md)（`Complex`）、[NC08](NC08-linalg-core-and-einsum.md)（`Linalg`）が done。
- 決定事項 D1・D2 の承認。

### 停止条件

- **S1** `Complex<f32>` / `Complex<f64>` のメモリ配置（2 要素連続配置 `[re, im]`）が LLVM レコード並べ替えやプラットフォーム ABI と食い違う場合、C ABI 境界での配置保証（`docs/architecture.md` の std レコード配置不変条件）を確認し、食い違えば止めて報告する。
- **S2** 既定ビルド（BLAS をリンクしない通常の `tsuzuri build`）に未解決シンボルや外部ライブラリ依存が漏れる場合。
- **S3** GUIDE-LITE §9 の共通の条件。

## 方針の最新化（2026-11-29）

起票（2026-11-24、HEAD `27069465`）のあとに入った変更と、`main` の `6ff2192a` のコードに照らして、着手の前に次を改めました。利用者の委任（「もし現在の最新仕様と齟齬がある内容がある場合には、実装前に方針を再検討して最新化して」「あなたが考える最高の選択肢で実装することを常に許可します」）に基づく決定で、理由は「決定事項」の D3〜D12 にあります。下の「仕様」「設計」「実装手順」は起票時の文のまま残し、食い違う所はこの節が優先します。

**HEAD と食い違っていた記述**

| チケットの記述 | HEAD（`6ff2192a`）の事実と、改めた内容 |
| --- | --- |
| W13 は todo で、`Buffer` は 5 種類 | W13 は done。`Buffer` は 8 種類（`I64`・`F64`・`UByte`・`I16U`・`I32`・`I32U`・`String`・`Utf8String`）で、`Buffer::of`（結果・`export`・WebAssembly の 5 つ）、`Buffer::of_extern`（native の `extern` の共有の引数）、`Buffer::of_extern_mutable`（`ref mut [T]`・`ref mut [T..]`）に分かれている。NC12 は `I8`・`I16`・`I64U`・`F32`・`Complex32`・`Complex64` を足して 14 種類にし、`of_extern`・`of_extern_mutable` に数値の 6 つを足す。`Complex` の判定に型の文脈が要るので、この 2 つと `extern_buffer_parameter`・`objc_c_arguments` は `TypeContext` を取る |
| `export def` と生成バインディングでも `ref [f32]`・`ref [i32]` 等を扱う。WASM は `Float32Array` 対応か `abi_native_only` かを統一する | W13 の D9 は `export def` を 5 種類のまま残していた。NC12 は native の `export def` の**共有の引数**に、`Complex` を除く数値の配列（`i8`・`i16`・`i32`・`i16u`・`i32u`・`i64u`・`f32`）を足す（`Buffer::of_export_parameter`）。C# は `ReadOnlySpan<T>`、C++ は `std::span<const T>`、Python は列か同じ要素型のバッファ。結果のバッファは 5 種類のまま（ヘッダーの共通宣言と `COMMON_DECLARATIONS_VERSION` を変えない。D4）。WebAssembly は `extern` も `export` も `abi_native_only`（D5） |
| BLAS/LAPACK は「公式の薄い `blas` パッケージ」か `Linalg.*_blas` | opt-in の std モジュール `Blas`・`Lapack` にする（D6・D7）。std の外の公式パッケージは置き場のリポジトリが要り、M07・M13 の分岐 5（プラットフォームの SDK の束は std の外）とは違って、9 つの関数は OS に依らない同じ宣言で書ける。`Linalg` の中に置くと、`Linalg` を使うすべてのプログラムが `extern` の宣言を読むことになる |
| LAPACKE（`LAPACKE_dgesv`・`LAPACKE_dgesdd`） | Apple Accelerate は LAPACKE を持たない。Accelerate・OpenBLAS・MKL・参照 LAPACK のすべてが持つ Fortran の記号（`dgesv_` など。LP64）を呼ぶ（D8） |
| `-l openblas`・`--framework Accelerate` | M20 が done で、`--framework`・`[native] frameworks` が使える。リンクしていないときの `E2002` は、未解決のシンボルの名前と `--link`・`-l`・`-L`・`[native]` の案内をすでに出す。NC12 は、`Blas`・`Lapack` のシンボルが未解決のときだけ、ライブラリの名前の例を足す（D10） |
| 文書は `_tsuzuri/language-reference/compiler/native-interop.md`・`built-in-types-and-modules/linalg.md` | 利用者向けの言語リファレンスは別リポジトリ Tsuzuri-Reference に移っている。`docs/compiler/native-interop.md` を直し、`docs/stdlib/numeric/blas-lapack.md` を新設する（`STD_PAGES` に `Blas`・`Lapack` を登録）。Tsuzuri-Reference には `linalg.md` がまだない（README の「追加チケット（2026-11-28）」の末尾にある未同期。NC12 では足さない） |
| `tests/ffi_extensions.mjs` のモック CBLAS だけ | `ffi_extensions.mjs` は生の `extern` の受け渡し（CBLAS と同じ形の C の関数）を確かめる。`Blas`・`Lapack` は新しい suite `tests/blas_lapack.mjs` で、どのホストでも参照実装（`tests/blas_lapack_reference.c`。前提条件の `assert` と、読んだ領域の報告つき）、macOS は Accelerate でも確かめる（D11） |
| `docs/language.md` | W13 の `ref mut`・可変バッファ・`@count` が `docs/language.md` に書かれておらず、「可変参照（`ref mut`）…を引数や戻り値に指定することはできず」という文が残っていた。NC12 の節「数値バッファと可変借用の引数」で W13 の分も書き、誤った文を直した。`spec/rules/ABI.md` にも W13 の規則がなかったので、バッファの規則は NC12 の ABI-015〜018 に含めた |

**調べて決めたこと**

- **停止条件 S1（`Complex` の配置）**: `std/Complex.tz` は `record Complex<'a> { re: 'a, im: 'a }`。std のレコードはフィールドを並べ替えず（`docs/architecture.md`）、2 つのフィールドは同じ型なので、利用者のレコードの並べ替えの規則でも順は変わらない。生成 IR の型は `{ float, float }`（8 バイト、整列 4）・`{ double, double }`（16 バイト、整列 8）で、配列は要素を連続に持つ。C99 の `float _Complex`・`double _Complex` と同じ配置で、止める条件に当たらない。`tests/ffi_numeric_buffers.rs` が IR の型と `Buffer` の大きさ・整列を固定し、`ffi_extensions.mjs` が C の側で `re`・`im` を読み書きして確かめる。
- **停止条件 S2（既定のビルドへの依存の漏れ）**: 到達しない `extern` は宣言を出さない（今の規則）。`Blas`・`Lapack` の名前を書いても、その関数に到達しなければ IR に `cblas_`・`dgesv_` などは現れず、リンクにも要らない。`blas_lapack.mjs` が IR の文字列と、ライブラリなしの `run`・wasm32・wasm64 のビルドで確かめる。
- **窓をコピーなしで渡せる条件**: `Tensor.View` は `data: ref ['a]`（配列全体の共有借用）と `offset` を持つ。`extern` の共有のバッファは配列の先頭のポインターを渡すので、`offset` が 0 でない窓は渡せない（共有のスライス型はない）。`offset == 0` で、行優先（列が隣り合い、行の間隔が列数以上。間隔を `lda` に使う）か、その転置（転置フラグを使う）の窓だけをコピーなしで渡し、ほかは `Tensor.to_tensor` で詰めた行列を渡す（D9）。

## 現状（HEAD `27069465` で確認）

- `src/abi.rs`: `Buffer` は `I64`, `F64`, `UByte`, `String`, `Utf8String` の 5 種のみ。
- `W13`（todo）が `ref mut [T..]` の `i64`/`f64`/`ubyte`/`i16u`/`i32`/`i32u` と `@count` を導入する計画だが、`f32`・`i8`・`i16`・`i64u`・`Complex<f32>`・`Complex<f64>` は対象外。
- `tsuzuri build` には既存の `--link`・`-l`・`-L` オプション（E12）がある。

## 変えてはいけない意味

- 既存の `ref [i64]`/`ref [f64]`/`ref [ubyte]` の C ABI と生成ヘッダ。
- 既定の WASM 出力（インポートなし）および既定ネイティブビルドの外部 BLAS 非依存。
- `Linalg.matmul` 等の決定論的純 Tsuzuri 経路のビット一致契約。

## 仕様

### 1. C FFI 数値バッファ型の拡充（`src/abi.rs`・`src/llvm_abi.rs`・`src/llvm_imports.rs`）

- [W13](W13-extern-ref-mut-and-mutable-buffers.md) がすでに対応する `i64`/`f64`/`ubyte`/`i16u`/`i32`/`i32u` に加えて、`ref [T]`（読み取り専用）および `ref mut [T..]`（W13 の可変バッファ、native のみ）で追加受理する要素型 `T`:
  - `f32`（C 型 `const float *` / `float *`）
  - `i8`（`int8_t *`）, `i16`（`int16_t *`）, `i64u`（`uint64_t *`）
  - `Complex<f32>`（C 型 `const float *` / `float *` または `void *` の 2 要素連続配置。CBLAS の `const void *` / C99 `float _Complex *` と ABI 互換）
  - `Complex<f64>`（同様に `double` 2 要素連続配置）
- W13 の `@count(pos, none)` と組み合わせることで、`cblas_dgemm(order, transA, transB, M, N, K, alpha, A, lda, B, ldb, beta, C, ldc)` のように長さ引数を伴わない標準 CBLAS / LAPACKE / FFTW シグネチャへ追加コピー 0 で直結できる。
- `export def` と生成バインディング（C#・Python・C++）でも `ref [f32]`・`ref [i32]` 等を安全に扱えるよう対応を揃える（`NC14` の土台）。

### 2. BLAS / LAPACK バックエンドの接続方針（D2）

- **明示オプトインと能力検査**:
  - 外部ライブラリ（Apple Accelerate / OpenBLAS / Intel MKL / BLIS）のリンクは明示的なパッケージ依存（例: 公式の薄い `blas` パッケージでの `@link(framework = "Accelerate")` / `@link("openblas")`）またはビルドフラグ（`-l openblas` / `--framework Accelerate` / `[native] frameworks` 等）で選択する。
  - 利用時に BLAS が利用不可な環境で明示的に BLAS 経路を呼んだ場合は、黙って純 Tsuzuri に落とさずエラーを返す。自動選択（`Auto`）経路を設ける場合のみ、能力検査の上で文書化されたフォールバック（純 Tsuzuri 経路）を許す（AGENTS.md の方針）。
  - 数値セマンティクス（FMA 縮約・スレッド数依存の丸め順序緩和）は純 Tsuzuri 決定論経路と異なるため、API 名で明確に分離する。

## 設計

- `src/abi.rs` の `Buffer` 列挙型に新しい数値要素型を追加し、`c_parameters` と `host_call` のポインタ渡しロジックを共通化する。
- `Complex<f32>` / `Complex<f64>` のメモリ配置は `std/Complex.tz` の `record Complex<'a> { re: 'a, im: 'a }`（std レコードは並べ替えなし: `docs/architecture.md`）により `re` がオフセット 0、`im` がオフセット `sizeof('a)` であることが保証される。単体テストで `llvm_layout` のサイズ・アライメント・オフセットを明示検証する。

## 前提とする他チケットのインターフェース

- [W13](W13-extern-ref-mut-and-mutable-buffers.md): `abi::extern_parameter`, `ref mut [T..]`, `@count`, `abi_native_only`。
- [NC01](NC01-complex-and-extended-math.md): `Complex<'a>`。
- [NC08](NC08-linalg-core-and-einsum.md): `Linalg` の基準実装（精度照合用）。

## 他チケットへ提供するインターフェース

- `f32`/`i32`/`i16`/`i8`/`i64u`/`Complex<f32>`/`Complex<f64>` の C ABI バッファ（[NC14](../NC14-python-buffer-protocol-and-dlpack-bindings.md) の Python/NumPy バインディングが利用）。実装された名前: `abi::Buffer` の `I8`・`I16`・`I64U`・`F32`・`Complex32`・`Complex64`、`Buffer::of_extern(ty, types)`・`of_extern_mutable(ty, types)`・`of_export_parameter(ty)`・`portable()`・`components()`・`align()`、`abi::complex_float`、`abi::uses_native_only_export_buffer`。
- CBLAS/LAPACKE ゼロコピー接続の公式パターンとテスト済みバインディング。実装された形: opt-in の std モジュール `Blas`（`matmul`・`matmul_f32`・`matmul_complex`・`matmul_complex_f32`）と `Lapack`（`solve`・`cholesky`・`svd`・`svd_full`・`eigh`）、参照実装 `tests/blas_lapack_reference.c`（CBLAS の `gemm` と Fortran の `dgesv_`・`dpotrf_`・`dgesdd_`・`dsyevd_` の記号を持つ。[NC13](../NC13-tensor-simd-parallel-and-gpu-kernels.md) のタイリング GEMM の比較相手にも使える）。

## 実装手順

1. **変更**: `src/abi.rs`, `src/llvm_abi.rs`, `src/llvm_imports.rs`, `src/bindings.rs`, `src/bindings_native.rs`。**内容**: W13 で追加済みの `i64`/`f64`/`ubyte`/`i16u`/`i32`/`i32u` に加えて、`f32`・`i8`・`i16`・`i64u`・`Complex<f32>`・`Complex<f64>` の `ref [T]` / `ref mut [T..]` バッファ対応（および WASM `bindings.rs` の `Buffer` 網羅マッチ更新・WASM 側の `abi_native_only` 検査整合）を追加する。**確認**: T0、`tests/ffi_numeric_buffers.rs`（IR 検査＋`Complex` レイアウト検証）、T1。
2. **変更**: `tests/ffi_extensions.mjs`・`tests/ffi_extensions_host.c`・`tests/host_bindings.mjs`（モック CBLAS 風 C 関数とのリンク実行テスト）。**内容**: `cblas_sgemm` / `cblas_dgemm` / `cblas_zgemm` と同形の C 関数へ `@trusted @count(..., none) extern` でゼロコピー呼び出しし、結果と `live == 0` を確認する。**確認**: `node tests/ffi_extensions.mjs target/debug/tsuzuri`、`node tests/host_bindings.mjs target/debug/tsuzuri`。
3. **変更**: 公式 BLAS 連携パターン（`Linalg` またはサンプル/ベンチマークでの実測確認、`docs/benchmarks.md` 記録）、`spec/rules/ABI.md`、`docs/language.md`、`_tsuzuri/language-reference/compiler/native-interop.md`。**内容**: 実機（Accelerate / OpenBLAS）での性能計測・検証とドキュメント更新。**確認**: T2、`node scripts/check-docs.mjs`。

## テスト計画

- **Rust テスト（`tests/ffi_numeric_buffers.rs`）**: 新規全バッファ型の `extern` / `export` IR、コピーなしポインタ渡し、WASM での `E1008` `abi_native_only`、`Complex<f32>`（8 bytes）/ `Complex<f64>`（16 bytes）レイアウト検証。
- **E2E（`tests/ffi_extensions.mjs`）**: C 側で直接書き換えた `f32`/`f64`/`Complex` 出力バッファが Tsuzuri 側で正しく読めること、確保リークなし。

## ドキュメント

- `_tsuzuri/language-reference/compiler/native-interop.md`
- `_tsuzuri/language-reference/built-in-types-and-modules/linalg.md`
- `docs/language.md`, `docs/benchmarks.md`, `spec/rules/ABI.md`

## 受け入れ条件

- `f32`/`f64`/`i32`/`Complex<f32>`/`Complex<f64>` の入出力バッファが CBLAS/LAPACKE 互換の C 関数へゼロコピーで渡せること。
- 既定のネイティブ/WASM ビルドに BLAS 依存が入らないこと。
- T2・`node scripts/check-docs.mjs` が通ること。

## 落とし穴

- `src/abi.rs` の `Buffer` にバリアントを追加すると、`src/bindings.rs`（WASM JS glue）と `src/bindings_native.rs`（C#/Python/C++）の双方に網羅マッチ箇所がある。WASM 側で `Float32Array`/`Int32Array` 対応とするか `abi_native_only` にするか統一して抜けをなくすこと。
- CBLAS の複素数引数（`const void *alpha` 等）は `Complex<f64>` の単一スカラーもポインタで受け取る。単一 `ref Complex<f64>` 引数の C ABI（スカラーレコード）とも整合させること。

## 対象外

- Tsuzuri ツールチェーンへの OpenBLAS / LAPACK バイナリ同梱。
- 暗黙に純 Tsuzuri 経路を BLAS へ差し替える自動切替（決定論契約が変わるため明示 API 分離を徹底する）。

## 決定事項

- **D1（承認済み。委任、2026-11-29）**: C ABI の `Buffer` 要素型に（W13 で追加済みの `i64`/`f64`/`ubyte`/`i16u`/`i32`/`i32u` に加えて）`f32`・`i8`・`i16`・`i64u`・`Complex<f32>`・`Complex<f64>` を追加する（`ref mut [T..]` は W13 と同じく native 限定）。
- **D2（承認済み。委任、2026-11-29）**: BLAS/LAPACK 連携は Tsuzuri 本体へハードコードせず、外部リンク可能な薄いバインディング（または明示オプトイン API）として提供し、決定論的純 Tsuzuri 経路とは名前・契約を明確に分離する。
- **D3（委任で決定）**: 足す要素は `i8`・`i16`・`i64u`・`f32`・`Complex<f32>`・`Complex<f64>` で、W13 の 6 つと合わせて、C が同じ幅で持つ数値型（8〜64 bit の整数と `float`・`double`）の全部になる。`bool`・`char`・`f16`・`i128`、利用者のレコード（`re`・`im` を持つ同じ形のものを含む）、入れ子の配列は要素にしない。理由: `bool`・`char` は不正なビットの並びを持つ（W13 の D5）。`Complex` は NC01 の標準の型だけが C の複素数と同じ配置を保証する。`@c_layout` のレコードの配列（構造体の配列）は別の要求で、NC12 の範囲の外。
- **D4（委任で決定）**: `export def` に足すのは共有の引数だけ。バッファの結果、可変の引数、`Complex` の配列は足さない。理由: 結果の記述子（`tsuzuri_<name>_buffer`）を足すと、全ヘッダーが共有する宣言の版 `COMMON_DECLARATIONS_VERSION` が上がり、古いヘッダーと 1 つの翻訳単位に置けなくなる。可変の引数は W13 の D9 のまま。`Complex` の配列のバインディング（C# の `Complex<f32>` に当たる型がない、Python の `complex` の列の変換）は NC14 のテンソルの記述子と一緒に決めるほうがよい。
- **D5（委任で決定）**: WebAssembly は、新しい要素の `extern`（到達したもの）も `export` も `E1008` `abi_native_only`。理由: W13 の D8（新しい ABI の種類は native だけ、WASM の出力は変えない）。JavaScript の糊（`withBorrowed` の種類・型定義・テスト）の拡張は別の設計で、BLAS・LAPACK の目的には要らない。採らなかった案: `export` の `Float32Array`・`Int32Array` 対応。
- **D6（委任で決定）**: 明示バックエンドは opt-in の std モジュール `Blas` と `Lapack`（`RESERVED_MODULES` 89 → 91）。採らなかった案: (a) std の外の公式パッケージ（新しいリポジトリが要る。宣言は OS に依らず、コンパイラと同じ版で試験できるほうが安全）、(b) `Linalg.matmul_blas`（`Linalg` を使うすべてのプログラムが `extern` の宣言を読む。要素型ごとの 4 つと LAPACK の 5 つで `Linalg` の名前が増える）、(c) 1 つのモジュール（BLAS と LAPACK は別のインターフェースで、BLAS だけを持つライブラリもある。SciPy・Julia も分けている）。
- **D7（委任で決定）**: 関数は `Blas.matmul`・`matmul_f32`・`matmul_complex`・`matmul_complex_f32`（`gemm`）と、`Lapack.solve`・`cholesky`・`svd`・`svd_full`・`eigh`（`f64` だけ）。要素型は名前で分ける。採らなかった案: 型クラスで要素型を振り分ける（クラスのファイルと予約名がもう 1 つ要り、4 つの関数のためには重い）、`Linalg.SvdOptions` を取る `svd`（`Lapack` が `Linalg` を読み込む）、`f32`・複素数の LAPACK、`gemv`・`dot`、`_into`（薄い束に留める。足りないルーチンは利用者が同じ書き方で `extern` を宣言できる）。失敗は `Linalg.Error` ではなく、それぞれの `Error`（`DimensionTooLarge`・`IllegalArgument` は `Linalg` にない）。
- **D8（委任で決定）**: 整数が 32-bit の LP64 のインターフェースだけを呼ぶ。`Blas` は CBLAS、`Lapack` は Fortran の記号で、文字の引数の隠れた長さ（`i64` の 1）を末尾に渡す。理由: LAPACKE は Accelerate にない。隠れた長さは gfortran の規約で、取らないライブラリ（Accelerate の C の実装）は余分な引数を無視する（呼び出し側が片付ける規約。AArch64・System V・Win64）。2147483647 を超える軸と作業領域は `DimensionTooLarge`（切り捨てない）。ILP64 は記号が違うので対象外。
- **D9（委任で決定）**: `Blas.matmul` は、コピーなしで渡せない窓を黙って詰めた行列へ複写する（結果は同じ）。採らなかった案: `NonContiguous` のエラーにする（NumPy と同じく、利用者は窓の配置を意識せずに呼べるほうがよい。複写の条件は文書に書く）。`Lapack` は LAPACK が上書きするので必ず複写する。行優先の配列を列優先として読むと転置になることを使い、`cholesky`・`svd` は転置の複写を省く（`svd` は左右の因子を入れ替えて受け取る）。
- **D10（委任で決定）**: 自動選択・フォールバック・能力検査を作らない。リンクしていなければ `E2002`、WebAssembly は `E1008`。`E2002` の案内に、`Blas`・`Lapack` のシンボルが未解決のときだけ `--framework Accelerate`・`-l openblas` の例を足す。理由: AGENTS.md「明示要求した利用不可バックエンドはエラー報告」。実行時にライブラリを探す仕組み（`dlopen`）は、リンクの方法を 2 つにし、失敗が実行時に移る。
- **D11（委任で決定）**: 共有 CI に OpenBLAS を入れない。Linux の CI は参照実装で `Blas`・`Lapack` の引数の組み立て（先頭次元・転置フラグ・隠れた長さ・作業領域の問い合わせ）を確かめ、macOS の CI（`targets.yml`）は Accelerate でも確かめる。OpenBLAS は、リンカーが見つけたとき（か `TSUZURI_BLAS_LIBRARIES`）だけ実行する。Windows の CI には足さない（`windows.yml` は W34・W41 の作業と重なる。`Blas`・`Lapack` は Windows で実行していない）。
- **D12（委任で決定）**: `Blas`・`Lapack` の関数は `pure` にしない（`@trusted` に性質を付けない）。理由: 丸めがスレッド数と実行ごとに変わりうるので、同じ入力に同じ出力という `pure` の契約を満たすと言えない。

## 実装と検証（2026-11-29）

委任（GUIDE D-65 の「委任による決定（2026-11-29、NC12）」）に基づき、実装手順 1〜3 のすべてを 1 つの PR で実装しました。チケットに Phase の区分はありません。

**実装した内容**

| 手順 | 内容 |
| --- | --- |
| 1 | `abi::Buffer` に `I8`・`I16`・`I64U`・`F32`・`Complex32`・`Complex64` を足した（14 種類）。native の `extern def` の `ref [T]`・`ref mut [T]`・`ref mut [T..]` は 8〜64 bit の整数と `f32`・`f64` の 10 種類、`Complex<f32>`・`Complex<f64>` を写さずに渡す。native の `export def` は `Complex` を除く数値の配列を共有の引数に取り、`--emit header`・`bindings-cs`・`bindings-py`・`bindings-cpp` が対応する。WebAssembly は、到達した `extern` と `export` を `E1008` `abi_native_only` にする。診断の文を 3 つ改めた（`unsupported_extern_signature`・`unsupported_export_signature`・`abi_native_only`。コードと kind は増えていない） |
| 2 | `tests/ffi_extensions.mjs`・`tests/ffi_extensions_host.c` に、`cblas_sgemm`・`cblas_dgemm`・`cblas_zgemm` と同じ形の C の関数、`Complex<f32>`・`i8`・`i16`・`i64u` のバッファ、同じ配列が同じアドレスで渡ることの検査を足した。`tests/host_bindings.mjs` に、C・Python・C++・C# から数値の配列を `export def` に渡す節を足した |
| 3 | opt-in の std モジュール `std/Blas.tz`（4 関数）と `std/Lapack.tz`（5 関数）、未リンクのときの `E2002` の案内、`tests/blas_lapack.mjs` と参照実装 `tests/blas_lapack_reference.c`、`benchmarks/blas/`・`benchmarks/run-blas.mjs`、文書 |

**実行したコマンドと結果**（macOS 27.2.1、Apple M1 Max、Apple clang 21.0.0、Node.js 20.19.6、.NET SDK 10.0.102、Python 3）

| コマンド | 結果 |
| --- | --- |
| `cargo fmt --all -- --check`、`cargo clippy --all-targets -- -D warnings` | 通過 |
| `cargo test --locked --test ffi_numeric_buffers` | 7 件通過（`extern` の IR とコピーなし、`Complex` の配置、CBLAS の `declare`、拒否 20 例、WebAssembly の拒否 8 例と到達しない宣言、`export` の IR とヘッダー、ヘッダーの C の型） |
| `cargo test --locked --test capabilities` | 19 件通過（`std_functions_that_call_std_externs_need_ffi` が新規。std の表は 107 → 116 行） |
| `cargo nextest run --locked`（T1） | 1 回目は 3870 件中 3867 件通過（落ちた 3 件は下の「既存テストへの影響」の 2 件と、std の公開関数がすべて fixture に現れることを確かめる `effects_alloc_conservative`。fixture を `tests/fixtures/blas_lapack/` へ移して解消）。すべての変更の後の 2 回目は 3871 件すべて通過（4 件は skip） |
| `node tests/ffi_extensions.mjs target/release/tsuzuri` | 通過（NC12 の節は native の `-O0`・`-O3`・`--backend fast`） |
| `node tests/host_bindings.mjs target/release/tsuzuri` | 通過（NC12 の節は C・Python・C++20・C#） |
| `node tests/blas_lapack.mjs target/release/tsuzuri` | 参照実装 16 件（共通 12 件と、読んだ領域の検査 4 件）と Accelerate 12 件を `-O0`・`-O3` で通過（レビューの後は 19 件と 13 件。下の「Copilot のレビュー」）。未リンクの `E2002`、WebAssembly の `E1008`、呼ばないプログラムの IR に記号がないこと、wasm32・wasm64 のビルドも通過 |
| `node scripts/conformance.mjs target/release/tsuzuri` | 270 件すべて通過（ABI-015〜018 が新規） |
| `tsuzuri test --doc std --filter Blas`・`--filter Lapack` | 4 件・5 件通過（型検査だけの例。実行はライブラリが要るので `run=` を付けていない） |
| `node scripts/check-spec.mjs`、`node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`、`node scripts/check-guide-lite.mjs` | 通過（規則 265 件・適合性テスト 270 件、生成ブロック 11 個、std は 64 モジュール 1543 関数） |
| Tsuzuri-Reference: `node scripts/check-docs.mjs <変更した 7 ページ>` | 通過 |
| `node benchmarks/run-blas.mjs target/release/tsuzuri --runs 3 --metrics target/perf/NC12-blas-20261129` | `docs/benchmarks.md` の「外部の BLAS・LAPACK の明示バックエンド」に記録 |

**既存テストへの影響**

- `tests/host_abi.rs` と `tests/extern_ref_mut.rs` は、`export def f :: ref [i32]`・`ref [i16u]` が `E1008` であることを固定していた。NC12 の仕様 1（`export def` でも `ref [f32]`・`ref [i32]` 等を扱う）で受け付けるようになったので、受理の例へ移し、拒否の例を `ref [bool]`・`ref [f16]`・`ref mut [i16u..]` に替えた。
- `tests/capabilities.rs` の std の表と `tests/fixtures/capabilities/std-table.txt` に 9 行を足した。
- ほかのテストの期待値は変えていない。

**作業中に見つけて直した不具合**

- **権限の解析の抜け**: `src/capabilities.rs` は、std の関数の権限を「私的な組み込み関数」と明示の表だけから求めていて、std が宣言する `extern` を数えなかった（これまで std に `extern` がなかった）。そのままでは、`[capabilities]` が `ffi` を許可しないパッケージでも `Blas.matmul` が `E1036` にならない。std の `extern` を参照する std の関数に `ffi` を与え（`Step::Extern`。使用の地点は利用者のコードが std の関数を参照した位置、出どころは std の宣言）、std の宣言はパッケージの `extern` の行から外した。
- **W13 の文書の抜け**: `docs/language.md` に W13 の `ref mut`・可変バッファ・`@count` の記述がなく、「可変参照（`ref mut`）…を引数や戻り値に指定することはできず」という誤った文が残っていた。節「数値バッファと可変借用の引数」で W13 の分も書いた。`spec/rules/ABI.md` にも W13 の規則がなかったので、バッファの規則 ABI-015〜018 を足した。

**チケットから外れた判断**

「方針の最新化（2026-11-29）」と決定事項 D3〜D12 のとおり。主なもの: `Linalg.*_blas` ではなく別のモジュール `Blas`・`Lapack`、LAPACKE ではなく Fortran の記号、`export def` は共有の引数だけ（結果と `Complex` は足さない）、WebAssembly は `abi_native_only`、CI に OpenBLAS を入れない。

**確かめていないこと**

- Windows と Linux での `Blas`・`Lapack` の実行（Linux は CI の `ci.yml` が参照実装で確かめる。Windows の CI には足していない）。OpenBLAS・MKL・BLIS での実行（この機械には Accelerate だけがある。`tests/blas_lapack.mjs` は、リンカーが OpenBLAS を見つけたときと `TSUZURI_BLAS_LIBRARIES` を指定したときに実行する）。
- `IllegalArgument`（ライブラリが引数を拒否した場合。正しい引数では起きない）。2147483647 を超える軸と作業領域の `DimensionTooLarge` は、レビューの後に、要素のないテンソルと 0 ストライドの窓で確かめた（下の「Copilot のレビュー」）。
- `Blas.matmul` が C の直接の呼び出しより遅い分（1 要素あたり 0.4〜1.0 ns）の原因。結果の配列を 0 で埋める走査が候補だが、生成コードは確かめていない。0 で埋めずに確保する口（`calloc` に当たるもの）は std にない。

**更新した文書**

- `docs/language.md`: 「ホスト関数のインポート」の型の列挙と可変参照の文、新しい節「数値バッファと可変借用の引数」、「公開 ABI」の表と段落、予約モジュール名、権限（E15）の段落、`Linalg` の節、新しい節「Blas / Lapack」。
- `docs/architecture.md`: 新しい節「C ABI の数値バッファと Blas・Lapack（NC12）」。
- `docs/benchmarks.md`: 新しい節「外部の BLAS・LAPACK の明示バックエンド（NC12、2026-11-29）」。
- `README.md`: 機能の一覧、予約名の表、`extern` の箇条、「変更の種類別」の表、ベンチマークのコマンド。
- `spec/rules/ABI.md`・`spec/README.md`: ABI-015〜018。
- `_features/README.md`・`_features/GUIDE.md`（D-55 の表、D-65 の委任による決定）・`_features/NC13`・`_features/NC14`（NC12 が提供した形）。
- 別リポジトリ Tsuzuri-Reference: `docs/stdlib/numeric/blas-lapack.md`（新規）、`docs/compiler/native-interop.md`、`docs/index.md`、`docs/stdlib/conventions.md`、`docs/modules/namespaces-and-modules.md`、`docs/modules/imports-and-visibility.md`、`docs/modules/packages.md`。

**変更したファイル**

- コンパイラ: `src/abi.rs`、`src/bindings.rs`、`src/bindings_native.rs`、`src/capabilities.rs`、`src/check.rs`、`src/driver.rs`、`src/llvm.rs`、`src/llvm_abi.rs`、`src/llvm_imports.rs`、`src/stdlib.rs`。
- std: `std/Blas.tz`（新規）、`std/Lapack.tz`（新規）。
- テスト: `tests/ffi_numeric_buffers.rs`（新規）、`tests/blas_lapack.mjs`（新規）、`tests/blas_lapack_reference.c`（新規）、`tests/fixtures/blas_lapack/Main.tz`（新規）、`tests/fixtures/blas_lapack_probes/Probes.tz`（新規）、`tests/conformance/ABI/ABI-015`〜`ABI-018`（新規）、`tests/capabilities.rs`、`tests/fixtures/capabilities/std-table.txt`、`tests/extern_ref_mut.rs`、`tests/host_abi.rs`、`tests/ffi_extensions.mjs`、`tests/ffi_extensions_host.c`、`tests/host_bindings.mjs`、`tests/std_argument_order.rs`、`tests/std_examples.rs`。
- ベンチマーク: `benchmarks/blas/Main.tz`（新規）、`benchmarks/blas/native.c`（新規）、`benchmarks/run-blas.mjs`（新規）。
- そのほか: `.github/workflows/ci.yml`・`targets.yml`（`blas_lapack.mjs`）、`scripts/check-cli-docs.mjs`（`STD_PAGES`）、`vsc/src/core.ts`（`libraryModules`）。

**Copilot のレビュー（PR #157、1 回目。3 件）**

| 指摘 | 対応 |
| --- | --- |
| `Blas` の LP64 の上限の拒否を呼ぶテストがない（表示の文だけ） | `[0, 2147483647]`・`[2147483647, 0]`（要素のないテンソル。通る）と `[0, 2147483648]`・`[2147483648, 0]`（`DimensionTooLarge 2147483648`）の境界のテストを足し、参照実装の `gemm` の呼び出しの数が変わらないことを確かめた |
| `Lapack` の `decompose`・`eigh` が、作業領域の下限が上限を超えると分かる形でも、先に被演算子と因子を確保する（1 つの数を `[32768, 32768]` と見る 0 ストライドの窓で数 GiB） | 下限を複写の前に 128-bit で求めて検査する `workspace` を足した（値が `i64` に収まらなければ `i64` の最大値を報告する）。0 ストライドの窓の境界（`eigh` は 32767、`svd` は 23170、1 行の `[1, 2147483647]`、`[2147483647, 2147483647]`）を、報告する値まで固定した。問い合わせの後の検査は残した。`dsyevd` の整数の作業領域は 32-bit の整数で返るので上限を超えられず、その検査は外した |
| 問い合わせた作業領域が上限を超えたときの拒否を呼ぶテストがない | 参照実装に、問い合わせの答えを差し替える `reference_set_workspace` と、計算の呼び出しを数える `reference_lapack_calls` を足した。3000000000 と `1e300`（`i64` の最大値に飽和）で `svd`・`svd_full`・`eigh` が `DimensionTooLarge` を返し、計算を呼ばないこと、上限以下の答え（100000）はそのまま使うことを確かめた |

対応の後: `node tests/blas_lapack.mjs target/debug/tsuzuri` は参照実装 19 件（共通 13 件と参照実装だけの 6 件）と Accelerate 13 件を `-O0`・`-O3` で通過。`tsuzuri test --doc std --filter Lapack` 5 件、`cargo test --locked --test std_argument_order --test std_examples --test capabilities --test formatter --test effects_alloc_conservative --test kg --test loop_growth` 通過。

**Copilot のレビュー（PR #157、2 回目。2 件）**

| 指摘 | 対応 |
| --- | --- |
| `benchmarks/run-blas.mjs` は「交互に実行する」と書きながら、Tsuzuri のプログラムを全部実行してから C のプログラムを実行していた（機械の負荷の違う時間帯を比べる） | 1 巡ごとに 2 つのプログラムを 1 回ずつ実行する形に直した（数えない 1 巡のあとに N 巡） |
| 記録の variant（`blas`・`lapack`・`c`）にライブラリの名前がなく、Accelerate と OpenBLAS の記録が同じ鍵になって、ライブラリの違いをコンパイラの改善・劣化と読みうる | ライブラリに依る variant に名前を足した（`blas-accelerate`・`lapack-accelerate`・`c-accelerate`。`linalg` はそのまま） |

直した後に測り直し、`docs/benchmarks.md` の表を置き換えた（`Linalg` との比は 22〜109 倍と 7.0〜10.7 倍。以前の 24〜106 倍・7.0〜10.8 倍と結論は同じ）。

**Copilot のレビュー（PR #157、3 回目。未解決の指摘なし）**

概要に「対応する数値のバッファの型と共有の配列の入力についての文書の主張が、実装の制限と ABI の要件に合わない」という注意があった（行への指摘はなし）。文書・規則・コメントが「すべての数値型」「すべての整数型」と書いていた所を、「8〜64 bit の整数型と `f32`・`f64`」に改め、`i128`・`i128u`・`f16`・`f128`・10 進浮動小数点が要素にならないことと、`export def` へ渡すポインターの整列の要件（合わなければ境界検査のトラップ）を明記した。`tests/ffi_numeric_buffers.rs` の拒否の例に `i128u`・`f128`・`d64`（`extern`）と `i128`・`f128`・`d64`（`export`）を足した（拒否は 26 例）。ABI-015・ABI-017 の文も同じ言い方に直した。
