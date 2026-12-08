# F23: SIMD レーン連結バイトシフト `Simd.alignr` と 256-bit 16B 単位シャッフル `Simd.swizzle_lanes16`

| 項目 | 内容 |
| --- | --- |
| ID | F23 |
| 優先度 | P2（Teddy / Fat Teddy マルチパターン検索・スライディングウィンドウ・畳み込みでチャンク境界のスカラーループと命令爆発を解消する） |
| 規模 | M |
| 依存 | [F08](F08-wide-simd-multiversioning.md), [D12](D12-intrinsic-declaration-duplicates.md), ([F19](F19-simd-bitmask-reduction-and-bounds.md)), ([F20](F20-simd-saturating-minmax-and-swizzle.md)) |
| 後続 | – |
| 関連 | [D25](D25-simd-byte-search-memchr-memmem.md), [D27](D27-regex-hybrid-dfa-and-simd-prefilters.md), [PR22](../../_perfs/_completed/PR22-integer-simd-sum-lanes-vector-reduce.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-regex` / Rust `aho-corasick` の Teddy 2〜4 byte 窓シフトおよび AVX2 Fat Teddy 調査と、[F19](F19-simd-bitmask-reduction-and-bounds.md)・[F20](F20-simd-saturating-minmax-and-swizzle.md) の対象範囲精査から起票） |
| 承認 | 確定（`Simd.alignr :: SimdNumeric128<'a> => 'a -> 'a -> i64 -> 'a` と `Simd.swizzle_lanes16 :: i8ux32 -> i8ux32 -> i8ux32`） |
| 改善する劣位 | [F19](F19-simd-bitmask-reduction-and-bounds.md)（`Simd.to_bitmask`）と [F20](F20-simd-saturating-minmax-and-swizzle.md)（16B `Simd.swizzle`）が入っても、(1) 前の 16B チャンク末尾と現在チャンクを跨ぐ `palignr` / `EXT` がないため Teddy 2〜4B 指紋で境界処理コストが残り、(2) 256-bit `i8ux32` での `VPSHUFB`（16B レーン内並列シャッフル）がないため Fat Teddy（最大 16 バケット・32B/step）を組めない |
| 主な影響ファイル | `src/check.rs`, `src/check/builtins.rs`, `src/check/ffi_objc_com.rs`, `src/constants.rs`, `src/polymorph.rs`, `src/polymorph/classes.rs`, `src/llvm_simd.rs`, `src/llvm_cpu.rs`, `src/effects.rs`, `src/pinned_rules.rs`, `tests/simd.rs`, `tests/simd.mjs`, `tests/wasm_simd.mjs`, `docs/language/06-numerics-recursion-abi.md` |

## 目的

[F19](F19-simd-bitmask-reduction-and-bounds.md)（`Simd.to_bitmask`）および [F20](F20-simd-saturating-minmax-and-swizzle.md)（16 レーン `Simd.swizzle :: i8ux16 -> i8ux16 -> i8ux16`）と重複しない直交プリミティブとして、SIMD テキスト・信号・画像処理の中核命令である以下の 2 つを導入する：
1. **`Simd.alignr`（2 ベクトル連結バイト／レーン右シフト：x86 SSSE3 `PALIGNR` / ARM64 NEON `EXT` / WASM `i8x16.shuffle` 1 命令！）**
2. **`Simd.swizzle_lanes16`（`i8ux32` の上下 16B ブロック独立テーブル参照：x86 AVX2 `VPSHUFB` 1 命令 / ARM64 NEON `TBL`×2 命令！）**

## 現状と [F19](F19-simd-bitmask-reduction-and-bounds.md)・[F20](F20-simd-saturating-minmax-and-swizzle.md) との明確な境界

- **[F19](F19-simd-bitmask-reduction-and-bounds.md)・[F20](F20-simd-saturating-minmax-and-swizzle.md) が扱うもの**: マスク抽出 `Simd.to_bitmask`（F19）と 16 レーン 128-bit の `Simd.swizzle`（F20: `i8ux16` 専用で、`idx >= 16` は決定的に `0i8u`）。32 レーン 256-bit シャッフルと 2 ベクトル連結シフトは両チケットに含まれていない。
- **本チケット（F23）が解決する 2 つのギャップ**:
  1. **チャンク跨ぎ窓シフト（`Simd.alignr`）の欠如**:
     - Teddy の 2〜4 バイト指紋検証（`res0 & (res1_shifted_1) & (res2_shifted_2)`）や 1D フィルタでは、「直前の 16B ベクトル `prev` の末尾数バイト」と「現在の 16B ベクトル `curr`」を連結して 1〜15 バイトずらしたベクトルを作る必要がある。
     - `Simd.alignr` がない場合、16B ごとに直前チャンクと重なるオーバーラップ再ロードを行うか、境界用のスカラーループを別途回す必要がある。`PALIGNR` / `EXT` ならレジスタ上の `prev` と `curr` から **追加メモリアクセス 0 回・たった 1 命令**で `prev[15]` と `curr[0..14]` を繋いだベクトルが得られる！
  2. **Fat Teddy 向け 256-bit 16B レーン内シャッフル（`Simd.swizzle_lanes16`）の欠如**:
     - Rust の `aho-corasick`（ひいては `regex` クレート）が多肢リテラル検索で圧倒的に速い理由の一つが AVX2 の **Fat Teddy**（`VPSHUFB ymm` を使い、下位 128-bit にバケット 0..7 のマスク表、上位 128-bit にバケット 8..15 のマスク表を置いて 1 命令で 16 バケット同時判定、あるいは同一 16B 表を上下に複製して 1 ステップ 32 バイトを一気に走査する手法）である。
     - もし仮に 32 要素フルクロスバーの一般 `swizzle(i8ux32, i8ux32)` として定義してしまうと、x86 AVX2 にはレーン跨ぎ 32B シャッフル命令が存在しない（AVX-512 VBMI `VPERMB` が必要）ため、AVX2 で 6〜8 命令に分解されて逆に遅くなる！
     - 一方、**「下位 16B は `table[0..16]` を、上位 16B は `table[16..32]` をそれぞれ `idx & 0x0F`（最上位ビット 1 なら `0`）で引く」16B ブロック局所シャッフル**として仕様を定義すれば：
       - **x86-64 AVX2**: `VPSHUFB ymm` **1 命令**！
       - **ARM64 NEON / WASM SIMD128**: `i8ux32` は内部的に `i8ux16` 2 本のペアなので、下位ペアの `TBL` / `swizzle` と上位ペアの `TBL` / `swizzle` の **ちょうど 2 命令（ペナルティゼロ！）**！
       となり、全アーキテクチャで一切の命令爆発を起こさず最高速にマップできる！

## 仕様（案）

D-59 で `Simd` は数値・演算式モジュールとして免除されているため、既存の `Simd.*` と統一したシグネチャとする：

- **1. `Simd.alignr`（コンパイル時定数シフト量、または `0..=LANES`）**:
  - `i8ux16`（および `i8x16`、または全 128-bit ベクトル型）に対し、2 つのベクトル `(prev, curr)` を連結した 32B 列 `[prev[0], ..., prev[15], curr[0], ..., curr[15]]` からオフセット `k`（`0 <= k <= 16`、コンパイル時定数リテラルまたは [A49](../A49-const-generic-function-specialization.md) 定数）を起点とする 16B `[concat[k .. k + 16]]` を返す。
    - 注意: x86 `PALIGNR(curr, prev, imm)` と ARM `EXT(prev, curr, #imm)` は第 1・第 2 オペランドの順序が逆であるため、Tsuzuri の仕様では **`Simd.alignr prev curr offset`**（左が時間的に前＝低位アドレス `prev`、右が後＝高位アドレス `curr`、`offset = 1` なら `[prev[1], ..., prev[15], curr[0]]`、`offset = 15` なら `[prev[15], curr[0], ..., curr[14]]`）として直感的に定義し、LLVM の `shufflevector <16 x i8> %prev, <16 x i8> %curr, <16 x i32> <i32 k, ..., i32 k+15>` に下降させる！
    - LLVM のバックエンドは連続マスクの `shufflevector` を x86 SSSE3 では `palignr` 1 命令、ARM64 では `ext v0.16b, v0.16b, v1.16b, #k` 1 命令、WASM SIMD128 では `i8x16.shuffle` 1 命令、ポータブルスカラ環境でも正確な抽出へ自動選択する！
    - `offset < 0` または `offset > 16`（および非定数の場合）はコンパイル時に明確な診断で拒否する。
- **2. `Simd.swizzle_lanes16 :: i8ux32 -> i8ux32 -> i8ux32`**:
  - 各レーン `i`（`0..32`）について、`base = (i / 16) * 16` とし、`idx = indices[i]` が `0..16` なら `table[base + (idx as i64)]`、**`idx >= 16` なら決定的に `0ubyte`**（[F20](F20-simd-saturating-minmax-and-swizzle.md) の `Simd.swizzle` 規約と完全統一！）を返す。
  - x86 AVX2 有効ターゲット（`@multiversion` の AVX2 クローン含む、[F08](F08-wide-simd-multiversioning.md)）では `vpaddusb(indices, splat(112))` + `@llvm.x86.avx2.pshuf.b`（[F20](F20-simd-saturating-minmax-and-swizzle.md) と同一の 2 命令イディオム）、ARM64 では上下 16B ごとの `@llvm.aarch64.neon.tbl1` × 2、WASM SIMD128 では `llvm.wasm.swizzle` × 2、汎用ポータブルパスでは正確なレーン選択 IR へ下降させる。

## 設計

1. [F20](F20-simd-saturating-minmax-and-swizzle.md) と範囲外インデックスのゼロ埋め規約（`idx >= 16` で `0ubyte`）を **100% 同一** に揃える。
2. `Simd.alignr` は新しいターゲット固有 intrinsic 宣言すら不要で、純粋な LLVM `shufflevector` 1 命令に下降するため、`D12` の宣言重複リスクがゼロであり、全ホスト・WASM で即座に最適命令になる。
3. `@multiversion`（[F08](F08-wide-simd-multiversioning.md)）と組み合わせた際に AVX2 クローン内で `Simd.swizzle_lanes16` が `vpshufb ymm` になることを確認し、`docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- `Simd.alignr`: `offset = 0, 1, 2, 7, 15, 16` の全境界値について、スカラ参照実装と全 5 ホスト互換＋WASM（`-O0` / `-O3`）で 1 byte の狂いもなく一致することを検証する。
- `Simd.swizzle_lanes16`: 上位 16B と下位 16B に**異なるテーブル**を置いたケース（Fat Teddy の 16 バケット構成）で、索引 `0, 1, 15, 16, 127, 128, 255` の全境界入力が AVX2・ARM64 NEON・WASM・ポータブルフォールバックのすべてで **1 bit 単位で完全一致**することを検証する！
- `-O3` 生成コード検査で ARM64 `ext` / `tbl`、x86-64 `palignr` / `vpshufb` が使われることを確認する。

## 受け入れ条件

- [x] `Simd.alignr` が定数オフセット `0..=16` で動作し、SSSE3 `palignr` / NEON `ext` / WASM `i8x16.shuffle` へ下降する。
- [x] `Simd.swizzle_lanes16` が上下 16B 独立シャッフルとして全ターゲット＋ポータブルフォールバックで完全一致し、AVX2 で `vpshufb ymm`・NEON で `tbl`×2 へ下降する。
- [x] 範囲外シフト量のコンパイル時診断、`sh scripts/check-runtime-includes.sh`、全テスト、および `docs/language.md`（分割章ソース `docs/language/06-numerics-recursion-abi.md`）更新が完了している。

## 対象外

- 128-bit 16 レーンの `Simd.swizzle`（[F20](F20-simd-saturating-minmax-and-swizzle.md) の範囲）および `Simd.to_bitmask`（[F19](F19-simd-bitmask-reduction-and-bounds.md) の範囲）。

## 実装と検証（2026-12-08）

- **型システム・定数オフセット検証**:
  - 128-bit 数値ベクトル型全 11 種（`i8x16`〜`i64ux2`・`f16x8`・`f32x4`・`f64x2`）を対象とする組み込みマーカー型クラス `SimdNumeric128<'a>` を追加し、`Simd.alignr :: SimdNumeric128<'a> => 'a -> 'a -> i64 -> 'a` および `Simd.swizzle_lanes16 :: i8ux32 -> i8ux32 -> i8ux32`（いずれも `@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`・`pure`）を登録した。
  - `src/constants.rs`（`fold_saving`・`fold_single_in_place`）および特殊化後の `src/check/ffi_objc_com.rs` で `Simd.alignr` の直接呼び出し・コンパイル時定数式・`0..=lanes` 範囲を検査し、非定数・範囲外・部分適用・関数値化を `E1005` で拒否したうえで、`Type::Length(offset)` を `BuiltinInstance` に保持させた。
- **コード生成と全ターゲット意味論一致**:
  - `Simd.alignr` は `offset == 0` で `%arg0`、`offset == lanes` で `%arg1`、`1 <= offset < lanes` で連続マスク `shufflevector` 1 命令へ下降させ、新規 intrinsic 宣言ゼロで ARM64 `ext.16b`・x86 `palignr`/`vpalignr`・WASM `simd128` `i8x16.shuffle` 単一命令を生成した。
  - `Simd.swizzle_lanes16` は x86-64 `@cpu ["avx2" | "avx512"]` 版および `--cpu native`（AVX2 対応機）で `@llvm.uadd.sat.v32i8(indices, splat(112))` + `@llvm.x86.avx2.pshuf.b`（`vpaddusb ymm` + `vpshufb ymm` 2 命令）、x86-64 `@cpu ["sse4.2"]` 版で 128-bit `pshufb` × 2、AArch64 で `@llvm.aarch64.neon.tbl1.v16i8` × 2（`tbl.16b` × 2）、WASM `simd128` で `@llvm.wasm.swizzle` × 2、汎用ベースラインおよび `--backend fast` で 16B ブロック単位の範囲マスク選択へ下降させ、全環境でビット単位の一致を確認した。
  - 実機逆アセンブル検証（`target/debug/tsuzuri -O3`、ARM64）: `Simd.swizzle_lanes16` が `tbl.16b` × 2、`Simd.alignr p c 3` が `ext.16b v0, v0, v1, #0x3` 単一命令にコンパイルされることを確認した。
- **実行テスト**:
  - `sh scripts/check-runtime-includes.sh`: 69 ファイル通過
  - `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --lib --bins -- -D warnings`: 通過
  - `cargo nextest run --locked --test suite_numeric -E 'binary(suite_numeric) & test(simd)'`: 10/10 通過
  - `cargo nextest run --locked --test suite_codegen -E 'test(multiversion)'`: 7/7 通過
  - `cargo nextest run --locked --lib -E 'test(guide_std)'`: 8/8 通過
  - `node tests/simd.mjs target/debug/tsuzuri`: generic+scalar WASM / native+simd128 WASM 双方で 1,099/1,099 ケース（`Simd.alignr` の全境界値・チャンク跨ぎ 3B 窓走査、上下別テーブルの `Simd.swizzle_lanes16` 全 `0..=255` 索引を含む）通過（`TSUZURI_BACKEND=fast` でも 1,099/1,099 通過）
  - `node tests/wasm_simd.mjs target/debug/tsuzuri`: `-O0`・`-O3` × `simd128` 有無すべて通過

