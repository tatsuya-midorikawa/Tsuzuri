# G54: squash マージのコミット本文に `[skip ci]` が残り、`main` のマージ後ワークフローが起動しない

| 項目 | 内容 |
| --- | --- |
| ID | G54 |
| 優先度 | P1（`main` の基準となる CI 結果が欠落する。`windows.yml`・`targets.yml`・`vscode.yml` は PR ではラベルなしで実行されないため、マージ後の実行が唯一の検証である） |
| 規模 | S（リポジトリ設定 2 項目、`AGENTS.md` の手順 1 項目と `.github/instructions/ci.instructions.md` の 1 文） |
| 依存 | – |
| 後続 | – |
| 関連 | [G50](G50-pr-review-convergence-and-local-gate.md)（`[skip ci]` 付きコミットでレビューを収束させる手順を導入した） |
| 状態 | done（2026-12-03。リポジトリ設定を `PR_TITLE`・`PR_BODY` に変更し、`AGENTS.md` の CI 節に手順 5 を追加） |
| 起票 | 2026-12-03（PB15 の PR #181 のマージ後、`main` のワークフローを監視して検出） |
| 主な影響ファイル | `AGENTS.md`、`.github/instructions/ci.instructions.md` |

## 観測

- 2026-12-03 に `main` へ squash マージした PR のうち、squash コミットのメッセージに `[skip ci]` が残った 6 件は、push を契機とするワークフローが 1 本も起動しなかった。残らなかった 4 件は起動した。

  | コミット | PR | squash コミットの `[skip ci]` の行数 | `main` の push 実行 |
  | --- | --- | --- | --- |
  | `7f2673ef` | #179（G50。`[skip ci]` 付きコミット 4 件） | 0 | 4 本起動 |
  | `8b1be958` | #180（G49。同 1 件） | 0 | 4 本起動 |
  | `42adf7c3` | #181（PB15） | 3 | 起動なし |
  | `897f7716` | #183（TZ16） | 2 | 起動なし |
  | `4ea2176f` | #182（PB23） | 11 | 起動なし |
  | `3f5cbb04` | #185（W44） | 3 | 起動なし |
  | `87922a57` | #184（PB16） | 9 | 起動なし |
  | `a0f67915` | #188（G55。同 2 件） | 0 | 2 本起動 |
  | `4718056f` | #186（W38） | 4 | 起動なし |
  | `28a40cb6` | #189（W43。同 2 件） | 0 | 4 本起動 |

- `gh run list --commit <SHA>` は、「起動なし」の 6 件に対して push の実行を返さない。
- 「起動なし」の 6 件は `src/` を変更しており、`ci.yml`・`windows.yml`・`targets.yml`・`vscode.yml` の `push` の `paths` に該当する。
- 欠落した実行は、`4ea2176f` で 4 本を `workflow_dispatch` で起動して補完した（`ci.yml` 47058555557、`windows.yml` 47058565266、`targets.yml` 47058575219、`vscode.yml` 47058583145）。`87922a57` の `vscode.yml`（47075190740）も同じ方法で起動された。

## 原因

- リポジトリ設定の `squash_merge_commit_message` が `COMMIT_MESSAGES` であった（2026-12-03 に変更。「実装と検証」を参照。`gh api repos/tatsuya-midorikawa/Tsuzuri --jq .squash_merge_commit_message`）。squash コミットの本文は、PR の各コミットのメッセージを連結したものになる。
- `AGENTS.md` の CI 節（G50）は、レビュー収束までのコミットに `[skip ci]` を付けることを定める。この文字列が squash コミットの本文に入る。
- GitHub Actions は、push の HEAD コミットのメッセージに `[skip ci]` があると、`push` と `pull_request` を契機とするワークフローを起動しない。本文中の位置は問わない。
- 起動した 4 件は、マージ時に本文を置換していた。手順に規定がなく、マージする者に依存していた。

## 影響

- `AGENTS.md` の検証節は「`main` の最新の `ci.yml` の実行を基準とする」と定める。該当するマージの後は、基準が古いコミットの結果になる。
- `windows.yml`・`targets.yml`・`vscode.yml` は、PR では `ci:*` ラベルがある場合だけ実行される。ラベルなしの PR は、マージ後の実行が Windows・クロスターゲット・VS Code 拡張の唯一の検証である。この実行が欠落すると、退行が次の該当マージまで検出されない。

## 対策の候補

1. リポジトリ設定を `squash_merge_commit_title: PR_TITLE`、`squash_merge_commit_message: PR_BODY` に変更する。マージする者の操作に依存しない。GitHub は題名と本文の設定の組を制限しており、`PR_BODY` は `PR_TITLE` との組でだけ指定できる。PR の題名と説明文に `[skip ci]` を書かない規則が必要になる。
2. `AGENTS.md` の CI 節に、マージの命令を規定する。本文を明示し、`[skip ci]` を含めない。マージ後に `gh run list --commit <SHA>` で起動を確認する。

## 実装と検証（2026-12-03）

- 候補 1 と候補 2 の両方を実施した。
- 候補 2（PR #187）: `AGENTS.md` の CI 節に手順 5 を追加し、`.github/instructions/ci.instructions.md` の「Which workflow runs when」の項に参照を追加した。#187 の時点の手順 5 は、`--subject`・`--body` でメッセージを明示する内容であった。
- 候補 1（PR #187 のマージ後）: リポジトリの所有者が設定を変更した。

  ```
  gh api -X PATCH repos/tatsuya-midorikawa/Tsuzuri -f squash_merge_commit_title=PR_TITLE -f squash_merge_commit_message=PR_BODY
  ```

  `gh api repos/tatsuya-midorikawa/Tsuzuri --jq '[.squash_merge_commit_title,.squash_merge_commit_message]'` は `PR_TITLE`・`PR_BODY` を返す。squash コミットのメッセージは PR の題名と説明文になり、コミットのメッセージの `[skip ci]` は `main` に入らない。
- 設定の変更に合わせて、手順 5 を改めた（PR #192）。`gh pr merge <番号> --squash` でマージし、PR の題名と説明文、および `--subject`・`--body` で渡すメッセージに `[skip ci]` を書かない。マージ後の `gh run list --commit <sha>` による起動確認と、起動していない場合の `gh workflow run <file> --ref main` は変えていない。
- 検査スクリプトは追加していない。`scripts/check-pr-ready.mjs` は PR 作成前の検査であり、マージ時のメッセージを読めない。マージ後の確認は手順 5 の `gh run list --commit <sha>` の 1 命令である。

## 受け入れ条件

- [x] `[skip ci]` 付きコミットを含む PR を、定めた手順で squash マージし、`main` のコミットの本文に `[skip ci]` が残らない。#189（`[skip ci]` 付きコミット 2 件）は本文を明示してマージされ、`28a40cb6` のメッセージに `[skip ci]` はない。#187 も本文を明示してマージし、`85534f79` のメッセージに `[skip ci]` はない。設定の変更後は、#192（`[skip ci]` 付きコミット 1 件）を `gh pr merge 192 --squash` だけでマージして確認する。
- [x] そのマージで、`paths` に該当するワークフローが `main` で起動する。`gh run list --commit 28a40cb6` は push の実行 4 本（`ci.yml`・`windows.yml`・`targets.yml`・`vscode.yml`）を返す。
- [x] `AGENTS.md` の CI 節と `.github/instructions/ci.instructions.md` が、マージ時の本文の扱いとマージ後の起動確認を定める。
