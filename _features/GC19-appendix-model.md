# GC19 付録: 空きになった P と、列に入った G の見落としのモデル

GC19 の `Main.tz` の A・B・C と P 2 個を、`tzr_handoffp`・`tzr_after_yield`・`tzr_findrunnable`・`tzr_preempt_scan` の規則で動かし、到達できる状態をすべて調べます。
今の規則では、B が全体の列に、空きの P が 1 つあるのに、どのスレッドも進めない状態 `lost` に着きます（`now_sticks`。到達できる状態は 214 個）。
直すのが片方だけだと、止まる状態が残ります（`handoff_alone_sticks`・`yield_alone_sticks`）。両方を直すと、なくなります（`repaired`。プリエンプトがあるときに 209 個、ないときに 47 個）。
`handoff_alone_sticks` は、ロックを離した後で列を見る規則のものです。ロックを持ったまま見る規則では、このモデルに止まる状態はありません。このモデルの `S.go` は、全体の列から G を 1 つずつ取り、まとめて環へ移す途中を表さないからです。`tzr_after_yield` の修正も要ることは、その途中を持つ大きいモデルで確かめました（チケットの「進め方」1）。
Lean 4.37.1 で検査を通ります（20 秒ほどかかります）。`sorry` と `native_decide` は使っていません。

