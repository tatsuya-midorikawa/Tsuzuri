# GD77: 固定小数点と有理数の `Parse.parse` が `1_234.5` を読まず、有理数の指数表記が `5.0e-02` になり、固定小数点の最小値の `%` がトラップし、どれも仕様の記述と違う

| 項目 | 内容 |
| --- | --- |
| ID | GD77 |
| 分類 | 不具合（仕様との食い違い。原因の違う 3 件） |
| 優先度 | P3（A は `None` になるので気付け、B は表示だけの違いで、C は最小値を絶対値が最小の負数で割った余りだけで起きる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW26](../_perfs/PW26-wave26-p3-stdlib-collections-serde-regex-numerics-and-tensor.md) |
| 関連 | D15・D16・D07 |
| 親 | [PW26](../_perfs/PW26-wave26-p3-stdlib-collections-serde-regex-numerics-and-tensor.md) |
| 状態 | todo |
| 起票 | 2026-12-23（固定小数点と有理数の仕様の文を 1 つずつ実行して見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜3 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。固定小数点の `%` は、右辺の内部の整数が -1 なら 0 を返す。オーバーフローの検査と分岐がなくなる |
| 影響 | A: `fix64<S>`・`fix128<S>`・`r64`・`r128` の `Parse.parse`。B: `r64`・`r128` の書式 `.Ne`。C: `fix64<S>`・`fix128<S>` の `%`（`const` と `@no_trap` の関数を含む）。どれも native と wasm32 の `-O0`〜`-O3`、`--backend fast` |
| 主な影響ファイル | `src/runtime/numeric.c`（`tz_fix_parse`、`tz_rat_parse_uint`、`tz_rat_parse`、`tz_rat_format_spec`）, `src/runtime/numeric.ll`・`src/runtime/math.ll`（生成物）, `src/llvm/emitter_expr.rs`（`binary`）, `src/constants.rs`（`fixed_binary`）, `src/effects.rs`, `src/kg/sites.rs`, `tests/fixtures/rational/Main.tz`, `tests/fixtures/fixed_point/Main.tz`, `docs/language/03-types-and-memory.md`, `docs/language/05-control-and-expressions.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def main :: unit -> i32 = \() ->
    // A. 数字の間の `_`: f64、固定小数点、有理数 2 つ
    let a: Maybe<f64> = Parse.parse "1_234.5"
    let b: Maybe<fix64<2>> = Parse.parse "1_234.5"
    let c: Maybe<r64> = Parse.parse "1_234.5"
    let d: Maybe<r64> = Parse.parse "1_0/3"
    do! IO.puts $"{Maybe.is_some (ref a)} {Maybe.is_some (ref b)} {Maybe.is_some (ref c)} {Maybe.is_some (ref d)}"
    // B. 指数表記: f64、固定小数点、有理数
    do! IO.puts $"{0.05:.1e} {0.05fx2:.1e} {0.05r:.1e}"
    do! IO.puts $"{0.0:.2e} {0.00fx2:.2e} {0r:.2e}"
    // C. 固定小数点の最小値と、最小値より 0.01 大きい値の剰余
    let low: fix64<2> = -92233720368547758.08
    do! IO.puts $"{(low + 0.01) % (-0.01)}"
    do! IO.puts $"{low % (-0.01)}"
    0
```

- 実際の結果（既定、`-O0`、`-O3`、`--backend fast` で同じ）:

```text
true false false false
5.0e-2 5.0e-2 5.0e-02
0.00e0 0.00e0 0.00e+00
0.00
trap: integer division overflow at ./Main.tz:14:20
```

- 期待する結果:

```text
true true true true
5.0e-2 5.0e-2 5.0e-2
0.00e0 0.00e0 0.00e0
0.00
0.00
```

### A. `_` を含む文字列

