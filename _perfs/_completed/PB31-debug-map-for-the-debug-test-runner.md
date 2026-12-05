# PB31: デバッグ用のテストランナー（`test --index N -g -o PATH`）の `--debug-map`（PB26 の Phase 2）

| 項目 | 内容 |
| --- | --- |
| ID | PB31 |
| 分類 | ビルド速度（macOS の `-g` のテストのデバッグ起動。VS Code 拡張のテストのデバッグと `tsuzuri test --index N -g -o PATH`） |
| 優先度 | P2（2026-12-05 の利用者の判断。G62 を直した後に PB26 の Phase 2 を実装する案 A） |
| 規模 | M |
| 依存 | [G62](../../_features/_completed/G62-split-debug-units-separate-entry-call-site.md), [PB26](PB26-debug-map-for-vscode-test-runner-and-run.md), [PB23](PB23-macos-debug-map-lazy-dwarf.md), [PB12](PB12-test-bench-runner-incremental-cache.md) |
| 後続 | – |
| 状態 | done（2026-12-05。`test --index N -g -o PATH --debug-map` はランナーを codegen unit に分け、unit の cache の object からリンクして `PATH.dwarf` を書かない。VS Code 拡張のテストのデバッグも旗を付ける。1,000 モジュールの 1 モジュール編集後のランナーのビルドは 12,068 → 6,830 ms） |
| 起票 | 2026-12-05（G62 の実装時に、PB26 の進め方の Phase 2 と G62 の進め方の 3 を分けた） |
| 承認 | 承認済み（PB26 の D1。`test --index N -g -o PATH` に `--debug-map` を受け付け、D-55 の登録は PB23 の行に足す。2026-12-05 に利用者が案 A を承認） |
| 改善する劣位 | VS Code 拡張のテストのデバッグと `test --index N -g -o PATH` は、毎回、codegen unit に分けないランナーをビルドし、`dsymutil --flat` で `PATH.dwarf` を書く。PB26 の試作（ランナーを unit に分け、unit の cache の object からリンクする）では、1,000 モジュールの 1 モジュール編集後のランナーのビルドが 13,069 → 7,123 ms（0.55 倍）だった。利得の大半は unit への分割と unit の cache の再利用による |
| 主な影響ファイル | `src/test_runner.rs`（`build_debug_runner`）, `src/main.rs`, `vsc/src/core.ts`, `vsc/src/testing.ts`, `vsc/src/test/`, `tests/debugger.mjs`, `tests/test_runner.rs`, `docs/language.md`, `docs/architecture.md`, `docs/benchmarks.md`, `_features/GUIDE.md`（D-55） |
| 計測対象 | PB26 の ②（`benchmarks/build/generate.mjs` の合成 200・1,000 モジュール、`test --index N -g -o` の 1 モジュール編集後、`TSUZURI_TIME_PASSES=1` の `tool.dsymutil` と全体） |

## 現状（G62 の実装時に確認。`main` の `4e06c7e9`）

- `build_debug_runner` は codegen unit を使わない（PB12 の unit の分割は、デバッグ用でないランナーが `TSUZURI_CODEGEN_UNITS` を指定されたときだけ）。`--debug-map` は `build` だけが受け付け、`test` には `E2000`（`option_invalid_for_command`）を返す。
- PB26 は、ランナーを unit に分けると 1 行のテストの列の breakpoint が `tsuzuri_test_run` に置かれることから Phase 2 を見送った（PB26 の D1）。G62 で、ランナーの入口 `@tsuzuri_test_run` は、テストがすべて 1 つのモジュールにあるとき、そのモジュールの unit に入るようになった（単体テストで確かめた。LLDB での確認はこのチケットで行う）。
- VS Code 拡張は、Debug Project だけに `--debug-map` を付け（PB26 の Phase 1。`debugMapSupport`）、テストのデバッグ（`testDebugArguments`・`testRunnerFiles`）は `.dwarf` を前提にしている。

## 仕様

- `tsuzuri test --index N -g -o PATH --debug-map` を受け付ける（macOS の Mach-O だけ。ほかは `build` の `--debug-map` と同じ `E2000`）。ランナーを codegen unit に分け、unit の cache の object からリンクし、`PATH.dwarf` を書かない。全 unit の object を cache に保持できないビルドは、`build` と同じく `.dwarf` を書く。
- VS Code 拡張のテストのデバッグは、コンパイラーが `--debug-map` を持つとき（`debugMapSupport`）に付け、`.dwarf` があるときだけ `target symbols add` を足す（Debug Project と同じ）。
- プログラムの意味、テストの結果、`--json` の起動の記述（`type`・`index`・`name`・`arguments`・`program`）は変えない。

## 進め方

1. 変更前を計測する（PB26 の ② と同じ条件）。
2. `build_debug_runner` を unit に分けてリンクする経路を足し、`test` の引数に `--debug-map` を通す。`tests/test_runner.rs` に引数と誤りの検査を足す。
3. `tests/debugger.mjs` の Phase 2 の節を、macOS の `--debug-map` の回でも走らせ、1 行のテスト（`test "same" = assert true`）の行に列を指定した breakpoint が本体に置かれることを足す。
4. VS Code 拡張のテストのデバッグを変え、統合テストの Debug のテストプロファイルが通ることを確かめる。
5. 変更後を計測し、`docs/benchmarks.md` とこのチケットに記録する。

