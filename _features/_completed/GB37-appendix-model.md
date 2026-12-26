# GB37 付録: ホストのスレッドが終わらせる待ちと、デッドロックの判定の最小のモデル

次の Lean 4 のモデルは、2 つのスレッドのすべての実行の順序を調べます。今の判定は、送るスレッドが残っているのに、デッドロックと判定します（`false_deadlock`）。「進め方」1 の規則では、それが起きず、待ちも残りません（`repaired`）。共有の `Anchor` が残っているかを調べることと、値から `Channel` を取り出したスレッドを数えることは、どちらも必要です（`both_are_needed`）。モデルでは、前者を `outside` の数で、後者を `read` で表しました。実装は `outside` に当たる数を持たず、報告の直前に、残っているものを探します。`still_reported` は直した後も報告される待ちで、`price` は D1 で報告されなくなる待ちです。`MainThread.post` で投入した関数の数は、`Anchor` の数と同じ欄（`outside`）で表しました。Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! デッドロックの判定 `tzr_checkdead` と、ホストのスレッドが終わらせる待ち。行番号は、HEAD `53d32133` の
`src/runtime/tzroutine.c` のもの。 -/

/-- 1 つのスレッドの操作。 -/
inductive Op
  | share             -- 共有の `Anchor` を作る（7788 行）。または、`MainThread.post` で関数を投入する
  | unshare           -- その `Anchor` の値を drop する。または、投入した関数の呼び出しが終わる
  | signal (n : Nat)  -- ホストの関数で、ほかのスレッドに知らせる（トークンを渡す、など）
  | wait (n : Nat)    -- ホストの関数で、その知らせを待つ
  | read              -- `Anchor.read_shared` で、値からチャネルを取り出す（7797 行）
  | recv              -- `Channel.recv`: 空なら、数から外れて待ち、判定する（`tzr_park`、2044 行）
  | send              -- `Channel.send`: 待っている相手を起こす（`tzr_ready`、2075 行）
deriving DecidableEq, Repr

structure Thread where
  rest : List Op          -- まだ実行していない操作
  counted : Bool := false -- 走っているスレッドに数えている（`npseudo_running`）
  parked : Bool := false  -- 待っている（`npseudo_parked`）
deriving DecidableEq, Repr

structure State where
  threads : List Thread
  outside : Nat := 0      -- 生きている共有の `Anchor` と、終わっていない投入した関数の数。今の判定は読まない
  signals : List Nat := []
  value : Bool := false   -- チャネルに値がある
  reported : Bool := false -- デッドロックと判定した
deriving DecidableEq, Repr

structure Rule where
  readsOutside : Bool -- `outside` が 0 でない間は判定しない
  countsRead : Bool   -- `read` が、そのスレッドを数える
/-- 今の規則。 -/
def now : Rule := ⟨false, false⟩
/-- 直した規則。 -/
def fixed : Rule := ⟨true, true⟩

/-- 判定（1452-1485 行）: 走っているスレッドがなく、待っているスレッドがある（この例に、タイマーなどはない）。 -/
def judge (r : Rule) (s : State) : State :=
  { s with reported := s.threads.all (!·.counted) && s.threads.any (·.parked) && !(r.readsOutside && s.outside > 0) }

/-- スレッド `i` が、次の操作を 1 つ実行する。待っているスレッドは進まない。スレッドは、待ちか送りの関数を初めて
呼んだときに数えられる（`tzr_pseudo`、1962 行）。 -/
def step (r : Rule) (s : State) (i : Nat) : Option State :=
  match s.threads[i]? with
  | some { rest := op :: rest, counted, parked := false } =>
    let put (counted parked : Bool) := s.threads.set i { rest, counted, parked }
    match op with
    | .share => some { s with threads := put counted false, outside := s.outside + 1 }
    | .unshare => some (judge r { s with threads := put counted false, outside := s.outside - 1 })
    | .signal n => some { s with threads := put counted false, signals := n :: s.signals }
    | .wait n => if s.signals.contains n then some { s with threads := put counted false } else none
    | .read => some { s with threads := put (counted || r.countsRead) false }
    | .recv => if s.value then some { s with threads := put true false, value := false }
               else some (judge r { s with threads := put false true })
    | .send => if s.threads.any (·.parked)
               then some { s with threads := (put true false).map fun t =>
                 if t.parked then { t with parked := false, counted := true } else t }
               else some { s with threads := put true false, value := true }
  | _ => none

/-- 判定が出るまでに現れる状態のどれかが `p` を満たす。実行の順序をすべて調べる。 -/
def someRun (r : Rule) (p : State → Bool) : Nat → State → Bool
  | 0, s => p s
  | n + 1, s => p s || !s.reported && (List.range s.threads.length).any fun i =>
      match step r s i with | some s' => someRun r p n s' | none => false
def runs (r : Rule) (p : State → Bool) (programs : List (List Op)) : Bool :=
  someRun r p 12 { threads := programs.map ({ rest := · }) }

/-- `send` を実行するスレッドが残っているのに、デッドロックと判定する順序がある。 -/
def wrong (r : Rule) := runs r fun s => s.reported && s.threads.any fun t => !t.parked && t.rest.contains .send
/-- 判定も出ず、どのスレッドも進めず、待ちが残る順序がある。 -/
def hangs (r : Rule) := runs r fun s => !s.reported && s.threads.any (·.parked) &&
  (List.range s.threads.length).all fun i => (step r s i).isNone

/-- `fetch` と、`tz_complete` を呼ぶホストのスレッド。知らせ 0 は、トークンを渡すこと。 -/
def fetch : List (List Op) := [[.share, .signal 0, .recv, .unshare], [.wait 0, .read, .send]]
/-- `ask_main` と、投入した関数を呼ぶメインスレッド。 -/
def askMain : List (List Op) := [[.share, .signal 0, .recv], [.wait 0, .send, .unshare]]
/-- チャネルを取り出した知らせ 1 の後で、`Anchor` を解放してから待つ形。 -/
def taken : List (List Op) := [[.share, .signal 0, .wait 1, .unshare, .recv], [.wait 0, .read, .signal 1, .send]]

/-- 今の規則は、まだ `send` を呼ぶスレッドがいるのに、デッドロックと判定する。 -/
theorem false_deadlock : ∀ ps ∈ [fetch, askMain, taken], wrong now ps := by decide
/-- 直した規則では、どの順序でも誤りは起きず、待ちも残らない。 -/
theorem repaired : ∀ ps ∈ [fetch, askMain, taken], ¬ wrong fixed ps ∧ ¬ hangs fixed ps := by decide
/-- `outside` を読むだけでは足りない。 -/
theorem both_are_needed : wrong ⟨true, false⟩ taken ∧ wrong ⟨false, true⟩ fetch := by decide

/-- `Anchor` がない待ち、待つ前に解放した待ち、投入した関数が何も送らずに終わった待ちは、必ず報告される。 -/
theorem still_reported : ∀ ps ∈ [[[.recv]], [[.share, .unshare, .recv]],
    [[.share, .signal 0, .recv], [.wait 0, .unshare]]], ¬ hangs fixed ps := by decide
/-- 失うもの: 共有の `Anchor` が生きている間は、誰も起こさない待ちも報告されない。 -/
theorem price : ¬ hangs now [[.share, .recv]] ∧ hangs fixed [[.share, .recv]] := by decide
```
