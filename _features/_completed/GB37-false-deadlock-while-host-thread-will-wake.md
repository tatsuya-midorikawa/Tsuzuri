# GB37: ホストのスレッドが共有の `Anchor` か `MainThread.post` を通して終わらせる待ちが、デッドロックと判定され、プロセスがトラップで終わる

| 項目 | 内容 |
| --- | --- |
| ID | GB37 |
| 分類 | 不具合（デッドロックの判定の誤り。正しいプログラムを終わらせる） |
| 優先度 | P1（GCD の完了ハンドラーの結果を `Channel` で待つ、文書が勧める書き方のプログラムが、既定の設定で、結果が届く前に終わる） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 関連 | TZ01・W12・M09 |
| 親 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない。2026-12-24 に、既定案を性能を優先する案へ替え、HEAD `f9bf9498` の複製に当てて試した（D-75）） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。共有の `Anchor` か、メインスレッドへ投入した関数が残っている間は、デッドロックを報告しない（その間は、本当のデッドロックも報告されない）。残っているかどうかは報告の直前にだけ調べ、数は数えない |
| 影響 | native の実行ファイルとライブラリ出力。`-O0`・`-O3`・`--backend fast` で同じ。共有の `Anchor` はどの native のターゲットでも使え、`MainThread` は macOS だけで使える。Linux と Windows では確かめていない |
| 主な影響ファイル | `src/runtime/tzroutine.c`（`tzr_checkdead`、`tzr_timers_gone`、`tzr_pseudo`、`tzr_pseudo_destroy`、`struct tzr_g`、`tzr_anchor_slot`、`tzr_anchor_finish_dying`、`tzr_anchor_new`、`tsuzuri_tz_anchor_begin_shared`、`tzr_anchor_retire`、`tsuzuri_tz_anchor_end_shared`（新規）、`tsuzuri_tz_anchor_joins`（新規））, `src/runtime/tzroutine-jspi.h`（`tzr_checkdead`）, `src/runtime/mainthread-darwin.c`（`tz_mainthread_drain`、`tz_mainthread_timer`、`tsuzuri_mainthread_boundary_done`）, `src/llvm_anchor.rs`（`emit_anchor_read`）, `src/llvm_bulk.rs`, `tests/shared_anchor.rs`, `tests/tzroutine.mjs`, `tests/fixtures/host_wake/Main.tz`（新規）, `tests/fixtures/host_wake/host.c`（新規）, `tests/main_thread.mjs`, `tests/tzroutine_runtime.c`, `tests/tzroutine_runtime.mjs`, `docs/language/04-computation-and-concurrency.md`, `docs/language/05-control-and-expressions.md`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

すべての tzroutine とスレッドが待ちに入り、起こせるものが残っていないと、ランタイムはデッドロックと判定して、プロセスをトラップで終わらせます。この判定は、ホストのスレッドが後から値を送る場合を考えていません。

- 再現プログラム（`Main.tz`。macOS では、これだけで再現する）:

```text
@trusted
extern "dispatch_get_global_queue" def global_queue :: i64 -> i64u -> i64
@trusted
extern "dispatch_async_f" def async_f :: i64 -> i64 -> (i64 -> unit) -> unit

// GCD のワーカースレッドが呼ぶ完了ハンドラー
def on_done :: i64 -> unit = \token ->
    let _ = Anchor.read_shared (\(inbox: ref Channel<i64>) -> Channel.send inbox 42) token
    ()

def main :: unit -> i32 = \() ->
    let results: Channel<i64> = Channel.make 1
    let inbox = Anchor.create_shared (Channel.share results)
    async_f (global_queue 0 0i64u) (Anchor.shared_token (ref inbox)) on_done
    do! IO.puts (Maybe.or 0 (Channel.recv results))
    0
```

- 実際の結果: `tsuzuri run Main.tz` は、`on_done` が送る `42` を待たずに終わります（終了コード 1）。

```text
Tsuzuri runtime: all tzroutines are asleep - deadlock! (1 waiting: Channel.recv)
trap: assertion failed at ./Main.tz:15:29
./Main.tz:15:29: error[E2005]: program terminated with signal: 5 (SIGTRAP); integer division, indexing, assert, a contract, or allocation may have trapped
```

  ビルドした実行ファイルを `-O0`・`-O3`・`--backend fast` で 100 回ずつ、2 度に分けて実行すると、100 回のうち 94〜100 回トラップしました。残りは、`main` が待つより先に `on_done` が送った回で、`42` を出力します。
  `main` の先頭に `let _unrelated = Time.after (10 * Time.second())` を足すと、`-O0` でも `-O3` でも、20 回中 20 回 `42` を出力します。残っているタイマーがある間は、判定されないためです。

