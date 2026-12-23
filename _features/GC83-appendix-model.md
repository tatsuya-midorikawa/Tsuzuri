# GC83 付録: REPL が文を置く位置のモデル

`src/repl.rs` の `merge` のうち、トップレベルの文を扱う部分と、チケットの「進め方」1 の規則を Lean 4 で書いたモデルです。
今の規則では、2 回目の `:load` で値が変わり（`reload`）、正しい入力が拒否され（`edit`）、パターンのほかの名前が消えます（`partner`）。
直した規則では、セッション 2 入力と、単独で実行できる入力 1 つの 512 通りのすべてで、入力が受理され、入力の名前がファイルとして実行した値になり、セッションの名前が消えません（`bounded`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! `tsuzuri repl` が、入力の文をセッションのどこに置くか。元は `src/repl.rs`（HEAD `53d32133`）の `merge`（376-399）。
    宣言・型・トラップは扱わない。値は、並べた文を上から実行した結果（`tsuzuri run` と同じ）。 -/
abbrev Name := Nat   -- 0 = a, 1 = b, 2 = c

inductive E where
  | lit (n : Nat)
  | succ (x : Name)                    -- `x + 1`
  deriving DecidableEq

inductive Stmt where
  | lets (bs : List (Name × E))        -- `let a = e`、`let (a, b) = (e1, e2)`
  | bump (x : Name)                    -- `a = a + 1;`（名前を束縛しない文）
  deriving DecidableEq

/-- `file` は、`:load` で入れた文のファイル。 -/
structure Item where
  stmt : Stmt
  file : Option Nat := none
  deriving DecidableEq

def names (i : Item) : List Name := match i.stmt with | .lets bs => bs.map (·.1) | .bump _ => []
def shares (old new : Item) : Bool := (names old).any (names new).contains

/-- 今の `merge`: 入力の文を 1 つずつ、名前を共有する最初の文の位置に置き、ほかの共有する文を消す。なければ末尾に置く。
    `true` は、もう置いた入力の文（後の入力の文は置き換えない）。 -/
def merge (session input : List Item) : List Item :=
  let step (placed : List (Item × Bool)) (i : Item) :=
    let hit (p : Item × Bool) := !p.2 && shares p.1 i
    match placed.findIdx? hit with
    | none => placed ++ [(i, true)]
    | some k => placed.take k ++ [(i, true)] ++ (placed.drop (k + 1)).filter (!hit ·)
  (input.foldl step (session.map (·, false))).map (·.1)

/-- 直した規則: 消すのは、束縛する名前をすべて入力が束縛する文と、同じファイルの前の `:load` が入れた文だけ（D1）。
    入力の文は書いた順のまま、置き換える文の位置か、それより前に置く。残る文と名前を共有するときは、その文より後に置く。 -/
def mergeFix (session input : List Item) : List Item :=
  let bound := input.flatMap names
  let again (o : Item) := o.file.isSome && input.any (·.file == o.file)
  let gone (o : Item) := again o || (!(names o).isEmpty && (names o).all bound.contains)
  let first (i : Item) := session.findIdx fun o => shares o i || (again o && o.file == i.file)
  let after (i : Item) := session.zipIdx.foldl (fun m (o, k) => if !gone o && shares o i then k + 1 else m) 0
  let limits := input.foldr (fun i acc => min (first i) (acc.headD session.length) :: acc) []
  let place := (input.zip limits).foldl (fun (acc : List (Item × Nat) × Nat) (i, limit) =>
    let k := max acc.2 (max limit (after i)); (acc.1 ++ [(i, k)], k)) ([], 0)
  (List.range (session.length + 1)).flatMap fun k =>
    (place.1.filter (·.2 == k)).map (·.1) ++ (session[k]?.toList.filter (!gone ·))

/-- 上から実行する。`none` は未知の名前（`E1002`。入力は拒否される）。 -/
def run : List Item → List (Name × Nat) → Option (List (Name × Nat))
  | [], env => some env
  | i :: rest, env =>
    let value (x : Name) := (env.find? (·.1 == x)).map (·.2)
    match i.stmt with
    | .bump x => (value x).bind fun v => run rest ((x, v + 1) :: env)
    | .lets bs =>
      let vals := bs.map fun (x, e) => match e with | .lit n => some (x, n) | .succ y => (value y).map fun v => (x, v + 1)
      if vals.all Option.isSome then run rest (vals.filterMap id ++ env) else none

