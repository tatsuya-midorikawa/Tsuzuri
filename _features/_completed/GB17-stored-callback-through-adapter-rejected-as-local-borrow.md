# GB17: 引数をセルに保存する関数の部分適用をレコードのフィールドに入れて `hold.set f` と呼ぶと、局所値の借用を渡していないのに `E1013` で拒否される

| 項目 | 内容 |
| --- | --- |
| ID | GB17 |
| 分類 | 不具合（正しいプログラムの拒否。書き込みの事実の「参照」と「参照の先の中身」の取り違え） |
| 優先度 | P2（コールバックを登録する関数をレコードや型注釈付きの変数に入れるだけで拒否され、診断は利用者のコードにない「the lambda」を原因に挙げる。登録する関数の引数を `own` にすれば避けられる） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 関連 | A31・GA29 |
| 親 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 状態 | done |
| 起票 | 2026-12-23（借用検査に小さいプログラムを与えて仕様と比べる調査で見つけ、別の担当が最初から再現して原因を突き止めた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（仕様が受理する呼び出しを受理する修正で、言語の意味も文書の約束も変えない） |
| 影響 | 関数値の引数に局所値への参照を渡す本文（コンパイラが作るアダプターを含む）と、その参照の先の値を保存する関数の組み合わせ。最適化レベルとターゲットによらず、`tsuzuri check` で拒否される |
| 主な影響ファイル | `src/ownership.rs`（`Source`、`Arg`）, `src/ownership/checker_body.rs`（`record_higher`、`apply_facts_once`、`argument_part`、`store_key`）, `tests/rc.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
type F = unit -> i64
record Hold { set: F -> i64 }

// セルの中の関数を f に置き換える
def put :: ref Mutex<[F]> -> F -> i64 = \cell f ->
    Mutex.with_lock cell (\s -> Array.write 0 f (ref mut (deref s)[0..]))
    1

def get :: ref Mutex<[F]> -> i64 = \cell -> Mutex.with_lock cell (\s -> (deref s)[0] ())

def main :: unit -> i32 = \() ->
    let cell = Mutex.create [\() -> 0i64]
    let hold = Hold { set: put (ref cell) }
    let n = hold.set (\() -> 5i64)
    do! IO.puts $"{n} {get (ref cell)}"
    0
```

- 実際の結果:

```text
$ tsuzuri run Main.tz
./Main.tz:14:13: error[E1013]: cannot pass this function value here: the lambda passes it a borrow of a local value of its own, and the function value stores what it is given where the caller's data would outlive that value
  14 |     let n = hold.set (\() -> 5i64)
    |             ^
  help: pass a function value that does not store its argument, or make the callee pass an owned value
```

- 期待する結果と根拠: 受理され、`1 5` が出力されるはずです。`docs/language/03-types-and-memory.md` の「関数の結果が持つ借用」は、この診断を「本文が自分の局所値の借用を外部の書き込み先（`ref mut` の引数の先、呼び出し元から来たセル）へ格納すると、その位置で `E1013`（`store_local_borrow_through_reference`）です」と定めています。
  `put` が保存するのは関数値の複製で、局所値の借用ではありません。同じ節は、束縛した関数の事実を当てはめる呼び出しに「フィールドに持つレコードリテラルの要素・フィールドの呼び出しも同じ」を含めるので、フィールドを通した呼び出しは、`put (ref cell) (\() -> 5i64)` と同じ判定になるはずです。

- 同じ原因のほかの形: 再現プログラムの `main` の 2 行だけを変えた結果です。`apply`・`lend`・`via`・`copy_via` は次の定義で、`put_own` は `put` の 2 つ目の引数を `own F` にしたものです。

```text
def apply :: own (F -> i64) -> own F -> i64 = \g x -> g x
def lend :: own (ref F -> i64) -> own F -> i64 = \g x -> g (ref x)
def via :: own (ref F -> i64) -> F -> i64 = \k f -> k f
def copy_via :: own (F -> i64) -> F -> i64 = \k f -> k f
```

| 書き方 | 結果 |
| --- | --- |
| `let set: F -> i64 = put (ref cell)` と `set (\() -> 5i64)` | `E1013` |
| `let sets: [F -> i64] = [put (ref cell)]` と `sets[0] (\() -> 5i64)` | `E1013` |
| `(\() -> 5i64) \|> hold.set` | `E1013` |
| `apply hold.set (\() -> 5i64)` | `E1013`（「'apply' passes it …」） |
| `lend (put (ref cell)) (\() -> 5i64)` | `E1013`（「'lend' passes it …」） |
| `lend (via (put (ref cell))) (\() -> 5i64)`（受け取った参照をそのまま渡す関数を挟む） | `E1013`（「'lend' passes it …」） |
| `lend (copy_via (put_own (ref cell))) (\() -> 5i64)`（参照の先の値の複製を渡す関数を挟む） | `E1013`（「'lend' passes it …」） |
| `put (ref cell) (\() -> 5i64)` | 受理、`1 5` |
| `let set = put (ref cell)`（型注釈なし）と `set (\() -> 5i64)` | 受理、`1 5` |
| `let set = hold.set` と `set (\() -> 5i64)` | 受理、`1 5` |
| `put` の 2 つ目の引数を `own F` にして、`hold.set (\() -> 5i64)` | 受理、`1 5` |

