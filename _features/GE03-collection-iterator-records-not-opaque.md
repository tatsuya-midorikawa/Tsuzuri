# GE03: `opaque_record`（`crates/tsuzuri-stdlib/src/lib.rs`）にコレクションの反復子レコード（`HashSet.Iter`・`Map.Iter` など 8 種）がないため、利用者のコードがフィールドを読み書きでき、`HashSet` の内部の `HashMap` を取り出せ、偽の位置を入れると標準ライブラリの中でトラップする

| 項目 | 内容 |
| --- | --- |
| ID | GE03 |
| 分類 | 不具合（型検査の誤受理。標準ライブラリの内部表現がモジュール外から読み書きできる） |
| 優先度 | P3（偽の位置は境界検査で止まり、取り出した参照も借用検査の対象のままなので、メモリ安全性に影響せず、`iter` と `for` だけを使うプログラムの結果も変わらないため） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 関連 | [PR71](../_perfs/_completed/PR71-single-law-stream-fusion-and-state-machine-seq.md)（8 種のレコードを追加した）, [C19](_completed/C19-zero-alloc-value-iterator-protocol.md)（`Iterator` と `Iter` のレコード）, [C06](_completed/C06-map-set.md), [C09](_completed/C09-hash-map.md), [C18](_completed/C18-small-bytes-and-small-vec.md), [C22](_completed/C22-priority-queue-four-ary-heap.md), [C10](_completed/C10-shared-ownership.md)（C06 からの 5 件は、それぞれのコンテナのレコードを `opaque_record` に登録した）, [GC07](GC07-language-reference-contradictions.md)（同じ章の API の表で、`iter` の戻り値の型を直す。どちらを先に直してもよい） |
| 親 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない）。2026-12-24 に、既定案を生成コードが変わらない形へ替え、HEAD `46034af5` の複製に当てて試した（D-76） |
| 承認 | 承認済み（2026-12-24、D-76）: D1。反復子レコード 8 種を、モジュールの外からの構築・参照・代入・分解・更新で `E1022` にし、その規則を仕様に書く。`E1022` の判定だけに使う一覧を新しく作り、コード生成が見る `opaque_record` には足さない |
| 影響 | `HashMap`・`HashSet`・`Map`・`Set`・`PriorityQueue`・`Vec`・`SmallVec`・`Arena` の `iter` が返すレコードを、モジュールの外で構築・フィールド参照・フィールド代入・パターン分解・更新するプログラム。`tests/`・`std/`・`src/`・`benchmarks/`・`examples/`・`docs/`・`tsuzuri-docs` をレコードの名前と `iter` の結果を束縛した変数で検索した範囲では、モジュールの外でこれらの操作をするコードは見つからない |
| 主な影響ファイル | `crates/tsuzuri-stdlib/src/lib.rs`（`sealed_record` を新設）, `src/check.rs`（`CheckedRecord`）, `src/check/checker_expr.rs`（`record_storage`）, `src/guide_std.rs`, `src/stdlib.rs`（単体テスト）, `tests/iteration_protocol.rs`, `tests/guide.rs`, `docs/language/05-control-and-expressions.md`, `docs/stability.md` |
| 再現 | 「現状」を参照 |

## 現状

`CheckedRecord::opaque`（`src/check.rs:3522-3524`）は、std のレコードのうち `opaque_record`（`crates/tsuzuri-stdlib/src/lib.rs:315`）の表に名前があるものだけをオペークと判定します。`record_storage`（`src/check/checker_expr.rs:14779-14818`）は、オペークなレコードの構築（`:12535`）・更新（`:13238`）・フィールド参照（`:13314`。代入の左辺も通る）・パターン（`src/control.rs:1873`）を、宣言したモジュールの外では `E1022`（`opaque_type_representation`）にします。

表には、`HashMap.HashMap`・`HashSet.HashSet`・`Map.Map` などのコンテナと、`Iter` モジュールの反復子 24 種、`Regex.Matches`・`Regex.ByteMatches` があります。PR71 の Phase 4 が各コレクションに追加した次の 8 種はありません。`std/` で `Iterator` のインスタンスを持つレコードは 34 種で、表にないのはこの 8 種だけです。

