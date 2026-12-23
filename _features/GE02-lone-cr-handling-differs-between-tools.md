# GE02: LF が続かない CR を構文解析器は改行として読むが、`src/lexer.rs` の `//` コメントと `src/lsp.rs` の位置計算は改行として読まないため、コメントの後のコードが実行されずに終了コード 0 になり、末尾が CR のドキュメントの整形は同じ編集を返し続ける

| 項目 | 内容 |
| --- | --- |
| ID | GE02 |
| 分類 | 仕様の未定義と実装の不一致（字句解析器・言語サーバー。単独の CR の扱い） |
| 優先度 | P3（文書が対応すると書く改行コードは LF と CRLF だけで、実行した LF と CRLF のプログラムは文書どおりに動く） |
| 規模 | S（案 A の場合。案 B は M） |
| 依存 | – |
| 関連 | [G07](_completed/G07-lsp.md)（`PositionMapper` を設計したチケット）, [E28](_completed/E28-tzlib-portable-package-archive.md)（単独の CR を `E2007` で拒否する `.tzlib` のチケット）, [GE06](GE06-diagnostic-caret-column-shift.md)（案 A で変える `write_quote` を、キャレットの位置のために変えるチケット）, [PR81](../_perfs/PR81-fmt-quadratic-in-line-length.md)（`src/formatter.rs` の行の先頭の探し方を変えるチケット。行の区切りが `\r` と `\n` であることは変えない） |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 要承認: 単独の CR の扱いを文書が定めていないため、案を選ぶ必要がある。案 A（推奨）: 単独の CR を含むソースを `E0001` で拒否する（今は受理されるファイルがエラーになり、受理を固定する既存のテスト 2 件を変える）。案 B: 単独の CR を改行として、字句解析・行番号・言語サーバーで同じに扱う。案 C: 字句解析の動作を変えず、未対応であることを文書に書く |
| 影響 | 単独の CR を含むソースファイル（行末が CR だけのファイル、`\r\r\n` を含むファイル、CRLF の LF だけが失われたファイルなど）と、それを開いた言語サーバーのクライアント |
| 主な影響ファイル | 案 A: `src/lexer.rs`（`tokenize`）, `src/lsp.rs`（`PositionMapper`）, `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`, `crates/tsuzuri-diagnostics/src/diagnostic.rs`（`write_quote`）, `tests/modules.rs`, `tests/lsp.rs`, `docs/language/01-overview-and-declarations.md`, `docs/stability.md` |
| 再現 | 「現状」を参照 |

## 現状

このチケットでは、直後に LF（`\n`）が続かない CR（`\r`）を「単独の CR」と呼びます。単独の CR の意味は文書にないので、以下の 2 つの差異は仕様違反として確定したものではなく、扱いを決める必要がある動作です。

結果は `target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`、macOS arm64）で確認しました。Linux、Windows、WebAssembly では実行していません。単独の CR は Markdown に書けないので、プログラムは `printf` で作ります。`Debug.print` は標準エラー出力に書きます。

### 差異 1: `//` コメントが単独の CR で終わらず、次の LF までのコードが実行されない（`src/lexer.rs:522-529`）

`Lexer::token` の `//` の分岐は `\n` だけで止まります（`:524`）。`///` の分岐は `\r` でも止まります（`:513`）。整形が使う `lex_with_trivia` の `//` の分岐（`:282-291`）と、`#!` 行の長さを求める `shebang_length`（`:223-233`）も `\n` だけを探します。一方、構文解析器は単独の CR を改行として読みます（後の表を参照）。そのため、行末が単独の CR のファイルは 1 行ずつ解析されますが、`//` があると、そこから次の LF までがコメントになります。

```text
printf 'let a = 1 // c\rDebug.print a\nDebug.print 7\n' > Main.tz
tsuzuri run Main.tz -O0
```

観測した結果は、標準エラー出力が次のとおりで（`<CR>` は CR のバイト）、終了コードは 0 です。`Debug.print a` は実行されません。

