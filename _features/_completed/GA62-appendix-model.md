# GA62 付録: 評価されないことがある代入と、途中で抜けることがある代入の後の、添字の事実のモデル

`let mut i` が 1 つ、配列 `xs` が 1 つの小さい言語で、実行と、`src/ranges_flow.rs` の走査を並べて定義します。
今の規則 `now` は、モデルに書いた 4 つのプログラム `skip`・`leave`・`inHandler`・`inFinally` で必要な検査を消します（`now_reads_outside`）。`if` と同じ交わり `meet` は、後の 2 つを防げません（`meet_is_not_enough`）。
直した規則 `fixed`（GA62 の「追加の調査結果」の修正）は、評価されないことがある式（`maybe`）では `if` と同じ交わりを取り、途中で抜けることがある式（`attempt` の本体と `next`）では代入する変数の事実を消します。この規則では、どのコードも配列の外を読みません（`repaired`）。
どちらの式の中にも代入がなければ、消える検査は今と同じです（`unchanged`）。`maybe` の代入の前も後も範囲内なら、代入があっても検査は消えたままです（`both_unchanged`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! `let mut i` が 1 つ、長さ `len` の配列 `xs` が 1 つのプログラム。行番号は HEAD `53d32133` のもの。 -/

inductive Code
  | nop
  | assign (v : Int)                -- `i = v`
  | raise                           -- `@checked (…)`。次へ進むか、例外で内側の `attempt` の本体を抜ける
  | read (checked : Bool)           -- `xs[i]`。境界検査があるか、ないか
  | seq (a b : Code)
  | maybe (a : Code)                -- `&&`・`||` の右辺と、`when` のある `select` のアーム。評価されないことがある
  | attempt (body next last : Code) -- `try body with | e -> next finally last`。`match` のアームのテストとガードが
                                    -- `body`、次のアームが `next` でも同じ（一致しないことが `raise` に当たる）

/-! ### 実行（`docs/language/05-control-and-expressions.md` の「式と評価順序」と「検査付き算術と例外」）
「論理演算子 `&&` および `||` は厳格な短絡評価（short-circuit evaluation）を行います。」
「送出された例外は同一関数本体内の最も内側にある字句的な `try` 式へと直接ジャンプし」
「`finally` の本体は（中略）正常終了、例外捕捉、未処理例外の伝播のすべての実行パスにおいて確実に実行されます。」 -/

inductive End | done | raised | trap | outside deriving DecidableEq

/-- `i` から始まる実行のすべて。最後の `i` と、終わり方の組で表す。`outside` は `xs` の外の読み出し。 -/
def run (len : Int) : Code → Int → List (Int × End)
  | .nop, i => [(i, .done)]
  | .assign v, _ => [(v, .done)]
  | .raise, i => [(i, .done), (i, .raised)]
  | .read checked, i => [(i, if 0 ≤ i ∧ i < len then .done else if checked then .trap else .outside)]
  | .seq a b, i => (run len a i).flatMap fun o => if o.2 = .done then run len b o.1 else [o]
  | .maybe a, i => (i, .done) :: run len a i
  | .attempt a h f, i =>
    (run len a i).flatMap fun o => (if o.2 = .raised then run len h o.1 else [o]).flatMap fun o =>
      if o.2 = .done ∨ o.2 = .raised then (run len f o.1).map fun p => (p.1, if p.2 = .done then o.2 else p.2) else [o]

/-! ### 走査（`src/ranges_flow.rs` の `Walk`） -/

def assigns : Code → Bool
  | .assign _ => true
  | .nop | .raise | .read _ => false
  | .seq a b => assigns a || assigns b
  | .maybe a => assigns a
  | .attempt a h f => assigns a || assigns h || assigns f

inductive Rule | now | meet | fixed

/-- `a` の後ろの事実。`before` は `a` の前の事実、`after` は `a` を最後まで実行した後の事実。
`partway` は、`a` を途中で抜けることがあるか（`attempt` の本体と `next`）、ないか（`maybe`）。 -/
def Rule.behind : Rule → (partway : Bool) → Code → (before after : Bool) → Bool
  | .now, _, _, _, after => after                      -- src/ranges_flow.rs:887。必ず最後まで評価される式と同じ
  | .meet, _, _, before, after => before && after      -- `if` と同じ交わり
  | .fixed, false, _, before, after => before && after -- 直した規則。評価しない場合との交わり
  | .fixed, true, a, _, after => after && !assigns a   -- 直した規則。`a` が代入する変数の事実を消す