| レコード | 宣言 | フィールド | `next` が仮定していて、検査しないこと |
| --- | --- | --- | --- |
| `HashMap.Iter` | `std/HashMap.tz:989-992` | `map`, `index` | `index >= 0`（`:997` は上限だけを調べる） |
| `HashSet.Iter` | `std/HashSet.tz:237-239` | `inner: HashMap.Iter<'key, unit>` | 同上（`inner` の `next` を呼ぶ） |
| `Map.Iter` | `std/Map.tz:504-508` | `map`, `chunk`, `offset` | `chunk >= 0` と、`offset` がチャンクの範囲内であること（`:511-523`） |
| `Set.Iter` | `std/Set.tz:525-529` | `set`, `chunk`, `offset` | 同上（`:532-544`） |
| `PriorityQueue.Iter` | `std/PriorityQueue.tz:231-234` | `queue`, `index` | `index >= 0`（`:237-242`） |
| `Vec.Iter` | `std/Vec.tz:13-16` | `values`, `index` | `index >= 0`（`:19-24`） |
| `SmallVec.Iter` | `std/SmallVec.tz:199-202` | `values`, `index` | `index >= 0`（`:205-210`） |
| `Arena.Iter` | `std/Arena.tz:460-463` | `arena`, `index` | `index >= 0`（`:466-471`） |

以下の `tsuzuri` は `target/debug/tsuzuri` です。プログラムは 1 つずつ別のディレクトリに `Main.tz` として置き、そのディレクトリで実行しました。`Debug.print` とトラップの報告は stderr に出て、どのプログラムも stdout は空です。native で実行したホストは macOS（AArch64）だけで、Linux・Windows・x86-64 では実行していません。

### 欠陥 1: `HashSet` の内部の `HashMap` を反復子から取り出せる

`HashSet<'key>` は `HashMap<'key, unit>` を `map` フィールドに持ちます。`s.map` は `E1022` ですが、同じ `HashMap` への参照が `HashSet.Iter` の `inner` と `HashMap.Iter` の `map` をたどると得られます。

```text
let s = HashSet.empty() |> HashSet.insert 7 |> HashSet.insert 9
let hidden = (HashSet.iter (ref s)).inner.map
Debug.print (HashMap.len hidden)
Debug.print (HashMap.has 9 hidden)
```

`tsuzuri run Main.tz -O0` の結果は、終了コード 0 で、stderr は次のとおりです。

```text
2
true
```

期待する結果は、2 行目の `inner` を指す `E1022` です。`docs/language.md:4873`（元は `docs/language/05-control-and-expressions.md:1151`）が、`HashMap` と `HashSet` について次のように定めています。

> 内部データ構造は完全にオペーク（内部表現非公開）であり、レコード構築、フィールドアクセス、パターン分解、およびレコード更新構文によるアクセスはコンパイルエラー `E1022` となり

`tests/hash_map.rs:32` も、`match set with | { map = inner } -> HashMap.len (&inner)` を `E1022` と定めています。反復子を通る経路を検査するテストはありません。

### 文書に規定のない動作: 反復子レコードの構築と書き換え

8 種のレコードは、モジュールの外で構築も書き換えもできます。`next` は位置が `iter` と `next` だけで作られたと仮定しているので、範囲外の位置を入れると標準ライブラリの中の境界検査がトラップします。

```text
let m = Map.empty() |> Map.insert 1 10 |> Map.insert 2 20
let mut it = Map.Iter { map: ref m, chunk: 0, offset: -1 }
match Iterator.next (ref mut it) with
| Maybe.Some (k, v) -> Debug.print $"{deref k} {deref v}"
| Maybe.None -> Debug.print "none"
```

`tsuzuri run Main.tz -O0` の結果は、終了コード 1 で、stderr は次の行で始まります。

```text
trap: index out of bounds at ./Main.tz:3:7
./Main.tz:3:7: error[E2005]: program terminated with signal: 5 (SIGTRAP); integer division, indexing, assert, a contract, or allocation may have trapped
```

登録済みの `Iter.RangeIter` と `Regex.Matches` では、フィールドを読む式がコンパイル時に `E1022` になります。コレクションの反復子をどちらにするかは、文書に書かれていません（「決定が必要な点」を参照）。

### 発生条件

2 つのプログラムの結果は、native の `-O0`・`-O1`・`-O2`・`-O3` と `-O0 --backend fast` で同じでした。`tsuzuri check` は `--target wasm32` と `--target wasm64` でも受理します。同じ操作を `export def` にした wasm32 のモジュールを Node で実行すると、`-O0`・`-O3` とも、欠陥 1 の `HashMap.len` は `2` を返し、`offset` に `-1` を入れた `Map.Iter` の `next` は `unreachable` でトラップしました。

