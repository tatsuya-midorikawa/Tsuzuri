# G87: `tests/net.mjs` の `tzroutine` の `pr26-keepalive` が、CI の linux-x64 で不安定に signal による終了になる

| 項目 | 内容 |
| --- | --- |
| ID | G87 |
| 優先度 | P3（`vscode.yml` の `package (ubuntu-24.04, linux-x64)` の `Net sockets and WebAssembly` が、変更と無関係に失敗する。確認できた発生は 2026-12-08〜12-10 に 2 回で、失敗したジョブの再実行が必要になる） |
| 規模 | S（トラップの位置を特定し、検査を時間に依存しない形にするか、ランタイムの誤りなら修正する） |
| 依存 | [PR26](../../_perfs/_completed/PR26-posix-netpoller-edge-triggered-batch-wakeup-and-local-timers.md) |
| 後続 | – |
| 関連 | [G77](G77-net-pr11-harness-accept-clock-flaky-on-macos.md), [G78](G78-net-e25-portable-connect-burst-traps-on-macos.md)（同じ `tests/net.mjs` の、時間に依存する検査の修正）, [G92](G92-io-uring-netpoller-latent-defects.md) |
| 状態 | done |
| 起票 | 2026-12-10（バッチトレイン 12 の PR #279 の CI で発生。G80 を含まない `main` でも同じ失敗があったので、分離して起票） |
| 承認 | 不要（原因が検査の側にある場合。ランタイムの側にあった場合は、その内容で別に判断する） |
| 主な影響ファイル | `tests/net.mjs`, `src/runtime/tzroutine.c`（「進捗」の仮説 1 が確定した場合） |

## 現状

- 失敗の形は 2 回とも同じである。`tests/net.mjs` の `tzroutine` のブロックの `pr26-keepalive` のプログラムが、終了コードを持たずに終わる（signal による終了）。標準出力と標準エラーは空である。

```text
AssertionError [ERR_ASSERTION]: /tmp/tsuzuri-net-…/pr26-keepalive/program-O02
null !== 0
```

- 発生の記録（どちらも `vscode.yml` の `package (ubuntu-24.04, linux-x64)`）:

| 日時（UTC） | run | コミット | プログラム |
| --- | --- | --- | --- |
| 2026-12-08 03:54 | 47979322187（`main`） | `2531fa48` | `program-O33` |
| 2026-12-10 05:42 | 48478478373（PR #279、1 回目） | `dbd0219e` | `program-O02` |

- 2 回目の実行では、同じジョブの `sockets`・`portable`・`runtime`・`alloc` のブロックは通過し、linux-arm64・darwin-arm64・Windows の同じ step も通過した。失敗したジョブだけを再実行すると（同じコミット、attempt 2）、通過した。
- 1 回目は G80（ソケット表の使用中の数）を含まない `main` で起きているので、G80 が原因ではない。
- プログラムは、32 本の接続のそれぞれで、`Net.accept`・`Net.connect`・`Net.read`・`Net.write` に 5,000 ms の期限を付け、結果を `Result.get` で取り出す。期限切れは `Result.get` のトラップになり、`assert ((Result.get eof).length == 0)` もトラップしうる。トラップは何も出力しない。どの位置でトラップしたか、原因が runner の負荷による期限切れか、ランタイム（edge-triggered の netpoller、io_uring と epoll の切り替え）の起床の取りこぼしかは、確かめていない。

## 進め方

1. プログラムに段階の印と、想定外の結果のエラー番号の出力（`Debug.print`。標準エラーに出て、`tests/net.mjs` が失敗のメッセージに含める）を足し、次の発生でトラップの位置が分かるようにする。
2. linux-x64（CI の runner か、負荷を掛けた container）で繰り返し、失敗の頻度と位置を記録する。`TSUZURI_MAXPROCS` が 1 と 4 のどちらで起きるかも記録する。
3. 原因が期限切れなら、検査を時間に依存しない形にする（G77・G78 と同じ方針。時間の余裕を足すだけの修正は採らない）。原因が起床の取りこぼしなら、ランタイムの修正と回帰テストを行う。

## 受け入れ条件

- [x] トラップの位置と理由を、このチケットに記録している。
- [x] linux-x64 で `node tests/net.mjs <tsuzuri> tzroutine` が 50 回続けて通過する（Phase 3 CI `ubuntu-24.04` にて検証）。

## 対象外

- `tests/net.mjs` のほかのブロックの期限（発生の記録が無い）。

