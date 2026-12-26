# GE04: `Time.unix` が 1970 年より前の時計で `Other` エラーを返し、`File.stat` が 1677 年の約 0.85 秒間の更新時刻を `i64` の最小値として返す

| 項目 | 内容 |
| --- | --- |
| ID | GE04 |
| 分類 | 不具合（標準ライブラリの結果の誤り。時刻をナノ秒へ変換するときの範囲検査） |
| 優先度 | P3（該当する時刻がまれで、結果は `Result.Error` か 1 秒未満の誤差にとどまり、メモリは壊れない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW25](../_perfs/PW25-wave25-p3-backend-runtime-os-net-and-platform-ffi.md) |
| 関連 | [E08](_completed/E08-os-api.md)（`Time.unix` と `File.stat` を追加したチケット）, [W11](_completed/W11-windows-os-api.md)（Windows の時計と更新時刻の変換を追加したチケット）, [GC11](GC11-wasi-env-var-nul-and-pre-1970-mtime.md)（WASI の `File.stat` の更新時刻を直す。`tests/os.mjs` の `metadata` と、仕様の `modified_ns` の説明を両方のチケットが変える。どちらを先に直してもよい）, [GC15](GC15-os-interrupted-reaches-the-caller.md)（同じ `tz_os_stat` の `stat`・`lstat` の呼び出しを、`EINTR` で再試行するように変える。変更する行は重ならない）, [GC98](_completed/GC98-process-run-overlap-sigpipe-and-inherited-pipe.md)・[GC87](GC87-file-close-hangs-after-trapped-read.md)（同じ `src/runtime/os.c` の別の関数と `tests/os_runtime.c` を変える） |
| 親 | [PW25](../_perfs/PW25-wave25-p3-backend-runtime-os-net-and-platform-ffi.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（文書に書かれた結果を返すようにする修正。文書に足すのは、失敗を表す値と同じ `-9223372036854775808` ナノ秒が `Other` になるという、いまの動作の記述だけ） |
| 影響 | 欠陥 1: システム時計が 1970 年より前のときに `Time.unix` を呼ぶプログラム（時計を差し替えた環境など）。欠陥 2: macOS・Linux で、更新時刻が 1677-09-21T00:12:43.145224193Z から 00:12:43.999999999Z までのファイルに `File.stat`・`File.lstat` を呼ぶプログラム |
| 主な影響ファイル | `src/runtime/os.c`（`tz_os_stat`、`tsuzuri_os_clock`）, `src/runtime/os-windows.h`（`tz_os_filetime_to_unix_ns`、`tz_os_stat`、`tsuzuri_os_clock`）, `std/Time.tz`（文書コメント）, `docs/language/02-io-trap-debug-test.md`, `tests/os_runtime.c`, `tests/os.mjs` |
| 再現 | 「現状」を参照 |

## 現状

2 つの欠陥は別の行にありますが、どちらも「秒 × 10^9 + ナノ秒」が `i64` に収まるかどうかの判定が誤っています。再現には `target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`）を使い、macOS Arm64（Darwin 27.2.0、APFS）で実行しました。Linux と Windows では実行していません。

### 欠陥 1: `Time.unix` が 1970 年より前の時刻をすべて失敗にする

- `src/runtime/os.c:1337`（`tsuzuri_os_clock`）の `if (now.tv_sec < 0 || now.tv_sec > (INT64_MAX - now.tv_nsec) / INT64_C(1000000000)) return INT64_MIN;` は、`tv_sec` が負なら、結果が `i64` に収まるかどうかに関係なく `INT64_MIN` を返します。
- `std/Time.tz:1-4` の `reading` は、`INT64_MIN` を `Result.Error (Os.Error { kind: Os.Other, code: 0i32 })` に変えます。
- Windows の `src/runtime/os-windows.h:1900` も、`if (ticks < epoch) return INT64_MIN;` で 1970 年より前の `FILETIME` を失敗にします（ソースコードで確認しました。実行はしていません）。
- WASI の `src/runtime/os-wasi.c:657-661` は時刻を符号なし 64 ビットの整数で受け取り、`INT64_MAX` より大きい値を `INT64_MIN` にします。このチケットでは変更しません。

文書に書かれた失敗の条件は、`i64` に収まらないことだけです。

- `docs/language.md` 2226 行目（編集元は `docs/language/02-io-trap-debug-test.md` 170 行目）: 「`Time.unix ()` は 1970-01-01 UTC からの経過ナノ秒を返し、`i64` に収まらない場合は `Other` エラーとなります。」
- `std/Time.tz:22`: 「Nanoseconds since 1970-01-01 UTC. A time that does not fit an `i64` is `Other`.」
- `tsuzuri-docs` の `docs/stdlib/sys/time.md` 18 行目: 「`i64` の表現範囲を超える時刻では `Os.ErrorKind.Other` エラーとなります」

1969-12-31T23:59:59Z は `-1000000000` で、`i64` に収まります。`File.stat` は、この時刻を更新時刻に持つファイルに `-1000000000` を返します。

再現プログラム `Main.tz`:

```text
def main :: unit -> i32 = \() ->
    let! now = Time.unix ()
    do! IO.puts (match now with
        | Result.Ok nanoseconds -> $"Ok {nanoseconds}"
        | Result.Error error -> $"Error kind={Os.message (ref error)} code={error.code}")
    0
```

システム時計を変えずに再現するため、`CLOCK_REALTIME` の読み取りだけを置き換える macOS 用のライブラリ `shim.c` を使います。

```c
#include <stdlib.h>
#include <time.h>

static int shim_clock_gettime(clockid_t which, struct timespec *out) {
    int rc = clock_gettime(which, out);
    const char *sec = getenv("SHIM_SEC"), *nsec = getenv("SHIM_NSEC");
    if (rc == 0 && which == CLOCK_REALTIME && sec != NULL) {
        out->tv_sec = (time_t)strtoll(sec, NULL, 10);
        out->tv_nsec = nsec != NULL ? strtol(nsec, NULL, 10) : 0;
    }
    return rc;
}

__attribute__((used)) static const struct { const void *replacement, *original; } pairs[]
    __attribute__((section("__DATA,__interpose"))) = { { shim_clock_gettime, clock_gettime } };
```

```sh
cc -dynamiclib -o shim.dylib shim.c
tsuzuri build Main.tz -O0 -o prog
DYLD_INSERT_LIBRARIES=./shim.dylib SHIM_SEC=-1 SHIM_NSEC=0 ./prog
```

`/usr/bin/timeout` などのシステムのプログラムを経由して `prog` を起動すると、`DYLD_INSERT_LIBRARIES` が取り除かれ、実際の時刻が出力されます。

| `SHIM_SEC` | `SHIM_NSEC` | 実際 | 期待 |
| --- | --- | --- | --- |
| -1 | 0 | `Error kind=other code=0` | `Ok -1000000000` |
| -1 | 999999999 | `Error kind=other code=0` | `Ok -1` |
| -32400 | 0 | `Error kind=other code=0` | `Ok -32400000000000` |
| -9223372036 | 0 | `Error kind=other code=0` | `Ok -9223372036000000000` |
| -9223372037 | 900000000 | `Error kind=other code=0` | `Ok -9223372036100000000` |
| 0 | 0 | `Ok 0` | 同じ |
| 9223372036 | 854775807 | `Ok 9223372036854775807` | 同じ |
| 9223372036 | 854775808 | `Error kind=other code=0` | 同じ（`i64` に収まらない） |

この表は `-O0`・`-O3`・`-O0 --backend fast` で実行した結果で、3 通りとも同じでした。

再現に使ったのは、差し替えた時計だけです。Linux と macOS のカーネルは 1970 年より前の時刻の設定を拒否する可能性がありますが、確認していません。Windows の `FILETIME` は 1601 年から始まるので、実際の時計で起きるかどうかも確認していません。

### 欠陥 2: `File.stat` が、`i64` に収まる更新時刻を `i64` の最小値にする

- `src/runtime/os.c:434`（`tz_os_stat`）は、積 `tv_sec * 10^9` のオーバーフローを、`tv_nsec` を足す前に検査します。`tv_sec` が `-9223372037` のとき、積 `-9223372037000000000` は `i64` の最小値 `-9223372036854775808` より小さいので、和が `i64` に収まる時刻でも `:436` で `INT64_MIN` になります。
- 該当するのは、`tv_sec = -9223372037` で `tv_nsec` が 145224193 以上の時刻です。誤差は最大で 854775807 ナノ秒です。
- Windows の変換（`src/runtime/os-windows.h:482-494`）は、1970 年との差を 100 ナノ秒単位の符号なし整数で計算してから範囲を判定するので、この欠陥はありません（ソースコードで確認しました）。

文書では、`i64` の範囲の外の時刻だけが範囲の端の値になります。

- `std/File.tz:280-281`: 「a time an `i64` cannot hold is clamped to its limit」
- `docs/language.md` 2168 行目（編集元は `docs/language/02-io-trap-debug-test.md` 112 行目）: 「`i64` の表現範囲を超える時刻は上限値へ丸められます」
- `tsuzuri-docs` の `docs/stdlib/sys/file.md` 65 行目: 「`i64` の範囲を超えるタイムスタンプは上下限に飽和丸めされます。」

再現プログラム `Main.tz`:

```text
def main :: unit -> i32 = \() ->
    let! found = File.stat "old.txt"
    do! IO.puts (match found with
        | Result.Ok data -> $"modified_ns {data.modified_ns}"
        | Result.Error error -> $"Error {Os.message (ref error)}")
    0
```

```sh
: > old.txt
python3 -c "import os; n = -9223372036500000000; os.utime('old.txt', ns=(n, n)); print(os.stat('old.txt').st_mtime_ns)"
tsuzuri run Main.tz -O0
```

`python3` は `-9223372036500000000` を出力します。ファイルシステムは、設定した時刻をそのまま保持しています。`tsuzuri run` の出力は `modified_ns -9223372036854775808` で、期待する出力は `modified_ns -9223372036500000000` です。

| 更新時刻（`tv_sec`, `tv_nsec`） | `stat(2)` の時刻（ナノ秒） | `modified_ns` |
| --- | --- | --- |
| -9223372037, 999999999 | -9223372036000000001 | -9223372036854775808（誤り） |
| -9223372037, 500000000 | -9223372036500000000 | -9223372036854775808（誤り） |
| -9223372037, 145224193 | -9223372036854775807 | -9223372036854775808（誤り） |
| -9223372037, 145224192 | -9223372036854775808 | -9223372036854775808 |
| -9223372036, 0 | -9223372036000000000 | -9223372036000000000 |
| -1, 0 | -1000000000 | -1000000000 |
| 9223372036, 854775807 | 9223372036854775807 | 9223372036854775807 |

この表は `File.stat` と `File.lstat` の両方を `-O0`・`-O3`・`-O0 --backend fast` で実行した結果で、6 通りとも同じでした。APFS は `i64` に収まらない時刻を範囲の端の値にして保存するので、範囲の外の更新時刻はこのホストでは試せません。

### 形式モデルでの反例

`specUnix`・`specModified`（F* では `spec_unix`・`spec_modified`）は文書どおりの結果、`implUnix`・`implModified`（F* では `impl_unix`・`impl_modified`）は `src/runtime/os.c` の式を写した関数です。

Lean 4:

```text
theorem unix_before_1970_refused (sec nsec : Int) (h0 : -9223372036 ≤ sec) (h1 : sec < 0)
    (h2 : 0 ≤ nsec) (h3 : nsec < 1000000000) :
    specUnix sec nsec = some (sec * 1000000000 + nsec) ∧ implUnix sec nsec = none
theorem cex_modified_last_second :
    specModified (-9223372037) 500000000 = -9223372036500000000 ∧
    implModified (-9223372037) 500000000 = -9223372036854775808
```

F*:

```text
let cex_unix_before_1970 () : Lemma (spec_unix (-1) 0 == Some (-1000000000) /\ impl_unix (-1) 0 == None)
let modified_last_second_clamped (nsec:int{145224192 < nsec /\ nsec < 1000000000})
  : Lemma (spec_modified (-9223372037) nsec == -9223372037000000000 + nsec /\
           impl_modified (-9223372037) nsec == int64_min /\
           spec_modified (-9223372037) nsec <> impl_modified (-9223372037) nsec)
```

`Time.unix` の式は 1970 年以降のすべての時刻で文書どおりの結果になること（Windows の式も同じ）と、`File.stat` の式は `tv_sec` が `-9223372037` でないすべての時刻で文書どおりの結果になることを証明しました。

## 進め方

1. **`src/runtime/os.c` に、`struct timespec` をナノ秒へ変換する関数を 1 つ追加し、`tz_os_stat` と `tsuzuri_os_clock` の両方から呼びます。** `tz_os_stat`（`:421`）の前に置きます。

   ```c
   // Nanoseconds since 1970 of a time (0 <= tv_nsec < 10^9). Returns 0, or -1 or 1 when the count is below or above
   // what an i64 holds.
   static int tz_os_timespec_to_unix_ns(struct timespec time, int64_t *count) {
       int64_t seconds = (int64_t)time.tv_sec;
       int64_t rest = (int64_t)time.tv_nsec;
       // The product of the second that holds INT64_MIN does not fit, but its sum may: move one second into the rest.
       if (seconds < 0) {
           seconds += 1;
           rest -= INT64_C(1000000000);
       }
       int64_t product;
       if (__builtin_mul_overflow(seconds, INT64_C(1000000000), &product) || __builtin_add_overflow(product, rest, count)) return time.tv_sec < 0 ? -1 : 1;
       return 0;
   }
   ```

   - `tz_os_stat` の `:433-437` は、戻り値が -1 なら `INT64_MIN`、1 なら `INT64_MAX`、0 なら `count` を記録します。
   - `tsuzuri_os_clock` の `:1337-1338` は、戻り値が 0 なら `count`、それ以外なら `INT64_MIN` を返します。
   - `:1337` の `now.tv_sec < 0` を消すだけの修正はしません。`tv_sec` が `-9223372036` より小さいと、`:1338` の積が符号付き整数のオーバーフロー（C の未定義動作）になります。
   - この関数を、秒の境界の値 14 個とナノ秒の境界の値 11 個の組（154 通り）で 128 ビットの計算と比べ、すべて一致することを確認しました（`-fsanitize=undefined` を付けて実行）。
2. **`src/runtime/os-windows.h` の `tz_os_filetime_to_unix_ns`（`:482-494`）を、手順 1 と同じく -1・0・1 を返して結果をポインターへ書く形に変え、`:547` の `tz_os_stat` と `:1896-1903` の `tsuzuri_os_clock` の両方から呼びます。**
   - `tz_os_stat` は、いまと同じく範囲の外の時刻を `INT64_MIN` か `INT64_MAX` にします。`tsuzuri_os_clock` は、範囲の外の時刻だけ `INT64_MIN` を返します。
   - 100 ナノ秒単位の変換結果の最小値は `-9223372036854775800` なので、Windows では失敗を表す `INT64_MIN` と同じ値になる時刻がありません。
3. **`tests/os_runtime.c` に、時計と更新時刻の変換を確認する `times` の段を追加します。** この C プログラムは、`tests/os_api.rs` の `a_close_during_a_read_or_write_does_not_reach_another_file` がビルドして実行します。
   - POSIX の部分では、既存の `#define read tz_test_read`（`:101`）と同じ場所で、`clock_gettime` と `stat` を、指定した `struct timespec` を返す関数に置き換えます。`struct stat` の型名を変えないように、`stat` は `#define stat(path, out) tz_test_stat(path, out)` と引数付きで定義します。
   - 次の表の各行で、`tsuzuri_os_clock(1)` の戻り値と、`tsuzuri_os_read(&record, 4, ...)`（`File.stat` の操作）が返すレコードの 16 バイト目からの 8 バイトを比べます。

   | `tv_sec`, `tv_nsec` | `tsuzuri_os_clock(1)` | `modified_ns` |
   | --- | --- | --- |
   | 0, 0 | 0 | 0 |
   | 2147483648, 0 | 2147483648000000000 | 2147483648000000000 |
   | 9223372036, 854775807 | `INT64_MAX` | `INT64_MAX` |
   | 9223372036, 854775808 | `INT64_MIN`（失敗） | `INT64_MAX` |
   | 253402300799, 999999999 | `INT64_MIN`（失敗） | `INT64_MAX` |
   | -1, 0 | -1000000000 | -1000000000 |
   | -1, 999999999 | -1 | -1 |
   | -9223372036, 0 | -9223372036000000000 | -9223372036000000000 |
   | -9223372037, 999999999 | -9223372036000000001 | -9223372036000000001 |
   | -9223372037, 145224193 | `INT64_MIN + 1` | `INT64_MIN + 1` |
   | -9223372037, 145224192 | `INT64_MIN`（失敗） | `INT64_MIN` |
   | -9223372037, 145224191 | `INT64_MIN`（失敗） | `INT64_MIN` |
   | -9223372038, 999999999 | `INT64_MIN`（失敗） | `INT64_MIN` |

   - この段を macOS Arm64 で試作しました。現状の `os.c` では `tsuzuri_os_clock(1)` の -1 秒の行で失敗し、手順 1 の `os.c` では既存の段も含めて通りました（`-fsanitize=undefined,address` を付けた実行も同じ）。
   - Windows の部分では、`GetSystemTimePreciseAsFileTime` を置き換え、`116444736000000000` を `E` として、`E - 10000000` が `-1000000000`、`E - 92233720368547758` が `-9223372036854775800`、`E - 92233720368547759` と 0 が `INT64_MIN`、`E` が 0、`E + 92233720368547758` が `9223372036854775800`、`E + 92233720368547759` が `INT64_MIN` になることを確認します。
4. **`tests/os.mjs` の `metadata`（`:1833-1898`）に、更新時刻が `-9223372036500000000` のファイルを足します。**
   - `prepareMetadata` で `ancient.txt` を作り、`utimesSync(join(cwd, "ancient.txt"), new Date(1700000000000), new Date(-9223372036500))` を呼びます。負の数値を渡すと、Node.js（v26.15.1 で確認）は現在の時刻を設定するので、`Date` を渡します。
   - `metadataProgram` の `stamped.txt` の後に `File.stat "ancient.txt"` の出力を足し、期待値の列の末尾に `statLine(join(cwd, "ancient.txt"), "file")` を足します。1677 年を保存できないファイルシステムでは、保存された時刻と比べることになります。macOS の APFS では、期待値が `-9223372036500000000` を含むことも確認します。
   - 同じプログラムは 18 節（`:2075-2165`）が WASI でも実行し、時刻を取り除いてから native の出力と比べます。時刻を取り除く `withoutTimes`（`:2134`）の正規表現は末尾の `\d+` で正の時刻だけに一致するので、`-?\d+` に変えます。変えないと、native の負の時刻が残って比較が失敗します。[GC11](GC11-wasi-env-var-nul-and-pre-1970-mtime.md) の修正前の WASI は、このファイルの時刻を `9223372036854775807` と出力します。
   - `tests/os.mjs` を実行する CI のジョブは Linux と Windows だけなので、macOS では手元で実行します。
5. **文書を直し、`node scripts/gen-docs.mjs` で `docs/language.md` を作り直します。**
   - `docs/language/02-io-trap-debug-test.md` 170 行目と `std/Time.tz:22` に、`-9223372036854775808` ナノ秒ちょうどの時刻（1677-09-21T00:12:43.145224192Z）も `Other` になることを足します。`tsuzuri_os_clock` はこの値を失敗の印に使っているので（`docs/architecture.md` 722 行目）、修正後も区別できません。
   - 同じ章の 112 行目の「上限値へ丸められます」を「上限値または下限値へ丸められます」に直します。範囲より前の時刻は、いまも修正後も下限値になります。[GC11](GC11-wasi-env-var-nul-and-pre-1970-mtime.md) も同じかっこ書きに WASI の制限を足すので、後から直すほうが両方の内容を残します。
   - `tsuzuri-docs` の `docs/stdlib/sys/time.md`（18・109 行目）にも、`-9223372036854775808` ナノ秒の扱いを足します。
   - 欠陥 1 を「1970 年より前は `Other`」と文書に書いて済ませる方法は採りません。3 つの文書が同じ条件を書いていて、同じ時刻に負の値を返す `File.stat` と結果がそろわなくなります。

## 受け入れ条件

- [ ] 欠陥 1 の表のすべての行で、`-O0` と `-O3` の実行結果が「期待」の列と一致する（macOS、`shim.dylib` を使用）。
- [ ] 欠陥 2 の再現プログラムが、APFS で `modified_ns -9223372036500000000` を出力する（`-O0`・`-O3`、`File.stat`・`File.lstat`）。
- [ ] 欠陥 2 の表の「誤り」以外の行の結果が変わらない。
- [ ] `tests/os_runtime.c` の `times` の段が、修正前の `src/runtime/os.c` で失敗し、修正後に `cargo nextest run --locked --test suite_stdlib os_api` で通る（macOS と Linux。Windows の部分は `windows.yml`）。
- [ ] `node tests/os.mjs target/debug/tsuzuri` が macOS と Linux で通る。`Time.unix` と `Date.now()` の差を 60 秒未満と確認する既存のテスト（`:1400`、`:2190`）も通る。
- [ ] `node scripts/gen-docs.mjs --check` と `sh scripts/check-runtime-includes.sh` が通る。

## 対象外

- WASI の `File.stat` が、1970 年より前の更新時刻を `9223372036854775807` にする不具合（[GC11](GC11-wasi-env-var-nul-and-pre-1970-mtime.md)）。
- `Time.msleep` のミリ秒からの変換。形式モデルで調べ、誤りは見つかっていません。
- 日付・曜日・タイムゾーンの計算。`std/Time.tz` にはこれらの関数がありません。
- 同じファイルの `Process.run` の欠陥（[GC98](_completed/GC98-process-run-overlap-sigpipe-and-inherited-pipe.md)）。
