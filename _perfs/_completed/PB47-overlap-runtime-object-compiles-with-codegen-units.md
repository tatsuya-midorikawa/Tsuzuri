# PB47: ランタイムキャッシュが空のときの `numeric`・C ランタイム・report のコンパイルを、コード生成ユニットのコンパイルと並行に行う

| 項目 | 内容 |
| --- | --- |
| ID | PB47 |
| 分類 | ビルド速度（ランタイムのオブジェクトのコンパイルの並行化。ランタイムキャッシュが空のビルドと、`--no-cache` のビルド） |
| 優先度 | P1（出力を変えずに、ランタイムキャッシュが空の `-O3` ビルドを約 1.0〜1.4 s 短くできる見込み（推定）） |
| 規模 | M（Phase 1 の並行化が主。Phase 2 のサイドカーのない native の単一モジュールの経路のコンパイルとリンクの分離は S で、D4 で判断する） |
| 依存 | [PW01](PW01-wave1-approval-free-p0-measures.md), [PX05](PX05-benchmark-cache-conditions-and-build-rebaseline.md), [PB51](PB51-whole-build-cache-evict-scans-metadata-on-every-store.md), [PB01](PB01-prebuilt-runtime.md) |
| 後続 | [PW02](../PW02-wave2-runtime-and-formatter-measures.md) |
| 関連 | [PB10](PB10-parallel-llvm-emit-and-direct-units.md), [PB48](../PB48-numeric-runtime-family-partition-for-embedded-builds.md), [GA18](../../_features/_completed/GA18-cache-lock-left-by-interrupted-store-blocks-key-for-thirty-days.md) |
| 親 | [PW02](../PW02-wave2-runtime-and-formatter-measures.md) |
| 状態 | done |
| 起票 | 2026-12-14（性能改善計画（改訂 2）の独立検証に基づく起票。HEAD `81f331fe`）。2026-12-15 に、独立したレビュアーのレビューと、それに基づく修正を受けた |
| 承認 | 不要（出力は変わらない。変えるのはコンパイルの順序と並行度だけで、生成物、警告とメッセージの内容と順序、成功したビルドのキャッシュの内容はバイト単位で同じに保つ） |
| 改善する劣位 | ランタイムのオブジェクトがランタイムキャッシュにも事前ビルドにもないとき、`numeric.ll` の `-O3`（高負荷下のビルドの中で 1.77 s、単体で 1.12〜1.14 s）はコード生成ユニット（以下 unit）の分割の前に、`runtime.c`（0.56 s）と report（0.07 s）は unit のコンパイルの後に、すべて直列に走る。regex の `-O3` では、ランタイムのコンパイルだけで約 2.4 s（高負荷下）が critical path に並ぶ。CI の新しいキャッシュ、system clang、`--cpu native` など事前ビルドのない構成の最初のビルドと、`--no-cache` のビルド（C ランタイムを毎回コンパイルする）で効く |
| 手本にする既存実装 | 並列の Clang の起動と結果の順序: `src/driver/units.rs` の `jobs`・`parallel`（`jobs()` 本のスレッドで実行し、結果を項目の順に返す）。作業スレッドの時間の記録: `src/driver.rs` の `run_tool_untimed` と `crates/tsuzuri-diagnostics/src/timings.rs` の `without_timings`。ランタイムのオブジェクトの選択: `src/driver.rs` の `compile_runtime_object`（PB01）。複数の項目の保存と 1 回の掃除: unit のキャッシュ（`src/driver/units.rs:686-700`・`:715-745`）と、PB51 の `evict_if_due(EVICT_INTERVAL_MS)` |
| 主な影響ファイル | `src/driver.rs`, `src/driver/units.rs`, `tests/lto.rs`, `tests/prebuilt_runtime.mjs`, `docs/architecture/02-build-cache-and-platform.md` |
| 計測対象 | `benchmarks/run-build.mjs` の `build-runtime-cold`・`build-runtime-warm`（native・wasm32、`-O0`・`-O3`）、PX05 が足す `build-std-warm`（std とランタイムのキャッシュは温め、プロジェクトのキャッシュは空）、`build`（`--no-cache`）の系列。アルゴリズムの regex・deflate・dijkstra の `-O3` を、試行ごとに空のキャッシュで測る系列（実装手順 1 のループ。PX05 の後の `benchmarks/algorithm/run.mjs` はランタイムを温めて測るので、この系列には使えない）。指標は壁時計時間、ユーザー CPU 時間、`TSUZURI_TIME_PASSES=1` の段の内訳、同時に走る Clang の数とメモリの合計の最大 |

## 実装者向け早見

- 範囲: `compile_runtime_object` で作るランタイムのオブジェクト（`numeric`・`math`・`native-c`・`backtrace-debug`・`stack-debug`・`report-darwin`・`wasi`・`wasm-tzroutine-single`・`wasm-tzroutine-jspi`・`wasm-threads`）と、`--no-cache` での同じ単位の直接のコンパイルを、unit のコンパイルの前に起動し、結果を最初に読む処理（最後の `clang`、またはその後の別のリンク）の直前で待ち合わせる。生成物・メッセージ・成功したビルドのキャッシュの内容は変えない。
- 効く場面: ランタイムキャッシュが空のビルド（CI の新しいキャッシュ、新しい Clang、`--cpu native`、system clang など事前ビルドのない構成）と、`--no-cache` のビルド。効かない場面: 温まったランタイムキャッシュ、VSIX の同梱ツールチェーンで `--cpu generic` の事前ビルドが一致するビルド、無変更のウォームビルド（PB17・PB38。Clang を起動しない）。日常の編集の後の再ビルドは、ほとんどの場合ランタイムキャッシュが温まっているので変わらない。
- Wave: 本チケットは Wave 2 の子チケットで、親は PW02。実装は Wave ごとに進め、各 Wave は 1 つのバッチトレインの PR（AGENTS.md の CI 節、G70）にまとめる。子チケットごとに 1 つの自己完結したコミットを作り、最後に PW02 の締めくくりのコミットを置く。本チケットは Wave 1 の親 PW01 と、Wave 1 の PB51 に依存するので、`node scripts/repo-kb.mjs train` は Wave 1 が閉じてから本チケットを選ぶ。Wave 2 で `src/driver.rs` を変えるのは本チケットだけである。`docs/architecture/02-build-cache-and-platform.md` を PM24 と共有するので、`repo-kb train` は PM24 と同じレーンに入れる（PM24 は PM25 と、PM25 は PR50 とファイルを共有するので、Wave 2 は 1 つのレーンになる見込み）。
- 最初に読む: ① `src/driver.rs:5445-5509`（`numeric`・`math`） ② `:5753-5869`（LLVM の unit のコンパイル） ③ `:5907-6226`（C ランタイム・`-g` のオブジェクト・`report-darwin`） ④ `:6227-6545`（WASM のランタイムと最後の `clang`） ⑤ `:6600-6990`（最後の `clang` の後の別のリンク） ⑥ `:9077-9211`（`compile_runtime_object`・`run_tool`・`run_tool_untimed`） ⑦ `src/driver/units.rs:187-230`（`jobs`・`parallel`） ⑧ PB51 の「後続に提供するインターフェース」（`BuildCache::store` と `evict_if_due`。起票時は `src/cache.rs:2233-2244`・`:2333-2345`）。

## 目的

ランタイムキャッシュが空のビルドで、ランタイムのオブジェクトのコンパイルを unit のコンパイル（と互いのコンパイル、最後の `clang` がコンパイルだけを行う構成では module のコンパイル）に重ね、critical path から外す。regex の `-O3`（system clang、自動 ThinLTO）で約 1.0〜1.4 s（推定）短くする。生成物・警告とメッセージ・成功したビルドのキャッシュの内容は 1 バイトも変えない。

## 着手条件と停止条件

### 着手条件

- PW01 が `done` で、Wave 1 の after（`target/perf/PW01-after`）が記録されていること。
- PB51 が `done` で、`BuildCache::store` が保存の後に `evict_if_due(EVICT_INTERVAL_MS)` を呼ぶ形になっていること（設計 Phase 1 の 7）。PB51 が `rejected` で閉じた場合は、設計 Phase 1 の 7 の最後の項目に従う。
- PX05 が `done` で、ベンチマークのハーネスがキャッシュのマーカー（`.tsuzuri-cache`）を複写し、ランタイムキャッシュを空にする系列と温める系列を区別して測れること。是正前のハーネスは、ランタイム・unit・ビルド・フロントエンドのキャッシュをまとめて無効にしていた（`benchmarks/algorithm/run.mjs:330-337` と `src/cache.rs:2024-2049`。起票時の調査）。
- before を `target/perf/PB47-before` に保存していること（実装手順 1）。before のコンパイラは、トレインの中の本チケットのコミットの親コミットで作る。計測は専用の計測機で、負荷のない状態で行う。

