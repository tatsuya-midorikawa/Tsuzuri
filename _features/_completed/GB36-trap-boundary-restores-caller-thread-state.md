# GB36: ホストの関数の中で呼んだ `tsuzuri_try_<name>` がトラップすると、呼び出し元が持つ `Mutex` が解放され、tzroutine のワーカーではプロセスが SIGSEGV で終わる

| 項目 | 内容 |
| --- | --- |
| ID | GB36 |
| 分類 | 不具合（メモリ安全性と排他制御。捕捉したトラップの後始末の誤り） |
| 優先度 | P1（`Mutex.with_lock` か `Parallel.*` の中からホストの関数を呼び、そこで `tsuzuri_try_<name>` を使うライブラリで起きる。ホストがステータス 1 を正しく処理していても、解放済みのメモリを読むか、ロックの中の加算が失われるか、SIGSEGV で終わる） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 関連 | E14・F10・B10・TZ08・TZ11・TZ12・W12 |
| 親 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（`docs/language/02-io-trap-debug-test.md` が書いているとおりに動かす修正。`docs/language/05-control-and-expressions.md` の 2 文は、その文と食い違っているので直す） |
| 影響 | `--trap-mode return` の `object`・`shared`・`llvm` の出力。native の `-O0`・`-O3`・`--backend fast` で同じ。`--trap-mode` なしで作ったライブラリの `Mutex` も、`--trap-mode return` のライブラリと同じプログラムにリンクすると解放される。WebAssembly には `--trap-mode return` がない |
| 主な影響ファイル | `src/runtime/trap.c`（`tz_sync_hooks`、`tsuzuri_boundary_run`）, `src/runtime/tzroutine.c`（`tz_sync_hooks` の 2 か所の宣言、`tzr_init`、`tzr_abandon`）, `tests/trap_return_sync.mjs`, `tests/trap_return_sync_host.c`, `tests/fixtures/trap_return_sync/Main.tz`, `docs/language/02-io-trap-debug-test.md`, `docs/language/05-control-and-expressions.md`, `docs/architecture/01-overview-and-principles.md` |
| 再現 | 「現状」を参照 |

## 現状

`--trap-mode return` のライブラリの `tsuzuri_try_<name>` は、トラップを捕捉してステータス 1 を返します（以下では「境界」と書きます）。Tsuzuri の関数が呼んだホストの関数（`extern def`）の中からも、境界を呼べます。このとき境界の中でトラップすると、境界の外でまだ実行中の呼び出しの状態が壊れます。

- 再現プログラム（`Main.tz` と、それを呼ぶ `host.c`）:

```text
extern def host_step :: i64 -> i64

export def divide :: i64 -> i64 -> i64
fn divide a b = a / b

// A: ロックを持ったまま、ホストの関数を呼ぶ
export def nested :: i64 -> i64
fn nested divisor =
    let cell = Mutex.create 1i64
    let shared = ref cell
    Mutex.with_lock shared (\_ -> {
        let _ = host_step divisor;
        Mutex.with_lock shared (\value -> deref value)
    })

// B: `Parallel` のコールバックから、ホストの関数を呼ぶ
export def calls :: i64 -> i64
fn calls divisor =
    let results = Parallel.init 32768 (\index -> if index % 4096 == 0 then host_step divisor else 0)
    Array.sum (ref results)

// B の 2 つ目の症状: 自分がトラップする `export`
export def spread :: i64 -> i64
fn spread divisor =
    let results = Parallel.init 4 (\index -> 100 / (divisor + index))
    Array.sum (ref results)

// 送り手が残っているのに誰も送らないので、必ずデッドロックする
export def stuck :: i64
fn stuck =
    match DataChannel.bounded 1 with
    | (sender, receiver) ->
        let got = match DataChannel.recv (ref receiver) with | Maybe.Some value -> value | Maybe.None -> 0i64
        Owned.drop sender
        got
```

