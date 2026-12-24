# GC50: 仕様が定数の計算に使えると書いている `Char` の ASCII 関数と、固定小数点・有理数と 2 進浮動小数点の間の `as` が、`const` で拒否される

| 項目 | 内容 |
| --- | --- |
| ID | GC50 |
| 分類 | 不具合（正しいプログラムの拒否。コンパイル時評価の未対応） |
| 優先度 | P3（コンパイルエラーになるだけで、誤った値にはならない。A は `Utf8Char` に変えるか関数を写し、B は実行時に変換すると避けられる） |
| 規模 | M（A だけなら S） |
| 依存 | – |
| 後続 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 関連 | D26・KS03・D15・D16・D11 |
| 親 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 状態 | todo |
| 起票 | 2026-12-23（仕様の「使えるもの」の一覧と、コンパイラの受理を 1 つずつ比べて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の `std/Char.tz` の修正は、ソースの複製に当てて試した。その複製で、`suite_stdlib`（380 件）と `suite_frontend`（635 件）が通った。「進め方」2 の修正は試していない） |
| 承認 | 不要（仕様が使えると書いているものを受理する修正） |
| 影響 | `const` の初期化式と `const def` の本体。評価はコード生成の前なので、バックエンドと最適化レベルには関係しない |
| 主な影響ファイル | `std/Char.tz`, `src/const_rules.rs`, `src/constants.rs`（`cast`、`to_float`）, `tests/removed_features.rs`, `tests/const_eval.rs`, `tests/fixtures/const_functions/Main.tz`, `tests/features.mjs` |
| 再現 | 「現状」を参照 |

## 現状

行番号は HEAD `53d32133` のものです。2 つとも、仕様の表とコンパイラの受理を比べて見つけたもので、モデルは関わりません。

### A. `Char` の ASCII 判定・変換が使えない

```text
const INITIAL: char = Char.upper 't'

def main :: unit -> i32 = \() ->
    do! IO.puts $"{INITIAL}"
    0
```

- 実際の結果: `./Main.tz:1:23: error[E1026]: 'upper' is not a const def; mark it 'const def' or compute the value at runtime`。`Char.is_digit`・`is_lower`・`is_upper`・`is_alpha`・`upper`・`lower` の 6 つとも、`const` の初期化式でも、`const def` の本体でも拒否されます（12 通り）。`Utf8Char` の同じ 6 つは、12 通りとも受理されます。
- 期待する結果と根拠: `T` を出力します。`docs/language/01-overview-and-declarations.md` の「コンパイル時定数」は、初期化式に「`String`／`Utf8String`／`Char`／`Utf8Char` の純粋読み取り・変換関数」が使用可能だと書き、「コンパイル時に評価する関数（`const def`）」の表は、「使えるもの」に「`Char`／`Utf8Char` 変換・ASCII 判定」を挙げています。
- 原因: `std/Char.tz` の 6・13・20・27・34・41 行が、6 つの関数を `pure def` と宣言しています。`std/Utf8Char.tz` の同じ関数は、D26 で `const def` になりました。6 つの本体を `const def` としてプログラムに写すと受理され、`const` の値も正しくなるので、評価器はこの本体に対応しています。

### B. 固定小数点・有理数と、2 進浮動小数点の間の `as` が使えない

```text
const PRICE: fix64<2> = 12.50
const PRICE_F: f64 = PRICE as f64

def main :: unit -> i32 = \() ->
    do! IO.puts $"{PRICE_F}"
    0
```

- 実際の結果: `./Main.tz:2:22: error[E1026]: decimal const casts are unsupported; use a runtime conversion`。このプログラムに decimal 型はありません。反対向きの `const EXACT: r64 = RATE as r64`（`RATE: f64`）は `this const cast is unsupported; keep the conversion in runtime code` になります。`f16`・`f32`・`f64`・`f128` と `fix64<2>`・`fix128<4>`・`r64`・`r128` の間の 32 通りが、すべて定数では拒否され、実行時の関数では受理されます。`const def to_float :: fix64<2> -> f64 = \price -> price as f64` は、実行時にしか呼ばなくても、宣言が拒否されます。
- 期待する結果と根拠: `12.5` を出力します。01 章の「コンパイル時定数」は初期化式に「数値型キャスト」を、`const def` の表は「使えるもの」に「数値型の `as`」を挙げています。例外は「decimal 型については、…他形式との相互キャストはコンパイル時評価では拒否されます」だけで、`fix64<S>` と `r64` の四則演算と比較は定数でも受理されるので、この文は 2 つの型を指しません。`docs/language/06-numerics-recursion-abi.md` の 2 つの節（「10進固定小数点プリミティブ型」と「固定幅有理数プリミティブ型」）は、`as` の丸めを決めたうえで、「`const`／`const def` コンパイル時評価」に対応すると書いています。
- 原因: `src/const_rules.rs` の 697〜701 行は、整数と 2 進浮動小数点、整数と固定小数点、整数・固定小数点・有理数の中のキャストだけを許します。`src/constants.rs` の `cast`（1562〜1640 行）にも、2 進浮動小数点と、固定小数点か有理数の組がありません。`to_float`（1536〜1560 行）は、整数と 2 進浮動小数点以外の元の型を、すべて decimal の誤りとして報告します。

