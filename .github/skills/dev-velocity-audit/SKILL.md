---
name: dev-velocity-audit
description: "Audit Tsuzuri development velocity across specification comprehension, local compilation/testing, CI pipelines, and PR/review workflows; verify quantitative on-demand triggers and daily preventive rules; and draft or create non-duplicate improvement tickets in _perfs/ or _features/. Use when asked to check development speed, audit build/CI/test bottlenecks, check velocity triggers or preventive rules, or create performance/process improvement tickets."
argument-hint: "[report-only | create-tickets] [--measure-t0] [--with-github]"
---

# Tsuzuri 開発プロセス速度監査・改善チケット作成スキル（`dev-velocity-audit`）

仕様把握・ローカル実装・ビルド・テスト・CI・PR レビュー・マージの全工程を対象に、**定型ボトルネック計測**・**オンデマンド定量トリガー判定**・**日常予防ルール遵守監査**を実施し、既存チケットと重複しない改善チケットを `_perfs/` または `_features/` に作成する。

## 実行モードと禁止事項

- **モード判定**:
  - `report-only`: 利用者が「確認」「調査」「監査」「レポート」のみを求めた場合、または明示的に `report-only` を指定した場合は、監査レポートと起票候補の提示のみで完了し、ファイルを変更しない。
  - `create-tickets`: 利用者が改善チケットの作成を求めた場合（または `create-tickets` 指定時）は、**閾値超過（Trigger）または予防ルール違反（Violation）が検出された未起票の課題**についてのみチケット `.md` の作成・一覧表更新・`repo-kb` 再生成を実行する。違反・超過が 0 件の場合は不要なチケットを作成せず、健全である旨を報告する。
- **本体コードの不変更**: 本スキルは監査とチケット作成専用である。利用者が別途「実装まで実施せよ」と指示しない限り、`src/`・`crates/`・`std/`・`tests/`・`.github/workflows/` の実装コードを変更しない。
- **重複起票の禁止**: 必ず既存の未着手チケット（`_perfs/*.md`・`_features/*.md`）および完了履歴（`_completed/`）と照合し、既存チケットの範囲に含まれる課題は新規作成せず、当該既存チケットの着手または優先度引き上げを提案する。
- **用語規則**: レポートおよび生成する `.md` ファイルでは、意味が一意に定まる漢語・カタカナ外来語を優先し、曖昧な和語を避ける。

## 最初に読むもの

必要に応じて [AGENTS.md](../../../AGENTS.md)、[CI 規約](../../../.github/instructions/ci.instructions.md)、[性能チケット一覧](../../../_perfs/README.md)、[GUIDE-LITE](../../../_features/GUIDE-LITE.md) を参照する。重いビルド・検査コマンドは必ず `node scripts/slot.mjs --` で包む。

---

## Step 1. 全工程メトリクス計測（調査手順の実行）

リポジトリルートから同梱の読み取り専用コレクターを実行し、定型メトリクスを一括取得する。

```sh
# 基本監査（ファイル規模・予防ルール・分割整合・Git ホットスポット・チケット採番状況）
node .claude/skills/dev-velocity-audit/scripts/audit-velocity.mjs --json

# ローカル T0 所要時間と GitHub Actions / PR 履歴も含める完全監査（推奨）
node .claude/skills/dev-velocity-audit/scripts/audit-velocity.mjs --measure-t0 --with-github --json
```

さらに、Tsuzuri コンパイラ自身のビルド・LSP 速度の退行が疑われる場合は、以下を追加計測する（一時出力は `target/scratch/vel-audit/` に置き、完了時に削除する）:

1. **フェーズ別内訳（フロントエンド／キャッシュ／ツール）**:
   `TSUZURI_TIME_PASSES=1 target/debug/tsuzuri build examples/hello -O0 -o target/scratch/vel-audit/hello` を 2 回連続実行し、2 回目（warm）で `check`・`emit` 段がスキップ（PB17）され、`cache` 段が数 ms 以内（PB18）であることを確認する。
2. **PR レビュー・CI キャンセル履歴（`--with-github` 補足）**:
   直近マージ済み PR において、Copilot レビュー反復中に `[skip ci]` 未使用による不要な `ci.yml` キャンセルが頻発していないか、また局所変更 PR に過剰な `ci:full` が付与されていないかを確認する。
   `--with-github` は、直近マージ済み PR 5 件それぞれの Copilot レビュー往復回数（`github.recentPrs[].reviewRounds`。`copilot-pull-request-reviewer` が提出したレビューの件数）と、レビューを受けた PR の中央値・最大値（`github.prReviewRounds`）を出力する。往復回数が多い PR は、指摘の種別（実害のある不具合か、境界付け済みの経路への投機的な防御コード要求か）を `gh pr view <番号> --json reviews` で確認する。

---

## Step 2. オンデマンド定量トリガー判定

