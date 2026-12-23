# GD04 付録: メモリで渡す引数のどれを書き込み可能にし、どの末尾呼び出しを保証するかのモデル

GD04 の A と C の判定を、小さい型の言語で定義したものです。今の規則 `now` は、引数が 1 つの関数の組に絞って写しました。`mut` の引数と、自己末尾呼び出しで書き換わる引数は、新しい値を渡す場合と同じ扱いなので省いています。
今の規則では、A の `ping` と `pong` の呼び出しも、C の `work` と `rest` の呼び出しも `musttail` になりません（`lost`）。`reset` の書き方だけを変えると、A の 2 つの呼び出しは保証されます（`controls`）。
直した規則は、GD04 の D2 で「採らない案」にした、毎回写す規則です。書き込む位置（`Written`）を組のすべての関数で共有します。通常の呼び出し元が、組のどの型も入る領域を渡せば、引数が何個の組でも、末尾呼び出しはすべて安全な `musttail` になります（`all_guaranteed`）。自分の知っている型の大きさしか渡さなければ、安全ではありません（`own_size_is_not_enough`）。D2 の既定案の区画も、同じ理由で、入る型のうち最も大きいものに合わせます。区画の割り当てはこのモデルに含みません。
`now` は、3 つの関数が互いに呼び合う 1 引数の組 10,788 個（52,764 回の呼び出し）のすべてで、`tail_reusable_byval_params` と `guaranteed_tail` をそのまま写した元のモデルと同じ判定になります。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 1 つの再帰グループの関数が、メモリで渡す引数（32 バイトを超える `Copy` のレコードなど）を取る。LLVM の型はどれも `ptr` で、
結果は `i64` なので、`docs/language/06-numerics-recursion-abi.md` の「再帰とスタック」の条件では、関数の間の末尾呼び出しはすべて保証される。
行番号は HEAD `53d32133` のもの。 -/

/-- 引数に渡すもの: 新しく作った値、定数、呼び出し元の `k` 番目の引数そのもの。 -/
inductive Arg | new | const | param (k : Nat) deriving DecidableEq

/-- 末尾の位置にある、ほかの関数の呼び出し。 -/
structure Call where
  caller : Nat
  callee : Nat
  args : List Arg

/-- `tys[f]` は関数 `f` の引数の型の並び（型は番号で表す）。 -/
structure Group where
  tys : List (List Nat)
  calls : List Call

def ty (g : Group) (f k : Nat) : Nat := (g.tys.getD f []).getD k 0
def arg (c : Call) (k : Nat) : Arg := c.args.getD k .const

/-! ### 今の規則（引数が 1 つの関数の組に絞ったもの） -/

/-- 関数 `f` の引数を、呼び出し元が次の値を書き込める場所にするか（`tail_reusable_byval_params`）。 -/
def writable (g : Group) (f : Nat) : Bool :=
  let inSet h := ty g h 0 = ty g f 0                                   -- src/llvm_facts.rs:213-227。同じ型を受ける関数の集合
  2 ≤ ((List.range g.tys.length).filter fun h => inSet h).length &&
  !(g.calls.any fun c => arg c 0 ≠ .new && inSet c.callee && !inSet c.caller) && -- :314-316。1 つでもあれば集合を諦める
  g.calls.any fun c => arg c 0 = .new && inSet c.caller && inSet c.callee        -- :384-400

/-- 呼び出し `c` が `musttail` になるか（`guaranteed_tail` の `promoted_safe`。src/llvm/emitter_expr.rs:2082-2118）。 -/
def now (g : Group) (c : Call) : Bool :=
  if writable g c.callee then writable g c.caller && ty g c.caller 0 = ty g c.callee 0
  else match arg c 0 with
    | .new => false                       -- 新しい値は、消えるフレームの中にしかない
    | .const => true
    | .param _ => !writable g c.caller

/-- A の `ping`（0）・`pong`（1）・`reset`（2）。`ty` は `reset` の引数の型、`last` は `reset` が `ping` に渡すもの。 -/
def A (ty : Nat) (last : Arg) : Group :=
  ⟨[[0], [0], [ty]], [⟨0, 1, [.new]⟩, ⟨1, 0, [.new]⟩, ⟨1, 2, [.new]⟩, ⟨2, 0, [last]⟩]⟩
