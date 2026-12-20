# GA27: 借用を持つ反復子（`Iter.slice` など）にアダプタを重ねると、std の行で `E1014`・`E1013` になる（`Iter.filter` は `Iter.count` でも通らない。region の契約の結果が、参照の仮引数越しでは排他の再借用のままになる）

| 項目 | 内容 |
| --- | --- |
| ID | GA27 |
| 分類 | 不具合（std の `Iter` と所有権検査。受理されるべきプログラムを拒否する。健全性の穴は見つかっていない） |
| 優先度 | P1（`Iter.filter`・`Iter.filter_map` が、スライス・行・区切りの反復子に対して `Iter.count` でも通らない。アダプタを重ねた反復子では、要素を保持する消費関数（`last`・`find`・`nth`・`to_vec`・`to_array`）がすべて通らない。エラーの位置が `std/Iter.tz` なので、利用者は自分のプログラムを直せない。`docs/language/05-control-and-expressions.md:902` が述べる借用の分離が、アダプタ越しでは成り立たない。[PR71](../../_perfs/_completed/PR71-single-law-stream-fusion-and-state-machine-seq.md) が前提にする。回避: `Iter.map (\r -> deref r)` で値にしてから `Iter.filter` を重ねる、または `Iter.filter_map` で値を返す） |
| 規模 | M〜L（Phase 1 は S: `std/Iter.tz` の 2 つのメソッドとテスト。Phase 2 は M: 所有権検査の 1 経路と、独立した健全性レビュー。Phase 3 は S: `std/Iter.tz` の 1 行と許可の一覧の 1 語。Phase 4 は M: 所有権検査の診断の後処理） |
| 依存 | [PW04](../../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md) |
| 後続 | [PR71](../../_perfs/_completed/PR71-single-law-stream-fusion-and-state-machine-seq.md)（Phase 1 と Phase 2 が要る。Phase 3 と Phase 4 は要らない）, [GA35](GA35-class-method-call-result-holds-all-argument-borrows-before-specialization.md), [PW08](../../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md) |
| 関連 | [C19](C19-zero-alloc-value-iterator-protocol.md)（`std/Iter.tz` と `Iterator`。単一 region の反復子の `next` に契約 `{ a r }` を付けた）, [A09](A09-named-lifetimes.md)・[A12](A12-multiple-regions.md)・[A13](A13-exclusive-borrow-fields.md)・[A46](A46-union-named-regions.md)（名前付き region と、排他参照の先の region）, [A28](A28-function-results-retain-ref-arguments.md)・[A31](A31-in-place-writes-keep-stored-borrows.md)（関数の結果が持つ借用と、書き込みの事実）, [A37](A37-index-base-place-borrow.md)・[C23](C23-vec-and-hashmap-in-place-mutation-apis.md)（事実 `returns_contents` と `pop_contents_value`。この修正の手本）, [G99](G99-generic-call-result-as-ref-argument-fails-with-e1003.md)（同じ種類の検査の不具合）, [PX08](../../_perfs/_completed/PX08-paired-style-benchmarks-and-special-case-ledger-test.md)（ベンチマークが `Iter.slice` への `Iter.filter` を避けた）, [PW07](../../_perfs/_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md)（`PR71` の親） |
| 親 | [PW08](../../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md)（Wave 8。トレイン 2 のレーン D。PR の前に Phase 2 の健全性のレビューを受ける） |
| 状態 | done |
| 起票 | 2026-12-17（関数型と手続型の書き方の対を測る調査の中で見つけた既存の問題。HEAD `83f62df9`） |
| 承認 | 不要（Phase 1・3・4。受理されるべきプログラムを受理し、診断の位置を直す）。Phase 2 も不要とする（D5。文書が既に述べている規則に実装を合わせる。受理するプログラムが増えるので、PR の前に独立した健全性レビューを必ず行う）。インスタンスの head に region を書く構文は採らない（D4。採るなら要承認の別チケット） |
| 影響 | `std/Iter.tz` のアダプタ 9 つ（`take`・`skip`・`step_by`・`enumerate`・`map`・`filter`・`filter_map`・`chain`・`zip`）と `Iter.next`・`Iter.collect_into` を、region の契約を持つ反復子（`Iter.slice`・`Iter.lines_bytes`・`Iter.lines_utf8`・`Iter.split_byte`・`Iter.split_bytes`・`Iter.split_utf8`、利用者の単一 region の反復子）で使うプログラム。総称関数が `ref mut` の仮引数越しに `Iterator.next` を呼ぶ利用者のコードも同じ。拒否されるだけで、実行時の動作と生成コードは変わらない |
| 手本にする既存実装 | Phase 1: `Iter.find`（`std/Iter.tz:768-774`。`result = Maybe.Some item` の直後に `break` する）。Phase 2: `pop_contents_value`（`src/ownership/checker_body.rs:4436-4481`）と、それを呼ぶ C23 の分岐（`:10170-10180`、`:10290-10293`）。Phase 3: `HashMap.insert_mut`（`std/HashMap.tz:465-477`。`Vec.__push_mut` で `ref mut` の先へ格納する）と、モジュールの許可の一覧（`src/polymorph.rs:2849-2851`。`Iter` を含む例）。Phase 4: `default_parameter_hint`（`src/ownership.rs:1117-1159`。関数ごとに診断へ手を入れる後処理）。テストの形: `tests/borrowed_records.rs:2382-2510`（受理と拒否のコード）、`tests/iteration_protocol.rs:125-431`（native・WASM の `-O0`・`-O3` での実行） |
| 主な影響ファイル | `std/Iter.tz`, `src/ownership/checker_body.rs`, `src/ownership/call_facts.rs`, `src/ownership.rs`, `src/polymorph.rs`, `tests/iteration_protocol.rs`, `tests/borrowed_records.rs`, `tests/diagnostics.rs`, `docs/language/03-types-and-memory.md`, `docs/language/05-control-and-expressions.md`, `docs/language/07-diagnostics.md`, `docs/architecture/04-ownership-and-lowering.md`, `Tsuzuri-Reference` の `docs/stdlib/collections/iter.md`, `docs/expressions/loops.md` |
| 再現 | 「現状」の「再現」を参照 |

Wave の外のチケットで、親はありません。Wave 7 の [PR71](../../_perfs/_completed/PR71-single-law-stream-fusion-and-state-machine-seq.md) は、std のコレクションの関数を `Iter.slice` へのアダプタで組み立てるので、このチケットの Phase 1 と Phase 2 を前提にします。Phase はこの順に、1 つずつ別の PR で着地できます。

## 実装者向け早見

- 直す所は 4 つで、Phase に 1 つずつ対応します。
  1. `Filter.next` と `FilterMap.next` の本体（`std/Iter.tz:442-470`）。見つけた要素を持ったままループの先頭へ戻る書き方を、`break` で抜ける書き方に替えます。
  2. 所有権検査。region の契約 `{ a r }` を持つ `next` を、参照の仮引数越しの反復子（アダプタの `self.inner`）で呼んだ結果を、排他の再借用ではなく「参照先が持つ借用」として扱います。
  3. `Iter.collect_into`（`std/Iter.tz:815-816`）。借用を持つ要素を `ref mut` の仮引数の先へ格納できるようにします。
  4. 診断の位置。std の総称関数を特定の型で使えないときのエラーを、利用者の呼び出しの位置に出します。
- **最初に読む**: `std/Iter.tz:26-29`・`:116-124`・`:166-173`・`:442-470`・`:768-827`、`src/polymorph.rs:1954-2110`（`type_supports_target_region` と `iterator_instance_function`）、`src/ownership/checker_body.rs:1414-1455`（`argument_regions`）・`:2733-2786`（`target_loans`・`input_slot_loans`）・`:4436-4481`（`pop_contents_value`）・`:10102-10182`（呼び出しの結果の loan を決める `match`）、`src/ownership/call_facts.rs:3197-3460`（`check_facts`）。
- 文書は、`docs/language/03-types-and-memory.md` の「名前付き Region」と「関数の結果が持つ借用」、`docs/language/05-control-and-expressions.md` の「値型 Iterator と Iter モジュール（C19）」を読みます。
- インスタンスの head や `class` の宣言に region を書く構文は足しません（D4）。
- 着手する Phase は人の指示に従います。指示がなければ Phase 1 だけです。

## 現状

### 再現

確認した環境: 2026-12-17、macOS（Darwin arm64）、`target/release/tsuzuri`（`tsuzuri 2026.12.14+stable.1`、`main` の `83f62df9`）。どれも `Main.tz` だけのディレクトリに置き、`tsuzuri check <dir> --no-kg` で確かめました。

再現 1（`Iter.filter` は、要素を保持しない `Iter.count` でも通らない）:

```text
let xs = [1, 2, 3, 4]
Iter.count (Iter.filter (\_v -> true) (Iter.slice (ref xs)))
```

```text
std/Iter.tz:447:33: error[E1014]: access conflicts with a live borrow; use the reference or end its last use before moving, replacing, or borrowing exclusively
  447 |             match Iterator.next (ref mut self.inner) with
    |                                 ^
  help: end the borrow before this access: stop using 'found' first, or move this access after its last use
```

`for x in Iter.filter p (Iter.slice (ref xs)) do …` も同じ位置で同じエラーになります。

再現 2（ほかのアダプタは、要素を保持する消費関数と組み合わせると通らない）:

```text
let xs = [1, 2, 3, 4]
match Iter.last (Iter.take 3 (Iter.slice (ref xs))) with
| Maybe.Some v -> deref v
| Maybe.None -> 0
```

```text
std/Iter.tz:805:5: error[E1014]: access conflicts with a live borrow; use the reference or end its last use before moving, replacing, or borrowing exclusively
  805 |     for item in iter do result = Maybe.Some item
    |     ^
  help: end the borrow before this access: stop using 'result' first, or move this access after its last use
```

再現 3（利用者のコードで、2 つの要素を同時に使う）:

```text
let xs = [1, 2, 3, 4]
let mut it = Iter.slice (ref xs)
let a = Iter.next (ref mut it)
let b = Iter.next (ref mut it)
match (a, b) with
| (Maybe.Some x, Maybe.Some y) -> deref x + deref y
| _ -> 0
```

```text
Main.tz:4:19: error[E1014]: access conflicts with a live borrow; use the reference or end its last use before moving, replacing, or borrowing exclusively
  4 | let b = Iter.next (ref mut it)
    |                   ^
  note: value mutably borrowed here
    --> Main.tz:3:19
```

