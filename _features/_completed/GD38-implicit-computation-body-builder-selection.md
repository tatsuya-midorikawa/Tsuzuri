# GD38: ビルダー名を省略した本体は、束縛の位置や `do` の有無で読み方が変わり、`IO` の値を作るだけで入出力が実行されるか、名前を書いた本体と違う値になるか、正しい本体が `E1003`・`E1018` になる

| 項目 | 内容 |
| --- | --- |
| ID | GD38 |
| 分類 | 不具合（コンピュテーション式。ビルダー名を省略した本体の、ビルダーの選択と展開の誤り） |
| 優先度 | P1（`IO<unit>` を返す普通の関数が、値を作った時点で入出力を実行する。利用者のビルダーでは計算の値も変わる。どちらも警告は出ない。ビルダー名を書けば正しく動き、メモリは壊さないので、P0 にはしない） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 関連 | B05・B11・W31・W38・W43・W45・W46 |
| 親 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 状態 | done |
| 起票 | 2026-12-23（A と C は Lean 4 のモデルと実行の比較で、B と D はその前後の手書きのプログラムで見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」の A〜D の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1（ビルダー名を省略した本体の規則を、`match` のアームと `if` の枝にも使う）と D2（`IO` 以外のビルダーの型を返す関数の、制御文の中の `do! IO…` は、今の動作を残して文書に書く） |
| 影響 | `let!`・`do!`・`match!`・`and!` か無修飾の `do` があり、ビルダー名を書かない本体。型検査までに決まるので、最適化レベル・バックエンド・ターゲットによらない（native の `-O0`・`-O3`・`--backend fast` で同じ結果を確かめた） |
| 主な影響ファイル | `src/computation.rs`（`check_implicit`、`implicit_root`、`has_only_plain_returns`、`implicit_candidates`、`implicit_source_builder`、`lower_implicit_binding`、`io_direct_thunk`）, `src/check/checker_expr.rs`（`Checker::expression`）, `src/check.rs`（`Checker`）, `src/closures.rs`, `tests/computations.rs`, `tests/fixtures/computations/Main.tz`, `tests/computations.mjs`, `spec/rules/CTL.md`, `docs/language/02-io-trap-debug-test.md`, `docs/language/04-computation-and-concurrency.md`, `docs/architecture/03-frontend-and-types.md`, `docs/stability.md` |
| 再現 | 「現状」を参照 |

## 現状

`docs/language/04-computation-and-concurrency.md` の「ビルダー名を省略した本体」は、`Maybe { … }` のような名前を書かなくても `let!` や `do!` を書けて、「完全に統一された同一の推論ルールが適用されます」と約束しています。次の 4 つは、この約束と違います。行番号はすべて HEAD `53d32133` のものです。

### A. `match!` の後ろの文が、`Bind` の継続の中で実行される

- 再現プログラム: `Each.tc` は、要素ごとに計算するリストのビルダーです。`named` と `bare` の本体は同じです。

```text
// Each.tc
def Bind :: own [i64] -> own (i64 -> [i64]) -> [i64] = \items next -> Array.collect next (ref items)

def Yield :: own i64 -> [i64] = \n -> [n]

def Combine :: own [i64] -> own [i64] -> [i64] = \first rest -> Array.append (ref first) (ref rest)
```

```text
// Main.tz
def named :: own [i64] -> [i64] = \prices ->
    Each {
        match! prices with
        | 0 -> yield (-1)
        | price -> yield price
        yield 500
    }

def bare :: own [i64] -> [i64] = \prices ->
    match! prices with
    | 0 -> yield (-1)
    | price -> yield price
    yield 500

def main :: unit -> i32 = \() ->
    do! IO.puts $"named {named [120, 0]}"
    do! IO.puts $"bare  {bare [120, 0]}"
    0
```

- 実際の結果: 最後の `yield 500` が、`bare` では要素ごとに実行されます。

```text
$ tsuzuri run Main.tz
named [120, -1, 500]
bare  [120, 500, -1, 500]
```

- 期待する結果と根拠: どちらも `[120, -1, 500]` です。同じ文書の「操作と展開規則」の表は、`C1; C2` を「`B.Combine C1 (delay(C2))`」と定めています。`match!` は「ビルダーの `Bind` 操作に渡される継続クロージャの内部で通常の `match` 式を実行するコードへと展開されます」（「コンピュテーション式の性能」）と書かれていて、継続に入るのはアームだけです。

- 原因: `src/computation.rs` の `Lowering::implicit_tail`（955〜970 行）は、`match!` のアームと後ろの文を `Combine` でつなぎ、`lower_implicit_binding`（2774 行）がその全体を `Bind` の継続に入れます。名前を書いた本体の `Lowering::block` は、`match_binding`（1270 行）でアームだけを継続に入れ、`Combine` を `Bind` の外側に置きます。

- 起きる範囲: `match!` が最後の文でない本体だけです。std の `Maybe`・`Result`・`IO` では、`Combine` を継続の中に置いても外に置いても値が同じなので、違いは見えません。継続を 0 回か 2 回以上呼ぶ利用者のビルダーと、`Bind` と `Combine` の順を入れ替えられない利用者のビルダーで見えます。継続が 0 回のときは、後ろの文が消えます（空の配列を渡すと、`named` は `[500]`、`bare` は `[]`）。

### B. 無修飾の `do` があるだけで、本体が結果の型のビルダーの計算になる

