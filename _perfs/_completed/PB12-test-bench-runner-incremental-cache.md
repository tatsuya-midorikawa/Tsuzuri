# PB12: test・bench ランナーの runtime cache・whole-build cache・codegen unit cache 統合

| 項目 | 内容 |
| --- | --- |
| ID | PB12 |
| 分類 | ビルド速度（`tsuzuri test`・`tsuzuri bench`・`watch test` の反復速度） |
| 優先度 | P2 |
| 規模 | M（Phase 1 はランナー用 C ランタイム・数値ランタイムの `<cache>/runtime/` 共用、Phase 2 はランナーの codegen unit cache・whole-build cache 接続） |
| 依存 | [PB01](PB01-prebuilt-runtime.md), [PB05](PB05-fast-debug-backend.md), [PB07](PB07-incremental-codegen.md), [PB09](PB09-fast-backend-unit-cache.md) |
| 後続 | – |
| 関連 | [G18](../../_features/_completed/G18-bench-coverage.md), [PB06](PB06-build-server.md) |
| 状態 | done（Phase 1–2） |
| 起票 | 2026-11-30（デバッグ再ビルド・リリースビルド律速の改善検討に基づく起票） |
| 承認 | 不要（テスト・ベンチマーク実行バイナリの内部ビルド経路に既存のキャッシュ機構を適用するのみで、CLI オプション・テスト結果・カバレッジ・オーバーフロー検査・デバッグランナー出力の意味を変えない） |
| 改善する劣位 | `src/test_runner.rs` は `driver::build_complete` とは独立した独自ビルド経路を持っており、① `tsuzuri test` / `bench` のたびに `test-runner.c`・`os.c`・`net.c`・`io.c`・`tzroutine.c` などの C ソースをキャッシュなしで毎回 Clang コンパイルし、② 数値・数学ランタイム（`numeric.ll`・`math.ll`）も事前ビルド object（PB01）を使わず毎回 IR に全文埋め込みし（`--backend fast` 時も毎回 Cranelift が翻訳する）、③ PB07 / PB09 の codegen unit キャッシュも whole-build キャッシュも一切効かない |
| 手本にする既存実装 | 事前ビルド／キャッシュ済みランタイム object: `src/runtime_cache.rs` と `src/driver.rs` の `compile_runtime_object`（PB01・PB03 WP2）。unit 分割とオブジェクトキャッシュ: `src/driver/units.rs`（PB07・PB09）。whole-build キャッシュ: `src/cache.rs` の `BuildCache`（G11）。ランナー実装: `src/test_runner.rs` の `build_runner`・`compile_native_runner`・`build_debug_runner` |
| 主な影響ファイル | `src/test_runner.rs`, `src/driver.rs`, `src/driver/units.rs`, `src/runtime_cache.rs`, `src/llvm.rs`, `tests/test_runner.rs`, `tests/fast_backend.mjs`, `tests/codegen_units.mjs`, `docs/architecture.md`, `docs/benchmarks.md`, `_perfs/README.md` |
| 計測対象 | `examples/`・`tests/fixtures/`・合成 200 モジュール（各モジュールに `test` を持つ入力）での `tsuzuri test`（既定 `-O0`、`--backend fast`、WASM）および `tsuzuri bench`（既定 `-O3`）の初回・変更なし再実行・1 モジュール編集後のランナービルド時間、Clang 起動回数 |

## 実装者向け早見

- 範囲: `src/test_runner.rs`（`tsuzuri test`・`tsuzuri test -g -o`・`tsuzuri bench`）のランナー生成に、通常の `build` が既に持っている 3 つの高速化（① PB01 の数値／C ランタイム object キャッシュ、② G11 のランナーバイナリ キャッシュ、③ PB07 / PB09 の `-O0` codegen unit キャッシュ）を接続する。
- 現状の無駄（`src/test_runner.rs` で確認済み）:
  1. `compile_native_runner`（`src/test_runner.rs:1116-1205`）と `build_debug_runner`（`:545-595`）と WASM の `TZR_SINGLE`（`:980-1000`）は、`main.c`（`test-runner.c` / `bench-runner.c`）および `os.c`・`net.c`・`io.c`・`gpu.c`・`trap.c`・`tzroutine.c`・`mainthread.c` を一時ディレクトリに書き出して **毎回 Clang で C からコンパイル** している。`--backend fast` を付けても、これらの C ファイルのために毎回 `clang -x c` がフルに走る。
  2. `llvm::TestRunnerOptions` は `PB01` の `runtime_objects` 分離を使わないため、整数のテストだけでも `numeric.ll` / `math.ll` の埋め込み対象がランナー IR に混ざりうる。
  3. 200 モジュールのプロジェクトで 1 つのテストを書き換えて `watch test` を回すと、毎回全モジュールの IR が 1 つの `tests.ll` として Clang（または `translate_fast`）にかけられる。
