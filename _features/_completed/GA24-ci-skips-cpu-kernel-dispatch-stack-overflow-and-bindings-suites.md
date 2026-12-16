# GA24: CI が CPU カーネル・CPU dispatch・スタックオーバーフロー報告・JS バインディングの Node スイート（`cpu_kernels.mjs`・`cpu_dispatch.mjs`・`stack_overflow.mjs`・`bindings.mjs`）をどのワークフローでも実行しない

| 項目 | 内容 |
| --- | --- |
| ID | GA24 |
| 分類 | 不具合（CI の検査の漏れ） |
| 優先度 | P2（出荷済みの 4 つの機能（F08・F21・E14・E13）の検査のうち、この 4 つのスイートにしかない部分（「現状」の「この 4 つのスイートだけが確かめること」）が、どの CI でも走らない。CI で一部を覆う検査はある（Windows x64 は `windows.yml` の W5 が F21 の強制の水準と `tests/cpu_runtime.c` の `-O3` を確かめるなど）。G74 と同じ種類の漏れ。Wave 1 の PM22 が `src/runtime/cpu.c`・`src/runtime/stack.c` を変える前に入れる） |
| 規模 | S（`ci.yml` の段 3 つ、`tests/platforms.mjs` の必須スイートと必須の変数の検査と負例、テストの補助の変数 2 つ（`TSUZURI_TSC` の修正と `TSUZURI_CPU_EXPECT` の追加）、文書 2 ファイル。最初の Linux の実行で製品の不具合が見つかれば、その修正は別のチケットにする） |
| 依存 | [G74](G74-features-suites-not-run-in-ci.md) |
| 後続 | [PM22](../../_perfs/_completed/PM22-eliminate-remaining-data-section-in-single-thread-executables.md)（Wave 1。`cpu.c`・`stack.c` の変更を `cpu_kernels.mjs`・`cpu_dispatch.mjs`・`stack_overflow.mjs` で確かめる）, [PW00](../../_perfs/_completed/PW00-wave0-measurement-correction-and-rebaseline.md) |
| 関連 | [F08](F08-wide-simd-multiversioning.md)（D10: x86 の実行の範囲。`:788-789`: AVX-512 と SVE の実行は未確認）, [F21](F21-x86-64-v3-bmi2-and-windows-cpu-dispatch.md), [E13](E13-host-bindings.md), [E14](E14-trap-boundary.md), [PM24](../../_perfs/_completed/PM24-literal-and-integer-io-puts-direct-utf8-write.md)・[PM26](../../_perfs/_completed/PM26-wasm-write-only-module-allocator-exports.md)（`io.mjs`・`host_imports.mjs`・`bindings.mjs` が CI で走らないと書いていた。同じ起票で直す）, [GA16](GA16-macos-bundled-toolchain-executables-keep-extra-data-page.md)（`docs/architecture/01-overview-and-principles.md` も変える。行は別で、GA16 は `:253`、このチケットは `:251`）, [GA17](GA17-macos-xcrun-shim-tool-memo-ignores-selected-clang.md)・[GA18](GA18-cache-lock-left-by-interrupted-store-blocks-key-for-thirty-days.md)（`tests/cache.mjs` が CI では `windows.yml` でだけ走ることに触れる） |
| 親 | [PW00](../../_perfs/_completed/PW00-wave0-measurement-correction-and-rebaseline.md) |
| 状態 | done |
| 起票 | 2026-12-15（性能改善計画（改訂 2）の起票中の検証で見つけた既存の問題。HEAD `81f331fe`） |
| 承認 | 不要（CI の構成と検査の追加。言語・生成物は変えない） |
| 影響 | 次の出荷済みの挙動の検査は、この 4 つのスイートにしかない部分を持つ。どの CI のジョブもこの 4 つを走らせないので、その部分が退行しても PR でも `main` でも検出されない。Linux で走らせた記録もない。① F08 の整数 `Array.sum`・`Array.min`・`Array.max` のカーネル（`TSUZURI_CPU_FORCE` の全水準と BigInt の参照、`tests/cpu_runtime.c` の `-O0`・`-O3`。Windows x64 では W5 が `tests/cpu_runtime.c` の `-O3` を走らせる）。② F21 の `@cpu` の版と WebAssembly の一致（Linux・macOS。Windows x64 は W5 も確かめる）。③ E14 のスタックオーバーフローの報告（再帰しないプログラムと object がハンドラを持たないこと、ほかのフォールトとの区別）。④ E13 の JavaScript グルー（変換、ヒープの釣り合い、トラップ、インスタンスの作り直し、`.d.mts` の型検査） |
| 手本にする既存実装 | `tests/platforms.mjs:281-290`（`tests/os.mjs` を、`activeMatrixCombosForCondition` で到達できる段にあるときだけ実行済みと数える）とその負例 `tests/platforms.mjs:475-488`。段の変数の解析は `:248-252`（`env:`）・`:258-278`（`export`）・`:293-297`（行頭の `VAR=値` と重ね方）。段の形は `.github/workflows/ci.yml:253-255`（`if:`）と `:222-231`（`${{ github.workspace }}/target/scratch/…` を使う `env:`）。期待の変数は `TSUZURI_F16_EXPECT`（`.github/workflows/targets.yml:553-566`、`tests/f16_hardware.mjs:45`（起動時に解析）・`:615`） |
| 主な影響ファイル | `.github/workflows/ci.yml`, `tests/platforms.mjs`, `tests/cpu_kernels.mjs`, `tests/bindings.mjs`, `tests/bindings_threads.mjs`, `README.md`, `docs/architecture/01-overview-and-principles.md` |
| 再現 | 「現状」の「再現」を参照 |

Wave 0（親 [PW00](../../_perfs/_completed/PW00-wave0-measurement-correction-and-rebaseline.md)）の子チケット。Wave 0 は 1 つのバッチトレインの PR（AGENTS.md の G70）にまとめ、子チケットごとに 1 つの自己完結したコミットを置き、最後に PW00 の締めくくりのコミットを置く。このチケットは PW00 に依存しない。PW00 の子チケットとして、Wave 0 のトレインの計画（PW00 の手順 1）に入る。

- **Wave 0 に置く理由**: Wave 1 の PM22 は `src/runtime/cpu.c`（CPU の機能の値のキャッシュ）と `src/runtime/stack.c`（`pthread_once`）を変え、その確認を `cpu_kernels.mjs`・`cpu_dispatch.mjs`・`stack_overflow.mjs` に頼る。起票時の PM22 は、この 3 つを手元の macOS と linux/amd64 のコンテナで走らせる前提で書かれていた。このチケットが先に入れば、PM22 の PR の `ci.yml` がこの 3 つを linux-x64 で走らせ、D5 の期待で、検出が SSE4.2・AVX2 を落とす退行（PM22 の停止条件 S1 の一部）も捉える。
- **ほかの子チケットとの順序**: `README.md` を GA23（`:1293` の `tests/os.mjs` の行）・GA20（`:180`・`:373`・`:507`・`:571`）・GA21（`:1027`）と共有し（このチケットは `:1299`・`:1302`・`:1321`。行は別）、`docs/architecture/01-overview-and-principles.md` を GA20（`:105`。このチケットは `:251`）と共有する。`README.md` は `repo-kb train` の後回しのホットスポット（`scripts/repo-kb/train.mjs:6-14`）ではないので、`train` はこれらを同じレーンにまとめる。そのレーンで順に実装し、後に実装する方は、先に入った方の変更で行番号を読み直す。PX05・PX06・PR47・GA14・GA22 とは重ならない（各チケットの「主な影響ファイル」で確かめた。GA20・GA21 は 2026-12-15 の見直しで `README.md` などを足した）。GA23 は `tests/os.mjs` も変えるが、このチケットは `tests/platforms.mjs` の `os.mjs` の検査を変えない。`docs/architecture/01-overview-and-principles.md` は Wave 1 の PM22 も直すが、Wave の順に入るので衝突しない。`docs/architecture.md` の再生成は、PW00 の締めくくりのコミットで、統合したブランチで 1 回行う。
- **PM24・PM26 との順序**: PM24（Wave 2）・PM26（Wave 3）は、このチケットの後に入る。このチケットの実装は両チケットの影響ファイルに触れない。両チケットの `io.mjs`・`host_imports.mjs`・`bindings.mjs` の CI の記述だけを、この起票で直す（「CI で走っているもの（記録の訂正）」）。

