# GD81: 波括弧ブロックの途中に置いた `if`・`match`・入れ子のブロックのブランチに `do!` を書くと、チェッカーがブランチを `IO` の値として組み立てて捨てるため、ブランチの文が診断なしに実行されない（`else` を省くと `E1003` で拒否される）

| 項目 | 内容 |
| --- | --- |
| ID | GD81 |
| 分類 | 不具合（コンピュテーション式の検査の誤り。書かれた入出力・`return` を診断なしに実行しない。正しいプログラムの誤った拒否） |
| 優先度 | P1（C スタイルの波括弧で書いた普通の関数で、入出力と `return` が診断なしに失われるため。メモリ安全性には影響しない） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 関連 | [G33](G33-spec-rule-ids-conformance.md)（SYN-003 と適合性テストを作った）, [W02](W02-break-in-do-function.md)（その場で実行する本体で `break`・`continue` の対象を外側のループにした）, [W31](W31-top-level-loop-before-do.md)（最初の束縛の型でトップレベルの制御文の扱いを決めた）, [W38](W38-top-level-plain-do-misplaced-e1003.md)・[W43](W43-plain-do-in-lambda-returns-unit.md)（`last_value_hints` を加えた）, [W46](W46-bare-do-body-ending-in-control-statement.md)（束縛のない本体を通常のブロックとして実行した）, [GD38](GD38-implicit-computation-body-builder-selection.md)（同じ `check_implicit` を変える。期待する型のビルダーが 1 つに決まる本体を扱う）, [GD35](../GD35-semicolon-discard-rejected-in-do-body.md)（`do!` のある本体の `式;` を、このチケットが扱う注釈のない束縛に変える。このチケットを先に直す。「進め方」1 を参照） |
| 親 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 承認済み（2026-12-24、D-76）: D1。`;` で終わる文でも、改行で終わる文と同じく、ブランチの `IO` の束縛をその場で実行する（案 A。「文書が定めること」を参照）。`IO` の値を捨てる今の動作を残し、`do!` を持つブランチの値を捨てる文を診断で報告する案 B は採らない |
| 影響 | 波括弧ブロック（関数・ラムダ式の本体、ブランチ、ループの本体、`tzroutine { }`）の最後ではない位置か、`;` で終わる位置（インデントブロックとトップレベルを含む）に、ブランチの中で `IO` の `let!`・`do!`・`match!` を使う `if`・`if let`・`match`・`select`・入れ子のブロックを書き、同じブロックの文の位置に `let!`・`do!` などがないプログラム |
| 主な影響ファイル | `src/check/checker_expr.rs`（`block_bindings`）, `src/computation.rs`（`check_implicit`、`implicit_root`）, `src/check.rs`（`Checker`）, `tests/computations.rs`, `tests/computations.mjs`, `tests/conformance/SYN/`, `docs/language/04-computation-and-concurrency.md`, `docs/architecture/02-build-cache-and-platform.md`, `tsuzuri-docs` |
| 再現 | 「現状」を参照 |

## 現状

以下の `tsuzuri` は dev ビルドの `target/debug/tsuzuri` です。実行したホストは macOS（arm64）だけで、Linux・Windows・x86-64 では実行していません。`Debug.print` は標準エラー出力へ、`IO.puts` は標準出力へ書きます。

### 欠陥 1: 値を使わない文に期待する型が渡らず、`do!` を持つブランチが `IO` の値になって捨てられる

ブロックの途中の式は、名前が `_` の `Binding` になります。その注釈が、文の形によって違います。

| 文の形 | 場所 | 注釈 |
| --- | --- | --- |
| インデントブロック・トップレベルの、改行で終わる文 | `src/parse_control.rs:480-497` | `unit` |
| インデントブロック・トップレベルの、`;` で終わる文 | `src/parse_control.rs:519-533` | なし |
| 波括弧ブロックの、`;` で終わる文と改行で終わる文 | `src/parser.rs:4941-4960`（2 つを区別しない） | なし |
| `Arena.cyclic g { ... }` の末尾の `式;` | `src/parser.rs:9043-9055` | なし |

注釈がない文では、次の順に誤った結果になります。

