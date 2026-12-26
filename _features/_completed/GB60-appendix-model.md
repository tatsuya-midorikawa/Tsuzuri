# GB60 付録: 実際のパスで起きる遷移と、`ownership` の図の遷移を比べるモデル

文字列の変数 1 つに対する移動・借用・`return` と `if` だけの言語で、分岐ごとの実際の遷移（`real`）と、`src/diagram/ownership.rs` が描く遷移（`draw`）を並べて定義します。
今の規則は、`branch` と `tail` で、どのパスでも起きない遷移を描きます（`branch_wrong`・`tail_wrong`）。GB60 の「進め方」1 と 2 の規則では、1〜2 文のすべての本体で、描かれる遷移がどれも実際に起きます（`fixed_right`）。
代入・ループ・同じ名前の別の変数は、モデルに入れていません。行番号は HEAD `53d32133` のものです。Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 関数の本体は、文字列の変数 `s` 1 つに対する文の列。`if` の条件は、どちらにもなりうる。 -/
inductive Op | eat | look | retLook deriving DecidableEq, Repr   -- `eat s`、`look s`、`return look s`
inductive Stmt | one (o : Op) | ite (a b : Option Op) deriving DecidableEq, Repr
inductive St | owned | borrowed | moved | dropped deriving DecidableEq, Repr
abbrev Arrow := St × St

/-! ## 参照: 実際のパス（docs/language/03-types-and-memory.md「Ownership / Borrowing」） -/

/-- 1 つの文の後の状態（`none` は、移動した後の使用。`E1012`）と、通った遷移。`dropped` は `return` した後。 -/
def step (s : St) (o : Op) : Option (St × List Arrow) :=
  match s, o with
  | .dropped, _ => some (.dropped, [])
  | .owned, .eat => some (.moved, [(.owned, .moved)])
  | .owned, .look => some (.owned, [(.owned, .borrowed), (.borrowed, .owned)])
  | .owned, .retLook => some (.dropped, [(.owned, .borrowed), (.borrowed, .owned), (.owned, .dropped)])
  | _, _ => none
/-- 分岐の選び方ごとの、文の列。 -/
def paths : List Stmt → List (List Op)
  | [] => [[]]
  | .one o :: r => (paths r).map (o :: ·)
  | .ite a b :: r => (paths r).flatMap fun p => [a.toList ++ p, b.toList ++ p]
def run (s : St) : List Op → Option (List Arrow)
  | [] => some (if s = .owned then [(.owned, .dropped)] else [])
  | o :: r => (step s o).bind fun (t, xs) => (run t r).map (xs ++ ·)
/-- チェッカーが受理する本体の、どれかのパスで起きる遷移。拒否する本体は `none`。 -/
def real (b : List Stmt) : Option (List Arrow) := ((paths b).mapM (run .owned)).map List.flatten

/-! ## 写し: 事実の出来事と図 -/

inductive Ev | move | borrow | drop deriving DecidableEq, Repr
/-- `fixed = false`: `return` の `drop` の位置は `return` の先頭なので、並べ替えると借用より前に来る
（src/ownership_control.rs:653、src/diagram/ownership.rs:137）。`true`: `return` の末尾。 -/
def Op.events (fixed : Bool) : Op → List Ev
  | .eat => [.move]
  | .look => [.borrow]
  | .retLook => if fixed then [.borrow, .drop] else [.drop, .borrow]
def events (fixed : Bool) (b : List Stmt) : List Ev :=
  b.flatMap (fun | .one o => o.events fixed
                 | .ite x y => (x.toList ++ y.toList).flatMap (Op.events fixed))
    -- 本体の終わりの `drop`。どこかで移動した変数にはない（src/ownership/checker_body.rs:8057）
    ++ if b.any (fun | .one o => o = .eat | .ite x y => x = some .eat || y = some .eat) then [] else [.drop]
/-- src/diagram/ownership.rs:64-97。`fixed` では、`Moved` と `Dropped` の後の出来事を、その前の状態から始める。 -/
def draw (fixed : Bool) (s : St) : List Ev → List Arrow
  | [] => []
  | e :: r =>
    let free := if s = .borrowed then .owned else s
    let t := match e with | .move => St.moved | .borrow => .borrowed | .drop => .dropped
    (if s = .borrowed then [(.borrowed, .owned)] else []) ++ (free, t) ::
      draw fixed (if fixed && t != .borrowed then free else t) r

/-- 図の遷移が、受理される本体のどれかのパスで起きる。 -/
def right (fixed : Bool) (b : List Stmt) : Bool :=
  match real b with
  | none => true
  | some arrows => (draw fixed .owned (events fixed b)).all (arrows.contains ·)

/-! ## 結果 -/

/-- `branch`: `if c then eat s else look s`。 -/
theorem branch_wrong : right false [.ite (some .eat) (some .look)] = false := by decide
/-- `tail`: `return look s`。 -/
theorem tail_wrong : right false [.one .retLook] = false := by decide

def opts : List (Option Op) := [none, some .eat, some .look, some .retLook]
def stmts : List Stmt := [.one .eat, .one .look, .one .retLook] ++ opts.flatMap fun a => opts.map (.ite a)
/-- 必ず `return` する文。後ろに文があると、その文は実行されないので、2 文の本体の 1 文目から除く。 -/
def leaves : Stmt → Bool | .one o => o = .retLook | .ite a b => a = some .retLook && b = some .retLook
def bodies : List (List Stmt) :=
  stmts.map ([·]) ++ (stmts.filter (!leaves ·)).flatMap fun a => stmts.map ([a, ·])

/-- 直した規則では、1 文と 2 文のすべての本体で、図の遷移がどれも実際のパスで起きる。 -/
theorem fixed_right : bodies.all (right true) = true := by decide +kernel

-- 本体の数、受理される数、直す前に誤った遷移のある数
#eval (bodies.length, (bodies.filter (real · |>.isSome)).length, (bodies.filter (!right false ·)).length)
```