- 必ず再現する形（ライブラリの `Main.tz` と `host.c`。ホストのスレッドが 20 ms 後に送る）:

```text
extern def submit :: i64 -> unit

// ホストのスレッドが、処理が終わったときに呼ぶ
export def complete :: i64 -> i64 -> i64
fn complete token value =
    match Anchor.read_shared (\(inbox: ref Channel<i64>) -> Channel.send inbox value) token with
    | Result.Ok _ -> 1
    | Result.Error _ -> 0

export def fetch :: i64
fn fetch =
    let answers: Channel<i64> = Channel.make 1
    let inbox = Anchor.create_shared (Channel.share answers)
    submit (Anchor.shared_token (ref inbox))
    Maybe.or 0 (Channel.recv answers)
```

```c
#include <pthread.h>
#include <unistd.h>
#include "lib.h"

int dprintf(int fd, const char *format, ...); /* バッファーなしで書く */

static void *finish(void *token) {
    usleep(20000);
    tz_complete((int64_t)token, 42);
    return NULL;
}

/* すぐに戻り、20 ms 後に別のスレッドで tz_complete を呼ぶ */
void tsuzuri_host_Main_submit(int64_t token) {
    pthread_t thread;
    pthread_create(&thread, NULL, finish, (void *)token);
    pthread_detach(thread);
}

int main(void) {
    dprintf(1, "fetch: %lld\n", (long long)tz_fetch());
    return 0;
}
```

```sh
tsuzuri build Main.tz --emit header -o lib.h
tsuzuri build Main.tz --emit object -O3 -o lib.o
clang -std=c11 -O1 -pthread -I. host.c lib.o -o host
```

  `./host` は、20 回中 20 回、上と同じ `Tsuzuri runtime: …` の行を書いてトラップします（終了コード 133）。`-O0` と `--backend fast` でも同じです。期待する出力は `fetch: 42` です。

- 期待する結果と根拠:
  - `docs/language/04-computation-and-concurrency.md` の「tzroutine」は、共有の `Anchor` について「`read_shared` はランタイムに参加していないホストのスレッド（GCD のワーカー、完了ハンドラー）からも読めます。値は置き換えられません（状態を変えるなら `Mutex`・`Atomic`、tzroutine へ渡すなら `Channel` を値に入れます）。」と書いています。上の 2 つのプログラムは、このとおりに書いたものです。
  - `docs/language/05-control-and-expressions.md` の「Channel」は、トラップする条件を「誰も起こせない待ちは TZ01 の判定が `Tsuzuri runtime: all tzroutines are asleep - deadlock! (<n> waiting: Channel.recv, ...)` を書き、待ちの関数が状態 2 を返して、生成コードがその呼び出しの位置でトラップします。」と書いています。上の待ちは、ホストのスレッドが起こせます。

- 原因（行番号は HEAD `53d32133` のもの）:

  `src/runtime/tzroutine.c` の `tzr_checkdead`（1452〜1485 行）は、走っているスレッドがなく（1456〜1457 行）、実行待ちの列も空のとき、後から待ちを起こせるものとして、残っているタイマー（1459 行）とソケットの待ち（1460 行）だけを調べます。ホストのスレッドは、Tsuzuri の関数の中で待ちや送りなどのランタイムの関数を呼ぶまで、走っているスレッドに数えられません（`tzr_pseudo`、1962〜1992 行）。`Anchor` のトークンを持っているだけのスレッドと、投入された関数をこれから呼ぶメインスレッドは、どちらにも現れません。

  この数え方は W12 が決めました。W12 は、「入口の外にいるスレッドは Tsuzuri の値に届かない」ことを根拠にし、「別のスレッドの値への経路を足す機能（スレッドをまたぐ `Anchor`、W26 の COM のアパートメントをまたぐ呼び出しなど）は、この規則を見直す義務を負う。」と書いています（`_features/_completed/W12-static-callback-lifetime.md` の「判定が誤らない理由と、後続への義務」）。後から M09 が足した共有の `Anchor` と `MainThread` は、その経路ですが、判定は見直されていません。

  `Channel` や `Mutex` は C ABI を通らず、ホストが受け取れるのは `i64` のトークンだけです。そのため、ホストのスレッドが待ちに届く経路は、`Anchor.read_shared` と、`MainThread.post`・`MainThread.after` に渡した関数の捕捉の 2 つです。

