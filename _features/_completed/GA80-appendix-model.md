# GA80 付録: パターンの中の `( … )` を、パターンと式のどちらに読むかのモデル

[GA80.md](GA80-parenthesized-pattern-nested-negative-literal.md) の `grouped_pattern` と `pattern_argument_expression` を写したモデルです。
照らし合わせる仕様は、`docs/language/05-control-and-expressions.md` の「match と分解」の表と、「アクティブパターン」の引数の説明です。
`Pat` は、変数、`1`、`-1`、OR、`Some`、2 要素のタプル、引数を取るアクティブパターンだけです。配列・リスト・record・型注釈は入れていません。
深さ 2 までの 348 個のパターンと、引数 13 通りを 4 つの位置に置いた 52 個で、`now` の答えは実際のコンパイラの受理と拒否に全部一致しました。
`fixed` は「追加の調査結果」の表の規則です。字句を 1〜6 個並べたものと、それを `Some ( … )`・`Divisible ( … )` の中に置いたもの、合わせて 5,846,148 通りで、`now` が受理して `fixed` が拒否する並びはありませんでした（モデルを実行して数えた）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! パターンの中の `( … )` を、パターンと式のどちらに読むか。元は `src/parse_control.rs`（HEAD `53d32133`）の `named_pattern`（1848-1880）・
    `grouped_pattern`（1890-1921）・`pattern_argument_expression`（1940-2004）と、`src/control.rs` の `active_argument`（2702-2751）。 -/
namespace Group

/-- `case` は共用体の case（`Some`）、`recog` は引数を取る認識器（`Divisible`）、`const` は定数（`LIMIT`）、`low` は変数か関数。
    パーサーには、前の 3 つとも「大文字で始まる名前」にしか見えない -/
inductive Tok where
  | case | recog | const | low | num | minus | plus | bar | comma | lp | rp
deriving DecidableEq

def Tok.upper (t : Tok) : Bool := t == .case || t == .recog || t == .const

/-- 読んだ結果。`value` は変数か数、`expr` は式として読んだ `( … )`（`PatternKind::Argument`）、`both p` は式とパターン `p` の両方を残した `( … )` -/
inductive Tree where
  | value | expr | both (p : Tree) | alt (a b : Tree) | pair (a b : Tree) | name (t : Tok) | app (head arg : Tree)

/-- `now` は今の規則、`fixed` は「追加の調査結果」の表の規則、`single` は、パターンを先に読み、読めた方だけを残す規則 -/
inductive Rule where | now | fixed | single
deriving DecidableEq

/-- `pattern_argument_expression`: `(` の次から、対応する `)` か、深さ 0 の `,` まで。`first` はグループの最初の字句か -/
def scan : List Tok → Nat → Bool → Bool
  | [], _, _ => false
  | .rp :: ts, depth, _ => depth != 0 && scan ts (depth - 1) false
  | .lp :: ts, depth, _ => scan ts (depth + 1) false
  | .comma :: ts, depth, _ => depth != 0 && scan ts depth false
  | .plus :: _, _, _ => true
  | .minus :: ts, depth, first => !first || ts.head? != some .num || scan ts depth false
  | .low :: t :: ts, depth, _ => t.upper || t == .low || t == .lp || scan (t :: ts) depth false
  | _ :: ts, depth, _ => scan ts depth false

/-- 式として読み、対応する `)` の次からを返す（`|` は、式ではビットごとの OR）。今の規則では、深さ 0 の `,` が構文エラーになる -/
def asExpr (r : Rule) : List Tok → Nat → Option (List Tok)
  | [], _ => none
  | .lp :: ts, d => asExpr r ts (d + 1)
  | .rp :: ts, 0 => some ts
  | .rp :: ts, d + 1 => asExpr r ts d
  | .comma :: ts, d => if d == 0 && r == .now then none else asExpr r ts d
  | _ :: ts, d => asExpr r ts d

mutual
/-- `pattern` -/
def pattern : Nat → Rule → List Tok → Option (Tree × List Tok)
  | 0, _, _ => none
  | n + 1, r, ts => match atom n r false ts with
    | some (a, .bar :: ts) => (pattern n r ts).map fun (b, ts) => (.alt a b, ts)
    | other => other
/-- `pattern_atom` と `grouped_pattern`。`arg` は、大文字の名前の引数か -/
def atom : Nat → Rule → Bool → List Tok → Option (Tree × List Tok)
  | 0, _, _, _ => none
  | n + 1, r, arg, ts => match ts with
    | .num :: ts | .low :: ts | .minus :: .num :: ts => some (.value, ts)
    | .lp :: ts =>
      let expr := asExpr r ts 0
      if r == .now then (if scan ts 0 true then expr.map (.expr, ·) else group n r ts)
      else match group n r ts with
        | some (p, rest) => some (if arg && r == .fixed && expr.isSome then .both p else p, rest)
        | none => expr.map (.expr, ·)
    | t :: ts => if t.upper then args n r (.name t) ts else none
    | [] => none
