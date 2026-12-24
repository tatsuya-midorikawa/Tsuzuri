# GB84: `{ x }` や不変の `let` に写した値が、既定の最適化で元の変数そのものに戻り、`x` への代入の後に解放済みのメモリか別の値を読む

| 項目 | 内容 |
| --- | --- |
| ID | GB84 |
| 分類 | 不具合（メモリ安全性。型付き AST の簡約が、値を場所に置き換える条件の漏れ） |
| 優先度 | P0（走査する配列を `{ queue }` で取り出してから `queue` に代入する短い安全なコードが、既定の設定で解放済みのメモリを読む。仕様が早い解放のために勧める `{ s } \|> f` も、解放が関数の終わりまで遅れ、デッドロックになることがある） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 関連 | PR70・PR66・PM29・GA01・A57・A58・GA70・GA71 |
| 親 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。簡約器のほかの 3 つの修正も当てた状態で、`cargo test` の `llvm::simplify::`・`simplify::`・`fusion_law::` と、`tests/features.mjs` の `simplify` は通った。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりの値と解放の時点に戻す修正で、言語の意味も文書の約束も変えない） |
| 影響 | 型付き AST の簡約（PR70）が動く `-O1`〜`-O3`（既定を含む）の `run`・`build`。native と wasm32 の両方。`-O0`・`-Os`・`-Oz`・`-g` と `--backend fast` は正しい |
| 主な影響ファイル | `src/llvm_simplify.rs`（`rewrite_block`、`fold_rule_f_block_match`、`rewrite_match_after_value`、`try_rule_g_construct`、`push_match_into_tails`、`inline_call`）, `tests/fixtures/simplify/Main.tz`, `tests/features.mjs`, `tests/simplify.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
union State = Running of i64 | Stopped

// `{ queue }` は `queue` から取り出した値。本体の代入は、走査中の配列を変えない
export def total :: i64 -> i64 = \n ->
    let mut queue = Array.init n (\i -> i + 1)
    let mut sum = 0
    for item in { queue } do
        queue = Array.init n (\i -> 1000 + i)
        sum = sum + item
    sum

// `current` は `state` のコピー。ガードの代入は `current` を変えない
export def step :: i64 -> i64 = \n ->
    let mut state = Running n
    let current = state
    match current with
    | Running k when { state = Stopped; k > 3 } -> k
    | Running k -> 100 + k
    | Stopped -> 200

def main :: Array<string> -> i32 = \args ->
    let n = 3 + args.length
    do! IO.puts $"total {total n}"
    do! IO.puts $"step {step (n + 2)}"
    0
```

- 実際の結果:

| コマンド | `total` | `step` |
| --- | --- | --- |
| `tsuzuri run Main.tz`（既定）、`-O1`、`-O2`、`-O3`、`tsuzuri build Main.tz` | 実行のたびに違う値（例: 524030052371） | 200 |
| `-O0`、`-Os`、`--backend fast`、既定で `TSUZURI_SIMPLIFY=off` | 6（正しい） | 5（正しい） |
| wasm32 `-O3`（`total 3` と `step 5` を呼ぶ） | 2003 | 200 |

既定の IR を AddressSanitizer で実行すると、`total` で heap-use-after-free が報告されます。

- 期待する結果と根拠: `total` は 1 + 2 + 3 = 6、`step` は 5 です。
  - `docs/language/05-control-and-expressions.md` の「オプショナルパイプライン（`|?>`）とパイプトピック（`$`、A57・A58）」: 「段の終端で破棄・解放したい場合は、`own` 仮引数へ渡すか、単一式ブロックで値化して `{ s } |> rhs`・`{ m } |?> rhs` と記述します」。単一式のブロックは、変数から値を取り出します。
  - 同じ章の「早期リターン（`return`）」の節にある `for` の説明: 「一時的なコレクション式を走査元に指定した場合は、ループ終了までメモリが保持された後に安全に解放されます。」
  - 同じ章の「式と評価順序」: 「`let name [: Type] = expression;` は不変のローカル変数束縛を行います。」
  - `docs/language/01-overview-and-declarations.md` の「ソースと宣言」（簡約の説明）: 「評価順序、トラップの種類と順序、解放の回数と順序、診断、終了コードは変わりません。」

  借用検査も、値と場所を区別しています。ブロックを外した `for item in queue do queue = …` は `E1014` で拒否されます。

