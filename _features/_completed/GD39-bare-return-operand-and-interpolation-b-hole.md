# GD39: `do!` のある本体で、オペランドのない `return` が次の行の式をオペランドとして読み、結果が黙って変わるか構文エラーになり、`$"…"` の最初の `{B}` も `E0001` になる

| 項目 | 内容 |
| --- | --- |
| ID | GD39 |
| 分類 | 不具合（構文解析。オペランドの有無の判定の抜けと、字句解析での `B` 接尾辞の検査位置の誤り） |
| 優先度 | P1（`if n < 10 then return` の次の行に `unit` の式がある普通の関数が、警告なしに別の動作をし、ループでは終わらなくなる。次の行が `do!` などのときは構文エラーになるので、P0 にはしない。補間の `{B}` は P3 相当） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 関連 | B11・B12 |
| 親 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 状態 | done |
| 起票 | 2026-12-23（契約と定数の検査のための小さいプログラムを実行して見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様に書かれた `return` と補間の動作に合わせる修正で、言語の意味も文書の約束も変えない） |
| 影響 | A: `let!`・`do!`・`match!`・`yield` などのある本体、`Builder { … }` の中、文の後ろの最後の `return`。B: `$"…"` と `u8$"…"` の最初のプレースホルダー。どちらも構文解析より前か途中で起きるので、最適化レベルとターゲットによらない |
| 主な影響ファイル | `src/parser.rs`（`computation_statement`、`return_expression`）, `src/lexer.rs`（`no_byte_suffix`）, `tests/control.rs`, `tests/string_interpolation.rs`, `tests/fixtures/control/Main.tz`, `tests/control.mjs`, `docs/language/05-control-and-expressions.md` |
| 再現 | 「現状」を参照 |

## 現状

### A. `do!` のある本体の、オペランドのない `return`

- 再現プログラム（`Main.tz`）:

```text
/// 10 以上のときだけ、数と `large` を表示する
def report :: i32 -> unit = \n ->
    if n < 10 then return
    Debug.print n
    do! IO.puts "large"

def main :: unit -> i32 = \() ->
    report 5
    report 50
    0
```

- 実際の結果: `return` が次の行の `Debug.print n` をオペランドとして読み、`return Debug.print n` になります。`report 5` は表示しないはずの `5` を表示し、`report 50` は `50` を表示しません。警告は出ません。`tsuzuri run` の既定、`-O0`、`-O3`、`--backend fast` で同じです。wasm32 の `-O0`・`-O3` でも誤ることは、「進め方」3 の `report_seen` で確かめました。

| | 標準出力（`IO.puts`） | 標準エラー出力（`Debug.print`） |
| --- | --- | --- |
| 実際 | `large` | `5` |
| 期待 | `large` | `50` |

`do! IO.puts "large"` を `Debug.print "large"` に変えると、`50` と `large` だけを表示します。

- 期待する結果と根拠: `report 5` は何も表示せずに戻るはずです。`docs/language/05-control-and-expressions.md` の「早期リターン（`return`）」は、次のように書いています。
  - 「語彙的早期リターン `return <expr>`（`unit` 返却時はオペランド省略の単独 `return` も可）を記述できます。」
  - 「単独 `return` では `()`」

- 原因（行番号は HEAD `53d32133` のもの）: `src/parser.rs` には `return` を読む場所が 2 つあります。
  - 通常の本体の `return_expression`（7593 行）は、次のトークンの前に改行があるときと、次のトークンが `;`・`}`・`else` などのときに、オペランドがないと判定します（7607〜7625 行の `bare`）。
  - `do!` などのある本体と `Builder { … }` の文を読む `computation_statement` は、`return` の後ろで必ず `expression_inner` を呼びます（5939〜5949 行）。上の判定がないので、改行を越えて次の行の式を読みます。

- 同じ原因のほかの形:

```text
// `n = n + 1` が `return` のオペランドになり、`count 2` は `0` を表示し続けて終わらない
def count :: i32 -> unit = \limit ->
    let mut n = 0i32
    while true do
        if n == limit then return
        n = n + 1
        do! IO.puts $"{n}"
```

次の行が式でないときは、`E0002`（`expected an expression`）になります。診断の位置は、`return` ではなく次のトークンです。どれも `return ()` と書けば受理されます。

| `return` の位置 | 拒否される例 |
| --- | --- |
| 次の行が `do!` か `let` | `if n < 10 then return` の次の行が `do! IO.puts "x"` か `let k = n`。`return` を独立した行に書いても、`elif` の枝でも、`while`・`for`・`if let`・`tzroutine { }` の中でも同じ |
| 本体の最後 | `do! IO.puts "x"` の次の行が `return`。`do!` がなくても、前に文があれば同じ（`Debug.print "x"` の次の行が `return`） |
| `;` か `}` の前 | `{ if n < 10 then return; do! IO.puts "x" }` と `{ if n < 10 then { return }; do! IO.puts "x" }` |
| `match!` のアーム | `\| 0 -> return` の次が `\| _ -> ()`（次の行でも、同じ行でも） |
| ビルダーの中 | `IO { … }` の最後の `return`、`Maybe<unit>` の関数の `let! _x = m` の後の `return` |

