# GC60 付録: 再帰共用体のセルを再利用する条件のモデル

`match` の対象の格納場所 1 つに触れる命令の列と、その命令からコンパイラが知ること（空のセルがあるか、一番内側の所有者は対象か）、実際の実行を並べて定義したモデルです。
今の規則 `now` は、A の `sign` で新しいノードを null の指す場所へ書き、B の `describe` で変数の値を上書きします（`now_is_wrong`）。「進め方」の 1（`point`）と 2（`owner`）は、どちらも必要です（`both_are_needed`）。両方を直すと、2 つのプログラムは最後まで正しく実行されます（`both_run`）。
両方を直した規則 `fixed` では、どの命令の列でも、このような書き込みは起きません（`repaired`）。使い終わったセルの再利用は残ります（`still_reused`）。
対象のケースは、所有する部分のないもの（`Num 5` など）だけです。ペイロードを持つケースの葉の数え方は省いています。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! `match` の対象の値が 1 つと、その格納場所 `%slot` が 1 つ。値は、所有する部分のないケース（`Num 5` など）。
関数の中の 1 本の経路を、`%slot` に触れる命令の列で表す。行番号は HEAD `53d32133` のもの。 -/

inductive Op
  | fill    -- 対象の値を `%slot` に書く
  | test    -- 対象のタグを調べ、値のケースの側へ進む（次の腕のテストを含む）
  | join    -- 状態の違う経路と合流する
  | take    -- 変数が値を取り出す。`load ptr, ptr %slot` と、`%slot` への null の書き込み
  | point   -- `store ptr %slot, ptr %p`。束縛のスロット `%p` にアドレスを書く（src/llvm_control.rs:1664）
  | through -- `%q = load ptr, ptr %p` の後、`%q` を通して値を取り出し、null を書く（src/llvm_control.rs:1684, 1821）
  | hand    -- `%slot` がそのまま変数のスロットになる。命令は出力されない（src/llvm_forward.rs:941-989）
  | make    -- 同じ型の新しいノードを作る
  | read    -- 変数を読む
  deriving DecidableEq

/-! ### コンパイラが知っていること（`src/llvm_recursive.rs`） -/

/-- `SlotState`。`shell` は `EmptyShell { guaranteed_nonnull: true }`: 「セルがあり、もう誰も使わない」。 -/
inductive State | unknown | shell | null deriving DecidableEq

structure Know where
  state : State := .unknown
  mine : Bool := true     -- `%slot` の一番内側の所有者が、使用回数を確かめた `match` の対象か
  deriving DecidableEq

/-- 2 つの直し方。`point` は、アドレスがメモリに書かれた格納場所の状態を忘れること。
`owner` は、一番内側の所有者が対象の格納場所だけを候補にすること。 -/
structure Rule where
  point : Bool
  owner : Bool

def now : Rule := ⟨false, false⟩
def fixed : Rule := ⟨true, true⟩

/-- `try_reuse_recursive_cell`（2094 行）が、`%slot` のセルを新しいノードに使うか。 -/
def reuses (r : Rule) (k : Know) : Bool := k.state = .shell && (k.mine || !r.owner)

def learn (r : Rule) (k : Know) : Op → Know
  | .fill => {}
  | .test => if k.state = .unknown then { k with state := .shell } else k -- `refine_case_state`（2725 行）
  | .join => { k with state := .unknown }                                 -- `meet_slot_state`（2688 行）
  | .take => { k with state := .null }                                    -- `%slot` への null の書き込み（2976-3006 行）
  | .point => if r.point then { k with state := .unknown } else k         -- 3034-3046 行。今は何も記録しない
  | .through => k                                                         -- 2793-2797 行。`%q` が指す場所を知らない
  | .hand => { k with mine := false }
  | .make => if reuses r k then { k with state := .null } else k
  | .read => k

/-! ### 実行 -/

inductive Fault
  | throughNull -- 新しいノードを null の指す場所へ書く
  | overwritten -- 変数が、新しいノードに上書きされたセルを読む
  deriving DecidableEq

structure Machine where
  cell : Bool := false    -- `%slot` にセルがある（null でない）
  held : Bool := false    -- `%slot` は変数のもの
  pointed : Bool := false -- `%p` に `%slot` のアドレスがある
  lost : Bool := false    -- 変数の値のセルが、新しいノードになった
  fault : Option Fault := none
  deriving DecidableEq

