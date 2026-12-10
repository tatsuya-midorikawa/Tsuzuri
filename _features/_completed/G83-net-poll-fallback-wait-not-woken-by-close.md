# G83: netpoller を使わない `Net` の待機（`poll`）が、`Net.close` で起床せず、再利用された記述子の番号を待ちうる

| 項目 | 内容 |
| --- | --- |
| ID | G83 |
| 優先度 | P3（誤った送受信は起きない。待機の後に `tz_net_still_open` と pin が、閉じたハンドルを見つける。期限の無い待機が、`close` の後も、その番号の次の準備まで戻らない） |
| 規模 | M（`poll` の待機を `close` から起こす経路を、POSIX と Windows で入れる） |
| 依存 | [G80](G80-net-socket-resolve-then-use-race-on-concurrent-close.md), [TZ08](TZ08-blocking-calls-netpoller.md) |
| 後続 | – |
| 関連 | [G82](../G82-close-returns-before-deferred-descriptor-close.md) |
| 状態 | done（2026-12-10。`poll` に回る待機を、項目ごとの待機の一覧と、プロセスに 1 つの通知用の記述子で、`close` から起床させる。Windows 11 x64 の実機で、MSVC と MinGW の両方の toolchain で確認した。macOS と Linux は、交差コンパイルまでで、実行は CI による。末尾の「実装と検証（2026-12-10）」） |
| 起票 | 2026-12-10（バッチトレイン 12 の G80 の実装と独立レビューで発見。G80 の範囲は「待機を挟まない合間」なので、分離して起票） |
| 承認 | 不要（文書が書いている動作「待っている呼び出しは `close` で `InvalidInput` を返す」を、netpoller を使わない待機にも広げる） |
| 主な影響ファイル | `src/runtime/net.c`, `tests/net.mjs`, `tests/net_runtime.c`, `docs/language/02-io-trap-debug-test.md`, `docs/architecture/02-build-cache-and-platform.md`（`src/runtime/tzroutine.c` は変更していない） |

## 現状

- `src/runtime/net.c` の `tz_net_wait_ctx` は、netpoller の hook（`tzr_netpoll_wait_ctx` など）が -1 を返すと、`tz_net_poll`（`poll`、Windows は `WSAPoll`）で待つ。hook が -1 を返すのは、tzroutine でないスレッドの `Context` を取らない呼び出し、`syscall_depth > 0` の中の待機、同じ向きの待機者がすでにいるソケットへの 2 人目の待機、などである。
- この `poll` は、別のスレッドが記述子を閉じても起床しない。
  - darwin-arm64 の実測（2026-12-10、G80 の作業中）: `poll(fd, 3000 ms)` の最中に別スレッドが `close(fd)` しても起床せず、3,001 ms（UDP）と 3,004 ms（listener）で時間切れになった。
  - Linux も同じ動作として知られている（実行では確かめていない）。Windows の `WSAPoll` は確かめていない。
- そのため、期限の無い待機（`timeout` が -1）は、`Net.close` の後も戻らない。期限のある待機は、期限で戻って `InvalidInput`（`EBADF`）を返す。
- さらに、`EAGAIN` の後から `poll` までの間にハンドルが閉じられ、別のソケットが同じ番号を得ると、`poll` はそのソケットの準備か期限まで待つ（コードの読解による。実行での再現は確かめていない）。
- `docs/language.md` の `Net` の段落は、G80 で「`close` で起こされるのは netpoller で待つ tzroutine。それ以外の待機は、期限かその番号の次の準備で戻って `InvalidInput`」と、今の動作のとおりに書いてある。

## 進め方

1. 期限の無い `Net.read` を tzroutine でないスレッドで待たせ、別のスレッドが `Net.close` する検査を書き、戻らないことを記録する（検査は期限つきの監視で失敗させる）。同じ向きの 2 人目の待機者の場合も足す。
2. `close` が `poll` の待機を起こす形を決める。候補: 待機を `close` の通知用の記述子（`pipe`・`eventfd`、Windows は event）と合わせて `poll` する。待機の登録を netpoller に一本化し、2 人目の待機者も netpoller で待てるようにする。`close` の前に `shutdown` を呼ぶ形は、UDP と listener で起床しないので採らない。
3. 即時の経路（待機に入らない送受信）に、ロック・時計の呼び出し・システムコールを足さない（PR11 の計装ハーネス）。
4. 文書の `Net` の段落を、新しい動作に合わせる。

## 受け入れ条件

