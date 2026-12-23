# GB51: `Mutex` などを使う `export` を 1 度呼んだホストのスレッドが残っていると、誰も起こせない待ちが報告されず、止まったままになる

| 項目 | 内容 |
| --- | --- |
| ID | GB51 |
| 分類 | 不具合（デッドロックの判定の誤り。PR36 によるデグレ） |
| 優先度 | P2（デッドロックを起こすプログラムで、文書が約束する報告とトラップが出ず、原因が分からないまま止まる。デッドロックのないプログラムの動作は変わらない） |
| 規模 | M |
| 依存 | GB37・GB36（どちらも先に直す。このチケットだけを直すと、正しいプログラムがデッドロックと判定される場合と、今は出る報告が出なくなる場合がある。「進め方」3 を参照） |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | W12・PR36・TZ01 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（`docs/language/05-control-and-expressions.md` が書いているとおりに報告する修正） |
| 影響 | native のライブラリ出力。ホストのスレッドプールのように、`export` を呼んだ後もスレッドが残る使い方で起きる。tzroutine を起動しない実行ファイルのコールバックでも起きる。`-O0`・`-O3`・`--backend fast` で同じ。Linux と Windows では確かめていない |
| 主な影響ファイル | `src/runtime/tzroutine.c`（`tzr_checkdead`、`tzr_pseudo`、`tzr_pseudo_destroy`、`tzr_host_enter`、`tzr_host_leave`）, `src/llvm_concurrency.rs`（`analyze`、`ConcurrencyPlan`）, `src/llvm.rs`（`emit_program_in_sections`、`emit_program_tracked_with_reachability_stats`）, `src/check/builtins.rs`, `tests/host_abi.rs`, `tests/tzroutine.mjs`, `tests/main_thread.mjs`, `tests/trap_return_sync.mjs`, `tests/fixtures/idle_host/Main.tz`（新規）, `tests/fixtures/idle_host/host.c`（新規）, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz` と `host.c`）:

```text
// tzroutine を起動する export
export def spread :: i64 -> i64
fn spread count =
    let squares = Parallel.init count (\i -> i * i)
    Array.sum (ref squares)

// tzroutine を起動せず、自分だけの Mutex を取る export
export def bump :: i64 -> i64
fn bump start =
    let cell = Mutex.create start
    Mutex.with_lock (ref cell) (\value -> {
        deref value += 1;
        deref value
    })

// 誰も送れない待ち: チャネルはこの呼び出しの中にしかない
export def stuck :: i64
fn stuck =
    let answers: Channel<i64> = Channel.make 1
    Maybe.or 0 (Channel.recv answers)
```

```c
#include <pthread.h>
#include <unistd.h>
#include "lib.h"

static int job;

/* スレッドプールの 1 本: 仕事を 1 つ終えて、ライブラリの外で次の仕事を待つ */
static void *pool_thread(void *unused) {
    if (job == 1) tz_spread(4);
    if (job == 2) tz_bump(41);
    for (;;) pause();
    return unused;
}

int main(int argc, char **argv) {
    pthread_t thread;
    job = argv[argc - 1][0] - '0';
    pthread_create(&thread, NULL, pool_thread, NULL);
    sleep(1); /* 仕事が終わるのを待つ */
    return (int)tz_stuck();
}
```

```sh
tsuzuri build Main.tz --emit header -o lib.h
tsuzuri build Main.tz --emit object -O3 -o lib.o
clang -std=c11 -O1 -pthread -I. host.c lib.o -o host
```

| 実行 | プールのスレッドがした仕事 | 実際の結果 |
| --- | --- | --- |
| `./host 0` | なし | `Tsuzuri runtime: all tzroutines are asleep - deadlock! (1 waiting: Channel.recv)` を書いてトラップする（終了コード 133） |
| `./host 1` | `tz_spread(4)` | 同じ |
| `./host 2` | `tz_bump(41)` | 何も書かずに止まったままになる |

- 期待する結果と根拠: `./host 2` も、ほかの 2 つと同じ報告を書いてトラップします。`docs/language/05-control-and-expressions.md` の「Channel」は「誰も起こせない待ちは TZ01 の判定が `Tsuzuri runtime: all tzroutines are asleep - deadlock! (<n> waiting: Channel.recv, ...)` を書き、待ちの関数が状態 2 を返して、生成コードがその呼び出しの位置でトラップします。」と書いています。判定の規則を決めた W12 も「入口の外にいるホストのスレッドは数えない。」と書いています（`_features/_completed/W12-static-callback-lifetime.md` の「4. デッドロックの判定」）。

- 原因（行番号は HEAD `53d32133` のもの）: `src/runtime/tzroutine.c` の `tzr_pseudo`（1962〜1992 行）は、スレッドが `Mutex` や `Channel` などのランタイムの関数を初めて呼んだときに、そのスレッドを、走っているスレッドに数えます。数から外すのは、`export` の出口に足される印（`tzr_host_leave`、2630〜2639 行）と、スレッドの終わり（`tzr_pseudo_destroy`）だけです。
  印は、前は、tzroutine を起動するプログラムのすべての `export` にありました。PR36（`d9ed69d6`）は、tzroutine の起動か `Parallel.*` に届く `export` だけに減らしました（`src/llvm_concurrency.rs` の `analyze` の `needs_scope`、1928〜1929 行）。PR36 は、印の役割を、境界が tzroutine の終わりを待つことだけとして検討していて、スレッドを数える役割を検討していません。`tz_bump` には印がないので、呼び出しが終わっても数が戻りません。`tzr_checkdead`（1456〜1457 行）は、走っているスレッドがいると判断し続けます。

- 同じ原因のほかの形: tzroutine を起動しないプログラムには、印が 1 つもありません（`src/llvm.rs` の 3143 行）。`spread` と、`host.c` の `tz_spread` の呼び出しを消しても、`./host 2` は止まったままになります。tzroutine を起動しない実行ファイルで、GCD のスレッドがコールバックの中で `Mutex` を 1 度使い、その後で `main` が、誰も送らない `Channel` を待つ形も、25 秒待っても報告されません。W12 はこの形を例外にしましたが、`docs/language/` には例外が書かれていません。
  `Anchor.read_shared` で値を読んだだけのスレッドは、今も GB37 の D1（2026-12-24 に決定）の後も数えられないので、次のプログラムは、`waiting` の後で報告を書いてトラップします。この動作を変えないことを、受け入れ条件で確かめます。

```text
@trusted
extern "dispatch_get_global_queue" def global_queue :: i64 -> i64u -> i64
@trusted
extern "dispatch_async_f" def async_f :: i64 -> i64 -> (i64 -> unit) -> unit
@trusted
extern "usleep" def usleep :: i32u -> i32

