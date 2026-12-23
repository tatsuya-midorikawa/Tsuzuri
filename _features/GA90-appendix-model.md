# GA90 付録: 添字・長さ・引数に書いた型変換を外して式を比べる判定のモデル

添字、長さ、別の関数へ渡す引数に書く式を、型変換・借用・`deref` の重なりとして定義し、仕様どおりの値と型を、`src/fusion_law.rs` の判定と比べます。
今の判定は、GA90 の A の 1 つ目のプログラムで 33586 の代わりに 44850 を返し（`now_reads_other_elements`）、2 つ目のプログラムで型を変えます（`now_changes_the_type`）。B の `narrow`・`widened`・`by_ref` では、別の値か別の型の引数を渡します（`now_wrong`）。
`Cast` を外さない規則では、添字と長さがいつも正しい値と型になります（`fixed_value`・`fixed_type`）。B は、型の比較も足したときだけ、すべての式で正しくなります（`both_are_needed`・`fixed_right`）。
引数をそのまま渡す関数は、直した後も飛ばされます（`still_skipped`）。`counts` は、「見つけ方」に書いた B の個数です。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 添字、長さ、別の関数へ渡す引数に書く式。行番号は HEAD `53d32133` の `src/fusion_law.rs` のもの。 -/

inductive Ty | int (signed : Bool) (bits : Nat) | float | ref (t : Ty) deriving DecidableEq
abbrev i64 : Ty := .int true 64
abbrev i32 : Ty := .int true 32
abbrev i8 : Ty := .int true 8
abbrev i8u : Ty := .int false 8

/-- `x` は、ループの変数 `i`、長さ `t.length`、関数の仮引数 `k` のどれか。 -/
inductive Expr | x | cast (t : Ty) (e : Expr) | borrow (e : Expr) | deref (e : Expr) deriving DecidableEq

/-! ### 式の意味（`docs/language/06-numerics-recursion-abi.md` の「数値仕様」）
「整数のビット幅縮小変換は下位ビットをそのまま保持し、拡大変換は元の整数の符号性に従って正しく符号拡張またはゼロ拡張を行います。」 -/

/-- `x` の型が `a` のときの、式の型。`none` は、型検査が拒む式。 -/
def type (a : Ty) : Expr → Option Ty
  | .x => some a
  | .cast t e => match type a e with | some (.ref _) | none => none | some _ => some t
  | .borrow e => (type a e).map .ref
  | .deref e => match type a e with | some (.ref t) => some t | _ => none

def convert : Ty → Int → Int
  | .int false b, v => v % 2 ^ b
  | .int true b, v => (v + 2 ^ (b - 1)) % 2 ^ b - 2 ^ (b - 1)
  | _, v => v

/-- `x` の値が `v` のときの、式の値。参照は、指す先の値で表す。 -/
def value (v : Int) : Expr → Int
  | .x => v
  | .cast t e => convert t (value v e)
  | .borrow e | .deref e => value v e

/-! ### `peel_shared_ref`（3152〜3163 行） -/

/-- `casts` が真なら今の関数。偽なら、`Cast` を外さない、直した関数。 -/
def peel (casts : Bool) : Expr → Expr
  | .x => .x
  | .cast t e => if casts then peel casts e else .cast t e  -- 3155 行
  | .borrow e | .deref e => peel casts e                    -- 3156〜3159 行

/-! ### A. 添字と長さ（`is_local_ref` 3165 行、`is_length_of` 3180 行）
`peel e` が `x` なら、`t[e]` は `t[i]` と、`e` は `t.length` と同じものとして扱われる。 -/

/-- `(i as i8u) as i64` -/
def low : Expr := .cast i64 (.cast i8u .x)

/-- `for i in 0 ..< n do s = s + t[e]`（`t[k]` は `k`）の結果。`e` が `i` と見なされると、`t[i]` が足される。 -/
def total (casts : Bool) (e : Expr) (n : Nat) : Int :=
  (List.range n).foldl (fun (s : Int) (i : Nat) => s + if peel casts e = .x then (i : Int) else value i e) 0

set_option maxRecDepth 10000 in
theorem now_reads_other_elements : total true low 300 = 44850 ∧ total false low 300 = 33586 := by decide

/-- `t.length as f64` は、`i64` の要素数に置き換わる。型が合わないので、clang が IR を拒む。 -/
theorem now_changes_the_type : peel true (.cast .float .x) = .x ∧ type i64 (.cast .float .x) = some .float := by decide

/-- 直した関数で `x` に届く式は、いつも `x` と同じ値を持つ。 -/
theorem fixed_value (v : Int) (e : Expr) : peel false e = .x → value v e = v := by
  induction e <;> simp_all [peel, value]

