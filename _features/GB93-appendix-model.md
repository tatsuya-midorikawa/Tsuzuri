# GB93 付録: TSV の 1 行の読み取りのモデル

行を記号の並びとし、今の規則（`current`）と直した規則（`fixed`）を比べます。`lawful` は「受理した行のフィールドの数は、区切り文字の数より 1 多い」という条件です。Lean 4.37.1 で、追加のライブラリなしで通ります。

```lean
/- 1 行の読み取り。`decode_text`（std/TensorCodec.tz:2001-2030）のうち、コメントと改行を除いた部分 -/
inductive Sym | one | tab | space | comma
  deriving DecidableEq

open Sym

/-- `is_blank`（1945 行）。CR は空白と同じに働くので省く -/
def blank (s : Sym) : Bool := s = tab || s = space

/-- `parse_field`（1949 行）が値を返すか。前後の空白を除いた残りが、`1` だけの並びかを見る -/
def value (field : List Sym) : Bool :=
  let trimmed := ((field.dropWhile blank).reverse.dropWhile blank)
  trimmed != [] && trimmed.all (· = one)

/-- 区切り文字 `d` の間の並び。2007〜2026 行のループが読むフィールドの列 -/
def split (d : Sym) : List Sym → List (List Sym)
  | [] => [[]]
  | s :: rest => match split d rest with
    | [] => [[s]]
    | field :: more => if s = d then [] :: field :: more else (s :: field) :: more

/-- 行の結果: 飛ばす、エラー、`n` 個のフィールド -/
inductive Row | skipped | error | fields (n : Nat)
  deriving DecidableEq

def read (d : Sym) (from_ : List Sym) : Row :=
  let fields := split d from_
  if fields.all value then .fields fields.length else .error

/-- 今の規則: 先頭の空白を飛ばした位置（`cursor`）から、フィールドを読む -/
def current (d : Sym) (line : List Sym) : Row :=
  let rest := line.dropWhile blank
  if rest = [] then .skipped else read d rest

/-- 直した規則: 飛ばした位置は空行の判定だけに使い、行の先頭（`start`）から読む -/
def fixed (d : Sym) (line : List Sym) : Row :=
  if line.dropWhile blank = [] then .skipped else read d line

/-- 仕様: 受理した行のフィールドの数は、区切り文字の数より 1 多い（空のフィールドはエラーで、消えない） -/
def lawful (d : Sym) (line : List Sym) (row : Row) : Bool :=
  match row with
  | .fields n => n = line.count d + 1
  | _ => true

def lines : Nat → List (List Sym)
  | 0 => [[]]
  | n + 1 => (lines n).flatMap fun line => [one, tab, space, comma].map (· :: line)

def upTo (n : Nat) : List (List Sym) := (List.range (n + 1)).flatMap lines

/-- 反例: `\t1` は 2 つのフィールドを持つのに、1 つの行として受理される。`,1` はエラーになる -/
theorem tab_loses_a_field : current tab [tab, one] = .fields 1 ∧ current comma [comma, one] = .error := by decide
theorem current_is_wrong : lawful tab [tab, one] (current tab [tab, one]) = false := by decide

/-- 直した規則では、長さ 4 までの 341 行のどれも、フィールドの数が合う -/
theorem fixed_is_lawful :
    (upTo 4).all (fun line => lawful tab line (fixed tab line) && lawful comma line (fixed comma line)) = true := by
  decide +kernel

/-- 直した規則で結果が変わるのは、区切り文字がタブで、先頭の空白の並びにタブがある行だけ -/
theorem only_leading_tabs_change :
    (upTo 4).all (fun line => fixed comma line = current comma line &&
      (fixed tab line = current tab line || (line.takeWhile blank).contains tab)) = true := by
  decide +kernel
```
