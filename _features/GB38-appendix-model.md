# GB38 付録: 待つスレッドがほかのチャンクを手伝う規則の最小のモデル

次の Lean 4 のモデルは、スレッドごとに、実行中のチャンクのスタックを持ちます。今の規則は、再現プログラムの送る側と受け取る側を入れ替えて小さくした `pipeline` を、デッドロックにします（`now_traps`）。「ほかのスレッドがすべて眠っているときだけ手伝う」だけの規則は、今は動く `nested` を、デッドロックにします（`lastOnly_is_not_enough`）。「進め方」1 の「全員が待つときの規則」を足すと、どちらのプログラムも、すべての実行の順序で最後まで動きます（`repaired_completes`）。D1 が足す、ほかのスレッドが計算している間も終わると分かるチャンクを手伝う規則は、このモデルに入っていません。その規則は、C++ のモデルで調べました（「進め方」5）。手伝いの深さの上限（16）は、このプログラムでは届かないので、省きました。Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! `--wasm-feature threads` の `DataChannel` の待ちと、待つスレッドがほかのチャンクを手伝う規則。行番号は、HEAD `53d32133` の
`src/runtime/task-wasm-threads.c` のもの。1 つのチャネル（容量 1）だけを使う。 -/

/-- チャンクの操作。 -/
inductive Op
  | send | recv      -- できなければ待つ（`channel_wait`、420 行）
  | call (g : Nat)   -- `Parallel` の呼び出し `g` を始める（`submit`、266 行）。最初のチャンクは自分で実行する
  | join (g : Nat)   -- 呼び出し `g` のチャンクを始め、なくなったら、すべて終わるまで待つ
deriving BEq

/-- 呼び出しごとの、チャンクの並び。メインスレッドが呼び出し 0 を始める。`[]` は、計算だけをするチャンク。 -/
abbrev Program := List (List (List Op))

structure State where
  stacks : List (List (Nat × List Op)) -- スレッドごとの、実行中のチャンク（呼び出しの番号と、残りの操作）。先頭がスタックの一番上
  next : List Nat          -- 呼び出しごとの、次に始めるチャンク。0 は、まだ始まっていない呼び出し
  left : List Nat          -- 呼び出しごとの、終わっていないチャンクの数
  full : Bool := false     -- チャネルに値がある
  asleep : List Bool       -- 眠っているスレッド（`waiting.blocked`）
  help : Bool := false     -- 直した規則だけが使う: 次に待つスレッドに、手伝うよう頼んでいる
  trap : Bool := false     -- デッドロックと判定した（`waiting.verdicts`）
deriving BEq

inductive Rule
  | now        -- 仕事を持たないワーカーがいなければ、いつでも手伝う（`help_one` の 406 行）
  | lastOnly   -- ほかのスレッドがすべて眠っているときだけ手伝う
  | repaired   -- `lastOnly` に加えて、全員が眠って未着手のチャンクが残っていれば、待つスレッドを起こして手伝わせる
deriving BEq

/-- 未着手のチャンクがある、最も古い呼び出し（`claim_oldest`）。 -/
def unstarted (p : Program) (s : State) : Option Nat :=
  (List.range p.length).find? fun g => 0 < s.next[g]! && s.next[g]! < p[g]!.length

/-- 何かが変わったので、全員を起こす（`progress`、78 行）。 -/
def wake (s : State) : State := { s with asleep := s.asleep.map fun _ => false, help := false }

