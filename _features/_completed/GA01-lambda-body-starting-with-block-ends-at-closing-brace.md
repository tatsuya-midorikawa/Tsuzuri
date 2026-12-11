# GA01: ラムダ式の本体がブロック `{ … }` で始まると、本体が `}` で終わり、続く演算子が本体に入らない

| 項目 | 内容 |
| --- | --- |
| ID | GA01 |
| 優先度 | P2（`\s -> { s } \|> f $` と `\s -> { n } + 2` が、原因と離れた位置の構文エラーになる。A59 が文書に書いた「段の終わりに破棄する書き方」`{ s } \|> f $` を、ラムダ式の本体の先頭に書くと当たる） |
| 規模 | S（構文解析の、ラムダ式の本体の 1 経路。意図した文法かどうかの確認を含む） |
| 依存 | – |
| 後続 | – |
| 関連 | [A59](A59-pipe-topic-borrows-immutable-place.md)（検査のプログラムを書く際に発見） |
| 状態 | done |
| 起票 | 2026-12-10（バッチトレイン 13 の A59 の実装で発見。A59 と無関係の既存の動作なので、分離して起票） |
| 承認 | 済（2026-12-11。仕様精査により手順 3 を採用） |
| 主な影響ファイル | `src/parse_control.rs`, `tests/formatter.rs`, `docs/language/05-control-and-expressions.md` |

## 現状

- 再現（2026-12-10、win32-x64、`main` の `c7720c40` に G86・A59 を載せたコンパイラ）:

```text
def pad :: string -> i64 -> i64 = \s n -> s.length + n

def f :: own string -> i64 = \s -> { s } |> pad $ 2
```

- `E0002`（`expected an expression`、位置は `|>`）になる。`\s -> ({ s }) |> pad $ 2` と、`let n = { s } |> pad $ 2` は通る（A59 の実装者の報告による）。
- 二項演算子でも同じである。次の `g` の定義の後に別の `def` を書くと、`g` の本体が `{ s.length }` で終わり、`+ 2` がトップレベルの式として読まれて、次の `def` の位置で `E0002`（`expected the end of the file; declarations must precede the entry-point code`）になる（実行で確認）。

```text
def g :: own string -> i64 = \s -> { s.length } + 2

def main :: unit -> i32 = \() ->
    0
```

- ラムダ式の本体の先頭のブロックを、本体の全体として読む文法が意図したものかは、確かめていない。

## 進め方

1. `docs/language.md` の、ラムダ式の本体とブロック式の文法を確かめ、今の動作が仕様どおりかを決める。
2. 仕様どおりの場合: 診断を、原因の位置（`}` の直後の演算子）で、括弧で囲む書き方を示す文言にする。文書の A59 の「段の終わりに破棄する書き方」に、ラムダ式の本体の先頭では括弧が要ることを書く。
3. 仕様どおりでない場合: 本体の先頭のブロックの後に二項演算子・パイプラインが続くときは、式として読み続ける。`tsuzuri fmt` の結果と、今受理されているプログラム（`tests/fixtures/`・`std/`・`benchmarks/`）の構文木が変わらないことを確かめる。

## 調査・設計記録

- **仕様整合性**: `docs/language/05-control-and-expressions.md` では波括弧ブロック `{ ... }` は一次式（`primary`）であり、A59 の段末破棄も無括弧の `{ s } |> rhs`・`{ m } |?> rhs` として定義されている。通常のラムダ式本体（`\s -> s |> pad $ 2`、`\s -> ({ s }) |> pad $ 2`）、旧記法ラムダ（`s -> { s } + 2`、`Parser::lambda`）、および事後条件ラムダ（`@ensures \r -> { ... } && r >= 0`、`Parser::contract_clause`）はいずれも `expression_inner(0, true, ...)` により後続の二項演算子・パイプライン演算子をラムダ本体の一部として結合していた。明示ラムダ `explicit_lambda` のみが `body_expression` の `self.at(&TokenKind::LeftBrace)` 分岐で `self.block()` を直接返却していたため、`}` 直後の演算子がラムダ本体から脱落する不整合が生じていた。
- **既存コード互換性**: `std/`・`tests/fixtures/`・`examples/`・`benchmarks/` の全 `.tz` / `.tt` / `.tc` ファイル（835 件）および統合テスト群を走査し、無括弧の `\... -> { ... }` の直後に外側結合を意図した演算子・後置操作・継続行演算子を置く既存コードが 0 件であること、ならびに `corpus_is_idempotent_and_semantically_unchanged` により全既存ソースの AST フィンガープリントと `tsuzuri fmt` 出力が不変であることを検証した。外側のパイプラインへラムダ値自身を渡す `(\x -> { x + 1 }) |> apply` は丸括弧で区切られるため従来どおり外側に結合する。
- **実装**: `src/parse_control.rs` に `body_expression_inner(lambda: bool)` を導入し、`explicit_lambda` からの呼び出し時（`lambda == true`）のみ先頭の `{` を `self.expression_inner(0, true, true)`（`stop_at_newline = true`）で解析するよう変更した。これにより同一行の二項演算子・パイプライン・後置操作および次行の行頭継続演算子（`|>`・`|?>` 等）がラムダ本体に継続結合される一方、次行の通常文・トップレベル宣言、ならびに対象外の `fn`・`if`・`match`・ループ・`try` のブロック境界は一切変化しない。

## 受け入れ条件

- [x] 上の 2 つの形が、通るか、原因の位置と書き直し方を示す診断になる。
- [x] 今受理されているプログラムの構文木と `tsuzuri fmt` の結果が変わらない。

## 対象外

- `def` の本体（`fn f = …` の形）と、`if`・`match` の枝のブロック。
