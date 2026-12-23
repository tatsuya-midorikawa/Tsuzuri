# GD24 付録: 捕捉したセルに書き込む関数を渡す関数値と、型の集合の最小のモデル

関数値が捕捉した値（セル、関数値、どちらでもない値）と、受け取った関数 `use` に渡す値（捕捉した値そのもの、それを使う関数、それから作った値）の組み合わせをモデルにします。
今の規則 `now` は、渡した値の型だけを見るので、捕捉したセルに書き込む関数を渡す形を数えません（`now_unsafe`、`now_unsafe_result`）。
直した規則 `fixed` は、渡した値が関数値を持ちうるときに、捕捉した値の型も見ます。受理する関数値は、環境のセルに借用を残しません（`fixed_sound`）。セルに届かない値だけを渡す関数値は、受理されたままです（`fixed_precise`）。捕捉した値の型だけを見る規則 `coarse` は、それも拒否します（`coarse_rejects_data`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 捕捉したセルに書き込む関数を作り、受け取った関数 `use` に渡す関数値と、「環境へ書き込みうる関数値の型」の集合（`CallFacts::sink_types`）。
行番号は、HEAD `53d32133` の `src/ownership/call_facts.rs` のもの。 -/

/-- 関数値が捕捉した値。 -/
inductive Captured
  | cell                   -- `seen: ref Mutex<[unit -> i64]>`
  | writer (sink : Bool)   -- 関数値。`sink` は、その関数値の型が、環境へ書き込みうる型の集合に入っているか
  | number                 -- セルに届かない値
  deriving DecidableEq
/-- 本体が `use` に渡す値。 -/
inductive Passed
  | itself     -- 捕捉した値そのもの（`use seen`、`use w`）
  | closure    -- 捕捉した値を使う関数（`use (\price -> keep seen price)`、`use (keep seen)`）
  | result     -- 捕捉した値から関数が作った関数（`let w = writer seen; use w`）
  | data       -- 捕捉した値の中の、関数もセルも持たない値（`use (ref slots.names[0])`）
  deriving DecidableEq

/-! ### 実行 -/

/-- `use` は、受け取った関数を、呼び出し元の借用 `first` で呼ぶ（`\write -> write first`）。その借用が、捕捉したセルの中に残るか。
セルそのものを渡したときも、`use` はその中に書き込める。集合に入っている関数値は、環境のセルに書き込む。 -/
def keeps : Captured → Passed → Bool
  | _, .data | .number, _ => false
  | .cell, _ => true
  | .writer sink, _ => sink
/-- 呼び出しの後で、`first` の指す配列を置き換えてから、セルの中の関数を呼ぶ。 -/
def readCell (c : Captured) (p : Passed) : Option Unit := if keeps c p then none else some ()

/-! ### 検査 -/

/-- `Source::target`: 渡した値の型が、関数値の環境のほかに、書き込みの届く場所を持つか（`may_reach_store_beside_code`、
`src/ownership.rs` の 2745 行）。関数の型では `false`。 -/
def target (c : Captured) : Passed → Bool
  | .itself => c = .cell
  | .closure | .result | .data => false
/-- 渡した値の型が、関数値を持ちうるか（`hides_environment`、`src/ownership.rs` の 2719 行から）。 -/
def hides : Passed → Bool
  | .data => false
  | _ => true

inductive Rule | now | coarse | fixed deriving DecidableEq
/-- 関数値の型を集合に入れるか（`sink_flags` の `site`、2036-2072 行）。今は、`use` に渡した値の型だけを見る（2053-2058 行）。
`coarse` は、捕捉した値の型も見る。直した規則は、渡した値が関数値を持ちうるときだけ、捕捉した値の型を見る。
捕捉した関数値の型を引き継ぐ規則（2329-2341 行）は、どれも同じ。 -/
def sink (r : Rule) (c : Captured) (p : Passed) : Bool :=
  target c p || (r = .coarse && c = .cell) || (r = .fixed && c = .cell && hides p) || c = .writer true
/-- 型が集合に入っていれば、呼び出しは `first` の借用を環境のセルに足し、その後の `prices = []` は `E1014` になる。 -/
def accepts (r : Rule) (c : Captured) (p : Passed) : Bool := !sink r c p

/-- 「現状」のプログラム: `Log { with_writer: \use -> use (\price -> keep seen price) }`。今の規則は受理する。 -/
theorem now_unsafe : accepts .now .cell .closure ∧ readCell .cell .closure = none := by decide
theorem now_unsafe_result : accepts .now .cell .result ∧ readCell .cell .result = none := by decide
/-- セルそのものを渡す形と、先に作った関数を捕捉する形は、今も拒否される。 -/
theorem now_others : accepts .now .cell .itself = false ∧ ∀ p, accepts .now (.writer true) p = false := by
  exact ⟨by decide, by intro p; cases p <;> decide⟩

/-- 直した規則で受理する関数値は、どの形で `use` に渡しても、環境のセルに `first` の借用を残さない。 -/
theorem fixed_sound (c : Captured) (p : Passed) (ok : accepts .fixed c p = true) : readCell c p = some () := by
  revert ok; cases c with
  | writer s => cases s <;> cases p <;> decide
  | _ => cases p <;> decide
/-- 直した規則は、今受理される正しい関数値をすべて受理する。 -/
theorem fixed_precise (c : Captured) (p : Passed) (h : accepts .now c p = true) (safe : readCell c p = some ()) :
    accepts .fixed c p = true := by
  revert h safe; cases c with
  | writer s => cases s <;> cases p <;> decide
  | _ => cases p <;> decide
/-- 捕捉した値の型だけを見ると、セルを持つレコードから数を渡すだけの、正しい関数値も拒否する。 -/
theorem coarse_rejects_data : accepts .now .cell .data ∧ accepts .coarse .cell .data = false ∧ readCell .cell .data = some () := by decide
```
