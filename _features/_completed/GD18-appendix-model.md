# GD18 付録: 本体だけの編集に答える差分の更新と、モジュール全体の事実のモデル

関数の本体の並びをプログラムとし、単独の `check`（`cold`）と、常駐プロセスの差分の更新（`edit`）を並べて定義します。モジュール全体の事実は、`drop_environments` の 1 つだけです。
今の規則 `now` は、事実が変わる編集でも、古い事実で編集した本体だけを検査します。GD18 の B の 2 つのプログラムで、単独の `check` が拒否する編集を受理します（`now_accepts`）。
直した規則 `fixed` は、編集した後の事実を計算し、古い事実と違えば全体を解析し直します。この規則では、どのプログラムのどの編集でも、常駐の答えが単独の答えと同じになり、受理した後のスナップショットも正しい事実を持ちます（`repaired`）。だから、編集を何回続けても答えは違いません。
事実が変わらない編集では、直した規則も編集した本体だけを検査します（`still_in_place`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 常駐の解析が、関数の本体だけの編集に答える更新のモデル。行番号は HEAD `53d32133` のもの。 -/

/-- 関数の本体。更新と破棄の順序の検査が読むものだけを残す。 -/
structure Body where
  shape : Nat   -- `is_fact_neutral_pair` が今も比べるもの（ラムダの番号、書き込みの貸し出しなど）
  gives : Bool  -- 利用者の `Drop` 型の値を環境に持つ関数値を作る
  keeps : Bool  -- 先に宣言した関数値に、後で宣言したローカル変数の借用を入れる
  deriving DecidableEq

/-! ### 単独の `check`（`docs/language/03-types-and-memory.md` の「関数の結果が持つ借用」）
「利用者の `Drop.drop` を実行しうる値（利用者の `Drop` 型の値と、それを環境に持ちうる関数値（中略））が、同じブロックで
後に宣言した局所値の借用を持つと、ブロックの終わりで `E1013`（中略）です。」 -/

/-- モジュール全体の事実（`drop_environments`。src/ownership/call_facts.rs:2603）。 -/
def environments (m : List Body) : Bool := m.any (·.gives)

/-- 本体 1 つの検査。関数値の破棄が `Drop.drop` を実行しうるかは、事実で決まる（src/ownership/checker_body.rs:9550）。 -/
def accepts (fact : Bool) (b : Body) : Bool := !(fact && b.keeps)

def cold (m : List Body) : Bool := m.all (accepts (environments m))

/-! ### 常駐の `check`（src/check_incremental.rs:915 の `update_in_place`） -/

/-- プロセスが持ち続けるスナップショット。`fact` は `ownership_facts` の中の事実。 -/
structure Snapshot where
  module : List Body
  fact : Bool

inductive Rule | now | fixed

/-- 編集した本体だけを検査してよいか。`false` なら全体を解析し直す。 -/
def Rule.neutral (r : Rule) (s : Snapshot) (old new : Body) (edited : List Body) : Bool :=
  old.shape == new.shape && match r with
    | .now => true                             -- src/ownership.rs:336-376
    | .fixed => environments edited == s.fact  -- 直した規則

/-- `i` 番目の本体を `b` に変えた後の答え（受理するか）と、次のスナップショット。 -/
def edit (r : Rule) (s : Snapshot) (i : Nat) (b : Body) : Bool × Snapshot :=
  let edited := s.module.set i b
  if (s.module[i]?.any fun old => r.neutral s old b edited) then
    (accepts s.fact b, ⟨edited, s.fact⟩)       -- src/check_incremental.rs:1280。古い事実で、新しい本体だけを検査する
  else (cold edited, ⟨edited, environments edited⟩)

/-- `size = \() -> n` を `size = \() -> Trace.width (ref trace)` に変える（編集した関数自身が `E1013`）。 -/
def handle : Body := ⟨1, false, false⟩
def handle' : Body := ⟨1, true, true⟩
/-- `Owned.function (\() -> n)` を `Owned.function (\() -> guard.n)` に変える（編集していない `digits` が `E1013`）。 -/
def digits : Body := ⟨1, false, true⟩
def start : Body := ⟨2, false, false⟩
def start' : Body := ⟨2, true, false⟩

theorem now_accepts :
    (edit .now ⟨[handle], false⟩ 0 handle').1 = true ∧ cold [handle'] = false ∧
    (edit .now ⟨[digits, start], false⟩ 1 start').1 = true ∧ cold [digits, start'] = false := by decide

/-! ### 直した規則では、常駐の答えが単独の答えと同じになる -/

/-- 受理したプログラムの、正しい事実を持つスナップショット。拒否した後のスナップショットは捨てられる。 -/
def Good (s : Snapshot) : Prop := s.fact = environments s.module ∧ cold s.module = true

theorem all_set (m : List Body) (p : Body → Bool) : ∀ i, i < m.length → m.all p = true → (m.set i b).all p = p b := by
  induction m with
  | nil => simp
  | cons a t ih => intro i; cases i <;> simp_all

theorem repaired (s : Snapshot) (hs : Good s) (i : Nat) (b : Body) :
    (edit .fixed s i b).1 = cold (s.module.set i b) ∧
    ((edit .fixed s i b).1 = true → Good (edit .fixed s i b).2) := by
  unfold edit; dsimp only
  split
  · rename_i h
    rw [Option.any_eq_true] at h
    obtain ⟨old, hi, hn⟩ := h
    have hl : i < s.module.length := (List.getElem?_eq_some_iff.mp hi).1
    simp only [Rule.neutral, Bool.and_eq_true, beq_iff_eq] at hn
    have e : accepts s.fact b = cold (s.module.set i b) := by
      unfold cold; rw [hn.2, all_set _ _ i hl]; rw [hs.1]; exact hs.2
    exact ⟨e, fun h => ⟨hn.2.symm, by rw [← e]; exact h⟩⟩
  · exact ⟨rfl, fun h => ⟨rfl, h⟩⟩

/-- 利用者の `Drop` 型の値を環境に持つかどうかが変わらない編集では、直した規則も、編集した本体だけの検査を選ぶ。 -/
theorem still_in_place (s : Snapshot) (hs : Good s) (h : s.module[i]? = some old)
    (hshape : old.shape = b.shape) (hgives : old.gives = b.gives) :
    Rule.fixed.neutral s old b (s.module.set i b) = true := by
  have : ∀ (m : List Body) i, m[i]? = some old → environments (m.set i b) = environments m := by
    intro m; induction m with
    | nil => simp
    | cons a t ih => intro i; cases i <;> simp_all [environments]
  simp [Rule.neutral, hshape, this _ _ h, hs.1]
```
