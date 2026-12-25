# GB40 付録: ピボットを 0 とみなす判定の、有理数の 2 次のモデル

`std/Linalg.tz` の LU 分解と判定（行番号は HEAD `53d32133` のもの）を、2 次の行列と有理数で写したモデルです。丸めがないので、誤りはすべて判定の規則から生じます。`singularNow` が今の判定、`singularNew` が直した `solve` の判定です。`diag_rejected` は、`diag(big, 1)` の `big` が 2^51 以上なら、今の判定が必ず誤ることを示します。`now_wrong` と `new_right` は、要素が 0、±1、±2^60 の 625 個を調べます。`lost_scale` は、直した判定が行と列の単位によらないことの証明です。Lean 4.37.1 で確かめました。

```lean
abbrev Q := Rat
def ab (x : Q) : Q := if x < 0 then -x else x
def eps : Q := 1 / 2 ^ 52
/-- 2 次の行列 `[[a, b], [c, d]]` -/
structure M where
  (a b c d : Q)
  deriving DecidableEq, Repr

def M.det (m : M) : Q := m.a * m.d - m.b * m.c

/-- `lu_2d_core`（std/Linalg.tz:1754〜1778）: 列の中で絶対値が最大の行を先に置く -/
def M.pivoted (m : M) : M := if ab m.a < ab m.c then ⟨m.c, m.d, m.a, m.b⟩ else m
/-- 先に置いた行の下の要素の比 `l` と、2 番目のピボット `u` -/
def M.l (m : M) : Q := if m.a = 0 then 0 else m.c / m.a
def M.u (m : M) : Q := m.d - m.l * m.b

/-- 今の判定（2114・2115・2123 行、2455・2461 行）: しきい値は `eps * n * max|A|` -/
def singularNow (m : M) : Bool :=
  let p := m.pivoted
  let tol := eps * 2 * max (max (ab m.a) (ab m.b)) (max (ab m.c) (ab m.d))
  ab p.a ≤ tol || ab p.u ≤ tol

/-- 直した判定（`solve`）: `k` 番目のピボットを `4 * n * eps * (|L| |U|)[k, k]` と比べる -/
def singularNew (m : M) : Bool :=
  let p := m.pivoted
  p.a = 0 || ab p.u ≤ 8 * eps * (ab (p.l * p.b) + ab p.u)

/-- `diag(big, 1)` の行列式は `big`。`big` が 2^51 以上なら、今の判定は特異と答える -/
theorem diag_rejected (big : Q) (h : 2 ^ 51 ≤ big) :
    singularNow ⟨big, 0, 0, 1⟩ = true ∧ M.det ⟨big, 0, 0, 1⟩ = big := by
  constructor
  · have : (0 : Q) < big := by grind
    simp [singularNow, M.pivoted, M.u, M.l, ab, eps]
    grind
  · simp only [M.det]; grind

def entries : List Q := [0, 1, -1, 2 ^ 60, -2 ^ 60]
def all : List M := entries.flatMap fun a => entries.flatMap fun b => entries.flatMap fun c => entries.map fun d => ⟨a, b, c, d⟩

theorem now_wrong : (all.filter fun m => m.det ≠ 0).length = 496 ∧
    (all.filter fun m => m.det ≠ 0 ∧ singularNow m).length = 272 := by decide +kernel

theorem new_right : all.all (fun m => singularNew m == decide (m.det = 0)) = true := by decide +kernel

theorem ab_scale (k x : Q) (hk : 0 < k) : ab (k * x) = k * ab x := by
  unfold ab
  by_cases hx : x < 0
  · have : k * x < 0 := by
      have := Rat.mul_pos hk (show (0 : Q) < -x by grind)
      grind
    simp [hx, this]; grind
  · have : ¬ k * x < 0 := by
      have := Rat.mul_nonneg (Rat.le_of_lt hk) (show (0 : Q) ≤ x by grind)
      grind
    simp [hx, this]

/-- 2 番目のピボットの判定。行と列に正の数を掛けても、ピボットの順が同じなら変わらない -/
def lost (a b c d : Q) : Prop := ab (d - c / a * b) ≤ 8 * eps * (ab (c / a * b) + ab (d - c / a * b))

theorem lost_scale (a b c d r₁ r₂ c₁ c₂ : Q) (ha : a ≠ 0) (h₁ : 0 < r₁) (h₂ : 0 < r₂) (h₃ : 0 < c₁) (h₄ : 0 < c₂) :
    lost (r₁ * a * c₁) (r₁ * b * c₂) (r₂ * c * c₁) (r₂ * d * c₂) ↔ lost a b c d := by
  have hk : 0 < r₂ * c₂ := Rat.mul_pos h₂ h₄
  have e : r₂ * c * c₁ / (r₁ * a * c₁) * (r₁ * b * c₂) = (r₂ * c₂) * (c / a * b) := by
    have : r₁ ≠ 0 := by grind
    have : c₁ ≠ 0 := by grind
    grind
  have f : r₂ * d * c₂ - (r₂ * c₂) * (c / a * b) = (r₂ * c₂) * (d - c / a * b) := by grind
  unfold lost
  rw [e, f, ab_scale _ _ hk, ab_scale _ _ hk]
  have g : 8 * eps * (r₂ * c₂ * ab (c / a * b) + r₂ * c₂ * ab (d - c / a * b)) = r₂ * c₂ * (8 * eps * (ab (c / a * b) + ab (d - c / a * b))) := by grind
  rw [g]
  generalize 8 * eps * (ab (c / a * b) + ab (d - c / a * b)) = y
  generalize ab (d - c / a * b) = x
  constructor
  · intro h
    by_cases hxy : x ≤ y
    · exact hxy
    · have := Rat.mul_pos hk (show 0 < x - y by grind)
      grind
  · intro h
    have := Rat.mul_nonneg (Rat.le_of_lt hk) (show 0 ≤ y - x by grind)
    grind
```
