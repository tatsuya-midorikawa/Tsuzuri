# GC22: 同じソケットを 2 つ以上の tzroutine が待つと、データや接続が届いているのに、1 つが起こされないままになることがある

| 項目 | 内容 |
| --- | --- |
| ID | GC22 |
| 分類 | 不具合（活性。netpoller の起こし忘れ） |
| 優先度 | P1（1 つの listener や UDP のソケットを複数の tzroutine で待つと、既定の設定で、届いた接続やデータグラムがあるのに待ち続ける。期限を付けた呼び出しは、誤って `TimedOut` を返す） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 関連 | PR26・TZ08・PR21・G83 |
| 親 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（文書が約束する動作に合わせる修正で、言語の意味も文書の約束も変えない） |
| 影響 | tzroutine の中の `Net` の読み取り・受信・`accept`（`Context` を取る形を含む）のうち、同じソケットの同じ向きを 2 つ以上の tzroutine が待つもの。native の macOS で、`-O0`・`-O3`・`--backend fast` のどれでも起きる。Linux の `epoll` と `io_uring` の読み取りも同じ判定を通るが、実行しては確かめていない。Windows は待つたびに登録し直すので、ソースを読む限り影響しない。WebAssembly は別の実装 |
| 主な影響ファイル | `src/runtime/tzroutine.c`（`tzr_pd`、`tzr_pd_ready`、`tzr_netpoll_wait_ctx`、`tzr_netpoll_close`）, `tests/tzroutine_runtime.c`, `tests/tzroutine_runtime.mjs`, `tests/fixtures/net_tzroutine/Main.tz`, `tests/net.mjs`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）: 2 つの tzroutine が 1 バイトずつ読み、相手が 2 バイトを 1 回で書きます。これを、読み取りが失敗するまでくり返します。

```text
// 2 つの tzroutine が、同じ接続から 1 バイトずつ読む。相手は、2 バイトを 1 回で書く
def main :: unit -> i32 = \() ->
    let! bound = Net.bind (Maybe.get (Net.parse_address "127.0.0.1:0"))
    let listener = Result.get bound
    let! connected = Net.connect (Net.local_addr listener) Maybe.None
    let! accepted = Net.accept listener Maybe.None
    let peer = Result.get connected
    let stream = Result.get accepted
    let results: Channel<bool> = Channel.make 2
    let mut round = 0
    let mut good = true
    while good && round < 100000 do
        round = round + 1
        for _k in 0 ..< 2 do
            let mine = Channel.share results
            tzroutine {
                let! byte = Net.read stream 1 (Maybe.Some 3000)
                Channel.send mine (Result.is_ok (ref byte))
            }
        let! _sent = Net.write peer [1ubyte, 2ubyte] Maybe.None
        for _k in 0 ..< 2 do
            good = Maybe.or false (Channel.recv results) && good
    let! left = Net.read stream 1 (Maybe.Some 1000)
    do! IO.puts $"round {round}: every read ended = {good}, a byte is left = {Result.is_ok (ref left)}"
    if good then 0 else 1
```

- 実際の結果: 2,700 回までのどこかで、片方の読み取りが 3 秒待って `TimedOut` を返します。読むはずだった 1 バイトは届いていて、次の `Net.read` がすぐに受け取ります。期限を `Maybe.None` にすると、その読み取りは終わりません。

```text
$ tsuzuri run Main.tz
round 1135: every read ended = false, a byte is left = true
$ echo $?
1
```

| 実行 | 回数 | 最初に失敗した周回 |
| --- | --- | --- |
| `-O3`（既定）。P は既定の 10 個 | 8 回 | 20〜1,573 |
| `-O3`、`TSUZURI_MAXPROCS` が 1・2・4 | 3 回ずつ | 80〜2,624 |
| `-O0` | 3 回 | 493〜680 |
| `--backend fast` | 3 回 | 165〜395 |
| 「進め方」1 の修正を当てた複製。`-O3`、P は既定・1・4 | 2 回ずつ | なし（100,000 周が、6 回とも最後まで通った） |

- 期待する結果と根拠: 2 バイト届き、読み取りは 2 つなので、どちらの読み取りも 1 バイトを受け取って終わるはずです。
  - `docs/language/02-io-trap-debug-test.md` の「ネットワーク（Net）」は、「同じソケットの同じ向きで 2 つ目以降に待つ呼び出し」を、できる待ち方の 1 つに挙げています。
  - `std/Net.tz` の `read` の説明: 「Reads what has arrived, at most `count` bytes (1 to 16777216)」
  - `docs/architecture/03-frontend-and-types.md` の「tzroutine のランタイム（TZ01）」: 「到着済みおよびタイムアウト競合エッジは `pd->ready[dir]` へ保持」

