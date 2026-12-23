# GC15: 仕様が「返すことはありません」と書いている `Os.ErrorKind.Interrupted` が、`Net` の `*_ctx` 関数のキャンセルと、割り込まれた `Dir.ls`・`Dir.make` などから返る

| 項目 | 内容 |
| --- | --- |
| ID | GC15 |
| 分類 | 不具合（文書の誤りと、再試行の抜け） |
| 優先度 | P3（キャンセルで返るのは意図した動作で、文が誤っている。`EINTR` のほうは、macOS のローカルのボリュームでは起きるのを見ていない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | E08・TZ08 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（ランタイムにエラーを注入して見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（同じ章の `Net` の説明と矛盾する文を直し、残りの呼び出しを文のとおりに再試行させる） |
| 影響 | `Interrupted` を起きないものとして扱うプログラム。再試行の抜けは、native の macOS・Linux と `--wasm-host wasi` |
| 主な影響ファイル | `src/runtime/os.c`（`tz_os_list_directory`、`tz_os_current_directory`、`tz_os_stat`、`tz_os_write_now`）, `src/runtime/os-wasi.c`（`tz_stat`、`tz_list_directory`、`tsuzuri_os_write`）, `docs/language/02-io-trap-debug-test.md`, `tests/os.mjs` |
| 再現 | 「現状」を参照 |

## 現状

根拠になる文は、`docs/language/02-io-trap-debug-test.md` の「Os.Error と文字コード」にあります。「シグナル割り込み `EINTR` はランタイム内部で自動的に再試行されるため、現在の API が `Interrupted` を呼び出し元へ直接返すことはありません」。行番号は HEAD `53d32133` のものです。

### A. キャンセルした `Context` で返る（文の誤り）

```text
def main :: unit -> i32 = \() ->
    let address = Maybe.get (Net.parse_address "127.0.0.1:9")
    let root = Context.background ()
    let context = Context.with_cancel (ref root)
    Context.cancel (ref context)
    match Net.connect_ctx address (ref context) with
    | Result.Ok _ -> do! IO.puts "connected"
    | Result.Error error -> do! IO.puts (Os.message error)
    0
```

- 実際の結果: `tsuzuri run Main.tz` は `interrupted` と出力します。
- 期待する結果: この動作が正しく、上の文が誤りです。同じ章の「ネットワーク（Net）」は「`Context.cancel` 時にはソケットを破壊せず `Os.Interrupted`（code 0）で待機から即時起床し」と書いています。`tsuzuri-docs` の `Os` モジュールのページにも、上と同じ誤った文があります。

### B. 割り込まれたシステムコールが再試行されない

- 再現: 次の `a/Main.tz` を実行ファイルにし、`opendir`・`mkdir`・`rmdir` の最初の呼び出しだけを `EINTR` で失敗させるライブラリを読み込ませます。実際のシグナルで起こしたものではありません。

```text
def said :: own Result<unit, Os.Error> -> string = \result ->
    match result with
    | Result.Ok _ -> "ok"
    | Result.Error error -> Os.message error

def main :: unit -> i32 = \() ->
    let! names = Dir.ls "."
    do! IO.puts ("Dir.ls   " + said (Result.map (\_ -> ()) names))
    let! made = Dir.make "tmpdir"
    do! IO.puts ("Dir.make " + said made)
    let! gone = Dir.rm "tmpdir"
    do! IO.puts ("Dir.rm   " + said gone)
    0
```

```c
// 各関数の最初の呼び出しだけを EINTR で失敗させる
#include <dirent.h>
#include <errno.h>
#include <sys/stat.h>
#include <unistd.h>
#define ONCE(failure) static int done; if (!done) { done = 1; errno = EINTR; return failure; }
static DIR *my_opendir(const char *path) { ONCE(NULL) return opendir(path); }
static int my_mkdir(const char *path, mode_t mode) { ONCE(-1) return mkdir(path, mode); }
static int my_rmdir(const char *path) { ONCE(-1) return rmdir(path); }
#define SWAP(name) {(const void *)my_##name, (const void *)name}
__attribute__((used, section("__DATA,__interpose"))) static struct { const void *mine, *original; } table[] = {SWAP(opendir), SWAP(mkdir), SWAP(rmdir)};
```