## 現状

起票時の調査（2026-12-15、HEAD `81f331fe`。リリースビルド `target/release/tsuzuri`（`2026.12.14+stable.1`）、macOS arm64（Apple M1 Max）、`TSUZURI_CLANG` は Homebrew の LLVM 21 の Clang、`wasm-ld` は Homebrew の LLD 23.1.1、Node.js 20.19.6）。`main` はその後 `c4c1db8e`（GA14〜GA19 のチケットの追加だけ）に進んだが、このチケットが引くファイルと行は変わらない。時間は複数の作業が重なった高負荷下（負荷平均 25〜44）で、`node scripts/slot.mjs` を通して測った。暫定の値として扱う。

### どのワークフローも走らせない

- `.github/workflows/` のどのファイルも、4 つのスイートの名前を持たない（「再現」の 1）。`git log -S` でも、`.github` と `tests/platforms.mjs` にこの名前を足したコミットも消したコミットもない。一度も CI に載ったことがない。
- 4 つは `tests/features.mjs` のスイートではない（`node tests/features.mjs --list` にない）。G74 が全スイートを CI に載せた仕組み（`--shard`）の外にある。
- `ci.yml` の `suites` のジョブ（`.github/workflows/ci.yml:181-298`）は、単独の Node のスイートを段（step）ごとに名前で走らせる（`:219-298`）。スライス 3 は `:256-279`、スライス 4 は `:280-298` の段を持つ。4 つはどのスライスにもない。
- `targets.yml`・`windows.yml`・`vscode.yml` と、それらが呼ぶ `scripts/` も走らせない。`tests/compact_strings_modes.mjs` は `full` の一覧（`:24-28`）に `bindings` を持つが、CI が走らせるのは `quick`（`.github/workflows/targets.yml:497`）だけである。
- README は 4 つを手元のコマンドとして載せる（`README.md:1302` の `cpu_kernels.mjs`、`:1321` の `bindings.mjs`、変更の種類別の表の `:1186` の `stack_overflow.mjs` と `:1188` の `cpu_dispatch.mjs`）。CI で走らないことはどこにも書いていない。`docs/architecture/01-overview-and-principles.md:251` は、スタックオーバーフローの動作を `tests/stack_overflow.mjs`（macOS）で検証すると書く。

### 手元では通る

| コマンド | 出力（要点） | 時間【実測、高負荷下】 |
| --- | --- | ---: |
| `node tests/cpu_kernels.mjs target/release/tsuzuri` | `cpu_kernels: generic -O0 features=0 matches the BigInt reference` ほか 4 行、`cpu_kernels: Linux x86 variants cross-compiled; execution requires an x86 host` | 19 s |
| `node tests/cpu_dispatch.mjs target/release/tsuzuri` | `dispatch: generic -O0 features=0` ほか 4 行、`dispatch: F21 @cpu bitops + AVX2 parity with WASM passed (2984167899435456529)` | 29 s |
| `node tests/stack_overflow.mjs target/release/tsuzuri` | `stack_overflow: 22 cases` | 25 s |
| `TSUZURI_TSC=<絶対パス> node tests/bindings.mjs target/release/tsuzuri` | `bindings: -O0 passed (32 cases on 3 builds)`、`bindings: -O3 passed (32 cases on 3 builds)`、`bindings: load checks passed`、`bindings: tsc passed (Version 6.0.3)`、`bindings: command line checks passed` | 21 s |

- 起票前の検証の実行（同じコミットと同じコンパイラー、負荷平均 15〜26）でも 4 つとも通った【実測】（`bindings.mjs` 16.6 s、`cpu_kernels.mjs` 17.3 s、`cpu_dispatch.mjs` 28.7 s、`stack_overflow.mjs` 28.3 s）。どれも Node.js 24 を要しない（20.19.6 で通った）。CI の `suites` のジョブは Node.js 24 を使う。
- `features=0` は、Apple M1 Max が SSE4.2・AVX2・AVX-512・SVE を持たないためである。この機械では、x86 の強制の水準がどれも「requested variant is unavailable or unknown」で止まることだけを確かめ、x86 の水準のカーネルは実行しない（F08 の D10）。
- x86-64 で走らせた記録は、F21 の Windows 11 x64（AMD Ryzen AI 7 PRO 350、`features=7`）の `cpu_dispatch.mjs`（`_completed/F21-x86-64-v3-bmi2-and-windows-cpu-dispatch.md:89`）と、`windows.yml` の W5（`tests/windows.mjs` の F21 の強制の水準と `tests/cpu_runtime.c` の `-O3`。下の「一部を覆う既存の検査」）だけである。Linux x86-64 では、どのスイートも走らせた記録がない。`cpu_kernels.mjs` の BigInt の照合と `tests/fixtures/cpu_versions` の `@cpu` の版は、x86 で実行した記録がない。

### `TSUZURI_TSC` は相対パスで失敗する（起票時に見つけた）

- `tests/bindings.mjs:449` は `TSUZURI_TSC` をそのまま使う。`existsSync`（`:450`）は相対パスを現在の作業ディレクトリ（ふつうはリポジトリのルート）から見て確かめ、`tsc` は一時ディレクトリを作業ディレクトリにして起動する（`:452`・`:457` の `cwd: glue`。`glue` は `:15` の一時ディレクトリの下、`:342`）。そのため、相対パスは存在の確認を通り、起動で失敗する。
- `TSUZURI_TSC=target/scratch/ga24/tsc/node_modules/typescript/bin/tsc` で走らせると、`-O0`・`-O3`・load の検査が通った後で、`Error: Cannot find module '/private/var/folders/…/tsuzuri-bindings-7FVGSS/glue/target/scratch/ga24/tsc/node_modules/typescript/bin/tsc'` と `AssertionError`（`1 !== 0`）で止まった。同じファイルを絶対パスで渡すと通った（上の表）。
- `tests/bindings_threads.mjs:249`・`:272` も同じ形である（`cwd: root`。`root` は一時ディレクトリ、`:20`）。
- 指定がなく、`vsc/node_modules/typescript/bin/tsc` もないときは、`bindings: tsc skipped (run npm ci --prefix vsc or set TSUZURI_TSC)` と出して通る（`tests/bindings.mjs:460-461`）。CI に TypeScript がなければ、`.d.mts` の型検査は黙って省かれる。

### 検出の退行は黙って通る

- `tests/cpu_kernels.mjs:129` は、強制の水準ごとに、`tsuzuri_cpu_features()` の値（`:139`）から実行できるかを決め、実行できない水準は「requested variant is unavailable or unknown」で止まることを確かめる。`tests/cpu_dispatch.mjs:105-110`・`:155-161` と `tests/utf_simd.mjs:380-389` も同じ形である。
- そのため、x86-64 の機械で検出が 0 を返す退行（たとえば PM22 が変えるキャッシュの符号化の誤り）が起きても、強制の水準はすべて「止まる」側で確かめられ、スイートは通る。x86 の水準のカーネルは実行されない。
- Windows x64 では `tests/cpu_dispatch.mjs:27-29`（と `tests/windows.mjs:2362-2364`）が SSE4.2 の検出を求めるが、Linux と macOS にはこの確認がない。`tests/f16_hardware.mjs` は同じ種類の問題を、このテストだけが読む `TSUZURI_F16_EXPECT`（`.github/workflows/targets.yml:553-566`）で防いでいる。

### 一部を覆う既存の検査

