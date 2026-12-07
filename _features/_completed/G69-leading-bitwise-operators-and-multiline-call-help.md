# G69: 行頭継続演算子の拡充（`|||`・`&&&`・`^^^`・`<<<`・`>>>`）と改行跨ぎ関数適用の診断改善

| 項目 | 内容 |
| --- | --- |
| ID | G69 |
| 優先度 | P2（複数行ビット式と多引数関数呼び出しで開発者や AI エージェントが陥る構文・型エラーの往復を解消する） |
| 規模 | S |
| 依存 | [G22](G22-diagnostic-v2.md), [G23](G23-diagnostic-kinds-explain-hints.md), [G05](G05-formatter.md) |
| 後続 | – |
| 関連 | [D23](../D23-bitwise-shift-compound-assign-and-shift-rhs.md), [G31](G31-ai-cost-metrics.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-deflate` を参考にした DEFLATE 実装時に実際に踏んだ構文エラー `E0002` と 18 連 `E1003` の分析から起票） |
| 承認 | 要確認（`leading_operator` に追加する二項演算子トークンの一覧確定） |
| 改善する劣位 | 語形式ビット演算子 `|||`・`&&&`・`^^^`・`<<<`・`>>>` は文頭になり得ないのに改行先頭に書くと `E0002` になり、また括弧なしで多引数関数を複数行インデント呼び出しすると原因不明瞭な `expected unit, found ...` が大量発生する |
| 主な影響ファイル | `src/parser.rs`, `src/formatter.rs`, `src/check/checker_expr.rs`（または `src/hints.rs`）, `tests/parser.rs`, `tests/formatter.rs`, `tests/diagnostics_v2.rs`, `docs/language.md`, `docs/architecture.md` |

## 目的

1. 改行後の行頭に置いた際に「前の行の式の継続」として一意に解釈できる二項専用演算子トークン（`|||`, `&&&`, `^^^`, `<<<`, `>>>` 等）を `Parser::leading_operator` に追加し、外側の括弧なしでも複数行ビット合成式を自然に書けるようにする。
2. インデントブロック内で括弧を付けずに複数行の関数適用（`f\n    arg1\n    arg2`）を書いた際、大量の `E1003: expected unit` の代わりに（または先頭エラーの `help` として）**「空白による関数適用は改行を跨がないため、複数行の呼び出しは全体を `(...)` で囲む」** 旨を的確に案内する。

## 現状

- **問題 1（行頭ビット演算子の `E0002`）**:
  - `src/parser.rs`（5079 行）の `leading_operator` は現在 `|>`, `>>`, `<<`, `||`, `&&` の 5 トークンのみを継続演算子としている。
  - 単体の `|` は `match` や `union` のケース区切りと衝突するため継続演算子にしないのは妥当だが、F# 由来の語形式演算子 **`|||`, `&&&`, `^^^`, `<<<`, `>>>`** は前置（単項）演算子でも文頭キーワードでもないにもかかわらず、`leading_operator` に含まれていないため、以下のように書くと `E0002: expected an expression` になった：
    ```tsuzuri
    let word =
        (data[pos] as i32u)
        ||| ((data[pos + 1] as i32u) <<< 8)
        ||| ((data[pos + 2] as i32u) <<< 16)
    ```
- **問題 2（改行跨ぎ関数呼び出しの診断カスケード）**:
  - `docs/language.md`（963 行）の通り、空白区切りの関数適用は改行を跨がない設計である。
  - しかし 8〜12 引数のヘルパー関数（DEFLATE の `BlockOut.flush_block` 等）を F# / OCaml / Roc の感覚で括弧なしインデント呼び出しすると：
    ```tsuzuri
    BlockOut.flush_block
        out
        out_pos
        is_final
    ```
    1 行目の `BlockOut.flush_block` が単独の部分適用関数値式（文の途中で `unit` 以外の型を持つ式）になり、続く `out`・`out_pos`・`is_final` もそれぞれ独立した文として検査されるため、**1 箇所の書き方ミスから 10〜20 個の `error[E1003]: expected 'unit', found '...'` が噴出**し、初見で原因を特定しにくい。

## 仕様（案）

- **1. `leading_operator` の拡充**:
  - `src/parser.rs` の `leading_operator` に、文頭および単項前置演算子になり得ない二項専用トークン **`TokenKind::TriplePipe`（`|||`）・`TokenKind::TripleAmpersand`（`&&&`）・`TokenKind::TripleCaret`（`^^^`）・`TokenKind::TripleLess`（`<<<`）・`TokenKind::TripleGreater`（`>>>`）**（および `==`, `!=` 等を含めるかは着手時に確認。少なくともビット・シフト 5 種は単項の意味を一切持たず 100% 無曖昧）を追加する。
  - **除外を維持するもの**:
    - 単体 `|`（`match` 腕・`union` 宣言と衝突するため継続させない。もし式文の直後の行頭 `|` で `E0002` になった場合は「ビット論理和を改行先頭に書く場合は `|||` を使うか式全体を `(...)` で囲む」と `help` を出すとなお親切）。
    - `-`, `+`, `*`, `&` 等、単項演算子または既存の別構文になりうる記号（既存プログラムの意味が絶対に変わらないことを最優先とする）。
  - `tsuzuri fmt` で行頭 `|||` 等を含む複数行式が既存の `|>` / `||` / `&&` と同じ規則で美しく整形・往復保持されるようにする。
- **2. 改行跨ぎ関数呼び出しに対する診断ヒント**:
  - ブロック内の非最終文 `stmt_i` が関数型（未飽和の関数参照・部分適用）を持ち `expected 'unit', found '<fn type>'`（`E1003`）になった際、直後の文 `stmt_{i+1}` が `stmt_i` より深いインデントの別行から始まっている場合は：
    1. `stmt_i` の診断に `help: juxtaposition function calls do not cross newlines; wrap the multi-line call in parentheses '(f\n    arg1\n    ...)' or keep arguments on the same line` を付与する。
    2. 可能であれば、同じ深いインデントで連続する後続引数行の二次的な `expected 'unit'` カスケードを抑制（または関連位置として集約）し、ノイズを激減させる。

## 設計

1. `src/parser.rs` の `leading_operator`（および改行跨ぎ継続判定箇所）に 5 トークンを追加し、既存の全テストフィクスチャのパース結果が 1 件も変わらないことを確認する。
2. `src/formatter.rs` で行頭 `|||` / `&&&` / `^^^` / `<<<` / `>>>` の改行・インデント保持を確認する。
3. `src/check/checker_expr.rs`（ブロック文の `unit` 検査部）で、関数型が返り次行がより深くインデントされているケースを検出して `help`（および後続行カスケード抑止）を追加する。
4. `docs/language.md`（963 行の行頭継続演算子一覧）と `Tsuzuri-Reference` を更新する。

## テスト計画

- 括弧なしの複数行 `|||`・`&&&`・`^^^`・`<<<`・`>>>` 式（インデントブロック内、`let` 右辺、`if` 条件内、`match` 腕本体内）が正しくパース・実行され、直後に `match` の次の `| Pattern ->` 腕が来ても絶対に誤吸収しないことを `tests/parser.rs` で検証する！
  - **最重要境界テスト**: `match x with | A -> a\n ||| b\n | B -> c` において、`|||` は `a ||| b` として継続し、次の単体 `| B ->` は確実に次の `match` 腕として切れることを確認する。
- `f\n    arg1\n    arg2` をブロック途中に書いた際の診断出力に `(...)` で囲む `help` が出ること、および単一行の単純な関数値放置 `let _ = ...` 忘れとは適切に区別されることを `tests/diagnostics_v2.rs` で検証する。
- `tsuzuri fmt` のべき等性テストを追加する。

## 受け入れ条件

- [x] `|||`, `&&&`, `^^^`, `<<<`, `>>>` を行頭に置いた複数行式が括弧なしで受理され、`match` の `|` 腕との衝突が一切起きない。
- [x] 括弧なしの複数行インデント関数呼び出しに対して明確な `(...)` 囲み `help` が出力される。
- [x] `tsuzuri fmt`・既存全テストが通過し、`docs/language.md`（分割ソース `docs/language/05-control-and-expressions.md`）が更新されている（`Tsuzuri-Reference` はワークスペース外リポジトリのため同期対象として記録）。

## 決定事項（実装時、委任で決定）

- `Parser::leading_operator`（`src/parser.rs`）に追加する演算子は、単項前置・文頭構文の意味を持たない二項専用の 5 トークン（`TokenKind::TriplePipe`・`TripleAmpersand`・`TripleCaret`・`TripleLess`・`TripleGreater`）に限定した。単体 `|`・`-`・`+`・`*`・`&` は除外を維持し、`match` 腕 `| Pat ->` および既存式との無曖昧性を保証した。
- 改行跨ぎ関数呼び出しの診断改善は `src/hints.rs` の `multiline_call_hints` として実装し、全解析経路（CLI・LSP・ライブラリ）で一貫して動作させた。非最終文の `E1003`（`expected: "unit"`・`RelatedRole::ExpectedBecause` なし・トップレベル関数型）の直後行に、より深いインデントの引数開始トークンが続く場合、既存の汎用部分適用ヒントを上書きして `(...)` 囲み案内を付与し、同一インデント範囲の二次的な `expected unit` カスケード（引数に高階関数を含む場合も含む）を抑制して `DiagnosticSet::counts` を正確に減算する。一方、`E1002` 等の実エラーは保持する。
- ドキュメントはバッチトレイン規則に従い分割ソース `docs/language/05-control-and-expressions.md` を更新した（統合ファイル `docs/language.md` の再合成は最終統合時に実施）。外部リポジトリ `Tsuzuri-Reference` では演算子・行頭継続演算子のページへ `|||`・`&&&`・`^^^`・`<<<`・`>>>` および複数行関数適用の括弧規則を同期する必要がある。

## 検証結果

- `cargo fmt --all -- --check`: 成功
- `cargo clippy --workspace --lib --bins -- -D warnings`: 成功（警告 0 件）
- `cargo nextest run --locked --test suite_frontend`: 542 件中 542 件通過（新規 `frontend::g69_leading_bitwise_and_shift_continuation_operators`・`formatter::g69_formats_leading_bitwise_operators_idempotently`・`diagnostic_v2::g69_multiline_unparenthesized_call_help_and_cascade_suppression` を含む）


## 対象外

- 空白区切りの関数適用自体をオフサイドルールで改行跨ぎ可能にする言語仕様変更（文区切りとの曖昧性を生むため行わない）。