- 最初に読む: ① `src/test_runner.rs:780-1215`（`build_runner` と `compile_native_runner`） ② `src/driver.rs` の `compile_runtime_object` ③ `src/driver/units.rs` の `eligible`。
- 触ってはいけない: **テストの実行そのものはキャッシュしない**（キャッシュするのはランナーの実行ファイル `.exe` / `.wasm` のビルドだけ。乱数シード・環境・ファイル I/O を伴う `execute_test` は毎回必ず実行する）。

## 目的

テスト駆動開発（`tsuzuri test`・`tsuzuri watch test`・VS Code 拡張のテスト実行）およびベンチマーク反復（`tsuzuri bench`）において、ランナーバイナリのコンパイル待ち時間を大幅に短縮する。特に変更なしでの再実行（フィルタ変更や再試行）では Clang 起動をゼロにし、1 テスト／1 モジュール編集後の `-O0` 再実行では変更 unit のコンパイルとリンクだけにする。

## 着手条件と停止条件

### 着手条件

- `PB01`・`PB05`・`PB07` が `done` であること（`PB09` が先に入っていれば `Fast` の unit キャッシュも同時に接続する）。
- 手順 1 のベースライン計測を `target/perf/PB12-before/` に保存していること。

### 停止条件

- **S1**: ランナーバイナリをキャッシュした結果、同じソースに対する 2 回目の `tsuzuri test` でテスト関数自体が実行されなくなる、または `--seed`・`--coverage`・`--allow-overflow`（A23）・契約トラップ報告（A21）の挙動や標準エラー出力が変わる。
- **S2**: `TSUZURI_CACHE_DIR=`（空、キャッシュ無効）を指定したときの挙動が現行と変わる。
- **S3**: `tsuzuri test --doc`（doctest は例ごとに独立した小さな解析を行う）に無理に unit 分割を適用してかえって遅くなる（`--doc` は Phase 1 の C / 数値 runtime object キャッシュの恩恵だけを受けさせ、unit 分割は `AUTO_MIN_BYTES` または明示 `split` に従わせる）。

## 現状と計測

- `src/test_runner.rs:1145-1200` のとおり、ネイティブの `tsuzuri test` は `main.c` に加えて使用ランタイムごとの `.c` を 1 回の `clang` 呼び出しにすべて渡して毎回 C コンパイル＋リンクを行っている（`tzroutine.c` や `os.c` を含むテストでは、テスト本体が 3 行でも数千行の C ヘッダー・ソースを毎回コンパイルする）。
- `build_debug_runner`（`tsuzuri test --index N -g -o PATH`、`src/test_runner.rs:568-595`）ではさらに C ファイルごとに別々の `Command::new(clang)` を直列ループで起動している。
- `PB07` は「`test` と `bench` の runner（別の経路です）は、どの値でも 1 つのモジュールです」（`docs/architecture.md`）として対象外に残した。

## 変えてはいけない意味

- テストの選択（`--filter`・`--index`）、並列テスト実行、タイムアウト、スタック枯渇診断、オーバーフロー検出と side table（`overflow.json`）、カバレッジ領域カウント（`--coverage` の `TSUZURI_COVERAGE_FILE`）、契約違反の位置報告、`--seed` による性質テスト再現性。
- WASM テストランナーの import 規則（`Gen` 使用時のみ `tsuzuri_debug.write` を許可し、それ以外は import なし）。

## 仕様

### 前提とする他チケットのインターフェース

- `PB01` / `PB03`: `driver::compile_runtime_object` と `<cache>/runtime/` のキー規則。
- `G11`: `cache::BuildCache` と `TSUZURI_CACHE_DIR`。
- `PB07` / `PB09`: `llvm::split::split` と `driver::units`（`<cache>/units/`）。

### 後続に提供するインターフェース

- なし（CLI の `test`・`bench`・`watch test` がそのまま速くなる）。

### Phase 分割

| Phase | 内容 |
| --- | --- |
| Phase 1 | `test-runner.c`（通常版と `-DTSUZURI_COVERAGE` 版）・`bench-runner.c`・`os.c`・`net.c`・`io.c`・`trap.c`・`tzroutine.c`（通常・`OBJC_POOLS`・WASM `TZR_SINGLE`）・`mainthread.c`（および条件を満たす構成での `numeric` / `math` object）を `<cache>/runtime/` にキャッシュし、2 回目以降の C 再コンパイルを 0 回にする |
| Phase 2 | ① ランナーバイナリ（と WASM の `overflow.json` 等の副表）を `<cache>/`（whole-build cache）に保存し、ソース・選択テスト集合・オプションが不変ならコンパイルとリンク自体をスキップして即実行する。② ミス時の `-O0` ランナー（カバレッジ・`Domain.run` なし）を `TSUZURI_CODEGEN_UNITS`（および `PB09` 導入済みの場合は `--backend fast`）の unit キャッシュ経路に接続する |

