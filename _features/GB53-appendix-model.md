# GB53 付録: NaN を含むキーの比較のモデル

成分を 0・1・2・NaN の 4 値にしたモデルで、今の比較が整列に必要な性質（狭義弱順序）を満たさないこと（`now_first`・`now_last`・`tie_is_not_transitive`）と、直した比較が満たすこと（`fixed_first`・`fixed_last`）を示します。`sort_by_now` は本文の B の実際の結果、`small_vec_cycle` は E の循環、`bsearch_now` は D の誤りと同じです。行番号は HEAD `53d32133` のものです。

```lean
/-! NaN を含むキーの比較（HEAD 53d32133）。成分は 0・1・2 と NaN（3 で表す）。
`eq`・`lt` は仕様の意味（`docs/language/01-overview-and-declarations.md` 1620 行の辞書式順序。最初に等しくない成分が結果を決め、NaN なら false）。 -/
abbrev Num := Fin 4
def nan : Num := 3
abbrev Key := Num × Num

def eqN (a b : Num) : Bool := a != nan && a == b
def ltN (a b : Num) : Bool := a != nan && b != nan && decide (a < b)
def eq (x y : Key) : Bool := eqN x.1 y.1 && eqN x.2 y.2
def lt (x y : Key) : Bool := if eqN x.1 y.1 then ltN x.2 y.2 else ltN x.1 y.1

/-! ## 今の規則: `lt` を先に調べ、決まらないときだけ NaN を見る -/
/-- `priority_lt`（std/PriorityQueue.tz:18-19）と、`ordering` が負になる条件（std/Vec.tz:1097-1103） -/
def nanFirst (x y : Key) : Bool := lt x y || (!lt y x && !eq x x && eq y y)
/-- `key_takes_right`（std/Array.tz:1925-1928、昇順）で `x` が `y` より先になる条件 -/
def nanLast (x y : Key) : Bool := lt x y || (!eq y y && eq x x && !lt y x)

/-! ## 直した規則: 自分自身と等しいかを先に調べる -/
def nanFirst' (x y : Key) : Bool := eq y y && (!eq x x || lt x y)
def nanLast' (x y : Key) : Bool := eq x x && (!eq y y || lt x y)

/-- 整列とヒープが必要とする性質（狭義弱順序）: 非反射、推移的、「どちらも先でない」も推移的 -/
def weakOrderOn (keys : List Key) (before : Key → Key → Bool) : Bool :=
  let tie x y := !before x y && !before y x
  keys.all fun x => !before x x && keys.all fun y => keys.all fun z =>
    (!(before x y && before y z) || before x z) && (!(tie x y && tie y z) || tie x z)

def keys : List Key := [0, 1, nan].flatMap fun a => [0, 1, nan].map fun b => (a, b)

theorem now_first : weakOrderOn keys nanFirst = false := by decide
theorem now_last : weakOrderOn keys nanLast = false := by decide
set_option maxRecDepth 20000 in
theorem fixed_first : weakOrderOn keys nanFirst' = true := by decide
set_option maxRecDepth 20000 in
theorem fixed_last : weakOrderOn keys nanLast' = true := by decide

/-- 反例の核: `(0, nan)` と `(nan, 0)`、`(nan, 0)` と `(1, nan)` は「どちらも先でない」のに、`(0, nan) < (1, nan)` -/
theorem tie_is_not_transitive :
    (nanLast (0, nan) (nan, 0) || nanLast (nan, 0) (0, nan) || nanLast (nan, 0) (1, nan) || nanLast (1, nan) (nan, 0)) = false
    ∧ nanLast (0, nan) (1, nan) = true := by decide

/-- 長さ 16 以下の配列の整列（src/llvm_bulk.rs:2409 `stable_array_sort` の挿入ソート） -/
def insertKey (before : Key → Key → Bool) (k : Key) : List Key → List Key   -- 引数のリストは後ろから前の順
  | [] => [k]
  | p :: rest => if before k p then p :: insertKey before k rest else k :: p :: rest
def sorted (before : Key → Key → Bool) (xs : List Key) : List Key :=
  (xs.foldl (fun done k => insertKey before k done) []).reverse

theorem sort_by_now : sorted nanLast [(nan, 0), (2, 0), (0, nan), (1, 0)] = [(2, 0), (nan, 0), (0, nan), (1, 0)] := by decide
theorem sort_by_fixed : sorted nanLast' [(nan, 0), (2, 0), (0, nan), (1, 0)] = [(1, 0), (2, 0), (nan, 0), (0, nan)] := by decide

/-- キーが 1 つの浮動小数点数のときは、直しても結果が変わらない -/
theorem plain_numbers_unchanged : ∀ a b : Num,
    (ltN a b || (!ltN b a && !eqN a a && eqN b b)) = (eqN b b && (!eqN a a || ltN a b)) := by decide

/-! ## `SmallVec` の `slices_lt`（std/SmallVec.tz:26-39）と、配列の比較（src/llvm_compare.rs:37-57） -/
def slicesLt : List Num → List Num → Bool
  | a :: l, b :: r => if ltN a b then true else if ltN b a then false else slicesLt l r
  | [], _ :: _ => true
  | _, _ => false
def arrayLt : List Num → List Num → Bool
  | a :: l, b :: r => if eqN a b then arrayLt l r else ltN a b
  | [], _ :: _ => true
  | _, _ => false

theorem small_vec_cycle : slicesLt [2, 0] [nan, 1] ∧ slicesLt [nan, 1] [1, 2] ∧ slicesLt [1, 2] [2, 0] := by decide
theorem small_vec_le : (!slicesLt [1] [nan]) = true ∧ arrayLt [nan] [1] = false := by decide  -- `le` は `!(slices_lt right left)`

/-! ## `Array.bsearch` の最後の判定（std/Array.tz:1347）。`v` は「`target` より小さくない最初の要素」 -/
def leN (a b : Num) : Bool := ltN a b || eqN a b
theorem bsearch_now : ltN nan 2 = false ∧ (!ltN 2 nan) = true ∧ eqN nan 2 = false := by decide
theorem bsearch_fixed : ∀ v target : Num, ltN v target = false → leN v target = eqN v target := by decide
```
