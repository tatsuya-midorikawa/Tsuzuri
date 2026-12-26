# GC39: `tsuzuri fix` の「確実な」修正案が、省略記法のフィールド `{ x, y }` を `{ x, _y }` に変えて全体を止め、`to_string` を同じ名前のローカル変数 `str` の呼び出しに変えて結果を変える

| 項目 | 内容 |
| --- | --- |
| ID | GC39 |
| 分類 | 不具合（診断の `certain` の修正案の誤り） |
| 優先度 | P2（A は、使わないフィールドのある分割代入だけで `tsuzuri fix` がプロジェクト全体で何も直さなくなる。B は、警告なしにプログラムの結果が変わる。ただし、古い関数名と `str`・`int`・`flt`・`strdup` という名前のローカル変数の両方があるときだけ） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 関連 | G24・C15・KS06・E19 |
| 親 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 状態 | done |
| 起票 | 2026-12-23（修正案を適用したプログラムを、もう一度検査して実行する調査で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（G24 の D2「`certain` は意味を保つ契約で、違反は出す側の欠陥」に合わせる） |
| 影響 | `tsuzuri fix`、`check --json` の `fixes`、LSP のクイックフィックス。A は `W1001`、B は `E1040`（`renamed_builtin`） |
| 主な影響ファイル | `src/warnings.rs`（`unused_locals`）, `src/control.rs`（レコードパターン）, `src/check.rs`（`Checker`、`finish_one`）, `src/check/checker_expr.rs`（`renamed_builtin_diagnostic`）, `src/explain/codes/E1040.md`, `tests/fix.rs`, `docs/language/07-diagnostics.md` |
| 再現 | 「現状」を参照 |

## 現状

`certain` の修正案は、確認なしで適用されます。`tsuzuri-docs/docs/compiler/cli.md` は `certain` を「意味を変えない機械的修正」と説明し、G24 の D2 も「`certain` は意味を保つ契約で、違反は出す側の欠陥」と決めています。行番号は HEAD `53d32133` のものです。

### A. 省略記法のフィールド（`W1001`）

```text
record Point { x: i64, y: i64 }

def first :: Point -> i64 = \p ->
    let { x, y } = p
    x

def main :: unit -> i32 = \() ->
    let unrelated = 1
    do! IO.puts $"{first (Point { x: 4, y: 2 })}"
    0
```

- 実際の結果: `tsuzuri check` は、`y` と `unrelated` に `W1001` と修正案 `Prefix 'y' with '_'`・`Prefix 'unrelated' with '_'` を出します。`tsuzuri fix` は何も変えずに止まり、関係のない `unrelated` も直りません。エディターで `y` の修正案だけを適用すると、`{ x, _y }` になり、`E1007` のエラーになります。

```text
$ tsuzuri fix Main.tz
<command line>:1:1: error[E2008]: the fixes would introduce E1007 in 'Main.tz' at line 4: record has no field '_y'; no file was changed; review the fixes with tsuzuri check --json
```

- 期待する結果: 4 行目が `let { x, y: _y } = p`、8 行目が `let _unrelated = 1` になります。手でこう書き換えると、警告なしで `4` を出力します。
- 原因: `unused_locals`（`src/warnings.rs` 72〜88 行）は、変数の範囲を `_名前` に置き換えます。省略記法では、同じ範囲がフィールドの名前でもあります（`src/parse_control.rs` の `record_pattern` が、フィールドと変数を同じ識別子から作ります）。74〜77 行の条件は、この場合を除いていません。
- 同じ原因のほかの形: 引数 `\{ x, y } -> x`、`match` のアーム `| Point { x, y } -> x`、`for { x, y } in points do` も、同じ `E2008` になります。`{ x, y: b }` の `b` は、正しく `y: _b` に直ります。

### B. 改名された組み込み関数（`E1040`）

```text
def label :: i64 -> string = \n ->
    let str = \(x: i64) -> $"item {x}"
    str n + " / " + to_string n

def main :: unit -> i32 = \() ->
    do! IO.puts (label 5)
    0
```

- 実際の結果: `tsuzuri check` は `error[E1040]: 'to_string' is now 'str'` と `fix (certain): write 'str'` を出します。`tsuzuri fix` は `applied 1 fix in 1 file` で成功し、3 行目を `str n + " / " + str n` に変えます。結果は警告なしでコンパイルされ、`item 5 / item 5` を出力します。
- 期待する結果: 元のプログラムの意味は `item 5 / 5` です（ローカルの関数を `item` に改名し、`to_string` を `str` に直して確かめました）。`docs/language/07-diagnostics.md` の `E1040` の行は、`DataChannel` と `Routine` については、新しい名前が「同じ名前のローカルの束縛」を指すときの規則を決めています。`renamed_builtin` については、古い名前の規則しかありません。
- 原因: `renamed_builtin_diagnostic`（`src/check/checker_expr.rs` 15450〜15466 行）は、古い名前が何にも解決しないときに呼ばれます（15440 行と 15520 行）。新しい名前がその場所で何に解決するかは調べずに、`Certain` の修正案を付けます。`tsuzuri fix` が適用の後で調べるのは、エラーと警告が増えないことだけなので、この誤りは見つかりません。
- 同じ原因のほかの形:

| 形 | `tsuzuri fix` の結果 |
| --- | --- |
| 内側のラムダ（`let g = \(k: i64) -> to_string k`）の外側に、ローカルの関数 `str` がある | 適用される。ラムダの中の呼び出しが変わる |
| 引数の名前が `str`（`\str n -> str n + " / " + to_string n`） | 適用される。`to_string` が引数の呼び出しに変わる |
| ローカルの関数 `int`・`flt`・`strdup` と、`to_int`・`to_float`・`clone_string` | 適用される。どれもローカルの関数の呼び出しに変わる |
| `let str = to_string n` の後の `str + "," + to_string (n * 2)` | `E2008`（`E1005 only a function value can be called`）。プロジェクトのほかの修正も適用されない |
| 定数の型引数 `<const str: i64>` を持つ関数の中の `to_string n` | 同じ `E2008` |

- 見つけ方（A・B）: 修正案を適用したソースを検査し、実行の結果を比べました。実装の抜けをそのまま実行で見つけたので、モデルは使っていません。

## 進め方

1. A: `Checker` に、省略記法で束縛した変数の開始位置の集合を足し、レコードパターンを検査するところ（`src/control.rs` の 1896 行。`field.shorthand` を読める）で記録します。`finish_one`（`src/check.rs` 10189 行）が、それを `unused_locals` に渡します。この変数の編集のテキストは、`_y` ではなく `y: _y` にします。`note_name` の記録（`NameTarget::Field`）は、索引を作るときだけ残るので使えません。`_y` がすでに使われているときに修正案を出さない規則と、メッセージとタイトルは変えません。
2. B: `renamed_builtin_diagnostic` で、新しい名前が組み込み関数以外に解決するかを調べます。調べるのは、名前の解決で組み込み関数より先に見る、ローカル変数（`self.local`）と定数の型引数（`type_parameters` の `#名前` と `#?名前`）です。アクティブパターンのケースは大文字で始まり（`E1020`）、モジュールの `def str` は `E1001` になるので、調べる必要はありません。解決するときは修正案を付けず、ヘルプに、先にローカルの `str` を改名するよう書きます。`std::str` という書き方はないので、E19 のように修飾を付ける案は使えません。
3. `tests/fix.rs` に、上のすべての形を足します。適用した後のテキストと、修正案がないことを確かめます。
4. `docs/language/07-diagnostics.md` の `W1001` の修正案の説明（46 行）と `E1040` の `renamed_builtin` の説明（94 行）、`src/explain/codes/E1040.md`、`tsuzuri-docs/docs/compiler/diagnostics.md` を合わせ、`node scripts/gen-docs.mjs` を実行します。

A と B は別の関数なので、コミットを分けられます。

## 受け入れ条件

- [x] A の `tsuzuri fix Main.tz` が 2 つの修正を適用し、4 行目が `let { x, y: _y } = p`、8 行目が `let _unrelated = 1` になる。結果は警告なしで `4` を出力する。
- [x] 引数・`match` のアーム・`for` の省略記法でも、`y` が `y: _y` になり、`E2008` にならない。`{ x, y: b }` は、今と同じく `y: _b` になる。
- [x] B のプログラムと、表の 1〜3 行目の形で、`E1040` に修正案が付かず、`tsuzuri fix` がその行を変えない。
- [x] 表の 4〜5 行目の形で `E2008` にならない。4 行目では、`let str = to_string n` と、ほかの関数の `to_string` は `str` に直り、`str` が見える場所の `to_string` だけが `E1040` のまま残る。
- [x] 新しい名前のローカル変数が見えない場所では、4 つの名前の `certain` の修正案が今と同じように付く（`let text = to_string 5` の後に `let str = 1` がある形を含む）。
- [x] `cargo nextest run --locked --test suite_frontend fix::` が通る。

## 対象外

- `tsuzuri fix` が、`E2008` の原因になった修正案だけを捨てて続けること（G24 の D2 が却下した案）。

## 追加の調査結果（2026-12-24）

HEAD `f9bf9498` のコンパイラ（`2026.12.22+stable.1`、macOS arm64）で確かめました。`src/check/checker_expr.rs` は `53d32133` から変わっていません。

### B の続き: レコードの省略記法では、`E1040` の修正案がフィールドの名前も変える

```text
record Printer { to_string: i64 -> string }

def main :: unit -> i32 = \() ->
    let unrelated = 1
    let format = Printer { to_string }
    let show = format.to_string
    do! IO.puts (show 5)
    0
```

