# PB26: `--debug-map`（PB23）の適用範囲の拡張（VS Code のデバッグ起動、`test --index N -g -o`、`run -g` の `dsymutil` の遅延）

| 項目 | 内容 |
| --- | --- |
| ID | PB26 |
| 分類 | ビルド速度（macOS の `-g` の編集〜デバッグ周回のうち、PB23 が対象にしなかった 3 つの経路） |
| 優先度 | P3 |
| 規模 | M（Phase 1 は VS Code 拡張、Phase 2 はテストランナー、Phase 3 は `run -g`。互いに独立） |
| 依存 | [PB23](PB23-macos-debug-map-lazy-dwarf.md), [G16](../../_features/_completed/G16-debugger-experience.md), [PB12](PB12-test-bench-runner-incremental-cache.md) |
| 後続 | – |
| 関連 | [PB07](PB07-incremental-codegen.md) |
| 状態 | done（Phase 1・3。Phase 2 は計測と実機の確認で見送り。2026-12-05） |
| 起票 | 2026-12-03（PB23 の実装中に範囲を確認した。PB23 は `build` の `--debug-map` だけを実装し、既定の `.dwarf` の出力を変えていない） |
| 承認 | Phase 1 は不要（拡張が自分で起動するビルドに PB23 の opt-in を使うだけで、利用者が見る成果物は `.tsuzuri/debug/` の中にある）。Phase 2 の D1（`test --index N -g -o` に `--debug-map` を受け付ける。D-55 の登録は PB23 の行に足す）と Phase 3 の D2（`run -g` がトラップしなかった実行で `dsymutil` を実行しない。出力は変わらない）は、利用者の常設の委任により決定した（D1 は見送り、D2 は採用。「決定事項」） |
| 改善する劣位 | PB23 の後も、macOS の次の経路は毎回 `dsymutil --flat` を実行する。① VS Code 拡張のデバッグ起動（`vsc/src/core.ts` の `lldbLaunch` が `target symbols add <program>.dwarf` を無条件に足すので、`--debug-map` のビルドを起動できない）。② `tsuzuri test --index N -g -o PATH`（`src/test_runner.rs` の `build_debug_runner`。`tests.dwarf` を書く）。③ `tsuzuri run -g`（一時ディレクトリに作った実行ファイルの `.dwarf` は、トラップの呼び出し履歴を `llvm-symbolizer` で解決するときにだけ読む。トラップしない実行では捨てる） |
| 主な影響ファイル | `vsc/src/core.ts`, `vsc/src/workflow.ts`, `vsc/src/test/`, `src/test_runner.rs`, `src/driver.rs`, `src/main.rs`, `tests/debugger.mjs`, `tests/test_runner.rs`, `docs/language.md`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | macOS の合成 200・1,000 モジュール（`benchmarks/build/generate.mjs`）と `examples/` で、① 拡張が起動する `build -g -O0` の 1 モジュール編集後の時間、② `test --index N -g -o` の時間、③ `run -g -O0` の時間。それぞれ `TSUZURI_TIME_PASSES=1` の `tool.dsymutil` と全体 |

## 現状（PB23 の実装時に確認。`main` の `8b1be958` と PB23 のブランチ）

- PB23 の計測（Apple M1 Max、共有機で 1 分の load average は 34〜54。`target/perf/PB23-before/release.json` の再現手順は PB23 のチケット）: `TSUZURI_CODEGEN_UNITS=split` の `build -O0 -g --no-kg` の 1 モジュール編集後の再ビルドで、`tool.dsymutil` は 200 モジュールで 505 ms（全体 2,336 ms の 21.6%）、1,000 モジュールで 1,507 ms（全体 10,203 ms の 14.8%）。分割しないビルドでは 100 ms（3.4%）と 389 ms（2.4%）で、Clang のコンパイルが支配する。
- `vsc/src/core.ts` の `lldbLaunch` は macOS で `target symbols add "<program>.dwarf"` を `preRunCommands` に必ず足し、`testRunnerFiles` は `<runner>.dwarf` を成果物として数える。拡張のビルドの引数は拡張が決めるので、PB23 の `--debug-map` は拡張のビルドに届かない（利用者の環境変数では切り替わらない。PB23 が旗にした理由）。
- `tsuzuri run -g` は `build_complete` を `action = "run"` で呼び、`.dwarf` を一時ディレクトリに作る（`src/driver.rs` の `dwarf_sidecar`）。読むのはトラップの後の `symbolize` だけ。
- `llvm-symbolizer` が Mach-O の debug map（`N_OSO`）から object の DWARF を読むかは確かめていない。

