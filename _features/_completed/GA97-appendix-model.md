# GA97 付録: 呼び出し先が保存する引数の借用のモデル

呼び出しの引数 `ref x` の借用を、呼び出し先が保存する場所を 4 種類（`Array.write` の書き込み先、値で受け取ったセル、`Index` の結果、`Anchor`）に分け、今の検査が記録する借用（`now`）と、保存した借用を読むときに残っている値（`alive`）を並べて定義します。
今の規則は、`x` が一時値のとき、`x` への参照を保存したことを記録しません。反例は、GA97 の A（`shared`）、B（`number`・`named`）、C（`created`）に対応します。保存する場所と保存するものの組 9 個と、15 種類の引数を組み合わせた 135 通りのうち、10 通りが受理されて、破棄した値を読みます（`holes`）。
「進め方」1 の規則 `fixed` では、受理される呼び出しは破棄した値を読みません（`fixed_is_sound`）。今受理されて正しい値を読む呼び出しは、受理されたままです（`fixed_keeps`）。セルの共有が外にあるかどうかは型で判定するので、モデルでは、`shared` のセルは必ず外から読まれるとみなします。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! 呼び出し先が引数の借用を保存する場所。検査は `src/ownership/checker_body.rs` を写したもので、
ファイル名のない行番号は、HEAD `53d32133` のこのファイルのもの。 -/

/-- 値の持ち主。`far` は借用を保存した場所より後に、`near` は先に破棄されるローカル変数。
`temp` は呼び出しの引数に書いた一時値。 -/
inductive Owner | far | near | temp
  deriving DecidableEq

/-- 引数 `ref x`。`holds` は、`x` が中に持つ借用の持ち主（`Label { text: ref …, width: 1 }`）。
`carries` は、`x` の型が借用か関数値を持てること（`Type::carries_loans`）。 -/
structure Arg where
  owner : Owner
  holds : Option Owner := none
  carries : Bool := holds.isSome

/-- 呼び出し先が保存するもの。`x` への参照か、`x` が中に持つ借用か。 -/
inductive Keep | reference | contents

inductive Site
  | view                   -- `Array.write 0 (ref x) view`。一時値を今も正しく拒否する
  | block (shared : Bool)  -- 値で受け取った `Arc` のセル。`shared` は、同じ型のセルの共有が外にあること
  | key                    -- `ref base[x]` の `Index` の `instance` が返す値
  | anchor                 -- `Anchor.create (ref x)`

/-! ### 実行（`docs/language/03-types-and-memory.md` の「呼び出し引数の暗黙の借用」）
「このような一時値は、呼び出した関数から制御が戻るまでの期間だけ一時的にスタック上で安全に借用され、
関数呼び出しの完了直後に安全に解放されます」 -/

/-- 保存した借用を読むときに残っている値。`temp` は呼び出しから戻ると、`near` はブロックを抜けると
破棄される。 -/
def alive (o : Owner) : Bool := o = .far

/-- 保存した借用を後で読むと、破棄した値を読む。共有していないセルは、呼び出し先が破棄する。 -/
def dangling : Site → Keep → Arg → Bool
  | .block false, _, _ => false
  | _, .reference, x => !alive x.owner
  | _, .contents, x => x.holds.any (!alive ·)

/-! ### 検査。`none` は拒否、`some l` は「保存した場所が `l` を借用している」と記録する -/

/-- 引数の値が持つ借用。一時値への参照は、一時値の中身だけになる（10683 行の `BorrowOperand`）。 -/
def lent (x : Arg) : List Owner := if x.owner = .temp then x.holds.toList else [x.owner]

/-- キーは名前のある値でも `BorrowOperand` になる（`src/check/checker_expr.rs` の 7881〜7885 行）。
借用を持てる型では、場所の借用も残らない（7211〜7244 行）。 -/
def lentKey (x : Arg) : List Owner := if x.carries then x.holds.toList else lent x

def now : Site → Keep → Arg → Option (List Owner)
  | .view, .reference, x => if x.owner = .temp then none else some [x.owner]       -- 5915〜5929 行
  | .block shared, .reference, x => some (if shared then lent x else [])           -- 5937〜5942 行
  | .key, .reference, x => some (lentKey x)                                        -- 10240 行
  | .anchor, _, x => if (lent x).isEmpty then some [] else none                    -- 10110〜10120 行
  | _, .contents, x => some x.holds.toList

/-- 直した規則。一時値への参照を保存する呼び出しは拒否し、中身は、一時値が持つ借用をそのまま使う。 -/
def fixed : Site → Keep → Arg → Option (List Owner)
  | .block false, _, _ => some []
  | .anchor, _, _ => none
  | _, .reference, x => if x.owner = .temp then none else some [x.owner]
  | _, .contents, x => some x.holds.toList

/-- 保存した場所が残っている間に破棄される値を借用していれば `E1013`。 -/
def accepts (rule : Site → Keep → Arg → Option (List Owner)) (s : Site) (k : Keep) (x : Arg) : Bool :=
  (rule s k x).any (·.all alive)

/-- 受理されるのに、破棄した値を読む。 -/
def bad (rule : Site → Keep → Arg → Option (List Owner)) (s : Site) (k : Keep) (x : Arg) : Bool :=
  accepts rule s k x && dangling s k x

/-! ### 反例 -/

/-- `watch (String.repeat …) c`（A） -/
theorem shared : bad now (.block true) .reference { owner := .temp } := by decide
/-- `ref router[n * 2]`（B） -/
theorem number : bad now .key .reference { owner := .temp } := by decide
/-- 関数値のフィールドを持つ、名前のあるキー（B） -/
theorem named : bad now .key .reference { owner := .near, carries := true } := by decide
/-- `Anchor.create (ref (String.repeat …))`（C） -/
theorem created : bad now .anchor .reference { owner := .temp } := by decide

/-! ### すべての場所と引数 -/

/-- 保存する場所と、保存するもの。`Anchor` は、渡した参照だけを持つ。 -/
def sites : List (Site × Keep) :=
  ([.view, .block false, .block true, .key].flatMap fun s =>
    [(s, .reference), (s, .contents)]) ++ [(.anchor, .reference)]
def owners : List Owner := [.far, .near, .temp]
/-- 15 種類の引数。 -/
def args : List Arg := owners.flatMap fun o =>
  [{ owner := o }, { owner := o, carries := true }] ++ owners.map fun h => { owner := o, holds := some h }

/-- `sites` の順に、15 種類の引数のうち、今は受理されて、破棄した値を読むものの数（合計 10）。
`Array.write` のように格納の事実を持つ関数（最初の 2 つ）には、誤りがない。 -/
theorem holes : sites.map (fun (s, k) => args.countP (bad now s k)) = [0, 0, 0, 0, 3, 0, 5, 0, 2] := by
  decide

/-- 直した規則が受理する呼び出しは、破棄した値を読まない。 -/
theorem fixed_is_sound : ∀ s ∈ sites, ∀ x ∈ args, !bad fixed s.1 s.2 x := by decide

/-- 今受理されて、破棄した値を読まない呼び出しは、直した規則も受理する。 -/
theorem fixed_keeps : ∀ s ∈ sites, ∀ x ∈ args,
    accepts now s.1 s.2 x → !dangling s.1 s.2 x → accepts fixed s.1 s.2 x := by decide
```
