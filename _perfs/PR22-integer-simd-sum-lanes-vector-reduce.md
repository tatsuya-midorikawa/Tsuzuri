# PR22: 整数ベクトル `Simd.sum_lanes` の `@llvm.vector.reduce.add` 直接下降

| 項目 | 内容 |
| --- | --- |
| ID | PR22 |
| 分類 | 実行速度（SIMD 水平加算コード生成） |
| 優先度 | P1（最小のコンパイラ変更で全整数ベクトルの水平和を単一ハードウェア命令に縮退し、実測 2.2 倍高速化する） |
| 規模 | S |
| 依存 | [F04](../_features/_completed/F04-portable-simd-types.md), [F03](../_features/_completed/F03-wasm-simd128.md), ([F08](../_features/_completed/F08-wide-simd-multiversioning.md)), ([D05](../_features/_completed/D05-fma-ordered-reductions.md)) |
| 後続 | – |
| 関連 | [F19](../_features/_completed/F19-simd-bitmask-reduction-and-bounds.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roc-regex` を参考にした正規表現エンジンの ARM64 逆アセンブル検証と `src/llvm_simd.rs` 調査から起票） |
| 承認 | 不要（整数モジュロ加算の結合律により観測される値・オーバーフロー挙動・評価順序の意味論を 1 bit も変えない内部下降最適化） |
| 改善する劣位 | `src/llvm_simd.rs` の `SimdSum`（`Simd.sum_lanes`）が整数ベクトルに対しても 16〜32 連の `extractelement`＋スカラー `add` 連鎖を生成し、ARM64 `-O3` で `addv.16b` 単一命令にならず `umov.b`×8＋スカラー加算列（2.2× 低速）に退化する |
| 主な影響ファイル | `src/llvm_simd.rs`, `tests/simd.rs`, `tests/simd.mjs`, `tests/wasm_simd.mjs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/simd`、および `i8ux16` / `i8ux32` / `i32x4` / `i32x8` の `Simd.sum_lanes` マイクロベンチマーク（native `-O3`・`-O0` および WASM `-O3`） |

## 目的

[F19](../_features/_completed/F19-simd-bitmask-reduction-and-bounds.md)（`Simd.any`・`Simd.all` の `@llvm.vector.reduce.or`/`and` 化）では対象外となっている **`Simd.sum_lanes`（`SimdSum`）の整数ベクトル経路**を `@llvm.vector.reduce.add.<ty>` へ置き換え、浮動小数点ベクトルの厳密な左結合丸め順序を 100% 維持したまま、整数ベクトルの水平和をハードウェアの水平加算命令（ARM64 `addv`、x86 `psadbw`/`phaddd` 等）へ最短命令数で下降させる。

## 現状

- `src/llvm_simd.rs`（553〜575 行）の `SimdSum` は、浮動小数点・整数の区別なくレーン `0` から `lanes - 1` まで `extractelement` と 2 項 `add` / `fadd` を直列に並べるコードを生成している。
- Apple M1 Max（Apple Clang 21、`-O3`）で `i8ux16` に対する `Simd.sum_lanes` の逆アセンブルと速度を計測したところ、`extractelement` 16 連の `i8` ラップ加算が LLVM バックエンドで `addv.16b` に再合成されず、`umov.b` × 4 ＋ `zip1.8b` ＋ `fmov` ＋ 多段 `orr`/`add` に展開され、256 KB 走査あたり **57.6 µs**（手動分割抽出の **26.3 µs 比 2.19× 低速**）を要していた。

## 仕様（案）

- **1. 整数ベクトル（`SimdKind::Signed | SimdKind::Unsigned`、全幅 `i8x16`〜`i64ux4`）**:
  - `call {scalar} @llvm.vector.reduce.add.v{lanes}i{bits}({ty} %arg0)` を発行し、`self.globals.declarations` に宣言を登録する（`unique_declarations` で重複排除）。
  - Tsuzuri の整数 SIMD 演算はレーンビット幅での 2 の補数モジュロ折り返しであり、トラップを持たず厳密に結合的・可換であるため、どの加算木で縮約しても全 5 ホストおよび WebAssembly（スカラー／`simd128`）で **1 bit の差もなく完全に同一の整数値**になる。
- **2. 浮動小数点ベクトル（`SimdKind::Float`: `f16x8`, `f16x16`, `f32x4`, `f32x8`, `f64x2`, `f64x4`）**:
  - **従来どおり一切変更しない**（[D05](../_features/_completed/D05-fma-ordered-reductions.md) および `docs/language.md` の「レーン 0 を初期値とし、1, 2, ... の昇順で各レーンの値を厳密に加算します（浮動小数点における恣意的な再結合は一切使用されません）」という契約を厳守するため、`reassoc` なしの `@llvm.vector.reduce.fadd` か既存の `extractelement` 直列 `fadd` を維持する）。

## 設計

1. `src/llvm_simd.rs` の `SimdSum` 分岐で `vector.kind != SimdKind::Float` を判定し、`@llvm.vector.reduce.add.v{lanes}i{bits}` を発行する。
2. `crates/tsuzuri-fast-backend`（`--backend fast`）が `@llvm.vector.reduce.add.*` に対応しているか確認し、未対応であれば `fast` バックエンド側に同 intrinsic のハンドラを追加する。

## テスト計画

- 全整数 SIMD 型（`i8x16`, `i8ux16`, `i16x8`, `i16ux8`, `i32x4`, `i32ux4`, `i64x2`, `i64ux2` および 256-bit 8 型）で、レーン合計が要素型幅でオーバーフロー折り返しする入力（例: 全レーン `255ubyte`、符号付き `MIN`/`MAX` 混在）を含むテストを native（ARM64 / x86-64）・WASM（スカラー / `simd128`）・`--backend fast` の `-O0`・`-O3` で検証する。
- 浮動小数点ベクトル（`f16x8`, `f32x4`, `f64x2` 等）の非結合的入力（`[1e20, -1e20, 1.0, 0.0]`・NaN・`-0.0`）で既存の厳密左結合結果が 1 bit も変わらないことを確認する。
- ARM64 `-O3` 逆アセンブルで `i8ux16` / `i16ux8` / `i32x4` の `Simd.sum_lanes` が `addv` 命令へ下降することを確認する。

## 受け入れ条件

- [ ] 全 16 種の整数 SIMD 型で `Simd.sum_lanes` が `@llvm.vector.reduce.add` に下降し、native・WASM・`--backend fast` の全環境でラップアラウンド結果が完全一致する。
- [ ] 浮動小数点 SIMD 型の `Simd.sum_lanes` の丸め順序・NaN・符号付きゼロの挙動と IR が一切変わらない。
- [ ] intrinsic 宣言重複がなく（`unique_declarations`）、IR 出力が決定的である。

## 対象外

- 浮動小数点ベクトルの並列木リダクション（数値再結合禁止原則に反するため行わない）。
