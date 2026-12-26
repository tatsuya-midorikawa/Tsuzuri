# GB61 付録: 索引が使用を 1 つ落とすと、名前の変更の検証が誤りを見つけられないことのモデル

パラメーターと `let` と 2 種類の使用だけの言語で、字句的スコープ（`resolve`）、言語サーバーの索引（`index`）、編集（`edit`）、編集後の検証（`accepted`）を定義します。
`missed_use_changes_meaning` は、GB61 の A のプログラムで、検証を通った変更が束縛を変えることを示します。`complete_index_keeps_meaning` は、索引が揃っていれば同じ変更が正しいことを示します。
`sound` は、索引が揃っていれば、どのプログラムでも検証を通った変更が束縛を変えないことの証明です。このため、直す場所は検証でなく索引です。省いたものは、新しい名前の衝突の検査（`src/lsp.rs` の `conflict`）と警告の件数の比較で、どちらもこの反例を拒否しません。
行番号は HEAD `53d32133` のものです。Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-- 文。`puts` の変数だけは、索引が見落とすことがある。 -/
inductive Stmt where
  | letS (name used : Nat)   -- let name = used + 1
  | calc (used : Nat)        -- do! IO.puts (used * 1)
  | puts (used : Nat)        -- do! IO.puts used
  deriving DecidableEq

/-- 名前の 1 つの出現。`from_` は、束縛が見え始める位置。 -/
structure Tok where
  pos : Nat
  name : Nat
  binds : Bool
  seen : Bool
  from_ : Nat
  deriving DecidableEq

/-- パラメーター `param` と本体。`complete` が偽なら、索引は `puts` の変数を持たない。 -/
def tokens (complete : Bool) (param : Nat) (body : List Stmt) : List Tok :=
  let rec go (at_ : Nat) : List Stmt → List Tok
    | [] => []
    | .letS n u :: r => ⟨at_, n, true, true, at_ + 2⟩ :: ⟨at_ + 1, u, false, true, 0⟩ :: go (at_ + 2) r
    | .calc u :: r => ⟨at_, u, false, true, 0⟩ :: go (at_ + 1) r
    | .puts u :: r => ⟨at_, u, false, complete, 0⟩ :: go (at_ + 1) r
  ⟨0, param, true, true, 1⟩ :: go 1 body

/-- 字句的スコープ: その位置で見える、同じ名前の最後の束縛。 -/
def resolve (ts : List Tok) (t : Tok) : Option Nat :=
  (ts.filter fun d => d.binds && d.name == t.name && d.from_ ≤ t.pos).getLast?.map (·.pos)

/-- プログラムの意味: すべての使用と、その束縛。 -/
def meaning (ts : List Tok) : List (Nat × Option Nat) :=
  (ts.filter (!·.binds)).map fun t => (t.pos, resolve ts t)

/-- 索引（src/semantic.rs:173-195, 1387-1403）: 見えている使用だけ。 -/
def index (ts : List Tok) : List (Nat × Option Nat) :=
  (ts.filter fun t => !t.binds && t.seen).map fun t => (t.pos, resolve ts t)

/-- 編集（src/lsp.rs:1286-1330）: 束縛 `d` と、索引が知る使用を `new` にする。 -/
def edit (ts : List Tok) (d new : Nat) : List Tok :=
  let places := d :: ((index ts).filter (·.2 == some d)).map (·.1)
  ts.map fun t => if places.contains t.pos then { t with name := new } else t

/-- `verify_edits`（src/lsp.rs:1355-1479）: 編集後もコンパイルでき、前後の索引が同じ。 -/
def accepted (ts : List Tok) (d new : Nat) : Bool :=
  (meaning (edit ts d new)).all (·.2.isSome) && index (edit ts d new) == index ts

/-- 名前の変更で、どの使用の束縛も変わらない。 -/
def keeps (ts : List Tok) (d new : Nat) : Bool := meaning (edit ts d new) == meaning ts

/-- 0 が `cost`、1 が `total`: `\cost -> let cost = cost ..; puts (cost * 1); puts cost` -/
def report : List Stmt := [.letS 0 0, .calc 0, .puts 0]

/-- 反例: 索引が `puts` の変数を見落とすと、検証は通るのに束縛が変わる。 -/
theorem missed_use_changes_meaning :
    accepted (tokens false 0 report) 1 1 = true ∧ keeps (tokens false 0 report) 1 1 = false := by
  decide

/-- 索引が揃っていれば、同じ変更は受理され、束縛も変わらない。 -/
theorem complete_index_keeps_meaning :
    accepted (tokens true 0 report) 1 1 = true ∧ keeps (tokens true 0 report) 1 1 = true := by
  decide

theorem index_eq_meaning (ts : List Tok) (h : ∀ t ∈ ts, t.seen = true) : index ts = meaning ts := by
  unfold index meaning
  congr 1
  apply List.filter_congr
  intro t ht
  simp [h t ht]

/-- 索引が揃っていれば、どのプログラムでも、検証を通った変更は束縛を変えない。 -/
theorem sound (ts : List Tok) (d new : Nat) (h : ∀ t ∈ ts, t.seen = true)
    (ok : accepted ts d new = true) : keeps ts d new = true := by
  have after : ∀ t ∈ edit ts d new, t.seen = true := by
    intro t ht
    simp only [edit, List.mem_map] at ht
    obtain ⟨u, hu, rfl⟩ := ht
    split <;> simp [h u hu]
  simp only [accepted, Bool.and_eq_true, beq_iff_eq] at ok
  simp only [keeps, beq_iff_eq]
  rw [← index_eq_meaning _ after, ← index_eq_meaning ts h]
  exact ok.2
```
