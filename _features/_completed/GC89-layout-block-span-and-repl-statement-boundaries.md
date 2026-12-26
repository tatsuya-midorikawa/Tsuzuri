# GC89: `;` で終わるインデントのブロックの範囲が次の文の先頭まで含むので、REPL の `:load` が正しいファイルを壊して読み、`check` のエラーが次の正しい宣言を指す

| 項目 | 内容 |
| --- | --- |
| ID | GC89 |
| 分類 | 不具合（A: 構文木の範囲の誤りによる、正しい入力の拒否と診断の位置の誤り。B: REPL の文の区切りの誤り） |
| 優先度 | P2（A は、C や Rust のように最後の文に `;` を付けるだけで起きる。値の誤りはなく、診断が別の宣言を指すか、`:load` が失敗する。B だけなら P3） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 関連 | G13・G22 |
| 親 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 状態 | done |
| 起票 | 2026-12-23（REPL が文を切り出す規則を網羅的に調べて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1・2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（文書のとおりの位置と受理にする修正で、言語の意味は変えない） |
| 影響 | A: `tsuzuri check`・`run`・`build` とエディターの `E1003` の位置、`tsuzuri repl` の `:load` と複数行の入力。B: `tsuzuri repl`。生成コードには影響しない |
| 主な影響ファイル | `src/parse_control.rs`（`layout_block`）, `src/repl.rs`（`skip_separators`、`statements`、単体テスト）, `tests/repl.mjs`, `tests/diagnostic_v2.rs` |
| 再現 | 「現状」を参照 |

## 現状

行番号は HEAD `53d32133` のものです。

### A. `;` で終わるブロックの範囲が、次の文の最初の字句まで伸びる

- 再現プログラム 1（`Main.tz`）: 誤りは 2 行目の `;` だけです。

```text
def first :: i64 -> i64 = \x ->
    x + 1;

def second :: i64 -> i64 = \x -> x * 2
```

```text
$ tsuzuri check Main.tz
./Main.tz:4:1: error[E1003]: expected i64, found unit
  4 | def second :: i64 -> i64 = \x -> x * 2
    | ^
  note: the result type of 'first' is declared here
    --> ./Main.tz:1:21
  1 | def first :: i64 -> i64 = \x ->
    |                     ^
```

- 再現プログラム 2（`Total.tz`）: `Main.tz` として `tsuzuri run` で実行すると、正しく 106 を出力します。

```text
let mut total = 0
for i in 1 ..= 3 do
    total += i;
let offset = 100
total + offset
```

```text
> :load Total.tz
it: i32 = 106
> :list
let mut total = 0
for i in 1 ..= 3 do
    total += i;
let
offset = 100
> let offset = 200
input:1:1: error[E0002]: expected an identifier
```

最後の 2 行を `total + 100` の 1 行にすると、`:load` は `Total.tz:4:1: error[E1003]: expected an integer, found unit` で拒否します。

- 期待する結果と根拠: 再現 1 の診断は 2 行目を指し、再現 2 はファイルと同じ 4 つの文がセッションに入って、`let offset = 200` で置き換わるはずです。
  - `docs/language/07-diagnostics.md` の「診断」: 「すべての診断メッセージは一意で安定したエラーコードと正確なソース位置情報を備えており」
  - `docs/architecture/02-build-cache-and-platform.md` の「REPL」: 「同じ文字列を `Main.tz` に置いた `tsuzuri run` と同じ検査・IR になります」
- 原因: `src/parse_control.rs` の `layout_block`（440 行）は、結果の式がないブロックに `()` を補います（542 行）。その範囲に `self.current().span`、つまりブロックの次の字句を使うので、ブロックの範囲（550 行）が次の字句の終わりまで伸びます。
  REPL の `statements`（`src/repl.rs` の 756〜770 行）は、文のテキストをこの範囲の終わりで切るので、次の文の `let` や `total` が前の文に入ります。
- 同じ原因のほかの形: 最後の文が `;` で終わるか、`let` で終わるインデントのブロックのすべてです。`for`・`while`・`if`・`match` のアーム・ラムダの本体で同じです。`if n > 0 then` のブロックが `n - 1;` で終わると、診断は `else` を指します。波括弧のブロックは、自分の `}` を指すので正しく動きます。

### B. 文と `;` の間にコメントがあると、REPL が `;` を次の式に含める

```text
> let width = 3 /* cm */; width * 2
input:1:23: error[E0002]: expected an expression
  1 | let width = 3 /* cm */; width * 2
    |                       ^
```

- 期待する結果: ファイルに書いて `tsuzuri run` で実行したときと同じ 6 です。根拠は、A の 2 つ目の文です。後ろが別の `let` のときは受理されますが、`:list` に `/* cm */; let …` という行が残ります。行コメントの次の行に `;` を書いたファイルの `:load` も同じです。
- 原因: `skip_separators`（`src/repl.rs` の 448 行）は、前の文の後ろの空白と `;` を文字で読み飛ばし、コメントで止まります。

### 見つけ方

文の形、区切り、末尾、字下げを組み合わせた 42,789 個の入力で、REPL が作るプログラムを読み直し、元と同じ文に戻るかを調べました。構文として正しい 38,077 個のうち 4,268 個が戻らず、原因は A（2,816 個）と B（1,452 個）だけでした。モデルは原因に関わらないので、付録はありません。

## 進め方