## 設計

1. **Phase 1: ランナー C ランタイムの `<cache>/runtime/` 統合**:
   - `driver::compile_runtime_object` を `pub(crate)` で共有し、単位名（`"test-entry"`・`"test-entry-cov"`・`"bench-entry"`・`"wasm-tzroutine-single"` 等）とマクロ定義（`-DTZ_OS_VERSION` 等）をフラグに含めてキャッシュする。
   - `gpu.c` のように生成コードのシンボル集合からソース文字列が動的に作られるものも、`compile_runtime_object` はソース文字列自体をハッシュに含めるため安全にキャッシュできる。
2. **Phase 2a: ランナーの whole-build cache**:
   - キーには `build_key` と同じコンパイラ・ツール・リンク入力・環境変数に加え、`"action"="test-runner"` / `"bench-runner"`、生成されたランナー IR `text`、`selected` インデックス列（IR 内のディスパッチ表に反映されるが明示的にも含める）、`coverage` 有無、`overflow` side table 内容を含める。
   - キャッシュヒット時はステージングまたは一時ディレクトリへ実行ファイル（および `overflow.json`）を復元し、そのまま既存のワーカープール `execute_test`（または `bench` 実行）へ進む。
3. **Phase 2b: ランナー IR の codegen unit 分割**:
   - `emit_test_runner_with` が出す `@tsuzuri_test_run`（ディスパッチ関数）と `@tz.test.<N>` 関数を `llvm_split.rs` が認識できるようにする（`@tz.test.` は所属モジュールの unit `m.<module>` に入れ、`@tsuzuri_test_run` は専用 unit `m.$runner` に入れる）。
   - これにより 1 つのモジュールのテストや実装を書き換えたとき、変わるのは `m.<module>`（テスト数が変わらなければ `m.$runner` すら不変）の 1〜2 unit だけになる。

## 実装手順

1. **変更**: なし（ベースライン計測）。**内容**: `examples/`、`tests/fixtures/tzroutine`（C ランタイム多用）、および 200 モジュール（各モジュールに `test` 1 件）のテストプロジェクトで、初回・2 回目・1 モジュール編集後の `tsuzuri test` の時間と Clang 起動回数を `target/perf/PB12-before/` に記録する。**確認**: Clang ラッパーで現在の C コンパイル回数が記録される。
2. **変更**: `src/driver.rs`・`src/test_runner.rs`（Phase 1）。**内容**: `compile_native_runner`・`build_debug_runner`・WASM `TZR_SINGLE` の C ソースコンパイルを `compile_runtime_object` 経由に統一する。**確認**: 2 回目の `tsuzuri test`（本体編集後を含む）で `.c` に対する Clang 起動が 0 回になること、T1（`tests/test_runner.rs` を含む）と `tests/tzroutine.mjs` が通ること。
3. **変更**: `src/test_runner.rs`・`src/cache.rs`（Phase 2a）。**内容**: ランナーバイナリの whole-build cache を実装する（`build_debug_runner` の `-g -o` は出力パス依存 DWARF に注意するか対象外にする）。**確認**: ソース無変更で `tsuzuri test` を 2 回走らせたとき、2 回目は Clang / `wasm-ld` 起動が 0 回で、かつ全テスト（失敗テスト・乱数プロパティテスト・カバレッジ出力を含む）が毎回実際に実行されること。
4. **変更**: `src/llvm_split.rs`・`src/test_runner.rs`（Phase 2b）。**内容**: `-O0` ランナー IR（カバレッジ・trap return なし）を `units` 経路に接続する。**確認**: 200 モジュール中 1 モジュールのテストを編集したとき、再コンパイルされる unit が 2 個以下であること、`tests/codegen_units.mjs` にランナー分割ケースを追加して緑。
5. **変更**: `docs/architecture.md`・`docs/benchmarks.md`・`_perfs/README.md`。**内容**: 計測結果を記録し、PB07 の「`test` と `bench` の runner は別の経路」の記述を更新する。**確認**: T2 の全チェック通過。

## テスト計画

