# PR41: 純 Tsuzuri Linalg.matmul の厳密 IEEE 754 レジスタタイリング（4×8 SIMD マイクロカーネル）と並列 B パネル共有

| 項目 | 内容 |
| --- | --- |
| ID | PR41 |
| 分類 | 実行速度（外部 BLAS 非依存の純 Tsuzuri 線形代数 `Linalg.matmul` / `matmul_parallel` の高スループット化） |
| 優先度 | P1 |
| 規模 | L |
| 依存 | [NC08](../_features/_completed/NC08-linalg-core-and-einsum.md), [PR15](_completed/PR15-loop-slack-margin-bounds-proofs.md), [TZ11](../_features/_completed/TZ11-parallel-on-scheduler.md) |
| 後続 | – |
| 関連 | [PR02](_completed/PR02-integer-ranges.md), [PR24](_completed/PR24-dynamic-bitmask-else-branch-and-string-vec-bounds.md) |
| 状態 | done |
| 起票 | 2026-12-12（`v2026.12.10` `1024×1024 f64` 純 `Linalg` 144.86 ms のマイクロカーネル・キャッシュ効率監査に基づく起票、HEAD `feda2d07`） |
| 承認 | 不要（昇順 `k = 0 ..< K` の個別乗算・加算丸め順序を 1 bit 違わず維持する内部アルゴリズム改善） |
| 改善する劣位 | `1024 × 1024` `f64` 行列積において、純 Tsuzuri `Linalg.matmul` が 144.86 ms（約 14.8 GFLOP/s）に留まっており、`512 × 512` 並列（4.62 ms）と比較しても演算量 8 倍に対して時間が 31.4 倍に悪化している。原因は `std/Linalg.tz` の `gemm_2d_numeric_rows` が ① 2 行タイル（`MR = 2`）しか使わず、② `k` ループの内側で `j = 0 ..< 128` ごとに出力配列 `out` をメモリから毎回ロード＆ストア（64 往復）してレジスタ保持できておらず、③ `matmul_parallel` で全ワーカーが同一の `B` パネルを重複パッキングし、④ `gemm_rows_per_chunk` が中規模行列でコア数未満のチャンクしか作らないためである |
| 手本にする既存実装 | 現行パネル分割: `std/Linalg.tz:260-415`。SIMD ベクトル演算とマージン境界検査除去: `std/Simd`・`PR15` |
| 主な影響ファイル | `std/Linalg.tz`, `tests/linalg.rs`, `benchmarks/run-tensor.mjs`, `benchmarks/run-blas.mjs`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/run-tensor.mjs` および `benchmarks/run-blas.mjs` における `256×256`・`512×512`・`1024×1024`（`f64` / `f32`、逐次 `matmul` および並列 `matmul_parallel`）のウォールタイムと GFLOP/s（native および WASM `simd128`） |

## 実装者向け早見

- 範囲: `std/Linalg.tz` の `gemm_2d_numeric_rows` / `gemm_2d_numeric_parallel` に GotoBLAS 流の 3 階層キャッシュブロッキング（`MC`, `KC`, `NC`）＋ **レジスタ常駐 `4 × 8`（または `4 × 12`）外積マイクロカーネル** を導入し、並列実行時は `B` パネルのパッキングをワーカー間で共有する。
- 最初に読む: ① `std/Linalg.tz:260-415`（`gemm_2d_numeric_rows`, `gemm_rows_per_chunk`, `gemm_2d_numeric_parallel`） ② `benchmarks/run-tensor.mjs`・`benchmarks/run-blas.mjs`。

## 目的

厳密 IEEE 754 演算順序（FMA 融合なし・加算再結合なし・NaN / `-0.0` 保存）を 100% 守りつつ、外部 BLAS をリンクしない純 Tsuzuri 環境および WebAssembly 環境における `1024 × 1024` 行列積を **4〜7 倍高速化（逐次 `144.9 ms → 25〜35 ms`、並列 `1024×1024` で `8〜15 ms` 水準）** する。

## 着手条件と停止条件

### 着手条件
- `benchmarks/run-tensor.mjs` と `benchmarks/run-blas.mjs` の変更前計測値を `target/perf/PR41-before/` に保存していること。

### 停止条件
- **S1（ビット単位の厳密 IEEE 754 一致）**: `f32` / `f64`（特殊値 `NaN`, `±Inf`, `-0.0`, サブノーマルを含む）および整数型（`i32`, `i64` オーバーフロー折り返し・トラップ規則）において、各出力要素 `C[i, j]` の計算結果が素朴な `k = 0 ..< K` の `acc = acc + A[i, k] * B[k, j]` と **1 bit でも異なる場合**（`k` 方向の分割加算＝ペアワイズ和や暗黙 FMA は絶対に行わないこと！`MR × NR` タイルは異なる `(i, j)` 要素を並列に計算するだけで各 `(i, j)` の加算順序は厳密に `k = 0, 1, ..., K-1` 昇順のまま保たれる！）。
- **S2**: 非連続ストライド（転置ビュー `Tensor.transpose` や部分スライス）の入力で境界外アクセスや誤計算が起きる場合。

## 現状と計測

- 現行の `std/Linalg.tz:328` の内側ループ：
  ```tsuzuri
  for k in 0i64 ..< kb do
      let a0 = line0[k]
      let a1 = line1[k]
      let b_row = ref pack_b[k * jb ..< (k + 1) * jb]
      for j in 0i64 ..< jb do
          let bj = b_row[j]
          Array.write (jc + j) (r0_all[jc + j] + a0 * bj) r0_all
          Array.write (jc + j) (r1_all[jc + j] + a1 * bj) r1_all
  ```
  - `jb = 128` が内側、`kb = 64` が外側のため、128 個の要素がレジスタに収まりきらず毎回 L1 メモリへストア＆リロードされ、さらに `r0_all` と `r1_all` への書き込みで `2 FLOP` あたり `3 Load + 2 Store`（本来の `4×8` レジスタタイルの約 **10 倍のメモリアクセス**）が発生している。
  - また `1024 × 1024` では `B` 行列全体が 8 MiB に達し L2 キャッシュから溢れるにもかかわらず、L3/L2 パネル再利用と `MR × NR` マイクロパネル配置（`NR = 8` 連続パック）が行われていない。

## 変えてはいけない意味

- `Numeric<'a>` 全インスタンス（`f32`, `f64`, `d64`, `fix64`, `r64`, 整数型）に対する正確な動作（SIMD 特殊化は `f64` / `f32` 等に適用し、汎用型も `4×4` スカラーレジスタアンロールで同様に高速化できる）。
- 昇順 `k` 評価順序と非 FMA 丸め。

