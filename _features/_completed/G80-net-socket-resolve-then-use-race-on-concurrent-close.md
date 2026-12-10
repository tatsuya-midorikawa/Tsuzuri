# G80: `Net` の送受信が、待機を挟まないシステムコールの合間の `Net.close` と別の接続のオープンで、無関係な接続に送受信しうる

| 項目 | 内容 |
| --- | --- |
| ID | G80 |
| 優先度 | P2（送信が窓に当たると、閉じたストリームへ送った byte が、後から開かれた無関係な接続の相手に届く。起こるのは、ある tzroutine が使っているストリームを別の tzroutine が閉じ、さらに別の接続が同じ記述子の番号を得るプログラムに限られるが、言語の文書は「`close` 済みのハンドルは別のソケットに当たらない」と書いている） |
| 規模 | M（ソケット表の項目に使用中の数を持たせ、記述子を閉じる処理を使用の終わりまで遅らせる。POSIX・Winsock。並行 `Net.close` による待機の中断は保つ） |
| 依存 | [E09](E09-network.md), [TZ08](TZ08-blocking-calls-netpoller.md), [PR11](../../_perfs/_completed/PR11-net-sync-io-fast-path.md) |
| 後続 | – |
| 関連 | [E26](E26-net-zero-copy-sendfile.md)（PR #274 のレビューの指摘から、既存の送信ループにも同じ窓があることを確かめた。E26 は、ファイルの読み取りを挟む長い窓だけを、読み取りの後の再確認で閉じた）, [G79](G79-file-handle-resolve-then-use-race-on-concurrent-close.md)（ファイルの表の同じ形） |
| 状態 | done（2026-12-10。ソケット表の項目に使用中の数 `pins` を持たせ、記述子へのシステムコールを `tz_net_pin`／`tz_net_unpin` で囲んだ。`Net.close` は記述子を、使用中の数が 0 になった時点で閉じる。末尾の「実装と検証（2026-12-10）」） |
| 起票 | 2026-12-10（E26 のレビューで発見。ソケット表の再設計は E26 の範囲の外なので分離して起票） |
| 承認 | 不要（公開 API と、競合のないプログラムの動作は変えない。PR11 のロックなしの参照と、即時の送受信でロックと時計の呼び出しが 0 回であることは保つ。保てない設計になる場合は、このチケットに理由と測定を書いて諮る） |
| 改善する劣位 | Go（`internal/poll.FD` の `fdMutex` が、使用中の記述子の close を遅らせ、待っている操作を起こす）比: ソケットのハンドルは `Copy` で、世代付きの表が「閉じた後の使用」を拒み、待機の後に開いていることを確かめ直すが、「待機を挟まない使用の途中の close」は防がない |
| 主な影響ファイル | `src/runtime/net.c`, `tests/net_runtime.c`, `tests/net.mjs`, `docs/language.md`, `docs/architecture.md` |

## 現状

- `src/runtime/net.c` の送信は、ハンドルを 1 回だけ解決して記述子を得て、その記述子への送信を繰り返す。開いていることを確かめ直すのは待機（`tz_net_wait_ctx`）の後だけである。
  - `tz_net_write_impl`（`Net.write`・`write_slice`）: 解決の後、`send` を繰り返す。
  - `tz_net_write_vectored_impl`（`Net.write_vectored`）: 解決の後、`sendmsg`（Windows は `WSASend`）を繰り返す。
  - `tz_net_file_send`（`Net.send_file`、E26）: カーネル送信の断片の合間は同じ形である。バッファの経路の、ファイルの読み取りを挟む窓だけは、読み取りの後の `tz_net_still_open` で閉じてある。
  - 受信（`tz_net_read` 系）と `accept` が同じ形かは、このチケットで確かめる。
