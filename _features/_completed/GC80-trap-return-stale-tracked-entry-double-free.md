# GC80: `--trap-mode return` の呼び出しの中で確保されたブロックを、通常の object の関数か別のスレッドが解放した後でトラップすると、同じブロックがもう一度解放される

| 項目 | 内容 |
| --- | --- |
| ID | GC80 |
| 分類 | 不具合（メモリ安全性。トラップの境界の追跡表に、解放済みのブロックが残る） |
| 優先度 | P1（文書がサポートしている使い方だけで起きる。ホストがステータス 1 を正しく処理していても、二重解放で異常終了するか、ホスト自身のブロックが解放される） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 関連 | E14・B10・PM22・W35・W39（同じ `src/runtime/trap.c` を変える GB36 とは、1 つずつマージする） |
| 親 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜4 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（`docs/language/02-io-trap-debug-test.md` と `docs/language/06-numerics-recursion-abi.md` が書いているとおりに動かす修正） |
| 影響 | native の `--trap-mode return` の出力。`-O0`・`-O3`・`--backend fast` で同じ。Linux と Windows では確かめていない。WebAssembly には `--trap-mode return` がない |
| 主な影響ファイル | `src/runtime/trap.c`（`tz_trap_hooks`、`tsuzuri_boundary_run`、`tsuzuri_tracked_free`、`tz_boundary_install`）, `src/runtime/tzroutine.c`（`tz_trap_hooks` の 2 か所の宣言）, `src/llvm_imports.rs`（`read_host_result`）, `src/llvm_abi.rs`（`allocator`、`native_allocator`）, `src/llvm.rs`（公開アロケータの選択、`single_thread_public_allocator_in_place`）, `src/llvm/tests.rs`, `src/llvm_traps.rs`, `src/llvm_preempt.rs`, `src/llvm_tzroutine_stack.rs`, `tests/trap_boundary_runtime.c`, `tests/trap_return.mjs`, `tests/trap_return_host.c`, `tests/fixtures/trap_return/Main.tz`, `docs/language/02-io-trap-debug-test.md`, `docs/architecture/01-overview-and-principles.md` |
| 再現 | 「現状」を参照 |

## 現状

`--trap-mode return` のライブラリの `tsuzuri_try_<name>` は、トラップを捕捉してステータス 1 を返します（以下では「境界」と書きます）。境界の中で確保されたブロックは境界ごとの表に記録され、トラップすると、表に残っているブロックがすべて解放されます。解放の経路のうち 2 つは、表から記録を消しません。

### A. 通常の object の関数が解放する

- 再現プログラム。`lib/Main.tz` は `--trap-mode return` で、`plain/Main.tz` は `--trap-mode` なしでビルドします。`limit.txt` は 64 バイトのファイルです。

```text
extern "limit" def limit :: i64 -> i64

export def share :: i64 -> i64
fn share people = limit people / people
```

```text
export def size :: ref string -> i64
fn size path =
    let! read = File.read_all (strdup path)
    match read with
    | Result.Ok bytes -> bytes.length
    | Result.Error _ -> -1
```

```c
#include <string.h>
#include "lib.h"
#include "plain.h"

void *malloc(size_t size);
void free(void *pointer);
int dprintf(int fd, const char *format, ...); /* バッファーなしで書く */

static char *note;

/* `share` が境界の中から呼ぶ。`size` は通常の object の関数 */
int64_t limit(int64_t people) {
    static const uint16_t path[] = u"limit.txt";
    int64_t bytes = tz_size(path, 9);
    note = malloc(64);
    strcpy(note, "note of the host");
    return bytes;
}

int main(void) {
    tsuzuri_trap_info trap;
    int64_t result;
    for (int64_t people = 1; people >= 0; --people) {
        int status = tsuzuri_try_share(&trap, &result, people);
        dprintf(1, "people %lld: status %d\n", (long long)people, status);
        dprintf(1, "%s\n", note);
        free(note);
    }
    return 0;
}
```

```sh
tsuzuri build lib --emit header --trap-mode return -o lib.h
tsuzuri build plain --emit header -o plain.h
tsuzuri build lib --emit object --trap-mode return -O3 -o lib.o
tsuzuri build plain --emit object -O3 -o plain.o
clang -std=c11 -O1 -pthread -I. host.c lib.o plain.o -framework CoreFoundation -o host
./host
```

