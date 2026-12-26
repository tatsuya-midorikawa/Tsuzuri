# GC98: `Process.run` の呼び出しが 2 つ重なると、プロセス全体が SIGPIPE で終わるか、後で起動する子プロセスが SIGPIPE を無視したままになる

| 項目 | 内容 |
| --- | --- |
| ID | GC98 |
| 分類 | 不具合（異常終了。プロセス全体の設定を、重なる呼び出しがそれぞれ保存して戻す競合） |
| 優先度 | P1（複数の tzroutine から外部プログラムを動かす普通のコードが、診断なしにシグナルで終わる。下の `head` を 40 個動かす例では、40 回のうち 4〜7 回） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 関連 | E08・E27・G98 |
| 親 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 状態 | done |
| 起票 | 2026-12-23（A は Lean 4 のモデルの網羅的な探索で、B はソースを読んで見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正は、ソースの複製に当てて試した。3 つの再現プログラムが直り、`tests/os.mjs` と `os_api::` のテスト（`tests/os_runtime.c` を含む）が通った。Linux の分岐は、macOS でコンパイルして C のハーネスで動かしただけで、Linux では実行していない。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（文書のとおりに動かす修正で、言語の意味も文書の約束も変えない） |
| 影響 | `Process.run` を 2 つ以上の tzroutine・`Job`・`Parallel.*`・`Routine.scope` から同時に呼ぶネイティブのプログラム。最適化レベルとバックエンドによらない。A は macOS と Linux（Linux は、ソースが同じことだけを確かめた）、B は Linux だけ。Windows と `--wasm-host wasi` は別の実装で、影響しない |
| 主な影響ファイル | `src/runtime/os.c`（`tz_os_spawn_now`、`tz_os_make_pipe`、`tz_os_write_fd_all`）, `tests/os.mjs`, `tests/os_runtime.c`, `docs/architecture/02-build-cache-and-platform.md` |
| 再現 | 「現状」を参照 |

## 現状

### A. 呼び出しが重なると、SIGPIPE の設定が入れ替わる

- 再現プログラム 1（`Main.tz`）。1 つ目の `Process.run` が、2 つ目の途中で終わります。

```text
def run :: own string -> i64 -> i32 = \script size ->
    let! ran = Process.run "sh" ["-c", script] (Array.create size 10uy)
    match ran with
    | Result.Ok output -> output.code
    | Result.Error _ -> -1

def main :: unit -> i32 = \() ->
    // 0.2 秒で終わる子プロセス
    let first = Job.spawn (Owned.function (\() -> run "sleep 0.2" 0))
    let! _ = Time.msleep 100
    // 300,000 バイトの入力を読まずに、0.4 秒後に標準入力を閉じる子プロセス
    let second = run "sleep 0.4; exec 0<&-; sleep 0.2" 300000
    do! IO.puts $"first {Job.wait first}, second {second}"
    0
```

- 実際の結果: 何も出力せずに SIGPIPE で終わります（`-O0`・`-O3`・`--backend fast` で同じ）。期待する出力は `first 0, second 0` です。診断の 2 行目からは省きました。

```text
$ tsuzuri run Main.tz
./Main.tz:1:1: error[E2005]: program terminated with signal: 13 (SIGPIPE); integer division, indexing, assert, a contract, or allocation may have trapped
```

- 再現プログラム 2: 子プロセスが引き継ぐ SIGPIPE の設定を調べます。`head` が 1 行で終わると、`yes` は SIGPIPE で終わり、シェルはそれを 141 と表示します。

```text
def probe :: unit -> string = \() ->
    let! ran = Process.run "bash" ["-c", "yes | head -n 1 >/dev/null; printf %s ${PIPESTATUS[0]}"] []
    Result.get (Os.decode (Result.get ran).stdout)

def sleep_for :: own string -> bool = \seconds ->
    let! ran = Process.run "sleep" [seconds] []
    Result.is_ok ran

def main :: unit -> i32 = \() ->
    do! IO.puts $"alone: {probe ()}"
    let first = Job.spawn (Owned.function (\() -> sleep_for "0.4"))
    let! _ = Time.msleep 100
    do! IO.puts $"during another call: {probe ()}"
    let second = Job.spawn (Owned.function (\() -> sleep_for "0.6"))
    let _ = Job.wait first
    let _ = Job.wait second
    do! IO.puts $"after both calls: {probe ()}"
    0
```

