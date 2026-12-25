# GD68 付録: 2 つのループをまとめたときの、`break`・`continue`・`return` の行き先のモデル

ループの中の文だけの小さい言語で、書いたとおりの実行（`apart`）と、push の場所に K を置いた後の実行（`joined`）を定義します。
融合を認める条件は、今の規則（`now`）、GA63 の「進め方」2 だけを足した規則（`ga63`）、GD68 と GA73 の不具合を防ぐ条件も足した規則（`fixed`）の 3 つです。
[GA63](_completed/GA63-fusion-law-soundness.md) を直した後も、次の 4 つに当たるプログラムで融合が認められ、後ろから見える結果が変わります: K の内側のループの範囲の端にある `return`（`a_exit_in_bound`。GA73 の「進め方」1）、GD68 の見出しの push（`b_push_in_header`）、GA73 の欠陥 2（`c_return`）、欠陥 3（`d_state`）。`b_push_in_header` の結果 `noLoop` は、コンパイラのパニックに当たります。
P が 316 通り、K が 13 通り、後ろの文が 2 通りの 8,216 個を列挙すると、結果が変わるのは、今の規則で 536 個、GA63 の規則だけで 504 個、`fixed` で 0 個です。
GD68 の表の、パターンの引数にある push は、このモデルに含みません。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 配列を作るループ（P）と、その配列を読むループ（本体が K）を 1 つにする書き換え。
行番号は HEAD `53d32133` の `src/fusion_law.rs` のもの。 -/

inductive Jump | cont | brk | ret (v : Nat) | trap deriving DecidableEq

/-- P と K の文。`x` は、いちばん内側のループの要素。 -/
inductive Code
  | nop
  | push                            -- `Vec.push_mut x (ref mut b)`（P だけ）
  | tick                            -- `n = n + 1`。`n` は、P のループの外で宣言した変数（P だけ）
  | add                             -- `s = s + x`（K だけ）
  | jump (v : Nat) (j : Jump)       -- `if x == v then break` など
  | seq (a b : Code)
  | loop (head body : Code)         -- `for x in { head; [0, 1, 2] } do body`。`head` は範囲の端と `while` の条件にも当たる

structure St where
  x : Nat := 0
  out : List Nat := []              -- ビルダー `b` の中身
  n : Nat := 0
  s : Nat := 0

/-- `for x in xs do f`。`break` と `continue` は、このループが受け取る。 -/
def each (f : St → St × Option Jump) : List Nat → St → St × Option Jump
  | [], t => (t, none)
  | x :: xs, t => match f { t with x } with
    | (t, none) | (t, some .cont) => each f xs t
    | (t, some .brk) => (t, none)
    | r => r

def run : Code → St → St × Option Jump
  | .nop, t => (t, none)
  | .push, t => ({ t with out := t.out ++ [t.x] }, none)
  | .tick, t => ({ t with n := t.n + 1 }, none)
  | .add, t => ({ t with s := t.s + t.x }, none)
  | .jump v j, t => (t, if t.x = v then some j else none)
  | .seq a b, t => match run a t with
    | (t, none) => run b t
    | r => r
  | .loop h b, t => match run h t with  -- `h` はループの外で評価されるので、`h` の `break` は外側のループへ行く
    | (t, none) => let r := each (run b) [0, 1, 2] t; ({ r.1 with x := t.x }, r.2)
    | r => r

/-- push の場所に K を置く（`replace_builder_pushes`、2481）。 -/
def plug (k : Code) : Code → Code
  | .push => k
  | .seq a b => .seq (plug k a) (plug k b)
  | .loop h b => .loop (plug k h) (plug k b)
  | c => c

abbrev Prog := List Code            -- P の文の並び（`body_bindings`）
def all (p : Prog) : Code := p.foldr .seq .nop

/-- 書いたとおりの実行。「右辺式は新しい変数束縛が導入されるよりも前に正格評価されます。」
（`docs/language/05-control-and-expressions.md` の「式と評価順序」）なので、P が終わってから K のループが始まる。 -/
def apart (p : Prog) (k : Code) : St × Option Jump := match run (all p) {} with
  | (t, none) => each (run k) t.out { t with out := [] }
  | (t, j) => ({ t with out := [] }, j)
