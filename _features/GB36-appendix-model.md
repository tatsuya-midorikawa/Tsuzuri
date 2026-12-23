# GB36 付録: 境界がトラップを捕捉した後の、スレッドの状態のモデル

スレッドの状態を 8 つの値で書き、`export` の呼び出し（`call`）を 6 つの操作の列として書きます。トラップは、途中の操作の後で残りを飛ばすことに当たります。
トラップしない呼び出しは、境界に入ったときの状態に戻ります（`balanced`）。今の後始末 `now` は戻さず、GB36 の 3 つの症状が起きます（`lock_of_the_caller_is_lost`・`worker_crashes`・`thread_stays_counted`）。
直した後始末 `fixed` は、境界に入るときの 4 つの状態と、トラップの 7 つの位置のすべての組で、入ったときの状態に戻します（`repaired`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! `tsuzuri_try_<name>` の中でトラップしたときの、呼び出したスレッドの状態。行番号は HEAD `53d32133` のもの。 -/

/-- `export` の呼び出しが変える、スケジューラーの記録（`src/runtime/tzroutine.c`）。 -/
structure Thread where
  worker : Bool           -- tzroutine を走らせている（`m->curg` がある）。偽なら、ホストのスレッド（擬似 G）
  held : List Nat := []   -- 持っているロック（`g->held`、766 行）。先頭が最後に取ったもの
  scopes : Nat := 0       -- 開いているスコープの数（`g->spawn_scope`、755 行）
  depth : Nat := 0        -- `g->host_depth`（760 行）。擬似 G だけ
  counted : Bool := false -- `npseudo_running` に数えている（`g->outside` が 0、761 行）。擬似 G だけ
  locks : Nat := 0        -- G を M に固定している数（`g->locks`、769 行）
  sys : Nat := 0          -- `extern` の呼び出しの入れ子（`m->syscall_depth`、830 行）
  oldp : Bool := false    -- `extern` の呼び出しから戻ったら取り戻す P がある（`m->oldp`、831 行）
deriving DecidableEq, Repr

/-- `tz_<name>` の操作。ロック以外は、`src/llvm.rs` の `with_tzroutine_scopes`（3336 行）と
`with_blocking_externs`（3440 行）が、本体の前と `ret` の前に足す。 -/
inductive Step | callbackEnter | scopeEnter | lock (m : Nat) | unlock | scopeLeave | callbackExit
deriving DecidableEq, Repr

/-- 1 つの操作。組の 2 つ目は、`tsuzuri_tz_callback_enter` が返した深さ。 -/
def step : Thread × Nat → Step → Thread × Nat
  | (t, _), .callbackEnter =>                                       -- 2876-2884 行
    if t.worker && t.sys > 0 then ({ t with sys := 0, oldp := false, locks := t.locks + 1 }, t.sys) else (t, 0)
  | (t, d), .callbackExit =>                                        -- 2886-2892 行
    if d = 0 then (t, d) else ({ t with sys := d, oldp := true, locks := t.locks - 1 }, d)
  | (t, d), .scopeEnter =>                                          -- 2619-2628、2646-2655 行
    let t := { t with scopes := t.scopes + 1 }
    (if t.worker then t else { t with depth := t.depth + 1, counted := true }, d)
  | (t, d), .scopeLeave =>                                          -- 2630-2639、2700-2709 行
    let t := { t with scopes := t.scopes - 1 }
    (if t.worker then t else { t with depth := t.depth - 1, counted := t.counted && t.depth != 1 }, d)
  | (t, d), .lock m => ({ t with held := m :: t.held, counted := t.counted || !t.worker }, d) -- 4185-4202 行
  | (t, d), .unlock => ({ t with held := t.held.tail }, d)          -- 4204-4207 行

/-- ロック 2 を取って放す `export`。 -/
def call : List Step := [.callbackEnter, .scopeEnter, .lock 2, .unlock, .scopeLeave, .callbackExit]
def run (entered : Thread) (steps : List Step) : Thread := (steps.foldl step (entered, 0)).1

/-- トラップの後始末。引数は、境界に入ったときの状態と、トラップしたときの状態。 -/
abbrev Rule := Thread → Thread → Thread
/-- 今の規則: ロックをすべて放すだけ（`tzr_abandon`、4295 行）。 -/
def now : Rule := fun _ t => { t with held := [] }
/-- 直した規則: 境界に入ったときの状態へ戻す。 -/
def fixed : Rule := fun e t => { t with
  held := t.held.drop (t.held.length - e.held.length), scopes := e.scopes, depth := e.depth
  counted := t.counted && e.counted, locks := e.locks, sys := e.sys, oldp := e.sys > 0 }

/-- `call` が `k` 個目の操作の後でトラップし、境界が捕捉した後の状態。 -/
def trapped (r : Rule) (e : Thread) (k : Nat) : Thread := r e (run e (call.take k))

/-! ### 境界に入るときの状態 -/
/-- Tsuzuri の外にいるホストのスレッド。 -/
def outside : Thread := { worker := false }
/-- `nested` を呼んだホストのスレッド。ロック 1 を持ったまま、ホストの関数を呼んでいる。 -/
def holding : Thread := { worker := false, held := [1], scopes := 1, depth := 1, counted := true }
/-- `calls` のワーカー。ホストの関数を呼んでいる間は、P を手放している。 -/
def worker : Thread := { worker := true, sys := 1, oldp := true }
def entries : List Thread := [outside, holding, worker, { worker with held := [1] }]

/-- `Mutex.with_lock` の入口（4187 行）: このロックをもう持っていて、トラップする。 -/
def nests (t : Thread) (m : Nat) : Bool := m ∈ t.held
/-- `extern` の呼び出しの出口（2850-2854、2814-2822 行）: `oldp` が NULL なのに、そのフィールドを読む。 -/
def exitCrashes (t : Thread) : Bool := t.worker && t.sys ≤ 1 && !t.oldp

/-- トラップしない呼び出しは、どの状態から始めても、元の状態に戻る。 -/
theorem balanced : ∀ e ∈ entries, run e call = e := by decide

/-- A: 呼び出し元が持つロック 1 をもう一度取っても、トラップしない。 -/
theorem lock_of_the_caller_is_lost : nests holding 1 ∧ ¬ nests (trapped now holding 1) 1 := by decide
/-- B の 1 つ目の症状: ワーカーがホストの関数から戻るときに、NULL のフィールドを読む。 -/
theorem worker_crashes : ¬ exitCrashes worker ∧ exitCrashes (trapped now worker 2) := by decide
/-- B の 2 つ目の症状: スレッドが Tsuzuri の外に出ても「走っている」と数えられ、スコープも 1 つ残る。 -/
theorem thread_stays_counted :
    (trapped now outside 2).counted ∧ (trapped now outside 2).scopes = 1 := by decide

/-- 直した規則は、どの状態から始めて、どの位置でトラップしても、境界に入ったときの状態に戻す。 -/
theorem repaired : ∀ e ∈ entries, ∀ k ∈ List.range 7, trapped fixed e k = e := by decide
/-- ロックだけを直した規則でも、ロック以外だけを直した規則でも、戻らない状態がある。 -/
theorem both_steps_are_needed :
    (∃ k ∈ List.range 7, trapped (fun e t => { t with held := (fixed e t).held }) worker k ≠ worker) ∧
    (∃ k ∈ List.range 7, trapped (fun e t => { fixed e t with held := [] }) holding k ≠ holding) := by decide
```