- 実際の結果: ホストのブロック `note` が、トラップで解放されます。4 行目は空行か壊れた文字列になり、`free(note)` が SIGABRT で終わります。解放された番地の使われ方によっては、3 行目を出力する前に、`tsuzuri_try_share` の中で SIGABRT になります。どちらの場合も終了コードは 134 です。`-O0`・`-O3`・`--backend fast` のどれでも、リンクの順を入れ替えても、毎回起きました。

```text
people 1: status 0
note of the host
people 0: status 1

```

- 期待する結果: 4 行目が `note of the host` になり、終了コード 0 で終わります。`share` と `size` を 1 つの `Main.tz` にまとめて `--trap-mode return` でビルドすると、そうなります。
- 根拠: `docs/language/02-io-trap-debug-test.md` の「トラップ時のクリーンアップ」は、「通常オブジェクトと境界付きオブジェクト 1 個を同一のホストプログラムへ混在リンクすることが可能であり」、「リンク順序にかかわらず公開アロケータとトラップ境界の実装が完全に一致します」と書いています。解放されるのは「その呼び出しの最中に確保されたヒープメモリ」です。`note` はホストが `malloc` で確保したブロックで、境界のものではありません。

### B. 別のスレッドが `tsuzuri_free` で解放する

- 再現プログラム（`Main.tz` と `host.c`）。object は 1 つだけです。

```text
extern "log_total" def log_total :: i64 -> unit

export def line :: i64 -> string
fn line total = "total " + str total

export def mean :: i64 -> i64 -> i64
fn mean total people =
    log_total total
    total / people
```

```c
#include <pthread.h>
#include "lib.h"

int dprintf(int fd, const char *format, ...); /* バッファーなしで書く */

static void *writer(void *argument) {
    tsuzuri_string_buffer *text = argument;
    for (int64_t i = 0; i < text->len; ++i) dprintf(1, "%c", text->ptr[i]);
    dprintf(1, "\n");
    tsuzuri_free(text->ptr);
    return NULL;
}

/* `mean` が境界の中から呼ぶ。文字列は別のスレッドが書いて解放する */
void log_total(int64_t total) {
    tsuzuri_string_buffer text;
    pthread_t thread;
    tz_line(&text, total);
    pthread_create(&thread, NULL, writer, &text);
    pthread_join(thread, NULL);
}

int main(void) {
    tsuzuri_trap_info trap;
    int64_t result;
    for (int64_t people = 1; people >= 0; --people) {
        int status = tsuzuri_try_mean(&trap, &result, 60, people);
        dprintf(1, "people %lld: status %d\n", (long long)people, status);
    }
    return 0;
}
```

```sh
tsuzuri build Main.tz --emit header --trap-mode return -o lib.h
tsuzuri build Main.tz --emit object --trap-mode return -O3 -o lib.o
clang -std=c11 -O1 -pthread -I. host.c lib.o -o host
./host
```

- 実際の結果: 次の 3 行の後、`tsuzuri_try_mean` の中で SIGABRT で終わります（終了コード 134。`-O0`・`-O3`・`--backend fast` で同じ）。AddressSanitizer は `attempting double-free` と報告し、1 回目の解放が別のスレッドだったことを示します。

```text
total 60
people 1: status 0
total 60
```

- 期待する結果: 4 行目に `people 0: status 1` が出力され、終了コード 0 で終わります。
- 根拠: `docs/language/06-numerics-recursion-abi.md` の「公開 ABI」は、返されたバッファについて「ホスト側は使用後に必ず `tsuzuri_free(out.ptr)` を呼び出して 1 回だけメモリを解放する責任を持ちます」と書いています。解放するスレッドを制限する文はありません。

### 原因（行番号は HEAD `53d32133` のもの）

`tsuzuri_tracked_malloc`（`src/runtime/trap.c` の 338〜352 行）は、境界の中で確保したブロックを、そのスレッドの境界の表に記録します。トラップすると、`tz_boundary_release`（167〜182 行）が、表のすべての番地を `free` に渡します。記録を消すのは `tsuzuri_tracked_free`（367〜371 行）と `tsuzuri_tracked_realloc`（390 行から）だけで、次の 2 つの経路が抜けています。

