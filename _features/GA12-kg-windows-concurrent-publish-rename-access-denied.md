# GA12: Windows CI で `kg::concurrent_publish_stress_preserves_valid_graph` が並行読取中の `rename` 拒否（`os error 5`）で断続的に失敗する

| 項目 | 内容 |
| --- | --- |
| ID | GA12 |
| 優先度 | P3（`Windows MSVC (win32-x64, tests-1)` で変更と無関係に断続的に失敗し、ジョブ再実行が必要になる） |
| 規模 | S（`src/kg/write.rs` の `rename_with_retry` バックオフ上限および Windows NTFS ディレクトリ置換時の競合リトライ条件を見直し） |
| 依存 | – |
| 後続 | – |
| 関連 | [PB35](../_perfs/_completed/PB35-kg-differential-publish-and-memory-decoupling.md)（`PublishLock` とステージング置換を導入したチケット） |
| 状態 | todo |
| 起票 | 2026-12-13（バッチトレイン 18（PR #302）の CI 検証 run `48976843585` で発生を確認したため分離起票） |
| 承認 | 不要（Windows NTFS 上の並行読取ハンドル保持に対するステージング置換リトライ耐性の改善） |
| 主な影響ファイル | `src/kg/write.rs`, `tests/kg.rs` |

## 現状

- `tests/kg.rs:1700` の `kg::concurrent_publish_stress_preserves_valid_graph`（6 スレッド × 10 ステップの `publish` と 2 スレッドの連続 `KgData::open` / `read_all` を同時実行）が、Windows x64 CI で `cannot replace '...\\kg': Access is denied. (os error 5)` により断続的に失敗する。
- 確認された発生記録:
  - PR #302（`8617bc89`、`Windows MSVC` run `48976843585`、job `150640166431` `win32-x64, tests-1`）:
    `writer 1 step 0 failed` / `writer 4 step 0 failed`: `E2001` `cannot replace 'D:\a\Tsuzuri\Tsuzuri\target\tmp\kg-publish-stress-...\kg': Access is denied. (os error 5)`（同一コミットの `--failed` 再実行 job `150663572077` では通過）。
- 原因の見立て:
  - Windows NTFS では、読取スレッド（`KgData::open` / `read_all`）が `kg/` 配下のファイルハンドルを開いている瞬間やディレクトリ走査中に親ディレクトリ `kg` を `std::fs::rename(output, &previous)` しようとすると `ERROR_ACCESS_DENIED (5)` が返ることがある。
  - 現行の `src/kg/write.rs` の `rename_with_retry` は 5 ms × 3 回（合計約 15 ms）しかリトライしないため、CI ランナーのスケジューリング遅延と連続読取ループが重なると 15 ms 以内に読取ハンドルが解放されず `E2001` で失敗する。

## 進め方

1. `src/kg/write.rs` の `rename_with_retry` における Windows 向けリトライ回数・指数バックオフ上限（例: 最大数百 ms〜1 s 程度、および `SHARING_VIOLATION (32)` を含む一時競合コード）を見直す。
2. Windows 実機・CI 上で `kg::concurrent_publish_stress_preserves_valid_graph` を反復実行し、並行読取下でも `E2001` が発生しないことを確認する。

## 受け入れ条件

- [ ] Windows CI（`win32-x64`・`win32-arm64`）で `kg::concurrent_publish_stress_preserves_valid_graph` が並行読取との `Access is denied (os error 5)` 競合で失敗しない。
- [ ] 本物の権限不足（書き込み不可ディレクトリ等）で無制限にハングせず、有界時間内に `E2001` を返す。

## 対象外

- Unix 系 OS におけるアトミック `rename(2)` の挙動変更。
