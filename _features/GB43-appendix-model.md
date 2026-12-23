# GB43 付録: `...` をラベルに置き換える規則のモデル

`std/Linalg.tz` の `expand_ellipsis` と、`parse_einsum` の 1393 行（行番号は HEAD `53d32133` のもの）を写したモデルです。階数と軸の長さに制限はありません。`now_in_bounds_iff` は、今の規則のラベルの位置がすべてオペランドの形に収まるのは、そのオペランドの軸の数がブロードキャストの階数以上のときだけであることを示します。`fixed_length` と `fixed_aligned` は、直した規則で、ラベルと軸が 1 対 1 に対応し、右端がそろうことを示します。Lean 4.37.1 で確かめました。

```lean
/-- 1 つの項のラベルの列。名前のあるラベルは文字コード（0 以上）、`...` は `-1`（`parse_einsum_term`、std/Linalg.tz:1308） -/
abbrev Term := List Int

/-- `expand_ellipsis`: `...` を、`-1000` から数えて `first` 番目からの `own` 個のラベルに置き換える -/
def expand (first own : Nat) (raw : Term) : List Int :=
  raw.flatMap fun x => if x = -1 then (List.range own).map (fun b => -1000 + ((first + b : Nat) : Int)) else [x]

/-- 今の規則（1393 行）: どの項も、ブロードキャストの結果の階数 `full` 個のラベルにする -/
def now (full : Nat) (raw : Term) : List Int := expand 0 full raw
/-- 直した規則: その項のオペランドが `...` に使う軸の数 `own` 個のラベルにし、右端をそろえる -/
def fixed (full own : Nat) (raw : Term) : List Int := expand (full - own) own raw

/-- `...` がちょうど 1 つある項のラベルの数 -/
theorem expand_length (first own : Nat) (raw : Term) (h : raw.count (-1) = 1) :
    (expand first own raw).length = raw.length - 1 + own := by
  have key : ∀ r : Term, (expand first own r).length + r.count (-1) = r.length + r.count (-1) * own := by
    intro r
    induction r with
    | nil => simp [expand]
    | cons x xs ih =>
      simp only [expand, List.flatMap_cons, List.length_append] at ih ⊢
      by_cases hx : x = -1
      · simp [hx, Nat.add_mul] at ih ⊢; omega
      · simp [hx] at ih ⊢; omega
  have := key raw
  have hpos : 0 < raw.length := by
    cases raw with
    | nil => simp at h
    | cons _ _ => simp
  rw [h] at this; omega

/-- オペランドの形の長さは、名前のあるラベルの数と `own` の和（1377 行）。
今の規則のラベルの位置がすべて形の中にあるのは、`full ≤ own` のとき、つまり階数がそろっているときだけ -/
theorem now_in_bounds_iff (full own : Nat) (raw : Term) (shape : List Nat) (h : raw.count (-1) = 1)
    (hs : shape.length = raw.length - 1 + own) (hf : 0 < full) :
    (∀ ax, ax < (now full raw).length → ax < shape.length) ↔ full ≤ own := by
  have hl : (now full raw).length = raw.length - 1 + full := expand_length 0 full raw h
  constructor
  · intro H
    have := H ((now full raw).length - 1) (by omega)
    omega
  · intro _ ax hax; omega

/-- 直した規則では、ラベルと軸が 1 対 1 に対応する -/
theorem fixed_length (full own : Nat) (raw : Term) (shape : List Nat) (h : raw.count (-1) = 1)
    (hs : shape.length = raw.length - 1 + own) : (fixed full own raw).length = shape.length := by
  rw [hs]; exact expand_length _ _ raw h

/-- 直した規則では、`...` の右から `k + 1` 番目の軸が、どのオペランドでも同じラベル `-1000 + (full - 1 - k)` になる -/
theorem fixed_aligned (full own k : Nat) (hk : k < own) (ho : own ≤ full) :
    (fixed full own [-1])[own - 1 - k]? = some (-1000 + ((full - 1 - k : Nat) : Int)) := by
  have : own - 1 - k < own := by omega
  simp [fixed, expand, this]
  omega

/-- `"...i,...i->..."` に `[3, 2]` と `[2]` を渡す例。`i` の文字コードは 105 -/
def term : Term := [-1, 105]
theorem example_now : now 1 term = [-1000, 105] ∧ ([2] : List Nat)[1]? = none := by decide
theorem example_fixed : fixed 1 1 term = [-1000, 105] ∧ fixed 1 0 term = [105] := by decide
```
