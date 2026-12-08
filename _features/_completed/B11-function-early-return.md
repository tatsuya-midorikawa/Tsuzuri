# B11: 通常関数での早期リターン（構造的な早期脱出）

| 項目 | 内容 |
| --- | --- |
| ID | B11 |
| 優先度 | P2（エラー判定や途中終了の多いパーサ・検索・状態機械のネストとフラグ変数を大幅に減らせる） |
| 規模 | M |
| 依存 | [B03](B03-break-continue.md), [B07](B07-user-drop.md) |
| 後続 | [B15](../B15-let-else-diverging-guard-binding.md) |
| 関連 | [B02](B02-result-propagation.md), [A31](A31-in-place-writes-keep-stored-borrows.md), [A21](A21-contracts-requires-ensures.md) |
| 状態 | done |
| 起票 | 2026-12-06（`roc-deflate` を参考にした DEFLATE 実装と `libdeflate` v1.25 の比較検証から起票） |
| 承認 | 承認済み（2026-12-09、案 1 `return [expr]` の通常関数・ラムダ解禁、コンピュテーション式境界 `ComputationBoundary` での分離、および D-10 厳守を採用） |
| 改善する劣位 | 現在 `return` がコンピュテーション式専用のため、通常関数内のループ・分岐からの早期脱出ができず、`done`・`err` の可変フラグと深い `if`/`while` ネストを強いられ、コード量増と不要な PHI ノードの原因になる |
| 主な影響ファイル | `src/parser.rs`, `src/check/checker_expr.rs`, `src/ownership/checker_body.rs`, `src/llvm_control.rs`, `src/effects.rs`, `tests/control.rs`, `tests/ownership.rs`, `docs/language.md`, `docs/architecture.md` |

## 目的

例外やスタック巻き戻し（D-10 で非採用）を導入せず、通常の関数本体（およびラムダ本体）の中で、現在の関数から確定的なスコープ破棄（`Drop` 実行）を行いつつ直ちに値を返して抜ける**語彙的な早期リターン**を提供する。

## 現状

- 現在 `return` キーワードはコンピュテーション式（`IO { ... }`, `Result { ... }` 等）の `B.Return` 展開専用であり、通常の関数内で `return expr` を書くと `E1003`（`help: write a choice in a computation expression as 'if c { return a } else { return b }'`）として拒否される。
- `Result { let! ... }`（[B02](B02-result-propagation.md)）は `Result` 値同士の短絡合成には有効だが、`while` ループ内で可変ローカルを更新しながら途中でエラー・成功値を返す低レベルパーサや検索ループ（例: `Matchfinder.lz_extend` や `Inflate.inflate_block`）ではビルダー展開と相性が悪く使えない。
- 今回の DEFLATE 実装では、`Matchfinder.lz_extend`・`Inflate.build_decode_table`・`Inflate.read_dynamic_header`・`Inflate.inflate_block`・`Inflate.decompress_into` の全箇所で `let mut done = false`, `let mut err: Maybe<DeflateError> = Maybe.None`, `while !done && ...`, `if !done then ...` のフラグ変数と深いネストを強いられ、特に `Inflate.tz` だけで約 100 行の冗長化と余分な制御フロー分岐を生んだ。
- なお、[B03](B03-break-continue.md)（`break`/`continue`）でループ脱出時の確定的なスコープ解放と到達不能警告・所有権追跡の基盤は既に `src/llvm_control.rs`・`src/ownership/` に実装されている。

## 仕様（案）

- **D-10 との整合**: 例外送出・スタック巻き戻し・`?` 演算子は一切導入しない（`_features/README.md` の非採用方針を厳守）。本機能は現在の関数フレームのみから抜ける純粋な局所制御構文（`break` の関数版）である。
- **構文の選択肢（着手前に決定）**:
  - **案 1（`return expr` の通常関数解禁）**: コンピュテーション式のブロック外にある `return expr`（`unit` 関数の `return ()`／`return`）を、最も内側の関数／ラムダ本体からの早期リターンとして解釈する。コンピュテーション式のブロック内では従来どおり `B.Return` のままとする（既存の全コンピュテーション式と 100% 互換）。
  - **案 2（別キーワード、例: `ret` / `exit` 等）**: コンピュテーション式の `return` との混同を完全に避ける案。ただし新予約語が増えるトレードオフがある。
- **型・意味論**:
  - 早期リターン式の型はボトム型（`break`／`continue` と同じく任意の期待型へ単一化）。
  - 式の型は包含する関数の戻り値型と単一化する（推論中の戻り値型がある場合は制約として統合）。
  - 評価順序: 戻り値式 `expr` を評価した後に、現在の関数内の全活性スコープ（内側から外側へ、宣言の逆順）の所有値および `Drop` を確定的に解放して関数から戻る。
  - `@ensures` 契約（A21）を持つ関数では、早期リターンも出口の `@ensures` 検査を経由する（合流ブロックへ分岐する）。
  - 自己末尾再帰最適化（`src/llvm.rs`）や保証された末尾呼び出し（PM09）との相互作用を明確化し、早期リターン先が末尾呼び出しでなくなる／合流する条件を安全側に定義する。
  - 効果解析（A20）では、早期リターン自体は `alloc`・`copy`・`trap`・`diverge` のいずれの効果も増やさない。
  - 到達不能コード警告（G03）は `break` と同じく、早期リターン直後の同一ブロック内後続文を報告する。

