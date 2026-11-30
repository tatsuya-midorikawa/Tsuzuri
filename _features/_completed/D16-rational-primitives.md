# D16: 固定幅有理数プリミティブ型（`r64`・`r128` と遅延約分）

| 項目 | 内容 |
| --- | --- |
| ID | D16 |
| 優先度 | P2（`0.1` のような 10進小数だけでなく `1/3`・`1/7` のような循環小数を含む加減乗除で丸め誤差を完全にゼロにしつつ、レジスタ内・ヒープ確保ゼロで高速実行する） |
| 規模 | XL（Phase 1: プリミティブ型 `r64`／`r128`・リテラル・表現非依存の遅延約分インライン経路＋Binary GCD ランタイム・比較・`as` キャスト・基本型クラス、Phase 2: `std/Rational.tz`・整数との OEI・連分数近似・`const def`・`Json`・性能実測） |
| 依存 | [A23](_completed/A23-integer-overflow-intent.md), [D01](_completed/D01-display-parse-format.md), [NC01](_completed/NC01-complex-and-extended-math.md), [NC19](_completed/NC19-operator-extension-instances.md), [NC20](_completed/NC20-compound-assignment-and-mutable-index-views.md), ([D15](_completed/D15-fixed-point-decimal-primitives.md)) |
| 後続 | –（[D15](_completed/D15-fixed-point-decimal-primitives.md) と相互に `as` キャストで接続。D15 完了済みのため本チケット側で直接変換を足す） |
| 状態 | done（2026-11-30。Phase 1・2 完遂） |
| 起票 | 2026-11-29（[GUIDE D-69](GUIDE.md#d-69-高速厳密な小数数値基盤10進固定小数点プリミティブ有理数プリミティブd32d64-bid-高速化d15d17)。利用者の依頼「現実的に「高速＆誤差なし」を実現する3つのアプローチの実装を進めるためのチケットを _features に作成してください。なお、1. と 2. は新しいプリミティブ型として実装してください。」から起票。HEAD `fc5d77ac` で確認。2026-11-30 に HEAD `dbaea601`（D15 `fix64<S>`／`fix128<S>`・W25・W30 実装済み）へ最新化し、Phase 1〜2 および D15 との相互 `as` キャストを一括実装） |
| 承認 | 承認済み（利用者指示により D-69 および D1〜D5、Phase 1〜2 全フェーズ承認） |
| 改善する劣位 | `f32`／`f64` は 2進循環小数で誤差が出て、`d32`／`d64` や [D15](_completed/D15-fixed-point-decimal-primitives.md) の 10進固定小数点型でも `(1 / 3) * 3 != 1` のように 2・5 以外の素因数を持つ除算で丸め誤差が生じる。また一般的な有理数ライブラリは毎演算のユークリッド互除法（`sdiv`/`srem`）がボトルネックになり 10〜50 倍遅い |
| 手本にする既存実装 | 値の 2 フィールド集成体: `Type::Tuple` と `std/Complex.tz`（SSA `{ i64, i64 }` 値渡し）、`src/numeric.rs`（`NUMERIC_NAMES` とリテラル接尾辞解析）、`src/runtime/numeric.c` の `tz_soft_hash_canonical`（等価類の正準化ハッシュ）、`Int.gcd`（[NC01](_completed/NC01-complex-and-extended-math.md)） |
| 主な影響ファイル | `src/check.rs`・`src/numeric.rs`・`src/polymorph.rs`・`src/type_arena.rs`・`src/ownership.rs`・`src/call_specialization.rs`・`src/constants.rs`・`src/const_rules.rs`・`src/const_static.rs`・`src/const_machine.rs`・`src/pure_rules.rs`・`src/exhaustiveness.rs`・`src/anonymous_union.rs`・`src/prove_smt.rs`・`src/llvm.rs`・`src/llvm_layout.rs`・`src/llvm_frame.rs`・`src/llvm_escape.rs`・`src/llvm_facts.rs`・`src/llvm_overflow.rs`・`src/llvm_display.rs`・`src/llvm_hash.rs`・`src/llvm_debug.rs`・`src/abi.rs`・`src/kg/ids.rs`・`src/kg/layout.rs`・`src/stdlib.rs`・`src/diagnostic_kinds.rs`・`src/runtime/numeric.c`（または新規 `src/runtime/rational.ll`）・`std/Rational.tz`（新規）・`std/Monoids.tz`・`tests/rational.rs`（新規）・`tests/fixtures/rational/Main.tz`（新規）・`tests/features.mjs`・`benchmarks/`・`docs/language.md`・`docs/architecture.md`・`docs/benchmarks.md`（および Tsuzuri-Reference の関連ページ） |

## 実装者向け早見

- 範囲: 分子・分母の整数ペアをスタック／レジスタ上の値型として持ち、**表現非依存の遅延約分（Lazy Reduction）** と **Binary GCD（`ctz` ベースの Stein 法）** によって高速かつ丸め誤差ゼロで四則演算を行う新しいプリミティブ型 **`r64`**（64-bit 成分ペア `{ i64, i64 }`、16 bytes）と **`r128`**（128-bit 成分ペア `{ i128, i128 }`、32 bytes）を導入する。
  - **Phase 1**: プリミティブ型 `r64`／`r128`、接尾辞リテラル（`0.1r64`、`1r64 / 3r64`）と文脈推論リテラル、半幅閾値による `gcd` なしインライン高速経路＋Binary GCD 正規化スローパス、交差乗算による `gcd` なし比較、`@checked` と `--overflow-report`、`as` キャスト、`Eq`・`Ord`・`Hash`・`Display`・`Format`・`Parse`・`Default`。
  - **Phase 2**: `std/Rational.tz`（`Rational.make`／`checked_make`・正準化した `num`／`den`・`reciprocal`・丸め関数・`checked_*`・分母上限を指定する最良有理数近似 `Rational.approximate`）、整数スカラーとの OEI、`const def` 評価、`Json` 直列化、`Monoids`、ベンチマーク実測。
- 最初に読む: ① [GUIDE D-69](GUIDE.md#d-69-高速厳密な小数数値基盤10進固定小数点プリミティブ有理数プリミティブd32d64-bid-高速化d15d17) と [GUIDE §6.3](GUIDE.md#63-新しい型type-のバリアントまたは-typerecord-の拡張)・[§6.9](GUIDE.md#69-p2-以降に増えた走査箇所) ② 本チケット「仕様 2. 表現非依存の遅延約分モデル」（意味の不変条件の核） ③ `src/numeric.rs` と `src/llvm.rs` の `binary`・`llvm_hash.rs`。
- 最初に書くテスト: `tests/rational.rs` で `(1r64 / 3r64) * 3r64 == 1r64` および `0.1r64 + 0.2r64 == 0.3r64` の受理、約分状態が異なる `{ 2, 6 }` と `{ 1, 3 }` で `==`・`<`・`Hash.hash`・`to_string`・オーバーフロー境界が完全に一致することのテスト。
- 触ってはいけない: 遅延約分の内部状態（未約分ペア）が `==`・`Ord`・`Hash`・`Display`・`Rational.num`／`den`・オーバーフロー有無のどれか 1 つにでも観測差を生む実装（決定論違反）。`r64`／`r128` 未使用プログラムの生成 IR。`std::mem::size_of::<Type>() <= 32`。
- 完了の見分け方: `(1r64 / 3r64 + 1r64 / 7r64) * 21r64 == 10r64` がヒープ確保 0 回で成立し、半幅以下の四則演算が `gcd` 呼び出しなしのインライン整数命令列で実行され、native／WASM × `-O0`／`-O3` で Python `fractions.Fraction` 参照と全件一致する。

## 目的

10進浮動小数点（`d32`／`d64`）や 10進固定小数点（[D15](_completed/D15-fixed-point-decimal-primitives.md)）は $0.1 = 1/10$ を厳密に扱えるが、$1/3$ や $1/7$、比率計算、幾何演算の交点、単位換算（例: $1\text{ inch} / 3$、秒⇔フレームレート $1001/30000$）など、分母に $2, 5$ 以外の素因数が入る除算では丸め誤差が避けられない。一方で、教科書的な有理数型は加算・乗算のたびにユークリッド互除法（重い整数除算ループ）を走らせるため極端に遅い。

本チケットは、ヒープ確保を一切使わないプリミティブ値型 `r64`／`r128` に「観測意味を 1 bit も変えない遅延約分インライン高速経路」と「除算命令を使わない Binary GCD 正規化経路」を組み合わせることで、有理体 $\mathbb{Q}$ の厳密な四則演算を実用的なレジスタ速度で提供する。

## 着手条件と停止条件

### 着手条件

- [A23](_completed/A23-integer-overflow-intent.md)・[D01](_completed/D01-display-parse-format.md)・[NC01](_completed/NC01-complex-and-extended-math.md)・[NC19](_completed/NC19-operator-extension-instances.md)・[NC20](_completed/NC20-compound-assignment-and-mutable-index-views.md) が done（HEAD `fc5d77ac` でいずれも done）。

### 停止条件

- **S1** `Type::Rational` の追加で `std::mem::size_of::<Type>()` が 32 bytes を超える場合。
- **S2** 同じ数学値を持つ 2 つの内部表現（例: 未約分の `2/6` と既約の `1/3`）の間で、比較・ハッシュ・表示・後続演算のオーバーフロー可否に差が出る場合。
- **S3** `r64`／`r128` を使わない既存プログラムの生成 IR・object・`.wasm` が変わる場合。
- **S4** GUIDE-LITE §9 の共通の条件。

## 現状（HEAD `fc5d77ac` で確認）

- Tsuzuri には有理数型が標準ライブラリにもプリミティブにも存在しない。
- `src/numeric.rs:7-10`: `NUMERIC_NAMES` は `i*`・`f*`・`d*`・`byte` 系の 20 個であり、`r64`／`r128` は未予約で既存コードとの衝突がない（`src/`・`std/`・`tests/` で型名としての使用なし）。
- `src/llvm.rs`: 2 要素スカラー構造体 `{ i64, i64 }`（16 bytes）および `{ i128, i128 }`（32 bytes）は `Type::Tuple` と同様に SSA レジスタ値として `extractvalue`／`insertvalue` でヒープ確保なしに扱える。

## 変えてはいけない意味

- 既存の数値型・リテラル推論（文脈のない小数リテラルは `f64`、整数リテラルは `i32`）・演算子の意味。
- 異なる数値型間の暗黙変換を行わない規則。
- 既定 WASM のインポート 0 個契約。

## 仕様

### Phase 1: プリミティブ型 `r64`・`r128` と遅延約分エンジン

#### 1. 型表現と対称範囲不変条件

- 型名とメモリ表現（`Type::Rational(u16)`、`u16` は成分ビット幅 `64` または `128`）:
  - `r64`: LLVM 型 `{ i64, i64 }`（16 bytes、align 8）。成分は `(num: i64, den: i64)`。
  - `r128`: LLVM 型 `{ i128, i128 }`（32 bytes、align 16）。成分は `(num: i128, den: i128)`。
  - いずれも `Copy`・`!needs_drop`・`Send`・`Sync`・`can_capture`・`!carries_loans`。
- **表現可能な数学値の範囲（対称範囲不変条件、D2）**:
  - $M_{64} = 2^{63} - 1$（`i64::MAX`）、$M_{128} = 2^{127} - 1$（`i128::MAX`）と置く。
  - 有理数 $q \in \mathbb{Q}$ が `rW` で表現可能であるとは、その**既約分数** $p / d$（$d \ge 1, \gcd(|p|, d) = 1$）が **$|p| \le M_W$ かつ $1 \le d \le M_W$** を満たすことと定義する（`i64::MIN = -2^63` を除外する）。
  - この対称不変条件により、任意の値 $x$ に対する単項負符号 `-x` と絶対値 `Rational.abs x`、および任意の非ゼロ値 $x \neq 0$ に対する逆数 `1 / x`（符号を移して分子・分母を入れ替えるだけ）が、**例外なくオーバーフローゼロ・誤差ゼロ**で完結する。
  - `NaN`・`±Inf`・`-0` は存在しない。ゼロの正準表現は `{ 0, 1 }` であり、0 除算は整数と同じく `TrapKind::IntegerDivisionByZero` でトラップする。

#### 2. 表現非依存の遅延約分モデル（速度と決定論の両立）

実行時のレジスタ値は「$d \ge 1$ かつ $|n| \le M_W, d \le M_W$」を満たす**未約分のペア `{ n, d }` を保持してよい**が、以下の 2 段構成により、外部から観測されるすべての振る舞いは「毎回既約分数へ正規化した場合」と 100% 一致する。

1. **インライン高速経路（`gcd` なし・関数呼び出しなし）**:
   - **比較（`==`, `!=`, `<`, `<=`, `>`, `>=`）**: $d_a, d_b \ge 1$ が常に成り立つため、`r64` は `sext i64 -> i128` による交差乗算 `na * db` と `nb * da` の `icmp` 1 回（計 2 乗算＋1 比較、分岐なし、`gcd` 不要）で未約分のまま厳密に判定する（`r128` は上限チェックで `i128` 積に収まればインライン、超えれば 256-bit 比較補助）。
   - **単項 `-a`**: `{-na, da}`（`sub i64 0, na` の 1 命令、オーバーフローしない）。
   - **同分母の加減算（`da == db`）**: 整数リテラル（`den == 1`）同士や共通分母の計算が該当する。`|na ± nb| <= M_W` なら `{ na ± nb, da }` をそのまま返す。
   - **半幅以下の一般四則（`r64` は `(|na| | da | |nb| | db) < 2^31`、`r128` は `< 2^63`）**:
     - `a * b`: `{ na * nb, da * db }`（`mul` 2 命令、`gcd` なし、オーバーフロー不能）。
     - `a / b`（`nb != 0`）: `b` の符号を調整して `{ na * db', da * |nb| }`（`gcd` なし、オーバーフロー不能）。
     - `a ± b`: `{ na * db ± nb * da, da * db }`（`mul` 3 命令＋`add`/`sub` 1 命令、`gcd` なし、$|n| < 2 \cdot 2^{62} = 2^{63}$ かつ $d < 2^{62}$ で必ず `r64` に収まる）。
2. **Binary GCD 正規化スローパス（`@tz.rational.op_r64`／`op_r128`）**:
   - 成分が半幅閾値（$2^{31}$／$2^{63}$）を超えたときだけ呼ばれる。
   - `ctz`（末尾ゼロビット数）と引き算・シフトだけで動く **Stein の Binary GCD** で入力を約分し、Knuth の事前約分（$g = \gcd(d_a, d_b)$ を先に割る）を用いて倍幅整数（`r64` は `i128`、`r128` は 256-bit）で正確な既約結果 $(p, d)$ を算出する。
   - 既約結果 $(p, d)$ が $|p| \le M_W \land d \le M_W$ に収まればその既約ペアを返し（成分が再び小さくなるため後続の演算は再びインライン高速経路に乗る）、**既約にしてもなお $|p| > M_W \lor d > M_W$ のときだけオーバーフローとする**。
   - これにより、遅延約分の有無によってオーバーフローする・しないが変わることは絶対に起きない。
3. **オーバーフロー時の動作**:
   - 既定は `TrapKind::RationalOverflow`（または `@checked` 外での不正表現混入防止のため安全にトラップ、D3 参照：有理数ではモジュロ折り返しをすると `den <= 0` や数学的に無意味な分数になるため、**`@checked` 内は `OverflowException` 送出、`@checked` 外は決定論的トラップ**とし、`Rational.checked_*` で `Maybe` を返す）。
4. **観測境界での正準化**:
   - `Hash.hash`（`src/llvm_hash.rs`）、`Display`／`Format`（`src/llvm_display.rs`）、および Phase 2 の `Rational.num`／`Rational.den`／`Rational.to_pair` は、Binary GCD で既約分数 $(p, d)$ に正規化してから処理する。したがって `{ 2, 6 }` と `{ 1, 3 }` のハッシュ値と文字列表現（`"1/3"`、`d == 1` のときは `"5"`）は常に一致する。

#### 3. リテラル・型変換・型クラス

- **リテラル**:
  - 正準接尾辞 `r64`・`r128`（例: `0.1r64`、`42r64`、`1.25e-3r128`）および期待型からの双方向推論（例: `let third: r64 = 1 / 3`、`let rate: r64 = 0.1`）。
  - 小数リテラルは `f64` を一切経由せず、コンパイル時に正確な 10進分数 $C / 10^k$ を構成して既約化し、$|p| \le M_W \land d \le M_W$ を満たせば定数 `{ p, d }` に畳み込む（超過時は `E1003` `rational_literal_out_of_range`）。したがって有限桁の 10進リテラルに丸め誤差は生じない。
- **演算子**: `+`・`-`・`*`・`/`・`%`（`a - trunc(a / b) * b`、誤差ゼロ）・`**`（非負整数指数相当、または `Rational.powi`）・単項 `-`・比較 6 種・複合代入 `+=`〜`%=`。
- **明示キャスト `as`**:
  - `r64 as r128`（厳密拡大）、`r128 as r64`（既約化して収まれば厳密、超えれば最近接有理数または飽和、D4 で規定）。
  - 整数 `i8..i128u` → `rW`: `{ n, 1 }`（`|n| > M_W` の符号なし最大値などは飽和）。`rW` → 整数: $\text{trunc}(p / d)$、範囲外は飽和。
  - `f16..f128`／`d32..d128` ↔ `rW`: `rW` → 浮動小数点は単一丸めの最近接偶数丸め $(p / d)$、浮動小数点 → `rW` は正確な有理数値（範囲外は飽和、`NaN` は `0rW`）。
  - [D15](_completed/D15-fixed-point-decimal-primitives.md) が実装済みの場合は `fix64<S>`／`fix128<S>` ↔ `rW` の相互変換も接続する。
- **型クラス**: `Eq`・`Ord`・`Hash`・`Display`・`Format`（既定は `"p/d"` または `"p"`、`f`／`e` 指定時は指定桁へ最近接偶数丸めした 10進表記）・`Parse`（`"3/7"` の分数形式と `"-0.125"` の 10進小数形式の両方を受理）・`Default`（`0rW`）・算術／複合代入クラス。

### Phase 2: `std/Rational.tz`・OEI・連分数近似・エコシステム統合

1. **`std/Rational.tz`（opt-in、D-59 準拠で対象引数は最後）**:
   - 構築・分解: `Rational.make :: i64 -> i64 -> r64`（`den == 0` はトラップ、負の分母は符号正規化）、`Rational.checked_make`（`Maybe`）、`Rational.num`・`Rational.den`・`Rational.to_pair`（必ず既約化した分子・分母を返す。`r128` 版は `make128` 等または型クラス多重化）。
   - 演算・丸め: `Rational.reciprocal`・`Rational.abs`・`Rational.powi :: i32 -> rW -> rW`・`Rational.floor`・`Rational.ceil`・`Rational.trunc`・`Rational.round`・`Rational.round_even`。
   - 検査付き四則: `Rational.checked_add`／`checked_sub`／`checked_mul`／`checked_div`。
   - **分母上限付き最良有理数近似**: `Rational.approximate :: i64 -> r64 -> r64`（Stern-Brocot 木／連分数展開により、分母 $\le \text{max\_den}$ の範囲で誤差最小の既約分数を返す。長い反復ループで意図的に分母膨張を抑えたいときに使う）。
2. **整数スカラーとの OEI（NC19）**:
   - `r64 + i64`・`i64 + r64`・`-`・`*`・`/`（および `r128` と `i128`）。
3. **`const def`・`Json`・`Monoids`・ベンチマーク**:
   - `src/constants.rs`／`src/const_machine.rs` でのコンパイル時有理数評価。
   - `Json.Encode`／`Json.Decode`（精度を失わない `"p/d"` 文字列／数値デコード規則の整備）。
   - `Monoids.Sum`／`Product`、および素朴な毎回ユークリッド `gcd` 実装との 9 サンプル速度比較。

## 設計

- **Stein の Binary GCD**:
  `__builtin_ctzll`（`u64`）／128-bit `ctz` と条件付き減算・右シフトだけで構成する。WASM でも `i64.ctz` 1 命令に落ち、遅い `srem` ループを完全に排除できる。
- **インライン IR のコードサイズ管理**:
  半幅チェック `((na ^ (na >> 63)) | da | (nb ^ (nb >> 63)) | db) >> 31 == 0` は数命令で書けるが、全演算サイトで肥大化しないよう、`define internal fastcc { i64, i64 } @tz.rational.add64(i64 %na, i64 %da, i64 %nb, i64 %db) alwaysinline`（または小さい inline 判定＋`cold` スローパス `@tz_rational_op` 呼び出し）の構造にし、`-O3` でのインライン展開と `-O0`／バイナリサイズ（PM08）のバランスを実測で検証する。

## 前提とする他チケットのインターフェース

- [A23](_completed/A23-integer-overflow-intent.md)・[D01](_completed/D01-display-parse-format.md)・[NC01](_completed/NC01-complex-and-extended-math.md)・[NC19](_completed/NC19-operator-extension-instances.md)・[NC20](_completed/NC20-compound-assignment-and-mutable-index-views.md)。
- 弱い依存 [D15](_completed/D15-fixed-point-decimal-primitives.md): `fix64<S>`／`fix128<S>` との直接 `as` 変換。

## 他チケットへ提供するインターフェース

- `Type::Rational(u16)` および `std/Rational.tz`。

## 実装手順

### Phase 1

1. **変更**: `src/check.rs`、`src/numeric.rs`、`src/polymorph.rs`、`src/type_arena.rs`、`src/diagnostic_kinds.rs`。**内容**: `Type::Rational(u16)`（`64`／`128`）、`NUMERIC_NAMES` への `"r64"`／`"r128"` 追加、接尾辞・文脈リテラル（10進文字列→既約分数）の実装。**確認**: `size_of::<Type>() <= 32`、`cargo test --locked --test rational`、T1。
2. **変更**: GUIDE §6.3・§6.9 の全走査箇所（`ownership.rs`、`exhaustiveness.rs`、`anonymous_union.rs`、`docgen.rs`、`semantic.rs`、`kg/`、`llvm_layout.rs`、`llvm_frame.rs`、`llvm_debug.rs` 等）。**内容**: レイアウト（16／32 bytes）、型クラス組み込みインスタンスを接続する。**確認**: `tsuzuri fmt --check`・`tsuzuri doc`・LSP hover テスト、T1。
3. **変更**: `src/runtime/numeric.c`、`src/runtime/generate.py`、`src/llvm.rs`、`src/llvm_overflow.rs`、`src/llvm_display.rs`、`src/llvm_hash.rs`、`src/abi.rs`。**内容**: 遅延約分インライン高速経路＋Binary GCD スローパス、交差乗算比較、`@checked`、`as` キャスト、正準化 `Hash`・`Display`・`Format`・`Parse` を実装する。**確認**: `sh scripts/check-runtime-includes.sh`、native／WASM × `-O0`／`-O3` E2E 参照テスト、T2。

### Phase 2

4. **変更**: `std/Rational.tz`、`src/stdlib.rs`、`src/check.rs`、`tests/std_argument_order.rs`、`tests/std_examples.rs`。**内容**: `Rational.*` 公開関数群（`make`、`num`、`den`、`approximate`、`checked_*`、丸め API）と整数スカラー OEI を追加する。**確認**: `std_argument_order`、`tsuzuri test --doc`、T1。
5. **変更**: `src/constants.rs`、`src/const_machine.rs`、`std/Json.tz`、`std/Monoids.tz`、`benchmarks/`、`docs/`。**内容**: `const def` 対応、`Json`・`Monoids` 統合、遅延約分の効果を示す 9 サンプルベンチマーク計測と文書更新。**確認**: T2、`node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`。

## テスト計画

- **表現非依存性（遅延約分の健全性）テスト**:
  - 未約分状態を生む計算経路（例: `(1r64 / 6r64) + (1r64 / 6r64)` → 内部 `{ 12, 36 }`）とリテラル `1r64 / 3r64`（内部 `{ 1, 3 }`）で、`==`、`<=`、`Hash.hash`、`to_string`、`Rational.num`／`den`、および境界付近での加算オーバーフロー有無がすべて一致することを検証する。
- **独立参照テスト**:
  - Python `fractions.Fraction` で生成した四則・べき乗・比較・型変換・文字列往復のテストベクタ（循環小数 `1/3, 1/7, 1/97`、極小・極大分母、Knuth 事前約分なしでは中間積が `i128` を溢れるが既約結果は `r64` に収まるケース）を native／WASM × `-O0`／`-O3` で照合する。
- **性能計測**:
  - 短い四則式（5〜10 演算）および中規模計算で、毎回 `gcd` を呼ぶ参照実装・`d64`・`f64` との 9 サンプル比較を `docs/benchmarks.md` に記録する。

## ドキュメント

- `docs/language.md`（`r64`／`r128` 仕様・リテラル・オーバーフローとトラップ・型変換・`Rational` モジュール）
- `docs/architecture.md`、`docs/benchmarks.md`
- `Tsuzuri-Reference`（基本型・演算子・`Rational` 標準ライブラリページ）

## 受け入れ条件

- `0.1r64 + 0.2r64 == 0.3r64` および `(1r64 / 3r64) * 3r64 == 1r64` を含む有理数四則演算が丸め誤差ゼロ・ヒープ確保ゼロで動作すること。
- 遅延約分が完全に観測透過（比較・ハッシュ・表示・オーバーフロー境界が既約表現と同一）であること。
- native／WASM × `-O0`／`-O3` で独立参照と全件一致し、未使用プログラムの出力が変わらず、T2 が通ること。

## 落とし穴

- **未約分表現での偽オーバーフロー**: スローパスで入力 `(na, da)` と `(nb, db)` を約分せずにいきなり `na * db + nb * da` を計算すると、既約なら余裕で収まる値でも中間値で溢れる。スローパスに入った時点でまず両オペランドを Binary GCD で既約化し、さらに $g = \gcd(d_a, d_b)$ で割った $n_a (d_b / g) \pm n_b (d_a / g)$ を倍幅整数で計算すること。
- **`HashMap`／`HashSet` の契約破壊**: 未約分の `{ 2, 6 }` と `{ 1, 3 }` をそのままフィールドハッシュすると `a == b` なのに `hash(a) != hash(b)` になり `HashMap` が壊れる。`llvm_hash.rs` では必ず正規化後の `(p, d)` をハッシュすること（`d64` の `tz_soft_hash_canonical` と同じ原則）。
- **`i64::MIN`／`i128::MIN` の罠**: `num == i64::MIN` を許すと `-x` や `1 / x`（`den = -num`）が表現不能になる。リテラル・キャスト・演算結果のすべてで $|p| \le 2^{W-1}-1, 1 \le d \le 2^{W-1}-1$ の対称不変条件を守ること。

## 対象外

- 任意精度（ヒープ確保・多倍長 `BigInt` ベース）の有理数型（固定幅プリミティブとしてレジスタ速度・`Copy`・確保ゼロを守るため。多倍長有理数が将来必要であれば `BigInt` 上の別 std モジュールとして検討する）。
- 無理数を返す初等関数（`Math.sqrt`／`sin` 等は `Float` 制約のまま `r64`／`r128` には実装しない）。

## 決定事項

- **D1（既定案）型名とビット幅の定義**: `r64`（分子・分母とも 64-bit、全体 16 bytes）と `r128`（分子・分母とも 128-bit、全体 32 bytes）とする。32-bit 成分（全体 8 bytes）は 9 桁強しかなく 10進小数数回の加減算で直ちに分母が溢れるため、実用最小幅を 64-bit 成分とする（代案: 合計ビット幅で `r128`／`r256` と呼ぶ案は、`Complex<f64>` と同じく成分精度 `64`／`128` で呼ぶ方が整数 `i64`／`i128` との対応が直観的なため採らない）。
- **D2（既定案）対称範囲不変条件**: 既約分数 $|p| \le 2^{W-1}-1, 1 \le d \le 2^{W-1}-1$ を有効範囲とし、単項 `-`・`abs`・非ゼロ逆数 `1 / x` を全方位無トラップにする。
- **D3（既定案）オーバーフロー動作**: 有理数のモジュロ折り返しは分母 0 や符号反転など数学的に無意味な値を生むため、`@checked` 内では `OverflowException` を送出し、`@checked` 外では `TrapKind::RationalOverflow` で安全にトラップする（検査付き計算は `Rational.checked_*` で `Maybe` を返す）。
- **D4（既定案）`r128 as r64` の縮小変換**: 既約化して `r64` に収まれば厳密変換、範囲外は分母上限 $M_{64}$ への最良有理数近似（Stern-Brocot 丸め、超過時は `±M_64 / 1` へ飽和）とする。
- **D5（既定案）D-55 登録**: プリミティブ型・接尾辞 `r64`・`r128`、opt-in モジュール `Rational`（`RESERVED_MODULES` +1）、`TrapKind::RationalOverflow`、診断 kind `rational_literal_out_of_range`（`E1003`）。

## 実装と検証（2026-11-30、HEAD `dbaea601` ベース）

- **Phase 1・2 全項目完遂**:
  - `Type::Rational(u16)`（`size_of::<Type>() <= 32` 維持）、`TypedExprKind::Rational(Box<(i128, i128)>)`、対称有効範囲 $|n| \le 2^{W-1}-1, 1 \le d \le 2^{W-1}-1$ の厳密リテラル検査（`E1003` `rational_literal_out_of_range`）、および `TrapKind::RationalOverflow`（`@checked` 内では `Exception.OverflowException` へ変換）を実装した。
  - 実行時支援 `src/runtime/numeric.c`（および `numeric.ll`）に `i128` 除算 libcall を一切生成しない Stein 法 Binary GCD（`tz_rat_gcd64`／`tz_rat_gcd128`）、Knuth 事前約分付き 128-bit／256-bit（固定 4 語 `u64[4]`）加減乗除・剰余、連分数展開（Stern–Brocot 木）による分母上限付き最良有理近似（`tz_rat_approximate`・`tz_rat128_to_rat64`・`tz_rat_from_numeric`・`tz_rat_from_fix`）、単一ステップ最近接偶数丸め変換（`tz_rat_to_numeric`・`tz_rat_to_fix`）、および正準化文字列表示・解析（`tz_rat_format`・`tz_rat_format_spec`・`tz_rat_parse`）を実装した。
  - LLVM IR 生成（`src/llvm.rs`）では、モジュール内 `define internal ... alwaysinline` 補助 `@tz.rat.op{0..3}.b{64|128}`（`entry` ブロック配置 `alloca` によりインライン展開時の動的スタック確保を排除）で同分母加減算と半幅（$< 2^{W/2-1}$）四則演算をレジスタ命令のみで処理し、整数型からの `as` キャストおよび `r64 -> 整数型` キャストもランタイム呼び出しゼロの整数命令列へ直接展開した。
  - 19 個の公開 `Rational.*` 組み込み関数と `std/Rational.tz`（`i64`／`i128` との四則 OEI・複合代入・`@checked` 対応）、`const`／`const def` 評価、`std/Json.tz` 無損失往復、`std/Monoids.tz`（`Sum`・`Product`、非結合的な丸め固定小数点 `Product<fixW<S>>` ($S > 0$) は `E1039` で拒否）、適合性規則 `NUM-034`〜`NUM-036`、および VS Code シンタックス／補完対応を接続した。
- **検証と性能実測**:
  - `tests/rational.rs`（レイアウト不変性・未使用時 IR 完全一致・`const` 評価・匿名共用体・D15 相互キャスト）および `tests/rational.mjs`（ゼロアロケーション・UTF-16／compact 文字列・トラップ・1,280 件の独立 BigInt オラクル照合、native／`wasm32` × `-O0`／`-O3`）が全件通過した。
  - 9 サンプル release 実測（`benchmarks/run-rational.mjs`）において、6 演算循環小数連鎖（$N=10^6$）で `0.601 ms`（毎演算 GCD 参照 `52.548 ms` 比 **87.4x**、`d64` `150.029 ms` 比 **249.6x**、`f64` `2.160 ms` 比 **3.59x** 高速かつ丸め誤差ゼロ）、交互調和累積で `20.204 ms`（毎演算 GCD 参照 `37.393 ms` 比 **1.85x** 高速）を確認し、`docs/benchmarks.md` に記録した。

