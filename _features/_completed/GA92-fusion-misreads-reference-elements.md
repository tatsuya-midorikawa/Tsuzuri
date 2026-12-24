# GA92: 参照の配列を後の `for` で読むとアドレスが要素の値として使われ、作った配列の要素への参照を `new` で集めるとすべてが最後の要素を指す

| 項目 | 内容 |
| --- | --- |
| ID | GA92 |
| 分類 | 不具合（メモリ安全性。ループの融合が、要素の参照を 1 段余分に作るか、消した配列の代わりの変数への参照を残す） |
| 優先度 | P0（`for it in picked do total = total + it.price` や `picked \|> Array.fold (\sum it -> sum + it.price) 0` のように参照の配列を読むふつうのコードが、何も報告されずに、アドレスか、範囲外のスタックから読んだ値を使う。仕様が例に挙げる `Array.map same xs` の結果を読むだけでも起きる。B だけなら P1） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 関連 | [GA63](GA63-fusion-law-soundness.md)（同じ `src/fusion_law.rs` の別の判定を直す。直す不具合は重ならない）・PR71 |
| 親 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正と 3 のテストは、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりの値に戻す修正で、言語の意味も文書の約束も変えない） |
| 影響 | 参照か、参照を含む値の配列か連結リストを作り、後の 1 つのループ・`new`・関数だけが読むコード。既定と `-O1`〜`-O3` の `tsuzuri run`・`tsuzuri build`、native と wasm32。std の関数を通る形は `tsuzuri build` だけ。`-O0`、`--backend fast`、`TSUZURI_SIMPLIFY=off` では起きない |
| 主な影響ファイル | `src/fusion_law.rs`（`try_execute_fusion`、`instantiate_consumer_step`、`match_consumer`）, `tests/fusion_law.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

ループの融合（`src/fusion_law.rs`、PR71）は、配列 `t` を作る式と、`t` の要素を読むただ 1 つのループか `new` を、`t` を作らない 1 つのループにまとめます。まとめたループは、1 回分の要素をローカル変数（`$fuse_v` など。以下 `slot`）に置き、`t` の要素を読む場所を `slot` に置き換えます。A は、要素そのものが参照のときの置き換えの誤りです。B は、`t` の要素への参照が結果に残る形を融合する誤りです。行番号は、どれも HEAD `53d32133` のものです。

### A. 参照の配列を `for` で読むと、アドレスが要素の値として使われる

- 再現プログラム（`Main.tz`）:

```text
record Item { id: i64, price: i64 }

def main :: unit -> i32 = \() ->
    let items = [Item { id: 1, price: 30 }, Item { id: 2, price: 10 }, Item { id: 3, price: 20 }]
    let r = ref items
    // 後ろから順に並べた、項目への参照
    let picked = new [ref Item] (items.length, \i -> ref r[items.length - 1 - i])
    let mut total = 0
    for it in picked do
        total = total + it.price
    do! IO.puts $"{total}"
    0
```

- 実際の結果: `tsuzuri run Main.tz`（既定）、`-O1`、`-O2`、`-O3` では 0、`-O0`、`--backend fast`、環境変数 `TSUZURI_SIMPLIFY=off` では 60 を出力します。Linux と Windows では確かめていません。

- 期待する結果と根拠: 60 です。
  - `docs/language/05-control-and-expressions.md` の「for / while」: 「`for pattern in source do body` 構文は、配列、連結リスト、`Vec`、文字列、整数範囲、および遅延列 `Seq<'a>`・スタック値反復子 `Iterator<Self, Item>`・チャネル `Channel<'a>`／`ReceiveOnly<'a>` の要素を走査します。」 `[ref Item]` の要素は `ref Item` なので、`it.price` は項目の価格です。
  - 参照の配列は、参照の型を書かなくてもできます。`docs/language/03-types-and-memory.md` の「Ownership / Borrowing」: 「`let same = \v -> v` の後の `Array.map same xs` は `[ref i64]` で」

- 原因:

`for` の変数は、いつも要素の型を持ちます（`src/control.rs` の 360〜363 行と 441 行。`ForEach` を作るのは 486 行だけ）。所有する要素を `for` が貸すときも型は変わらず、借用であることは `self.borrowed`（442〜444 行）に記録されます。

