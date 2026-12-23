# GB20 付録: `Context`・`done`・`AfterFunc` のハンドルの数と、期限・取り消しが届くかどうかのモデル

親 `P` の子 `C` が 1 つのプログラムで、ハンドルの drop・親の取り消し・期限を 1 つの列として実行します。
今の規則 `now` では、`Context` のハンドルがなくなった後の親の取り消しと期限が、残っている `done` に届きません。`AfterFunc` には期限だけが届きません（`now_loses`・`now_reaches_after`）。
期限を早めに止める処理を消すだけの規則 `noStop` では、期限のない子への取り消しが届かないままです（`no_stop_is_not_enough`）。D1 の採らない案 2 に当たる規則 `close` では、`with_timeout` の `done` が期限より前に閉じます（`close_is_early`）。
既定案の規則 `fixed` では、どの順で drop しても、残っている `done` は `C` が終わったときだけ閉じます（`repaired`）。3 種類のハンドルがすべてなくなれば、今と同じように、期限のタイマーは止まり、記録は解放されます（`released`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 親 `P` の子 `C` が 1 つのプログラム。`P` のハンドルは残る。行番号は HEAD `53d32133` の `src/runtime/tzroutine.c` のもの。 -/

/-- プログラムと時間がすること。 -/
inductive Ev
  | done | after                    -- `Context.done c`、`Context.after_func c f`（どちらもハンドルを 1 つ返す）
  | dropCtx | dropDone | dropAfter  -- `Context`・`done` のチャンネル・`AfterFunc` のハンドルの drop
  | cancelParent                    -- `Context.cancel parent`
  | deadline                        -- `C` の期限が来る

structure St where
  timed : Bool                      -- `C` に期限がある（`with_timeout`・`with_deadline`）
  ctx : Nat := 1                    -- 残っているハンドルの数。`ctx` はランタイムの `handles`
  done : Nat := 0
  after : Nat := 0
  armed : Bool := timed             -- 期限のタイマーが動いている
  linked : Bool := true             -- `P` の子の一覧にある。`P` の取り消しは、一覧にある子だけに届く
  closed : Bool := false            -- `tzr_ctx_cancel`（7009）が `done` を閉じ、`AfterFunc` を起こした
  ended : Bool := false             -- 仕様の「終わった」。`P` が取り消されたか、`C` の期限が来た

/-- `now`: 今の規則。`noStop`: 期限を早めに止める処理だけを消す。`close`: 最後の `Context` のハンドルの drop で `done` を閉じる。
`fixed`: `done` と `AfterFunc` のハンドルも、`Context` のハンドルと同じに数える。 -/
inductive Rule | now | noStop | close | fixed deriving DecidableEq

/-- `C` を使っているハンドルの数。 -/
def Rule.users : Rule → St → Nat
  | .fixed, s => s.ctx + s.done + s.after
  | _, s => s.ctx                                                       -- `handles`（7272）

/-- ハンドルが 1 つ減った後の処理。 -/
def settle (r : Rule) (s : St) : St :=
  let last := r.users s = 0
  let s := { s with armed := s.armed && !(last && r ≠ .noStop)          -- 7272-7278: 期限を早めに止める
                    closed := s.closed || (last && r = .close) }
  if r.users s + s.after = 0 ∧ !s.armed then { s with linked := false } -- 6974-6985: 最後の参照で、一覧から外して解放する
  else s

/-- 1 つの出来事。起こらない出来事（ハンドルがないのに drop するなど）は `none`。 -/
def step (r : Rule) (s : St) : Ev → Option St
  | .done => if s.ctx = 0 then none else some { s with done := s.done + 1 }
  | .after => if s.ctx = 0 then none else some { s with after := s.after + 1 }
  | .dropCtx => if s.ctx = 0 then none else some (settle r { s with ctx := s.ctx - 1 })
  | .dropDone => if s.done = 0 then none else some (settle r { s with done := s.done - 1 })
  | .dropAfter => if s.after = 0 then none else some (settle r { s with after := s.after - 1 })
  | .cancelParent => some { s with closed := s.closed || s.linked, armed := s.armed && !s.linked, ended := true }
  | .deadline => if !s.timed then none else some { s with closed := s.closed || s.armed, armed := false, ended := true }

