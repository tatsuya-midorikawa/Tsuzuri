# GD63 付録: 選択した参照の場所、共有だけという事実、引数の置き換え、ブロックの所有者の 4 つの規則の最小のモデル

GD63 の A〜D を、欠陥に関わる値だけを残した小さな言語で書き、検査の規則と実行を並べます。`now` は今の規則、`fixed` はチケットの「進め方」の規則です。
どれも、今の規則が受理して解放した値を読むプログラム（`now_unsafe`）と、直した規則が、プログラムの大きさによらず、そうしたプログラムを受理しないこと（`fixed_exact`、`fixed_sound`）を示します。
A の `fixed_places` は、直した規則が挙げる場所が実際に指す場所と一致し、格納した借用を今と同じく挙げないことも示します。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

## A

```lean
/-! A。関数の中の参照と、`deref` が指す場所。行番号は HEAD `53d32133` のもの。 -/

/-- 関数の中で作れる参照。`p` は引数の番号。 -/
inductive Ref
  | param (p : Nat)            -- 引数そのもの。`fallback`
  | read (p : Nat)             -- 引数の参照先から読んだ参照。`notes[0]`
  | choice (a b : Ref)         -- `if`・`match` の選択と、ループの中の代入
  | stored (r : Ref) (p : Nat) -- `r` の先のセルに、`p` の参照先の借用が格納された後の `r`

/-- `deref r` で読む値は、どの引数の参照先から来るか。セルへの格納は、`r` が指す場所を変えない。 -/
def targets : Ref → List Nat
  | .param p | .read p => [p]
  | .choice a b => targets a ++ targets b
  | .stored r _ => targets r

/-- 値が借用を持つ理由。今の `Value::through`（src/ownership.rs:160-165）は、`read` と `stored` を区別しない。 -/
inductive Mark | direct | read | stored deriving DecidableEq

def loans : Ref → List (Nat × Mark)
  | .param p => [(p, .direct)]
  | .read p => [(p, .read)]                  -- `read_places`。src/ownership/checker_body.rs:7232-7236
  | .choice a b => loans a ++ loans b        -- `Value::absorb`。src/ownership.rs:179-196
  | .stored r p => loans r ++ [(p, .stored)] -- `store_hidden_except`。src/ownership/checker_body.rs:4281-4305

inductive Rule | now | fixed deriving DecidableEq

/-- `Checker::place` の `E::Dereference`（src/ownership/checker_body.rs:2465-2474）。
飛ばさない借用が 1 つでもあれば、飛ばす印の借用を場所の一覧から除く。 -/
def places (r : Rule) (e : Ref) : List Nat :=
  let skip (m : Mark) : Bool := if r = .now then m ≠ .direct else m = .stored
  let rest := (loans e).filter fun l => !skip l.2
  (if rest.isEmpty then loans e else rest).map (·.1)

/-- `e` を通して読んだ借用を、呼び出しの後で使うプログラムを受理するか。`dead` は、呼び出しの後で借用元が解放される引数。 -/
def accepts (r : Rule) (e : Ref) (dead : List Nat) : Bool := (places r e).all (· ∉ dead)
/-- 解放した値を読まないか。 -/
def safe (e : Ref) (dead : List Nat) : Bool := (targets e).all (· ∉ dead)

/-- `let note = if notes.length > 0 then notes[0] else fallback`。`notes` は 0、`fallback` は 1。 -/
def note : Ref := .choice (.read 0) (.param 1)

/-- 今の規則は、`notes` の借用元が先に解放されるプログラムを受理する。 -/
theorem now_unsafe : accepts .now note [0] ∧ !safe note [0] := by decide
/-- 片方だけのときと、両方が同じ種類のときは、今の規則でも拒否される。 -/
theorem now_controls : [.read 0, .choice (.read 0) (.read 1), .choice (.param 0) (.param 1)].all
    (fun e => !accepts .now e [0]) := by decide

theorem targets_ne (e : Ref) : targets e ≠ [] := by induction e <;> simp_all [targets]
theorem rest_eq (e : Ref) : ((loans e).filter fun l => !decide (l.2 = .stored)).map (·.1) = targets e := by
  induction e <;> simp_all [loans, targets]

/-- 直した規則が挙げる場所は、どの式でも、実際に指す場所と一致する。格納した借用は、今と同じく挙げない。 -/
theorem fixed_places (e : Ref) : places .fixed e = targets e := by
  have h := rest_eq e
  have : ((loans e).filter fun l => !decide (l.2 = .stored)) ≠ [] := by
    intro h0; rw [h0] at h; exact targets_ne e h.symm
  simp [places, List.isEmpty_iff, this, h]

theorem fixed_exact (e : Ref) (dead : List Nat) : accepts .fixed e dead = safe e dead := by
  simp [accepts, safe, fixed_places]
```

