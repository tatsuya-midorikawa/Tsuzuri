# GD42 付録: 式の部分ごとに、使わない借用を外す検査のモデル

所有者 `a` と参照 `r` が 1 つずつの小さい言語で、実行と、借用検査の 2 つの規則を並べて定義します。`now` は今の規則で、使わない借用を文の後だけで外します。`fixed` は直した規則で、式の部分・文・枝の前ごとに外し、代入される `r` の古い値を「使う」に数えません。
`now` は、GD42 の `cond`・`right`・`first`・`again` と、上書きされる参照を拒否します（`now_rejects_good`）。`fixed` は、これらを受理し（`fixed_accepts_good`）、終わった借用を使うプログラムを拒否します（`fixed_rejects_bad`）。
どのプログラムでも、`fixed` が受理すれば、終わった借用は使われません（`fixed_is_safe`）。`now` が受理するプログラムは、`fixed` も受理します（`fixed_accepts_more`）。
`fixed` が安全なのは、評価を終えた部分の借用（`op`）を、`r` の借用と別に守るからです。ループと `try` は入れていません。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 所有者 `let mut a` と、`let mut r = ref a` で始まる参照が 1 つずつのプログラム。行番号は HEAD `53d32133` のもの。 -/

inductive Code
  | nop                      -- `a` にも `r` にも触れない
  | own                      -- `a = "long"`・`eat a`。`a` の借用を終わらせる
  | read                     -- `r.length`。参照の先を読む
  | take                     -- `r = ref mut a`。新しい排他借用で、`a` のほかの借用を終わらせる
  | away                     -- `r = ref b`。`a` ではないものを借用する
  | hold (y : Code)          -- `(r, y)`・`f r y`。先に評価した参照そのものを、`y` を評価した後で使う
  | part (x y : Code)        -- 1 つの式の部分を順に評価する（演算の左と右、引数、代入の右辺と代入）
  | next (x y : Code)        -- 文 `x` の次に文 `y`
  | branch (c t f : Code)    -- `if c then t else f`

/-! ### 実行 -/

/-- `r` の先。`stale` は、終わった借用（`a` を置き換えたか、別の排他借用を作った）。 -/
inductive Ref | a | b | stale deriving DecidableEq

def andThen (xs : List (Option (Ref × Bool))) (k : Ref → List (Option (Ref × Bool))) : List (Option (Ref × Bool)) :=
  xs.flatMap fun | none => [none] | some p => (k p.1).map (·.map fun q => (q.1, p.2 || q.2))

/-- `r` の先が `s` のときの実行のすべて。`none` は、終わった借用を使う実行。組の右は、`a` の借用を終わらせたか。 -/
def run : Code → Ref → List (Option (Ref × Bool))
  | .nop, s => [some (s, false)]
  | .own, s => [some (if s = .a then .stale else s, true)]
  | .read, s => [if s = .stale then none else some (s, false)]
  | .take, _ => [some (.a, true)]
  | .away, _ => [some (.b, false)]
  | .hold y, s => if s = .stale then [none] else
      (run y s).map fun o => o.bind fun p => if s = .a ∧ p.2 = true then none else some p
  | .part x y, s | .next x y, s => andThen (run x s) (run y)
  | .branch c t f, s => andThen (run c s) fun s => run t s ++ run f s

/-- 安全なプログラム。`r = ref a` の後から始めて、どの実行も、終わった借用を使わない。 -/
def good (c : Code) : Bool := (run c .a).all Option.isSome

/-! ### 検査。`live` は「この後で `r` を使う」、`op` は「評価を終えた部分が `a` の借用を持つ」（`Checker::held`）、
`held` は「`r` が `a` の借用を持つ」。結果は、`none` が `E1014`、`some` が、後で `r` が `a` の借用を持つか。 -/

/-- src/ownership.rs:3820 `uses`。代入の左辺の `r` も数える。 -/
def uses : Code → Bool
  | .nop | .own => false
  | .read | .take | .away | .hold _ => true
  | .part x y | .next x y => uses x || uses y
  | .branch c t f => uses c || uses t || uses f

