# GB52: コレクションの 44 関数が、要素・値・優先度に関数や参照を入れると `E1013`・`E1014` で使えない

| 項目 | 内容 |
| --- | --- |
| ID | GB52 |
| 分類 | 不具合（正しいプログラムの拒否。std の本体の書き方） |
| 優先度 | P2（仕様が「任意型」「`Copy` 型」と書く API が、関数や参照の要素で使えない。`tsuzuri check` のエラーになり、所有値を消費する版などの別の関数で書ける） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | GA27・A28・A31・C18・C22・C23・PR45 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（std の関数と要素の型の組み合わせを順に検査して見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜7 の修正は、ソースの複製に当てて試した。リポジトリのテストは、関係するものだけを実行した） |
| 承認 | 不要（公開する型と結果を変えず、仕様が認める要素の型を受理するだけである） |
| 影響 | `PriorityQueue`・`SmallVec`・`Map`・`HashMap`・`HashSet`・`Vec`・`List`・`Array` の 44 関数（「現状」の表）。型検査の後の所有権の検査で拒否されるので、すべてのターゲットと最適化レベルで同じである。`i64` などの要素では起きない |
| 主な影響ファイル | `std/PriorityQueue.tz`, `std/SmallVec.tz`, `std/Map.tz`（`change`）, `std/HashMap.tz`（`get`・`remove`）, `std/Vec.tz`（`remove`）, `std/List.tz`, `std/Array.tz`, `src/polymorph.rs`（`Builtin::VecPushMutStd` を許すモジュール）, `src/ownership/checker_body.rs`（`Array.__sort_with_value` の結果と、比較の関数に渡す要素の借用）, `tests/std_element_types.rs`（新規）, `tests/mutable_slices.rs`, `docs/language/05-control-and-expressions.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`。A〜F は原因の種類）:

```text
// A. `ref mut` 引数の先へ要素を保存する
def queue :: unit -> i64 = \() ->
    let mut events: PriorityQueue<(i64 -> i64), i64> = PriorityQueue.empty()
    PriorityQueue.push_mut (\x -> x + 1) 20 (ref mut events)
    PriorityQueue.len (ref events)

def small :: unit -> i64 = \() ->
    let mut steps: SmallVec<(i64 -> i64), 4> = SmallVec.with_fill (\x -> x)
    SmallVec.push_mut (\x -> x + 1) (ref mut steps)
    SmallVec.len (ref steps)

// B. 読んだ値を持ったまま、コンテナを move する
def change :: unit -> i64 = \() ->
    let handlers: Map<string, (i64 -> i64)> = Map.empty()
    Map.len (ref (Map.change "double" (\_ -> Maybe.Some (\x -> x * 2)) handlers))

// C. 値で受け取ったキーを、結果が参照を含む関数に貸す
def remove :: ref string -> i64 = \tea ->
    let names = HashMap.empty() |> HashMap.insert 1i64 tea |> HashMap.remove 2
    HashMap.len (ref names)

// D. `for` の中で、作りかけの `Vec` を move する
def take :: ref [|i64 -> i64|] -> i64 = \steps -> (List.take 2 steps).length

// E. ローカルの配列を、結果が要素を含む関数に貸す
def unzip :: ref [|((i64 -> i64) * i64)|] -> i64 = \pairs ->
    let (steps, _) = List.unzip pairs
    steps.length

// F. 並べ替えた配列を、元のスライスへ書き戻す
def sort :: ref mut [(i64 -> i64)..] -> unit = \steps -> Array.sort_by_mut (\step -> step 0) steps

def main :: unit -> i32 = \() -> 0
```

- 実際の結果: 7 つの関数がすべて拒否されます。どのエラーも「the standard library function cannot be used with these types here; call it with other types or write the loop at this call」という help を持ち、std の中の位置を注記します。次の表示は、位置・コード・文・注記の std の行だけを抜き出したものです（`change` には、`MoveReborrowedExclusiveReference` の `E1014` も出ます）。

```text
$ tsuzuri check Main.tz
4:5   E1013 assigning borrowed values through references requires explicit lifetimes   (std/PriorityQueue.tz:278)
9:5   E1013 assigning borrowed values through references requires explicit lifetimes   (std/SmallVec.tz:274)
15:18 E1014 access conflicts with a live borrow                                        (std/Map.tz:404)
19:17 E1013 cannot return a reference to a local value                                 (std/HashMap.tz:868)
23:51 E1014 cannot move an exclusive reference while it is reborrowed                  (std/List.tz:193)
27:22 E1013 a borrowed value cannot outlive its pattern or iteration binding           (std/List.tz:1212)
31:58 E1014 access conflicts with a live borrow                                        (std/Array.tz:1999)
```

