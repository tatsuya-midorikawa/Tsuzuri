# GC99: 読み手が閉じたパイプへ `File` で書くと、`Result.Error` が返らずにプロセスが SIGPIPE で終わる（macOS では tzroutine を使うプログラム、`File.write_all` ではすべての POSIX）

| 項目 | 内容 |
| --- | --- |
| ID | GC99 |
| 分類 | 不具合（異常終了。SIGPIPE を止める場所の誤り） |
| 優先度 | P1（tzroutine か `Parallel.*` を使うプログラムを `\| head` につなぐか、FIFO に書くだけで、文書が `Result.Error` を約束する場所でプロセスが終わる。後片付けや、ほかの tzroutine の仕事が失われる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW13](../_perfs/PW13-wave13-rare-unsafe-forms-deadlocks-false-proofs-and-compiler-crashes-found-by-models.md) |
| 関連 | E27・E08・GA23・W32・PM22 |
| 親 | [PW13](../_perfs/PW13-wave13-rare-unsafe-forms-deadlocks-false-proofs-and-compiler-crashes-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（POSIX の入出力のランタイムを調べて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正は、ソースの複製に当てて macOS で試した。下のすべての形が直り、`tests/os.mjs` と `os_api::` のテスト（`tests/os_runtime.c` を含む）が通った。Linux とリポジトリのテスト全体は実行していない） |
| 承認 | 要承認: D1（`IO.try_puts` などで壊れたパイプから回復できるという利用者向けの文書を、実装と仕様に合わせて直すか、実装を文書に合わせるか）。A と B は、文書のとおりに動かすだけなので不要 |
| 影響 | A: macOS のネイティブで、スレッドが 2 つ以上あるプログラムの `File.write`・`File.write_slice`・`BufIo` の書き込み。B: POSIX のネイティブの `File.write_all`・`File.writes`・`File.append`。C: 文書。どれも最適化レベルとバックエンドによらない |
| 主な影響ファイル | `src/runtime/os.c`（`tz_os_open`、`tz_os_write_file`、`tz_os_write_fd_all`）, `tests/os.mjs`, `docs/architecture/02-build-cache-and-platform.md`, `docs/language/02-io-trap-debug-test.md`。ほかに `tsuzuri-docs` の `file.md` と `io.md` |
| 再現 | 「現状」を参照 |

## 現状

### A. macOS では、書くスレッドのマスクで SIGPIPE を止められない

- 再現プログラム（`Main.tz`）。書くのは `main` で、もう 1 つの tzroutine は何も書きません。

```text
def main :: unit -> i32 = \() ->
    // 何も書かない tzroutine
    tzroutine {
        let! _ = Time.msleep 1000
        ()
    }
    let data = Array.create 1000000 10ubyte
    match File.write_slice (File.stdout ()) (ref data) with
    | Result.Ok _ -> do! IO.eputs "written"
    | Result.Error error -> do! IO.eputs (Os.message (ref error))
    let! _ = Time.msleep 100
    do! IO.eputs "the program goes on"
    0
```

- 実際の結果: `Result.Error` が返りますが、その直後に、プロセスが SIGPIPE（終了コード 128 + 13）で終わります。`-O0`・`-O3`・`--backend fast` のどれでも、実行するたびに起きました。`Result.Error` の表示より先に終わることもあります。

```text
$ tsuzuri build Main.tz -o app
$ ./app | head -n 1 >/dev/null; echo "status ${PIPESTATUS[0]}"
other (os error 32)
status 141
```

- 期待する結果: `tzroutine { … }` の 4 行を消したプログラムと同じ、次の出力です。

```text
other (os error 32)
the program goes on
status 0
```

- 根拠:
  - `tsuzuri-docs/docs/stdlib/sys/file.md` の「バッファ再利用読み書き」: 「POSIX（macOS・Linux）でリーダ側が閉じたパイプ等へ書き込む際、ランタイムは（中略）`EPIPE` に対応する `Result.Error`（`Os.Other`、`code` に `EPIPE`）を返します。既存の `File.write` も同一の書き込みループを共有します。」 スレッドの数についての条件はありません。
  - `docs/language/02-io-trap-debug-test.md` の「Os.Error と文字コード」: 「OS 操作の失敗は、言語のトラップや例外ではなく、`Result.Error` でラップされた `Os.Error { kind: Os.ErrorKind, code: i32 }` 構造体として安全に返却されます。」

- 原因（行番号は HEAD `53d32133` のもの）: `src/runtime/os.c` の `tz_os_write_fd_all`（808〜853 行）は、書くスレッドで SIGPIPE を止め（814 行）、`EPIPE` のときに、そのスレッドで保留になったシグナルを取り除きます（829〜841 行）。Linux は `write` の SIGPIPE を書いたスレッドへ送るので、これで足ります。macOS は、パイプと FIFO への `write` の SIGPIPE を**プロセス**へ送ります。シグナルは、止めていない別のスレッド（`main`、tzroutine のワーカー、`sysmon`）に届き、既定の動作でプロセスが終わります。スレッドが 1 つのプログラムでは、ほかに受け取るスレッドがないので保留になり、正しく動きます。`tests/os.mjs` の 2542〜2571 行のテストは、スレッドが 1 つのプログラムだけを試しています。このテストの標準出力は、パイプではなくソケットです（Node.js の `spawn` は、`stdio: "pipe"` にソケットを使います）。
  macOS の動作は、次の C のプログラムで確かめました。書くスレッドが SIGPIPE を止めていても、`write -1 (errno 32), pending 0` と表示した後に、プロセスが SIGPIPE で終わります。

```c
#include <errno.h>
#include <pthread.h>
#include <signal.h>
#include <unistd.h>
int dprintf(int descriptor, const char *format, ...);
static int ends[2];
static void *writer(void *unused) {
    sigset_t mask, pending;
    sigemptyset(&mask);
    sigaddset(&mask, SIGPIPE);
    pthread_sigmask(SIG_BLOCK, &mask, NULL);
    ssize_t count = write(ends[1], "x", 1);
    int error = errno;
    sigpending(&pending);
    dprintf(2, "write %zd (errno %d), pending %d\n", count, error, sigismember(&pending, SIGPIPE));
    return unused;
}
int main(void) {
    pthread_t thread;
    pipe(ends);
    close(ends[0]);
    pthread_create(&thread, NULL, writer, NULL);
    pthread_join(thread, NULL);
    sleep(1);
    dprintf(2, "alive\n"); // 表示されない
}
```

- 同じ原因のほかの形（どれも macOS で、SIGPIPE で終わることを確かめました）:
  - ソースに `tzroutine` がなくても、先に `Parallel.*` を 1 回呼んだプログラム。`Parallel.sum` の後の `File.write_slice (File.stdout ()) (ref data)` で、5 回のうち 5 回。スケジューラーのワーカーが残っているためです。
  - `File.open` で開いた FIFO への `File.write`（ほかの tzroutine が待っているとき）。6 回のうち 6 回。
  - 標準出力がソケットで、相手が閉じているとき（A の再現プログラムを Node.js や Python のプログラムから起動した場合）。5 回のうち 5 回。

  `BufIo` の `File.Handle` のインスタンスは `File.write_slice` を呼ぶので、同じです。`Net` のソケットは `SO_NOSIGPIPE` を使うので、影響しません。

### B. `File.write_all`・`File.writes`・`File.append` は、SIGPIPE を止めていない

- 再現プログラム（`Main.tz`）。スレッドは 1 つです。

```text
def main :: Array<string> -> i32 = \args ->
    let! wrote = File.write_all (strdup args[0]) (Array.create 1000000 10ubyte)
    match wrote with
    | Result.Ok _ -> do! IO.puts "written"
    | Result.Error error -> do! IO.puts (Os.message (ref error))
    0
```

- 実際の結果: 何も出力せずに終わります（3 回のうち 3 回）。期待する結果は `other (os error 32)` と `status 0` です。根拠は、A の 2 つ目の文です。

```text
$ tsuzuri build Main.tz -o app && mkfifo log
$ head -c 1 log >/dev/null & ./app log; echo "status $?"
status 141
```

- 原因: `tz_os_write_file`（515〜534 行）は、`tz_os_write_fd_all` を使わずに、自分のループで `write` を呼びます（522 行）。E27 は、このループを変えていません。Linux でも同じ行を通ります（Linux では実行していない）。

### C. `IO.try_puts` の文書が、できない回復を勧めている

- `tsuzuri-docs/docs/stdlib/sys/io.md` の「`try_*` 系とトラップ系の違い」: 「パイプ切断や不正エンコーディングから回復したい処理では `try_*` 系を使用してください。」
- 実際には、`IO.try_puts` を繰り返すプログラムを `| head -n 1` につなぐと、スレッドが 1 つでも、`Result.Error` を返さずに SIGPIPE で終わります（`status 141`。3 回のうち 3 回）。`IO.WriteFailed` になるのは、プログラムを起動した側が SIGPIPE を無視しているときだけです。
- `IO.*` の書き込み（`src/runtime/io.c` の `tz_io_write_inner`、195〜210 行）は、SIGPIPE を止めません。仕様はこの動作を許しています。`docs/language/02-io-trap-debug-test.md` の「IO と標準入出力」: 「OS レベルの致命的シグナルは回復可能な `Result` の対象外であり、直ちにトラップまたはプロセス停止となります。」 誤っているのは、利用者向けの文書です。

## 決定事項

- **D1**（既定案）: 文書を直す。`IO.*` の書き込みは、`try_` の付く関数も含めて、SIGPIPE が既定の設定なら、壊れたパイプでプロセスを終える。回復したいプログラムには、`File.write_slice (File.stdout ())` を案内する。理由: `IO.puts` は、`app | head` で何も表示せずに SIGPIPE で終わる今の動作を保つ必要がある（エラーに変えると、トラップの報告が表示される）。`IO.puts` と `IO.try_puts` は、同じランタイムの関数 `tsuzuri_io_write` を呼び、その引数は WebAssembly のホストとの ABI でもあるので、`try_` だけを分けるには ABI の変更が要る。
- **D1 の別案**: `try_` の付く関数だけが `IO.WriteFailed` を返すようにする。利用者は `try_` の名前から期待できるが、`IO.__write` に `try_` かどうかの引数を足し、直接出力の経路（`src/llvm_io.rs` の `try_emit_direct_output`）、`src/runtime/io.c`、`src/runtime/os-wasi.c`、WebAssembly の `tsuzuri_io.write` の変換を合わせて変える。

## 進め方

1. A: macOS では、マスクの代わりに `fcntl` の `F_SETNOSIGPIPE` を使います。この設定がある記述子への `write` は、SIGPIPE を起こさずに `EPIPE` を返します。Linux の処理は変えません。
   - `tz_os_open`（229 行）: 書き込み用に開いたら（`flags & O_ACCMODE` が `O_RDONLY` でなければ）、`fcntl(descriptor, F_SETNOSIGPIPE, 1)` を呼びます。
   - 標準出力と標準エラー出力（記述子 1 と 2）: 設定は open file description に付くので、同じパイプへ書くほかのプロセスと、このプロセスの `IO.puts` にも効きます。`tz_os_write_fd_all` の間だけ設定し、終わったら元に戻します。複数のスレッドが同時に書くので、実行中の書き込みをファイルの表のロック（`tz_os_files_enter`、635 行）の下で数え、最初の書き込みが 1 と 2 の両方を設定し、最後の書き込みが戻します。1 と 2 を別々に数えると、`2>&1` で同じ open file description を指すときに、片方が戻した後でもう片方の書き込みが SIGPIPE を起こします。
   - **相手が閉じた後のソケットは、設定を受け付けません**（`EINVAL`）。そのまま `write` を呼ぶと SIGPIPE が起き、マスクも外しているので、今は正しく動くスレッドが 1 つのプログラムまで終わります（`tests/os.mjs` の 2542 行のテストが失敗します）。このときの `write` は必ず `EPIPE` になるので、`write` を呼ばずに `EPIPE` のエラーを返します。

```c
#if defined(__APPLE__)
static int64_t tz_os_quiet_writes;
static int tz_os_quiet_set[2];  // 記述子 1 と 2 のうち、このプロセスが設定したもの
static int tz_os_quiet_gone[2]; // 設定できなかったもの（相手が閉じたソケット）

// 1 を返したら、`write` を呼ばずに `tz_os_quiet_end` を呼び、`EPIPE` のエラーを返す
static int tz_os_quiet_begin(int descriptor) {
    tz_os_files_enter();
    if (tz_os_quiet_writes++ == 0) {
        for (int index = 0; index < 2; index++) {
            int unset = fcntl(index + 1, F_GETNOSIGPIPE) == 0;
            tz_os_quiet_set[index] = unset && fcntl(index + 1, F_SETNOSIGPIPE, 1) == 0;
            tz_os_quiet_gone[index] = unset && !tz_os_quiet_set[index];
        }
    }
    int gone = tz_os_quiet_gone[descriptor - 1];
    pthread_mutex_unlock(&tz_os_files_lock);
    return gone;
}

static void tz_os_quiet_end(void) {
    tz_os_files_enter();
    if (--tz_os_quiet_writes == 0) {
        for (int index = 0; index < 2; index++) {
            if (tz_os_quiet_set[index]) fcntl(index + 1, F_SETNOSIGPIPE, 0);
        }
    }
    pthread_mutex_unlock(&tz_os_files_lock);
}
#endif
```

   - 新しい mutex を `PTHREAD_MUTEX_INITIALIZER` で作ってはいけません。macOS では初期値が 0 でないので `__DATA,__data` ができ、PM22 の決まり（600 行のコメント）に反して、小さい実行ファイルが 16 KiB 大きくなります。
   - 採らない方法: すべてのスレッドで SIGPIPE を止める方法は、シグナルが別のスレッドで保留になって残るので、`EPIPE` の後で取り除けません。プロセス全体の SIGPIPE の設定を変える方法は、`IO.puts` の動作と子プロセスに影響し、E27 が避けたものです。
   - 直した後も残る違い: 次の 2 つでは設定が元に戻らないので、その後の壊れた相手への `IO.puts` は、SIGPIPE の代わりに `IO.WriteFailed` のトラップで終わります（どちらも確かめました）。`File.open "/dev/stdout"` で開いて書いたとき（標準出力と同じ open file description を開く）と、標準出力がソケットで、`File.write_slice` の途中で相手が閉じたとき（元に戻す `fcntl` も `EINVAL` になる）です。書き込みの途中で別の tzroutine が呼んだ `IO.puts` も同じです【推定】。
2. B: `tz_os_write_file` の `write` のループを消し、`tz_os_write_fd_all` を呼びます（後ろにある関数なので、宣言を前に足します）。1 回の `write` の上限（GA23 の `TZ_OS_IO_CHUNK`）と `EINTR` の扱いは同じです。macOS では、1 の `tz_os_open` の変更がこの記述子にも効きます。
3. `tests/os.mjs` の壊れたパイプのテスト（2542 行から）に、次のプログラムを足します。A の再現プログラム（標準出力がソケットのときと、`sh -c` で作ったパイプのとき）、`Parallel.sum` の後に書くもの、B の再現プログラム（`mkfifo` で作った FIFO）、`File.write_slice` が失敗した後の `IO.puts`（標準出力がパイプのとき、SIGPIPE で終わる）。
4. 文書を直します。
   - `docs/architecture/02-build-cache-and-platform.md` の「ファイルハンドルと子プロセス」に、SIGPIPE の止め方（Linux は書くスレッドのマスク、macOS は `F_SETNOSIGPIPE`）を書く。
   - `tsuzuri-docs/docs/stdlib/sys/file.md` の `SIGPIPE` の項目から、macOS も `pthread_sigmask` を使うという説明を直す。
   - C（D1 の既定案）: `tsuzuri-docs/docs/stdlib/sys/io.md` の文と、`docs/language/02-io-trap-debug-test.md` の「IO と標準入出力」に、`IO.*` の書き込みと壊れたパイプの関係と、`File.write_slice (File.stdout ())` を使う回復の方法を書き、`node scripts/gen-docs.mjs` を実行する。
5. 性能: 11 バイトの `File.write_slice` を 1,000,000 回呼んだときの CPU 時間は、macOS で、標準出力（`/dev/null`）では 1.3 秒から 2.0 秒に増え、`File.open` で開いた通常のファイルでは 2.7 秒から 2.1 秒に減りました（1 と 2 を当てた複製の `-O3` で、3 回ずつ測った）。

## 受け入れ条件

- [ ] A の再現プログラムが、macOS の `-O0`・`-O3`・`--backend fast` で、`| head -n 1` につないだときに `other (os error 32)` と `the program goes on` を標準エラー出力に書き、終了コード 0 で終わる。`tzroutine { … }` を `let _ = Parallel.sum (Array.init 1000000 (\i -> i % 7))` に変えても同じになる。
- [ ] A の再現プログラムと、その `tzroutine { … }` の 4 行を消したプログラムが、macOS で、標準出力がソケットのときも同じ結果になる（相手を起動の前に閉じた場合と、最初の数バイトを読んでから閉じた場合）。
- [ ] B の再現プログラムが、macOS と Linux で、`other (os error 32)` を出力して終了コード 0 で終わる。`File.writes` と `File.append`（どちらも `String.repeat 1000000 (ref "a")` を渡す）でも同じになる。
- [ ] A の再現プログラムの最後の行 `0` の前に `do! IO.puts "x"` を足し、`| head -n 1` につなぐと、`the program goes on` を表示した後に SIGPIPE で終わる（`IO.puts` の動作は変えない）。
- [ ] 標準出力と標準エラー出力を、読み手のいない同じパイプにつなぎ、8 個の tzroutine が両方へ同時に `File.write_slice` を呼ぶプログラムが、20 回の実行で 1 回もシグナルで終わらない。
- [ ] `( ./app 2>/dev/null; yes; echo "yes $?" >&2 ) | head -n 1` が、`./app` が終わった後の `yes` を SIGPIPE で終わらせる（`yes 141`。標準出力の設定が元に戻っている）。
- [ ] D1 の決定が、`io.md` と `docs/language/02-io-trap-debug-test.md` に書かれている。
- [ ] `cargo nextest run --locked --test suite_stdlib os_api::`、`node tests/os.mjs target/debug/tsuzuri`、`node scripts/gen-docs.mjs --check` が通る。

## 対象外

- `Process.run` が重なったときの SIGPIPE の誤り。原因が別（プロセス全体の設定の保存と復元）なので、GC98 で直す。`os.c` の同じ関数を変えるので、1 つずつマージする。
- `IO.puts` など、`try_` の付かない関数の動作。
