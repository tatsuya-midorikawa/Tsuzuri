# GD78: 所有値と関数値（または参照）を両方持つ値を `Maybe`・`Result`・共用体に入れると、`==` や `deriving` が `E1012` で拒否される

| 項目 | 内容 |
| --- | --- |
| ID | GD78 |
| 分類 | 不具合（仕様が受理すると書いているプログラムの拒否。`deriving` が合成した本体で、ペイロードの束縛をムーブと数える） |
| 優先度 | P3（起きるのは、非 Copy で、関数値か参照を含む型に `Eq` などのインスタンスを自分で書き、その値を共用体に入れたときだけ。コンパイル時に拒否されるので、誤った結果にはならない。フィールドのパターンで比較を手書きすれば避けられる） |
| 規模 | S |
| 依存 | GD64・GB02（どちらも先に直す。先に直さないと、今は `E1012` で止まる `Maybe` の比較の一部が、解放済みのメモリを読むようになる。「進め方」2） |
| 後続 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 関連 | B13・A11・GB63・GA83 |
| 親 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 状態 | todo |
| 起票 | 2026-12-23（GD64 を確かめる途中で見つけ、起票の担当がクラス・ペイロード・入れ物の組み合わせを列挙して調べた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様が受理すると書いているプログラムを受理する修正。手書きの `match` の規則は変えない） |
| 影響 | `Maybe`・`Result` と、`deriving (Eq, Ord, Hash, Display, Encode)` のある共用体。型検査の後の所有権の検査で拒否されるので、最適化レベルとターゲットによらない |
| 主な影響ファイル | `src/check.rs`（`TypedMatchArm::views`、`Local`）, `src/ownership_control.rs`（`eval_match`）, `src/ownership.rs`（`same_local_shape`）, `src/derive.rs`（`Build::union`）, `tests/deriving.rs`, `tests/fixtures/maybe_result_instances/Main.tz`, `tests/features.mjs`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
record Rule { name: string, accepts: i64 -> bool }

instance Eq<Rule> {
    fn eq a b = a.name == b.name
    fn ne a b = a.name != b.name
}

def rule :: i64 -> Rule = \n -> Rule { name: $"rule {n}", accepts: \x -> x > n }

def main :: unit -> i32 = \() ->
    let a = rule 3
    do! IO.puts $"{a == rule 3} {[rule 3] == [rule 4]}"
    let b = Some (rule 3)
    do! IO.puts $"{b == Some (rule 3)} {b != None}"
    0
```

- 実際の結果: `Rule` どうしと配列の比較（12 行目）は受理され、`Maybe` の比較だけが拒否されます。13・14 行目を消すと、`true false` を表示します。

```text
$ tsuzuri run Main.tz
./Main.tz:14:20: error[E1012]: cannot move a non-Copy value out of a reference
  14 |     do! IO.puts $"{b == Some (rule 3)} {b != None}"
    |                    ^
  note: reported inside 'Maybe.$instance.171.eq', which this call uses as 'ref Maybe<Main.Rule> -> ref Maybe<Main.Rule> -> bool'
    --> std/Maybe.tc:4:15
  4 |     deriving (Eq, Ord, Display, Hash, Default)
    |               ^
  help: the standard library function cannot be used with these types here; call it with other types or write the loop at this call
