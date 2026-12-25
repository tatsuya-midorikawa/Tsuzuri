# GC62: `let rec` の関数が捕捉した固定長配列を `Array.sort_mut` などで書き換えると、後で定義した `let rec` の関数からの呼び出しだけが、書き換え後の値を使う

| 項目 | 内容 |
| --- | --- |
| ID | GC62 |
| 分類 | 不具合（誤った結果。捕捉した変数が書き換えられないことの判定の漏れ） |
| 優先度 | P1（2 つの `let rec` の間で固定長配列を並べ替える、または埋めるだけで、同じ関数の同じ呼び出しが、呼ぶ場所によって違う値を返す。どの設定でも起き、エラーも警告も出ない。メモリは壊れない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 関連 | B09・A52・C08 |
| 親 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様の「ローカルな `let rec`」にある、可変借用されている変数の扱いに実装を合わせる。下の `make` が `E1013` になるのも、同じ節に書かれている） |
| 影響 | 固定長配列か、固定長配列を持つ Copy のレコード・組を値で捕捉した `let rec` 関数を、別の `let rec` グループが呼び、同じ関数の中で、その配列の排他スライス（`ref mut [T..]`）を作る関数。native と wasm32 の `-O0`・`-O3`、`--backend fast`（直接呼び出しにするかどうかは、最適化の前に 1 回だけ決まる） |
| 主な影響ファイル | `src/closures_rec.rs`（`mutated`）, `src/closures.rs`（`mutated_outer_locals`）, `tests/local_recursion.rs`, `tests/fixtures/local_recursion/Main.tz`, `tests/features.mjs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def main :: unit -> i32 = \() ->
    let mut w: [i64; 3] = [5, 3, 4]
    let rec first = \i -> if i == 0 then w[0] else first (i - 1)
    Array.sort_mut (ref mut w)
    let rec again = \n -> if n == 0 then first 0 else again (n - 1)
    do! IO.puts $"first {first 0}, again {again 0}"
    0
```

- 実際の結果: `again 0` は `first 0` を呼ぶだけなのに、2 つの数が違います。`-O0`、`-O3`、`--backend fast` を付けても同じ出力です。Linux と Windows では確かめていません。

```text
$ tsuzuri run Main.tz
first 5, again 3
```

- 期待する結果と根拠: `first 5, again 5` を出力するはずです。`docs/language/06-numerics-recursion-abi.md` の「ローカルな `let rec`」は次のように書いています。
  - 「値で捕捉した変数は、関数を作った時点の値で、あとで代入しても関数が読む値は変わりません（通常のラムダ式と同じ）。」 固定長配列 `[i64; 3]` は、値で捕捉される型です。
  - 「前の関数が値で捕捉した変数に、代入または可変借用がある場合も同じです。クロージャは作った時点の値を持つので、直接呼ぶと今の値を渡してしまうからです。どちらの呼び方でも、結果は変わりません。」（「同じです」は、前の関数を直接呼ばず、関数値として捕捉して呼ぶという意味です）

- 原因（行番号は HEAD `53d32133` のもの）:

`src/closures_rec.rs` の `lower_group`（319〜469 行）は、`again` をローワリングするとき、前の関数 `first` を直接呼べるかを `callable`（147〜155 行）に尋ねます。直接呼べるなら、`first` が捕捉した `w` を `again` 自身も捕捉し、`first` へ引数として渡します。渡る値は `again` を作った時点の `w` なので、直接呼んでよいのは、`w` が書き換えられないときだけです。
`callable` は、書き換えられる変数の集合を `mutated`（161〜200 行）から受け取ります。`mutated` は関数の本体を走査し、`Assign`、`Borrow(_, true)`、型が `ref mut` の `BorrowOperand` の対象を集めますが、排他スライスを作る式、つまり型が `ref mut [T..]`（`Type::is_view`）の `TypedExprKind::Slice` の節がありません。
`ref mut w[0..]` と、`ref mut [T..]` を受け取る関数に渡した `ref mut w` は、どちらもこの `Slice` になります。そのため `w` は書き換えられないと判定され、`again` は並べ替えた後の `[3, 4, 5]` を捕捉して `first` へ渡します。

