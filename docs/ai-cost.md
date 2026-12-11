# AI 作業コスト（コンテキスト入力量とラウンドトリップ数）

Tsuzuri の AI エージェント向けツール群が、コードベース探索・仕様確認・診断修復におけるコンテキスト読込量とツール呼び出し回数をどの程度削減するかを、LLM・ネットワーク・外部パッケージに依存せず決定論的に計測します。実行速度・メモリ・ビルド速度のベンチマークは [benchmarks.md](benchmarks.md)、初期設計記録は [G31](../_features/_completed/G31-ai-cost-metrics.md) を参照してください。

## 計測メトリクス

| メトリクス | 定義 |
| --- | --- |
| `chars` | ツール出力として取得したテキストの Unicode コードポイント数合計 |
| `calls` | ツール呼び出し回数（空出力の呼び出しも 1 回として計上） |
| `est_tokens` | 概算トークン数 `ceil(ASCII / 4 + 非 ASCII × 1.3)`。整数式 `floor((10 × ASCII + 52 × 非 ASCII + 39) / 40)` で合計を一度だけ丸める |
| `rounds` | 診断修復における試行ラウンド数（編集適用と再 `check` の反復回数） |
| `complete` | 正解導出に必要な情報を取得できたかの完了判定（知識グラフ照会は部分文字列一致による近似判定） |

プロンプト文、エージェント自身の推論・出力トークン、ツール引数、および知識グラフの事前インデックス構築コストは計上対象外です。`est_tokens` は特定モデルの実トークナイザではなく文字種比率による決定論的概算値です。サマリー表は各グループにおける**下位中央値（lower median）**を採用します。

## タスク構成と評価戦略

6 カテゴリ計 37 タスク（定義参照 A: 6、呼び出し元探索 B: 6、診断修復 C: 7、型シグネチャ検索 D: 6、言語仕様参照 E: 6、変更影響範囲 F: 6）で構成されます。`node benchmarks/ai/run.mjs task ID` は評価対象プロンプトのみを出力し、期待解答・必要行・修正パッチを秘匿します。

| 戦略 | シミュレートする探索・修復フロー |
| --- | --- |
| `baseline-grep` | 固定キーワードを `grep` し、ヒットした全ファイルの全文を読み込む素朴な上限ベースライン |
| `baseline-grep-chunk` | 必要行をカバーするまでファイル先頭から 500 行チャンク単位で順次読み込む |
| `baseline-grep-window` | `grep` ヒット位置および未読必要行の前後 ±40 行ウィンドウのみを読み込む最小読込ベースライン |
| `baseline-docs` | 仕様ドキュメント目次から対象ページを 500 行チャンク単位で読み込む |
| `diag-v1` | `check --json` → エラー行 ±40 行および宣言全体を読込 → 修正パッチ適用 → 再 `check` |
| `diag-v2` | `check --json` の主スパン・関連スパン（`related`）と不足必要行の ±5 行のみを読込 → 同一の修正試行を実施 |
| `diag-fix` | `check --json` の `fixes` に `certain` 修正がある場合のみ作業コピー上で `tsuzuri fix` を実行し、未解消・対象外時は元ソースから `diag-v2` フローへフォールバック |
| `kb`・`kb-oriented` | 知識グラフ CLI（`tsuzuri kg show` / `callers` / `find` / `tests-for`）を 1 回実行（`kb-oriented` は初回に `tsuzuri kg brief --project` を追加実行） |

**削減効果の評価は、最も厳しい下限ベースラインである `baseline-grep-window` との比較を基準とします。** コンパイラ機能（`related` スパン、`tsuzuri fix`、`tsuzuri kg`、`tsuzuri mcp`、`tsuzuri guide`）は実行対象バイナリに対して動的プローブを行い、利用可能な全戦略を自動計測します。`--strategies` で未対応の戦略を明示指定した場合はエラー終了します。

現行バージョン（`v2026.12.10`）では全オプション戦略が有効です:

- **変更影響範囲（`impact`）**: `baseline-grep-window`（中央値 3,860 文字・6 回・965 トークン）に対し、`kb`（`tsuzuri kg tests-for`）は **336 文字・1 回・84 トークン（6/6 完了、トークン量約 1/11.5・呼び出し回数 1/6）** で影響テストを特定します。
- **定義参照（`definition`）**: `kb`（`tsuzuri kg show`）は **380 文字・1 回・95 トークン（6/6 完了）** でレコードフィールド・共用体バリアント・関数シグネチャを返却します。
- **診断修復（`diagnostic`）**: 関連スパンを活用する `diag-v2` および `certain` 修正の有無を事前判定する `diag-fix` は、`diag-v1`（中央値 1,904 文字・476 トークン）に対して **1,296 文字・324 トークン（7/7 完了、約 32% 削減）** となります。
- **呼び出し元探索（`callers`）**: `baseline-grep-window`（中央値 11,841 文字・4 回・2,961 トークン）に対し、`kb`（`tsuzuri kg callers`）はプロジェクト内シンボル（`B-05`・`B-06`）および `std` 組込み関数（`B-01`〜`B-04`、関数値としての参照を含む）を **426 文字・1 回・107 トークン（6/6 完了、トークン量約 1/27.7・呼び出し回数 1/4）** で特定します。

