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
| 起票 | 2026-12-23（A・B・D・E は Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。C はその確認の中で見つけ、起票の担当が再現した。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜6 の修正は、ソースの複製に当てて試した。リポジトリのテストは、関係するものだけを実行した。2026-12-24 に、既定案を性能を優先する案へ替え、HEAD `f9bf9498` の複製に当てて試した（D-75）） |
| 承認 | 承認済み（2026-12-24、D-75）: D1（B の `sort_by` だけ）。NaN を含むキーを昇順でも降順でも最後に置き、仕様の 1 文を変える。NaN の検査はループの外へ出し、NaN のない入力の並べ替え・取り出し・探索を今より遅くしない |
| 影響 | A: `PriorityQueue` の全関数。B: `Array`・`List` の `sort_by`・`rsort_by` と `Array.sort_by_mut`。C: `Vec.bsearch`・`bsearchr`。D: `Array.bsearch`（要素が `f64` だけでも起きる）。E: `SmallVec` の `<`・`<=`・`>`・`>=`。NaN を含まないキーで起きるのは、C を `Ord` が `Eq` より粗い型で使うときだけである |
| 主な影響ファイル | `src/polymorph/specializer.rs`・`src/polymorph/classes.rs`・`src/polymorph.rs`（`Eq.eq x x` の省略）, `std/PriorityQueue.tz`（`priority_lt`、`sift_down`、`sift_down_hole`）, `std/Array.tz`（`key_takes_right`、`key_order`、`bsearch`）, `std/Vec.tz`（`ordering`、`bsearchr`）, `std/SmallVec.tz`（`slices_lt` と `Ord` のインスタンス）, `tests/priority_queue.rs`, `tests/vec_dotnet.rs`, `tests/small_vec.rs`, `tests/fixtures/array_fsharp/Main.tz`, `tests/fixtures/list_fsharp/Main.tz`, `tests/mutable_slices.rs`, `docs/language/05-control-and-expressions.md`, `docs/architecture/03-frontend-and-types.md` |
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

- 見つけ方: A・B・D・E の規則を Lean 4 でモデルにしました（[付録](GB53-appendix-model.md)）。実装では、0・1・NaN の組 9 個をキーとする長さ 0〜4 の配列 7,381 個をすべて `Array.sort_by` に渡し、6 個で NaN を含まない 2 つのキーの順が逆でした。同じ配列を優先度にした `PriorityQueue` は、1,382 個で取り出す順が「PriorityQueue」の文と違いました。同じ配列を `Vec.sort` で並べ、NaN を含まない 4 個のキーを探すと、29,524 回のうち 814 回が `Vec.index_of` と違いました。1・2・3・NaN からなる長さ 0〜4 の配列 341 個と検索値 6 個の `Array.bsearch` は、2,046 回のうち 684 回が `Array.index_of` と違いました。

## 決定事項

- **D1**（既定案）: `sort_by`・`rsort_by`・`sort_by_mut` は、自分自身と等しくないキー（NaN と、NaN を含むタプルやレコード）を、昇順でも降順でも最後に、入力の順で置きます。`PriorityQueue` と `Vec.sort` の規則の前後を逆にしたものです。`[(0, nan), (1, 0)]` の結果が `[(1, 0), (0, nan)]` に変わります。
  - 理由: `Eq` と `Ord` だけを使う整列では、今の文を守れません。NaN を含むキーには、`(nan, 0)` のように何とも比べられないものと、`(0, nan)` のように一部のキーとだけ順序が決まるものがあり、どの組の順序が決まるのかは、全部の組を比べないと分からないからです。
  - `f64` などの数値のキーの結果は変わりません。`tsuzuri-docs` の「Array」のページは、すでに「すべてのキー型で自己非等値キー（NaN）を末尾へ集めます」と書いています。
  - 案 2: 今の文を残し、NaN をどの数よりも後ろとみなす成分ごとの全順序の比較を、コンパイラーがキーの型から自動生成します。`Ord` を手で書いた型の扱いも決める必要があり、規模は L になります。
- 採らない案（実装）: 直した比較を、ヒープと整列のループの中で毎回調べます（このチケットの元の手順）。NaN のない入力でも、`-O3` の命令数が今より増えます。100 文字を超える文字列の優先度の push と pop は 1.44 倍、`i64` の `sort_by` は 1.09 倍、長い文字列の `Vec.bsearchr` は 1.97 倍でした。「進め方」の形では、それぞれ 0.73 倍・1.00 倍・0.97 倍です。

A・C・D・E は D1 を待たずに直せます。

## 進め方

どの修正も、キーが自分自身と等しいか（`Eq.eq x x`）を調べます。1 でこの検査をキーの型ごとに省き、2〜6 で検査をループの外へ出します。行番号は HEAD `f9bf9498` のものです。