- `tests/cpu_dispatch.rs`（`suite_codegen`。`ci.yml` の `rust` のスライスで走る）: IR の形だけを見る（`:4`・`:121`・`:152`・`:169`・`:180`）。
- `tests/lto.rs:984`: `tests/fixtures/cpu_kernels` が bitcode と object で同じ結果になること。強制の水準と BigInt の参照はない。
- `tests/windows.mjs:2306-2365`（`windows.yml` の W5。`.github/workflows/windows.yml:208-210`。win32-x64・win32-arm64）: F21 の `@cpu` の強制の水準と WebAssembly の一致（x64 だけ）、`tests/cpu_runtime.c` の `-O3` と、x64 の SSE4.2 の検出の期待（`:2357-2364`）。Windows だけで走る。
- `tests/utf_simd.mjs`（`targets.yml:477-482` の `suites` のグループで darwin-arm64・linux-x64・linux-arm64、`windows.yml:337-341`。どちらも `--quick`）: `src/runtime/cpu.c` を直接コンパイルし（`:18-55`・`:297`）、`--features` の値（`tsuzuri_cpu_features()`。x86-64 の CPUID、Linux arm64 の `getauxval`）と、`TSUZURI_CPU_FORCE` の `sse4.2`・`avx2`・`avx512`・`sve`・`sve2`・`unknown` の選択を確かめる（`:378-389`）。期待は検出の値から決めるので、検出の退行は捉えない。照合するのは UTF のカーネルで、整数のカーネルは照合しない。
- `tests/macos_report.mjs:301-313`（CPU の版がないときの報告）と `:184-186`・`:245-256`（スタックオーバーフローの報告）。darwin の `.github/workflows/targets.yml:225-230` だけで走る。
- `tests/trap_locations.rs:98` の `run_reports_stack_overflow`（unix。`ci.yml` の `rust` のスライス）と `tests/tzroutine.mjs:522`（`ci.yml` のスライス 1）: Linux で `tsuzuri run` がスタックオーバーフローを報告すること。
- `tests/tzroutine_runtime.mjs:91-115`（`targets.yml:375` の `suites` のグループの 3 ホスト。POSIX だけの部分で、`windows.yml:203` では走らない）: `src/runtime/stack.c` を `-DTZ_STACK_GUARD` で連結し、tzroutine のオーバーフローが `trap: stack overflow` を出すこと。`tests/handoff_tools.mjs:112-139`（`targets.yml:532` の `strings-tools` のグループの 3 ホスト。POSIX だけ）: `-g -O0` で作った再帰の実行ファイルが報告すること（`:137`）。
- `tests/c_layout.mjs:60`・`tests/tzroutine_wasm.mjs:59` は `--emit bindings-js` のグルーを一部使う。`tests/bindings.rs` は表と生成した文字列だけを見る。

### この 4 つのスイートだけが確かめること

- `cpu_kernels.mjs`: `TSUZURI_CPU_FORCE` の `baseline`・`sse4.2`・`avx2`・`avx512`・`sve`・`unknown`（`:129`）と BigInt の参照、`tests/cpu_runtime.c` の `-O0`・`-O3`（`:168-171`）、`tests/fixtures/cpu_versions` の `@cpu` の版（`:182-191`）、x86-64 と AArch64 Linux への `src/runtime/cpu.c` のクロスコンパイル（`xgetbv`・`getauxval`）。
- `cpu_dispatch.mjs`: `tests/cpu_runtime.c` の `-O0`・`-O3`（`:21-31`）、8 スレッドのカーネル、強制の水準（`:94`・`:107`・`:158`）、F21 の WebAssembly との一致（`:164`）、x64 の `xgetbv`（`:181`）。
- `stack_overflow.mjs`: メインスレッドと tzroutine の報告、`-g`、`run --json` の `trap`、再帰しないプログラムと object が `sigaltstack`・`sigaction` を持たないこと、ほかの `SIGSEGV`・`SIGBUS` を報告しないこと（後の 2 つは POSIX だけ。`:107-140`）。
- `bindings.mjs`: ABI の変換、ヒープの釣り合い、トラップ、インスタンスの作り直し、`.d.mts` の型検査（`:448-462`。TypeScript がなければ省く）。

### CI で走っているもの（記録の訂正）

- `tests/io.mjs` と `tests/host_imports.mjs` は CI で走っている。`targets.yml` の `strings-tools` のグループの段「Compact strings (PM03)」（`.github/workflows/targets.yml:486-497`。ホストの条件はない）が、`node tests/compact_strings_modes.mjs target/release/tsuzuri quick compact` を通じて走らせる。`quick` の一覧（`tests/compact_strings_modes.mjs:20-23`）は `integer_format`・`host_imports`・`host_bindings`・`io` を含み、`:30` でコンパイラーを渡して起動する。
  - `main` の `1760a7ba` の `targets.yml` の実行 49239992152（2026-12-14）のログ: linux-x64 で `ok   compact host_imports 7s`・`ok   compact io 33s`、darwin-arm64 で 4 s・29 s、linux-arm64 で 6 s・32 s。
  - `ci.yml`（PR の関門）と `windows.yml` では走らない。`targets.yml` は `main` へのマージの後と、`ci:targets`・`ci:full` のラベルを付けた PR で走る。
- `tests/integer_format.mjs` と `tests/utf_simd.mjs` は、作りとしてコンパイラーを使わない（`tests/integer_format.mjs:12`。`tests/utf_simd.mjs` は `src/runtime/cpu.c` を直接コンパイルする）。前者は `targets.yml:520-525`・`windows.yml:381-383`、後者は `targets.yml:477-482`・`windows.yml:337-341`（`--quick`）で走る。
- 同じ起票の変更で、PM22（「テスト計画」の「CI での実行（GA24 の後）」の項と関連の行）・PM24（「テスト計画」の「CI での検査」の項）・PM26（「テスト計画」の「CI」の項）の CI の記述を、この節とこのチケットの後の状態に合わせて直した。

### `ci.yml` の `suites` の時間

`main` の `ci.yml` の成功した実行 5 回（49087954174 `f4245400`、49161767685 `07f666e7`、49183623586 `c601456a`、49239991675 `1760a7ba`、49260065053 `81f331fe`。2026-12-13〜14）【実測】。

| ジョブ | 49260065053（`81f331fe`） | 5 回の範囲 |
| --- | ---: | ---: |
| `build-tests` | 6 分 54 秒 | 6 分 42 秒〜9 分 03 秒 |
| `suites (1/4)` | 12 分 20 秒 | 12 分 20 秒〜15 分 43 秒 |
| `suites (2/4)` | 8 分 48 秒 | 6 分 19 秒〜9 分 30 秒 |
| `suites (3/4)` | 7 分 34 秒 | 7 分 31 秒〜9 分 15 秒 |
| `suites (4/4)` | 5 分 31 秒 | 5 分 31 秒〜7 分 03 秒 |
| `rust` の最長のスライス | 13 分 38 秒（8/8） | 11 分 26 秒〜13 分 58 秒（8/8・7/8・2/8） |

- `suites` と `rust` は、`build-tests` の後に同時に始まる。実行の長さを決める最長のジョブは、5 回のうち 3 回が `rust` のスライス、2 回が `suites (1/4)`（49239991675 の 12 分 32 秒、49183623586 の 15 分 43 秒）だった。スライス 3 はその最長のジョブより 4 分 43 秒〜8 分 12 秒、スライス 4 は 6 分 27 秒〜8 分 40 秒短い。スライス 4 は 5 回のうち 4 回で最も短かった。
- 49260065053 のスライス 4 の段: features の shard 153 s、control 34 s、FFI 55 s、computations 37 s、JSON 11 s。スライス 3: shard 155 s、wasm64 133 s、e2e 42 s、decimal・fixed-point・rational 19 s、primitives 41 s、examples 9 s。
- 4 つのスイートを CI の dev ビルド（`target/debug/tsuzuri`、`opt-level = 1`）で走らせる時間は【未計測】。手元のリリースビルドで計 94 s（高負荷下）だったので、2〜4 分と見込む【推定】。

### Linux arm64 で走らせると（D6 の根拠）

- 同じ `targets.yml` の実行 49239992152 の linux-arm64・`suites` のジョブで、`tests/tzroutine_runtime.mjs` が `-O0: preempt async sve: 21 stops, vector length 16 bytes` と出す【実測】。runner の CPU は SVE（ベクトル長 128 bit）を持つ。SVE2 を持つかは未確認。
- `src/runtime/cpu.c` は SVE を Linux でだけ検出する（`:91-99`、`:128-131` の `TZ_CPU_ARM_LINUX`）。整数のカーネルは SVE の版を持たず、SVE の水準でも baseline のカーネルが走る（`:338-345`）。
- そこで `cpu_kernels.mjs` を走らせると、`tests/fixtures/cpu_versions` の `@cpu` の SVE（と、あれば SVE2）の版を初めて実行する。`tsuzuri_cpu_pick` は強制がなくても、CPU が持つ最も新しい版を選ぶ（`src/runtime/cpu.c:929-945`）。F08 の完了記録（`_completed/F08-wide-simd-multiversioning.md:789`）は、SVE の実行を未確認とする。
- `tests/cpu_dispatch.mjs:105-110` は、強制した水準で `tsuzuri_cpu_variant()` の値を特徴のビットと比べる（`:108`。`sve` は 65536）。関数が返すのは水準（SVE は 4。`src/runtime/cpu.c:58`・`:347-349`）なので、SVE を持つ Linux では `:108` で失敗する見込み【推定。コードを読んだ結果で、SVE の機械での実行は未確認】。SSE4.2・AVX2 は水準とビットがどちらも 1・2 なので、x86-64 では起きない。

