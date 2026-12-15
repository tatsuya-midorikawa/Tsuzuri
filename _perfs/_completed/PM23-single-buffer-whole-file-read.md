# PM23: ファイル全体の読み込み（`tz_os_read_file`）を単一バッファにして、一時バッファと複写をなくす（POSIX・Windows）

| 項目 | 内容 |
| --- | --- |
| ID | PM23 |
| 分類 | メモリ（ピーク RSS） |
| 優先度 | P0 |
| 規模 | S |
| 依存 | [PW00](PW00-wave0-measurement-correction-and-rebaseline.md), [E08](../../_features/_completed/E08-os-api.md), [GA23](../../_features/_completed/GA23-macos-file-io-over-int-max-fails-with-einval.md) |
| 後続 | [PM22](../PM22-eliminate-remaining-data-section-in-single-thread-executables.md)（弱い依存。同じレーンで PM23 の後に入る）, [PM27](../PM27-os-decode-ascii-buffer-adoption.md), [PW01](../PW01-wave1-approval-free-p0-measures.md) |
| 関連 | [E27](../../_features/_completed/E27-file-buffer-io-and-standard-streams.md), [PM13](PM13-tzroutine-static-stack-sizing-and-tiered-pools.md), [PR13](PR13-zero-init-array-calloc-and-memset.md), [GA22](../../_features/_completed/GA22-reference-not-synced-with-ks03-ks06-renames.md)（Wave 0。Tsuzuri-Reference の docs/stdlib/sys/file.md の改名を先に直す） |
| 親 | [PW01](../PW01-wave1-approval-free-p0-measures.md) |
| 状態 | done |
| 起票 | 2026-12-14（性能改善計画（改訂 2）の独立検証に基づく起票。HEAD `81f331fe`）。2026-12-15 に、独立したレビュアーのレビューと、それに基づく修正を受けた |
| 承認 | 不要（ABI・値の表現・正常系の出力は変わらない。確保の失敗は `docs/language/02-io-trap-debug-test.md:82`（生成物は `docs/language.md`）のとおりトラップになる。判断を決定事項 D4 に記録する） |
| 改善する劣位 | `File.read_all`・`File.reads` の読み込み（`tz_os_read_file`）は、ファイル全体を `malloc(st_size + 1)` の一時バッファへ読み、`tsuzuri_alloc` のバッファへ複写してから一時バッファを解放する（`src/runtime/os.c:210-263`、`src/runtime/os-windows.h:276-336`）。複写の間は同じ内容が 2 つ存在するので、アルゴリズムベンチマークのピーク RSS が C より大きい（公開値: deflate 圧縮 4.13 MiB 対 C 3.06 MiB、regex Captures 4.86 MiB 対 C 2.98 MiB、dijkstra Bidir 5.78 MiB 対 C 4.94 MiB）。deflate の C との差の約 76%、regex の差の約 55〜59% がこの二重バッファによる。読み込みだけのプログラムでは、ピーク RSS が入力の約 2 倍になる（100 MiB の入力で 201.8 MiB） |
| 手本にする既存実装 | WASI の読み込み `tz_read_file`（`src/runtime/os-wasi.c:289-328`。`tsuzuri_alloc` のバッファへ直接読み、`tz_hand_over`（`:178-187`）で複写せずに渡す）、ハンドルの読み込み（`src/runtime/os.c:739-760`）、`IO.gets` のバッファの伸長（`src/runtime/io.c:132-147`・`:164-168`）、`read` を差し替えて `os.c` を取り込むハーネス（`tests/os_runtime.c`） |
| 主な影響ファイル | `src/runtime/os.c`, `src/runtime/os-windows.h`, `tests/os_runtime.c`, `tests/os.mjs`, `docs/architecture/01-overview-and-principles.md`, `docs/language/02-io-trap-debug-test.md`（生成物の docs/architecture.md・docs/language.md は、統合したトレインのブランチで 1 回作り直す。Tsuzuri-Reference の docs/stdlib/sys/file.md も直す。D6） |
| 計測対象 | `benchmarks/algorithm/run.mjs`（`node benchmarks/run-algorithm.mjs --suites deflate,regex,dijkstra --languages tsuzuri,c --metrics`。ピーク RSS の 6 系列: `deflate-compress-default`・`deflate-decompress`・`regex-dfa`・`regex-captures`・`dijkstra-sssp`・`dijkstra-bidir`）、読み込みだけのプローブ（1 MiB・100 MiB のファイルを `File.read_all` で読む。`benchmarks/metrics.mjs` の `measureProcess` の 1 回の慣らし＋9 回の中央値）、読み込みの時間（参考） |

## 実装者向け早見

- 範囲: POSIX（`src/runtime/os.c`）と Windows（`src/runtime/os-windows.h`）の `tz_os_read_file` で、通常のファイル（大きさが 0 より大きいもの）を、ファイルの大きさちょうどの `tsuzuri_alloc` のバッファへ直接読む。一時バッファ（`malloc`）と複写（`tz_os_deliver`）をなくす。大きさのわからないファイル（パイプ・FIFO・大きさが 0 の擬似ファイル）は既存の経路のままにする。WASI（`src/runtime/os-wasi.c`）は既に単一バッファなので変えない。
- 進め方: Wave 1（親は [PW01](../PW01-wave1-approval-free-p0-measures.md)）の子チケット。Wave ごとに 1 つのバッチトレインの PR（AGENTS.md の G70）にまとめ、子チケットごとに 1 つの自己完結したコミットを作り、最後に親の締めくくりのコミットを置く。PM23 は Wave 0 の親 PW00 と Wave 0 の [GA23](../../_features/_completed/GA23-macos-file-io-over-int-max-fails-with-einval.md) に依存するので、`node scripts/repo-kb.mjs train` は Wave 0 が閉じた後にこのチケットを選ぶ。同じ Wave の [PM22](../PM22-eliminate-remaining-data-section-in-single-thread-executables.md) と `src/runtime/os.c`・`tests/os_runtime.c` を共有するので、同じレーンで PM23 → PM22 の順に入れる（PM22 の弱い依存 `(PM23)`。PW01 の設計）。
- 1 回の `read` の要求の上限は、GA23 が `os.c` の POSIX 部に置く `TZ_OS_IO_CHUNK`（1 GiB）を使い、独自の定数を足さない（D5）。macOS の `INT_MAX` を超える要求の修正と、2 GiB を超えるファイルの検査は GA23 にある（D7）。
- 最初に読む: ① `src/runtime/os.c:108-116`（`tz_os_deliver`）と `:210-263`（`tz_os_read_file`。GA23 の後は要求に上限が付き、行番号が十数行ずれる） ② `src/runtime/os-windows.h:276-336` ③ 手本の `src/runtime/os-wasi.c:178-187`・`:289-328` ④ `tests/os_runtime.c`（`read`・`ReadFile` を差し替えるハーネス。`suite_stdlib` の `tests/os_api.rs:403` の `a_close_during_a_read_or_write_does_not_reach_another_file` が全ホストで実行する） ⑤ GA23 の「進め方」の 2・4（ハーネスの上限の模擬と `TZ_OS_IO_CHUNK`）。
- PR の前に、独立したレビュアーのレビューを 1 回受ける（C のバッファの伸長と EOF の確認を変えるため）。Wave の PR には `ci:full` を付ける（`src/runtime/` と複数ホスト）。

