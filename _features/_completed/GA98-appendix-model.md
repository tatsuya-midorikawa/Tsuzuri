# GA98 付録: arm64 の `-O0` で、集成体の引数の葉を書く位置と読む位置のモデル

引数を葉に分けて、macOS の arm64 で、呼び出し元が書く位置（`writes`）と、呼び出し先が読む位置（`reads`）を計算します。2 つが違えば、値渡しの意味に反します。
今のコンパイラーでは、A の `flags`（`flags_wrong`）と B の `draw`（`draw_wrong`）が誤ります。どちらの修正も、1 つだけでは足りません（`one_fix_is_not_enough`）。両方を入れると、どの引数の並びでも、すべての葉が書かれた位置から読まれます（`repaired`。引数と葉の個数に上限はない）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。浮動小数点数と `i128` の葉は省いています。

```lean
/-! arm64 の `-O0` で、呼び出し元が葉を書く場所と、呼び出し先が葉を読む場所。行番号は HEAD `53d32133` のもの。 -/

/-- 値を分解した葉。`bool` は `i1`、ポインターと長さは `i64`。 -/
inductive Leaf | i1 | i8 | i16 | i32 | i64 deriving DecidableEq

def Leaf.size : Leaf → Nat
  | .i1 | .i8 => 1 | .i16 => 2 | .i32 => 4 | .i64 => 8

/-- 仮引数。レコード・タプル・`union`・`[T; N]` は、集成体の値のまま渡る（`src/llvm_facts.rs:497` の `param_llvm_type`）。 -/
inductive Param
  | scalar (l : Leaf)
  | aggregate (first : Leaf) (rest : List Leaf)

inductive Place | register (n : Nat) | stack (offset : Nat) deriving DecidableEq

/-- Clang の `-O0` は GlobalISel を使い、変換できない関数だけを SelectionDAG に切り替える。 -/
inductive Selector | globalISel | selectionDAG

def up (offset align : Nat) : Nat := (offset + align - 1) / align * align

/-! ### 呼び出し元が書く場所（Apple arm64: x0〜x7 の後は、値を自分の大きさのままスタックに詰める） -/

/-- スタックの上の大きさ。SelectionDAG は、集成体の 32 ビット未満の葉を `i32` として置く。 -/
def bytes : Selector → (aggregate : Bool) → Leaf → Nat
  | .selectionDAG, true, l => max 4 l.size
  | _, _, l => l.size

/-- `r` は使ったレジスターの数、`o` は使ったスタックのバイト数。 -/
def place (s : Selector) (aggregate : Bool) : List Leaf → Nat → Nat → List Place × Nat × Nat
  | [], r, o => ([], r, o)
  | l :: ls, r, o =>
    if r < 8 then let q := place s aggregate ls (r + 1) o; (.register r :: q.1, q.2)
    else
      let o := up o (bytes s aggregate l)
      let q := place s aggregate ls r (o + bytes s aggregate l); (.stack o :: q.1, q.2)

def Param.place (s : Selector) : Param → Nat → Nat → List Place × Nat × Nat
  | .scalar l => _root_.place s false [l]
  | .aggregate l ls => _root_.place s true (l :: ls)

def writes (s : Selector) : List Param → Nat → Nat → List (List Place)
  | [], _, _ => []
  | p :: ps, r, o => let q := p.place s r o; q.1 :: writes s ps q.2.1 q.2.2

/-! ### 呼び出し先が読む場所 -/

/-- 集成体の葉の、メモリ上のオフセットと、最後の葉の終わり。 -/
def offsets : List Leaf → Nat → List Nat × Nat
  | [], o => ([], o)
  | l :: ls, o => let q := offsets ls (up o l.size + l.size); (up o l.size :: q.1, q.2)

def total (ls : List Leaf) : Nat := up (offsets ls 0).2 (ls.foldr (fun l a => max l.size a) 1)

/-- 修正。`oneSelector` は `-fno-global-isel`、`rename` は、4 バイトの集成体の仮引数を別の SSA 値にしてから使うこと。 -/
structure Fix where (oneSelector rename : Bool)

/-- SelectionDAG の `tryToElideArgumentCopy`。`bind_slot`（`src/llvm/emitter_expr.rs:1413`）の `alloca …, align 16` への
`store` を消し、最初の葉のスロットを `alloca` として使う。ほかの葉の場所は調べない。 -/
def elides (fix : Fix) (s : Selector) (first : Leaf) (rest : List Leaf) (o : Nat) : Bool :=
  match s with
  | .globalISel => false
  | .selectionDAG => o % 16 == 0 && total (first :: rest) == max 4 first.size && !(fix.rename && total (first :: rest) == 4)

def Param.reads (fix : Fix) (s : Selector) (p : Param) (written : List Place) : List Place :=
  match p, written with
  | .aggregate l ls, .stack o :: _ =>
    if elides fix s l ls o then (offsets (l :: ls) 0).1.map fun d => .stack (o + d) else written
  | _, _ => written

def reads (fix : Fix) (s : Selector) : List Param → Nat → Nat → List (List Place)
  | [], _, _ => []
  | p :: ps, r, o => let q := p.place s r o; p.reads fix s q.1 :: reads fix s ps q.2.1 q.2.2

/-- `falls` は、GlobalISel が変換できない関数か（値を 1 つ捕捉したクロージャの `inttoptr` などがあるか）。 -/
def selector (fix : Fix) (falls : Bool) : Selector := if fix.oneSelector || falls then .selectionDAG else .globalISel

/-- 呼び出し先は、どの葉も、呼び出し元が書いた場所から読む（「実引数は通常の値渡しとなり」）。 -/
def Right (fix : Fix) (caller callee : Bool) (ps : List Param) : Prop :=
  reads fix (selector fix callee) ps 0 0 = writes (selector fix caller) ps 0 0
instance : Decidable (Right fix caller callee ps) := inferInstanceAs (Decidable (_ = _))

/-- A の `flags :: own Account -> i32 -> string`。 -/
def flags : List Param := [.aggregate .i64 [.i64, .i64, .i64, .i64, .i1, .i1, .i1, .i1, .i1], .scalar .i32]
/-- B の `draw`。8 個の `i64` の後に、4 つの `bool` のレコードと `i32` が続く。 -/
def draw : List Param := List.replicate 8 (.scalar .i64) ++ [.aggregate .i1 [.i1, .i1, .i1], .scalar .i32]
def now : Fix := ⟨false, false⟩

/-- A: 5 つ目の `bool` は 1 に書かれて 4 から読まれ、`i32` は 4 に書かれて 8 から読まれる。 -/
theorem flags_wrong :
    (writes .globalISel flags 0 0).map (·.drop 8) = [[.stack 0, .stack 1], []] ∧
    (writes .globalISel flags 0 0)[1]? = some [.stack 4] ∧
    (reads now .selectionDAG flags 0 0).map (·.drop 8) = [[.stack 0, .stack 4], []] ∧
    (reads now .selectionDAG flags 0 0)[1]? = some [.stack 8] ∧
    ¬ Right now false true flags ∧ ¬ Right now true false flags := by decide

/-- B: 4 つの `bool` は 0・4・8・12 に書かれ、0・1・2・3 から読まれる。 -/
theorem draw_wrong :
    (writes .selectionDAG draw 0 0)[8]? = some [.stack 0, .stack 4, .stack 8, .stack 12] ∧
    (reads now .selectionDAG draw 0 0)[8]? = some [.stack 0, .stack 1, .stack 2, .stack 3] ∧
    ¬ Right now true true draw := by decide

/-- 片方の修正だけでは足りない。`-fno-global-isel` だけでは、`draw` はクロージャがなくても誤る。 -/
theorem one_fix_is_not_enough :
    ¬ Right ⟨true, false⟩ false false draw ∧ ¬ Right ⟨false, true⟩ false true flags := by decide

/-! ### 両方の修正で、どの引数の並びも正しい（個数の上限なし） -/

theorem up_ge (o a : Nat) (h : 0 < a) : o ≤ up o a := by
  have h1 := Nat.div_add_mod (o + a - 1) a
  have h2 := Nat.mod_lt (o + a - 1) h
  rw [Nat.mul_comm] at h1
  unfold up; omega

theorem offsets_ge (ls : List Leaf) : ∀ o, o ≤ (offsets ls o).2 := by
  induction ls with
  | nil => intro o; exact Nat.le_refl o
  | cons l ls ih =>
    intro o
    have h := up_ge o l.size (by cases l <;> decide)
    have := ih (up o l.size + l.size)
    simp only [offsets]; omega

/-- 全体が最初の葉の大きさなら、葉は 1 つしかない。 -/
theorem single (l : Leaf) (ls : List Leaf) (h : total (l :: ls) = l.size) : ls = [] := by
  cases ls with
  | nil => rfl
  | cons m ms =>
    have hl : 0 < l.size := by cases l <;> decide
    have hm : 0 < m.size := by cases m <;> decide
    have h1 := up_ge (offsets (l :: m :: ms) 0).2 ((l :: m :: ms).foldr (fun l a => max l.size a) 1) (by
      simp only [List.foldr]; omega)
    have h2 := offsets_ge ms (up (up 0 l.size + l.size) m.size + m.size)
    have h3 := up_ge (up 0 l.size + l.size) m.size hm
    simp only [total] at h
    simp only [offsets] at h1 h
    omega

theorem reads_written (s : Selector) (p : Param) (r o : Nat) :
    p.reads ⟨true, true⟩ s (p.place s r o).1 = (p.place s r o).1 := by
  cases p with
  | scalar l => rfl
  | aggregate l ls =>
    by_cases hr : r < 8 <;> simp only [Param.place, place, hr, ite_true, ite_false, Param.reads]
    split
    · rename_i h
      have : ls = [] := single l ls (by cases s <;> cases l <;> simp_all [elides, Leaf.size] <;> exact absurd h.1.2 h.2)
      subst this
      cases l <;> simp [offsets, up, place, Leaf.size]
    · rfl

theorem repaired (caller callee : Bool) (ps : List Param) : Right ⟨true, true⟩ caller callee ps := by
  have h : ∀ r o, reads ⟨true, true⟩ .selectionDAG ps r o = writes .selectionDAG ps r o := by
    induction ps with
    | nil => intros; rfl
    | cons p ps ih => intro r o; simp only [reads, writes, reads_written, ih]
  exact h 0 0
```
