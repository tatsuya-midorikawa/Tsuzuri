# G82: `Net.close`・`File.close` が、進行中のシステムコールがある間は、OS の記述子を閉じる前に成功を返す

| 項目 | 内容 |
| --- | --- |
| ID | G82 |
| 優先度 | P3（起こるのは、あるスレッドか tzroutine が記述子へのシステムコールの中にいる間に、別のスレッドが同じハンドルを閉じ、直後に同じ資源を使い直すプログラムに限られる。誤った送受信・読み書きは起きず、一時的なエラーになる） |
| 規模 | M（閉じる側が、遅延した close の完了を待つ仕組みを、tzroutine の P を保持したまま待たない形で入れる） |
| 依存 | [G79](G79-file-handle-resolve-then-use-race-on-concurrent-close.md), [G80](G80-net-socket-resolve-then-use-race-on-concurrent-close.md) |
| 後続 | – |
| 関連 | [G83](G83-net-poll-fallback-wait-not-woken-by-close.md) |
| 状態 | done（2026-12-10。`Net.close` は、進行中のシステムコールの終了と、起床させた `poll` の待機の離脱を待ってから自分で記述子を閉じ、OS の close の結果を返す。`File.close` は、通常ファイルでは同じ形で待ち、通常ファイル以外（パイプ・FIFO・端末・デバイス）では待たずに G79 の形を保つ。Windows 11 x64 の実機で、MSVC と MinGW の両方の toolchain で確認した。macOS と Linux は、交差コンパイルまでで、実行は CI による。末尾の「決定事項」と「実装と検証（2026-12-10）」、その中の「レビューの指摘への対応」） |
| 起票 | 2026-12-10（バッチトレイン 12 の G80 の独立レビューで指摘。G79・G80 はチケットの仕様どおり「使用中の数が 0 になった時点で閉じる」形で実装したので、分離して起票） |
| 承認 | 要（`close` が待つ形に変えると、`close` の所要時間と、エラーの報告の内容が変わる）。バッチトレイン 13 で、利用者が設計判断を実装者に委任したので、決定と理由を「決定事項」に記録した |
| 改善する劣位 | Go（`internal/poll.FD.Close` は、非ブロッキングの記述子では、参照が無くなって実際に閉じられるまで `csema` で待つ）比: `close` が成功を返した時点で、記述子がまだ開いていることがある |
| 主な影響ファイル | `src/runtime/net.c`, `src/runtime/os.c`, `src/runtime/os-windows.h`, `tests/net.mjs`, `tests/os_runtime.c`, `docs/language/02-io-trap-debug-test.md`, `docs/architecture/02-build-cache-and-platform.md` |

## 現状

- G80: `src/runtime/net.c` の `tz_net_close_slot` は、項目の使用中の数（`pins`）が 0 でなければ 0 を返し、`tz_net_close_handle` は成功を返す。記述子は、最後の `tz_net_unpin` が閉じる。
- G79: `src/runtime/os.c`・`src/runtime/os-windows.h` の `tz_os_close_now` は、項目の使用中の数（`uses`）が 0 でなければ成功を返す。記述子は、最後の `tz_os_release_file` が閉じ、OS の close のエラーは報告先が無いので捨てる。
- そのため、次のことが起こりうる（どれも実行での再現は確かめていない。コードの読解による）。
  - tzroutine A が listener への `accept4` の中にいるか、pin を数えた直後に OS のスケジューラーに止められている間に、tzroutine B が `Net.close listener` と、同じポートへの `Net.listen` を続けて呼ぶと、B は `AddressInUse` を受ける。G80 より前は起きなかった。
  - `Net.send_file` は、unpin が `TZ_BLOCKING_EXIT` の後にあるので、窓は、その tzroutine が P を得るまで続く。
  - `File.close` の直後の、同じファイルの削除・改名・排他オープン。Windows で失敗するかは、利用者の `File.open` の共有モードによる（確かめていない）。
- 窓は、待機を挟まないシステムコール 1 回と、その間に pin を持つスレッドが止められている時間である。文書（`docs/language.md` の `Net` と `File` の段落）は、記述子が進行中の呼び出しの後に閉じることと、`Net` の再 `bind` が `AddressInUse` になりうることを書いている。
- 追記（2026-12-10）: 上の 3 つの場合の、Windows の実機での再現は、「実装と検証」の「手順 1」に記録した。

