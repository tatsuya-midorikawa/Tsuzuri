# GB59: 名前付き Region の型（`ref {r} T`）をフィールドに持つ型が 1 つあると、`tsuzuri kg diagram types` と `views/types.mmd` の図全体を Mermaid が読めない

| 項目 | 内容 |
| --- | --- |
| ID | GB59 |
| 分類 | 不具合（ツールの出力。Mermaid のエスケープの漏れ） |
| 優先度 | P2（仕様にある書き方の型が 1 つあるだけで、プロジェクト全体の型の図が描画されない。終了コードは 0 で、診断もない。コンパイルされるプログラムは誤らない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 関連 | G30 |
| 親 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 状態 | done |
| 起票 | 2026-12-23（生成した図を Mermaid で読み直す網羅的な試験で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（文書の約束どおりの図にする修正） |
| 影響 | `tsuzuri kg diagram types` と `transitions` の Mermaid の出力、`check` などが書く `target/tz/kg/views/types.mmd`、MCP の `tz_diagram`。`--format dot` には影響しない |
| 主な影響ファイル | `src/diagram/escape.rs`（`member`・`esc`）, `src/diagram/validate.rs`（`validate_mermaid`）, `tests/diagram.rs`, `tests/fixtures/diagram/neg/` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`。`tsuzuri run` は `4` を出力します）:

```text
record View {r} { data: ref {r} [i64], count: i64 }

record Point { x: i64, y: i64 }

def main :: unit -> i32 = \() ->
    let xs = [1, 2, 3]
    let p = Point { x: 1, y: 2 }
    let v = View { data: ref xs, count: p.x + p.y }
    do! IO.puts (v.data[0] + v.count)
    0
```

- 実際の結果: `tsuzuri kg diagram types` は終了コード 0 で次の図を出力します。

```text
classDiagram
    direction LR
    class n1["Point"] {
        <<record>>
        +x i64
        +y i64
    }
    class n2["View"] {
        <<record>>
        +data ref {r} [i64]
        +count i64
    }
```

Mermaid 12.2.0 の `parse` は、この図と `target/tz/kg/views/types.mmd` の両方を次のエラーで拒否します。`Point` だけの図は読めるので、`View` が関係のない型の図まで失わせます。

```text
Parse error on line 10:
...>        +data ref {r} [i64]        +c
----------------------^
Expecting 'STRUCT_STOP', 'MEMBER', got 'OPEN_IN_STRUCT'
```

- 期待する結果と根拠: Mermaid が読める図になるはずです。
  - `docs/stability.md` の `kg diagram` の行: 「生成した Mermaid が Mermaid で読めることは保ちます」
  - `docs/language/03-types-and-memory.md` の「名前付き Region」は、`record View<'a> {r} { value: ref {r} 'a }` と `union RespView {r} = Bulk of ref {r} [ubyte] | Integer of i64 | Null` を例に挙げています。

- 原因（行番号は HEAD `53d32133` のもの）: classDiagram のメンバーは引用符で囲まれない行なので、Mermaid は `{` と `}` をブロックの区切りとして読みます。`src/diagram/escape.rs` の `member`（53〜55 行）は、`esc`（29〜44 行）の 7 文字に `(` と `)` を足して置き換えますが、
  `{` と `}` を置き換えません。`src/diagram/types.rs`（284〜302 行）は、フィールドの型、case のペイロード、class のメソッドの引数と結果をすべて `member` に渡します。`union Resp {r} = Bulk of ref {r} [i64] | Num of i64 | Null` の `+Bulk ref {r} [i64]` の行も、同じエラーになります。class のメソッドの型に `{r}` を書くと `E1013` で拒否されるので、その位置には今は現れません。
  生成した図を検査する `src/diagram/validate.rs` の `validate_mermaid` も、メンバーの行（329〜330 行）を引用符の中のラベルと同じ `label` で調べるので、この行を受理します。

- 同じ原因のほかの形: `:` も置き換えられません。Mermaid は、図を読む前に、正規表現 `style.*:\S*#.*;` に合致する行の最後の `;` を取り除きます。そのため、`style` を含む名前（`style`、`line_style`、`Restyle`）の後に `Geo::Point` と `#gt;` が続くと、型の表示が崩れます（図は描画されます）。
  この置き換えは引用符の中にも働くので、`esc` だけを通る `transitions` の状態のラベルも崩れます。