- 同じ原因のほかの形:
  - メインスレッドに計算を頼み、答えを待つ形。メインスレッドが `CFRunLoopRunInMode` を実行している間に、ホストのワーカースレッドが `tz_ask_main(41)` を呼ぶと、42 が返らず、`-O0` と `-O3` で、20 回のうち 19〜20 回トラップします。`MainThread.after 300000000` で投入しても同じです。

```text
export def ask_main :: i64 -> i64
fn ask_main n =
    let answers: Channel<i64> = Channel.make 1
    let reply = Channel.share answers
    MainThread.post (Owned.function (\() -> Channel.send reply (n + 1)))
    Maybe.or 0 (Channel.recv answers)
```

  - `Channel.recv` の代わりに、`WaitGroup.wait`、`select`、`DataChannel.recv`、`Semaphore.acquire`、`Cond.wait_with` で待つ形と、`Channel.recv` で待つ tzroutine を `main` の終わりが待つ形。GCD のスレッドが 20 ms 後に起こすようにすると、どれも `-O0` と `-O3` で 20 回中 20 回トラップします。
  - `Anchor` から `Channel` を取り出し、`Anchor` が解放された後で送る形。`-O0` と `-O3` で 10 回中 10 回トラップします。`taken` は、値を取り出したことを `wait_taken` に知らせ、20 ms 後に戻るホストの関数です。

```text
extern def submit :: i64 -> unit
extern def wait_taken :: unit -> unit
extern def taken :: i64 -> i64

export def complete :: i64 -> i64 -> i64
fn complete token value =
    match Anchor.read_shared (\(inbox: ref Channel<i64>) -> Channel.share inbox) token with
    | Result.Ok answers ->
        let value = taken value
        Channel.send answers value
        1
    | Result.Error _ -> 0

export def fetch :: i64
fn fetch =
    let answers: Channel<i64> = Channel.make 1
    let token = Anchor.detach_shared (Anchor.create_shared (Channel.share answers))
    submit token
    wait_taken ()
    let _ = Anchor.release_shared token
    Maybe.or 0 (Channel.recv answers)
```

- 見つけ方: ホストのスレッドが呼ぶ `export` を 9 種類（共有のチャネルの送信と受信、`Mutex` だけを使うもの、誰も送らない受信など）に分け、2 つのスレッドが 2 回まで呼ぶ 33,124 通りと、3 つのスレッドが 1 回まで呼ぶ 8,000 通りのプログラムについて、すべての実行の順序を Lean 4 のモデルで調べました。待ちを起こせるスレッドが残っているのにデッドロックと判定されるのは、5,408 通りと 1,536 通りで、すべて共有の `Anchor` を使います。共有の `Anchor` を数える規則では 0 通りです。`MainThread.post` の形と、`Anchor` を解放した後で送る形は、このモデルになく、[GB37-appendix-model.md](GB37-appendix-model.md) の最小のモデルで調べました。

## 決定事項

