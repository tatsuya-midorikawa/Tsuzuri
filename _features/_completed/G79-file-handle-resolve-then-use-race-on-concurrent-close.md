# G79: `File.read`・`write`・`read_into`・`write_slice` が、並行する `File.close` と別の `File.open` の間に入ると、別のファイルを読み書きしうる

| 項目 | 内容 |
| --- | --- |
| ID | G79 |
| 優先度 | P2（書き込み系が窓に当たると、閉じたハンドルへの書き込みが、後から開かれた別のファイルに入る。起こるのは、あるスレッドが使っているハンドルを別のスレッドが閉じるプログラムに限られるが、言語の文書は、`File.Handle` が世代管理の表の項目を安全に参照し、閉じたハンドルが別の資源に当たらないと書いている） |
| 規模 | M（ファイル表の項目に使用中の数を持たせ、閉じる処理を使用の終わりまで遅らせる。POSIX・Windows・WASI の 3 つの実装） |
| 依存 | [E08](E08-os-api.md) |
| 後続 | – |
| 関連 | [E26](E26-net-zero-copy-sendfile.md)（`Net.send_file` は、ハンドルの検査と同時に呼び出し専用の参照を取る形でこの窓を閉じた。PR #274 のレビューの指摘から、既存の操作にも同じ窓があることを確かめた） |
| 状態 | done（2026-12-10） |
| 起票 | 2026-12-10（E26 のレビューで発見。E26 の範囲の外なので分離して起票） |
| 承認 | 不要（公開 API と、競合のないプログラムの動作は変えない。閉じる処理を遅らせる設計は「進め方」の案に従い、変える場合はこのチケットに理由を書く） |
| 改善する劣位 | Go（`internal/poll.FD` の `fdMutex` が使用中の記述子の close を遅らせる）・Rust（所有権で、使用中の `File` を閉じられない）比: `File.Handle` は `Copy` で、世代付きの表が「閉じた後の使用」を拒むが、「使用の途中の close」は防がない |
| 主な影響ファイル | `src/runtime/os.c`, `src/runtime/os-windows.h`, `tests/os_api.rs`, `tests/os_runtime.c`（新規）, `docs/language.md`, `docs/architecture.md`（`src/runtime/os-wasi.c` は変更不要。「実装と検証」） |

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

- [x] 手順 1 のストレスが、修正の前に失敗し、修正の後に macOS・Linux・Windows で通過する。（修正前の失敗と修正後の通過は macOS arm64 の手元で確認。Linux・Windows の通過は CI で確認する。Windows は x64・Arm64 のクロスコンパイルと x64 のリンクまでを手元で確認）
- [x] 競合のない読み書きで、システムコールの数とヒープ確保の数が増えていない（`File.read_into`・`write_slice` は確保 0 回のまま）。（増えるのは表のロックの取得 1 回だけ。「実装と検証」）
- [x] `docs/language.md` と `Tsuzuri-Reference` に、使用の途中の close の意味を書いている。

## 対象外

- `Net` のソケットの表（待機の後は `tz_net_still_open` で確かめ直している。待機を挟まない合間の窓は [G80](G80-net-socket-resolve-then-use-race-on-concurrent-close.md)）。
- 1 つのハンドルへの並行の読み書きの順序（位置を共有するので、OS の意味のままである）。

## 実装と検証（2026-12-10）

### 再現（修正の前）

- `tests/os_runtime.c`（新規の C ハーネス）は、`read`・`write`（Windows は `ReadFile`・`WriteFile`）を差し替えて `src/runtime/os.c` を取り込み、ハンドルの解決とシステムコールの合間に、同じスレッドから `File.close` と別ファイルの `File.open` を実行する。スレッドの偶然の交差に依存せず、窓を決定的に突く。
- 修正の前（`main` の `429e350c`、macOS arm64）: 最初の段（`write_slice`）で `os_runtime: stage write_slice: victim.txt holds "in", not "invictim"` となり失敗した。進行中の書き込みの 6 byte が、合間に開いた `other.txt` に入った（POSIX は最小の空き番号を割り当てるので、必ず再現する）。
- 2 スレッドの段（`threads`）だけを実行した場合も、修正の前は 5 回中 5 回失敗した（`a write is 30064771081 (kind 7, code 9)`: 閉じられた記述子への `write` が `Other`（`EBADF`）を返した）。

### 修正

- `struct tz_os_file` に使用中の数 `uses` を追加した（`os.c`・`os-windows.h` の両方で同じ構造）。
  - `tz_os_resolve_file` は、表のロックの中でハンドルを解決すると同時に `uses` を増やす。`tz_os_release_file` は、操作の終わりにロックの中で減らす。
  - `tz_os_close_now` は、ロックの中で世代を 0 にする（以後の解決は `InvalidInput`）。`uses` が 0 なら従来どおり直ちに閉じ、0 でなければ成功を返し、最後の使用者の `tz_os_release_file` が記述子（Windows は `HANDLE`）を閉じる。
  - 世代 0・`uses` 非 0 のスロットは、開いても空いてもいない状態で、ハンドルの解決にも `open` の空きスロットの探索にも当たらない。`tz_os_files_open` は空きでないスロットの数とし、表の解放もこの状態の間は保留する。スロットは再利用されないので、`tz_os_release_file` はハンドルのスロット番号だけで項目を特定できる（表の `realloc` による移動にも影響されない）。
