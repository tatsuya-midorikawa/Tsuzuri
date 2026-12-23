# GC54 付録: リンクの検査と読み込みの間の置き換えのモデル

ルートの下の `d/f.tz` を、検査・読み込み・（直した規則の）開いた後の検査の 3 つの瞬間のツリーで表します。別のプロセスは、瞬間ごとに `d` と `f.tz` を自由にリンクへ替えられます。
`now_reads_outside` が反例です。`fixed_last_component` は、`d` が置き換えられない限り、直した規則が外のファイルを返さないことを、すべての組み合わせで示します。`fixed_directory_remains` は、`d` の置き換えが残ること（D1）を示します。

```lean
/-
検査と読み込みの間の置き換え（src/mcp/path.rs:38-48 と src/driver.rs:3100-3165）。
ルートの下の `d/f.tz` を考える。別のプロセスは、`d` と `f.tz` を、本物とルートの外へのリンクとの間で、
システムコールの間ごとに自由に入れ替える。
-/
/-- 1 つのシステムコールの瞬間のファイルツリー。`true` は、ルートの外へのリンク。 -/
structure Tree where
  dirLink : Bool
  fileLink : Bool
deriving DecidableEq, BEq

inductive Inode | inside | outside
deriving DecidableEq, BEq

def Tree.all : List Tree := [⟨false, false⟩, ⟨false, true⟩, ⟨true, false⟩, ⟨true, true⟩]

/-- `File::open("d/f.tz")`: 途中と最後のリンクをたどる。 -/
def openFile (t : Tree) : Inode := if t.dirLink || t.fileLink then .outside else .inside

/-- `symlink_metadata("d/f.tz")`: 途中のリンクだけをたどる。`none` は、最後がリンク。
    `d` がリンクなら、その先の `f.tz`（外の通常ファイル）が見える。 -/
def lstat (t : Tree) : Option Inode :=
  if t.dirLink then some .outside else if t.fileLink then none else some .inside

/-- `resolve_path` と `collect_sources` の検査: `d` も `f.tz` もリンクでない。 -/
def noLink (t : Tree) : Bool := !t.dirLink && !t.fileLink

/-- 今の規則: 時刻 `t0` に検査し、`t1` に開く。 -/
def now (t0 t1 : Tree) : Option Inode := if noLink t0 then some (openFile t1) else none

/-- 直した規則: 開いた後の `t2` に、同じ名前の `lstat` が、開いたファイルと同じ inode であることを確かめる。 -/
def fixed (t0 t1 t2 : Tree) : Option Inode :=
  if noLink t0 && lstat t2 == some (openFile t1) then some (openFile t1) else none

/-- 反例: 検査の後で `f.tz` がリンクになると、外のファイルが読まれる。 -/
theorem now_reads_outside : now ⟨false, false⟩ ⟨false, true⟩ = some .outside := by decide

/-- `d` が置き換えられなければ、`f.tz` がどの順に置き換えられても、直した規則は外のファイルを返さない。 -/
theorem fixed_last_component : ∀ t0 ∈ Tree.all, ∀ t1 ∈ Tree.all, ∀ t2 ∈ Tree.all,
    t1.dirLink = false → t2.dirLink = false → fixed t0 t1 t2 ≠ some .outside := by decide

/-- ツリーが変わらなければ、直した規則は、今と同じファイルを受理する。 -/
theorem fixed_accepts : ∀ t ∈ Tree.all, fixed t t t = now t t := by decide

/-- 残る場合: 検査の後で `d` がリンクになったままなら、外のファイルが読まれる。 -/
theorem fixed_directory_remains :
    fixed ⟨false, false⟩ ⟨true, false⟩ ⟨true, false⟩ = some .outside := by decide
```