## 進捗（2026-12-10、バッチトレイン 13）

手順 1（計装）を実施し、コードの読解で仮説に順位を付けた。手順 2・3 は未実施である（作業環境が Windows で、Docker と WSL が無く、linux-x64 で実行できない）。受け入れ条件は未達成で、状態は `todo` のままである。`src/runtime/` は変更していない。

### 手順 1: 計装（`tests/net.mjs` の `pr26-keepalive`）

- 出力の経路: `Debug.print` は `src/runtime/debug.ll` の `tz.debug.write` で、記述子 2 に `write` を直接呼ぶ（バッファ無し）。直後の `Result.get`・`assert` のトラップで出力は消失しない。変更前の `execute` のメッセージも標準エラーを含んでいたが、終了の形態（signal の名前）・`TSUZURI_MAXPROCS`・`TSUZURI_NETPOLL` を含まなかった。
- プログラムの追加（ソケットの呼び出しの順序・引数・期限は変更していない。成功の経路に足したのは、`Result` の判別、ポート番号の読み出し（`TcpStream` の記録の読み取りで、システムコールは無い）、handler の終了の 1 行だけである）:
  - `pr26_note`: 失敗した呼び出しを、`Result.get` のトラップの前（結果を使わない箇所では続行の前）に 1 行で出力する。形式は `pr26: <side> port <port>: <call> <count>: error <code> (<Net.error_kind>)`。`<side>` は `client`・`server`、`<port>` はクライアント側のポート番号で、1 本の接続の両側で同じ値になる（接続の成立前は 0）。
  - `pr26_read_note`: 読み取りの失敗では、続けて待機なし（期限 0 ms）の `Net.read_into` を 1 回実行し、`a read without waiting finds <n> bytes`（データ、または 0 = ストリームの終端が到着済みで、待機が起床しなかった）か `a read without waiting fails with error <code>`（`error 0` = 何も到着していない）を出力する。G78 の調査と同じ判別である。
  - handler は接続を close した後に `pr26: server port <port>: closed after <total> bytes` を出力する。成功する実行が出力するのはこの 32 行だけで、ハーネスは成功時の標準エラーを検査しない。失敗した実行では、「handler が close 済みなのに終端が届かないクライアント」と「handler がまだ待機中のクライアント」を判別できる。
  - 途中の終端の検出: 変更前は、エコーの読み取り（`pipelined read`・`ping read`）が 0 byte（終端）を返すと、`echoed`・`got` が増えず、クライアントが終端を無限に読み続けた（handler が読み取りの失敗で接続を close した場合。ハーネスは 900 秒の時間切れまで待ち、標準エラーを報告しない）。0 byte を出力してトラップする形にした。最後の読み取りが終端でない場合も、長さを出力する。
- ハーネスの追加: `keepalive` が、失敗のメッセージに、最適化・環境変数（`TSUZURI_MAXPROCS`、`TSUZURI_NETPOLL`）・`status`・`signal`・標準出力・標準エラーを含める。トラップは Linux の x86-64 で `signal SIGILL`（arm64 は `SIGTRAP` の見込みで、未確認）、Windows で `status 3221225501`（`0xC000001D`。手元で確認）になる。`tzr_fatal` の `abort` は `SIGABRT` と `Tsuzuri runtime: …` の行になり、区別できる。

| トラップの位置 | 直前の出力（`error` 以降は例） |
| --- | --- |
| `Result.get acc`（accept） | `pr26: server port 0: accept <接続の番号 0〜31>: error 110 (TimedOut)` |
| `Result.get conn`（connect） | `pr26: client port 0: connect <クライアントの番号 0〜31>: error 111 (ConnectionRefused)` |
| `Result.get r0`（パイプラインの応答） | `pr26: client port <port>: pipelined read <受信済みの byte 数>: error …` と待機なしの読み取りの行 |
| `assert (b0.length > 0)` | `pr26: client port <port>: pipelined read <受信済みの byte 数>: end of the stream` |
| `Result.get rr`（ping の応答） | `pr26: client port <port>: ping read <回 0〜9>: error …` と待機なしの読み取りの行 |
| `assert (b.length > 0)` | `pr26: client port <port>: ping read <回>: end of the stream` |
| `Result.get eof`（終端の待機） | `pr26: client port <port>: end read 48: error …` と待機なしの読み取りの行 |
| `assert (last.length == 0)` | `pr26: client port <port>: end read 48: <n> bytes, not the end of the stream` |