- [x] 手順 1 の検査が、修正の前に失敗し、修正の後に macOS・Linux で通過する（Windows は、`runtime` のブロックが CI で走るようになってから。[G84](G84-net-runtime-block-not-run-on-windows-ci.md)）。Windows の実機では、修正の前の失敗（記述子の番号の再利用の 3 件）と、修正の後の通過を確認した。実装と検査の追加は完了した。macOS・Linux での失敗と通過は、CI の `vscode.yml` の `Net sockets and WebAssembly`（`runtime`・`tzroutine`）で確認する。
- [x] PR11 の計装ハーネスが通過する（Windows の実機、MSVC と MinGW。即時の送受信の、時計の呼び出しとロックの取得の計数は、変更の前と同じ）。
- [x] `docs/language.md` と `Tsuzuri-Reference` の、待機と `close` の記述を、新しい動作に合わせている。章の原稿（`docs/language/02-io-trap-debug-test.md`、`docs/architecture/02-build-cache-and-platform.md`）は更新した。`docs/language.md`・`docs/architecture.md` の再生成はバッチトレインの統合で行い、`Tsuzuri-Reference`（`docs/stdlib/sys/net.md`）の更新は、統合の後に行う。

## 対象外

- `close` が、遅延した記述子の close の完了を待つこと（[G82](../G82-close-returns-before-deferred-descriptor-close.md)）。
- `--wasm-feature net` の Node.js のグルー。

## 実装と検証（2026-12-10）

### 実測で分かったこと（Windows 11 x64）

- Windows の `WSAPoll` は、別のスレッドの `closesocket` で起床する。期限の無い `WSAPoll` の最中に、300 ms 後に別のスレッドが `closesocket` すると、約 312 ms で 1 を返し、`revents` は `POLLNVAL`（0x4）だった（UDP・listener・接続済みの stream の 3 種類）。「現状」の「Windows の `WSAPoll` は確かめていない」への回答である。
- Windows は、閉じた `SOCKET` の値を、直後に開いたソケットへ再利用する（実測で、閉じた直後の `socket` が同じ値を得た）。そのため、「`EAGAIN` の後から `poll` までの間に閉じられ、別のソケットが同じ番号を得る」場合は、Windows でも起こる。

### 手順 1: 検査と、修正の前の結果

- `tests/net.mjs` の `runtime` のブロックの計装ハーネスに `tz_g83_waits` を足した。計装した `net.c` は、待機の `poll` の直前に `tz_g83_at(handle)` を呼ぶ。待機は、どれも期限なし（-1）で、netpoller の hook が無い（スケジューラーが無い）ので `poll`／`WSAPoll` に回る。待機が終わらない場合は、監視（20 ms の休止を 1,000 回）が `g83: … did not end after the close of its handle` を出して失敗させる。
  1. 1 つのスレッドが stream の `read_into`、UDP の受信、listener の `accept` で待ち、`poll` に達してから 100 ms 後に、主スレッドが `close` する（3 件）。
  2. 2 つのスレッドが同じ stream の読み取りで待ち、主スレッドが `close` する（同じ向きの 2 人目の待機者。1 件）。
  3. 待機が `poll` に入る直前（ハンドルが開いていることを見た後）に、ハンドルを閉じ、何も届かない UDP ソケットを開く（3 件）。POSIX では、新しいソケットが、閉じた記述子の番号を得たことも検査する。
- `tests/net.mjs` の `tzroutine` のブロックに、プログラム `g83-second-waiter` を足した。2 つの tzroutine が、同じ stream を `Net.read stream 16 Maybe.None` で待ち（2 人目は、netpoller が引き受けないので `poll` に回る）、主の tzroutine が 50 ms 後に `Net.close` する。両方の読み取りが `InvalidInput` で終わることを、P が 1 個と 4 個、`-O0` と `-O3`、netpoller の各方式で検査する。2 人目が実際に `poll` の経路に入ることは、その経路に印字を入れた一時的なランタイムで確かめた（確認の後、戻した）。
- 修正の前の結果（Windows、MSVC と MinGW）: 1. と 2. は通過した（上の実測のとおり、Windows は `closesocket` で `WSAPoll` が起床するため）。3. は、3 件とも監視で失敗した（`g83: a wait whose handle was closed before its poll on a stream did not end after the close of its handle`）。macOS と Linux は、この環境では実行できないので、1. と 2. が修正の前に失敗することは、「現状」の darwin-arm64 の実測（`poll` が `close` で起床しない）を根拠とし、実行での確認は CI による。

### 手順 2: 採用した形

