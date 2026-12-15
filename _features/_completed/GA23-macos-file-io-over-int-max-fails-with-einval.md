# GA23: macOS で、INT_MAX（2 GiB − 1 B）以上のファイル全体の読み込みと 2 GiB 以上の書き込みが `InvalidInput`（os error 22）で失敗し、`File.write_all`・`File.writes` は既存の内容を失う（`src/runtime/os.c` が残り全部を 1 回の `read(2)`・`write(2)` で要求する）

| 項目 | 内容 |
| --- | --- |
| ID | GA23 |
| 分類 | 不具合（macOS のファイル入出力、データの消失を含む） |
| 優先度 | P1（主要ホストの macOS で、正しい入力の読み書きが毎回失敗する。`File.write_all`・`File.writes` は `O_TRUNC` でファイルを切り詰めてから失敗するので、既存の内容を失う。1 GiB 以下に分けて `File.read_into`・`File.write_slice` を使う回避策があり、メモリ安全性の問題ではない） |
| 規模 | S（`src/runtime/os.c` に定数を 1 つ足し、3 か所の要求に上限を付ける。`tests/os_runtime.c` の段 1 つと、任意実行の `tests/os.mjs` の段 1 つ。文書は章の原稿の 2 文と、`README.md` の検証コマンドの 1 行の注記。生成 IR は変わらない） |
| 依存 | [E08](E08-os-api.md), [E27](E27-file-buffer-io-and-standard-streams.md) |
| 後続 | [PM23](../../_perfs/_completed/PM23-single-buffer-whole-file-read.md)（Wave 1。通常のファイルの新しい読み込みの経路も、このチケットの `TZ_OS_IO_CHUNK` を使う）, [PW00](../../_perfs/_completed/PW00-wave0-measurement-correction-and-rebaseline.md)（Wave 0 の親） |
| 関連 | [E22](E22-net-buffer-io-and-nodelay.md)（`net.c` の 1 回 1 GiB の上限の前例）, [G79](G79-file-handle-resolve-then-use-race-on-concurrent-close.md)・[G82](G82-close-returns-before-deferred-descriptor-close.md)（`tests/os_runtime.c` のハーネス）, [G96](G96-os-suite-posix-and-wasi-not-run-in-ci.md)（`tests/os.mjs` を走らせる CI の job）, [PM22](../../_perfs/_completed/PM22-eliminate-remaining-data-section-in-single-thread-executables.md)（Wave 1。同じ `src/runtime/os.c`・`tests/os_runtime.c` を変える）, [GA22](GA22-reference-not-synced-with-ks03-ks06-renames.md)（同じ Wave 0。Tsuzuri-Reference の改名を直す。このチケットの Reference の PR はその後に重ねる）, [GA24](GA24-ci-skips-cpu-kernel-dispatch-stack-overflow-and-bindings-suites.md)・[GA20](GA20-tensorio-docs-use-pre-ks05-open-mmap-names.md)・[GA21](GA21-language-docs-call-lto-full-the-default-despite-auto-thinlto.md)（同じ Wave 0。`README.md` の別の行を直し、GA20 は `src/runtime/os.c` のコメントの旧名も直すので、同じレーンになる） |
| 親 | [PW00](../../_perfs/_completed/PW00-wave0-measurement-correction-and-rebaseline.md) |
| 状態 | done |
| 起票 | 2026-12-15（性能改善計画（改訂 2）の起票中の検証で見つけた既存の問題。HEAD `81f331fe`） |
| 承認 | 不要（文書どおりの動作に直す。生成 IR は変わらない） |
| 影響 | macOS（Arm64）のネイティブの実行ファイルで、次の呼び出しが `Result.Error`（`InvalidInput`、code 22 = `EINVAL`）になる。① `File.read_all`・`File.reads`: 大きさが 2,147,483,647 B（`INT_MAX`）以上の通常のファイルと、2^31 B 以上を返すパイプ・FIFO・デバイス。② `File.write_all`・`File.writes`・`File.append`: 2^31 B 以上のデータ（`write_all`・`writes` は既存の内容を消してから失敗する）。③ `File.write`・`File.write_slice`（`File.stdout`・`File.stderr` のハンドルを含む）: 2^31 B 以上のデータ。これらを使う `TensorIO` の読み書き（`std/TensorIO.tz:27`・`:56` など）と、`BufIo` の `File.Handle` への書き込み（`std/BufIo.tz:131`）も同じ。Linux・Windows・`--wasm-host wasi` は影響を受けない |
| 手本にする既存実装 | `src/runtime/net.c:1474-1478`（`tz_net_receive` が 1 回の要求を `TZ_NET_MAX_RECV`（1 GiB、`:267`）で切る。コメントが macOS の EINVAL を名指しする）、`src/runtime/os-windows.h:320-321`・`:633-646`（Windows の `ReadFile`・`WriteFile` を 1 回 1 GiB までにする）、`tests/os_runtime.c:56-90`（`read`・`write` を差し替えて `os.c` を取り込むハーネス）、`tests/net_wasm.mjs:592-595`（メモリの量で大きな case を省く形）と、その変数を検証コマンドの行に書く `README.md:1298` |
| 主な影響ファイル | `src/runtime/os.c`, `tests/os_runtime.c`, `tests/os.mjs`, `docs/language/02-io-trap-debug-test.md`, `README.md`（ほかに Tsuzuri-Reference の docs/stdlib/sys/file.md） |
| 再現 | 「現状」の「再現【実測】」（macOS で、疎ファイルと 2^31 B の配列を使う。毎回同じ結果になる） |

## 現状

起票時の調査（2026-12-15、HEAD `81f331fe`、リリースビルド `tsuzuri 2026.12.14+stable.1`）。条件は macOS 27.2.1（26B131）、Apple M1 Max、メモリ 64 GiB。ほかの作業と重なった高負荷下（負荷平均 22〜38、`memory_pressure` の空き 69%）で実行した。判定は出力だけで行い、時間は測っていない。「再現」の 3・4 の C のプローブと模擬は、同日の再確認（同じ機械、負荷平均約 20）でも同じ出力になった。

### Wave の位置づけと分担

- Wave 0（親は [PW00](../../_perfs/_completed/PW00-wave0-measurement-correction-and-rebaseline.md)）の子チケットである。Wave 0 は 1 つのバッチトレインの PR（AGENTS.md の G70）にまとめ、子チケットごとに 1 つの自己完結したコミットを作り、最後に PW00 の締めくくりのコミットを置く。
- Wave 0 に置く理由: 計測の基準を要しない正しさの不具合で、データの消失を含むからである。Wave 1 の PM23 と PM22 が同じ `src/runtime/os.c`・`tests/os_runtime.c` を変える前に入れる（D6）。
- ほかの子チケットとの重なり:
  - PX05・PX06・PR47・GA14 の主な影響ファイルとは重ならない。
  - [GA20](GA20-tensorio-docs-use-pre-ks05-open-mmap-names.md) とは `README.md`（GA20 は `:180`・`:373`・`:507`・`:571`）と `src/runtime/os.c`（GA20 はコメントの `:338`・`:1326` の旧名の置き換えだけ）を、[GA21](GA21-language-docs-call-lto-full-the-default-despite-auto-thinlto.md) とは `README.md`（`:1027`）を共有する（どちらも 2026-12-15 の見直しで範囲が広がった）。直す行は別だが、このチケットは `os.c` に十数行を足すので、後に実装する方は、先に入った方の変更で行番号を読み直す。`train` はこれらと GA24 を同じレーンに置く。
  - [GA24](GA24-ci-skips-cpu-kernel-dispatch-stack-overflow-and-bindings-suites.md) とは `README.md` を共有する。GA24 は `:1299`・`:1302`・`:1321` を、このチケットは `:1293` を直し、どちらも行数を変えない。`node scripts/repo-kb.mjs train` は 2 つを同じレーンに置く。順序は問わない。
  - [GA22](GA22-reference-not-synced-with-ks03-ks06-renames.md) は Tsuzuri-Reference の約 110 ページ（docs/stdlib/sys/file.md を含む）を直す。このチケットの Reference の PR は、GA22 の Reference の PR をマージした後に、その上に重ねる（GA22 の D2。「進め方」の 5）。
  - 着手時に `node scripts/repo-kb.mjs train` のレーンで確かめ直す。
