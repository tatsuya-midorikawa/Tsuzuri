# GB91: 値を解放する時点か順序が、仕様の文と実際の動作で 5 か所違い、そのうち 2 か所は最適化レベルで順序が変わる

| 項目 | 内容 |
| --- | --- |
| ID | GB91 |
| 分類 | 不具合（`Drop` の実行順。A〜C は実装の誤り、D・E と B の一部は仕様の記述の誤り） |
| 優先度 | P2（A と B は、同じプログラムの `Drop` の順が最適化レベルで変わる。C〜E は P3。どれも値は 1 回だけ解放され、解放した値を読まない） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | GA30・PR27・PR70・PM04・PM18・B07・A25・GA83・GA70 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルと実行結果の比較、乱数で作ったプログラム、仕様の文の実行で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 要承認: D1〜D5（それぞれ、実装を仕様に合わせるか、仕様を実装に合わせるか） |
| 影響 | 利用者の `Drop` を持つ値（ロック、ファイル、ログ）の解放の順。A は `own` のコールバックを渡す直接呼び出し、B は再帰共用体の `match`（`-O1`〜`-O3`）、C は途中で抜けた配列・リストのリテラル、D は `let _ =` と `式;`、E は `:? (A \| B) as x` |
| 主な影響ファイル | `src/llvm/emitter_expr.rs`（`collect_specialized_callbacks`、`capture_values_borrowing`、`heap_collection`）, `src/llvm_simplify.rs`（`try_rule_g_construct`）, `docs/language/01-overview-and-declarations.md`, `docs/language/03-types-and-memory.md`, `docs/language/05-control-and-expressions.md`, `docs/architecture/04-ownership-and-lowering.md`, `tests/call_specialization.rs`, `tests/simplify.rs`, `tests/user_drop.rs` |
| 再現 | 「現状」を参照 |

## 現状

行番号は HEAD `53d32133` のものです。どのプログラムも、既定（`tsuzuri run`）、`-O0`（高速バックエンド）、`-O0 --backend llvm`、`-O3` で実行しました。違いを書いていない結果は、4 つとも同じです。wasm32 では確かめていません。

### A. `own` のコールバックが捕捉した値の解放

```text
record Lock { id: i64 }
instance Drop<Lock> { fn drop lock = do! IO.puts $"drop {lock.id}" }
def lock :: i64 -> Lock = \id -> Lock { id }

@inline(never)
def visit :: own (i64 -> i64) -> ref Lock -> i64 = \f other -> f other.id

@inline(never)
def pass :: own Lock -> own (i64 -> i64) -> i64 = \first f -> f first.id

def main :: Array<string> -> i32 = \args ->
    let yes = args.length >= 0
    do! IO.puts "visit, lambda"
    let owner = Arc.new (lock 1)
    let a = visit (\x -> x + (Arc.get (ref owner)).id) (lock 2)
    do! IO.puts "visit, chosen"
    let owner = Arc.new (lock 1)
    let b = visit (if yes then (\x -> x + (Arc.get (ref owner)).id) else (\x -> x)) (lock 2)
    do! IO.puts "pass, lambda"
    let owner = Arc.new (lock 2)
    let c = pass (lock 1) (\x -> x + (Arc.get (ref owner)).id)
    do! IO.puts "pass, local name"
    let owner = Arc.new (lock 2)
    let g = pass
    let d = g (lock 1) (\x -> x + (Arc.get (ref owner)).id)
    do! IO.puts $"{a} {b} {c} {d}"
    0
```

| 呼び出し | 期待する順 | 実際の順 |
| --- | --- | --- |
| `visit, lambda`（コールバックの右に、貸す一時値） | 1・2 | 2・1 |
| `visit, chosen`（同じラムダを `if` で選ぶ） | 1・2 | 1・2 |
| `pass, lambda`（コールバックの左に、`own` の値） | 2・1 | 1・2 |
| `pass, local name`（関数をローカル変数から呼ぶ） | 2・1 | 既定と `-O3` は 1・2、`-O0` の 2 つは 2・1 |

- 同じ原因のほかの形（どれも 4 つの設定で同じ結果です。`owner` は `Arc.new (lock n)`）:
  - レコードのフィールドのコールバック: `record Job { run: i64 -> i64, held: Lock }` を `own` で受ける関数に、`Job { run: \x -> … owner …, held: lock 2 }` を渡すと 2・1 です。フィールドは宣言順に解放されるので、期待は 1・2 で、`run` のラムダを `if` で選ぶと 1・2 になります。
  - 左の引数も関数値のとき: `pass :: own (i64 -> i64) -> own (i64 -> i64) -> i64` に、`Lock` の 1 を捕捉した関数値と、2 を捕捉したラムダを渡すと 1・2 です。期待は 2・1 です。
  - 受け取った関数がコールバックを次の関数へ渡すとき: 解放の時点も変わります。