def run (r : Rule) (s : St) : List Ev → Option St
  | [] => some s
  | e :: es => (step r s e).bind fun s => run r s es

/-- 終わった `Context` の `done` のハンドルか `AfterFunc` が残っているのに、`done` が閉じず、関数も呼ばれない。
「`cancel` は自分と子孫の `done`（容量 0、何も送られない `Channel<unit>`）を閉じ」
「`after_func` は取り消しの後に関数を新しい tzroutine で 1 回呼びます（終わっていればすぐ）。」に反する。 -/
def Lost (r : Rule) (timed : Bool) (es : List Ev) : Bool :=
  (run r { timed } es).any fun s => s.ended && 0 < s.done + s.after && !s.closed
/-- 取り消しも期限もないのに、`done` が閉じる。 -/
def Early (r : Rule) (timed : Bool) (es : List Ev) : Bool :=
  (run r { timed } es).any fun s => s.closed && !s.ended

/-- `watch` と親の取り消し、`with_timeout` の `done`、期限のある `after_func`。 -/
theorem now_loses : Lost .now false [.done, .dropCtx, .cancelParent] ∧ Lost .now true [.done, .dropCtx, .deadline]
    ∧ Lost .now true [.after, .dropCtx, .deadline] := by decide
/-- `AfterFunc` は `C` の参照を持つので、親の取り消しは今も届く。 -/
theorem now_reaches_after : ¬ Lost .now false [.after, .dropCtx, .cancelParent] := by decide
/-- 期限を早めに止める処理を消すだけでは、期限のない子への取り消しが届かない。 -/
theorem no_stop_is_not_enough : Lost .noStop false [.done, .dropCtx, .cancelParent] := by decide
/-- 最後のハンドルの drop で閉じる規則では、`with_timeout` の `done` が期限より前に閉じる。 -/
theorem close_is_early : Early .close true [.done, .dropCtx] := by decide

/-- 直した規則で、いつも成り立つこと。 -/
def Kept (s : St) : Prop :=
  if s.ctx + s.done + s.after = 0 then s.armed = false ∧ s.linked = false
  else (s.closed ∨ s.linked) ∧ (s.timed → s.closed ∨ s.armed) ∧ (s.ended → s.closed) ∧ (s.closed → s.ended)

theorem kept_step (h : Kept s) (e : Ev) (hs : step .fixed s e = some t) : Kept t := by
  cases e <;> grind [Kept, step, settle, Rule.users]

theorem kept_run (es : List Ev) : ∀ s, Kept s → run .fixed s es = some t → Kept t := by
  induction es with
  | nil => grind [run]
  | cons e es ih =>
    intro s h hr
    cases hs : step .fixed s e with
    | none => simp [run, hs] at hr
    | some u => exact ih u (kept_step h e hs) (by simpa [run, hs] using hr)

/-- 直した規則では、どの順で drop しても、終わった `Context` の `done` は閉じ、終わる前には閉じない。 -/
theorem repaired (timed : Bool) (es : List Ev) (hr : run .fixed { timed } es = some s) (h : 0 < s.done + s.after) :
    s.closed ↔ s.ended := by
  have := kept_run es _ (by cases timed <;> simp [Kept]) hr
  grind [Kept]
/-- 3 種類のハンドルがすべてなくなれば、今と同じように、期限のタイマーは止まり、記録は解放される。 -/
theorem released (timed : Bool) (es : List Ev) (hr : run .fixed { timed } es = some s) (h : s.ctx + s.done + s.after = 0) :
    s.armed = false ∧ s.linked = false := by
  have := kept_run es _ (by cases timed <;> simp [Kept]) hr
  grind [Kept]
```
