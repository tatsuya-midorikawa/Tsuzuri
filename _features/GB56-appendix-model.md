# GB56 付録: 単調減少の `bins` での `digitize` のモデル

`digitize` の減少の枝と、`np.digitize` の規則を写したモデルです（行番号は HEAD `53d32133` のもの）。`now_wrong` と `now_wrong_right` が反例で、`fixed_eq_spec` は、直した規則がどの長さの `bins` でも定義と一致することを示します。Lean 4.37.1 で確かめました。

```lean
/-- 整列済みの列 `a` での `searchsorted` の結果（std/tensor/07-sorting-and-sets.part:160）。`Left` は `x` より小さい要素の数 -/
def left (a : List Int) (x : Int) : Nat := a.countP (· < x)
/-- `Right` は `x` 以下の要素の数 -/
def right (a : List Int) (x : Int) : Nat := a.countP (· ≤ x)

/-- 今の規則（std/tensor/06-cumulative-and-statistics.part:753-756）。`r` は引数 `right` -/
def now (r : Bool) (bins : List Int) (x : Int) : Nat :=
  bins.length - (if r then right bins.reverse x else left bins.reverse x)
/-- 直した規則: 単調増加の枝（750 行）と同じ側を使う -/
def fixed (r : Bool) (bins : List Int) (x : Int) : Nat :=
  bins.length - (if r then left bins.reverse x else right bins.reverse x)

/-- `np.digitize` の定義。単調減少の `bins` では、`right = false` は `bins[i-1] > x >= bins[i]`、
    `right = true` は `bins[i-1] >= x > bins[i]` を満たす `i`。先頭から続く、`x` より大きい（以上の）境界の数に等しい -/
def spec (r : Bool) (bins : List Int) (x : Int) : Nat :=
  bins.countP (fun b => if r then x ≤ b else x < b)

/-- 反例: 値 90 は、90 点以上の区間 0 ではなく 1 になる -/
theorem now_wrong : now false [90, 80, 70, 60] 90 = 1 ∧ spec false [90, 80, 70, 60] 90 = 0 := by decide
theorem now_wrong_right : now true [90, 80, 70, 60] 90 = 0 ∧ spec true [90, 80, 70, 60] 90 = 1 := by decide

/-- 直した規則は、どの長さの `bins` とどの `x` でも定義と一致する -/
theorem fixed_eq_spec (r : Bool) (bins : List Int) (x : Int) : fixed r bins x = spec r bins x := by
  cases r <;> simp only [fixed, spec, left, right, List.countP_reverse, ite_true, ite_false, Bool.false_eq_true]
  all_goals
    induction bins with
    | nil => simp
    | cons b bs ih =>
      have h1 := List.countP_le_length (p := fun b => decide (b ≤ x)) (l := bs)
      have h2 := List.countP_le_length (p := fun b => decide (b < x)) (l := bs)
      simp only [List.countP_cons, List.length_cons, decide_eq_true_eq] at ih h1 h2 ⊢
      split <;> split <;> omega

/-- 減少の枝の今の規則は、境界に等しい値がないときだけ定義と一致する（長さ 3、境界 0〜3、値 -1〜4 の全部。
    3 つとも同じ `bins` は、実装では増加の枝を通るので、この枝の規則だけについての主張になる） -/
theorem now_wrong_iff_edge : ∀ r : Bool, ∀ a ∈ [0, 1, 2, 3], ∀ b ∈ [0, 1, 2, 3], ∀ c ∈ [0, 1, 2, 3],
    ∀ x ∈ [-1, 0, 1, 2, 3, 4], a ≥ b → b ≥ c →
      (now r [a, b, c] x ≠ spec r [a, b, c] x ↔ x ∈ [a, b, c]) := by decide
```