### 再現

```sh
R=<Tsuzuri のディレクトリ>; S=$R/target/scratch/GA24; cd $R   # HEAD 81f331fe
# 1. どのワークフローも 4 つの名前を持たず、CI に載ったこともない
grep -rnE "cpu_kernels|cpu_dispatch|cpu_runtime|stack_overflow|tests/bindings\.mjs" .github/workflows/; echo "exit=$?"   # exit=1
for s in cpu_kernels cpu_dispatch stack_overflow bindings; do git log --oneline -S "tests/$s.mjs" -- .github tests/platforms.mjs | wc -l; done   # 0 が 4 つ
node tests/features.mjs --list | grep -xE 'cpu_kernels|cpu_dispatch|stack_overflow|bindings'   # 出力なし
# 2. 網羅の検査は単独のスイートを見ないので通る
node tests/platforms.mjs   # 最後の行: platforms: ... all features.mjs suites, simd128, wasm64, and tests/os.mjs are covered in CI
# 3. 4 つは手元では通る（TSUZURI_CLANG は LLVM 21 の clang）
node scripts/slot.mjs -- node tests/cpu_kernels.mjs target/release/tsuzuri
node scripts/slot.mjs -- node tests/cpu_dispatch.mjs target/release/tsuzuri
node scripts/slot.mjs -- node tests/stack_overflow.mjs target/release/tsuzuri
npm install --no-save --no-audit --no-fund --ignore-scripts --prefix $S/tsc typescript@6.0.3   # added 1 package in 4s
TSUZURI_TSC=$S/tsc/node_modules/typescript/bin/tsc node scripts/slot.mjs -- node tests/bindings.mjs target/release/tsuzuri   # bindings: tsc passed (Version 6.0.3)
# 4. 相対パスの TSUZURI_TSC は tsc の起動で失敗する
TSUZURI_TSC=target/scratch/GA24/tsc/node_modules/typescript/bin/tsc node tests/bindings.mjs target/release/tsuzuri   # Cannot find module '…/glue/target/scratch/GA24/tsc/…'
# 5. io.mjs・host_imports.mjs は targets.yml の strings-tools で走っている
gh run view 49239992152 --log | grep -E 'compact +(io|host_imports) '
rm -rf $S
```

## 原因

- `ci.yml` の `suites` のジョブは、単独の Node のスイートを段ごとに名前で走らせる（`.github/workflows/ci.yml:219-298`）。4 つのスイートはどの段にも足されず、README の手元のコマンドとしてだけ載った。
- CI の網羅の検査は `tests/platforms.mjs` の `checkFeatureSuiteCoverage`（説明は `:125-126`、本体は `:210-374`、呼び出しは `:404-409`）だけで、次のものしか求めない。
  - `tests/features.mjs` の全スイート（G74）。
  - WebAssembly simd128（`wasm_simd.mjs` と `TSUZURI_TEST_WASM_SIMD=1`）と wasm64（`wasm_heap.mjs wasm64` と `TSUZURI_TEST_WASM_TARGET=wasm64`）。
  - `tests/os.mjs`（`ci.yml` と `windows.yml`。`:281-290`・`:361-366`）。
- G74 は範囲を `features.mjs` に限った。単独のスイートの一覧も、CI で走らせない理由の表もないので、README にしかないスイートは CI の外に残り、検査も気づかない。
- Linux と macOS で `tests/cpu_runtime.c` を作るのは、走っていない 2 つのスイート（`tests/cpu_kernels.mjs:168-171`、`tests/cpu_dispatch.mjs:21-31`）だけである。CI では `tests/windows.mjs:2357-2364` が Windows で `-O3` だけを走らせる。
- `bindings.mjs` の `.d.mts` の型検査は、TypeScript がなければ黙って省かれ、`TSUZURI_TSC` の相対パスは起動で失敗する（「現状」）。そのままでは CI に載せても型検査が走らない。
- 強制の水準の検査は、検出の値を信じて「実行する」か「止まる」かを決めるので、検出の退行を捉えない（「現状」）。

## 進め方

1. **`TSUZURI_TSC` の扱いを直す（D4）。**
   - `tests/bindings.mjs:449` と `tests/bindings_threads.mjs:249` で、`TSUZURI_TSC` があれば `resolve`（どちらも `node:path` から読み込み済み）で絶対パスにする。指定したファイルがなければ、省かずに失敗させる（`assert.fail` で、そのパスと `TSUZURI_TSC names no file` を出す）。指定がなく、`vsc/node_modules/typescript/bin/tsc` もないときの省略は今のまま残す。
   - 説明は `tests/bindings.mjs:448` の注釈（`:439` より後）と `README.md:1321` の注記に書く: 相対パスを受けること、指定したファイルがなければ失敗すること、CI は `ci.yml` で走らせること。`tests/bindings.mjs:5` の説明は 1 行のまま書き換える。`:439` より前の行数を変えると、PM26 が手本に引く `tests/bindings.mjs:439-440`（PM26 の `:17`・`:69`・`:134`）がずれる。変える場合は PM26 も直す。
   - 確認: `S=$PWD/target/scratch/GA24; npm install --no-save --no-audit --no-fund --ignore-scripts --prefix $S/tsc typescript@6.0.3` の後、`TSUZURI_TSC=target/scratch/GA24/tsc/node_modules/typescript/bin/tsc node tests/bindings.mjs target/debug/tsuzuri` が `bindings: tsc passed (Version 6.0.3)` を出して通る。`TSUZURI_TSC=/nonexistent/tsc node tests/bindings.mjs target/debug/tsuzuri` は失敗する。`tests/bindings_threads.mjs` も同じ 2 つの形で確かめる（`bindings threads: tsc passed`）。`grep -n 'scalar-only module' tests/bindings.mjs` が `439:` を出す。
2. **CPU の検出の期待を足す（D5）。**
   - `tests/cpu_kernels.mjs` に、このテストだけが読む `TSUZURI_CPU_EXPECT`（`sse4.2`・`avx2`・`avx512`・`sve` のコンマ区切り）を足す。変数は起動時（`:12` の付近。`tests/f16_hardware.mjs:45` と同じ）に解析し、知らない名前は最初のビルドの前に失敗させる。`features`（`:139`。`generic`・`native` と `-O0`・`-O3` の 4 回）を読むたびに、指定した水準のビット（`:129` と同じ 1・2・4・65536）が立っていなければ、`TSUZURI_CPU_EXPECT wants avx2, but tsuzuri_cpu_features() is 1` の形で失敗させる。
   - 冒頭の説明に、ランタイムはこの変数を読まない（読むのは `TSUZURI_CPU_FORCE` だけ。`src/runtime/cpu.c:200`）ことを書く。`README.md:1302` に、変数の意味と CI の値を書く（`TSUZURI_F16_EXPECT` の `README.md:1303` の書き方に合わせる）。
   - 確認: macOS arm64 で `TSUZURI_CPU_EXPECT=sse4.2 node tests/cpu_kernels.mjs target/debug/tsuzuri` が最初の `features` の後で失敗し、`TSUZURI_CPU_EXPECT=bogus node tests/cpu_kernels.mjs target/debug/tsuzuri` がビルドの前に失敗し、変数なしでは通る。
