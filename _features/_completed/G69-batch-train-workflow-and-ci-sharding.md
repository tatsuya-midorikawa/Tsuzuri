# G69: バッチトレイン PR 計画基盤（`repo-kb train`）と `ci.yml` 並列シャード倍増による多チケット統合の高速化

| 項目 | 内容 |
| --- | --- |
| ID | G69 |
| 分類 | CI ワークフロー・テスト基盤・開発プロセス高速化 |
| 優先度 | P1 |
| 規模 | S |
| 依存 | – |
| 後続 | – |
| 関連 | [G49](G49-vscode-ci-toolchain-cache-and-fastpath.md), [G50](G50-pr-review-convergence-and-local-gate.md), [G54](G54-squash-merge-body-skips-main-workflows.md), [G65](G65-main-runs-wait-and-targets-darwin-groups.md) |
| 状態 | done |
| 起票 | 2026-12-07（複数チケット連続完遂時の直列 CI 待機および `main` ランナー滞留の解消依頼に基づく起票、HEAD `b5dca45a`） |
| 承認 | 不要（CI ジョブ分割・`repo-kb` 計画サブコマンド・運用規約文書の整備であり、コンパイラ・標準ライブラリ・言語仕様の意味論を変更しない。方針は利用者の包括委任で決定） |
| 改善する劣位 | 10 チケットを 1 件 1 PR で直列処理すると `ci.yml`（実測 22.2 分 × 10 回＝約 222 分）の待機と `main` 後続ワークフロー（約 30 ジョブ × 10 回＝約 300 ジョブ、5 並列上限の macOS ランナー飽和）が発生し完了まで約 7.5 時間を要する。また `ci.yml` 単体も `build-tests`（6.5 分）＋`rust (4/4)`（14.2 分）＝22.2 分、および `suites` の `cargo build` 重複（2.4 分）＋直列実行（11.3 分）＝14.5 分が律速している |
| 手本にする既存実装 | `scripts/repo-kb.mjs`, `scripts/repo-kb/tickets.mjs`, `scripts/check-pr-ready.mjs`, `.github/workflows/ci.yml`, `.github/copilot-instructions.md` |
| 主な影響ファイル | `.github/workflows/ci.yml`, `scripts/repo-kb.mjs`, `scripts/repo-kb/train.mjs`（新規）, `tests/repo_kb.mjs`, `AGENTS.md`, `.github/copilot-instructions.md`, `.github/instructions/ci.instructions.md`, `.claude/skills/dev-velocity-audit/SKILL.md` |
| 計測対象 | `ci.yml` 実行時間（22.2 分 → 13〜15 分台）、および 10 チケット連続統合時の PR CI 回数（10 回 → 1 回）・`main` 後続ジョブ起動回数（約 300 ジョブ → 約 30 ジョブ） |

## 実装者向け早見

- 範囲: `.github/workflows/ci.yml` の `rust` 8 スライス化および `suites` 2 スライス化（`build-tests` 生成 `tsuzuri` バイナリ共有による再コンパイル排除）、`node scripts/repo-kb.mjs train` による非競合レーン分割計画サブコマンド追加、およびバッチトレイン PR（1 チケット＝1 完結コミット、`--rebase` / `--merge` 統合）規約の明文化。
- 最初に読む: `.github/workflows/ci.yml`、`scripts/repo-kb.mjs`、`.github/copilot-instructions.md`、`AGENTS.md`。

## 目的

複数チケットの実装・検証・PR レビュー・`main` 統合における直列 CI 待機時間とマージ後ランナー飽和を構造的に解消するとともに、単一 PR あたりの `ci.yml` ゲート所要時間自体も短縮する。

## 着手条件と停止条件

### 着手条件
- 直近の `ci.yml` 成功ラン（`47668021523` 等）のジョブ・ステップ別所要時間、および未着手チケット群（`target/repo-kb/tickets.jsonl`）のファイル重複構造を確認済みであること。

### 停止条件
- `ci.yml` で従来実行していたテスト項目（`lint` 4 ターゲット型検査、`platforms.mjs`、全 Rust 統合テスト、全 Node スイート）を 1 件たりとも削減・省略してはならない。
- バッチトレイン PR 規約の追加によって、個別チケットの品質基準（回帰テスト・`docs/language.md` 同期・`_completed/` 移動）やレビュー検出感度を低下させてはならない。

## 現状と計測

