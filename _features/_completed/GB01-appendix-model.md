# GB01 付録: 引数の途中のジャンプが解放する値のモデル

式を左から右へ評価し、`jump` に来るたびに、そこで抜けたら解放する値を記録します。`spec` は仕様から、`emit` は `src/llvm/emitter_expr.rs` の `self.temporaries` の操作から書きました。
今の規則 `now` は、GB01 の A の `report` の形で値を二重に解放し（`now_frees_twice`）、`titled` の形で漏らし（`now_leaks`）、B の形で呼び出し元のスタックにある環境を解放します（`now_frees_environment`）。A で、ふつうの呼び出しと同じように一覧を戻すだけの規則 `cut` は、コールバックの捕捉を漏らします（`cut_leaks`）。
直した規則 `fixed` は、すべての式で、仕様と同じ値を同じ順に解放します（`repaired`）。ループ、64 バイト超の引数、ラッパーの中のラッパー、複製して渡すコールバックは、このモデルに含めていません。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 引数を左から右へ評価する式と、その途中のジャンプ。行番号は HEAD `53d32133` のもの。 -/

/-- 所有値。作った順の番号で表す。 -/
abbrev Val := Nat

/-- レコードラッパーが、受け取った所有値をどうするか。 -/
inductive Wrapper
  | keeps -- `Kept { rows: numbers, format: format }`。レコードに入れる
  | eats  -- `Report { size: numbers.length, format: format }`。使い切って解放する
  | makes -- `Titled { title: name + "…", format: format }`。新しい所有値を作って入れる。受け取った所有値があれば使い切る

inductive Expr
  | num                        -- Copy の値
  | jump                       -- `({ if c then return e; k })`。ここで抜けることがある
  | make                       -- 新しい所有値（`fill 5 0` など）
  | call (own : Bool) (a b : Expr)             -- ふつうの呼び出し `f a b`。`own` は、結果が所有値か
  | wrapped (k : Wrapper) (a capture b : Expr) -- `show (report a (\x -> x + capture.length)) b`
  | passed (rest : Bool) (b : Expr)            -- `show r b`。`r` は仮引数。`rest` は、コールバックのほかに所有値があるか

structure World where
  next : Nat := 0
  log : List (List Val) := [] -- `jump` ごとの、そこで抜けたときに解放する値。解放する順

def World.fresh (w : World) (own : Bool) : List Val × World :=
  if own then ([w.next], { w with next := w.next + 1 }) else ([], w)

/-- `report` が返したレコードが、コールバックのほかに所有する値。 -/
def Wrapper.owns : Wrapper → List Val → World → List Val × World
  | .keeps, x, w => (x, w)
  | .eats, _, w => ([], w)
  | .makes, _, w => w.fresh true

/-! ### 仕様（`docs/language/05-control-and-expressions.md` の「早期リターン（`return`）」）
「評価途中の未解放一時値を生成の逆順に解放し、（中略）1 回だけ解放してから関数を終了します。」
`held` は、まだ終わっていない式の、評価を終えて未解放の値（新しい順）。渡した値は渡した先のもので、結果は新しい一時値になる。 -/

def spec (held : List Val) : Expr → World → List Val × World
  | .num, w => ([], w)
  | .jump, w => ([], { w with log := w.log ++ [held] })
  | .make, w => w.fresh true
  | .call own a b, w =>
    let p := spec held a w
    let q := spec (p.1 ++ held) b p.2
    q.2.fresh own
  | .wrapped k a c b, w =>
    let p := spec held a w
    let q := spec (p.1 ++ held) c p.2
    let r := k.owns p.1 q.2                     -- レコードは `r.1` と、コールバックの捕捉 `q.1` を所有する
    let s := spec (r.1 ++ q.1 ++ held) b r.2
    ([], s.2)
  | .passed rest b, w =>
    let env := w.fresh true                     -- コールバックの環境。呼び出し元のスタックにあり、`held` に入れない
    let r := env.2.fresh rest
    let s := spec (r.1 ++ held) b r.2
    ([], s.2)

/-! ### コード生成（`self.temporaries` の操作） -/

structure State where
  temps : List Val := [] -- `self.temporaries`。先頭が最も新しい
  world : World := {}

def truncate (temps : List Val) (base : Nat) : List Val := temps.drop (temps.length - base)

/-- `expression_mode`（src/llvm/emitter_expr.rs:3160-3174）。式の間に登録した値を消し、結果を登録する。 -/
def mode (emit : State → List Val × World × List Val) (s : State) : List Val × State :=
  let out := emit s
  (out.1, { world := out.2.1, temps := out.1 ++ truncate out.2.2 s.temps.length })

inductive Rule | now | cut | fixed

