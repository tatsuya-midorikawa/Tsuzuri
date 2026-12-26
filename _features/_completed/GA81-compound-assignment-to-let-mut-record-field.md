# GA81: `let mut` レコードのフィールドへの複合代入（`o.n += 1`、`report.title += "x"`）で、所有権検査がレコード全体をガードし、`string` フィールドの古い値をムーブ済みにするため、仕様が受理するプログラムが `E1014`・`E1012` で拒否される

| 項目 | 内容 |
| --- | --- |
| ID | GA81 |
| 分類 | 不具合（所有権検査が正しいプログラムを拒否する。診断の help も原因と合わない） |
| 優先度 | P2（レコードのフィールドを更新する基本的な文が拒否されるが、誤ったプログラムは受理されず、書き換えで回避できる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 関連 | [NC20](_completed/NC20-compound-assignment-and-mutable-index-views.md)（組み込みの複合代入と右辺のガードを追加したチケット）, [A38](_completed/A38-index-evaluation-order.md)（D9: `let mut` の参照へのガード）, [A39](_completed/A39-field-exclusive-borrow.md)（フィールド単位の排他借用）, [C24](_completed/C24-arena-inplace-cyclic-and-place-indexing.md)（`place_has_deref_or_index` の条件を追加したチケット）, [GA05](_completed/GA05-optional-pipe-payload-place-rejects-compound-assign-and-postfix-at.md)（`$.label += "x"` の拒否を直したチケット） |
| 親 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（`docs/language.md:2829`・`:4072-4073` と `spec/rules` の OWN-033・EVL-022 に書かれた動作へ合わせる修正。`docs/language.md:2827` の「`p = p op e` と同じ意味に下がり」は `string` のフィールドで単純代入と結果が分かれるので、複合代入が対象をムーブしないことを同じ PR で書き足す。`let mut` の参照をルートにする形は仕様の判断が要るので対象外にした） |
| 影響 | `let mut` のレコードのフィールド（`o.n`、`o.inner.k` のように、局所変数からフィールドだけをたどる場所）を対象にした組み込みの型の複合代入のうち、(1) 同じレコードの別の部分への排他借用が生きている間に書くもの、(2) 右辺が同じレコードの別の部分へ代入・排他借用・ムーブするもの、(3) 対象が `string`・`utf8string` で、右辺がそのレコードの変数を含まない `+=`。`const def` の本体も含む。要素を通る対象、`ref mut` の仮引数や `let` の参照をルートにする対象、`AddAssign` のインスタンスを持つ型は影響を受けない |
| 主な影響ファイル | `src/ownership/checker_body.rs`（`collect_d9_mutable_ref_roots`、`E::Assign` の arm の複合代入の分岐）, `src/check/checker_expr.rs`（`compound_assign` の `string` の左オペランドの書き換え）, `tests/compound_assignment.rs`, `tests/conformance/OWN/`, `docs/language/03-types-and-memory.md` |
| 再現 | 「現状」を参照 |

## 現状

組み込みの型への複合代入 `p op= e` は、型検査の `compound_assign`（`src/check/checker_expr.rs:5178`）が `Assign(p, Binary(op, p, e))` に書き換え、その位置を `compound_assigns` に記録します（`:5711-5823`）。所有権検査の `E::Assign` の arm（`src/ownership/checker_body.rs:10862`）は、記録のある代入を専用の分岐（`:10865-10936`）で検査します。分岐は、対象に共有のガードを置き（`:10888-10912`）、ガードを保持したまま右辺 `e` を検査し（`:10927-10930`）、左オペランド（古い値の読み取り）を検査し（`:10931-10934`）、その後で格納を検査します（`:10980` 以降）。

次の 2 件は、対象が `let mut` の局所変数からフィールドだけをたどる場所（`o.n`、`o.inner.k`。以下「フィールドだけの経路」）のときに起きます。

再現は、HEAD `e01404da` の `target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`、macOS arm64）で、プログラムを 1 個ずつ別のディレクトリに `Main.tz` として置き、そのディレクトリで実行した結果です。マニフェストのないソースは edition 2028 で読まれます（`src/syntax.rs:37` の `Edition::LATEST`）。`Debug.print` は標準エラー出力へ書きます。

### 欠陥 1: 複合代入のガードが、対象のフィールドではなく `let mut` のレコード全体に置かれる（`src/ownership/checker_body.rs:10897-10912`）

- 分岐は、まず対象の場所に共有の loan を置きます（`:10888-10896`。場所は `exclusive_places(place, &during)` が返します）。`docs/language.md:4072` が定めるガードは、この loan です。
- 続けて `collect_d9_mutable_ref_roots(place, ..)` を呼び（`:10897-10898`）、返った局所変数ごとに、フィールドのない場所 `Place { root, fields: Vec::new(), .. }`（変数全体）を `access(&rplace, &via, Use::Borrow, target_span)` で検査し、変数全体への共有の loan をガードに加えます（`:10899-10912`）。
- `collect_d9_mutable_ref_roots`（`:9678-9698`）は、引数が `E::Borrow(raw_target, true)` のときだけ局所関数 `walk`（`:9683-9692`）を使います（`:9693-9694`）。`walk` は、場所が参照外しで読む参照ごとに、その参照を持つ `let mut` の局所変数を集めます（A38 の D9、`docs/language.md:4073`）。それ以外の引数は参照の式として扱い、`collect_mutable_chain_locals`（`:9660-9676`）に渡します（`:9695-9697`）。
- 複合代入の分岐が渡す引数は代入の場所（`o.n`）で、`E::Borrow` ではありません。そのため、場所に対して `collect_mutable_chain_locals` が実行されます。この関数は `E::Field` と `E::Dereference` をたどり、着いた `E::Local` の宣言が `let mut`（`local.mutable`、`:9667`）なら、その変数が参照かどうかを確かめずに返します。`E::Index` では何も返しません（`:9674`）。
- その結果、フィールドだけの経路では `let mut` のレコード全体がガードされます。変数全体の `Use::Borrow` の検査は、レコードのどの部分への生存中の排他借用とも衝突します（再現 1a）。保持される変数全体の loan は、右辺がレコードのどの部分へ代入・排他借用・ムーブしても衝突します（再現 1b）。
- 再現 1b の help は、分岐が作る文言（`:10881-10887`）で、対象の名前（`s.sum`）を、右辺が変更できないものとして示します。右辺が変更するのは別のフィールドなので、help が原因と合いません。

再現 1a（別のフィールドへの排他借用が生きている間の複合代入）:

```text
record Buffer { data: [i64], count: i64 }

def fill :: unit -> unit = \() ->
    let mut b = Buffer { data: [0, 0, 0], count: 0 }
    let window = ref mut b.data[0..]
    for i in 0 ..< 3 do
        Array.write i (i + 1) window
        b.count += 1
    Debug.print b.count
    Debug.print b.data

fill ()
```

コマンド: `target/debug/tsuzuri check Main.tz`

観測した結果（終了コード 1）:

```text
./Main.tz:8:9: error[E1014]: access conflicts with a live borrow; use the reference or end its last use before moving, replacing, or borrowing exclusively
  8 |         b.count += 1
    |         ^
  note: value mutably borrowed here
    --> ./Main.tz:5:18
  5 |     let window = ref mut b.data[0..]
    |                  ^
  note: the borrow is used here, in the next iteration of the loop, so it is still alive
    --> ./Main.tz:7:31
  7 |         Array.write i (i + 1) window
    |                               ^
  help: end the borrow before this access: stop using 'window' first, or move this access after its last use
```

期待する結果は、受理されて `3` と `[1, 2, 3]` が出力されることです。8 行目を `b.count = b.count + 1` に替えたプログラムは、`check` が終了コード 0 で、`run Main.tz -O0`・`-O3`・`-O0 --backend fast` がこの 2 行を出力します。

再現 1b（右辺が別のフィールドを排他借用・代入・ムーブする複合代入）:

