# G97: `File.close` が、読み取りが終わらない通常ファイル（`/proc/kmsg`、応答しない NFS など）で、戻らないことがある

| 項目 | 内容 |
| --- | --- |
| ID | G97 |
| 優先度 | P3（別のスレッドが、終わらない読み取りの中にいるファイルを閉じる場合に限る。G82 より前は、`close` はすぐに成功を返していた） |
| 規模 | S（分類の見直しか、文書への制限の記載。どちらにするかの判断を含む） |
| 依存 | [G82](_completed/G82-close-returns-before-deferred-descriptor-close.md) |
| 後続 | – |
| 関連 | [G79](_completed/G79-file-handle-resolve-then-use-race-on-concurrent-close.md) |
| 状態 | todo |
| 起票 | 2026-12-10（バッチトレイン 13 の G82 の独立レビューで指摘。G82 の決定 D3「通常ファイルだけ待つ」の範囲の外の場合なので、分離して起票） |
| 承認 | 要（待つ対象の分類を変えると、`File.close` が待つ場合と待たない場合の境界が変わる） |
| 主な影響ファイル | `src/runtime/os.c`, `src/runtime/os-windows.h`, `tests/os_runtime.c`, `docs/language/02-io-trap-debug-test.md` |

## 現状

- G82 の後、`File.close` は、通常ファイル（POSIX は `open` の時点の `fstat` の `S_ISREG`、Windows は `GetFileType == FILE_TYPE_DISK`）では、進行中の読み書きの終了を待ってから記述子を閉じる。文書は「通常ファイルの読み書きは終わる」を前提にしている。
- `S_ISREG` が真でも、読み取りが終わらないファイルがある（コードの読解と、OS の動作の知識による。実行では確かめていない）: Linux の `/proc/kmsg`、tracefs の `trace_pipe`、応答しない FUSE・NFS のファイル。Windows の `FILE_TYPE_DISK` でも、応答しないネットワーク共有のファイルは同じである。
- そのため、あるスレッドがそのファイルの読み取りの中にいる間、別のスレッドの `File.close` は戻らない。G82 より前は、`close` は成功を返し、記述子は読み取りの終了の後に閉じていた。

## 進め方

1. Linux で、`/proc/kmsg`（権限が要る）か、読み取りが終わらない FUSE のファイルで再現できるかを確かめ、記録する。
2. 扱いを決める。候補: (a) 文書に制限として書く（「読み取りが終わらないファイルでは、`close` も終わらない」）。(b) 待つ時間に上限を設け、超えたら G79 の形（成功を返し、最後の使用者が閉じる）へ戻す。上限は時間に依存する動作を足すので、採る場合は理由を記録する。
3. 決めた扱いを、文書と `Tsuzuri-Reference` の `File.close` の契約に書く。

## 受け入れ条件

- [ ] 再現の結果（再現できなかった場合は、その条件）を、このチケットに記録している。
- [ ] `docs/language.md` と `Tsuzuri-Reference` の `File.close` の記述が、決めた扱いと一致している。

## 対象外

- パイプ・FIFO・端末・デバイスの `close`（G82 の決定 D3 のとおり、待たない）。
