# GB35 付録: 丸めた中間値で整数の商を決める 2 つの規則と、直した規則のモデル

A の `written` は、`Math.floor_div` の今の計算です。`2.5 / 0.7` で、床の 3 ではなく 2 を返します（`one_too_small`）。直した `repaired` は、同じ組で 3 を返し、有効桁 5 ビットの組では一度も誤りません（`five_bits`）。どの有効桁でも、丸めた商が整数になったときの判定は正しくなります（`decision`）。
B の `half` は、`Math.ieee_remainder` が比較に使う、除数の半分を丸めた値です。`6u` を `11u` で割った余りが -5 ではなく 6 になります（`not_nearest`）。誤る組は `wrong_iff` のとおりで、直した判定はどの組でも最も近い商を選びます（`nearest`）。
A も B も、正の `x` と `y` だけを扱います。Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 倍精度の正の値を、最小の刻みの整数倍で表す。行番号は HEAD `53d32133` のもの。

### A. `tz_math_floor_div_f64`（`src/runtime/math_ext.c:340-355`）の、`0 < y ≤ x` の場合
参照する意味: 「床除算商 $\lfloor x / y \rfloor$」。自然数の `x / y` がその値になる。 -/

/-- `n / d`（`0 < d ≤ n`）を、有効桁 `p` ビットへ最近接偶数で丸めた値。分子と分母の組で表す。 -/
def rnd (p n d : Nat) : Nat × Nat :=
  let e := Nat.log2 (n / d)                 -- 2^e ≤ n/d < 2^(e+1)。結果の刻みは 2^(e+1-p)
  let num := n * 2 ^ (p - 1 - e)
  let den := d * 2 ^ (e + 1 - p)
  let m := num / den
  let twice := 2 * (num % den)
  let m := if twice > den ∨ twice = den ∧ m % 2 = 1 then m + 1 else m
  (m * 2 ^ (e + 1 - p), 2 ^ (p - 1 - e))

/-- 今の計算。347 行の `fmod` は厳密なので `x % y`。348 行の引き算と割り算は、それぞれ丸められる。 -/
def written (p x y : Nat) : Nat :=
  let q := rnd p (rnd p (x - x % y) 1).1 y
  q.1 / q.2                                 -- 354 行の `floor`

/-- 直した計算。`x / y` を 1 回だけ丸める。それが整数になったときだけ、剰余が除数の半分より大きければ 1 を引く。 -/
def repaired (p x y : Nat) : Nat :=
  let q := rnd p x y
  if q.1 % q.2 = 0 ∧ 2 * (x % y) > y then q.1 / q.2 - 1 else q.1 / q.2

/-- `2.5 / 0.7`。刻みを `2^-53` にすると、`2.5` は 22517998136852480、`0.7` は 6305039478318694 になる。 -/
theorem one_too_small :
    written 53 22517998136852480 6305039478318694 = 2 ∧
    repaired 53 22517998136852480 6305039478318694 = 3 ∧
    22517998136852480 / 6305039478318694 = 3 := by decide

/-- 有効桁 5 ビットの値の組のうち、商が 1 以上 2^5 未満のもの 1,160 個で、`div` が床と違う値を返す個数。 -/
def wrong (div : Nat → Nat → Nat → Nat) : Nat :=
  ((List.range 5).flatMap fun e => (List.range 16).flatMap fun i => (List.range 16).filter fun j =>
    let x := (16 + i) * 2 ^ e; let y := 16 + j
    x ≥ y && div 5 x y != x / y).length
theorem five_bits : wrong written = 33 ∧ wrong repaired = 0 := by decide

/-- 丸めた商が整数 `n` なら、厳密な商は `n` から 1/2 以内にある。床は `n` か `n - 1` で、剰余がどちらかを決める。
商の端数がちょうど 1/2 の場合（`tie` の否定）は、商が整数へ丸められることがないので起きない。 -/
theorem decision (x y n : Nat) (hy : 0 < y) (low : (2 * n - 1) * y ≤ 2 * x) (high : 2 * x ≤ (2 * n + 1) * y)
    (tie : 2 * (x % y) ≠ y) : x / y = if 2 * (x % y) > y then n - 1 else n := by
  have h := Nat.div_add_mod x y
  have r := Nat.mod_lt x hy
  generalize x / y = f at *
  generalize x % y = m at *
  have a : f ≤ n := by
    apply Nat.le_of_not_lt; intro c
    have := Nat.mul_le_mul_left y (show n + 1 ≤ f from c)
    grind
  have b : n ≤ f + 1 := by
    apply Nat.le_of_not_lt; intro c
    have := Nat.mul_le_mul_right y (show 2 * f + 3 ≤ 2 * n - 1 by omega)
    grind
  obtain rfl | rfl : n = f ∨ n = f + 1 := by omega
  all_goals split <;> grind

/-! ### B. `tz_math_ieee_remainder_f64` の 194-205 行（`x` の指数が `y` の指数より 1 小さい場合）
参照する意味: 「最近接偶数整数商に基づく IEEE 754 `remainder`」。
非正規化数の値 `a * 2^-1074` を、整数 `a` で表す。f32 の 268-278 行も同じ形で、刻みは `2^-149` になる。 -/

/-- 199 行の `0.5 * ay`。`b` が奇数なら 2 つの整数の中央なので、偶数へ丸められる。 -/
def half (b : Nat) : Nat := if b % 4 = 3 then b / 2 + 1 else b / 2

/-- 199-204 行。`up` は、商を 0 ではなく 1 にするかの判定。 -/
def remainder (up : Bool) (a b : Int) : Int := if up then a - b else a

/-- `6u` を `11u` で割った余り。今は商を 0 にして 6 を返す。商が 1 の余り -5 の方が 0 に近い。 -/
theorem not_nearest : remainder (6 > half 11) 6 11 = 6 ∧ remainder (6 + 6 > 11) 6 11 = -5 := by decide

/-- 判定が誤るのは、`b` を 4 で割った余りが 3 で、`a` が `b` の半分のすぐ上のときだけである。 -/
theorem wrong_iff (a b : Nat) : (a > half b) ≠ (a + a > b) ↔ b % 4 = 3 ∧ 2 * a = b + 1 := by
  unfold half; split <;> simp only [ne_eq, eq_iff_iff] <;> omega

/-- 直した判定の余り `r` は、どの `a < b` でも `|r| ≤ b / 2` で、中央では商 0（偶数）を選ぶ。 -/
theorem nearest (a b : Nat) (h : a < b) :
    2 * (remainder (a + a > b) a b).natAbs ≤ b ∧ (2 * a = b → remainder (a + a > b) a b = a) := by
  unfold remainder; split <;> simp_all <;> omega
```