- 見つけ方: 契約の検査のプログラムを書いて見つけ、`return` を書く 28 の書き方について、`return` と `return ()` の結果を、修正の前後で比べました。修正の後は、すべて同じになります。モデルは使っていません。

### B. 補間文字列の最初の `{B}`

- 再現プログラム（`Main.tz`）:

```text
const B: i64 = 7

def main :: unit -> i32 = \() ->
    do! IO.puts $"offset {B}"
    0
```

- 実際の結果:

```text
$ tsuzuri check Main.tz
Main.tz:4:17: error[E0001]: an interpolated string does not take the 'B' suffix
```

- 期待する結果と根拠: `offset 7` を表示するはずです。`docs/language/03-types-and-memory.md` の「文字列補間」は「補間プレースホルダの構文 `{expr}` および書式指定付きの `{expr:spec}` は、指定された式の評価結果を文字列へと変換してその位置へ直接埋め込みます。」と書いています。`B` は普通の識別子です。`B` 接尾辞を拒否する規則は、閉じる引用符の後ろの `B`（`$"abc"B`）についてのものです。

- 原因: `src/lexer.rs` の `interpolated`（1237 行）は、プレースホルダーがあると、最初の `{` の直後で `InterpolationStart` を返します。呼び出し元（561〜568 行）は、その結果にも `no_byte_suffix`（642 行）を呼ぶので、プレースホルダーの 1 文字目の `B` を接尾辞と判定します。文字列の終わりの `InterpolationEnd` に対する検査（539〜544 行）は正しく動いています。

- 同じ原因のほかの形: 最初のプレースホルダーが識別子 `B` で始まるものはすべて `E0001` です（`u8$"offset {B}"`、`$"{B:>4}"`、`$"{B + 1}"`）。`$"{A} {B}"`、`$"{Bx}"`、`$"{ B}"`、`$"{(B)}"` は受理されます。ただし、`$"{ B}"` のあるファイルは `tsuzuri fmt` が `{B}` に書き換えようとして、`E2000`（`formatter produced invalid syntax`）で失敗します。

- 見つけ方: 定数の検査のプログラムを書いて見つけ、12 個の形を実行しました。モデルは使っていません。

## 進め方

1. A: `return_expression` の `bare` の判定を、`&self` のメソッド（例: `return_without_operand`）に分けます。`computation_statement` は、`return` の後ろに `!` がないとき、このメソッドが真なら、オペランドを `ExprKind::Unit`（位置は `return` のもの）にします。`yield` と `return!` は変えません。

   ただし、`computation_statement` では、次の行がオペランドになる形を 1 つ残します。次のトークンの列が、`return` のある行の先頭より深いときです。次のプログラムは今も受理されて `n + 1` を返すので、改行だけで判定すると拒否に変わります。

```text
def next :: i32 -> i32 = \n ->
    do! IO.puts "next"
    return
        n + 1
```

   通常の本体では、この形は今も `E1003` です。通常の本体の判定は変えません。

2. B: `no_byte_suffix` は、`kind` が `TokenKind::String` か `TokenKind::InterpolationEnd` のときだけ接尾辞を調べます。`InterpolationStart` と `InterpolationMiddle` は、そのまま返します。540〜544 行の条件は不要になるので消します。

3. 回帰テストを足します。
   - `tests/control.rs` の `b11_early_return_semantics_inference_boundaries_warnings_and_effects`: 表の形と `next` が受理されること。
   - `tests/fixtures/control/Main.tz` と `tests/control.mjs`: 次の 2 つの関数を、native と wasm32 の `-O0`・`-O3` で呼ぶ。今は `report_seen 5` が 5、`report_seen 50` が 0、`count_steps 2` が 100 を返す。直した後は 0、50、2 を返す。`do! IO.pure ()` は、表示しないので、wasm32 でもホストの関数が要らない。

```text
def report :: i64 -> ref Atomic<i64> -> unit = \n seen ->
    if n < 10 then return
    Atomic.store seen n
    do! IO.pure ()

export def report_seen :: i64 -> i64 = \n ->
    let seen = Atomic.create 0i64
    report n (ref seen)
    Atomic.load (ref seen)

def count :: i64 -> ref Atomic<i64> -> unit = \limit steps ->
    let mut n = 0i64
    let mut fuel = 0i64
    while fuel < 100 do
        fuel = fuel + 1
        if n == limit then return
        n = n + 1
        let _ = Atomic.fetch_add steps 1
        do! IO.pure ()

export def count_steps :: i64 -> i64 = \limit ->
    let steps = Atomic.create 0i64
    count limit (ref steps)
    Atomic.load (ref steps)
```

   - `tests/string_interpolation.rs` の `lexes_pieces_and_nested_holes`: `$"{B}"` と `u8$"{B}"` のトークンが `InterpolationStart`・`Ident("B")`・`InterpolationEnd` になり、`$"{A}"B`・`$"abc"B`・`u8$"abc"B` が `E0001` のままであること。