- そのため、スレッド A が解決を終えて送るまでの間か、送信が一部だけ進んで次の送信を呼ぶまでの間に、スレッド B が同じストリームを `Net.close` し、スレッド C の `connect`・`accept` が同じ記述子の番号（Windows は同じ `SOCKET` の値）を得ると、A の byte は C の接続の相手に届き、A の呼び出しは成功を返す。
- 実行での再現は、`Net.send_file` のバッファの経路で確かめている（`tests/net_runtime.c` の `test_send_file_closed_during_read`。読み取りの中でストリームを閉じて同じ番号の接続を開くと、再確認を入れる前は、無関係な接続がファイルの byte を受け取った）。`Net.write` 系では確かめていない（コードの読解による）。
- `docs/language.md` の `Net` の段落は「開くたびに新しい世代が付くので、`close` 済みのハンドルは別のソケットに当たらず、使うと `InvalidInput`」と書いている。使用の途中の close は、この記述が扱っていない。

## 進め方

1. 受信と `accept` を含めて、解決の後に記述子を使い続ける関数を一覧にする。
2. `Net.write_slice` で再現するストレス（1 つのスレッドが送信を繰り返し、別のスレッドが同じストリームの `Net.close` と新しい接続のオープンを繰り返す。新しい接続の相手が、自分の接続の byte だけを受け取ることを確かめる）を書き、失敗を記録する。
3. ソケット表の項目に使用中の数を持たせる。解決は数を増やし、操作の終わりに減らす。`Net.close` はハンドルを表から外し（以後の解決は `InvalidInput`）、待っている操作を今のとおり起こし、記述子は数が 0 になった時点で閉じる。解決はロックなしの読み取り（PR11）なので、数の増減と世代の検査を、ロックなしで矛盾なく行う形（増やした後に世代を確かめ直す、など）にする。
4. 即時の送受信の経路で、ロックと時計の呼び出しが増えていないこと（PR11 の計装ハーネス）と、`Net.send_file` の読み取りの後の再確認が不要になるか（取り除けるか）を確かめる。
5. 文書に、使用の途中の close の意味（進行中の操作は閉じたハンドルのエラーで終わるか、開始時の接続で終わり、無関係な接続には届かない）を書く。

## 受け入れ条件

- [x] 手順 2 のストレスが、修正の前に失敗し、修正の後に macOS・Linux で通過する（手元の darwin-arm64 で確認: 窓の中で close と新しい接続のオープンを行う決定的な検査が、修正前は 5 件とも失敗し、修正後は plain・ASan + UBSan・TSan で通過。Linux は、CI の `vscode.yml` の `Net sockets and WebAssembly`（POSIX の step）が `runtime` ブロックを実行する）。
- [ ] 同じ検査が Windows で通過する: **未確認**。`vscode.yml` の Windows の step（`Net sockets and WebAssembly on Windows` は `address resolve portable tzroutine`、`Net sockets with the LLVM MSVC toolchain` は `resolve portable tzroutine`）は `runtime` ブロックを実行しないので、`tz_g80_cases`・`tz_g80_orders`・6 スレッドの競争は Windows では走らない。Windows の CI が示すのは、`net.c` のコンパイルと、`portable`・`tzroutine` が通る `WSASend`・`TransmitFile`・`WSAIoctl` の機能の経路までである。Windows の CI に `runtime` を足すことは、このチケットではしない（別チケット）。**追記（2026-12-10、[G84](G84-net-runtime-block-not-run-on-windows-ci.md)）**: Windows 11 x64 の実機で、`runtime` のブロック（`tz_g80_cases`・`tz_g80_orders`・6 スレッドの競争）が MSVC と MinGW の両方の toolchain で通過し、`vscode.yml` の Windows の 2 つの step が `runtime` を実行するようになった。結果は G84 の「実施と検証（2026-12-10）」。
- [x] PR11 の計装ハーネス（即時の送受信でロックと時計の呼び出しが 0 回）が通過する（計数の検査は変えていない）。
- [x] 並行 `Net.close` が、待っている読み書きを今のとおり `InvalidInput`／`EBADF` で終わらせる（TZ08 の検査: `node tests/net.mjs target/debug/tsuzuri tzroutine` が通過。待機は pin を持たずに行うので、`close` が記述子を閉じて待機を終わらせる動作は変わらない）。
- [x] `docs/language.md` と `Tsuzuri-Reference` に、使用の途中の close の意味を書いている（`docs/language/02-io-trap-debug-test.md` と `docs/architecture/02-build-cache-and-platform.md`。単一ファイルの `docs/language.md`・`docs/architecture.md` への反映はバッチトレインの統合時。`Tsuzuri-Reference` は `docs/stdlib/sys/net.md`）。

