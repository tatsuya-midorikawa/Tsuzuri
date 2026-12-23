# GC23 付録: 空きブロックを見送る規則と、回数とともに増える空きブロックのモデル

`src/runtime/heap-wasm.ll` の、528 バイトを超える空きブロックの探索と、解放のときの結合だけを写したモデルです。ブロックは番地の低い順の列で、大きさは 16 バイトのヘッダーを含みます。行番号は HEAD `53d32133` のものです。
`round` は、GC23 の再現プログラムの 1 回分です。今の規則 `now` では、80,320 バイトの空きブロックが 1 回ごとに 1 個増えます（`now_adds_a_hole_every_round`）。「進め方」1 の規則 `limited` では、2 個を超えません（`limited_stays_at_two_holes`）。
`layers` は、「進め方」1 の `layers` の 1 回分です。見送るのを 1 回の探索で 1 個までにする規則 `one` では、3 回目の途中でヒープが 16 MiB を超えます（`one_breaks_layers`）。実際のモジュールでは、ヒープの前に 1 MiB のスタックがあるので、2 回目で中断します。`limited` では、残すブロックの分だけしか増えません（`limited_keeps_layers`）。
528 バイト以下の空きブロックのリスト、`@tz.heap.fast`、線形メモリの上限は、この 2 つのプログラムの空きブロックの増え方に関わらないので省きました。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
set_option maxRecDepth 20000

/-- ヒープのブロック。`owner = 0` は空き。`size` は 16 バイトのヘッダーを含む -/
structure Block where
  owner : Nat
  size : Nat
deriving DecidableEq

/-- `blocks` は番地の低い順で、最後のブロックの後がヒープの終端。`largest` は `@tz.heap.largest`、
`skipped` はチケットの「進め方」1 で足す `@tz.heap.skipped` -/
structure Heap where
  blocks : List Block := []
  largest : Nat := 0
  skipped : Nat := 0

/-- `now` は HEAD の規則。`one` は 1 回の探索で見送るのを 1 個までにする規則。`limited` は「進め方」1 の規則 -/
inductive Rule | now | one | limited
deriving DecidableEq

/-- 417-424 行の `%keep`: 切ると余りが 64 KiB 以上かつ要求の 4 倍以上で、大きさが最近の最大の要求の 2 倍以下 -/
def wasteful (largest needed capacity : Nat) : Bool :=
  let rest := capacity - needed
  decide (65536 ≤ rest) && decide (needed ≤ rest / 4) && decide (capacity / 2 ≤ largest)

/-- 探索の結果: 見送らない空きブロックを切る、見送った空きブロックを切る、終端に置く -/
inductive Choice | cut (index : Nat) | cutHeld (index : Nat) | top (passed : Bool)

/-- 394-430 行: 番地の低い順に探す。`held` は最初に見送った空きブロックの位置 -/
def choose (rule : Rule) (h : Heap) (needed : Nat) : Option Nat → Nat → List Block → Choice
  | held, _, [] => .top held.isSome
  | held, i, b :: rest =>
    if b.owner = 0 ∧ needed ≤ b.size then
      if wasteful h.largest needed b.size then
        match held, rule with
        | none, _ => choose rule h needed (some i) (i + 1) rest
        | some _, .now => choose rule h needed held (i + 1) rest
        | some _, .one => .cut i
        | some first, .limited =>
          if h.skipped + needed ≤ 16384 then choose rule h needed held (i + 1) rest else .cutHeld first
      else .cut i
    else choose rule h needed held (i + 1) rest

/-- `index` 番目の空きブロックの前から `needed` バイトを切る（442-446 行、447-451 行） -/
def carve (owner needed : Nat) : Nat → List Block → List Block
  | _, [] => []
  | 0, b :: rest => if b.size = needed then ⟨owner, needed⟩ :: rest else ⟨owner, needed⟩ :: ⟨0, b.size - needed⟩ :: rest
  | i + 1, b :: rest => b :: carve owner needed i rest

def alloc (rule : Rule) (owner needed : Nat) (old : Heap) : Heap :=
  let h := { old with largest := max needed (old.largest - old.largest / 64) }   -- 385-392 行
  match choose rule h needed none 0 h.blocks with
  | .cut i => { h with blocks := carve owner needed i h.blocks, skipped := if 65536 ≤ needed then 0 else h.skipped }
  | .cutHeld i => { h with blocks := carve owner needed i h.blocks }
  | .top passed =>   -- 431-441 行、462-472 行
    let count := (passed || h.blocks.any (·.owner = 0)) && decide (h.skipped ≤ 16384)
    { h with blocks := h.blocks ++ [⟨owner, needed⟩], skipped := if count then h.skipped + needed else h.skipped }

/-- 隣の空きブロックと 1 つにし、終端に接する空きブロックは終端へ返す（229-272 行） -/
def join (b : Block) : List Block → List Block
  | [] => if b.owner = 0 then [] else [b]
  | next :: rest =>
    if b.owner = 0 ∧ next.owner = 0 then ⟨0, b.size + next.size⟩ :: rest else b :: next :: rest

/-- `owner` のブロックを全部解放する -/
def release (owner : Nat) (h : Heap) : Heap :=
  { h with blocks := h.blocks.foldr (fun b => join (if b.owner = owner then ⟨0, b.size⟩ else b)) [] }

def times (n : Nat) (f : Heap → Heap) (h : Heap) : Heap := (List.range n).foldl (fun h _ => f h) h

/-- チケットの `rounds` の 1 回分: 4,000 バイト 20 個（所有者 1）、残す 100 バイト（9）、100,000 バイト（2）。
大きさは要求に 31 を足して 16 の倍数に切り下げたもの（17-19 行） -/
def round (rule : Rule) (h : Heap) : Heap :=
  release 1 (release 2 (alloc rule 2 100016 (alloc rule 9 128 (times 20 (alloc rule 1 4016) h))))

def holes (h : Heap) : List Nat := (h.blocks.filter (·.owner = 0)).map (·.size)

/-- 反例: HEAD の規則では、1 回ごとに 80,320 バイトの空きブロックが 1 個増える -/
theorem now_adds_a_hole_every_round :
    ∀ n ∈ List.range 10, holes (times n (round .now) {}) = List.replicate n 80320 := by decide

/-- 「進め方」1 の規則では、何回目でも 2 個以下 -/
theorem limited_stays_at_two_holes :
    ∀ n ∈ List.range 10, (holes (times n (round .limited) {})).length ≤ 2 := by decide

/-- 1 回分の確保: （4,000,000 バイト、残す 100 バイト）を 3 回。`layers` は、そのあと大きいほうを解放する -/
def full (rule : Rule) (h : Heap) : Heap := times 3 (fun h => alloc rule 9 128 (alloc rule 1 4000016 h)) h
def layers (rule : Rule) (h : Heap) : Heap := release 1 (full rule h)

def bytes (h : Heap) : Nat := (h.blocks.map (·.size)).foldl (· + ·) 0

/-- 見送るのを 1 個までにする規則は、4,000,000 バイトの空きブロックを切るので、3 回目の途中で 16 MiB を超える。HEAD の規則は超えない -/
theorem one_breaks_layers :
    bytes (full .now (times 2 (layers .now) {})) = 12001200 ∧
    16777216 < bytes (full .one (times 2 (layers .one) {})) := by decide

/-- 「進め方」1 の規則では、残す 128 バイトの分だけしか増えない -/
theorem limited_keeps_layers :
    ∀ n ∈ List.range 10, bytes (full .limited (times n (layers .limited) {})) = 3 * 4000016 + 384 * (n + 1) := by decide
```
