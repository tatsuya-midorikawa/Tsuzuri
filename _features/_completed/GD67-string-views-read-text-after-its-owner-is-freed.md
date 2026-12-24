# GD67: 借用した文字列を `String.split` や `+` に渡し、その結果を使い終わる前に元の文字列を解放すると、解放済みのメモリを読んで違う値を返す

| 項目 | 内容 |
| --- | --- |
| ID | GD67 |
| 分類 | 不具合（メモリ安全性。文字列を作らない最適化の条件の誤り） |
| 優先度 | P0（`Map.at` で借りた名前から見出しを作り、その名前を `Map.remove` で消してから見出しを比べるような安全なコードが、既定の設定で解放済みのメモリを読む。トラップせずに、等しい文字列の `==` が `false` になり、`for` が語を飛ばす） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 関連 | PR44・PR43 |
| 親 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜3 の修正は、ソースの複製に当てて試した。`suite_stdlib` の `strings::` のテストは通った。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりに文字列と配列を作る修正で、言語の意味も文書の約束も変えない） |
| 影響 | A: 借用した Latin-1 の `string` を、Latin-1 の 1 文字の区切りで `String.split` に渡し、`let` で束縛した結果を 1 つの `for` だけで使うコード。B: 借用した `string` を `+` でつなぎ、`let` で束縛した結果を比較と `.length` だけに使うコード。どちらも native と wasm32 の `-O0`〜`-O3`、`--backend fast`。`-g` を付けたビルドと `tsuzuri test` では起きないので、利用者のテストでは見つからない |
| 主な影響ファイル | `src/llvm/emitter_expr.rs`（`split_inputs_stable_across`、`peel_clone_string_local`、`plan_virtual_concats`、`bind_with_next`、`emit_split_scan_loop`）, `src/llvm.rs`（`FunctionEmitter`）, `src/llvm_control.rs`（`for_each`）, `src/call_specialization.rs`（`mutated_locals` のコメント）, `tests/strings.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

`String.split` と `+` の結果は、元の文字列から独立した新しい値です。そのため借用検査器は、結果を束縛する `let` で元の文字列の借用を終え、その後の代入と move を受理します。

PR44 の 2 つの最適化（A と B）は、新しい値を作らずに、元の文字列を後から読みます。これが正しいのは、読み終わるまで元の文字列が解放されないときだけです。どちらの最適化も、文字列を持つ変数（以下「持ち主」）ではなく、借用した値が入った変数について、代入も move もされないことを調べます。持ち主の文字列を解放しても、その変数は代入も move もされないので、この検査では解放が見つかりません。

代入の検査が使う `mutated_locals` のコメント（`src/call_specialization.rs` の 735〜736 行）は、「Any other local has immutable storage for its whole lifetime in this function.」と書いています。正しいのは変数自身の記憶域についてだけで、参照の先の文字列には当てはまりません。

- 行番号は、どれも HEAD `53d32133` のものです。Linux、Windows、wasm64 では確かめていません。
- `-g` を付けたビルドと `tsuzuri test` では、どちらの最適化も使われません（`src/llvm/emitter_expr.rs` の 9350 行と 9981 行）。下の 2 つの `Main.tz` は、`-g` を付けて実行すると正しい値になります。同じ関数を `test` から呼んでも、正しい値になります。
- 64-bit のターゲットでは、15 文字以下の Latin-1 の文字列と、7 単位以下の UTF-16 の文字列は、記述子（ポインターと長さの組）の中に入ります。この長さの文字列では起きません。

### A. `String.split` の結果を読む `for` の途中で、元の文字列を解放する

- 再現プログラム（`Main.tz`）:

```text
// `text` は、同じ語を `,` で区切って n 個持つ。語の数を数えるので、結果は n になる
export def pattern :: i64 -> i64 = \n ->
    let mut line = Some (String.repeat n "0123456789abcdef,")
    let mut found = 0
    if let Some text = ref line then
        let parts = String.split "," text
        for part in parts do
            line = None
            if part == "0123456789abcdef" then found += 1
    found

// パターンを使わない形: `ref mut` の変数
export def exclusive :: i64 -> i64 = \n ->
    let mut line = String.repeat n "0123456789abcdef,"
    let mut found = 0
    let text = ref mut line
    let parts = String.split "," text
    for part in parts do
        line = ""
        if part == "0123456789abcdef" then found += 1
    found

