# GB70: `tzroutine` が初めてソケットを待つときに記述子が足りないと、記述子が空いた後も、ソケットを待つ `tzroutine` が 1 つにつき OS スレッドを 1 本ずつ使い続ける

| 項目 | 内容 |
| --- | --- |
| ID | GB70 |
| 分類 | 不具合（ランタイム。一時的な失敗を、プロセスが終わるまで覚えている） |
| 優先度 | P3（最初の待機が、記述子の足りない時と重なったときだけ起きる。受け取る値は正しいままで、OS スレッドの数と CPU 時間だけが増える） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | TZ08・PR21・PR26 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（記述子を使い切る実行で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正とテストは、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様のとおりに netpoller で待つようにする） |
| 影響 | `tzroutine` の中でソケットを待つ `Net` の関数。macOS の native で確かめた。Linux も同じコードを通るが、実行していない |
| 主な影響ファイル | `src/runtime/tzroutine.c`（POSIX の `tzr_netpoll_init`、`tzr_netpoll_wait_ctx`）, `tests/tzroutine_runtime.c`, `tests/tzroutine_runtime.mjs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）: 引数が `full` なら、記述子を使い切った状態で最初の待機をし、記述子をすべて返してから、50 個の `tzroutine` で待ちます。

```text
// 引数が `full` なら、最初の待機の間だけ、空きの記述子が 1 つもない
def main :: unit -> i32 = \() ->
    let! args = Env.args ()
    let args = Result.get args
    let full = args[0] == "full"
    let any = Maybe.get (Net.parse_address "127.0.0.1:0")
    let! first = Net.bind_udp any
    let socket = Result.get first
    let mut held: Vec<File.Handle> = Vec.empty()
    let mut more = full
    while more do
        let! file = File.open "/dev/null" File.Read
        match file with
        | Result.Ok handle -> Vec.push handle held
        | Result.Error _ -> more = false
    let done: Channel<i32> = Channel.make 100
    let out = Channel.share done
    tzroutine {
        let! got = Net.recv_from socket 100 (Maybe.Some 20)
        Channel.send out (match got with | Result.Ok _ -> 0 | Result.Error e -> e.code)
    }
    do! IO.puts $"first wait: code {Maybe.get (Channel.recv done)}"
    for handle in held do
        let! _ = File.close handle
        ()
    for _ in 0 ..< 50 do
        let! bound = Net.bind_udp any
        let socket = Result.get bound
        let out = Channel.share done
        tzroutine {
            let! _ = Net.recv_from socket 100 (Maybe.Some 3000)
            Channel.send out 0
        }
    for _ in 0 ..< 50 do
        let _ = Channel.recv done
        ()
    0
```

- 実際の結果: 待っている間の OS スレッドの数が、記述子が足りなかった 1 回の後では 45 本ほど増えます（数は実行ごとに 1〜2 本変わります）。

```text
$ cat look.sh
ulimit -n 256
for how in normal full; do
  ./main $how & pid=$!
  sleep 1.5; echo "$how: $(($(ps -M -p $pid | wc -l) - 1)) threads"; wait $pid
done
$ tsuzuri build Main.tz -o main && sh look.sh
first wait: code 60
normal: 8 threads
first wait: code 24
full: 53 threads
```

`Context` を取る関数では、待っているだけで CPU も使います。`Main.tz` の `let! _ = Net.recv_from socket 100 (Maybe.Some 3000)` を次の 3 行に替えたプログラムの、3 秒の実行の CPU 時間（`time` の user と system の合計）は、`normal` が 0.01 秒以下、`full` が 0.2 秒前後でした（3 回ずつ）。

```text
            let root = Context.background ()
            let limit = Context.with_timeout root (3 * Time.second())
            let _ = Net.recv_from_ctx socket 100 limit