1. `implicit_computation_ahead`（`src/parser.rs:5520-5597`）は、そのブロックの文の位置にある `do!`・`let!` だけを数え、`if` の波括弧の中は `depth` で飛ばします。そのため、外側は通常のブロックになり、`{ do! ... }` のブランチだけがビルダー名のない計算（`$implicit`）になります。
2. `block_bindings`（`src/check/checker_expr.rs:1178-1180`）は、注釈を期待する型として式を検査します。注釈がなければ `None` です。
3. `direct_context`（`src/computation.rs:2055-2064`）は、期待する型がなければ `false` を返します。計算をその場で実行する `direct_root` は選ばれません。
4. `implicit_root` は、最初の束縛の右辺の型から `IO` を選び（`src/computation.rs:2493-2511`）、本体全体を `Delay` のクロージャに入れて `IO<unit>` の値を作ります（`:2573-2592`）。束縛 `_` は、その値を実行せずに捨てます。

ブランチの文はすべてクロージャに入るので、`do!` より前に書いた通常の呼び出しも実行されません。`return` は、関数からの `return` ではなく、ビルダーの `return` になります。

再現プログラム（`Main.tz`）です。2 つの関数の違いは、外側のブロックの書き方だけです。

```text
def braces :: i64 -> i64 = \p -> {
    if p > 0 {
        do! IO.puts "positive"
    } else {
        do! IO.puts "not positive"
    }
    5
}

def indented :: i64 -> i64 = \p ->
    if p > 0 {
        do! IO.puts "positive"
    } else {
        do! IO.puts "not positive"
    }
    5

do! IO.puts ("braces " + str (braces 1))
do! IO.puts ("indented " + str (indented 1))
0
```

`tsuzuri check Main.tz` は何も表示せずに終了コード 0 で終わります。`tsuzuri run -O0 Main.tz`、`-O3`、`-O0 --backend fast` の結果は、どれも次のとおりで、終了コードは 0、標準エラー出力は空です。

```text
braces 5
positive
indented 5
0
```

期待する結果は、`braces 5` の前にも `positive` の行がある 5 行です。根拠は次の 2 つです。

- SYN-003（`spec/rules/SYN.md:9`）: "A brace block and an indented block MUST be equivalent."
- `docs/language.md:2083`: 「戻り値の型が判明しており、かつその型にコンピュテーション式ビルダーが関連付けられていない関数本体（…）では、IO の `let!` や `do!` 構文をその場で直ちに順次実行する直接形式（direct style）が適用されます。」

### 実行されない形と、拒否される形

次の表の「本体」は、`def f :: i64 -> i64 = \p -> { 本体 }` に書き、`def main` から `do! IO.puts (str (f 1))` で呼びました。`AB` は `if p > 0 { do! IO.puts "x"; } else { do! IO.puts "y"; }` の略記です。`-O0`・`-O3`・`-O0 --backend fast` の結果は、どの行でも同じです。

コンパイラが受理し、ブランチを実行しない形です。wasm32 の `-O0`・`-O3` の標準出力も、この結果と同じです。

| 本体 | 実際の標準出力 | 期待する標準出力 |
| --- | --- | --- |
| `AB; 5`、`(AB); 5`、`@checked AB; 5` | `5` | `x`、`5` |
| `if p > 0 { Debug.print "in"; do! IO.puts "x"; } else { do! IO.puts "y"; }; 5` | `5`（標準エラー出力の `in` もない） | `x`、`5`（標準エラー出力に `in`） |
| `if p > 0 { do! IO.puts "x"; return 1; } else { do! IO.puts "y"; return 2; }; 5` | `5` | `x`、`1`（標準エラー出力に、最後の `5` が到達しないという警告 `W1003`） |
| `if p > 0 { let! n = IO.pure 3; Debug.print n; } else { do! IO.puts "y"; }; 5` | `5`（標準エラー出力の `3` もない） | `5`（標準エラー出力に `3`） |
| `if let Maybe.Some _ = Maybe.Some p { do! IO.puts "x"; } else { do! IO.puts "y"; }; 5` | `5` | `x`、`5` |
| `match p with \| 1 -> { do! IO.puts "x"; } \| _ -> { do! IO.puts "y"; }; 5` | `5` | `x`、`5` |
| `{ do! IO.puts "x"; }; 5` | `5` | `x`、`5` |
| `for _i in 0 ..< 2 do { AB; }; 5` | `5` | `x`、`x`、`5` |
| インデントブロックに `AB;` と `5` を 2 行で書く | `5` | `x`、`5` |