## B・C・D

```lean
/-! B・C・D。それぞれ、欠陥に関わる値だけを残した小さな言語。行番号は HEAD `53d32133` のもの。 -/

inductive Rule | now | fixed deriving DecidableEq

/-! ### B。「結果は引数の共有だけ」という事実の更新 -/
namespace B

/-- `ref Rc<Hub>` の引数を取り、`Rc<Hub>` を返す関数の結果の候補。 -/
inductive Item
  | share           -- `Rc.share hub`
  | fresh           -- `hub` を参照する関数を持つ、新しいブロック
  | call (g : Nat)  -- `g hub`
  deriving DecidableEq
abbrev Program := List (List Item)

/-- 深さ `d` までの呼び出しで、`f` の結果が `hub` への参照を持ちうるか。 -/
def borrows (p : Program) : Nat → Nat → Bool
  | 0, _ => false
  | d + 1, f => (p.getD f []).any fun
    | .share => false | .fresh => true | .call g => borrows p d g

/-- `share` は `share_returns`（A34）が `Some` であること、`keeps` は引数が結果へ届くこと（A28）を表す。 -/
structure Fact where
  share : Bool := false
  keeps : Bool := false
  deriving DecidableEq

/-- 結果が、引数の共有と、共有ではない借用を持つか（src/ownership/checker_body.rs:10201-10211）。 -/
def shared (s : Nat → Fact) : Item → Bool
  | .share => true | .fresh => false | .call g => (s g).share
def held (s : Nat → Fact) : Item → Bool
  | .share => false | .fresh => true | .call g => (s g).keeps && !(s g).share

/-- 本体の 1 回の検査（src/ownership/call_facts.rs:3332-3366）と、事実の更新（1677-1682）。
今の規則は、結果が共有だけではないと分かっても、前の回の `share` を消さない。 -/
def pass (r : Rule) (p : Program) (s : Nat → Fact) (f : Nat) : Nat → Fact :=
  let body := p.getD f []
  let only := body.any (shared s) && !body.any (held s)
  fun g => if g = f then
    { share := if r = .now then (s f).share || only else only
      keeps := (s f).keeps || body.any (shared s) || body.any (held s) }
  else s g
def facts (r : Rule) (p : Program) (order : List Nat) : Nat → Fact := order.foldl (pass r p) fun _ => {}
/-- どの関数をもう一度検査しても、事実が変わらない。 -/
def settled (r : Rule) (p : Program) (order : List Nat) : Bool :=
  (List.range p.length).all fun f => (List.range p.length).all fun g => pass r p (facts r p order) f g = facts r p order g

/-- `route`（0）と `forward`（1）。 -/
def hubs : Program := [[.share, .call 1], [.call 0, .fresh]]
/-- `forward` を先に宣言すると、`route` が先に検査される。結果が `hub` を参照するのに、共有だけとみなされる。 -/
theorem now_unsafe : settled .now hubs [0, 1, 0, 1] ∧ (facts .now hubs [0, 1, 0, 1] 0).share ∧ borrows hubs 2 0 := by decide
/-- `route` を先に宣言すると、正しい事実になる。 -/
theorem now_other_order : settled .now hubs [1, 0, 1, 0] ∧ !(facts .now hubs [1, 0, 1, 0] 0).share := by decide

/-- 直した規則で決まった事実は、関数がいくつあっても、検査の順が何でも正しい。 -/
theorem fixed_sound (p : Program) (s : Nat → Fact) (hs : ∀ f g, pass .fixed p s f g = s g) :
    ∀ d f, borrows p d f = true → (s f).keeps = true ∧ (s f).share = false := by
  intro d
  induction d with
  | zero => simp [borrows]
  | succ d ih =>
    intro f h
    simp only [borrows, List.any_eq_true] at h
    obtain ⟨x, hx, h⟩ := h
    have : (p.getD f []).any (held s) = true := List.any_eq_true.2 ⟨x, hx, by cases x <;> simp_all [held]⟩
    have hf := hs f f
    simp only [pass, this] at hf
    rw [← hf]; simp
end B

/-! ### C。`ref mut` の引数の全体の置き換え -/
namespace C

inductive Stmt
  | write    -- `Array.write 0 (\() -> rows[0] + rows[1]) (ref mut page.sum[0..])`
  | copy     -- `let sum = page.sum[0]`
  | replace  -- `deref page = Page { .. }`。古い `page.rows` を解放する
  | call     -- `sum ()`
  deriving DecidableEq

/-- 実行。`gen` は今の `page.rows` の番号、`slot` と `sum` は `page.sum[0]` と `sum` が借用した `page.rows` の番号。
解放した配列を読むと偽を返す。 -/
def runs (gen : Nat) (slot sum : Option Nat) : List Stmt → Bool
  | [] => true
  | .write :: s => runs gen (some gen) sum s
  | .copy :: s => runs gen slot slot s
  | .replace :: s => runs (gen + 1) none sum s
  | .call :: s => (sum = none ∨ sum = some gen) && runs gen slot sum s

/-- この後で `sum` を呼ぶか。 -/
def live : List Stmt → Bool
  | [] => false
  | .call :: _ => true
  | .copy :: _ => false
  | _ :: s => live s

/-- 検査。`kept` は `State::kept` に、`held` はローカル変数 `sum` に、`page.rows` の借用があるか。 -/
def check (r : Rule) (kept held : Bool) : List Stmt → Bool
  | [] => true
  | .write :: s => check r true held s
  | .copy :: s => check r kept (r = .fixed && kept) s                -- src/ownership/checker_body.rs:7232-7236
  | .replace :: s => !(held && live s) && check r false held s       -- `replaced_target`。9060-9125
  | .call :: s => check r kept held s

theorem now_unsafe : check .now false false [.write, .copy, .replace, .call] ∧
    !runs 0 none none [.write, .copy, .replace, .call] := by decide
/-- 直した規則でも、`sum` の最後の呼び出しの後の置き換えは受理する。 -/
theorem fixed_accepts_valid : check .fixed false false [.write, .copy, .call, .replace] := by decide

theorem fixed_sound (s : List Stmt) : ∀ gen slot sum kept held,
    (slot = none ∨ slot = some gen ∧ kept = true) → (sum = none ∨ sum = some gen ∧ held = true ∨ live s = false) →
    check .fixed kept held s = true → runs gen slot sum s = true := by
  induction s with
  | nil => simp [runs]
  | cons x s ih => cases x <;> grind [runs, check, live]
end C

/-! ### D。ブロックの所有者の数え方 -/
namespace D

/-- ブロックの借用を持つ値 `log` と、検査が「同じブロックの所有者」に数えるローカル変数。 -/
inductive Local
  | owner (moved : Bool)  -- `config`、`shared`、`tree`
  | reference             -- `current`。所有者への参照
  | child                 -- `first`。別のブロック（子）の共有
  | log
  deriving DecidableEq

def owners (l : List Local) : Nat := l.countP (· = .owner false)
/-- 実行。`l` は破棄の順（宣言の逆順）、`count` はブロックの所有者の数。`log` の破棄のときにブロックがなければ偽を返す。 -/
def runs (count : Nat) : List Local → Bool
  | [] => true
  | .owner false :: l => runs (count - 1) l
  | .log :: l => decide (0 < count) && runs count l
  | _ :: l => runs count l

/-- 検査が、`log` の破棄までブロックを保つ所有者とみなすローカル変数。今の規則は、`note_block_share`
（src/ownership/checker_body.rs:8841-8882）が記録した参照と、子の共有も数える。 -/
def counts (r : Rule) : Local → Bool
  | .owner moved => !moved
  | .reference | .child => r = .now
  | .log => false
/-- `log` より前に宣言したローカル変数の中に、そうした所有者があれば受理する（8680-8716）。 -/
def check (r : Rule) : List Local → Bool
  | [] => true
  | .log :: l => l.any (counts r) && check r l
  | _ :: l => check r l

/-- D の 1 つ目（`config`・`current`・`log`・`shared`）と 2 つ目（`first`・`log`・`tree`）の、破棄の順。 -/
def named : List Local := [.owner false, .log, .reference, .owner true]
def helper : List Local := [.owner false, .log, .child]
theorem now_unsafe : (check .now named ∧ !runs (owners named) named) ∧ (check .now helper ∧ !runs (owners helper) helper) := by decide

theorem any_owner (l : List Local) : l.any (counts .fixed) = decide (0 < owners l) := by
  induction l with
  | nil => rfl
  | cons x l ih => rcases x with ⟨_ | _⟩ | _ | _ | _ <;> simp_all [counts, owners]
/-- 直した規則は、ローカル変数がいくつあっても、実行の結果と一致する。 -/
theorem fixed_exact (l : List Local) : check .fixed l = runs (owners l) l := by
  induction l with
  | nil => rfl
  | cons x l ih => rcases x with ⟨_ | _⟩ | _ | _ | _ <;> simp_all [check, runs, any_owner, owners]
end D
```
