# GD01: 2 つ以上の tzroutine が `IO.gets` を呼ぶと、1,025 バイトを超える行が途中で切れ、別の行の一部とつながって返る

| 項目 | 内容 |
| --- | --- |
| ID | GD01 |
| 分類 | 不具合（データの混入。1 行を読む途中でロックを放す） |
| 優先度 | P1（標準入力の行を複数の tzroutine で分担する普通のプログラムが、エラーなしに別の行と混ざったデータを受け取る。1,026 バイト以上の行があるときだけ起きる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 関連 | PR32・TZ08 |
| 親 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。どの長さでも行が混ざらなくなり、期待値を直した `tests/io.mjs` が通った。最後の確保が失敗したときの後始末は、`main` の `5ff7a166` の `io.c` に当て、C のハーネスで確かめた。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様のとおりに 1 行を返す修正で、言語の意味も文書の約束も変えない） |
| 影響 | `IO.gets` と `IO.try_gets` を 2 つ以上のスレッドから同時に呼ぶネイティブのプログラム。最適化レベルとバックエンドによらない。Linux と Windows も同じ行を通る（実行していない）。WebAssembly は別の実装で、1 行の読み取りの途中でほかの tzroutine に切り替わらないので、起きない（ソースを読んで確かめた） |
| 主な影響ファイル | `src/runtime/io.c`（`tz_io_read_line_inner`）, `tests/io.mjs`, `docs/architecture/02-build-cache-and-platform.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）。4 つの tzroutine が、標準入力の行を分担して読みます。入力のどの行も 1 種類の文字だけなので、2 種類以上の文字がある行は、別の行と混ざった行です。

```text
// (行の数, 混ざった行の数)
def worker :: ref i64 -> i64 -> (i64 * i64) = \_shared _ ->
    let mut lines = 0
    let mut mixed = 0
    let mut more = true
    while more do
        let! next = IO.gets ()
        match next with
        | Maybe.None -> more = false
        | Maybe.Some line ->
            let mut same = true
            for i in 0 ..< line.length do
                if line[i] != line[0] then same = false
            lines += 1
            if not same then mixed += 1
    (lines, mixed)

def main :: unit -> i32 = \() ->
    let shared = 0
    let counts = Routine.scope (ref shared) 4 worker
    let mut lines = 0
    let mut mixed = 0
    for (l, m) in counts do
        lines += l
        mixed += m
    do! IO.puts $"{lines} lines, {mixed} mixed"
    0