- 期待する結果と根拠: 7 つの関数がすべて受理されるはずです。
  - `docs/language/05-control-and-expressions.md`「PriorityQueue」は「排他参照版（`push_mut`・`clear_mut` は任意型、`pop_mut`・`pop_push_mut`・`push_pop_mut`・`grow_mut` は現行の `Vec` 組み込み制約により `Copy` 型を対象）」と書き、「SmallBytes / SmallVec」は「`Default` を持たない `Copy` 型には `with_fill` を使用できます。」、「配列・リスト API」は「要素の値を値として読み出すコールバック関数や、新しい所有コレクションへの要素コピーを伴う操作は、要素型に対して `Copy` 制約を要求します。」と書いています。
  - `docs/language/03-types-and-memory.md`「Ownership / Borrowing」は「関数ポインタ値、および共有参照 `ref T` は **Copy** 型です」と書いています。関数と参照は、上の条件を満たします。
  - 同じ型の要素で、所有値を消費する `PriorityQueue.push`・`pop`、`Map.insert`・`remove`、`Array.take`・`unzip`・`partition`・`sort_by` は受理されます。

- 影響を受ける 44 関数: 254 個の小さいプログラムで、関数ごとに 4 種類の要素（`i64`、`i64 -> i64`、`ref i64`、関数のフィールドを持つレコード）を調べました。`i64` はすべて受理され、次の関数は関数か参照の要素で拒否されます。

| 種類 | 関数 |
| --- | --- |
| A（11） | `PriorityQueue.push_mut`・`pop_mut`・`pop_push_mut`・`push_pop_mut`・`grow_mut`、`SmallVec.push_mut`・`push`・`extend_slice`・`set_mut`・`set`・`to_array` |
| B（1） | `Map.change` |
| C（4） | `HashMap.get`・`remove`、`HashSet.remove`、`Vec.remove`（値・キー・要素が参照を含むときだけ。関数の値は受理される） |
| D（7） | `List.take`・`truncate`・`split_at`・`take_while`・`partition`・`partition_with`・`map_fold` |
| E（17） | `List.unzip`・`unzip3`、`group_by`・`random_sample`・`random_sample_by`・`random_sample_with`・`random_choice`・`random_choices`（この 6 つは `Array` と `List` の両方）、`List.random_shuffle`・`random_shuffle_with`・`random_choices_with` |
| F（4） | `Array.sort_by_mut`・`sort_with_mut`、`Vec.sort_with`・`sort_range_with` |

- 原因（行番号は HEAD `53d32133` のもの）: 所有権の検査は、std の関数を要素の型ごとに具体化した本体で検査します（GA27）。関数と参照は借用を持つ値なので、次の書き方が規則に触れます。
  - A: `ref mut` 引数の先への保存は、引数の型が保存先のリージョンに名前を付けていないと拒否されます（`src/ownership/checker_body.rs` 2680 行の `store_through`）。保存する場所は `std/PriorityQueue.tz` の 103・109・278・528 行と、`std/SmallVec.tz` の 274・277・283・319・325・376 行です。`Array.write` と `Vec.__push_mut` は、保存した借用が呼び出し元へ伝わる組み込み関数（A31）なので、拒否されません。`SmallVec.to_array`（252 行）は、ローカルの配列を結果に貸しています。
  - B: `value_at`（`std/Map.tz` 365 行）の結果の型 `'value` は、引数のリージョン `r` を含みません。そのため結果は `ref map` の借用を持ち、404 行で `map` を move できません。364 行のコメントは、借用が終わると書いていて、誤りです。
  - C・E: 「名前付きリージョンのない関数の呼び出しの結果は、型が参照を含むとき」「すべての入力引数の借用を持ちます」（`docs/language/03-types-and-memory.md`「関数の結果が持つ借用」。実装は `checker_body.rs` 10240 行）。`HashMap.remove` は `remove_ref (ref key) map` と書いてあり、結果が、戻るときに消える `key` の借用を持ちます。`List.unzip` の `Array.to_list (ref left)` も同じ形です。
  - D: `for` は、走査するコレクションの借用をループの間保持します（`src/ownership_control.rs` 1020 行）。ループの中の `taken = Vec.push_owned value taken`（`std/List.tz` 193・496・942・943・958・959 行）は、前の周の要素の借用を持つ `taken` を move するので、`moved_while_reborrowed`（`checker_body.rs` 1515 行）が拒否します。この検査は、親の借用が共有か排他かを区別しません。
  - F: `std/Array.tz` の 1985・1998 行の `sorted` は `values` の借用を持つので、次の行の `overwrite values (ref sorted)` が `values` へ書けません。