Step 1 の計測値を以下の定量閾値と照合し、超過項目（`triggers`）を特定する（`watches` は予防的監視項目であり、単独では緊急起票対象としない）。

| 指標 ID | 監視対象 | 監視水準（Watch） | 発火閾値（Trigger） | 発火時の改善方針 |
| --- | --- | --- | --- | --- |
| `rs_file_lines_exceeded` | `src/`・`crates/` 内の単一 `.rs` 行数 | `> 10,000` 行 | **`> 15,000` 行** | 責務単位のサブモジュール分割、または `crates/` 配下へのワークスペースクレート分離 |
| `tz_file_lines_exceeded` | `std/` 内の単一ソース行数（結合生成物を除く） | `> 3,000` 行 | **`> 5,000` 行** | `std/<module>/*.part` 分割＋`--check` 結合スクリプト化、または機能別モジュール分割 |
| `doc_file_bytes_exceeded` | `docs/` 内の非結合・非生成 `.md` サイズ | `> 400 KB` | **`> 600 KB`** | 章ディレクトリ分割＋`scripts/gen-docs.mjs` への決定論的結合登録 |
| `t0_clippy_seconds_exceeded` | `cargo clippy --workspace --lib --bins` 所要時間 | – | **`> 15 秒`** | ルート `tsuzuri` クレートからの独立サブシステム（例: `kg`・`diagram`・`prove` 等）のクレート分離 |
| `ci_workflow_minutes_exceeded` | `ci.yml` 成功ラン全体の中央値所要時間 | – | **`> 25 分`** | `ci.yml` の `rust` または `suites` のスライス数（現在値は各ジョブの `matrix.slices`）のさらなる拡大 |
| `pr_review_rounds_exceeded`（Watch は `pr_review_rounds_watch`） | 直近マージ済み PR の Copilot レビュー往復回数の中央値（`--with-github`） | `> 3` 回 | **`> 5` 回** | PR 作成前の `node scripts/check-pr-ready.mjs` の徹底、`AGENTS.md`（CI）の「最大 3 往復」収束規則の適用、投機的な指摘が原因なら `.github/copilot-instructions.md` の判定基準の補強 |

---

## Step 3. 日常予防ルールの遵守監査

`audit-velocity.mjs` の `violations` 出力および GitHub PR 履歴から、以下の 7 原則の逸脱有無を検査する。

1. **`autotests_not_disabled` / `excess_test_targets`**: ルート `Cargo.toml` で `autotests = false` が維持され、`[[test]]` ターゲット数が上限（12 個）以内に収まっていること。
2. **`unregistered_integration_test`**: `tests/*.rs` の全統合テストファイルがいずれかの `tests/suite_*.rs` に `mod` 登録されていること。
3. **`hardcoded_collection_count_pin`**: `SOURCES.len()`・`Builtin::ALL.len()`・`DiagnosticKind::ALL.len()`・`Capability::ALL.len()` に対する整数リテラル固定 `assert_eq!` が混入していないこと（構造的不変条件で検証すること）。
4. **`duplicate_builtin_fact_table`**: `src/kg/effects.rs`・`src/pure_rules.rs` が `crate::check::effects::builtin_facts` への委譲を維持し、独立した重複 `Builtin` 分類表を再定義していないこと。
5. **`split_assembly_drift` / `incompleteChecks`**: 章分割ファイルと結合生成物の一致、`gen-tensor-operators.mjs --check`、`gen-docs.mjs --check`（`TSUZURI_BIN`・`target/release/tsuzuri`・`target/debug/tsuzuri` の順で解決し、未ビルド時は `incompleteChecks` として明示報告）、`check-guide-lite.mjs`、および読み取り専用の `repo-kb.mjs verify`（既存 `target/repo-kb/manifest.json` の `warnings` 0 件確認を含む）がすべて通過すること。
6. **PR・CI ラベル運用衛生**: レビュー反復時の `[skip ci]` 付与と、変更範囲に合致した最小ラベル（`ci:targets` / `ci:windows` / `ci:vscode`）の運用が維持されていること。
7. **PR 作成前ローカルゲートとレビュー収束**: PR 作成前に `node scripts/check-pr-ready.mjs` が通過しており、Copilot レビューが最大 3 往復で収束していること（`AGENTS.md` の CI 節。超過は Step 2 の `pr_review_rounds_*` が検出する）。

---

## Step 4. 既存チケット照合と改善チケット作成

`create-tickets` モードで未起票の課題が見つかった場合、以下の手順で `repo-kb` 完全互換のチケットを作成する。