このほか、`select` のアーム、ラムダ式の本体、`tzroutine { }` の本体、`Arena.cyclic` の末尾の `式;`、トップレベルの `AB;` でも、native でブランチが実行されないことを確かめました。

コンパイラが誤って拒否する形です。

| 本体 | 診断 | 期待する標準出力 |
| --- | --- | --- |
| `if p > 0 { do! IO.puts "x"; }; 5` | `E1003: expected IO<unit>, found unit` | `x`、`5` |
| `if p > 0 { do! IO.puts "x"; return 1; }; 5` | `E1003: expected IO<an undetermined type>, found unit` | `x`、`1` |
| `if p > 0 { do! IO.puts "x"; } else { Debug.print "z"; }; 5` | `E1003: expected IO<unit>, found unit` | `x`、`5` |
| `let mut n = 0; if p > 0 { do! IO.puts "x"; n = 1; } else { do! IO.puts "y"; n = 2; }; n` | `E1014`（2 個。ブランチがクロージャになり、`n` が捕捉した変数になる） | `x`、`1` |
| `for _i in 0 ..< 3 do { if p > 0 { do! IO.puts "x"; break; } else { do! IO.puts "y"; }; }; 5` | `E1023: break can only target an enclosing for or while loop ...` | `x`、`5` |
| `if p > 0 { for _i in 0 ..< 2 do { Debug.print "i"; }; do! IO.puts "x"; } else { do! IO.puts "y"; }; 5` | `E1018: cannot infer the computation builder` | `x`、`5`（標準エラー出力に `i` が 2 行） |

2 つの表の期待する結果は、`if`・`match` などの文の先頭（`for` の行では、ループの本体の中の文の先頭）に `let _: unit =` を付けたプログラムを native の `-O0` で実行した出力です。この書き方は、修正までの回避策にもなります。

次の形では、この欠陥は起きません。

- インデントブロックで、`AB` を `;` なしで 1 行に書く。
- 同じブロックの文の位置に、別の `do!`・`let!`・無修飾の `do` があるか、ブロックが `return 5;` のような `return` で終わる。ブロック全体が計算になり、`direct_block`（`src/computation.rs:1739`）がどの文にも `unit` の注釈を付けるためです。関係のない `do!` を 1 つ足すか消すかで、`AB;` が実行されるかどうかが変わります。
- 最初のブランチかアームの型が、束縛を使わずに `unit` に決まる（`if p > 0 { Debug.print "t"; } else { do! IO.puts "y"; }; 5`）。2 番目のブランチは `unit` を期待して検査されるためです。`match` のアームの順序を入れ替えると、結果が変わります。
- `for`・`while` の本体に `do!` を直接書く。`do!` を実行する `unit` の関数をブランチから呼ぶ。

### 文書が定めること

- 波括弧ブロックの改行で終わる文: SYN-003 により、インデントブロックの同じ文と等しくなければなりません。インデントブロックの文には `unit` 型が要求され（`docs/language.md:174`）、`do!` はその場で実行されます。別の読み方はありません。
- `;` で終わる文: 読み方が 2 通りあります。
  - その場で実行する読み方: `docs/language.md:2083` は、本体の型だけを条件にしていて、`do!` の位置や文の終わり方を条件にしていません。`tsuzuri-docs` の `docs/expressions/computation-expressions.md:159` も「**その場で即時実行**します」と書いています。
  - 値を捨てる読み方: `docs/language.md:3435`（CTL-035）は、期待する型のない `if` のブランチや `match` のアームでも、束縛の右辺の型からビルダーを選ぶと定めます。`:2059` は、`IO` の値を「破棄するだけの段階では、実際の I/O 処理は一切実行されません」と定めます。
- どちらの読み方でも、同じブロックに無関係な `do!` があるかどうかで `AB;` の動作が変わることは、どの文書にも書かれていません。承認した案 A（その場で実行する）は、この違いもなくします。

### 形式モデルでの反例

モデルが扱うのは、`do!`・`unit` の関数呼び出し・`if`・ループの文だけです。`match`・`if let`・`let!`・`return` は、上の表のプログラムで確かめました。Lean 4 の定理（`brace` が波括弧ブロック、`layout` がインデントブロック、`none` が拒否）です。