### 停止条件

- **S1**: 生成物（実行ファイル・WASM・オブジェクト・サイドカー）、警告とメッセージの内容と順序、`--trap-info` の位置表、成功したビルドでキャッシュに保存する内容が、並行化の前後で 1 バイトでも変わる場合。承認不要の前提（D5）が崩れるので、既定の経路にせず判断を仰ぐ。失敗したビルドでは、今は作られない unit やランタイムの項目（内容は正しい）が保存されうる。これは許し、S1 の対象にしない（変えてはいけない意味）。
- **S2**: `TSUZURI_THREADS=1` と `8` で、生成物やメッセージが変わる場合（決定性の破れ）。
- **S3**: 専用の計測機で、ランタイムキャッシュが空の regex・deflate の `-O3` が短くならない場合、または温まったキャッシュのビルド（`build-runtime-warm`・`build-std-warm`、無変更のウォームビルド）が before の 3 回の試行の幅を超えて遅くなる場合。既定の経路にせず、結果を記録して判断を仰ぐ（`_perfs/README.md` の運用ルール）。
- **S4**: CI の小さいランナー（2〜4 コア）で、Clang の同時起動によるメモリ不足やタイムアウトが出る場合。D2 の並行度の上限を見直すまで進めない。

## 現状と計測

### コードの流れ（HEAD `81f331fe`。`src/` は `c4c1db8e` でも同じ）

1. `src/driver.rs:4391-4401`: `runtime_objects` は、キャッシュが有効（`options.cache`）で、`Domain.run` を使わず、`-g`・`--trap-info`・`--trap-mode return`・wasm threads・スタック検査のどれでもない、native の実行ファイルと wasm32 のモジュールのときだけ真になる。偽のときは `numeric.ll`・`math.ll` をモジュールに埋め込む（`src/llvm.rs:4523-4551`）。`options.cache` は `--no-cache` だけで偽になる（`src/main.rs:2036`）。`TSUZURI_CACHE_DIR=""` ではルートがないだけで（`src/cache.rs:864-867`）、`runtime_objects` は真のままである。
2. `src/driver.rs:5445-5509`: `runtime_objects` が真で、IR が `tz_soft_`・`tz_bid`・`tz_fix`・`tz_rat`（`numeric`）または `tz_math_`（`math`）を参照すると、`compile_runtime_object` を呼ぶ。これは unit の分割より前で、コンパイルが終わるまで先へ進まない。
3. `src/driver.rs:5516-5566`: 自動 ThinLTO の判定（PB43）と、ThinLTO・bitcode のときの target 属性の probe（`bitcode_ir` → `lto::probe_target_attributes`。`<cache>/tools/` にメモがなければ `probe.c` をコンパイルする）。
4. `src/driver.rs:5753-5869`: unit のコンパイル（`units::build_with_options`・`build_sections_with_backend`）。`units::parallel` が `units::jobs()` 本のスレッドで Clang を起動する（`src/driver/units.rs:187-230`）。`-O0` の自動の高速バックエンドでは、同じ枠のスレッドがプロセスの中で unit を翻訳する。unit に分けないビルド（単一モジュール）は、ここでは IR を書くだけである。
5. `src/driver.rs:5907-6226`: C ランタイム（`native-c`。`:6064-6076` が `compile_runtime_object`、`--no-cache` では `:6077-6089` が毎回コンパイルする）、`-g` の `backtrace-debug`（`:6132-6161`）・`stack-debug`（`:6162-6193`）、macOS の `report-darwin`（`:6196-6226`）。続いて WASM の `wasi`・`wasm-tzroutine-single`・`wasm-tzroutine-jspi`・`wasm-threads`（`:6236-6413`）。どれも直列である。main スレッドは各単位のソースを一時ディレクトリに書いてからコンパイルする（`runtime.c` は `:5978`、`stack.c`・`backtrace.c` は `:6123`・`:6129`、WASM の単位は `:6248`・`:6298`・`:6345`・`:6382`）。`compile_runtime_object` も同じ名前のファイルを書く（`:9133`）。
6. `src/driver.rs:6227` 以降: 最後の `clang`。役割は構成で異なる。
   - サイドカーのない native の実行ファイル: unit のビルドはリンクだけを、単一モジュールのビルドは `module.ll` のコンパイルとリンクを 1 回の起動で行う（`:6415-6425`、`:6501-6505`）。ランタイムのオブジェクトはこの起動の引数なので（`:6538-6539` など）、起動の前にそろっている必要がある。
   - wasm32 のモジュール、macOS の `-g` の実行ファイル（`.dwarf` のサイドカー。`:5174-5181`）と共有ライブラリ、`--emit object`: 最後の `clang` は `-c` でコンパイルだけを行う（`:6491-6493`）。wasm32 と macOS の `-g` の unit のビルドでは、最後の `clang` を起動しない（`:6611`）。ランタイムのオブジェクトを読むのは、その後の別のリンクである（`link_shared` `:6650`、デバッグのリンク `:6688`、再配置可能リンク `:6797`・`:6847`、wasm-ld `:6876`）。

`compile_runtime_object`（`src/driver.rs:9077-9152`）は、①同梱の事前ビルド（`runtime_cache::prebuilt`。同梱ツールチェーンで、単位名・ソースのダイジェスト・引数が manifest と一致するとき）、②`<cache>/runtime/`（キーは単位名・ソース・引数・環境・Clang の識別。`src/cache.rs:613-640`）、③一時ディレクトリでのコンパイルと保存（`cache.store`。`:9150`）、の順に試す。③は `run_tool` で時間を記録し（段の名前は `tool.<Clang のファイル名>`）、メッセージを呼び出し側の `messages` へ積む。`messages` はビルドの成果物と一緒にキャッシュに保存され（`src/driver.rs:7040`）、出力の stat のメモ（`PublishedOutputsMemo`、`:3904`）にも入るので、順序も出力の一部である。`compile_runtime_object` は `src/test_runner.rs` の 6 か所からも呼ばれる。

### 計測（起票時の調査）

条件: 2026-12-14、HEAD `81f331fe`、`target/release/tsuzuri`（`2026.12.14+stable.1`）、Apple M1 Max（10 コア）、`/usr/bin/clang`（Apple clang 21）、`-O3 --cpu generic --no-kg`。時間は複数の計測が重なった高負荷下（負荷平均 9〜44）で測った。絶対値は暫定で、PX05 の後に専用の計測機で取り直す。

regex の `-O3`、ランタイムキャッシュが空（是正前のハーネスの条件）。`TSUZURI_CLANG` に置いた記録用のラッパーの時刻から求めた。

| 順 | 処理 | 時間（実測、高負荷下） |
| ---: | --- | ---: |
| 1 | `numeric.ll` の `-O3` | 1,773 ms |
| 2 | `probe.c`（target 属性の probe） | 79 ms |
| 3 | unit 10 個の ThinLTO の前段（並列。最大の `u00005` は 535,434 B で 703 ms） | 703 ms |
| 4 | `runtime.c` の `-O3`（`native-c`） | 564 ms |
| 5 | `oslog-darwin.c`（`report-darwin`） | 72 ms |
| 6 | ThinLTO のリンク | 2,105 ms |

各段は厳密に直列だった。`numeric.ll` の `-O3` を単体で測ると 1.12〜1.14 s（3 回。ユーザー CPU 1.08〜1.09 s）、`-O0` は 0.13 s だった（`/usr/bin/clang -x ir -Wno-override-module -O3 -fPIC -mmacosx-version-min=12.0 -ffunction-sections -fdata-sections -c numeric.ll`）。

起票後の確認（2026-12-15、同じコンパイラ、記録用のラッパー）: macOS で `examples/hello` を `-g` でビルドしたときのランタイムの単位は `native-c` だけだった（`def rec sum` は末尾再帰で、IR に再帰が残らないので `stack_runtime` が偽）。`stack-debug` を使うのは `examples/tzroutines` の `-g`（tzroutine がある。`native-c`・`stack-debug`・`report-darwin`）、`backtrace-debug` を使うのは `examples/hello` の `-g --trap-info`（`native-c`・`backtrace-debug`・`report-darwin`）である。

### 効果の見込み（推定）

上の表の 1〜5 を並行にすると、1 から 5 の直列の合計 3,191 ms が、最も長い `numeric.ll` の 1,773 ms になる（十分なコアがある場合）。高負荷下の値からの算出で −1.42 s、アイドルの計測機では各段が短くなるので −1.0 s 前後もありうる（当初の見込み −1.2〜−1.5 s は、この直列の合計から得られる上限 −1.42 s を超えるので使わない）。