## 進め方

1. 上の 3 つの場合を、計装で窓に入る決定的な検査（G80 の `tz_g80_orders`、G79 の `tests/os_runtime.c` と同じ方式）で再現し、記録する。
2. 閉じる側が、遅延した close の完了を待つ形を設計する。条件は次のとおり。
   - tzroutine は、待つ間 P を手放す（`TZ_BLOCKING_ENTER`）。P が 1 つのとき、pin を持つ側が P を待ち、閉じる側が P を持ったまま待つ形にしない。
   - 項目の再利用（別の世代の close）と取り違えない。
   - 即時の経路（使用中の数が 0）に、ロック・時計の呼び出し・システムコールを足さない（PR11 の計装ハーネス）。
   - ブロックする読み取り（パイプ・標準入力）の中の `File` は、`close` が無期限に待つことになる。待たずに今の形を保つか、待つかを、ここで決める。
3. 待つ形にした場合、OS の close のエラーを `close` の呼び出しに返せるかを判断する。

## 受け入れ条件

- [x] 手順 1 の検査が、修正の前に失敗し、修正の後に通過する。（Windows の実機で確認した。修正の前の失敗は MSVC で記録し、修正の後の通過は MSVC と MinGW で確認した。macOS・Linux での通過は、CI の `vscode.yml` の `Net sockets and WebAssembly`（`runtime`・`tzroutine`）と、`cargo nextest` の `os_api::a_close_during_a_read_or_write_does_not_reach_another_file` で確認する）
- [x] PR11 の計装ハーネス（即時の送受信でロックと時計の呼び出しが 0 回）と、G79 の確保 0 回の検査が通過する。（Windows の実機。計装ハーネスは、`tz_net_close_lock` の取得もロックの計数に含めた。確保 0 回の検査は、`tests/os.mjs` の Windows の部分（E27 の `File.read_into`・`write_slice` を `--allocator counting` で実行する）。`tests/os.mjs` の POSIX・WASI の部分は、CI のワークフローに無いので、macOS か Linux の実機で実行する）
- [x] P が 1 つの構成で、並行の `close` と送受信がデッドロックしない（TZ08 の検査に足す）。（`tests/net.mjs` の `tzroutine` のブロックのプログラム `g82-close-during-calls` を、P が 1 個と 4 個で実行する。Windows の実機で通過した。このプログラムは、Windows では、待つ間 P を手放さないランタイムでも停止しなかったので、P を手放すことの決定的な検査は、計装ハーネスに置いた。「実装と検証」の「検査の検出力」）
- [x] `docs/language.md` と `Tsuzuri-Reference` の、`close` の後の記述子の状態の記述を、新しい動作に合わせている。章の原稿（`docs/language/02-io-trap-debug-test.md`、`docs/architecture/02-build-cache-and-platform.md`）は更新した。`docs/language.md`・`docs/architecture.md` の再生成はバッチトレインの統合で行い、`Tsuzuri-Reference`（`docs/stdlib/sys/net.md`、`docs/stdlib/sys/file.md`）の更新は、統合の後に行う。

## 対象外

- 待機の中の呼び出しを `close` が起こすこと（netpoller を使わない待機は [G83](G83-net-poll-fallback-wait-not-woken-by-close.md)）。

## 決定事項

承認が必要な 4 点を、次のとおり決定した。

### D1: 待つのは `close` の呼び出しで、記述子を閉じるのも `close` の呼び出しである

- `Net.close`: 常に待つ。項目に数えられた呼び出し（pin）が無くなるまで待ち、`close` の呼び出しが自分で記述子を閉じて、項目を空きに戻す。最後の `tz_net_unpin` が閉じる形（G80）は廃止した。
  - 理由: pin が囲むのは、待機を含まないシステムコール 1 回だけである（待機は pin を外してから行い、待機は `close` で起床する。G83）。そのため、`close` が待つ時間は、そのシステムコール 1 回分で、無期限にならない。Go の `internal/poll.FD.Close` が非ブロッキングの記述子で待つのと、同じ条件である。
  - `poll` に回っていた待機（G83）を `close` が起床させた場合は、その待機が `poll` から抜けるまでも待つ（「レビューの指摘への対応」）。`poll` は記述子へのシステムコールで、Linux は、`poll` の最中のソケットを、記述子を閉じた後も保持するためである。待機は起床しているので、待つ時間は、そのスレッドが `poll` から戻るまでである。