```text
theorem cex_brace_drops_effect : brace progIf = some [] := by decide
theorem cex_brace_not_equivalent_to_layout : brace progIf ≠ layout progIf := by decide
theorem cex_brace_rejects_if_without_else : brace progIfOnly = none ∧ layout progIfOnly = some [1] := by decide
theorem cex_other_statement_changes_meaning :
    brace progDoBefore = some [0, 1] ∧ brace progIf = some [] := by decide
```

F* の補題です。

```text
let cex_brace_drops_effect () : Lemma (braces prog == Some [] /\ indented prog == Some [1] /\ spec_l prog == [1]) =
let cex_in_loop () : Lemma (braces [Loop 2 prog] == Some [] /\ spec_l [Loop 2 prog] == [1; 1]) =
```

文を `unit` で検査すれば、モデルのどのプログラムでも書いた順にすべての文が実行されること（`layout_refines_spec`）と、`if`・ループの下に `do!` がなければ 2 つのブロックの結果が等しいこと（`brace_sound_without_bind`）は、証明できました。モデルが列挙した 222 個のプログラムを実際のコンパイラで動かすと、波括弧の 2 つの形（`;` と改行）は、どちらも 80 個を誤って拒否し、24 個で出力が欠けました。インデントの形は、すべて正しい結果でした。

## 進め方

この手順は、コードを読んで立てた計画で、実装して確かめたものではありません。改行で終わる文と `;` で終わる文を、同じ判定で扱います。型検査だけを変え、ほかの文の型付きの木と IR は変えないので（手順 2）、今正しく動くプログラムの実行時の費用は増えません。

1. **値を使わない文を `block_bindings`（`src/check/checker_expr.rs:1150`）で見分けます。** 条件は、名前が `_`、`provenance` が `Generated`、`pattern` と `annotation` がどちらもないことです。「欠陥 1」の表の注釈のない 3 か所は、すべてこの形です。利用者が書いた `let _ = 式` の `_` は `Provenance::User` なので（`src/parser.rs:709-715`）、対象になりません。
   - [GD35](../GD35-semicolon-discard-rejected-in-do-body.md) の「進め方」1 は、`do!` のある本体の `式;` を同じ形の束縛に変えます。今の `{ do! IO.puts "s"; (AB); 5 }` は、`(AB)` に `unit` の注釈が付くので `s`・`x`・`5` を出します。GD35 だけを先に直すと、コードを読むかぎり、この `(AB)` も実行されなくなります。そのため、このチケットを先に直します（GD35 の「依存」に書いています）。GD35 を直すときは、同じ束縛を検査する `implicit_prefix`（`src/computation.rs:2377-2438`）でも、ここの判定を使います。
2. **そのうち、値の位置に `$implicit` の計算がある文だけを、ヒントを期待する型にして検査します。** 値の位置は、`value_ends_in_do`（`src/computation.rs:1860-1881`）が調べる位置（`if`・`if let` のブランチ、`match`・`select`・`try` のアーム、ブロックの結果、`@checked` と丸括弧の中）と同じです。ヒントは新しい推論変数で、`last_value_hints`（`src/check.rs:13212`）と別のフィールドに積みます。ほかの文は、今と同じく期待する型なしで検査し、型付きの木と IR を変えません。
   - 構文解析で `unit` の注釈を付けるだけの修正は採りません。下の `keep` の `1 + 2;` や、`Maybe` の計算を捨てる文が `E1003` になります。
   - `last_value_hints` をそのまま使う修正も採りません。`direct_context` は、このヒントを見るとビルダーの型を調べずにその場で実行するため、`Maybe` の `let!` を持つブランチが `E1003` になります。無修飾の `do` があるトップレベルのコードの最後に `match` を置き、最初のアームに `{ let! x = m; return x }`（`m` は `Maybe<i64>`）を書くと、今もこの `E1003`（と、`return` の `E1023`）になります。