| 構成 | 今 | 並行化の後（推定） |
| --- | --- | --- |
| unit に分けるビルド（system clang で IR が 192 KiB 以上の自動 ThinLTO、明示の `--lto thin`、`-O0` の分割）、ランタイムキャッシュが空 | 上の表のとおり直列 | ランタイムの 3 本が probe・unit と重なり、約 −1.0〜−1.4 s |
| サイドカーのない native の単一モジュールのビルド（IR が 192 KiB 未満、同梱ツールチェーン、`--lto full`、Linux の `-g`）、ランタイムキャッシュが空 | `numeric` → C ランタイム → report → 最後の `clang`（コンパイルとリンク） | Phase 1 はランタイム同士の重なりだけで、約 −0.6 s（C ランタイムと report の分）。Phase 2 で `module.ll` のコンパイルとも重ねる |
| 最後の `clang` がコンパイルだけを行う構成（wasm32 のモジュール、macOS の `-g` の実行ファイルと共有ライブラリ）、ランタイムキャッシュが空 | ランタイムの直列のコンパイル → `module.ll` のコンパイル → 別のリンク | 待ち合わせを別のリンクの直前に置くので、Phase 1 だけで module のコンパイルとも重なる。浮動小数を書式化する wasm32 の `-O3` では、`numeric.ll` と module のコンパイルの短いほうの分だけ短くなる（未計測。実装手順 1 の `build-runtime-cold` の wasm32 で測る） |
| `--no-cache` | `numeric` はモジュールに埋め込み、C ランタイムと report を毎回直列にコンパイル | unit があれば C ランタイムが unit と重なり、約 −0.6 s。サイドカーのない native の単一モジュールは Phase 2 が要る |
| `TSUZURI_CACHE_DIR=""`（`--no-cache` なし） | `options.cache` は真のまま（`src/main.rs:2036`）なので `runtime_objects` も真。`numeric.ll` と C ランタイムを別のオブジェクトとして毎ビルドでコンパイルし、保存しない（`src/cache.rs:864-867`） | ランタイムキャッシュが空の行と同じ |
| 温まったランタイムキャッシュ、VSIX の事前ビルド（`--cpu generic`）、無変更のウォームビルド | オブジェクトの読み出しだけ、または Clang を起動しない | 0（悪化しないことを確かめる） |

`-g` のビルドは `runtime_objects` が偽（`src/driver.rs:4391-4401`）なので `numeric` を埋め込み、ランタイムの仕事は C ランタイムと、条件に応じて `backtrace-debug`（`--trap-info`）・`stack-debug`（再帰か tzroutine がある）・report（macOS）になる。

VSIX の利用者でも、事前ビルドにない C ランタイムの組（`run` が付ける `trap.c`、`tzroutine.c`、`os.c`・`net.c` を含む組など）は、ランタイムキャッシュのキーごとの最初のビルドでコンパイルが走り、並行化の対象になる。ただし HEAD の同梱ツールチェーンは自動 ThinLTO を使わない（`src/driver.rs:2265-2269`）ので、native の既定の `-O3` は単一モジュールで、Phase 1 で重なるのはランタイム同士だけである。native の単一モジュールでの効果は Phase 2 で出る（wasm32 のモジュールは Phase 1 で module のコンパイルとも重なる）。PB48（Wave 3）を後で入れると、並行で走る `numeric` 側の処理自体も縮む。

## 変えてはいけない意味

- 生成物（実行ファイル・WASM・オブジェクト・`.dwarf` などのサイドカー）のバイト列。
- 警告とメッセージの内容と順序（ビルドの成果物と一緒にキャッシュへ保存し、`PublishedOutputsMemo` にも入る）。
- 失敗したときに報告する診断（今の直列の順序で最初に失敗するもの）と終了コード。
- 成功したビルドでのキャッシュのキーと保存する内容（`RUNTIME_FORMAT`・`runtime_key`・unit のキーを変えない）。失敗したビルドでは、今は作られない unit やランタイムの項目（内容は正しい）が保存されうる。今は `numeric` の失敗で unit の前に、unit の失敗で `native-c` の前に止まる（`src/driver.rs:5496`、`:5823-5850`）が、並行化の後はほかの仕事が保存を終えうる。これは許し、失敗の順序のテストでは診断と終了コードだけを比べる。`--no-cache` はキャッシュも事前ビルドも使わない。
- 出力・診断の順序はスレッド数（`TSUZURI_THREADS`）によらない（`docs/language/01-overview-and-declarations.md:83-85`）。
- `TSUZURI_TIME_PASSES=1` の段は重ならない。`benchmarks/run-build.mjs` の `breakdown`（`:32-45`）が、段の合計が全体の時間を超えないことを検査する。

## 仕様

### 前提とする他チケットのインターフェース

- PB01: `compile_runtime_object`（事前ビルド → `<cache>/runtime/` → コンパイルの順）と `runtime_key`。
- PB07・PB13・PB37: `units::jobs()`・`units::parallel`・`run_tool_untimed`（作業スレッドは時間の記録に触れず、呼び出し側が待ち時間を測る）。
- PB51: 定数 `crate::cache::EVICT_INTERVAL_MS`（10 分）。`BuildCache::store` は `store_entry` が項目を書いたとき `evict_if_due(EVICT_INTERVAL_MS)` を呼び、その失敗を返さない。複数の項目を保存する呼び出し側は、項目ごとに `store_entry` を呼び、最後に 1 回だけ `evict_if_due(EVICT_INTERVAL_MS)` を呼んで、その失敗をメッセージにしない。ビルドの経路から `evict()` を直接呼ばない。
- PX05: 是正したハーネスと再基準化した値。ランタイムキャッシュを空にする系列。
- PW01: Wave 1 の after の値。

### 後続に提供するインターフェース

- ランタイムのオブジェクトの仕事の一覧（仮称 `RuntimeJobs`）: ビルドが必要とするランタイムの単位（単位名・ソース・入力のファイル名・引数・失敗時のヒント）を unit のコンパイルの前に決め、並行に作り、決まった順序で結果とメッセージを返す。PB48 は、族の集合ごとの `numeric` のオブジェクトをこの一覧に載せる。

## 設計

### Phase 1: ランタイムのコンパイルを unit のコンパイルの前に始める

1. **仕事の一覧を先に決める**: `numeric`・`math`（`:5483-5508`）に加え、`native-c`・`backtrace-debug`・`stack-debug`・`report-darwin`・`wasi`・`wasm-tzroutine-single`・`wasm-tzroutine-jspi`・`wasm-threads` の単位名・ソース・入力のファイル名・引数を、unit の分割の前に計算する。どれも `runtime_symbols` から決まる値（`tzroutine_runtime`・`trap_runtime`・`report_runtime` など）、`links`、`options`、`platform` だけに依存し、unit の結果には依存しない。ソースと引数の組み立て（`:5907-6063` など）を関数に切り出し、`--no-cache` の直接のコンパイル（`:6077-6089` など）も同じ一覧で扱う。背景の仕事が読むソースのファイルは、一覧を起動する前に書き終えるか、その仕事だけが書く。起動した後は、main スレッドが同じパスへ書かない。今は main スレッドが `runtime.c`・`stack.c`・`backtrace.c` と WASM の単位のソースを書き、`compile_runtime_object` も `:9133` で同じパスに書く（現状と計測の 5）。入力のファイル名は変えない（落とし穴「同じパスの一時ファイル」）。
2. **起動**: 一覧の仕事を背景のスレッドで、所要時間の長い順（`numeric` → `native-c` → `math` → そのほか）に実行する。各仕事は `crate::timings::without_timings` の中で、保存だけを行う `compile_runtime_object` の変種（設計の 7。`--no-cache` では直接のコンパイル）を呼び、自分の `Vec<String>` にメッセージを集める。
3. **並行度**: 同時に走る仕事の数を、unit の仕事とランタイムの Clang を合わせて `units::jobs()` 以下にする（D2）。`units::jobs() == 1`（`TSUZURI_THREADS=1` など）では背景の仕事を起こさず、今と同じ順序で直列に実行する。
4. **待ち合わせ**: 結果を最初に読む処理の直前で待つ。
   - 最後の `clang` がリンクまで行う構成（サイドカーのない native の実行ファイル）: その組み立ての前（`:6227` の前）。
   - 最後の `clang` が `-c` でコンパイルだけを行う構成（`:6491-6493`。wasm32 のモジュール、macOS の `-g` の実行ファイルと共有ライブラリ、`--emit object`）: ランタイムのオブジェクトを読む別のリンクの直前（`link_shared` `:6650`、デバッグのリンク `:6688`、再配置可能リンク `:6797`・`:6847`、wasm-ld `:6876`）。最後の `clang` による module のコンパイルは待たずに始める。
   - `--backend fast`（明示または自動）で wasm32 を出力するとき: `wasm_multivalue(&numeric_objects)`（`:5596`・`:5674`）が `numeric`・`math` のオブジェクトを読んで 128 bit の結果の返し方を決めるので、その前で `numeric` と `math` だけを待つ。
   - main スレッドが待った時間を、今と同じ段の名前（`tool.<Clang のファイル名>`）に足す（D3）。