- 分担は次のとおり。
  - このチケット: 3 つのループ（`tz_os_read_file` の既存のループ、`tz_os_write_file`、`tz_os_write_fd_all`）の要求の上限と、定数 `TZ_OS_IO_CHUNK`。ハーネスの上限の模擬と段 `chunks`。`tests/os.mjs` の任意実行の大きなファイルの段と、その変数の `README.md` の注記。
  - [PM23](../../_perfs/_completed/PM23-single-buffer-whole-file-read.md)（Wave 1）: 通常のファイルの新しい読み込みの経路（`tz_os_read_regular`）。要求はこのチケットの `TZ_OS_IO_CHUNK` までにし、独自の定数を足さない。2 GiB＋1 B の検査は、このチケットの任意実行の段で行う。
  - [PM22](../../_perfs/_completed/PM22-eliminate-remaining-data-section-in-single-thread-executables.md)（Wave 1）: ファイルの表の mutex・cond の初期化と、`tests/os_runtime.c` の多スレッドの段。読み書きのループには触れない。その段は、このチケットの `TZ_OS_IO_CHUNK`（ハーネスでは 7）の下で走る。

### 再現【実測】

#### 1. 読み込み

```sh
T=$PWD/target/release/tsuzuri     # tsuzuri 2026.12.14+stable.1
S=$PWD/target/scratch/GA23
mkdir -p $S/read && cd $S/read
mkfile -n 2200m big.bin           # 2,306,867,200 B の疎ファイル
mkfile -n 2147483647 intmax.bin   # INT_MAX B の疎ファイル
printf 'hello\n' > small.bin
# 下の Main.tz を置く
TSUZURI_CACHE_DIR=$S/cache $T build . -O3 -o prog
/usr/bin/time -l ./prog
```

```tsuzuri
def length_text :: own string -> own Result<[ubyte], Os.Error> -> string
fn length_text label result =
    match result with
    | Result.Ok bytes -> label + ": ok length " + str bytes.length
    | Result.Error error -> label + ": Result.Error: " + Os.message (ref error)

def string_text :: own string -> own Result<string, Os.Error> -> string
fn string_text label result =
    match result with
    | Result.Ok text -> label + ": ok length " + str text.length
    | Result.Error error -> label + ": Result.Error: " + Os.message (ref error)

def main :: unit -> i32 = \() ->
    let! a = File.read_all "big.bin"
    do! IO.puts (length_text "File.read_all big.bin (2306867200 B)" a)
    let! b = File.reads "big.bin"
    do! IO.puts (string_text "File.reads big.bin (2306867200 B)" b)
    let! c = File.read_all "intmax.bin"
    do! IO.puts (length_text "File.read_all intmax.bin (2147483647 B = INT_MAX)" c)
    let! d = File.read_all "small.bin"
    do! IO.puts (length_text "File.read_all small.bin (6 B)" d)
    0
```

出力:

```text
File.read_all big.bin (2306867200 B): Result.Error: invalid input (os error 22)
File.reads big.bin (2306867200 B): Result.Error: invalid input (os error 22)
File.read_all intmax.bin (2147483647 B = INT_MAX): Result.Error: invalid input (os error 22)
File.read_all small.bin (6 B): ok length 6
             1982464  maximum resident set size
```

- 大きさがちょうど `INT_MAX` のファイルも失敗する。最初の要求が `st_size + 1`（2^31 B）になるからである。
- ピーク RSS は 1,982,464 B で、バッファに触れる前に失敗している。

#### 2. 書き込み（既存の内容の消失）

`$S/write` に次の Main.tz を置き、同じく `-O3` でビルドして実行した。

```tsuzuri
def unit_text :: own string -> own Result<unit, Os.Error> -> string
fn unit_text label result =
    match result with
    | Result.Ok _ -> label + ": ok"
    | Result.Error error -> label + ": Result.Error: " + Os.message (ref error)

def length_text :: own string -> own Result<[ubyte], Os.Error> -> string
fn length_text label result =
    match result with
    | Result.Ok bytes -> label + ": ok length " + str bytes.length
    | Result.Error error -> label + ": Result.Error: " + Os.message (ref error)

def main :: unit -> i32 = \() ->
    let! kept = File.writes "keep.txt" "precious\n"
    do! IO.puts (unit_text "File.writes keep.txt (9 B)" kept)
    let big: [ubyte] = Array.zero_create 2147483648
    let! opened = File.open "w_handle.bin" File.Write
    let handle = Result.get opened
    let sliced = File.write_slice handle (ref big)
    do! IO.puts (unit_text "File.write_slice handle (2147483648 B)" sliced)
    let! written = File.write handle big
    do! IO.puts (unit_text "File.write handle (2147483648 B)" written)
    let! _ = File.close handle
    let big2: [ubyte] = Array.zero_create 2147483648
    let! all = File.write_all "keep.txt" big2
    do! IO.puts (unit_text "File.write_all keep.txt (2147483648 B)" all)
    let! after = File.read_all "keep.txt"
    do! IO.puts (length_text "File.read_all keep.txt afterwards" after)
    let max: [ubyte] = Array.zero_create 2147483647
    let! n1 = File.write_all "/dev/null" max
    do! IO.puts (unit_text "File.write_all /dev/null (2147483647 B = INT_MAX)" n1)
    let over: [ubyte] = Array.zero_create 2147483648
    let! n2 = File.write_all "/dev/null" over
    do! IO.puts (unit_text "File.write_all /dev/null (2147483648 B = INT_MAX + 1)" n2)
    0
```

出力:

```text
File.writes keep.txt (9 B): ok
File.write_slice handle (2147483648 B): Result.Error: invalid input (os error 22)
File.write handle (2147483648 B): Result.Error: invalid input (os error 22)
File.write_all keep.txt (2147483648 B): Result.Error: invalid input (os error 22)
File.read_all keep.txt afterwards: ok length 0
File.write_all /dev/null (2147483647 B = INT_MAX): ok
File.write_all /dev/null (2147483648 B = INT_MAX + 1): Result.Error: invalid input (os error 22)
          2149515264  maximum resident set size
```

- 実行後のファイルの大きさは、`keep.txt`・`w_handle.bin` ともに 0 B だった（`ls -l`）。
- `File.write_all` は 9 B の `keep.txt` を 0 B にしてから失敗した。元の内容は失われる。
- `File.writes`（op 0）と `File.append`（op 1）の 2^31 B は実行していない。`File.write_all` と同じ `tz_os_write_file` を通るので、同じく失敗する【推定】（コードの読み）。`File.stdout`・`File.stderr` のハンドルも、`File.write` と同じ `tz_os_write_fd_all` を通る【推定】（コードの読み）。
- ピーク RSS 2,149,515,264 B は、2 GiB の配列 1 つ分が常駐したものである。

#### 3. システムコールの挙動

