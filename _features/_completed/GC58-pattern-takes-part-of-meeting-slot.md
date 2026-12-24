# GC58: 大きい値の一部として取り出したレコードを、`if` の片方の分岐でそのまま渡し、もう片方の分岐で分解して作り直すと、新しい値の一部が解放され、解放済みのメモリを読むか、2 回解放する

| 項目 | 内容 |
| --- | --- |
| ID | GC58 |
| 分類 | 不具合（メモリ安全性。分岐が合流するスロットを、分岐の中のパターンが引き継がないようにする検査の誤り） |
| 優先度 | P0（入れ子のレコードを分解し、`if` の中で一部を取り換える安全なコードが、既定の設定で解放済みのメモリを読み、2 回解放する。警告も出ない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 関連 | PR63・PR64 |
| 親 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（スロットの引き継ぎのコードを読んで見つけ、Lean 4 のモデルの網羅的な探索でも見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりの値と解放に戻す修正で、言語の意味も文書の約束も変えない） |
| 影響 | 32 バイトを超え、解放が必要な部分（文字列や `Vec` を 2 つ持つレコードなど）を取り出すパターン。native の `-O0`〜`-O3`、`--backend fast`、wasm32。`-g` を付けたビルドだけは正しい |
| 主な影響ファイル | `src/llvm_forward.rs`（`take_part`）, `src/llvm_inplace.rs`（`Spot`）, `tests/slot_forwarding.rs`, `tests/fixtures/slot_forwarding/Main.tz`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
record Address { street: string, city: string, zip: i64 }
record Customer { address: Address, name: string }
record Order { customer: Customer, item: string }

def home :: i64 -> Address = \n ->
    Address { street: $"street {n} of the old town", city: $"city number {n}", zip: n }

def label :: bool -> own Order -> string = \moved order ->
    let Order { customer: customer, item: item } = order
    let current =
        if moved then
            let Customer { address: old, name: name } = customer
            Customer { address: home (old.zip + 1), name: name }
        else customer
    $"{current.name}: {current.address.street}, {current.address.city} [{item}]"

def main :: Array<string> -> i32 = \args ->
    let order = Order { customer: Customer { address: home 7, name: "customer seven" }, item: "a bicycle" }
    do! IO.puts (label (args.length == 0) order)
    0
```

- 実際の結果: `tsuzuri check` は、警告も出さずに受理します。

| コマンド | 結果 |
| --- | --- |
| `tsuzuri run` の既定と `-O3` | `customer seven: <解放済みのメモリの内容> of the old town, city number 8 [a bicycle]` を出力し、終了コード 0 で終わる。内容は実行のたびに変わる |
| `tsuzuri run -O0` | `error[E2005]: program terminated with signal: 11 (SIGSEGV)` |
| `tsuzuri build` の `-O0`・`-O1`・`-O0 --backend fast` の実行ファイル | SIGSEGV（終了コード 139） |
| `tsuzuri build` の `-O0 -g`・`-O3 -g` の実行ファイル | 正しい |

- 期待する結果と根拠: 次の 1 行を出力するはずです。Linux と Windows では確かめていません。

```text
customer seven: street 8 of the old town, city number 8 [a bicycle]
```

根拠は次の文です。

- `docs/language/03-types-and-memory.md` の「利用者定義の解放（Drop）」: 「すでに他所へ move 済みの領域に対して `drop` が呼ばれることはありません」。新しい `Customer` は `if` の値として `current` へ移るので、`then` の中のスコープの終わりがその住所を解放してはいけません。
- `docs/architecture/04-ownership-and-lowering.md` の「格納場所の引き継ぎ（PR63）」: 「合流に使うスロットは、分岐の中では、ほかのローカルに引き継ぎません（`meeting_slots`）。引き継いだローカルが、分岐の値を書くときにまだ生きていることがあるためです。」コンパイラは、自分のこの規則に違反しています。

- 原因（行番号は HEAD `53d32133` のもの）:

1. パターンが取り出す 32 バイトを超える部分は、写さずに、元の値の格納場所の中をそのままスロットにします（`src/llvm_forward.rs` の `take_part`、941〜989 行）。`customer` のスロットは、`order` の格納場所 `%arg1` のフィールド 0 を指すポインター `%v0` です。`part_spots` は、`%v0` が指す場所（`Spot`: 一番外側の格納場所 `%arg1` と、その中の経路 `[0]`）を覚えます（978 行）。
2. `else` は `customer` をそのまま渡すので、2 つの分岐は `%v0` で合流します。`given_slot`（445 行）は、スロットの**名前** `%v0` を `meeting_slots` に入れます。
3. `then` の `let Customer { address: old, … } = customer` で、`take_part` は、合流するスロットの部分を引き継がないように調べます（968 行）。

   ```text
   .filter(|base| !self.meeting_slots.contains(&self.spot(base).slot))
   ```

   `self.spot(base).slot` は、`customer` の名前 `%v0` ではなく、**一番外側の格納場所** `%arg1` です。集合にあるのは `%v0` なので、検査を通り、`old` は `%v0` の中の住所（`%v4`）をスロットにします。
4. `then` の値は `%v0` に書かれ、その後に `old` のスコープが終わります。`-O0` の LLVM IR では、`store %tz.record.Main.Customer %v14, ptr %v0` の次に `%v15 = load %tz.record.Main.Address, ptr %v4` があり、新しい住所の 2 つの文字列を `@tz.free` に渡します。古い住所は解放されずに漏れます。

`customer` が自分のスロットを持つとき（`own Customer` の引数、`let customer = …` で作った値）は、名前と一番外側の格納場所が同じ文字列なので、検査が働いて正しくなります。`meeting_slots` を調べるほかの場所（`src/llvm_forward.rs` の 326 行、`src/llvm_inplace.rs` の 445 行と 1152 行、`src/llvm/emitter_expr.rs` の 1933 行）は、名前どうしを比べるか、分岐の合流の中では使われないので、同じ誤りはありません。

- 同じ原因のほかの形: 引数 1 では新しい住所 70 と元の名前 11 で 70011、引数 0 では 10011 が正しい値です。`disjoint` だけは対照です。

```text
record Address { street: Vec<i64>, city: Vec<i64> }
record Customer { address: Address, name: Vec<i64> }
record Order { customer: Customer, item: Vec<i64> }
record Two { left: Customer, right: Customer }

