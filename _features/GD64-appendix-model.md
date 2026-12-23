# GD64 付録: 演算子の左のオペランドの借用と、右のオペランドの操作のモデル

左のオペランド `line` の型を 3 種類（借用を持てない型、参照か関数値を持つ型、排他参照も持つ型）に分け、借用検査が借用したままにする場所と、比較のメソッドが後で読む値を並べて定義します。
今の規則 `lent` は、参照か関数値を持つ型で `line` の借用を残しません。右のオペランドが `line` を move すると、メソッドは解放済みの値を読み（`reads_moved`）、書き換えると、書き換えた後の値を読みます（`reads_changed`）。
GD64 の「進め方」1 の規則 `repaired` は、型によらず `line` の借用を足します。操作が 2 つまでのすべての右のオペランドで、受理される比較は元の値を読み（`repaired_is_sound`）、`line` を move も変更もしない式の判定は変わりません（`nothing_else_changes`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! `line == …` の左のオペランド。検査は `src/ownership/checker_body.rs` を写したもので、行番号は
HEAD `53d32133` のもの。実行は、比較のメソッドが左のオペランドの場所に見つける値を求める。 -/

/-- ローカル変数。`line` が左のオペランド、`source` は `line.source` が借用する文字列。 -/
inductive Var | source | line | other
  deriving DecidableEq

/-- `line` の型。 -/
inductive Kind
  | plain      -- `record Line { text: string }`
  | shared     -- `ref` か関数値のフィールドを持つ（`Type::carries_loans`）
  | exclusive  -- `ref mut` のフィールドも持つ（`Type::holds_exclusive_record`）
  deriving DecidableEq

/-- 右のオペランドが、値を返す前にすること。 -/
inductive Act
  | read (v : Var)   -- `ref v`、`v.length`
  | move (v : Var)   -- `tidy v`
  | write (v : Var)  -- `v = …`、`skip (ref mut v)`
  deriving DecidableEq

/-! ### 検査 -/

/-- 右のオペランドを調べる間、借用したままにする場所。`read_places` の `Use::Read` と
`eval_read_with_holder_guard`。 -/
def lent : Kind → List Var
  | .plain => [.line]               -- 7250〜7254 行: 場所そのものの借用
  | .shared => [.source]            -- 7211〜7244 行: 値の中に入っている借用だけ
  | .exclusive => [.source, .line]  -- 9637〜9643 行: 場所の借用も足す

/-- 直した規則: 型によらず、場所の借用を足す。 -/
def repaired (k : Kind) : List Var := .line :: lent k

/-- 借用した場所の move と変更は `E1014`。右のオペランドの全部の操作を調べる。 -/
def accepts (lent : List Var) (right : List Act) : Bool :=
  right.all fun
    | .read _ => true
    | .move v | .write v => !lent.contains v

/-! ### 実行（`docs/language/01-overview-and-declarations.md`）
「左辺から右辺の順序でメモリ上の場所を共有借用し」。メソッドは、両方のオペランドの後で場所を読む。 -/

/-- 変数の中身。`some 0` は元の値、`some 1` は書き換えた値、`none` は move した後。 -/
def step (memory : Var → Option Nat) : Act → Var → Option Nat
  | .read _ => memory
  | .move v => fun w => if w = v then none else memory w
  | .write v => fun w => if w = v then some 1 else memory w

/-- メソッドが左のオペランドの場所に見つける値。 -/
def found (right : List Act) : Option Nat := right.foldl step (fun _ => some 0) .line

/-! ### 結果 -/

/-- `line == tidy line`: 受理され、メソッドは move した（解放済みの）値を読む。 -/
theorem reads_moved : accepts (lent .shared) [.move .line] = true ∧ found [.move .line] = none := by
  decide

/-- `cur != skip (ref mut cur)`: 受理され、メソッドは書き換えた後の値を読む。 -/
theorem reads_changed :
    accepts (lent .shared) [.write .line] = true ∧ found [.write .line] = some 1 := by decide

/-- ほかの 2 種類の型では、今も拒否される。 -/
theorem others_are_rejected : ∀ k ∈ [Kind.plain, .exclusive], ∀ act ∈ [Act.move .line, .write .line],
    accepts (lent k) [act] = false := by decide

def kinds : List Kind := [.plain, .shared, .exclusive]
def acts : List Act := [Var.source, .line, .other].flatMap fun v => [.read v, .move v, .write v]
/-- 操作が 2 つまでの、すべての右のオペランド。 -/
def rights : List (List Act) := [[]] ++ acts.map ([·]) ++ acts.flatMap fun a => acts.map ([a, ·])

/-- 直した規則が受理する比較は、左のオペランドの元の値を読む。 -/
theorem repaired_is_sound : ∀ k ∈ kinds, ∀ right ∈ rights,
    accepts (repaired k) right = true → found right = some 0 := by decide

/-- `line` を move も変更もしない右のオペランドの判定は、今と変わらない。 -/
theorem nothing_else_changes : ∀ k ∈ kinds, ∀ right ∈ rights,
    .move .line ∉ right → .write .line ∉ right →
    accepts (repaired k) right = accepts (lent k) right := by decide
```
