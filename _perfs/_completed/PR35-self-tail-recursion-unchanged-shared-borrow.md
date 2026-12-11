# PR35: 不変共有参照仮引数を無変更転送する自己末尾再帰の SSA ループ化

| 項目 | 内容 |
| --- | --- |
| ID | PR35 |
| 分類 | 実行速度・スタック安全性（自己末尾再帰のループ変換と SIMD ベクトル化維持） |
| 優先度 | P1 |
| 規模 | S〜M |
| 依存 | [PM09](PM09-stack-and-tail-calls.md), [TZ10](../../_features/_completed/TZ10-preemption.md), [TZ12](../../_features/_completed/TZ12-parallel-and-scope-on-tzroutine.md) |
| 後続 | – |
| 関連 | [B09](../../_features/_completed/B09-local-let-rec.md), [PR36](../PR36-callgraph-scoped-tzroutine-boundaries-and-preemption.md) |
| 状態 | done |
| 起票・完了 | 2026-12-11 |
| 承認 | 承認済み（2026-12-11 の利用者指示に基づき、不変共有借用仮引数 `ref T` の無変更転送に限定した自己末尾ループ化および仕様書更新を実施） |
| 改善する劣位 | `def rec sum :: ref [i64] -> own i64 -> own i64 -> i64` のように不変の共有参照仮引数をそのまま転送する自己末尾再帰が、`FunctionEmitter::is_self` で一律除外されていたためテキスト IR 上で再帰 `call` のまま残り、① 同一モジュール内に `Routine.scope` / `Routine.spawn` があるネイティブビルドで `with_preemption_checks` が毎反復 `@tz.preempt.poll()` を挿入して SIMD 自動ベクトル化を阻害（`cpp/array_sum` で約 +59% 低速化）、② `-O0`・既定の WebAssembly・`--backend fast` で深さに比例してコールスタックを消費しスタックオーバーフローを起こしていた |
| 主な影響ファイル | `src/check.rs`, `src/llvm/emitter_expr.rs`, `src/kg_capture.rs`, `tests/tail_recursion.rs`, `tests/local_recursion.rs`, `tests/kg.rs`, `docs/language/06-numerics-recursion-abi.md`, `docs/architecture/05-llvm-wasm-and-abi.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/run-cpp.mjs`（再帰版 `benchmarks/cpp/Kernels.tz` の `cpp/array_sum`、`scale 0.1` = 800,000 要素および `scale 1.0` = 8,000,000 要素）、深さ 1,000,000 の `-O0`（native / `wasm32` / `--backend fast`）定数スタック実行 |

## 背景と原因

1. ローカル `let rec`（B09）では、外側のスコープから共有借用として捕捉した仮引数（`index < capture_count`）を自己末尾呼び出しでそのまま引き継ぐ場合、参照先が呼び出し元フレームに固定されているため `FunctionEmitter::is_self` が SSA ループ（`br label %loop`）へ降下していた。
2. 一方、通常の関数仮引数（`index >= capture_count`）では `ty.carries_loans(&types)` が真であるだけで一律にループ変換の対象外となっていた。
3. その結果、`benchmarks/cpp/Kernels.tz` の `sum :: ref [i64] -> own i64 -> own i64 -> i64` はフロントエンド出力時点で自己再帰 `call` のまま残り、同ファイル内の `task_parallel` が TZ12 で `Routine.scope` へ移行して `spawn = true` となった際に、TZ10 の `llvm_preempt::with_preemption_checks` が再帰呼び出し直前へ `@tz.preempt.poll()`（アトミックロード＋条件分岐）を挿入し、Clang `-O3` の `TailCallElim` 後も毎要素ポーリングが残存して `LoopVectorize`（`4 × <2 x i64>` NEON ベクトル化）が阻止されていた。

## 仕様と健全性条件

`CheckedFunction::allows_self_tail_arguments(arguments, types)` を導入し、`FunctionEmitter::is_self` と知識グラフ `kg_capture::recursion` の双方から同一判定を使用する。各仮引数 `(index, ty, parameter)` が以下のいずれかを満たす完全適用の自己末尾呼び出し（単項パイプライン `x |> self` を含む）を SSA ループへ降下する：

