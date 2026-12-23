# GD21 付録: ローカル変数を通してコールバックに渡る書き込み先の最小のモデル

関数がコールバックに渡す値を、引数そのもの、引数を入れたローカル変数の参照、その入れ子として表します。コールバックは、渡された値をたどって届くすべての場所に借用を書き込みます。
今の規則 `now` は、引数そのものだけを記録するので、ローカル変数を通して届く場所をすべて見落とします（`now_misses`）。「現状」のプログラムは `now_unsafe` です。
直した規則 `fixed` が借用を足す場所は、何段の入れ子でも、実行で書き込まれる場所と一致します（`fixed_exact`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 関数が、引数の借用をローカル変数に入れ、そのローカル変数の参照をコールバックに渡すプログラムと、書き込みの事実（A31）。
行番号は、HEAD `53d32133` の `src/ownership/checker_body.rs` のもの。 -/

/-- 関数の本体がコールバックに渡す値。 -/
inductive Val
  | param (i : Nat)           -- `i` 番の引数。呼び出し元の場所 `i`（`ref mut seen[0..]` など）を指す参照
  | text                      -- どの場所も指さない値
  | boxed (v : Val)           -- `v` を入れたローカル変数の参照（`let mut sink = Sink { slots: slots, .. }` の `ref mut sink`）
  | both (v w : Val)          -- 2 つの値を持つローカル変数の参照
  deriving DecidableEq

/-! ### 実行 -/

/-- コールバックが `ref prices[0]` を書き込む、呼び出し元の場所。渡された参照をたどって届くすべての場所に書き込む。 -/
def written : Val → List Nat
  | .param i => [i]
  | .text => []
  | .boxed v => written v
  | .both v w => written v ++ written w
/-- 呼び出しの後で `prices` を置き換え、場所 `i` を読む。書き込んだ借用が残っていれば、解放した値を読む（`none`）。 -/
def readAfter (v : Val) (i : Nat) : Option Unit := if i ∈ written v then none else some ()

/-! ### 検査 -/

/-- 本体の検査がコールバックの呼び出しに記録する引数（`Source`）。 -/
structure Source where
  parameters : List Nat       -- 値がそのまま借用を持つ引数
  isLocal : Bool              -- 本体のローカル変数の借用を持つ
  reaches : List Nat          -- 直した規則で足す: ローカル変数をたどって届く引数

/-- `source_of`（4686-4807 行）は、引数の場所を指さない借用を `local = true` とだけ記録する（4770-4773 行）。
直した規則は、`apply_store_within`（3553-3706 行）と同じように、ローカル変数が持つ借用をたどる。 -/
def sourceOf : Val → Source
  | .param i => ⟨[i], false, []⟩
  | .text => ⟨[], false, []⟩
  | .boxed v => ⟨[], true, written v⟩
  | .both v w => ⟨[], true, written v ++ written w⟩

inductive Rule | now | fixed deriving DecidableEq
/-- 呼び出し元が、コールバックの書き込みを足す場所（`apply_facts_once`、5987-6098 行）。 -/
def held (r : Rule) (v : Val) : List Nat :=
  let s := sourceOf v
  s.parameters ++ if r = .now then [] else s.reaches
/-- 場所 `i` が `prices` の借用を持つと分かっている間は、`prices = []` が `E1014` になる。`i` を後で読むプログラムの判定。 -/
def accepts (r : Rule) (v : Val) (i : Nat) : Bool := i ∉ held r v

/-- 「現状」のプログラム: `fill (ref mut sink)` は、`sink.slots` を通して 0 番の引数の先に書き込む。今の規則は受理する。 -/
theorem now_unsafe : accepts .now (.boxed (.param 0)) 0 ∧ readAfter (.boxed (.param 0)) 0 = none := by decide
/-- ローカル変数を通さない形は、今も拒否される。 -/
theorem now_direct (i : Nat) : accepts .now (.param i) i = false := by simp [accepts, held, sourceOf]
/-- 今の規則が見落とすのは、ローカル変数を通して届く場所のすべて。 -/
theorem now_misses (v : Val) (i : Nat) (h : i ∈ written v) : accepts .now (.boxed v) i ∧ readAfter (.boxed v) i = none := by
  simp [accepts, held, sourceOf, readAfter, written, h]

/-- 直した規則が借用を足す場所は、実行で書き込まれる場所と一致する。ローカル変数を何段入れ子にしても、見落としも余分もない。 -/
theorem fixed_exact (v : Val) : held .fixed v = written v := by
  cases v <;> simp [held, sourceOf, written]
theorem fixed_sound (v : Val) (i : Nat) : accepts .fixed v i = (readAfter v i).isSome := by
  by_cases h : i ∈ written v <;> simp [accepts, fixed_exact, readAfter, h]
```
