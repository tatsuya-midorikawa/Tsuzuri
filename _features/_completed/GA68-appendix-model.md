# GA68 付録: 変数を読んだ後の代入が、読んだ値の証明に使われるモデル

`let mut i` が 1 つ、配列 `xs` が 1 つの小さい式の言語で、値の計算と、`src/ranges_flow.rs` の走査と証明を並べて定義します。
今の規則 `now` は、モデルに書いた 4 つの式 `index`・`range`・`condition`・`branch` で必要な検査を消します（`now_reads_outside`）。調べる式に代入があれば証明しない規則 `own` は、後ろの式が代入する `range`・`tail`・`condition` を防げません（`own_is_not_enough`）。
直した規則 `fixed` は、読んだ時点の事実を使います（GA68 の「追加の調査結果」の修正）。この規則で検査を消した式の値は、必ず範囲内です（`repaired`）。代入のない式では、消える検査は今と同じです（`unchanged`）。読んだ `i` が範囲内だと分かっていれば、後ろのオペランドが `i` に代入しても検査は戻りません（`kept`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! `let mut i` が 1 つ、長さ `len` の配列 `xs` が 1 つ。行番号は、HEAD `53d32133` の `src/ranges_flow.rs` のもの。 -/

abbrev I64 := BitVec 64

/-- `0 <= x && x < len`。境界検査の `icmp ult` と同じ、符号なしの 1 回の比較（`len` は `2^63` 以下）。 -/
def inside (len : Nat) (x : I64) : Bool := x.toNat < len

inductive Exp
  | lit (v : I64)
  | i (seen : Bool)         -- `i` の読み出し。`seen` は、走査がこの読み出しで覚えた事実（直した規則だけが使う）
  | set (v : I64) (e : Exp) -- `{ i = v; e }`
  | band (a b : Exp)        -- `a & b`
  | guarded (t : Exp)       -- `if i >= 0 && i < xs.length then t else 0`

/-- 評価の結果の値と、評価した後の `i`。`docs/language/05-control-and-expressions.md` の「式と評価順序」:
「通常の二項演算、（中略）は、すべて **ソースコードに記述された順序に従って左から右へ** と厳密に正格評価されます。」 -/
def eval (len : Nat) : Exp → I64 → I64 × I64
  | .lit v, i => (v, i)
  | .i _, i => (i, i)
  | .set v e, _ => eval len e v
  | .band a b, i => let p := eval len a i; let q := eval len b p.2; (p.1 &&& q.1, q.2)
  | .guarded t, i => if inside len i then eval len t i else (0, i)

def assigns : Exp → Bool
  | .lit _ | .i _ => false
  | .set _ _ => true
  | .band a b => assigns a || assigns b
  | .guarded t => assigns t

/-- 走査（`Walk`）。`k` は「今の `i` は `xs` の範囲内」が既知か（`mut_locals[i].lt_arrays` に `xs` がある）。 -/
def walk (len : Nat) : Exp → Bool → Exp × Bool
  | .lit v, k => (.lit v, k)
  | .i _, k => (.i k, k)
  | .set v e, _ => let p := walk len e (inside len v); (.set v p.1, p.2) -- 478-479 行。代入が事実を置き換える
  | .band a b, k => let p := walk len a k; let q := walk len b p.2; (.band p.1 q.1, q.2)
  -- 分岐の中の読み出しは、条件が成り立つ場所で走査される（688 行の `Step::Enter`）。後ろへは、分岐の交わりを渡す（499-521 行）。
  | .guarded t, k => let p := walk len t true; (.guarded p.1, k && p.2)

inductive Rule | now | own | fixed deriving DecidableEq

/-- `expr_in_bounds`: 式の値が範囲内だと証明できるか。`k` は、走査が終わった時点の `i` の事実。
`g` は、`if` の条件の事実をもう一度入れているか。 -/
def Rule.proves (r : Rule) (len : Nat) (k g : Bool) : Exp → Bool
  | .lit v => inside len v
  | .i seen => g || (if r = .fixed then seen else k)                      -- 1580-1583 行。直した規則は `seen` を使う
  | .set _ _ => false
  | .band a b => r.proves len k g a || r.proves len k g b                 -- 1642-1645 行
  | .guarded t => inside len 0 && r.proves len k (g || r ≠ .fixed || !assigns t) t -- 1646-1671 行

/-- `value` の検査を消すか。`later` は、`value` の後、判定の前に評価される式。
規則 `own` は、`value` そのものに代入があれば証明しない。 -/
def removes (r : Rule) (len : Nat) (k : Bool) (value later : Exp) : Bool :=
  let p := walk len value k
  r.proves len (walk len later p.2).2 false p.1 && (r ≠ .own || !assigns value)

/-- 検査を消したのに、`i = start` から始めた実行で `value` が範囲外になる。 -/
def Bad (r : Rule) (len : Nat) (start : I64) (value later : Exp) : Prop :=
  removes r len false value later = true ∧ inside len (eval len value start).1 = false
