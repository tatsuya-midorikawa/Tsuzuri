# GC57 付録: 経路の届かないムーブと、分岐が合流するスロットのモデル

値を所有する変数 `old` が 1 つと、分岐とジャンプで作る式 `v` を束縛する `let x = v` だけの小さい言語で、解放計画・合流するスロットの選び方・実行を並べて定義します。
今の規則 `now` は、GC57 の `if … then { continue; old } else new` で、新しい値を `old` のスロットに書き、その値を 2 回解放します（`now_releases_twice`）。
直した規則 `fixed` は、届く経路があるムーブだけがスロットを渡します。この規則では、どの式でも、作った値がちょうど 1 回ずつ解放され、`old` を後で読めるときは初めの値が読めます（`repaired`）。
どのムーブにも届く経路がある式では、渡すスロットは今と同じです（`unchanged`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 値を所有するローカル変数 `old` と、その後の `let x = v`。型は 32 バイトを超え、解放が必要なものとする。
行番号は HEAD `53d32133` のもの。 -/

/-- `x` に束縛する式。 -/
inductive Val
  | old               -- `old`（ムーブする）
  | new               -- 新しく作った値
  | jump (v : Val)    -- `{ continue; v }`。`break`・`return` の後ろと、必ず一致するアームの後ろのアームでも同じ
  | ite (a b : Val)   -- `if c then a else b`

/-! ### 解放計画（`src/llvm_drop_plan.rs`） -/

/-- `old` の状態。`doubt` は、届いた経路によって違う。 -/
inductive State | live | moved | doubt deriving DecidableEq

/-- `Flow` の合流（400-426 行）。`none` は、届く経路がない。 -/
def join : Option State → Option State → Option State
  | none, s | s, none => s
  | some a, some b => some (if a = b then a else .doubt)

/-- `v` を評価した後の状態。ムーブは、届く経路があるときだけ状態を変える（`mark_moved` の 695-697 行）。
ジャンプの後ろには、届く経路がない（1031 行と 1044 行）。 -/
def flow : Val → Option State → Option State
  | .old, s => s.map fun _ => .moved
  | .new, s => s
  | .jump _, _ => none
  | .ite a b, s => join (flow a s) (flow b s)

/-- `move_out`（670-690 行）が記録する `old` のムーブ。届く経路があるムーブを `true` とする。
今の `Move`（174-183 行）は、これを持たない。 -/
def moves : Val → (reached : Bool) → List Bool
  | .old, reached => [reached]
  | .new, _ => []
  | .jump v, _ => moves v false
  | .ite a b, reached => moves a reached ++ moves b reached

inductive Rule | now | fixed

/-- `old` のスロットで合流し、`x` に渡すか。`given_slot`（`src/llvm_forward.rs` の 437-447 行）は、分岐の値の中に
`dead_after`（271-275 行）が真のムーブが 1 つでもあれば渡す。`dead_after` は、`old` の状態がどの出口でも確かで、
後の代入がない（518-528 行）ときに真になる。直した規則は、届く経路があるムーブだけを真にする。 -/
def handsOver (r : Rule) (v : Val) : Bool :=
  flow v (some .live) != some .doubt &&
    (moves v true).any fun reached => match r with | .now => true | .fixed => reached

/-! ### 実行 -/

inductive Obj | first | second deriving DecidableEq   -- `old` の初めの値と、新しく作った値

/-- 合流に届く経路で、`x` が持つ値。「ジャンプによってスキップされた後続コードは実行されませんが、
静的型検査および所有権検査は通常どおり厳格に行われます。」（`docs/language/05-control-and-expressions.md`） -/
def results : Val → List Obj
  | .old => [.first]
  | .new => [.second]
  | .jump _ => []
  | .ite a b => results a ++ results b

/-- 合流の後の、`old` のスロットの中身。渡したスロットには、どの分岐も `x` の値を書く。 -/
def inOld (r : Rule) (v : Val) (x : Obj) : Obj := if handsOver r v then x else .first

/-- スコープの終わりに解放される値。`x` の値と、計画で `old` が残っているときの `old` のスロットの中身。
`doubt` のときは、ムーブがスロットを 0 で埋めるので、ムーブした経路では何も解放されない。 -/
def released (r : Rule) (v : Val) (x : Obj) : List Obj :=
  let dropsOld : Bool := match flow v (some .live) with
    | some .live => true
    | some .doubt => x != .first
    | _ => false
  x :: if dropsOld then [inOld r v x] else []

/-- 作った値が 1 回ずつ解放され、`old` を後で読めるとき（どの経路もムーブしていない）は初めの値が読める。
「すでに他所へ move 済みの領域に対して `drop` が呼ばれることはありません」（`docs/language/03-types-and-memory.md`） -/
def Good (r : Rule) (v : Val) : Prop := ∀ x ∈ results v,
  released r v x = (if x = .first then [.first] else [.second, .first]) ∧
  (flow v (some .live) = some .live → inOld r v x = .first)
instance : Decidable (Good r v) := inferInstanceAs (Decidable (∀ x ∈ _, _))

/-- `let x = if c then { continue; old } else new`。 -/
def skipped : Val := .ite (.jump .old) .new

/-- 今の規則では、`old` のスロットに新しい値が書かれ、その値が 2 回解放され、初めの値は解放されない。 -/
theorem now_releases_twice :
    inOld .now skipped .second = .second ∧ released .now skipped .second = [.second, .second] := by decide
theorem now_is_wrong : ¬ Good .now skipped := by decide

/-! ### 直した規則は、すべての `v` で正しい -/

theorem behind (v : Val) : true ∉ moves v false := by induction v <;> grind [moves]

theorem facts (v : Val) :
    (flow v (some .live) = none → results v = [] ∧ true ∉ moves v true) ∧
    (flow v (some .live) = some .live → .first ∉ results v ∧ true ∉ moves v true) ∧
    (flow v (some .live) = some .moved → .second ∉ results v) := by
  induction v with
  | ite a b ha hb =>
    simp only [flow, results, moves, List.mem_append, List.append_eq_nil_iff]
    rcases hs : flow a (some .live) with _ | _ | _ | _ <;> rcases ht : flow b (some .live) with _ | _ | _ | _ <;>
      simp_all [join]
  | jump v _ => simp [flow, results, moves, behind]
  | _ => simp [flow, results, moves]

theorem repaired (v : Val) : Good .fixed v := by
  intro x hx
  have h := facts v
  have : handsOver .fixed v = true → true ∈ moves v true ∧ flow v (some .live) ≠ some .doubt := by
    simp [handsOver]; grind
  cases hs : flow v (some .live) with
  | none => grind
  | some s => cases s <;> cases x <;> grind [released, inOld]

/-- どのムーブにも届く経路がある `v` では、直した規則も今と同じスロットを渡す。 -/
theorem unchanged (v : Val) (h : false ∉ moves v true) : handsOver .fixed v = handsOver .now v := by
  have : ∀ m : List Bool, false ∉ m → (m.any fun b => b) = m.any fun _ => true := by
    intro m; induction m <;> grind
  simp [handsOver, this _ h]
/-- 別の分岐に届くムーブがあれば、直した規則もスロットを渡す。 -/
theorem still_handed : handsOver .fixed (.ite (.jump .old) .old) = true := by decide
```