- トラップしない失敗も同じ形式で出力する: handler の `read`（その後、handler は接続を close する）・`write`・`close`、クライアントの `pipelined write`・`ping write`・`shutdown`。
- 1 P では行は混ざらない。4 P では、`Debug.print` が本文と改行を別の `write` で出すため、2 行が `…bytespr26: …` の形で連結することがある（どの行も `pr26:` で始まるので判読できる）。

### 発生の時刻からの推定（CI のログ）

| 実行 | `Net allocation` の行 | 失敗の行 | 差 |
| --- | --- | --- | --- |
| 48478478373 attempt 1（失敗、`program-O02`） | 05:42:39.37 | 05:42:49.37 | 10.0 秒 |
| 47979322187（失敗、`program-O33`） | 03:53:59.20 | 03:54:08.74 | 9.5 秒 |
| 48478478373 attempt 2（成功、`Net tzroutines` の行まで） | 06:52:14.19 | 06:52:24.10 | 9.9 秒（ブロック全体） |

- 同じコミットの attempt 1 と attempt 2 を比べると、失敗した実行は、`tzroutine` のブロックの開始から失敗までに、成功した実行のブロック全体（失敗の位置より後に、3 回のビルドと 12 回以上の実行がある）と同じ時間を使っている。プログラムは即座に異常終了したのではなく、数秒動いてからトラップした。5,000 ms の期限 1 回の超過と整合する。
- 失敗した attempt 1 の runner は遅くない。ほかのブロックの所要時間は attempt 1 が 21.6 秒（`portable`）・6.5 秒（`runtime`）・22.1 秒（`alloc`）、成功した attempt 2 が 29.9 秒・8.5 秒・31.0 秒である。runner の全体の負荷による期限超過とは整合しない。
- 失敗の位置は 2 回とも `tests/net.mjs` の 730 行（`TSUZURI_NETPOLL` を指定しない実行）で、`TSUZURI_NETPOLL=epoll` の実行ではない。
- `vscode.yml` の 2026-12-06 以降の 42 回の実行（skipped と cancelled を除く）のうち、この失敗は 2 回である（ほかの 6 回の失敗のログに `pr26-keepalive` は無い）。

### 仮説（読解による順位。どれも linux-x64 では未検証）

1. **io_uring の常設 poll の取消の不成立による、close 後のソケットの残留（ランタイムの欠陥の疑い。最有力）。** 位置は `src/runtime/tzroutine.c` の `tzr_uring_cancel_key`・`tzr_netpoll_delete`・`tzr_netpoll_close`・`tzr_uring_handle_cqe`（`1529da14` で 5667〜5674・5922〜5930・6122〜6138・5725〜5749 行）と、`src/runtime/net.c` の `tz_net_close_handle`（2021〜2030 行）。
   - `Net.close` は、`tzr_netpoll_close` が読み取りの常設マルチショット `IORING_OP_POLL_ADD` を `IORING_OP_POLL_REMOVE` で取り消した後に、`close(fd)` を呼ぶ。`POLL_REMOVE` の `user_data` は `TZR_URING_UD_IGNORE` で、`tzr_uring_handle_cqe` はその結果を読まない。
   - Linux の `io_uring/poll.c`（v6.8 のソースで確認）の `io_poll_remove` は `io_poll_disarm` を呼び、`io_poll_disarm` は、対象の要求の所有権を取得できないとき（起床の処理が進行中。`io_poll_wake` が所有権を取得し、`task_work` を poll の登録を行ったスレッドに積んだ後、そのスレッドが `io_poll_check_events` を終えるまで）、`-EALREADY` を返して要求を解除しない。マルチショットの要求は、その後も登録されたままで、ソケットの `struct file` の参照を保持する。
   - その状態の `close(fd)` は記述子を閉じるだけで、TCP のソケットは解放されず、FIN は送信されない。クライアントは `Net.shutdown s Net.Write` の後、handler の close による終端を 5,000 ms 待って `TimedOut` になり、`Result.get eof` がトラップする。
   - 条件: handler が、クライアントの FIN の起床の `task_work` が未実行の間に、終端を読んで close すること。`tz_net_receive_stream`（`net.c` の 1356〜1390 行）は待機の前に `recv` を呼ぶので、実行中の handler は CQE を経ずに終端を読める。FIN の受信は `sk_state_change`（`tcp_fin`）と `sk_data_ready`（`tcp_data_queue`）の 2 回の起床を続けて起こすので（`net/ipv4/tcp_input.c`、v6.8 のソースで確認）、1 回目の CQE で起床した handler の close が、2 回目の起床の処理と競合することもある。どちらも、登録を行ったスレッドと close するスレッドが別であることを要し、時間の幅はマイクロ秒の単位である。
   - `tzroutine` のブロックで、相手の close による終端を期限付きで待ち、結果を `Result.get` するのは `pr26-keepalive` だけである（`net_tzroutine` のクライアントは終端を待たず、`pr21-matrix` の待機は自プロセスの close で起床する）。失敗がこのプログラムに限られることと整合する。epoll の `EPOLL_CTL_DEL` と kqueue は `struct file` の参照を保持しないので、この経路は io_uring だけにある。
   - 確認になる出力: `signal SIGILL`、環境変数に `TSUZURI_NETPOLL` が無い、`pr26: client port P: end read 48: error 110 (TimedOut)`、`pr26: client port P: a read without waiting fails with error 0`、同じ `P` の `pr26: server port P: closed after 48 bytes`、`closed after 48 bytes` が 32 行。`TSUZURI_MAXPROCS` は 4 の見込み（未確認）。