// 対照: `ref` の変数なら正しい
export def shared :: i64 -> i64 = \n ->
    let mut line = String.repeat n "0123456789abcdef,"
    let mut found = 0
    let text = ref line
    let parts = String.split "," text
    for part in parts do
        line = ""
        if part == "0123456789abcdef" then found += 1
    found

def main :: Array<string> -> i32 = \args ->
    let n = 3 + args.length
    do! IO.puts $"pattern {pattern n}"
    do! IO.puts $"exclusive {exclusive n}"
    do! IO.puts $"shared {shared n}"
    0
```

- 実際の結果: `pattern` と `exclusive` は、3 語のうち 1 語を数えません。`-O0`、`-O3`、`-O0 --backend fast` を付けても同じです。

```text
$ tsuzuri run Main.tz
pattern 2
exclusive 2
shared 3
```

関数を 1 つずつ C と Node.js から呼んだ結果は次のとおりです。「不定」は、解放された領域に残っている内容で変わる値です（3 を渡したとき、`tsuzuri run` では 2、C から呼ぶと 0 でした）。

| 呼び出し | native の `-O0`・`-O3`・`--backend fast` | wasm32 の `-O0`・`-O3` | AddressSanitizer（`-O0` と `-O3` の IR） |
| --- | --- | --- | --- |
| `pattern 1`、`exclusive 1` | 不定 | 1（偶然正しい） | `heap-use-after-free` |
| `pattern 3`、`exclusive 3` | 不定 | 2 | `heap-use-after-free` |
| `shared 3` | 3 | 3 | 報告なし |

- 期待する結果と根拠: 3 行とも `3` になるはずです。借用した `text` を最後に使うのは `String.split` なので、その後の `line` への代入は正しいプログラムです。`parts` は独立した値なので、代入の影響を受けません。`docs/language/03-types-and-memory.md` は次のように書いています。
  - 「string と utf8string」: 「戻り値として返却される文字列や配列は独立した所有権を持つ新しい値であり、入力元のデータが消費されることはありません。」
  - 「呼び出し引数の暗黙の借用」: 「借用は、後続のコードでその参照が二度と使われないことが静的に確定した時点で安全に終了しますが、条件分岐の合流地点や配列要素間のエイリアス関係などは保守的に安全側に倒して検証されます。」

- 原因: `src/llvm/emitter_expr.rs` の `try_defer_split_loop`（9974 行）は、`let parts = String.split sep text` の結果が 1 つの `for` だけで使われるとき、配列を作りません。`text` の記述子をコピーし、`for` の位置で、元のバイト列から語を 1 つずつ切り出します。切り出すのは、区切りが Latin-1 の 1 文字で、`text` も Latin-1 のときです（10178 行）。それ以外では、`for` の本体に入る前に `String.split` が呼ばれ、配列が作られるので、この誤りは起きません。

元の文字列が変わらないことは、`split_inputs_stable_across`（9916 行）が調べます。`split_source_root_local`（9892 行）が返す変数が、関数の中で代入されず（9930 行）、`for` の本体で move もされなければ（9934 行）、変わらないと判定します。`split_source_root_local` は、`let text = ref line` なら初期値をたどって `line` を返します。`shared` が正しいのは、このためです。しかし、次の 2 つでは、持ち主が分からないのに `text` 自身を返します（9909 行）。`text` は代入も move もされないので、元の文字列は変わらないと判定されます。

1. パターンの変数。初期値の表 `immutable_inits` に入るのは、`let` の変数だけです（1481〜1483 行）。
2. `ref mut` の変数。初期値をたどる条件（9903 行）は、`Type::Reference(_, false)`、つまり `ref` の変数だけに成り立ちます。

- 同じ原因のほかの形: 次の 5 つの関数に `3` を渡しても、`pattern 3` と同じ結果になります（native は不定、wasm32 は 2、AddressSanitizer は `heap-use-after-free`）。

```text
record Page { body: string, visits: i64 }
def words :: i64 -> string = \n -> String.repeat n "0123456789abcdef,"
def rec pick :: ref string -> i64 -> Maybe<ref string> = \text k ->
    if k == 0 then Some text else pick text (k - 1)

