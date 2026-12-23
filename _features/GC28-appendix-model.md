# GC28 付録: 待っている読み手が書き込みを何回見送るかを調べるモデル

[GC28.md](GC28-rwmutex-readers-starve-under-continuous-writers.md) の `RwMutex` の手順を、1 人の読み手 `me` から見て写したモデルです。眠っているほかの読み手は `me` と同じように動くので、省きました。
照らし合わせる仕様は、`docs/language/05-control-and-expressions.md` の「同期の型（TZ06）」の「Go の `sync` と `x/sync/semaphore` に当たる型です。」と、`RwMutex<T>` を Go の `sync.RWMutex` に対応させる表の行です。
今の規則（`fixed = false`）では、`me` は起こされるたびに断られ、書き込みを何回でも見送ります。書き手が 2 人のとき（`now_reader_waits_forever`）だけでなく、1 人のとき（`now_one_writer_is_enough`）も同じです（A）。待つのをやめた書き手が誰も起こさないので、ロックが空いても `me` が眠り続けることもあります（B。`now_doomed_writer_leaves_reader_asleep`）。
直した規則（`fixed = true`）では、書き込みの終わりに起こされて断られ、その後 1 ms たってから、眠っている間に見送る書き込みは多くても 1 回で、起こされないまま残る読み手も書き手もいません（`fixed_good`）。起こされてからもう一度試すまでの間に終わる書き込みは、この回数に入りません。
書き手が待つ間に読み手が増えるのは、書き込みの終わりと、1 ms たった `me` が入るときだけです（`fixed_only_late_passes_a_waiting_writer`）。来てからまだ書き込みが終わっていない読み手は、何 ms たっても待つ書き手を抜かず（`fixed_new_reader_waits_for_a_write`）、書き手が 2 人待つ間に来た読み手は、1 人目の書き手の後には入りません（`fixed_after_both_writers`）。
書き手が出るとき、ビットを下ろしてから起こすまでの間に別の動作が入る順は、モデルにありません。その順は、「進め方」の負荷試験で調べました。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 1 人の読み手 `me` から見た `RwMutex`。元は `src/runtime/tzroutine.c:4221-4272`（HEAD `53d32133`）。
    1 つの手順が、語の 1 回の変更か 1 回の待ちに当たる。`fixed = false` は今の規則、`fixed = true` は「進め方」1〜3 の規則。
    書き手が出るときの「ビットを下ろす」と「起こす」は、1 つの手順にまとめた。 -/

inductive Me | out | awake | asleep | inside
deriving DecidableEq

structure State where
  readers : Nat := 0       -- 語: 中にいる読み手（`me` を含む）
  waiting : Nat := 0       -- 語: 待つ書き手（起こされて、まだ取っていない書き手を含む）
  writing : Bool := false  -- 語: 書き手が中にいる
  asleep : Nat := 0        -- 待つ書き手のうち、眠っている数
  me : Me := .out
  missed : Bool := false   -- `me` は、書き込みの終わりに起こされて、まだ入れていない
  since : Bool := false    -- その後で断られて、時刻を覚えた
  old : Bool := false      -- 1 ms たった。直した規則では、覚えた時刻から数える
  late : Bool := false     -- 語: 1 ms たった `me` が眠っている（bit 32。直した規則だけが見る）
  passed : Nat := 0        -- 1 ms たった後、`me` が眠っている間に終わった書き込みの数
deriving DecidableEq

inductive Act
  | ask                    -- `me` が `read_lock` を試す（1 回目か、起こされた後）
  | leave                  -- `me` が出る
  | clock                  -- 1 ms たつ
  | otherReads | otherLeaves
  | newWriter              -- 新しい書き手が `write_lock` を試す
  | wokenWriter            -- 起こされた書き手がもう一度試す
  | writeEnds              -- 書き手が出る
  | doom                   -- 眠っている書き手が、デッドロックの検出で待つのをやめる

/-- `tzr_addr_wake(word, -1)`: 眠っている全員を起こす -/
def wakeAll (s : State) : State :=
  { s with asleep := 0, late := false, me := if s.me = .asleep then .awake else s.me }

