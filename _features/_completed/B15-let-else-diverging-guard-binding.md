# B15: 発散 `else` を伴うガード束縛構文 `let <pattern> = <expr> else <diverging_expr>`

| 項目 | 内容 |
| --- | --- |
| ID | B15 |
| 優先度 | P1（`?` 演算子を導入しない D-10 方針を守ったまま、`Result`／`Maybe`／共用体アンラップの右下がりネストを完全に解消する） |
| 規模 | M |
| 依存 | [B11](B11-function-early-return.md), [NS04](NS04-irrefutable-binding-patterns.md), [NS06](NS06-if-let-conditional-binding.md) |
| 後続 | – |
| 関連 | [B02](B02-result-propagation.md), [B03](B03-break-continue.md), [B07](B07-user-drop.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-redis` を参考にした Redis 実装の SLOC 分析と D-10 方針下でのエラー処理構文検討から起票） |
| 承認 | 自律確定（単一発散式 `let <pattern> = <expr> else <diverging_expr>` を採用） |
| 改善する劣位 | D-10 により `?` 演算子がないため、[B11](B11-function-early-return.md)（早期 `return`）があっても `Ok x` や `Some x`、特定プロトコルケース `BulkString bs` を取り出してフラットに後続処理を書くには毎回 `match` ネストかダミー初期値が必要になる |
| 主な影響ファイル | `src/parser.rs`, `src/parse_control.rs`, `src/syntax.rs`, `src/syntax_codec.rs`, `src/frontend_cache.rs`, `src/formatter.rs`, `src/control.rs`, `src/check/checker_expr.rs`, `src/computation.rs`, `src/exhaustiveness.rs`, `src/llvm_control.rs`, `src/semantic.rs`, `src/warnings.rs`, `tests/if_let.rs`, `tests/formatter.rs`, `tests/fixtures/if_let/Main.tz`, `tests/features.mjs`, `docs/language/05-control-and-expressions.md`, `docs/architecture/03-frontend-and-types.md` |

## 目的

新しい予約語も暗黙のエラー型変換（`From` 等）も一切導入せず（**D-10 完全準拠**）、反駁可能なパターン一致に失敗したときだけ `return`・`break`・`continue` 等で現在のスコープから確定的に脱出し、一致した束縛変数をそのまま外側のフラットなブロックへ導入する **`let <pattern> = <expr> else <diverging_expr>`** を導入する。

## 現状

- [NS04](NS04-irrefutable-binding-patterns.md) により通常の `let <pat> = <expr>` は反駁不可能パターン（タプル・レコード等）のみを受理し、`let Some x = opt` は `E1021` で拒否される。
- [NS06](NS06-if-let-conditional-binding.md) の `if let Some x = opt then ...` は条件分岐には便利だが、5 段階のバリデーションやプロトコル読み取りを直列に行う関数ではインデントが 5 段深くなる。
- 一方、コンピュテーション式 `Result { let! x = ... }`（[B02](B02-result-propagation.md)）は「すべて同じエラー型の `Result`」しか束ねられず、`Maybe`・独自 `union`（`Resp.BulkString bs` や `FastStep`）・エラー型変換・ループ内の `break`/`continue` には使えない。

## 仕様（案）

- **1. 構文（予約語の追加なし）**:
  ```tsuzuri
  let Some port = parse_port text else return Result.Error InvalidPort
  let Resp.BulkString payload = reply else
      return Result.Error UnexpectedReply
  ```
  - ブロック内の `let <pattern> = <expr>` に続けてキーワード `else` があるとき、ガード束縛として解析する（`let mut` は [NS04](NS04-irrefutable-binding-patterns.md) と揃えるか単一変数のみか着手時に整理。まずは不変束縛 `let <pattern> = <expr> else ...` を基本とする）。
  - （着手時に要否判断）`Result.Error e` の `e` を包んで早期リターンしたい頻出ケース（`match` を書くと 4 行になる箇所）のために、`let Ok size = pipeline_size cmds limit else | Error e -> return Error (RequestRejected e)` のような残りケース束縛アーム形式を認めるか、あるいは単一 `else <block>` のみに絞るかを確定する（`else | ...` を認めない場合でも `if let` / `match` と役割分担でき、認めれば `Result` のエラー型変換も 1 行で書ける）。
- **2. 発散検査（Divergence Requirement）**:
  - `else` 本体の型は必ずボトム（すべての実行経路が [B11](B11-function-early-return.md) の早期 `return`、ループ内の `break` / `continue`、または `unreachable ()` 等の `noreturn` 呼び出しで終わる）でなければならない。
  - `else` 本体が通常の値へフォールスルーしうる場合は、明確なコンパイルエラー（例: `'else' block of 'let ... else' must diverge ('return', 'break', or 'continue')`）で拒否する。
- **3. 意味論・所有権・網羅性**:
  - 意味論・所有権移動・借用ビュー・Drop 解放順序は、後続文全体を `<rest>` とした次の `match` と **100% 同一** である：
    ```tsuzuri
    match <expr> with
    | <pattern> -> <rest>
    | _ -> <diverging_expr>
    ```
  - `<pattern>` が反駁不可能（例: `let (a, b) = pair else return 0`）である場合は `else` が到達不能となるため、`W1003` で通常の `let (a, b) = pair` を使うよう警告する。

## 設計

1. `src/parser.rs` の `let` 文解析で後続の `else`（同一行または次行インデント整合を確認）を検出し、後続ブロックを包む `match` 等価ノード（フォーマッター用に構文情報を保持）を構築する。
2. `src/check/checker_expr.rs` で `else` 枝の発散性検査と反駁不可能パターン警告 `W1003` を実装する。
3. `src/formatter.rs`・`src/lsp.rs`・コンピュテーション式内部での `let ... else` 動作を整える。
4. `docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- `Maybe`・`Result`・複数ケース `union`・スライスパターンに対する `let ... else return ...` およびループ内の `let ... else break` / `continue` を native・WASM の `-O0`・`-O3` で検証する。
- `else` が発散しないコード（`let Some x = m else 0` や片枝だけ `return` しない `if`）が確実にコンパイルエラーになることを確認する。
- `else` 脱出経路でそれ以前に宣言されたローカル所有値・ユーザー `Drop` が逆順に漏れなく 1 回解放され、`<expr>` 内の未束縛部分も正しく解放されることを ASan と `Drop` トレースで検証する。

## 受け入れ条件

- [x] `let <pattern> = <expr> else <diverging_expr>` により、反駁可能パターンの束縛をネストなしで後続スコープへ導入できる。
- [x] 発散しない `else` の拒否、反駁不可能パターンの `W1003` 警告、所有権・`Drop` 解放順序、`tsuzuri fmt` がすべて正しく動作する。
- [x] D-10（例外巻き戻しなし・暗黙型変換なし）を完全に維持し、未使用コードの生成 IR を変えない。
- [x] `docs/language.md`・`Tsuzuri-Reference` が更新されている（バッチトレイン規約に従い分割章ソース `docs/language/05-control-and-expressions.md`・`docs/architecture/03-frontend-and-types.md` を更新済み；`docs/language.md`・`docs/architecture.md`・`Tsuzuri-Reference` 合成は Phase 2 で一括実施）。

## 実装サマリー

- **構文解析・AST・フロントエンドキャッシュ・フォーマッタ**:
  - `src/syntax.rs` に `LetElse` 構造体・`Binding.else_branch`・`MatchOrigin::LetElse` を追加し、`src/syntax_codec.rs`（`FRONTEND_FORMAT = 53`）のバイナリ符号化／復号および `src/formatter.rs` のアンカー・インデント推論（単一行・波括弧ブロック・次行インデントブロック・独立行 `else`・外側 `if ... else` 共存）を実装。
  - `src/parser.rs`・`src/parse_control.rs` でブロック内（通常ブロック・レイアウトブロック・コンピュテーション式内の通常 `let` 文）の不変束縛 `let <pattern> [: Type] = <expr> else <diverging_expr>` を全エディションで受理し、`let mut`・`let rec`・`use`・`let!`・`where` およびモジュールトップレベルの `let ... else` を `E0002` で拒否。バイト列リテラルパターン開始（`TokenKind::ByteString`）も統合。
- **型検査・発散性検証・網羅性警告・下降**:
  - `src/check/checker_expr.rs`（`lower_pattern_binding`）で後続ブロック残余 `<rest>` を第 1 アーム、`<diverging_expr>` をワイルドカード第 2 アームとする `TypedExprKind::Match` へ脱糖し、所有権移動・共有 `ref` ビュー・A42 `ref mut` 共用体ペイロード束縛・`const def` 定数評価・先行ローカルおよび `<expr>` 未束縛部分の LIFO 逆順 `Drop` 解放順序を手書き 2 アーム `match` と 100% 一致させた。非 `unit` 値ブロック内で `break`／`continue` 脱出する第 2 アームについては `src/llvm_control.rs` で到達不能ブロックからの PHI 入力を `poison` として整合化。
  - `src/control.rs`（`expr_diverges`・`is_noreturn_call`）で `return`・包含ループへの `break`／`continue`・`unreachable ()`・制約なし多相ボトム戻り値関数呼び出し・全経路発散の `if`／`match`／無限 `while true` を検証し、フォールスルー可能な `else` 枝を `E1003` で拒否。`src/exhaustiveness.rs` で反駁不可能パターンに対して `W1003` を報告。
- **検証**:
  - `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`、`cargo nextest run --locked --lib syntax_codec`、`cargo nextest run --locked --test suite_frontend` 全件 PASS。
  - `node tests/features.mjs target/debug/tsuzuri if_let`（通常および `TSUZURI_ASAN=1`）で Native / WASM × `-O0` / `-O3` 全 20 ケース（逆順 `Drop` トレース `3421`・`6521` および `live == 0` 含む）PASS。

## 対象外

- `?` 演算子や暗黙のエラー型変換（D-10 で非採用）。
- トップレベル宣言での `let ... else`（脱出先関数・ループが存在しないため不可）。