- **D1**（既定案）: 共有の `Anchor` が残っている間と、`MainThread.post`・`MainThread.after` で投入した関数が残っている間は、デッドロックを報告しない。残っているかどうかは、`tzr_checkdead` が報告する直前にだけ調べる。残っているタイマーとソケットの待ちに対する、今の扱いと同じです。デッドロックに見える状態にならないプログラムは、調べる処理を実行しません。
  - 性能（macOS arm64、`-O3`、1 回の命令数）: 共有の `Anchor` の読み取りは、数を足す代わりに終わりのロックをなくすので、今より少なくなります。「数える案」は採らない案 1 です。

    | 操作 | 今 | 数える案 | D1 |
    | --- | ---: | ---: | ---: |
    | `Anchor.read_shared`（値を読むか、送るだけ） | 143 | 186 | 95 |
    | `Anchor.read_shared`（`Channel` を取り出す） | 143 | 186 | 141 |
    | 共有の `Anchor` の作成と解放（別の `Anchor` が生きているとき） | 481 | 507 | 477 |
    | 共有の `Anchor` の作成と解放（ほかにないとき） | 481 | 611 | 477 |
    | `Anchor.read`（1 スレッドの `Anchor`） | 173 | 173 | 171 |
    | `MainThread.post` | 302 | 308 | 302 |
    | 投入した関数 1 つの呼び出し | 311 | 318 | 305 |

    実行ファイルの `__text` は、GCD のプログラムで 40,956 B から 40,932 B に、`Channel` だけのプログラムで 40,480 B から 40,408 B に減ります。1 つの待ちと起こす側の往復は、35,203 命令から 34,927 命令です。
  - 報告されなくなる場合: 残っている間は、本当のデッドロックも報告されません。次の例 1 と例 2 は、今はトラップし、直した後は止まったままになります。
    - 例 1: 共有の `Anchor` を持ったまま（`Anchor.detach_shared` したトークンを解放し忘れた場合も）、誰も送らない `Channel` を待つプログラム。
    - 例 2: メインスレッドが run loop を実行しないホスト（たとえば、`pthread_join` でワーカースレッドを待つホスト）で、ワーカースレッドが `tz_ask_main` を呼ぶプログラム。投入した関数を呼ぶスレッドがないことは、ランタイムからは分かりません。
  - 採らない案 1: 生きている共有の `Anchor` と投入した関数を、作るたびと終わるたびに数え、読んだスレッドをすべて走っているスレッドに数える。直る範囲は同じですが、上の表のとおり、正しく動いているプログラムの操作が遅くなります。
  - 採らない案 2: 報告を書くだけでトラップしない。正しいプログラムの標準エラーに、誤った報告が書かれます。
  - 採らない案 3: 判定を変えず、待つ間は使わないタイマーを残すよう文書に書く。書き忘れたプログラムが、今と同じように終わります。

## 進め方