/-- 読み手が 1 人出る。最後の 1 人で、待つ書き手がいれば全員を起こす（4236。直した規則でも同じ） -/
def readerLeaves (s : State) : State :=
  let s := { s with readers := s.readers - 1 }
  if s.readers = 0 ∧ s.waiting > 0 then wakeAll s else s

/-- 今の規則は全員を起こす。直した規則は、`late` の読み手が眠っていれば、次の書き手より先に中に数える -/
def writerLeaves (fixed : Bool) (s : State) : State :=
  let s : State := { s with writing := false, passed := s.passed + (if s.me = .asleep ∧ s.old then 1 else 0) }
  if fixed ∧ s.late then { s with me := .inside, late := false, readers := s.readers + 1 }
  else wakeAll { s with missed := s.missed || s.me == .asleep }

def step (fixed : Bool) (s : State) : Act → Option State
  | .ask =>
    if s.me = .inside ∨ s.me = .asleep then none
    else
      let s := if s.me = .awake then s else { s with missed := false, since := false, old := false, passed := 0 }
      if s.writing = false ∧ (s.waiting = 0 ∨ fixed ∧ s.old) then                                        -- 4226
        some { s with me := .inside, readers := s.readers + 1 }
      else some { s with me := .asleep, since := s.missed, late := s.old }                               -- 4230
  | .leave => if s.me = .inside then some (readerLeaves { s with me := .out }) else none
  | .clock => if s.me = .asleep ∨ s.me = .awake then some { s with old := s.old || !fixed || s.since } else none
  | .otherReads => if s.writing = false ∧ s.waiting = 0 then some { s with readers := s.readers + 1 } else none
  | .otherLeaves =>
    if s.readers > (if s.me = .inside then 1 else 0) then some (readerLeaves s) else none
  | .newWriter =>
    if s.writing = false ∧ s.readers = 0 then some { s with writing := true }
    else some { s with waiting := s.waiting + 1, asleep := s.asleep + 1 }                                -- 4253-4258
  | .wokenWriter =>
    if s.asleep ≥ s.waiting then none
    else if s.writing = false ∧ s.readers = 0 then some { s with writing := true, waiting := s.waiting - 1 }
    else some { s with asleep := s.asleep + 1 }
  | .writeEnds => if s.writing then some (writerLeaves fixed s) else none                                -- 4268-4272
  | .doom =>
    if s.asleep = 0 then none
    else
      let t := { s with waiting := s.waiting - 1, asleep := s.asleep - 1 }                               -- 4260
      some (if fixed ∧ t.writing = false ∧ t.waiting = 0 then wakeAll t else t)

def run (fixed : Bool) : State → List Act → Option State
  | s, [] => some s
  | s, a :: rest => (step fixed s a).bind (run fixed · rest)

/-- 書き手が中にいて、`w` 人の書き手と `me` が眠って待つ状態。`me` は、1 ms たった後に `n` 回の書き込みを見送った -/
def busy (w n : Nat) : State :=
  { writing := true, waiting := w, asleep := w, me := .asleep, missed := true, since := true, old := true, late := true, passed := n }

/-- 反例 1（今の規則、書き手は 1 人）: 出た書き手が、起こされた `me` より先に取り直すと、`me` は何回でも見送る。
    `busy 0 1` には、空いているロックから届く -/
theorem now_one_writer_is_enough :
    run false {} [.newWriter, .ask, .clock, .writeEnds, .newWriter, .ask] = some (busy 0 1) ∧
    ∀ n, run false (busy 0 n) [.writeEnds, .newWriter, .ask] = some (busy 0 (n + 1)) :=
  ⟨by decide, fun _ => rfl⟩

/-- 反例 1（今の規則、書き手は 2 人）: `me` が先に走っても、もう 1 人の書き手が待っているので断られ、何回でも見送る -/
theorem now_reader_waits_forever :
    run false {} [.newWriter, .newWriter, .ask, .clock, .writeEnds, .ask, .wokenWriter, .newWriter] = some (busy 1 1) ∧
    ∀ n, run false (busy 1 n) [.writeEnds, .ask, .wokenWriter, .newWriter] = some (busy 1 (n + 1)) :=
  ⟨by decide, fun _ => rfl⟩