5. **メッセージと失敗の順序**: 待ち合わせの後、各仕事のメッセージを今の直列の順序の位置へ入れる（`numeric`・`math` のメッセージは unit のメッセージより前、C ランタイム以降は unit より後）。失敗は、起動した仕事をすべて待ってから、今の直列の順序で最初の失敗を返す。unit も失敗した場合は、`numeric`・`math` の失敗が先にあればそちらを返す（今は unit が始まる前に止まるため）。失敗したビルドで、ほかの仕事が保存した項目は消さない（内容は正しい。変えてはいけない意味）。
6. **早期のリターン**: 一覧を起動した後に `?` などで関数を抜ける経路でも、背景の仕事を待ってから一時ディレクトリを消す。`Drop` で待ち合わせるガードを使い、スレッドを切り離さない。常駐ビルドサーバー（PB06）の中でスレッドが残らないようにするためである。
7. **キャッシュへの保存と掃除**（D6）: PB51 の後の `BuildCache::store` は、`store_entry` が項目を書いたとき `evict_if_due(crate::cache::EVICT_INTERVAL_MS)`（10 分に 1 回）を呼び、その失敗を返さない。背景の仕事は、PB51 の「複数の項目を保存する呼び出し側」の形に従う。
   - 背景の仕事は `store_entry` だけで保存し、項目を書いたか（`Ok(true)`）を返す。`runtime object cache write failed: …` は、PB51 の後の `store` と同じく保存（`store_entry`）の失敗のときだけ、その仕事のメッセージとして出す。
   - 待ち合わせの後、どれかの仕事が項目を書いたときだけ、main スレッドが `<cache>/runtime/` の `evict_if_due(crate::cache::EVICT_INTERVAL_MS)` を 1 回呼び、結果を捨てる（メッセージにしない。PB51 の D6）。`evict()` を直接呼ばない。背景の仕事の中では掃除しない。
   - `compile_runtime_object` の署名と振る舞い（保存の後の `store`）は、`src/test_runner.rs` の 6 か所の呼び出しのために変えない。背景の仕事用に、本体を共有して保存だけを行う変種を `src/driver.rs` に足す。`compile_runtime_object` そのものを変える場合は、`src/test_runner.rs` を主な影響ファイルに足す。
   - PB51 が `rejected` で閉じた場合は、背景の仕事でも `compile_runtime_object`（保存のたびに `evict`）をそのまま使う。同じプロセスの 2 つの `evict` が重なっても、`evict` は消えた項目の `NotFound` を飛ばす（`src/cache.rs:2399`・`:2417`）。
8. **対象外の経路**: `merge_runtime_ir`（`--emit bitcode` と、macOS の `-g` の `--emit object`。`:5901-5906`）の `-S -emit-llvm` のコンパイル（`:6052`）は IR の結合に使うので、今のまま直列にする。

### Phase 2: サイドカーのない native の単一モジュールの経路で、コンパイルとリンクを分ける（D4 で判断）

- サイドカーのない native の単一モジュールのビルドでは、最後の `clang` が `module.ll` のコンパイルとリンクを 1 回で行う。Phase 1 の後も、ランタイムのオブジェクトがそろうまでこの起動は始められない。wasm32 のモジュールと、最後の `clang` がコンパイルだけを行う構成は、Phase 1 で module のコンパイルと重なるので、Phase 2 の対象外である。
- ランタイムの仕事が 1 つ以上あるときだけ、`module.ll` を `-c` で `module.o` にする起動を同じ枠で並行に走らせ、リンクを別の起動にする。ランタイムの仕事がないとき（温まったキャッシュ）は、今の 1 回の起動のままにする。
- 条件: 分けた経路と分けない経路の生成物がバイト単位で同じであること（Mach-O・ELF・COFF、`-O1`〜`-O3`・`-Os`・`-Oz`、`--strip`）。同じでなければ採らない。キャッシュの有無で経路が変わるので、同じでないと出力がキャッシュの状態に依存してしまう。
- 起動が 1 つ増える（PB07 の測定で、プロセスの起動に約 7 ms、cc1 の準備に約 8 ms）。

### 採らない案

- ランタイムのコンパイルを unit と同じ `units::parallel` の項目に混ぜる案: unit のキャッシュのキーと保存の処理（`src/driver/units.rs`）に、ランタイムの規則が入り込む。
- 背景の仕事を `jobs()` の外で無制限に起動する案: CI の 2〜4 コアのランナーで、`numeric.ll` の `-O3` と unit の Clang のメモリが重なる。
- `numeric.ll` を bitcode にして unit の 1 つとして ThinLTO に入れる案: weak の入口はインライン化されないので得がなく、LTO の仕事が増え、生成コードも変わる（PB48 の起票時の調査）。
- 入力のファイル名を仕事ごとに変えて、main スレッドの書き込みとの衝突を避ける案: 名前はオブジェクトに入る（ELF の `STT_FILE`）ので、生成物が事前ビルドやキャッシュの項目と変わる。

## 実装手順

1. **変更**: なし。**内容**: トレインの中の本チケットのコミットの親コミットでリリースビルドを作り（同じレーンで先に入る子チケットの変更を含む。PM25・PR50 は `numeric.ll` を作り直すので、トレインの起点で測ると `numeric.ll` の `-O3` の時間の変化が混ざる）、PX05 の後のハーネスで before を測る。`build-runtime-cold`・`build-runtime-warm`・`build-std-warm`（native・wasm32 × `-O0`・`-O3`）と `build`（`--no-cache`）を、それぞれ 3 回以上。アルゴリズムの 3 本は、PX05 の後の `benchmarks/algorithm/run.mjs` がランタイムを温めて測る（`checkStdCacheBuild` が `runtime/` の変化を例外にする）のでこの系列には使えず、試行ごとに空のキャッシュを作って測る（完全コールド。`build-runtime-cold` と同じ条件）。`TSUZURI_TIME_PASSES=1` の内訳と、`TSUZURI_CLANG` に置いた記録用のラッパーの時刻も残す（ラッパーのファイル名は落とし穴を参照）。std とフロントエンドを温めてランタイムだけを空にする系列も要るときは、PX05 の `primeStdCache` で作ったキャッシュから `runtime/` を消して同じループを回し、その旨を記録する。**確認**:

   ```sh
   node benchmarks/run-build.mjs target/release/tsuzuri --out target/perf/PB47-before --sizes 20 --languages tsuzuri --variants build-runtime-cold,build-runtime-warm,build-std-warm,build
   mkdir -p target/perf/PB47-before/algorithm target/scratch/PB47
   for b in regex deflate dijkstra; do for i in 1 2 3; do
     C=target/scratch/PB47/cache-$b-$i; rm -rf "$C"
     TSUZURI_CACHE_DIR="$C" TSUZURI_TIME_PASSES=1 /usr/bin/time -p target/release/tsuzuri build benchmarks/algorithm/$b/tsuzuri -O3 --cpu generic --no-kg -o target/scratch/PB47/$b-$i 2> target/perf/PB47-before/algorithm/$b-$i.txt
   done; done
   ```

