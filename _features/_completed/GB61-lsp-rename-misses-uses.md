# GB61: `do! IO.puts cost` などにある名前を言語サーバーの名前の変更が書き換えず、変更後のプログラムが黙って別の値を返す

| 項目 | 内容 |
| --- | --- |
| ID | GB61 |
| 分類 | 不具合（言語サーバー。名前の索引の抜け） |
| 優先度 | P2（`IO` や `Maybe` を返す関数で同じ名前を束縛し直す普通のコードで、受理された名前の変更がプログラムの結果を変える。書き換えるのはエディターで、コンパイラが作るコードは正しい） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 関連 | G12・GA10・C15・GA81（同じ `compound_assign` の別の箇所を変える） |
| 親 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（文書のとおり、意味が変わる名前の変更を返さないようにする修正で、言語の意味は変えない） |
| 影響 | `tsuzuri lsp` の `textDocument/rename`。A〜D では、参照の検索と強調表示も同じ場所を落とす。A では `W1005` も出ないことがある。コンパイル結果と最適化レベルには関わらない |
| 主な影響ファイル | `src/semantic.rs`（`collect_with_declarations`、`retain_spelled_subset`、`type_entry`）, `src/check/checker_expr.rs`（`compound_assign`、`multi_index_assign_key`、`multi_index_inner`、`build_element_or_pos_key`）, `src/lsp.rs`（`Session::rename`、`rename_target`）, `src/computation.rs`（`is_builder_operation`）, `tests/lsp.rs`, `tests/warnings.rs` |
| 再現 | 「現状」を参照 |

## 現状

名前の変更は、VS Code では `F2`、テストでは `tests/lsp.rs` の `rename_request` で送れます。カーソルは、コメントで示した名前の先頭に置きます。原因の異なる 5 つの形があります。行番号は HEAD `53d32133` のものです。

期待する結果の根拠は、どの形も次の 2 つの文です。

- `README.md` の「言語サーバー (`tsuzuri lsp`)」: 「リネームやクイックフィックスは編集後のコードを内部で再解析し、安全性が確認された差分のみを適用します。」
- `vsc/README.md`: 「名前の変更（`F2`。意味が変わる変更は拒否）」

編集後の再解析（`src/lsp.rs` の `Session::verify_edits`、1355〜1479 行）は、編集の前後の索引を比べます。索引が落とした使用は前後のどちらにもないので、比較では見つかりません。古い名前がどこにも残っていなければ `E1002` で拒否されますが、外側に同じ名前があると、残った使用はそちらを指してコンパイルできます。

### A. `do!`・`let!`・`return!` の文の最後にある名前

```text
def report :: i64 -> IO<unit> = \cost ->
    let cost = cost + cost / 10     // この行の左辺の cost を total に変える
    do! IO.puts (cost * 1)
    do! IO.puts cost

def main :: unit -> i32 = \() ->
    do! report 200
    0
```

- 実際の結果: 2 行目と 3 行目の 2 か所だけの編集が返されます。4 行目は `cost` のまま残り、パラメーターを読みます。`tsuzuri run` の出力は `220`・`220` から `220`・`200` に変わります。
- 期待する結果: 4 行目も含む 3 か所が編集され、出力は変わりません。`cost` をすべて 5 文字の `price` にしたプログラムでは、今も 3 か所が編集されます。
- 原因: 3 つの処理が重なって、使用が消えます。
  1. `do! IO.puts cost` から作られる `IO.Bind` の呼び出しでは、呼び出される関数の範囲が文全体になります（`src/computation.rs` の `Lowering::call`、1494〜1512 行）。`src/semantic.rs` の `index_function` は、関数の参照を「範囲の最後の、関数名の長さの分」に記録します（2106〜2113 行）。そのため、`Bind` の参照が最後の 4 バイト、つまり `cost` の位置に記録されます。
  2. `collect_with_declarations` の重複の除去（1387〜1403 行）は、同じ範囲の参照を 1 件だけ残します。ここでは `Bind` の参照が残ります。
  3. `retain_spelled_subset`（173〜195 行）は、綴りが `Bind` ではないので、その参照を捨てます。