```text
./Main.tz:1:5: warning[W1001]: unused local 'a'; prefix it with '_' to silence this warning
  1 | let a = 1 // c<CR>Debug.print a
    |     ^
  fix (certain): Prefix 'a' with '_'
7
```

期待する結果は、案 A では `1:15` の `E0001` と終了コード 1、案 B では `1` と `7` の出力です。

次の表は、`printf` の引数を変えて `-O0` と `-O3` で実行した結果です。2 つの最適化水準の結果は同じで、終了コードはどれも 0 でした。

| `printf` の引数 | `Debug.print` の出力 | 実行されなかった文 |
| --- | --- | --- |
| `'let a = 1\rDebug.print a // c\rDebug.print 2\rDebug.print 3\n'` | `1` | `Debug.print 2`、`Debug.print 3` |
| `'#!/usr/bin/env tsuzuri\rlet a = 1\rDebug.print a\nDebug.print 7\n'` | `7` | `let a = 1`、`Debug.print a` |
| `'let a = 1\rDebug.print a\rDebug.print 7\r'`（コメントなし） | `1`、`7` | なし |
| `'/// doc\rdef f :: i32 -> i32 = \\x -> x\rDebug.print (f 3)\r'` | `3` | なし |
| `'let a = 1 /* c */\rDebug.print a\nDebug.print 7\n'` | `1`、`7` | なし |
| `'let a = 1 // c\r\r\nDebug.print a\r\r\nDebug.print 7\r\r\n'` | `1`、`7` | なし |
| `'// progress 10%%\r20%%\nDebug.print 5\n'`（コメントの本文に CR） | `5` | なし |
| `'/* a\rb */ Debug.print 1\n'` | `1` | なし |
| `'Debug.print 1\r\nDebug.print 2\r'`（末尾の LF がない CRLF） | `1`、`2` | なし |
| `'let a = 1 // c\nDebug.print a\nDebug.print 7\n'`（LF） | `1`、`7` | なし |
| `'let a = 1 // c\r\nDebug.print a\r\nDebug.print 7\r\n'`（CRLF） | `1`、`7` | なし |

- `tsuzuri repl` に `let a = 1 // c\rlet b = 2` を 1 行で入力した場合も `b` は定義されず、次の `b` は `E1002` になります。
- `tsuzuri fmt` は、最初のプログラムを 1 バイトも変えずに終了コード 0 で終わります。コメントのない 3 行目の形は、LF のファイルに書き換えます。

### 差異 2: 言語サーバーが位置の直前の CR を文字数から除く（`src/lsp.rs:138-149`）

`PositionMapper::position` は、行頭から位置までの文字列から `trim_end_matches('\r')` で末尾の CR を除いて文字数を数えます（`:143`）。CRLF の CR を除くための処理ですが、単独の CR も除きます。その結果、単独の CR の直後の位置は、その CR の位置と同じになります。`offset`（`:151-171`）も行末の `\r` と `\n` を連続する限り除きます（`:156`）。

再現には、次の `repro.mjs` を空のディレクトリに置き、`node repro.mjs <tsuzuri のパス>` を実行します。

```js
import { spawn } from "node:child_process";
const uri = (name) => new URL(name, import.meta.url).href;
const server = spawn(process.argv[2], ["lsp"], { stdio: ["pipe", "pipe", "inherit"] });
const send = (message) => {
  const body = JSON.stringify({ jsonrpc: "2.0", ...message });
  server.stdin.write(`Content-Length: ${Buffer.byteLength(body)}\r\n\r\n${body}`);
};
const open = (name, text) => send({ method: "textDocument/didOpen",
  params: { textDocument: { uri: uri(name), languageId: "tsuzuri", version: 1, text } } });
const format = (id, name) => send({ id, method: "textDocument/formatting",
  params: { textDocument: { uri: uri(name) }, options: { tabSize: 4, insertSpaces: true } } });
let output = "";
server.stdout.on("data", (chunk) => { output += chunk; });
send({ id: 1, method: "initialize", params: { processId: null, rootUri: uri("."), capabilities: {} } });
send({ method: "initialized", params: {} });
open("Main.tz", "let a = 1\rtrue + a\n");
open("First.tz", "let   a = 1\nDebug.print a\r");
open("Second.tz", "let a = 1\nDebug.print a\n\r");
format(2, "First.tz");
format(3, "Second.tz");
setTimeout(() => {
  server.kill();
  for (const body of output.split(/Content-Length: \d+\r\n\r\n/)) {
    for (const found of body.matchAll(/"code":"E1005".*?"range":\{.*?\}\}/g)) console.log(found[0]);
    if (/"id":[23],/.test(body)) console.log(body);
  }
}, 5000);
```

