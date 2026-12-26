# GD03: `tsuzuri prove` が `x |> f` と組の `==` を `unsupported` にし、引数を `_`・`()`・分解パターン・型注釈で書いた関数では契約の行そのものが `E1033` になる

| 項目 | 内容 |
| --- | --- |
| ID | GD03 |
| 分類 | 不具合（仕様が対応すると書いている正しいプログラムの拒否） |
| 優先度 | P2（C は、仕様が受理すると書いている正しい関数を `check` も拒否する。どれも誤った証明や実行結果にはならず、直接の呼び出し、`match`、名前を付けた引数に書き換えれば避けられる） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 関連 | A21 |
| 親 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 状態 | done |
| 起票 | 2026-12-23（`tsuzuri prove` の翻訳を Lean 4 のモデルに写すときに、仕様が対応すると書いている形を 1 つずつ実行して見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64、z3 5.5.0。「進め方」1〜3 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様が書いている形を受理する修正で、言語の意味も文書の約束も変えない） |
| 影響 | A と B は `tsuzuri prove` と `--contracts prove`。C は契約の行を読むすべてのコマンド（`check`・`build`・`run`・`test`・`prove`） |
| 主な影響ファイル | `src/prove_smt.rs`（`binary`、`call`、`translate`）, `src/parse_control.rs`（`explicit_lambda`）, `src/warnings.rs`（`unused_locals`）, `src/semantic.rs`（`index_function`）, `src/ownership.rs`（`use_after_move`）, `src/contracts.rs`（`skipped`）, `tests/prove.rs`, `tests/contracts.rs`, `docs/language/05-control-and-expressions.md` |
| 再現 | 「現状」を参照 |

## 現状

原因は 3 つとも別です。行番号は HEAD `53d32133` のもの、仕様の引用は `docs/language/05-control-and-expressions.md` のものです。A〜C はモデルの反例ではないので、付録はありません。

### A. パイプライン `x |> f` が `an unresolved pipe` で拒否される

```text
def positive :: i32 -> bool = \n -> n > 0

def piped :: i32 -> bool = \x ->
    @ensures \r -> r == (x > 0)
    x |> positive

def main :: unit -> i32 = \() -> if piped 1 then 0 else 1
```

```text
$ tsuzuri prove Main.tz
unsupported Main.piped (an unresolved pipe)
./Main.tz:5:5: error[E1034]: cannot prove 'Main.piped': an unresolved pipe; see 'Prove' in the language reference for the supported subset
```

- 期待する結果と根拠: `proved Main.piped` です。最後の行を `positive x` に変えると、今も `proved` になります。「式と評価順序」は「パイプライン演算子 `a |> f` は、まず左辺 `a` を評価した後に右辺 `f` を評価し、関数 `f` に対して単一の引数として `a` を適用します」と定めています。「契約（`@requires`・`@ensures`）」が `unsupported` に挙げる構文に、パイプラインはありません（A21 の付録の表だけが、`Pipe` を対応しない形に挙げている）。
- 原因: `src/prove_smt.rs` の `binary`（666 行）が、`BinaryOp::Pipe` を必ず拒否します。`x |> f` は、型検査と特殊化の後も `Binary(Pipe, x, f)` のまま残ります。
- 同じ原因のほかの形: `x |> add 5`、`x |> add 5 |> add 7`、`x |> Int.abs`、`x |> Int.min 10`、`@requires (x |> ratio 1) > 0`。`x |> not` だけは、型検査で `not x` に変わるので `proved` になります。

### B. 組の比較が `a structural comparison` で拒否される

```text
def swap :: i32 -> i32 -> (i32 * i32) = \a b ->
    @ensures \r -> r == (b, a)
    (b, a)

def main :: unit -> i32 = \() -> 0
```

```text
$ tsuzuri prove Main.tz
unsupported Main.swap (a structural comparison)
./Main.tz:2:20: error[E1034]: cannot prove 'Main.swap': a structural comparison; see 'Prove' in the language reference for the supported subset
```

