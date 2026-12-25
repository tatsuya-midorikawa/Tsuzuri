# GB05 付録: 利用者の `Drop` を変換しない `prove` が、破棄でトラップする関数を証明するモデル

引数が 1 つ、`Drop` を持つ型 `Meter` が 1 つの小さい言語で、実行と、`src/prove_smt.rs` の変換を並べて定義します。関数は、作った `Meter` の 1 つを結果に返せます。
今の規則 `now` は、GB05 の `charge`・`callee`・`branch` に当たる 3 つのコードを `proved` にしますが、どれも `n = 500` でトラップします（`now_false_proof`）。
直した規則 `fixed` は、作った値が結果にならないときの `Drop.drop` を、値を作った条件（`path`）で 1 回だけ変換します。値がどこでムーブされ、どのスコープで破棄されるかは、変換では使いません。それでも、型検査を通るすべてのコードと、すべての `@requires` で、答えが実行と両方の向きで一致します（`exact`）。
「進め方」1 の番号に当たるのは、結果の値を持つ変数（`gives`）です。値を別の変数へ束縛し直す形、組、レコードのフィールド、`match` はモデルにありません。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 引数 `n` を 1 つ取り、`Meter { used }` を作る・読む・渡す・返す関数。行番号は HEAD `53d32133` のもの。 -/

/-- 整数の式。`Meter` の変数は、内側のスコープから 0, 1, … と数える。 -/
inductive Term
  | lit (k : Int) | arg
  | used (x : Nat)                     -- `m.used`

inductive Code
  | skip
  | div (e : Term)                     -- `100 / e`
  | make (e : Term) (rest : Code)      -- `let m = Meter { used: e }` と、`m` のスコープの残り
  | eat (x : Nat)                      -- `own Meter` の引数へ渡す。値は、呼び出し先の終わりで破棄される
  | give (x : Nat)                     -- 変数の値を、関数の結果にする
  | seq (a b : Code)
  | branch (e : Term) (a b : Code)     -- `if e > 0 then a else b`

def Term.eval (value : Nat → Int) (n : Int) : Term → Int
  | .lit k => k
  | .arg => n
  | .used x => value x

/-- 新しい変数 0 を足す。 -/
def push (a : α) (f : Nat → α) : Nat → α
  | 0 => a
  | i + 1 => f i

/-- `instance Drop<Meter> { fn drop m = assert (m.used <= 100) }` がトラップする値。 -/
def fails (used : Int) : Bool := !decide (used ≤ 100)

/-- 型検査。ムーブした変数は使えず、`give` は最後の式にだけ書ける。結果は、どの経路でもまだ所有している変数。 -/
def check : Code → (owned : Nat → Bool) → (last : Bool) → Option (Nat → Bool)
  | .skip, s, _ | .div _, s, _ => some s
  | .make _ c, s, last => (check c (push true s) last).map fun s i => s (i + 1)
  | .eat x, s, _ => if s x then some fun i => s i && i != x else none
  | .give x, s, last => if last && s x then some fun i => s i && i != x else none
  | .seq a b, s, last => (check a s false).bind fun s => check b s last
  | .branch _ a b, s, last => (check a s last).bind fun p => (check b s last).map fun q i => p i && q i

/-! ### 実行（`docs/language/03-types-and-memory.md` の「利用者定義の解放（Drop）」）
「すでに他所へ move 済みの領域に対して `drop` が呼ばれることはありません」
「`drop` メソッドの内部でトラップが発生した場合は通常の言語トラップとして処理され」 -/
/-- 変数 0 のスコープの終わり。まだ所有している値 `m` を破棄する。 -/
def scopeEnd (m : Int) : Option (Nat → Bool) → Option (Nat → Bool)
  | none => none
  | some o => if o 0 && fails m then none else some fun i => o (i + 1)

/-- `value` は変数の値、`owned` は変数がまだ値を所有しているか。結果は最後の `owned` で、`none` はトラップ。 -/
def run (n : Int) : Code → (value : Nat → Int) → (owned : Nat → Bool) → Option (Nat → Bool)
  | .skip, _, o => some o
  | .div e, v, o => if e.eval v n = 0 then none else some o
  | .make e c, v, o => scopeEnd (e.eval v n) (run n c (push (e.eval v n) v) (push true o))
  | .eat x, v, o => if o x && fails (v x) then none else some fun i => o i && i != x
  | .give x, _, o => some fun i => o i && i != x
  | .seq a b, v, o => (run n a v o).bind (run n b v)
  | .branch e a b, v, o => if e.eval v n > 0 then run n a v o else run n b v o

