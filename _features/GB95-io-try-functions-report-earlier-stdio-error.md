# GB95: `IO.try_puts` が一度失敗すると、その後は書き込めても `WriteFailed` を返し続け、`IO.try_gets` が一度失敗すると、入力の終端が `None` にならず `ReadFailed` のままになる

| 項目 | 内容 |
| --- | --- |
| ID | GB95 |
| 分類 | 不具合（標準入出力。前の呼び出しのエラーを、今の呼び出しの結果として返す） |
| 優先度 | P2（標準ストリームに一時的なエラーが起き、`try_` 版で処理を続けるプログラムだけで起きる。`WriteFailed` を見て書き直すと同じ行が重複し、`None` まで読むループは終わらない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | W08・PR32・PM24 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（仕様どおりの結果を返す修正で、文書の約束を変えない） |
| 影響 | `IO.try_print`・`IO.try_puts`・`IO.try_eprint`・`IO.try_eputs`・`IO.try_gets`。native のすべての最適化レベルと `--backend fast`。`try_` の付かない関数は、自分の最初のエラーでトラップするほか、前に `try_` 版が失敗していると、書き込めるときにもトラップする |
| 主な影響ファイル | `src/runtime/io.c`（`tz_io_write_inner`、`tz_io_read_line_inner`）, `tests/io.mjs`, `docs/architecture/02-build-cache-and-platform.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（出力。`out/Main.tz`）:

```text
def said :: Result<unit, IO.Error> -> string = \r -> if Result.is_ok (ref r) then "Ok" else "Error"

def main :: unit -> i32 = \() ->
    let! full = IO.try_puts (String.repeat 100000 "x") // パイプに入りきらない
    do! IO.eputs ("full: " + said full)
    let! _ = Time.msleep 500 // この間に読み手がパイプを空にする
    for n in 1 ..= 3 do
        let! later = IO.try_puts $"line {n}"
        do! IO.eputs ($"line {n}: " + said later)
    let! _ = File.write (File.stdout ()) (Utf8String.to_bytes u8"File.write\n")
    0
```

- 再現プログラム（入力。`in/Main.tz`）:

```text
def said :: Result<Maybe<string>, IO.Error> -> string = \r ->
    match r with
    | Result.Ok (Maybe.Some line) -> $"line {line}"
    | Result.Ok Maybe.None -> "end of input"
    | Result.Error _ -> "Error"

def main :: unit -> i32 = \() ->
    let! early = IO.try_gets () // パイプは空
    do! IO.puts (said early)
    let! _ = Time.msleep 500 // この間に書き手が 2 行を書いて閉じる
    for _ in 1 ..= 5 do
        let! next = IO.try_gets ()
        do! IO.puts (said next)
    0
```

- 一時的なエラーを起こすスクリプト（`drive.py`）。標準出力か標準入力を、ノンブロッキングのパイプにします。最初の呼び出しだけが `EAGAIN` で失敗します。

```python
import os, subprocess, sys
r, w = os.pipe()
if sys.argv[1] == "out":
    os.set_blocking(w, False)
    p = subprocess.Popen([sys.argv[2]], stdout=w, stderr=subprocess.PIPE)
    os.close(w)
    print(p.stderr.readline().decode(), end="")
    with os.fdopen(r, "rb") as pipe:
        received = pipe.read().lstrip(b"x")
    print(p.stderr.read().decode(), end="")
    print("received:", received)
else:
    os.set_blocking(r, False)
    p = subprocess.Popen([sys.argv[2]], stdin=r, stdout=subprocess.PIPE)
    print(p.stdout.readline().decode(), end="")
    os.write(w, b"one\ntwo\n")
    os.close(w)
    print(p.stdout.read().decode(), end="")