- 期待する結果と根拠: `proved Main.swap` です。条件を `match r with | (x, y) -> x == b && y == a` に変えると、今も `proved` になります。「契約（`@requires`・`@ensures`）」は「対応するのは整数・`bool`・組・レコード・ペイロードのない union」と書いています。
- 原因: `src/prove_smt.rs` の `translate` の `K::StructuralCompare` のアーム（576〜588 行）は、オペランドが 2 個の `==` と `!=` だけを訳します。特殊化（`src/polymorph/specializer.rs` の 1439〜1458 行）は、比べる 2 つの値の後に、成分ごとの比較のメソッドを必ず付けます。そのため、組の比較はどれもこの形に合わず、オペランドが 2 個のアームは実行されません。
- 同じ原因のほかの形: `(a, b) != (1, 2)`、`(a, b) < (1, 2)`、`((a, true), b) == ((1, true), 2)`。`deriving (Eq)` のレコードとペイロードのない union の `==` は、生成された関数の呼び出しなので `proved` になります。

### C. 引数を `_`・`()`・分解パターン・型注釈で書くと、契約の行が `E1033` になる

```text
def second :: i32 -> i32 -> i32 = \_ x ->
    @requires x > 0
    @ensures \r -> r > 0
    x

def seven :: unit -> i32 = \() ->
    @ensures \r -> r == 7
    7

def next :: i32 -> i32 = \(x: i32) ->
    @requires x < 2147483647
    @ensures \r -> r > x
    x + 1

def width :: (i32 * i32) -> i32 = \(w, h) ->
    @requires h != 0
    @ensures \r -> r == @old (w)
    w

def main :: unit -> i32 = \() -> width (3, 0)
```

- 実際の結果: 4 つの関数の最初の契約の行が、どれも次の診断で拒否されます。

```text
$ tsuzuri check Main.tz
./Main.tz:2:5: error[E1033]: a contract line must start a function body: write '@requires' and '@ensures' on their own lines right after '=' or '->', before the first statement
```

- 期待する結果と根拠: 受理されます。契約の行は、診断が求めるとおり `->` の直後の、最初の文の前にあります。「契約（`@requires`・`@ensures`）」は、`def f :: T = \x ->` の本体の最初の行に書けると定め、書けない場所には「`{ }` の本体・ガード・ラムダ・ローカル関数・`test`・メソッド」などを挙げていますが、引数の書き方は制限していません。
- 原因: `src/parse_control.rs` の `explicit_lambda`（765 行）は、`patterns.is_empty()` のときだけ、契約の行を読む場所をラムダの本体へ移します。名前だけの引数でなければ `patterns` に入るので、行は読まれず、`contract_misplaced`（883 行）が別の誤りの文で拒否します。この制限は 763 行のコメントにだけ書かれていて、仕様にも、A21 の設計の「書き方」の表（`_features/_completed/A21-contracts-requires-ensures.md` の 177 行から）にもありません。
- `seven` には、もう 1 つ原因があります。`\()` のパターンは `()` どうしの `==` として訳され、`src/prove_smt.rs` の `binary` はこの比較を `an unresolved expression` で拒否します。`explicit_lambda` だけを直すと、`seven` は `check` を通っても `unsupported` のままです。
- 同じ原因のほかの形: レコードの分解 `\{ w, h } ->`、入れ子と `as` の `\((a, b) as p) ->`。`\_w x ->`、`\mut x ->`、`fn second _ x =` は受理されます。

## 進め方

1. A: `src/prove_smt.rs` の `call` を、「引数を訳す部分」と「訳した値の列を関数に渡す部分」に分けます。`BinaryOp::Pipe` は、左辺を先に訳し、次に右辺の部分適用 `f a b` の引数を訳し、`f` に「部分適用の引数、左辺」の順で値を渡します。
   - 右辺の読み方は `src/call_specialization.rs` の `as_saturated_direct_call`（874 行）と同じです。この関数は利用者の関数だけを返すので、`Int.abs` などの組み込み関数の分を足します。`call` は組み込み関数の符号の有無を 1 つ目の引数の型で決めるので、値と一緒に型も渡します。
   - 右辺がラムダか関数値のときは、仕様が挙げる「クロージャ」なので、`a closure call` で断ります。