次の変種は、native の `-O0` と `-O3` で実行し、どちらも同じ結果でした。`m`・`s`・`v`・`arena` は要素を持つコンテナ、`q` は要素が 2 つの `PriorityQueue` です。

| 操作 | 結果 |
| --- | --- |
| `Map.Iter { map: ref m, chunk: -1, offset: 0 }`、`Set.Iter { set: ref s, chunk: 0, offset: 1000000 }` の `next` | `trap: index out of bounds` |
| `HashMap.Iter`・`PriorityQueue.Iter`・`Vec.Iter`・`Arena.Iter` を `index: -1` で構築した `next` | `trap: index out of bounds` |
| `SmallVec.Iter { values: ref v, index: -1 }` の `next` | `trap: assertion failed`（`SmallVec.at` の `assert`。`std/SmallVec.tz:195`） |
| `HashMap.iter` の値に `it.index = -1`、`HashSet.iter` の値に `it.inner.index = -1` を代入した後の `next` | `trap: index out of bounds` |
| `PriorityQueue.Iter { queue: ref q, index: 9223372036854775807 }` の `next` | `Maybe.None` |
| `let HashMap.Iter { map, index } = it`、`match Set.iter (ref s) with \| { chunk = c, offset = o } -> ...` | 受理され、フィールドの値を読める |
| `{ it with index: 1 }`（`it` は要素が 2 つの `HashMap.iter` の値）の `next` | 受理され、2 番目の要素を返す |
| `HashSet.Iter { inner: HashMap.iter (ref m) }`（`m` は `HashMap<i64, unit>`） | 受理され、`HashSet` を作らずに `HashSet.Iter` の値になる |
| 対照: `s.map`（`s` は `HashSet`） | `E1022` |
| 対照: `Iter.range 0 5` の値に対する構築・フィールド参照・フィールド代入・パターン（型名あり・なし）・更新 | 6 つとも `E1022`（`the representation of 'Iter.RangeIter' is opaque; use its module API`） |

借用の検査は、フィールドをたどった参照にも働きます。取り出した `HashMap` への参照が生きている間の `HashSet.insert_mut` は `E1014`、短命な `HashMap` への参照を `it.map` に代入する式と、ローカルの `HashMap` を指す `HashMap.Iter` を返す関数は `E1013` です。解放後の読み出しや、境界検査を通らない範囲外の読み出しは見つかっていません。

### 決定事項: `E1022` にする範囲（D1。2026-12-24 承認、D-76）

文書と出力の現状は次のとおりです。

- `docs/language.md:4596` と `docs/stability.md:104` は、8 種のレコードを名前と型引数だけで紹介しています。フィールドにも、オペークかどうかにも触れていません。
- `tsuzuri guide std HashMap` は `record HashMap<'key, 'value> (opaque)` に続けて `record Iter<'key, 'value> {r} { map: ref {r} HashMap<'key, 'value>, index: i64 }` を出力し、利用者にフィールドを見せています。ほかの 7 種も同じです。`guide std Iter` は 24 種すべてを `(opaque)` と出力します。
- ほかの標準の反復子は、オペークだと書かれています。`Regex` の 2 種は `docs/language.md:5280`、`Iter` の 24 種は `tsuzuri-docs` の `docs/stdlib/collections/iter.md:12` です。
- `docs/stability.md:14` は「公開した宣言を削除せず、シグネチャも変えません」と定め、例外を「既知の例外」に書くことにしています。
- PR71 のチケットには、フィールドを公開するという決定も、しないという決定もありません。

**D1**: 8 種をすべて `E1022` にし、仕様に「反復子レコードはオペーク」と書きます。`std/` の `Iterator` レコード 34 種の扱いがそろい、`Map` のチャンク構造のような内部表現を後から変えられます。位置を作れるのが `iter` と `next` だけになるので、`next` に検査を足す必要もありません。今は受理される `it.index`・`it.index = 2`・`{ it with index: 1 }` のような式が `E1022` になるので、`docs/stability.md` の「既知の例外」に書きます。

8 種は `opaque_record` に登録しません。この表はコード生成も使っていて、登録すると、今正しく動くプログラムのコードが悪くなるためです。

