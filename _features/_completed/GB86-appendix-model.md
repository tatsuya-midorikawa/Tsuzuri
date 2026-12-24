# GB86 付録: まとめたループで変数を読む時点と、値を解放する時点のモデル

1 つ目のモデルは、GA72 の欠陥 2・3 です。その追加の調査結果の規則（ビルダーに触る前の束縛を先に出し、残りを 2 つ目の側が読むなら融合しない）を確かめます。ビルダーと同じブロックに並ぶ `let` と 2 つのループを、書いたとおりの順（`Prog.spec`）と、融合した順で実行します。
今の規則 `Prog.now` は、`dropped` で途中の値を読み、`near` と `behind` で宣言の前の変数を読みます（`now_is_wrong`）。直した規則 `Prog.fixed` は、1,296 個の小さいプログラムのすべてで、書いたとおりの順と同じ結果になります（`repaired`）。`near` は融合されたままです（`near_still_fused`）。

2 つ目のモデルは GB86 です。出力と解放を、起きた順に並べて比べます。今の規則 `now` は、関数が持つ値を、呼び出し元の最後の文の後で解放します（`now_is_late`）。
直した規則 `fixed` は、解放の時点で結果が変わる値を、配列を作る側か、後ろに文が残る関数やブロックが持つときに、融合をやめます。この規則では、すべてのプログラムで、書いたとおりの順と同じになります（`repaired`）。そのような値を持たない関数と、呼び出しの後ろに文がない関数は、融合されたままです（`still_fused`）。どの値を数えるかは引数 `seen` で決まり、証明はどの `seen` でも成り立ちます。wasm32 で配列だけを持つ値も数える規則は、`seen` の選び方の 1 つです。

どちらも Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! `let mut b = Vec.empty()` と同じブロックに並ぶ `let` と、要素を入れるループと、`t` を読むループ。
行番号は HEAD `53d32133` の `src/fusion_law.rs` のもの。変数 0 は、ブロックの前で宣言した `let mut s = 0`。 -/

abbrev Env := Nat → Option Int                   -- `none` は未宣言。読むと、コード生成がパニックする
def Env.put (e : Env) (x : Nat) (v : Int) : Env := fun y => if y = x then some v else e y

inductive Exp | lit (v : Int) | var (x : Nat) | elem | add (a b : Exp)   -- `elem` は、ループの変数か `t` の要素
def Exp.eval (e : Env) (i : Int) : Exp → Option Int
  | .lit v => some v
  | .var x => e x
  | .elem => some i
  | .add a b => do return (← a.eval e i) + (← b.eval e i)
def Exp.reads : Exp → List Nat
  | .var x => [x] | .add a b => a.reads ++ b.reads | _ => []

inductive Act | push (a : Exp) | set (x : Nat) (a : Exp)          -- ループの本体の `Vec.push_mut a (ref mut b)` と `x = a`
inductive Entry | decl (x : Nat) (a : Exp) | loop (acts : List Act) -- `let x = a` と `for i in 0 ..< 3 do acts`

structure Prog where
  entries : List Entry                           -- `let mut b = Vec.empty()` と `let t = Vec.to_array b` の間
  between : List (Nat × Exp)                     -- 2 つのループの間の `let`
  k : Exp                                        -- 2 つ目のループ `for y in t do s = s + k`

/-! ### 実行。`push` の動作を引数にする -/

def decls (l : List (Nat × Exp)) (e : Env) : Option Env :=
  l.foldlM (fun e d => do return e.put d.1 (← d.2.eval e 0)) e
def runEntries {σ : Type} (env : σ → Env) (set : σ → Nat → Int → σ) (push : σ → Int → Option σ)
    (l : List Entry) (s : σ) : Option σ :=
  l.foldlM (fun s entry => match entry with
    | .decl x a => do return set s x (← a.eval (env s) 0)
    | .loop acts => [0, 1, 2].foldlM (fun s i => acts.foldlM (fun s act => match act with
        | .push a => do push s (← a.eval (env s) i)
        | .set x a => do return set s x (← a.eval (env s) i)) s) s) s

def step (k : Exp) (e : Env) (y : Int) : Option Env := do return e.put 0 ((← e 0) + (← k.eval e y))
def start : Env := fun x => if x = 0 then some 0 else none

/-- 書いたとおりの順: `t` を作り終えてから、間の `let` と 2 つ目のループを実行する。 -/
def Prog.spec (p : Prog) : Option Int := do
  let (e, t) ← runEntries (σ := Env × List Int) (·.1) (fun s x v => (s.1.put x v, s.2))
    (fun s v => some (s.1, s.2 ++ [v])) p.entries (start, [])
  (← t.foldlM (step p.k) (← decls p.between e)) 0

/-- 融合したコード: `lead` → 間の `let` → `body`。`push` の場所で、2 つ目のループの本体を実行する。 -/
def Prog.fused (p : Prog) (lead body : List Entry) : Option Int := do
  let run := runEntries (σ := Env) id Env.put (step p.k)
  (← run body (← decls p.between (← run lead start))) 0