- `man 2 read`: 「read() and pread() will fail if the parameter nbyte exceeds INT_MAX, and they do not attempt a partial read.」「[EINVAL] The value provided for nbyte exceeds INT_MAX.」。`man 2 write` も同じ（「…and they do not attempt a partial write.」）。
- C のプローブ。`mmap` で予約し、触れないバッファを渡すので、メモリを使わない。`$S/probe.c` に置く。

```c
// read(2) and write(2) above INT_MAX into or from a reserved, untouched buffer (no memory is used).
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <stdio.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>

static void report(const char *label, ssize_t result) {
    if (result < 0) printf("%s -> %zd %s\n", label, result, strerror(errno));
    else printf("%s -> %zd\n", label, result);
}

int main(void) {
    size_t over = (size_t)INT_MAX + 1;
    unsigned char *buffer = mmap(NULL, over, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
    if (buffer == MAP_FAILED) return 1;
    int six = open("six.txt", O_RDONLY);
    report("read six.txt nbyte=INT_MAX+1", read(six, buffer, over));
    report("read six.txt nbyte=INT_MAX", read(six, buffer, over - 1));
    int out = open("out.bin", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    report("write out.bin nbyte=INT_MAX+1", write(out, buffer, over));
    int null = open("/dev/null", O_WRONLY);
    report("write /dev/null nbyte=INT_MAX+1", write(null, buffer, over));
    report("write /dev/null nbyte=INT_MAX", write(null, buffer, over - 1));
    return 0;
}
```

```sh
cd $S && printf 'hello\n' > six.txt
clang -O1 -o probe probe.c && ./probe && ls -l out.bin
```

```text
read six.txt nbyte=INT_MAX+1 -> -1 Invalid argument
read six.txt nbyte=INT_MAX -> 6
write out.bin nbyte=INT_MAX+1 -> -1 Invalid argument     # 通常のファイルは 0 B のまま
write /dev/null nbyte=INT_MAX+1 -> -1 Invalid argument
write /dev/null nbyte=INT_MAX -> 2147483647
```

#### 4. 大きさのわからない入力

- 実際に 2 GiB を超えて読むと数 GiB のメモリを使う。そこで、変更前の `os.c` を `read`・`realloc`・`free` の差し替えで取り込む模擬で確かめた。
  - `read` はメモリに触れずに要求どおりの数を返し、`INT_MAX` を超える要求だけを本物の `read` に渡す。
  - `realloc` は触れない新しい `mmap` を返す。
  - macOS だけで実行する。Linux では本物の `read` が 0x7ffff000 B まで書き込み、予約したメモリに触れる。
- `$S/mock.c` に置く（`os.c` の取り込みのパスは `$S` からの相対パス）。

```c
// Before the fix: the loop of tz_os_read_file for input of unknown size (/dev/zero), without memory. The mock
// read moves nothing and returns the size asked for, and passes a request above INT_MAX to the real read(2);
// the mock realloc hands out untouched mmap memory.
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <unistd.h>

static int calls;
static size_t requests[64];
static ssize_t mock_read(int descriptor, void *data, size_t size) {
    requests[calls++ % 64] = size;
    return size > INT_MAX ? read(descriptor, data, size) : (ssize_t)size;
}
static void *mock_realloc(void *old, size_t size) {
    (void)old;
    void *block = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
    return block == MAP_FAILED ? NULL : block;
}
static void mock_free(void *block) { (void)block; }
#define read mock_read
#define realloc mock_realloc
#define free mock_free
#include "../../../src/runtime/os.c"

void *tsuzuri_alloc(int64_t size) { return malloc((size_t)size); }
void tsuzuri_free(void *block) { (void)block; }

int main(void) {
    struct tz_os_buffer output;
    int64_t status = tsuzuri_os_read(&output, 0, (const unsigned char *)"/dev/zero", 9);
    printf("calls %d; last four requests:", calls);
    for (int back = 4; back > 0; back--) printf(" %zu", requests[(calls - back) % 64]);
    printf("\nstatus kind %lld code %lld\n", (long long)(status >> 32), (long long)(status & 0xffffffff));
    return 0;
}
```

```sh
cd $S && clang -O1 -w -o mock mock.c && ./mock   # /dev/zero の st_size は 0
```

```text
calls 21; last four requests: 268435456 536870912 1073741824 2147483648
status kind 4 code 22
```

- 容量は 4,096 B から倍々に伸びる。2^31 B を読んだ後の要求が 2^31 B になり、EINVAL で失敗する。パイプ・FIFO でも、入力が 2^31 B 以上なら同じ要求に達する。

### 影響を受けない経路

- Linux: `read(2)`・`write(2)` は 1 回に最大 0x7ffff000 B（2,147,479,552 B）だけ転送し、短い数を返す（Linux の man 2 read・write の NOTES）。3 つのループは短い数を受けて続ける（`os.c:257`・`:446`・`:731`）ので正しい。Linux での実行は確かめていない【未計測】。
- Windows: 1 回の `ReadFile`・`WriteFile` を 1 GiB までにしている（`os-windows.h:321`・`:637`）。ハンドルの読み込みは 2^30 B まで（`:937-941`・`:991-993`）。
- WASI: 読み込みの要求は 2^30 B 以下（`os-wasi.c:298`・`:303`・`:314`）、書き込みは `INT32_MAX` 以下（`:577`）。
- POSIX のほかの経路は、どれも上限がある。
  - ハンドルの `File.read`: 2^30 B まで（`os.c:743`）。
  - `File.read_into`: 2^30 B まで（`os.c:801`）。
  - `Process.run` の出力の回収: 残りの予算（2^30 + 1 B）まで（`os.c:1132`）。
  - `Process.run` の標準入力への書き込み: 65,536 B まで（`os.c:1122`）。
- `src/runtime/io.c` の出力（`IO.puts` など）は `fwrite`（`io.c:203-207`）を使い、C ライブラリが中で分ける。C のプローブで、`/dev/null` への 2^31 B と 2^31 + 1 B の `fwrite` が全量を返し、`ferror` は 0 だった【実測】。
- `src/runtime/net.c` は送受信を `TZ_NET_MAX_SEND`・`TZ_NET_MAX_RECV`（1 GiB。`:266-267`）で切る。`:1475-1476` のコメントは、この macOS の EINVAL を名指ししている。

### 文書との食い違い

- 言語仕様の章の原稿 `docs/language/02-io-trap-debug-test.md:82`（生成物 `docs/language.md:1802`）: 「ファイル全体の読み込みや `Dir.ls` においてファイル件数やデータサイズに対する人為的な上限は設けられておらず」。E08 の設計（`_features/_completed/E08-os-api.md:208-211`）も「ファイル全体の読み込みと `Dir.list` に件数・大きさの上限はなく」と書く。
- Tsuzuri-Reference の docs/stdlib/sys/file.md:158 は `File.write` を「全バイトを書き切るまでシステムコールを繰り返します」と書く。:173 は `File.write_slice` を「全バイトを…書き切ります（部分書き込み時はループで継続…）」と書く。E27 の設計（`_features/_completed/E27-file-buffer-io-and-standard-streams.md:48`）も同じである。
- 2 GiB の上限を書いた文書はない。

### テストと CI の現状