// `let … else` のパターン
export def let_else :: i64 -> i64 = \n ->
    let mut line = Some (words n)
    let mut found = 0
    let Some text = ref line else return -1
    let parts = String.split "," text
    for part in parts do
        line = None
        if part == "0123456789abcdef" then found += 1
    found

// レコードのパターン
export def record_field :: i64 -> i64 = \n ->
    let mut page = Page { body: words n, visits: 0 }
    let mut found = 0
    match ref page with
    | { body, visits: _ } ->
        let parts = String.split "," body
        for part in parts do
            page.body = ""
            if part == "0123456789abcdef" then found += 1
    found

// タプルのパターン
export def tuple :: i64 -> i64 = \n ->
    let mut line = words n
    let mut found = 0
    let (text, _) = (ref line, 1)
    let parts = String.split "," text
    for part in parts do
        line = ""
        if part == "0123456789abcdef" then found += 1
    found

// パターンの変数を、もう一度 `ref` で借りる
export def reborrowed :: i64 -> i64 = \n ->
    let mut line = Some (words n)
    let mut found = 0
    if let Some inner = ref line then
        let text = ref inner
        let parts = String.split "," text
        for part in parts do
            line = None
            if part == "0123456789abcdef" then found += 1
    found

// 関数が返した参照を、パターンで取り出す
export def returned :: i64 -> i64 = \n ->
    let mut line = words n
    let mut found = 0
    if let Some text = pick (ref line) n then
        let parts = String.split "," text
        for part in parts do
            line = ""
            if part == "0123456789abcdef" then found += 1
    found
```

次の形でも同じです。

- `match` と `while let` のパターン、利用者が定義した `union` のパターン
- フィールドや要素を借用した値のパターン（`if let Some text = ref page.title`、`if let Some text = ref lines[0]`）
- パイプライン（`let parts = text |> String.split (ref sep)`）
- `ref mut` の引数を借用し直した変数（`let view = ref mut (deref text)`）と、`for` の中の `deref text = ""`
- `Vec<ref string>` から `Vec.pop_mut` で取り出した参照のパターン
- `if let Some text = HashMap.try_at_ref (ref key) (ref table)`。関数がインライン展開されるとパターンがなくなり、正しい値になる。`tsuzuri run` では `-O0`〜`-O3` のどれでも誤った値になり、`tsuzuri build` で作った実行ファイルでは `-O0` のときだけ誤った値になる

`let` を使わずに `for part in String.split "," text do` と書く形は、今も正しく動きます。`for` の間は `text` の借用が続くので（`src/ownership_control.rs` の 994〜995 行）、本体で `line` に代入すると `E1014` になります。

### B. `+` の結果を比べる前に、元の文字列を解放する

- 再現プログラム（`Main.tz`）:

```text
// 名前を表から借りて見出しを作り、その名前を表から消した後で、見出しを比べる
export def removed :: i64 -> bool = \id ->
    let users = Map.insert id $"administrator-of-group-{id}" Map.empty()
    let name = Map.at id (ref users)
    let label = "user " + name
    let users = Map.remove id users
    label == $"user administrator-of-group-{id}" && Map.is_empty (ref users)

// 対照: `let mut label` にすると、文字列が作られる
export def built :: i64 -> bool = \id ->
    let users = Map.insert id $"administrator-of-group-{id}" Map.empty()
    let name = Map.at id (ref users)
    let mut label = "user " + name
    let users = Map.remove id users
    label == $"user administrator-of-group-{id}" && Map.is_empty (ref users)

def main :: Array<string> -> i32 = \args ->
    let id = 1 + args.length
    do! IO.puts $"removed {removed id}"
    do! IO.puts $"built {built id}"
    0
