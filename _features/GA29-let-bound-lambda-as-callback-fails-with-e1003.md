# GA29: 型を書かずに `let` で束縛したラムダなど、仮引数の型がまだ決まっていない関数値を `Array.map`・`List.map`・`fold` などのコールバックへ渡すと、その型が `ref T` に決まり、`E1003` になるか、結果の型に `ref` が入る（`callback_adapter` の最初の単一化の試しが class 制約を見ない）

| 項目 | 内容 |
| --- | --- |
| ID | GA29 |
| 分類 | 不具合（型検査。受理されるべきプログラムを拒否する。制約のない本体では、ラムダを直接書いた形と違う型を黙って推論する） |
| 優先度 | P1（ラムダを `let` で束縛してから `Array.map`・`List.map`・`fold` へ渡す書き方が、CLI が使う edition 2028 で通らない。診断は、原因の `let` の行ではなく、結果の型を比べた離れた位置に出ることがある。回避は、`let` に型注釈を書くか、ラムダを引数の位置に直接書くことである。誤った値は出さない。D5） |
| 規模 | M（`src/check/checker_expr.rs` の `callback_adapter` の最初の試しの条件、その補助関数 1 つ、adapter の引数の組み立て 1 か所、D2 の条件 1 つ。テストは `tests/parameter_conventions.rs` に 3 つと、`conventions` の E2E に 1 つ。文書は言語仕様の 2 章と Tsuzuri-Reference の 3 ページ） |
| 依存 | [PW04](../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md) |
| 後続 | [GA31](GA31-inline-partial-application-as-read-callback-fails-with-e1003.md), [PW08](../_perfs/PW08-wave8-defects-found-by-the-functional-style-audit.md) |
| 関連 | [G99](_completed/G99-generic-call-result-as-ref-argument-fails-with-e1003.md)（外側の借用のヒントが、呼び出しの結果の型変数を早く `ref T` に決めた問題。経路は別で、判定の部品が共通）, [A27](_completed/A27-call-argument-reference-hint.md)（数値リテラルの型は参照にならない規則）, [A32](_completed/A32-annotated-reference-lambda-under-conventions.md)（読み取り callback へ渡すラムダの参照の注釈）, [A40](_completed/A40-reference-operands.md)（被演算子の参照を 1 段外す規則と、試しの後に class 制約を確かめる部品）, [W44](_completed/W44-literal-constraint-error-location.md)（リテラルの制約の失敗の位置）, [PR52](../_perfs/_completed/PR52-three-stage-array-pipeline-fusion.md)（項目 A。名前付き関数の adapter が捕捉を作らない）, [PR70](../_perfs/PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md)・[PX08](../_perfs/PX08-paired-style-benchmarks-and-special-case-ledger-test.md)・[PW07](../_perfs/PW07-wave7-general-mechanisms-for-functional-style-parity.md)（`let` で束縛したコールバックの性能。計測では、型注釈を書いてコンパイルを通した） |
| 親 | [PW08](../_perfs/PW08-wave8-defects-found-by-the-functional-style-audit.md)（Wave 8。トレイン 1 のレーン A の先頭。D2 は承認を得たときだけ入れる） |
| 状態 | todo |
| 起票 | 2026-12-17（関数型と手続型の書き方の対を測る調査の中で見つけた既存の問題。HEAD `83f62df9`） |
| 承認 | D2 だけ要（今受理されるプログラムの型が `[ref i64]` から `[i64]` に変わる）。ほかは不要（受理されるべきプログラムを受理する。「局所の `let` は単相で、残った型変数は後の使用で決まる」という言語の規則は変えない） |
| 影響 | edition 2027 以降のモジュール（CLI のプロジェクトはすべて edition 2028。`src/driver/project.rs:922`）で、仮引数の型がまだ型変数の関数値を、仮引数が `ref T` のコールバックへ渡す呼び出し。関数値は、型を書かない `let` のラムダ、その部分適用と `>>` の合成、`own 'a` を取る総称の名前付き関数（`def twice :: Add<'a> => own 'a -> 'a`）、総称の組み込み関数（`Int.max`）である。コールバックは、`BORROWING_APIS`（`src/check.rs:5577-5595`）の `Array`・`List` の `map`・`mapi`・`iter`・`iteri`・`fold`・`fold_back`（edition 2027 以降は読み取りの入口 `mapr` などに解決される）、明示参照の入口（`Array.mapr` など）、利用者の `own (ref 'a -> 'b)` を取る関数である。値のコールバック（`Array.filter`・`Array.exists`・`Maybe.map`・`Iter.map`・`_owned` の入口）と edition 2026 は当たらない |
| 手本にする既存実装 | `unifies_respecting_constraints`（`src/check/checker_expr.rs:753-777`。単一化の試しで型が決まった class 制約に、インスタンスの候補が残ることを確かめる。A40）、`result_allows_reference`（`:6343-6365`。G99。`constraints` と `call_constraints` の両方を見る）、`argument_hint` の A27 の分岐（`:6074-6080`。数値リテラルの型は参照先の型を取る）、`binds_annotated_reference`（`src/closures.rs:135-194`。A32。試しの解で制約を確かめてから参照を束縛する）。テストの形は `tests/parameter_conventions.rs:1902`（`annotated_reference_callbacks_over_number_literals`）と、`tests/features.mjs:1011` の `conventions`・`tests/fixtures/conventions/Main.tz:302-312` |
| 主な影響ファイル | `src/check/checker_expr.rs`, `tests/parameter_conventions.rs`, `tests/fixtures/conventions/Main.tz`, `tests/features.mjs`, `docs/language/03-types-and-memory.md`, `docs/language/01-overview-and-declarations.md`（ほかに Tsuzuri-Reference の docs/expressions/lambdas.md・docs/stdlib/collections/array.md・docs/stdlib/collections/list.md） |
| 再現 | 「現状」の「再現」を参照 |

