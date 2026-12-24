# GD62 付録: 本体の検査に失敗した関数の呼び出しを読み飛ばす、書き込みの事実の不動点計算のモデル

引数か自分のローカル変数の借用を、呼び出し元の配列に書き込む関数だけの言語で、実行と、`src/ownership/call_facts.rs` の不動点計算を並べて定義します。
今の規則 `now` は、GD62 の A・B・C に当たる 3 つのプログラムを受理します。どれも、解放した文字列の借用が配列に残ります（`now_accepts`）。C は、宣言の順を逆にすると拒否されます（`now_other_order`）。
直した規則 `fixed` は 3 つとも拒否し（`fixed_rejects`）、借用元が残る同じ形の呼び出しは受理します（`fixed_accepts_valid`）。関数の数と本体によらず、受理したプログラムのどの深さの呼び出しも、解放した文字列の借用を残しません（`repaired`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 引数の `name` か自分のローカル変数 `mine` の借用を、呼び出し元の配列 `slot` に書き込む関数だけのプログラム。
行番号は HEAD `53d32133` のもの。 -/

inductive Arg | name | mine deriving DecidableEq
inductive Stmt
  | store (a : Arg)          -- `Array.write 0 a slot`
  | call (g : Nat) (a : Arg) -- 関数 `g` を、`a` と同じ `slot` で呼ぶ
  | arm                      -- `match words with | first :: _ -> first`。消費する腕への切り替えが要る
  | needs (g : Nat)          -- `g` の 2 つの結果を同時に使う。`contents_returns[g]` が決まるまでは E1014
  deriving DecidableEq
/-- 関数 `f` の本体は `p[f]`。どの文も、分岐で実行されないことがある。 -/
abbrev Program := List (List Stmt)
def Program.body (p : Program) (f : Nat) : List Stmt := p.getD f []

/-! ### 実行。深さ `d` までの呼び出し -/

/-- `f` の呼び出しは、引数の借用を `slot` に残すことがある。 -/
def keeps (p : Program) : Nat → Nat → Bool
  | 0, _ => false
  | d + 1, f => (p.body f).any fun
    | .store a => a = .name
    | .call g a => a = .name && keeps p d g
    | _ => false
/-- `f` の呼び出しは、終わった関数のローカル変数の借用を `slot` に残すことがある（解放後の使用）。
`docs/language/03-types-and-memory.md` の「関数の結果が持つ借用」は、その格納の位置で E1013 になると定める。 -/
def dangles (p : Program) : Nat → Nat → Bool
  | 0, _ => false
  | d + 1, f => (p.body f).any fun
    | .store a => a = .mine
    | .call g a => (a = .mine && keeps p d g) || dangles p d g
    | _ => false

/-! ### 所有権検査 -/

structure Fact where
  stores : Bool := false     -- `StoreFacts::stores` に (name, slot) がある
  failed : Bool := false     -- `CallFacts::failed`。このとき `StoreFacts::top` でもある
  contents : Bool := false   -- `contents_returns` が決まった
  deriving DecidableEq

inductive Rule | now | fixed deriving DecidableEq

/-- 1 つの文の検査。(エラーか, `name` の借用を `slot` に書き込むか)。 -/
def one (r : Rule) (final : Bool) (s : Nat → Fact) : Stmt → Bool × Bool
  | .store a => (a = .mine, a = .name)
  | .call g a =>
    if r = .now && (s g).failed then (false, false)   -- src/ownership/checker_body.rs:5761-5767。何も格納しない
    else if (s g).stores then (a = .mine, a = .name) else (false, false)
  | .arm => (r = .now && !final, false)               -- 最後の検査だけがやり直す。src/ownership.rs:1502-1519
  | .needs g => (!(s g).contents, false)

/-- 本体の検査。エラーで止まり、それまでに見つけた格納を返す。 -/
def check (r : Rule) (final : Bool) (s : Nat → Fact) : List Stmt → Bool × Bool
  | [] => (false, false)
  | x :: rest => let a := one r final s x
    if a.1 then (true, false) else let b := check r final s rest; (b.1, a.2 || b.2)

/-- 不動点計算の 1 回の検査（src/ownership/call_facts.rs の `joint_facts` 1647-1698 行と `check_facts` 3307-3320 行）。
今の規則の「失敗」は、一度立つと下がらない（1660 行）。直した規則の検査は「失敗」を読まないので、偽のままにする。 -/
def pass (r : Rule) (p : Program) (s : Nat → Fact) (f : Nat) : Nat → Fact :=
  let o := check r false s (p.body f)
  fun g => if g = f then
    { stores := (s f).stores || o.2, contents := !o.1, failed := if r = .now then (s f).failed || o.1 else false }
  else s g
/-- `order` の順に検査した後の事実。 -/
def facts (r : Rule) (p : Program) (order : List Nat) : Nat → Fact := order.foldl (pass r p) fun _ => {}

