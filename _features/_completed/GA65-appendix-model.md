# GA65 付録: 初期化ラムダの `return` が止まる場所の最小のモデル（Lean 4.37.1）

[チケット](GA65-const-machine-fill-return-and-utf8-mask.md) の反例の核です。式は、数、ラムダの引数、足し算、`if i == 1`、`return`、2 要素の `new [i64] (2, \i -> …)` だけにしました。`ev` は仕様の意味、`step` は `src/const_machine.rs` のタスクの処理の写しです。
`step false` が今の評価器、`step true` がラムダの本体の下に印を積む規則です。スタックの高さで切り詰める代わりに、その高さより下の値を印に持たせました。ローカル変数の表はタスクに持たせ、評価の予算は省きました。
`now_wrong` は今の評価器の反例、`fixed_right` は、印を積む規則ではすべての式の値が仕様と一致する証明です。

```lean
/-- `tab b` は `let t = new [i64] (2, \i -> b)` と `10 * t[0] + t[1]`、`ifOne a b` は `if i == 1 then a else b` -/
inductive E where
  | num (n : Nat) | idx | add (a b : E) | ifOne (a b : E) | ret (a : E) | tab (b : E)

/-! ### 仕様の意味: `return` は、最も内側のラムダか関数を終える -/
inductive R where | val (n : Nat) | ret (n : Nat)

def R.get : R → Nat | .val n | .ret n => n

def ev (i : Nat) : E → R
  | .num n => .val n
  | .idx => .val i
  | .add a b => match ev i a with
    | .ret n => .ret n
    | .val x => match ev i b with | .ret n => .ret n | .val y => .val (x + y)
  | .ifOne a b => if i = 1 then ev i a else ev i b
  | .ret a => .ret (ev i a).get
  | .tab b => .val (10 * (ev 0 b).get + (ev 1 b).get)   -- ラムダの `return` は、その要素の値になる

/-! ### 評価器の写し（src/const_machine.rs:260-326 の `Task` と、467 行からの `step`） -/
inductive T where
  | eval (i : Nat) (e : E)       -- Task::Eval。ラムダの引数 `i` は、タスクに持たせて簡単にした
  | add                          -- Task::Finish（両辺の値がスタックにある）
  | early                        -- Task::EarlyReturn（506-516 行）
  | fill (b : E) (next : Nat)    -- Task::Fill（1793-1835 行）
  | ret (low : List Nat)         -- Task::Return（499-505 行）。`low` は、フレームが覚える高さより下の値
  | mark (low : List Nat)        -- 直した規則だけが使う、ラムダの本体の印

/-- 残りのタスクと、値のスタック（先頭が一番上） -/
structure M where
  tasks : List T
  stack : List Nat

/-- `Task::EarlyReturn` のループ: `Return`（か印）に当たるまでタスクを捨てる -/
def unwind (n : Nat) : List T → Option M
  | [] => none
  | .ret low :: ts | .mark low :: ts => some ⟨ts, n :: low⟩
  | _ :: ts => unwind n ts

/-- 1 歩。`fixed = false` が今の評価器、`true` が直した規則 -/
def step (fixed : Bool) : M → Option M
  | ⟨.eval _ (.num n) :: ts, st⟩ => some ⟨ts, n :: st⟩
  | ⟨.eval i .idx :: ts, st⟩ => some ⟨ts, i :: st⟩
  | ⟨.eval i (.add a b) :: ts, st⟩ => some ⟨.eval i a :: .eval i b :: .add :: ts, st⟩
  | ⟨.eval i (.ifOne a b) :: ts, st⟩ => some ⟨.eval i (if i = 1 then a else b) :: ts, st⟩
  | ⟨.eval i (.ret a) :: ts, st⟩ => some ⟨.eval i a :: .early :: ts, st⟩
  | ⟨.eval _ (.tab b) :: ts, st⟩ => some ⟨.fill b 0 :: ts, st⟩
  | ⟨.add :: ts, y :: x :: st⟩ => some ⟨ts, (x + y) :: st⟩
  | ⟨.early :: ts, n :: _⟩ => unwind n ts
  | ⟨.fill b next :: ts, st⟩ =>
    if next = 2 then
      match st with | y :: x :: st => some ⟨ts, (10 * x + y) :: st⟩ | _ => none
    else if fixed then some ⟨.eval next b :: .mark st :: .fill b (next + 1) :: ts, st⟩
    else some ⟨.eval next b :: .fill b (next + 1) :: ts, st⟩        -- 1832-1833 行: 印がない
  | ⟨.mark _ :: ts, st⟩ => some ⟨ts, st⟩
  | ⟨.ret low :: ts, n :: _⟩ => some ⟨ts, n :: low⟩
  | _ => none

def done : M → Option Nat | ⟨[], [n]⟩ => some n | _ => none

/-- 多くても `fuel` 歩で、定数の値を求める -/
def run (fixed : Bool) : Nat → M → Option Nat
  | 0, m => done m
  | fuel + 1, m => match step fixed m with | some m => run fixed fuel m | none => done m

/-- `const def` の呼び出し（1438-1463 行の `call`） -/
def start (e : E) : M := ⟨[.eval 0 e, .ret []], []⟩

/-! ### 反例: `100 + (new [i64] (2, \i -> if i == 1 then return 7 else i) の 10 * t[0] + t[1])` -/
def bad : E := .add (.num 100) (.tab (.ifOne (.ret (.num 7)) .idx))

/-- 仕様の値は 100 + 10 * 0 + 7。今の評価器は、要素の値 7 を `const def` 全体の値にする -/
theorem now_wrong : (ev 0 bad).get = 107 ∧ run false 40 (start bad) = some 7 := by decide

/-! ### 直した規則は、すべての式で仕様と同じ値になる -/
inductive Reach : M → M → Prop where
  | refl (m : M) : Reach m m
  | head {a b c : M} : step true a = some b → Reach b c → Reach a c

theorem Reach.trans {a b c : M} (h : Reach a b) (g : Reach b c) : Reach a c := by
  induction h with
  | refl => exact g
  | head s _ ih => exact .head s (ih g)

/-- 値になる式は、値を 1 つ積む。`return` する式は、最も近い印まで巻き戻す -/
def Good (i : Nat) (e : E) (ts : List T) (st : List Nat) : Prop :=
  match ev i e with
  | .val n => Reach ⟨.eval i e :: ts, st⟩ ⟨ts, n :: st⟩
  | .ret n => ∀ m, unwind n ts = some m → Reach ⟨.eval i e :: ts, st⟩ m

theorem good (e : E) : ∀ i ts st, Good i e ts st := by
  induction e with
  | num n => intro i ts st; exact .head rfl (.refl _)
  | idx => intro i ts st; exact .head rfl (.refl _)
  | add a b iha ihb =>
    intro i ts st
    have ha := iha i (.eval i b :: .add :: ts) st
    unfold Good at ha ⊢; simp only [ev]
    split at ha
    · rename_i x hx; simp only [hx]
      have hb := ihb i (.add :: ts) (x :: st)
      unfold Good at hb
      split at hb
      · rename_i y hy; simp only [hy]
        exact .head rfl (ha.trans (hb.trans (.head rfl (.refl _))))
      · rename_i n hn; simp only [hn]; intro m hm
        exact .head rfl (ha.trans (hb m hm))
    · rename_i n hn; simp only [hn]; intro m hm
      exact .head rfl (ha m hm)
  | ifOne a b iha ihb =>
    intro i ts st
    have same : ev i (.ifOne a b) = ev i (if i = 1 then a else b) := by simp only [ev]; split <;> rfl
    have g : Good i (if i = 1 then a else b) ts st := by
      split; exact iha i ts st; exact ihb i ts st
    unfold Good at g ⊢; rw [same]
    split at g
    · exact .head rfl g
    · intro m hm; exact .head rfl (g m hm)
  | ret a iha =>
    intro i ts st
    have ha := iha i (.early :: ts) st
    unfold Good at ha ⊢; simp only [ev]
    intro m hm
    split at ha
    · rename_i n hn; simp only [hn, R.get] at hm
      exact .head rfl (ha.trans (.head hm (.refl _)))
    · rename_i n hn; simp only [hn, R.get] at hm
      exact .head rfl (ha m hm)
  | tab b ihb =>
    intro i ts st
    have item : ∀ next st, Reach ⟨.eval next b :: .mark st :: .fill b (next + 1) :: ts, st⟩
        ⟨.fill b (next + 1) :: ts, (ev next b).get :: st⟩ := by
      intro next st
      have := ihb next (.mark st :: .fill b (next + 1) :: ts) st
      unfold Good at this
      split at this
      · rename_i n hn; simp only [hn, R.get]; exact this.trans (.head rfl (.refl _))
      · rename_i n hn; simp only [hn, R.get]; exact this _ rfl
    exact .head rfl (.head rfl ((item 0 st).trans (.head rfl ((item 1 _).trans (.head rfl (.refl _))))))

theorem run_of_reach {m last : M} (h : Reach m last) : ∃ fuel, run true fuel m = done last := by
  induction h with
  | refl m => exact ⟨0, rfl⟩
  | head s _ ih => exact ih.elim fun fuel hf => ⟨fuel + 1, by simp [run, s, hf]⟩

theorem fixed_right (e : E) : ∃ fuel, run true fuel (start e) = some (ev 0 e).get := by
  have := good e 0 [.ret []] []
  refine run_of_reach (last := ⟨[], [(ev 0 e).get]⟩) ?_
  unfold Good at this
  split at this
  · rename_i n hn; simp only [hn, R.get]; exact this.trans (.head rfl (.refl _))
  · rename_i n hn; simp only [hn, R.get]; exact this _ rfl
```
