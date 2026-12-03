# PB26: `--debug-map`（PB23）の適用範囲の拡張（VS Code のデバッグ起動、`test --index N -g -o`、`run -g` の `dsymutil` の遅延）

| 項目 | 内容 |
| --- | --- |
| ID | PB26 |
| 分類 | ビルド速度（macOS の `-g` の編集〜デバッグ周回のうち、PB23 が対象にしなかった 3 つの経路） |
| 優先度 | P3 |
| 規模 | M（Phase 1 は VS Code 拡張、Phase 2 はテストランナー、Phase 3 は `run -g`。互いに独立） |
| 依存 | [PB23](_completed/PB23-macos-debug-map-lazy-dwarf.md), [G16](../_features/_completed/G16-debugger-experience.md), [PB12](_completed/PB12-test-bench-runner-incremental-cache.md) |
| 後続 | – |
| 関連 | [PB07](_completed/PB07-incremental-codegen.md) |
| 状態 | todo |
| 起票 | 2026-12-03（PB23 の実装中に範囲を確認した。PB23 は `build` の `--debug-map` だけを実装し、既定の `.dwarf` の出力を変えていない） |
| 承認 | Phase 1 は不要（拡張が自分で起動するビルドに PB23 の opt-in を使うだけで、利用者が見る成果物は `.tsuzuri/debug/` の中にある）。Phase 2 の D1（`test --index N -g -o` に `--debug-map` を受け付ける。D-55 の登録は PB23 の行に足す）と Phase 3 の D2（`run -g` がトラップしなかった実行で `dsymutil` を実行しない。出力は変わらない）は要承認 |
| 改善する劣位 | PB23 の後も、macOS の次の経路は毎回 `dsymutil --flat` を実行する。① VS Code 拡張のデバッグ起動（`vsc/src/core.ts` の `lldbLaunch` が `target symbols add <program>.dwarf` を無条件に足すので、`--debug-map` のビルドを起動できない）。② `tsuzuri test --index N -g -o PATH`（`src/test_runner.rs` の `build_debug_runner`。`tests.dwarf` を書く）。③ `tsuzuri run -g`（一時ディレクトリに作った実行ファイルの `.dwarf` は、トラップの呼び出し履歴を `llvm-symbolizer` で解決するときにだけ読む。トラップしない実行では捨てる） |
| 主な影響ファイル | `vsc/src/core.ts`, `vsc/src/workflow.ts`, `vsc/src/test/`, `src/test_runner.rs`, `src/driver.rs`, `src/main.rs`, `tests/debugger.mjs`, `tests/test_runner.rs`, `docs/language.md`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | macOS の合成 200・1,000 モジュール（`benchmarks/build/generate.mjs`）と `examples/` で、① 拡張が起動する `build -g -O0` の 1 モジュール編集後の時間、② `test --index N -g -o` の時間、③ `run -g -O0` の時間。それぞれ `TSUZURI_TIME_PASSES=1` の `tool.dsymutil` と全体 |

## 現状（PB23 の実装時に確認。`main` の `8b1be958` と PB23 のブランチ）

- PB23 の計測（Apple M1 Max、共有機で 1 分の load average は 34〜54。`target/perf/PB23-before/release.json` の再現手順は PB23 のチケット）: `TSUZURI_CODEGEN_UNITS=split` の `build -O0 -g --no-kg` の 1 モジュール編集後の再ビルドで、`tool.dsymutil` は 200 モジュールで 505 ms（全体 2,336 ms の 21.6%）、1,000 モジュールで 1,507 ms（全体 10,203 ms の 14.8%）。分割しないビルドでは 100 ms（3.4%）と 389 ms（2.4%）で、Clang のコンパイルが支配する。
- `vsc/src/core.ts` の `lldbLaunch` は macOS で `target symbols add "<program>.dwarf"` を `preRunCommands` に必ず足し、`testRunnerFiles` は `<runner>.dwarf` を成果物として数える。拡張のビルドの引数は拡張が決めるので、PB23 の `--debug-map` は拡張のビルドに届かない（利用者の環境変数では切り替わらない。PB23 が旗にした理由）。
- `tsuzuri run -g` は `build_complete` を `action = "run"` で呼び、`.dwarf` を一時ディレクトリに作る（`src/driver.rs` の `dwarf_sidecar`）。読むのはトラップの後の `symbolize` だけ。
- `llvm-symbolizer` が Mach-O の debug map（`N_OSO`）から object の DWARF を読むかは確かめていない。

## 仕様

| Phase | 内容 |
| --- | --- |
| Phase 1 | VS Code 拡張のデバッグ起動（`debug` のビルドと CodeLLDB の起動）が、macOS で `--debug-map` を付けてビルドし、`<program>.dwarf` があるときだけ `target symbols add` を足す。`--debug-map` を知らない古いコンパイラ（`tsuzuri --help` に旗がない）では今のまま |
| Phase 2 | `tsuzuri test --index N -g -o PATH --debug-map` を受け付け、ランナーの unit の object（PB12 の `<cache>/units/`）から直接リンクして `tests.dwarf` を省く。拡張のテストのデバッグ（`testDebugArguments`・`testRunnerFiles`）が使う |
| Phase 3 | `run -g` が、トラップしなかった実行で `dsymutil` を実行しない。案: unit の object から直接リンクし、子が失敗して報告を読んだときにだけ、一時ディレクトリの実行ファイルに `dsymutil --flat` を実行してから `llvm-symbolizer` を呼ぶ。`E2005` の診断と呼び出し履歴の出力は 1 byte も変えない |

## 進め方

1. Phase ごとに、上の「計測対象」を変更前に記録する（PB23 の `tool.dsymutil` の割合が 10% に満たない経路は、実装せずに計測だけを記録して閉じる。PB23 の S3 と同じ基準）。
2. Phase 1: `lldbLaunch` に `.dwarf` の有無を渡す（純粋な関数のままにし、呼び出し側が `fs.existsSync` で調べる）。`vsc` の単体テストと、macOS の統合テストのデバッグ起動で、変数とフォーマッターの表示が今と同じであることを確かめる。
3. Phase 2・3: PB23 の `src/driver/debug_map.rs`（object の記録と生存確認）と `units::Built::cached` を使う。`tests/debugger.mjs` の Phase 2 の節を、`.dwarf` と debug map の両方で実行する。

## 受け入れ条件

- [ ] 各 Phase で、1,000 モジュールの 1 モジュール編集後に `tool.dsymutil` が実行されない（Phase 3 はトラップしない実行）。
- [ ] LLDB の検査（`tests/debugger.mjs`、`vsc` の統合テスト）と、`run` のトラップの診断（`tests/trap_backtrace.rs`）が変更前と同じ結果になる。
- [ ] macOS 以外と、`--debug-map` のないビルドの出力は変わらない。

## 対象外

- 既定の `build -g` が `.dwarf` を書くこと（PB23 の D1。公開済みの拡張と、`.dwarf` を読む外部の手順が前提にしている）。
- Linux の Split DWARF（`-gsplit-dwarf`）。
