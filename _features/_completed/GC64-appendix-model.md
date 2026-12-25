# GC64 付録: 候補が 2 つ以上ある腕で、取り出した葉を数える解析のモデル

腕のブロックの列（`arm`）、ワークリスト（`analyze`）、変数のスロットが指す葉の表（今の規則の `note` と、直した規則の `table`）を定義したモデルです。`claimed` は、解析が「取り出した」とみなす葉です。
今の規則 `now` では、`pick`・`line`・`odd` で、一致した候補が取り出さない葉も取り出したことになります（`now_loses`）。候補の順序やテストの数が違う `pick.reverse` と `even` は、ワークリストが進む順のために正しくなります（`luck`）。
直した規則 `fixed` では、取り出したことになる葉には、すべての候補がその葉に束縛する変数があります。候補の数・形・順序によりません（`repaired`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 候補が 2 つ以上ある腕の、ブロックとワークリスト。対象は 1 つのセルで、一致したケースの所有する部分（葉）に番号を付ける。
行番号は HEAD `53d32133` のもの。 -/

/-- 変数が束縛される場所。`some f` は対象のセルの葉 `f`。`none` は、内側のセルの中など、解析が知らない場所。 -/
abbrev Place := Option Nat

inductive Ins
  | point (v : Nat) (p : Place) -- 変数 `v` の場所のアドレスを、`v` のスロットに書く（src/llvm_control.rs:1664）
  | take (v : Nat)              -- `v` のスロットのアドレスを通して値を取り出し、null を書く（src/llvm_control.rs:1684, 1821）

structure Block where
  ins : List Ins := []
  next : List Nat := []

abbrev Text := List Block

/-! ### 解析（`src/llvm_recursive.rs`） -/

/-- `ptr_forwards`: 変数のスロットが指す場所。`(v, none)` は、違う場所の書き込みがあったこと。 -/
abbrev Forwards := List (Nat × Place)

/-- 今の規則のアドレスの書き込み（3034-3046 行）。知らない場所の書き込みが最初のときは、何も記録しない。 -/
def note (fw : Forwards) (v : Nat) (p : Place) : Forwards :=
  match fw.lookup v with
  | none => if p = none then fw else (v, p) :: fw
  | some q => if p = q then fw else (v, none) :: fw

/-- 直した規則が、ワークリストの前に、テキスト全体から作る表。`v` への書き込みがすべて同じ場所のときだけ、その場所。 -/
def table (text : Text) (v : Nat) : Place :=
  match (text.flatMap (·.ins)).filterMap fun | .point u p => if u = v then some p else none | .take _ => none with
  | [] => none
  | p :: rest => if rest.all (· = p) then p else none

inductive Rule | now | fixed

/-- `v` のスロットを読んで分かる場所。`fw` は、ワークリストがここまでに見た書き込み。 -/
def Rule.place : Rule → Text → Forwards → Nat → Place
  | .now, _, fw, v => (fw.lookup v).join
  | .fixed, text, _, v => table text v

/-- ブロックを 1 つ通る。状態は、取り出したことになる葉（`moved_mask`）。 -/
def visit (r : Rule) (text : Text) (fw : Forwards) (moved : List Nat) : List Ins → Forwards × List Nat
  | [] => (fw, moved)
  | .point v p :: rest => visit r text (note fw v p) moved rest
  | .take v :: rest => visit r text fw ((r.place text fw v).toList ++ moved) rest

/-- ブロックの出口から `t` の入口へ。合流では、両方の経路で取り出した葉だけが残る（`meet_slot_state`）。
入口の状態が変わったときだけ、`t` をもう一度通る。 -/
def propagate (out : List Nat) : List (Option (List Nat)) × List Nat → Nat → List (Option (List Nat)) × List Nat
  | (entry, queue), t =>
    let new := match entry.getD t none with | none => out | some s => s.filter out.contains
    if entry.getD t none = some new then (entry, queue)
    else (entry.set t (some new), if queue.contains t then queue else queue ++ [t])

/-- ワークリスト（2372-2578 行）。結果は、最後のブロックの出口の状態。 -/
def analyze (r : Rule) (text : Text) : Nat → List Nat → Forwards → List (Option (List Nat)) → List Nat → List Nat
  | 0, _, _, _, last => last
  | _, [], _, _, last => last
  | fuel + 1, b :: queue, fw, entry, last =>
    let block := text.getD b {}
    let (fw, out) := visit r text fw ((entry.getD b none).getD []) block.ins
    let (entry, queue) := block.next.foldl (propagate out) (entry, queue)
    analyze r text fuel queue fw entry (if b + 1 = text.length then out else last)

def claimed (r : Rule) (text : Text) : List Nat :=
  analyze r text 100 [0] [] (some [] :: List.replicate (text.length - 1) none) []

/-! ### 腕のブロック（`match_expression`、src/llvm_control.rs:1573-1700）と、実行 -/

/-- 1 つの候補: テストの数と、変数ごとの場所。 -/
structure Alt where
  tests : Nat
  places : List Place

/-- 候補のブロック。テストは「一致」と「不一致」の 2 つのブロックへ進み、不一致のブロックは次の候補へ進む。
すべて一致したブロックが、変数の場所のアドレスを書いて `ready` へ進む。 -/
def emit (start ready : Nat) (last : Bool) (a : Alt) : Text :=
  let no := if last then [] else [start + 2 * a.tests + 1]
  (List.range a.tests).flatMap (fun t => [{ next := [start + 2 * t + 2, start + 2 * t + 1] }, { next := no }]) ++
    [{ ins := a.places.zipIdx.map fun (p, v) => .point v p, next := [ready] }]

