# GB41 付録: 片側 Jacobi 法の走査の、倍精度の演算を正確に写したモデル

`std/Linalg.tz` の `svd_tall_2d_core` の走査（行番号は HEAD `53d32133` のもの）を、列が 2 本の行列について写したモデルです。倍精度の加減乗除、平方根、`Math.hypot` を整数の計算で定義しているので、結果は CPU の計算と最後の桁まで同じです（1〜11 回目の走査の後の 6 個の要素の仮数を、CPU の計算と比べて確かめました）。`never` は、再現プログラムの行列が、しきい値 `eps` では何回走査しても収束しないことの証明です。1 回目の走査の後は、`x` と `y` の 2 つの状態を交互に繰り返します。`settles` は、「進め方」1 の規則では、2 回目の走査が最後になることの証明です。Lean 4.37.1 で確かめました。

```lean
/-- binary64 の値 `m * 2^e`。0 は `⟨0, 0⟩`、それ以外は `2^52 ≤ |m| < 2^53`。この例の値は、非正規化数にも無限大にもならない -/
structure F where
  m : Int
  e : Int
  deriving DecidableEq, Repr

/-- `m * 2^e` を、最も近い値（同じ近さなら偶数）へ丸める -/
def rnd (m e : Int) : F :=
  if m = 0 then ⟨0, 0⟩ else
  let a := m.natAbs
  let sg : Int := if m < 0 then -1 else 1
  let l := a.log2
  if l ≤ 52 then ⟨sg * (a <<< (52 - l) : Nat), e - (52 - l : Nat)⟩ else
  let s := l - 52
  let q := a >>> s
  let r := a - (q <<< s)
  let half := 1 <<< (s - 1)
  let q := if half < r ∨ (r = half ∧ q % 2 = 1) then q + 1 else q
  if q = 2 ^ 53 then ⟨sg * (2 ^ 52 : Nat), e + s + 1⟩ else ⟨sg * (q : Nat), e + s⟩

def add (x y : F) : F :=
  if x.m = 0 then y else if y.m = 0 then x else
  let e := min x.e y.e
  rnd (x.m * 2 ^ (x.e - e).toNat + y.m * 2 ^ (y.e - e).toNat) e
def neg (x : F) : F := ⟨-x.m, x.e⟩
def abs (x : F) : F := ⟨x.m.natAbs, x.e⟩
def sub (x y : F) : F := add x (neg y)
def mul (x y : F) : F := rnd (x.m * y.m) (x.e + y.e)
def lt (x y : F) : Bool := (sub x y).m < 0

/-- 商の下位に「余りがある」ことを表す 1 ビットを足してから丸める -/
def div (x y : F) : F :=
  let n := x.m.natAbs <<< 60
  let d := y.m.natAbs
  let sg : Int := if (x.m < 0) = (y.m < 0) then 1 else -1
  rnd (sg * (2 * (n / d) + (if n % d = 0 then 0 else 1) : Nat)) (x.e - y.e - 61)

def isqrt (a : Nat) : Nat → Nat → Nat
  | 0, x => x
  | f + 1, x => let y := (x + a / x) / 2; if y < x then isqrt a f y else x

def sqrt (x : F) : F :=
  if x.m = 0 then x else
  let k := if x.e % 2 = 0 then 60 else 61
  let a := x.m.natAbs <<< k
  let s := isqrt a 200 (2 ^ (a.log2 / 2 + 1))
  rnd (2 * s + (if s * s = a then 0 else 1) : Nat) ((x.e - k) / 2 - 1)

def int (n : Int) : F := rnd n 0
def one : F := int 1
def eps : F := ⟨2 ^ 52, -104⟩      -- 2^-52

/-- `Math.hypot`（src/runtime/musl/hypot.c）: 2 乗を、丸めた値と正確な残りの和で持つ -/
def hypot (x y : F) : F :=
  let (x, y) := if lt (abs x) (abs y) then (abs y, abs x) else (abs x, abs y)
  if y.m = 0 then x else if x.e - y.e > 64 then add x y else
  let low (x : F) : F := let h := mul x x; rnd (x.m * x.m - h.m * 2 ^ (h.e - 2 * x.e).toNat) (2 * x.e)
  sqrt (add (add (add (low y) (low x)) (mul y y)) (mul x x))

/-- `svd_tall_2d_core`（std/Linalg.tz:2651〜2682）の 1 回の走査。列が 2 本なので、組は 1 つ。
回転したら回転後の 2 列、しなければ `none`（収束） -/
def sweep (tol : F) (w : List (F × F)) : Option (List (F × F)) :=
  let sum (f : F × F → F) : F := w.foldl (fun a r => add a (f r)) (int 0)
  let alpha := sum fun r => mul r.1 r.1
  let beta := sum fun r => mul r.2 r.2
  let gamma := sum fun r => mul r.1 r.2
  if lt (mul (mul tol (sqrt alpha)) (sqrt beta)) (abs gamma) then
    let zeta := div (sub beta alpha) (mul (int 2) gamma)
    let t := div (if zeta.m < 0 then int (-1) else one) (add (abs zeta) (hypot one zeta))
    let c := div one (hypot one t)
    let s := mul c t
    some (w.map fun r => (sub (mul c r.1) (mul s r.2), add (mul s r.1) (mul c r.2)))
  else none

/-- `n` 回の走査の後の 2 列。途中で収束したら `none` -/
def sweeps (tol : F) : Nat → List (F × F) → Option (List (F × F))
  | 0, w => some w
  | n + 1, w => (sweep tol w).bind (sweeps tol n)

/-- `[[4, 5], [2, 0], [6, 2]]` を、絶対値の最大の 6 で割った行列 -/
def start : List (F × F) := [(4, 5), (2, 0), (6, 2)].map fun r => (div (int r.1) (int 6), div (int r.2) (int 6))

/-- 1 回目の走査の後の 2 列。誤差の範囲で直交している -/
def x : List (F × F) := [(⟨4576698470761032, -52⟩, ⟨5869571766629403, -54⟩), (⟨5003660212942611, -54⟩, ⟨-6639578765727125, -55⟩),
  (⟨4582692505422849, -52⟩, ⟨-4955707935648077, -54⟩)]
/-- 2 回目の走査の後の 2 列。`x` と最後の桁だけが違う -/
def y : List (F × F) := [(⟨4576698470761032, -52⟩, ⟨5869571766629401, -54⟩), (⟨5003660212942611, -54⟩, ⟨-6639578765727126, -55⟩),
  (⟨4582692505422849, -52⟩, ⟨-4955707935648079, -54⟩)]

theorem reached : sweeps eps 1 start = some x := by decide +kernel
theorem flips : sweep eps x = some y ∧ sweep eps y = some x := by decide +kernel

theorem from_x : ∀ n, sweeps eps n x = some x ∨ sweeps eps n x = some y
  | 0 => .inl rfl
  | 1 => .inr (by simp [sweeps, flips.1])
  | n + 2 => by simpa [sweeps, flips.1, flips.2] using from_x n

/-- しきい値が `eps` なら、何回走査しても収束しない -/
theorem never (n : Nat) : (sweeps eps n start).isSome := by
  match n with
  | 0 => rfl
  | n + 1 =>
    have h : sweep eps start = some x := by simpa [sweeps] using reached
    rcases from_x n with k | k <;> simp [sweeps, h, k]

/-- 直した規則: 回転するかどうかは今と同じ `eps` で決める。`|gamma|` が `(m + 8) * (eps * sqrt alpha * sqrt beta + tiny)` 以下なら、
回転しても走査は続けない。`m + 8` は 3 行なので 11、`tiny` は最小の正の数 -/
def last (w : List (F × F)) : Bool :=
  let sum (f : F × F → F) : F := w.foldl (fun a r => add a (f r)) (int 0)
  let unit := mul (mul eps (sqrt (sum fun r => mul r.1 r.1))) (sqrt (sum fun r => mul r.2 r.2))
  !(lt (mul (int (w.length + 8)) (add unit ⟨2 ^ 52, -1126⟩)) (abs (sum fun r => mul r.1 r.2)))

/-- 直した規則では、1 回目の走査の後は続け、2 回目の走査で終わる -/
theorem settles : last start = false ∧ last x = true := by decide +kernel
```