- 再現プログラム（`Main.tz`）:

```text
def half :: i64 -> Maybe<i64> = \n ->
    do assert (n >= 0)
    if n % 2 == 0 then Some (n / 2) else None

def main :: unit -> i32 = \() ->
    do! IO.puts $"{Maybe.or (-1) (half 6)} {Maybe.or (-1) (half 7)}"
    0
```

- 実際の結果: `Some (n / 2)` と `None` の位置に、`E1003`（`expected unit, found Maybe<an undetermined type>` など）が 4 つ出ます。2 行目の `do` を消すと受理され、`3 -1` を表示します。
- 期待する結果と根拠: `do` を消したものと同じ `3 -1` です。同じ文書の規則 CTL-036 は、無修飾の `do` があって束縛もビルダー操作もない本体は「通常のブロックとして直接実行されます（`do` を外した本体と同一の型・値・制御フローとなり」と書いています。`spec/rules/CTL.md` の CTL-036 も、結果の型の条件を書いていません。
- 原因: 構文解析は、無修飾の `do` のある本体も `$implicit` の計算にします（`src/parser.rs` 5554 行）。`src/computation.rs` の `implicit_root` は、先に結果の型からビルダーを選びます（2458〜2461 行）。束縛のない本体を通常のブロックとして検査するのは、ビルダーが選ばれなかったときだけです（2533 行の `is_plain_direct_block`）。
- 同じ原因のほかの形:
  - 結果の型が `Maybe`・`Result`・`IO` のとき、次の 9 つの位置のすべてで、`do` があると拒否され、消すと受理されます。関数の本体の最後が式・`if`・`if let`・`match` のとき、`for` の後ろ、型注釈のあるブロックとラムダ、`if` の枝、`match` のアームです。結果の型が `i64` なら、どれも `do` があっても受理されます。
  - 利用者のビルダーの型でも同じです。配列を返す関数は、`[i64]` のビルダー（A の `Each.tc` など）をプロジェクトに足すと、関数を変えなくても拒否されます。
  - 早期リターンのある本体（`do assert (n >= 0)`、`if n == 0 then return Some 0`、`Some (n * 2)`）も拒否されます。`return` だけを持つ本体は、先に通常の関数として検査されますが（1975〜2000 行）、`has_only_plain_returns`（1934 行）が `do` のある文を除くからです。
  - **値が変わる形**: `Maybe<Maybe<i64>>` を返す関数の `do assert (n >= 0)` と `return None` の値は、`Some None` です。`do` を消すと `None` です。
  - **動作が変わる形**: 結果が `unit` のビルダーがプロジェクトにあると、`unit` を返す関数の本体は、そのビルダーで組み立てられます。次の `Timed.tc` を足すだけで、`Timed` を書いていない `greet` の出力が `[timer started]` と `[timer stopped]` で囲まれます。

```text
// Timed.tc
def Delay :: own (unit -> unit) -> (unit -> unit) = \body -> body

def Run :: own (unit -> unit) -> unit = \body ->
    Debug.print "[timer started]"
    body ()
    Debug.print "[timer stopped]"

def Zero :: unit = ()

def Combine :: own unit -> own (unit -> unit) -> unit = \_first rest -> rest ()
```

```text
// Main.tz の関数
def greet :: string -> unit = \name ->
    do Debug.print $"hello {name}"
    if name == "Ann" then Debug.print "welcome back"
```

### C. 束縛が制御文の中にだけある本体が、計算にならない

- 再現プログラム（`Main.tz`）:

```text
/// 数を 1 行ずつ書き、最後に `done` を書くアクション
def list :: own [i64] -> IO<unit> = \numbers ->
    for n in numbers do
        do! IO.puts n
    IO.puts "done"

def main :: unit -> i32 = \() ->
    let _ = list [1, 2]
    0
```

- 実際の結果: 作ったアクションを一度も実行していないのに、`1` と `2` が表示されます。

```text
$ tsuzuri run Main.tz
1
2
```

- 期待する結果と根拠: 何も表示しないか、コンパイルエラーになるはずです。
  - `docs/language/02-io-trap-debug-test.md` の「IO と標準入出力」: 「アクションを合成、生成、または破棄するだけの段階では、実際の I/O 処理は一切実行されません。」
  - 同じ節: `let!` と `do!` をその場で実行するのは「戻り値の型が判明しており、かつその型にコンピュテーション式ビルダーが関連付けられていない関数本体」です。`IO<unit>` にはビルダーがあります。

  この本体の最後の `IO.puts "done"` は、計算の最後の通常の式なので、`unit` でなければなりません（CTL-035）。先頭に `do! IO.puts "head"` を足した本体は、今も `E1003`（`expected unit, found IO<unit>`）になります。`list` も同じ `E1003` にし、利用者が `do! IO.puts "done"` と書くようにします。

- 原因: `src/parser.rs` の `implicit_computation_ahead`（5520〜5597 行）は、字下げの本体では、本体と同じ列で始まる文の先頭しか調べません（5529〜5530 行）。`for` のブロックの中の `do!` は見つからないので、本体は通常のブロックになります。`for` のブロックだけが、期待する型が `unit` の別の計算になり、`runs_directly`（`src/computation.rs` 2047 行）がその場で実行します。波かっこの本体では、改行の後ろのトークンをすべて文の先頭とみなすので、同じ本体の読み方が字下げと波かっこで違います。

