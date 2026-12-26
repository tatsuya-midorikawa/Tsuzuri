# GE05: macOS の `Process.run` が、実行権限があって `#!` の行も実行形式のヘッダーもないファイルを `/bin/sh` で実行し、エラーを返すはずの呼び出しが `Result.Ok` になる

| 項目 | 内容 |
| --- | --- |
| ID | GE05 |
| 分類 | 不具合（標準ライブラリの結果の誤り。仕様が除外しているシェルの起動） |
| 優先度 | P3（該当するのはヘッダーのない実行可能ファイルを指定した呼び出しだけで、引数はシェルのコードとして解釈されない） |
| 規模 | S |
| 依存 | (GC98)（`docs/architecture/02-build-cache-and-platform.md` の同じ段落を変えるので、優先度が高い GC98 を先にマージする） |
| 後続 | [PW25](../_perfs/PW25-wave25-p3-backend-runtime-os-net-and-platform-ffi.md) |
| 関連 | [E08](_completed/E08-os-api.md)（`Process.run` を追加し、`posix_spawnp` を選んだチケット）, [W11](_completed/W11-windows-os-api.md)（決定 D8 で、Windows の `.bat`・`.cmd` を「シェルを介さない」約束を理由に拒否したチケット）, [G98](_completed/G98-net-wake-pipe-close-on-exec-window-on-macos.md)（同じ `posix_spawnp` の呼び出しに `POSIX_SPAWN_CLOEXEC_DEFAULT` を付けたチケット）, [GC98](_completed/GC98-process-run-overlap-sigpipe-and-inherited-pipe.md)（同じ `tz_os_spawn_now` の SIGPIPE の扱いとパイプの作成を直し、`posix_spawnp` は残す。変更する行は重ならないが、`docs/architecture/02-build-cache-and-platform.md` の同じ段落を変えるので、優先度が高い GC98 を先にマージする）, [GE04](GE04-time-unix-and-file-stat-range-checks.md)（`tests/os_runtime.c` で `stat` を差し替える。「進め方」1 を参照） |
| 親 | [PW25](../_perfs/PW25-wave25-p3-backend-runtime-os-net-and-platform-ffi.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（言語仕様・`std/Process.tz` の文書コメント・利用者向けリファレンスがそろって「シェルを介さない」と書いており、実装をその記述に合わせる） |
| 影響 | macOS のネイティブのプログラムのうち、`#!` の行を書き忘れたスクリプト、空のファイル、先頭のヘッダーが壊れた実行ファイルなどを実行権限付きで `Process.run` に渡すもの。スクリプトを `/bin/sh` に実行させる動作に依存しているプログラムは、修正後は `Result.Error` を受け取る。`Process.run "/bin/sh" ["./script", ...]` と書けば、いまと同じく実行できる |
| 主な影響ファイル | `src/runtime/os.c`（`tz_os_spawn_now`）, `tests/os_runtime.c`, `tests/os.mjs`, `docs/language/02-io-trap-debug-test.md`, `docs/architecture/02-build-cache-and-platform.md`, `std/Process.tz` |
| 再現 | 「現状」を参照 |

## 現状

### `ENOEXEC` になるファイルを C ライブラリーが `/bin/sh` に渡す

- `src/runtime/os.c:1178`（`tz_os_spawn_now` の macOS の分岐）は、`posix_spawnp(&child, name, &actions, &attributes, argv, TZ_OS_ENVIRON)` で子プロセスを起動します。プログラム名が `/` を含むときも同じ関数を使います。
- macOS の `posix_spawnp` は、カーネルがファイルを `ENOEXEC`（8）で拒否すると、`/bin/sh` を起動し、そのファイルをスクリプトとして渡します。`posix_spawn` は、同じファイルに `ENOEXEC` を返します。Tsuzuri を使わない C のプログラムで、どちらの動作も確かめました。
- `tz_os_spawn_now` は、起動する前にも後にもファイルの形式を調べないので、シェルの終了コードと出力をプログラムの結果として返します。

再現プログラム `Main.tz`:

```text
def show :: own Result<Process.Output, Os.Error> -> string = \result ->
    match result with
    | Result.Ok output -> $"code={output.code} stdout=<{Result.get (Os.decode output.stdout)}>"
    | Result.Error error -> Os.message (ref error)

def main :: unit -> i32 = \() ->
    let! script = Process.run "./headerless" ["a b", "$HOME"] []
    do! IO.puts $"headerless: {show script}"
    let! nothing = Process.run "./empty" [] []
    do! IO.puts $"empty: {show nothing}"
    let! binary = Process.run "./binary" [] []
    do! IO.puts $"binary: {show binary}"
    let! headed = Process.run "./headed" ["a b", "$HOME"] []
    do! IO.puts $"headed: {show headed}"
    let! denied = Process.run "./mode644" [] []
    do! IO.puts $"mode644: {show denied}"
    0
```

起動するファイルを作る `setup.sh`（`Main.tz` と同じディレクトリに置きます）:

```sh
printf 'printf "[%%s]" "$0" "$@"\n: > made-by-sh\n' > headerless
: > empty
printf '\001\002\003\004' > binary
printf '#!/bin/sh\nprintf "[%%s]" "$@"\n' > headed
printf 'exit 0\n' > mode644
chmod 755 headerless empty binary headed
chmod 644 mode644
rm -f made-by-sh
```

```sh
sh setup.sh
tsuzuri run Main.tz -O0
ls made-by-sh
```

| ファイル | 実際の出力 | 期待する出力 |
| --- | --- | --- |
| `headerless`（0755、シェルのコード、`#!` なし） | `code=0 stdout=<[./headerless][a b][$HOME]>` | `other (os error 8)` |
| `empty`（0755、0 バイト） | `code=0 stdout=<>` | `other (os error 8)` |
| `binary`（0755、`01 02 03 04` の 4 バイト） | `code=127 stdout=<>` | `other (os error 8)` |
| `headed`（0755、1 行目が `#!/bin/sh`） | `code=0 stdout=<[a b][$HOME]>` | 同じ |
| `mode644`（0644） | `permission denied (os error 13)` | 同じ |

`headerless` の 2 行目が作るファイル `made-by-sh` が残るので、ファイルの中身がシェルのコードとして実行されています。期待する動作では、このファイルはできません。

結果は、`tsuzuri run` の `-O0`・`-O3`・`-O0 --backend fast` で同じでした（macOS 27.2.1、Arm64、`tsuzuri 2026.12.22+stable.1`）。`headerless` と `empty` は、`/` を含まない名前で指定し、置いたディレクトリを `PATH` に加えて起動しても、3 通りともシェルが動き、終了コード 0 になりました（`headerless` が出力する `$0` だけが、`PATH` で見つかったファイルのパスに変わります）。

引数は 1 個ずつそのまま渡り、`$HOME` は展開されません。引数からシェルのコードを注入できる欠陥ではありません。

期待する結果の根拠:

- `docs/language.md` 2254 行目（編集元は `docs/language/02-io-trap-debug-test.md` 198 行目）: 「`Process.run program args input` は、シェルを介さずに指定された外部プログラムを直接起動し、その完了を同期待機します。」
- `std/Process.tz:45`: 「Runs a program and waits for it, with no shell in between」
- `docs/architecture.md` 771 行目（編集元は `docs/architecture/02-build-cache-and-platform.md` 478 行目）: 「`Process.run` は、シェルの介在を挟まずに `posix_spawnp` を直接用いて子プロセスを安全に起動します。」 この文は `posix_spawnp` を手段として挙げていますが、`ENOEXEC` のときの動作は書いていません。
- `tsuzuri-docs` の `docs/stdlib/sys/process.md` 57 行目: 「含まれる場合はそのパスを直接起動します」

Linux では実行していません。`src/runtime/os.c:1185` も `posix_spawnp` を呼ぶので、結果は C ライブラリーの実装で決まります。Windows の実装（`src/runtime/os-windows.h`）は `CreateProcessW` を使い、`posix_spawnp` を呼びません。

### 形式モデルでの反例

`startSpec`（F* では `start_spec`）は仕様どおりの起動、`startImpl`（F* では `start_impl`）は `posix_spawnp` の動作を写した関数です。`/bin/sh` に渡す分岐は C ライブラリーの中にあるので、モデルでは仮定とし、上の実行結果で確かめました。

Lean 4:

```text
theorem cex_shell_in_between :
    startImpl "./noheader" .plainText ["a b", "$HOME"] = .ran "/bin/sh" ["sh", "./noheader", "a b", "$HOME"]
    ∧ startSpec "./noheader" .plainText ["a b", "$HOME"] = .failed ENOEXEC
theorem impl_is_not_shell_free :
    ¬ shellFree "./noheader" .plainText (startImpl "./noheader" .plainText ["a b", "$HOME"])
```

F*:

```text
let cex_shell_in_between ()
  : Lemma (start_impl "./noheader" PlainText ["a b"; "$HOME"] == Ran "/bin/sh" ["sh"; "./noheader"; "a b"; "$HOME"] /\
           start_spec "./noheader" PlainText ["a b"; "$HOME"] == Failed 8)
```

ヘッダーのないファイル以外（存在しない、実行権限がない、実行形式、`#!` 付き）では実装が仕様と一致すること、どの場合も引数が 1 個ずつ元の順で渡ることを証明しました。

## 進め方

1. **`src/runtime/os.c` に、`PATH` を探して `posix_spawn` を呼ぶ関数を追加し、`:1178` の `posix_spawnp` と置き換えます。** 関数は `tz_os_spawn_now` の前に置き、`#if defined(__APPLE__)` で囲みます。`:161-164` の macOS 用の `#include` に `<limits.h>` と `<paths.h>` を足し、`tests/os_runtime.c` の先頭の `#include` の一覧（`os.c` のシステムヘッダーをすべて並べる決まりです）にも同じ 2 つを足します。

   ```c
   // Darwin's posix_spawnp runs a file that the kernel refuses with ENOEXEC through /bin/sh, and Process.run starts
   // no shell: this searches PATH in the same way and calls posix_spawn, which returns the error.
   static int tz_os_spawn_program(pid_t *child, const char *name, const posix_spawn_file_actions_t *actions, const posix_spawnattr_t *attributes, char *const argv[], char *const environment[]) {
       if (strchr(name, '/') != NULL) return posix_spawn(child, name, actions, attributes, argv, environment);
       const char *directories = getenv("PATH");
       if (directories == NULL) directories = _PATH_DEFPATH;
       size_t name_length = strlen(name);
       char path[PATH_MAX];
       int result = ENOENT;
       for (;;) {
           size_t length = strcspn(directories, ":");
           // An empty element is the working directory.
           const char *directory = length == 0 ? "." : directories;
           size_t directory_length = length == 0 ? 1 : length;
           if (directory_length + name_length + 2 > sizeof path) return ENAMETOOLONG;
           memcpy(path, directory, directory_length);
           path[directory_length] = '/';
           memcpy(path + directory_length + 1, name, name_length + 1);
           int error = posix_spawn(child, path, actions, attributes, argv, environment);
           struct stat found;
           if (error == EACCES) {
               // A directory or a file without execute permission is skipped, and reported when nothing later runs.
               if (stat(path, &found) == 0) result = EACCES;
           } else if (error != ENOENT && error != ENOTDIR && error != ELOOP && error != ENAMETOOLONG) {
               return error;
           }
           if (directories[length] == '\0') return result;
           directories += length + 1;
       }
   }
   ```

   - この関数を macOS 27.2.1 の `posix_spawnp` と比べました。31 個の名前（`/` を含む 16 個と含まない 15 個）と 18 通りの `PATH`（未設定、空、空の要素、存在しないディレクトリ、ディレクトリでない要素、検索権限のないディレクトリ、1,400 バイトの要素など）の 558 組のうち、違ったのは、ヘッダーのないファイルが見つかる 74 組だけです。その 74 組では、`posix_spawnp` が成功し、この関数が `ENOEXEC` を返しました。
   - ヘッダーのないファイルが `PATH` の前のディレクトリにあり、同じ名前の実行できるファイルが後ろにあるときは、探索を続けず `ENOEXEC` を返します。`posix_spawnp` も、最初に見つかったファイルを使い、後ろのファイルは起動しません。
   - ファイルの先頭のバイト列を起動の前に読み、`#!` か Mach-O でなければ拒否する方法は採りません。調べてから起動するまでの間にファイルが置き換わると、`posix_spawnp` が `/bin/sh` を起動します。
   - `argv[0]` は、いまと同じく `Process.run` に渡した名前のままにします。
   - [GE04](GE04-time-unix-and-file-stat-range-checks.md) は `tests/os_runtime.c` で `stat(path, out)` をマクロで差し替えるので、上の `stat` の呼び出しも差し替わります。GE04 が先に入っているときは、`times` の段以外で本物の `stat` を呼ぶことを確かめます。
2. **Linux の分岐（`:1185`）は `posix_spawnp` のままにし、手順 3 のテストを Linux でも実行します。** Linux の CI でテストが失敗したときは、手順 1 の関数を `#if defined(__APPLE__)` の外に出し、`:1185` でも使います。
3. **`tests/os_runtime.c` の `spawn` の段（`:679-750`）の後に、`no_shell` の段を追加します。** この C プログラムは、`tests/os_api.rs` の `a_close_during_a_read_or_write_does_not_reach_another_file` がビルドして実行します。`tests/os.mjs` は macOS の CI で実行されませんが、このテストは `targets.yml` の `darwin-arm64` のジョブで実行されます。
   - 作業ディレクトリ（`path_of` が付けるディレクトリ）に、`headerless`（`: > '<作業ディレクトリ>/made-by-sh'` の 1 行。絶対パスで書きます）、`empty`（0 バイト）、`headed`（`#!/bin/sh` と `printf '[%s]' "$@"`）を 0755 で作り、`tsuzuri_os_spawn` に引数 `a b` と `$HOME` を渡して起動します。
   - 名前は、作業ディレクトリを付けたパスと、`PATH` をそのディレクトリだけにしたときの `/` を含まない名前の 2 通りで渡します。`PATH` は段の終わりに元へ戻します。
   - `headerless` と `empty` は `tz_os_status(TZ_OS_OTHER, ENOEXEC)`、`headed` は 0 で標準出力が `[a b][$HOME]`、作業ディレクトリに `made-by-sh` がないことを確認します。シェルが動いたときに、`PATH` に関係なくファイルができるように、`touch` ではなく `: >` を使います。
   - `made-by-sh` を相対パスで書いてはいけません。子プロセスのカレントディレクトリはテストを起動したディレクトリ（リポジトリのルート）なので、修正前の実行で失敗したときのファイルがそこに残り、修正後の実行も `made-by-sh` の確認で失敗します。
   - この段を macOS で試作しました。いまの `os.c` では `headerless` の行で失敗し（状態が 0）、手順 1 の `os.c` では、既存の `spawn` の段を含むすべての段が通りました。
4. **`tests/os.mjs` の 21 節（`:1960-2072`）に、利用者から見える結果を足します。**
   - `plain.txt` を作る行（`:2048-2049`）の後で、`headerless` と `headed` を 0755 で作り、`run_say "./plain.txt" [] nothing`（`:2023`）の次に 2 つの `run_say` を足します。期待値は、`message("other", errno.ENOEXEC)` と `code=0 signal=0 out=[[a b][$HOME]] err=[]` です。
   - `tests/os.mjs` を POSIX で実行する CI のジョブは Linux だけなので、macOS では手元で実行します。いまのコンパイラでは、macOS 27.2.1（Arm64）で全体が通ります。
5. **文書を直し、`node scripts/gen-docs.mjs` で `docs/language.md` と `docs/architecture.md` を作り直します。**
   - `docs/language/02-io-trap-debug-test.md` 198〜199 行目と `std/Process.tz` の文書コメントに、「macOS と Linux では、実行権限があっても、OS が実行できる形式でなく `#!` の行もないファイルは、シェルに渡さずに `Other`（`ENOEXEC`、code 8）を返す。シェルで実行するときは `Process.run "/bin/sh" ["./script"] []` と書く」を足します。
   - OS を限定するのは、Windows の `code` が `ENOEXEC` ではなく Win32 のエラーコードだからです。`src/runtime/os-windows.h:1626` の `CreateProcessW` が失敗すると、`GetLastError()` の値が `tz_os_win_error`（`:39`）で `code` に入ります。Windows の動作はこのチケットで変えません。
   - `docs/architecture/02-build-cache-and-platform.md` 478 行目の「`posix_spawnp` を直接用いて」を、macOS は `PATH` の探索と `posix_spawn`、Linux は `posix_spawnp` を使う説明に直し、macOS で `posix_spawnp` を使わない理由を書きます。
   - `tsuzuri-docs` の `docs/stdlib/sys/process.md` 57 行目（POSIX のプログラム探索）にも、同じ動作を足します。

## 受け入れ条件

- [ ] 再現プログラムの出力が、macOS の `-O0`・`-O3`・`-O0 --backend fast` で「期待する出力」の列と一致し、`made-by-sh` ができない。
- [ ] `headerless` と `empty` を、`PATH` に置いて `/` を含まない名前で起動したときも `other (os error 8)` になる。
- [ ] `tests/os_runtime.c` の `no_shell` の段が、修正前の `src/runtime/os.c` で失敗し（macOS）、修正後に `cargo nextest run --locked --test suite_stdlib os_api` で通る（macOS と Linux）。
- [ ] 同じ実行で `spawn` の段が通る。標準入出力を閉じた状態で起動しても、子プロセスが受け取る記述子は 0・1・2 だけになる（G98）。
- [ ] `node tests/os.mjs target/debug/tsuzuri` が macOS と Linux で通る。存在しない名前の `not found` と、0644 のファイルの `permission denied` も変わらない。
- [ ] `Process.run "/bin/sh" ["./headerless", "a b", "$HOME"] []` の標準出力が、いまと同じ `[./headerless][a b][$HOME]` になる。
- [ ] `node scripts/gen-docs.mjs --check` と `sh scripts/check-runtime-includes.sh` が通る。

## 対象外

- 重なった `Process.run` の SIGPIPE の設定と、Linux でパイプの端が別の子プロセスに渡る不具合（[GC98](_completed/GC98-process-run-overlap-sigpipe-and-inherited-pipe.md)）。
- 読み手が閉じたパイプへの `File` の書き込みでプロセスが終わる不具合（[GC99](_completed/GC99-file-write-to-broken-pipe-ends-process-by-sigpipe.md)）、割り込まれた OS 呼び出しの再試行（[GC15](GC15-os-interrupted-reaches-the-caller.md)）、閉じた標準ストリームの番号の再利用（[GD02](_completed/GD02-closed-std-descriptor-reused-by-opened-file.md)）。どれも `src/runtime/os.c` の別の関数を直します。
- `#!` の行が指すインタープリターがシェルである場合。利用者がファイルの中でシェルを指定しているので、いまの動作のままにします。
- Windows の `.bat`・`.cmd` の拒否（[W11](_completed/W11-windows-os-api.md) で実装済み）。