/-- 今の規則。使わない借用を外すのは、文の後だけ（src/ownership/checker_body.rs:8286-8289）。 -/
def now : Code → (live op held : Bool) → Option Bool
  | .nop, _, _, held | .read, _, _, held => some held
  | .own, _, op, held => if held || op then none else some held     -- src/ownership/checker_body.rs:2247 `conflict`
  | .take, _, op, held => if held || op then none else some true
  | .away, _, _, _ => some false
  | .hold y, live, op, held => now y live (op || held) held
  | .part x y, live, op, held =>                                    -- 同 9826-9827・10600-10601 の `during`
    let during := live || uses x || uses y
    (now x during op held).bind fun h => now y during op h
  | .next x y, live, op, held =>
    (now x (live || uses y) op held).bind fun h => now y live op (h && (live || uses y))
  | .branch c t f, live, op, held =>                                -- 同 11100-11125。条件の後では外さない
    (now c (live || uses c || uses t || uses f) op held).bind fun h =>
      (now t live op h).bind fun x => (now f live op h).map fun y => x || y

/-- `c` の後の `live` から求めた、`c` の前の `live`。代入は `r` の古い値を使わない。 -/
def before : Code → (live : Bool) → Bool
  | .nop, live | .own, live => live
  | .read, _ | .hold _, _ => true
  | .take, _ | .away, _ => false
  | .part x y, live | .next x y, live => before x (before y live)
  | .branch c t f, live => before c (before t live || before f live)

/-- 直した規則。次の部分・文・枝の前ごとに、そこから先で使わない `r` の借用を外す。 -/
def fixed : Code → (live op held : Bool) → Option Bool
  | .nop, _, _, held | .read, _, _, held => some held
  | .own, _, op, held => if held || op then none else some held
  | .take, _, op, held => if held || op then none else some true
  | .away, _, _, _ => some false
  | .hold y, live, op, held => fixed y live (op || held) (held && before y live)
  | .part x y, live, op, held | .next x y, live, op, held =>
    (fixed x (before y live) op held).bind fun h => fixed y live op (h && before y live)
  | .branch c t f, live, op, held =>
    (fixed c (before t live || before f live) op held).bind fun h =>
      (fixed t live op (h && before t live)).bind fun x => (fixed f live op (h && before f live)).map fun y => x || y

/-- 関数の本体の判定。`let mut r = ref a` の後で、使わない借用を外してから始める。本体の後では、何も使わない。 -/
def nowAccepts (c : Code) : Bool := (now c false false (uses c)).isSome
def fixedAccepts (c : Code) : Bool := (fixed c false false (before c false)).isSome

def condition : Code := .branch .read .own .nop                    -- `cond`
def right : Code := .part .read .own                               -- `right` と `first`
def again : Code := .next .read (.next .take .read)                -- `again`
def replaced : Code := .next .own (.next .away .read)              -- `a = "z"; r = ref b; r.length`
def later : Code := .next (.part .read .own) .read                 -- 置き換えた後で `r` を使う
def whole : Code := .hold .own                                     -- `(r, eat a)`。`eat a` の後で `r` を組に入れる
def inBranch : Code := .branch .read (.next .own .read) .nop       -- 枝の中で、置き換えた後で `r` を使う

theorem now_rejects_good : ∀ c ∈ [condition, right, again, replaced], good c = true ∧ nowAccepts c = false := by decide
theorem fixed_accepts_good : ∀ c ∈ [condition, right, again, replaced], fixedAccepts c = true := by decide
theorem fixed_rejects_bad : ∀ c ∈ [later, whole, inBranch], good c = false ∧ fixedAccepts c = false := by decide

/-! ### すべてのプログラムで、直した規則が受理すれば安全で、今の規則が受理すれば直した規則も受理する -/

/-- 実行の結果 `o` に、検査の結果 `h` が合う。 -/
def Fits (live op h : Bool) : Option (Ref × Bool) → Prop
  | none => False
  | some p => (p.2 = true → op = false) ∧ (p.1 = .stale → live = false) ∧ (p.1 = .a → live = true → h = true)

