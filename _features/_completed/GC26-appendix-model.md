# GC26 付録: 消した配列の長さの置き換えと、要素数と捕捉を評価する順序のモデル

1 つ目のモデルは、GC26 の A です。今の置き換え `now` は、`ref t.length` を、型の違う `n` に変えます（`now_changes_the_type`）。`t.length` の節だけを置き換える `fixed` は、すべての式の型を保ちます（`fixed_keeps_the_type`）。

2 つ目のモデルは B です。今の規則 `now` は、要素数の式より先に捕捉を評価するので、`captured 3` が 9 ではなく 6 になります（`now_is_early`）。直した規則 `fixed` は、すべての要素数の式とすべての初めの値で、仕様と同じ値になります（`repaired`）。今の規則が正しいのは、要素数の式が、捕捉する変数に代入しないときです（`now_is_right_without_writes`）。

どちらも Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! A. `t` を消した後に残る式の中の `t.length` を、要素数の変数 `n` に置き換える規則。
行番号は HEAD `53d32133` の `src/fusion_law.rs` のもの。 -/

inductive Ty | i64 | f64 | ref (t : Ty) deriving DecidableEq
inductive Exp
  | length                                       -- `t.length`（`TypedExprKind::Length`）
  | count                                        -- `n`
  | borrow (e : Exp)                             -- `ref e`。`$"{t.length}"` と `Debug.print t.length` にも挿入される
  | toFloat (e : Exp)                            -- `e as f64`
  deriving DecidableEq

def Exp.ty : Exp → Ty
  | .length | .count => .i64
  | .borrow e => .ref e.ty
  | .toFloat _ => .f64

/-- 3152〜3163 行の `peel_shared_ref` と 3180 行の `is_length_of`: 借用と変換を外すと `t.length` になる式。 -/
def Exp.isLength : Exp → Bool
  | .length => true
  | .count => false
  | .borrow e | .toFloat e => e.isLength

/-- 3344〜3353 行の `replace_length_of`: 外した借用と変換も含めて、式を丸ごと `n` に置き換える。 -/
def now : Exp → Exp
  | .length | .count => .count
  | .borrow e => if e.isLength then .count else .borrow (now e)
  | .toFloat e => if e.isLength then .count else .toFloat (now e)

/-- 直した規則: `t.length` の節だけを置き換え、周りの借用と変換を残す。 -/
def fixed : Exp → Exp
  | .length | .count => .count
  | .borrow e => .borrow (fixed e)
  | .toFloat e => .toFloat (fixed e)

/-- `ref t.length` の型が、`ref i64` から `i64` に変わる。`t.length as f64` は、`f64` から `i64` に変わる。 -/
theorem now_changes_the_type :
    (Exp.borrow .length).ty = .ref .i64 ∧ (now (.borrow .length)).ty = .i64 ∧
    (Exp.toFloat .length).ty = .f64 ∧ (now (.toFloat .length)).ty = .i64 := by decide

/-- 直した規則は、すべての式の型を保つ。 -/
theorem fixed_keeps_the_type (e : Exp) : (fixed e).ty = e.ty := by
  induction e <;> simp_all [fixed, Exp.ty]
```

```lean
/-! B。`let t = new [i64] (count, \i -> i + k)` と、`t` の要素を足すループ。
行番号は HEAD `53d32133` の `src/fusion_law.rs` のもの。 -/

abbrev Env := Nat → Int                          -- 関数のローカル変数
def Env.set (e : Env) (x : Nat) (v : Int) : Env := fun y => if y = x then v else e y

/-- 要素数の式。 -/
inductive Count
  | lit (v : Int)                                -- `5`
  | var (x : Nat)                                -- `n`
  | plus (x : Nat) (v : Int)                     -- `n + v`
  | bump (x : Nat) (c : Count)                   -- `{ x = x + 1; c }`

/-- 要素数の値と、評価した後の変数。 -/
def Count.eval : Count → Env → Int × Env
  | .lit v, e => (v, e)
  | .var x, e => (e x, e)
  | .plus x v, e => (e x + v, e)
  | .bump x c, e => c.eval (e.set x (e x + 1))

def sum (n k : Int) : Int := (List.range n.toNat).foldl (fun s (i : Nat) => s + (i + k)) 0

/-- 仕様（`docs/language/05-control-and-expressions.md` の「配列・連結リストとレコード」）: 長さ、初期化関数の順に
「左から右の順序でそれぞれ 1 回評価し」。`k` は、要素数の式を評価した後の値を捕捉する。 -/
def spec (count : Count) (k : Nat) (e : Env) : Int :=
  let (n, e) := count.eval e
  sum n (e k)

/-- 今の規則: 1087〜1089 行が捕捉を `prefix_bindings` の最後に足し、2071 行が、2072〜2078 行の要素数より先に出す。 -/
def now (count : Count) (k : Nat) (e : Env) : Int :=
  let captured := e k
  let (n, _) := count.eval e
  sum n captured

/-- 直した規則: `prefix_bindings`、要素数、捕捉の順に出す。 -/
def fixed (count : Count) (k : Nat) (e : Env) : Int :=
  let (n, e) := count.eval e
  let captured := e k
  sum n captured

def Count.sets : Count → Nat → Bool | .bump y c, x => y == x || c.sets x | _, _ => false

/-- `captured 3` の `new [i64] ({ k = k + 1; n }, \i -> i + k)`。変数 0 が `n`、1 が `k`。 -/
def captured : Count := .bump 1 (.var 0)
def start : Env := fun x => if x = 0 then 3 else 1   -- `n = 3`、`k = 1`

theorem now_is_early : spec captured 1 start = 9 ∧ now captured 1 start = 6 := by decide

/-- 直した規則は、すべてのプログラムで仕様と同じ値になる。 -/
theorem repaired (count : Count) (k : Nat) (e : Env) : fixed count k e = spec count k e := rfl

/-- 今の規則が正しいのは、要素数の式が、捕捉する変数に代入しないとき。 -/
theorem now_is_right_without_writes (count : Count) (k : Nat) :
    ∀ e : Env, count.sets k = false → now count k e = spec count k e := by
  have same : ∀ e : Env, count.sets k = false → (count.eval e).2 k = e k := by
    induction count with
    | bump x c ih =>
      intro e h
      simp only [Count.sets, Bool.or_eq_false_iff, beq_eq_false_iff_ne] at h
      simp [Count.eval, ih _ h.2, Env.set, Ne.symm h.1]
    | _ => intro e _; rfl
  intro e h
  simp [now, spec, same e h]
```