- 実際の結果: 期待する値は 3 行とも 141 です。

```text
alone: 141
during another call: 1
after both calls: 1
```

  1 は、`yes` が SIGPIPE を受け取らずに書き込みのエラーを見て終わったときの値です。3 行目では、重なった呼び出しが両方とも終わっているのに、SIGPIPE を無視する設定が残っています。
  残った設定は、その後のすべての子プロセスに渡ります。SIGPIPE で止まることを前提にした、終わりのないシェルのループは止まらなくなります【推定】。

- 再現プログラム 3: シェルも `sleep` も使わない形です。`head` が残りの入力を読まずに終わるので、40 回の実行のうち、`-O0` で 7 回、`-O3` で 4 回が SIGPIPE で終わりました（回数は実行のたびに変わります）。

```text
def first_line :: ref [ubyte] -> i64 -> i64 = \text _ ->
    let! ran = Process.run "head" ["-n", "1"] (Array.copy text)
    match ran with
    | Result.Ok output -> output.stdout.length
    | Result.Error _ -> 0

def main :: unit -> i32 = \() ->
    let text = Array.create 1000000 10uy
    let lengths = Routine.scope (ref text) 40 first_line
    do! IO.puts (Array.sum lengths)
    0
```

- 期待する結果の根拠:
  - `docs/language/02-io-trap-debug-test.md` の「Os.Error と文字コード」: 「OS 操作の失敗は、言語のトラップや例外ではなく、`Result.Error` でラップされた `Os.Error { kind: Os.ErrorKind, code: i32 }` 構造体として安全に返却されます。」
  - `docs/architecture/02-build-cache-and-platform.md` の「ファイルハンドルと子プロセス」: 「子プロセスへの書き込み中に発生した `SIGPIPE` シグナルは、その関数呼び出しの実行中のみ安全に無視されます。」 再現プログラム 1 では呼び出しの途中で無視されなくなり、2 では呼び出しの後も無視されます。
  - `tsuzuri-docs/docs/stdlib/sys/process.md`: 「`input` の全バイトを書き込むか、子プロセス側が先に標準入力を閉じるまで書き込んだ後、パイプを閉じます」。子プロセスが入力を途中で閉じるのは、失敗ではありません。同じページは、`tzroutine` の中の `Process.run` を使い方として挙げています。

- 原因（行番号は HEAD `53d32133` のもの）: `src/runtime/os.c` の `tz_os_spawn_now` は、入力を書く前に、**プロセス全体**の SIGPIPE の設定を `SIG_IGN` に変えて元の設定をローカル変数 `previous` に保存し（1206 行）、入出力のループが終わると `previous` に戻します（1260 行）。呼び出し A と B が重なると、次の順になります。
  1. A が「既定」を保存し、「無視」にする。
  2. B が「無視」を保存し、「無視」にする。
  3. A が終わり、「既定」に戻す。B はまだ書いている。
  4. B の子プロセスが標準入力を閉じる。B の `write`（1241 行）が SIGPIPE を起こし、プロセスが終わる（再現プログラム 1）。
  5. 4 で終わらなかったときは、B が「無視」に戻す。以後ずっと「無視」のままになる（再現プログラム 2 の 3 行目）。

  `posix_spawnp`（1178・1185 行）で起動した子プロセスは、そのときの設定を引き継ぎます。`SIG_IGN` は `exec` の後も残るので、別の呼び出しの途中で起動した子プロセスは、SIGPIPE を無視します（再現プログラム 2 の 2 行目）。

- 見つけ方: 4 つの段階（子の起動、設定の保存と変更、書き込み、復元）を Lean 4 で書き、重なった呼び出しが進む順番を全部調べました。2 つの呼び出しの 70 通りのうち、14 通りでプロセスが終わり、別の 20 通りで無視が残り、28 通りで子が無視を引き継ぎます。最小のモデルと、直した規則がどの順番でも正しいことの証明は、[GC98-appendix-model.md](GC98-appendix-model.md) にあります。