- `File.close`: 通常ファイルだけ待つ。通常ファイル以外は、D3 のとおり待たない。
- 記述子を閉じる者を `close` の呼び出しに一本化したので、「`close` が戻った時点で記述子は閉じている」ことが、待つ場合の全部で成り立つ。直後の、同じアドレスへの `Net.listen`・`bind` や、同じファイルの排他オープンが、閉じ残りの記述子で失敗しない。

### D2: 待つ間、tzroutine は P を手放し、数を減らす側は P を必要としない

- `Net`: `tz_net_close_slot` は、`pins` に `TZ_NET_PIN_CLOSING` を立て、`pins` をちょうど `TZ_NET_PIN_CLOSING` から 0 にする compare-exchange が成功するまで、`TZ_BLOCKING_ENTER`／`TZ_BLOCKING_EXIT` の中で、`tz_net_close_lock` の条件変数 `tz_net_close_idle` で待つ。`tz_net_unpin` は、数を減らした結果がちょうど `TZ_NET_PIN_CLOSING` のときだけ、`tz_net_close_lock` を取って条件変数を起床させる。compare-exchange の失敗から待機の開始までは同じロックの中なので、起床の取りこぼしは無い。
- `tz_net_unpin` は P を必要としない（atomic の減算と、必要なときのロックと起床だけ）。`Net.send_file` の 1 回分（`sendfile`、`TransmitFile` の要求の発行）は、pin を、P の再取得を待つ `TZ_BLOCKING_EXIT` の前に外す形に変えた。
- この 2 点で、P が 1 つのときに「pin を持つ側が P を待ち、`close` が P を持ったまま待つ」形が無くなる。
- 起床させた `poll` の待機は、新しい数え方を足さずに、同じ `pins` で数える。`tz_net_wake_waiters` が、印を付けた待機 1 つごとに `pins` を 1 増やし、`tz_net_wait_end` が、印のある待機について `pins` を 1 減らす（`tz_net_uncount`。`tz_net_unpin` の中身と同じ）。`tz_net_close_slot` の待機と、条件変数 `tz_net_close_idle` は、そのまま使う。`tz_net_wait_end` は `TZ_BLOCKING_EXIT` の前に呼ぶので（G83 のチケットの「レビューの指摘への対応」）、起床した待機も、P なしで数を減らす。
- `close` の待機と、記述子の close は、1 つの `TZ_BLOCKING_ENTER`／`TZ_BLOCKING_EXIT` の区間で行う（待った `close` が、区間を出て P を取り直し、すぐにまた手放すことをしない）。
- `File`: `tsuzuri_os_close` は、全体が `TZ_BLOCKING_ENTER`／`TZ_BLOCKING_EXIT` の中にあり（G79 より前から）、読み書きの側も、その区間の中で `tz_os_release_file` を呼ぶ。`tz_os_close_now` は、自分も `uses` に加わってスロットを確保したままにし（待つ間、表は再確保で移動しうるので、スロットの番号から項目を取り直す）、`uses` が自分の分だけ（1）になるまで、表のロックの条件変数 `tz_os_file_idle` で待つ。
- 項目の再利用との取り違え: `Net` は、`close` が項目を空きに戻すのが、`pins` を 0 にして記述子を閉じた後なので、待っている間に項目が別のソケットに再利用されることは無い。閉じたハンドルを持つ古い呼び出しが、再利用の後の項目に pin を数えて外す場合は、その項目の新しい `close` を起床させるだけで、新しい `close` は compare-exchange をやり直す（G80 の順序の検査が通過する）。`File` は、`close` の `uses` がスロットを確保し続ける。
- 即時の経路: 使用中の数が 0 の `Net.close` に足されるのは、compare-exchange 1 回だけで、ロックの取得も、`close` 以外のシステムコールも無い。即時の送受信の `tz_net_unpin` は、atomic の減算 1 回のままである。使用中の数が 0 の `File.close` は、変わらない。

### D3: ブロックする読み取りがありうる `File`（パイプ・FIFO・端末・デバイス）の `close` は、待たない