- `poll` に回る待機は、`poll` の間だけ、項目（`tz_net_slot`）の待機の一覧 `waiters` に入り（`tz_net_wait_begin`。待機の記録 `tz_net_waiter` は、待機のスタック上）、ソケットの記述子と、プロセスに 1 つの通知用の記述子の 2 つを `poll` する。`close` は、ハンドルを無効にした後で `waiters` を読み、待機があれば一覧から外して印を付け、通知用の記述子を読み取り可能にする（`tz_net_wake_waiters`）。待機は `poll` から戻ると印を見て、閉じたハンドルのエラーを返す（`tz_net_wait_end`）。
- 順序の保証: `close` は「`state` を書く → `waiters` を読む」、待機は「`waiters` に入る → `state` を読む」の順で、4 つとも逐次一貫の atomic である（G80 の `tz_net_pin` と同じ形）。`close` が待機を見るか、待機が閉じたハンドルを見て `poll` を始めないかの、どちらかになる。これで、「閉じた記述子の番号を得た別のソケットを待つ」場合も無くなる。
- 通知用の記述子: POSIX は `pipe`（Linux は `pipe2`。`O_CLOEXEC` と `O_NONBLOCK`）。Windows は、自分自身に `connect` した loopback の UDP ソケット（`WSAPoll` が待てるのはソケットだけで、event は待てないため）。最初の `poll` の待機で作り、プロセスの終了まで閉じない。記述子の消費は、プロセスで POSIX が 2 個、Windows が 1 個である。
- 通知用の記述子は、起床させた待機の数（`tz_net_wake_pending`）が 0 に戻るまで、読み取り可能なままである。その間は、プロセスのほかの `poll` の待機も 1 回起床し、印が無いので、ソケットだけを最大 1 ms `poll` して、待機をやり直す。この費用は、`close` が `poll` の待機を起床させるときだけ生じる。
- 費用: `poll` の待機が無いソケットの `close` に足されるのは、ポインターの読み取り 1 回である（ロックもシステムコールも無い）。即時の送受信（待機に入らない経路）は変わらない。`poll` に回る待機 1 回に、`tz_net_wait_lock` の取得 2 回と、`poll` の記述子 1 個が足される。項目の大きさは 24 バイトから 32 バイトになる（静的な最初の chunk は 6,144 バイトから 8,192 バイト）。
- 通知用の記述子を作れない場合（記述子の上限など）、待機は、そのシステムのエラーで終わる。

採らなかった形と理由。

- 待機ごとの `eventfd`・`pipe`: 待機 1 回にシステムコールが 2 回以上増え、待機の数だけ記述子を消費する（macOS の既定の上限は 256）。
- 短い期限の `poll` の繰り返し（期限の無い待機を、数 ms ごとの確認に変える）: 待機中の CPU の使用が増え、起床が最大で 1 周期遅れる。
- `close` の前の `shutdown`: UDP と listener で起床しない（チケットの記述のとおり）。
- 待機の登録を netpoller に一本化する形: tzroutine でないスレッドと、`syscall_depth > 0` の中の待機は、netpoller で待てない（停止させる tzroutine が無い）ので、`poll` の経路は残る。2 人目の待機者だけを netpoller に移しても、この欠陥は残る。
- Windows だけ `WSAPoll` の起床に任せる形: 記述子の番号の再利用の場合（上の 3.）が Windows でも起こるので、POSIX と同じ形にした。

### 手順 3・4 と、検証

- 即時の経路: 変更していない。PR11 の計装ハーネスの計数（即時の送受信で、時計の呼び出しとロックの取得が 0 回）は、変更の前と同じで通過した。
- 文書: `docs/language/02-io-trap-debug-test.md` の `Net` の段落を、「待機中の呼び出しは、netpoller の待機も `poll` の待機も、`close` で起床して `InvalidInput` を返す。期限の無い待機も終わる」に直した。`docs/architecture/02-build-cache-and-platform.md` に、仕組みと費用を書いた。`docs/language.md`・`docs/architecture.md` は生成物なので、バッチトレインの統合で再生成する。
- `tests/net_runtime.c`（POSIX だけ）: 各検査は、前後で、開いている記述子の数が同じことを確かめる。通知用の `pipe` は、最初の `poll` の待機で開いて閉じないので、`main` の準備の部分で `poll` の待機を 1 回行い（1 ms の `accept` の時間切れ）、基準の数に含めた。

実行したもの（Windows 11 Enterprise 10.0.26300、x64。コンパイラーは、この変更の木の dev ビルド）。

| 実行 | MSVC（clang 22.1.8） | MinGW（同梱の Zig の clang 21.1.0） |
| --- | --- | --- |
| `node tests/net.mjs target/debug/tsuzuri.exe runtime` | 通過（3.9 秒） | 通過（4.5 秒） |
| 同 `resolve` | 通過 | 通過 |
| 同 `portable` | 通過 | 通過 |
| 同 `tzroutine`（`g83-second-waiter` を含む） | 通過 | 通過 |
| 同 `address` | （`vscode.yml` の MSVC の step に無い） | 通過 |

- 検査の検出力: 通知用の記述子への `send` を外したランタイムでは、上の 3. が監視で失敗した（待機が、再利用された番号のソケットを待ち続ける）。確認の後、戻した。
- `sh scripts/check-runtime-includes.sh` が通過した。

