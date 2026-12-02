# G50: Copilot PR レビュー反復の収束統制と PR 作成前ローカル静的検査ゲートの整備

| 項目 | 内容 |
| --- | --- |
| ID | G50 |
| 分類 | 開発プロセス・レビュー品質・CI 運用ガバナンス |
| 優先度 | P1 |
| 規模 | S |
| 依存 | – |
| 後続 | – |
| 関連 | [G31](G31-ai-cost-metrics.md), [G42](G42-windows-run-results-cleared-early.md) |
| 状態 | done |
| 起票 | 2026-12-02（PR `#174`・`#175`・`#176` の横断的リードタイム計測に基づく起票、HEAD `46b84be2`） |
| 承認 | 不要（リポジトリ内のレビュー規約 `.github/copilot-instructions.md`・事前検証スクリプト・開発スキル文書の整備であり、言語仕様・コンパイラ出力を変更しない） |
| 改善する劣位 | 仕様理解＋ローカル実装が 36 分で完了する一方、PR 作成後の無制限な Copilot PR レビュー反復が PR `#174` で 6 回、PR `#175` で 13 回、PR `#176` で 25 回（約 16.4 時間、全所要時間の約 90%）発生し、機能実装リードタイムの最大のボトルネックとなっている |
| 手本にする既存実装 | `.claude/skills/dev-velocity-audit/SKILL.md`, `.claude/skills/dev-velocity-audit/scripts/audit-velocity.mjs`, `AGENTS.md`, `.github/instructions/ci.instructions.md` |
| 主な影響ファイル | `.github/copilot-instructions.md`（新規）, `scripts/check-pr-ready.mjs`（新規）, `tests/check_pr_ready.mjs`（新規）, `scripts/check-links.mjs`, `.github/workflows/repo-kb.yml`, `.claude/skills/dev-velocity-audit/SKILL.md`, `.claude/skills/dev-velocity-audit/scripts/audit-velocity.mjs`, `AGENTS.md` |
| 計測対象 | PR 1 件あたりの Copilot PR レビュー往復回数（現状 6〜25 回 → 目標 1〜3 回以内）、および PR オープンから `main` マージまでの総所要時間 |

## 実装者向け早見

- 範囲: GitHub Copilot Code Review が参照する `.github/copilot-instructions.md` の策定、PR オープン前ローカル一括検証スクリプト `scripts/check-pr-ready.mjs` の追加、および `AGENTS.md`・`dev-velocity-audit` への PR レビュー収束基準の明文化。
- 最初に読む: `AGENTS.md`、`.claude/skills/dev-velocity-audit/SKILL.md`、`.claude/skills/dev-velocity-audit/scripts/audit-velocity.mjs`。

## 目的

開発速度刷新（PR `#172`）後の実測で明らかになった最大の残存ボトルネックである「PR 作成後のステートレスな Copilot レビュー無限反復」を構造的に解消し、品質（正当性・安全性・仕様整合性）を一切落とさずに PR レビュー工程を 1〜3 ラウンド（20〜40 分以内）で確実に収束させる。

## 着手条件と停止条件

### 着手条件
- 着手前に直近マージ済み PR（`#174`・`#175`・`#176`）のレビュー回数および指摘種別（重大な不具合 vs 既に境界付けられた経路への投機的防御コード要求）を確認していること。

### 停止条件
- `.github/copilot-instructions.md` の記述が真のバグ（メモリ安全性・データ競合・プラットフォーム差異・仕様違反・テスト欠落）の検出を抑制するような曖昧な除外表現になってはならない。除外対象は「到達不能または既に上限・不変条件が証明されている経路への過剰な防御的抽象化」「未変更領域の無関係なリファクタリング要求」に厳密に限定する。

## 現状と計測