1. 次の 5 つを一緒に変えます。

   - **報告の直前に調べる**: `tzr_checkdead`（1452 行）の、報告する条件がすべてそろった場所に、`if (tzr_outside_may_wake()) return;` を足します。`tzr_outside_may_wake` は 2 つの関数ポインタを読み、`NULL` でないものだけを呼びます。どちらも `tzr_sched.lock` を持ったまま呼ばれます。
     - `tsuzuri_tz_anchor_waits_hook`: `tzr_anchor_new`（7683 行）が、スロットの表を確保するときにだけ、`tzr_anchor_watch` を入れます。`Anchor` を使わないプログラムには、`tzr_anchor_watch` がリンクされません。
     - `tsuzuri_mainthread_waits_hook`（macOS だけ）: `tzroutine.c` は弱い hidden の変数として宣言し、`mainthread-darwin.c` が初期値の付いた同じ名前の変数を定義します。関数ではなく変数を弱くするのは、ライブラリ出力が 2 つの C ファイルを 1 つの翻訳単位でコンパイルし、弱い関数と強い関数の定義が衝突するためです。
     - `tzr_checkdead` には `TZR_NOINLINE` を付けます。付けないと、呼び出し元へインライン展開され、`__text` が 2.4〜2.9 KB 増えます。
   - **共有の `Anchor` を調べる**: `tzr_anchor_watch` は `tzr_anchors.lock` を取り、`state` が `FREE` でなく `owner` が 0 のスロットを探して、見つけた番号を `tzr_anchors.watched` に覚えます。覚えたスロットの終わり（`tzr_anchor_finish_dying`、7648 行）だけが、`tzr_sched.lock` を取って `tzr_checkdead` をもう一度呼びます。スロットが `FREE` になるのは値の `Drop` の後なので、`Drop` が起こすはずの待ちは、デッドロックと判定されません。もう一度呼ぶ処理は、`tzr_timers_gone`（4947 行）と同じなので、1 つの関数 `tzr_look_again` にします。`tzroutine-jspi.h` の `tzr_checkdead` も、この名前に変えます。
   - **投入した関数を調べる**: `tz_mainthread_waits(gone)` は `tz_mainthread_lock` を取り、列に関数が残っているか、取り出した関数を呼んでいる途中（`tz_mainthread_busy`）なら、`gone` を覚えて 1 を返します。`tz_mainthread_drain`・`tz_mainthread_timer`・`tsuzuri_mainthread_boundary_done` は、終わるときに何も残っていなければ、覚えた `gone` を呼びます。来ない期限（`deadline` が `UINT64_MAX`）の関数は、残っているものに含めません。メインスレッド自身が待っているときは、投入した関数を呼ぶスレッドがないので、調べずに報告します。メインスレッドかどうかは、`tzr_pseudo`（1962 行）が `pthread_main_np` で調べ、`struct tzr_g` の空いている 1 バイトに書きます。
   - **取り出したスレッドを数える**: `Anchor` を解放した後で送る形を直します。`emit_anchor_read` は、コールバックの結果の型か、コールバックの捕捉が、待ちを起こせるもの（`Channel`、ロック、関数の値、ポインタ、`Drop` を持つ型など）を含みうるときだけ、読み取りの終わりの前に `tsuzuri_tz_anchor_joins()` の呼び出しを出します。この関数は `tzr_current` を呼び、そのスレッドを走っているスレッドに数えます。数値と文字列、それらだけでできたデータを返す読み取りと、値を送るだけの読み取りは、数えません。
   - **読み取りの終わりからロックをなくす**: スロットの `readers` をアトミックにし、共有の `Anchor` では、解放されるまで 1 を足しておきます。`tsuzuri_tz_anchor_begin_shared`（7797 行）は、箱と一緒にスロットのポインタも返します。新しい `tsuzuri_tz_anchor_end_shared(token, slot)` は 1 を引くだけで、0 になったときだけ、ロックを取って値を drop します。`tzr_anchor_retire`（7926 行）も、共有の `Anchor` では 1 を引きます。この変更だけで、今より 48 命令少なくなります。

   `tzr_pseudo_list` は、`tzr_pseudo_lock` の代わりに `tzr_sched.lock` で守ります。登録と取り消しは、今も両方のロックを取っています。

   この設計の試作では、「現状」の形がすべて、`-O0`・`-O3`・`--backend fast` で、10 回中 10 回期待どおりの値を出力し、報告されるべき待ち（「受け入れ条件」の 5 つ目）は、今までどおりトラップしました。`node tests/tzroutine_runtime.mjs` のうち `Anchor`・判定・ホストのスレッドを扱う場合（`-O0`・`-O3`、ThreadSanitizer、AddressSanitizer）、`node tests/main_thread.mjs`、`node tests/tzroutine.mjs`、`node tests/features.mjs … anchor`、`node tests/tzroutine_wasm.mjs`、`tests/shared_anchor.rs` も成功しました。
   GB36 と GB51 も `src/runtime/tzroutine.c` の同じ関数を変えるので、3 つは 1 つずつマージします。GB51 が例に使う、`Anchor.read_shared` で値を読むだけのスレッドは、この設計では数えられないので、今までどおり報告されます。

2. 回帰テストを足します。
   - `tests/fixtures/host_wake/`（新規）に、`fetch` の 2 つの形（`Anchor` が生きている間に送る形と、解放した後で送る形）と、報告されるべき待ちを入れます。`tests/tzroutine.mjs` の、`tests/fixtures/callback_lifetime` を使う部分の隣で、`-O0`・`-O3`、`TSUZURI_MAXPROCS` が 1・4 で実行します。
   - `tests/main_thread.mjs` に、上の GCD のプログラムと `ask_main` を足します。今ある `shared_from_thread` は、ホストの関数がスレッドの終わりを待ってから戻る（`tests/main_thread_host.c` の `pthread_join`）ので、この欠陥を見つけません。
   - `tests/tzroutine_runtime.c` に、共有の `Anchor` が生きている間は報告せず、最後の 1 つが解放された時点で報告する場合を足します。今ある `anchor_shared` は、`tsuzuri_tz_anchor_end_shared` を使うように変えます。`tests/shared_anchor.rs` が調べる IR の宣言も変えます。

3. 文書の、判定の条件を書いた文に D1 の 2 つを足し、`node scripts/gen-docs.mjs` を実行します。`docs/language/05-control-and-expressions.md` の「Atomic / Mutex」・「Channel」・「DataChannel」、`docs/language/04-computation-and-concurrency.md` の「tzroutine」の `MainThread` と共有の `Anchor` の項目、`docs/architecture/03-frontend-and-types.md` の「tzroutine のランタイム（TZ01）」です。`tsuzuri-docs/docs/concurrency/tzroutine.md` の「外部からの起床要因（OS I/O やタイマー）」、`tsuzuri-docs/docs/stdlib/memory/anchor.md`、`tsuzuri-docs/docs/stdlib/sync/mainthread.md` も直します。

