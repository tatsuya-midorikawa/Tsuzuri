# GA92 付録: 配列を消すループの融合で、要素への参照が指す先のモデル

配列 `t` の要素を読む 1 回分の式を定義し、融合しないとき（要素は `t[i]` の場所にある）と、融合したとき（要素はどの回も同じ変数 `slot` にある）の値を比べます。
今の規則は、GA92 の A で、`xs[0]` の値の代わりに `xs[0]` のアドレスを返します（`now_reads_an_address`）。B のプログラムでは、最初の参照も最後の要素 50 を指します（`now_keeps_the_last_element`）。
A で余分な参照を作らず、B で結果の型が参照を持つときに融合しない規則では、要素の型が参照でも、1 回分の値はいつも融合しないときと同じです（`repaired`）。
`deref (ref r[i])` と `(i, r[i])` は、直した後も融合されます（`still_fused`）。
関数値は、モデルでは参照と同じ扱いになるので省きました。Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 配列 `t` を作るループと、`t` を読むループの融合。行番号は HEAD `53d32133` のもので、ファイル名のないものは `src/fusion_law.rs`。
融合したループは `t` を作らず、1 回分の要素をローカル変数 `slot` に置く。どの回も同じ `slot` を使う。 -/

/-- 場所。`x k` は、融合と関係のない配列の要素 `xs[k]`。 -/
inductive Place | x (k : Nat) | t (k : Nat) | slot deriving DecidableEq
inductive Val | num (n : Int) | ptr (p : Place) | pair (a b : Val) | bad deriving DecidableEq
abbrev Mem := Place → Val

inductive Ty | num | ref (t : Ty) | pair (a b : Ty) deriving DecidableEq

/-- 値の中に参照を持つ型（`Type::carries_loans`、`src/check.rs` 1087 行）。 -/
def Ty.loans : Ty → Bool
  | .num => false
  | .ref _ => true
  | .pair a b => a.loans || b.loans

/-- 1 回分の式。`elem` は、`t` の要素の場所にある値（`for p in t` の `p`、または `t[i]`）。`ref` は、その場所への参照。 -/
inductive Expr | elem | ref | deref (e : Expr) | pair (a b : Expr) | index (n : Int) deriving DecidableEq

/-- 要素の型が `τ` のときの、式の型。 -/
def type (τ : Ty) : Expr → Option Ty
  | .elem => some τ
  | .ref => some (.ref τ)
  | .deref e => match type τ e with | some (.ref t) => some t | _ => none
  | .pair a b => match type τ a, type τ b with | some s, some t => some (.pair s t) | _, _ => none
  | .index _ => some .num

/-- 要素が場所 `p` にあるときの、式の値。融合しないときの `p` は `t i`、融合したときの `p` は `slot`。 -/
def eval (m : Mem) (p : Place) : Expr → Val
  | .elem => m p
  | .ref => .ptr p
  | .deref e => match eval m p e with | .ptr q => m q | _ => .bad
  | .pair a b => .pair (eval m p a) (eval m p b)
  | .index n => .num n

/-- `slot` に `t[i]` の値を入れたメモリ。 -/
def fill (m : Mem) (i : Nat) : Mem := fun p => if p = .slot then m (.t i) else m p

/-! ### A. `for p in t do K`（`try_execute_fusion` 2188〜2206 行、`instantiate_consumer_step` 2591〜2609 行）
`for` の変数 `p` の型は、いつも `t` の要素の型（`src/control.rs` 360〜363 行、441 行）なので、`p` は `slot` の値に置き換わればよい。
今は、`p` の型が参照なら、`slot` への参照に置き換わる（`now` が真）。 -/

def rewrite (now : Bool) (τ : Ty) : Expr → Expr
  | .elem => match τ with | .ref _ => if now then .ref else .elem | _ => .elem
  | .deref e => .deref (rewrite now τ e)
  | .pair a b => .pair (rewrite now τ a) (rewrite now τ b)
  | e => e

/-- `xs[k] = k + 1`、`t[k] = ref xs[k]`。 -/
def refs : Mem | .x k => .num (k + 1) | .t k => .ptr (.x k) | .slot => .bad

/-- `deref p` は、`xs[0]` ではなく、`xs[0]` のアドレスになる。 -/
theorem now_reads_an_address :
    eval refs (.t 0) (.deref .elem) = .num 1 ∧
    eval (fill refs 0) .slot (rewrite true (.ref .num) (.deref .elem)) = .ptr (.x 0) := by decide

/-! ### B. `new [U] (t.length, \i -> E)`（`match_consumer` 1713〜1753 行）
`E` の値が、融合が消す `t` の代わりに `slot` を指したまま、結果の配列に入る。 -/