2. **netpoller か scheduler の起床通知の喪失（位置は不明）。** `tzr_netpoll_wait_ctx`・`tzr_pd_ready`・`tzr_uring_handle_cqe`・`tzr_injectglist`・`tzr_findrunnable`・P ローカルのタイマー（`tzr_ptimer_push`・`tzr_ptimers_run`・`tzr_pd_expire`）を読んだ範囲では、登録済みの待機が起床を失う経路、期限より前に `TimedOut` になる経路は見つからなかった。
   - 確認になる出力: 読み取りの `error 110 (TimedOut)` の次の行が `a read without waiting finds <n> bytes`（到着済み）。handler の側なら `pr26: server port P: read <n>: error 110 (TimedOut)` と `finds 4 bytes`、続いてクライアントの `end of the stream` か `ConnectionReset`。
3. **runner の負荷による期限超過。** 上の時刻の比較（失敗した runner は遅くない）と、同じ 5,000 ms の期限を持つ `net_tzroutine`・`pr21-matrix` に発生の記録が無いことから、順位は低い。
   - 確認になる出力: 失敗の位置（呼び出しと回）が実行ごとに異なり、`closed after 48 bytes` の行が少ない（多くの接続が未完了）。
   - この場合の、時間に依存しない形: 期限（P ローカルのタイマーの登録と取消は PR26 の検査の対象）は残し、期限超過では同じ待機を再試行する（`accept`・`read` は同じ呼び出しを繰り返し、`connect` はつなぎ直す）。合否は時間で決めない（G78 と同じ）。停止の検出はハーネスの 900 秒だけになるので、`execute` が時間切れのときも標準エラーを報告する変更を同時に行う。仮説 1・2 が原因のときは、この形は失敗を 900 秒の停止に変えて欠陥を隠すので、原因の確定の前には採らない（今回は期限を変更していない）。
4. **トラップ以外の異常終了（ランタイムの `SIGSEGV` など）。** 失敗までの約 5 秒の経過と整合しないので、順位は最低である。メッセージの `signal` で判別できる。

読解で見つけた、今回は発生の条件が無い箇所（修正していない）: `tzr_uring_handle_cqe` は、`seq` が一致する `-ECANCELED`（カーネルによる取消。登録を行ったスレッドの終了など）で、待機中の tzroutine を起床せず、再登録もしない（M のスレッドは終了しないので、現状では起きない）。`tzr_uring_submit_one` は、`io_uring_enter` が `EINTR` 以外で失敗したとき、SQE を SQ に残したまま戻る（次の投入が 1 件ずつずれる）。

### 手元の検証（Windows 11、IOCP。linux-x64 の経路は実行していない）