## 対象外

- ファイルの表（G79）。
- `--wasm-feature net` の Node.js のグルー（記述子の番号を持たない）。

## 実装と検証（2026-12-10）

### 手順 1: 解決の後に記述子を使い続けていた関数

`tz_net_find` でハンドルを 1 回だけ解決し、その記述子にシステムコールを出していた箇所は次のとおりで、受信と `accept` も送信と同じ形だった。

| 関数 | システムコール |
| --- | --- |
| `tz_net_accept_impl`・`tz_net_accept_unix_impl` | `accept`／`accept4` |
| `tz_net_receive_stream`・`tz_net_read_into_impl` | `recv` |
| `tz_net_receive_datagram` | `recvmsg`（Windows は `recvfrom`） |
| `tz_net_write_impl` | `send`・`sendto` |
| `tz_net_write_vectored_impl` | `sendmsg`（Windows は `WSASend`） |
| `tz_net_file_send`・`tz_net_file_send_step`（E26） | `sendfile`（Windows は `TransmitFile`）・`send` |
| `tsuzuri_net_send_file`（Windows） | `WSAIoctl`（`TransmitFile` の取得） |
| `tsuzuri_net_close`（op 1〜6） | `shutdown` |
| `tsuzuri_net_option` | `getsockopt`・`setsockopt`（Windows は `WSAIoctl` も） |

### 手順 2: 再現

- `tests/net.mjs` の `runtime` の計装ハーネス（C のコードは POSIX と Windows の両方の分岐を持つが、CI が `runtime` を実行するのは POSIX だけ）に、決定的な検査 `tz_g80_cases` を足した。計装が `tz_net_pin` の末尾（ハンドルを調べ終えて、システムコールを呼ぶ直前）で検査の関数を呼び、そこで対象のハンドルを `Net.close` に当たる呼び出しで閉じ、同じ種類の新しいソケット（新しい接続と、その相手が送った 1 byte。`accept` の検査では、接続が 1 本待っている新しい listener）を開く。POSIX は空いている最小の番号を新しいソケットに渡すので、記述子がすでに閉じていれば、新しいソケットが同じ番号を得る。
- 修正前のランタイム（`429e350c` の `net.c`。同じ位置＝`tz_net_find` の成功の直後に検査の関数を入れた）では、5 件とも失敗した。
  - `write`・`write_vectored`: 呼び出しは成功を返したが、元の接続の相手には 1 byte も届かず（終端を読んだ）、byte は新しい接続に出ていた。
  - `read`・`read_into`: 新しい接続に届いていた byte を読み取って、成功を返した。
  - `accept`: 新しい listener で待っていた接続を受け取って、ハンドルを返した。
- スレッドのストレス（下の「テスト」の 2 つ目）だけでは、修正前のランタイムでも窓に当たらなかった（6 回の実行で 0 回。窓は数十 ns で、その間に別のスレッドの close と connect が入る必要がある）。そのため、「修正の前に失敗する」ことは決定的な検査で示した（委任で決定）。

### 手順 3: 修正（`src/runtime/net.c`）

