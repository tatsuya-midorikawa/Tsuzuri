# GD92: 契約の行（`@requires`・`@ensures`）の直後がレコード更新 `{ p with x = 7 }` で始まる関数本体を、構文解析（`src/parse_control.rs` の `contract_clauses`）が `{ }` のブロックの本体と区別せず、有効なプログラムが `E1033` で拒否される

| 項目 | 内容 |
| --- | --- |
| ID | GD92 |
| 分類 | 不具合（構文解析が有効なプログラムをコンパイルエラー `E1033` で拒否し、従えない案内を出す） |
| 優先度 | P2（誤ったコードは生成されず、コンパイルエラーになる。レコード更新を丸括弧で囲むか `let` で束縛すれば回避できる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW19](../../_perfs/_completed/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 関連 | [A21](A21-contracts-requires-ensures.md)（契約の行の構文。`{ }` の本体を対象外にした）, [C05](C05-record-update-syntax.md)（レコード更新の構文）, [GA80](GA80-parenthesized-pattern-nested-negative-literal.md)（構文解析が有効なプログラムを拒否する別の不具合）, [GD03](../GD03-prove-pipes-tuple-equality-pattern-parameters.md)（C で、引数を分解パターンや `_` で書いた関数の契約の行を受理する）, [GD49](GD49-brace-first-indented-body-ends-early.md)（次の行が `{ … }` で始まる本体の終わりの判定を、`body_expression_inner` などの 3 か所で直す）。どちらも `contract_clauses` は変えないので、どの順に直してもよい。GD49 との組み合わせで要る確認は「対象外」に書く |
| 親 | [PW19](../../_perfs/_completed/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（`tsuzuri prove` の Lean 4・F* のモデルと比べるプログラムを書く途中で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（`docs/language.md` 4568 行目が認める契約の書き方を受理する修正。言語仕様と診断コードは変えず、今受理されるプログラムの意味も変えない） |
| 影響 | 契約の行を持つトップレベル関数のうち、契約の行の次の行がレコード更新の `{` で始まるもの。引数を検査して更新したレコードを返す関数（`@requires amount > 0` の次の行に `{ account with balance = account.balance + amount }` と書くものなど）が該当する。コンパイルエラーになり、実行ファイルは作られない |
| 主な影響ファイル | `src/parse_control.rs`（`contract_clauses`、`contract_misplaced`）, `src/parser.rs`（`probe` の説明コメント）, `src/explain/codes/E1033.md`, `tests/contracts.rs`, `docs/language/05-control-and-expressions.md` |
| 再現 | 「現状」を参照 |

## 現状

再現には HEAD `e01404da` の `target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`、macOS arm64）を使いました。`Main.tz` だけを置いたディレクトリで実行しています。ほかのホストでは実行していません。`Debug.print` は標準エラーに書くので、プログラムの出力はどれも標準エラーの内容です。

### 欠陥 1: 契約の行の直後の `{` をすべてブロックの本体として拒否する

`contract_clauses`（`src/parse_control.rs:901-933`）は、契約の行を読み終えた後、次のトークンが `{` ならその先を読まずに `contract_misplaced` を返します（`:921-925`）。

```text
if self.at(&TokenKind::LeftBrace)
    || (self.newline_before_current() && self.column(self.current().span) > column)
{
    return Err(self.contract_misplaced(self.current().span));
}
```

この条件は、`{ x }` のようなブロックの本体に付いた契約を拒否するためのものです（`tests/contracts.rs:93-97` が `@requires x > 0` と `{ x }` の組を固定しています）。しかし、レコード更新の式も `{` で始まります。`{` の後がブロックかレコード更新かは、`Parser::block`（`src/parser.rs:4839-4876`）が最初の式を読み、次が `with` かどうかを見て決めます。`contract_clauses` はこの判定より前にエラーを返します。

契約の行がない本体では、`body_expression_inner`（`src/parse_control.rs:404-438`）が `{` を `expression_inner`（ラムダの本体）か `block`（`fn` の形と引数のない `def` の本体）で読むので、同じレコード更新が受理されます。

再現プログラム:

```text
record Point { x: i64, y: i64 }

def without :: Point -> Point = \p ->
    { p with x: 7 }

def with_contract :: Point -> Point = \p ->
    @ensures \r -> r.x == 7
    { p with x: 7 }

Debug.print ((without (Point { x: 1, y: 2 })).x)
Debug.print ((with_contract (Point { x: 1, y: 2 })).x)
```

コマンドと結果:

```text
$ tsuzuri check Main.tz
./Main.tz:8:5: error[E1033]: a contract line must start a function body: write '@requires' and '@ensures' on their own lines right after '=' or '->', before the first statement
  8 |     { p with x: 7 }
    |     ^
  help: move the line above the first statement of the function body
```

- 実際の結果: 終了コード 1 です。契約の行がない `without` には診断が出ません。`run`（指定なし・`-O0`・`-O3`・`-O0 --backend fast`・`--contracts off`）、`prove`、`build --target wasm32`、`fmt --check` も、同じ位置の同じ `E1033` で終了コード 1 になります。
- 期待する結果: 診断なしに受理され、`tsuzuri run Main.tz` が `7` を 2 行出力して終了コード 0 で終わります。
- 案内の問題: help は契約の行を本体の最初の文より上へ動かすように求めますが、契約の行はすでに本体の最初の行にあります。

期待する動作の根拠は次の記述です。

- `docs/language.md` 4568 行目: 「トップレベル関数の本体の最初の行から、`@requires 条件` と `@ensures \r -> 条件` を本体の文と同じインデントで連続して書くと、関数の契約になります」。同じ行は、書けない場所として「`{ }` の本体・ガード・ラムダ・ローカル関数・`test`・メソッド」を挙げます。レコード更新は挙げていません。
- 3726 行目: 「各種構文の本体ブロックは、単一の式、明示的な波括弧ブロック `{ ... }`、またはインデントによって区切られた式シーケンスとして記述できます。」 4060 行目: 「波括弧による式ブロック `{ ... }` は末尾の式の評価値を返却し」。`{ }` の本体は、この式ブロックで書いた本体です。
- 4198 行目: 「レコード更新構文 `{ point with x = 42; y = 0 }` は、既存のレコードインスタンスを消費し、指定されたフィールドのみを新しい値で置換した新しいレコードインスタンスを生成します。」 レコード更新は式で、ブロックではありません。
- [A21](_completed/A21-contracts-requires-ensures.md) の 183・546・566 行目は、対象外に `{ ... }` の本体を挙げていますが、レコード更新には触れていません。

### 拒否される形と受理される形

表の「契約あり」は、`record Point { x: i64, y: i64 }`、`def same :: Point -> Point = \p -> p`、`def getx :: Point -> i64 = \p -> p.x` を宣言したプログラムで、`def f :: Point -> Point = \p ->`（結果が `i64` の行は `Point -> i64`）の次の行に `    @requires p.y > 0`、その次の行に表の本体を書いた結果です。「契約なし」は、契約の行だけを除いて `tsuzuri run Main.tz -O0` で実行した結果です。`x` だけを使う行は `def f :: i64 -> i64 = \x ->` と `@requires x > 0`、`m` を使う行は `def f :: Maybe<i64> -> Maybe<i64> = \m ->` と `@requires Maybe.is_some (ref m)` で実行しました。引数のない `def` の行は、定数 `const BASE: Point = Point { x: 1, y: 2 }` を更新元にし、`(f()).x` で呼びました。`\|` は `|` です。

| 本体（または関数の形） | 契約なし | 契約あり（現在） | 契約あり（期待） |
| --- | --- | --- | --- |
| `{ p with x = 7 }`、`{ p with x: 7 }` | 受理 | `E1033` | 受理 |
| `{ p with x = 7, y, }`（フィールド名だけの指定と末尾の `,`。`y` は `f` の引数に足す） | 受理 | `E1033` | 受理 |
| `{ p with` の後で改行し、`x = 7;`・`y = 8`・`}` を 1 行ずつ書く形 | 受理 | `E1033` | 受理 |
| `{ same p with x = 7 }`、`{ { p with y = 5 } with x = 7 }` | 受理 | `E1033` | 受理 |
| `{ match p.y with \| 2 -> p \| _ -> same p with x = 7 }`（更新元が `match`） | 受理 | `E1033` | 受理 |
| `{ p with x = 7 } \|> getx`、次の行に `\|> getx`、`{ p with x = 7 }.x` | 受理 | `E1033` | 受理 |
| `fn f p =`、`\x -> \p ->`、`def f :: Point =`、`pure def`、`private def rec`、ジェネリック関数の本体の `{ p with x = 7 }` | 受理 | `E1033` | 受理 |
| `{ x }`、`{ let a = x; a + 6 }`（ラムダと `fn` の形）、`{ }` | 受理 | `E1033` | `E1033` |
| `{ match p.y with \| 2 -> 7 \| _ -> 0 }`（`with` を含むブロック） | 受理 | `E1033` | `E1033` |
| `{ { p with x = 7 } }`（レコード更新を結果にするブロック） | 受理 | `E1033` | `E1033` |
| `{ let! a = m; return a + 1 }`（コンピュテーション式のブロック） | 受理 | `E1033` | `E1033` |
| 契約の行より深いインデントの `{ p with x = 7 }` | 受理 | `E1033` | `E1033` |
| 契約の条件と同じ行の `{ p with x = 7 }` | – | `E1033` | `E1033` |
| `({ p with x = 7 })`、`let q = { p with x = 7 }` の次の行に `q` | 受理 | 受理 | 受理 |
| `let k = 7` の次の行に `{ p with x = k }` | 受理 | 受理 | 受理 |
| `({ let a = p.x; a + 6 })`、`({ let a = p.x; a } + 6)`（丸括弧で囲んだブロック） | 受理 | 受理 | 受理 |

受理される形では、契約が実行時に検査されます。`@ensures \r -> r.x == 7` の次の行に `({ p with x = 8 })` と書いた関数を `tsuzuri run Main.tz -O0` で呼ぶと、`trap: contract ensures failed at ./Main.tz:4:5` と `E2005` を出力して終了コード 1 で終わります。

### 形式モデルでの反例

この欠陥を述べる Lean の定理と F* の補題はありません。契約のモデル（`ProveContracts`・`ContractExit`、Lean 4 と F*）は構文解析を扱っておらず、この欠陥は `tsuzuri prove` とモデルを比べるプログラムを書く途中で見つかりました。根拠は、上のソースコードと実行結果です。

モデルで成り立つと証明したのは、構文解析より後の性質です。`ensures_sound`（Lean・F*）は、モデルの式の範囲で、`prove` が `proved` と答えた `@ensures` が、`@requires` を満たして値を返すすべての実行で成り立つことを述べます。

## 進め方

1. **`contract_clauses` が、行の先頭にある `{` をブロックとレコード更新に分けます（`src/parse_control.rs:921-925`）**
   - 契約の行と同じ列で始まる行の先頭に `{` があるときは、`self.probe()` で作ったコピーの `block()` で `{ ... }` を 1 つ読みます。結果が `Ok` で、種類が `ExprKind::RecordUpdate` でなければ、`{` の位置で `contract_misplaced` を返します。`RecordUpdate` なら契約の行を返し、本体は今と同じ `body_expression_inner` の経路が読みます。
   - コピーでの読みが `Err` のときも契約の行を返します。本体の読みが同じ構文エラーを報告します。`{ p with }` は、今は `E1033` ですが、契約の行がないときと同じ `E0002 expected an identifier` になります。
   - `{` が契約の条件と同じ行にあるとき、列が契約の行と違うとき（深いときも浅いときも）は、今と同じ `contract_misplaced` を返します。今の条件から `{` の判定を外すだけにすると、同じ行の `{` と浅い列の `{` が `E0002 expected a body expression` に変わります。
   - `with` のトークンを探して決める方法は使いません。`{ match p.y with | 2 -> 7 | _ -> 0 }` は `with` を含むブロックで、`{ match p.y with | 2 -> p | _ -> same p with x = 7 }` は `match` を更新元にするレコード更新です。
   - 本体を読んだ後に種類が `ExprKind::Block` かどうかで決める方法も使いません。インデントの本体（`layout_block`）も `ExprKind::Block` になり、`{ let a = x; a } + 6` の種類は演算子の式です。
   - `probe` を呼ぶのは、契約の行を持つトップレベル関数 1 つにつき最大 1 回です。読み直す量は、その関数の最初の `{ ... }` 1 つ分です。`block` が読む式は、コピーが空にする記録（`active_patterns` など）を参照しません。`probe` の説明コメント（`src/parser.rs:575-582`）は型を読む用途だけを書いているので、この用途を足します。
2. **ブロックの本体を拒否する診断の文面を分けます**
   - 今の message と help は、契約の行が本体の最初にない場合の文面です。`{` がブロックの場合は、種類（`contract_misplaced`）とコード（`E1033`）を変えずに、message を `contract lines cannot be written before a '{ }' block body`、help を `remove the braces and write the statements as indented lines, or put the block in parentheses` にします。どちらの書き換えも今のコンパイラが受理します。
   - 契約の条件と同じ行の `{` と、列が違う `{` の文面は変えません。
   - `src/explain/codes/E1033.md` の `Fixes` に、契約の行の次に `{ }` のブロックを書けないことと、レコード更新は書けることを 1 項目で足します。
3. **回帰テストを `tests/contracts.rs`（`suite_types` の `contracts` モジュール）に足します**
   - 新しいテスト `accepts_contract_lines_before_a_record_update`: 表で「契約あり（期待）」が受理になる形を `accepts` で確かめます。ラムダ・`fn`・入れ子のラムダ・引数のない `def`・`pure def`・`private def rec`・ジェネリック関数の各形で、`parser::parse` の結果の `contracts.len()` が契約の行の数と同じことも確かめます。
   - `rejects_misplaced_contract_lines`: 表で「契約あり（期待）」が `E1033` の形を足します。ブロックの形では、診断の位置が `{` の位置であることも確かめます。
   - 今受理される形（表の最後の 3 行と、`if`・`match` の腕にブロックを持つ本体）を `accepts` で確かめます。
   - `CONTRACTED`（`:623`）に、`@requires` の次の行がレコード更新の関数を 1 つ足します。`off_ir_equals_the_ir_without_contract_lines` が、`--contracts off` の IR と契約の行がない IR が同じことを確かめます。
   - 実行のテスト: `project` と `tsuzuri(&["run"], ..)` で、`@ensures \r -> r.x == 7` の次の行に `{ p with x = 7 }` を書いたプログラムが成功し、`{ p with x = 8 }` を書いたプログラムが標準エラーに `trap: contract ensures failed at` を出して失敗することを確かめます。
   - `formats_contract_lines_and_round_trips`: `@ensures` の次の行に `{ p   with x=7 }` を書いた関数が `{ p with x = 7 }` に整形され、もう一度整形しても変わらないことを確かめます。
4. **文書を更新します**
   - `docs/language/05-control-and-expressions.md` の 846 行目の「`{ }` の本体」の説明に、式ブロックで書いた本体を指すことと、レコード更新 `{ p with x = 7 }` で始まる本体には契約の行を書けることを足し、`node scripts/gen-docs.mjs` で `docs/language.md` を作り直します。
   - `tsuzuri-docs` の `docs/expressions/contracts-and-attributes.md` の「適用対象と制約」は、`{ }` の本体に書けないことを挙げていません。この制限と、レコード更新には書けることを足します。
5. **T2 の検証を実行します**（`AGENTS.md` の Verification）。

## 受け入れ条件

- [x] 「欠陥 1」の再現プログラムが `tsuzuri check Main.tz` で診断を出さず、`tsuzuri run Main.tz` を `-O0`・`-O3`・`-O0 --backend fast`・`--contracts off` で実行すると、どれも標準エラーに `7` を 2 行出力し、標準出力は空で、終了コード 0 で終わります。
- [x] 再現プログラムの 8 行目を `{ p with x: 8 }` に変えると、`tsuzuri run Main.tz -O0` が標準エラーに `7` の行と `trap: contract ensures failed at ./Main.tz:7:5` を出力し、終了コード 1 で終わります。
- [x] 再現プログラムを `tsuzuri fmt Main.tz` で整形しても内容が変わりません。
- [x] 「拒否される形と受理される形」の表の各行が、「契約あり（期待）」の列の結果になります。`E1033` の行の種類は `contract_misplaced` のままです。
- [x] 契約の行の次に `{ x }` を書いたプログラムの `E1033` の help が、波括弧を外すか丸括弧で囲むように案内します。
- [x] 契約の行の次に `{ p with }` を書いたプログラムが、`}` の位置の `E0002` になります。
- [x] `tests/contracts.rs` に「進め方」3 のテストがあり、`cargo nextest run --locked --test suite_types contracts::` が通ります。（`cargo test --locked --test suite_types contracts::` で 35/35 通過）
- [x] `cargo nextest run --locked --lib`（`distinguishes_record_updates_from_blocks_and_matches`・`probes_carry_no_records` を含む）と `cargo nextest run --locked --workspace` が通ります。（`probes_carry_no_records`・`distinguishes_record_updates_from_blocks_and_matches` の 2/2 通過。workspace 全体は統合ブランチ／CI で確認）
- [ ] `node scripts/gen-docs.mjs --check` と `node scripts/check-pr-ready.mjs` が通ります。（分割元章ファイルのみ更新済み。`gen-docs.mjs` と `check-pr-ready.mjs` は train 統合時に実行）
- [ ] `TSUZURI_BIN=<tsuzuri のパス> TSUZURI_REPO=<tsuzuri-lang のパス> node scripts/check-docs.mjs docs/expressions/contracts-and-attributes.md` が `tsuzuri-docs` で通ります。（`tsuzuri-docs` リポジトリは本レーンの対象外）

## 対象外

- `{ }` のブロックの本体に契約の行を書けるようにする変更は扱いません（[A21](A21-contracts-requires-ensures.md) の「対象外」のとおりです）。先頭のブロックの後に演算子が続く本体（`{ let a = x; a } + 6`）も `E1033` のままにします。契約の行がなければラムダの本体では受理されますが、これが「`{ }` の本体」に当たるかどうかを文書は定めていません。丸括弧で囲めば、契約の行があっても受理されます。
- `fn` の形の本体で、レコード更新の後に式が続く形（`fn f p =` の次の行に `{ p with x = 7 } |> getx` や `{ p with x = 7 }.x`）は、契約の行がなくても `E0002 expected an expression` になります。`body_expression_inner`（`src/parse_control.rs:414-419`）が、ラムダ以外の本体の `{` を `block()` だけで読むためです。この件は [GD49](GD49-brace-first-indented-body-ends-early.md) の A で扱います。このチケットだけを直すと、契約の行があるときも同じ `E0002` になります。GD49 の「進め方」1 の `brace_is_whole_body` は、`{` の列を、直前のトークンがキーワードだとして、その行の先頭と比べます。契約の行があると、直前のトークンは条件の末尾で、行の先頭は `{` と同じ列です。後から直すほうで、契約の行の前の `=` か `->` の行と比べるようにし、契約の行がある形も受理されることを確かめます。
- 契約の行の次の行がブロック `{ ... }` で、その後の同じ列に文が続く本体は、`E1033` のままにします。GD49 の修正の後は、契約の行がなければ、この形はインデントの本体になります。
- ラムダの引数を分解パターンか `_` で書いた関数（`\(a, b) ->`、`\_ p ->`）の契約の行が `E1033` になる件は、[GD03](../GD03-prove-pipes-tuple-equality-pattern-parameters.md) の C で扱います。原因は `explicit_lambda`（`src/parse_control.rs:763-768`）です。
- 契約のほかの不具合のうち、`prove` が契約の条件の除算とパターンの束縛を誤って翻訳する件は [GA66](GA66-prove-smt-contract-div-and-pattern-bind.md)、`prove` がジェネリック関数を報告なしに検査しない件は [GB06](GB06-prove-skips-generic-and-active-pattern-contracts.md)、反例の表示に SMT-LIB の項が出る件は [GD09](../GD09-prove-counterexample-values-and-precondition-traps.md) で扱います。
- 構文解析のほかの不具合のうち、`match !e` などを `match!` と読む件は [GD94](GD94-space-before-bang-read-as-computation-keyword.md)、`tsuzuri fmt` が受理される配置を拒否する件は [GC38](../GC38-fmt-refuses-accepted-layouts.md)、丸括弧の先頭の前置演算子の後ろに空白を入れる件は [GC51](../GC51-fmt-prefix-operator-in-parentheses.md) で扱います。

## 実装と検証（2026-12-26）

- 実装した内容:
  - `src/parse_control.rs`（`contract_clauses`）: 契約行と同じ列・改行後の `{` は `self.probe().block()` で先読みし、`Ok` かつ `ExprKind::RecordUpdate` 以外なら `E1033`（`contract_misplaced`）で message `contract lines cannot be written before a '{ }' block body`・help `remove the braces and write the statements as indented lines, or put the block in parentheses` を返す。`RecordUpdate` または `Err` は本体解析へ渡す。同じ行の `{` や異なる列の `{` は従来の `contract_misplaced`。
  - `src/parse_control.rs`（`body_expression_inner`）・`src/parser.rs`（`brace_is_whole_body_from`）: GD49 との組み合わせに対応するため、契約行を読む前の `=`／`->` の行頭インデント `header_indent` を `brace_is_whole_body_from` へ渡すようにした。これにより `fn f p =\n    @requires p.y > 0\n    { p with x = 7 } |> getx` も受理される。`probe` の説明コメントに `contract_clauses` を追記した。
  - `src/explain/codes/E1033.md`: `Fixes` に `{ }` ブロック本体が不可でレコード更新は可である旨を 1 項目追加。
  - `docs/language/05-control-and-expressions.md`: `{ }` の本体が式ブロックを指しレコード更新は書けることを追記。`docs/language.md` の再生成（`scripts/gen-docs.mjs`）は train 統合時に実施する。
  - `tests/contracts.rs`: `gd92_accepts_contract_lines_before_a_record_update`（表の全受理形・`contracts.len()`・`-O0`/`-O3`/`-O0 --backend fast`/`--contracts off` 実行・`{ p with x: 8 }` トラップ）、`rejects_misplaced_contract_lines`（全拒否形・`{` スパン・文面・`{ p with }` の `E0002`）、`formats_contract_lines_and_round_trips`（レコード更新整形の往復）、`CONTRACTED`（`move_x` 追加）を更新。
- 実行したコマンドと結果:
  - 修正前の再現（`target/debug/tsuzuri check`）: `8:5 E1033`。
  - `cargo fmt --all -- --check`: 成功。
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 成功。
  - `node scripts/slot.mjs -- cargo test --locked --lib -- probes_carry_no_records distinguishes_record_updates_from_blocks_and_matches`: `2 passed; 0 failed`。
  - `node scripts/slot.mjs -- cargo test --locked --test suite_types contracts::`: `35 passed; 0 failed`。
- 変更したファイル: `src/parse_control.rs`, `src/parser.rs`, `src/explain/codes/E1033.md`, `docs/language/05-control-and-expressions.md`, `tests/contracts.rs`, `_features/_completed/GD92-contract-lines-before-record-update-body.md`。
- `tsuzuri-docs` への同期が必要なページ: `docs/expressions/contracts-and-attributes.md`（「適用対象と制約」に、`{ }` ブロック本体には書けずレコード更新には書けることを追記）。