- 見つけ方: `Array`・`List`・`Vec`・`Iter`・`Seq` の 371 関数を 4 種類の要素の型で具体化した 1,531 個のプログラムと、ほかのモジュールの関数の表を、`tsuzuri check` で調べました。モデルは使っていません。

## 進め方

公開する型は変えません。1〜7 を当てたコンパイラで、44 関数が 3 種類の要素のすべてで受理され、`-O0`・`-O3`・`--backend fast` と wasm32 の `-O0`・`-O3` で同じ正しい値を返し（OS の乱数を使う関数は native だけ）、AddressSanitizer のエラーもないことを確かめました。乱数の関数が選ぶ位置は、`i64` の要素の今の結果と同じです。寿命の短い借用を保存したり返したりする 30 個のプログラムは、すべて `E1013` のままです。8 のとおりに期待値を変えた `suite_ownership` は 487 件がすべて成功し、`suite_stdlib` の関係する 10 群（124 件）で失敗したのは、同じ複製に当てた GB53 の D1 が変える 5 件だけでした。

1. D: `Vec.push_owned value taken` を `Vec.push_mut value (ref mut taken)` に替えます。
2. E: `List` では、`Array.to_list (ref left)` の代わりに、配列を一時値として渡す private 関数 `list_of items = Array.to_list (Vec.to_array (Vec.of_array items))` を使います。`of_vec (Vec.of_array left)`（`std/List.tz` 42 行）でも受理されますが、`i64` の組 1,000,000 個の `List.unzip` が 4.4 ms から 6.9 ms に延びます（`list_of` は 4.4 ms）。`Array.group_by` は、`group_values` の本体を呼び出しの位置に直接書きます。`random_sample` 系は、`sub 0 count pool` の代わりに `Vec.to_array (Vec.truncate count (Vec.of_array pool))` を使います。`random_choice` と `random_choices` 系は、先に位置だけを引き、元の配列を最後に読みます。`List` の乱数の関数は、ローカルのリストを貸す代わりに、リストを消費して配列にする private 関数を使います。
3. C: `(ref key)` で位置を先に求め、位置から結果を作ります。`HashMap.get` は `find` の後に `map.entries[index].value` を読み、`HashMap.remove` は `remove_ref` と共有する private 関数でスロットと位置を求めてから `remove_at_slot_owned slot index map` を呼びます。`Vec.remove` は、`index_ofr` で位置を求めてから `remove_at` を呼びます。
4. B: `change` の中で `map.head[offset].value` か `map.rest[chunk - 1][offset].value` を直接読み、`value_at` の誤ったコメントを直します。
5. A の `PriorityQueue`: `view[hole] = moved` を `Array.write hole moved view` に、`view[hole] = view[best]` を、`view[best]` を束縛してからの `Array.write` に替えます。278 行は `Vec.__push_mut entry (ref mut queue.items)`、528 行は `Vec.truncate_mut` と `Vec.grow_mut` にします（`grown_capacity` は使わなくなるので消します）。`current < capacity` の条件は残します。
6. A の `SmallVec`: 固定長の部分は `Array.write index item (ref mut values.inline[0..])`、ヒープの部分は `Vec.__push_mut`・`Vec.grow_mut`・`Vec.extend_slice` で直接書きます。`to_array` は `Vec` に集めてから `Vec.to_array` で返します。5 と 6 のために、`src/polymorph.rs` 3019 行の `"Vec" | "HashMap" | "Arena" | "Iter"` に `"PriorityQueue"` と `"SmallVec"` を足します。
7. F: `sort_by_mut` は、位置の配列 `[i64]` を整列し（`key_order`）、その順に要素を `Vec` へ 1 つずつ集めてから、`Array.write` で書き戻します。要素を 1 つずつ読むと、集めた配列は `values` の借用を持ちません。`Array.swap_in` で巡回ごとに入れ替える形でも受理されますが、100,000 個の `i64` の `sort_by_mut` が 2.1 ms から 3.0 ms に延びます。並べ替えの部分だけを比べると、集める形は 0.16 ms、入れ替える形は 1.0 ms でした（この比較は、同じ形をユーザーのコードに書いて測りました）。
   `sort_with_mut` は、`f32`・`f64` の NaN を最後に置く規則（「配列・リスト API」）が `Array.__sort_with_value` の要素の型で決まるので、この組み込み関数を直接呼び（`sort_with` を通すと 10240 行の規則に触れます）、所有権の検査を 2 か所で直します。どちらも、要素はコピーなので、スライスそのものの借用ではなく、`pop_contents_value`（`checker_body.rs` 4462 行）が返す中身の借用だけを渡します。
   - `eval_call`（`VecPopUnchecked` の分岐の隣、10217 行）: 組み込み関数 `ArraySortWith` の結果は、引数 0（比較）の借用を持たず、引数 1（配列）の中身の借用だけを持ちます。
   - `builtin_stores`（6925 行）: `ArraySortWith` が比較の関数に渡す値も、配列の中身の借用だけにします。これを直さないと、参照の要素は受理されても、関数の要素を呼び出す比較 `\x y -> x () - y ()` が、「writes there afterwards」と書いた別の `E1013` で拒否されます。
