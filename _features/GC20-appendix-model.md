# GC20 付録: ブロッキング呼び出しから戻った M と、P の記録のモデル

1 個の P と好きな数の M が、ブロッキング呼び出しに入り、P を取り上げられ、戻る順をすべて許すモデルです。
今の規則では、M1 が、M2 の呼び出しの中にある P を取り戻し、記録 `runm` は M2 を指したままになります（`now_wrong`）。sysmon の信号は M2 に送られ、P で走っている M1 には届きません。
直した規則では、M の数と操作の順によらず、走っている M と記録が一致します（`fixed_right`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 1 個の P と、好きな数の M。行番号は `src/runtime/tzroutine.c`（HEAD `53d32133`）のもの。
`docs/architecture/03-frontend-and-types.md` の「tzroutine のランタイム（TZ01）」:
「ブロッキング呼び出しや固定された G の待ちから戻った G は `tzr_acquirep` が付け直す」（P の記録 `runm`・`run_lo`・`run_hi` について） -/

inductive Status | running | syscall | idle deriving DecidableEq -- `p->status`

structure S where
  status : Status := .idle
  runm : Option Nat := none   -- `p->runm`。sysmon の `tzr_async_kick`（3431 行）が信号を送る M
  holder : Option Nat := none -- P を持ち、G の生成コードを走らせている M
  calls : List Nat := []      -- この P を `oldp` に持ったまま、ブロッキング呼び出しの中にいる M

inductive Step
  | run (m : Nat)   -- 空きの P を取り、G を走らせる: `tzr_execute`（1544 行）か、遅い復帰の `tzr_acquirep_for`（2759 行）
  | enter (m : Nat) -- ブロッキング呼び出しに入る: `tzr_entersyscall`（2804-2811 行）
  | take            -- sysmon が、呼び出しの中の P を取り上げる: `tzr_retake`（3524-3527 行）
  | exit (m : Nat)  -- ブロッキング呼び出しから戻る: `tzr_exitsyscall_for`（2820-2829 行）

/-- `fixed` は、直した規則かどうか。起こりえない操作は、何も変えない。 -/
def step (fixed : Bool) (s : S) : Step → S
  | .run m => if s.status = .idle ∧ m ∉ s.calls then { s with status := .running, runm := some m, holder := some m } else s
  | .enter m => if s.holder = some m then { s with status := .syscall, holder := none, calls := m :: s.calls } else s
  | .take => if s.status = .syscall then { s with status := .idle } else s
  | .exit m =>
    if m ∉ s.calls then s else
    let s := { s with calls := s.calls.erase m }
    -- `SYSCALL` から `RUNNING` への compare-exchange。だれの呼び出しかは見ない
    if s.status = .syscall then { s with status := .running, holder := some m, runm := if fixed then some m else s.runm }
    else s -- 負けた M は、空きの P を待つ（後の `run m`）

def after (fixed : Bool) (steps : List Step) : S := steps.foldl (step fixed) {}

/-- M1 の呼び出しの間に、P が M2 に渡り、M2 も呼び出しに入る。そこへ M1 が戻る。 -/
def trace : List Step := [.run 1, .enter 1, .take, .run 2, .enter 2, .exit 1]

/-- 今の規則。P で走っているのは M1 なのに、記録は M2 を指す。sysmon の信号は、何度送っても M1 に届かない。 -/
theorem now_wrong : (after false trace).holder = some 1 ∧ (after false trace).runm = some 2 := by decide

/-- 直した規則。M の数と操作の順によらず、P で走っている M と記録は一致する。 -/
theorem fixed_right (steps : List Step) (m : Nat) : (after true steps).holder = some m → (after true steps).runm = some m := by
  have inv : ∀ (l : List Step) (s : S), (s.holder = some m → s.runm = some m) →
      (l.foldl (step true) s).holder = some m → (l.foldl (step true) s).runm = some m := by
    intro l
    induction l with
    | nil => exact fun _ h => h
    | cons a l ih => intro s h; exact ih _ (by cases a <;> grind [step])
  exact inv steps {} (by simp)

/-- 速い復帰が自分の呼び出しの P を取り戻すときは、記録は初めから正しい。付け直すのは、違うときだけでよい。 -/
theorem own_call_needs_nothing : (after false [.run 1, .enter 1, .exit 1]).runm = some 1 := by decide
```
