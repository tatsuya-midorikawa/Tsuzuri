# GA57: コンパイル時評価で、`while` の条件の中の `break`・`continue` が、外側のループではなくその `while` に働き、実行時と違う値が定数になる

| 項目 | 内容 |
| --- | --- |
| ID | GA57 |
| 分類 | 不具合（コンパイル時評価の結果が、実行時と食い違う） |
| 優先度 | P2（診断なしに、実行時と違う値が定数として確定する。ただし、`const def` の `while` の条件の中に `break`・`continue` を書く形はまれ） |
| 規模 | S |
| 依存 | [PW06](../../_perfs/_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) |
| 後続 | [PW11](../../_perfs/_completed/PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md) |
| 関連 | [PR62](../../_perfs/_completed/PR62-static-drop-plan-for-moved-values.md)（実行時の下降と `src/last_use.rs` は、同じ形を外側のループへ働かせるように直した。この不具合は、そのレビューで見つけた） |
| 親 | [PW11](../../_perfs/_completed/PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md) |
| 状態 | done |
| 起票 | 2026-12-19（PR62 の独立レビューで、`while` の条件の中のジャンプを調べたときに見つけた。`main`（`f74e03dd`）から同じ結果で、PR62 が持ち込んだものではない。独立レビューは未実施） |
| 承認 | 不要（コンパイル時評価の結果を、実行時の意味にそろえる修正） |
| 影響 | `const` の初期化式や `const def` の中の `while` の条件に、`break`・`continue` を書いたプログラム |
| 主な影響ファイル | `src/const_machine.rs`（`run_loop`、`jump`）, `tests/const_eval.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 言語の規則では、`break` は最も内側のループから抜けます（[docs/language/05-control-and-expressions.md](../../docs/language/05-control-and-expressions.md)）。`while` の条件の式は、その `while` の外側にあるので、条件の中の `break`・`continue` は、外側のループに働きます（[docs/architecture/04-ownership-and-lowering.md](../../docs/architecture/04-ownership-and-lowering.md) の解放計画の節）。実行時のコード生成は、この規則どおりです。
- コンパイル時評価の `src/const_machine.rs` は、`run_loop` で `Task::Loop(Loop::While(..), ..)` を先に積み、その後に `Task::WhileTest` と条件の評価を積みます。`jump` は、積んだタスクを `Task::Loop` が出るまで取り除くので、条件の中の `break`・`continue` は、その `while` 自身の `Task::Loop` で止まり、外側のループに届きません。
- 再現:

```text
const def counted :: i64 -> i64 = \stop ->
    let mut total = 0
    for k in 0 ..< 3 do
        while { total = total + 1; if k == stop then break; false } do break
        total = total + 10
    total

const BROKEN: i64 = counted 1

@inline(never)
def number :: i64 -> i64 = \n -> n

IO {
    do! IO.print $"compile time {BROKEN}, run time {counted (number 1)}"
}
```

  実行すると `compile time 33, run time 12` と出ます。`k = 1` で条件の中の `break` が `for` を抜けるので、正しい値は 12（`k = 0` で 1 + 10、`k = 1` で 1 を足して抜ける）です。コンパイル時評価は、`break` が `while` だけを抜けるので、`k = 1` の後も `total + 10` と `k = 2` の反復を続け、33 になります。
- 診断は出ません。`const BROKEN` は 33 のまま、実行ファイルに埋め込まれます。

## 進め方

1. `const_machine.rs` の `while` の条件の評価中は、`jump` が、その `while` の `Task::Loop` を飛び越えて外側の `Task::Loop` へ働くようにする。条件が終わった後（`WhileTest` の後）に `Task::Loop` を積む形が、最も小さい変更になる見込みである。本体の評価と `continue` の戻り先が変わらないことを、手順 2 のテストで確かめる。
2. `tests/const_eval.rs` に、条件の中の `break` と `continue`、外側が `for` の場合と `while` の場合、外側にループがない場合を足す。期待値は、実行時の結果（同じ関数を `@inline(never)` の値で呼んだ結果）と手計算の値の両方で確かめる。
3. 外側にループがない `while` の条件の中の `break`・`continue` が、実行時のコード生成でどう扱われるか（拒否か、`while` を抜けるか）を確かめ、評価器の結果をそれにそろえる。

## 受け入れ条件

- [x] 上の再現が `compile time 12, run time 12` になる。
- [x] 条件の中の `break` と `continue`、外側が `for` と `while` の場合のテストが通り、実行時の結果と一致する。
- [x] 条件の中にジャンプのない `while` と、本体の中の `break`・`continue` の結果が変わらない。

## 対象外

- 実行時の下降と `src/last_use.rs`（PR62 で直した）。

## 完了の記録（2026-12-21）

- `src/const_machine.rs`: `Task::WhileTest(&'a TypedExpr, usize)` にループ入口のスタック高 `height` を持たせ、`K::While` と `run_loop` の `Loop::While` では `Task::Loop` を積まずに `Task::WhileTest(expression, height)` と `Task::Eval(condition)` を積むように変更した。`while_test` は条件が `true` のときにだけ `Task::Loop(Loop::While(expression), height)` を積んで本体を評価し、`false` では `Task::Loop` を pop せずに `unit` を積む。これにより、条件式の評価中の `break`・`continue` は外側の `Task::Loop` へ到達し、本体内の `break`・`continue` は引き続き内側の `while` に働く。
- 外側にループがない `while` の条件式中の `break`・`continue` は、型検査（`src/control.rs` の `normal_loop_depth` と `src/check/checker_expr.rs` の `DiagnosticKind::JumpOutsideLoop`）で `const def`・通常の関数の双方とも `E1023`（`jump_outside_loop`）として拒否されるため、コンパイル時評価器の結果はすでに実行時とそろっている。
- `tests/const_eval.rs`: `const_eval_while_condition_jump_targets_enclosing_loop` を追加し、再現例（`counted 1 == 12`、`0 == 1`、`2 == 23`、`5 == 33`）、外側 `for` での条件内 `continue`（`34`）、外側 `while` での 2 周目の条件内 `break`（`1305`）・`continue`（`3711`）、本体内 `break`・`continue`（`312`）について LLVM IR 上の定数畳み込みと `-O0`・`-O3` 実行バイナリの `@inline(never)` 呼び出し結果の一致、および外側ループなしの `E1023` 拒否を確認した。
- 検証: `cargo fmt --all -- --check`、`cargo test --locked --test suite_frontend const_eval`（9 passed; 0 failed）、`cargo clippy --workspace --lib --bins -- -D warnings` がすべて成功した。