1. A: `layout_block` が補う `()` の範囲を、最後に読んだ字句の終わりの空の範囲にします（`Span::new(self.previous_end, self.previous_end)`。`previous_end` は、`Parser` が字句を読むたびに更新する位置です）。`src/parser.rs` の `block`（4931 行）は、波括弧の `}` が自分のブロックに含まれるので変えません。
   - `self.tokens[self.position - 1]` から求めてはいけません。`layout_block` はトップレベルのコードも読む（`src/parser.rs` の `entry`、5448 行）ので、`)` や `else` で始まる入力では `position` が 0 で、引き算がオーバーフローしてコンパイラーがパニックします。
   - 空の範囲にするのは、`statements` が、入力に最後の式がないことを `result.span.start == result.span.end`（806 行）で見分けるためです。エディターの索引も、空の範囲の式を項目にしません（`src/semantic.rs` の 1880 行）。
   - 字句を 1 つも読まないブロックは、呼び出し元が今と同じ `E0002`（`expected a body expression`）にします。
2. B: `skip_separators` に字句の列を渡し、前の文の後ろの字句が `;` である間、その終わりまで進めてから、空白と `;` を今と同じく読み飛ばします。`;` の後ろのコメントは、今と同じく次の文のテキストに残します。
3. 回帰テスト: `src/repl.rs` の単体テストに、`for`・`if`・ラムダのブロックの後に `let` と式が続く入力と、B の入力の、文のテキストを足します。`tests/repl.mjs` に `Total.tz` の `:load` と置き換えを、`tests/diagnostic_v2.rs` に再現 1 の位置を足します。
4. `tsuzuri fmt` は、`if` のブロックの範囲の終わりから、対応する `else` を探します（`src/formatter.rs` の 664 行と 1194 行）。手順 1 の修正の前後で、`;` で終わる `if`・`elif`・`else` と `while` のブロックを入れ子にしたファイルの `fmt` の結果は同じでした。`tests/formatter.rs` に、`;` で終わる `if` のブロックの後の `else` の字下げを確かめるテストを足します。

## 受け入れ条件

- [x] 再現 1 の `E1003` が、`x + 1;` の行（2:11）を指す。`--json` の `span` も同じ位置になる。関数の本体が `let y = x + 1` で終わる形でも、その行を指す。`if n > 0 then` のブロックが `n - 1;` で終わる形では、`else` ではなく `n - 1;` の行を指す。
- [x] `)` だけ、`else 1` だけのファイルの `tsuzuri check` が、今と同じ 1:1 の `E0002` になる（コンパイラーがパニックしない）。
- [x] `Total.tz` を `:load` すると `it: i32 = 106`、`:list` の最後の行が `let offset = 100` になる。続く `let offset = 200` が受理され、`total + offset` が 206 になる。
- [x] 最後を `total + 100` にしたファイルの `:load` が `it: i32 = 106` になる。
- [x] `let width = 3 /* cm */; width * 2` が `it: i32 = 6` になり、`:list` が `let width = 3` だけになる。`let width = 3`、`// cm`、`; width * 2` の 3 行のファイルの `:load` も同じ結果になる。
- [x] `let offset = 100` の前の行に `// note` を書いたファイルの `:load` の後、`:list` にコメントが今と同じく残る。
- [ ] `cargo test --locked --lib repl::`、`node tests/repl.mjs target/debug/tsuzuri`、`cargo nextest run --locked --workspace` が通る。

## 対象外

- 文書コメント、属性の行、`fn` を別の行に書くシグネチャを、1 行ずつ入力すると 1 行目で拒否されること。1 行目が入力の末尾で終わる誤りのときだけ続きを読む、という設計（G13 の D7）のとおりなので変えない。
- `;` を付けたために値がなくなった関数に、`;` を取る修正を提案すること。

## 実装と検証（2026-12-26）

- A: `src/parse_control.rs` の `layout_block` で補う `ExprKind::Unit` の範囲を、最後の字句の終わりの空の範囲（`Span { start: self.previous_end, end: self.previous_end, source: start.source }`）に変更した。
- B: `src/repl.rs` の `skip_separators` にトークン列を渡し、前の文の後ろ（コメントを挟む場合を含む）の `;` トークンをスキップするようにした。
- 回帰テスト: `src/repl.rs`（`gc89_statement_boundaries_with_layout_semicolons_and_comments`）、`tests/repl.mjs`（`GC89-A`, `GC89-A-expr`, `GC89-B`, `GC89-note`）、`tests/diagnostic_v2.rs`（`gc89_layout_block_unit_span_stays_inside_block`）、`tests/formatter.rs`（`gc89_formats_else_after_semicolon_terminated_if_block`）。
- 検証結果:
  - `cargo fmt --all -- --check` 通過
  - `cargo clippy --locked --workspace --all-targets -- -D warnings` 通過
  - `--lib repl::`: 21 passed
  - `suite_frontend` (`diagnostic_v2::`, `formatter::`): 94 passed（93 + `gc89_formats_else_after_semicolon_terminated_if_block` 修正後 1）
  - `node tests/repl.mjs target/debug/tsuzuri`: 通過
  - 全ワークスペース nextest はバッチトレイン統合時に実行予定。
- 変更ファイル: `src/parse_control.rs`, `src/repl.rs`, `tests/repl.mjs`, `tests/diagnostic_v2.rs`, `tests/formatter.rs`, `_features/_completed/GC89-layout-block-span-and-repl-statement-boundaries.md`。
