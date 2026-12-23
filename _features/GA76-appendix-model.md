# GA76 付録: 展開した関数の引数が、書き換えた後の式に残るモデル

引数が 1 つの関数を展開する簡約器を、小さい式の言語で書いたものです。`match` のアームを書き換えない経路（A）と、深さの上限で止まる経路（B）を、`src/llvm_simplify.rs` から写しました。
今の規則 `now` は、名前を 2 つ以上束縛するアームで引数を残します（`unrewritten_arm`）。`ref p.x` は上限の 1 つ手前の深さだけで、`ref p.x.y` は 2 つ手前と 1 つ手前で引数を残します（`depth_limit`）。
直した規則 `fixed` では、どの式を、どの深さから書き換えても、引数は残りません（`repaired`）。
深さの上限は、短い反例で済むように 32 ではなく 5 にしました。書き換え前のアームを 2 つの枝へ写すときの変数の付け替えと、利用者の `Drop` は省きました。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 引数が 1 つの関数 `\p -> body` の展開。`src/llvm_simplify.rs` の `rewrite` は `body` を 1 回だけ走査し、`p` を
呼び出し側の変数に置き換える。行番号は HEAD `53d32133` のもの。 -/

inductive Expr
  | param                                        -- `p`。展開した後は、宣言がどこにもない
  | caller                                       -- 呼び出し側の変数。`p` はこれに置き換わる
  | num
  | op (a b : Expr)                              -- `a + b`
  | field (base : Expr)                          -- `base.x`
  | lend (place : Expr)                          -- `ref place` と、代入 `place = …` の左辺
  | ite (a b : Expr)                             -- `if … then a else b`
  | make (some : Bool) (payload : Expr)          -- `Some payload` か `None`
  | seq (a b : Expr)                             -- `let x = a` の後の `b`
  | only (v : Expr) (names : Nat) (arm : Expr)   -- アームが 1 つの `match v with | Some (x₁, …) -> arm`
  | case (v : Expr) (names : Nat) (arm other : Expr) -- `match v with | Some (x₁, …) -> arm | None -> other`
  deriving DecidableEq

/-- `p` が残っている。`emit_place`（src/llvm/emitter_expr.rs:4300）は、宣言のない変数でパニックする。 -/
def leaks : Expr → Bool
  | .param => true
  | .caller | .num => false
  | .field a | .lend a | .make _ a => leaks a
  | .op a b | .ite a b | .seq a b | .only a _ b => leaks a || leaks b
  | .case v _ a b => leaks v || leaks a || leaks b

/-- `apply_subst_only`（3681〜3701 行）。簡約はせず、置き換えだけをする。 -/
def subst : Expr → Expr
  | .param => .caller
  | .caller => .caller
  | .num => .num
  | .field a => .field (subst a)
  | .lend a => .lend (subst a)
  | .make s a => .make s (subst a)
  | .op a b => .op (subst a) (subst b)
  | .ite a b => .ite (subst a) (subst b)
  | .seq a b => .seq (subst a) (subst b)
  | .only v n a => .only (subst v) n (subst a)
  | .case v n a b => .case (subst v) n (subst a) (subst b)

inductive Rule | now | fixed deriving DecidableEq

/-- 規則 G（`try_rule_g_construct`、1464〜1610 行）。値が `Some payload` か `None` と分かる `match` を、選んだアームに
置き換える。アームが 2 つ以上の名前を束縛し、残りのアームがないときは `none`（1595 行の条件が偽になる）。 -/
def ruleG (arms : Nat) (some : Bool) (payload : Expr) (names : Nat) (arm other : Expr) : Option Expr :=
  if !some then .some (.seq payload other)
  else if names ≤ 1 then .some (.seq payload arm)
  else if arms > 1 then .some (.only (.make some payload) names arm)
  else none