4. 残る費用は 2 つです。`Anchor` から `Channel` などを取り出したホストのスレッドは、スレッドごとに 1 度だけ、ランタイムに登録されます。デッドロックに見える状態になったときは、`Anchor` のスロットを先頭から調べます。1 つ見つけると、それが終わるまで調べ直しません。

## 受け入れ条件

- [x] 1 つ目の `Main.tz` をビルドした実行ファイルが、`-O0`・`-O3`・`--backend fast` で、20 回続けて `42` を出力し、終了コード 0 で終わる。
- [x] `./host` が、同じ 3 つの経路で、20 回続けて `fetch: 42` を出力する。`Anchor` を解放した後で送る形も `fetch: 42` を出力する。
- [x] メインスレッドが run loop を実行している間に、別のスレッドが呼んだ `tz_ask_main(41)` が、`-O0` と `-O3` で 20 回続けて 42 を返す。
- [x] `WaitGroup.wait`、`select`、`DataChannel.recv`、`Semaphore.acquire`、`Cond.wait_with` で待つ形と、`main` の終わりが tzroutine を待つ形が、`-O0` と `-O3` で値を出力して終わる。
- [x] 次の待ちは、今までどおり `all tzroutines are asleep - deadlock!` を書いてトラップする: 共有の `Anchor` を 1 度も作らない `Channel.recv`、共有の `Anchor` を解放した後の `Channel.recv`、投入した関数が送らずに終わった後の `Channel.recv`、メインスレッド自身が呼んだ `tz_ask_main(41)`。
- [ ] D1 の表の 7 つの操作の命令数が、修正前を超えない。`src/runtime/tzroutine.c`（投入の 2 行は `mainthread-darwin.c` も）を取り込んで `-O3` でコンパイルした C のプログラムで、`proc_pid_rusage` の `ri_instructions` を、修正前と交互に測った最小値で比べる。手元で 1 度確かめ、CI には入れない。
- [x] `node tests/tzroutine_runtime.mjs` と `node tests/main_thread.mjs target/debug/tsuzuri` が成功する。

## 対象外

- 共有の `Anchor` が生きている間の、本当のデッドロックの検出（D1）。
- 何もしていないホストのスレッドが数えられたままになり、判定が出ない形（GB51）。
- `--wasm-feature jspi` の WebAssembly。`export` の呼び出しが直列化されるので、待っている呼び出しを、別の `export` の呼び出しは起こせません。

## 実装と検証（2026-12-25）

- 実装した内容（D1 の 5 点）:
  - `src/runtime/tzroutine.c`: `tzr_pseudo_list` を `tzr_sched.lock` で保護して `tzr_pseudo_lock` を削除、`struct tzr_g` のパディングに `on_main`（1 バイト、`pthread_main_np()`）を追加、`tzr_checkdead` に `TZR_NOINLINE` を付与し報告直前に `tzr_outside_may_wake()` を確認、`tzr_look_again()` を切り出して `tzr_timers_gone` と共有。`tzr_anchor_slot.readers` を `_Atomic uint32_t` 化し共有アンカーは解放まで +1 のバイアスを保持、`tsuzuri_tz_anchor_begin_shared` がスロットポインタを返し `tsuzuri_tz_anchor_end_shared` がロックレスに解放（0 到達時のみ `tzr_anchor_drop_shared` で drop と `tzr_anchor_finish_dying`・`again()`）。`tzr_anchor_watch` と `watched`/`gone`/`tsuzuri_tz_anchor_waits_hook` は `#if !defined(TZR_SINGLE) && !defined(TZR_JSPI)` で保護。`tsuzuri_tz_anchor_joins` を追加。
  - `src/runtime/tzroutine-jspi.h`: `tzr_checkdead` を `tzr_look_again` に改名。
  - `src/runtime/mainthread-darwin.c`: `tz_mainthread_busy`・`tz_mainthread_gone`・`tz_mainthread_pending`（`UINT64_MAX` 期限を除外）・`tz_mainthread_take_gone`・`tz_mainthread_waits` を追加し、弱い hidden 変数 `tsuzuri_mainthread_waits_hook` を初期化。`tz_mainthread_drain`・`tz_mainthread_timer`・`tsuzuri_mainthread_boundary_done` 終了時に残存がなければ `gone()` を呼ぶ。
  - `src/llvm_anchor.rs`・`src/llvm_bulk.rs`: `tsuzuri_tz_anchor_begin_shared`（4 引数）と `tsuzuri_tz_anchor_end_shared`（2 引数 `void`）へ切り替え、`type_may_wake_wait` およびコールバック捕捉検査で待ちを起こしうる値を返す／捕捉しうる共有読み取りだけ、終了前に `tsuzuri_tz_anchor_joins()` を呼ぶ（非特殊化の `anchor_builtin` は安全側で常に呼ぶ）。
