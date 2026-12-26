# GD02: 標準入出力を閉じて起動したプログラムで、`IO.puts` などの出力が最初に開いたファイルかソケットへ書かれ、`IO.gets` がそのファイルの中身を入力として返す

| 項目 | 内容 |
| --- | --- |
| ID | GD02 |
| 分類 | 不具合（データの混入。閉じた標準ストリームの記述子の番号を、別のファイルが受け取る） |
| 優先度 | P1（ログの 1 行がデータファイルか通信相手へ書かれ、結果は成功になる。標準入出力を閉じてプログラムを起動する環境だけで起きる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 関連 | W08・E27・W32・M19・G98・PM17 |
| 親 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 状態 | done |
| 起票 | 2026-12-23（ランタイムが記述子を作る場所を調べて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正は、ソースの複製に当てて試した。下のすべての形が直り、`tests/io.mjs`・`tests/os.mjs`・`tests/net.mjs` と `os_api::` のテストが通った。Linux とリポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様のとおりに `IO.Unavailable` を返す修正で、言語の意味も文書の約束も変えない） |
| 影響 | 標準ファイルディスクリプタ 0〜2 のどれかを閉じて起動した、POSIX のネイティブの実行ファイル。最適化レベルとバックエンドによらない。Linux も同じソースを通る（実行していない）。Windows は記述子ではなくハンドルを使うので、この形では起きない |
| 主な影響ファイル | `src/runtime/std-reserve.c`（新規）, `src/runtime/io.c`（`tz_io_absent`）, `src/runtime/os.c`（`tz_os_handle_file`、`tz_os_write_slice_file`）, `src/driver.rs`（`native_c_source`）, `tests/io.mjs`, `tests/net.mjs`, `docs/architecture/02-build-cache-and-platform.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def main :: unit -> i32 = \() ->
    let! opened = File.open "data.txt" File.Write
    let file = Result.get opened
    let! logged = IO.try_puts "log: started"
    let! _ = File.write file (Utf8String.to_bytes u8"DATA\n")
    let! _ = File.close file
    do! IO.eputs (match logged with
        | Result.Ok _ -> "logged"
        | Result.Error IO.Unavailable -> "no standard output"
        | Result.Error _ -> "failed")
    0
```

- 実際の結果: 標準出力を閉じて起動すると、`IO.try_puts` は成功を返し、ログの行が `data.txt` に入ります。`-O0`・`-O3`・`--backend fast` で同じです。`tsuzuri run` は、閉じた標準ストリームに `/dev/null` を割り当ててからプログラムを起動するので、`build` した実行ファイルを直接起動します。

```text
$ tsuzuri build Main.tz -o app
$ ./app >&-; cat data.txt
logged
log: started
DATA
```

- 期待する結果: `no standard output` を出力し、`data.txt` の中身は `DATA` だけになります。根拠は `docs/language/02-io-trap-debug-test.md` の次の文です。
  - 「IO と標準入出力」: 「標準ハンドルを持たずに起動されたプロセス（中略）POSIX で標準ファイルディスクリプタ 0〜2 が閉じているとき）では、`try_` 版の API は `IO.Unavailable` を返し、`try_` の付かない API はトラップします」
  - 「File.Handle」: 「標準ハンドルが不在（Windows GUI サブシステムや POSIX で fd 0〜2 が閉じている場合）のときは読み書き時に `Os.Error` を返します。」

- 原因（行番号は HEAD `53d32133` のもの）: POSIX の `open` は、空いている最小の番号を返します。記述子 1 が閉じていると、`src/runtime/os.c` の `tz_os_open`（229〜234 行）が最初に開いたファイルが 1 になります。`src/runtime/io.c` は、`stdout` を通していつも 1 へ書くので、出力はこのファイルに入ります。標準ストリームがあるかどうかを調べる `tz_io_absent`（42〜53 行）は、書き込みが失敗した後にだけ呼ばれ、起動時ではなくそのときの記述子を見ます。起動時に閉じていたことは、どこにも記録されません。

- 同じ原因のほかの形（すべて macOS で実行して確かめました）:

| 起動のしかた | プログラム | 結果 |
| --- | --- | --- |
| `<&-` | `File.open "secret.txt" File.Read` の後の `IO.try_gets ()` | `secret.txt` の 1 行目が、標準入力の行として返る |
| `2>&-` | `File.open "data.txt" File.Write` の後の `Debug.print "debug"` と `IO.try_eputs "warning"` | 2 行とも `data.txt` に入り、`IO.try_eputs` は成功を返す |
| `>&-` | `File.open "data.txt" File.Write` の後の `File.write_slice (File.stdout ())` | 成功を返し、書いたバイト列が `data.txt` に入る |
| `>&-` | `Net.connect` の後の `IO.try_puts "log: started"` と、`HELLO` の `Net.write` | 通信相手が `log: started` と `HELLO` の 2 行を受け取る |
| `>&-` | `IO.try_puts "log: started"` の**後**の `File.open` と `File.write`。ファイルは閉じない | `IO.try_puts` は失敗を返すが、終了時に stdio が残りの文字列を 1 へ書き、`data.txt` に `log: started` が入る |

  `Process.run` のパイプも同じです。`<&- >&-` で起動すると、子プロセスの標準入力へ書くパイプが 1 になります。子プロセスが 300,000 バイトの入力を読む前に別の tzroutine が `IO.try_puts` を呼ぶと、`IO.Unavailable` ではなく `IO.WriteFailed` になりました（パイプに空きがあれば、子プロセスの入力に混ざる【推定】）。受け付けたソケットと `Net` の通知用のパイプも、番号を指定せずに作ります【推定: 同じ混入が起きる。実行していない】。

- 見つけ方: 記述子の番号の表だけの問題なので、モデルは作っていません。ランタイムが記述子を作る場所を全部調べ、0〜2 を避けているものがないことを確かめました。`tests/io.mjs` の 429〜462 行は `>&-`・`<&-`・`2>&-` を試していますが、呼び出しの前に何も開いていません。

## 進め方

1. 実行ファイルの起動時に、閉じている 0〜2 を埋めて、番号をほかのファイルに渡さないようにします。`src/runtime/std-reserve.c`（新規）に、`main` より前に実行される関数を書きます。書き込み用の番号は読み取り専用で、読み取り用の番号は書き込み専用で開くので、`read` と `write` は、閉じているときと同じ `EBADF` で失敗します。

```c
// 先頭に、`io.c` の先頭（1〜6 行）と同じ機能マクロを書く
#include <errno.h>
#include <fcntl.h>
#include <unistd.h>
#define TZ_STD_RESERVE    // `io.c` と `os.c` は、これがあるときだけ `tz_std_absent` を読む
static int tz_std_absent; // ビット n: 番号 n は、起動時に閉じていた

__attribute__((constructor)) static void tz_std_reserve(void) {
    for (int fd = 0; fd <= 2; fd++) {
        if (fcntl(fd, F_GETFD) != -1 || errno != EBADF) continue;
        int taken = open("/dev/null", (fd == 0 ? O_WRONLY : O_RDONLY) | O_CLOEXEC);
        if (taken == fd) tz_std_absent |= 1 << fd;
        else if (taken >= 0) close(taken);
    }
}
```

   - `src/driver.rs` の `native_c_source`（9230 行）で、`os.c`・`net.c`・`gpu.c`・`tzroutine.c` のどれかを含む単位の**先頭**に足します（`gpu.c` は、GPU のドライバーのライブラリが記述子を開くため【推定】）。ランタイムの部品は 1 つの翻訳単位なので、後ろの `io.c` と `os.c` から変数が見えます。対象は、POSIX の実行ファイル（`Emit::Executable`）だけです。オブジェクトと共有ライブラリでは、記述子 0〜2 はホストのものなので、足しません。`io.c` と `cpu.c` だけの単位は、事前ビルドのランタイムと本文を一致させるため、足しません（この単位は記述子を作りません）。
   - 変数を、`tsuzuri_blocking_enter_hook` のような `weak` の変数にして `io.c` と `os.c` の両方に定義してはいけません。macOS では `__DATA,__data` ができ、`IO.puts` だけの実行ファイルが 33,736 バイトから 50,280 バイトになって、`tests/size.mjs` の 326〜332 行（35,000 バイト以下で、`__data` がない）が失敗します。
   - 起動時に増えるのは、`fcntl` 3 回です。`/dev/null` を開けないときは、番号が空いたままになり、今と同じ動作をします。
   - macOS のトラップの報告（M19）は、記述子 2 が閉じているか `/dev/null` のときに `os_log` へ送られるので、2 を埋めても変わりません。
   - `O_CLOEXEC` を付けるので、`extern` の C が起動した子プロセスは、今と同じく閉じた記述子を受け取ります。`Process.run` は、子プロセスの 0〜2 をいつもパイプにします。