1. コンパイラ: `lower_tree_with_sink`（`src/polymorph/specializer.rs` 3383 行）の最初で、同じ場所どうしの `Eq.eq x x` を、自分自身と違う値になりうる成分の比較だけに置き換えます。成分がなければ `true` にし、それで決まる `!`・`&&`・`||`・`if` も消します。`string` の比較の呼び出しは LLVM では消えないので、ここで消します。
   - 省けるのは、整数・`bool`・文字・文字列・固定小数点・`Rational` と、それだけからなる配列・リスト・タプル・`deriving` のレコードと共用体です。`std` が手で書いた `BigInt`・`SmallBytes`・`SmallVec`・`Tensor` は、型引数がどれも省けるときに省きます。手で書いた `Eq` は、`left.name == right.name && …` のように、2 つの引数の同じ場所だけを比べるときに省きます。ほかの手で書いた `Eq` と、浮動小数点の比較は残します。
   - 同じ場所とみなすのは、ローカル・フィールド・参照外しだけからなる式です。`values[i]` は範囲外でトラップするので、対象にしません。
   - 共有参照で渡した 2 つの浮動小数点数を `if Ord.lt a b then …` のように比べたとき、`then` の中の `Eq.eq a a` と `Eq.eq b b` も `true` にします。NaN なら `<` が `false` になるからです。
   - 手で書いた `Eq` の本体は、特殊化が関数の本体を取り出す前に調べて、`Classes` に置きます。特殊化を途中から再開する経路（`SavedSpecializer`、746 行）でも同じ表を使います。
2. A: `priority_lt` を、`precedes<const NAN: bool>` に替えます。

```text
if !NAN then Ord.lt left right
elif Ord.lt left right then Eq.eq right right
else !(Eq.eq left left) && Eq.eq right right
```

   - NaN を含む優先度は最小なので、キューにあれば必ず根にあります。`pop`・`pop_mut` は取り出す根を、`pop_push`・`pop_push_mut`・`push_pop_mut` は根と新しい優先度を 1 回だけ調べ、どちらも自分自身と等しければ `sift_down::<false>`・`sift_down_hole::<false>` を呼びます。等しくなければ、`@inline(never)` の関数に分けた `::<true>` の版を呼びます。
   - `sift_up`・`heapify` と、`push_pop`・`push_pop_mut` の根との比較は、いつも `precedes::<true>` を使います。`push` は数回しか比べないので、2 つの版に分けると遅くなります。
3. C: `ordering` を消します。`bsearchr` は、探す値か最初の要素が自分自身と等しくないときだけ、NaN を調べる比較で探します。`Vec.sort` は NaN を含む要素を先頭に集めるので、最初の要素だけで分かります。ほかの場合の比較は、`if Ord.lt element item then -1 elif Ord.lt item element then 1 else 0` です。並んでいない `Vec` のために、`0` を返す前だけ `element` が自分自身と等しいかを調べます。`Eq.eq left right` は使いません。
4. D: `Array.bsearch` の最後の条件を `Ord.le (ref values[lower]) target` にします。`Eq.eq` にすると、`Ord` が `Eq` より粗い型の結果が変わるので使いません。
5. E: `slices_lt` を消し、`lt`・`le`・`gt`・`ge` を `Ord.lt (as_slice left) (as_slice right)` のように、配列の比較へそのまま渡します。`i8u` の要素では、`memcmp` を使う経路（PR12）も使われるようになります。
6. B（D1）: `key_takes_right` を消します。`key_order<const DOWN: bool>` は、自分自身と等しくないキーの数を先に数えます。0 個なら、`Ord.lt` だけの比較で全部の位置を整列します。1 個以上なら、`@inline(never)` の `key_order_nan` が、等しいキーの位置を前、等しくないキーの位置を後ろに入力の順で分け、前だけを整列します。昇順か降順かは const 引数で渡します。実行時の引数のまま比較を軽くすると、整列のループが 2 つの比較を毎回両方計算する形になり、完全 LTO の `i64` で命令数が 1.26 倍になりました。
7. `docs/language/05-control-and-expressions.md` の「配列・リスト API」の「キーの `Ord` で順序が決まる 2 つの要素（…）はその順序のままで、…」の文を、D1 の規則に変えます。この文を固定している `tests/fixtures/array_fsharp/Main.tz` 647〜656 行と `tests/fixtures/list_fsharp/Main.tz` 725〜734 行では、昇順の `sort_by` の期待値だけが変わります。`docs/architecture/03-frontend-and-types.md` の「優先度付きキュー（PriorityQueue、C22）」（412 行）は、今の `priority_lt` の式を書いているので直し、特殊化の説明に 1 の省略を足します。`tests/mutable_slices.rs` の `writes_that_main_rejects_keep_their_diagnostics` は、`std/Array.tz` の 1986 行と 1999 行を期待値に持つので、行がずれると期待値も変わります。各 `bsearch` の説明に、NaN を探したときの結果（`Array` は `None`、`Vec` は NaN の範囲の位置）を書きます。

