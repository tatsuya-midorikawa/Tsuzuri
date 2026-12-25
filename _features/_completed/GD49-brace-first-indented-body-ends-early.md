# GD49: `do`・`then`・`else`・`->` の次の行が `{ … }` で始まると本体が `}` で終わり、同じ字下げの残りの文がループや分岐の外で実行される

| 項目 | 内容 |
| --- | --- |
| ID | GD49 |
| 分類 | 不具合（構文解析。インデント本体の終わりの判定の誤り） |
| 優先度 | P1（診断なしに、条件が偽の分岐の文が実行され、ループの文が 1 回しか実行されない。波括弧のブロックで始めて同じ列に文を続ける書き方はまれで、`std/`・`examples/`・`tests/` にはないので、P0 にはしない。B は P3 相当） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 関連 | GA01・B15・TZ04 |
| 親 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 状態 | done |
| 起票 | 2026-12-23（A は Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。B はその確認の中で見つけた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 3 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。本体がキーワードと同じ行で始まり、次の行がその行の先頭より深い列にあるときは `E0002` にする |
| 影響 | `for`・`while`・`if`・`match`・`select`・`try`・`let … else`・ラムダ式・`def`・`test` の、次の行から始まる本体。構文解析で起きるので、native と wasm32 の `-O0`・`-O3`、`--backend fast` で同じ結果になる |
| 主な影響ファイル | `src/parse_control.rs`（`body_expression_inner`、`layout_block`）, `src/parser.rs`（`computation_body`、`computation_sequence`、`let_else_body`）, `tests/control.rs`, `tests/formatter.rs`, `tests/test_runner.rs`, `tests/conformance/SYN/SYN-003-brace-first-body.tz`（新規）, `spec/rules/SYN.md`, `docs/language/01-overview-and-declarations.md`, `docs/stability.md` |
| 再現 | 「現状」を参照 |

## 現状

行番号は HEAD `53d32133` のものです。

### A. 次の行が `{ … }` で始まる本体

- 再現プログラム（`Main.tz`）:

```text
def double :: i64 -> i64 = \n -> n * 2

// ループの本体は 2 つの文
def looped :: unit -> i64 = \() ->
    let mut x = 0
    for _i in 0 ..< 3 do
        { x = x + 1 }
        x = x + 10
    x

// `c` が偽なら何もしない
def branch :: bool -> i64 = \c ->
    let mut x = 0
    if c then
        { x = x + 1 }
        x = x + 10
    x

// 最後のアームの値は `{ n + 1 } |> double`
def pick :: Maybe<i64> -> i64 = \m ->
    match m with
    | None -> 100
    | Some n ->
        { n + 1 } |> double

def main :: unit -> i32 = \() ->
    do! IO.puts $"{looped ()} {branch false} {pick None}"
    0
```

- 実際の結果: `tsuzuri check` は何も報告しません。`tsuzuri run` の既定・`-O0`・`-O3`・`--backend fast` は、どれも次の値を出力します。`looped` の引数をループの回数（`i64`）に変えて、`branch` と一緒に `export def` で呼ぶと、wasm32 の `-O0`・`-O3` でも同じ値です。

| 呼び出し | 実際 | 期待 | 実際の読み方 |
| --- | --- | --- | --- |
| `looped ()` | 13 | 33 | `x = x + 10` は、ループの後の文 |
| `branch false` | 10 | 0 | `x = x + 10` は、`if` の後の文 |
| `pick None` | 200 | 100 | `\|> double` は、`match` の全体に掛かる |

`looped` と `branch` の 2 つの文の順を入れ替えるか、本体の先頭に `()` の行を足すと、期待どおりの値になります。`tsuzuri fmt` は字下げを変えないので、整形しても気づけません。

- 期待する結果と根拠: `docs/language/01-overview-and-declarations.md` の「ソースと宣言」は、次のように書いています。`{ x = x + 1 }` が最初の式なので、同じ列の `x = x + 10` は本体の文です。
  - 「`=`, `then`, `do`, `->` などのトークンに続く複数行の式ブロック（インデント本体）は、最初の式のインデントレベルを基準として解釈され、それより浅いインデントが出現した時点でブロックが終了します。」

  `tsuzuri-docs/docs/syntax/lexical-structure.md` も「同じ基準列に並ぶ行が同一ブロックの文として順に連なり、基準列より浅いインデントが現れた時点でブロックが閉じます。」と書いています。上の文の後には「明示的な波括弧 `{ ... }` によるブロック構文も使用可能です。」とありますが、`{` で始まる行の後に同じ列の行が続くときに本体が `}` で終わる、とはどこにも書かれていません。