- `tests/os.mjs`・`tests/os_runtime.c`・`tests/os_api.rs` に、2 GiB を超える読み書きの case はない。大きな case は、2^30 + 1 B を拒む検査（`tests/os.mjs:972` の `Random.bytes`、`:1454` の `File.read`、`:1835` の `Process.run` の出力の回収）だけである。
- `tests/os_runtime.c` は、`read`・`write`（Windows は `ReadFile`・`WriteFile`）を差し替えて `os.c` を取り込む（`:66-90`）。ビルドと実行は `tests/os_api.rs:398-446` の `a_close_during_a_read_or_write_does_not_reach_another_file` が、ホストの clang で行う（引数は `-Wall -Wextra -O1 -g`。`:418`。警告はエラーにしない）。`tests/os_api.rs` は `suite_stdlib` のテストバイナリのモジュールである（`tests/suite_stdlib.rs:45-46`。`os_api` という名前のテストターゲットはない）。
- このテストを走らせる CI の job:
  - `ci.yml` の `rust (N/8)`（linux-x64、`ci.yml:134`）。
  - `targets.yml` の darwin-arm64 の `tests-1`（`targets.yml:744-751`。`main` へのマージの後と、`ci:targets`・`ci:full` のラベルを付けた PR で走る）。ほかに linux-x64 の `tests-1`・`tests-2`、linux-arm64 の `tests-1`（`cargo test`）。
  - `windows.yml`（`:459`）。
- `tests/os.mjs` を走らせる CI の job:
  - `ci.yml` の `suites (2/4)`（linux-x64、`:253-255`）。
  - `targets.yml` の linux-arm64 の `suites`（`:458-463`）。
  - `windows.yml:214` と、`vscode.yml` の Windows の 2 job。
  - macOS ではどの job も走らせない。macOS のランナーの時間を増やさないためである（`targets.yml:457` のコメント。G65・G96）。

## 原因

- macOS（XNU）の `read(2)`・`write(2)` は、`nbyte` が `INT_MAX` を超えると `EINVAL` を返し、一部の転送もしない（「現状」の 3）。
- POSIX のランタイムの 3 つのループは、残り全部を 1 回で要求する。
  1. `tz_os_read_file`（`src/runtime/os.c:210-263`）
     - 容量は `st_size + 1`（`:223-225`）で、要求は `read(descriptor, buffer + length, capacity - length)`（`:248`）である。
     - 通常のファイルは、`st_size >= INT_MAX` のとき最初の要求が `INT_MAX` を超える。
     - 大きさのわからない入力は、容量が 4,096 B から倍々に伸びる（`:233-247`）。2^31 B を読んだ後の要求（2^32 − 2^31 = 2^31 B）で超える。
  2. `tz_os_write_file`（`os.c:434-451`）
     - 要求は `write(descriptor, data + offset, (size_t)(length - offset))`（`:439`）である。
     - op 0（`O_TRUNC`。`:461`。`File.write_all`・`File.writes`）と op 1（`O_APPEND`。`:464`。`File.append`）が使う。
     - `O_TRUNC` は `open` の時点で効くので、op 0 は既存の内容を消してから失敗する。
  3. `tz_os_write_fd_all`（`os.c:692-735`）
     - 要求は `write(descriptor, data + offset, (size_t)(data_length - offset))`（`:707`）である。
     - ハンドルの op 1（`:768`。`File.write`。`File.stdout`・`File.stderr` を含む）と `File.write_slice`（`:861`）が使う。
- `EINVAL` は `tz_os_error`（`os.c:185-188`）で `InvalidInput`（kind 4）になる。

## 進め方

1. **準備（変更なし）。** 変更前の dev binary で、比較用の IR を保存する。「現状」の「再現」の 2 つの Main.tz を `target/scratch/GA23/read`・`target/scratch/GA23/write` に置く。
   - 確認:

   ```sh
   node scripts/slot.mjs -- cargo build --locked
   mkdir -p target/scratch/GA23/ir
   target/debug/tsuzuri build target/scratch/GA23/read --emit llvm -o target/scratch/GA23/ir/read-before.ll
   target/debug/tsuzuri build target/scratch/GA23/write --emit llvm -o target/scratch/GA23/ir/write-before.ll
   ```

2. **ハーネスの段を先に足す（`tests/os_runtime.c`）。** `os.c` を直す前に、POSIX（macOS・Linux）で失敗する段を作る（Windows には段を置かない）。
   - POSIX の差し替え（`:78-87`）に、上限の模擬を足す。上限は段が設定している間だけ有効にする。上限を超える要求は、macOS と同じく何も転送せずに `-1` と `EINVAL` を返す。最大の要求も記録する。

   ```c
   // GA23: while a stage sets the limit, a request above it fails with EINVAL and moves nothing, as macOS
   // refuses one above INT_MAX; the largest request is kept for the check.
   static size_t tz_test_io_limit;
   static size_t tz_test_io_largest;

   static int tz_test_refuses(size_t size) {
       if (tz_test_io_limit == 0) return 0;
       if (size > tz_test_io_largest) tz_test_io_largest = size;
       if (size <= tz_test_io_limit) return 0;
       errno = EINVAL;
       return 1;
   }
   // tz_test_read・tz_test_write は、tz_test_fire() の後で `if (tz_test_refuses(size)) return -1;` を呼ぶ。
   ```

   - `#include "../src/runtime/os.c"`（`:90`）の前に、`#define TZ_OS_IO_CHUNK ((size_t)7)` を置く（全ホスト共通の位置。Windows では使われない）。
   - 補助の関数（`expect_bytes` と、FIFO に書くスレッドの本体）は、`main` の前に別の `#if !defined(_WIN32)` で囲んで置く（C に入れ子の関数はない。Windows の `-Wall -Wextra` で未使用の警告を出さないため）。
   - 新しい段 `chunks` は、`main` の中の `spawn` の段の後、`descriptors` の段（`:594`）の前に置く。そこは既に `#if !defined(_WIN32)`（`:521-597`）の中である。段の内容は次のとおり。
     - 1,000 B のパターン（`(index * 7 + 3) & 255`）を `fopen`・`fwrite` で `chunks.bin` に書く。`put_file` で 1,500 B（`'k'` の繰り返し）の `kept.bin` を作る（書く 1,000 B より長くして、切り詰めも見えるようにする）。そのあと `tz_test_io_limit = TZ_OS_IO_CHUNK; tz_test_io_largest = 0;` にする。
     - 通常のファイルの全体の読み込み: `tsuzuri_os_read(&output, 0, chunks.bin)` が 0 を返し、長さ 1,000 で内容が一致する。最初の要求 `st_size + 1` が上限を超える経路である。
     - 全体の書き込み: `tsuzuri_os_write(0, kept.bin, パターン, 1000)` の後、`kept.bin` がパターンの 1,000 B だけになる（切り詰めと書き込み。切り詰めがなければ `'k'` の 500 B が残る）。`tsuzuri_os_write(1, …)` の後は 2,000 B になる（追記）。
     - ハンドル: `open_file(1, "handle.bin")` に `tsuzuri_os_handle(&output, 1, handle, 0, パターン, 1000)` と `tsuzuri_os_write_slice(handle, パターン, 1000)` を行って閉じる。続けて `open_file(2, "handle.bin")`（Append）に `write_slice` を 1 回行って閉じる。ファイルはパターンの 3 回分（3,000 B）になる。
     - 大きさのわからない入力: `mkfifo` した `chunks-fifo` に、別のスレッドが 10,000 B を書く。メインスレッドは `tsuzuri_os_read(&output, 0, chunks-fifo)` で全体を読み、内容の一致を確かめてから、`join_thread` で書くスレッドを待つ。4,096 B の初期容量からの伸長も通る。書くスレッドは `fopen`・`fwrite`・`fclose` を使う。FIFO のパスと 10,000 B のデータは、段の前に静的な配列へ用意し、スレッドはそれを読む（「落とし穴」）。
     - 終わりに `CHECK(tz_test_io_largest == TZ_OS_IO_CHUNK)` を確かめる。上限ちょうどの要求が出ていることを見る。最後に `tz_test_io_limit = 0` に戻し、表が空であること（`tz_os_files == NULL` ほか）を確かめる。
     - ファイルの中身は、`fopen`・`fread` で読む補助の関数（`expect_bytes`）で確かめる。既存の `expect_file` は 63 B までしか読まない。
   - 確認（変更前の `os.c` では失敗すること）:

   ```sh
   node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib -E 'test(a_close_during_a_read_or_write_does_not_reach_another_file)'
   # 期待: os_runtime: stage chunks: line N: … is 17179869206 (kind 4, code 22), not 0
   ```

