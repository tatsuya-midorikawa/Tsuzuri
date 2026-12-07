# F20: `Simd` の整数飽和加減算・レーン単位 `min`/`max`・16 バイトテーブル参照 `Simd.swizzle`

| 項目 | 内容 |
| --- | --- |
| ID | F20 |
| 優先度 | P2（スライド窓更新・ヒストグラム・SIMD Huffman 復号・Base64／varint／JSON 分類カーネルの命令数を大幅に削減する） |
| 規模 | M |
| 依存 | [F04](_completed/F04-portable-simd-types.md), [F03](_completed/F03-wasm-simd128.md), ([F08](_completed/F08-wide-simd-multiversioning.md)), ([F19](_completed/F19-simd-bitmask-reduction-and-bounds.md)) |
| 後続 | – |
| 関連 | [D04](_completed/D04-integer-intrinsics.md), [PR05](../_perfs/_completed/PR05-utf-simd.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roc-deflate` を参考にした DEFLATE 実装の `Matchfinder` SIMD スライド窓実験と `src/llvm_simd.rs` 調査から起票） |
| 承認 | 要確認（公開組み込み名 `Simd.saturating_add` / `saturating_sub` / `min` / `max` / `swizzle` と浮動小数点 `min`/`max` の扱いの確定） |
| 改善する劣位 | `Simd` に飽和加減算・レーン単位 `min`/`max`・バイトシャッフル（`tbl` / `pshufb` / `i8x16.swizzle`）がなく、DEFLATE の 32K 窓リベース等で比較＋減算＋`select` の複数命令への迂回を強いられる |
| 主な影響ファイル | `src/check/builtins.rs`, `src/llvm_simd.rs`, `src/effects.rs`, `src/pinned_rules.rs`, `tests/simd.rs`, `tests/simd.mjs`, `tests/wasm_simd.mjs`, `docs/language.md`, `docs/architecture.md` |

## 目的

[F19](_completed/F19-simd-bitmask-reduction-and-bounds.md)（`Simd.to_bitmask`・`any`/`all` リダクション・`load`/`store` 境界検査除去）に続き、圧縮・コーデック・文字列／画像処理のホットカーネルでハードウェアが 1 命令で備えている主要ベクトル演算を `Simd` モジュールに追加する。

1. 整数ベクトルの飽和加算・飽和減算（**`Simd.saturating_add`**・**`Simd.saturating_sub`**）。
2. 整数ベクトルのレーン単位最小値・最大値（**`Simd.min`**・**`Simd.max`**、および水平リダクション **`Simd.reduce_min`**・**`Simd.reduce_max`**）。
3. 16 バイトベクトルの並列テーブル参照／バイトシャッフル（**`Simd.swizzle`**）。

## 現状

- `src/check/builtins.rs`（279〜298 行）の `Simd` 組み込みは基本比較・加減乗除・`select`・`sum_lanes` のみで構成されている。
- DEFLATE の LZ77 ハッシュ鎖・二分木マッチファインダ（`Matchfinder.tz` / `BtMatchfinder.tz`）では、32 KiB ごとの窓スライドで数万個の `u16` オフセット配列から一括で `32768i16u` を飽和減算（0 未満は 0 にクランプ）する。C の `libdeflate` や `zlib-ng` は ARM NEON `uqsub.8h`／x86 SSE2 `psubusw`／AVX2 `vpsubusw` 1 命令で処理するが、Tsuzuri では `Simd.gt` + `-` + `Simd.select` で書く必要があり命令数が増える。
- また [F19](_completed/F19-simd-bitmask-reduction-and-bounds.md) で将来の別チケット候補として残されたバイト単位シャッフル（`tbl` / `pshufb` / `swizzle`）がないため、ニブル（4-bit）表引きによる高速文字分類、varint デコード、SIMD Huffman／Base64 変換をポータブルに記述できない。

## 仕様（案）

すべて `@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`・`pure` とし、全 5 ホストおよび WebAssembly（既定スカラー／`--wasm-feature simd128`）で **1 bit の差もなく完全に同一の結果**を保証する：

1. **整数飽和加減算（`SimdInt<'a>` 制約: 全符号付き・符号なし整数ベクトル型 `i8x16`〜`i64ux4`）**:
   - `Simd.saturating_add :: SimdInt<'a> => 'a -> 'a -> 'a`
   - `Simd.saturating_sub :: SimdInt<'a> => 'a -> 'a -> 'a`
   - LLVM 下降: 符号なしは `@llvm.uadd.sat.<ty>` / `@llvm.usub.sat.<ty>`、符号付きは `@llvm.sadd.sat.<ty>` / `@llvm.ssub.sat.<ty>` を発行する（ARM64 `uqadd`/`uqsub`/`sqadd`/`sqsub`、x86 `paddusb`/`psubusw` 等、WASM simd128 `*.add_sat_*`/`*.sub_sat_*`、64-bit レーンも LLVM が正確な飽和コードへ展開）。
2. **レーン単位 `min` / `max`（および水平 `reduce_min` / `reduce_max`）**:
   - 整数ベクトル（`SimdInt<'a>`）: `@llvm.umin` / `@llvm.umax` / `@llvm.smin` / `@llvm.smax`（および `@llvm.vector.reduce.{umin,umax,smin,smax}`）へ直結する。
   - 浮動小数点ベクトルまで対象に含めるか否か: **NaN 伝播と `+0.0` / `-0.0` の順序規則（`AGENTS.md` の数値不変条件）** を絶対に壊さないこと！x86 の `minps` と ARM64 の `fminnm` / `fmin` と WASM の `f32x4.min` は NaN・`-0.0` のハードウェア挙動が異なるため、`Simd.min`/`max` はまず `SimdInt<'a>` 専用（または浮動小数点は `Math.min`/`max` と完全一致する明示列のみ）として 5 ホスト＋WASM 間の乖離をゼロにする。
3. **16 バイトテーブル参照 `Simd.swizzle :: i8ux16 -> i8ux16 -> i8ux16`**:
   - 引数 `(table, indices)` に対し、各レーン $k \in [0, 16)$ で `idx = indices[k]` が `0 <= idx < 16` なら `table[idx]`、**`idx >= 16` なら決定的に `0i8u`** を返す。
   - この仕様は **WebAssembly `i8x16.swizzle` および ARM64 `tbl.16b` のハードウェア動作とそのまま 100% 一致**する！
   - x86-64（SSSE3 `pshufb`）では、`pshufb` が最上位ビット `idx >= 128` のみゼロ化し `16 <= idx < 128` では下位 4 ビットを読んでしまうハードウェア差があるため、`idx >= 16` を検出してマスク（例: 飽和加算 `paddusb(indices, splat(112))` で `16..255` をすべて `>= 128` に押し上げてから `pshufb` する定番の 2 命令イディオム！）することで、**x86・ARM64・WASM 全環境で 100% 同一出力**をわずか 1〜2 命令で達成する。

## 設計

1. `src/check/builtins.rs` に整数専用マーカー制約 `SimdInt`（または既存 `SimdNumeric` との整理）と新規組み込みを登録する。
2. `src/llvm_simd.rs` に `@llvm.{u,s}{add,sub}.sat`、`@llvm.{u,s}{min,max}`、`SimdSwizzle`（ターゲット別の最適安全 IR またはポータブル抽出／命令列）を実装し、`unique_declarations` で intrinsic 宣言重複を防ぐ。
3. `docs/language.md`・`Tsuzuri-Reference`（`simd.md`）を更新する。

## テスト計画

- 全整数 SIMD 型（8/16/32/64-bit × 符号有無 × 128/256-bit）で、`0`, `1`, `MAX`, `MIN`, `MAX - 1`, `MIN + 1` の全組み合わせに対する `saturating_add`・`saturating_sub`・`min`・`max`・`reduce_min`・`reduce_max` がスカラー `Int.saturating_*` / `Int.min` / `Int.max` と全レーン完全一致することを native / WASM（simd128 有無とも、`-O0` / `-O3`）で検証する。
- **ホスト間一致の最重要テスト（`Simd.swizzle`）**: `indices` に `0..15` だけでなく **`16`, `17`, `31`, `127`, `128`, `255`（特に x86 `pshufb` と ARM `tbl` が素のままでは食い違う `16..127` の値！）** を含めたテストケースを作成し、ARM64・x86-64・WASM（スカラー／simd128）のすべてで `0i8u` になることを検証する。
- ARM64 / x86-64 `-O3` 逆アセンブルで `i16ux8` / `i16ux16` の `saturating_sub` が `uqsub` / `vpsubusw` 単一命令になることを確認する。

## 受け入れ条件

- [ ] `Simd.saturating_add`・`saturating_sub`・`min`・`max`（および `reduce_min`/`max`）が全整数 SIMD 型・全ホスト・WASM で単一 intrinsic に下降しスカラー仕様と完全一致する。
- [ ] `Simd.swizzle` が `indices` の全範囲 `0..=255`（特に `16..=127`）で ARM64・x86-64・WASM 間の差異ゼロで動作する。
- [ ] intrinsic 宣言重複がなく（`unique_declarations`）、IR 出力が決定的であり、`docs/language.md`・`Tsuzuri-Reference` が更新されている。

## 対象外

- ターゲット間で NaN / `-0.0` 挙動が異なる緩い浮動小数点 `fast_min` / `fast_max`。
