# GB04 付録: 関数値の呼び出しを型の鍵で結ぶコールグラフと、`Seq.__state` のステップ関数のモデル

関数を番号で表した小さいプログラムについて、実行で起きる呼び出し（`run`）と、`src/llvm_concurrency.rs` のコールグラフの辺（今の規則 `now` と、直した規則 `fixed`）を並べて定義します。
今の規則では、`Seq.unfold` の列を読む `main` から出る辺が 1 本もなく、実行では届く `start` を見落とします（`now_misses`・`run_reaches`）。状態に `Drop` を持つ列を別の `export` が解放する場合も同じです（`now_misses_drop`）。原因の型の不一致は、要素・環境・状態の型によりません（`keys_differ`）。
生成関数 `@tz.seq.apply.<鍵>` を 1 つの節点として足した `fixed` は、すべてのプログラムで、実行が届くコードへ届きます（`sound`）。列を読む `main` と無関係な関数が tzroutine を起動しても、`main` からそこへは届かないので、不要な待ちは増えません（`fixed_is_local`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 関数値の呼び出しを型の鍵で結ぶコールグラフと、実行で起きる呼び出し。行番号は HEAD `53d32133` のもの。 -/

inductive Ty
  | int | unit | maybe (a : Ty) | seq (a : Ty) | pair (a b : Ty) | fn (a b : Ty)
  deriving DecidableEq

/-- `Seq<a>` の `step` フィールドの型 `unit -> (Seq<a> * Maybe<a>)`（`std/Seq.tz` の 1-4 行）。`Seq.next` が呼ぶ。 -/
def Ty.next (a : Ty) : Ty := .fn .unit (.pair (.seq a) (.maybe a))
/-- `Seq.__state` のステップ関数の型 `(ref env * state) -> Maybe<(state * a)>`（`src/check/builtins.rs:2026`）。 -/
def Ty.step (env state a : Ty) : Ty := .fn (.pair env state) (.maybe (.pair state a))

/-- 関数の本体がする操作。`f` は関数の番号、`drops` は捕捉・環境・状態の型が持つ利用者の `Drop.drop` の番号。 -/
inductive Op
  | call (f : Nat)                                       -- 直接の呼び出し
  | spawn                                                -- `tzroutine { … }`
  | defer (f : Nat) (a : Ty) (drops : List Nat)          -- `Seq.defer f : Seq<a>`
  | state (f : Nat) (env state a : Ty) (drops : List Nat) -- `Seq.__state f env state : Seq<a>`（`Seq.map`・`unfold` など）
  | next (a : Ty)                                        -- `Seq<a>` の `Seq.next`（`for`・`Seq.to_array` も）
  | free (a : Ty)                                        -- `Seq<a>` の drop

structure Fn where
  ty : Ty
  body : List Op
abbrev Prog := List Fn

/-- コード。`apply` は、`Seq.__state` ごとに生成される `@tz.seq.apply.<鍵>`（`src/llvm/emitter_builtins.rs:138`）。 -/
inductive Node
  | fn (i : Nat)
  | apply (f : Nat) (env state a : Ty) (drops : List Nat)
  deriving DecidableEq

inductive Rule | run | now | fixed

/-- 関数値のすべて: コード、型の鍵、drop したときに呼ばれる `Drop.drop`。 -/
def values (r : Rule) (p : Prog) : List (Node × Ty × List Nat) :=
  p.flatMap fun f => f.body.flatMap fun
    | .defer g a ds => [(.fn g, a.next, ds)]
    | .state g e s a ds => (.fn g, .step e s a, []) :: match r with
      | .now => []                                -- src/llvm_concurrency.rs:1361-1365。ステップ関数を自分の型で登録するだけ
      | _ => [(.apply g e s a ds, a.next, ds)]    -- 実行と直した規則: `step` フィールドに入る関数値
    | _ => []

def withKey (r : Rule) (p : Prog) (k : Ty) : List (Node × Ty × List Nat) := (values r p).filter (·.2.1 = k)

/-- `n` のコードから呼ばれるコード。`Seq.next` と drop は、型の鍵が同じ関数値のすべてへ届く
（`src/llvm_concurrency.rs:1371-1378`、`forward_closure` の 1640-1653 と 1676-1694）。 -/
def edges (r : Rule) (p : Prog) : Node → List Node
  | .fn i => (p[i]?.map Fn.body).getD [] |>.flatMap fun
    | .call g => [.fn g]
    | .next a => (withKey r p a.next).map (·.1)
    | .free a => (withKey r p a.next).flatMap fun v => v.2.2.map .fn
    | _ => []
  | .apply g e s a ds => ds.map .fn ++ match r with
    | .run => [.fn g]                                        -- `src/llvm/emitter_builtins.rs:202-204`
    | _ => (withKey r p (.step e s a)).map (·.1)