3. **任意実行の大きなファイルの段（`tests/os.mjs`）。** POSIX の部分（`runWindowsSuite` ではない側）の、FIFO の case（`:2561-2595`）の後、段 16（`:2597`）の前に足す。
   - 実行の条件: `process.env.TSUZURI_OS_LARGE_FILE === "1"` かつ `os.totalmem() >= 8 * 2 ** 30` のときだけ、native の `-O3` で 1 回走らせる（D4）。それ以外は `OS: skip: large files (set TSUZURI_OS_LARGE_FILE=1; needs 8 GiB of memory)` を出す。
   - 疎ファイルの準備: Node で `intmax.bin`（2,147,483,647 B）と `over.bin`（2,147,483,649 B）を `truncateSync` で作る。目印のバイトを `writeSync` で置く。
     - `intmax.bin`: 位置 0 に 1、2^30 − 1 に 2、2^30 に 3、末尾に 4。
     - `over.bin`: 位置 0 に 1、2^30 − 1 に 2、2^30 に 3、末尾（2^31）に 5。
   - プログラムの内容（`program` が足す共通の prelude（`tests/os.mjs:28-80`）の名前、`unit_text`・`length_text`・`say` などとは重ねない）:
     - 2 つのファイルを `File.read_all` で読み、長さと目印を出す。結果は、`own` で受け取る関数の中で使い切って解放する（ピーク RSS を抑える）。
     - `Array.zero_create 2147483649` の先頭を 7、末尾を 9 にする。これを `File.open "/dev/null" File.Write` のハンドルへ `File.write_slice` で書いた後、`File.write_all "out.bin"` で書く。
     - `Array.zero_create 2147483648` を同じハンドルへ `File.write` で書く。
   - 実行: 共通の `run` は時間の上限を受け取らず、`execute` の既定は 180 秒（`tests/os.mjs:20`）である。約 4.3 GB の読み込みと 2 GiB の書き込みは、高負荷の機械ではそれを超えうるので、この段のプログラムだけ `execute(executable, [], { cwd, timeout: 600_000 })` で実行する。
   - 期待する出力: `ok:2147483647:1,2,3,4`、`ok:2147483649:1,2,3,5`、`ok` が 3 行。Node は `out.bin` の大きさ（2,147,483,649）と先頭・末尾のバイト（7・9）を確かめてから削除する。
   - `File.writes`・`File.append` の 2^31 B は、この段に入れない。2 GiB の文字列を作るとメモリが数倍になるためである。同じ `tz_os_write_file` の op 0・op 1 を、手順 2 の段が確かめる。
   - 確認（macOS。変更前の dev binary では `invalid input (os error 22)` で失敗すること）:

   ```sh
   node scripts/slot.mjs -- node tests/os.mjs target/debug/tsuzuri                           # skip の行が出る
   TSUZURI_OS_LARGE_FILE=1 node scripts/slot.mjs -- node tests/os.mjs target/debug/tsuzuri   # 大きなファイルの段が失敗する
   ```

4. **`src/runtime/os.c` を直す。**
   - POSIX 部の `os.c:168` の `#endif`（`TZ_OS_ENVIRON` の定義）の後、`tz_os_error`（`:170`）の前に、次の定数を置く（D1・D2）。

   ```c
   /* GA23: the most bytes that one read(2) or write(2) of a whole-file read, a whole-file write or a handle
    * write asks for. macOS fails a request above INT_MAX with EINVAL and moves nothing; Linux moves at most
    * 0x7ffff000 bytes at once. 1 GiB is what os-windows.h and net.c use. tests/os_runtime.c makes it smaller. */
   #ifndef TZ_OS_IO_CHUNK
   #define TZ_OS_IO_CHUNK ((size_t)1 << 30)
   #endif
   _Static_assert(TZ_OS_IO_CHUNK > 0 && TZ_OS_IO_CHUNK <= (size_t)0x7fffffff, "one request fits every host");
   ```

   - 3 か所の要求を次の形にする。EOF の判定、伸長、`EINTR` の再試行、`tz_os_write_fd_all` の `EPIPE`・`SIGPIPE` の扱い（`:695-703`・`:711-723`・`:733`）と `EIO`（`:727-730`）は変えない。
     - `:248`: `size_t request = capacity - length; if (request > TZ_OS_IO_CHUNK) request = TZ_OS_IO_CHUNK;` とし、`read(descriptor, buffer + length, request)` にする。
     - `:439`: `size_t request = (size_t)(length - offset);` に同じ上限を付けて、`write(descriptor, data + offset, request)` にする。
     - `:707`: `size_t request = (size_t)(data_length - offset);` に同じ上限を付けて、`write(descriptor, data + offset, request)` にする。
   - `os-windows.h` は変えない（D3）。
   - 確認:

   ```sh
   sh scripts/check-runtime-includes.sh
   node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib -E 'test(a_close_during_a_read_or_write_does_not_reach_another_file)'
   node scripts/slot.mjs -- cargo build --locked
   TSUZURI_OS_LARGE_FILE=1 node scripts/slot.mjs -- node tests/os.mjs target/debug/tsuzuri   # macOS。段の出力を PR の説明に書く
   rg -n '\b(read|write)\([a-z_]' src/runtime/os.c   # 呼び出しは 7 か所（コメントの read(2) は数えない）。どれも上限のある大きさを渡す
   ```

   - 「再現」の 2 つのプログラムを `target/debug/tsuzuri` の `-O3` でビルドし直し、すべての行が `ok` になることも確かめる。
     - `File.reads big.bin` は、文字列への変換を含めて入力の数倍のメモリを使う【推定】。
     - 書き込みの再現は約 6 GiB のディスクを使う。実行後に作業ディレクトリを消す。
5. **文書を直す（D4・D5）。**
   - `docs/language/02-io-trap-debug-test.md:82` の段落の末尾（「…最大 $2^{30}$ バイトまでに制限されています。」の後）に、次の 2 文を足す。行は増やさない。「ネイティブのランタイムは、ファイル全体の読み書きとハンドルへの書き込みを、1 回の `read`・`write`（Windows は `ReadFile`・`WriteFile`）あたり最大 1 GiB（$2^{30}$ バイト）に分けて繰り返します（macOS の `read(2)`・`write(2)` は `INT_MAX` を超える要求を拒むため）。そのため 1 GiB を超える書き込みは複数回のシステムコールになり、同じファイルへ同時に追記するほかの書き込みや、同じハンドルへほかの tzroutine が同時に行う書き込みが、間に入ることがあります。」
   - `docs/language.md` は直接編集しない。バッチトレインでは、統合したブランチで `node scripts/gen-docs.mjs` を 1 回実行する（PW00 の設計）。
   - `README.md:1293` の `node tests/os.mjs target/release/tsuzuri` の行の末尾に、ほかの行と同じく 3 つの空白を挟んで `# 2 GiB を超えるファイルの読み書きの段（macOS・Linux。GA23）は TSUZURI_OS_LARGE_FILE=1 とメモリ 8 GiB 以上で動き、ディスクを約 2 GiB 使う` を足す（D4。`:1298` の `TSUZURI_NET_WASM_HIGH` と同じ形）。行は増やさない。
   - Tsuzuri-Reference の docs/stdlib/sys/file.md の「ファイル全体の一括読み書きと削除」の箇条書きに、`File.append` の項（GA22 の前の名前は `File.append_text`）の後で同じ趣旨の 1 項を足す。
     - この変更は、GA22 の Reference の PR をマージした後に、その上に重ねる別の PR にする（GA22 の D2）。
     - 名前は GA22 の後の名前（`File.append` など）で書く。Wave 0 のトレインの PR 本文にその PR を書く。
   - 確認:

   ```sh
   node scripts/gen-docs.mjs && node scripts/gen-docs.mjs --check   # 統合したブランチで
   node scripts/check-cli-docs.mjs
   # Tsuzuri-Reference で（GA22 の Reference の PR のマージの後）
   TSUZURI_BIN=<Tsuzuri>/target/debug/tsuzuri TSUZURI_REPO=<Tsuzuri> node scripts/check-docs.mjs docs/stdlib/sys/file.md
   ```

