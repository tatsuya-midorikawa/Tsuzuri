# GA93 付録: 「渡した関数は参照か、値か」の記録のモデル

簡約器が、渡された関数について持つ記録（`Known::borrowed`）を、`src/llvm_simplify.rs` の `peel_known_wrappers` から写し、式の型と比べます。
今の規則 `now` は、`ref *f` という式で型と食い違います。食い違うのは、鎖の最後の 2 つの関数がどちらも `own` なしで受け取るときだけです（`exactly`。鎖の長さは問いません）。GA93 の `total` と `scale` は、その最も短い例です（`one_and_two`）。
直した規則 `fixed` では、どの式でも一致します（`repaired`）。
最後の関数が渡された関数を呼ぶだけのときは、記録が誤っていても使われません。このモデルは、値として使う場合だけを扱います。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! コールバック `f` を関数から関数へ渡していく鎖を、簡約器（`src/llvm_simplify.rs`）が外側から 1 段ずつ展開するときの、
「`f` は参照か、値か」の記録。行番号は HEAD `53d32133` のもの。 -/

/-- 引数の書き方。`read` は `(i64 -> i64)`（読み取りの引数。LLVM では `ptr`）、
`own` は `own (i64 -> i64)`（LLVM では `%tz.closure`）。 -/
inductive Mode | read | own deriving DecidableEq

/-- `f` を渡す式。読み取りの引数へ渡すとき、検査器が `ref` を補う。 -/
inductive Arg
  | lambda             -- `\x -> …`、または関数の名前
  | param (m : Mode)   -- 展開中の関数の引数 `f`
  | borrow (a : Arg)   -- `ref a`（`Borrow`・`BorrowOperand`）
  | deref (a : Arg)    -- `*a`（`Dereference`）

/-- 式の型が参照か。値の LLVM での型は、これで決まる。 -/
def isRef : Arg → Bool
  | .lambda | .param .own | .deref _ => false
  | .param .read | .borrow _ => true

/-- `peel_known_wrappers`（511〜556 行）のループ。外側から 1 つずつ剥がし、そのたびに記録を上書きする。 -/
def peel (borrowed : Bool) : Arg → Bool
  | .borrow a => peel true a    -- 520〜525 行
  | .deref a => peel false a    -- 526〜529 行
  | _ => borrowed

inductive Rule | now | fixed

/-- `Known::borrowed`。`f` が参照かどうかの記録。 -/
def recorded : Rule → Arg → Bool
  | .now, a => peel (isRef a) a -- 517 行の値から始める
  | .fixed, a => isRef a        -- 直した規則。式の型だけで決める

/-- 展開した関数の `let f = …`（`inline_call` の 3304〜3357 行）は、記録が参照なら `ref` を、値ならクロージャを入れる。
変数 `f` の型は式の型なので、記録と型が違うと、LLVM の型が合わない。 -/
def invalid (r : Rule) (a : Arg) : Bool := recorded r a ≠ isRef a

/-- 引数が `to` の関数へ `f` を渡す式。`none` は、`main` が書いたラムダを渡す場合。 -/
def pass : Option Mode → (to : Mode) → Arg
  | none, .own => .lambda
  | none, .read => .borrow .lambda
  | some .own, .own => .param .own
  | some .own, .read => .borrow (.param .own)
  | some .read, .own => .deref (.param .read)
  | some .read, .read => .borrow (.deref (.param .read))

/-- `chain` の関数を外側から順に展開した後、最後の関数の `f` に入る式。`outer` は、1 つ外側の関数の引数の書き方。 -/
def last (outer : Option Mode) : (chain : List Mode) → Arg
  | [] => .lambda
  | [m] => pass outer m
  | m :: ms => last (some m) ms

/-- 1 段だけの鎖は正しい。`total` と `scale` の 2 段は誤る。 -/
theorem one_and_two : invalid .now (last none [.read]) = false ∧ invalid .now (last none [.own]) = false ∧
    invalid .now (last none [.read, .read]) = true := by decide

/-- 2 段以上の鎖は、最後の 2 つの関数がどちらも `read` のときに限って誤る。 -/
theorem exactly (ms : List Mode) (a b : Mode) :
    invalid .now (last none (ms ++ [a, b])) = decide (a = .read ∧ b = .read) := by
  have h : ∀ outer, last outer (ms ++ [a, b]) = pass (some a) b := by
    induction ms with
    | nil => intro; rfl
    | cons m ms ih => intro; cases ms <;> exact ih (some m)
  rw [h]; cases a <;> cases b <;> rfl

/-- 型だけで決める規則では、どの式でも記録と型が一致する。 -/
theorem repaired (a : Arg) : invalid .fixed a = false := by simp [invalid, recorded]
```
