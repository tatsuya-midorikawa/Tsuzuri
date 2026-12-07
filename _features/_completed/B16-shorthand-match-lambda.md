# B16: 引数を直接パターン照合する無名ケース関数糖衣（`\match | ...`）

| 項目 | 内容 |
| --- | --- |
| ID | B16 |
| 優先度 | P3（高階デコーダ合成・コマンドマッパ・コールバックで頻出する `\x -> match x with` のボイラープレートを削減する） |
| 規模 | S |
| 依存 | [A02](A02-union-types.md), [A03](A03-match-exhaustiveness.md), ([A32](A32-annotated-reference-lambda-under-conventions.md)) |
| 後続 | – |
| 関連 | [B04](B04-active-pattern-extensions.md), [NS04](NS04-irrefutable-binding-patterns.md), [G05](G05-formatter.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-redis` 相当の `Reply`・コマンド別デコーダ群の SLOC 比較から起票） |
| 承認 | 要確認（構文表記 `\match | ...` か `\| ...` 等、予約語の非追加確認） |
| 改善する劣位 | `Array.map`・`Result.map_error`・プロトコルの `Request.new cmd (\resp -> match resp with ...)` 等で、1 回しか使わない仮引数名と `match ... with` を毎回繰り返す必要があり、50+ コマンドを持つクライアント全体で数百行の冗長コードが生じる |
| 主な影響ファイル | `src/parser.rs`, `src/parse_control.rs`, `src/syntax.rs`, `src/syntax_codec.rs`, `src/formatter.rs`, `src/closures.rs`, `tests/match_exhaustiveness.rs`, `tests/formatter.rs`, `docs/language.md`, `docs/architecture.md` |

## 目的

新しい予約語を追加せず（既存の `\` と `match` キーワードのみを使用）、1 引数を取って即座に `match` するラムダ式 `\<fresh> -> match <fresh> with | p1 -> e1 | p2 -> e2` の厳密な糖衣構文 **`\match | p1 -> e1 | p2 -> e2`**（インデント複数行および単一行の両対応）を導入する。

## 現状

- Tsuzuri にはトップレベル関数定義の右辺での関数ガード（`\x -> | 0 -> "zero" | _ -> "other"`）があるが、高階関数へ渡す無名ラムダでも仮引数名 `x` と `->` を書く必要があり、さらに多くのコードでは `(\response -> match response with | BulkString bs -> ... | _ -> ...)` と書かれている。
- `roc-redis` のような 50 以上のコマンドラッパーを持つライブラリでは、各コマンドが応答デコーダ関数を受け取るため、この 1〜2 行の差がパッケージ全体で 300〜500 SLOC の差になる。
- `\` の直後にキーワード `match` が来る並び `\match` は現行文法では構文エラー `E0002`（ラムダ仮引数パターンとして予約語 `match` は書けない）であるため、既存コードとの構文的衝突は **ゼロ** である。

## 仕様（案）

- **1. 構文**:
  ```tsuzuri
  // 複数行形式
  Request.new cmd (\match
      | Resp.SimpleString "OK"B -> Result.Ok ()
      | Resp.ErrorReply err -> Result.Error (ServerError err)
      | actual -> Result.Error (Unexpected actual))

  // 1 行パイプライン形式
  items |> Array.map (\match | Some x -> x | None -> 0)
  ```
- **2. 意味論・型・所有権・生成 IR**:
  - コンパイラ内部の新しい一意な仮引数（ユーザーが参照できない合成識別子）を受け取る `\__arg -> match __arg with | ...` と **100% 同一** に検査・下降する。
  - Edition 2027+ の呼び出し規約推論（期待される関数型が `[Read]` / `ref T -> U` なのか `own T -> U` なのかに応じた仮引数規約、[A18](A18-parameter-conventions.md)・[A32](A32-annotated-reference-lambda-under-conventions.md)）も通常のラムダと全く同じ規則で適用される。
  - 網羅性検査（`E1021`）と到達不能アーム警告（`W1003`）、`when` ガードも `match` 式と完全同一に機能する。
- **3. フォーマッター・LSP**:
  - `tsuzuri fmt` は `\match` 形式を保持し、1 行／複数行を既存 `match` アームの折り返し規則に合わせて整形する。

## 設計

1. `src/parser.rs` のラムダ解析（`\` の直後）で `TokenKind::Match` を検出し、`match_arms(false)` を読んで `\match` フラグ付きラムダ AST（または糖衣保持ノード）を生成する。
2. `src/formatter.rs` で `\match` の整形と往復一致を実装する。
3. `src/closures.rs`・`src/check/` で `ref` 規約関数期待位置・`own` 関数期待位置・パイプライン `|>` 位置のすべてで通常の 1 引数ラムダと同一の IR が出ることを確認する。
4. `docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- パイプライン `xs |> Array.map (\match ...)`、高階関数引数、変数束縛 `let f :: Maybe<string> -> i64 = \match ...`、`when` ガード付きアーム、非 `Copy` 値の所有消費と共有借用の両ケースを検証する。
- アーム不足時の `E1021`・重複アームの `W1003`・アーム 0 個の `E0002`・`tsuzuri fmt` の往復べき等性を確認する。
- 等価な `\x -> match x with ...` と生成 LLVM IR が一致することを確認する。

## 受け入れ条件

- [x] `\match | p1 -> e1 | ...` が単一行・複数行・`ref`/`own` 関数期待位置のすべてで動作し、網羅性検査・所有権検査が効く。
- [x] 新しい予約語を追加せず、`\match` を使わない既存コードの診断・IR が 1 byte も変わらない。
- [x] `tsuzuri fmt`・`docs/language.md`（分割ソース `docs/language/05-control-and-expressions.md`、および `docs/architecture/03-frontend-and-types.md`）が更新・通過している（`Tsuzuri-Reference` はワークスペース外リポジトリのため同期対象として記録）。

## 決定事項（実装時、委任で決定）

- 構文は新たな予約語を追加せず、既存の `\` と `TokenKind::Match` の並び **`\match | p1 -> e1 | ...`**（単一行パイプラインおよびインデント複数行の両形式）を採用した。アームが 0 個の場合は `match_arms(None)` 経由で既存の `MatchWithoutArms`（`E0002`）を報告する。
- AST 表現として `MatchOrigin::MatchLambda` を `src/syntax.rs` に追加し、`src/parse_control.rs` の `explicit_lambda` から `match_lambda` へ分岐して `Provenance::Generated` の合成仮引数 `$case<offset>` と `MatchOrigin::MatchLambda` を持つ `ExprKind::Lambda` + `ExprKind::Match` を生成する。`src/syntax_codec.rs` のシリアライズ対応を追加し、`src/frontend_cache.rs` の `FRONTEND_FORMAT` を `42` → `43` へ更新した。
- 新しい型付き IR ノードは追加せず、`closures.rs`・`control.rs`・`exhaustiveness.rs`・所有権検査・LLVM バックエンドのすべての経路を通常の 1 引数ラムダおよび `match` 式と完全に共有した。`control.rs` では `MatchOrigin::MatchLambda` にも `append_at` を設定し、`E1021` の不足アーム補完クイックフィックスを有効化した。
- Edition 2026 の旧矢印ラムダ `x -> \match | ...` は `src/parser.rs` と `src/parse_canonical.rs` で `MatchOrigin::MatchLambda` を畳み込み対象外とし、カリー化構造を保ったまま合成仮引数名を露出せずに `\x -> \match | ...` へ正規化できるようにした。
- 合成照合対象の式には `match` 開始位置の空 span を設定し、LSP のホバー・定義ジャンプ・補完・シグネチャヘルプへ合成仮引数 `$case...` が露出しないことと、`src/formatter.rs` の `Layout::token` に `TokenKind::Backslash` を追加して `\` アンカーによる複数行 `|` アームの往復べき等整形を両立させた。
- 外部リポジトリ `Tsuzuri-Reference` ではパターンマッチおよびラムダ式のページへ `\match | ...` 短縮記法を同期する必要がある。

## 検証結果

- `cargo fmt --all -- --check`: 成功
- `cargo clippy --workspace --lib --bins -- -D warnings`: 成功（警告 0 件）
- `cargo nextest run --locked --lib`: 814 件中 814 件通過（1 件スキップ。`syntax_codec::tests::round_trips_every_variant`・`pins_encoding_format` を含む）
- `cargo nextest run --locked --test suite_frontend --test suite_tooling --test suite_types`: 1,650 件中 1,650 件通過（2 件スキップ。新規 `match_exhaustiveness::b16_shorthand_match_lambda_semantics_conventions_diagnostics_and_ir`（単一行・複数行・`[Read]`/`ref`/`own`・`when` ガード・非 `Copy` 借用／所有消費・`E1021` クイックフィックス・`W1003`・0 アーム `E0002`・native／WASM 双方で `\arg -> match arg with ...` と byte 同一の LLVM IR を検証）・`formatter::b16_formats_shorthand_match_lambda_idempotently`・`lsp::b16_shorthand_match_lambda_lsp_hover_definition_rename_and_completion` を含む）

## 対象外

- 複数引数を同時にパターンマッチするカリー化ケースラムダ（タプル 1 引数 `\match | (a, b) -> ...` で表現できるため対象外）。