- ソケット表の項目 `tz_net_slot` に `_Atomic uint32_t pins` を足した（既存の詰め物に入るので、項目は 24 byte のまま）。値は「記述子へのシステムコールの中にいる呼び出しの数」で、最上位ビット `TZ_NET_PIN_CLOSING` は「ハンドルは閉じられ、記述子はまだ閉じていない」を表す。
- `tz_net_pin`（ロックなし）: 項目の状態を読み、数を 1 増やし、状態を読み直す。変わっていれば数を戻して失敗する（`InvalidInput`／`EBADF`）。`tz_net_unpin` は数を 1 減らし、結果がちょうど `TZ_NET_PIN_CLOSING`（閉じられていて、ほかに使用者がいない）なら、記述子を閉じて項目を空きに戻す。
- `tz_net_close_handle`: `tz_net_forget` がロックの中で状態を 0 にする（以後の解決は `InvalidInput`）。次に待機を起こし（`tsuzuri_net_close_hook`。順序は今までと同じで、記述子を閉じるより前）、`pins` に `TZ_NET_PIN_CLOSING` を立てる。その時点で使用者がいなければその場で記述子を閉じ、いれば最後の `tz_net_unpin` が閉じる。記述子を閉じる役は、`pins` を `TZ_NET_PIN_CLOSING` から 0 にする compare-exchange に成功した 1 者だけが担う。項目は、記述子を閉じた後で空きの一覧に戻すので、閉じる前に別のソケットへ再利用されることはない。
- 矛盾のなさ: close は「状態を 0 にする → 数を読む」、pin は「数を増やす → 状態を読む」の順で、4 つとも逐次一貫（`memory_order_seq_cst`）の操作なので、どちらかが必ず相手を見る。pin が成功したなら、close は使用者を見て記述子を閉じない。項目が閉じられて別のソケットに再利用された場合は、世代が変わるので、状態の読み直しが失敗する。
- pin の範囲（委任で決定）: チケットの案は「解決で数を増やし、操作の終わりに減らす」だったが、pin は **システムコール 1 回ごと**にし、待機（netpoller・`poll`）の間は持たない形にした。理由は次のとおり。
  - 待機の間も pin を持つと、待っている呼び出しがある間、`close` は記述子を閉じられない。netpoller で待つ tzroutine は close のフックが起こすのですぐに終わるが、`tz_net_wait_ctx` が `poll` に回した待機（netpoller が引き受けない待機: tzroutine でないスレッドの `Context` を取らない呼び出し、同じ向きの 2 人目以降、ブロッキング区間の中など）は、別のスレッドの `close` では起きない（下の「レビューの反映」の実測）。操作全体を pin すると、その待機が期限か次の準備で戻るまで、記述子が開いたままになる（相手に終端が届かず、listener ならポートも開いたまま）。
  - 待機を pin の外に置けば、`close` が記述子をすぐに閉じ、netpoller の待機を起こす動作は、今までとまったく変わらない。待機の後のシステムコールは pin を取り直すので、閉じていれば `EBADF` で終わる。
  - システムコールの直前と直後に 2 行を足すだけで、関数の戻り道ごとに解放を書く必要がなく、解放漏れが構造上起きない。
- `Net.send_file`（E26）: カーネル送信の 1 断片（`sendfile`）と、バッファの経路の `send` を pin で囲んだ。バッファの経路の「ファイルの読み取りの後の再確認」（`tz_net_still_open`）と、カーネル送信が使えないと分かった時点の再確認は、直後の pin が同じことを確かめるので取り除いた（手順 4）。ファイルの読み取りの間は pin を持たないので、読み取りの間の `close` は今までどおりすぐに効き、`tests/net_runtime.c` の `test_send_file_closed_during_read` はそのまま通る。Windows の `TransmitFile` は、要求を出す呼び出しだけを pin で囲んだ（出した要求は番号ではなくソケットに属し、完了待ちの間の `close` が今までどおり要求を中断する）。そのために、完了待ちの `TZ_BLOCKING_ENTER`／`TZ_BLOCKING_EXIT` を、要求を出す呼び出しのものと分けた。
- `Net.close` の戻り値: 記述子を閉じる処理が後になった場合（別のスレッドがシステムコールの中にいる場合）は、OS の close の結果を待たずに成功を返す。ハンドルが無効になることは変わらない。