/-- 反例 2（今の規則）: 待つのをやめた書き手が誰も起こさないので、空いているロックの前で `me` が眠り続ける -/
theorem now_doomed_writer_leaves_reader_asleep :
    run false {} [.otherReads, .newWriter, .ask, .doom, .otherLeaves] = some { me := .asleep } := by decide

/-- 直した規則で、どの手順の後も成り立つ条件。眠っている読み手には、これから終わる書き込みがある（`reader`）。
    眠っている書き手には、中にいる誰かか、起こされた書き手がいる（`writer`）。見送る書き込みは 1 回までである（`bound`） -/
structure Good (s : State) : Prop where
  exclusive : s.writing = true → s.readers = 0
  counted : s.asleep ≤ s.waiting
  inside : s.me = .inside → s.readers > 0
  reader : s.me = .asleep → s.writing = true ∨ s.waiting > 0
  writer : s.asleep > 0 → s.writing = true ∨ s.readers > 0 ∨ s.asleep < s.waiting
  late : s.late = true → s.me = .asleep ∧ s.writing = true
  timed : (s.old = true → s.since = true) ∧ (s.since = true → s.missed = true)
  young : s.me = .asleep ∨ s.me = .awake → s.old = false ∨ s.missed = false → s.passed = 0
  first : s.me = .asleep → s.late = false → s.passed = 0
  bound : s.me = .asleep ∨ s.me = .awake → s.passed ≤ 1

theorem good_step (s t : State) (a : Act) (h : Good s) (e : step true s a = some t) : Good t := by
  obtain ⟨h1, h2, h3, h4, h5, h6, h7, h8, h9, h10⟩ := h
  cases a <;> simp only [step, readerLeaves, writerLeaves, wakeAll] at e <;> constructor <;> grind

/-- 直した規則: 空いているロックから始めた、どんな長さと順の手順の後も `Good` が成り立つ -/
theorem fixed_good (acts : List Act) : ∀ s t, Good s → run true s acts = some t → Good t := by
  induction acts with
  | nil => intro s t h e; simp [run] at e; exact e ▸ h
  | cons a rest ih =>
    intro s t h e
    cases r : step true s a with
    | none => simp [run, r] at e
    | some u => simp [run, r] at e; exact ih u t (good_step s u a h r) e

example : Good {} := by constructor <;> simp

/-- 直した規則: 書き手が待つ間に読み手が増えるのは、書き込みの終わりと、1 ms たった `me` が入るときだけである -/
theorem fixed_only_late_passes_a_waiting_writer (s t : State) (a : Act) (h : s.waiting > 0) (ha : a ≠ .writeEnds)
    (hold : ¬ (a = .ask ∧ s.me = .awake ∧ s.old = true)) (e : step true s a = some t) : t.readers ≤ s.readers := by
  cases a <;> simp only [step, readerLeaves, wakeAll] at e <;> grind

/-- 直した規則: 来てから書き込みがまだ終わっていない `me` は、何 ms たっても、待つ書き手を抜かない（書き手も待ち続けない） -/
theorem fixed_new_reader_waits_for_a_write (s t : State) (a : Act) (h : s.waiting > 0) (hm : s.me = .asleep ∨ s.me = .awake)
    (hn : s.missed = false ∧ s.since = false ∧ s.old = false) (ha : a ≠ .writeEnds) (e : step true s a = some t) :
    (t.me = .asleep ∨ t.me = .awake) ∧ t.missed = false ∧ t.since = false ∧ t.old = false := by
  cases a <;> simp only [step, readerLeaves, wakeAll] at e <;> grind

/-- 直した規則: 書き手が 2 人待つ間に来た読み手は、最後の読み手が出るまでに 1 ms たっていても、1 人目の書き手の後には入らない -/
theorem fixed_after_both_writers :
    (run true {} [.otherReads, .newWriter, .newWriter, .ask, .clock, .otherLeaves, .ask, .wokenWriter, .clock, .writeEnds,
      .ask]).map (·.me) = some .asleep := by decide
```