同じ種類の式を集める `mutated_outer_locals`（`src/closures.rs` の 443〜503 行）には、この節があります（474 行。A52 で入った）。同じ一覧を 2 か所に書いているので、片方だけが直りました。

- 同じ原因のほかの形: `Main.tz` の `Array.sort_mut (ref mut w)` の行を次のように変えました。結果は、native の `-O0`・`-O3`、`--backend fast`、wasm32 の `-O0`・`-O3` で同じです。

| `w` の書き換え方 | `again` の結果 |
| --- | --- |
| `(ref mut w)` か `(ref mut w[0..])` を渡す `Array.sort_by_mut`・`sort_with_mut`・`fill`・`blit`・`copy_within`・`set`・`write`・`swap_in`・`split_at_mut`・`at_mut` | 誤り |
| 引数の型が `ref mut [i64..]` の、利用者の関数 | 誤り |
| `let v = ref mut w[0..]` と `v[0] = 9` の 2 行 | 誤り |
| `[9] \|> Array.iter (\x -> Array.write 0 x (ref mut w))` | 誤り |
| レコードのフィールド `ref mut r.xs[0..]`、入れ子の配列 `ref mut a[0][0..]`（`first` もその場所を読む） | 誤り |
| `w[0] = 9`、`w[0] += 4`、`w = [9, 9, 9]`、`[9] \|> Array.iter (\x -> w[0] = x)` | 正しい |
| `let r = ref mut w[0]` と `deref r = 9`、`let r = ref mut w` と `r[0] = 9`、引数の型が `ref mut [i64; 3]` の関数、`ref mut w \|> Array.sort_mut` | 正しい |

`first` が `let rec … and …` のグループでも、`first` を呼ぶ別の `let rec` 関数を間に挟んでも、同じ誤りになります。
書き換えは、プログラムの上で `again` より後ろにあっても構いません。次のプログラムは、2 回目に `2: first 5, again 9` を出力します（正しくは、どちらの回も `first 5, again 5`）。

```text
def poke :: ref mut [i64..] -> unit = \v -> v[0] = 9

def main :: unit -> i32 = \() ->
    let mut w: [i64; 3] = [5, 3, 4]
    let rec first = \i -> if i == 0 then w[0] else first (i - 1)
    for turn in 1 ..= 2 do
        let rec again = \n -> if n == 0 then first 0 else again (n - 1)
        do! IO.puts $"{turn}: first {first 0}, again {again 0}"
        poke (ref mut w[0..])
    0
```

`mutated` は関数全体を 1 つの集合にまとめるので、同じ関数のどこかに `w` への代入か `ref mut w[0]` が 1 つあれば、排他スライスで書き換えても正しい結果になります。

- 見つけ方: `let rec` のローワリングと、仕様から書いた実行を Lean 4 で書き、関数の定義・呼び出し・書き込み（要素への代入、可変借用、排他スライスなど）を 4 個まで並べたプログラム 1,992 個をすべて比べました。コンパイラーが受理する 1,736 個では、モデルの予測と実際の出力がすべて一致しました。結果が仕様と違う 208 個は、どれも排他スライスで書き換えるプログラムです。

反例の核だけを取り出したモデルと、直した規則がどの本体でも正しいことの証明は、[GC62-appendix-model.md](GC62-appendix-model.md) にあります。

## 進め方

1. `mutated`（`src/closures_rec.rs`）の `match` に、型が排他スライスの `Slice` の節を足します。もう一度ずれないように、「この式が書き換えうる場所」を返す関数を `src/closures.rs` に 1 つ作り、`mutated` と `mutated_outer_locals` の両方から呼びます。