- 原因（行番号は HEAD `53d32133` のもの）:
  1. `put` の 2 つ目の引数は読み取りの引数なので、関数値としての型は `ref F -> i64` です。フィールドの型 `F -> i64` に合わせるため、`Checker::callback_adapter`（`src/check/checker_expr.rs` の 10249 行）が、`\x -> f (ref x)` に当たるラムダで包みます。診断の「the lambda」はこれです。`lend` は、同じ本文を利用者が書いた形です。
  2. 所有権検査は、このラムダの `f (ref x)` を `Checker::record_higher`（`src/ownership/checker_body.rs` の 6310 行）で「仮引数 `f` を、局所値への参照で呼ぶ」と記録します。`record_higher` は引数の `Part::Value`（参照そのもの）だけを `source_of`（4692 行）に渡すので、`Source` には `local: true` だけが残ります。参照の先の `x` が仮引数で、`x` が持つ借用は呼び出し元のものであることは、記録されません。
  3. 呼び出し側の `apply_facts_once` は、`f` を `put` に置き換えて `put` の事実を当てはめます。`put` の事実は `(1, Part::Contents, 0)`、つまり「引数 1 の参照の先の中身を、引数 0 の先へ保存する」です。しかし 5791 行の `if source.local && target.external` は `part` を見ないので、保存されない参照 `ref x` が局所値の借用であることを理由にエラーを出します。`stores.hidden` を処理する 5959 行の `if source.local` も同じです。`stores.calls` を処理する 6044 行も `part` を見ずに `local` を次の呼び出しへ伝えるので、`copy_via` のように中身の複製だけを渡す関数を挟んでも拒否されます。

  直接の呼び出しと `own F` の形が受理されるのは、アダプターが作られないからです。`let set = hold.set` の形では、検査は `set` の本体を知らず、引数が持つ借用だけを保存する規則（`apply_opaque`）を使います。

- 見つけ方: 関数値の作り方と呼び出し方を変えたプログラムを `tsuzuri check` に渡し、同じ意味の書き方で判定が違うものを探しました。モデルの反例ではないので、付録はありません。

## 進め方

1. 関数値の仮引数を参照の引数で呼ぶとき、参照の先の値が持つ借用の来歴も記録します。
   - `Source` に、参照の先の中身の来歴（仮引数と `Part` の集合）を持つフィールドを足す。`record_higher` は、参照の引数のすべてについて、`source_of(&self.argument_part(argument, Part::Contents))` で求める。`source.local` が真の引数だけに限ると、`via` の `k f` に中身の来歴がなく、`lend (via …)` の形が拒否されたまま残る。`source_of` に渡す前に、6331 行の `passed` と同じく `expand_shares` を通す（中身が `Rc`・`Arc` のブロックを共有する場合に、後からの格納を追うため）。中身が局所値の借用を持つとき（この結果も `local`）は、「不明」とする。
   - `Arg` にも、中身の値を持つ `Option<Value>` のフィールドを足す。`apply_facts_once` の `stores.calls` のループ（5987 行から）が、来歴の仮引数を呼び出し側の引数に置き換えて作る。置き換える引数の `local` が真で、中身の値がないか「不明」なら、これも「不明」にする。`argument_part` は、`Part::Contents` を求められたとき、このフィールドがあればその値を返す。
   - 同じループの 6044 行で `local` を伝える条件を、`part` が `Part::Value` のときと、その引数の中身が「不明」のときだけにする。
   - 5791 行と 5959 行の判定を、`part` が `Part::Value` のときと、中身が「不明」のときだけエラーにする。`source.overwritten` が真の引数（関数が後で書き換える場所への参照）は、`part` によらず今のままエラーにする。
   - `store_key`（5656 行）に、足したフィールドの値を入れる。入れないと、中身だけが違う 2 つの呼び出しの片方が検査されない。
2. **5791 行の条件に `part == Part::Value` を足すだけの修正は誤りです。** 再現を確かめた担当がソースの複製で試すと、再現プログラムは受理されましたが、受け入れ条件の `dangling`（解放した配列を後で読む形）も受理されました。中身の来歴がないので、`x` が持つ借用がどこにも足されないためです。
3. 本体が見えない関数値を扱う `apply_opaque` の `operand.local` の判定（6725 行）は変えません。参照そのものを保存するかもしれないからです。
4. 回帰テストを `tests/rc.rs` に足します。受理する形は、再現プログラムと上の表の 7 つの `E1013` の形です。拒否する形は、受け入れ条件の 4 つです。
5. `docs/architecture/04-ownership-and-lowering.md` の `StoreFacts` の説明（`HigherOrderCall` と `Source` の項目）に、中身の来歴を足し、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

