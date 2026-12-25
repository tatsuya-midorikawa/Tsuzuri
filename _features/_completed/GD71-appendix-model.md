# GD71 付録: `Rational.approximate` と、0 と整数の最小値の加減算のモデル

A は、`tz_rat_approx_big` の連分数の展開です。今の規則 `now` は、12.4 と 33.36 の、分母が 8 以下の近似として 8 を返します（`now_returns_the_bound`）。
小さい範囲を全部調べると、今の規則が正しいのは整数部が分母の上限以下のときだけで、直した規則 `fixed` は必ず最良の近似を返します（`now_and_fixed`）。
B は、`n/d` と整数 `i` の和です。今の規則は、0 と最小値の和と差に $-2^{63}$ を返します（`now_returns_min`）。範囲を検査する規則は、どの幅でも仕様と同じです（`repaired`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! `Rational.approximate`（A）と、0 と整数の最小値の加減算（B）。行番号は `src/runtime/numeric.c` の、HEAD `53d32133` のもの。 -/

/-! ### A. `Rational.approximate`（`tz_rat_approx_big`、3868〜3928 行）
正の値 `num / den` を連分数に展開し、分母が `maxDen` 以下、分子が型の上限 `maxNum` 以下の近い分数を探す。 -/

inductive Rule | now | fixed

/-- 次の商のうち、分母を `maxDen` 以下に保つ最大のもの（3883 行）。最初の段だけ `q1 = 0` になる。 -/
def roomQ : Rule → (maxNum maxDen q0 q1 : Nat) → Nat
  | .now, _, maxDen, _, 0 => maxDen
  | .fixed, maxNum, _, _, 0 => maxNum      -- 直した規則。分母は 1 のままなので、`maxDen` は商を制限しない
  | _, _, maxDen, q0, q1 + 1 => (maxDen - q0) / (q1 + 1)

def dist (a b : Nat) : Nat := (a - b) + (b - a)

/-- `num / den` に、`p / q` が `p' / q'` と同じか、より近い。 -/
def Closer (num den : Nat) (x y : Nat × Nat) : Prop :=
  dist (num * x.2) (den * x.1) * y.2 ≤ dist (num * y.2) (den * y.1) * x.2
instance : Decidable (Closer num den x y) := inferInstanceAs (Decidable (_ ≤ _))

def loop (r : Rule) (maxNum maxDen num den : Nat) : (fuel p0 q0 p1 q1 r0 r1 : Nat) → Nat × Nat
  | 0, _, _, p1, q1, _, _ => (p1, q1)
  | fuel + 1, p0, q0, p1, q1, r0, r1 =>
    if r1 = 0 then (p1, max q1 1) else                                                  -- 3879・3926 行
    let a := r0 / r1
    let k := min (roomQ r maxNum maxDen q0 q1) (if p1 = 0 then maxNum else (maxNum - p0) / p1)
    if a ≤ k then loop r maxNum maxDen num den fuel p1 q1 (p0 + a * p1) (q0 + a * q1) r1 (r0 % r1) else
    let stop := if q1 = 0 then (0, 1) else (p1, q1)                                     -- 3889・3901 行
    if k = 0 then stop else
    let next := (p0 + k * p1, q0 + k * q1)
    if Closer num den stop next then stop else next                                     -- 3895〜3916 行

def approximate (r : Rule) (maxNum maxDen num den : Nat) : Nat × Nat :=
  if den * maxNum ≤ num then (maxNum, 1)                                                -- 3873 行
  else loop r maxNum maxDen num den (den + 1) 0 1 1 0 num den

/-- 仕様: 「`approximate`（Stern–Brocot 木による指定最大分母以下の最良有理近似）」 -/
def Best (maxNum maxDen num den : Nat) (x : Nat × Nat) : Prop :=
  0 < x.2 ∧ x.2 ≤ maxDen ∧ x.1 ≤ maxNum ∧
    ∀ q < maxDen + 1, 0 < q → ∀ p < maxNum + 1, Closer num den x (p, q)
instance : Decidable (Best maxNum maxDen num den x) := inferInstanceAs (Decidable (_ ∧ _))

/-- 12.4 = 62/5 と 33.36 = 834/25 の、分母が 8 以下の近似。今の規則は、どちらも 8 を返す。 -/
theorem now_returns_the_bound :
    approximate .now (2 ^ 63 - 1) 8 62 5 = (8, 1) ∧ approximate .now (2 ^ 63 - 1) 8 834 25 = (8, 1) ∧
    approximate .fixed (2 ^ 63 - 1) 8 62 5 = (62, 5) ∧ approximate .fixed (2 ^ 63 - 1) 8 834 25 = (267, 8) := by decide