2. 「標準ストリームがない」の判定に、`tz_std_absent` を足します。どちらも `#if defined(TZ_STD_RESERVE)` で囲むので、`tsuzuri test` が別々にコンパイルする `io.c` と `os.c`、オブジェクト、共有ライブラリの動作は変わりません。
   - `src/runtime/io.c` の `tz_io_absent`: このビットが立っていれば 1 を返します。
   - `src/runtime/os.c` の `tz_os_handle_file`（883・889 行）と `tz_os_write_slice_file`（976 行）: 空の書き込みと `File.flush` の判定で、`fcntl(…, F_GETFD) < 0` の代わりに、このビットか `fcntl` の失敗を見て `EBADF` を返します。埋めた番号への `fcntl` は成功するので、変えないと、この 2 つは失敗から成功に変わります。
3. 採らない方法: 記述子を作るたびに `F_DUPFD_CLOEXEC` で 3 以上へ移す方法は、`os.c`・`net.c`・`tzroutine.c` の 10 か所以上の変更が要り、作ってから移すまでの間にほかのスレッドが 1 へ書く区間が残ります。
4. `tests/io.mjs` の W08 の節（429 行から）に、再現プログラムと、上の表の 1〜3・5 行目を足します。`tests/net.mjs` に 4 行目を足します。
5. `docs/architecture/02-build-cache-and-platform.md` の「標準入出力」に、起動時に番号を埋めることと、`tz_std_absent` の意味を書き、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

## 受け入れ条件

- [x] 再現プログラムを `./app >&-` で起動すると、`-O0`・`-O3`・`--backend fast` のどれでも、`no standard output` を出力し、`data.txt` の中身が `DATA` だけになる。`./app` では、今と同じく `log: started` と `logged` を出力する。
- [x] 表の 5 つの形で、`IO.try_gets`・`IO.try_eputs`・`IO.try_puts` が `IO.Unavailable` を、`File.write_slice (File.stdout ())` が `other (os error 9)` を返し、ファイルと通信相手には、プログラムが `File.write` と `Net.write` で書いたものだけが届く（2 行目の `Debug.print` は、標準エラー出力がないときの今の動作と同じく、トラップする。`IO.try_eputs` は、`Debug.print` を消して確かめる）。
- [x] `>&-` と `<&-` で起動したプログラムで、`File.write_slice (File.stdout ())`（空のスライスと 1 バイト）、`File.flush (File.stdout ())`、`File.read (File.stdin ()) 10` が、今と同じく `other (os error 9)` を返す（先に何も開いていないとき）。
- [x] `tsuzuri build Main.tz --emit object` のオブジェクトに `tz_std_reserve` がない。
- [x] macOS arm64 で、`node tests/size.mjs target/debug/tsuzuri` の PM17 と PM22 の検査が通る（`IO.puts` だけの実行ファイルが大きくならず、`__DATA,__data` ができない）。
- [x] `node tests/io.mjs target/debug/tsuzuri`、`node tests/os.mjs target/debug/tsuzuri`、`node tests/net.mjs target/debug/tsuzuri`、`sh scripts/check-runtime-includes.sh` が通る（`net.mjs` は `portable` を実行）。

## 実装と検証（2026-12-25）