- 原因（行番号は HEAD `53d32133` のもの）:

型付き AST では、`queue` や `p.name` のような場所の式の意味が、置かれた位置で変わります。値の位置（ブロックの結果、`let` の初期化式、値渡しの引数）では、値をコピーするか取り出します。`for` の走査元、`match` で調べる値、貸す引数、フィールドと添字の対象の位置では、変数をその場で使います。たとえば `match` は、場所なら変数の別名を作るだけです（`src/llvm_control.rs` の 1441〜1443 行、`bind_alias`）。

簡約器（`src/llvm_simplify.rs`）は、2 つの位置を分けていたブロックや `let` を取り除きますが、残る式が場所かどうかを調べません。取り除いた後は、値だったものが変数そのものになり、後の代入や移動の影響を受けます。借用検査は簡約の前に終わっているので、誤りは報告されません。該当する箇所は 6 つです。

| 箇所 | 書き換え |
| --- | --- |
| `rewrite_block` の終わり（1202〜1212 行） | `{ x }` と `{ let t = x; t }` を `x` にする |
| `inline_call` の終わり（3396〜3408 行） | 引数をそのまま返す関数の呼び出し `f x` を `x` にする |
| `fold_rule_f_block_match`（1224〜1298 行、規則 F） | `let current = state; match current with …` を `match state with …` にする。1234 行は `current` の型だけを調べ、初期化式を調べない |
| `rewrite_match_after_value`（1325〜1375 行、規則 G） | `match { let k = n + 1; x } with …` を `{ let k = n + 1; match x with … }` にする |
| `try_rule_g_construct`（1492〜1503 行、1581〜1584 行、規則 G） | `match Maybe.Some 1 with \| Maybe.Some _ -> x \| Maybe.None -> …` を `x` にする |
| `push_match_into_tails`（1774〜1796 行、規則 H） | `match (if c then x else Maybe.None) with …` を `if c then (match x with …) else …` にする |

- 同じ原因のほかの形: `-O0` と `--backend fast` は、どの関数でもコメントの値を返します。既定の結果は、下の表のとおりです。