## 設計

1. 案 1・案 2 の構文決定および、コンピュテーション式内のラムダ（例: `IO { let f = \x -> return x; ... }`）でのスコープ境界規則を仕様化する。
2. `src/parser.rs` と `src/check/checker_expr.rs` で早期リターン式を通常関数・ラムダ内で受理し、戻り値型との単一化・到達不能判定を行う（`const def` 内での扱いも整合させる）。
3. `src/ownership/checker_body.rs` で、`break` と同じく早期リターン経路上の move・loan 終了・A31 の破棄順序検査を適用する（リターン後に同じ変数が生きないことを保証）。
4. `src/llvm_control.rs` で、戻り値評価 → 全活性ローカル／一時値の逆順 drop → 関数出口ブロック（または `@ensures` 合流ブロック）への分岐を生成する。
5. `docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- ループ（多重 `while`/`for`）・`if`・`match` の奥からの早期リターン、`unit` 返却、ラムダ内での早期リターンを native・WASM の `-O0`・`-O3` および `--backend fast` で検証する。
- **所有権・解放順序テスト（必須）**: 早期リターン時に内側のスコープの文字列・配列・ユーザー `Drop` 値が宣言の逆順に 1 回だけ解放され、戻り値として返す所有値が解放されないこと（ASan + `Drop` ログ順序検証）。
- コンピュテーション式（`IO`・`Option`・`Result`・カスタム `.tc`）の既存 `return` 動作および IR が 1 byte も変わらないことを確認する。
- `@ensures` 契約付き関数からの早期リターンで `@ensures` が評価されることを確認する。

## 受け入れ条件

- [x] 通常関数・ラムダ内で早期リターンが書け、多重ループ・分岐の奥から直接値を返せる。
- [x] 早期リターン経路での所有値解放・ユーザー `Drop` 順序・借用検査（A31）・`@ensures` 契約がすべて正しく動作する。
- [x] コンピュテーション式内の既存 `return` 構文の意味・診断・生成 IR が変わらない。
- [x] `docs/language.md`・`Tsuzuri-Reference` が更新されている（バッチトレイン規約に従い分割章ソース `docs/language/04-computation-and-concurrency.md`・`docs/language/05-control-and-expressions.md`・`docs/language/06-numerics-recursion-abi.md`・`docs/architecture/03-frontend-and-types.md` を更新済み）。

## 実装と検証（2026-12-09）

- **実装概要**:
  - 構文解析・AST・キャッシュ・整形: `ExprKind::Return(Option<Box<Expr>>)` および `TypedExprKind::Return(Box<TypedExpr>)` を導入（`FRONTEND_FORMAT = 50`）。明示的コンピュテーション式 `Builder { ... }` および `let!`・`do!`・`return!`・`yield` 等を含む暗黙コンピュテーション式の `return`（`B.Return`）を維持しつつ、通常関数・ラムダ・直接実行本体での `return <expr>` / 単独 `return`（`unit` 返却）の解析および `return !expr` と `return! expr` のトークン隣接区別・`tsuzuri fmt` 往復一致に対応。
  - 型検査・スコープ境界・定数評価・効果解析・警告: `ReturnScope` により最内関数／ラムダの戻り値型と単一化しつつ、`return` 式自体には発散推論変数（`fresh_diverging`、未制約時は `unit` に既定化）を付与。ビルダー生成継続クロージャには `ComputationBoundary` を配置して関数外・コンピュテーション境界越え・`try ... finally` 越え・契約条件式内の不正 `return` を `E1023` で拒否。`const def` 早期リターン（`Task::EarlyReturn`）、効果解析（無効果追加・脱出リテラル確保追跡）、同一ブロック後続文への到達不能警告 `W1003`、および `while let`（B17）脱出判定と統合。
  - 所有権・A31 破棄順序・LLVM 下降・`@ensures`: `ReturnFlow`・`call_facts`（`OwnerScan`・`closed_returns`・借用保持解析）・`last_use` 後方生存解析を早期リターン経路へ拡張し、一時値および全活性スコープの逆順 `Drop` 解放と `@ensures` 事後条件合流ブロック（`EnsuresTarget`）を実装。
- **検証結果**:
  - `cargo fmt --all -- --check` および `cargo clippy --locked --workspace --lib --bins -- -D warnings`: PASS
  - `cargo nextest run --locked --lib syntax_codec`（19/19 PASS）、`--test suite_frontend`・`--test suite_ownership`・`--test suite_types` 全件 PASS
  - `node tests/features.mjs target/debug/tsuzuri if_let`（通常および `TSUZURI_ASAN=1`）: Native / WASM × `-O0` / `-O3` 全 18 ケース PASS（`live == 0`・逆順 `Drop` トレース `2321`・一時値解放検証済み）

## 対象外

- 例外・スタック巻き戻し・関数を跨ぐ非局所脱出（D-10 で非採用）。
- `?` 演算子の導入（D-10 で非採用）。
