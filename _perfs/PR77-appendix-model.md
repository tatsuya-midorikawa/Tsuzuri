# PR77 付録: パイプの左辺と借用を呼び出しとして扱わない今の規則が複製を増やすことと、直した規則が安全であることのモデル

ループの中に文を 2 つ持つプログラム 800 個（文は 20 種類、変数は 2 つ）について、今の規則・直した規則・誤った直し方の 3 つを比べます。`safe` は、ムーブした後の変数を読まないことを実行して確かめます。Lean 4.37.1 で検査が通り、`sorry` と `native_decide` は使っていません。最後の `#eval` は、直した規則で複製が減るプログラムの数（180）です。確かめたのはこの大きさのプログラムだけで、分岐・`return`・クロージャは含みません。

```lean
/-! `src/last_use.rs`（HEAD `53d32133`）の `Analysis::visit` と `classify_borrows` から、呼び出しとパイプの規則だけを写した。
変数は 2 つ（`false` と `true`）、プログラムは `loop { s; t }` の後で変数 `r` を読む形。 -/
abbrev V := Bool

/-- 変数の集合 -/
structure L where
  f : Bool
  t : Bool
deriving DecidableEq

def L.has (l : L) : V → Bool | false => l.f | true => l.t
def L.put (l : L) (x : V) (b : Bool) : L := match x with | false => { l with f := b } | true => { l with t := b }
def L.or (a b : L) : L := ⟨a.f || b.f, a.t || b.t⟩

inductive S
  | upd (pipe : Bool) (x y z : V) -- `x = Array.update_at (Array.len z) 1 y` か `x = y |> Array.update_at (Array.len z) 1`
  | sum (pipe : Bool) (x : V)     -- `n = Array.sum x` か `n = x |> Array.sum`
deriving DecidableEq

inductive Rule
  | now    -- 今の規則: 815 行（パイプは `opaque`）、419〜421 行（パイプは B1 の `calls` に入らない）、611〜618 行（B4 が変数を除外）
  | fixed  -- 直した規則: パイプを、左辺を最初に評価する呼び出しとして扱う
  | wrong  -- 誤った直し方: パイプの左辺を、呼び出しの最後の引数と同じ順で扱う
deriving DecidableEq

def excluded (r : Rule) (body : List S) (x : V) : Bool := r = .now && body.contains (.sum true x)

/-- 1 つの文を後ろから訪問する。`l` は文の後で読まれる変数。結果は `y` をムーブするかと、文の前で読まれる変数 -/
def visit (r : Rule) (body : List S) : S → L → Bool × L
  | .upd pipe x y z, l =>
    let after := l.put x false
    let l1 := if pipe && r != .wrong then after.put z true else after
    (!l1.has y && !excluded r body y && !(pipe && r = .now), (after.put z true).put y true)
  | .sum _ x, l => (false, l.put x true)

def visits (r : Rule) (body : List S) : List S → L → List (S × Bool) × L
  | [], l => ([], l)
  | s :: rest, l => let q := visits r body rest l; let p := visit r body s q.2; ((s, p.1) :: q.1, p.2)

/-- ループの先頭の不動点（変数が 2 つなので 2 回で決まる）。結果は、ムーブするかの印を付けた本体 -/
def marks (r : Rule) (body : List S) (last : V) : List (S × Bool) :=
  let exit := (L.mk false false).put last true
  let step := fun h => exit.or (visits r body body h).2
  (visits r body body (step (step exit))).1

/-- 実行。`v` は配列を持つ変数。ムーブした後の変数を読むと `none` -/
def exec : S × Bool → L → Option L
  | (.upd pipe x y z, move), v =>
    let taken := if move then v.put y false else v
    if v.has y && (if pipe then taken.has z else v.has z) then some (taken.put x true) else none
  | (.sum _ x, _), v => if v.has x then some v else none

def once (body : List (S × Bool)) (v : L) : Option L := body.foldl (fun v s => v.bind (exec s)) (some v)

/-- 0〜4 周のどこで抜けても、ムーブした後の変数を読まない（状態は 4 個なので、4 周で全部の周回数を尽くす） -/
def safe (body : List (S × Bool)) (last : V) : Nat → L → Bool
  | 0, v => v.has last
  | n + 1, v => v.has last && (match once body v with | none => false | some w => safe body last n w)

def copies (body : List (S × Bool)) : Nat := (body.filter fun (s, move) => (s matches .upd ..) && !move).length

def bools := [false, true]
def stmts : List S :=
  (bools.flatMap fun p => bools.flatMap fun x => bools.flatMap fun y => bools.map fun z => S.upd p x y z) ++
  (bools.flatMap fun p => bools.map fun x => S.sum p x)
def all (p : List S → V → Bool) : Bool := stmts.all fun s => stmts.all fun t => bools.all fun last => p [s, t] last
def start : L := ⟨true, true⟩

-- `loop { n = Array.sum b; a = a |> Array.update_at (Array.len b) 1 }`: 今の規則だけが毎回複製する
theorem pipe_copies : copies (marks .now [.sum false true, .upd true false false true] false) = 1 := by decide
theorem pipe_moves : copies (marks .fixed [.sum false true, .upd true false false true] false) = 0 := by decide
theorem call_moves : copies (marks .now [.sum false true, .upd false false false true] false) = 0 := by decide

-- `loop { a = Array.update_at (Array.len b) 1 a; n = a |> Array.sum }`: 読むだけのパイプが、呼び出し形の更新も複製にする
theorem read_copies : copies (marks .now [.upd false false false true, .sum true false] false) = 1 := by decide
theorem read_moves : copies (marks .fixed [.upd false false false true, .sum true false] false) = 0 := by decide

-- `a = a |> Array.update_at (Array.len a) 1`: 左辺を先に評価するので、直した規則でも複製が要る
theorem wrong_order : safe (marks .wrong [.upd true false false false, .sum false false] false) false 4 start = false := by decide
theorem right_order : copies (marks .fixed [.upd true false false false, .sum false false] false) = 1 := by decide

set_option maxRecDepth 100000 in
/-- 800 個のすべてのプログラムで、直した規則は、ムーブした後の変数を読まない -/
theorem fixed_safe : all (fun b l => safe (marks .fixed b l) l 4 start) = true := by decide +kernel

set_option maxRecDepth 100000 in
/-- 800 個のすべてのプログラムで、直した規則の複製は、今の規則より多くない -/
theorem fixed_not_worse : all (fun b l => decide (copies (marks .fixed b l) ≤ copies (marks .now b l))) = true := by decide +kernel

#eval (stmts.flatMap fun s => stmts.flatMap fun t => bools.map fun l => ([s, t], l)).countP fun (b, l) =>
  copies (marks .fixed b l) < copies (marks .now b l)
```