```

- 実際の結果: `-O0`・`-O3`・`--backend fast` のどれでも同じです。Linux と Windows では確かめていません。

```text
$ tsuzuri build out/Main.tz -o out/app && python3 drive.py out out/app
full: Error
line 1: Error
line 2: Error
line 3: Error
received: b'File.write\nline 1\nline 2\nline 3\n'
$ tsuzuri build in/Main.tz -o in/app && python3 drive.py in in/app
Error
line one
line two
Error
Error
Error
```

`Error` と報告された 3 行は、プロセスの終了時に、後から書いた `File.write` の行の後ろへ出力されます。標準出力をサイズの上限に達したファイルにし、失敗の後でファイルを空にした場合も、同じ結果になることを確かめました（エラーは `EFBIG`）。

- 期待する結果と根拠: 出力は `full: Error` の後の 3 行が `Ok` で、`line 1`〜`line 3` が `File.write` より前に届くはずです。入力は `line two` の後が `end of input` になるはずです。`docs/language/02-io-trap-debug-test.md` の「IO と標準入出力」は次のように書いています。
  - 「`try_` プレフィックスを持つ各 API は、実行結果を `Result<..., IO.Error>` 型で安全に返却します。」
  - 「標準入力の終端（EOF）に達した場合は `None` を返し」
  - 「出力操作ごとに出力バッファを確実にフラッシュ（flush）します。」

- 原因（行番号は HEAD `53d32133` のもの）: C のストリームのエラー指示子は、`clearerr` を呼ぶまで立ったままです。`src/runtime/io.c` は、これを今の呼び出しの結果として読みます。
  - `tz_io_write_inner` の 207 行（`if (ferror(stream) || written == 0)`）: `fwrite` が成功して文字列がバッファに入っても、前の呼び出しの指示子が立っているので失敗を返し、209 行の `fflush` に進みません。
  - `tz_io_read_line_inner` の 113〜122 行: 終端で `ferror(stdin)` が真なら、読み込みのエラーと判定します。指示子を消すのは `EINTR` のとき（115〜116 行）だけです。
- 同じ原因のほかの形:
  - `out/Main.tz` の `for` のループを `do! IO.puts "plain"` に変えると、パイプは空なのに、`IO.puts` がトラップしてプロセスが終わります（macOS では SIGTRAP）。`plain` は届きません。
  - 標準エラー出力（`try_eprint`・`try_eputs`）と、文字列リテラルや整数を直接書く経路（`src/llvm_io.rs` の `try_emit_direct_output`）も、同じ `tsuzuri_io_write` を呼びます。`--wasm-host wasi` の `src/runtime/os-wasi.c` は stdio を使わないので、この誤りはありません（ソースで確かめました）。
- 見つけ方: 上の 2 つの関数と C のストリームを Lean 4 で書き、「一度失敗すると、その後の出力はすべて失敗を返して何も送らない」「その後の入力は終端を報告しない」ことを、任意の長さの呼び出しの列について証明しました。

## 進め方

1. `tz_io_write_inner` を、`fwrite` を使わない形に変えます。`TZ_IO_LOCK(stream)` を持ったまま、次の順に実行します。
   - ホストの C が `printf` などでバッファに残した文字列を、`fflush(stream)` で先に送ります。失敗したら `clearerr(stream)` を呼び、今と同じ状態値（1 か 2）を返します。
   - `data` を、`fileno(stream)` へ `write`（Windows は `_write`）で直接、全部送るまで繰り返し書きます。`EINTR` では再試行し、ほかのエラーと 0 バイトの書き込みは失敗とします。1 回の長さは、`os.c` の `tz_os_write_fd_all` と同じく上限で区切ります（macOS の `write` は `INT_MAX` を超える長さを `EINVAL` で拒否します）。
   - 状態値を決めてから（`errno` と `tz_io_absent`）、ロックを放します。

   長さ 0 の出力と、閉じた記述子の判定（198〜200 行）は変えません。【推定】失敗した文字列がバッファに残らないので、後の呼び出しや終了時に、失敗と報告した行が送られることもなくなります。
2. 呼び出しの初めに `clearerr` を足すだけの修正は選びません。207 行の誤判定はなくなりますが、`fflush` に失敗した文字列がバッファに残り、次の呼び出しで送られます。残りを捨てる `fpurge`・`__fpurge` は、Windows の UCRT になく、ホストの C が残した文字列も捨てます。
3. `tz_io_read_line_inner` の 109 行のロックの直後に、`if (ferror(stdin)) clearerr(stdin);` を足します。`clearerr` は終端の指示子も消すので、無条件には呼びません（今は、端末で終端を入力すると、その後の `IO.gets` も `None` を返します。終端の指示子を消すと、次の入力を待つようになります【推定】）。
4. `tests/io.mjs` に、PR32 の節（234 行から）と同じ形の C のハーネスを `-O0` と `-O3` で足します（POSIX だけ）。`fcntl(…, O_NONBLOCK)` を設定したパイプを標準出力と標準入力にし、`tsuzuri_io_write` と `tsuzuri_io_read_line` を上の 2 つのプログラムと同じ順に呼んで、状態値と届いたバイト列を確かめます。
5. `docs/architecture/02-build-cache-and-platform.md` の「標準入出力」にある `fwrite` の説明を手順 1 に合わせて直し、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。
6. GD01・GD02・GB98 も `io.c` を変えるので、1 つずつマージします。

## 受け入れ条件

- [ ] `drive.py out` の出力が、`full: Error`、`line 1: Ok`、`line 2: Ok`、`line 3: Ok`、`received: b'line 1\nline 2\nline 3\nFile.write\n'` になる（`-O0`・`-O3`・`--backend fast`）。
- [ ] `drive.py in` の出力が、`Error`、`line one`、`line two` の後、3 行とも `end of input` になる（同じ 3 つの構成）。
- [ ] `out/Main.tz` の `for` のループを `do! IO.puts "plain"` に変えると、プロセスが終了コード 0 で終わり、`received` が `b'plain\nFile.write\n'` になる（同じ 3 つの構成）。
- [ ] ホストの C が `printf("a")`（改行なし、標準出力はパイプ）の後に、`IO.print "b"` を実行する `export def` を呼び、その後に `printf("c")` を呼ぶと、`abc` の順に出力される（stdio のバッファを共有するホストの順序が変わらない）。
- [ ] `node tests/io.mjs target/debug/tsuzuri` が通る（閉じた記述子の `Unavailable` と `WriteFailed` の区別は変わらない）。

## 対象外

- 行の途中でエラーになったとき、すでに読んだ前半が捨てられること（`par` の後に `EAGAIN` が起き、`one` と改行が続くと、`Error` の次の行は `one` になる）。直すには途中の行を次の呼び出しまで持つ場所が要る。
- 一時的なエラーを `IO.Error` で区別すること。