/-! ### 変換（`src/prove_smt.rs` の `Translator`）。SMT の項は、引数が `n` のときの値で表す -/
inductive Rule | now | fixed deriving DecidableEq

/-- 変数 0 のスコープの外から見た、値を持つ変数。 -/
def outer : Option Nat → Option Nat
  | some (i + 1) => some i
  | _ => none

/-- 直した規則で足す、結果の値を持つ変数。`if` は、番号を選ぶ `ite` の項に当たる。 -/
def gives (n : Int) : Code → (value : Nat → Int) → Option Nat
  | .give x, _ => some x
  | .make e c, v => outer (gives n c (push (e.eval v n) v))
  | .seq _ b, v => gives n b v
  | .branch e a b, v => if e.eval v n > 0 then gives n a v else gives n b v
  | _, _ => none

/-- `obligation`（169-179 行）が集める条件のどれかが成り立つか。`path` は、その式が評価される条件。 -/
def traps (r : Rule) (n : Int) : Code → (value : Nat → Int) → (path : Bool) → Bool
  | .skip, _, _ | .give _, _, _ => false
  | .div e, v, path => path && e.eval v n == 0                        -- 696-711 行
  | .make e c, v, path =>                                             -- 493-508 行（`K::Record`）
    let v' := push (e.eval v n) v
    traps r n c v' path ||                                            -- 398-404 行（`K::Block`）
      r == .fixed && path && gives n c v' != some 0 && fails (v' 0)   -- 直した規則だけが、結果にしない値の破棄を足す
  | .eat _, _, _ => false                                             -- 760-793 行（呼び出し先の展開）
  | .seq a b, v, path => traps r n a v path || traps r n b v path
  | .branch e a b, v, path =>                                         -- 384-397 行（`K::If`）
    traps r n a v (path && e.eval v n > 0) || traps r n b v (path && !decide (e.eval v n > 0))

def Typed (c : Code) : Prop := check c (fun _ => false) true ≠ none
/-- `@requires pre` のもとで、どの条件も成り立たない。`tsuzuri prove` の `trap_free` が `proved` になる。 -/
def Proved (r : Rule) (pre : Int → Bool) (c : Code) : Prop := ∀ n, traps r n c (fun _ => 0) (pre n) = false
/-- `@requires pre` を満たす引数では、トラップしない。 -/
def Safe (pre : Int → Bool) (c : Code) : Prop := ∀ n, pre n = true → run n c (fun _ => 0) (fun _ => false) ≠ none

def charge : Code := .make .arg .skip                          -- `let m = Meter { used: n }`
def callee : Code := .make .arg (.eat 0)                       -- `eat (Meter { used: n })`
def inBranch : Code := .branch .arg (.make .arg .skip) .skip   -- `if n > 0 then (let m = Meter { used: n }) else ()`

/-- 今の規則の誤り: `proved` になるコードが、`n = 500` でトラップする。 -/
theorem now_false_proof : ∀ c ∈ [charge, callee, inBranch],
    Typed c ∧ Proved .now (fun _ => true) c ∧ run 500 c (fun _ => 0) (fun _ => false) = none := by
  simp [Typed, check, Proved, traps, run, charge, callee, inBranch, scopeEnd, push, Term.eval, fails]

theorem unreached (c : Code) : ∀ v, traps r n c v false = false := by induction c <;> simp_all [traps]
theorem outer_eq : outer g = some i ↔ g = some (i + 1) := by rcases g with _ | _ | j <;> simp [outer]