6. **生成 IR、T2、PR の前の確認。**
   - `src/runtime/` を変えるので、独立したレビュアーのレビューを 1 回受ける。Wave 0 の PR に `ci:full` を付ける。
   - 確認:

   ```sh
   target/debug/tsuzuri build target/scratch/GA23/read --emit llvm -o target/scratch/GA23/ir/read-after.ll
   target/debug/tsuzuri build target/scratch/GA23/write --emit llvm -o target/scratch/GA23/ir/write-after.ll
   cmp target/scratch/GA23/ir/read-before.ll target/scratch/GA23/ir/read-after.ll
   cmp target/scratch/GA23/ir/write-before.ll target/scratch/GA23/ir/write-after.ll
   node scripts/slot.mjs -- cargo clippy --workspace --all-targets -- -D warnings
   node scripts/slot.mjs -- cargo nextest run --locked --workspace
   node scripts/slot.mjs -- node tests/os.mjs target/debug/tsuzuri    # native と WASI の -O0・-O3、段 16 の確保追跡と ASan・UBSan
   node scripts/check-pr-ready.mjs
   rm -rf /absolute/path/to/Tsuzuri/target/scratch/GA23   # 作業の後に、絶対パスで消す
   ```

## 受け入れ条件

- [x] macOS で `TSUZURI_OS_LARGE_FILE=1 node tests/os.mjs target/debug/tsuzuri` の大きなファイルの段が通る。
  - `intmax.bin`（2,147,483,647 B）と `over.bin`（2,147,483,649 B）の `File.read_all` の長さと目印が一致する。
  - 2,147,483,649 B の `File.write_all` が成功し、`out.bin` の大きさと先頭・末尾のバイトが一致する。
  - `/dev/null` への 2^31 B 以上の `File.write`・`File.write_slice` が `Ok` になる。
  - 変更前の dev binary では `invalid input (os error 22)` で失敗することも確かめ、変更前後の出力を PR の説明に書いている。
- [x] macOS で、「再現」の 2 つのプログラムを変更後のコンパイラ（`-O3`）で実行すると、すべての行が `ok` になる。`File.read_all keep.txt afterwards` は長さ 2,147,483,648 になる。
- [x] `tests/os_runtime.c` の段 `chunks` は、変更前の `os.c` では `InvalidInput`（code 22）で失敗し、変更後は通る。
  - 段は、7 B を超える要求を EINVAL にする模擬の下で、次を行う。通常のファイルと FIFO の全体の読み込み。op 0（切り詰め）と op 1（追記）の書き込み。Write と Append のハンドルへの op 1 と `write_slice`。
  - どれも内容が一致し、op 0 の後の `kept.bin` に元の `'k'` が残らず、最大の要求が `TZ_OS_IO_CHUNK` に等しい。
  - CI では `ci.yml` の `rust` の 8 スライスのどれかと、`targets.yml` の darwin-arm64・linux-x64・linux-arm64 で通る。`windows.yml` では段がなく、既存の段が通る。
- [x] `src/runtime/os.c` の `read`・`write` の呼び出し（7 か所）が、どれも次のどれか以下の大きさだけを要求する: `TZ_OS_IO_CHUNK`、`TZ_OS_MAX_RANDOM`、65,536、`TZ_OS_MAX_CAPTURE` + 1。
- [x] `TZ_OS_IO_CHUNK` は `src/runtime/os.c` の POSIX 部に 1 つだけある（`#ifndef`、既定 `(size_t)1 << 30`、`_Static_assert` 付き）。`os.c` に、初期値が 0 でない可変な静的変数を足していない。
- [x] `tests/os.mjs` が native と WASI の `-O0`・`-O3` で通る（段 16 の確保追跡 `live == 0` と ASan・UBSan を含む）。CI では `ci.yml` の `suites (2/4)`、`targets.yml` の linux-arm64 の `suites`、`windows.yml` で通る。
- [x] 生成 IR が変わらない（手順 6 の `cmp` が一致する）。
- [x] `docs/language/02-io-trap-debug-test.md` に 2 文を足し、統合したブランチで `node scripts/gen-docs.mjs --check` が通る（`docs/language.md` の再合成と `gen-docs.mjs --check` は Wave 0 統合フェーズで一括実行）。`README.md:1293` に変数とメモリの条件を注記している。
- [ ] Tsuzuri-Reference の docs/stdlib/sys/file.md に同じ趣旨を書いた PR を、GA22 の Reference の PR の後に重ねて作り、`check-docs.mjs` が通ってマージしている。Wave 0 のトレインの PR 本文にその PR を書いている。（Wave 0 統合フェーズで GA22 Reference PR マージ後にスタックして作成）
- [x] `sh scripts/check-runtime-includes.sh`、T2、`node scripts/check-pr-ready.mjs` が通る。Wave 0 の PR に `ci:full` を付け、全ホストの CI（`targets.yml` の darwin-arm64 の `tests-1` を含む）が通る（T2・`check-pr-ready.mjs`・`ci:full` は Wave 0 統合フェーズで実行）。
- [x] PM23 の D5・設計・テスト計画・対象外が、このチケットの `TZ_OS_IO_CHUNK` と任意実行の段を指している（起票と同時に改めた内容が、着手時にも残っていることを確かめる。食い違っていれば、このチケットのコミットで PM23 を直す）。

## 対象外

- PM23 の単一バッファ化と、確保の失敗をトラップにする変更（PM23 の D4）。PM27 の文字列への引き継ぎ。
- `File.read`・`File.read_into` の 1 回 2^30 B の上限。文書化された仕様である。
- Windows（`src/runtime/os-windows.h`）と WASI（`src/runtime/os-wasi.c`）。どちらも既に上限がある。
- `src/runtime/io.c`（`fwrite` が分ける）、`src/runtime/net.c`（1 GiB で切る）、`src/runtime/oslog-darwin.c`（`INT32_MAX` で切る）。
- `write_all`・`writes` の非原子性（切り詰めてから書く。`docs/language/02-io-trap-debug-test.md:110` のとおり）。原子的な置き換え（一時ファイルと rename）は別の機能である。
- 1 GiB を超える書き込みを、ほかの書き込みと交互にならないようにすること。文書に書くだけにする（「落とし穴」・D5）。
- `tz_os_write_file` で `write` が 0 を返したときの扱い（D7）。
- 2 GiB を超える読み書きの速度。測っていないので、性能は主張しない【未計測】。

## 落とし穴