## 実装者向け早見

- 直すのは `callback_adapter`（`src/check/checker_expr.rs:10041-10195`）だけである。
- edition 2027 以降では、`Array.map f xs` は読み取りの入口 `Array.mapr`（コールバックの型は `ref 'a -> 'b`）に解決される。`f` の仮引数の型がまだ型変数 `?v` のとき、`callback_adapter` の最初の試し（型をそのまま単一化する）が `?v := ref i64` で成功する。値の関数を adapter で包む 2 回目の試しには進まない。最初の試しは、`?v` に掛かる class 制約（数値リテラルの `Integer`、`Add` など）を見ない。
- 最初の試しを、「単一化で型が決まる class 制約に、インスタンスの候補が残るときだけ成功」に変える（D1）。失敗すれば、今ある 2 回目の試しが `?v := i64` に決めて adapter を作る。adapter の引数の参照外しは、要素の型がまだ決まっていなくても組めるように直接作る（D4）。
- 今通るプログラムの型を変える部分（D2）は承認が要るので、手順 4 に分けてある。
- **最初に読む**: `callback_adapter`（`:10041-10195`）、`unifies_respecting_constraints`（`:753-777`）、`result_allows_reference`（`:6343-6365`）、`coerce_argument`（`:6386-6439`）、`lambda`（`src/closures.rs:22-106`）、`tests/parameter_conventions.rs:1902` のテスト。

## 現状

起票時の調査（2026-12-17、HEAD `83f62df9`、`target/release/tsuzuri` は `tsuzuri 2026.12.14+stable.1`、macOS Arm64）。プログラムを 1 つずつ別のディレクトリの `Main.tz` に置き、`tsuzuri check <ディレクトリ> --no-kg` と `tsuzuri run <ディレクトリ>` で確かめた。CLI のプロジェクトは edition 2028 で読まれる（`src/driver/project.rs:922`、`src/syntax.rs:36`）。

### 再現

```text
let xs = [1, 2, 3, 4]
let scale = \v -> v * 3 + 1
Array.sum (ref (Array.map scale (ref xs)))
```

```text
Main.tz:3:27: error[E1003]: expected an integer, found ref i32
  3 | Array.sum (ref (Array.map scale (ref xs)))
    |                           ^
  note: required by this integer literal
    --> Main.tz:2:23
  2 | let scale = \v -> v * 3 + 1
    |                       ^
```

```text
def f :: ref [i64] -> i64 = \xs ->
    let scale = \v -> v * 3 + 1
    Array.sum (ref (Array.map scale xs))
f (ref [1, 2, 3])
```

```text
Main.tz:3:15: error[E1003]: expected i64, found ref i64
  3 |     Array.sum (ref (Array.map scale xs))
    |               ^
```

- ラムダを引数の位置に直接書いた形（`Array.map (\v -> v * 3 + 1) (ref xs)`）は通り、1 つ目のプログラムは `34` を出力する。
- `let scale: i64 -> i64 = \v -> v * 3 + 1` と型を書いた形も通る。
- 束縛の直後の `scale` の型は `an undetermined type -> an undetermined type` で、失敗した呼び出しの後は `ref i64 -> ref i64` である（`let u: unit = scale` の診断で読んだ）。

### 影響の範囲

- `xs` は `def f :: ref [i64] -> i64 = \xs -> …` の仮引数（要素は 1・2・3）、`scale` は `let scale = \v -> v * 3 + 1` である。
- 「今」は実測である。「直した後」の値は、言語の規則から手で計算した。
- ラムダを引数の位置に直接書いた形は、断りのない行ではすべて通り、「直した後」と同じ結果になる（実測。11・12・19・22・23・30 には、直接書いた形がない）。

読み取り callback（`Array`・`List` の `map`・`mapi`・`iter`・`iteri`・`fold`・`fold_back`）へ、数値リテラルか演算子の制約を持つ関数値を渡す形:

| # | 形 | 今 | 直した後 |
| --- | --- | --- | --- |
| 1 | `xs \|> Array.map scale \|> Array.sum`（関数の結果の式） | `E1003 expected i64, found ref i64`（位置はパイプライン全体） | 21 |
| 2 | `Array.sum (ref (Array.map scale xs))` | 同じ `E1003`（位置は `Array.sum` の実引数） | 21 |
| 3 | `let ys = Array.map scale xs` の後の `Array.sum ys` | 同じ `E1003`（位置は次の行の `ys`） | 21 |
| 4 | `let a = xs \|> Array.map scale \|> Array.sum`（`let` の右辺） | `E1003 expected an integer, found ref i64`（位置は `scale`、関連位置はリテラル `3`） | 21 |
| 5 | 「再現」の 1 つ目（トップレベル。配列はリテラル） | `E1003 expected an integer, found ref i32` | 34 |
| 6 | `Array.sum (Array.map scale xs)`（関数の結果の式） | 通る（21。adapter を通る） | 同じ |
| 7 | `xs \|> Array.filter (\v -> v > 1) \|> Array.map scale \|> Array.sum` | `E1003`（1 と同じ） | 17 |
| 8 | `let scale = \v -> v + v`（リテラルなし）で 1 の形 | `E1003`（1 と同じ）。比べる相手がない書き方では `E1005 no instance for Add<ref i64>` | 12 |
| 9 | `let both = \v -> v == v` を `Array.map` へ | `E1005 no instance for Eq<ref i64>` | `[true, true, true]` |
| 10 | 4 の形を 2 回書く | 1 回目で `E1003` | 42 |
| 11 | `let a: i64 = scale 3` の後に 4 の形 | 通る（`scale` が先に `i64 -> i64` に決まる） | 同じ |
| 12 | 4 の形の後に `scale 3` | `E1003` | 通る |
| 13 | `let total = Array.fold add 0 xs`（`add = \acc v -> acc + v * 2`）の後に `total` を返す | `E1003 expected i64, found ref i64`（位置は `total` を返す行） | 12 |
| 14 | `let total = xs \|> Array.fold add 0` | `E1003 expected an integer, found ref i64`（位置は `add`、関連位置はリテラル `2`） | 12 |
| 15 | `Array.fold add 0 xs`（関数の結果の式） | 通る（12） | 同じ |
| 16 | `Array.iter show xs`（`show = \v -> Debug.print (v + 1)`） | `E1003 expected an integer, found ref i64` | `2`・`3`・`4` を出力 |
| 17 | `xs \|> List.map scale \|> List.sum`（`xs: ref [\|i64\|]`） | `E1003`（1 と同じ） | 21 |
| 18 | `Array.mapi at xs`（`at = \i v -> i * 100 + v`） | 通る（`i` が `i64` に決まり、同じ型変数の `v` も決まる） | 同じ |
| 19 | `let add3 = add 3`（`def add :: Add<'a> => own 'a -> own 'a -> 'a`）で 1 の形 | `E1003`（1 と同じ） | 15 |
| 20 | `let h = inc >> dbl`（`inc = \a -> a + 1`、`dbl = \a -> a * 2`）で 1 の形 | `E1003`（1 と同じ） | 18 |
| 21 | `xs \|> Array.map (if xs.length > 1 then inc else dbl) \|> Array.sum` | `E1003`（1 と同じ） | 9 |
| 22 | `def twice :: Add<'a> => own 'a -> 'a` を 1 の形で渡す | `E1003`（1 と同じ） | 12 |
| 23 | `let total = Array.fold Int.max 0 xs` | `E1003`（13 と同じ）。`0i64` と書けば通る | 3 |
| 24 | `let m = Array.map scale` の後の `Array.sum (m xs)` | `E1003 expected i64, found ref an undetermined type` | 21 |

明示参照のコールバックへ渡す形:

| # | 形 | 今 | 直した後 |
| --- | --- | --- | --- |
| 25 | `xs \|> Array.mapr scale \|> Array.sum`、`let ys = Array.mapr scale xs` | `E1003 expected i64, found ref i64` | 21 |
| 26 | `def my_mapr :: own (ref 'a -> 'b) -> ref ['a] -> ['b]` へ `scale` | 同じ `E1003` | 21 |
| 27 | `def my_mapr :: own (ref i64 -> i64) -> …` へ `scale` | 通る（結果の型が先に決まるので adapter を通る） | 同じ |

制約のない本体（今は通るが、直接書いた形と型が違う）:

| # | 形 | 今 | 直接書いた形 | 直した後 |
| --- | --- | --- | --- | --- |
| 28 | `let same = \v -> v` の後の `let ys = Array.map same xs` | `ys: [ref i64]` | `[i64]` | `[i64]`（D2） |
| 29 | `let pair = \v -> (v, v)` で同じ | `[(ref i64 * ref i64)]` | `[(i64 * i64)]` | `[(i64 * i64)]`（D2） |
| 30 | `def same :: own 'a -> 'a` を `Array.map` へ | `[ref i64]` | – | `[i64]`（D2） |
| 31 | `let ys = Array.mapr same xs` | `[ref i64]` | `[ref i64]` | 変えない |
| 32 | `texts: ref [string]` への `let same = \v -> v` | `[ref string]` | `E1012` | 変えない |
| 33 | `texts` への `let ignore = \t -> ()`（`Array.iter ignore texts`） | 通る（`ref string -> unit`） | 通る | 変えない |

変わらない形（実測で今も通る）:

- 値のコールバック: `Array.filter keep`（`keep = \v -> (v & 1) == 0`。型は `i64 -> bool` に決まり、adapter を通らない）、`Array.exists`、`Maybe.map`、`Iter.map`、`Array.map_owned`、利用者の `own (i64 -> i64)` と `Copy<'a> => own ('a -> 'b)`。
- 型が先に決まっている関数値: `let scale: i64 -> i64 = …`、`\(v: i64) -> …`、本体が型を決める `\v -> v * 3 + 1i64`、`def scale :: i64 -> i64`、単相の部分適用 `let add3 = add 3`、名前付き関数の合成。どれも adapter を通る。
- 参照を受け取る関数値: `let f = \(x: ref i64) -> deref x * 2`、`let len = \t -> String.len t`（本体が `ref string -> i64` に決める）、`let show = \v -> Debug.print v`。型がそのまま合う。

## 原因

1. **`Array.map` は、edition 2027 以降では読み取りの入口に解決される。**
   - `Checker` は、名前を `BORROWING_APIS`（`src/check.rs:5577-5595`）で引き、`Array.map` を `Array.mapr :: own (ref 'a -> 'b) -> ref ['a] -> ['b]`（`std/Array.tz:454`）に置き換える。std の関数は `src/check/checker_expr.rs:15532-15553`、組み込み（`List.map` など）は `:15567-15583` である。
   - 置き換えた関数の型では、コールバックの型に引数規約 `[Read]` が付く（`read_callback_type`、`:15612-15629`）。
   - `Array.filter` は表にないので、値のコールバック `'a -> bool`（`std/Array.tz:308`）のままである。`keep` が通るのはこのためである。