| `opaque_record` を使う箇所 | 登録した場合の変化 |
| --- | --- |
| `src/llvm/emitter_expr.rs:1233`（`direct_ssa_leaves`） | 不変の `let it = M.iter ...` が、SSA 値ではなくスタックのスロットに置かれる |
| `src/llvm_layout.rs:750`（`type_niche_inner`） | `Maybe<HashMap.Iter<...>>` のように反復子を入れた共用体が、参照のヌルを `None` に使う形からタグを持つ形になり、大きくなる |
| `src/check.rs:1600`（`is_frozen`）、`src/llvm_facts.rs:544`（`hidden`） | `Vec.Iter` を受け取る関数で、参照の引数から `readonly`・`nocapture` が、ロードとストアから `!alias.scope`・`!noalias` が消える |

採らない案は、起票時の推奨案（8 種を `opaque_record` に登録する）と、`HashSet.Iter` だけを登録し、残りの 7 種のフィールドを公開 API として仕様に書く案です。後者は、以後 7 種のレコードのフィールドを変えられなくなります。

### 形式モデルでの反例

Lean 4 の `Iter` は `HashMap.Iter` を要素数と `index` で表したもの、`next` は `std/HashMap.tz:995-1000` の分岐、`readable` は `opaque_record` にないレコードかどうかです。

```text
theorem cex_forged_iter_reads_out_of_bounds :
    ¬ inv forged ∧ next forged = some (⟨2, 0⟩, -1) ∧ ¬ (0 ≤ (-1 : Int) ∧ (-1 : Int) < 2)
theorem direct_path_closed : readable .hashSet = false
theorem cex_inner_map_reachable :
    readable .hashSetIter = true ∧ field .hashSetIter = some .hashMapIter ∧
    readable .hashMapIter = true ∧ field .hashMapIter = some .hashMap ∧
    field .hashSet = some .hashMap
```

F* では、`RHashSet` から `RHashMap` へは届かず、`RHashSetIter` からは届くことを示します。

```text
let set_field_is_closed () : Lemma (reaches 3 RHashSet RHashMap == false)
let set_iterator_exposes_inner_map () : Lemma (reaches 3 RHashSetIter RHashMap == true)
```

`iter` と `next` だけで作った反復子は `0 <= index <= 要素数` を保ち、`next` が読む要素は配列の範囲内であることを、両方のモデルで証明しました（Lean の `next_preserves_inv`・`next_reads_in_bounds`、F* の `next_sealed_in_bounds`）。モデルはコード生成を扱わず、トラップすることは上の実行結果で確認しています。

## 進め方

1. **`E1022` の判定だけに使う一覧を作る**
   - `crates/tsuzuri-stdlib/src/lib.rs` の `opaque_record`（`:315`）の隣に、`sealed_record(name)` を足します。`opaque_record(name)` が真のときと、`"HashMap.Iter"`・`"HashSet.Iter"`・`"Map.Iter"`・`"Set.Iter"`・`"PriorityQueue.Iter"`・`"Vec.Iter"`・`"SmallVec.Iter"`・`"Arena.Iter"` のときに真を返します。`opaque_record` は変えません。
   - `CheckedRecord`（`src/check.rs:3522`）に、`opaque` と同じ形の `sealed` を足し、`record_storage`（`src/check/checker_expr.rs:14779`）の `record.opaque()` を `record.sealed()` に替えます。
   - `src/guide_std.rs:269` の `opaque_record` も `sealed_record` に替えます。`tsuzuri guide std` の出力からフィールドが消えます。型付きホールの候補（`src/find.rs:586`）は `record_storage` を使うので、変更しなくても消えます。
   - `CheckedRecord::opaque` を使うほかの箇所（`src/llvm*`、`src/check.rs:1600`、`src/const_rules.rs`、`src/const_static.rs`、`src/check.rs:7230`）は変えません。
   - `std/` のソースは変更しません。`record_storage` は宣言したモジュールの中では許すので、各モジュールの `iter` と `next` はそのまま通ります。`std/` で別のモジュールの反復子レコードを使うのは `HashSet.Iter` の `inner: HashMap.Iter<'key, unit>` だけで、`std/HashSet.tz` は `HashMap.Iter` のフィールドに触れません。