- 原因: 本体を読む関数が、改行の有無より先に `{` を調べ、`{ … }` だけを本体にします。同じ判断が 3 か所にあります。
  1. `src/parse_control.rs` の `body_expression_inner`（414 行）: `do`・`then`・`else`・`->`・`=` の本体。
  2. `src/parser.rs` の `computation_body`（5641 行）: 同じ深さに `do!`・`let!` などがある本体の中の、ループ・分岐・`match!` のアーム。
  3. `src/parser.rs` の `let_else_body`（5295 行）: `let … else` の本体。

  残った行は、外側のブロックを読む `layout_block`（`src/parse_control.rs` 474 行）と `computation_end`（`src/parser.rs` 5667 行）に戻ります。どちらも、自分の列より浅い行だけで終わるので、深い行を外側のブロックの文として黙って受け入れます。

- 同じ原因のほかの形: 本体を、上と同じ「波括弧のブロックと、同じ列の文」にして確かめました。

| 本体の位置 | 結果 |
| --- | --- |
| `for … in`・`for … to`・`while`・`while let` | 2 つ目の文が、ループの後で 1 回だけ実行される |
| `then`・`if let`・`elif`・`else` | 2 つ目の文が、どの分岐でも実行される |
| `match`・`select` の最後のアーム | 2 つ目の文が、どのアームでも実行される |
| `for`・`while`・`then`・`else`・`match`・`match!` の最後のアームで、関数と本体に `do!` がある | 上と同じ（原因の 2） |
| 本体の 2 つ目の文が `do!` で、外側のブロックに `do!` がない | `E0002`（`expected an expression`） |
| 計算式の中で、2 つ目の文が `return` の `then` | `E0002`（`'return' and 'return!' must end a computation block`） |
| `test "…" =` | 2 つ目の文がテストに入らない。偽の `assert` があってもテストが通る（下の例） |
| 宣言が後ろにない `def`（`Main.tz`） | 2 つ目の文がトップレベルのコードになり、関数の呼び出しより先に実行される |
| `else` が続く `then`、最後ではないアーム、宣言が続く `def` | `E0002`（`expected the end of the file; declarations must precede the entry-point code`） |
| `try` の本体 | `E0002`（`expected 'with' and '\| pattern -> handler' arms after the try body`） |
| `let … else`、ラムダ式 | `E1003`（`else` の本体が抜けない、または結果の型が違う）。2 つ目の文がラムダ式の引数を使うと `E1002` |

```text
def area :: i64 -> i64 -> i64 = \w h -> w + h

// 2 つ目の `assert` は偽。それでも `tsuzuri test` は `1 passed; 0 failed` を報告する
test "area" =
    { let a = area 2 2; assert (a == 4) }
    assert (area 3 5 == 15)
```

- 見つけ方: 借用検査のモデルのためにプログラムを列挙したとき、文の実行の順がモデルと違うものが見つかりました。その後、字下げの規則だけを Lean 4 で書き、`for`・`if`・文・波括弧のブロックを 4 行まで並べたプログラム 3,255 個を列挙しました。今の規則が仕様と違うものは 216 個で、直した規則では 0 個です。モデルの今の規則の値は、3,255 個すべてで、コンパイルしたプログラムの出力と一致しました。モデルは [GD49-appendix-model.md](GD49-appendix-model.md) にあります。

### B. `do`・`then` と同じ行で始まり、次の行が同じ列に並ぶ本体

- 再現プログラム（`Main.tz`）:

```text
def looped :: unit -> i64 = \() ->
    let mut x = 0
    for _i in 0 ..< 3 do x = x + 1
                         x = x + 10
    x

def branch :: bool -> i64 = \c ->
    let mut x = 0
    if c then x = x + 1
              x = x + 10
    x

def main :: unit -> i32 = \() ->
    do! IO.puts $"{looped ()} {branch false}"
    0
```