## 進め方

1. A: `std/Char.tz` の 6 つの `pure def` を `const def` に変えます。`const def` は `pure (char -> bool)` を期待する場所にも渡せるので、今の使い方は変わりません。修正を当てたコンパイラで、`Char.is_digit` を `pure (char -> bool)` の引数と `List.filter` に渡せることと、6 つの関数の定数が、範囲の両端と ASCII 以外を含む 14 文字で実行時の呼び出しと一致することを確かめました。`tests/removed_features.rs` の `ks03_char_and_utf8char_new_names_evaluate_in_const_and_pure`（1789 行）に、`Char` の 6 つの定数を足します。`tsuzuri-docs/docs/stdlib/text/char.md` の「すべて `pure def` として定義されており」を直します。
2. B: `src/const_rules.rs` の条件に、2 進浮動小数点と、固定小数点か有理数の組を両方向で加え、`src/constants.rs` の `cast` に 4 つの変換を足します。結果は、`src/runtime/numeric.c` の実行時の変換と、ビットまで一致させます。

| 変換 | 実行時の関数 | 規則 |
| --- | --- | --- |
| 固定小数点 → 2 進浮動小数点 | `tz_fix_to_numeric`（3084 行） | 絶対値 ÷ 10^S を、目的の型へ 1 回だけ最近接偶数丸め。0 は `+0` |
| 有理数 → 2 進浮動小数点 | `tz_rat_to_numeric`（4010 行） | 分子 ÷ 分母を、同じく 1 回だけ丸める |
| 2 進浮動小数点 → 固定小数点 | `tz_fix_from_numeric`（3055 行） | 値 × 10^S を最近接偶数丸め。範囲外と無限大は最小値か最大値、NaN は 0 |
| 2 進浮動小数点 → 有理数 | `tz_rat_from_numeric`（3985 行） | 分子と分母の上限の中の最良近似。無限大は ±M/1、NaN は 0 |

   - `f64` か `f128` へ丸めてから `f16`・`f32` に変えると、2 回丸めることになり、実行時と違う値になります。商と「余りがあるか」を求め、目的の型へ直接丸めます。
   - `src/constants.rs` には 256 ビットの整数の計算（`u256_mul_pow10`、`u256_div128_even`）と、最良近似の `rational_approx_u256`（1994 行）があります。`f128` の仮数は 113 ビット、10^38 は 127 ビットなので、積は 256 ビットに収まります。指数が小さい値は、分母が 256 ビットに収まりません。固定小数点では絶対値が 10^-S の半分より小さい値、有理数では絶対値が 2^-64（`r64`）か 2^-128（`r128`）より小さい値の結果は 0 なので、割る前に 0 にします。
   - `to_float` の decimal のメッセージは、元の型が decimal のときだけに使います。decimal とのキャストは、今と同じく拒否します。
3. B のテストは、`tests/const_eval.rs` に 32 通りを足し、同じ値の実行時の `as` と定数を比べます。値は、0、丸めの中間（ちょうど半分）、最小値と最大値、非正規化数、±無限大、NaN を含めます。`tests/fixtures/const_functions/Main.tz` と `tests/features.mjs` に 1 つずつ足して、WebAssembly でも確かめます。

## 受け入れ条件

- [ ] A: 再現プログラムが `T` を出力する。`Char` の 6 つの関数が、`const` の初期化式と `const def` の本体の 12 通りで受理され、実行時の呼び出しと同じ値になる。
- [ ] A: `def apply :: pure (char -> bool) -> char -> bool` に `Char.is_digit` を渡すプログラムが、今と同じく受理される。
- [ ] B: 再現プログラムが `12.5` を、`const EXACT: r64 = RATE as r64`（`RATE` は `0.375`）が `3/8` を出力する。`const def to_float` の宣言が受理される。
- [ ] B: 32 通りのキャストで、「進め方」3 の値の定数が、native の `-O0`・`-O3` と wasm32 の実行時の `as` と、ビットまで一致する。
- [ ] B: `fix64<2>` と `d64` の間のキャストは、今と同じく `E1026` で拒否される。
- [ ] `node scripts/gen-docs.mjs --check` と `cargo nextest run --locked --test suite_frontend` が通る。

## 対象外

- decimal 型の演算とキャストを定数で使えるようにすること（仕様が拒否すると書いています）。
- `Fixed` と `Rational` のモジュールの関数を `const def` にすること。