/-- `order` は `joint_facts` が実際に検査する順で、最後に、どの関数をもう一度検査しても事実が変わらない。 -/
def settled (r : Rule) (p : Program) (order : List Nat) : Bool :=
  (List.range p.length).all fun f => (List.range p.length).all fun g => pass r p (facts r p order) f g = facts r p order g
/-- 最後の検査が、どの関数にもエラーを出さない。 -/
def accepts (r : Rule) (p : Program) (order : List Nat) : Bool :=
  (List.range p.length).all fun f => !(check r true (facts r p order) (p.body f)).1

/-- A の `deepest`（0）と `main`（1）。 -/
def recursion : Program := [[.store .name, .call 0 .mine], [.call 0 .name]]
/-- B の `pick`（0）と `main`（1）。 -/
def listArm : Program := [[.store .name, .arm], [.call 0 .mine]]
/-- C の `pop`（0）、`keep`（1）、`main`（2）。`pop` の中の `keep` の呼び出しは、`pop` 自身の配列に書き込むので省いた。
この呼び出しがあるので、`pop` を先に宣言すると、`keep` が先に検査される。 -/
def sticky : Program := [[], [.needs 0, .store .name], [.call 1 .mine]]

/-- 今の規則は、3 つとも受理する。どれも、解放した文字列の借用が `slot` に残る。 -/
theorem now_accepts :
    (settled .now recursion [0, 0, 0, 1] ∧ accepts .now recursion [0, 0, 0, 1] ∧ dangles recursion 2 0) ∧
    (settled .now listArm [0, 1] ∧ accepts .now listArm [0, 1] ∧ dangles listArm 2 1) ∧
    (settled .now sticky [1, 0, 1, 2] ∧ accepts .now sticky [1, 0, 1, 2] ∧ dangles sticky 2 2) := by decide
/-- C の 2 つの関数の宣言の順を逆にすると、`keep` は `pop` の後に検査され、正しく拒否される。 -/
theorem now_other_order : settled .now sticky [0, 1, 2] ∧ !accepts .now sticky [0, 1, 2] := by decide

/-- 直した規則は、3 つとも拒否する。 -/
theorem fixed_rejects :
    (settled .fixed recursion [0, 0, 1] ∧ !accepts .fixed recursion [0, 0, 1]) ∧
    (settled .fixed listArm [0, 1] ∧ !accepts .fixed listArm [0, 1]) ∧
    (settled .fixed sticky [1, 0, 1, 2] ∧ !accepts .fixed sticky [1, 0, 1, 2]) := by decide

/-- 借用元の変数が残る呼び出しは、直した規則でも受理する。 -/
theorem fixed_accepts_valid :
    ([([[.store .name, .call 0 .name], [.call 0 .name]], [0, 0, 1]), ([[.store .name, .arm], [.call 0 .name]], [0, 1]),
      ([[], [.needs 0, .store .name], [.call 1 .name]], [1, 0, 1, 2])] : List (Program × List Nat)).all
      fun (p, order) => settled .fixed p order && accepts .fixed p order := by decide

theorem check_all (s : Nat → Fact) (body : List Stmt) : (check .fixed b s body).1 = false →
    ∀ x ∈ body, (one .fixed b s x).1 = false ∧ ((one .fixed b s x).2 = true → (check .fixed b s body).2 = true) := by
  induction body <;> grind [check]

theorem same (s : Nat → Fact) (body : List Stmt) : check .fixed b s body = check .fixed c s body := by
  have h (x : Stmt) : one .fixed b s x = one .fixed c s x := by cases x <;> simp [one]
  induction body <;> simp [check, *]

/-- 直した規則は、関数がいくつあっても、本体が何でも正しい。事実が決まり（`hs`）、最後の検査がエラーを出さなければ（`ha`）、
どの深さの呼び出しも、終わった関数のローカル変数の借用を残さない。 -/
theorem repaired (p : Program) (s : Nat → Fact) (hs : ∀ f g, pass .fixed p s f g = s g)
    (ha : ∀ f, (check .fixed true s (p.body f)).1 = false) :
    ∀ d f, (keeps p d f = true → (s f).stores = true) ∧ dangles p d f = false := by
  intro d
  induction d with
  | zero => simp [keeps, dangles]
  | succ d ih =>
    intro f
    have h := check_all s (p.body f) (ha f)
    have hf := hs f f
    constructor
    · intro hk
      simp only [keeps, List.any_eq_true] at hk
      obtain ⟨x, hx, hk⟩ := hk
      have := h x hx
      have := same (b := true) (c := false) s (p.body f)
      cases x <;> grind [one, pass]
    · simp only [dangles, List.any_eq_false]
      intro x hx
      have := h x hx
      cases x <;> grind [one]
```