3. **ヒントを期待する計算では、最初の束縛の右辺の型でビルダーを決めます。** `check_implicit`（`src/computation.rs:1963`）で、ループの深さと `return` の対象を計算の境界のものに切り替える前（`:2007-2022`）に判定します。
   - `begin_watermark` と `rollback_watermark` を使い（同じ使い方が `:1988-2000` にある）、最初の束縛より前の `let` とその束縛の右辺だけを検査して、`implicit_source_builder` の結果を取り出してから元に戻します。前に制御文があっても、制御文は名前を加えないので飛ばします。
   - 結果が std の `IO`（`names.origin("IO") == ModuleOrigin::Std`。`:551` と同じ条件）なら、境界を切り替えずに、`unit` を期待して `direct_root` で検査します。これで、`return`・`break`・`continue`・`let mut` が外側の関数のものとして扱われ、`else` のないブランチも `unit` になります。
   - 束縛が制御文の中だけにある本体（今は `E1018`）も、`unit` を期待して `direct_root` で検査します。束縛がどこにもない本体は、今の経路のままにします。
   - それ以外のビルダーと、判定できない本体は、期待する型なし（`None`）で今の経路に渡し、できた値の型をヒントと単一化します。
   - 1 つ目のブランチでヒントが `unit` に決まった後のブランチにも、同じ判定を使います。結果が `unit` の操作を持つビルダーがあるプロジェクトで、2 つ目以降の `do! IO.puts` がそのビルダーの計算になるのを防ぐためです。
   - 新しい関数には、近くの関数と同じく `#[inline(never)]` を付けます。`"IO"` という名前で判定する場所が増えるので、`tests/std_name_ledger.rs` の表に行を加えます。
4. **今受理しているプログラムの結果を変えないことを確かめます。** 次のプログラムは、今も修正後も、標準エラー出力に `maybe`・`7`・`5` の 3 行を出し、標準出力は空で、終了コードは 0 です（今の結果は `-O0`・`-O3`・`-O0 --backend fast` で確かめました）。

   ```text
   def make :: i64 -> [i64] = \n -> new [i64](n, \i -> i)

   def keep :: Maybe<i64> -> i64 = \m -> {
       1 + 2;
       make 3;
       IO.puts "not run";
       IO { do! IO.puts "not run"; };
       let _ = if true { do! IO.puts "not run"; } else { do! IO.puts "not run"; };
       if true { Debug.print "maybe"; let! x = m; Debug.print x; return x } else { return 0 };
       5
   }

   Debug.print (keep (Maybe.Some 7))
   ```

   次の形も、今の結果を保ちます。

   - `{ do Debug.print "a"; 42 };`（束縛のない計算。`a` を出し、`42` を捨てる）。
   - 波括弧ブロックの、改行で終わる `n + 1`（受理して値を捨てる）。
   - `Bind :: i64 -> (i64 -> unit) -> unit` と `Zero :: unit` を持つビルダー `Step.tc` があるプロジェクトの、`if p > 0 { let! v = 41i64; Debug.print v; } else { let! v = 42i64; Debug.print v; };`（`Step` の計算として実行し、標準エラー出力に `41` と、`Zero` の本体の出力を出す）。

   一方、次の動作は変わります。どちらも、インデントブロックの改行で終わる形の今の結果と同じになります。

   - `if p > 0 { do! IO.puts "x"; } else { IO.puts "y" };` は `E1003`（`expected unit, found IO<unit>`）に、`i64` を返す関数のブランチの `do! ...; return "s";` は `E1003`（`expected i64, found string`）になります。どちらも、今はブランチの文を実行せずに受理しています。
   - `IO<unit>` を返す関数の本体に `AB;` と `IO.puts "c"` を書くと、`AB` は、返した値を実行するときではなく、関数を呼んだときに実行されます。[GD38](GD38-implicit-computation-body-builder-selection.md) の「進め方」3 を先に当てた場合は、この本体は全体が `IO` の計算と読まれ、`IO.puts "c"` の `E1003` になります（`IO { ... }` と名前を書いた本体は、今もこの `E1003` です）。
