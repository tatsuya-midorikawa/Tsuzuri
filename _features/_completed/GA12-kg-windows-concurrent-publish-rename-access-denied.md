# GA12: Windows CI で `kg::concurrent_publish_stress_preserves_valid_graph` が並行読取中の `rename` 拒否（`os error 5`）で断続的に失敗する

| 項目 | 内容 |
| --- | --- |
| ID | GA12 |
| 優先度 | P3（`Windows MSVC (win32-x64, tests-1)` で変更と無関係に断続的に失敗し、ジョブ再実行が必要になる） |
| 規模 | S（`src/kg/write.rs` の `rename_with_retry` バックオフ上限および Windows NTFS ディレクトリ置換時の競合リトライ条件を見直し） |
| 依存 | – |
| 後続 | – |
| 関連 | [PB35](../../_perfs/_completed/PB35-kg-differential-publish-and-memory-decoupling.md)（`PublishLock` とステージング置換を導入したチケット）, [GA13](../GA13-kg-staged-publish-drops-previous-graph-after-failed-attempts.md)（実装中に見つけた `publish_staged` の既存の不具合） |
| 状態 | done（2026-12-13。`src/kg/write.rs` の `rename_with_retry` は、Windows で `ERROR_ACCESS_DENIED`（5）と `ERROR_SHARING_VIOLATION`（32）を 2 ms から倍々に最大 25 ms の間隔で最長 2 秒（`RENAME_RETRY_LIMIT`）再試行する。手元の Windows 11 での反復実行の失敗は、変更前の 30 回中 24 回・同時 8 プロセスで 40 回中 40 回から、30 回中 0 回・40 回中 0 回・同時 16 プロセスで 128 回中 0 回になった。開いたままのハンドルに対して有界時間で `E2001` を返す回帰テスト `kg::publish_reports_a_directory_rename_that_stays_denied` を追加） |
| 起票 | 2026-12-13（バッチトレイン 18（PR #302）の CI 検証 run `48976843585` で発生を確認したため分離起票） |
| 承認 | 不要（Windows NTFS 上の並行読取ハンドル保持に対するステージング置換リトライ耐性の改善） |
| 主な影響ファイル | `src/kg/write.rs`, `tests/kg.rs` |

## 現状

- `tests/kg.rs:1700` の `kg::concurrent_publish_stress_preserves_valid_graph`（6 スレッド × 10 ステップの `publish` と 2 スレッドの連続 `KgData::open` / `read_all` を同時実行）が、Windows x64 CI で `cannot replace '...\\kg': Access is denied. (os error 5)` により断続的に失敗する。
- 確認された発生記録:
  - PR #302（`8617bc89`、`Windows MSVC` run `48976843585`、job `150640166431` `win32-x64, tests-1`）:
    `writer 1 step 0 failed` / `writer 4 step 0 failed`: `E2001` `cannot replace 'D:\a\Tsuzuri\Tsuzuri\target\tmp\kg-publish-stress-...\kg': Access is denied. (os error 5)`（同一コミットの `--failed` 再実行 job `150663572077` では通過）。
  - `main` の `5e738586`（`Windows MSVC` run `48985701777`、job `150668556915` `win32-x64, tests-1`。実装時に確認）:
    `writer 1 step 0 failed` / `writer 5 step 0 failed`: 同じ `E2001` `cannot replace '...\kg': Access is denied. (os error 5)`。
- 原因の見立て:
  - Windows NTFS では、読取スレッド（`KgData::open` / `read_all`）が `kg/` 配下のファイルハンドルを開いている瞬間やディレクトリ走査中に親ディレクトリ `kg` を `std::fs::rename(output, &previous)` しようとすると `ERROR_ACCESS_DENIED (5)` が返ることがある。
  - 現行の `src/kg/write.rs` の `rename_with_retry` は 5 ms × 3 回（合計約 15 ms）しかリトライしないため、CI ランナーのスケジューリング遅延と連続読取ループが重なると 15 ms 以内に読取ハンドルが解放されず `E2001` で失敗する。

## 進め方

1. `src/kg/write.rs` の `rename_with_retry` における Windows 向けリトライ回数・指数バックオフ上限（例: 最大数百 ms〜1 s 程度、および `SHARING_VIOLATION (32)` を含む一時競合コード）を見直す。
2. Windows 実機・CI 上で `kg::concurrent_publish_stress_preserves_valid_graph` を反復実行し、並行読取下でも `E2001` が発生しないことを確認する。