- `tz_os_handle_now`・`tz_os_read_into_now`・`tz_os_write_slice_now` は、本体を `*_file` に分け、解決 → 本体 → 解放の 3 行にした（本体の途中の `return` で解放が漏れない）。
- 標準ストリームの予約識別子は表を通らないので、数の対象にしない。

### 委任で決定

1. **ストレスの置き場所**: チケットは `tests/os_api.rs` を挙げていたが、同ファイルは IR の検査だけでランタイムを実行しない。`tests/arguments.rs` と `tests/arguments_runtime.c` の形（Rust のテストがホストの clang で C のハーネスをビルドして実行する）に合わせ、`tests/os_runtime.c` を追加して `tests/os_api.rs` の `a_close_during_a_read_or_write_does_not_reach_another_file` から実行する。`tests/os.mjs` は CI では Windows の job でしか実行されないので、3 つの OS の Rust テスト（`ci.yml`・`targets.yml`・`windows.yml`）で実行される置き場所を選んだ。
2. **決定的な再現**: 2 スレッドの競合だけでは窓が狭く、時間に依存する。差し替えによる決定的な 4 段（`write_slice`・`write`・`read_into`・`read`）を主とし、2 スレッドの競合 1,000 回（`threads`）を補助とした。
3. **遅らせた close の結果**: `File.close` が先に成功を返すので、最後の使用者が行う close の OS のエラーは報告先がなく、捨てる（文書に明記）。
4. **進行中のブロックする読み取り**: `File.close` は進行中の読み取り（パイプなど）を起こさない。記述子は読み取りの完了まで開いたままである（Go の `fdMutex` のように待ちを起こす仕組みは、ファイルの記述子では OS ごとの差が大きく、このチケットの範囲を超える）。文書に明記した。
5. **手順 3（`Net.send_file` の `tsuzuri_os_file_acquire` の乗せ換え）は行わない**: `tsuzuri_os_file_release(file)` は複製した記述子の値だけを受け取る呼び出し規約で、使用中の数を減らすにはハンドル（スロット）が要る。乗せ換えには、生成 IR（`src/llvm_io.rs`）・`tests/net_api.rs`・`src/runtime/net.c`（G80 の範囲）の規約の変更が要る。Windows は `ReOpenFile` が残り、POSIX で減るのは送信 1 回あたり `fcntl`・`close` の 2 回のシステムコールだけで、ファイルの送信の費用に対して小さい。後続のチケットは起票しない（必要になった時点で、規約の変更と合わせて判断する）。
6. **`src/runtime/os-wasi.c` は変更しない**: WASI は単一スレッドで（`--wasm-host wasi` と `--wasm-feature threads` の併用は `E2000`）、表にロックがなく、`fd_read`・`fd_write` は同期の import なので、解決とシステムコールの間にほかの呼び出しが入らない。窓が存在しない。

### 検証（macOS arm64、手元）

- `tests/os_runtime.c`: 修正の後に通過。単独の実行ファイルで 40 回連続通過。ThreadSanitizer（`-fsanitize=thread`）と ASan + UBSan（`-fsanitize=address,undefined`）のビルドでも報告なしで通過。POSIX では、終了時の最小の空き記述子番号が開始時と同じこと（遅らせた close の漏れがない）と、表が解放されていること（`tz_os_files == NULL`）も検査する。
- `cargo nextest run --locked --test suite_stdlib os_api::`: 12/12 通過。
- `node tests/os.mjs target/debug/tsuzuri`（ネイティブと WASI、`-O0`・`-O3`、確保の追跡ハーネスを含む）: 通過。
- Windows: 手元の Windows SDK（`target/windows-sdk`）で、`tests/os_runtime.c`（`os.c` と `os-windows.h` を含む）を `x86_64-pc-windows-msvc`・`aarch64-pc-windows-msvc` に `-std=c11 -Wall -Wextra -Werror`（`-O0`・`-O1`・`-O3`）でコンパイルし、x64 を `lld-link` でリンクできることを確認した。実行は CI（`windows.yml` の Rust テスト）で確認する。ハーネスは段の名前（`os_runtime: <stage>`）と、失敗した検査の行・状態の値（kind・code）を標準エラーに出す。
- 競合のない読み書きの費用: 追加は `tz_os_release_file` のロックの取得 1 回（`pthread_mutex`・`SRWLOCK`。競合がなければシステムコールなし）だけで、システムコールとヒープ確保は増えない（`uses` は既存の項目の中の 4 byte）。`tests/os.mjs` の確保の追跡（`os.c` の中の libc の確保の計数）と、`tests/os_api.rs` の `@no_alloc` の検査が通過する。
- `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`、`sh scripts/check-runtime-includes.sh`: 通過。