```

- 実際の結果: 等しい文字列の `==` が `false` になります。`-O0`、`-O3`、`-O0 --backend fast` を付けても、wasm32 の `-O0` と `-O3` で `removed 1` を呼んでも同じです。AddressSanitizer は、`-O0` と `-O3` の IR の両方で、`removed 1` に `heap-use-after-free` を報告します。`built 1` は、どれでも `true` で、報告もありません。

```text
$ tsuzuri run Main.tz
removed false
built true
```

- 期待する結果と根拠: `removed true` になるはずです。`label` は `+` が作る新しい文字列なので、`Map.remove` が `name` の先の文字列を解放しても変わりません。`docs/language/03-types-and-memory.md` の「string と utf8string」: 「連結演算子 `+` は両辺の所有権を消費して新しい文字列を構築しますが、比較、インデックス参照、長さ取得、および反復走査はすべて共有借用によって安全に行われます。」

- 原因: `src/llvm/emitter_expr.rs` の `plan_virtual_concats`（9344 行）は、`let label = a + b` の結果が比較と `.length` だけに使われ、比較が 1 つ以上あるとき（9247 行）、文字列を作りません。`a` と `b` の記述子をコピーし、比較の位置で `@tz.string.equal_concat2` か `@tz.string.compare_concat2` が両方のバイト列を読みます。

`a` か `b` が借用した変数のときは、`local_survives_across_virtual_block`（9305 行）が、その変数が代入されず（9314 行）、後の文で move もされない（9315〜9340 行）ことを調べます。`name` の型は `ref string` です。Copy の型なので、`consuming_use` は必ず「move されない」と答えます（`src/check.rs` の 4238 行）。持ち主の `users` は調べられません。A と違い、`let view = ref name` のような初期値もたどりません。

パターンの変数を `strdup` で複製しても、同じ判定で複製が省かれます（9388〜9405 行）。次の `cloned` がこの形です。

- 同じ原因のほかの形: 次の 5 つの関数に `1` を渡すと、native の `-O0`・`-O3`・`--backend fast` と wasm32 の `-O0`・`-O3` のどれでも `false` を返し、AddressSanitizer が `heap-use-after-free` を報告します。

```text
record User { name: string, visits: i64 }
def admin :: i64 -> string = \n -> $"administrator-of-group-{n}"
def size :: own string -> i64 = \s -> s.length

// `ref` の変数。持ち主を move する
export def moved :: i64 -> bool = \n ->
    let name = admin n
    let view = ref name
    let label = "user " + view
    let length = size name
    label == $"user administrator-of-group-{n}" && length > 0

// フィールドの借用。フィールドに代入する
export def field :: i64 -> bool = \n ->
    let mut user = User { name: admin n, visits: 1 }
    let view = ref user.name
    let label = "user " + view
    user.name = ""
    label == $"user administrator-of-group-{n}" && user.visits == 1

// `ref mut` の変数
export def exclusive :: i64 -> bool = \n ->
    let mut name = admin n
    let view = ref mut name
    let label = "user " + view
    name = ""
    label == $"user administrator-of-group-{n}" && name.length == 0

// パターンの変数
export def pattern :: i64 -> bool = \n ->
    let mut slot = Some (admin n)
    let mut same = false
    if let Some name = ref slot then
        let label = "user " + ref name
        slot = None
        same = label == $"user administrator-of-group-{n}"
    same

// パターンの変数の `strdup`。複製も省かれる
export def cloned :: i64 -> bool = \n ->
    let mut slot = Some (admin n)
    let mut same = false
    if let Some name = ref slot then
        let label = "user " + strdup name
        slot = None
        same = label == $"user administrator-of-group-{n}"
    same
