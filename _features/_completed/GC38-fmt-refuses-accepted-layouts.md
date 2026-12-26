# GC38: コンパイラが受理するプログラムを `tsuzuri fmt` が `E2000 … please report a bug` で拒否する（`{` で始まるプレースホルダー、縦に揃えた `match` のアーム、4 つのまれなレイアウト）

| 項目 | 内容 |
| --- | --- |
| ID | GC38 |
| 分類 | 不具合（誤った拒否。フォーマッタの出力が、元と同じ構文木にならない） |
| 優先度 | P2（B は OCaml や F# でよく使うアームの書き方。1 つのファイルが拒否されると、ディレクトリを渡した `fmt` はどのファイルも整形しない。ファイルは壊れない。A と C だけなら P3） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 関連 | G05・G46・B16・TZ04 |
| 親 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 状態 | done |
| 起票 | 2026-12-23（構文とレイアウトの規則を Lean 4 のモデルと列挙で調べて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（仕様どおりに、受理されるプログラムを整形できるようにする。言語の意味は変えない） |
| 影響 | `tsuzuri fmt`・`fmt --check` と、同じ関数を呼ぶ LSP の整形。コンパイルの結果には影響しない |
| 主な影響ファイル | `src/formatter.rs`（`spacing`、`Layout::before`、`Layout::token`、`Canonical::expression`、`print_tokens`）, `src/parse_control.rs`（`layout_block`）, `src/parser.rs`（`computation_sequence`、`block_after_open`、`Program` の初期値）, `src/syntax.rs`（`Program`）, `src/syntax_codec.rs`, `src/frontend_cache.rs`（`FRONTEND_FORMAT`）, `src/kg_capture.rs`, `src/api_diff.rs`, `src/const_type_expr.rs`, `tests/formatter.rs`, `docs/language/03-types-and-memory.md`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

期待する結果の根拠は、A・B・C で共通です。`docs/language/01-overview-and-declarations.md` の「1 ファイル = 1 モジュール」は、「`tsuzuri fmt [--check] <file|directory> [--json]` コマンドは、コードの意味論を一切変更することなく、空白文字とインデントを保守的かつ美しく整えます。」と書いています。下のプログラムを `fmt` の対象外とする文はありません。

`fmt` は、整形した後の構文木を元と比べ、違えば何も書きません。そのため、ファイルは壊れません。エラーの位置はいつも `1:1` なので、原因の行は分かりません。拒否されるファイルと、整形が必要な別のファイルを同じディレクトリに置いて `tsuzuri fmt .` を実行すると、別のファイルも整形されません。行番号は HEAD `53d32133` のものです。

### A. `{` で始まるプレースホルダー

```text
record P { x: i64, y: i64 }

def main :: unit -> i32 = \() ->
    let p = P { x: 1, y: 2 }
    do! IO.puts $"moved: { { p with x = 10 }.x }"
    0
```

- 実際の結果: `tsuzuri run` は `moved: 10` を出力しますが、`fmt` は拒否します。

```text
$ tsuzuri fmt Main.tz
Main.tz:1:1: error[E2000]: formatter produced invalid syntax: a single '}' in an interpolated string must be written '}}'; please report a bug
```

- 期待する結果: `$"moved: { { p with x = 10 }.x}"` に整形されます（この文字列は、今も `moved: 10` と表示します）。`docs/language/03-types-and-memory.md` の「文字列補間」は、「`tsuzuri fmt` はプレースホルダの式も通常の式と同じ規則で整形し、書式指定と `{{`／`}}` は保ちます」と書いています。
- 原因: `spacing`（963〜971 行）は、`InterpolationStart`・`InterpolationMiddle` の直後に、いつも空白を入れません。次のトークンが `{` だと出力が `{{` になり、エスケープした波括弧として読まれます。
- 同じ原因のほかの形: ブロックで始まる `$"block: { { let a = 20; a + 1 } }"` は、`formatter would change program semantics` で拒否されます。丸括弧で囲んだ `{({ p with x = 10 }).x}` は整形できます。