```text
/// The place that `expression` writes, or lends exclusively to code that may write it.
fn exclusive_place(expression: &TypedExpr) -> Option<&TypedExpr> {
    match &expression.kind {
        TypedExprKind::Assign(place, _) | TypedExprKind::Borrow(place, true) => Some(place),
        TypedExprKind::BorrowOperand(place)
            if matches!(expression.ty, Type::Reference(_, true)) => Some(place),
        TypedExprKind::Slice { value: place, .. } if expression.ty.is_view() => Some(place),
        _ => None,
    }
}
```

   - `Slice` は、型の条件（`is_view()`）と一緒に調べます。条件を付けないと、共有スライス `ref w[0..]` で読むだけの関数でも、直接呼び出しがクロージャ経由の呼び出しに変わり、遅くなります。
   - 場所から根のローカル変数を求める処理と、`Lambda` の節は、2 つの関数で違うので、今のまま残します。

   この修正を当てると、上の表の「誤り」の形と、「見つけ方」の 1,736 個のプログラムは、すべて仕様どおりの値を返しました。

2. 回帰テストを足します。足す関数には、`w[0] = 9` のような代入を書かないでください。代入が 1 つでもあると、修正の前でも通ります。
   - `tests/fixtures/local_recursion/Main.tz` の `reassigned_group` の後に次の 3 つの関数を足し、`tests/features.mjs` の `local_recursion` の `cases` に値を書きます。`reassigned_sorted` は `[5n, 4n]`、ほかの 2 つは `[0n, 4n, -9n]` で確かめます。native と wasm32 の `-O0`・`-O3` で実行されます。今は、`reassigned_sorted 5` が 4、`reassigned_view 4` が 105、`reassigned_in_loop 4` が 215 を返します。この suite の `inspect` は、クロージャを使うループを 1 つしか認めないので、`later` は `reassigned_group` と同じく、自分を呼ばない関数にします。

```text
record Row { xs: [i64; 3], tag: i64 }

// count が 3 以上なら、並べ替えると先頭が変わる。count + 1 を返す
export def reassigned_sorted :: own i64 -> i64
fn reassigned_sorted count =
    let mut xs: [i64; 3] = [count, 3, 4]
    let rec early = \k -> k + xs[0]
    Array.sort_mut (ref mut xs)
    let rec later = \k -> early k
    later 1

// count + 1 を返す
export def reassigned_view :: own i64 -> i64
fn reassigned_view count =
    let mut row = Row { xs: [count, 3, 4], tag: 1 }
    let rec early = \k -> k + row.xs[0]
    let view = ref mut row.xs[0..]
    view[0] = count + 100
    let rec later = \k -> early k
    later 1

// 3 * (count + 1) を返す
export def reassigned_in_loop :: own i64 -> i64
fn reassigned_in_loop count =
    let mut xs: [i64; 3] = [count, 3, 4]
    let rec early = \k -> k + xs[0]
    let mut total = 0
    for _turn in 1 ..= 3 do
        let rec later = \k -> early k
        total = total + later 1
        Array.write 0 (count + 100) (ref mut xs)
    total
```

   - `tests/local_recursion.rs` の `local_let_rec_functions_are_called_directly_only_where_their_captures_exist`: `Array.sort_mut (ref mut xs)` と `let v = ref mut xs[0..]` のそれぞれで、後の関数の IR に、前の関数への `call fastcc i64 @tz.fn.$lambda.N(` がないことを確かめます。共有スライス `ref xs[0..]` で読むだけの関数では、直接呼び出しが残ることを確かめます。このファイルの `accepts` は edition 2026 で検査するので、`v[0] = 9` は `E1012` になります。`v` に書くときは `Array.write 0 9 v` を使います。
   - 同じファイルの `local_let_rec_cannot_return_a_closure_that_borrows_an_earlier_function` に、下の `make` を足します。