```c
#include <pthread.h>
#include <string.h>
#include <unistd.h>
#include "lib.h"

int dprintf(int fd, const char *format, ...); /* バッファーなしで書く */

int64_t tsuzuri_host_Main_host_step(int64_t divisor) {
    tsuzuri_trap_info trap;
    int64_t result;
    usleep(1000); /* ほかのワーカーにもチャンクが渡るようにする */
    return tsuzuri_try_divide(&trap, &result, 7, divisor); /* 除数が 0 なら 1 */
}

static void *trapped(void *unused) {
    tsuzuri_trap_info trap;
    int64_t result;
    dprintf(1, "spread: status %d\n", tsuzuri_try_spread(&trap, &result, 0));
    sleep(60); /* このスレッドは、もう Tsuzuri の関数を呼ばない */
    return unused;
}

int main(int argc, char **argv) {
    int64_t divisor = argv[argc - 1][0] - '0';
    if (!strcmp(argv[1], "nested")) dprintf(1, "nested: %lld\n", (long long)tz_nested(divisor));
    if (!strcmp(argv[1], "calls")) dprintf(1, "calls: %lld\n", (long long)tz_calls(divisor));
    if (!strcmp(argv[1], "stuck")) {
        tsuzuri_trap_info trap;
        int64_t result;
        pthread_t thread;
        if (divisor == 0) pthread_create(&thread, NULL, trapped, NULL);
        sleep(1);
        dprintf(1, "stuck: status %d\n", tsuzuri_try_stuck(&trap, &result));
    }
    return 0;
}
```

- 実際の結果:

```sh
tsuzuri build Main.tz --emit header --trap-mode return -o lib.h
tsuzuri build Main.tz --emit object --trap-mode return -O3 -o lib.o
clang -std=c11 -O1 -pthread -I. host.c lib.o -o host
```

`-O3` を `-O0` か `--backend fast` に変えても、結果は同じです。`host_step` だけを別の object にして `--emit shared --link step.o` で作った共有ライブラリでも同じです。Linux と Windows では確かめていません。2 つ目の引数が `1` の行は、境界の中でトラップしない対照です。

| 実行 | 実際の結果 | 期待する結果 |
| --- | --- | --- |
| `./host nested 1` | `Tsuzuri runtime: Mutex.with_lock cannot be nested` と `trap: assertion failed at ./Main.tz:13:9` を書いて終わる | 同じ |
| `./host nested 0` | `nested: 1`。2 回目の `with_lock` もロックを取る | `nested 1` と同じトラップ |
| `./host calls 1` | `calls: 0` | 同じ |
| `./host calls 0` | SIGSEGV（20 回中 20 回。`TSUZURI_MAXPROCS=1` でも同じ） | `calls: 8` |
| `./host stuck 1` | `Tsuzuri runtime: all tzroutines are asleep - deadlock! (1 waiting: DataChannel.recv)` と `stuck: status 1` | 同じ |
| `./host stuck 0` | `spread: status 1` の後、何も出力せずに止まったままになる | `spread: status 1` の後、`stuck 1` と同じ 2 行 |

- 期待する結果と根拠:
  - `nested`: 境界が解放するのは、境界の中で取ったロックだけです。`docs/language/02-io-trap-debug-test.md` の「トラップ時のクリーンアップ」は「その呼び出しが `Mutex.with_lock` で取ったロックは、トラップのあとで解放されます。」と書いています。ロック `cell` を取ったのは `divide` ではなく `nested` なので、2 回目の `with_lock` は、`docs/language/05-control-and-expressions.md` の「Atomic / Mutex」の「ロックを持っている tzroutine（またはスレッド）が同じ `Mutex` をもう一度取ると、標準エラーに `Tsuzuri runtime: Mutex.with_lock cannot be nested` を書いてトラップします」のとおりにトラップするはずです。
  - `calls`: `docs/language/04-computation-and-concurrency.md` の「tzroutine」は「呼び出しの中のコールバックと、ホストが呼び出しの中から呼ぶ `export` 関数は、P を取り戻し、ホストの frame を持つ OS スレッドに固定されて走ります」と書いていて、ワーカーが呼んだホストの関数から `export` を呼ぶことを認めています。トラップはステータス 1 になり、ホストの関数は続きを実行できるはずです。
  - `stuck`: `docs/language/05-control-and-expressions.md` の「DataChannel」は「全員が待ちに入って誰も起こせないときは、TZ01 の判定が `Tsuzuri runtime: all tzroutines are asleep - deadlock! (<n> waiting: DataChannel.recv, ...)`（中略）を標準エラーに書き」、「`--trap-mode return`: 判定は、ほかのトラップと同じく呼び出しのトラップとして境界へ返ります。」と書いています。

- 原因（行番号は HEAD `53d32133` のもの）:

`tsuzuri_boundary_run`（`src/runtime/trap.c` の 184〜218 行）は、トラップを `longjmp` で捕捉します（202〜203 行）。トラップした位置から境界までの関数の、出口の処理は実行されません。捕捉した後にするのは、`tsuzuri_sync_hooks.abandon` の呼び出し（206〜207 行）と、確保されたメモリの解放（210 行）だけです。`abandon` の実体は `src/runtime/tzroutine.c` の `tzr_abandon`（4295 行）で、`tsuzuri_tz_held_restore(0)` を呼ぶだけです。誤りは 2 つあります。

### A. 呼び出し元が持つロックまで解放する

`tsuzuri_tz_held_restore(0)` は、そのスレッド（か tzroutine）が持つロックをすべて解放します。`tzr_abandon` のコメント（4293〜4294 行）は、その理由を「its thread held none when it entered the boundary」と書いています。しかし、`nested` のように、ロックを持った Tsuzuri の関数がホストの関数を呼び、そこから境界に入ると、この前提は成り立ちません。`tz_nested` は境界の外で呼ばれているので、`tsuzuri_try_divide` は拒否（ステータス 2）もされません。

### B. `tz_<name>` の出口の処理が飛ばされる

`tsuzuri_try_<name>` は、境界の中で `tz_<name>` を呼びます。`src/llvm.rs` は、`tz_<name>` の入口と `ret` の前に、スケジューラーの状態を変える呼び出しを足します。トラップが出口の側を飛ばすと、入口が変えた状態が残ります。

| 入口（足す関数） | 入口がすること | 飛ばされる出口と、起きること |
| --- | --- | --- |
| `tsuzuri_tz_callback_enter`（`with_blocking_externs`、3475 行） | ホストの関数を呼ぶ間に手放していた P を取り戻し、`m->oldp` を NULL、`m->syscall_depth` を 0 にして、tzroutine をその OS スレッドに固定する（`tzroutine.c` の 2876〜2884 行） | `tsuzuri_tz_callback_exit`（3488 行）。ワーカーがホストの関数から戻ると、`tsuzuri_tz_blocking_exit`（2850〜2854 行）が `tzr_exitsyscall_for` で P を取り戻そうとし、NULL の `oldp` のフィールドを読む（2818〜2822 行）。`calls` の SIGSEGV になる |
| `tsuzuri_tz_scope_enter`（`with_tzroutine_scopes`、3355 行） | スコープを確保し、ホストのスレッドを「走っているスレッド」に数える（`host_depth`・`npseudo_running`。2619〜2628 行、2646〜2655 行） | `tsuzuri_tz_boundary_leave`（3359 行）。スレッドは Tsuzuri の外に出ても数えられたままなので、`tzr_checkdead`（1452〜1485 行）は、走っているスレッドがいると判断し続ける。`stuck` のハングになる。同じスレッドで後から呼んだ `tsuzuri_try_spread` が成功しても、数は戻らない |

2 つ目では、スコープも解放されません。`tsuzuri_try_spread(&trap, &result, 0)` を 100,000 回呼ぶと約 4.9 MB、200,000 回呼ぶと約 9.7 MB が残ります（1 回に 48 バイト）。`divisor` が 1 なら、回数を増やしても約 0.1 MB のまま増えません。

- 同じ原因のほかの形:
  - A の結果、ロックの中の値の借用が、解放済みのメモリを指すことがあります（次の `reload`）。別のスレッドが同じロックの中に入り、加算が失われることもあります（次の `tally`）。