2. **直接書いたラムダは、期待型の規約から値を読む。**
   - `lambda`（`src/closures.rs:22-106`）は、期待型 `[Read] ref 'a -> 'b` を受け取る。規約が `Read` で仮引数の型が参照のとき、仮引数を `read_value_parameters` に入れる（`:82-92`）。
   - 本体での使用は、参照を外した値になる（`finish_expression_with_soft`、`src/check/checker_expr.rs:798-806`）。`v * 3 + 1` は `i64` の演算である。
3. **`let` のラムダは、期待型なしで検査が終わる。**
   - 仮引数と結果は新しい型変数になり（`src/closures.rs:47-53`）、関数型は規約を持たない（`:342-350`）。
   - `v * 3` のリテラル `3` は、相手の被演算子の型を期待型として受け取る（`sibling_hint`。`src/check/checker_expr.rs:2059-2080`・`:2123-2132`）。`v` の型変数 `?v` がそのまま数値リテラルの型になり、`Integer` の制約と既定の型 `i32` を持つ（`:14685-14697`）。
   - `binary_type`（`:15776-15801`）は、両辺を同じ型にして `Mul`・`Add` の制約を足し、結果も `?v` にする。`scale` の型は `?v -> ?v` である。`\v -> v + v` は、`Add<?v>` だけを持つ `?v -> ?v` である。
4. **コールバックの実引数は、配列の後で検査される。**
   - 規約付きのコールバックの仮引数への実引数は、ほかの実引数の後へ回る（`callback_parameter` の判定で `callbacks` に入る。`:1434-1443`・`:6441-6453`。検査は `:1488-1510`）。パイプラインでは、左辺の型が先に仮引数へ入る（`apply_piped`、`:1403-1405`・`:5980-6015`）。
   - `scale` を検査する時点で、`'a` は `i64` に決まっている。「配列より先に検査されるから」ではない。
5. **`ref` が入るのは、`callback_adapter` の最初の試しである。**
   - `scale` は名前なので、`place_argument`（`:5844-5855`）が期待型なしで型 `?v -> ?v` を取り、`coerce_argument`（`:6386-6439`）が `callback_adapter` を呼ぶ（`:6401-6411`）。期待型が関数型の式（`if` の枝、型注釈のある `let`）は、`finish_expression_with_soft` が同じ関数を呼ぶ（`:829-834`）。
   - `callback_adapter` は、最初に、関数値の型と期待型をそのまま単一化して試す（`:10053-10060`）。`Inference::unify` は、未確定の型変数をどの型にも束縛し、class 制約を見ない（`src/polymorph.rs:746-775`）。関数型の単一化は規約を比べない（`:856-873`）。
   - そのため、`?v := ref i64` で試しが成功して確定する。値の関数を adapter で包む 2 回目の試し（`:10064-10096`。関数値の仮引数が参照でなく、期待型が `ref T` の位置では、参照先 `T` と単一化する）には進まない。
6. **その後の診断は、書き方で分かれる。** `scale` は `ref i64 -> ref i64`、`Array.map` の結果は `[ref i64]` になっている。
   - 結果の型が後で `i64` と比べられる書き方（表の 1〜3・7・13 など）: 比べた位置で `E1003 expected i64, found ref i64` になる。位置は `Array.sum` の実引数、パイプラインの左辺、関数の結果の式で、`scale` でも `let` の行でもない。キーワードの `ref (…)` は被演算子を期待型なしで検査し（`:3088-3097`）、パイプラインは左辺を先に検査するので、結果の型 `i64` は `scale` の検査より前に届かない。
   - 比べる相手がない書き方（表の 4・5・12・14・16）: 関数の本体の最後に class 制約を確かめる（`Checker::finish`、`src/polymorph.rs:4162`）。リテラル `3` の `Integer` の制約が `ref i64` で失敗し、`expected an integer, found ref i64` になる（`:4268-4296`）。主位置は、リテラルの型を決めた単一化の位置である（`:764-772` が、`callback_adapter` の渡した `scale` の位置を記録する。W44）。
   - 「再現」の 1 つ目が `ref i32` になる理由: 配列リテラル `[1, 2, 3, 4]` の要素の型を決める式がない。`finish` は最初に既定の型を当てるので（`:4163`。既定は `i32`。`docs/language/06-numerics-recursion-abi.md:25`）、制約を確かめる時点で要素は `i32` である。
   - リテラルのない `v + v`: `Add<ref i64>` のインスタンスがないので `E1005` になる。先に型の不一致があれば、そちらが出る。
   - 結果の型が先に `i64` に決まる書き方（表の 6・15・27）: 最初の試しは、`?v` を `ref i64` にした後で結果の `?v` と `i64` が合わず、失敗する。2 回目の試しが `?v := i64` で成功し、adapter を通って受理される。受理されるかどうかが、期待型の届く順序で決まっている。
   - 制約のない本体（表の 28〜30）: 最初の試しが成功し、どの制約も失敗しないので、`ref i64 -> ref i64` のまま受理される。
7. **演算子の規則は仕様どおりである。**
   - 被演算子が `ref T` のときに参照を 1 段外す規則（`docs/language/05-control-and-expressions.md:2344`）は、演算子を検査する時点で `T` の先頭の型が決まっている場合に働く。`v: ref i64` と決まっている本体の `v + v` と `v * 3 + 1` は `i64` である（実測）。
   - `let` のラムダの本体は、`?v` のまま検査が終わっている。後から `?v := ref i64` になっても、この規則は働かない。直すのは、`?v` を `ref i64` に決める側である。