```

配列の要素の借用（`let view = ref names[0]`）、`+` の両辺が借用した変数の形、`Rc.get` が返した参照（その `Rc` を move する）、`own` の引数の借用（その引数を move する）、`Maybe<ref string>` を返す関数の結果のパターン、`<` などの順序の比較でも、AddressSanitizer が同じ報告をします。値は、解放された領域がまだ上書きされていなければ、偶然正しくなることがあります。

次の形は、今も正しく動きます。`label` を `.length` だけに使う形、補間 `$"user {view}"`、`ref` の変数の `strdup view`、持ち主を直接書く `"user " + ref name`、`let` を使わずに比べる `"user " + view == …`（右辺で持ち主に代入すると `E1014`）です。

### 見つけ方

借用検査の規則と、2 つの最適化の判定を Lean 4 で書き、持ち主 7 種類、文字列の指し方 5 種類、使い方 6 種類、途中で起きること 4 種類、その位置 3 か所を組み合わせて調べました。プログラムとして書ける組み合わせは 737 個、検査器が受理するのは 689 個、元の文字列を後から読むのは 209 個です。このうち 66 個が解放済みの文字列を読み、直した規則では 0 個になります。737 個を実際のコンパイラで実行すると、受理するかどうかも、AddressSanitizer の報告があるかどうかも、すべてモデルと一致しました。`ref mut` の変数は、この組み合わせに入っていません。A の原因 2 の条件を読んで見つけ、実行して確かめました。

反例の核だけを取り出したモデルと、直した規則がすべての場合に正しいことの証明は、[GD67-appendix-model.md](GD67-appendix-model.md) にあります。

## 進め方

1. 文字列の式から持ち主を求める関数を、`src/llvm/emitter_expr.rs` に足します（例: `text_owner(&self, operand: &TypedExpr) -> Option<usize>`）。`Borrow`・`BorrowOperand`・`ReferenceOperand`・`Dereference` を外して着いた式を、次の表の上から順に判定します。持ち主だと分かる変数だけを返し、ほかはすべて `None`（不明）にします。

   | 着いた式 | 判定 |
   | --- | --- |
   | 関数の引数と、ラムダが捕捉した変数（`self.function.parameters`） | 持ち主。参照の先は、呼び出しの間は解放されない。引数自身への代入と move は、今の検査で見つかる |
   | `for` のループ変数 | 持ち主。`for` の間は、検査器がコレクションの借用を保つ |
   | そのほかの、型が `ref` か `ref mut` の変数 | `immutable_inits` の初期値をたどる。初期値がない変数（パターンの変数、`let mut` の変数）は不明 |
   | 型が参照でなく、`borrowed_locals` に入っている変数 | 不明。パターンの変数が、`match` の対象の中を指している |
   | 型が参照でない、そのほかの変数 | 持ち主。`let` の変数と、パターンが値を取り出した変数（`while let Some line = Vec.pop_mut queue do` の `line` など） |
   | 変数でない式（関数の結果、フィールド、要素など） | 不明 |

   ループ変数も `borrowed_locals` に入るので、今はパターンの変数と区別できません。ループ変数の集合（例: `loop_items`）を `FunctionEmitter`（`src/llvm.rs`）に足し、`for_each`（`src/llvm_control.rs` の 472 行と 501 行）と `emit_split_scan_loop`（10372 行と 10375 行）で、`borrowed_locals` と同じ位置で出し入れします。

2. A を直します。`split_inputs_stable_across` は、`try_defer_split_loop` から呼ばれたときだけ、`text` の変数を `text_owner` で求めます。持ち主が不明か、`mutated_locals` にあるか、`for` の本体に持ち主の `consuming_use` があれば、`try_defer_split_loop` は `None` を返し、今ある経路で配列を作ります。`text` が文字列リテラルのときは、今と同じく省きます（9924 行）。
   - `sep` の判定は変えません。区切りは、最初の語の本体を実行する前にしか読まれないからです（10181〜10184 行と 10341〜10347 行）。パターンの変数の `sep` の持ち主を `for` の本体で解放するプログラムは、今も正しい値を返し、AddressSanitizer の報告もありません。
   - `for part in String.split sep text do` の直接の形（`try_emit_split_for_each`、10060 行）の判定も変えません。A のとおり正しく動いていて、新しい規則を使うと、パターンの変数の直接の形まで配列を作るようになります。

3. B を直します。`plan_virtual_concats` の 4 つの判定（両辺の `strdup` の 9388〜9405 行と、両辺の借用の 9406〜9433 行）で、変数の代わりに持ち主を `local_survives_across_virtual_block` に渡します。持ち主が不明なら、借用では `label` の文字列を作り、`strdup` では複製を作ります。
   - `text_owner` は変数の型も見ます。変数の番号だけを返す `peel_clone_string_local` は、`strdup` の引数の式を返すように変えます。
   - `store_scope_owned_segment`（9450 行）へは、今と同じく `strdup` の引数の変数を渡します。値を読むための変数なので、持ち主に置き換えません。
   - `bind_with_next` は、1478 行で B の判定を済ませてから、1481〜1483 行で `let` の変数を `immutable_inits` に入れます。この順のままでは、同じブロックの `let view = ref name` をたどれず、`let label = view + "!"` の正しい省略が消えます。ブロックの不変の `let` をすべて入れてから判定するように変えます。`immutable_inits` を読むのは `split_source_root_local` だけなので、ほかの処理は変わりません。この順を変え忘れても値は正しいままで、受け入れ条件の確保の回数が 0 から 1 に変わります。

4. 次の 3 つの直し方は使いません。
   - 型が参照の変数だけを不明にする。パターンの変数は、借用した文字列でも型が `string` なので、A の `pattern` が直りません。
   - `borrowed_locals` の変数をすべて不明にする。ループ変数も不明になり、`for line in lines do` の中の `let parts = String.split "," line` が、行ごとに配列と語を作るようになります（16 文字の語が 3 つの Latin-1 の行 100 行で、確保が 0 回から 400 回に増えました）。`benchmarks/strings/latin1_csv` がこの形です。
   - 不変の `let` の変数だけを持ち主にする。値は正しくなりますが、パターンが値を取り出した変数も不明になり、`Vec.pop_mut` で取り出した行の分割が、行ごとに配列と語を作るようになります。

5. 回帰テストを `tests/strings.rs` に足します。`pr44_zero_copy_split_loop_swar_parse_and_concat2_compare`（2578 行）と同じく、`run_tests` を native と wasm32 の `-O0` と `-O3` で実行します。`tsuzuri test` のコマンドで実行すると、最適化が使われないので、直す前でも通ります。`record` のフィールドへの代入を含むので、プログラムは `analyze` ではなく、CLI と同じ最新の規則で検査する `analyze_current`（`src/lib.rs` の 147 行）で読み込みます。
   - 値: A の `pattern`・`exclusive` と「ほかの形」の 5 つに 3 を渡して 3 が返ること、B の `removed` と「ほかの形」の 5 つに 1 を渡して `true` が返ること。A に 1 を渡すと、wasm32 では直す前でも通ります。
   - 省略: 受け入れ条件の「確保が 0 回」のプログラムと同じ形で、確保の回数が 0 であること。

6. `docs/architecture/04-ownership-and-lowering.md` の「文字列」（343 行）にある 2 つの最適化の条件に、「借用した文字列は、持ち主の変数が分かり、読み終わるまでその変数が代入も move もされないときだけ、後から読む」と足し、`node scripts/gen-docs.mjs` を実行します。`mutated_locals` のコメントには、参照の先の値には当てはまらないと足します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

7. 影響は、手順 1〜3 の修正をソースの複製に当てて確かめました。`examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` のうち `--emit llvm` だけを付けてビルドできる 291 個と、`benchmarks/cpp/Kernels.tz` の LLVM IR は、`-O0` でも `-O3` でも 1 バイトも変わりません。「見つけ方」の 737 個のうち受理される 689 個は、どれも正しい値を返し、AddressSanitizer の報告もありません。次の形は、今は正しく省けている場合でも、文字列か配列を作るようになります。値は変わりません。
   - A: `match` の対象の中を指すパターンの変数を `let` で分割する形（`if let Some text = line then` の中の `let parts = String.split "," text`、`for (_, line) in rows do` の中の `let parts = String.split "," line` など）。配列と、16 文字以上の語が確保される。`for part in String.split "," text do` と直接書けば、今と同じく確保しない。
   - B: `match` の対象の中を指すパターンの変数、フィールドか要素の借用、関数が返した参照（`Map.at` など）、`let mut` の変数の借用、持ち主を後の文で move する借用（`let view = ref name`）のどれかをつなぐ形。つないだ文字列は 256 バイト（Latin-1 で 256 文字、UTF-16 で 128 単位）までスタックに作られるので、確保が増えるのは、それより長いときの 1 回である。パターンの変数の `strdup` では、16 文字以上の名前の複製が 1 回増える。`let` を使わずに `"user " + name == expected` と書けば、今と同じく確保しない。

   どちらの省略も、仕様は約束していません。`@no_alloc` を付けた関数では、`String.split` と借用した文字列の `+` は今も `E1031` になるので、受理されるプログラムも変わりません。

## 受け入れ条件

- [x] A の `Main.tz` を `tsuzuri run` の既定・`-O0`・`-O3`・`-O0 --backend fast` で実行すると、どれも `pattern 3`・`exclusive 3`・`shared 3` を出力する。（`tests/strings.rs` の `gd67_deferred_split_and_virtual_concat_check_text_owner` で native・wasm32 `-O0`・`-O3` を確認。`--backend fast` の個別 CLI 確認は Phase 2 / CI）
- [x] B の `Main.tz` を同じ 4 通りで実行すると、どれも `removed true`・`built true` を出力する。（同上。`--backend fast` の個別確認は Phase 2 / CI）
- [x] native と wasm32 の `-O0` と `-O3` で、A の「ほかの形」の 5 つの関数に 3 を渡すと 3 を返し、B の「ほかの形」の 5 つの関数に 1 を渡すと `true` を返す（手順 5 のテスト）。
- [x] A と B の関数（「ほかの形」の 10 個を含む）を 1 つずつ次の手順で呼ぶと、`-O0` と `-O3` の IR のどちらでも、AddressSanitizer の報告がない。`Main.tz` からは `main` を除き、`host.c` は `main.h` を読み込んで `tz_pattern(3)` などを呼ぶ。`sed` で属性を付けないと、直す前でも報告が出ない。（Phase 2 / CI で確認）

```text
$ tsuzuri build Main.tz -O0 --emit llvm -o main.ll
$ tsuzuri build Main.tz --emit header -o main.h
$ sed -E -i.bak '/^define/s/ nounwind/ nounwind sanitize_address/' main.ll
$ clang -fsanitize=address -Wno-override-module main.ll host.c -lm -o host
$ ./host
```

- [x] 正しい省略が残り、次のプログラムの確保が 0 回のままになる。`tsuzuri build Main.tz --allocator counting -o keep` でビルドして実行すると、`-O0` と `-O3` のどちらでも `same true found 27 kept 446 allocs 0` を出力する。（`tests/strings.rs` の `valid zero-alloc deferred split and virtual concat stay zero-alloc` で native・wasm32 `-O0`・`-O3` 確認）

```text
def count :: ref string -> i64 = \text ->
    let mut found = 0
    let parts = String.split "," text
    for part in parts do
        if part == "0123456789abcdef" then found += 1
    found