### B. 行の途中の最初のアームに揃えたアーム

```text
def name :: i64 -> string = \n ->
    match n with | 0 -> "zero"
                 | _ -> "many"

def main :: unit -> i32 = \() ->
    do! IO.puts (name 1)
    0
```

- 実際の結果: `tsuzuri run` は `many` を出力しますが、`fmt` は拒否します。

```text
$ tsuzuri fmt Main.tz
Main.tz:1:1: error[E2000]: formatter produced invalid syntax: expected the end of the file; declarations must precede the entry-point code; please report a bug
```

- 期待する結果: このプログラムは変わりません。`docs/language/05-control-and-expressions.md` の「パターンマッチ短縮ラムダ（`\match`）」は、「単一行および複数行アームを通常の `match` 式と同じ整列規則で整形します」と書いています。
- 原因: パーサー（`src/parse_control.rs` の `match_arms`、1467〜1470 行）は、行頭にある 2 つ目以降の `|` が、最初の `|` と同じ列にあるときだけアームとして読みます。`Layout::before`（669〜676 行）は、`|` の元の列が `match` や `\` の列と同じときだけ持ち主を見つけます。ここでは見つからず、744〜750 行の「上の行のインデント + 4」が使われるので、最初の `|` の列とずれます。
- 同じ原因のほかの形: 次の形は、どれも `tsuzuri run` では正しく動き、`fmt` は上と同じエラーで拒否します。コンピュテーション式の `match! m with | 1 -> …` も、次の行のアームを最初の `|` に揃えると拒否されます（文言は `formatter produced invalid syntax: expected an expression`。列の規則は `src/parser.rs` 6104〜6108 行の `computation_match` にあり、`Canonical::computation` はアームを登録していません）。最初のアームを行頭に置いた形と、すべてのアームを 1 行に書いた形は整形できます。

```text
def clamp :: i64 -> i64 = \x -> | x < 0 -> 0
                                | x > 9 -> 9
                                | otherwise -> x

def flip :: i64 -> i64 = \match | 0 -> 1
                                | _ -> 0

def add :: i64 -> i64 -> Result<i64, 'E> = \x y ->
    try @checked x + y with | e is OverflowException -> e
                            | e -> e

def main :: unit -> i32 = \() ->
    let a: Channel<i64> = Channel.make 1
    let b: Channel<i64> = Channel.make 1
    Channel.send b 5
    let got = select | recv x from a -> x
                     | recv y from b -> y
    do! IO.puts $"{clamp 12} {flip 0} {Result.is_ok (add 1 2)} {got |> Maybe.or 0}"
    0
```

### C. 4 つのまれなレイアウト

どれも `tsuzuri run` では正しく動きます。それぞれ別の判断が原因です。

1. ブロックより深く、直前の本体より浅い文。`106` を出力しますが、`fmt` は `formatter would change program semantics` で拒否します。

```text
def total :: i64 -> i64 = \n ->
    let mut sum = 0
    for i in 1 ..= n do
            sum += i
        sum += 100
    sum

def main :: unit -> i32 = \() ->
    do! IO.puts $"{total 3}"
    0
```

「ソースと宣言」は、ブロックが「それより浅いインデントが出現した時点」で終わると書いているので、`sum += 100` はループの後の文です。`Layout::before` の 744〜750 行は、上の段より深い行に「上の段 + 4」を付けます。ループの本体（722 行）も同じ列になるので、`sum += 100` がループの中に入ります。

次の場所の文でも、同じ文言で拒否されます。ブロックを読む関数がそれぞれ違います。

| 場所 | 文を読む関数 |
| --- | --- |
| 上の `total` の本体、`let … else` の本体 | `layout_block`（`src/parse_control.rs` 440 行） |
| `do!` を含む関数の本体、`Maybe { … }` などのコンピュテーション式 | `computation_sequence`（`src/parser.rs` 5687 行） |
| `\k -> { … }` のような波括弧のブロック | `block_after_open`（`src/parser.rs` 4878 行） |

2. 複数行のコメントの後の `do` と `->`。`sum = 6` を出力しますが、`fmt` は同じ文言で拒否します。`let f = \x /* a（改行）b */ ->` の次の行に本体を書いた形も同じです。

```text
def main :: unit -> i32 = \() ->
    let mut sum = 0
    for i in 1 ..= 3 /* both
ends */ do
        sum += i
    do! IO.puts $"sum = {sum}"
    0
