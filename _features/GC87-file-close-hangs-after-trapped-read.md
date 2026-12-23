# GC87: `--trap-mode return` で `File.read` がメモリ不足でトラップすると、同じハンドルの `File.close` が永久に戻らない

| 項目 | 内容 |
| --- | --- |
| ID | GC87 |
| 分類 | 不具合（ハング。トラップで飛ばされる後始末） |
| 優先度 | P2（メモリ不足のときだけ起きる。ホストがステータス 1 を正しく処理して、ファイルを閉じようとすると止まる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | E14・G79・G82・G97・PM23 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルとの照合のために OS のランタイムの確保の位置を調べて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、`os-windows.h` を除いて、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（`docs/language/02-io-trap-debug-test.md` が書いているとおりに `File.close` を終わらせる修正） |
| 影響 | native の `--trap-mode return` の出力。`-O0`・`-O3`・`--backend fast` で同じ。Linux と Windows では確かめていない |
| 主な影響ファイル | `src/runtime/os.c`（`tz_os_handle_now`、`tz_os_handle_file`）, `src/runtime/os-windows.h`（同じ 2 つの関数）, `tests/os_runtime.c` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz` と、macOS の `host.c`）。`log.txt` は `hello, log` の 10 バイトです。ホストは、アドレス空間を制限してから 1 GiB の `File.read` を呼びます。1 GiB は、`File.read` が受け付ける最大の長さです。

```text
export def start :: ref string -> File.Handle
fn start path =
    let! opened = File.open (strdup path) File.Read
    match opened with
    | Result.Ok handle -> handle
    | Result.Error _ -> File.stdin ()

export def piece :: File.Handle -> i64 -> i64
fn piece handle count =
    let! read = File.read handle count
    match read with
    | Result.Ok bytes -> bytes.length
    | Result.Error _ -> -1

export def finish :: File.Handle -> i64
fn finish handle =
    let! closed = File.close handle
    match closed with
    | Result.Ok _ -> 0
    | Result.Error _ -> -1
```

```c
#include <mach/mach.h>
#include <sys/resource.h>
#include <unistd.h>
#include "lib.h"

int dprintf(int fd, const char *format, ...); /* バッファーなしで書く */

