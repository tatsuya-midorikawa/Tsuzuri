# GC18 付録: 関数の取り込みで構造体が置き換わるときの、呼び出しと呼ばれる関数の型のモデル

LLVM の型と、ThinLTO が関数をほかの unit へ取り込むときの型の置き換え（`move`）、wasm32 の呼び出しの置き換え（`stub`）、インライン展開の条件（`inlinable`）を定義します。
今の名前では、`Size` か、同じ形のタプルを先に使う unit で、`[Point; 2]` を渡す呼び出しが `unreachable` になり（`now_traps`・`now_traps_back`）、`Point` を渡す呼び出しは展開されません（`now_not_inlined`）。`Point` を先に使う unit では、どちらも起きません（`order_matters`）。モデルの判定は、GC18 の「同じ原因のほかの形」を実行した結果と一致します（`model_agrees`）。
本体が同じ構造体に 1 つの名前を付ける規則 `rename` では、どんな名前の付け方でも、タプルを先に使う unit のトラップが残ります（`rename_not_enough`）。名前を書かずに本体を書く規則 `literal` では、どの型・どの unit・どちら向きの取り込みでも、呼び出しと定義の型が同じです（`move_literal`・`repaired`）。
`Ty` は LLVM が読んだ後の型なので、`type i8` のような別名は `int 8` になっています。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! LLVM の型と、ThinLTO が関数をほかの unit へ取り込むときの型の置き換え。行番号は HEAD `53d32133` のもの。 -/

inductive Ty
  | int (bits : Nat)              -- `i64`、`i1` など
  | pair (a b : Ty)               -- 名前のない構造体 `{ a, b }`（タプル、overflow を調べる組み込み関数の結果など）
  | array (len : Nat) (elem : Ty) -- `[len x elem]`（固定長配列）
  | named (name : Nat) (body : Ty) -- `%name = type body`。src/llvm.rs:3660 と 3758-3773 は、型ごとに別の名前を付ける
  deriving DecidableEq

/-- 値で受け取る引数と、返す値の型。 -/
structure Sig where
  params : List Ty
  result : Ty
  deriving DecidableEq

def Sig.map (f : Ty → Ty) (s : Sig) : Sig := ⟨s.params.map f, f s.result⟩

/-! ### 取り込み（LLVM の `IRMover`） -/

/-- 構造体の本体。名前のない構造体は、それ自体が本体。 -/
def Ty.body? : Ty → Option Ty
  | .named _ b => some b
  | .pair a b => some (.pair a b)
  | _ => none

/-- `unit` は、取り込む側の unit が使う構造体（使う順）。取り込む関数の名前付き構造体は、同じ本体を持つ最初のものになる。
それは、名前のない構造体のこともある。取り込む側の関数の型は変わらない。 -/
def move (unit : List Ty) : Ty → Ty
  | .int n => .int n
  | .pair a b => .pair (move unit a) (move unit b)
  | .array n e => .array n (move unit e)
  | .named n b =>
    let b := move unit b
    (unit.find? fun u => u.body? == some b).getD (.named n b)

/-! ### 呼び出しと、呼ばれる関数の型が違うとき -/

def isArray : Ty → Bool | .array _ _ => true | _ => false
def isStruct : Ty → Bool | .pair _ _ | .named _ _ => true | _ => false

/-- wasm32 のバックエンド（`WebAssemblyFixFunctionBitcasts`）が、呼び出しを `unreachable` だけの関数に置き換える条件。 -/
def stub (call callee : Sig) : Bool :=
  let differ := (call.params.zip callee.params).filterMap fun p => if p.1 = p.2 then none else some p.1
  differ.any isArray || (!differ.any isStruct && call.result != callee.result && isArray call.result)

/-- インライン展開は、呼び出しと定義の型がすべて等しいときだけできる。 -/
def inlinable (call callee : Sig) : Bool := call == callee

/-! ### 今の名前では、1 つのモジュールなら起きないトラップと、展開されない呼び出しが起きる -/

def i64 : Ty := .int 64
def size : Ty := .named 0 (.pair i64 i64)   -- `record Size { w: i64, h: i64 }`
def point : Ty := .named 1 (.pair i64 i64)  -- `record Point { x: i64, y: i64 }`
def tuple : Ty := .pair i64 i64             -- `(i64 * i64)`
def push : Sig := ⟨[.array 2 point, i64], .int 8⟩ -- `Vec.push_mut` の `[Point; 2]` の具体化
def reach : Sig := ⟨[point], i64⟩           -- `def reach :: Point -> i64`