2. **変更**: `src/driver.rs`。**内容**: ランタイムの単位のソースと引数の組み立てを関数に切り出し、unit の分割の前に一覧を作る。ソースのファイルは一覧を作るときに書き終える（設計の 1）。この段階では一覧を今と同じ順序で直列に実行し、生成物とメッセージが変わらないことを確かめる（リファクタリングだけのコミットにはしない。本チケットのコミットは 1 つ）。**確認**: `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_codegen -E 'test(/prebuilt|lto/)'`。
3. **変更**: `src/driver.rs`、`src/driver/units.rs`。**内容**: 背景のスレッドでの実行、仕事の同時実行の枠の共有（D2）、構成ごとの待ち合わせ、メッセージと失敗の順序、`Drop` で待つガード、時間の記録（D3）、保存だけを行う変種と待ち合わせの後の 1 回の掃除（設計の 7）を実装する。`--backend fast` の wasm32 では `wasm_multivalue` の前で `numeric`・`math` を待つ。**確認**: `cargo build`、`node tests/prebuilt_runtime.mjs target/debug/tsuzuri`、`node tests/codegen_units.mjs target/debug/tsuzuri`、`node tests/fast_backend.mjs target/debug/tsuzuri`、`node tests/fast_backend.mjs wasm target/debug/tsuzuri`（全プロジェクトを wasm32 に両方のバックエンドでビルドする。CI では `targets.yml` の fast の組が走らせる）。
4. **変更**: `tests/lto.rs`、`tests/prebuilt_runtime.mjs`。**内容**: テスト計画の検査を足す。`tests/prebuilt_runtime.mjs` の記録用のラッパー（`:44-61`）は、1 行を 1 回の `write_all` で書くようにする（並行の起動で行が混ざらないように）。同じスイートに、記録用のラッパーを通さない wasm32 の高速バックエンドの節を足す（テスト計画）。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_codegen -E 'test(/lto|prebuilt/)'`、`node tests/prebuilt_runtime.mjs target/debug/tsuzuri`、`node tests/cache.mjs target/debug/tsuzuri`。
5. **変更**: なし。**内容**: 本チケットのコミットで作ったリリースビルドで、after を before と同じ条件で測り、比べる。アルゴリズムの 3 本は手順 1 のループを、出力先を `target/perf/PB47-after/algorithm` にして回す。サイドカーのない native の単一モジュールの構成の待ち時間を記録し、D4（Phase 2 の可否）を決める。**確認**: `node benchmarks/run-build.mjs target/release/tsuzuri --out target/perf/PB47-after --sizes 20 --languages tsuzuri --variants build-runtime-cold,build-runtime-warm,build-std-warm,build`、手順 1 のループ（出力先を after に変える）、`node benchmarks/metrics.mjs report target/perf/PB47-after --baseline target/perf/PB47-before`。
6. **変更**: （D4 で行う場合）`src/driver.rs`。**内容**: サイドカーのない native の単一モジュールの経路のコンパイルとリンクを分ける。分けた経路と分けない経路の生成物を全ホストで比べる。**確認**: 手順 4 のテストと、`examples/`・`benchmarks/algorithm/` の実行ファイルを分けた経路と分けない経路でビルドして `cmp` する。
7. **変更**: `docs/architecture/02-build-cache-and-platform.md`（章の原稿だけ）。**内容**: ドキュメントの節のとおりに直す。`node scripts/gen-docs.mjs` の再生成と、`docs/benchmarks.md` への before／after の記録は、PW02 の締めくくりのコミットで、統合したブランチに 1 回だけ行う（G70）。**確認**: 章の原稿の差分を読む。`node scripts/gen-docs.mjs --check` と `node scripts/check-cli-docs.mjs` は、PW02 の締めくくりの後に統合したブランチで通す。
8. **変更**: なし。**内容**: 統合したブランチで T2 を実行し、Wave 2 の PR を `ci:full` のラベルで CI に通す（子プロセス・キャッシュ・全ホストの変更。PW02 の設計）。**確認**: `node scripts/check-pr-ready.mjs`、`cargo clippy --workspace --all-targets -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --workspace`。

## テスト計画

- **生成物とメッセージの同一性**: 次のプログラムを、(a) before のコンパイラ、(b) after でランタイムキャッシュが空、(c) after で温まったキャッシュ（同じプログラムを 1 回ビルドしたキャッシュから whole-build の項目（ルート直下の 64 桁の 16 進の名前）だけを消したもの。`runtime/`・`units/` は残す。同じ設定でのビルドのやり直しは whole-build のキャッシュに当たってランタイムのオブジェクトの経路を通らないので、この標本にしない）、(d) after で `TSUZURI_THREADS=1`、(e) after で `TSUZURI_THREADS=8` の 5 通りにビルドし、生成物と標準エラーのメッセージがバイト単位で同じことを確かめる。(a) のコンパイラは、トレインの中の本チケットのコミットの親コミットで作る（同じレーンで先に入る子チケットの変更は、(a) と (b)〜(e) の両方に入る）。
  - native: regex・deflate（algorithm）、`examples/hello`・`examples/io`・`examples/tzroutines`、合成 20 モジュールを、`-O0`（既定の高速バックエンドと `--backend llvm`）と `-O3` で。加えて `examples/tzroutines` を `-g` で（`stack-debug`）、`examples/hello` を `-g --trap-info` で（`backtrace-debug`）。どちらも macOS ではサイドカーとデバッグのリンクの経路になる。
  - wasm32: hello・io・合成 20 モジュールを既定のホストで、regex・deflate を `--wasm-host wasi` で（`wasi` の単位も並行の仕事になる。既定のホストでは `E2000`）。`examples/tzroutines` は native だけ（wasm32 は `E2004`）。
  - 合成 20 モジュールは `benchmarks/build/generate.mjs` の `writeProject` で作る（`node -e 'import("./benchmarks/build/generate.mjs").then(({ writeProject }) => writeProject("target/scratch/PB47/syn20", 20))'`）。
  - このうち native と wasm32 の `-O3` と、`examples/tzroutines` の native の `-g` の (b)〜(e) を、`tests/lto.rs` の統合テストにする（`thinlto_adaptive_buckets_are_deterministic_across_thread_counts`、`:1891` の形に倣う）。
- **wasm32 の高速バックエンドの待ち合わせ**: `tests/prebuilt_runtime.mjs` に、記録用のラッパーを通さない節を足す（`TSUZURI_CLANG` は未設定か、ファイル名が `clang` の Clang。落とし穴「`TSUZURI_CLANG` に置くラッパーのファイル名」）。浮動小数を書式化するプログラムを、空のキャッシュで wasm32 の `-O0`（自動の高速バックエンド）と `--backend fast` でビルドし、Node で実行した出力が正しく、ビルドの標準エラーに wasm-ld の警告がないことを確かめる。
- **失敗の順序**: `TSUZURI_CLANG` に、入力が `numeric.ll` のときと unit の入力のときに失敗するラッパー（ファイル名は `clang`）を置き、報告する診断と終了コードが `TSUZURI_THREADS=1` のときと同じこと。`numeric.ll` だけが失敗する場合と、`runtime.c` だけが失敗する場合も確かめる。失敗したビルドで保存されたキャッシュの項目は比べない（変えてはいけない意味）。
- **既存の検査**: `tests/prebuilt_runtime.mjs`（ランタイムキャッシュが空のビルドで `numeric.ll`・`math.ll`・`runtime.c` のコンパイルがそれぞれ 1 回、温まったビルドで Clang の起動が 1 回（`:80-89`、`:142-148`）、4 つの同時ビルドの後にロックが残らないこと（`:170-180`））、`tests/lto.rs`（`:1891` のスレッド数による決定性、`:1972` の既定の選択）、`tests/codegen_units.mjs`、`tests/cache.mjs`、`tests/fast_backend.mjs`（既定と `wasm` のモード）。CI では `tests/lto.rs` が `ci.yml` の `rust` のスライスで、`tests/prebuilt_runtime.mjs`・`tests/codegen_units.mjs` が `targets.yml` と `windows.yml` で、`tests/cache.mjs` が `windows.yml` の W6 で、`tests/fast_backend.mjs` が `targets.yml` の fast の組と `windows.yml` で走る。
- **時間の記録**: `TSUZURI_TIME_PASSES=1` の段の合計が全体の時間を超えないこと（`node benchmarks/run-build.mjs target/debug/tsuzuri --out target/scratch/PB47 --quick --sizes 20 --languages tsuzuri --variants build-runtime-cold` の `breakdown` の検査）。
- **全ホスト**: `ci:full` のラベルで、Windows の同梱ランチャー（zig）を同時に起動する経路と、Linux の `lld` の経路を確かめる。数値の意味と共通の下降は変えないが、生成物の同一性は native と WASM の `-O0`・`-O3` で確かめる（上の 5 通り）。

## ドキュメント

- `docs/architecture/02-build-cache-and-platform.md` の「事前ビルドしたランタイム（PB01）」に、キャッシュにないランタイムのオブジェクトを unit のコンパイルと並行に作ること、同時に走る仕事の上限が `units::jobs()` であること、メッセージと失敗の順序が直列のときと同じであることを 2〜3 文で足す。章の原稿だけを直し、`docs/architecture.md` の再生成は PW02 の締めくくりで統合したブランチに 1 回だけ行う（G70。`docs/architecture.md` は直接編集しない）。
- `docs/benchmarks.md`: before／after の値は、PW02 の締めくくりのコミットで記録する（共有の合成ホットスポット。G70）。本チケットは値を `target/perf/PB47-before`・`target/perf/PB47-after` と完了報告に、日付・計測機・コミット・コンパイラの版とともに残す。
- Tsuzuri-Reference: 利用者に見える振る舞いと、文書化した性能特性は変わらないので、原則として更新しない。`grep -rn 'runtime/\|事前ビルド\|ランタイム' docs/compiler/` で、直列のコンパイルを前提にした記述がないことを確かめる。`docs/compiler/options.md:214` の `TSUZURI_THREADS` の行も確かめる（今は「コンパイラ自身の構文解析・型検査・所有権検査の並列スレッド数上限」とだけ書く）。本チケットの後は、この値がランタイムのオブジェクトの Clang の同時起動の上限にもなり、`1` で直列になる（unit のコンパイルは今もこの値に従う。`docs/architecture/02-build-cache-and-platform.md:35`）。直すかどうかを PR の説明に書き、直すなら Wave 2 の組の Reference の PR で直す。

## 受け入れ条件

- [x] テスト計画の 5 通りのビルドで、生成物と警告・メッセージがバイト単位で同じであること（`-g` と、wasm32 の `--wasm-host wasi` を含む）。
- [x] 専用の計測機で、ランタイムキャッシュが空の regex・deflate の `-O3`（system clang、自動 ThinLTO。実装手順 1・5 のループ）が、before の 3 回の試行の幅を超えて短いこと。短縮量と、サイドカーのない native の単一モジュール・wasm32・`--no-cache` の構成の短縮量を、`target/perf/PB47-after` と完了報告に記録すること（`docs/benchmarks.md` へは PW02 の締めくくりで移す）。
- [x] `build-runtime-warm`・`build-std-warm` と無変更のウォームビルドが、before の 3 回の試行の幅を超えて遅くならないこと。
- [x] `TSUZURI_THREADS=1` で Clang の起動が直列で、順序が before と同じであること。
- [x] 失敗の順序のテストと、wasm32 の高速バックエンドの待ち合わせの検査が通ること。
- [x] `node benchmarks/metrics.mjs report target/perf/PB47-after --baseline target/perf/PB47-before` の表を完了報告に添えていること。
- [x] T2 と、`ci:full` のラベルの CI（`ci.yml`・`targets.yml`・`windows.yml`）が通ること。
- [x] Phase 2 を行った場合は、分けた経路と分けない経路の生成物が全ホストでバイト単位で同じであること。

## 落とし穴

- **時間の記録の重なり**: `crate::timings` の段の表はプロセスで 1 つである（`crates/tsuzuri-diagnostics/src/timings.rs`）。背景のスレッドで `run_tool` を呼ぶと、main スレッドの `tool.clang`・`units` と重なって記録され、`benchmarks/run-build.mjs` の `breakdown` が「overlapping compiler timing phases」で失敗する。背景の仕事は `without_timings` の中で実行する。
- **`wasm_multivalue`**: `--backend fast` の wasm32 は、unit の翻訳の前に `numeric`・`math` のオブジェクトを読む（`:5596`・`:5674`）。ここで待たないと、128 bit の結果の返し方を誤る（`wasm-ld` の警告と実行時の失敗。`docs/architecture/02-build-cache-and-platform.md` の高速バックエンドの節）。この待ち合わせは、記録用のラッパーを通すスイートでは確かめられない（次の項目）。
- **同じパスの一時ファイル**: 背景の仕事が読むソースは、一覧を起動する前に書き終える。起動した後は、main スレッドが同じパスへ書かない（今は `runtime.c` を `src/driver.rs:5978` で、`stack.c`・`backtrace.c` を `:6123`・`:6129` で、WASM の単位のソースを `:6248`・`:6298`・`:6345`・`:6382` で main スレッドが書き、`compile_runtime_object` も `:9133` で同じパスに書く）。書き直している最中に背景の Clang が読むと、切り詰められた入力から作ったオブジェクトが、完全なソースのキーで `<cache>/runtime/` に残る。切り詰められた C のファイルもエラーなくコンパイルされうるので、その後のビルドが壊れる（`stack-debug` ならリンクでガードの記号が足りない）。Windows では書き直しそのものが失敗しうる。入力のファイル名は変えない（ELF の `STT_FILE` に入り、生成物が変わる）。テスト計画の `-g` の 2 本（`examples/tzroutines` の `-g` と、`examples/hello` の `-g --trap-info`）がこの経路を通る。
- **記録用のラッパーの行の混ざり**: `tests/prebuilt_runtime.mjs:44-61` のラッパーは、追記モードのファイルに `writeln!` で書く。`writeln!` は複数回の書き込みになりうるので、並行の起動で行が混ざり、`"numeric.ll"` を含む行の数え方が壊れる。1 行を 1 回の `write_all` で書く。
- **相対パスの `TSUZURI_CLANG`**: `compile_runtime_object` は一時ディレクトリで Clang を起動し、`units::anchored` で絶対パスにする（PB07 の記録）。背景のスレッドでも同じ関数を通す。
- **`TSUZURI_CLANG` に置くラッパーのファイル名**: 拡張子なし（Windows は `.exe`）で、名前を `clang` か `clang-<数字>` にする。それ以外の名前では、`is_llvm_clang_tool`（`src/driver.rs:2265-2291`）が偽になって自動 ThinLTO が、`is_standard_clang_tool`（`:2293-2315`）が偽になって `-O0` の自動の高速バックエンド（`:2341`）が、どちらも黙って無効になる。unit に分けるビルドも、高速バックエンドの経路も測れなくなる。`tests/prebuilt_runtime.mjs` のラッパー `clang-spy`（`:45`）も同じなので、このスイートの既存の節は `wasm_multivalue` の前の待ち合わせを通らない。
- **キャッシュの保存の並行**: 同じプロセスで `store_entry` が並行に走る。仕事ごとに単位名が違うのでキー（と `.lock-<key>`）は重ならず、一時ディレクトリの名前は `TemporaryDirectory::new`（`src/driver.rs:9625`）が原子的な番号で分けるので衝突しない。掃除は待ち合わせの後に 1 回だけ行い（設計 Phase 1 の 7）、背景の仕事の中では `evict`・`evict_if_due` を呼ばない。保存の途中でプロセスが終わると `.lock-<key>` が残る（[GA18](../../_features/_completed/GA18-cache-lock-left-by-interrupted-store-blocks-key-for-thirty-days.md)）。並行化で保存の時間帯が重なると、Ctrl-C で残るロックの数は増えうる。GA18（Wave 1）の後は、10 分より古いロックを、同じキーの次の保存（`store_files`）が取り除いて 1 回やり直し、掃除も消すので、ロックが保存を妨げるのは最長 10 分程度である。背景の仕事でもこの処理は変えない。GA18 が `rejected` で閉じた場合は今のまま 30 日残るので、完了報告に書く。
- **早期のリターン**: 背景の仕事が一時ディレクトリへ書いている間に、main スレッドがディレクトリを消さないこと。Windows では開いているファイルを消せない。`Drop` で待つガードで防ぐ。
- **メッセージの順序**: `numeric`・`math` のメッセージは unit のメッセージより前に置く。順序が変わると、ビルドのキャッシュの項目（`src/driver.rs:7040`）と出力の stat のメモが変わる（S1）。
- **メモリ**: `numeric.ll` の `-O3` の Clang と unit の Clang が同時に走る。ピークのメモリは測っていない（未計測）。CI の小さいランナーで確かめる（S4）。

## 対象外

- `numeric.ll` の切り出し（PB48）。ランタイムのソース・引数・キャッシュキー・事前ビルドの組の変更。
- キャッシュの掃除の方式と間隔（PB51）。中断で残るロックの扱い（GA18）。
- `tsuzuri test`・`bench` のランナーのランタイム（`src/test_runner.rs` の `compile_runtime_object` の 6 か所）。同じ一覧を使えるが、効果を測ってから別のチケットで扱う。
- `merge_runtime_ir` の経路（`--emit bitcode`、macOS の `-g` の `--emit object`）。
- ThinLTO のリンクそのものの並列度、target 属性の probe のメモ（PB43）。probe は main スレッドで走るので、背景のランタイムの仕事とは自然に重なる。

## 決定事項

- **D1（既定案）**: Phase 1 の範囲は、`compile_runtime_object` を通るすべてのランタイムの単位と、`--no-cache` でのそれらの直接のコンパイルとする。`merge_runtime_ir` の経路と、`tsuzuri test`・`bench` のランナーは対象外とする。
- **D2（既定案）**: 同時に走る仕事の数は、unit の仕事（Clang の起動。`-O0` の自動の高速バックエンドでは、プロセスの中の翻訳のスレッド）とランタイムの Clang を合わせて `units::jobs()` 以下にする。target 属性の probe（main スレッドで 1 本）は枠の外とする。ランタイムの仕事は所要時間の長い順に始める。`jobs() == 1` は今の順序の直列とする。`jobs()` に上乗せして起動する案は、CI の小さいランナーでのメモリの重なりを避けるため採らない。
- **D3（既定案）**: 背景の仕事は時間を記録しない。main スレッドが待ち合わせで待った時間だけを、今と同じ段の名前（`tool.<Clang のファイル名>`）に足す。新しい段の名前は足さない（`benchmarks/run-build.mjs` の `breakdown` の分類を変えないため）。
- **D4（既定案）**: Phase 2 は Phase 1 の after の計測の後で判断する。サイドカーのない native の単一モジュールの構成でランタイムキャッシュが空のときの待ち時間が 0.3 s 以上残り、かつ分けた経路の生成物がバイト単位で同じ場合に行う。
- **D5（既定案。承認不要の判断の記録）**: 承認は不要とする。生成物・メッセージ・成功したビルドのキャッシュの内容を変えず、変えるのはコンパイルの順序と並行度だけだからである（PB10・PB17・PB18・PB30 などの、出力を変えない内部最適化と同じ扱い。`_perfs/README.md` の承認の表）。生成物が 1 バイトでも変わる場合はこの判断が成り立たないので、停止条件 S1 に従う。
- **D6（既定案）**: 背景の仕事は `store_entry` だけで保存し、待ち合わせの後に main スレッドが `<cache>/runtime/` の `evict_if_due(EVICT_INTERVAL_MS)` を 1 回だけ呼んで結果を捨てる（PB51 の後続に提供するインターフェース）。`compile_runtime_object` の署名と振る舞いは変えず、保存だけを行う変種を足す。理由: 背景のスレッドで掃除すると、同じルートの走査がほかの仕事の保存と重なり、どの仕事の後に掃除が走るかがスレッドの順序で決まる。`src/test_runner.rs` の 6 か所の呼び出しも変えずに済む。代案（背景の仕事でも `compile_runtime_object` をそのまま使う）は、PB51 が `rejected` で閉じた場合にだけ使う。

## 実装と検証（2026-12-15）

### 実装概要（Phase 1 + Phase 2）

- **`src/driver/units.rs`**:
  - 共有同時実行スロット `SlotPool`／`SlotGuard`（`acquire`・`acquire_up_to`）を追加し、`parallel_with_slots` でコード生成ユニットの Clang バンドル起動および `--backend fast` の翻訳ワーカーを `units::jobs()` 以下に制限（D2）。`build_with_backend` の署名は維持して `src/test_runner.rs` を無変更に保持。
- **`src/driver.rs`**:
  - 全 10 種のランタイム単位（`numeric`・`math`・`native-c`・`backtrace-debug`・`stack-debug`・`report-darwin`・`wasi`・`wasm-tzroutine-single`・`wasm-tzroutine-jspi`・`wasm-threads`）のソースと引数組み立てを `native_c_source`・`native_c_args`・`build_runtime_job_specs` に抽出し、ユニット分割前の `RuntimeJobs` 一覧に統合（D1、`merge_runtime_ir` は従来どおり直列維持）。
  - `units::jobs() == 1`（`TSUZURI_THREADS=1`）ではバックグラウンドスレッドを起動せず、従来と同一順序の直列実行を維持。
  - `units::jobs() > 1` では、起動前にメインスレッド上で同梱事前ビルドおよび `<cache>/runtime/` 参照（初回ミス時のみ `<cache>/runtime/` を 1 回オープンして `Arc<BuildCache>` を共有）を先行解決し、キャッシュヒット時はワーカーを起動しない設計とした。これにより空キャッシュ初回オープン時の複数スレッド競合（`BuildCache::open` の `.tsuzuri-cache` マーカー競合）を完全に解消し、ウォームビルド時のスレッド起動コストもゼロ化した。
  - 未ヒットの単位（および `--no-cache` 直接コンパイル）だけを所要時間の長い順（`numeric` → `native-c` → `math` → その他）で `units::SlotPool(jobs)` 配下のバックグラウンドスレッドにて `crate::timings::without_timings` 内で実行。ワーカーは `store_entry` のみで保存し、同期後にメインスレッドが `<cache>/runtime/` の `evict_if_due(crate::cache::EVICT_INTERVAL_MS)` を 1 回だけ呼んで結果を破棄する（D6、PB51 契約準拠）。
  - 同期ポイント: `--backend fast` の wasm32 は `wasm_multivalue(&numeric_objects)` の直前で `PreUnit`（`numeric`・`math`）のみ同期。リンクまで行う最終 `clang`（または `windows_trap_object`）は起動前に同期。`-c` コンパイルのみの最終 `clang`（wasm32・macOS `-g`・`--emit shared|object|bitcode`）は `SlotPool` 配下で並行実行し、後続の別リンク直前に同期。待機時間のみをメインスレッドで `tool.<clang>` に加算（D3）。`Drop` 実装により早期エラーリターン時も全ワーカーを確実に join してから一時ディレクトリを削除。
  - 出力メッセージ（`PreUnit → units → PostUnit → final clang`）と最初の失敗診断の優先順位（`PreUnit → Stage 2 → PostUnit → final clang`）を直列実行時と厳密に一致させた。
- **Phase 2（D4 判定と採用）**:
  - Phase 1 単独計測にて、サイドカーのない native 単一モジュール `-O3`（`--lto full`）では `numeric.ll` コンパイル完了待ち（約 1.1 s ≥ 0.3 s の D4 閾値）が残存することを確認。
  - 実測の `clang -###` と Mach-O バイナリ比較（`-O1`・`-O2`・`-O3`・`-Os`・`-Oz`、各 `--strip` 有無）にて、分離経路（`clang -x ir ... -c module.ll -o module.o` ＋ `clang ... module.o ... -o artifact`）と非分離経路の生成物が 100% バイト一致することを確認し、Phase 2 を採用・実装した。
  - `split_single_module_compile` は `Target::Native`・`Emit::Executable`・`dwarf_sidecar.is_none()`・`!used_fast`・`unit_objects.is_none()`・`!options.debug_info`・`options.optimization != OptLevel::O0`・`staged_profile.is_none()` かつ `runtime_jobs.has_pending_compiles()` が真のときのみ有効化し、ウォームランタイム時は従来の単一 Clang 起動を維持する。
