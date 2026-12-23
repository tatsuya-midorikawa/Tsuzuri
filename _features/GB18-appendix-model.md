# GB18 付録: 2 つのループの間の文を、配列を作る式の前へ動かす書き換えのモデル

配列を作る側（P）が読む値・トラップするか・途中で抜けるかと、間の文が解放する値・抜ける条件・`drop` の出力だけを残した小さい言語で、書いたとおりの順（`apart`）と、融合した後の順（`joined`）を定義します。
今の規則は、次の 3 つに当たるプログラムで融合を認め、利用者から見える結果を変えます: GA72 の欠陥 1（`a_moved`）、GA73 の欠陥 1（`b_exit`）、GB18 の B（`d_drop`）。
GA72 の欠陥 1 を、参照の束縛の式をたどるだけで直すと、`let mut r` への代入で反例が残ります（`a_aliases_are_not_enough`）。たどれない参照を P が読むときは、どの値でもムーブを拒否する必要があります。
直した規則では、どの P、どの間の文の並び、どの参照の指し先でも、結果が変わりません（`repaired`）。間の文がほかの値を消費するだけなら、直した規則も融合を認めます（`still_joined`）。
このモデルの規則は、GA72 の「進め方」1 より粗く、P が関数の中の参照を読めば、どの値のムーブも拒否します。
GB18 の A（パイプの左辺と右辺の順）と、代入されない仮引数の参照を数えない規則と、値の型から利用者の `drop` を見つける方法は、このモデルに含みません。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 配列を作る式（P）と、その配列を読むループの間にある文を、P の前へ動かす書き換え。
行番号は HEAD `53d32133` の `src/fusion_law.rs` のもの。値は番号で表す。 -/

/-- P が読むローカル。 -/
inductive Var
  | val (v : Nat)        -- 値 `v` を持つローカル
  | ref (r : Nat)        -- 参照のローカル。P を評価するときに指す値は `env r`
deriving DecidableEq

structure Producer where
  reads : List Var
  traps : Bool           -- 要素を作る途中でトラップする
  leaves : Bool := false -- P の文が、`return` か、外側のループの `break` で抜ける

/-- 2 つのループの間の文。 -/
inductive Stmt
  | keep                 -- 代入や算術。ほかの文から見える効果がない
  | move (v : Nat)       -- `v` を消費する（`Owned.drop v`、所有する引数に渡す、ブロックの中へ移す）
  | close (v : Nat)      -- `v` を消費する。`v` は、利用者の `Drop` を持つ値を中に持つので、`drop` が 1 行を出力する
  | exit (taken : Bool)  -- `if … then return -1`。`taken` は、条件が成り立つか
deriving DecidableEq

inductive End
  | done | returned | trapped
  | left                 -- P の文が抜けた
  | freed                -- 解放済みの値を読んだ
deriving DecidableEq

structure World where
  dead : List Nat := []  -- 解放した値
  log : List Nat := []   -- `drop` の出力
deriving DecidableEq

/-- P が読む値のどれかが、解放済みか。 -/
def freed (env : Nat → Nat) (p : Producer) (w : World) : Bool := p.reads.any fun
  | .val v => w.dead.contains v
  | .ref r => w.dead.contains (env r)
def produce (env : Nat → Nat) (p : Producer) (w : World) : World × End :=
  (w, if freed env p w then .freed else if p.traps then .trapped else if p.leaves then .left else .done)

def step : Stmt → World → World × End
  | .keep, w => (w, .done)
  | .move v, w => ({ w with dead := v :: w.dead }, .done)
  | .close v, w => ({ dead := v :: w.dead, log := v :: w.log }, .done)
  | .exit taken, w => (w, if taken then .returned else .done)

def steps : List Stmt → World → World × End
  | [], w => (w, .done)
  | s :: ss, w => match step s w with
    | (w, .done) => steps ss w
    | r => r

/-- 書いた順。「右辺式は新しい変数束縛が導入されるよりも前に正格評価されます。」
（`docs/language/05-control-and-expressions.md` の「式と評価順序」） -/
def apart (env : Nat → Nat) (p : Producer) (ss : List Stmt) : World × End := match produce env p {} with
  | (w, .done) => steps ss w
  | r => r
/-- 融合した後の順（2096・2291）。 -/
def joined (env : Nat → Nat) (p : Producer) (ss : List Stmt) : World × End := match steps ss {} with
  | (w, .done) => produce env p w
  | r => r
