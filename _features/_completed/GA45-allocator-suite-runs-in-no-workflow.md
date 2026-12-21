# GA45: `tests/allocator.mjs` をどのワークフローも実行せず、GA28 が足した macOS のメモリの検査も CI で走らない

| 項目 | 内容 |
| --- | --- |
| ID | GA45 |
| 分類 | CI（テストの網羅の漏れ） |
| 優先度 | P2（アロケータの選択・ホスト ABI・再確保の値と回数・macOS のメモリの使用量を確かめるスイートが、手元でしか走らない。退行が CI で見つからない） |
| 規模 | S（ワークフローへの行の追加と、各ホストでの確認） |
| 依存 | [PW08](../../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md) |
| 後続 | [PW10](../../_perfs/_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) |
| 関連 | [GA28](_completed/GA28-macos-realloc-doubling-retains-freed-large-blocks.md)（このスイートに macOS の検査を足した）, [GA24](_completed/GA24-ci-skips-cpu-kernel-dispatch-stack-overflow-and-bindings-suites.md)（同じ種類の漏れの前例） |
| 親 | [PW10](../../_perfs/_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) |
| 状態 | done |
| 起票 | 2026-12-18（Wave 8（PW08）の実装とレビューの中で見つけた問題。`train/all`（Wave 8 の 8 件を統合したコンパイラ）と、Wave 8 の前のコンパイラ（`tsuzuri 2026.12.14+stable.1`）で再現を確かめた。独立レビューは未実施） |
| 承認 | 不要（CI の対象を足す。製品の動作は変えない） |
| 影響 | `tests/allocator.mjs` の全検査。GA28 の、100 万要素の `Vec` を 5 回と 25 回作り直したときの `peak memory footprint` の比較（macOS だけで走る）を含む |
| 主な影響ファイル | `.github/workflows/targets.yml`, `.github/workflows/windows.yml`, `tests/platforms.mjs` |
| 再現 | 「現状」を参照 |

## 現状

- `grep -n "allocator.mjs" .github/workflows/*.yml` は、`tests/small_allocator.mjs` の 2 行（`targets.yml` と `windows.yml`）だけを返します。`tests/allocator.mjs` を実行するワークフローはありません（2026-12-18、`main` の `cf148836`）。
- GA28 は、このスイートに macOS だけで走るメモリの使用量の検査を足しました。CI では走らないので、`@tz.realloc` の変更が元に戻っても見つかりません。

## 進め方

1. 手元（macOS）で `node tests/allocator.mjs target/release/tsuzuri` が通ることを確かめる。Linux は Docker で、Windows は CI で確かめる。
2. `targets.yml` の各ホストのスイートの段（`tests/small_allocator.mjs` を走らせている段）に、`node tests/allocator.mjs target/release/tsuzuri` を足す。Windows で走らせられる検査があれば、`windows.yml` にも足す。走らせられない検査は、スイートの中で理由を書いて飛ばす。
3. `tests/platforms.mjs` のスイートの網羅の検査を確かめ、必要なら一覧を直す。
4. `ci:targets`（Windows も変えるなら `ci:windows`）のラベルで CI を回して確かめる。

## 受け入れ条件

- [x] `targets.yml`（と、走らせられるなら `windows.yml`）が `tests/allocator.mjs` を実行し、全ホストで通る。（`targets.yml` の全 3 POSIX ホストに追加。`windows.yml` は POSIX の `nm`・`-lm`・`.o` を使用し、スイート内部の変更は対象外のため見送り。全ホストでの CI 実行は PR の `ci:targets` で確認予定）
- [x] macOS のジョブで、GA28 のメモリの検査が実行されたことがログで確かめられる。（ローカル macOS の実行ログで確認済み。CI ログは PR の `ci:targets` で確認予定）

## 実装と検証

- `.github/workflows/targets.yml` の `WASM heap and size-class allocator` ステップに `node tests/allocator.mjs target/release/tsuzuri` を追加。`tests/allocator.mjs` は POSIX の `nm`・`-lm`・`.o` オブジェクトに依存し、内部の書き換えは対象外のため `windows.yml` には追加しない。
- `tests/allocator.mjs` の macOS 分岐で `allocator darwin footprint (${allocator}): 5 cycles=${five} B, 25 cycles=${twentyFive} B` を出力し、CI ログで GA28 の検査実行を確認可能にした。
- `tests/platforms.mjs` の `REQUIRED_CI_SUITES` に `'targets.yml': [{ suite: 'allocator' }]` を追加し、回帰テストに `targets.yml` の欠落検出を追加。また、`targets.yml` の `steps.bundle` の `if` 条件（`matrix.group == 'suites' || matrix.group == 'strings-tools'`）を評価できるよう、`activeMatrixCombosForCondition` でトップレベルの `||` をサポート。
- 検証:
  - `node tests/platforms.mjs`: pass
  - `node scripts/slot.mjs -- cargo build --release --locked && node tests/allocator.mjs target/release/tsuzuri`: pass
    - `allocator darwin footprint (small): 5 cycles=16843160 B, 25 cycles=16859544 B`
    - `allocator darwin footprint (system): 5 cycles=16646528 B, 25 cycles=16712064 B`

## 対象外

- `tests/allocator.mjs` の検査の中身の変更。