```

本体のインデントは `previous_indent + 4`（722 行）です。`previous_indent` は、出力の最後の行の先頭の空白の数（`print_tokens` の 124〜131 行）なので、ここではコメントの 2 行目の `0` になります。

3. `let` で終わるブランチの後の、`if` より右の `else`。`1 2` を出力しますが、`fmt` は `formatter produced invalid syntax: expected an indented expression or '{ ... }' after 'else'` で拒否します。

```text
def pick :: bool -> i64 = \c ->
    let mut r = 0
    if c then
        r = 1
        let _seen = r
      else
        r = 2
    r

def main :: unit -> i32 = \() ->
    do! IO.puts $"{pick true} {pick false}"
    0
```

`let` で終わるブロックの値 `()` には、次のトークンの位置（ここでは `else`）が付きます（`src/parse_control.rs` の `layout_block`、542 行）。`else_owners` のキーは `then_branch.span.end`（1194・1211 行）なので `else` の開始より後ろになり、662〜667 行の検索が持ち主を見つけません。`if let` の `else` も同じエラーになります。`else` の代わりに `elif` を書いた形は拒否されませんが、`elif` が `if` より 4 列右に残ります。`elif` の位置から始まる `else_branch` が `then_branch.span.end` より前にあるので、1193 行の条件が偽になり、`else_owners` に登録されないためです。

4. 空白で区切った 3 つの `~`。`let n = 5` の後の `$"{~ ~ ~n}"` は `-6` ですが、`fmt` は `formatter would change program semantics` で拒否します。`spacing`（1019〜1032 行）が前置演算子の間の空白を消し、1 つの演算子 `~~~` に変わるためです。

- 見つけ方: パーサーのブロックの規則と `Layout::before` を Lean 4 で書き、文・`let`・`for`・`if`・`else` を並べた 3〜5 行のプログラムを列挙して、コンパイラと比べました（1,420,000 個で判定が一致）。C の 1 と 3 はその反例です。アームを含む 4 行のプログラム 331,776 個の列挙では、受理されるもののうち 4,620 個を `fmt` が拒否し、B が見つかりました。残りは、`std/` などのソースの空白・改行・コメントを変える実行と、手で書いた例で見つけました。原因は上の説明で分かるので、モデルは付けていません。

## 進め方

修正後の動作についての次の説明は、ソースを読んで求めた【推定】です。

1. A: `spacing` で、直前が `InterpolationStart`・`InterpolationMiddle`、今のトークンが `LeftBrace` のときだけ `" "` を返します。プレースホルダーの終わりは変えません（`}}"` の最初の `}` は、中の `{` を閉じると読まれます）。
2. B: `Hints` に、各アームから同じ式の最初のアームへの対応を足し、`match`・`try`・`select` では `Canonical::expression`、`match!` では `Canonical::computation` が登録します。`try` と `match!` のアームは、今は何も登録していません。`Layout::token` は、最初のアームの `|` が行の途中にあるとき、出力した列を記録します。`Layout::before` は、行頭にある後のアームに、その列を使います。最初のアームが行頭にあるときは、今の規則のままにします。
   - 対応のキーに注意します。`match`・`try`・`match!` のアームの `span` は `|` から始まりますが、`SelectArm::span` は `|` の次の語から始まります。`arm_owners` のキー `arm.pattern.span` は、条件だけのガード（`| x < 0 -> 0`）では `|` の位置なので、`next.span.start` での検索では見つかりません。
   - `| 0 ->` の次の行に本体を書いた形では、最初のアームの本体は、今の 722 行の規則で `match` の行のインデント + 4 になります。後のアームの `|` より左ですが、手でこの形に書いたプログラムは、同じ結果で動きました。
   - 最初のアームを行頭へ移す案は採りません。`fmt` は改行を足さないからです。