- 通常ファイル以外の `File.close` は、G79 の形を保つ。ハンドルを直ちに無効にして成功を返し、記述子は、進行中の最後の読み書きが終わった時点で閉じる。
- 理由: パイプ・端末の読み取りは、書き手が何も書かなければ終わらず、`File.close` はその読み取りを中断しない。待つ形にすると、`close` が無期限に戻らなくなり、G79 より前には無かった停止を作る。
- Go との関係: この区別は、Go の `internal/poll.FD.Close` の分類とは、対応が逆である。Go が `csema` で待つのは、poller に登録した非ブロッキングの記述子だけで、Linux と macOS の通常ファイルはブロッキングの分類（待たない）、poller に登録できるパイプは、待機を追い出してから待つ分類である。Tsuzuri の `File` の読み書きは、どれもブロッキングで、poller を使わない。パイプの読み取りは終わらない場合があり、`close` が中断できないので、待たない。通常ファイルの読み書きは終わるので、待つ。Go に合わせた区別ではなく、この理由による。
- 判定: POSIX は、`open` の直後に既にある `fstat` の `S_ISREG`。Windows は、`open` の直後の `GetFileType` が `FILE_TYPE_DISK` であること。どちらも、項目の `regular` に保存する。
  - Windows で `close` の時点に調べない理由: 同期ハンドルのパイプに読み取りが進行中の間は、`GetFileType` が、その読み取りの終了まで戻らない。
  - Windows の `open` の費用: `GetFileType` が 1 回増える。ディスクファイル以外では、ディレクトリの判定の `GetFileInformationByHandle` が 1 回減る（ディレクトリになりうるのは、ディスクファイルだけである）。
- 通常ファイルの読み書きは、ほかのプロセスの書き込みを待つことが無く、記憶装置の入出力の時間で終わるので、待つ。
- 標準入力・標準出力・標準エラーのハンドルは、これまでどおり `File.close` で閉じられない（`InvalidInput`）。

### D4: OS の close のエラーは、`close` の呼び出しが閉じた場合に、その結果として返す

- `Net.close`: 常に `close` の呼び出しが閉じるので、OS の close のエラーは、常に `Net.close` の結果になる（G80 では、進行中の呼び出しがある場合に捨てていた）。`EINTR` を成功として扱うことは、変えていない。
- `File.close`: 通常ファイルでは、`close` の呼び出しが閉じるので、OS の close のエラー（POSIX の `EIO`・`ENOSPC` など、書き込みの遅延したエラーを含む）は、`File.close` の結果になる。通常ファイル以外で、読み書きが進行中の場合だけ、遅延した close のエラーは、報告先が無いので捨てる（G79 のまま）。

### 採らなかった形と理由

- 最後に数を減らした者が閉じ、`close` はその完了を待つ形（G80 の形に、完了の通知を足す）: 閉じる者が 2 通りになり、`Net.send_file` の `tz_net_unpin` が `TZ_BLOCKING_EXIT` の後に残る。P が 1 つのとき、pin を持つ tzroutine は P を待ち、`close` は P を持ったまま待つので、停止する。
- `close` が、待つ代わりに、短い休止を繰り返して数を確かめる形: 起床が最大で 1 周期遅れ、待つ間 CPU を使う。
- 項目ごとの条件変数: 項目の大きさが増える（G83 で 24 バイトから 32 バイトになった）。待つ `close` はまれなので、プロセスに 1 つの条件変数で足りる。起床は、数がちょうど `TZ_NET_PIN_CLOSING` になったときだけなので、ほかの `close` の余分な起床も、まれである。
- `File.close` が、すべての種類のファイルで待つ形: D3 の理由で採らない。
- `File.close` が、通常ファイルでも待たない形: Windows で、`File.close` の直後の排他オープンが `ERROR_SHARING_VIOLATION` になることを、実測で確かめた（「手順 1」）ので、採らない。

### 範囲の確認

