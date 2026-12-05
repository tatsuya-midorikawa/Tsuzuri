## コンピュテーション式

F# の [computation expressions](https://learn.microsoft.com/ja-jp/dotnet/fsharp/language-reference/computation-expressions) と同様に、
Tsuzuri はユーザー定義の操作群を通じて、変数束縛、短絡評価、要素列挙、遅延計算などのモナド的・制御的計算の合成ルールを柔軟にカスタマイズできる機構を備えています。
`Builder { ... }` の構文における `Builder` は、**`Builder.tc` のファイル名（ビルダーモジュール名）** を指します。
これは実行時の動的オブジェクトやローカル変数の識別子ではなく、コンパイル時に静的に解決されるモジュール名です。
同名のローカル変数が同一スコープに存在していたとしても、ビルダーの静的解決が狂うことはありません。
なお、`.tz` ソース内に同名の関数群を並べるだけではビルダーモジュールとして認識されず、`.tc` ファイルとして定義する必要があります。
ビルダーの `.tc` に `@alias name` を宣言すると、小文字の別名 `name { ... }` でも同じビルダーを呼べます（[ビルダーの別名](#ビルダーの別名alias)）。

例えば、恒等モナドを表す `Identity.tc` は、以下のように通常の多相関数を並べるだけで極めて自然に定義できます。

```text
def Return :: 'a -> 'a = \value -> value

def ReturnFrom :: 'a -> 'a = \value -> value

def Bind :: 'a -> ('a -> 'b) -> 'b = \value next -> next value

def Zero :: unit = ()
```

これを利用する `Main.tz` は以下のように記述できます。

```text
Identity {
    let! first = 20
    let! second = 22
    do! Identity {}
    return first + second
}
```

`Bind` の第 1 引数や戻り値は必ずしも同一の型である必要はありません。配列、リスト、独自のレコード型、あるいは関数型などを活用し、`Bind` が継続クロージャを呼び出すか否か、何回反復呼び出しを行うか、どのような引数を引き渡すかを実装コードによって完全に制御できます。
標準ライブラリの `Maybe` ビルダーおよび `Result` ビルダーは、計算が失敗した時点で後続の継続呼び出しを即座に短絡（スキップ）します。`examples/computations/Main.tz` には標準の `Result` ビルダーを活用した実践的なサンプルコードが用意されています。
ビルダーを構成する各操作は通常の関数としても直接呼び出すことが可能であり、`def` における型変数、トレイト制約、およびカリー化の利点をそのまま享受できます。
使用されていない操作や補助関数であっても、ビルダー宣言のコンパイル時に厳密な静的型検査を受けます。

```text
let answer: Result<i64, string> = Result {
    let! first = Ok 20
    let! second = Ok 22
    return first + second
}
match answer with
| Ok value -> value
| Error _ -> -1
```

標準の `Maybe` および `Result` ビルダーは、`Bind`、`Return`、`ReturnFrom`、`Zero`、`Combine`、`Delay`、`Run`、`For`、`While` の各操作を完全実装しています。
途中で `None` や `Error` が発生した場合は、後続の `let!`、`do!`、ループ反復、および `Combine` の実行が安全に短絡されます（`Result` におけるエラー型はブロック全体で同一である必要があります）。
空のビルダー本体や `else` 節を省略した `if` 式は、`unit` の成功値（`Maybe.Zero() = Some ()`、`Result.Zero() = Ok ()`）として安全に処理されます。
結果値を生成する `return` は本体ブロックの末尾に配置します。`For` は `Copy<'a> => ['a]` の固定長配列のみを受け取り、
通常の言語構文である `for…in` による非 Copy 要素の借用反復とは動作契約が異なる点に留意してください。なお、Rust のような `?` 演算子や暗黙のエラー型変換は言語仕様として存在しません。
コンピュテーション式における `return` は関数からの早期脱出（early return）ではなく、成功を表すモナド値の構築構文です。早期中断のセマンティクスは、`Bind` や `Combine` が失敗値を受け取った際に継続クロージャの呼び出しを意図的に放棄することによって実現され、`Result` は最初に発生した `Error` をそのまま結果として返却します。
失敗発生位置より前方に記述された通常の `let` 束縛や副作用を持つ `unit` 式が勝手にスキップされることはなく、それらの式で発生した言語トラップが自動的に失敗値へと丸め込まれることもありません。
`do!` 式が要求する成功ペイロード型は `unit` に限定されます。なお、`Maybe` と `Result` の相互変換を行いたい場合は、
`Maybe.to_result error value` または `Result.to_maybe value` を明示的に呼び出してください。

### ビルダーの別名（`@alias`）

`.tc` のトップレベルに `@alias name` と書くと、そのビルダーを `name { ... }` と小文字でも呼べます。
別名はビルダー名のもう 1 つの綴りであり、展開、型検査、生成される IR はビルダー名を書いたときとまったく同一です。
TZ13 で `Async` を削除したので、標準ライブラリのビルダーで別名を宣言するものはありません。別名は利用者のビルダーのための機能です。

```text
@alias identity

def Return :: 'a -> 'a = \value -> value

def Bind :: 'a -> ('a -> 'b) -> 'b = \value next -> next value
```

```text
let upper = Identity { let! value = 42; return value }
let lower = identity { let! value = 42; return value }
```

宣言の規則です。

- `@alias` は `.tc` のトップレベルに 1 行で書き、名前は同じ行に置きます。`def` などの宣言と順序を問わず並べられ、1 ファイルに複数の別名を宣言できます。ドキュメントコメントは前置できません。
- `.tz` と `.tt` に書くと `E1018` です。
- 名前は小文字の ASCII で始まる識別子です。ビルダー名は `.tc` のファイル名で、モジュール名は常に大文字で始まるため、別名がビルダー名と衝突しません。大文字で始まる名前はモジュール名や型名と区別できないので使えません。予約語と、`finally`、`is`、`namespace`、`of`、`try`、`using`、`where` も使えません。同じファイルで同じ名前を 2 回宣言することもできません。これらの違反は `E0002` です。
- 別名は、宣言したビルダーの名前が見える場所で使えます。同じ名前空間、`using` した名前空間、標準ライブラリのビルダーはどこからでも見えます。`::` の後ろに小文字の識別子は続けられないため、名前空間を前置した別名の綴り（`Ns::alias`）はありません。

解決の規則です。

- `name { ... }`（空本体の `name {}` を含む）の `name` は、まずビルダーのモジュール名（名前空間付きでも）として解決し、当たらなければ別名として解決します。別名は利用者のビルダー、標準ライブラリのビルダーの順に探し、同じ層で見えるビルダーが 1 つならそれを使います。複数あれば `E1004` で、ビルダー自身の名前（`Acme::Tools::Parser { ... }`）で選びます。`using` した 2 つの名前空間に同じ名前のビルダーがあっても、別名は宣言したビルダーを選び、両方が宣言していれば `E1004` です。
- 別名の意味を持つのは `{` の前の位置だけです。値、型、モジュール修飾の位置では通常の識別子のままで、同名のローカル変数があってもビルダーの解決は変わりません。`identity.Return` は `E1002` です。`Identity.Return` と書きます。`name { field: value }` はこれまでどおりレコードリテラルです。本体が空の `name {}` は、別名があれば別名が先に選ばれ、同名の（小文字の）空レコードがあっても変わりません（`Name.tc` と空レコード `Name` の関係と同じ）。
- どのビルダーにも別名にも当たらない小文字の `name { ... }` は `E1018` で、`@alias name` の宣言を案内します。本体が空の `name {}` も、その名前のレコードがなければ同じです（あれば空のレコードです）。例外は TZ12 と TZ13 で削除した `task { ... }`（`removed_task_expression`）と `async { ... }`（`removed_async`）で、利用者のビルダーに当たらなければ `E1040` です。`Async { ... }` も、利用者のモジュール `Async` がなければ `E1040` です（[非同期計算（Async）](#非同期計算async)）。
- opt-in の std モジュール（D-40）がビルダーの別名を宣言すれば、その別名の語がソースにあるときにもモジュールを読み込みます（`stdlib::OPT_IN` の `aliases`）。今は別名を宣言する std モジュールはありません。opt-in のモジュールの宣言を利用者の裸の名前から隠す規則は、別名には適用しません。

### ビルダー名を省略した本体

関数の本体ブロック、通常の式ブロック、および `Main.tz` のトップレベルにおいては、明示的なビルダー名を前置することなく、直接 `let!`、`do!`、`match!`、`return`、`yield` を記述できます。
これは `main` 関数専用の特殊ルールではなく、引数を持つ通常の関数、private 関数、別モジュールの関数、ジェネリック関数、再帰関数、`\value ->` 無名ラムダ式、`let` で宣言されたローカル関数、型クラスのデフォルトメソッドおよびインスタンス実装、ならびに `.tc` の補助関数に至るまで、完全に統一された同一の推論ルールが適用されます。
なお、トップレベルの名前付き関数を宣言する際は従来どおり明示的な `def` シグネチャが必須です（エントリーポイントの `main` も同様であり、型シグネチャを勝手に省略できる例外ルールは存在しません）。
明示的に `Builder { ... }` と記述した場合は、従来どおり単一の指定ビルダー操作へと静的に展開され、その挙動が変更されることはありません。
また、感嘆符を伴わない素の `do expression` は単なる `unit` 型の通常式であり、モナド計算を実行する `do! expression` とは明確に区別されます。

```text
let! line = IO.readln ()
let! value = line
do! IO.writeln value
```

上記のトップレベルコードのエントリーポイント型は、推論によって `IO<Maybe<unit>>` となります。まず `IO` アクションが実行されて 1 行を読み取り、その結果が `Some` であった場合にのみ後続の標準出力書き込みを実行します。
読み取り結果が `None`（EOF 等）であった場合は残りの文の実行を短絡し、全体の `IO` アクションの結果として安全に `None` を保持します。計算結果を明示的に取得したい場合は、
`def read_and_echo :: IO<Maybe<unit>>` のように名前付き関数として定義し、呼び出し側で `IO` の実行結果に対してパターンマッチを行ってください。
なお、実行ドライバーはトップレベルの `IO` 結果の値をコンソールにダンプすることなく安全に解放し、内部の戻り値が `None` や `Error` であった場合であっても、プログラムの正常な計算結果としてプロセス終了コード 0 を返します。
エラーメッセージを標準エラー出力へ表示したり特定の終了コードでプロセスを終了させたりしたい場合は、エントリーポイント側で明示的なエラーハンドリングを記述してください。

<!-- rule: CTL-033 -->
使用するビルダーの選定は、ソースコード上の構文名ではなく、コンパイル時に解決された式の静的型と公開操作シグネチャに基づいて決定論的に行われます。
本体式が要求する期待結果型（戻り値型）から一意に確定する場合はそのビルダーが採用され、未確定の場合はブロック内の最初の `bind` 式の右辺型から推論されます（式で終わるトップレベルのコードでは、最初の `let!`・`do!` より前に `while`・`for`・`if` 文があっても、その束縛が `IO` であればそれらも記述順にその場で直接実行されます。一方、`do!` や `return` で終わるトップレベルや戻り値型の無いラムダなどビルダーで組み立てる計算では、最初の束縛より前に制御文を置くと `E1018` となります）。
各 `bind` の位置においても右辺式の型が検査され、現在のビルダーの型シグネチャに自然に適合するものが優先されます。構造が明確に定まった入力型は型変数のみの汎用入力よりも優先度が高く評価され、同一優先度で複数の候補ビルダーが競合した場合や、適合する候補が 1 つも存在しない場合は静的解決エラー `E1018` となります（宣言順序などの不安定な基準で勝手に選定されることはなく、型注釈の付与または明示的なビルダー名の指定が要求されます）。
ブロックの先頭に記述された通常の `let` 束縛や副作用を持つ `unit` 式も、選定されたビルダーの `Delay` の内側へと正しく配置されるため、`IO` などの遅延アクションが実際に実行されるまで不要に先行評価される心配はありません。
なお、ビルダーによるモナド合成を必要とせず、単に `do` 文と末尾の `return` 式のみで構成されたブロックは、通常の `unit` 式列と最終結果式として自然に最適化されます。

<!-- rule: CTL-034 -->
裸の `do expr`（`!` なし）は、`unit` 型の通常式を文として実行するだけで、束縛ではありません。
式で終わるトップレベルのコードに裸の `do` があっても、`let!`・`do!`・`match!`・`return!`・`and!` の束縛が無ければ、最後の式は `do` の無い同じコードと同じく入口の値になり、
[トップレベルの結果式の表示と終了コードの規則](#アプリケーションのエントリーポイント)がそのまま適用されます（`let n = 41` / `do Debug.print "x"` / `n + 1` は `42` を表示します。最後の式が `IO` の値であれば 1 回実行されます）。
最後の式の型が `unit` の場合と、`unreachable ()` のように型が決まらない場合は、その式を `unit` の文として扱い、入口の値は `()` です。
最後の文が `do expr` の場合、その文は値になりません。`do` のオペランドは `unit` でなければならず、`do 42` で終わるコードは `E1003` です。最後の式の値の位置（ブロックの結果、`if` の枝、`match` の腕）にある本体が `do expr` で終わる場合、最後の式は全体が `unit` の文として検査されます（その `do` のオペランドも、ほかの腕・枝も `unit` でなければなりません）。
最後の式が `match` で、その腕が `do`・`do!` を含む本体である場合、腕の本体は記述した位置でそのまま実行されます。
ただし、腕に期待される型がビルダーの型に決まっている場合（先の腕が `IO<unit>` の値である場合など）は、上の選定規則どおりそのビルダーの計算になり、末尾の通常式は `unit` に限られます。
結果が `unit` の操作（`Zero` など）を持つビルダーがあるプロジェクトでは、`unit` の腕の本体はそのビルダーが組み立てます。

<!-- rule: CTL-035 -->
結果の型が決まらない本体（結果の型の注釈がないラムダの本体、`let` の値のブロック、期待する型の無い `if` の枝や `match` の腕）にも、同じ規則が適用されます。
束縛が無ければ、裸の `do` の後の最後の式が本体の値になります（`let f = \() ->` / `let n = 41` / `do Debug.print "x"` / `n + 1` の `f ()` は `42` です）。
最後の式の型が、その式を検査する時点で決まっていない場合（型の未定の引数をそのまま返す `\x -> …` の `x` など）は、`unit` の文として扱います。値を返すには、引数か結果の型を注釈してください。
束縛を持つ本体（ビルダーで組み立てる計算）の末尾の通常式は、従来どおり `unit` に限られ、暗黙の `return` はありません。

<!-- rule: CTL-036 -->
ビルダー名を省略した本体に裸の `do expr` が含まれ、かつ制御文の内部を含めて束縛やビルダー操作（`let!`・`and!`・`do!`・`match!`・`return`・`return!`・`yield`・`yield!`）が一切無い場合、`if`・`if let`・`while`・`for` 文を含むかそれらで終わる本体であっても、通常のブロックとして直接実行されます（`do` を外した本体と同一の型・値・制御フローとなり、分岐や末尾の `do expr` には `unit` オペランド制約が維持されます）。制御文の内部または後続に束縛やビルダー操作を含む本体は対象外であり、ビルダーが確定しなければ従来どおり `E1018` です。

<!-- rule: CTL-037 -->
結果型が確定している直接実行本体（関数本体、型注釈付きブロック、条件分岐の枝、`do!` を含む直接実行トップレベル等）が裸の `do expr`（`!` なし）で終了する場合も、`expr` は `unit` 型の文として検査され、本体の型は `unit` となります。非 `unit` のオペランド（例: `do 42`）はオペランド位置で `E1003` となり、本体の値として受理しません。

性質の異なる複数のビルダーによる計算結果を暗黙に平坦化したり、`None` と `Error` をプログラマに無断で相互変換したりすることはありません。
特別な合成操作を持たない通常のビルダー同士の組み合わせにおいては、外側のビルダーの `Return` に対して内側の計算結果がそのまま渡されるため、例えば `Maybe<Result<T, E>>` のようにソースコードの記述順序に従った自然な入れ子構造が維持されます（内側が遅延計算である場合は遅延セマンティクスもそのまま保持されます）。
同一ビルダー内における連続した `bind` 処理は従来どおり機能し、短絡評価の有無や継続の呼び出し回数は各ビルダーの `Bind` 実装の仕様に従います。

`IO` や独自の遅延ビルダーは、任意の公開操作 `Using` を定義することで、異なる種類の計算を透過的に合成・統合できます。
外側のビルダーを `B`、右辺式のビルダーを `M` とした場合、コンパイラは `M` の `Bind`、`Return`（該当時は `BindReturn` や `Bind2`）、`Delay`、および `Run` を利用して `source : (A -> R) -> S` という型のアクションを自動合成し、それを `B.Using source (value -> rest)` へと引き渡します。
標準ライブラリの `IO` ビルダーにおける `Using` のシグネチャは以下のとおりです。

```text
def Using :: (('a -> 'b) -> 'c) -> ('a -> IO<'b>) -> IO<'c>
```

`IO.Using` は、`IO` アクションが実際に実行されたタイミングでのみ `source` を呼び出し、`source` 内部で継続クロージャが呼び出された場合に限り後続の `IO` を実行します。
これにより、自然な `IO<Maybe<T>>` や `IO<Result<T, E>>` の合成計算が実現され、独自の失敗値、要素列挙、および継続の呼び出し回数が完全に尊重されます。
コンパイラは特定の union バリアント名やビルダー名をハードコードしておらず、ユーザー定義ビルダーにおける `Using` も通常の静的型検査および所有権検査を受けます。
`Using` が宣言されているにもかかわらず型シグネチャが合致しない場合は型エラーとして厳密に報告され、別の合成ロジックへ勝手にフォールバックすることはありません。
本機能は、あらゆるモナド同士を無原則に同一の型へ自動平坦化するような危険な暗黙変換を提供するものではありません。

並列バインド構文 `and!` は、グループの先頭の右辺式からビルダーを選定し、後続の右辺式もそのビルダーの `MergeSources` または `Bind2` 操作に対して型適合する必要があります。
すべての右辺式が左から右の順序で厳密に評価されるルール、グループ内における束縛変数名のスコープ可視性、ならびに型注釈や `mut` 修飾子の規則は、明示的なビルダー構文と完全に同一です。
`match!` 構文は、選定された `Bind` の継続クロージャの内部で通常の `match` 式を実行します。戻り値をそのまま伝播させる `return!` においても、暗黙のエラー変換が行われることはありません。
再利用可能な継続クロージャの内部へ排他借用参照をキャプチャすること、および借用参照の生存期間を不当に延長しようとする操作は、一貫して安全にコンパイルエラーとなります。

### 操作と展開規則

ビルダー操作の関数名は大文字と小文字が厳格に区別されます。以下の説明において `B` は解決されたビルダーモジュール、
`C` は同一ビルダーの構文木として再帰的に脱糖（展開）される後続部分を表します。
また `delay(C)` は、ビルダー内に `Delay` 操作が定義されている場合は `B.Delay (u -> C)` へとラップし、定義されていない場合は `C` そのものとして扱われます（ここで `u` はコンパイラが自動生成する未使用の `unit` 引数です）。

| 記述構文 | 脱糖（展開）先の関数呼び出し |
|---|---|
| `let x [: T] = value; C` | 通常のローカル変数束縛の後に後続式 `C` を評価 |
| `let! x [: T] = value; C` | `B.Bind value (x -> C)`（型注釈 `T` は抽出された値に対して適用） |
| `do! value; C` | `B.Bind value (u -> C)`（継続クロージャの入力型は `unit`） |
| `return value` / `return! value` | `B.Return value` / `B.ReturnFrom value` |
| `yield value` / `yield! value` | `B.Yield value` / `B.YieldFrom value` |
| 空の本体、末尾の通常束縛や通常式 | `B.Zero()`（通常式は `unit` 型に限定） |
| `if condition { C1 } else { C2 }` | 通常の言語構文の `if` 式によって選択された分岐のみを評価 |
| `if condition { C }` | 省略された `else` 節として `else { B.Zero() }` を自動補完 |
| `C1; C2` | `B.Combine C1 (delay(C2))`（通常の束縛や通常式、bind は上記ルールに準拠） |
| `for pattern in values do C` | `B.For values (\element -> pattern をマッチ分解して C)` |
| `while condition do C` | `B.While (u -> condition) (B.Delay (u -> C))` |

コンピュテーション式全体は外側から `delay(C)` でラップされ、ビルダーに `Run` 操作が定義されている場合はさらに `B.Run (delay(C))` として実行されます。
`Delay` と `Run` はそれぞれ個別に定義を省略することが可能です。ただし、`while` ループ構文を使用する場合は、ビルダー内に `While` と `Delay` の双方が定義されていることが必須となります。
`Delay` が返却する値の型は本体式と同一の型であっても構いませんし、遅延クロージャ（`unit -> 'a`）や専用のレコード型であっても構いません。
例えば `Delay : (unit -> 'a) -> (unit -> 'a)` として引数のクロージャをそのまま返却し、`Run` を定義しない構成にしておけば、
呼び出し側が明示的に引数 `()` を渡して実行するまで内部の評価が一切行われない遅延計算を極めて簡潔に構築できます。
`Combine` の第 2 引数、`Run` の入力引数、および `While` の本体引数には、この `Delay` の評価結果が渡されます。

`Zero` は引数を取らない値または関数です。`def Zero :: unit` や `fn Zero = ()` として定義可能ですが、
仮引数を持つ `unit -> unit` は 1 引数の関数型シグネチャとなるため、空の本体に対して適用しようとすると引数不一致エラーとなります。
それ以外の代表的な操作シグネチャとしては、`Bind : M -> (T -> N) -> N`、`Return : T -> M`、
`Combine : M -> D -> M`、`For : S -> (T -> M) -> M`、
`While : (unit -> bool) -> D -> M` が挙げられます（ここで `M`、`N`、`D`、`S` は説明用の型名であり、言語仕様として特別な型コンストラクタやランタイムプロトコルが予約されているわけではありません）。
実際のシグネチャと使用箇所の文脈は、通常の Hindley-Milner 型推論によって厳密に整合性が検証され、暗黙の型変換は行われません。
要求される操作がビルダー内に定義されていない場合は `E1018` エラー、引数や戻り値の型不整合は通常の型エラーとして報告されます。
なお、`ReturnFrom` などに対してコンパイラが勝手に恒等関数実装を補うような暗黙のフォールバックは行われません。

### 構文・評価順序・所有権

コンピュテーション式内の各文はセミコロン `;` または改行によって区切られます（末尾のセミコロンは省略可能です）。
`return` および `return!` は各本体ブロックや条件分岐の末尾にのみ記述可能であり、外側の関数から抜け出す早期リターン構文ではありません。
`yield` および `yield!` は 1 つのブロック内に複数回記述可能ですが、それらを結合するためにビルダー内に `Combine` 操作が定義されている必要があります。
暗黙の `return` や `yield` は存在せず、最終結果として `42` を返したい場合は `return 42` のように明示記述します。
`for` および `while` はカスタムビルダー内部の文法としてのみ提供されており、言語の通常式ブロックにループ構文を追加するものではありません。
`For` 操作が受け取るコレクション `values` は配列型に限定されず、そのビルダーが定義する `For` の第 1 引数型によって柔軟に決定されます。
`if` の条件式や `for` の列挙式にレコードリテラルや別のコンピュテーション式を記述する場合は、曖昧性を避けるため丸括弧で囲む必要があります。
同一ブロック内の `let` の右辺式、`return` の引数式、および通常の無名ラムダ式の本体は通常の言語式として扱われ、
そこへ外側のビルダー文脈が自動的に持ち越されることはありません（内側でモナド計算を行いたい場合は、明示的な `Builder { ... }` または暗黙の推論本体をネストして記述します）。

`Name { field: value }` の構文はレコードリテラルを構築します。空の波括弧を持つ `Name {}` は、同一プロジェクト内に `Name.tc` が存在する場合は空のコンピュテーション式、存在しない場合はフィールドを持たない空レコードとして解釈されます（別モジュールに定義された同名の空レコードを明示したい場合は `Module.Name {}` と修飾します）。ビルダーの別名の `name {}` も、同名の空レコードより先に空のコンピュテーション式として解釈されます。
なお、ビルダー名 `Builder` と開始波括弧 `{` は同一行に配置する必要があります。

脱糖されたコードは、通常の静的な関数呼び出しと無名ラムダ式へと純粋に変換されます。呼び出し対象関数の解決、各実引数の左から右への評価順序、
条件分岐の短絡評価、数値演算のトラップ、所有権の移動、および借用検査の規則は通常コードとまったく同一に維持されます。
ビルダー内に `Delay` が定義されていない場合、`Combine` の第 2 引数は通常の正格評価によって即座に実行されます。
短絡評価や遅延評価を行いたいビルダーは必ず `Delay` を定義し、`Combine` 内部で渡された遅延クロージャを必要に応じて呼び出すように実装してください（なお、`Delay` が定義されていても、その実装自身が即座に内部クロージャを呼び出す実装になっている場合は遅延評価にはなりません）。

生成される継続クロージャや遅延本体は、通常の再利用可能なファーストクラス関数値です。外部の所有変数をキャプチャした場合は Copy または move となり、クロージャ自身の複製は独立したキャプチャ環境のスナップショットとなります。共有借用参照の生存期間も通常の借用ルールに従って厳密に検査されます。
`let! mut x` の記述は生成された継続クロージャの内部でローカル変数を可変宣言するのみであり、後続の `let!` や `do!`、あるいは `Delay` の境界を越えて外部の可変変数を複数のクロージャ間で共有する機能ではありません。
可変参照 `ref mut` を継続クロージャ内へキャプチャする行為は、データ競合を防ぐため `Capture` 制約によって安全に拒否されます。
そのため、外部の可変カウンタをキャプチャしてインクリメントするような F# 風のミュータブルな `while` ループを記述することはできません。
借用参照を戻り値として返す `Bind` についても、対象値と継続クロージャの双方が借用入力を要求する場合は、言語の借用寿命規則によって安全に拒否されます。
なお、生成される関数呼び出しや無名ラムダ式の構文木に対してもコンパイラの再帰深度上限が適用され、過度に巨大な式ブロックは構文エラー `E0002` となります。

### コンピュテーション式の性能

型検査および所有権検査が完了した後、呼び出し先がコンパイル時に静的に確定しており外部スコープへ脱出しない継続クロージャは、コンパイラによってインラインの直接呼び出しワーカー関数へと高度に特殊化されます。
一時的なキャプチャ環境は呼び出し元のスタックフレーム上に直接配置され、キャプチャされた所有変数を単に読み取るだけであれば、所有権を親スコープで生存させたまま内部的に借用ポインタを渡すことで、環境オブジェクト、配列、および文字列の不要なディープコピーを完全に排除します。
また、外部から観測不可能な 1 回限りの Copy 値の受け渡しについても、メモリコピーではなくスタック上の所有領域のポインタ移動へと最適化されます。
これらはコンパイラ内部の安全な表現最適化であり、関数値が独立したスナップショットを持つという言語セマンティクスや、プログラマが記述したコードに対する借用チェッカーの検証結果を歪めることはありません。
関数の戻り値として返却される配列など、独立した所有権が真に必要なケースにおけるディープコピーは確実に維持されます。

この最適化パスは、特定のビルダー名や数学的なモナド則をあらかじめ仮定することなく、実際に定義された関数の本体コードと呼び出し箇所の文脈を解析して自律的に適用されます。
継続クロージャを複数回呼び出す `Bind`、独自の遅延・実行ロジックを持つ `Delay`／`Run`、短絡評価、評価順序、数値演算のトラップ、および配列の境界検査は完全に維持されます。
また、通常の高階関数、パイプライン演算子 `|>`、ならびに配列やリストの初期化関数に対しても、同一の最適化インライン化パスが適用されます（なお、生成される関数オブジェクトの内部 ABI、ならびに外部公開される C 言語／WASM の ABI が変更されることはありません）。

一方、クロージャが関数の外部スコープへ脱出する場合、呼び出し先が動的にしか定まらない場合、キャプチャした所有変数を内部で消費・上書き置換する場合、あるいは借用参照を外部へ返却する場合などは、安全のために従来のヒープ確保を伴う所有環境へと自動的にフォールバックします。後続の引数がクロージャの所有者を変更する可能性がある場合も、呼び出し対象を先行評価して取得した安全な環境スナップショットが保持されます。
コードサイズの爆発的な肥大化を抑止するため、自動生成される特殊化ワーカー関数の最大数は 1,024 個までに制限されており、これを超える箇所はコンパイルエラーではなく通常の安定したフォールバック経路によってコード生成されます。
これはコンパイラ内部の最適化予算であり、ビルダーの宣言数の制限ではありません。
予算内に収まるプログラムは、ワーカーを要求された順に出力します。予算を使い切るプログラムは、2 回目の出力で、関数とその関数が参照する関数（束縛ごとのラムダなど）を深さ優先の順に出力し、各関数のワーカーをその直後に出力します。
予算で完成できる分の連鎖（`let!` の連なりなど）は全体が直接呼び出しになり、残りの連鎖は最初から通常の経路になります。要求順に出力すると、すべての連鎖が途中で打ち切られて間接呼び出しが残りました（[測定](benchmarks.md#抽象化コストの除去pr032026-10-16)）。

任意のユーザー実装が常に最速になるという保証ではありません。ビルダー自身のアルゴリズム・
必要な結果領域の確保・逃げる関数値のコピーも費用に含まれます。
大きな反復には LLVM `-O3` を使い、同じ意味の手書き版と比較してください。
再現手順・測定範囲・限界は [性能測定](benchmarks.md#コンピュテーション式の比較) に記載します。

`match! value with | pattern -> computation` 構文は、ビルダーの `Bind` 操作に渡される継続クロージャの内部で通常の `match` 式を実行するコードへと展開されます。対象式は厳密に 1 回だけ評価され、`None` や `Error` などによって継続クロージャが呼び出されなかった場合は、いずれのマッチ節も実行されることなく短絡終了します。
パターン記述、ガード条件式、網羅性の静的検証、および所有権の移動規則は通常の `match` 式と完全に同一です。各マッチ節の内部において `return` や `let!` を自由に使用できます。

```text
let result = Maybe {
    let! left = Some 20
    and! right = Some 22
    return left + right
}
Maybe.get result
```

並列バインド構文 `and!` は、単純な識別子を束縛する `let!` に後続して記述します。`mut` 修飾子や型注釈を付与することが可能ですが、同一のバインドグループ内における重複した変数名の束縛は `E1001` エラーとなり、他の束縛式の右辺から同一グループ内の他の束縛変数名を参照することはできません。
すべての右辺式は左から右の順序で 1 回ずつ評価された後、ビルダーの `MergeSources` 操作によって左結合で結合され、最終的に `Bind` へと引き渡されます。右辺式の評価自体は失敗値の発生によって途中で短絡されることはなく、評価中に発生した言語トラップが巻き戻されることもありません。
使用するビルダー内に `Bind2` 操作が定義されており、かつグループがちょうど 2 つの束縛と末尾の `return` 式のみで構成されている場合は、効率的な `Bind2 left right (\first second -> result)` へと直接展開されます。それ以外の構成では `MergeSources` 操作が必須であり、未定義の場合はコンパイルエラー `E1018` となります。
単純な単一の `let!` と末尾の `return` 式のみで構成されたブロックについては、ビルダー内に `BindReturn` 操作が定義されている場合に限りそれが優先して使用されます（未定義の場合は通常の `Bind` と `Return` の組み合わせに展開されます）。型シグネチャが不一致の場合は通常の型エラーとなり、別の展開経路へ暗黙にフォールバックすることはありません。
これらの操作はビルダーモジュール側で自由に定義されるものであり、コンパイラは数学的なモナド則や演算の代数的同値性を恣意的に仮定しません。標準ライブラリの `Maybe` および `Result` ビルダーはこれら 3 つの操作を完全実装しており、`Result` においては左側の `Error` が優先して返却されます。
`Delay` が定義されている場合におけるブロック全体の遅延評価、環境キャプチャの制約、および外部の可変変数の捕捉禁止ルールは従来どおり適用されます（なお、`and!` 構文は構文レベルの並列バインドを提供するものであり、tzroutine を自動的に起動したり並列化したりするものではありません）。
キーワードの `use` および `try` は大域的な予約語ではありません。計算式内における `use` および `use!` は、[利用者定義の解放](#利用者定義の解放drop) で解説したとおりレキシカルスコープに基づくデストラクタ呼び出し（Drop 型に対する `drop` メソッドの実行）を行います。一方 `try`、`with`、`finally` はビルダーの操作へ展開される構文ではなく、`Result` 型の値を安全に構築する独立した言語式です（詳細は後述の [検査付き算術と例外](#検査付き算術と例外) を参照してください。言語レベルのスタック巻き戻し機構は存在しません）。
なお、カスタム演算子の定義、暗黙の `yield`、高階型（HKT）、および動的なビルダーオブジェクトの生成は現時点で導入されていません。

## 並列実行

CPU のコアを使う処理は、データ並列の `Parallel.*`（[データ並列 API](#データ並列-api)）、借用を子に貸す `Routine.scope`（[共有状態と Routine.scope](#共有状態と-routinescope)）、軽量な実行単位の `tzroutine { ... }`（[tzroutine](#tzroutine)）と、待ち合わせと受け渡しの型（[同期の型（TZ06）](#同期の型tz06)、[取り消しと ErrGroup（TZ07）](#取り消しと-errgrouptz07)、[Channel](#channel)、[DataChannel](#datachannel)、[Atomic / Mutex](#atomic--mutex)）で書きます。自動並列化はありません。

TZ12 で、コールドな一回実行のタスク `task { ... }`、型 `Task<T>`、`Task.run`・`Task.parallel`・`Task.parallel_results`・`Task.scope` を言語から削除しました（仕様のルール TSK-001〜TSK-010 は廃止）。これらを書いたプログラムは `E1040` です。

| 書いたもの | kind | メッセージ | help | 書き換え |
|---|---|---|---|---|
| `task { … }` | `removed_task_expression` | `'task { }' was removed` | `run the work directly, or spawn it with 'tzroutine { ... }' and wait with WaitGroup or a Channel` | 本体をその場で実行する。並行に走らせるなら `tzroutine { … }` で起動し、`WaitGroup` か `Channel` で待つ |
| 型 `Task<T>` | `removed_task_type` | `the type 'Task' was removed` | `return the value directly; to run work concurrently, use 'tzroutine { ... }'` | `T` の値をそのまま返す |
| `Task.run` | `removed_task_api` | `'Task.run' was removed` | `call the work directly` | 仕事を直接呼ぶ |
| `Task.parallel` | `removed_task_api` | `'Task.parallel' was removed` | `use Parallel.init or Parallel.map for data parallelism, or tzroutines with a WaitGroup` | `Parallel.init n (\i -> …)` などのデータ並列、または tzroutine と `WaitGroup`（結果は `Mutex<Vec<T>>` か `Channel` で集める） |
| `Task.parallel_results` | `removed_task_api` | `'Task.parallel_results' was removed` | `use ErrGroup: ErrGroup.go for each job and ErrGroup.wait for the first error` | `ErrGroup`。`ErrGroup.wait` が返すのは完了の時刻で最初の誤りで、入力の添字が最小の誤りとは限らない |
| `Task.scope shared count f` | `removed_task_api` | `'Task.scope' was removed` | `use Routine.scope, which takes the same arguments` | `Routine.scope shared count f`（同じ型と引数） |

- 確かな修正案を持つのは `Task.scope` だけで、`tsuzuri fix` が `Routine.scope` に書き換えます。ほかの書き換えは、実行の時機（コールドなタスクとホットな tzroutine）や結果の受け取り方が変わるので、修正案を持ちません。
- `task` は予約語ではなく、普通の識別子です（`let task = 1`、`def task :: …`）。`task { … }` の形は、`@alias task` を宣言した利用者のビルダーが見えるときはそのビルダーの計算式で（[ビルダーの別名](#ビルダーの別名alias)）、見えないときは `E1018` ではなく `E1040` です。
- `Task` も予約された名前ではありません。利用者のモジュール `Task`（`Task.tz`）、型 `Task`、名前空間やディレクトリの `Task` は普通の名前として解決し、その `Task.run` などは利用者の定義を呼びます。`E1040` になるのは、`Task.run`・`Task.parallel`・`Task.parallel_results`・`Task.scope` と型の `Task` が、どの定義にも解決しないときだけです。見えるモジュール `Task` があれば、そこにない `Task.run` は、ほかのモジュールと同じ `E1002` です（E18）。`std::Task.run` も `E1040` です。

### 並列区間と寿命

`Parallel.*` と `Routine.scope` は同期のフォーク・ジョインです。呼び出しは、すべてのチャンク（`Routine.scope` では、すべての子と、子が起動した tzroutine）が終わってから戻り、結果は添字の順に並びます。入力配列と `shared` への借用は呼び出しの間に閉じ、呼び出しが戻ったあとにチャンクや子が走り続けることはありません。チャンクと子の開始と完了の順は未規定です。`Parallel.*` のコールバックの中で起動した tzroutine は、呼び出し元の境界に属し、`Parallel.*` の呼び出しはそれを待ちません（境界が待ちます）。

`tzroutine { … }` は評価した時点で起動し（ホット）、終わりを待つのは `main`・`export` の 1 回の呼び出し・`test` の 1 件・`bench` の 1 回の計測の境界です（[tzroutine](#tzroutine)）。境界の途中で終わりを待つには `WaitGroup`（`wait`・`go`）を、子の結果を受け取るには `Channel` を、`Result` を返す仕事の最初の誤りを受け取るには `ErrGroup`（`go` と `wait`。`with_context` の `Context` は最初の誤りで取り消されます）を使います。引数の式と捕捉は、言語仕様どおり左から右の順に正格に評価されます。`and!`、デタッチ（待たれない実行単位）、スレッド ID の取得、回復可能な並行の例外はありません。

tzroutine の捕捉と、`Routine.scope`・`Parallel.*` の結果には、参照型（`ref T`・`ref mut T`）を含められません。配列やリストの中の参照と、関数値の環境の中の借用も拒否されます（`E1013`、`values that move to another tzroutine or thread must be owned; ... contains a reference`）。所有値を捕捉し、本体の中だけで借用を作ることは自由です。`Rc`／`Rc.Weak` とそれを持つ値は所有値でも `Send` でないため、tzroutine へ持ち込めません（`E1013`、`values that move to another tzroutine or thread must be Send; ... holds an Rc or Rc.Weak, ...`）。複数の tzroutine で共有するときは、tzroutine ごとに `Arc.share` した `Arc` を持ち込みます。`Arc<T>` は `T` が `Send` かつ `Sync` のとき `Send` です（[Rc / Arc](#rc--arc)）。
型変数は `Send` かどうか分からないので、`Send` を求める操作（`Parallel.*`、`Routine.scope` の結果、`Mutex.create`、`DataChannel.bounded`、`Channel.make`、`dyn (C, Send)` への `Dyn.of`）を本体に持つジェネリック関数は、その要求を制約として持ち続け、使う型ごとに検査します。`Sync` と同じ扱いです。関数が `Send<'a>` を書いていなくても、`'a` を `Rc<i64>` で使えば `E1013` です。`DataChannel.bounded` や `Mutex.create` を包んだ関数を通しても、`Rc` を運ぶチャンネルや `Mutex` は作れません。利用者が `def need :: Send<'a> => 'a -> i64` のように書いた制約も、同じく使う型ごとに検査されます。型変数に型引数を適用した型（高カインドの型変数 `'f` の `'f<i64>`、型構築子の一部の適用）も、まだ分かっていない型として同じに扱い、`'f` に `Holder` が決まった使用箇所で `Holder<i64>` を検査します（`Rc` を持つ `Holder<'a>` は `E1013`、`Send`・`Sync` を求めない関数は影響を受けません）。
関数値は、その環境に借用が含まれていないことが静的に証明できる場合に限り、tzroutine へ捕捉したり、`Routine.scope`・`Parallel.*` の結果として返したりできます。高階関数の引数として渡された未知の関数値は借用を保持している可能性があるため、そのまま tzroutine へ捕捉することは保守的に禁止されています（`E1013`。静的な名前付き関数を直接呼ぶか、必要な所有データを明示的に渡してください）。
Copy 型の配列や関数値を捕捉するときは、既存の所有権規則に従って独立した複製が作られるため、大きなデータの捕捉には相応のコピーの費用がかかります。

### 共有状態と Routine.scope

`Routine.scope shared count callback` は、`Routine.scope : (Sync<'s>, Send<'a>) => ref 's -> i64 -> (ref 's -> i64 -> 'a) -> ['a]` の型を持ちます（TZ11。TZ12 で削除した `Task.scope` と同じ型・引数・借用の規則・診断です）。共有借用 `shared` を子どもたちに貸し、`callback shared index` を `index = 0 .. count - 1` の各値で 1 回ずつ、子ごとに 1 つの tzroutine（`tsuzuri_tz_scope_run`）で呼びます。
呼び出しは、すべての子どもと、子どもが起動した tzroutine が終わってから戻り、結果は `index` の順に並びます。`count` が 0 のときは空配列で、負のときは結果配列の確保でトラップします（`allocation size overflow`）。
`shared` は呼び出しの間だけ貸す借用なので、tzroutine の捕捉と違い、外の値を持ち込まずに共有できます。スコープは境界ではなく、子どもが作るタイマーは呼び出し元の境界のものです。

- `shared` の型は `Sync` でなければならず、満たさない型は `E1013`（`tzroutines and threads can share only Sync values; ... is not Sync`）です。共有する関数値の環境が借用を保持するか、環境を所有値と証明できないとき（引数で受け取った未知の関数値など）は、`E1013`（`Routine.scope can share only values with proven owned environments`）です。名前を付けた値でも、`ref (\x -> ...)` のように一時値として直接渡した値でも同じで、一時値が保持する借用は、その環境が保持する借用として数えます。`Parallel.map_ref` などの入力配列の要素も同じ規則です（`parallel input elements must have proven owned environments`）。
- `callback` は借用を持った環境を捕捉できません（`E1013`、`parallel callbacks and values cannot retain borrowed environments`）。共有したい値は引数の `shared` で受け取ります。
- 結果は `Send` の所有値で、`shared` を返せません（`E1013`）。
- `Routine.scope` は、ほかの並列 API と同じく、引数をすべて渡して直接呼びます（部分適用や関数値化は `E1013`、`parallel operations must be fully applied directly`）。
- 子どもは tzroutine なので、`Channel`・`DataChannel`・同期の型で互いを待てます。待つ子どもの数に上限はなく、`TSUZURI_MAXPROCS=1` でも終わります。全員が待ちに入って誰も起こせないときは、TZ01 の判定が報告し、`Routine.scope` の呼び出しの位置でトラップします。
- 子どもの中で `Parallel.*`・`Routine.scope`・`tzroutine { }` を使えます。
- tzroutine を起動するので、`pure def` の中（`E1029`）と `--wasm-feature jspi` のない WebAssembly（`E2000`）では使えません。
- 子どものトラップは、ほかの tzroutine のトラップと同じくプロセス全体の失敗です。

`Sync` は、複数の tzroutine やスレッドが同じ値の共有借用を同時に使ってよいことを表す組み込みの印（メソッドなし）です。共有借用から値を書き換えられる型は、`Atomic<T>` と `Mutex<T>`（と [同期の型（TZ06）](#同期の型tz06)）です（[Atomic / Mutex](#atomic--mutex)）。
`Arc<T>` は `T` が `Sync` のとき `Sync` で、`T` が `Send` かつ `Sync` のとき `Send` です。`Rc`、`copy` でない extern ハンドル、排他参照、`Seq`、GPU のハンドル、`Copy` でない `dyn`、`Owned.Function` は `Sync` ではありません。
`Atomic` と `Mutex` は、関数値に捕捉できません（`E1005`）。関数値は複製されることがあり、複製した `Atomic` や `Mutex` は別のセルになるためです。共有借用 `ref cell` を捕捉するか、`Arc` に入れるか、引数で渡します。

### 実行バックエンドと失敗

ネイティブでは、すべてのプログラムの `Parallel.*` が tzroutine のスケジューラー（`src/runtime/tzroutine.c`）の `tsuzuri_tz_parallel` で走ります（TZ11 で tzroutine を使うプログラム、TZ12 ですべてのネイティブのプログラム）。呼び出し元と、`min(チャンク数, P) - 1` 個（呼び出し元が tzroutine でないスレッドなら `min(チャンク数, P)` 個）の手伝いの tzroutine が、チャンクの添字を atomic な加算で 1 つずつ取ります。
P は `TSUZURI_MAXPROCS`（1〜256。既定はオンラインの CPU 数で、256 まで）です。呼び出し元も自分でチャンクを処理し、そのあと手伝いの終わりを待ちます。tzroutine の呼び出し元は待つ間 P を手放し、tzroutine でないスレッド（`main` のトップレベル、`export` を呼んだホストのスレッド）はそのスレッドで眠ります。
チャンクの分け方、結果、還元の順序、トラップの扱いは、手伝いの数によらず同じです。0 件の呼び出しは手伝いを起動しません。TZ12 より前の常駐スレッドプール（`min(オンラインの CPU 数, 32) - 1` 個のワーカー）はなくなりました。
失敗の領域（`Domain.run`）の中と、`--trap-mode return` で作った export の呼び出しの中では、トラップの frame がそのスレッドのものなので、`Parallel.*` は手伝いを起動せず、すべてのチャンクを呼び出したスレッドで添字の順に走らせます。結果は同じですが、並列には走りません。
極めて短い仕事では、確保・コピー・同期の費用が支配的になり、並列化が速さに寄与するとは限りません。
ネイティブの `Parallel.*`・`Routine.scope`・`DataChannel`・`Mutex` は tzroutine のランタイムを使うので、ツールチェーンは aarch64 か x86-64 の POSIX か Windows でなければなりません（`E2002`、`tzroutine requires a POSIX or Windows toolchain on aarch64 or x86-64`）。Windows でランタイムを含む COFF オブジェクトを直接結合する使い方は未対応で（`E2002`）、実行ファイルを出すか、LLVM IR を出してランタイムを 1 回だけリンクします。
スケジューラーのスレッドや tzroutine のスタックを作れないときは、標準エラーに診断を出してプロセスを終了させ、暗黙の成功扱いにはしません。

WASM ターゲットにおいては、デフォルトでは同一の静的型、所有権セマンティクス、および結果順序を維持したまま、外部ホストインポートを一切必要としない軽量な逐次実行バックエンドが使用されます（`Parallel.*` のチャンクを添字の順に 1 つずつ実行します）。
`build --target wasm32 --wasm-feature threads` オプションを指定してコンパイルした場合に限り、共有メモリ型 WebAssembly Workers による真のマルチスレッド並列処理が明示的に有効化され、`Parallel.*` API に共通のコールバック ABI が使用されます。
この threads 機能は WASM バイナリおよびオブジェクトファイル出力モード専用であり、simd128 機能と自由に併用できます（なおネイティブターゲット、`run`、`check`、ヘッダー出力、および LLVM テキスト出力モードでの指定は `E2000` エラーとなります）。
実行には Node.js 20 以降の `worker_threads` モジュール、ならびに `SharedArrayBuffer` / shared `WebAssembly.Memory` に対応した実行環境が必須となります。必要なホストインポートは `env.memory` および `tsuzuri_threads.spawn_workers` / `worker_ready` です。
実行制御は同梱の Node.js 向けランタイム `src/runtime/wasm-threads.mjs` に定義された `createThreadPool` を通じて行い、`call` による同期実行、および完了時の `close` の await 処理を記述します。最初の並列の呼び出しのときに $\min(\text{CPU コア数}, 32) - 1$ 個のワーカーが生成され、以降の呼び出しで再利用されます。
ワーカー数は 0 〜 31 の範囲で明示指定可能であり、ワーカーの初期化に失敗した場合に勝手に逐次実行の成功扱いにすり替えることはありません（ホスト環境の不備はインスタンス化エラー、ワーカー内でのトラップは呼び出し全体の実行失敗となります）。
各ワーカースレッドには 256 KiB、メインスレッドにはデフォルト 1 MiB のスタック領域が割り当てられ、メモリ上限（デフォルト 16 MiB、`--wasm-max-memory` でカスタマイズ可能）の内部にスタック、静的データ、およびヒープ領域のすべてが収容されます。Node.js ホストはモジュールが要求した `env.memory` の最大ページ数（デフォルト 256 ページ）を起動時に一括確保するため、実行中の動的な `memory.grow` は発生しません。
各関数はスタックフレーム確保直後にスタックポインタの境界を検査し、スタックオーバーフロー時はフレームメモリを使用する前に安全にトラップします（ワーカースレッドのスタックはヒープ領域上に確保されるため、隣接する他のメモリーブロックを不正に上書き破壊することを防ぐためです）。
ホスト側は各ワーカーインスタンスにおいて、エントリポイント `tsuzuri_thread_entry` の呼び出し前にグローバル変数 `__stack_pointer` をスタック上端アドレスに、`tsuzuri_stack_base` および `tsuzuri_stack_top` をスタックの有効範囲へと正しく初期化します（両方が 0 の場合はメインスレッドのスタックを意味するため、範囲が未設定のワーカーは最初の関数呼び出しで安全にトラップします）。
`--emit object` で出力されたオブジェクトファイルを独自にリンクする場合は、これらのグローバル変数、`__stack_pointer`、およびスレッドランタイム関数を忘れずに `--export` してください。
並列の呼び出しが戻るまで、すべてのコールバック関数の完了と結果データの同期公開が確実に待機されます。正常終了時は所有ヒープ領域が完全に回収されます（ワーカースレッドのスタックはプールの寿命に従い、トラップが発生したプールは再利用されずに安全に破棄・クローズされます）。
既定の WASM（tzroutine のランタイムを使わないプログラム）では、`Atomic` は通常の命令、`Mutex` はロックを示す 1 つのフラグになり、`DataChannel` の操作はモジュールの中の IR（満たされない待ちはその場でトラップ）で、import は増えません。`--wasm-feature jspi` で tzroutine を起動するプログラムでは、`Mutex` と `DataChannel` は tzroutine のランタイム（`tzroutine.c` の JSPI 版）のもので、待つのは待つ tzroutine だけです（TZ09）。`--wasm-feature threads` では、`Atomic` は WASM の atomic 命令になります。`Mutex` と `DataChannel` も使えます（ロックの語と待ちは共有メモリの atomic 命令と `memory.atomic.wait32` で、スレッドごとの状態はインスタンスごとの WebAssembly のグローバルです。ホストのグルーは変わりません）。`Routine.scope` は tzroutine を起動するので、`--wasm-feature jspi` のない WebAssembly では `E2000` です。`--freestanding` では、`Mutex`・`DataChannel`・`Parallel.*`・`Routine.scope` は `E2000` です（`--freestanding cannot use tzroutine: ...`）。`Atomic` はランタイムを使わないので通ります。
extern 関数を使用するワーカーには同一のホスト環境定義が必要であり、`createThreadPool` の `importsModule` が各インスタンス用の `createImports({memory, workerId, data})` を返却します。
なお Web ブラウザ環境で動作させる場合は、HTTP レスポンスヘッダーに `Cross-Origin-Opener-Policy: same-origin`（COOP）および `Cross-Origin-Embedder-Policy: require-corp`（COEP）を設定して cross-origin isolation を有効化し、専用の Web Worker ホストスクリプトを別途用意する必要があります（Node.js 用のホストコードをそのままブラウザ環境へインポートすることはできません）。
`Parallel.*` と `Routine.scope` は、ネイティブでも WASM でも同期の呼び出しであり、GUI の UI スレッドやブラウザのイベントループを空ける非同期 API ではありません。ネイティブで待ち時間のあいだにほかの計算を進めるには、tzroutine を使います（[tzroutine](#tzroutine)）。ホストのイベントループに計算を預ける仕組みはありません（[非同期計算（Async）](#非同期計算async)）。
チャンク・子・tzroutine の内部で発生した言語トラップ、メモリ不足、および無限ループに関する規則は通常式とまったく同一であり、
失敗時におけるスタックの巻き戻し、捕捉された所有変数の後始末、およびほかのチャンクや tzroutine の強制キャンセルは保証されません。
すべてが正常に終了した場合、使用されたすべての所有メモリは漏れなく回収され、ガベージコレクションに依存することのないメモリ管理が達成されます（`Arc` で共有した値は、最後の所有者を解放した tzroutine がその場で解放します）。

## tzroutine

<!-- rule: TSK-011 --> <!-- rule: TSK-012 --> <!-- rule: TSK-013 --> <!-- rule: TSK-014 --> <!-- rule: TSK-015 --> <!-- rule: TSK-031 -->

`tzroutine { body }` は、ブロックを新しい tzroutine（専用のスタックを持つ軽量な実行単位。Go の goroutine に相当）として起動し、`()` を返す式です（TZ02、D-61）。`tzroutine` は直後が同じ行の `{` のときだけの文脈キーワードで、ほかの位置では識別子です。

- **型**: 本体は型 `unit` の通常のブロックで、ほかの型は `E1003` です。`let!`・`do!` は関数の本体と同じく IO をその場で実行し、`let` は改行でも終わります。`return` は関数の本体と同じ扱いです。式の型は `unit` です。
- **捕捉**: 所有値はムーブ、Copy の値は複製で、捕捉は `Send` でなければなりません（`Rc` などは `E1013`。規則の詳細は [並列区間と寿命](#並列区間と寿命)）。借用（`ref`、借用した関数の環境）の捕捉は `E1013`、ムーブした値の外での使用は `E1012`、外の `let mut` への代入は `E1014`、本体から外のループへの `break`・`continue` は `E1023` です。`pure def` の中では `E1029`、`const` の初期化では `E1026` です。
- **評価**: `tzroutine { … }` を評価すると捕捉を環境へ移し、tzroutine を作ってから次の式へ進みます。親の続きと子の本体の間に順序はありません。本体はちょうど 1 回走り、使わなかった捕捉は本体の終わりに 1 回だけ drop されます。本体のトラップはプロセス全体の失敗です。`Parallel.*` のコールバックの中で起動した tzroutine は呼び出し元の境界に属し、`Parallel.*` の呼び出しはそれを待ちません。ネイティブの `Mutex.with_lock` は tzroutine のロックなので（TZ06。TZ12 からすべてのネイティブのプログラム）、その中で `Routine.yield` や待つ操作を呼べます（TZ05 まではトラップ）。
- **終了の待ち**: 実行ファイルの `main`（トップレベルのコード、`def main`、IO の入口）、`export def` の 1 回の呼び出し、`tsuzuri test` の 1 件、`tsuzuri bench` の 1 回の計測は、その中で起動した tzroutine（孫を含む）がすべて終わるまで戻りません。待つのは本体が戻った直後で、トップレベルの最後の式の値はその前に計算され、待った後に表示されます。全員が待ちに入れば、ランタイムが `Tsuzuri runtime: all tzroutines are asleep - deadlock! (<n> waiting: <理由>, ...)` を書いてトラップします。
- **`Routine`**: 組み込みのモジュール。`Routine.go :: own Owned.Function<unit, unit> -> unit`（所有する関数を新しい tzroutine で 1 回呼び、drop する）、`Routine.yield :: unit -> unit`、`Routine.count :: unit -> i64`（生きている tzroutine の数 + 1）、`Routine.max_procs :: unit -> i64`、`Routine.cpu_count :: unit -> i64`、`Routine.with_locked_thread :: (unit -> 'a) -> 'a`（TZ08。関数の間、呼んだ tzroutine をその OS スレッドに固定する。固定する先は呼んだ OS スレッドで、tzroutine の中ではワーカーのスレッド。プロセスのメインスレッドへは移さない。固定された tzroutine が待つと OS スレッドも眠り、P はほかのスレッドへ渡る。tzroutine でないスレッドと WebAssembly では関数を呼ぶだけ。Cocoa の物体を扱う本体には、固定と autorelease pool を兼ねる `ObjC.with_autorelease_pool` を使う。[Objective-C のクラスとメッセージ送信](#objective-c-のクラスとメッセージ送信)。Windows の Win32 UI スレッドは、ファイバーではない通常の OS スレッドでありコールバックが P の再取得を行わず `main` 終了まで同一スレッドを維持するため、`main` のトップレベルで実行することを既定として推奨する。なお `main` スレッドの既定スタック予約は MSVC リンカーで 1 MiB、同梱 MinGW で 16 MiB である。`Routine.with_locked_thread` 内で Win32 UI を実行する場合は tzroutine のファイバーのスタック（既定 1 MiB 予約、`TSUZURI_TZROUTINE_STACK_KIB` で全 tzroutine の予約サイズを変更可能）上で動作するため、`CoInitializeEx` と `CoUninitialize` は `with_locked_thread` の関数内で対にして完結させる。W28）、`Routine.scope :: (Sync<'s>, Send<'a>) => ref 's -> i64 -> (ref 's -> i64 -> 'a) -> ['a]`（TZ11。TZ12 で削除した `Task.scope` と同じ型・借用の規則・診断で、子ごとに 1 つの tzroutine。子は待ってよく、呼び出しは子と子が起動した tzroutine の終わりを待って結果を添字の順に返す。スコープは境界でなく、子のタイマーは呼び出し元の境界のもの。tzroutine を起動するので `pure` の中と WebAssembly では使えない）。
- **`MainThread`**（M09）: 組み込みのモジュール（std のファイルを持たない予約モジュール。利用者の `MainThread.tz` は `E1011`）。`MainThread.post :: own Owned.Function<unit, unit> -> unit`（所有する関数をプロセスのメインスレッドで 1 回呼ぶよう予約してすぐ戻り、呼んだ後に drop する）、`MainThread.after :: i64 -> own Owned.Function<unit, unit> -> unit`（少なくとも `d` ナノ秒後に同じことをする。`d` が 0 以下なら `post` と同じ）、`MainThread.is_current :: unit -> bool`（呼んだスレッドがプロセスのメインスレッドか）。どのスレッド（`main`、tzroutine、コールバック、export を呼んだホストのスレッド）からも呼べ、メインスレッドから呼んでもその場では呼びません。同じスレッドからの `post` は投入の順に、`after` は期限の順に呼ばれます（同じ期限どうしの順は決めません）。投入した関数が呼ばれるのは、メインスレッドがメインのディスパッチキューを処理するとき（`[NSApp run]`、`CFRunLoopRun`、`dispatch_main`）だけです。Tsuzuri の待ち（`Channel.recv`・`Time.sleep`・境界の終わりの待ち）はキューを処理しません。捕捉は `Owned.function` の規則（Send）に従い、効果は `task`（`post`・`after` は `alloc` も）で、`pure def` の中では `E1029` です。
  - 境界: 投入した関数は静的コールバック（W12）と同じ規則で呼ばれます。`main` の間は `main` の境界に属し、中で起動した tzroutine は `main` の終わりで待たれます。`main`・`test`・`bench` の境界の本体が返った時点で残っている投入は、呼ばずに投入の順に drop します（捕捉した値の `Drop` は 1 回だけ走り、境界の待ちはその後です）。それより後の `post`・`after` は、呼んだスレッドでその場で drop します。飽和して来ない期限（`dispatch_time` が `DISPATCH_TIME_FOREVER` に丸める遅延）はキューに積まず、境界の終わりの drop を待ちます。ライブラリ出力（`--emit object`・`shared`・`llvm`・`bitcode`）では、投入はプロセスの寿命の間残り、ホストの run loop が呼びます。
  - target: `check` はどの target でも受け入れます。`build`・`run`・`test`・`bench` は macOS（`aarch64-apple-darwin`）だけで、ほかの native の target は `E2002` `platform_unsupported_api`（`--emit llvm` を除く）、WebAssembly は `E2000` `wasm_main_thread_unsupported` です。`--trap-mode return` と `--freestanding` とは組み合わせられません（`E2000` `option_conflict`）。ランタイムは `src/runtime/mainthread-darwin.c` です。投入した関数は自前の待ち行列に置き、メインのキューには行列を処理する呼び出しだけを積みます（投入には多くて 1 つの `dispatch_async_f`、期限にはいちばん早い期限のための `dispatch_after_f`）。投入はまとめて順に呼び、呼ばれている関数が新しく投入したものは次の回に回します。境界の終わりには残った記録をすべて解放するので、メインスレッドがキューを処理しないプログラム（投入する `bench`）でも、投入ごとのメモリは残りません。`MainThread` を使わないプログラムの IR・C の単位・出力は変わりません。
  - W19 との関係: `post`・`after` に `Owned.function (\() -> …)` でじかに渡した関数は、効果 `pinned`・`main_thread` を持っていてもかまいません（メインスレッドは 1 つの固定したスレッドです）。その辺は効果を呼んだ側へ運ばないので、tzroutine から UI のハンドルに触れる処理を投入できます。別の場所で作った `Owned.Function` の値を渡す形は、関数値として検査されます。
  - 規律: メインスレッド（`main` やメインスレッドのコールバック）で `Channel.recv`・`Time.sleep`・`WaitGroup.wait` を待つと run loop が止まります。処理は tzroutine で行い、結果を `post` で戻します。`[NSApp terminate:]` は `exit()` を呼び、境界の待ちも `Drop` も走らないので、`applicationShouldTerminate:` で取り消して run loop を戻し、`main` を返します。周期の処理は `after` を投入し直します（`Time.after_func`・`Timer`・`Ticker` はワーカーで発火します）。
- **共有の `Anchor`**（M09）: `Anchor.create_shared :: (Send<'a>, Sync<'a>) => own 'a -> Anchor.Shared<'a>`、`Anchor.shared_token :: ref Anchor.Shared<'a> -> i64`、`Anchor.read_shared :: (ref 'a -> 'b) -> i64 -> Result<'b, Anchor.Error>` は、どのスレッドからでも引ける預け先です。`Anchor.read` は作ったスレッド以外では `WrongThread` を返しますが、`read_shared` はランタイムに参加していないホストのスレッド（GCD のワーカー、完了ハンドラー）からも読めます。値は置き換えられません（状態を変えるなら `Mutex`・`Atomic`、tzroutine へ渡すなら `Channel` を値に入れます）。エラーは `Stale`（解放済み・偽の鍵）と `WrongType`（値の型が違う、またはスレッドの `Anchor` の鍵）だけで、共有の鍵を `Anchor.read`・`Anchor.update` に渡しても `WrongType` です。所有者 `Anchor.Shared` を drop すると以後の読み取りは `Stale` になり、値は読み取りが残っていなければその場で、残っていれば最後の読み取りの終わりに（その読み取りのスレッドで）drop されます。`Anchor.detach_shared :: own Anchor.Shared<'a> -> i64` は所有者を手放して鍵を返し、値は `Anchor.release_shared :: i64 -> bool` が鍵で解放するまで残ります（所有者のある預け先と、解放済みの鍵には `false` を返して何もしません）。結果の型の規則（`E1013` `anchor_result_retains_borrow`・`anchor_value_retains_borrow`）、`--trap-mode return`・`--freestanding` との組み合わせの拒否は `Anchor` と同じです。
- **`Parallel` の実行（TZ11、TZ12）**: ネイティブのすべてのプログラムで、`Parallel.*` のチャンクは `tsuzuri_tz_parallel` が呼び出し元と `min(チャンク数, P) - 1` 個（呼び出し元が tzroutine でないスレッドなら `min(チャンク数, P)` 個）の手伝いの tzroutine に配ります（結果・チャンクの分け方・トラップは変わらない）。`Domain.run` の中と `--trap-mode return` の export の呼び出しの中では、トラップの枠がスレッドのものなので、すべてのチャンクを呼び出したスレッドで添字の順に走らせます（[実行バックエンドと失敗](#実行バックエンドと失敗)）。
- **実行**: ランタイムは `src/runtime/tzroutine.c` の M:N のスケジューラーです。P の数は `TSUZURI_MAXPROCS`（1〜256、既定はオンラインの CPU 数）、各 tzroutine のスタックの予約は `TSUZURI_TZROUTINE_STACK_KIB`（64〜1048576、既定 1024）で、下端の 128 KiB がガードです。Windows では OS が予約の中にガードを持ち、スタックの溢れはプロセスを `STATUS_STACK_OVERFLOW`（`0xC00000FD`）で終わらせます。例外の `CONTEXT` が 1 ページを超える x64 の機械（拡張状態に AMX を含む機械）では、この終了コードを保つための保証（`CONTEXT` + 1 ページ。確認した機械では 16 KiB）の分だけ、予約のうち使える部分が減ります。tzroutine を起動するプログラムは、すべての関数が大きな frame に stack probe を使います。
- **横取り（TZ10）**: sysmon は、同じ tzroutine を 10 ms 以上走らせている P に横取りを求め（`tsuzuri_tz_preempt_pending`）、求められた tzroutine は全体の実行待ちの列の末尾へ回ります（`Routine.yield` と同じ。値・評価順序・所有権は変わらない）。検査（Phase 1、ネイティブのすべてのターゲット）: tzroutine を起動するネイティブのプログラムの生成コードは、再帰する関数の再帰の呼び出しの前と、重い呼び出し（ランタイム・C ライブラリ・`extern` 関数・再帰する関数、またはそれらを呼ぶ関数）を含むループの後ろへの分岐で求めを読みます（`load atomic monotonic` と分岐）。呼び出しのないループ、インライン展開で消える関数・クロージャだけを呼ぶループ、確保だけを呼ぶループには入れません（ベクトル化と S3 の 3 % の取り決めのため。`docs/benchmarks.md`）。信号（Phase 2、macOS と Linux の実行ファイル）: 求めから 10 ms 応じない tzroutine を `SIGURG` で止めます。止めるのは生成コードの専用のセクション（Mach-O の `__TEXT,__tz_text`、ELF の `tz_text`）の中だけで、すべてのレジスタを保存して戻します。Windows、`--emit object`・`shared`・`bitcode`、`--backend fast`、`tsuzuri test`・`bench` の実行器は検査だけです。tzroutine でないスレッドと `Domain.run` の中は横取りしません。WebAssembly（JSPI）は横取りしません。tzroutine を起動しないプログラムの IR は変わりません。
- **OS を待つ呼び出し（TZ08）**: tzroutine の `extern` 関数の呼び出し（すべて）、`os.c` の OS の呼び出し（`File`・`Dir`・`Process`・`Random`）、標準入出力、`Net.resolve` とソケットを閉じる呼び出し、GPU の装置の呼び出しの間、P は手放せる状態になり、見張りのスレッド（sysmon。最初の spawn で始まる 1 本）が、同じ呼び出しに 20 µs ほど留まった P を取り上げて別の OS スレッドに渡します（Windows では OS のタイマー分解能が巡回間隔の下限となり、Windows 10 1803 以降では高分解能待機タイマー（2026-11-29、Windows 11 10.0.26300 x64 で約 0.5 ms）、それ以前の環境では既定のタイマー周期が下限となるため、下限未満の短時間呼び出しでは P の回収は発生しません。W34）。戻った tzroutine は P を取り戻すか、空いた P を待ちます（`errno` は保つ）。ソケットの準備の待ちは netpoller（macOS は kqueue、Linux は epoll、Windows は `WSAPoll` のスレッド）で、その tzroutine だけが待ちます。時間切れの意味と、待っているソケットを閉じると待ちが終わることは変わりません。呼び出しの中のコールバックと、ホストが呼び出しの中から呼ぶ `export` 関数は、P を取り戻し、ホストの frame を持つ OS スレッドに固定されて走ります（`main` のトップレベルで呼ばれるコールバックは擬似 G 上で動作するため P の回収・再取得を行いません。`sysmon` に P を回収された後のコールバック入口で空き P が存在しない場合は、待機列 `pwait` の先頭に並び `sysmon` を即時起床させて、10 ms を待たずに実行中の P 1 個へ譲渡を要求します。ただし Windows では協調検査を通らないループの tzroutine は譲渡要求に応答しません。W29）。呼び出しの中の M と netpoller で待つ tzroutine がある間は、デッドロックと判定しません。印は tzroutine を起動するネイティブのプログラムの `extern` の呼び出しと、コールバックと export の入口だけで、ほかのプログラムの IR は変わりません。
- **ターゲット**: native の macOS・Linux・Windows（aarch64・x86-64）と、`--wasm-feature jspi` の wasm32（`wasm`・`object`・`llvm`・`bindings-js`）で動きます。`jspi` のない WebAssembly で tzroutine を起動するプログラムは `E2000`（`option_requires_option`）、wasm64 と `--wasm-feature webgpu` との組み合わせ、WebAssembly のテストの実行器（`tsuzuri test --target wasm32`）は `E2000`（`option_conflict`）です。起動しないプログラムの `Channel` と `Routine` の問い合わせ（`count`・`max_procs`・`cpu_count` は 1、`yield` は何もしない）は、既定の WebAssembly で 1 本の実行として動きます。`--wasm-feature threads`・`--freestanding` と、tzroutine を起動するプログラムの `--trap-mode return` も `E2000` です。`--emit llvm`・`header` は拒否しません。tzroutine を使わないプログラムの IR・オブジェクト・実行ファイルは変わりません。
- **WebAssembly（TZ09）**: `--wasm-feature jspi` の wasm32 では、tzroutine は JavaScript の 1 本のスレッドの上で 1 つずつ交代に走ります（M:1。並行で、並列ではなく、待つ点と `Routine.yield` でだけ替わる）。tzroutine が待つと、生成したグルー（`--emit bindings-js --wasm-feature jspi`）が JSPI でその tzroutine の WebAssembly のスタックだけを中断し、次に走れる tzroutine を再開するか、`tsuzuri_tz_entry` で新しく始めます。export の呼び出しは境界の tzroutine で、呼び出しは直列化されます。各 tzroutine の線形メモリのスタックは 64 KiB（モジュールのヒープから、最初に走るときに取り、終わったものを使い回す）で、関数の入口で検査し、溢れはトラップです。モジュールは `tsuzuri_tz` の import（`suspend`・`spawn`・`ready`・`clock`・`timer`）と export（`tsuzuri_tz_entry`・`tsuzuri_tz_fire`）を持ち、tzroutine を起動しないモジュールは持ちません。タイマーはグルーの `setTimeout` で期限に発火し、`Time.sleep` もスケジューラーで待ちます。すべての tzroutine が待ち、タイマーもホストの待ちもないと、export の `Promise` は `RuntimeError("all tzroutines are asleep - deadlock!")` で拒否されます（ほかの失敗は報告の文なしのトラップ）。`--wasm-feature net` のソケットの待ちも、その tzroutine だけを中断します。`Parallel.*` は呼んだ tzroutine の上で逐次、`Routine.max_procs`・`cpu_count` は 1 です。`-O0` の `f128`・`d128` のソフトウェア演算は frame が 60 KiB 近くあり、tzroutine の中ではスタックが足りずにトラップします。

## select

<!-- rule: TSK-020 --> <!-- rule: TSK-021 --> <!-- rule: TSK-022 -->

`select | head [when guard] -> body ...` は、複数の `Channel` の送受信を同時に待ち、先にできる 1 つの腕を実行する式です（TZ04、D-61）。腕の頭は `recv NAME from CHANNEL`（`NAME` は `_` でもよい）、`send VALUE to CHANNEL`、`default` で、腕は `match` と同じ桁にそろえます。

- **構文**: 腕は 1 つ以上、`default` は 0 か 1 つ（2 つ以上は `E0002` の `select_default_repeated`）で位置は自由、`default` に `when` は付けられません。ほかの頭は `E0002`（`select_arm_expected`）、腕は 65,535 個まで、名前で受け取る腕の要素の型は 256 種類まで（どちらも `E1017`、`select_arm_limit`）。
- **型**: `recv` のチャンネルは `Channel<'a>` か `ReceiveOnly<'a>`、`send` のチャンネルは `Channel<'a>` か `SendOnly<'a>` の場所か参照（暗黙の共有の借用。排他参照も共有として借りる。その場で作った値は `E1013` の `borrow_of_temporary`）、送る値は `'a`。`recv x` の `x` は `Maybe<'a>`。`when` は `bool`。すべての腕の本体の型が同じで、それが式の型です。
- **意味**: 腕を上から順に、`when` → チャンネル → 送る値の順に評価し、偽の `when` の腕はチャンネルと値を評価しません。有効な腕のうちすぐにできるものから一様乱数で 1 つを選び、なければ `default`、それもなければ待ちます（有効な腕がなければ永久に待ち、判定の理由は `select (no cases)`）。選ばれなかった送る腕の値は drop され、`recv _` が受け取った値は本体の前に drop されます。閉じたチャンネルへの送る腕が選ばれると `send on closed Channel` でトラップします。
- **所有権**: 送る値は `select` に移り（以後の使用は `E1012`）、`Channel.send` の要素と同じく借用を持てません（`E1013`、`channel_item_holds_borrow`）。`when` のある腕のチャンネルと値の式は `&&` の右辺と同じく評価されないかもしれない分岐で、腕のチャンネルは待ちが終わるまで借りられたままです（後の腕の式が移すと `E1014`）。本体は `match` の腕と同じく合流します。
- **下ろし方**: 型検査が、腕のチャンネルの操作を 1 つの `TypedExprKind::SelectWait`（腕の番号と、名前のある受け取る腕ごとの `Maybe<'a>` の組を返す）にし、本体をその組への `match` にします。生成は `tsuzuri_tz_select`（TZ01）。腕の情報は関数の入口の `alloca` に置きます（65 個以上はヒープで、効果は `alloc`）。腕の式から `break`・`continue`・例外で抜けると、それまでの送る値とヒープの領域を解放します。既定の WebAssembly では、spawn しないプログラムの `select` が `TZR_SINGLE` の 1 本の実行で動き、待つべき `select` はトラップします。

## 非同期計算（Async）

この節は、TZ13 で削除した機能と、その書き換え先の記録です。TZ13 で、標準の `Async` モジュール（型 `Async<'a>`・`Async.Operation`、`Async { ... }`・`async { ... }` のビルダー、`Async.yield`・`sleep`・`now`・`all`・`all_results`・`run`・`block_on`・`start`・`host`）と、`Net` の 12 個の `_async` 関数を言語から削除しました（D-61 の決定 4）。ネイティブの reactor（`src/runtime/async.c`）、ホスト駆動の実行器の入口（`tsuzuri_async_poll`・`tsuzuri_async_complete`・`tsuzuri_async_post`・`tsuzuri_async_set_epoch`）と `--emit header` のその宣言、JSPI の import のモジュール `tsuzuri_async`（`clock`・`wait`）、生成グルーの `bindings.async`（`complete`・`settled`）もなくなりました。これらを書いたプログラムは `E1040` です。

| 書いたもの | kind | メッセージ | help | 書き換え |
|---|---|---|---|---|
| `Async { … }`・`async { … }` | `removed_async` | `'Async { }' was removed`（`async` は `'async { }' was removed`） | `run the work directly; to wait for I/O while other work runs, spawn tzroutines` | 本体をその場で実行する。I/O を待つ間にほかの仕事を進めるなら、仕事ごとに `tzroutine { … }` を起動する |
| 型 `Async<T>`・`Async.Operation` | `removed_async` | `the type 'Async' was removed`（`the type 'Async.Operation' was removed`） | `return the value directly, or use a Channel to deliver it later` | `T` の値をそのまま返す。後で届く値は `Channel` で受け取る |
| `Async.run`・`Async.block_on` | `removed_async` | `'Async.run' was removed` など | `call the work directly (in a tzroutine, I/O waits without stopping other tzroutines)` | 仕事を直接呼ぶ |
| `Async.all`・`Async.all_results` | `removed_async` | `'Async.all' was removed` など | `spawn a tzroutine per job and wait with WaitGroup, or with ErrGroup for the first error` | 仕事ごとの tzroutine と `WaitGroup`（結果は `Mutex` か `Channel` で集める）。`all_results` は `ErrGroup`（`wait` が返すのは完了の時刻で最初の誤り） |
| `Async.sleep`・`Async.now`・`Async.yield` | `removed_async` | `'Async.sleep' was removed` など | `use Time.sleep, Time.monotonic_ns, or Routine.yield` | `Time.sleep d`（`d` はナノ秒。`Async.sleep` のミリ秒は `n * Time.millisecond()`）・`Time.monotonic_ns ()`・`Routine.yield ()`。タイムアウトは `select` と `Time.after` |
| `Async.start`・`Async.host` | `removed_async` | `'Async.start' was removed` など | `the host-driven executor was removed; call exports from host threads (native) or await the export's Promise (WebAssembly with --wasm-feature jspi)` | 後継はない（下記） |
| `Net.connect_async` など 12 関数 | `removed_net_async` | `'Net.connect_async' was removed` など | `call Net.connect (and the others without '_async') in a tzroutine; it waits without stopping other tzroutines` | tzroutine の中で `_async` のない同期版を呼ぶ（[ネットワーク（Net）](#ネットワークnet)） |

- 型の `Async.Step`・`Async.Next` と、ビルダーの操作（`Async.Return`・`ReturnFrom`・`Bind`・`Delay`・`Zero`・`Combine`・`For`）を名前で書いても `E1040`（`removed_async`）です。どれも確かな修正案を持たないので、`tsuzuri fix` は書き換えません。書き換えの例は [言語リファレンスの Async からの移行](https://github.com/tatsuya-midorikawa/Tsuzuri-Reference/blob/main/docs/concurrency/tzroutine.md) にあります。
- `async` と `Async` は予約された名前ではありません。`async { … }` は、`@alias async` を宣言した利用者のビルダーが見えるときはそのビルダーの計算式です（[ビルダーの別名](#ビルダーの別名alias)）。利用者のモジュール `Async`（`Async.tz`、または `Async.tc` のビルダー）と型 `Async` は普通の名前として解決します。`E1040` になるのは、その名前がどの定義にも解決しないときだけです。見えるモジュール `Async` があれば、そこにない `Async.run` や型 `Async.Operation` は、ほかのモジュールと同じ `E1002`・`E1004` です（E18。以前は `E1040` でした）。`std::Async.run` も `E1040` です。
- **ホスト駆動の実行器には後継がありません**（TZ13 の D2）。tzroutine は境界の中で終わる（D-61 の決定 1）ので、ホストのイベントループに計算を預けて、後から完了を渡す形とは合わないためです。ネイティブのホストは `export` 関数を呼び、その呼び出しは中で起動した tzroutine がすべて終わるまで戻りません（[tzroutine](#tzroutine)）。ホストのイベントループを止めたくないときは、ホストが別のスレッドから `export` を呼びます。WebAssembly では、`--wasm-feature jspi` の export は Promise を返し、ホストはそれを await します。JSPI で待つのは `--wasm-feature net` のソケットの呼び出しで、WebAssembly の tzroutine は今は `E2000` です（[WebAssembly への出力の JSPI](https://github.com/tatsuya-midorikawa/Tsuzuri-Reference/blob/main/docs/compiler/webassembly.md)）。
- **`Async.run` の仮想時刻にも後継がありません**（TZ13 の D3）。時刻に依存する処理を決定的に試すときは、時刻を関数の引数か `Channel` で渡します。
- 出なくなった kind は登録簿に残します: `E1013` の `borrow_across_async_boundary`（`Async` の中断をまたぐ借用）、`E2000` の `net_async_needs_block_on`・`wasm_test_runner_async`。