/-- `(` の次から: パターンか、2 つのパターンのタプル -/
def group : Nat → Rule → List Tok → Option (Tree × List Tok)
  | 0, _, _ => none
  | n + 1, r, ts => match pattern n r ts with
    | some (a, .rp :: ts) => some (a, ts)
    | some (a, .comma :: ts) => match pattern n r ts with
      | some (b, .rp :: ts) => some (.pair a b, ts)
      | _ => none
    | _ => none
/-- `named_pattern` の引数の並び -/
def args : Nat → Rule → Tree → List Tok → Option (Tree × List Tok)
  | 0, _, _, _ => none
  | n + 1, r, head, ts =>
    let starts : Bool := match ts with
      | t :: _ => t.upper || t == .num || t == .low || t == .lp || t == .minus
      | [] => false
    if starts then match atom n r true ts with
      | some (a, ts) => args n r (.app head a) ts
      | none => none
    else some (head, ts)
end

/-- `active_argument`: 認識器の引数として読めるか -/
def isValue : Tree → Bool
  | .value | .expr | .both _ | .name .case | .name .const => true
  | .pair a b => isValue a && isValue b
  | _ => false

/-- 型検査が受理するか。式だけの `( … )` は、認識器の引数にだけ書ける -/
def valid : Tree → Bool
  | .value | .name .case | .name .const => true
  | .both p | .app (.name .case) p => valid p
  | .alt a b | .pair a b => valid a && valid b
  | .app (.name .recog) e => isValue e
  | _ => false

def accepts (r : Rule) (ts : List Tok) : Bool := match pattern 40 r ts with
  | some (t, []) => valid t
  | _ => false

/-- 仕様の表のパターン。`test i` は、認識器に `arguments` の `i` 番目の引数を付けたもの -/
inductive Pat where
  | var | one | neg | test (i : Nat) | alt (a b : Pat) | some (p : Pat) | pair (a b : Pat)

/-- `k`、`3`、`(k + 1)`、`(twice k)`、`(LIMIT - 1)`、`(k | -1)`、`((k + 1) | 3)`、`(Some (k + 1))`、`(Some (-1))` と、
    `(k | 3)`、`(Some k)`、`(Some 3)`、`(k + 1, 3)` -/
def arguments : List (List Tok) :=
  [[.low], [.num], [.lp, .low, .plus, .num, .rp], [.lp, .low, .low, .rp], [.lp, .const, .minus, .num, .rp], [.lp, .low, .bar, .minus, .num, .rp],
   [.lp, .lp, .low, .plus, .num, .rp, .bar, .num, .rp], [.lp, .case, .lp, .low, .plus, .num, .rp, .rp], [.lp, .case, .lp, .minus, .num, .rp, .rp],
   [.lp, .low, .bar, .num, .rp], [.lp, .case, .low, .rp], [.lp, .case, .num, .rp], [.lp, .low, .plus, .num, .comma, .num, .rp]]

def Pat.toks : Pat → List Tok
  | var => [.low] | one => [.num] | neg => [.minus, .num]
  | test i => .recog :: arguments.getD i []
  | alt a b => a.toks ++ .bar :: b.toks
  | pair a b => .lp :: a.toks ++ .comma :: b.toks ++ [.rp]
  | some p => .case :: match p with
    | var | one | pair .. => p.toks
    | _ => .lp :: p.toks ++ [.rp]

def pats : Nat → List Pat
  | 0 => [.var, .one, .neg]
  | n + 1 => pats 0 ++ [.alt .one .neg, .test 0, .test 2] ++ (pats n).map .some ++ (pats n).flatMap fun a => (pats n).map (.pair a)

/-- 反例: `(Some (-1), n)`・`Some (Some (-1))`・`(1 | -1, n)`・`Some (Divisible (k + 1))`。前後を入れ替えた `(n, Some (-1))` は受理される -/
theorem rejected :
    ([.pair (.some .neg) .var, .some (.some .neg), .pair (.alt .one .neg) .var, .some (.test 2)] : List Pat).all
      (fun p => !accepts .now p.toks) = true ∧
    accepts .now (Pat.pair .var (.some .neg)).toks = true := by decide +kernel
theorem now_count : ((pats 2).length, ((pats 2).filter fun p => !accepts .now p.toks).length) = (348, 147) := by decide +kernel

/-- 認識器の引数は、今は前の 9 個だけが受理される。仕様は、どれも引数の式として書けるとしている -/
theorem arguments_now : (List.range 13).map (fun i => accepts .now (Pat.test i).toks) =
    List.replicate 9 true ++ List.replicate 4 false := by decide +kernel

/-- 直した規則は、深さ 2 までのどのパターンも、どの引数も（`Some ( … )` の中でも）受理する -/
theorem fixed_accepts : (pats 2).all (fun p => accepts .fixed p.toks) = true ∧
    (List.range 13).all (fun i => accepts .fixed (Pat.test i).toks && accepts .fixed (Pat.some (.test i)).toks) = true := by decide +kernel

/-- 読めた方だけを残すと、今は受理される `Divisible (LIMIT - 1)`・`(k | -1)`・`((k + 1) | 3)` が、パターンとして読まれて拒否される -/
theorem single_breaks : [4, 5, 6].all (fun i => accepts .now (Pat.test i).toks && !accepts .single (Pat.test i).toks) = true := by decide +kernel

end Group
```