5. **回帰テストを加えます。**
   - `tests/computations.rs`（`suite_frontend` の `computations` モジュール）: 「実行されない形と、拒否される形」の 2 つの表の本体と、手順 4 のプログラムをすべて受理すること。手順 4 の 2 つの `E1003`。`analyze_modules` と `with_builder`（`:1350`）を使います。
   - `tests/computations.mjs`: 上の再現プログラム、2 つの表、`tzroutine`・`select`・ラムダ式・トップレベルの形、手順 4 のプログラムを実行し、標準出力・標準エラー出力・終了コードを比べます。native の `-O0`・`-O3` と wasm32 の `-O0`・`-O3` で実行し、`--backend fast` は対応するホストだけで実行します。これらのプログラムはホストに依存する処理を含まないので、期待する値はどのホストでも同じです（macOS arm64 以外では未実行）。
   - `tests/conformance/SYN/SYN-003-brace-statement-runs-do-bang.tz`: 上の再現プログラムに `// rule: SYN-003` と `// expect: stdout "positive\nbraces 5\npositive\nindented 5\n0\n"` を付けます。`node scripts/check-spec.mjs --write` で `spec/rules/SYN.md` の表を更新します。
6. **文書を直します。**
   - `docs/language/04-computation-and-concurrency.md` の「ビルダー名を省略した本体」: CTL-035 の段落に、値を使わない文のブランチ・アーム・入れ子のブロックでは、最初の束縛が `IO` ならその場で実行し、ほかのビルダーなら計算を組み立てて値を捨てることを加えます。`node scripts/gen-docs.mjs` で `docs/language.md` を作り直します。
   - `docs/architecture/02-build-cache-and-platform.md` の「エントリー」の `last_value_hints` の説明に、新しいヒントとの違いを加えます。
   - `tsuzuri-docs`: `docs/expressions/computation-expressions.md` の「ビルダー名の省略形」と、`docs/syntax/lexical-structure.md` の「ブロック途中の `unit` 型強制と値の破棄」に、同じ規則を加えます。

## 受け入れ条件

- [x] 「欠陥 1」の再現プログラムが、標準出力に `positive`・`braces 5`・`positive`・`indented 5`・`0` を出し、標準エラー出力が空で、終了コード 0 で終わる（native の `-O0`・`-O3`・`-O0 --backend fast`）。
- [x] 「実行されない形と、拒否される形」の 2 つの表のすべての本体が、期待する結果になる（native と wasm32 の `-O0`・`-O3`）。
- [x] `select` のアーム、ラムダ式の本体、`tzroutine { }` の本体、`Arena.cyclic` の末尾の `式;`、トップレベルの `AB;` で、ブランチの `do!` が 1 回だけ実行される。
- [x] 手順 4 の `keep` と、その下の 3 つの形の標準出力・標準エラー出力・終了コードが、修正前と同じである。
- [x] `{ do! IO.puts "s"; (AB); 5 }` が、今と同じく `s`・`x`・`5` を標準出力に出す。
- [x] 手順 4 の 2 つの `E1003` が、書いたとおりの文で報告される。
- [x] `cargo nextest run --locked --test suite_frontend computations`、`cargo nextest run --locked --test suite_stdlib std_name_ledger`、`cargo nextest run --locked --test suite_ownership arena` が通る。
- [x] `node tests/computations.mjs target/debug/tsuzuri` が通る。
- [x] `node scripts/conformance.mjs target/debug/tsuzuri --rule SYN-003,CTL-032,CTL-033,CTL-034,CTL-035,CTL-036,CTL-037`、`node scripts/check-spec.mjs --require-markers`、`node scripts/gen-docs.mjs --check` が通る。
- [ ] `tsuzuri-docs` の変えたページで `scripts/check-docs.mjs` が通る（別リポジトリのため統合後に更新）。

## 実装と検証（2026-12-25）

- 変更ファイル:
  - `src/check.rs`: `Checker` に `last_value_hints` とは別の `discarded_do_hints: Vec<Type>` を追加。
  - `src/check/checker_expr.rs`: `Checker::new` で初期化し、`block_bindings` で注釈なしの生成 `_` 文かつ `computation::value_has_implicit_computation(&b.value)` が真の文に新しい推論ヒントを渡して検査。
  - `src/computation.rs`: `value_has_implicit_computation`（`value_ends_in_do` と同じ値位置を走査して `$implicit` を検出）、`is_discarded_do_hint`、`#[inline(never)] check_discarded_do`（境界切替前にウォーターマーク付きで最初の束縛の右辺ビルダーを試行し、std の `IO` または制御文内の束縛のみなら `unit` を期待して `direct_root` で直接実行、それ以外は期待型なしで構築してからヒントと単一化）を追加。
  - `tests/std_name_ledger.rs`: `src/computation.rs` の `check_discarded_do` の `IO` 判定エントリを登録。
  - `tests/computations.rs`: `gd81_discarded_brace_block_branches_run_io_binds_directly` を追加（両表・`Step.tc`・2 つの `E1003`・`select`/`Arena.cyclic`/`tzroutine`/ラムダ/トップレベル）。
  - `tests/computations.mjs`: 再現プログラムと `keep` の `-O0`・`-O3` 実行検証を追加。
  - `tests/conformance/SYN/SYN-003-brace-statement-runs-do-bang.tz`・`spec/rules/SYN.md`・`spec/README.md`: SYN-003 適合テストを追加・登録。
  - 文書章ファイル: `docs/language/04-computation-and-concurrency.md`、`docs/architecture/02-build-cache-and-platform.md`。