/-- トラップしたら、条件のどれかが成り立つか、`Drop` がトラップする、結果にしない値をまだ所有している。
トラップしなければ、どの条件も成り立たず、所有しなくなった値は、結果の値か、`Drop` がトラップしない値である。 -/
theorem key (n : Int) (c : Code) : ∀ v o s last s', (∀ i, s i = true → o i = true) → check c s last = some s' →
    (last = false → gives n c v = none) ∧ (∀ i, s' i = true → s i = true) ∧
    (∀ i, gives n c v = some i → s i = true ∧ s' i = false) ∧
    match run n c v o with
    | none => traps .fixed n c v true = true ∨
        ∃ i, o i = true ∧ fails (v i) = true ∧ s' i = false ∧ gives n c v ≠ some i
    | some o' => traps .fixed n c v true = false ∧ ∀ i, (s' i = true → o' i = true) ∧
        (o' i = true → o i = true ∧ gives n c v ≠ some i) ∧
        (o i = true → o' i = true ∨ fails (v i) = false ∨ gives n c v = some i) := by
  induction c with
  | skip => intro v o s last s' hs hc; simp_all [check, run, traps, gives]
  | div e => intro v o s last s' hs hc; simp only [check] at hc; simp only [run, traps, gives]; split <;> simp_all
  | eat x => intro v o s last s' hs hc; simp only [check] at hc; simp only [run, traps, gives]; split at hc <;> split <;> simp_all <;> grind
  | give x => intro v o s last s' hs hc; simp only [check] at hc; split at hc <;> simp_all [run, traps, gives]; grind
  | make e c ih =>
    intro v o s last s' hs hc
    obtain ⟨s1, h1, rfl⟩ := Option.map_eq_some_iff.mp hc
    have := ih (push (e.eval v n) v) (push true o) (push true s) last s1 (fun | 0, _ => rfl | i + 1, h => hs i h) h1
    clear ih hc hs h1
    simp only [run, traps, gives, ne_eq, outer_eq]
    generalize e.eval v n = w at this ⊢; generalize run n c _ _ = r at this ⊢
    generalize gives n c _ = g at this ⊢; generalize traps .fixed n c _ _ = t at this ⊢
    obtain ⟨h1, h2, h3, h4⟩ := this
    refine ⟨fun h => by simp [h1 h, outer], fun i => h2 (i + 1), fun i => h3 (i + 1), ?_⟩
    cases r with
    | none =>
      rcases h4 with h | ⟨_ | i, h⟩
      · simp [scopeEnd, h]
      · simp_all [scopeEnd, push]
      · exact .inr ⟨i, h⟩
    | some o' =>
      have h0 := h4.2 0
      have hs := fun i => h4.2 (i + 1)
      simp only [push] at h0 hs
      by_cases h : (o' 0 && fails w) = true <;> simp only [scopeEnd, h, push] <;> grind
  | seq a b iha ihb =>
    intro v o s last s' hs hc
    obtain ⟨s1, ha, hb⟩ := Option.bind_eq_some_iff.mp hc
    have ha := iha v o s false s1 hs ha
    simp only [run, traps, gives]
    generalize run n a v o = r at ha ⊢
    cases r with
    | none => have := ihb v s1 s1 last s' (fun _ h => h) hb; simp only [Option.bind_none]; grind
    | some o1 =>
      have := ihb v o1 s1 last s' (fun i => (ha.2.2.2.2 i).1) hb
      simp only [Option.bind_some]; generalize run n b v o1 = r at this ⊢; cases r <;> grind
  | branch e a b iha ihb =>
    intro v o s last s' hs hc
    simp only [check, Option.bind_eq_some_iff, Option.map_eq_some_iff] at hc
    obtain ⟨p, ha, q, hb, rfl⟩ := hc
    have ha := iha v o s last p hs ha
    have hb := ihb v o s last q hs hb
    simp only [run, traps, gives]
    by_cases h : e.eval v n > 0 <;> simp only [h, ite_true, ite_false, decide_true, decide_false, Bool.and_true,
      Bool.and_false, Bool.not_true, Bool.not_false, unreached, Bool.or_false, Bool.false_or]
    · generalize run n a v o = r at ha ⊢; cases r <;> grind
    · generalize run n b v o = r at hb ⊢; cases r <;> grind

/-- 直した規則は、型検査を通るすべてのコードと `@requires` で、実行と両方の向きで一致する。 -/
theorem exact (pre : Int → Bool) (c : Code) (typed : Typed c) : Proved .fixed pre c ↔ Safe pre c := by
  refine forall_congr' fun n => ?_
  obtain ⟨s, hs⟩ := Option.ne_none_iff_exists'.mp typed
  have := (key n c (fun _ => 0) (fun _ => false) (fun _ => false) true s (fun _ h => h) hs).2.2.2
  cases h : pre n <;> cases hr : run n c (fun _ => 0) (fun _ => false) <;> simp_all [unreached]
```