instance : Decidable (Bad r len start value later) := inferInstanceAs (Decidable (_ ∧ _))

/-- `xs[i & { i = 0; -1 }]` -/
def index : Exp × Exp := (.band (.i false) (.set 0 (.lit (-1))), .lit 0)
/-- `for k in i ..< { i = 0; xs.length }` の始まりの値。`step xs i ({ i = 0; left - 1 })` の 2 つ目の引数も同じ形。 -/
def range : Exp × Exp := (.i false, .set 0 (.lit 3))
/-- `i < cap && { cap = xs.length; true }` の `cap`。変数は `cap` で、事実は `0 <= cap <= xs.length`（`len` を 1 増やして表す）。 -/
def condition : Exp × Exp := (.i false, .set 3 (.lit 1))
/-- `xs[if i >= 0 && i < xs.length then ({ i = 9; -1 }) & i else 0]` -/
def branch : Exp × Exp := (.guarded (.band (.set 9 (.lit (-1))) (.i false)), .lit 0)

theorem now_reads_outside : Bad .now 3 9 index.1 index.2 ∧ Bad .now 3 (-1) range.1 range.2 ∧
    Bad .now 4 1000000 condition.1 condition.2 ∧ Bad .now 3 1 branch.1 branch.2 := by decide
/-- 添字の式だけを見る規則は、後ろの式が代入する 2 つの形を防げない。 -/
theorem own_is_not_enough : ¬ Bad .own 3 9 index.1 index.2 ∧ Bad .own 3 (-1) range.1 range.2 ∧
    Bad .own 4 1000000 condition.1 condition.2 ∧ ¬ Bad .own 3 1 branch.1 branch.2 := by decide

/-! ### 直した規則は、すべての式・長さ・初めの値で正しい -/

theorem inside_and (x y : I64) : (inside len x || inside len y) = true → inside len (x &&& y) = true := by
  have := Nat.and_le_left (n := x.toNat) (m := y.toNat)
  have := Nat.and_le_right (n := x.toNat) (m := y.toNat)
  simp [inside]; omega

theorem still (e : Exp) : assigns e = false → (eval len e i).2 = i := by
  induction e generalizing i <;> grind [assigns, eval]

theorem state (e : Exp) : (k = true → inside len i = true) → (walk len e k).2 = true →
    inside len (eval len e i).2 = true := by
  induction e generalizing k i <;> grind [walk, eval]

theorem same_assigns (e : Exp) : assigns (walk len e k).1 = assigns e := by
  induction e generalizing k <;> grind [walk, assigns]

theorem sound (e : Exp) : (k = true → inside len i = true) → (g = true → inside len i = true ∧ assigns e = false) →
    Rule.fixed.proves len k' g (walk len e k).1 = true → inside len (eval len e i).1 = true := by
  induction e generalizing k i g with
  | guarded t ih =>
    have := @ih true i (g || !assigns t)
    grind [walk, eval, assigns, Rule.proves, same_assigns]
  | _ => grind [walk, eval, assigns, Rule.proves, inside_and, still, state, same_assigns]

theorem repaired (len : Nat) (start : I64) (value later : Exp) : ¬ Bad .fixed len start value later := by
  intro ⟨h, bad⟩
  have := sound (i := start) value (k := false) (g := false) (by simp) (by simp) (by simp_all [removes]; exact h)
  simp_all

/-- 代入のない式では、直した規則も今と同じ検査を消す。 -/
theorem unchanged (value later : Exp) : assigns value = false → assigns later = false →
    removes .fixed len k value later = removes .now len k value later := by
  have quiet (e : Exp) (k) : assigns e = false → (walk len e k).2 = k := by
    induction e generalizing k <;> grind [assigns, walk]
  have covered (e : Exp) (k k') : Rule.now.proves len k true e = Rule.now.proves len k' true e := by
    induction e <;> grind [Rule.proves]
  have agree (e : Exp) (k k' g) : assigns e = false →
      Rule.fixed.proves len k' g (walk len e k).1 = Rule.now.proves len k g (walk len e k).1 := by
    induction e generalizing k k' g with
    | guarded t ih => have := @ih true k' true; grind [assigns, walk, Rule.proves, same_assigns]
    | _ => grind [assigns, walk, Rule.proves, same_assigns]
  grind [removes]

/-- 読んだ `i` が範囲内だと分かっていれば、後ろのオペランドが代入しても、直した規則は検査を消す。
2 つ目は `xs[if i >= 0 && i < xs.length then (i & { i = 9; -1 }) else 0]`。 -/
theorem kept : removes .fixed 3 true index.1 index.2 = true ∧
    removes .fixed 3 false (.guarded (.band (.i false) (.set 9 (.lit (-1))))) (.lit 0) = true := by decide
```