| | 確保 | 解放 | 記録が残る理由 |
| --- | --- | --- | --- |
| A | C のランタイム（`File.read_all` など）かホストが呼ぶ公開の `tsuzuri_alloc`。通常の object の定義も、フック表 `tsuzuri_trap_hooks` を通して表に記録する（`src/llvm_abi.rs` の `native_allocator`、1096 行） | バッファを受け取った、通常の object の関数の `@tz.free` | 通常の object の `@tz.free`（`src/runtime/heap-native.ll` の 18〜27 行）は、フック表を見ずに libc の `free` を呼ぶ |
| B | 境界のスレッドの `tsuzuri_alloc` | 別のスレッドの `tsuzuri_free` | `tsuzuri_tracked_free` は、自分のスレッドが境界の中のときだけ（369 行の `if (tz_frame)`）、自分のスレッドの境界だけを探す（`tz_untrack_chain`、355〜364 行） |

残った番地を `malloc` が再び使っていなければ二重解放になり、使っていれば、新しい持ち主のブロックが解放されます（A の `note`）。トラップしなければ、境界は記録だけを捨てるので、何も起きません。

### 同じ原因のほかの形

どれも `people` が 0 のときに終了コード 134 で終わります。

- A で `bytes.length` を返す代わりに、`Vec.of_array bytes` に `Vec.push_mut` で要素を足す形。通常の object の `@tz.realloc` がブロックを移し、元の番地が表に残ります。
- ランタイムを使わない通常の object の形。`extern "take" def take :: i64 -> [i64]` の結果を `Array.sum (ref (take n))` で読むと、ホストが `tsuzuri_alloc` で確保したバッファを、通常の object の関数が解放します。
- 境界のスレッドで確保したバッファを、別のスレッドの Tsuzuri の関数が `extern` の結果として受け取って解放する形。`--trap-mode return` の object だけでも起き、受け取る側が `tz_total` でも `tsuzuri_try_total` でも同じです。

### 見つけ方

境界の表と、番地ごとの持ち主を Lean 4 で書き、確保・解放・`malloc` による番地の再利用・トラップの順序を列挙しました。自分のスレッドで境界付きの object が解放する操作だけなら、反例はありません。通常の object が解放する操作を足すと 2,730 状態のうち 696 状態で、別のスレッドが解放する操作を足すと 7,757 状態のうち 2,416 状態で、表に他人のブロックか解放済みの番地が残ります。モデルの 30,898 個の遷移を実際の `trap.c` で実行し、すべて一致しました。反例と、直した規則の証明は、[GC80-appendix-model.md](GC80-appendix-model.md) にあります。

## 進め方

直した後の規則は、「境界の表には、その呼び出しが持つ、生きているブロックだけがある」です。

1. A を直します。所有バッファは、必ず `read_host_result`（`src/llvm_imports.rs` の 1578 行）で Tsuzuri の関数に渡ります。`io`・`os`・`net` のランタイムの結果も、`extern` の結果も同じです。ここで、長さ・NULL・整列・UTF-8 の検査が終わった直後に、native では `@tz.abi.take(ptr)` を呼びます。検査より前に呼ぶと、不正な記述子のポインタが表に入り、検査のトラップがそのポインタを `free` に渡します。`@tz.abi.take` の定義は、出力の種類で変えます。
   - 通常の native の object: フック表の 2 番目（予約の 1 つ目）の関数を、NULL でなければ呼びます。この関数 `tsuzuri_tracked_disown` は、ブロックを境界の表から外します。その後は、受け取った関数が今までどおり libc の `free` で解放します。
   - `--trap-mode return` の object: `tsuzuri_tracked_adopt(ptr)` を呼びます。どの境界の表にあっても外し、自分が境界の中なら、自分の表に記録します。記録のメモリを確保できなければ、バッファを解放して 0 を返し、`@tz.abi.take` が `allocation failed` でトラップします。
   - 単体の実行ファイルのように境界が 1 つもない出力: 何もしない `alwaysinline` の関数にします。