- 検証コマンドと結果:
  - `cargo fmt --all -- --check`: ok
  - `cargo clippy --workspace --lib --bins -- -D warnings`: ok
  - `node scripts/check-spec.mjs --write` / `node scripts/check-spec.mjs --require-markers`: `ok (273 active, 28 retired, 288 tests)`
  - `cargo test --locked --test suite_frontend -- computations`: `45 passed; 0 failed`（初回 44/45、`gd81` のテスト内の構文と wasm テストランナーの `IO.puts` 制約を修正後 1/1 passed）
  - `cargo test --locked --test suite_stdlib -- std_name_ledger`: `6 passed; 0 failed`
  - `cargo test --locked --test suite_ownership -- arena`: `27 passed; 0 failed`
  - `node tests/computations.mjs target/debug/tsuzuri`: `-O0`・`-O3` 各 71 件、GD81 再現・`keep` ok
  - `node scripts/conformance.mjs target/debug/tsuzuri --rule SYN-003,CTL-032,CTL-033,CTL-034,CTL-035,CTL-036,CTL-037`: `11 tests, 11 ok, 0 failed`
- 逸脱・補足:
  - `value_ends_in_do` は無修飾の `do` のみを対象とし `do!` を検出しないため、同じ値位置を走査して `$implicit` を検出する `value_has_implicit_computation` を別途定義。
  - `tsuzuri-docs`（別リポジトリ）の更新対象: `docs/expressions/computation-expressions.md`（`ビルダー名の省略形`）、`docs/syntax/lexical-structure.md`（`ブロック途中の unit 型強制と値の破棄`）。

## 対象外

- 波括弧ブロックの改行で終わる `unit` でない式（`n + 1`、`IO.puts "x"`）を、インデントブロックと同じ `E1003` にすること。今受理しているプログラムを拒否する変更なので、別に決めます。
- `let _ = if ... { do! ... } else { ... }` のように、利用者が値を束縛する形。CTL-035 のとおり、`IO` の値のままにします。
- 結果が `unit` の操作を持つビルダーがあるプロジェクトで、インデントブロックの改行で終わる `AB` が `E1018` になること（`docs/language.md:3432` が、`unit` のアームの本体をそのビルダーが組み立てると定めています）。
- 最初の束縛より前に分配束縛の `let` がある本体の `E1018`: [GD91](../GD91-implicit-builder-inference-destructuring-let-and-literals.md)。
- 捕捉した `let mut` への代入で出る `E1014` の note の誤り: [GA86](../GA86-e1014-note-for-captured-let-mut.md)。
- `IO<T>` や `Maybe<T>` を返す関数のように、期待する型のビルダーが 1 つに決まる本体で、束縛が制御文の中にだけあるときの読み方と、`match!` の後ろの文の展開: [GD38](GD38-implicit-computation-body-builder-selection.md)。GD38 は、期待する型が `unit` の位置とトップレベルのコードを変えず、期待する型のない文は扱わないので、「欠陥 1」は GD38 の後も残ります。
- `do!` のある本体で、`unit` でない値を捨てる `x + 10;` が `E1003` になること: [GD35](../GD35-semicolon-discard-rejected-in-do-body.md)。
- ビルダーの計算の `while let`: [GD25](GD25-while-let-in-builder-recurses-instead-of-while.md)。
- `let _ = e` と `e;` が所有値を解放する時点: [GB91](../GB91-drop-order-spec-and-implementation-mismatches.md)。