theorem fits_andThen (hx : ∀ o ∈ xs, Fits mid op h o)
    (hk : ∀ s, (s = .stale → mid = false) → (s = .a → mid = true → (h && mid) = true) → ∀ o ∈ k s, Fits live op r o) :
    ∀ o ∈ andThen xs k, Fits live op r o := by
  intro o ho
  obtain ⟨x, hx', ho⟩ := List.mem_flatMap.1 ho
  cases x with
  | none => exact (hx _ hx').elim
  | some p =>
    obtain ⟨q, hq, rfl⟩ := List.mem_map.1 ho
    have hp := hx _ hx'
    have hq := hk p.1 hp.2.1 (by have := hp.2.2; grind) q hq
    cases q with
    | none => exact hq.elim
    | some q => simp only [Fits, Option.map] at *; grind

theorem sound (c : Code) : ∀ live op held s h, fixed c live op held = some h → (s = .stale → before c live = false) →
    (s = .a → before c live = true → held = true) → ∀ o ∈ run c s, Fits live op h o := by
  induction c with
  | nop | own | read | take | away => grind [fixed, run, before, Fits]
  | hold y ih =>
    intro live op held s h hf hs ha o ho
    simp only [run] at ho
    split at ho
    · simp_all [before]
    · obtain ⟨q, hq, rfl⟩ := List.mem_map.1 ho
      have := ih live (op || held) (held && before y live) s h hf (by simp_all) (by simp_all [before]) q hq
      cases q with
      | none => exact this.elim
      | some q => simp only [Fits, Option.bind] at *; grind [before]
  | part x y ihx ihy | next x y ihx ihy =>
    intro live op held s h hf hs ha
    simp only [fixed, Option.bind_eq_some_iff] at hf
    obtain ⟨g, hg, hf⟩ := hf
    exact fits_andThen (ihx _ _ _ s g hg hs ha) fun s hs ha => ihy _ _ _ s h hf hs ha
  | branch c t f ihc iht ihf =>
    intro live op held s h hf hs ha
    simp only [fixed, Option.bind_eq_some_iff, Option.map_eq_some_iff] at hf
    obtain ⟨g, hg, x, hx, y, hy, rfl⟩ := hf
    refine fits_andThen (ihc _ _ _ s g hg hs ha) fun s hs ha o ho => ?_
    rcases List.mem_append.1 ho with ho | ho
    · have := iht live op _ s x hx (by grind) (by grind) o ho
      cases o <;> simp only [Fits] at * ; grind
    · have := ihf live op _ s y hy (by grind) (by grind) o ho
      cases o <;> simp only [Fits] at * ; grind

theorem fixed_is_safe (c : Code) (h : fixedAccepts c = true) : good c = true := by
  obtain ⟨r, hr⟩ := Option.isSome_iff_exists.1 h
  have := sound c false false (before c false) .a r hr (by simp) (by simp)
  simp only [good, List.all_eq_true]
  intro o ho
  have := this o ho
  cases o <;> simp_all [Fits]

theorem before_le (c : Code) : ∀ live, before c live = true → (live || uses c) = true := by
  induction c <;> grind [before, uses]

theorem keeps (c : Code) : ∀ live live' op op' held held' h : Bool, now c live op held = some h →
    (live' → live) → (op' → op) → (held' → held) → ∃ h', fixed c live' op' held' = some h' ∧ (h' → h) := by
  induction c with
  | nop | own | read | take | away => grind [now, fixed]
  | hold y ih =>
    intro live live' op op' held held' h hn hl ho hh
    exact ih live live' (op || held) (op' || held') held (held' && before y live') h hn hl (by grind) (by grind)
  | part x y ihx ihy | next x y ihx ihy =>
    intro live live' op op' held held' h hn hl ho hh
    simp only [now, Option.bind_eq_some_iff] at hn
    obtain ⟨g, hg, hn⟩ := hn
    have := before_le y live'
    obtain ⟨g', hg', _⟩ := ihx _ (before y live') op op' held held' g hg (by grind) ho hh
    obtain ⟨h', hh', hj⟩ := ihy _ live' op op' _ (g' && before y live') h hn (by grind) ho (by grind)
    exact ⟨h', by simp [fixed, hg', hh'], hj⟩
  | branch c t f ihc iht ihf =>
    intro live live' op op' held held' h hn hl ho hh
    simp only [now, Option.bind_eq_some_iff, Option.map_eq_some_iff] at hn
    obtain ⟨g, hg, x, hx, y, hy, rfl⟩ := hn
    have := before_le t live'
    have := before_le f live'
    obtain ⟨g', hg', _⟩ := ihc _ (before t live' || before f live') op op' held held' g hg (by grind) ho hh
    obtain ⟨x', hx', _⟩ := iht _ live' op op' _ (g' && before t live') x hx hl ho (by grind)
    obtain ⟨y', hy', _⟩ := ihf _ live' op op' _ (g' && before f live') y hy hl ho (by grind)
    exact ⟨x' || y', by simp [fixed, hg', hx', hy'], by grind⟩

theorem fixed_accepts_more (c : Code) (h : nowAccepts c = true) : fixedAccepts c = true := by
  obtain ⟨r, hr⟩ := Option.isSome_iff_exists.1 h
  obtain ⟨_, h, _⟩ := keeps c false false false false _ (before c false) r hr id id (by have := before_le c false; simp_all)
  simp [fixedAccepts, h]
```