- `Net.send_file` は、送るファイルの記述子の複製を、呼び出しの間、自分で持つ（E26）。そのため、送信中のファイルへの `File.close` は、`Net.send_file` を待たず、複製は `Net.send_file` の終了で閉じる。これは、この変更の前から同じである。
- 待機の中の呼び出し（`Net.read` の待機など）は、pin を持たずに待ち、`close` で起床して `InvalidInput` を返す（G83）。`poll` に回っていた待機は、`close` が起床させて、`poll` から抜けるまで待つ（D1）。netpoller が待たせていた待機は、`close` が起床させるが、待たない。
- 未確認の事項: Linux の io_uring の netpoller は、常設の poll の取り消しが成立しない場合に、kernel がソケットを保持し続ける可能性がある（[G87](../G87-net-pr26-keepalive-flaky-on-linux-x64-ci.md) の仮説 1。未検証）。その場合、`close` が戻った後も、ソケットはアドレスを保持し、FIN を送らない。`close` の後の `AddressInUse` が無いことの保証は、進行中のシステムコールと `poll` の待機が原因の場合に限る。epoll と kqueue の登録は、ソケットを保持しない。

## 実装と検証（2026-12-10）

### 手順 1: 検査と、修正の前の結果

検査は、どれも、進行中の呼び出しを計装で止めた状態で、別のスレッドから `close` を呼び、`close` が戻った時点の状態を調べる。

- `Net`（`tests/net.mjs` の `runtime` のブロックの計装ハーネス）
  1. `tz_g80_cases`: 5 種類の呼び出し（`write`、`write_vectored`、`read`、`read_into`、`accept`）が pin を数えた時点で、別のスレッドが `close` を呼ぶ（`tz_g82_close_behind`）。`close` が、数が残っている間に戻らず、記述子も閉じないことと、呼び出しの終了の後に、結果 0 で戻り、戻った時点で記述子の close が 1 回済んでいること（`tz_g82_close_end`）を検査する。listener の場合は、`close` が戻った直後に、同じスレッドが同じポートへ `listen` し、成功することも検査する。
  2. `tz_g80_orders`: `close` と pin の順序の 4 通り（G80）。数えられた後の `close`（順序 1、再利用された項目の順序 3）は、1. と同じ検査をする。2 つのスレッドの順序 4 は、`close` が待機に入ること（計装した `net.c` が、条件変数の待機の直前に `tz_g82_at` を呼ぶ）を合図に、数えられた呼び出しを進め、`close` が戻った時点で記述子の close が済んでいることを検査する。
  3. `tz_g82_send_file`: `Net.send_file` が `TZ_BLOCKING_EXIT` に入った時点（hook）で、別のスレッドが stream を `close` する。`close` が、`TZ_BLOCKING_EXIT` の終了を待たずに戻ることを、監視（20 ms の休止を 1,000 回）つきで検査する。
  4. `tz_g82_at` は、`close` の待機が `TZ_BLOCKING_ENTER`／`TZ_BLOCKING_EXIT` の中にあること（hook で数えた深さが 1 以上）も検査する。
- `File`（`tests/os_runtime.c`。`tests/os_api.rs` の `a_close_during_a_read_or_write_does_not_reach_another_file` が、ホストの clang でビルドして実行する）
  1. `write_slice`・`write`・`read_into`・`read` の各段階: 読み書きが `uses` を数えた時点で、別のスレッドが `close` を呼ぶ（`close_behind`）。`close` が、読み書きの終了まで戻らないことと、戻った時点で結果が 0 で、記述子（Windows は `HANDLE`）が閉じていること（`close_ended`）を検査する。
  2. `pipe` の段階: 何も書かれないパイプ（Windows は名前つきパイプ、POSIX は FIFO）を読んでいる間に、別のスレッドが `close` を呼ぶ。`close` が待たずに 0 で戻り、その時点で記述子が開いていること、その後に 1 バイトを書くと、読み取りがそれを受け取り、記述子が閉じて、表が解放されることを検査する。
- tzroutine（`tests/net.mjs` の `tzroutine` のブロックのプログラム `g82-close-during-calls`）: 40 回、3 つの tzroutine が、同じ接続に対して `Net.send_file`（1 MiB のファイル）、`Net.write_slice`、相手側の `Net.read_into` を、エラーか終端まで繰り返し、主の tzroutine が 1 ms 後に stream を `Net.close` する。120 個の呼び出しが全部終わることを、P が 1 個と 4 個、`-O0` と `-O3`、netpoller の各方式で検査する（1 回の実行の期限は 120 秒）。

修正の前の結果（Windows 11 x64、MSVC。新しい検査と、修正の前の `net.c`・`os.c`・`os-windows.h` の組み合わせ）。