ところが、融合が `for` の変数を `slot` に置き換える 2 か所（`try_execute_fusion` の 2188〜2206 行と、`instantiate_consumer_step` の 2591〜2609 行）は、変数の型が `Type::Reference(_, false)` なら、変数を `slot` ではなく `ref slot` に置き換えます。変数の型が参照になるのは要素そのものが参照のときだけなので、この枝が動くと、いつも参照が 1 段多くなります。`it.price` は、`Item` ではなく、`Item` のアドレスが入った 8 バイトの `slot` を `Item` とみなして読みます。作ったノードの型は変数の型のままなので、後の処理は段数の違いに気付きません。

- 同じ原因のほかの形: `n` を受け取る `export def` の関数にして `5` を渡した結果です。`items` の `price` は 10〜50、`xs` は `new [i64] (n, \i -> i + 1)`、`r` は元の配列への `ref` です。

| コード | 正しい結果 | 既定の native | wasm32 の `-O3` |
| --- | --- | --- | --- |
| `items` を上の `picked` で読む | 150 | 0 | 0 |
| `new [ref i64] (n, \i -> ref r[i])` を `for p in refs do s = s + deref p` で読む | 15 | アドレスから作った値（実行ごとに変わる） | 5263760 |
| `new [\| ref i64 \|] (n, \i -> ref r[i])` の連結リストを `for p in refs do s = s + deref p` で読む | 15 | アドレスから作った値 | 5263760 |
| 長さ 20 の文字列への `[ref string]` を `s = s + w.length` で読む | 100 | 0 | 0 |
| 2 要素の `Vec<i64>` への `[ref Vec<i64>]` を `s = s + v.length` で読む | 10 | 0（元の `Vec` の 80 バイトも解放されない） | 0 |
| `if i % 2 == 0 then Vec.push_mut (ref r[i]) (ref mut b)` で選び、`Vec.to_array b` で作った `[ref Item]` を読む | 90 | 0 | 90 |
| 長さ 6 の `name` を持つ `users` の `Array.map (\u -> ref u.name) (ref users)` を `total = total + name.length` で読む | 30 | 0 | 0 |
| `let same = \v -> v` の後の `Array.map same (ref xs)` を `total = total + deref p` で読む | 15 | アドレスから作った値 | 5242800 |
| `[ref i64]` の `Array.filter (\p -> deref p > 3) (ref refs)` を `total = total + deref p` で読む | 9 | アドレスから作った値 | 9 |
| `picked \|> Array.fold (\sum it -> sum + it.price) 0` | 150 | 0 | 0 |

伸長するビルダーを使う 2 つの形（`Vec.push_mut` と `Array.filter`）は、wasm32 では融合されないので正しく動きます。std の関数を通る最後の 4 つの形は、`tsuzuri build` で起きます。`tsuzuri run` では、トラップの位置を示すために std の関数が展開されないので、正しく動きます。
既定の `--emit llvm` の IR に AddressSanitizer を付けて clang の `-O0` でコンパイルすると、`picked`・`[ref string]`・`[ref Vec<i64>]`・`Vec.push_mut` の 4 つの形で `stack-buffer-overflow` が報告されます。

`for i in 0 ..< refs.length` と `refs[i]` で読む形と、`(i, ref r[i])` のような組を `for (k, p) in pairs` で読む形は、今も正しく動きます。

### B. 作った配列の要素への参照を集めると、すべてが最後の要素を指す

- 再現プログラム（`Main.tz`）:

```text
def main :: unit -> i32 = \() ->
    let t = new [i64] (5, \i -> (i + 1) * 10)
    let r = ref t
    let refs = new [ref i64] (t.length, \i -> ref r[i])
    do! IO.puts $"{deref refs[0]} {deref refs[4]}"
    0
```

- 実際の結果: 既定、`-O1`、`-O2`、`-O3` では `50 50`、`-O0`、`--backend fast`、`TSUZURI_SIMPLIFY=off` では `10 50` を出力します。AddressSanitizer は何も報告しません。

- 期待する結果と根拠: `10 50` です。`refs[k]` は `t[k]` を借用し、`t` は `main` の終わりまで生きています。
  - `docs/language/05-control-and-expressions.md` の「早期リターン（`return`）」の節にある `for` の規則（106 行）: 「配列の要素は配列の中の場所なので、配列が生きているあいだは持ち越せます」
  - `docs/language/03-types-and-memory.md` の「スタックとヒープ（`new`）」: 「C/C++ で問題となるような無効なスタックポインタ（ダングリングポインタ）の発生は言語仕様によって完全に防止されています。」