```text
union Order = Same | Reversed
def arrange :: own [i64] -> Order -> [i64] = \values order ->
    match order with
    | Same -> values
    | Reversed -> Array.rev values

// 引数の値をそのまま返す呼び出し: by_call 3 = 6
export def by_call :: i64 -> i64 = \n ->
    let mut queue = Array.init n (\i -> i + 1)
    let mut sum = 0
    for item in arrange queue Same do
        queue = Array.init n (\i -> 1000 + i)
        sum = sum + item
    sum

// 選ばれるアームが決まっている `match`: selected 3 = 6
export def selected :: i64 -> i64 = \n ->
    let mut queue = Array.init n (\i -> i + 1)
    let mut sum = 0
    for item in (match Maybe.Some n with | Maybe.Some _ -> queue | Maybe.None -> [0]) do
        queue = Array.init n (\i -> 1000 + i)
        sum = sum + item
    sum

// 前の引数に貸した値と、後ろの引数の中の代入: later 3 = 6003
def score :: ref [i64] -> i64 -> i64 = \xs extra -> xs[1] * 1000 + extra
export def later :: i64 -> i64 = \n ->
    let mut xs = Array.init n (\i -> i + 5)
    score ({ xs }) ({ xs = Array.init n (\_ -> 7); 3 })

// 貸した値と、元の変数の排他借用: lent 3 = 177
@inline(never)
def store :: ref [i64] -> ref mut [i64] -> i64 = \source target ->
    target[0] = 77
    source[0] * 100 + target[0]
export def lent :: i64 -> i64 = \n ->
    let mut xs = Array.init n (\i -> i + 1)
    store ({ xs }) (ref mut xs)

// `match` で調べる値と、アームの中の代入: subject 30 = 1
export def subject :: i64 -> i64 = \n ->
    let mut names: [|string|] = [|String.repeat n "ab", "second"|]
    match { names } with
    | head :: _ ->
        names = [|String.repeat n "xyz"|]
        if head == String.repeat n "ab" then 1 else 0
    | [||] -> 2

// 演算子の右の `match` で調べるフィールドのコピー: added 5 = 1005
record Pair { a: i64, b: i64 }
export def added :: i64 -> i64 = \n ->
    let mut pair = Pair { a: n, b: 2 }
    let before = pair.a
    1000 + (match before with
        | k when { pair.a = 50; k > 3 } -> k
        | k -> 100 + k)

// 配列の要素のコピー: element 5 = 5
export def element :: i64 -> i64 = \n ->
    let mut xs = Array.init n (\_ -> n)
    let before = xs[0]
    match before with
    | k when { xs[0] = 50; k > 3 } -> k
    | k -> 100 + k

// 借用を持つ共用体のコピー: word 5 = 10
union Text {r} = Number of i64 | Word of ref {r} string
export def word :: i64 -> i64 = \n ->
    let text = String.repeat n "ab"
    let mut token = Word (ref text)
    let seen = token
    match seen with
    | Word t when { token = Number 4096; t.length > 3 } -> t.length
    | Word t -> 1000 + t.length
    | Number k -> 2000 + k
```

| 呼び出し | 正しい値 | native の既定 | wasm32 `-O3` |
| --- | --- | --- | --- |
| `by_call 3`、`selected 3` | 6 | 実行のたびに違う値（heap-use-after-free） | 2003 |
| `later 3` | 6003 | 解放済みのメモリを読む（heap-use-after-free）。値は偶然合うことがある | 6003（偶然） |
| `subject 30` | 1 | 同上 | 1（偶然） |
| `lent 3` | 177 | 7777 | 7777 |
| `added 5` | 1005 | 1050 | 1050 |
| `element 5` | 5 | 50 | 50 |
| `word 5` | 10 | SIGSEGV | 6096 |

heap-use-after-free は、既定の IR を AddressSanitizer で実行したときの報告です。`word` では、ガードの代入の後の `t.length` が、整数 4096 をアドレスとして読みます。

- 解放の時点だけが変わる形: 代入がなくても、値の解放が、式の終わりから変数のスコープの終わりまで遅れます。

```text
record Guard { name: string }
instance Drop<Guard> {
    fn drop guard = do! IO.puts $"release {guard.name}"
}
def show :: ref Guard -> unit = \guard -> do! IO.puts $"use {guard.name}"

def main :: Array<string> -> i32 = \args ->
    let first = Guard { name: "A" }
    let second = Maybe.Some (Guard { name: "B" })
    // 1 段目の終わりで `first` を解放する
    { first } |> show
    do! IO.puts "after the stage"
    // `match` の終わりで `second` を解放する
    let seen = match (if args.length < 5 then second else Maybe.None) with
        | Maybe.Some _ -> 1
        | Maybe.None -> 0
    do! IO.puts $"seen {seen}"
    0
```

  `-O0` と `--backend fast` は `use A`、`release A`、`after the stage`、`release B`、`seen 1` の順（正しい）に、既定は `use A`、`after the stage`、`seen 1`、`release B`、`release A` の順に表示します。

  チャネルの送信側を `{ sender } |> fill` で渡すと、既定では送信側がスコープの終わりまで閉じず、次のプログラムは `all tzroutines are asleep - deadlock! (1 waiting: DataChannel.recv)` で終わります（`tsuzuri run` の終了コードは 1）。`-O0`・`-Os`・`--backend fast` は `total 6` を表示します。