### 影響の範囲

`S` は region の契約を持つ反復子（`Iter.slice (ref xs)` など。「原因」）、`xs` は `[1, 2, 3, 4]` です。結果は起票時に確かめたものです。

| プログラムの形 | 結果 | エラーの位置 | 直す Phase |
| --- | --- | --- | --- |
| `Iter.count (Iter.filter p S)`、`for x in Iter.filter p S do …`、`Iter.fold f 0 (Iter.filter p S)` | `E1014` | `std/Iter.tz:447:33` | 1 |
| `Iter.count (Iter.filter_map f S)`（`f` が参照を返す） | `E1014` | `std/Iter.tz:461:33` | 1 |
| `Iter.last (A S)`（`A` は `take`・`skip`・`step_by`・`chain`・`enumerate`・参照を返す `map`、`let` に束縛した `zip`） | `E1014` | `std/Iter.tz:805:5` | 2 |
| `Iter.find p (Iter.take n S)` | `E1013` | `std/Iter.tz:770:5` | 2 |
| `Iter.nth i (Iter.take n S)` | `E1013` | `std/Iter.tz:788:9` | 2 |
| `Iter.to_vec (A S)`・`Iter.to_array (A S)`（`A` は `take`・`enumerate`・参照を返す `map`） | `E1014` | `std/Iter.tz:826:5` | 2 |
| `Iter.fold`（累積値が参照）を `Iter.take n S` に | `E1014` | `std/Iter.tz:725:5` | 2 |
| `Iter.last (Iter.filter p S)`・`Iter.last (Iter.filter_map f S)` | `E1014` | `std/Iter.tz:447:33`・`:461:33` | 1 と 2 |
| `Iter.next (ref mut it)` を 2 回呼び、2 つの要素を同時に使う（再現 3） | `E1014` | 利用者のコード | 2 |
| 総称関数が `ref mut Wrap<'it>` の仮引数の `w.inner` で `Iterator.next` を 2 回呼ぶ | `E1014` | 利用者の総称関数 | 2 |
| `Iter.collect_into it (ref mut out)`（要素が参照。反復子の種類によらない） | `E1013` | `std/Iter.tz:816:25` | 3 |

`S` として確かめたのは、`Iter.slice`・`Iter.lines_bytes`・`Iter.lines_utf8`・`Iter.split_byte`・`Iter.split_bytes`・`Iter.split_utf8` です（`Iter.filter` と `Iter.count` の組み合わせ。どれも `std/Iter.tz:447:33`）。

通る形（起票時に確かめたもの）:

- アダプタなしの `S` に、`last`・`find`・`to_vec`・参照を累積値に持つ `fold` を使う形。
- アダプタ 1 つ（`take`・`skip`・`step_by`）に、要素を保持しない `fold`・`any`・`all`・`each` を使う形。`chain`・`enumerate`・`map` を重ねた `Iter.count`。
- 値にしてから絞る形: `Iter.filter p (Iter.map (\r -> deref r) S)`、値を返す `Iter.filter_map`。
- 契約を持たず、格納した参照を返す反復子を元にした形: `Iter.repeat_n 3 (ref x)`・`Iter.once (ref x)` に、`filter`・`take`・`skip`・`step_by`・`chain`・`enumerate`・`map`・`filter_map`・`zip` を重ね、`last`・`find`・`nth`・`to_vec`・参照を累積値に持つ `fold` を使う形は、すべて受理されます。`Iter.next` を 2 回呼ぶ形も受理されます。この違いが原因を示します。

### 健全性の確認

拒否が広すぎる側の不具合で、借用を取りこぼす穴は見つかりませんでした。次の形が、起票時にどれも拒否されることを確かめました。

- 自分の記憶域を貸す反復子（lending。`record Lending { buf: [i64; 2], count: i64 }` と、ヒープの配列を持つ `record Own<'a> { items: ['a], index: i64 }`。`next` が `ref self.buf[0]`・`ref self.items[i]` を返す）に、`Iter.last`・`Iter.to_vec`・`Iter.to_array`・参照を累積値に持つ `Iter.fold`（`E1014`）、`Iter.find`・`Iter.nth`（`E1013`）を使う形。`Iter.take`・`Iter.map`・`Iter.chain`・`Iter.enumerate` を挟んでも拒否です。
- 同じ反復子で、総称関数（要素型が型変数）が 2 つの要素を同時に持つ形（`E1014`）、要素を関数の外へ返す形（`E1013`）、要素が生きている間に反復子を置き換える形（`E1014`）。
- region を持つレコードの反復子が、自分の記憶域の参照を返す形（`record Mixed { r } { src: ref { r } [i64], buf: [i64; 2], count: i64 }` の `next` が `ref self.buf[0]` を返す）。インスタンスの本体で `E1013`（`returned borrow does not match the declared result region`）になります。
- 契約を持たない反復子を元にしたアダプタの結果を、元の値より長く使う形（`{ let x = 5; Iter.last (Iter.take 2 (Iter.repeat_n 3 (ref x))) }` は `E1013`、結果が生きている間の `x = 6` は `E1014`）。

`Iter.last`・`Iter.find`・`Iter.nth` が `Iter.slice` を直接受けて通るのは、正しい受理です。要素は反復子ではなくスライスを借用し、lending の反復子では同じ関数が拒否されます。

### 未確認の点

- Phase 2 の変更は、実装して確かめていません（起票時に `cargo build` をしていない）。設計は、コードの読み取りと、同じ表現を使う既存の経路（上の `Iter.repeat_n` の形）が受理されることから決めました。
- Phase 3 の `Vec.__push_mut` は std の外から呼べないので、`Iter.collect_into` では確かめていません。同じ形の `HashMap.insert_mut` が、参照の値を受理し、格納先が借用を持つこと（値の書き換えは `E1014`、スコープの外への持ち出しは `E1013`）だけを確かめました。
- Linux・Windows・WASM では再現を確かめていません。エラーは型検査の後の所有権検査で出るので、ターゲットによらない見込みです。

## 原因

### 所有権検査は 2 回走り、特殊化した本文が受理を決める

- 所有権検査は、型検査の直後に総称のままの本文（抽象本文）で 1 回（`src/check.rs:9549-9555`。Copy 制約の推論を兼ねる）、特殊化と closure の変換の後に、具体的な型の本文で 1 回走ります（`src/check.rs:9652-9667`、`:9695`）。
- 抽象本文では、型変数の値は借用を持たないものとして扱います。`Filter.next` の `found: Maybe<'a>` は借用を持たないので、std の検査は通ります。
- `Filter<SliceIter<i64>, ref i64>` の `next` は、特殊化した 1 つの関数として検査され、そこで `found` が借用を持ちます。要素型が `i64` のときに何も起きないのは、`found` が借用を持たないためです。エラーの位置は、特殊化した本文の元の位置（std の行）になります。

### 原因 1: region の契約の結果が、参照の仮引数越しでは再借用のままになる（Phase 1・2）

- C19 は、共有借用のフィールドを持つ単一 region の反復子の `next` に、契約 `{ a r }`（`ref mut { a } Self { r } -> Maybe<Item { r }>`）を自動で付けます（`iterator_instance_function`、`src/polymorph.rs:1994-2110`。条件は `type_supports_target_region`、`:1954-1964`）。`SliceIter`・`ByteLines`・`ByteSplitByte`・`ByteSplit`・`Utf8Split` がこれに当たります。インスタンスの head（`std/Iter.tz:166`）に region を書かなくても、要素はスライスの region `r` に属します。
- 呼び出し側は、契約の結果の region の loan を、`argument_regions` → `input_slot_loans` → `target_loans` で求めます（`src/ownership/checker_body.rs:10102-10112`、`:1414-1455`、`:2758-2786`、`:2733-2753`）。`target_loans` は、実引数の参照が指す場所で 3 つに分かれます。
  1. 本文の局所値を指す: 局所値が持つ loan（元のスライスの借用）を返します。`Iter.last` などの `for item in iter` は、反復子を局所値 `$iterator_owner` に置く（`src/control.rs:792-901`）ので、これに当たります。
  2. 参照先の region を名前で書いた仮引数（`ref mut { a } T { r }`）越し: その仮引数の参照先の loan を返します。
  3. それ以外の仮引数越し: 実引数の loan そのもの、つまり排他の再借用を返します（`:2748-2750`）。
- アダプタの `next` の中の `Iterator.next (ref mut self.inner)` は 3 に当たります。`self` は `ref mut Filter<'it, 'a>` の仮引数で、アダプタのレコードは region を宣言できません（型変数のフィールドだけのレコードに region を書くと `E1013` の `unused region`、`src/regions.rs:409-421`。型変数に region を付けると `E1013` の `a named region requires a reference or an aggregate carrying borrows`、`:123`）。そのため、得た要素は `self.inner` の排他の再借用を持ちます。
- その結果が 2 つあります。
  - **アダプタの本体**（Phase 1）: `Filter.next`（`std/Iter.tz:442-454`）は、見つけた要素を `found` に入れ、`searching = false` にしてループの条件へ戻ります。検査は `searching` の値を追わないので、`found` が生きたままループの先頭の `ref mut self.inner` に届き、`E1014` になります。`FilterMap.next`（`:456-470`）は、`transform` の結果が参照を持つとき同じです。`Iter.find`（`:768-774`）は、代入の直後に `break` するので、同じ形でも通ります。
  - **呼び出し側**（Phase 2）: アダプタの `next` は契約を持たず、「参照先の中身だけを返す」事実（`returns_contents`、A37・C23）も立たないので、結果はすべての引数の借用を持ちます（`src/ownership/checker_body.rs:10181`。`docs/language/03-types-and-memory.md:434` の規則）。アダプタの要素は、アダプタ自身（`$iterator_owner`）の排他借用を持ち、lending の要素と同じ扱いになります。要素を次のステップへ持ち越す `last`・`to_vec`・`fold` は `E1014`、局所値の借用を返す `find`・`nth` は `E1013` です。`Iter.next`（`std/Iter.tz:641`。`ref mut 'it` の仮引数をそのまま `Iterator.next` へ渡す）も同じ理由で、再現 3 になります。
