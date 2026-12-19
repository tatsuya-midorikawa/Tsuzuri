# GA58: `match` の `when` ガードの中のラムダ式が、束縛した変数を捕捉して呼び出すと、暗黙の複製が `copies::sites` に載らず、dev ビルドのコンパイラが panic する

| 項目 | 内容 |
| --- | --- |
| ID | GA58 |
| 分類 | 不具合（複製の一覧の漏れ。dev ビルドの内部検査が panic する） |
| 優先度 | P3（release ビルドは panic せず、プログラムの結果も正しい。複製を数える診断が、この複製を報告しない見込みである） |
| 規模 | S |
| 依存 | [PW06](../_perfs/_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) |
| 後続 | [PW11](../_perfs/PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md) |
| 関連 | [PR65](../_perfs/_completed/PR65-consuming-call-at-last-use-of-closure-values.md)（関数値の最後の呼び出しの複製。PR65 の再確認の独立レビューで見つけたが、`main` の古い dev ビルドでも同じで、PR65 が持ち込んだものではない）, [PM07](../_perfs/_completed/PM07-copy-elision.md)（`copies::sites` の複製の一覧を使う） |
| 親 | [PW11](../_perfs/PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md) |
| 状態 | todo |
| 起票 | 2026-12-19（PR65 の再確認の独立レビューで、生成プログラムの比較が dev ビルドの内部検査で止まった 5 件（seed 91036・91163・91170・95064・95133）を調べて、最小のプログラムにした。`main` の古い dev ビルド `c57944a8b` でも同じである。独立レビューは未実施） |
| 承認 | 不要（診断の漏れの修正。生成するコードと結果は変えない） |
| 影響 | コンパイラの dev ビルド（`debug_assertions`）。release ビルドは検査を走らせない |
| 主な影響ファイル | `src/copies.rs`（`sites`）, `src/llvm.rs`（`check_copy_inventory`）, `tests/` のうち複製の一覧を調べるもの（手順 1 で決める） |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def total_vec :: own Vec<i64> -> i64 = \v ->
    let mut t = 0
    for i in 0 ..< Vec.len (ref v) do t = (t * 31 + v[i]) % 1000003
    t
def eat_vec :: own i64 -> (i64 -> i64) = \n ->
    let v = Vec.of_array [n, n + 1, n * 2]
    \x -> total_vec (Vec.push_owned x v)

@inline(never)
def t :: own i64 -> i64 = \n ->
    match Some (eat_vec n) with
    | Some h2 when (Array.fold (\(x3: i64) (y4: i64) -> (h2 y4 + x3) % 1000003) 0 [1, 2]) % 2 == 0 -> 7
    | Some _ -> n
    | None -> n
def main :: unit -> i32 = \() ->
    Debug.print $"{t 3}"
    0
```

- dev ビルド（`cargo build`）のコンパイラで `tsuzuri run . -O0` を実行すると、panic します。

```text
thread 'main' panicked at src/llvm.rs:5348:5:
implicit clone at Some(0):359..361 in Main.t is missing from copies::sites
```

  release ビルドのコンパイラ（`main` の `f74e03dd`）は、`3` を出力します。手計算の結果も 3 です（`h2 1` が 93404、`h2 2` が 93405 で、折り畳みの値は 186809 になり、奇数なのでガードは偽です）。
- `check_copy_inventory`（`src/llvm.rs`、`#[cfg(debug_assertions)]`）は、コード生成が書く暗黙の複製がすべて `copies::sites` にあるかを確かめます。doc コメントのとおり、`copies::sites` は `W1006` と PM07 が使う一覧です。release ビルドは検査を走らせないので、この複製は一覧に載らないままです。複製を数える診断（`W1006`、`@no_copy` など）が、この形の複製を報告しない見込みですが、確かめていません。
- ガードの中のラムダ式が、パターンで束縛した変数（ここでは `h2`）を捕捉して呼び出すときに起きます。生成プログラムの比較で同じ検査が止めた 5 件（seed 91036・91163・91170・95064・95133）も、この形で説明できると、レビュー担当は判断しました。

## 進め方

1. `copies::sites` が、`when` ガードの中のラムダ式の捕捉（`h2` の複製）を数えない理由を、`src/copies.rs` で特定する。
2. 一覧に載せる。dev ビルドの検査が通ることと、同じ形の複製を `@no_copy` の関数が報告することを確かめる（手順 1 で原因が決まってから、報告する診断を決める）。
3. 回帰テストを足す。上の再現プログラムで、dev ビルドの検査が通ることと、結果が 3 になることを確かめる（`tests/` は dev ビルドで走る）。

## 受け入れ条件

- [ ] 上の再現プログラムが、dev ビルドで panic せず、`3` を出力する。
- [ ] `when` ガードの中のラムダ式が捕捉した変数の複製が、`copies::sites` に載る。
- [ ] 生成する IR と実行結果が、変わらない（`-O0`・`-O3`、Native と WebAssembly）。

## 対象外

- 関数値の最後の呼び出しの複製を省く規則（PR65）。
