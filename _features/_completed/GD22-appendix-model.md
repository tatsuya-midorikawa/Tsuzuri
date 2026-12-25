# GD22 付録: 本体の見えない関数値と、渡した関数の最小のモデル

見えない関数値は、受け取った関数に、自分のローカル変数の借用を渡す（`lends`）か、受け取った値を残す関数を渡す（`keeper`）か、呼び出し元の値だけを渡します（`given`）。渡した関数は、受け取った値を残す（`keeps`）か、自分のローカル変数の借用を渡す（`lendsOwn`）か、読むだけです。
今の規則 `now` は、関数値が作った値を考えないので、どの組み合わせも受理します（`now_unsafe` は本文の A、`now_unsafe_mirrored` は B、`now_unsafe_captured` は C）。
直した規則 `fixed` は、モジュールにある同じ型の関数値を調べます。受理する呼び出しは、その型のどの関数値が実行されても、解放した値を残しません（`fixed_sound`）。A と B の規則は、どちらも必要です（`both_needed`）。C では、関数値を作る所で両方の本体が見えるので、誤った組み合わせだけを拒否します（`made_exact`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 本体の見えない関数値（レコードのフィールドなど）を、関数を引数にして呼ぶプログラムと、検査の規則 `apply_opaque`。
行番号は、HEAD `53d32133` の `src/ownership/checker_body.rs` のもの。 -/

/-- 本体の見えない関数値が、受け取った関数 `use` をどう呼ぶか。 -/
inductive Hidden
  | lends       -- `\use -> { let page = numbers 10; use (ref page[0]) }`。自分のローカル変数の借用を渡す
  | keeper      -- `\work -> work (\price -> keep seen price)`。受け取った値を `seen` に残す関数を渡す
  | given       -- 呼び出し元から来た値だけを渡す
  deriving DecidableEq
/-- 呼び出しに渡した、本体の見える関数。 -/
inductive Callback
  | keeps       -- `\price -> keep rseen price`。受け取った値を `seen` に残す
  | lendsOwn    -- `\later -> { let page = numbers 10; later (ref page[0]) }`
  | reads       -- 受け取った値を読むか、呼び出し元の値で呼ぶだけ
  deriving DecidableEq

/-! ### 実行 -/

/-- 値の持ち主。`callee` は、呼び出しの中で作り、戻るときに解放するローカル変数。 -/
inductive Owner | caller | callee deriving DecidableEq
/-- 呼び出しの後に `seen` に残る借用の持ち主。 -/
def stored : Hidden → Callback → Option Owner
  | .lends, .keeps => some .callee
  | .keeper, .lendsOwn => some .callee
  | .given, .keeps => some .caller
  | .keeper, .reads => some .caller
  | _, _ => none
/-- 呼び出しから戻った後で `seen` を読む。`callee` の値は、もう解放されている。 -/
def readSeen (h : Hidden) (c : Callback) : Option Unit := if stored h c = some .callee then none else some ()

/-! ### 検査。検査に見えるのは、関数値の型 `ty`、渡した関数 `c`、モジュールにあるすべての関数値の型と本体 `m` だけ -/

abbrev Module := List (Nat × Hidden)
/-- 型 `ty` の関数値の中に、`h` をするものがあるか（`CallFacts::sink_types` と同じ、型ごとの集合）。 -/
def may (m : Module) (ty : Nat) (h : Hidden) : Bool := m.contains (ty, h)

inductive Rule | now | fixed deriving DecidableEq
/-- `apply_opaque`（6660-6850 行）が今調べるのは、引数と環境が持つ借用の行き先だけ。呼び出された関数の中で作った値は、
引数にも環境にもないので、どの検査にも現れない。直した規則は、渡した関数が、見えない関数の中でどう呼ばれうるかも調べる。 -/
def accepts (r : Rule) (m : Module) (ty : Nat) (c : Callback) : Bool :=
  r = .now || !((c = .keeps && may m ty .lends) || (c = .lendsOwn && may m ty .keeper))

/-- 「現状」のプログラム: `h.with_page (\price -> keep rseen price)`。今の規則は受理する。 -/
theorem now_unsafe : accepts .now [(0, .lends)] 0 .keeps ∧ readSeen .lends .keeps = none := by decide
/-- 貸す側と残す側を入れ替えた形: `d.open_day (\later -> { let page = ..; later (ref page[0]) })`。 -/
theorem now_unsafe_mirrored : accepts .now [(0, .keeper)] 0 .lendsOwn ∧ readSeen .keeper .lendsOwn = none := by decide

/-- 直した規則で受理する呼び出しは、その型の関数値のどれが実行されても、解放した値を `seen` に残さない。 -/
theorem fixed_sound (m : Module) (ty : Nat) (h : Hidden) (c : Callback) (known : (ty, h) ∈ m)
    (ok : accepts .fixed m ty c = true) : readSeen h c = some () := by
  cases h <;> cases c <;> simp_all [accepts, may, readSeen, stored]
/-- 受け取った値を読むだけの関数は、どのモジュールでも受理されたまま。 -/
theorem fixed_reads (m : Module) (ty : Nat) : accepts .fixed m ty .reads = true := by simp [accepts]
/-- その型の関数値が、自分の値を貸さないモジュールでは、値を残す関数も受理されたまま。 -/
theorem fixed_keeps (m : Module) (ty : Nat) (h : (ty, Hidden.lends) ∉ m) : accepts .fixed m ty .keeps = true := by
  simp [accepts, may, h]
/-- 片方の規則だけでは足りない。 -/
theorem both_needed : (∃ m ty, accepts .fixed m ty .keeps = false) ∧ (∃ m ty, accepts .fixed m ty .lendsOwn = false) :=
  ⟨⟨[(0, .lends)], 0, by decide⟩, ⟨[(0, .keeper)], 0, by decide⟩⟩

/-! ### C. 渡した関数を、呼び出しの引数ではなく、関数値を作るときに捕捉する（`later (\price -> keep rseen price)` と `job.go ()`） -/

/-- `job.go ()` には関数の引数がないので、呼ぶ所の規則 `accepts` では調べられない。直した規則は、関数値を作る所で調べる。
そこでは、関数値の本体 `h` と、捕捉した関数 `c` の両方が見える。 -/
def acceptsMade (r : Rule) (h : Hidden) (c : Callback) : Bool :=
  r = .now || !((c = .keeps && h = .lends) || (c = .lendsOwn && h = .keeper))
theorem now_unsafe_captured : acceptsMade .now .lends .keeps ∧ readSeen .lends .keeps = none := by decide
/-- 型の集合を使わないので、拒否するのは、解放した値を読む組み合わせだけ。 -/
theorem made_exact (h : Hidden) (c : Callback) : acceptsMade .fixed h c = (readSeen h c).isSome := by
  cases h <;> cases c <;> decide
```