/-- 融合した後の実行。 -/
def joined (p : Prog) (k : Code) : St × Option Jump := run (plug k (all p)) {}

inductive Seen | value (s n : Nat) | returned (v : Nat) | trapped | noLoop deriving DecidableEq
/-- 2 つのループの後ろから見えるもの。`reads` は、後ろの文が `n` を読むか。`noLoop` は、`break` か `continue` を
受け取るループがないこと（`src/llvm_control.rs:94` のパニック）。 -/
def seen (reads : Bool) : St × Option Jump → Seen
  | (t, none) => .value t.s (if reads then t.n else 0)
  | (_, some (.ret v)) => .returned v
  | (_, some .trap) => .trapped
  | _ => .noLoop

/-! ### 融合を認める条件 -/

/-- 今の規則、GA63 の「進め方」2 だけを足した規則、残りの条件も足した規則。 -/
inductive Rule | now | ga63 | fixed deriving DecidableEq

/-- `c` の中に、`want` に合う文があるか。 -/
def has (want : Code → Bool) : Code → Bool
  | .seq a b | .loop a b => has want a || has want b
  | c => want c
def pushes := has (· matches .push)
def ticks := has (· matches .tick)
/-- `c` の外へ出る、`want` に合う文があるか（3568・3589）。今の規則は、範囲の端を見ない（3576・3596）。 -/
def leaves (fixed : Bool) (want : Jump → Bool) : (nested : Bool) → Code → Bool
  | nested, .jump _ j => want j && (!nested || j matches .ret _)
  | nested, .seq a b => leaves fixed want nested a || leaves fixed want nested b
  | nested, .loop h b => (fixed && leaves fixed want nested h) || leaves fixed want true b
  | _, _ => false
/-- 入れ子のループの中に push があるか（3039）。 -/
def deep : (nested : Bool) → Code → Bool
  | nested, .push => nested
  | nested, .seq a b => deep nested a || deep nested b
  | nested, .loop h b => deep nested h || deep true b
  | _, _ => false
/-- push の後に文がないか（`pushes_only_at_tail`、3078）。 -/
def atTail : Code → Bool
  | .seq a b => !pushes a && atTail b
  | .loop h b => !pushes h && !pushes b
  | _ => true

/-- `builder_allows_early_exit`（2992）。最後の文が、P のただ 1 つのループで、push はその本体だけにある。 -/
def forExit (fixed : Bool) : Prog → Bool
  | [.loop h b] => !(fixed && pushes h) && !deep false b
  | .loop _ _ :: _ | [] => false
  | c :: p => !pushes c && forExit fixed p
/-- GA63 の規則。push は、どれも P のループの本体の最後にある。`header` は、見出しの push も認めないか。 -/
def tails (header : Bool) : Code → Bool
  | .push => false
  | .seq a b => tails header a && tails header b
  | .loop h b => !(header && pushes h) && atTail b
  | _ => true
/-- `builder_allows_continue`（3060）。今の規則は、ループでない文の中の push を調べない。 -/
def forCont : Rule → Prog → Bool
  | .now, p => p.all fun
    | .loop _ b => atTail b
    | _ => true
  | r, p => p.all (tails (r == .fixed))

def fuses (r : Rule) (reads : Bool) (p : Prog) (k : Code) : Bool :=
  let fixed := r == .fixed
  let exit := leaves fixed (fun j => j matches .brk | .ret _) false k
  let cont := leaves fixed (fun j => j matches .cont) false k
  (!exit || forExit fixed p && !p.any (has (· matches .jump _ .trap))    -- 1823-1829 と 1918-1922
    && !(fixed && p.any (has (· matches .jump _ (.ret _))))        -- 足す条件: P に `return` がない
    && !(fixed && reads && p.any ticks))                           -- 足す条件: P が書く変数を、後ろで読まない
  && (!cont || forCont r p)                                        -- 1831-1837