```text
record Stats { sum: i64, queue: Vec<i64>, flag: i64, label: string }

def mk :: unit -> Stats = \() -> Stats { sum: 0, queue: Vec.of_array [5, 7], flag: 0, label: "abc" }

def pop :: ref mut Vec<i64> -> i64 = \q ->
    match Vec.pop_mut q with
    | Maybe.Some v -> v
    | Maybe.None -> 0

def len :: own string -> i64 = \s -> s.length

def borrow_sibling :: unit -> i64 = \() ->
    let mut s = mk ()
    s.sum += pop (ref mut s.queue)
    s.sum

def assign_sibling :: unit -> i64 = \() ->
    let mut s = mk ()
    s.sum += { s.flag = 5; 1 }
    s.sum + s.flag

def move_sibling :: unit -> i64 = \() ->
    let mut s = mk ()
    s.sum += len s.label
    s.sum

Debug.print (borrow_sibling ())
Debug.print (assign_sibling ())
Debug.print (move_sibling ())
```

コマンド: `target/debug/tsuzuri check Main.tz`

観測した結果（終了コード 1。診断は 3 件で、1 件目だけ全文を示します）:

```text
./Main.tz:14:18: error[E1014]: access conflicts with a live borrow; use the reference or end its last use before moving, replacing, or borrowing exclusively
  14 |     s.sum += pop (ref mut s.queue)
    |                  ^
  note: value borrowed here
    --> ./Main.tz:14:5
  14 |     s.sum += pop (ref mut s.queue)
    |     ^
  help: the right side of '+=' cannot change 's.sum'; compute it into a 'let' first
```

2 件目は 19:16、3 件目は 24:18 の `E1014` で、help は 3 件とも同じ文言です。

期待する結果は、受理されて `7`、`6`、`3` が出力されることです。14・19・24 行目を `s.sum = s.sum + pop (ref mut s.queue)`、`s.sum = s.sum + { s.flag = 5; 1 }`、`s.sum = s.sum + len s.label` に替えたプログラムは、`run Main.tz -O0`・`-O3`・`-O0 --backend fast` で `7`、`6`、`3` を出力します。

仕様の根拠は次のとおりです。

- `docs/language.md:4072`: 「(3) 対象に共有のガードを置いたまま右辺 `e` を評価し（`e` は対象を読めますが、対象への代入・move・排他借用は `E1014`）」。ガードを置く先は対象で、`E1014` になるのは対象への代入・move・排他借用です。
- `docs/language.md:4073`: 追加のガードの対象は「先行するベースの式が `deref` で読む `let mut` の参照もしくはその参照を保持する場所」です。フィールドだけの経路には `deref` がありません。
- `spec/rules/OWN.md` の OWN-033: 「While evaluating the right-hand side `e` of a compound assignment `p op= e`, `e` MAY read `p` but MUST NOT assign to, move, or exclusively borrow `p` (E1014).」
- `docs/language.md:2829`: 「可変なオーナー（`let mut`）または排他参照（`ref mut`）をルートとし、途中の段がレコードのフィールドまたは配列・排他スライス・固定長配列の要素である場所への代入（`b.n = 5`、`values[index] = value`）、複合代入（`b.n += 1`、`model.w += g`、`ts[i] += y`）、排他借用（`ref mut b.n`、`ref mut b.xs[0..]`、`ref mut values[index]`、`ref mut values[index].field`、`ref mut model.w[[…]]`、`Array.write 0 9 b.xs`）が許されます」。
- `docs/language.md:2827`: 組み込みの型の複合代入は「`p = p op e` と同じ意味に下がり」ます。単純代入の形は、上のとおり受理されます。
- `tsuzuri-docs` の `docs/ownership/borrowing.md:213`: 「異なるレコードフィールドパス同士はメモリ領域が重ならないため、一方のフィールドを排他借用しながら別のフィールドを共有借用または排他借用できます。」

対照のプログラム 1（`check` は、診断のある関数ごとに 1 件を報告しました）:

```text
record Money { cents: i64 }
instance AddAssign<Money, Money> { fn add_assign rhs target = target.cents += rhs.cents }
record Inner { k: i64 }
record Owner { a: [i64], n: i64, flag: i64, f: f64, nums: [i64], money: Money, inner: Inner, label: string }
def mk :: unit -> Owner = \() -> Owner { a: [1, 2], n: 1, flag: 1, f: 1.5, nums: [1, 2], money: Money { cents: 1 }, inner: Inner { k: 1 }, label: "abc" }
def touch :: ref mut [i64] -> unit = \r -> Array.write 0 9 r
def look :: ref [i64] -> i64 = \r -> r[0]
def bump :: ref mut i64 -> unit = \p -> deref p = deref p + 1
def inc :: ref mut i64 -> i64 = \p -> { deref p = deref p + 1; 1 }
def take :: own Owner -> i64 = \o -> o.flag
def poke :: ref mut Owner -> i64 = \o -> { o.flag = 9; 1 }

// A: rejected at HEAD, the documents accept them
def a01_add :: unit -> i64 = \() ->
    let mut o = mk ()
    let r = ref mut o.a
    o.n += 1
    touch r
    o.n
def a02_sub :: unit -> i64 = \() ->
    let mut o = mk ()
    let r = ref mut o.a
    o.n -= 1
    touch r
    o.n
def a03_bit_or :: unit -> i64 = \() ->
    let mut o = mk ()
    let r = ref mut o.a
    o.flag |= 4
    touch r
    o.flag
def a04_shift :: unit -> i64 = \() ->
    let mut o = mk ()
    let r = ref mut o.a
    o.flag <<<= 1
    touch r
    o.flag
def a05_float :: unit -> f64 = \() ->
    let mut o = mk ()
    let r = ref mut o.a
    o.f *= 2.0
    touch r
    o.f
def a06_nested_field :: unit -> i64 = \() ->
    let mut o = mk ()
    let r = ref mut o.a
    o.inner.k += 1
    touch r
    o.inner.k
def a07_slice_of_sibling :: unit -> i64 = \() ->
    let mut o = mk ()
    let r = ref mut o.a[0..]
    o.n += 1
    Array.write 0 9 r
    o.n
def a08_rhs_borrows_sibling :: unit -> i64 = \() ->
    let mut o = mk ()
    o.n += inc (ref mut o.flag)
    o.n + o.flag

// B: accepted at HEAD
def b01_plain :: unit -> i64 = \() ->
    let mut o = mk ()
    let r = ref mut o.a
    o.n = o.n + 1
    touch r
    o.n
def b02_user_instance :: unit -> i64 = \() ->
    let mut o = mk ()
    let r = ref mut o.a
    o.money += Money { cents: 5 }
    touch r
    o.money.cents
def b03_element :: unit -> i64 = \() ->
    let mut o = mk ()
    let r = ref mut o.a
    o.nums[0] += 1
    touch r
    o.nums[0]
def b04_parameter :: ref mut Owner -> i64 = \o ->
    let r = ref mut o.a
    o.n += 1
    touch r
    o.n
def b05_shared_sibling :: unit -> i64 = \() ->
    let mut o = mk ()
    let r = ref o.a
    o.n += 1
    look r + o.n
def b06_after_last_use :: unit -> i64 = \() ->
    let mut o = mk ()
    let r = ref mut o.a
    touch r
    o.n += 1
    o.n
def b07_borrow_of_target :: unit -> i64 = \() ->
    let mut o = mk ()
    let r = ref mut o.a
    bump (ref mut o.n)
    touch r
    o.n
def b08_let_reference :: unit -> i64 = \() ->
    let mut owner = mk ()
    let s = ref mut owner
    let r = ref mut s.a
    s.n += 1
    touch r
    s.n
def b09_let_mut_reference_plain :: unit -> i64 = \() ->
    let mut owner = mk ()
    let mut s = ref mut owner
    let r = ref mut s.a
    s.n = s.n + 1
    touch r
    s.n
def b10_parameter_rhs_assigns_sibling :: ref mut Owner -> i64 = \o ->
    o.n += { o.flag = 5; 1 }
    o.n + o.flag
def b11_element_rhs_assigns_sibling :: unit -> i64 = \() ->
    let mut o = mk ()
    o.nums[0] += { o.flag = 5; 1 }
    o.nums[0] + o.flag
def b12_rebind_index :: unit -> [i64] = \() ->
    let mut xs = [1, 2]
    let mut qs = [3, 4]
    let mut r = ref mut xs
    (deref r)[0] += { r = ref mut qs; 50 }
    xs
def b13_rebind_field :: unit -> i64 = \() ->
    let mut o = mk ()
    let mut other = mk ()
    let mut r = ref mut o
    r.n += { r = ref mut other; 1 }
    o.n

// C: rejected at HEAD, the documents reject them
def c01_same_field_borrowed :: unit -> i64 = \() ->
    let mut o = mk ()
    let r = ref mut o.n
    o.n += 1
    bump r
    o.n
def c02_owner_borrowed :: unit -> i64 = \() ->
    let mut o = mk ()
    let r = ref mut o
    o.n += 1
    bump (ref mut r.n)
    o.n
def c03_rhs_assigns_target :: unit -> i64 = \() ->
    let mut o = mk ()
    o.n += { o.n = 5; 1 }
    o.n
def c04_rhs_replaces_owner :: unit -> i64 = \() ->
    let mut o = mk ()
    o.n += { o = mk (); 1 }
    o.n
def c05_rhs_moves_owner :: unit -> i64 = \() ->
    let mut o = mk ()
    o.n += take o
    0
def c06_rhs_borrows_target :: unit -> i64 = \() ->
    let mut o = mk ()
    o.n += inc (ref mut o.n)
    o.n
def c07_rhs_borrows_owner :: unit -> i64 = \() ->
    let mut o = mk ()
    o.n += poke (ref mut o)
    o.n
def c08_deref_rebind :: unit -> i64 = \() ->
    let mut a = 1
    let mut b = 2
    let mut r = ref mut a
    deref r += { r = ref mut b; 1 }
    a + b

// D: a `let mut` reference as the root (not decided by this ticket)
def d01_let_mut_reference :: unit -> i64 = \() ->
    let mut owner = mk ()
    let mut s = ref mut owner
    let r = ref mut s.a
    s.n += 1
    touch r
    s.n
def d02_let_mut_reference_rhs :: unit -> i64 = \() ->
    let mut owner = mk ()
    let mut s = ref mut owner
    s.n += { s.flag = 5; 1 }
    s.n + s.flag

let mut t = mk ()
Debug.print (b01_plain ())
Debug.print (b02_user_instance ())
Debug.print (b03_element ())
Debug.print (b04_parameter (ref mut t))
Debug.print (b05_shared_sibling ())
Debug.print (b06_after_last_use ())
Debug.print (b07_borrow_of_target ())
Debug.print (b08_let_reference ())
Debug.print (b09_let_mut_reference_plain ())
Debug.print (b10_parameter_rhs_assigns_sibling (ref mut t))
Debug.print (b11_element_rhs_assigns_sibling ())
Debug.print (b12_rebind_index ())
Debug.print (b13_rebind_field ())
```