- 同じ原因のほかの形: ビルダー名を書かずに `IO<…>` や `Maybe<…>` を返す本体で、文の最後の名前が、作られた操作の名前と同じ長さのときに起きます。`i32` を返す `main` のように、`do!` をその場で実行する本体では起きません。ローカル変数だけでなく、関数と定数の名前も落ちます。名前の長さを 1〜12 文字に変えて参照の件数を調べると、次の長さだけで 1 件足りません。

| 文 | 長さ | 確かめた結果 |
| --- | --- | --- |
| `do! … 名前`（`if` と `for` の中も同じ） | 4（`Bind`） | 上のプログラム |
| `let! x = 名前` の直後が `return …` でない | 4（`Bind`） | 参照が 1 件足りない |
| `return! 名前` | 10（`ReturnFrom`） | `user_count` の変更で出力が `2` から `1` に変わる |
| `let! x = 名前` の直後が `return …` | 10（`BindReturn`） | `user_count` の変更で出力が `22` から `21` に変わる |

下の 2 行の出力は、次のプログラムで、2 行目か 7 行目の左辺の `user_count` を `total` に変えたものです。落ちた使用のほかにその変数の使用がないときは、`W1001` が新しく出るので拒否されます。

```text
def forward :: Maybe<i64> -> Maybe<i64> = \user_count ->
    let user_count = Some (Maybe.or 0 user_count + 1)
    let! _ = Maybe.map (\n -> n) user_count
    return! user_count

def add_base :: Maybe<i64> -> Maybe<i64> = \user_count ->
    let user_count = Some (Maybe.or 0 user_count + 1)
    let base = Maybe.or 0 user_count * 10
    let! x = user_count
    return x + base

def main :: unit -> i32 = \() ->
    do! IO.puts (Maybe.or 0 (forward (Some 1)))
    do! IO.puts (Maybe.or 0 (add_base (Some 1)))
    0
```

`W1005`（`src/warnings.rs` の `deprecated_uses`、1272 行）も、重複を除いた後の参照だけを調べます。依存パッケージの非推奨の関数 `half` を、`IO<unit>` を返す関数の中で `do! show Lib::Num.half` と渡すと（`def show :: own (i64 -> i64) -> IO<unit> = \f -> IO.puts (f 6)`）、警告が出ず、`tsuzuri check --deny-warnings` が終了コード 0 になります。名前を 5 文字の `halve` にすると警告が出ます。

同じ名前の再束縛がなくても、新しい名前が外側にあると結果が変わります。次の `report` のパラメーター `cost` を `rate` に変えると、`do! IO.puts rate` が定数でなくパラメーターを読み、出力が `200`・`7` から `200`・`200` に変わります。

```text
const rate: i64 = 7

def report :: i64 -> IO<unit> = \cost ->
    do! IO.puts (cost * 1)
    do! IO.puts rate

def main :: unit -> i32 = \() ->
    do! report 200
    0
```

### B. ビルダー名を書いた本体の `let! … and! …` の右辺にある名前

```text
def area :: Maybe<i64> -> Maybe<i64> -> Maybe<i64> = \w h ->
    let w = Some (Maybe.or 0 w + 1)     // この行の左辺の w を wide に変える
    let k = Maybe.or 0 w
    Maybe {
        let! a = w
        and! b = h
        return a * b + 1000 * k
    }

def main :: unit -> i32 = \() ->
    do! IO.puts (Maybe.or 0 (area (Some 3) (Some 5)))
    0
```

- 実際の結果: `let! a = w` が残り、出力が `4020` から `4015` に変わります。期待する結果は、`let! a = wide` への編集と、変わらない出力です。
- 原因: `src/computation.rs` の `and_bindings`（1331〜1347 行）は、式の範囲が `w` で識別子の範囲が `a` の `Name` を作ります。`collect_with_declarations` の表 `names_in_parentheses`（1318〜1325 行）は、`(x)` のように識別子が式より内側にある名前のためのものですが、この作られた名前も登録します。その結果、`w` の参照が `a` の位置に記録され、綴りが違うので捨てられます。ビルダー名を書かない本体では起きません。

### C. 2 軸以上の添字の `^` の後の名前

