# GD38 付録: 名前を書いた本体と省略した本体の、`match!` の後ろの文の展開のモデル

`yield`・`let!`・`match!` だけの小さい言語で、名前を書いた本体の展開 `named` と、名前を省略した本体の今の展開 `bare` を並べて定義します。
チケットの A の `Main.tz` の本体は、同じビルダーで違う値になります（`differs`）。`Bind` と `Combine` の順を入れ替えられるビルダーでは、どの本体でも 2 つの展開の値が等しくなります（`agrees`）。
だから、std の `Maybe`・`Result`・`IO` では違いが見えず、要素ごとに継続を呼ぶリストのビルダーでは見えます（`each_not_associative`）。
直した規則では、利用者のビルダーの本体は、名前を省略しても `named` で展開します。std のビルダーの本体は、`agrees` により値が変わらないので、今の展開のまま残します。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! ビルダー名を省略した本体の `match!` の展開。行番号は HEAD `53d32133` のもの。 -/

/-- 計算式の本体。`rest` が `last` の文は、本体の最後の文。 -/
inductive Body
  | last                                             -- 後ろに文がない
  | yield (n : Int) (rest : Body)                    -- `yield n`
  | letBang (m : List Int) (rest : Int → Body)       -- `let! x = m`。後ろの文は `x` を使える
  | matchBang (m : List Int) (arms : Int → Body) (rest : Body) -- `match! m with | x -> arms`。後ろの文は `x` を使えない

/-- ビルダーの操作（`Delay` のないビルダー）。`C` は計算の値の型。 -/
structure Builder (C : Type) where
  bind : List Int → (Int → C) → C
  yield : Int → C
  combine : C → C → C
  zero : C

/-- 後ろの文があれば `Combine` でつなぐ。`docs/language/04-computation-and-concurrency.md` の「操作と展開規則」の表:
`C1; C2` は `B.Combine C1 (delay(C2))`。 -/
def Builder.next {C} (b : Builder C) (first : C) : Body → C → C
  | .last, _ => first
  | _, rest => b.combine first rest

/-- 名前を書いた本体の展開（`Lowering::block`、src/computation.rs:1016-1018 と 1258-1264）。
「`match!` は、ビルダーの `Bind` 操作に渡される継続クロージャの内部で通常の `match` 式を実行する」ので、`Bind` に渡すのはアームだけ。 -/
def named {C} (b : Builder C) : Body → C
  | .last => b.zero
  | .yield n rest => b.next (b.yield n) rest (named b rest)
  | .letBang m rest => b.bind m fun x => named b (rest x)
  | .matchBang m arms rest => b.next (b.bind m fun x => named b (arms x)) rest (named b rest)

/-- 名前を省略した本体の今の展開（`Lowering::implicit_tail`、src/computation.rs:955-970）。
`match!` の後ろの文も、`Bind` の継続の中に入る。 -/
def bare {C} (b : Builder C) : Body → C
  | .last => b.zero
  | .yield n rest => b.next (b.yield n) rest (bare b rest)
  | .letBang m rest => b.bind m fun x => bare b (rest x)
  | .matchBang m arms rest => b.bind m fun x => b.next (bare b (arms x)) rest (bare b rest)

/-- 要素ごとに継続を呼ぶ、リストのビルダー（チケットの `Each.tc`）。 -/
def each : Builder (List Int) where
  bind m next := m.flatMap next
  yield n := [n]
  combine := (· ++ ·)
  zero := []

/-- チケットの `Main.tz` の本体。 -/
def prices : Body :=
  .matchBang [120, 0] (fun x => .yield (if x = 0 then -1 else x) .last) (.yield 500 .last)

/-- 反例: 同じ本体、同じビルダーで、値が違う。 -/
theorem differs : named each prices = [120, -1, 500] ∧ bare each prices = [120, 500, -1, 500] := by decide

/-- `Bind` と `Combine` の順を入れ替えられるビルダー。std の `Maybe`・`Result`・`IO` はこの法則を満たす。 -/
def Builder.Associative {C} (b : Builder C) : Prop :=
  ∀ m f r, b.combine (b.bind m f) r = b.bind m fun x => b.combine (f x) r

/-- この法則を満たすビルダーでは、どの本体でも 2 つの展開の値が等しい。だから、std のビルダーでは違いが見えない。 -/
theorem agrees {C} (b : Builder C) (h : b.Associative) : ∀ body, bare b body = named b body
  | .last => rfl
  | .yield n rest => by simp [bare, named, agrees b h rest]
  | .letBang m rest => by simp [bare, named, fun x => agrees b h (rest x)]
  | .matchBang m arms rest => by
    simp only [bare, named, fun x => agrees b h (arms x), agrees b h rest]
    cases rest <;> simp [Builder.next, h m]

/-- `each` は、この法則を満たさない。 -/
theorem each_not_associative : ¬ each.Associative := fun h =>
  absurd (h [1, 2] (fun x => [x]) [500]) (by decide)
```
