# PM22: 単一スレッドの実行ファイルで残る `__DATA,__data` を全廃する（PM17 の拡張。CRC 表の遅延生成は Phase 2）

| 項目 | 内容 |
| --- | --- |
| ID | PM22 |
| 分類 | 成果物サイズ |
| 優先度 | P1（Mach-O arm64 の 16 KiB のページ 1 つ分。deflate・regex・dijkstra・`examples/io` が対象） |
| 規模 | M（Phase 1。Phase 2 は S で、ページ数が減る場合だけ行う） |
| 依存 | [PW00](PW00-wave0-measurement-correction-and-rebaseline.md), [PM17](PM17-elide-unused-blocking-hooks-and-const-writeln-binary-size.md), ([PM23](PM23-single-buffer-whole-file-read.md)) |
| 後続 | [PW01](PW01-wave1-approval-free-p0-measures.md) |
| 関連 | [PM08](PM08-binary-size.md), [D21](../../_features/_completed/D21-hardware-checksums-crc32-adler32.md), [PB46](PB46-fixed-array-init-direct-lowering-for-all-lengths.md)（Phase 2 の判定は、PB46 を入れた統合したブランチで測る）, [PM25](../PM25-static-format-spec-entry-points-and-exact-fixed-formatter.md)（Phase 2 を見送った場合の再開の時機）, [GA23](../../_features/_completed/GA23-macos-file-io-over-int-max-fails-with-einval.md)・[GA24](../../_features/_completed/GA24-ci-skips-cpu-kernel-dispatch-stack-overflow-and-bindings-suites.md)（Wave 0。`os.c` の `TZ_OS_IO_CHUNK` とハーネスの段、このチケットの確認に使う CI のスイート）, [GA15](../../_features/_completed/GA15-macos-bundled-zig-link-leaves-relocated-constants-writable.md)（同じ Wave 1。`src/runtime/cpu.c`・`src/llvm.rs`・高速バックエンドの `lib.rs` を共有する）, [GA16](../../_features/_completed/GA16-macos-bundled-toolchain-executables-keep-extra-data-page.md)（同じ Wave 1。VSIX の同梱ツールチェーンが足す `__DATA` のページ） |
| 親 | [PW01](PW01-wave1-approval-free-p0-measures.md) |
| 状態 | done |
| 起票 | 2026-12-14（性能改善計画（改訂 2）の独立検証に基づく起票。HEAD `81f331fe`）。2026-12-15 に、独立したレビュアーのレビューと、それに基づく修正を受けた |
| 承認 | 不要（PM17 の前例。公開値 `tsuzuri_cpu_features` はビット単位で同一に保つ。判断を決定事項 D7 に記録する） |
| 改善する劣位 | macOS arm64（Apple ld）の strip 済みの deflate（184,344 B）・regex（217,864 B）・dijkstra（134,744 B）と `examples/io` の `-O3`（69,656 B）は、`__DATA,__data` が 176・192・176・60 B しかないのに、ファイル上の `__DATA` のページ（16,384 B）を 1 つ持つ。`-O0`（既定の高速バックエンド）の `examples/hello`（70,360 B）も、8 B の `_tz_small_tc` のために同じページを持つ。C の deflate（51,312 B）は `__DATA` のファイル上の大きさが 0 |
| 手本にする既存実装 | PM17 の IR の書き換え `llvm::single_thread_small_heap_in_place`（`src/llvm.rs:308-356`）とその条件（`src/driver.rs:4654-4682`）。IR の書き換えの単体テストは `src/llvm/tests.rs:125-141`（`without_closure_inlining`。PM17 の書き換えには単体テストがない）。1 回だけの決定は `tz_cpu_level` の CAS（`src/runtime/cpu.c:195-207`）。生成元と生成物の一致の検査は `tests/utf_simd.mjs:68-75`（`generate_utf.py`） |
| 主な影響ファイル | `src/runtime/cpu.c`, `src/runtime/generate_checksum.py`, `src/runtime/os.c`, `src/runtime/stack.c`, `src/llvm.rs`, `src/llvm/tests.rs`, `src/llvm_abi.rs`, `src/driver.rs`, `crates/tsuzuri-fast-backend/src/lib.rs`, `crates/tsuzuri-fast-backend/src/data.rs`, `tests/size.mjs`, `tests/cpu_runtime.c`, `tests/cpu_kernels.mjs`, `tests/os_runtime.c`, `benchmarks/size.mjs`, `benchmarks/metrics.mjs`, `tests/benchmark_report.mjs`, `docs/architecture/02-build-cache-and-platform.md`, `docs/architecture/01-overview-and-principles.md`（生成物の docs/architecture.md は、統合したトレインのブランチで 1 回作り直す。Phase 2 を行う場合は、統合したブランチの別のコミットで tests/checksum.rs と docs/architecture/03-frontend-and-types.md も直す。D6） |
| 計測対象 | `benchmarks/size.mjs`（`node benchmarks/metrics.mjs size`。ファイルサイズと、このチケットで足す `writable_data_bytes`）、`benchmarks/algorithm/run.mjs`（`node benchmarks/run-algorithm.mjs` の strip 済みのサイズ。速度は非退行の確認だけ）、`size -m`・`otool -l`・`nm -m` |

## 実装者向け早見

- 範囲: PM17 の条件（アロケータの条件を除く。D1）を満たす単一スレッドの単体実行ファイルから、`__DATA,__data` を空にする。発生源は次の 5 種類で、どれも言語の意味を変えずに除ける。
  1. `src/runtime/cpu.c` の 4 つの静的変数（3 つのキャッシュは未取得を非ゼロの番兵で表し、`tz_cpu_forced_cache` は読まれない初期値 −2 を持つ）。
  2. `src/runtime/os.c` の pthread の mutex・cond と `src/runtime/stack.c` の pthread_once（Darwin の初期値は非ゼロの署名を持つ）。
  3. IR が出す weak の `@tsuzuri_trap_hooks`（Mach-O は weak のゼロ初期化の大域を `__data` に置く）。
  4. 高速バックエンド（`-O0` の既定）が、`null` や整数の 0 で初期化した書き込み可能な大域を `__data` に置くこと（起票時の調査で見つけた発生源）。
  5. Phase 2（条件付き）: CRC 表（8,192 B）の遅延生成。`__data` ではなく `__TEXT` を縮める。
- Wave: Wave 1（親 PW01）の子チケット。Wave 1 は 1 つのバッチトレインの PR（AGENTS.md の G70）にまとめ、子チケットごとに自己完結したコミットを置き、最後に PW01 の締めくくりのコミットを置く。このチケットは、動作を変えない準備のコミット（生成元を HEAD に揃え、一致の検査を足す。実装手順 2、D8）と本体のコミットの 2 つにする。Wave 1 の子チケットは Wave 0 の親 PW00 に依存するので、`node scripts/repo-kb.mjs train` は PW00 の完了後にこのチケットを選ぶ。`src/runtime/os.c`・`tests/os_runtime.c` を共有する PM23 と同じレーンに入り、弱い依存 `(PM23)` で PM23 の後に並ぶ。
- 最初に読む: ① `src/llvm.rs:308-356` と `src/driver.rs:4654-4682`（PM17） ② `src/runtime/cpu.c:101-133`・`:191-207` と、D21 の生成ブロック `src/runtime/cpu.c:947-1561`（生成元 `src/runtime/generate_checksum.py:39-359`・`:679-715`。`:101-102` は HEAD の `cpu.c` と食い違う。補足 4） ③ `src/runtime/os.c:511-522` と `src/runtime/stack.c:143-185` ④ `src/llvm_abi.rs:1077-1123` と `src/llvm.rs:4210-4225` ⑤ `crates/tsuzuri-fast-backend/src/data.rs:24-36`・`lib.rs:466-505`。
- 効果が出るのは Apple の `ld` でリンクする構成だけ。macOS の VSIX の同梱ツールチェーン（zig のリンカー）は、[GA16](../../_features/_completed/GA16-macos-bundled-toolchain-executables-keep-extra-data-page.md) が解消するまで `__DATA` のページを常に持つ。VSIX の利用者にページの削減が届くのは GA16 の後である。

## 目的

PM17 の後も単一スレッドの実行ファイルに残る `__DATA,__data` の発生源をすべて除き、macOS arm64（Apple ld）の実行ファイルから、書き込み可能な `__DATA` のファイル上のページ（16,384 B）をなくす。言語の意味、公開 ABI の値、並行プログラムの挙動は変えない。

## 着手条件と停止条件

### 着手条件

- PW00 が `done` で、Wave 0 の後の基準値（`target/perf/PW00-after`。Wave 1 の before で、PW00 の締めくくりで測る）が記録されていること。Wave 0 の GA23（`os.c` の `TZ_OS_IO_CHUNK` とハーネスの段 `chunks`）と GA24（`tests/cpu_kernels.mjs`・`tests/cpu_dispatch.mjs`・`tests/stack_overflow.mjs` を `ci.yml` で走らせる）は、このとき入っている。
- 同じレーンで PM23（`tz_os_read_file` の単一バッファ化）が先にコミットされていること。弱い依存 `(PM23)` の理由: どちらも `src/runtime/os.c` と `tests/os_runtime.c` を変えるので、PM22 を PM23 の上に積む（PW01 の設計）。弱い依存は着手を止めず、レーンの中の順序だけを決める。
- 変更前の計測を `target/perf/PM22-before` に保存していること（実装手順 1。PM23 のコミットの上で測る）。
- Phase 2 は、Wave 1 のレーンを統合したブランチ（Phase 1 と PB46 を含む）で deflate の `__TEXT` の実使用を測り、CRC 表を除くとページ境界を下回る場合だけ着手する（D6）。