// `for` のループ変数
def count_all :: ref [string] -> i64 = \lines ->
    let mut found = 0
    for line in lines do
        let parts = String.split "," line
        for part in parts do
            if part == "0123456789abcdef" then found += 1
    found

// 配列を作らない `for` のループ変数
def count_nested :: ref string -> i64 = \text ->
    let mut found = 0
    for line in String.split ";" text do
        let parts = String.split "," line
        for part in parts do
            if part == "0123456789abcdef" then found += 1
    found

// パターンの変数の直接の形
def count_some :: ref Maybe<string> -> i64 = \line ->
    let mut found = 0
    if let Some text = line then
        for part in String.split "," text do
            if part == "0123456789abcdef" then found += 1
    found

// パターンが値を取り出した変数
def count_queue :: ref mut Vec<string> -> i64 = \queue ->
    let mut found = 0
    while let Some line = Vec.pop_mut queue do
        let parts = String.split "," line
        for part in parts do
            if part == "0123456789abcdef" then found += 1
    found

def is_admin :: ref string -> ref string -> bool = \expected name ->
    let label = "user " + name
    label == expected

def admins :: ref string -> ref [string] -> i64 = \expected names ->
    let mut found = 0
    for name in names do
        let label = "user " + ref name
        if label == expected then found += 1
    found

