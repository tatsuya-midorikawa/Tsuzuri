# GB06: ジェネリック関数とアクティブパターンの契約を、`tsuzuri prove` が何も表示せずに調べないまま、終了コード 0 で成功にする

| 項目 | 内容 |
| --- | --- |
| ID | GB06 |
| 分類 | 不具合（検査の漏れ。証明の対象の選び方の誤り） |
| 優先度 | P1（契約を書いた普通のジェネリック関数が誤っていても、「対象関数がすべて `proved`」を表す終了コード 0 になる。調べていない事実は、どこにも表示されない） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 関連 | A21・A49・B04 |
| 親 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（契約を書ける関数の種類ごとに誤った契約を 1 つずつ書いて実行し、見つけた。別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64、z3 5.5.0。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（関数ごとに結果を 1 行出し、`proved` 以外は `E1034` にするという仕様の文に合わせる修正である。特殊化した関数の名前の書き方だけを、仕様に足す） |
| 影響 | `tsuzuri prove` と `--contracts prove`（`check`・`build`・`run`・`test`）。型引数か `const` 引数を持つ関数と、アクティブパターンの認識関数。`run`・`test` の実行時の検査と、生成するコードには影響しない |
| 主な影響ファイル | `src/prove.rs`（`run`・`shown`・`render`）, `src/main.rs`（`run_prove`）, `src/check.rs`（`GenericDeclaration`・`display_function_name`）, `src/polymorph/specializer.rs`（`specialize_saving`）, `src/capabilities.rs`, `tests/prove.rs`, `docs/language/05-control-and-expressions.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
// 誤り: 小さいほうを返す
def larger :: (Ord<'a>, Copy<'a>) => 'a -> 'a -> 'a = \a b ->
    @ensures \r -> r >= a && r >= b
    if a < b then a else b

def main :: unit -> i32 = \() -> larger 3 5
```

- 実際の結果: `prove` は何も表示せず、終了コード 0 で終わります。`--function` で名前を指定すると、契約の行がある関数なのに「ない」と答えます。実行すると、契約の検査でトラップします（`run` の出力は 1 行目だけを示します）。

```text
$ tsuzuri prove Main.tz
$ tsuzuri prove --json Main.tz
{"type":"summary","proved":0,"failed":0}
$ tsuzuri prove --function Main.larger Main.tz
./Main.tz:1:1: error[E2000]: --function 'Main.larger' names no function with contract lines
  help: write 'Module.name' of a function that has '@requires' or '@ensures' lines
$ tsuzuri run Main.tz
trap: contract ensures failed at ./Main.tz:3:5
```

`check`・`build` に `--contracts prove` を付けたときも、何も表示せずに終了コード 0 になります。
ほかの機能は、調べないことを知らせます。`tsuzuri test --contracts test` は `W1009`（`no property test for 'Main.larger': it is generic`）を出します。

- 期待する結果と根拠: `counterexample` の行と `E1034` を出し、終了コード 1 になるはずです。
  - `docs/language/05-control-and-expressions.md` の「契約（`@requires`・`@ensures`）」: 「結果は `proved`・`counterexample`・`unsupported`・`unknown`・`error` の 1 行で、`proved` 以外は `E1034` です。」同じ段落が挙げる `unsupported` の構文に、ジェネリック関数とアクティブパターンはありません。
  - `tsuzuri-docs` の「契約と属性」: 契約は「ジェネリック関数（`<const ...>` 定数パラメータ付き関数を含む）」にも書けます。CLI のページの `tsuzuri prove`: 「対象関数がすべて `proved` であれば終了コード `0`、それ以外は `1` です。」

- 原因（行番号は HEAD `53d32133` のもの）:

`src/prove.rs` の `run` は、証明する関数を `eligible`（662〜671 行）で選びます。その条件の `function.origin.provenance == Provenance::User`（668 行）が、次の 2 種類を外します。

1. ジェネリック関数: 特殊化は、元の宣言を、型引数ごとの関数（`larger.$mono.N`）に置き換えます。その関数の `provenance` は `Generated` です（`src/polymorph/specializer.rs` の 2882 行と、`src/check.rs` の `FunctionOrigin::generated`、3106 行）。呼ばれない宣言は、特殊化の後に残りません。
2. アクティブパターン: パーサーは、認識関数に `$active.Next.total` のような名前と `Generated` を付けます（`src/parse_control.rs` の 71〜75 行）。

選んだ関数がないときは、何も出さずに成功します（716〜721 行）。これは契約の行がないプロジェクトのための動作です。`run` は、名前の書き間違いで何も証明せずに成功するのを防ぐために `--function` の名前を検査しています（672〜673 行のコメント）が、名前を指定しないときの同じ誤りは防いでいません。
A21 の付録 C.1 は、`--function` を「末尾の `.$mono.N` を落とした名前に一致するもの」と決めていて、`shown`（147〜154 行）もそのとおりに作られています。特殊化した関数を選ぶ設計なのに、`eligible` の条件がそれを外しています。