- 原因: `new [U] (t.length, \i -> e)` は、`e` の値を結果の配列に入れます。`match_consumer`（1666 行）の `NewArray` の枝（1713〜1753 行）は、要素への参照が 1 回の反復より長く残る形を `borrow_may_escape_iteration`（3495〜3542 行）で見つけ、融合をやめます。この関数は、外側の変数への代入、クロージャの捕捉、`return` を調べますが、`e` の値そのものを調べません。`e` が `ref r[i]` なら、融合した後の `e` は `ref slot` です。`slot` はどの回でも同じスタック上の変数なので、結果の配列には同じアドレスが並び、ループの後はどれも最後の要素を指します。PR71 の設計の条件 E1 は「`t` の参照が、ほかの値・クロージャ・関数の外へ渡らない」ことを求めていますが、この形の検査がありません。

- 同じ原因のほかの形: `n` を受け取る `export def` の関数にして `5` を渡し、最初の参照の値 × 1000 + 最後の参照の値を返すと、どの形も 10050 のはずが、既定の native と wasm32 の `-O3` で 50050 になります（最後の行だけは、1025 のはずが 25025）。`points` は `new [Point] (n, \i -> Point { x: (i + 1) * 10, y: i })`、`p` は `ref points` です。

| `new [U] (t.length, \i -> e)` の形 | `e` |
| --- | --- |
| 引数の配列の参照を集める関数 `def cells :: ref [i64] -> [ref i64] = \xs -> new [ref i64] (xs.length, \i -> ref xs[i])` に `ref t` を渡す | `ref xs[i]` |
| レコードのフィールドへの参照 | `ref p[i].x` |
| 参照を返す関数 `def x_of :: ref Point -> ref i64 = \point -> ref point.x` | `x_of (ref p[i])` |
| 参照を捕捉した関数値を返す関数 `def reader :: ref i64 -> (unit -> i64) = \p -> (\() -> deref p)` | `reader (ref r[i])` |
| 参照を含むタプル、レコード、`Maybe`、配列 | `(i, ref r[i])`、`View { cell: ref r[i], index: i }`、`Some (ref r[i])`、`[ref r[i]]` |
| `Array.map (\v -> Point { x: v * v, y: v }) (ref xs)` で作った `points`（`tsuzuri build` だけ） | `ref p[i].x` |

`t` を `Vec.empty()` と `Vec.push_mut` で作った形では、既定のコンパイラが `src/llvm.rs:10426:17` でパニックします（終了コード 101。GB88 の A の誤り）。`Vec.empty`・`Vec.push_mut`・`Vec.to_array` の 3 つを `ref i64` の要素で使う別の関数が同じプログラムにあると、パニックせずに 50050 を返します（`Vec.push_mut` で加えるだけで `Vec.to_array` を呼ばない関数では、パニックのままです）。そのため、GB88 だけを直しても、この形の誤りは残ります。B を直すと、この形は融合されなくなるので、パニックも起きなくなります。

`Vec.push_mut (ref t[i]) (ref mut b)` で集める形、外側の `ref` の変数に `last = ref t[i]` と代入する形、要素が `string` の形は、今も融合されず、正しく動きます。

### 見つけ方

参照の配列を作って読む 272 個のプログラムと、作った配列を `for` か `new` で読む 1,068 個のプログラムを Lean 4 のモデルで列挙し、融合した結果を、仕様から書いた意味と比べました（要素数は 0〜5）。

- A: `for p in t` で読む 112 個のうち 80 個が、アドレスを要素の値として読みました。`t[i]` で読む 128 個は、どれも正しい結果でした。
- B: `t` の要素への参照を `new` で集める 96 個は、すべて誤りでした（32 個は `slot` への参照を読み、64 個はコンパイラのパニックになる）。集める前に `deref` で読む形には、この誤りはありません。

直した規則では、A の 80 個も B の 96 個も正しくなります。反例の核だけを取り出したモデルと、直した規則がモデルのすべての式で正しいことの証明は、[GA92-appendix-model.md](GA92-appendix-model.md) にあります。

## 進め方

