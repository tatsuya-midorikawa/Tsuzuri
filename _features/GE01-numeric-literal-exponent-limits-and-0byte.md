# GE01: 数値リテラルの変換（`src/numeric.rs`）が、指数が `i32`・`i64` の限界にあるとコンパイラのパニック、範囲外の 10 進リテラルの受理、値が 0 のリテラルの拒否を起こし、字句解析（`src/lexer.rs`）が `0byte` を 2 進リテラルと読んで `E0001` にする

| 項目 | 内容 |
| --- | --- |
| ID | GE01 |
| 分類 | 不具合（コンパイラのパニック、仕様が拒否するリテラルの受理、仕様が認めるリテラルの拒否） |
| 優先度 | P3（欠陥 1〜3 は、指数が `i32` か `i64` の限界に達するリテラルだけで起き、欠陥 4 は `0byte` の 1 つの綴りだけで、`0uy` と書けば避けられるため） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 関連 | [D15](_completed/D15-fixed-point-decimal-primitives.md)（`fixed_point_literal` を追加したチケット）, [D16](_completed/D16-rational-primitives.md)（`rational_literal` を追加したチケット）, [NL04](_completed/NL04-sbyte-byte-ubyte-short-suffix-priority.md)（`0xFFbyte` の字句解析と整形を直したチケット。`0byte` は対象に入っていない）, [GD58](_completed/GD58-bigint-wide-literals-type-alias-and-patterns.md)（2^128 以上の整数リテラルを `rational_literal`・`fixed_point_literal` に渡すチケット。指数のない文字列を渡すだけで、指数の変換は変えないので、どちらを先に直してもよい） |
| 親 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（`docs/language.md:6086`・`:6111`・`:6122`・`:6167` と `NUM-036` が定める動作に合わせる修正で、言語仕様は変えない） |
| 影響 | 欠陥 1: 丸めで桁が繰り上がり、指数が `i32::MAX` になる `d32`・`d64`・`d128` のリテラル。欠陥 2: 指数が `i64::MIN` になる `r64`・`r128` のリテラル。欠陥 3: 値が 0 か、0 に丸められる `d32`・`d64`・`d128` のリテラルと、値が 0 の `r64`・`r128`・`fix64<S>`・`fix128<S>` のリテラルで、書いた指数が `i32`（10 進）か `i64`（有理数・固定小数点）に入らないもの。欠陥 4: `0byte` を書いたプログラム |
| 主な影響ファイル | `src/numeric.rs`（`decimal_literal`、`rational_literal`、`fixed_point_literal`）, `src/lexer.rs`（`Lexer::number`、`numeric_suffix`）, `tests/rational.rs`, `tests/fixed_point.rs`, `tests/decimal_fast_path.rs`, `tests/formatter.rs` |
| 再現 | 「現状」を参照 |

## 現状

再現の共通事項は次のとおりです。

- 各プログラムを 1 つのディレクトリの `Main.tz` に置き、`target/debug/tsuzuri check Main.tz` を実行します。値を見るときは `target/debug/tsuzuri run Main.tz -O0` を実行します。
- 「dev」は `target/debug/tsuzuri`（オーバーフロー検査あり）、「release」は `target/release/tsuzuri`（オーバーフロー検査なし。現在の `src/numeric.rs` を含む）です。
- 4 件とも、コード生成より前の字句解析と型検査で起きます。実行したのは macOS arm64 だけで、ほかのホスト、WASM ターゲット、`--backend fast` では実行していません。

### 欠陥 1: `decimal_literal` の繰り上がりが、`i32::MAX` の指数に 1 を足す（`src/numeric.rs:914-917`）

`decimal_literal`（`:875-938`）は、有効桁数を超える桁を丸め、係数が `10^有効桁数` になったら、係数を 10 で割って指数に 1 を足します。

```rust
    if coefficient == 10u128.pow(precision as u32) {
        coefficient /= 10;
        exponent += 1;
    }
```

`exponent` は `i32` で、`:916` の加算だけが検査なしです。値が範囲外かどうかの判定（`:925-927`）は、この後にあります。

```text
let x = 99999995e2147483646hm
Debug.print x
```