`target/debug/tsuzuri check Main.tz` の結果です。A 群の「文書が定める結果」の値は、各文を単純代入の形（`o.n = o.n + 1` など）に替えたプログラムの `run Main.tz -O0`・`-O3` の出力です。B 群の値は、A・C・D 群の関数を削除したプログラムの `-O0`・`-O3`・`-O0 --backend fast` の出力です。

| 関数（行） | 文 | 状況 | HEAD の結果 | 文書が定める結果 |
| --- | --- | --- | --- | --- |
| `a01_add`（17） | `o.n += 1` | `ref mut o.a` が生存中 | 17:5 で `E1014` | 受理、`2` |
| `a02_sub`（23） | `o.n -= 1` | 同上 | 23:5 で `E1014` | 受理、`0` |
| `a03_bit_or`（29） | `o.flag \|= 4` | 同上 | 29:5 で `E1014` | 受理、`5` |
| `a04_shift`（35） | `o.flag <<<= 1` | 同上 | 35:5 で `E1014` | 受理、`2` |
| `a05_float`（41） | `o.f *= 2.0` | 同上 | 41:5 で `E1014` | 受理、`3` |
| `a06_nested_field`（47） | `o.inner.k += 1` | 同上 | 47:5 で `E1014` | 受理、`2` |
| `a07_slice_of_sibling`（53） | `o.n += 1` | `ref mut o.a[0..]` が生存中 | 53:5 で `E1014` | 受理、`2` |
| `a08_rhs_borrows_sibling`（58） | `o.n += inc (ref mut o.flag)` | 右辺が別のフィールドを排他借用 | 58:16 で `E1014` | 受理、`4` |
| `b01_plain`（65） | `o.n = o.n + 1` | `ref mut o.a` が生存中 | 受理、`2` | 受理 |
| `b02_user_instance`（71） | `o.money += Money { cents: 5 }` | 同上。`AddAssign` のインスタンスを持つ型 | 受理、`6` | 受理 |
| `b03_element`（77） | `o.nums[0] += 1` | 同上。対象が要素 | 受理、`2` | 受理 |
| `b04_parameter`（82） | `o.n += 1` | 同上。ルートが `ref mut` の仮引数 | 受理、`2` | 受理 |
| `b05_shared_sibling`（88） | `o.n += 1` | `ref o.a`（共有）が生存中 | 受理、`3` | 受理 |
| `b06_after_last_use`（94） | `o.n += 1` | 排他借用の最後の使用の後 | 受理、`2` | 受理 |
| `b07_borrow_of_target`（99） | `bump (ref mut o.n)` | `ref mut o.a` が生存中。対象のフィールドの排他借用 | 受理、`2` | 受理 |
| `b08_let_reference`（106） | `s.n += 1` | ルートが `let s = ref mut owner`、`ref mut s.a` が生存中 | 受理、`2` | 受理 |
| `b09_let_mut_reference_plain`（113） | `s.n = s.n + 1` | ルートが `let mut s = ref mut owner`、`ref mut s.a` が生存中 | 受理、`2` | 受理 |
| `b10_parameter_rhs_assigns_sibling`（117） | `o.n += { o.flag = 5; 1 }` | ルートが `ref mut` の仮引数 | 受理、`8` | 受理 |
| `b11_element_rhs_assigns_sibling`（121） | `o.nums[0] += { o.flag = 5; 1 }` | 対象が要素 | 受理、`7` | 受理 |
| `b12_rebind_index`（127） | `(deref r)[0] += { r = ref mut qs; 50 }` | `let mut r`（G90） | 受理、`[51, 2]` | 受理 |
| `b13_rebind_field`（133） | `r.n += { r = ref mut other; 1 }` | `let mut r`（G90） | 受理、`2` | 受理 |
| `c01_same_field_borrowed`（140） | `o.n += 1` | `ref mut o.n` が生存中 | 140:5 で `E1014` | `E1014` |
| `c02_owner_borrowed`（146） | `o.n += 1` | `ref mut o` が生存中 | 146:5 で `E1014` | `E1014` |
| `c03_rhs_assigns_target`（151） | `o.n += { o.n = 5; 1 }` | 右辺が対象へ代入 | 151:14 で `E1014` | `E1014` |
| `c04_rhs_replaces_owner`（155） | `o.n += { o = mk (); 1 }` | 右辺がレコード全体へ代入 | 155:14 で `E1014` | `E1014` |
| `c05_rhs_moves_owner`（159） | `o.n += take o` | 右辺がレコード全体をムーブ | 159:17 で `E1014` | `E1014` |
| `c06_rhs_borrows_target`（163） | `o.n += inc (ref mut o.n)` | 右辺が対象を排他借用 | 163:16 で `E1014` | `E1014` |
| `c07_rhs_borrows_owner`（167） | `o.n += poke (ref mut o)` | 右辺がレコード全体を排他借用 | 167:17 で `E1014` | `E1014` |
| `c08_deref_rebind`（173） | `deref r += { r = ref mut b; 1 }` | `let mut r` | 173:18 で `E1014` | `E1014`（`docs/language.md:4073`） |
| `d01_let_mut_reference`（181） | `s.n += 1` | ルートが `let mut s = ref mut owner`、`ref mut s.a` が生存中 | 181:5 で `E1014` | 定めがない（対象外） |
| `d02_let_mut_reference_rhs`（187） | `s.n += { s.flag = 5; 1 }` | ルートが `let mut s = ref mut owner` | 187:14 で `E1014` | 定めがない（対象外） |

`b04_parameter` と `b10_parameter_rhs_assigns_sibling` は同じ `t` を受け取るので、`b10` の `8` は `b04` の後の値（`n` が 3、`flag` が 5）です。

起きる条件と起きない条件:

- 起きるのは、次の 3 つがそろう場合です。(a) 組み込みの型の複合代入です（実行した演算子は `+=`・`-=`・`*=`・`|=`・`<<<=`、対象の型は `i64`・`f64`・`string`。`string` は欠陥 2 の対照の `a07`）。(b) 対象が `let mut` の局所変数からのフィールドだけの経路です（`o.n`、`o.inner.k`）。(c) 同じ変数の、対象と重ならない部分への排他借用（`ref mut o.a`、`ref mut o.a[0..]`）が文の後まで生きているか、右辺がそのような部分へ代入・排他借用・ムーブします。
- 単純代入の形、対象が要素を通る場所、ルートが `ref mut` の仮引数、ルートが `let` で束縛した参照、`AddAssign` のインスタンスを持つ型、別のフィールドへの共有借用、最後の使用を過ぎた排他借用では起きません（B 群）。同じ位置で対象のフィールドそのものを排他借用する `bump (ref mut o.n)` も受理されます（`b07`）。
- 再現の検証者は、ルート 3 種（`let mut o`、`o: ref mut Owner` の仮引数、`let o = ref mut owner`）、対象 4 種（`o.n`、`o.inner.k`、`o.nums[0]`、`o.cells[0].k`）、生存中の借用 6 種（なし、別のフィールドの共有借用、別のフィールドの排他借用、別のフィールドの排他スライス、対象の排他借用、対象の共有借用）、形 2 種（`t += 1`、`t = t + 1`）を組み合わせた 144 個を `check` しました。拒否は 52 個で、コードは `E1014` だけです。48 個は対象そのものへの借用が生きている組み合わせ（文書が拒否する形）で、残りの 4 個が、ルートが `let mut o`、対象が `o.n` か `o.inner.k`、借用が別のフィールドの排他借用か排他スライス、形が複合代入の組み合わせです。起票時に同じスクリプトを再実行し、同じ数になりました。
- 再現 1a・1b と対照のプログラム 1 は、`check Main.tz --target wasm32` の出力が native と一致します。再現 1a は `--target wasm64` と `run Main.tz -O0` でも同じ診断です。ほかのホストでは実行していません。
- `const def` の本体でも起きます。次のプログラムは `run Main.tz -O0` で 5:16 の `E1014`（help は `the right side of '+=' cannot change 's.sum'; compute it into a 'let' first`）になり、5 行目を `s.sum = s.sum + { s.flag = 5; 1 }` に替えると `7` を出力します（`-O0`・`-O3`）。

```text
record Stats { sum: i64, flag: i64 }

const def total :: i64 -> i64 = \n ->
    let mut s = Stats { sum: n, flag: 0 }
    s.sum += { s.flag = 5; 1 }
    s.sum + s.flag

const C: i64 = total 1
Debug.print C
```

- 再現 1b の `move_sibling`、対照の `a08`・`c05`・`c06`・`c07`、`const def` の形は起票時に追加して実行しました。そのほかの形は、検証者 2 人が別のプログラムで実行した結果と一致します。

### 欠陥 2: `string`・`utf8string` のフィールドへの `+=` で、古い値の読み取りがフィールドをムーブ済みにし、同じ文の格納が `E1012` になる（`src/check/checker_expr.rs:5785-5804`）

- `string`・`utf8string` の `p += e` には、書き換えた `Binary(Add, p, e)` の左オペランドを、場所を借用して読む形 `ReferenceOperand(Borrow(p, false))` に替える処理があります（`:5792-5803`）。替える条件は、`place_has_deref_or_index(&hoisted_place)` が真であるか、場所のルートの局所変数が右辺に現れる（`place_root_local` と `expr_mentions_local`）ことです（`:5785-5791`）。
- `place_has_deref_or_index`（`:3904-3913`）は、外側の `Field` をたどり、`Dereference` か `Index` に着けば真を、それ以外（ルートの局所変数）に着けば偽を返します。フィールドだけの経路（`report.title`、`report.inner.s`）で右辺がその変数を含まないとき、左オペランドは、値として読む `report.title` のまま残ります。
- 所有権検査は、左オペランドが `string`・`utf8string`（`Type::is_string`、`src/check.rs:764-766`）の `ReferenceOperand` のときだけ `Use::Read` で、それ以外は `Use::Consume` で検査します（`src/ownership/checker_body.rs:10920-10926`、`:10932`）。`Use::Consume` はフィールドをムーブ済みにします。
- 格納の検査は、フィールドを持つ場所では、書き込みの前に `access(&place, &via, Use::Borrow, expression.span)` を呼びます（`:11008-11010`）。`access_except` のムーブ済みの検査（`:1627-1773`）が、直前にムーブ済みになったフィールドを見つけて `E1012` を報告します。`check Main.tz --json` の診断は kind が `use_after_move` で、`moved_here` の位置は同じ文の対象 `report.title`（5:5 から 5:17）です。
- 対象が局所変数全体のとき（`title += "x"`）は、場所にフィールドがなく `:11008` の条件が偽になるので `access` は呼ばれず、書き込みがムーブ済みの記録を消します（`:11047`）。この形では、連結が古いバッファを `realloc` で再利用します（`docs/language.md:2578`。計測値は後述）。
- レコードの型に利用者の `Drop` インスタンスがあるときは、同じ読み取りが、別の文言の `E1012`（kind `move_out_of_drop_type`、`src/ownership.rs:145` の `cannot move a field or payload out of a value whose type implements Drop; borrow it with 'ref' instead`）になります。

最小の再現:

```text
record Report { title: string, lines: i64 }

def build :: unit -> unit = \() ->
    let mut report = Report { title: "report", lines: 0 }
    report.title += " (draft)"
    Debug.print report.title

build ()
```

コマンド: `target/debug/tsuzuri check Main.tz`

観測した結果（終了コード 1）:

```text
./Main.tz:5:5: error[E1012]: use of moved or partially moved value 'report'
  5 |     report.title += " (draft)"
    |     ^
  note: part of the value moved here
    --> ./Main.tz:5:5
  5 |     report.title += " (draft)"
    |     ^
  help: borrow the field with 'ref' instead of moving it out of 'report', or move it last
```

期待する結果は、受理されて `report (draft)` が出力されることです。5 行目を `report.title += { let _ = report.lines; " (draft)" }`、または `report.title = (ref report.title) + " (draft)"` に替えたプログラムは、`run Main.tz -O0`・`-O3` で `report (draft)` を出力します。プログラムはフィールドをムーブしていないので、help の `instead of moving it out of 'report'` も原因と合いません。

仕様の根拠は次のとおりです。

- `docs/language.md:2829`（欠陥 1 で引用した文）: `let mut` の所有者をルートとするレコードのフィールドへの複合代入が許されます。対象の型による例外はありません。
- `docs/language.md:2827`: `+=` の組み込みの型に `string`・`utf8string` が入っています。
- `docs/language.md:4072`: 「(2) 古い値を読み、(3) 対象に共有のガードを置いたまま右辺 `e` を評価し（`e` は対象を読めますが、対象への代入・move・排他借用は `E1014`）、(4) 更新した値を格納します。」
- `spec/rules/EVL.md` の EVL-022: 「A compound assignment `p op= e` MUST evaluate the subexpressions of its target place `p` once (base before key components, left to right), read the old value, evaluate `e`, and then store the updated value.」

文書には、`E1012` になる読み方もあります。`docs/language.md:2827` の「`p = p op e` と同じ意味に下がり」、`:2578` の「文字列連結では、消費する左辺がヒープの所有バッファなら `realloc` によって再利用します」、`:2692` の「移動済みの field の再初期化、文字列の要素代入、およびリスト・`Vec` 添字要素に対する要素単位の排他借用は許可しません」を合わせると、単純代入 `report.title = report.title + "x"` は `E1012` で、コンパイラもそのとおりに拒否します（対照の `c01`）。仕様の検証者は、次の 2 点から、この読み方を複合代入の規則とは判断しませんでした。

- 単純代入 `p = p + "x"` は、要素（`titles[0]`）、要素のフィールド（`reports[0].title`）、参照の先のフィールドでも `E1012` です（仕様の検証者が実行し、起票時にも確認）。同じ場所への複合代入は受理され、テストがその動作を固定しています（`tests/arena.rs:1683` の `$.label += "x"`、`tests/fixtures/arena/Main.tz:138` の `arena[handles[index]] += "!"`）。
- 観測される規則は「対象がフィールドだけの経路で、右辺がルートの変数を含まないときだけ `E1012`」です。この規則を述べる文書はありません。右辺を `{ let _ = report.lines; " (draft)" }` に替えると、変数を使わなくても受理され、結果は同じです。