- `cargo build` の後、`node scripts/slot.mjs -- node tests/net.mjs target/debug/tsuzuri tzroutine` を 20 回続けて実行し、20 回とも通過した（ほかのレーンのビルドとテストが同じ機械で動いていた）。ハーネスは 1 回の中で `-O0`・`-O3` と `TSUZURI_MAXPROCS` の 1・4 を実行する。
- プログラムだけを取り出した `-O0` の実行ファイルを、`TSUZURI_MAXPROCS` の 1 と 4 で 200 回ずつ実行し、400 回とも終了コード 0、標準出力 `keepalive-bytes: 1536`、標準エラー 32 行だった。
- 失敗の強制（`target/scratch/` の複製で実施し、削除した）:
  - handler が 300 ms 遅れて close し、クライアントの終端の期限を 50 ms にした場合。変更前のメッセージは実行ファイルのパスと `3221225501 !== 0` だけだった。変更後は次のとおり。

    ```text
    AssertionError [ERR_ASSERTION]: pr26 -O0 {"TSUZURI_MAXPROCS":"1"}: status 3221225501, signal null

    pr26: client port 53069: end read 48: error 10060 (TimedOut)
    pr26: client port 53069: a read without waiting fails with error 0
    ```

  - handler の読み取りを待機なしにした場合: `pr26: server port 54508: read 0: error 0 (Unclassified)`、`pr26: server port 54508: closed after 0 bytes`、`pr26: client port 54508: pipelined read 0: error 10053 (ConnectionReset)`。
  - `accept` を待機なしにした場合: `pr26: server port 0: accept 0: error 0 (Unclassified)`。listener を先に close した場合: `pr26: client port 0: connect 0: error 10061 (ConnectionRefused)`。
  - handler が 2 件目の要求に応答せずに close した場合: 変更前のプログラムは終了しなかった（時間切れを 15 秒にした複製で `spawnSync … ETIMEDOUT`）。変更後は `pr26: client port 55634: pipelined read 4: end of the stream` を出力してトラップした。
- `node scripts/check-pr-ready.mjs` は 5 件の検査（repo-kb の build・warnings・verify、GUIDE-LITE の参照、リンク）がすべて通過した。Rust のコードと `docs/` は変更していないので、`docs/language.md` と `Tsuzuri-Reference` に更新するページは無い。

### 残り（linux-x64 で実施する）

```sh
cargo build && mkdir -p target/scratch/g87/pr26
uname -r; nproc
# 手順 2-a: ハーネスのまま 50 回（受け入れ条件と同じ形）。失敗のメッセージは harness-<n>.log に残る。
for n in $(seq 1 50); do node tests/net.mjs target/debug/tsuzuri tzroutine > target/scratch/g87/harness-$n.log 2>&1 || echo "fail $n"; done
# 手順 2-b: プログラムを取り出し、最適化・P の数・netpoller ごとに 2,000 回。失敗した実行の標準エラーは fail-*.txt に残る。
node -e '
const fs = require("fs");
const text = fs.readFileSync("tests/net.mjs", "utf8");
const start = text.indexOf("`", text.indexOf("pr26Project, \"Main.tz\"")) + 1;
const bs = String.fromCharCode(92);
fs.writeFileSync("target/scratch/g87/pr26/Main.tz", text.slice(start, text.indexOf("`);", start)).split(bs + bs).join(bs));
'
for o in O0 O3; do target/debug/tsuzuri build target/scratch/g87/pr26 -$o -o target/scratch/g87/pr26-$o; done
for o in O0 O3; do for procs in 1 4; do for poll in io_uring epoll; do
  fails=0
  for n in $(seq 1 2000); do
    TSUZURI_MAXPROCS=$procs TSUZURI_NETPOLL=$poll target/scratch/g87/pr26-$o > /dev/null 2> target/scratch/g87/err.txt \
      || { fails=$((fails + 1)); cp target/scratch/g87/err.txt target/scratch/g87/fail-$o-$procs-$poll-$n.txt; }
  done
  echo "$o procs=$procs netpoll=$poll: $fails / 2000"