- **模擬の上限は段の間だけ有効にする。** 既存の段、`--spawn-child` の子プロセス、`pipe` の段の `write(far_end, "p", 1)` も、ハーネスの `tz_test_read`・`tz_test_write` を通る。上限は `chunks` の段の始めに設定し、終わりに 0 に戻す。
- **FIFO に書くスレッドは stdio を使う。** ハーネスでは `write` が差し替えられているので、上限が有効な間に `write` で 7 B を超えて書くと、書く側が EINVAL になる。`fopen`・`fwrite`・`fclose` は差し替えの対象外である。
  - `start_thread` は本体に NULL を渡し（`tests/os_runtime.c:187-194`）、`path_of` は静的な 4 つのバッファを回して使う（`:126-136`）。FIFO のパスとデータは段の前に静的な配列へ写し、スレッドはそれを読む。スレッドから `path_of` を呼ばない。
  - 全体を読んだ後に `join_thread` で書くスレッドを待つ。`descriptors` の段（`:594-596`）は、最も小さい空きの記述子番号が始め（`:413-414`）と同じであること、つまり開いたままの記述子がないことを確かめる。
  - 読む側が先に失敗すると、書くスレッドが `SIGPIPE` で落ち、失敗の行が出ない。段の間は `sigaction` で `SIGPIPE` を無視し、段の終わりに元の設定に戻す。
- **ハーネスの `TZ_OS_IO_CHUNK` は 7 になる。** 7 B を超える書き込みは、既存の段でも後から足す段でも、複数回の `write` になる。
  - `tz_test_in_use` は最初の 1 回の `read`・`write` の直前でだけ動くので、6 B 以下を書く既存の段は変わらない。
  - 後から段を足す PM23・PM22 も、これを前提にする。
- **`TZ_OS_IO_CHUNK` を 0 にしない。** 0 では、読み込みが EOF と区別できず、`tz_os_write_file` は進まない。`_Static_assert` で止める。
- **可変な静的変数を `os.c` に足さない。** PM22 は、単一スレッドの実行ファイルの `__data` を空にする（初期値が 0 でない可変な静的変数が 1 つでもあると、`__MergedGlobals` ごと残る）。上限はマクロにする。
- **1 GiB を超える書き込みは分割される（`O_APPEND` と共有のハンドル）。**
  - 通常のファイルへの 1 回の `write(2)` は、ほかの `write(2)` に対して不可分である（POSIX の XSH 2.9.7）。`O_APPEND` では、末尾の位置の決定と書き込みも不可分である。複数回に分けると、次の書き込みが間に入りうる。
    - 同じファイルへ同時に追記する、ほかのプロセス・スレッドの書き込み（`File.append` と、`File.Append` で開いたハンドル）。
    - 同じハンドルへ、ほかの tzroutine が同時に行う書き込み。`File.Handle` は Copy の値で tzroutine の間で共有でき（Tsuzuri-Reference の file.md の「使用途中のクローズ」）、ファイルの位置も共有される。
  - 変わるのは、1 GiB を超え 0x7ffff000 B 以下の書き込みである【推定】（各 OS のカーネルの動作は確かめていない）。それを超える書き込みは、変更前も Linux が 0x7ffff000 B ごとに分け、macOS は失敗していた。Windows は既に 1 GiB ごとに分けている（`os-windows.h:633-646`）。
  - 文書に書く（D5）。
- **任意実行の段は資源を使う。**
  - PM23 の前の `File.read_all` は、一時バッファと結果で約 2 倍のメモリを使う。そのためピーク RSS は約 4 GiB になり、`out.bin` は 2 GiB のディスクを使う【推定】。
  - Linux の `/tmp` が tmpfs のときは、書き込みがメモリも使う。`TMPDIR` をディスク上の場所にする。
  - 実行は `execute` の既定の 180 秒を超えうるので、この段だけ 600 秒にする（手順 3）。
  - 共有 CI では環境変数を設定しないので走らない。速度のしきい値は置かない（AGENTS.md）。
- **行番号がずれる。** このチケットは `os.c` に十数行、`tests/os.mjs` の段 16 の前に数十行、`tests/os_runtime.c` に段 `chunks` と補助の関数を足す。PM23・PM22 が起票時（HEAD `81f331fe`）の行番号で引くこれらの箇所は、関数名・段の名前で引き直す。
- **Windows と WASM。**
  - Windows の target では、`os.c` の `#include "os-windows.h"` を中身で置き換えて連結する（`src/driver.rs:2463-2480`）。POSIX 部の定数と `_Static_assert` は、Windows ではコンパイルされない。
  - WASM は `os.c` を使わない（`--wasm-host wasi` は `os-wasi.c`。`src/driver.rs:6242-6246`）。WASM の出力は変わらない。
- **事前ビルドのランタイム。** ランタイムのキャッシュのキーはソースの内容を含む（`src/driver.rs:9101`）。VSIX の事前ビルドのオブジェクトもソースの文字列で照合する（`:9088`）。`os.c` を変えると作り直しになり、古いオブジェクトは使われない。
- **Reference の検査。** 起票時の検証では、Tsuzuri-Reference の docs/stdlib/sys/file.md は KS03 の改名前の名前（`File.read_text` など）を使い、`check-docs.mjs` が E1040 で止まった。GA22 の Reference の PR がこれを直す。このチケットの Reference の PR は、その PR のマージの後に作る（GA22 の D2）。

## 決定事項（起票時、委任で決定。どれも既定案）

- **D1（1 回の要求の上限は 1 GiB）**: `TZ_OS_IO_CHUNK` の既定は `(size_t)1 << 30` とする。
  - 理由: `INT_MAX` より小さいので、macOS の EINVAL を避けられる。Windows（`os-windows.h:321`・`:637`）、`net.c` の `TZ_NET_MAX_SEND`・`TZ_NET_MAX_RECV`、`File.read` の上限 `TZ_OS_MAX_RANDOM` と同じ値で、ネイティブのホストの分割の境界が揃う。1 GiB は、`INT_MAX` 未満で最大の 2 のべき乗である。
  - 代案 A（Linux の転送の上限と同じ 0x7ffff000）: Linux の動作は 1 B も変わらない。ただし Windows と境界が揃わず、文書に 2 つの値を書くことになるので採らない。
  - 代案 B（`INT_MAX`）: macOS の上限ちょうどで、Linux では 0x7ffff000 で切られ、Windows・`net.c` とも境界が揃わないので採らない。
  - Linux の 1 GiB を超える転送では、システムコールの回数が最大で約 2 倍になる。転送の量に比べて無視できる【推定】。
- **D2（定数の置き場所と名前）**: `src/runtime/os.c` の POSIX 部（`os.c:168` の `#endif` の後、`tz_os_error` の前）に、`#ifndef TZ_OS_IO_CHUNK` で 1 つだけ置き、3 つのループが使う。`_Static_assert` で 1 以上 `0x7fffffff` 以下を確かめる。
  - 理由: テストは取り込む前に定義して上書きできる。値の誤り（0 では読み込みが EOF と区別できず、書き込みが進まない）は、コンパイル時に止まる。マクロにするのは、PM22 の `__data` の条件も守るためである。
  - PM23 は独自の定数（初版の `TZ_OS_READ_CHUNK`）を足さず、これを使う。PM23 の D5・設計・テスト計画・対象外は、このチケットの起票と同時に、この定数と任意実行の段を使う形に改める。
- **D3（Windows は変えない）**: `os-windows.h` は既に 1 GiB ごとに分けているので、変えない。
  - 定数を共通部（`os.c:149` の `#if defined(_WIN32)` より前）へ移して `os-windows.h` でも使う案は採らない。値は同じで動作は変わらず、Windows の確認（`tests/windows.rs` のクロスリンクと `windows.yml`）が増えるだけだからである。
  - 将来まとめるときは、値を変えずに定数を共通部へ移す。