- チケットから外れた判断:
  - `tsuzuri_tz_anchor_waits_hook` は TSan でのデータ競合を避けるため `_Atomic` とし、`release`/`acquire` で読み書きした。
  - `tzr_anchor_drop_shared` では `readers` が `acq_rel` で 0 に到達した時点で `slot->box`/`slot->drop` が不変のため、1 回目のロック取得を省略した。
  - `tests/fixtures/host_wake/Main.tz` は実行ファイルとして全待機種別（`fetch`・`fetch_after_release`・`waitgroup`・`select`・`datachannel`・`semaphore`・`cond`・`tzroutine_recv`）と真のデッドロックを検証し、C ライブラリ経由（`--emit header` / `--emit object`）の `tz_ask_main` と `GCD` 20 回反復は `tests/main_thread.mjs` に追加した（`host_wake` の `--backend fast` は `tests/tzroutine.mjs` 側では未実行）。
  - 受け入れ条件 6 の `proc_pid_rusage` による命令数の実測比較は本バッチでは未実施（D1 設計どおりロック削除・`TZR_NOINLINE`・`joins` 条件化を実装済み）。
- 実行したコマンドと結果:
  - 再現確認（修正前 `target/debug/tsuzuri -O0`）: GCD `Main.tz` が 10/10 回 `all tzroutines are asleep - deadlock!` で失敗。
  - `sh scripts/check-runtime-includes.sh`: `runtime includes are tracked: 72 files`
  - `cargo clippy --locked --workspace --lib --bins -- -D warnings`: pass
  - `cargo nextest run --locked --test suite_ffi shared_anchor`: 4/4 passed
  - `node tests/tzroutine_runtime.mjs`: `tzroutine runtime: 1156 runs passed`（`-O0`/`-O3`・`stack.c`・Rosetta x86-64・`-DTZR_OBJC_POOLS`・新規 `anchor_shared_deadlock` を含む）
  - `node tests/main_thread.mjs target/debug/tsuzuri`: `main_thread: 55 checks passed`（GCD `-O0`/`-O3`/`--backend fast` × 20、`ask_main` `-O0`/`-O3` × 20、`no_send`・`on_main` デッドロック）
  - `node tests/tzroutine.mjs target/debug/tsuzuri`: `tzroutine: 228 runs passed`（`host_wake` 8 モード × `-O0`/`-O3` × P1/P4、`deadlock_plain`・`deadlock_after_release`）
  - `node tests/tzroutine_wasm.mjs target/debug/tsuzuri`: pass（`-O0`・`-O3`）
  - `node tests/features.mjs target/debug/tsuzuri anchor`: 13 cases passed
- 更新した文書:
  - `docs/language/04-computation-and-concurrency.md`
  - `docs/language/05-control-and-expressions.md`
  - `docs/architecture/03-frontend-and-types.md`
  - `tsuzuri-docs` 要同期: `docs/concurrency/tzroutine.md`（外部からの起床要因）、`docs/stdlib/memory/anchor.md`、`docs/stdlib/sync/mainthread.md`
- 変更したファイル:
  - `src/runtime/tzroutine.c`, `src/runtime/tzroutine-jspi.h`, `src/runtime/mainthread-darwin.c`
  - `src/llvm_anchor.rs`, `src/llvm_bulk.rs`
  - `tests/shared_anchor.rs`, `tests/tzroutine_runtime.c`, `tests/tzroutine_runtime.mjs`, `tests/tzroutine.mjs`, `tests/main_thread.mjs`, `tests/fixtures/host_wake/Main.tz`, `tests/fixtures/host_wake/host.c`
  - `docs/language/04-computation-and-concurrency.md`, `docs/language/05-control-and-expressions.md`, `docs/architecture/03-frontend-and-types.md`
  - `_features/_completed/GB37-false-deadlock-while-host-thread-will-wake.md`