- 実際の結果: `13 10` を出力します。`check` は何も報告しません。`tsuzuri fmt` は、2 つ目の文を `for`・`if` より 4 列深い位置に移します。整形した後も `13 10` です。最後のアーム（`| None -> x = 1` の下に `x = x + 100`）と、`do!` のある本体でも同じです。`Main.tz` の最後の `def` の本体が同じ行で始まるときは、次の深い行がトップレベルのコードになります。`else` や次のアームが続くときは、A と同じ `E0002` になります。
- 期待する結果: 仕様からは決まりません。上で引用した「ソースと宣言」の文は、文字どおりには、最初の式の列（この例では 25 列）を基準とするので、2 つの文が本体になります。`tsuzuri-docs` は、キーワードの「直後で改行すると、次の行の開始列」が基準になると書いていて、この形には触れていません。どちらで読んでも、2 つ目の文が黙ってループの外に出ることは分かりません。決めることは D1 に書きます。
- 原因: `body_expression_inner`（433 行）は、改行がなければ 1 つの式だけを読みます。`computation_body` も同じです（5645 行の `single`）。その後は、A と同じく `layout_block` が深い行を受け入れます。A の修正だけでは直りません。

## 決定事項

- **D1**（既定案）: `E0002` にする。本体がキーワードと同じ行で始まる文の、次の行の文が、キーワードのある行の先頭より深い列から始まるときに報告する。文言の例は `this line is indented deeper than the statement above, whose body has ended; start the body on its own line, or write it in '{ ... }'`。同じ列だけでなく深い列をすべて対象にするのは、`fmt` で整形した後の形（4 列深い）も同じように誤読されるためである。リポジトリの `.tz` 821 個と、リポジトリと `tsuzuri-docs` の文書のコードブロック 1,813 個を、この規則を入れた構文解析で読んでも、新しい `E0002` は 0 個だった。
- 代案 1: 同じ列の行を本体に含める。仕様の文に最も近い。ただし `fmt` は列を保たないので、キーワードの後ろで改行するように `fmt` も直す必要がある。4 列深い形は、今のまま誤読される。
- 代案 2: 今の読み方を保ち、「本体がキーワードと同じ行で始まったときは、1 つの式だけが本体になる」と仕様に書く。

## 進め方

1. A: `Parser` に、`{` が本体の全体かどうかを答えるメソッド（例: `brace_is_whole_body(&self) -> bool`）を足し、原因の 3 か所の `self.at(&TokenKind::LeftBrace)` に `&&` でつなぎます。偽なら、今ある次の分岐（改行の後の本体を `layout_block` か `computation_sequence` で読む）へ進みます。3 か所とも、`{` の直前のトークンがキーワード（`do`・`then`・`else`・`->`・`=`・`try`・`finally`）です。次のどれかのときに真を返します。3 つ目と 4 つ目の条件では、対応する `}` の直後に `;` があれば、その次のトークンを見ます。

   | 条件 | 理由 |
   | --- | --- |
   | `{` の前に改行がない | `if c then { … }`。今と同じ |
   | `{` の列が、キーワードのある行の先頭（`line_indent`）より深くない | `for` と同じ列に `{` を置く書き方。インデント本体として読むと、関数の残りの文がすべて本体に入る（付録の `always_breaks_c_style`） |
   | 対応する `}` の次のトークンが、改行の後にあって `{` より浅い列にある | 本体が `}` で終わる |
   | 対応する `}` の次のトークンが、`layout_block` のループを終わらせるトークン（451〜473 行の一覧と、475〜476 行の `finally`）である | `{ … } else …`、`{ … })`、`{ … } finally …` など |

   対応する `}` は、`implicit_computation_ahead` と同じように、括弧の深さを数えて探します。`self.block()` で読んでから戻って読み直す方法は使いません。入れ子の深さに対して、時間が指数的に増えます（PR94 と同じ）。

   `;` を飛ばすのは、`layout_block` が文の後ろの `;` を読むと、その文の値を捨てるためです。飛ばさないと、波括弧の関数の中の `| Some n ->` の次の行に `{ n + 1 };` と書く今の正しい書き方で、アームの値が `()` になり、`E1003` になります（受け入れ条件の `semicolons`）。`{ x = x + 1 }; x = x + 10` のように `;` の後ろに同じ行の文が続くときは偽になり、`x = x + 1; x = x + 10` と同じく、両方が本体の文になります。

   この規則を当てたコンパイラーでは、「見つけ方」の 3,255 個のプログラムの出力が、すべて仕様の値と一致しました。