- 同じ原因のほかの形（`IO` の欄の関数は `IO<unit>`、`Maybe` の欄の関数は `Maybe<i64>` を返します）:

| 本体 | 今 | 正しい動作 |
| --- | --- | --- |
| `IO`: `match n with`、`\| 0 -> do! IO.puts "zero"`、`\| _ -> ()` の後に `IO.puts "done"` | 受理。作るだけで `zero` を表示 | `E1003` |
| `IO`: `if ok then do! IO.puts "a"` の後に `IO.puts "c"`（`while` の中の `do!` でも同じ） | 受理。作るだけで表示 | `E1003` |
| `IO`: `let k = Atomic.fetch_add count 1 + 1` の後に、両方の枝が `do!` の `if … else …` | 受理。`k` は作るときに 1 回だけ計算される。2 回実行すると `turn 1`・`turn 1` | 実行のたびに計算され、`turn 1`・`turn 2`（`IO { … }` と同じ） |
| `IO`: 本体が `for n in numbers do` と `do! IO.puts n` だけ | `E1003` | 受理 |
| `IO`: 本体が `if ok then` と `do! IO.puts "hello"` だけ（1 行でも、`{ if ok then do! … }` でも同じ） | `E1003` | 受理 |
| `IO`: `if ok then do! … else ()`、`match` のアームが `do! …` と `()` | `E1003` | 受理 |
| `Maybe`: `if n < 0 then return 0 else` の中に `let! x = m` と `return x + n` | `E1003` | 受理 |

  3 行目の根拠は、「ビルダー名を省略した本体」の「ブロックの先頭に記述された通常の `let` 束縛や副作用を持つ `unit` 式も、選定されたビルダーの `Delay` の内側へと正しく配置される」です。`Delay` で実行を遅らせる利用者のビルダーでも、3 行目と同じく、`if` の前の文が値を作る時に実行されます。

### D. `Bind` のないビルダーを、名前を省略して使えない

- 再現プログラム: `Plan.tc` は、2 つの作業を並べる見積もりです。後の作業が前の結果を使えないように、`Bind` を定義していません。

```text
// Plan.tc
record Plan<'a> { value: 'a, hours: i64 }

def Bind2 :: own Plan<'a> -> own Plan<'b> -> own ('a -> 'b -> 'c) -> Plan<'c> = \a b f ->
    Plan { value: f a.value b.value, hours: Int.max a.hours b.hours }

def BindReturn :: own Plan<'a> -> own ('a -> 'b) -> Plan<'b> = \a f ->
    Plan { value: f a.value, hours: a.hours }

def Return :: own 'a -> Plan<'a> = \x -> Plan { value: x, hours: 0 }

def step :: i64 -> i64 -> Plan<i64> = \hours value -> Plan { value: value, hours: hours }
```

```text
// Main.tz
def both :: i64 -> Plan<i64> = \n ->
    let! a = Plan.step 3 n
    and! b = Plan.step 5 (n * 10)
    return a + b

def main :: unit -> i32 = \() ->
    let p = both 4
    do! IO.puts $"{p.value} in {p.hours} hours"
    0
```

- 実際の結果: `Plan.step 3 n` の位置で `E1018`（`no computation builder has a Bind operation for this value`）になります。`let! a = Plan.step 3 n` と `return a + 1` だけの本体も同じです。本体を `Plan { … }` で囲むと受理され、`44 in 5 hours` を表示します。`Plan.tc` から `Return` を消すと、診断は `and! needs a computation builder, but this body runs IO directly because its result type has none` に変わります。結果の型 `Plan<i64>` のビルダーはあるので、この説明は誤りです。
- 期待する結果と根拠: `44 in 5 hours` です。「コンピュテーション式の性能」は、`Bind2` が定義されていて「グループがちょうど 2 つの束縛と末尾の `return` 式のみで構成されている場合は、効率的な `Bind2 left right (\first second -> result)` へと直接展開されます」と書いています。この展開は `Bind` を使いません。
- 原因: `src/computation.rs` の `implicit_candidates`（2096 行）は、束縛の右辺の型を、`Bind` のあるビルダーとだけ照合します（2110 行）。結果の型は、`Run`・`Delay`・`Return`・`Yield`・`Zero` のどれかがあるビルダーとだけ照合します（2106 行）。

### 見つけ方

ビルダー操作が自分の名前を文字列で返す 20 種類のビルダーと、仕様の展開の表を Lean 4 で書き、4 文までの本体 2,500 個を、名前のある形とない形で実行して比べました。名前のある形に違いはありませんでした。名前のない形の違いは、A の規則で値まで予測できるもの（541 個）と、束縛が制御文の中にだけある C の形（44 個）でした。A の反例の核だけを取り出したモデルは、[GD38-appendix-model.md](GD38-appendix-model.md) にあります。B・C の値が変わる形と D は、手書きのプログラムで見つけました。

## 決定事項