- **キャッシュヒット時でもテスト自体が走る検証**: 環境変数や一時ファイルを読む `IO` テスト、および失敗するテストに対し、2 回目の `tsuzuri test` でも新しい外部状態を読んで成功／失敗が変化すること（ビルド結果だけをキャッシュし、テスト結果をキャッシュしていないことの証明）。
- **カバレッジ・オーバーフロー整合性**: `tsuzuri test --coverage` と A23 オーバーフロー報告テストをキャッシュ cold / warm / 本体編集後で実行し、出力が完全一致すること。
- **Clang 起動回数テスト**: ラッパースクリプトで、1 モジュール編集時に C ランタイムの再コンパイルが 0 回、IR unit の再コンパイルが編集モジュール分のみであることを確認する。

## ドキュメント

- `docs/architecture.md`: 「コード生成単位の object cache（PB07）」およびテストランナーの説明を更新する。
- `docs/benchmarks.md`: 200 モジュールおよび C ランタイム使用プロジェクトでの `tsuzuri test` 反復時間を記録する。

## 受け入れ条件

- C ランタイム（`tzroutine.c`・`os.c` 等）を使うプロジェクトで、1 行編集後の `tsuzuri test` において `.c` の Clang コンパイルが **0 回** になること。
- ソース・オプション無変更の再実行で、Clang / `wasm-ld` の起動が **0 回** になり、かつ全選択テストが実行されること。
- `TSUZURI_CODEGEN_UNITS=split`（または `PB09` の `fast` unit キャッシュ）で、200 モジュール中 1 モジュールのテスト本体編集時に再コンパイルされる unit 数が **2 個以下** になること。
- T1・T2 がすべて通ること。

## 落とし穴

- **`--coverage` のプロファイル領域カウンタ**: カバレッジ計装（`__llvm_prf_*` セクション）はリンカーの特殊セクション結合に依存するため、`coverage.is_some()` のときは無理に unit 分割せず単一モジュール＋Phase 1（C runtime cache）＋Phase 2a（whole-build cache）に留めるのが安全である。
- **`--link` で渡された外部オブジェクト／ライブラリの変更検知**: `build_complete` と同じく、`LinkInputs` のファイル内容ダイジェストを whole-build cache のキーに必ず含めること（ホスト側の `.o` や `.a` を書き換えたときに古いランナーを再利用しない）。

## 対象外

- テスト実行結果そのもののキャッシュ（未変更モジュールのテスト実行スキップは、ファイル・時刻・ネットワーク等の副作用があり意味を変えるため行わない）。
- `tsuzuri test` への `--no-cache` CLI フラグの新設（G17 D5 で固定された既存の CLI 引数規則を維持し、キャッシュ無効化は既存の `TSUZURI_CACHE_DIR=` で行う）。

## 決定事項

- **D1（既定案）**: キャッシュ対象はランナーのビルド成果物（実行ファイル・`.wasm`・`overflow.json`）とランタイム `.o` のみとし、テストプロセス／Node ランナーの実行自体は毎回必ず行う。
- **D2（既定案）**: `--coverage`・`Domain.run`・`-g -o`（デバッグランナー出力）は unit 分割の対象外とし、Phase 1 のランタイム object キャッシュのみ適用する。

## 完了記録

- **実装内容（Phase 1–2）**:
  - Phase 1: `src/test_runner.rs` において、`test-runner.c`・`bench-runner.c` および `os.c`・`net.c`・`io.c`・`gpu.c`・`trap.c`・`tzroutine.c`・`mainthread.c`（WASM 単一ランナー C を含む）を `driver::cached_c_runtime_object` 経由で `<cache>/runtime/` にキャッシュし、再実行時の C ソース再コンパイルを 0 回にした。
  - Phase 2: `cache::runner_build_key` によるランナー実行ファイル／WASM モジュール（および `overflow.json` サイドカー）の `BuildCache` 全体キャッシュを接続し、さらに `-O0` ランナービルドを `driver::units`（LLVM および `--backend fast` の unit キャッシュ）へ接続した（`src/llvm_split.rs` で `.$test.<番号>` を定義元モジュール `m.<module>` へ分類）。キャッシュ対象はビルド成果物のみで、テスト実行プロセス自体は毎回必ず起動する。
- **実測結果（Release バイナリ、9 サンプル中央値、40 モジュールテストプロジェクト）**:
  - 無変更再実行（`tsuzuri test` warm）: **616.3 → 338.1 ms**（0.549 倍、−45.1%、Clang／リンカー起動 0 回）。
  - 1 モジュール編集後の再実行（`TSUZURI_CODEGEN_UNITS=split`）: **767.6 → 683.6 ms**（0.891 倍、−10.9%、C ランタイム再コンパイル 0 回）。
- **検証**: `test_runner::runner_caches_runtime_whole_binary_and_split_units_while_rerunning_tests` を含む全 `test_runner` 単体・統合テストが通過。

