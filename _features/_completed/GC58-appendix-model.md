# GC58 付録: 分岐が合流するスロットと、パターンが引き継ぐ部分のモデル

スロットをポインターの名前で表し、部分を引き継いだ変数の名前だけが、一番外側の格納場所とその中の位置（`Spot`）を持つ、という発行器の記録を写しました。
今の規則 `now` は、取り出す元の一番外側の格納場所を、合流するスロットの名前の集合から探します。GC58 の `customer` のように、合流するスロットが部分のときは見つからず、分岐の終わりに新しい値が解放されます（`now_drops_the_new_value`）。
合流するスロットが、ある変数の自分のスロットなら、今の規則でも正しくなります（`now_is_right_for_whole_slots`）。
直した規則 `fixed` は、場所の重なりを調べます。どの状態・束縛・部分でも、解放されるのは古い値だけです（`repaired`）。重ならない部分は、写さずに引き継いだままです（`disjoint_part_stays`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 分岐が合流するスロットと、分岐の中のパターンが取り出す部分。行番号は HEAD `53d32133` のもの。 -/

/-- 格納場所の中の位置（レコードのフィールドの番号の列）。空なら全体。 -/
abbrev Path := List Nat

/-- `Spot`（`src/llvm_inplace.rs` の 240-243 行）: 一番外側の格納場所と、その中の位置。 -/
structure Spot where
  slot : String
  path : Path
deriving DecidableEq

/-- 発行器の状態。ローカル変数のスロットはポインターの名前で表され、部分を引き継いだ変数の名前は `parts` にある。 -/
structure Emitter where
  parts : List (String × Spot)   -- `part_spots`。`take_part` が入れる（`src/llvm_forward.rs` の 978 行）
  meeting : List String          -- `meeting_slots`。`given_slot` がスロットの名前を入れる（445 行）

/-- `spot`（`src/llvm_inplace.rs` の 837-842 行）: ポインターが指す場所。 -/
def Emitter.spot (e : Emitter) (pointer : String) : Spot :=
  (e.parts.lookup pointer).getD ⟨pointer, []⟩

/-- 2 つの場所が重なる。 -/
def Spot.overlaps (a b : Spot) : Bool :=
  a.slot == b.slot && (a.path.isPrefixOf b.path || b.path.isPrefixOf a.path)

inductive Rule | now | fixed

/-- `take_part`（941-989 行）が、スロット `base` のローカル変数の部分 `part` を、束縛のスロットにするか。 -/
def takes (r : Rule) (e : Emitter) (base : String) (part : Path) : Bool :=
  let place := e.spot base
  match r with
  | .now => !e.meeting.contains place.slot   -- 968 行。一番外側の格納場所を、スロットの名前の集合から探す
  | .fixed => !e.meeting.any fun slot => (e.spot slot).overlaps ⟨place.slot, place.path ++ part⟩

/-! ### 実行 -/

inductive Content | old | new | mixed deriving DecidableEq

/-- 分岐の値を `slot` に書いた後の、`place` の中身。`mixed` は、`place` の一部だけが新しい。 -/
def written (slot place : Spot) : Content :=
  if slot.slot = place.slot ∧ slot.path.isPrefixOf place.path then .new
  else if slot.overlaps place then .mixed else .old

/-- 分岐の終わりに、部分 `part` の束縛が解放するもの。分岐の値を合流のスロット `meets` に書いた後で解放される。
自分のスロットに写した束縛は、古い値を持つ。合流した値は分岐の外へ移っているので、解放してよいのは古い値だけである。
「すでに他所へ move 済みの領域に対して `drop` が呼ばれることはありません」（`docs/language/03-types-and-memory.md`） -/
def dropped (r : Rule) (e : Emitter) (meets base : String) (part : Path) : Content :=
  let place := e.spot base
  if takes r e base part then written (e.spot meets) ⟨place.slot, place.path ++ part⟩ else .old

/-- 注文 `order`（`%arg1`）から取り出した `customer`（フィールド 0、`%v0`）で合流する。 -/
def part : Emitter := { parts := [("%v0", ⟨"%arg1", [0]⟩)], meeting := ["%v0"] }

/-- `customer` のフィールド 0 を取り出す束縛 `old` は、今の規則では新しい住所を解放する。直した規則では古い住所を解放する。 -/
theorem now_drops_the_new_value : dropped .now part "%v0" "%v0" [0] = .new := by decide
theorem fixed_drops_the_old_value : dropped .fixed part "%v0" "%v0" [0] = .old := by decide

/-- 合流のスロットが、ある変数の自分のスロット（名前と格納場所が同じ）なら、今の規則でも正しい。 -/
theorem now_is_right_for_whole_slots (e : Emitter) (h : meets ∈ e.meeting) (own : e.spot meets = ⟨meets, []⟩)
    (base : String) (part : Path) : dropped .now e meets base part = .old := by
  simp only [dropped, takes, written, own]
  grind [Spot.overlaps]

/-- 直した規則は、どの状態・束縛・部分でも正しい。 -/
theorem repaired (e : Emitter) (h : meets ∈ e.meeting) (base : String) (part : Path) :
    dropped .fixed e meets base part = .old := by
  simp only [dropped, takes, written]
  grind [Spot.overlaps]

/-- 合流のスロットと重ならない部分は、直した規則でも、写さずに束縛のスロットになる。
`Two { left, right }` の `left` で合流する間の、`right`（フィールド 1、`%v1`）のフィールド 0 が例である。 -/
theorem disjoint_part_stays : takes .fixed
    { parts := [("%v0", ⟨"%arg1", [0]⟩), ("%v1", ⟨"%arg1", [1]⟩)], meeting := ["%v0"] } "%v1" [0] = true := by decide
```
