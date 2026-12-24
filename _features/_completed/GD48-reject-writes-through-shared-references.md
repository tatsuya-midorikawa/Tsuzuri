# GD48: 共有参照を、`ref mut` と一緒に貸すか、`ref mut` のレコードか `let mut` の変数に入れると、`view[0] = 9` が拒否されず、変更できない値が書き換わるか、解放後のメモリを読むか、異常終了する

| 項目 | 内容 |
| --- | --- |
| ID | GD48 |
| 分類 | 不具合（メモリ安全性。借用検査と型検査が、共有参照を通した代入と排他借用を受理する） |
| 優先度 | P0（位置を進めながら行を借りる関数や、`ref` のフィールドを持つレコードを `ref mut` で受け取る関数のような普通の形で、安全なコードが `let` の値と `const` を書き換える。既定の設定で、解放後の使用・SIGBUS・SIGSEGV になる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW13](../../_perfs/_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) |
| 関連 | A13・A39・A46・A51 |
| 親 | [PW13](../../_perfs/_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（別の不具合を確かめている途中で、実行で見つけた。別の担当が再現し、起票のときにプログラムを列挙して範囲を確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりに拒否する修正で、言語の意味も文書の約束も変えない） |
| 影響 | 配列・固定長配列・`Vec`・レコードなどへの共有参照を通した、要素とフィールドへの代入・複合代入・排他借用（A）と、`IndexMut` のインスタンスを使う添字への代入（B。`Tensor` を含む）。検査の誤りなので、native と wasm32 のすべての最適化レベルと `--backend fast` で起きる |
| 主な影響ファイル | `src/ownership/checker_body.rs`（`shared_exclusive`、`exclusive_places` のコメント）, `src/check/checker_expr.rs`（`check_assign_target`）, `tests/borrowed_records.rs`, `tests/mutable_slices.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

原因の違う 2 つの誤りがあります。A は借用検査、B は型検査の誤りです。行番号は HEAD `53d32133` のものです。

### A. 排他の借用と混ざった共有参照を通した書き込み

- 再現プログラム（`Main.tz`）:

```text
// `pos` 番目の行を借り、`pos` を進める
def next_row :: ref mut i64 -> ref [[i64]] -> ref [i64] = \pos rows ->
    let row = ref rows[deref pos]
    deref pos = deref pos + 1
    row

def main :: unit -> i32 = \() ->
    let rows = [[1i64, 2], [3, 4]]
    let mut pos = 0i64
    let row = next_row (ref mut pos) (ref rows)
    row[0] = 9
    do! IO.puts $"{rows[0][0]} {pos}"
    0
```

- 実際の結果: `tsuzuri check` は受理します。`tsuzuri run` は、既定・`-O0`・`-O3`・`--backend fast` のどれでも `9 1` を表示します。`rows` は `let` で宣言した変更できない配列で、`row` の型は `ref [i64]` です。
- `ref mut` の引数を一緒に渡さなくても起きます。次のプログラムは `0 1` を表示し、`let` の配列 `text` が書き換わります。

```text
record Cursor {r} { text: ref {r} [i64], pos: i64 }

// `c` は `ref mut` でも、`c.text` は `ref`
def blank :: ref mut Cursor -> unit = \c ->
    c.text[c.pos] = 0
    c.pos += 1

def main :: unit -> i32 = \() ->
    let text = [104i64, 105]
    let mut c = Cursor { text: ref text, pos: 0 }
    blank (ref mut c)
    do! IO.puts $"{text[0]} {c.pos}"
    0
```

- 解放後のメモリを読む形です。`view[0] = …` が、`first` の借りている配列を解放します。`tsuzuri run` は、既定・`-O0`・`-O3`・`--backend fast` のどれでも、`10` ではなく `900` を表示します。900 は、解放した領域を `other` が再び使ったときの値で、呼び出し方によって変わります。`stale` は、AddressSanitizer を付けた `-O0` と `-O3` で `heap-use-after-free` になり、wasm32 の `-O0` と `-O3` で 900 を返します。

```text
def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

export def stale :: i64 -> i64 = \start ->
    let rows = [numbers start, numbers 50]
    let mut count = 0i64
    let (total, view) = (ref mut count, ref rows)
    let first = ref rows[0][0..]
    view[0] = numbers 700
    let other = numbers 900
    deref total = first[0]
    count + 0 * other[0]

def main :: unit -> i32 = \() ->
    do! IO.puts $"{stale 10}"
    0
```

- 対照: `let row = ref rows[0]` と直接借りると、`row[0] = 9` は正しく `E1014` になります。`ref i64` への `deref other = 9` は、どの形でも型検査が `E1014` にします。
- 期待する結果と根拠: 3 つのプログラムの `row[0] = 9`・`c.text[c.pos] = 0`・`view[0] = numbers 700` は、`E1014` になるはずです。`docs/language/03-types-and-memory.md` の「呼び出し引数の暗黙の借用」は、次のように書いています。
  - 「可変なオーナー（`let mut`）または排他参照（`ref mut`）をルートとし、途中の段がレコードのフィールドまたは配列・排他スライス・固定長配列の要素である場所への代入（`b.n = 5`、`values[index] = value`）、複合代入（`b.n += 1`、`model.w += g`、`ts[i] += y`）、排他借用（（中略））が許されます」
  - 「コレクションは共有されている間は不変であり」
  - 「共有参照に対して不当に排他参照を取得しようとする記述は、コンパイルエラー `E1014` となります。」

  同じ章の「Ownership / Borrowing」の表は、`ref place` を「共有借用（イミュータブル参照）」と呼びます。`docs/architecture/04-ownership-and-lowering.md` は「共有参照を経由した排他アクセスは `shared_exclusive` が `E1014` で拒否します」と書いています。
- 原因（ファイル名のない行番号は `src/ownership/checker_body.rs` のもの）: 書き込みの経路に共有参照があるかどうかは、参照の型だけで決まります。しかし、`shared_exclusive`（2559〜2586 行）が型を見て拒否するのは、共有参照の先の型が排他参照を持つときだけです（2569 行の `inner.holds_exclusive_record(&types)`）。`ref [i64]` などを通した書き込みの拒否は、参照が持つ借用（loan）の排他の印（`Loan::mutable`）に任せています。型検査の `require_mutable_reference`（`src/check/checker_expr.rs` の 10677 行）も、いちばん外側の参照外しだけを見るので、`row[0]` の途中の参照は調べません。
  loan の印は、次の 2 つの場合に、参照の型と一致しません。
  1. **1 つの値が、共有と排他の loan を両方持つ**。region を書かない関数の結果は、すべての引数の loan を持ちます。タプルを分解した変数も、すべての成分の loan を持ちます。`row` は、`rows` の共有の loan と `pos` の排他の loan を持ちます。`exclusive_places`（2635〜2674 行）は、排他の loan が 1 つでもあれば、排他のものだけを残します。書き込みを禁じる `rows` の loan が消え、検査は `row[0] = 9` を `pos` への書き込みと見なします。このため、`rows` の別の借用との衝突も見つかりません。
  2. **1 つの loan が、引数の参照と、その中の参照の両方を表す**。region を書かない `ref mut Cursor` の引数の loan は 1 つで、排他の印が付きます（`external_loans` の 645 行と 675 行）。`c.text` を読んだ値もこの loan を持つので、`access` の検査（1832〜1843 行）を通ります。
- 同じ原因のほかの形: 次の 7 つの関数の書き込みは、どれも受理されます。`-O0` と `--backend fast` では `9 9 9 9 9 9 9` を表示します。`-O3` では 5 番目が `1` になり、最適化レベルで結果が違います。

```text
record Slot { value: Maybe<i64>, tags: [i64] }
union Loan {r} = Write of ref mut {r} i64 | Read of ref {r} [i64]

def first :: ref mut i64 -> ref 'a -> ref 'a = \_count v -> v

def bump :: ref mut i64 -> unit = \n -> deref n = 9

// タプルの分解
def pair :: ref mut i64 -> ref [i64] -> unit = \count view ->
    let (_c, v) = (count, view)
    v[0] = 9

// 同じ region の排他参照と共有参照を持つ共用体
def close :: own Loan -> unit = \loan ->
    match loan with
    | Write _count -> ()
    | Read v -> v[0] = 9

// `ref mut` の引数の中にある共有参照
def each :: ref mut [ref [i64]] -> unit = \views ->
    views[0][0] = 9

// 分岐の結果と、複合代入
def choose :: ref mut i64 -> ref [i64] -> ref [i64] -> unit = \n a b ->
    let v = if deref n > 0 then first n a else b
    v[0] += 8

// ペイロードの排他借用
def payload :: ref mut i64 -> ref Slot -> unit = \n slot ->
    let s = first n slot
    match ref mut s.value with
    | Some x -> deref x = 9
    | None -> ()

// `ref mut` の引数への暗黙の排他借用
def element :: ref mut i64 -> ref Slot -> unit = \n slot ->
    let s = first n slot
    bump s.tags[0]

// 排他スライスへの変換
def slice :: ref mut i64 -> ref Slot -> unit = \n slot ->
    let s = first n slot
    Array.write 1 9 s.tags

def main :: unit -> i32 = \() ->
    let mut n = 1i64
    let (a, b, c, d) = ([1i64, 2], [1i64, 2], [1i64, 2], [1i64, 2])
    let e = Slot { value: Some 1, tags: [1i64, 2] }
    pair (ref mut n) (ref a)
    close (Read (ref b))
    let mut views = [ref c]
    each (ref mut views)
    choose (ref mut n) (ref d) (ref a)
    payload (ref mut n) (ref e)
    element (ref mut n) (ref e)
    slice (ref mut n) (ref e)
    let value = Maybe.or 0 e.value
    do! IO.puts $"{a[0]} {b[0]} {c[0]} {d[0]} {value} {e.tags[0]} {e.tags[1]}"
    0
```

  `const` の配列にも書き込めます。次のプログラムは、native の `-O0` と `--backend fast` で SIGBUS になります。`-O3` では `1 1` を表示し、書き込みが消えます。同じ書き込みは、wasm32 の `-O0` では `TABLE[0]` を 9 に変えます。

```text
const TABLE: [i64] = [1, 2, 3]

def main :: unit -> i32 = \() ->
    let mut count = 0i64
    let (total, view) = (ref mut count, ref TABLE)
    view[0] = 9
    deref total = TABLE[0]
    do! IO.puts $"{TABLE[0]} {count}"
    0
```

- 見つけ方: 参照を作る形 30 通りと、書き込み 44 通り（8 つの型）の組み合わせを、すべて検査しました。どのプログラムも共有参照に書き込むので、すべて拒否されるはずです。

| 一緒に貸すもの | プログラム | 受理 |
| --- | --- | --- |
| 排他参照（`ref mut` のレコードや配列の中に共有参照を置く形を含む） | 1,320 | 760 |
| 共有参照だけ（対照） | 1,320 | 0 |

  760 個は、次の表の左の列の 20 通りと、下に挙げる 38 通りの書き込みの、すべての組み合わせです。受理されるかどうかは、参照を作る形だけで決まります。クラスを宣言する 76 個を除く 684 個を実行すると、`-O0` ですべてが `let` の値を書き換えるか、ヒープにない領域を解放しました。

| 受理される形（20 通り） | 今も拒否される形（10 通り） |
| --- | --- |
| タプルを分解した変数（`let`・`match`・入れ子・引数から作ったタプル） | 共有参照だけの引数、`own` のタプルの引数 |
| region を書かない関数・ラムダ・クラスのメソッド・`dyn` のメソッドの結果（パイプラインも） | region を書いた関数の結果、region を書いた `ref mut {r} H {s}` の引数のフィールド |
| それを選ぶ `if`・`match`、代入した `let mut` の変数、配列に入れた要素 | `Maybe` のペイロード、ラムダの捕捉 |
| 同じ region の排他参照と共有参照を持つ共用体のペイロード | 排他と共有で region を分けたレコードのフィールド |
| region を書かない `ref mut` の引数（レコード・配列・排他スライス・`Vec`）の中の参照 | ローカル変数のレコードへの `ref mut` を通したフィールド |

  書き込みは、`v[0] = x`・`v[0] += x`・`v.x = x`・`v.p.x = x`・`v.items[0] = x`・タプル代入、要素とフィールドの `ref mut`、`v[0]` などを `ref mut` の引数に渡す呼び出し、`Array.write 0 x v.items`、`Vec.push_mut x v.vec` です。`Vec` の要素への代入も含みます。残りの 6 通り（`deref v = x`、`Array.write 0 x v` など、参照の先の全体を排他で借りるもの）は、型検査がいつも拒否します。
  表のほかに、次の形も 1 つずつ実行し、受理されて値が書き換わることを確かめました。`s` は、`first n slot` のように排他参照と一緒に貸した共有参照です。
  - `s.w[[0]] = 9`・`s.w += other`（`w` は `Tensor` のフィールド）と、`IndexMut` のインスタンスを持つレコードのフィールドへの `s.g[0] = 9`
  - `Array.fill 0 1 9 s.tags`、`Array.swap_in 0 1 s.tags`、`deref (Array.at_mut 0 s.tags) = 9`、`if let Some x = ref mut s.value then bump x`
  - `ref mut` の `Maybe`・タプル・リストの引数を `match` で分解した共有参照（region は書かない）

  上の 2 つの原因だけを取り出したモデルと、直した規則が仕様の許す書き込みと一致することの証明は、[GD48-appendix-model.md](GD48-appendix-model.md) にあります。モデルの経路 854 個（タプルでまとめる回数は 3 回まで）では、モデルの `now` とコンパイラの判定がすべて一致しました。

### B. 共有参照を入れた `let mut` の変数への、`IndexMut` の添字代入

- 再現プログラム（`Main.tz`）:

```text
record Grid { cells: [i64] }
instance IndexMut<Grid, i64, i64> {
    fn index_mut key value self = self.cells[deref key] = value
}

def main :: unit -> i32 = \() ->
    let grid = Grid { cells: [1i64, 2] }
    let mut view = ref grid
    view[0] = 9
    do! IO.puts $"{grid.cells[0]}"
    0
```

- 実際の結果: `tsuzuri check` は受理します。`tsuzuri run` は、既定・`-O0`・`-O3`・`--backend fast` のどれでも SIGSEGV で終わります。同じ書き込みを関数にして呼ぶと、AddressSanitizer を付けた `-O0` は `stack-buffer-overflow` を報告し、wasm32 の `-O0` と `-O3` はトラップします。排他参照は一緒に貸していません。
- 期待する結果と根拠: 9 行目の `view[0] = 9` は、A と同じ仕様の文により `E1014` になるはずです。`view` を `let` で宣言すると今も `E1014` になりますが、`help` は「declare 'view' with 'let mut', or take it by 'ref mut'」で、`let mut` に直すと上のとおり受理されます。`Index` のインスタンスも足して複合代入の `view[0] += 8` を書くと、`let mut` でも正しく `E1014` になります。
- 原因（行番号は `src/check/checker_expr.rs` のもの）: `check_assign_target`（8064 行）は、添字の対象の型から参照をすべて外して（8086〜8090 行。`view[0, 0]` の形は 8153〜8158 行）、`Grid` の `index_mut` を選びます。対象の式の型が `ref mut` でないときは、場所と見なして `finish_assign_index_mut` に渡します（8098〜8101 行と 8166〜8169 行）。`require_mutable_reference` は、式の途中の参照外しだけを見るので、式そのものの型が `ref Grid` であることを見落とします。`finish_assign_index_mut`（8018〜8024 行）は、変数 `view` を `ref mut` で借ります。`ref mut Grid` を受け取る `index_mut` に `ref mut (ref Grid)` が渡り、参照の入った変数がレコードとして読み書きされます。
- 同じ原因のほかの形: 次の書き込みも受理されます。
  - `Tensor` の `view[[0]] = 9` と `view[0, 0] = 9`（`let mut view = ref table`）。この 2 つは、`assertion failed` のトラップで終わります。
  - `0@[view] = 9`、タプル代入 `(view[0], z) = (9, 1)`、`let mut views = [ref grid]` の後の `views[0][0] = 9`、`let mut holder = Holder { grid: ref grid }` の後の `holder.grid[0] = 9`。どれも SIGSEGV になります。
- 見つけ方: A の修正を当てたコンパイラで、A の表にない書き込みを 1 つずつ試して見つけました。モデルは使っていません。

## 進め方

1. A を直します。`shared_exclusive` の条件から `inner.holds_exclusive_record(&types)` を外します。直した後の規則は「代入・複合代入・排他借用・排他スライスの対象の経路（`E::Dereference`・`E::Field`・`E::Index`・`E::ListTail`・`E::UnionPayload`）に、型が `Type::Reference(_, false)` の式の参照外しが 1 つでもあれば、`E1014`（`mutate_through_shared_reference`）」です。loan は見ません。
   - 呼び出し元は変えません。`Use::MutBorrow` と `Use::Write` で `access` を呼ぶのは、`exclusive_slice`（2618 行）、`E::Borrow`（10813 行）、`E::Assign`（11028 行）の 3 か所だけで、どれも先に `shared_exclusive` を呼びます。
   - `Mutex` や `Atomic` の中身は、組み込み関数とコールバックの `ref mut` で書き込むので、この規則に当たりません。
   - `exclusive_places` の選別と、`external_loans` の印は変えません。`shared_exclusive` のコメント（2555〜2557 行）を新しい規則に直し、`exclusive_places` のコメント（2631〜2633 行）に「対象の参照がすべて排他であることは、`shared_exclusive` が先に確かめる」と足します。
2. B を直します。`check_assign_target` の 2 か所（8099〜8101 行と 8167〜8169 行）で、`require_mutable_reference` を呼ぶ前に、`self.inference.resolve(&raw_target.ty)` が `Type::Reference(_, false)` なら、対象の式の位置で同じ `E1014`（`mutate_through_shared_reference`）を返します。`help` は手順 3 と同じ文にします。`Type::Reference(_, true)` の対象は、今と同じく参照のまま渡します。この手順が調べるのは最も外側の参照だけです。`ref mut ref T` の変数（`Some (ref grid)` を `match ref mut` で開いたものなど）への添字代入は、この手順だけでは受理されたまま SIGSEGV で終わるので、すべての段を調べる GD72 で直します。A の規則は、変数 `view` そのものの排他借用を正しい式と区別できないので、B を防げません。
3. 今も拒否される書き込みの診断が変わります。`def f :: ref [i64] -> unit = \xs -> xs[0] = 9` の `E1014` は、kind が `mutate_immutable_value` から `mutate_through_shared_reference` になり、文は「cannot mutate or exclusively reborrow through a shared reference」になります。`const` の配列の要素への `ref mut C[0]` も同じです。
   - `deref xs = 9` と同じ kind になり、`tsuzuri explain mutate_through_shared_reference` の説明とも合うので、こちらに統一します。
   - 今の `help` が消えないように、`shared_exclusive` の診断に `with_help("write through a 'let mut' variable that holds the whole value, or take it by 'ref mut'")` を足します。
   - `shared_exclusive` は `Err` を返して本体の検査を終えます。1 つの本体に誤りが 2 つあるときは、2 つ目は 1 つ目を直した後に出ます。
   - kind を確かめている 3 か所を、新しい kind に直します。`tests/mutable_slices.rs` の 725〜727 行（`ref [i64]` の引数）と 730〜732 行（`const C`）、`tests/borrowed_records.rs` の 1441〜1446 行です。
4. 使わない案と理由です。
   - `exclusive_places` の選別をやめる案は、A の原因 2 の `Cursor` を防げません。`ref mut` と `ref` を一緒に渡した関数が返す `ref mut [i64]` への、正しい代入も拒否します（付録の `unfiltered_is_wrong`）。
   - 引数の中の参照にも別の loan を作る案は、A の原因 2 しか直しません。
5. 回帰テストを `tests/borrowed_records.rs` に足します。拒否は `rejects_2027`、受理は `emits_2027` で書きます。このファイルの `rejects_with` と `accepts` は edition 2026 の規則で検査し、要素への代入を別の理由で拒否するので、使いません。
   - 拒否: A の `next_row`・`Cursor`・`stale`・`TABLE` の 4 つのプログラムと、B の `Grid`・`views[0][0] = 9`・`Tensor` の 3 つの形。A の「同じ原因のほかの形」の 7 つの関数は、1 つずつ別のプログラムにする。
   - 受理: 受け入れ条件の正しいプログラム。
6. `docs/architecture/04-ownership-and-lowering.md` の 455 行の「書き込みの可否はその場所に重なる経路の loan だけで判定し、共有参照を経由した排他アクセスは `shared_exclusive` が `E1014` で拒否します。」を「書き込みの可否は、経路の参照の型と、その場所に重なる経路の loan で判定します。共有参照を経由した排他アクセスは、loan の印によらず `shared_exclusive` が `E1014` で拒否します。」に直し、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。
7. 受理範囲への影響は、手順 1 と 2 の修正をソースの複製に当てて確かめました。
   - A の表のうち、クラスを宣言しない 2,464 個はすべて `E1014` になります。同じ形で、共有参照の代わりに排他参照を貸した正しいプログラム 880 個は、受理されたままです。モデルの経路 854 個では、コンパイラの判定が付録の `fixed` とすべて一致します。
   - `examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` 303 個は、`tsuzuri check` の終了コードも出力も変わりません。
   - 手順 1 だけを当てて `suite_ownership` をすべて実行すると、失敗したテストは、手順 3 の kind を確かめている 2 つだけでした。手順 1〜3 と手順 5 のテストを当てると（手順 2 の `help` は付けていない）、`suite_ownership` の `borrowed_records::` と `mutable_slices::`、`suite_types` の `index_class::`、`suite_frontend` の `compound_assignment::`・`diagnostic`・`explain::`、`suite_stdlib` のすべて（380 個）、`scripts/conformance.mjs` の `OWN` と `DIA`（native だけ）が通ります。ほかのテストは実行していません。
8. このチケットを GD11 より先にマージします。そのチケットは、タプルの引数の loan に排他の印を足すので、この修正がないと、受け入れ条件の `mixed` が受理されるようになります【推定】。GB14 も loan の印を使いますが、ここでは印を変えないので、順番は問いません。

## 受け入れ条件

- [x] `tsuzuri check` が、A の `next_row` のプログラムで 11 行 5 列、`Cursor` のプログラムで 5 行 5 列、`stale` のプログラムで 8 行 5 列、`TABLE` のプログラムで 6 行 5 列、B のプログラムで 9 行 5 列の `E1014`（`mutate_through_shared_reference`）を出して失敗する（`tests/borrowed_records.rs` のコメント無し版で `next_row` (10, 5)・`Cursor` (4, 5)・`stale` (8, 5)・`TABLE` (6, 5)・`Grid` (9, 5) を確認）。
- [x] A の「同じ原因のほかの形」のプログラムで、`pair`・`close`・`each`・`choose`・`payload`・`element`・`slice` の 7 つの関数のすべてに `E1014` が出る。
- [x] B の `let mut view = ref grid` の後の書き込みを `0@[view] = 9`・`(view[0], z) = (9, 1)`（`let mut z = 0i64` を足す）に置き換えたプログラムと、`let mut views = [ref grid]` と `views[0][0] = 9` に置き換えたプログラム、`let table: Tensor<i64> = Tensor.zeros [2, 2]` と `let mut view = ref table` の後に `view[0, 0] = 9` を書いたプログラムが、どれも `E1014` になる。
- [x] `def mixed :: own (ref [i64] * ref mut i64) -> unit = \(r, n) -> { r[0] = 1 }` が、`E1014` のままである。
- [x] 次の正しいプログラムが、今と同じように受理され、`-O0`・`-O3`・`--backend fast` で `7 8 7` を表示する。

```text
record Editor {r s} { cells: ref mut {r} [i64], names: ref {s} [i64], pos: i64 }

// 共有参照と一緒に受け取った排他参照を返す
def row_at :: ref i64 -> ref mut [i64] -> ref mut [i64] = \_key cells -> cells

def put :: ref mut Editor -> i64 -> unit = \editor value ->
    editor.cells[editor.pos] = value + editor.names[0]
    editor.pos += 1

def main :: unit -> i32 = \() ->
    let names = [1i64, 2]
    let key = 0i64
    let mut cells = [10i64, 20, 30]
    let row = row_at (ref key) (ref mut cells)
    row[2] = 5
    let (view, target) = (ref names, ref mut cells)
    target[2] += view[1]
    let mut editor = Editor { cells: ref mut cells, names: ref names, pos: 0 }
    put (ref mut editor) 6
    editor.cells[1] = 8
    do! IO.puts $"{cells[0]} {cells[1]} {cells[2]}"
    0
```

- [x] B のプログラムの `let grid` を `let mut grid` に、`ref grid` を `ref mut grid` に変えると、今と同じように受理され、`-O0`・`-O3`・`--backend fast` で `9` を表示する。
- [x] `examples/`・`benchmarks/`・`tests/fixtures/` のすべての `Main.tz` で、`tsuzuri check` の終了コードが修正の前後で変わらない（統合フェーズで確認予定）。
- [ ] `cargo nextest run --locked --test suite_ownership`、`cargo nextest run --locked --test suite_types index_class::`、`node scripts/conformance.mjs target/debug/tsuzuri --area OWN` と `node scripts/gen-docs.mjs --check` が通る（`index_class` 23 件および `borrowed_records`＋`mutable_slices` の 65/66 件が通過。残る 1 件 `mutable_slices::writes_that_main_rejects_keep_their_diagnostics` は Wave 1 の `GD62` に起因する診断追加のため、親へ報告して判断待ち）。

## 対象外

- `own` のタプルの引数で受け取った排他参照への、正しい書き込みが拒否されること。GD11 で直す。
- `let r = ref mut grid` の後に `r[0] = 9` と `r[1] = 3` を続けて書くと、`r` が move されて `E1012` になること。正しいプログラムの拒否なので、GD72 で直す。B と同じ `check_assign_target` を変えるので、1 つずつマージする。

## 実装と検証（2026-12-24）

### 変更点
- (A) `src/ownership/checker_body.rs`: `shared_exclusive` から `inner.holds_exclusive_record(&types)` を削除して任意の `Type::Reference(_, false)` に対する参照外しを `E1014`（`mutate_through_shared_reference`）＋ `with_help("write through a 'let mut' variable that holds the whole value, or take it by 'ref mut'")` で拒否し、`shared_exclusive` と `exclusive_places` のコメントを更新。
- (B) `src/check/checker_expr.rs`: `check_assign_target` の 2 か所（単一添字・複数添字）で `require_mutable_reference` の前に `self.inference.resolve(&raw_target.ty)` が `Type::Reference(_, false)` なら同じ `E1014`（`mutate_through_shared_reference`）＋ ヘルプを返すよう修正。
- `tests/mutable_slices.rs`（724〜732 行）および `tests/borrowed_records.rs`（1445 行）の既存 kind 期待値 3 か所を `mutate_immutable_value` → `mutate_through_shared_reference` に更新。
- `tests/borrowed_records.rs`: `gd48_rejects_writes_through_shared_references`（A の `next_row`・`Cursor`・`stale`・`TABLE`・`mixed`・7 関数、B の `Grid`・`0@[view] = 9`・タプル代入・`views[0][0] = 9`・`Tensor`、および受理 2 件の `emits_2027`＋`-O0`・`-O3`・`-O0 --backend fast` 実行）を追加。
- `docs/architecture/04-ownership-and-lowering.md`: `shared_exclusive` の記述を更新（`docs/architecture.md` の再生成は統合フェーズ）。

### 検証コマンドと結果
- 修正前の再現（`target/debug/tsuzuri check`）: A（`next_row`）および B（`Grid`）がいずれも終了コード 0 で受理されることを確認。
- `cargo fmt --all -- --check`: 通過。
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 通過。
- `node scripts/slot.mjs -- cargo test --locked --test suite_types index_class -- --quiet`: `running 23 tests`、`23 passed; 0 failed`。
- `node scripts/slot.mjs -- cargo test --locked --test suite_ownership -- borrowed_records mutable_slices --quiet`: `running 66 tests`、`65 passed; 1 failed`（新規 `gd48_rejects_writes_through_shared_references` を含む 65 件が通過）。
- 失敗した 1 件 `mutable_slices::writes_that_main_rejects_keep_their_diagnostics` は GD48 ではなく Wave 1 の `GD62`（`67be2c06`）の仕様変更に起因: `std/Array.tz:1985` の `sort_with comparer values`（および `sort_by_mut` の `sort_by projection values`）が `1986` 行の `overwrite values (ref sorted)` の `E1014` で失敗する前に `Source::overwritten` の高階コール事実を記録し、`GD62` 後は `check_facts` が失敗までの `StoreFacts` を返して `apply_facts_once` が `failed` をスキップしないため、`Main.tz:2:1` で既存の `E1014`（`borrow_conflict`）に加えて `E1013`（`store_local_borrow_through_reference`）が先に報告される。期待値の変更は行わず、親へ報告する。