- **`ci.yml` ラン `47668021523` のステップ別実測値（合計 22.2 分）**:
  - `build-tests`: `Archive Rust test binaries` **392 秒（6.5 分）**、ジョブ計 **7.0 分**。
  - `rust (1..4)`: `Rust tests` が `1/4` **813 秒（13.6 分）**、`2/4` **517 秒（8.6 分）**、`3/4` **624 秒（10.4 分）**、`4/4` **854 秒（14.2 分）**。`build-tests` との直列和が **22.2 分** でクリティカルパスを形成。
  - `checks (suites)`: `Dev binary`（`cargo build --locked`）**144 秒（2.4 分）** ＋ Node スイート直列実行 **679 秒（11.3 分）** ＝ ジョブ計 **14.5 分**。隔離 CI コンテナ内の直列実行にもかかわらず `node scripts/slot.mjs --` ラッパーが 22 か所に付与され、また `LLVM on Linux` で `apt-get update` が 2 回実行されていた。
- **未着手バックログのファイル競合実態（`target/repo-kb/tickets.jsonl`）**:
  - 未着手 P1 チケット 11 件のうち 7 件が `src/check/builtins.rs`・`src/ownership/call_facts.rs` を共有し、3 件が `src/llvm/emitter_expr.rs` を共有、さらに `F19` と `PR10` が `src/ranges.rs` を共有している。一方、生成文書・台帳（`docs/language.md`, `docs/architecture.md`, `docs/benchmarks.md`, `_features/README.md`, `_perfs/README.md`）はほぼ全チケットに共通記載される見かけ上の競合ホットスポットとなっている。

## 変えてはいけない意味

- コンパイラ・ランタイム・標準ライブラリ・VS Code 拡張機能の動作および生成物は一切変更しない。
- `ci.yml` の検証範囲および `repo-kb` 出力の決定論性（タイムスタンプ・絶対パス非含有）を維持する。

## 仕様

### 前提とする他チケットのインターフェース
- なし。

### 後続に提供するインターフェース
- `node scripts/repo-kb.mjs train [--limit N] [--lanes K] [--exclude ID[,ID...]] [--exclude-file PATH[,PATH...]] [--no-macos] [--open-prs] [--json]`:
  - 未完了かつ強依存がすべて `done` の `todo` チケットから、除外 ID・未完了除外チケットの影響コードファイル・オープン中 PR の対象 ID および変更コードファイルと競合しない候補を優先度順（同一優先度内では重量 `ci:*` ラベル不要のチケット優先）で最大 `limit` 件選定する。
  - 共有生成物・台帳（`DEFERRED_HOTSPOTS`）を親ブランチ一括合成対象として分離したうえで、コードファイル重複およびチケット間依存の連結成分を保持したまま最大 `lanes` 本の互いに素な並列レーンへ荷重均等配分し、必要な `ci:*` ラベルと対象 `suite_*` / `.mjs` テスト一覧を出力する。
- `.github/workflows/ci.yml`:
  - `build-tests` が `nextest-ci-archive` に加えてデバッグコンパイラ `tsuzuri-ci-bin`（`target/debug/tsuzuri`）をアップロードし、`rust (1..8)` の 8 並列スライスと `suites (1..2)` の 2 並列グループが再コンパイルなしで並列実行する。

## 設計

1. **`ci.yml` の並列シャード再編**:
   - `rust` マトリクスを `slice: [1..8], slices: [8]` に倍増し、最長スライス実行時間を約 14.2 分から約 7 分台へ半減させる。
   - `checks` を独立ジョブ `lint`（約 3.1 分）と `build-tests` 依存のマトリクスジョブ `suites (1..2)` に分離する。`suites` は `tsuzuri-ci-bin` を展開（`chmod +x`）して 2.4 分の重複 `cargo build` と Cargo キャッシュ転送を省き、実測時間に基づき `slice 1`（`slot`, `debugger`, `tensor`, `numeric`, `map_set`, `tzroutine` 系：計約 347 秒）と `slice 2`（`e2e`, `decimal/fixed/rational`, `primitives`, `examples`, `control`, `ffi`, `computations`, `json`：計約 332 秒）に均等配分する。
   - `LLVM on Linux` の `apt-get update` を 1 回に統合し、隔離コンテナ内の不要な `node scripts/slot.mjs --` ラッパーを除去する。
