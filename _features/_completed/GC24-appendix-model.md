# GC24 付録: 型の位置で使う定数の、リテラルの型の最小のモデル（Lean 4.37.1）

[チケット](GC24-type-level-const-comparisons-evaluated-at-64-bits.md) の反例の核です。式は、整数リテラル、`i64` の定数、`+`・`*`・`<<<`、`if`、`==`・`>`、`&&` だけにしました。トラップする演算は省きました。
`typedI`・`typedB` は仕様の値です。`fastI false`・`fastB false` は今の `fast_eval_expr`、`true` は、`i64` の被演算子がない比較を評価する前に遅延する規則です。
`now_wrong` は今の規則の反例、`fixed_right` は、直した規則ではすべての式の値が仕様と一致する証明です。

```lean
inductive Op where | add | mul | shl          -- `+`、`*`、`<<<`
inductive Cmp where | eq | gt                 -- `==`、`>`

mutual
/-- 整数の式。`lit` は接尾辞のないリテラル、`i64` は接尾辞 `i64` のリテラルか、`i64` と宣言した名前付きの定数 -/
inductive IE where
  | lit (v : Int) | i64 (v : Int) | bin (op : Op) (a b : IE) | ite (c : BE) (a b : IE)
inductive BE where
  | cmp (op : Cmp) (a b : IE) | and (a b : BE)
end

/-- 幅 `w` の折り返しと、幅でマスクするシフト量 -/
def Op.run {w : Nat} (a b : BitVec w) : Op → BitVec w
  | .add => a + b | .mul => a * b | .shl => a <<< (b.toNat % w)

def Cmp.run {w : Nat} (a b : BitVec w) : Cmp → Bool
  | .eq => a == b | .gt => b.slt a

/-- `i64` の被演算子があるか（シフト量も数える。`if` の条件は数えない）。1 つあれば、比較の両辺が `i64` になる -/
def anchored : IE → Bool
  | .lit _ => false | .i64 _ => true
  | .bin _ a b | .ite _ a b => anchored a || anchored b

/-! ### 仕様の値: 型が決まらないリテラルは `i32`（06 章「数値仕様」） -/
mutual
def typedI (w : Nat) : IE → BitVec w
  | .lit v | .i64 v => .ofInt w v
  | .bin op a b => op.run (typedI w a) (typedI w b)
  | .ite c a b => if typedB c then typedI w a else typedI w b
def typedB : BE → Bool
  | .cmp op a b =>
    if anchored a || anchored b then op.run (typedI 64 a) (typedI 64 b) else op.run (typedI 32 a) (typedI 32 b)
  | .and a b => typedB a && typedB b
end

/-! ### `fast_eval_expr` の写し（src/const_type_expr.rs:1363-1616）。`none` は `FastEvalOutcome::Defer` -/
mutual
def fastI (fixed : Bool) : IE → Option (BitVec 64)
  | .lit v | .i64 v => some (.ofInt 64 v)                         -- 1385-1396 行
  | .bin op a b => do return op.run (← fastI fixed a) (← fastI fixed b)    -- 1520-1550 行
  | .ite c a b => do if ← fastB fixed c then fastI fixed a else fastI fixed b
def fastB (fixed : Bool) : BE → Option Bool
  | .cmp op a b =>                                                -- 1482-1519 行
    if fixed && !(anchored a || anchored b) then none             -- 直した規則: 被演算子を評価する前に遅延する
    else do return op.run (← fastI fixed a) (← fastI fixed b)
  | .and a b => do if ← fastB fixed a then fastB fixed b else return false
end

/-- 型の位置で使う定数の値。遅延した定数は、型検査した後の値になる（1950 行） -/
def boolConst (fixed : Bool) (c : BE) : Bool := (fastB fixed c).getD (typedB c)
def i64Const (fixed : Bool) (e : IE) : BitVec 64 := (fastI fixed e).getD (typedI 64 e)

/-! ### 反例: 今の規則 -/
/-- `65536 * 65536 > 0` -/
def big : BE := .cmp .gt (.bin .mul (.lit 65536) (.lit 65536)) (.lit 0)
/-- `(if A > 3 then 65536 else 1) * 65536 > 0`（`A` は `i64` の定数 5） -/
def branch : BE :=
  .cmp .gt (.bin .mul (.ite (.cmp .gt (.i64 5) (.lit 3)) (.lit 65536) (.lit 1)) (.lit 65536)) (.lit 0)

theorem now_wrong :
    boolConst false big = true ∧ typedB big = false ∧
    boolConst false branch = true ∧ typedB branch = false ∧
    boolConst false (.cmp .eq (.bin .shl (.lit 1) (.lit 32)) (.lit 1)) = false ∧
    typedB (.cmp .eq (.bin .shl (.lit 1) (.lit 32)) (.lit 1)) = true ∧
    -- `const N: i64 = if 65536 * 65536 > 0 then 3 else 5`
    i64Const false (.ite big (.lit 3) (.lit 5)) = 3 ∧ typedI 64 (.ite big (.lit 3) (.lit 5)) = 5 := by decide

/-! ### 直した規則は、すべての式で仕様と同じ値になる -/
mutual
theorem fastI_right : ∀ e v, fastI true e = some v → typedI 64 e = v
  | .lit _, _, h | .i64 _, _, h => by simpa [fastI, typedI] using h
  | .bin op a b, v, h => by
    simp only [fastI, Option.bind_eq_bind, Option.bind_eq_some_iff] at h
    obtain ⟨x, hx, y, hy, h⟩ := h
    simpa [typedI, fastI_right a x hx, fastI_right b y hy] using h
  | .ite c a b, v, h => by
    simp only [fastI, Option.bind_eq_bind, Option.bind_eq_some_iff] at h
    obtain ⟨x, hx, h⟩ := h
    cases x <;> simp only [typedI, fastB_right c _ hx, ite_true, ite_false, Bool.false_eq_true] at h ⊢
    · exact fastI_right b v h
    · exact fastI_right a v h
theorem fastB_right : ∀ c v, fastB true c = some v → typedB c = v
  | .cmp op a b, v, h => by
    cases anchor : anchored a || anchored b <;> simp only [fastB, anchor, Bool.not_true, Bool.not_false, Bool.and_true,
      Bool.and_false, ite_true, ite_false, Bool.false_eq_true, Option.bind_eq_bind, Option.bind_eq_some_iff] at h
    · contradiction
    · obtain ⟨x, hx, y, hy, h⟩ := h
      simpa [typedB, anchor, fastI_right a x hx, fastI_right b y hy] using h
  | .and a b, v, h => by
    simp only [fastB, Option.bind_eq_bind, Option.bind_eq_some_iff] at h
    obtain ⟨x, hx, h⟩ := h
    cases x <;> simp only [typedB, fastB_right a _ hx, ite_true, ite_false, Bool.false_eq_true] at h ⊢
    · simpa using h
    · simpa using fastB_right b v h
end

theorem fixed_right (c : BE) (e : IE) : boolConst true c = typedB c ∧ i64Const true e = typedI 64 e := by
  constructor
  · unfold boolConst; cases h : fastB true c <;> simp [fastB_right c _, h]
  · unfold i64Const; cases h : fastI true e <;> simp [fastI_right e _, h]
```