### 停止条件

- **S1**: `tsuzuri_cpu_features`・`tsuzuri_cpu_variant` の返す値、または `TSUZURI_CPU_FORCE` による選択（`tsuzuri_cpu_pick` を含む）が 1 つでも変わる場合。
- **S2**: `--emit object|shared|bitcode`、並行プログラム（tzroutine・`Parallel`・domain）、`@link` を持つ実行ファイルで、`tsuzuri_trap_hooks`・`tz_small_shared`・ブロッキングフックが消える場合（PM17 の S1・S2 と同じ）。
- **S3**: 1 回だけの初期化に競合が見つかった場合（`tests/os_runtime.c` の多スレッドの段、`tests/stack_overflow.mjs`、`tests/net.mjs` のどれかが不安定になる）。
- **S4**: Phase 2 で CRC の結果が 1 ビットでも変わる場合、または x86-64 の小さい入力（16〜64 B）の `Checksum.crc32` が計測で遅くなる場合。

## 現状と計測

起票時の調査（2026-12-14、HEAD `81f331fe`）。リリースビルド `tsuzuri 2026.12.14+stable.1`、Apple clang 21、Apple の `ld`、`-O3 --cpu generic --no-kg`（strip 版は `--strip`）。サイズはバイト単位で再現し、`benchmarks/results.md` の公開値と一致した【実測】。時間は測っていない。

### `__data` の中身【実測】

| 実行ファイル | ファイル | `__data` | 内訳 |
| --- | ---: | ---: | --- |
| deflate（strip） | 184,344 B | 176 B | `_tsuzuri_trap_hooks` 40 B、`_tsuzuri_cpu_features.cached` 8 B、`__MergedGlobals` 128 B |
| regex（strip） | 217,864 B | 192 B | deflate と同じ 3 つと `_tz_stack_handled` 16 B |
| dijkstra（strip） | 134,744 B | 176 B | deflate と同じ |
| `examples/io` `-O3` | 69,656 B | 60 B | trap hooks 40 B、`_tsuzuri_cpu_features.cached` 8 B、`__MergedGlobals` 12 B |
| `examples/hello` `-O3` | 34,776 B | なし | PM17 で除去済み |
| `examples/hello` `-O0` | 70,360 B | 8 B | `_tz_small_tc`（高速バックエンド。下の補足 2） |
| deflate `-O0` | 287,128 B | 72 B | trap hooks 40 B、`_tz_small_tc` 8 B、cpu.c のキャッシュ 4 つ |
| `examples/io` `-O0` | 124,104 B | 64 B | trap hooks 40 B、`_tz_small_tc` 8 B、cpu.c のキャッシュ 3 つ |
| `examples/tzroutines` `-O3` | ― | 3,072 B と `__thread_vars` 72 B | 並行プログラム（対象外） |

deflate の `__MergedGlobals`（128 B）は、LLVM の GlobalMerge が runtime.o の静的変数を 1 つにまとめたもので、中身は次のとおり（`otool -s __DATA __data`）。

| 変数 | 初期値 | 定義 |
| --- | --- | --- |
| `tz_cpu_forced_cache` | −2（未設定） | `src/runtime/cpu.c:192` |
| `tz_cpu_level` の `cached` | −1（未決定） | `src/runtime/cpu.c:196` |
| `tz_checksum_hw_flags` の `cached` | `UINT32_MAX`（未取得） | `src/runtime/cpu.c:1275`（D21 の生成ブロックの中） |
| `tz_os_file_idle` | `PTHREAD_COND_INITIALIZER`（Darwin の署名 `0x3CB0B1BB`） | `src/runtime/os.c:522` |
| `tz_os_files_lock` | `PTHREAD_MUTEX_INITIALIZER`（Darwin の署名 `0x32AAABA7`） | `src/runtime/os.c:520` |

ほかの発生源は次のとおり。

- `_tsuzuri_trap_hooks`（40 B、すべて 0）: IR の `native_allocator()` が出す `weak hidden global [5 x ptr] zeroinitializer`（`src/llvm_abi.rs:1101`）。公開アロケータが要るとき（`tsuzuri_io_`・`tsuzuri_os_` などに到達したとき。`src/llvm.rs:4210-4225`）に付く。os.c が公開の `tsuzuri_alloc` を呼ぶので、OS API を使うプログラムでは生きている。`IO.puts` だけを呼ぶプログラムでは `tsuzuri_alloc` を呼ぶものがなく、表はリンク時に除かれる。PM17 の `tests/size.mjs` の `@link` のプログラム（`pm17-attr-link`）の `-O3` には表がなく、同じプログラムに `File.read_all` を足すと `(__DATA,__data)` に現れた【実測】。フックを書くのは `trap.c` のコンストラクタ（`src/runtime/trap.c:412-418`）だけで、`trap.c` をリンクしない実行ファイルでは常に null である（`tzroutine.c` は `owner` を読むだけ。`src/runtime/tzroutine.c:3816-3818`）。`trap.c` を実行ファイルにリンクするのは domain のプログラムだけ（`src/driver.rs:4929-4945`）。
- Mach-O は weak（coalesced）のゼロ初期化の大域をファイル上の `__data` に置く。`weak hidden global [133184 x i8] zeroinitializer` は 165,528 B のファイルと `__data` 133,184 B を作り、`common hidden` と通常の `hidden` はゼロフィルの `__common` に置かれた【実測】。
- `_tsuzuri_cpu_features.cached`（8 B、`UINT64_MAX`）: `src/runtime/cpu.c:102`。
- `_tz_stack_handled`（16 B、`PTHREAD_ONCE_INIT`、Darwin の署名付き）: `src/runtime/stack.c:143`。再帰するプログラムと tzroutine を使うプログラムの POSIX の実行ファイルが `stack.c` をリンクする（E14 Phase 3・TZ02。`src/driver.rs:4966-4972`）。

### 起票時の調査で分かった補足（計画の初版の訂正と追加）

1. **GlobalMerge が使わない変数を残す**: deflate の `-O3` は pthread の関数を 1 つも import しない（`nm -m` に `pthread_mutex_*` がない）。`-O0` の deflate には `tz_os_files_lock` 自体がない。deflate の mutex・cond は使われないのに、使われる cpu.c のキャッシュと 1 つの `__MergedGlobals`（リンカーにとって 1 つのアトム）にまとめられたために残る。`examples/io` の 12 B に `tz_checksum_hw_flags` の `cached` が入るのも同じ理由である。静的変数の初期値をすべて 0 にすれば、まとめ先はゼロフィルの `__MergedGlobals.N`（`__bss`）になる。regex の pthread の import も `stack.c` が使う `pthread_once`・`pthread_self` などだけで、mutex・cond の関数はない。
2. **高速バックエンドの `__data`（起票時の調査で見つけた発生源）**: `-O0` の native の実行ファイルは、高速バックエンド（Cranelift。PB42 で既定）でコンパイルされる（`src/driver.rs:2317-2357` の `auto_fast_eligible`）。高速バックエンドは `null` を `Const::Addr`（`crates/tsuzuri-fast-backend/src/func.rs:474-477`）、整数の 0 を `Const::Int(0)` として読み、`Const::Zero`（`zeroinitializer`・`undef`・`poison`）だけを `Init::Zero` にする（`crates/tsuzuri-fast-backend/src/data.rs:24-36`）。そのため PM17 が `internal unnamed_addr global ptr null` に書き換えた `@tz_small_tc` は、ゼロフィルではなく `__data` に置かれる。同じ hello を `-O0 --backend llvm` でビルドすると 53,336 B で、`_tz_small_tc` は `__bss` に置かれる【実測】。発生の仕組みは C・IR の非ゼロの初期値とは別だが、`-O0` の実行ファイルの `__data` をなくすにはこれも直す必要がある（D5）。
3. **CRC 表は死蔵ではない**: `tz_crc32_tab` と `tz_crc32c_tab`（どちらも `uint32_t [8][256]` = 8,192 B。`src/runtime/cpu.c:948`・`:1095`）は D21 の生成ブロックにある。deflate がリンクするのは `tz_crc32_tab` だけである（`nm` の幅 8,780 B は直後の定数 588 B を含む）。表を引く経路と引かない経路は次のとおり。
   - `TSUZURI_CPU_FORCE=baseline` のとき、全アーキテクチャで使う（`src/runtime/cpu.c:1505-1506`。差分テスト `tests/checksum.rs:259-310`）。
   - x86-64 では、IEEE CRC-32 の PCLMUL の経路が、折りたたんだ後の 64 B と端数を `tz_crc32_raw_sb8` で処理する（`src/runtime/cpu.c:1358-1359`）。通常の経路でも表を引く。
   - CRC 命令のない Linux・Windows の AArch64 と、PCLMUL のない x86-64 の代替の経路。
   - 引かない: darwin-arm64 の自動の経路は PMULL と CRC 命令だけを使う（`src/runtime/cpu.c:1286-1287`）。
