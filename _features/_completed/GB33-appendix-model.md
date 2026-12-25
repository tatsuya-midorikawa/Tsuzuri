# GB33 付録: 後ろの引数の中でジャンプしたときの解放の順のモデル

`src/llvm_simplify.rs` の `inline_call`（HEAD `53d32133`）が、呼び出しの引数をブロックの束縛に変えたときに、後ろの引数の中のジャンプで解放する順がどう変わるかを表すモデルです。値の番号は、作った順です。
`jump_reorders` が今の誤りです。`jump_fixed` は、ジャンプする引数より前に解放の要る引数がなければ、展開しても順が変わらないことを示します。チケットの「進め方」1 は、この場合だけ展開を許します。

```lean
/-! ### 後ろの引数の途中で、呼び出しを抜けるジャンプ -/

/-- 言語の意味（`docs/language/05-control-and-expressions.md` の「for / while」）:「まだ解放していない式の一時値（評価を終えた引数など）を作った逆の順に解放し、
次に抜けるスコープの変数を内側から束縛の逆順に解放します」。`outer` は外側の呼び出しの、`done` はこの呼び出しの、
評価を終えた引数。`inner` は、ジャンプする引数の中のブロックの変数。 -/
def jumped (outer done inner : List Nat) : List Nat := (outer ++ done).reverse ++ inner.reverse

/-- 展開した後。`done` は、`inner` のブロックを囲むブロックの変数になる（`src/llvm/emitter_expr.rs:7506-7544`）。 -/
def jumpedInlined (outer done inner : List Nat) : List Nat := outer.reverse ++ (done ++ inner).reverse

theorem jump_reorders :
    jumped [1] [2] [] = [2, 1] ∧ jumpedInlined [1] [2] [] = [1, 2] ∧
    jumped [] [1] [2] = [1, 2] ∧ jumpedInlined [] [1] [2] = [2, 1] := by decide

/-- ジャンプする引数より前に、解放の要る引数がなければ、順は変わらない。 -/
theorem jump_fixed (outer inner : List Nat) : jumped outer [] inner = jumpedInlined outer [] inner := by
  simp [jumped, jumpedInlined]
```