/-- スレッド `i` が 1 つ進む。 -/
def step (r : Rule) (p : Program) (s : State) (i : Nat) : Option State :=
  let put (stack : List (Nat × List Op)) (s : State) := { s with stacks := s.stacks.set i stack }
  let start (g : Nat) (s : State) := { s with
    stacks := s.stacks.set i ((g, p[g]![s.next[g]!]!) :: s.stacks[i]!), next := s.next.set g (s.next[g]! + 1), help := false }
  let sleep := -- `register_blocked`（114 行）: 最後に眠るスレッドが判定する
    let asleep := s.asleep.set i true
    let waiter := s.stacks.any fun | (_, .send :: _) :: _ | (_, .recv :: _) :: _ => true | _ => false
    if !(asleep.all id && waiter) then { s with asleep }
    else if r == .repaired && !s.help && (unstarted p s).isSome then { wake s with help := true }
    else { s with asleep, trap := true }
  let mayHelp := match r with
    | .now => s.stacks.all (!·.isEmpty)
    | _ => s.help || (List.range s.asleep.length).all fun j => j == i || s.asleep[j]!
  if s.trap || s.asleep[i]! then none else
  match s.stacks[i]! with
  | [] => match unstarted p s with | some g => some (start g s) | none => some sleep -- ワーカー（`join_one`）
  | (g, []) :: rest =>                                                              -- チャンクの終わり（`release`）
    if g ≥ p.length then none else
    let s := put rest { s with left := s.left.set g (s.left[g]! - 1) }
    some (if s.left[g]! == 0 then wake s else s)
  | (g, op :: ops) :: rest => match op with
    | .call c => some (wake (put ((c, p[c]![0]!) :: (g, .join c :: ops) :: rest)
        { s with next := s.next.set c 1, left := s.left.set c p[c]!.length }))
    | .join c => some (if s.next[c]! < p[c]!.length then start c s
        else if s.left[c]! == 0 then put ((g, ops) :: rest) s else sleep)
    | _ => some (if s.full == (op == .recv) then wake (put ((g, ops) :: rest) { s with full := !s.full })
        else match unstarted p s with | some c => if mayHelp then start c s else sleep | none => sleep)

/-- メインスレッドが呼び出し 0 を始める直前。ほかの `threads - 1` 個のスレッドは、仕事を持たないワーカー。 -/
def initial (threads : Nat) (p : Program) : State :=
  { stacks := [(p.length, [.call 0])] :: List.replicate (threads - 1) [], next := p.map fun _ => 0, left := p.map fun _ => 0
    asleep := List.replicate threads false }
/-- スレッドが `order` の順に進んだときに、デッドロックと判定されるか。 -/
def trapsIn (r : Rule) (threads : Nat) (p : Program) (order : List Nat) : Option Bool :=
  (order.foldlM (step r p) (initial threads p)).map (·.trap)
/-- どの順序でも、デッドロックと判定されず、呼び出し 0 が終わるまで、どれかのスレッドが進む。`now` は、同じ歩数で現れるすべての状態。 -/
def completes (r : Rule) (p : Program) : Nat → List State → Bool
  | 0, _ => false
  | n + 1, now => now.isEmpty || now.all (fun s => !s.trap && (s.stacks[0]! == [(p.length, [])] ||
        (List.range s.stacks.length).any fun i => (step r p s i).isSome))
      && completes r p n (now.flatMap fun s => (List.range s.stacks.length).filterMap (step r p s)).eraseDups

/-- 受け取るチャンクと送るチャンクの間に、計算だけをする 2 つのチャンクがある。スレッドは 3 つ（メインと 2 つのワーカー）。 -/
def pipeline : Program := [[[.recv], [], [], [.send, .send]]]
/-- 呼び出し 0 の 2 つ目のチャンクが、`Parallel` を呼ぶ。スレッドは 2 つ。 -/
def nested : Program := [[[], [.call 1]], [[.recv], [.send]]]

/-- 今の規則は、互いを待つチャンクが 2 つ、ワーカーも 2 つの `pipeline` を、デッドロックにする。ワーカーが計算のチャンクを始めた後、メイン（0）が
`recv` で待ち、送るチャンクを自分のスタックの上で始める。2 回目の `send` は、その下の `recv` が進まないと終わらない。 -/
theorem now_traps : trapsIn .now 3 pipeline [0, 1, 2, 0, 0, 0, 1, 1, 2, 2] = some true := by decide
/-- `lastOnly` だけでは足りない。今はどの順序でも動く `nested` を、デッドロックにする。最後に眠るメインは、呼び出し 0 の終わりを待っているので
手伝わず、`send` のチャンクが始まらない。 -/
theorem lastOnly_is_not_enough : completes .now nested 40 [initial 2 nested] ∧
    trapsIn .lastOnly 2 nested [0, 0, 1, 1, 1, 0] = some true := by decide +kernel
/-- 直した規則では、どちらのプログラムも、どの順序でも最後まで動く。 -/
theorem repaired_completes : completes .repaired pipeline 40 [initial 3 pipeline] ∧
    completes .repaired nested 40 [initial 2 nested] := by decide +kernel
```