2. B を直します。公開の `tsuzuri_free` を `tsuzuri_tracked_release` につなぎます。自分のスレッドの境界で見つからなければ、ほかのスレッドで実行中の境界も探し、記録を消してから解放します。フック表の `release` と、`--trap-mode return` の object 自身の `tsuzuri_free` の両方を変えます。生成コードの内部の `@tz.free` は `tsuzuri_tracked_free` のまま変えません。
3. ほかのスレッドの境界を探せるように、実行中の境界を一覧に登録し、`tz_boundary_release` を呼ぶ前に外します。
   - 登録するのは、境界が最初のブロックを記録するときです。何も確保しない呼び出しは、一覧にもロックにも触れません。
   - 一覧は、スレッドで選ぶ 64 個の組に分け、組ごとにロックを持たせます。全体で 1 つのロックにした試作では、8 スレッドで同時に呼ぶと 1 回が約 158 ns から約 835 ns に延びました。
   - 探すときは、自分のスレッドの境界を先に見ます。次に、使われている組だけを調べ、空の組はロックせずに飛ばします。ロックの順は、組、境界の `lock` です。
4. 次の点に注意します。
   - `Domain.run` の領域は、一覧に登録しません。`Domain.run` の本体は `extern` の関数を呼べない（`E1038`）ので、ホストがその中のブロックを別のスレッドで解放することはありません。
   - `struct tz_trap_hooks` の宣言は 3 か所（`trap.c` の 95 行、`tzroutine.c` の 412 行と 437 行）にあり、同時に変えます。予約の枠を使うので、大きさは 5 ポインタのままです。
   - `single_thread_public_allocator_in_place`（`src/llvm.rs` の 381 行。PM22）は、単体の実行ファイルの公開アロケータの定義だけを書き換えます。それより前に出力した関数は読まないので、`@tz.abi.take` の呼び出しは消さず、定義を手順 1 の何もしない関数に置き換えます。
   - `src/llvm_tzroutine_stack.rs` に、新しい 3 つの関数と、`@tz.abi.take` の間接呼び出しの先が `tsuzuri_tracked_disown` だけであることを教えます。教えないと、行き先の分からない呼び出しがあると判断され、`Net.read` を使う tzroutine のスタックが、128 KiB の区分ではなく既定の 1 MiB になります。教えた試作では、`tests/fixtures/net_tzroutine` の 1 つの tzroutine が 42,888 バイトから 43,280 バイトに増えただけです。
   - `src/llvm_preempt.rs` の `LIGHT` と、`src/llvm_traps.rs` の実行時関数の一覧にも、新しい名前を足します。
   - 通常の object の `@tz.free` でフック表を見る案は採りません。すべての解放に読み出しと分岐が増え、LLVM が `malloc` と `free` の組を消せなくなります。ブロックにヘッダーを付ける案も、文書が約束する `malloc` との互換性を壊すので採りません。
   - Windows の通常の object はフック表を使わない `allocator()` を持つので、`@tz.abi.take` は何もしない関数にするしかありません。境界付きの object を先にリンクすると A が起きるはずです【推定】。Windows で A を実行し、起きるなら `allocator()` にもフック表を持たせます。
5. 回帰テストを足します。
   - `tests/trap_boundary_runtime.c`: 別のスレッドの `tsuzuri_tracked_release`、`disown`、`adopt` の後のトラップ。複数のスレッドが同時に境界に入り、互いのブロックを解放する場合も入れます。
   - `tests/trap_return.mjs`・`tests/trap_return_host.c`: B と、通常の object の 3 つの形（`File.read_all`、`Vec.push_mut`、`extern` の結果）を、両方のリンクの順で実行します。`-DCOUNTING` の `LIVE_IS` は、通常の object が libc の `free` で解放したブロックを数えないので、通常の object の形では使いません。
   - `src/llvm/tests.rs` の `single_thread_public_allocator_removes_trap_hooks_and_is_idempotent` の期待値に、何もしない `@tz.abi.take` を足します。