## 着手前のレビュー（2026-12-04、`main` の `385b46f5`）

- 「現状」の 2・3 項（`lldbLaunch` が macOS で `target symbols add <program>.dwarf` を無条件に足す、`testRunnerFiles` が `<runner>.dwarf` を数える、`run -g` の `.dwarf` を読むのはトラップの後の `symbolize` だけ）は現在のコードと一致した。入力キャッシュの `run`（`diagnose_failed_cached_run`）は、`src/main.rs` の `can_use_input_cache` が macOS の `-g` を除くので、Phase 3 の対象にならない。
- 未確認だった `llvm-symbolizer` の挙動を実機で確かめた（Homebrew の LLVM 21 の `llvm-symbolizer`、`build -O0 -g --debug-map --trap-info` の実行ファイル）。`--obj=<実行ファイル>` では、関数名はシンボル表から出るが、`FileName` は空、`Line` は 0 だった。同じ実行ファイルに `dsymutil --flat` を実行した `.dwarf` を渡すと、ファイルと列が出た。**`llvm-symbolizer` は debug map を読まない**ので、Phase 3 はトラップの後に `dsymutil` を実行する案（仕様の案）にした。
- 仕様の Phase 2 は「PB12 の `<cache>/units/` の object から直接リンク」と書くが、`build_debug_runner` は codegen unit を使っていなかった（PB12 の unit の分割は、デバッグ用でないランナーが `TSUZURI_CODEGEN_UNITS` を指定されたときだけ）。Phase 2 は自分で unit に分ける形で試作し、計測と確認の結果で見送った（D1）。
- 進め方の 1 の基準（`tool.dsymutil` が 10% 未満の経路は実装しない）は、PB23 の S3 と同じく、`--debug-map` が含意する unit に分割した経路で判定した。分割しない既定の経路の割合は、Clang が全モジュールをコンパイルし直す時間が支配するので小さい（PB23 の表で 2.4〜7.1%）。下の「計測」の表に両方を載せた。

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

- [x] 各 Phase で、1,000 モジュールの 1 モジュール編集後に `tool.dsymutil` が実行されない（Phase 3 はトラップしない実行）。Phase 1・3 で満たした。Phase 2 は見送り（D1）。
- [x] LLDB の検査（`tests/debugger.mjs`、`vsc` の統合テスト）と、`run` のトラップの診断（`tests/trap_backtrace.rs`）が変更前と同じ結果になる。
- [x] macOS 以外と、`--debug-map` のないビルドの出力は変わらない（`run -g -O0` は macOS で `--debug-map` の形になる。D2）。

## 対象外

- 既定の `build -g` が `.dwarf` を書くこと（PB23 の D1。公開済みの拡張と、`.dwarf` を読む外部の手順が前提にしている）。
- Linux の Split DWARF（`-gsplit-dwarf`）。

## 実装結果（2026-12-05）

### 実装した内容

