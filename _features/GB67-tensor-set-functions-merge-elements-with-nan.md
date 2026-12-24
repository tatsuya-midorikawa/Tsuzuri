# GB67: `Tensor.unique` などの集合の関数が、NaN を含むタプルやレコードをすべて同じ要素とみなして消す

| 項目 | 内容 |
| --- | --- |
| ID | GB67 |
| 分類 | 不具合（誤った結果。等値の判定） |
| 優先度 | P3（NaN を含むタプルやレコードを `Tensor` の要素にして、集合の関数を使ったときだけ起きる。数値の要素では起きない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW26](../_perfs/PW26-wave26-p3-stdlib-collections-serde-regex-numerics-and-tensor.md) |
| 関連 | NC07 |
| 親 | [PW26](../_perfs/PW26-wave26-p3-stdlib-collections-serde-regex-numerics-and-tensor.md) |
| 状態 | todo |
| 起票 | 2026-12-23（比較の規則を Lean 4 のモデルで調べていて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜3 の修正は、ソースの複製に当てて試した。リポジトリのテストは、関係するものだけを実行した。2026-12-24 に、既定案を性能を優先する案へ替え、HEAD `f9bf9498` の複製に当てて試した（D-75）） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。7 関数の型に `Hash<'a>` を足し、NaN を含む要素だけを `Hash` で区別する。NaN のない入力は今より遅くしない |
| 影響 | `Tensor.unique`・`unique_full`・`isin`・`intersect1d`・`union1d`・`setdiff1d`・`setxor1d`。native の `-O0`・`-O3`・`--backend fast` と、wasm32 の `-O0`・`-O3` で同じ結果である。`sort`・`argsort`・`searchsorted` と分位点の関数は正しい |
| 主な影響ファイル | `std/tensor/07-sorting-and-sets.part`（7 関数と `stable_argsort_slice`）, `std/Tensor.tz`（`std/tensor/` から自動生成される）, `tests/tensor_stats.rs`, `docs/language/05-control-and-expressions.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def main :: unit -> i32 = \() ->
    let nan = 0.0 / 0.0
    let rows = Tensor.of_array [4] [(1, nan), (2, nan), (3, nan), (4, 7.5)]
    let one = Tensor.of_array [1] [(1, nan)]
    let two = Tensor.of_array [2] [(2, nan), (9, nan)]
    do! IO.puts $"unique: {Tensor.to_array (Tensor.unique (Tensor.view (ref rows)))}"
    do! IO.puts $"isin: {Tensor.to_array (Tensor.isin (Tensor.view (ref one)) (Tensor.view (ref two)))}"
    do! IO.puts $"intersect1d: {Tensor.to_array (Tensor.intersect1d (Tensor.view (ref one)) (Tensor.view (ref two)))}"
    do! IO.puts $"union1d: {Tensor.to_array (Tensor.union1d (Tensor.view (ref one)) (Tensor.view (ref two)))}"
    do! IO.puts $"setdiff1d: {Tensor.to_array (Tensor.setdiff1d (Tensor.view (ref two)) (Tensor.view (ref one)))}"
    do! IO.puts $"setxor1d: {Tensor.to_array (Tensor.setxor1d (Tensor.view (ref two)) (Tensor.view (ref one)))}"
    do! IO.puts $"Array.distinct: {Array.distinct [(1, nan), (2, nan), (3, nan), (4, 7.5)]}"
    0
```

- 実際の結果: 最初の成分が違う行が、1 つにまとめられます。`unique_full` の `inverse` は `[1, 1, 1, 0]`、`counts` は `[1, 3]` です。

```text
$ tsuzuri run Main.tz
unique: [(4, 7.5), (1, nan)]
isin: [true, true]
intersect1d: [(1, nan)]
union1d: [(1, nan)]
setdiff1d: []
setxor1d: []
Array.distinct: [(1, nan), (2, nan), (3, nan), (4, 7.5)]
```

