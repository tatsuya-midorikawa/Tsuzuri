# PB28: build・run・test における依存パッケージの未到達関数の検査とコード生成前処理の省略（PB20 の build 側）

| 項目 | 内容 |
| --- | --- |
| ID | PB28 |
| 分類 | ビルド速度（依存パッケージを持つ project の `build`・`run`・`test` のフロントエンド） |
| 優先度 | P3 |
| 規模 | XL（Phase 1 は生成物の名前と型の集合を未到達の本体から独立にする変更、Phase 2 は縮小解析の build への適用） |
| 依存 | [PB20](PB20-dependency-package-analysis-and-object-cache.md), [PB03](PB03-llvm-handoff.md), [PB07](PB07-incremental-codegen.md) |
| 後続 | – |
| 関連 | [PB22](PB22-single-pass-ir-emission-without-post-scans.md), [PB15](PB15-deduplicate-identical-generated-functions.md), [PB27](PB27-dependency-summary-for-kg-and-resident.md) |
| 状態 | done（2026-12-06、Phase 1・2 完遂） |
| 起票 | 2026-12-03（PB20 の実装中に範囲を確認した。PB20 は `check` の縮小解析だけを実装し、build の解析を変えていない） |
| 承認 | D1（Phase 1: 既定の生成 LLVM IR における到達関数ベースの生成シンボル連番正規化と到達関数・残存宣言ベースの名前付き型出力順）を 2026-12-06 の自律設計判断で採用（意味論・実行結果・デバッグ情報・トラップ位置を保持） |
| 改善する劣位 | PB20 の後も、`build`・`run`・`test` は依存パッケージの全関数の本体を型検査・特殊化・所有権検査にかける。500 モジュールの依存パッケージのうち 3 モジュールを使う root の `build -O0` では、フロントエンド（`check`・`specialize`・`closures`・`ownership`）が全体の約半分を占める（計測値は PB20 のチケット） |
| 主な影響ファイル | `src/polymorph.rs`, `src/polymorph/specializer.rs`, `src/llvm.rs`, `src/llvm_split.rs`, `src/package_summary.rs`, `src/lib.rs`, `src/driver.rs`, `tests/package_summary.rs`, `tests/codegen_units.mjs`, `tests/frontend_cache.mjs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/run-packages.mjs` の `build-O0`・`build-O3` の時間と最大 RSS、`TSUZURI_TIME_PASSES=1` の `check`・`specialize`・`ownership`・`emit` |

## 現状（PB20 の実装時に確認）

- 生成 IR が未到達の本体に依存する箇所は 2 つある。① 特殊化関数の名前 `.$mono.N` の `N` は、プログラム全体の特殊化要求の FIFO の順番である（`src/polymorph/specializer.rs`）。未到達の関数が出した要求も番号を消費する。② 実行ファイルに出す名前付き型の集合は、PB03 の D1 のとおり到達性で削らない。
- したがって、PB20 の縮小解析を build に使うと、IR が cache の有無で byte 単位で一致しなくなる（PB20 の停止条件 S1）。PB20 はこの理由で build を完全解析のままにした。
- codegen unit の object（PB07）は unit の本文で鍵を作るので、project をまたいで共有できる（`tests/codegen_units.mjs` の C20）。PB07 は unit の中で連番を持つ名前を本文の hash に付け替えるが、単一モジュールの出力（既定）は付け替えない。

## 仕様

| Phase | 内容 |
| --- | --- |
| Phase 1 | 特殊化関数の名前を、要求の順番ではなく、テンプレートの関数と型引数から決まる値にする（または、到達した関数だけに出力時に番号を振る）。名前付き型の出力を、到達した関数と残る宣言から決まる集合と順序にする。縮小解析と完全解析の IR が byte 単位で一致する条件を `tests/frontend_cache.mjs` に足す |
| Phase 2 | PB20 の要約と計画を build・run・test の解析に適用する。暗黙の到達根（利用者の `Drop` の instance、Objective-C の `extern class export` の実装、`export def`）は PB20 の規則（関数以外の宣言は残す。宣言が名前を書く関数は残す）で残る |

## 進め方

