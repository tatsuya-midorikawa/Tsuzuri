# F19: `Simd` マスクのビットマスク抽出（`Simd.to_bitmask`）・`any`/`all` のベクトルリダクション下降・`Simd.load`/`store` 境界検査除去

| 項目 | 内容 |
| --- | --- |
| ID | F19 |
| 優先度 | P1（デリミタ探索・字句解析・プロトコルパーサの SIMD ループの命令数を数分の一に削減し位置特定を O(1) 命令化する） |
| 規模 | M |
| 依存 | [F04](_completed/F04-portable-simd-types.md), [F12](_completed/F12-bounds-check-elimination.md), ([PR10](../_perfs/PR10-bounds-check-assert-mask-and-field-length.md)) |
| 後続 | – |
| 関連 | [F03](_completed/F03-wasm-simd128.md), [F08](_completed/F08-wide-simd-multiversioning.md), [PR05](../_perfs/_completed/PR05-utf-simd.md), [PR09](../_perfs/PR09-collection-length-nonnegative-facts.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roc-redis` を参考にした Redis デコーダの SIMD 行終端スキャンと ARM64 逆アセンブル検証から起票） |
| 承認 | 要確認（新規組み込み名 `Simd.to_bitmask` と戻り値型 `i32u`、およびマスク論理演算の案内・記法の確定） |
| 改善する劣位 | `Simd.any`/`all` が 16〜32 連の `extractelement` スカラー連鎖として出力されて複合条件で 18 命令に膨張し、一致レーン番号を即座に得る `to_bitmask` がなく、アンロール済み `Simd.load` の重複境界検査も消えない |
| 主な影響ファイル | `src/llvm_simd.rs`, `src/check/builtins.rs`, `src/ranges.rs`, `src/effects.rs`, `src/pinned_rules.rs`, `tests/simd.rs`, `tests/simd.mjs`, `tests/wasm_simd.mjs`, `tests/bounds_checks.rs`, `docs/language.md`, `docs/architecture.md` |

## 目的

1. `Simd.any`・`Simd.all` の LLVM 下降をスカラー抽出ループから `@llvm.vector.reduce.or`・`@llvm.vector.reduce.and` へ置き換え、複合マスク判定でも最小のベクトル水平リダクション命令（ARM64 `umaxv`/`uminv`、x86 `ptest`/`pmovmskb`、WASM `v128.any_true`/`all_true`）が確実に選ばれるようにする。
2. マスクの各レーンの真偽を符号なし整数のビット列（レーン $i$ → ビット $i$）へ変換する **`Simd.to_bitmask`** を追加し、`Int.trailing_zeros` と組み合わせて最初／最後の一致位置をスカラー尾ループなしで即座に求められるようにする。
3. `src/ranges.rs` の境界検査除去を `Simd.load`・`Simd.store`（連続 `lanes` 要素アクセス）へ拡張し、64 バイト展開ループ等の重複境界検査を安全に消去する。

## 現状

- **実測された性能劣化（9.24× 差）**: Redis の RESP 行スキャンで `Simd.any (Simd.eq v cr) || Simd.any (Simd.eq v lf)` と素直に書いたところ、`src/llvm_simd.rs`（536〜555 行）が `<16 x i1>` から 16 個の `extractelement` + `or i1` チェーンを生成し、かつ `||` が短絡基本ブロックに分かれた結果、ARM64 `-O3` で 16 バイトごとに `umaxv`×2・スタック定数ロード＋`and.16b`＋`ext`＋`zip1`＋`addv.8h`・`fmov`×3 の **18 命令**に膨張し、`decode_simple_4k_x10` が **22,344 ns（`redis-rs` の 4.01× 低速）** となった（手動で `Simd.select` 合成＋64B 展開に書き換えると **2,419 ns＝9.24× 高速化**）。
- **`to_bitmask` の不在**: `roc-redis` は `mask.to_bitmask()` + `count_trailing_zero_bits()` で一致オフセットを 1 ステップで得ているが、Tsuzuri の `Simd` にはビットマスク抽出がないため、16B/64B チャンクでヒットした後に再度 1 バイトずつスカラー尾ループを走らせる必要があった。
- **アンロール時の重複境界検査**: `while count + 64 <= limit`（`limit <= chunk.length - start`）の中で `Simd.load chunk (start + count + 0/16/32/48)` を 4 回呼ぶと、ARM64 アセンブリ上に 4 回とも `cmp + b.hi trap` が残存していた。

## 仕様（案）

- **1. `Simd.to_bitmask :: SimdMask<'a> => 'a -> i32u`**（`Simd` は既存の数値・ベクトル免除規約に従う）：
  - レーン数 $L \in \{2, 4, 8, 16, 32\}$ のマスク型 `'a` に対し、レーン $i \in [0, L)$ が `true` なら第 $i$ ビット（`(1i32u <<< i)`）が `1`、`false` なら `0` となり、$L < 32$ の上位ビット `[L, 32)` はすべて `0` である `i32u` を返す。
  - リトルエンディアン／全 5 ホスト／WebAssembly（simd128 有効・無効の両方）でビット番号とレーン番号の対応が **100% 同一**であることを保証する（LLVM IR では `bitcast <L x i1> %mask to iL`（＋$L < 32$ なら `zext iL ... to i32`）で表現でき、x86 では `pmovmskb`/`movmskps`、WASM simd128 では `*.bitmask`、ARM64 でも定数重みまたはシフト合成へ下降する。ARM64 の生成命令品質は実機逆アセンブルで確認し、必要なら最適パターンを選ぶ）。
  - 効果: `@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`・`pure`。
  - あわせて `docs/language.md`・`tsuzuri guide std Simd` に、マスク同士のビット論理演算（`m1 ||| m2`・`m1 &&& m2`・`~~~m1` が既に使える場合はその明記、未対応の場合は `SimdMask` への論理演算対応）を整理して案内する。
- **2. `Simd.any`・`Simd.all` の LLVM リダクション下降**:
  - `src/llvm_simd.rs` で `call i1 @llvm.vector.reduce.or.v{L}i1(<{L} x i1> %arg0)` および `@llvm.vector.reduce.and.v{L}i1(<{L} x i1> %arg0)` を発行する（`unique_declarations` で宣言重複を排除）。
- **3. `Simd.load`・`Simd.store` の境界検査除去**:
  - `src/ranges.rs`（および [PR09](../_perfs/PR09-collection-length-nonnegative-facts.md) / [PR10](../_perfs/PR10-bounds-check-assert-mask-and-field-length.md) の区間解析）で、`Simd.load slice offset` / `Simd.store slice offset vec` について `0 <= offset` かつ `offset + lanes <= slice.length` が静的に証明できるときは `SimdLoad` / `SimdStore` 内の `guard(..., TrapKind::BoundsCheck)` を省略する（証明できない場合は従来どおり全レーン境界検査を維持）。

## 設計

1. `src/llvm_simd.rs` の `SimdAll` / `SimdAny` を `@llvm.vector.reduce.and` / `or` へ変更し、ARM64・x86-64・WASM（simd128 あり／なし）での出力命令を確認する。
2. `src/check/builtins.rs` に `SimdToBitmask` を追加し、`L = 2, 4, 8, 16, 32` 全マスク型での下降（`bitcast <L x i1> to iL` + `zext`、またはターゲット最適 IR）を実装する。
3. `src/ranges.rs` に SIMD アクセス幅 `lanes` の範囲証明フックを追加し、`SimdLoad`/`SimdStore` の emitter から参照する。
4. `docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- 全マスク型（`mask8x16`, `mask8x32`, `mask16x8`, `mask16x16`, `mask32x4`, `mask32x8`, `mask64x2`, `mask64x4`）で、全ゼロ・全 1・単一レーン $i$ のみ `true`（$i = 0 \dots L-1$）・ランダムパターンに対する `Simd.to_bitmask`・`Simd.any`・`Simd.all` の結果が native（arm64 / x64）および WASM（既定スカラー／`--wasm-feature simd128`）の `-O0`・`-O3` で完全一致することを検証する。
- ARM64 / x86-64 `-O3` 逆アセンブルで `Simd.any` に `addv` ビットマスク回り道が出ないこと、および `count + 64 <= arr.length` ループ内の 4 連 `Simd.load` から境界検査 `brk`/`ud2` が消えることを確認する。
- 範囲外オフセット（`offset = -1`、`offset = len - lanes + 1`、`len < lanes`）の `Simd.load` / `Simd.store` が引き続き確実に `BoundsCheck` でトラップする負例テストを実行する。

## 受け入れ条件

- [ ] `Simd.to_bitmask` が全 8 マスク型・全ホスト・WASM（simd128 有無とも）でレーン番号通りの `i32u` ビットマスクを返す。
- [ ] `Simd.any`・`Simd.all` が `@llvm.vector.reduce.or` / `and` に下降し、複合条件スキャンで退行命令列が出ない。
- [ ] 静的に範囲内と証明できる `Simd.load` / `Simd.store` の境界検査が除去され、範囲外ケースは従来どおりトラップする。
- [ ] `docs/language.md`・`Tsuzuri-Reference` が更新されている。

## 対象外

- シャッフル・テーブルルックアップ（`pshufb` / `tbl`）組み込み（必要なら別チケットで検討）。