## 受け入れ条件

- [x] Windows CI（`win32-x64`・`win32-arm64`）で `kg::concurrent_publish_stress_preserves_valid_graph` が並行読取との `Access is denied (os error 5)` 競合で失敗しない。
- [x] 本物の権限不足（書き込み不可ディレクトリ等）で無制限にハングせず、有界時間内に `E2001` を返す。

## 対象外

- Unix 系 OS におけるアトミック `rename(2)` の挙動変更。

## 実装と検証（2026-12-13）

- 実装（手順 1）: `src/kg/write.rs` の `rename_with_retry` は、Windows で `rename` が `ERROR_ACCESS_DENIED`（5）か `ERROR_SHARING_VIOLATION`（32）で失敗したとき、2 ms から倍々に最大 25 ms の間隔（同じファイルの `acquire_blocking` と同じ形）で、最初の失敗から `RENAME_RETRY_LIMIT`（2 秒）が過ぎるまで再試行する。ほかのエラーと Unix の経路は変えていない。変更前は `ErrorKind::PermissionDenied`（5 だけ）を 5 ms × 3 回（約 15 ms）再試行し、32 は std が `Uncategorized` に分類するため再試行していなかった。`LOCK_WAIT_LIMIT` の説明に、待っているライタの前のライタが `rename` を再試行する余地を含むことを書き足した。
- Windows の挙動の確認（Windows 11 Pro 10.0.26300、NTFS、`rustc` で作った小さな検査プログラム）:
  - ディレクトリの下のファイル（入れ子を含む）を開いたハンドルがあると、`FILE_SHARE_DELETE` 付き（std の既定）でも、ディレクトリの `rename` は `ERROR_ACCESS_DENIED`（5、`PermissionDenied`）で失敗する。
  - ディレクトリ自体を `FILE_SHARE_DELETE` なしで開いたハンドルがあると、`ERROR_SHARING_VIOLATION`（32、`Uncategorized`）で失敗する。
  - `read_dir` の反復子は `rename` を妨げない。開いているファイルへのファイルの置換（in-place 更新の経路）は成功する。ハンドルを閉じれば、ディレクトリの `rename` は成功する。
- 上限を 2 秒にした理由（チケットの例「最大数百 ms〜1 s 程度」から外れた判断）: 再試行とロック待ちにかかった時間を一時的な計測コード（コミットには含めない）で測った。手元の機械（16 論理コア、Microsoft Defender のリアルタイム保護が有効）で、検査のプロセスを同時に 8 個（busy なスレッドがコアの約 4 倍）実行したときは、再試行した `rename` の最大が 682 ms で、上限 1 秒でも失敗しなかった。同時に 16 個（約 8 倍）では、上限 1 秒で 128 回中 2 回と 6 回失敗した（失敗はすべて上限切れの `os error 5`）。上限 2 秒では、同時 16 個の 128 回 × 2 がすべて通り、再試行の最大は 1,272 ms だった。`acquire_blocking` のロック待ちの最大は、同時 16 個で上限 1 秒が 8,895 ms、上限 2 秒が 8,337 ms（どちらもタイムアウト 0）、同時 8 個で上限 2 秒が 2,965 ms だった。ロック待ちの長さは上限の長さに依らず、`LOCK_WAIT_LIMIT`（10 秒）の内に収まった。
- 反復実行（手順 2）: `kg::concurrent_publish_stress_preserves_valid_graph` を dev profile のテストバイナリで直接実行した。

  | 版 | 1 個ずつ | 同時 8 個 | 同時 16 個 |
  | --- | --- | --- | --- |
  | 変更前（`0e2256d1`） | 30 回中 24 回失敗 | 40 回中 40 回失敗 | – |
  | 上限 1 秒（計測版） | 20 回中 0 回 | 40 回中 0 回 | 128 回中 2 回、128 回中 6 回 |
  | 上限 2 秒（計測版） | – | 40 回中 0 回 | 128 回中 0 回（2 回実施） |
  | 上限 2 秒（コミットの版） | 30 回中 0 回 | 40 回中 0 回 | 128 回中 0 回 |

  変更前の失敗は、すべて `writer N step M failed` の `E2001` `cannot replace '...\kg': Access is denied. (os error 5)` だった。手元の失敗率は CI（変更前でもほとんどの回が通る）より大幅に高い。Defender が書き出したファイルを走査することが影響していると見られるが、確かめてはいない。
