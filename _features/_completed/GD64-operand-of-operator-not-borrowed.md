# GD64: 参照か関数値を持つ型の `a == b` や `a + b` で、右のオペランドが `a` を move・代入・排他借用しても受理され、解放済みのメモリか書き換わった値を読む

| 項目 | 内容 |
| --- | --- |
| ID | GD64 |
| 分類 | 不具合（メモリ安全性。借用検査が左のオペランドの借用を記録しない） |
| 優先度 | P0（`ref` か関数値のフィールドを持つレコードを比較する 1 行が、警告なしに受理される。既定の設定で、解放済みのメモリを読んで間違った値を返す） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW13](../../_perfs/_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) |
| 関連 | A11・NC03・G88 |
| 親 | [PW13](../../_perfs/_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様が `E1014` と決めている形を拒否する修正で、言語の意味も文書の約束も変えない） |
| 影響 | 比較演算子 `==`・`!=`・`<`・`<=`・`>`・`>=` と、利用者が型クラスを実装した型の `+`・`-`・`*`・`/`・`%`・`**`。左のオペランドの型が、参照・関数値・`dyn` の借用を持つときに起きる（レコード・タプル・配列・リストの中に持つ場合を含む）。借用検査は最適化の前に 1 回だけ実行されるので、native と wasm32 のどの最適化レベルでも、`--backend fast` でも受理される |
| 主な影響ファイル | `src/ownership/checker_body.rs`（`eval_read_with_holder_guard`）, `tests/polymorphism.rs`, `tests/borrowed_arithmetic.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）: `==` の右のオペランド `tidy line` が、左のオペランドの `line` を move します。

```text
record Line { source: ref string, text: string }

instance Eq<Line> {
    fn eq a b = a.text == b.text
    fn ne a b = a.text != b.text
}

// `line` を消費し、前後の空白を除いた行を返す
def tidy :: own Line -> Line = \line ->
    Line { source: line.source, text: strdup (String.trim (ref line.text)) }

def main :: unit -> i32 = \() ->
    let source = "a source text that is longer than the inline buffer"
    let line = Line { source: ref source, text: strdup (ref source) }
    let same = line == tidy line
    do! IO.puts $"{same}"
    0
```

- 実際の結果: `tsuzuri check` は何も報告せず、終了コード 0 を返します。`tsuzuri run` の既定・`-O0`・`-O3`・`--backend fast` は、どれも `false` を出力します。2 つの `text` は同じ文字列なので、値も間違いです。`tidy line` が `line.text` を解放した後で、`eq` がそれを読みます。

```text
$ tsuzuri run Main.tz
false
```

次の 2 つの形は、同じ move を今も正しく `E1014` で拒否します。

  - `Line` から `source` のフィールドを消した `line == tidy line`（借用の始まりは `line`、違反の位置は `tidy line` の `line`）
  - `Line` はそのままで、`==` を関数の呼び出し `same line (tidy line)` に替えたもの（`def same :: Line -> Line -> bool = \a b -> a.text == b.text`）

- 期待する結果と根拠: `line == tidy line` は `E1014` で拒否されるはずです。
  - `docs/language/01-overview-and-declarations.md` の「関数のコンパイル時定数パラメーターと明示特殊化」: 「比較演算子 `==`、`!=`、`<`、`<=`、`>`、`>=` は、すべての型において非消費（non-consuming）の操作です。左辺から右辺の順序でメモリ上の場所を共有借用し」、「比較処理の実行中に同一のデータ所有者を move したり、置換したり、排他借用したりする操作は `E1014` エラーとなります。」
  - `docs/architecture/04-ownership-and-lowering.md` の「所有権」: 「関数引数などの一時的な借用であっても、後続のオペランド式の評価がすべて完了するまで安全に保持されます。」
  - 算術演算子にも、NC03 が同じ規則を決めています。`tests/borrowed_arithmetic.rs` の `borrowed_arithmetic_enforces_borrow_conflicts` は、`a + { a = b; a }` が `E1014` になることを、配列だけを持つレコードで確かめています。

- 原因（行番号は HEAD `53d32133` のもの）:

`src/ownership/checker_body.rs` の `E::Binary`（11433 行から）は、比較と、利用者の型の算術のオペランドを `Use::Read` で評価します。右のオペランドを評価する間、左のオペランドから得た借用を `held` と `operand_guards` に置きます。move・代入・排他借用は、そこにある借用と重なると `E1014` になります。

オペランドの借用は `read_places`（7116 行）が作りますが、返すものが型によって違います。

1. 借用を持てない型（`Type::carries_loans` が偽）では、読んだ場所そのものの借用を返します（7250〜7254 行）。
2. 借用を持てる型（`Type::carries_loans` が真）では、値の中に入っている借用だけを返します（7211〜7244 行）。`line` なら、`line.source` が指す `source` の借用です。`line` そのものの借用は作らず、場所を `last_read_places` に書くだけです（7216 行）。

2 の場所を借用にするのが `eval_read_with_holder_guard`（9627〜9647 行）です。しかし、その条件の `expr.ty.holds_exclusive_record(..)`（9637 行）は、排他参照を持つ型でしか真になりません。この関数は、G88 が排他参照のために足しました。共有参照・関数値・`dyn` の借用だけを持つ型は、1 にも `eval_read_with_holder_guard` にも当てはまらないので、左のオペランドの借用がどこにも残りません。

`carries_loans`（`src/check.rs` の 1087 行）は関数値でも真になるので、参照が 1 つもないレコードでも起きます。

- 同じ原因のほかの形: 次のプログラムは、今は全部受理されます。どの関数も `E1014` で拒否されるはずです。

```text
record Rule { name: string, accepts: i64 -> bool }

instance Eq<Rule> {
    fn eq a b = a.name == b.name
    fn ne a b = a.name != b.name
}

instance Ord<Rule> {
    fn lt a b = a.name < b.name
    fn le a b = a.name <= b.name
    fn gt a b = a.name > b.name
    fn ge a b = a.name >= b.name
}

instance Add<Rule> {
    fn add a b = Rule { name: $"{a.name}{b.name}", accepts: a.accepts }
}

record Entry { rule: Rule, count: i64 }

record Cursor { text: ref string, pos: i64 }

instance Eq<Cursor> {
    fn eq a b = a.pos == b.pos
    fn ne a b = a.pos != b.pos
}

def make :: i64 -> Rule = \n ->
    Rule { name: $"a rule name that is longer than the inline buffer {n}", accepts: \x -> x > 3 }

def rename :: own Rule -> Rule = \rule ->
    Rule { name: strdup (String.trim (ref rule.name)), accepts: rule.accepts }

// 空白を 1 つ読み飛ばして、新しい位置を返す
def skip :: ref mut Cursor -> Cursor = \c ->
    if c.pos < c.text.length && c.text[c.pos] == 32us then c.pos = c.pos + 1
    deref c

// 関数値のフィールドだけを持つレコード
export def equal :: i64 -> i64 = \n ->
    let rule = make n
    if rule == rename rule then 1 else 0

export def less_equal :: i64 -> i64 = \n ->
    let rule = make n
    if rule <= rename rule then 1 else 0

export def plus :: i64 -> i64 = \n ->
    let rule = make n
    let both = rule + rename rule
    if both.name == $"{(make n).name}{(make n).name}" then 1 else 0

// 組み込みの比較でも、要素が関数値か参照を持てば同じ
export def tuple :: i64 -> i64 = \n ->
    let pair = (make n, n)
    if pair == { let (r, k) = pair; (rename r, k) } then 1 else 0

export def array :: i64 -> i64 = \n ->
    let rules = [make n]
    if rules == { let _old = rules; [make n] } then 1 else 0

// 左のオペランドがフィールド。右のオペランドが代入する
export def field :: i64 -> i64 = \n ->
    let mut entry = Entry { rule: make n, count: 1 }
    if entry.rule == { entry.rule = make 7; make n } then 1 else 0

// 左のオペランドが参照の先
export def through_ref :: i64 -> i64 = \n ->
    let mut rule = make n
    let r = ref mut rule
    if deref r == { deref r = make 7; make n } then 1 else 0

// 左のオペランドが、配列か `Vec` の要素
export def element :: i64 -> i64 = \n ->
    let rules = [make n]
    if rules[0] == { let _old = rules; make n } then 1 else 0

export def vec_element :: i64 -> i64 = \n ->
    let mut rules = Vec.of_array [make n]
    if rules[0] == { for i in 0 ..< 40 do Vec.push (make i) rules; make n } then 1 else 0

// 左のオペランドが、関数が返した参照の先
def lend :: ref Rule -> ref Rule = \rule -> rule

export def lent :: i64 -> i64 = \n ->
    let rule = make n
    if deref (lend (ref rule)) == rename rule then 1 else 0

// 「位置が動かなくなるまで空白を読む」。右のオペランドが、左のオペランドを排他借用する
export def spaces :: i64 -> i64 = \_ ->
    let text = "   abc"
    let mut cur = Cursor { text: ref text, pos: 0 }
    while cur != skip (ref mut cur) do ()
    cur.pos

0
```

各関数に `1` を渡した結果です。どの比較も、左のオペランドを先に読めば等しいので、読む順序だけが問題なら `spaces` は 3、ほかは 1 になります。native と `--backend fast` の値は、11 個の関数を上から順に呼ぶ `main` を足し、`tsuzuri run` で実行したものです。`heap-use-after-free` の行の値は、解放済みのメモリに残っている内容で決まります。`less_equal` の native の 1 も、正しい値と偶然に一致しただけです。Linux と Windows では確かめていません。

| 関数 | native `-O0`・`-O3` | `--backend fast` | wasm32 `-O0`・`-O3` | AddressSanitizer |
| --- | --- | --- | --- | --- |
| `equal`・`plus`・`tuple`・`array`・`element`・`vec_element`・`lent` | 0 | 0 | 0 | `heap-use-after-free` |
| `less_equal` | 1 | 1 | 0 | `heap-use-after-free` |
| `field`・`through_ref` | 0 | 0 | 0 | 報告なし（代入した後の値を読む） |
| `spaces` | 1 | 1 | 1 | 報告なし（`skip` が動かした後の `cur` を、自分自身と比べる） |

同じ `Rule` を演算子のほかの書き方で貸す形は、今も `E1014` になります（関数の引数、`Eq.eq (ref rule) (ref (rename rule))`、文字列の補間、添字の対象、スライスの対象、`for` の対象、利用者の `Index`・`IndexMut`・`AddAssign`）。

- 見つけ方: 借用検査の規則と、所有権の仕様から書いたインタプリターを Lean 4 で書き、小さいプログラムを全部列挙して、受理されるのに解放済みか move 済みの値を読むものを探しました。比較の右のオペランドに文を置いた 12,250 個のうち 399 個が当てはまり、コンパイラもちょうどその 399 個を受理しました。比較を使わない 4,264,680 個には、1 つもありませんでした。反例の核だけを取り出したモデルは、[GD64-appendix-model.md](GD64-appendix-model.md) にあります。

## 進め方

1. `src/ownership/checker_body.rs` の `eval_read_with_holder_guard`（9637 行）の条件を `if Self::is_place(expr)` だけにし、`expr.ty.holds_exclusive_record(..)` を外します。直した後の規則は「場所のオペランドは、型によらず、式の残りのオペランドを評価する間、場所そのものを共有借用する」です。
   - `last_read_places` に場所が入るのは、`carries_loans` が真の型だけです。ほかの型は 1 の借用を今のまま使います。
   - 足した借用は `operand_guards` に入り、`E::Binary` の終わり（11576 行）と `eval_call` の終わり（10368 行）で捨てられるので、式の結果には残りません。
   - 同じ場所の `self.access(place, via, Use::Borrow, span)` も、すべての型で呼ばれるようになります。排他参照を持たない値では `check_reborrowed_holder`（2120 行）がすぐに戻るので、新しいエラーは増えません。
   - 比較と算術の演算子は、特殊化の後では `E::BorrowOperand` を引数にした `E::Call` になります。`E::BorrowOperand` も同じ関数を通る（10684 行）ので、直す場所は 1 つです。
2. `read_places` の 2 で、返す値に場所の借用を足す案は採りません。同じ結果を `match` の対象の記録（`src/ownership_control.rs` の `alias_source`）も使い、借用を持つ型ではその借用が消されない（1203〜1207 行）ので、アームの中で対象を使う正しいプログラムまで拒否されます【推定。この案は試していない】。
3. 回帰テストを足します。
   - `tests/polymorphism.rs` の `borrowed_comparisons_preserve_conflicts_and_source_borrow_rules`: `Main.tz` と、`plus` を除く 10 個の関数を `E1014`、「受け入れ条件」の `unaffected` を受理として書く。
   - `tests/borrowed_arithmetic.rs` の `borrowed_arithmetic_enforces_borrow_conflicts`: `plus` を `E1014` として書く。
4. 手順 1 の修正をソースの複製に当てた結果は次のとおりです。
   - `Main.tz` と 11 個の関数は、どれも `E1014` になります。`Main.tz` の診断は、2 つ目のメッセージまで `same line (tidy line)` と同じです。
   - 「見つけ方」の 12,250 個のうち、誤って受理される 399 個はすべて `E1014` になります。正しく受理される 9,758 個は、今と同じように受理されます。
   - 新しく拒否される正しいプログラムが 1 種類あります。`rule == (if n > 100 then return eat rule else make n)` のように、右のオペランドの `return` の中で左のオペランドを move する形です。関数を抜けるので解放済みの値は読みませんが、`E1014` になります。関数値のないレコードの比較と、関数の引数（`two rule (…)`）では、今も `E1014` です。
   - `cargo test --test suite_ownership`（487 個）と `--test suite_types polymorphism::`（44 個）が通ります。
   - `examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` 303 個のうち、`--emit llvm` だけを付けてビルドできる 291 個は、修正の後も受理され、`-O0` の LLVM IR は 1 バイトも変わりません。

言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

## 受け入れ条件

- [x] `tsuzuri check Main.tz` が、`line == tidy line` の `tidy line` の `line` の位置（15 行 29 列）の `E1014` で終わる（`tests/polymorphism.rs` の短縮版で `E1014` を確認。完全版 `Main.tz` でも直後に確認）。
- [x] `equal`・`less_equal`・`plus`・`tuple`・`array`・`field`・`through_ref`・`element`・`vec_element`・`lent`・`spaces` のどれか 1 つだけを残したプログラムも、`E1014` で終わる。
- [x] 左のオペランドを読むだけの式、ほかの場所を変える式、比較が終わった後の代入は、今と同じように受理される。次の `unaffected 123` が、native の `-O0`・`-O3`、`--backend fast`、wasm32 の `-O0`・`-O3` で 623 を返す（wasm32 は `tsuzuri test --target wasm32` で確認）。

```text
record Rule { name: string, accepts: i64 -> bool }

instance Eq<Rule> {
    fn eq a b = a.name == b.name
    fn ne a b = a.name != b.name
}

instance Add<Rule> {
    fn add a b = Rule { name: $"{a.name}{b.name}", accepts: a.accepts }
}

record Entry { rule: Rule, count: i64 }

def make :: i64 -> Rule = \n ->
    Rule { name: str n, accepts: \x -> x > 3 }

export def unaffected :: i64 -> i64 = \n ->
    let mut entry = Entry { rule: make n, count: 1 }
    let mut other = make 5
    let same = entry.rule == entry.rule
    let counted = entry.rule == { entry.count = 2; make n }
    let replaced = entry.rule != { other = make 7; other }
    let sum = entry.rule + entry.rule
    // 条件の比較が終われば、ループの本体で `last` を置き換えられる
    let mut last = make 0
    let mut rounds = 0
    while last != entry.rule do
        last = make (n - 2 + rounds)
        rounds = rounds + 1
    if same && counted && replaced then sum.name.length * 100 + entry.count * 10 + rounds else 0

0
```

- [x] `cargo nextest run --locked --test suite_types polymorphism::` と `cargo nextest run --locked --test suite_ownership` が通る（本レーンでは T1 として `polymorphism` 44 件と `borrowed_arithmetic` 5 件を確認済み。`suite_ownership` 全体とワークスペース全体の T2 は統合フェーズで実行します）。

## 対象外

- 演算子の `instance` が、貸されたオペランドの借用を別の値へ保存する形。借用の記録先が違う別の誤りなので、GB02 で直す。
- この型を `Maybe` か `Result` に入れた値の比較（`m == Some (make n)`）。左のオペランドを何も変えなくても `E1012`（`cannot move a non-Copy value out of a reference`）で拒否される別の誤りなので、GD78 で直す。手順 1 の修正の前後で変わらない。
- `E1014` に続けて出る「cannot move an exclusive reference while it is reborrowed」の文言。共有参照だけを持つ値でも出るが、関数の引数では今も同じで、ここでは変えない。

## 実装と検証（2026-12-24）

### 変更点
- `src/ownership/checker_body.rs`: `eval_read_with_holder_guard` の条件から `expr.ty.holds_exclusive_record(&self.module.types())` を削除し、`if Self::is_place(expr)` のみとした（`last_read_places` は従来どおり `carries_loans` が真の型でのみ設定）。
- `tests/polymorphism.rs`: `borrowed_comparisons_preserve_conflicts_and_source_borrow_rules` に `Main.tz`、10 個の比較／フィールド／要素／参照／`spaces` 拒否ケース（`E1014`）、および `unaffected 123`（native `-O0`・`-O3`・`-O0 --backend fast` の `tsuzuri run` で `623`、wasm32 `-O0`・`-O3` の `tsuzuri test` で通過）を追加。
- `tests/borrowed_arithmetic.rs`: `borrowed_arithmetic_enforces_borrow_conflicts` に `plus` 拒否ケース（`E1014`）を追加。
- 文書: 既存の言語仕様・`tsuzuri-docs` と一致するため変更なし。

### 検証コマンドと結果
- 修正前の再現（`target/debug/tsuzuri check`）: `line == tidy line` が終了コード 0 で受理されることを確認。
- `cargo fmt --all -- --check`: 通過。
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 通過。
- `node scripts/slot.mjs -- cargo test --locked --test suite_types polymorphism -- --quiet`: 既存 43 件通過、wasm32 を `tsuzuri test` に切替後に `borrowed_comparisons_preserve_conflicts_and_source_borrow_rules` 1 件通過（計 44 件通過）。
- `node scripts/slot.mjs -- cargo test --locked --test suite_ownership borrowed_arithmetic -- --quiet`: `running 5 tests`、`5 passed; 0 failed`。
- 統合フェーズ（Phase 2）で `suite_ownership` 全体およびワークスペース全体の T2 を実施予定。