```lean
/-! P が 2 個のスケジューラーと、`Main.tz` の A・B・C。行番号は `src/runtime/tzroutine.c`（HEAD `53d32133`）のもの。
`docs/architecture/03-frontend-and-types.md` の「tzroutine のランタイム（TZ01）」:
「P を返した M は spinning でもそうでなくても、返した後にもう一度すべての環を見ます（取りこぼしの防止）。」
B が P0 で、A が P1 で走っているところから始める。A の呼び出しは戻らない（入力を待つ間だけを見る）。
時間は扱わない。sysmon の「10 ms 後」は「その後のいつか」である。 -/

inductive G | A | B | C deriving BEq
inductive P | idle | runs (g : G) | call deriving BEq -- `call`: 呼び出しの中の P（`TZR_P_SYSCALL`）
/-- 走れる G の列。`none` は全体の列、`some i` は P `i` の列（`runnext` と環）。 -/
abbrev Q := Option Nat

structure S where
  ps : List (P × List G) := [(.runs .B, []), (.runs .A, [])] -- P の状態と、その列
  global : List G := []                                      -- 全体の列
  awake : Bool := false                                      -- `tzr_wakep` が起こした M が、まだ仕事を探していない
  looks : List (List Q) := []                                -- P を空きにした後で列を見ている M が、まだ見ていない列
  a : Nat := 0
  b : Nat := 0
  c : Nat := 0                                               -- A・B・C が終えた操作の数
  deriving BEq

/-- `tzr_handoffp` が、P を空きにした後で見る列。`globalOnly` は今の規則。`every` は、ロックを離した後で、すべての列を順に見る。
`locked` は、`tzr_sched.lock` を持ったまま見る。その間、ほかの M は全体の列に入れることも、そこから取ることもできない。 -/
inductive Look | globalOnly | every | locked deriving BEq

structure Rule where
  look : Look
  yields : Bool   -- `tzr_after_yield` が、G を全体の列に入れた後で M を起こす
  preempts : Bool -- G が sysmon の求めに応じる。`false` は、検査も信号もない生成コードのループ

def S.hasIdle (s : S) : Bool := s.ps.any (·.1 == .idle)
def S.queue (s : S) : Q → List G
  | none => s.global
  | some i => (s.ps[i]?.map (·.2)).getD []
def S.put (s : S) (i : Nat) (p : P) (q : List G) : S := { s with ps := s.ps.set i (p, q) }

/-- `tzr_wakep`（1387-1392 行）。空きの P がなければ、誰も起こさない。 -/
def S.wake (s : S) : S := if s.hasIdle then { s with awake := true } else s

/-- P `i` の M が次の G を選ぶ（`tzr_findrunnable`）。自分の列、全体の列、ほかの P の列の順。
なければ P を空きにして、P ごとに環と全体の列を見る（1729-1749 行）。 -/
def S.go (s : S) (i : Nat) : S :=
  match s.queue (some i), s.global, s.ps[1 - i]? with
  | g :: q, _, _ => s.put i (.runs g) q
  | [], g :: q, _ => { s with global := q }.put i (.runs g) []
  | [], [], some (p, g :: q) => ((s.put i (.runs g) []).put (1 - i) p q).wake
  | [], [], _ => { s.put i .idle [] with looks := [some 0, none, some 1, none] :: s.looks }

/-- P `i` で走る G の操作 1 つ。待っているフラグが 0 なら進まない。 -/
def S.exec (s : S) (i : Nat) (g : G) : List S :=
  let q := s.queue (some i)
  match g, s.a, s.b, s.c with
  | .A, 0, b, _ => if 2 ≤ b then [{ s with a := 1 }] else []        -- `wait_for ready`
  | .A, _, _, _ => [s.put i .call q]                                -- `IO.gets ()`
  | .B, _, 0, _ => [({ s with b := 1 }.put i (.runs .B) (.C :: q)).wake] -- C を起動する（2593・2599 行）
  | .B, _, 1, _ => [{ s with b := 2 }]                              -- `ready` を 1 にする
  | .B, _, 2, c => if 1 ≤ c then [{ s with b := 3 }] else []        -- `wait_for ping`
  | .B, _, 3, _ => [{ s with b := 4 }]                              -- `pong` を 1 にする
  | .C, _, _, 0 => [{ s with c := 1 }]                              -- `ping` を 1 にする
  | .C, _, b, 1 => if 4 ≤ b then [{ s with c := 2 }] else []        -- `wait_for pong`
  | _, _, _, _ => [s.go i]                                          -- 本体の終わり

/-- P を空きにした M が、次の列を見る。G があれば M を起こす。 -/
def S.look (s : S) : List S :=
  (List.range s.looks.length).map fun j =>
    let rest := s.looks.eraseIdx j
    match s.looks[j]?.getD [] with
    | [] => { s with looks := rest }
    | q :: qs => if !(s.queue q).isEmpty then { s with looks := rest }.wake
      else { s with looks := if qs.isEmpty then rest else s.looks.set j qs }

/-- 次の状態のすべて。どのスレッドが先に動くかは決まっていない。 -/
def next (r : Rule) (s : S) : List S :=
  s.look ++ [0, 1].flatMap fun (i : Nat) => match s.ps[i]? with
    | some (.runs g, q) => s.exec i g ++
      -- `tzr_preempt_scan`（3576-3578 行）は、その P の列に G があるか、空きの P がなく全体の列に G があるときだけ求める
      if r.preempts && (!q.isEmpty || (!s.global.isEmpty && !s.hasIdle)) then
        let t := { s with global := s.global ++ [g] }               -- `tzr_after_yield`（2290-2296 行）
        [(if r.yields then t.wake else t).go i]
      else []
    | some (.call, q) =>                                            -- `tzr_retake` と `tzr_handoffp`（2766-2776 行）
      [if !q.isEmpty || !s.global.isEmpty then s.go i
       else
        let t := s.put i .idle []
        match r.look with
        | .globalOnly => { t with looks := [none] :: s.looks }
        | .every => { t with looks := [none, some 0, some 1] :: s.looks }
        | .locked => if [none, some 0, some 1].any (fun q => !(t.queue q).isEmpty) then t.wake else t]
    | some (.idle, _) => if !s.awake then [] else                   -- 起こされた M が P を取って探す
        let t := { s with awake := false }.go i
        [if (t.ps[i]?.map (·.1)) == some .idle then t else t.wake]  -- 1793 行
    | none => []

/-- `{}` から到達できる状態のすべて。 -/
def reach (r : Rule) : (fuel : Nat) → (new seen : List S) → List S
  | 0, _, seen => seen
  | n + 1, new, seen =>
    match (new.flatMap (next r)).eraseDups.filter (!seen.contains ·) with
    | [] => seen
    | new => reach r n new (seen ++ new)
def states (r : Rule) : List S := reach r 60 [{}] [{}]

/-- どのスレッドも進めないのに、B か C が終わっていない状態。 -/
def stuck (r : Rule) : List S := (states r).filter fun s => (next r s).isEmpty && !(s.b == 4 && s.c == 2)

/-- C が P0 で `pong` を待ち、`pong` を 1 にする B は全体の列にいる。P1 は空きで、誰も列を見ていない。 -/
def lost : S := { ps := [(.runs .C, []), (.idle, [])], global := [.B], a := 1, b := 2, c := 1 }
/-- B が P0 で `ping` を待ち、`ping` を 1 にする C はその列にいる。P1 は空きで、誰も列を見ていない。 -/
def kept : S := { ps := [(.runs .B, [.C]), (.idle, [])], a := 1, b := 2 }

theorem now_sticks : stuck ⟨.globalOnly, false, true⟩ == [lost] := by decide +kernel
/-- `tzr_handoffp` だけを直し、ロックを離した後で見る規則。全体の列を見た後、P0 の列を見る前に、B が全体の列へ、C が P0 の列から走り始める。 -/
theorem handoff_alone_sticks : stuck ⟨.every, false, true⟩ == [lost] := by decide +kernel
/-- `tzr_after_yield` だけを直した規則。B が求めに応じないループなら、C を見る M がいない。 -/
theorem yield_alone_sticks : stuck ⟨.globalOnly, true, false⟩ == [kept] := by decide +kernel
/-- 両方を直した規則（`tzr_handoffp` は、ロックを持ったまま見る）。止まる状態はない。 -/
theorem repaired : stuck ⟨.locked, true, true⟩ == [] ∧ stuck ⟨.locked, true, false⟩ == [] := by decide +kernel
```