8. `tests/std_element_types.rs`（新規）に、44 関数を関数の要素と参照の要素で検査する表を書き、`tests/suite_stdlib.rs` に登録します。`tests/mutable_slices.rs` の `writes_that_main_rejects_keep_their_diagnostics` は、7 の 2 関数の拒否を固定しているので、受理するテストに変えます。`tests/priority_queue.rs` 80 行の、寿命の短い借用を `push_mut` で保存する例は、`E1013` のまま残します。`std/PriorityQueue.tz` 6〜9 行の「until `Vec` gains in-place pop/reserve primitives (C23)」という古いコメントも直します。

## 受け入れ条件

- [ ] 再現プログラムを `tsuzuri check` が受理し、7 つの関数を `main` から呼ぶと、`-O0`・`-O3`・`--backend fast` と wasm32 で同じ正しい値を返す
- [ ] 表の 44 関数が、`i64 -> i64`、`ref i64`、関数のフィールドを持つレコードの要素（C の `HashSet.remove` と `Vec.remove` は、参照のフィールドと手書きの `Eq`・`Hash` を持つレコード）で受理される
- [ ] 関数の要素を呼び出す比較とキーが受理される: `[\() -> 2, \() -> 1]` に対する `Array.sort_with_mut (\x y -> x () - y ())` と `Array.sort_by_mut (\x -> x ())`、文字列を捕捉した関数の配列でも同じ
- [ ] 比較の関数が、受け取った要素（ローカルの文字列の参照を捕捉した関数）を、外の `Mutex` の中の配列へ保存するプログラムは、拒否されたままである
- [ ] 寿命の短い借用を `PriorityQueue.push_mut`・`SmallVec.push_mut` で保存するプログラムは `E1013`、要素を借用したままコンテナを変えるプログラムは `E1014` のまま拒否される
- [ ] `i64`・`string`・`f64` の要素の結果が変わらない。`cargo nextest run --locked --test suite_stdlib` の `priority_queue::`・`small_vec::`・`hash_map::`・`map_set::`・`list_fsharp::`・`array_fsharp::`・`vec_dotnet::` と、`--test suite_ownership mutable_slices::` が成功する
- [ ] `PriorityQueue.pop_mut`・`push_mut` と `SmallVec.push_mut` が、容量の足りるときに割り当てをしない（`Alloc.since` で 0 バイト）
- [ ] 1,000,000 個の `i64` の組の `List.unzip` と、100,000 個の `i64` の `Array.sort_by_mut` の時間が、同じマシンで測った今の版より 10% を超えて長くならない

## 対象外

- 「すべての入力引数の借用を持ちます」という規則そのものの変更（仕様の文であり、ユーザーの関数にも効く）。
- `moved_while_reborrowed` が共有の借用と排他の借用を区別しないこと（GB14）。先にそちらを直すと、D の 7 関数は書き換えなしで受理される【推定】。`SmallVec.with_fill a` の後に同じ参照 `a` を `push_mut` し、その `SmallVec` を値として渡すプログラムも、こちらを直すまで `E1014` になる（ユーザーが書いた同じ形のレコードも、今のコンパイラで拒否される）。
- `sort_by_mut` などの NaN のキーの順（GB53。`std/Array.tz` の同じ場所を変えるので、片方をマージしてからもう片方を始める）。
- 開発用のビルドの `check_copy_inventory`（`src/llvm.rs` 5547 行）が、関数の要素のリスト 2 つをタプルで受けてラムダに渡すプログラムを `tsuzuri build` すると止まること。今の std だけを使う `let (even, odd) = (List.filter …, List.filter …)` でも起きる別の不具合で、リリース版は正しく動く。8 の表のテストは、結果の長さを読む形にすれば触れない。
- std のラムダの中で起きたエラー（`Array.group_by` など）が、利用者のファイルの位置を示さないこと。
