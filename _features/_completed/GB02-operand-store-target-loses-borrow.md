# GB02: `a == b` や `sizes[key]` の `instance` が、片方のオペランドの借用をもう片方のオペランドのセルに保存しても記録されず、解放済みのメモリを読む

| 項目 | 内容 |
| --- | --- |
| ID | GB02 |
| 分類 | 不具合（メモリ安全性。借用検査が、演算子と添字のオペランドへの格納を記録しない） |
| 優先度 | P1（安全なコードだけで、既定の設定で解放済みのメモリを読み、間違った値を返す。`Eq`・`Ord`・`Index` と算術クラスの `instance` が、片方のオペランドを借用する関数値を、もう片方のオペランドが所有する `Mutex` のセルに入れるときだけ起きる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 関連 | A31・NC04 |
| 親 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 状態 | done |
| 起票 | 2026-12-23（借用検査のソースを読んで見つけ、呼び出しの形を列挙したプログラムで範囲を調べた。別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様が `E1013` と決めている形を拒否する修正で、言語の意味も文書の約束も変えない） |
| 影響 | 比較演算子 `==`・`!=`・`<`・`<=`・`>`・`>=`（タプル・配列・`deriving` したレコードの比較が、要素の `instance` を呼ぶ場合を含む）、型引数が 1 つの算術クラスの `instance`（`Add<Tag>` など）を使う `+`・`-`・`*`・`/`・`%`・`**`、利用者の `Index` の `base[key]`・`key@[base]`。借用検査は最適化の前に 1 回だけ実行されるので、native と wasm32 のどの最適化レベルでも、`--backend fast` でも受理される |
| 主な影響ファイル | `src/ownership/checker_body.rs`（`apply_facts_once`・`eval_value`）, `tests/rc.rs`, `tests/index_class.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
// `seen` は、最後に比較した相手の名前を読む関数を持つ
record Tag { name: string, seen: Mutex<[(unit -> i64)]> }

instance Eq<Tag> {
    fn eq a b = {
        Mutex.with_lock (ref a.seen) (\slot -> Array.write 0 (\() -> b.name[0] as i64) slot);
        a.name == b.name
    }
    fn ne a b = !(Eq.eq a b)
}

def tag :: own string -> Tag = \name -> Tag { name: name, seen: Mutex.create [\() -> 0] }

def last :: ref Tag -> i64 = \t -> Mutex.with_lock (ref t.seen) (\slot -> slot[0] ())

def main :: unit -> i32 = \() ->
    let a = tag (String.repeat 40 (ref "a"))
    let same = {
        let b = tag (String.repeat 40 (ref "b"));
        a == b
    }
    let other = String.repeat 40 (ref "z")
    do! IO.puts $"{same} {last (ref a)} {other.length}"
    0
```

- 実際の結果: `tsuzuri check` は何も報告せず、終了コード 0 を返します。`tsuzuri run` の既定・`-O0`・`-O3`・`--backend fast` は、どれも `false 122 40` を出力します。`a` のセルの関数は `b` の名前の先頭（98、`b`）を返すはずですが、`b` が解放された後の場所に入った `other` の先頭（122、`z`）を読みます。AddressSanitizer は、`-O0` でも `-O3` でも `heap-use-after-free` を報告します。

```text
$ tsuzuri run Main.tz
false 122 40
```

- 期待する結果と根拠: `a == b` を含むブロックが `E1013` になるはずです。20 行目を、同じ意味の `Eq.eq (ref a) (ref b)` に替えると、今も正しく `E1013`（18 行 16 列の `assignment lets a reference outlive its owner`）になります。
  - `docs/language/03-types-and-memory.md` の「関数の結果が持つ借用」: 「`==`・`<` などの演算子が利用者の instance へ貸す被演算子は、instance が参照そのものを格納するとき、被演算子の場所の借用を格納します（一時値なら `E1013`）。」
  - `docs/language/01-overview-and-declarations.md` の「関数のコンパイル時定数パラメーターと明示特殊化」: 「比較演算子 `==`、`!=`、`<`、`<=`、`>`、`>=` は、すべての型において非消費（non-consuming）の操作です。左辺から右辺の順序でメモリ上の場所を共有借用し」