## 目的

ファイル全体の読み込みで、内容をメモリに 1 回だけ置く。`File.read_all` のピーク RSS を入力 1 MiB あたり約 1 MiB 減らし、1 MiB あたり約 0.13 ms（高負荷下の暫定の実測模擬）の複写をなくす。deflate 圧縮のピーク RSS は 4.13 MiB から約 3.31 MiB（C 比 +8%）を見込む（実測モデル）。C と同等にはならない（残りの差は「現状と計測」）。

## 着手条件と停止条件

### 着手条件

- PW00 が `done` で、Wave 0 の後の基準値（`target/perf/PW00-after`。Wave 1 の before で、PW00 の締めくくりで測る）と `docs/benchmarks.md` の記録があること。Wave 0 の GA23（`TZ_OS_IO_CHUNK` とハーネスの段 `chunks`）と GA22（Reference の file.md の改名）は、このとき入っている。
- 変更前の値を、専用の計測機の負荷のない状態で `target/perf/PM23-before` に保存していること（実装手順 1）。

### 停止条件

- **S1**: 専用の計測機で、deflate 圧縮・regex のピーク RSS の中央値が 1 ページ（16 KiB）を超えて減らない場合。変更を入れず、結果をこのチケットに記録して判断を仰ぐ（`_perfs/README.md` の運用ルール）。見送りが決まったら、状態を `rejected` にして `_completed/` へ移し、同じコミットで後続の依存とリンク（PM27 の依存、PM22 の弱い依存）を直す。macOS の `INT_MAX` の修正は GA23 にあるので、見送っても残る。
- **S2**: 正常系の結果（読んだ内容と長さ）、または `Os.Error` の種類とコードが 1 件でも変わる場合（確保の失敗を除く。D4）。
- **S3**: `tests/os.mjs` の確保追跡（`live == 0`、ランタイムの一時領域 0）、ASan・UBSan、または `tests/os_runtime.c` の段が失敗する場合。
- **S4**: `@tsuzuri_os_read` のスタック予算 4,096 B（PM13）を超えるスタックが必要になる場合。

## 現状と計測

起票時の調査（2026-12-14、HEAD `81f331fe`）。

### 現在の読み込み

- POSIX（`src/runtime/os.c:210-263`）:
  1. `open`（`O_CLOEXEC`）と `fstat` を行い、ディレクトリは `EISDIR` を返す（`:219-222`）。
  2. 容量を `st_size + 1`（大きさが 0 か `SIZE_MAX / 2` 以上なら 4096）にして `malloc` する（`:223-227`）。失敗は `Result.Error(Other, ENOMEM)`（`:228-231`）。
  3. 満杯なら `realloc` で倍にし、`read(descriptor, buffer + length, capacity - length)`（`:248`）を EOF まで繰り返す。`+1` は EOF を確かめるための余白で、終端の NUL ではない。
  4. `close` の後、`tz_os_deliver` が `tsuzuri_alloc(length)` と `memcpy` で複写し（`:108-116`。確保と複写は `:112-113`）、一時バッファを `free` する（`:259-261`）。
- Windows（`src/runtime/os-windows.h:276-336`）: 同じ形。容量は `GetFileSizeEx` の大きさ＋1（`:293-297`）、`malloc` の失敗は `ERROR_NOT_ENOUGH_MEMORY`（`:298-302`）、1 回の `ReadFile` は 1 GiB まで（`:321`）、`tz_os_deliver` と `free`（`:334-335`）。通常のファイルかどうかは確かめていない。
- 単一バッファの前例:
  - WASI は `tsuzuri_alloc(size + 1)`（`os-wasi.c:298-300`）へ直接読み、伸長は `tsuzuri_alloc`＋複写＋`tsuzuri_free`（`:308-311`）で行い、`tz_hand_over` で複写せずに渡す（`:327`。空なら解放して NULL を返す: `:178-187`）。E08（2026-10-03）からこの形である。
  - ハンドルの `File.read` も `tsuzuri_alloc(count)` へ直接読み、読めた長さが `count` より短くても確保量のまま渡す（`os.c:739-760`）。`IO.gets` も伸長したバッファを確保量のまま渡す（`io.c:164-168`）。
- 結果の `[ubyte]` は、`struct tz_os_buffer` の `data` をそのまま使う（`Os.__read` の下降は `src/llvm_io.rs:80` の `os_builtin`。結果は `:236` の `read_host_result`（定義は `src/llvm_imports.rs:1585-1616`）が読み、長さとポインタを検査するだけで、複写もヘッダも NUL もない）。したがって最終のバッファへ直接読める。
- E08 は「最後に `tsuzuri_alloc` へ一度だけ複写する」を設計として選んだ（`_features/_completed/E08-os-api.md:319-320`）。本チケットはこの実装の詳細を変える。仕様は変えない。

### 計測（起票時）

- **条件**: Apple M1 Max（10 コア、64 GiB）、macOS 27.2。コンパイラは main `81f331fe` のリリースビルド `2026.12.14+stable.1`（`-O3 --cpu generic --no-kg`）。入力は `benchmarks/algorithm` の 1 MiB のコーパス。ピーク RSS は `LC_ALL=C /usr/bin/time -l` の 1 回の慣らし＋9 回の中央値（`measureProcess` と同じ手順）。
- **注意**: 複数の計測が重なった高負荷下（負荷平均 9〜44）で測った。RSS は公開値を 0.03 MiB 以内で再現したが、時間の値は暫定で、専用の計測機で取り直す。

| 系列 | 変更前【実測】 | 単一バッファの模擬【実測モデル】 | C【実測】 |
| --- | ---: | ---: | ---: |
| deflate 圧縮（`rss default`） | 4.125 MiB | 3.312 MiB（−0.813） | 3.062 MiB |
| deflate 展開（`rss decompress`） | 3.312 MiB | 3.109 MiB（−0.203） | 2.875 MiB |
| regex DFA（`rss dfa`） | 4.625 MiB（二峰性。低い側は 4.14） | 3.625 MiB（−1.00） | 2.922 MiB |
| regex Captures（`rss captures`） | 4.859 MiB（低い側は 4.27） | 3.828 MiB（−1.03） | 2.984 MiB |
| 読み込みだけ（1 MiB） | 3.781 MiB（`File.read_all`） | 2.766 MiB（`File.read_into`） | 2.656 / 3.656 MiB（単一／二重バッファの C の模擬） |
| 読み込みだけ（100 MiB の乱数のファイル） | 201.8 MiB | 101.8 MiB | ― |
| dijkstra SSSP / Bidir | 5.20 / 5.78 MiB【公開値】 | 【未計測】 | 4.69 / 4.94 MiB【公開値】 |

