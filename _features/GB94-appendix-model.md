# GB94 付録: Huffman 符号の受理（B）と形の積の上限（C）のモデル

B は `inflate_tables` の判定を zlib の規則と、C は `checked_count` を正確な積と比べます。`current` が今の規則、`fixed` が「進め方」2・3 の規則です。Lean 4.37.1 で、追加のライブラリなしで通ります。

```lean
/- B と C の判定（std/TensorCodec.tz）。`none` はエラー（-1）を表す -/
namespace Huffman

def used (lengths : List Nat) : Nat := (lengths.filter (· != 0)).length

/-- `huffman`（704〜722 行）の 2 つ目の結果。0 は完全な符号、正は不完全、`none` は長さの割り当てすぎ -/
def left (lengths : List Nat) : Option Nat :=
  (List.range 15).foldl (fun acc k => acc.bind fun left =>
    let count := lengths.count (k + 1)
    if count > left * 2 then none else some (left * 2 - count)) (some 1)

/-- 今の規則（875 行）。`distance` は距離の符号か -/
def current (distance : Bool) (l : List Nat) : Bool :=
  match left l with
  | none => false
  | some rest => rest = 0 || used l = 1 || (distance && used l = 0)

/-- 直した規則: 不完全な符号は、記号が 1 つだけで、その長さが 1 のときに受理する -/
def fixed (distance : Bool) (l : List Nat) : Bool :=
  match left l with
  | none => false
  | some rest => rest = 0 || (used l = 1 && l.count 1 = 1) || (distance && used l = 0)

/-- 基準: zlib の規則。不完全な符号は、いちばん長い符号が 1 ビットのときだけ受理する -/
def reference (distance : Bool) (l : List Nat) : Bool :=
  if used l = 0 then distance else
  match left l with
  | none => false
  | some rest => rest = 0 || l.foldl max 0 = 1

def vectors : Nat → List (List Nat)
  | 0 => [[]]
  | n + 1 => (vectors n).flatMap fun v => [0, 1, 2, 3].map (· :: v)

theorem two_bits_accepted : current true [2] = true ∧ reference true [2] = false := by decide
theorem one_bit_accepted : fixed true [1] = true ∧ reference true [1] = true := by decide

/-- 4 記号、長さ 0〜3 の 256 通りで、直した規則は基準と一致する -/
theorem fixed_agrees : (vectors 4).all (fun l =>
    fixed true l = reference true l && fixed false l = reference false l) = true := by decide +kernel

end Huffman

namespace Shape

/-- `checked_count`（228〜240 行）のループ。`count > limit / extent` ならエラーで、0 の軸は掛けない -/
def loop (limit : Nat) (shape : List Nat) : Option Nat :=
  shape.foldl (fun acc extent => acc.bind fun count =>
    if extent = 0 then some count else if count > limit / extent then none else some (count * extent)) (some 1)

def current (limit : Nat) (shape : List Nat) : Option Nat :=
  (loop limit shape).map fun count => if shape.contains 0 then 0 else count

/-- 直した規則: 0 の軸がなく、積が上限に等しければエラーにする -/
def fixed (limit : Nat) (shape : List Nat) : Option Nat :=
  (loop limit shape).bind fun count =>
    if shape.contains 0 then some 0 else if count ≥ limit then none else some count

/-- 仕様: 積が上限以上ならエラー -/
def reference (limit : Nat) (shape : List Nat) : Option Nat :=
  let product := shape.foldl (· * ·) 1
  if product ≥ limit then none else some product

def shapes (top : Nat) : List (List Nat) :=
  let extents := List.range (top + 1)
  [[]] ++ extents.map ([·]) ++ extents.flatMap fun a => extents.map fun b => [a, b]

theorem limit_accepted :
    current (2 ^ 62) [2 ^ 31, 2 ^ 31] = some (2 ^ 62) ∧ reference (2 ^ 62) [2 ^ 31, 2 ^ 31] = none ∧
    fixed (2 ^ 62) [2 ^ 31, 2 ^ 31] = none := by decide

/-- 上限を 8 にした 0〜2 階、軸 0〜10 の 133 個の形。0 の軸がなければ仕様と一致し、あれば今の結果のまま -/
theorem fixed_agrees : (shapes 10).all (fun s =>
    if s.contains 0 then fixed 8 s = current 8 s else fixed 8 s = reference 8 s) = true := by decide +kernel

/-- `count > (limit - 1) / extent` に変える案は、今は受理される `[0, 上限]` をエラーにする -/
theorem smaller_limit_rejects_empty : loop (8 - 1) [0, 8] = none ∧ current 8 [0, 8] = some 0 := by decide

end Shape
```
