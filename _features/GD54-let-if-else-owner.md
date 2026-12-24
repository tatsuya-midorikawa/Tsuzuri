# GD54: `let x = if … then …` の `else` を、次の行の `if` より左に書くと、`let … else` の `else` として読まれ、`E1003` になるか、`else` の本体が実行されない

| 項目 | 内容 |
| --- | --- |
| ID | GD54 |
| 分類 | 不具合（構文解析。`else` の持ち主の判定と、仕様の抜け） |
| 優先度 | P3（多くは診断で止まるが、位置が `then` の本体で、`else` に触れない。受理されて動作が変わる形には `W1003` の警告が出る。`if` を次の行に書くか、`else` を `if` の列に揃えれば避けられる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 関連 | B15 |
| 親 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 状態 | todo |
| 起票 | 2026-12-23（構文の規則を調べる中で見つけ、起草の担当がもう一度再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。束縛の値の `if` に `else` がないとき、次の行の `else`・`elif` を `if` のものにする |
| 影響 | `let`・`let mut`・`let!`・`use`・`where` の束縛の値が、同じ行の `if` で始まる形。構文解析で決まるので、最適化レベルとターゲットによらない |
| 主な影響ファイル | `src/parser.rs`（`binding_rest`、`conditional_else_opt`、`Parser`）, `tests/if_let.rs`, `tests/formatter.rs`, `docs/language/05-control-and-expressions.md`, `docs/stability.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def pick :: i64 -> string = \n ->
    let word = if n == 2 then
            "two"
        else
            "many"
    word

def main :: unit -> i32 = \() ->
    do! IO.puts $"{pick 2} {pick 3}"
    0
```

- 実際の結果: 次の行に `else` があるのに、`else` のない `if` として検査されます。

```text
$ tsuzuri check Main.tz
Main.tz:3:13: error[E1003]: expected string, found unit
```

次の関数は受理されますが、`else` の本体が実行されません。`check (-5)` は、`if … else return -1` を 1 行で書くと `-1`、この形では `0` を返します。`W1003`（`irrefutable 'let ... else' pattern; the 'else' branch is unreachable`）だけが出ます。

```text
def check :: i64 -> i64 = \n ->
    let mut seen = 0
    let () = if n > 0 then seen = n
        else return -1
    seen
```

- 期待する結果と根拠: 仕様は、改行の後の `else` がどちらのものかを書いていません。`docs/language/05-control-and-expressions.md` の「if / then / else」は `if condition then value else other`、「match と分解」は `let <pattern> [: Type] = <expr> else <diverging_expr>` という構文だけを挙げています。しかし、ここで `let` の `else` と読んで役に立つプログラムはありません。同じ章は「`else` 節を省略した場合、未選択側の結果型は自動的に `()`（`unit`）となる」と書いているので、`else` のない `if` の値は `unit` です。`unit` に対する `let` のパターンは必ず一致するので、`let … else` の本体は実行されません。

- 原因（行番号は HEAD `53d32133` のもの）: `src/parser.rs` の 2 つの判断の組み合わせです。
  1. `conditional_else_opt`（9482〜9485 行）は、改行の後の `else`・`elif` を、列が `if` の列以上のときだけ `if` のものにします。`let word = if` の `if` は 15 列にあるので、8 列の `else` は対象になりません。
  2. `binding_rest`（5202〜5205 行）は、値の後の `else` を、列が `let` の列以上のときに `let … else` の `else` にします。

- 同じ原因のほかの形:

| 形 | 結果 |
| --- | --- |
| `else` を `let` と同じ列に書く | 上と同じ `E1003` |
| `else` の代わりに `elif` | `E0002`（`expected the end of the file; declarations must precede the entry-point code`） |
| `let mut word = if …` | `E0002`（`'let ... else' bindings cannot be 'mut'; …`） |
| `let! w = if …`、`use w = if …`、`where` の束縛 `w = if …` | `E0002`（`'let!' bindings cannot have an 'else' branch; …` など） |
| トップレベルの `let word = if …` | `E0002`（`'let ... else' is only allowed inside a block, not at the top level`） |
| `let v = if let Some n = m then n` の次の行の `else 7` | `E1003` が 2 つ |
| `{ let word = if …⏎ else "many"; word }`（波括弧の中。`else` が `if` より左） | 上と同じ `E1003` |

  `else` が `if` の列以上にある形、`if` を次の行に書いた形、`if c { … }⏎ else { … }` は正しく読まれます。

- 見つけ方: 構文の規則の調査の中で、手で書いたレイアウトを実行して見つけました。モデルは使っていません。

