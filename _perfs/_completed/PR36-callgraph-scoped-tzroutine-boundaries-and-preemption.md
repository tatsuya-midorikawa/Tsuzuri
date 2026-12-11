# PR36: コールグラフ到達可能性に基づく `tzroutine` スコープ境界・協調プリエンプション計装の局所化

| 項目 | 内容 |
| --- | --- |
| ID | PR36 |
| 分類 | 実行速度・FFI 境界コスト削減（非並行パスの過剰計装排除） |
| 優先度 | P2 |
| 規模 | M |
| 依存 | [TZ10](../../_features/_completed/TZ10-preemption.md), [TZ12](../../_features/_completed/TZ12-remove-task.md), [PB07](PB07-incremental-codegen.md) |
| 後続 | – |
| 関連 | [PR35](PR35-self-tail-recursion-unchanged-shared-borrow.md), [TZ14](../../_features/_completed/TZ14-thread-storage-across-parallel-waits.md), [PM13](PM13-tzroutine-static-stack-sizing-and-tiered-pools.md) |
| 状態 | done |
| 起票 | 2026-12-11（`benchmarks/cpp/Kernels.tz` の再検討において、1 つの `export` 関数が `Routine.scope` を使用するだけで同一ビルド単位内の無関係な全 C ABI エクスポート関数および純粋計算再帰関数へスコープ境界とプリエンプションポーリングが波及することから分離起票） |
| 承認 | 不要（ユーザー可視の言語仕様・デストラクタ順序・プリエンプション保証・C ABI シグネチャを一切変更しない内部計装範囲の精密化） |
| 改善する劣位 | `src/llvm.rs` の `ConcurrencyTraits::of(module)` がモジュール全体の単一真偽値 `spawns` / `parallel` で判定しているため、パッケージ内の 1 箇所でも `Routine.spawn`・`Routine.scope`・`Parallel.*` を使うと、到達経路を持たない無関係な `export def` の入口・出口すべてに `@tsuzuri_tz_scope_enter` / `@tsuzuri_tz_boundary_leave` が挿入され、かつ `tzroutine` から決して呼ばれない純粋計算関数にも `@tz.preempt.poll()` およびスタックプローブ属性が付与される |
| 主な影響ファイル | `src/llvm.rs`, `src/llvm_preempt.rs`, `src/llvm_split.rs`, `tests/preemption.rs`, `tests/host_abi.rs` |
| 計測対象 | `Routine.scope` を含むモジュール内の短時間 C ABI `export` 呼び出しレイテンシ、および非並行再帰カーネルの実行時間・生成 IR |

## 背景と現状

- 現在の `src/llvm.rs`（`emit_program`）は `ConcurrencyTraits::of(module)` によってモジュール（プログラム全体）のどこかにスポーンが存在するかどうかの論理和を取り、以下を一律に適用している：
  1. `tzroutine_boundaries(module)` に含まれる**すべての** `export def` ラッパー（`tz_<name>`）への `@tsuzuri_tz_scope_enter()` / `@tsuzuri_tz_boundary_leave()` 挿入（`with_tzroutine_scopes`）。
  2. モジュール内のすべての管理関数へのスタックプローブ属性（`with_stack_probes`）。
  3. モジュール内のすべての再帰サイクルおよび重い呼び出しループへの `@tz.preempt.poll()` 挿入（`preempt::with_preemption_checks`）。
- たとえば `benchmarks/cpp/Kernels.tz` では、`task_parallel` 1 関数のみが `Routine.scope` を呼ぶにもかかわらず、`tz_mandelbrot`・`tz_array_sum`・`tz_utf16_scan`・`tz_math_intrinsics` など純粋シングルスレッドの 11 個の C ABI エクスポートすべてが毎回 `@tsuzuri_tz_scope_enter` / `@tsuzuri_tz_boundary_leave` を実行し、内部の関数群にも `entry:` の `@tz.preempt.poll()` が挿入されている。
- `PR35` により不変共有参照仮引数を無変更転送する自己末尾再帰は SSA ループ化されてループ内ポーリングが解消されたが、① スライス縮小再帰・非末尾再帰（木構造走査など）で `tzroutine` から一切到達しない関数へのポーリング挿入、および ② 短時間 C ABI エクスポート境界での毎呼び出しのスコープ出入りコストは依然として残っている。

## 設計方針（健全性条件）

1. **保守的コールグラフ閉包の構築**:
   - 単相化後の `CheckedModule` 上で、直接呼び出し（`FunctionRef::User`）に加え、以下を保守的（Sound）な到達辺として含める：
     - クロージャ生成（`TypedExprKind::Closure`）および関数値としてアドレス取得された関数集合（間接呼び出しサイトからは、型またはモジュール内で関数値化された候補集合へ到達可能とみなす）。
     - `dyn` ディスパッチ（`TypedExprKind::DynDispatch`）の各スロット実装関数。
     - FFI コールバック（`@tz.callback.*`）から到達する関数。
