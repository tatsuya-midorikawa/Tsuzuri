# GB87 付録: 借りた関数を展開したブロックの中のコピーに置き換えるモデル

関数の借用 `action` を受け取る本体と、その本体を呼び出しの位置に展開する 2 つの規則を定義します。
今の規則は、`action` を、展開したブロックの中のコピー `$fn` の借用に置き換えます。`$fn` はブロックの終わりで破棄されるので、本体の値が `action` なら、呼び出しの後で使えません（`now_dangles`）。直した規則は、`action` を元の `ref scale` に束縛します。
本体が `action` を呼ぶだけなら、2 つの規則は同じ値になります（`calls_are_right`）。今の規則が誤るのは、本体の値が `action` の借用になるときだけです（`wrong_exactly_when_returned`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 関数の借用を受け取る関数 `\action id -> { …; 本体 }` を、`traced (ref scale) 1` の位置に展開する。
行番号は HEAD `53d32133` のもの。 -/

inductive Slot
  | scale                              -- 呼び出し側の変数 `scale`
  | fn                                 -- 展開したブロックの中のコピー `$fn`
  deriving DecidableEq

inductive Val | num (n : Nat) | ref (s : Slot) deriving DecidableEq

/-- 関数の本体。仮引数 `action` は、関数の借用である。 -/
inductive Body
  | action                             -- `action`
  | num (n : Nat)
  | call (f : Body) (n : Nat)          -- `(deref f) n`
  | add (a b : Body)
  | ite (c : Bool) (a b : Body)

/-- `\x -> x * a + b` を `(a, b)` で表す。`none` は、破棄されたスロット。 -/
abbrev Memory := Slot → Option (Nat × Nat)

def apply (m : Memory) (n : Nat) : Val → Option Nat
  | .ref s => (m s).map fun (a, b) => n * a + b
  | .num _ => none

/-- `p` は、`action` が指すスロット。`none` は、型の付かない本体か、破棄されたスロットの読み取り。 -/
def run (m : Memory) (p : Slot) : Body → Option Val
  | .action => some (.ref p)
  | .num n => some (.num n)
  | .call f n => do let v ← run m p f; (apply m n v).map .num
  | .add a b => do match ← run m p a, ← run m p b with
    | .num x, .num y => some (.num (x + y))
    | _, _ => none
  | .ite c a b => if c then run m p a else run m p b

/-- ブロックの中と外の変数。`$fn` は、ブロックの終わりで破棄される。 -/
def inside (f : Nat × Nat) : Memory := fun _ => some f
def outside (f : Nat × Nat) : Memory
  | .scale => some f
  | .fn => none

/-- 今の規則（`src/llvm_simplify.rs:3303-3343`）は `{ let $fn = scale のコピー; let action = ref $fn; 本体 }` を作る。
直した規則は `{ let action = ref scale; 本体 }` を作る。後のものの意味は、展開しない呼び出しと同じである。 -/
def target (fixed : Bool) : Slot := if fixed then .scale else .fn

/-- 呼び出しの結果が数ならその数、関数の借用なら、呼び出しの後で 10 を渡した結果。 -/
def after (fixed : Bool) (f : Nat × Nat) (b : Body) : Option Nat := do
  match ← run (inside f) (target fixed) b with
  | .num n => some n
  | v => apply (outside f) 10 v

/-- `scale` は `\x -> x * 8 + 5`。今の規則では、`traced (ref scale) 1` が、破棄された `$fn` の借用を返す。 -/
theorem now_dangles : after true (8, 5) .action = some 85 ∧ after false (8, 5) .action = none := by decide

/-- 本体が `action` を呼ぶだけなら、今の規則でも正しい。 -/
theorem calls_are_right : after false (8, 5) (.add (.call .action 1) (.call .action 2)) = some 34 ∧
    after true (8, 5) (.add (.call .action 1) (.call .action 2)) = some 34 := by decide

/-- 本体の値は、2 つの規則で同じ数になるか、`action` の借用になるかのどちらかである（値がない場合を除く）。 -/
theorem result (f : Nat × Nat) (b : Body) :
    (run (inside f) .scale b = none ∧ run (inside f) .fn b = none) ∨
    (∃ n, run (inside f) .scale b = some (.num n) ∧ run (inside f) .fn b = some (.num n)) ∨
    (run (inside f) .scale b = some (.ref .scale) ∧ run (inside f) .fn b = some (.ref .fn)) := by
  induction b with
  | action => simp [run]
  | num n => simp [run]
  | call g n h => rcases h with ⟨h, k⟩ | ⟨m, h, k⟩ | ⟨h, k⟩ <;> simp [run, h, k, apply, inside]
  | add a b h g =>
    rcases h with ⟨h, k⟩ | ⟨m, h, k⟩ | ⟨h, k⟩ <;> rcases g with ⟨i, j⟩ | ⟨m, i, j⟩ | ⟨i, j⟩ <;> simp [run, h, k, i, j]
  | ite c a b h g => cases c <;> simpa [run]

/-- 今の規則が誤るのは、本体の値が `action` の借用になるときだけである。 -/
theorem wrong_exactly_when_returned (f : Nat × Nat) (b : Body) :
    after false f b ≠ after true f b ↔ run (inside f) .scale b = some (.ref .scale) := by
  rcases result f b with ⟨h, k⟩ | ⟨m, h, k⟩ | ⟨h, k⟩ <;> simp [after, target, h, k, apply, outside]
```
