# GB32 付録: 引数の型から、参照を保存できる場所を探す規則のモデル

参照の引数 `p` を、関数がもう 1 つの引数の中に保存できるか（`Keeps`）と、`src/llvm_facts.rs` の `parameter_facts` がそれを型から見つけるか（`captures`）を並べて定義します。
今の規則 `now` は、排他スライス `ref mut [ref i64..]` で保存を見落とし（`now_misses_slice`）、`nocapture` を付けます。引数の型に `without_views` を掛ける規則 `root` は、この形を直しますが、レコードの欄にあるスライスを見落とします（`root_misses_row`）。
要素の型もたどる規則 `fixed` は、すべての型で保存を見つけます（`fixed_sound`）。要素が参照も関数値も持てないスライスでは、今と同じ答えになります（`unchanged`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 参照の仮引数 `p` と、型 `s` のもう 1 つの仮引数を持つ関数。行番号は HEAD `53d32133` のもの。 -/

inductive Ty
  | int                      -- 参照を持てない値
  | fn                       -- 関数値。環境に参照を持てる
  | ref (excl : Bool) (t : Ty) -- `ref mut T`（`true`）と `ref T`
  | array (t : Ty)           -- `[T]`
  | view (t : Ty)            -- `[T..]`（`Type::ArrayView`）。`ref mut` の参照先
  | record (a b : Ty)        -- レコードの 2 つの欄。`Maybe` の値も同じ

/-! ### 意味（`docs/language/05-control-and-expressions.md` の排他スライスの節）
「借用を持つ値（借用を捕捉した関数、参照）を書き込むと、（中略）元の配列の所有者がその借用を持ちます」 -/

/-- 型 `t` の値の中（要素と欄を含む）に、型 `u` の場所がある。 -/
inductive Has : Ty → Ty → Prop
  | self : Has t t
  | array : Has t u → Has (.array t) u
  | view : Has t u → Has (.view t) u
  | left : Has a u → Has (.record a b) u
  | right : Has b u → Has (.record a b) u

/-- 型 `s` の引数から、参照をたどって、型 `u` の場所に届く。 -/
inductive Reach (s : Ty) : Ty → Prop
  | arg : Has s u → Reach s u
  | deref : Reach s (.ref m t) → Has t u → Reach s u

/-- 参照を持てる場所の型。 -/
def Slot : Ty → Prop | .ref _ _ | .fn => True | _ => False

/-- 関数は、呼び出しが終わった後も残る場所に `p` を保存できる。`ref mut` の参照先に参照を持てる場所があるか、
呼び出し元が選んだ関数値を呼べる。このとき `p` の `nocapture`（LLVM の `captures(none)`: 呼び出しより長く残る
ポインタの写しを作らない）は偽になる。 -/
def Keeps (s : Ty) : Prop := Reach s .fn ∨ ∃ t u, Reach s (.ref true t) ∧ Has t u ∧ Slot u

/-! ### `src/llvm_facts.rs` の `parameter_facts`（601〜611 行） -/

/-- `now`: 今の規則。`root`: 引数の型に `without_views` を掛けてから調べる規則。`fixed`: 直した規則。 -/
inductive Rule | now | root | fixed deriving DecidableEq

/-- `Type::carries_loans`（src/check.rs:1087-1110）。`ArrayView` は `_ => false` に入る。 -/
def carries : Ty → Bool
  | .ref _ _ | .fn => true
  | .array t => carries t
  | .record a b => carries a || carries b
  | .view _ | .int => false

/-- `TypeContext::reaches` の走査（子は src/type_arena.rs:466-475。`ArrayView` は子がない）と、
`parameter_facts` の述語（src/llvm_facts.rs:605-608）。真なら `nocapture` を付けない。 -/
def finds (r : Rule) : Ty → Bool
  | .fn => true                                         -- `hidden`
  | .ref excl t => (excl && carries t) || finds r t
  | .view t => r = .fixed && (carries t || finds r t)   -- 直した規則だけが要素を調べる
  | .array t => finds r t
  | .record a b => finds r a || finds r b
  | .int => false

/-- `without_views`（src/ownership.rs:2756-2770）。レコードと union の中は変えない。 -/
def withoutViews : Ty → Ty
  | .view t | .array t => .array (withoutViews t)
  | .ref m t => .ref m (withoutViews t)
  | t => t

def captures : Rule → Ty → Bool
  | .root, s => finds .now (withoutViews s)
  | r, s => finds r s

/-- `keep :: ref i64 -> ref mut [ref i64..] -> unit` の 2 つ目の引数。 -/
def slice : Ty := .ref true (.view (.ref false .int))
/-- `record Row {r} { places: ref mut {r} [(i64 -> i64)..], first: i64 }`。 -/
def row : Ty := .record (.ref true (.view .fn)) .int

/-- 今の規則は、`p` を保存できる関数に `nocapture` を付ける。 -/
theorem now_misses_slice : Keeps slice ∧ captures .now slice = false :=
  ⟨.inr ⟨_, _, .arg .self, .view .self, trivial⟩, rfl⟩
/-- 配列全体の `ref mut [ref i64]` では、今も付けない。 -/
theorem now_sees_array : captures .now (.ref true (.array (.ref false .int))) = true := rfl
/-- 引数の型だけを `without_views` で直すと、レコードの欄のスライスを見落とす。 -/
theorem root_misses_row :
    captures .root slice = true ∧ Keeps row ∧ captures .root row = false :=
  ⟨rfl, .inl (.deref (.arg (.left .self)) (.view .self)), rfl⟩

/-! ### 直した規則は、すべての型で正しい -/

theorem finds_has (h : Has t u) (f : finds .fixed u = true) : finds .fixed t = true := by
  induction h <;> simp_all [finds]

theorem finds_reach (h : Reach s u) (f : finds .fixed u = true) : finds .fixed s = true := by
  induction h with
  | arg h => exact finds_has h f
  | deref _ h ih => exact ih (by simp [finds, finds_has h f])

theorem slot_found (h : Has t u) (s : Slot u) : (carries t || finds .fixed t) = true := by
  induction h with
  | self => cases ‹Ty› <;> simp_all [Slot, carries]
  | _ => simp_all [carries, finds] <;> grind

theorem fixed_sound (s : Ty) (k : Keeps s) : captures .fixed s = true := by
  rcases k with h | ⟨t, u, h, hu, su⟩
  · exact finds_reach h rfl
  · exact finds_reach h (by simpa [finds] using slot_found hu su)

/-- 要素が参照も関数値も持てないスライス（`[i64..]` など）だけなら、直した規則も今と同じ答えになる。 -/
def plainViews : Ty → Bool
  | .view t => !carries t && !finds .fixed t
  | .ref _ t | .array t => plainViews t
  | .record a b => plainViews a && plainViews b
  | _ => true

theorem unchanged (s : Ty) (h : plainViews s = true) : captures .fixed s = captures .now s := by
  show finds .fixed s = finds .now s
  induction s <;> simp_all [plainViews, finds]
```