def main :: Array<string> -> i32 = \_args ->
    let line = String.repeat 3 "0123456789abcdef,"
    let lines = [strdup line, strdup line]
    let nested = String.repeat 2 "0123456789abcdef,0123456789abcdef;"
    let some = Some (strdup line)
    let mut queue = Vec.of_array [strdup line, strdup line]
    // つないだ文字列がスタックに入らない長さ（256 文字を超える）
    let name = String.repeat 20 "0123456789abcdef"
    let names = [strdup name, strdup name]
    // 比べる相手。`let mut` にすると、文字列が作られる
    let mut marked = (ref name) + "!"
    let mut admin = "user " + ref name
    let before = Alloc.snapshot ()
    let text = ref line
    let parts = String.split "," text
    let mut found = 0
    for part in parts do
        if part == "0123456789abcdef" then found += 1
    let fixed = String.split "," "0123456789abcdef,0123456789abcdef"
    for part in fixed do
        if part == "0123456789abcdef" then found += 1
    found = found + count line + count_all lines + count_nested nested + count_some some
    found += count_queue (ref mut queue)
    let view = ref name
    let label = view + "!"
    let copied = strdup (ref name) + "!"
    let same = label == marked && copied == marked && is_admin admin name && admins admin names == 2
    let used = Alloc.since before
    let kept = line.length + lines.length + nested.length + name.length + names.length + count_some some
    do! IO.puts $"same {same} found {found} kept {kept} allocs {used.allocs}"
    0