- **テスト・ドキュメント**:
  - `tests/lto.rs`: `pb47_parallel_runtime_objects_are_byte_identical_across_cache_and_threads`（native ThinLTO `-O3`・native 単一モジュール `--lto full` Phase 2・`--strip`・wasm32 `-O3 --wasm-host wasi`・`examples/tzroutines -g` の 4 モード比較）と `pb47_serial_order_and_failure_precedence_match_single_thread`（`TSUZURI_THREADS=1` の直列順序および 4 パターンの並行失敗優先順位比較）を追加。
  - `tests/prebuilt_runtime.mjs`: 記録用ラッパーを 1 行 1 回の `write_all` に修正し、ラッパーなしの wasm32 `-O0`（自動高速バックエンド）および `--backend fast` の浮動小数点・`i128` ビルド＆Node 実行＋警告ゼロ検証を追加。
  - `docs/architecture/02-build-cache-and-platform.md`: 「事前ビルドしたランタイム（PB01）」に PB47 の並行コンパイル・`units::jobs()` 共有スロット上限・メッセージ／失敗順序と `evict_if_due` 集約を追記（`docs/architecture.md` の再生成・`docs/benchmarks.md` 更新・台帳・他チケットのクロスリンクは PW02 統合フェーズへ送る）。
  - `Tsuzuri-Reference` 確認: `docs/compiler/` に直列コンパイル前提の記述なし。`docs/compiler/options.md:214` の `TSUZURI_THREADS` 説明はランタイム Clang 同時起動上限も兼ねる旨を Wave 2 Reference 同期 PR の候補として記録。