/-! ### 今の規則と、直した規則 -/

def Prog.cReads (p : Prog) : List Nat := 0 :: p.between.flatMap (·.2.reads) ++ p.k.reads  -- 1863〜1872 行の `c_reads`
def declared (l : List Entry) : List Nat := l.flatMap fun | .decl x _ => [x] | _ => []
def assigned (l : List Entry) : List Nat := l.flatMap fun
  | .loop acts => acts.flatMap fun | .set x _ => [x] | _ => []
  | _ => []
def isDecl : Entry → Bool | .decl .. => true | _ => false

/-- 1256 行: ビルダーの後ろを全部「1 つ目のループの側」とし、間の `let` を前に出す（2291 行と 2356 行）。
2753〜2757 行: その中で宣言した変数への代入は、2 つ目のループが読んでいても見逃す。 -/
def Prog.now (p : Prog) : Option Int :=
  if (assigned p.entries).any fun x => p.cReads.contains x && !(declared p.entries).contains x then p.spec
  else p.fused [] p.entries

/-- ビルダーに初めて触る前の `let` は、間の `let` より前に残す。
残りが宣言する変数か代入する変数を、間の `let` か 2 つ目のループが読むなら、融合しない。 -/
def Prog.fixed (p : Prog) : Option Int :=
  let lead := p.entries.takeWhile isDecl
  let body := p.entries.dropWhile isDecl
  if (declared body ++ assigned body).any p.cReads.contains then p.spec else p.fused lead body

/-! ### 反例（変数 1 が `dropped`・`k`、2 が `m`） -/

def one : Exp := .lit 1
/-- ループが `let mut dropped = 0` を数え、2 つ目のループが読む。 -/
def dropped : Prog := ⟨[.decl 1 (.lit 0), .loop [.push .elem, .set 1 (.add (.var 1) one)]], [], .add .elem (.var 1)⟩
/-- `near`: ビルダーの隣の `let k = 5` を、間の `let m = k + 1` が読む。 -/
def near : Prog := ⟨[.decl 1 (.lit 5), .loop [.push .elem]], [(2, .add (.var 1) one)], .var 2⟩
/-- `behind`: 1 つ目のループの後ろの `let k = 5` を、2 つ目のループが読む。 -/
def behind : Prog := ⟨[.loop [.push .elem], .decl 1 (.lit 5)], [], .add .elem (.var 1)⟩

theorem now_is_wrong :
    dropped.spec = some 12 ∧ dropped.now = some 6 ∧   -- 別の値
    near.spec = some 18 ∧ near.now = none ∧           -- パニック
    behind.spec = some 18 ∧ behind.now = none := by decide
/-- 直した規則でも、`near` は融合される。 -/
theorem near_still_fused : near.fixed = some 18 ∧ near.fused [.decl 1 (.lit 5)] [.loop [.push .elem]] = some 18 := by
  decide

/-! ### 小さいプログラムのすべてで、直した規則は書いたとおりの順と同じ結果になる -/

def bodies : List (List Act) :=
  let acts : List Act := [.push .elem, .push (.add .elem (.var 1)), .set 1 (.add (.var 1) one)]
  acts.map ([·]) ++ acts.flatMap fun a => acts.map ([a, ·])
def leads : List (List Entry) := [[], [.decl 1 (.lit 5)], [.decl 1 one, .decl 3 (.var 1)]]
def lasts : List (List Entry) := [[], [.decl 3 one], [.decl 3 one, .loop [.push (.add .elem (.var 3))]]]
def family : List Prog :=
  leads.flatMap fun a => bodies.flatMap fun b => lasts.flatMap fun c =>
  [[], [(2, .add (.var 1) one)], [(2, .var 3)]].flatMap fun d =>
  [.elem, .add .elem (.var 1), .add .elem (.var 2), .var 3].map fun k => ⟨a ++ [.loop b] ++ c, d, k⟩

set_option maxRecDepth 100000 in
theorem family_size : family.length = 1296 := by decide
set_option maxRecDepth 100000 in
theorem repaired : ∀ p ∈ family, p.fixed = p.spec := by decide
```

```lean
/-! 値が解放される時点。行番号は HEAD `53d32133` の `src/fusion_law.rs` のもの。 -/

/-- ブロックか関数の本体の文。`own id` は値を束縛し、`tell n` は出力か、参照カウントの読み取り。 -/
inductive Stmt | own (id : Nat) | tell (n : Nat)
inductive Event | drop (id : Nat) | told (n : Nat) deriving DecidableEq
/-- 配列を読むループと、それを囲むブロック（か、呼び出した関数の本体）。 -/
inductive Code | loop | block (before : List Stmt) (inner : Code) (after : List Stmt)

