# GB07 付録: 集約の SSA 値に数えるバイト数と、退避に使うバイト数のモデル

`src/llvm_tzroutine_stack.rs` の今の数え方 `counted` と、AArch64 の `-O0` の Clang が使う枠の下限 `kept` を並べて定義します。
下限は、1 バイトの葉（`[512 x i8]`）で `clang -O0 -fstack-usage` を使って測った frame の大きさと矛盾しません（`kept_is_a_lower_bound`）。2 バイト以上の葉の `phi` では、`kept` は実際の frame より大きい値です。`last` の `match` では、今の数え方に余裕の 32 KiB を足しても、下限に届きません（`last_needs_more`）。
直した数え方 `fixed` は、どの型のどの値でも下限より小さくなりません（`fixed_covers`）。4 バイト以上の葉の `load` は、型の大きさの 2 倍までしか数えません（`wide_leaves`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! スタックの上限の計算で、集約（配列・タプル）の SSA 値に数えるバイト数と、Clang の `-O0`（AArch64）が
退避に使うバイト数。型は「`count` 個の、`size` バイトの葉」。行番号は `src/llvm_tzroutine_stack.rs` の HEAD `53d32133` のもの。 -/

structure Ty where
  count : Nat
  size : Nat

/-- 集約の SSA 値。`phi e` は、合流するブロックが `e` 個の `phi`（結果が集約の `match` と `if`）。 -/
inductive Value
  | load
  | phi (edges : Nat)

def bytes (t : Ty) : Nat := t.count * t.size

/-- 今の規則。`load`（724 行）と `phi`（738 行）は、どちらも型の大きさを 1 回だけ数える。 -/
def counted (t : Ty) (_ : Value) : Nat := (max (bytes t) 8 + 7) / 8 * 8

/-- LLVM は、集約の葉の 1 つずつに仮想レジスタを割り当てる。AArch64 の汎用レジスタの最小の幅は
4 バイトなので、`i1`・`i8`・`i16` の葉も 4 バイトの枠を使う。 -/
def slots (t : Ty) : Nat := t.count * max 4 t.size

/-- 退避に使うバイト数。1 バイトの葉での下限で、2 バイト以上の葉の `phi` では実際より大きい。`-O0` では、`load` の結果と、`phi` の合流元ごとの写しと、`phi` の結果が別の枠になる。
`clang -O0 -fstack-usage` で測った `[512 x i8]` の `phi e`（`load` が `e` 個）の関数のフレームは、`measured` のとおり、この値より大きい。 -/
def kept (t : Ty) : Value → Nat
  | .load => slots t
  | .phi e => (e + 1) * slots t

/-- 直した規則。4,096 バイトを超える集約は上限なし（既定の 1 MiB のスタック）にする。 -/
def fixed (t : Ty) (v : Value) : Option Nat :=
  if bytes t > 4096 then none
  else match v with
    | .load => some (max (counted t v) (2 * slots t))
    | .phi e => some (max (counted t v) ((e + 2) * slots t))

def total (f : Value → Nat) (vs : List Value) : Nat := (vs.map f).foldr (· + ·) 0

/-- `e` 個のアームが集約を返す `match`。アームごとの `load` と、1 つの `phi`。 -/
def joined (e : Nat) : List Value := .phi e :: List.replicate e .load

/-- `[512 x i8]` を `e` 個のブロックから合流させる関数の、測ったフレームの大きさ（`arm64-apple-macosx`）。 -/
def measured : List (Nat × Nat) := [(1, 7968), (2, 11840), (3, 15728), (5, 23488), (8, 35136)]

theorem kept_is_a_lower_bound : ∀ m ∈ measured, total (kept ⟨512, 1⟩) (joined m.1) ≤ m.2 := by decide

/-- `last` の `match`（8 個のアーム、`[640 x i8]`）。安全マージンの 32 KiB を足しても足りない。 -/
theorem last_needs_more : total (counted ⟨640, 1⟩) (joined 8) + 32 * 1024 < total (kept ⟨640, 1⟩) (joined 8) := by decide

/-- 1 バイトの葉では、値が 1 つでも 4 倍になる（`-O3` の `[[bool; 48]; 48]` も同じ）。 -/
theorem one_board : 4 * counted ⟨48 * 48, 1⟩ .load = kept ⟨48 * 48, 1⟩ .load := by decide

/-- 直した規則が数えた値は、どの型のどの値でも、`kept` より小さくならない。 -/
theorem fixed_covers (t : Ty) (v : Value) (n : Nat) (h : fixed t v = some n) : kept t v ≤ n := by
  unfold fixed at h
  split at h
  · simp at h
  · cases v with
    | load => simp at h; subst h; simp only [kept]; omega
    | phi e =>
      simp at h; subst h; simp only [kept]
      exact Nat.le_trans (Nat.mul_le_mul_right _ (by omega)) (Nat.le_max_right _ _)

/-- 4 バイト以上の葉では、直した規則も `load` を型の大きさの 2 倍より多くは数えない。 -/
theorem wide_leaves (n s k : Nat) (hs : 8 ≤ n * s) (hw : 4 ≤ s) (hd : 8 ∣ n * s)
    (h : fixed ⟨n, s⟩ .load = some k) : k = 2 * (n * s) := by
  unfold fixed at h
  split at h
  · simp at h
  · have : max 4 s = s := by omega
    simp [counted, bytes, slots, this] at h
    omega
```
