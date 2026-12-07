# F19: `Simd` マスクのビットマスク抽出（`Simd.to_bitmask`）・`any`/`all` のベクトルリダクション下降・`Simd.load`/`store` 境界検査除去

| 項目 | 内容 |
| --- | --- |
| ID | F19 |
| 優先度 | P1（デリミタ探索・字句解析・プロトコルパーサの SIMD ループの命令数を数分の一に削減し位置特定を O(1) 命令化する） |
| 規模 | M |
| 依存 | [F04](F04-portable-simd-types.md), [F12](F12-bounds-check-elimination.md), ([PR10](../../_perfs/_completed/PR10-bounds-check-assert-mask-and-field-length.md)) |
| 後続 | – |
| 関連 | [F03](F03-wasm-simd128.md), [F08](F08-wide-simd-multiversioning.md), [PR05](../../_perfs/_completed/PR05-utf-simd.md), [PR09](../../_perfs/_completed/PR09-collection-length-nonnegative-facts.md) |
| 状態 | done |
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
  - 仕様の更新（2026-12-07、委任で決定）: WebAssembly simd128 の 32 レーン（`mask8x32`）だけは `bitcast` を使わず、マスクを `<32 x i8>` へ符号拡張して半分ずつ `@llvm.wasm.bitmask.v16i8` を呼び、上位の半分を 16 ビットずらして結合する。LLVM 23.1 の WebAssembly バックエンドは、256-bit 比較の `bitcast <32 x i1> to i32` を 2 つの `i8x16.bitmask` へ下げる組み合わせでレーン 0〜15 を上位 16 ビットへ置き（`-O3` の E2E で上下が入れ替わった結果を確認）、組み合わせが働かない形では 32 個の `extract_lane` にスカラー化する。純粋な IR で半分に分けても InstCombine が 1 つの `bitcast` へ戻すため、target intrinsic で固定した。simd128 のない WebAssembly とほかのマスク型・ホストは仕様どおり `bitcast`（＋`zext`）。
  - ARM64 の生成命令（委任で決定）: LLVM の既定の下降（16 レーンは定数の重みとの `and.16b`＋`addp.16b`×3＋`umov`、8 レーンは `and`＋`addv.8h`）をそのまま使う。`shrn` によるニブルマスクはレーンあたり 4 ビットの別の形式で、`to_bitmask` の契約（レーン i → ビット i）にはさらに変換が要るため採らない。
  - マスクの論理演算（委任で決定）: `|||`・`&&&`・`^^^`・`~~~` はマスク型で既に使える（`docs/language.md` に既記）。`Simd.any a || Simd.any b` は短絡評価で分岐を残すので、1 回の判定には `Simd.any (a ||| b)` と書くことを文書で案内する（新しい演算は足さない）。
- **2. `Simd.any`・`Simd.all` の LLVM リダクション下降**:
  - `src/llvm_simd.rs` で `call i1 @llvm.vector.reduce.or.v{L}i1(<{L} x i1> %arg0)` および `@llvm.vector.reduce.and.v{L}i1(<{L} x i1> %arg0)` を発行する（`unique_declarations` で宣言重複を排除）。
- **3. `Simd.load`・`Simd.store` の境界検査除去**:
  - `src/ranges.rs`（および [PR09](../../_perfs/_completed/PR09-collection-length-nonnegative-facts.md) / [PR10](../../_perfs/_completed/PR10-bounds-check-assert-mask-and-field-length.md) の区間解析）で、`Simd.load slice offset` / `Simd.store slice offset vec` について `0 <= offset` かつ `offset + lanes <= slice.length` が静的に証明できるときは `SimdLoad` / `SimdStore` 内の `guard(..., TrapKind::BoundsCheck)` を省略する（証明できない場合は従来どおり全レーン境界検査を維持）。
  - 仕様の更新（2026-12-07、委任で決定）: 証明は PR10 の `src/ranges_flow.rs` の歩行に足す。(1) オフセットの区間が `[0, n - lanes]`（`n` は長さの下限）に収まる。(2) オフセットが `b` か `b + c`（`c` は 0 以上のリテラル）で、条件の窓 `0 <= b`・`b + k <= len`（`c + lanes <= k`）が成り立つ。窓は `if` の then 枝・`while` の本体・前の `assert` の `&&` の項 `b <= len - k`・`b < len - k`・`len - b >= k`・`b < len`（とその鏡像）から作る。`b` は不変のローカルか、0 以上のリテラルで始まり `b = b + c` だけで変わり可変で貸されない `let mut` のカウンターで、カウンターの窓は次の代入とループの始まりで終わる。カウンターのすべての `b = b + c` が `c` 以上の余裕の窓の中にあることを歩行で確かめ（`b` が負にならないことの帰納法）、確かめられないカウンターに頼った証明は捨てる。
  - 仕様の更新（委任で決定）: 整数の `+` は折り返すため、テスト計画の `count + 64 <= arr.length` は、`count` が最大値の近くなら `count + 64` が負になって条件を満たし、範囲外の `Simd.load` がトラップしなければならない。そのため `b + k <= len` の形は、`b` の区間が `b + k` の折り返さないことを示すとき（定数の範囲の `for` のカウンターなど）だけ窓にし、引数とカウンターでは同じ意味で折り返さない `b <= len - k` の形を証明する（`count <= arr.length - 64` の 4 連 `Simd.load` の検査が消える）。ループ不変式の推論（`count <= len` の帰納）はこのチケットの範囲外とする。
  - 下降（委任で決定）: 証明した呼び出しは、`$builtin` のラッパーを呼ばず、builtin と同じ `getelementptr inbounds` と `align 1` の `load`／`store` を呼び出しの位置に書く（`unchecked_simd_access`）。`@no_trap` の効果の要約は同じ証明を問い、その呼び出しを `Trap` から外す。知識グラフは以前から `Simd.load` を地点に数えないので変えない。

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