/-- `seen id`: 値 `id` の解放の時点で、プログラムの結果が変わる（利用者の `Drop`、`Rc`・`Arc` の参照カウント）。 -/
abbrev Seen := Nat → Bool

/-! ### 実行（`docs/language/03-types-and-memory.md`） -/

def tells (l : List Stmt) : List Event := l.filterMap fun | .tell n => some (.told n) | _ => none
/-- 「スコープ内部における複数の束縛変数は、宣言された順序とは逆の順序（LIFO）で解放されます。」 -/
def drops (s : Seen) (l : List Stmt) : List Event :=
  l.reverse.filterMap fun | .own id => if s id then some (.drop id) else none | _ => none

def Code.run (s : Seen) : Code → List Event
  | .loop => []
  | .block b c a => tells b ++ c.run s ++ tells a ++ drops s (b ++ a)

/-- 配列を作る関数の本体 `p` が終わって、その値が解放されてから、配列を読む側 `c` が実行される。 -/
def spec (s : Seen) (p : List Stmt) (c : Code) : List Event := tells p ++ drops s p ++ c.run s

/-! ### 今の規則: すべての文を 1 つのブロックに並べる -/

def Code.flat : Code → List Stmt
  | .loop => []
  | .block b c a => b ++ c.flat ++ a                   -- 1451〜1470 行（ブロック）と 1607〜1630 行（関数）

def now (s : Seen) (p : List Stmt) (c : Code) : List Event :=
  tells (p ++ c.flat) ++ drops s (p ++ c.flat)         -- 2071 行と 2290 行: `p` の値も、外側のブロックが終わるまで残る

/-! ### 直した規則 -/

def owns (s : Seen) (l : List Stmt) : Bool := l.any fun | .own id => s id | _ => false

/-- 内側の関数やブロックを外側に並べるとき、内側の値（それより内側の値も含む）の解放で結果が変わり、
後ろに文が残るなら、融合をやめる。 -/
def Code.late (s : Seen) : Code → Bool
  | .loop => false
  | .block _ c a => c.late s || (owns s c.flat && !a.isEmpty)

/-- 配列を作る側がそのような値を持つときも、融合をやめる。 -/
def fixed (s : Seen) (p : List Stmt) (c : Code) : List Event :=
  if owns s p || c.late s then spec s p c else now s p c

/-! ### 反例（`own 7` は、`Drop` が "drop 7" と出力する値） -/

/-- `total`: 配列を読む関数が、ループの後ろで値を作る。`tell 20` は、呼び出しの後の `Debug.print`。 -/
def total : Code := .block [] (.block [] .loop [.own 7]) [.tell 20]
/-- `values`: 配列を作る関数が、引数の値を持つ。 -/
def values : List Stmt := [.own 7]
def all : Seen := fun _ => true

theorem now_is_late :
    spec all [] total = [.drop 7, .told 20] ∧ now all [] total = [.told 20, .drop 7] ∧
    spec all values (.block [] .loop [.tell 20]) = [.drop 7, .told 20] ∧
    now all values (.block [] .loop [.tell 20]) = [.told 20, .drop 7] := by decide

/-- 直した規則は、`total` の融合をやめる。値が配列だけのときと、呼び出しの後ろに文がないときは、融合する。 -/
theorem still_fused :
    total.late all = true ∧ total.late (fun _ => false) = false ∧
    (Code.block [.tell 1] (.block [] .loop [.own 7]) []).late all = false := by decide

/-! ### 直した規則は、すべてのプログラムで正しい順になる -/

theorem tells_append : tells (a ++ b) = tells a ++ tells b := by simp [tells]
theorem drops_append : drops s (a ++ b) = drops s b ++ drops s a := by simp [drops]
theorem drops_none (l : List Stmt) : owns s l = false → drops s l = [] := by
  induction l with
  | nil => intro _; rfl
  | cons x l ih =>
    intro h
    rw [← List.singleton_append, drops_append]
    cases x <;> simp_all [owns, drops]

theorem flat_run (c : Code) : c.late s = false → c.run s = tells c.flat ++ drops s c.flat := by
  induction c with
  | loop => intro _; rfl
  | block b c a ih =>
    intro h
    simp only [Code.late, Bool.or_eq_false_iff, Bool.and_eq_false_iff] at h
    obtain ⟨hc, hown | hlast⟩ := h
    · simp [Code.run, Code.flat, ih hc, tells_append, drops_append, drops_none c.flat hown]
    · have ha : a = [] := by simpa using hlast
      subst ha
      simp [Code.run, Code.flat, ih hc, drops_append, tells]

theorem repaired (s : Seen) (p : List Stmt) (c : Code) : fixed s p c = spec s p c := by
  unfold fixed
  split
  · rfl
  · next hn =>
    simp only [Bool.or_eq_true, not_or, Bool.not_eq_true] at hn
    simp [spec, now, flat_run c hn.2, tells_append, drops_append, drops_none p hn.1]
```