3. C の 1: `layout_block`・`computation_sequence`・`block_after_open` の 3 つで、最初の文と後の文がどちらも行頭にあり、後の文の列が最初の文の列より深いとき、その文と最初の文の開始位置を `Program` の新しい一覧に記録します。比べる相手は引数の `indent` ではなく最初の文の列です（波括弧のブロックと `computation_sequence(None, …)` には `indent` がありません）。`Layout::before` は、この文にブロックの最初の文の出力の列を使います。通常のコードでは一覧は空です。`canonicalize` は、`declaration_starts` と同じように、比較の前に一覧を消します。式の途中の改行は一覧に入らないので、今の「+ 4」のままです。
   - `n += 1` の次の行に、4 列深く `n += 2` を書いた形は、今は深いまま整形されます。修正後は `n += 1` と同じ列に揃います。プログラムの意味は変わりません。
   - `Program` のフィールドは、`src/syntax_codec.rs`・`src/kg_capture.rs`・`src/api_diff.rs` がすべて列挙し、`src/parser.rs` 824 行と `src/const_type_expr.rs` 2370 行が初期化しているので、合わせて直します。符号化した形が変わるので、`FRONTEND_FORMAT`（`src/frontend_cache.rs` 35 行）を 1 増やし、`syntax_codec` の単体テスト `pins_encoding_format` の期待値を更新します。`declaration_starts` と同じく、`Mode::Full` のときだけ書きます。
4. C の 2: `previous_indent` を、「コメントの外の改行で始まった、最後の行のインデント」にします。`print_tokens` で、改行を含む `pending` を出力したときだけ更新します。行頭のコメントの後にトークンがある行（`/* x */ while n < 3 do`）では、今と同じくコメントのインデントを使います。PR81 が同じ行を変えるので、1 つずつマージします。
5. C の 3: `if` と `if let` の `else_owners` のキー（1194・1211 行）を `then_branch.span.start` に変え、1193 行の条件を `else_branch.span.start > then_branch.span.start` に変えます（`else` のない `if` では、両方の `span` が同じです）。検索では、`else` より前から始まる区間を後ろから順に調べて、`else` を含む最初のものを選びます。最も内側の `if` になります。542 行の位置は診断にも使われるので変えません。
6. C の 4: 前置の `~` が続くとき、`separated`（元の空白の有無）を返します。`~ ~n` は、今は `~~n` に詰められますが、修正後は書かれた空白が残ります。
7. `tests/formatter.rs` に、上のすべてのプログラムを足します。整形した結果、2 回目の整形で変わらないこと、`ast_fingerprint` が同じことを確かめます。
8. `docs/language/03-types-and-memory.md` の「文字列補間」と `docs/architecture/03-frontend-and-types.md` 316 行の「余分な空白を挿入しません」に、`{` で始まる式の前には空白を 1 つ残すと書き、`node scripts/gen-docs.mjs` を実行します。

A・B・C は別の判断なので、コミットを分けられます。

## 受け入れ条件

- [x] A の 2 つのプレースホルダーは、`$"moved: { { p with x = 10 }.x}"` と `$"block: { { let a = 20; a + 1 }}"` に整形され、もう一度 `fmt` を実行しても変わらない。
- [x] B の 2 つのプログラムと、アームを揃えた `match!` で、`tsuzuri fmt --check Main.tz` が終了コード 0 になる。
- [x] B の 1 つ目のプログラムの `match` を次のように崩しても、`fmt` で元に戻る（最初の `|` の新しい列に揃う）。