```text
record Lock { id: i64 }
instance Drop<Lock> { fn drop lock = do! IO.puts $"drop {lock.id}" }
def lock :: i64 -> Lock = \id -> Lock { id }

@inline(never)
def inner :: own (i64 -> i64) -> i64 = \f -> f 1

@inline(never)
def outer :: own (i64 -> i64) -> i64 = \f ->
    let a = inner f
    do! IO.puts "after inner"
    a

def main :: Array<string> -> i32 = \args ->
    let yes = args.length >= 0
    let owner = Arc.new (lock 1)
    let a = outer (\x -> x + (Arc.get (ref owner)).id)
    do! IO.puts "chosen"
    let owner = Arc.new (lock 1)
    let b = outer (if yes then (\x -> x + (Arc.get (ref owner)).id) else (\x -> x))
    do! IO.puts $"{a} {b}"
    0
```

  `f` を受け取って解放するのは `inner` なので、期待は `drop 1`・`after inner` です。ラムダを直接渡すと `after inner`・`drop 1`、`if` で選ぶと `drop 1`・`after inner` になります。
- 期待する結果の根拠: `own` の引数の関数値は、呼び出し先が解放します。
  - `docs/language/05-control-and-expressions.md` の「早期リターン（`return`）」: 「最後に関数仮引数）の未移動所有値およびユーザー定義 `Drop` を宣言の逆順（LIFO）に 1 回だけ解放してから関数を終了します」
  - 同じ章の「for / while」: 「呼び出しが借用した一時値は、正常に終わると呼び出しが戻った直後に作った順に解放されます」
  - `docs/language/01-overview-and-declarations.md` の「ソースと宣言」（簡約の説明）: 「評価順序、トラップの種類と順序、解放の回数と順序、診断、終了コードは変わりません。」
- 原因: コールバックが分かっている直接呼び出しは、コールバックを借りるワーカーを呼び、捕捉した値を呼び出し側に残します。`src/llvm/emitter_expr.rs` の `finish_direct_call`（6538 行）は、呼び出しが戻った後に、貸した一時値（`release_operands`）、捕捉した値（`callback_cleanup`）の順に解放します。呼び出し先のほかの `own` の仮引数は、もう解放されています。`pass, local name` は、簡約が直接呼び出しに変えるので、既定だけ順が変わります。`own` を付けないコールバックの順は正しいままです。

### B. 再帰共用体のペイロード

```text
record Lock { id: i64 }
instance Drop<Lock> { fn drop lock = do! IO.puts $"drop {lock.id}" }
def lock :: i64 -> Lock = \id -> Lock { id }

union Tree = Leaf | Node of Tree * Lock * Tree

def one :: i64 -> Tree = \id -> Node (Leaf, lock id, Leaf)
def tree :: unit -> Tree = \() -> Node (one 1, lock 2, one 3)

def held :: unit -> i64 = \() ->
    let _t = tree ()
    7

def main :: unit -> i32 = \() ->
    do! IO.puts "held"
    let a = held ()
    do! IO.puts "only tested"
    let b = match tree () with
        | Leaf -> 0
        | Node _ -> 7
    do! IO.puts $"{a} {b}"
    0
```

- 実際の結果: `held` は、どれも 2・3・1 です。`only tested` は、`-O0` の 2 つでは 2・3・1、既定と `-O3` では 1・2・3 です。`match tree () with | _ -> 7` と `let Node _ = tree () else …` も同じように変わります。`Node (_, l, _)` のように一部だけを束縛する形は、どの設定でも 2・3・1 です。
- 食い違いは 2 つあります。
  - **B1（実装）**: `only tested` の順が最適化で変わります。A に引用した 01 章の文に反します。`src/llvm_simplify.rs` の `try_rule_g_construct`（1464 行）は、アームに束縛がないとき、ペイロードをタプルの束縛 `$payload_…`（1512〜1520 行）に置き換えます。タプルは要素を宣言順に解放しますが、再帰共用体のノードの順は違います。
  - **B2（仕様）**: `docs/language/03-types-and-memory.md` の「利用者定義の解放（Drop）」は、ペイロードを「宣言順に従って安全に解放します」と書き、「再帰 union の各ノードに対して同一の解放ルールが厳格に適用されます」と続けます。この文では 1・2・3 です。実際の順は「ノード自身の `drop`、ノードの子でない部分を宣言順、子を最後のものから最初のものへ（それぞれ部分木ごと）」です。子が 3 つの `Node` でも、子を配列 `[Many]` に持つ共用体でも、子は後ろから解放されました。`tests/recursive_types.rs`（395 行の `order == 132` など）は、実際の順を固定しています。同じ節の「子ノードを内部の待機リストへ順次追加します」は、子どうしの順を書いていません。