2. B: 組の比較では、成分のメソッドを前から順に、1 で分けた「値の列を関数に渡す部分」で呼びます。規則は `src/llvm_compare.rs` の `structural_compare`（60 行）と同じです。
   - 成分ごとのメソッドは、`==` と `!=` が 1 個（`Eq` の比較）、`<`・`<=`・`>`・`>=` が 2 個（`Eq` の比較と、その演算の比較）です。`Eq` の比較は前の成分がすべて等しい経路で、2 個目はさらにその成分が等しくない経路で呼びます。
   - 結果は、最初に等しくない成分で決まります（`==` は偽、`!=` は真、ほかは 2 個目の比較の値）。すべて等しければ、`==`・`<=`・`>=` が真、`!=`・`<`・`>` が偽です。
   - 成分のビットを比べてはいけません（A21 の付録の表はそう書いている）。`==` は成分の型の `instance Eq` を呼ぶので、いつも真を返す `Eq` を持つ型では、ビットの比較が偽の証明になります（受け入れ条件の `loose`）。
   - `binary` で、`()` どうしの比較を訳します。`==`・`<=`・`>=` は真、`!=`・`<`・`>` は偽です。C の `seven` に必要です。
3. C: `explicit_lambda` の条件から `patterns.is_empty()` を外します。パターンの変数を契約の行から読めるように、`at_site` のラムダでは、本体を `match` で包むループ（796〜814 行）で、`self.site_contracts` の各条件と、条件の中の `@old` の式も `match ref <引数> with | <パターン> -> <式>` で包みます。変数を束縛しないパターンでは包みません。
   - `ref` は、`own` の引数の成分を契約の行が移動して、本体が `E1012` になるのを防ぎます。それでも、本体が移動した値と同じ引数を `@ensures` が直接読むと `E1012` になります（例: `own (string * i64)` を受け取る `\(name, size) ->` の本体が `name` を返し、`@ensures` が `size` を読む）。`@old (size)` と書けば受理されます。
   - 写すパターンからは型注釈を外し（本体の `match` が検査する）、式が読まない変数を `_` に変えます。`@ensures` の結果の名前がパターンの変数と同じときは、結果の名前を優先し、その変数を `_` にします。包んだ式の位置は、元の条件の位置のままにします（診断と言語サーバーが使う）。
   - `src/warnings.rs` の `unused_locals`（25 行）は、宣言の位置が同じ変数のどれかが使われていれば、使われたとみなします。契約の行だけが読む変数に `W1001` を出さないためです。
   - `src/semantic.rs` の `index_function`（1892 行からのループ）は、宣言の位置が同じ変数を 1 つの定義にまとめます。まとめないと、エディターの名前の変更が契約の行か本体の片方だけを書き換えようとして、`E1002` で失敗します。
   - コンパイラーが付けた引数の名前（`$lambda122` など）を出さないように、`src/contracts.rs` の `skipped` の `W1009` は `parameter 1 has type 'unit'` のように番号で書きます。上の `E1012` は、`src/ownership.rs` の `use_after_move`（2112 行）が関数の節についての文を出すので、契約の行のための文を足し、`@old (...)` を勧めます。
   - 仕様の「契約（`@requires`・`@ensures`）」に、引数が `_`・`()`・分解パターン・型注釈でもよいことを 1 句で足し、本体が移動する引数を `@ensures` で読むときは `@old` を使うことも書いて、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs` の「契約と属性」も合わせます。
   - 専用の診断を足し、書けないことを文書に書く案は、仕様の約束を狭めるので選びません。
4. この修正を当てたソースの複製では、受け入れ条件のプログラムが期待どおりの結果になり、下のテストも通りました。回帰テストは、A と B を `tests/prove.rs`、C を `tests/contracts.rs` に、受け入れ条件のプログラムで足します。

## 受け入れ条件

- [x] A: `Main.piped` が `proved` になる。「ほかの形」の関数は、正しい `@ensures` で `proved`、誤った `@ensures`（`x |> add 5` に `\r -> r == x + 4`）で `counterexample` になる。`def ratio :: i32 -> i32 -> i32 = \d n -> n / d` を使う `x |> ratio d |> add 1` は、除算のトラップの `counterexample` になる。`x |> (\y -> y + 1)` は `unsupported` のままである。
- [x] B: `Main.swap` が `proved` になる。`!=`・`<`・入れ子の組の比較も、整数の比較で書いた同じ意味の `@ensures` を付けると `proved` になる。
- [x] B: 次の `loose` が `counterexample` になる（`tsuzuri run Main.tz --contracts off` は `program exited with code 7` と報告し、`loose 1 2` は真である）。

```text
record Loose { v: i32 }

