# GD17 付録: 空に一致できる本体の `x+` と `x*` を、2 つのコンパイラが並べる形のモデル

パターンの木から命令列を作り、優先順位の順に実行する小さい正規表現エンジンです。規則 `pike` は今の `emit`、`byte` は今の `emit_bnfa`、`fixed` は GD17 の「進め方」1 と 2 の形で、`x+` と `x*` の並べ方だけが違います。
`plus_now` は A の、`star_now` は B の反例です。`repaired` は、直した規則で反例が消えることを示します。`always_is_wrong` は、空に一致しない本体の `x*` まで変えてはいけないことを示します。
`others_unchanged` は、節が 4 個以下のパターン 274 個の全部で、直した規則が、空に一致できる本体の繰り返しのないパターンの結果を変えないことを確かめます。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! `std/Regex.tz` の 2 つのコンパイラが `x*` と `x+` を並べる形と、そのプログラムの実行。行番号は HEAD `53d32133` のもの。 -/

inductive Re
  | eps                        -- 空のパターン
  | chr (c : Nat)              -- 1 文字
  | cat (x y : Re)
  | alt (x y : Re)             -- `x|y`。左を優先する
  | star (greedy : Bool) (x : Re)
  | plus (greedy : Bool) (x : Re)
  deriving DecidableEq

inductive Inst
  | chr (c next : Nat)         -- 文字 `c` を読んで `next` へ
  | split (a b : Nat)          -- 読まずに `a` と `b` へ。`a` を優先する
  | accept
  deriving DecidableEq

/-- 空の文字列に一致できるか。 -/
def nullable : Re → Bool
  | .eps | .star _ _ => true
  | .chr _ => false
  | .cat x y => nullable x && nullable y
  | .alt x y => nullable x || nullable y
  | .plus _ x => nullable x

/-- 今の Pike VM（`emit`）、今のバイト NFA（`emit_bnfa`）、直した規則（両方に使う）、`x*` をいつも `(x+)?` にする規則。 -/
inductive Rule | pike | byte | fixed | always
  deriving DecidableEq

/-- `x` のプログラムを `code` の後ろに足し、一致したら `out` へ進む入口を返す。 -/
def emit (r : Rule) : Re → List Inst → (out : Nat) → List Inst × Nat
  | .eps, code, out => (code, out)
  | .chr c, code, out => (code ++ [.chr c out], code.length)
  | .cat x y, code, out => let (code, entry) := emit r y code out; emit r x code entry
  | .alt x y, code, out =>
    let (code, right) := emit r y code out
    let (code, left) := emit r x code out
    (code ++ [.split left right], code.length)
  | .star greedy x, code, out =>
    let again := code.length
    let (code, body) := emit r x (code ++ [.accept]) again       -- `.accept` は、次の行で置き換える仮の命令
    let split := if greedy then Inst.split body out else .split out body
    let code := code.set again split
    if r = .always ∨ (r = .fixed ∧ nullable x) then
      (code ++ [split], code.length)                             -- `(x+)?`: 入口と、本体の後の分岐を分ける
    else (code, again)                                           -- std/Regex.tz:884-888 と 1769-1774
  | .plus greedy x, code, out =>
    let again := code.length
    let (code, body) := emit r x (code ++ [.accept]) again
    let code := code.set again (if greedy then .split body out else .split out body)
    if r = .byte then emit r x code again                        -- std/Regex.tz:1775-1785: ループの前に、本体をもう 1 つ置く
    else (code, body)                                            -- std/Regex.tz:889-896: 最後の本体へ戻る

/-- 文字を読まずに進める命令を、優先順位の順に並べる。同じ命令は 1 回だけ入れる（`add_thread`、2539-2594 行）。 -/
def close (code : List Inst) : (fuel : Nat) → (stack seen : List Nat) → List Nat
  | 0, _, seen => seen
  | _, [], seen => seen
  | fuel + 1, pc :: stack, seen =>
    if pc ∈ seen then close code fuel stack seen
    else match code[pc]? with
      | some (.split a b) => close code fuel (a :: b :: stack) (seen ++ [pc])
      | _ => close code fuel stack (seen ++ [pc])