/-- `t[k] = (k + 1) * 10`。 -/
def nums : Mem | .t k => .num ((k + 1) * 10) | .x _ | .slot => .bad

/-- `n` 要素の `refs = new [ref i64] (t.length, \i -> ref r[i])` を作った後の `deref refs[k]`。 -/
def unfused (n k : Nat) : Option Val := ((List.range n).map fun i => eval nums (.t i) .ref)[k]?.map fun
  | .ptr p => nums p
  | _ => .bad
def fused (n k : Nat) : Option Val := ((List.range n).map fun i => eval (fill nums i) .slot .ref)[k]?.map fun
  | .ptr p => fill nums (n - 1) p          -- ループの後の `slot` には、最後の要素が残る
  | _ => .bad

theorem now_keeps_the_last_element :
    (unfused 5 0, unfused 5 4) = (some (.num 10), some (.num 50)) ∧
    (fused 5 0, fused 5 4) = (some (.num 50), some (.num 50)) := by decide

/-! ### 直した規則: A では `rewrite false` を使い、B では `E` の型が参照を持つ（`loans`）ときに融合しない -/

/-- 値が型に合い、`t` と `slot` を指さない。 -/
def Ok (m : Mem) : Ty → Val → Prop
  | .num, .num _ => True
  | .ref t, .ptr (.x k) => Ok m t (m (.x k))
  | .pair a b, .pair v w => Ok m a v ∧ Ok m b w
  | _, _ => False

/-- 融合しないときの値 `v` と、融合したときの値 `w` は、`t i` への参照が `slot` への参照に変わることを除いて等しい。 -/
def Same (m : Mem) (i : Nat) (τ : Ty) : Ty → Val → Val → Prop
  | .num, v, w => v = w
  | .ref t, v, w => (v = w ∧ Ok m (.ref t) v) ∨ (t = τ ∧ v = .ptr (.t i) ∧ w = .ptr .slot)
  | .pair a b, .pair v v', .pair w w' => Same m i τ a v w ∧ Same m i τ b v' w'
  | .pair _ _, _, _ => False

theorem refl (h : Ok m σ v) : Same m i τ σ v v := by
  induction σ generalizing v <;> cases v <;> simp_all [Ok, Same]

theorem same (ht : Ok m τ (m (.t i))) (e : Expr) : ∀ σ, type τ e = some σ →
    Same m i τ σ (eval m (.t i) e) (eval (fill m i) .slot e) := by
  induction e with
  | elem => intro σ h; cases h; simpa [eval, fill] using refl ht
  | ref => intro σ h; cases h; simp [eval, Same]
  | index n => intro σ h; cases h; simp [eval, Same]
  | pair a b iha ihb =>
    intro σ h; simp only [type] at h; split at h
    · next s t hs ht' => cases h; exact ⟨iha s hs, ihb t ht'⟩
    · cases h
  | deref e ih =>
    intro σ h; simp only [type] at h; split at h
    · next t he =>
      cases h
      rcases ih _ he with ⟨hv, ok⟩ | ⟨rfl, hv, hw⟩
      · simp only [eval, ← hv]
        generalize eval m (.t i) e = v at ok
        match v, ok with
        | .ptr (.x k), ok => have ok' : Ok m _ (m (.x k)) := ok; simpa [fill] using refl ok'
      · simp only [eval, hv, hw]; simpa [fill] using refl ht
    · cases h

theorem equal (h : Same m i τ σ v w) (hl : σ.loans = false) : v = w := by
  induction σ generalizing v w <;> cases v <;> cases w <;> grind [Same, Ty.loans]

theorem rewrite_fixed (e : Expr) : rewrite false τ e = e := by
  induction e <;> simp_all [rewrite]; split <;> rfl

/-- A と B の両方の規則が正しい。`t` の要素の型 `τ` が参照でも、1 回分の式の型 `σ` が参照を持たなければ、融合した後の値は変わらない。
値の中に参照がないので、後の回が `slot` を書き換えても、B で保存した値は変わらない。 -/
theorem repaired (ht : Ok m τ (m (.t i))) (h : type τ e = some σ) (hl : σ.loans = false) :
    eval (fill m i) .slot (rewrite false τ e) = eval m (.t i) e := by
  rw [rewrite_fixed]; exact (equal (same ht e σ h) hl).symm

/-- `ref r[i]` は融合しなくなり、`deref (ref r[i])` と `(i, r[i])` は今と同じように融合する。 -/
theorem still_fused : (type .num .ref).map Ty.loans = some true ∧
    (type .num (.deref .ref)).map Ty.loans = some false ∧
    (type .num (.pair (.index 0) .elem)).map Ty.loans = some false := by decide
```
