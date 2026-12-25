# GB89 付録: 残した検査を数えない今の規則の反例と、直した規則がトラップを変えないことの証明

GB89 の A と B で起きる、トラップの検査の順序だけを取り出したモデルです。
今の規則の反例を、計算で確かめます。`now_loses_trap` と `now_moves_trap` は「現状」の A のプログラム 1 と 2、`now_skips_check` は B の `seek` に当たります。
「進め方」2 の表の規則なら、要素数・検査の個数・K の脱出がどんな組み合わせでも、融合しないときと同じ場所でトラップするか、同じように終わります（`fixed_is_source`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 2 回目以降の融合のうち、トラップの検査だけを写したモデル。1 回目の融合は内側の配列を消し、その場所に
検査 `WasmHeapFits(個数)` を残す。P は要素を作るループの本体、K は要素を読むループの本体。
K のほかのトラップは条件 E3 が禁じるので省く。P のトラップは、P から作る 2 つ目の配列の確保より前に起きるものだけを
扱う。行番号は HEAD `53d32133` のもの。 -/

/-- トラップした場所。種類（0 除算、確保サイズ、メモリーの上限）も、場所で決まる。 -/
inductive Site | own | divide | pRow | late | between | kRow
  deriving DecidableEq

/-- 式、1 回の反復、またはループの終わり方。 -/
inductive Out | goOn | brk | ret | trap (site : Site)
  deriving DecidableEq

/-- `a` の次に `b` を評価する。 -/
def seq : Out → Out → Out
  | .goOn, b => b
  | a, _ => a

/-- 反復を順に評価する。`break` はループだけを、`return` は関数を抜ける。 -/
def loop (step : Nat → Out) : List Nat → Out
  | [] => .goOn
  | i :: is => match step i with
    | .goOn => loop step is
    | .brk => .goOn
    | out => out

/-- 消した配列の個数の式。`other f` は、反復 `i` での値が `f i` になる、ほかの式。 -/
inductive Count
  | literal (n : Nat)
  | length (n : Nat)
  | other (value : Nat → Int)

/-- 仕様（`docs/language/05-control-and-expressions.md`「配列・連結リストとレコード」）:
「負の長さの指定、`i64` に収まらない長さ、確保バイト数の整数オーバーフロー、および物理メモリの確保失敗は
安全にトラップします。」大きすぎる個数は、負の個数と同じ検査なので省く。 -/
def check (site : Site) (i : Nat) : Option Count → Out
  | some (.other value) => if value i < 0 then .trap site else .goOn
  | _ => .goOn

structure Pair where
  n : Nat                          -- 要素数
  own : Bool := false              -- P の配列の確保がトラップする
  pZero : Option Nat := none       -- P が 0 で割る反復
  pRow : Option Count := none      -- P の反復ごとに検査する個数
  late : Bool := false             -- P から作る 2 つ目の配列の確保がトラップする
  between : Option Count := none   -- 2 つのループの間の文で検査する個数
  kRow : Option Count := none      -- K の反復ごとに検査する個数
  exit : Option Nat := none        -- K が途中で抜ける反復
  byReturn : Bool := false         -- `return` で抜ける。`false` は `break`

def one (fails : Bool) (site : Site) : Out := if fails then .trap site else .goOn

def Pair.p (x : Pair) (i : Nat) : Out := seq (one (x.pZero == some i) .divide) (check .pRow i x.pRow)

def Pair.k (x : Pair) (i : Nat) : Out :=
  seq (check .kRow i x.kRow) (if x.exit = some i then (if x.byReturn then .ret else .brk) else .goOn)

/-- 融合したループ。 -/
def Pair.both (x : Pair) : Out := loop (fun i => seq (x.p i) (x.k i)) (List.range x.n)

/-- 融合しないとき。配列の確保と文を、プログラムの順に評価する。 -/
def source (x : Pair) : Out :=
  seq (one x.own .own) (seq (loop x.p (List.range x.n)) (seq (one x.late .late)
    (seq (check .between 0 x.between) (loop x.k (List.range x.n)))))

