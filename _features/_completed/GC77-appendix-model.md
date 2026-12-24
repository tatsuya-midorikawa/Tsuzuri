# GC77 付録: 関数値の複製と `Seq.__state` のボックスのモデル

値と、`@tz.closure.clone` による複製、値を破棄したときに破棄される中身のモデルです。列を捕捉した関数値は、今の規則では 1 回だけなら呼び出せますが、2 回目の呼び出しのための複製が null を呼び出します（`now_calls_null`）。
ディスクリプタに `clone` を足すだけの規則では、`Drop` 型の状態が 2 回破棄されます（`clone_alone_drops_twice`）。実際のコンパイラは、このような複製を出力する前に、`clone_value` の検査（src/llvm/emitter_expr.rs:4593）でパニックします。GC79 の `Capture` の検査もあれば、捕捉できる値の複製は必ず成功し、何回呼び出しても 2 回破棄される値はありません（`copies`、`repaired`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 関数値の複製と、`Seq.__state` のボックス。行番号は HEAD `53d32133` のもの。 -/

inductive Value
  | word                                  -- 複製も解放も要らない値（`i64`、共有参照など）
  | owner (id : Nat)                      -- 1 回だけ破棄する値（`Drop` 型など）
  | pair (a b : Value)                    -- 環境に並ぶ値
  | fn (clone drop : Bool) (env : Value)  -- 環境を持つ関数値。`clone`・`drop` は、ディスクリプタの欄が null でないか
  deriving DecidableEq

/-- `@tz.closure.clone`（src/runtime/closure.ll:1-20）と、環境を複製する関数（src/llvm.rs:6801-6825）。
`none` は null の `clone` の呼び出し。 -/
def Value.copy : Value → Option Value
  | .word => some .word
  | .owner id => some (.owner id)
  | .pair a b => do return .pair (← a.copy) (← b.copy)
  | .fn clone drop env =>
    if drop = false then some (.fn clone drop env)  -- 即値の捕捉。closure.ll:9-11
    else if clone then return .fn clone drop (← env.copy)
    else none                                       -- closure.ll:16-17

/-- 値を破棄すると破棄される `owner`。 -/
def Value.drops : Value → List Nat
  | .word => []
  | .owner id => [id]
  | .pair a b => a.drops ++ b.drops
  | .fn _ _ env => env.drops

/-- 関数値を `n + 1` 回呼び出したときに破棄される `owner`。最後の呼び出しだけが環境をムーブする
（docs/language/01-overview-and-declarations.md の「匿名関数と捕捉」）。 -/
def calls (f : Value) : Nat → Option (List Nat)
  | 0 => some f.drops
  | n + 1 => do return (← f.copy).drops ++ (← calls f n)

/-- `Type::can_capture`（src/check.rs:1280-1346）。関数型の中は見ない（1344 行の `_ => true`）。 -/
def Value.capture : Value → Bool
  | .word => true
  | .owner _ => false
  | .pair a b => a.capture && b.capture
  | .fn .. => true

/-- `Seq.__state` のボックスの作り方 -/
structure Rule where
  clone : Bool  -- ディスクリプタに `clone` があるか
  check : Bool  -- `env` と `state` に `Capture` を求めるか

def now : Rule := ⟨false, false⟩        -- src/llvm/emitter_builtins.rs:288 と src/check/builtins.rs:2044
def cloneOnly : Rule := ⟨true, false⟩
def fixed : Rule := ⟨true, true⟩

/-- 検査を通ったプログラムが作る値 -/
inductive Made (r : Rule) : Value → Prop
  | word : Made r .word
  | owner (id : Nat) : Made r (.owner id)
  | pair : Made r a → Made r b → Made r (.pair a b)
  | closure : Made r env → env.capture → Made r (.fn true true env)                -- src/llvm.rs:6724-6746
  | box : Made r env → (r.check → env.capture) → Made r (.fn r.clone true env)     -- `{ step, env, state }`

/-- `let items = Seq.unfold f 0` と、`items` を捕捉した関数値。 -/
def count (r : Rule) : Value := .fn true true (.fn r.clone true .word)
theorem count_made : Made r (count r) := .closure (.box .word fun _ => rfl) rfl

/-- 1 回の呼び出しは動くが、2 回目の呼び出しのための複製は null を呼び出す。複製だけでも同じ。 -/
theorem now_calls_null : calls (count now) 0 = some [] ∧ calls (count now) 1 = none ∧ (count now).copy = none := by decide

/-- `clone` を足すだけでは、`Drop` 型の状態が 2 回破棄される。 -/
def token : Value := .fn true true (.fn true true (.owner 7))
theorem clone_alone_drops_twice : Made cloneOnly token ∧ calls token 1 = some [7, 7] :=
  ⟨.closure (.box (.owner 7) nofun) rfl, by decide⟩

/-- `clone` と検査の両方があれば、捕捉できる値の複製は必ず成功し、2 回破棄される値もない。 -/
theorem copies (h : Made fixed v) : v.capture → v.copy = some v ∧ v.drops = [] := by
  induction h <;> simp_all [Value.capture, Value.copy, Value.drops, fixed]

theorem repaired (h : Made fixed (.fn c d env)) (n : Nat) : calls (.fn c d env) n = some [] := by
  have ⟨copy, drops⟩ := copies h rfl
  induction n <;> simp_all [calls]
```