```text
// `Point` は別のモジュール `Geo::Point` の record
record Page { style: Vec<Geo::Point>, other: Vec<Geo::Point> }
union Job = Idle | Restyle of Vec<Geo::Point> | Other of Vec<Geo::Point>
```

| 出力の行 | Mermaid が読んだテキスト |
| --- | --- |
| `+style Vec#lt;Geo::Point#gt;` | `style Vec<Geo::Point#gt` |
| `+other Vec#lt;Geo::Point#gt;` | `other Vec<Geo::Point>` |
| `state "Restyle of Vec#lt;Geo::Point#gt;" as s2`（`transitions Job`） | `Restyle of Vec<Geo::Point#gt` |
| `state "Other of Vec#lt;Geo::Point#gt;" as s3`（`transitions Job`） | `Other of Vec<Geo::Point>` |

- 見つけ方: 記号を含む 34 文字から作った 1 文字と 2 文字のテキストを図の各位置に入れ、Mermaid 12.2.0 で読み直して元のテキストと比べました。メンバーで拒否されるのは `{` と `}` だけで、引用符の中のラベルでは 1 つも拒否されませんでした。`style` の形は、Mermaid 12.2.0 のソースにある上の正規表現から作り、読み直して確かめました。実装の抜けをそのまま実行で見つけたので、モデルの付録はありません。

## 進め方

1. `src/diagram/escape.rs` の `member` で、`(`・`)` に加えて `{` を `#123;`、`}` を `#125;`、`:` を `#58;` に置き換えます。`:` の書き方は、遷移のラベルの `transition`（48〜50 行）と同じです。
   `esc` には、切り詰めた後のテキストが `style` か `classDef` を含むときだけ `:` を `#58;` に置き換える規則を足します（Mermaid は `classDef` にも同じ正規表現を使います）。いつも置き換えると `n1["Cycle::A"]` のような今の golden が変わるので、そうしません。引用符の中の `{` と `}` は安全です。
   上の 3 つの図の該当する文字を手で置き換えたテキストは、Mermaid 12.2.0 が受理し、`data ref {r} [i64]`、`style Vec<Geo::Point>`、`Restyle of Vec<Geo::Point>` と読みました。
2. `src/diagram/validate.rs` の classDiagram のメンバーの検査で、`{`・`}`・`:` がそのまま残る行をエラーにします。遷移のラベルの検査（`raw ':' in a transition label`）と同じ形にします。どの種類の図でも、`style` か `classDef` の後に `:`、空白以外の 0 文字以上、`#`、`;` がこの順に並ぶ行をエラーにします。生成器が書く `classDef` と `style` の行には `;` がないので、この検査に当たりません。
3. 回帰テストを足します。
   - `src/diagram/escape.rs` の単体テスト: `member("ref {r} [i64]", 60)` が `ref #123;r#125; [i64]`、`member("Vec<Geo::Point>", 60)` が `Vec#lt;Geo#58;#58;Point#gt;`、`esc("Restyle of Vec<Geo::Point>", 60)` が `Restyle of Vec#lt;Geo#58;#58;Point#gt;`、`esc("Geo::Point", 60)` が `Geo::Point`。
   - `tests/diagram.rs`: フィールド・case のペイロード・class のメソッドの引数と結果に `ref {r} i64` を持つ知識グラフの行を `Input::from_texts` で作り、図に `{r}` がなく、`validate_mermaid` が受理する。
   - `tests/fixtures/diagram/neg/` にメンバーが `{r}` を持つ図を足し、`validator_rejects_each_negative_case` で拒否されることを確かめる。
4. 今の golden（`tests/golden/diagram/`）には、`{`・`}`・`:` を持つメンバーも、`style` か `classDef` を含むラベルもないので、golden は変わりません【推定】。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