```text
$ tsuzuri build a/Main.tz -o app && clang -dynamiclib -o eintr.dylib eintr.c
$ DYLD_INSERT_LIBRARIES=$PWD/eintr.dylib ./app
Dir.ls   interrupted (os error 4)
Dir.make interrupted (os error 4)
Dir.rm   interrupted (os error 4)
```

- 期待する結果: ライブラリを読み込ませないときと同じく、3 行とも `ok` です。
- 原因: `src/runtime/os.c` で `EINTR` を再試行するのは、`tz_os_open`（229 行）と、読み書きのループだけです。次の呼び出しは、`errno` をそのまま `tz_os_error` に渡します。

| 行 | 呼び出し | 関数 |
| --- | --- | --- |
| 348 | `opendir` | `Dir.ls`・`Dir.walk` |
| 355 | `readdir` | `Dir.ls`・`Dir.walk` |
| 406 | `getcwd` | `Env.cwd` |
| 423 | `stat`・`lstat` | `File.stat`・`File.lstat`・`Dir.walk` |
| 550・553・556 | `mkdir`・`rmdir`・`unlink` | `Dir.make`・`Dir.rm`・`File.rm` |

  `Env.cwd`・`File.stat`・`File.rm` も、同じ方法で `interrupted (os error 4)` になるのを確かめました。`readdir` は、ソースを読んだだけです。`src/runtime/os-wasi.c` でも、再試行するのは `path_open`（269 行の `tz_open`）と読み書きだけです。`path_filestat_get`（338 行）・`fd_readdir`（403 行）・`path_create_directory`・`path_remove_directory`・`path_unlink_file`（611〜617 行）は、エラーをそのまま返します。WASI では実行していません。
- 起きる条件: 表の呼び出しのうち、macOS の手引きで `EINTR` を返すと書いてあるのは、`opendir` が使う `open(2)` だけです。【推定】実際に起きるのは、NFS や FUSE のような、応答を待つファイルシステムに限られます。
- 見つけ方: モデルは使っていません。付録はありません。

## 進め方

1. 仕様の文を、「`EINTR` は再試行されるので、`Interrupted` が返るのは、`Context` を受け取る `Net` の関数（`*_ctx`）がキャンセルされたときだけ」という内容に変えます。`tsuzuri-docs` の `Os` モジュールのページも同じ内容に変えます。
2. `os.c` の上の表の呼び出しを、`errno == EINTR` の間くり返します。`readdir` は、途中の位置を保証できないので、`EINTR` のときは名前を捨てて `rewinddir` で最初から読み直します。`os-wasi.c` の `path_filestat_get`・`path_create_directory`・`path_remove_directory`・`path_unlink_file` も、`tz_open` と同じくくり返します。`fd_readdir` は、同じ `cookie` で呼び直します。
   - 【推定】`mkdir` などが、実際には終わった後に `EINTR` を返すファイルシステムでは、再試行が `AlreadyExists` か `NotFound` になる。今の `File.writes` の `open(O_CREAT)` と違い、成功を失敗と報告する可能性が残るが、呼び出し元が自分で再試行しても同じ結果になる。
   - `close` は再試行しない。今のコード（531〜532 行）のとおり、別のファイルを閉じるおそれがある。
3. `tests/os.mjs` に、macOS だけで動く B のテストを足します。`stat`・`getcwd`・`unlink` も入れます。

## 受け入れ条件

- [ ] B のコマンドが、`Dir.ls   ok`・`Dir.make ok`・`Dir.rm   ok` を出力する。
- [ ] `getcwd`・`stat`・`unlink` の最初の呼び出しを `EINTR` にしても、`Env.cwd`・`File.stat`・`File.rm` が `Result.Ok` を返す。
- [ ] A のプログラムは、今と同じく `interrupted` を出力する。
- [ ] 仕様と `tsuzuri-docs` に、`Interrupted` が返ることはないと書いた文が残っていない。
- [ ] `node tests/os.mjs target/debug/tsuzuri` が通る。

## 対象外

- `Os.ErrorKind` の case の追加や変更。