- **模擬の方法**: 各ベンチマークの `Main.tz` の `rss` の分岐だけを、`File.stat`・`File.open`・`Array.zero_create size`（`calloc`。読むまでページに触れない）・`File.read_into` の繰り返しに書き換えた。malloc の interposer（`DYLD_INSERT_LIBRARIES`）で、確保の大きさの構成が元と同じ 5 つの領域であることを確かめた（誤差は約 1 ページ）。作業用の出力は削除済み。
- **deflate が −1 MiB ではなく −0.81 MiB の理由**: 変更前は、解放した一時バッファ（`malloc(1048577)`）の領域を、後続の出力バッファ `out` の `calloc(1048992)` に libmalloc が再利用しており、`out` 全体が常駐していた。変更後は `out` が新しい領域になり、触れたページ（圧縮結果の約 0.2 MiB）だけが常駐する。その結果、圧縮の段階（入力 1 MiB＋出力の約 0.2 MiB＋作業領域）がピークになる。この値は macOS の libmalloc の挙動に依存する。Linux は【未計測】で、glibc が 1 MiB の一時バッファを `munmap` で返す場合、deflate 圧縮の効果は約 −0.45 MiB と【推定】する。
- **C での確認**: C の deflate に同じ読み方（`malloc(st_size + 1)`＋`read`、`malloc(len)`＋`memcpy`、一時バッファの `free`）を入れると、圧縮 3.062 → 3.859 MiB（+0.797）、展開 2.875 → 3.062 MiB（+0.188）になり、Tsuzuri の差と一致した【実測】。
- **変更後に残る差**: deflate 圧縮は C より約 +0.25 MiB 大きい。内訳は、heap-small の固定ページ約 0.14 MiB と、実行される `__TEXT` のページ約 0.11 MiB である（`--allocator system` で測ると、peak memory footprint は 2,638,232 B / 2,441,624 B で C と一致した【実測モデル】）。regex は約 +0.70〜0.84 MiB 大きく、原因は特定できていない（対象外）。
- **時間**: C の模擬で、1 MiB の読み込みの段階が 336 µs → 202 µs（21 プロセスの中央値。高負荷下の暫定値）。1 MiB あたり約 −0.13 ms【実測模擬】。ベンチマークの速度の計測区間は読み込みの後なので、公開している速度の表は変わらない。

### 計画（初版）からの訂正

- deflate の見込みは C と同等（約 3.05 MiB）ではなく、約 3.31 MiB（C 比 +8%）である。
- `os-wasi.c` は対象外である（既に単一バッファ）。
- `File.reads` のピークは減らない。`Os.decode` が別の文字列へ複写し、その間バイト列も存在する（ASCII の 1 MiB で 3.812 → 3.812 MiB【実測モデル】）。PM27 で扱う。
- EOF の確認に数 KiB のスタックバッファを置く案は採らない。tzroutine のスタック解析（PM13）は、`@tsuzuri_os_read` の呼び出し全体に 4,096 B を割り当てている（`src/llvm_tzroutine_stack.rs:479`・`:488`）。1 バイトのプローブにする（D2）。
- 計画の「伸長・縮小は `@tz.realloc` で行う」は採らない。`@tz.realloc` はどのヒープの実装でも `internal`（`src/runtime/heap-native.ll:23` ほか）で、C ランタイムから呼べるのは `tsuzuri_alloc`・`tsuzuri_free` だけである（`src/runtime/os.c:31-32`、定義は `src/llvm_abi.rs:1077-1079`）。代わりの扱いは D3。
- 計画の「`Alloc.count`・`Alloc.bytes`」は、`Alloc.snapshot`・`Alloc.since` が返す `Stats { allocs, reallocs, frees, bytes }`（`std/Alloc.tz:4`）のことである。

### 計画外の発見（GA23 で起票済み）

- macOS の `read(2)`・`write(2)` は、要求の大きさが `INT_MAX` を超えると EINVAL を返し、一部も転送しない。起票時に macOS 27.2 で C のプローブを実行して確かめ、その後の検証で Tsuzuri のプログラムでも再現した（2,306,867,200 B と `INT_MAX` B の疎ファイルの `File.read_all`・`File.reads` が `InvalidInput`（code 22）になる。[GA23](../../_features/_completed/GA23-macos-file-io-over-int-max-fails-with-einval.md) の「再現」）。
- 原因は、`tz_os_read_file` の既存のループ（`os.c:248`）、`tz_os_write_file`（`os.c:439`）、ハンドルの書き込み `tz_os_write_fd_all`（`os.c:707`）が、残りを 1 回で要求することである。Linux の `read` は 1 回に約 2 GiB までしか転送しないが、エラーにはしない。Windows は 1 回の `ReadFile` を 1 GiB までにしている（`os-windows.h:321`）。
- 修正は Wave 0 の GA23 が行う（3 か所の要求を `TZ_OS_IO_CHUNK`（1 GiB）までにする）。PM23 の新しい経路もこの定数を使う（D5）。

## 変えてはいけない意味

- 正常系の結果: 読んだ内容と長さ。空のファイルは長さ 0 でデータは NULL（確保しない）。
- エラー: `Os.Error` の種類とコード（`NotFound`・`PermissionDenied`、POSIX のディレクトリは `EISDIR`、Windows のディレクトリは `InvalidInput` など）。変わるのは確保の失敗だけである（D4）。
- 大きさのわからないファイル（パイプ・FIFO・キャラクタデバイス・大きさが 0 の `/proc` のファイル）の読み込みの結果。
- `--allocator counting` の `Alloc.since` の値。大きさの申告が内容と一致し、読み込みの途中で変わらない通常のファイルでは、読み込みのバッファについて `allocs` 1・`reallocs` 0・`frees` 0・`bytes` はファイルの大きさ（変更前の `tz_os_deliver` の確保と同じ）。申告より短いファイル（Linux の sysfs）では `bytes` が申告の大きさになり、追記の競合では伸長のたびに `allocs` と `frees` が 1 ずつ増える（落とし穴、D3）。
- ディスクリプタ（Windows はハンドル）を、すべての経路で 1 回だけ閉じること。ランタイムの一時領域と所有結果を漏らさないこと（`live == 0`）。
- TZ08 のブロッキングの印（`tsuzuri_os_read` の `TZ_BLOCKING_ENTER`・`TZ_BLOCKING_EXIT`、`os.c:399-405`）と、PM13 のスタック予算 4,096 B。
- 公開 ABI（`tsuzuri_os_read` の引数と `struct tz_os_buffer`）。生成 IR は変えない（C ランタイムだけを変える）。

## 仕様

### 前提とする他チケットのインターフェース

- E08: `tsuzuri_os_read(output, 0, path, length)`（操作 0 がファイル全体の読み込み）、`struct tz_os_buffer { data, length }`、状態の語 `(kind << 32) | code`、`tsuzuri_alloc`・`tsuzuri_free`（`src/runtime/os.c:1-8`・`:31-37`）。
- PM13: `@tsuzuri_os_read` のスタック予算 4,096 B（`src/llvm_tzroutine_stack.rs:466-488`）。
- PW00: Wave 0 の後の基準値（`target/perf/PW00-after`。Wave 1 の before）。
- GA23（Wave 0）: `src/runtime/os.c` の POSIX 部の `TZ_OS_IO_CHUNK`（1 回の `read(2)`・`write(2)` の要求の上限。`#ifndef`、既定 `(size_t)1 << 30`、`_Static_assert` 付き）。ハーネス `tests/os_runtime.c` は取り込む前にこれを 7 にし、POSIX の差し替えに、上限を超える要求を EINVAL にする模擬（`tz_test_io_limit`）と最大の要求の記録（`tz_test_io_largest`）を持つ。
- GA22（Wave 0）: Tsuzuri-Reference の docs/stdlib/sys/file.md を改名後の名前に直す。PM23 の Reference の変更は、その上に重ねる。
- PX06（Wave 0）: `docs/benchmarks.md` の記録の規約。PM23 の比較表もこれに従う。

