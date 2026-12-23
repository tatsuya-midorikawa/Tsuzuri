# GC08 付録: 重複キーとコロンの誤りの、どちらを返すかのモデル

1 つの object のメンバーの列で、`Json.parse`（`tree`）と `Json.decode_utf8`（`stream`）が返す誤りを並べて定義します。本文の A だけを扱い、B（CBOR）は含みません。
`{"a":1,"a"}` に当たる列で、`tree` は重複キーを、`stream` は後ろのコロンの誤りを返します（`counterexample`）。キーを比較してからコロンを読む規則 `fixed` は、すべての列で `tree` と一致し（`repaired`）、重複キーがなければ今と同じ結果を返します（`unchanged`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 1 つの object のメンバーを順に読む 2 つのパーサ。行番号は HEAD `53d32133` の `std/Json.tz` のもの。
`i` 番目からのメンバーは、キー（位置 `i`）・コロン（`i + 1`）・値（`i + 2`）・区切り（`i + 3`）の 4 トークンとする。 -/

structure Member where
  key : Nat
  colon : Bool   -- キーの後ろに `:` がある
  value : Bool   -- 値が正しい

inductive Kind | syntaxError | duplicateKey deriving DecidableEq
abbrev Problem := Option (Kind × Nat)   -- 誤りの種類と位置。`none` は受理

/-- 仕様（`docs/language/05-control-and-expressions.md` の「Json」）:
「一つの入力に複数の誤りがあれば、いちばん前のものを返します。」 -/
def earlier : Problem → Problem → Problem
  | none, p => p
  | d, none => d
  | some d, some p => if d.2 < p.2 then some d else some p

/-- `parse_object`（300 行）: 誤りで止まるまでに読んだキー（コロンより前に記録する。323 行）と、止めた誤り。 -/
def scan : List Member → Nat → List (Nat × Nat) × Problem
  | [], _ => ([], none)
  | m :: rest, i =>
    if !m.colon then ([(m.key, i)], some (.syntaxError, i + 1))
    else if !m.value then ([(m.key, i)], some (.syntaxError, i + 2))
    else ((m.key, i) :: (scan rest (i + 4)).1, (scan rest (i + 4)).2)

def firstDuplicate (seen : List Nat) : List (Nat × Nat) → Problem
  | [] => none
  | (k, i) :: rest => if k ∈ seen then some (.duplicateKey, i) else firstDuplicate (k :: seen) rest

/-- `Json.parse`: `object_failure`（239 行）が、重複キーと止めた誤りの前のほうを返す。 -/
def tree (ms : List Member) : Problem := earlier (firstDuplicate [] (scan ms 0).1) (scan ms 0).2

/-- `Json.decode_utf8`: `next_token`（3590 行）がコロンの誤りだけを返すので、キーの比較まで進まない。 -/
def stream (seen : List Nat) : List Member → Nat → Problem
  | [], _ => none
  | m :: rest, i =>
    if !m.colon then some (.syntaxError, i + 1)
    else if m.key ∈ seen then some (.duplicateKey, i)
    else if !m.value then some (.syntaxError, i + 2)
    else stream (m.key :: seen) rest (i + 4)

/-- 直した規則: キーを比較してからコロンを読む。 -/
def fixed (seen : List Nat) : List Member → Nat → Problem
  | [], _ => none
  | m :: rest, i =>
    if m.key ∈ seen then some (.duplicateKey, i)
    else if !m.colon then some (.syntaxError, i + 1)
    else if !m.value then some (.syntaxError, i + 2)
    else fixed (m.key :: seen) rest (i + 4)

/-- `{"a":1,"a"}`。 -/
def noColon : List Member := [⟨0, true, true⟩, ⟨0, false, true⟩]

theorem counterexample :
    tree noColon = some (.duplicateKey, 4) ∧ stream [] noColon 0 = some (.syntaxError, 5) := by decide

theorem behind (ms : List Member) : ∀ i p, (scan ms i).2 = some p → i < p.2 := by
  induction ms with
  | nil => simp [scan]
  | cons m rest ih => intro i p; grind [scan]

theorem fixed_eq (ms : List Member) : ∀ seen i,
    fixed seen ms i = earlier (firstDuplicate seen (scan ms i).1) (scan ms i).2 := by
  induction ms with
  | nil => simp [fixed, scan, firstDuplicate, earlier]
  | cons m rest ih =>
    intro seen i
    have after := behind rest (i + 4)
    cases h : (scan rest (i + 4)).2 <;> grind [fixed, scan, firstDuplicate, earlier]

/-- 直した規則は、すべてのメンバーの列で `Json.parse` と同じ誤りを返す。 -/
theorem repaired (ms : List Member) : fixed [] ms 0 = tree ms := fixed_eq ms [] 0

/-- 重複キーがなければ、直した規則は今と同じ結果を返す。 -/
theorem unchanged (ms : List Member) : ∀ seen i, (ms.map (·.key)).Nodup → (∀ m ∈ ms, m.key ∉ seen) →
    fixed seen ms i = stream seen ms i := by
  induction ms with
  | nil => simp [fixed, stream]
  | cons m rest ih => intro seen i; grind [fixed, stream]
```