- **D1**（既定案）: B の規則を、`match` のアームと `if` の枝の本体にも使う。`do` を消すと受理される本体だけが新しく受理される。今の仕様は、期待する型がビルダーの型のアームは「そのビルダーの計算になり、末尾の通常式は `unit` に限られます」（CTL-034）と書いていて、`tests/computations.rs` の `entry_value_after_bare_do_statements` の最後の検査がこの拒否を確かめているので、両方を変える。期待する型が `unit` のアームと枝は変えない（「結果が `unit` の操作（`Zero` など）を持つビルダーがあるプロジェクトでは、`unit` のアームの本体はそのビルダーが組み立てます」と `entry_value_keeps_the_unit_context_of_a_unit_builder` が決めている）。別案は、関数・ラムダの本体と型注釈のあるブロックだけに使うこと。同じ本体が置く場所で拒否されるので、選ばない。
- **D2**（既定案）: `Maybe` や `Result` など `IO` 以外のビルダーの型を返す関数で、制御文の中の `do! IO.puts …` をその場で実行する今の動作を残し、`docs/language/02-io-trap-debug-test.md` に書く。値を探すループの途中で表示する関数（受け入れ条件の `find`）が使う形で、関数を呼んだ時に表示されるので、`IO<T>` の値の規則とは矛盾しない。別案は、02 の文のとおり拒否すること。受理されているソースが壊れるので、選ばない。

## 進め方

1. **A**: `lower_implicit_binding` で、`match!` の後ろに文があり、右辺のビルダーが本体のビルダーと同じで、そのビルダーが std のものでないときは、`match_binding` でアームだけの `Bind` を作り、`Combine` と `delay` で後ろの文をつなぎます。次の 2 つは今の展開のまま残します。
   - std の `Maybe`・`Result`・`IO`: どちらの展開でも値と副作用の順が同じです（付録の `agrees`）。外に出すと、アームと後ろの文が別のクロージャになり、同じ `string` や `Vec` を両方で読む今の正しい本体（受け入れ条件の `log`）が `E1012` になります。
   - 右辺が別のビルダーの値のとき: `Using` でも入れ子の `Return` でも、後ろの文が右辺のビルダーの中で続くことが結果の型（`IO<Maybe<unit>>` など）に入っているので、外に出すと型が合わなくなります。

2. **B**: 束縛もビルダー操作もない本体は、結果の型のビルダーが 1 つに決まっても、先に通常のブロックとして読みます。最後の式が `unit` で、結果の型と合わないときだけ、今と同じくビルダーの計算（最後に `Zero`）として読みます。`do Debug.print "x"` だけの `IO<unit>` の関数は、この 2 つ目の読み方で今も受理されています。
   - `return` だけを持つ本体の判定（`has_only_plain_returns`）は、結果の型のビルダーが決まるときに限り、無修飾の `do` の文も認めます。ビルダーが決まらない本体は、今と同じ `E1018` のままにします（`control_statements_after_bare_do_without_binds` が確かめている）。
   - 結果が `unit` で `unit` のビルダーがあるときは、関数とラムダの本体だけを通常のブロックにします（D1）。`check.rs`（10082 行）と `closures.rs`（97 行）が本体を検査するときに、関数の本体であることを `check_implicit` に渡します。

3. **C**: 構文解析は変えません。字下げの本体は、今と同じ通常のブロックの文法で読みます。`Checker::expression` が、期待する型のビルダーが 1 つに決まる位置で、ブロック・`if`・`if let`・`for`・`while`・`while let`・利用者が書いた `match` を検査するときに、その本体を計算の文の並び（`ComputationBlock`）に変換します。束縛が制御文の中にだけあれば、次の順に読みます。ラムダの本体、`let` の値、かっこの中の束縛は数えません。波かっこの本体のように、構文解析がすでに `$implicit` の計算にした本体も、`check_implicit` で同じ規則にします。期待する型が `unit` の位置とトップレベルのコードは変えません（W31 と CTL-033 の規則がある）。

   | ビルダー | 読み方（上から順に試し、型検査を通った最初のものを使う） |
   | --- | --- |
   | std の `IO` | (1) `IO { 本体 }` と同じ展開（`io_direct_thunk`）。(2) 今の暗黙の計算（`implicit_root`。`Maybe` などの束縛も混ざる本体のため）。(3) 値の位置にない制御文の中に束縛があれば、(2) の診断を報告する。なければ、今と同じ通常のブロック |
   | std の `Maybe`・`Result` と、`Delay` のない利用者のビルダー | (1) 今と同じ通常のブロック。(2) 本体全体の計算。(3) (1) の診断を報告する |
   | `Delay` のある利用者のビルダー | (1) 本体全体の計算。(2) 今と同じ通常のブロック |

   「値の位置」は、本体の最後の `if … else …` の枝と `match` のアームです。ここに `Maybe` や `IO` の値を書く本体（`if n > 0 then` の中に `let!` と `return`、`else None`）は、枝ごとに計算になり、今も正しく動いています。通常のブロックとして読んだ本体の最後の `if`・`match` も、同じ規則で読みます。

   次の書き方は、試すと今の正しいプログラムを壊したので、選びません。
   - **どのビルダーでも、本体全体の計算を先に試す**: 型検査を通った後の所有権の検査で、ビルダーの `For`・`While` のクロージャの中の代入が `E1014` になります。`Maybe` を返し、ループで合計を求めてから `if` の枝で `let!` を使う関数（受け入れ条件の `sum`）が拒否されます。`Maybe<Maybe<T>>` を返す関数の片方の枝の `return None` も、警告なしに `None` から `Some None` に変わります（受け入れ条件の `wrap`）。`Maybe`・`Result` と `Delay` のないビルダーは本体をすぐに実行するので、通常のブロックを先に試しても、副作用の時点は計算と同じです。
   - **構文解析で計算と決める**: 計算の文法は通常のブロックより狭いので、`do!` が制御文の中にだけある `main` のような本体で、`for i = 1 to 3 do` が `E0002`（GC40）、値を捨てる文 `n + 10;` が `E1003`（GD35）、`return` の後ろの到達しない文が警告 `W1003` から `E0002` に変わります。

   変換では、次の 2 つに注意します。
   - 引数を分解する `match`（`\() -> …` の本体を包む、`MatchOrigin::LambdaDestructuring` のもの）は、制御文と数えません。数えると、先頭に `do!` のある本体の `while` の中の `break` が、`E1023` にならずに受理されます。
   - 後ろに文のある `return` を含む本体は、計算として読みません。計算では、`return` の後ろの文も `Combine` で実行されるからです。