// GCD のワーカースレッドが呼ぶ。値を読むだけで、誰も起こさない
def on_done :: i64 -> unit = \token ->
    let _ = Anchor.read_shared (\(count: ref Atomic<i64>) -> Atomic.store count 7) token
    ()

def main :: unit -> i32 = \() ->
    let token = Anchor.detach_shared (Anchor.create_shared (Atomic.create 0i64))
    async_f (global_queue 0 0i64u) token on_done
    let _ = usleep 200000i32u
    let _ = Anchor.release_shared token
    let never: Channel<i64> = Channel.make 1
    do! IO.puts "waiting"
    do! IO.puts (Maybe.or 0 (Channel.recv never))
    0
```

- 見つけ方: GB37 と同じモデル（ホストのスレッドが呼ぶ `export` の、41,124 通りの組み合わせ）で見つけました。トラップを捕捉した後の状態を戻すようにしても（GB36）、共有の `Anchor` を使わない 516 通りで、報告のないまま待ちが残る順序があります。すべての `export` に印を足すと、0 通りになります。最小の形は、上の `./host 2` です。

## 進め方

1. `src/runtime/tzroutine.c` で、入口の印を、全体のロックを取らずに処理できるようにします。印は多くの `export` に戻るので、今のまま（入口と出口で `tzr_sched.lock` を 1 回ずつ取る）では、短い呼び出しが遅くなります。
   - `outside` を、そのスレッドだけが書く atomic のフラグにします。`tzr_host_enter`・`tzr_host_leave`・`tzr_pseudo` は、ロックなしでこれを書きます。`npseudo_running` は、入口の外にいるスレッドも含めた、待っていないスレッドの数にします。
   - `tzr_checkdead` は、ほかの条件がすべて成り立った後で `tzr_pseudo_list` をたどり、入口の中にいて待っていないスレッドが 1 つでもあれば、判定しません。
   - `tzr_host_leave` は、`outside` を 1 にした後で、待っているスレッド（`npseudo_parked`）か生きている tzroutine（`ngoroutines`）があるときだけ、ロックを取って `tzr_checkdead` を呼びます。`outside` を書いてから `npseudo_parked` を読む側と、`npseudo_parked` を増やしてから `outside` を読む側が、どちらも逐次一貫（seq_cst）の atomic を使えば、少なくとも片方が相手の書き込みを見るので、報告は抜けません。

2. `src/llvm_concurrency.rs` の `analyze` で、ランタイムの関数に届く `export` の集合を、`reaches_spawn` と同じ方法で求めます。対象は、`Mutex`・`RwMutex`・`Channel`・`select`・`DataChannel`・`WaitGroup`・`Cond`・`Semaphore`・`Once`・`Context`・タイマー・`MainThread`・`Anchor.read_shared` など、`tzr_current` を呼ぶ組み込みの関数です。`src/llvm.rs` は、この集合のうちスコープの印がない `export` に、スコープを作らない印（`tzr_host_enter` と `tzr_host_leave` を呼ぶだけの、新しい 2 つの関数）を、入口と `ret` の前に足します。tzroutine を起動しないプログラムの `export` とコールバックにも足します。ランタイムの関数に届かない `export` には足さないので、PR36 が速くした純粋な `export` は変わりません。
   実装で注意する点は、次の 4 つです。
   - `analyze` は、tzroutine か `Parallel.*` を使うプログラムでだけ呼ばれます（`src/llvm.rs` の 3688 行）。native では、ほかのプログラムでも呼ぶようにします。
   - 実行ファイルでは、出力する関数の名前が `module.functions` の名前と違います（`build_emitted_names`）。コールバックの印は、関数の番号で集め、`emitted_names.function_names` の名前に直してから足します。
   - tzroutine を起動するプログラムのコールバックには、`with_blocking_externs` がすでに `tsuzuri_tz_callback_scope_enter` を足しているので、重ねて足しません。Objective-C のブロックとメソッドのコールバックは、名前が `tz.callback.objc-block.<名前>` と `tz.callback.objc-imp.<クラス>.<メンバー>` です。
   - 印を足したプログラムでは、`emit_program_tracked_with_reachability_stats` が集めたシンボルの一覧を使わないようにします（3216 行の `symbols.filter` の条件に足す）。足さないと、デバッグビルドのコンパイラが、`src/driver.rs` の `assert_eq!` で止まります。

   手順 1 と 2、GB37 の修正を当てたコンパイラでは、「現状」の止まったままになる形が、`-O0` でも `-O3` でも、すべて報告を書いてトラップしました（Objective-C の 2 つのコールバックは試していません）。`tests/host_abi.rs` のテストと、`tests/tzroutine_runtime.mjs`・`tests/tzroutine.mjs`・`tests/main_thread.mjs`・`tests/trap_return_sync.mjs` も成功しました。`tz_bump` の 1 回の命令数は、印がない今が約 406、手順 1 を省いて印だけを足すと約 742、両方で約 545 です。この 1 回あたり約 139 命令の増加は、`_features/GUIDE.md` の D-75 の方針に反します。実装の前に減らす形（たとえば、出口の処理を報告の直前の検査へ移す形）を探し、残る増加は測定値を添えて利用者に確認します。

3. 先に、依存する 2 つのチケットを直します。3 つとも `src/runtime/tzroutine.c` の同じ関数を変えるので、1 つずつマージします。このチケットだけを当てると、次の 2 つの形が悪くなります。
   - GB37 の `fetch` を、先に `tz_bump` を呼んだホストのスレッドが `tz_complete` で終わらせる形。今は 10 回中 10 回 `fetch: 42` を出力しますが、10 回中 10 回トラップしました。そのチケットの修正も当てると、10 回中 10 回 `fetch: 42` を出力しました。
   - `--trap-mode return` のライブラリで、プールのスレッドが、`Mutex.with_lock` の中でトラップする `tsuzuri_try_<name>` を呼び、続けて `tsuzuri_try_spread` を呼んで成功する形。トラップが出口の印を飛ばすので、`host_depth` が 1 多いままになり、次の `tz_spread` の出口でも数から外れません。その後の誰も起こせない待ちは、今は報告されますが、止まったままになりました。GB36 の修正は、`host_depth` と `outside` を境界に入ったときの値に戻します。戻す処理も、手順 1 に合わせて、`outside` をロックなしで書きます。

4. 回帰テストを `tests/fixtures/idle_host/`（新規）に置き、`tests/tzroutine.mjs` の、`tests/fixtures/callback_lifetime` を使う部分の隣で、`-O0` と `-O3` で実行します。GCD のコールバックを使う 2 つの形は、macOS だけで動く `tests/main_thread.mjs` に、`--trap-mode return` の形は `tests/trap_return_sync.mjs` に足します。直す前は止まったままになるので、`timeout` を 10 秒にします。`tests/host_abi.rs` の `pr36_scoped_export_boundaries_skip_pure_exports_and_wait_for_direct_closure_dyn_and_drop` に、`Mutex` を使う `export` には印があり、純粋な `export` には印がないことを足します。

5. `docs/architecture/03-frontend-and-types.md` の「tzroutine のランタイム（TZ01）」の、判定の条件を直し、`node scripts/gen-docs.mjs` を実行します。

## 受け入れ条件

- [ ] `./host 2` が、`./host 0` と同じ報告を書いてトラップする（`-O0`・`-O3`・`--backend fast`）。
- [ ] `spread` と、`host.c` の `tz_spread` の呼び出しを消した `./host 2` も、同じ報告を書いてトラップする。
- [ ] tzroutine を起動しない実行ファイルで、GCD のコールバックが `Mutex` を 1 度使った後、`main` が、誰も送らない `Channel` を待つと、同じ報告を書いてトラップする。`Anchor.read_shared` を 1 度使った「現状」のプログラムも、今までどおり、`waiting` の後で同じ報告を書いてトラップする。
- [ ] `--trap-mode return` のライブラリで、プールのスレッドが、`Mutex.with_lock` の中のトラップをステータス 1 で受け取った後も、誰も起こせない待ちが報告される。
- [ ] `cargo nextest run --locked --test suite_ffi host_abi::` が成功し、純粋な `export` の IR に印がない。
- [ ] GB37 と GB36 の受け入れ条件が、この修正の後も成り立つ。

## 対象外

- 捕捉したトラップの後で、スレッドが数えられたままになる形（GB36）。
- 共有の `Anchor` が生きている間の待ち（GB37 の D1）。
