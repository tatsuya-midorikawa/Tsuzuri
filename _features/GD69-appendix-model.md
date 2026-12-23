# GD69 付録: 「コールバックの結果は借用を持たない」の事実の、分岐・ループ・参照を通した代入・途中の `return`・パイプのモデル

前半は、コールバックになる関数値の変数 `f` が 1 つの小さい言語で、実行と、今の検査の規則 `now`、直した規則 `fixed` を並べて定義します。`now` は、GD69 の A と B のプログラムを受理して、ロック中の値の借用を持ち出します（`now_joined`・`now_stored`）。合流だけを論理積に直しても、ループの検査が事実の変化を見なければ足りません（`join_alone_is_not_enough`）。`fixed` が受理したプログラムは、どの実行でも借用を持ち出しません（`repaired`）。
後半は、C の途中の `return`（`now_early` と `both`）と、D のパイプ（`now_piped` と `piped`）です。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! コールバックになる関数値の変数 `f` が 1 つのプログラム。`true` は、呼び出した結果が引数の借用を持たない関数（`zero`）、
`false` はそうでない関数（`first`）。行番号は HEAD `53d32133` のもの。 -/

inductive Code
  | nop
  | assign (v : Bool)        -- `f = zero` か `f = first`
  | store (v : Bool)         -- `let r = ref mut f` と `deref r = zero`（か `first`）
  | lock                     -- `Mutex.with_lock (ref m) f`
  | seq (a b : Code)
  | branch (a b : Code)      -- `if c then a else b`
  | loop (a : Code)          -- `for`・`while`。本体を 0 回以上実行する

/-- 実行。`Run c f g leak` は、`f` から始まる実行の 1 つが `g` で終わること。`leak` は、途中の `lock` の結果がロック中の値の
借用を持ち出したか。仕様は「借用を持たない結果だと証明できなければ `E1013`」（`docs/language/05-control-and-expressions.md` の
「Atomic / Mutex」）なので、受理されたプログラムに `leak = true` の実行があってはならない。 -/
inductive Run : Code → Bool → Bool → Bool → Prop
  | nop : Run .nop f f false
  | assign : Run (.assign v) f v false
  | store : Run (.store v) f v false
  | lock : Run .lock f f (!f)
  | seq : Run a f g l → Run b g h m → Run (.seq a b) f h (l || m)
  | left : Run a f g l → Run (.branch a b) f g l
  | right : Run b f g l → Run (.branch a b) f g l
  | stop : Run (.loop a) f f false
  | again : Run a f g l → Run (.loop a) g h m → Run (.loop a) f h (l || m)

/-- 検査の規則。事実は `Value::closed_result`（`f` の結果は借用を持たない）。 -/
structure Rule where
  join : (kept other : Bool) → Bool   -- 合流。`Checker::merge`、src/ownership/checker_body.rs:11928-11935
  store : (old new : Bool) → Bool     -- 参照を通した代入。`E::Assign`、src/ownership/checker_body.rs:11094-11096
  loops : Bool                        -- ループの検査が、事実の変化を見るか。`LoopSummary`、src/ownership_control.rs:300-320

/-- 今の規則。合流は残る側の状態の事実を使う。参照を通した代入は、代入する値が借用を持たなければ何もしない。 -/
def now : Rule := ⟨fun kept _ => kept, fun old _ => old, false⟩
/-- 直した規則。合流は論理積を取る。`ref mut` で借用した変数の事実は消す。ループは、事実が変われば検査し直す。 -/
def fixed : Rule := ⟨(· && ·), fun _ _ => false, true⟩

/-- `none` は `E1013`。`some k` は受理で、`k` は `c` の後ろの事実。 -/
def check (r : Rule) : Code → Bool → Option Bool
  | .nop, k => some k
  | .assign v, _ => some v
  | .store v, k => some (r.store k v)
  | .lock, k => if k then some k else none               -- src/ownership/checker_body.rs:10074
  | .seq a b, k => (check r a k).bind (check r b)
  | .branch a b, k => (check r a k).bind fun x =>        -- `else` の状態に `then` の状態を混ぜる（11100-11125）
      (check r b k).bind fun y => some (r.join y x)
  | .loop a, k => (check r a k).bind fun x =>            -- `check_loop`、src/ownership_control.rs:901-987
      if r.loops && r.join k x != k then (check r a (r.join k x)).map fun _ => r.join k x else some k

def Bad (r : Rule) (c : Code) : Prop := (∃ k, check r c true = some k) ∧ ∃ g, Run c true g true

/-- `let mut f = zero`、`if n > 0 then f = first`、`Mutex.with_lock (ref m) f`。 -/
theorem now_joined : Bad now (.seq (.branch (.assign false) .nop) .lock) :=
  ⟨⟨true, rfl⟩, _, .seq (.left .assign) .lock⟩
/-- `let r = ref mut f` と `deref r = first` の後の `Mutex.with_lock (ref m) f`。 -/
theorem now_stored : Bad now (.seq (.store false) .lock) := ⟨⟨true, rfl⟩, _, .seq .store .lock⟩

/-- 合流だけを論理積にしても、ループの本体を検査し直さなければ、2 回目の `lock` と、ループの後の `lock` が残る。 -/
theorem join_alone_is_not_enough : let r : Rule := { fixed with loops := false }
    Bad r (.loop (.seq .lock (.assign false))) ∧ Bad r (.seq (.loop (.assign false)) .lock) :=
  ⟨⟨⟨true, rfl⟩, _, .again (.seq .lock .assign) (.again (.seq .lock .assign) .stop)⟩,
   ⟨true, rfl⟩, _, .seq (.again .assign .stop) .lock⟩