```text
def from_bottom :: ref Matrix<i64> -> i64 -> i64 = \m row ->
    let row = row + 1     // この行の左辺の row を depth に変える
    m[^row, 0] + 1000 * row

def main :: unit -> i32 = \() ->
    let m = Matrix.init 4 2 (\r c -> r * 10 + c)
    do! IO.puts (from_bottom (ref m) 1)
    0
```

- 実際の結果: `^row` が残り、出力が `2010` から `2020` に変わります。`mut Tensor<i64>` の `t[^row, 0] = 0` と `t[^row, 0] += 50` でも `^row` が残り、別の要素が書き換わります。`m[0, ^row]` と `t[^(row), 0]` の `row` も参照に入りません。1 軸の `xs[^k]` は正しく編集されます。
- 原因: `src/check/checker_expr.rs` の `multi_index_inner`（9557 行）、`compound_assign`（5481 行）、`multi_index_assign_key`（8975 行）が、`^` の後の式の範囲を `^row` 全体で上書きします。参照の綴りが `^row` になり、`retain_spelled_subset` が捨てます。

### D. 型の中の配列の長さに書いた定数

```text
const DIM: i64 = 2     // DIM を AXES に変える

def norm2 :: [i64; DIM] -> i64 = \v -> v[0] * v[0] + v[1] * v[1]

def main :: unit -> i32 = \() ->
    do! IO.puts (norm2 [3, 4])
    0
```

- 実際の結果: 1 行目だけが編集されます。定数 `DIM` がなくなるので、残った `[i64; DIM]` の `DIM` は長さパラメーターになります。`norm2 [3, 4, 5]` は、変更前は `E1003`（`expected 2 elements for '[i64; 2]', found 3`）ですが、変更後は受理されます。期待する結果は、`[i64; AXES]` を含む 2 か所の編集です。
- 型引数の長さに書いた `Grid<i64, DIM>`、括弧付きの式の `[i64; (DIM + 1)]`、本体の `let xs: [i64; DIM] = …` の `DIM` も参照に入りません。
- `record Point { at: [i64; DIM] }` では、残った `DIM` が `E1024` になり、できるはずの変更が拒否されます。
- 原因: `src/semantic.rs` の `type_entry` は、`TypeExprKind::FixedArray(element, _)` の長さを読みません（2406 行）。`docs/language/05-control-and-expressions.md` の「固定長配列 `[T; N]`」は、`N` に `i64` 型の `const` 定数と長さパラメーターの両方を認めています。

### E. コンパイラが名前で探す関数

`Main.tz` と `Logged.tc` の 2 ファイルです。

```text
// Main.tz
def main :: unit -> i32 = \() ->
    let price = Logged {
        let! net = 40
        return net + 2
    }
    do! IO.puts price
    0
```

```text
// Logged.tc
def Return :: i64 -> i64 = \value -> value

def Bind :: i64 -> (i64 -> i64) -> i64 = \value next -> next value

def Run :: i64 -> i64 = \value -> value + 1000
```

| 名前の変更 | 変更前の出力 | 変更後の出力 |
| --- | --- | --- |
| `Logged.tc` の `Run` を `Finish` に | `1042` | `42` |
| `Run` の代わりに、同じ本体の `tax` を定義し、`tax` を `Run` に | `42` | `1042` |
| 別のビルダーの `Bind2` を `Pair` に（`MergeSources` もある） | `542` | `42` |
| `Main.tz` の `main` を `start` に | 正常に実行 | `E2004`（エントリーポイントがない） |

- 期待する結果: 理由を示して拒否されます。`docs/language/04-computation-and-concurrency.md` の「操作と展開規則」は「ビルダーに `Run` 操作が定義されている場合はさらに `B.Run (delay(C))` として実行されます」と書いており、名前が役割を決めます。
- 原因: `src/lsp.rs` の `rename_target`（2213〜2272 行）は、標準ライブラリの名前と `export` を拒否しますが、ビルダーの操作（`src/computation.rs` の `OPERATIONS`、3〜19 行の 15 個）と `main` は調べません。作られた呼び出しには綴りがないので、`verify_edits` の比較にも表れません。