- `Net` の計装ハーネスは、最初の場合で失敗した: `Assertion failed: !atomic_load(&tz_g82_closer.done) && "a close does not return while a call is counted in its slot"`。
- 検査を記録だけに変えた一時的なハーネスでは、数えられた呼び出しの間の `close` が、全部の場合で、結果 0、記述子の close 0 回のまま戻った。
  - listener の場合: 直後の、同じポートへの `listen` が、`AlreadyExists` の種類のエラー（システムのコード 10048、`WSAEADDRINUSE`）で失敗した。「現状」の 1 つ目の場合の再現である。
  - `Net.send_file` の場合: `TZ_BLOCKING_EXIT` の間の `close` が、記述子の close 0 回のまま戻った。「現状」の 2 つ目の場合の再現である。
- `File`: `tests/os_runtime.c` は、`write_slice` の段階で失敗した（`os_runtime: stage write_slice: line 272: !atomic_load(&closer_done)`）。
- 「現状」の 3 つ目の場合の実測（Windows 11 x64。読み取りが進行中のファイルを `File.close` した直後に、Win32 の API を直接呼ぶ一時的なプログラム）: 共有モード 0 の排他オープンは `ERROR_SHARING_VIOLATION`（32）で失敗し、改名と削除は成功した（ランタイムが、`FILE_SHARE_READ`・`FILE_SHARE_WRITE`・`FILE_SHARE_DELETE` で開くため）。削除の後の、同じ名前の `CREATE_NEW` は成功した。

### 手順 2・3: 採用した形

「決定事項」の D1 から D4 のとおり。

### 検査の検出力

- 「`close` が、`TZ_BLOCKING_ENTER` を呼ばずに待つ」ランタイム: 計装ハーネスが `Assertion failed: tz_g82_blocking > 0 && "a close waits inside TZ_BLOCKING_ENTER and TZ_BLOCKING_EXIT"` で失敗した。
- 「`Net.send_file` が、`TZ_BLOCKING_EXIT` の後に pin を外す」ランタイム: 計装ハーネスが、監視の後に `g82: the close of a stream did not return while its send_file was leaving its system call` で失敗した。
- 「`File.close` が、すべての種類のファイルで待つ」ランタイム: `tests/os_runtime.c` が、`pipe` の段階の監視（`waited < 3000`）で失敗した。
- プログラム `g82-close-during-calls` は、Windows では、上の 2 つの `Net` の変異を同時に入れたランタイムでも停止しなかった（`TransmitFile` の要求の発行が短く、pin を持つ tzroutine が P を待つ状態に、`close` が重ならなかった）。そのため、P が 1 つでの停止が無いことの決定的な根拠は、計装ハーネスの 2 つの検査であり、このプログラムは、実際のスケジューラーでの通過を確かめる検査である。Linux の `sendfile` は、1 MiB の送信の間、システムコールの中にいる時間が長いので、検出力は Windows より高いと見込むが、確かめていない。
- 変異は、どれも確認の後に戻した。

### 検証

実行したもの（Windows 11 Enterprise 10.0.26300、x64。コンパイラーは、この変更の木の dev ビルド）。

| 実行 | MSVC（clang 22.1.8） | MinGW（同梱の Zig の clang 21.1.0） |
| --- | --- | --- |
| `node tests/net.mjs target/debug/tsuzuri.exe runtime` | 通過 | 通過 |
| 同 `resolve` | 通過 | 通過 |
| 同 `portable` | 通過 | 通過 |
| 同 `tzroutine`（`g82-close-during-calls` を含む） | 通過 | 通過 |
| 同 `address` | （`vscode.yml` の MSVC の step に無い） | 通過 |
| `cargo nextest run --locked --test suite_stdlib a_close_during`（1 件を実行） | 通過 | 通過 |
| `node tests/os.mjs target/debug/tsuzuri.exe` | 通過 | 通過 |

- `sh scripts/check-runtime-includes.sh` が通過した。

交差コンパイルだけを行ったもの（実行はしていない）。