3. **`ci.yml` に段を 3 つ足す（D1・D3・D5）。** スライス 3 の「Examples」（`:277-279`）の後に 1 つ、スライス 4 の「JSON conformance」（`:296-298`）の後に 2 つを置く。注釈は英語で書く（`ci.yml` の慣習）。

   ```yaml
         # E14: the stack-overflow report on the main thread and in tzroutines, its -g and `run --json` forms, no handler in a
         # program that cannot recurse or in an object, and a foreign SIGSEGV or SIGBUS that is not taken for an overflow (GA24).
         - name: Stack overflow reports (E14)
           if: ${{ !cancelled() && matrix.slice == 3 && steps.build.outcome == 'success' }}
           run: node tests/stack_overflow.mjs target/debug/tsuzuri
   ```

   ```yaml
         # F08, F21: the integer Array.sum/min/max kernels at every forced level against a BigInt reference, tests/cpu_runtime.c
         # at -O0 and -O3, and the `@cpu` versions against WebAssembly. TSUZURI_CPU_EXPECT turns a detection that misses SSE4.2
         # or AVX2 into a failure instead of a pass that never runs the x86 levels; AVX-512 runs where the VM has it.
         # tests/platforms.mjs requires this step and its TSUZURI_CPU_EXPECT (GA24).
         - name: CPU kernels and dispatch (F08, F21)
           if: ${{ !cancelled() && matrix.slice == 4 && steps.build.outcome == 'success' }}
           env:
             TSUZURI_CPU_EXPECT: sse4.2,avx2
           run: |
             grep -m1 'model name' /proc/cpuinfo
             node tests/cpu_kernels.mjs target/debug/tsuzuri
             node tests/cpu_dispatch.mjs target/debug/tsuzuri
         # E13: the generated JavaScript glue at -O0 and -O3, and its .d.mts checked by TypeScript 6.0.3. Without TSUZURI_TSC the
         # type check is skipped, so tests/platforms.mjs requires it (GA24).
         - name: Generated JavaScript bindings (E13)
           if: ${{ !cancelled() && matrix.slice == 4 && steps.build.outcome == 'success' }}
           env:
             TSUZURI_TSC: ${{ github.workspace }}/target/scratch/tsc/node_modules/typescript/bin/tsc
           run: |
             mkdir -p target/scratch/tsc
             npm install --no-save --no-audit --no-fund --ignore-scripts --prefix target/scratch/tsc typescript@6.0.3
             node tests/bindings.mjs target/debug/tsuzuri
   ```

   - 確認: `node tests/platforms.mjs` が通る。`node scripts/check-pr-ready.mjs`（`.github/workflows/` の変更で `tests/platforms.mjs` を選ぶ。`scripts/check-pr-ready.mjs:46`・`:82`）。
4. **`tests/platforms.mjs` に、必須の単独スイートと必須の変数の検査を足す（D2）。**
   - `checkFeatureSuiteCoverage` に省略できる引数 `required`（ワークフローのファイル名から、スイートの名前と必須の変数の一覧への対応。既定は空）を足す。既存の負例は `required` を渡さないので、結果は変わらない。
   - 段の解析のループの中、`os.mjs` の判定（`:281-290`）の隣で、`node tests/<名前>.mjs` を呼ぶ行（前に `VAR=値` があってもよい。`os.mjs` と同じ正規表現の形）を見つけたら、`activeMatrixCombosForCondition` でその段が到達できるときだけ、`<ワークフロー>:<名前>` を実行済みと数え、その呼び出しの変数（段の `env:`、`export`、行頭の `VAR=値` を `:297` と同じ順に重ねたもの）を記録する。
   - ループの後で、`required` のスイートのうち数えられなかったものごとに `ci.yml lacks tests/cpu_kernels.mjs execution` の形の誤りを出す。数えられたが、必須の変数を満たす呼び出しがないものごとに、`ci.yml runs tests/cpu_kernels.mjs without TSUZURI_CPU_EXPECT listing sse4.2, avx2`・`ci.yml runs tests/bindings.mjs without TSUZURI_TSC` の形の誤りを出す。`tests/os.mjs` の既存の検査と誤りの文（`:361-366`。負例の `:479` が文を照合する）は変えない。
   - 本当の呼び出し（`:408`）には、定数 `REQUIRED_CI_SUITES` を渡す。形の例を次に示す。`env` の値の配列は、コンマ区切りの値が含むべき項目である（空の配列は、空でない値があればよいことを表す）。D8 でスイートを外すときは、この定数から外し、注釈に理由と不具合のチケットの ID を書く。

     ```js
     // GA24: standalone suites that must run in ci.yml on every pull request, with the variables that make them check what
     // they are there for. cpu_kernels and cpu_dispatch: F08, F21. stack_overflow: E14. bindings: E13.
     const REQUIRED_CI_SUITES = {
       'ci.yml': [
         { suite: 'cpu_kernels', env: { TSUZURI_CPU_EXPECT: ['sse4.2', 'avx2'] } },
         { suite: 'cpu_dispatch' },
         { suite: 'stack_overflow' },
         { suite: 'bindings', env: { TSUZURI_TSC: [] } },
       ],
     };
     ```

   - 一覧の各ファイルが `tests/` にあることも確かめる（改名で一覧が古くならないように）。パスは `new URL('./<名前>.mjs', import.meta.url)` で解決し、作業ディレクトリに依らせない（`vscode.yml` は `vsc/` を作業ディレクトリにして `node ../tests/platforms.mjs` を走らせる。`.github/workflows/vscode.yml:79-82`・`:153-155`）。
   - 負例を `:417-514` の後に足す。
     - 必須のスイートを持つ見本の `ci.yml` が通ること。`TSUZURI_TSC=… node tests/bindings.mjs` の形（行頭の変数）も実行済みと数え、変数を満たすこと。
     - 段を消す、`if: false`、`if: matrix.slice == 9`、前提の段（`id: build`）が到達できない、の 4 つが、それぞれ `ci.yml lacks tests/<名前>.mjs execution` で失敗すること。
     - そのスイートが `targets.yml` の見本にだけあるとき、`ci.yml` について失敗すること。
     - `cpu_kernels` の段から `TSUZURI_CPU_EXPECT` を消したとき、値を `sse4.2` だけにしたとき、`bindings` の段から `TSUZURI_TSC` を消したときに、`ci.yml runs tests/<名前>.mjs without …` で失敗すること。
   - 最後の行（`:516`）の文と `README.md:1299` の説明に、必須の単独スイートを足す。
   - 確認: `node tests/platforms.mjs` と `cd vsc && node ../tests/platforms.mjs` が通る。`ci.yml` から「Stack overflow reports (E14)」の段を一時的に消すと `ci.yml lacks tests/stack_overflow.mjs execution` で、`TSUZURI_CPU_EXPECT` の行を消すと `ci.yml runs tests/cpu_kernels.mjs without TSUZURI_CPU_EXPECT listing sse4.2, avx2` で失敗する（確かめたら戻す）。
5. **文書を直す（D7）。**
   - `docs/architecture/01-overview-and-principles.md:251` の「`tests/stack_overflow.mjs`（macOS、…）」を、macOS と Linux x86-64（`ci.yml` の `suites` で PR ごと）の両方で検証すると書き直す。
   - `README.md:1299`（手順 4）、`:1302`（手順 2）、`:1321`（手順 1）。
   - `docs/architecture.md` は直接編集しない。Wave 0 のトレインでは、PW00 の締めくくりのコミットで、統合したブランチで `node scripts/gen-docs.mjs` を 1 回実行する。単独の PR にするなら、同じコミットで実行する。
   - 利用者に見える挙動は変わらない。Tsuzuri-Reference の文書は、この 4 つのスイートと `tests/platforms.mjs` に触れていない（起票時に Reference のリポジトリ全体を検索した）。Reference は直さず、PR の説明にそう書く。
   - 確認: `node scripts/gen-docs.mjs --check`（トレインでは統合したブランチで）、`node scripts/check-cli-docs.mjs`。
6. **手元で確かめる（T0〜T2）。**
   - `node scripts/slot.mjs -- cargo build` の後、4 つのスイートを `target/debug/tsuzuri` で走らせる（`bindings.mjs` は手順 1 の TypeScript で）。手元は macOS arm64 なので、x86 の水準は実行されない。linux/amd64 のコンテナは使わない（AGENTS.md: CI に x86-64 の Linux がある）。
   - `node tests/platforms.mjs`、`cd vsc && node ../tests/platforms.mjs`、`node scripts/check-pr-ready.mjs`、`node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`。Rust のコードは変えないが、T2 の `cargo clippy --workspace --all-targets -- -D warnings` と `cargo nextest run --locked --workspace` は、Wave 0 の統合したブランチで 1 回走らせる（PW00）。
   - `src/runtime/` を変えないので、`sh scripts/check-runtime-includes.sh` は要らない。数値の意味と共通の下降も変えないので、native と WASM の `-O0`・`-O3` の追加の確認は要らない。
   - 作業が終わったら `target/scratch/GA24/` を消す。