| ドキュメント | 言語サーバーの結果 | 比較 |
| --- | --- | --- |
| `Main.tz` | `E1005` の範囲が 0 行の 9 文字目（CR の位置）から 18 文字目まで | 同じ内容への `tsuzuri check Main.tz --json` の `span` は `"start":10,"end":18`（`true` の先頭から） |
| `First.tz` | 整形の編集の範囲が `{"line":0,"character":0}` から `{"line":1,"character":13}` まで。末尾の CR が範囲に入らず、適用後の内容は `Second.tz` と同じになる | `tsuzuri fmt` は `let a = 1\nDebug.print a\n` を書く |
| `Second.tz` | 範囲の終わりが `{"line":2,"character":0}` の編集が返る。適用しても内容は変わらず、次のリクエストにも同じ編集が返る | 整形済みなら `[]` が返る |

LF だけ、CRLF だけ、末尾の改行なしのドキュメントでは、1 回目の編集を適用した内容が `tsuzuri fmt` の出力と一致し、2 回目は `[]` が返りました。LF と CRLF では診断の範囲も正しい位置でした。

`format_document`（`:3610-3631`）は、編集の範囲を `mapper.range(text, Span::new(0, text.len()))` で作ります（`:3626`）。差異 1 と差異 2 は別の関数の処理から生じます。

### 処理ごとの扱いと、文書が定めていること

| 処理 | 単独の CR の扱い | 箇所 |
| --- | --- | --- |
| 構文解析器の改行の判定、行の字下げ | 改行 | `src/parser.rs:5038`・`:5443`・`:5527`・`:6045`・`:8942`、`src/parse_control.rs:397`・`:1187` |
| `///`、`namespace`・`using` の行頭の判定 | 行の終わり | `src/lexer.rs:513`、`:92`・`:379` |
| 文字列・文字リテラル・補間の穴 | LF と同じく、本文に書くと `E0001` | `src/lexer.rs:1226`、`:711`、`:486` |
| `//`、`#!` 行 | 行の終わりではない | `src/lexer.rs:524`・`:284`、`:227` |
| 診断・報告の行番号 | 数えない（LF だけを数える） | `crates/tsuzuri-diagnostics/src/diagnostic.rs:790-799`、`src/overflow.rs:115`、`src/fix.rs:237`、`src/coverage.rs:290` |
| 言語サーバーの位置 | 行には数えず、直後の位置の文字数から除く | `src/lsp.rs:131`、`:143` |
| VS Code 拡張が CLI の診断のバイト位置から求める位置（`sourcePosition`） | 行の終わり | `vsc/src/core.ts:880-889` |
| `build --emit tzlib` | `E2007`（`tzlib_invalid`）で拒否する | `src/tzlib.rs:282` |

