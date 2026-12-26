# GD58: 2^128 以上のサフィックスなしの整数リテラル、型別名を宣言したプログラムの型名 `bigint`、パターンの `0n` が、仕様どおりに書いてもコンパイルエラーになる

| 項目 | 内容 |
| --- | --- |
| ID | GD58 |
| 分類 | 不具合（正しいプログラムの拒否。構文解析と名前解決の抜け） |
| 優先度 | P2（仕様の例 `let b: bigint = 2` が、使っていない `type` の宣言が 1 つあるだけで `E1004` になる。値の誤りはなく、`BigInt` と書く、サフィックスを付ける、パターンではサフィックスを外す、のどれかで避けられる） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW19](../_perfs/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 関連 | NL01・NL02・A05・GA80・GA82 |
| 親 | [PW19](../_perfs/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（整数とパターンの仕様を調べ、書ける形を 1 つずつ試して見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜3 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。公開の宣言でも、型名 `bigint` を `BigInt` と同じ型として受理する |
| 影響 | `bigint` を使うプログラムと、2^128 以上の整数を `f64`・`f128`・`d64`・`d128` に書くプログラム。構文解析と型検査で拒否されるので、`check`・`build`・`run`・`test` のすべてと、すべてのターゲットに影響する |
| 主な影響ファイル | `src/parser.rs`（`Parser::literal`、`integer`、`can_start_pattern`）, `src/syntax.rs`（`ExprKind`）, `src/syntax_codec.rs`, `src/frontend_cache.rs`（`FRONTEND_FORMAT`）, `src/check/checker_expr.rs`（`integer`、`untyped_number` ほか）, `src/numeric.rs`（`ensure_exact_integer_in_float`）, `src/polymorph.rs`・`src/polymorph/specializer.rs`・`src/const_machine.rs`（同じ関数の呼び出し元）, `src/constants.rs`（`validate`）, `src/const_type_expr.rs`（`resolve_expr_in_type_mode`）, `src/anonymous_union.rs`（`literal_class`）, `src/check.rs`（`TypeAliasExpansion::expand`、`validate_public_type`）, `src/parse_control.rs`（`pattern_atom`、`named_pattern` ほか）, `tests/specs.rs`, `tests/type_aliases.rs`, `tests/pattern_matching.rs` |
| 再現 | 「現状」を参照 |

## 現状

`bigint` の値の書き方に関わる、原因が別の 3 つの不具合です。行番号は HEAD `53d32133` のものです。

### A. 2^128 以上のサフィックスなしの整数リテラルが、期待される型に依らず `E0002` になる

- 再現プログラム（`Main.tz`）と、`tsuzuri run Main.tz` の結果:

```text
def main :: unit -> i32 = \() ->
    let b: bigint = 340282366920938463463374607431768211456
    do! IO.puts (str b)
    0
```

```text
./Main.tz:2:21: error[E0002]: integer literal is too large
```

| 期待される型 | 受理される | `E0002` になる |
| --- | --- | --- |
| `bigint` | 2^128 − 1、サフィックス付きの 2^128（`…456n`） | 2^128、−2^128、`0x`・`0b` で書いた 2^128、`1n + 2^128`、`2^128 + 1n`、`[1n, 2^128]`、パターンの 2^128 |
| `f64`・`f128` | 2^127、`f64` の `…456lf` | 2^128（丸めなしで表せる） |
| `d128` | 10^38、10^39 に `qm` を付けたもの | 10^39（丸めなしで表せる） |
| 整数型、または型が決まらない | （2^128 − 1 は `E1009`） | 2^128（拒否は正しいが、コードが `E1009` ではない） |

- 期待する結果と根拠: 2^128 が表示されるはずです。`docs/language/06-numerics-recursion-abi.md` は次のように書いています。
  - 「数値仕様」: 「浮動小数点型・decimal 型・固定小数点型・有理数型・`bigint` が期待される文脈にサフィックスなし整数リテラルを記述した場合、自動的にその型の値として解釈されます（例: `let r: f64 = 2`、`let b: bigint = 2`）。」浮動小数点型と decimal 型で拒否されるのは、「丸めなしに厳密表現できない値」（`E1009` の `float_literal_inexact`）だけです。
  - 「bigint」: 「`bigint` 型は、メモリが許す限り無限の桁数を表現可能な任意精度多倍長整数型であり」
  - 「数値仕様」: 「`i32` の表現範囲に収まらず文脈からも型が決まらない巨大な整数リテラルはコンパイルエラー（`E1009`）となる」
- 原因: 期待される型を知らない構文解析が、値を `u128` に読み込みます。`Parser::literal`（`src/parser.rs` 9156〜9159 行）が、サフィックスなしのトークンに `integer`（9504〜9523 行）を呼び、`u128` に収まらないと `E0002` を返します。型を知っている `Checker::integer`（`src/check/checker_expr.rs` 14992〜15091 行）は、`u128` しか受け取りません。`n`・`lf`・`qm` などを付けたトークンは文字列のまま検査器へ渡るので、桁数の制限がありません。

### B. 型別名を 1 つ宣言すると、型名 `bigint` が `E1004` になる

- 再現プログラムと、`tsuzuri run Main.tz` の結果:

```text
type Meters = i64

def main :: unit -> i32 = \() ->
    let b: bigint = 2
    do! IO.puts (str b)
    0
```

```text
./Main.tz:4:12: error[E1004]: unknown record, union, or type alias 'bigint'
```

1 行目を消すと `2` が表示されます。別名を使っている必要はなく、同じプログラムのほかのファイルにあっても同じです。`Gen.for_all` を使うテストがあるだけでも起きます。標準ライブラリの `Gen` が `type Source`（`std/Gen.tz` 3 行）を宣言しているからです。

| `bigint` を書く場所 | 別名なし | 別名あり |
| --- | --- | --- |
| ローカル変数とラムダの引数の注釈、`Maybe<bigint>`、`[bigint]`、`:? bigint as b`、型引数の指定 `::<bigint>`、class のメソッド、`private` の `def`・`record`・`union` | 受理 | `E1004` |
| 公開の `def`・`record`・`union`（例: `def next :: bigint -> bigint`） | `E1004` | `E1004` |
| 型別名の右辺（`type Big = bigint`）と、型別名の引数 | – | `E1004` |

どの場所でも、`BigInt` と書けば受理されます。

- 期待する結果と根拠: どちらのプログラムも `2` を表示するはずです。A で引用した文が、`let b: bigint = 2` を例に挙げています。`docs/language/01-overview-and-declarations.md` の「型別名」は、「型別名は定義元の型と完全に同一のものとして扱われ、所有権、借用、型クラス解決、公開 ABI、および実行時表現に何ら差異を生じさせることはありません」と書いています。公開の宣言については、`docs/language/06-numerics-recursion-abi.md` の「bigint」が「`BigInt.of_i64 : i64 -> bigint`」のようにシグネチャで使い、制限を書いていません。
- 原因: `bigint` は組み込みの数値型の表（`crate::numeric::primitive`）になく、`resolve_type_with_kinds`（`src/check.rs` 11093〜11096 行）が標準ライブラリの `BigInt` に読み替えます。その前に動く 2 つの処理に、この読み替えがありません。
  1. `TypeAliasExpansion::expand`（11724〜11733 行）は、`primitive` でも固定小数点でもない名前を、必ず利用者の型として探します。呼び出し元の `Classes::inline_constraints`（`src/polymorph/classes.rs` 1260〜1263 行）と `reject_field_constraints`（`src/check.rs` 11961〜11964 行）は、プログラム全体に型別名が 1 つもないときだけ、この処理を省きます。
  2. `validate_public_type`（5701〜5705 行）は、公開の宣言の型名を同じ条件で探します。

### C. `n` を付けた `bigint` のリテラルが、パターンに書けない

- 再現プログラムと、`tsuzuri run Main.tz` の結果:

```text
def name :: BigInt -> string = \value ->
    match value with
    | 0n -> "zero"
    | _ -> "other"

def main :: unit -> i32 = \() ->
    do! IO.puts (name 0n)
    0
```

```text
./Main.tz:3:7: error[E0002]: expected a pattern
```

`| 0 ->` と書くと受理され、`zero` が表示されます。2^128 以上の値は、サフィックスなしでは A で拒否されるので、パターンに書く方法がありません。

| 書き方 | エラー |
| --- | --- |
| `5n`、`5I`、`0xFFn`、`(5n)`、`[5n, _]`、`5n :: _`、`5n \| 6n`、`if let`・`while let`・関数ガードの `5n` | `E0002` `expected a pattern` |
| `-5n`、`Some -5n` | `E0002` `a negative pattern requires a numeric literal` |
| `(-5n)`、`Some (-5n)` | `E1020` `expressions are only allowed as recognizer arguments; use 'when' for a guard` |
| `Some 5n`、関数ガードの条件 `\| same 5n v ->` | `E0002` `expected '->' after the pattern and optional guard` |
| `let 5n = v else …` | `E0002` `expected an identifier` |

- 期待する結果と根拠: `zero` が表示されるはずです。`docs/language/05-control-and-expressions.md` の「match と分解」の表は、定数リテラルを「対象の型で比較され」るパターンとし、`bigint` を除いていません。`docs/language/06-numerics-recursion-abi.md` の「bigint」は、`123n` を `bigint` の正準の書き方としています。
- 原因: 字句解析は `n` の付いた数値を `TokenKind::BigInteger` にします。パターンの構文解析が数値のトークンを並べる次の 6 か所に、`Integer` と `Float` だけがあり、`BigInteger` がありません。式の側の同じ一覧（`src/parser.rs` 6726〜6730 行、7643〜7645 行）にはあります。
  - `src/parse_control.rs`: `pattern_atom` の `-` の後ろ（1781〜1784 行）とリテラルの腕（1803〜1808 行）、`named_pattern` の引数の始まり（1851〜1866 行）、`pattern_argument_expression` の `-` の後ろ（1972〜1977 行）、`guard_predicate`（1544〜1559 行）
  - `src/parser.rs`: `can_start_pattern`（5124〜5138 行）

- 見つけ方（A〜C）: 仕様の表にあるリテラルと型名の書き方を、場所ごとに 1 つずつコンパイルして見つけました。実装の抜けがそのままエラーになるので、モデルの付録はありません。

## 進め方

1. A: サフィックスがなく、`u128` に収まらない整数リテラルを、値を 10 進の数字の文字列で持つ新しい式（既定案の名前は `ExprKind::WideInteger`）にします。`0x` と `0b` は、構文解析で 10 進に直します。検査器は、期待される型で次のように決めます。
   - `bigint`: `bigint_literal`（`src/exceptions.rs` 200 行）に文字列を渡します。
   - 2 進と 10 進の浮動小数点型: `float_literal`（`src/numeric.rs` 786 行）に文字列を渡した後、`ensure_exact_integer_in_float`（803 行）と同じ検査をします。この関数は `u128` を受け取るので、文字列で数えるようにします（2 進は末尾の 0 のビットを除いた長さ、10 進は末尾の 0 を除いた桁数）。
   - `Float` の制約だけが付いた推論変数（`[1.5, 2^128]` の 2 つ目など）: 今の `Checker::integer` と同じ条件で `GenericFloat` にします。型が決まった後の丸めの検査は、`src/polymorph.rs` 4561 行、`src/polymorph/specializer.rs` 3624・3645 行、`src/const_machine.rs` 616・651 行にあり、どれも `value.parse::<u128>()` が失敗すると検査を省きます。ここも、すべて数字なら文字列のまま検査するように直します。直さないと、2^128 + 1 がエラーにならずに丸められます。
     `[2^128, 1.5]` のように小数リテラルが後にある形は、小さい整数でも今は `E1005` で、GA82 が検査の順序を変えて受理します。GA82 と順番は問いませんが、後からマージする方で、2^128 が先にある形のテストを足します。
   - 有理数と固定小数点: `rational_literal`・`fixed_point_literal` に文字列を渡します。範囲外なら、今と同じエラーになります。
   - 整数型、または型が決まらないとき: `E1009`（`integer_literal_out_of_range`）にします。

   `ExprKind::BigInt` に読み替えるだけの修正は、`f64` の文脈と、型が決まらない文脈で誤りになるので使えません。新しい式は、`ExprKind::Integer(_, None)` を並べている判定にも足します。`matches!` と、最後の腕が `_` の `match` では、足し忘れてもコンパイルエラーになりません。`src/check/checker_expr.rs` の `untyped_number`（14862 行）、`untyped_numeric_tree`（14871 行）、`is_a40_nested_operator`（11329 行）、`is_a40_literal`（11340 行）、`untyped_number_info`（1769 行）、符号付きのリテラル（2648〜2661 行）、引数のリテラル（5970 行）と、`src/anonymous_union.rs` の `literal_class`（505 行）です。`src/constants.rs` の `validate`（203 行）に足さないと、2^128 を書いた `const K: f64` が `E1026` になります。`src/const_type_expr.rs` の `resolve_expr_in_type_mode`（588 行）に足さないと、型の中の定数式に書いた 2^128 が `E1005` になるので、2^64 を書いたときと同じ `E1009` にします。
   式の種類が増えるので、`src/syntax_codec.rs` に符号化を足し、`FRONTEND_FORMAT`（`src/frontend_cache.rs` 35 行）を上げます。新しい種類に最後の番号（63）を割り当てれば、`pins_encoding_format` の期待値は変わりません。
2. B: `TypeAliasExpansion::expand` の 11724〜11726 行の条件に `name != "bigint"` を足し、名前をそのまま残します。展開した結果を型にするときは、`resolve_type_with_kinds` がもう一度読むので、そこで `BigInt` になります。`validate_public_type` の 5702〜5703 行にも同じ条件を足します（D1）。`BigInt` は公開の型なので、非公開の型が漏れる検査は要りません。
3. C: 数値のトークン（`Integer`・`BigInteger`・`Float`）を判定する関数を 1 つ作り、6 か所で使います。リテラルの式は、今と同じ `self.literal()` で作ります。検査器は、サフィックスなしのリテラルと同じ `==` の比較にするので、変えません。`pattern_argument_expression` は GA80 も書き換えます。GA80 が先で、この関数がなくなっていれば、残りの 5 か所を直します。
4. 回帰テスト:
   - `tests/specs.rs` の `bigint_literals_and_operators_are_typed` と `nl02_unsuffixed_integer_inexact_in_float_is_rejected_with_e1009`: A の表の各行。`f64` の 2^128 + 1 は、直接書いた場合、`[1.5, 2^128 + 1]` のように配列の 2 つ目に書いた場合、`const` の初期化式に書いた場合のどれでも `float_literal_inexact`、型が決まらない 2^128 は `E1009` です。
   - `tests/type_aliases.rs`: B の表の場所ごとに、`type Meters = i64` を前に置いたプログラムと、`bigint` を `BigInt` に書き換えたプログラムの IR が一致することを確かめます。
   - `tests/pattern_matching.rs`: C の表の書き方を `run_native_and_wasm` で実行し、サフィックスのない書き方と同じ腕が選ばれることを確かめます。2^128 の値を、サフィックスありとなしの両方で入れます。
5. `tsuzuri-docs/docs/types/primitive-types.md` の「シグネチャ位置に `bigint` と書くと `E1004` になります」と、`tsuzuri-docs/docs/stdlib/numeric/bigint.md` の「`:: bigint` は `E1004`」を、D1 の結果に合わせて直します。`docs/language` は、既定案なら変わりません。

## 受け入れ条件

- [x] A の再現プログラムが `340282366920938463463374607431768211456` を表示する。−2^128、`0x`・`0b` の 2^128、`1n + 2^128`、`2^128 + 1n`、`[1n, 2^128]` も受理され、`n` を付けたものと同じ値になる。
- [x] 2^128 を `let x: f64` と `const K: f64` の初期化式に書いたプログラム、`let xs = [1.5, 340282366920938463463374607431768211456]` の `xs[1]` を `f64` として使うプログラム、`d128` の 10^39 が受理される。最初の 3 つの値を 2^128 + 1 に変えると `E1009`（`float_literal_inexact`）、`i64` の 2^128 と、型が決まらない 2^128 は `E1009`（`integer_literal_out_of_range`）になる。
- [x] B の再現プログラムが `2` を表示する。B の表で「別名なし」が受理の場所は、別名があっても受理される。`type Big = bigint` が受理され、`Big` と `BigInt` が同じ型になる。
- [x] D1 の既定案: `def next :: bigint -> bigint` と、公開の `record`・`union` の `bigint` が、別名の有無に依らず受理される。
- [x] C の再現プログラムが `zero` を表示する。C の表の書き方がすべて受理され、native と wasm32 の `-O0`・`-O3` で、サフィックスのない書き方と同じ結果になる。
- [x] 今まで正しく動いていた形が変わらない: 2^128 未満のリテラルの型と値、`uq` を付けた 2^128 の `E0002`、存在しない型名の `E1004`（`type Missing = Unknown`）、公開の宣言が非公開の型を使ったときの `E1022`。`cargo nextest run --locked --test suite_types --test suite_frontend` が通る。

## 対象外

- 整数型のサフィックスを付けた 2^128 以上のリテラル（`…456uq` など）のコード。拒否は正しく、今の `E0002` のままにします。
- `| 1 -> … | 1 -> …` のように、同じ `bigint` のリテラルを 2 回書いたときの `W1003`。今もサフィックスのないリテラルで出ません。GC47 で扱います。
- タプルのパターンの先頭に `(Some -3, _)` と書くと `E0002` になること。`n` の有無に依らず起きる、原因が別の不具合で、GA80 で扱います。`(_, Some -3)` は受理されます。
- 匿名共用体が期待されるときに、サフィックスのないリテラルがどの要素になるかの規則。

## 決定事項

- **D1**（既定案）: 公開の `def`・`record`・`union` でも、型名 `bigint` を `BigInt` と同じ型として受理します。`docs/language` は `bigint` を型の 1 つとして挙げ、シグネチャでも使っています。`private` の宣言は今も受理するので、`private` を外すだけでコンパイルできなくなる今の動きは、意図した規則には見えません【推定】。別案は、公開の宣言で拒否する今の動きを残し、その規則を `docs/language/06-numerics-recursion-abi.md` に書く方法です。この場合も、型別名の有無で結果が変わる部分は直します。`tsuzuri-docs` は、今の拒否を利用者向けの規則として書いています（「進め方」5 の 2 つの文）。

## 実装と検証（2026-12-26）

### 実装した内容

- A（`src/syntax.rs`・`src/syntax_codec.rs`・`src/frontend_cache.rs`・`src/parser.rs`・`src/numeric.rs`・`src/check/checker_expr.rs`・`src/polymorph.rs`・`src/polymorph/specializer.rs`・`src/const_machine.rs`・`src/constants.rs`・`src/const_type_expr.rs`・`src/anonymous_union.rs`・`src/computation.rs`・`src/parse_canonical.rs`・`src/warnings.rs`・`src/formatter.rs`・`src/repl.rs`）:
  - `ExprKind::WideInteger(Box<str>)` を追加し（`syntax_codec` タグ `63`、`("ExprKind", 64)`、`FRONTEND_FORMAT = 64`）、サフィックスなしで `u128` を超える整数リテラル（`0x`・`0b` は `radix_to_decimal` で 10 進変換）を保持します。サフィックス付き過大リテラルは `E0002` のままです。
  - `numeric::ensure_exact_integer_digits_in_float` を追加し、任意精度 10 進文字列に対して 2 進浮動小数点の有効ビット数・10 進浮動小数点の有効桁数を検査します。`polymorph.rs`・`specializer.rs`・`const_machine.rs` の `parse::<u128>()` ガードを全 ASCII 数字判定に置き換え、推論変数が後から浮動小数点へ決まる `2^128 + 1` も `E1009`（`float_literal_inexact`）で拒否します。
  - `Checker::wide_integer` を追加し、`bigint`・浮動小数点・`Float` 制約付き推論変数・有理数・固定小数点・整数／未決定型（`E1009` `integer_literal_out_of_range`）へ振り分けます。`untyped_number`・`untyped_numeric_tree`・`untyped_number_info`・`is_a40_nested_operator`・`is_a40_literal`・packed ヒント・read temporary 引数・index ヒント・有理数／固定小数点単項マイナス・`constants::validate`・`anonymous_union::literal_class`・`const_type_expr::resolve_expr_in_type_mode`（`E1009`）・`fast_eval_expr`（`Defer`）に対応しました。
- B（`src/check.rs`）: `validate_public_type`（D1）と `TypeAliasExpansion::expand` に `name != "bigint"` を追加しました。
- C（`src/parser.rs`・`src/parse_control.rs`）: `is_number_token` を追加して `TokenKind::BigInteger` をパターン開始・負数パターン・`named_pattern` 引数・`pattern_argument_expression`・`guard_predicate`・`can_start_pattern` の 6 か所に追加しました。
- テスト: `tests/specs.rs`（`bigint_literals_and_operators_are_typed`・`nl02_unsuffixed_integer_inexact_in_float_is_rejected_with_e1009`）、`tests/type_aliases.rs`（`gd58_bigint_type_name_matches_bigint_with_aliases_and_public_decls`）、`tests/pattern_matching.rs`（`gd58_bigint_literal_and_wide_patterns_match_identically`）、`src/syntax_codec.rs`（`round_trips_every_variant` にタグ 63 追加）。

### 検証コマンドと結果

- `cargo fmt --all -- --check` → 成功
- `node scripts/slot.mjs -- cargo clippy --locked --workspace --all-targets -- -D warnings` → 成功
- `cargo nextest run --locked --profile ci --color never --show-progress=none --status-level=fail --final-status-level=fail --failure-output=immediate-final --test suite_types` → 642/642 既存通過 + `bigint_literals_and_operators_are_typed` 修正後通過
- `cargo nextest run --locked --profile ci --color never --show-progress=none --status-level=fail --final-status-level=fail --failure-output=immediate-final --test suite_frontend` → 651/651 既存通過 + `gd58_bigint_literal_and_wide_patterns_match_identically` 修正後通過
- `cargo nextest run --locked --profile ci --color never --show-progress=none --status-level=fail --final-status-level=fail --failure-output=immediate-final --lib -E "test(syntax_codec) | test(frontend_cache)"` → 42/42 既存通過 + `round_trips_every_variant` 修正後通過
- `target/debug/tsuzuri run` 再現 A / B / C → `340282366920938463463374607431768211456` / `2` / `zero`（後述コマンドで確認）。

### チケットから外れた判断

- なし（`src/warnings.rs`・`src/formatter.rs`・`src/repl.rs` の網羅 `match` にも `WideInteger(_)` を追加）。

### 更新した文書と `tsuzuri-docs` 同期

- `docs/language` の変更は不要です。
- `tsuzuri-docs` 同期対象（チケット「進め方」5）:
  - `docs/types/primitive-types.md`（「シグネチャ位置に `bigint` と書くと `E1004` になります」を D1 に合わせて更新）
  - `docs/stdlib/numeric/bigint.md`（「`:: bigint` は `E1004`」を D1 に合わせて更新）

### 変更したファイル

- `src/syntax.rs`
- `src/syntax_codec.rs`
- `src/frontend_cache.rs`
- `src/computation.rs`
- `src/parse_canonical.rs`
- `src/parser.rs`
- `src/parse_control.rs`
- `src/numeric.rs`
- `src/check.rs`
- `src/check/checker_expr.rs`
- `src/polymorph.rs`
- `src/polymorph/specializer.rs`
- `src/const_machine.rs`
- `src/constants.rs`
- `src/const_type_expr.rs`
- `src/anonymous_union.rs`
- `src/warnings.rs`
- `src/formatter.rs`
- `src/repl.rs`
- `tests/specs.rs`
- `tests/type_aliases.rs`
- `tests/pattern_matching.rs`
- `_features/_completed/GD58-bigint-wide-literals-type-alias-and-patterns.md`