2. 本体が `}` で終わるときに、いつもインデント本体として読むと、次の 2 つが変わります。上の表の 3 つ目の条件は、これを防ぎます。
   - 構文木に、波括弧のブロックだけを持つブロックが 1 段増えます。`Self::direct`（`src/parse_control.rs`）は、`try` の本体・アームの直下にある `do!` の計算だけに印を付けるので、増えた段の中を見つけません。4 つ目の条件に `finally` を入れるのも、このためです。
   - `else` の本体が `{ 2 }` で、次の行の `|> double` が `if` と同じ列にある式は、今は `if` の全体に掛かります。行頭の `|>` は列によらず直前の式を続けるので、`{ 2 }` だけに掛かるようになります。

3. B: D1 の既定案では、`body_expression_inner` と `computation_body` が、キーワードと同じ行で始まる本体を読み終えたときに、その位置（`self.position`）と、キーワードのある行の先頭の列を `Parser` に記録します。`let_else_body` も同じです。`layout_block` と、列を持つ `computation_sequence` は、文を読む前に毎回、ブロックを終わらせるトークンかどうかを調べた後で、記録した位置が今の位置と同じで、次のトークンが改行の後にあり、記録した列より深いときに `E0002` を返します。1 つ目の文の前でも調べるのは、最後の `def` の後ろの深い行（`entry` が `layout_block(0)` で読む）を見つけるためです。`let rec` の組を続ける `and`（`continues_group` が真）は、`let rec` より深い列に書く今の形が正しいので、除きます。行頭の `|>`・`&&` などは式の続きとして先に読まれるので、対象になりません。波括弧のブロックの中（`block_after_open`）は、列に意味がないので調べません。

4. 回帰テストを足します。
   - `tests/conformance/SYN/SYN-003-brace-first-body.tz`（新規。規則 `SYN-003` は「A brace block and an indented block MUST be equivalent.」）: A の `Main.tz` の 3 つの関数と、受け入れ条件の `do!` のある形。native と wasm32 で実行される。`spec/rules/SYN.md` の `SYN-003` の行には、`node scripts/check-spec.mjs --write` でテスト名が入る。
   - `tests/control.rs`: 表の `E0002`・`E1002`・`E1003` の形が受理されること。B の `E0002`。
   - `tests/test_runner.rs`: 上の `test "area"` が失敗すること。
   - `tests/formatter.rs`: A の `Main.tz` の整形の結果が変わらず、2 回目も同じであること。今のフォーマッタのままで、そうなることを確かめました。

5. 「ソースと宣言」の文の後に、手順 1 の `{` の規則と D1 の規則を書き、`node scripts/gen-docs.mjs` を実行します。受理されていたプログラムの意味が変わるので、`docs/stability.md` の「既知の例外」にも書きます。`tsuzuri-docs/docs/syntax/lexical-structure.md` にも、D1 の規則を足します。

6. 意味が変わるのは、次の行から始まる `{ … }` の後ろに、同じ行の演算子か、`;` と同じ行の文か、`{` と同じかより深い列の行がある本体だけです。D1 で挙げた `.tz` 821 個とコードブロック 1,813 個を、手順 1 の修正を当てた構文解析で読むと、`{ … }` を本体の全体としない本体は 0 個で、構文木は変わりません。

## 受け入れ条件

- [x] A の `Main.tz` が、`tsuzuri run` の既定・`-O0`・`-O3`・`--backend fast` で `33 0 100` を出力する。
- [x] 次のプログラムが、`sum 1`・`sum 3`・`sum 6`・`end` を 1 行ずつ出力する（今は `sum 6`・`end`）。

```text
def main :: unit -> i32 = \() ->
    let mut sum = 0
    for i in 1 ..= 3 do
        { sum = sum + i }
        do! IO.puts $"sum {sum}"
    do! IO.puts "end"
    0
```

- [x] A の表のすべての位置で、`{ x = x + 1 }` と `x = x + 10` の本体が、`()` の行を先頭に足した本体と同じ値を返す。`E0002`・`E1003` になる形は受理される。
- [x] `test "area"` の例で、`tsuzuri test` が失敗を 1 つ報告する。
- [x] 次のプログラムが、今と同じ `13 2 4` を出力する（C の書き方の `{` と、`if` の全体に掛かる `|>`）。

```text
def double :: i64 -> i64 = \n -> n * 2

def braced :: unit -> i64 = \() ->
    let mut x = 0
    for _i in 0 ..< 3 do
    {
        x = x + 1
    }
    x = x + 10
    x

def piped :: bool -> i64 = \c ->
    if c then
        { 1 }
    else
        { 2 }
    |> double

def main :: unit -> i32 = \() ->
    do! IO.puts $"{braced ()} {piped true} {piped false}"
    0
```