- `docs/language.md:155` は「改行コードは LF または CRLF に対応します。」と書きます。単独の CR を拒否するか、空白か、改行かは書いていません。
- `docs/language.md:171` と `spec/rules/LEX.md` の LEX-004（"A line comment `//` MUST run to the end of the line."）は、何が行末かを書いていません。行末を LF と CRLF とするなら、`//` の今の動作は LEX-004 に合っています。
- `docs/language.md:391` は `.tzlib` について「`\n` が続かない `\r` を含むファイルは `E2007`（`tzlib_invalid`）です。」と書きます。`check`、`run`、`fmt`、`lsp` については書いていません。
- `_features/_completed/G07-lsp.md:305` は、`PositionMapper` について CRLF を 1 行区切りとして扱うことだけを書きます。
- 単独の CR を改行とするコンパイラの動作は、テストが 2 か所で固定しています。`src/lexer.rs:1748` の `"x\rusing a::b"` と、`tests/modules.rs:1026-1034`（"A bare CR also ends a header line."）です。どちらもコミット `762eca66` のレビュー対応で入りました。VS Code 拡張の `sourcePosition` は、`vsc/src/test/core.test.ts:618-620` が固定しています。

### 形式モデルでの反例

Lean 4 の反例は次の 2 つです。`implSkip` は `//`、`docSkip` は `///` の実装で、`specSkip` は `\r` でも行が終わるとした場合の読み方です。

```text
theorem cex_lone_cr :
    implSkip " c\rDebug.print a\nDebug.print 7\n".toList = "\nDebug.print 7\n".toList
    ∧ specSkip " c\rDebug.print a\nDebug.print 7\n".toList = "\rDebug.print a\nDebug.print 7\n".toList
    ∧ docSkip " c\rDebug.print a\nDebug.print 7\n".toList = "\rDebug.print a\nDebug.print 7\n".toList
theorem lsp_roundtrip_cex_lone_cr :
    (let p := implPosition .utf16 ['a', '\r', 'b'] 2; implOffset .utf16 ['a', '\r', 'b'] p.1 p.2)
      = some 1
```

F* の反例は次の 2 つです。

```text
let cex_lone_cr ()
  : Lemma (spec_comment_length [32; 99; 13; 88; 10] = 2
           /\ impl_comment_length [32; 99; 13; 88; 10] = 4
           /\ doc_comment_length [32; 99; 13; 88; 10] = 2)
let cex_trailing_cr () : Lemma (impl_pos unit16 [98; 13] 2 == 1 /\ off_of unit16 [98; 13] 1 == Some 1)
```

`\r` を含まないソースで `//` が最初の改行で終わることは帰納法で、LF と CRLF だけのテキスト（5 文字まで、CRLF の途中の位置を除く）で `offset` が `position` の逆になることは網羅計算で証明しました。`specSkip` の行末の定義は構文解析器に合わせたもので、文書がその動作を求めることの証明ではありません。

## 進め方

1. **単独の CR の扱いを決めます（承認が必要）**

   | 案 | 内容 | 利点と欠点 |
   | --- | --- | --- |
   | A（推奨） | 単独の CR を含むソースを、コメントの中も含めて `E0001` で拒否する | `.tzlib` の規則と同じになり、字句解析器の 1 か所の検査で、構文解析、整形、REPL、言語サーバーの扱いがそろう。今は受理されている、行末が単独の CR のファイルと `\r\r\n` を含むファイルが `E0001` になる |
   | B | 単独の CR を改行として扱う | 今受理されるファイルの多くがそのまま動く。行を数える処理を手順 7 の一覧のとおりにすべて直す必要があり、コメントの本文に CR を含むソースは意味が変わる |
   | C | 字句解析の動作を変えず、未対応であることを `docs/language/01-overview-and-declarations.md` に書く | コードが実行されないまま終了コード 0 になる動作が残る |

   手順 2 はどの案でも行います。手順 3〜6 は案 A、手順 7 は案 B の内容です。

