# GD50 付録: コンパニオン行列の、小さい副対角要素を消す判定のモデル

`Polynomial.roots` のコンパニオン行列を作り、最大の絶対値で割り、Hessenberg 行列に変換して、`std/Linalg.tz` の最初の消去をするまでを、有理数で正確に計算します。今の規則 `now` は、`x^2 = 10^-18`・`x^3 = 8 * 10^15`・`x^4 = 10^16` の根を決める要素を消し、固有値をすべて 0 にします（`now_erases`）。丸めがなくても起きるので、判定そのものの誤りです。
直した規則 `fixed` は、平衡化した行列から何も消しません（`fixed_keeps`）。平衡化だけでは足りず、`(x - 1)(x - 10^40)` には、隣の要素との積を見る判定も必要です（`balance_is_not_enough`）。
丸め誤差（GD50 の原因 1）と、収束のための条件（`tiny` と `local_iter`）は写していません。Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! `x^n + c[n-1] x^(n-1) + .. + c[0]` のコンパニオン行列を、`Linalg.eig` の最初の消去まで、有理数で正確に計算する。
行番号は HEAD `53d32133` のもの。QR 反復と丸めは写していない。ここで失われる情報は、演算の丸めではなく、判定が消したものである。 -/

abbrev Mat := Array Rat                                 -- `n * n` 個。行 `i`・列 `j` は `i * n + j`
def eps : Rat := 1 / 2 ^ 52                             -- `f64` のマシンイプシロン
def abs (q : Rat) : Rat := if q < 0 then -q else q
def sum (xs : List Rat) : Rat := xs.foldl (· + ·) 0
def make (n : Nat) (f : Nat → Nat → Rat) : Mat := ((List.range (n * n)).map fun e => f (e / n) (e % n)).toArray
def at' (n : Nat) (a : Mat) (i j : Nat) : Rat := a.getD (i * n + j) 0

/-- `std/Polynomial.tz:395-400`。`c` は最高次の 1 を除いた係数（昇べき）。 -/
def companion (c : List Rat) : Mat :=
  let n := c.length
  make n fun i j => if j == 0 then -(c.getD (n - 1 - i) 0) else if j == i + 1 then 1 else 0

/-- `std/Linalg.tz:3601` と `3609`。最大の絶対値で割る。 -/
def scaled (a : Mat) : Mat :=
  let top := a.toList.foldl (fun m x => max m (abs x)) 0
  a.map (· / top)

/-- `std/Linalg.tz:3547-3588` の `k` 番目の反射。列に 0 でない要素が 1 つだけの行列（`x^n = c` と、次数 2）に限る。
そのとき列の長さは有理数で、反射は `v` の長さによらず `I - 2 v v^T / (v^T v)` と書ける。 -/
def reflect (n : Nat) (h : Mat) (k : Nat) : Mat :=
  let rows := (List.range n).filter (· > k)
  let sigma := sum (rows.map fun i => abs (at' n h i k))
  if sigma == 0 then h else
  let v (i : Nat) := if i ≤ k then 0 else if i == k + 1 then
    at' n h i k + (if at' n h i k ≥ 0 then sigma else -sigma) else at' n h i k
  let vv := sum (rows.map fun i => v i * v i)
  let left := make n fun i j => at' n h i j - 2 * v i * sum (rows.map fun r => v r * at' n h r j) / vv
  make n fun i j => at' n left i j - 2 * v j * sum (rows.map fun r => at' n left i r * v r) / vv

def hessenberg (n : Nat) (a : Mat) : Mat := (List.range (n - 2)).foldl (reflect n) a

/-! ### 消去の判定 -/

inductive Rule | now | fixed

/-- 副対角要素 `t[i][i-1]` を 0 とみなすか。`now` は `std/Linalg.tz:3621-3623`、`fixed` は直した規則。 -/
def Rule.drops (r : Rule) (n : Nat) (t : Mat) (i : Nat) : Bool :=
  let upper := abs (at' n t (i - 1) (i - 1)); let lower := abs (at' n t i i)
  let below := abs (at' n t i (i - 1)); let above := abs (at' n t (i - 1) i)
  match r with
  | .now => decide (below ≤ if upper + lower > 0 then eps * (upper + lower) else eps)
  | .fixed =>
    let near := if upper + lower > 0 then upper + lower else
      (if i > 1 then abs (at' n t (i - 1) (i - 2)) else 0) + (if i + 1 < n then abs (at' n t (i + 1) i) else 0)
    let gap := abs (at' n t (i - 1) (i - 1) - at' n t i i)
    let wide := max lower gap + max below above
    decide (below ≤ eps * near ∧ below * above ≤ eps * (lower * gap) ∨ wide = 0)

