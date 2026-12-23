# GC12 付録: `Gpu.reduce` の 1 つのワークグループで、要素が結合される順序のモデル

`std/Gpu.tz` の縮約を、`combine` を計算しない式の木として書きます。式に現れる要素の番号の並びは、2 要素までだけ入力の順のままで（`permuted`）、6 要素では 0・4・2・1・5・3 になります（`six`）。どの要素も 1 回ずつ現れるので（`complete`）、交換律も満たす `combine` の値は `Array.fold` と同じです。間隔を 1 から広げる規則では、並びは入力の順のままです（`kept`）。範囲は長さ 0〜16 です。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! `Gpu.reduce` の 1 つのワークグループ。行番号は HEAD `53d32133` のもの。 -/

/-- 縮約の式。`node l r` は `combine l r` を表す。計算しないので、どの `combine` にも当てはまる。 -/
inductive Tree
  | leaf (i : Nat)
  | node (l r : Tree)

/-- 式に現れる要素の番号を、左から右へ並べたもの。`combine` が結合律を満たすとき、式の値はこの並びだけで決まる。 -/
def Tree.leaves : Tree → List Nat
  | .leaf i => [i]
  | .node l r => l.leaves ++ r.leaves

/-- 1 段の縮約。`scratch` の長さが、有効な要素の数 `valid` に当たる。`picks` が真の `t` が、`t + stride` と結合する。 -/
def step (picks : Nat → Nat → Bool) (scratch : List Tree) (stride : Nat) : List Tree :=
  (List.range scratch.length).filterMap fun t =>
    match picks stride t, scratch[t]?, scratch[t + stride]? with
    | true, some a, some b => some (.node a b)
    | _, a, _ => a

def start (valid : Nat) : List Tree := (List.range valid).map .leaf

/-- 今の規則: 間隔は 128 から 1 へ、`t < stride` の要素が結合する。
`std/Gpu.tz:123-128`、`src/gpu.rs:630-634`、`src/gpu/spirv.rs:1917-1936`。 -/
def now (valid : Nat) : List Nat :=
  (([128, 64, 32, 16, 8, 4, 2, 1].foldl (step fun stride t => t < stride) (start valid))[0]?.map Tree.leaves).getD []

/-- 順序を保つ規則（D1 の採らない案）: 間隔は 1 から 128 へ、`t % (2 * stride) = 0` の要素が結合する。 -/
def ascending (valid : Nat) : List Nat :=
  (([1, 2, 4, 8, 16, 32, 64, 128].foldl (step fun stride t => t % (2 * stride) = 0) (start valid))[0]?.map Tree.leaves).getD []

/-- 6 要素では、要素 1 が要素 4 と 2 の後に来る。 -/
theorem six : now 6 = [0, 4, 2, 1, 5, 3] := by decide +kernel

/-- 要素の並びが入力の順のままなのは、2 要素まで。 -/
theorem permuted : ∀ n < 17, now n = List.range n ↔ n ≤ 2 := by decide +kernel

/-- どの要素も 1 回ずつ現れる。だから、結合律と交換律を満たす `combine` の値は、`Array.fold` と同じ。 -/
theorem complete : ∀ n < 17, ∀ i < n, (now n).count i = 1 ∧ (now n).length = n := by decide +kernel

/-- 間隔を 1 から広げると、入力の順のままになる。 -/
theorem kept : ∀ n < 17, ascending n = List.range n := by decide +kernel

/-- `combine a b = if b != 0 then b else a` の値は、並びの最後の 0 でない要素。`[1, 2, …, n]` での値。 -/
def last (order : List Nat) : Nat := order.foldl (fun a i => if i + 1 != 0 then i + 1 else a) 0

/-- 「現状」の表の値。`Array.fold` は 3 と 6 を返す。 -/
theorem values : last (now 3) = 2 ∧ last (now 6) = 4 ∧ last (List.range 3) = 3 ∧ last (List.range 6) = 6 := by decide +kernel

```