- [x] `Simd.to_bitmask` が全 8 マスク型・全ホスト・WASM（simd128 有無とも）でレーン番号通りの `i32u` ビットマスクを返す（この Mac の AArch64 と WASM で確認。x86-64・Windows・Linux Arm64 は CI の E2E が確かめる）。
- [x] `Simd.any`・`Simd.all` が `@llvm.vector.reduce.or` / `and` に下降し、複合条件スキャンで退行命令列が出ない。
- [x] 静的に範囲内と証明できる `Simd.load` / `Simd.store` の境界検査が除去され、範囲外ケースは従来どおりトラップする（証明できる形は仕様 3 の更新のとおり）。
- [x] `docs/language.md`・`Tsuzuri-Reference` が更新されている（`docs/language.md` は章ファイル `docs/language/05-control-and-expressions.md` を更新し、統合ブランチで `gen-docs` が組み立てる）。

## 対象外

- シャッフル・テーブルルックアップ（`pshufb` / `tbl`）組み込み（必要なら別チケットで検討）。

## 実装と検証（2026-12-07）

- 仕様 1: `Builtin::SimdToBitmask`（`src/check.rs`・`src/check/builtins.rs` の `Simd` の項目の隣、クラス `SimdMask`、結果 `i32u`）。効果は B1（`src/effects.rs`）、位置は `src/pinned_rules.rs` の `Simd` の項目の隣。下降は `src/llvm_simd.rs` の `bitcast <L x i1> to iL`（＋`zext`）。WASM simd128 の 32 レーンだけは `@llvm.wasm.bitmask.v16i8` を半分ずつ呼ぶ（`Globals::wasm_simd128` を足し、builtin を生成する局所の `Globals` へも写す）。この迂回がない版では、`tests/simd.mjs` の simd128 の `-O3` で `bitmask_8x32` の上下 16 ビットが入れ替わった（`0x89abcdef` が `0xcdef89ab`）。
- 仕様 2: `Simd.all`・`Simd.any` は `@llvm.vector.reduce.and`・`or`（宣言は `intrinsics` の集合で 1 回）。
- 仕様 3: `src/ranges.rs`（`Window`・`window_term`・`counters`・`simd_access`・`view_target`・`simd_access_in_bounds`）、`src/ranges_flow.rs`（`while` の本体の条件、`Step::Loop`・`Step::Assigned`、`simd_proof`）、`src/llvm/emitter_expr.rs` と `src/llvm_simd.rs`（`unchecked_simd_access`）、`src/effects.rs`（`proven-simd-access`）。
- 生成コードの確認（ARM64、Homebrew LLVM）: `Simd.any (Simd.eq v cr) || Simd.any (Simd.eq v lf)` の 16 バイトごとのループは、LLVM 21.1.8（CI の版）で旧来の連鎖が `and.16b`＋`ext`＋`zip1`＋`addv.8h`＋`fmov`＋`tst`（定数の読み込みつき、ループ 11 命令）、縮約の intrinsic が `umaxv.16b`＋`fmov`＋`and`（8 命令）。LLVM 23.1.1 では InstCombine が両方を `icmp ne (bitcast <16 x i1> to i16), 0` に正規化し、同じ機械語（`addp.2d`＋`fmov`＋`cmp`）。x86-64 はどちらも `pmovmskb`。
- 実行時間（Apple M1 Max、他のセッションと共有のため揺れあり、7 回の最小）: 4 KiB を 16 バイトずつ走査する同じ関数で、LLVM 21.1.8 の `-O3` は旧来 175〜190 ns・新 145〜150 ns、LLVM 22.1.8 は 190 → 148 ns、Apple clang 21 は 180 → 145 ns、LLVM 23.1.1 は両方 145 ns。境界検査の除去は、長さを実行時に決めた 4 KiB の 64 バイト展開の走査（`Simd.load` 4 回と `to_bitmask`・`count_ones`）で、`count <= data.length - 64`（証明して検査なし）と `count + 64 <= data.length`（検査が残る）を比べた。`-O0` は 1,042〜1,068 ns と 1,770〜1,915 ns（約 1.7 倍）、`-O1` は 82〜84 ns と 77〜79 ns（ループの番地の計算の形の違いで、検査の差ではない）、`-O3` は LLVM 21.1.8・23.1.1 とも、検査の残る版でも LLVM が SCEV で内側のループの検査を消すので、どちらも内側のループに検査がなく 79〜80 ns で同じだった。LLVM が範囲を追えない形（チケットの `start + count` と `limit` の関係など）では、このチケットの証明できる形に書き直したときにだけ効く。
- 実行したテスト: `cargo nextest run --locked --test suite_numeric`（189 件）、`--test suite_types effects_trap::`（17 件）、`--lib`（834 件。最後の変更の後は `ranges::`・`effects::`・`kg::` の 90 件）、`node tests/simd.mjs`（scalar の WASM と native＋simd128 の 2 回、各 753 件を native と WASM の `-O0`／`-O3` で）、`node tests/wasm_simd.mjs`、`node tests/features.mjs bounds_checks`（59 件）、`cargo fmt --check`、`cargo clippy --workspace --lib --bins -D warnings`、Tsuzuri-Reference の `check-docs.mjs`。
- 文書: `docs/language/05-control-and-expressions.md`、`docs/architecture/01-overview-and-principles.md`、`docs/architecture/03-frontend-and-types.md`、Tsuzuri-Reference の `docs/stdlib/numeric/simd.md` と `docs/expressions/contracts-and-attributes.md`。
