# W45: 結果の型が決まった直接実行の本体が、`do expr`（`!` なし）で終わると、そのオペランドを本体の値として受け入れる

| 項目 | 内容 |
| --- | --- |
| ID | W45 |
| 優先度 | P3（誤ったプログラムを受け入れる側の不具合で、生成コードは「最後の式を返す」本体と同じ。安全性・既存の正しいプログラムの意味には影響しない。文書の規則「裸の `do expr` は `unit` の通常式」と実装が食い違う） |
| 規模 | S |
| 依存 | [W38](W38-top-level-plain-do-misplaced-e1003.md)（構文木の欄 `ComputationStatement::do_keyword` を使う） |
| 後続 | – |
| 状態 | done（2026-12-05。即時 `E1003` 拒否を採用し、`Checker::direct_root` で末尾 `do_keyword` 文を `unit` 期待型で検査。規則 `CTL-037`） |
| 起票 | 2026-12-03（[W38](W38-top-level-plain-do-misplaced-e1003.md) の PR #186 のレビュー 2 往復目の調査で発見。`main` の `42adf7c3` の dev ビルドで確認） |
| 承認 | 自律決定済み（2026-12-05。影響調査で既存例 0 件を確認し、文書仕様と一致する即時 `E1003` 拒否（案 a）を採用） |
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

- [x] m1 が、決定に従って `E1003`（または警告）になる。位置は `do` のオペランド。
- [x] `do Debug.print "x"` のような `unit` のオペランドの `do` で終わる直接実行の本体は、今と同じに受け入れられ、IR が変わらない。
- [x] `tests/fixtures`・`examples`・`tests/conformance` の受け入れ済みのプログラムの IR と診断が、決定で変えると決めたもの以外変わらない。

## 対象外

- ビルダーで組み立てる計算の中の `do expr`（`unit` の式の文として検査済み）。
- `do!`（束縛）の意味。

## 実装と検証（2026-12-05）

### 影響調査と設計決定

- `examples/`・`std/`・`tests/fixtures/`・`tests/conformance/`・`docs/`・`benchmarks/` および `Tsuzuri-Reference`（`docs/expressions/computation-expressions.md`）を走査し、直接実行本体が非 `unit` オペランドの裸の `do expr` で終了する箇所が 0 件であることを確認した。
- 仕様文書（`docs/language.md` および `Tsuzuri-Reference`）がすでに裸の `do expr` を `unit` 型の通常式文として定義しており、暗黙計算・トップレベル・W38/W43/W46 経路も一貫して `E1003` で拒否しているため、案 (a) の即時 `E1003` 拒否を採用した。

### 変更内容

- `src/computation.rs`: `Checker::direct_root` で末尾文が `ComputationStatementKind::Expression(_)` かつ `do_keyword == true` の場合、`direct_block(body)` を `Some(&Type::Unit)` で検査し、その型（`unit` または回復時の `Type::Error`）を末尾 `do` 文の位置（`last.span`）で呼び出し元の期待型と単一化するよう修正した。`direct_block` 自体は変更しないため、正常な `unit` 終端本体の型付き木および LLVM IR は不変であり、`m1` に対してはオペランド位置で単一の `E1003`（`expected unit, found i32`）のみを報告する。
- `tests/computations.rs`: `direct_body_trailing_bare_do_requires_unit` を追加し、`m1`・単一文 `do 42`・型注釈ブロック・`do!` 直後・トップレベル `do!` 入口・直接実行 `if` 分岐・具象型 `then` 後の `else` 分岐・`match!` 腕・`do IO.writeln`・匿名共用体戻り値・単一エラー件数確認・正常 `unit` 終端の IR 不変・通常式/`return` 継続を検証した。
- `spec/rules/CTL.md`・`spec/README.md`・`tests/conformance/CTL/CTL-037-direct-body-trailing-bare-do.tz`: 規則 `CTL-037` と適合性テストを追加した。
- `docs/language/04-computation-and-concurrency.md`・`docs/language.md`: `CTL-037` の仕様記述を追加した（`Tsuzuri-Reference` の `docs/expressions/computation-expressions.md` は現行記述で裸の `do` の `unit` 制約をすでに明記済み）。
- `_features/_completed/W45-direct-body-accepts-do-with-value.md`・`_features/README.md`・`_features/_completed/W38-top-level-plain-do-misplaced-e1003.md`・`_features/_completed/W46-bare-do-body-ending-in-control-statement.md`: チケット完了移動と相互リンクを更新した。

### 検証結果

- ターゲットテスト: `cargo nextest run --locked --test suite_frontend computations::`（36/36 通過）。
- 適合性テスト・仕様検査: `node scripts/conformance.mjs target/debug/tsuzuri.exe --area CTL`（37/37 通過）、`node scripts/check-spec.mjs --require-markers`（278 active・12 retired・283 tests 通過）。
- 回帰パリティ検証: ベースライン（`b8f16ee0`）と変更後の dev バイナリで `examples/*`・`tests/fixtures/*`・`tests/conformance/**`（新規 `CTL-037` 除く全 466 プロジェクト）の `check --json --no-kg`（466 件）および `build --emit llvm -O1 --no-cache --no-kg`（native 190 件・wasm32 173 件）を比較し、差分 0 件を確認した。
- 全テスト・PR 前静的検査ゲート: `cargo clippy --workspace --all-targets -- -D warnings`・`cargo nextest run --locked --workspace`（4,015/4,015 通過）・`node scripts/check-pr-ready.mjs`（9/9 通過）を確認。