## 実装と検証（2026-12-05）

- PB26 の試作（Phase 2 を見送ったときに b825ac04 で外したもの）を戻し、その後の変更に合わせた。
  - `src/test_runner.rs` の `build_debug_runner` に引数 `debug_map` を足した。macOS（Mach-O）の `-O0` で `--backend llvm`、リンク入力と `Domain.run`（`TRAP_RUNTIME_DECLARATION`）のないランナーを `units::build_with_backend`（`-g`）で分け、`units::Built::cached` の object の `.o` のハードリンク（`debug_map::linkable`。PB26 の D5 で `build --debug-map` が使うもの）が作れればその応答ファイルでリンクする。そのときは `dsymutil` を実行せず、以前の `PATH.dwarf` を `debug_map::publish_without_sidecar` で退避する。作れなければ一時ディレクトリの object でリンクし、`dsymutil` で `.dwarf` を書く。
  - `src/main.rs`: `--debug-map` を `test` でも受け付ける（`--debug-map is only valid with build or test`）。`-g` と `-o` と単一の `--index` の検査は、今までの `test -g -o` と同じ。HELP の `--debug-map` の 1 行目に `test` を書いた（拡張の判定に使う）。
  - VS Code 拡張: `debugMapSupport` が `{ build, test }` を返し、`test` は `--debug-map` の行の 1 行目に `test` の語があるかで決める（D1）。テストのデバッグ（`testing.ts`）は `test` が真のとき `testDebugArguments` に旗を足し、`<runner>.dwarf` があるときだけ `target symbols add` を足す。
- 検査:
  - `tests/codegen_units.mjs` の C22（macOS）: ランナーが `TSUZURI_CODEGEN_UNITS=single` でも unit から作られ、debug map が名指す object が unit の cache の `artifact.o` で、`.dwarf` がなく、ランナーが通る。続く旗なしのビルドは `.dwarf` を書き、次の `--debug-map` のビルドは unit をすべて cache から取って以前の `.dwarf` を消す。`-O1` は `.dwarf` を書く。macOS 以外は `E2000`。
  - `tests/debugger.mjs`: Phase 2 の節を `--debug-map` の回でも走らせる（`.dwarf` がないこと、`-O2` のランナーは `.dwarf` を書くこと）。1 行のテスト（`test "same" = assert true`）の 5 行 15 列の breakpoint が `Main.test@5:6 + N at Main.tz:5:15` に置かれ、`run` が本体で止まる。G62 の `place_entries` を外したコンパイラーでは `tsuzuri_test_run + 12 at Main.tz:5:6` に置かれ、この検査が失敗することを手元で確かめた（G62 の受け入れ条件のうち、LLDB でのテストの確認）。
  - `src/main.rs` の CLI の単体テスト、vsc の単体テスト（`debugMapSupport` の `{ build, test }`、`testDebugArguments` の旗）。
- 計測（[docs/benchmarks.md](../../docs/benchmarks.md) の「デバッグ用のテストランナーの `--debug-map`」）: 1 モジュール編集後のランナーのビルドは、200 モジュールで 2,253 → 1,157 ms（0.51 倍）、1,000 モジュールで 12,068 → 6,830 ms（0.57 倍）。`tool.dsymutil` は 100・320 ms から 0。共有機（load average 29〜17）。

## 決定事項

- **D1（拡張の判定。実装で決定）**: 拡張がテストのランナーへの対応を知る方法は、PB26 の D3 と同じく `tsuzuri --help` の `--debug-map` の行で、その 1 行目に `test` の語があるかで決めた。PB23・PB26 のコンパイラーの行は `(build only)` で、`test` を含まない。
- **D2（範囲。実装で決定）**: 分けるのは `-O0` で `--backend llvm` のランナーだけにした（`build --debug-map` と同じ）。`-O1` 以上は分けずに `.dwarf` を書く。リンク入力と `Domain.run` のあるランナーは、`build` と同じ理由（入力の object の DWARF を cache が保持しない、失敗領域のランタイム）で分けない。

## 受け入れ条件

- [x] 1,000 モジュールの 1 モジュール編集後の `test --index N -g -o PATH --debug-map` で `tool.dsymutil` が実行されない（計測）。
- [x] 分けたランナーで、1 行のテストの行に置いた列の breakpoint が本体に置かれ、そこで止まる（`tests/debugger.mjs`、macOS）。
- [x] VS Code の統合テスト（Debug のテストプロファイルを含む）が macOS で通る（PR #215 の `vscode.yml` の 5 環境で通過。macOS は `package (macos-15, darwin-arm64)`）。
- [x] `--debug-map` を付けないランナーの出力と `.dwarf` は変わらない（`--debug-map` のないランナーの経路は変えていない。`tests/debugger.mjs` の `.dwarf` の回と C22 の旗なしのビルド）。

## 対象外

- 既定の `test --index N -g -o PATH` の `.dwarf`（PB23 の D1 と同じく、公開済みの拡張と外部の手順が前提にしている）。
- Linux・Windows（`--debug-map` は Mach-O だけ）。
