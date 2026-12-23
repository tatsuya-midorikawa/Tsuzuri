# GB53: NaN を含むタプルやレコードをキーにすると、`PriorityQueue`・`sort_by`・`bsearch`・`SmallVec` の比較の順が狂う

| 項目 | 内容 |
| --- | --- |
| ID | GB53 |
| 分類 | 不具合（誤った結果。std の比較関数が、整列と二分探索に必要な順序になっていない） |
| 優先度 | P2（値が誤るが、キーが NaN を含むとき（C は、`Ord` が `Eq` より粗い型でも）だけ起きる。`Array.bsearch` は、`f64` の配列に NaN が 1 つあるだけで、ない値を見つけたと返す） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | C04・C18・C22・PR12・PR58 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（A・B・D・E は Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。C はその確認の中で見つけ、起票の担当が再現した。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜5 の修正は、ソースの複製に当てて試した。リポジトリのテストは、関係するものだけを実行した） |
| 承認 | 要承認: D1（B の `sort_by` だけ。仕様の 1 文を変える） |
| 影響 | A: `PriorityQueue` の全関数。B: `Array`・`List` の `sort_by`・`rsort_by` と `Array.sort_by_mut`。C: `Vec.bsearch`・`bsearchr`。D: `Array.bsearch`（要素が `f64` だけでも起きる）。E: `SmallVec` の `<`・`<=`・`>`・`>=`。NaN を含まないキーで起きるのは、C を `Ord` が `Eq` より粗い型で使うときだけである |
| 主な影響ファイル | `std/PriorityQueue.tz`（`priority_lt`）, `std/Array.tz`（`key_takes_right`、`bsearch`）, `std/Vec.tz`（`ordering`）, `std/SmallVec.tz`（`slices_lt` と `Ord` のインスタンス）, `tests/priority_queue.rs`, `tests/vec_dotnet.rs`, `tests/small_vec.rs`, `tests/fixtures/array_fsharp/Main.tz`, `tests/fixtures/list_fsharp/Main.tz`, `tests/mutable_slices.rs`, `docs/language/05-control-and-expressions.md`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def shown :: Maybe<i64> -> string = \found ->
    match found with
    | Some index -> $"{index}"
    | None -> "None"

def main :: unit -> i32 = \() ->
    let nan = 0.0 / 0.0
    // A. 優先度は (コスト, 見積もり)。見積もりが不明なら NaN
    let queue = PriorityQueue.empty() |> PriorityQueue.push "a" (1.0, 0.0) |> PriorityQueue.push "b" (3.0, nan)
    match PriorityQueue.pop queue with
    | (_, Some (name, priority)) -> do! IO.puts $"A: {name} {priority}"
    | (_, None) -> do! IO.puts "empty"
    // B. NaN を含まない (2, 0) と (1, 0) の順
    let keys = Array.sort_by (\key -> key) [(nan, 0.0), (2.0, 0.0), (0.0, nan), (1.0, 0.0)]
    do! IO.puts $"B: {keys}"
    // C. `Vec.sort` で並べた `Vec` を探す
    let sorted = Vec.sort (Vec.of_array [(5, nan), (1, 0.0), (6, nan), (2, 0.0), (7, nan)])
    do! IO.puts $"C: {Vec.bsearch (1, 0.0) (ref sorted)}, index_of {Vec.index_of (1, 0.0) (ref sorted)}"
    // D. `Array.sort` で並べた配列にない数を探す
    let numbers = Array.sort [2.0, nan, 1.0]
    do! IO.puts $"D: {shown (Array.bsearch 3.0 (ref numbers))} {shown (Array.bsearch nan [1.0, 2.0])}"
    // E. `SmallVec` と、そのスライスを比べる
    let x: SmallVec<f64, 4> = SmallVec.of_array [nan]
    let y: SmallVec<f64, 4> = SmallVec.of_array [1.0]
    do! IO.puts $"E: {x <= y}, slice {SmallVec.as_slice x <= SmallVec.as_slice y}"
    0