2. **`scripts/repo-kb/train.mjs` の実装**:
   - Union-Find によるコードファイル競合グラフ連結成分抽出と弱依存トポロジカル整列（閉路時は選択順位で決定論的に解消）により、異なるレーン間のコードファイル重複ゼロを不変条件として保証する。
   - 完了済み除外チケット（既に `main` 統合済み）は ID のみ除外してファイルをロックせず、未完了の除外チケットおよびオープン PR の変更ファイルのみをロック対象とする。
3. **バッチトレイン運用規約の整合**:
   - `.github/copilot-instructions.md`・`AGENTS.md`・`.github/instructions/ci.instructions.md` に、1 チケット＝1 完結コミットを維持して `--rebase` または `--merge` で統合するバッチトレイン PR（および Stacked Review PR 収束後に `gh pr edit --base main` へ切り替えてから最終 CI トリガーコミットをプッシュする手順）の不変条件を明記する。

## 実装手順

1. **変更**: `.github/workflows/ci.yml`。**内容**: `tsuzuri-ci-bin` 共有、`rust` 8 スライス化、`lint` と `suites (1..2)` 分離、`apt-get update` 1 回化。**確認**: `node tests/platforms.mjs`。
2. **変更**: `scripts/repo-kb/train.mjs`（新規）、`scripts/repo-kb.mjs`、`tests/repo_kb.mjs`。**内容**: `train` サブコマンドと単体テストの実装。**確認**: `node tests/repo_kb.mjs`。
3. **変更**: `AGENTS.md`、`.github/copilot-instructions.md`、`.github/instructions/ci.instructions.md`、`.claude/skills/dev-velocity-audit/SKILL.md`、`_features/README.md`。**内容**: バッチトレイン規約・スライス数の同期および完了記録。**確認**: `node scripts/check-pr-ready.mjs`。

## テスト計画

- `tests/repo_kb.mjs`: 優先度・CI ラベル選好、完了済み除外チケットと未完了除外チケットのファイルロック差異、`openPrs` 競合除外、`--no-macos`、`DEFERRED_HOTSPOTS` 非競合化、実リポジトリでのレーン間コードファイル重複ゼロ不変条件、CLI 引数検証および出力決定論性の単体テスト。
- `node scripts/check-pr-ready.mjs`・`node --test .claude/skills/dev-velocity-audit/scripts/audit-velocity.test.mjs`・PR 上の `ci.yml` 実機全ジョブ通過。

## ドキュメント

- ユーザー向け言語仕様の変更はないため `docs/language.md` および `Tsuzuri-Reference` の更新は不要。開発者・レビュアー向け規約（`AGENTS.md`、`.github/copilot-instructions.md`、`.github/instructions/ci.instructions.md`、`.claude/skills/dev-velocity-audit/SKILL.md`）を更新する。

## 受け入れ条件

- [x] `ci.yml` が `lint`・`build-tests`・`rust (1..8)`・`suites (1..2)` で全既存テスト項目を欠落なく並列実行し、PR 上で全ジョブ通過すること。
- [x] `node scripts/repo-kb.mjs train` が決定論的に動作し、割り当てられた複数レーン間でコードファイルの重複が 0 件であることが `tests/repo_kb.mjs` で検証されていること。
- [x] `.github/copilot-instructions.md` と `AGENTS.md` にバッチトレイン PR（1 チケット＝1 完結コミット、`--rebase` / `--merge` 統合、共有ホットスポット遅延合成）の不変条件が明記されていること。
- [x] `node scripts/check-pr-ready.mjs` が警告ゼロ（`warnings=0`）で通過すること。

## 落とし穴

- Linux 上の `actions/download-artifact` は実行権限ビットを保持しないため、`suites` ジョブでは展開直後に `chmod +x target/debug/tsuzuri` が必須である。
- バッチトレイン PR を `--squash` でマージすると複数チケットが 1 コミットに潰れて `git bisect`・個別 `revert` が不能になるため、バッチトレイン PR では `--rebase` または `--merge` を用い、かつ全コミットメッセージ・PR タイトル・本文から `[skip ci]` を除去して G54（`main` 後続ワークフロー不発）を防ぐ。

## 対象外

- `targets.yml`・`windows.yml`・`vscode.yml` のマトリクス構成変更（既に G49・G65 で整備済み）。

## 決定事項

- **D1（既定案）**: 異なるレーン間のマージ競合を構造的に排除するため、コードファイル競合グラフの連結成分は分割せず同一レーン内にトポロジカル順で直列配置し、生成文書・台帳（`DEFERRED_HOTSPOTS`）のみ親ブランチで一括合成する。
