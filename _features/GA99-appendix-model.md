# GA99 付録: 待っている引数を、関数の結果の置き場に作る呼び出しのモデル

末尾の呼び出しの引数を順に評価し、途中の `return` で抜ける実行を、仕様（`spec`）と、`argument_in_place` が出力するコード（`run`）で並べて定義します。
今の規則 `now` は、GA99 の `load` で、返す値を解放し、待っていた引数を解放しません（`now_wrong`）。後の引数に `return` があれば自分のスロットに作る規則 `fixed` では、引数の数と `return` の位置によらず、返す値も解放の順も仕様と同じになります（`repaired`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 末尾の呼び出し `callee a₀ a₁ …` の引数を順に評価し、途中の `return` で抜ける実行。行番号は HEAD `53d32133` のもの。
所有権のある値を、番号で区別する。 -/

inductive Arg
  | value (v : Nat)       -- 値 `v` を作る
  | orReturn (v r : Nat)  -- `match … with | Some n -> v | None -> return r`。`v` になるか、`r` を返して関数を抜ける

def Arg.canReturn : Arg → Bool
  | .value _ => false
  | .orReturn .. => true

inductive Outcome
  | called (arguments : List Nat)                              -- 呼び出し先へ渡した値
  | returned (result : Nat) (alive : Bool) (dropped : List Nat) -- 返した値、解放されずに届くか、解放した値の順
  deriving DecidableEq

/-- 仕様（`docs/language/05-control-and-expressions.md` の「早期リターン（`return`）」）:
「`<expr>` を先行評価したのち、評価途中の未解放一時値を生成の逆順に解放し、（中略）戻り値として移動返却される
所有値自身は解放されません。」 `waiting` は、評価を終えて呼び出しを待つ引数で、新しいものが先頭。
`taken` は、それぞれの `orReturn` が抜けるか。 -/
def spec : List Arg → (taken : List Bool) → (waiting : List Nat) → Outcome
  | [], _, waiting => .called waiting.reverse
  | .value v :: rest, taken, waiting => spec rest taken (v :: waiting)
  | .orReturn v r :: rest, taken, waiting =>
    if taken.headD false then .returned r true waiting else spec rest taken.tail (v :: waiting)

inductive Rule | now | fixed

/-- 引数を、関数の結果の置き場（`%tz.sret`・`%tz.outN`）に直接作るか。`gives` は、呼び出し先が同じ置き場で返す引数か（PR64）。 -/
def inResult : Rule → (gives : Bool) → (later : List Arg) → Bool
  | .now, gives, _ => gives                              -- src/llvm_inplace.rs:442 の `free`
  | .fixed, gives, later => gives && !later.any (·.canReturn) -- `lent_slot`（405 行）と同じ条件を足す

/-- `src/llvm_inplace.rs` の `argument_in_place` が出力するコード。`waiting` の `none` は結果の置き場にある引数、
`some v` は自分のスロットにある引数。`result` は結果の置き場の中身。 -/
def run (rule : Rule) (index : Nat) : List Arg → Nat → List Bool → List (Option Nat) → Nat → Outcome
  | [], _, _, waiting, result => .called (waiting.reverse.map (·.getD result))
  | a :: rest, i, taken, waiting, result =>
    let go (v : Nat) (taken : List Bool) :=
      if inResult rule (i == index) rest then run rule index rest (i + 1) taken (none :: waiting) v
      else run rule index rest (i + 1) taken (some v :: waiting) result
    match a with
    | .value v => go v taken
    | .orReturn v r =>
      if taken.headD false then
        -- src/llvm/emitter_expr.rs:3277-3290: 先に `r` を結果の置き場へ書き、その後で、待っている引数を置き場ごとに解放する
        .returned r (!waiting.contains none) (waiting.map (·.getD r))
      else go v taken.tail

/-- `named "user" |> with_size (match size with | Some n -> n | None -> return (named "fallback"))`。
値 1 が `named "user"`、値 9 が `named "fallback"`。`with_size` は 1 つ目の値を同じ置き場で返す。 -/
def load : List Arg := [.value 1, .orReturn 2 9]

/-- 返す値 9 が解放され、待っていた値 1 はだれにも解放されない。仕様は、1 を解放して 9 を返す。 -/
theorem now_wrong :
    run .now 0 load 0 [true] [] 0 = .returned 9 false [9] ∧ spec load [true] [] = .returned 9 true [1] ∧
    run .now 0 load 0 [false] [] 0 = spec load [false] [] := by decide

/-- 直した規則は、引数の数、`return` の位置、抜けるかどうかによらず、仕様と同じ値を返し、同じ順に解放する。 -/
theorem repaired_from (index : Nat) (args : List Arg) : ∀ i taken waiting result,
    (none ∈ waiting → index < i ∧ args.any (·.canReturn) = false) →
    run .fixed index args i taken waiting result = spec args taken (waiting.map (·.getD result)) := by
  induction args with
  | nil => intro i taken waiting result _; simp [run, spec, List.map_reverse]
  | cons a rest ih =>
    intro i taken waiting result h
    have keep : ∀ (v r : Nat), none ∉ waiting → waiting.map (·.getD v) = waiting.map (·.getD r) := by
      intro v r hn
      apply List.map_congr_left
      intro x hx
      cases x with
      | none => exact absurd hx hn
      | some _ => rfl
    have go : ∀ v taken,
        (if inResult .fixed (i == index) rest then run .fixed index rest (i + 1) taken (none :: waiting) v
          else run .fixed index rest (i + 1) taken (some v :: waiting) result) =
        spec rest taken (v :: waiting.map (·.getD result)) := by
      intro v taken
      split
      · rename_i hp
        simp only [inResult, Bool.and_eq_true, beq_iff_eq, Bool.not_eq_true'] at hp
        have hn : none ∉ waiting := fun hm => by have := (h hm).1; omega
        rw [ih _ _ _ _ (fun _ => ⟨by omega, hp.2⟩), List.map_cons, keep v result hn]; rfl
      · rw [ih _ _ _ _ (fun hm => ?_), List.map_cons]; · rfl
        have hm : none ∈ waiting := by simpa using hm
        have := h hm
        simp only [List.any_cons, Bool.or_eq_false_iff] at this
        exact ⟨by omega, this.2.2⟩
    cases a with
    | value v => simpa only [run, spec] using go v taken
    | orReturn v r =>
      simp only [run, spec]
      split
      · have hn : none ∉ waiting := fun hm => by simpa [Arg.canReturn] using (h hm).2
        simp [hn, keep r result hn]
      · exact go v taken.tail

theorem repaired (index : Nat) (args : List Arg) (taken : List Bool) : run .fixed index args 0 taken [] 0 = spec args taken [] :=
  repaired_from index args 0 taken [] 0 (by simp)
```