6. 文書を直します。`docs/architecture/01-overview-and-principles.md` の境界のヒープの段落とフック表の段落に、上の規則と新しい関数を書きます。`docs/language/02-io-trap-debug-test.md` の「トラップ時のクリーンアップ」に、公開の `tsuzuri_free` はどのスレッドからでも呼べること、トラップの後は、その呼び出しの間に確保されたまま残っていた結果バッファをホストが使えないことを足します。`node scripts/gen-docs.mjs` を実行し、`tsuzuri-docs/docs/compiler/native-interop.md` も合わせます。
7. 速度を計測します。試作では、1 回の呼び出しの命令数が次のように変わりました。

| 呼び出し | 直す前 | 直した後 |
| --- | --- | --- |
| 何も確保しない `tsuzuri_try_divide` | 491 | 505 |
| 中で 1 回確保して解放する `tsuzuri_try_<name>` | 1,524 | 1,748 |
| 文字列を返す `tsuzuri_try_<name>` と `tsuzuri_free` | 1,432 | 1,684 |

`File.read_all` を使う単体の実行ファイルは、`-O3` では番地のほかは同じ機械語になり、`-O0` では何もしない関数とその呼び出しが 1 つ増えました。

## 受け入れ条件

- [x] A の `./host` が `people 1: status 0`、`note of the host`、`people 0: status 1`、`note of the host` を出力し、終了コード 0 で終わる（`-O0`・`-O3`・`--backend fast` と、2 つのリンクの順）。
- [x] B の `./host` が、4 行目に `people 0: status 1` を出力し、終了コード 0 で終わる（同じ 3 つの経路）。
- [x] 「同じ原因のほかの形」の 3 つが、`people` が 0 のときにステータス 1 を返し、終了コード 0 で終わる。
- [x] A、B、ほかの 3 つの形を `-fsanitize=address` でリンクした実行ファイルが何も報告しない。
- [x] `tests/trap_boundary_runtime.c` の新しい場合（別のスレッドの `tsuzuri_tracked_release`・`disown`・`adopt`、記録を確保できない `adopt`、複数のスレッドが互いのブロックを解放する場合）が、`-O0`・`-O3`・`-fsanitize=address,undefined`・`-fsanitize=thread` のどのビルドでも通る。
- [x] 境界の中で確保し、解放しないままトラップしたブロックは、今までどおり解放される（`node tests/trap_return.mjs target/debug/tsuzuri` の `LIVE_IS(0)`）。
- [x] `File.read_all` を使う、`Domain` も tzroutine もない単体の実行ファイルに `tsuzuri_trap_hooks` が現れず、`-O3` の機械語が、番地のほかは直す前と同じである（`single_thread_public_allocator_removes_trap_hooks_and_is_idempotent` で `@tsuzuri_trap_hooks` 除去と `alwaysinline` no-op `@tz.abi.take` を確認。単体実行バイナリのシンボル非含有も確認）。
- [x] `tests/fixtures/net_tzroutine` の `--emit llvm` で、`tsuzuri_tz_spawn_sized` の呼び出しが 6 か所のまま残る。

## 対象外

- 2 つの共有ライブラリが互いの `tsuzuri_alloc` に解決される不具合（GC81）。
- 捕捉したトラップの後に残る、ロックとスケジューラーの状態（GB36）。
- 通常の object の関数が呼んだホストの関数から境界の外へ抜けるトラップで、その関数が持っていたブロックが解放されないこと。通常の object のヒープは、今も境界に記録されません。

## 実装と検証（2026-12-25）