## 決定事項

- **D1**（既定案）: 束縛の値が `if` で始まり、その `if` に `else` がないとき、次の行の `else`・`elif` を `if` のものにする。条件は、今 `let … else` の `else` と読まれる条件と同じ（列が `let` の列以上。波括弧の中では列を問わない）にする。上の理由から、`let … else` として正しく動いているプログラムは失われない。
- 代案: 読み方を変えず、この形を `E0002` にして、`else` を `if` の列に揃えるか `if` を次の行に書くように、`else` の位置で示す。

どちらの案でも、選んだ規則を仕様の「if / then / else」に書きます。

## 進め方

1. `Parser` に、束縛の値を始める `if` の位置と、`else` を受け入れる最小の列を持つフィールド（例: `binding_if: Option<(usize, usize)>`）を足します。`binding_rest` は、値を読む前に、次のトークンが改行なしの `if` なら設定します。列は、`stop_at_newline` が真なら `let` の列、偽なら 0 です。値を読んだ後は、元の値に戻します。
2. `conditional_else_opt` は、引数の `start` がこのフィールドの `if` の位置と同じときだけ、`self.column(start)` の代わりにその列と比べます。`else` を読んだ `if` の後に、もう 1 つ `else` があれば、今と同じように `binding_rest` が `let … else` として読みます。
   `.tz` と文書のコードブロック 2,088 個（今は 1,193 個が受理される）では、手順 1 と 2 の修正の前と後で、`tsuzuri check` の終了コードと、エラーと警告の種類・位置が全部同じでした。
3. すべての `if` で「`if` のある行の先頭の列」と比べる規則にはしません。`if a then if b then f ()` の次の行の `else g ()` が `if a` と同じ列にある形は、今は外側の `if a` のものです。この規則では内側の `if b` のものになり、意味が黙って変わります。
4. 回帰テスト: `tests/if_let.rs` に、上の表の形が受理されることと、受け入れ条件の値を足します。`tests/formatter.rs` に、`Main.tz` を整形すると `else` が `if` と同じ列になり、2 回目の整形で変わらないことを足します（`else` を `if` の列に書いた形は、今もそのまま整形されます）。
5. 仕様に規則を書いて `node scripts/gen-docs.mjs` を実行し、上の `check` のように結果が変わる形を `docs/stability.md` の「既知の例外」に書きます。`tsuzuri-docs/docs/expressions/conditionals.md` にも規則を足します。

## 受け入れ条件

D1 の既定案の条件です。代案を選んだときは、表の形が `else` の位置の `E0002` になることに置き換えます。

- [ ] `Main.tz` が `two many` を出力する。`else "many"` を `let` と同じ列に書いても、`let mut` にしても、`elif n == 3 then "three"` の行を挟んでも、`else` の本体の値が正しく返る。
- [ ] `check 5` が 5、`check (-5)` が -1 を返し、`W1003` が出ない。
- [ ] トップレベルの `let`、`let!`、`where` の束縛、`if let`、波括弧の中の形が受理される。
- [ ] `let Some v = if n > 0 then Some n` の次の 2 行に `else None` と `else return -1` を書くと、受理され、`n = 3` で 3、`n = 0` で -1 を返す（今は 2 つ目の `else` の位置の `E0002`）。
- [ ] 次のプログラムが、今と同じように受理され、`1 9 2 0 2` を出力する。

```text
def guarded :: i64 -> i64 = \n ->
    let Some v = if n == 2 then Some 1 else None
        else return 9
    v

def nested :: bool -> bool -> i64 = \a b ->
    let mut x = 0
    if a then if b then x = 1
    else x = 2
    x

def outer :: bool -> bool -> i64 = \a b ->
    let mut x = 0
    if a then
        let () = if b then x = 1
    else
        x = 2
    x

def main :: unit -> i32 = \() ->
    do! IO.puts $"{guarded 2} {guarded 3} {nested false true} {outer true false} {outer false true}"
    0
```

- [ ] `cargo nextest run --locked --test suite_frontend` が通る。

## 対象外

- 束縛の値が `if` で始まらない形（`let x = 1 + if c then 2` の次の行の `else`）と、`return if …`・`f (if …)`・代入 `x = if …`・関数の本体 `\n -> if …` の次の行の `else`。`if` より左の `else` は、今と同じ `else` の位置の `E0002` のままにする。
- 複数行の `else if` の後の `else` の列（`if` が `else` の右にあるので、`else if` と同じ列の `else` は、修正した後もエラーになる）。`tsuzuri-docs/docs/expressions/conditionals.md` が、`elif` を使うように書いている。
