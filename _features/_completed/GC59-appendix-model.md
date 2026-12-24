# GC59 付録: `for` の走査元と、本体から飛び出すときの解放の順序のモデル

解放を待つ値を、一時値（`self.temporaries`）とスコープの変数（`self.scopes`）に分け、ジャンプで解放する順序を `drop_on_jump` のとおりに書きます。
今の規則 `now` は、`for` の走査元を一時値にします。`return` と、外側の `try` への例外では、走査元を借用した本体の変数より先に走査元を解放します（`now_reads_dropped`）。`break` で抜ける形と、走査元を先に変数へ入れる形は正しい順序です（`now_is_right`）。
直した規則 `fixed` は、走査元をスコープの変数にします。どのプログラムでも、先に解放した値を後の `Drop` が読むことはありません（`repaired`）。呼び出しを待つ引数（`wait`）は、名前がなく、ほかの変数から借用できないので、一時値のままで安全です。
一時的なコレクションを回す `for` がない関数では、順序は今と同じです（`unchanged`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! `for` の走査元と、本体から飛び出すときの解放の順序。行番号は HEAD `53d32133` のもの。 -/

/-- 解放を待つ値。`temp` なら `self.temporaries` に、そうでなければ `self.scopes` にある。
`reads` は、自分の `Drop` の中で読む値の番号（借用した要素の持ち主）。 -/
structure Item where
  id : Nat
  temp : Bool
  reads : Option Nat
deriving DecidableEq, Repr

/-- 関数の本体。`of` は、名前のある持ち主（ローカル変数と `for` の走査元）を内側から数えた番号。 -/
inductive Code
  | done
  | jump (target : Nat) (rest : Code)              -- `if … then return` など。飛ばなければ `rest` へ進む
  | bind (of : Option Nat) (rest : Code)           -- `let xs = f ()`、`let g = Guard { of: ref x }`
  | wait (of : Option Nat) (arg rest : Code)       -- `h (f ()) { arg }`。`f ()` の値は `arg` の間、一時値として待つ
  | each (body rest : Code)                        -- `for x in f () do body`
  | attempt (body rest : Code)                     -- `try body with | e -> e`

inductive Rule | now | fixed deriving DecidableEq

/-- `drop_on_jump`（src/llvm/emitter_expr.rs:7506-7544）。`items` は新しい順。docs/language/05-control-and-expressions.md の
「for / while」: 「まだ解放していない式の一時値（評価を終えた引数など）を作った逆の順に解放し、次に抜けるスコープの変数を
内側から束縛の逆順に解放します」 -/
def dropOnJump (items : List Item) : List Item := items.filter (·.temp) ++ items.filter (!·.temp)

/-- 作られた値のうち、古い方の `base` 個を除いたもの。 -/
def since (base : Nat) (items : List Item) : List Item := items.take (items.length - base)

/-- 起こりうる解放の列のすべて。`block` は今のブロックの始まり、`targets` は飛び先の始まり（内側から。`for` の本体は
`loop_body`（src/llvm_control.rs:76-88）、`try` は `raise`（src/llvm_exception.rs:13-31）が使う位置。なければ `return` の 0）。
どの飛び先へも飛べるので、実際のプログラムより広い。 -/
def drops (r : Rule) (block : Nat) (names targets : List Nat) (items : List Item) : Code → List (List Item)
  | .done => [since block items]
  | .jump t rest => dropOnJump (since (targets.getD t 0) items) :: drops r block names targets items rest
  | .bind of rest =>
    let x := ⟨items.length, false, of.bind (names[·]?)⟩
    drops r block (x.id :: names) targets (x :: items) rest
  | .wait of arg rest =>
    let x := ⟨items.length, true, of.bind (names[·]?)⟩
    drops r (items.length + 1) names targets (x :: items) arg ++ drops r block names targets items rest
  | .each body rest =>
    -- 今は、走査元を `read_operand` が作った一時値のままにする（src/llvm_control.rs:467-503）
    let x := ⟨items.length, r = .now, none⟩
    drops r (items.length + 1) (x.id :: names) ((items.length + 1) :: targets) (x :: items) body
      ++ [x] :: drops r block names targets items rest
  | .attempt body rest =>
    drops r items.length names (items.length :: targets) items body ++ drops r block names targets items rest

/-- 先に解放した値を、後で解放する値の `Drop` が読むことはない。 -/
def Good (s : List Item) : Prop := s.Pairwise fun x y => y.reads ≠ some x.id
instance : DecidablePred Good := fun s => inferInstanceAs (Decidable (s.Pairwise _))
def Safe (r : Rule) (c : Code) : Prop := ∀ s ∈ drops r 0 [] [] [] c, Good s
instance : Decidable (Safe r c) := inferInstanceAs (Decidable (∀ _ ∈ _, _))