- 契約を持たない反復子では起きません。`Iter.repeat_n 3 (ref x)` の `next` は格納した参照を読んで返すので、事実 `returns_contents` が立ち、呼び出し側は `pop_contents_value`（`src/ownership/checker_body.rs:4436-4481`）で loan を求めます。この関数は、参照が region を書いていない仮引数越しのとき、仮引数の根の loan に「参照先の中身」の印（`Value::through`）を付けて返します（`:4454-4477`）。アダプタの `next` も同じ事実を持つので、消費関数まで借用の分離が伝わります。契約の経路（`target_loans`）だけが、C23 の経路（`pop_contents_value`）より狭いことが原因です。

### 原因 2: `Iter.collect_into` が、借用を持つ値を region のない `ref mut` の先へ格納する（Phase 3）

- `Iter.collect_into`（`std/Iter.tz:815-816`）は、`Vec.push_mut item output` で、仮引数 `output: ref mut Vec<'a>` の先へ格納します。公開の `Vec.push_mut` は、要素が借用を持つとき region の書き込みの契約を持ち（`src/closures.rs:1188-1204`）、受け取った参照の先への格納には名前付き region を求めます（`store_through`、`src/ownership/checker_body.rs:2659-2707`）。型変数の要素には region を書けないので、要素が参照のとき必ず `E1013` です。
- std の `HashMap.insert_mut` は、同じ形を `Vec.__push_mut`（`Builtin::VecPushMutStd`。A31 の書き込みの事実で、呼び出し元の格納先へ借用を足す）で書いています。この組み込みは std の `Vec`・`HashMap`・`Arena` だけが使えます（`src/polymorph.rs:2910-2912`）。

### 原因 3: std の本文の中のエラーを、std の位置に出す（Phase 4）

- 特殊化した本文の所有権検査の診断は、本文の式の位置をそのまま使います。特殊化を要求した呼び出しの位置は記録していません（`Specializer::request` は位置を受け取るが、要求元の番号と型の大きさしか残さない。`src/polymorph/specializer.rs:1028-1096`）。`required by` の形の注記は、効果の属性と契約の行と数値リテラルにしかありません。
- そのため、lending の反復子に `Iter.last` を使うような正しい拒否でも、利用者には `std/Iter.tz:805:5` と、std の局所値の名前（`stop using 'result' first`）しか見えません。

### テストが捉えなかった理由

- `Iter.filter` の検査は、どれも値の要素です: `tests/iteration_protocol.rs:272`（`Iter.range` の上）、`tests/fixtures/effects_sweep/Main.tz:759`（`Iter.range` の上）、doc テスト（`std/Iter.tz:682-684`。`tests/std_examples.rs:60` の 37 関数の例の 1 つ）。
- `Iter.slice` の検査は、すぐ `Iter.map` で値にするか（`tests/iteration_protocol.rs:623-625`・`:689-691`）、`Iter.fold` に直接渡します（`tests/fixtures/effects_sweep/Main.tz:763`）。
- 借用の検査（`tests/borrowed_records.rs:2382-2510`）は、反復子を直接 `for` で回す形だけで、アダプタを重ねていません。
- region の契約を持つ反復子にアダプタを重ね、参照の要素を扱う検査が 1 つもありませんでした。

## 仕様（直した後の振る舞い）

### S1（Phase 1）: `Iter.filter`・`Iter.filter_map` は、要素を次の `next` をまたいで保持しない

- 内側の反復子の種類（値を返す、借用を返す、lending）によらず、`Filter.next`・`FilterMap.next` の特殊化は所有権検査を通ります。
- 返す要素と呼ぶ回数は変えません。述語は、内側の要素ごとに 1 回、順に呼びます。選ばなかった要素は、次の `next` の前に破棄します。
- 要素を保持しない消費（`Iter.count`、`for`、値を累積する `Iter.fold`、`any`・`all`・`each`、`Iter.map` で値にしてからの `to_array`）は、借用を返す反復子でも lending の反復子でも受理します。
- lending の反復子の要素を次のステップへ持ち越す消費（`Iter.last` など）は、今と同じく拒否します。

### S2（Phase 2）: region の契約の結果は、参照の仮引数越しでも「参照先が持つ借用」である

- 契約を持つ関数（`{ a r }` の付いた `next` を含む）の完全な直接呼び出しで、結果の region が排他参照の先の region のとき、結果が持つ借用を次のとおりにします。1 と 2 は今と同じです。
  1. 実引数の参照が本文の局所値を指す: 局所値が持つ借用。
  2. 参照先の region を名前で書いた仮引数越し: その仮引数の参照先の借用。
  3. それ以外の仮引数越し: その仮引数の「参照先の中身」の借用。`Vec.pop_mut (ref mut p.items)` の結果と同じ表現（仮引数の根の loan に `through` の印）です。排他の再借用は持ちません。
- その結果、契約を持つ反復子を元にしたアダプタの `next` は、事実 `returns_contents` を持ち、呼び出し側は反復子が持つ借用を要素へ渡します。契約を持たない `Iter.repeat_n n (ref x)` を元にしたときと同じ振る舞いです。
- 受理するようになる形（`xs = [1, 2, 3, 4]`、`S = Iter.slice (ref xs)`。値は手で計算したもの）:

| プログラム | 結果 |
| --- | --- |
| `Iter.last (Iter.take 3 S)` の参照先 | 3 |
| `Iter.last (Iter.skip 1 S)`、`Iter.last (Iter.chain S S)`、`Iter.last (Iter.map (\v -> v) S)`、`Iter.last (Iter.filter (\v -> deref (deref v) > 1) S)` の参照先 | 4 |
| `Iter.last (Iter.step_by 2 S)` の参照先（要素は 1 と 3） | 3 |
| `Iter.last (Iter.enumerate S)` | `(3, 4 への参照)` |
| `Iter.find (\v -> deref (deref v) > 2) (Iter.take 4 S)` の参照先 | 3 |
| `Iter.nth 1 (Iter.take 4 S)` の参照先 | 2 |
| `Iter.to_vec (Iter.take 3 S)` の長さと、要素の参照先の和 | 3 と 6 |
| `Iter.to_array (Iter.filter (\v -> deref (deref v) > 1) S)` の要素の参照先 | 2、3、4 |
| `Iter.fold (\acc v -> if deref v > deref acc then v else acc) (ref xs[0]) (Iter.take 3 S)` の参照先 | 3 |
| 再現 3（`Iter.next` を 2 回） | 3（1 + 2） |
| 総称関数 `def two_w :: Iterator<'it, 'a> => ref mut Wrap<'it> -> Maybe<('a * 'a)>`（`w.inner` で `Iterator.next` を 2 回）を `S` で呼ぶ | 3（1 + 2） |
| `let z = Iter.zip S (Iter.range 0 3)` の後の `Iter.last z` | `(3 への参照, 2)` |

- 拒否のままにする形:

| プログラム | コード |
| --- | --- |
| lending の反復子に `Iter.last`・`Iter.to_vec`・`Iter.to_array`・参照を累積値に持つ `Iter.fold`（`Iter.take`・`Iter.map`・`Iter.chain`・`Iter.enumerate`・`Iter.filter` を挟んだ形を含む） | `E1014` |
| lending の反復子に `Iter.find`・`Iter.nth` | `E1013` |
| 総称関数が、lending の反復子の 2 つの要素を同時に持つ | `E1014` |
| region を持つレコードの反復子が、自分の記憶域の参照を返す（`Mixed`） | `E1013` |
| `{ let xs = [1, 2, 3]; Iter.last (Iter.take 2 (Iter.slice (ref xs))) }` の結果をブロックの外で使う | `E1013` |
| `let r = Iter.last (Iter.take 2 (Iter.slice (ref xs)))` の後、`r` が生きている間に `xs` を置き換える | `E1014` |

- 今受理しているプログラムの受理と、生成する IR は変えません。

### S3（Phase 3）: `Iter.collect_into` は、借用を持つ要素を格納できる

- `let mut out: Vec<ref i64> = Vec.empty()` の後の `Iter.collect_into (Iter.slice (ref xs)) (ref mut out)` を受理し、`Vec.len (ref out)` は 4 です。
- 格納先は要素の借用を持ちます。`out` が生きている間の `xs` の置き換えは `E1014`、`xs` より長く生きる `out` への格納は `E1013` です。
- 値の要素での動作と、容量を使い回す性質（`std/Iter.tz:808-814` の例）は変えません。

### S4（Phase 4）: std の総称関数の具体化の中の所有権エラーは、利用者の呼び出しの位置に出す

- 対象は、特殊化した本文の所有権検査（`src/check.rs:9695`）が出す診断のうち、その関数が std のもの（`CheckedFunction::origin.module` が `ModuleOrigin::Std`）です。
- 主の位置を、その関数を呼ぶ式のうち、呼び出しをさかのぼって最初に見つかる std の外の関数の中の式にします。コード・`kind`・主のメッセージは変えません。
- 元の std の位置は、`related`（役割 `note`）に残します。メッセージは `reported inside '<関数の修飾名>', which this call uses as '<具体的なシグネチャ>'` です。元の `related`（`borrowed_here` など）も残します。
- `help` は、std の局所値の名前を挙げる元の文を、`the standard library function cannot be used with these types here; call it with other types or write the loop at this call` に置き換えます。
- 利用者の総称関数の具体化の中のエラーは、位置を変えません。`related`（役割 `via_call`）に、その具体化を呼ぶ式を 1 つ足します。メッセージは `used with these types by this call` です。
- 呼び出しの式が見つからないとき（入口から直接呼ばれる関数など）は、何も変えません。

## 進め方

各段は「変更 → 内容 → 確認」の順に 1 つずつ進めます。std は実行ファイルに埋め込まれるので、`std/` を変えたら `cargo build` してから suite を回します。重いコマンドは `node scripts/slot.mjs --` で包みます。

### Phase 1: `Filter.next`・`FilterMap.next` の書き直し