```

- 期待する結果と根拠: `full` のスレッドの数も、`normal` と同じく 10 本以下になるはずです。
  - `docs/language/04-computation-and-concurrency.md` の「tzroutine」: 「ソケットの準備の待ちは netpoller（macOS は `kqueue`、（中略））で、その tzroutine だけが待ちます。」
  - `docs/language/02-io-trap-debug-test.md` の「ネットワーク（Net）」は、netpoller が引き受けない待機の例を挙げています。前の失敗の後の待機は、その例にありません。
  - 最初の待機そのものがエラー（`code 24` は macOS の `EMFILE`）になるのは、`docs/architecture/02-build-cache-and-platform.md` に書かれた動作です。

- 原因（行番号は HEAD `53d32133` のもの）: `src/runtime/tzroutine.c` の `tzr_netpoll_init`（6261〜6270 行）は、`tzr_run_once` で 1 回だけ実行されます（6305 行）。`kqueue()`（Linux は `io_uring_setup` と `epoll_create1`）が失敗すると、エラー番号を見ずに `tzr_netpoll_state` を 2（始められない）にします（6264 行）。2 から戻す処理はありません。その後の待機は、どれも 6306 行で -1 を返し、`src/runtime/net.c` の `tz_net_wait_ctx` が、OS スレッドを止める `poll` で待ちます。`Context` があるときは、5 ms ごとに `poll` から戻ります（946 行）。

- 見つけ方: 記述子を使い切ってから返す実行で見つけました。1 回の失敗を覚えるだけの単純な状態なので、モデルは作っていません。

## 進め方

1. `src/runtime/tzroutine.c` の POSIX の側を、次の規則に変えます。
   - `tzr_netpoll_init`: `errno` が `EMFILE`・`ENFILE`・`ENOMEM` なら、`tzr_netpoll_state` を 0 のままにして戻る。次の待機がやり直す。`ENOSYS` や `EPERM` など、ほかのエラーは今と同じく 2 にする。
   - `tzr_netpoll_wait_ctx`: `tzr_run_once` の代わりに、専用の `tzr_lock` を取り、状態を読み直して 0 なら `tzr_netpoll_init` を呼ぶ。同時に始まった待機が、netpoller のスレッドを 2 本作らないようにするためである。使わなくなる `tzr_netpoll_once`（5444 行）は消す（Windows の側の 6464 行は残す）。

   始まった後（状態が 1）の待機は、今と同じく atomic の読み取り 1 回だけで、ロックを取りません。記述子が足りない間は、待機ごとに失敗する `kqueue()` が 1 回増えます。

2. `tests/tzroutine_runtime.c` に POSIX だけの case `netpoll_start_retry` を足し、`tests/tzroutine_runtime.mjs` の `cases`（Windows では除きます）と、`TSUZURI_NETPOLL=epoll` で動かす Linux の一覧に加えます。ソケットの組を作り、`tzroutine` の中で `setrlimit(RLIMIT_NOFILE)` の上限を次の空き番号まで下げて `tzr_netpoll_wait` を呼ぶと -1、上限を戻して呼ぶと 1（時間切れ）になり、`tzr_netpoll_state` が 1 になることを確かめます。修正前は、2 回目も -1 になって失敗します。
   - C の側では `RUN("netpoll_start_retry", …)` の行も足します。この実行ファイルは、知らない名前の case を何もせずに成功とするからです。
   - ほかの case が先に netpoller を始めたプロセスでは確かめられないので、`tzr_netpoll_state` が 0 でなければ何もしない形にします。`tests/tzroutine_runtime.mjs` は case ごとにプロセスを分けるので、そこでは必ず確かめられます。

3. 仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

1 と 2 を当てた複製で、`tests/tzroutine_runtime.mjs` の全体と `tests/net.mjs` の `tzroutine` が macOS で通り、`full` のスレッドが 7 本、`Context` を使う形の CPU 時間が 0.01 秒になることを確かめました。

## 受け入れ条件

- [ ] macOS で、上の `look.sh` の `full` のスレッドの数が 10 以下になり、`first wait: code 24` は変わらない。
- [ ] macOS で、`Context` を使う形の `full` の CPU 時間が、`normal` と同じく 0.05 秒以下になる。
- [ ] `netpoll_start_retry` が、修正前は失敗し、修正後は `TSUZURI_MAXPROCS` の 1・2・4 で通る。Linux では `TSUZURI_NETPOLL=epoll` でも通る。
- [ ] `node tests/tzroutine_runtime.mjs` が通る（既存の `netpoll_*` の case を含む）。
- [ ] `node tests/net.mjs target/debug/tsuzuri tzroutine` が通る。

## 対象外

- Windows の `tzr_netpoll_init`（6691〜6712 行）。同じ形だが、`CreateIoCompletionPort` が一時的に失敗する状況を作って確かめていない。
- 記述子が足りないときの、最初の待機のエラー。
- 同じソケットで 2 つ以上の `tzroutine` が待つときの起こし忘れ（GC22）。`tzr_netpoll_wait_ctx` を変えるので、1 つずつマージする。
