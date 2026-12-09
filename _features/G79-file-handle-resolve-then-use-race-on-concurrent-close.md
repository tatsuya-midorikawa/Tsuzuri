# G79: `File.read`・`write`・`read_into`・`write_slice` が、並行する `File.close` と別の `File.open` の間に入ると、別のファイルを読み書きしうる

| 項目 | 内容 |
| --- | --- |
| ID | G79 |
| 優先度 | P2（書き込み系が窓に当たると、閉じたハンドルへの書き込みが、後から開かれた別のファイルに入る。起こるのは、あるスレッドが使っているハンドルを別のスレッドが閉じるプログラムに限られるが、言語の文書は、`File.Handle` が世代管理の表の項目を安全に参照し、閉じたハンドルが別の資源に当たらないと書いている） |
| 規模 | M（ファイル表の項目に使用中の数を持たせ、閉じる処理を使用の終わりまで遅らせる。POSIX・Windows・WASI の 3 つの実装） |
| 依存 | [E08](_completed/E08-os-api.md) |
| 後続 | – |
| 関連 | [E26](_completed/E26-net-zero-copy-sendfile.md)（`Net.send_file` は、ハンドルの検査と同時に呼び出し専用の参照を取る形でこの窓を閉じた。PR #274 のレビューの指摘から、既存の操作にも同じ窓があることを確かめた） |
| 状態 | todo |
| 起票 | 2026-12-10（E26 のレビューで発見。E26 の範囲の外なので分離して起票） |
| 承認 | 不要（公開 API と、競合のないプログラムの動作は変えない。閉じる処理を遅らせる設計は「進め方」の案に従い、変える場合はこのチケットに理由を書く） |
| 改善する劣位 | Go（`internal/poll.FD` の `fdMutex` が使用中の記述子の close を遅らせる）・Rust（所有権で、使用中の `File` を閉じられない）比: `File.Handle` は `Copy` で、世代付きの表が「閉じた後の使用」を拒むが、「使用の途中の close」は防がない |
| 主な影響ファイル | `src/runtime/os.c`, `src/runtime/os-windows.h`, `src/runtime/os-wasi.c`, `tests/os_api.rs`, `docs/language.md`, `docs/architecture.md` |

## 現状

- `src/runtime/os.c` の `tz_os_resolve_file` は、ファイル表のロック（`tz_os_files_lock`）の中で項目を写し、ロックを離して戻る。呼び出し側は、その後で写しの記述子にシステムコールを出す。
  - `tz_os_handle_now`（`File.read`・`File.write`）、`tz_os_read_into_now`（`File.read_into`）、`tz_os_write_slice_now`（`File.write_slice`）がこの形である。Windows の `src/runtime/os-windows.h` の同名の関数も同じ形である。
  - `File.flush` は、利用者が開いたハンドルではシステムコールを呼ばないので該当しない。`src/runtime/os-wasi.c` は確かめていない。
- `tz_os_close_now` は、同じロックの中で項目の世代を 0 にしてから、ロックの外で記述子を閉じる。
- そのため、スレッド A が解決を終えてシステムコールを呼ぶまでの間に、スレッド B が同じハンドルを `File.close` し、スレッド C の `File.open` が同じ記述子の番号（Windows は同じ `HANDLE` の値）を得ると、A の読み取りは C のファイルを読み、A の書き込みは C のファイルに書く。ブロックする読み取り（パイプ、標準入力）では、窓はシステムコールの待ちの間にも及ぶ。
- 実行での再現は確かめていない（コードの読解による）。`Net.send_file` の同じ形は、E26 の実装中に、取得をロックの外に出した変種のストレス（別スレッドが close と別ファイルの open を繰り返す中での 20 万回の取得）で、別のファイルを得ることを確かめている。
- `docs/language.md` は、`File.Handle` が「ランタイム内部の世代管理テーブルのエントリを安全に参照します」と書き、`Net` の段落は「`File.Handle` と同じ規則で」「`close` 済みのハンドルは別のソケットに当たらず、使うと `InvalidInput`」と書いている。使用の途中の close は、この記述が扱っていない。

## 進め方

1. 再現するストレス（1 つのスレッドが `File.write_slice` を繰り返し、別のスレッドが同じハンドルの `File.close` と別ファイルの `File.open` を繰り返す。別ファイルの内容が変わらないことを確かめる）を書き、失敗を記録する。
2. ファイル表の項目に使用中の数を持たせる。解決はロックの中で数を増やし、操作の終わりに減らす。`File.close` は項目の世代を 0 にし（以後の解決は `InvalidInput`）、数が 0 なら記述子をすぐに閉じ、0 でなければ最後の使用の終わりに閉じる。呼び出しごとに記述子を複製する形（E26 の `tsuzuri_os_file_acquire`）は、読み書きのたびにシステムコールが 2 回増えるので、読み書きには採らない。
3. `Net.send_file` の取得（`tsuzuri_os_file_acquire`）を同じ仕組みに乗せ換えられるかを判断する（複製の 2 回のシステムコールを減らせる。位置独立の読み取りなので、Windows の `ReOpenFile` は残る）。
4. 文書に、使用の途中の close の意味（進行中の操作は開始時のファイルで終わり、以後の操作は `InvalidInput`）を書く。

## 受け入れ条件

- [ ] 手順 1 のストレスが、修正の前に失敗し、修正の後に macOS・Linux・Windows で通過する。
- [ ] 競合のない読み書きで、システムコールの数とヒープ確保の数が増えていない（`File.read_into`・`write_slice` は確保 0 回のまま）。
- [ ] `docs/language.md` と `Tsuzuri-Reference` に、使用の途中の close の意味を書いている。

## 対象外

- `Net` のソケットの表（待機の後は `tz_net_still_open` で確かめ直している。待機を挟まない合間の窓は [G80](G80-net-socket-resolve-then-use-race-on-concurrent-close.md)）。
- 1 つのハンドルへの並行の読み書きの順序（位置を共有するので、OS の意味のままである）。