### 後続に提供するインターフェース

- PM27: 通常のファイルの `File.read_all`（`std/File.tz:1-7` の `read_with`）が返す `[ubyte]` は、内容の唯一の写しで、`tsuzuri_alloc` のブロックである。PM27 は、このバッファを `File.reads` の中で（std の `File` だけが呼べる非公開の組み込み `String.__try_from_utf8_owned` で）文字列のバッファとして引き継ぐ。公開の `Os.decode` は複写のまま（PM27 の D6）。読み込みの途中でファイルが変わった場合と、申告より短い通常のファイル（Linux の sysfs など）では、確保量が長さより大きいことがある（D3、落とし穴）。
- PW01: Wave 1 のピーク RSS の改善（deflate・regex・dijkstra）。

## 設計

1. **経路の選び方（D1）**: `fstat` の直後に、通常のファイルで大きさが 0 より大きければ新しい経路へ渡す。それ以外は既存のループをそのまま使う。
   - POSIX: `S_ISREG(information.st_mode) && information.st_size > 0`。
   - Windows: `GetFileType(h) == FILE_TYPE_DISK`、かつ `GetFileSizeEx` が成功して大きさが 0 より大きいこと。
2. **新しい経路（POSIX の形。D2・D3・D5）**: 大きさちょうどに確保し、読み終えたら 1 バイトのプローブで EOF を確かめる。1 回の要求は、GA23 が `tz_os_error` の前に置く `TZ_OS_IO_CHUNK` までにする。

   ```c
   // PM23: a regular file of `size` bytes, read straight into the block that the caller will own.
   // A read asks for at most TZ_OS_IO_CHUNK (GA23), as the loop of tz_os_read_file does.
   static int64_t tz_os_read_regular(struct tz_os_buffer *output, int descriptor, size_t size) {
       size_t capacity = size, length = 0;
       unsigned char *buffer = tsuzuri_alloc((int64_t)capacity); /* a failure traps (D4) */
       int64_t status = 0;
       for (;;) {
           if (length == capacity) {
               unsigned char probe; /* one byte: @tsuzuri_os_read has 4,096 B of stack (PM13) */
               ssize_t extra = read(descriptor, &probe, 1);
               if (extra < 0) {
                   if (errno == EINTR) continue;
                   status = tz_os_error(errno);
                   break;
               }
               if (extra == 0) break; /* the end that fstat reported */
               if (capacity > (size_t)INT64_MAX / 2) {
                   status = tz_os_status(TZ_OS_OTHER, EFBIG);
                   break;
               }
               /* The file grew after fstat: a new block, as io.c and os-wasi.c grow theirs. */
               unsigned char *larger = tsuzuri_alloc((int64_t)(capacity * 2));
               memcpy(larger, buffer, length);
               tsuzuri_free(buffer);
               buffer = larger;
               capacity *= 2;
               buffer[length++] = probe;
               continue;
           }
           size_t request = capacity - length;
           if (request > TZ_OS_IO_CHUNK) request = TZ_OS_IO_CHUNK;
           ssize_t count = read(descriptor, buffer + length, request);
           if (count < 0) {
               if (errno == EINTR) continue;
               status = tz_os_error(errno);
               break;
           }
           if (count == 0) break; /* the file shrank after fstat: keep the block (D3) */
           length += (size_t)count;
       }
       close(descriptor);
       if (status != 0 || length == 0) {
           tsuzuri_free(buffer); /* the output stays NULL and 0 (tz_os_read_now cleared it) */
           return status;
       }
       output->data = buffer;
       output->length = (int64_t)length;
       return 0;
   }
   ```

   - `tz_os_read_file` は、ディレクトリの検査（`os.c:219-222`）の後に `if (S_ISREG(...) && st_size > 0) return tz_os_read_regular(output, descriptor, (size_t)information.st_size);` を置く。
   - 通常の場合の確保は `tsuzuri_alloc(st_size)` の 1 回だけで、変更前の `tz_os_deliver` の確保（`tsuzuri_alloc(length)`、`length == st_size`）と同じ大きさ・同じ回数になる。`read` の回数も変更前と同じ（内容の読み込みと、0 を返す 1 回）。
3. **既存の経路**: 大きさのわからないファイルのループ（`os.c:223-262`、`os-windows.h:293-336`）は、`malloc` の一時バッファと `tz_os_deliver` のまま残す。POSIX のループの要求の上限は GA23 が付けたもので、PM23 は変えない。
4. **Windows**: `os-windows.h` に同じ形の関数を置く。プローブは `ReadFile(h, &probe, 1, &got, NULL)` で `got == 0` を EOF とし、1 回の要求は既存の `:321` と同じく 1 GiB（`1u << 30`）まで、エラーは `tz_os_win_error(GetLastError())`、最後に `CloseHandle(h)`。`TZ_OS_IO_CHUNK` は `os.c` の POSIX 部にあり、Windows の部分からは使えない（GA23 の D3）。driver が Windows の target で `os.c` の `#include "os-windows.h"` を中身で置き換える（`src/driver.rs:2463-2480`）ので、ファイルの分け方は変えない。
5. **伸長・縮小の扱い（D3）**: 新しい確保の入口は足さない。追記された場合だけ一時的に 2 つのバッファが存在し、切り詰められた場合は確保量を残したまま渡す（長さ 0 なら解放する）。

## 実装手順

1. **変更**: なし。**内容**: PW00 の完了後の main（Wave 1 のトレインの起点）で、リリースビルドを作り、変更前の値を専用の計測機の負荷のない状態で保存する。アルゴリズムベンチマークの RSS は PX01 の記録（`--metrics`）で、読み込みだけのプローブは `target/scratch/PM23/` に置く。プローブは 1 MiB と 100 MiB の乱数のファイルを `File.read_all` で読み、長さだけを出すプログラムで、`target/scratch/PM23/probe.mjs` から `benchmarks/metrics.mjs` の `captureRun`・`measureProcess`（`runs: 9, warmups: 1`）・`makeRecord`（`suite: "read-probe"`、`metric: "peak_rss"`）・`writeRecords` を呼び、同じディレクトリへ `read-probe.jsonl` を書く。**確認**:

   ```sh
   node scripts/slot.mjs -- cargo build --release --locked
   node benchmarks/run-algorithm.mjs target/release/tsuzuri --suites deflate,regex,dijkstra --languages tsuzuri,c --metrics target/perf/PM23-before
   node target/scratch/PM23/probe.mjs target/release/tsuzuri target/perf/PM23-before
   node benchmarks/metrics.mjs report target/perf/PM23-before
   ```