/-- 規則 H（`push_match_into_tails`、1682〜1798 行）。`match` を、値の `if` の枝に入れる。`arm` と `other` は書き換える前の
アーム、`arm'` と `other'` は書き換えた後のアーム。 -/
def push (r : Rule) (names : Nat) (arm arm' other' : Expr) : Expr → Expr
  | .ite a b => .ite (push r names arm arm' other' a) (push r names arm arm' other' b)
  | .make s a => match ruleG 1 s a names arm' other' with
    | some e => e
    | none => .only (.make s a) names (if r = .now then arm else arm') -- 1768〜1772 行: 書き換える前のアームを使う
  | v => .case v names arm' other'

/-- `MAX_DEPTH`（93 行）。実際は 32。 -/
def limit := 5

/-- `rewrite`（827〜929 行）と、場所を書き換える `rewrite_place`（931〜1039 行。`place` が真）。 -/
def rewrite (r : Rule) (place : Bool) (d : Nat) (e : Expr) : Expr :=
  if limit ≤ d then
    if place && r = .now then e else subst e                           -- 932〜934 行（`place`）と、829〜835 行
  else match e with
    | .param | .caller => .caller
    | .num => .num
    | .op a b => .op (rewrite r false (d+1) a) (rewrite r false (d+1) b)
    | .field a => .field (rewrite r place (d+1) a)
    | .lend a => .lend (rewrite r true d a)
    | .ite a b => .ite (rewrite r false (d+1) a) (rewrite r false (d+1) b)
    | .make s a => .make s (rewrite r false (d+1) a)
    | .seq a b => .seq (rewrite r false d a) (rewrite r false d b)
    | .only v n a => .only (rewrite r false (d+1) v) n (rewrite r false (d+1) a)
    | .case v n a b =>
      let arm := rewrite r false (d+1) a
      let other := rewrite r false (d+1) b
      match rewrite r false (d+1) v with
      | .make s x => (ruleG 2 s x n arm other).getD .num
      | .ite x y => push r n a arm other (.ite x y)
      | v => .case v n arm other

/-! ### 反例 -/

/-- A: `\p -> match (if … then Some (1, 2) else None) with | Some (x₁, …) -> 1 + p | None -> p` -/
def matched (names : Nat) : Expr := .case (.ite (.make true .num) (.make false .num)) names (.op .num .param) .param
/-- 名前を 2 つ束縛するアームだけで、`p` が残る。 -/
theorem unrewritten_arm : (List.range 4).map (fun n => leaks (rewrite .now false 0 (matched n))) = [false, false, true, true] := by
  decide

/-- B: `e` を、`n` 個の演算の下に置く。 -/
def under (n : Nat) (e : Expr) : Expr := n.repeat (fun e => .op e .num) e
/-- `ref p.x` は深さ `limit - 1` だけで、`ref p.x.y` は深さ `limit - 2` と `limit - 1` で残る。`ref p` は残らない。 -/
theorem depth_limit :
    (List.range 9).filter (fun n => leaks (rewrite .now false 0 (under n (.lend .param)))) = [] ∧
    (List.range 9).filter (fun n => leaks (rewrite .now false 0 (under n (.lend (.field .param))))) = [4] ∧
    (List.range 9).filter (fun n => leaks (rewrite .now false 0 (under n (.lend (.field (.field .param)))))) = [3, 4] := by
  decide

/-! ### 直した規則では、どの式でも、どの深さから始めても、`p` が残らない -/

theorem subst_clean (e : Expr) : leaks (subst e) = false := by
  induction e <;> simp_all [subst, leaks]

theorem push_clean (v : Expr) (hv : leaks v = false) (ha : leaks a' = false) (ho : leaks o' = false) :
    leaks (push .fixed n a a' o' v) = false := by
  induction v <;> grind [push, ruleG, leaks]

theorem repaired (e : Expr) : leaks (rewrite .fixed place d e) = false := by
  induction e generalizing place d <;> grind [rewrite, leaks, subst_clean, push_clean, ruleG]
```