- **Phase 1（VS Code 拡張）**: `vsc/src/core.ts` の `debugMapSupport` が `tsuzuri --help` に `--debug-map` の行があるかを返す。`vsc/src/toolchain.ts` の `compilerDebugMap` は、macOS でだけ、コンパイラーのファイル（パス・更新時刻・大きさ）ごとに 1 回 `--help` を実行して結果を覚える。Debug Project（`debugConfiguration`）はビルドの引数に `--debug-map` を足す。テストのデバッグは変えていない（Phase 2 を見送ったので、ランナーは `.dwarf` を書く）。`lldbLaunch` は引数 `dwarf`（呼び出し側が `exists` で調べる `<program>.dwarf` の有無）が真のときだけ `target symbols add` を足す純粋な関数のまま。旗を知らない古いコンパイラーと、キャッシュに object を保持できず `.dwarf` を書いたビルドは、今までどおり `.dwarf` を読む。タスクの `tsuzuri: debug`（`commandArguments('debug')`）は変えていない（利用者の launch.json が `.dwarf` を読むことがあるため）。
- **Phase 2（`test --index N -g -o PATH`）は見送った**（D1）。試作（ランナーを unit に分けて unit の cache の object からリンクする）は編集後の時間を 0.52〜0.55 倍にしたが、その利得は unit への分割によるもので、`dsymutil` の割合は分割しない変更前のランナーで 2.5〜4.9%（進め方の 1 の 10% 未満）だった。分割すると、テストを呼ぶ `tsuzuri_test_run`（テストの宣言の行と列に呼び出しの位置を持つ）がテストの本体と別の compile unit に入り、1 行で書いたテストの行に列を指定した breakpoint（VS Code の統合テストが置くもの）を、LLDB は `tsuzuri_test_run` の側に置いて本体で止まらない（`.dwarf` を作った分割のランナーでも同じで、debug map の問題ではない）。CodeLLDB の LLDB 22 で確かめ、`target.inline-breakpoint-strategy always` でも変わらなかった。分割の置き場を直すチケットを [G62](../../_features/_completed/G62-split-debug-units-separate-entry-call-site.md) に起票し、Phase 2 はその後に見直す。
- **Phase 3（`run -g`）**: `run_process` は、macOS の `-O0 -g` で `--backend llvm` の実行の `build_complete` に `debug_map` を渡す（旗は足さない）。トラップの報告を読んで呼び出し履歴を解決するときに `<実行ファイル>.dwarf` がなければ、`deferred_symbols` が `dsymutil --flat` で作ってから `llvm-symbolizer` に渡し、失敗すれば実行ファイル自体を渡す（関数名だけになる）。トラップしない実行は `dsymutil` を実行しない。全 unit をキャッシュに保持できない実行（`--no-cache` など）は、PB23 と同じくビルドの中で `dsymutil` を実行する。`-O1` 以上と `--backend fast` は `debug_map` を渡さないので、ビルドと鍵は変わらない。
- **同梱ツールチェーンでの PB23 の不具合の修正**: PB23 の `--debug-map` は unit の cache の `<cache>/units/<鍵>/artifact`（拡張子なし）をリンクに渡していた。Apple の Clang は内容で object を見分けるので通るが、同梱ツールチェーンの `tsuzuri-clang` はリンクを `zig cc` に渡し、`zig cc` は拡張子のない入力を `unrecognized file extension` で拒否する。PB26 で VS Code 拡張（同梱ツールチェーンを使う）が旗を付けると Debug Project のビルドが失敗することを、手元の統合テストで見つけた。`--debug-map` のビルドが `units::Built::cached` の object でリンクすると決めたとき、`debug_map::linkable` が項目の中に `artifact` のハードリンク `artifact.o` を作る（最初のビルドが作る。同じ inode なので内容と更新時刻は `artifact` と同じ）。debug map は `artifact.o` を名指し、項目が掃除されれば一緒に消える。ハードリンクを作れなければ、`.dwarf` を書く従来の経路になる。`--debug-map` を使わないビルドは何も作らない。同梱ツールチェーン（zig のリンカー）の実行ファイルも debug map（`N_OSO`）を書くことを確かめた。
- **既知の制約（PB23 から）**: codegen unit に分けた `-g` のビルドでは、入口の C の `main` が `main` 関数を呼ぶ位置（`def main` の行と列）と `main` の本体が別の compile unit に入る。本体を同じ行に書いた `main` の行に列を指定した breakpoint は、LLDB では入口に置かれる（`build --debug-map` で `main + 8 at Main.tz:3:5`、分けないビルドでは `Main.main + 36 at Main.tz:3:34`。CodeLLDB の LLDB で確かめた）。行だけの breakpoint は変わらない。Phase 1 で拡張の Debug Project がこの形になるので、`docs/language.md`・Reference・`vsc/CHANGELOG.md` に書き、修正は G62 に起票した。
- 変えていないもの: 既定の `build -g` の `.dwarf`、Mach-O 以外の `-g`、`test --index N -g -o`、`-O1` 以上の `run -g`、`--emit app`・`shared`。

### 計測