```

- 実際の結果: 3,000 行の入力で、行の長さだけを変えました。1,026 バイト以上では行が混ざり、行の数も変わることがあります。混ざる行の数は実行のたびに変わり、0 のことも、600 を超えることもあります。

```text
$ tsuzuri build Main.tz -o app
$ perl -e 'for (0..2999) { print chr(97 + $_ % 26) x 10000, "\n" }' > lines.txt
$ ./app < lines.txt
3002 lines, 41 mixed
```

| 1 行の長さ | `-O3`（既定）の 5 回 | `-O0` の 5 回 |
| --- | --- | --- |
| 1,025 バイト | 5 回とも `3000 lines, 0 mixed` | 5 回とも `3000 lines, 0 mixed` |
| 1,026 バイト | 混ざった行が 0・228・10・0・197（0 の 1 回は `3001 lines`） | 54・16・27・20・13 |
| 10,000 バイト | 41・25・13・23・24 | 18・36・18・22・29 |

  パイプからの入力（`cat lines.txt | ./app`）と `--backend fast` でも、行が混ざります。

- 期待する結果と根拠: どの長さでも `3000 lines, 0 mixed` です。
  - `docs/language/02-io-trap-debug-test.md` の「IO と標準入出力」: 「`IO.gets : unit -> IO<Maybe<string>>` は標準入力（stdin）からの 1 行読み込みを担当し」
  - `tsuzuri-docs/docs/stdlib/sys/io.md` の「所有権・並行実行・WebAssembly」: 「`IO` アクションはメインスレッドだけでなく、`tzroutine { ... }` 本体や `Parallel.*` のコールバック内でも `let!` / `do!` で実行できます。」

  行の長さについての条件は、どちらの文書にもありません。

- 原因（行番号は HEAD `53d32133` のもの）: `src/runtime/io.c` の `tz_io_read_line_inner` は、`stdin` のロックを取って 1 バイトずつ読みます（109 行）。行がスタックのバッファ（1,025 バイト）か、その後のヒープのバッファ（2,048 バイトから 2 倍ずつ）に入り切らなくなると、**行の途中で**ロックを放し（138 行）、`tsuzuri_alloc` で大きいバッファを確保してから、もう一度ロックを取ります（145 行）。その間にロックを待っていた別のスレッドがロックを取ると、その行の残りを 1 行として読みます。最初のスレッドは、次の行の先頭から続きを読み、自分のバッファの後ろにつなげます。
  PR32 がここでロックを放すことにしたのは、`tsuzuri_alloc` が `--trap-mode return` で `longjmp` したときに、`stdin` のロックを残さないためです。

- 見つけ方: ロックを取ってから放すまでを 1 段階とするモデルを Lean 4 で書き、読み手 2 人と 3 人が進む順番を全部調べました（364 通りの入力、114,924 通りの順番）。行が最初のバッファに収まる入力には誤りがなく、それより長い行がある 286 通りの入力のすべてに、誤った行が返る順番があります。ロックを放さない規則では、どの順番も正しくなります。最小のモデルと、直した規則の証明は、[GD01-appendix-model.md](GD01-appendix-model.md) にあります。

## 進め方

1. `tz_io_read_line_inner` で、行を読み終えるまでロックを持ち続けます。PR32 の理由（トラップでロックを残さない）を守るため、ロックを持つ間は、トラップしない `malloc` だけでバッファを広げます。
   - 132〜147 行: `TZ_IO_UNLOCK`・`TZ_IO_LOCK`・`tsuzuri_alloc`・`tsuzuri_free` をやめ、`malloc(next_capacity)`・`memcpy`・`free`（ヒープのバッファだけ）に変えます。`realloc` は使いません。GA28 が、macOS 27.2.1 の `realloc` で伸ばした大きい領域のメモリが `free` の後も残ることを確かめ、`os.c` の `tz_os_grow` で避けているためです（macOS 27.3 では、この現象は再現しませんでした）。CPU 時間は、どちらでも同じです。
   - `malloc` が失敗したら（容量が `INT64_MAX / 2` を超えるときも同じ）、ループを抜けてロックを放し、バッファを解放してから、`tsuzuri_alloc(INT64_MAX)` でトラップさせます。行の一部はもう読んでいるので、続けられません。仕様は、メモリの枯渇をトラップと決めています（「IO と標準入出力」）。
   - 152〜173 行: 返すバイト列は、長さによらず、ロックを放した後に 1 回だけ確保し、バッファから写します。`malloc` のバッファは `free` で解放します。
   - この最後の確保に、`tsuzuri_alloc(length)` をそのまま使いません。`--trap-mode return` では、確保に失敗すると `longjmp` で抜けるので、`malloc` のバッファが残ります（`trap.c` が回収するのは、`tsuzuri_alloc` で確保した領域だけです）。
     境界があるプログラムでは、共有の表 `tsuzuri_trap_hooks` の `allocate` が設定されています。設定されていれば、`tsuzuri_alloc` の代わりに `allocate(length)` を呼びます。失敗が `NULL` で返るので、バッファを `free` してから `tsuzuri_alloc(INT64_MAX)` でトラップさせます。設定されていなければ、トラップでプロセスが終わるので、`tsuzuri_alloc(length)` のままにします。
     表は、`trap.c` と `tzroutine.c` と同じく、`TSUZURI_TRAP_HOOKS_DEFINED` で囲んで `io.c` にも宣言します（POSIX は弱い定義、Windows は弱い参照と `NULL` の検査）。
   - `malloc` と `free` を宣言する標準ヘッダー（stdlib）は、今は Windows の節（16〜31 行）だけが読み込んでいるので、POSIX の節にも足します。
2. `tests/io.mjs` を直します。
   - PR32 の C のハーネス（238 行から）: 1,026 バイトの行と 1,048,577 バイトの行の期待値を、確保 1 回（大きさは行の長さ）に変えます。今は 1 回（2,048 バイト）と 11 回です。
   - 同じハーネスに、確保の失敗を足します。`tsuzuri_trap_hooks.allocate` に、指定した回だけ `NULL` を返す関数を入れ、`tsuzuri_alloc` は `INT64_MAX` で `longjmp` させます。`io.c` の `malloc` と `free` は、`-Dmalloc=…`・`-Dfree=…` で数えます。
   - 再現プログラムを、10,000 バイトの行 3,000 行の入力で `-O0` と `-O3` で実行し、`3000 lines, 0 mixed` を確かめるテストを足します。
3. `docs/architecture/02-build-cache-and-platform.md` の「標準入出力」の、「1,025 B を超過する行のみロック解放下で `2048` からの倍増ヒープバッファへ退避します」を、「1,025 B を超過する行は、ロックを持ったまま `malloc` したバッファへ 2 倍ずつ広げ、ロックを放した後に確定した長さで 1 回だけ確保する。確保に失敗したときは、バッファを解放してからトラップする」に直し、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。
4. 性能: 読み手が 1 つのときの CPU 時間は、手順 1 を当てた複製で変わりませんでした（10,000 バイトの行 30,000 行で 0.8 秒、40 バイトの行 2,000,000 行で 0.3 秒）。12,000,000 バイトの行 30 行では、CPU 時間は 1.0 秒、メモリの最大の使用量は 24 MiB で、どちらも変わりませんでした。

## 受け入れ条件

- [x] 再現プログラムが、1 行の長さが 1,025・1,026・1,500・10,000 バイトの入力で、`-O0` でも `-O3` でも、5 回とも `3000 lines, 0 mixed` を出力する（全 40/40 通過）。
- [x] `tests/io.mjs` の C のハーネスで、1,026 バイトと 1,048,577 バイトの行の `tsuzuri_alloc` が、行と同じ大きさの 1 回になる。空行は 0 回、1,025 バイト以下の行は 1 回のままで、変わらない。
- [x] `src/runtime/io.c` で、`tsuzuri_alloc` と `tsuzuri_free` が `stdin` のロックを持つ間に呼ばれない（`TZ_IO_LOCK` から `TZ_IO_UNLOCK` までの間に、この 2 つの呼び出しがない）。
- [x] 10,000 バイトの行の読み取りで、最後の確保が失敗したときも、バッファを広げる `malloc` が失敗したときも、トラップした後に `malloc` した領域が 1 つも残らず、`stdin` のロックも放されている（C のハーネス）。
- [x] `node tests/io.mjs target/debug/tsuzuri` が通る。

## 実装と検証（2026-12-25）

- 実装した内容:
  - `src/runtime/io.c`: POSIX 節に `#include <stdlib.h>` を追加し、`trap.c` / `tzroutine.c` と同じ `TSUZURI_TRAP_HOOKS_DEFINED` ガード付きで `tsuzuri_trap_hooks`（POSIX は weak hidden、Windows は `tz.weak.tsuzuri_trap_hooks` の weak alias）を宣言した。
  - `src/runtime/io.c`: `tz_io_read_line_inner` で行を読み終えるまで `TZ_IO_LOCK(stdin)` を保持し、1,025 バイト超の行は `malloc` と `memcpy` と `free` で 2 倍ずつ拡張する（`realloc` は使わない）。ロック解放後、長さ > 0 なら `tsuzuri_trap_hooks.allocate` があればそちらを使い、なければ `tsuzuri_alloc` を呼ぶ。拡張 `malloc` または最終確保に失敗したときは、ロック解放と `free(buf)` を済ませてから `tsuzuri_alloc(INT64_MAX)` でトラップさせる。
  - `tests/io.mjs`: PR32 の C ハーネスの期待値を 1,026 バイト・1,048,577 バイトとも確定長 1 回へ更新し、`-Dmalloc=tz_test_malloc -Dfree=tz_test_free` で `io.c` を別コンパイルして拡張 `malloc` 失敗と最終 `tsuzuri_trap_hooks.allocate` 失敗時の解放・ロック解放（POSIX は別スレッドの `ftrylockfile`）を確認するテストを追加した（Windows UCRT 互換のため `freopen(argv[1], "rb", stdin)` を使用）。また、独立の一時プロジェクトで 4 つの tzroutine が 10,000 バイト × 3,000 行を読む回帰テストを `-O0`・`-O3` で追加した。
  - `docs/architecture/02-build-cache-and-platform.md`: 「標準入出力」の `tz_io_read_line_inner` の記述を更新した（`docs/architecture.md` の再生成はバッチトレイン統合時に実施）。