1. `!ty.carries_loans(types)`（借用を含まない値仮引数）。
2. `index < self.capture_count` かつ `arguments[index]` が `TypedExprKind::Local(parameter.id)`（B09 の `let rec` 借用捕捉の無変更転送）。
3. **不変共有参照仮引数の無変更転送（本チケット）**:
   - `!parameter.mutable`（可変仮引数 `mut p` ではなく、関数内で別の参照へ再束縛されない）。
   - `ty` が共有参照 `Type::Reference(target, false)` であり、`(!target.carries_loans(types) && !target.contains_unknown()) || target.is_frozen(types)` を満たす（排他参照 `ref mut T`、関数値への参照 `ref (A -> B)`、クロージャや借用を格納しうる `Mutex` 等の内部可変セルへの参照を除外し、再利用されるフレーム内のローカル借用が参照先経由で紛れ込む経路を完全に遮断）。
   - 実引数 `arguments[index]` が `parameter` 自身の直接参照 `Local(parameter.id)` または同一型の共有再借用連鎖 `Borrow(Dereference | ReferenceOperand, false)` である（ローカル変数の借用 `ref local` や部分スライス `ref xs[1..<n]` を渡す呼び出しは従来どおり通常の `call` とし、混在時は無変更転送の分岐のみが `%loop` へジャンプし、ローカル借用を渡す分岐は呼び出し完了後にローカル値を解放してリターンする）。

## 受け入れ条件

- [x] 不変共有参照仮引数 `ref T`（スカラー・配列スライス・文字列・凍結レコード等）を無変更転送する自己末尾再帰が native / WebAssembly ともに `br label %loop` へ降下し、`Routine.scope` 共存モジュールでも `loop:` 内に `@tz.preempt.poll()` が入らず `-O3` で SIMD ベクトル化されること。
- [x] ローカル変数の借用渡し・部分スライス渡し・可変仮引数 `mut p`・排他参照 `ref mut T`・非凍結の借用保持型（クロージャ／`Mutex`）への参照が従来どおり通常の `call` にフォールバックし、混在分岐でもメモリ安全性が保たれること。
- [x] 深さ 1,000,000 の `ref [i64]` 自己末尾再帰が native `-O0`・既定の `wasm32 -O0`（`--wasm-feature tail-call` なし）・`--backend fast -O0` のすべてで定数スタック完走し、ローカル `Drop` 値が各反復のバックエッジ直前で破棄されること。
- [x] `kg_capture::recursion` の `"self_tail"` / `"self"` 分類がコード生成と一致すること。
- [x] `docs/language.md`・`docs/architecture.md`・`docs/benchmarks.md` および `Tsuzuri-Reference`（`functions.md`・`drop.md`）を同期更新すること。

## 実測結果（PX01）

- **環境**: 2026-12-11、Apple M1 Max（10 コア、`darwin-arm64`、macOS 27.2.1）、Apple Clang 21.0.0（`clang-2100.4.1.1`）、`rustc 1.98.1`、Node.js `v24.21.0`、基準コミット `9b761f34`。共有機（load average 43〜44）にて再帰版 `benchmarks/cpp/Kernels.tz` を無変更のまま `benchmarks/run-cpp.mjs`（各 12 サンプル巡回計測）で比較。生データは `target/perf/PR35-s01-{before,after}` および `target/perf/PR35-s1-{before,after}`。

| ワークロード | 指標（native `-O3 generic`） | 変更前中央値 | 変更後中央値 | C++ / Rust 中央値 | 比率（after/before） |
| --- | --- | ---: | ---: | ---: | ---: |
| `cpp/array_sum`（800,000 要素、`scale 0.1`） | `cpu_time` / `wall_time` | 0.568 ms / 0.572 ms | **0.364 ms / 0.385 ms** | 0.366 / 0.369 ms（CPU） | **0.642 / 0.672（−35.8% / −32.8%）** |
| `cpp/array_sum`（8,000,000 要素、`scale 1.0`） | `cpu_time` / `wall_time` | 5.707 ms / 5.800 ms | **3.886 ms / 3.896 ms** | 3.877 / 3.861 ms（CPU） | **0.681 / 0.672（−31.9% / −32.8%）** |
| `sum_ref` 深さ 1,000,000（`wasm32 -O0` 既定） | 定数スタック実行可否 | `RangeError`（スタック枯渇） | **完走（`499999500000`）** | — | 定数スタック化 |
