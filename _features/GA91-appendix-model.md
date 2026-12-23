# GA91 付録: グループの別の関数から来る捕捉した値が、入口の事実に含まれないモデル

1 つの変数 `x` を捕捉する `let rec … and …` のグループを、外から入る場所ごとの `x` の範囲と、グループの中の呼び出しで表します。`Enters` は、各関数がどの値で実行されるかを定義します。
今の規則 `now` は、GA91 の `item` で、`x = 3` でも実行される `read` の検査を消します（`now_is_wrong`）。どちらの関数も `if` の前で作る `-O0` の形では消しません（`unsimplified_is_right`）。
直した規則 `fixed` は、グループのどの関数への場所も合わせます。この規則で検査を消した関数は、どのグループでも範囲内の `x` でだけ実行されます（`repaired`）。`both` の検査は、今と同じく消えます（`kept`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 1 つの変数 `x` を捕捉する `let rec a = … and b = …` のグループ。`x` の値は、グループのどの関数でも同じ。
行番号は、HEAD `53d32133` の `src/ranges_entry.rs` のもの。 -/

/-- `x` について証明できたこと。`some (lo, hi)` は `lo <= x <= hi`、`none` は何も証明できない。 -/
abbrev Fact := Option (Int × Int)

def Fact.holds : Fact → Int → Bool
  | none, _ => true
  | some (lo, hi), x => lo ≤ x && x ≤ hi

/-- グループの関数 1 つ。`sites` は、グループの外からこの関数に入る場所ごとの事実。`calls` は、この関数が呼ぶ仲間（グループのほかの関数）の番号。
仲間を呼ぶときも `x` は同じ変数のまま渡るので、`carry_over_flags` は「引き継ぎ」になる（647-674 行）。 -/
structure Member where
  sites : List Fact
  calls : List Nat

abbrev Group := List Member

/-- 実行: 関数 `t` の本体が、捕捉した値 `x` で実行される。 -/
inductive Enters (g : Group) : Nat → Int → Prop
  | outside : g[t]? = some m → f ∈ m.sites → f.holds x → Enters g t x
  | sibling : Enters g s x → g[s]? = some m → t ∈ m.calls → Enters g t x

/-- すべての場所で成り立つこと。区間では、全部を含む最小の区間（`hull`、838-855 行）。場所がなければ何も使わない。 -/
def common : List Fact → Fact
  | [] => none
  | [f] => f
  | f :: fs => match f, common fs with
    | some (a, b), some (c, d) => some (min a c, max b d)
    | _, _ => none

/-- 今の規則（`finalize_function`）: `t` への外からの場所だけを見て、仲間からの呼び出しは飛ばす（797-799 行）。 -/
def now (g : Group) (t : Nat) : Fact := common ((g[t]?.map (·.sites)).getD [])
/-- 直した規則: グループのどの関数への場所も合わせる。 -/
def fixed (g : Group) (_t : Nat) : Fact := common (g.flatMap (·.sites))
/-- 仲間からの呼び出しを引き継ぎにしない規則: 仲間に呼ばれる関数では、何も使わない。 -/
def alone (g : Group) (t : Nat) : Fact := if g.zipIdx.any (fun p => p.2 ≠ t && p.1.calls.contains t) then none else now g t

/-- 事実から `0 <= x < len` と分かり、`TABLE[x]` の境界検査を消すか。 -/
def removes (len : Int) : Fact → Bool
  | some (lo, hi) => 0 ≤ lo && hi < len
  | none => false

/-- 検査を消したのに、`x` が範囲外のまま関数 `t` に入る実行がある。 -/
def Bad (rule : Group → Nat → Fact) (len : Int) (g : Group) (t : Nat) : Prop :=
  removes len (rule g t) = true ∧ ∃ x, Enters g t x ∧ ¬ (0 ≤ x ∧ x < len)

/-- チケットの `item`。0 番が `read`、1 番が `skip`。簡約した後は、then ブランチが `read` を `0 <= i <= 2` で、
else ブランチが `skip` を何も分からない `i` で作る。 -/
def item : Group := [⟨[some (0, 2)], [1]⟩, ⟨[none], [0]⟩]
/-- 簡約する前の `item`（`-O0`）。どちらの関数も `if` の前の `let rec` で作るので、何も分からない。 -/
def unsimplified : Group := [⟨[none], [1]⟩, ⟨[none], [0]⟩]
/-- どちらの関数にも、`0 <= i <= 2` と分かってから入るグループ。 -/
def both : Group := [⟨[some (0, 2)], [1]⟩, ⟨[some (0, 2)], [0]⟩]

/-- `i = 3` で `skip` に入り、`skip` が `read` を呼ぶ。`read` の検査は消えている。 -/
theorem now_is_wrong : Bad now 3 item 0 :=
  ⟨by decide, 3, .sibling (s := 1) (.outside rfl (.head _) rfl) rfl (.head _), by decide⟩
theorem unsimplified_is_right : removes 3 (now unsimplified 0) = false := by decide

/-! ### 直した規則は、すべてのグループで正しい -/

theorem common_holds (fs : List Fact) : f ∈ fs → f.holds x = true → (common fs).holds x = true := by
  fun_induction common fs <;> grind [Fact.holds]

theorem supplied (h : Enters g t x) : ∃ f ∈ g.flatMap (·.sites), f.holds x = true := by
  induction h with
  | outside hm hf hx => exact ⟨_, List.mem_flatMap.mpr ⟨_, List.mem_of_getElem? hm, hf⟩, hx⟩
  | sibling _ _ _ ih => exact ih

theorem repaired (len : Int) (g : Group) (t : Nat) : ¬ Bad fixed len g t := by
  intro ⟨hr, x, hx, out⟩
  obtain ⟨f, hf, hh⟩ := supplied hx
  have := common_holds _ hf hh
  unfold fixed at hr
  cases h : common (g.flatMap (·.sites)) <;> simp_all [removes, Fact.holds] <;> omega

/-- どちらの関数にも範囲内と分かってから入るグループでは、直した規則も今と同じ検査を消す。`alone` では検査が戻る。 -/
theorem kept : removes 3 (now both 0) = true ∧ removes 3 (fixed both 0) = true ∧ removes 3 (alone both 0) = false := by decide
```
