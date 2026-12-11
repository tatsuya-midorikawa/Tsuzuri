# G97: `File.close` が、読み取りが終わらない通常ファイル（`/proc/kmsg`、応答しない NFS など）で、戻らないことがある

| 項目 | 内容 |
| --- | --- |
| ID | G97 |
| 優先度 | P3（別のスレッドが、終わらない読み取りの中にいるファイルを閉じる場合に限る。G82 より前は、`close` はすぐに成功を返していた） |
| 規模 | S（分類の見直しか、文書への制限の記載。どちらにするかの判断を含む） |
| 依存 | [G82](G82-close-returns-before-deferred-descriptor-close.md) |
| 後続 | – |
| 関連 | [G79](G79-file-handle-resolve-then-use-race-on-concurrent-close.md) |
| 状態 | done |
| 起票 | 2026-12-10（バッチトレイン 13 の G82 の独立レビューで指摘。G82 の決定 D3「通常ファイルだけ待つ」の範囲の外の場合なので、分離して起票） |
| 承認 | 要（待つ対象の分類を変えると、`File.close` が待つ場合と待たない場合の境界が変わる）。バッチトレイン 14 で候補 (a)（分類を変更せず契約上の制限として文書に明記）を採用 |
| 主な影響ファイル | `docs/language/02-io-trap-debug-test.md`（`src/runtime/os.c`, `src/runtime/os-windows.h`, `tests/os_runtime.c` は検証のみ・変更なし） |

## 現状

- G82 の後、`File.close` は、通常ファイル（POSIX は `open` の時点の `fstat` の `S_ISREG`、Windows は `GetFileType == FILE_TYPE_DISK`）では、進行中の読み書きの終了を待ってから記述子を閉じる。文書は「通常ファイルの読み書きは終わる」を前提にしている。
- `S_ISREG` が真でも、読み取りが終わらないファイルがある（コードの読解と、OS の動作の知識による。実行では確かめていない）: Linux の `/proc/kmsg`、tracefs の `trace_pipe`、応答しない FUSE・NFS のファイル。Windows の `FILE_TYPE_DISK` でも、応答しないネットワーク共有のファイルは同じである。
- そのため、あるスレッドがそのファイルの読み取りの中にいる間、別のスレッドの `File.close` は戻らない。G82 より前は、`close` は成功を返し、記述子は読み取りの終了の後に閉じていた。

## 進め方

1. Linux で、`/proc/kmsg`（権限が要る）か、読み取りが終わらない FUSE のファイルで再現できるかを確かめ、記録する。
2. 扱いを決める。候補: (a) 文書に制限として書く（「読み取りが終わらないファイルでは、`close` も終わらない」）。(b) 待つ時間に上限を設け、超えたら G79 の形（成功を返し、最後の使用者が閉じる）へ戻す。上限は時間に依存する動作を足すので、採る場合は理由を記録する。
3. 決めた扱いを、文書と `Tsuzuri-Reference` の `File.close` の契約に書く。

## 受け入れ条件

- [x] 再現の結果（再現できなかった場合は、その条件）を、このチケットに記録している。
- [x] `docs/language.md` と `Tsuzuri-Reference` の `File.close` の記述が、決めた扱いと一致している。（章の原稿 `docs/language/02-io-trap-debug-test.md` を更新した。生成物 `docs/language.md` の再生成と `Tsuzuri-Reference` の `docs/stdlib/sys/file.md` への反映はバッチトレイン統合で行う）

## 対象外

- パイプ・FIFO・端末・デバイスの `close`（G82 の決定 D3 のとおり、待たない）。

## 調査・決定・検証（2026-12-11）

### 手順 1: 確認条件とコード検証

- 作業環境は `darwin-arm64`（macOS）であり、Linux カーネル固有の `/proc/kmsg`（特権が必要）や tracefs の `trace_pipe`、および応答しない FUSE・NFS・Windows ネットワーク共有の実機マウントが存在しないため、OS 上での実機再現は実施していない。
- `src/runtime/os.c` と `src/runtime/os-windows.h` の実装を検証して機構を確認した。
  - POSIX（`src/runtime/os.c`）: `tz_os_open_now` が `open` 直後の `fstat` で `file->regular = S_ISREG(information.st_mode)` を記録し、`tz_os_close_now` は `file->uses != 0 && file->regular` のとき `file->generation = 0` でハンドルを無効化した後、`file->uses == 1` になるまで期限なしで `pthread_cond_wait(&tz_os_file_idle, &tz_os_files_lock)` を繰り返す。
  - Windows（`src/runtime/os-windows.h`）: `tz_os_open_now` が `GetFileType(os_handle) == FILE_TYPE_DISK` を `file->regular` に記録し、`tz_os_close_now` は `file->uses != 0 && file->regular` のとき `SleepConditionVariableSRW(&tz_os_file_idle, &tz_os_files_lock, INFINITE, 0)` で待機する。
  - いずれも `tsuzuri_os_close` は `TZ_BLOCKING_ENTER`／`TZ_BLOCKING_EXIT` 区間内で実行されるため待機中に tzroutine の P は解放されるが、`file->regular` が真である対象への `read`／`write` システムコールがカーネルから戻らない限り（`tests/os_runtime.c` の `close_behind` がシステムコール停止中の不完了を検証している構造と同一）、`File.close` は戻らない。

### 手順 2: 設計判断 — 候補 (a) の採用

- 候補 **(a)** を採用し、ランタイムの分類（POSIX `S_ISREG`、Windows `FILE_TYPE_DISK`）は変更せず、「OS が通常ファイルに分類する特殊ファイルや応答しないネットワーク共有・FUSE 等で読み書きが終了しない場合、別スレッド・tzroutine からの `File.close` もその終了まで待機し戻らない」ことを契約上の制限として明記する。
- 候補 (b)（待機時間に上限を設け、超過時に遅延クローズへ戻す）を採らない理由: 時間依存の境界を導入すると、高負荷環境や低速ストレージでの通常の読み書きでも上限超過時に記述子（Win32 ハンドル）が開いたまま `File.close` が成功を返し、G82 で解消した直後の排他オープン失敗（`ERROR_SHARING_VIOLATION` 等）や実行タイミング依存の非決定的挙動を招くためである。
- ファイルシステム種別（`statfs` 等）による一律除外を採らない理由: `/proc`・FUSE・NFS 上の通常のファイルの大半は有限時間で読み書きが完了し G82 の同期クローズ保証が有効に働く一方、オープン時のファイルシステム種別だけでは読み書きが終了するファイルと終了しない特殊ファイル・障害状態を識別できないためである。

### 手順 3: 文書の更新

- `docs/language/02-io-trap-debug-test.md` の `File.close` の記述に、通常ファイルの分類基準（POSIX `S_ISREG`、Windows `FILE_TYPE_DISK`）と、OS が通常ファイルに分類する特殊ファイル（Linux の `/proc/kmsg`、tracefs の `trace_pipe` 等）や応答しないネットワーク共有・FUSE 上のファイルで読み書きが終了しない場合は別スレッド・別 tzroutine からの `File.close` もその終了まで待機し戻らない制限（G97）を明記した。
- 生成物 `docs/language.md` の再生成および `Tsuzuri-Reference`（`docs/stdlib/sys/file.md`）への同期はバッチトレイン統合（Phase 2）で実施する。