1. **変更**: `tests/borrowed_records.rs`・`tests/iteration_protocol.rs`。**内容**: 「テスト計画」の Phase 1 の検査を足す。**確認**: 足した検査のうち、`Iter.slice` と lending の反復子に `Iter.filter`・`Iter.filter_map` を重ねる検査が、`std/Iter.tz:447`・`:461` の `E1014` で落ちること（修正の前に落ちることを控える）。
2. **変更**: `std/Iter.tz:442-470`。**内容**: 2 つのメソッドを次の形にする（D1）。`searching` の変数はなくなる。

   ```text
   instance Iterator<'it, 'a> => Iterator<Filter<'it, 'a>, 'a> {
       fn next self =
           let mut found: Maybe<'a> = Maybe.None
           while true do
               match Iterator.next (ref mut self.inner) with
               | Maybe.Some item ->
                   if self.predicate (ref item) then
                       found = Maybe.Some item
                       break
               | Maybe.None -> break
           found
   }

   instance Iterator<'it, 'a> => Iterator<FilterMap<'it, 'a, 'b>, 'b> {
       fn next self =
           let mut found: Maybe<'b> = Maybe.None
           while true do
               match Iterator.next (ref mut self.inner) with
               | Maybe.Some item ->
                   match self.transform item with
                   | Maybe.Some out ->
                       found = Maybe.Some out
                       break
                   | Maybe.None -> ()
               | Maybe.None -> break
           found
   }
   ```

   **確認**: `cargo build` の後、`cargo nextest run --locked --test suite_stdlib iteration_protocol::`、`cargo nextest run --locked --test suite_ownership borrowed_records::`、`target/debug/tsuzuri test --doc std --filter Iter.`（起票時は 37 件）。`tests/iteration_protocol.rs` の `pr55_iter_pipeline_map_filter_map_fold_zero_callback_alloc`（`Iter.filter_map` を通るパイプラインに確保と間接呼び出しがないこと）と `c19_value_iterators_run_native_and_wasm_with_zero_allocations`（`Iter.filter` を通る検査の確保が 0 回であること）が、変えずに通ること。
3. **変更**: `std/Iter.tz` の `Iter.filter` の `///`。**内容**: `Iter.slice` の上で使う例を 2 つ目の例として足す（「テスト計画」）。**確認**: `target/debug/tsuzuri test --doc std --filter Iter.` が 38 件になること。`cargo nextest run --locked --test suite_stdlib std_examples::`。
4. **文書**: 「ドキュメント」の Phase 1。
5. **確認**（Phase の終わり）: `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo nextest run --locked --workspace`、`node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`、`node scripts/check-pr-ready.mjs`。

### Phase 2: 契約の結果を、参照の仮引数越しでも参照先の借用として扱う

1. **変更**: `tests/borrowed_records.rs`・`tests/iteration_protocol.rs`。**内容**: 「テスト計画」の Phase 2 の検査を足す。**確認**: S2 の「受理するようになる形」が、修正の前はどれも拒否されること。「拒否のままにする形」が、修正の前から拒否されること。
2. **変更**: `src/ownership/checker_body.rs`（`input_slot_loans` の参照先の枝、`:2766-2771`。`argument_regions`、`:1414-1455`）。**内容**:
   - 契約の結果の region が実引数の参照先のとき（`slots.targets[index]` が真で `slot` が 0 でない）、loan を `pop_contents_value`（`:4436-4481`）と同じ規則で求める（D3）。局所値を指すなら局所値が持つ loan、参照先の region を書いた仮引数越しならその参照先の loan、それ以外の仮引数越しなら、親をたどって同じ根で `unmarked_fields` が空の loan を集める。
   - 3 つ目の場合の loan は、「参照先の中身」の印（`through`）を付けて結果へ入れる。`argument_regions` が使う `Value::hold` は印を消すので、この loan には使わない。
   - 書き込みの契約（`store_arguments`、`:2792-2848`）が使う `target_loans` は変えない。
   **確認**: 手順 1 の検査。`cargo nextest run --locked --test suite_ownership`（既存の検査の期待値を 1 つも変えずに通ること）。
3. **変更**: 必要な場合だけ `src/ownership/call_facts.rs`。**内容**: アダプタの `next` の特殊化で、事実 `returns_contents(id, 0)` が立つことを確かめる（`check_facts` の `contents_returns`、`:3332-3407`）。立たないときは、結果の loan が仮引数の根の loan で `through` の印を持っているかを調べ、手順 2 の印の渡し方を直す。**確認**: `Iter.last (Iter.take 3 (Iter.slice (ref xs)))` など、消費関数まで含む S2 の形。
4. **独立した健全性レビュー**: 実装者と別のレビュー担当が、S2 の拒否の表と、次の形を調べる。契約を持つ関数を呼んだ結果を持ったまま、同じ仮引数越しに参照先を置き換える・移す形。契約の結果を、関数の外・ブロックの外・格納先（`Vec`・レコード・closure）へ出す形。`Rc`・`Mutex` を挟む形。多 region のレコード（A12）を参照先に持つ形。受理される形が、どれも借用元より長く生きないことを確かめる。
5. **文書**: 「ドキュメント」の Phase 2。
6. **確認**（Phase の終わり）: Phase 1 の手順 5 と同じ。加えて `cargo nextest run --locked --test suite_stdlib`。native と WASM の `-O0`・`-O3` での実行は、「テスト計画」の実行の検査が受け持つ。

### Phase 3: `Iter.collect_into`

1. **変更**: `tests/borrowed_records.rs`。**内容**: S3 の検査を足す。**確認**: 修正の前は `std/Iter.tz:816` の `E1013` で落ちること。
2. **変更**: `src/polymorph.rs:2910-2912`（`Vec.__push_mut` を使えるモジュールの一覧に `Iter` を足す）、`std/Iter.tz:816`（`Vec.push_mut item output` を `Vec.__push_mut item output` に替える）。**確認**: 手順 1 の検査、`target/debug/tsuzuri test --doc std --filter Iter.collect_into`、`cargo nextest run --locked --test suite_ownership`・`--test suite_stdlib`。`cargo nextest run --locked --test suite_types effects_alloc_conservative::`（std の公開関数の具体化を数える検査）が通ること。
3. **文書**: 「ドキュメント」の Phase 3。

### Phase 4: 診断の位置

1. **変更**: `tests/diagnostics.rs`。**内容**: S4 の検査を足す。**確認**: 修正の前は、位置が `std/Iter.tz` であること。
2. **変更**: `src/ownership.rs`（`check_functions_precomputed`、`:1043-1115`。関数ごとの診断を集める所。`default_parameter_hint` の呼び出しの隣）。**内容**: 特殊化した本文の検査（`infer` が偽）で、診断を出した関数が std のものなら、その関数を直接呼ぶ式（`E::Call` の callee が `E::Function(FunctionRef::User(id))`）を、関数の番号の小さい順に探す。呼ぶ側も std の関数なら、同じ探索をくり返す（最大 16 段）。見つけた式の位置を主の位置にし、S4 の `related` と `help` を付ける。探索は診断が出たときだけ行い、通る検査の経路には何も足さない（D7）。
3. **変更**: 同じファイルの `check_subset_with_facts`（`:810-845`。インクリメンタル検査の入口）。**内容**: 同じ後処理を通す。**確認**: 手順 1 の検査。`cargo nextest run --locked --test suite_frontend diagnostics::`、`--test suite_ownership`、`--test suite_tooling`。std の位置を期待する既存の検査を `rg -n 'std/[A-Za-z]+\.tz' tests/*.rs` で洗い出し、S4 の対象になるものだけ、期待値を S4 のとおりに直す（それ以外の期待値が変わるなら止めて報告する）。
4. **文書**: 「ドキュメント」の Phase 4。

### 止めて報告する条件

- **S-1**: Phase 1 の書き直しで、`pr55_iter_pipeline_map_filter_map_fold_zero_callback_alloc` か、確保 0 回の検査が落ちる。
- **S-2**: Phase 2 の変更で、「拒否のままにする形」が 1 つでも受理される、または独立したレビューが、借用元より長く生きる形を見つける。
- **S-3**: Phase 2 で、`suite_ownership` の既存の検査の期待値を変えないと通らない、または `check_facts` の `contents_returns` の条件（`src/ownership/call_facts.rs:3386-3387`）を緩めないと事実が立たない。
- **S-4**: Phase 3 で、`Vec.__push_mut` に替えても `E1013` が残る、または格納先が借用を持たない（S3 の `E1014`・`E1013` の検査が通らない）。この場合は `std/Iter.tz` を戻し、リファレンスに「`Iter.collect_into` は借用を持つ要素では使えない。`Iter.to_vec` を使う」と書く案を報告する。
- **S-5**: 同じ失敗を直す試みが 2 回続けて失敗する。

## テスト計画

期待値は、どれも手で計算した値と、言語の規則から決めた受理・拒否です。コンパイラの現在の出力を写しません。`xs` は `[1, 2, 3, 4]` です。

### Phase 1

- `tests/borrowed_records.rs` に `ga27_filter_and_filter_map_accept_borrowing_and_lending_iterators`（受理は `analyze_with_edition(…, Edition::LATEST)` が通ること、拒否は診断コード）:
  - 受理: 再現 1。`for x in Iter.filter p (Iter.slice (ref xs)) do …`。参照を返す `Iter.filter_map` の `Iter.count`。`Iter.lines_bytes`・`Iter.split_byte`・`Iter.split_bytes`・`Iter.lines_utf8`・`Iter.split_utf8` への `Iter.filter`。lending の反復子への `Iter.count (Iter.filter p …)` と `for`。`Iter.filter` を 2 つ重ねた形、`Iter.take n (Iter.filter p (Iter.skip m S))`。
  - 拒否: lending の反復子への `Iter.last (Iter.filter p …)`（`E1014`）。
- `tests/iteration_protocol.rs` に `ga27_filter_over_reference_items_runs_native_and_wasm`（`run_tests` で、native と wasm32 の `-O0`・`-O3`。形は `:398-430` と同じ）:

| 検査 | 期待値 |
| --- | --- |
| `Iter.count (Iter.filter (\v -> deref (deref v) > 1) (Iter.slice (ref xs)))` | 3 |
| `Iter.fold (\acc v -> acc + deref v) 0 (Iter.filter (\v -> ((deref (deref v)) & 1) == 0) (Iter.slice (ref xs)))` | 6（2 + 4） |
| `for x in Iter.filter (\v -> deref (deref v) > 1) (Iter.slice (ref xs)) do total += deref x` | 9（2 + 3 + 4） |
| `Iter.count`・`Iter.fold` を、参照を返す `Iter.filter_map (\v -> if deref v > 1 then Maybe.Some v else Maybe.None)` に | 3 と 9 |
| `Iter.to_array (Iter.map (\v -> deref v * 10) (Iter.filter (\v -> deref (deref v) > 1) (Iter.slice (ref xs))))` | `[20, 30, 40]` |
| `"a\nbb\nccc"B` の行のうち長さが 1 を超えるものの長さの和（`Iter.filter` と `Iter.lines_bytes`） | 5（2 + 3） |
| `[1, 2, 3, 4, 5, 6]` に、2 を超える要素の `Iter.filter`、偶数の `Iter.filter` を重ねた和 | 10（4 + 6） |
| `[1, 2, 3, 4, 5, 6]` に `Iter.skip 1`、偶数の `Iter.filter`、`Iter.take 2` を重ねた和 | 6（2 + 4） |
| 空のスライスと、1 つも選ばれない `[1, 3, 5]`（偶数の `Iter.filter`）の `Iter.count` | 0 と 0 |
| lending の反復子（`buf[0]` に 100 ずつ足して貸す。要素は 101・201・301）で、150 を超える要素の `Iter.count` と `for` の和 | 2 と 502 |
| 所有する文字列を返す反復子（`Iter.unfold` で `"n11"`・`"n20"`・`"n31"`・`"n40"`・`"n51"`・`"n60"`）で、末尾が `"0"` の要素の `Iter.to_array` | `["n20", "n40", "n60"]` |
| `Drop` を持つ要素を返す反復子に `Iter.filter` を使い、選ばれた要素と選ばれなかった要素の `Drop` の回数 | 要素の数と同じ（1 つずつ 1 回） |
| `Iter.fold … (Iter.filter p (Iter.slice (ref xs)))` の前後を `Alloc.snapshot`・`Alloc.since` で測った確保の回数とバイト数 | 0 と 0 |

- doc テスト: `Iter.filter` の `///` に 2 つ目の例（`let xs = [1, 2, 3, 4]` の後、`Iter.count (Iter.filter (\v -> deref (deref v) > 1) (Iter.slice (ref xs)))` が 3）。

### Phase 2

- `tests/borrowed_records.rs` に `ga27_region_contract_results_through_reference_parameters`: S2 の「受理するようになる形」の表の全行（受理）と、「拒否のままにする形」の表の全行（コードの照合）。lending の反復子は、`[i64; 2]` を持つものと、ヒープの配列を持つ `Own<'a>` の 2 つを使う。
- `tests/iteration_protocol.rs` に `ga27_adapters_over_borrowing_iterators_keep_reference_items`（native と wasm32 の `-O0`・`-O3`）: S2 の「受理するようになる形」の表の値。`Iter.lines_bytes "a\nb\nc"B` で `Iter.next` を 2 回呼んだ 2 つの行の長さの和（2）も足す。
- 既存の検査: `c19_borrowed_value_iterators_enforce_lifetimes_exclusivity_and_lending`（`tests/borrowed_records.rs:2382`）を、期待値を変えずに通す。

### Phase 3

- `tests/borrowed_records.rs` に `ga27_collect_into_stores_reference_items`: S3 の受理（長さ 4）、`out` が生きている間の `xs` の置き換え（`E1014`）、`xs` より長く生きる `out` への格納（`E1013`）。Phase 2 の後なら、`Iter.collect_into (Iter.take 3 (Iter.slice (ref xs))) (ref mut out)`（長さ 3）も足す。

### Phase 4

- `tests/diagnostics.rs` に `ga27_ownership_error_in_std_instantiation_points_at_the_user_call`（`env!("CARGO_BIN_EXE_tsuzuri")` で `check --json` を呼ぶ形。手本は同じファイルの既存の検査）: lending の反復子に `Iter.last` を使うプログラムで、`code` が `E1014`、`path` が利用者のファイル、位置が `Iter.last` の呼び出しの式、`related` に `role` が `note` で `path` が `std/Iter.tz` の要素が 1 つあること、`help` が S4 の文であること。利用者の総称関数の具体化のエラーで、位置が変わらず、`related` に `role` が `via_call` の要素が 1 つあること。

## ドキュメント

- **Phase 1**:
  - `docs/language/05-control-and-expressions.md` の「値型 Iterator と Iter モジュール（C19）」（`:902` の箇条）: `Iter.filter`・`Iter.filter_map` が、借用を返す反復子と lending の反復子の上で使えることを書く。Phase 2 が入るまでの実際の振る舞いとして、アダプタを重ねた反復子の参照の要素を次のステップへ持ち越す消費（`last`・`find`・`nth`・`to_vec`・`to_array`、参照を累積値に持つ `fold`）は `E1014`・`E1013` になることを書く。
  - `Tsuzuri-Reference` の `docs/stdlib/collections/iter.md`（「要点」の借用の箇条、「アダプタ・終端消費とゼロアロケーション検証」）と `docs/expressions/loops.md`（「値型 `Iterator<Self, Item>` とインプレース反復」の「効果と借用寿命」）: 同じ内容。`Iter.slice` への `Iter.filter` の例を 1 つ足す。
- **Phase 2**:
  - `docs/language/03-types-and-memory.md` の「名前付き Region」: 契約の結果の region が排他参照の先の region のとき、参照の仮引数越しの呼び出しの結果は、その仮引数の参照先の借用を持つ（S2 の 3）と書く。
  - `docs/language/05-control-and-expressions.md:902`: Phase 1 で書いた制限の文を消し、借用の分離がアダプタを重ねても成り立つと書く。lending の反復子の制限は残す。
  - `docs/architecture/04-ownership-and-lowering.md` の「値型反復子 `Iterator<Self, Item>` の単相化と借用分離（C19）」（`:507-509`）: 契約の結果の loan の求め方（局所値・region を書いた仮引数・それ以外の仮引数）と、アダプタの `next` が事実 `returns_contents` を持つことを足す。
  - `Tsuzuri-Reference` の同じ 2 ページ: Phase 1 の制限の文を消し、`Iter.last`・`Iter.to_vec` をアダプタの後ろに置く例を 1 つ足す。
- **Phase 3**: `Tsuzuri-Reference` の `docs/stdlib/collections/iter.md` の `Iter.collect_into` の説明（「引数の順序」と「公開関数一覧」）に、借用を持つ要素も格納でき、出力先が借用を持つと書く。`docs/language/05-control-and-expressions.md` は、`collect_into` の制限を書いていないので変えない。
- **Phase 4**: `docs/language/07-diagnostics.md` に、std の総称関数の具体化の中の所有権エラーの位置と `related` の規則（S4）を書く。`Tsuzuri-Reference` の診断のページは、`grep -rnE "E1014|E1013" docs/` で該当の説明を探し、同じ規則を足す。
- どの Phase でも、`README.md` は変えない。`docs/language.md`・`docs/architecture.md` は `node scripts/gen-docs.mjs` で作り直し、手で直さない。`Tsuzuri-Reference` の変更したページは `TSUZURI_BIN=<path/to/tsuzuri> TSUZURI_REPO=<path/to/Tsuzuri> node scripts/check-docs.mjs <changed pages>` で確かめる。

## 受け入れ条件

Phase 1:

- [x] 再現 1 と、`for x in Iter.filter p (Iter.slice (ref xs)) do …` が通り、`Iter.count` の結果が 4（述語が常に真）になる。
- [x] 「テスト計画」の Phase 1 の検査が、native と wasm32 の `-O0`・`-O3` で通る。
- [x] `tests/iteration_protocol.rs` の既存の検査（`c19_*`・`pr55_*`・`pr60_*`）と、`tsuzuri test --doc std --filter Iter.` が通る。
- [x] lending の反復子への `Iter.last (Iter.filter p …)` が `E1014` のままである。
- [x] `docs/language/05-control-and-expressions.md` と `Tsuzuri-Reference` の 2 ページが、Phase 1 の後の振る舞いを述べている。（`Tsuzuri-Reference` は PW08 の統合でブランチ `docs/wave8-sync` に同期し、このトレインのマージの後にマージする）

Phase 2:

- [x] S2 の「受理するようになる形」の表の全行が通り、値が表のとおりになる。再現 2 が 3、再現 3 が 3 になる。
- [x] S2 の「拒否のままにする形」の表の全行が、表のコードで拒否される。
- [x] `cargo nextest run --locked --test suite_ownership` が、既存の検査の期待値を変えずに通る。
- [x] 独立した健全性レビューの結果を、チケットの末尾に記録している。
- [x] 言語仕様・設計文書・`Tsuzuri-Reference` から、Phase 1 で書いた制限の文が消えている。

Phase 3:

- [x] S3 の 3 つの検査（受理、`E1014`、`E1013`）が通る。
- [x] 値の要素の `Iter.collect_into` の doc テストが通る。

Phase 4:

- [x] lending の反復子に `Iter.last` を使うプログラムの診断が、利用者の呼び出しの位置に出て、`related` に std の位置を持つ。
- [x] `--json` で、`related` と `help` を持たない診断の出力が 1 byte も変わらない。
- [x] インクリメンタル検査（`check_subset_with_facts`）と通常の検査で、同じ診断になる。

## 対象外