4. **D**: 右辺の照合は、`Bind` のあるビルダーに候補がないときだけ、`BindReturn`・`Bind2`・`MergeSources` の最初の引数とも照合します。結果の型の照合には、`Zero` の後に `BindReturn` と `Bind2` を足します。先に `Bind` だけで探すので、今受理される本体の選び方は変わりません。展開に `Bind` が要る本体（`let!` が 2 つなど）は、`computation builder 'Plan' does not define 'Bind'` になります。

5. **検査の時間**: 2 と 3 の「試しに検査し、失敗したら別の読み方で検査し直す」は、そのまま書くと、入れ子の本体で時間が段数の指数になります。失敗した読み方を、本体の位置・期待する型・`return` とループの文脈の組で `Checker` に記録し、同じ組では二度と試さないようにします。次の 2 つの形で確かめます。記録がない試作では、`tsuzuri check` が 13 段で 2.3 秒と 11.8 秒でした。記録を足すと、20 段で 0.12 秒以内でした（今のコンパイラは 0.05〜0.10 秒）。
   - `{ do Debug.print "x"; let _v: IO<unit> = { … }; Debug.print "y" }` の入れ子
   - `Maybe<i64>` を返すローカル関数の入れ子。どの段も、最後が `if n > 0 then` の中の `let!` と `return`、`else` の中の内側の関数の呼び出し

6. 回帰テストを足します。
   - `tests/computations.rs`: B の 9 つの位置と 3 つの型、C の表、受け入れ条件の 2 つの「今と同じ」プログラム、D。D1 に合わせて `entry_value_after_bare_do_statements` の最後の検査を変える。
   - `tests/fixtures/computations/Main.tz` と `tests/computations.mjs`: A の `named` と `bare`、B の `Maybe<Maybe<i64>>`、C の `Atomic` の数え上げ、`sum`・`wrap` の値を、native と wasm32 の `-O0`・`-O3` で確かめる。

7. 文書を直します。
   - `docs/language/04-computation-and-concurrency.md`: 「操作と展開規則」の表に `match! … ; C` の行を足す。CTL-034 と CTL-036 に D1 の規則を、選定の説明に C の規則と D の照合を書く。
   - `docs/language/02-io-trap-debug-test.md`: D2 を書く。
   - `spec/rules/CTL.md` の CTL-036 を直し、A と C の規則と適合テストを足す。`docs/architecture/03-frontend-and-types.md` の「コンピュテーション式」も直す。
   - `docs/stability.md` の「既知の例外」: 次の形を書く。
     - 受理から拒否に変わる形: C の `list` と、表の 1・2 行目。利用者のビルダーで、`match!` のアームで使った所有値を後ろの文でも使う本体（`E1012`。名前を書いた形は今も `E1012`）。`Delay` のある利用者のビルダーで、制御文の中にだけ束縛があり、ループが外の可変変数に代入する本体（`E1014`。名前を書いた形は今も `E1014`）。
     - 値か副作用の時点が変わる形: A。`Delay` のない利用者のビルダーでは、`Bind` が継続を呼ばないときも `match!` の後ろの文が評価される。B の `Some None` と `unit` のビルダー。C の表の 3 行目。
   - `tsuzuri-docs` の `computation-expressions.md`（`docs/expressions/` の下）と `io.md`（`docs/stdlib/sys/` の下）を合わせる。

この手順のとおりの試作で、小さい本体 942 個の `tsuzuri check` を修正の前後で比べました。内訳は、B と C の形 209 個、制御文の中の `do!` の前後に 52 種類の文を置いたもの 208 個、`match!` のアームと後ろの文が同じ値を使うもの 342 個、最後の `if`・`match` の前にループと代入を置いたもの 135 個、注釈・借用・再帰と組み合わせたもの 48 個です。受理から拒否に変わったのは、C の表の 1・2 行目の形の 4 個だけでした。`examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` と `tests/conformance/` の合わせて 596 個のプログラムでは、`tsuzuri check` の終了コードと診断が 1 つも変わりませんでした（実行の結果は比べていない）。`suite_frontend` は 635 個のうち 634 個が通り、残りの 1 つは D1 で変える `entry_value_after_bare_do_statements` です。`tests/computations.mjs`・`tests/control.mjs`・`tests/io.mjs` も通りました。

## 受け入れ条件