int main(int argc, char **argv) {
    struct rlimit limit;
    mach_task_basic_info_data_t info;
    mach_msg_type_number_t count = MACH_TASK_BASIC_INFO_COUNT;
    tsuzuri_trap_info trap;
    tz_record_4File_6Handle handle;
    int64_t length = -9, closed = -9;
    (void)argv;
    tsuzuri_try_start(&trap, &handle, u"log.txt", 7);
    if (argc > 1) { /* アドレス空間の上限を、今の大きさ + 512 MiB にする */
        task_info(mach_task_self(), MACH_TASK_BASIC_INFO, (task_info_t)&info, &count);
        getrlimit(RLIMIT_AS, &limit);
        limit.rlim_cur = info.virtual_size + (512ull << 20);
        setrlimit(RLIMIT_AS, &limit);
    }
    dprintf(1, "read: status %d", tsuzuri_try_piece(&trap, &length, &handle, 1 << 30));
    dprintf(1, ", length %lld\n", (long long)length);
    alarm(5); /* 返らなければ、5 秒で SIGALRM が止める */
    dprintf(1, "close: status %d", tsuzuri_try_finish(&trap, &closed, &handle));
    dprintf(1, ", result %lld\n", (long long)closed);
    return 0;
}
```

```sh
tsuzuri build Main.tz --emit header --trap-mode return -o lib.h
tsuzuri build Main.tz --emit object --trap-mode return -O3 -o lib.o
clang -std=c11 -O1 -pthread -I. host.c lib.o -framework CoreFoundation -o host
```

- 実際の結果: `./host limit` では、`File.read` がステータス 1 を返した後、`File.close` が戻りません。

| 実行 | 出力 | 終了コード |
| --- | --- | --- |
| `./host`（制限なし） | `read: status 0, length 10`、`close: status 0, result 0` | 0 |
| `./host limit` | `read: status 1, length -9` | 142（5 秒後の SIGALRM） |

- 期待する結果: `./host limit` も `close: status 0, result 0` を出力し、終了コード 0 で終わります。
- 根拠: `docs/language/02-io-trap-debug-test.md` の「File.Handle」は、「`File.close` は、操作の成否にかかわらず指定されたハンドルを確実に無効化します。」、「通常ファイル（中略）の `File.close` は、実行中の読み書きの終了を待ってからディスクリプタを閉じ、OS のクローズの結果を返します。」と書いています。`File.read` はトラップで終わっていて、実行中の読み書きはありません。

- 原因（`src/runtime/os.c`。行番号は HEAD `53d32133` のもの）:
  1. `tz_os_handle_now`（898〜905 行）は、`tz_os_resolve_file` でハンドルの使用数 `uses` を 1 増やし（783 行）、`tz_os_handle_file` を呼び、`tz_os_release_file`（903 行）で減らします。
  2. `tz_os_handle_file` は、その間に `tsuzuri_alloc(count)`（863 行）を呼びます。`tsuzuri_alloc` は、確保に失敗するとトラップします。境界の中では `longjmp` で抜けるので、903 行は実行されず、`uses` は 1 のまま残ります。
  3. 通常ファイルの `tz_os_close_now`（1003 行）は、自分の分を足し、`uses` が 1 になるまで `tz_os_file_idle` を待ちます（1011〜1019 行）。減らす人がいないので、永久に待ちます。

- 同じ原因のほかの形: FIFO などの通常ファイル以外では、`File.close` は待たずに成功を返しますが、ディスクリプタは開いたままになります。最後の使用者が閉じる決まりなのに、その使用者が戻らないためです。
- 見つけ方: 境界のモデルを実際のランタイムと照合するときに、`tsuzuri_alloc` がトラップする位置と、そこで持っている資源を、C のランタイムのソースで調べて見つけました。モデルには、ファイルの表は入っていません。

## 進め方

1. `tz_os_handle_now` が、`tz_os_resolve_file` より前にバッファを確保します。確保するのは、操作が 0（読み取り）で、`count` が 1 以上 `TZ_OS_MAX_RANDOM` 以下のときだけです。
   - バッファは `tz_os_handle_file` に渡します。ハンドルが無効か、読み取り用でなければ、`tsuzuri_free` で解放してから今と同じエラーを返します。
   - 使用数を数えている間に `tsuzuri_alloc` を呼ばなくなるので、トラップしても使用数は残りません。`src/runtime/net.c` の受信（1576〜1585 行）は、すでにこの順です。
   - `src/runtime/os-windows.h` の同じ関数（992 行で確保）も同じ順に変えます。
2. `tests/os_runtime.c` に段階を足します。このテストは自分の `tsuzuri_alloc` を持つので、指定した回だけ `longjmp` で抜けるようにします。通常ファイルの `tsuzuri_os_handle` の読み取りをそこで中断し、続けて `tsuzuri_os_close` が 0 を返すことを確かめます。試作では、直す前の `os.c` は `tsuzuri_os_close` で止まり、直した `os.c` は最後まで通りました。`tests/os_api.rs` がこのテストを実行します。

## 受け入れ条件

- [ ] `./host limit` が `read: status 1, length -9` と `close: status 0, result 0` を出力し、終了コード 0 で終わる（`-O0`・`-O3`・`--backend fast`）。
- [ ] `./host` の出力は変わらない。
- [ ] `tests/os_runtime.c` の新しい段階が、直した `os.c` で終わり、直す前の `os.c` では止まる。`tests/os_api.rs` のほかのテストも通る。
- [ ] 閉じたハンドルへの `File.read` と、書き込み用のハンドルへの `File.read` は、今と同じ `InvalidInput` を返し、確保したブロックが残らない（`os_runtime.c` の `tz_test_live_blocks`）。

## 対象外

- `File.read_all` が開いたファイルを読む途中でトラップしたとき、そのディスクリプタが残ること。PM23 が既知の制限として受け入れています。
- `File.read` の読み取り自体が終わらないときに、`File.close` が待ち続けること（G97 の仕様）。
