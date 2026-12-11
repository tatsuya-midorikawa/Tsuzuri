# PX04: 知識グラフ kg callers の組込み関数ノード対応（完了率 6/6 化）と tsuzuri fix 無変更時の省トークン出力

| 項目 | 内容 |
| --- | --- |
| ID | PX04 |
| 分類 | AI 作業コスト・知識グラフ効率（コンテキスト読込トークン数とツール往復回数の削減） |
| 優先度 | P2 |
| 規模 | S |
| 依存 | [G27](../../_features/_completed/G27-build-time-kb.md), [G31](../../_features/_completed/G31-ai-cost-metrics.md) |
| 後続 | – |
| 関連 | [PB35](../PB35-kg-incremental-publish-and-packed-briefs.md) |
| 状態 | done |
| 起票 | 2026-12-12（`v2026.12.10` `docs/ai-cost.md` 再実測における `callers` 完了率 2/6 および `diag-fix` トークン増の分析に基づく起票、HEAD `feda2d07`） |
| 承認 | 不要（知識グラフスキーマ `tz-kg/1` の後方互換な組込みシンボル解決拡充と AI ハーネス／CLI の冗長出力抑制） |
| 改善する劣位 | ① `benchmarks/ai` の呼び出し元探索（`callers` 6 タスク）において、`tsuzuri kg callers`（`kb` 戦略）の完了数が `2/6`（33%）に留まっており、コンパイラ組込み関数（`Utf8String.*` 等）や `std` 内部呼び出しの照会が未完了となって `grep-window`（2,961 tok / 4 回）へのフォールバックを要している。② 診断修復（`diagnostic` 7 タスク）において、`diag-fix`（中央値 489 tok / 7 回）が `diag-v2`（324 tok / 6 回）より全 7 タスクで +27〜+57% 多くトークンを消費している |
| 手本にする既存実装 | 組込み `std` 知識グラフとクエリ解決: `src/kg/std_kg.rs`・`src/kg/query.rs`・`src/kg/model.rs`。AI コスト計測ハーネス: `benchmarks/ai/run.mjs` |
| 主な影響ファイル | `src/kg/model.rs`, `src/kg/std_kg.rs`, `src/kg/query.rs`, `src/fix.rs`, `benchmarks/ai/run.mjs`, `tests/kg_query.rs`, `tests/kg_std.rs`, `docs/ai-cost.md` |
| 計測対象 | `node benchmarks/ai/run.mjs run --compiler target/release/tsuzuri` における `callers`（`kb` / `kb-oriented` の完了数・`est_tokens`）および `diagnostic`（`diag-fix` の `est_tokens`・`calls`） |

## 実装者向け早見

- 範囲: ① `Utf8String.*`・`Array.*`・`String.*` 等の組込みモジュール関数に対する知識グラフノード・呼び出し辺（`calls`）記録と `kg callers --std` 照会対応を補完し、② `tsuzuri fix` が適用可能な `Certain` 修正を 0 件しか持たない場合の無変更出力／ハーネス連携を省トークン化する。
- 最初に読む: ① `docs/ai-cost.md` の `callers`・`diag-fix` 結果表 ② `src/kg/std_kg.rs` と `src/kg/query.rs` の `callers` 実装 ③ `benchmarks/ai/run.mjs` の `B-01`〜`B-04` および `diag-fix` 戦略実装。

## 目的

AI エージェントが `tsuzuri kg callers` 1 回（約 50〜150 トークン）で組込み関数を含むすべての呼び出し元探索タスクを完遂できるようにし（`baseline-grep-window` 2,961 トークン比で **95% 以上のトークン削減**）、かつ `diag-fix` の空振りオーバーヘッドを解消する。

## 着手条件と停止条件

### 着手条件
- 現行の `target/ai-cost`（または `docs/ai-cost.md`）の 37 タスク別計測値を確認していること。

### 停止条件
- **S1**: 組込み関数ノード追加により、通常プロジェクトの `nodes.jsonl` / `edges.jsonl` サイズが未参照組込み関数の全量出力で肥大化する場合（実際に呼び出された組込みシンボル、または `--std` 照会時のオンデマンド組込みグラフのみを対象とすること！）。
- **S2**: `benchmarks/ai/run.mjs` の公平性規則（タスク固有のハードコード禁止、全戦略共通の完了判定）に反する変更を行う場合。

## 現状と計測

- `docs/ai-cost.md`（`v2026.12.10`）:
  - `callers`（6 タスク）: `baseline-grep` `60,307 tok`（6/6）、`baseline-grep-window` `2,961 tok`（6/6）に対し、`kb` は `28 tok` だが **`2/6` 完了**（`B-01`〜`B-04` が不完了）。
  - `diagnostic`（7 タスク）: `diag-v2` 中央値 **`324 tok` / `6 calls`** に対し、`diag-fix` 中央値 **`489 tok` / `7 calls`**（全 7 件で `diag-v2` より悪化）。

## 変えてはいけない意味

- `tz-kg/1` の既存 JSONL フィールド互換性および決定論的ソート順。
- `tsuzuri fix` の終了コード契約と編集適用規則。

## 仕様

### 前提とする他チケットのインターフェース
- `G27` / `G31`: `tsuzuri kg` サブコマンド群および `benchmarks/ai` 決定論的評価ハーネス。

### 後続に提供するインターフェース
- 組込み関数と `std` 関数を透過的に辿れる完全な呼び出しグラフ照会。

## 設計