Apple M1 Max（10 コア）、macOS 27.2、Apple Clang 21。`cargo build --release` のコンパイラー（変更前は `main` の `385b46f5`）。合成プロジェクト（`benchmarks/build/generate.mjs`。各モジュール 20 関数）の `Main.tz` に、全モジュールを呼ぶテスト 1 件を足した。8 つの経路それぞれに空の `TSUZURI_CACHE_DIR` を持たせ、初回のビルドの後、`Module2` の本体を編集するたびに 8 つの経路を同じ順に続けて実行した（3 回の中央値。ms。`TSUZURI_TIME_PASSES=1` の total と `tool.dsymutil`）。どの経路も `--no-kg`。① は拡張の引数（`build -O0 -g --trap-info`）、② は `test --index 0 -g -o PATH`、③ は `run -O0 -g`。ほかの作業と共有した機械で、1 分の load average は 84（200 モジュール）と 109（1,000 モジュール）だった。絶対値は負荷で大きく動くので、同じ表の中の比だけを読む。

| モジュール | 経路 | 初回 total | 初回 `tool.dsymutil` | 編集後 total | 編集後 `tool.dsymutil` | 編集後の割合 | 編集後の比 |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 200 | ① 変更前（分割しない。今の拡張） | 5,261 | 103 | 4,455 | 140 | 3.1% | 1 |
| 200 | ① 変更前・`TSUZURI_CODEGEN_UNITS=split` | 5,475 | 250 | 3,615 | 500 | 13.8% | 0.81 |
| 200 | ① 変更後・`--debug-map` | 4,891 | 0 | 2,789 | 0 | – | 0.63 |
| 200 | ② 変更前 | 2,828 | 169 | 2,863 | 140 | 4.9% | 1 |
| 200 | ② 変更後・`--debug-map` | 3,073 | 0 | 1,499 | 0 | – | 0.52 |
| 200 | ③ 変更前（分割しない） | 6,268 | 175 | 4,750 | 116 | 2.4% | 1 |
| 200 | ③ 変更前・`TSUZURI_CODEGEN_UNITS=split` | 6,248 | 143 | 3,181 | 478 | 15.0% | 0.67 |
| 200 | ③ 変更後 | 5,494 | 0 | 3,011 | 0 | – | 0.63 |
| 1,000 | ① 変更前（分割しない。今の拡張） | 24,081 | 480 | 24,761 | 462 | 1.9% | 1 |
| 1,000 | ① 変更前・`TSUZURI_CODEGEN_UNITS=split` | 23,313 | 2,731 | 17,336 | 2,456 | 14.2% | 0.70 |
| 1,000 | ① 変更後・`--debug-map` | 22,442 | 0 | 14,223 | 0 | – | 0.57 |
| 1,000 | ② 変更前 | 15,524 | 384 | 13,069 | 330 | 2.5% | 1 |
| 1,000 | ② 変更後・`--debug-map` | 14,702 | 0 | 7,123 | 0 | – | 0.55 |
| 1,000 | ③ 変更前（分割しない） | 27,175 | 529 | 22,122 | 444 | 2.0% | 1 |
| 1,000 | ③ 変更前・`TSUZURI_CODEGEN_UNITS=split` | 23,833 | 2,042 | 13,713 | 836 | 6.1% | 0.62 |
| 1,000 | ③ 変更後 | 21,121 | 0 | 13,119 | 0 | – | 0.59 |