交差コンパイルだけを行ったもの（実行はしていない）。

- Zig 0.16.0 の `zig cc -std=c11 -Wall -Wextra -Werror -O2 -pthread` で、`x86_64-linux-gnu`・`aarch64-linux-gnu`・`x86_64-linux-musl`・`aarch64-linux-musl`・`aarch64-macos`・`x86_64-macos` に対して、`src/runtime/net.c`、計装ハーネス（`tests/net.mjs` が生成する 2 つのファイル）、`tests/net_runtime.c`（`tests/net.mjs` と同じ置き換えをした `net.c` と合わせて）を、コンパイルとリンクまで行い、警告とエラーが無いことを確かめた。

CI で確認するもの。

- macOS・Linux の `node tests/net.mjs <tsuzuri> runtime`（plain、ASan と UBSan、`TSUZURI_TSAN=1` の ThreadSanitizer）: `tz_g83_waits` の全 7 件と、`tests/net_runtime.c` の記述子の数の検査。POSIX の分岐（`pipe`・`pipe2`、`poll` の 2 つ目の記述子）は、この実行が最初の実行になる。
- macOS・Linux の `node tests/net.mjs <tsuzuri> tzroutine`（`g83-second-waiter`。kqueue、io_uring、epoll の各方式）。
- Windows の `vscode.yml` の 2 つの step（[G84](G84-net-runtime-block-not-run-on-windows-ci.md) で `runtime` を足した）。

### レビューの指摘への対応（2026-12-10）

独立レビューの指摘 2 件を、このチケットの変更に反映した。

- `tz_net_wait_end` の位置: `poll` の後の `tz_net_wait_end`（一覧からの離脱と、`tz_net_wake_pending` の減算）を、`TZ_BLOCKING_EXIT` の後から前に移した。
  - 指摘の内容: P が 1 個で、2 つの tzroutine が別々のソケットを `poll` で待っているとき、片方のソケットの `close` は両方を `poll` から起床させる。起床の対象でない側が先に P を得ると、通知用の記述子が読み取り可能な間、1 ms の `poll` を繰り返す。その `TZ_BLOCKING_EXIT` は、sysmon が P を取り上げていなければ、同じ P をそのまま取り直す。起床の対象の側は P を得られず、`tz_net_wake_pending` が 0 に戻らないので、この状態が続く。
  - コードでの確認: `src/runtime/tzroutine.c` の `tzr_retake` が P を取り上げるのは、同じ呼び出し（同じ `syscall_tick`）に sysmon の 2 周の間とどまった P だけである。1 ms ごとに呼び出しをやり直す P は、sysmon の周期が 1 ms 以上のとき、取り上げの対象にならない。指摘は成立する。
  - 修正: `tz_net_wait_end` は P を必要としない（mutex と、通知用の記述子の非ブロッキングの読み取りだけ）ので、`TZ_BLOCKING_ENTER`／`TZ_BLOCKING_EXIT` の区間の中で呼ぶ。起床した待機は、P を待つ前に一覧を抜け、通知用の記述子を読み捨てる。
  - 検査: 計装ハーネスが、`tz_net_wait_end` の入口で、呼び出しのスレッドが区間の中にいること（hook で数えた深さが 1 以上）を検査する（`tz_g83_leaving`）。深さを数える hook は G82 で足したものなので、この検査は G82 のコミットに含まれる。`tz_net_wait_end` を `TZ_BLOCKING_EXIT` の後に戻したランタイムでは、`Assertion failed: tz_g82_blocking > 0 && "a wait that polled leaves the list of its slot inside TZ_BLOCKING_ENTER and TZ_BLOCKING_EXIT"` で失敗した（Windows、MSVC。確認の後、戻した）。
- Windows の通知用のソケット: `bind` の前に `SO_EXCLUSIVEADDRUSE` を設定した（listener と同じ）。設定が無いと、同じポートを共有したほかのプロセスのソケットが、通知の datagram を受け取りうる。
- 「手順 1」の 3.（待機が `poll` に入る直前に、待機のスレッド自身がハンドルを閉じ、別のソケットを開く検査）は、G82 で、別のスレッドが閉じる形の検査に置き換えた。G82 の後は、`close` が、起床させた待機が `poll` から抜けるまで記述子を閉じないので、待機が `poll` する番号を別のソケットが得る状態そのものが無くなる（G82 のチケットの「レビューの指摘への対応」）。
- 検証（Windows 11 x64、MSVC と MinGW）: `node tests/net.mjs target/debug/tsuzuri.exe` の `runtime`・`resolve`・`portable`・`tzroutine`（MinGW は `address` も）が通過した。6 つの POSIX の対象への交差コンパイル（上と同じコマンド）は、警告とエラーが無かった。macOS・Linux での実行は、CI による。