8. **G99 との関係。** G99 は、外側の借用の仮引数のヒントが、内側の呼び出しの結果の型変数を早く `ref T` に決めた（`settle_argument_hint`・`argument_sees_result`）。このチケットの経路は `callback_adapter` で、別である。値の型に決まるべき型変数が `ref T` に決まる点と、判定の部品（「手本にする既存実装」）が共通である。

## 仕様（直した後の振る舞い）

対象は、edition 2027 以降のモジュールで、関数型の値を関数型が期待される位置（呼び出しの実引数、パイプラインの段、期待型が関数型の `if` の枝や `let`）へ渡すときである。その値の仮引数の型がまだ型変数 `?p` で、期待される関数型の同じ位置の仮引数が共有参照 `ref T` である場合に、`?p` を次のように決める。

- **S1（参照では制約を満たせないとき。D1・D3）**: `?p` を `ref T` に決めると、型が決まる class 制約のどれかにインスタンスの候補がなくなるとき、`?p` は `T` に決まる。
  - 制約は、数値リテラルの `Integer`・`SignedInteger`・`Float`、演算子の `Add`・`Mul`・`Eq` など、本体が足したものと、総称の関数の宣言が持つもの（`def twice :: Add<'a> => …`、`Int.max`）の両方である。
  - 関数値は adapter を通して渡される。adapter は、要素の参照から値を読んで関数値を呼ぶ。
  - 読み取り callback の位置でも、明示参照のコールバック（`Array.mapr`、利用者の `own (ref T -> U)`）の位置でも同じである。
  - `T` がまだ決まっていないとき（配列リテラルの要素、部分適用 `let m = Array.map scale`、コールバックが配列より前に検査される `Array.mapr scale xs`）も同じである（D4）。
  - `T` が Copy でないと、adapter の読み出しが `E1012` になる。型を書いた値の関数（`let f: string -> unit`）を渡したときと同じ診断である。
- **S2（読み取り callback で、制約がなく、要素が値で受け取る型のとき。D2。要承認）**: 読み取り callback（引数規約 `[Read]`）の位置で、S1 に当たらず、`T` が次のどちらかのとき、`?p` は `T` に決まる。
  - 数値リテラルの型（配列リテラル `[1, 2, 3]` の要素）。
  - 推論変数を含まず、Copy で、`def` の既定の読み取りの対象でない型（解放が要らず、型変数も関数型も含まない型。`i64`・`f64`・`bool`・それらのタプルなど）。
- **S3（それ以外）**: 今と同じく `?p` は `ref T` に決まる。
  - 読み取り callback で、`T` がヒープを所有する型（`string`・配列など）、型変数、まだ決まっていない型（数値リテラルの型を除く）のとき。表の 32・33 は変わらない。
  - 明示参照のコールバックで、制約がないとき。直接書いたラムダも参照を受け取るので、同じ型になる（表の 31）。
- **S4**: 仮引数の型が先に決まっている関数値は変わらない。値の型なら adapter を通り、`ref T` ならそのまま合う。
- **S5**: 同じ関数値の 2 回目以降の使用は、1 回目で決まった型に従う（局所の `let` は単相）。
- **S6**: edition 2026 のモジュールは変わらない（`Array.map` は値のコールバックのままで、`callback_adapter` を呼ばない）。
- **S7**: 診断のコードと文言は足さない。

## 進め方

