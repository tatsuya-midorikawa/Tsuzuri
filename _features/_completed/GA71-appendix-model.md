# GA71 付録: パイプの左辺を先に評価する束縛のモデル

`左辺 |> { let k = …; \p -> 本体 }` の実行と、`src/llvm_simplify.rs` がこの式を `let` の列に直す規則を並べて定義します。
今の規則（`now`）は、変数の借用では変数の中身を束縛するので、書き込みがコピーに届きます（`now_loses_the_write`）。過剰適用では、貸した一時値の式をそのまま束縛するので、コンパイラが panic します（`now_panics`。GA70 の経路 3）。
直した規則（`fixed`）は、場所の借用は借用のまま、一時値は値を束縛してから貸します。2 つの反例は、どちらも簡約の前と同じ値になります。このモデルは値だけを比べ、一時値を解放する時点は入れていません。解放の時点も合わせるには、一時値を貸すパイプを書き換えずに残します（GA71 の「追加の調査結果」）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! `左辺 |> { let k = …; \p -> 本体 }` の簡約。変数は番号で表す。行番号は HEAD `53d32133` のもの。 -/

inductive Exp
  | num (n : Nat)
  | var (x : Nat)                             -- 変数。場所だが、`let` の初期化式と演算子では中身を読む
  | ref (x : Nat)                             -- `ref x`・`ref mut x`。場所の借用（`Borrow`）
  | operand (e : Exp)                         -- 一時値の借用（`BorrowOperand`）。呼び出しの実引数だけに書ける
  | deref (e : Exp)
  | add (a b : Exp)
  | store (p e : Exp)                         -- `deref p = e`。値は `e`
  | letIn (x : Nat) (init body : Exp)
  | pipe (arg : Exp) (k : Nat) (init : Exp) (p : Nat) (body : Exp)  -- `arg |> { let k = init; \p -> body }`
  deriving DecidableEq

inductive Val | num (n : Nat) | ptr (x : Nat) deriving DecidableEq

abbrev Env := List (Nat × Val)
def Env.get (s : Env) (x : Nat) : Option Val := (s.find? (·.1 = x)).map (·.2)
def Env.set (s : Env) (x : Nat) (v : Val) : Env := (x, v) :: s.filter (·.1 ≠ x)

/-- 一時値を持つスロット。 -/
def slot : Nat := 100

def addVal : Val → Val → Option Val
  | .num m, .num n => some (.num (m + n))
  | _, _ => none

/-- 値と、その後の変数。`none` は、型の付かない式か、コンパイラの panic。実引数でない位置の `BorrowOperand` は、
`src/llvm/emitter_expr.rs:3217-3221` の `unreachable!` でコンパイラが panic する。 -/
def run : Exp → Env → Option (Val × Env)
  | .num n, s => some (.num n, s)
  | .var x, s => (s.get x).map (·, s)
  | .ref x, s => some (.ptr x, s)
  | .operand _, _ => none
  | .deref e, s => do match ← run e s with
    | (.ptr x, s) => (s.get x).map (·, s)
    | _ => none
  | .add a b, s => do let (v, s) ← run a s; let (w, s) ← run b s; (addVal v w).map (·, s)
  | .store p e, s => do match ← run p s with
    | (.ptr x, s) => do let (v, s) ← run e s; some (v, s.set x v)
    | _ => none
  | .letIn x e b, s => do let (v, s) ← run e s; run b (s.set x v)
  | .pipe (.operand e) k init p body, s => do    -- 左辺、右辺の順に評価し、`p` に左辺を渡す
    let (v, s) ← run e s; let (w, s) ← run init (s.set slot v)
    run body ((s.set k w).set p (.ptr slot))
  | .pipe arg k init p body, s => do
    let (v, s) ← run arg s; let (w, s) ← run init s
    run body ((s.set k w).set p v)

/-- `src/llvm_simplify.rs` の今の規則。`over` は、右辺が関数を返す呼び出しで、その本体に `let` がある（`text |> longer_than 3`）かどうか。 -/
def now (over : Bool) : Exp → Exp
  | .pipe (.ref x) k init p body =>             -- `stage_piped_before_hoist`、2573-2597 行。借りる場所の中身を束縛する
    .letIn slot (.var x) (.letIn k init (.letIn p (.ref slot) body))
  | .pipe (.operand e) k init p body =>
    if over then .letIn slot (.operand e) (.letIn k init (.letIn p (.var slot) body))  -- 過剰適用、2340-2364 行
    else .letIn slot e (.letIn k init (.letIn p (.ref slot) body))
  | e => e

/-- 直した規則。場所の借用は、借用のまま渡す。一時値は、どの経路でも値を束縛してから借りる。 -/
def fixed : Exp → Exp
  | .pipe (.ref x) k init p body => .letIn slot (.ref x) (.letIn k init (.letIn p (.var slot) body))
  | .pipe (.operand e) k init p body => .letIn slot e (.letIn k init (.letIn p (.ref slot) body))
  | e => e

def after (e : Exp) (s : Env) (x : Nat) : Option Val := (run e s).bind (·.2.get x)

/-- `(ref mut count) |> ({ let step = 6; \c -> { deref c += step } })`。変数 0 が `count`、1 が `step`、2 が `c`。 -/
def addStep : Exp := .pipe (.ref 0) 1 (.num 6) 2 (.store (.var 2) (.add (.deref (.var 2)) (.var 1)))
/-- `7 の一時値 |> longer_than 3`。`longer_than` の本体は `{ let twice = 6; \text -> deref text + twice }` とする。 -/
def longerThan : Exp := .pipe (.operand (.num 7)) 1 (.num 6) 2 (.add (.deref (.var 2)) (.var 1))

/-- 書き込みがコピーに届き、`count` は 1 のまま。 -/
theorem now_loses_the_write :
    after addStep [(0, .num 1)] 0 = some (.num 7) ∧ after (now false addStep) [(0, .num 1)] 0 = some (.num 1) ∧
    after (fixed addStep) [(0, .num 1)] 0 = some (.num 7) := by decide

/-- 過剰適用では、コンパイラが panic する。 -/
theorem now_panics :
    (run longerThan []).map (·.1) = some (.num 13) ∧ run (now true longerThan) [] = none ∧
    (run (fixed longerThan) []).map (·.1) = some (.num 13) := by decide
```
