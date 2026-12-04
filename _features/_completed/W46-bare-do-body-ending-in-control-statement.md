# W46: 裸の `do` を含み束縛の無い本体が `if`・`while`・`for` の文で終わると、ビルダーを推論できない `E1018` になる

| 項目 | 内容 |
| --- | --- |
| ID | W46 |
| 優先度 | P3（回避策がある: 裸の `do` を外す、最後の `if` を括弧で囲む、結果の型を注釈する。正しいプログラムを拒否する側の不具合で、受け入れたプログラムの意味は誤らない） |
| 規模 | S〜M（`implicit_prefix` の `direct_controls` を、束縛の無い本体の最後の制御の文にも使えるかの調査を含む） |
| 依存 | [W43](W43-plain-do-in-lambda-returns-unit.md)（`Checker::last_value` と `tail` の条件） |
| 後続 | – |
| 状態 | done |
| 起票 | 2026-12-03（[W43](W43-plain-do-in-lambda-returns-unit.md) の「対象外」の n3 と、[W38](W38-top-level-plain-do-misplaced-e1003.md) の実装中に確認したトップレベルの同じ形。W43 を入れた `main` の dev ビルドで確認） |
| 承認 | 不要（文書の規則「裸の `do expr` は `unit` の通常式」に実装を合わせる修正。今 `E1018` で拒否しているプログラムを受け入れるだけで、受け入れていたプログラムの意味・IR・診断は変えない） |
| 手本にする既存実装 | [W31](W31-top-level-loop-before-do.md) の `direct_controls`（`$entry` の最初の束縛より前の `while`・`for`・`if` の文を、直接実行の形で検査する）、[W43](W43-plain-do-in-lambda-returns-unit.md) の `Checker::last_value` |
| 主な影響ファイル | `src/computation.rs`（`Checker::implicit_root`・`implicit_prefix`）、`tests/computations.rs`、`tests/computations.mjs`、`spec/rules/CTL.md`、`tests/conformance/CTL/`、`docs/language/04-computation-and-concurrency.md` |

## 観測

W43 を入れた `main` の dev ビルド（`target/debug/tsuzuri check`）で確かめた。行は `/` で区切って書く。ラムダの形は `def main :: unit -> i32 = \() ->` の本体の中である。

| # | コード | 結果 |
| --- | --- | --- |
| n3 | `let f = \c ->` / `do Debug.print "a"` / `if c then 1 else 2` の後に `f true` | `3:9: error[E1018]: cannot infer the computation builder; …` |
| n3' | n3 から `do` を外した形 | 受け入れる |
| n3p | n3 の最後を `(if c then 1 else 2)` と括弧で囲んだ形（`c: bool` を注釈） | 受け入れる（W43 の `last_value` が値にする） |
| w1 | `let f = \() ->` / `let mut n = 0` / `do Debug.print "a"` / `while n < 3 do`（本体は `n = n + 1`） | `3:9` の `E1018`（`unit` で終わる本体でも拒否する） |
| w1' | w1 から `do` を外した形 | 受け入れる |
| e1 | トップレベルの `do Debug.print "x"` / `if true then 1 else 2` | `1:1` の `E1018` |
| e1' | e1 から `do` を外した形 | 受け入れる |
| e2 | トップレベルの `let mut n = 0` / `do Debug.print "x"` / `while n < 3 do`（本体は `n = n + 1`） | `1:1` の `E1018` |

## 原因（コード）

