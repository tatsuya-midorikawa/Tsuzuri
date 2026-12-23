# GD01 付録: 1 行を読む途中でロックを放すモデル

ロックを取ってから放すまでを 1 段階として、2 人の読み手が `IO.gets` を呼ぶ順番を選べるようにしたモデルです。
今の規則は、バッファが一杯になると行の途中でロックを放すので、2 行の入力 `aaa`・`bb` が、空の行と `aaabb` になります（`mixed`。バッファは 2 バイト）。
バッファに収まる行は、今の規則でもちょうど 1 行ずつ返ります（`short_lines_are_whole`）。ロックを持ち続ける規則では、どの長さの行も、ちょうど 1 行ずつ返ります（`fixed_takes_one_line`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! `IO.gets` が 1 行を読む間の、`stdin` のロック。行番号は HEAD `53d32133` の `src/runtime/io.c` のもの。
仕様（`docs/language/02-io-trap-debug-test.md` の「IO と標準入出力」）:
「`IO.gets : unit -> IO<Maybe<string>>` は標準入力（stdin）からの 1 行読み込みを担当し」 -/

inductive Got
  | line (bytes : List Nat)    -- 1 行を返した
  | eof                        -- 入力の終わり
  | paused (part : List Nat)   -- バッファが一杯になり、行の途中でロックを放した

/-- ロックを 1 回取ってから放すまで。`part` はすでに読んだバイト、`room` はバッファの残り。改行は 10。
`keep` は、バッファを広げる間もロックを持ち続ける規則（直した規則）。結果は、読んだものと、残りの入力。 -/
def scan (keep : Bool) (part : List Nat) (room : Nat) : List Nat → Got × List Nat
  | [] => (if part = [] then .eof else .line part, [])          -- 113-125 行
  | b :: rest =>
    if b = 10 then (.line part, rest)                           -- 126-131 行
    else if room = 0 ∧ keep = false then (.paused (part ++ [b]), rest)  -- 132-138 行。読んだ 1 バイトは後で足す
    else scan keep (part ++ [b]) (room - 1) rest                -- 148 行

/-- 2 人の読み手。`IO.gets` を繰り返し呼び、返った行を `out` に足す。`part i` は、読み手 `i` の途中の行。 -/
structure World where
  input : List Nat
  part  : Nat → List Nat := fun _ => []
  out   : List (List Nat) := []

/-- 読み手 `i` がロックを取る。最初のバッファは `size` バイトで、その後は 2 倍に広がる（137 行）。 -/
def World.take (keep : Bool) (size : Nat) (w : World) (i : Nat) : World :=
  let part := w.part i
  let set (p : List Nat) : Nat → List Nat := fun j => if j = i then p else w.part j
  match scan keep part ((if part = [] then size else 2 * size) - part.length) w.input with
  | (.line l, rest)   => { input := rest, part := set [], out := w.out ++ [l] }
  | (.eof, rest)      => { w with input := rest }
  | (.paused p, rest) => { w with input := rest, part := set p }

def World.run (keep : Bool) (size : Nat) (input : List Nat) (order : List Nat) : List (List Nat) :=
  (order.foldl (World.take keep size) { input }).out

/-- 2 行の入力 `aaa`・`bb`。バッファは 2 バイト。 -/
def input : List Nat := [97, 97, 97, 10, 98, 98, 10]

/-- 読み手 0 だけなら、正しい 2 行が返る。 -/
theorem alone : World.run false 2 input [0, 0, 0, 0] = [[97, 97, 97], [98, 98]] := by decide
/-- 読み手 0 がロックを放した後に読み手 1 が取ると、1 には `aaa` の残り（空の行）が、0 には `aaabb` が返る。 -/
theorem mixed : World.run false 2 input [0, 1, 0, 0] = [[], [97, 97, 97, 98, 98]] := by decide +kernel
/-- 直した規則では、同じ順番でも正しい 2 行が返る。 -/
theorem repaired : World.run true 2 input [0, 1, 0, 0] = [[97, 97, 97], [98, 98]] := by decide

/-- 直した規則は、バッファの大きさと行の長さによらず、ロックを 1 回取るごとに、次の 1 行をちょうど取る。 -/
theorem fixed_takes_one_line (l rest part : List Nat) (room : Nat) (h : 10 ∉ l) :
    scan true part room (l ++ 10 :: rest) = (.line (part ++ l), rest) := by
  induction l generalizing part room with
  | nil => simp [scan]
  | cons b l ih =>
    have hb : b ≠ 10 := fun e => h (by simp [e])
    simp [scan, hb, ih (part ++ [b]) (room - 1) (fun m => h (List.mem_cons_of_mem _ m))]

/-- 今の規則も、行がバッファの残り（最初は 1,025 バイト）に収まれば、次の 1 行をちょうど取る。 -/
theorem short_lines_are_whole (l rest part : List Nat) (room : Nat) (h : 10 ∉ l) (fits : l.length ≤ room) :
    scan false part room (l ++ 10 :: rest) = (.line (part ++ l), rest) := by
  induction l generalizing part room with
  | nil => simp [scan]
  | cons b l ih =>
    have hb : b ≠ 10 := fun e => h (by simp [e])
    have hr : room ≠ 0 := by simp at fits; omega
    simp [scan, hb, hr, ih (part ++ [b]) (room - 1) (fun m => h (List.mem_cons_of_mem _ m)) (by simp at fits; omega)]
```
