# GB77 付録: 関数のする遷移と、`transitions` の図の遷移を比べるモデル

3 つの case の共用体を写す `match` だけの言語で、実行（`eval`）と、`src/diagram/transitions.rs` の抽出（`extract`）を並べて定義します。
今の規則は、ガード・ペイロードのテスト・`_x`・引数そのもの・`return` のある関数の遷移を省きます（`reset_missing`〜`result_missing`）。GB77 の「進め方」1 の規則では、1〜2 個のアームのすべての関数で、どの遷移も図にあります（`fixed_complete`）。アクティブパターンと、`true`・`false` のペイロードの組は、モデルに入れていません。
行番号は HEAD `53d32133` のものです。Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! `union U = A | B | C of i64` の値を、`match u with` のアームで `U` の値に写す関数。 -/
inductive Case | A | B | C deriving DecidableEq, Repr
structure Val where (c : Case) (k : Nat) deriving DecidableEq, Repr
def cases : List Case := [.A, .B, .C]
def values : List Val := [⟨.A, 0⟩, ⟨.B, 0⟩, ⟨.C, 0⟩, ⟨.C, 1⟩]

inductive Pat | case (c : Case) | zero | wild | name | under   -- `A`・`B`・`C k`、`C 0`、`_`、`x`、`_x`
  deriving DecidableEq, Repr
inductive Body | con (c : Case) | same | ret (c : Case)   -- case を作る式、`match` の値そのもの（`u`、`x`）、`return` と case
  deriving DecidableEq, Repr
/-- `guard` は `when n > 0`。 -/
structure Arm where (pat : Pat) (guard : Bool) (body : Body) deriving DecidableEq, Repr

/-! ## 参照: 上から順に、最初に合致したアームを実行する（docs/language/05-control-and-expressions.md「match と分解」） -/

def Pat.holds : Pat → Val → Bool
  | .case c, v => v.c = c
  | .zero, v => v = ⟨.C, 0⟩
  | _, _ => true
def Body.eval (u : Val) : Body → Case | .con c | .ret c => c | .same => u.c
def eval (u : Val) (positive : Bool) : List Arm → Option Case
  | [] => none
  | a :: r => if a.pat.holds u && (!a.guard || positive) then some (a.body.eval u) else eval u positive r
def real (arms : List Arm) : List (Case × Case) :=
  values.flatMap fun u => [false, true].filterMap fun p => (eval u p arms).map (u.c, ·)

/-! ## 写し: src/diagram/transitions.rs -/

/-- `starts`（124〜151 行）と 341〜353 行。`named` は、前のアームが名指しした case。 -/
def starts (fixed : Bool) (named : List Case) : Pat → List Case
  | .case c => [c]
  | .zero => [.C]
  | .wild | .name => cases.filter (!named.contains ·)
  | .under => if fixed then cases.filter (!named.contains ·) else []
/-- `ends`（163〜200 行）。 -/
def ends (fixed : Bool) (source : Case) : Body → List Case
  | .con c => [c]
  | .same => if fixed then [source] else []
  | .ret c => if fixed then [c] else []
def names (fixed : Bool) (a : Arm) : List Case :=
  match a.pat with
  | .case c => if fixed && a.guard then [] else [c]
  | .zero => if fixed then [] else [.C]
  | _ => []
def extract (fixed : Bool) (named : List Case) : List Arm → List (Case × Case)
  | [] => []
  | a :: r => (starts fixed named a.pat).flatMap (fun s => (ends fixed s a.body).map (s, ·)) ++
      extract fixed (names fixed a ++ named) r
def missing (fixed : Bool) (arms : List Arm) : List (Case × Case) :=
  ((real arms).filter (!(extract fixed [] arms).contains ·)).eraseDups

/-! ## 結果 -/

/-- `reset`: `| C 0 -> A | B when n > 0 -> C n | _ -> A`。 -/
theorem reset_missing :
    missing false [⟨.zero, false, .con .A⟩, ⟨.case .B, true, .con .C⟩, ⟨.wild, false, .con .A⟩] = [(.B, .A)] := by decide
/-- テストのあるアームだけ: `| C 0 -> A | _ -> B`。 -/
theorem payload_missing : missing false [⟨.zero, false, .con .A⟩, ⟨.wild, false, .con .B⟩] = [(.C, .B)] := by decide
/-- `cancel`: `| B -> A | _x -> B`。 -/
theorem under_missing : missing false [⟨.case .B, false, .con .A⟩, ⟨.under, false, .con .B⟩] = [(.A, .B), (.C, .B)] := by decide
/-- `step`: `| A -> return C 1 | x -> x`。 -/
theorem result_missing :
    missing false [⟨.case .A, false, .ret .C⟩, ⟨.name, false, .same⟩] = [(.A, .C), (.B, .B), (.C, .C)] := by decide

def arms : List Arm :=
  [.case .A, .case .B, .case .C, .zero, .wild, .name, .under].flatMap fun p =>
    [false, true].flatMap fun g => [Body.con .A, .con .B, .same, .ret .C].map (⟨p, g, ·⟩)
def functions : List (List Arm) := arms.map ([·]) ++ arms.flatMap fun a => arms.map ([a, ·])

/-- 直した規則では、1 個と 2 個のアームのすべての組み合わせで、関数がする遷移がどれも図にある。 -/
theorem fixed_complete : functions.all (missing true · = []) = true := by decide +kernel

-- 関数の数、直す前に遷移の足りない数
#eval (functions.length, (functions.filter (missing false · ≠ [])).length)
```