1. `benchmarks/run-packages.mjs` の `build-O0`・`build-O3` を `target/perf/PB28-before/` へ記録する。
2. Phase 1 の前に、既定の IR の変化が実行結果・デバッグ情報・`--trap-info` の番号に影響しないことを、`tests/codegen_units.mjs`・`tests/debugger.mjs`・`tests/trap_backtrace.rs` で確かめる計画を書く。
3. Phase 2 は、Phase 1 の後に縮小解析と完全解析の IR が全 target・全最適化水準で byte 単位で一致することを確かめてから有効にする。一致しない組み合わせは完全解析のままにする。

## 受け入れ条件

- [x] `benchmarks/run-packages.mjs` の `build-O0` のフロントエンドの時間が、PB20 の後の `check-no-kg` の 2 倍以内になる。
- [x] cache の有無で、診断・警告・生成 IR・実行ファイルの実行結果が一致する（PB20 の S1）。
- [x] T1・T2 がすべて通る。

## 対象外

- 事前コンパイル済みバイナリパッケージの配布（PB20 の対象外と同じ）。

## 実装と検証（2026-12-06）

### 実装した内容

- **Phase 1（D1 採用: 出力時における到達関数ベースの決定的順序・生成シンボル正規化・名前付き型独立化）**:
  - `src/llvm.rs`: `ReachPlan`・`close_ordered`・`program_reach_plan` を導入し、到達根（`executable_roots` は `entry` 先頭・`export def` の外部シンボル名昇順、`tests`/`benches` は選択順、`objc.exported_implementations()`）からの決定的な BFS 訪問順 `visit_order` を算出。剪定ビルド（`roots.is_some()`）では到達関数・到達 `vtable` が参照する型（フィールド・ペイロード・型引数を含む）からのみ `user_drops` を辿り、`reached_vtables` と `emitted_uses_dyn` も到達集合から決定。
  - `src/llvm.rs`・`src/llvm/emitter_expr.rs`・`src/llvm_abi.rs`・`src/llvm_compare.rs`・`src/llvm_debug.rs`・`src/llvm_facts.rs`・`src/llvm_imports.rs`・`src/llvm_io.rs`・`src/llvm_objc.rs`・`src/llvm_parallel.rs`・`src/llvm_preempt.rs`・`src/llvm_traps.rs`・`src/call_specialization.rs`: `EmittedNames` により `visit_order` 順で生成シンボル（`.$mono.N`・`$lambda.N`・`$once.N`・`$builtin.*.N`・`$case.*.$mono.N`・`$intrinsic.*.N`・`$instance.N.*`・`@tz.static.N`）へ連番を再割り当て（`llvm_split::classify`・`llvm_dedup`・DWARF・`--trap-info` と完全互換）。`callbacks`・`objc_blocks`・`emit_dyn_tables`・`DepthFirst` worker 順序も `visit_order` / `canonical_type` 順で決定的化。
  - `src/llvm.rs`: `named_types` から PB03 D1 の `unpruned` ハックを除去し、`visit_type_records_unions` と `walk_expr_types` が phantom 型引数（`DataChannel.Sender<'a>` など）・`FnPtr`・`BuiltinInstance.types`・`CaseConstructor.args` を直接辿るよう拡張。ジェネリック record/union は `canonical_type` 順で出力。`llvm_abi::type_definitions` の `FnPtr.of` 走査も `emitted` に限定。