/-- 今の規則が最良の近似を返すのは、整数部が `maxDen` 以下のときで、そのときだけ。直した規則は必ず返す。 -/
theorem now_and_fixed : ∀ num < 13, ∀ den ∈ [1, 2, 3, 4], ∀ maxDen ∈ [1, 2, 3, 4],
    (Best 13 maxDen num den (approximate .now 13 maxDen num den) ↔ num / den ≤ maxDen) ∧
    Best 13 maxDen num den (approximate .fixed 13 maxDen num den) := by decide +kernel

/-- 直した規則では、最初の商は制限を受けない。`q1 = 0` で止まるときの 3889 行と 3895〜3904 行は使われなくなる。 -/
theorem first_quotient_fits (h : num < den * maxNum) : num / den ≤ roomQ .fixed maxNum maxDen q0 0 :=
  Nat.le_of_lt (Nat.div_lt_of_lt_mul h)

/-- `as` の変換は 2 つの上限に同じ値を渡すので、直した規則でも変わらない。 -/
theorem conversions_unchanged : approximate .now m m num den = approximate .fixed m m num den := by
  have room : ∀ q0 q1, roomQ .now m m q0 q1 = roomQ .fixed m m q0 q1 := by intro q0 q1; cases q1 <;> rfl
  have same : ∀ fuel p0 q0 p1 q1 r0 r1,
      loop .now m m num den fuel p0 q0 p1 q1 r0 r1 = loop .fixed m m num den fuel p0 q0 p1 q1 r0 r1 := by
    intro fuel; induction fuel <;> intros <;> simp_all [loop]
  simp [approximate, same]

/-! ### B. `n/d + i`（`tz_rat64_op` の 3577〜3612 行。`r128` は `tz_rat128_op` の 3696〜3753 行）
`m` は `2^(W-1) - 1`。整数の `i` は、最小値 `-(m + 1)` にもなる。引き算は `i` の符号を変えた足し算（3578 行）。 -/

/-- W ビットの語に書いて読み直した値（`|x| ≤ m + 1` のとき）。`+2^(W-1)` は最小値になる。 -/
def word (m x : Int) : Int := if x = m + 1 then - (m + 1) else x

/-- 仕様: 「既約化後も $|n| > M_W$ または $d > M_W$ となる場合は（中略）`RationalOverflow` トラップを送出します。」 -/
def reduce (m n d : Int) : Option (Int × Int) :=
  let g : Int := n.gcd d
  if (n / g).natAbs ≤ m ∧ d / g ≤ m then some (n / g, d / g) else none

/-- `none` はオーバーフロー（状態 1）。`checked` は、直した規則の範囲検査があるか。 -/
def add (checked : Bool) (m n d i : Int) : Option (Int × Int) :=
  if n = 0 then (if checked && decide (m < i.natAbs) then none else some (word m i, 1)) -- 3579 行。範囲検査がない
  else if i = 0 then some (n, d)                                                        -- 3580 行
  else reduce m (n + i * d) d                                                           -- 3581〜3612 行

/-- `0r + i64::MIN` と `0r - i64::MIN` は、どちらも表せないはずの `-2^63` になる。 -/
theorem now_returns_min :
    add false (2 ^ 63 - 1) 0 1 (-2 ^ 63) = some (-2 ^ 63, 1) ∧ add false (2 ^ 63 - 1) 0 1 (2 ^ 63) = some (-2 ^ 63, 1) ∧
    reduce (2 ^ 63 - 1) (-2 ^ 63) 1 = none ∧ reduce (2 ^ 63 - 1) (2 ^ 63) 1 = none := by decide

/-- 直した規則は、どの幅、どの既約な `n/d`、どの整数でも仕様と同じ。 -/
theorem repaired (m n d i : Int) (hd : 0 < d) (hn : n.natAbs ≤ m) (hm : d ≤ m) (hg : n.gcd d = 1)
    (hi : i.natAbs ≤ m + 1) : add true m n d i = reduce m (n + i * d) d := by
  unfold add
  split
  · next h =>
    subst h
    have : d = 1 := by simp at hg; omega
    subst this
    simp only [reduce, word]
    simp
    split <;> split <;> simp_all <;> omega
  · split
    · next h => subst h; simp [reduce, hg, hn, hm]
    · rfl
```