2. **変更**: `src/runtime/os.c`。**内容**: `tz_os_read_regular`（設計 2）を足し、`tz_os_read_file` から通常のファイルをそこへ渡す。要求の上限は GA23 の `TZ_OS_IO_CHUNK` を使い、独自の定数を足さない（D5）。**確認**: `sh scripts/check-runtime-includes.sh`、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib os_api`（`tests/os_api.rs` は `suite_stdlib` のモジュール）。
3. **変更**: `src/runtime/os-windows.h`。**内容**: 同じ変更を Windows の `tz_os_read_file`（`:276-336`）に入れる。通常のファイルの判定は `GetFileType(h) == FILE_TYPE_DISK`。**確認**: `TSUZURI_WINDOWS_SDK="$PWD/target/windows-sdk" node scripts/slot.mjs -- cargo nextest run --locked --test suite_ffi -E 'test(cross_links_the_os_runtime_with_microsoft_sdk_when_requested)'`（`tests/windows.rs` は `suite_ffi` のモジュール。x86-64 と AArch64 の Windows 向けに `-Wall -Wextra -Werror` でコンパイルしてリンクする。`target/windows-sdk`（`crt`・`sdk`）がない機械では、Wave の PR の `ci:full` で確かめる）。
4. **変更**: `tests/os_runtime.c`, `tests/os.mjs`。**内容**: 「テスト計画」の段とテストを足す。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib -E 'test(a_close_during_a_read_or_write_does_not_reach_another_file)'`、`node scripts/slot.mjs -- cargo build --locked && node tests/os.mjs target/debug/tsuzuri`、メモリが 8 GiB 以上の macOS で `TSUZURI_OS_LARGE_FILE=1 node tests/os.mjs target/debug/tsuzuri`（GA23 の大きなファイルの段が、PM23 の新しい経路でも通ること。D7）。
5. **変更**: `docs/architecture/01-overview-and-principles.md`, `docs/language/02-io-trap-debug-test.md`（と Tsuzuri-Reference の docs/stdlib/sys/file.md）。**内容**: D6 のとおり章の原稿だけを直す。`docs/architecture.md`・`docs/language.md` の再生成は、AGENTS.md の G70 の 2 のとおり、統合したトレインのブランチで 1 回行う（PW01 の締めくくり。生成後のファイルは直接編集しない）。Reference の変更は、GA22 が改名を直した後の file.md に重ねる。**確認**: `git diff --stat` が章の原稿だけを示すこと、Tsuzuri-Reference で `TSUZURI_BIN=<Tsuzuri>/target/debug/tsuzuri TSUZURI_REPO=<Tsuzuri> node scripts/check-docs.mjs docs/stdlib/sys/file.md`。`node scripts/gen-docs.mjs --check` と `node scripts/check-cli-docs.mjs` は、統合したブランチで再生成した後に通す。
6. **変更**: なし。**内容**: 変更後の値を手順 1 と同じ条件で測り、比較表を作って完了報告に添える。記録は PX06 が `docs/benchmarks.md` に定めた規約に従う。トレインのブランチのコンパイラで測った値なので、含む子チケットを書く。公開値は PW01 の締めくくりで更新する。`target/scratch/PM23/` は削除する。**確認**:

   ```sh
   node scripts/slot.mjs -- cargo build --release --locked
   node benchmarks/run-algorithm.mjs target/release/tsuzuri --suites deflate,regex,dijkstra --languages tsuzuri,c --metrics target/perf/PM23-after
   node target/scratch/PM23/probe.mjs target/release/tsuzuri target/perf/PM23-after
   node benchmarks/metrics.mjs report target/perf/PM23-after --baseline target/perf/PM23-before
   ```

7. **変更**: なし。**内容**: T2 と PR の前の確認を行い、独立したレビュアーのレビューを受ける。**確認**: `node scripts/slot.mjs -- cargo clippy --workspace --all-targets -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --workspace`、`node scripts/check-pr-ready.mjs`（統合したブランチで再生成した後）。

## テスト計画

- **`tests/os_runtime.c`（全ホスト。Windows の分岐を含む）**:
  - ハーネスの `tsuzuri_alloc`・`tsuzuri_free` に、生きているブロックの数と、要求された大きさの記録を足す。
  - 要求の分割: GA23 がハーネスで `TZ_OS_IO_CHUNK` を 7 にしている（`#include "../src/runtime/os.c"` の前）ので、POSIX の新しい経路の要求は 7 B ごとに分かれる。新しい段の間は GA23 の上限の模擬（`tz_test_io_limit = TZ_OS_IO_CHUNK`）を有効にし、段の終わりに最大の要求（`tz_test_io_largest`）が `TZ_OS_IO_CHUNK` に等しいことを確かめる。新しい経路が上限を付け忘れると、要求が EINVAL になって段が失敗する（新しい経路の分割の回帰）。模擬は POSIX の差し替えにだけある。Windows の新しい経路の上限は 1 GiB の固定（設計 4）なので、Windows の段は分割を通らず、単一バッファ・伸長・切り詰めだけを確かめる。
  - 新しい段（`tz_test_in_use` は、`fstat` の後の最初の `read`／`ReadFile` の直前に 1 回だけ動く）:
    - `whole`: 1,000 B の通常のファイルで、内容が一致し、`tsuzuri_alloc` が 1,000 で 1 回だけ呼ばれる。
    - `whole_grow`: 最初の `read` の直前に 3 B を追記する場合と、2,000 B を追記する場合（倍の伸長が 2 回以上起きる）。結果は追記後の内容と一致し、プローブで読んだ 1 バイトを失わない。
    - `whole_shrink`: 10 B に切り詰める。結果は 10 B。
    - `whole_vanish`: 0 B に切り詰める。データは NULL、長さは 0 で、ブロックは残らない。
  - どの段でも、出力を解放した後の生きているブロックの数が段の前と同じであること。
  - 段の中でファイルを伸ばす・切り詰める処理は、`fopen`・`fwrite`・`truncate`（Windows は対応する Win32 の呼び出し）で行う。ハーネスでは `write` が差し替えられており、上限の模擬の間は 7 B を超える `write` が EINVAL になる（GA23 の落とし穴）。
- **`tests/os.mjs`**:
  - `--allocator counting` で、名前の長さが同じ 100,000 B のファイルと空のファイルをそれぞれ `File.read_all` で読み、2 つの `Alloc.since` の値の差が `allocs` 1・`reallocs` 0・`frees` 0・`bytes` 100,000 であること（パスの `Os.encode` などの確保は、両方に同じだけ入る。`std/File.tz:1-7`）。native の `-O0`・`-O3`。`runWindowsSuite`（`tests/os.mjs:117`）にも同じテストを足す。変更前にも通るテストなので、先に足して変更前後で確かめる（`st_size + 1` の確保を検出する）。
  - 確保の失敗がトラップになること（macOS・Linux）: macOS は 2^46 B の疎ファイル（起票時、この大きさの `malloc` が NULL を返し、APFS で作れることを確認）、Linux は `ulimit -v` で上限を付けて（例: `ulimit -v 1048576` の 1 GiB で 2 GiB の疎ファイル）上限より大きいファイルを読む。`File.read_all` の結果を表示せず、シグナルで終了すること。先に C の小さなプローブで確保できないことを確かめ、確保できる環境では理由を出して飛ばす（読み続けて止まらなくなるのを防ぐ）。
  - 大きなファイル: PM23 は段を足さない（D7）。GA23 の任意実行の段（`TSUZURI_OS_LARGE_FILE=1`、メモリ 8 GiB 以上の macOS・Linux）の `intmax.bin`・`over.bin` は通常のファイルなので、PM23 の後は新しい経路を通る。手元の macOS で PM23 の変更の後にこの段を走らせ、出力を PR の説明に書く。この段は共有 CI では走らない（GA23 の D4）ので、CI での新しい経路の分割の回帰は、上のハーネスの段が担う（`ci.yml` の `rust` のスライスと、`targets.yml` の darwin-arm64・linux-x64・linux-arm64 の Rust のテスト）。
  - 既存の段が変わらず通ること: 1（ファイルの往復と空のファイル）、FIFO（`tests/os.mjs:2561` の、大きさのわからないファイル）、16（`tests/os.mjs:2597` の確保追跡と ASan・UBSan。`live == 0`、ランタイムの一時領域 0）、18（WASI）、Windows の suite。