- 結果（dev の `check`）: `src/numeric.rs:916:9` で `attempt to add with overflow` とパニックし、終了コードは 101 です。
- 結果（release の `run`、`-O0` と `-O3`）: 指数が `i32::MIN` に折り返して `:925` の判定を通り、`1000000` を出力して終了コード 0 で終わります。
- 期待: `E1009`（`decimal literal is out of range`）。`docs/language.md:6111` は「オーバーフローによって無限大へ丸められてしまう浮動小数点リテラルはコンパイルエラーとなります」と定めます。`d32` の指数範囲は -95〜96 です（`docs/language.md:6125`）。

起きる条件は、「書いた指数 − 小数部の桁数 + 丸めで捨てる桁数」が 2147483647 で、かつ丸めで係数が `10^有効桁数` に繰り上がることです。

| リテラル | dev の `check` | release の `run -O0` |
| --- | --- | --- |
| `99999999999999995e2147483646m`、`let x: d64 = 99999999999999995e2147483646` | パニック | `1e+15` |
| `99999999999999999999999999999999995e2147483646qm` | パニック | `1e+33` |
| `9999999.95e2147483647hm`、`999999995e2147483645hm` | パニック | `1000000` |
| `-99999995e2147483646hm` | パニック | `-1000000` |
| `const X: d32 = 99999995e2147483646` | パニック | `1000000` |
| `match` のパターン `99999995e2147483646`（`d32`） | パニック | 受理される |
| `99999995e2147483645hm`（指数が 1 小さい） | `E1009` | `E1009` |
| `99999994e2147483646hm`（繰り上がらない） | `E1009` | `E1009` |

指数が限界から離れていれば、繰り上がりは正しく処理されます。dev で `99999995e88hm` は `1e+96`、`99999994e89hm` は `9.999999e+96`、`99999995e89hm` は `E1009` です。

### 欠陥 2: `rational_literal` が、`i64::MIN` の指数の符号を反転する（`src/numeric.rs:478`）

`rational_literal`（`:391-505`）は、指数から小数部の桁数を引き、末尾の 0 の数を足した `effective_exp`（`i64`）を求めます（`:450-453`）。負の場合は `:478` の `let k = (-effective_exp) as u64;` を実行し、`effective_exp` が `i64::MIN` だと符号の反転がオーバーフローします。`fixed_point_literal` の同じ計算（`:154`）は `effective_exp.unsigned_abs()` を使い、`tests/fixed_point.rs:106` にテストがあります。

```text
let x = 1e-9223372036854775808r
Debug.print x
```

- 結果（dev の `check`）: `src/numeric.rs:478:13` で `attempt to negate with overflow` とパニックし、終了コードは 101 です。
- 期待: `E1003`（`rational literal is outside the range of r64`）。`docs/language.md:6167` は、分子か分母が上限を超えるリテラルを「`E1003`（`rational_literal_out_of_range`）で拒否します」と定めます。`NUM-036`（`spec/rules/NUM.md:42`）も、範囲外の有理数リテラルをコンパイル時に拒否すると定めます。

release では、折り返した値から正しい `k`（2^63）が求まり、期待どおり `E1003` になります。パニックするのは、dev のようにオーバーフロー検査が有効なビルドだけです。

| リテラル | dev の `check` |
| --- | --- |
| `1e-9223372036854775808qr`、`-1e-9223372036854775808r` | パニック |
| `let x: r64 = 1e-9223372036854775808`、`const X: r64 = 1e-9223372036854775808` | パニック |
| `let x: r128 = 0.1e-9223372036854775807`（小数部で `i64::MIN` になる） | パニック |
| `match` のパターン `1e-9223372036854775808`（`r64`） | パニック |
| `1e-9223372036854775807r`、`10e-9223372036854775808r`、`1e-9223372036854775809r` | `E1003`（正しい） |

### 欠陥 3: 指数を `i32`・`i64` へ変換してから、値が 0 かどうかを調べる（`src/numeric.rs:885`・`:891`・`:432`・`:135`）

3 つの変換関数は、指数の文字列を固定幅の整数へ変換し、入らなければその場で「範囲外」のエラーを返します。仮数が 0 かどうかの判定は、その後にあります。

