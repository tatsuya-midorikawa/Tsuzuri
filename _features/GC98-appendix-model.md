# GC98 付録: 重なった `Process.run` が SIGPIPE の設定を変える順番のモデル

1 回の `Process.run` を 4 つの段階に分け、2 つの呼び出しが進む順番 70 通りを全部調べます。
今の規則 `now` では、14 通りでプロセスが終わり、別の 20 通りで両方の呼び出しの後も SIGPIPE が無視されたままになり、28 通りで SIGPIPE を無視する子プロセスができます（`now_two`）。プロセスが終わった後の段階は実行しません（`next` の 1 行目）。
重なった呼び出しを数える規則 `counted` は、前の 2 つを防ぎますが、3 つ目を防ぎません（`counted_two`）。プロセス全体の設定を変えない規則 `fixed` は、呼び出しがいくつあっても、どの順番でも、3 つとも起こしません（`fixed_any`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! `Process.run` の呼び出しが重なったときの SIGPIPE の扱い。行番号は HEAD `53d32133` の `src/runtime/os.c` のもの。
1 回の呼び出しは 4 つの段階を順に進む。
  0  子プロセスを起動する。子は、そのときの SIGPIPE の設定を引き継ぐ（1178・1185 行）
  1  今の設定を保存してから、SIGPIPE を無視にする（1206 行）
  2  子プロセスが閉じたパイプへ書く（1241 行）。設定が既定なら、このプロセスが終わる
  3  保存した設定に戻す（1260 行） -/

inductive Rule | now | counted | fixed

structure World where
  ignored   : Bool := false        -- プロセス全体の設定。`false` は既定（受け取ると終わる）、`true` は無視
  users     : Nat := 0             -- 規則 `counted` だけが使う、実行中の呼び出しの数
  step      : Nat → Nat := fun _ => 0       -- 呼び出しごとの、次の段階
  saved     : Nat → Bool := fun _ => false  -- 呼び出しごとの、保存した設定
  killed    : Bool := false        -- 書き込みの SIGPIPE で、このプロセスが終わった
  inherited : Bool := false        -- SIGPIPE を無視する子プロセスが起動された

/-- 呼び出し `i` を 1 段階進める。 -/
def World.next (r : Rule) (w : World) (i : Nat) : World :=
  if w.killed then w else          -- 終わったプロセスでは、どの呼び出しも進まない
  let w' := { w with step := fun j => if j = i then w.step i + 1 else w.step j }
  match w.step i, r with
  | 0, _        => { w' with inherited := w.inherited || w.ignored }
  | 1, .now     => { w' with ignored := true, saved := fun j => if j = i then w.ignored else w.saved j }
  | 1, .counted => { w' with ignored := true, users := w.users + 1 }              -- 最初の呼び出しが無視にする
  | 2, .fixed   => w'                                                            -- この書き込みは SIGPIPE を起こさない
  | 2, _        => { w' with killed := w.killed || !w.ignored }
  | 3, .now     => { w' with ignored := w.saved i }
  | 3, .counted => { w' with ignored := decide (w.users ≠ 1), users := w.users - 1 }  -- 最後の呼び出しが戻す
  | _, _        => w'

def World.run (r : Rule) (order : List Nat) : World := order.foldl (World.next r) {}

/-- 2 つの呼び出し 0・1 が、それぞれ `a`・`b` 段階（合わせて `n` 段階）を残しているときの、進む順番のすべて。 -/
def orders : (n a b : Nat) → List (List Nat)
  | 0, _, _ => [[]]
  | n + 1, a, b =>
    (if a = 0 then [] else (orders n (a - 1) b).map (0 :: ·)) ++ (if b = 0 then [] else (orders n a (b - 1)).map (1 :: ·))

/-- 順番の数、プロセスが終わる数、終わらずに両方が戻った後も無視のままの数、無視を引き継ぐ子ができる数。 -/
def tally (r : Rule) : Nat × Nat × Nat × Nat :=
  let ends := (orders 8 4 4).map (World.run r)
  (ends.length, ends.countP (·.killed), ends.countP (fun w => !w.killed && w.ignored), ends.countP (·.inherited))

/-- 1 つだけの呼び出しは正しい。 -/
theorem alone : let w := World.run .now [0, 0, 0, 0]; w.killed = false ∧ w.ignored = false ∧ w.inherited = false := by decide

/-- `a1`: 0 が無視にし、1 が無視を保存し、0 が既定に戻し、1 が書く。プロセスはここで終わる。 -/
theorem killed : (World.run .now [0, 0, 1, 1, 0, 0, 1, 1]).killed = true := by decide
/-- 1 が、0 の復元より先に書く。プロセスは終わらず、1 が最後に、無視へ「戻す」。 -/
theorem left_ignored :
    let w := World.run .now [0, 0, 1, 1, 0, 1, 0, 1]; w.killed = false ∧ w.ignored = true := by decide

theorem now_two     : tally .now = (70, 14, 20, 28) := by decide +kernel
/-- 呼び出しの数を数えて、最初と最後だけが設定を変えても、無視を引き継ぐ子は残る。 -/
theorem counted_two : tally .counted = (70, 0, 0, 28) := by decide +kernel

/-- 設定を変えない規則は、呼び出しがいくつあっても、どの順番でも正しい。 -/
theorem fixed_any (order : List Nat) :
    (World.run .fixed order).killed = false ∧ (World.run .fixed order).ignored = false ∧ (World.run .fixed order).inherited = false := by
  suffices h : ∀ w : World, w.killed = false ∧ w.ignored = false ∧ w.inherited = false →
      let v := order.foldl (World.next .fixed) w; v.killed = false ∧ v.ignored = false ∧ v.inherited = false from h {} (by simp)
  induction order with
  | nil => intro w h; exact h
  | cons i rest ih =>
    intro w h
    refine ih _ ?_
    unfold World.next
    split
    · exact h
    · split <;> simp_all
```
