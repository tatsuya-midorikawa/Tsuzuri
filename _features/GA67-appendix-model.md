# GA67 付録: 配列のパターンを長さで分ける規則のモデル

[GA67.md](GA67-exhaustiveness-long-bytestring-signature.md) の `normalize` と `signature` のうち、配列のパターンの長さを扱う部分を写したモデルです。
照らし合わせる仕様は、`docs/language/05-control-and-expressions.md` の「match と分解」の「固定長パターン（長さ `== k`）と最小長パターン（長さ `>= prefix + suffix`）の分割空間を厳密に検証するため」です。
上限を 128 から 2 に縮めても、長さとの比べ方は同じです。`rejected` の並びは、「追加の調査結果」の表の n = 127・128・129 の列に対応します。
「追加の調査結果」の「両方を直す規則」（`fixed`）は、上限の前後の長さのパターン 12 種類を 3 本まで並べた 1,885 通りのすべてで、本当の網羅性と一致します（`fixed_is_exact`）。
到達不能の警告、`run` の `..` の枝、`intersect` は、このモデルに入れていません。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 配列のパターンだけの `match` の網羅性。元は `src/exhaustiveness.rs`（HEAD `53d32133`）の `normalize`（986-1010）と
    `signature`（1373-1408）。要素の列の探索は、「その長さの値を全部覆うか」という意味に置き換えた。 -/
namespace ArrayCoverage

/-- `MAX_NESTING`（`src/syntax.rs:4` では 128）。比べ方は値によらないので、小さくして全部の組を調べる -/
def LIMIT := 2

/-- 要素のパターン。`none` は `_`、`some b` はバイト `b` のリテラル -/
abbrev Elem := Option Nat

inductive Pat where
  | any                             -- `_`
  | text (bytes : List Nat)         -- `"..."B`
  | exact (elems : List Elem)       -- `[a, b]`
  | rest (front back : List Elem)   -- `[a, .., b]`
deriving DecidableEq

def Elem.holds (e : Elem) (b : Nat) : Bool := match e with | none => true | some x => x == b
def all2 (es : List Elem) (bs : List Nat) : Bool := (es.zip bs).all fun (e, b) => Elem.holds e b

/-- 仕様の意味: 固定長は長さ `== k`、`..` は長さ `>= 前 + 後` の値に合う -/
def Pat.holds (v : List Nat) : Pat → Bool
  | any => true
  | text bs => bs == v
  | exact es => es.length == v.length && all2 es v
  | rest f b => decide (f.length + b.length ≤ v.length) && all2 f v && all2 b (v.drop (v.length - b.length))

/-- 長さ `n` の値。バイト 2 は、どのリテラルにもない「ほかのバイト」 -/
def values : Nat → List (List Nat)
  | 0 => [[]]
  | n + 1 => (values n).flatMap fun v => [0, 1, 2].map (· :: v)

def covers (arms : List Pat) (n : Nat) : Bool := (values n).all fun v => arms.any (Pat.holds v)

/-- 本当に網羅しているか。下で並べるパターンは長さ 4 より先を区別しない -/
def exhaustive (arms : List Pat) : Bool := (List.range 5).all (covers arms)

/-- 列の先頭の構築子 -/
inductive Head where
  | len (n : Nat) | atLeast (p s : Nat) | bytes

/-- `normalize`: `LIMIT` 以下のリテラルは固定長と同じ。長いものは `Literal(Bytes)` -/
def Pat.head : Pat → Option Head
  | any => none
  | text bs => some (if bs.length ≤ LIMIT then .len bs.length else .bytes)
  | exact es => some (.len es.length)
  | rest f b => some (.atLeast f.length b.length)

/-- 前の要素の最大数、後ろの要素の最大数、`split_len`（これ以上の長さは 1 つのクラス） -/
def split (hs : List Head) : Nat × Nat × Nat :=
  let (p, s, n) := hs.foldl (fun (p, s, n) h => match h with
    | .len k => (p, s, max n (k + 1))
    | .atLeast a b => (max p a, max s b, max n (a + b))
    | .bytes => (p, s, n)) (0, 0, 0)
  (p, s, max n (p + s))

def hasRest (hs : List Head) : Bool := hs.any fun | .atLeast .. => true | _ => false
def short (arms : List Pat) : List Pat := arms.filter fun a => match a.head with | some .bytes => false | _ => true

/-- 今の `signature`: 先頭が長いリテラルか、`split_len > LIMIT` なら、`_` の行しか残さない -/
def now (arms : List Pat) : Bool :=
  let hs := arms.filterMap Pat.head
  let n := (split hs).2.2
  arms.contains .any || match hs with
    | [] | .bytes :: _ => false
    | _ => hasRest hs && decide (n ≤ LIMIT) && (List.range (n + 1)).all (covers (short arms))

/-- 直した規則が調べる長さ: 0、固定長 `k` とその次、`..` ごとに「前 + 後」から、そこまでの最大の「前 + 後」まで -/
def classes (hs : List Head) : List Nat :=
  let rests := hs.filterMap fun | .atLeast a b => some (a, b) | _ => none
  let upTo (m : Nat) := rests.foldl (fun (p, s) (a, b) => if a + b ≤ m then (max p a, max s b) else (p, s)) (0, 0)
  0 :: hs.flatMap fun
    | .len k => [k, k + 1]
    | .atLeast a b => let (p, s) := upTo (a + b); (List.range (p + s + 1 - (a + b))).map (· + (a + b))
    | .bytes => []

def fixed (arms : List Pat) : Bool :=
  let hs := (short arms).filterMap Pat.head
  let n := (split hs).2.2
  arms.contains .any || (hasRest hs && ((classes hs).filter (· < n) ++ [n]).all (covers (short arms)))

/-- 反例: `[..]` と、`[]`・`[_, ..]` の組は、長さが `LIMIT` のリテラルを足すと拒否される。`LIMIT` を超えるリテラルでは、並べる順で変わる -/
theorem rejected :
    now [.text [0], .rest [] []] = true ∧
    now [.text [0, 1], .rest [] []] = false ∧ exhaustive [.text [0, 1], .rest [] []] = true ∧
    now [.exact [], .text [0, 1], .rest [none] []] = false ∧
    now [.text [0, 1, 0], .exact [], .rest [none] []] = false ∧
    now [.exact [], .text [0, 1, 0], .rest [none] []] = true := by decide +kernel

/-- `LIMIT` をまたぐ長さのパターン -/
def pool : List Pat :=
  [.any, .text [0], .text [0, 1], .text [0, 1, 0], .exact [], .exact [none], .exact [none, none, none],
   .rest [] [], .rest [none] [], .rest [some 0] [], .rest [] [some 1], .rest [none, none] [some 1]]

def upTo : Nat → List (List Pat)
  | 0 => [[]]
  | n + 1 => upTo n ++ (upTo n).flatMap fun arms => if arms.length = n then pool.map (arms ++ [·]) else []

/-- 3 本までのどの並び（1,885 通り）でも、直した規則は本当の網羅性と一致する。今の規則は、網羅していない `match` を受理しない。
    `split_len` が `LIMIT` 以下で長いリテラルがなければ、今の規則も一致する（この範囲の答えは、直しても変わらない） -/
theorem fixed_is_exact : (upTo 3).all (fun arms =>
    let truth := exhaustive arms
    let within := decide ((split (arms.filterMap Pat.head)).2.2 ≤ LIMIT) && arms == short arms
    fixed arms == truth && (!now arms || truth) && (!within || now arms == truth)) = true := by decide +kernel

end ArrayCoverage
```