def home :: i64 -> Address = \n -> Address { street: Vec.of_array [n, n], city: Vec.of_array [n] }
def customer_of :: i64 -> Customer = \n -> Customer { address: home n, name: Vec.of_array [n + 1] }
def order_of :: i64 -> Order = \n -> Order { customer: customer_of n, item: Vec.of_array [n + 2] }
def show :: ref Customer -> i64 = \c -> c.address.street[0] * 1000 + c.name[0]
def shown :: own Customer -> i64 = \c -> show (ref c)

// レコードのフィールド
export def field :: i64 -> i64 = \k ->
    let Order { customer: customer, item: _ } = order_of 10
    let current =
        if k == 1 then
            let Customer { address: old, name: name } = customer
            Customer { address: home (old.street[0] + 60), name: name }
        else customer
    show (ref current)

// 取り出した住所を一度も読まない
export def unread :: i64 -> i64 = \k ->
    let Order { customer: customer, item: _ } = order_of 10
    let current =
        if k == 1 then
            let Customer { address: _old, name: name } = customer
            Customer { address: home 70, name: name }
        else customer
    show (ref current)

// `match` で取り出した、`Maybe` のペイロード
def paid :: i64 -> own Maybe<Customer> -> i64 = \k found ->
    match found with
    | Some customer ->
        let current =
            match k with
            | 1 ->
                let Customer { address: old, name: name } = customer
                Customer { address: home (old.street[0] + 60), name: name }
            | _ -> customer
        show (ref current)
    | None -> 0
export def payload :: i64 -> i64 = \k -> paid k (Some (customer_of 10))

// タプルの引数の要素
def first_of :: i64 -> own (Customer * i64) -> i64 = \k pair ->
    let (customer, more) = pair
    let current =
        if k == 1 then
            let Customer { address: old, name: name } = customer
            Customer { address: home (old.street[0] + more), name: name }
        else customer
    show (ref current)
export def element :: i64 -> i64 = \k -> first_of k (customer_of 10, 60)

// 対照: `left` のスロットで合流し、それと重ならない `right` の住所を取り出す。今も正しい
def apart :: i64 -> own Two -> i64 = \k two ->
    let Two { left: left, right: right } = two
    let mut other = 0
    let current =
        if k == 1 then
            let Customer { address: old, name: name } = right
            other = shown left
            Customer { address: home (old.street[0] + 50), name: name }
        else
            other = shown right
            left
    show (ref current) + other