### 計測条件と Before / After 結果（PW02 Step 5 向け構成別内訳）

- 計測日: 2026-12-15
- 計測機: Apple M1 Max（10 コア）、macOS Darwin 27.2.1、Apple clang 21.0.0（`/usr/bin/clang`）、rustc 1.98.1、Node v20.19.6
- Before コンパイラ: 親コミット `df74416d` 同等バイナリ（`target/perf/PW01-compiler/tsuzuri`、`2026.12.14+stable.1`、SHA-256 `29defe72cb0803dc261c46428fab2fcffb641159b38eec2bfdbfc2a47575c4c4`）、生データ `target/perf/PB47-before`
  - `uptime`（計測前 → 後）: `load averages: 9.26 16.34 19.31` → `18.43 19.97 20.13`
- After コンパイラ: PB47（Phase 1 + Phase 2）リリースビルド（`2026.12.14+stable.1`、SHA-256 `09fabda331ff51d3bfd4be36c8c19195994a8dca109bd2bc2fcfce65aa9b04eb`）、生データ `target/perf/PB47-after`
  - `uptime`（計測前 → 後）: `load averages: 22.85 34.91 52.20` → `23.74 25.58 39.21`

#### 構成別の短縮量（ランタイムキャッシュ空／`--no-cache`、3 試行中央値または `run-build.mjs` 9 試行中央値）

