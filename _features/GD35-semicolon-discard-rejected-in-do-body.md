# GD35: 本体に `do!` か `do` の文が 1 つでもあると、値を捨てる文 `x + 10;` が `E1003` で拒否される

| 項目 | 内容 |
| --- | --- |
| ID | GD35 |
| 分類 | 不具合（仕様が受理を約束するプログラムの拒否） |
| 優先度 | P3（コンパイル時の拒否だけで、診断は文の位置を指し、`let _ = x + 10` か `x + 10 \|> ignore` と書けば通る） |
| 規模 | S |
| 依存 | GD81（先に直す。「進め方」1 が `式;` の `unit` の注釈を外すので、直す前は、今は実行される `{ do! IO.puts "s"; (if c then { do! … } else { do! … }); 5 }` の `if` のブランチが実行されなくなる。`implicit_prefix` でも GD81 の判定を使う） |
| 後続 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 関連 | W46・W43 |
| 親 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 状態 | todo |
| 起票 | 2026-12-23（別の不具合の検証で見つけ、別の担当が仕様と照らし合わせて確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（文書の約束に実装を合わせる修正で、今受理されるプログラムの意味は変えない） |
| 影響 | ビルダー名を省略した本体（関数、ラムダ、`{ }` のブロック、トップレベル、その中の `if`・`for`・`while` の本体）で、最後でない位置の文 `式;`。`tsuzuri check` の段階で起きるので、ターゲットと最適化レベルによらない |
| 主な影響ファイル | `src/parser.rs`（`computation_sequence`、`computation`、`implicit_computation`）, `src/check/checker_expr.rs`（`block_bindings`）, `src/computation.rs`（`implicit_prefix`）, `src/polymorph.rs`（`finish`）, `src/check.rs`（`Checker`）, `tests/computations.rs`, `docs/language/04-computation-and-concurrency.md`, `docs/language/05-control-and-expressions.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）: 3 つの関数の違いは、最初の文だけです。

```text
def plain :: i64 -> i64 = \x ->
    x + 10;
    x * 2

def logged :: i64 -> i64 = \x ->
    do Debug.print "step"
    x + 10;
    x * 2

def printed :: i64 -> i64 = \x ->
    do! IO.puts "step"
    x + 10;
    x * 2

def main :: unit -> i32 = \() ->
    do! IO.puts $"{plain 1} {logged 1} {printed 1}"
    0
```

- 実際の結果（`tsuzuri run Main.tz`）: `plain` は通り、`logged` と `printed` の `x + 10;` が拒否されます。

```text
./Main.tz:7:5: error[E1003]: expected unit, found i64
  7 |     x + 10;
    |     ^

./Main.tz:7:9: error[E1003]: expected unit, found i32
  7 |     x + 10;
    |         ^
