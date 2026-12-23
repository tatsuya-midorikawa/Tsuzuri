# GB96 付録: エラーの後に呼び直した `read_line` のモデル（Lean 4）

`std/BufIo.tz` の `read_until` と `read_line` を、届くバイトとエラーの列の上の関数として書いたものです。`readUntil` は内部バッファを省いています（エラーがないとき、結果がバッファの容量とチャンクの切れ方によらないことは、別のモデルで確かめました）。
`spec` は仕様の文から書いた動作です。`now_…` の 3 つが反例で、`fixed_agrees` は、直した規則が長さ 4 以下のすべての列（341 個）と 4 通りの上限で仕様と一致することを示します。
最後の `#eval` は `[268, 138, 92, 64]` を出力します。上限が 1・2・3・9 のときに、今の規則が仕様と違う列の数です。

```lean
-- 読み込みの列。`some b` は届いた 1 バイト、`none` は 1 回だけ起きるエラー（タイムアウトなど）
abbrev Events := List (Option Nat)
abbrev CR := 13
abbrev LF := 10

inductive Status | ok | error deriving DecidableEq, Repr

-- `read_until`（std/BufIo.tz:404-435）: `LF` まで、入力の終わりまで、エラーまで、`budget` バイトまで
-- 読み、今回の呼び出しで追記したバイト列を返す
def readUntil : Nat → Events → Status × List Nat × Events
  | _, [] => (.ok, [], [])
  | _, none :: rest => (.error, [], rest)
  | 0, events => (.error, [], events)
  | budget + 1, some b :: rest =>
    if b = LF then (.ok, [b], rest)
    else if budget = 0 then (.error, [b], rest)
    else
      let (status, more, rest) := readUntil budget rest
      (status, b :: more, rest)

-- 終わった行の末尾を除く（std/BufIo.tz:462-467）。`count` は、この行のバイト数とみなす数
def trim (count : Nat) (output : List Nat) : List Nat :=
  if output.getLast? = some LF then
    if count ≥ 2 ∧ output.dropLast.getLast? = some CR then output.dropLast.dropLast
    else output.dropLast
  else output

inductive Rule | now | fixed deriving DecidableEq

-- エラーで終わった呼び出しの記録: この行に追記したバイト数と、そのときの `output` の長さ。今の規則は使わない
structure Partial where
  bytes : Nat
  length : Nat

def Partial.none : Partial := ⟨0, 0⟩

-- `read_line`（std/BufIo.tz:456-468）。結果の `some true` は行、`some false` は入力の終わり、`none` はエラー
def readLine (rule : Rule) (max : Nat) (output : List Nat) (part : Partial) (events : Events) :
    Option Bool × List Nat × Partial × Events :=
  let before := if output.length = part.length then part.bytes else 0 -- 長さが違えば、行の続きではない
  let (status, added, rest) := readUntil max events
  let output := output ++ added
  let count := match rule with | .now => added.length | .fixed => before + added.length
  match status with
  | .error => (none, output, ⟨before + added.length, output.length⟩, rest)
  | .ok => if count = 0 then (some false, output, .none, rest) else (some true, trim count output, .none, rest)

-- 呼び出し側: エラーなら同じ `output` で呼び直し、行が返ったら `output` を空にする
def lines (rule : Rule) (max : Nat) : Nat → List Nat → Partial → Events → List (List Nat)
  | 0, _, _, _ => []
  | fuel + 1, output, part, events =>
    match readLine rule max output part events with
    | (none, output, part, rest) => lines rule max fuel output part rest
    | (some false, _, _, _) => []
    | (some true, output, part, rest) => output :: lines rule max fuel [] part rest

-- 仕様: エラーと関係なく、届いたバイト列を `LF` で区切り、`LF` の直前の `CR` を除く
def spec (line : List Nat) : List Nat → List (List Nat)
  | [] => if line = [] then [] else [line]
  | b :: rest =>
    if b = LF then (if line.getLast? = some CR then line.dropLast else line) :: spec [] rest
    else spec (line ++ [b]) rest

def agrees (rule : Rule) (max : Nat) (events : Events) : Bool :=
  lines rule max 12 [] .none events = spec [] (events.filterMap id)

-- `a`・`CR`・`LF`・エラーの、長さ `n` の列すべて
def all : Nat → List Events
  | 0 => [[]]
  | n + 1 => (all n).flatMap fun events => [some 97, some CR, some LF, none].map (· :: events)

-- 反例: `CR` と `LF` の間のエラー、`CR` で上限に達した呼び出し、改行のない最後の行の後のエラー
theorem now_keeps_cr : lines .now 9 12 [] .none [some 97, some CR, none, some LF] = [[97, CR]] := by decide
theorem now_keeps_cr_limit : lines .now 2 12 [] .none [some 97, some CR, some LF] = [[97, CR]] := by decide
theorem now_loses_line : lines .now 9 12 [] .none [some 97, none] = [] := by decide

-- 今の規則も、エラーがなく上限に達しなければ仕様どおり
theorem now_without_error : ((all 4).filter (!·.contains none)).all (agrees .now 9) = true := by decide

set_option maxRecDepth 100000 in
-- 直した規則は、長さ 4 以下のすべての列で、上限が 1・2・3・9 のどれでも仕様どおり
theorem fixed_agrees :
    ([0, 1, 2, 3, 4].all fun n => [1, 2, 3, 9].all fun max => (all n).all (agrees .fixed max)) = true := by
  decide

-- 最初の呼び出しより前から `output` にある `CR` は、どちらの規則でも残る（tests/buf_io.rs:322-326）
theorem prefilled : ∀ rule ∈ [Rule.now, .fixed], (readLine rule 9 [65, CR] .none [some LF]).2.1 = [65, CR] := by decide

-- 行の途中で `output` を空にした呼び出し側には、空にした後の分だけが返る
theorem cleared : (readLine .fixed 9 [] ⟨2, 2⟩ [some 98, some LF]).2.1 = [98] := by decide

-- エラーの後に `output` を行の前の長さ（2）へ戻した呼び出し側でも、行の前からある `CR` は残る
theorem truncated : (readLine .fixed 9 [65, CR] ⟨1, 3⟩ [some LF]).2.1 = [65, CR] := by decide

-- 件数: 列は 341 個。エラーか上限がある列で、今の規則が仕様と違うもの
#eval ((List.range 5).flatMap all).length
#eval [1, 2, 3, 9].map fun max => (((List.range 5).flatMap all).filter (!agrees .now max ·)).length
```