2. **回帰テストを追加する**:
   - `tests/iteration_protocol.rs`（`suite_stdlib`）に、8 種のそれぞれについて、レコード式での構築・フィールド参照・フィールド代入・型名ありのパターン・型名なしのパターン・`{ it with ... }` が `E1022`（kind は `opaque_type_representation`）になるテストを足します。`(HashSet.iter (ref s)).inner.map` と `it.inner.index = -1` も入れます。
   - 同じファイルに、「受理し続けるプログラム」を `test "..." = assert (...)` の形にしたテストを足し、既存の `run_native_and_wasm` で値を確かめます。8 種の `for` がヒープを確保しないことは、既存の `pr71_phase4_state_machine_seq_constant_allocs_and_collection_iterators`（`:1248`）が検査しています。
   - `src/stdlib.rs` の単体テストに、`SOURCES` を解析し、クラス名が `Iterator` のインスタンスの先頭の型がすべて `sealed_record` に入っていることを確かめるテストを足します。`std_instances_with_open_dispatch_positions_are_listed`（`:1222`）と同じ走査で書けます。次に反復子を追加したときの登録漏れを、このテストが見つけます。
   - `tests/guide.rs`（`suite_tooling`）に、`guide std HashMap` が `record Iter<'key, 'value> {r} (opaque)` を出力するテストを足します。
3. **生成コードが変わらないことを確かめる**: 変更前後の `--emit llvm` を比べます。試作（HEAD `46034af5` の複製、macOS arm64）では、`tests/fixtures/` と `examples/` の 206 個のプログラムと、不変の `let` に置いた `HashMap.Iter`・`Maybe<HashMap.Iter>`・`Vec.Iter` の引数を持つプログラムの IR が、1 バイトも変わりませんでした。最後のプログラムは、8 種を `opaque_record` に登録すると、`diff` で 507 行の差が出ます。モジュールの外からの構築・参照・代入・分解・更新を、8 種それぞれで試しました（40 個のプログラム）。変更前はすべて受理され、試作ではすべて `E1022` になりました。`iter` を呼ぶだけのプログラムは、8 種とも受理されたままです。
4. **文書を更新する**:
   - `docs/language/05-control-and-expressions.md:874` の「ヒープ確保なしで `for ... in` 走査できます」の文の後に、次の文を足します。`docs/language.md` は `node scripts/gen-docs.mjs` で再生成します。

     ```text
     これらのレコードはオペークで、モジュールの外での構築・フィールド参照・フィールド代入・パターン分解・レコード更新は `E1022` です。型注釈・引数・戻り値・フィールドの型には使えます。
     ```

   - `docs/stability.md` の「既知の例外」に、8 種のレコードのフィールドが `E1022` になることと、書き換え方を足します。先頭の `n` 個を飛ばすコードは `Iter.skip n (M.iter ...)`、番号を使うコードは `Iter.enumerate (M.iter ...)` に書き換えられます。
   - `tsuzuri-docs` では、`docs/stdlib/collections/` の `vec.md`・`map.md`・`set.md`・`hashmap.md`・`hashset.md`・`small-vec.md`・`priority-queue.md`・`seq.md`、`docs/stdlib/memory/arena.md`、`docs/compiler/stability.md` に同じ内容を反映します。

### 受理し続けるプログラム

次のプログラムは今も通り、修正後も同じ結果になる必要があります。レコードの型名を注釈・引数・戻り値・フィールドの型に書く使い方、反復子のコピー、`ref mut` での走査、`Iter` のアダプタ、`Seq.of_iter` を含みます。

```text
record Walk<'key> { r } { inner: HashSet.Iter<'key> { r }, last: i64 }

def pick { r } :: ref { r } HashMap<i64, i64> -> HashMap.Iter<i64, i64> { r } = \m -> HashMap.iter m

def drain :: ref mut HashMap.Iter<i64, i64> -> i64 = \it ->
    let mut total = 0
    for (_k, v) in it do total = total + deref v
    total

let m = HashMap.empty() |> HashMap.insert 1 10 |> HashMap.insert 2 20
let mut a: HashMap.Iter<i64, i64> = pick (ref m)
let mut copy = a
let _first = Iterator.next (ref mut a)
Debug.print $"{drain (ref mut a)} {drain (ref mut copy)}"

let s = HashSet.empty() |> HashSet.insert 7 |> HashSet.insert 9
let mut walk = Walk { inner: HashSet.iter (ref s), last: 0 }
for key in ref mut walk.inner do walk.last = deref key
Debug.print walk.last

let v = Vec.of_array [10, 20, 30]
for (i, x) in Iter.enumerate (Iter.skip 1 (Vec.iter (ref v))) do Debug.print $"{i} {deref x}"
let sorted = Map.empty() |> Map.insert 2 20 |> Map.insert 1 10
Debug.print (Map.iter (ref sorted) |> Iter.map (\(k, x) -> deref k + deref x) |> Iter.fold (\acc x -> acc + x) 0)
let small: SmallVec<i64, 4> = SmallVec.of_array [1, 2, 3]
Debug.print (Seq.of_iter (SmallVec.iter (ref small)) |> Seq.map (\x -> deref x) |> Seq.to_array)
let keys = Set.empty() |> Set.insert 3 |> Set.insert 4
let queue = PriorityQueue.empty() |> PriorityQueue.push 1 10 |> PriorityQueue.push 2 20
let mut arena: Arena<i64> = Arena.empty()
let _handle = Arena.insert 5 (ref mut arena)
let mut sum = 0
for key in Set.iter (ref keys) do sum = sum + deref key
for (_e, p) in PriorityQueue.iter (ref queue) do sum = sum + deref p
for (_h, x) in Arena.iter (ref arena) do sum = sum + deref x
Debug.print sum
```

