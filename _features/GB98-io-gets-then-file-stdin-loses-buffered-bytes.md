# GB98: `IO.gets` の後に `File.stdin ()` から読むと、行と一緒に届いた続きのバイトが読めず、終端と報告されるか、入力を待ち続ける

| 項目 | 内容 |
| --- | --- |
| ID | GB98 |
| 分類 | 不具合（標準入出力。同じ標準入力を読む 2 つの API の片方だけが先読みバッファを持つ） |
| 優先度 | P2（ヘッダーの行と、その後のバイナリの本文を読む普通のプログラムで、入力が黙って欠ける。1 つのプログラムで 2 つの API を混ぜたときだけ起き、文書に注意がない） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | E27・PR32・E24 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルを作るための調査で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。起票のときは、修正を試していない。2026-12-24 に、既定案を性能を優先する案へ替え、HEAD `f9bf9498` の複製に当てて試した（D-75）） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。実行ファイルと WASI で、`IO.gets` と `File.stdin ()` が 1 つの先読みバッファを共有する。`IO.gets` は行をまとめて写すので今より速くなり、`File.read` の経路は変わらない。共有できない場合は仕様に書く |
| 影響 | `IO.gets`・`IO.try_gets` と、`File.read`・`File.read_into`・`BufIo.reader` に渡した `File.stdin ()` の組み合わせ。native のすべての最適化レベル、`--backend fast`、`--wasm-host wasi` |
| 主な影響ファイル | `src/runtime/io.c`（`tz_io_read_line_inner`）, `src/runtime/os.c`（`tz_os_handle_file`、`tz_os_read_into_file`）, `src/runtime/os-windows.h`, `src/runtime/os-wasi.c`, `src/driver.rs`（`native_c_source`）, `tests/os.mjs`, `docs/language/02-io-trap-debug-test.md`, `docs/architecture/02-build-cache-and-platform.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）。1 行目に本文の長さ、その後に本文が来る入力を読みます。

```text
def main :: unit -> i32 = \() ->
    let! header = IO.gets () // 本文の長さ
    let! body = File.read (File.stdin ()) (Parse.parse (ref (Maybe.get header)) |> Maybe.get)
    do! IO.puts $"body: {Result.get body}"
    let! rest = IO.gets ()
    do! IO.puts $"rest: {rest}"
    0