/-- 走査が残した検査を書き込んだコードと、その後ろの事実「`0 <= i < len` が既知」
（`mut_locals[i].lt_arrays` に `xs` がある）。 -/
def walk (r : Rule) (len : Int) : Code → Bool → Code × Bool
  | .assign v, _ => (.assign v, decide (0 ≤ v ∧ v < len)) -- src/ranges_flow.rs:478-479。前の事実を置き換える
  | .read _, k => (.read !k, k)                           -- src/ranges_flow.rs:335-337。証明できた検査は消える
  | .nop, k => (.nop, k)
  | .raise, k => (.raise, k)
  | .seq a b, k => let p := walk r len a k; let q := walk r len b p.2; (.seq p.1 q.1, q.2)
  | .maybe a, k => let p := walk r len a k; (.maybe p.1, r.behind false a k p.2)
  | .attempt a h f, k =>
    let p := walk r len a k
    let s := r.behind true a k p.2                        -- `next` の始まり
    let q := walk r len h s
    let t := walk r len f (r.behind true h s (s && q.2))  -- `s &&` は、src/exceptions.rs:188 の再送出のアームとの交わり
    (.attempt p.1 q.1 t.1, t.2)

/-- 規則 `r` でコンパイルしたプログラムが、`i = start` から始めて `xs` の外を読むことがある。 -/
def Bad (r : Rule) (len start : Int) (c : Code) : Prop := ∃ o ∈ run len (walk r len c false).1 start, o.2 = .outside
instance : Decidable (Bad r len start c) := inferInstanceAs (Decidable (∃ o ∈ _, _))

/-- `let _ = k > 0 && { i = 0; true }` の後の `xs[i]`。 -/
def skip : Code := .seq (.maybe (.assign 0)) (.read true)
/-- `let _ = try { let t = @checked (k + 1i64); i = 0; t } with | e -> e` の後の `xs[i]`。 -/
def leave : Code := .seq (.attempt (.seq .raise (.assign 0)) .nop .nop) (.read true)
/-- `i = 1` の後の `try { i = 9; let t = @checked (k + 1i64); i = 0; t } with | e -> { seen = xs[i]; e }`。 -/
def inHandler : Code := .seq (.assign 1) (.attempt (.seq (.assign 9) (.seq .raise (.assign 0))) (.read true) .nop)
/-- `i = 1` の後の
`try @checked (k + 1i64) with | e -> { i = 9; let _ = @checked (k + 1i64); i = 0; e } finally { seen = xs[i] }`。 -/
def inFinally : Code := .seq (.assign 1) (.attempt .raise (.seq (.assign 9) (.seq .raise (.assign 0))) (.read true))

theorem now_reads_outside :
    Bad .now 3 9 skip ∧ Bad .now 3 9 leave ∧ Bad .now 3 9 inHandler ∧ Bad .now 3 9 inFinally := by decide
/-- 式の前と後の `i` がどちらも範囲内でも、途中の `i` は範囲外のことがあるので、交わりでは足りない。 -/
theorem meet_is_not_enough :
    ¬ Bad .meet 3 9 skip ∧ ¬ Bad .meet 3 9 leave ∧ Bad .meet 3 9 inHandler ∧ Bad .meet 3 9 inFinally := by decide

/-! ### 直した規則は、すべてのコード・長さ・初めの値で正しい -/

theorem same (c : Code) : assigns c = false →
    (walk .fixed len c k).2 = k ∧ ∀ i, ∀ o ∈ run len (walk .fixed len c k).1 i, o.1 = i := by
  induction c generalizing k <;> grind [assigns, walk, run, Rule.behind]

theorem sound (c : Code) : ∀ i, (k = true → 0 ≤ i ∧ i < len) → ∀ o ∈ run len (walk .fixed len c k).1 i,
    o.2 ≠ .outside ∧ (o.2 = .done → (walk .fixed len c k).2 = true → 0 ≤ o.1 ∧ o.1 < len) := by
  induction c generalizing k <;> grind [assigns, walk, run, Rule.behind, same]

theorem repaired (c : Code) (len start : Int) : ¬ Bad .fixed len start c := by
  rintro ⟨o, ho, h⟩; exact (sound c start (by simp) o ho).1 h

/-- 評価されないことがある式と、途中で抜けることがある式の中に、代入がない。 -/
def quiet : Code → Bool
  | .seq a b => quiet a && quiet b
  | .maybe a => !assigns a && quiet a
  | .attempt a h f => !assigns a && quiet a && !assigns h && quiet h && quiet f
  | _ => true

/-- そのようなコードでは、直した規則も今と同じ検査を消す。 -/
theorem unchanged (c : Code) : quiet c = true → walk .fixed len c k = walk .now len c k := by
  induction c generalizing k <;> grind [quiet, walk, Rule.behind, same]

/-- `i = 1` の後の `let _ = go && { i = 0; true }` と `xs[i]`。前も後も範囲内なので、直した規則も検査を消す。 -/
def both : Code := .seq (.seq (.assign 1) (.maybe (.assign 0))) (.read true)
theorem both_unchanged : walk .fixed 3 both false = (.seq (.seq (.assign 1) (.maybe (.assign 0))) (.read false), true) := rfl
```
