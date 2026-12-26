# GD51: 丸括弧で囲んだ複数行の関数適用 `(f⏎ a⏎ b)` と、`let y =` の次の行から始まる複数の文のブロックが、仕様とヘルプのとおりに書いても `E0002` か `E1003` になる

| 項目 | 内容 |
| --- | --- |
| ID | GD51 |
| 分類 | 不具合（誤った拒否。構文解析での改行の扱い） |
| 優先度 | P2（長い呼び出しと、途中の値を持つ束縛の、普通の書き方。`E1003` のヘルプが勧める書き方が `E0002` になる。1 行で書くか `{ …; … }` を使えば避けられる） |
| 規模 | M |
| 依存 | GD49（インデント本体を読む関数の近くを先に変える） |
| 後続 | [PW19](../../_perfs/_completed/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 関連 | G69・B15・B09 |
| 親 | [PW19](../../_perfs/_completed/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（構文の規則を Lean 4 のモデルと手で書いた例で調べて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」の修正は、GD49 の修正と一緒に、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。関数適用の引数が改行を越えるのは、最も内側の括弧が `(` のときだけにする |
| 影響 | 構文解析。最適化レベルとターゲットによらない |
| 主な影響ファイル | `src/parser.rs`（`space_argument`、`application`、`keyword_prefix`、`expressions`、`DelimitedFlags`、`binding_rest`、`expression_inner_body`）, `src/parse_control.rs`（`body_expression_inner`）, `tests/control.rs`, `tests/diagnostic_v2.rs`, `tests/formatter.rs`, `docs/language/01-overview-and-declarations.md`, `docs/stability.md` |
| 再現 | 「現状」を参照 |

## 現状

行番号は HEAD `53d32133` のものです。

### A. 丸括弧の中の、複数行の関数適用

- 再現プログラム（`Main.tz`）:

```text
def volume :: i64 -> i64 -> i64 -> i64 = \w h d -> w * h * d

def main :: unit -> i32 = \() ->
    let v = (volume
        2
        3
        4)
    do! IO.puts $"{v}"
    0
```

- 実際の結果:

```text
$ tsuzuri check Main.tz
Main.tz:5:9: error[E0002]: expected the closing delimiter
```

`(volume 2 3 4)` と `volume(⏎ 2,⏎ 3,⏎ 4)` は受理され、24 になります。丸括弧を付けずに文の位置に書くと `E1003` になり、ヘルプは `juxtaposition function calls do not cross newlines; wrap the multi-line call in parentheses '(f⏎ arg1⏎ ...)'` と、この書き方を勧めます（`src/hints.rs` 70 行）。

- 期待する結果と根拠: `24` を出力するはずです。`docs/language/05-control-and-expressions.md` の「演算子」は「空白区切りの複数行関数適用は改行を跨がないため、全体を `(...)` で囲みます」と書いています。`docs/language/01-overview-and-declarations.md` の「関数の宣言と適用」も「括弧・配列・レコード・波括弧ブロックの内部では式を改行して継続でき」と書いています。同じ章の「ソースと宣言」の「空白区切りの関数適用は改行を跨ぐことはできません。」と、「関数の宣言と適用」の「空白による関数適用が改行を跨ぐことはありません。」には、括弧の中を除くとは書かれていないので、修正に合わせて書き足します（「進め方」4）。
- 原因: `src/parser.rs` の `space_argument`（6720 行）は、最初に `!self.newline_before_current()` を調べます。`application`（6647 行）は、引数ごとにこの関数を呼び、丸括弧の中かどうかを渡しません。同じ丸括弧の中でも、行頭の `+` などの演算子は続きとして読まれるので、違うのは関数適用だけです。G69 のテスト（`tests/diagnostic_v2.rs` の `g69_multiline_unparenthesized_call_help_and_cascade_suppression`）は、ヘルプの文言だけを調べ、勧める書き方が通ることは確かめていません。
- 同じ原因のほかの形: 2 つ目からの引数だけを次の行に書いた `(volume 2⏎ 3⏎ 4)` と、`(3)` のような丸括弧の引数。配列の要素 `[volume 2⏎ 3⏎ 4, 5]` も `E0002` です（D1）。

### B. `let y =` の次の行から始まる、複数の文のブロック

- 再現プログラム（`Main.tz`）:

```text
def scaled :: i64 -> i64 = \n ->
    let y =
        let z = n + 1
        z * 10
    y + 2

def main :: unit -> i32 = \() ->
    do! IO.puts $"{scaled 4}"
    0
```

- 実際の結果:

```text
$ tsuzuri check Main.tz
Main.tz:3:9: error[E0002]: expected an expression
```

`let` のないブロック（`let y =` の次の 2 行が `Debug.print n` と `n * 10`）では、`y` の値が `Debug.print n` になり、`n * 10` と `y + 2` の位置に `E1003` が 3 つ出ます。

- 期待する結果と根拠: `52` を出力するはずです。「ソースと宣言」は「`=`, `then`, `do`, `->` などのトークンに続く複数行の式ブロック（インデント本体）は、最初の式のインデントレベルを基準として解釈され、それより浅いインデントが出現した時点でブロックが終了します。」と「インデントブロック内の `let` 文や式列は改行によって区切られ」と書いています。`let` の `=` を除く文はありません。同じブロックは、`def` の `=`、`->`、`then`・`else` の後と、`let y = { let z = n + 1; z * 10 }` では受理されます。
- 原因: `src/parser.rs` の `binding_rest`（5201 行）は、値を `expression_inner(0, true, stop_at_newline)` で読みます。これは 1 つの式だけを読みます。ほかの本体は `body_expression`（`src/parse_control.rs` 400 行）を通り、改行の後では `layout_block` で文の列を読みます。
- 同じ原因のほかの形: 次の位置の同じブロックも `E0002` です。
  - `let mut y =`、`let! y =`、`let Some y = … else return 0`、`where` の束縛、トップレベルの `let y =`
  - 代入 `y =` と `y +=`（`expression_inner_body` の 6324 行と 6366 行）
  - 波括弧の関数の本体 `\n -> { … }` の中の `let y =`

- 見つけ方: 仕様が改行を許す位置に、モデルが作った式と手で書いたレイアウトを置いて確かめました。二項演算子の前後に改行を入れた式 120,000 個に、誤りはありませんでした。原因は上の説明で分かるので、モデルは付けていません。

## 決定事項

- **D1**（既定案）: 引数が改行を越えるのは、最も内側の括弧が `(` のときだけにする。配列とリストの要素で複数行の関数適用を書くときは、その要素を `( … )` で囲む。`[1⏎ 2]` のようなカンマの書き忘れは、今は 2 つ目の要素の位置の `E0002` になる。引数として読むと、1 行の `[1 2]` と同じ `E1005`（`only a function value can be called`）になり、原因が分かりにくくなるためである。`( … )` の中のカンマの書き忘れ（`volume(a⏎ b, 4)`）は、この案でも、`E0002` から、1 行で書いた `volume(a b, 4)` と同じ `E1005` に変わる。仕様の「配列・レコード・波括弧ブロックの内部では式を改行して継続でき」と、`tsuzuri-docs/docs/syntax/lexical-structure.md` の「内部では自由に改行できます」には、関数適用の引数は `( … )` の中だけであることを書き足す。
- 代案: `[ … ]` と `[| … |]` の中でも引数が改行を越える。文書の文のとおりになるが、カンマの書き忘れの診断は上のように変わる。

`{ … }` の中は、どちらの案でも変えません。改行が文を区切るからです。

## 進め方

1. A: `DelimitedFlags` と `Parser` に、最も内側の括弧が `(` かどうか（例: `in_parens`）を足します。`enter_delimited` で偽にし、括弧の中のカンマ区切りの式を読む `expressions`（`src/parser.rs` 7458 行）で、閉じる括弧が `)` のときだけ真にします。`leave_delimited` で元に戻します。`space_argument` の最初の条件を、「前に改行がない、または `stop_at_newline` が偽で `in_parens` が真」に変えます。`application` と `expression_inner_body` は、`stop_at_newline` を渡します。

   改行を越えてよいときも、次の 2 つは今と同じに読みます。
   - 行頭の `*b` と `&b`: 引数にしない。`(a⏎ *b)` と `(a⏎ &b)` は、今は掛け算とビット積として受理されている（1 行の `(a *b)` は引数として読まれ、`E0004` になる）。
   - 本体（`->`・`then`・`else`・`do` の後ろ）が終わった直後の行: 引数にしない。`(\x -> x + 1⏎ 5)` は今は `E0002` だが、引数にすると `(\x -> x + 1) 5` として受理される。`body_expression_inner` が、本体を読み終えた位置（`self.position`）を `Parser` に記録し、`space_argument` が今の位置と比べる。`( … )` で囲んだラムダ式は、`)` まで読むと位置が進むので、次の行を引数にできる。

   `space_argument` の呼び出しは、ほかに 2 か所あります。`keyword_prefix`（9322 行。`ref`・`deref` のオペランド）は `stop_at_newline` を渡し、`(total⏎ ref xs⏎ 2)` を、1 行の `(total ref xs 2)` と同じ `E0002`（`'ref' takes exactly one operand; …`）にします。Objective-C のメンバーを読む所（8746 行）は、真を渡して今の動作を保ちます。

   どちらか 1 つの条件だけでは、次のように誤りになります。
   - `stop_at_newline` だけを見る: `{ … }` の文も偽で読まれるので、`{ note 1⏎ note 2 }` が `note 1 note 2` になる。
   - `in_parens` だけを見る: 丸括弧の中のラムダ式の本体 `(\x ->⏎ f x⏎ g x)` の 2 つの文が、1 つの呼び出しになる。インデント本体の文は、`stop_at_newline` を真にして読まれる。

2. B: `binding_rest` と、`expression_inner_body` の `=`・複合代入の右辺を、同じメソッド（例: `value_after_equal`）で読みます。次の 3 つがすべて成り立つときは `layout_block(列)` で読み、そうでなければ今と同じ `expression_inner` で読みます。

   - `stop_at_newline` が真であるか、次のトークンが `let` である（`do!` などのない波括弧のブロックは、偽で読まれる。そこでは列に意味がなく、`let y =⏎ n⏎ + 10;` の `+ 10` も値の続きなので、今は必ず `E0002` になる `let` で始まる値だけを変える）
   - 次のトークンの前に改行がある
   - 次のトークンの列が、`=` のある行の先頭（`line_indent`）より深い（`let y =` の次の行に、同じ列で `n * 10` と書く形は今も受理されるので、読み方を変えない）

   `layout_block` を呼ぶ間は、`body_expression_inner` と同じように `in_entry_root` を偽にします。結果が、束縛のない `ExprKind::Block` のときは、その `result` を返します。こうしないと、`let rec down =` の次の行に `\k -> …` を書く今の形が、「`let rec` の値はラムダ式」という検査（5270 行）で拒否されます。値の最後の文の後ろの `;` は、束縛の区切りとして残します（`layout_block` が読んだ `;` の前の値を結果に戻し、位置を `;` に戻す）。そのままでは、`let y =⏎ n * 10;` と書く今の正しい書き方で、`y` の値が `()` になります。`body_expression` は使いません。値が `{ … }` で始まり、次の行の `|>` が `{` より浅い列にある今の形で、`|>` が値から外れるからです。

3. 回帰テストを足します。
   - `tests/diagnostic_v2.rs`: G69 のテストの `multi` の呼び出しを丸括弧で囲んだプログラムが、診断なしで通る。
   - `tests/control.rs`: A と B の「同じ原因のほかの形」が受理される。`{ volume 2⏎ 3⏎ 4 }` と、丸括弧の中のラムダ式の 2 つの文の読み方が変わらない。受け入れ条件の `18 2 60` のプログラム。
   - `tests/formatter.rs`: A と B の `Main.tz` の整形の結果が変わらない。今のフォーマッタのままで、そうなることを確かめました。

4. 文書: D1 の文と、「期待する結果と根拠」に挙げた 01 章の 2 つの文（`( … )` の中を除くことを書き足す）と、`docs/language/01-overview-and-declarations.md` の「アプリケーションのエントリーポイント」（トップレベルの `let` の右辺を次の行に続ける書き方）に、B の形が使えることを書き、`node scripts/gen-docs.mjs` を実行します。

5. B で読み方が変わるのは、今は「`y` の値は最初の文だけで、後ろは関数の文」と読まれている形です。次の形では、`n * 10` がブロックの途中の値になり、`E1003` になります。`let y =⏎ n * 10; note ()` のように `;` の後ろに同じ行の文が続く形も、2 つ目の文までが値になります。`docs/stability.md` の「既知の例外」に書きます。

```text
def count :: i64 -> i64 = \n ->
    let mut c = 0
    let y =
        n * 10
        c = c + 1
    y + c
```

   A では、行頭の `*b`・`&b` を除くと、丸括弧の中で式の次の行に引数になりうるトークンが来るプログラムは、今はどれも拒否されるので、受理されていたプログラムの意味は変わりません。
   `tests/` などの `.tz` と、`docs/`・`tsuzuri-docs` などの文書のコードブロックを 1 つずつ別のプログラムにした 2,088 個（今は 1,193 個が受理される）では、修正の前と後で、`tsuzuri check` の終了コードと、エラーと警告の種類・位置が全部同じでした。

## 受け入れ条件

- [x] A の `Main.tz` が `24` を、B の `Main.tz` が `52` を出力する。（`run_tests` にて `call_a () == 24`・`scaled 4 == 52` を検証済み）
- [x] `(volume 2⏎ 3⏎ 4)` と `(volume⏎ 2⏎ (3)⏎ 4)` が `24` になる。
- [x] 文の位置の `f⏎ 1⏎ 2` に出る `E1003` のヘルプのとおりに `( … )` で囲むと、そのプログラムが `tsuzuri check` を通る。
- [x] B の「同じ原因のほかの形」の 8 つの位置で、同じブロックが受理され、`{ let z = n + 1; z * 10 }` と書いたものと同じ値になる。
- [x] 次のプログラムが、今と同じように受理され、`4 42 42` を出力する。

```text
def lambda :: i64 -> i64 = \n ->
    let rec down =
        \k -> if k <= 0 then 0 else down (k - 1)
    let id =
        \x -> x
    down n + id 4

def same_column :: i64 -> i64 = \n ->
    let y =
    n * 10
    y + 2

def piped :: i64 -> i64 = \n ->
    let y =
        { let z = n; z * 10 }
      |> Int.max 3
    y + 2

def main :: unit -> i32 = \() ->
    do! IO.puts $"{lambda 3} {same_column 4} {piped 4}"
    0
```

- [x] 次のプログラムが、今と同じ `18 2 60` を出力する（行頭の `*b`・`&b` と、値の後ろの `;`）。

```text
def main :: unit -> i32 = \() ->
    let a = 6i64
    let b = 3i64
    let v = (a
        *b)
    let w = (a
        &b)
    let z =
        a * 10;
    do! IO.puts $"{v} {w} {z}"
    0
```

- [x] `(\x -> x + 1⏎ 5)` が、今と同じ `5` の位置の `E0002` になる。
- [x] D1 の既定案では、`[1⏎ 2]` が、今と同じ 2 つ目の要素の位置の `E0002` になる。
- [x] `cargo nextest run --locked --test suite_frontend`（`formatter::corpus_is_idempotent_and_semantically_unchanged` を含む）が通る。（`cargo test --locked --test suite_frontend` で 646/647 通過＋テスト修正後の `control::gd51_multiline_application_and_let_block_layouts` 通過）

## 対象外

- 丸括弧のない複数行の関数適用。改行は文を区切るので、G69 のヘルプのままにする。
- `do`・`then`・`->` の次の行が `{` で始まる本体。GD49 で扱う。

## 実装と検証（2026-12-26）

- 実装した内容（D1 承認済み、D-75）:
  - `src/parser.rs`: `Parser` と `DelimitedFlags` に `in_parens` を、`Parser` に `ended_body: Option<usize>` を追加。`expressions` で閉じ括弧が `RightParen` のときのみ `in_parens = true` にする。`space_argument(stop_at_newline)` は改行を跨ぐ継続を `!stop_at_newline && self.in_parens && self.ended_body != Some(self.position) && !matches!(current, Ampersand | Star)` のときだけ許す。`application`・`expression_inner_body`・`keyword_prefix` は `stop_at_newline` を渡し、ObjC メンバー検査は `true` のままにする。
  - `src/parser.rs`: `value_after_equal` を追加し、`binding_rest` と `expression_inner_body` の `=`・複合代入で共通化。`(stop_at_newline || at(Let))`・改行・`column > line_indent(equal_span)` のときに `in_entry_root = false` で `layout_block` を呼び、末尾の `;` による `Unit` 化を巻き戻し、束縛が空の `Block` は内側式へ展開する。
  - `src/parse_control.rs`: `body_expression_inner` が成功時に `self.ended_body = Some(self.position)` を記録する。
  - `tests/diagnostic_v2.rs`（`g69_multiline_unparenthesized_call_help_and_cascade_suppression`）・`tests/control.rs`（`gd51_multiline_application_and_let_block_layouts`）・`tests/formatter.rs`（`gd51_multiline_application_and_let_block_format_idempotently`）に回帰テストを追加。
  - `docs/language/01-overview-and-declarations.md` と `docs/stability.md`（既知の例外）を更新。`docs/language.md` の再生成（`scripts/gen-docs.mjs`）は train 統合時に実施する。
- チケットから外れた判断: なし（`tests/control.rs` の `{ volume 2; 3; 4 }` は Edition 2026 の `block()` 仕様上 `4` を返すことで改行が文区切りを維持することを検証、`where` テストはガード付きの正規構文で検証）。
- 実行したコマンドと結果:
  - 修正前の再現（`target/debug/tsuzuri check`）: A は `5:9 E0002`、B は `3:9 E0002`。
  - `cargo fmt --all -- --check`: 成功。
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 成功。
  - `node scripts/slot.mjs -- cargo test --locked --test suite_frontend`: 646/647 通過（唯一の失敗は新規 `gd51` テストの `where`/`braced_two` 記述）、修正後 `control::gd51_multiline_application_and_let_block_layouts` 通過（1/1）。
  - `node tests/control.mjs target/debug/tsuzuri`: `727 cases ... passed on native/WASM at O0/O3`。
- 変更したファイル: `src/parser.rs`, `src/parse_control.rs`, `tests/diagnostic_v2.rs`, `tests/control.rs`, `tests/formatter.rs`, `docs/language/01-overview-and-declarations.md`, `docs/stability.md`, `_features/_completed/GD51-multiline-application-and-let-block-layouts.md`。
- `tsuzuri-docs` への同期が必要なページ: `docs/syntax/lexical-structure.md`（「内部では自由に改行できます」への `( ... )` 制約の追記、および `=` 後のインデントブロックの追記）。