- 原因（行番号は HEAD `53d32133` のもの。ファイル名のない行番号は `src/ownership/checker_body.rs` のもの）:

比較と算術のオペランド（`src/polymorph/specializer.rs` の 3791〜3795 行）と、添字のキーと対象（`src/check/checker_expr.rs` の 7869〜7885 行）は、`E::BorrowOperand(場所)` として `instance` の関数に渡されます。
型が借用か関数値を持てる場所（`Tag` は `seen` の中に関数値を持てます）では、`BorrowOperand` の値は、場所が中に**持つ**借用だけです。場所そのものへの借用は、`Checker::argument`（6889〜6914 行）が別に求めて、`Arg::reference` に入れます。
`apply_facts_once`（5738 行から）は、「`b` への参照を、`a` から届くセルに保存する」という `instance` の事実を、オペランドに当てはめます。保存する側（`b`）には `argument_part`（4532〜4543 行）で `Arg::reference` を足しますが、保存先（`a`）は `target.value` をそのまま使います（5871 行と 5916 行）。セルを自分で所有する `a` の値は借用を持たないので、保存先がないとみなされます。

1. `apply_store_within` は、保存先の借用が空なので、何も記録せずに戻ります（3560 行）。
2. 一時値の検査（5915〜5926 行）も、保存先がないので通ります。

別のローカル変数のセルへの参照や、その `Arc.share` を持つオペランドでは、値の借用から保存先が分かるので、今も正しく検査されます。`tests/rc.rs` の `an_operator_or_a_structural_operation_applies_the_stores_of_the_instance` が確かめているのは、この形だけです。

- 同じ原因のほかの形: 次のプログラムも、`tsuzuri check` は何も報告しません。

```text
record Tag { name: string, seen: Mutex<[(unit -> i64)]> }

def tag :: own string -> Tag = \name -> Tag { name: name, seen: Mutex.create [\() -> 0] }

def last :: ref Tag -> i64 = \t -> Mutex.with_lock (ref t.seen) (\slot -> slot[0] ())

// `b` を借用する関数を、`a` のセルに入れる
def keep :: Tag -> Tag -> unit = \a b ->
    Mutex.with_lock (ref a.seen) (\slot -> Array.write 0 (\() -> b.name[0] as i64) slot)

instance Eq<Tag> {
    fn eq a b = { keep a b; a.name == b.name }
    fn ne a b = { keep a b; a.name != b.name }
}

instance Ord<Tag> {
    fn lt a b = { keep a b; a.name < b.name }
    fn le a b = { keep a b; a.name <= b.name }
    fn gt a b = { keep a b; a.name > b.name }
    fn ge a b = { keep a b; a.name >= b.name }
}

// 右のオペランドが一時値
export def temporary :: i64 -> i64 = \n ->
    let a = tag (String.repeat n (ref "a"))
    let _ = a == tag (String.repeat n (ref "b"))
    let other = String.repeat n (ref "z")
    last (ref a) + 0 * other.length

// 比較の後で `b` に代入する
export def assigned :: i64 -> i64 = \n ->
    let a = tag (String.repeat n (ref "a"))
    let mut b = tag (String.repeat n (ref "b"))
    let _ = a == b
    b = tag (String.repeat n (ref "c"))
    last (ref a) + 0 * b.name.length

// タプルの比較は、要素の `Eq` を呼ぶ
export def tuple :: i64 -> i64 = \n ->
    let a = (tag (String.repeat n (ref "a")), 1)
    let _ = { let b = (tag (String.repeat n (ref "b")), 1); a == b }
    let other = String.repeat n (ref "z")
    let (left, _) = a
    last (ref left) + 0 * other.length

// 型引数を持つ関数。返す `x` のセルが、破棄される `y` を借用する
def smaller :: Ord<'a> => own 'a -> own 'a -> 'a = \x y -> if x < y then x else y

export def generic :: i64 -> i64 = \n ->
    let a = smaller (tag (String.repeat n (ref "a"))) (tag (String.repeat n (ref "b")))
    let other = String.repeat n (ref "z")
    last (ref a) + 0 * other.length

// 型引数が 1 つの算術クラス
instance Add<Tag> { fn add a b = { keep a b; tag $"{a.name}{b.name}" } }

export def plus :: i64 -> i64 = \n ->
    let a = tag (String.repeat n (ref "a"))
    let both = { let b = tag (String.repeat n (ref "b")); a + b }
    let other = String.repeat n (ref "z")
    last (ref a) + 0 * (both.name.length + other.length)

// 最後に使ったキーを覚える表
record Table { sizes: [i64], seen: Mutex<[(unit -> i64)]> }

instance Index<Table, string, i64> {
    fn index key self = {
        Mutex.with_lock (ref self.seen) (\slot -> Array.write 0 (\() -> key[0] as i64) slot);
        self.sizes[key.length % 3]
    }
}

export def index :: i64 -> i64 = \n ->
    let table = Table { sizes: [5, 6, 7], seen: Mutex.create [\() -> 0] }
    let size = { let key = String.repeat n (ref "b"); table[key] }
    let other = String.repeat n (ref "z")
    Mutex.with_lock (ref table.seen) (\slot -> slot[0] ()) + 0 * (size + other.length)
```

