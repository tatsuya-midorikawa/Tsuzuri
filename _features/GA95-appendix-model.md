# GA95 付録: 部分適用として残るラムダと、排他借用の捕捉の最小のモデル

外側の変数 `stock` を排他で捕捉したラムダを、決まった数の引数で呼ぶ関数（`new` など）に渡すプログラムを、小さな言語で書きます。
必要な引数を全部受け取るラムダは、呼び出しの中で本体が終わります（`complete`）。足りないラムダは部分適用として残り、ほかの要素の実行の中でも呼べます（`later`）。
今の規則 `now` は、引数の数を比べないので、後者も受理します（`now_unsafe`、`now_unsafe_param`）。直した規則 `fixed` が受理するラムダは、本体だけの借用検査が通れば、何回呼ばれても解放した値を読みません（`fixed_sound`）。利用者の関数が直列に使うとみなすコールバックも、いつも必要な引数を全部受け取ります（`fixed_param`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! `new [T] (n, f)` のように、関数 `f` に決まった数の引数を渡す呼び出しと、`f` が捕捉した排他借用。行番号は HEAD `53d32133` のもの。 -/

/-! ### 実行。`f` は、変数 `stock` を排他で捕捉したラムダ -/

/-- ラムダの本体の操作。 -/
inductive Op
  | borrow  -- `let first = ref stock[0]`
  | next    -- 2 つ目の引数で受け取った関数を呼ぶ
  | read    -- `deref first`
  | write   -- `stock = []`
  deriving DecidableEq
abbrev Body := List Op

/-- 本体を実行し、終わった後の `stock` の番号を返す。`first` は、借用したときの番号。解放した値を読むと `none`。
`next` は、受け取った関数の実行。 -/
def run (next : Nat → Option Nat) : Body → (stock : Nat) → (first : Option Nat) → Option Nat
  | [], stock, _ => some stock
  | .borrow :: b, stock, _ => run next b stock (some stock)
  | .write :: b, stock, first => run next b (stock + 1) first
  | .read :: b, stock, first => if first = none ∨ first = some stock then run next b stock first else none
  | .next :: b, stock, first => (next stock).bind fun stock => run next b stock first

/-- `new` が渡す引数だけで本体が動くとき（`\i -> ..`）。0 番から順に、前の本体が終わってから次が動く。後から呼べる関数は残らない。
本体が呼ぶほかの関数は、`stock` に触れない（`stock` は、このラムダが排他で借りている）。 -/
def complete (bodies : Nat → Body) : Nat → Nat → Option Nat
  | 0, stock => some stock
  | n + 1, stock => (complete bodies n stock).bind fun stock => run some (bodies n) stock none

/-- 引数が足りないとき（`\i next -> ..`）。`new` は部分適用を配列に入れるだけで、後の呼び出しは、ほかの要素の実行の中でもできる。 -/
inductive Call
  | done
  | call (i : Nat) (next : Call) -- `steps[i] (\() -> ..)`
def later (bodies : Nat → Body) : Call → Nat → Option Nat
  | .done, stock => some stock
  | .call i next, stock => run (later bodies next) (bodies i) stock none

/-! ### 検査 -/

/-- 次の `borrow` の前に `read` があるか。 -/
def used : Body → Bool
  | [] => false
  | .read :: _ => true
  | .borrow :: _ => false
  | _ :: b => used b
/-- 本体だけの借用検査。`next` は、排他で借りている `stock` に触れないものとする。 -/
def bodyOk (held : Bool) : Body → Bool
  | [] => true
  | .borrow :: b => bodyOk true b
  | .write :: b => !(held && used b) && bodyOk held b
  | _ :: b => bodyOk held b

inductive Rule | now | fixed deriving DecidableEq
/-- 排他借用の捕捉を許すか。`params` はラムダの引数の数、`args` は呼び出しが渡す引数の数（`new` は 1）。
今の規則は数を比べない（src/ownership/checker_body.rs:11753、7362-7383）。 -/
def allowed (r : Rule) (params args : Nat) : Bool := r = .now ∨ params ≤ args

/-- 「現状」のプログラムの 0 番と 1 番。 -/
def handlers : Nat → Body
  | 0 => [.borrow, .next, .read]
  | _ => [.write]

/-- 今の規則は、引数が 2 つのラムダを受理する。本体はどちらも単独では正しいが、0 番の中で 1 番を呼ぶと、解放した値を読む。 -/
theorem now_unsafe : allowed .now 2 1 ∧ (bodyOk false (handlers 0) ∧ bodyOk false (handlers 1)) ∧
    later handlers (.call 0 (.call 1 .done)) 0 = none := by decide
theorem fixed_rejects : allowed .fixed 2 1 = false := by decide

theorem run_ok (b : Body) : ∀ stock first held, (first = none ∨ first = some stock ∧ held = true ∨ used b = false) →
    bodyOk held b = true → (run some b stock first).isSome = true := by
  induction b with
  | nil => simp [run]
  | cons x b ih => cases x <;> grind [run, bodyOk, used]
/-- 必要な引数を全部受け取るラムダは、本体が正しければ、何回呼ばれても、解放した値を読まない。 -/
theorem fixed_sound (bodies : Nat → Body) (h : ∀ i, bodyOk false (bodies i) = true) (n stock : Nat) :
    (complete bodies n stock).isSome = true := by
  induction n with
  | zero => rfl
  | succ n ih =>
    obtain ⟨s, hs⟩ := Option.isSome_iff_exists.1 ih
    simp [complete, hs, run_ok (bodies n) s none false (.inl rfl) (h n)]

/-! ### 関数が引数で受け取った `f` を使うとき（src/ownership/call_facts.rs の `body_uses_callback_serially`） -/

inductive Use
  | call (args : Nat)  -- `f a b`
  | slot (args : Nat)  -- `new [T] (n, f)` など、`f` を直列に呼ぶ呼び出しに渡す
/-- 直列に使うとみなすか。今の規則は、`f a b` の引数の数だけを比べ（520 行）、渡した先が与える数は比べない（473-475・583 行）。 -/
def serial (r : Rule) (params : Nat) : Use → Bool
  | .call args => args = params
  | .slot args => r = .now ∨ params ≤ args

/-- `twist f = new [T] (1, f)` は、今は、引数が 2 つの `f` を直列に使うとみなされる。 -/
theorem now_unsafe_param : [Use.slot 1].all (serial .now 2) ∧ ![Use.slot 1].all (serial .fixed 2) := by decide
/-- 直した規則で直列に使うとみなす関数の中では、`f` はいつも、必要な数の引数を受け取る（部分適用が残らない）。 -/
theorem fixed_param (params : Nat) (uses : List Use) (h : uses.all (serial .fixed params) = true) :
    ∀ u ∈ uses, params ≤ (match u with | .call args | .slot args => args) := by
  intro u hu
  have := List.all_eq_true.1 h u hu
  cases u <;> simp_all [serial]
```