- 変更前再現（HEAD `71561e74`、macOS arm64）:
  - 10,000 バイト × 3,000 行 × 3 回: `3003 lines, 1551 mixed` / `3003 lines, 1547 mixed` / `3003 lines, 1568 mixed`。
- 変更後検証（macOS arm64）:
  - 再現プログラム（1,025・1,026・1,500・10,000 バイト × `-O0`・`-O3` × 5 回）: 40/40 で `3000 lines, 0 mixed`。
  - `sh scripts/check-runtime-includes.sh`: `runtime includes are tracked: 72 files`。
  - `TZ_IO_LOCK(stdin)`〜`TZ_IO_UNLOCK(stdin)` 間の `tsuzuri_alloc` / `tsuzuri_free` 検索: 0 件。
  - `node tests/io.mjs target/debug/tsuzuri`: 通過（PR32/GD01 readln ハーネス・同時 `IO.gets`・ASan/UBSan すべて通過）。
- `tsuzuri-docs` 同期: 不要（既存の `tsuzuri-docs/docs/stdlib/sys/io.md` の記載どおり）。
- 変更したファイル: `src/runtime/io.c`, `tests/io.mjs`, `docs/architecture/02-build-cache-and-platform.md`, `_features/_completed/GD01-concurrent-io-gets-mixes-lines-over-1025-bytes.md`。

## 対象外

- 1 つのハンドルから複数の tzroutine が `File.read` で読むときの分かれ方。`File.read` は行を約束しない。
- `Process.run` の出力（`src/runtime/os.c` の 1281 行）も、`malloc` したバッファを持ったまま `tsuzuri_alloc` を呼ぶので、確保に失敗すると同じ形でバッファが残る【推定】。`io.c` の外なので、ここでは直さない。
- `IO.puts` の同時の呼び出し。`fwrite` は、1 回の呼び出しの間ロックを持つ。