/-- 規則が融合を認め、結果が変わる。 -/
def Wrong (r : Rule) (reads : Bool) (p : Prog) (k : Code) : Prop :=
  fuses r reads p k = true ∧ seen reads (joined p k) ≠ seen reads (apart p k)
instance : Decidable (Wrong f r p k) := inferInstanceAs (Decidable (_ ∧ _))

/-- P は要素 2 でトラップし、K は要素 1 で、範囲の端から `return` する。 -/
theorem a_exit_in_bound :
    Wrong .ga63 false [.loop .nop (.seq (.jump 2 .trap) .push)] (.seq (.loop (.jump 1 (.ret 1)) .nop) .add) := by decide
/-- ループの見出しの push と、K の `continue` か `break`。 -/
theorem b_push_in_header : Wrong .ga63 false [.loop .push .nop] (.seq (.jump 0 .cont) .add) ∧
    Wrong .ga63 false [.loop .push .nop] (.seq (.jump 0 .brk) .add) := by decide
/-- P は要素 2 で `return 100`、K は要素 0 で `return 1`。 -/
theorem c_return : Wrong .ga63 false [.loop .nop (.seq (.jump 2 (.ret 100)) .push)] (.jump 0 (.ret 1)) := by decide
/-- P が数えながら push し、K が要素 1 で `break` する。 -/
theorem d_state : Wrong .ga63 true [.loop .nop (.seq .tick .push)] (.seq (.jump 1 .brk) .add) := by decide
/-- GA63 の欠陥 3: `if flag then for … do { push; n = n + 1 }` と、要素 1 での `continue`。GA63 の規則で消える。 -/
theorem ga63_continue :
    let p := [Code.seq .nop (.loop .nop (.seq .push .tick))]
    Wrong .now true p (.seq (.jump 1 .cont) .add) ∧ ¬ Wrong .ga63 true p (.seq (.jump 1 .cont) .add) := by decide

/-! ### 小さいプログラムのすべて -/

def parts : List Code := [.push, .tick, .jump 2 .trap, .jump 2 (.ret 100), .loop .nop .push]
def bodies : List Code := .push :: parts.flatMap fun a => parts.map (.seq a)
def stmts : List Code := .push :: bodies.flatMap fun b => [.loop .nop b, .loop .push b, .seq .nop (.loop .nop b)]
def producers : List Prog := stmts.flatMap fun c => [[c], [.tick, c], [c, .tick], [.loop .nop .push, c]]
def users : List Code := .add :: [.cont, .brk, .ret 1].flatMap fun j =>
  [.seq (.jump 1 j) .add, .seq .add (.jump 1 j), .seq (.loop (.jump 1 j) .nop) .add, .seq (.loop .nop (.jump 1 j)) .add]

def changed (r : Rule) : Nat := (producers.flatMap fun p => users.flatMap fun k => [false, true].map fun reads => (p, k, reads)).countP
  fun (p, k, reads) => decide (Wrong r reads p k)
/-- P が 316 通り、K が 13 通り、後ろの文が 2 通りの 8,216 個のうち、融合して結果を変えるもの。
GA63 の規則だけでは、536 個のうち 504 個が残る。 -/
theorem now_changes_536 : producers.length * users.length * 2 = 8216 ∧ changed .now = 536 := by decide +kernel
theorem ga63_leaves_504 : changed .ga63 = 504 := by decide +kernel
/-- 足した条件では、1 つもない。 -/
theorem repaired : ∀ p ∈ producers, ∀ k ∈ users, ∀ reads : Bool, ¬ Wrong .fixed reads p k := by decide +kernel
/-- `if` の中のループの最後で push する P と `continue`、後ろで読まない `n` を数える P と `break` は、今と同じに融合する。 -/
theorem still_joined : fuses .fixed true [.seq .nop (.loop .nop (.seq .tick .push))] (.seq (.jump 1 .cont) .add) = true ∧
    fuses .fixed false [.loop .nop (.seq .tick .push)] (.seq (.jump 1 .brk) .add) = true := by decide
```