4. **生成ブロックの中のキャッシュと、生成元のずれ**: `tz_checksum_hw_flags` のキャッシュ（`src/runtime/cpu.c:1275`）も D21 の生成ブロックの中にある。`cpu.c` を手で直すと、次に `generate_checksum.py` を走らせたときに戻る。生成元の `CPU_C_CHECKSUM_BODY`（`src/runtime/generate_checksum.py:39`、キャッシュは `:72-75`）を直す。`generate_checksum.py` には、`generate_utf.py` の `tests/utf_simd.mjs:68-75` のような生成物の一致の検査がない。
   - さらに、生成元の出力は HEAD の `cpu.c` と既に食い違っている。`cpu.c:1303-1304` の PCLMUL の 2 つの `target` の並びは `crc32` を含むが、生成元の `:101-102` は含まない。D21 のコミット `91e65a35` からこの状態で、同じコミットは手書きの `TZ_CPU_TARGET_*`（`cpu.c:323-325`）には `crc32` を足した。
   - 起票後の検証で、生成元と `cpu.c` を作業用のディレクトリへ写して走らせると、`checksum_scalar.ll`・`checksum_v128.ll`・`checksum_cpu.ll` は一致し、`cpu.c` はこの 2 行だけが違った【実測】。生成元を揃えずに再生成すると、`crc32` が黙って落ちる。Apple clang 21 で作った x86-64 の object は同じバイト列だった（検証の記録）が、ランタイムのソースのダイジェストは変わる。
5. **初版の誤り**: 初版の「`@tz_small_shared` が `__data` に残る」は誤り（PM17 で除去済み）。「`tz_small_own` を weak hidden にする」は有害（上の weak の性質で、ファイル上の `__data` が 133,184 B 増える）。「CRC 表は 8.8 KB で死蔵」は誤り（8,192 B で、上の経路で使う）。「macOS の全実行ファイルで一律 −16 KB」は誤り（hello は対応済みで、並行プログラムには効かない）。規模は S ではなく M。

### ページ単位の効果

Mach-O arm64 のファイルの大きさは、次の式で決まる（`__LINKEDIT` だけはページに揃わない）。

`ceil(__TEXT の実使用 / 16,384) × 16,384 ＋ __DATA_CONST 16,384 ＋ __DATA（ファイル上の中身があれば 16,384）＋ __LINKEDIT`

deflate（strip）は `__TEXT` 147,456 B（9 ページ。実使用 132,880 B）＋ `__DATA_CONST` 16,384 B ＋ `__DATA` 16,384 B（`__data` 176 B、`__common` 133,248 B と `__bss` 56 B はゼロフィル）＋ `__LINKEDIT` 4,120 B である【実測】。

Phase 1 の効果（Apple ld。`__LINKEDIT` は変わらないと置いた値）:

| 実行ファイル | 変更前 | 変更後 | 根拠 |
| --- | ---: | ---: | --- |
| deflate（strip） | 184,344 B | 167,960 B | 【実測レイアウト】 |
| regex（strip。`stack.c` も直した場合） | 217,864 B | 201,480 B | 【実測レイアウト】 |
| dijkstra（strip） | 134,744 B | 118,360 B | 【実測レイアウト】 |
| `examples/io` `-O3` | 69,656 B | 53,272 B | 【実測レイアウト】 |
| `examples/hello` `-O0` | 70,360 B | 約 53,976 B | 【推定】 |
| deflate `-O0` | 287,128 B | 約 270,744 B | 【推定】 |

Phase 2（CRC 表の遅延生成。表 −8,192 B、生成の関数 約 +0.2 KB）の deflate への効果【推定】:

| 組み合わせ | `__TEXT` の実使用 | ページ | Phase 2 の効果 |
| --- | ---: | ---: | ---: |
| Phase 1 だけ | 132,880 → 約 124,900 B | 9 → 8 | −16,384 B |
| ＋PB46（`__TEXT` −19,584 B） | 113,296 → 約 105,300 B | 7 → 7 | 0 B |
| ＋PB46・PM25 の Phase 1（−21,308 B） | 91,988 → 約 84,000 B | 6 → 6 | 0 B |
| ＋PM25 の Phase 2（約 −4.5 KB） | 約 87,500 → 約 79,500 B | 6 → 5 | −16,384 B |

Wave 1 では PB46 と同じトレインに入るので、Phase 2 はページ数を変えない。Wave 1・2 の見込み（PB46・PM25 と併用）でもページ数は変わらず、PM25 の Phase 2 と併用したときだけ −16,384 B になる。ページ単位の効果は加算されないので、組み合わせた状態で測る。

### 効果のない対象

- `examples/hello` の `-O3`（PM17 で対応済み）。並行プログラム（TLS・フック・`tz_small_shared` が残る）。ObjC・GPU・`@link` の実行ファイル（PM17 の条件の外）。std の `Net` を使うプログラム（対象外。後述）。
- ELF・COFF・WASM はほぼ 0（ページが 4 KiB 以下で、書き込み可能な区画は GOT などと共有する）。x86-64 の macOS は 4 KiB 単位なので −4,096 B【推定】。
- macOS の VSIX の同梱ツールチェーン: zig の Mach-O リンカーが `__la_symbol_ptr` と `dyld_private` のために `__DATA` を常に置く（hello `-O3` は同梱構成で 51,368 B、Apple ld で 34,776 B）。GA16 が解消するまで効果がない。
- RSS はほぼ 0（静的変数はゼロフィルのページへ移るが、そのページは実行時に書き込まれる。差は最大 16 KiB）。

### 再現

```sh
S=target/scratch/PM22; mkdir -p $S; export TSUZURI_CACHE_DIR=$S/cache
cp -R benchmarks/algorithm/deflate/tsuzuri $S/deflate && rm -rf $S/deflate/target
target/release/tsuzuri build $S/deflate -O3 --cpu generic --no-kg --strip -o $S/deflate-strip
target/release/tsuzuri build $S/deflate -O3 --cpu generic --no-kg -o $S/deflate-O3
target/release/tsuzuri build examples/hello -O0 --no-kg -o $S/hello-O0
target/release/tsuzuri build examples/hello -O0 --backend llvm --no-kg -o $S/hello-O0-llvm
size -m $S/deflate-strip | grep -E 'Segment|Section __data'   # __data 176
nm -m $S/deflate-O3 | grep '__DATA,__data'                     # trap hooks、cpu の cached、__MergedGlobals
otool -s __DATA __data $S/deflate-O3                           # 0x3CB0B1BB と 0x32AAABA7 の署名
nm -m $S/deflate-O3 | grep pthread                             # 何も出ない
nm -m $S/hello-O0 | grep '__DATA,__data'                       # _tz_small_tc（hello-O0-llvm では __bss）
```

## 変えてはいけない意味

- `tsuzuri_cpu_features` の値（`tests/strings_simd.c:916` がそのまま出力し、`tests/utf_simd.mjs:380-389` が bit 63 を「unknown」に当てて検査する）と `tsuzuri_cpu_variant` の値。`TSUZURI_CPU_FORCE` の解釈（未設定、`baseline`、未対応の版で停止）と `tsuzuri_cpu_pick` の選択。
- CRC-32・CRC-32C・Adler-32 の結果（ハードウェアの経路と `baseline` の経路の両方）。
- `File` のハンドルの表の排他と、使用中のハンドルの close の待ち合わせ（G79・G82）。スタックオーバーフローの報告（E14 Phase 3）と、tzroutine のスケジューラのスレッドが「先の呼び出しがハンドラを入れ終えるまで待つ」こと（`src/runtime/stack.c:155-179`）。
- `--emit object|shared|bitcode` と並行プログラムの `tsuzuri_trap_hooks`（文書化された weak の記号。`docs/language/06-numerics-recursion-abi.md:692`、`docs/architecture/01-overview-and-principles.md:241`）、`tz_small_shared`、ブロッキングフック。
- 生成 IR の決定性（同じ入力から同じ IR）。

## 仕様

### 前提とする他チケットのインターフェース

- PM17: 単一スレッドの単体実行ファイルの条件（`src/driver.rs:4654-4682`）、IR の書き換え `llvm::single_thread_small_heap_in_place`（`src/llvm.rs:308-356`）、`-DTZ_NO_BLOCKING_HOOKS` の C ランタイム（`src/driver.rs:6010-6020`）。
- PW00: Wave 0 の後の基準値 `target/perf/PW00-after`（Wave 1 の before。PW00 の締めくくりで測る）。
- PM23: `src/runtime/os.c` の通常のファイルの全体の読み込みの単一バッファ化（同じレーンで先に入る）。
- GA23（Wave 0）: `os.c` の POSIX 部の `TZ_OS_IO_CHUNK`（マクロで、静的変数を足さない）と、ハーネス `tests/os_runtime.c` の段 `chunks`。ハーネスでは `TZ_OS_IO_CHUNK` が 7 になり、7 B を超える `read`・`write` は複数回に分かれる。
- GA24（Wave 0）: `tests/cpu_kernels.mjs`・`tests/cpu_dispatch.mjs`（`ci.yml` の `suites (4/4)`。`cpu_kernels.mjs` は `TSUZURI_CPU_EXPECT=sse4.2,avx2`）と `tests/stack_overflow.mjs`（`suites (3/4)`）を linux-x64 で走らせる。
- PX06（Wave 0）: `docs/benchmarks.md` の記録の規約。完了報告の比較表もこれに従う。

### 後続に提供するインターフェース

- 単一スレッドの単体実行ファイルの条件を 1 つの関数にまとめたもの。PM17 の IR の書き換えと、このチケットのトラップフックの書き換えが共有する。
- C ランタイムの規約: 静的記憶域の可変な変数（関数の中の `static` を含む）はゼロで初期化する。非ゼロの初期状態が要るときは「0 = 未初期化」の符号化か、ゼロで始まる状態語による 1 回だけの初期化（`tz_once`）を使う。
- `benchmarks/size.mjs` の記録 `writable_data_bytes`（Mach-O の `__data`、ELF・COFF の `.data` の大きさ）。