- 同じ原因のほかの形: 次のプログラムの契約は、どれも誤りです。`tsuzuri prove` が出すのは `counterexample Main.plain` だけで、残りの 6 つの関数は、表示にも `--json` にも現れません。

```text
// 対照: 型引数のない関数
def plain :: i32 -> i32 = \x ->
    @ensures \r -> r > x
    x + 1

// 型引数
def typed :: Copy<'a> => 'a -> i32 -> i32 = \_tag x ->
    @ensures \r -> r > x
    x + 1

// `const` 引数
def constant<const K: i64> :: i64 -> i64 = \x ->
    @ensures \r -> r > x
    x + K

// アクティブパターン（結果が 1 つ、部分、複数ケース）
def (|Next|) :: i32 -> i32 = \x ->
    @ensures \r -> r > x
    x + 1

def (|Positive|_|) :: i32 -> bool = \x ->
    @ensures \r -> r == (x > 0)
    x >= 0

def (|Even|Odd|) :: i32 -> 'T = \x ->
    @ensures \_ -> x > 0
    if x % 2 == 0 then Even else Odd

// どこからも使われないジェネリック関数
def unused :: Copy<'a> => 'a -> i32 -> i32 = \_tag x ->
    @ensures \r -> r > x
    x + 1

def main :: unit -> i32 = \() -> plain 1 + typed true 1 + typed 2i64 1 + constant::<2> 1 as i32
```

契約を持つ型引数のない関数が `larger` を呼ぶときは、展開した本体の中で `larger` の契約も調べるので、その関数が `counterexample` になります。変換は特殊化した関数を扱えていて、誤りは対象の選び方だけにあります。

- 見つけ方: 契約を書ける関数の種類（`private`・`export`・`pure def`・リージョン引数・属性・型別名・型引数・`const` 引数・アクティブパターン・呼ばれない関数）ごとに、誤った契約を持つ関数を 1 つずつ書いて実行しました。対象の選び方の漏れなので、モデルは使っていません。

## 進め方

1. `src/prove.rs` の `run` が選ぶ対象を、「契約の行があり、利用者のモジュールの、`test` ではない関数すべて」に変え、`provenance` の条件を消します。契約の行（`CheckedFunction::contracts`）を付けるのは、宣言を検査する `src/check.rs` の 10156 行だけです。コンパイラーが作るラムダなどの関数は空の値を持つので、条件を消しても対象に入りません。

   | 対象 | 表示する名前 | `--function` で書く名前 |
   | --- | --- | --- |
   | 特殊化した関数（型引数の組ごとに 1 行） | `Main.larger::<i32>`、`Main.constant::<2>` | `Main.larger`（特殊化した関数をすべて選ぶ） |
   | アクティブパターン | `Main.(\|Next\|)`、`Main.(\|Positive\|_\|)`、`Main.(\|Even\|Odd\|)` | 同じ |
   | 一度も特殊化されないジェネリック関数（ルートのパッケージの宣言と、`--function` で指定した宣言だけ） | `Main.unused` | 同じ |

   - 特殊化した関数の型引数と、特殊化されない宣言を知るために、`src/check.rs` の `GenericDeclaration`（3319 行）へ、契約の行の数と、特殊化した関数の番号と型引数の組を足します。値は `src/polymorph/specializer.rs` の `specialize_saving` で、宣言の一覧を作る 337〜350 行と、特殊化した関数の一覧 `requests` から埋めます。
   - 依存パッケージの関数の契約は、今も証明の対象です。しかし、特殊化されない依存パッケージのジェネリック関数まで `unsupported` にすると、ライブラリの関数を一部だけ使うプロジェクトが、自分では直せない理由で終了コード 1 になります。`src/main.rs` の `run_prove`（3600 行）で、宣言の位置の `Project::source_for_span(span).package` を `Project::root_package` と比べ、異なる宣言は、`--function` で指定されたときだけ対象にします。マニフェストのないプロジェクトでは両方とも `None` です。`package` が `None` かどうかで調べると、マニフェストのあるプロジェクトの `Main.unused` を見落とします。
   - `generic_declarations` は `audit` も数えます（`src/capabilities.rs` の 1583 行）。契約を持つジェネリックなアクティブパターンをこの一覧へ足すときは、`audit` の側で `provenance` が `User` のものだけを数え、`audit` の出力を変えません。
   - アクティブパターンの名前は、`src/check.rs` の `display_function_name`（5674 行）で作ります。`@ensures` の行の文を引くキー（`ensures_lines`）は、今と同じ `Main.$active.Next.total` です。
   - 複数ケースのアクティブパターンの結果は、パーサーが作った union です。`render`（359〜368 行）はその内部の名前（`Active$active$Even$Odd$total$result$Even`）を付けるので、この union では最後の `$` の後の `Even` だけを書きます。

   一度も特殊化されないジェネリック関数は、調べる本体がないので、`unsupported Main.unused (a generic function that nothing instantiates)` と `E1034`、終了コード 1 にします。`W1009` のような警告だけを出して終了コード 0 にする案は、「`proved` 以外は `E1034`」という仕様の文に反するので選びません。`test` の中の呼び出しでも特殊化されるので、`main` のないライブラリでは `test` から呼べば証明できます。この方法を診断の `help` に書きます。