- 実際の結果: `tsuzuri check Main.tz` は、`to_string` に `E1040` と `fix (certain): write 'str'` を出します。`tsuzuri fix Main.tz` は何も変えずに止まり、4 行目の `unrelated` も直りません。

```text
<command line>:1:1: error[E2008]: the fixes would introduce E1007 in 'Main.tz' at line 5: record 'Main.Printer' has no field 'str'; no file was changed; review the fixes with tsuzuri check --json
```

- 期待する結果: 5 行目が `Printer { to_string: str }`、4 行目が `let _unrelated = 1` になり、`5` を出力します。`Printer { to_string: to_string }` と書いた形は、今もこう直ります。
- 原因: 省略記法では、値の名前がフィールドの名前と同じ範囲にあります（`src/parser.rs` の `record` と `record_update` が、1 つの識別子から両方を作ります）。`renamed_builtin_diagnostic`（15450 行）は、その範囲を `str` に置き換えます。ローカルの `str` はないので、「進め方」2 の条件では修正案が残ります。
- 同じ原因のほかの形: `{ base with to_string }` と、`to_int`・`to_float`・`clone_string` の省略記法も、同じ `E2008` になります。

### 「進め方」2 への追加

`Checker` に、省略記法で書いたフィールドの開始位置の集合を足します。レコードの構築と更新で、`field.shorthand` を読める 2 か所（`src/check/checker_expr.rs` の 12580 行と 13273 行）が、値を検査する前に記録します。A で足す集合は束縛した変数の位置なので、別にします。

`renamed_builtin_diagnostic` は、位置がこの集合にあれば、編集を `to_string: str`、タイトルを `write 'to_string: str'` にします。新しい名前がローカル変数か定数の型引数に解決するときに修正案を付けない規則は、省略記法でも先に調べます。

この変更と「進め方」2 をソースの複製に当てると、上の形がすべて期待どおりに直り、`suite_frontend` の 635 個（`fix::` を含む）が通りました。

### 追加する受け入れ条件

- [x] 上の `Main.tz` で、`tsuzuri fix Main.tz` が 2 つの修正を適用し、5 行目が `let format = Printer { to_string: str }`、4 行目が `let _unrelated = 1` になる。結果は警告なしで `5` を出力する。
- [x] `{ base with to_string }` が `{ base with to_string: str }` になる。
- [x] `record Convert { to_int: f64 -> i64, to_float: i64 -> f64, clone_string: ref string -> string }` の `Convert { to_int, to_float, clone_string }` が `Convert { to_int: int, to_float: flt, clone_string: strdup }` になる。
- [x] ローカルの `str` が見える場所の `Printer { to_string }` には修正案が付かず、`tsuzuri fix` がその行を変えない。
- [x] ローカルの `let to_string = \(n: i64) -> $"<{n}>"` がある `Printer { to_string }` と `{ base with to_string }` は、今と同じく `E1040` にならず、ローカルの関数を使う。

## 実装と検証（2026-12-26）

- A: `Checker::shorthand_fields`（`CheckerWatermark` で rollback）を追加し、`src/control.rs` のレコードパターン検査で `field.shorthand` の `(source, start)` を記録して `warnings::unused_locals` に渡すようにした。省略記法フィールドの `W1001` 修正案は `y: _y` を出力する。
- B: `src/check/checker_expr.rs` の `renamed_builtin_diagnostic` で、新名が `self.local(replacement)` または定数の型引数（`#replacement` / `#?replacement`）に解決する場合は修正案を付けず、先の改名を案内する `help` を返すようにした。
- B の続き（2026-12-24 追記）: `Checker::shorthand_value_fields` を追加し、レコード構築・更新で `field.shorthand` の `(source, start)` を値の検査前に記録、`renamed_builtin_diagnostic` でシャドーされていない省略記法の編集を `old: new`（タイトル `write 'old: new'`）にするようにした。
- 文書: `src/explain/codes/E1040.md`（1,378 文字、修正案 3 件）と `docs/language/07-diagnostics.md` を更新（`docs/language.md` の再生成と `tsuzuri-docs` の `docs/compiler/diagnostics.md` 同期は統合時に実施）。
- 回帰テスト: `tests/fix.rs`（`gc39_shorthand_field_and_shadowed_renamed_builtin_fixes`）。
- 検証結果:
  - `cargo fmt --all -- --check` 通過
  - `cargo clippy --locked --workspace --all-targets -- -D warnings` 通過
  - `suite_frontend` (`fix::`): 26 passed（既存 25 + 新規 1）
  - `suite_frontend` (`explain::`): 17 passed
- 変更ファイル: `src/warnings.rs`, `src/control.rs`, `src/check.rs`, `src/check/checker_expr.rs`, `src/explain/codes/E1040.md`, `docs/language/07-diagnostics.md`, `tests/fix.rs`, `_features/_completed/GC39-fix-certain-edits-punned-field-and-renamed-builtin.md`。