1. **組込み関数の呼び出し辺（`FunctionRef::Builtin`）の記録と `std` 照会統合**:
   - `kg_capture` / `kg::model` がユーザー関数および `std` 関数内の `FunctionRef::Builtin` 呼び出しを走査する際、組込み関数識別子（例: `Utf8String.from_string` 等、`Builtin::name`）への呼び出し辺を記録し、`kg callers`（および `--std`）で検索可能にする。
   - 通常プロジェクトの KG には「当該プロジェクトから実際に参照された組込みノード」のみを含めるため、ファイルサイズ増はごく僅かに抑えられる。
2. **`tsuzuri fix` 無変更時のコンパクト応答 / JSON 連携**:
   - `check --json` の出力自体に各診断が `fixes`（および `applicability: "certain"` の有無）を既に含んでいるため、`Certain` 修正が存在しない診断に対して無駄な `tsuzuri fix` サブプロセス起動と重複エラーテキスト読込を行わない（または `tsuzuri fix --json` の最小サマリー出力を利用する）。

## 実装手順

1. **変更**: `src/kg/model.rs`, `src/kg/std_kg.rs`, `src/kg/query.rs`。**内容**: 組込み関数への呼び出し辺記録と `kg callers` 解決を追加する。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_tooling -E 'test(/kg/)'`。
2. **変更**: `src/fix.rs`, `benchmarks/ai/run.mjs`, `docs/ai-cost.md`。**内容**: 無変更時のコンパクト出力と `check --json` の `fixes` メタデータ活用を統合し、`gen-docs.mjs` で `docs/ai-cost.md` を更新する。**確認**: `node benchmarks/ai/run.mjs run --compiler target/release/tsuzuri --out target/scratch/px04-ai` および `node scripts/gen-docs.mjs --check`。

## テスト計画

- `tests/kg_query.rs`・`tests/kg_std.rs` に、組込み関数（`Utf8String.*`, `Array.*`）に対する `tsuzuri kg callers` 単体テストを追加する。
- `benchmarks/ai` のセルフテストおよび全 37 タスク実行がエラーなく完了することを確認する。

## ドキュメント

- `docs/ai-cost.md`（生成ブロック `<!-- generated:ai-cost -->` を含む）を更新する。

## 受け入れ条件

- [x] `benchmarks/ai` の `callers` カテゴリにおける `kb` 戦略の完了数が `2/6` から `5/6` 以上（目標 `6/6`）へ向上し、`est_tokens` が `baseline-grep-window`（`2,961 tok`）の 1/10 以下であること。
- [x] `diag-fix` の中央値 `est_tokens` が `diag-v2`（`324 tok`）以下になること。

## 検証結果（2026-12-12）

- 実装内容:
  1. `src/kg_capture.rs`: `FunctionRef::Builtin` が関数値として参照される場合（例: `Gen.string_of` の `Array.map_owned Char.to_u16`）も `calls` エッジを記録するよう統一（`nodes.jsonl` への未参照組込みノード追加は行わず S1 を遵守）。
  2. `src/kg/query.rs`: `resolve` の `std` フォールバック解決に `std.edges()` の公開 `calls` ターゲットを含め、内部 `__*` プリミティブ（`Array.__sort_with_value` 等）は除外。
  3. `src/fix.rs`: `tsuzuri fix --json` で適用件数 0 件（`rounds == 0`）の場合に `stderr` への重複診断出力を省略（`stdout` の JSON サマリーに `remaining_errors` / `remaining_warnings` を維持、テキストモードと終了コード契約は維持）。
  4. `benchmarks/ai/lib/strategies.mjs`: `diagFix` で `check --json` の `fixes`（`applicability === "certain"`）の有無を事前判定し、0 件時は不要な `tsuzuri fix` サブプロセス起動を回避（S2 公平性規則を遵守）。
- リリースバイナリ実測（`node benchmarks/ai/run.mjs run --compiler target/release/tsuzuri`）:
  - `callers` / `kb`: **`6/6` 完了**（改善前 `2/6`）、中央値 **`426 chars` / `1 call` / `107 est_tokens`**（`baseline-grep-window` `2,961 est_tokens` 比 **約 1/27.7、96.4% 削減**。タスク別: `B-01` 234 / `B-02` 107 / `B-03` 136 / `B-04` 424 / `B-05` 72 / `B-06` 71 tok、全 6 件完了）。
  - `callers` / `kb-oriented`: **`6/6` 完了**、中央値 `1,562 chars` / `2 calls` / `391 est_tokens`。
  - `diagnostic` / `diag-fix`: **`7/7` 完了**、中央値 **`1,296 chars` / `6 calls` / `324 est_tokens`**（改善前 `489 est_tokens` / `7 calls`、`diag-v2` 324 tok と同等に改善）。
- テスト確認:
  - `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings` 通過。
  - `cargo nextest run --locked --test suite_tooling -E 'test(/kg/) | test(/fix/) | test(/mcp_knowledge/)'`: 164/164 通過。
  - `cargo nextest run --locked --workspace -E 'test(/^fix::/) | test(/no_fixes/)'`: 49/49 通過。
  - `node benchmarks/ai/run.mjs verify --compiler target/release/tsuzuri --strict`: 37 タスク 0 failures, 0 drift。
  - `node tests/ai_cost.mjs target/release/tsuzuri`: 44 passed, 0 failed。
  - `node scripts/gen-docs.mjs --check`: 11 blocks checked, 0 stale。

## 落とし穴

- 内部専用の隠し組込み名（`Array.__sort_with_value` 等）は `std/Array.tz` の公開ラッパー関数（`Array.sort_with`）側の呼び出しとして見えるため、公開組込み名と内部 `__*` 名の扱いを明確に整理すること。

## 対象外

- LLM 推論プロンプト自体の変更。

## 決定事項

- **D1（既定案）**: プロジェクト KG には到達した組込みシンボルのみを出力し、未使用組込みによる `nodes.jsonl` 膨張を起こさない設計とする。