```text
def fill :: ref DataChannel.Sender<i64> -> unit = \sender ->
    for i in 1..=3 do ignore (DataChannel.send sender i)

def main :: unit -> i32 = \() ->
    let (sender, receiver) = DataChannel.bounded 3
    { sender } |> fill
    let mut total = 0
    while let Some item = DataChannel.recv (ref receiver) do
        total = total + item
    do! IO.puts $"total {total}"
    0
```

- 見つけ方: 簡約器の規則 A〜H と、仕様から書いた式の意味を Lean 4 で書き、小さいプログラムを列挙して、簡約の前後で値・トラップ・解放の順が変わるものを探しました。その後、コピーの作り方 31 通り、型 13 種類、使い方 35 通りの組み合わせをコンパイラで実行すると、受理された 17,482 個のうち 1,323 個で、既定の結果が `TSUZURI_SIMPLIFY=off` と違いました。`Drop` の順を記録する別の組（値の書き方 17 通り、使う位置 11 通り）では、187 個のうち 47 個が違います。
反例の核だけを取り出したモデルと、直した規則がモデルのすべての式で正しいことの証明は、[GB84-appendix-model.md](GB84-appendix-model.md) にあります。

## 進め方

1. `src/llvm_simplify.rs` に、値だった位置へ式を置くための補助関数を足し、6 つの箇所のすべてで使います。値を変数そのものに置き換えてよいのは、その変数に代入も排他借用もなく、型に解放が要らないときだけです。

```text
/// 値の位置に置くと、値ではなく変数そのものとして使われてしまう場所か。
fn is_live_place(&self, expr: &TypedExpr, state: &FnState) -> bool {
    match field_place_path(expr) {
        Some((root, _)) => {
            state.mutated.contains(&root) || expr.ty.needs_drop(&self.module.types())
        }
        None => expr.is_place(),
    }
}
```

   `is_live_place` が真の式は、束縛のないブロック（ソースの `{ x }` と同じ形）に入れて返します。この関数を `as_value` とします。

   | 箇所 | 直した後 |
   | --- | --- |
   | `rewrite_block`（1204 行、1211 行）、`inline_call`（3399 行、3407 行） | `as_value` に通して返す。元から空のブロックを残すだけのときは `state.changed` を立てない |
   | `fold_rule_f_block_match` | 最後の束縛の初期化式が `is_live_place` なら、何もせずに返す（1244 行と 1264 行の 2 つの形の両方）。ただし、下の「ガードのない `match`」を除く |
   | `rewrite_match_after_value`（1325 行） | ブロックの結果が `is_live_place` なら、束縛を外へ移さない。ただし、下の「ガードのない `match`」を除く |
   | `try_rule_g_construct`（1494 行、1502 行、1583 行） | `as_value` に通して返す |
   | `push_match_into_tails`（1774 行の `_`） | `expr` を `as_value` に通してから、`match` で調べる値にする |

   添字と参照外し（`xs[0]`、`deref r`）は、元の変数を追わずに `is_live_place` を真とします。参照 `r` を読み終えた後は、参照先の変数に代入できるからです。

   **ガードのない `match`**: 調べる値の型に解放が要らず、どのアームにも `when` ガードがなければ、今のとおり場所を直接調べます。`{ ops[pc] }` のような束縛のないブロックも外します。LLVM の生成は、束縛の値を、ガードの後、アームの本体の前にコピーするので（`src/llvm_control.rs` の 1757 行〜。コピーを省くのは、`src/last_use.rs` の `collect_readonly_copy_views` が、本体で場所が変わらないと確かめたときだけ）、本体の代入は結果に影響しません。
   この例外は省けません。次のループは、例外がないと、`match` のたびに要素の全体をコピーし、native の `-O3` で 0.22 秒から 0.54 秒に遅くなります（200,000,000 命令の実行。`ops[pc]` を返す短い関数の結果を `match` で調べる形も同じ）。