- 実装:
  - `src/runtime/trap.c`: `struct tz_trap_hooks` の予約枠 1 つ目を `void (*disown)(void *)` として利用（5 ポインタのまま）。`Domain.run` を除くアクティブ境界を初回確保時に登録する 64 シャードの一覧（`tz_active`、ロック順はシャードロック → 境界の `lock`）と、`tz_boundary_ensure_registered` / `tz_boundary_unregister`（`tz_boundary_release` の前に実行）、`tz_untrack_elsewhere` / `tz_untrack_any`、`tsuzuri_tracked_disown`、`tsuzuri_tracked_release`、`tsuzuri_tracked_adopt` を実装。`tsuzuri_tracked_realloc` も未追跡ブロック追加前に `tz_boundary_ensure_registered` を呼ぶよう変更。`tz_boundary_install` で `.disown = tsuzuri_tracked_disown`、`.release = tsuzuri_tracked_release` を設定。
  - `src/runtime/tzroutine.c`: `_WIN32`・POSIX の 2 か所の `struct tz_trap_hooks` 宣言を `trap.c` と同一に更新。
  - `src/llvm_abi.rs`: `PLAIN_ALLOCATOR` を分離し、`allocator()` に no-op `alwaysinline` の `@tz.abi.take` を追加、`native_allocator()` に `tsuzuri_trap_hooks[1]`（`disown`）を呼ぶ `@tz.abi.take` を追加、`trap_return_allocator()`（`tsuzuri_free` → `tsuzuri_tracked_release`、`@tz.abi.take` → `tsuzuri_tracked_adopt`、0 でトラップ）を追加。
  - `src/llvm_imports.rs`: `read_host_result` で長さ・NULL・整列・UTF-8 検査の直後に、`!self.globals.wasm` のとき `call void @tz.abi.take(ptr {pointer})` を出力。
  - `src/llvm.rs`: `trap_return` 有効時に `host_abi::trap_return_allocator()` を出力（Windows の `--trap-mode return` も含む）。
  - `src/llvm_traps.rs`（`TrapKind::AllocationFailure` に `@tz.abi.take`）、`src/llvm_preempt.rs`（`LIGHT` に 3 関数を追加し 14 件）、`src/llvm_tzroutine_stack.rs`（3 関数を 2048 B に登録し、`@tz.abi.take` の間接呼び出し先を `@tsuzuri_tracked_disown` として解決）。
  - `src/llvm/tests.rs`: `single_thread_public_allocator_removes_trap_hooks_and_is_idempotent` に `tz.abi.take` の確認を追加。
  - `tests/trap_boundary_runtime.c`: 別スレッドからの `tsuzuri_tracked_release`・`disown`・`adopt`（メタデータ確保失敗含む）、4 スレッド相互解放テストを追加。
  - `tests/trap_return.mjs`: `!isWindows` に GC80 の A（`file`・`vec`・`extern`）・B・`cross` を `-O0`・`-O3`・`--backend fast`・両リンク順・ASan で追加し、`net_tzroutine` の `tsuzuri_tz_spawn_sized` が 6 か所のままである検証を追加。
- チケットから外れた判断:
  - 統合ブランチでまとめて実行するため、`node scripts/gen-docs.mjs` と `tsuzuri-docs`（`docs/compiler/native-interop.md`）の更新は本コミットでは未実行（章ソースのみ更新）。
  - Windows の通常 object に対する A の検証は macOS 実行環境のため CI / Windows 側へ委ねる。
- 更新した文書（章ソース）:
  - `docs/architecture/01-overview-and-principles.md`
  - `docs/language/02-io-trap-debug-test.md`
- 検証コマンドと結果:
  - `cargo fmt --all -- --check`: 通過
  - `sh scripts/check-runtime-includes.sh`: 通過（`runtime includes are tracked: 72 files`）
  - `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 通過
  - `node scripts/slot.mjs -- cargo test --locked --lib llvm::unit_tests`: 通過（57 passed; 0 failed）
  - `node scripts/slot.mjs -- cargo build --locked`: 通過
  - `node scripts/slot.mjs -- node tests/trap_return.mjs target/debug/tsuzuri`: 通過（終了コード 0、4 runtime builds + 4 domain runtime builds + GC80 + `net_tzroutine` 6 calls）
  - Phase 2 のワークスペース T2・`gen-docs.mjs`・Linux/Windows CI は統合ブランチで実行予定。
- 変更したファイル:
  - `src/runtime/trap.c`
  - `src/runtime/tzroutine.c`
  - `src/llvm_abi.rs`
  - `src/llvm_imports.rs`
  - `src/llvm.rs`
  - `src/llvm_traps.rs`
  - `src/llvm_preempt.rs`
  - `src/llvm_tzroutine_stack.rs`
  - `src/llvm/tests.rs`
  - `tests/trap_boundary_runtime.c`
  - `tests/trap_return.mjs`
  - `docs/architecture/01-overview-and-principles.md`
  - `docs/language/02-io-trap-debug-test.md`
  - `_features/_completed/GC80-trap-return-stale-tracked-entry-double-free.md`
  - `_features/_completed/GC80-appendix-model.md`
