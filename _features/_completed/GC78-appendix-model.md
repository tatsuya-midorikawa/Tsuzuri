# GC78 付録: 関数を呼ぶ式の種類ごとの、純粋性の検査と実行のモデル

関数の表と、その本体だけの小さい言語で、実行（効果が起きた回数）と、`src/pure_rules.rs` の検査を並べて定義します。
要素のメソッドを通る効果は、今の規則 `now` でも、[GA64](GA64-pure-rules-pipe-and-comprehension-bypass.md) の修正の後の規則 `afterGA64` でも見逃されます（`method_effect_is_hidden`）。
すべての呼び出しを調べる規則 `fixed` は、効果が起きるプログラムを、関数の数や呼び出しの深さによらず 1 つも受理しません（`fixed_is_sound`）。
関数値への参照をすべて辺にする案は、呼ばない関数値を作るだけの、効果のないプログラムも拒否します（`references_are_not_calls`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 関数の表と、その本体だけの小さい言語。関数 0 が `pure def`、ほかは通常の `def` とインスタンスのメソッド。
行番号は HEAD `53d32133` のもの。 -/

/-- 関数を呼ぶ式の種類。`method` は、文字列補間と、タプル・配列・リストの比較・`Hash`・`Display` が呼ぶ、要素のメソッド。 -/
inductive Site | call | pipe | init | method
  deriving DecidableEq

inductive Code
  | nop
  | effect                      -- `Atomic.fetch_add` など
  | value (f : Nat)             -- 関数値を作るだけで、呼ばない
  | use (s : Site) (f : Nat)    -- `f x`、`x |> f`、`new [T] (n, f)`、`$"{x}"`
  | seq (a b : Code)
  deriving DecidableEq

abbrev Program := Nat → Code

/-- 実行で効果が起きた回数。呼び出しの深さは `fuel` まで数える。`docs/language/01-overview-and-declarations.md` の
「純粋関数（`pure def`）」は、「到達する処理に外部入出力、時計、共有可変状態、
tzroutine の起動と待ち、GPU、dyn、利用者の Drop がないことを検査します。」と定める。 -/
def run (p : Program) : Nat → Code → Nat
  | 0, _ => 0
  | _ + 1, .nop | _ + 1, .value _ => 0
  | _ + 1, .effect => 1
  | n + 1, .use _ f => run p n (p f)
  | n + 1, .seq a b => run p n a + run p n b

/-! ### 検査（`src/pure_rules.rs`） -/

/-- `scan_body`（589 行）が見つける、本体そのものの効果。 -/
def dirty : Code → Bool
  | .effect => true
  | .seq a b => dirty a || dirty b
  | _ => false

/-- 呼び出しのグラフの辺（`edges`）。`follows s` は、式の種類 `s` が呼ぶ関数を調べるかどうか。
`refs` は、呼ばない関数値にも辺を張る案。 -/
def edges (follows : Site → Bool) (refs : Bool) : Code → List Nat
  | .use s f => if follows s then [f] else []
  | .value f => if refs then [f] else []
  | .seq a b => edges follows refs a ++ edges follows refs b
  | _ => []

/-- `witness_from`（972 行）: 辺で届くすべての本体に効果がなければ受理する。 -/
def reach (follows : Site → Bool) (refs : Bool) (p : Program) : Nat → List Nat → List Nat
  | 0, found => found
  | n + 1, found => reach follows refs p n (found ++ found.flatMap fun f => edges follows refs (p f)).eraseDups

def accepts (follows : Site → Bool) (refs : Bool) (size : Nat) (p : Program) : Bool :=
  let found := reach follows refs p size [0]
  found.contains 0 && found.all fun f => !dirty (p f) && (edges follows refs (p f)).all found.contains

/-- 今の規則。`K::Call`（714 行）が呼ぶ関数だけを調べる。 -/
def now : Site → Bool | .call => true | _ => false
/-- GA64 の修正の後。`|>` と `new` の初期化の関数も調べるが、`K::StructuralCompare` など（822〜825 行）は「効果なし」のまま。 -/
def afterGA64 : Site → Bool | .method => false | _ => true
/-- 直した規則。関数を呼ぶ式は、すべて `K::Call` と同じに調べる。 -/
def fixed : Site → Bool := fun _ => true

def two (root callee : Code) : Program | 0 => root | _ => callee

/-- 反例: `$"{ticket}"` が呼ぶ `Display` の実装に効果がある。直接の呼び出しなら拒否するのに、今も、GA64 の修正の後も受理する。 -/
theorem method_effect_is_hidden :
    accepts now false 2 (two (.use .call 1) .effect) = false ∧
    accepts now false 2 (two (.use .method 1) .effect) = true ∧
    accepts afterGA64 false 2 (two (.use .method 1) .effect) = true ∧
    run (two (.use .method 1) .effect) 2 (.use .method 1) = 1 := by
  decide

/-! ### 直した規則は、効果が起きるプログラムを 1 つも受理しない（関数の数と呼び出しの深さによらない） -/

theorem run_clean (p : Program) (S : List Nat)
    (clean : ∀ f ∈ S, dirty (p f) = false ∧ ∀ g ∈ edges fixed false (p f), g ∈ S) :
    ∀ (n : Nat) (c : Code), dirty c = false → (∀ g ∈ edges fixed false c, g ∈ S) → run p n c = 0 := by
  intro n
  induction n with
  | zero => intro c _ _; rfl
  | succ n ih =>
    intro c own reached
    cases c with
    | nop | value _ => rfl
    | effect => simp [dirty] at own
    | use s f =>
      have h := clean f (reached f (by simp [edges, fixed]))
      exact ih (p f) h.1 h.2
    | seq a b =>
      simp only [dirty, Bool.or_eq_false_iff] at own
      simp only [run, ih a own.1 fun g h => reached g (by simp [edges, h]),
        ih b own.2 fun g h => reached g (by simp [edges, h])]

theorem fixed_is_sound (size : Nat) (p : Program) (ok : accepts fixed false size p = true) (n : Nat) :
    run p n (p 0) = 0 := by
  simp only [accepts, Bool.and_eq_true, List.all_eq_true, Bool.not_eq_true'] at ok
  have clean := fun f (h : f ∈ reach fixed false p size [0]) =>
    And.intro (ok.2 f h).1 fun g hg => List.contains_iff_mem.mp ((ok.2 f h).2 g hg)
  have root := clean 0 (List.contains_iff_mem.mp ok.1)
  exact run_clean p _ clean n _ root.1 root.2

/-- 関数値への参照をすべて辺にする案は、純粋でない関数から遅延 `IO` を組み立てるだけのプログラムも拒否する。 -/
theorem references_are_not_calls :
    accepts fixed false 2 (two (.value 1) .effect) = true ∧ accepts fixed true 2 (two (.value 1) .effect) = false ∧
    ∀ n < 4, run (two (.value 1) .effect) n (.value 1) = 0 := by
  decide
```