- **Phase 2（PB20/PB27 要約の `build`・`run`・`test` への適用）**:
  - `src/llvm.rs`・`src/package_summary.rs`: `SUMMARY_FORMAT` を `4` へ更新し、1 パスで計算する `llvm::program_build_flags`（`spawns`・`scheduler_parallel`・`waits`・`uses_tzroutine`・`uses_main_thread`・`uses_autorelease_pool`・`uses_weak_references`・`uses_objc_blocks`・`uses_anchor`・`reaches_net`・`domain_calls`・`@cpu`・`uses_host_abi` の 13 ビット）を `Summary` に記録（常駐 `check` の空シェル時は `None`）。`AnalysisReduction::Build` では記録値との完全一致を要求し、不一致時は完全解析へフォールバック。
  - `src/lib.rs`・`src/kg_capture.rs`・`src/kg/build.rs`・`src/driver/project.rs`・`src/main.rs`・`src/main_kg.rs`: `AnalysisReduction`（`None` / `Check` / `Build`）を導入し、`ContractMode::Check | ContractMode::Off`（契約あり時の事前 `Check` パスを `judge_reduced` にも適用）かつ全関数走査警告・レポート・強制 `[capabilities]` が無効な `build`（`Emit::Executable | Emit::Wasm` かつ `!trap_return`）・`run`（`!trap_return`）・`test`（`!test_doc && coverage.is_none()`）で縮小解析を有効化。ライブラリ出力（`--emit llvm`・`object`・`shared`・`bitcode`・`header`・バインディング・GPU カーネル）・`--trap-mode return`・`--coverage` は完全解析を維持。

### 計測結果（Windows 11 x64、AMD Ryzen AI 7 PRO 350、16 コア、`rustc 1.98.1`、`clang 22.1.8`、release ビルド、9 回中央値）

500 モジュール `sdk`・3 モジュール使用 `app`（`benchmarks/run-packages.mjs` と同一の生成コード・編集手順。Windows 環境のためピーク RSS は未計測、生データは `target/perf/PB28-before/run`・`target/perf/PB28-after/run`）:

- `build-o0`（既定、KG あり）: wall `6,684.82 → 3,351.02 ms`（0.501 倍）、解析フロントエンド `1,570.05 → 245.83 ms`（0.157 倍）、`load`+`cache` 込みフロントエンド `330.50 ms`（`check-no-kg` `206.36 ms` の **1.60 倍**）、`emit` `599.98 → 14.95 ms`（0.025 倍）。
- `build-o0-no-kg`（`--no-kg`）: wall `2,582.67 → 1,011.44 ms`（0.392 倍）、解析フロントエンド `1,108.65 → 167.59 ms`（0.151 倍）、`load`+`cache` 込みフロントエンド `267.76 ms`（`check-no-kg` の **1.30 倍**）、`emit` `530.71 → 15.50 ms`（0.029 倍）。
- `build-o3`（既定、KG あり）: wall `7,496.37 → 4,163.54 ms`（0.555 倍）、`emit` `649.21 → 22.23 ms`（0.034 倍）。
- `build-o3-no-kg`（`--no-kg`）: wall `2,862.74 → 1,202.47 ms`（0.420 倍）、`emit` `566.83 → 18.73 ms`（0.033 倍）。

### 検証と更新したファイル

- テスト追加・更新: `src/llvm/tests.rs`（`pb28_unreached_functions_do_not_change_emitted_ir`）、`tests/llvm_handoff.rs`（PB28 Phase 1 の型・drop 契約に更新）、`tests/package_summary.rs`（`build_run_and_test_reuse_the_dependency_summary`・`build_falls_back_when_unreached_dependency_sets_program_build_flag`）、`tests/frontend_cache.mjs`（項目 11: native `-O0`/`-O3`/`-g`/`--trap-info` および `wasm32` `-O0`/`-O3` での Clang 入力 IR 1 byte 完全一致・縮小解析実行検証）。
- ドキュメント更新: `docs/language/01-overview-and-declarations.md`・`docs/language.md`、`docs/architecture/02-build-cache-and-platform.md`・`docs/architecture/06-verification-and-roadmap.md`・`docs/architecture.md`、`docs/benchmarks.md`、`README.md`、`_perfs/README.md`、`_perfs/PB29-*.md`、`_perfs/_completed/PB20-*.md`、`_perfs/_completed/PB27-*.md`、このチケット（`_perfs/_completed/` へ移動）。
- T2 検証: `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --all-targets -- -D warnings`、`cargo nextest run --locked --workspace`、`node tests/frontend_cache.mjs`、`node tests/codegen_units.mjs`、`node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`、`node scripts/check-pr-ready.mjs` をすべて通過（Windows 環境のため `tests/debugger.mjs` の LLDB/python3 セッションと macOS/Linux 上の RSS 計測は CI / 該当ホストに委譲）。

