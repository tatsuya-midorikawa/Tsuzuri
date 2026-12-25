# GB88 付録: 融合の計画が、写した配列の変数を失うことのモデル

GB88 の B で、融合が書き出すブロックの束縛だけを写したモデルです。関数の本体か内側のブロックの中に消費側があるとき、今の規則は、消費側を束縛する変数を捨てます。
`spread` では、融合した配列が新しい変数 9（`$fuse_u`）に束縛され、変数 1（`scaled`）は宣言されないまま読まれます（`now_binds_another`・`now_reads_undeclared`）。
内側の計画の変数を残す規則では、元のプログラムが宣言された変数だけを読むなら、出力も宣言された変数だけを読みます（`fixed_closed`）。結果を持つ計画は必ず変数を持つので、`$fuse_u` も使いません（`always_bound`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 融合の計画（`ConsumerPlan`）のうち、束縛する変数だけを写したモデル。行番号は、断りがなければ
`src/fusion_law.rs` の HEAD `53d32133` のもの。消す配列と、変数の付け替えは省く。 -/

abbrev Var := Nat

/-- 束縛の右辺とブロックの結果。`make` は融合したループが作る配列、`reads xs` は変数 `xs` を読む式。 -/
inductive Expr
  | make
  | reads (xs : List Var)

def Expr.uses : Expr → List Var
  | .make => []
  | .reads xs => xs

abbrev Bindings := List (Var × Expr)

/-- `env` に続けて `bs` を宣言した後に見える変数。 -/
def scope (env : List Var) : Bindings → List Var
  | [] => env
  | (x, _) :: bs => scope (x :: env) bs

/-- `bs` を順に束縛してから `result` を計算するブロックが、宣言された変数だけを読む。
宣言のない変数を読むと、コード生成がパニックになる（`src/llvm/emitter_expr.rs:4300`）。 -/
def closed (env : List Var) : Bindings → Expr → Bool
  | [], result => result.uses.all env.contains
  | (x, e) :: bs, result => e.uses.all env.contains && closed (x :: env) bs result

/-- `ConsumerPlan`（2821-2827 行）。`binding` は `consumer_binding_local`。 -/
structure Plan where
  between : Bindings
  binding : Option Var
  tail : Bindings
  result : Option Expr

/-- 内側のブロックか、展開した関数の本体の計画（1479-1489 行）。`name` は、消費側を束縛する変数。 -/
def plan (between : Bindings) (name : Var) (tail : Bindings) (result : Expr) : Plan :=
  ⟨between, some name, tail, some result⟩

/-- 計画 `p` を、内側の値を `outer` に束縛する外側のブロックの計画にする（1451-1474 行と 1613-1632 行）。
`keep = false` が今の規則、`keep = true` が直した規則。 -/
def lift (keep : Bool) (before : Bindings) (p : Plan) (outer : Var) (after : Bindings) (result : Expr) : Plan :=
  match p.result with
  | some r => ⟨before ++ p.between, if keep then p.binding else none, p.tail ++ (outer, r) :: after, some result⟩
  | none => ⟨before ++ p.between, some outer, p.tail ++ after, some result⟩

/-- 融合が書き出すブロック（2433-2475 行）。束縛する変数がなければ、新しい変数 `fresh`（`$fuse_u`）に束縛する。 -/
def emit (fresh : Var) (p : Plan) : Bindings × Expr :=
  (p.between ++ (p.binding.getD fresh, .make) :: p.tail, p.result.getD (.reads []))

/-! ### 反例: チケットの `spread`

`scaled` は 1、`d` は 2、`$fuse_u` は 9。内側は `let scaled = new …; scaled[scaled.length - 1] - scaled[0]`、
外側は `let d = spread (ref squares); IO.puts $"{d}"`。 -/

def spread (keep : Bool) : Bindings × Expr := emit 9 (lift keep [] (plan [] 1 [] (.reads [1])) 2 [] (.reads [2]))

theorem now_binds_another : spread false = ([(9, .make), (2, .reads [1])], .reads [2]) := rfl
theorem now_reads_undeclared : closed [] (spread false).1 (spread false).2 = false := by decide
theorem fixed_spread : closed [] (spread true).1 (spread true).2 = true := by decide

/-! ### 直した規則は、すべてのブロックで正しい -/

theorem closed_mono (h : ∀ x ∈ env, x ∈ env') : closed env bs r → closed env' bs r := by
  induction bs generalizing env env' <;> grind [closed]

theorem scope_grows (bs : Bindings) : ∀ env, ∀ x ∈ env, x ∈ scope env bs := by
  induction bs <;> grind [scope]

theorem closed_append : closed env (as ++ bs) r = (closed env as .make && closed (scope env as) bs r) := by
  induction as generalizing env <;> grind [closed, scope, Expr.uses]

theorem closed_result : closed env bs r = (closed env bs .make && r.uses.all (scope env bs).contains) := by
  induction bs generalizing env <;> grind [closed, scope, Expr.uses]

/-- 元のプログラム `before; let outer = { between; let name = make; tail; r }; after; result` が宣言された変数だけを
読むなら、直した規則の出力も宣言された変数だけを読む。 -/
theorem fixed_closed (between tail after : Bindings)
    (hb : closed env before .make)
    (hi : closed (scope env before) (between ++ (name, .make) :: tail) r)
    (ha : closed (outer :: scope env before) after result) :
    let out := emit fresh (lift true before (plan between name tail r) outer after result)
    closed env out.1 out.2 := by
  have grow := closed_mono (env' := outer :: scope (name :: scope (scope env before) between) tail)
    (by grind [scope_grows]) ha
  rw [closed_append] at hi
  have := closed_result (env := name :: scope (scope env before) between) (bs := tail) (r := r)
  simp only [emit, lift, plan, Option.getD_some, List.append_assoc, ite_true]
  rw [closed_append, closed_append]
  grind [closed, closed_append]

/-- 直した規則では、結果を持つ計画は、必ず消費側を束縛する変数を持つ。`$fuse_u` は使わなくなる。 -/
theorem always_bound (h : p.result.isSome → p.binding.isSome) :
    (lift true before p outer after result).binding.isSome := by
  unfold lift; grind
```