- [x] A の `Main.tz` が、`named` と `bare` の両方で `[120, -1, 500]` を表示する（native と wasm32 の `-O0`・`-O3`、`--backend fast`）。空の配列を渡すと、どちらも `[500]` になる。
- [x] B の `half` のプログラムが `3 -1` を表示する。9 つの位置と `Maybe`・`Result`・`IO` のすべての組み合わせが、`do` を消したものと同じく受理される。早期リターンのある形も受理される。
- [x] `Maybe<Maybe<i64>>` を返す `do assert (n >= 0)` と `return None` の関数の値が `None` になる。`Timed.tc` があっても、`greet "Ann"` は `hello Ann` と `welcome back` だけを表示する。
- [x] C の `Main.tz` が、5 行目の `IO.puts "done"` の位置の `E1003` になる。`do! IO.puts "done"` に変えると受理され、`list` を呼ぶだけでは何も表示せず、`do!` で実行したときに `1`・`2`・`done` を表示する。
- [x] C の表の各行が「正しい動作」の欄のとおりになる。波かっこで囲んでも、1 行で書いても同じになる。
- [x] D の `Main.tz` が `44 in 5 hours` を表示し、`Plan.tc` から `Return` を消しても同じになる。`let!` が 1 つと `return` だけの本体も受理される。
- [x] C の表の 3 行目の形で、`if` の前に `let mut` の変数とそれに代入するループがあっても、`IO { … }` と同じく、実行のたびに計算される。
- [x] 次のプログラムが、今と同じように受理される。`unreachable_line` の警告 `W1003` も残る。

```text
def add :: i64 -> Maybe<i64> -> Maybe<i64> = \n m ->
    if n > 0 then
        let! x = m
        return x + n
    else
        None

def early :: i64 -> Maybe<i64> -> Maybe<i64> = \n m ->
    if n < 0 then return None
    else
        let! x = m
        return x + n

def greet :: bool -> IO<unit> = \ok ->
    if ok then
        do! IO.puts "a"
    else
        IO.pure ()

def first :: i64 -> Maybe<i64> -> Maybe<i64> = \n m ->
    match n with
    | 0 ->
        let! x = m
        return x
    | _ -> None

def find :: ref [i64] -> i64 -> Maybe<i64> = \xs n ->
    for x in xs do
        if x == n then
            do! IO.puts "found"
            return Some x
    None

def only_do :: unit -> IO<unit> = \() ->
    do Debug.print "x"

def unreachable_line :: i64 -> i64 = \n ->
    if n > 5 then
        return 1
        Debug.print "never"
    if n > 3 then
        do! IO.puts "large"
    n
```

- [x] 次のプログラムが、今と同じように、標準出力に `large` と `1 10 true 6`、標準エラー出力に `zero a` と `a` を表示する。

```text
def log :: Maybe<i64> -> own string -> Maybe<i64> = \m label ->
    match! m with
    | 0 -> Debug.print $"zero {label}"
    | _ -> ()
    Debug.print label
    return 1

def sum :: own [i64] -> Maybe<i64> -> Maybe<i64> = \xs m ->
    let mut total = 0i64
    for x in xs do
        total = total + x
    if total > 3 then
        let! k = m
        return k + total
    else
        let! k = m
        return k

def wrap :: i64 -> Maybe<i64> -> Maybe<Maybe<i64>> = \n m ->
    if n > 0 then
        let! x = m
        return Some x
    else
        return None

def count :: i32 -> i32 = \limit ->
    let mut n = 0
    for i = 1 to 3 do
        n = n + i
    if n > limit then
        do! IO.puts "large"
    n + 10;
    n

def main :: unit -> i32 = \() ->
    let a = Maybe.or (-1) (log (Some 0) "a")
    let b = Maybe.or (-1) (sum [1, 2, 3] (Some 4))
    do! IO.puts $"{a} {b} {Maybe.is_none (wrap 0 (Some 1))} {count 3}"
    0
```

- [x] A の `Each.tc` に `Return`・`Zero`・`For` を足したビルダーでも、上の `sum` と同じ形の関数（型は `own [i64] -> own [i64] -> [i64]`）が受理され、`sum [1, 2, 3] [4]` の値が今と同じ `[10]` になる。
- [x] `IO<unit>` を返す関数の、`do! IO.pure ()` の次の `while true do` の中の `break` が、今と同じ `E1023` になる。
- [x] 「進め方」5 の 2 つの入れ子の本体の `tsuzuri check` の時間が、段数の指数で増えない（20 段で 1 秒以内。今のコンパイラは 0.05〜0.10 秒）。
- [x] `cargo nextest run --locked --test suite_frontend` と、`node tests/computations.mjs target/debug/tsuzuri`、`node tests/control.mjs target/debug/tsuzuri`、`node tests/io.mjs target/debug/tsuzuri` が通る。

## 対象外

- `do!` のある本体で、オペランドのない `return` が次の行を読む誤り。GD39 で直す。
- `while let` の展開。GD25 で直す。
- `wrap` のような関数で、`let!` のない枝の `return None` を、`Maybe { … }` と同じ `Some None` にすること。今の値を警告なしに変えることになる。
- 名前を書いた `Maybe { … }` の中の、普通の `match` のアームに `let!` や `return` を書けるようにすること。今も拒否され、仕様は約束していない。

## 追加の調査結果（2026-12-24）

HEAD `f9bf9498` のコンパイラ（`2026.12.22+stable.1`、macOS arm64 の native）で確かめました。`src/computation.rs` は `53d32133` から変わっていません。

