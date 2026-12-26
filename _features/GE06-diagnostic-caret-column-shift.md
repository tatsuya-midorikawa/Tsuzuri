# GE06: テキスト形式の診断で、10 行目以降の行を引用するとキャレット（`^`）が該当する文字より左にずれ、行番号の桁数が増えるほど離れた文字を指す

| 項目 | 内容 |
| --- | --- |
| ID | GE06 |
| 分類 | 不具合（診断の表示の誤り。テキスト形式のキャレットの位置） |
| 優先度 | P3（誤るのはテキスト形式のキャレットの行だけで、見出しの `パス:行:列` と `--json` の `span` は正しい） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW27](../_perfs/PW27-wave27-p3-cli-cache-fmt-fix-lsp-mcp-kg-and-repl.md) |
| 関連 | [G22](_completed/G22-diagnostic-v2.md)（今の `write_quote` を切り出し、テキスト形式の出力を `tests/diagnostic_v2.rs` で固定したチケット）, [G33](_completed/G33-spec-rule-ids-conformance.md)（規則 DIA-007 を定めたチケット）, [GC90](_completed/GC90-trap-position-prefix-match.md)（同じ `E2005` の引用で、示す位置そのものが誤る不具合） |
| 親 | [PW27](../_perfs/PW27-wave27-p3-cli-cache-fmt-fix-lsp-mcp-kg-and-repl.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（行番号の桁数によるずれは、文書が示す表示に戻す修正。タブの後のずれは文書に定めがないが、同じ関数の字下げだけを変え、診断のコード・位置・`--json` を変えない） |
| 影響 | 10 行目以降の位置か、同じ行の左側にタブがある位置を引用するテキスト形式の診断。エラー、警告、`note:` の引用、`run` のトラップの `E2005` の引用で確認した。プログラムの受理・拒否と生成コードには影響しない |
| 主な影響ファイル | `crates/tsuzuri-diagnostics/src/diagnostic.rs`（`write_quote`、`:767-776`）, `tests/diagnostic_v2.rs`（`old_text`、`:421-439`）, `tests/conformance/DIA/`, `docs/language/07-diagnostics.md` |
| 再現 | 「現状」を参照 |

## 現状

テキスト形式の引用は、`crates/tsuzuri-diagnostics/src/diagnostic.rs:767-776` の `write_quote` が書きます。

```rust
/// Appends the line of `column` and a caret under it, unless the line is empty.
fn write_quote(output: &mut String, source: &str, line: usize, column: usize) {
    let text = source.lines().nth(line - 1).unwrap_or("");
    if !text.is_empty() {
        let start = column.saturating_sub(41);
        let snippet: String = text.chars().skip(start).take(120).collect();
        let indent = " ".repeat(column - 1 - start);
        let _ = write!(output, "\n  {line} | {snippet}\n    | {indent}^");
    }
}
```

呼び出すのは `render_with`（`:562`）だけで、主の位置（`:574`）と、`related` の位置ごとの `note:`（`:588`）に使います。`check`・`build`・`run`・`script` のほか、`src/repl.rs:274` の REPL と `src/mcp/check.rs:73, 124` の MCP も `render_with` を通ります（REPL と MCP の出力は実行して確認していません）。

以下の結果は、`target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`、macOS arm64）で、プログラムを 1 個ずつ別のディレクトリに `Main.tz` として置いて実行したものです。Linux と Windows では実行していません。`write_quote` にホストで変わる分岐はありません。

### 欠陥 1: キャレットの行の余白が、行番号の桁数に合わせて広がらない（`diagnostic.rs:774`）

- 引用した行の左の余白は `  {line} | ` で、幅は 5 桁と行番号の桁数の和です。キャレットの行の左の余白は `    | ` で、幅は 6 桁に固定されています。
- 2 つの幅が等しいのは、行番号が 1 桁のときだけです。それ以外では、キャレットが「行番号の桁数 − 1」桁だけ左にずれます。

再現（9 行のコメントの後の 10 行目に型の誤りがある）:

```text
// filler
// filler
// filler
// filler
// filler
// filler
// filler
// filler
// filler
let x: i64 = true
Debug.print x
```

`tsuzuri check Main.tz` の結果（標準エラー出力、終了コード 1）:

```text
./Main.tz:10:14: error[E1003]: expected i64, found bool
  10 | let x: i64 = true
    |              ^
  note: the type annotation declares this type
    --> ./Main.tz:10:8
  10 | let x: i64 = true
    |        ^
```

キャレットは、`true` の 1 つ左の空白と、`i64` の 1 つ左の空白を指しています。期待する結果は、キャレットが列 14 の `t` と列 8 の `i` の下に来る次の表示です。

```text
./Main.tz:10:14: error[E1003]: expected i64, found bool
  10 | let x: i64 = true
     |              ^
  note: the type annotation declares this type
    --> ./Main.tz:10:8
  10 | let x: i64 = true
     |        ^
```

根拠は次のとおりです。桁がずれた表示を形式として定めた文書はありません。

- `spec/rules/DIA.md:13`（DIA-007）: "The human format MUST be `path:line:column: severity[code]: message` followed by the source line and a caret line."
- `tsuzuri-docs` の `docs/compiler/diagnostics.md:17`: 「該当行のソース引用（エラー列の前後最大 120 文字）とキャレット（`^`）が表示されます」。同じページの例（`:21-25`、`:37-45`）では、キャレットが見出しの列の文字の下にあります。
- `write_quote` のコメント: "Appends the line of `column` and a caret under it"。

条件を変えた結果です。「文字の桁」は見出しの列が指す文字の桁、「`^` の桁」はキャレットの桁で、どちらも出力の行の左端を 0 とする端末の桁です。

| 引用した位置 | 文字の桁 | `^` の桁 | ずれ |
| --- | ---: | ---: | ---: |
| `let x: i64 = true` の `true`、1 行目 | 19 | 19 | 0 |
| 同、9 行目 | 19 | 19 | 0 |
| 同、10 行目 | 20 | 19 | 1 |
| 同、99 行目 | 20 | 19 | 1 |
| 同、100 行目 | 21 | 19 | 2 |
| 同、1000 行目 | 22 | 19 | 3 |
| 同、10000 行目 | 23 | 19 | 4 |
| 12 行目の列 103（引用が行の途中の列 63 から始まる長い行） | 47 | 46 | 1 |
| `E1012` の主の位置、10 行目の列 17 | 23 | 22 | 1 |
| 同じ `E1012` の `note: value moved here`、9 行目の列 17 | 22 | 22 | 0 |
| 警告 `W1001`、10 行目の列 5 | 11 | 10 | 1 |
| `run` のゼロ除算の `E2005`、10 行目の列 29 | 35 | 34 | 1 |

10 行目の `true` の例は、`build` と `script` でも `check` と同じ引用になりました。`check --json` は `"line":10,"column":14` を返し、正しい位置です。

表の後半の行のプログラムは次のとおりです。

- 列 103: 11 行の `// filler` の後に、90 個の `a` を名前にした `let aaa…a: i64 = true` と `Debug.print 1` を置きます。
- `E1012`: 5 行の `// filler` の後に、`def consume :: own string -> i64`、`fn consume text = text.length`、`let text = "a" + "b"`、`let a = consume text`、`let b = consume text`、`Debug.print (a + b)` を置きます。
- `W1001`: 9 行の `// filler` の後に、`let x = 1` と `Debug.print 1` を置きます。
- `E2005`: 9 行の `// filler` の後に、`def f :: i64 -> i64 = \a -> 10 / a` と `Debug.print (f 0)` を置きます。

既存のテストはこのずれを検出しません。期待値を文字列で書いたテストが比べる引用は、行番号が 1 桁のものだけです（`tests/conformance/DIA/DIA-007-human-format-must-be.tz` は 1 行目だけを調べます）。`tests/diagnostic_v2.rs` の `old_text` は 11 行目と 13 行目の引用も比べますが、同じ固定幅の余白を書き写しています。

### タブの後のずれ（文書に定めがない表示）

`indent`（`diagnostic.rs:773`）は、列より前の 1 文字につき空白を 1 つ書きます。引用した行の該当する文字より前にタブがあると、端末ではタブが次のタブ位置まで進むため、行番号が 1 桁でもキャレットが左にずれます。

```sh
printf 'def f :: i64 -> i64 = \\a ->\n\tlet y: i64 = true\n\ty + a\nDebug.print (f 1)\n' > Main.tz
tsuzuri check Main.tz
```

| 引用した位置（タブ位置は 8 桁ごと） | 文字の桁 | `^` の桁 | ずれ |
| --- | ---: | ---: | ---: |
| 上のプログラムの `true`（2 行目の列 15。行頭がタブ） | 21 | 20 | 1 |
| 同じ行を 10 行目に置く | 21 | 20 | 1 |
| 同じ行を 100 行目に置く | 29 | 20 | 9 |
| `let x: i64 =<タブ>true` の `true`（1 行目の列 14） | 24 | 19 | 5 |
| `let x: i64 = true<タブ>// c` の `true`（1 行目の列 14。タブは文字の後） | 19 | 19 | 0 |

`docs/language.md:6888` は、タブを 1 文字として列番号に数えると定めています。見出しの列 15 と列 14 はこの定めどおりです。キャレットの行でタブをどう表示するかを定めた文書はなく、タブ位置は端末の設定で変わります。そのため、これは仕様への違反ではなく、欠陥 1 と同じ関数で合わせて直す表示の改善として扱います。

### 形式モデルでの反例

Lean 4 のモデルは `write_quote` の 2 行の文字列を組み立てて桁を比べ、F* のモデルは余白の幅を計算します。

```text
theorem caret_aligned_below_line_10 :
    ((List.range 9).all fun l => (List.range sampleLine.length).all fun c =>
      caretAligned sampleLine (l + 1) (c + 1)) = true
theorem caret_misaligned_from_line_10 :
    ((List.range 1191).all fun l => (List.range sampleLine.length).all fun c =>
      !caretAligned sampleLine (l + 10) (c + 1)) = true
theorem caret_cex_tab :
    tokenCol "\tlet y: i64 = true".toList 2 15 = 21
      ∧ caretCol (implQuote "\tlet y: i64 = true".toList 2 15) = 20
```

```text
val caret_aligned_iff : line:pos -> column:pos ->
  Lemma (token_col line column = caret_col column <==> line < 10)
val caret_shift : line:pos -> column:pos ->
  Lemma (token_col line column - caret_col column = width line - 1)
```

`sampleLine` は `let x: i64 = true` で、`width` は行番号の桁数です。2 つ目の定理は、10〜1,200 行目の、`sampleLine` のどの列でもずれることを示します。引用の範囲の計算（`:771-773` の `start`・`snippet`・`indent` の長さ）は正しく、`snippet` の `indent` 文字目が元の行の列 `column` の文字であることを、行の内容を限定せずに、行の中のすべての列について両方のモデルで証明しました。

## 進め方

1. **`write_quote` を直します（`crates/tsuzuri-diagnostics/src/diagnostic.rs:767-776`）**。`start` と `snippet` は変えず、`indent` と書き出しを次のように変えます。

   ```rust
   // A tab stays a tab, so the caret follows the tab stops of the terminal.
   let indent: String = snippet
       .chars()
       .chain(std::iter::repeat(' '))
       .take(column - 1 - start)
       .map(|character| if character == '\t' { '\t' } else { ' ' })
       .collect();
   let digits = line.to_string().len();
   let _ = write!(output, "\n  {line} | {snippet}\n  {:digits$} | {indent}^", "");
   ```

   - タブをタブのまま書く方法は、2 つの行の余白の幅が等しいことを前提にします。そのため、余白とタブの修正は同時に入れます。
   - `chain(repeat(' '))` は、字下げの長さを今と同じ `column - 1 - start` に保ちます。行の長さより 1 大きい列（`let x: i64 = (` の後に改行がないファイルの `E0002` の列 15 など）には要りません。CRLF の行では、`location` が `\r` を数え、`lines()` が `\r` を除くので、`\n` から始まる範囲の列は行の長さより 2 大きくなります。そのような範囲を出す診断は見つかっていません。
   - 余白の幅は引用ごとに決めます。1 つの診断の中で、10 行目の主の位置と 9 行目の `note:` の余白の幅は異なってかまいません。診断の中で幅をそろえると、行番号が 1 桁の引用の出力が今と変わるからです。
   - 行番号が 1 桁で、列より前にタブがない引用の出力は、1 バイトも変わりません。
2. **`tests/diagnostic_v2.rs` の `old_text`（`:421-439`）を同じ形式に直します**。この関数は `write_quote` の形式を書き写した参照で、`"\n  {line} | {snippet}\n    | {}^"` の余白を持ちます。`json_without_extras_is_byte_identical`（`:457`）が使うソースのうち、`NAME1` は 11 行目と 13 行目に `E1002` を出すので、`write_quote` だけを直すとこのテストが失敗します。`old_text` の余白を行番号の桁数に合わせ、関数のコメントに、G22 の時点の形式からキャレットの余白だけを変えたことを書きます。`old_json` は変えません。
3. **単体テストを足します（`crates/tsuzuri-diagnostics/src/diagnostic.rs` の `mod tests`）**。期待値は、出力の文字列を手で書きます。
   - 行番号 9・10・99・100・1000 の行を引用した `render` の出力で、キャレットの行の `^` の位置と、引用した行の該当する文字の位置が等しい。
   - 主の位置が 10 行目、`related` の位置が 9 行目の診断で、両方の引用のキャレットが該当する文字の下にある。
   - 12 行目の列 103（引用が行の途中から始まる）で、2 つの位置が等しい。
   - 行頭にタブがある行と、途中にタブがある行を、2 行目と 100 行目に置く。8 桁ごとのタブ位置で展開した後の 2 つの位置が等しい。
   - 列が行の長さより 1 大きい範囲（行末の `\n` を指す）と、CRLF の行で 2 大きい範囲で、字下げが `column - 1` 文字になる。
4. **適合性テストを足します（`tests/conformance/DIA/`）**。DIA-007 の 2 つ目のテストとして、`DIA-007-caret-under-column-from-line-10.tz` を作ります。`// filler` の 9 行の後に `let x: i64 = "s"` と `x` を置き、末尾を次のようにします。

   ```text
   // rule: DIA-007
   // cli: check $DIR
   // expect: exit 1
   // expect: stderr-has "Main.tz:10:14: error[E1003]: "
   // expect: stderr-has "\n  10 | let x: i64 = \"s\"\n     |              ^"
   ```

   `node scripts/check-spec.mjs --write` で、`spec/rules/DIA.md` の Tests の列と `spec/README.md` の表を更新します。規則の文は変えません。
5. **文書に表示の規則を足します**。`docs/language/07-diagnostics.md:42` の後ろ（テキスト形式の説明）に、「キャレット（`^`）は、行番号の桁数にかかわらず、引用した行の該当する文字の下に置かれます。該当する文字より前にあるタブは、キャレットの行にもタブのまま出力されます。」を足し、`node scripts/gen-docs.mjs` で `docs/language.md` を作り直します。`tsuzuri-docs` の `docs/compiler/diagnostics.md:17` にも同じ文を足します。`docs` と `tsuzuri-docs` にある引用の例は、行番号がどれも 1 桁なので直しません。

## 受け入れ条件

- [ ] 欠陥 1 の再現プログラムの `tsuzuri check Main.tz` が、「期待する結果」と同じ出力になり、終了コードは 1 のまま。
- [ ] 欠陥 1 の表の 12 件で、文字の桁と `^` の桁が等しい。1 行目と 9 行目の出力は修正前と同じバイト列になる。
- [ ] タブの表の 5 件で、8 桁ごとのタブ位置で文字の桁と `^` の桁が等しい。
- [ ] 欠陥 1 の再現プログラムの `check --json` の出力が、修正前と同じバイト列になる。
- [ ] 「進め方」の 3 の単体テストと既存の単体テストが通る: `cargo nextest run --locked -p tsuzuri-diagnostics`。行番号が 1 桁の既存の期待値（`renders_warnings_with_their_severity`、`without_extras_the_output_is_unchanged`、`related_in_another_source_uses_the_lookup` など）は書き換えない。
- [ ] `cargo nextest run --locked --test suite_frontend diagnostic_v2 frontend` と `cargo nextest run --locked --test suite_codegen trap_backtrace` が通る。
- [ ] `node scripts/conformance.mjs target/debug/tsuzuri --rule DIA-007` が 2 件とも通り、`node scripts/check-spec.mjs --require-markers` が通る。
- [ ] `node scripts/gen-docs.mjs --check` が通り、`tsuzuri-docs` で `node scripts/check-docs.mjs docs/compiler/diagnostics.md`（`TSUZURI_BIN` と `TSUZURI_REPO` を指定）が通る。

## 対象外

- 全角文字の後のキャレット。`write_quote` は 1 文字を 1 桁と数えるので、全角文字を 2 桁で表示する端末では、`let x: i64 = /* 日本 */ true` の `true` を指すキャレットが 2 桁左に表示される計算になります（端末での表示は確認していません）。診断の引用で文字の表示幅をどう数えるかを定めた文書はなく、コンパイラは表示幅の表を持ちません。
- キャレットを診断の範囲の長さだけ並べる表示（`^^^^`）と、複数の行にまたがる範囲の表示。
- `run` が `E2005` の位置を取り違える不具合（[GC90](_completed/GC90-trap-position-prefix-match.md)）、タプル代入の借用エラーの位置がファイルの先頭になる不具合（[GD44](_completed/GD44-tuple-assign-position-and-internal-names-in-diagnostics.md)）、`E1014` の `note:` の内容の誤り（[GA86](GA86-e1014-note-for-captured-let-mut.md)）。
- LF を伴わない CR の扱い（[GE02](GE02-lone-cr-handling-differs-between-tools.md)）。
