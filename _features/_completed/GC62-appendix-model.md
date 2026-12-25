# GC62 付録: 前の `let rec` の関数を直接呼ぶ条件のモデル

1 つの関数の本体を、固定長配列 `w` の書き換え、`let rec` の定義、呼び出しの列で表します。
仕様の結果は、後の関数が前の関数を関数値として捕捉する実行 `run false` です。前の関数を直接呼ぶ実行 `run true` は、`w` が書き換えられるかを `mutated` で調べてから選ばれます。
今の規則 `now` は、排他スライスでの書き換えを数えないので、再現プログラムの `again` が並べ替えた後の値を返します（`now_is_wrong`）。
排他スライスも数える規則 `fixed` では、どの本体でも仕様と同じ結果になります（`repaired`）。排他スライスがない本体では、直接呼ぶかどうかは今と同じです（`unchanged`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 固定長配列の変数 `w` が 1 つ、`let rec` の関数がいくつでもある 1 つの関数の本体。`w` は先頭の要素だけで表す。
行番号は HEAD `53d32133` のもの。 -/

/-- `w` を変える書き方。`w[0] = v`、`ref mut w`、`ref mut w[0..]`（`Array.sort_mut (ref mut w)` も）。 -/
inductive How | assign | borrow | slice deriving DecidableEq

inductive Step
  | write (how : How) (v : Int)
  | define (calls : Option Nat)   -- `let rec`。`none` は `w[0]` を、`some k` は k 番目の関数の結果を返す
  | call (k : Nat)                -- k 番目の関数を呼び、結果を出力する

/-- `w[0]` の値、作った関数（呼んだときの結果で表す）、出力。 -/
structure State where
  w : Int
  made : List Int := []
  out : List Int := []
deriving DecidableEq

def State.result (s : State) (k : Nat) : Int := s.made.getD k s.w

/-- `direct` は、後の `let rec` が前の関数を直接呼ぶか。
* 直接呼ばない: 前の関数を、関数値として捕捉する。仕様はどの場合もこの結果になる（06-numerics-recursion-abi.md の
  「ローカルな `let rec`」: 「値で捕捉した変数は、関数を作った時点の値で、あとで代入しても関数が読む値は変わりません」）。
* 直接呼ぶ: 前の関数が捕捉した変数を、自分でも捕捉して渡す（src/closures_rec.rs:319-469 の `lower_group`）。値は、自分を作った時点のもの。 -/
def step (direct : Bool) (s : State) : Step → State
  | .write _ v => { s with w := v }
  | .define none => { s with made := s.made ++ [s.w] }
  | .define (some k) => { s with made := s.made ++ [if direct then s.w else s.result k] }
  | .call k => { s with out := s.out ++ [s.result k] }

def run (direct : Bool) (w : Int) (body : List Step) : List Int := (body.foldl (step direct) { w := w }).out

inductive Rule | now | fixed deriving DecidableEq

/-- `mutated`（src/closures_rec.rs:161-200）。関数の本体のどこかに、`w` を変える式があるか。 -/
def mutated (r : Rule) (body : List Step) : Bool := body.any fun
  | .write .slice _ => r = .fixed   -- 今は `TypedExprKind::Slice` の節がない
  | .write _ _ => true
  | _ => false

/-- コンパイルした関数の出力。`mutated` でなければ直接呼ぶ（`callable`、src/closures_rec.rs:147-155）。 -/
def compiled (r : Rule) (w : Int) (body : List Step) : List Int := run (!mutated r body) w body

/-- 再現プログラム: `first` を作り、`Array.sort_mut (ref mut w)` で `[5, 3, 4]` を `[3, 4, 5]` にし、`again` を作る。 -/
def sorted : List Step := [.define none, .write .slice 3, .define (some 0), .call 0, .call 1]

theorem now_is_wrong : run false 5 sorted = [5, 5] ∧ compiled .now 5 sorted = [5, 3] := by decide
theorem fixed_is_right : compiled .fixed 5 sorted = [5, 5] := by decide

/-! ### 直した規則は、どの本体でも仕様と同じ結果になる -/

theorem quiet (body : List Step) : mutated .fixed body = false → ∀ s, (∀ x ∈ s.made, x = s.w) →
    body.foldl (step true) s = body.foldl (step false) s := by
  induction body with
  | nil => simp
  | cons a rest ih =>
    intro h s hs
    have same (k : Nat) : s.result k = s.w := by
      simp only [State.result, List.getD_eq_getElem?_getD]
      cases e : s.made[k]? <;> simp
      exact hs _ (List.mem_of_getElem? e)
    match a with
    | .write how v => cases how <;> simp [mutated] at h
    | .define none | .define (some k) | .call k =>
      simp only [mutated, List.any_cons, Bool.false_or, List.foldl_cons, step, same, ite_true] at h ⊢
      exact ih h _ (by grind)

theorem repaired (w : Int) (body : List Step) : compiled .fixed w body = run false w body := by
  unfold compiled
  cases h : mutated .fixed body
  · simp [run, quiet body h { w := w } (by simp)]
  · rfl

/-- スライスがない本体では、直接呼ぶかどうかは今と同じ。 -/
theorem unchanged (body : List Step) (h : ∀ v, .write .slice v ∉ body) : mutated .fixed body = mutated .now body := by
  induction body with
  | nil => rfl
  | cons a rest ih => simp only [mutated, List.any_cons] at ih ⊢; rw [ih (by grind)]; grind
```