| 関数 | 指数の変換 | 0 の判定 |
| --- | --- | --- |
| `decimal_literal` | `:885`（`parse::<i32>()`）、`:891`（小数部の桁数を引く `checked_sub`） | `:892-894`。0 への丸めは `:895-920` |
| `rational_literal` | `:432`（`parse::<i64>()`） | `:444-447` |
| `fixed_point_literal` | `:135`（`parse::<i64>()`） | `:140-143` |

```text
let a = 1e-2147483649m
let b = 0.1e-2147483648m
let c = 0e2147483648m
let d = 0e-2147483649hm
let e = 0e2147483648qm
let f = 0e9223372036854775808r
let g: fix64<2> = 0e9223372036854775808
let h: d64 = 0e99999999999
Debug.print (a, b, c, d, e, f, g, h)
```

- 結果（dev と release）: `a`〜`e` と `h` は `E1009`（`decimal literal is out of range`）、`f` は `E1003`（`rational literal is outside the range of r64`）、`g` は `E1003`（`fixed-point literal is outside the range of fix64<2>`）です。
- 期待: 受理され、`(0, 0, 0, 0, 0, 0, 0.00, 0)` を出力します。

文書は、リテラルの可否を値で決めています。

- `docs/language.md:6111` がエラーにするのは、無限大へ丸められる浮動小数点リテラルです。0 と、0 に丸められる値は当たりません。`docs/language.md:6122` は最近接偶数丸めを定めます。
- 有理数（`docs/language.md:6167`）と固定小数点数（`docs/language.md:6146`）も、値が表現範囲を超えるときだけ「範囲外」のエラーにします。
- 書ける指数の上限は、どの文書にもありません。

指数が 1 だけ内側なら受理されます。次のプログラムは、dev の `-O0`・`-O3` で `(0, 0, 0, 0, 0, 0, 0, 0, 0.00)` を出力します。2 進浮動小数点型は `rustc_apfloat` で変換するので（`:768-784`）、指数が `i32` や `i64` に入らなくても受理されます。

```text
let a = 1e-2147483648m
let b = 1e-7000qm
let c = 0e2147483647m
let d = 0e-2147483648hm
let e = 0e9223372036854775807r
let f: f64 = 0e99999999999
let g = 1e-99999999999lf
let h = 1e-99999999999f
let i: fix64<2> = 0e9223372036854775807
Debug.print (a, b, c, d, e, f, g, h, i)
```

ほかに確認した綴りは次のとおりです。

| リテラル | dev の `check` | 期待 |
| --- | --- | --- |
| `0.0e-2147483648m` | `E1009` | 0 |
| `0e9223372036854775808fx` | `E1003` | 0（`fix64<0>`） |
| `let a: r128 = 0e-9223372036854775809`、`let b: fix128<2> = 0e-9223372036854775809` | `E1003` | 0 |
| `match` のパターン `0e2147483648`（`d64`） | `E1009` | 受理 |
| `1e2147483648m`、`1e9223372036854775808r` | `E1009`、`E1003` | 同じ（値が範囲外） |
| `let x: fix64<0> = 1e-9223372036854775809` | `E1003`（`fixed_point_literal_out_of_range`） | `E1003`（`fixed_point_literal_inexact`） |

最後の行は、診断の種別だけが違います。値は 0 より大きく 10^0 より小さいので、`docs/language.md:6146` では「$10^{-S}$ 未満の非ゼロ有効桁を含むリテラル」です。指数が 1 大きい `1e-9223372036854775808` は、正しい `fixed_point_literal_inexact` になります。

### 欠陥 4: `0byte` の `0b` を 2 進の接頭辞として読む（`src/lexer.rs:896-906`）

`Lexer::number` は、残りのソースが `0b` で始まれば基数を 2 にし（`:898-899`）、続く 2 進数字を読みます（`:906`）。`0byte` の `b` はサフィックス `byte` の先頭ですが、`y` が 2 進数字ではないのでエラーになります。

```text
let a = 0byte
Debug.print a
```

- 結果（dev と release）: `./Main.tz:1:11: error[E0001]: expected a digit`、終了コード 1 です。`tsuzuri fmt` も同じエラーで止まり、ファイルを変えません。
- 期待: `0uy` と同じ `i8u` の 0 として受理され、`0` を出力します。`tsuzuri fmt` は `0uy` に書き換えます。