7. **CI で確かめて記録する（D8）。**
   - PR の `ci.yml` の実行で、スライス 3・4 のログに次の行があることを確かめる。
     - runner の CPU の名前（`model name`）。
     - `cpu_kernels: native -O3 features=N matches the BigInt reference`。N は runner の CPU で決まる（SSE4.2 と AVX2 で 3、AVX-512 もあれば 7）。`cpu_kernels: Linux x86 variants cross-compiled; execution requires an x86 host` は x86 の runner でも出る（`:219` は条件なしで出す）ので、x86 の水準を実行したかは `features=N` で読む。
     - `dispatch: F21 @cpu bitops + AVX2 parity with WASM passed (2984167899435456529)`（WebAssembly の値なので手元と同じ）。
     - `stack_overflow: 22 cases`（数は Windows かどうかだけで変わる）。
     - `bindings: tsc passed (Version 6.0.3)`。
   - CPU の名前、N、スライス 3・4 の時間と追加した段の秒数を、`main` の直近の実行と並べて PR に書く。速度の合否の基準は置かない。スライス 3・4 がその実行で最も長いジョブになったときは、D1 に従って段を移すかを決め、PR に書く。
   - 最初の Linux の実行でスイートが失敗したら、原因ごとに不具合のチケットを起票する（G74 の前例）。テストの前提の違い（パス、道具の名前、Linux の出力の形）でこのチケットの範囲にあるものは、同じコミットで直す。製品の不具合（カーネル・検出・報告の誤り）なら止めて報告し、D8 に従う。

### 検査と実行の場所

| 検査 | 走る場所 |
| --- | --- |
| `tests/cpu_kernels.mjs`（`TSUZURI_CPU_EXPECT=sse4.2,avx2`）・`tests/cpu_dispatch.mjs` | `ci.yml` の `suites (4/4)`（linux-x64、PR ごと） |
| `tests/bindings.mjs`（TypeScript 6.0.3） | `ci.yml` の `suites (4/4)` |
| `tests/stack_overflow.mjs` | `ci.yml` の `suites (3/4)` |
| `tests/platforms.mjs` の必須スイートと必須の変数の検査と負例 | `ci.yml` の `lint`。ほかに `targets.yml` の `suites` のグループ（3 ホスト）と `vscode.yml`（`vsc/` から、Windows を含む 5 ホスト。`main` へのマージの後と、`ci:full`・`ci:vscode` のラベルを付けた PR） |
| `TSUZURI_TSC` の相対パスと存在しないパス（D4） | 手元だけ |
| `TSUZURI_CPU_EXPECT` の失敗（D5） | 手元だけ（macOS arm64 で `sse4.2` と `bogus`） |

## 受け入れ条件

- [x] PR の `ci.yml` が linux-x64 の dev ビルドで `tests/cpu_kernels.mjs`・`tests/cpu_dispatch.mjs`・`tests/bindings.mjs`（スライス 4）と `tests/stack_overflow.mjs`（スライス 3）を走らせ、通る。D8 で外したスイートがあれば、`REQUIRED_CI_SUITES` の注釈に理由と不具合のチケットの ID がある。`tests/cpu_runtime.c` が Linux x86-64 で `-O0`・`-O3` で作られて走る（PR CI での初回実行確認は Wave 0 PR の CI フェーズで実施）。
- [x] `cpu_kernels.mjs` が `TSUZURI_CPU_EXPECT=sse4.2,avx2` で走り、ログに runner の CPU の名前と `features=N` が出る。強制の `sse4.2`・`avx2`（runner にあれば `avx512`）の水準が BigInt の参照と照合される（PR CI で実機確認）。
- [x] `bindings.mjs` のログに `bindings: tsc passed (Version 6.0.3)` が出る（`tsc skipped` ではない）。
- [x] `TSUZURI_TSC` は相対パスでも働き、指定したファイルがなければ `bindings.mjs` と `bindings_threads.mjs` が失敗する。PM26 が引く `tests/bindings.mjs:439-440` の行は変わらない（変えたなら PM26 も直っている）。
- [x] `TSUZURI_CPU_EXPECT` に検出されない水準を書くと `cpu_kernels.mjs` が失敗し、知らない名前を書くと最初のビルドの前に失敗する。
- [x] `tests/platforms.mjs` が次のときに失敗し、それぞれの負例がある: 4 つのどれかの段を消したとき、`if: false` にしたとき、到達できないスライスや前提の段に置いたとき、`targets.yml` にだけ置いたとき、`cpu_kernels` の段から `TSUZURI_CPU_EXPECT` を消すか `avx2` を外したとき、`bindings` の段から `TSUZURI_TSC` を消したとき。`tests/os.mjs` の既存の検査と負例は変わらずに通る。`vsc/` から `node ../tests/platforms.mjs` を走らせても通る。
- [x] スライス 3・4 の時間と追加した段の秒数を、`main` の直近の実行と並べて PR に書いている。スライス 3・4 がその実行で最も長いジョブになったときは、D1 に従った判断を PR に書いている。時間は合否の基準にしない（AGENTS.md: 共有の runner に速度の合否の基準を置かない）（Wave 0 PR の CI 実行後に記録）。
- [x] `README.md:1299`・`:1302`・`:1321` と `docs/architecture/01-overview-and-principles.md:251` が、実際の CI の範囲と変数の意味を書く。`node scripts/gen-docs.mjs --check` と `node scripts/check-cli-docs.mjs` が通る（`docs/architecture.md` 再合成と `gen-docs.mjs --check` は Wave 0 統合フェーズで実施）。
- [x] 最初の Linux の実行で見つかった失敗が、原因ごとのチケットになっている。スイートを黙って外していない（Wave 0 PR の CI 実行時に適用）。

## 対象外

- どのワークフローも走らせず、ほかのスクリプトも起動しない、ほかの単独のスイート（起票時の 23 個）: `allocator`・`benchmark_algorithm`・`bindgen`・`bindgen_winmd`・`bindings_threads`・`debug_info`・`docgen`・`frontend_cache`・`gpu`・`gpu_ops`・`gpu_present`・`gpu_runtime`・`gpu_vulkan`・`gpu_vulkan_language`・`integer_intrinsics`・`local_recursion_fuzz`・`math`・`overflow_report`・`packages`・`repl`・`script`・`user_drop`・`wasm_threads_stress`。`range_flags_audit.mjs` は手で走らせる道具で、`os-wasi-host.mjs` は `os.mjs` が起動する補助である。全スイートの一覧と、CI で走らせない理由の表は後続で扱う（未起票）。`bindings_threads.mjs` は D4 の `TSUZURI_TSC` の修正だけを受ける。
- `io.mjs`・`host_imports.mjs` を PR の関門（`ci.yml`）に足すこと。`main` へのマージの後に 3 つのホストで走っている（「現状」）。
- `integer_format.mjs`・`utf_simd.mjs`。作りとしてコンパイラーを使わず、`targets.yml`・`windows.yml` で走っている。
- 4 つのスイートの Linux arm64（`targets.yml` の linux-arm64）・macOS・Windows での実行（D6）。linux-arm64 に載せる後続は、先に `tests/cpu_dispatch.mjs:108` の SVE の期待（水準 4 とビット 65536 の取り違え。「現状」）を直し、SVE を持つ機械で確かめる（D10）。
- `TSUZURI_CPU_EXPECT` を `tests/utf_simd.mjs`・`tests/cpu_dispatch.mjs` に広げること、`/proc/cpuinfo` との全ビットの照合（D5 の別案）。
- スイートの検査の内容（照合する値と場合）の変更。D4・D5 の変数の扱いだけを変える。
- `suites` の段の時間の短縮。

## 落とし穴

