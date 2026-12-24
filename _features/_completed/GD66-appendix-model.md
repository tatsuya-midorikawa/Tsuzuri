# GD66 付録: 数値の `Parse.parse` のバッファと、有理数の解析の上限のモデル

前半は、`emit_parse` が置くバッファの大きさと、`@tz.string.to_ascii` がそこへ書くバイト数を並べたものです。バッファの外へ書く条件は、`writes_outside_iff` のとおりです。
後半は、有理数の解析の 2 つの上限です。仕様では値になる 1/2 を、今の上限（`now_rejects`）も、長さの上限だけを直したもの（`lengthOnly_rejects`）も読めません。
直した上限は、どの文字列でも仕様と同じ結果になり（`repaired_iff`）、途中で計算する $10^k$ は多倍長整数に収まります（`repaired_fits_limbs`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 数値の `Parse.parse` が文字列をスタックのバッファに写す処理と、有理数の解析の上限。行番号は HEAD `53d32133` のもの。 -/

/-! ### 1. バッファへのコピー -/

inductive Kind | float | decimal | fixedPoint | rational

/-- `emit_parse` が置く `%buffer` のバイト数（`src/llvm/emitter_builtins.rs` の 1701・1615・1645・1686 行）。 -/
def buffer : Kind → Nat
  | .float | .decimal | .fixedPoint => 4096
  | .rational => 1024

/-- `@tz.string.to_ascii` が、`n` コード単位の ASCII の文字列から `%buffer` に書くバイト数
（`src/runtime/string.ll:273` の `icmp ule i64 %unit_length, 4096`。バッファの大きさは渡されない）。 -/
def copied (n : Nat) : Nat := if n ≤ 4096 then n else 0

/-- バッファの外へ書くのは、有理数で 1,025〜4,096 コード単位のときで、そのときだけ。 -/
theorem writes_outside_iff (t : Kind) (n : Nat) : buffer t < copied n ↔ t = .rational ∧ 1024 < n ∧ n ≤ 4096 := by
  cases t <;> simp only [buffer, copied] <;> split <;> simp <;> omega

/-- どの型でもバッファを 4,096 バイトにすると、外へ書くことはない。 -/
theorem repaired_buffer (n : Nat) : copied n ≤ 4096 := by unfold copied; split <;> omega

/-! ### 2. 解析の上限
文字列を、係数 `c`（書かれた数字は `d` 個。`c < 10^d`）、`10` で割る回数 `k`（C の `-net`）、長さ `n` で表す。値は `c / 10^k`。 -/

/-- `tz_rat_parse` が、計算の前に `None` にする条件の値。 -/
structure Limits where
  length : Nat        -- 長さの上限（`src/runtime/numeric.c:4224`）
  shift : Nat → Nat   -- `d` 個の数字に対する `k` の上限（`src/runtime/numeric.c:4301`）

def now : Limits := ⟨1024, fun _ => 1100⟩
def lengthOnly : Limits := ⟨4096, fun _ => 1100⟩
def repaired : Limits := ⟨4096, fun d => d + 38⟩

/-- 0 でない値 `c / 10^k` を、分子と分母が `m` 以下の分数で表せる（`r64` は `m = 2^63 - 1`、`r128` は `m = 2^127 - 1`）。 -/
def Fits (m c k : Nat) : Prop := ∃ p q, 0 < p ∧ p ≤ m ∧ 0 < q ∧ q ≤ m ∧ c * q = p * 10 ^ k

/-- 仕様: 「解析に成功した場合は `Some value`」「入力文字列の長さが 4096 UTF-16 コード単位を超過している場合（中略）`None`」 -/
def Spec (m c k n : Nat) : Prop := n ≤ 4096 ∧ Fits m c k

/-- 上限 `l` の `tz_rat_parse` が値を返す。 -/
def Limits.Parses (l : Limits) (m c d k n : Nat) : Prop := n ≤ l.length ∧ k ≤ l.shift d ∧ Fits m c k

/-- `"0.5"` の後に 0 を `z` 個書いた文字列（`c = 5 * 10^z`、`d = z + 2`、`k = z + 1`、`n = z + 3`）の値は 1/2。 -/
theorem half (z : Nat) (hm : 2 ≤ m) : Fits m (5 * 10 ^ z) (z + 1) :=
  ⟨1, 2, by omega, by omega, by omega, hm, by rw [Nat.pow_succ]; omega⟩

/-- 1,025 コード単位の 1/2 を、今の上限は読めない。 -/
theorem now_rejects (hm : 2 ≤ m) :
    Spec m (5 * 10 ^ 1022) 1023 1025 ∧ ¬ now.Parses m (5 * 10 ^ 1022) 1024 1023 1025 :=
  ⟨⟨by omega, half 1022 hm⟩, fun h => absurd h.1 (by decide)⟩

/-- 長さの上限だけを 4,096 にしても、1,103 コード単位の 1/2 は読めない。 -/
theorem lengthOnly_rejects (hm : 2 ≤ m) :
    Spec m (5 * 10 ^ 1100) 1101 1103 ∧ ¬ lengthOnly.Parses m (5 * 10 ^ 1100) 1102 1101 1103 :=
  ⟨⟨by omega, half 1100 hm⟩, fun h => absurd h.2.1 (by decide)⟩

/-- 値を表せるなら `k ≤ d + 38`。`r128` の分母も `10^39` より小さいことだけを使う。 -/
theorem shift_bound (hc : c < 10 ^ d) (hm : m < 10 ^ 39) : Fits m c k → k ≤ d + 38 := by
  rintro ⟨p, q, hp, _, _, hq, h⟩
  have h1 : 10 ^ k ≤ p * 10 ^ k := Nat.le_mul_of_pos_left _ hp
  have h2 : c * q < 10 ^ d * 10 ^ 39 := Nat.mul_lt_mul'' hc (by omega)
  have h3 : 10 ^ k < 10 ^ (d + 39) := by rw [Nat.pow_add]; omega
  have := (Nat.pow_lt_pow_iff_right (by omega : 1 < 10)).1 h3
  omega

/-- 38 を 37 にはできない。`625e-41` は `r128` で 1/(1.6 * 10^38) になる。 -/
theorem shift_is_tight : 625 < 10 ^ 3 ∧ Fits (2 ^ 127 - 1) 625 (3 + 38) :=
  ⟨by decide, 1, 16 * 10 ^ 37, by decide, by decide, by decide, by decide, by decide⟩

/-- 直した上限は、どの文字列でも仕様と同じ。 -/
theorem repaired_iff (hc : c < 10 ^ d) (hm : m < 10 ^ 39) : repaired.Parses m c d k n ↔ Spec m c k n :=
  ⟨fun h => ⟨h.1, h.2.2⟩, fun h => ⟨h.1, shift_bound hc hm h.2, h.2⟩⟩
theorem r128_bound : 2 ^ 127 - 1 < 10 ^ 39 := by decide

/-- 直した上限で計算する最大の `10^k` は、多倍長整数 `tzrt_big` の 1,400 語（`src/runtime/numeric.c:10`）に収まる。 -/
theorem repaired_fits_limbs (hd : d ≤ 4096) (hk : k ≤ repaired.shift d) : 10 ^ k < 2 ^ (32 * 1400) := by
  have hk : k ≤ d + 38 := hk
  calc 10 ^ k ≤ (2 ^ 4) ^ k := Nat.pow_le_pow_left (by decide) k
    _ = 2 ^ (4 * k) := (Nat.pow_mul 2 4 k).symm
    _ < 2 ^ (32 * 1400) := Nat.pow_lt_pow_right (by omega) (by omega)
```