`docs/language.md:6086` は `byte` をサフィックスとして受理し、直前の数字に条件を付けていません。`docs/language.md:6084` の 2 進表記は「`0b` プレフィックスによる 2 進表記」で、`0byte` には 2 進数字がないので、10 進の 0 と `byte` としか読めません。

- `[0byte, 1byte]`（`[byte]`）も `E0001` です。
- `10byte`・`00byte`・`0ubyte`・`0sbyte`・`0x0byte`・`0b0byte`・`0uy` は受理されます。`b` で始まるサフィックスは `byte` だけなので、ほかのサフィックスでは起きません。
- `tsuzuri fmt` は、サフィックスを別の関数 `numeric_suffix`（`src/lexer.rs:23-67`）で切り出します。この関数も `0b` だけで基数 2 を選ぶ（`:27-28`）ので、`0byte` のサフィックスを `yte` と読みます。`Lexer::number` だけを直すと、`0byte` は受理されますが `0uy` に書き換えられません。

### 形式モデルでの反例

Lean 4 の `impl` は、第 1 引数が `true` ならオーバーフロー検査ありのビルドを表します。残りの引数は、型か幅、仮数の数字、小数部の桁数、指数です。3 つ目の定理は `rational_literal` のモデルです。

```text
theorem cex_carry_panics_checked :
    impl true d32 [9, 9, 9, 9, 9, 9, 9, 5] 0 2147483646 = .panic
theorem cex_carry_accepted_unchecked :
    impl false d32 [9, 9, 9, 9, 9, 9, 9, 5] 0 2147483646 = .ok 1000000 (-2147483648)
theorem cex_zero_rejected :
    impl true 64 [0] 0 9223372036854775808 = .rangeError
    ∧ spec 64 0 9223372036854775808 = some (0, 1)
    ∧ impl true 64 [0] 0 9223372036854775807 = .ok 0 1
```

F* の補題は、欠陥 2 のパニックが起きる必要十分条件と、`0b` で始まる字句が 2 進数字を必要とすることを示します（48 は `0`、49 は `1`、98 は `b`）。

```text
let rational_exponent_panic_iff (exp_text:int) (fractional trailing_zeros:nat)
  : Lemma (rational_exponent true exp_text fractional trailing_zeros = ExpPanic
           <==> exp_text - fractional + trailing_zeros = i64_min /\ in_i64 exp_text /\ in_i64 (exp_text - fractional))
let zero_b_is_always_the_binary_prefix (rest:list chr)
  : Lemma (Some? (scan (48 :: 98 :: rest)) ==> (Cons? rest /\ (hd rest = 48 \/ hd rest = 49)))
```

指数が限界から離れた範囲では、`d32` のリテラル約 437 万個と `r64`・`r128` のリテラル 469,530 個ずつの網羅で、変換が正しい値か範囲外エラーになることを証明しました。字句解析は、`0 1 b y t e x _` の 7 文字以下の字句 599,186 個のうち、`0byte` だけが仕様と違います。固定小数点の欠陥 3 はモデルに含めず、プログラムだけで確認しました。

## 進め方

1. **指数の変換を 1 つの関数にまとめます**（`src/numeric.rs`）。ソースは最大 4 MiB（`MAX_SOURCE_BYTES`、`src/syntax.rs:7`）なので、指数の絶対値が 2^40 を超えるリテラルは、仮数が何桁でも、0・アンダーフロー・範囲外のどれになるかが変わりません。

   ```rust
   /// The written exponent of a literal, limited to ±2^40. A source file has at most 4 MiB, so
   /// a larger exponent cannot change whether the value is zero, underflows or overflows.
   fn literal_exponent(text: &str) -> i64 {
       const LIMIT: i64 = 1 << 40;
       text.parse::<i64>()
           .unwrap_or(if text.starts_with('-') { -LIMIT } else { LIMIT })
           .clamp(-LIMIT, LIMIT)
   }
   ```

   `Lexer::number` が指数に 1 桁以上の数字を要求するので（`src/lexer.rs:920-927`）、`parse` が失敗するのは `i64` に入らないときだけです。

