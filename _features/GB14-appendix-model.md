# GB14 付録: 再借用が残る値の move を検査する規則のモデル

参照を持つ値を、その参照の再借用が残る間に move するプログラムの形をすべて並べ、今の規則、直した規則、採らない 2 つの案を、仕様から書いた安全性の定義と比べます。`flagOnly_unsound` の反例が受け入れ条件の `Slot` のプログラム、`typeOnly_refuses_mixed` の反例がタプル代入のプログラムに当たります。Lean 4.37.1 で、`Mathlib` なしで通ります。

```lean
/-! 値 `h` を、`h` が持つ参照の 1 つの再借用 `a` が生きている間に move するプログラム:

    let a = ref (h が持つ参照の先)   -- または ref mut
    callee h                        -- h を move する。callee は同じ参照を通して読むか書く
    a を後で使う / 使わない

写した規則: `src/ownership/checker_body.rs` の `moved_while_reborrowed`（1515〜1522 行）と、
引数の借用を作る `external_loans`（629 行から）。 -/

inductive Kind | shared | exclusive deriving DecidableEq

structure Prog where
  held : Kind      -- `h` が持ち、`a` が再借用する参照
  mixed : Bool     -- `h` は、別の値への排他参照も持つ
  tuple : Bool     -- `h` は、タプル型の引数か、その部分
  reborrow : Kind  -- `a`
  writes : Bool    -- `callee` が書く
  used : Bool      -- move の後で `a` を使う
  deriving DecidableEq

/-- 型検査を通るもの: 共有参照からは、書き込みも排他の再借用もできない。 -/
def typed (p : Prog) : Bool :=
  p.held == .exclusive || (!p.writes && p.reborrow == .shared)

def bools := [false, true]
def kinds := [Kind.shared, Kind.exclusive]
def programs : List Prog :=
  (kinds.flatMap fun h => bools.flatMap fun m => bools.flatMap fun t =>
    kinds.flatMap fun r => bools.flatMap fun w => bools.map fun u =>
      ⟨h, m, t, r, w, u⟩).filter typed

/-! 参照する意味（`docs/language/03-types-and-memory.md` の「呼び出し引数の暗黙の借用」）: 共有借用は
同時に複数使える。元の参照を通した書き込みは、すべての再借用を終わらせ、読み取りは、排他の再借用を終わらせる。
終わった再借用を使うプログラムが誤り。 -/
def safe (p : Prog) : Bool := !p.used || (!p.writes && p.reborrow == .shared)

/-- `Loan::mutable`。`external_loans` は、タプルの引数の借用に排他の印を付けない（659 行）。 -/
def flag (p : Prog) : Bool := p.held == .exclusive && !p.tuple
/-- 借用の根が引数で、その引数の型が排他参照に届く。 -/
def unknown (p : Prog) : Bool := p.tuple && (p.held == .exclusive || p.mixed)

/-- 今の規則: 生きている再借用があれば、いつも拒否する。 -/
def current (p : Prog) : Bool := !p.used
/-- 直した規則: 排他の印がある借用と、印が当てにならない借用だけを比べる。 -/
def fixed (p : Prog) : Bool := !(p.used && (flag p || unknown p))
/-- 採らない案 1: 印だけを見る。 -/
def flagOnly (p : Prog) : Bool := !(p.used && flag p)
/-- 採らない案 2: move する値の型が排他参照に届くかだけを見る。 -/
def typeOnly (p : Prog) : Bool := !(p.used && (p.held == .exclusive || p.mixed))

/-- 今の規則の反例: 共有参照だけを持つ値の move を、安全なのに拒否する。 -/
theorem current_refuses_shared :
    ∃ p ∈ programs, p.held = .shared ∧ p.mixed = false ∧ safe p ∧ current p = false := by decide

/-- 直した規則は、誤ったプログラムを受理しない。 -/
theorem fixed_sound : ∀ p ∈ programs, fixed p → safe p := by decide
/-- 直した規則は、共有参照の再借用が残る move を、排他参照も持つタプルの引数のほかはすべて受理する。 -/
theorem fixed_accepts_shared :
    ∀ p ∈ programs, p.held = .shared → unknown p = false → fixed p := by decide

theorem flagOnly_unsound :
    ∃ p ∈ programs, p.tuple ∧ flagOnly p ∧ safe p = false := by decide
theorem typeOnly_refuses_mixed :
    ∃ p ∈ programs, safe p ∧ fixed p ∧ typeOnly p = false := by decide
```
