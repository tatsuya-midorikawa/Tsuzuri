# GB85 付録: `ref (値)` の一時値の寿命と、それを変える簡約のモデル

`ref (値)` の一時値の寿命だけを持つ小さい言語で、式の実行と、`src/llvm_simplify.rs` の書き換えを並べて定義します。実行の結果は、一時値を作る・読む・解放する・ほかの処理をする、の 4 種類の出来事の列です。
チケットの A のモデルです。今の規則（`check = false`）では、ブロックか `let` を取り除いた一時値の解放が、後の処理より遅れます（`now_drops_too_late`）。
直した規則（`check = true`）は、一時値を残す式の評価単位を取り除きません。どの式でも、出来事とその順序は変わりません（`repaired`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! `ref (値)` の一時値の寿命だけを持つ言語。`n` は一時値の番号。行番号は HEAD `53d32133` のもの。 -/

inductive Exp
  | say (n : Nat)              -- ほかの処理。`work n`
  | lend (n : Nat)             -- `(ref (make n)).id`。一時値を作り、借りて読む
  | two (a b : Exp)            -- `a + b`。1 つの評価単位
  | block (a : Exp)            -- `{ a }`。本体に束縛が残らないラムダの呼び出し `(\k -> a) 1` も同じ
  | forward (a b : Exp)        -- `let y = a; match y with | _ -> b`
  | subject (a b : Exp)        -- `match a with | _ -> b`
  deriving DecidableEq

inductive Event | made (n : Nat) | read (n : Nat) | drop (n : Nat) | said (n : Nat) deriving DecidableEq

/-- `docs/language/03-types-and-memory.md` の「Ownership / Borrowing」: 一時値は「包含する最小の文（`let` 初期化式、式文、ブロック末尾式、
分岐アームや条件式の評価単位）の終端まで生存する」、「文の終端で逆順に破棄（中略）されます」。`src/llvm/emitter_expr.rs:3412-3417` は、
一時値をいちばん内側のスコープに登録する。`live` は、今の評価単位の一時値（新しい順）。結果は、起きた順の出来事と、その後の `live`。 -/
def run : Exp → (live : List Nat) → List Event × List Nat
  | .say n, live => ([.said n], live)
  | .lend n, live => ([.made n, .read n], n :: live)
  | .two a b, live => let p := run a live; let q := run b p.2; (p.1 ++ q.1, q.2)
  | .block a, live => let p := run a []; (p.1 ++ p.2.map .drop, live)
  | .forward a b, live =>
    let p := run a []; let q := run b []; (p.1 ++ p.2.map .drop ++ q.1 ++ q.2.map .drop, live)
  | .subject a b, live =>                               -- `match` の全体が 1 つの単位（`src/llvm_control.rs:1433`）
    let p := run a []; let q := run b []; (p.1 ++ q.1 ++ q.2.map .drop ++ p.2.map .drop, live)

/-- 評価単位に一時値を残す式。 -/
def lends : Exp → Bool
  | .lend _ => true
  | .two a b => lends a || lends b
  | _ => false

/-- `src/llvm_simplify.rs`。`check` は、直した規則かどうか。 -/
def simplify (check : Bool) : Exp → Exp
  | .say n => .say n
  | .lend n => .lend n
  | .two a b => .two (simplify check a) (simplify check b)
  | .block a =>                                         -- `rewrite_block`、1202-1212 行と、`inline_call`、3396-3408 行
    if check && lends (simplify check a) then .block (simplify check a) else simplify check a
  | .forward a b =>                                     -- 規則 F、1234 行
    if check && lends (simplify check a) then .forward (simplify check a) (simplify check b)
    else .subject (simplify check a) (simplify check b)
  | .subject a b => .subject (simplify check a) (simplify check b)

/-- A: `({ (ref (Guard { id: 1 })).id }) + work 2` と、`let size = (ref (…)).…; match size with …`。解放が `work 2` の後になる。 -/
theorem now_drops_too_late :
    (run (.two (.block (.lend 1)) (.say 2)) []).1 = [.made 1, .read 1, .drop 1, .said 2] ∧
    (run (.block (simplify false (.two (.block (.lend 1)) (.say 2)))) []).1 = [.made 1, .read 1, .said 2, .drop 1] ∧
    (run (.forward (.lend 1) (.say 2)) []).1 = [.made 1, .read 1, .drop 1, .said 2] ∧
    (run (simplify false (.forward (.lend 1) (.say 2))) []).1 = [.made 1, .read 1, .said 2, .drop 1] := by decide

/-! ### 直した規則は、すべての式で、出来事とその順序を変えない -/

theorem quiet (e : Exp) : lends e = false → ∀ live, run e live = ((run e []).1, live) := by
  induction e <;> grind [lends, run]

theorem repaired (e : Exp) : ∀ live, run (simplify true e) live = run e live := by
  induction e <;> grind [simplify, run, quiet]
```