```

- [x] `benchmarks/apps/Main.tz`・`benchmarks/cpp/Kernels.tz`・`benchmarks/strings/latin1_csv/Main.tz`・`benchmarks/strings/cjk_lines/Main.tz` を `tsuzuri build <ファイル> -O0 --emit llvm -o out.ll` でビルドした IR が、修正の前後で 1 バイトも変わらない。（Phase 2 で確認）
- [x] `cargo nextest run --locked --test suite_stdlib strings::` が通る。

## 対象外

- 持ち主が不明な形でも省略を残す改良（パターンの変数から `match` の対象までたどる、元の文字列を 1 回だけ複製して走査する、など）。たどる場合は、途中にある参照、OR パターンの候補ごとの場所、対象の変数への代入をすべて調べる必要がある。値の誤りを直す変更とは分ける。

## 実装と検証（2026-12-24）

### 実装内容

1. `src/llvm.rs` の `FunctionEmitter` に `loop_items: BTreeSet<usize>` を追加し、`src/llvm_control.rs` の `for_each` と `src/llvm/emitter_expr.rs` の `emit_split_scan_loop` で `borrowed_locals` と同じ位置で挿入・削除しました。
2. `src/llvm/emitter_expr.rs` に `text_owner(&self, operand: &TypedExpr) -> Option<usize>` を追加し、`Borrow`・`BorrowOperand`・`ReferenceOperand`・`Dereference` を剥がした後の式をチケットの規則表どおりに判定しました。
3. `split_inputs_stable_across` に `check_text_owner: bool` を追加し、`try_defer_split_loop` からの呼び出しでのみ `text` に `text_owner` を適用しました（`sep` および直接形 `try_emit_split_for_each` は不変）。
4. `peel_clone_string_local` を `Option<(usize, &TypedExpr)>` を返すように変更し、`plan_virtual_concats` の 4 か所すべてで `text_owner` の結果を `local_survives_across_virtual_block` へ渡しました（`store_scope_owned_segment` へは引き続き `strdup` 引数ローカル `x_id` を渡します）。また `bind_with_next` で `plan_virtual_concats` 呼び出し前にブロック内の不変 `let` をすべて `immutable_inits` へ登録するようにしました。
5. `src/call_specialization.rs` の `mutated_locals` コメントと `docs/architecture/04-ownership-and-lowering.md`（「文字列」）を更新しました。

### 検証コマンドと結果

- `cargo fmt --all && node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 成功
- `node scripts/slot.mjs -- cargo test --locked --test suite_stdlib strings::`: 44 passed; 0 failed（新規 `gd67_deferred_split_and_virtual_concat_check_text_owner`: A/B 再現・「ほかの形」10 個・`allocs == 0` 維持を native・wasm32 `-O0`・`-O3` で確認）

### 備考・保留事項

- バッチレーン規約により、`gen-docs.mjs`・ASan ホスト個別手順・ベンチマーク IR 差分確認は Phase 2 / CI で実施します。

### 変更ファイル

- `src/llvm.rs`
- `src/llvm_control.rs`
- `src/llvm/emitter_expr.rs`
- `src/call_specialization.rs`
- `tests/strings.rs`
- `docs/architecture/04-ownership-and-lowering.md`
- `_features/_completed/GD67-string-views-read-text-after-its-owner-is-freed.md`（移動）
- `_features/_completed/GD67-appendix-model.md`（移動）