2. **スコープ境界（`with_tzroutine_scopes`）の局所化**:
   - D-61 の不変条件（「ホスト境界関数は内部で起動した全 `tzroutine` が完了するまでリターンしてはならない」）を維持するため、保守的コールグラフ上で `Routine.spawn` / `Routine.scope`（および `Parallel.*`）に到達しうる境界関数のみに `@tsuzuri_tz_scope_enter` / `@tsuzuri_tz_boundary_leave` を挿入する。到達不能であることが静的に証明された `export def` は直接本体を呼び出してリターンする。
3. **プリエンプション検査・スタックプローブの局所化**:
   - スポーンされる `tzroutine` エントリ（`Routine.spawn`・`Routine.scope`・`Parallel.*` ワーカー本体）から保守的コールグラフ上で到達しうる関数集合のみを `with_preemption_checks` および `tzroutine` 用スタックプローブの対象とする（メインスレッドのみで完結し、いかなる `tzroutine` からも到達しない関数は対象外とする。ただしメインスレッド自身が `Routine.spawn` 後にスケジューラ上で動作する区間から呼ばれうる関数は対象に含めること）。
4. **分割コード生成（PB07 `TSUZURI_CODEGEN_UNITS`）とのキャッシュ整合性**:
   - `src/llvm_split.rs` のコード生成ユニットのハッシュ計算において、各関数・エクスポートラッパーの到達可能性フラグ（スコープ境界有無・プリエンプション検査有無）をユニットキーに含め、別モジュールの変更で到達可能性が変化した際に古いオブジェクトキャッシュが誤再利用されないことを保証する。

## 停止条件

- **S1（D-61 境界安全性の厳守）**: 関数値・型クラス・`dyn`・コールバック経由で間接的に `Routine.spawn` / `Routine.scope` を行う `export def` でスコープ待機が欠落するケースが 1 件でも存在する場合は採用しない（迷う間接呼び出しは常に到達可能側へ倒す）。
- **S2（全 5 ホストでのプリエンプション保証維持）**: Windows（Phase 2 シグナル非対応・Phase 1 協調ポーリングのみ）を含む全 5 ホストで、`tests/fixtures/preemption` および並行テストスイートにスターベーションやタイムアウトが発生しないこと。
- **S3（決定性と分割ビルド一致）**: `TSUZURI_CODEGEN_UNITS=single` と `split` で動作・安全性が一致し、増分再ビルドのキャッシュ不整合が起きないこと。

## 受け入れ条件

- [x] `Routine.scope` / `Routine.spawn` に到達しない `export def` ラッパーから `@tsuzuri_tz_scope_enter` / `@tsuzuri_tz_boundary_leave` が除去されること。
- [x] 直接・クロージャ・`dyn` 経由で `Routine.spawn` に到達する `export def` では従来どおりスコープ待機が維持される回帰テストを追加すること。
- [x] `tzroutine` 実行コンテキストから到達しうる再帰・ループのプリエンプション検査が Windows を含む全ホストで維持され、無関係な純粋計算関数の不要なポーリングが除去されること。
- [x] PB07 のユニット分割ビルドで到達可能性変化時のキャッシュ再生成テストが通過すること。
- [x] `docs/architecture.md` と `docs/benchmarks.md` に設計と実測結果を記録すること。

## 実装と検証（2026-12-11）

- **実装内容**:
  - `src/llvm_concurrency.rs` を新設し、単相化後 `CheckedModule` 上の保守的・決定的コールグラフ到達可能性解析（`concurrency::analyze`）を実装した。直接呼出し（`FunctionRef::User`・`BinaryOp::Pipe`・構造比較／補間メソッド）、エスケープした関数値・クロージャ（部分適用サフィックス・`Owned.Function`・`Seq.Seq`・`IO.IO`・`FnPtr`・`ObjC.Block` の正規化シグネチャハブ）、`DynDispatch` スロット実装（アップキャスト含む）、暗黙 `Drop`（ファントム型引数・`dyn` 具象型・入れ子クロージャ捕捉環境含む）、および非インライン `HostCall` / `ObjC.call_block` / COM 呼出し経由のホストコールバック・エクスポート再入経路を線形時間ハブ伝播で閉包計算し、LLVM IR 上の直接シンボル参照閉包で `@tz.specialized.*` と `@"tz.fn.*.cpu.*"` を補完する。
  - `src/llvm.rs` の `emit_program_tracked_with_reachability`・`console_main`・`with_stack_probes_for` と `src/llvm_preempt.rs` の `with_preemption_checks_for` を接続し、スコープ境界・協調プリエンプションポーリング・スタックプローブを到達可能集合へ局所化した。
  - `src/llvm_split.rs`（`REACH_SCOPE_BOUNDARY` / `REACH_PREEMPT` / `REACH_STACK_PROBE`・`Unit::reachability`・`split_with_reachability`）・`src/cache.rs`（`unit_key`）・`src/driver/units.rs`・`src/driver.rs`・`src/test_runner.rs` で到達可能性ビットマスクを不安定関数 SCC ハッシュおよび PB07 ユニットキャッシュキーへ組み込んだ（非並行ユニットのキーは完全互換）。