## 計測結果

<!-- generated:ai-cost -->
測定: tsuzuri 2026.12.10、コミット 0b3e2ab19a93（未コミットの変更あり）、タスク 37 件、行 166

### 型ごとの値（下位の中央値）

| 型 | 戦略 | 件数 | chars | calls | est_tokens | complete |
| --- | --- | --- | --- | --- | --- | --- |
| definition | baseline-grep | 6 | 15715 | 3 | 3929 | 6/6 |
| definition | baseline-grep-chunk | 6 | 423 | 1 | 106 | 6/6 |
| definition | baseline-grep-window | 6 | 423 | 1 | 106 | 6/6 |
| definition | baseline-docs | 1 | 419376 | 5 | 294411 | 1/1 |
| definition | kb | 6 | 380 | 1 | 95 | 6/6 |
| definition | kb-oriented | 6 | 1516 | 2 | 379 | 6/6 |
| callers | baseline-grep | 6 | 241150 | 6 | 60307 | 6/6 |
| callers | baseline-grep-chunk | 6 | 52767 | 4 | 13231 | 6/6 |
| callers | baseline-grep-window | 6 | 11841 | 4 | 2961 | 6/6 |
| callers | kb | 6 | 426 | 1 | 107 | 6/6 |
| callers | kb-oriented | 6 | 1562 | 2 | 391 | 6/6 |
| diagnostic | diag-v1 | 7 | 1904 | 6 | 476 | 7/7 |
| diagnostic | diag-v2 | 7 | 1296 | 6 | 324 | 7/7 |
| diagnostic | diag-fix | 7 | 1296 | 6 | 324 | 7/7 |
| type-search | baseline-grep | 6 | 18735 | 2 | 4684 | 6/6 |
| type-search | baseline-grep-chunk | 6 | 111 | 1 | 28 | 6/6 |
| type-search | baseline-grep-window | 6 | 111 | 1 | 28 | 6/6 |
| type-search | kb | 6 | 390 | 1 | 98 | 6/6 |
| type-search | kb-oriented | 6 | 1526 | 2 | 382 | 6/6 |
| spec | baseline-grep | 6 | 820150 | 2 | 586607 | 6/6 |
| spec | baseline-grep-chunk | 6 | 178 | 1 | 172 | 6/6 |
| spec | baseline-grep-window | 6 | 178 | 1 | 172 | 6/6 |
| spec | baseline-docs | 6 | 865957 | 13 | 617121 | 6/6 |
| impact | baseline-grep | 6 | 4320 | 8 | 1080 | 6/6 |
| impact | baseline-grep-chunk | 6 | 3860 | 6 | 965 | 6/6 |
| impact | baseline-grep-window | 6 | 3860 | 6 | 965 | 6/6 |
| impact | kb | 6 | 336 | 1 | 84 | 6/6 |
| impact | kb-oriented | 6 | 1472 | 2 | 368 | 6/6 |

### 診断の修復（C）のタスクごとの値

| タスク | コード | 戦略 | chars | calls | rounds | est_tokens |
| --- | --- | --- | --- | --- | --- | --- |
| C-01 | E1012 | diag-v1 | 2390 | 6 | 2 | 598 |
| C-01 | E1012 | diag-v2 | 1852 | 7 | 2 | 463 |
| C-01 | E1012 | diag-fix | 1852 | 7 | 2 | 463 |
| C-02 | E1014 | diag-v1 | 1745 | 4 | 1 | 437 |
| C-02 | E1014 | diag-v2 | 1105 | 4 | 1 | 277 |
| C-02 | E1014 | diag-fix | 1105 | 4 | 1 | 277 |
| C-03 | E1003 | diag-v1 | 2550 | 6 | 2 | 638 |
| C-03 | E1003 | diag-v2 | 1891 | 7 | 2 | 473 |
| C-03 | E1003 | diag-fix | 1891 | 7 | 2 | 473 |
| C-04 | E0002 | diag-v1 | 1904 | 6 | 2 | 476 |
| C-04 | E0002 | diag-v2 | 1296 | 6 | 2 | 324 |
| C-04 | E0002 | diag-fix | 1296 | 6 | 2 | 324 |
| C-05 | E1013 | diag-v1 | 2191 | 6 | 2 | 548 |
| C-05 | E1013 | diag-v2 | 1381 | 6 | 2 | 346 |
| C-05 | E1013 | diag-fix | 1381 | 6 | 2 | 346 |
| C-06 | E1021 | diag-v1 | 1822 | 4 | 1 | 456 |
| C-06 | E1021 | diag-v2 | 913 | 4 | 1 | 229 |
| C-06 | E1021 | diag-fix | 913 | 4 | 1 | 229 |
| C-07 | E1005 | diag-v1 | 1471 | 4 | 1 | 368 |
| C-07 | E1005 | diag-v2 | 807 | 5 | 1 | 202 |
| C-07 | E1005 | diag-fix | 807 | 5 | 1 | 202 |

