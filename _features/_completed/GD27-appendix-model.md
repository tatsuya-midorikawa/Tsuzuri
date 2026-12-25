# GD27 付録: Block の署名の番号と、関数ごとの並列の出力のモデル

関数を「作る Block の署名の列」と「オブジェクトを使うか」だけで表し、`emit_function_worker` が IR を採用する条件と、署名の番号付けを写します。
今の規則 `now` は、GD27 の 1（`undefined_descriptor`）と 2（`wrong_signature`）を起こします。
直した規則 `fixed` は、関数 2 個のプログラム 100 個のすべてで正しい署名を与え（`fixed_right`）、番号はスレッド 1 本の出力と同じです（`fixed_same_as_single`）。
仕様の文は、`docs/language/01-overview-and-declarations.md` の「IR、キャッシュの内容はスレッド数で変わりません」です。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! Block の署名の番号と、関数ごとの並列の出力。行番号は HEAD `53d32133` のもの。 -/

inductive Sig | f64 | i64 deriving DecidableEq                -- `(f64 -> f64)` と `(i64 -> i64)`

/-- 出力する関数: 作る Block の署名の列と、オブジェクト・メッセージ・pool を使うか。 -/
structure Fn where
  blocks : List Sig
  object : Bool

/-- `objc_make_block`（`src/llvm_objc.rs:979`-）: 署名の番号は、手元の表で最初に使った順。
番号は、関数の IR の `@tz.objc.block.descriptor.<番号>` に書かれる。 -/
def body (table : List Sig) : List Sig → List Sig × List Nat
  | [] => (table, [])
  | s :: rest =>
    let table' := if s ∈ table then table else table ++ [s]
    let (last, ids) := body table' rest
    (last, table'.idxOf s :: ids)

/-- `now` は `emit_function_worker`（`src/llvm.rs:6055`）の今の条件、`fixed` は直した条件。
`single` は、関数が 64 個未満か、スレッドが 1 本のとき。 -/
inductive Rule | single | now | fixed

/-- worker が自分の空の表で作った IR を、そのまま採用するか。採用しない関数は、共有の表で出力し直される。 -/
def adopted : Rule → Fn → Bool
  | .single, _ => false
  | .now, f => !f.object
  | .fixed, f => !f.object && f.blocks.isEmpty

/-- モジュール全体の出力: 共有の表と、関数ごとの番号。採用した IR の表は、`merge_worker_chunk`
（`src/llvm.rs:6112`）に渡らないので消える。 -/
def emit (r : Rule) : List Sig → List Fn → List Sig × List (List Nat)
  | table, [] => (table, [])
  | table, f :: rest =>
    if adopted r f then
      let (last, out) := emit r table rest
      (last, (body [] f.blocks).2 :: out)
    else
      let (table', ids) := body table f.blocks
      let (last, out) := emit r table' rest
      (last, ids :: out)

/-- 実行時に Block が持つ署名: `finish`（`src/llvm_objc.rs:1474`-）が共有の表から作った定義を、番号で引く。
`none` は、未定義のシンボルの参照（clang のエラー）。 -/
def signatures (r : Rule) (program : List Fn) : List (List (Option Sig)) :=
  let (table, out) := emit r [] program
  out.map (·.map (table[·]?))

/-- 仕様: どの Block も、自分の型の署名を持つ。 -/
def right (r : Rule) (program : List Fn) : Bool :=
  signatures r program == program.map (·.blocks.map some)

/-! ### 今の規則の反例 -/

/-- 「現状」の 1 つ目: Block だけを使う関数。ディスクリプタが定義されない。 -/
theorem undefined_descriptor : signatures .now [⟨[.i64], false⟩] = [[none]] := by decide

/-- 「現状」の 2 つ目: オブジェクトも使う関数の `(f64 -> f64)` が表の 0 番になり、
Block だけの関数の `(i64 -> i64)` も 0 番を指す。 -/
theorem wrong_signature :
    signatures .now [⟨[.f64], true⟩, ⟨[.i64], false⟩] = [[some .f64], [some .f64]] := by decide

/-! ### 直した規則。関数 2 個のプログラム 100 個（関数は、Block 0〜2 個とオブジェクトの有無の 10 種類）の全部 -/

def functions : List Fn :=
  [[], [.f64], [.i64], [.f64, .i64], [.i64, .f64]].flatMap fun b => [⟨b, false⟩, ⟨b, true⟩]
def programs : List (List Fn) := functions.flatMap fun f => functions.map fun g => [f, g]

theorem now_fails : (programs.filter (!right .now ·)).length = 52 := by decide
theorem fixed_right : programs.all (right .fixed) = true := by decide

/-- 直した規則の出力は、スレッド 1 本の出力と同じ番号になる。 -/
theorem fixed_same_as_single : programs.all (fun p => emit .fixed [] p == emit .single [] p) = true := by decide

/-- Block もオブジェクトも使わない関数は、今と同じように worker の IR がそのまま採用される。 -/
theorem plain_still_parallel : adopted .fixed ⟨[], false⟩ = true := by decide
```
