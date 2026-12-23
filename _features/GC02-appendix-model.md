# GC02 付録: 出力先を取り合うビルドと利用者の、手順の順序のモデル

[GC02.md](GC02-app-bundle-publication-deletes-or-refuses-existing-output.md) の A の反例と、「進め方」1 の規則のモデルです。`Rule.current` が今の手順、`Rule.fixed` が直した手順です。範囲は、出力 1 つ、ビルド 2 つ、利用者の操作 1 回です。
`rename` は 1 回で終わる操作とし、空でないディレクトリへの `rename` は失敗するものとしています。退避したものを確かめて戻す操作は、1 つの手順にまとめています。戻す前に別のものが出力先に現れた場合は、実装では一時ディレクトリを残します。

```lean
/- 出力先 1 つに対する `publish`（src/app_bundle.rs:1000-1051）と、その直前の `Outputs::check`（1231-1239）の手順。
   ほかのビルドと利用者が、手順の間に出力先を変える。 -/
inductive Thing | ours | foreign          -- 今回の bundle_id のバンドル、または別の何か（利用者のディレクトリなど）
  deriving DecidableEq, Repr

/-- `lost`: ビルドが、一時ディレクトリと一緒に消したもの。 -/
structure World where
  output : Option Thing
  lost : List Thing := []
  deriving DecidableEq, Repr

inductive Rule | current | fixed
  deriving DecidableEq

structure Build where
  pc : Nat := 0                           -- 0 検査、1 退避、2 配置、3 復元、4 終了
  previous : Bool := false
  backup : Option Thing := none
  ok : Bool := false
  deriving DecidableEq, Repr

/-- ビルドの 1 手順。 -/
def step (rule : Rule) (w : World) (b : Build) : World × Build :=
  match b.pc with
  | 0 => match w.output with              -- Outputs::check
    | none => (w, { b with pc := 1 })
    | some .ours => (w, { b with pc := 1, previous := true })
    | some .foreign => (w, { b with pc := 4 })                       -- E2003
  | 1 =>                                  -- 1009-1011 行: rename(output, previous-0)
    if !b.previous then (w, { b with pc := 2 })
    else match w.output with
      | none => (w, { b with pc := 4 })
      | some t =>
        if rule = .fixed && t = .foreign then (w, { b with pc := 4 }) -- 退避したものを確かめて戻す
        else ({ w with output := none }, { b with pc := 2, backup := some t })
  | 2 => match w.output with              -- 1012 行: rename(staged, output)
    | none => ({ w with output := some .ours, lost := w.lost ++ (b.backup.toList.filter (· = .foreign)) },
               { b with pc := 4, ok := true })
    | some _ => (w, { b with pc := 3 })                              -- Directory not empty
  | 3 =>                                  -- 1024-1034 行: discarded-0 へ移し、previous-0 を戻す
    let w := if rule = .fixed then w      -- 自分が配置していないので、移さない
             else { output := none, lost := w.lost ++ w.output.toList }
    (if b.previous && w.output = none then { w with output := b.backup } else w, { b with pc := 4 })
  | _ => (w, b)

/-- 手順の並び。`a`・`b` は 2 つのビルド、`user` は、空いている出力先にディレクトリを作る利用者。 -/
inductive Actor | a | b | user
  deriving DecidableEq, Repr

def run (rule : Rule) : List Actor → World → Build → Build → World × Build × Build
  | [], w, a, b => (w, a, b)
  | .a :: rest, w, a, b => let (w, a) := step rule w a; run rule rest w a b
  | .b :: rest, w, a, b => let (w, b) := step rule w b; run rule rest w a b
  | .user :: rest, w, a, b => run rule rest { w with output := w.output.or (some .foreign) } a b

/-- 反例 1: 検査の後に利用者が作ったディレクトリを、失敗したビルドが消す。 -/
theorem deletes_the_directory_of_the_user :
    run .current [.a, .a, .user, .a, .a] { output := none } {} {} =
      ({ output := none, lost := [.foreign] }, { pc := 4 }, {}) := by decide

/-- 反例 2: ビルド `a` は成功したのに、失敗した `b` が `a` のバンドルを消し、出力先に何も残らない。 -/
theorem deletes_the_bundle_of_another_build :
    run .current [.a, .b, .a, .b, .a, .b, .b] { output := none } {} {} =
      ({ output := none, lost := [.ours] }, { pc := 4, ok := true }, { pc := 4 }) := by decide

/-- `a` を `m` 手順、`b` を `n` 手順、`user` を `u` 回含むすべての並び（`fuel` は全体の長さ）。 -/
def schedules : (fuel m n u : Nat) → List (List Actor)
  | 0, _, _, _ => [[]]
  | fuel + 1, m, n, u =>
    (if m > 0 then (schedules fuel (m - 1) n u).map (.a :: ·) else []) ++
    (if n > 0 then (schedules fuel m (n - 1) u).map (.b :: ·) else []) ++
    (if u > 0 then (schedules fuel m n (u - 1)).map (.user :: ·) else [])

def all : List (List Actor) := schedules 9 4 4 1

/-- 何も消されず、成功したビルドがあれば、出力先に何かがある。 -/
def safe (rule : Rule) (start : Option Thing) (order : List Actor) : Bool :=
  let (w, a, b) := run rule order { output := start } {} {}
  w.lost = [] && (!(a.ok || b.ok) || w.output != none)

/-- 630 通りの並びのうち、`safe` でないものの数。 -/
def bad (rule : Rule) (start : Option Thing) : Nat := (all.filter (!safe rule start ·)).length

theorem counts : all.length = 630 ∧ bad .current none = 512 ∧ bad .current (some .ours) = 302 := by
  decide +kernel

/-- 直した規則では、2 つのビルドと利用者 1 人のどの並びでも、何も消えない。 -/
theorem fixed_is_safe : ∀ start ∈ [none, some Thing.ours, some Thing.foreign], bad .fixed start = 0 := by
  decide +kernel
```