```

- 実際の結果: 同じ 5 バイトの入力で、書き手のタイミングによって結果が変わります。native の `-O0`・`-O3`・`--backend fast` と、`--wasm-host wasi` の `-O0`・`-O3`（Node.js の `node:wasi`）で同じです。Linux と Windows では確かめていません。

```text
$ tsuzuri build Main.tz -o app
$ printf '3\nabc' | ./app
body: []
rest: Some "abc"
$ (printf '3\n'; sleep 0.5; printf 'abc') | ./app
body: [97, 98, 99]
rest: None
```

| 入力 | 結果 |
| --- | --- |
| `3\nabc` を 1 回で書き、パイプを閉じない（相手が応答を待つ） | `File.read` が、届いているはずの本文を待ち続ける |
| `10\n` の後に 6,000 バイトが続くファイル | `body` に、本文の先頭ではなく、ファイルの 4,097 バイト目から後のデータが入る |

- 期待する結果と根拠: どの入力でも、`body` は 1 行目の直後のバイトから始まるはずです。`docs/language/02-io-trap-debug-test.md` は次のように書いていて、2 つを混ぜたときの制限は、仕様にも `tsuzuri-docs` にもありません。
  - 「IO と標準入出力」: 「`IO.gets : unit -> IO<Maybe<string>>` は標準入力（stdin）からの 1 行読み込みを担当し」
  - 「File.Handle」: 「空配列が返却された場合はファイルの終端（EOF）を意味します」。実際には、空配列の後の `IO.gets` がまだ `abc` を返します。
- 原因（行番号は HEAD `53d32133` のもの）: `IO.gets` は `src/runtime/io.c` の 112 行の `getc_unlocked(stdin)` で読みます。C のストリームは、1 行より多くのバイトを記述子 0 から取り、自分のバッファに持ちます。`File.stdin ()` の `File.read` と `File.read_into` は、`src/runtime/os.c` の 865 行と 921 行の `read` で記述子 0 を直接読み、そのバッファを見ません。`src/runtime/os-wasi.c` でも、`IO.gets` は `tz_input`（904〜923 行）に 4,096 バイトまで先読みし、`tsuzuri_os_handle`（840 行）と `tsuzuri_os_read_into`（870 行）は `fd_read` を直接呼びます。
- 見つけ方: 標準入力を読む経路をソースで調べ、実行して確かめました。モデルは使っていません。

## 決定事項

- **D1**（既定案）: 実行ファイルと WASI では、2 つの API が 1 つの先読みバッファを共有する。ホストの C に組み込むオブジェクトと共有ライブラリ、ほかの C が `stdin` を読むことがある実行ファイルでは今のままにし、混ぜて使えないことを仕様に書く。入力が黙って欠けることと、応答を待ち続けることが、プログラムを変えずになくなる。バッファから行を取るときは、1 バイトずつではなく `memchr` で改行を探してまとめて写す。`File.read` は、標準入力のハンドルでバッファに残りがあるときだけバッファを見て、それ以外は今と同じく利用者の領域へ直接 `read` する。
  `IO.gets` の命令数は、短い行で 13 %、300 バイトの行で 79 % 減り、`File.read` では変わらない（macOS arm64。数は「進め方」6）。
- 採らない案: 自分のバッファから 1 バイトずつ取る（以前の案）。誤りは同じく直るが、300 バイトの行の命令数は 4 % しか減らない。
- **D2**: 実装は変えず、「`IO.gets` と `File.stdin ()` を 1 つのプログラムで混ぜない。行とバイナリが混ざる入力は、`BufIo.reader (File.stdin ())` の `read_line` と `read_exact` で読む」と仕様に書く。変更は小さいが、今あるプログラムの誤りは残る。

オブジェクトで共有しないのは、ホストの C が同じ `FILE*` を読むからです。`tests/io.mjs` の PR32 のハーネスは、`IO.gets` の後の `fgetc(stdin)` が行の直後のバイトを返すことを確かめています。C の標準には、`FILE*` のバッファに残ったバイト数を調べる方法がありません。

## 進め方

1. WASI を直します。`tsuzuri_os_handle` の読み込みと `tsuzuri_os_read_into` で、ハンドルが `TZ_OS_HANDLE_STDIN` で `tz_input` に残りがあれば、残りから要求の長さまでを返します（短い読み込みは仕様が許しています）。残りがなければ、今と同じく `fd_read` を呼びます。
2. native では、実行ファイル（`Emit::Executable`）で `os.c` と `io.c` の両方を含む単位だけ、`driver.rs` の `native_c_source` が `TZ_SHARED_STDIN` を定義します。`io.c` だけの単位は、事前ビルドのランタイムと本文を一致させるため変えません（`File.stdin ()` を読むプログラムは、必ず `os.c` を含みます）。ほかの C が `stdin` を読むことがある実行ファイルでは定義しません。これは、オブジェクトかライブラリをリンクするとき（PM17 の `no_blocking_hooks`（5698〜5703 行）と同じ条件）と、利用者のモジュールの `extern` の関数が最終の IR に残るときです。後者は、リンクする入力がなくても起きます。`extern "getchar" def getchar :: unit -> i32` は libc の関数をそのまま呼び、今は `IO.gets` の後の `getchar ()` が行の直後のバイトを返します。
   - `os.c` に、記述子 0 の先読みバッファを静的な領域に置きます。大きさは 16,384 バイトです（C のストリームのバッファは、macOS では、ファイルで 4,096 バイト、パイプで 16,384 バイト）。残りのバイト数は atomic の変数に持ち、ロックは `flockfile(stdin)` を使います（Windows は `_lock_file`）。新しい mutex は作りません。
   - `File.read`・`File.read_into` は、ハンドルが `TZ_OS_HANDLE_STDIN` で、残りが 0 でないときだけ、手順 1 と同じくバッファの残りを先に返します（`tz_os_read_into_file` は今はハンドルを受け取らないので、引数を足します）。それ以外は、ロックもコピーもせずに、今の `read` へ進みます。大きい読み込みもバッファを通しません。
   - `io.c` の `tz_io_read_line_inner` は、`TZ_SHARED_STDIN` のとき、1 行につき 1 回だけロックを取り、このバッファから行をまとめて取ります。`memchr` で改行を探し、そこまで（なければ残りの全部）を `memcpy` で、スタックの 1,024 バイトの領域に写します。入りきらなければ、GD01 の規則（ロックの中では `malloc`）で広げます。バッファが空なら、残りを 0 にしてから `read(0, …)`（Windows は `ReadFile`）で満たします。先に 0 にするのは、`IO.gets` が入力を待つ間に、ほかのスレッドの `File.read` をロックで待たせないためです。
   - `EINTR` では再試行し、失敗の状態値（2 か 3）と、改行の前の `\r` を除く動作は、今と同じにします。C のストリームは終端に達したことを覚えるので、今は、端末で終端を入力すると、その後の `IO.gets` も入力を待たずに `None` を返します。この動作を保つため、`IO.gets` が終端を読んだことを変数に残し、その後の `IO.gets` は `read` を呼ばずに終端を返します。
   - `File.read` は、バッファの残りを写す間だけロックを持ちます。ロックを取った後で残りがなければ、ロックを放してから `read` を呼びます。
3. `tests/os.mjs` の標準ストリームの節（2285 行から）に、再現プログラムと、上の表の 2 つの入力を、native と WASI の `-O0`・`-O3` で足します。
4. 仕様の「File.Handle」に、共有する範囲と、共有しない出力（オブジェクト、共有ライブラリ、C をリンクするか `extern` の関数を呼ぶ実行ファイル）では混ぜて使えないことを書きます。「標準入出力」のアーキテクチャの説明と、`tsuzuri-docs` の `io.md`・`file.md` も直し、`node scripts/gen-docs.mjs` を実行します。
5. GD01 と GB95 も `tz_io_read_line_inner` を変えるので、この 2 つを先にマージします。
6. 性能（macOS arm64、`-O3`。手順 2 の `os.c` と `io.c` を変えた複製で測った。左の数は利用者の CPU 時間（秒）、右の数は命令数（G））:

| プログラム | 今 | この案 |
| --- | --- | --- |
| `IO.gets` で短い行を 5,000,000 行（ファイル） | 0.30、4.937 | 0.25、4.319 |
| `IO.gets` で短い行を 5,000,000 行（パイプ） | 0.30、4.868 | 0.26、4.314 |
| `IO.gets` で 300 バイトの行を 1,000,000 行 | 0.72、7.253 | 0.07、1.553 |
| `IO.gets` で 5 MB の行を 20 行 | 0.23、2.316 | 0.02、0.458 |

   - `File.stdin ()` から 400 MiB を読む命令数は、4 KiB ずつの `File.read_into` で 0.5856 G から 0.5858 G、`File.read` で 0.6515 G から 0.6521 G です（1 回につき 2〜6 命令。ハンドルと残りを調べる分）。1 MiB ずつでは同じです。
   - 使うメモリーは同じ（最大 RSS 1.4〜1.5 MiB）で、実行ファイルは 72,664 バイトから 72,680 バイトです（同じ 16 KiB のページに収まる）。
   - 複製では、「現状」の入力のすべて、疑似端末の終端、8 つのタスクが `IO.gets` と `File.read_into` を混ぜる場合が正しく動き、`tests/io.mjs` と `tests/os.mjs` が通りました。手順 1 の WASI、`driver.rs` が `TZ_SHARED_STDIN` を定義する条件、Linux、Windows は試していません。

## 受け入れ条件

- [ ] `printf '3\nabc' | ./app` と、2 回に分けて書く入力の両方で、`body: [97, 98, 99]` と `rest: None` が出力される（native の `-O0`・`-O3`・`--backend fast`、WASI の `-O0`・`-O3`）。
- [ ] `3\nabc` を 1 回で書いてパイプを開いたままにすると、パイプを閉じる前に `body: [97, 98, 99]` が出力される。
- [ ] `10\n` の後に 6,000 バイトが続くファイルで、`body` が本文の最初の 10 バイトになる。
- [ ] `--emit object` をリンクした C のホストで、`IO.gets` を呼ぶ `export def` の後の `fgetc(stdin)` が、今と同じく行の直後のバイトを返す。
- [ ] `IO.gets` の後に `extern "getchar"` の関数を呼ぶ実行ファイルが、入力 `a\nZbc` で、今と同じく `Some "a"` と `90`（`Z`）を返す。
- [ ] 端末（疑似端末）で終端を 1 回入力した後の 2 回目の `IO.gets` が、今と同じく、次の入力を待たずに `None` を返す（native）。
- [ ] `IO.gets` で 300 バイトの行を 1,000,000 行読むプログラムと、短い行を 5,000,000 行読むプログラムの命令数（macOS は `/usr/bin/time -l`、Linux は `perf stat`）が、修正前を超えない。`File.stdin ()` から 1 MiB ずつ `File.read` するプログラムの命令数の増加は、1 回の呼び出しにつき 10 以下である。
- [ ] `node tests/io.mjs target/debug/tsuzuri` と `node tests/os.mjs target/debug/tsuzuri` が通る。

## 対象外

- `BufIo.reader (File.stdin ())` が先読みしたバイトを、その後の `IO.gets` が読めないこと。`BufReader` のバッファは利用者の値で、`tsuzuri-docs` の `buf-io.md` が下位ストリームを直接読むときの注意を書いている。
- `Net.send_file` に渡した標準入力。