- ② は見送った Phase 2 の試作の値である（出荷していない）。受け入れ条件の「1,000 モジュールの 1 モジュール編集後に `tool.dsymutil` が実行されない」は、出荷した ① と ③ で満たした（③ はトラップしない実行）。
- 編集後の total は、今の経路（拡張とランナーと `run` が既定で使う、分割しないビルド）の 0.52〜0.63 倍になった。利得の大半は unit への分割と unit の cache の再利用（編集したモジュールの unit だけを Clang がコンパイルする）で、`dsymutil` を省いた分はその残りである。分割した変更前の経路と比べると、① は 0.77〜0.82 倍、③ は 0.95〜0.96 倍だった。③ は `run` が分割したビルドでも whole-build cache の外れる編集のたびに `dsymutil` を実行していたが、この負荷では `dsymutil` が短く（1,000 モジュールで 836 ms）、差は揺れの範囲に近い。
- 分割しない変更前の経路の `dsymutil` の割合は 1.9〜4.9% で、進め方の 1 の 10% に届かない。分割した経路では 13.8〜15.0%（1,000 モジュールの ③ は 6.1%）だった。D4 のとおり、`--debug-map` は分割を含意するので、分割した経路で判定した。② には分割した変更前の経路がない（ランナーは codegen unit を使っていなかった）が、編集後の total は 0.52〜0.55 倍になった。
- 初回のビルドは、unit をすべてコンパイルするので、どの経路もほぼ同じだった（② の 200 モジュールは変更後が 1.09 倍で、unit の Clang のジョブの固定費による）。
- **測定していないもの**: 静かな機械での値、x86-64 の Mac、`--backend fast`、LLDB と CodeLLDB がブレークポイントで止まるまでの時間（debug map では LLDB が必要な object を読む時間が起動後に移る）、トラップした `run -g` の時間（`dsymutil` はトラップの後に実行される）、`examples/` の小さいプログラム（10 モジュールの予備の測定では、1 回のビルドが 0.5〜1 秒で差を読めなかった）。

