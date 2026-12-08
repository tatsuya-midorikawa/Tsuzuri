# B17: 条件付きパターン束縛ループ `while let <pattern> = <expr> [when <guard>] do <body>`

| 項目 | 内容 |
| --- | --- |
| ID | B17 |
| 優先度 | P2（イテレータ・トークン列・スタック pop・UTF-8／プロトコル走査で頻出するダミー `running` フラグと `match` ネストを除去する） |
| 規模 | M |
| 依存 | [NS06](NS06-if-let-conditional-binding.md), [B03](B03-break-continue.md), ([G03](G03-warnings.md)) |
| 後続 | – |
| 関連 | [B15](../B15-let-else-diverging-guard-binding.md), [A42](A42-mutable-union-match-binding.md), [C19](C19-zero-alloc-value-iterator-protocol.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-regex` との SLOC 比較と [NS06](NS06-if-let-conditional-binding.md) で別チケット送りとなっていた `while let` の需要確認から起票） |
| 承認 | 承認済み（2026-12-09、`while let` 構文および反駁不可能パターン・未更新ローカル条件の `W1003` 警告を採用） |
| 改善する劣位 | `if let`（NS06）と `let ... else`（B15）が揃っても、反復の継続条件自体がパターン一致であるループでは毎回 `let mut running = true; while running do match step () with | Some x -> ... | None -> running = false` と 5〜6 行書く必要がある |
| 主な影響ファイル | `src/syntax.rs`, `src/parser.rs`, `src/parse_control.rs`, `src/syntax_codec.rs`, `src/frontend_cache.rs`, `src/formatter.rs`, `src/control.rs`, `src/exhaustiveness.rs`, `src/computation.rs`, `src/check/checker_expr.rs`, `src/semantic.rs`, `src/warnings.rs`, `tests/if_let.rs`, `tests/formatter.rs`, `tests/fixtures/if_let/Main.tz`, `tests/features.mjs`, `docs/language/05-control-and-expressions.md`, `docs/architecture/03-frontend-and-types.md` |

## 目的

[NS06](NS06-if-let-conditional-binding.md)（`if let`）と完全に対称な構文として、新しい予約語を一切追加せずに **`while let <pattern> = <expr> [when <guard>] do <body>`**（および波括弧形式 `while let <pattern> = <expr> { <body> }`）を導入する。あわせて、[NS06](NS06-if-let-conditional-binding.md) 起票時に指摘されていた「`<expr>` がループ内で変化しない変数である場合のうっかり無限ループ」をコンパイラ警告で未然に防ぐ。

※単発のガード束縛 `let <pattern> = <expr> else <diverging>` は [B15](../B15-let-else-diverging-guard-binding.md) で既に起票済みのため本チケットから除外し、ループ構文に特化する。

## 現状

- パーサ・DFA 探索・ワークリスト処理・スタック走査・チャネル／ストリーム読み取りでは、「次の要素／状態が `Some`（または特定ケース）である限り取り出して回す」パターンが頻出する。
- 現行の Tsuzuri では `while` の条件式に `bool` しか書けないため、`tz-regex` でも `let mut running = true; while running do ...` やセンチネルフィールド `Occ { found: bool, start: i64, end: i64 }` をモジュール横断で定義する必要があり、[PM01](../../_perfs/_completed/PM01-value-layout.md) で最適化された `Maybe<T>` を素直に使えなかった。
- `src/parser.rs` において `while` の直後にキーワード `let` が来る並びは現在すべての edition で構文エラー `E0002` であるため、既存コードとの構文的衝突は **ゼロ** である。

## 仕様（案）

- **1. 構文（予約語の追加なし）**:
  ```tsuzuri
  while let Some item = next_token (ref mut lexer) when item.kind != Eof do
      process item
  ```
  - [NS06](NS06-if-let-conditional-binding.md) の `if let` と同じ `<pattern>`・オプションの `when <guard>`・`do <body>`（または `{ <body> }`）を受け付ける。
- **2. 意味論・所有権・`break` / `continue`・生成 IR**:
  - 次のループと **100% 同一** の型検査・所有権移動・Drop 解放順序・生成 IR に下降する：
    ```tsuzuri
    while true do
        match <expr> with
        | <pattern> [when <guard>] -> <body>
        | _ -> break
    ```
  - `<body>` 内の `continue` は次の反復の `<expr>` 再評価へ飛び、`break` はパターン束縛変数と内部スコープを逆順に解放してループを抜ける。
  - `<expr>` が所有値を返す場合、パターンに一致しなかった枝でもその一時所有値が確実に解放されてからループを終了する（リークゼロ）。
- **3. うっかり無限ループの静的警告（NS06 D6 への回答）**:
  - `<pattern>` が反駁不可能（例: `while let x = f () do ...`）である場合は終了枝が到達不能となるため `W1003` で警告する。
  - さらに、`<expr>` が単純なローカル変数 `v`（またはその共有借用 `ref v`）であり、かつ `<guard>` と `<body>` の中に `v` への代入・`ref mut v` 借用・`break`・早期 `return` が 1 つも存在しない場合（例: `let opt = Some 1; while let Some x = opt do sum += x`）は、値が変化せず無限ループになる可能性が高い旨の警告（既存 `G03` 系警告）を出す！これにより `if let` と書き間違えたミスをコンパイル時に即座に検出できる。

## 設計

1. `src/parser.rs`・`src/parse_control.rs`・`src/syntax.rs`・`src/syntax_codec.rs`（`FRONTEND_FORMAT` 更新）および `src/formatter.rs` に `WhileLet`（または `While` の拡張）を追加する。
2. `src/control.rs` で `while` + `match`（不一致アーム `break`）へ下降し、`const def`（[D22](D22-const-def-in-place-mutation-and-pure-builtins.md)）・コンピュテーション式（[B12](B12-io-builder-mutable-loops.md)）・効果解析（`diverge` 効果、A20）と完全に整合させる。
3. 不変ローカル `<expr>` の無限ループ警告と反駁不可能パターン警告を実装し、`docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- `Vec` 末尾からの反復取り出し、カスタムジェネレータ関数 `next (ref mut st) -> Maybe<T>`、`when` ガード付き終了、ループ内の `break` / `continue`、非 `Copy` 所有値（`string` / ユーザー `Drop`）の一致時・不一致時・`break` 時の正確な 1 回解放を native / WASM（`-O0` / `-O3`、ASan）で検証する。
- `let opt = Some 1; while let Some x = opt do total += x` に対する不変条件警告、および `while let (a, b) = next_pair () do ...` に対する反駁不可能パターン警告を検証する。
- `while let` を使わない既存プログラムの IR・`tsuzuri fmt` 出力が 1 byte も変わらないことを確認する。

## 受け入れ条件

- [x] `while let <pattern> = <expr> [when <guard>] do <body>` が全 edition で動作し、`break` / `continue` / 所有値解放が等価な `while` + `match` と完全一致する。
- [x] 反駁不可能パターンおよび未更新ローカル条件に対する警告が機能する。
- [x] `tsuzuri fmt`・フロントエンドキャッシュ・LSP・`const def`・効果解析・native / WASM 全テストが通過し、`docs/language.md`・`Tsuzuri-Reference` が更新されている（バッチトレイン規約に従い分割章ソース `docs/language/05-control-and-expressions.md`・`docs/architecture/03-frontend-and-types.md` を更新済み）。

## 実装と検証（2026-12-09）

- **実装概要**:
  - 構文解析・AST・キャッシュ・整形: `ExprKind::WhileLet(Box<WhileLetExpr>)`・`ComputationStatementKind::WhileLet(Box<ComputationWhileLet>)`・`MatchOrigin::WhileLet` を追加し（`FRONTEND_FORMAT = 48`）、全 edition で `while let <pattern> = <expr> [when <guard>] do <body>` および `{ <body> }` 形式の解析・バイナリキャッシュ符号化・`tsuzuri fmt` 往復一致に対応。
  - 型検査・下降・コンピュテーション式: `src/control.rs` で `TypedExprKind::While { condition: true, body: Match { origin: MatchOrigin::WhileLet, ... | _ -> Break } }` へ直接下降し、所有権・`Drop` 解放順序・`break`/`continue`・クロージャ捕捉・`const def`・`diverge` 効果解析・生成 LLVM IR を手書き `while true do match ...` と完全一致させた。コンピュテーション式では標準 `IO { ... }`／直接実行ブロックは `ExprKind::WhileLet` へ、汎用ビルダー（`Maybe`・`Result` 等）は `While`・`Combine`・`Delay`・`Zero` を用いる再帰継続へ展開。
  - 静的警告（`W1003`）: `src/exhaustiveness.rs` でガードなし反駁不可能パターン、およびループ本体・ガード内で代入・排他借用・外側 `break` 脱出・ガード変数更新がいずれも行われない単純ローカル条件に対する `W1003` 警告を実装。
- **検証結果**:
  - `cargo fmt --all -- --check` および `cargo clippy --locked --workspace --lib --bins -- -D warnings`: PASS
  - `cargo nextest run --locked --test suite_frontend`（574/574 PASS）および `--test suite_ownership`（429/429 PASS）
  - `node tests/features.mjs target/debug/tsuzuri if_let`: Native / WASM × `-O0` / `-O3` 全 16 ケース PASS（`live == 0`、`Drop` 解放・`Iter.next` 連携・`const def`・`IO` 検証済み）

## 対象外

- 単発のガード束縛 `let ... else`（[B15](../B15-let-else-diverging-guard-binding.md) の範囲）。