- **抽象本文の検査での、クラスのメソッドの呼び出しの結果**（別チケットを勧める）。`Iterator.next (ref mut it)` を直接 2 回書いて 2 つの要素を同時に使う形と、`for line in Iter.lines_bytes (ref hay) do kept = line` のように `for` の要素を `let mut` へ持ち越す形は、要素型が具体的な参照のとき、反復子の種類によらず `E1014` になります（`Iter.repeat_n 3 (ref x)` でも同じ）。抽象本文ではメソッドの呼び出しが `TypedExprKind::Method` のままで（インスタンスへの解決は特殊化の `src/polymorph/specializer.rs:3429`）、`call_contract` が契約を返さない（`src/ownership.rs:2647-2688` の `:2686`）ので、結果がすべての引数の借用を持ちます（`src/ownership/checker_body.rs:10181`）。同じ処理を、要素型が型変数の総称関数に書くと受理されます。`Iter.next`（総称関数）を使う形、`Iter.fold`・`Iter.last` を使う形、`for` の中で `Vec.push_mut` に入れる形は通ります。region を持つ利用者の具体的なアダプタ（`record TakeSlice { r } { inner: Iter.SliceIter<i64> { r }, … }` が `Iterator.next (ref mut self.inner)` へ委ねる形）が `E1013` になるのも、同じ原因の見込みです。直す場所（抽象本文の検査へ、インスタンスの契約を渡す仕組み）がこのチケットと違います。直すときは、`tests/borrowed_records.rs:2437-2441`・`:2460-2464`（今は、この原因の `E1014` でも拒否される）の期待するコードを見直します。
- **`Iter.zip` を別の関数の引数に直接書いたときの `E1005`**（別チケットを勧める）。`Iter.count (Iter.zip (Iter.range 0 4) (Iter.range 0 3))` は、`no Iterator instance for Iter.Zip<Iter.RangeIter, an undetermined type>` になります。参照の要素とは無関係で、`zip` の第 1 引数が呼び出しの式のときに起きます（第 1 引数が局所値なら通る）。`let z = Iter.zip …` で束縛する形、パイプライン `a |> Iter.zip b |> Iter.count`、`for (a, b) in Iter.zip …` は通ります。`Iter.chain` は同じ形で通ります。外側の関数の `Iterator` の制約を、`zip` の第 2 引数の型が決まる前に解決する型推論の順序の不具合の見込みで、原因の箇所は特定していません。
- インスタンスの head・`class` のメソッド・型変数に region を書く構文（D4）。
- lending の反復子の要素を、ステップをまたいで保持できるようにすること。拒否が正しい動作です。
- `Iter.drain_back` をアダプタの型引数に入れること。排他借用を持つ型で型変数を具体化できない規則（A13。`E1013`）によるもので、変えません。
- `Seq`・`Array`・`List`・`Vec` の関数。同じ形（要素を `let mut` に持ったまま、元を排他で借りる呼び出しをくり返す）の関数はありません。`Seq.filter`（`std/Seq.tz:56-71`）は `Seq.next` が列を値で受け取り、`Array.try_pick`（`std/Array.tz:1011-1017`）・`List.try_pick`（`std/List.tz:911-916`）は共有借用で読みます。参照の要素で通ることを起票時に確かめました。
- 生成コードと性能。このチケットは、検査の受理と診断だけを変えます。

## 落とし穴

- **`break` を足すだけでは直らない。** `searching` の変数を残して `found` への代入の後にループの条件へ戻る経路があると、`found` はループの先頭で生きています。代入した経路が必ずループを抜ける形にします。
- **再帰の補助関数にしない。** `def rec` の補助関数から `Iterator.next` を呼ぶ形は、インスタンスのメソッドが再帰の組に入り、`E1019`（`recursive function '$instance.N.next' requires 'rec'`）になります。早期 `return` でも書けますが、std の本体はまだ `return` を使っていないので、`Iter.find` と同じ `break` の形にします（D1）。
- **`target_loans` を直接書き換えない。** 同じ関数を、書き込みの契約（`store_arguments`）と、region の参照先を持つレコード（`input_slot_loans` の `:2779-2784`）も使います。結果の loan を求める経路だけを変えます。
- **`Value::hold` は `through` の印を消す。** `argument_regions` の今の経路（`:1451`）へ loan をそのまま渡すと、「参照先の中身」の印がなくなり、アダプタの `next` に事実 `returns_contents` が立ちません。
- **検査は 2 回走る。** 利用者の総称でないコードの `for … do kept = x` と、直接の `Iterator.next` の 2 回の呼び出しは、Phase 2 の後も抽象本文の検査で `E1014` です（「対象外」）。Phase 2 の検査は、std の消費関数（`Iter.last` など）、`Iter.next`、要素型が型変数の総称関数で書きます。
- **lending の反復子を元にしたアダプタは、Phase 2 の後も拒否のまま。** アダプタの `next` の事実は特殊化ごとに決まり、内側が契約も事実も持たなければ立ちません。Phase 4 までは、その拒否の位置は std の行です。
- **[PR71](../../_perfs/_completed/PR71-single-law-stream-fusion-and-state-machine-seq.md) が同じインスタンスをもう一度書き直す。** PR71 の Phase 1 は、`Filter`・`FilterMap` のインスタンスを書き直し、`Iterator` に std 専用のメソッド `__step` を足します。契約 `{ a r }` を自動で付けるのは `next` だけ（`iterator_instance_function`）で、新しいメソッドには付きません。`__step` の結果が借用の分離を保つことは、PR71 の側で確かめます。このチケットの検査（`ga27_*`）は、PR71 の後も期待値を変えずに通します。
- **std は埋め込み。** `std/Iter.tz` を変えた後に `cargo build` をしないと、古い std で suite が走ります。
- **Phase 4 の探索は、診断が出たときだけ行う。** 特殊化の要求の位置を関数ごとに残す方法は、通る検査でもメモリを使います（特殊化の後に `requests`・`lineage` を捨てているのは、最大 RSS を抑えるため。`src/polymorph/specializer.rs:685-687`）。
- **テストの版。** 借用の検査は `tsuzuri::analyze_with_edition(…, tsuzuri::syntax::Edition::LATEST)` で書きます（`tests/borrowed_records.rs:2423`）。
- **検査と例は、直接の呼び出しの形で書く。** パイプラインの形（`Iter.slice (ref xs) |> Iter.fold (\acc v -> acc + deref v) 0`）は、ラムダが主語より先に型検査され、`deref` が `E1005`（`'deref' requires a reference`）になります。直接の呼び出し（`Iter.fold (\acc v -> acc + deref v) 0 (Iter.slice (ref xs))`）か、ラムダの仮引数に型を書いた形（`\(v: ref i64) -> …`。`tests/iteration_protocol.rs:624` の形）は通ります。このチケットとは別の、既存の型推論の制限です。
- **`Alloc.snapshot`・`Alloc.since` はテストの中だけで使える。** 最上位の式から呼ぶと `E1018` になります。確保の回数の検査は、`test "…" =` の中に書きます（`tests/iteration_protocol.rs:239-244` の形）。

## 決定事項

- **D1**（委任で決定）: Phase 1 は、`found` への代入の直後に `break` する `while true` のループにする。理由: `Iter.find`（`std/Iter.tz:768-774`）と同じ形で、std にある書き方だけを使う。起票時に、`Filter`・`FilterMap` と同じレコードとインスタンスを別の名前で利用者のコードに写し、「テスト計画」の Phase 1 の値がすべて出ることを確かめた。別案: 早期 `return` のループ（同じ検査で通ることを確かめた。std の本体で初めて `return` を使うことになるので採らない）。再帰の補助関数（`E1019` になるので採れない）。
- **D2**（委任で決定）: std の書き直し（Phase 1）を、検査の変更（Phase 2）と分けて先に着地する。理由: Phase 1 は std の 2 つのメソッドだけで、検査の規則を変えない。再現 1 と、値で終わるパイプライン（`filter` の後に `map` で値にして集める形）がこれだけで通る。Phase 2 が入った後も、Phase 1 の形は要る（lending の反復子への `Iter.filter` は、Phase 2 では通らない）。
- **D3**（委任で決定）: Phase 2 は、契約の結果の loan の求め方を、C23 の `pop_contents_value` と同じ規則にそろえる。理由: 同じ表現（仮引数の根の loan に `through` の印）で、契約を持たない反復子（`Iter.repeat_n n (ref x)`）を元にしたアダプタと消費関数が、起票時に正しく受理・拒否されている。新しい仕組みを足さず、既存の 2 つの経路の差をなくす。健全性の根拠: 契約を持つ関数の本体は、結果が参照先の region の借用だけを持つことを `check_result`（`src/ownership/checker_body.rs:710-806`）で検査済みで、結果は参照先の記憶域を指さない。仮引数の参照先が持つ借用は、呼び出し元が渡したものだけである（本体が局所値の借用を仮引数の先へ格納すると `E1013`）。別案: 呼び出しの `match`（`:10102-10182`）で、実引数が仮引数越しのときだけ契約の枝をやめて C23 の枝へ回す（契約を持つ関数自身に事実 `returns_contents` が立つ必要があり、変更が 2 か所になるので採らない）。
- **D4**（委任で決定）: インスタンスの head に region を書く構文（`instance Iterator<SliceIter<'a> { r }, ref { r } 'a>`）は採らない。理由: 契約 `{ a r }` は、C19 が単一 region の反復子に自動で付けていて、書く必要がない。足りないのはアダプタの側で、アダプタの `'it` が持つ借用に名前を付けるには、型変数への region の指定と、lending でない反復子だけを受ける制約が要る。これは言語の規則の大きい変更で、D3 の方法なら要らない。採る場合は、要承認の別チケットにする。
- **D5**（委任で決定）: Phase 2 は承認を求めない。理由: `docs/language/05-control-and-expressions.md:902`（各ステップの排他借用と、内部に保持した元バッファの借用寿命が分離される）と `docs/language/03-types-and-memory.md` の「名前付き Region」（結果の region に関わらない入力の借用は、呼び出し元で除く）が述べる規則に、実装を合わせる修正である。受理するプログラムが増えるので、PR の前の独立した健全性レビューを必須にする（進め方の Phase 2 の手順 4）。
- **D6**（委任で決定）: `Iter.collect_into` は `Vec.__push_mut` に替え、許可の一覧に `Iter` を足す。理由: `HashMap.insert_mut` と同じ形で、A31 の書き込みの事実が呼び出し元の格納先へ借用を足す。シグネチャに region を書く方法は、型変数の要素に region を付けられないので採れない。
- **D7**（委任で決定）: std の具体化の中の所有権エラーは、主の位置を利用者の呼び出しへ移し、std の位置を `related` に残す。呼び出しの式は、診断が出たときに特殊化した本文から探す。理由: 利用者が直せるのは自分の呼び出しだけである。特殊化の要求の位置を関数ごとに残す方法は、通る検査でも関数ごとの表を持ち続けることになる（特殊化の後に `requests`・`lineage` を捨てている理由は最大 RSS である。`src/polymorph/specializer.rs:685-687`）。コードと `kind` は変えない（D-51）。別案: 位置を std のままにし、`related` に利用者の呼び出しを足す（JSON の主の位置は変わらないが、利用者は自分のどの呼び出しが原因かを `related` から読み取ることになるので採らない）。
- **D8**（委任で決定）: 抽象本文の検査の件と、`Iter.zip` の型推論の件は、このチケットに入れない。理由: 原因も直す場所も違い、[PR71](../../_perfs/_completed/PR71-single-law-stream-fusion-and-state-machine-seq.md) の前提でもない。どちらも回避できる（「対象外」）。
- **D9**（委任で決定）: 優先度は P1 とする。理由: エラーの位置が std で利用者が直せず、文書が述べる振る舞いと違い、Wave 7 の `PR71` が前提にする。健全性の穴ではないので P0 にはしない。