- 根拠: `docs/language/06-numerics-recursion-abi.md` の「表示と解析」は、「数値文字列の内部において、アンダースコア `_` は同一数字列の桁と桁の間にのみ配置可能です（例: `1_000`、`0xF_F`、`1.2_5e1_0`）。」と書き、型の例外を挙げていません。同じ値のリテラル `1_234.50` と `1_234.5r` は受理されます。
- 原因（行番号は、以下も HEAD `53d32133` の `src/runtime/numeric.c` のもの）: 整数・浮動小数点・decimal の解析は `_` を読み飛ばします（浮動小数点では `decimal_digits`、1020 行）。`tz_fix_parse`（3173 行）と、有理数の `tz_rat_parse_uint`（4189 行）・`tz_rat_parse`（4222 行）は、数字だけを読みます。

### B. 有理数の指数表記

- 根拠: `docs/language/03-types-and-memory.md` の「文字列補間」は、`.Pe` の指数部を「負数の場合は `-`、正数では先頭の `0` なし」とし、「なお数値 0 に対する出力は `0.00e0` となります。」と書いています。`tsuzuri-docs` の「文字列補間と書式指定」も「正の指数に `+` や先行ゼロは付けません」と書いています。
- 原因: ほかの型が使う `format_exponent`（924 行）と違い、`tz_rat_format_spec`（4112 行）は、C の `printf` と同じく符号と 2 桁以上の指数を書きます（4137 行と 4179〜4185 行）。`tests/fixtures/rational/Main.tz` の 111 行は、この誤った形（`2.50e-02`）を正しい値として確かめています。
- 書式ごとに受理する型の表は、`docs/language/03-types-and-memory.md` の「文字列補間」でも `tsuzuri-docs` の「文字列補間と書式指定」でも、`+` の行と、精度・`e`・`f` の行に、固定小数点と有理数を挙げていません。`docs/language/06-numerics-recursion-abi.md` は、どちらの型でも使えると書いていて、実際に使えます。

### C. 固定小数点の `%`

- 根拠: `docs/language/06-numerics-recursion-abi.md` の「10進固定小数点プリミティブ型（`fix64<S>`・`fix128<S>`）と `Fixed` モジュール」は、`%` を「ゼロ方向切り捨て除算に対応する厳密な剰余 $m_a \bmod m_b$ を返します。」とし、トラップとしてはゼロ除算だけを挙げています。最小値を $-10^{-S}$ で割った厳密な剰余は 0 です。
- 原因: `src/llvm/emitter_expr.rs` の `binary` は、固定小数点の `%` に、整数の `MIN % -1` と同じ検査を付けます（8915〜8924 行）。`src/constants.rs` の `fixed_binary`（1817 行）も同じ条件を断るので、`const` では `E1026` になります。
- `src/effects.rs`（2319〜2323 行と 5105〜5109 行）と `src/kg/sites.rs`（240〜245 行）も、右辺のリテラルが $-10^{-S}$ なら、トラップする演算として数えます。そのため、`@no_trap` の関数に `x % (-0.01)` と書くと `E1031` になります（`x % 0.01` と `x % (-0.02)` は受理される）。
- ほかの形: `fix128<S>` と、小数 0 桁の `fix64<0>`（`low % (-1)`）でも起きます。整数の `MIN % -1` のトラップは、仕様に書かれた動作です。

- 見つけ方: 仕様の文と実行の結果を直接比べて見つけました。モデルの反例ではないので、付録はありません。

## 決定事項

- **D1**（既定案）: 固定小数点の `%` は、右辺の内部の整数が -1 なら、どの桁数でも 0 を返します。仕様の文のとおりで、正しい値を表せるからです。
  - 選ばない案: トラップのままにして、仕様に書く。D15 の設計の表は「`MIN % -1.0` 相当（`S == 0` かつ `b == -1`）は整数と同じくトラップ」としていますが、小数 1 桁以上の場合は決めておらず、仕様にも書かれていません。

## 進め方