1. **再現のテストを先に足す。**
   - 変更: `tests/parameter_conventions.rs` に、「テスト計画」の 3 つのテストを足す。
   - 確認: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership parameter_conventions::` で、「直した後に通る」行が HEAD で失敗し、「変えない」行が通ること。件数を控える。
2. **最初の試しに class 制約の確認を足す（D1・D3）。**
   - 変更: `callback_adapter` の最初の試し（`src/check/checker_expr.rs:10053-10060`）。
   - 内容: 型をそのまま単一化したときに、型が変わる class 制約のすべてにインスタンスの候補が残る場合だけ、成功として確定する。残らない場合は、今ある 2 回目の試しへ進む。
     - 判定は `unifies_respecting_constraints`（`:753-777`）と同じ規則にする。単一化の前後で型が変わった制約について、型がまだ型変数ならよしとし、そうでなければ `Classes::has_direct_candidate`（`src/polymorph/classes.rs:5705`）を確かめる。
     - 見る制約は、`self.constraints` と `self.call_constraints` の両方である（`result_allows_reference` と同じ）。総称の名前付き関数の宣言の制約は `call_constraints` に入る（`src/polymorph.rs:3651`）。
     - 2 回目の試しが失敗したときは、今と同じく値をそのまま返す。後の `same` が今と同じ単一化をするので、診断は今のままになる。
   - 確認: 手順 1 のテストのうち、要素の型が決まっている行（表の 1〜4・7〜10・12〜14・16・17・19〜23）が通ること。`cargo nextest run --locked --test suite_ownership parameter_conventions:: reference_operands::`、`--test suite_frontend frontend::`、`--test suite_stdlib arrays::` が通ること。
3. **adapter の引数の参照外しを直接組む（D4）。**
   - 変更: adapter の引数の組み立て（`:10097-10109`）。
   - 内容: 2 回目の試しで「関数値の仮引数を参照先 `T` と単一化した」位置を記録する。その位置の引数は、`coerce_argument` を呼ばず、`$convention` の局所（型 `ref T`）の参照外し 1 段（`TypedExprKind::Dereference`、型は参照先）を直接作る。ほかの位置は今のままにする。
   - 理由: `coerce_argument` は、期待型がまだ型変数のとき参照外しを入れず（`:6434`）、続く単一化が `ref ?t` と `?t` を比べて `E1015` になる。今は、関数値の仮引数が型変数なら最初の試しが必ず成功するので、この組み合わせは起きない。手順 2 の後は、配列リテラルの要素などで起きる。
   - 確認: 要素の型がまだ決まっていない行（表の 5・24・25・26 と、`let xs = [1, 2, 3]` を使う形）が通ること。
4. **読み取り callback の、制約のない型変数（D2。承認の後に進める）。**
   - 変更: `callback_adapter` の最初の試しの前。
   - 内容: 期待型の位置 i の規約が `Read`（`expected_parameters.convention(i)`）で、関数値の同じ位置の仮引数が型変数であり、`T` が S2 の型のとき、最初の試しを飛ばして 2 回目の試しへ進む。`T` の判定は、`Inference::is_numeric_literal`（`src/polymorph.rs:993`）か、`!Inference::is_open` かつ `Type::is_copy`（`src/check.rs:768`）かつ `read_by_default`（`:3556-3564`）が偽、である。
   - 確認: 表の 28〜30 が `[i64]` になり、31〜33 が変わらないこと。既存のテストの期待値を変えずに `parameter_conventions::` が通ること。
   - 承認が得られないときは、この手順を飛ばす。手順 6 の文書に、表の 28〜30 の型の違いを制限として書く。
5. **E2E を足す。**
   - 変更: `tests/fixtures/conventions/Main.tz`、`tests/features.mjs`（`conventions`）。
   - 確認: `cargo build` の後、`node tests/features.mjs target/debug/tsuzuri conventions` が通ること。
6. **文書を直す。**（「ドキュメント」）
7. **全体を確かめる。**
   - `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --workspace`、`node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`、`node scripts/check-pr-ready.mjs`。

次のどれかに当たったら、作業を止めて報告する。

- 手順 2 か 4 で、既存のテストの期待値を変えないと通らない。
- 手順 3 の adapter が、所有権検査・特殊化・コード生成のどこかで通らない（要素の型が後から決まる参照外しを扱えない）。
- `has_direct_candidate` が偽を返すのに、`finish` の制約の確認は通る class が見つかった（今通るプログラムの型が変わる）。

## テスト計画

期待値は、言語の規則と手計算で決める。コンパイラの今の出力を写さない。

- **`tests/parameter_conventions.rs`**（`check("2027", …)` と `check("2028", …)`。名前は案）
  - `open_callbacks_take_values_where_a_reference_cannot_meet_their_constraints`（S1）: 表の 1〜5・7〜10・12〜14・16・17・19〜26 を受理する。要素の型は、`ref [i64]` の仮引数と配列リテラルの両方で書く。`let probe: [i64] = ys` を足して、結果の型に `ref` が入らないことも確かめる。表の 1 と 13 は `check("2026", …)` でも受理する（edition 2026 の `Array.map`・`Array.fold` は値のコールバックである）。
  - `open_callbacks_keep_references_where_a_reference_fits`（S3・S4）: 表の 31〜33 と「変わらない形」を受理する。31 と 32 は `let probe: [ref i64] = ys`・`[ref string]` で型を確かめる。値の関数を Copy でない要素へ渡す形（`let f = \s -> s + s` を `[string]` の `Array.map` へ）は `E1012`、数値リテラルの本体を `[string]` へ渡す形は `E1003` である。
  - `unconstrained_open_callbacks_take_scalar_values_at_read_positions`（S2。手順 4 と同じコミット）: 表の 28〜30 で `let probe: [i64] = ys`・`[(i64 * i64)]` を受理し、`let probe: [ref i64] = ys` を `E1003` で拒否する。
  - 型を書かない `let` の形と、`let scale: i64 -> i64 = …` と書いた形で、ラムダから作られた関数（`lambda_functions`、`:1112`）が同じであることを確かめる。同じにならない理由が型検査の外にあるときは、その理由を PR の説明に書く。
- **`tests/fixtures/conventions/Main.tz` と `tests/features.mjs` の `conventions`**: `export def open_callbacks :: i64 -> i64` を足す。入力 `n` は 0・1・5 にする。`xs = [n, n + 1, n + 2]` に対して、次の値を桁をずらして合計する。期待値は `tests/features.mjs` の中で BigInt の式から計算する。
  - `xs |> Array.map scale |> Array.sum` は 9n + 12。
  - `xs |> Array.fold add 0`（`add = \acc v -> acc + v * 2`）は 6n + 6。
  - `[|n, n + 1|] |> List.map scale |> List.sum` は 6n + 5。
  - 総称の `twice` を渡す `Array.map` の合計は 6n + 6。
  - `Array.fold Int.max 0 xs` は、0 と n + 2 の大きい方。
  - `xs |> Array.mapr scale |> Array.sum` は 9n + 12。
  - 配列リテラルの形（要素の型がリテラルのまま渡る）: `let triple = \v -> v * 3` の後の `[1, 2, 3] |> Array.map triple |> Array.sum` は 18。
- **既存のテスト（変えずに通す）**: `tests/parameter_conventions.rs` の `map_reads_noncopy_elements_and_keeps_first_class_callback_conventions`・`all_read_callback_entry_points_accept_noncopy_elements`・`read_callbacks_cannot_escape_local_elements`・`annotated_reference_read_callbacks`・`annotated_reference_callbacks_over_number_literals`・`pass_through_calls_keep_their_types`、`tests/frontend.rs` の `g99_generic_call_result_as_borrowed_argument_borrows_temporary`、`tests/arrays.rs` の `pr52_named_function_read_callback_adapter`。

## ドキュメント

- `docs/language/03-types-and-memory.md` の、読み取り callback と adapter の段落（172〜176 行）に、仕様の S1〜S3 を足す。`let scale = \v -> v * 3 + 1` の後の `xs |> Array.map scale` を例にする。`let` で束縛した関数値を adapter を通して渡すと、adapter が関数値を捕捉することも書く（`@no_alloc` の関数では `E1031`。「対象外」）。
- `docs/language/01-overview-and-declarations.md` の、ラムダの引数の型の推論の段落（1059 行）に、`let` で束縛したラムダをコールバックへ渡す場合の 1 文と、上の節への参照を足す。
- 生成物の `docs/language.md` は、`node scripts/gen-docs.mjs` で作り直す。
- `Tsuzuri-Reference`:
  - `docs/expressions/lambdas.md` の「型注釈と双方向型推論」（72〜74 行）に、同じ規則を足す。
  - `docs/stdlib/collections/array.md`・`docs/stdlib/collections/list.md` の「コールバックの借用モード」の「既定の読み取りビュー」に、`let` で束縛したラムダを渡せることを 1 文で足す。
  - 確認: `TSUZURI_BIN=<path/to/tsuzuri> TSUZURI_REPO=<path/to/Tsuzuri> node scripts/check-docs.mjs docs/expressions/lambdas.md docs/stdlib/collections/array.md docs/stdlib/collections/list.md`。
- `README.md` と `docs/architecture/` は、書いてある内容が変わらないので直さない。

## 受け入れ条件

- [ ] 「再現」の 2 つのプログラムが通り、1 つ目は `34`、2 つ目は `21` を出力する。
- [ ] 「影響の範囲」の表の 1〜27 が、「直した後」の列のとおりになる。
- [ ] 表の 31〜33 と「変わらない形」が、今と同じ結果になる。
- [ ] （D2 が承認された場合）表の 28〜30 が `[i64]`・`[(i64 * i64)]` になる。承認されない場合は、言語仕様に型の違いが制限として書いてある。
- [ ] 「テスト計画」のテストが通り、既存のテストが期待値を変えずに通る。
- [ ] `node tests/features.mjs target/debug/tsuzuri conventions` が通る。
- [ ] `cargo nextest run --locked --workspace`、`cargo clippy --workspace --all-targets -- -D warnings`、`node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`、`node scripts/check-pr-ready.mjs` が通る。
- [ ] 「ドキュメント」の言語仕様の 2 章と、`Tsuzuri-Reference` の 3 ページが直っている。

## 対象外

- **`let` で束縛したコールバックの性能と `@no_alloc`。** adapter は関数値を捕捉するラムダと `Block` を作る（`:10166-10194`）。`@no_alloc` の関数では `E1031`（`this expression needs a closure environment`）になる（実測。型を書いた `let` の関数値を `Array.fold` へ渡した形）。既知のコールバックを見つける `call_specialization::target`（`src/call_specialization.rs:311-340`）は `Block` を見ない。[PW07](../_perfs/PW07-wave7-general-mechanisms-for-functional-style-parity.md) の計測では、`filter |> map` のパイプラインでコールバックを `let` に束縛した形（型注釈付き）は、融合が外れ、命令数が手続型の書き方の 1.91 倍だった。[PR70](../_perfs/PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md) が扱い、[PX08](../_perfs/PX08-paired-style-benchmarks-and-special-case-ledger-test.md) が測る。直接書いたラムダと、型がそのまま合う関数値（`Array.filter keep`）は、今も捕捉を作らない。
- **引数の位置に直接書いた部分適用。** `def add :: i64 -> i64 -> i64` に対する `Array.map (add 3) xs` は、`E1003 expected ref i64, found i64` になる（実測）。`let add3 = add 3` と束縛すれば通る。呼び出しの結果の型を、実引数の検査の前に期待型とそのまま単一化するためである（`call_expression_with_soft`、`:1368-1398`）。経路が別なので、別のチケットで扱う。
- **未確定の型の値の式を `ref 'a` の仮引数へ渡すラムダ。** `let show = \a b -> Debug.print (a + b)` は、束縛の行で `E1015 infinite inferred type` になる（実測）。`coerce_argument` が、型変数のままの値の型を `ref 'a` と単一化するためと見ている（`:6412-6416`。確かめていない）。別のチケットで扱う。
- **本体が値の型に決める関数値を、Copy でない要素へ渡す形。** `let is_a = \t -> t == "a"` は本体で `string -> bool` に決まり、`[string]` の `Array.map` へ渡すと `E1012` になる（実測）。直接書いた形は通る。`\(t: ref string) -> …` と注釈すれば通る。
- **明示参照のコールバックで、制約のある型変数と制約のない型変数の両方が `ref` の位置にある関数値。** 2 回目の試しは、どちらも値の型に決める（今の規則のまま）。直接書いた形は、制約のない方が参照になる。
- **`ref mut T` の位置（引数規約 `Mut`）。** adapter は共有参照だけを扱う。
- **edition 2026 の明示参照のコールバック。** edition 2026 のモジュールは adapter を作らないので、`Array.mapr scale xs` はこのチケットでは変わらない（確かめていない。edition 2026 は Rust の API からだけ選べる）。
- **`spec/rules/` への規則の追加。** 足すなら、G33 の手順で別に足す。
- **診断の位置と文言の変更。** 対象の形は受理されるので、診断は変えない。

## 落とし穴

- **Rust の API の既定は edition 2026 である。** `tsuzuri::analyze` は 2026 で検査するので、この問題を再現しない。テストは `check("2027", …)`（`tsuzuri::analyze_modules_with_edition`）か、CLI を使う。
- **結果の型が先に届く書き方は、今でも通る。** `Array.sum (Array.map scale xs)` を関数の結果の式に書くと通る（表の 6）。再現のテストは、パイプライン、`ref (…)`、`let` の右辺の形で書く。
- **型の確かめに、関数型の注釈を使わない。** edition 2027 以降では、`let probe: i64 -> i64 = scale` も adapter を通るので、規約の違う型を受理する。配列の型（`[i64]` と `[ref i64]`）で確かめる。
- **同じ型変数が複数の位置にある。** `Array.fold Int.max 0 xs` では、位置 0 の単一化で `Int.max` の型変数が初期値 `0` のリテラルの型と同じになる。制約は、全部の位置を単一化した後の状態で確かめる（`unifies_respecting_constraints` の形ならそうなる）。
- **2 回目の試しは、失敗しても何も変えない。** 値をそのまま返すと、後の `same` が今と同じように単一化し、結果は今と同じになる。型が変わりうるのは、最初の試しが新しく失敗し、2 回目の試しが成功する場合だけである。今通るプログラムでこれが起きるのは、`has_direct_candidate` が偽を返すのに `finish` の確認は通る class があるときで、停止の条件に挙げてある。
- **参照外しは 1 段だけにする。** `Self::autoderef`（`:10308-10318`）は参照をすべて外す。要素が参照の配列（`[ref i64]`）では、1 段だけ外す。
- **名前付き関数の adapter は捕捉を作らない（PR52 の項目 A）。** 手順 3 の変更は、`can_inline_direct_ref` の経路（`:10114-10165`）の引数にも同じく当てる。`pr52_named_function_read_callback_adapter` で確かめる。
- **E2E の fixture は、ラムダの本体で型を決めない。** `\v -> v * 3 + n`（`n: i64`）は本体で `i64` に決まり、この問題を通らない。リテラルだけの本体（`\v -> v * 3 + 1`）にし、入力 `n` は配列の要素に使う。

## 決定事項

- **D1**（委任で決定）: 直す場所は、`callback_adapter` の最初の試しにする。単一化で型が決まる class 制約にインスタンスの候補が残らないときは、試しを失敗にする。今ある 2 回目の試しが、型変数を参照先の型に決めて adapter を作る。
  - 理由: 原因の 1 か所だけを直す。呼び出しの実引数、パイプライン、`if` の枝、型注釈のある `let` のすべてが同じ関数を通る。判定の部品は A40・G99 のものを使う。
  - 採らない案 1: `let` のラムダを、渡す位置で検査し直す（一般化する）。局所の `let` は単相という規則（`docs/language/01-overview-and-declarations.md:1145`、`docs/language/06-numerics-recursion-abi.md:31`）に反する。
  - 採らない案 2: 型変数を、要素の型によらず常に値の型に決める。Copy でない要素で今通る形（表の 32・33）が `E1012` になる。Copy の配列を要素に持つ配列では、adapter が要素の配列を値として読むので、複製が増えうる（確かめていない）。
  - 採らない案 3: コールバックの実引数の検査を後へ回す。後回しは今もあり（「原因」の 4）、原因は順序ではない。
- **D2**（要承認）: 読み取り callback の位置で、制約のない型変数を、値で受け取る型の要素では値の型に決める（仕様の S2）。
  - 既定案: 入れる。直接書いたラムダと同じ型（`[i64]`）になる。`def` の仮引数が値で受け取る型（`read_by_default` が偽）と同じ基準なので、`def scale :: i64 -> i64` を渡したときとも同じになる。
  - 承認が要る理由: 今通るプログラムの型が変わる。`let same = \v -> v` の後の `Array.map same xs` の結果を `[ref i64]` として使うプログラム（`deref ys[0]` など）は、通らなくなる。
  - 別案: 入れない。今通るプログラムは変わらない。表の 28〜30 の型の違いが残るので、言語仕様に制限として書く。
- **D3**（委任で決定）: 明示参照のコールバック（`Array.mapr`、利用者の `own (ref T -> U)`）にも S1 を当てる。直接書いたラムダは、型の決まった参照の被演算子を 1 段外す規則で通るので、同じ結果になる。制約のない型変数は、直接書いたラムダと同じく `ref T` のままにする。
- **D4**（委任で決定）: adapter の引数の参照外しは、`coerce_argument` に任せず直接組む。配列リテラルの要素のように、要素の型がまだ決まっていないときにも adapter を作るためである。「再現」の 1 つ目がこの形に当たる。
- **D5**（委任で決定）: 優先度は P1 にする。G99（P2）より広く、`let` で束縛したラムダを `map`・`fold` へ渡す書き方の大半が当たる。回避があり、誤った値を出さないので、P0 にはしない。
- **D6**（委任で決定）: テストは `tests/parameter_conventions.rs`（`suite_ownership`）と `conventions` の E2E に置く。edition を選ぶ `check` の補助関数と、読み取り callback の既存のテストがそこにある。
- **D7**（委任で決定）: 性能と `@no_alloc` は、このチケットで扱わない（「対象外」）。型検査だけを直し、`let` で束縛した形が、型を書いた形と同じコードになるところまでを範囲にする。