/-- 腕の全体。最後のブロック `ready` が、変数の値を取り出す。 -/
def arm (alts : List Alt) : Text :=
  let ready := (alts.map (2 * ·.tests + 1)).sum
  let blocks := alts.zipIdx.foldl (fun text (a, i) => text ++ emit text.length ready (i + 1 = alts.length) a) []
  blocks ++ [{ ins := (List.range ((alts.map (·.places.length)).foldl max 0)).map .take }]

/-- 候補 `a` が一致した実行で、対象のセルに残る葉があるのに、解析は取り出したことにする。 -/
def Lost (r : Rule) (alts : List Alt) : Prop := ∃ a ∈ alts, ∃ f ∈ claimed r (arm alts), some f ∉ a.places
instance : Decidable (Lost r alts) := inferInstanceAs (Decidable (∃ a ∈ _, _))

/-! ### 反例 -/

/-- `| (false, Next (job, _rest)) | (true, Next (_, Next (job, _rest)))`。葉 0 が `job`、葉 1 が `_rest`。 -/
def pick : List Alt := [⟨2, [some 0, some 1]⟩, ⟨3, [none, none]⟩]
/-- `| Char (10, rest) | Char (13, Char (10, rest))`。 -/
def line : List Alt := [⟨2, [some 0]⟩, ⟨4, [none]⟩]
/-- `| Neg (Neg (Neg x)) | Neg x`。 -/
def odd : List Alt := [⟨3, [none]⟩, ⟨1, [some 0]⟩]
/-- `| Neg (Neg x) | Neg x`。 -/
def even : List Alt := [⟨2, [none]⟩, ⟨1, [some 0]⟩]
/-- `| Char (10, rest) | Char (13, rest)`。どちらの候補も同じ葉を取り出す。 -/
def same : List Alt := [⟨2, [some 0]⟩, ⟨2, [some 0]⟩]

theorem now_loses : Lost .now pick ∧ Lost .now line ∧ Lost .now line.reverse ∧ Lost .now odd := by decide
/-- ワークリストの順序だけの理由で、正しくなる形。 -/
theorem luck : ¬ Lost .now pick.reverse ∧ ¬ Lost .now even := by decide
/-- 直した規則でも、どの候補も取り出す葉は、取り出したことになる。 -/
theorem still_known : claimed .now (arm same) = [0] ∧ claimed .fixed (arm same) = [0] := by decide

/-! ### 直した規則は、どのテキスト（候補の数・形・順序）でも正しい -/

theorem table_agrees {text : Text} {v f : Nat} {p : Place} {b : Block} (h : table text v = some f)
    (hb : b ∈ text) (hp : .point v p ∈ b.ins) : p = some f := by
  have hm : p ∈ (text.flatMap (·.ins)).filterMap fun | .point u p => if u = v then some p else none | .take _ => none :=
    List.mem_filterMap.mpr ⟨_, List.mem_flatMap.mpr ⟨b, hb, hp⟩, by simp⟩
  unfold table at h
  grind

/-- 取り出したことになる葉は、どれも、ある変数へのすべての書き込みが指す葉である。 -/
def Backed (text : Text) (s : List Nat) : Prop := ∀ f ∈ s, ∃ v, table text v = some f

def AllBacked (text : Text) (entry : List (Option (List Nat))) : Prop := ∀ s, some s ∈ entry → Backed text s

theorem visit_backed {text : Text} (ins : List Ins) : ∀ {fw moved}, Backed text moved →
    Backed text (visit .fixed text fw moved ins).2 := by
  induction ins with
  | nil => exact fun h => h
  | cons i rest ih => cases i <;> grind [visit, Backed, Rule.place]

theorem getD_backed {entry : List (Option (List Nat))} (h : AllBacked text entry) (b : Nat) :
    Backed text ((entry.getD b none).getD []) := by
  cases hs : entry.getD b none <;> grind [AllBacked, Backed]

theorem propagate_backed {out : List Nat} (ho : Backed text out) : ∀ (next : List Nat) (st), AllBacked text st.1 →
    AllBacked text (next.foldl (propagate out) st).1 := by
  intro next
  induction next with
  | nil => exact fun _ h => h
  | cons t rest ih =>
    intro (entry, queue) h
    refine ih _ ?_
    have := getD_backed h t
    grind [propagate, AllBacked, Backed]

theorem analyze_backed {text : Text} (fuel : Nat) : ∀ {queue fw entry last}, AllBacked text entry → Backed text last →
    Backed text (analyze .fixed text fuel queue fw entry last) := by
  induction fuel with
  | zero => exact fun _ h => h
  | succ fuel ih =>
    intro queue fw entry last he hl
    cases queue with
    | nil => exact hl
    | cons b queue =>
      have ho := visit_backed (text := text) (text.getD b {}).ins (fw := fw) (getD_backed he b)
      exact ih (propagate_backed ho _ _ he) (by split <;> assumption)

/-- 解析が取り出したことにする葉 `f` には、すべての候補が `f` に束縛する変数がある。どの候補が一致しても、`f` は取り出される。 -/
theorem repaired {text : Text} {f : Nat} (h : f ∈ claimed .fixed text) :
    ∃ v, ∀ b ∈ text, ∀ p, .point v p ∈ b.ins → p = some f := by
  obtain ⟨v, hv⟩ := analyze_backed (text := text) 100 (by simp [AllBacked, Backed]) (by simp [Backed]) f h
  exact ⟨v, fun b hb p hp => table_agrees hv hb hp⟩
```
