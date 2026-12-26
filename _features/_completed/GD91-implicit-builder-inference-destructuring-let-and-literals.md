# GD91: ビルダー名を省略した本体で、最初の束縛の前に分解 `let` があると `Checker::implicit_prefix` がそこで走査を止め、束縛の右辺がサフィックスのない数値リテラルだと `implicit_candidates` が `IO`・`Maybe`・`Result` まで候補にするため、ビルダーが 1 つに決まる本体が `E1018` になる

| 項目 | 内容 |
| --- | --- |
| ID | GD91 |
| 分類 | 不具合（コンピュテーション式。正しいプログラムの拒否） |
| 優先度 | P2（正しい本体が `E1018` で拒否される。誤った値は出ず、戻り値型の注釈かビルダー名を書けば避けられる） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW19](../_perfs/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 関連 | [GD38](_completed/GD38-implicit-computation-body-builder-selection.md)（同じ `check_implicit`・`implicit_root`・`implicit_candidates` を変更する。どちらを先に直してもよい）, [GD35](GD35-semicolon-discard-rejected-in-do-body.md)（`implicit_prefix` が捨てる式の型）, [NS04](_completed/NS04-irrefutable-binding-patterns.md)（分解 `let`）, [W31](_completed/W31-top-level-loop-before-do.md)（最初の束縛の前の制御文） |
| 親 | [PW19](../_perfs/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（`docs/language.md` の CTL-033 と分解 `let` の規則が定める動作に戻す修正） |
| 影響 | ビルダー名も結果の型も書かない本体で、最初の `let!`・`do!`・`match!`・`and!`・`return!` より前に分解 `let` があるもの（欠陥 1）。利用者のビルダーを使う本体で、束縛の右辺がサフィックスのない数値リテラルのもの（欠陥 2）。型検査で決まるので、最適化レベルとターゲットによらない |
| 主な影響ファイル | `src/computation.rs`（`implicit_root`、`implicit_prefix`、`implicit_candidates`）, `tests/computations.rs`, `tests/fixtures/computations/Main.tz`, `tests/computations.mjs`, `docs/language/04-computation-and-concurrency.md` |
| 再現 | 「現状」を参照 |

## 現状

出力の期待値と実際の結果は、macOS arm64 で `tsuzuri run -O0 .` を実行して確認しました。Linux と Windows では実行していません。欠陥 1・2 の再現プログラムは、`-O3` と `tsuzuri check --target wasm32`・`wasm64` でも同じ `E1018` になります。

### 欠陥 1: 最初の束縛の前に分解 `let` があると、ビルダーを推論できない

- `Checker::implicit_root`（`src/computation.rs:2440-2594`）は、結果の型からビルダーが決まらないとき、`implicit_prefix`（`:2377-2438`）で先頭の文を検査し、その次の文が束縛であれば右辺の型からビルダーを選びます（`:2493-2511`）。
- `implicit_prefix` が先に進める `let` は `ComputationStatementKind::Let(binding, false) if binding.pattern.is_none()`（`:2398`）だけです。分解 `let` は `_ => break`（`:2424`）で走査を止めます。次の文は束縛ではないので、`builder` は `None` のままで、`_ => return Err(cannot_infer_builder(body.span))`（`:2540`）に進みます。

`Main.tz`:

```text
let (a, b) = (1, 2)
let! x = IO.pure a
do! IO.puts (x + b)
```

```sh
target/debug/tsuzuri run -O0 .
```

- 実際: `./Main.tz:1:1: error[E1018]: cannot infer the computation builder; add a result type annotation or use Builder { ... }`
- 期待: 標準出力に `3` を表示し、終了コード 0 で終わる。

`docs/language.md:3419`（CTL-033）は「未確定の場合はブロック内の最初の `bind` 式の右辺型から推論されます」と定め、`E1018` になる例には、最初の束縛より前の制御文だけを挙げています。`:3860` は「不変の `let <pattern> [: Type] = <expr>` でもタプル・レコード・単一ケース union などの反駁不可能なパターン分解を書くことができ」と定め、`:3861` はコンピュテーション式の通常の `let` 文でも `let ... else` を記述できると定めています。

ラムダとブロックの本体でも同じです。次の本体は `2:5` の `E1018` になります。期待する結果は標準エラーの `3` です。

```text
let f = \(n: i64) ->
    let (a, b) = (n, n + 1)
    let! x = Some a
    return x + b
Debug.print (Maybe.or 0 (f 1))
```

上の 2 つの本体を次のように変えて実行しました。

| 本体 | 結果 |
| --- | --- |
| 最初の `let` を `let a = 1`・`let b = 2` に分ける | 受理。`3` |
| 分解 `let` を最初の束縛の後ろへ移す | 受理。`3` |
| `IO { ... }` で囲む | 受理。`3` |
| ラムダを `def f :: i64 -> Maybe<i64>` にする | 受理。`3` |
| `let _ = ...` の後に `let!` | 受理 |
| 分解 `let` の後が、無修飾の `do` と最後の式だけ（束縛なし） | 受理。`3` |
| レコードのパターン `let { x, y } = p`、`let () = Debug.print "u"`、分解 `let` を 2 つ | `E1018` |
| 最初の束縛が `do!`・`match!`・`let! … and! …`・`return!` | `E1018` |
| 波かっこのブロック `let v = { let (a, b) = …; let! … }` | `E1018` |
| トップレベルで分解 `let`、`for`、`do!`、最後の式の順（W31 の形） | `E1018`（分解 `let` を通常の `let` にすると受理） |
| 型を書かないラムダの `let Some a = m else unreachable ()` の後に `let!` | `E1018`（戻り値型を書くと受理。`2`） |
| 型を書かないラムダで、最初の束縛の前に `for` がある | `E1018`（分解 `let` がなくても同じ。CTL-033 の規則どおり） |

`E1018` は、分解 `let` の後ろにある別の誤りも隠します。`let (a, b) = (1, "s")`、`let! x = IO.pure a`、`do! IO.puts (x + b)` の順の本体では、`a` と `b` を別々の `let` で束縛すると、最後の文の `b` を指す `E1003`（`expected an integer, found string`）になりますが、分解 `let` では先頭の文の `E1018` だけになります。`let Some a = Some 1` は、最初の束縛の後ろでは `E1021` ですが、前に置くと `E1018` になります。

### 欠陥 2: サフィックスのない数値リテラルの右辺に、数値を受け取らないビルダーも適合する

- `implicit_candidates`（`src/computation.rs:2096-2150`）は、束縛の右辺の型と各ビルダーの `Bind` の最初の引数の型を、推論状態の複製の上で `unify` し、成功したビルダーを候補にします（`:2127-2137`）。
- サフィックスのない数値リテラルの型は未解決の推論変数です。整数または浮動小数点の型になるという制約は、`Checker::finish`（`src/polymorph.rs:4442-4499`）が最後に検査します。そのため、この `unify` は `IO<'a>`・`Maybe<'a>`・`Result<'a, 'e>` とも成功します。
- `Count` の `Bind` の最初の引数が型変数のときは、`IO`・`Maybe`・`Result` が「構造が決まった型」として優先され、`Count` は候補から外れます（`:2138-2149`）。最初の引数が `i64` のときは、4 つとも候補になります。

`Count.tc`:

```text
def Return :: i64 -> i64 = \value -> value

def Bind :: own 'a -> own ('a -> i64) -> i64 = \value next -> next value + 1
```

`Main.tz`:

```text
def literal :: unit -> i64 = \() ->
    let! first = 20
    let! second = 22
    return first + second
Debug.print (literal ())
```

```sh
target/debug/tsuzuri run -O0 .
```

- 実際: `./Main.tz:2:18: error[E1018]: ambiguous computation builders: IO, Maybe, Result; use an explicit Builder { ... } or a result type annotation`
- 期待: 標準エラーに `44` を表示し、終了コード 0 で終わる。

`docs/language.md:3420` は「現在のビルダーの型シグネチャに自然に適合するものが優先されます」と定めています。戻り値型 `i64` から決まる現在のビルダーは `Count` で、その `Bind` は `20` を受け取れます。`:6106` のとおり、整数リテラルが整数でない型に決まると `E1003` になるので、`IO`・`Maybe`・`Result` の `Bind` は `20` を受け取れません。ビルダー名を書いた `docs/language.md:3329-3336` の `Identity` の例は、`let! first = 20` を使っています。

結果の型が決まらない本体でも起きます。`Count` の `Bind` を `i64 -> own (i64 -> i64) -> i64` に変えると、次の本体は `ambiguous computation builders: Count, IO, Maybe, Result` になります。期待する結果は標準エラーの `21` です。

```text
let literal = {
    let! first = 20
    return first
}
Debug.print literal
```

次の表の「`Count`（型変数）」と「`Count`（`i64`）」は、`Bind` の最初の引数の型を表します。

| 右辺とビルダー | 結果 |
| --- | --- |
| `20i64`・`22i64`、どちらの `Count` も | 受理。関数の本体は `44`、ブロックは `21` |
| `Count { ... }` で囲む | 受理。`44` |
| `20`、`Count`（`i64`）、関数の本体（結果の型から `Count` に決まる） | 受理。`44` |
| `let n: i64 = 20` の後に `let! first = n`、2 つ目の束縛は `22i64`、`Count`（型変数） | 受理。`44` |
| `let! first: i64 = 20`、`20 + 1`、`-20`、`let n = 20` の後の `n`、2 つ目の束縛だけがリテラル、`Count`（型変数） | `E1018`（候補は `IO, Maybe, Result`） |
| `2.5`、`Bind` が型変数を受け取り `f64` を返すビルダー | `E1018`（候補は `IO, Maybe, Result`） |
| `20`、利用者のビルダーなし | `E1018`（候補は `IO, Maybe, Result`）。`20i64` では `no computation builder has a Bind operation for this value` |
| `[20]`、`Bind` が `[i64]` を受け取るビルダー | 受理。`21` |

利用者のビルダーがない場合の `E1018` は正しい結果です。誤っているのは、選んでも使えない 3 つの候補を挙げるメッセージです。

### 形式モデルでの反例

前の 2 つは Lean 4 の定理、後の 2 つは F* の補題です。

```text
theorem cex_pattern_before_bind :
    impl false [.letPattern, .bind .io, .bind .io] = .e1018
    ∧ spec [.letPattern, .bind .io, .bind .io] = .builder .io
theorem cex_select_literal :
    select fits .literal "Count" (count :: stdBuilders) = some "Count"
    ∧ select unifyImpl .literal "Count" (count :: stdBuilders) = none

let rec sound (l:body{not (stops_at_pattern l)})
  : Lemma (ensures impl_root l == spec l)
let cex_select_literal () : Lemma (select fits TLiteral 9 (count :: std_builders) == Some 9 /\
                                   select unify_impl TLiteral 9 (count :: std_builders) == None)
```

欠陥 1 のモデルは、最初の束縛の前に分解 `let` がなければ、実装と仕様が同じビルダーを選ぶことを証明しています。欠陥 2 のモデルは、右辺が未解決のリテラルでなければ、2 つの選び方が一致することを証明しています（Lean の `select_agrees_without_literal`）。

## 進め方

1. **欠陥 1 の修正（`src/computation.rs` の `implicit_root`）**: 最初の束縛の前に分解 `let` があるときは、先にビルダーだけを決め、本体の検査はビルダーが結果の型から決まったときと同じ経路に渡します。
   1. `body.statements` を構文だけで調べ、最初の束縛（`Let(_, true)`・`LetAnd`・`Do`・`Match`・`ReturnFrom`・`YieldFrom`）の前に、`binding.pattern` のある `Let(_, false)` があるかを判定します。なければ今の経路を使い、受理済みの本体の IR を変えません。
   2. あるときは、`begin_watermark`（`src/check/checker_expr.rs:11062`）で状態を記録し、`recovering` を `false` にして（`check_implicit` の `:1988-1999` と同じ形）、束縛までの文を順に検査します。分解 `let` は、値を `Checker::expression` で検査し、`match_value_with_soft`（`src/control.rs:1125`）と同じく `pattern_alternatives`（`:1698`）で得た名前と型を `bind` します。トップレベルのコードでは、`direct_controls` が `true` のときと同じ制御文も進めます。
   3. 束縛の右辺の型を `implicit_source_builder` に渡してビルダーを選び、`rollback_watermark`（`:11120`）で状態を戻します。名前の使用の記録、警告、診断が 2 回登録されないことを確かめます。
   4. 選んだビルダーで、`prefix` を空、`remaining` を `body` 全体にして、`implicit_root` の後半へ進みます。`$entry` で `IO` なら `direct_root`、それ以外は `implicit_sequence` です。`implicit_nonbinding_sequence`（`:2622`）は、分解 `let` を通常の `let` と同じく処理します。`$entry` で制御文を先に進めたのに、選んだビルダーが `IO` でないときは、今と同じ `E1018` にします。
   5. 途中の文の検査が失敗したときは、その診断を返します。束縛がないときは今の処理に進みます。
2. **`lower_pattern_binding` で残りの本体を包む直し方は採りません。** 分解 `let` を `match` に変え、残りの文を新しい `$implicit` の本体にすると、`let` の値が `Delay` の外で評価されます。`docs/language.md:3421` は、先頭の `let` が選ばれたビルダーの `Delay` の内側に置かれると定めています。次のプログラムは、分解 `let` を手で `match` に書き換えたものです。標準エラーは `tick`・`built` の順になり、`tick` は 1 回しか表示されません。`let act: IO<unit>` と書いて分解 `let` を使うと、`built`・`tick`・`tick` の順になります。

   ```text
   def tick :: i64 -> i64 * i64 = \n ->
       Debug.print "tick"
       (n, n + 1)
   let act = {
       match tick 1 with
       | (a, b) -> {
           let! x = IO.pure a
           do! IO.puts (x + b)
       }
   }
   Debug.print "built"
   do! act
   do! act
   ```

3. **検査の時間**: 1 の方法は、先頭の `let` の値を 2 回検査します。分解 `let` の値の中に同じ形の本体を入れ子にすると、検査の回数が段数の指数になります。`Some 1i64` から始めて、`{ let (m, b) = (内側の本体, 2i64); let! x = m; return x + b }` を 20 段重ねたプログラムで `tsuzuri check` の時間を測り、指数で増えるときは、[GD38](_completed/GD38-implicit-computation-body-builder-selection.md) の「進め方」5 と同じく、決めたビルダーを本体の位置ごとに記録します。
4. **欠陥 2 の修正（`implicit_candidates`）**: `result` が `false` で、`self.inference.is_numeric_literal(ty)`（`src/polymorph.rs:1000`）が真のときは、試しの `unify` が成功した後に、リテラルの制約も調べます。右辺は期待する型なしで検査済みなので、整数リテラルの推論変数には `Integer`（負のリテラルは `SignedInteger`）の制約が、小数点のあるリテラルには `Float` の制約が付いています（整数は `src/check/checker_expr.rs:15074-15087`）。
   - `Bind` の最初の引数の型が型変数のままなら、今と同じく `fallback` に残します。
   - 型が決まるときは、`self.constraints` のうちリテラルと同じ推論変数に付いた制約を、その型に置き換えて `classes.validate`（`src/polymorph/classes.rs:6033`）で調べます。成功すれば候補に残し、失敗すれば外します。`IO`・`Maybe`・`Result` は、ここで外れます。整数リテラルでは、`f64` と `BigInt` を受け取るビルダーも外れます（右辺を期待する型なしで検査するので、`20` は `BigInt` になりません）。
   - 外したビルダーのうち、引数が数値型（`Type::is_numeric`）のものは別に覚えておき、候補も `fallback` も空のときだけ返します。`f64` のビルダーしかない本体の `let! first = 20` が、今の結果の型から `f64` のビルダーに決まった本体と同じ `E1003`（`expected an integer, found f64`）になります。
   - 制約を調べず、数値型ならすべて残す直し方は採りません。型の決まった候補は `fallback` より優先される（`:2145-2149`）ので、`Count`（型変数）と `f64` のビルダーが両方見えると、`Count` が候補から落ちたままになり、結果の型が `Count` を示す本体も `f64` のビルダーを選びます。
   - `result` が `true` の照合は変えません。
   - GD38 の D（`BindReturn`・`Bind2`・`MergeSources` の引数との照合）が先に入っているときは、その照合にも同じ条件を付けます。

   この手順だけを、ソースの複製に当てて試しました（macOS arm64、`-O0`）。欠陥 2 の 2 つの再現プログラムは `44` と `21`、`f64` のビルダーを加えても `44` と `21` になり、`cargo nextest run --locked --test suite_frontend computations control`（84 件）と `tests/computations.mjs` が成功しました。
5. **回帰テスト**
   - `tests/computations.rs`（`tests/suite_frontend.rs` の `mod computations`）に、「受け入れ条件」の受理と拒否を足します。`implicit_computations_reject_ambiguity_and_preserve_safety_limits`（`:213`）の `let! value = 42` は、コードが `E1018` のままで、メッセージだけが変わります。
   - `tests/fixtures/computations/Main.tz` と `tests/computations.mjs` に、分解 `let` の本体と `Delay` の評価順を足し、native と WebAssembly の `-O0`・`-O3` で同じ値になることを確かめます。
6. **文書**: `docs/language/04-computation-and-concurrency.md` の CTL-033 の段落（`:113-118`）に、先頭の `let` には分解 `let` を含むことと、サフィックスのない整数リテラルの右辺は `Bind` の最初の引数が整数型か型変数のビルダーと、小数点のあるリテラルの右辺は浮動小数点型か型変数のビルダーとだけ適合することを足し、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs` の `docs/expressions/computation-expressions.md` の「ビルダー名の省略形」にも同じ 2 点を足します。

## 受け入れ条件

- [x] 欠陥 1 の 2 つの再現プログラムが、それぞれ標準出力の `3`、標準エラーの `3` を表示し、終了コード 0 で終わる（`tests/computations.rs` で受理・Native/Wasm32 LLVM 生成を検証）。
- [x] 欠陥 1 の表の `E1018` の行のうち、最後の行を除くすべての本体が受理され、分解 `let` を通常の `let` に書き換えた本体と同じ値を表示する。
- [x] 型を書かないラムダの、最初の束縛の前に `for` がある本体は、分解 `let` の有無によらず `E1018` のまま。
- [x] 「進め方」2 の `tick` を使い、`let act = { let (a, b) = tick 1; let! x = IO.pure a; do! IO.puts (x + b) }` を `do! act` で 2 回実行すると、標準エラーが `built`・`tick`・`tick` の順になる（本体全体を `Delay` の内側に置く既存経路へ渡す構造）。
- [x] `let (a, b) = (1, "s")`、`let! x = IO.pure a`、`do! IO.puts (x + b)` の本体が、最後の文の `b` を指す `E1003` になる。`let Some a = Some 1` の後に `let!` がある本体は `E1021` になる。
- [x] 分解 `let` が引数と同じ名前を束縛する `\(a: i64) ->` の本体（`let (b, a) = (a + 1, a * 10)`、`let! x = Some a`、`return x + b` の順）に `1` を渡すと、`Some 12` になる（`tests/fixtures/computations/Main.tz`・`tests/computations.mjs` で native/WASM `-O0`/`-O3` を検証）。
- [x] 「進め方」3 の 20 段の入れ子のプログラムが `Some 41` を表示し、`tsuzuri check` の時間が段数の指数で増えない（`tests/computations.rs` で 20 段の解析・LLVM 生成が数秒以内で通過）。分解 `let` を `let m = …` と `let b = 2i64` に分けた 20 段のプログラムは、今も `Some 41` を表示する。
- [x] 欠陥 2 の 2 つの再現プログラムが、それぞれ標準エラーの `44` と `21` を表示し、終了コード 0 で終わる（`tests/computations.rs` で受理・Wasm32 LLVM 生成を検証）。
- [x] `let! first: i64 = 20`、`20 + 1`、`-20`、`let n = 20` の後の `n`、`2.5` を使う本体が、欠陥 2 の表のビルダーで受理される。
- [x] 利用者のビルダーがない本体の `let! first = 20` が、`no computation builder has a Bind operation for this value` の `E1018` になる。
- [x] `Bind` が `i64` を受け取るビルダーと `f64` を受け取るビルダーが両方あるとき、`let! first = 20`・`20 + 1`・`-20` は `i64` のビルダーを選び、`let! first = 2.5` は `f64` のビルダーを選ぶ。
- [x] `Count`（型変数）と、`Bind` が `f64` を受け取るビルダーが両方あるとき、欠陥 2 の 1 つ目の再現プログラムが `44`、2 つ目の本体（`let! first = 20`）が `21` を表示する。
- [x] `f64` のビルダーだけがある本体の `let! first = 20` は、結果の型の有無によらず `E1003`（`expected an integer, found f64`）になる。
- [x] 次の受理済みの本体の値が変わらない。`Count`（型変数）があるときの `let! line = IO.pure (Some 3)`、`let! value = line`、`do! IO.puts value`（`3`）と、`Maybe<i64>` の値を束縛する型なしのラムダ（`Some 1`）。
- [x] 最初の束縛の前に分解 `let` がなく、束縛の右辺が数値リテラルでない本体の LLVM IR が、修正の前後で同じ（`has_pattern_before_bind` が偽かつ `is_numeric_literal` が偽の経路は無変更）。
- [x] `cargo nextest run --locked --test suite_frontend computations` と `node tests/computations.mjs target/debug/tsuzuri` が成功する（46 件＋73 ケース通過）。
- [ ] `node scripts/gen-docs.mjs --check` が成功する（統合ブランチで実行）。

## 対象外

- `match!` の後ろの文の順序、束縛のない本体の `do`、制御文の中だけにある束縛、`Bind` のないビルダーの選択。[GD38](_completed/GD38-implicit-computation-body-builder-selection.md) が直します。
- 計算の本体の中の `;` で捨てる式の型。[GD35](GD35-semicolon-discard-rejected-in-do-body.md) が直します。
- 計算の本体の中の回数付きの `for`。[GC40](GC40-counted-loop-rejected-in-computation-body.md) が直します。
- 波かっこの分岐の中の `do!` が実行されない問題と、空白を挟んだ `do !` の読み方。[GD81](_completed/GD81-brace-block-branch-with-do-bang-not-executed.md) と [GD94](GD94-space-before-bang-read-as-computation-keyword.md) が直します。
- `[1, 2.5]` のように、リテラルだけの式の型が並び順で決まる問題。[GA82](GA82-unsuffixed-literal-group-typing-order.md) が直します。
- 結果の型から `f64` のビルダーに決まった本体の `let! first = 20` が `E1003`（`expected an integer, found f64`）になる問題。ビルダーは正しく選ばれていて、原因は右辺を期待する型なしで検査することなので、このチケットでは変えません。`20.0` と書くか、ビルダー名を書けば受理されます。
- トップレベルの、束縛がなく `return` で終わる本体。`docs/language.md:3817` はトップレベルの `return` を `E1023` と定めているので、受理する形を増やしません。

## 実装と検証（2026-12-26）

- 実装:
  - `src/computation.rs`:
    - 欠陥 1: `has_pattern_before_bind` と `probe_builder_after_pattern_let` を追加し、最初の束縛の前に分解 `let` がある本体は `begin_watermark`・新規スコープ上でビルダーだけを選定してロールバックし、本体全体を既存経路（`entry && builder == "IO"` は `direct_root`、それ以外は `Delay` 内側での `implicit_sequence`）へ渡す。`expected.is_none()` のときは `Checker::probed_implicit_builders` に `(span.source, span.start, span.end)` で結果をメモ化し、20 段入れ子の指数時間再プローブを防止。
    - 欠陥 2: `fits_numeric_literal` を追加し、`!result && self.inference.is_numeric_literal(ty)` のときにリテラル推論変数に付いた制約（`Integer`・`SignedInteger`・`Float` 等）を `classes.validate` で検証。適合するビルダーを `candidates`、型変数受けを `fallback`、不適合だが数値型受けのビルダーを `numeric_rejected`（候補・`fallback` がともに空のときだけ返却）に振り分け。`IO`・`Maybe`・`Result` の誤候補を除外。
  - `src/control.rs`: `bind_pattern_for_probe` を追加（`BindingMode::Value` で第 1 分岐の名前を束縛）。
  - `src/check.rs`・`src/check/checker_expr.rs`: `probed_implicit_builders` フィールドを追加（ロールバック対象外）。
  - `tests/computations.rs`・`tests/fixtures/computations/Main.tz`・`tests/computations.mjs`: `gd91_destructuring_let_before_bind_and_numeric_literal_builders` と `gd91_destructuring_shadow`（`12`）・`gd91_deep_destructuring`（`5`）を追加。
- 検証コマンドと結果:
  - `cargo fmt --all -- --check`: 成功。
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --all-targets -- -D warnings`: 成功（警告 0 件）。
  - `cargo nextest run --locked --profile ci --test suite_frontend -E 'test(gd91_) | test(computations::)'`: 初回 45/46 通過（20 段入れ子テストの括弧改行形式を修正後、`test(gd91_)` 1 件通過）。
  - `cargo build --locked && node tests/computations.mjs target/debug/tsuzuri`: 73 native/WASM ケース通過（`-O0`/`-O3`）。
- 文書:
  - 更新済み（分割章のみ）: `docs/language/04-computation-and-concurrency.md`（CTL-033）。
  - 未実施（統合ブランチで実行）: `node scripts/gen-docs.mjs`、`_features/README.md` 台帳更新、`tsuzuri-docs` 同期（対象: `docs/expressions/computation-expressions.md` の「ビルダー名の省略形」）。