/-- `for item in items 2 do { let note = Note { of: ref item }; if … then return 1 }`。飛び先 0 は `for`、1 は関数。 -/
def byReturn : Code := .each (.bind (some 0) (.jump 1 .done)) .done
def byBreak : Code := .each (.bind (some 0) (.jump 0 .done)) .done
/-- `try { for item in items 2 do { let note = …; ignore (@checked (limit + 1)) }; 0 } with | e -> e`。 -/
def byException : Code := .attempt (.each (.bind (some 0) (.jump 1 .done)) .done) .done
/-- `let xs = items 2` の後の `for item in xs do …`。 -/
def named : Code := .bind none (.bind (some 0) (.jump 0 .done))

theorem now_reads_dropped : ¬ Safe .now byReturn ∧ ¬ Safe .now byException := by decide
theorem now_is_right : Safe .now byBreak ∧ Safe .now named := by decide

/-! ### 走査元をスコープに置けば、どの関数でも安全 -/

/-- 途中の状態で成り立つこと。値は新しい順に並び、`Drop` が読むのは、自分より古い、スコープの値だけ。 -/
structure Ok (names : List Nat) (items : List Item) : Prop where
  sorted : items.Pairwise fun x y => y.id < x.id
  bound : ∀ x ∈ items, x.id < items.length
  reads : ∀ x ∈ items, ∀ n, x.reads = some n → n < x.id ∧ ∀ y ∈ items, y.id = n → y.temp = false
  named : ∀ n ∈ names, n < items.length ∧ ∀ y ∈ items, y.id = n → y.temp = false

theorem good (h : Ok names items) (base : Nat) : Good (since base items) ∧ Good (dropOnJump (since base items)) := by
  have sub : (since base items).Sublist items := List.take_sublist ..
  have older : Good (since base items) := (h.sorted.sublist sub).imp_of_mem fun hx hy lt e => by
    have := (h.reads _ (sub.subset hy) _ e).1; omega
  refine ⟨older, List.pairwise_append.mpr ⟨older.filter _, older.filter _, fun x hx y hy e => ?_⟩⟩
  simp only [List.mem_filter] at hx hy
  have := (h.reads y (sub.subset hy.1) x.id e).2 x (sub.subset hx.1) rfl
  simp_all

theorem push (h : Ok names items) (temp : Bool) (of : Option Nat) :
    Ok names (⟨items.length, temp, of.bind (names[·]?)⟩ :: items) ∧
    (temp = false → Ok (items.length :: names) (⟨items.length, temp, of.bind (names[·]?)⟩ :: items)) := by
  have new : ∀ n, of.bind (names[·]?) = some n → n ∈ names := by
    intro n e; cases of <;> simp at e; exact List.mem_of_getElem? e
  have ⟨sorted, bound, reads, named⟩ := h
  have next : (Item.mk items.length temp (of.bind (names[·]?)) :: items).Pairwise fun x y => y.id < x.id :=
    .cons bound sorted
  exact ⟨⟨next, by grind, by grind, by grind⟩, fun _ => ⟨next, by grind, by grind, by grind⟩⟩

theorem safe (c : Code) : ∀ block names targets items, Ok names items →
    ∀ s ∈ drops .fixed block names targets items c, Good s := by
  induction c <;> intro block names targets items h s hs <;> simp only [drops, List.mem_append, List.mem_cons] at hs
  case done => grind [good]
  case jump ih => grind [good]
  case bind ih => exact ih _ _ _ _ ((push h false _).2 rfl) s hs
  case wait iha ihr => exact hs.elim (iha _ _ _ _ (push h true _).1 s) (ihr _ _ _ _ h s)
  case each ihb ihr =>
    exact hs.elim (ihb _ _ _ _ ((push h false none).2 rfl) s) (·.elim (· ▸ by simp [Good]) (ihr _ _ _ _ h s))
  case attempt ihb ihr => exact hs.elim (ihb _ _ _ _ h s) (ihr _ _ _ _ h s)

theorem repaired (c : Code) : Safe .fixed c := safe c 0 [] [] [] ⟨.nil, by simp, by simp, by simp⟩

/-- `return` の順序は、`break` や最後まで回ったときと同じく「本体の変数 → 走査元」になる。 -/
example : drops .now 0 [] [] [] byReturn = [[⟨0, true, none⟩, ⟨1, false, some 0⟩], [⟨1, false, some 0⟩], [⟨0, true, none⟩], []]
    ∧ drops .fixed 0 [] [] [] byReturn = [[⟨1, false, some 0⟩, ⟨0, false, none⟩], [⟨1, false, some 0⟩], [⟨0, false, none⟩], []] := by
  decide

def noSource : Code → Bool
  | .done => true
  | .jump _ rest | .bind _ rest => noSource rest
  | .wait _ a rest | .attempt a rest => noSource a && noSource rest
  | .each .. => false

/-- 一時的なコレクションを回す `for` がない関数では、順序は変わらない。 -/
theorem unchanged (c : Code) : noSource c = true → drops .fixed b n t i c = drops .now b n t i c := by
  induction c generalizing b n t i <;> grind [noSource, drops]
```