```

- 期待する結果と根拠: 受理され、`true false` と `true true` の 2 行を表示するはずです。
  - `docs/language/01-overview-and-declarations.md` の「関数のコンパイル時定数パラメーターと明示特殊化」: 「比較演算子 `==`、`!=`、`<`、`<=`、`>`、`>=` は、すべての型において非消費（non-consuming）の操作です。左辺から右辺の順序でメモリ上の場所を共有借用し」
  - 同じ章の「自動導出（`deriving`）」: 「union はタグの一致を確認した後に対応するペイロードを比較します。」

- 原因（行番号は HEAD `53d32133` のもの）: 共用体のインスタンスの本体は、`src/derive.rs` の `Build::union`（1246 行）が合成します。`eq` は、参照で受け取った 2 つの値を `match` で照合し、ペイロードを `$payload_left` と `$payload_right` に束縛して、ペイロードの型の `Eq.eq` へ貸します（1546・1568 行）。`Hash`・`Display`・`Encode` も、`$payload` に束縛して貸すだけで、ムーブしません。
  しかし、参照の先のペイロードをビュー（所有しない束縛）にする条件は、「非 Copy で、`Type::carries_loans`（`src/check.rs` の 1087 行）が偽の型」です。関数値か参照を含む型では偽にならないので、`src/ownership_control.rs` の `eval_match` は 1238〜1240 行の条件から外れ、1265 行で束縛をムーブ（`Use::Consume`）として評価し、`E1012` になります。コード生成が使う `TypedMatchArm::views`（`src/check.rs` の 3778〜3782 行）にも同じ条件があります。
  この条件は、利用者が書く `match` で、ビューから取り出した借用が節の外へ出るのを防ぐためのものです。合成した本体は貸すだけなので、当てはまりません。

- 同じ原因のほかの形: ペイロードの型 11 個、入れ物 9 個（`Maybe`、`Result`、`deriving` のある共用体、そのジェネリック版、匿名共用体、リスト、配列、タプル、`deriving` のあるレコード）、演算 6 個（`==`、`!=`、`<`、`Hash.hash`、`$"{a}"`、`Json.encode_utf8`）の組み合わせ 594 個をすべて検査しました。`E1012` は 176 個です。型にそのクラスのインスタンスがない組み合わせ（`Vec<Op>` の `==`、`Result` の `Encode` など）は、`E1005` か `E1025` になるので、表から除きます。

| ペイロードの型 | `Maybe`・`Result`・`deriving` のある共用体 | 配列・リスト・タプル・レコード・匿名共用体 |
| --- | --- | --- |
| 非 Copy で、関数値か参照を含む: `Rule`、`record View {r} { name: string, ids: ref {r} [i64] }`、`(string * Op)`、`[Rule]`、`Owned.Function` を持つレコード、`Vec<Op>`（`Encode` だけ） | どの演算も `E1012` | 受理（タプルの `Encode` だけは `E1012`。「対象外」を参照） |
| `Maybe<Rule>`（入れ子） | どの演算も `E1012` | `E1012`（内側の `Maybe` が原因） |
| Copy: `record Op { id: i64, run: i64 -> i64 }`、`[Op]`、`[\|Op\|]` | 受理 | 受理 |
| 所有値だけ: `record Plain { name: string, limit: i64 }` | 受理 | 受理 |

  利用者の共用体では、比較を書かなくても、宣言だけで拒否されます。再現プログラムの 8 行目に `union Slot = Empty | Full of Rule deriving (Eq)` を足すと、次のエラーも出ます。

```text
./Main.tz:8:45: error[E1012]: cannot move a non-Copy value out of a reference
  8 | n Slot = Empty | Full of Rule deriving (Eq)
    |                                         ^