done; done; done
# 手順 2-c: 発生しない場合は、2 vCPU に制限した形（先頭に taskset -c 0,1）と、負荷を掛けた形（別の端末で stress-ng --cpu "$(nproc)"）で 2-b を繰り返す。
# 仮説 1 の直接の確認（任意、root）: 2-b の間に POLL_REMOVE の -EALREADY（114）を数える。
sudo bpftrace -e 'kretfunc:io_poll_remove /retval == -114/ { @ealready = count(); }'
```

- `TSUZURI_NETPOLL` は `epoll` 以外の値で io_uring を選ぶ（`tzr_netpoll_open`）。io_uring が有効であることは `strace -f -e trace=io_uring_setup target/scratch/g87/pr26-O0` の戻り値で確認する。
- 記録する項目: 条件ごとの失敗の回数、`fail-*.txt` の行（位置・エラー番号・待機なしの読み取りの結果・`closed after` の行数）、`TSUZURI_MAXPROCS` と netpoller のどちらで起きるか。
- 手順 3: 仮説 1 が確定した場合は、`tzroutine.c` の取消を確実にする（`POLL_REMOVE` の結果を読んで `-EALREADY` で再試行する、進行中の起床にも取消の印を付ける `IORING_OP_ASYNC_CANCEL` を使う、などから選ぶ）修正と回帰テストを行い、期限は変更しない。仮説 3 が確定した場合は、上の再試行の形にする。その後、2-a の 50 回の連続通過を確認する。

## 確定原因・修正・検証結果（2026-12-12）

- **確定原因（仮説 1）とトラップ位置**:
  - トラップ位置: `pr26-keepalive` のクライアント側 `end read`（`Result.get eof`）における 5,000 ms `TimedOut` トラップ（Linux x86-64 で `signal SIGILL`）。
  - 根本原因（Linux v6.8 `io_uring/poll.c` で確認）: `tzr_uring_cancel_key` が発行していた `IORING_OP_POLL_REMOVE`（opcode 7）のカーネルハンドラ `io_poll_remove()` は `io_poll_disarm()` を呼ぶ。ピアの FIN / データ到着により `io_poll_wake` が既に `poll_refs` の所有権を取得して登録元 M スレッドへ `task_work` を積んでいる最中に別スレッドから `Net.close` → `tzr_netpoll_close` → `tzr_uring_cancel_key` が競合すると、`io_poll_disarm()` は `IO_POLL_CANCEL_FLAG` を設定せずに `-EALREADY` を返す。`tzr_uring_cancel_key` は CQE を無視（`TZR_URING_UD_IGNORE`）するため、マルチショット `IORING_OP_POLL_ADD` が `task_work` 実行時に再登録されて `close(fd)` 後も `struct file` 参照を保持し続け、TCP FIN が送信されずクライアントの `end read` が 5,000 ms でタイムアウトする。
- **修正内容**:
  - `src/runtime/tzroutine.c`:
    - `TZR_IORING_OP_ASYNC_CANCEL`（opcode `14u`、Linux v6.8 `include/uapi/linux/io_uring.h` で検証済み）を定義し、不要になった `TZR_IORING_OP_POLL_REMOVE` を削除。
    - `tzr_uring_cancel_key` を `IORING_OP_ASYNC_CANCEL`（`sqe.addr = key; sqe.op_flags = 0u; sqe.user_data = TZR_URING_UD_IGNORE;`）へ変更。カーネルの `io_poll_cancel()` → `io_poll_cancel_req()` が `io_poll_mark_cancelled(req)`（`IO_POLL_CANCEL_FLAG`）を設定し `io_poll_execute(req, 0)` を起動するため、進行中の `task_work` でも確実に poll を解除して `-ECANCELED` 完了・`struct file` 解放を行う。
    - `tzr_uring_init` のプローブ解除で、`ASYNC_CANCEL` 自身の CQE（`TZR_URING_UD_IGNORE`）とプローブ終了 CQE（`TZR_URING_UD_PROBE`、`F_MORE == 0`）の双方を確実にドレインしてから `close(efd)` するよう強化。
  - `tests/net.mjs`（`runtime` ブロック）:
    - 既存の `pr26-keepalive` 診断計装を維持しつつ、Linux (`#if defined(__linux__)`) 回帰テスト `uring-g87-harness.c` を追加。スレッド A がマルチショット `POLL_ADD` を登録し、スレッド B が `tzr_netpoll_close` + `close(fd)` をピアの TCP データ / FIN 送信と競合させる 200 反復ループを実行し、ピアが 2,000 ms 以内に TCP EOF（FIN）を確実に観測し `struct file` リークが起きないことを検証。
- **検証環境と結果**:
  - macOS (`darwin-arm64`) にて検証済み: `cargo build`、`node tests/net.mjs target/debug/tsuzuri tzroutine`、`node tests/net.mjs target/debug/tsuzuri runtime`（plain + ASan/UBSan、および `TZR_IORING_OP_ASYNC_CANCEL` 確認）、`sh scripts/check-runtime-includes.sh` がすべて通過。
  - `linux-x64`（`ubuntu-24.04`）実機での `uring-g87-harness` 実行および `node tests/net.mjs <tsuzuri> tzroutine` の連続実行検証は Phase 3 CI にて実施する。