/-- 利用者から見えるもの。 -/
def seen (r : World × End) : List Nat × End := (r.1.log, r.2)

inductive Rule | now | aliases | fixed

/-- 融合を認めるか。`init r` は、参照 `r` の初期化子から分かる、指す値（`let mut r` とパターンの変数では分からない）。 -/
def Rule.allows (init : Nat → Option Nat) (p : Producer) : Rule → Stmt → Bool
  | _, .keep => true
  | .now, _ => true                  -- 1839-1913。代入・確保・トラップだけを調べ、消費と脱出は調べない
  | .aliases, .move v => p.reads.all fun
    | .val u => u != v
    | .ref r => init r != some v
  | .fixed, .move v => p.reads.all fun
    | .val u => u != v
    | .ref _ => false                -- 直した規則。参照が何を指すかは調べず、参照を読むなら融合しない
  | _, .close _ => false             -- 直した規則。解放で利用者の `drop` を実行しうる
  | _, .exit _ => !p.traps && !p.leaves -- 直した規則。P がトラップせず、抜けないときだけ

/-- 規則が融合を認め、利用者から見えるものが変わる。 -/
def Wrong (r : Rule) (init : Nat → Option Nat) (env : Nat → Nat) (p : Producer) (ss : List Stmt) : Prop :=
  ss.all (r.allows init p) = true ∧ seen (joined env p ss) ≠ seen (apart env p ss)
instance : Decidable (Wrong r i e p ss) := inferInstanceAs (Decidable (_ ∧ _))

/-- `let r = ref v`、`new [i64] (n, \i -> r[i] * 2)`、`Owned.drop v`。 -/
theorem a_moved : Wrong .now some id ⟨[.ref 7], false, false⟩ [.move 7] := by decide
/-- 参照の初期化子をたどる規則では、`let mut r = ref u` の後の `r = ref v` を防げない。 -/
theorem a_aliases_are_not_enough : Wrong .aliases (fun _ => none) id ⟨[.ref 7], false, false⟩ [.move 7] := by decide
/-- `new [i64] (n, \i -> 100 / (i - 2))` と `return -1`、P の `break` と `return -1`。 -/
theorem b_exit : Wrong .now some id ⟨[], true, false⟩ [.exit true] ∧ Wrong .now some id ⟨[], false, true⟩ [.exit true] := by decide
theorem d_drop : Wrong .now some id ⟨[], true, false⟩ [.close 9] := by decide

/-! ### 直した規則は、すべての P と文の並びで正しい -/

theorem harmless (ss : List Stmt) : ∀ w, ss.all (Rule.fixed.allows init p) = true → freed env p w = false →
    freed env p (steps ss w).1 = false ∧ (steps ss w).1.log = w.log ∧
      (p.traps = true ∨ p.leaves = true → (steps ss w).2 = .done) := by
  induction ss with
  | nil => simp [steps]
  | cons s ss ih =>
    intro w ok alive
    simp only [List.all_cons, Bool.and_eq_true] at ok
    cases s with
    | keep => simpa [steps, step] using ih w ok.2 alive
    | move v =>
      have : freed env p { w with dead := v :: w.dead } = false := by
        simp only [freed, List.any_eq_false, Rule.allows, List.all_eq_true] at alive ok ⊢
        intro x hx; have := alive x hx; have := ok.1 x hx; cases x <;> grind
      simpa [steps, step] using ih _ ok.2 this
    | close v => simp [Rule.allows] at ok
    | exit t => cases t <;> simp_all [steps, step, Rule.allows]

theorem repaired (init : Nat → Option Nat) (env : Nat → Nat) (p : Producer) (ss : List Stmt) :
    ¬ Wrong .fixed init env p ss := by
  rintro ⟨ok, h⟩
  have start : freed env p {} = false := by simp only [freed, List.any_eq_false]; intro x _; cases x <;> simp
  obtain ⟨h1, h2, h3⟩ := harmless ss {} ok start
  apply h; unfold joined apart
  rcases hs : steps ss {} with ⟨w, e⟩
  cases ht : p.traps <;> cases hl : p.leaves <;> cases e <;> simp_all [produce, seen]

/-- 間の文がほかの値を消費するだけなら、直した規則も融合を認める。 -/
theorem still_joined : [Stmt.move 3, .exit true].all (Rule.fixed.allows (fun _ => none) ⟨[.val 1], false, false⟩) = true := by decide
```