```

- 見つけ方: 上の列挙と、出たエラーの位置から調べました。モデルは使っていないので、付録はありません。

## 進め方

1. 束縛をビューにしてよいかの判定を、`Local` のメソッド 1 つ（例: `may_be_view`）にまとめ、`TypedMatchArm::views` と `eval_match` の両方から呼びます。規則は「束縛の型が借用を持たない（今の条件）、または、`Build::union` が合成したペイロードの束縛である」です。
   - 後者は、`Provenance::Generated` と名前の先頭で見分けます（`Local::hides_narrowed`・`retags_payload` と同じ方法）。先頭の文字列は `src/check.rs` の定数にし、`src/derive.rs` の `$payload`・`$payload_left`・`$payload_right` を、ほかと重ならない `$derived_payload…` に変えます。`$payload` のままだと、`src/llvm_simplify.rs` の 1508 行が作る `let` の束縛 `$payload_<番号>` にも一致します（今は `match` の束縛ではないので判定を通りませんが、区別がなくなります）。
   - `src/ownership.rs` の `same_local_shape`（380 行）は、名前で見分ける性質を 1 つずつ比べて、前の検査の結果を再利用してよいかを決めます。新しい性質もここに足します。
   - `views` と `eval_match` の片方だけを変えてはいけません。`views` だけなら `E1012` が残ります。`eval_match` だけを変えたコンパイラでは、コード生成がペイロードを所有値として解放し、AddressSanitizer が `heap-use-after-free` を報告します。再現プログラムは、そのコンパイラでも正しい 2 行を表示します。誤りが出力に現れるのは、受け入れ条件の 2 つ目のプログラムです（`{a}` が `Some ` だけになる）。
   - 合成した本体でだけ安全な理由を、コメントに書きます。本体はペイロードを同じクラスのメソッドに貸すだけで、その結果（`bool`、`i64u`、`string`、`Json.Value`、`Json.Error`）と書き込み先（`ref mut Vec<ubyte>`）は借用を持てません。残る出口は、`eq` などのインスタンスが、片方の値の借用をもう片方の値の `Mutex` に入れる形です。ペイロードそのものの借用なら、ビューの検査が `E1013` にします。ペイロードの中の参照なら、呼び出しの事実が共用体の `eq` を通して伝わり、`Eq.eq (ref a) (ref b)` の呼び出しが `E1013` になります（どちらも確かめた）。`deriving` にクラスを足すときは、この条件を確かめ直す必要があります。
   - GB63 も同じ 2 か所の `carries_loans` を変えます。先にマージされた側の関数に、もう一方の条件を足します。
   - 採らない案: 借用を持つ値のビューを、手書きの `match` にも許す案。`Checker::view`（`src/ownership_control.rs` の 714 行）は照合した場所の借用だけを記録するので、ペイロードの中の借用も追跡する変更と、仕様（「借用参照を含まないもの」）の変更が要ります。

2. GD64 と GB02 を先にマージします。この 2 つは、演算子のオペランドの借用を記録しない誤りで、レコードの比較では今も解放済みのメモリを読みます。`Maybe`・`Result`・共用体の比較では、このチケットの `E1012` が誤りを隠しています。手順 1 だけを当てたコンパイラは、受け入れ条件の `moved` と `stored` を受理し、AddressSanitizer が `-O0` と `-O3` の両方で `heap-use-after-free` を報告します。2 つの修正と手順 1 を合わせて当てたコンパイラは、どちらも拒否し、再現プログラムと受け入れ条件の 2 つ目のプログラムは正しい出力を表示します。

3. `tests/deriving.rs` にテストを足します。再現プログラムと受け入れ条件の 2 つ目のプログラムを `accepts` に渡し（native と WebAssembly の IR が生成される）、手書きの `match` の 2 つの形が `E1012`、`moved` が `E1014`、`stored` が `E1013` になることを確かめます。値は、`tests/fixtures/maybe_result_instances/Main.tz` と `tests/features.mjs` の `maybe_result_instances` に、`Rule` を持つ `Maybe`・`Result`・共用体の比較・ハッシュ・表示の関数を足して、native と wasm32 で確かめます。

4. `docs/architecture/03-frontend-and-types.md` の 158 行（「非 Copy かつ借用を含まない具象型は」ビューのまま維持される）に、`deriving` が合成した共用体のペイロードもビューになることを足し、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

手順 1 の修正だけをソースの複製に当てて、次を確かめました。

- `E1012` の 176 個のうち 156 個が受理されます。残る 20 個は、すべて `Json` の手書きのインスタンスが原因です（「対象外」）。
- 比較・ハッシュ・表示・`Encode` の 31 回の呼び出しが、native の `-O0`・`-O3`（解放漏れと二重解放の検査つき）、AddressSanitizer の `-O0`・`-O3`、`--backend fast`、wasm32 の `-O0`・`-O3` で、同じ値を返します。誤りの報告はありません。ペイロードは、ヒープの値を捕捉した関数を持つレコード、参照を持つレコード、再帰的な共用体、入れ子の `Maybe` とジェネリックな共用体で、同じ変数どうしの比較、一時値どうしの比較、比較の後でペイロードを取り出して関数を呼ぶ形を含みます。
- `examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` 303 個のうち、`--emit llvm` だけを付けてビルドできる 291 個の `-O0` の LLVM IR は、1 バイトも変わりません。
- 手順 3 の `accepts` と `E1012` のテストを足した `suite_types` の `deriving::`、`suite_stdlib` の `maybe_result::`、`suite_ownership`（487 個）、`tests/features.mjs` の `deriving` と `maybe_result_instances`（関数を足す前のもの）が通ります。

## 受け入れ条件

- [ ] 再現プログラムが、`tsuzuri run` の既定・`-O0`・`-O3`・`-O0 --backend fast` で `true false` と `true true` の 2 行を表示する。
- [ ] 次のプログラムが、同じ 4 つの設定で、下の 6 行を表示する。

```text
record Rule { name: string, run: i64 -> i64 }

instance Eq<Rule> {
    fn eq a b = a.name == b.name
    fn ne a b = a.name != b.name
}

instance Ord<Rule> {
    fn lt a b = a.name < b.name
    fn le a b = a.name <= b.name
    fn gt a b = a.name > b.name
    fn ge a b = a.name >= b.name
}

instance Hash<Rule> {
    fn hash a = Hash.hash (ref a.name)
}

instance Display<Rule> {
    fn display a = strdup a.name
}

instance Encode<Rule> {
    fn encode a = Encode.encode (ref a.name)
    fn encode_into a out = Encode.encode_into (ref a.name) out
}

union Slot = Empty | Full of Rule deriving (Eq, Ord, Hash, Display, Encode)
union Tree = Leaf | Node of Rule * Tree deriving (Eq, Display)

record View {r} { name: string, ids: ref {r} [i64] }

instance Eq<View> {
    fn eq a b = a.name == b.name && a.ids.length == b.ids.length
    fn ne a b = a.name != b.name || a.ids.length != b.ids.length
}

def rule :: i64 -> Rule = \n -> Rule { name: $"rule {n}", run: \x -> x + n }