記録と表は [docs/benchmarks.md](../../docs/benchmarks.md#pb26-の---debug-map-の適用範囲の拡張2026-12-05) にもある。

### 検証

- `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`: 通過。
- `cargo nextest run --locked --workspace`（`TSUZURI_LLVM_SYMBOLIZER` に Homebrew の LLVM 21 の `llvm-symbolizer`）: 4,065 件のうち 4,064 件が通過。残る 1 件（`alloc_contracts::std_allocation_contracts_hold_on_native_and_wasm32_at_o0_and_o3`）は、負荷の高い共有機で wasm32 `-O3` の 1 件ずつの 30 秒の上限を超えたもので、単独の再実行で通過した（PB26 は wasm32 の経路を変えていない）。
- `tests/trap_backtrace.rs` の `run_debug_without_a_dwarf_reports_the_same_frames`（新規）: unit の cache からリンクした `run -g -O0` のトラップの報告が、`--no-cache`（`.dwarf` を書く）と、人の読む形でバイト単位、JSON でアドレスを除いて一致（unit をコンパイルした初回と、unit の object を unit の cache から読む 2 回目。macOS の `-g` のビルドは出力のパスを鍵に含み、`run` の出力は毎回の一時ディレクトリなので、whole-build cache は当たらず、毎回リンクする）。`run_debug_names_frames_when_dsymutil_fails_after_the_trap`（新規）: トラップの後の `dsymutil` が失敗すると、関数名だけの呼び出し履歴で `E2005` を報告する。
- `src/driver/debug_map.rs` の `linkable_objects_are_hard_links_with_the_time_of_the_artifact`（新規）。
- `TSUZURI_UNITS_ONLY='C19|C21' node tests/codegen_units.mjs target/debug/tsuzuri`: 2 件通過（C19 は debug map が `artifact.o` を名指すことに更新、C21 は新規）。
- `node tests/debugger.mjs target/debug/tsuzuri`: 通過（`.dwarf` と `--debug-map` の両方）。
- `vsc`: `npm run check-types`・`npm run lint`・`npm run test:unit`（47 件）通過。`npm test`（統合テスト、同梱ツールチェーンを作り直して macOS arm64 で実行）: 通過。Debug Project が `--debug-map` でビルドし、`.dwarf` が無く、CodeLLDB が breakpoint・呼び出し履歴・フォーマッターの変数・ステップ実行を示した。修正前は、同梱ツールチェーンの `zig cc` が `artifact` を拒否してビルドが失敗した。1 回目の再実行は、PB26 と無関係の段（保存前の整形と補完）で 15 分止まったので打ち切り、2 回目で通過した。
- `node scripts/gen-docs.mjs --check`・`node scripts/check-cli-docs.mjs`・`node tests/repo_kb.mjs`: 通過。`check-cli-docs.mjs --reference-dir` は、Reference の `main` にもある `--cet-compat`・`--cf-guard`・`--lto`・`Job` の欠けだけを報告した（PB26 と無関係）。
- Tsuzuri-Reference の `node scripts/check-docs.mjs docs/compiler/debugging.md docs/compiler/options.md docs/compiler/cli.md`: 通過。

### 変更したファイル

- 実装: `src/driver.rs`, `src/driver/debug_map.rs`, `vsc/src/core.ts`, `vsc/src/toolchain.ts`, `vsc/src/workflow.ts`, `vsc/src/testing.ts`
- テスト: `tests/codegen_units.mjs`（C19 の名前、C21）, `tests/trap_backtrace.rs`, `src/driver/debug_map.rs` の単体テスト, `vsc/src/test/core.test.ts`, `vsc/src/test/extension.test.ts`
- 文書: `docs/language.md`, `docs/language/01-overview-and-declarations.md`, `docs/architecture.md`, `docs/architecture/02-build-cache-and-platform.md`, `docs/architecture/03-frontend-and-types.md`, `docs/benchmarks.md`, `README.md`, `_features/GUIDE.md`（D-55）, `_perfs/README.md`, `_features/README.md` と `_features/G62-split-debug-units-separate-entry-call-site.md`（起票）, `vsc/CHANGELOG.md`, `vsc/Development.md`。`Tsuzuri-Reference` は `docs/compiler/debugging.md`・`options.md`・`cli.md`。

## 決定事項

- **D1（Phase 2。委任で決定、2026-12-05）**: `test --index N -g -o PATH` に `--debug-map` を受け付ける案は見送った。分割しないランナーでは `dsymutil` の割合が 10% に届かず（進め方の 1）、分割すると 1 行のテストの列の breakpoint が本体に置かれなくなる（「実装した内容」）。G62 で `tsuzuri_test_run` を本体と同じ unit に置けるようになった後に見直す。2026-12-05 に利用者がこの見送りを承認し（G62 を先に直して Phase 2 を実装する案 A）、G62 は同日に修正した。Phase 2 は [PB31](../PB31-debug-map-for-the-debug-test-runner.md) で行う。
- **D2（Phase 3。委任で決定、2026-12-04）**: `run -g` は旗を足さず、macOS の `-O0` で `--backend llvm` の実行を `--debug-map` と同じ形にビルドし、`dsymutil` をトラップの後へ遅らせる。`run` の `.dwarf` は一時ディレクトリにあり、読むのはトラップの後の `symbolize` だけなので、利用者から見える成果物は変わらない。`E2005` の診断と呼び出し履歴の出力は `.dwarf` のビルドと同じ（`tests/trap_backtrace.rs` で、人の読む形はバイト単位、JSON はアドレスを除いて比べた）。変わるのは、(a) この形の実行のビルドキャッシュの鍵（`debug_map` を含む。更新の後の初回だけ外れる）、(b) `dsymutil` が使えない環境でのトラップの報告（従来はビルドが `dsymutil` の誤りで止まった。今は実行され、呼び出し履歴は関数名だけになる）、(c) `--json` の `trap.site` の番号（unit に分けたビルドの、ソースファイルのパスと範囲から決まる番号になる。Copilot のレビューで指摘を受けて文書に書いた。VS Code 拡張はこの番号を読まない）。`--backend fast` は、DWARF を持つ unit の object の検証がないので対象にしなかった。
- **D3（Phase 1。実装で決定）**: 拡張の旗の判定は `tsuzuri --help` の `--debug-map` の行で行う。コンパイラーの版の比較は、`compilerPath` に任意の開発用のコンパイラーを指定できるので使わない。
- **D5（同梱ツールチェーンへの対応。実装で決定）**: unit の cache の項目の名前（`artifact`）とキャッシュの形式は変えず、リンクに渡す名前だけを `.o` のハードリンクにした。シンボリックリンクにしなかったのは、パスを `lstat` で読む道具が更新時刻を取り違えないようにするため。PB23 の不具合の修正は、この PR の検証（VS Code の統合テスト）に必須で、変更が `src/driver/debug_map.rs` の関数 1 つと `src/driver.rs` の 2 か所に収まるので、同じ PR に入れた。
- **D4（計測の基準。実装で決定）**: 進め方の 1 の 10% の基準は、PB23 の S3 と同じく、`--debug-map` が含意する unit に分割した経路で判定した（「着手前のレビュー」）。① と ③ には分割した変更前の経路があり 13.8〜15.0%（1,000 モジュールの ③ は 6.1%）、② には無い（ランナーは分割していなかった）ので、分割しない経路の 2.5〜4.9% で判定して見送った。