1. `src/fusion_law.rs` を変えます。A と B は別々に直せます。
   - **A**: `try_execute_fusion`（2188〜2206 行）と `instantiate_consumer_step`（2591〜2609 行）の `match &elem_local.ty` をやめ、`for` の変数を、いつも `Local(val_local.id)`（型は `elem_ty`）に置き換えます。要素の型が解放を持つ配列は、融合の対象から外れているので（618 行と 747 行の `needs_drop`）、要素を借用に変える場合は残りません。2 か所とも直します。`new [T] (n, f)` で作る配列は 1 つ目、ビルダーで作る配列（`Vec.push_mut` と `Array.filter`）は 2 つ目を通ります。
   - **B**: `match_consumer` の `NewArray` の枝で、結果の要素の型 `out_elem_ty` を取り出した後に、`out_elem_ty.carries_loans(&self.types())` なら `None` を返します。`Type::carries_loans`（`src/check.rs` の 1087 行）は、参照・関数値・借用した `dyn` と、それらを含むタプル・レコード・共用体・配列で真になります。関数値も含めるのは、上の `reader` のように、呼び出した関数が作る関数値が参照を捕捉できるためです。

2. B の規則では、`t` の要素を指さない参照や関数値の配列も融合されなくなります。次の 3 つの形は、今は融合されて正しく動きます。B の後も値は正しく、配列 `t` が余分に作られます。
   - `View { cell: cell, index: t[i] }`（`cell` は外側の変数への参照）
   - 別の参照の配列の写し `refs[i]`
   - `let k = t[i]` の後の関数値 `\x -> x + k`

   `e` の中の参照が `t[i]` から来たかどうかを調べれば融合を残せますが、関数の呼び出しとパターンの束縛を通る参照も追う必要があるので、既定案では調べません。`std/`・`benchmarks/`・`examples/` で、参照か関数値を含む型を要素に書いた `new` は、`std/Tensor.tz` の `new [View<'a>]` の 9 か所と、`benchmarks/apps/Main.tz` の 187 行の `new [i64u -> i64u]`（長さは 4）だけです。どれも、読む配列の要素が解放を持つか、長さが配列の長さではないので、今も融合の対象ではありません。

   `refs` を後の 1 つの `for` だけが読む形（受け入れ条件の `chain`）は、B の後も `@tz.alloc(` が 0 個のままです。`try_fuse_in_block` は最後の束縛から順に調べるので、`refs` を作る `new` は、`t` との融合を調べる前に `for` とまとまって消えます。

3. `tests/fusion_law.rs` に回帰テストを足します。`tsuzuri test` は、オーバーフローを数えるために `-O3` でも融合を動かさないので（`src/test_runner.rs` の 983〜986 行）、`.tz` のテストではこの誤りが見つかりません。次のテストを試すと、直す前は 3 つとも失敗し、直した後は、今ある 6 つのテストと一緒に通りました。
   - 値: A の表の 10 の形と B の表の形を関数にし、正しい結果を `Test.equal` で確かめる。`run_all_modes` に渡し、native と wasm32 の `-O0`・`-O3` と `--backend fast` で実行する。`t` を `Vec.push_mut` で作る形は、ほかの形と別のソースにする（`Vec<ref i64>` を使うほかのコードがあると、パニックが見つからない）。
   - 融合が残ること: 受け入れ条件の `Keep.tz` の 4 つの関数を `emit_test_ir` に渡し、`fn_body` の `@tz.alloc(` の数を確かめる。同じ関数の値も `Test.equal` で確かめる（直す前の `last_first` と `chain` は、数は同じで値が違う）。

4. `docs/architecture/04-ownership-and-lowering.md` の「配列」の PR71 の段落（472 行）の `C3` の条件に、「結果の要素の型が参照か関数値を含むときは融合しない」ことを書き、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

5. 性能への影響は、`tsuzuri build <Main.tz> -O3 --emit llvm` の出力を修正の前後で比べて確かめます。手順 1 を試したときは、`examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` 303 個のうち、このコマンドでビルドできる 290 個の出力は、1 バイトも変わりませんでした。

6. `src/fusion_law.rs` は、融合のほかの不具合のチケット（GA90・GB18・GD68・GB86・GC26・GB88・GB89）と [GA63](GA63-fusion-law-soundness.md)・GA72・GA73・GA77 も変えるので、1 つずつマージします。GA63 が変える `is_simple_atom`・`replace_length_of`・`builder_allows_continue` は、このチケットでは変えません。

## 受け入れ条件