### C. 途中で抜けたヒープのリテラル

```text
record Lock { id: i64 }
instance Drop<Lock> { fn drop lock = do! IO.puts $"drop {lock.id}" }
def lock :: i64 -> Lock = \id -> Lock { id }

def count :: own [Lock] -> i64 = \locks -> locks.length

def bound :: bool -> i64 = \stop ->
    let locks = [lock 1, lock 2, ({ if stop then return 0; lock 3 })]
    count locks

def argument :: bool -> i64 = \stop ->
    count [lock 1, lock 2, ({ if stop then return 0; lock 3 })]

def main :: Array<string> -> i32 = \args ->
    let stop = args.length >= 0
    do! IO.puts "bound"
    let a = bound stop
    do! IO.puts "argument"
    let b = argument stop
    do! IO.puts $"{a} {b}"
    0
```

- 実際の結果: `bound` は 2・1、`argument` は 1・2 です。期待する結果は、どちらも 2・1 です。
- 根拠: 05 章の「for / while」は、「コレクション構築の途中で生成された中間データ」を含めて、「まだ解放していない式の一時値（評価を終えた引数など）を作った逆の順に解放し」と書いています。
- 同じ原因のほかの形: `Rc.new [...]`、`Maybe.Some [|...|]`、関数の結果のリテラル、`x = [...]` も 1・2 です。`return` の代わりに `break` か、`try` が捕まえる例外で抜けても同じです。レコードのフィールドと `(ref [...]).length` は 2・1 です。`let` に束縛しても、64 KiB を超えてヒープに置かれるリテラル（約 22 KiB の要素が 3 つ）は 1・2 になるので、順が要素の大きさで変わります。
- 原因: `src/llvm/emitter_expr.rs` の `heap_collection`（4095 行）は、作り終えた要素を「長さ k の配列（リスト）」という 1 つの一時値として覚えます（4103〜4107 行、4123〜4127 行）。抜けるときは、この一時値をコレクションとして先頭の要素から解放します。スタックに置くリテラルは、要素を 1 つずつ一時値として覚えるので、新しいものから解放されます。

### D. `let _ = 式` と `式;`

```text
record Lock { id: i64 }
instance Drop<Lock> { fn drop lock = Debug.print $"drop {lock.id}" }
def lock :: i64 -> Lock = \id -> Lock { id }

def discard :: unit -> i64 = \() -> {
    let _ = lock 1;
    Debug.print "after let _";
    lock 2;
    Debug.print "after ;";
    lock 3 |> ignore;
    Debug.print "after ignore";
    Owned.drop (lock 4);
    Debug.print "after Owned.drop";
    0
}

def main :: unit -> i32 = \() ->
    let _code = discard ()
    0
```

- 実際の結果: `after let _`、`after ;`、`drop 3`、`after ignore`、`drop 4`、`after Owned.drop`、`drop 2`、`drop 1`。`let _ =` と `式;` の値は、ブロックの終わりまで残ります。
- 仕様: 05 章の「式と評価順序」は、「ワイルドカード `_` は評価結果を即座に破棄するためのプレースホルダ名であり」と書いています。`式;` は「値を評価したうえで安全に破棄されます」で、時点を書いていません。`tsuzuri-docs/docs/syntax/lexical-structure.md`（267〜271 行）は、`式;`・`let _ = 式`・`式 |> ignore` を、時点の違いに触れずに並べています。
- 原因: `src/parser.rs`（4944〜4960 行と 9041〜9056 行）は、`式;` を `_` という名前の束縛に変えます。`_` を特別に扱う場所は後段にないので、普通のローカル変数としてブロックの終わりに解放されます。

### E. 絞り込み `:? (A | B) as x` の束縛