- 2026-12-01〜12-02 に実施した 3 件の実装 PR における工程別実測データ:
  - **PR `#176`（`G42`、規模 S〜M）**:
    - Stage 0（チケット選定・仕様確認・ワークツリー分離）: **20 分**
    - Stage 1（初期実装・単体テスト・ローカル検証）: **16 分**（Stage 0＋1 合計 **36 分**、事前見積もり 28〜42 分の範囲内）
    - Stage 2（PR 作成＋Copilot レビュー反復）: **25 ラウンド・約 16 時間 24 分**（1 ラウンドあたり GitHub 動的ランナー起動・解析に 9〜15 分 × 25 回。防御的コード追加により `vsc/src/workflow.ts` が `+4,043` 行へ膨張し、新規コードに対する派生指摘が連鎖）
    - Stage 3（CI 全 5 ホスト＋Windows x64 連続 10 回通過＋最終アーカイブ・マージ）: **約 1 時間 19 分**（初回 CI 一発通過、`vscode.yml` PR ラン `31m20s`、`integration_runs=5` `58m12s`）
  - **同時期の他 PR での再現性**:
    - PR `#174`（`PB21`）: Copilot レビュー **6 ラウンド**で収束。
    - PR `#175`（`PB10`・`PB13`・`PB14`・`PB19`・`PB24`）: Copilot レビュー **13 ラウンド**で収束。
- 根本原因は以下の 3 点に集約される:
  1. リポジトリに `.github/copilot-instructions.md` が存在せず、Copilot Code Review に Tsuzuri の設計原則（最小差分・YAGNI・上限付き構造の不変条件・チケット完了移動タイミング）が伝達されていない。
  2. PR オープン前に変更領域に応じた必須ローカル検査（`repo-kb`・`check-guide-lite`・`check-links`・対象サブシステムの lint/test）を一括検証する単一ゲートコマンドがない。
  3. `dev-velocity-audit` に PR あたりのレビュー反復回数監視指標（Watch / Trigger）が含まれていない。

## 着手時の確認と実装記録（2026-12-03、`main` の `8e7debc0`）

- 着手条件の確認: `gh pr view <番号> --json reviews` で数えた Copilot のレビューは PR `#174` が 6 回、`#175` が 13 回、`#176` が 25 回（起票時の値と一致）。インラインの指摘は `#174` が 6 件、`#175` が 15 件、`#176` が 167 件。`#176` の指摘の多くは、前の往復の指摘に応じて足した防御コード（一時ディレクトリの探査ファイル、時計の精度の探査、監視対象の走査）に対する派生の指摘で、起票時の分析（新規コードへの指摘の連鎖）と合う。`#174`・`#175` の指摘は実害のある不具合（リンクエラー、MinGW のリンカー引数、テストの破損）が中心だった。
- `gh pr list --json reviews` は PR 1 件につき先頭 100 件のレビューで止まる（`#176` は 192 件のうち Copilot の 13 回しか数えない）。`audit-velocity.mjs` は PR ごとに `gh pr view <番号> --json reviews` を呼ぶ。作者の返信は作者自身のレビューになるので、`copilot-pull-request-reviewer` で始まる login だけを数える。
- 出力の名前: JSON は既存の camelCase に合わせ、PR ごとが `github.recentPrs[].reviewRounds`、集計が `github.prReviewRounds`（`reviewedPrs`・`median`・`max`。Copilot のレビューを 1 回以上受けた PR だけで計算し、無ければ `null`）。判定は中央値で、Watch が `pr_review_rounds_watch`（`> 3`）、Trigger が `pr_review_rounds_exceeded`（`> 5`）。レビューの取得に失敗したときは `incompleteChecks` の `github_pr_reviews_unavailable`。2026-12-03 の実測は中央値 6・最大 25 で、Trigger が発火する（このチケットの対象そのもの）。
- `check-pr-ready.mjs` の変更ファイルは、`<base>...HEAD` に加えて、ステージ済み・未ステージ・未追跡のファイルも含める（コミット前にも使えるようにするため）。`--list` は選んだ検査を実行せずに表示する。リンクの検査は既存の `scripts/check-links.mjs --into` に、変更・移動・削除した Markdown を渡す（チケットを `_completed/` へ移した後に残る古いリンクと、見出しの改名で切れたリンクを検出する）。生成文書の検査（`gen-docs.mjs --check`・`check-cli-docs.mjs`）は、古い release binary を読まないよう、dev binary を `cargo build --locked` で最新にしてから `TSUZURI_BIN` で渡す（`TSUZURI_BIN` を指定すればそれを使う）。Rust のテストと end-to-end の suite は実行しない（`AGENTS.md` の T1・T2）。
- 同じ PR で直した既存不具合: `scripts/check-links.mjs` が `<a id="...">` の明示アンカーをリンク先と認めず、`--into docs/language.md` が `#objective-c-の例外の境界` の 2 件を誤って報告した（既定の `--into docs/benchmarks.md` では現れない）。ゲートが変更した文書を `--into` に渡すと、`docs/language.md` を変える PR がすべて落ちるので、明示アンカーを認めた（`tests/check_links.mjs` に回帰テスト）。
- レビュー第 1 回（2026-12-03）で直した点: 明示アンカーはコードフェンスの外だけを数える。`check-links.mjs` の検査元は、追跡・未追跡の実在する Markdown にした（`git rm` せずに消したファイルが索引に残り、読み込みで異常終了していた）。ゲートの選択に、ワークスペースのメンバーの `Cargo.toml`（Rust の lint）、ルートの `Cargo.*`（生成文書・CLI 文書の検査。`check-cli-docs.mjs` が版を照合する）、`scripts/gen-tensor-operators.mjs`（`--check`）、`gen-docs`・`check-cli-docs`・`slot` の suite を足した。
- テスト: `tests/check_pr_ready.mjs`（変更パターンごとの選択、manifest の警告、git の変更ファイル、終了コード）を足し、すべての PR で動く `repo-kb.yml` に登録した。`audit-velocity.test.mjs` に往復回数の集計・Watch・Trigger・取得失敗のテストを足した。