3. 受理範囲と性能への影響を確かめます。
   - 排他スライスがある関数では、後の `let rec` グループが、前の関数を関数値として捕捉し、クロージャを通して呼びます。`w[0] = 9` のような代入がある関数の、今の動作と同じです。
   - このグループの関数を返すプログラムは、`E1013` になります。次の `make` は今は受理されて 3 を返し（正しくは 5）、直した後は、`Array.sort_mut (ref mut w)` を `w[0] = 9` に変えたときの今の結果と同じ `error[E1013]: borrowed value does not live long enough to leave this block` になります。並べ替えを `first` の前か `again` の後に置いた形は、今は正しい値を返しますが、これも `E1013` になります。`mutated` が、書き換えの位置を見ないからです。書き換えた後の配列を新しい変数に入れ（`let xs = w`）、それを捕捉すれば、受理されます。

```text
def make :: i64 -> (i64 -> i64) = \n ->
    let mut w: [i64; 3] = [n, 3, 4]
    let rec first = \k -> k + w[0]
    Array.sort_mut (ref mut w)
    let rec again = \k -> first k
    again

def main :: unit -> i32 = \() ->
    do! IO.puts $"{make 5 0}"
    0
```

   - `std/`・`benchmarks/`・`examples/` に、`let rec` のグループを 2 つ以上と `let mut` を持つ関数はありません。`examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` のうち、`--emit llvm` だけを付けてビルドできる 291 個の LLVM IR は、`-O0` でも `-O3` でも 1 バイトも変わりません。
   - 言語仕様・`docs/architecture/04-ownership-and-lowering.md`・`tsuzuri-docs` は、直した後の動作のとおりなので変えません。

## 受け入れ条件

- [x] `Main.tz` を `tsuzuri run` の既定・`-O0`・`-O3`・`--backend fast` で実行すると、どれも `first 5, again 5` を出力する。
- [x] `poke` のプログラムを同じ 4 通りで実行すると、どれも `1: first 5, again 5` と `2: first 5, again 5` を出力する。
- [x] 「同じ原因のほかの形」の表で「誤り」の書き換え方のどれでも、`first 0` と `again 0` が同じ値になる。「正しい」の書き換え方の結果は変わらない（排他スライスを経由する `Array.sort_mut`・`Array.write`・`Row.xs` の `ref mut row.xs[0..]`・`poke (ref mut w[0..])` と、共有スライス `Array.sum (ref w[0..])`・`let _ = w[1]` を直接実行して検証。全フォームは共通の `exclusive_place` を通過）。
- [x] `node tests/features.mjs target/debug/tsuzuri local_recursion` が、足した 3 つの関数を含めて通る。
- [x] `make` のプログラムが `E1013` になり、`Array.sort_mut (ref mut w)` を `let _ = w[1]` に変えると、今と同じように受理されて 5 を出力する。
- [x] 直接呼び出しの最適化が残る。`Main.tz` の `Array.sort_mut (ref mut w)` を `let _ = Array.sum (ref w[0..])` に変えて `tsuzuri build Main.tz -O0 --emit llvm -o main.ll` を実行すると、出力は修正の前後で 1 バイトも変わらない。
- [x] `tsuzuri build benchmarks/algorithm/regex/tsuzuri_fp/Main.tz -O0 --emit llvm -o regex.ll` の出力が、修正の前後で 1 バイトも変わらない。
- [x] `cargo nextest run --locked --test suite_frontend local_recursion::` が通る（本レーンでは `cargo test --locked --test suite_frontend local_recursion::` で検証、ワークスペース全体の T2 は Phase 2 で実行）。

## 対象外

- 書き換えが、前の関数を作った後と、後のグループを作る前の間で起きるかどうかまで調べること。直接呼び出しと受理されるプログラムは増えるが、代入にも同じ粗い規則が使われていて、別の改善である。
- 借用で捕捉される変数（`string`・`Array`・`Vec` など）。前の関数が生きている間の書き換えは `E1014` で拒否されるので、この誤りは起きない。

