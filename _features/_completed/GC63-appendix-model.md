# GC63 付録: `@ensures` のある関数の本体から `return` するときの解放のモデル

本体の 1 つの式を、値を作る・待つ・渡す・`return` する、の列で表し、作った値と解放した値の列を `run` で求めます。`own` は、本体が自分のスコープを開くかどうかです。
今の実装は、簡約で本体の `Block` がなくなると `own = false` になります。`look_up None` は作っていない値を解放し、`run_job None` は作った値を解放しません（`now_is_wrong`）。
本体がいつも自分のスコープを開けば、どの本体のどの実行でも、値は 1 回だけ解放されます（`repaired`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! `@ensures` を持つ関数の本体から `return` で抜けるときの、一時値のスロットの解放。行番号は HEAD `53d32133` のもの。 -/

/-- 本体の 1 つの式が、評価の順にすること。作る値の番号は、`Step` の位置で表す。 -/
inductive Step
  | leave (taken : Bool)  -- `match … with | None -> return e`。この実行で `return` するか
  | borrow                -- `ref (f ())`。値はスコープの終わりまでスロットに残る（src/llvm/emitter_expr.rs:3413-3416）
  | wait                  -- 64 バイトを超える `own` の引数。呼び出しまでスロットで待つ（`own_until_call`、同 1873-1886）
  | call                  -- その呼び出し。最後に待ち始めた引数を渡す

inductive Ev | made (n : Nat) | dropped (n : Nat) | check deriving DecidableEq

/-- 本体の実行。`own` は、本体が自分のスコープを開くか。`slots` は、書き込み済みのスロット（新しい順。`true` は待つ引数）。
`return` と本体の終わりは、本体のスコープのスロットだけを解放する（`drop_on_jump` の `scope_base`、同 7506-7544）。 -/
def body (own : Bool) (n : Nat) (slots : List (Nat × Bool)) : List Step → List Ev
  | [] | .leave true :: _ => if own then slots.map (.dropped ·.1) else []
  | .leave false :: rest => body own (n + 1) slots rest
  | .borrow :: rest => .made n :: body own (n + 1) ((n, false) :: slots) rest
  | .wait :: rest => .made n :: body own (n + 1) ((n, true) :: slots) rest
  | .call :: rest =>
    match slots.find? (·.2) with
    | some w => .dropped w.1 :: body own (n + 1) (slots.erase w) rest
    | none => body own (n + 1) slots rest

/-- 本体の式にある `ref (f ())` のスロット。実行されたかどうかによらない。 -/
def borrowed (n : Nat) : List Step → List Nat
  | [] => []
  | .borrow :: rest => n :: borrowed (n + 1) rest
  | _ :: rest => borrowed (n + 1) rest

/-- 関数の実行。本体のスコープがないと、`ref (f ())` のスロットは関数のスコープに入り、`@ensures` の検査の後、
関数の終わりで、どの経路でも解放される。 -/
def run (own : Bool) (e : List Step) : List Ev :=
  body own 0 [] e ++ .check :: if own then [] else (borrowed 0 e).reverse.map .dropped

/-- 作った値がどれも 1 回だけ解放され、作っていない値は解放されない。`live` は、作ってまだ解放していない値。 -/
def exact (live : List Nat) : List Ev → Bool
  | [] => live.isEmpty
  | .made n :: rest => exact (n :: live) rest
  | .dropped n :: rest => live.contains n && exact (live.erase n) rest
  | .check :: rest => exact live rest

/-- `f (match index with | Some i -> i | None -> return -1) (ref (Vec.of_array [10, 20, 30]))` -/
def lookUp (none : Bool) : List Step := [.leave none, .borrow]
/-- `start (job 5) (match given with | Some n -> n | None -> return 9)` -/
def runJob (none : Bool) : List Step := [.wait, .leave none, .call]

/-- 今の規則。PR70 の簡約（src/llvm_simplify.rs:1202-1212）で本体のブロックがなくなると、自分のスコープがない。
`lookUp` は作っていない値を解放し、`runJob` は作った値を解放しない。`return` しない実行は正しい。 -/
theorem now_is_wrong :
    run false (lookUp true) = [.check, .dropped 1] ∧ exact [] (run false (lookUp true)) = false ∧
    run false (runJob true) = [.made 0, .check] ∧ exact [] (run false (runJob true)) = false ∧
    exact [] (run false (lookUp false)) = true ∧ exact [] (run false (runJob false)) = true := by decide

theorem fixed_is_right :
    run true (lookUp true) = [.check] ∧ run true (runJob true) = [.made 0, .dropped 0, .check] := by decide

theorem erased (slots : List (Nat × Bool)) : (slots.map (·.1)).Nodup → w ∈ slots →
    (slots.erase w).map (·.1) = (slots.map (·.1)).erase w.1 := by
  induction slots <;> grind

/-- 本体が自分のスコープを開けば、どの本体のどの実行でも、値は 1 回だけ解放される。 -/
theorem repaired (e : List Step) : exact [] (run true e) = true := by
  suffices ∀ n slots, (∀ s ∈ slots, s.1 < n) → (slots.map (·.1)).Nodup →
      exact (slots.map (·.1)) (body true n slots e ++ [.check]) = true from this 0 [] (by simp) (by simp)
  have all : ∀ slots : List (Nat × Bool), exact (slots.map (·.1)) (slots.map (.dropped ·.1) ++ [.check]) = true := by
    intro slots; induction slots <;> simp_all [exact]
  induction e with
  | nil => intro n slots _ _; exact all slots
  | cons s rest ih =>
    intro n slots small nodup
    match s with
    | .leave true => exact all slots
    | .leave false => exact ih _ _ (by grind) nodup
    | .borrow => exact ih _ ((n, false) :: slots) (by grind) (by grind)
    | .wait => exact ih _ ((n, true) :: slots) (by grind) (by grind)
    | .call =>
      simp only [body]
      split
      · next w found =>
        have mem := List.mem_of_find?_eq_some found
        have := ih (n + 1) (slots.erase w) (by grind) (by grind)
        rw [erased slots nodup mem] at this
        simp only [List.cons_append, exact, this, Bool.and_true, List.contains_iff_mem]
        grind
      · exact ih _ _ (by grind) nodup
```