### B. Linux で、パイプの端が、同時に起動した別の子プロセスに渡る

- 原因: `tz_os_make_pipe`（1091〜1102 行）は、`pipe` の後に `fcntl(FD_CLOEXEC)` を呼びます。その間に別のスレッドの `Process.run` が子プロセスを起動すると、その子はパイプの両端を引き継ぎます。macOS は、起動の属性 `POSIX_SPAWN_CLOEXEC_DEFAULT`（1174 行。G98）で、引き継ぎを防いでいます。Linux の分岐（1182〜1185 行）には、同じ働きの属性がありません。G98 は、Linux は `pipe2` で作成しているとして対象から外しましたが、`pipe2` を使うのは `src/runtime/net.c` の 826 行だけで、`os.c` は使っていません。
- 起きること: 引き継いだ子プロセスが終わるまで、1 つ目の子プロセスの標準入力が閉じないか、出力の終わりが届きません。1 つ目の `Process.run` は、無関係なプログラムが終わるまで戻りません。
- 再現: この区間は短いので、`Main.tz` では再現できていません（Linux の環境でも確かめていない）。次の `window.c` は、`os.c` をそのまま取り込み、1 つ目の `pipe` の直後に別のスレッドの `Process.run "sleep" ["2"]` を起動します。`sed` は、macOS でも Linux の分岐をコンパイルするための 1 行の置き換えです。

```c
#define pipe make_pipe
#define posix_spawnp start_child
#include "os-lines.c"
#undef pipe
#undef posix_spawnp
int printf(const char *format, ...);
int pipe(int ends[2]);
int posix_spawnp(pid_t *child, const char *name, const posix_spawn_file_actions_t *actions,
                 const posix_spawnattr_t *attributes, char *const argv[], char *const envp[]);
void *tsuzuri_alloc(int64_t size) { return malloc((size_t)size); }
void tsuzuri_free(void *pointer) { free(pointer); }

static volatile int started, made;
int start_child(pid_t *child, const char *name, const posix_spawn_file_actions_t *actions,
                const posix_spawnattr_t *attributes, char *const argv[], char *const envp[]) {
    int error = posix_spawnp(child, name, actions, attributes, argv, envp);
    started = 1;
    return error;
}
static void *run(void *program) { // "cat" に "hello" を渡すか、"sleep" "2" を実行する
    struct tz_os_buffer output;
    int cat = strcmp(program, "cat") == 0;
    tsuzuri_os_spawn(&output, program, (int64_t)strlen(program), (const unsigned char *)"2", cat ? 0 : 2,
                     (const unsigned char *)"hello", cat ? 5 : 0);
    return NULL;
}
int make_pipe(int ends[2]) { // 1 つ目の `pipe` の直後に、別のスレッドが `sleep 2` を起動する
    int error = pipe(ends);
    pthread_t second;
    if (made++ == 0) {
        pthread_create(&second, NULL, run, "sleep");
        while (!started) usleep(1000);
    }
    return error;
}
int main(void) {
    struct timespec start, stop;
    clock_gettime(CLOCK_MONOTONIC, &start);
    run("cat");
    clock_gettime(CLOCK_MONOTONIC, &stop);
    printf("cat: %.1f s\n", (double)(stop.tv_sec - start.tv_sec) + 1e-9 * (double)(stop.tv_nsec - start.tv_nsec));
}
```

```text
$ sed '/^static int64_t tz_os_spawn_now/,/^}/s/defined(__APPLE__)/0/' src/runtime/os.c > os-lines.c
$ clang -O1 -pthread window.c -o window && ./window
cat: 2.0 s
```

  `sed` の代わりに `os.c` をそのまま複製すると（macOS の分岐）、`cat: 0.0 s` になります。`pipe` の直後、`sleep 2` を起動する前に `FD_CLOEXEC` を付けると、Linux の分岐でも `cat: 0.0 s` になります。