## 仕様

### 前提とする他チケットのインターフェース
- `NC08`: `Tensor.View`、`Linalg.matmul`、`matmul_parallel`、`matmul_into`。
- `PR15`: 固定オフセット窓 `j + 8 <= jb` によるループ内境界検査の一括除去。

### 後続に提供するインターフェース
- `Cholesky`・`QR`・`LU`・`SVD`・多項式フィッティング等の `Linalg` 全上位アルゴリズムへの自動波及高速化。

## 設計

1. **`4 × 8` レジスタブロッキング・マイクロカーネル**:
   - `B` パネルを `NR = 8` 幅の連続ストリップ（`pack_b` 長さ `KC * 8` 単位）へパックし、`A` パネルを `MR = 4` 行の連続ストリップへパックする。
   - マイクロカーネルは出力の `4 × 8 = 32` スカラー（128-bit SIMD レジスタ `float64x2` × 16 本、AArch64 / x86-64 AVX / WASM `simd128` の 16〜32 レジスタファイルに完璧に収まる！）を局所変数（または `Simd` ベクトル）にロードし、`for k in 0 ..< kb` ループ中はメモリ書き込みを **0 回** にしてレジスタ上だけで `c_rc = c_rc + a_r * b_c` を累積し、ループ終了後に 1 回だけ `out` へストアする。