- **D4（テストの形）**: macOS の EINVAL の再現は、macOS・Linux の両方で動くハーネスの段を主にする（小さい `TZ_OS_IO_CHUNK` と、上限を超える要求を EINVAL にする模擬）。実際の 2 GiB を超えるファイルは `tests/os.mjs` の任意実行の段にする。`TSUZURI_OS_LARGE_FILE=1` で、メモリが 8 GiB 以上のときだけ、macOS・Linux で走る（opt-in）。
  - 理由: 実際の大きさの検査は約 4 GiB の RSS と 2 GiB のディスクを使い、共有 CI に向かない。`ci.yml` の `suites (2/4)` の ubuntu-24.04 のランナーはメモリが 8 GiB 以上ありうるので、opt-out では共有 CI で走りうる。macOS の CI（`targets.yml` の darwin-arm64 の `tests-1`）では、ハーネスの段が macOS の C ライブラリと組み合わせて走る。
  - PM23 の初版の 2 GiB＋1 B の検査（`TSUZURI_OS_LARGE_FILE` が `0` でないときに走る opt-out）は、この段に統合して opt-in にそろえる。
  - 変数は `README.md:1293` の検証コマンドの行に注記する（`:1294` の `TSUZURI_MACOS_BUNDLE_NO_OPEN`、`:1296` の `TSUZURI_TSAN`、`:1298` の `TSUZURI_NET_WASM_HIGH` と同じ形）。省くときに出す行だけでは、変数を知る人がいないので、任意実行の段はほとんど走らないためである。GA24 も `README.md` を直すので同じレーンになるが、行は重ならない。
- **D5（文書）**: `docs/language/02-io-trap-debug-test.md:82` に 2 文を足す。内容は、1 回の要求を 1 GiB までに分けることと、1 GiB を超える書き込みの間に、同じファイルへの追記や同じハンドルへのほかの tzroutine の書き込みが入りうることである。Tsuzuri-Reference の docs/stdlib/sys/file.md にも同じ趣旨を書く。
  - 「人為的な上限は設けられておらず」「全バイトを書き切るまで繰り返す」は、直した後の動作と合うので変えない。
  - `docs/architecture/` は変えない。要求の大きさを書いた箇所はない。`docs/architecture/02-build-cache-and-platform.md:443` はハーネスが確かめることを挙げるが、網羅ではない（G98 の `spawn` の段も書いていない）。変えると、同じ章を直す GA21 と同じレーンになる。
- **D6（優先度と Wave）**: P1 にし、Wave 0 に置く。
  - 理由: 主要ホストで正しい入力が毎回失敗し、`write_all`・`writes` は内容を失う。計測の基準を要しないので Wave 0 に入れ、同じ `os.c` を変える Wave 1 の PM23・PM22 より先に入れる。
  - PM23 に含めない理由: PM23 は PW00 と専用の計測機の基準を待つ。さらに停止条件 S1（ピーク RSS が減らなければ変更を入れない）で見送られることがあり、そのとき修正も入らなくなる。
- **D7（`write` が 0 を返す場合）**: このチケットでは `tz_os_write_file` の 0 の扱いを変えない。
  - 通常のファイルは、要求が 1 B 以上なら 0 を返さない。
  - `tz_os_write_fd_all` と同じ `EIO` の扱い（`os.c:727-730`）にそろえるなら、別のチケットにする。

## 実装と検証（2026-12-15）

### 変更点
- `src/runtime/os.c`: POSIX 部（`TZ_OS_ENVIRON` の直後、`tz_os_error` の前）に `#ifndef TZ_OS_IO_CHUNK`（既定 `(size_t)1 << 30`、`_Static_assert` 付き）を定義し、`tz_os_read_file`・`tz_os_write_file`・`tz_os_write_fd_all` の 3 ループで 1 回の `read(2)`/`write(2)` リクエストサイズを `TZ_OS_IO_CHUNK` で上限制限した（可変静的変数の追加なし、`os-windows.h` 変更なし）。
- `tests/os_runtime.c`: `TZ_OS_IO_CHUNK` を 7 に定義し、POSIX 差し替え（`tz_test_read`/`tz_test_write`）に `tz_test_io_limit`/`tz_test_io_largest` による EINVAL 模擬を追加。`chunks` ステージ（通常ファイル読込、op 0 切詰・op 1 追記、Write/Append ハンドルへの `write`/`write_slice`、10,000 B の FIFO 読込、最大リクエスト == `TZ_OS_IO_CHUNK`、`SIGPIPE` 退避復帰、テーブル空検証）を追加。
- `tests/os.mjs`: `TSUZURI_OS_LARGE_FILE=1` かつメモリ 8 GiB 以上で動くオプトインの大容量ファイル段（`intmax.bin` 2,147,483,647 B・`over.bin` 2,147,483,649 B の `File.read_all`、2,147,483,649 B の `File.write_slice`/`File.write_all`、2,147,483,648 B の `File.write`、`out.bin` のサイズと先頭・末尾バイト検証、実行後の一時ファイル削除）を追加。
- `docs/language/02-io-trap-debug-test.md`, `README.md`: 1 GiB チャンク分割と 1 GiB 超過書き込みのシステムコール分割仕様、および `TSUZURI_OS_LARGE_FILE=1` の検証注記を追記（`docs/language.md` 再合成は Wave 0 統合フェーズで実施、`Tsuzuri-Reference` の `docs/stdlib/sys/file.md` は GA22 Reference PR マージ後にスタックして更新）。
- `_perfs/PM23-single-buffer-whole-file-read.md`: D5・設計・テスト計画・対象外が既に `TZ_OS_IO_CHUNK` と `TSUZURI_OS_LARGE_FILE=1` を参照していることを確認（変更不要）。

### 検証結果
- 修正前確認:
  - `cargo nextest run --locked --test suite_stdlib -E 'test(a_close_during_a_read_or_write_does_not_reach_another_file)'`: `stage chunks` が `17179869206 (kind 4, code 22)` で失敗。
  - `TSUZURI_OS_LARGE_FILE=1 node tests/os.mjs target/debug/tsuzuri`: 5 行すべて `invalid input (os error 22)` で失敗。
- 修正後確認:
  - `sh scripts/check-runtime-includes.sh`: `runtime includes are tracked: 72 files`
  - `rg -n '\b(read|write)\([a-z_]' src/runtime/os.c`: 7 箇所すべて上限付き（`TZ_OS_IO_CHUNK`/`TZ_OS_MAX_RANDOM`/65,536/`TZ_OS_MAX_CAPTURE + 1`）。
  - `cargo nextest run --locked --test suite_stdlib -E 'test(a_close_during_a_read_or_write_does_not_reach_another_file)'`: 1 passed（`chunks` ステージ含む）。
  - IR 不変確認: `read-before.ll` vs `read-after.ll`、`write-before.ll` vs `write-after.ll` ともに `cmp` 0 バイト差分。
  - `node tests/os.mjs target/debug/tsuzuri`: 既定スキップ行出力 + native/wasm32 全段通過。
  - `TSUZURI_OS_LARGE_FILE=1 node tests/os.mjs target/debug/tsuzuri`: `OS: large files (>2 GiB read/write) passed` + 全段通過。
  - 再現プログラム 2 件（`-O3`、`read`・`write`）: 全行 `ok`（`File.read_all big.bin` 2,306,867,200 B、`File.reads big.bin` 2,306,867,200 B、`File.read_all intmax.bin` 2,147,483,647 B、`File.read_all keep.txt afterwards` 2,147,483,648 B、`/dev/null` 2^31 B すべて `ok`）。

