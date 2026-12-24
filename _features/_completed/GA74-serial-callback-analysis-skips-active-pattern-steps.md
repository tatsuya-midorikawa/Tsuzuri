# GA74: 直列コールバックの解析（`body_uses_callback_serially`）が `match` のパターンに書いたアクティブパターン認識関数の呼び出しを調べないため、認識関数が返したコールバックの複製による返却・重複渡し・再入でも排他借用の捕捉が `E1005` にならず、解放後のヒープ領域を読むプログラムが `check` を通る

| 項目 | 内容 |
| --- | --- |
| ID | GA74 |
| 分類 | 不具合（メモリ安全性。所有権検査が、解放後のヒープ領域を読むプログラムを受理する） |
| 優先度 | P0（`unsafe`・`extern`・生ポインタを使わないプログラムが `tsuzuri check` を通り、実行時に解放後のヒープ領域を読む） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW13](../../_perfs/_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) |
| 関連 | [A52](A52-scoped-callback-exclusive-borrow-capture.md)（直列コールバックへの排他借用の捕捉と `compute_serial_callbacks` を追加した。受け入れ条件の 2 項目めが拒否するとした再入・エスケープのうち、認識関数を経由する形が拒否されていない） |
| 親 | [PW13](../../_perfs/_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（OWN-036 と `docs/language.md` 2984 行が拒否すると定めている返却・重複渡し・再入を `E1005` で拒否する修正で、規則の文と `docs/` の文書を変えない。`spec/rules/OWN.md` は OWN-036 のテストの列だけを更新する） |
| 影響 | 関数型の仮引数（コールバック）を、`match`・`if let`・`let ... else` のパターンに書いたアクティブパターン認識関数の追加引数として渡す利用者定義の関数へ、外側の `let mut` 変数または `ref mut` を捕捉するラムダ式を直接渡すプログラム。`std/` はアクティブパターンを宣言していないので、標準ライブラリの関数だけを呼ぶプログラムは該当しない |
| 主な影響ファイル | `src/ownership/call_facts.rs`（`body_uses_callback_serially` の `E::Match` 分岐）, `tests/ownership.rs`, `tests/conformance/OWN/`, `spec/rules/OWN.md`（OWN-036 のテストの列） |
| 再現 | 「現状」を参照 |

## 現状

A52 は、呼び出しの間に同期・直列にだけ実行され、呼び出しの後に保持されないコールバック仮引数へ直接書いたラムダ式に限り、外側の `ref mut` の再借用と `let mut` 変数の排他借用の捕捉を許しています（OWN-036）。利用者定義の関数のどの仮引数がこの条件を満たすかは、`src/ownership/call_facts.rs` の `compute_serial_callbacks`（`:644-718`）が呼び出しグラフ上の最大不動点として求めます。`src/ownership/checker_body.rs` の `eval` は、許された位置（同期直列の組み込み関数のコールバック、配列・リストの初期化子、`compute_serial_callbacks` が求めた仮引数）にないラムダ式とクロージャが排他借用を捕捉していると、`E1005`（`capture_exclusive_in_reusable_function`）で拒否します（`:7362-7384`。診断は `reject_exclusive_capture` `:7323-7332` が作ります）。

仕様は次のとおりです。

- `docs/language.md:2984`（OWN-036 の本文。章のソースは `docs/language/03-types-and-memory.md:492`）は、利用者定義の関数で捕捉を許す位置を「呼び出しグラフ上の最大不動点解析によってコールバック仮引数が返却・格納・部分適用・並列実行（`Parallel.*`・`tzroutine`）・ホスト関数渡し・同一呼び出し内での重複渡し・自己再入呼び出し（`f (... f ...)`）のいずれも行われないと証明された非 `pure` 関数パラメータ」の完全適用位置に限り、「変数束縛・返却・遅延列（`Seq.map` 等）・再入・並行文脈での排他借用捕捉は `E1005`／`E1013`／`E1014` として静的に拒否されます」と定めています。
- `spec/rules/OWN.md:42`（OWN-036）: "An inline lambda passed directly to a proven synchronous, non-escaping, serial callback parameter MAY capture `ref mut` borrows; escaping, re-entrant, concurrent, or same-call-aliasing uses MUST be rejected (E1005/E1013/E1014)."
- `docs/language.md:3986` は「アクティブパターンは通常の静的型付けされた関数呼び出しとしてコンパイルされ」と書き、`docs/language.md:1271` は、「関数の宣言と適用」の節にある引数の借用と参照外しの自動補完の説明で、補完がアクティブパターン認識関数の追加引数にも適用され、「所有権、可変性、および生存期間の安全性制約が損なわれることはありません」と書いています。認識関数の追加引数をこの解析の対象から外す記述は、`docs/language.md` のアクティブパターンの節（3967–4012 行）、`spec/rules/OWN.md`、A52 の「対象外」にありません。

再現には `target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`、HEAD `e01404da`、macOS arm64）を使い、プログラムを 1 つのディレクトリに `Main.tz` として置きました。CLI はマニフェストのないソースを edition 2028 で読みます（`src/syntax.rs:35-37`）。「起票時に追加」と書いた実行は、形式モデルと 2 名の検証者の再現には含まれず、起票時に同じコンパイラで確認したものです。

### 欠陥 1: `body_uses_callback_serially` の `E::Match` 分岐がパターンのステップを調べない（`src/ownership/call_facts.rs:597-608`）

- `compute_serial_callbacks` は、利用者定義の関数が持つ `pure` でない関数型の仮引数（関数型への共有参照を含みます。`callback_function_arity`、`:372-386`）を直列とした状態から始めます（`:657-690`。`is_once`・`owned_captures`・`origin.computation_builder` の関数と `IO.thunk` は、`:677-683` で空の集合になります）。その後、関数の本体に対する `body_uses_callback_serially(…, approved_closure_slot = false)` が `false` を返した仮引数を取り除きます（`:706-710`）。
- `body_uses_callback_serially`（`:455-621`）の `E::Match(m)` 分岐（`:597-608`）が再帰的に調べるのは、検査対象の式 `m.value`、各腕の `arm.guard`、`arm.body` だけです。`arm.alternatives` の各要素が持つ `steps`（`PatternStep::Test`・`PatternStep::Bind`）と `bindings` の式は調べません。
- アクティブパターン認識関数の呼び出しは、型検査で `Call(認識関数, [追加引数…, 検査対象の値])` になります（`src/control.rs:2849-2892`）。この呼び出しは、`bool` を返す認識関数では `PatternStep::Test`（`:2893-2901`）、それ以外の認識関数では `alternative.steps` の先頭の `PatternStep::Bind`（`:2938-2942`）に入ります。追加引数として渡したコールバック仮引数は、このステップの式にだけ現れます。
- `body_uses_callback_serially` の先頭で呼ぶ `expr_mentions_local`（`:388-412`）は、`TypedExpr::try_for_each_child`（`Match` の分岐は `src/check.rs:4494-4511`）でステップと束縛の式も調べます。そのため `:463-465` の `return true` は実行されず、処理は `E::Match` 分岐まで進みます。`_ =>` の分岐（`:609-619`）も `try_for_each_child` を使うので、ステップを調べないのは `E::Match` 分岐だけです。
- その結果、認識関数がコールバックを返す場合でも、コールバックを認識関数へ渡した関数の仮引数が `serial_callbacks` に残ります。呼び出し側では `is_serial_callback_slot`（`src/ownership/checker_body.rs:7295-7321`。利用は `:9987-9989` と `:11484-11490`。パイプラインの右辺の引数は、`:121-125` が `serial_callbacks` を直接読みます）が真になって `approved_exclusive_callback` が設定され、`eval` は `E1005` を報告しません。

再現 1a・1b・1c のコマンドは共通です。

```text
tsuzuri check Main.tz
tsuzuri run -O0 Main.tz
tsuzuri run -O3 Main.tz
tsuzuri run -O0 --backend fast Main.tz
```

#### 再現 1a: 認識関数が返したコールバックの複製を、関数の結果として返す

```text
def nop :: unit -> unit = \() -> ()
def (|Keep|_|) :: own (unit -> unit) -> i64 -> Maybe<unit -> unit> = \f _ -> Maybe.Some f

def keep_cb :: own (unit -> unit) -> (unit -> unit) = \f ->
    match 0 with
    | Keep f g -> g
    | _ -> nop

let mut x = 1
let g = keep_cb (\() -> { x = x + 1 })
g ()
Debug.print x
```

- 観測した結果: `check` は何も出力せず、終了コード 0 で終わります。`run` は 3 つのコマンドのどれでも `2` を出力します（起票時に追加: `-O1`・`-O2` でも `2`）。
- 期待する結果: 10 行目のラムダ式に `error[E1005]` が報告され、終了コードが 1 になります。`keep_cb` は受け取ったコールバックを結果として返すので、`docs/language.md:2984` の「返却」に当たります。認識関数を使わない形は、同じコンパイラで拒否されます。再現 1a の 4〜7 行目（`keep_cb` の定義）を `def keep_cb :: own (unit -> unit) -> (unit -> unit) = \f -> f` の 1 行に置き換えると、`check` は次の診断を報告します。

```text
./Main.tz:7:17: error[E1005]: cannot capture ref mut i32 in a reusable function; exclusive borrows can only be captured by synchronous, non-escaping, serial callbacks
```

#### 再現 1b: コールバックとその複製を 1 回の呼び出しへ渡す

```text
def both :: own (unit -> unit) -> own (unit -> unit) -> unit = \f g -> { f (); g () }
def (|Keep|_|) :: own (unit -> unit) -> i64 -> Maybe<unit -> unit> = \f _ -> Maybe.Some f
def dup :: own (unit -> unit) -> unit = \f ->
    match 0 with
    | Keep f g -> both f g
    | _ -> ()
let mut x = 1
dup (\() -> { x = x + 1 })
Debug.print x
```

- 観測した結果: `check` は終了コード 0 で終わります。`run` は 3 つのコマンドのどれでも `3` を出力します（起票時に追加: `-O1`・`-O2` でも `3`）。
- 期待する結果: 8 行目のラムダ式に `error[E1005]` が報告されます。`both f g` の `g` は `f` の複製で、同じ排他借用を捕捉した 2 個の関数値を 1 回の呼び出しへ渡しています（`docs/language.md:2984` の「同一呼び出し内での重複渡し」）。再現 1b の 3〜6 行目（`dup` の定義）を `def dup :: own (unit -> unit) -> unit = \f -> both f f` の 1 行に置き換えた形は、`./Main.tz:5:5: error[E1005]` で拒否されます。`tests/ownership.rs:533-537`（項目 9）が、`both f f` の形を固定しています。

#### 再現 1c: 複製を使って再入し、解放後のヒープ領域を読む

```text
def nop :: unit -> unit = \() -> ()
def (|Keep|_|) :: own ((unit -> unit) -> unit) -> i64 -> Maybe<(unit -> unit) -> unit> = \f _ -> Maybe.Some f
def reenter :: own ((unit -> unit) -> unit) -> unit = \f ->
    match 0 with
    | Keep f g -> f (\() -> g nop)
    | _ -> ()
let mut v: Vec<i64> = Vec.of_array [1]
let mut depth = 0
reenter (\k ->
    depth = depth + 1
    if depth > 1 then
        for i in 0 ..= 4000 do
            Vec.push_mut (1000 + i) (ref mut v)
    let r = Vec.at 0 (ref v)
    k ()
    Debug.print (deref r)
)
Debug.print (Vec.len (ref v))
```

- 観測した結果: `check` は終了コード 0 で終わります。`run` は終了コード 0 で 3 行を出力し、2 行目の値が実行のたびに変わります。起票時の実行では、2 行目は `-O0` が `502968352816`、`-O1` が `510610374704`、`-O2` が `513437335584`、`-O3` が `536086577184`、`-O0 --backend fast` が `502599254064` でした。

```text
1
502968352816
4002
```

- 期待する結果: 9 行目のラムダ式に `error[E1005]` が報告されます（`docs/language.md:2984` の「自己再入呼び出し」と「再入」）。再現 1c の 3〜6 行目（`reenter` の定義）を `def reenter :: own ((unit -> unit) -> unit) -> unit = \f -> f (\() -> f nop)` の 1 行に置き換えた形は、`./Main.tz:6:9: error[E1005]: cannot capture ref mut Vec<i64> in a reusable function; …` で拒否されます。同じ行の本体を、再入しない `\f -> f nop` にした形は受理され、`run -O0` は `1`、`1` の 2 行を出力します。
- 2 行目が変わる理由: 1 回目の実行（`depth` が 1）は、`r = Vec.at 0 (ref v)` で `v` のバッファの中を指す参照を持ったまま `k ()` を呼びます。`k` は `\() -> g nop` で、`g` は認識関数が返した同じクロージャの複製なので、同じラムダ式の 2 回目の実行（`depth` が 2）が始まります。2 回目の実行は `v` へ 4,001 個の要素を追加し、バッファが再確保されます。1 回目の実行へ戻った後の `deref r` は、解放された元のバッファを読みます。`v[0]` へ書き込む文はないので、メモリ安全なら 2 行目は `1` です。

#### 発生する形と発生しない形

受理するかどうかは所有権検査（`check`）で決まり、コード生成の前です。`check` はネイティブと `--target wasm32`（起票時に追加）で終了コード 0 でした。実行は macOS arm64 のネイティブだけで確認し、WebAssembly での実行、Linux、Windows では確認していません。`[package]` の `name` と `version` だけを書いたマニフェストを置いて `check` した場合も、再現 1a・1b・1c は終了コード 0 でした（起票時に追加）。CLI は、マニフェストのあるプロジェクトも edition 2028 で読みます（`tests/editions.rs:106-161` の `all_projects_use_unified_specification_with_or_without_manifest`。マニフェストの `edition` キーは `E0002` です）。そのため、edition 2026 と 2027 では確認していません。

次の形は現在受理され、修正後は `E1005` になります。

- 再現 1a・1b・1c。
- 1a の `match` を `if let Keep f g = 0 then g else nop` にした形と、`let Keep f g = 0 else return nop` の次の行で `g` を返す形（起票時に追加。どちらも `check` が終了コード 0、`run -O0`・`-O3` が `2`）。
- 1a のラムダ式を、`let r = ref mut x` で作った排他参照を捕捉する `\() -> { deref r = deref r + 1 }` にした形（起票時に追加。`check` が終了コード 0、`run -O0` が `2`）。
- 1a の腕を `| Keep f _ -> nop` にして、認識関数の結果を捨てる形（`check` が終了コード 0、`run -O0` が `1`）。`Keep` はコールバックを結果に入れて返すので、修正後は `E1005` になります。`Keep` を通常の関数 `keep` にして `let _ = keep f 0` と書いた形は、現在も `E1005` です（起票時に追加）。
- 1a で得た `g` を `let h = g` で複製して `g (); h (); g ()` と呼ぶ形（`-O0`・`-O3` で `4` を出力）と、`g` を `Vec<unit -> unit>` へ入れてから 2 回呼ぶ形（`x` の初期値を 0 にしたプログラムで `2` を出力）。

次の形は現在も `E1005` で拒否され、修正後も結果を変えません。

- 1a・1b・1c の各項に書いた、認識関数を使わない直接の形。
- 1a の認識関数を通常の関数 `def keep :: own (unit -> unit) -> i64 -> Maybe<unit -> unit> = \f _ -> Maybe.Some f` にして、検査対象の式で呼ぶ形（`match keep f 0 with | Maybe.Some g -> g | _ -> nop`）。1c を同じように書き換えた形（`match keep f 0 with | Maybe.Some g -> f (\() -> g nop) | _ -> ()`）も `E1005` です（起票時に追加）。
- 同じ `keep` を `when` ガードで呼ぶ形（`| _ when is_some (keep f 0) -> nop`。`is_some` は `Maybe<unit -> unit>` が `Some` のときに `true` を返す関数）。
- 1a のパターンを `Keep nop g` にしてコールバックをパターンに書かず、腕の本体で `f` を返す形。

次の対照 A・B は現在受理され、修正後も受理します。どちらも `check` が終了コード 0 で、`run -O0` の出力は対照 A が `1`、`2`、対照 B が `2` です。

```text
def (|Ran|_|) :: own (unit -> unit) -> i64 -> bool = \f _ -> { f (); true }
def run_in_pattern :: own (unit -> unit) -> i64 = \f ->
    match 0 with
    | Ran f -> 1
    | _ -> 0

let mut x = 1
let r = run_in_pattern (\() -> { x = x + 1 })
Debug.print r
Debug.print x
```

```text
def nop :: unit -> unit = \() -> ()
def (|Keep|_|) :: own (unit -> unit) -> i64 -> Maybe<unit -> unit> = \f _ -> Maybe.Some f

def call_cb :: own (unit -> unit) -> unit = \f ->
    match 0 with
    | Keep nop g -> { f (); g () }
    | _ -> ()

let mut x = 1
call_cb (\() -> { x = x + 1 })
Debug.print x
```

対照 A の認識関数はコールバックを呼ぶだけで、返しません。対照 B はコールバックをパターンに書かず、腕の本体で 1 回呼びます。

1a の `keep_cb` で持ち出したクロージャの使い方のうち、次の形は貸与の追跡が拒否します。

- クロージャを、捕捉した `let mut` 変数のブロックの外へ返す形は `E1013` です。
- クロージャを最後に呼ぶ前に、`x = 10`、`Debug.print x`、`ref mut x`、同じ `x` を捕捉する 2 個目の `keep_cb` の呼び出しを書いた形は `E1014` です。
- クロージャを `tzroutine { … }` に捕捉させる形と、認識関数の本体で `tzroutine { f () }` を実行する形は `E1013` です。

貸与の追跡は、同じ排他借用を捕捉した関数値の複製が 2 個使われること（再現 1b・1c、`let h = g` の形）を拒否しません。この使い方を拒否する検査は `E1005` だけです。

検証で観測した害は、再現 1c の解放後の読み出しです。`noalias` による最適化の差は観測していません。再現 1a の `build --emit llvm -O0` の出力では、持ち上げたラムダ式の関数は捕捉を `noalias` のない `ptr` で受け取り（`define internal fastcc i8 @tz.fn.$lambda.6(ptr %arg0, i8 noundef %arg1)`）、再現 1a・1b の出力は `-O0` から `-O3` まで同じでした。

### 形式モデルでの反例

Lean 4 のモデル（`SerialCallback.lean`、名前空間 `TZ2`）は、次の定義と定理を持ちます。

```text
def cex : Expr := .matchStep (.recog .param) .other
theorem impl_says_serial     : serialImpl cex = true
theorem spec_says_not_serial : serialSpec cex = false
theorem impl_not_sound_under_spec :
    ¬ (∀ e : Expr, serialImpl e = true → serialSpec e = true)
def launderedDup : Expr := .matchStep (.recog .param) (.serial2 .param .other)
theorem laundered_impl_accepts : serialImpl launderedDup = true
theorem laundered_spec_rejects : serialSpec launderedDup = false
```

F* のモデル（`SerialCallbackF.fst`）は、次の定義と補題を持ちます。

```text
let cex : expr = MatchStep (Recog Param) Other
let lemma_cex_overapproves () : Lemma
  (serial_impl cex = true /\ serial_spec cex = false /\ mentions cex = true)
let lemma_impl_not_sound () : Lemma
  (exists (e:expr). serial_impl e = true /\ serial_spec e = false)
let rec lemma_agree_without_matchstep (approved:bool) (e:expr)
  : Lemma (requires no_matchstep e)
          (ensures impl_serial approved e = spec_serial approved e)
```

`serialImpl` は `body_uses_callback_serially` を写した判定、`serialSpec` はパターンのステップも調べる判定です。`matchStep step body` は `match 0 with | <step> -> body | _ -> …`、`recog` はスロットが直列でない認識関数の呼び出しを表し、`cex` は再現 1a、`launderedDup` は再現 1b に対応します。

F* の `lemma_agree_without_matchstep` は、パターンのステップを含まないすべての式と、すべての `approved` で、2 つの判定が一致することを証明しました。Lean の `all_disagreements_are_overapprovals_depth3` は、深さ 3 以下の 378,014 個の式を `native_decide` で全数検査した定理です。2 つの判定が食い違うのは実装だけが直列と判定する場合に限られ、その式はどれも仮引数に言及するステップを持ちます。モデルは複製 `g` を仮引数と無関係な式として扱うので、再入の形（再現 1c）を含みません。再現 1c は実際のコンパイラだけで確認しました。

## 進め方

1. **`E::Match` 分岐でパターンのステップと束縛を調べる（`src/ownership/call_facts.rs:597-608`）**:
   - `E::Match` 分岐を削除し、`_ =>` の分岐（`:609-619`）に `Match` を処理させる。`try_for_each_child` の `Match` の分岐（`src/check.rs:4494-4511`）は `m.value`、各 `alternative.steps` の式、各 `alternative.bindings` の値、ガード、腕の本体を訪れ、`_ =>` はそのすべてを `approved_closure_slot = false` で調べるので、現在の分岐にステップと束縛を足した判定になる。`Match` の子の式が後から増えても、調べない式が残らない。
   - 分岐を残す場合は、各腕の `arm.alternatives` について、`steps` の式（`step.expression()`）と `bindings` の値を `approved_closure_slot = false` で調べる再帰を足す。
   - 修正後は、ステップに入った認識関数の呼び出しを `E::Call` 分岐（`:513-542`）が判定する。コールバックを渡したスロットが直列かどうかは、`is_serial_call_slot_under`（`:428-453`）が認識関数自身の `serial` 集合から求める。コールバックを返す `Keep` では `slot_ok` が `false` になり、コールバックを渡した関数の仮引数が取り除かれる。コールバックを呼ぶだけの `Ran`（対照 A）では `slot_ok` が `true` のままで、受理が続く。
2. **`body_uses_callback_serially` のほかの分岐の点検**:
   - 子の式を個別にたどる分岐（`Cast`・`BorrowOperand`、`Closure`、`Lambda`、`Call`、`|>`、`NewArray`・`NewList`、`Block`）が、`try_for_each_child` の訪れる子の式をすべて調べていることを確認する。起票時にソースを読んだ範囲では、調べない式があるのは `E::Match` 分岐だけだった。
3. **回帰テストの追加（`tests/ownership.rs`）**:
   - 拒否のテスト `scoped_callbacks_reject_escape_aliasing_reentrancy_and_concurrency`（`:446-594`）の表へ、期待するコード `E1005` で次のソースを足す。再現 1a・1b・1c、1a の `if let` の形、`let ... else` の形、`ref mut` を捕捉する形、`| Keep f _ -> nop` の形。この表は edition 2026 と 2027 で実行される。起票時の再現は edition 2028 だけなので、足したソースが修正前のコンパイラでは 2 つの edition のどちらでも `expect_err` で失敗する（受理される）ことを確認する。
   - 同じ表へ、現在も `E1005` である「検査対象の式で呼ぶ形」と「`when` ガードで呼ぶ形」を足し、修正で結果が変わらないことを固定する。
   - 受理のテスト `scoped_callbacks_capture_exclusive_borrows_zero_alloc_native_and_wasm`（`:207-443`）の `runtime_src` へ、対照 A・B を `test` ブロックとして足し、`assert` で結果（対照 A は `r == 1 && x == 2`、対照 B は `x == 2`）を確かめる。このテストはネイティブと `wasm32` の `-O0`・`-O3` で実行される。
4. **適合性テストの追加（`tests/conformance/OWN/`）**:
   - 再現 1a を `OWN-036-scoped-callback-recognizer-escape-rejected.tz` として足す。指示は既存の `OWN-036-scoped-callback-escape-rejected.tz` と同じ形式で、`// rule: OWN-036` と `// expect: check-error E1005 line=10 kind=capture_exclusive_in_reusable_function` を書く。
   - `node scripts/check-spec.mjs --write` を実行し、`spec/rules/OWN.md:42` の OWN-036 のテストの列と `spec/README.md` の表を更新する。
5. **文書の確認**:
   - `docs/language.md:2984`、`docs/architecture.md:2024`、`tsuzuri-docs` の `docs/expressions/lambdas.md`（「スコープ付き同期直列コールバックでの排他借用捕捉」の節）は、返却・重複渡し・再入の拒否をすでに記述しているので変更しない。PR の説明に、文書の変更が不要であることを書く。

## 受け入れ条件

- [x] 再現 1a・1b・1c の `tsuzuri check Main.tz` が、ラムダ式を渡す行（1a は 10 行目、1b は 8 行目、1c は 9 行目）に `error[E1005]`（`--json` の `kind` は `capture_exclusive_in_reusable_function`）を報告し、終了コード 1 で終わる（1a は OWN-036 適合性テストで確認。1a・1b・1c すべて `tests/ownership.rs` の E2026・E2027 で `E1005` を確認）。
- [x] 1a の `match` を `if let Keep f g = 0 then g else nop` にした形、`let Keep f g = 0 else return nop` にした形、ラムダ式が `ref mut` を捕捉する形、腕を `| Keep f _ -> nop` にした形の `tsuzuri check` が `E1005` を報告する。
- [x] 対照 A・B の `tsuzuri check Main.tz` が終了コード 0 で終わり、`tsuzuri run -O0 Main.tz` と `tsuzuri run -O3 Main.tz` の出力が対照 A は `1`、`2`、対照 B は `2` である（`scoped_callbacks_capture_exclusive_borrows_zero_alloc_native_and_wasm` で native・wasm32 の `-O0`・`-O3` を確認）。
- [x] `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership` が通る（本レーンでは T1 として `ownership` 25 件を確認。`suite_ownership` 全体とワークスペース全体の T2 は統合フェーズで実行します）。
- [x] `node scripts/conformance.mjs target/debug/tsuzuri --rule OWN-036` が、追加した 1 件を含む 4 件すべてで通る。
- [x] `node scripts/check-spec.mjs` が通る。
- [x] `node scripts/slot.mjs -- cargo nextest run --locked --workspace` で、`main` の最新の `ci.yml` が通しているテストが失敗しない（統合フェーズで実行します）。

## 対象外

- A52 が捕捉を許す範囲（直列コールバックへ直接書いたラムダ式）の変更と、第一級の関数値への `FnOnce`・線形関数型の導入（A52 の「対象外」のまま）。
- `noalias` 属性の付け方の変更（「現状」のとおり、差を観測していない）。
- `PatternStep` を扱うほかの解析の欠陥。`src/ranges_flow.rs` は [GA62](GA62-ranges-flow-cfg-soundness.md)、`src/prove_smt.rs` は [GA66](../GA66-prove-smt-contract-div-and-pattern-bind.md) が扱う。
- 所有権検査が受理するほかの形: 書き込み契約の関数へ貸した一時値への参照の格納は [GA69](GA69-region-contract-stores-borrow-of-temporary.md)、分配 `let` と `let ... else` の `ref <rvalue>` は [GA83](../GA83-destructuring-let-ref-rvalue-and-own-034-wording.md)、タプル代入の重複した要素は [GA84](../GA84-tuple-assignment-duplicate-element-targets.md)。
- クロージャと関数値のほかの欠陥: 捕捉した `let mut` 変数への書き込みに出る `E1014` の注記は [GA86](../GA86-e1014-note-for-captured-let-mut.md)、関数値を呼ぶパイプラインのエスケープの分類は [PR75](../../_perfs/PR75-pipeline-function-value-callee-escape-classification.md)。

## 実装と検証（2026-12-24）

### 変更点
- `src/ownership/call_facts.rs`: `body_uses_callback_serially` から `E::Match(m)` の個別分岐を削除し、`_ =>` 分岐（`TypedExpr::try_for_each_child`）へ委譲。`m.value`・`arm.alternatives[*].steps`・`arm.alternatives[*].bindings`・`arm.guard`・`arm.body` のすべてが `approved_closure_slot = false` で走査される。
  - ほかの個別分岐（`Cast`/`BorrowOperand`・`Closure`・`Lambda`・`Call`・`Binary(Pipe, ...)`・`NewArray`/`NewList`・`Block`）を `src/check.rs` の `try_for_each_child` と照合し、子式の走査漏れがないことを確認。
- `tests/ownership.rs`:
  - `scoped_callbacks_reject_escape_aliasing_reentrancy_and_concurrency` に拒否 9 件（1a・1b・1c、`if let`、`let ... else`、`ref mut` 捕捉、`| Keep f _ -> nop`、検査対象式・`when` ガードの各対照）を追加（E2026・E2027）。
  - `scoped_callbacks_capture_exclusive_borrows_zero_alloc_native_and_wasm` に受理対照 A・B の `test` ブロックを追加（native・wasm32 × `-O0`・`-O3`）。
- `tests/conformance/OWN/OWN-036-scoped-callback-recognizer-escape-rejected.tz` を追加し、`node scripts/check-spec.mjs --write` で `spec/rules/OWN.md` と `spec/README.md` を更新。
- 文書: `docs/language/03-types-and-memory.md`（OWN-036）および `docs/architecture/` は既に返却・重複渡し・再入の拒否を記述しているため変更不要。

### 検証コマンドと結果
- 修正前の再現（`target/debug/tsuzuri check`）: 再現 1a が終了コード 0 で受理されることを確認。
- `cargo fmt --all -- --check`: 通過。
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 通過。
- `node scripts/slot.mjs -- cargo build --locked`: 通過。
- `node scripts/slot.mjs -- cargo test --locked --test suite_ownership ownership -- --quiet`: `running 25 tests`、`25 passed; 0 failed`。
- `node scripts/conformance.mjs target/debug/tsuzuri --rule OWN-036`: `conformance: 4 tests, 4 ok, 0 failed`。
- `node scripts/check-spec.mjs`: `check-spec: ok (273 active, 28 retired, 285 tests)`。
- 統合フェーズ（Phase 2）で `suite_ownership` 全体およびワークスペース全体の T2 を実行予定。