### 手順 4: 即時の経路の費用

- PR11 の計装ハーネスの計数（即時の `accept` はロック 1 回・時計 0 回、即時の送受信と、待たない読み取りはロック 0 回・時計 0 回）は、検査を変えずに通過する。pin と unpin はロックも時計も呼ばない。
- 測定（darwin-arm64、`clang -O2`、`net.c` だけを link した C のプログラム、7 回の最小値を 3 回。ほかの worktree の作業で load average は 30〜150）: 待たない `read_into`（`recv` が `EAGAIN` を返すだけの、最も軽い呼び出し）が、修正前 294〜297 ns、修正後 300〜312 ns（1 回あたり 5〜15 ns の増加）。1 byte の `write` と `read_into` の往復は、修正前 32.0〜37.0 µs、修正後 31.6〜38.0 µs で、差は測定のばらつきの中にある。
- 閉じる側は、項目を空きに戻すために表のロックを 1 回多く取る（1 回の close につき 1 回 → 2 回）。

### テスト（`tests/net.mjs` の `runtime` の計装ハーネス。plain、ASan + UBSan、`TSUZURI_TSAN=1` で TSan）

1. `tz_g80_cases`（手順 2）: `write`・`write_vectored`・`read`・`read_into`・`accept` のそれぞれで、窓の中でハンドルを閉じて新しいソケットを開く。書き込みは、成功して元の接続の相手に全部届くか、閉じたハンドルのエラーで終わる。読み取りと `accept` は閉じたハンドルのエラー（`InvalidInput`／`EBADF`）で終わる。新しいソケットの側は、自分の byte（と待っていた接続）を失わず、相手から最初に届く byte が自分の接続のものである。想定外の結果は、件の番号と状態を標準エラーに出す（Windows でしか通らない分岐の調査のため）。
2. 既存の「4 スレッドの読み取りと、close・再オープンの競争」に、書き込みのスレッドを 2 つ足した（6 スレッド）。接続の両方向の byte を、その接続の受け付け側のハンドルの世代の下位 8 bit（前後の接続と必ず違う）にし、読み取りのスレッドと、閉じた接続の相手の側で、別の接続の byte が混ざらないことを確かめる。

### 検証

- `TSUZURI_TSAN=1 node scripts/slot.mjs -- node tests/net.mjs target/debug/tsuzuri`（全ブロック: address・resolve・sockets・tzroutine・portable・alloc・runtime。`runtime` は plain・ASan + UBSan・TSan）が通過。
- `sh scripts/check-runtime-includes.sh`、`cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings` が通過。
- Windows の分岐（`WSASend`・`TransmitFile`・`WSAIoctl`・`WSASetLastError`）は手元でコンパイルできない。`vscode.yml` の Windows の 2 つの step（`portable`・`tzroutine` など）が、コンパイルと、これらの機能の経路を確かめる。窓の中の close の検査（`runtime` ブロック）は Windows では実行されない（受け入れ条件の 2 つ目）。

### このチケットで扱わなかったこと

- `tz_net_wait_ctx` が `poll` に回した待機は、別のスレッドの `close` では起きない。期限か、その番号の記述子（閉じた後に別のソケットが同じ番号を得ていれば、そのソケット）の次の準備で戻り、戻った時点で `EBADF` を返す。期限のない待機は、戻らないことがある。誤った送受信は起きない（待機の後に `tz_net_still_open` と pin が閉じたハンドルを見つける）。この動作は修正の前からあり、「待機を挟まない合間」というこのチケットの範囲の外なので、変えていない。
- 既知の制限: `Net.close` は、別の呼び出しがシステムコールの中にいる間は、OS の記述子を閉じる前に成功を返す。その 1 回のシステムコールが終わるまでの間に同じアドレスへ `bind`／`listen` し直すと、`AddressInUse`（`EADDRINUSE`）になりうる。Go の `Close` のように実際の close を待つ形への変更は、別チケットで扱う。

