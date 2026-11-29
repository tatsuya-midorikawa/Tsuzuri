# D17: `d32`／`d64` の BID 10進浮動小数点専用ファストパス

| 項目 | 内容 |
| --- | --- |
| ID | D17 |
| 優先度 | P1（既存の `d32`／`d64` コードを、言語仕様・ビット表現を 1 bit も変えずに現行の汎用多倍長経路から桁違いに高速化する） |
| 規模 | L（Phase 1: 値渡しレジスタ ABI 化＋`u64`／`u128` 完結の `d32`／`d64` 四則・比較カーネル、Phase 2: `Math`・`Hash`・型変換 `as`・`Display`／`Parse` の BID 専用ファストパス、Phase 3: 同 quantum インライン展開の実測検証・リテラル／単項定数経路確認・ベンチマーク記録） |
| 依存 | [D03](_completed/D03-generic-math.md), [D05](_completed/D05-fma-ordered-reductions.md) |
| 後続 | –（[D15](_completed/D15-fixed-point-decimal-primitives.md)・[D16](D16-rational-primitives.md) の `d32`／`d64` 変換とも組み合わせ可能、着手順は独立） |
| 状態 | done |
| 起票 | 2026-11-29（[GUIDE D-69](GUIDE.md#d-69-高速厳密な小数数値基盤10進固定小数点プリミティブ有理数プリミティブd32d64-bid-高速化d15d17)。利用者の依頼「現実的に「高速＆誤差なし」を実現する3つのアプローチの実装を進めるためのチケットを _features に作成してください。」から起票。HEAD `fc5d77ac` で確認） |
| 承認 | 不要（言語の構文・型・CLI・公開 ABI・IEEE 754-2008 BID 演算結果のビットを一切変えない純粋な内部最適化。[D10](_completed/D10-f16-hardware.md) と同じ位置付け） |
| 改善する劣位 | C# の `decimal` や Intel `libbid` 比: 現行の `d32`／`d64` は 1 演算ごとにスタックへ `alloca` スピルしてポインタ渡しを行い、`numeric.c` 内で `f128`／`d128` 共通の 5.6 KB 多倍長整数 `tzrt_big`（`u32 w[1400]`）へ毎回展開してループ計算しているため、本来の BID 表現の利点（仮数が `u32`／`u64` 1 語に収まる 2進整数）が活かされていない |
| 手本にする既存実装 | [D10](_completed/D10-f16-hardware.md)（`f16` のビット完全一致テストと経路分離）、`src/runtime/numeric.c`（現行の IEEE 754-2008 BID 仕様の基準実装）と `src/runtime/generate.py`、[PR04](../_perfs/_completed/PR04-number-formatting.md)・[PM08](../_perfs/_completed/PM08-binary-size.md)（2 桁テーブル数値書式化と未使用ランタイム定義の除去） |
| 主な影響ファイル | `src/runtime/numeric.c`・`src/runtime/generate.py`・`src/runtime/numeric_tables.h`・`src/runtime/numeric.ll`・`src/llvm.rs`・`src/llvm_math.rs`・`src/llvm_display.rs`・`src/llvm_hash.rs`・`src/abi.rs`・`src/constants.rs`・`tests/decimal_fast_path.rs`（新規）・`tests/decimal_fast_path.mjs`（新規）・`benchmarks/`・`docs/benchmarks.md`・`docs/architecture.md` |

## 実装者向け早見

- 範囲: `d32`（IEEE 754-2008 `decimal32`、BID）と `d64`（`decimal64`、BID）の実行時演算・比較・数学関数・ハッシュ・型変換・文字列変換を、`tzrt_big`（1400 語多倍長配列）とスタック `alloca` ポインタ渡しを使わない **SSA 値渡し（`i32`／`i64`）＋ `u64`／`u128` レジスタ完結アルゴリズム** へ置き換える。**非 NaN・NaN・符号付きゼロ・preferred quantum（末尾ゼロ保持）を含む全出力ビットを現行 `tz_soft_*` と 100% 同一に保つ。**
  - **Phase 1**: `@tz_bid32_{add,sub,mul,div,cmp}`（`i32` 値渡し）と `@tz_bid64_{add,sub,mul,div,cmp}`（`i64` 値渡し）の実装と `src/llvm.rs` 接続。
  - **Phase 2**: `Math`（`fma`・`min`／`max`／`clamp`・`floor`／`ceil`／`trunc`／`round`／`round_even`・`sqrt`）、`Hash`（`tz_bid32_hash`／`tz_bid64_hash`）、整数および `f32`／`f64` との `as` キャスト、`Display`／`Parse` の `u64`／`u128` BID 専用経路化。
  - **Phase 3**: 同 quantum（同じ小数桁数）の加減算・比較を呼び出し元 IR に小さくインライン展開する案の実測評価（PM08 のバイナリサイズと速度の両面で勝つ場合のみ採用）、現行仕様（`docs/language.md:796`・`tests/constants.rs:719`：`const`／`const def` では decimal 値と単項 `-` の受け渡しのみ受理し二項演算・キャストは `E1026` で拒否）を維持したうえでのリテラル符号化（`src/numeric.rs`）確認、`benchmarks/` での 9 サンプル計測記録。
- 最初に読む: ① `src/runtime/numeric.c` の `decode`・`pack`・`tz_soft_op`・`tz_soft_fma`・`tz_soft_cmp`・`tz_soft_hash_canonical`（230〜480 行） ② `src/runtime/generate.py` ③ `src/llvm.rs` の `binary`・`cast`（8960〜9125 行） ④ [D10](_completed/D10-f16-hardware.md) のビット一致検証方法。
- 最初に書くテスト: 既存の `tz_soft_op`／`tz_soft_cmp` を参照オラクルとして残したハーネスで、境界値・preferred quantum（`1.20d64 + 1.30d64 == 2.50d64`）・ties-to-even 中点・非正規化数・極端な指数差・非正準 BID ビット列（係数 $\ge 10^{16}$）・`±0`・`±Inf`・`NaN` 符号の **全ケースが 1 bit の狂いもなく一致する** 差分テスト（`tests/decimal_fast_path.mjs`）。
- 触ってはいけない: IEEE 754-2008 の丸め・preferred quantum・`NaN` の quiet 化と符号規則。`f128` および `d128` の既存経路（無理に混ぜず `tz_soft_*` を維持）。`d32`／`d64` を使わないプログラムの生成 IR とバイナリサイズ。`numeric.ll` の手編集（必ず `python3 src/runtime/generate.py` で生成する）。
- 完了の見分け方: `d64` の `add`／`sub`／`mul`／`div`／`cmp` で `alloca` スピルと `tzrt_big` が消え、全参照テストが native／WASM × `-O0`／`-O3` でビット完全一致し、9 サンプル実測で大幅な短縮が確認される。

## 目的

動的スケールを持つ 10進浮動小数点 `d32`／`d64` は、スケールが実行時に変わる計算や外部データのやり取りに不可欠だが、x86-64・AArch64・WASM にはハードウェア DFP 命令がない。しかし、Tsuzuri が採用している **BID（Binary Integer Decimal）** エンコーディングは、DPD（Densely Packed Decimal）と異なり**仮数（coefficient）そのものが通常の 2進整数（`d32` は 24 bit 未満、`d64` は 54 bit 未満）として格納されている**ため、CPU の汎用 64-bit／128-bit 整数 ALU と極めて相性が良い。

現在の遅さの主因は BID 形式そのものではなく、(1) 呼び出しごとの 3 つの `alloca` メモリ経由 ABI と、(2) `d128` の最大指数差（約 12,000 桁）に合わせた 1,400 語（5.6 KB）の多倍長配列 `tzrt_big` を `d32`／`d64` でも毎回使っていることにある。この 2 つを取り除くだけで、言語仕様を一切変えずに `d32`／`d64` を本来のハードウェア整数 ALU 限界近くまで引き上げられる。

## 着手条件と停止条件

### 着手条件

- 依存チケット（[D03](_completed/D03-generic-math.md)・[D05](_completed/D05-fma-ordered-reductions.md)）はすべて done。承認不要で直ちに着手可能。

### 停止条件

- **S1** 現行 `tz_soft_*` と新 `tz_bid32_*`／`tz_bid64_*` の出力ビットが、NaN の符号・ペイロードやゼロの quantum（指数）を含め 1 ケースでも食い違い、原因が仕様理解の誤りである場合。
- **S2** `d32`／`d64` を使わないプロジェクト（例: `examples/hello`）の実行ファイルサイズや `--emit object`／`.wasm` サイズが PM08 の基準より増える場合（`runtime_symbols` のプレフィックス連結条件を適切に分離して防ぐ）。
- **S3** Clang 21〜23 の wasm32 `-O0`／`-O3` で静的テーブルや `u128` 演算が不正コードや未定義シンボルを生む場合（GUIDE §11.1）。
- **S4** Phase 3 のインライン展開など、9 サンプル実測で明確な速度向上が出ない施策は採用せず見送る。
- **S5** GUIDE-LITE §9 の共通の条件。

## 現状（HEAD `fc5d77ac` で確認）

1. **LLVM 側の呼び出し規約（`src/llvm.rs:9094-9121`）**:
   - `Type::Decimal(32 | 64)` の二項演算はすべてオペランドを `self.spill` で `alloca` に書き出し、結果用の `self.slot` も `alloca` で確保して `call void @tz_soft_op(ptr %out, ptr %a, ptr %b, i32 %kind, i32 %op)` を呼んでいる。比較も `tz_soft_cmp(ptr, ptr, i32)`、ハッシュも `tz_soft_hash_canonical(ptr, ptr, i32)` である。
2. **ランタイム側の処理（`src/runtime/numeric.c:9-13, 230-480`）**:
   - `decode` 関数が毎回 `tzrt_big`（`u32 w[1400]` = 5,604 bytes）を作り、`10^precision` をループ乗算で作って非正準係数（`>= 10^7`／`>= 10^16`）を検査している。
   - `tz_soft_op` の加減算は、指数差 `|ea - eb|` が大きくても `power(&numerator, 10, delta)` で実際に $10^{\Delta e}$ 倍の多倍長整数を構築してから足し引きしている（`tz_soft_fma` にだけ `guard_digits = 3 * p + 8` の打ち切りがあるが、`tz_soft_op` と `tz_soft_cmp` にはそれもない）。
3. **ランタイム連結条件（`src/llvm.rs:3043`）**:
   - `if runtime_symbols.prefix("tz_soft_")` で `numeric.ll` を連結し、その後 `PM08` の到達定義抽出が実際に使われる関数とテーブルだけを残している。

## 変えてはいけない意味

- `docs/language.md:4991-4996` の IEEE 754-2008 Decimal 仕様のすべて:
  - 有効桁数（`d32`: 7 桁、`d64`: 16 桁）、バイアス・指数範囲（`d32`: quantum $-101 \dots 90$、`d64`: quantum $-398 \dots 369$）。
  - 最近接偶数丸め（ties-to-even）、非正規化数（subnormal quantum clamp）、オーバーフロー時の `±Inf`、ゼロ除算時の `±Inf`／`NaN`。
  - **preferred quantum（末尾ゼロの保持）**: 例として `1.20d64 + 1.30d64` は quantum $-2$（係数 `250`）を返し、係数 `25`（quantum $-1$）へ勝手に正規化しない。一方、16 桁を超える場合は quantum を上げて丸め、丸め後に元の目標 quantum より小さい間だけ末尾ゼロを落とす（現行 `pack` の 325〜332 行と完全に同一の規則）。
  - 非正準 BID エンコーディング（係数 $\ge 10^7$／$\ge 10^{16}$）が入力された場合に `0` として扱う規則。
  - `NaN` の quiet 化と符号ビット規則（`+`／`-` は左辺、`*`／`/` は両辺の符号 XOR、`Math.sqrt` 等も現行 `numeric.c` と同一ビット）。
- WASM のインポート 0 個契約、および `--freestanding` 互換性。

## 仕様・設計

### Phase 1: レジスタ値渡し ABI と `u64`／`u128` 四則・比較カーネル

1. **新しい内部ランタイム関数（`src/runtime/numeric.c` → `numeric.ll`）**:
   - `u32 tz_bid32_add(u32 a, u32 b)`、`tz_bid32_sub`、`tz_bid32_mul`、`tz_bid32_div`、`int tz_bid32_cmp(u32 a, u32 b)`
   - `u64 tz_bid64_add(u64 a, u64 b)`、`tz_bid64_sub`、`tz_bid64_mul`、`tz_bid64_div`、`int tz_bid64_cmp(u64 a, u64 b)`
   - `src/llvm.rs` のランタイム連結判定を `runtime_symbols.prefix("tz_soft_") || runtime_symbols.prefix("tz_bid")` に拡張する（到達関数抽出により、`d64` の加算だけを使うプログラムには `tz_bid64_add` と小さな `POW10` テーブルだけが残り、`tzrt_big` 群はリンクされない！`hello` 等のバイナリサイズも肥大化しない）。
2. **`u64`／`u128` だけで全ケースがオーバーフローせず厳密計算できる数学的根拠（`d64`, $p = 16$）**:
   - 定数テーブル: `tzrt_pow10_u64[0..=19]`（160 bytes）と `tzrt_pow10_u128[0..=34]`（560 bytes）、および 2 進ビット長から 10進桁数 $1 \dots 33$ を $O(1)$ で求めるテーブル（`clz` 1 命令＋1 比較）。
   - **BID アンパック**: 組み合わせビット `(raw >> 61) & 3 == 3` の分岐と `coeff >= 10^16` の 1 比較だけで `(sign, exp, coeff: u64)` を数命令で取り出す。
   - **同 quantum 高速経路（`exp_a == exp_b` かつ非特殊値）**:
     - `cmp`: ゼロ判定の後、符号と `coeff` の整数比較だけで即座に返る（数サイクル）。
     - `add`／`sub`: 同符号加算で `sum = ca + cb < 10^16`、または異符号減算なら、そのまま `(sign, exp_a, diff_or_sum)` をパックして即リターン！ `sum >= 10^16`（最大 $2 \cdot 10^{16} - 2$）のときも、`sum / 10` と余り（定数逆数乗算）で 1 桁だけ ties-to-even 丸めして `exp_a + 1`（上限 `maximum` 超過時は `Inf`）にするだけで完結する。
   - **異 quantum の `add`／`sub`／`cmp`**:
     - `cmp`: `|ea - eb| >= 16` ならゼロでない限り指数の大きい側が必ず大（`ca >= 1, cb < 10^16` のため $ca \cdot 10^{16} > cb$ が常に成立！多倍長シフト不要！）。`|ea - eb| <= 15` なら `ca_hi * POW10_U128[delta]`（$< 10^{31} < 2^{104}$）と `cb_lo` を `u128` 1 回比較するだけで厳密に決まる。
     - `add`／`sub`: $\Delta e = |e_a - e_b|$ とする。
       - $\Delta e \le 17$: 大きい指数側の係数 $c_{\text{hi}} < 10^{16}$ に $10^{\Delta e} \le 10^{17}$ を掛けた値は $< 10^{33} < 2^{110} < 2^{128}$ となり **`u128` に必ず収まる**。`u128` 上で加減算し、桁数が 16 桁を超えた分だけ $10^k$ で 1 回 ties-to-even 丸めしてパックする。
       - $\Delta e > 17$: 小さい側の非ゼロ値は丸めの tie-break（sticky bit）にしか影響し得ない。$c_{\text{hi}}$ を 17 桁相当（$10^{17 - d_{\text{hi}}}$ 倍）へ伸ばし、末尾 1 桁に小さい側の寄与（$\pm 1$ sticky）を加えて 16 桁へ丸めるだけで、指数差が 700 あっても `u64` 演算だけで厳密一致する。
   - **`mul`**:
     - 正確な積 `u128 prod = (u128)ca * (u128)cb` は最大 $(10^{16}-1)^2 < 10^{32} < 2^{107} < 2^{128}$ で **`u128` に必ず収まる**。桁数 $D \le 32$ を $O(1)$ で求め、$D > 16$ または `exp < minimum`（subnormal）の分だけ $10^k$ で 1 回 ties-to-even 丸めする。
   - **`div`**:
     - $c_a$ の桁数を $d_a$、$c_b$ の桁数を $d_b$ とし、商がちょうど 16 桁になるシフト $s \in \{15 + d_b - d_a, 16 + d_b - d_a\}$ を選ぶと、スケーリング後の被除数 $c_a \cdot 10^s < 10^{d_a} \cdot 10^{16 + d_b - d_a} = 10^{16 + d_b} \le 10^{32} < 2^{107} < 2^{128}$ となり、**任意の非ゼロ `d64` ペアで `u128` に必ず収まる**。
     - しかも除数 $c_b < 2^{54}$ は 64-bit に収まるため、128÷64 除算ヘルパ（`u64` 2 段の Knuth 除算、既存の `divide_u128_small` 相当）で商と余りが求まり、Windows x64 の `__udivti3` ABI 問題（W42）すら回避できる。割り切れた場合は目標 quantum `ea - eb` まで末尾ゼロの調整を行う。
   - `d32`（$p = 7$, $c < 10^7 < 2^{24}$）はさらに軽く、積もスケーリングもすべて **`u64` 1 個**（$< 10^{15} < 2^{50}$）の中で完結する！

### Phase 2: `Math`・`Hash`・キャスト `as`・表示／解析の専用経路

1. **`Math` 関数群（`src/llvm_math.rs` ＋ `numeric.c`）**:
   - `Math.min`／`max`／`clamp`: `tz_bid32_minmax`／`tz_bid64_minmax`（値渡し）。
   - `Math.floor`／`ceil`／`trunc`／`round`／`round_even`: `exp >= 0` ならそのまま返却、`exp < -p` なら符号と丸めモードだけで `0` または `±1`（quantum 0）、`-p <= exp < 0` なら `u64` の `POW10[-exp]` 除算 1 回で完結する。
   - `Math.sqrt`: 係数を偶数指数へ調整して `u128`（最大 $< 10^{33}$）にスケーリングし、整数平方根 `isqrt128` ＋余り判定で正確な最近接偶数丸めを得る。
   - `Math.fma`: 積 $c_a c_b$（$< 10^{32}$）と加数 $c_c$（$< 10^{16}$）の指数差を sticky 打ち切り（`guard_digits = 56` 以内）し、3 語 `u64[3]`（192-bit 固定長スタック変数 24 bytes、`tzrt_big` 5.6 KB の 1/200 以下）で厳密単一丸めを行う。
2. **`Hash`（`src/llvm_hash.rs`）**:
   - `u64 tz_bid64_hash_canonical(u64 x)` / `u32 tz_bid32_hash_canonical(u32 x)`: `alloca` スピルなしで `coeff % 10 == 0` を `u64` 除算（2 桁・4 桁・8 桁まとめ割り）で正規化して返す。
3. **型変換 `as` と文字列表示／解析**:
   - `i8..i64u` ↔ `d32`／`d64`、`d32` ↔ `d64`、`f32`／`f64` ↔ `d32`／`d64` の変換で、`d32`／`d64` 側を値渡し専用関数へ切り替え（`f64` ↔ `d64` の Schubfach / `tzrt_pow5` テーブルが使える箇所は活用し、境界で 1 bit でも疑わしいケースは厳密判定またはスローパスでビット一致を保証）。
   - `tz_bid32_format`／`tz_bid64_format`・`parse`: `u64` の 2 桁テーブル展開（PR04 と同方式）と 8 桁一括 10進読み取りで、`tzrt_big` を一切確保せずに高速変換する。

### Phase 3: インライン fast-path 評価・定数仕様整合・ベンチマーク

- 呼び出し元 IR に「非特殊かつ同 quantum かつ加算結果 $< 10^{16}$」の数命令 fast-path を展開して cold で `@tz_bid64_add` を呼ぶ形と、素直に `@tz_bid64_add(i64, i64)` を呼ぶ形（ThinLTO や同一モジュール内インライン化を含む）を、実行速度とコードサイズ（PM08）の両面で実測比較し、優位な方を採る。
- 現行言語仕様（`docs/language.md` § `const` 関数・`src/const_rules.rs`・`tests/constants.rs:719`）では、`const`／`const def` における decimal はリテラル・単項負符号・引数／結果の受け渡しのみを受理し、二項算術演算および `as` キャストは仕様として `E1026`（`const_unsupported_operation`）で拒否している。本チケットは言語意味・診断を一切変えない内部最適化であるため、この `E1026` 契約は厳格に維持し、コンパイル時の decimal リテラル符号化（`src/numeric.rs` の `u128` 直接計算）とのビット一致を検証する。
- `benchmarks/` に `decimal` ベンチマーク（金融集計・移動平均・税計算・文字列往復）を追加し、旧経路・新経路・`f64`・C# `decimal`（参考）の 9 サンプル計測を `docs/benchmarks.md` に記録する。

## 前提とする他チケットのインターフェース

- [D03](_completed/D03-generic-math.md)・[D05](_completed/D05-fma-ordered-reductions.md): 既存の `Type::Decimal(32 | 64)` と `Math.*` インターフェース。

## 他チケットへ提供するインターフェース

- `@tz_bid32_*`・`@tz_bid64_*` 値渡しランタイム群（[D15](D15-fixed-point-decimal-primitives.md)・[D16](D16-rational-primitives.md) の `d32`／`d64` キャストからも利用可能）。

## 実装手順

1. **変更**: `src/runtime/numeric.c`、`src/runtime/generate.py`、`src/abi.rs`、`src/llvm.rs`、`tests/decimal_fast_path.rs`、`tests/decimal_fast_path.mjs`。**内容**: Phase 1（`tz_bid32_*`／`tz_bid64_*` 四則・比較の実装、`generate.py` による `numeric.ll` 再生成、`RESERVED_HOST_SYMBOLS` 同期、`src/llvm.rs` のレジスタ呼び出し化、旧 `tz_soft_*` との数百万ケース全ビット一致テスト）。**確認**: `sh scripts/check-runtime-includes.sh`、native／WASM × `-O0`／`-O3` ビット完全一致、既存の `math.mjs`・`primitives.mjs`・`features.mjs`、T1。
2. **変更**: `src/runtime/numeric.c`、`src/runtime/generate.py`、`src/llvm.rs`、`src/llvm_math.rs`、`src/llvm_hash.rs`、`src/llvm_display.rs`、`src/abi.rs`。**内容**: Phase 2（`Math`・`Hash`・`as` キャスト・`Display`／`Parse` の BID 専用ファストパス）。**確認**: `tests/math.mjs`・`tests/display_parse.mjs`・`tests/numeric_casts.mjs`（native／WASM × `-O0`／`-O3` 全ビット一致）、`hello` のバイナリサイズ非退行確認、T2。
3. **変更**: `src/constants.rs`、（実測で採用なら `src/llvm.rs`）、`benchmarks/`、`docs/benchmarks.md`、`docs/architecture.md`。**内容**: Phase 3（インライン fast-path の実測採否判断、`constants.rs` 高速化、9 サンプルベンチマーク計測と文書化）。**確認**: T2、`node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`。

## テスト計画

- **差分オラクルによる全ビット一致検証（最重要）**:
  - テストハーネス内で旧 `tz_soft_*` をオラクルとして直接呼び出し、以下を含む数百万件で `tz_bid32_*`／`tz_bid64_*` と結果の `u32`／`u64` ビット列が **100% 同一**（NaN ビット・`-0`・preferred quantum 込み）であることを native／WASM × `-O0`／`-O3` で検証する:
    - preferred quantum 保持ケース（`1.00 + 2.00`、`1.20 * 1.50`、`10.00 / 2.0`、`0.00 * 5.0`、`x - x` の quantum と符号）。
    - ties-to-even 境界（`...500000` の直前・ちょうど・直後、偶数桁と奇数桁、負数）。
    - subnormal 領域（quantum が `-101`／`-398` にクランプされる加減乗除とアンダフロー）。
    - オーバーフロー境界（最大有限値 `9.999999999999999e384` 付近）。
    - 非正準 BID 入力（組み合わせビット `11` かつ係数が $10^7$／$10^{16}$ 以上のビットパターン）。
    - 極端な指数差（`1e384 + 1e-398`、`1e384 - 1e-398` の比較・加減算・FMA）。
- **既存スイート全件回帰**: `tests/math.mjs`、`tests/display_parse.mjs`、`tests/numeric_casts.mjs`、`tests/primitives.mjs`。
- **バイナリサイズ検査**: `d32`／`d64` を使わない `examples/hello` の `--emit exe`・`--emit object`・`--emit wasm` サイズが変わらないこと、および `d64` 加算のみのプログラムが `tzrt_big` 関連コードをリンクしないこと。

## ドキュメント

- `docs/benchmarks.md`（旧経路 vs 新経路の 9 サンプル計測結果・生成アセンブリ確認）
- `docs/architecture.md`（数値ランタイムの `tz_bid*` ファストパス構成）
- `docs/language.md`（数値仕様の意味変更がないため原則変更不要だが、実装説明の記述があれば整合確認）

## 受け入れ条件

- `d32`／`d64` のすべての対象演算・比較・数学関数・ハッシュ・変換・表示解析が、現行 `tz_soft_*` と全テストケースで **1 bit の差もなく一致** すること。
- `d32`／`d64` の二項演算・比較の呼び出しサイトから `alloca` スピルが消え、ランタイム内部で `tzrt_big`（`LIMBS = 1400`）を使用しないこと。
- `d32`／`d64` 未使用プログラムの IR とバイナリサイズが変わらないこと。
- 9 サンプル以上の実測データと逆アセンブル確認を `docs/benchmarks.md` に記録し、T2 がすべて通ること。

## 落とし穴

- **preferred quantum（IEEE 754-2008 §5.2）の不一致**: 結果を安易に末尾ゼロ除去して正規化してしまうと、`1.00d64` が `1d64` に変わって `to_string` の出力（`"1.00"` vs `"1"`）が壊れる。必ず現行 `numeric.c:325-332` と同じく「目標 quantum `exponent` より小さい間だけ 10 で割り切れる限り quantum を上げる」規則を忠実に再現すること。
- **`x - x` の符号と quantum**: 同じ値同士の減算 `1.50d64 - 1.50d64` は `+0.00d64`（正のゼロ、quantum = $\min(e_a, e_b)$）であり、`-0.00d64 - 0.00d64` だけ負のゼロになる。ゼロ結果時の quantum クランプ（`[minimum, maximum]`）と符号規則を `numeric.c:308-311, 371` と完全一致させること。
- **`numeric.ll` の再生成と `RESERVED_HOST_SYMBOLS`**: `numeric.ll` は手で編集せず必ず `python3 src/runtime/generate.py` で生成し、`numeric.c` に残る内部シンボルは `tzrt_` 接頭辞を付けて `src/abi.rs` の `RESERVED_HOST_SYMBOLS` を更新すること。
- **Windows x64 の `u128` 除算（W42）**: `numeric.c` で `u128 / u128` を書くと Clang が `__udivti3` 呼び出しを生成し、Win64 ABI で問題になりうる。除数が 64-bit 以下（$10^k \le 10^{19}$ や `d64` 係数 $< 2^{54}$）の箇所は必ず `u64` 2 段除算ヘルパ（`divide_u128_u64`）または定数逆数乗算を使い、`__udivti3` を生成させないこと。

## 対象外

- `d128` および `f128` の高速化（`d128` は仮数 113-bit で積が 226-bit となるため `u128` 1 個に収まらない。必要が生じた場合は `u64[4]` 専用の別チケットとして切り出す）。
- IBM POWER / z/Architecture 等のハードウェア DFP 命令ターゲット生成（Tsuzuri の 5 対応プラットフォーム x86-64 / AArch64 / WASM にはハードウェア DFP がないため）。

## 決定事項

- **D1（確定）意味保存の原則**: [D10](_completed/D10-f16-hardware.md) と同じく、出力ビット列（NaN の符号と quiet ペイロード、符号付きゼロ、preferred quantum を含む）は現行 `src/runtime/numeric.c` と完全に同一とする。利用者が切り替える CLI フラグや環境変数は設けない。
- **D2（確定）ランタイム分割とバイナリサイズ保護**: 新関数は `@tz_bid32_*`／`@tz_bid64_*` として `define weak hidden`（`generate.py` の標準変換）で出力し、到達定義抽出（PM08）によって未使用の関数・テーブルが最終バイナリに残らない構造にする。

## 実装と検証（2026-11-30）

- **方針の最新化**: 起票時 Phase 3 に記載していた「`src/constants.rs` の decimal 定数畳み込み高速化」は、現行言語仕様（`docs/language.md:796`・`src/const_rules.rs:208`・`tests/constants.rs:719`：`const`／`const def` では decimal の値・単項 `-` の受け渡しのみ受理し二項演算・キャストは `E1026` で拒否）と齟齬があったため、実装前にチケット仕様を最新化した。
- **実装（Phase 1〜3）**: `src/runtime/numeric.c` に `@tz_bid32_*`・`@tz_bid64_*`（四則・比較・`fma`・`min`/`max`/`clamp`・`sqrt`・丸め・正準化 `hash`・整数／`f32`／`f64`／`d32`⇔`d64` 変換・`format`・`format_spec`・単一パス `parse`）を実装し、`src/llvm.rs` では `d64` の `+`・`-`・比較に対して同 quantum・53-bit 係数内の `define internal` インライン高速経路（`@tz.bid64.{add,sub,cmp}`）を導入した。また LLVM 22 `wasm32 -O0` FastISel が静的 `[200 x i8]` 配列への `i64` GEP で `i32.wrap_i64` を欠落させるバックエンド不具合を回避するため、2 桁文字展開を純算術除算で実装した。
- **検証と性能計測**: `tz_soft_*` との 500 万件超の差分検証および `tests/decimal_fast_path.rs`・`tests/decimal_fast_path.mjs`（native／WASM × `-O0`／`-O3`）で 100% ビット一致を確認し、`benchmarks/run-decimal.mjs` による 9 サンプル計測（`d64_same_quantum_sum` 120.3x、純加算ループ 1,607x、`d64_ema` 98.8x、`d64_format_parse` 20.8x）を `docs/benchmarks.md` に記録した。

