# GB68 付録: `correlate` の `Same` が切り出す位置のモデル

`correlate` と `convolve_raw` の `Same` を写したモデルです（行番号は HEAD `53d32133` のもの）。`now_wrong` が反例です。`start_of_reversed` は、直した開始位置が、引数を入れ替えて逆順にする規則と同じ範囲を選ぶことを、どの長さでも示します。Lean 4.37.1 で確かめました。

```lean
/-- `Full` の結果。`z[k] = Σ a[i] * v[i - k + (v.length - 1)]`
    （std/tensor/06-cumulative-and-statistics.part:182-188 に、223 行の `correlate` が反転した `v` を渡した形） -/
def full (a v : List Int) : List Int :=
  (List.range (a.length + v.length - 1)).map fun k =>
    ((List.range a.length).map fun i =>
      if i ≤ k ∧ k - i < v.length then a.getD i 0 * v.reverse.getD (k - i) 0 else 0).sum

def cut (start : Nat) (a v : List Int) : List Int :=
  ((full a v).drop start).take (max a.length v.length)

/-- 今の規則（192-195 行）: どちらが短くても `(短い方 - 1) / 2` から切り出す -/
def now (a v : List Int) : List Int := cut ((min a.length v.length - 1) / 2) a v
/-- `np.correlate` の規則: 第 1 引数が短いときは、入れ替えて計算した結果を逆順にする -/
def spec (a v : List Int) : List Int := if a.length < v.length then (now v a).reverse else now a v
/-- 直した規則: 第 1 引数が短いときだけ、`a.length / 2` から切り出す -/
def fixed (a v : List Int) : List Int := if a.length < v.length then cut (a.length / 2) a v else now a v

/-- 反例 -/
theorem now_wrong : now [2, 3] [1, 100, 10000] = [20000, 30200, 302]
    ∧ spec [2, 3] [1, 100, 10000] = [30200, 302, 3] := by decide
theorem fixed_example : fixed [2, 3] [1, 100, 10000] = [30200, 302, 3] := by decide

/-- 長さ `m + n - 1` の列の `(m - 1) / 2` 番目からの `n` 個を逆順にすると、元の列の `m / 2` 番目からの `n` 個になる -/
theorem start_of_reversed (m n : Nat) (hm : 0 < m) : (m + n - 1) - n - (m - 1) / 2 = m / 2 := by omega
/-- 2 つの開始位置が違うのは、短い方の長さ `m` が偶数のときだけ -/
theorem starts_differ (m : Nat) (hm : 0 < m) : (m - 1) / 2 ≠ m / 2 ↔ m % 2 = 0 := by omega

/-- 1〜5 要素のすべての長さの組で、直した規則は `np.correlate` の規則と一致し、今の規則は、第 1 引数が短くて偶数のときだけ違う -/
theorem lengths : ∀ m ∈ [1, 2, 3, 4, 5], ∀ n ∈ [1, 2, 3, 4, 5],
    let a := (List.range m).map (fun i : Nat => (i : Int) + 2)
    let v := (List.range n).map (fun i : Nat => 10 * (i : Int) + 1)
    fixed a v = spec a v ∧ (now a v ≠ spec a v ↔ m < n ∧ m % 2 = 0) := by decide
```