### 静的な成果物の大きさ

| 成果物 | chars | est_tokens | 上限 |
| --- | --- | --- | --- |
| guide-l0 | 5970 | 1493 | 6000 |
| guide-l1 | 19474 | 4869 | 20000 |
| guide-std-array | 5960 | 1490 | 6000 |
| guide-std-all | 41911 | 10478 | 45000 |
| agents-md | 2520 | 630 | 3500 |
| llms-txt | 961 | 241 | 1500 |
| kb-brief-l0 | 1136 | 284 | 2400 |
| kb-brief-l1 | 668 | 167 | 1600 |
| kb-brief-l2 | 555 | 139 | 700 |
| mcp-tools-list | 16017 | 4005 | - |
<!-- /generated:ai-cost -->

## 再現コマンド

Node.js 20 以降とビルド済みの `tsuzuri` バイナリを使用します。

```sh
node scripts/slot.mjs -- node benchmarks/ai/run.mjs verify --compiler target/release/tsuzuri --strict
node scripts/slot.mjs -- node benchmarks/ai/run.mjs run --compiler target/release/tsuzuri
node benchmarks/ai/run.mjs report --publish
node scripts/slot.mjs -- node tests/ai_cost.mjs target/release/tsuzuri
sh benchmarks/ai/golden.sh
```

CLI サブコマンドは `run | verify | report | task ID` です。`run` は `--types A,C` や `--strategies NAME,...` によるフィルタリングに対応します。デフォルトの `--compiler` は `target/release/tsuzuri`、`--out` は `target/ai-cost`、`--tasks` は `benchmarks/ai/tasks` です。`verify --strict` は `std/` や `docs/language.md` の更新に伴うタスク定義のドリフトもエラーとして検出します。

出力ファイルは `results.jsonl`（`tz-ai-result/1`）、`static.jsonl`（`tz-ai-static/1`）、およびメタデータ `meta.json`（`tz-ai-meta/1`）です。決定論的比較を保証するため、タイムスタンプ・ホスト名・絶対パスは出力に含めません。`report --publish` はドキュメント内の生成マーカー区間のみをアトミックに更新します。

実エージェントの外部実行ログは `target/ai-cost/external/*.jsonl` に配置することでレポートへ統合集計できます（以下はスキーマ例であり実測値ではありません）。

```json
{"schema":"tz-ai-external/1","task":"B-05","agent":"example","variant":"plain","tokens_in":12345,"tokens_out":321,"turns":4,"success":true}
```

### 固定コーパスと参照整合性

`benchmarks/ai/corpus/shop` の 6 モジュール（5,183 文字・16 テスト）は固定コーパスであり、全 27 組のゴールデン値は `benchmarks/ai/golden.sh` による独立した `grep` / `sort` / `wc` 集計と厳密に一致検証されます。診断コーパス（`corpus/diag`）には意図的な構文エラーが含まれるため、有効構文のみを対象とする Rust 側のフォーマッタ冪等性テストからは `corpus/diag` のみを除外し、`corpus/shop` 全ファイルは対象に含めています。

## 評価上の制約・前提

- シミュレート戦略は「最小ウィンドウの下限」と「全文読込の上限」および CLI 構造化照会の比較であり、LLM 自身の試行錯誤・推論品質・レイテンシ・API コストを直接計測するものではありません。
- 字句ベースの呼び出し元・影響範囲導出はトップレベル宣言単位の近似です。
- 診断タスクのソースは 31〜49 行の小規模モジュールであるため、`diag-v1` の ±40 行ウィンドウがほぼファイル全体に収まり、大規模ファイル時よりも `diag-v1` の文字数が小さく算出されます。
- Windows 環境は本ハーネスの対象外（テストは理由を出力してスキップ）であり、共有 CI ランナーには速度閾値を設定せず、静的ガイド・ブリーフの文字数上限のみを契約として検証します。