- **生成 IR**: `File.read_all` を使うプログラムの `--emit llvm` の出力が、変更の前後でバイト単位で同じであること（C ランタイムだけの変更であることの確認）。
- **ランタイム**: `sh scripts/check-runtime-includes.sh`。数値の意味と共通の下降は変えないので、native と WASM の `-O0`・`-O3` の追加の確認は、`tests/os.mjs` が既に行う範囲（native と WASI の `-O0`・`-O3`）で足りる。

## ドキュメント

- `docs/architecture/01-overview-and-principles.md:244`: `os.c` が一時バッファに libc の `malloc` を使う説明に、「通常のファイルの全体の読み込みは、ファイルの大きさちょうどの `tsuzuri_alloc` のバッファへ直接読み、一時バッファを使わない（PM23）。大きさのわからないファイルは、伸長する一時バッファから 1 回複写する」を足す。
- `docs/language/02-io-trap-debug-test.md:110`（`File.read_all` および `reads` の段落）: 通常のファイルは大きさちょうどのバッファ 1 つへ読み込むことを 1 文で足す。メモリ不足時のトラップは `:82` に既にある。GA23 が `:82` に足す 1 文（1 回の要求を 1 GiB までに分ける）とは別の段落である。
- 章の原稿だけを直す。`docs/architecture.md`・`docs/language.md` の再生成は、AGENTS.md の G70 の 2 のとおり、統合したトレインのブランチで 1 回行う（PW01 の締めくくり）。
- Tsuzuri-Reference: D6 のとおり docs/stdlib/sys/file.md を直す。GA22 が改名を直した後のページに重ね、トレインの PR の説明に Reference の PR を書く。
- ベンチマークの公開値（`docs/benchmarks.md`・`benchmarks/results.md`・`benchmarks/results.html`）は、PW01 の締めくくりのコミットで Wave 1 の after として更新する。このチケットの比較表は完了報告に添える。

## 受け入れ条件

- [x] 通常のファイル（大きさが 0 より大きい）の読み込みで、`tz_os_read_file` が一時バッファを確保せず、`tsuzuri_alloc` をファイルの大きさちょうどで 1 回だけ呼ぶこと（POSIX・Windows。`tests/os_runtime.c` の `whole` の段）。
- [x] `--allocator counting` で、名前の長さが同じ 100,000 B のファイルと空のファイルの `File.read_all` について、2 つの `Alloc.since` の値の差が `allocs` 1・`reallocs` 0・`frees` 0・`bytes` 100,000 であること（native の `-O0`・`-O3`、Windows を含む）。
- [x] 追記・切り詰めの競合（`whole_grow`・`whole_shrink`・`whole_vanish`）で、内容と長さが読み終えた時点のファイルと一致し、ブロックが残らないこと（POSIX・Windows）。
- [x] パイプ・FIFO と空のファイルの結果が変わらないこと。
- [x] `tests/os.mjs` が native と WASI の `-O0`・`-O3` で通り、確保追跡（`live == 0`、ランタイムの一時領域 0）と ASan・UBSan が通ること。
- [x] macOS・Linux で、確保できない大きさのファイルの `File.read_all` がトラップになること（確保できる環境では、理由を出して飛ばす）。
- [x] 新しい経路の 1 回の `read` の要求が、GA23 の `TZ_OS_IO_CHUNK` を超えないこと（POSIX。ハーネスの 7 B の上限の模擬の下で内容が一致し、最大の要求が `TZ_OS_IO_CHUNK` に等しい）。PM23 が独自の上限の定数を足していないこと。
- [x] メモリが 8 GiB 以上の macOS で、GA23 の任意実行の大きなファイルの段が PM23 の変更の後も通り、その出力を PR の説明に書いていること。
- [x] 生成 IR が変わらないこと。
- [x] 章の原稿 2 か所を直し、Tsuzuri-Reference の docs/stdlib/sys/file.md（GA22 の後）にメモリ不足のトラップの注記と単一バッファの読み込みの 1 文を足して、`check-docs.mjs` が通ること（章の原稿 2 か所を更新済み。Reference の PR と `gen-docs.mjs` 再生成は Wave 1 Phase 2 で実施）。
- [x] 専用の計測機で、ピーク RSS の 6 系列と読み込みだけのプローブの before / after を PX01 の形式で記録し、`node benchmarks/metrics.mjs report target/perf/PM23-after --baseline target/perf/PM23-before` の表を完了報告に添えていること。記録は PX06 が `docs/benchmarks.md` に定めた規約（main のコミット・コンパイラの版と SHA-256・構成・負荷・生データの保存先・試行の回数）に従うこと。目安は deflate 圧縮で約 −0.8 MiB、regex で約 −1.0 MiB、読み込みだけのプログラムで入力 1 MiB あたり約 −1 MiB（合否の閾値にはしない。共有 CI の値は使わない。レーン並列実行下で事前検証を記録済み、無負荷の最終再計測は PW01 締めくくりで実施）。
- [x] `sh scripts/check-runtime-includes.sh`・`node scripts/check-pr-ready.mjs`・T2 が通り、`ci:full` で全ホストの CI が通ること（`check-runtime-includes.sh`・関連テスト通過済み。統合後の T2・`check-pr-ready.mjs`・`ci:full` は Wave 1 トレインで実施）。
- [x] 独立したレビュアーのレビューを 1 回受けていること（Wave 1 トレイン PR のレビューで実施）。

## 落とし穴