## 変えてはいけない意味

- コンパイラ・ランタイム・標準ライブラリ・VS Code 拡張機能のコード意味論は一切変更しない。
- セキュリティ脆弱性、データ競合、リソースリーク、Windows/macOS/Linux/WASM 間の挙動乖離、および言語仕様違反に対するレビュー検出感度を一切低下させない。

## 仕様

### 前提とする他チケットのインターフェース
- なし。

### 後続に提供するインターフェース
- `.github/copilot-instructions.md`: GitHub Copilot Code Review およびエディタ内 Copilot が共通参照する簡潔・一意なレビュー基準文書。
- `node scripts/check-pr-ready.mjs [--base <ref>]`: `git diff --name-only <base>...HEAD` から変更領域（Rust / `std/` / `vsc/` / `docs/` / `_features/`・`_perfs/`）を自動判定し、該当する T0/T2 高速検査（`repo-kb build` 後の `target/repo-kb/manifest.json` における `warnings.length === 0` 検証および `repo-kb verify`・`check-guide-lite`・`check-links`・`platforms.mjs`・`vsc` lint/unit 等）を一括実行し、警告または失敗が 1 件でもあれば非ゼロ終了コードを返すスクリプト。
- `audit-velocity.mjs` の `--with-github` 出力への `pr_review_rounds` 集計および監視指標（Watch `> 3` 回、Trigger `> 5` 回）の追加。

## 設計

1. **`.github/copilot-instructions.md` の策定**:
   - リポジトリの設計方針（`docs/architecture.md`・`docs/language.md` 準拠、5 対応ホスト契約、決定論的出力、最小かつ完結した変更）を簡潔に記述する。
   - レビューにおいて優先指摘すべき事項（論理バグ、境界条件・整数あふれ・UTF-8/パス正規化不整合、非同期競合・キャンセル漏れ、テストの非決定性）と、指摘すべきでない事項（既に定数上限や型で境界付けられた内部経路への投機的抽象化、PR スコープ外の既存コードの書き換え、CI 通過前に完了化できない受け入れ条件チェックボックスへの指摘）を明確に定義する。
