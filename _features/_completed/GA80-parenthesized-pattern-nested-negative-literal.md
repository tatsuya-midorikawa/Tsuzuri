# GA80: 丸括弧のパターンをアクティブパターンの引数の式かどうか判定する走査（`src/parse_control.rs` の `pattern_argument_expression`）が、括弧の先頭以外にある負の数値リテラルの `-` を演算子と読み、`((_, -1), _)` や `(Full -1)` などの有効なパターンが `E0002`・`E1020` で拒否される

| 項目 | 内容 |
| --- | --- |
| ID | GA80 |
| 分類 | 不具合（構文解析が有効なパターンを式として読み、コンパイルエラー `E0002`・`E1020` で拒否する） |
| 優先度 | P2（誤ったコードは生成されず、コンパイルエラーになる。負のリテラルを束縛名に替えて `when` ガードで比べれば回避できる） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW19](../_perfs/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 関連 | [A24](_completed/A24-anonymous-unions.md)（同じ走査が括弧の中の型注釈の `<` を比較と読む件を、残した制限として記録した）, [B04](_completed/B04-active-pattern-extensions.md)（アクティブパターンと、その追加引数の扱い） |
| 親 | [PW19](../_perfs/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（`docs/language.md` 3869〜3879 行目の表が認めるパターンを受理するようにする修正。言語仕様と診断コードは変えず、今受理されるプログラムの意味も変えない） |
| 影響 | 丸括弧で囲んだパターンの中に負の数値リテラル（`-1`・`-1.5`・`-1i8` など）を書くプログラムのうち、その `-` が括弧の最初のトークンでなく、`-` より前に括弧の深さ 0 の `,`・`:`・`::` がないもの（`((_, -1), _)`、`(Maybe.Some (1, -1), true)`、`(1 \| -1)`、`(Full -1)`、`Maybe.Some (Full -1)` など）。`match` の節、関数ガードの節、`\match`、`if let`、`while let`、`let ... else` で確認した。コンパイルエラーになり、実行ファイルは作られない。`E1020` になる形では、`tsuzuri fmt` が `(Full -1)` を `(Full - 1)` に書き換える |
| 主な影響ファイル | `src/parse_control.rs`（`grouped_pattern`、`pattern_argument_expression`、`pattern_expression_argument`）, `src/syntax.rs`（`PatternKind`）, `src/control.rs`（`PatternKind::Argument` の検査、`active_argument`、`payload_binders`）, `src/syntax_codec.rs`, `src/frontend_cache.rs`（`FRONTEND_FORMAT`）, `src/formatter.rs`, `tests/control.rs`, `tests/pattern_matching.rs`, `tests/formatter.rs`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

`Parser::grouped_pattern`（`src/parse_control.rs:1890-1921`）は、パターンの `(` を読んだ直後に `pattern_argument_expression`（`:1940-2004`）を呼びます。この関数は、括弧の中がアクティブパターン（認識関数）の追加の引数の式（`Divisible (divisor + 1)` の `(divisor + 1)`）か、パターンかを、トークンの走査だけで決めます。走査が「式」と答えると、`pattern_expression_argument`（`:1923-1938`）が括弧の中を式として読み、`PatternKind::Argument` を作ります。

関数は走査の前に、括弧を閉じる `)` より前に型テスト（`:? T`）があれば「パターン」と答え（`:1942-1944` の `type_test_ahead`）、括弧の最初のトークンが `&`・`if`・`\`・`new` なら「式」と答えます（`:1945-1950`）。走査（`:1951-2003`）の規則は次のとおりです。

- 丸括弧の深さを数え、深さ 0 の `)` で走査を終えて「パターン」と答えます（`:1954-1956`）。`[` と `{` は深さに数えません。
- `,`・`:`・`::`・`->`・入力の終わりでは、深さが 0 のときだけ走査を終えて「パターン」と答えます（`:1981-1989`）。入れ子の丸括弧の中の `,` では走査を続けます。
- `-` は、括弧の最初のトークンで、かつ括弧の 2 番目のトークンが整数か浮動小数点数のリテラルのときだけ読み飛ばします。それ以外の `-` では「式」と答えます（`:1972-1980`）。
- `+`・`*`・`/`・`%`・比較の演算子・`&&`・`||`・`!`・`ref`・`deref` では、深さによらず「式」と答えます（`:1957-1971`）。
- 小文字で始まる名前の直後に名前か `(` が続くと、深さによらず「式」と答えます（`:1992-2001`）。

パターンの文法（`pattern_atom`、`:1779-1795`）は、`-` の直後に数値リテラルがあれば、位置によらず負のリテラルのパターンとして読みます。走査の `-` の規則はこの文法より狭いので、走査が届く `-`（括弧の最初のトークンでなく、それより前に深さ 0 の `,`・`:`・`::` がない `-`）を持つ括弧は、有効なパターンでも式として読まれます。その後の診断は、式として `)` まで読めない場合（経路 1）と読める場合（経路 2）で分かれます。

再現の共通事項は次のとおりです。

- コマンドの `tsuzuri` は HEAD `e01404da` の `target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`、macOS arm64）です。各プログラムを `Main.tz` だけを置いたディレクトリに保存し、そのディレクトリで実行しました。
- 2 人の検証者の少なくとも 1 人が、再現 1a・再現 2a と、再現 1b の `payload_tuple`・`nested_first`・`nested_float`・`case_in_tuple`、再現 2b の `group_case`・`group_payload`、対照の `flat_second`・`flat_first`・`or_without_group`・`case_without_group`・`payload_flat`・`guard_instead` のパターンを、1 つずつ別のプログラムにして `tsuzuri run Main.tz -O0` で実行しました。起票時にそのプログラムを再実行し、同じ結果を得ました。
- そのほかの関数、`-O0` 以外のコマンド、`tsuzuri fmt`、「修正で変えてはいけない現在の動作」と型注釈の節のプログラムは、起票時に追加して実行したもので、検証者は実行していません。
- コンパイラは、1 回の実行で複数の関数のエラーを報告します。再現 1b と再現 2b は、複数の形を 1 本にまとめたものです。
- 表の中の `\|` は `|` です。

期待する動作の根拠は次の記述です。

- `docs/language.md` 3869 行目（パターン構文の表）: 「定数リテラル | `42`、`-1i8`、`0.5f128`、`"text"`、`"OK"B`、`true`、`()`。対象の型で比較され、NaN や符号付きゼロも通常の等価比較規則に従う。」負のリテラルはパターンです。
- 3871 行目: 「タプルパターン | `(x, 0)`。値は `(a, b)`、型は `T * U`。ネスト構造、多相型、所有値パターンを自由に使用可能」
- 3873 行目: 「共用体（union）case | `None`、`Some x`、`Rect (w, h)`、`Shapes.Circle r`。内部タグを比較し、ペイロードを内部パターンへ渡す」
- 3877 行目: 「OR／AND パターン | `p1 | p2` は左辺のマッチを優先、`p1 & p2` は左から右へと両方のパターンを連続検査」
- 3879 行目: 「型注釈付きパターン | `(pattern: Type)`。匿名共用体の型は `(x: (i64 \| string))` と括弧で囲む」
- 3984 行目: 「アクティブパターンには追加の引数を渡すことも可能であり、対象値よりも前に評価されて引き渡されます。例えば `(|Divisible|_|) :: i64 -> i64 -> bool` は、マッチ節の中で `Divisible (divisor + 1)` のように使用できます。」パターンの中に式を書けるのは、この追加の引数だけです。
- `docs/language/*.md`、`spec/rules/*.md`、`tsuzuri-docs` の `docs/` に、パターンの中で負のリテラルを書ける位置を制限する記述はありません（「負のリテラル」「負数リテラル」「アクティブパターンの引数」「active pattern argument」で検索しました）。

### 経路 1: 式として読んだ後に `)` が来ず、`E0002` になる

- `pattern_expression_argument` は、`self.expression(0, true)`（`:1925`）で式を 1 つ読み、次のトークンに `)` を要求します（`:1928-1931`）。この読み方は、括弧の深さ 0 の `,` を受け付けません。
- `((_, -1), _)` では、走査が `(`（深さ 1）、`_`、深さ 1 の `,`、`-` の順に進みます。この `-` は括弧の最初のトークンでないので、走査は「式」と答えます。パーサーは `(_, -1)` を式として読み、その次の `,` で `E0002` を報告します。

再現 1a（最小の形）:

```text
def g :: ((i64 * i64) * bool) -> i64 = \value ->
    match value with
    | ((_, -1), _) -> 1
    | _ -> 0

Debug.print (g ((7, -1), true))
```

`tsuzuri run Main.tz -O0` の結果（終了コード 1）:

```text
./Main.tz:3:15: error[E0002]: expected ')' after the active pattern argument
  3 |     | ((_, -1), _) -> 1
    |               ^
```

期待する結果は、`1` を出力して終了コード 0 で終わることです。

再現 1b（そのほかの形と、`match` 以外の構文）:

```text
union Wrap = Empty | Full of i64

def payload_tuple :: (Maybe<(i64 * i64)> * bool) -> i64 = \value ->
    match value with
    | (Maybe.Some (1, -1), true) -> 1
    | _ -> 0

def nested_first :: ((i64 * i64) * bool) -> i64 = \value ->
    match value with
    | ((-1, _), _) -> 1
    | _ -> 0

def nested_float :: ((i64 * f64) * bool) -> i64 = \value ->
    match value with
    | ((_, -1.5), _) -> 1
    | _ -> 0

def nested_suffix :: ((i64 * i8) * bool) -> i64 = \value ->
    match value with
    | ((_, -1i8), _) -> 1
    | _ -> 0

def case_in_tuple :: (Wrap * bool) -> i64 = \value ->
    match value with
    | (Full -1, _) -> 1
    | _ -> 0

def case_paren_in_tuple :: (Wrap * bool) -> i64 = \value ->
    match value with
    | (Full (-1), _) -> 1
    | _ -> 0

def nested_or :: (i64 * bool) -> i64 = \value ->
    match value with
    | ((1 | -1), _) -> 1
    | _ -> 0

def nested_as :: ((i64 * i64) * bool) -> i64 = \value ->
    match value with
    | ((_, -1) as _pair, _) -> 1
    | _ -> 0

def nested_second :: (bool * ((i64 * i64) * bool)) -> i64 = \value ->
    match value with
    | (_, ((_, -1), _)) -> 1
    | _ -> 0

def in_array :: [((i64 * i64) * bool)] -> i64 = \values ->
    match values with
    | [((_, -1), _)] -> 1
    | _ -> 0

def in_payload :: Maybe<((i64 * i64) * bool)> -> i64 = \value ->
    match value with
    | Maybe.Some ((_, -1), true) -> 1
    | _ -> 0

def function_guard :: ((i64 * i64) * bool) -> i64 = \value ->
    | ((_, -1), _) -> 1
    | _ -> 0

def match_lambda :: ((i64 * i64) * bool) -> i64 = \match
    | ((_, -1), _) -> 1
    | _ -> 0

def if_let :: ((i64 * i64) * bool) -> i64 = \value ->
    if let ((_, -1), _) = value then 1 else 0

def let_else :: ((i64 * i64) * bool) -> i64 = \value ->
    let ((n, -1), _) = value else return 0
    n - 6

def while_let :: ((i64 * i64) * bool) -> i64 = \value ->
    let mut count = 0
    while let ((_, -1), _) = value when count < 1 do
        count = count + 1
    count

Debug.print (payload_tuple (Maybe.Some (1, -1), true))
Debug.print (nested_first ((-1, 7), true))
Debug.print (nested_float ((7, -1.5), true))
Debug.print (nested_suffix ((7, -1i8), true))
Debug.print (case_in_tuple (Full (-1), true))
Debug.print (case_paren_in_tuple (Full (-1), true))
Debug.print (nested_or (-1, true))
Debug.print (nested_as ((7, -1), true))
Debug.print (nested_second (true, ((7, -1), true)))
Debug.print (in_array [((7, -1), true)])
Debug.print (in_payload (Maybe.Some ((7, -1), true)))
Debug.print (function_guard ((7, -1), true))
Debug.print (match_lambda ((7, -1), true))
Debug.print (if_let ((7, -1), true))
Debug.print (let_else ((7, -1), true))
Debug.print (while_let ((7, -1), true))
```

`tsuzuri run Main.tz -O0` は、次の 16 か所に `error[E0002]: expected ')' after the active pattern argument` を報告し、終了コード 1 で終わります。ほかの診断はありません。

| 関数 | 位置（行:列） | 関数 | 位置（行:列） |
| --- | --- | --- | --- |
| `payload_tuple` | 5:26 | `nested_second` | 45:19 |
| `nested_first` | 10:15 | `in_array` | 50:16 |
| `nested_float` | 15:17 | `in_payload` | 55:26 |
| `nested_suffix` | 20:17 | `function_guard` | 59:15 |
| `case_in_tuple` | 25:15 | `match_lambda` | 63:15 |
| `case_paren_in_tuple` | 30:17 | `if_let` | 67:20 |
| `nested_or` | 35:16 | `let_else` | 70:17 |
| `nested_as` | 40:24 | `while_let` | 75:23 |

期待する結果は、16 行の `1` を出力して終了コード 0 で終わることです。パターンと呼び出しの値の `-1`・`-1.5`・`-1i8` を `1`・`1.5`・`1i8` に替えたプログラムは、`-O0` で 16 行の `1` を出力しました。負のリテラルのほかに、このプログラムが拒否される理由はありません。

### 経路 2: 式として `)` まで読め、型検査が `E1020` で拒否する

- 式として `)` まで読めると、`pattern_expression_argument` は `PatternKind::Argument` を返します。型検査（`src/control.rs:1759-1765`）は、パターンとして検査する位置の `PatternKind::Argument` を `E1020` で拒否します。
- `(Full -1)` では、走査が `Full`、`-` の順に進んで「式」と答え、パーサーは減算の式 `Full - 1` を読みます。`(1 | -1)` はビット OR の式として読まれます。
- 括弧が case 名や認識関数名の直後にあっても同じです。`Maybe.Some (Full -1)` のペイロードと、認識関数の結果のパターン `Wrapped (Full -1)` も拒否されます。
- 構文解析は成功するので、`tsuzuri fmt` は診断を出さず、パターンの `Full -1` を減算の空白で `Full - 1` に書き換えます。

再現 2a（最小の形）:

```text
def g :: i64 -> i64 = \value ->
    match value with
    | (1 | -1) -> 1
    | _ -> 0

Debug.print (g (-1))
```

`tsuzuri run Main.tz -O0` の結果（終了コード 1）:

```text
./Main.tz:3:7: error[E1020]: expressions are only allowed as recognizer arguments; use 'when' for a guard
  3 |     | (1 | -1) -> 1
    |       ^
```

期待する結果は、`1` を出力して終了コード 0 で終わることです。

再現 2b（そのほかの形）:

```text
union Wrap = Empty | Full of i64

def (|Wrapped|_|) :: i64 -> Maybe<Wrap> = \n ->
    if n == 0 then Maybe.None else Maybe.Some (Full n)

def (|Halved|_|) :: i64 -> Maybe<(i64 * i64)> = \n ->
    if n % 2 == 0 then Maybe.Some (n / 2, -1) else Maybe.None

def group_case :: Wrap -> i64 = \value ->
    match value with
    | (Full -1) -> 1
    | _ -> 0

def group_case_paren :: Wrap -> i64 = \value ->
    match value with
    | (Full (-1)) -> 1
    | _ -> 0

def group_payload :: Maybe<(i64 * i64)> -> i64 = \value ->
    match value with
    | (Maybe.Some (1, -1)) -> 1
    | _ -> 0

def group_or_both :: i64 -> i64 = \value ->
    match value with
    | (-2 | -1) -> 1
    | _ -> 0

def group_and :: i64 -> i64 = \value ->
    match value with
    | (n & -1) -> n + 2
    | _ -> 0

def payload_case :: Maybe<Wrap> -> i64 = \value ->
    match value with
    | Maybe.Some (Full -1) -> 1
    | _ -> 0

def payload_case_paren :: Maybe<Wrap> -> i64 = \value ->
    match value with
    | Maybe.Some (Full (-1)) -> 1
    | _ -> 0

def payload_or :: Maybe<i64> -> i64 = \value ->
    match value with
    | Maybe.Some (1 | -1) -> 1
    | _ -> 0

def recognizer_result_case :: i64 -> i64 = \value ->
    match value with
    | Wrapped (Full -1) -> 1
    | _ -> 0

def recognizer_result_tuple :: i64 -> i64 = \value ->
    match value with
    | Halved ((_, -1)) -> 1
    | _ -> 0

def function_guard :: i64 -> i64 = \value ->
    | (1 | -1) -> 1
    | _ -> 0

Debug.print (group_case (Full (-1)))
Debug.print (group_case_paren (Full (-1)))
Debug.print (group_payload (Maybe.Some (1, -1)))
Debug.print (group_or_both (-1))
Debug.print (group_and (-1))
Debug.print (payload_case (Maybe.Some (Full (-1))))
Debug.print (payload_case_paren (Maybe.Some (Full (-1))))
Debug.print (payload_or (Maybe.Some (-1)))
Debug.print (recognizer_result_case (-1))
Debug.print (recognizer_result_tuple 8)
Debug.print (function_guard (-1))
```

`tsuzuri run Main.tz -O0` は、次の 11 か所に `error[E1020]: expressions are only allowed as recognizer arguments; use 'when' for a guard` を報告し、終了コード 1 で終わります。ほかの診断はありません。

| 関数 | 位置（行:列） | 関数 | 位置（行:列） |
| --- | --- | --- | --- |
| `group_case` | 11:7 | `payload_case_paren` | 41:18 |
| `group_case_paren` | 16:7 | `payload_or` | 46:18 |
| `group_payload` | 21:7 | `recognizer_result_case` | 51:15 |
| `group_or_both` | 26:7 | `recognizer_result_tuple` | 56:14 |
| `group_and` | 31:7 | `function_guard` | 60:7 |
| `payload_case` | 36:18 | | |

期待する結果は、11 行の `1` を出力して終了コード 0 で終わることです。パターンと呼び出しの値の `-1`・`-2` を `1`・`2` に替え、`Halved` が返す `-1` を `1` に、`group_and` の節の結果を `n` に替えたプログラムは、`-O0` で 11 行の `1` を出力しました。

このファイルを `tsuzuri fmt Main.tz` で整形すると、診断なしに終了コード 0 で終わり、11・36・51 行目の `Full -1` が `Full - 1` に、16・41 行目の `(-1)` が `(- 1)` に書き換わります。期待する結果は、この 5 行が変わらないことです。対照のプログラムを整形しても、パターンの行は変わりません。

### 発生する条件と発生しない条件（両方の経路に共通）

次の対照のプログラムは、`tsuzuri run Main.tz -O0` で診断なしに 15 行の `1` を出力します。

```text
union Wrap = Empty | Full of i64

record P { x: i64, y: i64 }

def flat_second :: (i64 * i64) -> i64 = \value ->
    match value with
    | (_, -1) -> 1
    | _ -> 0

def flat_first :: (i64 * i64) -> i64 = \value ->
    match value with
    | (-1, _) -> 1
    | _ -> 0

def flat_all :: (i64 * (i64 * i64) * i64) -> i64 = \value ->
    match value with
    | (-1, (-2, -3), -4) -> 1
    | _ -> 0

def second_group :: (bool * (i64 * i64)) -> i64 = \value ->
    match value with
    | (_, (_, -1)) -> 1
    | _ -> 0

def or_without_group :: i64 -> i64 = \value ->
    match value with
    | 1 | -1 -> 1
    | _ -> 0

def or_negative_first :: i64 -> i64 = \value ->
    match value with
    | (-1 | 1) -> 1
    | _ -> 0

def and_without_group :: i64 -> i64 = \value ->
    match value with
    | n & -1 -> n + 2
    | _ -> 0

def case_without_group :: Wrap -> i64 = \value ->
    match value with
    | Full -1 -> 1
    | _ -> 0

def case_paren_literal :: Wrap -> i64 = \value ->
    match value with
    | Full (-1) -> 1
    | _ -> 0

def payload_flat :: Maybe<(i64 * i64)> -> i64 = \value ->
    match value with
    | Maybe.Some (1, -1) -> 1
    | _ -> 0

def array_in_group :: ([i64] * bool) -> i64 = \value ->
    match value with
    | ([_, -1], _) -> 1
    | _ -> 0

def group_in_array :: [(i64 * i64)] -> i64 = \values ->
    match values with
    | [(_, -1)] -> 1
    | _ -> 0

def record_in_group :: (P * bool) -> i64 = \value ->
    match value with
    | (P { x: -1 }, _) -> 1
    | _ -> 0

def guard_instead :: ((i64 * i64) * bool) -> i64 = \value ->
    match value with
    | ((_, n), _) when n == -1 -> 1
    | _ -> 0

def payload_guard_instead :: Maybe<Wrap> -> i64 = \value ->
    match value with
    | Maybe.Some (Full n) when n == -1 -> 1
    | _ -> 0

Debug.print (flat_second (7, -1))
Debug.print (flat_first (-1, 7))
Debug.print (flat_all (-1, (-2, -3), -4))
Debug.print (second_group (true, (7, -1)))
Debug.print (or_without_group (-1))
Debug.print (or_negative_first (-1))
Debug.print (and_without_group (-1))
Debug.print (case_without_group (Full (-1)))
Debug.print (case_paren_literal (Full (-1)))
Debug.print (payload_flat (Maybe.Some (1, -1)))
Debug.print (array_in_group ([7, -1], true))
Debug.print (group_in_array [(7, -1)])
Debug.print (record_in_group (P { x: -1, y: 2 }, true))
Debug.print (guard_instead ((7, -1), true))
Debug.print (payload_guard_instead (Maybe.Some (Full (-1))))
```

- 発生するのは、走査が負のリテラルの `-` に届き、その `-` が走査を始めた括弧の最初のトークンでないときです。
- `-` より前に深さ 0 の `,` か `:` があると発生しません（`flat_second`、`second_group`、`payload_flat`、`array_in_group`、`group_in_array`、`record_in_group`）。`[` と `{` は深さに数えないので、その中の `,`・`:` も深さ 0 です。
- 括弧の最初のトークンが `-` で、走査がほかの `-` に届かなければ発生しません（`flat_first`、`flat_all`、`or_negative_first`、`case_paren_literal`）。
- 括弧で囲まなければ発生しません（`or_without_group`、`and_without_group`、`case_without_group`）。
- 回避策は、負のリテラルを束縛名に替えて `when` ガードで比べる書き方です（`guard_instead`、`payload_guard_instead`）。
- 検証者は、再現 1a・再現 2a・`payload_tuple`・`group_case` の負のリテラルを正のリテラルに替えた 4 本が `1` を出力することも確かめています。
- 起票時に、再現 1a と再現 2a を `tsuzuri run Main.tz` の `-O1`・`-O2`・`-O3`・`-O0 --backend fast` と、`tsuzuri check Main.tz` の `--target native`・`--target wasm32`・`--target wasm64` で実行しました。再現 1b と再現 2b は、`tsuzuri run Main.tz` の `-O3`・`-O` なし・`-O0 --backend fast` と、`tsuzuri check Main.tz` の `--target wasm32`・`--target wasm64` で実行しました。どれも `-O0` と同じ診断で、終了コード 1 でした。診断は構文解析と型検査が出すので、実行した範囲では、最適化レベル・バックエンド・ターゲットによる違いはありません。

### 修正で変えてはいけない現在の動作

次のプログラムは、`tsuzuri run Main.tz -O0` で診断なしに 11 行の `1` を出力します。`plus` から `nested_tuple` までの 11 個の関数の節にある括弧は、どれもアクティブパターンの追加の引数の式か、その引数のタプルの要素の式です。

```text
const MAX: i64 = 4

def (|Divisible|_|) :: i64 -> i64 -> bool = \divisor n -> n % divisor == 0

def (|Between|_|) :: i64 -> i64 -> i64 -> bool = \lo hi n -> lo <= n && n <= hi

def (|Within|_|) :: (i64 * i64) -> i64 -> bool = \bounds n ->
    match bounds with
    | (lo, hi) -> lo <= n && n <= hi

def (|Sums|_|) :: Maybe<(i64 * i64)> -> i64 -> bool = \key n ->
    match key with
    | Maybe.Some (a, b) -> a + b == n
    | Maybe.None -> false

def plus :: i64 -> i64 -> i64 = \divisor value ->
    match value with
    | Divisible (divisor + 1) -> 1
    | _ -> 0

def minus :: i64 -> i64 -> i64 = \divisor value ->
    match value with
    | Divisible (divisor - 1) -> 1
    | _ -> 0

def negative :: i64 -> i64 = \value ->
    match value with
    | Divisible (-1) -> 1
    | _ -> 0

def negative_plus :: i64 -> i64 -> i64 = \n value ->
    match value with
    | Divisible (-1 + n) -> 1
    | _ -> 0

def two_arguments :: i64 -> i64 -> i64 -> i64 = \lo hi value ->
    match value with
    | Between (lo - 1) (hi + 1) -> 1
    | _ -> 0

def constant :: i64 -> i64 = \value ->
    match value with
    | Divisible (MAX - 1) -> 1
    | _ -> 0

def constant_tight :: i64 -> i64 = \value ->
    match value with
    | Divisible (MAX -1) -> 1
    | _ -> 0

def bit_or :: i64 -> i64 = \value ->
    match value with
    | Divisible (1 | -1) -> 1
    | _ -> 0

def constructor :: i64 -> i64 = \value ->
    match value with
    | Sums (Maybe.Some (1, -1)) -> 1
    | _ -> 0

def tuple_element :: i64 -> i64 -> i64 = \lo value ->
    match value with
    | Within (lo, (MAX - 1)) -> 1
    | _ -> 0

def nested_tuple :: i64 -> i64 -> i64 = \lo value ->
    match value with
    | Within ((lo, -1)) -> 1
    | _ -> 0

Debug.print (plus 2 9)
Debug.print (minus 4 9)
Debug.print (negative 9)
Debug.print (negative_plus 4 9)
Debug.print (two_arguments 1 5 6)
Debug.print (constant 9)
Debug.print (constant_tight 9)
Debug.print (bit_or 9)
Debug.print (constructor 0)
Debug.print (tuple_element 1 2)
Debug.print (nested_tuple (-9) (-5))
```

- `constant` の `(MAX - 1)` と再現 2b の `(Full -1)` は、同じトークン列（大文字で始まる名前、`-`、整数）です。`bit_or` の `(1 | -1)` と再現 2a の括弧、`constructor` の `(Maybe.Some (1, -1))` と `group_payload` の括弧も、同じトークン列です。
- `tuple_element` の `(MAX - 1)` は、認識関数名の直後でなく、引数のタプルの要素の位置にあります。
- 括弧の前の名前が union の case か認識関数かは、型検査の名前解決で決まります（`src/control.rs:1753-1758`）。パーサーは、トークン列からも括弧の位置からも、この 2 つの読みを区別できません。

式を書けない位置の式を拒否する診断も保ちます。次のプログラムは `./Main.tz:3:7: error[E1020]: expressions are only allowed as recognizer arguments; use 'when' for a guard` で、終了コード 1 です。

```text
def g :: i64 -> i64 = \value ->
    match value with
    | (value + 1) -> 1
    | _ -> 0

Debug.print (g 1)
```

### 同じ走査による型注釈付きパターンの拒否（A24 が記録した制限）

走査は `<`・`>`・`*` にも深さによらず「式」と答えるので、入れ子の括弧の中の型注釈がこれらのトークンを持つパターンも式として読まれます。[A24](_completed/A24-anonymous-unions.md) は、この件のうち `<` を「残した制限」として記録しています（同チケットの 636・1093・1112・1188 行目）。`docs/language.md` にこの制限の記述はありません。負のリテラルの件は、どのチケットにも文書にも記録がありません。

```text
def generic :: (Maybe<i64> * bool) -> i64 = \value ->
    match value with
    | ((_x: Maybe<i64>), _) -> 1

def product :: ((i64 * i64) * bool) -> i64 = \value ->
    match value with
    | ((_x: (i64 * i64)), _) -> 1

Debug.print (generic (Maybe.Some 1, true))
Debug.print (product ((1, 2), true))
```

`tsuzuri run Main.tz -O0` は、3 行目 11 桁と 7 行目 11 桁に `error[E0002]: expected the closing delimiter`（`help: annotate the binding instead, as in 'let x: i64 = 5'`）を報告します。内側の括弧を外した `(_x: Maybe<i64>, _)` と `(_x: (i64 * i64), _)`、型が `<`・`*` を持たない `((_x: i64), _)` は受理され、`1` を出力します。「進め方」1 の方法では、この 2 つの形も `match` の節で受理されるようになります。

### 形式モデルでの反例

モデル（`MatchCompile.lean` の 4 節と `MatchCompileSpec.fst` の 3 節）は、走査（`:1951-2003`）をトークン列の関数 `scan` に写したものです。Lean の `readsAsExpression p` は、パターン `p` を並べたトークン列に走査が「式」と答えるかどうかを表します。次の定理は、順に `((_, -1), _)`、case のペイロードのタプルに負のリテラルを持つタプル、`(1 | -1)`、`(Si -1)` の形が式と判定されることを述べます。

```text
theorem cex_nested_negative_tuple :
    readsAsExpression (.tuple (.tuple .wild .neg) .wild) = true
theorem cex_case_payload_negative :
    readsAsExpression (.tuple (.caseP (.tuple .int .neg)) .int) = true
theorem cex_group_or_negative : readsAsExpression (.group (.or .int .neg)) = true
theorem cex_group_case_negative : readsAsExpression (.group (.caseP .neg)) = true
```

F* の次の補題は、括弧の最初のトークンでない `-` に走査が届くと、深さによらず「式」と答えることと、入れ子の括弧の中の `-` に走査が届くことを述べます。

```text
let minus_not_first (b: bool) (d: nat) (rest: list tok)
  : Lemma (scan b false d (Minus :: rest) = true)
let nested_group_is_scanned (b: bool) (pre rest: list tok)
  : Lemma (requires for_all calm pre /\ not (mem RParen pre) /\ not (mem Comma pre) /\ not (mem Colon pre))
          (ensures scan b true 0 (LParen :: (pre @ (Minus :: rest))) = true)
```

Lean の `flat_negative_ok` と `no_negative_no_generic_ok` は、`(-1, _)`・`(_, -1)`・`((_, 1), _)`・`(x: Maybe<i64>)` と、負のリテラルも総称型の注釈も持たない深さ 2 のタプルが、どれもパターンと判定されることを証明しています。F* の `calm_group_is_pattern` は、`-`・`*`・`<`・`>`・`&`・小文字で始まる名前を持たない括弧が、長さと深さによらずパターンと判定されることを証明しています。モデルは `_` を専用のトークンにしている（コンパイラでは識別子のトークン）ので、小文字で始まる名前の直後に `_` が続く並びでは走査の答えがコンパイラと異なりますが、上の定理と補題はその並びを含みません。

## 進め方

1. **走査が「式」と答えた括弧で、式としての読みとパターンとしての読みの両方を試します（`src/parse_control.rs`）**
   - `grouped_pattern` の `:1895-1920`（`()`、括弧で囲んだ 1 個のパターン、タプル）を「パターンとしての読み」として 1 つの関数に分けます。「式としての読み」は、今の `pattern_expression_argument`（`:1923-1938`）です。
   - `pattern_argument_expression` が偽を返した括弧は、今と同じくパターンとしてだけ読みます。演算子のトークンを持たない括弧の解析は変わりません。
   - 真を返した括弧では、2 つの読みを 1 回ずつ試し、次の表で結果を決めます。

     | 式として `)` まで読める | パターンとして `)` まで読める | 結果 |
     | --- | --- | --- |
     | はい | いいえ | 今と同じ `PatternKind::Argument`（`(divisor + 1)`、`(value + 1)`） |
     | いいえ | はい | パターン（`((_, -1), _)`、`(Maybe.Some (1, -1), true)`、`((_x: Maybe<i64>), _)`） |
     | はい | はい | 両方の読みを持つ形（`(Full -1)`、`(MAX - 1)`、`(1 \| -1)`、`(Maybe.Some (1, -1))`） |
     | いいえ | いいえ | 今と同じ、式としての読みの診断 |

   - パーサーが読みを 1 つに決める方法は採りません。先にパターンとして読み、読めないときだけ式として読む方法では、「修正で変えてはいけない現在の動作」の `constant`・`constant_tight`・`bit_or`・`constructor`・`tuple_element` が、`active_argument` の `E1020`（`a recognizer argument must be a value expression, not a binding pattern`）になります。走査の `-` の規則を広げる方法（直前のトークンが `(`・`,`・`|`・大文字で始まる名前などのときに、負のリテラルの符号とみなす）も、同じ 5 つの関数の括弧をパターンと判定するので、同じデグレになります。
   - 失敗した読みの後は、パーサーの状態を読む前に戻します。戻す対象は、`position`・`previous_end`・`nesting`（`pattern` は `enter` で増やし、成功したときだけ減らします。`:1719`・`:1735`）・`pattern_type_arrow`（`:1900` で替え、成功の経路でだけ戻します）と、読みながら増える記録（`noncanonical`・`dyn_types`・`uses_anonymous_unions` など）です。`Parser::probe`（`src/parser.rs:583`）がパーサーの全フィールドを列挙しているので、戻すフィールドの一覧に使います。
   - 採用する読みが足した記録は残します。先に試した読みを採用するときは、状態を戻す前にその記録を退避し、後の読みが終わってから足します。記録を落とすと、たとえばパターンの型注釈の `dyn` 型が `Program::dyn_types` から抜けます。
   - `Parser::probe` のコピーで試してから本体で読み直す方法は採りません。入れ子の括弧ごとに読む回数が 2 倍になり、解析時間が括弧の深さの指数になります（深さの上限 `MAX_NESTING` は 128 です）。読んだ結果をそのまま採用し、1 つの括弧につき各読みを 1 回までにします。
2. **構文木に、両方の読みを持つ形を足します（`src/syntax.rs` の `PatternKind`、`:3241`）**
   - `PatternKind::Argument(Box<Expr>)` にパターンとしての読み（`Option<Box<Pattern>>`）を足すか、両方の読みを持つ variant を足します。`depth` は 2 つの読みの大きいほうにします。
   - `src/syntax_codec.rs` の符号化（`:3236-3239`、`:3316`）に足し、`pins_encoding_format`（`:4388`）の期待値を更新して、`frontend_cache::FRONTEND_FORMAT`（`src/frontend_cache.rs:35`、今は 62）を上げます。
   - `PatternKind::Argument` を読むほかの場所を、両方の読みに対応させます。式を訪ねる処理（`src/syntax.rs:753`・`:3279`・`:3307`、`src/computation.rs:434`、`src/warnings.rs:1053`）は 2 つの読みの両方を訪ねます。束縛名とパターンの形を読む処理（`src/syntax.rs:3335` の `bound_names`、`src/semantic.rs:2345`）は、パターンとしての読みを読みます。variant を足す場合は、`PatternKind` を `match` する場所のうち `_` の腕を持つもの（`rg -n 'PatternKind::' src/` で探します）で、新しい形が `_` の腕に入ってよいかを 1 つずつ確かめます。
3. **型検査が、括弧の位置で読みを選びます（`src/control.rs`）**
   - パターンとして検査する位置（`:1759-1765`）では、パターンとしての読みがあればそれを検査します。なければ、今と同じ `E1020` を報告します。union の case のペイロード（`case_pattern`）と、認識関数の結果のパターンは、この経路を通ります。
   - `active_argument`（`:2702-2751`）は、今と同じく式としての読みを返します（`:2729-2731`）。認識関数の追加の引数と、その引数のタプルの要素は、この経路を通ります。
   - `payload_binders`（`:2628`）は、パターンとしての読みがあれば、その束縛名を集めます。
   - `| (MAX - 1) -> ...` のように、パターンとして検査する位置に、定数の減算と同じトークン列の括弧を書いた無効なプログラムの診断は、パターンとしての読みの診断（未知の case か認識関数）に変わってかまいません。コードは `E1020` のままです。
4. **整形が、両方の読みを訪ねます（`src/formatter.rs:1593`）**
   - パターンとしての読みを訪ねると、負のリテラルの `-` が前置演算子として記録されます（`:1238-1253`）。前置演算子として記録された `-` と次のトークンのあいだの空白は、元のソースのままになります（`:1019-1031`）。再現 2b の `(Full -1)`・`(Full (-1))` と、「修正で変えてはいけない現在の動作」の `(MAX - 1)` がどれも書き換わらないことを、テストで確かめます。
   - `constant_tight` の `(MAX -1)` は、今は `(MAX - 1)` に書き換わります。修正後に元のまま残ることは許容します。
5. **回帰テストを足します**（3 本とも `suite_frontend` に入っています）
   - `tests/control.rs`: 再現 1a・1b・2a・2b と型注釈の節のプログラムを `accepts` で、`(value + 1)` のプログラムを `rejects(source, "E1020")` で確かめます。「修正で変えてはいけない現在の動作」の 11 個の関数も `accepts` で確かめ、警告が出ないことも確かめます。
   - `tests/control.rs`: `((((_, -1), _), _), _)` の入れ子を 60 段にしたパターンの `match` が受理されることを確かめます。読む回数が深さの指数になる実装では、このテストは終わりません。
   - `tests/pattern_matching.rs`: `run_native_and_wasm`（Native と wasm32 の `-O0`・`-O3`）で、`(Maybe.Some (1, -1), true)`・`((_, -1), _)`・`(1 | -1)`・`(Full -1)`・`Maybe.Some (Full -1)`・`Wrapped (Full -1)` の節が、一致する値で選ばれ、リテラルだけが違う値（`-1` の位置が `1`）では選ばれないことを `test` ブロックで確かめます。「修正で変えてはいけない現在の動作」の 11 個の関数の結果も確かめます。
   - `tests/formatter.rs`: 4 の 3 つの形が整形で変わらないことを確かめます。
   - `src/syntax_codec.rs` のテスト: 両方の読みを持つ形が、符号化と復号で同じ構文木に戻ることを確かめます。
6. **文書を更新します**。`docs/architecture/03-frontend-and-types.md` の「制御構文」の、パターンの展開を説明する段落（152 行目の前後）に、演算子のトークンを持つ括弧は式とパターンの両方の読みを構文木に持ち、型検査が位置で選ぶことを足して、`node scripts/gen-docs.mjs` で `docs/architecture.md` を作り直します。`docs/language/*.md` と `tsuzuri-docs`（`docs/expressions/pattern-matching.md`、`docs/expressions/active-patterns.md`）は、記述どおりの動作になるだけなので変えません。PR の説明に、利用者向けの更新するページがないと書きます。
7. **T2 の検証を実行します**（`AGENTS.md` の Verification）。パーサーと構文木を変えるので、`cargo nextest run --locked --workspace` に加えて、`node tests/control.mjs target/debug/tsuzuri` と `node scripts/check-pr-ready.mjs` を実行します。

## 受け入れ条件

- [x] 再現 1a と再現 2a を `tsuzuri run Main.tz -O0` と `-O3` で実行すると、どちらも `1` を出力して終了コード 0 で終わります（`tests/control.rs` および `tests/pattern_matching.rs` の Native/Wasm32 `-O0`/`-O3` で検証）。
- [x] 再現 1b が `tsuzuri run Main.tz -O0` と `-O3` で 16 行の `1` を、再現 2b が 11 行の `1` を出力して、終了コード 0 で終わります。`tsuzuri check Main.tz --target wasm32` も診断を出しません（`tests/control.rs` の `accepts` で Native/Wasm32 IR を検証）。
- [x] 「同じ走査による型注釈付きパターンの拒否」のプログラムが、`tsuzuri run Main.tz -O0` で 2 行の `1` を出力します（`tests/control.rs` で受理と LLVM 生成を検証）。
- [x] 対照のプログラムが、修正前と同じく診断なしに 15 行の `1` を出力します（`suite_frontend` の `control::`・`pattern_matching::` で検証）。
- [x] 「修正で変えてはいけない現在の動作」の 1 つ目のプログラムが、`tsuzuri run Main.tz -O0` と `-O3` で、診断なしに 11 行の `1` を出力します（`tests/control.rs` で警告なし受理、`tests/pattern_matching.rs` の Native/Wasm32 `-O0`/`-O3` で値を検証）。
- [x] `(value + 1)` のプログラムが、3 行目 7 桁の `E1020`（`expressions are only allowed as recognizer arguments; use 'when' for a guard`）のままです。
- [x] 再現 2b を `tsuzuri fmt Main.tz` で整形しても、11・16・36・41・51 行目が変わりません。「修正で変えてはいけない現在の動作」の 1 つ目のプログラムを整形しても、43 行目（`| Divisible (MAX - 1) -> 1`）と 63 行目（`| Within (lo, (MAX - 1)) -> 1`）が変わりません。整形後の 2 本を `tsuzuri run Main.tz -O0` で実行すると、整形前と同じ出力です（`tests/formatter.rs` でパターン行不変・べき等・`ast_fingerprint` 一致を検証）。
- [x] `tests/control.rs`・`tests/pattern_matching.rs`・`tests/formatter.rs` に「進め方」5 のテストがあり、`cargo nextest run --locked --test suite_frontend` が通ります（`ga80_`・`control::`・`pattern_matching::`・`formatter::` 91 件通過）。入れ子 60 段のテストも通ります。
- [x] `cargo nextest run --locked --lib`（`pins_encoding_format` を含む）が通り、`FRONTEND_FORMAT` が上がっています（`63 → 64`、対象 4 件通過）。
- [ ] `node scripts/gen-docs.mjs --check` と `node scripts/check-pr-ready.mjs` が通ります（分割章のみ更新済み。統合ブランチで `gen-docs.mjs` 再生成後に実行）。
- [ ] `cargo nextest run --locked --workspace` と `node tests/control.mjs target/debug/tsuzuri` が通ります（Lane A2 はターゲット検証。統合後 T2/T3 で実行）。

## 対象外

- 関数ガードの節で、型注釈に `<` を持つ括弧のパターン（`| ((_x: Maybe<i64>), _) -> 1`）が `E0002` になる件は扱いません。関数ガードでは、`grouped_pattern` より前に `guard_predicate`（`src/parse_control.rs:1535-1583`）が `<` を比較と読んで、節を述語と判定します。[A24](_completed/A24-anonymous-unions.md) が記録した制限のうち、この分は残ります。
- アクティブパターンの追加の引数の式が、今拒否される形は扱いません。起票時に次の 4 つを確認しましたが、検証者は調べていません。この修正では結果が変わりません。
  - `Divisible (twice 2)`（関数呼び出し）: `E0002 expected ')' after the pattern`
  - `Within (lo - 1, 9)`（演算子を持つ要素から始まるタプル）: `E0002 expected ')' after the active pattern argument`
  - `Sums (Maybe.Some (1, 1))`（演算子のトークンを持たないコンストラクタの呼び出し）: `E1020 a recognizer argument must be a value expression, not a binding pattern`
  - `Divisible (1 | 2)`（演算子が `|` だけの式）: 同じ `E1020`
- `-` と数値のあいだの空白で負のリテラルと減算を区別する規則（`Full -1` と `Full - 1`）は入れません。今受理される `Divisible (MAX -1)` の意味が変わる、言語の規則の変更になります。
- `tsuzuri fmt` が、パターンと関係のない場所で `Debug.print (g (-1))` を `Debug.print (g (- 1))` に、`def (|Name|_|)` を `def (| Name | _ |)` に書き換える動作は扱いません。起票時に見つけたもので、原因は調べていません。
- アクティブパターンの認識関数の呼び出しを直列コールバックの解析が見落とす件は [GA74](_completed/GA74-serial-callback-analysis-skips-active-pattern-steps.md)、`i128` のリテラルの `match` が `-O0` で別の節を選ぶ件は [GA75](_completed/GA75-match-i128-switch-wrong-arm-at-o0-aarch64.md)、`match` の節を書き換えずに残す単純化によるコンパイラのパニックは [GA76](_completed/GA76-simplifier-unsubstituted-inlined-parameter-panics.md)、残りパターンを持つ OR の節に出る誤った `W1003` は [GA85](GA85-false-w1003-rest-pattern-intersect-nesting-limit.md) で扱います。

## 追加の調査結果（2026-12-23）

HEAD `53d32133` のコンパイラ（`2026.12.22+stable.1`、macOS arm64）で確かめました。`( … )` を式とパターンの両方で読み、型検査が位置で選ぶ修正を、ソースの複製に当てて試しました。再現 1a〜2b、型注釈の節、対照、「修正で変えてはいけない現在の動作」のプログラムは、`-O0` で期待する結果になります。

### 負のリテラル以外にも、同じ走査で拒否されるパターンがある

`k` は `i64` の変数、`Divisible` は引数を 1 つ取る部分アクティブパターン、`Quot` は引数を 1 つ取って `Maybe<i64>` を返す部分アクティブパターン（`q` はペイロードの変数）、`P` は `record P { dx: i64 }` です。

| 拒否されるパターン | 今の結果 |
| --- | --- |
| `(Divisible (k + 1), 0)`、`(Quot k q, _)`、`([-1], 0)`、`({ dx = -1 }, 0)`、`(P { dx = -1 }, 0)` | `E0002` `expected ')' after the active pattern argument` |
| `Some (Divisible (k + 1))`、`Some (Quot k q)`、`Some ([-1])`、`Some ({ dx = -1 })` | `E1020` `expressions are only allowed as recognizer arguments; use 'when' for a guard` |
| `Some (P { dx = -1 })` | `E1018` `unknown computation builder 'P'; define its operations in P.tc` |

最後の行は、「進め方」1〜3 だけでは直りません。`P { dx = -1 }` は、式としては「ビルダー `P` のコンピュテーション式」と読めます。`src/computation.rs` の `expand_pattern`（432 行）が式としての読みを展開すると、型検査より前に `E1018` になります。両方の読みを持つ形では、式の展開に失敗したら、式としての読みだけを捨てます。この規則で、`Some (P { dx = -1 })` も受理されました。

### 「対象外」の、引数の式が拒否される形も、同じ関数の誤りで、一緒に直せる

走査は、演算子の表にない書き方の式を「パターン」と答えます。「対象外」の 4 つのほかに、次の引数も今は拒否されます。`twice` は `i64 -> i64` の関数、`xs` は `[i64]`、`Two` は引数にタプルを、`Near` は `Maybe<i64>` を取る部分アクティブパターンです。

- `E0002`: `Divisible (twice 3)`・`(xs[0])`・`(k ** 2)`・`(k <<< 1)`・`(k |> twice)`・`(match k with | 2 -> 4 | _ -> 3)`、`Two (k + 1, 2)`・`(twice k, 9)`
- `E1020`（`a recognizer argument must be a value expression, not a binding pattern`）: `Divisible (k | 3)`・`(k as i64)`、`Near (Some k)`・`(Some 3)`

「進め方」1 は、走査が「式」と答えた括弧だけを 2 通りに読むので、これらは残ります。走査（`pattern_argument_expression`）をやめて、次の規則にすることをお勧めします。試した修正では、上の形がすべて受理され、値の合うアームが選ばれました。

| 読めた方 | 大文字の名前の引数の `( … )` | それ以外の位置 |
| --- | --- | --- |
| 両方 | 両方の読みを持つ形 | パターン |
| パターンだけ | パターン | パターン |
| 式だけ | 今と同じ `PatternKind::Argument` | 今と同じ `PatternKind::Argument`（`E1020` になる） |
| なし | 先まで読めた方の誤り | 先まで読めた方の誤り |

- 式としては `(` から読みます。`(k + 1, 2)` のようなタプルも式になります。
- 名前・リテラル・それらのタプルだけのパターン（`Some (a, b)`）は、今の `active_argument` が値へ直せるので、式としての読みを残しません。
- 引数の中の `match` にも `( … )` のパターンを書けるので、段ごとに 2 通りに読むと、読む回数が段の数に対して指数的に増えます。`(` の位置ごとに読んだ結果を覚えます。
- `src/parser.rs` の単体テスト `probes_carry_no_records` は、`Parser::probe` の回数を 121 回と決めています。`probe` の上で読むと回数が変わるので、期待値を直します。`probe` が記録を持ち込まないこと（`carried` が 0）の期待は変えません。

試した修正では、整形の `-` の空白を式としての読みだけで決めたので、再現 2b の 36・41・51 行目が書き換わりました。「進め方」4 のとおり、パターンとしての読みも訪ねる必要があります。

### 仕様の文書

大文字で始まる名前の後の `( … )` は、名前が union のケースならパターン、引数を取る認識関数なら式です。この規則を、`docs/language/05-control-and-expressions.md` の「アクティブパターン」と、`tsuzuri-docs/docs/expressions/active-patterns.md` に書きます。

### 後に続くチケット

GC27 は、関数ガードの `guard_predicate` を、この修正の読み方と、覚えた結果を使って直します。「対象外」の、関数ガードの `| ((_x: Maybe<i64>), _) -> 1` もそのチケットで扱います。「対象外」の、`tsuzuri fmt` が式の `(-1)` を `(- 1)` に書き換える件は、GC51 で扱います。

### 追加する受け入れ条件

- [x] 上の表のパターンが、`match` の節ですべて受理され、値の合う節だけが選ばれる。`Some (Some (-1))` と `Some ((-1, 1))` も同じである。
- [x] 「対象外」の `Divisible (twice 2)`・`Within (lo - 1, 9)`・`Sums (Maybe.Some (1, 1))`・`Divisible (1 | 2)` と、上に挙げた引数の式が受理される。
- [x] 今受理される `Divisible (k & -2 as i64)`・`((k + 1) as i64)`・`((k + 1) | 3)`・`(xs[(k + 1)])`、`Near (Some (k + 1))`・`(Some (-1))`・`(Some xs[(k + 1)])` と、`[i64]` を引数に取る `Has ([-1, k])`・`Has ([(k + 1), 2])` が、今と同じ値で受理される。`| Some (k + 1) -> …` は、今と同じ `E1020` になる。
- [x] 引数の中の `match`（`Divisible (1 * (match k with | Divisible ( … ) -> 2 | _ -> 3))`）を 20 段入れ子にしたパターンで、`Parser::probe` の回数が段の数の 2 乗以下である（`src/parser.rs` の `PROBES` を使う単体テスト）。
- [ ] 上の「仕様の文書」の 2 つに規則があり、`node scripts/gen-docs.mjs --check` が通る（`docs/language/05-control-and-expressions.md` は更新済み。`tsuzuri-docs` と `gen-docs.mjs` は統合時に同期）。

### 反例のモデル

反例の核を Lean 4 で書いたモデルは [GA80-appendix-model.md](GA80-appendix-model.md) にあります。

## 追加の調査結果（2026-12-24）

HEAD `f9bf9498` のコンパイラ（`2026.12.22+stable.1`、macOS arm64）で確かめました。前の節の規則は、丸括弧で囲んだ引数だけを対象にしています。次の形は、その規則を実装しても拒否されたままです。

### 丸括弧で囲まない配列・リスト・レコードの引数が拒否される

```text
record Cfg { divisor: i64 }

def (|InSet|_|) :: ref [i64] -> i64 -> bool = \set value -> Array.contains value set
def (|InList|_|) :: ref [|i64|] -> i64 -> bool = \set value -> List.contains value set
def (|By|_|) :: ref Cfg -> i64 -> bool = \cfg value -> value % cfg.divisor == 0

def array :: i64 -> i64 = \n -> match n with | InSet [12, 13] -> 1 | _ -> 0
def empty :: i64 -> i64 = \n -> match n with | InSet [] -> 1 | _ -> 0
def list :: i64 -> i64 = \n -> match n with | InList [|12, 13|] -> 1 | _ -> 0
def by :: i64 -> i64 = \n -> match n with | By Cfg { divisor: 4 } -> 1 | _ -> 0

Debug.print $"{array 12} {array 14} {empty 12} {list 12} {list 14} {by 12} {by 13}"
```

- 実際の結果: `tsuzuri run Main.tz` は、`-O0` でも `-O3` でも、4 つの引数の位置の `E1020`（`a recognizer argument must be a value expression, not a binding pattern`）になります。
- 期待する結果: 標準エラー出力に `1 0 0 1 0 1 0` を表示します。4 つの値を先に `let` で束縛し、その名前を引数に書くと、今もこの結果です。`docs/language.md` 3984 行目は、追加の引数を「対象値よりも前に評価されて引き渡されます」と書き、書ける式の種類を制限していません。
- 原因: `named_pattern` は、引数を `pattern(4)` で読みます（`src/parse_control.rs:1868`）。`[12, 13]` は配列のパターンになり、`active_argument`（`src/control.rs:2702-2751`）が式に直すのは名前・リテラル・タプルだけなので、最後の `_` の場合で `E1020` になります。`InSet [d, 20]` も同じです。`InSet [d - 1, d + 1]` は、配列のパターンとして読めないので `E0002`（`expected the end of the collection pattern`）になります。

### 前の節の規則への追加

1. 大文字の名前の引数の位置では、`[ … ]`・`[| … |]`・`Name { … }` も、前の節の表の「大文字の名前の引数の `( … )`」の列で読みます。式として読むのは、対応する閉じ括弧までです（`Parser::primary`）。後ろの `|`・`&`・`as`・`when` はパターンの続きなので、`expression(0, …)` で先まで読んではいけません。読んだ結果を覚える位置にも、この 3 つの括弧を足します。
2. 両方で読めた `[12, 13]` や `[d, 20]` では、式としての読みを必ず残します。`active_argument` で配列・リスト・レコードのパターンを式に直す方法は採りません。パターンは、要素の区切りの `;` とフィールドの `=` も認めます。式に直すと、配列とレコードの式では書けない `InSet [12; 13]` と `By Cfg { divisor = 4 }` まで受理されます。
3. どちらの読みを使うかは、位置で決めます。union のケースの引数と、認識関数の引数の後ろのペイロードは、今と同じくパターンです。

1〜3 をソースの複製に当てると、上のプログラムと下の受け入れ条件の配列・リスト・レコードの形が期待する結果になり、`suite_frontend` の 635 個と `tests/control.mjs` が通りました。前の節の `( … )` の規則と、読んだ結果を覚えることは、同時に試していません。

「仕様の文書」の 2 つに書く規則は、`( … )` だけでなく `[ … ]`・`[| … |]`・`Name { … }` も含めます。ペイロードの位置がパターンであることも書きます。回帰テストは `tests/pattern_matching.rs` に足します。

### 追加する受け入れ条件

- [x] 上のプログラムが、`tsuzuri run Main.tz` の `-O0` と `-O3` で、診断なしに `1 0 0 1 0 1 0` を標準エラー出力に表示し、終了コード 0 で終わる（`tests/pattern_matching.rs` の `Edition::LATEST` Native/Wasm32 `-O0`/`-O3` で検証）。
- [x] `InSet [d, 20]` と `InSet [d - 1, d + 1]` が受理され、`d` が 12 のとき、前者は 12 に一致して 13 に一致せず、後者は 13 に一致して 12 に一致しない。
- [x] `InSet [1, 2] | InSet [3, 4]`・`InSet [5, 6] & k when k > 5`・`By Cfg { divisor: 7 } as whole`、変数 `divisor` を使う `By Cfg { divisor }`、`if let InSet [12, 13] = n`、関数ガードの `| InSet [12, 13] -> …` が受理される。
- [x] `Divisible (Int.max 2 3)`・`(24 >>> d)`・`(d ^^^ 1)`・`(d ||| 1)`・`(d &&& 6)`・`(~~~d)` が受理される（今はどれも `E0002`）。
- [x] `InSet [1, _]`・`InSet [1, ..rest]`・`InSet [12; 13]`・`By Cfg { divisor = 4 }`（今はどれも `E1020`）と `Some [k + 1]`（今は `E0002`）が、コンパイルエラーのままである。
- [x] 次のプログラムが、今と同じく `7 -9 5 6 0` と `3 100 -1` を標準エラー出力に表示する。`Some [1, b]` の `b` は、引数の `b` ではなく新しい束縛である。

```text
record Point { dx: i64, dy: i64 }

def (|Digits|_|) :: i64 -> i64 -> Maybe<[i64]> = \base value ->
    if value < base * base then Some [value / base, value % base] else None
def (|Moved|_|) :: i64 -> i64 -> Maybe<Point> = \by value ->
    if value > by then Some (Point { dx: value - by, dy: by }) else None

def case :: Maybe<[i64]> -> i64 -> i64 = \m b ->
    match m with
    | Some [1, b] -> b
    | Some [2] | Some [3] -> -b
    | Some [4, n] & Some [_, 5] -> n
    | Some [6] as whole when Maybe.is_some whole -> 6
    | _ -> 0

def payload :: i64 -> i64 = \n ->
    match n with
    | Digits 10 [4, low] -> low
    | Moved 100 Point { dx: 1, dy } -> dy
    | _ -> -1

Debug.print $"{case (Some [1, 7]) 9} {case (Some [3]) 9} {case (Some [4, 5]) 9} {case (Some [6]) 9} {case None 9}"
Debug.print $"{payload 43} {payload 101} {payload 7}"
```

## 実装と検証（2026-12-26）

- 実装:
  - `src/parse_control.rs`: `pattern_argument_expression` を削除し、`(` … `)` および大文字始まりの名前の引数位置の `[` … `]`・`[|` … `|]`・`Name {` … `}` に対して、チェックポイント（`ParserCheckpoint`）上でパターンと式の両方を 1 回ずつ試す `dual_pattern` を導入。名前・リテラル・それらのタプルだけからなる値パターン（`is_active_value_pattern`）および引数以外の位置でパターンが成功した場合は式側の再解析を省略し、式側の解析結果は `speculative_pattern_depth > 0` の間 `pattern_expr_memo` に開始トークン位置でメモ化して `match` 入れ子の指数時間再解析を回避（`Parser::probe` 回数は 0）。
  - `src/parser.rs`: `pattern_expr_memo` と `speculative_pattern_depth` を追加し、`collection_literal` / `identifier_expression`（`allow_record && !stop_at_newline`）/ `grouped_expression` でメモ再利用を実行。`probes_carry_no_records` の期待プローブ数を `80 + 41` から `41`（`type_test_ahead` 由来 80 件削除分）へ更新。
  - `src/parse_canonical.rs`: `push_noncanonical` を `pub(super)` へ変更。
  - `src/syntax.rs`: `PatternKind::Argument(Box<Expr>, Option<Box<Pattern>>)` へ変更し、走査関数（`in_pattern`・`visit_expressions_mut`・`visit_expressions`・`bound_names`）を更新。
  - `src/computation.rs`: `expand_pattern` で両方の読みを持つ節の式展開が失敗したときは式側の読みを破棄してパターン側の読みのみ展開（`Some (P { dx = -1 })` に対応）。
  - `src/control.rs`: `pattern_alternatives` と `payload_binders` は `Some(alternative)` があればパターン側を採用し、`active_argument` は常に式側を採用。
  - `src/formatter.rs`・`src/warnings.rs`・`src/semantic.rs`・`src/repl.rs`・`src/const_type_expr.rs`: `PatternKind::Argument(_, alternative)` の両側（またはパターン側）を走査。
  - `src/syntax_codec.rs`・`src/frontend_cache.rs`: `PatternKind::Argument` の符号化・復号を更新し、`FRONTEND_FORMAT` を `63` から `64` へ更新。
  - テスト: `src/parser.rs`（`nested_active_pattern_match_uses_bounded_probes`）、`src/syntax_codec.rs`（`round_trips_ambiguous_argument_pattern`）、`tests/control.rs`（`ga80_dual_pattern_and_expression_arguments`）、`tests/pattern_matching.rs`（`ga80_nested_negative_literals_and_active_pattern_arguments`）、`tests/formatter.rs`（`ga80_preserves_negative_pattern_and_subtraction_spacing`）。
- 検証コマンドと結果:
  - `cargo fmt --all -- --check`: 成功。
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --all-targets -- -D warnings`: 成功（警告 0 件）。
  - `cargo nextest run --locked --profile ci --lib -E 'test(probes_carry_no_records) | test(nested_active_pattern_match_uses_bounded_probes) | test(round_trips_ambiguous_argument_pattern) | test(pins_encoding_format)'`: 4 件通過（`probes_carry_no_records` は期待値更新後に単独再実行で 1 件通過）。
  - `cargo nextest run --locked --profile ci --test suite_frontend -E 'test(ga80_) | test(control::) | test(pattern_matching::) | test(formatter::)'`: 91 件通過。
- 文書:
  - 更新済み（分割章のみ）: `docs/language/05-control-and-expressions.md`, `docs/architecture/03-frontend-and-types.md`。
  - 未実施（統合ブランチで実行）: `node scripts/gen-docs.mjs`、`_features/README.md` 台帳更新、`tsuzuri-docs` 同期（対象: `docs/expressions/active-patterns.md`）。