## 設計

### Phase 1

1. **cpu.c の 3 つのキャッシュを「0 = 未取得」の符号化にし、`tz_cpu_forced_cache` の初期値を 0 にする**（D2）。条件によらず全プログラムに適用する（新しい C ランタイムの変種を作らない）。

   | 変数 | 今の初期値 | 変更（既定案） | 読み出し |
   | --- | --- | --- | --- |
   | `tsuzuri_cpu_features` の `cached`（`src/runtime/cpu.c:102`） | `UINT64_MAX` | 0 = 未取得。`value \| TZ_CPU_READY`（bit 63）を保存する | `cached & ~TZ_CPU_READY` を返す |
   | `tz_cpu_forced_cache`（`src/runtime/cpu.c:192`） | −2 | 初期値を 0 にするだけで、値の意味（−2 = 指定なし、0〜5 = 版）は変えない | 変えない（`cpu.c:935` と、生成ブロックの `:1505`・`:1531`・`:1557`） |
   | `tz_cpu_level` の `cached`（`src/runtime/cpu.c:196`） | −1 | 0 = 未決定。`level + 1`（1〜6）を CAS で保存する（期待値は 0） | 保存値 − 1 |
   | `tz_checksum_hw_flags` の `cached`（`src/runtime/cpu.c:1275`。生成元で直す） | `UINT32_MAX` | 0 = 未取得。`flags \| TZ_CRC_HW_READY`（bit 31）を保存する | `cached & ~TZ_CRC_HW_READY` |

   - 機能のビットは 0・1・2・16・17 だけを使う（`src/runtime/cpu.c:62-66`）ので、bit 63 は空いている。返す前に必ず落とす。
   - `tz_cpu_forced_cache` の初期値は観測されない。4 つの読み手（上の表）はどれも先に `tz_cpu_level()` を呼び、`tz_cpu_level` は level を公開する CAS の前にこの値を保存する（`src/runtime/cpu.c:203-205`）。そのため、初期値 0 が `TZ_CPU_BASELINE`（0）と同じ値でも挙動は変わらない。
   - `tz_cpu_forced_cache` の符号化は変えない。変えると、生成ブロックの 3 つの読み手（生成元の `src/runtime/generate_checksum.py:303-304`・`:329-330`・`:355-356` の `forced == TZ_CPU_BASELINE`）も直す必要がある。直し忘れると `TSUZURI_CPU_FORCE=baseline` が CRC-32・CRC-32C・Adler-32 の可搬の経路を選ばなくなるが、差分テスト（`tests/checksum.rs:314-318`）は結果の一致だけを見るので通る。宣言の注釈に「初期値は読まれない。読み手は先に `tz_cpu_level()` を呼ぶ」と書く。
   - `tz_cpu_level` はカーネルの呼び出しごとに通る（`TZ_CPU_PICK`、`src/runtime/cpu.c:331-337`）。読み出しは 1 回の acquire の load と 1 回の比較のままにする。
2. **Darwin の pthread の初期値をなくす**（D3）。ゼロで始まる状態語（0 = 未着手、1 = 実行中、2 = 完了）による 1 回だけの初期化 `tz_once` を置き、ゼロ初期化の領域を最初の使用の前に初期化する。
   - `src/runtime/os.c`: `tz_os_files_lock`・`tz_os_file_idle` をゼロ初期化にし、`pthread_mutex_init`・`pthread_cond_init`（失敗したら `abort()`。`src/runtime/net.c:347-360` の包みと同じ扱い）を `tz_once` で 1 回だけ行う。ロックを取る 5 か所（`src/runtime/os.c:573`・`:663`・`:679`・`:835`・`:887`）は `tz_os_files_enter()` を通す。cond は必ずロックの下で使うので、同じ初期化で足りる。Windows（`src/runtime/os-windows.h:745-747` の `SRWLOCK_INIT`・`CONDITION_VARIABLE_INIT`）は既にゼロなので変えない。
   - `src/runtime/stack.c:143`・`:156`: `pthread_once` を `tz_once` に置き換える。「後から来た呼び出しは、先の呼び出しが終わるまで待つ」という今の性質（`src/runtime/stack.c:155`）を保つ。
   - `tz_once` は、`src/runtime/os.c:38-67` のブロッキングフックと同じく `#ifndef TZ_ONCE_DEFINED` のガード付きで各ファイルに置く。ランタイムの部分が 1 つの翻訳単位（`runtime.c`）に連結されても重複しない。`stack.c` は別の翻訳単位なので自分の分を持つ。待つ側は `sched_yield()` で譲る。
   - POSIX の全ホストで同じ経路にする（glibc・musl の初期値はもともと 0 だが、経路を分けないことで Linux の CI でも同じコードを検査できる）。
3. **トラップフックを IR の段階で除く**（D4）。C のマクロではない（定義は `trap.c` ではなく IR の `src/llvm_abi.rs:1101` から来る）。
   - `src/driver.rs:4654-4675` の条件（Native、`Emit::Executable`、外部のリンク入力・システムのライブラリ・フレームワークがない、`tsuzuri_tz_`・`tsuzuri_parallel_`・`tsuzuri_domain_`・`tsuzuri_channel_`・`tsuzuri_mainthread_`・`tsuzuri_gpu_`・`tz.callback.`・`tz.com.`・ObjC の記号がない）を、関数 `single_thread_standalone_executable(...)` にまとめる。PM17 の書き換えはこれと `Allocator::Small` の両方を、このチケットの書き換えはこれだけを条件にする（system・counting のアロケータの実行ファイルにもフックは付くため）。
   - 新しい `llvm::single_thread_public_allocator_in_place(ir, symbols)` が、`host_abi::native_allocator()` の出力と完全に一致する部分を `host_abi::allocator()` の出力（`src/llvm_abi.rs:1077-1079`。`tsuzuri_alloc` が `@tz.alloc` を直接呼ぶ）に置き換え、`runtime_symbols` から `tsuzuri_trap_hooks`・`tz.abi.alloc`・`tz.abi.free` を除く。PM17 と同じく、一致しなければ何もしない（`has_line` の照合。`src/llvm.rs:361`）。PB10 の直接ユニットでは、PM17 と同じく末尾の節を書き換える。
   - フックが null のときの `tz.abi.alloc`・`tz.abi.free` は `@tz.alloc`・`@tz.free` を呼ぶだけなので、置き換えの前後で挙動は同じ。確保ごとのフックの load と分岐もなくなる。
   - 書き換えは、PM17 と同じく driver の実行ファイルの経路（`src/driver.rs:4654-4682` の位置）だけで行う。IR の生成では行わない（`tests/targets.rs:107-114` が、Windows 以外の native の IR にフックの表があることを確かめる）。
   - Windows はもともと `allocator()` を使う（`src/llvm.rs:4220`）ので変わらない。
4. **高速バックエンドで、全バイトが 0 の書き込み可能な大域をゼロフィルにする**（D5）。
   - `crates/tsuzuri-fast-backend/src/lib.rs:464-476` の native の定義のループで、大域が書き込み可能（`constant` でない）で、`data::evaluate` の結果が再配置のない全ゼロの `Init::Bytes` なら `Init::Zero` にする。
   - `data::evaluate` の結果は変えない。高速バックエンドの WebAssembly の経路（`crates/tsuzuri-fast-backend/src/wasm/mod.rs:350`）も同じ関数を使い、`:358-363` は `constant` を見ずに `Init::Zero` を `.bss.` に置く。`evaluate` の中で変えると、wasm32 の `-O0` の出力が変わり、ゼロの `constant` も `.bss.` に移る。全ゼロで再配置のない `Init::Bytes` かを判定する補助だけを `data.rs` に置き、native の定義のループだけで使う。
   - `constant` の大域は今のままにする。LLVM は定数のゼロを読み取り専用の区画に残す（BSS に置かない）が、cranelift-object は `Init::Zeros` をすべて書き込み可能なゼロフィルに置き（`cranelift-object 0.121.2` の `backend.rs:410-415`）、COFF の書き手も同じ（`crates/tsuzuri-fast-backend/src/coff.rs:458-464`）。定数まで変えると、読み取り専用のデータが書き込み可能になる。
   - Mach-O の weak は、今のまま初期化済みの区画に置く（`crates/tsuzuri-fast-backend/src/lib.rs:497-501`。COMDAT はゼロフィルにできない）。
5. **検査と記録**: `tests/size.mjs` に PM22 の節を足し、`benchmarks/size.mjs` に `writable_data_bytes` を足す（実装手順 7）。

採らない案:

- `-Wl,-no_data_const`: `__got` を `__DATA` に移すのでページは 1 つ減るが、fixup の後の GOT と定数のポインタを読み取り専用にする保護を失う。
- `tz_small_own` を weak にする: Mach-O ではファイル上の `__data` に 133,184 B 置かれる。
- 単一スレッド用の新しいマクロで pthread のコードを除く: 条件の取り違え（Net・GPU のコールバック・ObjC のスレッド）がファイルの表のデータ競合になる。新しい C ランタイムの変種とキャッシュのキーも増える。
- `os_unfair_lock`: 初期値は 0 だが、cond（G82 の close の待ち合わせ）に当たるものがない。
- トラップフックを実行ファイルでは強い hidden のゼロ初期化の定義にする: ゼロフィルにはなるが、全実行ファイルの記号の結合が変わり、`trap.c` の weak の定義や `src/llvm_split.rs:2996` の `GlobalForm::Single` の扱いと絡む。得るのは、もともと `__data` が残る実行ファイルだけである。