【推定】手順 1 の規則では、表の 7 つの `E1013` の形がすべて受理され、`dangling` は、`own F` を取る関数の場合と同じ「assignment lets a reference outlive its owner」の `E1013` になります。

## 受け入れ条件

- [x] `Main.tz` が `tsuzuri run` の `-O0`・`-O3`・`--backend fast` で `1 5` を出力する。
- [x] 表の `E1013` の 7 つの形が受理され、どれも `1 5` を出力する。今受理される 4 つの形の結果は変わらない。
- [x] 次の 4 つは、修正の後も `E1013` で拒否される。1 つ目は再現プログラムの 14 行目を置き換えたもの、2 つ目と 3 つ目は、表の定義を足して 13・14 行目を置き換えたもので、4 つ目は、定義を足して 13・14 行目を `let n = make_bad (put (ref cell))` に置き換えたもの。

```text
// dangling: セルに、ブロックの終わりで解放される xs の借用が残る
let n = { let xs = [7i64, 8]; let view = ref xs; hold.set (\() -> view[1]) }

// lend を通した同じ形
let n = { let xs = [7i64, 8]; let view = ref xs; lend (put (ref cell)) (\() -> view[1]) }

// via を挟んだ同じ形
let n = { let xs = [7i64, 8]; let view = ref xs; lend (via (put (ref cell))) (\() -> view[1]) }

// 参照の先の中身が、呼び出し先の局所値の借用を持つ
def make_bad :: own (ref F -> i64) -> i64 = \g -> { let xs = [7i64, 8]; let v = ref xs; let x = \() -> v[1]; g (ref x) }
```

- [x] `cargo nextest run --locked --test suite_ownership` が通る。`store_local_borrow_through_reference` を期待する今の項目（`tests/rc.rs`、`tests/parameter_conventions.rs`）の期待値は変えない。

## 対象外

- `own F` を取る関数と読み取りの引数の関数で、アダプターを作らずに済ませる変更。
- `store_key` に今あるフラグの漏れは、GC46 で直す。同じ関数を変えるので、1 つずつマージする。

## 実装と検証（2026-12-25）

- 修正前の HEAD `a08269ef` での再現確認（重要な発見）:
  - GD22 が導入した `contents_from_outer: bool` により、再現プログラムと表の上位 6 件は受理されるようになっていたが、**`copy_via` の形（`t7_lend_copy_via`）は依然として `E1013` で拒否され、さらに `bad1_dangling`・`bad2_lend`・`bad3_via` の 3 件が誤って受理される（use-after-free）健全性の欠陥が生じていた**。`contents_from_outer` が参照先の中身の来歴（`parameters`）を保存せずに `local` 判定だけを抑止していたためである。
- 実装した変更:
  - `src/ownership.rs`: `contents_from_outer: bool` を `Source::contents: Option<BTreeSet<(usize, Part)>>` および `Arg::contents: Option<Value>` に置き換え、`StoreArgKey` に `contents: Option<StoreValueKey>` を追加（`flags` から bit 13 を削除）。
  - `src/ownership/checker_body.rs`:
    - `record_higher`: `argument.lent` が真のすべての引数について、`argument_part(argument, Part::Contents)` を `expand_shares` に通して `source_of` を取り、`!csrc.local && !csrc.overwritten` のときに `Some(csrc.parameters)` を記録（それ以外は `None`）。
    - `apply_higher_call`: `source.contents` の仮引数を呼び出し側引数へ置換して `Arg::contents` を構築し（`overwritten` または `local` で中身が不明な場合は `None`）、`source.parameters` ループでは `part == Part::Contents && argument.contents.is_some()` のときに `local` を伝播しない。
    - `argument_part`: `part == Part::Contents` かつ `argument.contents` が `Some(contents)` のときはそれを返す。
    - `apply_facts_once`: `stores.stores` と `stores.hidden` の両方で `source.local && (part == Part::Value || source.overwritten || source.contents.is_none())` に変更。
    - `store_key`: `contents` を `StoreArgKey` に含める。
  - `docs/architecture/04-ownership-and-lowering.md`: `StoreFacts` の `HigherOrderCall`／`Source` 説明に `Source::contents`・`Arg::contents` を追記（`docs/architecture.md` の再生成と `gen-docs.mjs --check` は列車統合時に実行）。
  - `tests/rc.rs`: `gb17_stored_callback_through_adapter_tracks_contents_provenance` を追加（受理 12 ケース: `Main.tz` の `-O0`・`-O3`・`--backend fast` および表の全 11 ケース、拒否 4 ケース: `dangling`・`dangling_lend`・`dangling_via`・`make_bad` の `E1013`）。
- 実行したコマンドと結果:
  - `cargo fmt --all -- --check`: 成功
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 成功
  - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership --profile ci`: `505 passed (4 slow), 1 skipped`（`tests/rc.rs`・`tests/parameter_conventions.rs`・`tests/mutable_slices.rs` の GD22 テストを含む）
- 文書の更新: `docs/architecture/04-ownership-and-lowering.md` のみ（`docs/language.md` および `tsuzuri-docs` は既存の仕様どおりのため不要）。
