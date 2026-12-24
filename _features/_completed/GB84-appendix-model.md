# GB84 付録: 値を場所に置き換える簡約のモデル

`let mut x` が 1 つだけの小さい言語で、式の実行と、`src/llvm_simplify.rs` の書き換えを並べて定義します。
今の規則（`keep = false`）は、値の位置にあった `x` を変数そのものに戻すので、代入の後の `x` を読みます。`for item in { queue }`、引数をそのまま返す関数の呼び出し、既知のコンストラクタの `match`、`if` のブランチ（`now_reads_the_new_value`）と、`let current = state; match current with …`（`now_forwards_the_variable`）の 5 つの形で、値が変わります。
直した規則（`keep = true`）は、値の位置に置く場所を空のブロックに入れたままにします。どの式でも、値と、評価した後の `x` は変わりません（`repaired`）。
ガードのない `match` が場所を直接調べてよいという例外（チケットの「進め方」1）は、このモデルに入れていません。例外は、チケットに書いた 6,346 個のプログラムの実行で確かめました。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! `let mut x` が 1 つだけの言語。行番号は HEAD `53d32133` のもの。 -/

inductive Exp
  | x                           -- 変数 `x`。場所
  | num (n : Nat)               -- 新しい値
  | block (e : Exp)             -- `{ e }`
  | bind (e : Exp)              -- `{ let y = e; y }`。引数をそのまま返す関数の呼び出しも、展開するとこの形になる
  | known (e : Exp)             -- `match Maybe.Some 1 with | Maybe.Some _ -> e | Maybe.None -> …`
  | ite (c : Bool) (a b : Exp)  -- `if c then a else b`
  | use (e next : Exp)          -- `e` をオペランドとして評価し、`x = next` を実行した後で、オペランドを読む。
                                -- `for item in e do { x = next; … item … }`、`f e ({ x = next; … })`、
                                -- `match e with | k when { x = next; true } -> k`
  | forward (e next : Exp)      -- `let y = e; match y with | k when { x = next; true } -> k`
  deriving DecidableEq

/-! ### 実行
場所のオペランドは変数そのものである（`src/llvm_control.rs:1441-1443` の `bind_alias`、`src/llvm/emitter_expr.rs:3430` の `place`）。
場所でない式は値になり、その値は一時スロットに入る。`docs/language/05-control-and-expressions.md` の「単一式ブロックで値化して」。 -/

inductive Operand | place | value (n : Nat) deriving DecidableEq

/-- `x` が `s` のときに、オペランドを読む。`x` が配列なら、場所は、代入で解放された要素を読むこともある。 -/
def Operand.read (s : Nat) : Operand → Nat
  | .place => s
  | .value n => n

/-- 場所の値を取り出す。 -/
def take (r : Operand × Nat) : Operand × Nat := (.value (r.1.read r.2), r.2)

/-- `x` が `s` のときに式を評価した結果のオペランドと、その後の `x`。 -/
def run : Exp → Nat → Operand × Nat
  | .x, s => (.place, s)
  | .num n, s => (.value n, s)
  | .block e, s | .bind e, s | .known e, s => take (run e s)
  | .ite c a b, s => take (if c then run a s else run b s)
  | .use e next, s =>
    let p := run e s; let q := run next p.2; let x := q.1.read q.2
    (.value (p.1.read x), x)
  | .forward e next, s =>
    let p := take (run e s); let q := run next p.2; let x := q.1.read q.2
    (.value (p.1.read x), x)

/-! ### 簡約（`src/llvm_simplify.rs`）。`keep` は、直した規則かどうか -/

/-- 値だった位置に `e` を置く。直した規則では、場所を空のブロックに入れたままにする。 -/
def asValue (keep : Bool) : Exp → Exp
  | .x => if keep then .block .x else .x
  | e => e

/-- 規則 G の巻き上げ（1325-1375 行）と規則 H（1774-1796 行）: `match` を、サブジェクトのブロックの外と、`if` のブランチの中へ動かす。 -/
def consume (keep : Bool) : Exp → Exp → Exp
  | .block e, next => if keep ∧ e = .x then .use (.block .x) next else consume keep e next
  | .ite c a b, next =>
    .ite c (if keep ∧ a = .x then .use (.block .x) next else consume keep a next)
           (if keep ∧ b = .x then .use (.block .x) next else consume keep b next)
  | e, next => .use e next

def simplify (keep : Bool) : Exp → Exp
  | .x => .x
  | .num n => .num n
  | .block e => asValue keep (simplify keep e)                 -- `rewrite_block`、1202-1205 行
  | .bind e => asValue keep (simplify keep e)                  -- 1206-1212 行と、`inline_call` の 3396-3408 行
  | .known e => asValue keep (simplify keep e)                 -- 規則 G の結果、1486-1503 行と 1581-1584 行
  | .ite c a b => .ite c (simplify keep a) (simplify keep b)
  | .use e next => consume keep (simplify keep e) (simplify keep next)
  | .forward e next =>                                         -- 規則 F、1234 行
    if keep ∧ simplify keep e = .x then .forward .x (simplify keep next)
    else consume keep (simplify keep e) (simplify keep next)

/-- `x` が `s` のときの、式の値。 -/
def value (e : Exp) (s : Nat) : Nat := (run e s).1.read (run e s).2

/-- `for item in { queue } do queue = …`: 1 ではなく、代入の後の 1000 を読む。関数の呼び出し、既知のコンストラクタ、`if` のブランチでも同じ。 -/
theorem now_reads_the_new_value :
    value (.use (.block .x) (.num 1000)) 1 = 1 ∧ value (simplify false (.use (.block .x) (.num 1000))) 1 = 1000 ∧
    value (simplify false (.use (.bind .x) (.num 1000))) 1 = 1000 ∧
    value (simplify false (.use (.known .x) (.num 1000))) 1 = 1000 ∧
    value (simplify false (.use (.ite true .x (.num 0)) (.num 1000))) 1 = 1000 := by decide

/-- `let current = state; match current with | Running k when { state = Stopped; … } -> k`。 -/
theorem now_forwards_the_variable :
    value (.forward .x (.num 200)) 5 = 5 ∧ value (simplify false (.forward .x (.num 200))) 5 = 200 := by decide

/-! ### 直した規則は、すべての式で値も代入も変えない -/

theorem place_only (e : Exp) (s : Nat) (h : e ≠ .x) : take (run e s) = run e s := by
  cases e <;> simp_all [run, take, Operand.read]

theorem consume_same (e next : Exp) (s : Nat) : run (consume true e next) s = run (.use e next) s := by
  induction e generalizing s <;> grind [consume, run, take, Operand.read, place_only]

theorem consume_ne (e next : Exp) : consume true e next ≠ .x := by
  induction e <;> grind [consume]

theorem repaired (e : Exp) : (simplify true e = .x ↔ e = .x) ∧ ∀ s, run (simplify true e) s = run e s := by
  induction e with
  | use e next h1 h2 => exact ⟨by simp [simplify, consume_ne], fun s => by grind [simplify, run, consume_same]⟩
  | forward e next h1 h2 => grind [simplify, run, consume_same, consume_ne, place_only]
  | _ => grind [simplify, asValue, run, place_only]
```