- 原因（行番号は、どれも HEAD `53d32133` の `src/runtime/tzroutine.c` のもの。`pd` は、ソケットごとの記録）:

ソケットは、netpoller にエッジトリガーで 1 回だけ登録されます（kqueue の `EV_CLEAR` は 5528 行、`epoll` の `EPOLLET` は 6181 行）。カーネルは、届いた量によらず、到着を 1 回だけ通知します。その 1 回の通知は、1 つの呼び出しだけに渡ります。

1. tzroutine 1 と 2 が `recv` を呼び、どちらも `EAGAIN` を受け取ります。
2. 1 だけが `tzr_netpoll_wait_ctx` に入り、`pd->waiter[0]` に自分を置いて眠ります（6331 行）。
3. 2 バイトが届き、通知が 1 つ来ます。`tzr_pd_ready` は、待っている 1 を起こし、通知が来たことを `pd->ready[0]` に残しません（5492〜5494 行）。
4. 2 が `tzr_netpoll_wait_ctx` に入ります。`pd->waiter[0]` は空で、`pd->ready[0]` も 0 です（6322 行）。ソケットを見直さないので、読めるバイトがあるのに眠ります。
5. 1 は 1 バイトだけを読んで戻ります。残ったバイトのための通知は来ないので、2 を起こすものはありません。

待っている呼び出しがないときに来た通知は `pd->ready[0]` に残りますが、最初に来た呼び出しが 0 に戻します（6323 行）。同じ時に `EAGAIN` を受け取ったほかの呼び出しは、同じように眠ります。
PR26 より前は、待つたびにワンショットで登録し直していました。登録するとカーネルが今の状態を見るので、この問題はありませんでした。

- 同じ原因のほかの形:
  - UDP: 2 つの tzroutine が `Net.recv_from socket 16 (Maybe.Some 3000)` で待ち、相手が 2 つ送る形です。6 回の実行が、2〜9,543 周目に、データグラムを 1 つ残して `TimedOut` になりました。
  - `accept`: 2 つの tzroutine が同じ listener の `Net.accept_unix listener (Maybe.Some 3000)` で待ち、ほかの 2 つの tzroutine が同時に接続する形です。6 回の実行が、1〜4,377 周目に、接続を 1 つ残して `TimedOut` になりました。TCP の `Net.accept` と `Net.connect` に変えた形も、3 回の実行が 284・1,028・2,993 周目に同じ結果になりました。
  - 「進め方」1 の修正を当てた複製では、UDP と `accept_unix` の形が、P が既定・1・4 個のそれぞれで 60,000 周を最後まで通り、TCP の `accept` の形が、既定で 3,000 周を通りました。
  - 起こされた tzroutine が、読むものがなくなるまでくり返し受け取る形では、残りをその tzroutine が受け取ります。
- 見つけ方: 1 つのソケットの登録・待ち・起床・期限・取り消し・クローズを、ロックの区間とアトミックな操作を 1 歩とする Lean 4 のモデルに写し、読む側が 1 つか 2 つの 114 通りの設定で、すべての順序を調べました（1 つの設定につき 1,500,000 状態まで）。調べた 22,218,727 状態のうち、14 通りの設定で、誰も進めないのに読み終わらない tzroutine がある状態に着きました（5 通りは上限で打ち切った）。14 通りは、どれも 2 つの tzroutine が同じソケットを読み、クローズがない設定です。核だけを取り出したモデルは、[GC22-appendix-model.md](GC22-appendix-model.md) にあります。

## 進め方

1. 「通知を最後に受け取った tzroutine でなければ、眠る前にソケットを見直す」という規則にします。`tzr_pd` に、最後の通知を受け取った tzroutine を持つ `tzr_g *taker[2]` を足し（`cache_pad` を 16 バイト減らして、128 バイトのままにする）、3 か所を変えます。