inductive Path (E : Node → List Node) (a : Node) : Node → Prop
  | here : Path E a a
  | step : Path E a b → c ∈ E b → Path E a c

/-- `main`（0）が `Seq.unfold step 0` を読む。`step`（1）は `start`（2）を呼び、`start` は tzroutine を起動する。 -/
def lost : Prog := [
  ⟨.fn .unit .int, [.state 1 .unit .int .int [], .next .int]⟩,
  ⟨.step .unit .int .int, [.call 2]⟩,
  ⟨.fn .int .int, [.spawn]⟩]

/-- 実行では `main` から `start` へ届くが、今のコールグラフで `main` から出る辺は 1 本もない。 -/
theorem now_misses : edges .now lost (.fn 0) = [] := by decide
theorem run_reaches : Path (edges .run lost) (.fn 0) (.fn 2) :=
  .step (b := .fn 1) (.step (b := .apply 1 .unit .int .int []) (.step .here (by decide)) (by decide)) (by decide)

/-- 別の export（1）が、状態に `Drop.drop`（2）を持つ列を解放する。 -/
def released : Prog := [
  ⟨.fn .int .int, [.state 3 .unit .int .int [2]]⟩, ⟨.fn .int .int, [.free .int]⟩, ⟨.fn .int .unit, [.spawn]⟩,
  ⟨.step .unit .int .int, []⟩]
theorem now_misses_drop : edges .now released (.fn 1) = [] ∧ edges .run released (.fn 1) = [.fn 2] := by decide

/-- 型の鍵が一致しないことは、要素・環境・状態の型によらない。 -/
theorem keys_differ (e s a b : Ty) : Ty.step e s a ≠ b.next := by simp [Ty.step, Ty.next]

/-- `apply` が関数値なら、そのステップ関数も自分の型の鍵で登録されている。 -/
theorem known (h : (.apply g e s a ds, k, ds') ∈ values .fixed p) : (.fn g, .step e s a, []) ∈ values .fixed p := by
  simp only [values, List.mem_flatMap] at h ⊢
  obtain ⟨f, hf, o, ho, h⟩ := h
  refine ⟨f, hf, o, ho, ?_⟩
  cases o <;> simp_all

/-- 直した規則は、すべてのプログラムで、実行が届くコードへ届く。 -/
theorem sound (p : Prog) (i : Nat) (h : Path (edges .run p) (.fn i) n) : Path (edges .fixed p) (.fn i) n := by
  suffices Path (edges .fixed p) (.fn i) n ∧
      ∀ g e s a ds, n = .apply g e s a ds → (.fn g, .step e s a, []) ∈ values .fixed p from this.1
  induction h with
  | here => exact ⟨.here, by simp⟩
  | @step b c _ hc ih =>
    obtain ⟨path, hb⟩ := ih
    cases b with
    | fn j =>
      refine ⟨.step path hc, ?_⟩
      rintro g e s a ds rfl
      simp only [edges, List.mem_flatMap] at hc
      obtain ⟨o, _, hc⟩ := hc
      cases o <;> simp [withKey] at hc
      obtain ⟨_, h⟩ := hc
      exact known h
    | apply g e s a ds =>
      have h := hb g e s a ds rfl
      refine ⟨.step path ?_, ?_⟩
      · simp only [edges, List.mem_append, List.mem_singleton] at hc ⊢
        refine hc.imp id fun hc => ?_
        subst hc
        simp only [withKey, List.mem_map, List.mem_filter]
        exact ⟨_, ⟨h, by simp⟩, rfl⟩
      · rintro g' e' s' a' ds' rfl
        simp [edges] at hc

/-- 列を読む `main`（0）と無関係な関数（2）が tzroutine を起動しても、直した規則は `main` から 2 へ届かない。 -/
def doubled : Prog := [
  ⟨.fn .unit .int, [.state 1 .unit .int .int [], .next .int]⟩, ⟨.step .unit .int .int, []⟩, ⟨.fn .int .int, [.spawn]⟩]
theorem fixed_is_local : edges .fixed doubled (.fn 0) = [.apply 1 .unit .int .int []] ∧
    edges .fixed doubled (.apply 1 .unit .int .int []) = [.fn 1] ∧ edges .fixed doubled (.fn 1) = [] := by decide
```