```

- 実際の結果（native の `-O0`・`-O3`・`--backend fast` と、wasm32 の `-O0`・`-O3` で同じ）:

```text
$ tsuzuri run Main.tz
A: a (1, 0)
B: [(2, 0), (nan, 0), (0, nan), (1, 0)]
C: -1, index_of 3
D: 2 0
E: true, slice false
```

- 期待する結果と根拠（ファイル名のない「PriorityQueue」と「配列・リスト API」は、`docs/language/05-control-and-expressions.md` の節）:

| | 期待する結果 | 根拠 |
| --- | --- | --- |
| A | `b (3, nan)` | 「PriorityQueue」: 「`NaN` など自己等価性を満たさない優先度は `Vec.sort` および `.NET` と同じくすべての有限・無限値より先に整列し」。`Vec.sort` は `[(3, nan), (1, 0)]` を返す |
| B | `(1, 0)` が `(2, 0)` より前 | 「配列・リスト API」: 「キーの `Ord` で順序が決まる 2 つの要素（`(0, nan)` と `(1, 0.0)` など）はその順序のままで」 |
| C | `3, index_of 3` | `std/Vec.tz` 1117 行の説明: 「The index of `item` in a `Vec` sorted by `Ord`」 |
| D | `None None` | 「配列・リスト API」: 「重複要素が存在する場合は先頭の一致インデックスを返します。」。NaN に等しい値はない（`docs/language/06-numerics-recursion-abi.md`「数値仕様」） |
| E | `false, slice false` | 「NaN に対する等価比較 `==` および大小順序比較は常に `false`」（同「数値仕様」）。同じ要素の配列の `<=` は `false` |

- 原因（行番号は HEAD `53d32133` のもの）: タプルとレコードの `<` は、最初に等しくない成分で結果が決まり、その成分が NaN なら `false` です。したがって `(0, nan) < (1, 0)` は真で、`(nan, 0)` はどのキーとも比べられません。A〜C は、`Ord` で決まらないときだけ NaN を調べるので、「どちらも先でない」という関係が推移しなくなります。たとえば B の規則では、`(0, nan)` と `(nan, 0)`、`(nan, 0)` と `(1, nan)` はどちらも先でないのに、`(0, nan)` は `(1, nan)` より先です。整列とヒープは、比べていない組の順をこの推移から決めるので、NaN を含まないキーの順まで狂います。
  - A: `priority_lt`（`std/PriorityQueue.tz` 18〜19 行）。`Vec.sort` は、NaN を含む要素を `unordered_first`（`std/Vec.tz` 536 行）で先に前へ集めるので、規則が違います。
  - B: `key_takes_right`（`std/Array.tz` 1925〜1928 行）。
  - C: `ordering`（`std/Vec.tz` 1097〜1103 行）も `Ord` を先に調べるので、`Vec.sort` が作る順と合いません。
  - D: `std/Array.tz` 1347 行は、見つけた位置の要素が検索値と一致するかを `!(Ord.lt target …)` で調べます。NaN は何より大きくもないので、一致とみなされます。
  - E: `slices_lt`（`std/SmallVec.tz` 26〜39 行）は、どちらも小さくない成分を等しいとみなして次へ進みます。`<=` と `>=`（427・429 行）は、逆向きの `<` の否定です。そのため `[2, 0] < [nan, 1] < [1, 2] < [2, 0]` のように循環します。

- 同じ原因のほかの形: `PriorityQueue` に 22 件を入れ、優先度を 1 番目 `(2, 0)`、2 番目 `(3, nan)`、6 番目 `(nan, 0)`、22 番目 `(1, 0)`、ほかを `(9, 0)` にすると、`pop` は `(2, 0)` を `(1, 0)` より先に返します。`[nan, 9] > [1, 1]` は、`SmallVec` では `true`、スライスでは `false` です。C は、NaN がなくても、`Ord` が `Eq` より粗い型で起きます。`key` だけを比べる `Ord` を手で書いたレコード `Item { key: i64, tag: i64 }` の並べた `Vec` から、`key` が同じで `tag` が違う値を探すと、`Array.bsearch` は `1` を返し、`Vec.bsearch` は `-2`（ない）を返します。`ordering` が、`Ord` で決まらない組を `Eq.eq left right` で分けるからです。

- 見つけ方: A・B・D・E の規則を Lean 4 でモデルにしました（[付録](T-nan-keys-order-appendix-model.md)）。実装では、0・1・NaN の組 9 個をキーとする長さ 0〜4 の配列 7,381 個をすべて `Array.sort_by` に渡し、6 個で NaN を含まない 2 つのキーの順が逆でした。同じ配列を優先度にした `PriorityQueue` は、1,382 個で取り出す順が「PriorityQueue」の文と違いました。同じ配列を `Vec.sort` で並べ、NaN を含まない 4 個のキーを探すと、29,524 回のうち 814 回が `Vec.index_of` と違いました。1・2・3・NaN からなる長さ 0〜4 の配列 341 個と検索値 6 個の `Array.bsearch` は、2,046 回のうち 684 回が `Array.index_of` と違いました。

## 決定事項

- **D1**（既定案）: `sort_by`・`rsort_by`・`sort_by_mut` は、自分自身と等しくないキー（NaN と、NaN を含むタプルやレコード）を、昇順でも降順でも最後に、入力の順で置きます。`PriorityQueue` と `Vec.sort` の規則の前後を逆にしたものです。`[(0, nan), (1, 0)]` の結果が `[(1, 0), (0, nan)]` に変わります。
  - 理由: `Eq` と `Ord` だけを使う整列では、今の文を守れません。NaN を含むキーには、`(nan, 0)` のように何とも比べられないものと、`(0, nan)` のように一部のキーとだけ順序が決まるものがあり、どの組の順序が決まるのかは、全部の組を比べないと分からないからです。
  - `f64` などの数値のキーの結果は変わりません。`tsuzuri-docs` の「Array」のページは、すでに「すべてのキー型で自己非等値キー（NaN）を末尾へ集めます」と書いています。
  - 案 2: 今の文を残し、NaN をどの数よりも後ろとみなす成分ごとの全順序の比較を、コンパイラーがキーの型から自動生成します。`Ord` を手で書いた型の扱いも決める必要があり、規模は L になります。

A・C・D・E は D1 を待たずに直せます。

## 進め方

1. A: `priority_lt` を次の形にします。`left` だけが NaN を含めば真、`right` が含めば偽なので、NaN を含む優先度どうしは同順位になります。`Eq.eq right right && (!(Eq.eq left left) || Ord.lt left right)` と同じ値ですが、比較の回数が減ります。比較だけを測ると、時間は `f64` で今の 0.4 倍、`string` で 1.3 倍でした（`Eq` を先に 2 回調べる形は 1.5 倍と 1.4 倍）。

```text
if Ord.lt left right then Eq.eq right right else !(Eq.eq left left) && Eq.eq right right
```

2. C: `ordering` は、自分と等しいかを先に調べ、`Eq.eq left right` を使いません。

```text
if !(Eq.eq left left) then (if Eq.eq right right then -1 else 0)
elif !(Eq.eq right right) then 1
elif Ord.lt left right then -1
elif Ord.lt right left then 1
else 0
```

3. D: `Array.bsearch` の最後の条件を `Ord.le (ref values[lower]) target` にします。`Eq.eq` にすると、`Ord` が `Eq` より粗い型の結果が変わるので使いません。
4. E: `slices_lt` を消し、`lt`・`le`・`gt`・`ge` を `Ord.lt (as_slice left) (as_slice right)` のように、配列の比較へそのまま渡します。`i8u` の要素では、`memcmp` を使う経路（PR12）も使われるようになります。
5. B（D1 の既定案）: `key_order` で、自分と等しいキーの位置と、等しくないキーの位置を、先に 2 つの配列へ分けます。等しいキーの位置だけを `Ord.lt` の比較で整列し、等しくないキーの位置をその後ろに付けます。`key_takes_right` は消します。`Eq` を調べるのはキーごとに 1 回で、100,000 個の `i64`・`f64`・`(i64, f64)` のキーの `sort_by` の時間は変わりませんでした（1.99 / 2.16 / 2.91 ms が 2.01 / 2.08 / 2.94 ms）。
6. `docs/language/05-control-and-expressions.md` の「配列・リスト API」の「キーの `Ord` で順序が決まる 2 つの要素（…）はその順序のままで、…」の文を、D1 の規則に変えます。この文を固定している `tests/fixtures/array_fsharp/Main.tz` 647〜656 行と `tests/fixtures/list_fsharp/Main.tz` 725〜734 行では、昇順の `sort_by` の期待値だけが変わります。`docs/architecture/03-frontend-and-types.md` の「優先度付きキュー（PriorityQueue、C22）」（412 行）は、今の `priority_lt` の式を書いているので直します。`tests/mutable_slices.rs` の `writes_that_main_rejects_keep_their_diagnostics` は、`std/Array.tz` の 1986 行と 1999 行を期待値に持つので、行がずれると期待値も変わります。各 `bsearch` の説明に、NaN を探したときの結果（`Array` は `None`、`Vec` は NaN の範囲の位置）を書きます。

1〜5 を当てたコンパイラでは、`-O0`・`-O3`・`--backend fast` と wasm32 の `-O0`・`-O3` で、A は `b (3, nan)`、B は `[(1, 0), (2, 0), (nan, 0), (0, nan)]`、C は `3`、D は `None None`、E は `false` になりました。「見つけ方」の 7,381 個の配列と 29,524 回・2,046 回の検索で、誤りは 0 件です。`suite_stdlib` の `array_fsharp::`・`list_fsharp::`・`priority_queue::`・`vec_dotnet::`・`small_vec::` で失敗したのは、6 の fixture の 2 つのテストだけで、期待値を変えると成功しました。

## 受け入れ条件

- [ ] A・C・D・E: 再現プログラムが `A: b (3, nan)`、`C: 3, index_of 3`、`D: None None`、`E: false, slice false` を、`-O0`・`-O3`・`--backend fast` と wasm32 で出す
- [ ] A: 0・1・NaN の組をキーとする長さ 0〜4 のすべての配列で、`PriorityQueue` から取り出した順に、NaN を含むキー、含まないキーの昇順と並ぶ
- [ ] B（D1）: 同じ配列で、`Array.sort_by`・`rsort_by`・`sort_by_mut` と `List.sort_by`・`rsort_by` が、NaN を含まないキーを順に並べ、その後ろに NaN を含むキーを入力の順で置く
- [ ] C・D: `Vec.sort` で並べた 2 要素のタプルの `Vec` と、`Array.sort` で並べた `f64` の配列で、NaN を含まない値を `bsearch` で探すと、`index_of` で見つかるときだけ見つかり、その位置の要素が検索値と等しい
- [ ] C: 「同じ原因のほかの形」の `Item` で、`Vec.bsearch` が `Array.bsearch` と同じ `1` を返す
- [ ] 今も正しい形が変わらない: `f32`・`f64`・`i64`・`string` のキーの結果、同じキーの安定性、`cargo nextest run --locked --test suite_stdlib` の `priority_queue::`・`vec_dotnet::`・`small_vec::`・`array_fsharp::`・`list_fsharp::` が成功する（期待値を変えるのは「進め方」6 の fixture の 2 か所だけ）

## 対象外

- `Array.sort`・`rsort`・`sort_mut` が、NaN を含むタプルやレコードを並べる順（仕様は約束していない。D の「整列済み」にも当たらない）。
- `Tensor` の集合の関数（GB67）。
- `Array.sort_by_mut` が関数や参照の要素で拒否されること（GB52。`std/Array.tz` の同じ場所を変えるので、片方をマージしてからもう片方を始める）。