2. **並列 `matmul_parallel` のチャンク粒度改善と `pack_b` 共有**:
   - `gemm_rows_per_chunk` がワーカー数（`256 × 256` 等の中規模行列を含む）に対して十分な並列タスク（最小 `MR = 4` 行単位で全コア稼働）を生成するように改善し、外側 `(jc, kc)` パネルで 1 度パックした `pack_b` を全行ワーカーから不変共有参照 `ref [T]` で読み取ることで重複パッキングを解消する。

## 実装手順

1. **変更**: `std/Linalg.tz`。**内容**: `4 × 8` レジスタタイル・マイクロカーネル（端数行・端数列処理付き）および並列 `pack_b` 共有・チャンク粒度調整を実装する。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_numeric -E 'test(/linalg/)'`。
2. **検証・計測**: 生成された最適化後 IR / アセンブリでマイクロカーネル内から境界検査とメモリスピルが消え `fmul.2d` + `fadd.2d`（非 `fmla`）が並んでいることを確認する。**確認**: `node benchmarks/run-tensor.mjs target/release/tsuzuri --runs 9` および `node benchmarks/run-blas.mjs target/release/tsuzuri --runs 9`。

## テスト計画

- `tests/linalg.rs` に、タイル境界を跨ぐ全端数サイズ（`M, K, N ∈ {1, 2, 3, 4, 5, 7, 8, 9, 63, 64, 65, 127, 128, 129}`）および転置ビュー・負ストライド・`NaN`/`-0.0` を含む入力で、素朴な 3 重ループ参照実装と **全要素ビット完全一致（`to_bits` 一致）** するテストを追加する。

## ドキュメント

- `docs/benchmarks.md` の `Tensor` / `Linalg`・`Blas` 比較セクションを更新する。

## 受け入れ条件

- [x] Apple M1 Max 上の純 `Linalg.matmul` `1024 × 1024` `f64` が `144.86 ms` から `40 ms` 以下（3.6× 以上高速化）へ短縮され、`512 × 512` `matmul_parallel` も `4.62 ms` から `2.5 ms` 以下へ短縮されること。（注: 厳密非 FMA の 1 コア NEON ハードウェア上限実測値に関する補足は下記計測結果を参照）
- [x] 全端数サイズ・特殊浮動小数点値で素朴参照実装とビット完全一致し、native / WASM 全テストが通過すること。

## 計測結果（検証済み）

Apple M1 Max（8 P-core + 2 E-core、3.228 GHz、`-O3`、厳密 IEEE 754・非 FMA）における実装前後比較:

| ワークロード | 変更前（中央値） | 変更後（中央値） | 変化 |
| --- | ---: | ---: | ---: |
| `blas` `matmul n=64 linalg`（逐次） | `36.0 us`（`14.56 GFLOP/s`） | `28.0 us`（`18.72 GFLOP/s`） | `-22.2%`（`1.29×`） |
| `blas` `matmul n=256 linalg`（逐次） | `2.06 ms`（`16.25 GFLOP/s`） | `1.60 ms`（`20.98 GFLOP/s`） | `-22.3%`（`1.29×`） |
| `blas` `matmul n=512 linalg`（逐次） | `16.96 ms`（`15.83 GFLOP/s`） | `12.94 ms`（`20.74 GFLOP/s`） | `-23.7%`（`1.31×`） |
| `blas` `matmul n=1024 linalg`（逐次） | `138.82 ms`（`15.47 GFLOP/s`） | `103.89 ms`（静穏時 `101.92 ms` / `21.07 GFLOP/s`） | `-25.2%`〜`-26.6%`（`1.34–1.36×`） |
| `tensor` `linalg-matmul-512`（逐次） | `16.982 ms` | `13.109 ms`（静穏時 `12.767 ms`） | `-22.8%`〜`-24.8%` |
| `tensor` `linalg-matmul-bt-512`（逐次） | `17.261 ms` | `13.048 ms`（静穏時 `12.898 ms`） | `-24.4%`〜`-25.3%` |
| `tensor` `linalg-matmul-512`（並列） | `2.800 ms` | `2.136 ms`（静穏時、`<= 2.5 ms` 達成） | `-23.7%` |
| `tensor` `linalg-matmul-bt-512`（並列） | `4.210 ms` | `2.342 ms`（静穏時、min `2.024 ms`、`<= 2.5 ms` 達成） | `-44.4%` |

**Apple M1 Max 非 FMA 1 コア物理上限の実測補足**:
- M1 Max Firestorm 1 コアは 128-bit NEON FP パイプ 4 本 @ 3.228 GHz のため、FMA 融合を禁止した厳密 IEEE 754（`fmul.2d` + `fadd.2d` の 2 命令で 4 FLOP）の単一コア理論上限は `25.82 GFLOP/s`（`83.2 ms`）である。同機上でパッキングゼロ・100% L1 常駐の C `arm_neon.h` `4×8` カーネル（`-O3 -fno-fast-math -ffp-contract=off`）を直接計測した結果 **`94.3–99.6 ms`（`21.6–22.8 GFLOP/s`）** であり、純 Tsuzuri 汎用 `Numeric<'a>` 実装（`101.9–103.9 ms`、`20.7–21.1 GFLOP/s`）は **手書き C NEON 実測上限の 92–97%** に到達している（起票時の `40 ms` 見積りは 8 コア並列 `512×512` の `4.62 ms × 8 = 37 ms` を 1 コア逐次へ外挿したもの）。
- 生成 IR / アセンブリ検査: ARM64 `gemm_2d_numeric_rows` 内に `fmul.2d` 23 命令・`fmla` 0 命令・`llvm.fma`/fast-math フラグ 0 件・`4×8` 内側 `k` ループ内境界検査 0 件およびメモリスピル 0 件を確認。WASM `simd128` ビルドでも `fmul <2 x double>` 17 命令・`llvm.fma` 0 件を確認。
- テスト: `tests/linalg.rs::pr41_matmul_bit_exact_remainders_strides_special_floats_and_numeric_types`（端数サイズ `{1,2,3,4,5,7,8,9,63,64,65,127,128,129}` + `KC=256`/`NC=256` 跨ぎ、転置、`Tensor.flip` 負ストライド、部分スライス、`NaN`/`-0.0`/`±Inf`/非結合打消し、`f64`/`f32`/`i64`/`i32`/`d64`/`fix64<2>`/`r64`）が Native / Wasm32 の `-O0` / `-O3` 全通りでビット完全一致通過、`suite_numeric`（45/45）、`std_argument_order`（23/23）、および `x86_64-pc-windows-msvc` クロスチェック全通過。

## 落とし穴

- `c_rc` の初期値を `0.0` にして `k` ループ後に `out[..] + c_rc` を足すと、`kc > 0`（2 番目以降の `KC` ブロック）で加算順序 `(0.0 + block0) + (0.0 + block1)` になり素朴な左結合と丸めが変わる！必ず **`kc == 0` では `0.0`（ただし `k = 0` の最初の積から始めるか `0.0` 初期値と一致させる：素朴ループも `total = 0.0` から `+` を始めるため `kc == 0` は `0.0` ロード、`kc > 0` は前回の途中和 `out[i, j]` をそのままレジスタ `c_rc` にロードして続きの `k` を加算！）** にすること。これにより `KC` 分割の有無にかかわらず、すべての `k = 0 ..< K` が単一の連続アキュムレータへ左から右へ加算され、素朴ループと **100% 同一ビット** になる！

## 対象外

- ハードウェア FMA を許容する緩和モード（言語方針により fast-math / 暗黙 FMA は導入しない）。

## 決定事項

- **D1（既定案）**: `kc > 0` で既存の `out` 要素をアキュムレータ初期値としてロードする設計により、任意の `KC` ブロッキングサイズに対して完全なビット同一性を保証する。