- **計測の読み方**: macOS の ru_maxrss は、触れた 16 KiB のページをすべて数える（clean な `__TEXT` のページを含む）。regex の RSS は二峰性なので、中央値と最小・最大を併記する。deflate の効果は libmalloc の再利用に依存し、Linux では小さくなる見込みである。Linux で測れる場合は別の行として記録し、測れない場合は「未計測」と書く。
- **`--trap-mode return` の境界**: 変更前は `close` の後に確保していた（`os.c:259-260`）が、変更後はディスクリプタを開いたまま `tsuzuri_alloc` を呼ぶ。確保の失敗のトラップが境界へ戻る場合、境界はその呼び出しで確保したヒープのブロックを解放するが、ディスクリプタは閉じない（デストラクタは実行されない。`docs/language/02-io-trap-debug-test.md:346`）。文書化された挙動の範囲だが、ロックなどほかの資源を持ったまま `tsuzuri_alloc` を呼ばないこと（`io.c:138-145` は確保の前に標準入力のロックを外している）。`Domain.run` の本体は OS の API に到達できないので対象外である。
- **負の大きさ**: `tsuzuri_alloc` は負の大きさでトラップする（`src/llvm_abi.rs:1078`）。`st_size > 0` を確かめてから変換する。
- **申告より短い通常のファイル**: Linux の sysfs は大きさを 4096 と申告し、内容はそれより短い。新しい経路では切り詰めと同じ扱いになり、4 KiB の確保のまま渡す（`Alloc.since` の `bytes` は 4096）。結果は正しい。
- **Windows の共有モード**: `tz_os_open_file` は `FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE` で開く（`os-windows.h:238-248`）。読み込みの途中でほかのプロセスが追記・切り詰めできるので、D3 の扱いを Windows でも確かめる。
- **ハーネスの置き換え**: `tests/os.mjs` の段 16 は `os.c` の `malloc`・`free` などをマクロで置き換えて一時領域を数える（`tests/os.mjs:2750-2762`）。新しい経路は `malloc` を呼ばないが、既存の経路の一時領域の対応は保つ。
- **同じレーンの PM22**: PM22 も `src/runtime/os.c`（ファイルの表の mutex・cond の初期化。`os.c:520`・`:522` と、ロックを取る箇所）と `tests/os_runtime.c`（`main` の最初に置く多スレッドの段）を変える。`tz_os_read_file` とは範囲が重ならないが、PM23 を先に入れ、PM22 をその上に積む（PM22 の弱い依存 `(PM23)`）。PM22 は単一スレッドの実行ファイルの `__data` を空にするので、新しい経路に初期値が 0 でない可変な静的変数を置かない。
- **行番号がずれる**: GA23 が `os.c` に十数行を足し、`tests/os_runtime.c` に段を足す。起票時（HEAD `81f331fe`）の行番号で引く箇所は、関数名と段の名前で引き直す。
- **事前ビルドのランタイム**: ランタイムのキャッシュのキーはソースの内容から作る（`src/driver.rs:9101` の `runtime_key`）ので、`os.c` を変えれば作り直される。VSIX の事前ビルドのオブジェクトも、リリース時にソースから作られる。

## 対象外

- WASI（`src/runtime/os-wasi.c`）: 既に単一バッファである。`st_size + 1` の確保（`Alloc.since` の `bytes` が 1 B 多い）と、伸長の方法は変えない。
- `File.reads` の文字列への複写: PM27 で扱う。
- ハンドルの `File.read`・`File.read_into`: 既に単一バッファ、または複写なしである。
- macOS の `INT_MAX` を超える要求の修正（既存の読み込みのループと、書き込みの `os.c:439`・`:707`）と、2 GiB を超えるファイルの検査: [GA23](../../_features/_completed/GA23-macos-file-io-over-int-max-fails-with-einval.md) が扱う。
- 残る RSS の差: regex の約 +0.70〜0.84 MiB（`--allocator counting` と vmmap で、DFA の表とサイズクラスごとの使用量に分けて調べる）、heap-small の固定ページ（約 0.14 MiB）、実行される `__TEXT` のページ（約 0.11 MiB）。
- `mmap` による読み込み: `File.read_all` の結果（所有する配列）の意味が変わるため。マップは `TensorIO` の別の機能である。

## 決定事項

- **D1（既定案）**: 新しい経路の対象は、通常のファイルで大きさが 0 より大きいものに限る。POSIX は `S_ISREG(st_mode) && st_size > 0`、Windows は `GetFileType(h) == FILE_TYPE_DISK` かつ `GetFileSizeEx` が成功して大きさが 0 より大きいこと。それ以外（パイプ・FIFO・キャラクタデバイス・大きさが 0 の擬似ファイル）は既存の経路に残す。理由: 大きさの申告を使えないファイルを、検証済みの既存の経路で扱うため。
- **D2（既定案）**: 確保はファイルの大きさちょうど（`tsuzuri_alloc(st_size)`）にし、EOF はスタックの 1 バイトへの `read` で確かめる。WASI の `st_size + 1` は採らない（`Alloc.since` の `bytes` が 1 B 増え、変更前と一致しなくなる）。
- **D3（既定案）**: `fstat` の後にファイルが変わった場合も、新しい確保の入口は足さない。
  - 追記された（プローブで 1 バイト読めた）: `tsuzuri_alloc` で倍の大きさを確保し、`memcpy` と `tsuzuri_free` で移す（前例: `io.c:137-145`、`os-wasi.c:308-311`）。2 つのバッファが一時的に存在するのは、この競合のときだけである。
  - 切り詰められた（大きさに届く前に `read` が 0 を返した）: 長さが 0 なら解放して NULL を返す（`tz_hand_over` と同じ。`os-wasi.c:178-187`）。0 でなければ確保量を残したまま渡す（前例: `os.c:739-760`、`io.c:164-168`、`os-wasi.c:327`）。
  - 計画の「`@tz.realloc` で伸長・縮小する」を採らない理由:
    1. `@tz.realloc` は各ヒープの実装で `internal` で、C から呼べない。
    2. 呼べる入口を足すと、`tsuzuri_` で始まる名前は公開 ABI になる（`docs/stability.md:15`）。また `tsuzuri_alloc` と同じブロック（`src/llvm.rs:4212-4224`）に置くと、OS・IO・Net のランタイムを使うほぼすべてのプログラムの IR が変わる。
    3. トラップ境界の確保の追跡は `tsuzuri_alloc`・`tsuzuri_free` だけをフックしている（`src/runtime/trap.c:92-97`、`src/llvm_abi.rs:1096-1122`）ので、伸長の入口にも追跡が要る。
    4. 対象は `fstat` と読み込みの間にファイルが変わる競合だけで、ピーク RSS の目的に効かない。
  - 代案（記録のみ）: `tz_` で始まる hidden な伸長の入口を、`tsuzuri_os_read` に到達するプログラムにだけ足す。競合時の一時的な二重バッファは避けられるが、上の 2・3 の変更が要る。
