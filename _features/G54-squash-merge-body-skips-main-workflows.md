# G54: squash マージのコミット本文に `[skip ci]` が残り、`main` のマージ後ワークフローが起動しない

| 項目 | 内容 |
| --- | --- |
| ID | G54 |
| 優先度 | P1（`main` の基準となる CI 結果が欠落する。`windows.yml`・`targets.yml`・`vscode.yml` は PR ではラベルなしで実行されないため、マージ後の実行が唯一の検証である） |
| 規模 | S（リポジトリ設定 1 項目、または `AGENTS.md` の手順 1 行と `scripts/check-pr-ready.mjs` の検査） |
| 依存 | – |
| 後続 | – |
| 関連 | [G50](_completed/G50-pr-review-convergence-and-local-gate.md)（`[skip ci]` 付きコミットでレビューを収束させる手順を導入した） |
| 状態 | todo |
| 起票 | 2026-12-03（PB15 の PR #181 のマージ後、`main` のワークフローを監視して検出） |
| 主な影響ファイル | `AGENTS.md`、`.github/instructions/ci.instructions.md`、`scripts/check-pr-ready.mjs`（検査を追加する場合） |

## 観測

- 2026-12-03 に `main` へ squash マージした 3 件は、push を契機とするワークフローが 1 本も起動しなかった。

  | コミット | PR | 本文中の `[skip ci]` の行数 | `main` の push 実行 |
  | --- | --- | --- | --- |
  | `7f2673ef` | #179（G50） | 0 | 4 本起動 |
  | `8b1be958` | #180（G49） | 0 | 4 本起動 |
  | `42adf7c3` | #181（PB15） | 3 | 起動なし |
  | `897f7716` | #183（TZ16） | 2 | 起動なし |
  | `4ea2176f` | #182（PB23） | 11 | 起動なし |

- `gh run list --commit <SHA>` は、下 3 件に対して空である。
- 3 件の変更は `src/` を含み、`ci.yml`・`windows.yml`・`targets.yml`・`vscode.yml` の `push` の `paths` に該当する。
- 2026-12-03 に `4ea2176f` で 4 本を `workflow_dispatch` で起動して補完した（`ci.yml` 47058555557、`windows.yml` 47058565266、`targets.yml` 47058575219、`vscode.yml` 47058583145）。

## 原因

- リポジトリ設定の `squash_merge_commit_message` が `COMMIT_MESSAGES` である（`gh api repos/tatsuya-midorikawa/Tsuzuri --jq .squash_merge_commit_message`）。squash コミットの本文は、PR の各コミットのメッセージを連結したものになる。
- `AGENTS.md` の CI 節（G50）は、レビュー収束までのコミットに `[skip ci]` を付けることを定める。この文字列が squash コミットの本文に入る。
- GitHub Actions は、push の HEAD コミットのメッセージに `[skip ci]` があると、`push` と `pull_request` を契機とするワークフローを起動しない。本文中の位置は問わない。
- #179・#180 は、マージ時に本文を置換したため該当しなかった。手順に規定がなく、マージする者に依存している。

## 影響

- `AGENTS.md` の検証節は「`main` の最新の `ci.yml` の実行を基準とする」と定める。該当するマージの後は、基準が古いコミットの結果になる。
- `windows.yml`・`targets.yml`・`vscode.yml` は、PR では `ci:*` ラベルがある場合だけ実行される。ラベルなしの PR は、マージ後の実行が Windows・クロスターゲット・VS Code 拡張の唯一の検証である。この実行が欠落すると、退行が次の該当マージまで検出されない。

## 対策の候補

1. リポジトリ設定を `squash_merge_commit_message: PR_BODY`（または `BLANK`）に変更する。マージする者の操作に依存しない。`gh api -X PATCH repos/tatsuya-midorikawa/Tsuzuri -f squash_merge_commit_message=PR_BODY`。PR 本文に `[skip ci]` を書かない規則が必要になる（`PR_BODY` の場合）。
2. `AGENTS.md` の CI 節に、マージの命令を規定する。`gh pr merge <番号> --squash --body "<本文>"` で本文を明示し、`[skip ci]` を含めない。マージ後に `gh run list --commit <SHA>` で起動を確認する。
3. 2 に加えて、マージ後の確認を `scripts/` の検査にする（`main` の HEAD のメッセージに `[skip ci]` があれば失敗する）。

推奨は 1 と 2 の併用である。1 は設定の変更であり、リポジトリの所有者の承認を要する（要承認）。

## 受け入れ条件

- [ ] `[skip ci]` 付きコミットを含む PR を、定めた手順で squash マージし、`main` のコミットの本文に `[skip ci]` が残らない。
- [ ] そのマージで、`paths` に該当するワークフローが `main` で起動する（`gh run list --commit <SHA>` を記録する）。
- [ ] `AGENTS.md` の CI 節と `.github/instructions/ci.instructions.md` が、マージ時の本文の扱いとマージ後の起動確認を定める。