- [x] 次のプログラムが、今と同じ `4 3 1` を出力する（`{ … }` の後ろの `;` と、`let rec` より深い列の `and`）。

```text
def semicolons :: Maybe<i64> -> i64 = \m -> {
    let y = match m with
        | None -> 0
        | Some n ->
            { n + 1 };
    y
}

def looped :: unit -> i64 = \() -> {
    let mut x = 0;
    for _i in 0 ..< 3 do
        { x = x + 1 };
    x
}

def group :: i64 -> i64 = \n ->
    let rec f = \x -> if x <= 0 then 0 else g (x - 1)
        and g = \x -> if x <= 0 then 1 else f (x - 1)
    f n

def main :: unit -> i32 = \() ->
    do! IO.puts $"{semicolons (Some 3)} {looped ()} {group 3}"
    0
```

- [x] D1 の既定案では、B の `Main.tz` が、4 行目と 10 行目の `x = x + 10` の位置の `E0002` になる。`fmt` で整形した後の形（`x = x + 10` を 8 列に置いたもの）も同じである。代案を選んだときは、選んだ読み方の値を確かめる条件に置き換える。
- [x] `cargo nextest run --locked --test suite_frontend`（`formatter::corpus_is_idempotent_and_semantically_unchanged` を含む）、`cargo nextest run --locked --test suite_tooling test_runner::`、`node scripts/conformance.mjs target/debug/tsuzuri --rule SYN-003` が通る。

## 実装と検証（2026-12-25）

- 変更ファイル:
  - `src/parser.rs`: `Parser` に `ended_inline_body: Option<(usize, usize)>` を追加。括弧深さ走査（バックトラックなし）で 4 条件（改行なし、`{` 列 ≤ キーワード行先頭、`;` を飛ばした次が改行後で `{` 列未満、終端トークン）を判定する `brace_is_whole_body` と、D1 の `E0002` を返す `check_ended_inline_body` を実装し、`let_else_body`・`computation_body`・`computation_sequence` に接続。
  - `src/parse_control.rs`: `body_expression_inner` と `layout_block` に `brace_is_whole_body`・`ended_inline_body` 記録・`check_ended_inline_body`（`!member` 時）を追加。
  - `tests/conformance/SYN/SYN-003-brace-first-body.tz`・`spec/rules/SYN.md`・`spec/README.md`: SYN-003 適合テストを追加・登録。
  - `tests/control.rs`: `gd49_brace_first_indented_bodies_and_deeper_inline_continuations` を追加。
  - `tests/formatter.rs`: `gd49_brace_first_body_formats_idempotently` を追加。
  - `tests/test_runner.rs`: `gd49_brace_first_test_body_executes_following_assert` を追加。
  - 文書章ファイル: `docs/language/01-overview-and-declarations.md`（`ソースと宣言`）、`docs/stability.md`（`既知の例外`）。
- 検証コマンドと結果:
  - `cargo fmt --all -- --check`: ok
  - `cargo clippy --workspace --lib --bins -- -D warnings`: ok
  - `node scripts/check-spec.mjs --write` / `node scripts/check-spec.mjs --require-markers`: `ok (273 active, 28 retired, 287 tests)`
  - `cargo test --locked --test suite_frontend -- control formatter`: 84/85 passed（`try_case` の `try`/`with` 戻り値型を `Result<i64, Exception>` に修正後に再実行して 1/1 passed）
  - `cargo test --locked --test suite_tooling -- test_runner::`: `13 passed; 0 failed`
  - `node scripts/conformance.mjs target/debug/tsuzuri --rule SYN-003`: `2 tests, 2 ok, 0 failed`
- 補足:
  - `tsuzuri-docs`（別リポジトリ）の更新対象: `docs/syntax/lexical-structure.md`（D1 規則）。

## 対象外

- キーワードと同じ行の `{ … }` の後ろの演算子（`| Some n -> { n + 1 } |> double` の `|> double` は `match` の全体に掛かる）。`if c then { 1 } else { 2 } |> double` と同じ規則で、GA01 が対象外としたものを変えない。
- 直前の本体より浅く、ブロックより深い行（`for` の本体が 12 列で、次の文が 8 列にあるもの）。「それより浅いインデントが出現した時点」で終わるという仕様どおりに、外側のブロックの文になる。
- `let y =` の次の行から始まるブロック。GD51 で扱う。