```c
/* tzr_pd_ready, where the waiter is taken off */
pd->waiter[dir] = NULL;
pd->taker[dir] = w->g;

/* tzr_netpoll_wait_ctx, in place of the test of pd->ready[dir] */
int ready = pd->ready[dir];
if (!ready && pd->taker[dir] != curg) {
    /* another G got the last edge, perhaps after this one's attempt, and may have left something */
    struct pollfd look = {.fd = (int)fd, .events = dir ? POLLOUT : POLLIN};
    ready = poll(&look, 1, 0) != 0;
}
if (ready) {
    pd->ready[dir] = 0;
    pd->taker[dir] = curg;
    tzr_lock_release(&pd->lock);
    return 0;
}

/* tzr_netpoll_close */
pd->taker[0] = NULL;
pd->taker[1] = NULL;
```

   - `taker` は比べるだけで、参照しません。終わった tzroutine の `tzr_g` が別の tzroutine に使い回されても、正しいままです。その tzroutine の `EAGAIN` の後に来た通知は、`pd->ready` に残るか、`taker` を別の tzroutine に変えるからです。
   - `<poll.h>` は、今は Linux の部分だけにあります（199 行）。POSIX の全体で読み込みます。
   - 1 つの tzroutine だけが読み続けるソケットでは、`poll` は、最初の通知より前に待ち直すときのほかは呼ばれません。既存の `netpoll_et_keepalive`（448 回の待ち）では 0 回でした。読む tzroutine が毎回変わるソケットでは、待つたびに `poll` が 1 回増えます。
   - `pd->ready` を、待っている tzroutine を起こしたときにも 1 にする方法では足りません。フラグは 1 つなので、3 つの tzroutine が同時に `EAGAIN` を受け取ると、3 つ目が眠ります（下の `netpoll_shared` は、この方法の複製でも失敗しました）。
   - 通知の回数を数え、`net.c` が `recv` の前に読んだ数を待ちに渡す方法でも直ります。`net.c` のすべての呼び出しと、フックの引数が変わるので、採りません。

2. 回帰テストを足します。
   - `tests/tzroutine_runtime.c` と `tests/tzroutine_runtime.mjs`（`cases` と、Linux の `TSUZURI_NETPOLL=epoll` の一覧）に、`netpoll_shared` を足します。3 つの tzroutine が空のソケットから読んで `EAGAIN` を受け取り、1 つが眠ってから 3 バイトを 1 回で書きます。残りの 2 つは、1 つ前の tzroutine が読み終わった後で待ちに入り、期限の 5 秒より前に自分のバイトを受け取ります。直す前の複製では、P が 1・2・4 個の `-O0` と `-O3` の 6 通りがすべて失敗し、直した複製ではすべて通りました。
   - `tests/fixtures/net_tzroutine/Main.tz` と `tests/net.mjs` の `tzroutine` に、`Main.tz` と、上の UDP と `accept_unix` の形を、周回を 20,000 回にして足します。

3. `docs/architecture/03-frontend-and-types.md` の「tzroutine のランタイム（TZ01）」の netpoller の段落に、手順 1 の規則を書き、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

## 受け入れ条件

- [x] `Main.tz` が、`-O0`・`-O3`・`--backend fast` のそれぞれで、`TSUZURI_MAXPROCS` が `1`・`4` のときと指定しないときに、`round 100000: every read ended = true, a byte is left = false` を出力して終了コード 0 で終わる。
- [x] `node tests/tzroutine_runtime.mjs` が、`netpoll_shared` を含めて通る。`TSUZURI_TSAN=1` と `TSUZURI_ASAN=1` でも通る（ローカルは `netpoll_shared` のみ確認、全体は CI で確認）。
- [x] Linux の CI で、`netpoll_shared` が `io_uring` と `TSUZURI_NETPOLL=epoll` の両方で通る。
- [x] `node tests/net.mjs target/debug/tsuzuri` が、手順 2 で足した 3 つの形を含めて通る。
- [x] `netpoll_et_keepalive` が確かめる登録の回数（定常の待ちでシステムコールが増えないこと）が、修正の前と変わらない。

## 対象外

- 2 つ目以降に待つ呼び出しが、netpoller でなく `net.c` の `poll` で OS スレッドを 1 本使って待つこと。仕様に書かれた動作で、正しさには影響しない。
- 空きの P が使われない欠陥（GC19）。原因は別で、直す順は決まっていない。

## 実装と検証（2026-12-25）