- Zig 0.16.0 の `zig cc -std=c11 -Wall -Wextra -Werror -O2 -pthread` で、`x86_64-linux-gnu`・`aarch64-linux-gnu`・`x86_64-linux-musl`・`aarch64-linux-musl`・`aarch64-macos`・`x86_64-macos` に対して、`src/runtime/net.c`、計装ハーネス（`tests/net.mjs` が生成する 2 つのファイル）、`tests/net_runtime.c`（`tests/net.mjs` と同じ置き換えをした `net.c` と合わせて）、`tests/os_runtime.c`（`src/runtime/os.c` を取り込む）を、コンパイル（ハーネスと `net_runtime.c` はリンクまで）し、警告とエラーが無いことを確かめた。
- POSIX の分岐（`pthread_cond_wait`・`pthread_cond_broadcast`、`S_ISREG`、macOS と Linux の `sendfile` の後の `tz_net_unpin` の位置、`tests/os_runtime.c` の FIFO の段階）は、Windows の分岐と同じ構造で書き、読み直したが、実行はしていない。

CI で確認するもの。

- macOS・Linux の `node tests/net.mjs <tsuzuri> runtime`（plain、ASan と UBSan、`TSUZURI_TSAN=1` の ThreadSanitizer）と `tzroutine`（kqueue、io_uring、epoll の各方式）: `vscode.yml` の `Net sockets and WebAssembly`。
- macOS・Linux の `os_api::a_close_during_a_read_or_write_does_not_reach_another_file`（`ci.yml` の `rust` と、`targets.yml`）。
- Windows の `vscode.yml` の 2 つの step（`runtime`・`tzroutine`）と、`windows.yml`・`vscode.yml` の `tests/os.mjs`。
- `tests/os.mjs` の POSIX・WASI の部分は、CI のワークフローに無い。macOS か Linux の実機で `node tests/os.mjs <tsuzuri>` を実行して確認する。

### レビューの指摘への対応（2026-12-10）

独立レビューの指摘を、このチケットの変更に反映した。

指摘: Linux で、`poll` に回った待機が進行中のソケットを `close` すると、`close` が戻った時点で、ソケットがまだ生きている。

- 場面: スレッド T1 が `Net.accept listener None` を `poll` で待っている（tzroutine でないスレッド、または同じ listener の 2 人目の `accept`）。T2 が `Net.close listener` と、同じアドレスへの `Net.listen` を続けて呼ぶ。
- 修正の前の動作: `close` は待機に通知し、pin が無いので記述子をすぐに閉じて戻る。Linux の `poll` は、呼び出しの間、対象のファイルへの参照を自分で保持する（`fs/select.c` の `__pollwait`）。そのため、listener のソケットは、T1 が実行されて `poll` を抜けるまで、アドレスを保持する。T2 の `listen` は `EADDRINUSE` になりうる。stream では、FIN の送信が同じだけ遅れる。
- コードでの確認: 修正の前の `tz_net_close_handle` は、`tz_net_wake_waiters`（印と通知だけ）の後、`tz_net_close_slot` が `pins` だけを見て記述子を閉じていた。待機が `poll` を抜けたことを確かめる箇所は無く、指摘は成立する。初版の「待機は記述子について何も保持しない」という前提は、Linux の `poll` では誤りだった。
- 修正: `close` は、起床させた `poll` の待機が `poll` から抜けるまで待ってから、記述子を閉じる（D1・D2 に追記した形。`pins` で数え、既存の `tz_net_close_lock`・`tz_net_close_idle` を使う）。
  - 既存のロックと条件変数を使う理由: 起床させた待機は「記述子へのシステムコールの中にいる呼び出し」と同じ性質（記述子を保持し、有限の時間で終わる）で、`close` の待機の条件（`pins` がちょうど `TZ_NET_PIN_CLOSING`）を変えずに済む。項目の大きさ（32 バイト）も変わらない。
  - 費用: `poll` の待機が無いソケットの `close` は、変わらない（`waiters` の読み取り 1 回）。即時の送受信も変わらない（PR11 の計装ハーネスの計数は同じ）。`poll` の待機があるソケットの `close` に、待機 1 つにつき atomic の加算 1 回と、待機が抜けるまでの条件変数の待機が増える。
  - 2 つの `close` の同時の呼び出し: `tz_net_forget` が項目を渡すのは片方だけなので、数えるのも待つのも片方だけである。
  - 期限と同時の起床: 印を付けるのも、待機が一覧を抜けるのも、`tz_net_wait_lock` の中である。待機が先なら、`close` はその待機を見ず、数えない。`close` が先なら、待機は印を見て、数を減らす。
  - 項目の再利用: `close` が項目を空きに戻すのは、数が 0 になって記述子を閉じた後なので、数えた待機が残っている間に、項目が別のソケットに渡ることは無い。
  - P が 1 個: `close` は区間の中で待ち、起床した待機は、`TZ_BLOCKING_EXIT` の前に数を減らす（G83 のチケットの「レビューの指摘への対応」）。どちらも P を必要としない。
  - POSIX と Windows は、同じ構造である。Windows の `WSAPoll` は `closesocket` で起床するが、修正の後は、待機が抜けるまで `closesocket` を呼ばないので、Windows でも通知用のソケットで起床する。
