# GD41 付録: 特異なブロックの連立方程式と、シフトの 1 列目の桁落ちのモデル

GD41 の A・B・C の計算を、それぞれ最小の形で写しました。行番号は HEAD `53d32133` の `std/Linalg.tz` のものです。
A は、任意の体の上の証明です。今の規則は、特異なブロックで、右辺が何でも `(0, 0)` を返します（`cramer_zero`）。直した規則の答えは、置き換えるピボット `p` の値によらず、必ず方程式を満たします（`eliminate_solves`）。B は、再現プログラムの `projection` の反復で現れる値を 53 ビットの丸めで計算し、今の式だけが丸め誤差になることを示します。C は、桁あふれするまでの段数です。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! ### A. 固有値を共有する 2x2 のブロックの連立方程式 -/
section
variable {K : Type} [Lean.Grind.Field K]

/-- 3825〜3836 行: `[[a, b], [c, d]] * x = r` を、クラメルの公式で解く。`det` は、小さすぎるときは `smin` に置き換えた行列式 -/
def cramer (det a b c d r₀ r₁ : K) : K × K := ((d * r₀ - b * r₁) / det, (a * r₁ - c * r₀) / det)

/-- 直した規則: 絶対値が最大の要素 `a` で消去し、2 番目のピボットが小さすぎるときは `p = smin` に置き換える -/
def eliminate (p a b c r₀ r₁ : K) : K × K :=
  let y := (r₁ - c / a * r₀) / p
  ((r₀ - b * y) / a, y)

/-- ブロックが特異（`a d = b c`）で、解 `(u, v)` があるとき、クラメルの公式の分子は 2 つとも 0。右辺が何でも、答えは `(0, 0)` -/
theorem cramer_zero (det a b c d u v : K) (h : a * d = b * c) :
    cramer det a b c d (a * u + b * v) (c * u + d * v) = (0, 0) := by
  have h0 : d * (a * u + b * v) - b * (c * u + d * v) = 0 := by grind
  have h1 : a * (c * u + d * v) - c * (a * u + b * v) = 0 := by grind
  simp only [cramer, h0, h1]; grind

/-- 直した規則の答えは、同じブロックで、必ず方程式を満たす -/
theorem eliminate_solves (p a b c d u v : K) (ha : a ≠ 0) (h : a * d = b * c) :
    let x := eliminate p a b c (a * u + b * v) (c * u + d * v)
    a * x.1 + b * x.2 = a * u + b * v ∧ c * x.1 + d * x.2 = c * u + d * v := by
  have hy : (c * u + d * v) - c / a * (a * u + b * v) = 0 := by grind
  simp only [eliminate, hy]
  grind
end

/-! ### B. 1 列目の計算（3684 行）の桁落ち -/

/-- 53 bit への丸め（最近接、同点は偶数）。`q` の分母は 2 のべき乗 -/
def fl (q : Rat) : Rat :=
  let m := q.num.natAbs
  let k := m.log2 - 52
  let r := m >>> k
  let rest := m - (r <<< k)
  let up := 2 * rest > 2 ^ k || (2 * rest = 2 ^ k && r % 2 = 1)
  let n := (r + (if up && k > 0 then 1 else 0)) <<< k
  (if q.num < 0 then -(n : Int) else n : Int) / (q.den : Rat)

/-- 下の「射影行列」の 3 行 3 列のブロック。2 回目の反復の値で、対角は 1、ほかは 0 から 2e-15 以内にある -/
def h00 : Rat := 4503599627370495 / 2 ^ 52
def h01 : Rat := 1313549891316395 / 2 ^ 152
def h10 : Rat := 3377699720527863 / 2 ^ 102
def a : Rat := 2251799813685251 / 2 ^ 51
def b : Rat := -2038622118730551 / 2 ^ 100
def c : Rat := -1194197188598583 / 2 ^ 101
def d : Rat := 4503599627370497 / 2 ^ 52
/-- 右下の `[[a, b], [c, d]]` の実固有値のうち、`d` に近い方（倍精度の値） -/
def near : Rat := 4503599627370495 / 2 ^ 52

/-- 3673・3674・3684 行: `h00 * h00 + h01 * h10 - tr * h00 + det` -/
def xNow (tr det : Rat) : Rat := fl (fl (fl (fl (h00 * h00) + fl (h01 * h10)) - fl (tr * h00)) + det)
/-- 直した式: `(h00 - mid)^2 + rest + h01 * h10` -/
def xNew (mid rest : Rat) : Rat :=
  fl (fl (fl (fl (h00 - mid) * fl (h00 - mid)) + rest) + fl (h01 * h10))
def abs (x : Rat) : Rat := if x < 0 then -x else x
def exact (tr det : Rat) : Rat := h00 * h00 + h01 * h10 - tr * h00 + det

/-- 今のシフト（2 つの固有値の和と積）では、`x` の正確な値は 2^-103 未満なのに、計算した `x` は -2^-52 になる -/
theorem now_is_noise :
    xNow (fl (a + d)) (fl (fl (a * d) - fl (b * c))) = -1 / 2 ^ 52 ∧
    abs (exact (a + d) (a * d - b * c)) < 1 / 2 ^ 103 := by decide +kernel

/-- 近い方の固有値を 2 回使っても、式がそのままなら同じ -/
theorem shift_alone_is_noise :
    xNow (fl (2 * near)) (fl (near * near)) = 0 ∧ exact (2 * near) (near * near) ≠ 0 := by decide +kernel

/-- 直した式は、同じ値を 2^-52 の相対誤差で計算する -/
theorem new_is_accurate :
    abs (xNew near 0 - exact (2 * near) (near * near)) ≤ exact (2 * near) (near * near) / 2 ^ 52 := by decide +kernel

/-! ### C. 後退代入の 1 段は、`w` を `1 / smin` 倍まで大きくする（3846・3847 行） -/

/-- 対角がすべて等しい鎖では、毎段 `1 / smin` 倍になる。`f64`（`smin = 2^-52`）は 20 段、`f32`（`2^-23`）は 6 段で最大値を超える -/
theorem chain_overflows :
    ((2 ^ 52) ^ 19 < 2 ^ 1024 ∧ 2 ^ 1024 ≤ (2 ^ 52) ^ 20) ∧ ((2 ^ 23) ^ 5 < 2 ^ 128 ∧ 2 ^ 128 ≤ (2 ^ 23) ^ 6) := by
  decide +kernel
```