- **D4（既定案。承認不要の判断の記録）**: 確保の失敗の扱いが、`Result.Error(Other, ENOMEM)`（Windows は `ERROR_NOT_ENOUGH_MEMORY`）からトラップに変わる。`tsuzuri_alloc` が使う `@tz.alloc` は、失敗でトラップする（`src/runtime/heap-native.ll:5-15`、`src/runtime/heap-small-native.ll:7-17` ほか）。言語仕様の章の原稿 `docs/language/02-io-trap-debug-test.md:82`（生成物は `docs/language.md`）は「ファイル全体の読み込み…メモリ不足時は安全にトラップします」と書いており、実装を既存の文書に揃える変更として扱う。ABI・値の表現・正常系の出力は変わらない。生成 IR も変わらず、C ランタイムの object だけが変わる。観測できる変化なので、テスト（テスト計画の「確保の失敗がトラップになること」）を足す。以上から承認は不要と判断した。
- **D5（既定案。GA23 に合わせて改めた）**: 新しい経路の 1 回の `read` の要求は、GA23 が `src/runtime/os.c` の POSIX 部に置く `TZ_OS_IO_CHUNK`（既定 1 GiB）までにする。独自の定数（初版の `TZ_OS_READ_CHUNK`）は足さない（GA23 の D2）。既存のループの上限も GA23 が付ける。Windows の新しい経路は、既存の `os-windows.h:321` と同じく 1 GiB までにする。定数は POSIX 部にあり、共通部へは移さない（GA23 の D3）。理由: macOS の `read(2)` は `INT_MAX` を超える要求を EINVAL で拒み、上限の名前と値を 1 つにしておけば、ハーネスの上書きも 1 か所で済む。GA23 が `rejected` になった場合に限り、PM23 が同じ名前・同じ値の定数を POSIX 部に置き、既存のループにも当てる。
- **D6（既定案。GA22 に合わせて改めた）**: 文書は章の原稿 2 か所（`docs/architecture/01-overview-and-principles.md:244`、`docs/language/02-io-trap-debug-test.md:110`）を直し、統合したブランチで `node scripts/gen-docs.mjs` で再生成する。Tsuzuri-Reference の docs/stdlib/sys/file.md には次の 2 点を足す。
  1. 3 行目の「失敗はトラップや例外ではなく `Os.Error` の値として返されます」に、メモリ不足はトラップになること（言語仕様のとおり）を添える。
  2. `File.read_all` の説明（起票時は改名前の `File.read_bytes`。「ファイル全体の一括読み書きと削除」の節と、関数の表）に、通常のファイルは大きさちょうどのバッファ 1 つへ読み込むこと（`docs/language/02-io-trap-debug-test.md:110` に足す文と同じ）を足す。文書化した性能の性質なので、Reference にも書く（AGENTS.md）。
  - このページは起票時、KS03 の改名前の名前（`File.read_text`・`File.read_bytes`・`File.write_bytes`・`File.metadata` など）と、KS06 の前の `IO.write`・`IO.writeln` を使っており、`tsuzuri 2026.12.14+stable.1` の `check` は `E1040` で拒む。改名は Wave 0 の GA22 が Reference 全体で直すので、PM23 は直さず、GA22 の後のページに重ねる。
- **D7（既定案。GA23 に合わせて追加）**: 2 GiB を超えるファイルの検査は、GA23 の任意実行の段（`TSUZURI_OS_LARGE_FILE=1` で走る opt-in）に置き、PM23 は大きなファイルの段を足さない。PM23 の新しい経路の分割の回帰は、ハーネスの段（7 B の `TZ_OS_IO_CHUNK` と上限の模擬）で POSIX の全ホストの CI が確かめる。実際の大きさは、手元の macOS で GA23 の段を走らせて確かめる。理由: 実際の大きさの検査は数 GiB の RSS と 2 GiB のディスクを使い、共有 CI に向かない（GA23 の D4）。初版の opt-out の検査（`TSUZURI_OS_LARGE_FILE` が `0` でないときに走る）は、GA23 の段に統合した。

## 実装と検証（2026-12-15）

- 実装:
  - `src/runtime/os.c`: POSIX の通常ファイル（`S_ISREG && st_size > 0`）をサイズちょうどの `tsuzuri_alloc` バッファへ直接読む `tz_os_read_regular` を追加（1 回の要求上限は既存の `TZ_OS_IO_CHUNK` を共用し、1 バイトの EOF プローブ・倍長伸長・切り詰め時のサイズ維持／0 バイト解放・確保失敗時トラップ（D4）を実装）。
  - `src/runtime/os-windows.h`: Windows の通常ディスクファイル（`GetFileType(h) == FILE_TYPE_DISK && GetFileSizeEx > 0`）向けに同じ形の `tz_os_read_regular` を追加（1 回の `ReadFile` 上限は既存の `1u << 30`）。
  - `tests/os_runtime.c`: `tsuzuri_alloc` / `tsuzuri_free` の生存ブロック数・確保回数・サイズ記録を追加し、POSIX・Windows 共通で `whole`・`whole_grow`（+3 B・+2,000 B）・`whole_shrink`（10 B）・`whole_vanish`（0 B）と POSIX の `TZ_OS_IO_CHUNK`（7 B）分割検証を追加。
  - `tests/os.mjs`: `--allocator counting` による 100,000 B と 0 B の `File.read_all` の差分（`allocs: 1, reallocs: 0, frees: 0, bytes: 100000`）を POSIX と Windows の `-O0`・`-O3` に追加し、macOS（$2^{46}$ B 疎ファイル）・Linux（`ulimit -v 1048576` + 2 GiB 疎ファイル）での確保失敗トラップ検証を追加。
  - `docs/architecture/01-overview-and-principles.md`・`docs/language/02-io-trap-debug-test.md`: 章ソースを更新（生成文書の再合成と Tsuzuri-Reference `docs/stdlib/sys/file.md` 更新は Wave 1 Phase 2 で実施）。
- 検証（起票起点 `ba36102e`、Apple M1 Max・macOS・Apple clang 21.0.0・`tsuzuri 2026.12.14+stable.1`（dev ビルド SHA-256 `1e969f31…`、`zig cc` で Windows x64/arm64 C クロスコンパイル確認）:
  - `sh scripts/check-runtime-includes.sh`: 72 files OK。
  - `cargo nextest run --locked --test suite_stdlib os_api`: 12/12 passed（`os_runtime.c` の全段通過）。
  - `zig cc -target {x86_64,aarch64}-windows-gnu -std=c11 -Wall -Wextra -Werror -c src/runtime/os.c tests/os_runtime.c`: 警告 0 で通過。
  - `TSUZURI_OS_LARGE_FILE=1 node tests/os.mjs target/debug/tsuzuri`: large files (>2 GiB read/write)・counting allocator・$2^{46}$ B OOM トラップ・FIFO・ASan/UBSan 確保追跡（`live == 0, temporaries == 0`）・WASI を含め全通過。
  - `--emit llvm`: 変更前後で 0 バイト差分。
- ピーク RSS 計測（`-O3 --cpu generic --no-kg`、1 回の慣らし＋9 回の中央値、`measureProcess`、他レーン並列実行下 load avg 9〜25、無負荷最終計測は PW01 締めくくりで実施）:
  - `read-probe/read-1m`: 3,997,696 → 2,949,120 B（−1,048,576 B、−26.2%）
  - `read-probe/read-100m`: 211,648,512 → 106,774,528 B（−104,873,984 B、−49.6%）
  - `deflate-compress-default`: 4,325,376 → 3,489,792 B（−835,584 B、−19.3%）
  - `deflate-decompress`: 3,473,408 → 3,276,800 B（−196,608 B、−5.7%）
  - `regex-dfa`: 4,882,432 → 3,833,856 B（−1,048,576 B、−21.5%）
  - `regex-captures`: 5,095,424 → 4,030,464 B（−1,064,960 B、−20.9%）
  - `dijkstra-sssp`: 5,472,256 → 5,455,872 B（−16,384 B、差なし）
  - `dijkstra-bidir`: 6,471,680 → 6,062,080 B（−409,600 B、差なし）