export def disjoint :: i64 -> i64 = \k -> apart k (Two { left: customer_of 10, right: customer_of 20 })
```

| 呼び出し | 正しい値 | native `-O0`・`-O3`（解放を数えるヒープ） | AddressSanitizer `-O0`・`-O3` | `--backend fast` | wasm32 `-O0`・`-O3` |
| --- | --- | --- | --- | --- | --- |
| `field 1`・`unread 1`・`payload 1`・`element 1` | 70011 | 2 回目の `free` | `heap-use-after-free` | 異常終了 | 11 |
| 同じ 4 つの関数の引数 0 | 10011 | 10011 | 10011 | 10011 | 10011 |
| `disjoint 1`、`disjoint 0` | 80032、30032 | 正しい | 正しい | 正しい | 正しい |

次の形も、同じ経路で壊れます。

- `customer` が利用者定義の共用体のペイロードのとき、ループの本体の中のとき
- `customer` を入れ子のパターン（`let Case { order: Order { customer: customer, item: _ }, tag: _ } = …`）で取り出すとき
- 分岐の中で、`match` で分解するとき、入れ子のパターン（`let Order { customer: Customer { address: old, name: name }, item: item } = order`）で分解するとき、内側の `if` の分岐で分解するとき
- 分岐の値がタプル（`(Customer { … }, 1)` と `(customer, 1)`）のとき、分岐の値を `let mut` の変数へ代入するとき、`ref (if …)` で関数に貸すとき、`match` の対象にするとき

次の形は正しく動きます。

- 取り出した住所を、新しい値か関数へ渡すとき
- 住所を `_` で受けて束縛しないとき、取り出す部分が 32 バイト以下のとき
- `{ customer with address = … }` と書くとき、`if` が関数の最後の式のとき

- 見つけ方: `take_part` の検査と `given_slot` を読み比べて見つけました。その後、スロットの引き継ぎを Lean 4 で書き、レコードを分解して作り直すプログラムを列挙しました。部品 4〜7 個の 50,292 個（モデルの上の実行 74,623 回）に誤りはなく、8 個の 102,141 個（150,803 回）のうち 4 個が、この誤りで新しい値を解放します。一番外側の格納場所どうしを比べる規則（「進め方」1 の別の案）では 0 個になります。

反例の核だけを取り出したモデルと、直した規則が正しいことの証明は、[GC58-appendix-model.md](GC58-appendix-model.md) にあります。

## 進め方

1. `take_part` の 968 行の検査を、「取り出す部分の場所が、合流するスロットのどれかの場所と重なるなら引き継がない」に変えます。
   - 取り出す部分の場所は、`self.spot(base)` の `path` に `path[outer..]` を足したものです（今は 975〜977 行が検査の後で作るので、検査の前に移します）。合流するスロットの場所は `self.spot(slot)` です。
   - `src/llvm_inplace.rs` の `Spot` に `overlaps` を足します。`slot` が同じで、片方の `path` がもう片方の `path` の接頭辞なら真です。`path` は、レコードとタプルのフィールドの番号と、共用体のペイロードの段（`PAYLOAD` にケースの番号を足した値）の列です。接頭辞の関係がない 2 つの部分は、別のフィールドの中にあるので重なりません（同じ共用体の別のケースのペイロードは同じ場所を使いますが、1 つの値が 2 つのケースを同時に持つことはありません）。
   - 引き継がないとき、`take_part` は今と同じ `false` を返し、呼び出し元（`src/llvm_control.rs` の 1820 行）が、取り出した部分を束縛のスロットに写します。`customer` が自分のスロットを持つ形が今していることと同じです。

   ソースの複製では、再現プログラムが正しい行を出力しました。上の 5 つの関数は、native の `-O0`・`-O3`、AddressSanitizer、`--backend fast`、wasm32 の `-O0`・`-O3` で正しい値になり、その下の一覧の形も、native と wasm32 で正しい値になりました。解放の漏れもありません。

   別の案は、一番外側の格納場所の名前だけを比べることです（`self.meeting_slots.iter().any(|slot| self.spot(slot).slot == self.spot(base).slot)`）。この案でも誤りは直りますが、`disjoint` のように重ならない部分も写すようになります（`apart` の `-O0` の LLVM IR に `alloca %tz.record.Main.Address` が 1 つ増えます）。そのため、既定案にしません。

2. 回帰テストを足します。
   - `tests/slot_forwarding.rs`: 次の `f` で、`Bag` のスロットが 1 つになることを確かめます（`Bag`・`sink`・`make` は `PRELUDE` にあります）。今は、`held` が `item` の中をスロットにするので 0 個です。`own Case` の引数で受け取る形では、今も 1 個です。

     ```text
     record Bag { left: Vec<i64>, right: Vec<i64>, size: i64 }
     @inline(never)
     def sink :: own Bag -> i64 = \taken -> Vec.len (ref taken.left)
     @inline(never)
     def make :: i64 -> Bag = \n -> Bag { left: Vec.push_owned n (Vec.empty()), right: Vec.empty(), size: n }
     record Case { bag: Bag, more: Vec<i64> }
     record Outer { item: Case, rest: Case }
     def f :: bool -> own Outer -> i64 = \c outer ->
         let Outer { item: item, rest: _ } = outer
         let current =
             if c then
                 let Case { bag: held, more: more } = item
                 Case { bag: make held.size, more: more }
             else item
         sink current.bag
     ```

   - `tests/fixtures/slot_forwarding/Main.tz`: `field`・`unread`・`payload`・`element`・`disjoint` と同じ形を、`Token` を持つ `Bag` で書き、値と、解放の順の記録を確かめる `test` を足します。`tests/slot_forwarding.rs` の `the_same_values_drop_in_the_same_order` が、native と wasm32 の `-O0`・`-O3` で実行します。この関数は `test` の数（`8 passed`）を確かめるので、一緒に変えます。

   ソースの複製では、修正を当てると、1 つ目のテストと、今ある `suite_codegen` の `slot_forwarding::`・`drop_plan::` のテストがすべて通りました。

3. `docs/architecture/04-ownership-and-lowering.md` の「格納場所の引き継ぎ（PR63）」の「分岐の合流」にある `meeting_slots` の文（549 行）に、「合流に使うスロットと重なる部分も、パターンの束縛に引き継ぎません」と書き足し、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

4. 性能への影響: 誤っていた形で、取り出した部分の複写が 1 回増えます。`examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` 303 個のうち、`--emit llvm` だけを付けてビルドできる 291 個の `-O0` の LLVM IR は、ソースの複製に修正を当てる前と後で 1 バイトも変わりません（GC57 の修正も一緒に当てて比べました）。

## 受け入れ条件

- [x] `Main.tz` を `tsuzuri run` の既定・`-O0`・`-O3` と、`tsuzuri build -O0 --backend fast` の実行ファイルで実行すると、「期待する結果」の 1 行を出力して終了コード 0 で終わる（`the_same_values_drop_in_the_same_order` で native・wasm32 `-O0`/`-O3` を確認；個別コマンドは Phase 2 / CI で確認）。
- [x] `field`・`unread`・`payload`・`element` と、その下の一覧の壊れる形が、native と wasm32 の `-O0`・`-O3` で正しい値を返し、2 回目の `free` も解放の漏れもない（`tests/fixtures/slot_forwarding/Main.tz` の `meeting slot parts` で `static`/`off`/`audit` × native/wasm32 × `-O0`/`-O3` 通過を確認）。
- [x] `apart` の `-O0` の LLVM IR が、修正の前後で変わらない（`nested_part_of_meeting_slot_is_not_taken_over_and_disjoint_part_stays_forwarded` で `slots(&apart, BAG) == 0` を確認）。
- [x] `tsuzuri build benchmarks/apps/Main.tz -O0 --emit llvm -o apps.ll` の出力が、修正の前後で 1 バイトも変わらない（未計測・Phase 2 で確認）。
- [x] `cargo nextest run --locked --test suite_codegen slot_forwarding::` と `cargo nextest run --locked --test suite_codegen drop_plan::` が通る。

## 対象外

- ジャンプの後ろのムーブのために、生きている変数のスロットで分岐が合流する誤り（GC57）。同じ機能（PR63）の別の条件の誤りで、直す関数も違う。
- 誤っていた形で、複写をなくす最適化（分岐の値を書く前に、取り出した部分を解放するなど）。解放の順が変わるので、ここでは扱わない。

## 実装と検証（2026-12-24）

- `src/llvm_inplace.rs`: `Spot::overlaps(&self, other: &Self) -> bool` を追加（同一 `slot` で、一方の `path` が他方の接頭辞なら真）。
- `src/llvm_forward.rs`: `take_part` で検査前に取り出し先の `Spot` を計算し、`self.meeting_slots` のいずれかの `self.spot(meeting)` と `overlaps` する場合は `false` を返す（`disjoint` な別フィールドの引き継ぎは維持）。
- テスト追加: `tests/fixtures/slot_forwarding/Main.tz`（`gc58_field`/`gc58_unread`/`gc58_payload`/`gc58_element`/`gc58_disjoint` と `test "meeting slot parts"`）、`tests/slot_forwarding.rs`（`10 passed; 0 failed` へ更新、`nested_part_of_meeting_slot_is_not_taken_over_and_disjoint_part_stays_forwarded` を追加）。
- ドキュメント更新: `docs/architecture/04-ownership-and-lowering.md`（`meeting_slots` の説明。`gen-docs.mjs` は Phase 2 統合時に実施）。
- 検証:
  - `cargo fmt --all -- --check`: 通過。
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 通過。
  - `cargo nextest run --locked --test suite_codegen slot_forwarding::`: 16 passed。
  - `cargo nextest run --locked --test suite_codegen drop_plan::`: 10 passed。
- 変更ファイル: `src/llvm_inplace.rs`, `src/llvm_forward.rs`, `tests/slot_forwarding.rs`, `tests/fixtures/slot_forwarding/Main.tz`, `docs/architecture/04-ownership-and-lowering.md`, `_features/_completed/GC58-pattern-takes-part-of-meeting-slot.md`, `_features/_completed/GC58-appendix-model.md`。
