# GC22 付録: 1 つのソケットを待つ tzroutine と、1 回だけの通知のモデル

1 つのソケットから、好きな数の tzroutine が 1 バイトずつ読むモデルです。相手が書く量と、書き込み・通知・`recv`・待ちの順は、すべて許します。
今の規則では、1 バイトが残り、通知は処理が終わっているのに、tzroutine 2 が眠ったままになります（`now_sleeps`）。
直した規則では、tzroutine の数と操作の順によらず、眠っている tzroutine には、読むものがないか、起こす通知が残っています（`fixed_right`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 1 つのソケットと、そこから読む好きな数の tzroutine。行番号は `src/runtime/tzroutine.c`（HEAD `53d32133`）のもの。
`docs/architecture/03-frontend-and-types.md` の「tzroutine のランタイム（TZ01）」:
「到着済みおよびタイムアウト競合エッジは `pd->ready[dir]` へ保持」 -/

inductive Phase | ready | empty | asleep | done deriving DecidableEq

structure S where
  queue : Nat := 0            -- 届いて、まだ読まれていないバイト数
  event : Bool := false       -- まだ処理されていない通知。`EV_CLEAR` なので、届いた量によらず 1 つ
  flag : Bool := false        -- `pd->ready[0]`
  waiter : Option Nat := none -- `pd->waiter[0]`
  taker : Option Nat := none  -- 直した規則で足す `pd->taker[0]`: 最後の通知を受け取った tzroutine
  phase : Nat → Phase := fun _ => .ready

inductive Step
  | write (n : Nat) -- 相手が n バイトを 1 回で書く
  | deliver         -- netpoller が通知を処理する: `tzr_pd_ready`（5486-5498 行）
  | go (i : Nat)    -- tzroutine i が 1 歩進む

def S.set (s : S) (i : Nat) (p : Phase) : S := { s with phase := fun j => if j = i then p else s.phase j }

/-- `fixed` は、直した規則かどうか。 -/
def step (fixed : Bool) (s : S) : Step → S
  | .write n => if n = 0 then s else { s with queue := s.queue + n, event := true }
  | .deliver =>
    if s.event = false then s else
    match s.waiter with
    | some i => { s with event := false, waiter := none, taker := some i }.set i .ready
    | none => { s with event := false, flag := true }
  | .go i =>
    match s.phase i with
    | .ready => -- `recv` を呼ぶ。1 バイトを読んで終わるか、`EAGAIN` が返る
      if s.queue = 0 then s.set i .empty else { s with queue := s.queue - 1 }.set i .done
    | .empty => -- `tzr_netpoll_wait_ctx`（6312-6337 行）。`pd->lock` の中なので 1 歩
      if s.waiter ≠ none then (if s.queue = 0 then s else s.set i .ready) -- 2 つ目の待ちは、`net.c` の `poll` で待つ
      else if s.flag ∨ (fixed ∧ s.taker ≠ some i ∧ s.queue ≠ 0) then { s with flag := false, taker := some i }.set i .ready
      else { s with waiter := some i }.set i .asleep
    | .asleep => s
    | .done => s.set i .ready -- 次の `Net.read`

def after (fixed : Bool) (steps : List Step) : S := steps.foldl (step fixed) {}

/-- 1 と 2 が `EAGAIN` を受け取り、1 だけが待つ。2 バイトが届いて 1 が起こされ、その後で 2 が待つ。 -/
def trace : List Step := [.go 1, .go 2, .go 1, .write 2, .deliver, .go 2, .go 1]

/-- 今の規則。2 は眠り、1 バイトが残っているのに、処理を待つ通知はない。起こすものは何もない。 -/
theorem now_sleeps : let s := after false trace; s.phase 2 = .asleep ∧ s.queue = 1 ∧ s.event = false := by decide

/-- 直した規則。tzroutine の数と操作の順によらず、眠っている tzroutine には、読むものがないか、起こす通知が残っている。 -/
theorem fixed_right (steps : List Step) (i : Nat) : let s := after true steps
    s.phase i = .asleep → s.waiter = some i ∧ (s.queue = 0 ∨ s.event = true) := by
  let Inv (s : S) := (∀ i, s.phase i = .asleep → s.waiter = some i) ∧
    (s.waiter ≠ none → s.queue = 0 ∨ s.event = true) ∧
    (∀ i, s.phase i = .empty → s.taker = some i → s.queue = 0 ∨ s.event = true ∨ s.flag = true)
  have keep : ∀ (l : List Step) (s : S), Inv s → Inv (l.foldl (step true) s) := by
    intro l
    induction l with
    | nil => exact fun _ h => h
    | cons a l ih => intro s h; exact ih _ (by cases a <;> grind [step, S.set])
  have h := keep steps {} (by simp [Inv])
  exact fun sleeping => ⟨h.1 i sleeping, h.2.1 (by simp [h.1 i sleeping])⟩
```