- 受け入れ条件 2: `tests/kg.rs` に Windows だけの `kg::publish_reports_a_directory_rename_that_stays_denied` を足した。公開済みの `kg/` に対して、(1) `kg/nodes.jsonl` を読み手と同じ `File::open` で開いたハンドル（`ERROR_ACCESS_DENIED`）、(2) `kg` 自体を `FILE_SHARE_DELETE` なしで開いたハンドル（`ERROR_SHARING_VIOLATION`）をそれぞれ持ったまま `publish_with(..., false)` を呼ぶ（`reuse = false` で in-place 更新を飛ばす。in-place 更新はディレクトリを `rename` しない）。`E2001`（`cannot replace`）が返ること、呼び出しに 1 秒以上かかったこと、マーカーとファイルが元のままであること、親ディレクトリに `.tsuzuri-` で始まる残骸がないこと、ハンドルを閉じた後の同じ公開が成功することを確かめる。ハンドルは `publish_with` が返った後に閉じるので、再試行は上限でしか終わらない。上限のない再試行ならこの検査は返らず、1 秒の下限は遅い機械でも破れない（速さの閾値ではない）。変更前のコードは (1) を約 15 ms で、(2) を再試行なしで諦めるので、この検査は変更前のコードでは失敗する。受け入れ条件 1 の根拠は、上の反復実行と PR の Windows CI（`ci:windows`）である。
- 検証（Windows 11 x64、MSVC、dev profile）:
  - `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --lib --bins -- -D warnings`: 通過。
  - `cargo nextest run --locked --test suite_tooling kg::`: 43/43 通過（新しい検査（4.2 秒）と `kg::concurrent_publish_stress_preserves_valid_graph` を含む）。
  - `cargo nextest run --locked --workspace --no-fail-fast`: 4,476 件すべて通過（4 件 skip）。
  - 新しい検査が変更を戻したときに失敗することの確認: `rename_with_retry` を変更前の本体に戻すと `file: the rename was given up after 25.1086ms` で、再試行する番号から 32 を除くと `directory: the rename was given up after 2.5984ms` で失敗した。
- 文書: `docs/architecture/02-build-cache-and-platform.md` の知識グラフの書き出しの段落に、Windows の 2 つのエラーが起きる条件、再試行の間隔と上限、公開ロックとの関係を書いた。同じ段落のロックファイル名を、実装の `.tsuzuri-kg-publish.lock`（固定名）に直した（`.tsuzuri-kg-lock-<hash>` のまま古くなっていた）。利用者に見える仕様は変わらないので、`docs/language.md` と Tsuzuri-Reference は変更していない。
- 実装中に見つけた既存の不具合: `publish_staged` が `next → output` の `PermissionDenied` などによる失敗で試行をやり直した後に失敗すると（試行が尽きたとき、後の試行でのほかの種類のエラーなど）、退避した公開中の知識グラフを戻さずに一時ディレクトリごと削除する。GA12 の受け入れ条件の外で、回帰テストに失敗の注入が要るため、[GA13](../GA13-kg-staged-publish-drops-previous-graph-after-failed-attempts.md) として起票した。
- 自己レビュー（`.github/copilot-instructions.md` の 7 観点を 4 つの観点に分けた並列のレビューと、指摘の反証）で直したこと: 新しい検査に `ERROR_SHARING_VIOLATION` の場合と 1 秒の下限を足し、変更を戻すと決定的に失敗するようにした。`RENAME_RETRY_LIMIT`・`LOCK_WAIT_LIMIT` の説明と設計文書の「上限はロック待ちの上限より十分小さい」という書き方は、1 回の `rename` の上限であって 1 回の公開がロックを持つ時間の上限ではないので、ロックを待つライタも再試行の間待つこと、解消しない拒否では再試行する `rename` ごとに上限まで待つことを書く形に直した。GA13 の説明を、試行をやり直した後のどの失敗の出口でも起きる形に直した。
- 変更したファイル: `src/kg/write.rs`、`tests/kg.rs`、`docs/architecture/02-build-cache-and-platform.md`、このチケット（`_completed/` へ移動）、`_features/GA13-kg-staged-publish-drops-previous-graph-after-failed-attempts.md`（新規）。