/-- 1 つの命令を実行する。`none` は起きない経路（所有権の検査が、ムーブした値の使用を拒否する）。
`point` の後のテストは、`when` が偽で次の腕へ進んだときだけなので、`%p` はもう使われない。 -/
def step (r : Rule) (k : Know) (m : Machine) : Op → Option Machine
  | .fill => some { cell := true, fault := m.fault }
  | .test => if m.cell then some { m with pointed := false } else none
  | .join => some m
  | .take => if m.cell && !m.held then some { m with cell := false } else none
  | .point => if m.cell && !m.held then some { m with pointed := true } else none
  | .through => if m.pointed && m.cell && !m.held then some { m with cell := false } else none
  | .hand => if m.cell && !m.held && !m.pointed then some { m with held := true } else none
  | .make =>
    if !reuses r k then some m
    else if !m.cell then some { m with fault := some .throughNull }
    else some { m with cell := false, lost := m.held }
  | .read => some (if m.lost then { m with fault := some .overwritten } else m)

/-- 命令の列の実行。新しいノードの作り方は、その時点でコンパイラが知っていることで決まる。 -/
def run (r : Rule) : Know → Machine → List Op → Option (Option Fault)
  | _, m, [] => some m.fault
  | k, m, op :: ops => (step r k m op).bind fun m => run r (learn r k op) m ops

def start (r : Rule) (ops : List Op) : Option (Option Fault) := run r {} {} ops

/-! ### 反例 -/

/-- `sign`: `match e with | Num 1 | Num 5 as small -> Neg small`。 -/
def sign : List Op := [.fill, .test, .point, .through, .make]
/-- `describe`: `match find n with | (Road _, _) as found -> let detour = Road 9; …found…`。 -/
def describe : List Op := [.fill, .test, .hand, .make, .read]

theorem now_is_wrong : start now sign = some (some .throughNull) ∧ start now describe = some (some .overwritten) := by decide
/-- 片方だけを直しても、もう片方の誤りが残る。 -/
theorem both_are_needed :
    start ⟨false, true⟩ sign = some (some .throughNull) ∧ start ⟨true, false⟩ describe = some (some .overwritten) := by decide
/-- 両方を直すと、2 つのプログラムは最後まで正しく実行される。 -/
theorem both_run : start fixed sign = some none ∧ start fixed describe = some none := by decide

/-! ### 直した規則は、どの経路でも正しい -/

/-- コンパイラが知っていることは、実行と合っている。 -/
def Good (k : Know) (m : Machine) : Prop :=
  m.fault = none ∧ m.lost = false ∧ k.mine = !m.held ∧ (k.state = .shell → m.cell = true ∧ m.pointed = false)

theorem step_good {k : Know} {m m' : Machine} (op : Op) (h : Good k m) (hs : step fixed k m op = some m') :
    Good (learn fixed k op) m' := by
  obtain ⟨state, mine⟩ := k
  obtain ⟨cell, held, pointed, lost, fault⟩ := m
  obtain ⟨rfl, rfl, rfl, h⟩ := h
  cases op <;> cases state <;> cases cell <;> cases held <;> cases pointed <;>
    simp_all [step, learn, reuses, fixed, Good] <;> subst hs <;> simp

theorem run_good (ops : List Op) : ∀ k m, Good k m → ∀ f, run fixed k m ops = some f → f = none := by
  induction ops with
  | nil => intro k m h f hf; simp [run] at hf; exact hf ▸ h.1
  | cons op ops ih =>
    intro k m h f hf
    simp only [run, Option.bind_eq_some_iff] at hf
    obtain ⟨m', hs, hf⟩ := hf
    exact ih _ m' (step_good op h hs) f hf

theorem repaired (ops : List Op) (f : Option Fault) (h : start fixed ops = some f) : f = none :=
  run_good ops {} {} ⟨rfl, rfl, rfl, by simp⟩ f h

/-! ### 直した規則でも、使い終わったセルは再利用される -/

/-- 状態と所有者を、命令の列の後まで計算する。 -/
def after (r : Rule) (ops : List Op) : Know := ops.foldl (learn r) {}

/-- `| Num n -> Num (n + 1)` と、`| Num 1 | Num 5 as small when … -> …` のガードが偽だった後の `| Num n -> Num (n + 1)`。 -/
theorem still_reused : reuses fixed (after fixed [.fill, .test]) = true ∧
    reuses fixed (after fixed [.fill, .test, .point, .test]) = true := by decide
```