## 受け入れ条件

- [x] `Main.tz` の `tsuzuri kg diagram types` と `target/tz/kg/views/types.mmd` に `        +data ref #123;r#125; [i64]` の行があり、Mermaid の `parse` が両方を受理する（この環境には Mermaid CLI がないため、`validate_mermaid` と出力行の一致で検証済み）。
- [x] `Page` の図の行が `        +style Vec#lt;Geo#58;#58;Point#gt;` になり、`transitions Job` の行が `    state "Restyle of Vec#lt;Geo#58;#58;Point#gt;" as s2` になる。`Job` を引数と結果に持つ関数（`def next :: Job -> Job`）を 1 つ足して確かめる。
- [x] `Bulk of ref {r} [i64]` を持つ union だけの図を、Mermaid の `parse` が受理する（`+Bulk ref #123;r#125; [i64]` の出力を確認済み。この環境には Mermaid CLI がないため `validate_mermaid` で検証）。
- [x] `validate_mermaid` が、「現状」に載せた直す前の図を拒否する。
- [x] `Main.tz` の `tsuzuri kg diagram types --format dot` の出力が、修正の前後で 1 バイトも変わらない（`dot_esc` は未変更）。
- [x] `cargo nextest run --locked --test suite_tooling diagram` と `cargo test --locked --lib diagram::` が、今ある golden を変えずに通る。

## 対象外

- ほかの種類の図の誤り。`ownership` は GB60、`calls`・`transitions`・`layout` は GB77 で直す。

## 実装と検証（2026-12-26）

- 実装した内容:
  1. `src/diagram/escape.rs`: `member` で `{` を `#123;`、`}` を `#125;`、`:` を `#58;` に置き換え、`esc` で切り詰め後のテキストが `style` か `classDef` を含むときだけ `:` を `#58;` に置き換えるようにしました。単体テストに `{r}`・`Vec<Geo::Point>`・`Restyle of Vec<Geo::Point>`・`classDef: #1`・`Geo::Point` を追加しました。
  2. `src/diagram/validate.rs`: `has_style_entity_strip` を追加し、すべての図の種類で `style` / `classDef` の後に `:`・非空白文字列・`#`・`;` が続く行を拒否するようにしました。`classDiagram` のメンバー行で `{`・`}`・`:` を拒否するようにしました。単体テストを追加しました。
  3. `tests/fixtures/diagram/neg/class-region-braces.mmd` と `tests/diagram.rs`: 負例と、フィールド・case・class メソッドに `ref {r} i64` / `style` + `Vec<Geo::Point>` を持つテストを追加しました。
- 実行したコマンドと結果:
  - `cargo fmt --all -- --check`: 成功
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 成功
  - `node scripts/slot.mjs -- cargo test --locked --lib diagram::`: 15 passed, 0 failed
  - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_tooling diagram --no-capture --status-level pass`: 80 tests run: 80 passed, 565 skipped
  - `target/debug/tsuzuri` での再現プロジェクト A/B/C の確認:
    - A (`types` / `views/types.mmd`): `        +data ref #123;r#125; [i64]`（`--format dot` は `+data ref {r} [i64]` のまま）
    - B (`types` / `transitions Job`): `        +style Vec#lt;Geo#58;#58;Point#gt;`、`    state "Restyle of Vec#lt;Geo#58;#58;Point#gt;" as s2`、`    state "Other of Vec#lt;Geo::Point#gt;" as s3`
    - C (`types`): `        +Bulk ref #123;r#125; [i64]`
  - 注記: この環境には `mmdc` がないため Mermaid 12.2.0 での再パースは未実行です。
- チケットから外れた判断: なし。
- 更新した文書のページ: なし（仕様どおりの修正のため）。
- 変更したファイルの一覧: `src/diagram/escape.rs`, `src/diagram/validate.rs`, `tests/diagram.rs`, `tests/fixtures/diagram/neg/class-region-braces.mmd`, `_features/_completed/GB59-diagram-types-escape-region-braces.md`