## 実装と検証（2026-12-18）

Wave 8 のレーン D（ブランチ `wave8/lane-d-borrow`。`origin/main` の `2d838db4` から）で、Phase 1〜4 を 1 つのコミットで実装しました。

### 原因の確認

「原因」の 3 つを、HEAD のコードと `tsuzuri check` の実行で確かめました。

- 原因 1 のアダプタの本体: `Filter.next`・`FilterMap.next` は `found` に代入した後もループの条件へ戻るので、`found` が次の `Iterator.next (ref mut self.inner)` まで生きていました（`std/Iter.tz:447:33`・`:461:33` の `E1014`）。
- 原因 1 の呼び出し側: 契約の結果の loan を求める `argument_regions` → `input_slot_loans` → `target_loans` が、参照先のリージョンを書いていない仮引数越しでは実引数の排他の再借用を返していました。アダプタの `next` の結果は `self.inner` の再借用（フィールドを持つ loan）になり、事実 `returns_contents` が立たないので、消費関数の要素がアダプタ自身の排他借用を持っていました。
- 原因 2: `Iter.collect_into` は公開の `Vec.push_mut` で `ref mut` の先へ格納し、`store_through` が名前付きのリージョンを求めていました（`std/Iter.tz:816:25` の `E1013`）。
- 原因 3: 特殊化した本文の所有権検査の診断は、本文の式の位置（std の行）と、std の局所値の名前を挙げる `help` をそのまま使っていました。

### 変更

- `std/Iter.tz`
  - `Filter.next`・`FilterMap.next`: 要素を代入した直後に `break` で抜ける形にしました（D1）。`searching` の変数はなくなりました。
  - `Iter.filter` の `///`: `Iter.slice` の上で使う 2 つ目の例を足しました。`tsuzuri test --doc std --filter Iter.` は 37 件から 38 件になります。
  - `Iter.collect_into`: `Vec.push_mut` を `Vec.__push_mut` に替えました（D6）。
- `src/ownership/checker_body.rs` の `argument_regions`: 契約の結果のスロットが排他参照の引数の参照先のリージョンのとき（`RegionSlots::targets[index]` が真、スロットが 0 でない、呼ぶ関数の仮引数の型が `ref mut`）、結果の loan を `pop_contents_value` で求め、`through` の印を残したまま `Value::absorb` で結果へ足すようにしました（D3）。`checking_contents` の検査では、`pop_contents_value` が付けた印を「参照先の中身」の判定に使います。`target_loans`・`input_slot_loans`・`store_arguments` は変えていません。`src/ownership/call_facts.rs` は変える必要がありませんでした。アダプタの `next` の特殊化に事実 `returns_contents` が立つことは、S2 の消費関数まで含む形の受理で確かめました。
- `src/polymorph.rs`: `Vec.__push_mut` を使えるモジュールの一覧に `Iter` を足しました（その hunk だけ）。
- `src/ownership.rs`（Phase 4）: 診断の後処理 `instance_call_site` と、関数を直接呼ぶ式を探す `first_call` を足しました。`check_functions_precomputed` は特殊化した本文の検査（`infer` が偽）の診断ごとに、`default_parameter_hint` の前にこれを呼びます。`check_subset_with_facts` も同じ後処理を通します（D7。探索は診断が出たときだけ行う）。std の関数の診断は、呼ぶ側が std の関数なら 16 段までさかのぼり、最初に見つかった std の外の呼び出しの式を主の位置にして、元の位置を `related` の `note` に、S4 の `help` を付けます。利用者の総称関数の具体化（名前に `.$mono.` を持つ利用者の関数）の診断には、具体化を呼ぶ式を `via_call` として足します。探索は関数の番号の小さい順で、呼ばれる関数自身の本文は除き、1 つの関数の中ではソースの位置が最も前の呼び出しを選びます。
- 文書: `docs/language/03-types-and-memory.md`（参照先のリージョンの段落に、結果のリージョンが参照先のリージョンの関数を呼んだ結果が持つ借用）、`docs/language/05-control-and-expressions.md`（C19 の借用の分離の箇条に、アダプタ・`Iter.next`・総称関数でも分離が成り立つこと、lending の反復子の制限、GA35 で直す残りの制限）、`docs/architecture/04-ownership-and-lowering.md`（C19 の節に、契約の結果の loan の求め方と事実 `returns_contents`）、`docs/language/07-diagnostics.md`（S4 の位置と `related`・`help` の規則）。`docs/language.md`・`docs/architecture.md` の再生成と `Tsuzuri-Reference` の同期は、PW08 の統合時に行います。

### Phase 2 の健全性の根拠（レビュー用）

1. 変わるのは、結果のリージョンが排他参照の引数の参照先のリージョンである契約を持つ関数の、直接の完全適用だけです。契約を持たない関数（lending の反復子の `next` を含む）、関数値・部分適用、共有参照の引数、書き込みの契約（`store_arguments`）は今までどおりです。
2. 契約を持つ関数の本文は、結果がそのリージョンの借用だけを持つことを `check_result` で検査済みです。参照先の記憶域を指す借用（参照自身のリージョン `a`）を返すと `E1013`（`returned borrow does not match the declared result region`）になります。参照先へ書き込めるのは同じリージョンを持つ入力の借用だけです（`store_through`）。そのため結果が指すのは、呼び出しの前に参照先が保持していた借用か、同じ呼び出しで参照先へ入った入力の借用だけで、参照先の記憶域は指しません。
3. 結果の loan は、実引数の参照が指す場所で 3 つに分かれます。
   - 局所値を指す: 局所値が保持する loan です。集合は今までと同じで、局所値の `through` の印を引き継ぐ点だけが変わります（C23 の `pop_contents_value`、A31 の `contents_value` と同じ扱い）。結果が生きている間は局所値が借りている元（`xs`）が借りられたままなので、元の書き換え・ムーブ・スコープの外への持ち出しは拒否されます。反復子の局所値の置き換えや再借用は、結果が反復子の記憶域を指さないので許してよい操作です。
   - 参照先のリージョンを書いた仮引数越し: その仮引数の参照先の loan です（今までと同じ）。
   - それ以外の仮引数 `p` 越し: `p` の根の loan（呼び出し元から借りたものを表す外部の loan）に `through` の印を付けたものです。意味は「`p` の参照先が保持する借用」で、`Vec.pop_mut (ref mut p.items)` の結果と同じ表現です。外部の loan は本文の終わりまで生きているので、本文の中で結果をいつ使っても借用元より長く生きません。`p` の参照先の書き換えは結果を無効にしません。借用を持つ値を名前のない参照越しに格納すること自体は `E1013`（`StoreRegionUnnamed`）のままです。
4. 呼び出し元への伝わり方: 本文の結果が `p` の根の loan（`through`）だけを持つとき、`check_facts` が事実 `returns_contents` を立てます。条件（根の loan、フィールドなし、`through` の印）は変えていません。呼び出し元は `pop_contents_value` で、実引数が指す場所の loan（局所値なら局所値が保持する loan）を結果へ入れます。段をいくつ重ねても、要素は最初の反復子が借りた元データの loan を持ちます。
5. lending の反復子の `next` は格納した参照を持たないので契約を持たず（`type_supports_target_region` が偽）、結果は今までどおりすべての引数の loan を持ちます。それを包むアダプタの `next` の結果は `self.inner` の再借用で、事実 `returns_contents` は立ちません。要素は反復子の排他借用を持つので、ステップをまたぐ保持は拒否されます。多リージョンのレコードは `target_form` が参照先のリージョンを 1 つに限るので、この経路に入りません。
6. 確かめた拒否: S2 の「拒否のままにする形」の全行（`Lend` と `Own<'a>` の 2 つの lending の反復子）、要素が生きている間の元の書き換え（`Iter.next` 越し、`Vec.as_slice` 越し、`Rc` の置き換え）、関数・ブロックの外への持ち出し（総称関数越し、レコードへ入れる、closure で捕捉する、外側の `Vec` へ入れる）、tzroutine での捕捉、`Mutex.with_lock` の結果。どれも `E1013`・`E1014` で拒否されました。

### 足した検査

- `tests/borrowed_records.rs`
  - `ga27_filter_and_filter_map_accept_borrowing_and_lending_iterators`（Phase 1。受理 12 形と、lending の反復子への `Iter.last (Iter.filter p …)` の `E1014`）。
  - `ga27_region_contract_results_through_reference_parameters`（Phase 2。S2 の受理の表の全行と `Iter.lines_bytes` の 2 回の `Iter.next`、拒否の表の全行を `Lend`（`[i64; 2]`）と `Own<'a>`（ヒープの配列）で。`Iter.next` で取り出した要素が生きている間の `xs` の書き換え（`E1014`）も足しました）。
  - `ga27_collect_into_stores_reference_items`（Phase 3。受理 3 形、`E1014`、`E1013`、lending の要素の格納の `E1013`）。
- `tests/iteration_protocol.rs`（native と wasm32 の `-O0`・`-O3`。2 つの検査が使う補助関数 `run_native_and_wasm` を足しました）
  - `ga27_filter_over_reference_items_runs_native_and_wasm`（Phase 1 のテスト計画の 13 行を 8 つの `test` にまとめたもの。`Drop` の回数は、値 v の要素を解放するたびに 8^(v-1) を足し、8 進の各桁が 1 であることで、要素ごとに 1 回ずつであることを確かめます）。
  - `ga27_adapters_over_borrowing_iterators_keep_reference_items`（S2 の受理の表の値、`Iter.lines_bytes` の 2 回の `Iter.next`、`Iter.collect_into` の長さ 7 と和 16）。