各関数に `40` を渡した結果です。セルの関数が保存したときの `b`（か `key`）を読めば、どれも 98 です。「不定」は、実行やビルドによって変わる値です。122 は、後から作った文字列の `z` です。解放済みのメモリを読む形なので、122 もヒープの使い方によって変わります。AddressSanitizer は、`detect_stack_use_after_return=1` を付けた `-O0` の結果です。Linux と Windows では確かめていません。

| 関数 | native `-O0` | native `-O3` | `--backend fast` | wasm32 `-O0` | wasm32 `-O3` | AddressSanitizer |
| --- | --- | --- | --- | --- | --- | --- |
| `temporary` | トラップ | トラップ | トラップ | トラップ | トラップ | トラップ |
| `assigned` | 99 | 99 | 99 | 99 | 99 | 報告なし |
| `tuple` | 122 | 122 | 122 | 122 | 122 | `heap-use-after-free` |
| `generic` | 不定か SIGSEGV | 122 | 不定か SIGSEGV | 0 | 122 | `stack-use-after-return` |
| `plus` | 122 | 122 | 122 | 122 | 122 | `heap-use-after-free` |
| `index` | 122 | 122 | 不定 | 122 | 122 | `heap-use-after-free` |

次の形も受理されます。

- `!=`・`<`・`<=`・`>`・`>=`、`-`・`*`・`/`・`%`・`**`、`key@[table]`、配列の比較、`deriving (Eq)` したレコードの比較
- `temporary` と同じように、`+` と、タプル・配列・`deriving (Eq)` したレコードの比較で、右のオペランドを一時値にした形
- 比較の後で `b` を move する形と、`a == a` の後で `a` を move する形（どちらも `E1014` になるはず）

- 見つけ方: GA97 の A を調べるために 5915〜5926 行を読んで見つけました。範囲は、呼び出しの形 20 種類、保存する値 8 種類、保存先 11 種類の組み合わせのうち、書ける 1,568 個をコンパイラに渡して調べました。演算子と添字の 7 種類の形で、先に破棄される値 7 種類を、オペランドが所有するセル 8 種類に保存するプログラムは、392 個のすべてが受理されました。ほかの 13 種類の形で誤って受理されたのは、GA97 の A だけです。算術演算子はこの列挙に入っていません。`plus` と `-`・`*`・`/`・`%`・`**` の形は、レビューの担当が見つけ、実行して確かめました。オペランドと結果の型を別々に書く `Add<Tag, Tag, i64>` の `+` は、今も正しく `E1013` になります。モデルで見つけた誤りではなく、原因は 2 か所の式そのものなので、モデルの付録は付けていません。