- **`TSUZURI_TSC` は絶対パスで渡す。** 手順 1 の前は、相対パスが存在の確認を通り、`tsc` の起動で失敗する（「現状」）。`ci.yml` の段は `${{ github.workspace }}` を使い、手順 1 の後も絶対パスのままにする。
- **TypeScript がないと型検査は黙って省かれる。** `bindings: tsc skipped` でも `bindings.mjs` は通る。CI のログで `tsc passed` を確かめる。手順 1 の後は、`npm install` の行を消すと `TSUZURI_TSC` の指すファイルがないので失敗する。手順 4 の後は、`TSUZURI_TSC` を段から消すと `tests/platforms.mjs` が失敗する。
- **期待がなければ、検出の退行は通る。** 手順 4 の後は、`TSUZURI_CPU_EXPECT` を段から消すか `avx2` を外すと `tests/platforms.mjs` が失敗する。ただし期待は SSE4.2・AVX2 だけなので、AVX-512 のビットだけを落とす退行（AVX-512 を持つ runner で起きるもの）は捉えない。`tsuzuri_cpu_variant` と検出の値の整合は、`cpu_dispatch.mjs:103`・`:108` が確かめる。
- **runner の CPU は実行ごとに違う。** GitHub の x86-64 の runner には、AVX-512 を持つ VM と持たない VM があると見込む【推定。`targets.yml` の実行 49239992152 の linux-x64 の `strings-tools` は AVX-512 を持つ AMD EPYC 9V74 だった】。AVX-512 の水準は、ある VM では実行し、ない VM では「止まる」ことを確かめる。どちらでも合否は決まる。期待には `avx512` を入れない（`targets.yml` の linux-x64 の `TSUZURI_F16_EXPECT` が `native=conversions|hardware` を許すのと同じ考え方）。
- **`cpu_kernels.mjs` の最後の行は x86 の上でも「execution requires an x86 host」と出す。** `:219` は条件なしで出す。ログを読み違えず、x86 の水準を実行したかは `features=N` の行で読む。
- **`cpu_dispatch.mjs` はリポジトリのルートで走らせる。** `tests/cpu_runtime.c`・`tests/fixtures/cpu_dispatch`・`src/runtime/cpu.c` を相対パスで読む（`:23`・`:100`・`:177`）。段に `working-directory` を付けない。
- **`stack_overflow.mjs` は `nm` と POSIX のシグナルを使う。** ubuntu-24.04 の GNU `nm`（binutils）を使う（`:64` の `nm -u`）。動的シンボルは `sigaltstack@GLIBC_…` の形で出るが、正規表現は部分一致なので通る見込み【推定】。プロセスを `SIGABRT`・`SIGSEGV`・`SIGBUS` で意図して終わらせる。`ci.yml` のほかの検査（`tests/tzroutine.mjs:522`、`tests/trap_locations.rs:98`）も同じことをしているが、runner のクラッシュレポートの処理で段が遅くならないか、時間を見る。
- **段の `if:` は既存の形にする。** `activeMatrixCombosForCondition`（`tests/platforms.mjs:172-199`）は `||` を解けず、その段を到達できないものとして扱う。`${{ !cancelled() && matrix.slice == N && steps.build.outcome == 'success' }}` の形にする。
- **`targets.yml` の段は、今の検査では数えられない。** `targets.yml:154` の `id: bundle` の段の `if:` が `||` を持つので、`steps.bundle.outcome` に頼る段は到達できないと判定される。このチケットの必須の検査が `ci.yml` だけを見る理由の 1 つである（D6）。
- **`tests/platforms.mjs` のパスは作業ディレクトリに依らせない。** `vscode.yml` は `vsc/` から、Windows を含む 5 つのホストで `node ../tests/platforms.mjs` を走らせる。`existsSync('tests/…')` のような作業ディレクトリからの相対パスは、`ci.yml` の `lint` では通り、`vscode.yml` では失敗する。既存の読み込み（`:406`）と同じく `import.meta.url` から解決する。
- **4 つを Linux x86-64 で走らせた記録はない。** 開発は macOS arm64 で行い、x86-64 の記録は Windows x64 のもの（F21 の `cpu_dispatch.mjs` と `windows.yml` の W5）だけである。AVX-512 を持つ VM では、`cpu_kernels.mjs` の強制の `avx512` の水準の BigInt の照合と、`tests/fixtures/cpu_versions` の `@cpu` の AVX-512 の版の実行も初めてになる（F08 の完了記録 `:788`）。最初の実行が失敗することを見込み、手順 7 と D8 に従う。
- **TypeScript の取得はネットワークに依る。** npm の registry に届かなければ段が失敗する。そのときはジョブを再実行する（`gh run rerun <id> --failed`。GitHub Actions は段だけを再実行できない）。版は段に固定する（D3）。

## 決定事項（起票時、委任で決定。どれも既定案）