### D の続き: `return!` の値も、`Bind` のあるビルダーとだけ照合される

D と「進め方」4 は、束縛の右辺だけを扱います。次の `Bag` には `BindReturn`・`Bind2`・`MergeSources` もないので、「進め方」4 を実装しても拒否されたままです。

```text
// Bag.tc
record Bag { items: [i64] }

def Yield :: i64 -> Bag = \v -> Bag { items: [v] }

def ReturnFrom :: own [i64] -> Bag = \vs -> Bag { items: vs }

def Combine :: own Bag -> own Bag -> Bag = \a b -> Bag { items: Array.append a.items b.items }
```

```text
// Main.tz
def bare :: unit -> Bag = \() ->
    yield 1
    return! [2, 3]

def main :: unit -> i32 = \() ->
    do! IO.puts $"{(bare ()).items.length}"
    0
```

- 実際の結果: `tsuzuri run Main.tz` は、`-O0` でも `-O3` でも、`[2, 3]` の位置の `E1018`（`no computation builder has a Bind operation for this value; use an explicit builder or a type annotation`）になります。
- 期待する結果と根拠: `3` です。本体を `Bag { … }` で囲むと `3` を表示します。`docs/language/05-control-and-expressions.md` の 95 行は、暗黙コンピュテーション式の文の位置では「`return`・`return!` は従来どおりビルダー操作（`B.Return`・`B.ReturnFrom`）として解釈されます」と書いています。
- 原因: `implicit_nonbinding_sequence` の `return!` の処理（2661〜2687 行）は、値の型を `implicit_source_builder`（2152 行）に渡し、`Bind` の最初の引数と照合します（2110 行）。今のビルダーの `ReturnFrom` の引数の型は調べません。別のビルダーの `Bind` に一致すると、`B.Return (別のビルダー { return! 値 })` に展開します。
- 同じ原因のほかの形:

| 形 | 今 | 正しい動作 |
| --- | --- | --- |
| `Bag` に `Bind :: i64 -> own (i64 -> Bag) -> Bag` を足し、`let! a = 5i64`、`yield a`、`return! [2, 3]` と書く | 同じ `E1018` | `3` |
| `if c then` の枝が `return! [2, 3]`、`else` の枝が `yield 1`（`c` は `true`） | 同じ `E1018` | `2` |
| `Return` と `ReturnFrom` がどちらも `own [i64]` を取る `Tag` の本体が `return! [2, 3]` で、`Bind` が `own [i64]` を取る別のビルダー `Arr` がある | 警告なしに `Tag.Return` が呼ばれる | `Tag.ReturnFrom` が呼ばれる |
| `Return` が `i64`、`ReturnFrom` が `own Maybe<i64>` を取る `Par` の本体が `return! Maybe.Some 42i64` | `Return` の引数の `E1003` | `Par.ReturnFrom` が呼ばれる |

### 「進め方」4 への追加

`return!` の値のビルダーは、次の順に決めます。`let!` などの束縛の右辺の探し方は変えません。

1. 今のビルダーの `ReturnFrom` が次の 3 つを満たせば、`B.ReturnFrom` に渡す。
   - 最初の引数の型が、型変数だけではない。
   - 期待する結果の型に、まだ決まっていない型変数がない（`Inference::is_open` が偽）。
   - 最初の引数の型が値の型と、結果の型が期待する結果の型と、同時に一致する。`implicit_candidates` と同じ試しの単一化で調べる。
2. 満たさなければ、今と同じく `Bind`（と「進め方」4 で足す操作）で探す。
3. 候補が 1 つもなければ、`B.ReturnFrom` に渡す。型の合わない値は `E1003`、`ReturnFrom` のないビルダーは `computation builder 'Bag' does not define 'ReturnFrom'` の `E1018` になり、`Bag { … }` と書いた本体の診断と同じになる。

1 の 3 つの条件は、別のビルダーの値を `Return` で包む今の正しい本体を変えないためのものです。たとえば `Return` が `own 'a`、`ReturnFrom` が `own Maybe<'a>` を取って `Wrap<'a>` を返すビルダー `Wrap` で、`Wrap<Maybe<i64>>` を返す `return! Some 1i64` は、今は `Wrap.Return` を呼びます。引数の型だけを調べる規則を試すと、この本体は `E1003` になりました。型変数だけの引数を除くことは、CTL-033 も「構造が明確に定まった入力型は型変数のみの汎用入力よりも優先度が高く評価され」と定めています。

この規則をソースの複製に当てると、上のすべての形が正しい動作になり、`suite_frontend` の 635 個、`tests/computations.mjs`、`tests/control.mjs` が通りました。「進め方」1〜4 と同時には試していません。

文書は、04 章の選定の説明（CTL-033）にこの順を足し、`docs/stability.md` の「既知の例外」に表の 3 行目（呼ばれる操作が変わる形）を足します。回帰テストは `tests/computations.rs` に足します。

### 追加する受け入れ条件