/-- 直した規則が受理したどのプログラムの、どの実行も、借用を持ち出さない（`repaired`）。 -/
theorem sound (h : Run c f g l) : ∀ {k k'}, check fixed c k = some k' → (k = true → f = true) →
    l = false ∧ (k' = true → g = true) := by
  induction h with
  | seq _ _ iha ihb =>
    intro k k' hc hk
    obtain ⟨x, hx, hy⟩ := Option.bind_eq_some_iff.mp hc
    have ha := iha hx hk
    have hb := ihb hy ha.2
    exact ⟨by simp [ha.1, hb.1], hb.2⟩
  | left _ ih | right _ ih =>
    intro k k' hc hk
    obtain ⟨x, hx, hc⟩ := Option.bind_eq_some_iff.mp hc
    obtain ⟨y, hy, hc⟩ := Option.bind_eq_some_iff.mp hc
    first | have ha := ih hx hk | have ha := ih hy hk
    exact ⟨ha.1, fun h => ha.2 (by simp_all [fixed])⟩
  | @again a _ _ _ _ _ _ _ iha ihl =>
    intro k k' hc hk
    obtain ⟨x, hx, hr⟩ := Option.bind_eq_some_iff.mp hc
    have ha := iha hx hk
    have next : check fixed (.loop a) k' = some k' ∧ (k' = true → x = true) := by  -- 次の回も `k'` から始まる
      cases k <;> cases x <;> simp_all [check, fixed] <;> grind
    have hb := ihl next.1 (fun h => ha.2 (next.2 h))
    exact ⟨by simp [ha.1, hb.1], hb.2⟩
  | stop =>
    intro k k' hc hk
    obtain ⟨x, hx, hc⟩ := Option.bind_eq_some_iff.mp hc
    cases k <;> cases x <;> simp_all [fixed] <;> grind
  | _ => intro k k' hc hk; cases k <;> simp_all [check, fixed]

theorem repaired (c : Code) : ¬ Bad fixed c := by
  rintro ⟨⟨k, hk⟩, g, h⟩; exact absurd (sound h hk (by simp)).1 (by simp)

/-! ### C. コールバックの本体の途中の `return` -/

inductive Body
  | value (v : Bool)                 -- 最後の式。`\() -> 0`（true）か `\() -> deref x`（false）
  | leave (v : Bool) (rest : Body)   -- `if c then return …` と、残りの本体
  | fork (a b : Body)                -- `if c then a else b`

/-- 呼び出しが返しうる値のすべて。「即座に値を返却する語彙的早期リターン `return <expr>`」（「早期リターン（`return`）」） -/
def results : Body → List Bool
  | .value v => [v]
  | .leave v rest => v :: results rest
  | .fork a b => results a ++ results b

/-- `closed`（src/ownership.rs:1772-1843）。ブロックは、最後の式だけを見る。 -/
def tail : Body → Bool
  | .value v => v
  | .leave _ rest => tail rest
  | .fork a b => tail a && tail b
/-- `all_early_returns_closed`（src/ownership.rs:1844-1872）。 -/
def returns : Body → Bool
  | .value _ => true
  | .leave v rest => v && returns rest
  | .fork a b => returns a && returns b

/-- `callback_returns_closed`（src/ownership/checker_body.rs:25-76）は `tail` だけを使うので、`early` を受理する。 -/
theorem now_early : tail (.leave false (.value true)) = true ∧ false ∈ results (.leave false (.value true)) := by decide
/-- 2 つとも使えば（`closed_returns`、src/ownership.rs:1874-1891）、返しうる値はどれも借用を持たない。 -/
theorem both (b : Body) (h : (tail b && returns b) = true) : ∀ v ∈ results b, v = true := by
  induction b <;> grind [tail, returns, results]

/-! ### D. パイプで作ったコールバック -/

inductive Fn
  | named (v : Bool)                 -- `zero` か `first`
  | call (g : Option Bool) (x : Fn)  -- `g x`。`g` は、引数をそのまま返す関数（`none`）か、いつも同じ関数を返す関数
  | pipe (x : Fn) (g : Option Bool)  -- `x |> g`

/-- 値になる関数。「関数 `f` に対して単一の引数として `a` を適用します」（「式と評価順序」） -/
def value : Fn → Bool
  | .named v => v
  | .call g x | .pipe x g => g.getD (value x)

/-- コンパイラの事実。`repaired` は、パイプを呼び出しと同じに扱うか。 -/
def fact (repaired : Bool) : Fn → Bool
  | .named v => v
  | .call _ _ => false               -- src/ownership/checker_body.rs:10415。`g` の結果が関数なら、証明しない
  | .pipe x _ => if repaired then false else fact repaired x  -- src/ownership/checker_body.rs:11586 の `result = value`

/-- `zero |> other`。`other` はいつも `first` を返す。 -/
theorem now_piped : fact false (.pipe (.named true) (some false)) = true ∧ value (.pipe (.named true) (some false)) = false := by
  decide
theorem piped (e : Fn) (h : fact true e = true) : value e = true := by
  cases e <;> simp_all [fact, value]
```