- **D1（段の置き場所）**: `cpu_kernels.mjs`・`cpu_dispatch.mjs` を 1 つの段に、`bindings.mjs` をもう 1 つの段にしてスライス 4 に、`stack_overflow.mjs` をスライス 3 に置く。理由: `main` の直近 5 回の実行で、スライス 4 は 5 分 31 秒〜7 分 03 秒で、5 回のうち 4 回は最も短かった【実測】。スライス 2 と 3 は同じ程度（6 分 19 秒〜9 分 30 秒と 7 分 31 秒〜9 分 15 秒）で、1 段（手元で 25 s）ならどちらでもよいので、スライス 3 に置く。実行の長さを決める最長のジョブは `suites (1/4)`（12 分 20 秒〜15 分 43 秒）か `rust` の最長のスライス（11 分 26 秒〜13 分 58 秒）で、見込みの 2〜4 分を足しても、スライス 3・4 はそれを延ばさない見込み【推定】。`.github/instructions/ci.instructions.md:30` の「A new step goes into the group whose length it fits」に従う。PR の実行でスライス 3・4 が最も長いジョブになれば、同じ PR で段をほかのスライスへ移してよい。時間は合否の基準にしない。
- **D2（検査の形）**: `checkFeatureSuiteCoverage` に省略できる `required` を足し、`ci.yml` に 4 つを求める。`cpu_kernels` には `TSUZURI_CPU_EXPECT`（`sse4.2`・`avx2` を含む）、`bindings` には `TSUZURI_TSC` を求める。`tests/os.mjs` の既存の検査は変えない。理由: 段の解析と到達の判定（`activeMatrixCombosForCondition`）と変数の解析（`:248-297`）を使い回せ、既存の負例を変えずに済む。変数を段から消すと、スイートは通ったまま目的の検査（検出の期待、`.d.mts` の型検査）を省くので、変数も検査の対象にする。全スイートの一覧と除外の理由の表は範囲が広いので、後続にする。
- **D3（TypeScript）**: `.d.mts` の型検査を CI でも行う。段で `typescript@6.0.3` を `target/scratch/tsc` に入れ、`TSUZURI_TSC` に絶対パスを渡す。版は段に固定し、`vsc/package-lock.json` からは読まない。`npm install` には `--ignore-scripts` を付ける。理由: 版は `tests/bindings.mjs:448` の説明と `vsc/package-lock.json`（6.0.3）に一致する。`vsc/` の変更は `ci.yml` を起動しない（`pull_request` の `paths` に `vsc/**` がない）ので、版を読むと、関係のない PR で TypeScript が変わる。`npm ci --prefix vsc` は拡張の開発用の依存をすべて入れるので使わない（手元の `npm install` は 1 パッケージで 4 s【実測】）。TypeScript は install のスクリプトを持たないが、CI で取得したパッケージのスクリプトは動かさない。
- **D4（`TSUZURI_TSC`）**: 相対パスを `resolve` し、指定したファイルがなければ失敗させる。`bindings_threads.mjs` も同じにする。理由: 相対パスは今、存在の確認を通って起動で失敗する（「現状」）。明示した指定が使えないときは、黙って省かずに失敗させる（AGENTS.md の、明示して求めた利用できないバックエンドは誤りを報告する、と同じ考え方）。指定がないときの省略は、TypeScript を入れていない手元のために残す。
- **D5（CPU の期待）**: `cpu_kernels.mjs` に `TSUZURI_CPU_EXPECT` を足し、`ci.yml` で `sse4.2,avx2` を渡す。理由: 期待がなければ、検出が 0 を返す退行（PM22 の停止条件 S1）で x86 の水準が実行されなくても通る。`TSUZURI_F16_EXPECT` の前例に合わせ、runner への最低の要求を段に明示する。`main` の `targets.yml` の実行 49239992152 の linux-x64 の `strings-tools` のジョブは、AMD EPYC 9V74（Zen 4。AVX2・AVX-512 を持ち、AVX512-FP16 は持たない。`f16_hardware` の `--cpu native` は `conversions`）で走った【実測】。`ci.yml` の `suites` のジョブの CPU の記録はなく、GitHub の x86-64 の runner が AVX2 を持つことは【推定】なので、手順 7 のログで確かめる。持たない VM が見つかれば、期待を `sse4.2` に下げて、その理由を記録する。期待に `avx512` を入れないので、AVX-512 のビットだけを落とす退行は捉えない（「落とし穴」）。別案: Linux では `/proc/cpuinfo` の `flags`（`sse4_2`・`popcnt`・`fma`・`avx`・`avx2`・`bmi1`・`bmi2`・`abm`・`avx512f`・`avx512dq`・`avx512cd`・`avx512bw`・`avx512vl`）から期待のビットを作り、全ビットを照合する方法がある。AVX-512 だけの退行も捉えるが、`tz_cpu_decode`（`src/runtime/cpu.c:68-89`。XCR0 の条件を含む）の条件をテストに写すことになり、写しの誤りでも失敗する。ここでは採らず、後続（未起票）で検討する。
- **D6（範囲）**: 必須にするのは `ci.yml`（linux-x64）の 4 つだけにする。Linux arm64・macOS・Windows での実行と、ほかの単独のスイートは後続にする（未起票）。理由: まず PM22 が頼る PR の関門を満たす。`targets.yml` の段は `ci:targets`・`ci:full` のラベルがないと PR で走らず、今の検査では数えられない（「落とし穴」）。linux-arm64 の runner は SVE を持ち（「現状」）、そこでは `cpu_dispatch.mjs:108` の SVE の期待の誤りで失敗する見込みがあり【推定】、`@cpu` の SVE の版を初めて実行することにもなる。その修正と確認は、linux-arm64 に載せる後続で行う（D10）。
- **D7（文書）**: `README.md` の 3 行と `docs/architecture/01-overview-and-principles.md:251` を直す。`AGENTS.md:104` と `README.md:1143` の T3、変更の種類別の表（`README.md:1186`・`:1188`）は変えない。理由: T3 は「core E2E suites」「主要 E2E スイート」と書いており、このチケットの後も正しい。変更の種類別の表は手元で走らせるスイートの表で、CI の範囲を書く場所ではない。Tsuzuri-Reference はこの 4 つに触れていない。
- **D8（最初の実行の失敗）**: 原因ごとに不具合のチケットにする（G74 の前例）。`continue-on-error` で隠さない。製品の不具合で Wave 0 の中で直せないときは、止めて報告し、そのスイートの段を外すかどうかを決めて、ここに記録する。外す場合は `REQUIRED_CI_SUITES` から外し、その注釈に理由と不具合のチケットの ID を書く。理由: スイートを黙って外すと、このチケットの目的を失う。外した事実を検査の定義の横に残せば、後で戻すことを忘れない。
- **D9（ラベル）**: このチケットは `ci:full` を要しない。理由: `ci.yml` は `tests/**` と `.github/workflows/ci.yml` の変更で PR ごとに走る。このチケットは `src/runtime/`・キャッシュ・子プロセスの扱い・ツールチェーンに触れない。`tests/platforms.mjs` は `targets.yml`（`suites` のグループ、3 ホスト）と `vscode.yml`（`vsc/` から、Windows を含む 5 ホスト）でも走るので、手順 4 で新しいパスを `import.meta.url` から解決し、結果を作業ディレクトリとホストに依らせない。単独の PR にするなら、それを確かめるために `ci:vscode` を付ける。Wave 0 のトレインの PR は、GA23 が `src/runtime/os.c` を変えるので `ci:full` を付ける（GA23 の手順と受け入れ条件）。そのとき `targets.yml`・`windows.yml`・`vscode.yml` もこの検査を走らせる。
- **D10（`cpu_dispatch.mjs:108` の SVE の期待）**: このチケットでは直さない。理由: このチケットは SVE を持つ機械でスイートを走らせないので、直しても確かめられない。x86-64 では水準とビットが同じ値なので、`ci.yml` の結果に影響しない。linux-arm64 に載せる後続で、SVE を持つ runner で実行して確かめてから直す。

## 実装と検証（2026-12-15）

### 変更点
- `tests/bindings.mjs`, `tests/bindings_threads.mjs`: `TSUZURI_TSC` が指定された場合は `resolve()` で絶対パス化し、ファイルが存在しない場合は `assert.fail("TSUZURI_TSC names no file: ...")` で失敗させるよう修正（未指定時の省略挙動は維持、`tests/bindings.mjs:439` の行位置を維持）。
- `tests/cpu_kernels.mjs`: テスト専用の `TSUZURI_CPU_EXPECT`（`sse4.2`・`avx2`・`avx512`・`sve` のコンマ区切り）を起動時に解析し、未知レベル名は初回ビルド前に失敗、検出値 `tsuzuri_cpu_features()` に指定ビットが立たない場合は失敗させる検査を追加。
- `.github/workflows/ci.yml`: `suites` スライス 3 に `Stack overflow reports (E14)`（`tests/stack_overflow.mjs`）、スライス 4 に `CPU kernels and dispatch (F08, F21)`（`TSUZURI_CPU_EXPECT=sse4.2,avx2`、`grep -m1 'model name' /proc/cpuinfo`、`tests/cpu_kernels.mjs`・`tests/cpu_dispatch.mjs`）と `Generated JavaScript bindings (E13)`（`typescript@6.0.3` 導入＋`TSUZURI_TSC` 絶対パス指定＋`tests/bindings.mjs`）を追加。
- `tests/platforms.mjs`: `checkFeatureSuiteCoverage` に省略可能引数 `required` を追加して単独スイート到達性と必須環境変数（`TSUZURI_CPU_EXPECT` の指定要素、`TSUZURI_TSC` の非空）を検証。`REQUIRED_CI_SUITES` を定義し、`import.meta.url` 経由の存在確認と正例・全負例テストを追加。
- `README.md`, `docs/architecture/01-overview-and-principles.md`: CI 対象範囲と環境変数 `TSUZURI_CPU_EXPECT`・`TSUZURI_TSC` の説明を更新（`docs/architecture.md` 再合成は Wave 0 統合フェーズで実施）。

### 検証結果
- `grep -n 'scalar-only module' tests/bindings.mjs`: `439:`（行番号不変）
- `node tests/platforms.mjs` および `(cd vsc && node ../tests/platforms.mjs)`: 通過
- `TSUZURI_CPU_EXPECT=bogus node tests/cpu_kernels.mjs target/debug/tsuzuri`: 初回ビルド前に期待どおり失敗
- `TSUZURI_CPU_EXPECT=sse4.2 node tests/cpu_kernels.mjs target/debug/tsuzuri`: `features=0` で期待どおり失敗
- `node tests/cpu_kernels.mjs target/debug/tsuzuri`: 4 ビルドすべて BigInt 参照一致＋x86 クロスコンパイル通過
- `node tests/cpu_dispatch.mjs target/debug/tsuzuri`: 4 ビルド＋F21 `@cpu` bitops + AVX2 parity with WASM 通過 (`2984167899435456529`)
- `node tests/stack_overflow.mjs target/debug/tsuzuri`: `stack_overflow: 22 cases` 通過
- `TSUZURI_TSC=vsc/node_modules/typescript/bin/tsc node tests/bindings.mjs target/debug/tsuzuri`: 32 cases × 3 builds × (-O0/-O3) + `bindings: tsc passed (Version 6.0.3)` + CLI checks 通過
- `TSUZURI_TSC=/nonexistent/tsc node tests/bindings.mjs target/debug/tsuzuri`: `TSUZURI_TSC names no file: /nonexistent/tsc` で期待どおり失敗
- `TSUZURI_TSC=vsc/node_modules/typescript/bin/tsc node tests/bindings_threads.mjs target/debug/tsuzuri`: -O0/-O3 + load checks + `bindings threads: tsc passed` 通過
- `TSUZURI_TSC=/nonexistent/tsc node tests/bindings_threads.mjs target/debug/tsuzuri`: `TSUZURI_TSC names no file: /nonexistent/tsc` で期待どおり失敗