- [x] 上の `Main.tz` が `3` を、表の 1・2 行目の形が `3` と `2` を表示する（native の `-O0`・`-O3`）。
- [x] 表の 3・4 行目の形で `ReturnFrom` が呼ばれ、ビルダー名を書いた本体と同じ値になる。
- [x] `Bag` を返す本体の `return! true` が `E1003`、`Bag.tc` から `ReturnFrom` を消したときの `return! [2, 3]` が `does not define 'ReturnFrom'` の `E1018` になる。
- [x] 次の本体が、今と同じ値になる。
  - `IO<Maybe<i64>>` を返す `do! IO.puts "x"` と `return! Some 1i64` は、`Some 1` を持つ `IO` になる。
  - `Maybe<i64>` を返す `let! x = m` と `return! Some (x + 1)` は、`m` が `Some 1` のとき `Some 2` になる。
  - `Bind` が `own Box<'a>`、`Return` と `ReturnFrom` が `own 'a` を取るビルダー `Box` で、`Box<Maybe<i64>>` を返す `return! Some 1i64` は、`Box.Return` を呼ぶ。
  - 上の `Wrap` の `return! Some 1i64` は、`Wrap.Return` を呼ぶ。結果の型の注釈がないラムダ `\() ->` の本体 `let! x = Wrap { value: Some 1i64 }` と `return! Some (x + 1)` の型も、`Wrap<Maybe<i64>>` のままである（`Wrap` は `record Wrap<'a> { value: Maybe<'a> }`）。

## 実装と検証（2026-12-25）

- 変更ファイル:
  - `src/check.rs`: `Checker` に `at_function_body`・`suppress_implicit_control_at`・`failed_implicit_trials`（`CheckerWatermark` 対象外でロールバックをまたいでキャッシュ）を追加。
  - `src/closures.rs`: ラムダ本体検査の直前に `self.at_function_body = true;` を設定（1 行）。
  - `src/check/checker_expr.rs`: 新規フィールドの初期化、`Checker::expression` での消費および `computation::try_implicit_control_expr` の呼び出し。
  - `src/computation.rs`:
    - A: `lower_implicit_binding` で、非標準ビルダーの `match!` の後ろに文が続く場合に `match_binding` + `delay` + `Combine` で展開。
    - B: `has_only_plain_returns(body, allow_do)` と `check_implicit_inner` で、一意ビルダーがある本体でも束縛のない無修飾 `do` 本体を先に通常ブロックとして試行（非関数の `unit` 位置を除く、D1）。
    - C: `try_implicit_control_expr`・`expr_to_computation_block`・`try_io_direct` を追加し、インデントブロックの `unit` 注釈付き文も含む `is_statement_binding` で制御文内の束縛を検出して表の試行順で処理。`MatchOrigin::LambdaDestructuring` と `return` 後の文がある本体は除外し、`failed_implicit_trials` でメモ化。
    - D / D-cont: `implicit_candidates` で `Bind` 不在時に `BindReturn`・`Bind2`・`MergeSources` を補完し、`result == true` に `BindReturn`・`Bind2` を追加。`return!` は閉じた期待結果型と型変数のみでない第 1 パラメータが現在のビルダーの `ReturnFrom` に一致するとき優先し、なければ既存の `Bind` 探索、候補 0 件なら `ReturnFrom` へ渡す。
  - `tests/computations.rs`: D1 に合わせて `entry_value_after_bare_do_statements` を更新し、`gd38_implicit_body_builder_selection_and_return_from`（A・B・Timed・Each sum・C・D・D-cont・20 段入れ子メモ化）を追加。
  - `tests/std_name_ledger.rs`: `src/computation.rs` の `check_implicit_inner` と `try_implicit_control_expr` の `IO` 判定エントリを登録。
  - `tests/conformance/CTL/CTL-036-bare-do-builder-result.tz`・`spec/rules/CTL.md`・`spec/README.md`: CTL-036 の適合テストとルール記述を更新。
  - 文書章ファイル: `docs/language/04-computation-and-concurrency.md`・`docs/language/02-io-trap-debug-test.md`（D2）・`docs/architecture/03-frontend-and-types.md`・`docs/stability.md`（集約ファイルはバッチトレイン統合後に `node scripts/gen-docs.mjs` で再生成）。
- 検証コマンドと結果:
  - `cargo fmt --all -- --check`: ok
  - `cargo clippy --workspace --lib --bins -- -D warnings`: ok
  - `node scripts/check-spec.mjs --write` / `node scripts/check-spec.mjs --require-markers`: `ok (273 active, 28 retired, 286 tests)`
  - `cargo test --locked --test suite_frontend -- computations`: `44 passed; 0 failed`（`gd38_implicit_body_builder_selection_and_return_from` を含む）
  - `cargo test --locked --test suite_stdlib -- std_name_ledger`: `6 passed; 0 failed`
  - `node tests/computations.mjs target/debug/tsuzuri`: `-O0`・`-O3` 各 71 件、3 traps、定数スタック ok
  - `node tests/control.mjs target/debug/tsuzuri`: `711 cases` native/WASM `-O0`/`-O3` ok
  - `node tests/io.mjs target/debug/tsuzuri`: native/WASM `-O0`/`-O3` ok
  - `node scripts/conformance.mjs target/debug/tsuzuri --rule CTL-036`: `2 tests, 2 ok, 0 failed`
- 逸脱・補足:
  - 初期実装で `is_statement_binding` が `annotation.is_none()` のみを許容していたため、`layout_block` 由来の `annotation: Some(unit)` を持つインデント文を見逃していたが、テスト実行で検出して `unit` 注釈も許容するように修正済み。
  - `tsuzuri-docs`（別リポジトリ）の更新対象: `docs/expressions/computation-expressions.md`、`docs/stdlib/sys/io.md`（D2）。