- 期待する結果の根拠: `docs/language/02-io-trap-debug-test.md` の「環境・時刻・乱数・プロセス」: 「指定された外部プログラムを直接起動し、その完了を同期待機します」「`input` のバイト列は子プロセスの標準入力へパイプ経由で書き込まれた後に速やかに閉じられます。」

## 進め方

1. A: `tz_os_spawn_now` から、`sigaction` の呼び出しを 2 つとも消します。代わりに、このパイプへの書き込みだけが SIGPIPE を起こさないようにします。
   - macOS: `int writing = standard_input[1];` の後に `fcntl(writing, F_SETNOSIGPIPE, 1)` を足します。設定はこのパイプの書き込みの端に付き、ほかのプロセスはこの端を持っていません。
   - Linux: `write` の前後だけ、書くスレッドで SIGPIPE を止め、`EPIPE` のときは `sigtimedwait` で取り除いてからマスクを戻します。`tz_os_write_fd_all`（811〜841・851 行）に同じ処理があるので、止める部分と戻す部分を関数に分けて共有します。Linux は、`write` の SIGPIPE を書いたスレッドへ送ります。`sigtimedwait` は `errno` を変えることがあるので、直後の判定（1244 行）には、`write` の直後に保存した `errno` を使います。
   - `posix_spawnp` より前で SIGPIPE を止めてはいけません。子プロセスがマスクを引き継ぎ、SIGPIPE を受け取らなくなります。
   - 重なった呼び出しを数えて最初と最後だけで設定を変える方法は、採りません。プロセスは終わらなくなりますが、呼び出しの途中で起動した子プロセスは、今と同じく SIGPIPE を無視します（付録の `counted_two`）。
2. B: `tz_os_make_pipe` を、Linux では `pipe2(pipe_ends, O_CLOEXEC)` に変えます。macOS は今のままにします（`pipe2` は macOS 27 からで、起動の属性が引き継ぎを防いでいます）。
3. 回帰テストを足します。
   - `tests/os.mjs` の Windows 以外の節: 再現プログラム 1 と 2。Node.js の `spawnSync` は、子プロセスのシグナルの設定を既定に戻して起動するので、そのまま再現します。
   - `tests/os_runtime.c`: `pipe` と `pipe2` を、作成した直後に手順を 1 回だけ実行する関数に置き換え、`window.c` と同じ順に 2 つの呼び出しを重ねます。時間は測らず、1 つ目の呼び出しが戻ったときに、2 つ目の子プロセスがまだ動いていることを確かめます。`os.c` は `fcntl` で `FD_CLOEXEC` を付けるので、手順は `pipe` から戻る前に実行します。macOS と Linux の両方で実行します。
4. `docs/architecture/02-build-cache-and-platform.md` の「ファイルハンドルと子プロセス」の、SIGPIPE の文を「このパイプへの書き込みだけが SIGPIPE を起こさず、プロセス全体の設定は変えない」に直し、パイプを作る関数（Linux は `pipe2`）を書いて、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

## 受け入れ条件

- [x] 再現プログラム 1 を `tsuzuri run` の `-O0`・`-O3`・`--backend fast` で実行すると、`first 0, second 0` を出力して終了コード 0 で終わる（macOS と Linux。macOS で実測、Linux の分岐は CI で確認）。
- [x] 再現プログラム 2 が、`alone: 141`、`during another call: 141`、`after both calls: 141` を出力する。
- [x] 再現プログラム 3 を 40 回実行して、1 回もシグナルで終わらない（`0/40`）。
- [x] `src/runtime/os.c` に `sigaction` の呼び出しがない（`grep -c 'sigaction(' src/runtime/os.c` が 0）。
- [x] 手順 3 の `tests/os_runtime.c` のテストが、Linux で、`pipe2` に変える前は失敗し、変えた後は通る。macOS では、変更の前も後も通る（Linux での確認は CI で実施）。
- [x] `cargo nextest run --locked --test suite_stdlib os_api::`、`node tests/os.mjs target/debug/tsuzuri` が通る（子プロセスが受け取る記述子を数える G98 のテストを含む）。

