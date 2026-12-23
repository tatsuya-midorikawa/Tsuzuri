# GD20 付録: 残した借用と、排他参照を渡す呼び出しの最小のモデル

`note r (ref mut seen[0..])` で参照先の一部の借用を `seen` に残し、次に `r` を 1 回使い、最後に `seen[0]` を読むプログラムをモデルにします。
残した借用は、場所と、`r` の借用を親に持つかどうかで表します。今の規則 `now` は、`r` を持つ値を渡すときに親だけを調べるので、`finish c` を受理します（`now_unsafe`、`now_unsafe_others`）。
直した規則 `fixed` は、渡すときに場所の重なりも調べます。受理するプログラムは、残した場所と、渡した先が書き込む場所がどこでも、正しい値を読みます（`fixed_sound`）。`r` を呼び出し元へ返す関数の判定は変わりません（`fixed_keeps`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 排他参照 `r = ref mut doc` の先の一部の借用を `seen` に残した後で、`r` を使うプログラムと、その借用検査。
行番号は、HEAD `53d32133` の `src/ownership/checker_body.rs` のもの。 -/

/-- `doc` の中の場所。`[]` は `doc` 全体、`[0]` は `doc.prices`、`[0, 0]` はその要素、`[1]` は `doc.rev`。 -/
abbrev Place := List Nat
def overlaps (a b : Place) : Bool := a.isPrefixOf b || b.isPrefixOf a

/-- `r` の持ち方。 -/
inductive Holder
  | bound     -- `let r = ref mut doc`
  | variable  -- `let mut r = ref mut doc`
  | field     -- `let c = Cursor { doc: ref mut doc, at: 0 }` の `c.doc`
  deriving DecidableEq

/-- `note r (ref mut seen[0..])` の後に、`r` か `r` を持つ値を 1 回使う。引数は、使った先が書き込む場所。 -/
inductive Use
  | write (at_ : Place)       -- `r.prices = []`
  | lend (writes : Place)     -- `wipe r`。型検査が `wipe (ref mut (deref r))` に直す
  | pass (writes : Place)     -- `finish c`、`wipe (if b then r else r)`。排他借用を持つ値そのものを渡す
  | lendHolder (writes : Place)  -- `reset (ref mut c)`
  | giveBack                  -- 本体の結果として `r` か `c` を返す。書き込みは、呼び出し元がこの後でする
  deriving DecidableEq

/-! ### 実行 -/

/-- 使った先が書き込む場所。 -/
def writes : Use → List Place
  | .write p | .lend p | .pass p | .lendHolder p => [p]
  | .giveBack => []
/-- 残した借用 `kept` を後で読む。`kept` を含む場所か、`kept` の中の場所に書き込んでいれば、借用した値は残っていない（`none`）。 -/
def readKept (kept : Place) (u : Use) : Option Unit :=
  if (writes u).any (overlaps · kept) then none else some ()

/-! ### 検査。`r` の借用は、`doc` 全体（`[]`）の排他の借用 -/

/-- `seen` に残った共有の借用が、`r` の借用を親に持つか。`shared_copy`（4830-4873 行）の複製は親を持たず、
`kept_copy`（5212-5333 行）は、不変の束縛から場所の一部を借りたときだけ親を残す。 -/
def hasParent (h : Holder) (kept : Place) : Bool := h = .bound ∧ kept ≠ []

/-- 場所 `p` への書き込みか排他の借用（`access_except`）。重なる場所の借用が生きていれば、`E1014`。 -/
def access (p kept : Place) : Bool := !overlaps p kept

inductive Rule | now | fixed deriving DecidableEq
/-- 今は、値の移動（`moved_while_reborrowed`、1515-1536 行）と、持ち主の借用（`reborrows_stored_exclusive`、2106-2118 行）は、
移動する値の借用を親に持つ借用だけを探す。直した規則は、引数として渡すとき、`ref mut (deref r)` と同じ `access` もする。 -/
def accepts (r : Rule) (h : Holder) (kept : Place) : Use → Bool
  | .write p => access p kept
  | .lend _ => access [] kept
  | .pass _ | .lendHolder _ => !hasParent h kept && (r = .now || access [] kept)
  | .giveBack => !hasParent h kept

/-- 「現状」のプログラム: `c` を渡した先が `prices` を置き換え、`seen` に残した `prices[0]` を読む。今の規則は受理する。 -/
theorem now_unsafe : accepts .now .field [0, 0] (.pass [0]) ∧ readKept [0, 0] (.pass [0]) = none := by decide
theorem now_unsafe_others :
    (accepts .now .field [0, 0] (.lendHolder [0]) ∧ readKept [0, 0] (.lendHolder [0]) = none) ∧
    (accepts .now .variable [0, 0] (.pass [0]) ∧ readKept [0, 0] (.pass [0]) = none) ∧
    (accepts .now .bound [] (.pass [0]) ∧ readKept [] (.pass [0]) = none) := by decide
/-- `r` を直接使う形は、今も拒否される。 -/
theorem now_direct (h : Holder) (kept p : Place) : accepts .now h kept (.lend p) = false := by
  simp [accepts, access, overlaps]

/-- 直した規則で受理するプログラムは、どの場所を残し、渡した先がどこに書き込んでも、残した借用を正しく読む。 -/
theorem fixed_sound (h : Holder) (kept : Place) (u : Use) (ok : accepts .fixed h kept u = true) : readKept kept u = some () := by
  cases u <;> simp_all [accepts, access, readKept, writes, overlaps]
/-- `r` を呼び出し元へ返す形と、直接の書き込みの判定は変わらない。 -/
theorem fixed_keeps (h : Holder) (kept p : Place) :
    accepts .fixed h kept .giveBack = accepts .now h kept .giveBack ∧ accepts .fixed h kept (.write p) = accepts .now h kept (.write p) := by
  simp [accepts]
```