- 実装した内容:
  - `src/runtime/std-reserve.c`（新規）: POSIX の実行ファイルで `main` より前に実行される `__attribute__((constructor)) tz_std_reserve` を定義し、起動時に閉じている記述子 0〜2 を `/dev/null`（0 は `O_WRONLY`、1・2 は `O_RDONLY`、すべて `O_CLOEXEC`）で埋めて `tz_std_absent` に記録する（`#define TZ_STD_RESERVE`）。
  - `src/driver.rs`: `native_c_source` で、`!cfg.platform.windows() && cfg.options.emit == Emit::Executable` かつ `os.c`・`net.c`・`gpu.c`・`tzroutine.c` のいずれかを含む翻訳単位の先頭に `src/runtime/std-reserve.c` を挿入する（オブジェクト・共有ライブラリ・`io.c`/`cpu.c` のみの単位は対象外）。
  - `src/runtime/io.c`: `tz_io_absent` で `TZ_STD_RESERVE` 定義時に `tz_std_absent` のビットを確認する。
  - `src/runtime/io.c`（GD01 で混入した PM22 回帰の同時修正）: `TZ_NO_BLOCKING_HOOKS` 定義かつ `TSUZURI_TRAP_HOOKS_DEFINED` 未定義の単独実行ファイルでは弱シンボル `tsuzuri_trap_hooks` の定義を省き（`TZ_IO_ALLOCATE` が `tsuzuri_alloc` を直接呼ぶ）、Mach-O の `__DATA,__data` 発生を防いだ。
  - `src/runtime/os.c`: `tz_os_std_absent` を追加し、`tz_os_handle_file`（空書き込み・`File.flush`）と `tz_os_write_slice_file`（空書き込み）の 3 か所で `TZ_STD_RESERVE` 定義時に `tz_std_absent` を確認して `EBADF` を返す。
  - `tests/io.mjs`: W08 の非 Windows 節に、再現プログラム、`--emit object` に `tz_std_reserve` がないことの確認、表の 1〜3・5 行目（`Debug.print` のトラップを含む）、および何も開く前の空書き込み・1 バイト書き込み・`File.flush`・`File.read` の `other (os error 9)` を `-O0`・`-O3` で追加した。
  - `tests/net.mjs`: `portable` 節の非 Windows 経路に、表の 4 行目（`>&-` で `Net.connect` 後に `IO.try_puts` と `Net.write`）を追加した。
  - `docs/architecture/02-build-cache-and-platform.md`: 「標準入出力」に `std-reserve.c` と `tz_std_absent` の説明を追加した（`docs/architecture.md` の再生成はバッチトレイン統合時に実施）。
- 変更前再現（HEAD `3c36db79`、macOS arm64）:
  - `./app >&-`: `logged` を出力し、`data.txt` に `log: started` と `DATA` が混入。
- 変更後検証（macOS arm64）:
  - 再現プログラム（`-O0`・`-O3`・`--backend fast`）: `>&-` で `no standard output` かつ `data.txt` が `DATA` のみ、通常起動で `log: started` / `logged`。
  - `sh scripts/check-runtime-includes.sh`: `runtime includes are tracked: 73 files`。
  - `cargo fmt --all -- --check` / `cargo clippy --locked --workspace --lib --bins -- -D warnings`: 通過。
  - `node tests/size.mjs target/debug/tsuzuri`: PM17・PM22 を含め全通過（`io -O3` の `__DATA,__data` 解消を確認）。
  - `node tests/os.mjs target/debug/tsuzuri`: 通過。
  - `node tests/io.mjs target/debug/tsuzuri`: 通過（`-O0`・`-O3` の GD02 予約検証・PR32/GD01 ハーネス・ASan/UBSan すべて通過）。
  - `node tests/net.mjs target/debug/tsuzuri portable`: 通過（GD02 `Net.connect` 検証を含む）。
- `tsuzuri-docs` 同期: 不要（既存の `docs/language/02-io-trap-debug-test.md` の記載どおり）。
- 変更したファイル: `src/runtime/std-reserve.c`, `src/driver.rs`, `src/runtime/io.c`, `src/runtime/os.c`, `tests/io.mjs`, `tests/net.mjs`, `docs/architecture/02-build-cache-and-platform.md`, `_features/_completed/GD02-closed-std-descriptor-reused-by-opened-file.md`。

## 対象外

- ホストのプログラムに組み込んだオブジェクトと共有ライブラリ。記述子 0〜2 の管理はホストが決める。
- `os.c`・`net.c`・`tzroutine.c` を使わないプログラムで、`extern` の C の関数が開いたファイルが 0〜2 になること。