対照のプログラム 2:

```text
record Inner { s: string, w: utf8string }
record Report { title: string, lines: i64, inner: Inner, wide: utf8string, note: string }
record Named { name: string, id: i64 }
instance Drop<Named> { fn drop value = Debug.print $"drop {value.id}" }
def mk :: unit -> Report = \() -> Report { title: "report", lines: 3, inner: Inner { s: "in", w: u8"iw" }, wide: u8"w", note: "!" }
def see :: ref string -> unit = \_x -> ()

// A: rejected at HEAD, the documents accept them
def a01_field :: unit -> unit = \() ->
    let mut report = mk ()
    report.title += " (draft)"
    Debug.print report.title
def a02_nested_field :: unit -> unit = \() ->
    let mut report = mk ()
    report.inner.s += " (draft)"
    Debug.print report.inner.s
def a03_utf8_field :: unit -> unit = \() ->
    let mut report = mk ()
    report.wide += u8" (draft)"
    Debug.print report.wide
def a04_nested_utf8_field :: unit -> unit = \() ->
    let mut report = mk ()
    report.inner.w += u8" (draft)"
    Debug.print report.inner.w
def a05_rhs_other_local :: unit -> unit = \() ->
    let mut report = mk ()
    let suffix = " (draft)"
    report.title += suffix
    Debug.print report.title
def a06_drop_record :: unit -> unit = \() ->
    let mut named = Named { name: "n", id: 1 }
    named.name += "x"
    Debug.print named.name
def a07_rhs_moves_sibling :: unit -> unit = \() ->
    let mut report = mk ()
    report.title += report.note
    Debug.print report.title

// B: accepted at HEAD
def b01_whole_local :: unit -> unit = \() ->
    let mut title = "report"
    title += " (draft)"
    Debug.print title
def b02_element :: unit -> unit = \() ->
    let mut titles = ["report"]
    titles[0] += " (draft)"
    Debug.print titles[0]
def b03_element_field :: unit -> unit = \() ->
    let mut reports = [mk ()]
    reports[0].title += " (draft)"
    Debug.print reports[0].title
def b04_parameter :: ref mut Report -> unit = \report ->
    report.title += " (draft)"
    Debug.print report.title
def b05_reference :: unit -> unit = \() ->
    let mut report = mk ()
    let p = ref mut report
    p.title += " (draft)"
    Debug.print report.title
def b06_rhs_reads_owner :: unit -> unit = \() ->
    let mut report = mk ()
    report.title += $" ({report.lines} lines)"
    Debug.print report.title
def b07_rhs_names_owner :: unit -> unit = \() ->
    let mut report = mk ()
    report.title += { let _ = report.lines; " (draft)" }
    Debug.print report.title
def b08_plain_borrowed_operand :: unit -> unit = \() ->
    let mut report = mk ()
    report.title = (ref report.title) + " (draft)"
    Debug.print report.title
def b09_record_update :: unit -> unit = \() ->
    let mut report = mk ()
    report = { report with title = report.title + " (draft)" }
    Debug.print report.title
def b10_int_field :: unit -> unit = \() ->
    let mut report = mk ()
    report.lines += 1
    Debug.print report.lines
def b11_drop_record_rhs_names_owner :: unit -> unit = \() ->
    let mut named = Named { name: "n", id: 2 }
    named.name += { let _ = named.id; "x" }
    Debug.print named.name
def b12_plain_moves_sibling :: unit -> unit = \() ->
    let mut report = mk ()
    report.title = (ref report.title) + report.note
    Debug.print report.title

// C: rejected at HEAD, stays rejected
def c01_plain_form :: unit -> unit = \() ->
    let mut report = mk ()
    report.title = report.title + " (draft)"
    Debug.print report.title
def c02_moved_before :: unit -> unit = \() ->
    let mut report = mk ()
    let t = report.title
    report.title += " (draft)"
    see (ref t)
def c03_rhs_is_target :: unit -> unit = \() ->
    let mut report = mk ()
    report.title += report.title
    Debug.print report.title

let mut r = mk ()
b01_whole_local ()
b02_element ()
b03_element_field ()
b04_parameter (ref mut r)
b05_reference ()
b06_rhs_reads_owner ()
b07_rhs_names_owner ()
b08_plain_borrowed_operand ()
b09_record_update ()
b10_int_field ()
b11_drop_record_rhs_names_owner ()
b12_plain_moves_sibling ()
```

`target/debug/tsuzuri check Main.tz` の結果です。A 群の「文書が定める結果」の値は、各文を `p = (ref p) + e` の形に替えたプログラムの `run Main.tz -O0`・`-O3` の出力です。B 群の値は、A・C 群の関数を削除したプログラムの `-O0`・`-O3`・`-O0 --backend fast` の出力です。

| 関数（行） | 文 | HEAD の結果 | 文書が定める結果 |
| --- | --- | --- | --- |
| `a01_field`（11） | `report.title += " (draft)"` | 11:5 で `E1012` | 受理、`report (draft)` |
| `a02_nested_field`（15） | `report.inner.s += " (draft)"` | 15:5 で `E1012` | 受理、`in (draft)` |
| `a03_utf8_field`（19） | `report.wide += u8" (draft)"` | 19:5 で `E1012` | 受理、`w (draft)` |
| `a04_nested_utf8_field`（23） | `report.inner.w += u8" (draft)"` | 23:5 で `E1012` | 受理、`iw (draft)` |
| `a05_rhs_other_local`（28） | `report.title += suffix`（右辺は別の局所変数） | 28:5 で `E1012` | 受理、`report (draft)` |
| `a06_drop_record`（32） | `named.name += "x"`（`Drop` インスタンスを持つレコード） | 32:5 で `E1012`（`move_out_of_drop_type`） | 受理、`nx` の後に `drop 1` |
| `a07_rhs_moves_sibling`（36） | `report.title += report.note`（右辺が別のフィールドをムーブ） | 36:21 で `E1014`（欠陥 1。help は `the right side of '+=' cannot change 'report.title'; …`） | 受理、`report!` |
| `b01_whole_local`（42） | `title += " (draft)"`（局所変数全体） | 受理、`report (draft)` | 受理 |
| `b02_element`（46） | `titles[0] += " (draft)"` | 受理、`report (draft)` | 受理 |
| `b03_element_field`（50） | `reports[0].title += " (draft)"` | 受理、`report (draft)` | 受理 |
| `b04_parameter`（53） | `report.title += " (draft)"`（`report: ref mut Report`） | 受理、`report (draft)` | 受理 |
| `b05_reference`（58） | `p.title += " (draft)"`（`let p = ref mut report`） | 受理、`report (draft)` | 受理 |
| `b06_rhs_reads_owner`（62） | `report.title += $" ({report.lines} lines)"` | 受理、`report (3 lines)` | 受理 |
| `b07_rhs_names_owner`（66） | `report.title += { let _ = report.lines; " (draft)" }` | 受理、`report (draft)` | 受理 |
| `b08_plain_borrowed_operand`（70） | `report.title = (ref report.title) + " (draft)"` | 受理、`report (draft)` | 受理 |
| `b09_record_update`（74） | `report = { report with title = report.title + " (draft)" }` | 受理、`report (draft)` | 受理 |
| `b10_int_field`（78） | `report.lines += 1`（`i64` のフィールド） | 受理、`4` | 受理 |
| `b11_drop_record_rhs_names_owner`（82） | `named.name += { let _ = named.id; "x" }` | 受理、`nx` の後に `drop 2` | 受理 |
| `b12_plain_moves_sibling`（86） | `report.title = (ref report.title) + report.note` | 受理、`report!` | 受理 |
| `c01_plain_form`（92） | `report.title = report.title + " (draft)"` | 92:5 で `E1012` | `E1012`（`docs/language.md:2692`） |
| `c02_moved_before`（97） | `let t = report.title` の後の `report.title += " (draft)"` | 97:5 で `E1012`（`moved_here` は 96:13） | `E1012` |
| `c03_rhs_is_target`（101） | `report.title += report.title` | 101:21 で `E1014` | `E1014`（`docs/language.md:4072`。右辺が対象をムーブする） |

起きる条件と起きない条件:

- 起きるのは、対象が `let mut` の局所変数からのフィールドだけの経路で、型が `string` か `utf8string` で、右辺にその局所変数が現れない `+=` です。右辺が別の局所変数でも起きます（`a05`）。
- 対象が局所変数全体、要素、要素のフィールド、参照の先のフィールドのとき、右辺がルートの変数を含むとき、対象の型が `i64` のときは起きません（B 群）。
- 再現を回避する書き方は、`report.title = (ref report.title) + "x"`（`b08`）、レコード更新式（`b09`）、レコードへの `ref mut`（`b05`）です。診断の help はどれも案内しません。
- 再現の検証者は、ルート 3 種（欠陥 1 と同じ）、対象 6 種（`o.a`、`o.w`（`utf8string`）、`o.inner.s`、`o.inner.w`、`o.names[0]`、`o.cells[0].s`）、右辺 2 種（リテラル、所有者を読む式）の組み合わせと、局所変数全体 2 個（`string`、`utf8string`）の 38 個を `check` しました。拒否は 4 個で、ルートが `let mut o`、対象が `o.a`・`o.w`・`o.inner.s`・`o.inner.w`、右辺がリテラルの組み合わせです。起票時に同じスクリプトを再実行し、同じ数になりました。
- 最小の再現は `check Main.tz --target wasm32`・`wasm64` でも同じ診断です。対照のプログラム 2 は、`--target wasm32` の出力が native と一致します。ほかのホストでは実行していません。
- `const def` の本体でも起きます。次のプログラムは `run Main.tz -O0` で 5:5 の `E1012` になり、5 行目を `report.title += { let _ = report.lines; " (draft)" }` に替えると `15` を出力します（`-O0`・`-O3`）。

```text
record Report { title: string, lines: i64 }

const def field :: i64 -> i64 = \n ->
    let mut report = Report { title: "report", lines: n }
    report.title += " (draft)"
    report.title.length + n

const C: i64 = field 1
Debug.print C
```

- 対照の `a06`・`a07`・`b11`・`b12`、`const def` の形、次の確保回数は起票時に追加して実行しました。そのほかの形は、検証者 2 人が別のプログラムで実行した結果と一致します。

場所を借用して読む形は、HEAD では連結のたびに新しいバッファを確保します。次のプログラムを `target/debug/tsuzuri run Main.tz -O0 --allocator counting`（`-O3` も同じ値）で実行した結果です。

```text
record Report { title: string, lines: i64 }

@inline(never)
def heap :: i64 -> string = \n -> String.repeat n "ab"

@inline(never)
def whole_local :: own string -> i64 = \base ->
    let mut title = base
    title += " (draft)"
    title.length

@inline(never)
def through_parameter :: ref mut Report -> i64 = \report ->
    report.title += " (draft)"
    report.title.length

@inline(never)
def field_rhs_names_owner :: own string -> i64 = \base ->
    let mut report = Report { title: base, lines: 0 }
    report.title += { let _ = report.lines; " (draft)" }
    report.title.length

def measure :: i64 -> unit = \which ->
    let base = heap 40
    let mut holder = Report { title: heap 40, lines: 0 }
    let start = Alloc.snapshot ()
    let n = match which with
        | 0 -> whole_local base
        | 1 -> through_parameter (ref mut holder)
        | _ -> field_rhs_names_owner base
    let used = Alloc.since start
    Debug.print $"{which}: length {n} allocs {used.allocs} reallocs {used.reallocs} frees {used.frees}"

measure 0
measure 1
measure 2
```

```text
0: length 88 allocs 0 reallocs 1 frees 1
1: length 88 allocs 1 reallocs 0 frees 1
2: length 88 allocs 1 reallocs 0 frees 2
```

局所変数全体（0）は `realloc` 1 回で、確保はありません。`ref mut` の仮引数の先のフィールド（1）と、右辺が変数を含むフィールド（2）は、確保 1 回と、古いバッファの解放 1 回です（2 の `frees 2` は、関数の終わりにレコードが解放する分を含みます）。

### 形式モデルでの反例

Lean 4 の `CompoundGuard.lean` と F* の `CompoundGuardF.fst` は、`collect_mutable_chain_locals`（`:9660-9676`）と `walk`（`:9683-9692`）を書き写し、ガードする変数を `walk` で求める判定（`specAccept`・`spec_accept`。`docs/language.md:4072-4073` の規則）と、`collect_mutable_chain_locals` で求める判定（`implAccept`・`impl_accept`。`:10897-10898` の動作）を比べます。`StringCompound.lean` と `StringCompoundF.fst` は、`place_has_deref_or_index`、`:5785-5791` の条件、`:10920-10926` と `:11008-11010` の検査を書き写します。`envOwner` は局所変数 0 が `let mut o` の環境、`o_n` は `o.n`、`loan_o_a` は生存中の `ref mut o.a`、`⟨0, [.field 2]⟩` は右辺が変更する `o.queue`、`⟨[.field]⟩ false` は「フィールド 1 段の対象で、右辺がルートの変数を含まない」です。Lean の引用は、前の 2 個が `CompoundGuard.lean`、後の 2 個が `StringCompound.lean` の定理です。F* の引用は、`false_rejection_in_general` が `CompoundGuardF.fst`、`rejected_pure_field_path` が `StringCompoundF.fst` の補題です。`specAccept`・`implAccept` は 2 組のモデルで別の定義なので、引数の形が違います。

```text
theorem cex_sibling_borrow :
    specAccept envOwner o_n [loan_o_a] [] = true ∧ implAccept envOwner o_n [loan_o_a] [] = false
theorem cex_rhs_sibling_write :
    specAccept envOwner o_n [] [⟨0, [.field 2]⟩] = true
      ∧ implAccept envOwner o_n [] [⟨0, [.field 2]⟩] = false
theorem impl_reject_iff (t : Target) (m : Bool) :
    implAccept t m = false ↔ (pureFieldPath t.links = true ∧ m = false)
theorem cex_field_append :
    specAccept ⟨[.field]⟩ false = true ∧ implAccept ⟨[.field]⟩ false = false
```

```text
let false_rejection_in_general (base : nat) (ls : list link) (target : place) (other : place)
  : Lemma (requires fields_only ls /\ target.root = base /\ other.root = base
                    /\ not (overlaps other target))
          (ensures spec_accept true base ls target [{ at = other; exclusive = true }] []
                   /\ not (impl_accept true base ls target [{ at = other; exclusive = true }] []))
let rejected_pure_field_path (ls : list link)
  : Lemma (requires leading_fields ls > 0 /\ not (reference_or_element_below ls))
          (ensures spec_accept ls false = true /\ impl_accept ls false = false)
```

欠陥 1 のモデルでは、実装の判定が、仕様の判定が拒否するものを受理しないことが証明されています（Lean の `impl_sound`、F* の `impl_accept` の戻り値の型 `b:bool{b ==> spec_accept is_mut base ls target live writes}`）。対象がフィールドだけの経路でなければ 2 つの判定が一致することも証明されています（`impl_eq_spec_of_not_bare`、`impl_eq_spec_unless_bare`）。欠陥 2 のモデルでは、仕様の判定がどの対象も受理するので、実装が拒否する条件を `impl_reject_iff` と F* の `accepted_otherwise` が過不足なく述べます。そのため、この 2 件は正しいプログラムを拒否するだけで、誤ったプログラムを受理しません。

`let mut` の参照をルートにする形（対照のプログラム 1 の D 群）では、モデルの 2 つの判定がどちらも束縛をガードして一致するので、この形が文書に合うかどうかはモデルからは分かりません。モデルは、右辺による代入・排他借用・ムーブを「右辺が変更する場所」としてまとめて扱います。4 個のモデルは、起票時に Lean 4.37.1 と F* で検査し直して通りました。

## 進め方