1〜6 を当てたコンパイラでは、`-O0`・`-O3`・`--backend fast` と wasm32 の `-O0`・`-O3` で、A は `b (3, nan)`、B は `[(1, 0), (2, 0), (nan, 0), (0, nan)]`、C は `3`、D は `None None`、E は `false` になりました。「見つけ方」の 7,381 個の配列で、`sort_by`・`PriorityQueue`・`Vec.bsearch` の誤りは 0 件です。`suite_stdlib` の 380 件で失敗したのは、7 の 2 つの fixture を使う 5 件だけです。

NaN のない入力の命令数は、今を 1 とすると次のとおりです（100,000〜400,000 個、`-O3` の既定の ThinLTO、macOS arm64、`/usr/bin/time -l`）。

| | `i64` | `f64` | `(i64, f64)` | 短い文字列 | 長い文字列 |
| --- | --- | --- | --- | --- | --- |
| `PriorityQueue` の push と pop | 1.00 | 0.91 | 0.98 | 0.73 | 0.73 |
| `push_pop_mut` と `pop_mut` | 1.00 | 0.87 | 0.98 | – | – |
| `sort_by`・`rsort_by` | 1.00 | 0.91 | 0.94 | 0.89 | 0.72 |
| `sort_by_mut` | 1.00 | 0.91 | 0.95 | – | – |
| `Vec.bsearchr` | 1.00 | 1.00 | 1.00 | 0.98 | 0.97 |
| `Array.bsearch` | 1.00 | 1.00 | 1.00 | 0.99 | 0.98 |
| `SmallVec` の `<`・`<=` | 0.97 | 0.97 | 0.88 | – | – |

最大メモリ量は変わりません。残る費用は次の 3 つです。

- `(i64, f64)` のように浮動小数点数を含むタプルを `push` だけする処理と、配列からキューを作る処理は、命令数が最大 1.03 倍です。ループの外へ出せない検査が残るためで、同じキューから取り出すところまで測ると 1.00 倍以下です。
- 小さいプログラムに使われる完全 LTO では、`sort_by` は、整数と `f64` のキーで 1.00 倍、タプルと文字列で 0.73〜0.96 倍です。7 種類のキーの型を 1 つにまとめたプログラムを `--lto full` でビルドしたときだけ、`i64` が 1.03 倍でした。
- 浮動小数点数を含むキーの型では、NaN の経路のコードが、`sort_by` の型と向きごとに 1.2〜1.4 KB 増えます。整数のキーの `sort_by` のコードの大きさは変わりません。

1 の検査がコンパイル時間に与える影響は測っていません。式を 1 回たどるだけなので、小さいと考えます【推定】。

## 受け入れ条件

- [ ] A・C・D・E: 再現プログラムが `A: b (3, nan)`、`C: 3, index_of 3`、`D: None None`、`E: false, slice false` を、`-O0`・`-O3`・`--backend fast` と wasm32 で出す
- [ ] A: 0・1・NaN の組をキーとする長さ 0〜4 のすべての配列で、`PriorityQueue` から取り出した順に、NaN を含むキー、含まないキーの昇順と並ぶ
- [ ] B（D1）: 同じ配列で、`Array.sort_by`・`rsort_by`・`sort_by_mut` と `List.sort_by`・`rsort_by` が、NaN を含まないキーを順に並べ、その後ろに NaN を含むキーを入力の順で置く
- [ ] C・D: `Vec.sort` で並べた 2 要素のタプルの `Vec` と、`Array.sort` で並べた `f64` の配列で、NaN を含まない値を `bsearch` で探すと、`index_of` で見つかるときだけ見つかり、その位置の要素が検索値と等しい
- [ ] C: 「同じ原因のほかの形」の `Item` で、`Vec.bsearch` が `Array.bsearch` と同じ `1` を返す
- [ ] 今も正しい形が変わらない: `f32`・`f64`・`i64`・`string` のキーの結果、同じキーの安定性、`cargo nextest run --locked --test suite_stdlib` の `priority_queue::`・`vec_dotnet::`・`small_vec::`・`array_fsharp::`・`list_fsharp::` が成功する（期待値を変えるのは「進め方」7 の fixture の 2 か所だけ）
- [ ] 今より遅くならない: NaN のないキー（`i64`・`f64`・`(i64, f64)`・短い文字列・100 文字を超える文字列、100,000 個以上）で、「進め方」の表の 7 行の処理の命令数（`-O3`、`/usr/bin/time -l` の `instructions retired`）が、修正前の 1.01 倍を超えない。`push` だけの処理と配列からキューを作る処理は、1.03 倍を超えない
- [ ] `i64`・`string` だけをキーにした `sort_by` と `PriorityQueue` のプログラムを `-O3` でビルドした実行ファイルに、`key_order_nan`・`sift_down_nan`・`sift_down_hole_nan` のシンボルが残らない（`nm` で確かめる）

## 対象外

- `Array.sort`・`rsort`・`sort_mut` が、NaN を含むタプルやレコードを並べる順（仕様は約束していない。D の「整列済み」にも当たらない）。
- `Tensor` の集合の関数（GB67）。
- `Array.sort_by_mut` が関数や参照の要素で拒否されること（GB52。`std/Array.tz` の同じ場所を変えるので、片方をマージしてからもう片方を始める）。