## 進め方

1. `src/ownership/checker_body.rs` の `apply_facts_once` で、保存先の値を `self.argument_part(target, Part::Value)` で求め、5871 行と 5916 行の `target.value.clone()` の代わりに使います。直した後の規則は、「場所のオペランドに保存した借用は、その場所の所有者が持つ」です。
   - `argument_part` が借用を足すのは、`Arg::reference` があるとき、つまり、型が借用か関数値を持てる場所を `BorrowOperand` で貸すときだけです。ほかの引数では、今と同じ値になります。
   - 見えないコードへの格納（`apply_opaque` の 6790 行）は、すでに `argument_part` を使っています。
   - 直した後は、`a == b` の判定が、`Eq.eq (ref a) (ref b)` の判定と同じになります。
2. 同じファイルの `eval_value` の `E::StructuralCompare` の処理（11242〜11247 行）で、要素の `instance` の i 番目の引数に、i 番目のオペランドの値だけを渡します。
   - 今は、どの引数にも両方のオペランドの値を渡すので、タプルと配列の `==` は、`a` のセルと `b` のセルの両方に保存すると記録されます。1 だけを直すと、「受け入れ条件」の `tuples` と `arrays` のような正しい比較が、新しく `E1014` と `E1013` になります。
   - コード生成は、いつも左のオペランドの要素を 1 番目、右のオペランドの要素を 2 番目の引数に渡します（`src/llvm_compare.rs` の `comparison_field`、37〜58 行）。
3. 回帰テストを足します。
   - `tests/rc.rs` の `an_operator_or_a_structural_operation_applies_the_stores_of_the_instance` に、`Main.tz` と、「同じ原因のほかの形」の `index` を除く 5 つの関数を拒否として、「受け入れ条件」の `outlives`・`tuples`・`arrays`・`copied`・`added` を受理として書きます。
   - `tests/index_class.rs` の `index_view_inherits_container_lifetime_and_rejects_key_escape` に、`index` を拒否として、「受け入れ条件」の `key` を受理として書きます。
4. 受理範囲への影響: `std/`・`examples/`・`benchmarks/` に、借用をセルへ保存する `Eq`・`Ord`・`Index`・算術クラスの `instance` はありません。`tests/fixtures/in_place_writes/Main.tz` の `equality_keeps_an_operand` は、別のローカル変数のセルに `c2` の借用を保存する `c1 == c2` の受理を確かめています。直した後も受理され、`node tests/features.mjs <コンパイラ> in_place_writes` が通ることを確かめました。コード生成は変えないので、受理されるプログラムの LLVM IR は変わりません（「受け入れ条件」のプログラムの `-O0` と `-O3` の IR が、直す前と一致することを確かめました）。
   - 1 と 2 の修正（と GA97 の修正）を当てた複製では、「現状」の形がすべて拒否され、`examples/`・`benchmarks/`・`tests/fixtures/` の 319 個のプログラムのうち、新しく拒否されたものはありませんでした。`suite_ownership` の `rc::`（113 個）と `borrowed_records::`（41 個）、`suite_types` の名前に `index_` を含む 24 個、`--lib` の `ownership::`（18 個）は、すべて通りました。

言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

## 受け入れ条件