1. **欠陥 1: 複合代入の分岐で、場所が参照外しで読む `let mut` の参照だけをガードに加えます（`src/ownership/checker_body.rs:9678-9698`、`:10897-10898`）**
   - `collect_d9_mutable_ref_roots` の局所関数 `walk`（`:9683-9692`）を、`Checker` のメソッドとして取り出します（名前の例: `place_ref_roots(&self, place: &TypedExpr, out: &mut BTreeSet<usize>)`）。`collect_d9_mutable_ref_roots` の `E::Borrow(raw_target, true)` の側（`:9693-9694`）は、このメソッドを呼びます。
   - 複合代入の分岐（`:10898`）は、`collect_d9_mutable_ref_roots(place, ..)` の代わりに、このメソッドを `place` に対して呼びます。`exclusive_base_guard` からの呼び出し（`:9738`）は変えません。
   - この変更で、`o.n`（`Field(Local o)`）からは変数が集まらず、ガードは対象の loan（`:10888-10896`）だけになります。`deref r`（`Dereference(Local r)`）と `r.n`（`Field(Dereference(Local r))`）では、`walk` の `E::Dereference` の側（`:9686-9689`）が今と同じ `let mut r` を集めます。対象が要素を通る場所は、今も変更後も `E::Index` で止まります。
   - 対象の loan は、`Place::overlaps`（`src/ownership.rs:147-151`）のとおり、対象・対象を含むフィールド・変数全体への代入・ムーブ・排他借用と重なります。対照のプログラム 1 の C 群が `E1014` のまま残ることを、手順 3 のテストで確認します。
2. **欠陥 2: フィールドへの `string`・`utf8string` の `+=` で、左オペランドを場所の借用として読みます（`src/check/checker_expr.rs:5785-5791`）**
   - 左オペランドを `ReferenceOperand(Borrow(p, false))` に替える条件（`:5788-5790`）に、`matches!(hoisted_place.kind, TypedExprKind::Field(..))` を「または」で加えます。これで、外側がフィールドの場所は、ルートが局所変数でも、場所を借用して読む形になります。`hoisted_place` が `TypedExprKind::Local` で右辺がその変数を含まない場合（`title += "x"`）は、値として読む今の形を残します。
   - 所有権検査は、替えた後の左オペランドを `Use::Read` で検査する（`src/ownership/checker_body.rs:10920-10923`）ので、フィールドはムーブ済みにならず、`:11008-11010` の `access` はムーブ済みの診断を出しません。`Drop` インスタンスを持つレコードの `E1012`（`a06`）も出なくなります。
   - コード生成とコンパイル時評価は、替えた後と同じ木を、右辺が変数を含む形（対照のプログラム 2 の `b06`・`b07`・`b11`、`const def` の形）で既に処理しています。新しい経路は足しません。
   - 値として読む形を残して、同じ文の格納がフィールドを再初期化したと扱う方法は採りません。`Drop` インスタンスを持つレコードではフィールドのムーブそのものが禁止されていて（`src/ownership.rs:145`）、別の経路が必要になります。`docs/language.md:2692` と `src/llvm_drop_plan.rs:1685` のコメント（`Only a whole local may get a new value after a part of it has moved (E1012)`）も、ムーブ済みのフィールドへ格納しないことを前提にしています。
3. **回帰テストを追加します（`tests/compound_assignment.rs`。`suite_frontend` に含まれます）**
   - 再現 1a・1b、対照のプログラム 1 の A 群、最小の再現（欠陥 2）、対照のプログラム 2 の A 群が受理され、`-O0` と `-O3` でビルドした実行ファイルの出力が「現状」の表の値と一致することを確認します。ビルドして実行する書き方は `evaluation_order_checked_overflow_and_rhs_guards_hold`（`:176-297`）にあります。
   - 対照のプログラム 1 の C 群と、対照のプログラム 2 の `c01`・`c02`・`c03` が、今と同じコードで拒否されることを `rejects_in`（`:5-9`）で確認します。`c03`〜`c08`（対照 1）と `c03`（対照 2）は、help が `the right side of '+=' cannot change '…'; compute it into a 'let' first` のままであることも確認します（既存の `:251-284` と同じ書き方）。
   - 対照のプログラム 1・2 の B 群の出力が変わらないことを確認します。
   - `const def` の 2 つの再現が定数として評価でき、値が `7` と `15` になることを確認します。
   - 再現の検証者の 144 個と 38 個の組み合わせ（「現状」に書いたルート・対象・借用・右辺・形）をループで作り、144 個では対象そのものへの借用が生きている 48 個だけが拒否され、38 個では拒否がないことを確認します。
   - 再現 1b（右辺が別のフィールドをムーブした後でフィールドへ格納する）と、対照のプログラム 2 の `a06`・`a07` を、`TSUZURI_DROP_PLAN=audit` でも実行します。
4. **適合性テストを追加します（`tests/conformance/OWN/`）**
   - 再現 1b の 3 つの関数の結果を標準出力へ書くプログラムを `tests/conformance/OWN/OWN-033-compound-assignment-rhs-may-change-another-field.tz` として置き、末尾を `// rule: OWN-033` と `// expect: stdout "7\n6\n3\n"` にします。標準出力へは、`def main :: unit -> i32` の本体で `do! IO.puts (str (borrow_sibling ()))` のように 3 行を書き、最後に `0` を返します（`tests/conformance/OWN/OWN-024-value-moved-to-another.tz` と同じ書き方。起票時に、3 つの文を単純代入の形にしたプログラムが `7`、`6`、`3` を標準出力へ書くことを確かめました）。
   - `node scripts/check-spec.mjs --write` で `spec/rules/OWN.md` の Tests 列を更新し、`node scripts/check-spec.mjs` が通ることを確認します。
5. **確保回数を計測します**
   - 「現状」の計測プログラムに、`report.title += " (draft)"`（右辺が変数を含まないフィールド）の関数を足して `--allocator counting` で実行します。局所変数全体の形が `allocs 0 reallocs 1` のままであることと、フィールドの形の値を PR の説明に書きます。
6. **文書を更新します**
   - `docs/language/03-types-and-memory.md:335`（`docs/language.md:2827` の元）に、`string`・`utf8string` の `+=` は対象がフィールド・要素・参照の先のとき古い値を場所から読み、所有者からムーブしないこと、単純代入 `p = p + e` は左オペランドをムーブするのでこれらの場所では `E1012` であることを書き足します。
   - `docs/language/03-types-and-memory.md:86`（`docs/language.md:2578` の元）に、局所変数全体以外の場所への `+=` は新しいバッファを確保して古いバッファを解放することを、手順 5 の値に合わせて書き足します。
   - `node scripts/gen-docs.mjs` で `docs/language.md` を作り直します。
   - `tsuzuri-docs` は、`grep -rnE "複合代入|realloc" docs/` で該当ページ（`docs/expressions/operators.md`、`docs/ownership/memory-layout.md:124`）を探して同じ内容を書きます。`docs/ownership/borrowing.md:213` は修正後の動作を既に述べているので変更しません。

## 受け入れ条件

- [x] 再現 1a が `target/debug/tsuzuri check Main.tz` と `check Main.tz --target wasm32` で診断を出さず、`run Main.tz -O0`・`-O3`・`-O0 --backend fast` が `3` と `[1, 2, 3]` を出力します。
- [x] 再現 1b が同じ 2 つの `check` で診断を出さず、`run Main.tz -O0`・`-O3`・`-O0 --backend fast` が `7`、`6`、`3` を出力します。
- [x] 対照のプログラム 1 の `check Main.tz` で、A 群の 8 関数に診断が出ません。C 群の 8 関数は `E1014` のままで、位置は 140:5、146:5、151:14、155:14、159:17、163:16、167:17、173:18 です。D 群の 181:5 と 187:14 の `E1014` も変わりません。
- [x] 対照のプログラム 1 から C 群と D 群の関数を削除し、末尾に `Debug.print (a01_add ())` から `Debug.print (a08_rhs_borrows_sibling ())` までの 8 行を足したプログラムが、`run Main.tz -O0` と `-O3` で、B 群の `2`、`6`、`2`、`2`、`3`、`2`、`2`、`2`、`2`、`8`、`7`、`[51, 2]`、`2` に続けて A 群の `2`、`0`、`5`、`2`、`3`、`2`、`2`、`4` を出力します。
- [x] 欠陥 2 の最小の再現が `check Main.tz` と `check Main.tz --target wasm32` で診断を出さず、`run Main.tz -O0`・`-O3` が `report (draft)` を出力します。
- [x] 対照のプログラム 2 の `check Main.tz` で、A 群の 7 関数に診断が出ません。C 群は 92:5 と 97:5 が `E1012`、101:21 が `E1014` のままです。
- [x] 対照のプログラム 2 から C 群の関数を削除し、末尾に `a01_field ()` から `a07_rhs_moves_sibling ()` までの 7 行を足したプログラムが、`run Main.tz -O0` と `-O3` で、B 群の 13 行（`report (draft)` 5 行、`report (3 lines)`、`report (draft)` 3 行、`4`、`nx`、`drop 2`、`report!`）に続けて `report (draft)`、`in (draft)`、`w (draft)`、`iw (draft)`、`report (draft)`、`nx`、`drop 1`、`report!` を出力します。
- [x] `const def` の 2 つの再現が、`run Main.tz -O0` で `7` と `15` を出力します。
- [x] 再現 1b と、上の A 群の呼び出しを足した対照のプログラム 2 が、`TSUZURI_DROP_PLAN=audit target/debug/tsuzuri run Main.tz -O0` でトラップせず、同じ出力になります。
- [x] 計測プログラムの `--allocator counting` の結果で、局所変数全体の形が `allocs 0 reallocs 1` のままです。
- [x] `cargo nextest run --locked --test suite_frontend compound_assignment` が、追加した回帰テストと既存のテストで通ります。
- [x] `cargo nextest run --locked --test suite_ownership` が通ります。
- [x] `node scripts/conformance.mjs target/debug/tsuzuri --rule OWN-033` が、追加したテストを含めて通ります。`node scripts/check-spec.mjs` が通ります。
- [ ] `node scripts/gen-docs.mjs --check` が通ります。（列車統合時に `docs/language.md` を再生成して確認）