- 通知が届かない場合（通知用の記述子への書き込みの失敗）は、修正の前は待機だけが戻らなかったが、修正の後は `close` も戻らない。書き込みは、未読が無い状態からの 1 バイトで、失敗する条件は見つかっていない。
- 検査（`tests/net.mjs` の `runtime` のブロックの計装ハーネス、`tz_g83_waits`）:
  1. 待機が一覧に入り、`poll` を呼ぶ直前（計装の `tz_g83_at`）に、別のスレッドが `close` を呼ぶ（`tz_g82_close_behind`）。`close` が、待機が抜ける前に戻らず、記述子も閉じないことと、待機が `InvalidInput` で終わった後に、`close` が結果 0 で戻り、戻った時点で記述子の close が 1 回済んでいること（`tz_g82_close_end`）を検査する。stream・UDP・listener の 3 種類で、listener は、`close` が戻った直後に、同じスレッドが同じポートへ `listen` し、成功することも検査する。G83 の「待機のスレッド自身が閉じて、別のソケットを開く」検査は、この検査に置き換えた（修正の後は、自分の待機を待つ形になって成立しない。また、待機が `poll` する番号を別のソケットが得る状態そのものが無くなる）。
  2. 待機が実際に `poll` の中にいる状態（`poll` の直前の印から 100 ms 後）で listener を `close` し、直後に同じポートへ `listen` して、成功することを検査する。
  3. `tz_net_wait_end` が区間の中で呼ばれること（`tz_g83_leaving`）。
- 修正の前の結果（Windows 11 x64。新しい検査と、`pins` の加算と減算を外したランタイムの組み合わせ。MSVC 6 回、MinGW 3 回）: 9 回とも、1. が `Assertion failed: !atomic_load(&tz_g82_closer.done) && "a close does not return while a call is counted in its slot"` で失敗した。2. は 9 回とも通過した。Windows では、`WSAPoll` の最中の listener を `closesocket` した直後の `listen` が成功する（`WSAPoll` は、閉じたソケットのアドレスを保持しない）。指摘の `EADDRINUSE` は、Windows では再現しない。Linux での 2. の失敗は、この環境では実行できないので、確かめていない。
- あわせて、`tz_net_close_slot` の 2 つの区間（待機と、記述子の close）を 1 つにした。
- 文書の訂正:
  - 「`close` の後に `AddressInUse` が起きない」という記述を、保証の範囲（進行中のシステムコールと `poll` の待機）に合わせ、io_uring の netpoller の未確認の事項（G87）を書いた。
  - `File.close` の直後の排他オープンの記述に、送信中の `Net.send_file` が独自の参照を保持すること（Windows は `ReOpenFile` のハンドルなので、排他オープンは共有違反になる）を足した。
  - Go との比較を訂正した（D3）。初版の「Go と同じ区別」は誤りで、Go の分類とは対応が逆である。
- 検証（Windows 11 x64、この変更の木の dev ビルド）: `node tests/net.mjs target/debug/tsuzuri.exe` の `runtime`・`resolve`・`portable`・`tzroutine` が、MSVC と MinGW で通過した（MinGW は `address` も）。`sh scripts/check-runtime-includes.sh` が通過した。6 つの POSIX の対象への交差コンパイル（上と同じコマンド。`src/runtime/net.c`、計装ハーネス、`tests/net_runtime.c`）は、警告とエラーが無かった。`os.c`・`os-windows.h` は変更していない。macOS・Linux での実行（特に、Linux の 2. の検査）は、CI の `vscode.yml` の `Net sockets and WebAssembly` による。