2. **`decimal_literal` の指数を `i64` にします**（欠陥 1 と 3）。
   - `:885` を `(mantissa, literal_exponent(exponent))` に、`:891` を `i64` の引き算にし、`minimum`・`maximum` も `i64` へ変換します。
   - `:911-913` の `i32` への変換をやめ、`exponent += discard;` とします。`:916` の加算は `i64` ではオーバーフローせず、範囲外かどうかは `:925-927` の判定で決まります。
   - 仮数が 0 のときの戻り値（`:892-894`）は変えません。`0m` と同じビットを返します。

3. **`rational_literal` と `fixed_point_literal` を直します**（欠陥 2 と 3）。
   - `:432` と `:135` の `e.parse::<i64>().map_err(...)?` を `literal_exponent(e)` にします。
   - `:478` を `let k = effective_exp.unsigned_abs();` にします。手順 1 の後は `i64::MIN` になりませんが、`:154` と同じ書き方にそろえます。

   手順 1〜3 の関数だけを取り出して単独でコンパイルし、指数 -6400〜6399 と 28 種類の仮数で、現在の関数と結果（値のビットか診断の種別）が一致することを確認しました。

4. **`0byte` を 10 進として読みます**（欠陥 4、`src/lexer.rs`）。次の関数を追加し、`Lexer::number`（`:898`）と `numeric_suffix`（`:27` の `0b` の判定）の両方で使います。

   ```rust
   /// Whether `text` starts with the binary prefix. In `0byte` the `b` belongs to the suffix.
   fn binary_prefix(text: &str) -> bool {
       text.starts_with("0b") && !text.starts_with("0byte")
   }
   ```

   `0b` の直後が `y` の字句は現在すべて `E0001` なので、受理されているプログラムの読み方は変わりません。`0bytes` や `0byte1` は `E0001` のままで、メッセージが `invalid numeric literal or type suffix` に変わります。`0b`・`0b2`・`0b_1` のメッセージは変わりません。「2 進数字が続くときだけ基数 2 にする」方法は、`0b2` のメッセージが変わるので採りません。

   構文解析の結果を保存するキャッシュの `FRONTEND_FORMAT`（`src/frontend_cache.rs:35`）は上げません。`0byte` を含むソースは今まで構文解析に成功せず、ほかの字句は同じトークンになります。

5. **回帰テストを追加します**。

   `src/numeric.rs` の `mod tests`（`decimal_literal` と、有理数・固定小数点の変換関数を直接呼びます）:

   | 呼び出し | 期待 |
   | --- | --- |
   | `decimal_literal` の `99999995e2147483646`・`9999999.95e2147483647`・`999999995e2147483645`（32）、`99999999999999995e2147483646`（64）、35 桁の `99999999999999999999999999999999995e2147483646`（128）、`1e2147483648`（64） | `DecimalLiteralOutOfRange` |
   | `decimal_literal` の `0e2147483648`・`0.0e-2147483648`（64）、`0e-2147483649`（32）、`0e2147483648`（128） | `decimal_literal("0", ...)` と同じ値 |
   | `decimal_literal` の `1e-2147483649`・`0.1e-2147483648`（64） | `decimal_literal("1e-2147483648", 64, ...)` と同じ値 |
   | `rational_literal` の `1e-9223372036854775808`（64 と 128）、`1e9223372036854775808`（64） | `RationalLiteralOutOfRange` |
   | `rational_literal` の `0e9223372036854775808`・`0e-9223372036854775809`（64） | `(0, 1)` |
   | `fixed_point_literal` の `0e9223372036854775808`（64、スケール 2） | `0` |

   0 に丸めた値と、書かれた 0 は、ビットが違います（前者の指数は型の最小値、後者は 0）。そのため、2 行目と 3 行目は比べる相手が違います。

   そのほかのテストは次のとおりです。

   - `tests/rational.rs` の `type_size_invariant_and_literal_range_checks`（`:44`）: 拒否の一覧（`:59`）に `let x = 1e-9223372036854775808r64\n0` と `let x: r128 = 0.1e-9223372036854775807\n0` を、受理に `let z: r64 = 0e9223372036854775808\nRational.num z` を足します。
   - `tests/fixed_point.rs` の `strict_literals_reject_inexact_or_overflowing_values_at_compile_time`（`:79`）: 受理に `let z: fix64<2> = 0e9223372036854775808\nFixed.to_raw z` を、`FixedPointLiteralInexact` の拒否に `let x: fix64<0> = 1e-9223372036854775809\n0` を足します。
   - `tests/decimal_fast_path.rs`: `let z: d64 = 0e2147483648\n0` が受理されることを確認するテストを足します。
   - `src/lexer.rs` の `lexes_short_suffixes_and_byte_literals`（`:1840`）: `0byte` が `Integer("0i8u")` になること、`numeric_suffix("0byte")` が `byte` になること、`0b`・`0b2`・`0b_1`・`0bytes`・`0byte1` が `E0001` であることを足します。`0b1` と `0b1byte` は、これまでどおり 2 進（`Integer("0b1")`・`Integer("0b1i8u")`）として読まれることも確認します。
   - `tests/formatter.rs` の `nl01_normalizes_type_name_and_alias_suffixes_to_canonical_short_forms`（`:1352`）: 入力の `ints` に `0byte`、期待値に `0uy` を足します。`0b101uy` と `0xFFb` が変わらないことは、このテストの `preserved` が確認しています。

