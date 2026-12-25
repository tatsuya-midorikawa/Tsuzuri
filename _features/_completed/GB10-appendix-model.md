# GB10 付録: 補間のプレースホルダーの途中で抜けるときに残る確保のモデル

1 つの補間リテラルのプレースホルダーを左から右へ評価し、`jump` に来るたびに、そこで抜けたら解放されない確保を記録します。`step` は `src/llvm_display.rs` の `hole_piece` と `number_piece` を写したものです。
今の規則では、512 バイト超のバッファが残ります（`now_leaks`・`now_leaks_each`）。バッファも一時値として登録する規則では、どの並びのどの位置で抜けても、残るものはありません（`repaired`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 1 つの補間リテラルのプレースホルダーを左から右へ評価するコード。行番号は HEAD `53d32133` のもの。 -/

inductive Hole
  | shown -- `{x}`。表示した文字列を確保し、`remember_temporary` で登録する（src/llvm_display.rs:448）
  | short -- `{x:.2}`（`f64`）。512 バイト以下のバッファをスタックに置く（:483-487）
  | long  -- `{x:.2}`（`d128`）。512 バイト超のバッファを `@tz.alloc` で確保する（:489）
  | jump  -- `{({ if c then return 0; n })}`。ここで抜けることがある

structure State where
  heap : List Nat := []  -- 生成されたコードが確保し、まだ解放していないもの。新しい順
  temps : List Nat := [] -- `self.temporaries`。`drop_on_jump` が解放するもの
  next : Nat := 0
  leaks : List (List Nat) := [] -- `jump` ごとの、そこで抜けると解放されないもの

/-- `fixed` は、`long` のバッファも登録する規則。 -/
def step (fixed : Bool) (s : State) : Hole → State
  | .shown => { s with heap := s.next :: s.heap, temps := s.next :: s.temps, next := s.next + 1 }
  | .short => s
  | .long => { s with heap := s.next :: s.heap, temps := if fixed then s.next :: s.temps else s.temps, next := s.next + 1 }
  | .jump => { s with leaks := s.leaks ++ [s.heap.filter (!s.temps.contains ·)] }

def leaks (fixed : Bool) (holes : List Hole) : List (List Nat) := (holes.foldl (step fixed) {}).leaks

/-- `$"{price:.2} x {({ if n % 2 == 1 then return 0; n })}"`。値 0 のバッファが残る。 -/
theorem now_leaks : leaks false [.long, .jump] = [[0]] := by decide
/-- 表示した文字列は残らない。バッファが 2 つあれば、2 つとも残る。 -/
theorem now_leaks_each : leaks false [.long, .shown, .long, .jump] = [[2, 0]] := by decide

/-- 直した規則は、`heap` と `temps` を等しく保つ。 -/
theorem kept (holes : List Hole) (s : State) (same : s.heap = s.temps) (clean : ∀ l ∈ s.leaks, l = []) :
    ∀ l ∈ (holes.foldl (step true) s).leaks, l = [] := by
  induction holes generalizing s with
  | nil => exact clean
  | cons h holes ih =>
    apply ih
    · cases h <;> simp [step, same]
    · cases h with
      | jump =>
        intro l hl
        simp only [step, same, List.mem_append, List.mem_singleton] at hl
        rcases hl with hl | hl
        · exact clean l hl
        · simp [hl]
      | _ => exact clean

/-- 直した規則では、どの並びのどの位置で抜けても、残るものはない。 -/
theorem repaired (holes : List Hole) : ∀ l ∈ leaks true holes, l = [] := kept holes {} rfl (by simp)
```