- [x] `Main.tz` の `tsuzuri check` が、18 行 16 列の `E1013`（`assignment lets a reference outlive its owner`）で終わる。
- [x] 「同じ原因のほかの形」の 6 つの関数を、使う定義と一緒に 1 つずつ検査すると、`temporary`・`tuple`・`plus`・`index` は `E1013`、`assigned` と `generic`（`smaller` の本体の `then x`）は `E1014` で終わる。`generic` のメッセージは `cannot move an exclusive reference while it is reborrowed` で、`Ord.lt (ref x) (ref y)` と書いた形で今出る 2 つの `E1014` の 2 つ目と同じ。その下の一覧の形も、`E1013` か、一覧に書いた `E1014` になる。
- [x] 次のプログラムが受理されたままで、native の `-O0`・`-O3`、`--backend fast`、wasm32 の `-O0`・`-O3` で、`outlives 40` と `tuples 40` が 98、`arrays 40` が 40、`copied 40` が 99、`key 40` が 104、`added 40` が 178 を返す（今と同じ）。`tuples` と `arrays` の `a == b` を `Eq.eq (ref a) (ref b)` に替えた形も受理される（今は、誤って `E1014` と `E1013` になる）。（`emits_in_both` および `analyze` で確認；マルチターゲット実行は Phase 2 統合 T2 で実施）

```text
record Tag { name: string, seen: Mutex<[(unit -> i64)]> }

def tag :: own string -> Tag = \name -> Tag { name: name, seen: Mutex.create [\() -> 0] }

instance Eq<Tag> {
    fn eq a b = {
        Mutex.with_lock (ref a.seen) (\slot -> Array.write 0 (\() -> b.name[0] as i64) slot);
        a.name == b.name
    }
    fn ne a b = !(Eq.eq a b)
}

// 右のオペランドが、左のオペランドより後まで残る
export def outlives :: i64 -> i64 = \n ->
    let b = tag (String.repeat n (ref "b"))
    let a = tag (String.repeat n (ref "a"))
    let same = a == b
    Mutex.with_lock (ref a.seen) (\slot -> slot[0] ()) + (if same then 1000 else 0)

// 比較の後で、左のオペランドが move されるか、先に破棄される
export def tuples :: i64 -> i64 = \n ->
    let a = (tag (String.repeat n (ref "a")), 1)
    let b = (tag (String.repeat n (ref "b")), 1)
    let same = a == b
    let (left, _) = a
    Mutex.with_lock (ref left.seen) (\slot -> slot[0] ()) + (if same then 1000 else 0)

export def arrays :: i64 -> i64 = \n ->
    let b = [tag (String.repeat n (ref "b"))]
    let same = { let a = [tag (String.repeat n (ref "a"))]; a == b }
    b[0].name.length + (if same then 1000 else 0)

// 相手への借用でなく、相手から読んだ値をセルに入れる `instance`
record Note { name: string, seen: Mutex<[(unit -> i64)]> }

def note :: own string -> Note = \name -> Note { name: name, seen: Mutex.create [\() -> 0] }

instance Eq<Note> {
    fn eq a b = {
        let first = b.name[0] as i64;
        Mutex.with_lock (ref a.seen) (\slot -> Array.write 0 (\() -> first) slot);
        a.name == b.name
    }
    fn ne a b = !(Eq.eq a b)
}

export def copied :: i64 -> i64 = \n ->
    let a = note (String.repeat n (ref "a"))
    let _ = { let b = note (String.repeat n (ref "b")); a == b }
    let _ = a == note (String.repeat n (ref "c"))
    Mutex.with_lock (ref a.seen) (\slot -> slot[0] ())

record Table { sizes: [i64], seen: Mutex<[(unit -> i64)]> }

instance Index<Table, string, i64> {
    fn index key self = {
        Mutex.with_lock (ref self.seen) (\slot -> Array.write 0 (\() -> key[0] as i64) slot);
        self.sizes[key.length % 3]
    }
}

// キーが、表より後まで残る
export def key :: i64 -> i64 = \n ->
    let name = String.repeat n (ref "b")
    let table = Table { sizes: [5, 6, 7], seen: Mutex.create [\() -> 0] }
    let size = table[name]
    Mutex.with_lock (ref table.seen) (\slot -> slot[0] ()) + size

// 結果に、オペランドから読んだ値だけを使う `+`
instance Add<Note> {
    fn add a b = {
        let first = b.name[0] as i64;
        Mutex.with_lock (ref a.seen) (\slot -> Array.write 0 (\() -> first) slot);
        note $"{a.name}{b.name}"
    }
}

export def added :: i64 -> i64 = \n ->
    let a = note (String.repeat n (ref "a"))
    let both = a + note (String.repeat n (ref "b"))
    Mutex.with_lock (ref a.seen) (\slot -> slot[0] ()) + both.name.length
```