```text
record Lock { id: i64 }
instance Drop<Lock> { fn drop lock = do! IO.puts $"drop {lock.id}" }
record Door { id: i64 }
instance Drop<Door> { fn drop door = do! IO.puts $"drop {door.id}" }

def make :: i64 -> ((Lock | Door | i64) * Lock) = \n -> (Lock { id: n }, Lock { id: n + 1 })

def plain :: i64 -> i64 = \n -> match make n with
    | (:? Lock as _x, y) -> y.id
    | _ -> 0

def narrowed :: i64 -> i64 = \n -> match make n with
    | (:? (Lock | Door) as _x, y) -> y.id
    | _ -> 0

def main :: unit -> i32 = \() ->
    let a = plain 1
    let b = narrowed 11
    do! IO.puts $"{a} {b}"
    0
```

- 実際の結果: `plain` は 2・1、`narrowed` は 11・12 です。`let … else` でも同じです。
- 仕様: 03 章の「利用者定義の解放（Drop）」は、「スコープ内部における複数の束縛変数は、宣言された順序とは逆の順序（LIFO）で解放されます」と書いているので、`narrowed` は 12・11 のはずです。01 章の「匿名共用体」の絞り込みの説明は、順を書いていません。
- 原因: `src/control.rs` の `narrowed_body`（1668 行）は、絞った値を、アームの本体を囲む新しいブロックの束縛にします。このブロックは、パターンのほかの束縛より先に終わります。

- 見つけ方: A と C は、解放の順のモデル（Lean 4）が仕様から求めた順と、実行結果との比較で見つけました。B1 と E は、乱数で作ったプログラムの実行結果の比較、B2・D は、仕様の文の実行で見つけました。原因はどれもプログラムだけで分かるので、付録はありません。

## 決定事項

- **D1（A）**（既定案）: 実装を仕様に合わせます。仕様に例外を書く案では、`pass, local name` の順が最適化レベルで変わることが残ります。
- **D2（B2）**（既定案）: 仕様に実際の順を書きます。実装を変えると、`tests/recursive_types.rs` のテストが固定する順が変わります。子でない部分を子の後に解放するには、ノードをもう一度読む必要もあります。B1 は、どちらを選んでも直します。
- **D3（C）**（既定案）: 実装を仕様に合わせます。リテラルの大きさで順が変わることを、仕様に書かずに済みます。
- **D4（D）**（既定案）: 仕様を実装に合わせます。`let _ = lock ()` でブロックの終わりまでロックを保つプログラムの動作を変えないためです。
- **D5（E）**（既定案）: 仕様に「絞り込みで作った値は、同じパターンのほかの束縛より先に解放される」と書きます。2 つの値は 1 つの値の別々の部分で、互いの借用を持たないため、違いは `Drop` の出力の順だけです。

## 進め方

1. A（`src/llvm/emitter_expr.rs`）:
   - `collect_specialized_callbacks`（6257 行）で、呼び出し側が解放する捕捉値（`capture_values_borrowing` が `cleanup` に積むもの）の解放が利用者の `Drop` を実行しうるときは、そのコールバックを特殊化しません。レコードのフィールドのコールバックにも、同じ条件を使います。
   - 判定には `Type::drop_runs_code`（`src/check.rs` の 980 行）を使います。この関数は、`Rc`・`Arc` の先の `Drop`、関数値、`dyn` の値も数えます。ローカル変数から借りるだけの捕捉値（配列、文字列、関数値）は `cleanup` に入らないので、特殊化が残ります。ローカル変数に束縛した関数値を渡す形も、呼び出し側は解放しないので、今のままにします。
   - `finish_direct_call` の解放の順を入れ替えるだけでは足りません。`visit, lambda` は直りますが、`own` の引数が左にある形、レコードのフィールドの形、次の関数へ渡す形が残ります。
   - 【推定】特殊化しなくなるのは、`Arc<Lock>` のように、解放が利用者のコードを実行する値を捕捉したラムダを、`own` の引数に直接書いた呼び出しだけです。`Array.map` などの標準ライブラリの関数に渡す場合も含みます。そこでは捕捉環境がヒープに置かれ、コールバックは間接呼び出しになります。遅くなることが問題になる場合は、次の 3 つをすべて満たす呼び出しだけ特殊化を残し、`callback_cleanup` を `release_operands` より先に解放します: コールバックより左の `own` の引数の解放が利用者のコードを実行しない。コールバックがレコードのフィールドではない。呼び出し先がコールバックを呼ぶだけで、ほかの関数へ渡さない。
   - `@no_alloc` は今も、値を捕捉したラムダを `own` の引数に渡す呼び出しを `E1031` で拒否するので、受理する範囲は変わりません。
   - `docs/architecture/04-ownership-and-lowering.md` の「継続の特殊化」（251 行）の「関数呼び出しの終了直後に捕捉していた所有値が安全に解放されます」に、この条件を足します。