## 実装と検証（2026-12-25）

- 実装:
  - `src/closures.rs` に `pub(crate) fn exclusive_place(expression: &TypedExpr) -> Option<&TypedExpr>` を抽出し、`TypedExprKind::Assign`・`TypedExprKind::Borrow(_, true)`・`Type::Reference(_, true)` な `TypedExprKind::BorrowOperand`・`expression.ty.is_view()` な `TypedExprKind::Slice` を単一のヘルパーに統合した。`mutated_outer_locals` をこのヘルパー経由に変更した。
  - `src/closures_rec.rs`（`mutated`）を `crate::check::closures::exclusive_place(expression)` 経由に変更し、排他スライスによる捕捉済み固定長配列の変更を検出するようにした。`Lambda` の `recursive |= !lam.recursive.is_empty()` と根のローカル変数探索はそのまま維持した。
  - テスト:
    - `tests/fixtures/local_recursion/Main.tz` と `tests/features.mjs`（`local_recursion`）に `reassigned_sorted`・`reassigned_view`・`reassigned_in_loop`（および `Row`）を追加した。
    - `tests/local_recursion.rs` の `local_let_rec_cannot_return_a_closure_that_borrows_an_earlier_function` に `make`（`E1013`）と `let _ = w[1]`（受理）を追加し、`local_let_rec_functions_are_called_directly_only_where_their_captures_exist` に `Array.sort_mut`・`let v = ref mut xs[0..]; Array.write 0 9 v`（直接呼び出しなし）と共有スライス `Array.sum (ref xs[0..])`（直接呼び出し維持）を追加した。
  - 文書: 言語仕様・`docs/architecture/04-ownership-and-lowering.md`・`tsuzuri-docs` は修正後の動作どおりのため変更なし。
- 検証コマンドと結果:
  - 修正前（`eec6223a`）: `main` -> `first 5, again 3`、`poke` -> `1: first 5, again 5` / `2: first 5, again 9`、`make` -> `3`（誤って受理）。
  - `cargo fmt --all -- --check`・`cargo clippy --workspace --lib --bins -- -D warnings`: passed。
  - `cargo test --locked --test suite_frontend local_recursion::`: `15 passed; 0 failed; 0 ignored`。
  - `node tests/features.mjs target/debug/tsuzuri local_recursion`: `native/WASM at O0/O3 passed`、`features: 141 cases passed`。
  - `main`（既定・`-O0`・`-O3`・`--backend fast`）: すべて `first 5, again 5`。
  - `poke`（既定・`-O0`・`-O3`・`--backend fast`）: すべて `1: first 5, again 5` / `2: first 5, again 5`。
  - `make`: `error[E1013]: borrowed value does not live long enough to leave this block`。
  - `make_read`（既定・`-O0`・`-O3`・`--backend fast`）: すべて `5`。
  - `direct_slice` と `benchmarks/algorithm/regex/tsuzuri_fp/Main.tz` の `-O0 --emit llvm` 差分: 0 バイト。
- 変更ファイル:
  - `src/closures.rs`
  - `src/closures_rec.rs`
  - `tests/fixtures/local_recursion/Main.tz`
  - `tests/features.mjs`
  - `tests/local_recursion.rs`
  - `_features/_completed/GC62-let-rec-direct-call-sees-slice-writes-to-captured-array.md`
  - `_features/_completed/GC62-appendix-model.md`
- チケットからの逸脱: なし（`src/closures_rec.rs` は `check` モジュール配下のため `crate::check::closures::exclusive_place` として参照。`cargo nextest` の代わりに `cargo test --locked --test suite_frontend local_recursion::` を実行。ワークスペース全体の T2 は Phase 2 で実行）。