- `tests/diagnostics.rs`: `ga27_ownership_error_in_std_instantiation_points_at_the_user_call`（Phase 4。`check --json` で、lending の反復子への `Iter.last` の `E1014` が `Iter.last` の呼び出しの式の位置に出ること、`related` の `note` が 1 つで `std/Iter.tz` の `for item in iter do result = Maybe.Some item` の行の 5 列目を指すこと、`help` が S4 の文であること。利用者の総称関数の具体化の `E1014` は位置が変わらず、`via_call` が 1 つで `two (ref mut l)` を指すこと。常駐のインクリメンタル検査の結果が通常の検査と同じ診断になること）。
- 既存の期待値の変更: `tests/mutable_slices.rs` の `writes_that_main_rejects_keep_their_diagnostics` の 2 件（`Array.sort_with_mut`・`Array.sort_by_mut` に関数の要素を渡す形の `E1014`）。S4 のとおり、主の位置を `std/Array.tz` の 1962:15・1975:15 から利用者の呼び出しの 2:1 に直し、std の位置は `related` の `note` が同じ 1962:15・1975:15 を指すことで確かめるようにしました。コード・kind は変わりません。このファイルはどのレーンの担当でもなく、オーケストレーターの判断で編集しました。ほかの期待値は変わりませんでした。
- 修正の前に落ちることは、同じプログラムを `tsuzuri check` で確かめました。Phase 1 の受理の形は HEAD で `std/Iter.tz:447:33`・`:461:33` の `E1014`、Phase 2 の受理の形は Phase 1 だけの版で `:805:5`・`:770:5`・`:788:9`・`:826:5`・`:725:5` と利用者のコードの `E1014`・`E1013`、Phase 3 の受理の形は Phase 2 までの版で `:816:25` の `E1013` でした。拒否の形は、どの版でも同じコードで拒否されました。

### 実行したコマンド

- `cargo fmt --all -- --check`、`node scripts/slot.mjs -- cargo clippy --locked --lib --bins --test suite_frontend --test suite_ownership -- -D warnings`、`... --test suite_ownership --test suite_stdlib -- -D warnings`: 通過。
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership`: 460 件のうち 459 件通過。`alloc_contracts::std_allocation_contracts_hold_on_native_and_wasm32_at_o0_and_o3` は、ほかのレーンと並行して負荷平均が 260〜330 の中で wasm32 の実行が 30 秒の上限を超えて落ち、単独の再実行で通りました（`Iter` を使わない検査で、Phase 1〜3 だけの版でも同じでした）。既存の期待値を変えたのは、Phase 4 の `mutable_slices::writes_that_main_rejects_keep_their_diagnostics` だけです。Phase 1〜3 は期待値を変えていません。
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership borrowed_records::`: 35 件通過（既存の `c19_borrowed_value_iterators_enforce_lifetimes_exclusivity_and_lending` を含む）。
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib iteration_protocol:: std_examples::`: 17 件通過（`pr55_*`・`c19_value_iterators_run_native_and_wasm_with_zero_allocations` を変えずに通過。停止条件 S-1 には当たらない）。
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_frontend diagnostics:: diagnostic_kinds:: diagnostic_v2::`: 74 件通過。`diagnostic_kinds::baseline_diagnostics_are_unchanged` が通り、`tests/diagnostic_baseline/` は変えていません。Phase 4 が変えるのは std と利用者の総称関数の具体化の診断の `span`・`related`・`help` だけで、JSON のキーは足していないので、`related` と `help` を持たない診断の出力は変わりません。
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_tooling` の、所有権の診断を出す LSP の検査 3 件（`lsp::publishes_related_information_and_data`・`lsp::ga07_pipe_topic_copy_lsp_diagnostic_ranges_and_hover`・`lsp::ga10_omitted_pipe_topic_hover_shows_left_hand_side_type`）: 通過。
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_types effects_alloc_conservative::`: 7 件通過。
- `TSUZURI_CLANG=$(brew --prefix llvm)/bin/clang target/debug/tsuzuri test --doc std --filter Iter. -O0`・`-O3`: どちらも 38 件通過。

性能の主張はしません。生成コードが変わるのは `Filter.next`・`FilterMap.next` だけで、確保 0 回と間接呼び出しなしの既存の検査は通りました。

### チケットとの違い

1. Phase 4 の細部は S4 が決めていない所を次のとおりにしました。`note` は元の `related` の後ろに足します。元の診断に `help` がなくても S4 の `help` を付けます。後処理は `default_parameter_hint` より前に行うので、移した診断には std の仮引数を名指しする読み取り専用のヒントが付きません。インクリメンタル検査の `check_subset_with_facts` は、エラーが出ると結果を捨てて通常の検査に戻る（`check_incremental.rs` の `.ok()?`）ので、そこでの後処理は出力を変えません。チケットの手順どおり同じ後処理を通しています。
2. Phase 2 は `ref mut` の引数に限りました（S2 の「排他参照の先の region」のとおり）。`target_form` は共有参照 `ref {a} T {r}` でも成り立ちますが、その結果は今までどおり共有の再借用です。
3. 局所値を指す場合（S2 の 1）の loan の集合は今までと同じですが、局所値の `through` の印を結果が引き継ぎます（健全性の根拠の 3）。
4. 03 の追記は、チケットが挙げた「名前付き Region」ではなく、参照先のリージョン（A13）の段落がある「排他借用フィールド」の節に置きました。
5. チケットが引くコードの行番号のうち、`src/polymorph.rs` は HEAD でずれていました（`type_supports_target_region` は 2025 行、`iterator_instance_function` は 2065 行、`Vec.__push_mut` の許可の一覧は 2981〜2983 行）。
6. lending の反復子の検査のラムダには、仮引数の型を書きました（`\(v: ref (ref i64)) -> …`）。書かないと、既存の型推論の制限で `E1005`（`'deref' requires a reference`）になります。

### 確かめていないこと

- T2（`cargo nextest run --locked --workspace`、`cargo clippy --workspace --all-targets`、`node scripts/check-pr-ready.mjs`、`node scripts/gen-docs.mjs --check`）は PW08 の統合時に回します。
- Linux・Windows での実行（CI）と、`benchmarks/run-apps.mjs`・`benchmarks/run-algorithm.mjs` の計測。
- `Tsuzuri-Reference` の 2 ページと診断のページの更新（統合時）。
- Phase 4 が、実行した suite（`suite_ownership` の全体、`suite_frontend` の `diagnostics::`・`diagnostic_kinds::`・`diagnostic_v2::`、`suite_stdlib` の `iteration_protocol::`・`std_examples::`、`suite_tooling` の所有権の診断を出す LSP の検査）の外の検査の期待値を変えるかどうか（T2 の全体の実行で確かめます）。

### 独立した健全性レビュー（2026-12-18）

実装者と別のレビュー担当が、Phase 1〜3 の版（`254e59d7`）のコンパイラを変更前のコンパイラと比べ、健全でないプログラムが受理される形を探しました。Phase 4 は診断の位置だけを変え、受理する範囲を変えないので、対象にしていません。

- 結果: 不具合は見つかりませんでした。受理されるプログラムに、借用元より長く生きる参照、生きている間に書き換えか解放をされる記憶域を指す参照、同時に生きる 2 つの排他借用はありませんでした。
- lending の反復子: 324 の形がすべて `E1013`・`E1014` で拒否されました。264 の形は、3 つの lending の反復子（インラインの `[i64; 2]`、ヒープの配列、所有する `Vec`）、11 のアダプタの重ね方（なし、`take`、`skip`、`step_by`、`map`、`filter`、`filter_map`、両側の `chain`、`take` と `skip`、`map` と `filter`）、8 つの消費関数（`last`、`find`、`nth`、`to_vec`、`to_array`、`collect_into`、参照を累積する `fold`、2 回の `Iter.next`）の組み合わせです。残りの 60 は `Iter.zip` の形（lending の反復子が 1 つ目、2 つ目、入れ子）です。
- 既存の拒否: `c19_borrowed_value_iterators_enforce_lifetimes_exclusivity_and_lending` の 12 の拒否は、変更の前後で同じコードでした。
- 自身の記憶域を貸しながら `{a r}` の契約を得ようとする形（`'t` のフィールドの `ref self.buf` を返す総称の反復子、総称のインスタンスでクラスのメソッドを経由する形、所有する `Rc` の中を指す参照を返す `{a r}` の関数、自身を指すレコード）は、特殊化した本文の `check_result` ですべて拒否されました。
- 元データの書き換え（配列の再代入、`Vec.clear_mut`・`Vec.push_mut` の再確保、`Rc` の置き換え）と持ち出し（ブロックの外、closure・レコード・tzroutine での捕捉、借用した一時値、反復子を捕捉する `Iter.fold` のコールバック）は、アダプタ、`two_w`・`one_w`、名前付きリージョンの包み関数の上で、すべて拒否されました。`collect_into` の出力が元より長く生きる形、出力が生きている間の元の書き換え、出力から出力自身への格納、仮引数越しの局所の借用の格納も拒否されました。
- 実行: 要素がアダプタより長く生きる形と、要素が生きている間にアダプタを置き換えるかムーブする形（間でスタックを上書きする呼び出しを含む）は、native と wasm32 の `-O0`・`-O3` で、手で計算した値（15、1012、15、14、39、202、3、6）になりました。
- 軽微な指摘が 2 件あり、どちらも直しました。
  1. `tests/borrowed_records.rs` の、総称関数が lending の反復子の要素を 2 つ同時に持つ行が、どの反復子でも `E1014` になる `two` を使っていて、拒否の理由が lending であることを確かめていなかった。lending でない反復子を受理する `two_w` に替えました（このコミット）。
  2. `docs/language/05-control-and-expressions.md` の C19 の箇条が、自身の `ref mut` の仮引数越しに `Iterator.next` を 2 回呼ぶ総称関数でも分離が成り立つと書いていた。実際は、反復子の種類によらず `E1014` になります（`pop_contents_value` の探索が、仮引数の外部の loan まで進まないため。変更前からある制限です）。文は GA35 のコミットで直し、制限を直す作業は [GA48](../GA48-reference-parameter-iterator-next-twice-fails-with-e1014.md) にしました。

### Copilot のレビュー（PR #342）

- 1 回目: パイプラインの形（`lend |> Iter.last`）で使う std の関数の所有権のエラーが、std の行に残っていた。特殊化の後もパイプラインは `E::Binary(BinaryOp::Pipe, …)` のままで、Phase 4 の `first_call` が `E::Call` だけを探していたためである。`first_call` がパイプラインの右辺の関数（`piped_application`）も見て、パイプラインの式全体の位置を使うようにした。`tests/diagnostics.rs` の `ga27_ownership_error_in_std_instantiation_points_at_the_user_call` にパイプラインの形を足した（直す前のコンパイラでは `std/Iter.tz:810:5` だった）。`docs/language/07-diagnostics.md` に、パイプラインでは式全体の位置に出ることを書いた。