## 対象外

- `let mut` の参照をルートにする形（対照のプログラム 1 の D 群。`let mut s = ref mut owner` の後の `s.n += 1` と `s.n += { s.flag = 5; 1 }`）。A38 の D9 は束縛 `s` にガードを置く設計で、このガードが別のフィールドの再借用や別のフィールドへの書き込みと衝突するかを、文書は定めていません。単純代入の形（`b09`）と `let s` の形（`b08`）は受理されます。受理に変える場合は `docs/language.md:4073` に規則を書く必要があるので、別に判断します。手順 1 の変更は、この形の結果を変えません。
- 単純代入 `report.title = report.title + "x"` の `E1012`（`c01`）。`docs/language.md:2692` が定める動作で、変えません。
- `report.title += report.title` の `E1014`（`c03`）。右辺が対象をムーブする形で、`docs/language.md:4072` が定める動作です。
- 局所変数全体以外の場所への `string`・`utf8string` の `+=` が、古いバッファを `realloc` で再利用しないこと。参照の先・要素・右辺が変数を含むフィールドは HEAD でも確保 1 回で、このチケットは、フィールドの形を同じ経路で受理し、計測値を文書に書くところまでを扱います。場所の中でバッファを伸ばす最適化は、性能の課題として別に扱います。
- タプル代入の対象の重複（[GA84](GA84-tuple-assignment-duplicate-element-targets.md)）。
- キャプチャした `let mut` への書き込みの `E1014` に付く注記の文言（[GA86](GA86-e1014-note-for-captured-let-mut.md)）。

## 追加の調査結果（2026-12-23）

HEAD `53d32133`（`2026.12.22+stable.1`、macOS arm64）のソースの複製に、「進め方」1・2 の修正を当てて試しました。

### 修正を試した結果

- 再現 1a・1b、欠陥 2 の最小の再現、`const def` の 2 つの再現、対照のプログラム 1・2 は、どれも「受け入れ条件」の位置と値になりました（`-O0`・`-O3`・`--backend fast`）。再現 1a・1b と最小の再現は、`check --target wasm32`・`wasm64` でも診断が出ません。
- 144 個の組み合わせで拒否されるのは、対象そのものへの借用が生きている 48 個だけになり、38 個の組み合わせでは拒否がなくなりました。
- `TSUZURI_DROP_PLAN=audit` の再現 1b と対照のプログラム 2 は、トラップせずに同じ値を出力しました。
- `suite_ownership` のすべて（487 個）と、`suite_frontend` の `compound_assignment::`・`diagnostic_v2::`・`diagnostics::` は、期待値を変えずに通りました。ほかのテストと `scripts/conformance.mjs` は実行していません。

### 欠陥 2 の `help` と、追記の時間

- `help`（`borrow the field with 'ref'`）に従って `ref report.title += "y"` と書いても、`E1012`（`write the target without 'ref'`）で拒否されます。
- 直した後も、フィールドへの追記は 1 回ごとに文字列の全体を複製します。1 つのフィールドに繰り返し追記する時間は、長さの 2 乗に比例します。「進め方」6 で確保の回数を書き足すときに、この点も書きます。

### 追加の受け入れ条件

- [x] 欠陥 2 の最小の再現の 5 行目を `report.title += { report.title = "k"; "y" }` に替えたプログラムは、今と同じく `E1014` で拒否され、`help` は `the right side of '+=' cannot change 'report.title'; compute it into a 'let' first` のままである。
- [x] 次の関数の `-O0 --emit llvm` の IR で、`local` の本体が今と同じく `@tz.string.append` を呼ぶ。

```text
export def local :: i64 -> i64 = \k ->
    let mut s = String.repeat k "x"
    s += "y"
    s.length
```

## 実装と検証（2026-12-25）

- 実装した変更:
  - `src/ownership/checker_body.rs`: `collect_d9_mutable_ref_roots` 内の局所関数 `walk` を `Checker::place_ref_roots` として抽出し、`E::Assign` の複合代入分岐では `collect_d9_mutable_ref_roots` の代わりに `self.place_ref_roots(place, &mut mut_ref_roots)` を呼ぶように変更（`exclusive_base_guard` は不変）。
  - `src/check/checker_expr.rs`: `compound_assign` の `string`・`utf8string` 左オペランドを `ReferenceOperand(Borrow(p, false))` へ切り替える条件に `matches!(hoisted_place.kind, TypedExprKind::Field(..))` を追加。
  - `tests/compound_assignment.rs`: `ga81_let_mut_record_field_compound_assign_and_string_append` を追加（再現 1a/1b/2、wasm32 `check`、`-O0`・`-O3`・`--backend fast`、`TSUZURI_DROP_PLAN=audit`、対照 1・2、C/D 群の診断と help、`const def` 2 件、144 件・38 件の組み合わせ、局所変数全体の `@tz.string.append` IR）。
  - `tests/conformance/OWN/OWN-033-compound-assignment-rhs-may-change-another-field.tz` を追加し、`node scripts/check-spec.mjs --write` で `spec/rules/OWN.md`・`spec/README.md` を更新。
  - `docs/language/03-types-and-memory.md`: フィールド・要素・参照先への `string`・`utf8string` `+=` が借用して読みムーブしないこと、および `realloc` を使わず 1 回ごとに確保・解放して繰り返し追記が合計長の二乗になることを追記（`docs/language.md` の再生成と `gen-docs.mjs --check` は列車統合時に実行）。
- 実行したコマンドと結果:
  - `cargo fmt --all -- --check`: 成功
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 成功
  - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_frontend compound_assignment`: 成功
  - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership`: 成功
  - `node scripts/check-spec.mjs --write && node scripts/check-spec.mjs`: `check-spec: ok (273 active, 28 retired, 292 tests)`
  - `node scripts/conformance.mjs target/debug/tsuzuri --rule OWN-033`: `conformance: 2 tests, 2 ok, 0 failed`
  - `target/debug/tsuzuri run --no-cache -O0 --allocator counting target/scratch/ga81/measure/Main.tz`:
    - `0` (`whole_local`): `length 88 allocs 0 reallocs 1 frees 1`
    - `1` (`through_parameter`): `length 88 allocs 1 reallocs 0 frees 1`
    - `2` (`field_rhs_names_owner`): `length 88 allocs 1 reallocs 0 frees 2`
    - `3` (`field_rhs_plain`): `length 88 allocs 1 reallocs 0 frees 2`
- `tsuzuri-docs` で同期が必要なページ（別リポジトリのため未編集）:
  - `docs/expressions/operators.md`、`docs/ownership/memory-layout.md`
- チケットから外れた判断:
  - 対照 1 の `c08_deref_rebind` の help 期待値は既存実装どおり `'r'`（`deref r` ではない）で検証した。
  - 列車統合ルールに従い `docs/language.md` の直接編集と `scripts/gen-docs.mjs` の実行は保留した。