- 期待する結果と根拠: `unique` は 4 行、`isin` は `[false, false]`、`intersect1d` は空、`union1d` と `setxor1d` は 3 行、`setdiff1d` は `(2, nan)` と `(9, nan)` の 2 行になるはずです。
  - `std/Tensor.tz` 8021 行の `unique` の説明は、「Returns the sorted unique 1-D elements of flattened `view` (collapsing multiple `NaN`s into one trailing `NaN`).」です。`(1, nan)` と `(2, nan)` は NaN ではなく、`(1, nan) < (2, nan)` は `true` です。
  - `docs/language/05-control-and-expressions.md`「配列・リスト API」は、`distinct` などについて「NaN はすべて 1 つのキー、`(0, nan)` と `(1, nan)` は別のキーです。」と書いています。`Tensor` の節には、NaN を含むタプルやレコードについての文はありません。

- 原因（行番号は HEAD `53d32133` のもの）: `total_cmp`（`std/tensor/04-manipulation-and-creation.part` 2458 行）は、両方の値が自分自身と等しくないとき 0 を返します。この 0 は「同順位」の意味で、整列には正しい値です。集合の関数（`std/tensor/07-sorting-and-sets.part` の 202・206・233・243・269・287・301・344・365・400・427 行）は、0 を「等しい」と読むので、NaN を含む要素をすべて 1 つとみなします。`Ord` を先に調べても直りません。`(nan, 1)` と `(nan, 2)` は `<` で順序が決まらず、やはり 0 になります。

- 見つけ方: 比較の規則のモデルから、同順位と等値が食い違う要素の組を求め、`total_cmp` を使う関数に渡しました。原因は 1 か所の式で分かるので、モデルは付けていません。

## 決定事項

- **D1**（既定案）: 7 関数は、NaN を含む要素を `Array.distinct` と同じ規則（`Hash.hash` が同じなら同じ要素）で区別します。そのため、7 関数の型の制約に `Hash<'a>` を足します（`unique :: (Ord<'a>, Hash<'a>, Copy<'a>) => …`）。数値の要素の結果は変わりません。`deriving (Eq, Ord)` だけで `Hash` のないレコードは、この 7 関数では `Hash` を付けるまで拒否されます。
  - 整列は今の `total_cmp` のまま行い、NaN を含む要素を最後に集めます。NaN があるかは、整列した最後の要素だけで分かります。`Hash` を使うのは、NaN を含む要素の部分だけです。
  - 案 2: 型を変えず、「NaN を含む要素はすべて 1 つとみなす」と仕様と説明に書きます。違うキーの行が消えるので勧めません。
- 採らない案（実装）: 両方が NaN を含むときに `Hash.hash` を比べる関数 `set_cmp` を作り、整列・二分探索・比較のすべてで使います（このチケットの元の手順）。NaN のない `f64` の要素でも、`-O3` の命令数が `isin` で 1.28 倍、`unique`・`intersect1d`・`union1d`・`setdiff1d`・`setxor1d` で 1.51〜1.58 倍になりました。`(i64, f64)` では 1.35〜1.68 倍です。

## 進め方

変えるソースは `std/tensor/07-sorting-and-sets.part` だけです。行番号は、HEAD `f9bf9498` のこのファイルのものです。

1. 集合の関数だけが使う private 関数を、`unique`（194 行）の前に足します。
   - `element_cmp`: `<` を両方の向きに調べるだけの比較。NaN を含まない要素どうしにだけ使います。
   - `elements_of :: ref View<'a> -> (['a] * ['a])`: `total_cmp` で整列し、NaN を含まない違う要素の配列と、NaN を含む違う要素の配列を返します。最後の要素が自分自身と等しければ、2 つ目は空です。等しくなければ、`@inline(never)` の関数が末尾の NaN の部分を分け、`Hash.hash` の値の `HashSet<i64u>` で重複を除きます。
   - `nans_except`: NaN を含む要素のうち、もう一方の配列にないものを返します。空の配列には何もしません。
   - 結果はタプルで返します。レコードで返すと、フィールドを読むときに配列が複製されます。
2. 7 関数を次のように変えます。
   - `unique` と `union1d` は、`elements_of` の 2 つの配列をつなげます。`intersect1d`・`setdiff1d`・`setxor1d` は、NaN を含まない配列どうしを今と同じループと `element_cmp` で突き合わせ、`nans_except` で求めた要素を後ろに付けます。
   - `isin` は、NaN を含まない要素を `<` だけの二分探索で、NaN を含む要素を `HashSet` で探します。
   - `unique_full` は、今の本体を、区切りを判定する関数を受け取る private 関数 `groups` に移します。NaN があるときだけ、`@inline(never)` の関数が、末尾の NaN の位置を `Hash.hash` の値で安定に並べ直してから `groups` を呼びます。
