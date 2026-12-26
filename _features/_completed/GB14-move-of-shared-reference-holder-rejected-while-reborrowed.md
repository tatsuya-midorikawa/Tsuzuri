# GB14: 同じ共有参照をほかの場所でも借りていると、その参照を持つ値を move できず、`parts = Vec.add text parts` のような安全なコードが `E1014` になる

| 項目 | 内容 |
| --- | --- |
| ID | GB14 |
| 分類 | 不具合（正しいプログラムの拒否。move の検査が、共有借用と排他借用を区別しない） |
| 優先度 | P2（参照を集める `Vec` や、文字列への参照を持つパーサーの状態を関数に渡す普通のコードが拒否される。誤ったコードは受理しない。順番を変えるなどの回避策がある） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 関連 | A28・A13・G86・C12 |
| 親 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（仕様が禁止していない move を受理する修正で、言語の意味も文書の約束も変えない） |
| 影響 | 共有参照を持つ `Copy` でない値（`Vec`、所有値を含むタプル・レコード・配列など）の move。借用検査の誤りなので、すべての経路とターゲットに共通 |
| 主な影響ファイル | `src/ownership/checker_body.rs`（`moved_while_reborrowed`、`read_through` のコメント）, `tests/borrowed_records.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def twice :: ref string -> i64 = \text ->
    let mut parts: Vec<ref string> = Vec.of_array [text]
    parts = Vec.add text parts
    Vec.len (ref parts)

def main :: unit -> i32 = \() ->
    let title = "ab"
    do! IO.puts (twice (ref title))
    0
```

- 実際の結果: 拒否されます。プログラムに排他参照はありません。

```text
$ tsuzuri check Main.tz
./Main.tz:3:26: error[E1014]: cannot move an exclusive reference while it is reborrowed
  3 |     parts = Vec.add text parts
    |                          ^
```

- 期待する結果と根拠: 受理され、`2` を出力するはずです。`docs/language/03-types-and-memory.md` の「呼び出し引数の暗黙の借用」は、「共有借用（`ref T`）は同一の所有対象に対して同時に複数発行して並行参照することが可能」と書き、再借用中の move を禁じる文の対象は「元の排他参照自身」です。共有参照を持つ値の move を禁じる文はありません。
  同じ仕事をする次の形は、今も受理されて `2` を出力します: `Vec.empty()` から始めて `Vec.add text parts` を 2 回呼ぶ。`Vec.push_mut text (ref mut parts)` を使う。
- 原因（行番号は HEAD `53d32133` のもの）: `src/ownership/checker_body.rs` の `moved_while_reborrowed`（1515〜1522 行）は、move する値が持つ借用（loan）のどれかを親に持つ、生きている loan があれば、必ず `E1014` にします。その loan が排他かどうか（`Loan::mutable`）を見ません。
  `Vec.of_array [text]` は `text` の loan をそのまま持ちます。`Vec.add` の 1 つ目の引数として貸した `text` は、その loan を親に持つ再借用です。そのため、2 つ目の引数 `parts` を move できません。
  移動する場所そのものが借用中かどうかは、その前の `access`（`Use::Consume`）が調べます。呼び出し元は `read_places`（7246 行）とレコード更新の `read_record_update_base`（1330 行）の 2 か所です。
- 同じ原因のほかの形: 次の 4 つの関数も、`pair`・`state`・`words`・`second` の move で同じ `E1014` になります。直した後の出力は `5 5 2 2` のはずです【推定】。

```text
record Cursor { r } { text: ref { r } string, word: string }

def width :: ref string -> own (ref string * string) -> i64 = \text pair -> match ref pair with | (a, b) -> text.length + a.length + b.length

def step :: ref string -> own Cursor -> i64 = \text cursor -> text.length + cursor.word.length

def tuple :: ref string -> i64 = \text ->
    let pair = (text, "x")
    width text pair

def cursor :: ref string -> i64 = \text ->
    let state = Cursor { text: text, word: "xyz" }
    step text state

def repeated :: ref string -> i64 = \text ->
    let words: Vec<ref string> = Vec.of_array [text]
    let twice: Vec<ref string> = Vec.add words[0] words
    Vec.len (ref twice)

def shared_view :: ref string -> i64 = \text ->
    let first: Vec<ref string> = Vec.of_array [text]
    let second: Vec<ref string> = Vec.of_array [text]
    let view = ref first
    let moved = second
    Vec.len view + Vec.len (ref moved)

def main :: unit -> i32 = \() ->
    let title = "ab"
    do! IO.puts $"{tuple (ref title)} {cursor (ref title)} {repeated (ref title)} {shared_view (ref title)}"
    0
```

  所有値を含むタプルの配列（`[(text, "x")]`）の move と、排他参照も一緒に持つ値の move も同じです。後者の例は次のタプル代入で、`late` への排他参照を取り出すところで拒否されます（診断は誤って 1:1 を指します。位置の誤りは GD44 で直します）。

```text
def count :: ref string -> ref string -> i64 = \first second ->
    let mut early = 0i64
    let mut late = 0i64
    let head = ref second
    let mut text = first
    let mut slot = ref mut early
    deref slot = text.length
    (text, slot) = (second, ref mut late)
    deref slot = text.length
    early * 100 + late * 10 + head.length

def main :: unit -> i32 = \() ->
    do! IO.puts $"{count "abc" "defgh"}"
    0
```