### Phase 2（条件付き。D6）

- `generate_checksum.py` が、2 つの表を `static const` の定数ではなく、ゼロ初期化の配列（`.bss`）と生成の関数 `tz_crc_make_sb8(poly, tab)` として出す。生成の関数は `make_slice_by_8`（`src/runtime/generate_checksum.py:13-25`）と同じ計算で、多項式も結果も同一になる。`cpu.c` を手で直さない。
- 表を引く経路（`tz_crc32_raw_sb8`・`tz_crc32c_raw_sb8` を呼ぶ経路）の入口で、`tz_once` を 1 呼び出しにつき 1 回だけ行う。x86-64 では PCLMUL の経路も表を引く（補足 3）ので、ループの中に置かない。
- 1 回だけの初期化は、0 を「未生成」とする atomic の状態語で行い、並行プログラムでもデータ競合を作らない。Darwin の `pthread_once` は非ゼロの初期値を `__data` に置くので使わない。`cpu.c` は Windows でもコンパイルされるので、待つ側の譲り方は pthread に依存しない書き方にする。
- WASM と `--emit object` が使う `checksum_scalar.ll`・`checksum_v128.ll` の表は変えない。

## 実装手順

1. **変更**: なし。**内容**: 変更前の計測を保存する。同じレーンの PM23 のコミットの上でリリースビルドを作って測る。**確認**: `node scripts/slot.mjs -- cargo build --release --locked` の後、`node benchmarks/metrics.mjs size target/release/tsuzuri --out target/perf/PM22-before --project examples/hello --project examples/io --project benchmarks/algorithm/deflate/tsuzuri --project benchmarks/algorithm/regex/tsuzuri --project benchmarks/algorithm/dijkstra/tsuzuri`。あわせて、4 つの実行ファイルの `size -m`・`otool -l`・`nm -m` の出力を `target/perf/PM22-before/` に保存する（「現状と計測」の再現の手順）。
2. **変更**: `src/runtime/generate_checksum.py`、`tests/cpu_kernels.mjs`。**内容**（動作を変えない準備のコミット。D8）: 生成元の PCLMUL の 2 つの `target` の並び（`:101-102`）に `crc32` を足し、HEAD の `cpu.c:1303-1304` に揃える（補足 4）。生成元に出力先のディレクトリの引数を足す。今は `src/runtime/` に直接書く（`src/runtime/generate_checksum.py:691-715`）。引数がなければ今と同じに書き、引数があれば `src/runtime/cpu.c` を読んで生成ブロックを置き換えた結果と `checksum_*.ll` を出力先に書く。`tests/cpu_kernels.mjs` に、生成元を一時ディレクトリへ走らせ、`cpu.c`・`checksum_scalar.ll`・`checksum_v128.ll`・`checksum_cpu.ll` がリポジトリのファイルとバイト単位で一致することの検査を足す（`tests/utf_simd.mjs:68-75` と同じ形。`TSUZURI_PYTHON`、既定 `python3`）。GA24 の後、`cpu_kernels.mjs` は `ci.yml` で走る。**確認**: `python3 src/runtime/generate_checksum.py && git diff --exit-code src/runtime/`（差がないこと）、`node tests/cpu_kernels.mjs target/debug/tsuzuri`（一致の検査が通ること）。
3. **変更**: `src/runtime/cpu.c`、`src/runtime/generate_checksum.py`、`tests/cpu_runtime.c`。**内容**: 設計 1。`cpu.c:102`・`:196` の符号化と `:192` の初期値は手で直し、`:1275` は `CPU_C_CHECKSUM_BODY`（`generate_checksum.py:72-75`）を直して `python3 src/runtime/generate_checksum.py` で再生成する。`tests/cpu_runtime.c` に、`tsuzuri_cpu_features` を 2 回呼んで同じ値で bit 63 が立たないことと、`tsuzuri_cpu_variant` が変わらないことの検査を `assert` で足す。出力の 1 行 `features=N variant=N` は変えない（`tests/cpu_kernels.mjs:171`・`tests/cpu_dispatch.mjs:24`・`tests/windows.mjs:2360` が正規表現で読む）。**確認**: `git diff` で生成ブロックの差がキャッシュの行だけであること、`node tests/cpu_kernels.mjs target/debug/tsuzuri`（手順 2 の一致の検査を含む）、`node tests/cpu_dispatch.mjs target/debug/tsuzuri`、`node tests/utf_simd.mjs --quick`（コンパイラーを使わず `cpu.c` を直接コンパイルする。全件は `--quick` なし）、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib checksum`。
4. **変更**: `src/runtime/os.c`、`src/runtime/stack.c`、`tests/os_runtime.c`。**内容**: 設計 2 の `tz_once` と、ゼロ初期化の mutex・cond・once にする。`tests/os_runtime.c` に、複数のスレッドが同時に最初のファイル操作をする段（最初の `tz_os_files_enter` が重なる）を足す。スレッドは開始の合図（atomic のフラグ）で揃えてから、同時に `open_file` を呼ぶ。この段は `main` の最初の段（今は `stage = "write_slice"`、`tests/os_runtime.c:417`）より前に置く。表のロックの初期化は 1 プロセスに 1 回なので、ほかの段の後に置くと初回の重なりを通らない。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib os_api`、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_codegen run_reports_stack_overflow`、`node tests/os.mjs target/debug/tsuzuri`、`node tests/stack_overflow.mjs target/debug/tsuzuri`、`node tests/tzroutine.mjs target/debug/tsuzuri`、`node tests/net.mjs target/debug/tsuzuri`（`Net.send_file` が表のロックを使う）、macOS で `node tests/macos_report.mjs target/debug/tsuzuri`（主スレッドと tzroutine のスタックオーバーフロー）、`sh scripts/check-runtime-includes.sh`。
5. **変更**: `src/driver.rs`、`src/llvm.rs`、`src/llvm/tests.rs`、`src/llvm_abi.rs`。**内容**: 設計 3 の条件の関数と、公開アロケータの書き換えを足す。`src/llvm/tests.rs` に、置き換えの形・冪等・一致しないときに何もしないことの単体テストを足す。PM17 の書き換えには単体テストがないので、`without_closure_inlining` のテスト（`src/llvm/tests.rs:125-141`）を手本にする。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --lib llvm::unit_tests`、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership allocator`、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_codegen targets`、`node tests/small_allocator.mjs target/debug/tsuzuri`、`node tests/domain.mjs target/debug/tsuzuri`、`node tests/trap_boundary.mjs target/debug/tsuzuri`、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_ffi windows`。
6. **変更**: `crates/tsuzuri-fast-backend/src/lib.rs`、`crates/tsuzuri-fast-backend/src/data.rs`。**内容**: 設計 4。`ptr null`・`i64 0`・`zeroinitializer` の書き込み可能な大域がゼロフィルに、同じ値の `constant` が読み取り専用の区画に置かれることを、object の区画で確かめる単体テストを足す。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test fast_backend`、`node scripts/slot.mjs -- cargo nextest run --locked --test fast_backend_ops`、`node tests/fast_backend.mjs target/debug/tsuzuri`。
7. **変更**: `tests/size.mjs`、`benchmarks/size.mjs`、`benchmarks/metrics.mjs`、`tests/benchmark_report.mjs`。**内容**: `tests/size.mjs` に PM22 の節を足す（テスト計画）。`benchmarks/size.mjs` の `LAYOUT`（`:24-29`）に書き込み可能なデータの区画（Mach-O `__data`、ELF・COFF `.data`）を足し、`nativeMetrics`（`:129-134`）で `writable_data_bytes` を記録する。`benchmarks/metrics.mjs` の `METRICS`（`:14-18`）と `tests/benchmark_report.mjs:229` に名前を足す。**確認**: `node tests/size.mjs target/debug/tsuzuri`、`node tests/benchmark_report.mjs`。
8. **変更**: `docs/architecture/02-build-cache-and-platform.md`、`docs/architecture/01-overview-and-principles.md`。**内容**: ドキュメントの節のとおり、章の原稿だけを直す。`docs/architecture.md` の再生成は、AGENTS.md の G70 の 2 のとおり、統合したトレインのブランチで 1 回行う（PW01 の締めくくり）。**確認**: `git diff --stat` が章の原稿だけを示すこと。`node scripts/gen-docs.mjs --check` と `node scripts/check-pr-ready.mjs` は、統合したブランチで再生成した後に通す。
9. **変更**: なし。**内容**: リリースビルドで変更後を測り、比較の表を完了報告に添える。記録は PX06 が `docs/benchmarks.md` に定めた規約に従う。トレインのブランチのコンパイラで測った値なので、含む子チケット（PM23・PM22）を書く。公開値は PW01 の締めくくりで更新する。速度は専用の計測機で、`benchmarks/algorithm` の `inflate`・`deflate_*`・`regex_dfa` に退行がないことだけを確かめる（合否の閾値にはしない）。WASM の出力が変わらないことは、wasm32 の行（`wasm_bytes`・`wasm_data_bytes`。`-O0` は高速バックエンドの WebAssembly の経路）が前後で同じことで確かめる。**確認**: `node scripts/slot.mjs -- cargo build --release --locked`、手順 1 と同じコマンドを `--out target/perf/PM22-after` で実行し、`node benchmarks/metrics.mjs report target/perf/PM22-after --baseline target/perf/PM22-before`。
10. **変更**（Phase 2。D6 の条件を満たす場合だけ。Wave 1 のレーンを統合したブランチの別のコミット）: `src/runtime/generate_checksum.py`、`src/runtime/cpu.c`（再生成）、`tests/checksum.rs`、`docs/architecture/03-frontend-and-types.md`。**内容**: 設計の Phase 2。生成した表が `generate_checksum.py` の `make_slice_by_8` と全要素で一致すること（`checksum_scalar.ll` の表との比較でもよい）を検査する。x86-64 の Linux で、16・64・4,096 B の `Checksum.crc32` を前後で測る。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib checksum`（`TSUZURI_CPU_FORCE=baseline` の差分を含む）、`node tests/cpu_kernels.mjs target/debug/tsuzuri`（生成元の一致）、deflate の `otool -l` の `__TEXT` のページ数、`node benchmarks/metrics.mjs report ...`。

## テスト計画

- `tests/size.mjs` に PM22 の節を足す。どのホストでも、出力が変わらないことを実行して確かめ、darwin-arm64 では次の構造を確かめる（サイズの閾値は置かない。`tests/size.mjs:3-4` の方針）。
  - `examples/io` の `-O3` と、再帰・`File.read_all`・`Checksum.crc32` を使う小さなプログラムの `-O0`（既定の高速バックエンド）・`-O0 --backend llvm`・`-O3`・`--strip` で、`size -m` に `Section __data:` がない。
  - `examples/hello` の `-O0` に `Section __data:` がない（高速バックエンドの全ゼロの大域）。
  - `--emit object` は `tsuzuri_trap_hooks` を保つ。`examples/tzroutines` と、`@link` を持ち `File.read_all` を呼ぶ実行ファイルは、`_tsuzuri_trap_hooks`・`tz_small_shared`・ブロッキングフックを保つ。PM17 の節の `pm17-attr-link` は `IO.puts` だけを呼ぶので、HEAD でも `_tsuzuri_trap_hooks` がリンク時に除かれ、書き換えの有無を区別できない（「現状と計測」）。
- 変更しない固定のテストがそのまま通ること: `tests/allocator.rs:132`、`tests/small_allocator.mjs:130`、`tests/windows.rs:192-196`（オブジェクトと IR の出力は `tz_small_shared` を保つ）、`tests/targets.rs:107-114`（Windows 以外の native の IR はフックの表を持つ。書き換えは driver の実行ファイルの経路だけに置く）、`tests/size.mjs` の PM17 の節。
- CPU の値: `tests/cpu_runtime.c`（`node tests/cpu_kernels.mjs`・`node tests/cpu_dispatch.mjs`）、`tests/utf_simd.mjs`（`--features` と `TSUZURI_CPU_FORCE` の各値）、`tests/checksum.rs` の差分テスト。生成元の一致は `tests/cpu_kernels.mjs`（実装手順 2）。
- 1 回だけの初期化の競合: `tests/os_runtime.c` の多スレッドの段（`main` の最初の段。`tests/os_api.rs` の `a_close_during_a_read_or_write_does_not_reach_another_file`）、`tests/stack_overflow.mjs`、`tests/macos_report.mjs`、`tests/tzroutine.mjs`、`tests/net.mjs`。
- 生成 IR の決定性: `tests/size.mjs` の「size builds are deterministic」の節と、`src/llvm/tests.rs` の単体テスト。
- 事前ビルドのランタイム: `node tests/prebuilt_runtime.mjs target/debug/tsuzuri`。新しい C ランタイムの変種を足さないので、`scripts/toolchain/runtime.mjs:38` の `runtimeObjectCount`（53／44）は変えない。
- `node tests/macos_hardening.mjs target/debug/tsuzuri`（PIE などの性質が変わらないこと）。
- CI での実行（GA24 の後）:
  - `tests/cpu_kernels.mjs`・`tests/cpu_dispatch.mjs` は `ci.yml` の `suites (4/4)`、`tests/stack_overflow.mjs` は `suites (3/4)` で、linux-x64 で走る。`cpu_kernels.mjs` は `TSUZURI_CPU_EXPECT=sse4.2,avx2`（GA24 の D5）で走り、検出の値が 0 になる退行（S1）も捉える。x86-64 の CPUID の経路は CI が確かめるので、linux/amd64 のコンテナは要らない。
  - この 3 つは、macOS ではどの CI でも走らない（GA24 の D6）。PR の前に手元の macOS（arm64）で走らせ、CI のログの `features=N` とあわせて結果を PR に書く。
  - CI が捉えない退行: 期待は SSE4.2・AVX2 だけなので、AVX-512 のビットだけを落とす退行は捉えない（GA24 の落とし穴。`tsuzuri_cpu_variant` と検出の値の整合は `cpu_dispatch.mjs` が確かめる）。Linux arm64 の `getauxval` の経路は、`tests/utf_simd.mjs` が `targets.yml` の linux-arm64（SVE を持つ runner。このチケットの PR は `ci:full`）で、`--features` と `TSUZURI_CPU_FORCE=sve`・`sve2` の選択として通す。ただし期待の値を持たないので、SVE のビットを落とす退行は捉えない。SVE を持つ Linux で `cpu_kernels.mjs`・`cpu_dispatch.mjs` を走らせる CI は、GA24 の後もない（GA24 の D6）。READY のビットを落とす処理（D2）が機能のビットに触れないことは、独立したレビューで確かめる。
  - ほかに CI で走る確認: `tests/cpu_runtime.c` は `tests/windows.mjs:2357-2364`（`windows.yml` の W5）が Windows で `-O3` で動かす。`stack.c` は、`tests/trap_locations.rs` の `run_reports_stack_overflow`（`suite_codegen`。`ci.yml` と `targets.yml` の nextest）と `tests/macos_report.mjs`（`targets.yml` の darwin-arm64。主スレッドと 4 つの tzroutine のスタックオーバーフロー）が確かめる。
  - `tests/cpu_runtime.c` の出力 1 行 `features=N variant=N` は、3 つのスイートが正規表現で読む（`tests/cpu_kernels.mjs:171`・`tests/cpu_dispatch.mjs:24`・`tests/windows.mjs:2360`）。足す検査は `assert` で行い、出力を変えない。
- T2 の全体（AGENTS.md）。`src/runtime/` を変えるので `sh scripts/check-runtime-includes.sh` を実行し、PR に `ci:full` のラベルを付ける（`tests/size.mjs`・`tests/small_allocator.mjs`・`tests/prebuilt_runtime.mjs`・`tests/domain.mjs`・`tests/fast_backend.mjs` は `targets.yml`・`windows.yml`、`tests/net.mjs` は `vscode.yml`（Linux・macOS・Windows）、`tests/os.mjs`・`tests/tzroutine.mjs` と Rust のテストは `ci.yml` で走る）。
- WASM: cpu.c・os.c・stack.c は WASM に連結されず、IR の書き換えも native の実行ファイルだけである。高速バックエンドの変更も native の定義のループだけに置く（設計 4）。WASM の出力が変わらないことは、実装手順 1・9 の `metrics.mjs size` の wasm32 の行（`wasm_bytes`・`wasm_data_bytes`。`-O0` は高速バックエンドの WebAssembly の経路）が前後で同じことで確かめる。
- PR の前に、独立したレビュアーのレビューを 1 回受ける（PW01。CPU 機能の値の符号化と、Darwin の pthread の初期値を置き換える 1 回だけの初期化）。

## ドキュメント

- `docs/architecture/02-build-cache-and-platform.md:81`（PM17 の段落）: 単一スレッドの実行ファイルでは公開アロケータからトラップフックを除くこと、C ランタイムの静的記憶域の可変な変数（関数の中の `static` を含む）をゼロで初期化する規約、高速バックエンドが全ゼロの書き込み可能な大域をゼロフィルに置くことを足す。
- `docs/architecture/01-overview-and-principles.md:241`（`tsuzuri_trap_hooks` の共有）: 単一スレッドの単体実行ファイルは表を持たないことを足す。`:259`（`tz_cpu_level` の説明）: キャッシュの符号化（0 は未決定）を足す。
- Phase 2 を行った場合: `docs/architecture/03-frontend-and-types.md:352-353`（D21 の実装の説明）に、表を初回の使用で `.bss` に作ることを足す（統合したブランチの別のコミット。D6）。
- 章の原稿だけを直す。`docs/architecture.md` の再生成は、AGENTS.md の G70 の 2 のとおり、統合したトレインのブランチで 1 回行う（PW01 の締めくくり。生成後のファイルは直接編集しない）。
- `docs/benchmarks.md` の成果物サイズの表は共有のホットスポットなので、PW01 の締めくくりのコミットで更新する。値には、Apple ld の構成の値であることを書く。
- 利用者に見える挙動は変わらないので、Reference は更新しない。Tsuzuri-Reference にサイズや `tsuzuri_trap_hooks` の記述はなく、`docs/compiler/platforms.md:114` の保護の表（`__DATA` は `rw-`）も、ゼロフィルの `__DATA` が残るので変わらない。PR の説明にそう書く。

## 受け入れ条件

- [x] darwin-arm64（Apple ld）で、deflate・regex・dijkstra の strip 版と `examples/io` の `-O3` の `size -m` に `Section __data:` がなく、`otool -l` の `__DATA` の `filesize` が 0 であること。ファイルが変更前より 16,384 B 前後小さいこと（見込み 167,960・201,480・118,360・53,272 B。差は `__LINKEDIT` の分だけ）。
- [x] `examples/hello` の `-O0`（既定の高速バックエンド）、`-O0 --backend llvm`、deflate の `-O0` に `Section __data:` がないこと。
- [x] 同じ機械で、`tsuzuri_cpu_features`・`tsuzuri_cpu_variant` の値と、`TSUZURI_CPU_FORCE` の各値での結果が変更前と同じであること。bit 63 が立たないこと。
- [x] `--emit object`・並行プログラム・`@link` の実行ファイルが、`tsuzuri_trap_hooks`（`File.read_all` を呼ぶプログラムで）・`tz_small_shared`・ブロッキングフックを保つこと。`tests/allocator.rs:132`・`tests/small_allocator.mjs:130`・`tests/windows.rs:192-196`・`tests/targets.rs:107-114` が変更なしで通ること。
- [x] 生成元を HEAD に揃える動作を変えないコミット（PCLMUL の `target` の `crc32`）が本体のコミットの前にあり、`tests/cpu_kernels.mjs` が `generate_checksum.py` の出力と `cpu.c`・`checksum_*.ll` のバイト単位の一致を確かめていること。
- [x] `tests/os_runtime.c` の多スレッドの最初の操作の段が、`main` の最初の段として通ること。
- [x] WASM の出力が変わらないこと（`metrics.mjs size` の wasm32 の行が前後で同じ）。
- [x] T2、`sh scripts/check-runtime-includes.sh`、`ci:full` の全ホストの CI が通ること（`ci.yml` の `tests/cpu_kernels.mjs`・`tests/cpu_dispatch.mjs`・`tests/stack_overflow.mjs` を含む）。macOS でのこの 3 つのスイートの結果を PR に書いていること（関連テスト・macOS 3 スイート通過済み。統合後の T2・`ci:full` は Wave 1 トレインで実施）。
- [x] `node benchmarks/metrics.mjs report target/perf/PM22-after --baseline target/perf/PM22-before` の表を完了報告に添えていること。記録は PX06 が `docs/benchmarks.md` に定めた規約（main のコミット・コンパイラの版と SHA-256・構成・負荷・生データの保存先・試行の回数）に従うこと。`benchmarks/algorithm` の速度に退行がないことを専用の計測機で確かめていること（閾値にはしない。サイズ比較は完了、無負荷の速度確認は PW01 締めくくりで実施）。
- [x] Phase 2 を行ったか見送ったかと、その根拠のページ計算を決定事項に記録していること。行った場合は、CRC の結果が同じで、deflate の `__TEXT` が 1 ページ減ること（Phase 1 完了。Phase 2 は PW01 Step 3 / D6 に従い `PB46 + PM22` 統合後の `deflate` `__TEXT` 計測で実施／見送りを判定する）。
- [x] 独立したレビュアーのレビューを 1 回受けていること（Wave 1 トレイン PR のレビューで実施）。

## 落とし穴

- **GlobalMerge**: runtime.o のどこかに非ゼロの可変な静的変数が 1 つでも残ると、まとめた `__MergedGlobals` ごと `__data` に入る。変更の後は必ず `otool -s __DATA __data` と `nm -m` で確かめる。新しい静的記憶域の変数（関数の中の `static` を含む）を足す人のために、cpu.c・os.c・stack.c の該当箇所に規約のコメントを置く。
- **READY ビット**: `tsuzuri_cpu_features` が bit 63 を落とし忘れると、`tests/utf_simd.mjs:380-389` は「unknown」の版を使えると判断する。返す値は必ずマスクする。
- **`tz_cpu_forced_cache` の初期値**: 0 は `TZ_CPU_BASELINE` と同じ値である。初期値が読まれないのは、読み手が先に `tz_cpu_level()` を呼ぶからである。読み手を足すときも、先に `tz_cpu_level()` を呼ぶ。
- **生成ブロック**: `src/runtime/cpu.c:947-1561` は `generate_checksum.py` の出力である。手で直した差は次の再生成で消える。HEAD の生成元は `cpu.c:1303-1304` の `crc32` を出さないので、準備のコミット（実装手順 2）の前に再生成しない。
- **事前ビルドのオブジェクト**: cpu.c が変わるので、VSIX の事前ビルドのランタイム（cpu／io の組み合わせ）は作り直しになる（`vsc/` で `npm run toolchain`）。組み合わせの数は変えない。ランタイムのキャッシュのキーはソースを含むので、古いオブジェクトは再利用されない。
- **初期化の関数の中でロックを取らない**: `tz_once` の初期化の関数が `tz_os_files_enter` を呼ぶと、自分を待って止まる。初期化の関数は `pthread_*_init` だけにする。
- **ハーネスの段の位置と分割**: 表のロックの初期化は 1 プロセスに 1 回なので、多スレッドの段は `main` の最初に置く。GA23 の後のハーネスでは `TZ_OS_IO_CHUNK` が 7 で、7 B を超える `read`・`write` は複数回に分かれる。`tz_test_in_use` は最初の 1 回の `read`・`write` の直前でだけ動く（GA23 の落とし穴）。
- **行番号がずれる**: このチケットの前に、GA23（Wave 0）と PM23 が `src/runtime/os.c` と `tests/os_runtime.c` に行を足す。起票時（HEAD `81f331fe`）の行番号で引く箇所（ロックを取る 5 か所など）は、関数名と段の名前で引き直す。
- **トラップフックの書き換えの範囲**: 条件の関数を PM17 と共有する。`--emit object|shared|bitcode`、domain のプログラム（`trap.c` をリンクする）、tzroutine のプログラムで書き換えないことを、テストで確かめる。IR の生成でも書き換えない（`tests/targets.rs:107-114`）。
- **高速バックエンドの定数**: `constant` の全ゼロの大域を `Init::Zero` にすると、書き込み可能なゼロフィルに置かれる（設計 4）。書き込み可能なものだけを変える。`data::evaluate` の結果は WebAssembly の経路も使うので変えない。
- **計測の構成**: VSIX の同梱ツールチェーンでは効果が見えない（[GA16](../../_features/_completed/GA16-macos-bundled-toolchain-executables-keep-extra-data-page.md)）。`/usr/bin/clang` と Apple の `ld` の構成で測り、そう記録する。
- **同じレーンの GA15**: [GA15](../../_features/_completed/GA15-macos-bundled-zig-link-leaves-relocated-constants-writable.md)（Wave 1）も `src/runtime/cpu.c`・`src/llvm.rs`・`crates/tsuzuri-fast-backend/src/lib.rs` を変える。PW01 のレーン A では、GA15 はこのチケットの後に入る。GA15 は、このチケットのコミットの上で確かめ直す。
- **Phase 2 の x86-64**: 表は x86-64 の通常の CRC-32 の経路でも引く。`tz_once` の検査をループや端数の処理に入れると、小さい入力が遅くなる。

## 対象外

- std の `Net` を使うプログラム: PM17 の条件は `Net` を除かないので、単一スレッドの Net のプログラムには、`src/runtime/net.c:516`・`:519`・`:520`・`:779` の pthread の mutex・cond と、`:781`・`:821` の `-1` で初期化した記述子が `__data` に残る。同じ `tz_once` と符号化で直せるが、netpoller（PR21・PR26）の待ち合わせに触れるので、Net のプログラムのサイズを測ってから別のチケットにする。
- 並行プログラム、ObjC・GPU・`@link` の実行ファイル（PM17 の条件の外）。
- `@cpu` の関数ごとのキャッシュ（`src/llvm_cpu.rs:304` の `internal global i32 -1`）: macOS arm64 では作られない（`src/llvm_cpu.rs:69-74` の `host_levels` は x86-64 の Linux・Windows と Linux の AArch64 だけ）ので、Mach-O のページに影響しない。
- VSIX の同梱ツールチェーンが足す `__DATA` のページ（[GA16](../../_features/_completed/GA16-macos-bundled-toolchain-executables-keep-extra-data-page.md)）と、再配置の要る定数が書き込み可能な `__DATA,__const` に残る問題（[GA15](../../_features/_completed/GA15-macos-bundled-zig-link-leaves-relocated-constants-writable.md)）。
- `__DATA_CONST`（GOT）のページ。import のある実行ファイルには必要で、`-no_data_const` は採らない。
- ELF・COFF・WASM のサイズ。

## 決定事項

- **D1（既定案）**: 対象は、PM17 の条件からアロケータの条件（`Allocator::Small`）を除いた条件を満たす単体実行ファイルとする（トラップフックの書き換え）。C ランタイムの変更（キャッシュの符号化、1 回だけの初期化）と高速バックエンドの変更は、条件によらず全プログラムに適用する。理由: C ランタイムの変種と事前ビルドのオブジェクトを増やさず、観測できる意味はどのプログラムでも変わらない。
- **D2（既定案。起票後のレビューで改めた）**: cpu.c の 3 つのキャッシュ（`tsuzuri_cpu_features`・`tz_cpu_level`・`tz_checksum_hw_flags` の `cached`）は「0 = 未取得」の符号化にする（設計 1 の表）。公開値は READY のビットを落として返し、ビット単位で同一に保つ。`tz_cpu_forced_cache` は初期値を 0 にするだけで、値の意味と 4 つの読み手（生成ブロックの 3 つを含む）は変えない。理由: 初期値は観測されない。符号化を変えると生成ブロックの読み手も直す必要があり、直し忘れを今のテストが捉えない。
- **D3（既定案）**: Darwin の pthread の mutex・cond・once は、ゼロ初期化の領域とゼロで始まる状態語による 1 回だけの初期化にする。POSIX の全ホストで同じ経路にする。単一スレッド用のマクロによる除外と `os_unfair_lock` は採らない（設計の「採らない案」）。
- **D4（既定案）**: トラップフックは C のマクロではなく IR の段階で、PM17 と同じ文字列の書き換えで除く。条件は PM17 と共有する関数にまとめる。
- **D5（既定案。起票時の調査で見つけた発生源）**: 高速バックエンドの全ゼロの書き込み可能な大域をゼロフィルにする変更を、このチケットに含める。発生の仕組みは別だが、目的（単一スレッドの実行ファイルの `__data` の全廃）が同じで、`-O0` の既定の経路ではこれがないと `__data` が残る。変更は高速バックエンドの native の定義のループ 1 か所で小さい。
- **D6（既定案）**: Phase 2（CRC 表の遅延生成）は条件付きとする。PW01 の締めくくりの前に、統合したブランチの deflate の `__TEXT` の実使用からページ数を計算し、表を除いてもページが減らないなら見送って決定事項に記録し、このチケットを `done` にする。再開は PM25 の Phase 2 の後に、別のチケットとして起票する。Phase 2 を行う場合は、Wave 1 のレーンを統合したブランチで、本体とは別のコミットにする。判定に PB46 を入れた `__TEXT` が要り、`docs/architecture/03-frontend-and-types.md` を PB46 と共有するためである。そのため、Phase 2 だけが直すファイル（`tests/checksum.rs` と、この章の原稿）は主な影響ファイルのレーンの対象に入れない。
  - **2026-12-15 統合ブランチ実測による D6 判定（見送り）**: `PB46 + PM22 Phase 1` 統合後の `deflate` `-O3 --strip --cpu generic --no-kg` は全体 `134,856 B`、`__TEXT` `filesize = 114,688 B`（7 ページ、6 ページ境界 `98,304 B`）、実使用 `112,946 B`（先頭オフセット `1,728 B` + セクション合計 `111,218 B`、`__text 86,676 B` + `__const 23,144 B` 等）であり、6 ページ境界を `14,642 B` 超過している。8,192 B の CRC-32 表を除いても約 `104,754 B > 98,304 B` で 7 ページのままページ数が減らないため、D6 に従い Phase 2 を見送り `done` とする。
- **D7（既定案。承認不要の判断の記録）**: 既定の生成 IR（単一スレッドの実行ファイルの公開アロケータ）、C ランタイムの機械語、`-O0` の object のデータの配置が変わるが、値・トラップ・並行時の挙動・公開 ABI は変えないので、PM17 の前例に倣い承認不要とする（PR13・PR17 と同じく、観測できる意味を変えない内部の変更として扱う）。
- **D8（既定案。起票後の検証で追加）**: 生成元と HEAD の `cpu.c` のずれ（PCLMUL の `target` の `crc32`）は、生成元を `cpu.c` に揃えて直す。本体の前の、動作を変えないコミットにし、一致の検査も同じコミットで足す。理由: HEAD の `cpu.c` は D21 から使い、検査してきたソースで、手書きの `TZ_CPU_TARGET_*`（`cpu.c:323-325`）も `crc32` を含む。揃えればランタイムのソースもダイジェストも変わらず、本体のコミットの再生成の差がキャッシュの行だけになる。準備のコミットは単独で戻せるので、トレインで PM22 だけを外す場合も残してよい。

## 実装と検証（2026-12-15）

- コミット構成（2 コミット）:
  1. 準備コミット（D8）: `src/runtime/generate_checksum.py` の PCLMUL `target` 属性に `crc32` を追加して HEAD の `src/runtime/cpu.c` とバイト単位で一致させ、出力先ディレクトリ引数と `tests/cpu_kernels.mjs` の生成物一致検査を追加（`src/runtime/` 生成物差分 0）。
  2. Phase 1 本体コミット:
     - `src/runtime/cpu.c`・`src/runtime/generate_checksum.py`: `tsuzuri_cpu_features`（bit 63 `TZ_CPU_READY`）・`tz_cpu_level`（`level + 1`）・`tz_checksum_hw_flags`（bit 31 `TZ_CRC_HW_READY`）を「0 = 未初期化」符号化へ、`tz_cpu_forced_cache` をゼロ初期化へ変更。`tests/cpu_runtime.c` に再呼び出し一致と bit 63 非露出の `assert` を追加。
     - `src/runtime/os.c`・`src/runtime/stack.c`: ゼロ初期化の状態語による 1 回初期化 `tz_once`（`#ifndef TZ_ONCE_DEFINED`）を導入し、Darwin の非ゼロ `PTHREAD_MUTEX_INITIALIZER` / `PTHREAD_COND_INITIALIZER` / `PTHREAD_ONCE_INIT` を廃止。`tests/os_runtime.c` の `main` 先頭に 8 スレッド同時の初回オープン競合検証段 `first_init` を追加。
     - `src/driver.rs`・`src/llvm.rs`・`src/llvm/tests.rs`: PM17 と共有する条件関数 `single_thread_standalone_executable` と `llvm::single_thread_public_allocator_in_place`（`--trap-info` の `"frame-pointer"="all"` 付き形式にも対応）を追加し、単一スレッド単体実行ファイルから弱シンボル `@tsuzuri_trap_hooks` とラッパーを除去。単体テストを追加。
     - `crates/tsuzuri-fast-backend/src/{data,lib}.rs`: native の大域定義ループで、再配置のない全ゼロの書き込み可能大域（`ptr null`・`i64 0` 等）を `Init::Zero`（ゼロフィル／BSS）へ変換し、`constant` は読み取り専用データへ維持（WASM 経路不変）。Mach-O / ELF / COFF 4 ターゲットの単体テストを追加。
     - `tests/size.mjs`・`benchmarks/size.mjs`・`benchmarks/metrics.mjs`・`tests/benchmark_report.mjs`: PM22 検証節と `writable_data_bytes` 指標を追加。
     - `docs/architecture/{01-overview-and-principles,02-build-cache-and-platform}.md`: 章ソースを更新（`docs/architecture.md` 再生成は Wave 1 Phase 2 で実施）。