def Ty.base : Ty → Ty | .ref t => t.base | t => t

/-- 直した関数で `x` に届く式の型は、参照の段数を除いて `x` の型と同じになる。 -/
theorem fixed_type (a : Ty) (e : Expr) : ∀ t, peel false e = .x → type a e = some t → t.base = a.base := by
  induction e with
  | x => simp_all [type]
  | cast t e => simp [peel]
  | borrow e ih =>
    intro t h ht; simp only [type, Option.map_eq_some_iff] at ht
    obtain ⟨u, hu, rfl⟩ := ht; exact ih u h hu
  | deref e ih =>
    intro t h ht; simp only [type] at ht
    split at ht
    · next u hu => cases ht; have := ih _ h hu; simpa [Ty.base] using this
    · cases ht

/-! ### B. 引数を渡すだけの関数（`expand_fn_for_fusion` 954〜956 行）
`def f = \k xs -> g e xs` は、`peel e` が `k` なら飛ばされ、`f` への引数がそのまま `g` に渡る。 -/

/-- 型 `a` の引数を、型 `t` の仮引数へ渡せる。値を参照の仮引数へ渡すときは、`push_param_binding`（132〜191 行）が借用を足す。 -/
def fits (a : Ty) (t : Option Ty) : Bool :=
  t == some a || (t == some (.ref a) && match a with | .ref _ => false | _ => true)

/-- `casts` は、今の `peel_shared_ref` を使うか。`types` は、`g` の仮引数の型を `f` の仮引数の型と比べるか。 -/
def skips (casts types : Bool) (a : Ty) (e : Expr) : Bool :=
  peel casts e = .x && (!types || fits a (type a e))

/-- `f` を飛ばすと、`g` が受け取る値の型か値が、元のプログラムと違う。 -/
def Wrong (casts types : Bool) (a : Ty) (v : Int) (e : Expr) : Prop :=
  (type a e).isSome ∧ skips casts types a e ∧ (fits a (type a e) = false ∨ value v e ≠ v)
instance : Decidable (Wrong casts types a v e) := inferInstanceAs (Decidable (_ ∧ _))

/-- `narrow` の `(k as i8) as i64`、`widened` の `k as i64`、`by_ref` の `deref k`。 -/
theorem now_wrong : Wrong true false i64 257 (.cast i64 (.cast i8 .x)) ∧ Wrong true false i32 7 (.cast i64 .x)
    ∧ Wrong true false (.ref i64) 7 (.deref .x) := by decide

/-- `Cast` を外さないだけでは `by_ref` が、型を比べるだけでは `narrow` が残る。 -/
theorem both_are_needed : Wrong false false (.ref i64) 7 (.deref .x)
    ∧ Wrong true true i64 257 (.cast i64 (.cast i8 .x)) := by decide

/-- 両方を直すと、すべての型・値・式で正しい。 -/
theorem fixed_right (a : Ty) (v : Int) (e : Expr) : ¬ Wrong false true a v e := by
  intro ⟨_, h, w⟩; have := fixed_value v e; grind [skips]

/-- 直した後も、引数をそのまま渡す関数（`k`、値の借用 `ref k`、参照の再借用 `ref (deref k)`）は飛ばされる。 -/
theorem still_skipped : skips false true i64 .x ∧ skips false true i64 (.borrow .x)
    ∧ skips false true (.ref i64) .x ∧ skips false true (.ref i64) (.borrow (.deref .x)) := by decide

/-! ### 3 段までの式の数 -/

def forms : Nat → List Expr
  | 0 => [.x]
  | n + 1 => .x :: (forms n).flatMap fun e => [.cast i8 e, .cast i64 e, .cast .float e, .borrow e, .deref e]

/-- 型の合う式、`f` が飛ばされる式、そのうち型が変わる式、型は同じで値が変わる式の数。`k` は 257。 -/
def count (casts types : Bool) (a : Ty) : Nat × Nat × Nat × Nat :=
  let es := (forms 3).eraseDups.filter fun e => (type a e).isSome
  let skipped := es.filter (skips casts types a)
  (es.length, skipped.length, skipped.countP fun e => !fits a (type a e),
    skipped.countP fun e => fits a (type a e) && value 257 e != 257)

set_option maxRecDepth 100000 in
theorem counts : count true false i64 = (67, 67, 43, 7) ∧ count true false (.ref i64) = (27, 27, 23, 0)
    ∧ count false true i64 = (67, 5, 0, 0) ∧ count false true (.ref i64) = (27, 3, 0, 0) := by decide
```