- **追加・更新した回帰テスト**:
  - `tests/host_abi.rs`: `pr36_scoped_export_boundaries_skip_pure_exports_and_wait_for_direct_closure_dyn_and_drop`（純粋 `export def` のスコープ／ポーリング／プローブ除去、および直接・クロージャ・`dyn`・`Routine.scope`・`Drop` 経由スポーンの IR 検証と Clang `-O0`/`-O3` 実実行での境界待機検証）。
  - `tests/preemption.rs`: 既存 TZ10 配置テストを `tzroutine` 到達経路へ整備した上で、`pr36_scopes_preemption_checks_to_tzroutine_reachable_functions`（非並行再帰・ループのポーリング除去と直接・クロージャ・`dyn`・`Routine.scope`・`Drop` 経由の維持）および `pr36_split_codegen_invalidates_unit_cache_when_reachability_changes`（別モジュール編集による未変更モジュールのユニット無効化・純粋モジュールのキャッシュ維持・`TSUZURI_CODEGEN_UNITS=split` + `TSUZURI_MAXPROCS=1` 協調プリエンプション実動作検証）を追加。
  - `src/llvm/tests.rs`: `pr36_stack_probes_skip_non_concurrent_source_and_exports`（Unix 向け `probe=true` 時の `probe-stack` 局所化単体テスト）。
- **実測結果（Windows x64・AMD Ryzen AI 7 PRO 350・Clang `-O3`・交互計測 11 サンプル中央値）**:
  - 短時間 C ABI `export def` 2,000,000 回呼出し: 1,383.12 ms → **7.00 ms**（**197× 高速** / -99.5%）。
  - 非並行 `fib(34)`: 40.42 ms → **24.82 ms**（**1.63× 高速** / -38.6%、-O3 IR 30 → 21 行）。
  - 非並行分割統治スライス縮小再帰 `slice_sum`（262,144 要素 × 8 回）: 8.35 ms → **6.37 ms**（**1.31× 高速** / -23.8%、-O3 IR 57 → 39 行）。
  - `benchmarks/cpp/Kernels.tz`: `scope_enter` / `boundary_leave` 11 → **1**（`tz_task_parallel` のみ）、`@tz.preempt.poll()` **0 件**。
- **検証コマンドと結果**:
  - `cargo fmt --all -- --check`: 通過。
  - `cargo clippy --workspace --all-targets -- -D warnings`: 通過（警告 0 件）。
  - `cargo nextest run --locked --test suite_concurrency --test suite_ffi --test suite_codegen`: 758/758 通過。
  - `cargo nextest run --locked --lib -E 'test(/llvm::/) | test(/cache::/) | test(/units::/)'`: 201/201 通過。
  - `node tests/tzroutine.mjs target/debug/tsuzuri.exe`: 146 runs 通過（`tests/fixtures/preemption` `TSUZURI_MAXPROCS=1/4`・`-O0/-O3` 含む）。
  - `node tests/features.mjs target/debug/tsuzuri.exe tzroutine`（16 cases）および `parallel`（39 cases）: 通過。
  - `node tests/codegen_units.mjs target/debug/tsuzuri.exe`: 32 cases 通過。
- **更新した文書**: `docs/architecture/05-llvm-wasm-and-abi.md`（`docs/architecture.md` 合成元章）、`docs/benchmarks.md`。
- **変更ファイル**: `src/llvm_concurrency.rs`, `src/llvm.rs`, `src/llvm/tests.rs`, `src/llvm_preempt.rs`, `src/llvm_split.rs`, `src/cache.rs`, `src/driver.rs`, `src/driver/units.rs`, `src/test_runner.rs`, `tests/preemption.rs`, `tests/host_abi.rs`, `docs/architecture/05-llvm-wasm-and-abi.md`, `docs/benchmarks.md`, `_perfs/_completed/PR36-callgraph-scoped-tzroutine-boundaries-and-preemption.md`。