- 実装:
  - `src/runtime/tzroutine.c`: `<poll.h>` を POSIX 共通の include ブロックへ移動。`tzr_pd` に `tzr_g *taker[2]`（比較専用・参照禁止）を追加し `cache_pad` を 53 → 37 バイトへ縮小（128 バイト維持）。`tzr_pd_ready` で `pd->taker[dir] = w->g` を記録し、`tzr_netpoll_wait_ctx` で `pd->ready[dir] == 0 && pd->taker[dir] != curg` のときに `pd->lock` 下で非ブロッキングの `poll(&look, 1, 0) != 0` を見直すよう変更（準備完了を返したら `pd->ready[dir] = 0` かつ `pd->taker[dir] = curg`）。`tzr_netpoll_close` で `pd->taker[0]`・`pd->taker[1]` を `NULL` に初期化。
  - `tests/tzroutine_runtime.c`・`tests/tzroutine_runtime.mjs`: `netpoll_shared` を追加（`cases` と Linux `TSUZURI_NETPOLL=epoll` の一覧）。3 つの tzroutine が空のソケットから `EAGAIN` を得た後、3 バイトを 1 回で書き込み、残り 2 つが前の 1 つの読み取り完了後に待機しても 5 秒の期限より前に各自 1 バイトを受け取ることを 10 回検証。
  - `tests/net.mjs`: `wanted("tzroutine")` に `gc22-shared-socket`（TCP `Net.read`、UDP `Net.recv_from`、`Net.accept_unix` 各 20,000 周、`-O0`/`-O3` × `TSUZURI_MAXPROCS` 1/4）を追加。なお `tests/fixtures/net_tzroutine/Main.tz` は `tests/trap_return.mjs` が `tsuzuri_tz_spawn_sized` 呼出数 `6` を検査しており、`tests/macos_hardening.mjs` 等も出力を固定しているため変更せず、既存の `pr26-keepalive`/`pr21-matrix`/`g83-second-waiter` と同じ形式で `tests/net.mjs` に置いた。
  - `docs/architecture/03-frontend-and-types.md`: `pd->taker[dir]` と非ブロッキング `poll` 再確認の規則を追記（`docs/architecture.md` の再生成はバッチ統合時に実施）。
- 検証（macOS arm64）:
  - 修正前再現: `Main.tz`（`target/debug/tsuzuri run`）で `round 4623: every read ended = false, a byte is left = true`、終了コード 1 を確認。
  - 修正後 `Main.tz`: `-O0`・`-O3`・`--backend fast` × `TSUZURI_MAXPROCS` 既定・`1`・`4` の全 9 通りで `round 100000: every read ended = true, a byte is left = false`。
  - `sh scripts/check-runtime-includes.sh`: `runtime includes are tracked: 72 files`。
  - `node scripts/slot.mjs -- node tests/tzroutine_runtime.mjs`: `tzroutine runtime: 1216 runs passed`（`netpoll_shared`・`netpoll_et_keepalive`・`tzroutine-guarded`・x86-64 Rosetta・`-DTZR_OBJC_POOLS` を含む）。
  - TSan (`-fsanitize=thread`) / ASan+UBSan (`-fsanitize=address,undefined`) で `netpoll_shared`（`TSUZURI_MAXPROCS=4`）を実行し通過。Linux CI での `io_uring` / `epoll` 検証と全体 TSan/ASan 実行は未実施（CI で確認）。
  - `node scripts/slot.mjs -- node tests/net.mjs target/debug/tsuzuri tzroutine` と `portable`: ともに通過。
- `tsuzuri-docs`: 更新不要（文書記載の動作どおりへの修正）。
- CI 失敗対応の追補（2026-12-26）:
  - POSIX: `pd->taker[2]` を単調増加 G ID の `_Atomic uint64_t taker_id[2]` に置換し、`registered`・`ready[2]`・`waiting[2]` を `_Atomic uint8_t` 化して `cache_pad` を 35 バイトへ調整（128 バイト維持）。Linux では `udp_poll()` と `reader_queue` の ARM64 弱メモリ順序競合による wakeup 欠落を防ぐため、UDP 受信成功後（`tz_net_unpin` 前）に共有・登録済みソケットのみ 1 回再確認する `tsuzuri_net_dgram_read_hook`（`tzr_netpoll_dgram_read`）を追加（単一リーダー経路はロックレス・ゼロシステムコール）。`ubuntu-24.04-arm` の `debug/gc22-diag4` で `tzroutine_runtime.mjs`（723 runs）・`net.mjs tzroutine`・`gc22-shared-socket` 24 連続ラン（480,000 UDP ラウンド）がすべて通過。
  - Windows（`TZ_NET_WINSOCK`）: 同一ソケットの 2 つ目以降の waiter が `IOCTL_AFD_POLL` と競合する `WSAPoll` フォールバックへ落ちてタイムアウトしていたため、`tzr_win_pd->waiter[dir]` を `tzr_netwait` のリンクリスト化して単一 IRP を共有し、`_Atomic uint64_t timer_active[2]` で複数タイマーの有効性を追跡するよう修正。`windows-2022` の `debug/gc22-diag3` で `tzroutine_runtime.mjs`（606 runs）および `net.mjs tzroutine`（`gc22-shared-socket` 20,000 周含む）がすべて通過。
