# GC30 付録: トラップする `combine` を、逐次とチャンクごとに畳み込んだときのモデル

トラップを `none` で表します。上限 `M` を 6 にすると、3 個の有理数で、片方だけがトラップする例が両方の向きに見つかります。折り返す整数の加算はトラップしないので、この差は起きません。

```lean
-- `Array.fold_monoid` と `Parallel.fold` を、途中でトラップしうる `combine` で比べる。
-- `combine` は `Option` を返す関数で、`none` がトラップを表す。
structure Q where
  num : Int
  den : Nat
deriving DecidableEq

def zero : Q := ⟨0, 1⟩

/-- `r64` の `+`。既約の結果の分子か分母が上限 `M` を超えるとトラップする
    （docs/language/06-numerics-recursion-abi.md の「固定幅有理数プリミティブ型」。実際の M は 2^63 - 1）。 -/
def add (M : Nat) (a b : Q) : Option Q :=
  let n := a.num * b.den + b.num * a.den
  let d := a.den * b.den
  let g := Nat.gcd n.natAbs d
  let r : Q := ⟨n / g, d / g⟩
  if r.num.natAbs ≤ M ∧ r.den ≤ M then some r else none

variable {α : Type}

/-- `Array.fold_monoid`: `empty` から添字の昇順に重ねる。 -/
def sequential (op : α → α → Option α) (e : α) (xs : List α) : Option α := xs.foldlM op e

/-- `Parallel.fold`（std/Parallel.tz:18）: 各チャンクを `empty` から畳み込み、結果をもう一度 `empty` から畳み込む。 -/
def chunked (op : α → α → Option α) (e : α) (chunks : List (List α)) : Option α := do
  let parts ← chunks.mapM (sequential op e)
  sequential op e parts

/-- 1/2 | 1/5, -1/5: 逐次は 1/2 + 1/5 = 7/10 でトラップし、並列は 1/2 を返す。 -/
theorem only_sequential_traps :
    sequential (add 6) zero [⟨1, 2⟩, ⟨1, 5⟩, ⟨-1, 5⟩] = none ∧
    chunked (add 6) zero [[⟨1, 2⟩], [⟨1, 5⟩, ⟨-1, 5⟩]] = some ⟨1, 2⟩ := by decide

/-- 1/2 | -1/2, 1/5: 逐次は 1/5 を返し、並列は 2 つ目のチャンクの -1/2 + 1/5 = -3/10 でトラップする。 -/
theorem only_chunked_traps :
    sequential (add 6) zero [⟨1, 2⟩, ⟨-1, 2⟩, ⟨1, 5⟩] = some ⟨1, 5⟩ ∧
    chunked (add 6) zero [[⟨1, 2⟩], [⟨-1, 2⟩, ⟨1, 5⟩]] = none := by decide

/-- 折り返す整数の加算はトラップしない: どの 2 つの和も値を返し、結合律も成り立つ。 -/
theorem wrapping_sum_is_total (a b c : BitVec 64) :
    (do let x ← some (a + b); some (x + c)) = (do let y ← some (b + c); some (a + y)) := by
  simp [BitVec.add_assoc]
```
