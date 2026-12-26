# GC84 付録: データに入れた関数値を通る再帰と、`@terminates` の検査のモデル

関数の表と、関数値を 1 つ入れられるデータだけの小さい言語で、実行と、`src/effects.rs` の今の検査を並べて定義します。
今の検査は、GC84 の再現プログラム 1 を受理します（`knot_accepted`）が、このプログラムは、どれだけ深く実行しても終わりません（`knot_never_ends`）。
直した規則 `callsItself` は、関数型の表だけを見て決めます。再現プログラム 1 の型（`loop_rejected`）と、結果の型を通って戻る `Ping`・`Pong` の型（`ping_pong_rejected`）では真になり、受理を続ける型では偽になります（`ordinary_types_accepted`）。
`Arc.new_cyclic` で作る形は、型ではなくデータの循環を使うので、このモデルには入れていません。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! ### 1. 今の検査は、データに入れた関数値を通る再帰を見つけない（行番号は HEAD `53d32133` のもの）

関数の表。関数 0 が `@terminates` の関数。関数値を入れる場所（レコードのフィールドなど）は 1 つだけ。 -/

inductive Code
  | nop
  | call (f : Nat)       -- 名前での呼び出し
  | store (f : Nat)      -- 関数値を作って、データに入れる
  | callStored           -- データから取り出した関数値を呼ぶ
  | seq (a b : Code)

abbrev Program := Nat → Code

/-- 実行。`none` は、深さ `fuel` では終わらないこと。`docs/language/05-control-and-expressions.md` の「効果の表明」は、
`@terminates` が禁じる `diverge` を「`while`、再帰（自己末尾再帰を含む）」とし、検査を「構造的な十分条件」としている。 -/
def run (p : Program) : Nat → Code → Option Nat → Option (Option Nat)
  | 0, _, _ => none
  | _ + 1, .nop, data => some data
  | _ + 1, .store f, _ => some (some f)
  | n + 1, .call f, data => run p n (p f) data
  | _ + 1, .callStored, none => some none
  | n + 1, .callStored, some f => run p n (p f) (some f)
  | n + 1, .seq a b, data => (run p n a data).bind (run p n b)

/-- 参照のグラフの辺。`callStored` は `VALUE_CALL` の印だけで、辺にならない（`src/effects.rs` の `value_call`、1706 行）。 -/
def edges : Code → List Nat
  | .call f | .store f => [f]
  | .seq a b => edges a ++ edges b
  | _ => []

def reach (p : Program) : Nat → List Nat → List Nat
  | 0, found => found
  | n + 1, found => reach p n (found ++ found.flatMap fun f => edges (p f)).eraseDups

/-- `diverge` の源は、辺の循環だけ（3295〜3317 行）。`VALUE_CALL` の印は、関数 0 が関数値を受け取らないので消える（3383〜3385 行）。 -/
def accepted (p : Program) (size : Nat) : Bool :=
  (reach p size [0]).all fun f => !(reach p size (edges (p f))).contains f

/-- 再現プログラム 1 の `spin`。`let knot = Loop { step: \self k -> self.step self (k + 1) }` の後に `knot.step knot n`。関数 1 がラムダ。 -/
def knot : Program | 0 => .seq (.store 1) .callStored | _ => .callStored

theorem knot_accepted : accepted knot 2 = true := by decide

/-- `knot` は、どれだけ深く実行しても終わらない。 -/
theorem knot_never_ends (n : Nat) : run knot n (knot 0) none = none := by
  have lambda : ∀ n, run knot n .callStored (some 1) = none := by
    intro n; induction n with
    | zero => rfl
    | succ n ih => simpa [run, knot] using ih
  match n with
  | 0 | 1 => rfl
  | n + 2 => simpa [run, knot] using lambda (n + 1)

/-! ### 2. 直した規則: 関数値の型が、引数の位置を奇数回通って自分自身に戻れるなら、その呼び出しを `diverge` に数える -/

/-- プログラムに現れる関数型の表の 1 行。引数の型が運べる関数型と、結果の型が運べる関数型の番号。 -/
structure Arrow where
  parameters : List Nat
  result : List Nat

/-- 関数型 `f` から届く（関数型の番号, 通った引数の位置の数が奇数か）。 -/
def visit (types : List Arrow) : Nat → List (Nat × Bool) → List (Nat × Bool)
  | 0, found => found
  | n + 1, found => visit types n (found ++ found.flatMap fun (t, odd) =>
      match types[t]? with
      | some arrow => arrow.parameters.map (·, !odd) ++ arrow.result.map (·, odd)
      | none => []).eraseDups

def callsItself (types : List Arrow) (f : Nat) : Bool :=
  (visit types (2 * types.length) [(f, false)]).contains (f, true)

/-- `record Loop { step: ref Loop -> i64 -> i64 }`: `step` の引数が `step` を運ぶ。 -/
theorem loop_rejected : callsItself [⟨[0], []⟩] 0 = true := by decide

/-- `record Ping { make: i64 -> Pong }` と `record Pong { run: ref Ping -> i64 -> i64 }`: 結果の型を通って戻る。
引数だけをたどる規則では見つからない。 -/
theorem ping_pong_rejected : callsItself [⟨[], [1]⟩, ⟨[0], []⟩] 0 = true ∧ callsItself [⟨[], [1]⟩, ⟨[0], []⟩] 1 = true := by
  decide

/-- 受理を続ける型: `i64 -> i64`、`union Gen = Done | More of (i64 -> Gen)`（結果だけで戻る）、
`record Cont { run: (ref Cont -> i64) -> i64 }`（引数の位置を 2 回通って戻る）。 -/
theorem ordinary_types_accepted :
    callsItself [⟨[], []⟩] 0 = false ∧ callsItself [⟨[], [0]⟩] 0 = false ∧
    callsItself [⟨[1], []⟩, ⟨[0], []⟩] 0 = false := by
  decide
```
