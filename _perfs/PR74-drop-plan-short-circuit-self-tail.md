# PR74: `DropPlan`（`src/llvm_drop_plan.rs::Planner::tail`）の短絡評価 `&&`/`||` 自己末尾再帰対応（動的解放フォールバック・冗長 `llvm.memset` / `null` に対する解放呼び出しの除去）

| 項目 | 内容 |
| --- | --- |
| ID | PR74 |
| 分類 | 性能改善（コード生成・静的解放計画） |
| 優先度 | P2（`PR69` Phase 5 の `&&`/`||` 自己末尾再帰で `if` 書き換え版と同じ静的解放・スロット引き継ぎ経路に乗せる） |
| 規模 | S |
| 依存 | [PW07](_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md) |
| 後続 | [PW21](PW21-wave21-p2-codegen-tail-calls-wasm-coverage-and-compile-time.md) |
| 関連 | [PR62](_completed/PR62-static-drop-plan-for-moved-values.md)（静的解放計画 `DropPlan`）, [PR63](_completed/PR63-owned-aggregate-slot-forwarding-within-functions.md)（所有集約値スロット引き継ぎ）, [PR69](_completed/PR69-self-tail-loop-normalization-before-analyses.md)（Phase 5 の `&&`/`||` 自己末尾再帰化） |
| 親 | [PW21](PW21-wave21-p2-codegen-tail-calls-wasm-coverage-and-compile-time.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証 `D4_OwnershipDropPlan.lean`・`D4_OwnershipDropPlan.fst` で発見し、HEAD `bcec3845` の LLVM IR・Clang `-O3` 出力で `if` 等価形との IR の差を確認済み。Clang `-O3` 後も差が残るのは実証 1 だけで、実行時間と命令数は未計測。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（意味論・公開 ABI を変えない内部最適化。等価な `if ... then ... else false` と同じ静的解放計画を適用する） |
| 改善する劣位 | [PR69](_completed/PR69-self-tail-loop-normalization-before-analyses.md) Phase 5 により `FunctionEmitter::emit_tail`（`src/llvm/emitter_expr.rs:2520`）は右辺に自己末尾再帰を含む `&&` / `||` を短絡リターン＋末尾分岐として下降するが、`DropPlan` 側の `Planner::tail`（`src/llvm_drop_plan.rs:1336-1361`）が `Binary(BinaryOp::And | BinaryOp::Or, left, right)` を未対応のまま `_ =>` の腕で処理している。そのため、安全なフォールバック（`moved_parts` の `make_dynamic`）が呼ばれて所有仮引数が動的解放に切り替わり、等価な `if` 書き換え版と比べて (1) Clang `-O3` でも消えない冗長 `llvm.memset` ゼロ埋めと `readonly` 属性の喪失、(2) 最適化前 IR・`-O0`・`--backend fast` での、`null` に対する毎反復の冗長な解放呼び出し（実証 2 では `@"tz.drop.rec.Main.Node"`。`@tz.free` になるのは、所有仮引数を `own Vec<i64>` にして左辺で消費する変形）、(3) 所有仮引数を `let y = x` で別の束縛へ移してから使う変形での `PR63` スロット引き継ぎの無効化（実証 1・2 のプログラムでは起きない）が起きる |
| 手本にする既存実装 | `src/llvm/emitter_expr.rs:2520-2548`（`emit_tail` の `BinaryOp::And | BinaryOp::Or` 分岐）、`src/llvm_drop_plan.rs:1345-1356`（`Planner::tail` の `TypedExprKind::If` 分岐） |
| 主な影響ファイル | `src/llvm_drop_plan.rs`（`Planner::tail`・単体テスト）, `tests/drop_plan.rs` |
| 計測対象 | 下掲の `walk_and` vs `walk_if` の `--emit llvm` IR・Clang `-O3` IR と、`check_and` vs `check_if` の `--emit llvm` IR（Clang `-O3` 後は差が 0 になるので対象外）での `llvm.memset` / `@tz.free` / `@tz.drop` / `readonly` 件数、`benchmarks/handoff` での命令数比較 |

## 現状と実証

Lean 4（`D4_OwnershipDropPlan.lean::pr74_check_and_counterexample`, `pr74_walk_and_counterexample`）および F*（`D4_OwnershipDropPlan.fst`）で `DropPlan` と `emit_tail` の整合性を形式モデル化した結果、メモリ安全性自体は `moved_parts`（`src/llvm_drop_plan.rs:1632-1637`）の `let Some(leave) = ... else { if moves != 0 { self.make_dynamic(id); } return Vec::new(); };`（計画にない出口では、ムーブを書き込み済みの局所変数を動的解放に切り替える）によって保たれている一方、以下の 2 パターンで静的解放計画が必ず失敗することを確認しました。

### 実証 1: `walk_and` vs `walk_if`（Clang `-O3` でも冗長 `llvm.memset` 96 B が残存し `readonly` を喪失）

```text
record Big { a: Vec<i64>, b: Vec<i64>, c: Vec<i64>, d: Vec<i64> }

@inline(never)
def inspect_big :: ref Big -> i64
fn inspect_big x = Vec.len (ref x.a) + Vec.len (ref x.b) + Vec.len (ref x.c) + Vec.len (ref x.d)

@inline(never)
def rec walk_and :: own Big -> i64 -> bool
fn rec walk_and x n =
    if n <= 0 then inspect_big (ref x) > 0
    else (inspect_big (ref x) > 0) && walk_and x (n - 1)

@inline(never)
def rec walk_if :: own Big -> i64 -> bool
fn rec walk_if x n =
    if n <= 0 then inspect_big (ref x) > 0
    else (if inspect_big (ref x) > 0 then walk_if x (n - 1) else false)

def make_big :: i64 -> Big
fn make_big k =
    Big { a: Vec.push_owned k (Vec.empty()), b: Vec.push_owned k (Vec.empty()), c: Vec.empty(), d: Vec.empty() }

let mut n = 5
Debug.print (walk_and (make_big 1) n)
Debug.print (walk_if (make_big 1) n)
```

HEAD `bcec3845` の `--emit llvm` の出力を、`$entry` だけ外部リンケージに書き換えてから Clang `-O3` で最適化すると、次の結果になります。`--emit llvm` は全関数を `internal` で出力するので、書き換えないと Clang `-O3` が全関数を削除します。
- `walk_if`: 引数 `%arg0` に `readonly` が付与され、出口の `llvm.memset` は **0 回**。
- `walk_and`: `Planner::tail` が短絡経路（`x` 生存）と右辺経路（`x` ムーブ済み）を合流させて `x` を `doubt`（動的）にするため、出口で 4 フィールド計 96 バイトの `tail call void @llvm.memset.p0.i64(..., i8 0, i64 24, i1 false)` が **Clang `-O3` 後も残存**し、`readonly` も失われます。

### 実証 2: `check_and` vs `check_if`（最適化前の IR で、毎反復、`null` に対する冗長な `@"tz.drop.rec.Main.Node"` 呼び出しとゼロストアを出力）

```text
union Node = Empty | Cons of i64 * Node

@inline(never)
def peek :: ref Node -> i64
fn peek xs =
    match xs with
    | Empty -> 0
    | Cons (v, _) -> v

@inline(never)
def consume :: own Node -> i64
fn consume xs =
    match xs with
    | Empty -> 0
    | Cons (v, _) -> v

@inline(never)
def rec check_and :: own Node -> i64 -> bool
fn rec check_and xs n =
    if n <= 0 then peek (ref xs) >= 0
    else (consume xs >= 0) && check_and (Cons (n, Empty)) (n - 1)

@inline(never)
def rec check_if :: own Node -> i64 -> bool
fn rec check_if xs n =
    if n <= 0 then peek (ref xs) >= 0
    else (if consume xs >= 0 then check_if (Cons (n, Empty)) (n - 1) else false)

let mut n = 5
Debug.print (check_and (Cons (7, Empty)) n)
Debug.print (check_if (Cons (7, Empty)) n)
```

`xs` は左辺 `consume xs` でムーブ済みですが、`Planner::tail` が右辺 `check_and (...)` に対する `Exit::Tail(right.span)` を記録しないため、`emit_self_tail_jump` 内の `drop_all()` で `moved_parts` が計画からこの出口を得られず、`xs` はムーブを書き込み済み（`moves != 0`）なので `make_dynamic(xs)` が呼ばれます。結果として、最適化前の IR（`-O0` と `-O3` で同一）では、等価な `check_if` がループ内で解放呼び出し 0 回・ゼロストア 0 回であるのに対し、`check_and` は毎反復で `load` + `call void @"tz.drop.rec.Main.Node"(ptr %v13)`（常に `null`）+ `store ptr zeroinitializer` を生成します。この差は Clang `-O3` で消え、最適化後の `check_and` と `check_if` はブロックのラベル名以外同一です。

## 進め方

1. **`Planner` への `self_tail` 参照の引き渡し（`src/llvm_drop_plan.rs`）**:
   - `DropPlan::analyze` / `Planner` が該当関数の `Option<&self_tail::Plan>`（または `has_self_tail_in` 判定）を参照できるようにする。
2. **`Planner::tail`（`src/llvm_drop_plan.rs:1336-1361`）へ `BinaryOp::And | BinaryOp::Or` 腕を追加**:
   - `FunctionEmitter::emit_tail`（`src/llvm/emitter_expr.rs:2520-2548`）と厳密に同じ条件 `self.has_self_tail_in(right)` のとき:
     1. `self.take(left)` を評価する。
     2. 短絡リターン側の状態（`self.flow.clone()`）に対して `self.leave(Exit::Tail(key(expression.span)), self.owned.clone())` を記録する（`emit_tail` の `shortcut` ブロックの `self.drop_all()` に対応）。
     3. 同じ状態から `self.tail(right)` を走査する（`emit_tail` の `evaluate_right` ブロックの `self.tail(right)` に対応）。
3. **監査モード（`TSUZURI_DROP_PLAN=audit`）と回帰テストの検証**:
   - `src/llvm_drop_plan.rs` の単体テストに `check_and`・`walk_and` および `||` 版のテストを追加し、`is_static` が `true` かつ各 `Exit::Tail` のムーブ状態が正確であることを確認する。
   - `TSUZURI_DROP_PLAN=audit` 下で実行して動的監査トラップが 0 件であることを確認し、`walk_and` と `walk_if` の Clang `-O3` IR で冗長 `llvm.memset` が 0 回・`readonly` 付与となることを確認する。

## 受け入れ条件

- [ ] `walk_and` および `check_and`（および `||` 変種）で所有仮引数が `DropPlan::is_static == true` になる。
- [ ] `walk_and` の Clang `-O3` 出力から冗長 `llvm.memset` が 0 回になり、`%arg0` に `readonly` が付与される。
- [ ] `check_and` の生成 LLVM IR の自己末尾ジャンプ先ブロックから、`null` に対する冗長な `@"tz.drop.rec.Main.Node"` 呼び出しと `store ... zeroinitializer` が消える。
- [ ] `TSUZURI_DROP_PLAN=audit` および既存の `tests/drop_plan.rs`・`tests/tail_recursion.rs`・`tests/features.mjs` がすべて通過する。

## 対象外

- `&&` / `||` の右辺に自己末尾再帰を含まない通常式（`emit_tail` も非末尾式として評価するため、`Planner::tail` の既存 `_ =>` 経路で一致している）。