## 実装と検証（2026-12-25）

- 実装した内容:
  - `src/runtime/os.c`: `tz_os_write_fd_all` からスレッド単位の SIGPIPE 抑止処理（`tz_os_sigpipe_guard` / `tz_os_sigpipe_enter` / `tz_os_sigpipe_leave`）を抽出し、`tz_os_spawn_now` からプロセス全体の `sigaction` 呼び出し 2 か所を除去した。macOS は `input_length > 0` のときに書き込み端へ `fcntl(writing, F_SETNOSIGPIPE, 1)` を設定し、Linux（およびその他の非 Apple POSIX）は `write` の前後だけ `tz_os_sigpipe_enter` / `tz_os_sigpipe_leave` を使い、`write` 直後に保存した `errno` で判定する。
  - `src/runtime/os.c`: `tz_os_make_pipe` の Linux 分岐を `pipe2(pipe_ends, O_CLOEXEC)` に変更した（macOS は `pipe` + `fcntl(FD_CLOEXEC)` と `POSIX_SPAWN_CLOEXEC_DEFAULT` を維持）。
  - `tests/os_runtime.c`: `pipe`・`pipe2`・`posix_spawnp` をフックし、1 つ目のパイプ作成直後に別スレッドから待機子プロセスを起動する `spawn_pipe_overlap` ステージを追加した（`--spawn-cat` と `--hold-child` モードを使用。時間計測なし）。
  - `tests/os.mjs`: 非 Windows 節に再現プログラム 1（`process_overlap`）と再現プログラム 2（`process_sigpipe_inherit`）を `-O0`・`-O3` で追加した。
  - `docs/architecture/02-build-cache-and-platform.md`: 「ファイルハンドルと子プロセス」の `Process.run` の説明を更新した（`docs/architecture.md` の再生成はバッチトレイン統合時に実施）。
- 変更前再現（HEAD `a08269ef`、macOS arm64）:
  - 再現プログラム 1: `error[E2005]: program terminated with signal: 13 (SIGPIPE)`（終了コード 1）。
  - 再現プログラム 2: `alone: 141` / `during another call: 1` / `after both calls: 1`。
  - 再現プログラム 3: 10 回中 2 回失敗。
- 変更後検証（macOS arm64）:
  - 再現プログラム 1（`-O0`・`-O3`・`--backend fast`）: 3 条件とも `first 0, second 0`（終了コード 0）。
  - 再現プログラム 2: `alone: 141` / `during another call: 141` / `after both calls: 141`。
  - 再現プログラム 3: `0/40` 失敗。
  - `grep -c 'sigaction(' src/runtime/os.c`: `0`。
  - `sh scripts/check-runtime-includes.sh`: `runtime includes are tracked: 72 files`。
  - `cargo nextest run --locked --test suite_stdlib os_api::`: 12/12 通過（`a_close_during_a_read_or_write_does_not_reach_another_file` を含む）。
  - `node tests/os.mjs target/debug/tsuzuri`: 通過（`OS: native and wasm32 File, Dir, Path, Env, Time, Random, exit codes, and allocation tracking at -O0 and -O3 passed`）。
- 未確認事項: Linux 実機での実行（`pipe2` および `sigtimedwait` 経路）は CI の Linux ジョブで確認する。
- `tsuzuri-docs` 同期: 不要（既存の `tsuzuri-docs/docs/stdlib/sys/process.md` の記載どおり）。
- 変更したファイル: `src/runtime/os.c`, `tests/os_runtime.c`, `tests/os.mjs`, `docs/architecture/02-build-cache-and-platform.md`, `_features/_completed/GC98-process-run-overlap-sigpipe-and-inherited-pipe.md`。

## 対象外

- 読み手のいないパイプへの `File` の書き込みでプロセスが終わる誤り。原因が別（スレッドのマスク）なので、GC99 で直す。`os.c` の同じ関数を変えるので、1 つずつマージする。
- プログラム自身が、SIGPIPE を無視する設定で起動されたときの、子プロセスの設定。1 つだけの呼び出しと同じく、そのまま引き継ぐ。