native の `-O0`・`-O1`・`-O2`・`-O3` と `-O0 --backend fast` で、終了コードは 0、stdout は空、stderr は次のとおりです。同じ値を `assert` で調べる `tsuzuri test` は、native と wasm32 の `-O0`・`-O3` で通りました。

```text
20 30
9
0 20
1 30
33
[1, 2, 3]
42
```

## 受け入れ条件

- [ ] 欠陥 1 のプログラムが、2 行目の `inner` を指す `E1022` になる。
- [ ] `Map.Iter { map: ref m, chunk: 0, offset: -1 }` のプログラムが、2 行目の `E1022` になる。
- [ ] 8 種のそれぞれについて、構築・フィールド参照・フィールド代入・パターン（型名あり・なし）・更新が `E1022` になるテストが `tests/iteration_protocol.rs` にあり、`cargo nextest run --locked --test suite_stdlib iteration_protocol::` が通る。
- [ ] 「受理し続けるプログラム」の stdout・stderr・終了コードが、native の `-O0`・`-O3` で上の結果と同じになる。
- [ ] `std/` の `Iterator` レコードがすべて `sealed_record` にあることを確かめる単体テストがあり、`cargo nextest run --locked --lib stdlib::tests` が通る。`sealed_record` から 1 件を外すと、このテストが失敗する。
- [ ] `tsuzuri guide std` に 8 つのモジュール名を渡した出力が、どれも `Iter` を `(opaque)` と表示する。`cargo nextest run --locked --test suite_tooling guide::` が通る。
- [ ] `cargo nextest run --locked --test suite_stdlib` と `cargo nextest run --locked --test suite_ownership arena::` が通り、`node tests/features.mjs target/debug/tsuzuri <suite>` が `iteration_protocol`・`hash_map`・`map_set`・`map_set_chunks` で通る。
- [ ] 8 種の `for x in M.iter ...`、不変の `let` に置いた反復子、`Maybe<反復子>`、反復子を引数に取る関数を持つプログラムの `--emit llvm` が、変更前後で同じになる。
- [ ] `node scripts/gen-docs.mjs --check` と `node scripts/check-cli-docs.mjs` が通り、`docs/stability.md` の「既知の例外」に 8 種のレコードの項がある。

## 対象外

- `docs/language/05-control-and-expressions.md` の `HashMap.iter`・`HashSet.iter`・`PriorityQueue.iter`・`Arena.iter` の説明で、戻り値の型が `Seq` のままになっている不一致（[GC07](GC07-language-reference-contradictions.md)）。
- `Seq.of_iter` に渡した反復子が `Rc` を持つとき、その列を別の tzroutine へ渡しても拒否されない不具合（[GC79](_completed/GC79-seq-hidden-state-capture-check.md)）。
- ほかのモジュールの `private` な共用体のケース名と同じ名前のアクティブパターンが `E1022` になる不具合（[GB46](_completed/GB46-private-case-hides-own-active-pattern.md)）。
- `Arena` の要素へのブラケット形の書き込みで、キーの評価中にベースへガードが置かれない不具合（[GD88](_completed/GD88-arena-bracket-write-without-base-guard.md)）。
- 修飾名が別のモジュールの `private` 宣言に解決される不具合（[GD83](_completed/GD83-dotted-type-lookup-reaches-private-nested-module.md)）。
- `ByteWriter.SliceWriter`・`Utf8String.StreamStep` など、`Iterator` ではない std の公開レコードのフィールド。
