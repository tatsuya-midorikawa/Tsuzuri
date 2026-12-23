# GC51: `tsuzuri fmt` が、丸括弧の先頭の前置演算子の後ろに空白を入れる（`f (-1)` が `f (- 1)`、`(!ok)` が `(! ok)` になる）

| 項目 | 内容 |
| --- | --- |
| ID | GC51 |
| 分類 | 不具合（整形の規則の不統一） |
| 優先度 | P3（見た目だけの問題で、プログラムの意味は変わらない。ただし `std/` の 94 行がこの形になっている） |
| 規模 | S |
| 依存 | GC38（C の 4。先に直さないと、今は整形できる `(~ ~ ~n)` が拒否される） |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | G05・GA80（同じ `Hints::prefixes` を使う） |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（構文のモデルと実装を比べて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（G05 が決めた前置演算子の規則に合わせる） |
| 影響 | `tsuzuri fmt` と LSP の整形。1 つの式を囲む丸括弧の先頭にある `-`・`+`・`!`・`~` |
| 主な影響ファイル | `src/formatter.rs`（`print_tokens`、`Hints::prefixes`）, `tests/formatter.rs`, `std/`（94 行）, `std/tensor/*.part`（8 行）, `benchmarks/`（44 行）, `tests/fixtures/`（3 行） |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def twice :: i64 -> i64 = \x -> x * 2

def main :: unit -> i32 = \() ->
    let n = 3
    let ok = false
    let a = twice (-1) + (~n)
    let b = [-1, -n]
    let _c = (-n, 0)
    if (!ok) && !ok then
        do! IO.puts $"{a} {b.length} {-n + 1}"
    0
```

- 実際の結果: `tsuzuri fmt Main.tz` は、次の 2 行だけを変えます。配列・タプル・括弧のない式の前置演算子は変わりません。`{(-n)}` と `((-n))` と `(+n)` にも、同じ空白が入ります。

```text
    let a = twice (- 1) + (~ n)
    if (! ok) && !ok then
```

- 期待する結果と根拠: このプログラムは変わらないはずです。G05 の「将来の full formatting rules」は、前置演算子の目標の規則を「operand との間に不要 space を入れない。ただし `- 1` は `-1` へは変えない」と決めていて、括弧のない式はすでにこの規則で整形されます。`docs/architecture/03-frontend-and-types.md` も、フォーマッタは「単項演算子」の構造位置を参照すると書いています。言語仕様には、前置演算子の空白についての文はありません。

- 原因（行番号は HEAD `53d32133` のもの）: `Canonical::expression`（`src/formatter.rs` 1253 行）は、前置演算子の位置として `expression.span.start` を記録します。パーサーは、丸括弧の中の式が 1 つのとき、その式の範囲を丸括弧まで広げます（`src/parse_control.rs` 385 行、`src/parser.rs` 6677 行）。記録されるのは `(` の位置になり、`spacing`（1019 行）は演算子を見つけられず、2 項演算子と同じ空白を入れます。タプルと配列の要素の範囲は広がらないので、正しく動きます。

- 見つけ方: 式の構文を Lean 4 のモデルで書き、453,063 個の式を整形して、構文木が変わらないことを確かめる途中で見つけました。反例は構文木ではなく空白だけの違いなので、モデルは付けていません。

## 進め方

1. `print_tokens` で、`hints.prefixes` の位置にあるトークンが `(` なら、続く `(` を飛ばした最初のトークンの位置も `hints.prefixes` に足します。`((-n))` も同じ規則で直ります。範囲が `(` から始まる前置演算子の式では、括弧を飛ばした最初のトークンは必ずその演算子です。パーサーと AST は変えません。
2. `spacing` は変えません。修正後は、`(! ok)` と `(~ n)` の空白が消えます。`(- 1)` と `(+ 1)` は、G05 の規則どおり、書かれた空白が残ります【推定】。
3. このため、すでに空白が入った `(- 1)` は `fmt` では戻りません。`std/`・`benchmarks/`・`tests/fixtures/` の 141 行と、`std/tensor/*.part` の 8 行を、`(- ` から `(-`、`(! ` から `(!`、`(~ ` から `(~` へ置き換えます。`std/Tensor.tz` の 8 行は、`.part` を直してから `node scripts/gen-docs.mjs` で作り直します（`std/Tensor.tz` だけを直すと、`gen-docs.mjs --check` が失敗します）。次のコマンドで、149 行の一覧が出ます。`std/` のトラップの位置を期待値に持つテストがあれば、列がずれるので合わせます。

```text
grep -rnE '\(- [a-z0-9(]|\(! [a-z(]|\(~ [a-z(]' std benchmarks tests/fixtures --include='*.tz' --include='*.tt' --include='*.tc' --include='*.part'
```

4. `tests/formatter.rs` の `spacing_preserves_calls_indices_generics_and_prefix_operators` に、受け入れ条件の形を足します。

## 受け入れ条件

- [ ] 再現プログラムで `tsuzuri fmt --check Main.tz` が終了コード 0 になる。
- [ ] `f (-1)`・`f (-n)`・`((-n))`・`(+n)`・`(!ok)`・`(~n)`・`(~ ~ ~n)`・`$"{(-3)}"` が整形で変わらず、`(! ok)` は `(!ok)`、`(~ n)` は `(~n)` になる。
- [ ] 2 項演算子の空白が残る: `(a-1)` は `(a - 1)`、`((-a)-b)` は `((-a) - b)` になる。`let value = - 1` は変わらない。
- [ ] 「進め方」3 の `grep` が 0 行になり、`node scripts/gen-docs.mjs --check` と `cargo nextest run --locked --test suite_frontend formatter::` が通る。

## 対象外

- 書かれた `- 1` を `-1` に詰めること（G05 の決定を変える）。