/-- C の `work`（0）と `rest`（1）。 -/
def C : Group := ⟨[[0], [1]], [⟨0, 1, [.new]⟩, ⟨1, 0, [.new]⟩]⟩

theorem lost : (A 1 .const).calls.map (now (A 1 .const)) = [false, false, false, true] -- `ping`・`pong` の保証が消える
    ∧ C.calls.map (now C) = [false, false] := by decide
/-- `reset` が定数の代わりに新しい値を渡すか、`reset` の型を `Acc` にすると、`ping` と `pong` の保証が戻る。 -/
theorem controls : (A 1 .new).calls.map (now (A 1 .new)) = [true, true, false, false]
    ∧ (A 0 .const).calls.map (now (A 0 .const)) = [true, true, true, true] := by decide

/-! ### 直した規則: 書き込む位置を、型で分けずに、組の全部の関数で決める -/

/-- 組のすべての関数で書き込み可能にする引数の位置（最小の集合）。 -/
inductive Written (g : Group) : Nat → Prop
  | new : c ∈ g.calls → arg c k = .new → Written g k
  | param : c ∈ g.calls → arg c k = .param i → Written g i → Written g k

/-- 引数のアドレスが指す場所: 定数、通常の呼び出し元が貸した読み取り専用の値、通常の呼び出し元が作った `n` バイトの領域。 -/
inductive Place | const | lent | slot (n : Nat)

/-- 場所 `p` を持つ関数が、`c` を `musttail` で安全に呼べて、相手の場所が `q` になる。書き込む位置では、届いた領域に次の値が
収まる。ほかの位置では、フレームより長く残り、この呼び出しで上書きされない場所を渡す。 -/
def Safe (g : Group) (size : Nat → Nat) (p q : Nat → Place) (c : Call) : Prop :=
  ∀ k, (Written g k → ∃ n, p k = .slot n ∧ q k = .slot n ∧ size (ty g c.callee k) ≤ n) ∧
    (¬ Written g k → match arg c k with
      | .new => False
      | .const => q k = .const
      | .param i => ¬ Written g i ∧ q k = p i)

/-- 通常の呼び出し元が、書き込む位置に `bytes k` バイトの領域を渡したとき、鎖の途中の関数が持つ場所。 -/
inductive Reach (g : Group) (size bytes : Nat → Nat) : (Nat → Place) → Prop
  | enter : (∀ k, Written g k → p k = .slot (bytes k)) → Reach g size bytes p
  | call : Reach g size bytes p → c ∈ g.calls → Safe g size p q c → Reach g size bytes q

/-- 領域の大きさが、組の関数がその位置で受けるどの型にも足りれば、組の末尾呼び出しはすべて安全な `musttail` になる。 -/
theorem all_guaranteed (enough : ∀ c ∈ g.calls, ∀ k, size (ty g c.callee k) ≤ bytes k)
    (r : Reach g size bytes p) (hc : c ∈ g.calls) : ∃ q, Safe g size p q c := by
  have slots : ∀ k, Written g k → p k = .slot (bytes k) := by
    induction r with
    | enter h => exact h
    | call _ _ s ih => intro k w; obtain ⟨n, a, b, _⟩ := (s k).1 w; rw [ih k w] at a; rw [b, ← a]
  classical
  refine ⟨fun k => if Written g k then p k else match arg c k with | .param i => p i | _ => .const, fun k => ⟨?_, ?_⟩⟩
  · intro w; exact ⟨bytes k, slots k w, by simp [w, slots k w], enough c hc k⟩
  · intro w
    cases e : arg c k with
    | new => exact w (.new hc e)
    | const => simp [w, e]
    | param i => exact ⟨fun wi => w (.param hc e wi), by simp [w, e]⟩

/-- 呼び出し元が自分の知っている型の大きさ（40 バイト）だけを渡すと、大きい型（264 バイト）を受ける関数の呼び出しは安全でない。 -/
theorem own_size_is_not_enough : ¬ ∃ q, Safe C (fun t => if t = 0 then 40 else 264) (fun _ => .slot 40) q ⟨0, 1, [.new]⟩ := by
  rintro ⟨q, s⟩
  obtain ⟨n, a, _, b⟩ := (s 0).1 (.new (c := ⟨0, 1, [.new]⟩) (by simp [C]) rfl)
  cases a; simp [ty, C] at b
```
