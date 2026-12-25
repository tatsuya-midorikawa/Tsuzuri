# GD23 付録: 入れ子の呼び出しのローカル変数と、書き込みの事実の置き換えの最小のモデル

値の持ち主を、呼び出しの深さで表します。`main` の値は 0、`first` のローカル変数は 1、`open_page` のローカル変数は 2 です。`put` が、深さ `src` の変数の借用を、深さ `dst` の変数に書き込みます。
今の規則 `now` は、書き込み先が `main` の値のときだけ拒否するので、深さ 2 の借用を深さ 1 の変数に書き込むプログラムを受理します（`now_unsafe`）。
直した規則 `fixed` は深さを比べます。何段の入れ子でも、解放した値を読むプログラムだけを拒否します（`fixed_exact`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 入れ子の呼び出しで、内側の関数のローカル変数の借用を、外側の関数のローカル変数に書き込むプログラムと、書き込みの事実の置き換え。
行番号は、HEAD `53d32133` の `src/ownership/checker_body.rs` のもの。 -/

/-! 値の持ち主の深さ。0 は、事実を当てはめている本体（`main`）の値。1 は `main` が呼ぶ `first` のローカル変数、
2 は `first` が呼ぶ `open_page` のローカル変数。一般に、深さ `k + 1` の本体は、深さ `k` の本体が呼び出す。 -/

/-! ### 実行 -/

/-- `put` が、深さ `src` の変数の借用を、深さ `dst` の変数に書き込む。その後、深い本体から順に戻り、戻った本体のローカル変数は解放される。
`dst` の持ち主は、自分が戻る直前に、書き込まれた借用を読む。`live` は、まだ戻っていない本体の深さ。 -/
def finish (src dst : Nat) : (live : Nat) → Option Unit
  | 0 => if src = 0 then some () else none
  | live + 1 =>
    if live + 1 = dst then (if src ≤ live + 1 then some () else none)   -- `deref seen[0]`
    else finish src dst live                                            -- 深さ `live + 1` のローカル変数を解放する
def run (src dst : Nat) : Option Unit := finish src dst (max src dst)

/-! ### 検査。`main` で、`first` と `open_page` の事実を置き換え、`put` の事実「引数 0 を引数 1 の先に書き込む」を調べる -/

/-- 置き換えた引数（`Arg`）。 -/
structure Arg where
  isLocal : Bool   -- `Source.local`。どの本体のローカル変数かは、記録されない（4770-4773、5993-6094 行）
  external : Bool  -- `main` が渡した値を持つ
  level : Nat      -- 直した規則で足す: 何段目の本体のローカル変数か
def argOf (d : Nat) : Arg := ⟨d ≠ 0, d = 0, d⟩

inductive Rule | now | fixed deriving DecidableEq
/-- 今の規則は、借用がローカル変数のもので、書き込み先が `main` の渡した値のときだけ、`E1013` にする（`apply_facts_once` の書き込みの検査）。
直した規則は、書き込み先の本体が、借用の持ち主の本体より外側にあるときに `E1013` にする。 -/
def rejects : Rule → (src dst : Arg) → Bool
  | .now, src, dst => src.isLocal && dst.external
  | .fixed, src, dst => dst.level < src.level
def accepts (r : Rule) (src dst : Nat) : Bool := !rejects r (argOf src) (argOf dst)

/-- 「現状」のプログラム: `open_page`（深さ 2）の `page` の借用を、`first`（深さ 1）の `seen` に書き込む。今の規則は受理する。 -/
theorem now_unsafe : accepts .now 2 1 ∧ run 2 1 = none := by decide
/-- `main` の変数に書き込む形は、今も拒否される。 -/
theorem now_external : accepts .now 2 0 = false ∧ run 2 0 = none := by decide

theorem finish_ok (src dst : Nat) (h : src ≤ dst) : ∀ live, dst ≤ live → finish src dst live = some () := by
  intro live
  induction live with
  | zero => intro _; have : src = 0 := by omega
            simp [finish, this]
  | succ n ih => intro _; by_cases e : n + 1 = dst
                 · simp [finish, e, h]
                 · simp [finish, e, ih (by omega)]
theorem finish_bad (src dst : Nat) (h : dst < src) : ∀ live, dst ≤ live → finish src dst live = none := by
  intro live
  induction live with
  | zero => intro _; have : src ≠ 0 := by omega
            simp [finish, this]
  | succ n ih => intro _; by_cases e : n + 1 = dst
                 · simp [finish, e]; omega
                 · simp [finish, e, ih (by omega)]
/-- 直した規則は、何段の入れ子でも、実行で解放した値を読むプログラムだけを拒否する。同じ本体の変数どうしの書き込み（`src = dst`）は受理する。 -/
theorem fixed_exact (src dst : Nat) : accepts .fixed src dst = (run src dst).isSome := by
  by_cases h : src ≤ dst
  · have := finish_ok src dst h (max src dst) (by omega)
    rw [run, this]; simp [accepts, rejects, argOf, h]
  · have := finish_bad src dst (by omega) (max src dst) (by omega)
    rw [run, this]; simp [accepts, rejects, argOf]; omega
```
