# GD28 付録: ホストのメソッドから呼ばれたコールバックが OS スレッドを手放すときのモデル

1 つの tzroutine が 2 本の OS スレッドの上で走るとします。ホストのメソッドには、メッセージ（`send`）か、オブジェクトの解放（`drop`）で入ります。
`bad` は、GD28 の 3 つの結果（pop 済みの pool の pop、解放済みのオブジェクトの使用、ホストの frame が別の OS スレッドで続くこと）のどれかが起きたことを表します。
今の規則 `now` では、`drop` から入ると 3 つとも起きます。直した規則 `fixed` では、どの長さのどの列でも起きません（`fixed_safe`）。今の規則でも、`drop` がなければ起きません（`messages_safe`）。
仕様の文は、`docs/language/04-computation-and-concurrency.md` の「ホストの frame を持つ OS スレッドに固定されて走ります」です。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 1 つの tzroutine と 2 本の OS スレッド。ホストのメソッドが、Tsuzuri のコールバックを呼ぶ。
行番号は HEAD `53d32133` のもの。 -/

/-- `now` は今の `tsuzuri_tz_callback_enter`（`src/runtime/tzroutine.c:2876`-）、`fixed` は直した規則。 -/
inductive Rule | now | fixed deriving DecidableEq

inductive Ev
  | send                       -- メッセージ。`with_blocking_externs`（`src/llvm.rs:3440`-）が囲むので、深さは 1
  | drop                       -- `objc_release` か `_Block_release`。囲まれないので、深さは 0 のまま
  | push | pop                 -- ホストの `@autoreleasepool { … }` の始めと終わり
  | temp | use                 -- ホストが、オブジェクトを autorelease する。後でそれを使う
  | enter | exit               -- コールバックの入口と出口
  | giveBack (other : Bool)    -- Tsuzuri のコードの待機・yield・プリエンプション。続きは `other` のスレッド
  | leave                      -- ホストのメソッドが返る
  deriving DecidableEq

structure St where
  thread : Bool := false           -- tzroutine が今いる OS スレッド
  depth : Nat := 0                 -- `m->syscall_depth`
  locked : Bool := false           -- `tzr_lockm` で OS スレッドに固定されているか
  callback : Option Int := none    -- コールバックの中なら、入口が返した値
  host : Option Bool := none       -- ホストの frame があるなら、それを作った OS スレッド
  pool : Option Bool := none       -- ホストの pool。`some false` は、もう pop されている
  temp : Option Bool := none       -- ホストが autorelease したオブジェクト。`some false` は、もう解放されている
  bad : Bool := false

/-- 1 つの出来事。その状態で起きないものは `none`。 -/
def step (r : Rule) (s : St) : Ev → Option St
  | .send => if s.host = none then some { s with host := some s.thread, depth := 1 } else none
  | .drop => if s.host = none then some { s with host := some s.thread, depth := 0 } else none
  | .push => if s.host ≠ none ∧ s.callback = none ∧ s.pool = none then some { s with pool := some true } else none
  | .pop => if s.callback = none ∧ s.pool ≠ none then
      some { s with pool := none, bad := s.bad || s.pool == some false } else none
  | .temp => if s.host ≠ none ∧ s.callback = none ∧ s.pool = none then some { s with temp := some true } else none
  | .use => if s.callback = none ∧ s.temp ≠ none then
      some { s with bad := s.bad || s.temp == some false } else none
  | .enter => if s.host ≠ none ∧ s.callback = none then
      if s.depth ≠ 0 then some { s with callback := some s.depth, depth := 0, locked := true }
      else if r = .now then some { s with callback := some 0 }      -- `return 0;`
      else some { s with callback := some (-1), locked := true }    -- 直した規則: 固定だけして、-1 を返す
    else none
  | .exit => match s.callback with
    | none => none
    | some d => some { s with callback := none, depth := d.toNat, locked := false }
  | .giveBack other => if s.host ≠ none ∧ s.callback = none then none
      else if s.locked then some s                                  -- 自分のスタックの上で待つ
      -- `tzr_execute`（`src/runtime/tzroutine.c:1531`-1579）に戻る。区間の pool が、その上の pool ごと pop される
      else some { s with thread := other, pool := s.pool.map fun _ => false, temp := s.temp.map fun _ => false }
  | .leave => match s.host with
    | none => none
    | some t => if s.callback = none ∧ s.pool = none then
        some { s with host := none, depth := 0, temp := none, bad := s.bad || t != s.thread } else none

