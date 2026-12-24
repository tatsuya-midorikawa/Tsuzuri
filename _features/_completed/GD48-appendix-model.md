# GD48 付録: 共有参照を通した書き込みと、混ざった借用の印の最小のモデル

`v[0] = 9` と `h.view[0] = 9` の経路にある参照の型と、借用検査が参照に結び付ける借用（loan）を並べて定義します。
今の規則 `now` は、GD48 の `next_row` と `Cursor` の書き込みを受理します（`now_accepts`）。参照が自分の loan だけを持つときは正しく判定します（`now_is_right_without_mixing`）。
`exclusive_places` の選別をやめる案 `unfiltered` は、`Cursor` の書き込みを防げず、正しい書き込みを拒否します（`unfiltered_is_wrong`）。
直した規則 `fixed` は、どの経路でも、仕様が許す書き込みだけを受理し、許す書き込みを 1 つも拒否しません（`fixed_is_right`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! `v[0] = 9` や `h.view[0] = 9` の書き込みを、借用検査が受理するか。
行番号は、HEAD `53d32133` の `src/ownership/checker_body.rs` のもの。 -/

/-- ローカル変数が持つ参照の作り方。`Bool` は `ref mut` なら `true`、`ref` なら `false`。 -/
inductive Val
  | borrow (owner : Nat) (excl : Bool) -- `ref xs`・`ref mut xs`
  | bundled (v w : Val)                -- タプル `(v, w)` を分解した `v`。region を書かない関数に `w` と `v` を貸した結果も同じ

/-- 書き込みの経路。最後の参照の先の要素かフィールドに書き込む。 -/
inductive Path
  | here (v : Val)                     -- `v[0]`
  | stored (h v : Val)                 -- `h.view[0]`。`h` は、`v` をフィールドに持つローカル変数のレコードを指す
  | param (excl : Bool) (v : Val)      -- `h.view[0]`。`h` は引数で、型は `ref mut H`（`false` は `ref H`）。region を書かない

/-! ### 参照する意味（`docs/language/03-types-and-memory.md` の「呼び出し引数の暗黙の借用」）
「可変なオーナー（`let mut`）または排他参照（`ref mut`）をルートとし」た場所への代入と排他借用が許される。
経路にある参照が、1 つでも `ref` なら許されない。 -/

/-- 参照の型。`true` は `ref mut`。まとめても、呼び出しに渡しても変わらない。 -/
def Val.ty : Val → Bool
  | .borrow _ e => e
  | .bundled v _ => v.ty

/-- 書き込みの経路にある参照の型。 -/
def Path.types : Path → List Bool
  | .here v => [v.ty]
  | .stored h v => [h.ty, v.ty]
  | .param e v => [e, v.ty]

def Path.allowed (p : Path) : Bool := p.types.all id

/-! ### 今の検査 -/

/-- 値が持つ借用（loan）の、借用元と `Loan::mutable`。 -/
def Val.loans : Val → List (Nat × Bool)
  | .borrow o e => [(o, e)]
  | .bundled v w => v.loans ++ w.loans

/-- 最後の参照が持つと検査が見なす loan（2459-2479 の `E::Dereference`）。 -/
def Path.loans : Path → List (Nat × Bool)
  | .here v | .stored _ v => v.loans
  | .param e _ => [(1000, e)] -- 645 と 675 の `external_loans`。引数の loan は 1 つで、フィールドの参照も同じ loan を持つ

/-- 2568-2569 の `shared_exclusive`。`ref` の先の型が排他参照を持つときだけ拒否する。 -/
def sharedHoldsExclusive : List Bool → Bool
  | [e, e'] => !e && e'
  | _ => false

/-- 2666-2670 の `exclusive_places` が、排他の loan が 1 つでもあれば排他のものだけを残し、
1838 の `access` が、残った loan がすべて排他かを見る。 -/
def Path.now (p : Path) : Bool := !sharedHoldsExclusive p.types && p.loans.any (·.2)

/-- 採らない案。2666-2670 の選別をやめ、すべての loan が排他であることを求める。 -/
def Path.unfiltered (p : Path) : Bool := !sharedHoldsExclusive p.types && p.loans.all (·.2)

/-- 直した規則。経路に `ref` が 1 つでもあれば拒否する。loan の検査は変えない。 -/
def Path.fixed (p : Path) : Bool := p.types.all id && p.loans.any (·.2)

/-! ### 反例 -/

/-- `next_row (ref mut pos) (ref rows)` の結果 `row` への `row[0] = 9`。`let (count, view) = …` の `view` も同じ。 -/
def row : Path := .here (.bundled (.borrow 0 false) (.borrow 1 true))
/-- 引数 `c : ref mut Cursor` の、`ref` のフィールドを通した `c.text[c.pos] = 0`。 -/
def cursor : Path := .param true (.borrow 0 false)
/-- 正しい書き込み。`ref mut xs` と `ref k` を渡した関数が返す `ref mut [i64]` への代入。 -/
def slot : Path := .here (.bundled (.borrow 0 true) (.borrow 1 false))

theorem now_accepts : row.now ∧ ¬ row.allowed ∧ cursor.now ∧ ¬ cursor.allowed := by decide
/-- 選別をやめても `cursor` は受理されたままで、正しい `slot` が拒否される。 -/
theorem unfiltered_is_wrong : ¬ row.unfiltered ∧ cursor.unfiltered ∧ slot.allowed ∧ ¬ slot.unfiltered := by decide
theorem fixed_examples : ¬ row.fixed ∧ ¬ cursor.fixed ∧ slot.fixed := by decide

/-! ### すべての経路で成り立つこと -/

/-- 今の検査が正しいのは、参照が自分の loan だけを持つとき。 -/
theorem now_is_right_without_mixing (o o' : Nat) (e e' : Bool) :
    (Path.here (.borrow o e)).now = (Path.here (.borrow o e)).allowed ∧
    (Path.stored (.borrow o e) (.borrow o' e')).now = (Path.stored (.borrow o e) (.borrow o' e')).allowed := by
  cases e <;> cases e' <;> simp [Path.now, Path.allowed, Path.types, Path.loans, Val.ty, Val.loans, sharedHoldsExclusive]

/-- `ref mut` の参照は、必ず排他の loan を持つ。 -/
theorem exclusive_has_loan (v : Val) : v.ty = true → v.loans.any (·.2) = true := by
  induction v <;> grind [Val.ty, Val.loans]

/-- 直した規則は、許される書き込みだけを受理し、許される書き込みを拒否しない。 -/
theorem fixed_is_right (p : Path) : p.fixed = p.allowed := by
  have := exclusive_has_loan
  cases p <;> grind [Path.fixed, Path.allowed, Path.types, Path.loans]
```
