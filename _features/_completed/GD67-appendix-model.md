# GD67 付録: 借用した文字列を後から読む最適化と、文字列の持ち主のモデル

関数の中で作られるローカル変数の列と、その 1 つから作った値を、元の文字列を後から読む形に変える 2 つの最適化を定義します。
今の規則 `rootSplit` と `rootConcat` は、GD67 の A の `pattern`・`exclusive` と、B の `moved`・`removed` で、解放済みの文字列を読みます（`split_dangles` と `concat_dangles`）。
直した規則 `rootFixed` は、持ち主が分かるときだけ、元の文字列を後から読みます。この規則では、どの変数の列と、どの代入・move でも、解放済みの文字列を読みません（`repaired`）。
A の直接の形 `for part in String.split sep text do` は、今の規則のままで正しく動きます（`direct_is_right`）。持ち主が分かり、途中に `ref mut` がなければ、直した規則は今の A の規則と同じ変数を返すので、その省略は残ります（`unchanged`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 関数が作ったローカル変数の列と、あとから文字列を読む最適化。行番号は HEAD `53d32133` のもの。 -/

/-- ローカル変数の作られ方。`x` は、先に作られた変数の番号。 -/
inductive Local
  | own                -- 値の `let`、値渡しの引数、値を取り出したパターンの変数。文字列を自分で持つ。`ref mut` の引数も、
                       -- `deref` で代入すると元の文字列を解放するので、こちらに入れる
  | lent               -- `ref` の引数と、`for` のループ変数。文字列は関数の外か、ループが借用したコレクションが持つ
  | ref (x : Nat)      -- `let r = ref x`
  | refMut (x : Nat)   -- `let r = ref mut x`
  | view (x : Nat)     -- `x` の中を指すパターンの変数と、関数の結果。`x` の文字列を指すことは、`let` の初期値からは分からない

/-- 新しい変数が先頭の列。番号は古い順に 0, 1, …なので、先頭の変数の番号は `older.length`。 -/
abbrev Locals := List Local

/-! ### 実行と借用検査 -/

/-- 変数 `i` が表す文字列を実際に持つ変数。`none` なら、この関数の文では解放できない。 -/
def owner : Locals → Nat → Option Nat
  | [], _ => none
  | l :: older, i =>
    if i = older.length then
      match l with
      | .own => some i
      | .lent => none
      | .ref x | .refMut x | .view x => owner older x
    else owner older i

/-- `binding` は `let parts = String.split sep i` と `let label = i + s`、`direct` は `for part in String.split sep i do`。 -/
inductive Form | binding | direct deriving DecidableEq

/-- 借用検査が、文字列を読み終わる前の「`freed` の変数への代入か move」を受理する。どちらの文も、その変数の古い文字列を解放する。
`let` の結果は独立した文字列なので、`i` の借用は `let` で終わる（`docs/language/03-types-and-memory.md` の 346 行と 575 行）。
`for` の式に現れる参照は、ループの終わりまで使用中になる（`src/ownership_control.rs` の 994〜995 行）。 -/
def Accepted (form : Form) (ls : Locals) (i : Nat) (freed : List Nat) : Prop :=
  form = .direct → owner ls i ≠ some i → ∀ o ∈ owner ls i, o ∉ freed

/-! ### 最適化の判定（`src/llvm/emitter_expr.rs`）: 根の変数を決め、それが `freed` になければ、元の文字列を直接読む -/

/-- 今の `split_source_root_local`（9892〜9914 行）: `ref` の初期値だけをたどり、分からなければ変数自身を返す。 -/
def rootSplit : Locals → Nat → Option Nat
  | [], i => some i
  | l :: older, i =>
    if i = older.length then match l with | .ref x => rootSplit older x | _ => some i
    else rootSplit older i

/-- 今の `plan_virtual_concats`（9388〜9433 行）: 何もたどらない。 -/
def rootConcat (_ : Locals) (i : Nat) : Option Nat := some i

/-- 直した規則: 持ち主か、`lent` の変数に着いたときだけ、それを返す。 -/
def rootFixed : Locals → Nat → Option Nat
  | [], _ => none
  | l :: older, i =>
    if i = older.length then
      match l with
      | .own | .lent => some i
      | .ref x | .refMut x => rootFixed older x
      | .view _ => none
    else rootFixed older i

/-- 受理されるプログラムが、解放された文字列を読む。 -/
def Dangles (root : Locals → Nat → Option Nat) (form : Form) (ls : Locals) (i : Nat) (freed : List Nat) : Prop :=
  Accepted form ls i freed ∧ (∃ r ∈ root ls i, r ∉ freed) ∧ ∃ o ∈ owner ls i, o ∈ freed
instance : Decidable (Accepted form ls i freed) := by unfold Accepted; infer_instance
instance : Decidable (Dangles root form ls i freed) := by unfold Dangles; infer_instance

/-- A の `pattern` と `exclusive`。`shared` では起きない。 -/
theorem split_dangles :
    Dangles rootSplit .binding [.view 0, .own] 1 [0] ∧ Dangles rootSplit .binding [.refMut 0, .own] 1 [0] ∧
    ¬ Dangles rootSplit .binding [.ref 0, .own] 1 [0] := by decide
/-- B の `moved` と `removed`。 -/
theorem concat_dangles :
    Dangles rootConcat .binding [.ref 0, .own] 1 [0] ∧ Dangles rootConcat .binding [.view 0, .own] 1 [0] := by decide

/-! ### 直した規則は、すべての変数の列と、すべての代入・move で正しい -/

theorem fixed_is_owner (ls : Locals) : rootFixed ls i = some r → owner ls i = none ∨ owner ls i = some r := by
  fun_induction rootFixed ls i <;> simp_all [owner]

theorem repaired : ¬ Dangles rootFixed form ls i freed := by
  rintro ⟨_, ⟨r, hr, hf⟩, o, ho, h⟩
  rcases fixed_is_owner ls hr with g | g <;> simp_all

theorem owner_lt (ls : Locals) : owner ls i = some o → o < ls.length := by
  fun_induction owner ls i <;> grind

/-- 直接の形は、今の規則のままで正しい。 -/
theorem direct_is_right : ¬ Dangles rootSplit .direct ls i freed := by
  have root (ls : Locals) : owner ls i = some i → rootSplit ls i = some i := by
    fun_induction rootSplit ls i <;> simp_all [owner]
    intro h; exact absurd (owner_lt _ h) (by omega)
  rintro ⟨ha, ⟨r, hr, hf⟩, o, ho, h⟩
  by_cases e : owner ls i = some i
  · have := root ls e; simp_all
  · exact ha rfl e o ho h

/-- 根が分かり、途中に `ref mut` がなければ、直した規則の根は今の `split_source_root_local` と同じ。省略は残る。 -/
theorem unchanged (ls : Locals) (h : ∀ x, .refMut x ∉ ls) : rootFixed ls i = some r → rootSplit ls i = some r := by
  fun_induction rootFixed ls i <;> simp_all [rootSplit] <;> exact absurd rfl (h _).1
```