3. `stable_argsort_slice`（3 行）の比較から、位置どうしの比較を消します。`Array.sort_with` は安定な整列なので、結果は変わりません。`argsort` も速くなります。
4. `unique` の説明を直します。NaN を含む要素は最後に並び、その中の順は約束しないこと、NaN だけの数値は今までどおり 1 つになることを書きます。`node scripts/gen-docs.mjs` で `std/Tensor.tz` を作り直します。
5. 「Tensor」の節と、`tsuzuri-docs` の「Tensor」のページ（型の表と「すべての関数は `(Ord<'a>, Copy<'a>) =>` を満たす任意の順序型（整数・浮動小数点数など）で動作します。」の文）を合わせます。

1〜3 を当てたコンパイラでは、再現プログラムが、`-O0`・`-O3`・`--backend fast` と wasm32 の `-O0`・`-O3` で、期待する結果になりました。0・1・NaN の組 9 個からなる長さ 0〜2 の配列 91 個のすべての組（8,281 組）で、`isin` など 5 関数の結果は、線形探索で書いたモデルと一致しました。長さ 0〜4 の配列 7,381 個の `unique` と `unique_full` も一致しました。`suite_numeric` の `tensor` を含むテスト 40 件は成功しました。

NaN のない入力の命令数は、今を 1 とすると次のとおりです（200,000 個の要素、`-O3`、macOS arm64、`/usr/bin/time -l`）。最大メモリ量は変わりません。

| | `i64` | `f64` | `(i64, f64)` |
| --- | --- | --- | --- |
| `unique` | 1.00 | 0.95 | 0.97 |
| `unique_full` | 0.94 | 0.96 | 0.95 |
| `isin` | 1.00〜1.01 | 0.95 | 0.90 |
| `intersect1d`・`union1d`・`setdiff1d`・`setxor1d` | 1.00 | 0.93〜0.96 | 0.95〜0.97 |
| `argsort` | 0.93 | 0.98 | 0.98 |

残る費用は次の 2 つです。

- 浮動小数点数を含む要素の型で集合の関数を使うプログラムは、NaN の経路のコードで 4.6〜5 KB 大きくなります。`Hash` で区別する処理が要るためで、ふだんのループの外に置きます。整数の要素では大きくなりません。
- 要素の 25 % が NaN の `f64` では、`unique_full` の命令数が 1.00〜1.01 倍です。ほかの 6 関数は 0.93〜0.98 倍です。

## 受け入れ条件

- [ ] 再現プログラムが、`unique` で 4 行（最初が `(4, 7.5)`）、`isin` で `[false, false]`、`intersect1d` で空、`union1d`・`setxor1d` で 3 行、`setdiff1d` で 2 行を、`-O0`・`-O3`・`--backend fast` と wasm32 で返す
- [ ] `(1, nan)` を 2 つ含む入力は 1 行にまとまり、`(nan, 1)` と `(nan, 2)` は別の行になる。`unique_full` の `values` を `inverse` で並べると、NaN を含む行も元の入力に戻る
- [ ] `f32`・`f64` の要素では、複数の NaN が最後の 1 つにまとまり、`isin` は NaN を NaN と同じ要素とみなす（今の結果のまま）
- [ ] 今より遅くならない: NaN のない `i64`・`f64`・`(i64, f64)` の要素 200,000 個で、7 関数と `argsort` の命令数（`-O3`、`/usr/bin/time -l` の `instructions retired`）が、修正前の 1.01 倍を超えない
- [ ] `argsort`・`searchsorted`・`sort` の型と結果が変わらず、`cargo nextest run --locked --test suite_numeric tensor_stats::` と `node scripts/gen-docs.mjs --check` が成功する

## 対象外

- `sort`・`argsort`・`searchsorted` が、NaN を含む要素を同順位とみなすこと（整列には正しい）。
- `PriorityQueue`・`Array.sort_by`・`bsearch`・`SmallVec` の比較（GB53）。
