# PB31: デバッグ用のテストランナー（`test --index N -g -o PATH`）の `--debug-map`（PB26 の Phase 2）

| 項目 | 内容 |
| --- | --- |
| ID | PB31 |
| 分類 | ビルド速度（macOS の `-g` のテストのデバッグ起動。VS Code 拡張のテストのデバッグと `tsuzuri test --index N -g -o PATH`） |
| 優先度 | P2（2026-12-05 の利用者の判断。G62 を直した後に PB26 の Phase 2 を実装する案 A） |
| 規模 | M |
| 依存 | [G62](../_features/_completed/G62-split-debug-units-separate-entry-call-site.md), [PB26](_completed/PB26-debug-map-for-vscode-test-runner-and-run.md), [PB23](_completed/PB23-macos-debug-map-lazy-dwarf.md), [PB12](_completed/PB12-test-bench-runner-incremental-cache.md) |
| 後続 | – |
| 状態 | todo |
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

## 受け入れ条件

- [ ] 1,000 モジュールの 1 モジュール編集後の `test --index N -g -o PATH --debug-map` で `tool.dsymutil` が実行されない。
- [ ] 分けたランナーで、1 行のテストの行に置いた列の breakpoint が本体に置かれ、そこで止まる（`tests/debugger.mjs`、macOS）。
- [ ] VS Code の統合テスト（Debug のテストプロファイルを含む）が macOS で通る。
- [ ] `--debug-map` を付けないランナーの出力と `.dwarf` は変わらない。

## 対象外

- 既定の `test --index N -g -o PATH` の `.dwarf`（PB23 の D1 と同じく、公開済みの拡張と外部の手順が前提にしている）。
- Linux・Windows（`--debug-map` は Mach-O だけ）。