- Phase 2 の状況（D6 / PW01 Step 3）: `PB46 + PM22 Phase 1` 統合ブランチで `deflate --strip`（`134,856 B`）の `otool -l` / `size -m` を実測し、`__TEXT` 実使用 `112,946 B`（7 ページ、6 ページ境界 `98,304 B` を `14,642 B` 超過）のため CRC 表 `8,192 B` 削減でもページ数が減らないことを確認し、D6 に従い見送りを決定した。
- 検証（Apple M1 Max・macOS・Apple clang 21.0.0・Apple ld・dev ビルド SHA-256 `9b10f771…`）:
  - `cargo fmt --all -- --check`・`cargo clippy --workspace --all-targets -- -D warnings`・`sh scripts/check-runtime-includes.sh`（72 files）通過。
  - Rust テスト: `--lib llvm::` 160/160、`-p tsuzuri-fast-backend` 26/26、`suite_stdlib`（`os_api`・`checksum`）14/14、`suite_ownership`（`allocator`）・`suite_codegen`（`targets`・`run_reports_stack_overflow`）・`suite_ffi`（`windows`）・`fast_backend`・`fast_backend_ops` 64/64 すべて通過。
  - Node スイート（macOS darwin-arm64）: `benchmark_report.mjs`・`size.mjs`・`cpu_kernels.mjs`（`features=0`）・`cpu_dispatch.mjs`（`features=0`）・`stack_overflow.mjs`（22 cases）・`os.mjs`・`utf_simd.mjs --quick`・`tzroutine.mjs`（188 runs）・`net.mjs`・`prebuilt_runtime.mjs`・`macos_hardening.mjs`・`small_allocator.mjs`・`domain.mjs`（12 cases）・`trap_boundary.mjs`・`fast_backend.mjs`・`macos_report.mjs`（59 cases）すべて通過。
  - Windows C クロスコンパイル（`zig cc -target {x86_64,aarch64}-windows-gnu -std=c11 -Wall -Wextra -Werror`）: `cpu.c`・`os_runtime.c`・`cpu_runtime.c` 警告 0 で通過。
- サイズ比較（Apple ld、`node benchmarks/metrics.mjs size`、`otool -l` で全実行ファイル `__DATA` `filesize 0`・`writable_data_bytes == 0`、`wasm32` 全行は前後完全一致）:
  - `examples/hello` `-O0`: 70,360 → 53,848 B（−16,512 B、−23.5%）
  - `examples/io` `-O3`: 69,656 → 53,112 B（−16,544 B、−23.8%）、`-O0`: 124,104 → 107,496 B（−16,608 B）
  - `deflate` strip `-O3`: 184,408 → 167,896 B（−16,512 B、−9.0%）、`-O0`: 287,272 → 270,664 B（−16,608 B）
  - `regex` strip `-O3`: 217,928 → 201,416 B（−16,512 B、−7.6%）、`-O0`: 358,872 → 342,296 B（−16,576 B）
  - `dijkstra` strip `-O3`: 134,824 → 118,312 B（−16,512 B、−12.2%）、`-O0`: 267,224 → 250,600 B（−16,624 B）
  - `wasm32`（`hello`・`io`、`-O0`/`-O3`/`-Os`/`-Oz`、`default`/`nocache`）: `wasm_bytes`・`wasm_data_bytes` ともに 0 バイト差分。
