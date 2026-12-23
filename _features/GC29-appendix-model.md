# GC29 付録: 1 回目の `select` の順を決める乱数のモデル

[GC29.md](GC29-select-first-choice-of-new-tzroutines-is-not-random.md) の `tzr_rand`・種・アームの並べ替えを、64 ビットの計算のまま写したモデルです。
照らし合わせる仕様は、`docs/language/04-computation-and-concurrency.md` の「select」の「有効なアームのうちすぐにできるものから一様乱数で 1 つを選び」です。
今の種では、番地のビット 5〜23 だけが違う G は、2 番目の値の最下位ビットが同じになり、2 つのアームから必ず同じ方を選びます（`neighbours_agree`）。384 バイトおきに並ぶ 1000 個の G を数えると、2 つのアームは 1000 と 0、3 つのアームは 675・0・325 になります（`now_biased`）。
「進め方」1 の種では、どのアームもほぼ同じ回数になります（`fixed_even`）。番地だけを混ぜる種は、同じ番地が使われるたびに同じアームを選びます（`address_only_is_not_enough`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
import Std.Tactic.BVDecide

/-! 新しい tzroutine の 1 回目の `select` が、すぐにできるアームのうちどれを選ぶか。
    元は `src/runtime/tzroutine.c`（HEAD `53d32133`）の `tzr_rand`（929-937）、種（2525）、`tzr_select` の並べ替え（7429-7434）。 -/

/-- xorshift64* の状態の更新 -/
def next (x : BitVec 64) : BitVec 64 :=
  let x := x ^^^ (x >>> 12)
  let x := x ^^^ (x <<< 25)
  x ^^^ (x >>> 27)

/-- `tzr_rand` が状態から作る値 -/
def value (x : BitVec 64) : BitVec 64 := x * 0x2545F4914F6CDD1D#64

/-- 並べ替えの 1 回（`j = r % (i + 1)`、`order[i] = order[j]`、`order[j] = i`） -/
def insert (order : List Nat) (r : Nat) : List Nat :=
  let i := order.length
  let j := r % (i + 1)
  if j = i then order ++ [i] else order.set j i ++ [order.getD j 0]

/-- `n` 個のアームを調べる順。1 回目の `select` は、種から順に `n` 個の値を使う -/
def pollOrder (n : Nat) (seed : BitVec 64) : List Nat :=
  ((List.range n).foldl (fun (s, order) _ => (next s, insert order (value (next s)).toNat)) (seed, [])).2

def seedNow (address : BitVec 64) : BitVec 64 := 0x9E3779B97F4A7C15#64 ^^^ address

/-- アームが 2 つのときに順を決めるのは 2 番目の値の最下位ビットだけで、それは種の 9 個のビットのパリティである -/
theorem second_value_low_bit (s : BitVec 64) :
    (value (next (next s))).getLsbD 0 =
      (s.getLsbD 0 ^^ s.getLsbD 2 ^^ s.getLsbD 4 ^^ s.getLsbD 24 ^^ s.getLsbD 26 ^^ s.getLsbD 28 ^^
        s.getLsbD 41 ^^ s.getLsbD 53 ^^ s.getLsbD 54) := by
  unfold value next; bv_decide

/-- 反例: ビット 5〜23 だけが違う番地（同じ 16 MiB の中に並ぶ G の記録）は、2 番目の値の最下位ビットが必ず同じになる -/
theorem neighbours_agree (a b : BitVec 64) (h : a ||| 0xFFFFE0#64 = b ||| 0xFFFFE0#64) :
    (value (next (next (seedNow a)))).getLsbD 0 = (value (next (next (seedNow b)))).getLsbD 0 := by
  rw [second_value_low_bit, second_value_low_bit]; unfold seedNow; bv_decide

/-- 「進め方」1 の種: 番地と、作るたびに増える番号を splitmix64 の仕上げで混ぜる（0 は 1 にする） -/
def seedFixed (count : Nat) (address : BitVec 64) : BitVec 64 :=
  let x := address + BitVec.ofNat 64 (count + 1) * 0x9E3779B97F4A7C15#64
  let x := (x ^^^ (x >>> 30)) * 0xBF58476D1CE4E5B9#64
  let x := (x ^^^ (x >>> 27)) * 0x94D049BB133111EB#64
  let x := x ^^^ (x >>> 31)
  if x = 0 then 1 else x

/-- 1000 個の G の 1 回目の `select` で、`n` 個のアームのそれぞれが順の先頭になる回数 -/
def firsts (n : Nat) (seed : Nat → BitVec 64) : List Nat :=
  let heads := (List.range 1000).map fun k => (pollOrder n (seed k)).headD 0
  (List.range n).map fun arm => heads.count arm

/-- 384 バイトおきに並ぶ G の番地 -/
def record (k : Nat) : BitVec 64 := 0x7F8A04000000#64 + 384#64 * BitVec.ofNat 64 k

/-- 反例: 今の種では 1000 個すべてが同じアームを選ぶ。3 つのアームでは、先頭になる回数が 2/3・0・1/3 に寄る -/
theorem now_biased :
    firsts 2 (fun k => seedNow (record k)) = [1000, 0] ∧
    firsts 3 (fun k => seedNow (record k)) = [675, 0, 325] := by decide +kernel

/-- 直した種では、どのアームもほぼ同じ回数になる。最後は、終わったスレッドの番地が次のスレッドに使われる場合 -/
theorem fixed_even :
    firsts 2 (fun k => seedFixed k (record k)) = [505, 495] ∧
    firsts 3 (fun k => seedFixed k (record k)) = [334, 341, 325] ∧
    firsts 2 (fun k => seedFixed k (record 0)) = [485, 515] := by decide +kernel

/-- 番地だけを混ぜて番号を足さない種は、同じ番地が使われるたびに同じアームを選ぶ -/
theorem address_only_is_not_enough :
    firsts 2 (fun _ => seedFixed 0 (record 0)) = [0, 1000] := by decide +kernel
```