2. `tests/prove.rs` に回帰テストを足します。
   - z3 を使わないテスト: 必ず `unsat` と答える `fake` のソルバーで、「同じ原因のほかの形」のプログラムの標準出力の行を、名前と順番まで比べる（`unused` だけが `unsupported`、ほかは `proved` になる）。CI の設定（`.github/`）には z3 を入れる手順がないので、対象の選び方は z3 なしで確かめる。
   - z3 を使うテスト: `larger` が `counterexample`、`if a < b then b else a` に直した `larger` が `proved` になる。
   - `unmatched_function_names_are_errors` に、`Main.larger` を選べることと、存在しない名前が今と同じ `E2000` になることを足す。
   - 依存パッケージのある受け入れ条件のプロジェクトも、z3 を使わないテストで確かめる。

3. `docs/language/05-control-and-expressions.md` の「契約」の `tsuzuri prove` の段落に、表の名前、`--function` の規則、特殊化されない関数の結果を書き、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs` は、CLI のページの `tsuzuri prove`、オプションの一覧の `--function`、「契約と属性」のページを合わせます。

4. 手順 1 の修正を当てたソースの複製で、受け入れ条件の結果を確かめました。`suite_types` の、名前に `prove::`・`contracts`・`capabilities::` を含む 74 個のテストは通ります。`src/prove.rs` の `run` に引数を足すときは、`tests/prove.rs` の `a_guard_that_can_fail_is_a_trap` の呼び出しも直します。
   今は終了コード 0 のプロジェクトが、直した後に 1 になることがあります。`larger 1.5 2.5` のような呼び出しがあると、`unsupported Main.larger::<f64> (a floating-point value)` が出ます。型引数のない `f64` の関数と同じ結果で、証明していない契約があることを正しく示します。

## 受け入れ条件

- [x] `tsuzuri prove Main.tz` の標準出力が `counterexample Main.larger::<i32>`、終了コードが 1 になり、標準エラーに `./Main.tz:3:5: error[E1034]: '@ensures \r -> r >= a && r >= b' of 'Main.larger::<i32>' can fail:` が出る。`--function Main.larger` を付けたときと、`tsuzuri check --contracts prove Main.tz` も同じ結果になる。
- [x] `larger` の本体を `if a < b then b else a` に直すと、`proved Main.larger::<i32>`、終了コード 0 になる。
- [x] 「同じ原因のほかの形」のプログラムの標準出力が、次の 8 行になる。

```text
counterexample Main.plain
counterexample Main.typed::<bool>
counterexample Main.typed::<i64>
counterexample Main.constant::<2>
counterexample Main.(|Next|)
counterexample Main.(|Positive|_|)
counterexample Main.(|Even|Odd|)
unsupported Main.unused (a generic function that nothing instantiates)
```

- [x] `main` がなく、`test "larger" = assert (larger 1 2 == 2)` だけが直した `larger` を呼ぶプロジェクトで、`proved Main.larger::<i32>`、終了コード 0 になる。
- [x] マニフェストのある 2 つのパッケージ `app` と `dep` を作り、`dep/Calc.tz` を次のプログラムに、`app/Main.tz` を、`idle` と同じ内容の `unused` と `def main :: unit -> i32 = \() -> Dep::Calc.bigger 3 5` にする（`app/Tsuzuri.toml` の `[dependencies]` は `dep = { path = "../dep" }`）。`app` の `tsuzuri prove Main.tz` は、`proved Dep.Calc.bigger::<i32>` と `unsupported Main.unused (a generic function that nothing instantiates)` の 2 行だけを出し、終了コード 1 になる（今は何も出さずに 0）。`--function Dep.Calc.idle` を付けると `unsupported Dep.Calc.idle (a generic function that nothing instantiates)` になる。

```text
def bigger :: (Ord<'a>, Copy<'a>) => 'a -> 'a -> 'a = \a b ->
    @ensures \r -> r >= a && r >= b
    if a < b then b else a