## レビューの反映（2026-12-10）

独立のレビュー（読み取り専用）の指摘のうち、採用した分。pin と unpin のプロトコルと呼び出し箇所の変更はない。

- **行末**: 計装の対象のうち行をまたぐもの（`tz_net_pin` の末尾など）は、`src/runtime/net.c` が CRLF で checkout されると一致しない（`.gitattributes` はこのファイルの行末を固定していない）。`tests/net.mjs` が、計装の前に行末を LF にそろえる。CRLF にした `net.c` でも `runtime` ブロックが通ることを手元で確かめた。
- **close と数の順序の決定的な検査 `tz_g80_orders`**: 計装の位置を、`tz_net_pin` の「数を増やす前」「数を増やした後、状態を読み直す前」と、`tz_net_finish_close` の compare-exchange の前に足し、ランタイムが記述子を閉じた回数を数える。次の 4 つの順序で、呼び出しが `EBADF` を返すこと、記述子がちょうど 1 回閉じられること（回数と、相手が終端を読むこと）、項目が 1 回だけ空きに戻ること（続けて開いた 2 つのソケットが別々の項目を得て使えること）を確かめる。
  1. 数えた後に閉じられる: close は記述子を閉じず、状態の読み直しで不一致を見た呼び出し（`tz_net_release_pin`）が閉じる。
  2. 数える前に閉じられる: close がその場で閉じ、空きの項目に入った後の数は何も閉じない。
  3. 2 に加えて、数える前に新しいソケット（読める 1 byte を持つ）が同じ項目を得る。数えた後にそのソケットを閉じると、古い数が新しい世代の記述子を開いたままにし、呼び出しが（その byte を読まずに）`tz_net_pin` の中から閉じる。
  4. 2 スレッド: close が数を 0 と読んだ後、compare-exchange の前に、呼び出しの数が入る。close の compare-exchange は失敗し、呼び出しが閉じる。
- 検査の検出力: `net.c` に 5 種類の誤り（最後の呼び出しが閉じない／close が数を見ない／読み直しの不一致を無視する／close が compare-exchange を使わずに閉じる／不一致のときに close を完了させない）を 1 つずつ入れた写しで、`runtime` ブロックがどれも失敗することを確かめた。
- **`poll` の待機と close（実測）**: darwin-arm64 で、あるスレッドが `poll(fd, 3000 ms)` で待っている間に別のスレッドが `close(fd)` しても、`poll` は起きず、3,001 ms（UDP ソケット）・3,004 ms（listener）で時間切れになった。Linux も、`poll` は閉じられた記述子で起床しない（既知の動作。このチケットでは実行していない）。最初の版のこのチケットと文書の「待っている呼び出しは close で起こされる」は、netpoller で待つ tzroutine にだけ成り立つので、文書をその範囲に直した。
- **表の解放の記述**: `docs/architecture/02-build-cache-and-platform.md` の「表は開いているソケットが無くなったときに解放し」は PR11 より前の記述で、今の表（256 項目の chunk の列。最初の chunk は静的領域）は移動も解放もしない。ロックなしの `tz_net_find`・`tz_net_pin` はそれに依存するので、記述を事実に直した。`tests/net.mjs` の `alloc` ブロックの出力「freed every result and the handle table」も同じ時期の表現で、この検査が開くソケットは 256 未満なので、確保される表は無い（検査の表現は変えていない）。
- **文書**: 上の 2 点と、既知の制限（close が記述子を閉じる前に成功を返す間の `AddressInUse`）を、`docs/language/02-io-trap-debug-test.md`・`docs/architecture/02-build-cache-and-platform.md` と `Tsuzuri-Reference` の `docs/stdlib/sys/net.md` に書いた。