/-- P がトラップしない。`known` は、検査がトラップしないと数える個数。 -/
def Pair.pFree (x : Pair) (known : Count → Bool) : Bool := x.pZero.isNone && x.pRow.all known

/-- 今の規則。`src/effects.rs:531-535` と `src/fusion_law.rs:3123` は、残した検査を、個数によらずトラップしないと
数える。だから E3（1906-1913 行）は検査を見落とし、E5（1918-1922 行）は、K が途中で抜けるときも P の 0 除算だけを見る。
間の文は P の検査より前に（2095-2101 行）、2 つ目の検査はループの後に置く（2293-2302 行）。 -/
def now (x : Pair) : Out :=
  if x.exit.isNone || x.pFree (fun _ => true) then
    seq (check .between 0 x.between) (seq (one x.own .own) (seq x.both (one x.late .late)))
  else source x

/-- 負にならないと分かる個数だけを、トラップしないと数える。 -/
def known : Count → Bool
  | .other _ => false
  | _ => true

/-- 直した規則。P がトラップしなければ、2 つの検査をどちらも、間の文とループの前に置いて融合する。
P がトラップしうるなら、K と間の文がトラップせず、K が途中で抜けないときだけ融合し、2 つ目の検査を後に置く。 -/
def fixed (x : Pair) : Out :=
  if x.pFree known then
    seq (one x.own .own) (seq (one x.late .late) (seq (check .between 0 x.between) x.both))
  else if x.between.all known && x.kRow.all known && x.exit.isNone then
    seq (one x.own .own) (seq (check .between 0 x.between) (seq x.both (one x.late .late)))
  else source x

/-- A の 1 つ目。P は個数が `2 - i` の配列を作り、K は i = 2 で抜ける。i = 3 のトラップが消える。 -/
def lost : Pair := { n := 4, pRow := some (.other fun i => 2 - i), exit := some 2 }
theorem now_loses_trap : source lost = .trap .pRow ∧ now lost = .goOn := by decide

/-- A の 2 つ目。P は i = 1 で 0 で割り、K は i = 0 で個数が 5 - 10 の配列を作る。 -/
def moved : Pair := { n := 3, pZero := some 1, kRow := some (.other fun i => 5 - 10 / (1 - i)) }
theorem now_moves_trap : source moved = .trap .divide ∧ now moved = .trap .kRow := by decide

/-- B。2 つ目の配列は上限に入らないのに、K の `return` が後ろの検査を飛び越す。 -/
def skipped : Pair := { n := 10, late := true, exit := some 5, byReturn := true }
theorem now_skips_check : source skipped = .trap .late ∧ now skipped = .ret := by decide

theorem seq_goOn (a : Out) : seq a .goOn = a := by cases a <;> rfl

theorem loop_goOn {f : Nat → Out} (h : ∀ i, f i = .goOn) (is : List Nat) : loop f is = .goOn := by
  induction is <;> simp_all [loop]

theorem check_known {c : Option Count} (h : c.all known = true) (s : Site) (i : Nat) : check s i c = .goOn := by
  rcases c with _ | _ | _ | _ <;> simp_all [check, known]

/-- 直した規則では、どの組も、融合しないときと同じ場所でトラップするか、同じように終わる。 -/
theorem fixed_is_source (x : Pair) : fixed x = source x := by
  unfold fixed
  split
  · rename_i h
    simp only [Pair.pFree, Bool.and_eq_true, Option.isNone_iff_eq_none] at h
    have p_free : ∀ i, x.p i = .goOn := fun i => by simp [Pair.p, h.1, check_known h.2, one, seq]
    simp only [source, Pair.both, p_free, loop_goOn p_free]; rfl
  · split
    · rename_i _ h
      simp only [Bool.and_eq_true, Option.isNone_iff_eq_none] at h
      have k_free : ∀ i, x.k i = .goOn := fun i => by simp [Pair.k, h.2, check_known h.1.2, seq]
      simp only [source, Pair.both, k_free, loop_goOn k_free, seq_goOn, check_known h.1.1]; rfl
    · rfl
```