def main :: unit -> i32 = \() ->
    let a = Some (rule 1)
    let b = Some (rule 2)
    let same = Hash.hash (ref a) == Hash.hash (ref b)
    do! IO.puts $"{a == b} {a != b} {a < b} {same} {a}"
    let ok: Result<Rule, i64> = Ok (rule 1)
    do! IO.puts $"{ok == Ok (rule 1)} {ok == Error 1} {ok}"
    let slot = Full (rule 1)
    let json = Result.get (Json.encode_utf8 (ref slot))
    do! IO.puts $"{slot == Full (rule 1)} {slot >= Empty} {slot} {json}"
    let tree = Node (rule 1, Node (rule 2, Leaf))
    do! IO.puts $"{tree == Node (rule 1, Leaf)} {tree}"
    let ids = [1i64, 2]
    let view = Some (View { name: "v", ids: ref ids })
    do! IO.puts $"{view == Some (View { name: "v", ids: ref ids })}"
    let deep = [Some (Some (rule 1)), None]
    do! IO.puts $"{deep == [Some (Some (rule 1)), None]} {deep}"
    0
```

```text
false true true false Some rule 1
true false Ok rule 1
true true Full rule 1 {"Full":"rule 1"}
false Node (rule 1, Node (rule 2, Leaf))
true
true [Some Some rule 1, None]
```

- [ ] 手書きの `match` は拒否されたままである。再現プログラムの 14 行目を次のどちらに置き換えても、`x` の位置で `E1012` になる。
  - `do! IO.puts (match ref b with | Some x -> x == a | None -> false)`
  - `match ref b with | Some x -> Owned.drop x | None -> ()`
- [ ] 次のプログラムから `stored` を消すと、`tsuzuri check` が `tidy line` の `line` の位置で `E1014` を報告し、`moved` を消すと、`let _ = {` の `{` の位置で `E1013` を報告する（両方を残すと、`E1014` だけが表示される）。

```text
record Line { source: ref string, text: string }

instance Eq<Line> {
    fn eq a b = a.text == b.text
    fn ne a b = a.text != b.text
}

def tidy :: own Maybe<Line> -> Maybe<Line> = \value ->
    match value with
    | Some line -> Some (Line { source: line.source, text: strdup (String.trim (ref line.text)) })
    | None -> None

export def moved :: i64 -> bool = \n ->
    let source = String.repeat n (ref "a")
    let line = Some (Line { source: ref source, text: strdup (ref source) })
    line == tidy line

record Tag {r} { ids: ref {r} [i64], seen: Mutex<[(unit -> i64)]> }

instance Eq<Tag> {
    fn eq a b = {
        let ids = b.ids;
        Mutex.with_lock (ref a.seen) (\slot -> Array.write 0 (\() -> ids[0]) slot);
        a.ids[0] == ids[0]
    }
    fn ne a b = !(Eq.eq a b)
}

export def stored :: i64 -> i64 = \n ->
    let first = Array.init n (\i -> i)
    let a = Some (Tag { ids: ref first, seen: Mutex.create [\() -> 0] })
    let _ = {
        let second = Array.init n (\i -> i + 7);
        a == Some (Tag { ids: ref second, seen: Mutex.create [\() -> 0] })
    }
    let other = Array.init n (\i -> i + 9)
    match a with
    | Some ({ seen = seen }) -> Mutex.with_lock (ref seen) (\slot -> slot[0] ()) + 0 * other.length
    | None -> 0
```

- [ ] `cargo nextest run --locked --test suite_types deriving::`、`cargo nextest run --locked --test suite_stdlib maybe_result::`、`cargo nextest run --locked --test suite_ownership`、`node tests/features.mjs target/debug/tsuzuri maybe_result_instances` が通る。

## 対象外

- 手書きの `match` で、借用を持つ非 Copy のペイロード全体を束縛する形。`docs/language/05-control-and-expressions.md` の「match と分解」が、ビューにできる値を「借用参照を含まないもの」に限っている。フィールドのパターンなら、今も書ける（`match (a, b) with | (Some ({ name = x }), Some ({ name = y })) -> x == y | …`）。
- `Json` で `Maybe<Rule>` や `(Rule * i64)` をエンコードする形と、`Maybe.map_ref`・`Maybe.bind_ref` に `Maybe<Rule>` を渡す形。`std/Json.tz` の `Maybe` のインスタンス（1809 行）と 2〜4 要素のタプルのインスタンス（1997・2010・2024 行）、`std/Maybe.tc` の 88 行と 115 行は手書きの `match` なので、手順 1 では直らず、`E1012` のままである。`map_ref` の結果はペイロードの中の借用を持てるので、手順 1 の理由も当てはまらない。
- `eq` などのインスタンスが、片方のペイロードそのものの借用を、もう片方のペイロードの `Mutex` に残す形。レコードや配列の比較では呼び出し側の寿命が足りれば受理されるが、共用体では `E1012` が `E1013` に変わるだけで、拒否されたままである。