見つけ方: 字句的スコープ・索引・編集・検証を Lean 4 で書き、文が 4 個までのプログラム 7,780 個と、名前の変更 47,320 件を列挙しました。索引が揃っていれば、受理された 27,514 件に誤りはありません。`do!` の最後の名前が抜けると、受理された 24,273 件のうち 2,299 件で束縛が変わります。その後、索引が抜ける書き方を実際のサーバーで探しました。反例の核は [GB61-appendix-model.md](GB61-appendix-model.md) にあります。

## 進め方

1. A: `src/semantic.rs` の `collect_with_declarations` の重複の除去を、範囲と `definition` の両方が同じ参照だけに変えます。今の「1 つの範囲に 1 件」の除去は、`retain_spelled_subset` で綴りの合わない参照を捨てた後に移します。`shorthand_fields` の例外（C15）は、どちらの除去でも保ちます。
   - `W1005`（`deprecated_uses`）と知識グラフの `type_uses_from_index` は、綴りで絞る前の索引を読みます。`deprecated_uses` は範囲ごとに 1 回だけ報告するので、同じ使用が 2 回報告されることはなく、今まで落ちていた使用の `W1005` が新しく出ます【推定】。`uses_type` は、同じ範囲の同じ型が 2 件にならないことをテストで確かめます。
   - 依存パッケージの索引を合わせる `merge_dependency_semantic` の最後にも、同じキーの除去があります（2711〜2729 行）。綴りで絞った後の参照だけを受け取るので、変えません。
2. B: `names_in_parentheses` に登録する名前を、`provenance` が `Provenance::User` のものに限ります。
3. C: 3 か所の `offset.span = comp_span`（`off.span = expr.span`）をやめ、成分全体の範囲を `build_element_or_pos_key` に別の値で渡します。診断と `Slice.Pos` の値には、今と同じく成分全体の範囲を使います。`^` の上のホバーに `Slice.Pos` の情報が新しく現れないことも確かめます。
4. D: `type_entry` で、`FixedArray` の長さと、`Apply` の型引数のうち長さを書く位置のものも読みます。`Named` と `ConstExpr` の中の名前のうち、`Names::const_scalar` が定数と判断したものに、`Links::callables` の定義への参照を記録します。長さパラメーターには記録しません。定数式の中の名前のたどり方は、`src/warnings.rs` の 696〜719 行（`visit_referenced_consts`）が例になります。
5. E: `Session::rename` で、次の変更を `-32803` と理由のメッセージで拒否します。`prepareRename` でも、古い名前だけで決まるものは拒否します。
   - `.tc` のモジュールの関数で、古い名前か新しい名前が `is_builder_operation` に当たるもの
   - ルートの `Main.tz` の関数で、古い名前か新しい名前が `main` のもの
6. `tests/lsp.rs` に、A〜D のプログラムの編集の件数と位置、参照の件数、E の拒否のメッセージを確かめるテストを足します。A は、名前の長さを 1〜12 文字に変えて、`do!`・`let!`・`return!` のそれぞれで参照の件数が変わらないことも確かめます。`tests/warnings.rs` には、`half` の `W1005` を足します。

## 受け入れ条件

- [x] A のプログラムで `cost` を `total` に変えると 3 か所が編集され、編集後の出力が `220`・`220` になる。`forward` と `add_base` の `user_count` を `total` に変えても、出力が `2`・`22` のまま変わらない。
- [x] `IO<unit>` を返す関数の `do! show Lib::Num.half` に、`W1005` が 1 件出る。
- [x] A の 2 つ目のプログラムで、`cost` を `rate` に変えるリクエストが拒否される。
- [x] B の編集に `let! a = wide` が含まれ、編集後の出力が `4020` になる。
- [x] C の編集に `^depth` が含まれ、編集後の出力が `2010` になる。`t[^row, 0] = 0` と `t[^row, 0] += 50` でも `^row` が編集される。
- [x] `m[^"a", 0]` のように `^` の後の式が型エラーになるとき、診断のコードと位置が修正前と同じである（この例は、`^` の直後の `"a"` の位置の `E1003`、`expected i64, found string`）。
- [x] D で 2 か所が編集され、編集後の `norm2 [3, 4, 5]` が `E1003` になる。`record Point { at: [i64; DIM] }` の `DIM` と、`Grid<i64, DIM>` の `DIM` も編集される。
- [x] E の表の 4 つの変更が、理由を示すメッセージで拒否される。`.tc` の操作でない関数の、操作でない名前への変更と、`Main.tz` でないファイルの `main` の変更は、今と同じく受理される。
- [x] `cargo nextest run --locked --test suite_tooling lsp::`、`--test suite_tooling kg::`、`--test suite_frontend warnings::` が通る。