```text
extern def host_step :: i64 -> i64

export def divide :: i64 -> i64 -> i64
fn divide a b = a / b

// ロックの中の値を借用したまま、2 回目のロックで値を置き換える
export def reload :: i64 -> i64
fn reload divisor =
    let cell = Mutex.create (Array.init 32 (\i -> i + 1))
    let shared = ref cell
    Mutex.with_lock shared (\table -> {
        let first = ref (deref table)[0];
        let _ = host_step divisor;
        Mutex.with_lock shared (\other -> deref other = Array.init 32 (\i -> 1000 + i));
        deref first
    })

// すべての項目が、ロックの中で 1 を足す
export def tally :: i64 -> i64
fn tally items =
    let total = Arc.new (Mutex.create 0i64)
    let shared = Arc.share (ref total)
    let _ = Parallel.init items (\index -> {
        Mutex.with_lock (Arc.get (ref shared)) (\sum -> {
            let before = deref sum;
            let _ = host_step index;
            deref sum = before + 1
        });
        index
    })
    Mutex.with_lock (Arc.get (ref total)) (\sum -> deref sum)
```

  `host.c` と同じ `host_step` で `tz_reload(0)` を呼ぶと、1 ではなく、解放されたメモリの値を返します。値は決まっていません（この環境では 6）。AddressSanitizer は、`deref first` の読み出しを `heap-use-after-free` と報告します。`tz_reload(1)` は `cannot be nested` で正しくトラップします。
  `tally` は、`host_step` が、メインスレッドの 1 回目の呼び出しでだけ `tsuzuri_try_divide(&trap, &result, 7, 0)` を呼んで 20 ms 待ち、ほかの呼び出しでは何もしないようにして確かめました。`tz_tally(16384)` は、16384 より小さい値を返します（この環境では 4096）。
  - `nested` を `--trap-mode` なしの object に、`divide` を `--trap-mode return` の別の object に分け、同じプログラムにリンクしても、`nested 0` は 1 を返します。
  - 境界の中の関数がさらにホストの関数を呼び、そこから `tz_divide(7, 0)` を直接呼んでトラップする形。`tz_calls(1)` は `calls: 0` ですが、`tz_calls(0)` は、`calls: 8` ではなく SIGSEGV で終わります。

```text
extern def host_step :: i64 -> i64
extern def host_inner :: i64 -> i64

export def divide :: i64 -> i64 -> i64
fn divide a b = a / b

export def through :: i64 -> i64
fn through divisor = host_inner divisor + 1

export def calls :: i64 -> i64
fn calls divisor =
    let results = Parallel.init 32768 (\index -> if index % 4096 == 0 then host_step divisor else 0)
    Array.sum (ref results)
```

```c
int64_t tsuzuri_host_Main_host_inner(int64_t divisor) { return tz_divide(7, divisor); }

int64_t tsuzuri_host_Main_host_step(int64_t divisor) {
    tsuzuri_trap_info trap;
    int64_t result;
    usleep(1000);
    return tsuzuri_try_through(&trap, &result, divisor);
}
```

- 見つけ方: スレッドの状態（持っているロック、スコープ、数え方、固定、P）を Lean 4 で書き、境界に入るときの 4 つの状態と、呼び出しのすべての位置でのトラップを組み合わせました。最小のモデルの 28 通りのうち 22 通りで、今の後始末は、境界に入ったときの状態に戻しません。直した後始末は 28 通りのすべてで戻します。モデルは、[GB36-appendix-model.md](GB36-appendix-model.md) にあります。

## 進め方

1. 境界に入るときにスレッドの状態を記録し、トラップを捕捉したら、その状態に戻します。
   - `trap.c` と `tzroutine.c`（2 か所）の `struct tz_sync_hooks` に、記録する関数 `enter` を足し、`abandon` に記録した状態を渡します。3 つの宣言は同時に変えます。構造体の大きさと `abandon` の型が変わるので、名前も変えます（例: `tsuzuri_boundary_hooks`）。同じ名前のままだと、前の版のコンパイラが作った object と一緒にリンクしたとき、大きさの違う弱いシンボルが 1 つにまとめられるためです。
   - `tsuzuri_boundary_run` は、`setjmp` の前に `enter` を呼び、`abandon` は今と同じく `tz_boundary_release`（210 行）の前に呼びます。解放されるメモリの中に、放すロックがあるためです。記録は `setjmp` の後で書き換えないので、自動変数に置けます。`enter` が NULL（スケジューラーが始まっていない）なら、何も持たず、Tsuzuri の外にいる状態（`outside` だけが 1）を使います。
   - `enter` は `tzr_current` を使わず、`tzr_this_m` と `tzr_tls_pseudo` を読みます。`tzr_current` は、外にいるスレッドを「走っている」に数えます。
   - `abandon` は、次の順に戻します。

   | 順 | 記録する値 | 戻し方 |
   | --- | --- | --- |
   | 1 | – | tzroutine が `extern` の呼び出しの中でトラップしたとき（ホストの関数が呼んだ `tsuzuri_alloc(-1)` など）は、`tzr_exitsyscall` で P を取り戻す |
   | 2（A の修正） | 持っているロックの数 `held_count` | `tsuzuri_tz_held_restore(記録した数)`。境界の中で取ったロックだけを放す |
   | 3（B の修正） | スコープ `spawn_scope` | 記録したスコープまで外して解放する。tzroutine かタイマーが残っているスコープは解放しない（`--trap-mode` なしの別のライブラリの呼び出しを飛び越えたときに起こりうる） |
   | 4（B の修正、tzroutine） | `locks`・`syscall_depth` | 固定を、記録した数まで `tzr_unlockm` で外す（境界の中のホストの関数が `tz_<name>` を直接呼んだときは、2 回分残っている）。`syscall_depth` が 0 より大きかったなら、`tzr_entersyscall` で `extern` の呼び出しの中に戻し、深さを書く |
   | 4（B の修正、ホストのスレッド） | `host_depth`・`outside` | `host_depth` を戻す。外にいたスレッドは、`tzr_host_leave` と同じく、数から外して `tzr_checkdead` を呼ぶ |

   ロックを先に放すのは、待っている tzroutine を走れる状態にしてから数を減らすためです。逆の順では、`tzr_checkdead` が、これから起こす待ちをデッドロックと報告することがあります。
   `Domain.run` は、同じ考え方で、スコープとロックを生成コードから戻しています（`src/llvm_domain.rs` の 143〜166 行）。境界では、ロックのあるメモリが `tsuzuri_boundary_run` の中で解放されるので、生成コードではなく関数ポインタで戻します。