2. **`PositionMapper` の `position` と `offset` を互いに逆の関数にします（`src/lsp.rs:138-171`）**
   - `position` は、位置の直後のバイトが `\n` のときだけ、直前の CR を 1 つ除きます。

     ```rust
     let mut prefix = text.get(self.starts[line]..offset)?;
     if text.as_bytes().get(offset) == Some(&b'\n') {
         prefix = prefix.strip_suffix('\r').unwrap_or(prefix);
     }
     ```

   - `offset` は、行末の `\n` と、その直前の CR 1 つだけを除きます。

     ```rust
     let text = text.get(start..end)?;
     let text = match text.strip_suffix('\n') {
         Some(line) => line.strip_suffix('\r').unwrap_or(line),
         None => text,
     };
     ```

   - この 2 つを単体の Rust プログラムに写し、`a`・`日`・`😀`・`\n`・`\r` からなる 6 文字までの 19,531 個のテキストで確かめました。CRLF の途中を除く文字境界の位置は、UTF-8 と UTF-16 の両方で元に戻ります。LF と CRLF だけのテキストの結果は、今の実装と同じです。
   - 案 A でも必要です。直さないと、手順 3 の `E0001` の範囲（CR の 1 バイト）の始まりと終わりが同じ位置になります。

3. **案 A: 字句解析器で単独の CR を拒否します（`src/lexer.rs` の `tokenize`、`:319`）**
   - `Lexer::tokens` の結果に診断を 1 件足し、診断を `span.start` の順に並べます。範囲は最初の単独の CR の 1 バイトです。行末が単独の CR のファイルで診断が行の数だけ出ないように、2 個目以降は報告しません。

     ```rust
     /// The first `\r` that no `\n` follows.
     fn lone_carriage_return(source: &str) -> Option<usize> {
         source
             .match_indices('\r')
             .map(|(at, _)| at)
             .find(|at| source.as_bytes().get(at + 1) != Some(&b'\n'))
     }
     ```

   - kind `lone_carriage_return`（`E0001`）を、`crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs` の末尾に、最初に出す版の `since` のグループとして足します。メッセージは `a carriage return must be followed by a line feed; save the file with LF or CRLF line endings` とします。
   - 文字列の中の単独の CR（`"a<CR>b"`）は、今も `raw_newline_in_string` の `E0001` です。並べ替えにより、この診断が 1 件目のままになります。
   - `lex` と `lex_all` はどちらも `tokenize` を通るので、`lex_with_trivia` を使う整形も `E0001` になり、言語サーバーの整形は `null` を返します。`shebang_length`、`//` の分岐、`lex_header`、構文解析器の判定は変えません。
   - 構文解析キャッシュのキーはコンパイラの識別情報を含むので（`src/frontend_cache.rs:111-114`）、`FRONTEND_FORMAT` は上げません。
4. **案 A: 引用行の単独の CR を空白 1 文字にして表示します（`crates/tsuzuri-diagnostics/src/diagnostic.rs:767-776` の `write_quote`）**
   - この `E0001` の引用行は単独の CR を含みます。CR をそのまま端末に書くと、カーソルが行頭に戻って引用が上書きされます。`snippet` を作るときに `\r` を `' '` に置き換えます。文字数は変わらないので、キャレットの桁は変わりません。
   - [GE06](GE06-diagnostic-caret-column-shift.md) も `write_quote` を変えます。どちらを先に直しても、もう一方の変更の内容は変わりません。
5. **案 A: テストを直し、足します**
   - `src/lexer.rs` の単体テスト: `:1748` の入力を `"x\r\nusing a::b"` に変えます。`"let a = 1 // c\rb\n"`（14..15）、`"#!x\rlet a = 1\n"`（3..4）、`"/* a\rb */"`（4..5）、`"a\r"`（1..2）、`"a\r\r\nb"`（1..2）が `lone_carriage_return` を 1 件出すことと、「変えてはいけない動作」の表の内容が診断を出さないことを確かめます。
   - `tests/modules.rs:1026-1034`（`suite_frontend`）: 改行を `\r\n` に変えて受理を確かめ、単独の CR のままの版が `E0001` になることも確かめます。
   - `tests/formatter.rs`（`suite_frontend`）: 単独の CR を `//` の後、`/* */` の中、行末に持つソースの整形が `E0001` になることを確かめます。
   - `src/lsp.rs` の単体テスト: `positions_preserve_utf8_utf16_crlf_and_eof`（`:4914`）の隣に、`"a\rb"`、`"a\r\rb"`、`"b\r"`、`"a\r\nb\r"`、`"a\r\r\nb"` で `offset(position(o)) == o` を両方のエンコーディングで確かめるテストを足します。CRLF の途中の位置は除きます。
   - `tests/lsp.rs`（`suite_tooling`）: 差異 2 の `Main.tz` の診断が `E0001` 1 件で範囲が 9 文字目から 10 文字目まで、`First.tz` の整形の結果が `null` であることを確かめます。
   - `tests/diagnostic_v2.rs`（`suite_frontend`）: 差異 1 のプログラムのテキスト形式の診断に `\r` が含まれないことを確かめます。