- 見つけ方: 所有者 1〜2 個、共有参照と排他参照、`Vec<ref i64>` を使う短いプログラムを Lean 4 で列挙しました（所有者 1 個・6 文の 3,176,373 個と、2 個・5 文の 1,082,386 個）。今の規則は誤ったプログラムを受理しませんが、安全なプログラムを 124,652 個と 25,724 個拒否します。排他の loan だけを比べる規則では、誤った受理は 0 個のまま、拒否は 23,912 個と 7,634 個に減ります。
  原因と、「進め方」1 の規則を選ぶ理由だけを取り出したモデルは、[GB14-appendix-model.md](GB14-appendix-model.md) にあります。

## 進め方

1. `moved_while_reborrowed` で、生きている loan の親と比べる `value.loans` を、次のどちらかに当たる loan だけに絞ります。
   - `self.loans[id].mutable` が真のもの。
   - 根が引数（`self.external` にある根。`usize::MAX - 根` が引数の ID）で、その引数の型が `reaches_exclusive` か `hides_environment` を満たすもの。型から中身が分からない値は、今と同じ扱いにする。

   2 つ目の条件が必要なのは、`external_loans` が、排他の印を参照・レコード・共用体の引数だけに付け、タプルなどの引数には付けない（659 行の `_ => (0, Vec::new())`）からです。`mutable` だけを見ると、受け入れ条件の `Slot` のプログラムが受理されます【推定】。
   タプルの引数の借用に排他の印がないことは、`exclusive_borrow_fields_preserve_exclusivity` の「A tuple parameter keeps its shared external loan」のプログラムが固定しているので、`external_loans` の印は変えません。
   move する値の型だけで決める案（型が排他参照に届かなければ受理する）は採りません。上のタプル代入が拒否されたまま残ります。
2. `read_through` のコメント（245〜249 行）の「a value that holds a loan that some active loan reborrows cannot move」を、直した規則に合わせます。診断の文言は、直した後は排他参照だけに出るので変えません。
3. 回帰テストを `tests/borrowed_records.rs` に足します。「現状」の 3 つのプログラムを受理して実行するテストと、`Slot` のプログラムを `move_reborrowed_exclusive_reference` で拒否するテストです。`exclusive_borrow_fields_preserve_exclusivity` と `a42_mutable_union_match_soundness_rejections` にある同じ診断の行は、変えずに通るはずです【推定】。
4. 言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

## 受け入れ条件

- [x] 「現状」の 3 つのプログラムが受理され、`-O0` と `-O3` で、順に `2`、`5 5 2 2`、`355` を出力する。
- [x] 次のプログラムが、今と同じく `set slot` の `slot`（8:9）の `E1014`（`cannot move an exclusive reference while it is reborrowed`）になる。

```text
record Slot { r } { value: ref mut { r } i64 }

def set :: own Slot -> unit = \slot -> deref slot.value = 5

def take :: own (Slot * string) -> i64 = \pair ->
    let (slot, name) = pair
    let held = ref (deref slot.value)
    set slot
    deref held + name.length

def main :: unit -> i32 = \() ->
    let mut n = 1
    do! IO.puts (take (Slot { value: ref mut n }, "x"))
    0
```

- [x] `def take :: own (ref mut i64) -> i64` の本体で、`let held = ref (deref r)` の後に `let other = r` と `deref other = 3` を書き、`deref held` を返す関数が、`let other = r` の同じ `E1014` のままである。
- [x] `cargo nextest run --locked --test suite_ownership` が通る。

## 対象外

- 排他参照も持つタプルの引数の中の、共有参照だけを再借用している間の move。引数の借用がどちらの参照のものかを区別しないので、今と同じく拒否する。
- 引数に受け取ったタプルの中の排他参照に書き込めないこと（`let (r, s) = pair` の後の `deref r = 3` が `E1014`）。同じ `external_loans` の印が関わる別の制限である。

## 実装と検証（2026-12-25）

- 実装した変更:
  - `src/ownership/checker_body.rs`: `moved_while_reborrowed` が、`Loan::mutable` が真の loan、または根が `self.external` にあり引数の型が不明・`reaches_exclusive`・`hides_environment` のいずれかに当たる loan だけを `active()` の親と比較するように変更（共有 loan のみなら確保なしで即座に `None` を返す）。`read_through` のコメントも更新。
  - `tests/borrowed_records.rs`: `gb14_move_shared_reference_holder_while_reborrowed` を追加（`twice`・`four_shapes`・`mixed_tuple_assign` の `-O0`・`-O3` 実行確認、`Slot` タプル引数および直接 `ref mut i64` 引数の `move_reborrowed_exclusive_reference` 拒否確認）。
  - `tests/types_ownership.rs`: 既存の `SelfView` 回帰テストが `{ r with view = ref r.text, text = "replaced" }` をそのままルートブロックの結果として返しており、意図しない `let outer = "outer"` の脱出（`E1013`）が混入していた。修正前は `moved_while_reborrowed` が共有 loan `outer` に対して誤って早期 `Err(E1014)` を返していたため `E1013` が隠れていた。修正後は `access_except` の `E1014`（`4:3`、`access conflicts with a live borrow`）が `self.recovered` に記録された上で `check_escape` の `E1013`（`4:1`）が先に返ったため、テストの期待値 `"E1014"` は変えず、テスト本体を `let _next = { r with view = ref r.text, text = "replaced" }\n0` に修正した。
- 実行したコマンドと結果:
  - `cargo fmt --all -- --check`: 成功
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 成功
  - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership`: `503 passed, 1 failed`（上記 `SelfView` のみ）、`tests/types_ownership.rs` 修正後の再実行 `partial_move_record_updates_enforce_ownership_borrows_and_a31`: `1 passed`
- 文書の更新: 不要（既存の言語仕様どおりの動作への修正）。