1. A: `tz_fix_parse` と `tz_rat_parse` の数字を読むループと `tz_rat_parse_uint` で、前後が数字の `_` を読み飛ばします。それ以外の位置の `_` は、`decimal_digits` と同じく `None` にします。整数部、小数部、指数、分子、分母を、それぞれ 1 つの数字の並びとして数えます。JSON の文字列 `"1_0/3"` も、同じ関数で読むので `r64` の値になります（JSON の数の `1_0` と、固定小数点を読む場所の文字列は、今と同じくエラーです）。
2. B: `tz_rat_format_spec` の指数の部分を、`format_exponent` の 954〜956 行と同じ形（`e`、負なら `-`、先頭に 0 のない数字）にします。`tests/fixtures/rational/Main.tz` の期待値を `2.50e-2` に直します。`docs/language/03-types-and-memory.md` と、`tsuzuri-docs` の「文字列補間と書式指定」の表では、`+` の行と、精度・`e`・`f` の行に、固定小数点と有理数を足します。
3. C（D1 の既定案）: `binary` では、右辺が -1 なら 1 に置き換えて `srem` を計算し、オーバーフローの検査を消します（`x % 1` も 0 なので、結果は同じ）。`fixed_binary` も、右辺が -1 なら 0 にします。`src/effects.rs` の 2 か所と `src/kg/sites.rs` では、固定小数点の `%` を `/` と同じ扱いにし、0 でないリテラルの右辺ならトラップしないと数えます。`docs/language/05-control-and-expressions.md` の「効果の表明」の `trap` の項目に、固定小数点のリテラルの除数で免除されないのは 0 だけであることを足します。
4. `numeric.ll` と `math.ll` を、`_features/GUIDE.md` の 2.2 の手順（Clang 22.1.8）で作り直します。GD66・GD71・GD73 も同じ 2 つのファイルを作り直すので、1 つずつ取り込みます。`tz_rat_parse` を変える GD66 を、必ず先にします。
5. 1〜3 の変更は、次の 2 つの方法で確かめました。確かめた環境に Clang 22.1.8 がなかったので、`numeric.ll` は変わる関数だけを Clang 23.1.8 の出力に置き換えました。
   - `numeric.c` の複製を C として呼びました。A は、`_` を規則どおりに取り除いた文字列を今のコードで読んだ結果と、乱数で作った 60,000 個の文字列（4 つの型で 240,000 回）で比べ、違いは 0 回でした。`_` のない文字列の結果は変わりません。B は、正確な計算で作った 15,000 個の表記と同じでした。
   - 変更を、4 に挙げた 3 つのチケットの修正と一緒に当てたコンパイラでは、「受け入れ条件」の 1〜5 つ目がすべて成り立ち、6 つ目のテストと、`suite_types` の `effects_trap` も通りました。
6. テスト: 上のプログラムの値を、2 つの fixture に足します（`tests/features.mjs` の `fixed_point` と `rational` が、native と wasm32 で実行する）。

## 受け入れ条件

- [ ] 再現プログラムが、既定、`-O0`、`-O3`、`--backend fast` で「期待する結果」の 5 行を出し、終了コード 0 で終わる。
- [ ] A: `fix64<2>`・`fix128<2>` で `1_234.5` と `1e1_0` が値になる。`r64`・`r128` で `1_234.5`・`1e1_0`・`1_0/3`・`1/1_0` が値になる。どの型でも `_1`・`1_`・`1__0`・`1_.5`・`1e_2` は `None` で、有理数の `1_/3`・`1/_3` も `None` になる。
- [ ] B: `$"{1234.5r:.2e}"` が `1.23e3`、`$"{9.96r:.1e}"` が `1.0e1`、`$"{1e-30qr:.3e}"` が `1.000e-30` になる。
- [ ] C: `fix64<0>`・`fix64<2>`・`fix128<2>` の最小値を、内部の整数が -1 の値で割った余りが、実行時も `const` でも 0 になる。右辺が 0 の `%` は、今と同じく `integer division by zero` でトラップする。整数の `MIN % -1` は、今と同じくトラップする。
- [ ] C: `@no_trap def cents :: fix64<2> -> fix64<2> = \x -> x % (-0.01)` が `tsuzuri check` を通り、`@no_trap def rest :: i64 -> i64 = \x -> x % (-1)` は、今と同じく `E1031` になる。
- [ ] `node tests/fixed_point.mjs target/debug/tsuzuri`、`node tests/rational.mjs target/debug/tsuzuri`、`node tests/features.mjs target/debug/tsuzuri rational fixed_point`、`cargo nextest run --locked --test suite_numeric rational fixed_point` が通る。

## 対象外

- 1,024 文字を超える有理数の文字列（GD66）。
- 範囲を超える丸め（GD73）。