- 文の頭の裸の `do` は、その本体を暗黙の計算（`$implicit`）にする（`src/parser.rs` の `implicit_computation_ahead`）。計算の本体では、文の位置の `if`・`while`・`for` は式ではなく `ComputationStatementKind::If`・`While`・`For` になる。
- `Checker::implicit_root` は、ビルダーが決まらない本体で `implicit_prefix` を呼ぶ。`implicit_prefix` は `let`・式の文だけを取り、制御の文で止まる。束縛が無いので最初の束縛からビルダーを推論できず、残りが制御の文なので `cannot_infer_builder`（`E1018`）になる。
- W38・W43 の `tail` は、最後の文が `Expression` のときだけ成り立つ。W31 の `direct_controls` は、`$entry` で最初の束縛が `IO` のときの、束縛より前の制御の文だけを扱う（「最後の文は取らない」）。束縛の無い本体が制御の文で終わる形は、どちらの経路にも入らない。
- トップレベルでは、最後の文が式でないので `direct_entry` が `$entry` にしない（素の `$implicit` のまま）。

## 進め方

1. 束縛（`let!`・`do!`・`match!`・`return!`・`and!`）が無く、文がすべて `let`・`let rec` の組・式の文・制御の文である本体を、直接実行の形（`direct_root`。W31 の D4 と同じ経路）で検査できるかを調べる。`do` の無い同じ本体は通常のブロックとして検査されるので、型付きの木と IR がそれと一致するか、少なくとも意味が一致することを確かめる。
2. 制御の文の本体の中に束縛がある形（`while … do` の中の `do!`）は、ビルダーが `IO` のときだけ直接実行にできる。束縛の無い本体に限るか、W31 と同じ「仮定して検査し、後で確かめる」形にするかを決める。
3. 今受け入れている形（`unit` で終わる本体、ビルダーで組み立てる計算）の IR と診断が変わらないことを、`tests/fixtures`・`examples`・`tests/conformance` と W38・W43 の形で比べる。
4. テスト、適合性の規則（`spec/rules/CTL.md` の次の番号）、文書。

## 受け入れ条件

- [x] n3・w1・e1・e2 が受け入れられ、`do` の無い同じ本体と同じ値・同じ出力になる（native の `-O0`・`-O3`）。
- [x] 束縛を持つ本体（ビルダーで組み立てる計算）の、最初の束縛より前の制御の文の `E1018`（W31 の規則）は変わらない。
- [x] 今受け入れているプログラムの IR と `check --json` が、native と wasm32 で 1 byte も変わらない。

## 対象外

- 型が未定の最後の式を `unit` の文として扱うこと（[W43](W43-plain-do-in-lambda-returns-unit.md) の g2。仕様どおり）。
- `do expr` で終わる直接実行の本体がオペランドを値にすること（[W45](../W45-direct-body-accepts-do-with-value.md)）。

## 実装・検証記録（2026-12-04）

- `src/computation.rs`: 制御文の内部を含めて束縛・ビルダー操作（`let!`・`and!`・`do!`・`match!`・`return`・`return!`・`yield`・`yield!`）が一切無いことを再帰判定する `is_plain_direct_block` と、`body_ends_in_do` の `unit` 制約を保ちつつ `direct_root` へ送る `plain_direct_root` を追加。`Checker::implicit_root` のビルダー未確定経路（および `assumed_direct && builder.is_none()`）で適用し、`check_implicit` でも純粋な直接実行ブロックの `normal_loop_depth` を保持する。制御文内部に束縛やビルダー操作を持つ本体は従来どおり `E1018` を維持する設計（進め方 2 のうち「束縛の無い本体に限る」案）を採用。
- テスト・適合性: `tests/computations.rs` に `control_statements_after_bare_do_without_binds`、`tests/computations.mjs` に `n3`・`w1`・`e1`・`e2` の `-O0`/`-O3` E2E、`spec/rules/CTL.md` に `CTL-036` と `tests/conformance/CTL/CTL-036-bare-do-control-statement.tz` を追加。
- 回帰検証: `examples/*`・`tests/fixtures/*`・`tests/conformance/**` の全 488 プロジェクトで修正前後の `check --json` および `build --emit llvm -O1`（native・`wasm32`）が 0 差分（1 byte 単位一致）。`n3`・`w1`・`e1`・`e2` の `-O0`/`-O3` 実行結果が `do` 無し本体と完全一致することを確認。
