# GB42 付録: 三角行列の求解を 2 回続けたときの形のモデル

`std/Linalg.tz` の `prepare_batched_rhs`、`solve_triangular`、`cholesky_solve`（行番号は HEAD `53d32133` のもの）の、形の計算だけを写したモデルです。階数と軸の長さに制限はありません。`vector_right_iff` は、ベクトルの右辺で `cholesky_solve` の形が `solve` と同じになるのは、`L` にバッチ軸がないときだけであることを示します。`accepted_is_wrong` は、エラーにならないときの結果の軸がいつも 1 本多いことを、`new_vector` は、直した規則の形が `solve` と同じになることを示します。Lean 4.37.1 で確かめました。

```lean
/-- 形は逆順（最後の軸が先頭）に書く。行列は `列数 :: 行数 :: バッチ` になる。`Tensor.broadcast_shape` -/
def bc : List Nat → List Nat → Option (List Nat)
  | [], ys => some ys
  | xs, [] => some xs
  | x :: xs, y :: ys =>
    if x = y ∨ y = 1 then (bc xs ys).map (x :: ·)
    else if x = 1 then (bc xs ys).map (y :: ·)
    else none

theorem bc_nil (a : List Nat) : bc a [] = some a := by cases a <;> rfl

theorem bc_length : ∀ a b c : List Nat, bc a b = some c → c.length = max a.length b.length
  | [], b, c, h => by simp [bc] at h; simp [← h]
  | x :: xs, [], c, h => by simp [bc] at h; simp [← h]
  | x :: xs, y :: ys, c, h => by
    simp only [bc] at h
    split at h
    · obtain ⟨d, hd, rfl⟩ := Option.map_eq_some_iff.mp h
      have := bc_length xs ys d hd
      simp only [List.length_cons]; omega
    · split at h
      · obtain ⟨d, hd, rfl⟩ := Option.map_eq_some_iff.mp h
        have := bc_length xs ys d hd
        simp only [List.length_cons]; omega
      · cases h

/-- `solve_triangular` の結果の形（`prepare_batched_rhs`、std/Linalg.tz:2155〜2168 と、2201 行の `out_sh`）。`none` はエラー。
右辺は、階数が 1 のときだけベクトルとして読まれる（2160 行）。`solve` と `lu_solve` の結果の形も同じ -/
def solve : List Nat → List Nat → Option (List Nat)
  | c :: r :: ba, [m] => if r = c ∧ m = c then some (c :: ba) else none
  | c :: r :: ba, k :: m :: bb => if r = c ∧ m = c then (bc ba bb).map (k :: c :: ·) else none
  | _, _ => none

/-- `cholesky_solve`（2314〜2324 行）: 1 回目の結果 `y` を、2 回目の右辺として渡す -/
def chol (l b : List Nat) : Option (List Nat) := (solve l b).bind (solve l)

/-- ベクトルの右辺では、バッチ軸がないときだけ、`solve` と同じ形になる -/
theorem vector_right_iff (n : Nat) (ba : List Nat) : chol (n :: n :: ba) [n] = solve (n :: n :: ba) [n] ↔ ba = [] := by
  constructor
  · intro h
    match ba with
    | [] => rfl
    | m :: bb =>
      exfalso
      simp only [chol, solve, and_self, ite_true, Option.bind_some] at h
      split at h
      · obtain ⟨d, hd, he⟩ := Option.map_eq_some_iff.mp h
        have := bc_length _ _ _ hd
        have := congrArg List.length he
        simp only [List.length_cons] at *; omega
      · cases h
  · rintro rfl; simp [chol, solve]

/-- バッチ軸があるのに受理されるのは、最後のバッチ軸の長さが `n` のときだけで、結果の軸は 1 本多い（正しくは `bb.length + 2` 本） -/
theorem accepted_is_wrong (n m : Nat) (bb s : List Nat) (h : chol (n :: n :: m :: bb) [n] = some s) :
    m = n ∧ s.length = bb.length + 3 := by
  simp only [chol, solve, and_self, ite_true, Option.bind_some] at h
  split at h
  · obtain ⟨d, hd, rfl⟩ := Option.map_eq_some_iff.mp h
    have := bc_length _ _ _ hd
    simp only [List.length_cons] at *; exact ⟨by simp_all, by omega⟩
  · cases h

/-- 直した規則: 右辺を 1 回だけ行列に直し、2 回の代入をその行列に続けて行い、最後に形を戻す -/
def cholNew (l b : List Nat) : Option (List Nat) :=
  match b with
  | [m] => (chol l [1, m]).map (List.drop 1)
  | _ => chol l b

theorem new_vector (n : Nat) (ba : List Nat) : cholNew (n :: n :: ba) [n] = solve (n :: n :: ba) [n] := by
  have h : ∀ a : List Nat, bc a a = some a := by
    intro a; induction a with
    | nil => rfl
    | cons x xs ih => simp [bc, ih]
  simp [cholNew, chol, solve, bc_nil, h]

/-- `L` が `[2, 2, 2]` で `b` が `[2]` の形と、`L` が `[3, 2, 2]` の形（逆順） -/
theorem examples : chol [2, 2, 2] [2] = some [2, 2, 2] ∧ solve [2, 2, 2] [2] = some [2, 2] ∧
    chol [2, 2, 3] [2] = none ∧ solve [2, 2, 3] [2] = some [2, 3] := by decide
```
