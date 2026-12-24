# GD65 付録: パターンが取り出す Copy の値を、複製せずにポインターで済ませる判断のモデル

所有者を 2 つ（`jobs` と `key`）、パターンを 3 種類（ビュー、アクティブパターンの結果、Copy の部分）にして、プログラムが読む値を求めます。
言語の規則では、Copy の部分はパターンが成立したときに複製されます。今の判断 `today` は、照合する式の始まりにある変数が変わらなければ、複製の代わりにポインターを使います。直した判断 `repaired` は、部分が置かれている場所の所有者が変わらないときだけ、ポインターを使います（GD65 の「進め方」1 の `origins` をたどった先が、この所有者です）。
今の判断では、A の形（`two_patterns`）と B の形（`recognizer`）が、複製したときと違う値を読みます。パターンが 1 段の `one_pattern` は正しい値を読みます。パターンが 3 つまでの 472 個のプログラムのうち、今の判断で違う値を読むものは 95 個あり、直した判断では 1 つもありません（`repaired_reads_the_copy`）。
C は借用検査の別の誤りなので、このモデルには入っていません。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! パターンが値から取り出す Copy の部分。言語の規則では、パターンが成立したときに複製する。コンパイラは、
アームが元の場所を変えないと判断すると、複製せずに元の場所へのポインターを使う（PR56）。判断は
`src/last_use.rs` を写したもので、行番号は HEAD `53d32133` のもの。 -/

/-- 変数。`0` と `1` は値の所有者（`jobs` と `key`）。パターンは、束縛する順に `2`、`3`、… を使う。 -/
abbrev Name := Nat

inductive Step
  | view (of : Name)          -- `let { spec } = jobs[0]`: Copy ではないので、`jobs` の中を指すビュー
  | recognize (table : Name)  -- `match key with | Row (ref table) row`: `row` は `table` の中を指す
  | part (of : Name)          -- `let { args } = spec`: Copy の部分
  | change (owner : Name)     -- `jobs[0] = …`、または `jobs` を消費する呼び出し
  | read (x : Name)
  deriving DecidableEq

/-- パターンが束縛した変数。 -/
structure Bound where
  owner : Name                -- 読む場所の所有者
  matched : Name              -- この変数を分解する `match` で、今の判断が調べる変数
  copy : Option Nat := none   -- パターンが複製した値。`none` ならポインターのまま

def look (names : List Bound) (x : Name) : Bound :=
  if x < 2 then { owner := x, matched := x } else names.getD (x - 2) { owner := x, matched := x }

/-- `scrutinee_is_stable_for_arm`（1713〜1777 行）: アームの残りが、変数 `v` を変えない。 -/
def unchanged (v : Name) (arm : List Step) : Bool := arm.all (· ≠ .change v)

/-- `b` の部分をポインターのまま使うために、変わらないことを確かめる変数。 -/
abbrev Rule := Bound → Name
/-- 今の判断: 照合する式の始まりにある変数（1896〜1906 行、1771〜1773 行）。 -/
def today : Rule := (·.matched)
/-- 直した判断: 部分が置かれている場所の所有者。 -/
def repaired : Rule := (·.owner)

/-- プログラムが読む値の列。`mem` は所有者の中身で、変えるたびに 1 増える。`rule` が `none` のときは、
すべての Copy の部分を複製する（言語の規則）。 -/
def run (rule : Option Rule) : List Bound → (Name → Nat) → List Step → List Nat
  | _, _, [] => []
  | names, mem, .view y :: arm =>
      run rule (names ++ [{ owner := (look names y).owner, matched := names.length + 2 }]) mem arm
  | names, mem, .recognize table :: arm =>
      run rule (names ++ [{ owner := (look names table).owner, matched := 1 }]) mem arm
  | names, mem, .part y :: arm =>
      let b := look names y
      let pointer := rule.any fun rule => unchanged (rule b) arm
      let copy := if pointer then none else some (mem b.owner)
      run rule (names ++ [{ owner := b.owner, matched := names.length + 2, copy }]) mem arm
  | names, mem, .change v :: arm => run rule names (fun w => if w = v then mem w + 1 else mem w) arm
  | names, mem, .read x :: arm =>
      let b := look names x
      b.copy.getD (mem b.owner) :: run rule names mem arm

def values (rule : Option Rule) : List Step → List Nat := run rule [] (fun _ => 0)

/-! ### 結果 -/

/-- `let { args } = jobs[0]`、`jobs[0] = …`、`args`: アームが `jobs` を変えるので、`args` は複製される。 -/
theorem one_pattern : values today [.part 0, .change 0, .read 2] = [0] := by decide

/-- A。`let { spec } = jobs[0]`、`let { args } = spec`、`jobs[0] = …`、`args`: アームは `spec` を変えない
ので、`args` は `jobs[0]` の中を指したままになり、変えた後の値（か解放済みのメモリ）を読む。 -/
theorem two_patterns : values none [.view 0, .part 2, .change 0, .read 3] = [0] ∧
    values today [.view 0, .part 2, .change 0, .read 3] = [1] := by decide

/-- B。`match key with | Row (ref table) ({ ports }) -> table = …; ports`: アームは `key` を変えない。 -/
theorem recognizer : values none [.recognize 0, .part 2, .change 0, .read 3] = [0] ∧
    values today [.recognize 0, .part 2, .change 0, .read 3] = [1] := by decide

/-- 変数 `0`〜`n + 1` のどれかに当てるパターン。 -/
def patterns (n : Nat) : List Step :=
  (List.range (n + 2)).flatMap fun x => [.view x, .recognize x, .part x]

/-- パターンが 2 つまで、Copy の部分を取り出すパターン、所有者の変更、取り出した部分の読み取り。Copy の値は
元の場所の借用を持たないので、借用検査はどれも受理する。 -/
def programs : List (List Step) :=
  let last (n : Nat) (before : List Step) := (List.range (n + 2)).flatMap fun x =>
    [0, 1].map fun owner => before ++ [.part x, .change owner, .read (n + 2)]
  last 0 [] ++ (patterns 0).flatMap fun a => last 1 [a] ++
    (patterns 1).flatMap fun b => last 2 [a, b]

set_option maxRecDepth 100000 in
/-- 所有者を調べる判断では、どのプログラムも、複製したときと同じ値を読む。 -/
theorem repaired_reads_the_copy : ∀ program ∈ programs,
    values repaired program = values none program := by decide
```