def emit (r : Rule) : Expr → State → List Val × State
  | .num => mode fun s => ([], s.world, s.temps)
  | .jump => mode fun s => ([], { s.world with log := s.world.log ++ [s.temps] }, s.temps) -- `drop_on_jump`（:7506）
  | .make => mode fun s => let p := s.world.fresh true; (p.1, p.2, s.temps)
  | .call own a b => mode fun s =>
    let p := emit r a s
    let q := emit r b p.2
    let v := q.2.world.fresh own
    (v.1, v.2, q.2.temps)
  | .wrapped k a c b => mode fun s =>
    let p := emit r a s
    let q := emit r c p.2 -- 捕捉。`callback_cleanup` に入り、`show` が戻ってから解放される
    let v := k.owns p.1 q.2.world
    let temps := match r with
      | .now => q.2.temps -- `eval_specialized_arg`（:6733-6736）。`report` に渡した値を消さず、結果を登録しない
      | .cut => v.1 ++ truncate q.2.temps s.temps.length -- ふつうの呼び出しと同じ。捕捉も消える
      | .fixed => v.1 ++ q.1 ++ truncate q.2.temps s.temps.length -- 直した規則。捕捉だけを残す
    let t := emit r b { world := v.2, temps }
    ([], t.2.world, t.2.temps)
  | .passed rest b => mode fun s =>
    let env := s.world.fresh true
    let v := env.2.fresh rest
    let temps := match r with
      | .fixed => v.1 ++ s.temps -- 直した規則。コールバックを空にしたレコードを登録する
      | _ => env.1 ++ v.1 ++ s.temps -- `eval_specialized_arg`（:6579-6585）。レコード全体を登録する
    let t := emit r b { world := v.2, temps }
    ([], t.2.world, t.2.temps)

def specLog (e : Expr) : List (List Val) := (spec [] e {}).2.log
def log (r : Rule) (e : Expr) : List (List Val) := (emit r e {}).2.world.log

/-! ### 反例 -/

/-- `show (report (fill 5 0) (\x -> x + 1)) ({ if n > 5 then return 0; n })`。配列が値 0。 -/
def eaten : Expr := .wrapped .eats .make .num .jump
/-- `show_titled (titled (ref name) (\x -> x + 1)) (…)`。`titled` が作る文字列が値 0。 -/
def made : Expr := .wrapped .makes .num .num .jump
/-- `show (report (fill 5 0) (\x -> x + s.length)) (…)`。配列が値 0、コールバックへムーブした `s` が値 1。 -/
def captured : Expr := .wrapped .eats .make .make .jump
/-- `show r (…)`。`r` は、所有値がコールバックだけの仮引数。呼び出し元のスタックにある環境が値 0。 -/
def forwarded : Expr := .passed false .jump

/-- `report` が解放した値 0 を、もう一度解放する。 -/
theorem now_frees_twice : specLog eaten = [[]] ∧ log .now eaten = [[0]] := by decide
/-- `titled` が作った値 0 を解放しない。 -/
theorem now_leaks : specLog made = [[0]] ∧ log .now made = [[]] := by decide
/-- 呼び出し元のスタックにある環境 0 を解放する。 -/
theorem now_frees_environment : specLog forwarded = [[]] ∧ log .now forwarded = [[0]] := by decide
/-- 引数を入れるだけのラッパーでは、誤りが見えない。 -/
theorem now_hides :
    specLog (.wrapped .keeps .make .num .jump) = [[0]] ∧ log .now (.wrapped .keeps .make .num .jump) = [[0]] := by decide
/-- ふつうの呼び出しと同じように消すだけでは、コールバックの捕捉の値 1 が漏れる。 -/
theorem cut_leaks : specLog captured = [[1]] ∧ log .cut captured = [[]] := by decide

/-! ### 直した規則は、すべての式で仕様と同じ値を同じ順に解放する -/

theorem truncate_append (a t : List Val) : truncate (a ++ t) t.length = t := by simp [truncate]
theorem truncate_self (t : List Val) : truncate t t.length = t := by simp [truncate]

theorem same (e : Expr) : ∀ s, emit .fixed e s =
    ((spec s.temps e s.world).1, { world := (spec s.temps e s.world).2, temps := (spec s.temps e s.world).1 ++ s.temps }) := by
  induction e with
  | num | jump | make => intro s; simp [emit, mode, spec, truncate_self]
  | call own a b iha ihb =>
    intro s; simp only [emit, mode, spec, iha, ihb]; rw [← List.append_assoc, truncate_append]
  | wrapped k a c b iha ihc ihb =>
    intro s
    have two (x y : List Val) : truncate (x ++ (y ++ s.temps)) s.temps.length = s.temps := by
      simpa using truncate_append (x ++ y) s.temps
    have three (x y z : List Val) : truncate (x ++ (y ++ (z ++ s.temps))) s.temps.length = s.temps := by
      simpa using truncate_append (x ++ y ++ z) s.temps
    simp [emit, mode, spec, iha, ihc, ihb, two, three]
  | passed rest b ihb =>
    intro s
    have two (x y : List Val) : truncate (x ++ (y ++ s.temps)) s.temps.length = s.temps := by
      simpa using truncate_append (x ++ y) s.temps
    simp [emit, mode, spec, ihb, two]

theorem repaired (e : Expr) : log .fixed e = specLog e := by simp [log, specLog, same]
```
