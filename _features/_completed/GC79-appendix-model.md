# GC79 付録: `Seq` が隠す `Rc` と、2 つの tzroutine による所有者の数の更新のモデル

前半は、値と、`Type::can_capture`・`Type::can_send` の判定と、検査を通ったプログラムが作れる値です。今の規則では、`Send` と判定される列が `Rc` を持ちます（`now_hides`）。`Seq.__state` の `env` と `state` に `Capture` を求めると、`Send` か `Capture` と判定されるどの値からも `Rc` に届きません（`fixed_sound`）。
後半は、`Rc` の所有者の数を、読み出しと書き込みの 2 歩で更新する 2 つの tzroutine です。同時に動かなければ正しく数えますが（`alone`）、2 つの `Rc.share` が重なると、`main` の `cell` が残っているのにブロックが解放されます（`lost`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! `Seq` が隠す `Rc` と、2 つの tzroutine が更新する所有者の数。行番号は HEAD `53d32133` のもの。 -/

inductive Value
  | word                    -- `i64` など
  | rc                      -- `Rc` の所有者
  | pair (a b : Value)
  | fn (env : Value)        -- 関数値。`Seq` の `step` フィールドもこの型

/-- `Type::can_capture`（src/check.rs:1280-1346）。関数型の中は見ない（1344 行）。 -/
def Value.capture : Value → Bool
  | .word => true
  | .rc => false            -- 1330 行
  | .pair a b => a.capture && b.capture
  | .fn _ => true

/-- `Type::can_send`（src/check.rs:1369-1440）。関数型は、環境を作るときに検査した前提で真にする（1420-1440 行）。 -/
def Value.send : Value → Bool
  | .word => true
  | .rc => false
  | .pair a b => a.send && b.send
  | .fn _ => true

/-- 値を持つ tzroutine が `Rc` の所有者の数を変えられるか。 -/
def Value.reachesRc : Value → Bool
  | .word => false
  | .rc => true
  | .pair a b => a.reachesRc || b.reachesRc
  | .fn env => env.reachesRc

/-- 検査を通ったプログラムが作る値。`check` は、`Seq.__state` の `env` と `state` に `Capture` を求めるか。 -/
inductive Made (check : Bool) : Value → Prop
  | word : Made check .word
  | rc : Made check .rc
  | pair : Made check a → Made check b → Made check (.pair a b)
  | closure : Made check env → env.capture → Made check (.fn env)          -- src/polymorph.rs:4783-4830
  | box : Made check env → (check → env.capture) → Made check (.fn env)    -- src/check/builtins.rs:2044 は制約なし

/-- 今の規則: `Send` と判定される列が `Rc` を持つ。 -/
theorem now_hides : ∃ v, Made false v ∧ v.send ∧ v.reachesRc :=
  ⟨.fn (.pair .rc .word), .box (.pair .rc .word) nofun, rfl, rfl⟩

/-- 直した規則: `Send` か `Capture` と判定される値は、どれも `Rc` に届かない。 -/
theorem fixed_sound (h : Made true v) : v.send ∨ v.capture → v.reachesRc = false := by
  induction h <;> simp_all [Value.send, Value.capture, Value.reachesRc] <;> grind

/-! ### 2 つの tzroutine が同じ `Rc` の数を変えたとき -/

inductive Op | share | drop      -- `Rc.share` と、所有者の破棄
/-- 1 つの操作は、数の読み出しと書き込みの 2 歩に分かれる（atomic ではない）。 -/
structure Thread where
  ops : List Op
  read : Option Nat := none

structure State where
  count : Nat                    -- ブロックに書かれた所有者の数
  freed : Bool := false
  used : Bool := false           -- 解放した後のブロックを読み書きした
  first : Thread
  second : Thread

/-- `first`（`turn` が真）か `second` を 1 歩進める。 -/
def State.step (s : State) (turn : Bool) : State :=
  let t := if turn then s.first else s.second
  let put (s : State) (t : Thread) : State := if turn then { s with first := t } else { s with second := t }
  match t.ops, t.read with
  | [], _ => s
  | _, none => put { s with used := s.used || s.freed } { t with read := some s.count }
  | .share :: ops, some n => put { s with count := n + 1, used := s.used || s.freed } { ops }
  | .drop :: ops, some n => put { s with count := n - 1, used := s.used || s.freed, freed := s.freed || n == 1 } { ops }

/-- `main` の `cell` と、2 つの列の `mine` で、所有者は 3。列はどちらも 1 つ増やし、終わりに自分の 2 つを破棄する。 -/
def start : State := { count := 3, first := { ops := [.share, .drop, .drop] }, second := { ops := [.share, .drop, .drop] } }

/-- 交互に進まなければ、最後の所有者は `cell` だけで、数は 1。 -/
theorem alone : let s := ([true, true, true, true, true, true] ++ [false, false, false, false, false, false]).foldl State.step start
    s.count = 1 ∧ s.freed = false := by decide

/-- 2 つの `Rc.share` の読み出しが重なると、`cell` が残っているのにブロックが解放される。 -/
theorem lost : let s := ([true, false, true, false] ++ [true, true, true, true] ++ [false, false, false, false]).foldl State.step start
    s.freed = true := by decide
```
