# GB31 付録: 関数の本体を `try` の中へ埋め込むと例外の行き先が変わることのモデル

例外の行き先に関わる式だけの小さい言語で、言語の意味 `run` と、呼び出しを本体で置き換える変換 `splice` を並べて定義します。
`src/llvm_simplify.rs` の展開と `src/llvm_ce_inline.rs` の展開は、どちらも「埋め込む本体と、埋め込む位置を見て、埋め込むかどうかを決める」同じ形なので、判定 `blocks` だけを変えて表せます。

- 今の規則 `now` では、`try` の中のラムダ（`lambda_in_try`）、`finally` のある `try` のハンドラーの中のラムダ（`lambda_in_handler`）、内側の `try` が送出し直すブロック（`reraise_in_body`）の結果が変わります。
- 直した規則 `fixed` では、どの大きさのプログラムでも、結果とハンドラー・`finally` の動き方が変わりません（`fixed_preserves`）。それぞれのパスが今も断っている本体（`return` を含む本体など）が何であっても成り立つので、2 つのパスに同じ条件を足せば足ります。

ムーブした値を読む形はこのモデルに含めていません。例外がハンドラーへ届かなくなれば、所有権検査が数えなかった経路もなくなります。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-- 例外の行き先に関わる式だけの言語。どの `@checked` の演算も、あふれて例外を送出する。 -/
inductive Expr where
  | value                                   -- 例外を送出しない式
  | checked                                 -- `@checked` の演算
  | seq (first second : Expr)               -- 左から右に評価する 2 つの式
  | call (body : Expr)                      -- 関数値かビルダーの継続の呼び出し。`body` は別の関数の本体
  | attempt (body handler : Expr)           -- `try body with | e -> handler`
  | attemptFinally (body handler cleanup : Expr)  -- `… finally cleanup`
  deriving DecidableEq, Repr

inductive Outcome where
  | ok | raised | trapped
  deriving DecidableEq, Repr

/-- 実行の跡。どのハンドラーと `finally` が動いたかを見る。 -/
inductive Step where
  | handler | cleanup
  deriving DecidableEq, Repr

open Outcome Step

/-- 関数の境界に達した例外はトラップになる。 -/
def leave (r : List Step × Outcome) : List Step × Outcome :=
  (r.1, if r.2 = raised then trapped else r.2)

/-- 言語の意味（`docs/language/05-control-and-expressions.md` の「検査付き算術と例外」）:
「送出された例外は同一関数本体内の最も内側にある字句的な `try` 式へと直接ジャンプし、関数呼び出し境界や
無名ラムダ式の境界を跨いで脱出することはありません」。 -/
def run : Expr → List Step × Outcome
  | .value => ([], ok)
  | .checked => ([], raised)
  | .seq a b =>
    if (run a).2 = ok then ((run a).1 ++ (run b).1, (run b).2) else run a
  | .call body => leave (run body)
  | .attempt b h =>
    if (run b).2 = raised then ((run b).1 ++ handler :: (run h).1, (run h).2) else run b
  | .attemptFinally b h c =>
    let r := if (run b).2 = raised then ((run b).1 ++ handler :: (run h).1, (run h).2) else run b
    if r.2 = trapped then r
    else (r.1 ++ cleanup :: (run c).1, if (run c).2 = ok then r.2 else (run c).2)

/-- 関数の本体 `e` を最後まで実行した結果。 -/
def program (e : Expr) : List Step × Outcome := leave (run e)

/-- 本体の中（内側の呼び出しの先は除く）に `@checked` の演算があるか。 -/
def mayRaise : Expr → Bool
  | .value | .call _ => false
  | .checked => true
  | .seq a b | .attempt a b => mayRaise a || mayRaise b
  | .attemptFinally b h c => mayRaise b || mayRaise h || mayRaise c

/-- 呼び出しを本体で置き換える変換。`caught` は、いまの位置で送出した例外を、同じ関数の中のハンドラーか `finally` が
受けるかどうか。`blocks caught body` が真の本体は、呼び出しのまま残す（`src/llvm_simplify.rs:400-442`、
`src/llvm_ce_inline.rs:184-217`）。 -/
def splice (blocks : Bool → Expr → Bool) (caught : Bool) : Expr → Expr
  | .value => .value
  | .checked => .checked
  | .seq a b => .seq (splice blocks caught a) (splice blocks caught b)
  | .call b => if blocks caught b then .call (splice blocks false b) else splice blocks caught b
  | .attempt b h => .attempt (splice blocks true b) (splice blocks caught h)
  | .attemptFinally b h c =>
    .attemptFinally (splice blocks true b) (splice blocks true h) (splice blocks caught c)

/-- 今の規則。どちらのパスも、例外の行き先を見ない。 -/
def now : Bool → Expr → Bool := fun _ _ => false

/-- 直した規則。`also` は、それぞれのパスが今も断っている本体（`return` を含む本体など）。 -/
def fixed (also : Expr → Bool) (caught : Bool) (body : Expr) : Bool :=
  also body || (caught && mayRaise body)

/-- `try double count with | e -> e`: 言語の意味ではトラップし、変換の後はハンドラーが受ける。 -/
theorem lambda_in_try :
    program (.attempt (.call .checked) .value) = ([], trapped) ∧
    program (splice now false (.attempt (.call .checked) .value)) = ([handler], ok) := by decide

/-- ハンドラーの中の呼び出し。`finally` があると、トラップの前に `finally` が動く。 -/
theorem lambda_in_handler :
    program (.attemptFinally .checked (.call .checked) .value) = ([handler], trapped) ∧
    program (splice now false (.attemptFinally .checked (.call .checked) .value))
      = ([handler, cleanup], trapped) := by decide

/-- 本体の中の `try` が送出し直す例外も、外側の `try` に届く。 -/
theorem reraise_in_body :
    program (.attempt (.call (.attempt .checked .checked)) .value) = ([handler], trapped) ∧
    program (splice now false (.attempt (.call (.attempt .checked .checked)) .value))
      = ([handler, handler], ok) := by decide

theorem not_raised (e : Expr) (h : mayRaise e = false) : (run e).2 ≠ raised := by
  induction e <;> simp only [mayRaise, run, leave] at * <;> grind

/-- `caught` でない位置では、`raised` と `trapped` の違いは見えない。 -/
def seen (caught : Bool) (r : List Step × Outcome) : List Step × Outcome :=
  if caught then r else leave r

theorem fixed_preserves_run (also : Expr → Bool) (e : Expr) :
    ∀ caught, seen caught (run (splice (fixed also) caught e)) = seen caught (run e) := by
  induction e with
  | value | checked => intro c; rfl
  | seq a b iha ihb => intro c; have := iha c; have := ihb c; cases c <;> grind [seen, splice, run, leave]
  | call b ih =>
    intro c; have := ih c; have := ih false; have := not_raised b
    cases c <;> grind [seen, splice, run, leave, fixed]
  | attempt b h ihb ihh =>
    intro c; have := ihb true; have := ihh c; cases c <;> grind [seen, splice, run, leave]
  | attemptFinally b h c ihb ihh ihc =>
    intro d; have := ihb true; have := ihh true; have := ihc d; cases d <;> grind [seen, splice, run, leave]

/-- 直した規則では、どのプログラムの結果も、ハンドラーと `finally` の動き方も変わらない。 -/
theorem fixed_preserves (also : Expr → Bool) (e : Expr) :
    program (splice (fixed also) false e) = program e := by
  simpa [seen, program] using fixed_preserves_run also e false
```
