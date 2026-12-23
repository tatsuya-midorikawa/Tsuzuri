# GC82 付録: 変更が届くテストの選び方と、テストの結果の Lean 4 のモデル

宣言 9 個の小さいプログラムで、`src/kg/impact.rs` の `affected_tests` が選ぶテストと、テストが計算する値を比べます。`const_missed`・`type_missed`・`override_missed`・`hiding_module_missed` が、値が変わるのにテストが選ばれない反例です。`fixed_selects` は、直した規則が 100 個のプログラムと 3,200 組の編集のすべてで、値の変わるテストを選ぶことを示します。今の規則は、値が変わる 1,680 組のうち 1,056 組でテストを選びません（最後の `#eval`）。Lean 4.37.1 で確かめました。

```lean
-- `tsuzuri test --affected BASE`（src/kg/impact.rs）と、テストの結果の比較。プログラムは宣言 1 つにモジュール 1 つ。
-- 参照する意味: テストが計算する値 `value`。テストは base の値を期待するので、値が変わればそのテストは失敗する。

/-- 本体から宣言を使う 5 つの形。`tax` は `Bill.total` を通して、内側のモジュール `Eu::Rate` か外側の `Rate` を呼ぶ。 -/
inductive Use | const | order | method | tax | f
deriving DecidableEq

/-- `tU` はテストの本体、`fU` は関数 `f` の本体が使う宣言。残りは、編集で変わるソースのテキスト。 -/
structure Prog where
  tU : Use
  fU : Use
  over : Bool                -- instance が既定のメソッドを上書きする
  inner : Bool               -- 内側のモジュール `Eu::Rate` がある
  max : Nat := 10            -- `const MAX` の値
  swapped : Bool := false    -- record のフィールドの順
  body : Nat := 0            -- `f` の本体の定数
deriving DecidableEq

def low (p : Prog) : Use → Nat
  | .const => p.max
  | .order => if p.swapped then 0 else 1
  | .method => if p.over then 100 else 18
  | .tax => if p.inner then 2 else 1
  | .f => 0
def value (p : Prog) : Nat := match p.tU with | .f => 1000 + p.body + low p p.fU | u => low p u

/-! ### 知識グラフ（src/kg_capture.rs） -/

inductive Node | max | ver | f | cm | im | taxIn | taxOut | total | test
deriving DecidableEq

/-- ノードと、そのモジュールのソースのテキスト（`manifest.json` の `modules[].source`）。 -/
def nodes (p : Prog) : List (Node × Nat) :=
  [(.max, p.max), (.ver, p.swapped.toNat), (.f, p.body), (.cm, 0), (.taxOut, 0), (.total, 0), (.test, 0)]
  ++ (if p.over then [(.im, 0)] else []) ++ (if p.inner then [(.taxIn, 0)] else [])

/-- `function_edges`（1178 行）。定数は `constants::fold_saving` が値に置き換えた後で、比較は `Binary` なので、どちらも辺がない。 -/
def callees : Use → List Node
  | .const | .order => [] | .method => [.cm] | .tax => [.total] | .f => [.f]

def calls (p : Prog) : List (Node × Node) :=
  (callees p.tU).map (.test, ·) ++ (callees p.fU).map (.f, ·) ++ [(.total, if p.inner then .taxIn else .taxOut)]

/-- `dispatch_graph`（608 行）: class のメソッドを呼ぶ辺に、同じ名前の instance のメソッドへの辺を足す。 -/
def edges (p : Prog) : List (Node × Node) :=
  calls p ++ (if p.over then (calls p).filterMap fun (x, t) => if t = .cm then some (x, .im) else none else [])

/-- 辺を逆にたどって `seeds` からテストに届くか（この大きさのグラフでは 4 段で足りる）。 -/
def reaches (es : List (Node × Node)) : Nat → List Node → Bool
  | 0, seen => seen.contains .test
  | n + 1, seen => seen.contains .test || reaches es n (seen ++ (es.filter fun (_, t) => seen.contains t).map (·.1))

/-! ### 今の規則と、直した規則 -/

/-- `b` のノードのうち、`h` に同じテキストのモジュールがないもの。 -/
def changed (b h : Prog) : List Node := ((nodes b).filter fun x => !(nodes h).contains x).map (·.1)

/-- `affected_tests`（640〜723 行）: head の変わったノードから head のグラフをたどる。base にしかないノードは、テストが直接呼ぶときだけ数える。 -/
def selected (b h : Prog) : Bool :=
  reaches (edges h) 4 (changed h b)
  || (calls b).any fun (x, t) => x = .test && (nodes b).any (·.1 = t) && !(nodes h).any (·.1 = t)

/-- 直した規則: 定数か型の宣言が違えば全テスト。そうでなければ、base と head のグラフを別々にたどる。 -/
def fixed (b h : Prog) : Bool :=
  b.max ≠ h.max || b.swapped ≠ h.swapped || reaches (edges h) 4 (changed h b) || reaches (edges b) 4 (changed b h)

/-! ### 反例: 値が変わるのに、テストが選ばれない -/

def p0 : Prog := { tU := .const, fU := .const, over := true, inner := true }

theorem const_missed : value p0 ≠ value { p0 with max := 5 } ∧ selected p0 { p0 with max := 5 } = false := by decide

theorem type_missed : let p := { p0 with tU := .order }
    value p ≠ value { p with swapped := true } ∧ selected p { p with swapped := true } = false := by decide

theorem override_missed : let p := { p0 with tU := .method }
    value p ≠ value { p with over := false } ∧ selected p { p with over := false } = false := by decide

theorem hiding_module_missed : let p := { p0 with tU := .tax }
    value p ≠ value { p with inner := false } ∧ selected p { p with inner := false } = false := by decide

/-! ### 直した規則は、このモデルのすべてのプログラムと、編集のすべての組み合わせで、値の変わるテストを選ぶ -/

def uses : List Use := [.const, .order, .method, .tax, .f]
def bools : List Bool := [true, false]
def bases : List Prog := uses.flatMap fun tU => uses.flatMap fun fU => bools.flatMap fun over => bools.map fun inner => { tU, fU, over, inner }
def edits (b : Prog) : List Prog :=
  bools.flatMap fun over => bools.flatMap fun inner => [10, 5].flatMap fun max => bools.flatMap fun swapped => [0, 1].map fun body =>
    { b with over, inner, max, swapped, body }

set_option maxRecDepth 100000 in
theorem fixed_selects : (bases.all fun b => (edits b).all fun h => value b = value h || fixed b h) = true := by decide

/-- 定数も型も変えない編集では、直した規則も、変更に届かないテストを選ばない。 -/
theorem still_selective : fixed p0 { p0 with body := 1, over := false, inner := false } = false := by decide

#eval (bases.length, (bases.map fun b => (edits b).length).sum,
  (bases.map fun b => ((edits b).filter fun h => value b ≠ value h).length).sum,
  (bases.map fun b => ((edits b).filter fun h => value b ≠ value h && !selected b h).length).sum)
```