/-- `Size` か、同じ形のタプルを先に使う unit が `push` を取り込むと、呼び出しは `unreachable` になる。 -/
theorem now_traps : stub push (push.map (move [size, point])) = true ∧ stub push (push.map (move [tuple, point])) = true := by decide
/-- 反対に、`push` を呼ぶ関数を、`push` のある unit が取り込んでも同じ。 -/
theorem now_traps_back : stub (push.map (move [size, point])) push = true := by decide
/-- 構造体だけが違う呼び出しは、値は正しいが、展開されない。 -/
theorem now_not_inlined : stub reach (reach.map (move [size, point])) = false ∧
    inlinable reach (reach.map (move [size, point])) = false ∧ inlinable reach (reach.map (move [tuple, point])) = false := by decide
/-- `Point` を先に使う unit では、どちらも起きない。 -/
theorem order_matters : push.map (move [point, size, tuple]) = push ∧ reach.map (move [point, size, tuple]) = reach := by decide

/-- 本文の関数の型と、先に使われる構造体と、既定の wasm32 のビルドで呼んだ結果（`true` がトラップ）。 -/
def measured : List (Sig × Ty × Bool) :=
  let edge : Ty := .named 2 (.pair (.array 1 point) i64) -- `record Edge { ends: [Point; 1], id: i64 }`
  let checked : Ty := .pair i64 (.int 1)                 -- `llvm.sadd.with.overflow.i64` の結果
  let seat : Ty := .named 3 checked                      -- `record Seat { row: i64, free: bool }`
  [(⟨[.array 2 point], i64⟩, size, true), (⟨[point, .array 2 point], i64⟩, size, true), (⟨[.array 1 (.pair point i64)], i64⟩, size, true),
   (⟨[i64], .array 2 point⟩, size, true), (⟨[i64], .array 3 point⟩, size, true),
   (⟨[.array 2 point], i64⟩, tuple, true), (⟨[.array 2 seat], i64⟩, checked, true),
   (⟨[point], i64⟩, size, false), (⟨[edge], i64⟩, size, false), (⟨[.pair point point], i64⟩, size, false),
   (⟨[.array 2 i64], i64⟩, size, false), (⟨[.array 2 tuple], i64⟩, size, false), (⟨[point], .array 2 point⟩, size, false),
   (⟨[i64], i64⟩, size, false)] -- `ref [Point; 2]` と、32 バイトを超える `[Point; 3]` は、ポインターで渡る
theorem model_agrees : measured.all (fun p => stub p.1 (p.1.map (move [p.2.1, point])) == p.2.2) = true := by decide

/-! ### 本体が同じ型に 1 つの名前を付けるだけでは、直らない -/

/-- 名前を、本体だけから決める（`name` は、本体の SHA-256 など）。 -/
def rename (name : Ty → Nat) : Ty → Ty
  | .int n => .int n
  | .pair a b => .pair (rename name a) (rename name b)
  | .array n e => .array n (rename name e)
  | .named _ b => .named (name (rename name b)) (rename name b)

/-- `Size` の問題は消えるが、タプルは名前を持たないので、どんな名前の付け方でもトラップが残る。 -/
theorem rename_not_enough (name : Ty → Nat) :
    let s := push.map (rename name)
    stub s (s.map (move [rename name size, rename name point])) = false ∧
    stub s (s.map (move [tuple, rename name point])) = true := by
  simp [push, size, point, tuple, i64, Sig.map, rename, move, stub, isArray, Ty.body?]

/-! ### 直した規則: 名前を書かず、本体を書く -/

def literal : Ty → Ty
  | .int n => .int n
  | .pair a b => .pair (literal a) (literal b)
  | .array n e => .array n (literal e)
  | .named _ b => literal b

/-- 名前のない型は、どの unit に取り込まれても変わらない。 -/
theorem move_literal (unit : List Ty) (t : Ty) : move unit (literal t) = literal t := by
  induction t with
  | int => rfl
  | pair a b iha ihb => simp [literal, move, iha, ihb]
  | array n e ih => simp [literal, move, ih]
  | named n b ih => simpa [literal] using ih

/-- だから、どの呼び出しも、取り込みの向きによらず、トラップにならず、展開できる。 -/
theorem repaired (unit : List Ty) (s : Sig) :
    let s := s.map literal
    stub s (s.map (move unit)) = false ∧ stub (s.map (move unit)) s = false ∧ inlinable s (s.map (move unit)) = true := by
  have hs : (s.map literal).map (move unit) = s.map literal := by
    simp [Sig.map, move_literal unit, Function.comp_def]
  have same : ∀ l : List Ty, (l.zip l).filterMap (fun p => if p.1 = p.2 then none else some p.1) = [] := by
    intro l; induction l with
    | nil => rfl
    | cons a l ih => simpa only [List.zip_cons_cons, List.filterMap_cons, ite_true] using ih
  simp [hs, stub, inlinable, same]
```
