# GB39 付録: CPU の版をまたぐ呼び出しで、両側が値を同じ場所に置くかのモデル

`@cpu ["avx2"]` の関数の AVX2 版から直接呼ぶ関数について、AVX2 版を作る規則 `listed` と、x86-64 の LLVM が値を渡す場所 `place` を並べて定義します。
今の規則 `now` では、`mask8x32` を返す関数 1 つの呼び出しで、両側の場所が食い違います（`now_breaks`）。一覧に `mask8x32` を足した規則 `fixed` では、どの大きさの呼び出しグラフでも食い違いません（`fixed_agrees`）。
`mask8x32` を渡す呼び出しがないプログラムでは、作られる版は変わりません（`unchanged`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! `@cpu ["avx2"]` の関数（根）の AVX2 版と、そこから呼ぶ関数。行番号は HEAD `53d32133` のもの。 -/

/-- 引数と結果の型。`vector` は数値の 256-bit ベクトル、`mask32` は `mask8x32`（LLVM の `<32 x i1>`）、
`small` はそれ以外（スカラー、128-bit ベクトル、レーン数 16 以下のマスク）。 -/
inductive Ty | small | vector | mask32 deriving DecidableEq

/-- 値を渡す場所。 -/
inductive Place | same | twoXmm | ymm | bytes deriving DecidableEq

/-- x86-64 で LLVM が値を渡す場所。`avx2` は、その関数を AVX2 でコンパイルしたか。`mask8x32` は、AVX2 なしでは
32 個の 1 バイトの引数に分かれ、AVX2 では 1 つの `ymm` に入る（LLVM 23.1.8 の出力で確かめた）。 -/
def place : Ty → (avx2 : Bool) → Place
  | .small, _ => .same
  | .vector, false => .twoXmm
  | .mask32, false => .bytes
  | _, true => .ymm

inductive Rule | now | fixed

/-- 呼び出し先にも AVX2 版を作り、呼び出しをその版に替えるか（`simd::holds_wide_vector`）。
`WIDE_VECTORS`（src/llvm_simd.rs:5-12）は、数値の 256-bit ベクトルだけを持つ。 -/
def listed : Rule → Ty → Bool
  | _, .vector => true
  | .fixed, .mask32 => true
  | _, _ => false

structure Call where
  caller : Nat
  callee : Nat
  ty : Ty

/-- AVX2 版ができる関数。根と、AVX2 版から `listed` の型で呼ぶ関数（`multiversion`、src/llvm_cpu.rs:200-249）。 -/
inductive Versioned (r : Rule) (calls : List Call) (root : Nat) : Nat → Prop
  | root : Versioned r calls root root
  | call (c : Call) : c ∈ calls → Versioned r calls root c.caller → listed r c.ty = true →
      Versioned r calls root c.callee

/-- 仕様（`docs/language/05-control-and-expressions.md` の「CPU ごとの関数の版（`@cpu`）」）:
「256-bit ベクトルを渡して直接呼ぶ関数は同じ命令セットでコンパイルし、それ以外の呼び出し先は portable 版のままです。」
AVX2 版の中のどの呼び出しでも、両側が同じ場所を使う。呼び出しは `listed` の型なら AVX2 版へ、違えば portable 版へ
行く（`version_at`、src/llvm_cpu.rs:514-518）。 -/
def Agrees (r : Rule) (calls : List Call) (root : Nat) : Prop :=
  ∀ c ∈ calls, Versioned r calls root c.caller → place c.ty true = place c.ty (listed r c.ty)

/-- 根 0 が、`mask8x32` を返す関数 1 を呼ぶ（`tally` と `below`）。 -/
theorem now_breaks : ¬ Agrees .now [⟨0, 1, .mask32⟩] 0 := by
  intro h
  exact absurd (h _ (List.mem_singleton.mpr rfl) .root) (by decide)

/-- 直した規則では、どの呼び出しグラフでも両側が一致する。 -/
theorem fixed_agrees (calls : List Call) (root : Nat) : Agrees .fixed calls root := by
  intro c _ _
  cases h : c.ty <;> rfl

/-- 呼び出しを替える先の版は、必ず作られている。 -/
theorem target_exists (h : c ∈ calls) (v : Versioned r calls root c.caller) (l : listed r c.ty = true) :
    Versioned r calls root c.callee := .call c h v l

/-- `mask8x32` を渡す呼び出しがないプログラムでは、できる版は今と同じ。 -/
theorem unchanged (h : ∀ c ∈ calls, c.ty ≠ .mask32) : Versioned .fixed calls root f ↔ Versioned .now calls root f := by
  constructor <;> intro v <;> induction v with
  | root => exact .root
  | call c hc _ l ih => exact .call c hc ih (by have := h c hc; revert l this; cases c.ty <;> simp [listed])
```