## 対象外

- 綴りが同じで索引にない字句が残るときに、`verify_edits` で一律に拒否すること。文書化された制限（パターンの型注釈、型別名）のあるファイルで、今受理される変更まで拒否する恐れがあります。
- 名前の変更をドキュメントコメントの中の例に反映すること。
- `let` の型注釈の参照の抜け（GB62）と、定義への移動・ホバーの誤り（GB79）。

## 実装と検証（2026-12-26）

- A: `src/semantic.rs` の `collect_with_declarations` の重複除去を `(source, start, end, definition)` に変更し、1 範囲 1 件（`shorthand_fields` は `definition` も保持）の重複除去を `retain_spelled_subset` の末尾（綴りフィルタ後）へ移動。`W1005`（`deprecated_uses`）と `type_uses_from_index` は綴りフィルタ前の索引を読む。
- B: `src/semantic.rs` の `names_in_parentheses` への登録を `name.provenance == Provenance::User` に限定。
- C: `src/check/checker_expr.rs` の `compound_assign`・`multi_index_assign_key`・`multi_index_inner` にある `offset.span = comp_span` / `off.span = expr.span` の 3 か所を削除。**チケットからの調整**: 合成された `Slice.Pos` に `comp_span`（`^row` 全体）を残すと、`offset.span` が `^` を覆わなくなった後に `^` 上のホバーへ `Slice.Pos` が新しく現れたため（テストで確認）、`build_element_or_pos_key` のシグネチャは変えず `Slice.Pos` も `offset.span` をそのまま使う形にした。`m[^"a", 0]` の `E1003` は `"a"` の位置のまま変わらない。
- D: `src/const_type_expr.rs` に `visit_referenced_const_spans` を追加（`visit_referenced_consts` はこれへ委譲）し、`src/semantic.rs` に `const_ref_entry` を追加。`type_entry` から `FixedArray` の長さと `Apply` の長さ引数（`Names::length_parameters`）に対して `Names::const_scalar` が定数と判断した名前を `Links::callables` へ参照登録する。
- E: `src/computation.rs` の `is_builder_operation` を `pub(crate)` 化し `src/check.rs` から再公開。`src/lsp.rs` の `rename_target`（`prepareRename` 共通）と `Session::rename` で、`.tc` の関数の操作名およびルート `Main.tz` の `main`（旧名・新名とも）を `-32803` と理由メッセージで拒否。
- テスト: `tests/lsp.rs` に `gb61_a`〜`gb61_e` の 5 テスト、`tests/warnings.rs` に `gb61_deprecated_use_reported_at_end_of_do_bang_statement` を追加（GB62 の `104a7457` は修正不要でそのまま通過）。
- 検証:
  - `cargo fmt --all -- --check`: 成功
  - `cargo clippy --locked --workspace --all-targets -- -D warnings`: 成功
  - `cargo nextest run --locked --profile ci --color never --show-progress=none --status-level=fail --final-status-level=fail --failure-output=immediate-final --test suite_tooling --test suite_frontend -E '(binary(suite_tooling) & (test(lsp::) | test(kg::))) | (binary(suite_frontend) & test(warnings::))'`: 169 passed, 0 failed
- 文書: 既存仕様（`README.md`・`vsc/README.md`・言語仕様）に反する不具合の修正のため、`docs/` および `tsuzuri-docs` の更新は不要。
- 変更ファイル: `src/check.rs`, `src/check/checker_expr.rs`, `src/computation.rs`, `src/const_type_expr.rs`, `src/lsp.rs`, `src/semantic.rs`, `tests/lsp.rs`, `tests/warnings.rs`, `_features/_completed/GB61-lsp-rename-misses-uses.md`, `_features/_completed/GB61-appendix-model.md`。