6. **案 A: 文書を更新します**
   - `docs/language/01-overview-and-declarations.md:155` に、`\n` が続かない `\r` を含むソースはコメントの中でも `E0001`（`lone_carriage_return`）になることを足します。
   - `docs/stability.md` の「既知の例外」に、単独の CR を含むソースが `E0001` になることと、LF か CRLF で保存し直す方法を足します。
   - `src/explain/codes/E0001.md` の "What it covers" と "Fixes" に単独の CR を足します。
   - `node scripts/gen-docs.mjs` を実行します（`docs/language/07-diagnostics.md` の kind の一覧と `docs/language.md`）。
   - `tsuzuri-docs` の `docs/syntax/lexical-structure.md`（ソースエンコーディングの節）と `docs/compiler/diagnostics.md` の kind の一覧を合わせます。
7. **案 B を選んだ場合は、手順 3〜6 の代わりに次を直します**
   - コメントと `#!` 行: `src/lexer.rs:524`、`:282-291`、`:223-233` を、`\r` か `\n` の早い方で終わるようにします。
   - 行の数え方: `diagnostic.rs` の `location`（`:790-799`）と `write_quote` の `source.lines()`（`:769`）、`src/overflow.rs:115`、`src/fix.rs:237`、`src/coverage.rs:290`、`src/kg/model.rs:75`、`src/kg/build.rs:275`、`src/lsp.rs:131`・`:2110`・`:3326` で、単独の CR も行の終わりに数えます。`\r\n` は 1 つと数えます。
   - `docs/language/01-overview-and-declarations.md:155` と `:171`、LEX-004 の説明に、単独の CR も行末であることを書きます。`.tzlib` が `E2007` のままか、LF に直して格納するかも決めます。
   - `\r\r\n` を含むファイルは、行番号が今の値から変わります。`// progress 10%<CR>20%` のようなコメントは、CR の後がコードとして解析されます。
8. **T2 の検証を実行します**（`AGENTS.md` の Verification）。

### 変えてはいけない動作

次の内容は、どの案でも今と同じ結果にします。今のコンパイラで `-O0` と `-O3` で実行し、終了コードはどれも 0 でした。

| `printf` の引数 | 確かめる形 | `Debug.print` の出力 |
| --- | --- | --- |
| `'/// one\r\ndef one :: i64 = 1\n// c\r\nlet s = "a\\rb"\r\n/* x\r\ny */\nDebug.print s.length\r\nDebug.print (one())\n'` | LF と CRLF の混在、`///`・`//`・`/* */` の後か中の CRLF、文字列のエスケープ `\r` | `3`、`1` |
| `'\xef\xbb\xbflet a = 1\r\nDebug.print a\r\n'` | BOM と CRLF | `1` |
| `'#!/usr/bin/env tsuzuri script\r\nDebug.print 4\r\n'` | `#!` 行と CRLF | `4` |

`std/` の 89 個の `.tz` ファイルに単独の CR はありません。リポジトリの `.tz`・`.tt`・`.tc` ファイルにもありません（`target/` と `node_modules/` を除く）。

## 受け入れ条件

共通:

- [ ] `src/lsp.rs` の単体テストで、手順 5 の 5 つのテキストの `offset(position(o))` が、CRLF の途中を除くどの文字境界でも `o` に戻る（UTF-8 と UTF-16）。
- [ ] 「変えてはいけない動作」の 3 つのプログラムの標準出力・標準エラー出力・終了コードが、`-O0` と `-O3` で変わらない。
- [ ] LF だけと CRLF だけのドキュメントで、診断の範囲と整形の編集が変わらない（`cargo nextest run --locked --test suite_tooling lsp::`）。

案 A の場合:

- [ ] 差異 1 の最初のプログラムの `tsuzuri run Main.tz -O0` が `1:15` の `E0001` を出し、終了コード 1 で終わる。`--json` の `kind` は `lone_carriage_return` で、`span` は `"start":14,"end":15` になる。
- [ ] 差異 1 の表のうち LF と CRLF の 2 行を除く 9 行のプログラムが、`E0001` を 1 件だけ出す。`tsuzuri fmt` も `E0001` で終わり、ファイルを変えない。
- [ ] `repro.mjs` の `Main.tz` の診断が `E0001` 1 件になり（スクリプトの `E1005` を `E0001` に変えて確かめる）、`First.tz` と `Second.tz` の整形の結果が `null` になる。
- [ ] 差異 1 の最初のプログラムのテキスト形式の診断に、CR のバイトが含まれない。
- [ ] `cargo nextest run --locked --lib lexer::tests`、`cargo nextest run --locked --lib lsp::tests`、`cargo nextest run --locked --test suite_frontend modules::`、`cargo nextest run --locked --test suite_frontend formatter::`、`cargo nextest run --locked --test suite_frontend diagnostic` が通る。
- [ ] `docs/language/01-overview-and-declarations.md` と `docs/stability.md` に案 A の動作が書かれ、`node scripts/gen-docs.mjs --check` と `node scripts/check-pr-ready.mjs` が通る。

案 B の場合:

- [ ] 差異 1 の最初のプログラムが `1` と `7` を、表の 1 行目が `1`・`2`・`3` を、2 行目が `1`・`7` を出力する（`-O0` と `-O3`）。
- [ ] `"let a = 1\rtrue + a\n"` の `E1005` の位置が、`check --json` で 2 行 1 列、言語サーバーで `{"line":1,"character":0}` になる。
- [ ] `First.tz` の整形の編集を適用すると `tsuzuri fmt` の出力と一致し、次のリクエストに `[]` が返る。

案 C の場合:

- [ ] `repro.mjs` の `Main.tz` の `E1005` の範囲が `{"line":0,"character":10}` から始まる。
- [ ] `docs/language/01-overview-and-declarations.md` に、単独の CR は対応する改行コードではなく、`//` の後のコードが実行されない場合があることが書かれている。
- [ ] `First.tz` の整形の編集を適用すると `tsuzuri fmt` の出力と一致し、次のリクエストに `[]` が返る。

## 対象外

- キャレットの位置が 10 行目以降とタブの後でずれる件は [GE06](GE06-diagnostic-caret-column-shift.md) で扱います。
- `tsuzuri fmt` のほかの不具合（空白の誤りと、コンパイラが受理するプログラムの拒否）は [GD93](GD93-formatter-keyword-member-names-and-and-bang.md)・[GC38](GC38-fmt-refuses-accepted-layouts.md)・[GC51](GC51-fmt-prefix-operator-in-parentheses.md) で扱います。
- `Iter.lines_bytes` などが最後の行の `\r` を捨てる不具合は [GC49](GC49-iter-lines-keep-final-carriage-return.md) で扱います。実行時のデータの行の分割で、ソースの読み方とは別の処理です。
- VS Code 拡張の `sourcePosition` は変えません。案 A では、`E0001` の位置（最初の単独の CR）までに単独の CR がないので、言語サーバーと同じ位置になります。
- `IO.gets` などが実行時の入力から読む CR と、`TensorCodec` が読むテキストの CR の扱いは変えません。
- `Tsuzuri.toml` の改行の扱いと、`.tzlib` の `E2007` は、案 A では変えません。
- U+2028・U+2029・U+0085 を行の終わりとして扱うかどうかは調べていません。
