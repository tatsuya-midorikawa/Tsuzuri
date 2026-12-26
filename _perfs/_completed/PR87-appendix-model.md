# PR87 付録: 参照外しが作る借用の数と、まとめる規則のモデル

[PR87.md](PR87-borrow-checker-duplicate-loans.md) の原因 1 と「進め方」1・2 を、Lean 4 で書いた最小のモデルです。行番号は、HEAD `53d32133` の `src/ownership/checker_body.rs` のものです。
モデルの借用は、場所と、経路にある排他の借用の番号だけを持ちます。印（`view` など）と `active` の時間は入れていません。

```lean
/-- 1 つの借用。`place` は借りている場所、`excl` はそこまでの経路にある排他の借用の番号。 -/
structure Loan where
  place : Nat
  excl : List Nat
deriving DecidableEq

/-- 今の規則（src/ownership/checker_body.rs:2475）: `deref r` は、`r` が持つ借用 1 つごとに場所を 1 つ返し、
    それを借りるたびに新しい借用が 1 つできる（:10842）。 -/
def today (r : List Loan) : List Loan := r

/-- 直した規則: 場所と `excl` が同じ借用を 1 つにまとめる。`keys` は、プログラムに現れる組の一覧。 -/
def merged (keys r : List Loan) : List Loan := keys.filter (r.contains ·)

/-- `longer a b` の結果は、両方の引数の借用を持つ（仕様「関数の結果が持つ借用」）。 -/
def call (reborrow : List Loan → List Loan) (a b : List Loan) : List Loan := reborrow a ++ reborrow b

/-- `r(k+2) = longer r(k) r(k+1)` を `n` 回続けた後の、最後の 2 つの参照 -/
def chain (reborrow : List Loan → List Loan) (a b : List Loan) : Nat → List Loan × List Loan
  | 0 => (a, b)
  | n + 1 => let (x, y) := chain reborrow a b n; (y, call reborrow x y)

/-- `r(k+1) = longer r(k) r(k)` -/
def same (reborrow : List Loan → List Loan) (a : List Loan) : Nat → List Loan
  | 0 => a
  | n + 1 => call reborrow (same reborrow a n) (same reborrow a n)

def pa : List Loan := [⟨0, []⟩]
def pb : List Loan := [⟨1, []⟩]

/-- 今の規則では、呼び出し 1 回ごとに借用が 2 倍になる。 -/
theorem same_doubles (a : List Loan) (n : Nat) : (same today a n).length = 2 ^ n * a.length := by
  induction n with
  | zero => simp [same]
  | succ n ih =>
    simp only [same, call, today, List.length_append] at ih ⊢
    rw [ih, Nat.pow_succ, Nat.mul_right_comm]; omega

/-- 今の規則での、再現プログラムの連鎖（フィボナッチ数）。場所は 2 つしかない。 -/
theorem chain_grows :
    [2, 4, 6, 8, 10].map (fun n => (chain today pa pb n).2.length) = [3, 8, 21, 55, 144] := by decide

/-- 直した規則では、呼び出しを何回続けても、結果の借用は `keys` の 2 倍を超えない。 -/
theorem merged_bounded (keys a b : List Loan) : (call (merged keys) a b).length ≤ 2 * keys.length := by
  have ha := List.length_filter_le (a.contains ·) keys
  have hb := List.length_filter_le (b.contains ·) keys
  simp only [call, merged, List.length_append]
  omega

/-- 共有の読み取りの検査（:1990〜1996）: 生きている排他の借用 `(番号, 場所)` が同じ場所を指し、経路になければ `E1014`。 -/
def conflict (active : List (Nat × Nat)) (l : Loan) : Bool :=
  active.any fun x => x.2 == l.place && !l.excl.contains x.1

/-- まとめても、検査の結果は変わらない。 -/
theorem same_verdict (keys r : List Loan) (active : List (Nat × Nat)) (h : ∀ l ∈ r, l ∈ keys) :
    (merged keys r).any (conflict active) = r.any (conflict active) := by
  rw [Bool.eq_iff_iff]
  simp only [merged, List.any_eq_true, List.mem_filter, List.contains_iff_mem]
  constructor
  · rintro ⟨l, ⟨_, hr⟩, hc⟩; exact ⟨l, hr, hc⟩
  · rintro ⟨l, hr, hc⟩; exact ⟨l, ⟨h l hr, hr⟩, hc⟩

/-- 場所だけでまとめて `excl` を合わせると、`E1014` になるはずの競合が消える形がある。 -/
def byPlace (r : List Loan) : Loan := ⟨0, r.flatMap (·.excl)⟩
theorem place_only_is_wrong :
    let r : List Loan := [⟨0, [7]⟩, ⟨0, [8]⟩]
    let active := [(7, 0), (8, 0)]
    r.any (conflict active) = true ∧ conflict active (byPlace r) = false := by decide
```

- `same_doubles` と `chain_grows` は、場所が 1 つか 2 つでも、今の規則で借用が増え続けることを示します。
- `merged_bounded` は、直した規則で、1 回の呼び出しの結果の借用が `keys` の 2 倍以下になることを示します。引数がどれだけ借用を持っていても成り立つので、呼び出しを続けても増えません。
- `same_verdict` は、共有の読み取りの検査の結果が変わらないことを、`place_only_is_wrong` は、`excl` を比べずに場所だけでまとめると競合を見逃すことを示します。