```text
union Op = Push of i64 | Add of (i64 * i64 * i64 * i64 * i64) | Mul of (i64 * i64) | Jump of i64 | Halt
@inline(never)
def run_ops :: ref [Op] -> i64 -> i64 = \ops n ->
    let mut pc = 0
    let mut acc = 1i64
    let mut left = n
    while left > 0 do
        left -= 1
        let op = ops[pc]
        match op with
        | Push k -> { acc = acc ^^^ k; pc += 1 }
        | Add (a, b, c, d, e) -> { acc = (acc &&& 65535) + a + b + c + d + e; pc += 1 }
        | Mul (a, b) -> { acc = (acc &&& 65535) * a + b; pc += 1 }
        | Jump t -> pc = t
        | Halt -> left = 0
    acc
```

   例外が正しいことは、解放の要らない型の場所 23 種類（変数・フィールド・要素・参照の先）、調べる値の書き方 9 通り、アームの形、代入・排他借用・移動の組み合わせを、コンパイラで実行して確かめました。受理された 6,346 個のうち、既定の結果が `TSUZURI_SIMPLIFY=off` と違うのは 652 個で、すべて `when` ガードを持ちます。ガードのない 4,078 個に誤りはありません。この例外を含む修正を当てると、6,346 個すべてが正しくなり、`run_ops` の LLVM IR は今と 1 行も違いません。

2. 別の案は採りません。
   - 借用検査を簡約の後でやり直す案は、変わった値（`step`）と解放の時点を見つけられません。
   - 場所を `let t = x` に束縛して `t` を使う案は、`t` の解放がブロックの終わりになり、式の終わりで解放する今の意味と合いません。

3. 回帰テストを足します。
   - `tests/fixtures/simplify/Main.tz` と `tests/features.mjs` の `simplify`: `total`・`step` と、上の 8 つの関数。native と wasm32 の `-O0`・`-O3` で実行される。
   - 同じ `simplify`: 解放の順を整数のログで返す関数。`tests/fixtures/slot_forwarding/Main.tz` の `Token`（解放されるときに、自分の数字を `Arc<Atomic<i64>>` のログの末尾に書く）を使い、`{ token } |> look` の後に別の `Token` を解放する関数と、`match (if … then token else Maybe.None) with …` の後に別の `Token` を解放する関数にする。
   - `tests/simplify.rs`: 代入のない `let current = n * 2` を `{ current }` と `let copy = current` に写した `match` が、今と同じようにブロックなしに書き換えられること。手順 1 の `run_ops` の LLVM IR が、`let op = ops[pc]` を消して `match ops[pc] with` と書いた関数の IR と同じであること。

4. `docs/architecture/04-ownership-and-lowering.md` の簡約の「規則 A〜F」にある「単純ラッパーブロックの除去」と、「規則 G・H」にある「ブロック末尾の不変 `!needs_drop` 束縛の `match` 対象への転送」に、「結果か初期化式が、代入される変数か解放の要る変数の場所のときは残す」と書き足し、`node scripts/gen-docs.mjs` を実行します。言語仕様は、直した後の動作のとおりなので変えません。

5. 性能への影響は、手順 1 の修正をソースの複製に当てて確かめました。`examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` のうち、`-O3 --emit llvm` だけを付けてビルドできる 291 個で、この修正により LLVM IR が変わるのは 2 個（`tests/fixtures/arena`、`tests/fixtures/computations`）です。2 個とも、Clang の `-O3` が作る arm64 のアセンブリの命令は 1 つも変わりません。上の 17,482 個は、すべて `TSUZURI_SIMPLIFY=off` と同じ結果になりました。`Drop` の順の 187 個は、「ガードのない `match`」の例外を足す前の修正で確かめ、すべて同じ結果でした。例外は解放の要らない型だけに使うので、解放の順には影響しません。
   `{ xs }` と書いた配列のコピーは、`xs` を後でも使うなら、ソースのとおりに残ります。

## 受け入れ条件