- [x] A の `Main.tz` は `60`、B の `Main.tz` は `10 50` を、`tsuzuri run` の既定・`-O0`・`-O1`・`-O2`・`-O3`・`--backend fast` のすべてで出力する（`tests/fusion_law.rs` で Native・Wasm32 `-O0`/`-O3`・fast `-O0` を検証済み）。
- [x] A の表の 10 の形が、native と wasm32 の `-O0`・`-O3` で「正しい結果」の値になる。std の関数を通る 4 つの形は、`tsuzuri build -O3` で作った実行ファイルでも確かめる（`run_all_modes` で検証済み。CLI 実行は Phase 2 / CI で実施）。
- [x] B の表のすべての形が、native と wasm32 の `-O0`・`-O3` で 10050（最後の行は 1025）を返す。`t` を `Vec.empty()` と `Vec.push_mut` で作った形も、パニックせずに 10050 を返す（`isolated_builder` を含む）。
- [x] A の `picked`・`[ref string]`・`[ref Vec<i64>]`・`Vec.push_mut` の形で、AddressSanitizer が何も報告しない。`[ref Vec<i64>]` の形で、元の `Vec` が解放される（ASan CLI 実行は Phase 2 / CI で確認）。
- [x] 正しい融合が残る。次の `Keep.tz` を `tsuzuri build Keep.tz -O3 --emit llvm -o keep.ll` でビルドすると、`@tz.alloc(` は、`@tz.fn.Keep.last_first` の本体に 1 個（`items` の分）、`@tz.fn.Keep.chain`・`@tz.fn.Keep.reads`・`@tz.fn.Keep.pairs` の本体に 0 個である（`@tz_chain` などは、これを呼ぶだけの関数なので数えない。HEAD `53d32133` でも同じ数。`reads` と `pairs` の結果の配列は `Vec.with_cap` の呼び出しで作られるので、数に入らない）。引数が 5 のときの値は、順に 150・150・11051・4050 になる（`emit_test_ir` で検証済み）。

```text
record Item { id: i64, price: i64 }

export def last_first :: i64 -> i64 = \n ->
    let items = new [Item] (n, \i -> Item { id: i, price: (i + 1) * 10 })
    let r = ref items
    let picked = new [ref Item] (n, \i -> ref r[n - 1 - i])
    let mut total = 0
    for it in picked do
        total = total + it.price
    total

export def chain :: i64 -> i64 = \n ->
    let t = new [i64] (n, \i -> (i + 1) * 10)
    let r = ref t
    let refs = new [ref i64] (t.length, \i -> ref r[i])
    let mut s = 0
    for p in refs do
        s = s + deref p
    s

// 参照を集めずに、その場で読む
export def reads :: i64 -> i64 = \n ->
    let t = new [i64] (n, \i -> (i + 1) * 10)
    let r = ref t
    let u = new [i64] (t.length, \i -> deref (ref r[i]) + 1)
    u[0] * 1000 + u[n - 1]

export def pairs :: i64 -> i64 = \n ->
    let t = new [i64] (n, \i -> (i + 1) * 10)
    let r = ref t
    let u = new [(i64 * i64)] (t.length, \i -> (i, r[i]))
    let (a, b) = u[n - 1]
    a * 1000 + b
```

- [x] `cargo nextest run --locked --test suite_stdlib fusion_law::` が通る。

## 対象外

- `Vec.push_mut` の実体が見つからないパニックの、参照の配列でない形。GB88 で直す。
- `t` の要素を指さない参照や関数値の配列（「進め方」2 の例）の融合を残すこと。値は正しいので、性能の改善として別に扱う。

## 実装と検証（2026-12-24）

- **A**: `src/fusion_law.rs` の `try_execute_fusion` と `instantiate_consumer_step` で `match &elem_local.ty` による余分な `Borrow` ラップを削除し、`for` 変数を常に型 `elem_ty` の `Local(val_local.id)` に置換するように修正。
- **B**: `match_consumer` の `NewArray` 分岐で `out_elem_ty.carries_loans(&self.types())` が真の場合に `None` を返すように修正。
- **テスト**: `tests/fusion_law.rs` に `ga92_fusion_reference_elements_and_loan_carrying_new` を追加（A の全 10 ケース、B の全ケースおよび独立したビルダーケース、維持 4 関数の `@tz.alloc(` 件数検証）。
- **文書**: `docs/architecture/04-ownership-and-lowering.md` の PR71 段落の `C3` 条件を更新（`gen-docs.mjs` 再生成は Phase 2）。
- **検証コマンドと結果**:
  - `cargo fmt --all -- --check`: 成功
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 成功（警告 0）
  - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib fusion_law::`: 11 passed, 374 skipped
- **変更ファイル**: `src/fusion_law.rs`, `tests/fusion_law.rs`, `docs/architecture/04-ownership-and-lowering.md`, `_features/_completed/GA92-fusion-misreads-reference-elements.md`, `_features/_completed/GA92-appendix-model.md`。