```

12 行目にも同じ 2 件が出ます。`do!` が後ろにあるとき、`let!` があるとき、`{ do! IO.puts "s"; x + 10; x * 2 }` のように波括弧で書いたとき、トップレベルのコード、`do!` のある関数の中の `if`・`if let`・`for`・`while` の本体でも同じです。

- 期待する結果と根拠: 3 つとも受理され、`step`、`step`、`2 2 2` が表示されるはずです。
  - `docs/language/05-control-and-expressions.md` の「式と評価順序」: 「セミコロンを付与した式は値を評価したうえで安全に破棄されます」
  - `docs/language/04-computation-and-concurrency.md` の「ビルダー名を省略した本体」（CTL-036）: 束縛のない本体に `do expr` があるときは「通常のブロックとして直接実行されます（`do` を外した本体と同一の型・値・制御フローとなり、…）」。`logged` は、`do` を外すと受理されます。
  - `tsuzuri-docs/docs/syntax/lexical-structure.md` の「ブロック途中の `unit` 型強制と値の破棄」: 途中の式の値を捨てる 3 つの方法の 1 つ目が「式の末尾にセミコロン `;` を付ける」

- 原因（行番号は HEAD `53d32133` のもの）: 通常のブロックを読む `layout_block`（`src/parse_control.rs` の 519〜534 行）は、式の後に `;` があれば、型の注釈のない `let _ = 式` にします。改行だけなら `let _: unit = 式` にするので、値の捨て忘れは `E1003` になります。
  `do`・`do!`・`let!` などを含む本体は、`computation_sequence`（`src/parser.rs` の 5687 行）が読みます。こちらは文の後の `;` を `binding_end` で読み飛ばすだけで、`ComputationStatementKind::Expression` に `;` があったことを残しません。そのため、展開する側（`src/computation.rs` の 774・1030・1841・2280・2407・2648 行）は、すべての式の文を `let _: unit = 式` にします。

- 見つけ方: 値の捨て方を比べるプログラムの実行で見つけました。モデルは関わらないので、付録はありません。

## 進め方

1. `src/parser.rs` の `computation_sequence` で、文を `ComputationStatementKind::Expression` として読んだ後に `;` があり、その後ろに同じ本体の文が続くとき、`ComputationStatementKind::Let` の、名前が `_`（`Provenance::Generated`）で型の注釈がない束縛に変えます。`layout_block` が作るものと同じなので、構文木の型、キャッシュの形式（`FRONTEND_FORMAT`）、展開する側は変えません。次の文は今のままにします。
   - `do 式;`（`do` のオペランドは `unit` に限ると、CTL-034 が決めている）と、`do! 式 |> f;` のパイプの結果
   - 本体の最後の文。`x * 2;` で終わる `do!` のある関数は、今は `x * 2` の値を返す。`unit` に変えると、受理されているプログラムが拒否される。
   - `Maybe { … }` のようにビルダー名を書いた本体。04 章の「操作と展開規則」の表が、通常の式を「`unit` 型に限定」と決めている。`computation` で真、`implicit_computation` で偽にして、終わりに戻すフィールドを `Parser` に足して見分ける（`in_routine` と同じ方法）。

2. 型が決まらない式を、今と同じように通します。`do!` のある本体の `unreachable ();` は、`unit` の注釈から型が決まるので、今は受理されます。注釈を外すだけだと、`plain` の形の本体と同じ `E1015` になります。
   - `block_bindings`（`src/check/checker_expr.rs` の 1150 行）と `implicit_prefix`（`src/computation.rs` の 2377 行）で、手順 1 の束縛の値の型が未定なら、その型を `Checker` の新しい一覧に足します。推論の巻き戻しでは、`undecided_borrows` と同じ場所で一覧を切り詰めます。
   - 関数の推論の終わり（`src/polymorph.rs` の `finish`、4316 行）で、`apply_defaults` の後もまだ未定の型を `unit` に決めます。通常の本体の `unreachable ();` も受理されるようになります。
   - 文を読んだ時点で `unit` に決めてはいけません。`let g = \x -> { x; x + 1 }` の `x;` は、`x` の型が後の文で決まるので今は受理されますが、`E1003` になってしまいます。

3. `tests/computations.rs` に、受け入れ条件の形のテストを足します。04 章の「構文・評価順序・所有権」のセミコロンの文に、ビルダー名を書いた本体では `;` が区切りだけであることと、最後の文の `;` が値を捨てないことを書き、05 章の文から参照して、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs/docs/syntax/lexical-structure.md` にも同じ注意を書きます。

4. この修正で、`do!` を書き忘れた `IO.puts "t";` は、`do!` のある本体でも受理され、実行されなくなります（今は `E1003`）。`do!` のない本体では、今も警告なしにそうなります。文書のほうを今の動作に合わせる直し方は選びません。`do Debug.print "step"` の行を足すだけで別の文が拒否されることが残り、CTL-036 の「同一」に例外が要るからです。

## 受け入れ条件

- [ ] `Main.tz` を `tsuzuri run` で実行すると、`step`、`step`、`2 2 2` を表示する。
- [ ] `x + 10;` を、`let!` のある本体、波括弧の本体、トップレベルのコード、`do!` のある関数の中の `if`・`if let`・`for`・`while` の本体の途中に書いたプログラムを、`tsuzuri check` が受理する。
- [ ] `;` を付けない `x + 10` の行、`do x + 10;`、`Maybe { x + 10; return x }` は、今と同じく `E1003` になる。
- [ ] `let g = \x -> { x; x + 1 }` のある `do` のない関数が、今と同じように受理される。同じラムダの先頭に `do Debug.print "s"` を足しても受理される。
- [ ] `do! IO.puts "s"` の後に `unreachable ();` があり、`x * 2` で終わる関数と、`do! IO.puts "s"` の後が `x * 2;` で終わる `i64` の関数が、今と同じように受理される。
- [ ] `cargo nextest run --locked --test suite_frontend computations::` が通る。

## 対象外

- 値を持つ `if` に付けた `;`（`if x > 0 then x else 2;`）。`do` のない本体では受理されるが、`do` のある本体では、この修正の後も `E1003` になる。`computation_statement` が `if` を式ではなく文として読み、ブランチを `unit` の本体とするからである。`(if x > 0 then x else 2);` と丸括弧で囲めば式の文になり、修正の後は受理される。この制限も、手順 3 で 04 章に書く。
- 捨てた値が解放される時点（`let _ =` と同じ）。
- `;` で捨てた `IO` の値への警告。`do!` のない本体でも、今は警告なしに受理される。
