# GC72: 仕様は `Format.parse` が制御文字の埋め文字を拒否すると書いているが、実際に拒否されるのは改行（CR・LF）だけで、タブや ESC は受理される

| 項目 | 内容 |
| --- | --- |
| ID | GC72 |
| 分類 | 不具合（仕様書の誤記） |
| 優先度 | P3（`Format.parse` の動作は正しく、仕様書の表の 1 行だけが違う。その行を信じて、実行時に作った書式から ESC などを除いたつもりになる利用者が誤る） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW28](../_perfs/PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md) |
| 関連 | D07 |
| 親 | [PW28](../_perfs/PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md) |
| 状態 | todo |
| 起票 | 2026-12-23（字句解析器と `Format.parse` の受理する書式を比べて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（実装、`std/Format.tz` の説明、仕様の別の表、利用者向けリファレンスが一致している動作に、残りの 1 行を合わせる） |
| 影響 | 仕様書だけ。コンパイラと標準ライブラリの動作は変えない |
| 主な影響ファイル | `docs/language/03-types-and-memory.md`（「Format 型クラス」の表）, `docs/language.md`（生成）, `tests/fixtures/string_interpolation/Main.tz`, `tests/features.mjs`（`formatParseSpecs`） |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def show :: string -> string = \text ->
    match Format.parse (ref text) with
    | Maybe.Some spec -> $"Some width={spec.width}"
    | Maybe.None -> "None"

def main :: unit -> i32 = \() ->
    do! IO.puts $"TAB  {show "\t>5"}"
    do! IO.puts $"ESC  {show "\u{1b}>5"}"
    do! IO.puts $"LF   {show "\n>5"}"
    do! IO.puts $"CR   {show "\r>5"}"
    do! IO.puts $"\\    {show "\\>5"}"
    do! IO.puts $".2x  {show ".2x"}"
    do! IO.puts $"e    {show "e"}"
    0
```

- 実際の結果: `-O0` と `--backend fast` でも同じです。

```text
$ tsuzuri run Main.tz
TAB  Some width=5
ESC  Some width=5
LF   None
CR   None
\    None
.2x  Some width=0
e    Some width=0
```

- 仕様の文: `docs/language/03-types-and-memory.md` の「Format 型クラス」の表（HEAD `53d32133` の 765 行）は、`Format.parse` を次のように書いています。「書式指定文字列を解析し、文法違反、不正な数値（先頭の `0` や `.05` のような不正精度）、4096 超過、不正な文字（波括弧、引用符、制御文字、不正サロゲート）を含む場合は `None` を返却（空文字列はデフォルトの `Spec` を返却）」
- この行の誤りは 3 つです。
  1. 制御文字のうち、拒否されるのは CR と LF だけです。
  2. 拒否される `\` が、不正な文字の一覧にありません。
  3. 「文法違反」とだけ書いているので、`.2x` と `e` も `None` になると読めます。同じ章の「文字列補間」は、整数の基数指定への精度の指定と、精度のない `e` を `E0001` としているからです。`Format.parse` は、種別と精度の組み合わせを検査しません。
- 実装が正しいと判断した根拠: 「文字列補間」の表は、埋め文字を「`{`、`}`、`"`、`\`、および改行以外の Unicode スカラー 1 文字」としています。`std/Format.tz:42-45` の説明は、拒否する文字に CR・LF・`\` を挙げ、「a type letter that does not fit the precision (`.2x`) is not rejected」と書いています。`tsuzuri-docs/docs/stdlib/text/format.md` も同じです。
- 原因: この行は、コミット `0116bf27`（2026-10-06）の文書の書き直しで変わりました。その前は「lexer が拒否する fill（`{`・`}`・`"`・`\`・CR・LF、サロゲートペアの片割れ）は `None` です。type と precision の組み合わせは検査しません。」でした。
- 見つけ方: 埋め文字を変えた書式を、字句解析器と `Format.parse` の両方に渡して、受理するかどうかを比べました。モデルが関わらない文書の誤りなので、付録はありません。

## 進め方

1. `docs/language/03-types-and-memory.md` の 765 行を次の内容に直し、`node scripts/gen-docs.mjs` で `docs/language.md` を作り直します。
   - `None` になるのは、書式の文法に合わない文字列、先頭が `0` の幅、`.05` のような先頭が `0` の精度、4096 を超える値、使えない埋め文字（`{`・`}`・`"`・`\`・CR・LF、サロゲートペアの片割れ）。
   - 種別と精度の組み合わせ（`.2x` や、精度のない `e`）は検査しない。
   - 空文字列はデフォルトの `Spec` を返す。
2. 制御文字を `None` にする案は採りません。`$"{x:spec}"` の字句はタブの埋め文字を受理し、その書式を `Format` のインスタンスに渡します。`std/Format.tz:45` は「The text a `Format` instance receives is always valid.」と約束しています。
3. `tests/fixtures/string_interpolation/Main.tz` の `format_parse` の `specs` と、`tests/features.mjs` の `formatParseSpecs` に、`"\t<2"` を足します。今の一覧に、CR と LF 以外の制御文字はありません。

## 受け入れ条件

- [ ] `docs/language/03-types-and-memory.md` の `Format.parse` の行に「制御文字」がなく、CR・LF と `\` を拒否することと、種別と精度の組み合わせを検査しないことが書いてある。
- [ ] `node scripts/gen-docs.mjs --check` が通る。
- [ ] `node tests/features.mjs target/debug/tsuzuri string_interpolation` が、タブの埋め文字を含めて通る。

## 対象外

- `Format.parse` と字句解析器の動作の変更。
