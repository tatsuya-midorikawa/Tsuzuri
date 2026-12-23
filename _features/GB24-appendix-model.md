# GB24 付録: 途中で抜けることがある文の後ろの行の、カバレッジの回数のモデル

1 つの関数の本体について、実行した行と、`src/coverage.rs` の region から報告される行を並べて定義します。今の規則は、`return 0` で抜けた後の 4 行目を実行済みと報告します（`now_reports_a_line_not_run`）。
途中で抜けることがある文の次から新しい region を始める規則では、どの本体のどの実行でも、報告される行と実行した行が一致します（`fixed_is_exact`）。途中で抜ける文がない本体では、region は今と同じです（`unchanged`）。
ループと `let!`（チケットの B）は、このモデルに入れていません。Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 1 つの関数の本体。行番号は HEAD `53d32133` のもの。 -/

inductive Code
  | line (n : Nat)            -- 行 `n` の文
  | leave (n : Nat)           -- 行 `n` の文。実行の途中で本体を抜けることがある（`return` を含む文など）
  | seq (a b : Code)          -- ブロックの文の並び
  | branch (n : Nat) (a b : Code) -- 行 `n` の `if`。`a` と `b` は別の region になる
  deriving DecidableEq

/-! ### 実行（02-io-trap-debug-test.md の「成功したテストが実行した利用者コードの行」） -/

/-- 実行した行、残りの選択、最後まで進んだか。選択の列 `o` が分岐と途中の終了を決める（足りなければ `false`）。 -/
def exec : Code → List Bool → List Nat × List Bool × Bool
  | .line n, o => ([n], o, true)
  | .leave n, o => ([n], o.tail, !o.headD false)
  | .seq a b, o =>
    let p := exec a o
    if p.2.2 then let q := exec b p.2.1; (p.1 ++ q.1, q.2) else p
  | .branch n a b, o =>
    let p := if o.headD false then exec a o.tail else exec b o.tail
    (n :: p.1, p.2)

/-! ### `src/coverage.rs` の `plan`（113 行）と、`FunctionEmitter::cover`（src/llvm/emitter_expr.rs:850）のカウンター -/

def mayLeave : Code → Bool
  | .line _ => false
  | .leave _ => true
  | .seq a b | .branch _ a b => mayLeave a || mayLeave b

/-- 今の region に入る行。`fixed` は、抜けることがある文の次から新しい region を始める規則。 -/
def region (fixed : Bool) : Code → List Nat
  | .line n | .leave n | .branch n _ _ => [n] -- 分岐の中は `enter`（src/coverage.rs:132）が別の region にする
  | .seq a b => region fixed a ++ (if fixed && mayLeave a then [] else region fixed b) -- 今の規則は src/coverage.rs:188 の `_ =>`

/-- 実行中に新しく入った region の行。region の先頭を通ると、その region の全部の行が数えられる。 -/
def entered (fixed : Bool) : Code → List Bool → List Nat
  | .line _, _ | .leave _, _ => []
  | .seq a b, o =>
    let p := exec a o
    entered fixed a o ++
      if p.2.2 then (if fixed && mayLeave a then region fixed b else []) ++ entered fixed b p.2.1 else []
  | .branch _ a b, o =>
    if o.headD false then region fixed a ++ entered fixed a o.tail else region fixed b ++ entered fixed b o.tail

/-- 回数が 1 以上と報告される行。 -/
def report (fixed : Bool) (c : Code) (o : List Bool) : List Nat := region fixed c ++ entered fixed c o

/-- `if xs.length == 0 then return 0`（2・3 行）と、その次の 4 行。 -/
def average : Code := .seq (.branch 2 (.leave 3) (.line 2)) (.line 4)

theorem now_reports_a_line_not_run :
    4 ∈ report false average [true, true] ∧ 4 ∉ (exec average [true, true]).1 := by decide

theorem leaves (c : Code) : ∀ o, (exec c o).2.2 = false → mayLeave c = true := by
  induction c <;> grind [exec, mayLeave]

/-- 直した規則では、どの本体のどの実行でも、報告される行と実行した行が一致する。 -/
theorem fixed_is_exact (c : Code) : ∀ o n, n ∈ report true c o ↔ n ∈ (exec c o).1 := by
  induction c <;> grind [report, region, entered, exec, leaves]

/-- 途中で抜ける文がない本体では、region は今と同じ。 -/
theorem unchanged (c : Code) : mayLeave c = false → region true c = region false c ∧
    ∀ o, entered true c o = entered false c o := by
  induction c <;> grind [region, entered, mayLeave]
```