2. B1（`src/llvm_simplify.rs`）: `try_rule_g_construct` の束縛のない経路で、照合する型が再帰し（`TypeContext::recursive`）、ペイロードの解放が利用者のコードを実行しうる（`Type::drop_runs_code`）ときは `None` を返します。ほかの共用体と、文字列や配列だけを持つ再帰共用体では、解放の順が利用者から見えないので、簡約を今のまま残します。
3. C（`src/llvm/emitter_expr.rs`）: `heap_collection` は、`tracking` のとき、長さ 0 のコレクション（メモリの解放だけを受け持つ）を先に 1 つ覚え、その後は、格納した要素をそれぞれ 1 つの一時値として残します。最後の要素の後で `temporary_base` まで切り詰めます。
   【推定】抜ける場所ごとに、要素の数だけ解放のコードが出ます。要素が多く、その多くに `return` があるリテラルではコードが大きくなります。それが問題になるときは、作り終えた部分を後ろから解放するループを 1 つ出す形にします。
4. 文書:
   - 03 章の「利用者定義の解放（Drop）」: B2 の順。
   - 05 章の「式と評価順序」: `let _ = 式` と `式;` の値はブロックの終わりに解放されること、すぐに解放するには `式 |> ignore` か `Owned.drop` を使うこと。
   - 01 章の「匿名共用体」の絞り込みの説明: D5 の文。
   - `node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs/docs/syntax/lexical-structure.md` の 3 つの書き方に時点を足し、`tsuzuri-docs/docs/ownership/drop.md` に B2・E の規則を足します。
5. テスト: A を `tests/call_specialization.rs`、B1 を `tests/simplify.rs`、C を `tests/user_drop.rs` に足します。上のプログラムを、既定・`-O0`・`--backend fast` で実行して出力を比べます。

## 受け入れ条件

- [ ] A のプログラムの順が、既定・`-O0`・`-O0 --backend llvm`・`-O3` で、上から 1・2、1・2、2・1、2・1 になる。
- [ ] A の「ほかの形」の順が、4 つの設定で、レコードのフィールドは 1・2、左の引数も関数値の形は 2・1、次の関数へ渡す形は `drop 1`・`after inner` になる。
- [ ] `visit (\x -> x + k) (lock 2)`（`k` は `i64`）と `Array.map (\x -> x + k) (ref xs)` の `-O0` の IR が、修正の前と同じである。`visit` の呼び出しは `@tz.specialized.` の関数を直接呼ぶ。
- [ ] B のプログラムの `held` と `only tested`、`| _ -> 7` だけの `match`、`let Node _ = … else` が、4 つの設定で 2・3・1 になる。`tests/recursive_types.rs` のテストが、期待値を変えずに通る。
- [ ] 再帰しない共用体と、ペイロードに文字列だけを持つ再帰共用体を作ってすぐ `match` する関数の、既定の IR が、修正の前と同じである。
- [ ] C のプログラムの `bound` と `argument` が、4 つの設定で 2・1 になる。「ほかの形」に挙げた書き方と、64 KiB を超えるリテラルも 2・1 になり、`--allocator counting` で確保と解放の数が等しい。
- [ ] D・E のプログラムの出力が、今と変わらない。手順 4 の文が、その出力と合っている。
- [ ] `node scripts/gen-docs.mjs --check` が通る。
- [ ] `cargo nextest run --locked --workspace` が通る。

## 対象外

- 簡約が、貸した一時値の順を変える不具合と、`ref (値)` の一時値を早く解放する不具合（どちらも GA70）。`ref (値)` の一時値を遅く解放する不具合（GB85）。
- 引数に書いた `ref (値)` の一時値を解放する時点と順序についての、仕様どうしの食い違い。GA83 で直す。どちらも 03 章・05 章と `tsuzuri-docs/docs/ownership/drop.md` の解放の説明を変えるので、1 つずつマージする。
- 末尾呼び出しに渡す仮引数の順（GB27）。
- ローカル変数に束縛した関数値を、最後に使う場所で `own` の引数に渡すときの解放の時点。`let f = \x -> …` はスコープの終わり、`let f = if … then (\x -> …) else …` は呼び出しの中で解放されます。どちらにするかを、仕様は書いていません。
