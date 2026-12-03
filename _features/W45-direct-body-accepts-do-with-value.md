# W45: 結果の型が決まった直接実行の本体が、`do expr`（`!` なし）で終わると、そのオペランドを本体の値として受け入れる

| 項目 | 内容 |
| --- | --- |
| ID | W45 |
| 優先度 | P3（誤ったプログラムを受け入れる側の不具合で、生成コードは「最後の式を返す」本体と同じ。安全性・既存の正しいプログラムの意味には影響しない。文書の規則「裸の `do expr` は `unit` の通常式」と実装が食い違う） |
| 規模 | S |
| 依存 | [W38](_completed/W38-top-level-plain-do-misplaced-e1003.md)（構文木の欄 `ComputationStatement::do_keyword` を使う） |
| 後続 | – |
| 状態 | todo |
| 起票 | 2026-12-03（[W38](_completed/W38-top-level-plain-do-misplaced-e1003.md) の PR #186 のレビュー 2 往復目の調査で発見。`main` の `42adf7c3` の dev ビルドで確認） |
| 承認 | **要承認**（今受け入れているプログラムを `E1003` で拒否する変更になる。edition で分けるか、警告を経るかを決める） |
| 手本にする既存実装 | `src/computation.rs` の `value_ends_in_do` と `Checker::last_value`（W38・W43。最後の式の値の位置にある本体が `do expr` の文で終わるとき、最後の式を `unit` として検査する）、`Checker::implicit_prefix`（式の文を `_: unit` の束縛として検査する） |
| 主な影響ファイル | `src/computation.rs`（`direct_block`・`Checker::direct_root`）、`tests/computations.rs`、`spec/rules/CTL.md`、`tests/conformance/CTL/`、`docs/language/04-computation-and-concurrency.md` |

## 観測

`main` の `42adf7c3` の dev ビルド（`target/debug/tsuzuri check`）で確かめた。行は `/` で区切って書く。

| # | コード | 結果 |
| --- | --- | --- |
| m1 | `def main :: unit -> i32 = \() ->` の本体が `do Debug.print "x"` / `do 42` | 受け入れる（`do 42` の `42` が `main` の結果になる） |
| t1 | トップレベルの `do Debug.print "x"` / `do 42` | `2:4: error[E1003]: expected unit, found i32`（文書どおり） |
| b1 | トップレベルの `do Debug.print "outer"` / `{ do 42i32 }` | `2:6` の `E1003`（文書どおり） |

m1 は、`do` を外した `42` と同じ扱いになっている。文書（`docs/language.md` の「ビルダー名を省略した本体」、`Tsuzuri-Reference` の `docs/expressions/computation-expressions.md`）は、裸の `do expr` を `unit` 型の通常式を文として実行するものと定めるので、m1 は t1 と同じ `E1003` が正しい。

## 原因（コード）

- 構文解析器（`src/parser.rs` の `computation_statement`）は、`do expr` と `expr` をどちらも `ComputationStatementKind::Expression(expr)` にする。W38 が `ComputationStatement::do_keyword` を足すまで、構文木はこの 2 つを区別できなかった。
- 結果の型がビルダーの型でない本体（`def main :: unit -> i32` の本体など）は、`Checker::direct_context` が直接実行に決め、`Checker::direct_root` が `direct_block(body)` を期待する型で検査する。`direct_block` は最後の `Expression` の文を、`do` と書いたかどうかによらずブロックの値にする。
- 素の `$implicit` の経路（期待する型が無い・未定）は `implicit_prefix` が式の文を `_: unit` の束縛として検査するので、t1・b1 は `E1003` になる。W38・W43 の最後の式の経路は、`value_ends_in_do` が同じ結果を保つ。食い違うのは、期待する型が決まっていて直接実行になる本体だけである。

## 進め方

1. 影響の調査: `tests/fixtures`・`examples`・`tests/conformance`・`std/`・`Tsuzuri-Reference` の例に、直接実行の本体が `unit` でないオペランドの `do` で終わる形があるかを数える（`do_keyword` が真の最後の文で、期待する型が `unit` でないもの）。
2. 決定（要承認）: (a) すぐ `E1003` にする、(b) 次の edition から `E1003` にし、今の edition では警告にする、のどちらか。1 の件数で選ぶ。
3. `direct_block`（または `direct_root`）で、最後の文が `do_keyword` のとき、その式を `unit` の文として検査し、ブロックの値を `()` にする。`unit` で終わる本体の型付きの木と IR は変えない。
4. テスト（`tests/computations.rs`）、適合性の規則（`spec/rules/CTL.md` の次の番号）、文書。

## 受け入れ条件

- [ ] m1 が、決定に従って `E1003`（または警告）になる。位置は `do` のオペランド。
- [ ] `do Debug.print "x"` のような `unit` のオペランドの `do` で終わる直接実行の本体は、今と同じに受け入れられ、IR が変わらない。
- [ ] `tests/fixtures`・`examples`・`tests/conformance` の受け入れ済みのプログラムの IR と診断が、決定で変えると決めたもの以外変わらない。

## 対象外

- ビルダーで組み立てる計算の中の `do expr`（`unit` の式の文として検査済み）。
- `do!`（束縛）の意味。