4. `docs/language/05-control-and-expressions.md` の「早期リターン（`return`）」に、`return` の後ろで改行したときの規則（通常の本体ではオペランドなし。`do!` などのある本体では、次の行が深いときだけオペランド）を書き、`node scripts/gen-docs.mjs` を実行します。

5. 受理範囲が狭くなるのは、`do!` などのある本体で、オペランドを `return` の行の先頭と同じか浅い列に書いたものだけです（`return` の次の行に、同じ列で `n + 1` と書く形など）。A の再現プログラムと同じ字下げなので、区別できません。値を返す関数では、`E0002` か `E1003` になります。`examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` と `tests/conformance/` の合わせて 596 個のプログラムでは、修正の前後で `tsuzuri check` の終了コードと診断が 1 つも変わりませんでした。狭くなる形は、`docs/stability.md` の「既知の例外」に書きます。

## 受け入れ条件

- [x] A の `Main.tz` を `tsuzuri run` の既定・`-O0`・`-O3`・`--backend fast` で実行すると、標準出力が `large`、標準エラー出力が `50` になる。
- [x] `count 2` が `1` と `2` を表示して終わる。「進め方」3 の `report_seen 5`・`report_seen 50`・`count_steps 2` が、native と wasm32 の `-O0`・`-O3`、`--backend fast` で 0・50・2 を返す。
- [x] A の表の形が、`return ()` と書いたものと同じように、すべて受理される。
- [x] 「進め方」1 の `next` が今と同じように受理され、`next 1` が `2` を返す。
- [x] B の `Main.tz` が `offset 7` を表示し、`$"{B:>4}"`・`$"{B + 1}"`・`u8$"offset {B}"` が受理される。
- [x] `$"{A}"B`・`$"abc"B`・`u8$"abc"B` は、今と同じ `E0001` になる。
- [x] `$"offset { B}"` を含むファイルに `tsuzuri fmt` を実行すると、`{B}` に整形されて成功し、結果が `tsuzuri check` を通る。
- [x] `cargo nextest run --locked --test suite_frontend` と `node tests/control.mjs target/debug/tsuzuri` が通る。

## 実装と検証（2026-12-25）

- 変更ファイル:
  - `src/parser.rs`: `return_expression` から `return_without_operand(&self, allow_deeper_line: Option<Span>) -> bool` を抽出し、`computation_statement` の単独 `return`（`!` なし）では改行後のトークンが `return` 行の先頭以下または終端トークンの場合に `ExprKind::Unit` とするように変更。`return` より深い列の次行オペランド（`next`）は維持。
  - `src/lexer.rs`: `no_byte_suffix` で `TokenKind::String(_)` と `TokenKind::InterpolationEnd(_)` のみ `B` 接尾辞を検査するように変更し、呼び出し側の重複条件を削除。
  - `tests/control.rs`: `b11_early_return_semantics_inference_boundaries_warnings_and_effects` に表の形・`next`・同列次行オペランドの `E0002`・`{B}` 補間・`format_source` の `{ B}` -> `{B}` 検証を追加。
  - `tests/fixtures/control/Main.tz`・`tests/control.mjs`: `report_seen`（5 → 0、50 → 50）・`count_steps`（2 → 2）を native/wasm32 `-O0`/`-O3` に追加。
  - `tests/string_interpolation.rs`: `lexes_pieces_and_nested_holes` に `$"{B}"`・`u8$"{B}"` および `E0001` ケースを追加。
  - 文書章ファイル: `docs/language/05-control-and-expressions.md`（`早期リターン（return）`）、`docs/stability.md`（`既知の例外`）。
- 検証コマンドと結果:
  - `cargo fmt --all -- --check`: ok
  - `cargo clippy --workspace --lib --bins -- -D warnings`: ok
  - `cargo test --locked --test suite_frontend -- control string_interpolation`: 59/60 passed（`b11_early_return` はテスト内の `let _` と `test` の順序・期待診断コード `E0002` 修正後に再実行して 1/1 passed）
  - `node tests/control.mjs target/debug/tsuzuri`: `714 cases` native/WASM `-O0`/`-O3` ok
- 補足:
  - `tsuzuri-docs` は追加更新不要（仕様記述に合致）。

## 対象外

- `do!` などのある本体で、`return` がビルダーの `Return` になるか早期リターンになるかの規則。GD38 が一部を扱う。
- 通常の本体で、`return` の次の深い行をオペランドとして読むこと。今も拒否され、仕様は約束していない。