### 4.1 既存チケットとの重複照合と配置先の決定
1. `audit-velocity.mjs` が返す `tickets.openPerfs`・`tickets.openFeatures`、および `node scripts/repo-kb.mjs search <キーワード>` で既存チケットを検索する。
2. 配置先と ID プレフィックスを決定する（採番は `tickets.nextIds` の未使用番号を使用する）:
   - **コンパイラ・ビルド・キャッシュ・LSP・クレート構成の高速化**: `_perfs/PB<NN>-<kebab-slug>.md`（`_perfs/README.md` の「PB. ビルド速度」表へ追記）
   - **CI ワークフロー・テスト基盤・リポジトリ運用ガバナンスの改善**: `_features/<ID>-<kebab-slug>.md`（`<ID>` は `tickets.nextIds.G`。`G99` の続きなので `GA01` 以降になる。`_features/README.md` 末尾の追加チケット節へ追記）

### 4.2 `repo-kb` 互換チケットテンプレート（警告ゼロ必須規約）

`scripts/repo-kb/tickets.mjs` のパーサーが警告ゼロ（`warnings=0`）で受理するよう、以下の見出し・メタデータ表形式を厳守する。

- ファイル名は `^(PB|G[A-Z]?)[0-9]{2}-[a-z0-9][a-z0-9-]*\.md$` とし、1 行目の `# <ID>: <タイトル>` の `<ID>` と完全一致させる。
- メタデータ表には `ID`・`優先度`（`P0`〜`P3`）・`規模`（`S` / `M` / `L` / `XL`）・`依存`（実在するチケット ID または `–`）・`状態`（`todo`）を必ず含める。
- `主な影響ファイル` セルでは実在パス（新規ファイルには `（新規）` を付記）をバッククォートで囲む。

```markdown
# <ID>: <簡潔かつ一意なチケット名>

| 項目 | 内容 |
| --- | --- |
| ID | <ID> |
| 分類 | <対象領域の分類> |
| 優先度 | <P0 / P1 / P2 / P3> |
| 規模 | <S / M / L / XL> |
| 依存 | <依存チケットへの相対リンク、なければ –> |
| 後続 | – |
| 関連 | <関連チケットへの相対リンク、なければ –> |
| 状態 | todo |
| 起票 | YYYY-MM-DD（`dev-velocity-audit` 監査に基づく起票、HEAD `<short-sha>`） |
| 承認 | 不要（外部仕様・生成コードの意味論を変更しない内部改善の場合。仕様変更を伴う場合は要承認事項を明記） |
| 改善する劣位 | <Step 1〜3 で観測された具体的な実測値・行数・所要時間とボトルネック原因> |
| 手本にする既存実装 | <参考にする既存ファイル・関数・過去チケット> |
| 主な影響ファイル | `<path1>`, `<path2>` |
| 計測対象 | <前後比較に用いる具体的なコマンド・ワークロード・指標> |

## 実装者向け早見

- 範囲: <変更範囲の要約>
- 最初に読む: <着手時に読むべきファイル・行番号>

## 目的

<達成すべき定量目標と維持すべき不変条件>

## 着手条件と停止条件

### 着手条件
- <前提条件とベースライン保存手順>

### 停止条件
- <期待効果未達時または意味論変化検出時の停止基準>

## 現状と計測

- <監査時点で取得した具体的な数値データ>

## 変えてはいけない意味

- <言語仕様・CLI 契約・診断・生成 IR の不変条件>

## 仕様

### 前提とする他チケットのインターフェース
- <前提インターフェース、なければ「なし。」>

### 後続に提供するインターフェース
- <提供インターフェース>

## 設計

<具体的な設計方針>

## 実装手順

1. **変更**: `<対象ファイル>`。**内容**: <実装内容>。**確認**: <検証コマンド>。

## テスト計画

- <回帰テストおよび新規検証項目>

## ドキュメント

- <更新対象のドキュメント、不要ならその旨>

## 受け入れ条件

- <定量達成基準および T1・T2 全通過条件>

## 落とし穴

- <実装時に注意すべきエッジケース・プラットフォーム差異>

## 対象外

- <本チケットで扱わない範囲>

## 決定事項

- **D1（既定案）**: <設計上の決定事項>
```

### 4.3 作成後の検証（必須）

新規チケットをステージング（`git add` しないと `git ls-files` ベースのチェッカーが未追跡ファイルを走査しない）したうえで、以下を実行してリンク切れ・構文警告・参照不整合が 0 件であることを検証してから完了報告を行う。

```sh
git add <作成したチケットファイル> <_perfs/README.md または _features/README.md>
node -e '
const fs = require("node:fs"), path = require("node:path");
for (const f of process.argv.slice(1)) {
  const dir = path.dirname(f), text = fs.readFileSync(f, "utf8");
  for (const [, target] of text.matchAll(/\]\(([^)#]+)(?:#[^)]*)?\)/g)) {
    if (/^https?:/.test(target)) continue;
    if (!fs.existsSync(path.resolve(dir, target))) { console.error(`broken link in ${f}: ${target}`); process.exit(1); }
  }
}
' <作成したチケットファイル> _perfs/README.md _features/README.md
node scripts/repo-kb.mjs build
node scripts/repo-kb.mjs verify
node scripts/check-guide-lite.mjs
node scripts/check-links.mjs
```