def get (x : Name) (items : List Item) : Option Nat := (run items []).bind fun env => (env.find? (·.1 == x)).map (·.2)

def l (x : Name) (e : E) : Item := { stmt := .lets [(x, e)] }
def load (f : Nat) (items : List Item) : List Item := items.map ({ · with file := some f })

/-- `let a = 4`、`let a = a + 1`、`let b = a + 1`（`Text.tz` の形） -/
def text := [l 0 (.lit 4), l 0 (.succ 0), l 1 (.succ 0)]
/-- `let b = 5`、`let a = b + 1`（`After.tz` の形） -/
def edited := [l 1 (.lit 5), l 0 (.succ 1)]
/-- `let mut a = 0`、`a = a + 1;`、`let b = a + 1`（`Loop.tz` の形） -/
def loop := [l 0 (.lit 0), { stmt := .bump 0 }, l 1 (.succ 0)]
/-- `let (a, b) = (10, 20)` -/
def pair : List Item := [{ stmt := .lets [(0, .lit 10), (1, .lit 20)] }]

/-- A: 2 回目の `:load` で `b` が 6 から 5 に変わる。直した規則では変わらない。 -/
theorem reload : get 1 text = some 6 ∧ get 1 (merge text text) = some 5 ∧
    get 1 (mergeFix (load 1 text) (load 1 text)) = some 6 ∧ get 1 (mergeFix text text) = some 6 := by decide

/-- A: ファイルとしては正しい入力が、`a` が既にあると拒否される。 -/
theorem edit : get 0 edited = some 6 ∧ run (merge [l 0 (.lit 1)] edited) [] = none ∧
    get 0 (mergeFix [l 0 (.lit 1)] edited) = some 6 := by decide

/-- A: 名前のない文は、名前の規則だけでは 2 回残る。同じファイルの文を消すと（D1）、値がファイルのとおりになる。 -/
theorem statement : get 0 loop = some 1 ∧ get 0 (merge loop loop) = some 2 ∧
    (get 0 (mergeFix loop loop), get 1 (mergeFix loop loop)) = (some 2, some 3) ∧
    mergeFix (load 1 loop) (load 1 loop) = load 1 loop := by decide

/-- B: `let a = 7` が `b` を消す。直した規則では `b` が残り、`a` は新しい値になる。 -/
theorem partner : get 1 (merge pair [l 0 (.lit 7)]) = none ∧
    (get 0 (mergeFix pair [l 0 (.lit 7)]), get 1 (mergeFix pair [l 0 (.lit 7)])) = (some 7, some 20) := by decide

/-- 今と同じ: 1 つの文の再定義は元の位置で置き換わり、`let b = a + 1` は新しい `a` で計算し直される。 -/
theorem in_place : let s := [l 0 (.lit 1), l 1 (.succ 0)]
    mergeFix s [l 0 (.lit 7)] = merge s [l 0 (.lit 7)] ∧ get 1 (mergeFix s [l 0 (.lit 7)]) = some 8 := by decide

/-! 範囲を区切った網羅: 2 つの入力で作ったセッションに、単独で実行できる入力を 1 つ入れる（8 × 8 × 8 通り）。 -/
def inputs : List (List Item) := [text, edited, pair, [l 0 (.lit 7)], [l 1 (.lit 3)], [l 0 (.lit 2), l 0 (.succ 0)],
  [l 0 (.lit 5), l 2 (.succ 0)], [l 2 (.lit 9), l 1 (.succ 2)]]
def good (m : List Item → List Item → List Item) : Bool :=
  inputs.all fun s1 => inputs.all fun s2 => inputs.all fun i =>
    let s := m s1 s2; let t := m s i
    (run s []).isNone || ((run t []).isSome &&                        -- 入力は、拒否されない
      ((i.flatMap names).all fun x => get x t == get x i) &&          -- 入力の名前は、入力だけを実行した値になる
      ((s.flatMap names).all fun x => (t.flatMap names).contains x))  -- セッションの名前は、消えない
theorem bounded : good merge = false ∧ good mergeFix = true := by decide +kernel
```