6. **検証します**。`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo nextest run --locked --lib numeric::tests lexer::tests`、`cargo nextest run --locked --test suite_numeric rational:: fixed_point:: decimal_fast_path::`、`cargo nextest run --locked --test suite_frontend formatter::` を実行します。`docs/language.md` と `tsuzuri-docs` は修正後の動作をすでに記述しているので変更せず、そのことを PR の説明に書きます。

## 受け入れ条件

- [ ] 欠陥 1 のプログラムと、表で「パニック」とした綴りが、dev と release のどちらの `check` でも `E1009` になる。
- [ ] 欠陥 2 のプログラムと、表で「パニック」とした綴りが、dev の `check` で `E1003`（`rational literal is outside the range of ...`）になる。
- [ ] 欠陥 3 の 1 つ目のプログラムが `(0, 0, 0, 0, 0, 0, 0.00, 0)` を、2 つ目のプログラムが `(0, 0, 0, 0, 0, 0, 0, 0, 0.00)` を `-O0` と `-O3` で標準エラー出力へ出力し、終了コードが 0 になる。最後の表の各行も「期待」の列のとおりになる。
- [ ] 欠陥 4 のプログラムが `0` を標準エラー出力へ出力し、`let a: [byte] = [0byte, 1byte]` が受理される。`tsuzuri fmt` が `0byte` を `0uy` に書き換え、2 回目の実行で変更がない。
- [ ] 現在受理される次の綴りの値が変わらない: `99999995e88hm`（`1e+96`）、`99999994e89hm`（`9.999999e+96`）、`0b0byte`・`00byte`・`0x0byte`（どれも `0`）、`10byte`（`10`）。
- [ ] 「進め方」5 のテストがあり、「進め方」6 のコマンドがすべて通る。
- [ ] `node scripts/slot.mjs -- cargo nextest run --locked --workspace` と `node scripts/check-pr-ready.mjs` が通る。

## 対象外

- 2^128 以上のサフィックスなし整数リテラルが、`bigint` や `f64` の文脈でも `E0002` になる不具合（`src/parser.rs` の `integer`）。[GD58](_completed/GD58-bigint-wide-literals-type-alias-and-patterns.md) で扱います。
- サフィックスのない数値リテラルをまとめて型付けするときに、結果が要素の順序で変わる不具合（[GA82](_completed/GA82-unsuffixed-literal-group-typing-order.md)）。
- `Rational.approximate` と有理数の `+`・`-` の不具合（[GD71](_completed/GD71-rational-approximate-and-zero-plus-min.md)）と、実行時の `Parse.parse`、有理数の指数表記、固定小数点の `%` の不具合（[GD77](GD77-fixed-rational-parse-exponent-remainder.md)）。どちらもリテラルの変換は変えません。
- 補間文字列の最初の `{B}` が `E0001` になる不具合（`src/lexer.rs` の `no_byte_suffix`、[GD39](_completed/GD39-bare-return-operand-and-interpolation-b-hole.md)）。
- `fx`・`qfx` のスケールを省略したとき、書いた指数からスケールを決める規則。`0e-19fx` のように値が 0 でも、スケールが上限を超えれば `E1003` のままです。
