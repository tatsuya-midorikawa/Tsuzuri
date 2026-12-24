# GA89 付録: 消費する腕がリストリテラルから取り出す要素の、ヒープへの複製のモデル

要素の中身がある場所を、ヒープ、または定数かスタックのバッファーに分けます。リストリテラルの各要素について、コード生成が記録する場所と、消費する腕の変数が受け取る場所を求めます。変数はスコープの終わりに中身を解放するので、受け取る場所はヒープでなければなりません。
今の `frame_of_place` は要素の場所に何も返さないので、`first` は定数をそのまま受け取ります（`first_is_not_moved_to_the_heap`）。要素の中身が初めからヒープにあるときと、リスト全体を move するときは、今も正しく動きます（`heap_elements_are_right`、`whole_list`）。
GA89 の「進め方」1 の規則 `repaired` では、どの長さのどの要素も、ヒープの値として受け取ります（`repaired_is_heap`）。`tail` が飛ばした要素の数を足さない規則では、2 つ目の要素がまだ誤りになります（`tail_counts`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 消費する腕がリストリテラルから取り出す要素と、コード生成が記録する「値が持つスタックの部分」。
`src/llvm_frame.rs` を写したもので、行番号は HEAD `53d32133` のもの。 -/

/-- 文字列の中身がある場所。`stack k` は定数かスタックのバッファーで、解放してはいけない。 -/
inductive Store | heap | stack (k : Nat)
  deriving DecidableEq

/-- `Frame::List { elements, .. }`: 要素ごとに、持っているかもしれないスタックの部分。 -/
abbrev Facts := List (List Nat)

/-- `frame_list`（1252〜1276 行）: リストリテラルは、要素の中身をその場所に置いたまま、場所を記録する。 -/
def factsOf (list : List Store) : Facts :=
  list.map fun | .heap => [] | .stack k => [k]

/-- `relocate`（1541〜1576 行）: 値の中身が記録にある部分なら、ヒープへ複製する。 -/
def relocate (value : Store) (parts : List Nat) : Store :=
  match value with
  | .heap => .heap
  | .stack k => if parts.contains k then .heap else .stack k

/-- 要素の場所。`a :: b :: rest` の `b` は `Index(ListTail(words, 1), 0)` になる
（`src/control.rs` の 2105〜2139 行）。 -/
structure Place where
  skipped : Nat   -- `ListTail` が飛ばした要素の数
  index : Nat     -- `Index` の添字

/-- 今の `frame_of_place`（1306〜1319 行）: 変数とフィールドにだけ記録を返す。要素には何も返さない。 -/
def today (_ : Facts) (_ : Place) : List Nat := []
/-- 直した `frame_of_place`: リテラルの同じ要素の記録を返す。 -/
def repaired (facts : Facts) (place : Place) : List Nat := facts.getD (place.skipped + place.index) []

/-- 腕の変数が受け取る要素（`read_place`、`src/llvm/emitter_expr.rs` の 2869〜2872 行）。変数はスコープの
終わりに中身を解放するので、中身は `heap` でなければならない。 -/
def take (rule : Facts → Place → List Nat) (list : List Store) (place : Place) : Option Store :=
  (list[place.skipped + place.index]?).map (relocate · (rule (factsOf list) place))

/-! ### 結果 -/

/-- `[|"alpha", "beta", str n|]`: 定数が 2 つと、ヒープの文字列が 1 つ。 -/
def words : List Store := [.stack 0, .stack 1, .heap]

/-- `| first :: _ -> let mine = first`: `mine` は定数を受け取り、それを解放する。 -/
theorem first_is_not_moved_to_the_heap : take today words ⟨0, 0⟩ = some (.stack 0) := by decide

/-- 要素の中身が初めからヒープにあれば、誤りは現れない。 -/
theorem heap_elements_are_right : take today words ⟨2, 0⟩ = some .heap := by decide

/-- リスト全体の move は、全部の要素の記録を使うので、今も正しい。`tail` の引き継ぎもこれを使う。 -/
theorem whole_list : List.zipWith relocate words (factsOf words) = [.heap, .heap, .heap] := by decide

/-- `ListTail` が飛ばした数を足さないと、`b` に `a` の記録を使い、`b` の定数を解放する。 -/
theorem tail_counts : take (fun facts place => facts.getD place.index []) words ⟨1, 0⟩ = some (.stack 1) := by
  decide

/-- 直した規則では、どのリテラルのどの要素も、ヒープの値として受け取る（長さと位置の制限なし）。 -/
theorem repaired_is_heap (list : List Store) (place : Place) (value : Store)
    (h : list[place.skipped + place.index]? = some value) :
    take repaired list place = some .heap := by
  cases value <;> simp [take, repaired, relocate, factsOf, List.getD, h]
```