def run (r : Rule) : St → List Ev → Option St
  | s, [] => some s
  | s, e :: es => (step r s e).bind (run r · es)

def violates (r : Rule) (es : List Ev) : Bool := (run r {} es).any (·.bad)

/-! ### 今の規則の反例（「現状」の 3 つの結果） -/

/-- `-dealloc` の `@autoreleasepool` が、先に pop されている（`Invalid or prematurely-freed autorelease pool`）。 -/
theorem pool_aborts : violates .now [.drop, .push, .enter, .giveBack false, .exit, .pop] = true := by decide
/-- `-dealloc` が autorelease したオブジェクトを、解放の後に使う（`probe: freed`）。 -/
theorem temp_dangles : violates .now [.drop, .temp, .enter, .giveBack false, .exit, .use] = true := by decide
/-- `-dealloc` の残りが、別の OS スレッドで走る。 -/
theorem host_moves : violates .now [.drop, .enter, .giveBack true, .exit, .leave] = true := by decide

/-! ### 直した規則では、どの長さのどの列でも起きない。今の規則でも、`drop` がなければ起きない -/

structure Good (r : Rule) (s : St) : Prop where
  good : s.bad = false
  same : ∀ t, s.host = some t → t = s.thread
  pool : s.pool ≠ some false
  temp : s.temp ≠ some false
  idle : s.host = none → s.pool = none ∧ s.temp = none ∧ s.callback = none
  lock : s.callback ≠ none → s.locked = true
  call : r = .now → s.host ≠ none → s.callback = none → s.depth ≠ 0
  back : r = .now → ∀ d, s.callback = some d → d.toNat ≠ 0

theorem step_good {r s e s'} (h : Good r s) (allowed : r = .fixed ∨ e ≠ .drop) (hs : step r s e = some s') :
    Good r s' := by
  have ⟨g, sm, p, t, i, l, c, b⟩ := h
  cases e <;> simp only [step] at hs <;> (repeat' split at hs) <;> cases hs <;> first
    | exact h
    | (constructor <;> simp_all <;> grind)

theorem safe {r : Rule} (es : List Ev) (allowed : r = .fixed ∨ .drop ∉ es) : violates r es = false := by
  have : ∀ es s, Good r s → (r = .fixed ∨ .drop ∉ es) → ∀ s', run r s es = some s' → Good r s' := by
    intro es
    induction es with
    | nil => intro s h _ s' hs; simp [run] at hs; exact hs ▸ h
    | cons e es ih =>
      intro s h a s' hs
      simp only [run, Option.bind_eq_some_iff] at hs
      obtain ⟨m, hm, hs⟩ := hs
      exact ih m (step_good h (by grind) hm) (by grind) s' hs
  have start : Good r {} := by constructor <;> simp
  unfold violates
  cases hr : run r {} es with
  | none => rfl
  | some s' => simpa using (this es {} start allowed s' hr).good

theorem fixed_safe (es : List Ev) : violates .fixed es = false := safe es (.inl rfl)
theorem messages_safe (es : List Ev) (h : .drop ∉ es) : violates .now es = false := safe es (.inr h)

/-- 直した規則の `drop` と、今の規則のメッセージは、上の反例と同じ列を最後まで進む（空の主張ではない）。 -/
theorem both_run : ([(Rule.fixed, Ev.drop), (Rule.now, Ev.send)].all fun p => (run p.1 {}
    [p.2, .temp, .push, .enter, .giveBack true, .exit, .pop, .use, .leave]).isSome) = true := by decide
```