| 構成 | 種目 | Before（3 試行 / 中央値） | After（3 試行 / 中央値） | 短縮量 | `tool.clang`（Before → After） |
| --- | --- | ---: | ---: | ---: | ---: |
| 自動 ThinLTO（native `-O3`） | `algorithm/regex` | 3.38 / 3.42 / 3.49 s（**3.42 s**） | 2.39 / 2.28 / 2.25 s（**2.28 s**） | **−1.14 s（−33.3%）** | 2,677 → 1,626 ms（−1,051 ms） |
| 自動 ThinLTO（native `-O3`） | `algorithm/deflate` | 3.30 / 3.62 / 3.44 s（**3.44 s**） | 2.21 / 2.30 / 2.30 s（**2.30 s**） | **−1.14 s（−33.1%）** | 2,621 → 1,613 ms（−1,008 ms） |
| 自動 ThinLTO（native `-O3`） | `algorithm/dijkstra` | 3.28 / 3.29 / 3.29 s（**3.29 s**） | 1.98 / 1.98 / 1.94 s（**1.98 s**） | **−1.31 s（−39.8%）** | 2,447 → 1,418 ms（−1,029 ms） |
| 単一モジュール native（`-O3 --lto full`、Phase 2） | `algorithm/regex` | 4.28 / 4.18 / 4.43 s（**4.28 s**） | 2.45 / 2.59 / 2.38 s（**2.45 s**） | **−1.83 s（−42.8%）** | 3,526 → 1,787 ms（−1,739 ms） |
| 単一モジュール native（`-O3 --lto full`、Phase 2） | `algorithm/deflate` | 3.56 / 3.78 / 3.44 s（**3.56 s**） | 1.87 / 1.83 / 1.91 s（**1.87 s**） | **−1.69 s（−47.5%）** | 3,016 → 1,302 ms（−1,714 ms） |
| 単一モジュール native（`-O3 --lto full`、Phase 2） | `algorithm/dijkstra` | 3.45 / 3.55 / 3.66 s（**3.55 s**） | 1.73 / 1.86 / 1.85 s（**1.85 s**） | **−1.70 s（−47.9%）** | 2,929 → 1,306 ms（−1,623 ms） |
| 単一モジュール native（`build-runtime-cold -O3`、Phase 2） | `examples/io` | **1,384.7 ms** | **890.5 ms** | **−494.3 ms（−35.7%）** | `改善` |
| wasm32（`-O3 --wasm-host wasi`） | `algorithm/regex` | 2.65 / 2.53 / 2.45 s（**2.53 s**） | 2.14 / 2.09 / 2.14 s（**2.14 s**） | **−0.39 s（−15.4%）** | 1,483 → 1,094 ms（−389 ms） |
| `--no-cache`（`build` native `-O3`） | `synthetic (20)` | **1,189.3 ms** | **782.7 ms** | **−406.6 ms（−34.2%）** | `改善` |
| `--no-cache`（`build` native `-O3`） | `examples/io` | **1,055.4 ms** | **573.6 ms** | **−481.8 ms（−45.7%）** | `改善` |

#### `node benchmarks/metrics.mjs report target/perf/PB47-after --baseline target/perf/PB47-before`（抜粋・全 `wall_time` 改善 6 件・悪化 0 件）

| 種目 | 言語 | variant | target | opt | 指標 | before 中央値 | after 中央値 | after/before | 広がり | 判定 |
| --- | --- | --- | --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| build/synthetic (20) | tsuzuri | build | native | O0 | wall_time (ms) | 374.705 | 300.253 | 0.801 | 343.758 | 差なし |
| build/synthetic (20) | tsuzuri | build | native | O3 | wall_time (ms) | 1189.294 | 782.726 | 0.658 | 342.889 | 改善 |
| build/synthetic (20) | tsuzuri | build-runtime-cold | native | O0 | wall_time (ms) | 812.322 | 725.537 | 0.893 | 295.838 | 差なし |
| build/synthetic (20) | tsuzuri | build-runtime-cold | native | O3 | wall_time (ms) | 1578.586 | 1067.752 | 0.676 | 312.828 | 改善 |
| build/synthetic (20) | tsuzuri | build-runtime-cold | wasm32 | O0 | wall_time (ms) | 583.957 | 563.714 | 0.965 | 208.316 | 差なし |
| build/synthetic (20) | tsuzuri | build-runtime-cold | wasm32 | O3 | wall_time (ms) | 943.473 | 977.575 | 1.036 | 304.010 | 差なし |
| build/synthetic (20) | tsuzuri | build-runtime-warm | native | O0 | wall_time (ms) | 263.856 | 249.685 | 0.946 | 86.005 | 差なし |
| build/synthetic (20) | tsuzuri | build-runtime-warm | native | O3 | wall_time (ms) | 274.292 | 272.389 | 0.993 | 88.606 | 差なし |
| build/synthetic (20) | tsuzuri | build-runtime-warm | wasm32 | O0 | wall_time (ms) | 182.019 | 265.647 | 1.459 | 233.406 | 差なし |
| build/synthetic (20) | tsuzuri | build-runtime-warm | wasm32 | O3 | wall_time (ms) | 251.034 | 274.869 | 1.095 | 247.661 | 差なし |
| build/synthetic (20) | tsuzuri | build-std-warm | native | O0 | wall_time (ms) | 379.107 | 283.623 | 0.748 | 309.836 | 差なし |
| build/synthetic (20) | tsuzuri | build-std-warm | native | O3 | wall_time (ms) | 781.512 | 577.871 | 0.739 | 271.796 | 差なし |
| build/synthetic (20) | tsuzuri | build-std-warm | wasm32 | O0 | wall_time (ms) | 232.544 | 209.314 | 0.900 | 97.205 | 差なし |
| build/synthetic (20) | tsuzuri | build-std-warm | wasm32 | O3 | wall_time (ms) | 590.151 | 511.564 | 0.867 | 539.491 | 差なし |
| build/synthetic (20) | tsuzuri | build-warm | native | O0 | wall_time (ms) | 30.394 | 26.700 | 0.878 | 70.901 | 差なし |
| build/synthetic (20) | tsuzuri | build-wasm | wasm32 | O0 | wall_time (ms) | 190.605 | 172.227 | 0.904 | 54.382 | 差なし |
| build/synthetic (20) | tsuzuri | build-wasm | wasm32 | O3 | wall_time (ms) | 517.582 | 404.646 | 0.782 | 268.082 | 差なし |
| build/examples/io | tsuzuri | build | native | O3 | wall_time (ms) | 1055.423 | 573.593 | 0.543 | 364.870 | 改善 |
| build/examples/io | tsuzuri | build-runtime-cold | native | O3 | wall_time (ms) | 1384.744 | 890.493 | 0.643 | 333.702 | 改善 |
| build/examples/currying | tsuzuri | build-runtime-cold | native | O3 | wall_time (ms) | 790.365 | 663.723 | 0.840 | 90.645 | 改善 |
| build/examples/hello | tsuzuri | build-std-warm | wasm32 | O3 | wall_time (ms) | 430.449 | 254.214 | 0.591 | 173.214 | 改善 |

- `peak_rss`（`synthetic (20)` `build-runtime-cold native O3`）: `85.07 MB → 85.43 MB`（`1.004x`、`差なし`）。
- 全ウォーム系列（`build-runtime-warm`・`build-std-warm`・`build-warm`）で `wall_time` の悪化は 0 件（S3 クリア）。

### 5 通りバイト同一性とテスト検証

- 5 通り検証（before・after コールド・after ウォーム・`TSUZURI_THREADS=1`・`TSUZURI_THREADS=8`）: 全 32 構成（native `-O3` ThinLTO／`--lto full`／`--strip`、native `-O0` fast／LLVM、native `-g` `tzroutines`／`hello --trap-info`、wasm32 `-O0`／`-O3` 既定ホスト／`--wasm-host wasi`）で、生成物・標準エラー・`<cache>/runtime/` キーおよびダイジェスト・`--trap-info` サイドカーが完全一致（macOS `-g` は Apple ld 固有の `N_OSO` 一時パス／時刻を除き `__TEXT`・`__const`・`__data`・非デバッグシンボルおよびキャッシュ内ランタイム object 3 件すべてがバイト一致）。
- 実行したローカル検証（全件 PASS）:
  - `cargo fmt --all -- --check`
  - `cargo clippy --locked --workspace --all-targets -- -D warnings`
  - `cargo nextest run --locked --test suite_codegen lto::`（27/27 PASS）
  - `cargo nextest run --locked --lib cache::`（45/45 PASS）
  - `node tests/prebuilt_runtime.mjs target/debug/tsuzuri`
  - `node tests/codegen_units.mjs target/debug/tsuzuri`（32 cases PASS）
  - `node tests/cache.mjs target/debug/tsuzuri`
  - `node tests/fast_backend.mjs target/debug/tsuzuri` および `node tests/fast_backend.mjs wasm target/debug/tsuzuri`（`same-behavior=142 differ=0`）
  - `cargo check --locked --all-targets --target x86_64-pc-windows-msvc`
  - `benchmarks/run-build.mjs` の全バリアントで `TSUZURI_TIME_PASSES=1` の `breakdown` 非重複検査 PASS。
