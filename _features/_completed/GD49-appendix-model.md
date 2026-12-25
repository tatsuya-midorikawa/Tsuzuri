# GD49 付録: 波括弧のブロックで始まるインデント本体の、終わりの判定のモデル

`for`・`if` の行と、`x` に足す文の行だけの小さい言語で、仕様の文から書いた「行 `j` は行 `i` の本体にある」（`inBody`）と、パーサーの読み方（`block`）を並べます。
今の規則 `now` は、GD49 の `looped` で 13、`branch false` で 10 を返します（仕様では 33 と 0。`now_is_wrong`）。
改行の後の `{` をいつもインデント本体として読む規則 `always` は、`for` と同じ列に `{` を置く今の正しい書き方を壊します（`always_breaks_c_style`）。直した規則 `fixed` は、どちらも正しく読みます。
3 行までのすべてのプログラム 423 個では、`now` は 16 個で仕様と違い、`fixed` は 0 個です（`small_programs`）。`List.range 4` を `List.range 5` に変えた 4 行までの 3,255 個では、216 個と 0 個です。
`}` と同じ行の演算子（`pick` の形）と `;`、`do!` のある本体は、モデルにありません。Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 本体を持つ行（`for`・`if`）と、`x` に足す文の行だけのプログラム。行番号は HEAD `53d32133` のもの。 -/

inductive Item
  | add (v : Nat)     -- `x = x + v`
  | brace (v : Nat)   -- `{ x = x + v }`
  | loop (n : Nat)    -- `for _i in 0 ..< n do`。`if … then` は、条件が真なら `loop 1`、偽なら `loop 0`
/-- 列と、その行の内容。 -/
abbrev Line := Nat × Item

/-! ### 仕様（`docs/language/01-overview-and-declarations.md` の「ソースと宣言」）
「`=`, `then`, `do`, `->` などのトークンに続く複数行の式ブロック（インデント本体）は、最初の式のインデントレベルを基準として解釈され、
それより浅いインデントが出現した時点でブロックが終了します。」 -/

/-- 行 `j` は、行 `i` の本体にある: 行 `i + 1` から行 `j` までに、行 `i + 1` の列より浅い行がない。 -/
def inBody (p : List Line) (i j : Nat) : Bool :=
  match p.drop (i + 1) with
  | [] => false
  | body@((base, _) :: _) => (body.take (j - i)).all fun l => decide (base ≤ l.1)

/-- 行 `j` が実行される回数。 -/
def times (p : List Line) (j : Nat) : Nat :=
  (List.range j).foldl (init := 1) fun (t i : Nat) => match p[i]? with
    | some (_, Item.loop n) => if inBody p i j then t * n else t
    | _ => t

/-- 0 から始めた `x` の最後の値。 -/
def spec (p : List Line) : Nat :=
  (List.range p.length).foldl (init := 0) fun (x j : Nat) => match p[j]? with
    | some (_, Item.add v) | some (_, Item.brace v) => x + times p j * v
    | _ => x

/-! ### パーサー（`layout_block` と `body_expression_inner`） -/

inductive Rule | now | always | fixed

/-- `{` で始まる本体を、対応する `}` で終える条件。`header` は `do`・`then` のある行の列、`base` は `{` の列、`rest` は `}` の後ろの行。 -/
def Rule.wholeBody : Rule → (header base : Nat) → (rest : List Line) → Bool
  | .now, _, _, _ => true                        -- src/parse_control.rs:414。改行より先に `{` を調べる
  | .always, _, _, _ => false                    -- 改行の後なら、いつもインデント本体として読む
  | .fixed, header, base, rest => decide (base ≤ header) || match rest with
    | [] => true
    | (c, _) :: _ => decide (c < base)

/-- 列 `indent` のブロックを読み、`x` に足される値と、残りの行を返す。 -/
def block (r : Rule) : (fuel indent : Nat) → List Line → Nat × List Line
  | 0, _, p => (0, p)
  | _, _, [] => (0, [])
  | fuel + 1, indent, (c, item) :: rest =>
    if c < indent then (0, (c, item) :: rest) else  -- src/parse_control.rs:474。深い行は、このブロックの文になる
    let (here, rest) := match item, rest with
      | .add v, _ | .brace v, _ => (v, rest)
      | .loop _, [] => (0, [])
      | .loop n, (base, first) :: after =>
        let whole := match first with | .brace _ => r.wholeBody c base after | _ => false
        match whole, first with
        | true, .brace v => (n * v, after)          -- `self.block()`
        | _, _ => let body := block r fuel base rest; (n * body.1, body.2) -- src/parse_control.rs:422
    let next := block r fuel indent rest
    (here + next.1, next.2)

def run (r : Rule) (p : List Line) : Nat := (block r (2 * p.length + 1) 4 p).1

/-! ### 反例 -/

/-- `looped`: 4 列の `for`、8 列の `{ x = x + 1 }`、8 列の `x = x + 10`。 -/
def looped : List Line := [(4, .loop 3), (8, .brace 1), (8, .add 10)]
/-- `branch false`: `if` の条件が偽。 -/
def branch : List Line := [(4, .loop 0), (8, .brace 1), (8, .add 10)]
theorem now_is_wrong : run .now looped = 13 ∧ spec looped = 33 ∧ run .now branch = 10 ∧ spec branch = 0 := by decide

/-- `for` と同じ列の `{ x = x + 1 }` と、同じ列の `x = x + 10`。今の値は 13。 -/
def cStyle : List Line := [(4, .loop 3), (4, .brace 1), (4, .add 10)]
/-- いつもインデント本体として読むと、`for` の後ろの行まで本体に入る。 -/
theorem always_breaks_c_style : run .now cStyle = 13 ∧ run .always cStyle = 33 ∧ run .fixed cStyle = 13 := by decide

/-! ### 直した規則は、3 行までのすべてのプログラムで仕様と一致する（列は 4・8・12、`for` の回数は 0 か 3） -/

/-- 行 `j` に書ける行のすべて。足す値は、行ごとに変える。 -/
def lines (j : Nat) : List Line :=
  [4, 8, 12].flatMap fun c => [(c, .add (10 ^ j)), (c, .brace (10 ^ j)), (c, .loop 0), (c, .loop 3)]
def programs : Nat → List (List Line)
  | 0 => [[]]
  | n + 1 => (programs n).flatMap fun p => (lines n).map fun l => p ++ [l]
/-- `for`・`if` の行の次に、より深い行がある。 -/
def wellFormed (p : List Line) : Bool :=
  (p.zip ((p.drop 1).map (·.1) ++ [0])).all fun (l, next) => match l.2 with | .loop _ => decide (l.1 < next) | _ => true
def small : List (List Line) := ((List.range 4).flatMap programs).filter wellFormed

/-- 423 個のうち、今の規則が仕様と違うのは 16 個。直した規則では 0 個。 -/
theorem small_programs :
    small.length = 423 ∧ small.countP (fun p => run .now p != spec p) = 16 ∧ small.countP (fun p => run .fixed p != spec p) = 0 := by
  decide +kernel
```