```text
def name::i64->string=\n ->
  match n with |0->"zero"
               |_->"many"

def main :: unit -> i32 = \() ->
    do! IO.puts (name 1)
    0
```

- [x] C の 1 は、`sum += i` が 8 列、`sum += 100` が 4 列のインデントになり、3 は、`else` が `if` と同じ列になる（`if let` の `else` と、`elif` に変えた形も同じ）。2 と 4 も拒否されない。1 の表のほかの場所でも、ループの後の文がループと同じ列になる。4 つとも、整形の前後で `tsuzuri run` の出力が同じである。
- [x] 今も整形できる形が変わらない: `cargo nextest run --locked --test suite_frontend formatter::` が、既存の期待値を変えずに通る。`std/`・`examples/`・`benchmarks/`・`tests/fixtures/` の各ファイルの整形の結果が、修正の前後で 1 バイトも変わらない。

## 対象外

- `E2000` のメッセージに原因の位置を付けることと、拒否されたファイルを飛ばしてディレクトリの残りを整形すること。
- `fmt` が行幅で改行すること（仕様が、しないと書いている）。

## 実装と検証（2026-12-26）

- A: `src/formatter.rs` の `spacing` で、`InterpolationStart`/`InterpolationMiddle` の直後が `LeftBrace` のとき `" "` を返すようにした。
- B: `Hints::arm_first` に `match`/`try`/`match!`/`select` の各アームから `(先頭アーム, 終端)` への対応を登録し、`Layout::token` で行途中の先頭 `|` の列を記録して、`Layout::before` で後続アームを揃えるようにした。
- C.1: `Program::aligned_statements`（`Mode::Full` のみ符号化）を追加し、`layout_block`/`computation_sequence`/`block_after_open` で先頭文より深い後続文を記録して、`Layout::before` で先頭文の出力列に揃えるようにした。これに伴い `src/frontend_cache.rs` の `FRONTEND_FORMAT` を `65 -> 66` に上げ、`src/syntax_codec.rs` の `GOLDEN` を更新した（末尾に空ベクタの `00` 1 byte）。
- C.2: `print_tokens` で改行を含む `pending` を出力したときだけ `layout.previous_indent` を更新するようにした（複数行コメント後の `do`/`->` で崩れない。`Layout::token` は 7 引数以内のまま）。
- C.3: `If`/`IfLet` の `else_owners` のキーを `then_branch.span.start` にし、`else_branch.span.start > then_branch.span.start` を条件に逆順検索で最も内側の `if` を選ぶようにした。
- C.4: `spacing` で前置 `Tilde` の直後が `Tilde` のとき `separated` を返すようにした。
- 文書: `docs/language/03-types-and-memory.md` と `docs/architecture/03-frontend-and-types.md` を更新（`docs/language.md`・`docs/architecture.md` の再生成は統合時に実施）。
- 回帰テスト: `tests/formatter.rs`（`gc38_formats_accepted_interpolation_arm_and_block_layouts`）。
- 検証結果:
  - `cargo fmt --all -- --check` 通過
  - `cargo clippy --locked --workspace --all-targets -- -D warnings` 通過
  - `--lib (syntax_codec|frontend_cache)::`: 42 passed
  - `suite_frontend` (`formatter::`): 47 passed（既存 46 + 新規 1）
- 変更ファイル: `src/formatter.rs`, `src/parse_control.rs`, `src/parser.rs`, `src/syntax.rs`, `src/syntax_codec.rs`, `src/frontend_cache.rs`, `src/api_diff.rs`, `src/kg_capture.rs`, `src/const_type_expr.rs`, `tests/formatter.rs`, `docs/language/03-types-and-memory.md`, `docs/architecture/03-frontend-and-types.md`, `_features/_completed/GC38-fmt-refuses-accepted-layouts.md`。