2. **`scripts/check-pr-ready.mjs` の実装**:
   - 変更ファイル集合から必要なローカル検査コマンドのみを選択実行し、`repo-kb build` 実行後に `target/repo-kb/manifest.json` の `warnings` 配列が空でない場合も明示的に非ゼロ終了させることで、PR プッシュ前に 1 コマンド（数秒〜数十秒）で機械的ミス（リンク切れ、`repo-kb` 警告、型エラー、フォーマット差分）をゼロにする。
3. **`dev-velocity-audit` と `AGENTS.md` の更新**:
   - `audit-velocity.mjs --with-github` で直近マージ済み PR の `copilot-pull-request-reviewer[bot]` レビュー回数を自動計測し、平均または中央値が閾値を超えた場合に検出できるようにする。

## 実装手順

1. **変更**: `.github/copilot-instructions.md`（新規）。**内容**: コード生成・PR レビュー双方で有効なリポジトリ規約とレビュー重点基準を作成する。**確認**: Markdown リンクおよび記述の一意性を確認する。
2. **変更**: `scripts/check-pr-ready.mjs`（新規）。**内容**: `git diff` ベースの変更領域判定と必須ローカル検査の一括実行を実装する。**確認**: `node scripts/check-pr-ready.mjs` が終了コード 0 で通過すること。
3. **変更**: `.claude/skills/dev-velocity-audit/scripts/audit-velocity.mjs`, `.claude/skills/dev-velocity-audit/SKILL.md`, `AGENTS.md`。**内容**: PR レビュー反復回数の計測指標と PR 前ローカルゲート手順を追記する。**確認**: `node .claude/skills/dev-velocity-audit/scripts/audit-velocity.mjs --json` および `node scripts/repo-kb.mjs build && node scripts/repo-kb.mjs verify`。

## テスト計画

- `node scripts/check-pr-ready.mjs` を各変更パターン（文書のみ、`vsc/` 変更、`src/` 変更）で実行し、選択される検査コマンドと終了コードを検証する。
- `node .claude/skills/dev-velocity-audit/scripts/audit-velocity.mjs --with-github --json` が直近 PR のレビュー回数を正しく集計することを確認する。
- `node scripts/repo-kb.mjs build && node scripts/repo-kb.mjs verify`・`node scripts/check-guide-lite.mjs`・`node scripts/check-links.mjs` がすべて警告ゼロで通過することを確認する。

## ドキュメント

- `AGENTS.md` および `.claude/skills/dev-velocity-audit/SKILL.md` を本チケット内で同期更新する。利用者向け言語リファレンスへの影響はない。

## 受け入れ条件

- [x] `.github/copilot-instructions.md` が配置され、Tsuzuri の不変条件と PR レビュー判定基準が明文化されている。
- [x] `node scripts/check-pr-ready.mjs` が変更ファイルに応じた必須検査を実行し、異常時に非ゼロ終了コードを返す。
- [x] `audit-velocity.mjs --with-github --json` が PR レビュー反復回数を出力し、`repo-kb`・`check-guide-lite`・`check-links` がすべて警告ゼロで通過する。

## 落とし穴

- `.github/copilot-instructions.md` は全ファイル編集・全 PR レビューのコンテキストに常時注入されるため、長大な文書にせず、簡潔で判定基準が一意な箇条書き（4,000 文字以内目安）に収めること。

## 対象外

- GitHub リポジトリ設定（Branch Protection / Rulesets）自体の変更。
- コンパイラ本体および標準ライブラリのコード変更。

## 決定事項

- **D1（既定案）**: `.github/copilot-instructions.md` は `AGENTS.md` の全文複製ではなく、レビューおよびコード変更時の高優先度不変条件に絞った簡潔な規約とし、詳細仕様は `AGENTS.md`・`.github/instructions/ci.instructions.md` を参照させる構成とする。