/-- 1 文字進める。`accept` より後ろ（優先順位が低い）のスレッドは捨てる（`search`、2599-2646 行）。 -/
def step (code : List Inst) (c : Option Nat) : (threads next : List Nat) → List Nat × Bool
  | [], next => (next, false)
  | pc :: rest, next => match code[pc]? with
    | some .accept => (next, true)
    | some (.chr want target) =>
      step code c rest (if c = some want then close code (3 * code.length + 3) [target] next else next)
    | _ => step code c rest next

def run (code : List Inst) : (text threads : List Nat) → (pos : Nat) → (best : Option Nat) → Option Nat
  | [], threads, pos, best => if (step code none threads []).2 then some pos else best
  | c :: text, threads, pos, best =>
    let (next, accepted) := step code (some c) threads []
    run code text next (pos + 1) (if accepted then some pos else best)

/-- 位置 0 から始まる一致の終わり。 -/
def last (r : Rule) (x : Re) (text : List Nat) : Option Nat :=
  let (code, entry) := emit r x [.accept] 0
  run code text (close code (3 * code.length + 3) [entry] []) 0 none

/-- `(|a)`。空の一致を、文字を読む経路より優先する本体。文字は `a` が 0、`b` が 1。 -/
def body : Re := .alt .eps (.chr 0)

/-- A: `(|a)+` を `aaa` に使うと、`find`（バイト NFA）は 3 文字に、`captures`（Pike VM）は空に一致する。 -/
theorem plus_now : last .byte (.plus true body) [0, 0, 0] = some 3 ∧ last .pike (.plus true body) [0, 0, 0] = some 0 := by decide

/-- B: `(|a)*` は、どちらも 3 文字に一致する。 -/
theorem star_now : last .byte (.star true body) [0, 0, 0] = some 3 ∧ last .pike (.star true body) [0, 0, 0] = some 3 := by decide

/-- 直した規則では、どちらも空に一致する（Rust の `regex` と同じ）。 -/
theorem repaired : last .fixed (.plus true body) [0, 0, 0] = some 0 ∧ last .fixed (.star true body) [0, 0, 0] = some 0 := by decide

/-- 空に一致しない本体まで `(x+)?` にすると、`(?:a|b*?)+` を `abb` に使った結果が 2 文字（Rust と同じ）から 3 文字に変わる。 -/
theorem always_is_wrong :
    let x : Re := .plus true (.alt (.chr 0) (.star false (.chr 1)))
    last .fixed x [0, 1, 1] = some 2 ∧ last .always x [0, 1, 1] = some 3 := by decide

/-! ### 小さいパターンの全部 -/

def loops : List (Re → Re) := [.star true, .star false, .plus true, .plus false]

def looped (xs : List Re) : List Re := xs.flatMap fun x => loops.map (· x)
def pairs (xs ys : List Re) : List Re := xs.flatMap fun x => ys.flatMap fun y => [.cat x y, .alt x y]

/-- 節が 1 個、2 個、3 個、4 個のパターンの全部（文字は `a` だけ）。 -/
def one : List Re := [.eps, .chr 0]
def two : List Re := looped one
def three : List Re := looped two ++ pairs one one
def four : List Re := looped three ++ pairs one two ++ pairs two one

/-- 空に一致できる本体の繰り返しを含むか。 -/
def nullableLoop : Re → Bool
  | .eps | .chr _ => false
  | .cat x y | .alt x y => nullableLoop x || nullableLoop y
  | .star _ x | .plus _ x => nullable x || nullableLoop x

/-- 節が 4 個以下のパターンで、今の規則と直した規則の結果が違うのは、空に一致できる本体の繰り返しを含むものだけ。 -/
theorem others_unchanged : (one ++ two ++ three ++ four).all (fun x => nullableLoop x ||
    [[], [0], [0, 0], [0, 0, 0]].all fun text =>
      last .pike x text == last .fixed x text && last .byte x text == last .fixed x text) = true := by decide +kernel
```
