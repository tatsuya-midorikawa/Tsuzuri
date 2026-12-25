# GD40 付録: 固有ベクトルの後退代入と判別式を、行列の大きさを変えて比べるモデル

`std/Linalg.tz` の `schur_to_eigen` の計算を、2 行 2 列の行列について有理数で写しました。丸めがないので、結果の違いは計算の規則だけから生じます。
今の規則 `now` は、`[[1, 2], [0, 3]]` を `2^-53` より小さい `s` で縮めると、固有ベクトルの成分 `w[0]` として、1 ではなく `-2 s / eps` を返します（`now_small`）。`s = 1e-17` では `-0.0900` で、長さを 1 にそろえると、実行結果の `(-0.0897, 0.9960)` になります。
直した規則 `fixed` は、すべての正の `s` で、元の行列と同じ値を返します（`fixed_scale`）。`disc_leaves_the_range` は、判別式が `f64` の範囲を出る例です。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! `schur_to_eigen` の後退代入を、上三角の `[[a, b], [0, d]]` の 2 番目の固有値 `d` について写したもの。
値は有理数で、丸めない。`w[1] = 1` に対する `w[0]` を求める。固有ベクトルの正しい値は `-b / (a - d)`。
行番号は HEAD `53d32133` の `std/Linalg.tz` のもの。 -/

def eps : Rat := 1 / 2 ^ 52
def abs (x : Rat) : Rat := if x < 0 then -x else x
def larger (x y : Rat) : Rat := if x < y then y else x
/-- `max_abs_slice` -/
def size (a b d : Rat) : Rat := larger (abs a) (larger (abs b) (abs d))

/-- 3845〜3847 行: `denom = a - d`。`smin` より小さければ `smin` に置き換えて、`-b` を割る -/
def solve (smin a b d : Rat) : Rat := -b / (if abs (a - d) < smin then smin else a - d)

/-- 今の規則。3738 行で `T` を元の大きさに戻し、3753 行の `smin` は `eps * (larger |T| 1)` -/
def now (a b d : Rat) : Rat := solve (eps * larger (size a b d) 1) a b d

/-- 直した規則。`T / scale` のまま解き、`smin` は `eps * |T / scale| = eps` -/
def fixed (a b d : Rat) : Rat :=
  let m := size a b d
  solve eps (a / m) (b / m) (d / m)

/-- `A = [[1, 2], [0, 3]]` の、固有値 3 のベクトルは `(1, 1)`。今の規則は、`A` だけで正しい -/
theorem now_on_A : now 1 2 3 = 1 := by decide +kernel

/-- `s` 倍した行列の固有ベクトルは変わらないが、`s < 2^-53` では、今の規則の `w[0]` は `-2 s / eps` になる。符号も逆 -/
theorem now_small (s : Rat) (h0 : 0 < s) (h1 : s < 1 / 2 ^ 53) : now (s * 1) (s * 2) (s * 3) = -(2 * s) / eps := by
  have hs : size (s * 1) (s * 2) (s * 3) = 3 * s := by simp only [size, larger, abs]; grind
  have hm : larger (3 * s) 1 = 1 := by simp only [larger]; grind
  have hd : abs (s * 1 - s * 3) = 2 * s := by simp only [abs]; grind
  have he : 2 * s < eps * 1 := by simp only [eps]; grind
  simp only [now, solve, hs, hm, hd, he, ite_true]; grind

theorem size_scale (s a b d : Rat) (h : 0 < s) : size (s * a) (s * b) (s * d) = s * size a b d := by
  have ha (x : Rat) : abs (s * x) = s * abs x := by
    have : s * x < 0 ↔ x < 0 := by
      constructor
      · intro hx; exact Rat.not_le.mp fun hn => by have := Rat.mul_nonneg (Rat.le_of_lt h) hn; grind
      · intro hx; have := Rat.mul_pos h (show 0 < -x by grind); grind
    simp only [abs, this]; grind
  have hm (x y : Rat) : larger (s * x) (s * y) = s * larger x y := by
    have : s * x < s * y ↔ x < y := Rat.mul_lt_mul_left h
    simp only [larger, this]; grind
  simp only [size, ha, hm]

/-- 直した規則は、すべての `s > 0` と、すべての上三角の行列で、`A` と `s A` に同じベクトルを返す -/
theorem fixed_scale (s a b d : Rat) (h : 0 < s) : fixed (s * a) (s * b) (s * d) = fixed a b d := by
  have hq (x m : Rat) : s * x / (s * m) = x / m := by
    by_cases hm : m = 0
    · subst hm; simp [Rat.div_def]
    · grind
  simp only [fixed, size_scale s a b d h, hq]

/-- 2x2 のブロックの判別式（3764 行）。`B = [[0, -1], [1, 0]]` の `s` 倍では、正しい虚部 `s` を `sqrt (-disc)` で求める -/
def disc (a b c d : Rat) : Rat := (a - d) / 2 * ((a - d) / 2) + b * c

/-- `T` を元の大きさに戻すと、`-disc` は、`s = 1e200` では `f64` の最大値を超え、`1e-200` では最小の正の数の半分に届かず 0 になる -/
theorem disc_leaves_the_range :
    2 ^ 1024 ≤ -disc 0 (-10 ^ 200) (10 ^ 200) 0 ∧
    -disc 0 (-(1 / 10 ^ 200)) (1 / 10 ^ 200) 0 < 1 / 2 ^ 1075 := by decide +kernel

/-- `T / scale` の判別式は、どちらでも -1 -/
theorem disc_scaled (s : Rat) (h : 0 < s) : disc (0 / s) (-s / s) (s / s) (0 / s) = -1 := by
  simp only [disc]; grind
```