- [x] `Main.tz` は、`tsuzuri run` の既定・`-O0`・`-O1`・`-O2`・`-O3`・`--backend fast` で `total 6` と `step 5` を表示する。
- [x] `total 3`、`step 5` と「同じ原因のほかの形」の 8 つの呼び出しは、native と wasm32 の `-O0`・`-O3` でコメントの値を返す（`node tests/features.mjs target/debug/tsuzuri simplify`）。`TSUZURI_ASAN=1` を付けて実行しても、何も報告されない。
- [x] `Guard` のプログラムは、既定で `use A`、`release A`、`after the stage`、`release B`、`seen 1` の順に表示する。
- [x] `DataChannel` のプログラムは、既定で `total 6` を表示して終了コード 0 で終わる。
- [x] 「進め方」1 の `run_ops` の `-O3 --emit llvm` の関数定義は、`let op = ops[pc]` を消して `match ops[pc] with` と書いた関数の定義と、1 行も違わない（今も違わない）。
- [x] 代入のない変数の書き換えが残る。修正の前からある `tests/fixtures/simplify/Main.tz` の `-O3 --emit llvm` の出力は 1 バイトも変わらず、`cargo test --locked --lib llvm::simplify::` と `cargo nextest run --locked --test suite_codegen simplify::` が通る。

## 対象外

- `ref (値)` の一時値の寿命が、同じ書き換えで変わること（GB85）。同じ 6 つの箇所に別の条件を足すので、1 つずつマージする。
- パイプの左辺の借用が、変数のコピーの借用になること（GA71）。`stage_piped_before_hoist` の別の誤りである。
- 渡した関数の借用が、展開したブロックの中のコピーを指すこと（GB87）。

## 実装と検証（2026-12-24）

- `src/llvm_simplify.rs`: `is_live_place`、`as_value`、`is_guardless_non_drop_match` を追加し、`rewrite_block`・`fold_rule_f_block_match`・`rewrite_match_after_value`・`try_rule_g_construct`・`push_match_into_tails`・`inline_call` の 6 箇所へ適用。`rewrite_block` で元から空のブロックを維持するだけの場合は `state.changed` を立てない。`match` の対象が `!needs_drop` かつ全アームに `when` ガードがない場合は例外として場所を直接検査する（`run_ops` の LLVM IR を維持）。
- 副次修正: `try_rule_g_construct` の未使用 `mut`（`let body`）を除去。
- テスト追加: `tests/fixtures/simplify/Main.tz` と `tests/features.mjs`（`simplify` に 11 ケース追加）、`tests/simplify.rs`（`gb84_immutable_non_drop_copy_and_run_ops_match_keep_direct_scrutinee`）。
- ドキュメント更新: `docs/architecture/04-ownership-and-lowering.md`（`node scripts/gen-docs.mjs` による `docs/architecture.md` 反映は Phase 2 統合時に実施）。
- 検証:
  - 修正前後の既存 `tests/fixtures/simplify/Main.tz` の `-O3 --emit llvm` 出力差分なし（`diff -u` でバイト一致）。
  - `cargo fmt --all -- --check`: 通過。
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 通過。
  - `cargo test --locked --lib llvm::simplify::`: 13 passed。
  - `cargo nextest run --locked --test suite_codegen simplify::`: 8 passed。
  - `node tests/features.mjs target/debug/tsuzuri simplify`: native/WASM O0/O3、23 cases passed（`TSUZURI_ASAN=1` 付きでも 23 cases passed）。
  - `Main.tz`（`total 6` / `step 5`）を既定・`-O0`・`-O1`・`-O2`・`-O3`・`--backend fast` で確認、`Guard`（`use A` / `release A` / `after the stage` / `release B` / `seen 1`）および `DataChannel`（`total 6`、終了コード 0）を確認。
- 変更ファイル: `src/llvm_simplify.rs`, `tests/simplify.rs`, `tests/fixtures/simplify/Main.tz`, `tests/features.mjs`, `docs/architecture/04-ownership-and-lowering.md`, `_features/_completed/GB84-simplify-keep-value-when-place-replaces-it.md`, `_features/_completed/GB84-appendix-model.md`。