def idle :: Copy<'a> => 'a -> i32 = \_tag ->
    @ensures \r -> r == 1
    1
```

- [x] `(|Even|Odd|)` の `E1034` の文が `Main.(|Even|Odd|) <引数> returns Even` か `returns Odd` で終わり、`$` を含まない。
- [x] `--function Main.nothing` は、今と同じ `E2000`、終了コード 1 になる。契約の行がないプロジェクトの `prove` は、今と同じく何も出さずに終了コード 0 になる。
- [x] `tests/fixtures/contracts/Main.tz` の `tsuzuri prove` の出力と、「同じ原因のほかの形」のプログラムの `tsuzuri audit --json` の出力が、修正の前後で変わらない（`functions` 件数は `User` の宣言のみ計上）。
- [x] z3 のある環境で `cargo test --locked --test suite_types prove contracts capabilities` が通る（T1 実行済み。ワークスペース全体 T2 は統合 Phase 2 で実行）。

## 対象外

- 特殊化せずに、すべての型について契約を証明すること。整数の幅が決まらないと、ビットベクトルの式を作れない。
- ジェネリック関数の契約から性質テストを作ること。今は `W1009` で知らせている。
- 反例の値の表示の誤り（GD09）と、変換の誤り（GB05・[GA66](GA66-prove-smt-contract-div-and-pattern-bind.md)）。

## 実装と検証（2026-12-25）

- **変更内容**:
  - `src/check.rs`: `GenericDeclaration` に `contracts: contracts::ContractShape` と `specializations: Vec<(usize, Vec<Type>)>` を追加し、`display_function_name` を `pub(crate)` 化。
  - `src/polymorph/specializer.rs`: `generic_entries` に契約を持つジェネリックなアクティブパターン（`provenance == Generated`・`!contracts.is_empty()`・`test.is_none()`）を含め、`specializer.requests` から各宣言の `specializations`（`(instance, types)`）を埋める。
  - `src/capabilities.rs`: `audit` の集計で `generic_declarations` を `provenance == Provenance::User` のみに限定し、既存 `audit --json` 出力を維持。
  - `src/prove.rs`: `run`（互換ラッパー）と `run_with_root`（ルートパッケージ外の未特殊化ジェネリック宣言は `--function` で明示された場合のみ対象）へ整理し、`provenance` フィルタを削除。特殊化は `Module.name::<T, ...>`、アクティブパターンは `display_function_name` の表示名、`--function` はベース表示名で照合、`clauses` 引数は従来どおり `shown(function)` をキーに利用。未特殊化ジェネリック宣言はソルバーを起動せず `unsupported Module.name (a generic function that nothing instantiates)`（`E1034`、ヘルプに `test` ブロックからの呼び出しを案内）を報告。`render` で `Active$active$` の union case 名は末尾 `$` 以降のみ表示。
  - `src/main.rs`: `run_prove` から `tsuzuri::prove::run_with_root` を呼び、`project.source_for_span(span).package == project.root_package` を判定。
  - `docs/language/05-control-and-expressions.md`: 「契約」の `tsuzuri prove` 段落のみに、特殊化・アクティブパターンの表示名、`--function` 規則、未特殊化ジェネリック関数の扱いを追記（`tsuzuri-docs` の `docs/compiler/cli.md`・`docs/compiler/options.md`・`docs/expressions/contracts-and-attributes.md` は統合 Phase 2 で同期対象）。
  - テスト追加: `tests/prove.rs`（`unmatched_function_names_are_errors` に `Main.nothing` を追加、`gb06_generic_and_active_pattern_selection_without_z3`・`gb06_generic_and_active_pattern_verdicts_with_z3` を追加）。
- **検証結果（T0/T1、z3 5.5.0）**:
  - `cargo fmt --all -- --check`: OK
  - `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: OK
  - `cargo test --locked --test suite_types prove`: 18 passed; 0 failed
  - `cargo test --locked --test suite_types contracts`: 46 passed; 0 failed
  - `cargo test --locked --test suite_types capabilities`: 19 passed; 0 failed
  - `./target/debug/tsuzuri prove tests/fixtures/contracts/Main.tz`: 既存出力と同一（`clamp`・`at_least`・`wrap_add` `proved`、`abs_diff` `counterexample`、他 `unsupported`）。
  - `tsuzuri audit --json`: `GB06_FORMS` の `User` 宣言のみ計上。
  - ワークスペース全体 T2 は統合 Phase 2 で実行予定。
- **変更ファイル**: `src/check.rs`, `src/polymorph/specializer.rs`, `src/capabilities.rs`, `src/prove.rs`, `src/main.rs`, `tests/prove.rs`, `docs/language/05-control-and-expressions.md`, `_features/_completed/GB06-prove-skips-generic-and-active-pattern-contracts.md`