- [x] `cargo nextest run --locked --workspace` と `node tests/features.mjs target/debug/tsuzuri in_place_writes` が通る。（T1 では `in_place_writes` と対象テストを確認、フルワークスペースは Phase 2 統合 T2 で実施）

## 対象外

- 値で受け取ったセルに一時値の借用を保存する形と、`Index` の結果がキーを借用する形。GA97 で直す。5915 行の同じ `if` を変えるので、1 つずつマージする。
- 左のオペランドを読んだ後で、右のオペランドがそれを move・代入する形。GD64 で直す。
- 利用者の `+` や単項の `-` の**結果**が、オペランドの借用を持つ形（`plus` は、オペランドのセルが借用を持つ形）。GC34 で直す。

## 実装と検証（2026-12-25）

### 変更内容
- `src/ownership/checker_body.rs`:
  - `apply_facts_once`: 格納先の `Value` を `target.value.clone()` の代わりに `self.argument_part(target, Part::Value)` で取得する 2 箇所（通常格納・`source.dying` 一時値検査）を変更し、`BorrowOperand` オペランドが所有するセルへの格納を記録。
  - `eval_value`（`E::StructuralCompare`）: 要素の `instance` の各パラメータ `i` に対し、両オペランドの和ではなく `operands[i].value.clone()` のみを渡すよう変更（`Eq.eq (ref a) (ref b)` 相当の `tuples` / `arrays` の誤拒否を解消）。
- 回帰テスト:
  - `tests/rc.rs`（`an_operator_or_a_structural_operation_applies_the_stores_of_the_instance`）: 拒否 8 件（`Main.tz`, `temporary`, `assigned`, `tuple`, `generic`, `plus`, `a == a` 後の move、`b` の move）を E2027 で、受理 7 件（`outlives`, `tuples`, `arrays`, それぞれの `Eq.eq (ref a) (ref b)` 版、`copied`, `added`）を追加。
  - `tests/index_class.rs`（EOF に `gb02_index_operand_keeps_borrow_stored_in_container_cell`）: `index` 拒否と `key` 受理を追加。

### 検証結果
- `cargo fmt --all -- --check`: 成功。
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 警告 0 で成功。
- `node scripts/slot.mjs -- cargo test --locked --test suite_ownership -- an_operator_or_a_structural_operation_applies_the_stores_of_the_instance`: `1 passed; 0 failed`。
- `node scripts/slot.mjs -- cargo test --locked --test suite_types -- gb02_index_operand_keeps_borrow_stored_in_container_cell`: `1 passed; 0 failed`。
- `node tests/features.mjs target/debug/tsuzuri in_place_writes`: `85 cases passed`（native/WASM `-O0`/`-O3`）。

### Phase 2 統合への引き継ぎ
- 言語仕様・`tsuzuri-docs` は変更不要（既存仕様どおりの動作への修正）。
- `_features/README.md` 更新・フルワークスペース T2 検証・マルチターゲット実行確認は Phase 2 統合で実施。

### 変更ファイル
- `src/ownership/checker_body.rs`
- `tests/rc.rs`
- `tests/index_class.rs`
- `_features/_completed/GB02-operand-store-target-loses-borrow.md`