def deflate (r : Rule) (n : Nat) (t : Mat) : Mat :=
  (List.range n).foldl (fun t i => if i > 0 && r.drops n t i then t.setIfInBounds (i * n + (i - 1)) 0 else t) t

/-- 平衡化: 行 `i` と列 `i` の対角以外の和が 2 倍以内になるように、2 のべきで `D^-1 A D` を作る（1 回の走査）。 -/
def balanceSweep (n : Nat) (a : Mat) : Mat := (List.range n).foldl (fun a i =>
  let others := (List.range n).filter (· != i)
  let c := sum (others.map fun j => abs (at' n a j i)); let r := sum (others.map fun j => abs (at' n a i j))
  if c == 0 || r == 0 then a else
  let f := (List.range 70).foldl (fun f _ =>
    if c * f < r / f / 2 then f * 2 else if c * f / 2 ≥ r / f then f / 2 else f) (1 : Rat)
  if c * f + r / f < 95 / 100 * (c + r) then
    make n fun p q => at' n a p q * (if q == i then f else 1) / (if p == i then f else 1) else a) a
def balance (n : Nat) (a : Mat) : Mat := (List.range 4).foldl (fun a _ => balanceSweep n a) a

/-- 消去の後の行列。`now` は平衡化しない。 -/
def after (r : Rule) (c : List Rat) : Mat :=
  let n := c.length; let a := companion c
  deflate r n (hessenberg n (scaled (match r with | .now => a | .fixed => balance n a)))
def before (r : Rule) (c : List Rat) : Mat :=
  let n := c.length; let a := companion c
  hessenberg n (scaled (match r with | .now => a | .fixed => balance n a))

def mul (n : Nat) (a b : Mat) : Mat := make n fun i j => sum ((List.range n).map fun k => at' n a i k * at' n b k j)
/-- `n` 乗が 0 の行列の固有値は、すべて 0 である。 -/
def nilpotent (n : Nat) (a : Mat) : Bool := ((List.range (n - 1)).foldl (fun p _ => mul n p a) a).toList.all (· == 0)

/-! ### 今の規則は、根を決める要素を消す -/

/-- `x^2 = 10^-18`（根は `±10^-9`）、`x^3 = 8 * 10^15`、`x^4 = 10^16`: すべての固有値が 0 になる。 -/
theorem now_erases : nilpotent 2 (after .now [-1 / 10 ^ 18, 0]) ∧ nilpotent 3 (after .now [-(8 * 10 ^ 15), 0, 0]) ∧
    nilpotent 4 (after .now [-(10 ^ 16), 0, 0, 0]) := by decide +kernel
/-- 消去の前には、まだ根の情報が残っている。 -/
theorem not_lost_before : ¬ nilpotent 2 (before .now [-1 / 10 ^ 18, 0]) ∧ ¬ nilpotent 3 (before .now [-(8 * 10 ^ 15), 0, 0]) ∧
    ¬ nilpotent 4 (before .now [-(10 ^ 16), 0, 0, 0]) := by decide +kernel

/-! ### 直した規則は、消さない -/

theorem fixed_keeps : after .fixed [-1 / 10 ^ 18, 0] = before .fixed [-1 / 10 ^ 18, 0] ∧
    after .fixed [-(8 * 10 ^ 15), 0, 0] = before .fixed [-(8 * 10 ^ 15), 0, 0] ∧
    after .fixed [-(10 ^ 16), 0, 0, 0] = before .fixed [-(10 ^ 16), 0, 0, 0] := by decide +kernel

/-- `(x - 1)(x - 10^40)` は、平衡化しても、今の判定では小さい根が消える（右下の要素 0 が残り、根 1 が 0 になる）。 -/
theorem balance_is_not_enough :
    let t := scaled (balance 2 (companion [10 ^ 40, -(10 ^ 40 + 1)]))
    Rule.now.drops 2 t 1 ∧ at' 2 t 1 1 = 0 ∧ ¬ Rule.fixed.drops 2 t 1 := by decide +kernel
```
