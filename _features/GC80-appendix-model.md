# GC80 付録: 境界の追跡表とブロックの持ち主のモデル

境界 1 つの追跡表（`src/runtime/trap.c` の `struct tz_boundary`）と、番地ごとの本当の持ち主を並べたモデルです。`Rule.now` は今の規則、`Rule.fixed` は「進め方」1 と 2 の規則です。トラップは表のすべての番地を解放するので、表が「境界の呼び出しが持つ、生きているブロック」と一致していれば安全です。`now_double` は B の二重解放、`now_foreign` は A の `note` が解放される反例で、`repaired` は、直した規則ではどの操作の列の後でも表が一致することの証明です。スレッドの同時実行は写していません（表の操作は `owner->lock` の中で 1 つずつ行われます）。

```lean
/-! 境界 1 つの追跡の表と、番地ごとの持ち主。行番号は HEAD `53d32133` のもの。 -/

/-- 生きているブロックの持ち主（表には現れない。仕様から決まる）。 -/
inductive Owner
  | call   -- 境界の呼び出し。トラップで解放される
  | other  -- ホスト、通常の object の関数、別のスレッドで走る関数。自分で 1 回解放する
  deriving DecidableEq

structure State where
  live : Nat → Option Owner := fun _ => none
  table : List Nat := []       -- `struct tz_boundary` の `blocks`

inductive Op
  | alloc (a : Nat)    -- 境界の中の `tsuzuri_alloc` と `@tz.alloc`
  | malloc (a : Nat)   -- ホスト自身の `malloc`
  | free (a : Nat)     -- 境界のスレッドでの `tsuzuri_free` と `@tz.free`
  | elsewhere (a : Nat) -- 別のスレッドでの `tsuzuri_free`
  | take (a : Nat)     -- 通常の object の関数か、別のスレッドで走る関数が受け取る（`read_host_result`）
  | drop (a : Nat)     -- 受け取った関数が解放する（libc の `free`）

inductive Rule | now | fixed

def put (f : Nat → Option Owner) (a : Nat) (v : Option Owner) : Nat → Option Owner := fun x => if x = a then v else f x

/-- 正しいプログラムだけを動かす: 死んだ番地を確保し、持ち主だけが 1 回解放する。 -/
def step (r : Rule) (s : State) : Op → Option State
  | .alloc a => if s.live a = none then some ⟨put s.live a (some .call), a :: s.table⟩ else none  -- trap.c:338-352
  | .malloc a => if s.live a = none then some ⟨put s.live a (some .other), s.table⟩ else none
  | .free a => if s.live a = some .call then some ⟨put s.live a none, s.table.erase a⟩ else none  -- trap.c:367-371
  | .elsewhere a =>
    if s.live a = some .call then
      some ⟨put s.live a none, match r with | .now => s.table | .fixed => s.table.erase a⟩        -- trap.c:369 の `if (tz_frame)`
    else none
  | .take a =>
    if s.live a = some .call then
      some ⟨put s.live a (some .other), match r with | .now => s.table | .fixed => s.table.erase a⟩ -- llvm_imports.rs:1578
    else none
  | .drop a => if s.live a = some .other then some ⟨put s.live a none, s.table⟩ else none          -- heap-native.ll:18-27

def run (r : Rule) : List Op → State → Option State
  | [], s => some s
  | op :: ops, s => (step r s op).bind (run r ops)

/-! ### 今の規則の反例。トラップは、表のすべての番地を解放する（trap.c:167-182） -/

/-- 別のスレッドが解放したブロックが表に残り、トラップがもう一度解放する。 -/
theorem now_double : (run .now [.alloc 0, .elsewhere 0] {}).any (fun s => s.table = [0] ∧ s.live 0 = none) := by decide

/-- 通常の object が解放した番地をホストの `malloc` が使い、トラップがホストのブロックを解放する（`note`）。 -/
theorem now_foreign :
    (run .now [.alloc 0, .take 0, .drop 0, .malloc 0] {}).any (fun s => s.table = [0] ∧ s.live 0 = some .other) := by decide

/-! ### 直した規則 -/

/-- トラップが解放する番地は、境界の呼び出しが持つブロックと同じで、重複もない。 -/
def Exact (s : State) : Prop := s.table.Nodup ∧ ∀ a, a ∈ s.table ↔ s.live a = some .call

theorem step_exact (h : Exact s) (e : step .fixed s op = some t) : Exact t := by
  obtain ⟨hn, hm⟩ := h
  cases op <;> simp only [step] at e <;> split at e <;> simp at e <;> subst e <;>
    refine ⟨?_, fun x => ?_⟩ <;> grind [put, List.Nodup.erase, List.Nodup.mem_erase_iff]

/-- 正しいプログラムのどの時点でトラップしても、二重解放も、他人のブロックの解放も、解放の漏れもない。 -/
theorem repaired (ops : List Op) (e : run .fixed ops {} = some t) : Exact t := by
  have : ∀ ops s, Exact s → run .fixed ops s = some t → Exact t := by
    intro ops
    induction ops with
    | nil => intro s h e; simp [run] at e; exact e ▸ h
    | cons op ops ih =>
      intro s h e
      simp only [run, Option.bind_eq_some_iff] at e
      obtain ⟨u, hu, e⟩ := e
      exact ih u (step_exact h hu) e
  exact this ops {} ⟨by simp, by simp⟩ e
```