2. 回帰テストを `tests/fixtures/trap_return_sync/Main.tz` と `tests/trap_return_sync_host.c` に足します。`tests/trap_return_sync.mjs` が、object と、P が 1・2・8 のリンクしたプログラムを、`-O0` と `-O3` で実行します。
   - `calls`（`host_step` が `tsuzuri_try_through` を呼ぶ形も）・`tally` と、100,000 回のトラップの後の使用中のメモリは、この host の中で確かめます。
   - `nested` と `reload` は、直した後はプロセスがトラップで終わるので、別の実行にし、標準エラーと終了コードを確かめます。
   - `stuck` は、直す前は止まったままになるので、`timeout` を 10 秒にした別の実行にします。

3. 文書を直します。`docs/language/05-control-and-expressions.md` の「Atomic / Mutex」（「境界がその呼び出しのスレッドの持つロックをすべて解放してから」）と「同期の型（TZ06）」（「境界は、トラップのあとで呼び出しのスレッドが持つロックをすべて解放します。」）は、その呼び出しが取ったロックだけを解放すると書き直します。`docs/language/02-io-trap-debug-test.md` の表と `docs/architecture/01-overview-and-principles.md` の `tsuzuri_sync_hooks`・`tzr_abandon` の説明、`trap.c` の先頭のコメントも直し、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs/docs/stdlib/sync/mutex.md` は「その境界内で獲得されたロックを脱出時に自動的に解放します」と書いているので、変えません。

4. トラップしない境界の呼び出しに増えるのは、`enter` の 1 回の呼び出しだけです。手順 1 の修正を当てた複製では、トラップしない `tsuzuri_try_divide` の 1 回の命令数は、約 525 から約 586 に増えました（スケジューラーが始まる前の呼び出しでは、約 527 から約 535）。

5. GB37 と GB51 も `src/runtime/tzroutine.c` の同じ関数を変えるので、3 つは 1 つずつマージします。

## 受け入れ条件

- [x] `./host nested 0` が、`./host nested 1` と同じ 2 行を標準エラーに書いてトラップで終わる（object の `-O0`・`-O3`・`--backend fast`）。
- [x] `./host calls 0` が、20 回続けて `calls: 8` を出力し、終了コード 0 で終わる（同じ 3 つの経路と、`TSUZURI_MAXPROCS=1`）。
- [x] `host_step` が `tsuzuri_try_through` を呼び、その中のホストの関数が `tz_divide(7, 0)` を直接呼ぶ形でも、`tz_calls(0)` が 20 回続けて 8 を返す。
- [x] `./host stuck 0` が、`spread: status 1`、デッドロックの報告、`stuck: status 1` を出力して終わる。
- [x] `tsuzuri_try_spread(&trap, &result, 0)` を 100,000 回呼んだ後と 200,000 回呼んだ後で、使用中のヒープの大きさの差が 100 KB 未満である。
- [x] `tz_reload(0)` が `Mutex.with_lock cannot be nested` でトラップし、`tz_tally(16384)` が 16384 を返す。`nested` と `divide` を 2 つの object に分けた形も、`nested 0` でトラップする。
- [x] 境界の中で取ったロックは、今までどおりトラップの後で解放され、次の呼び出しで取れる（`node tests/trap_return_sync.mjs target/debug/tsuzuri` の `lock_trap`・`group_lock_trap`・`channel_in_lock`）。

## 対象外

- `--trap-mode return` が `E2000` で拒否する組み合わせ（tzroutine を起動するプログラム、`Channel`、`Anchor` など）。
- トラップせずに終わった呼び出しの後で、ホストのスレッドが数えられたままになる形（GB51）。

## 実装と検証（2026-12-25）

- 実装:
  - `src/runtime/trap.c`: `struct tz_sync_hooks` / `tsuzuri_sync_hooks` を `struct tz_boundary_hooks` / `tsuzuri_boundary_hooks` に改名し、`tsuzuri_boundary_state`（`spawn_scope`, `held_count`, `locks`, `syscall_depth`, `host_depth`, `outside`）と atomic フック `enter`・`abandon` を追加。`tsuzuri_boundary_run` で `TZ_SETJMP` の前に `enter(&saved)` を呼び、トラップ捕捉時に `tz_boundary_release` の前に `abandon(&saved)` を呼ぶよう変更。先頭と本体のコメントを更新。
  - `src/runtime/tzroutine.c`: `_WIN32`・POSIX の 2 か所の宣言を `struct tz_boundary_hooks` / `tsuzuri_boundary_hooks` に揃え、`tzr_init` で `enter`・`abandon` の両方を登録。`tzr_boundary_enter`（`tzr_current()` を呼ばず `tzr_this_m()` と `tzr_tls_pseudo` を読み取る）および `tzr_abandon`（`tzr_timers` 定義後に配置）を実装し、`syscall_depth` 回復 → `tsuzuri_tz_held_restore(state->held_count)` → スコープ巻戻し・空スコープ解放（`scope->lock` の後に `tzr_timers.lock`） → ワーカー固定・`syscall_depth` またはホストスレッド `host_depth`・`outside`・`tzr_checkdead()` 復元の順に復元。
  - `tests/trap_return_sync.mjs`: `!isWindows` 向けに `gb36/` の `Main.tz` / `host.c` および 2 object 分割（`outer/Outer.tz` + `inner/Inner.tz`）の回帰テストを追加し、`nested`（0/1）・`reload 0`・`tally 16384`・`calls` / `calls_through`（`TSUZURI_MAXPROCS=1` と 20 回連続 `-O3`）・`stuck 0`（10 秒 timeout）・`leak`（100,000 回と 200,000 回の `tsuzuri_try_spread` のヒープ差分 `< 100 KB`）を `-O0`・`-O3`・`--backend fast` で検証。
- チケットから外れた判断:
  - Windows CI では `tests/fixtures/trap_return_sync/Main.tz` を `--link` なしの `--emit shared` でビルドするため、未解決 `extern def` を含む GB36 テストは `tests/fixtures/trap_return_sync/Main.tz` / `tests/trap_return_sync_host.c` ではなく `tests/trap_return_sync.mjs` の `!isWindows` 生成ディレクトリ（`gb36/`）に配置した。
  - 統合ブランチでまとめて実行するため、`node scripts/gen-docs.mjs` は本コミットでは未実行（章ファイルのみ更新）。
- 更新した文書（章ソース）:
  - `docs/language/02-io-trap-debug-test.md`
  - `docs/language/05-control-and-expressions.md`
  - `docs/architecture/01-overview-and-principles.md`
- 検証コマンドと結果:
  - `cargo fmt --all -- --check`: 通過
  - `sh scripts/check-runtime-includes.sh`: 通過（`runtime includes are tracked: 72 files`）
  - `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 通過
  - `node scripts/slot.mjs -- cargo build --locked`: 通過
  - `node scripts/slot.mjs -- node tests/trap_return_sync.mjs target/debug/tsuzuri`: 通過（終了コード 0）
  - Phase 2 のワークスペース T2・`gen-docs.mjs`・Windows/Linux CI は統合ブランチで実行予定。
- 変更したファイル:
  - `src/runtime/trap.c`
  - `src/runtime/tzroutine.c`
  - `tests/trap_return_sync.mjs`
  - `docs/language/02-io-trap-debug-test.md`
  - `docs/language/05-control-and-expressions.md`
  - `docs/architecture/01-overview-and-principles.md`
  - `_features/_completed/GB36-trap-boundary-restores-caller-thread-state.md`
  - `_features/_completed/GB36-appendix-model.md`