instance Eq<Loose> {
    fn eq _left _right = true
    fn ne _left _right = false
}

def loose :: i32 -> i32 -> bool = \a b ->
    @ensures \r -> r == (a == b)
    (Loose { v: a }, 0) == (Loose { v: b }, 0)

def main :: unit -> i32 = \() -> if loose 1 2 then 7 else 0
```

- [x] C: C のプログラムを `tsuzuri check` が警告なしで受理し、`tsuzuri prove` が 4 つとも `proved` にし、`tsuzuri run` が `trap: contract requires failed at ./Main.tz:16:5` で終わる。`\{ w, h } ->` でも同じように受理される。`tsuzuri test Main.tz --contracts test` は、`second`・`next`・`width` を `ok` にする。
- [x] C: `\x when x > 0 ->` の後、`{ }` の本体、`\(a, b) -> \c ->` の後（返すラムダの本体）の契約の行は、`E1033` のままである（最後の形は、返すラムダには書けないという文に変わる）。
- [x] C: `width` の `w` の名前をエディターで変えると、宣言・`@ensures` の行・本体の 3 か所が変わる。契約の行も本体も読まない変数には、今と同じ `W1001` が出る。
- [x] `cargo nextest run --locked --test suite_types prove:: contracts::` と、`--test suite_ownership parameter_conventions::`、`--test suite_frontend warnings::`、`--test suite_tooling lsp::` が通る。

## 対象外

- `(f >> g) x` とラムダの呼び出しの証明（仕様が挙げる「クロージャ」）。
- 配列・`List`・ペイロードのある union の比較の証明。値そのものが `unsupported` である。

## 実装と検証（2026-12-26）

- A: `src/prove_smt.rs` で `call` を `call` と `call_values`（`(Value, &Type)` 列）に分け、`BinaryOp::Pipe` を `collect_pipe_callee` でユーザー関数および組み込み関数の飽和直接呼び出しとして左辺先行で訳すようにした（ラムダ・クロージャは `a closure call`）。
- B: `src/prove_smt.rs` に `structural_compare` を追加し、組の比較を `src/llvm_compare.rs` と同じ短絡順で成分ごとの `Eq`/`Ord` メソッド呼び出しとして訳すようにした。`binary` で `Value::Unit` 同士の比較を訳すようにした。
- C: `src/parse_control.rs` の `explicit_lambda` で `patterns.is_empty()` を外し、`wrap_site_contracts` / `wrap_contract_expr` / `clean_contract_pattern` で契約条件と `@old` オペランド（本体条件の不要名収集から `$old(...)` 内を除外）を `match ref <param> with | <cleaned> -> <expr>` で包むようにした。`src/warnings.rs` で同一宣言位置の使用済み判定を統合し、`src/semantic.rs` で同一宣言位置の定義を統合した。`src/contracts.rs` の `W1009` は生成パラメータを `parameter N` 表記にし、`src/ownership.rs` と `src/ownership/checker_body.rs` で `@ensures` 内の移動後参照に `@old (...)` を案内するようにした。
- 文書: `docs/language/05-control-and-expressions.md` を更新（`docs/language.md` の再生成と `tsuzuri-docs` の「契約と属性」同期は統合時に実施）。
- 回帰テスト: `tests/prove.rs`（`proves_pipes_and_tuple_comparisons`）、`tests/contracts.rs`（`contract_lines_work_with_pattern_parameters`）。
- 検証結果:
  - `cargo fmt --all -- --check` 通過
  - `cargo clippy --locked --workspace --all-targets -- -D warnings` 通過
  - `suite_types` (`prove::`, `contracts::`): 54 passed
  - `suite_ownership` (`parameter_conventions::`): 71 passed
  - `suite_frontend` (`warnings::`): 16 passed
  - `suite_tooling` (`lsp::`): 98 passed
- 変更ファイル: `src/prove_smt.rs`, `src/parse_control.rs`, `src/warnings.rs`, `src/semantic.rs`, `src/contracts.rs`, `src/ownership.rs`, `src/ownership/checker_body.rs`, `tests/prove.rs`, `tests/contracts.rs`, `docs/language/05-control-and-expressions.md`, `_features/_completed/GD03-prove-pipes-tuple-equality-pattern-parameters.md`。
