# PR42: Parallel.reduce / sum のチャンク内 SSA アキュムレータ化・整数ベクトルリダクションと小規模逐次カットオフ

| 項目 | 内容 |
| --- | --- |
| ID | PR42 |
| 分類 | 実行速度（データ並列 `Parallel.reduce` / `Parallel.sum` のチャンク内ベクトル化と極小入力オーバーヘッド解消） |
| 優先度 | P2 |
| 規模 | M |
| 依存 | [TZ11](../_features/_completed/TZ11-parallel-on-scheduler.md), [PR22](_completed/PR22-integer-simd-sum-lanes-vector-reduce.md), [PR27](_completed/PR27-higher-order-builtin-direct-call-and-stack-env.md) |
| 後続 | – |
| 関連 | [PR06](_completed/PR06-task-scheduler.md) |
| 状態 | todo |
| 起票 | 2026-12-12（`v2026.12.10` `benchmarks/run-tasks.mjs --data-parallel` の `small` / `bulk` 監査および `src/llvm_parallel.rs` 解析に基づく起票、HEAD `feda2d07`） |
| 承認 | 不要（`Parallel.reduce` のチャンク結合規則・副作用順序・トラップ伝播を変えない内部コード生成改善） |
| 改善する劣位 | ① `benchmarks/run-tasks.mjs --data-parallel` の `small`（64 要素）において、`Array.*` が 0.0003 ms で完了するのに対し `Parallel.init` / `map` / `sum` が無条件に `tzroutine` スケジューラを起動して 0.0106〜0.0118 ms（約 35〜40 倍遅い）かかっている。② `src/llvm_parallel.rs` の `ParallelReduce` ワーカー生成がチャンク内アキュムレータを `alloca` スロット（`spill`）に置いて毎要素 `load` / `store` しており、整数 `Parallel.sum` 等での SSA `phi` 化・SIMD リダクションを阻害している |
| 手本にする既存実装 | 非借用ローカルの直接 SSA 化: `PB16`。整数 SIMD リダクション: `PR22`。並列チャンク境界計算: `src/llvm_parallel.rs` |
| 主な影響ファイル | `src/llvm_parallel.rs`, `std/Parallel.tz`, `tests/parallel.rs`, `benchmarks/run-tasks.mjs`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/run-tasks.mjs --data-parallel` の `small`（64）・`chunk-boundary`（8,193）・`bulk`（262,144）における `Parallel.init`・`Parallel.map`・`Parallel.sum` ウォールタイム（あわせてベンチマークハーネス側で入力配列生成時間を除外した純粋 `sum` 時間も分離計測する） |

## 実装者向け早見

- 範囲: ① `src/llvm_parallel.rs` の `ParallelReduce` ワーカー本体で `Copy` 型アキュムレータを `alloca` ではなくループ `phi`（SSA レジスタ）で保持させ、② コールバックが純粋（並行プリミティブや I/O 待機を持たない）かつ要素数が閾値未満（例: `len < 512`）のときにワーカー起動をバイパスしてインライン逐次ループを実行する高速パスを追加する。
- 最初に読む: ① `src/llvm_parallel.rs:375-520` ② `src/effects.rs` の純粋性・ブロッキング効果判定 ③ `benchmarks/tasks`（`run-tasks.mjs` の計測カーネル）。

## 目的

チャンク内のリダクションループを LLVM がクリーンに自動ベクトル化／アンロールできる SSA 形式に引き上げるとともに、小サイズ配列（数十〜数百要素）を `Parallel.*` に渡した際の 10 µs スケジューラ起動ペナルティを解消する。

## 着手条件と停止条件

### 着手条件
- `benchmarks/run-tasks.mjs --data-parallel` の変更前計測値を `target/perf/PR42-before/` に保存していること。

### 停止条件
- **S1（並行セマンティクスの厳守）**: コールバック内部で `Channel` 送受信・`WaitGroup`・`Mutex` 等を用いて他ルーチンと同期しうる非純粋コールバックに対して誤って逐次インライン化を行い、デッドロックや観測順序変化を引き起こす場合（逐次カットオフは `pure_rules` 等で副作用・待機なしが静的に証明されたコールバックのみに限定すること！）。
- **S2**: 浮動小数点 `f32` / `f64` のチャンク内加算で fast-math 再結合を有効化して NaN / `-0.0` 挙動を変えてしまう場合（ベクトル化は折り返し結合律が厳密成立する整数型のみ、浮動小数点は厳密順序の SSA `phi` のみとする）。

## 現状と計測

- `run-tasks.mjs --data-parallel`（Apple M1 Max、`-O3`）:
  - `small`（64 要素）: `Parallel.init` `0.0106 ms` / `Parallel.map` `0.0117 ms` / `Parallel.sum` `0.0118 ms` vs `Array.*` **`0.0003 ms`**。
  - また `bulk`（262,144 要素）で `Parallel.sum` が `5.29 ms`（`Array.sum` `5.20 ms`）に見えている点については、ハーネス側が毎反復 `Array.init`（逐次約 `5.1 ms`）を含めて計測していないかも確認し、純粋リダクション時間とあわせて改善効果を検証する。

## 変えてはいけない意味

- `Parallel.reduce` の仕様（「任意のチャンク分割に対して結合則を満たす演算でチャンクごとに畳み込む」という契約範囲内で、`len < Cutoff` を 1 チャンク分割として扱うことは仕様上完全に合法である）。
- `--report-parallel`（`parallel_report.rs`）の静的レポート出力内容。

## 仕様

### 前提とする他チケットのインターフェース
- `TZ11`: `tzroutine` 上の並列チャンク実行基盤。
- `PR22`: 整数ベクトルリダクション。

### 後続に提供するインターフェース
- 入力サイズ全域（64 要素〜数百万要素）で退行しない `Parallel.*` プリミティブ。

## 設計

1. **`ParallelReduce` チャンク内ループの SSA `phi` 化**:
   - `!kernel.element.needs_drop(types)` の場合、`emitter.spill`（`alloca`）を使わず、ループヘッダの `phi` ノードで部分アキュムレータを受け渡す。
2. **純粋コールバックに対する小規模逐次カットオフ**:
   - コールバックが純粋（`Effect` なし）である場合、`parallel_expression` 入口で `icmp ule i64 %length, 512`（閾値は実測で調整）を分岐し、小規模時はスケジューラ・環境確保・アトミック同期を一切通らないインライン逐次ループへ直行させる。

## 実装手順

1. **変更**: `src/llvm_parallel.rs`。**内容**: `Copy` アキュムレータの SSA `phi` 化および純粋コールバックの小規模インライン逐次分岐を実装する。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_concurrency -E 'test(/parallel/)'`。
2. **確認・計測**: `node benchmarks/run-tasks.mjs target/release/tsuzuri --data-parallel` で `small`・`chunk-boundary`・`bulk` 全域の改善を確認する。

## テスト計画

- `tests/parallel.rs`・`tests/parallel_report.rs` に、サイズ `0, 1, 64, 511, 512, 513, 8193` での結果一致テスト、および副作用／同期を持つコールバックではカットオフせず並列実行されるテストを追加する。

## ドキュメント

- `docs/benchmarks.md` のデータ並列ベンチマーク表を更新する。

## 受け入れ条件

- [ ] `small`（64 要素）の `Parallel.init` / `Parallel.map` / `Parallel.sum` が `0.011 ms` 台から `0.001 ms` 以下へ 10 倍以上高速化すること。
- [ ] `chunk-boundary` および `bulk` の性能が維持または向上し、全並行テスト・`parallel_report` テストが通過すること。

## 落とし穴

- `tests/parallel_scheduler.rs` 等で「小さな要素数（例: 4 要素や 8 要素）に `Atomic` カウンタや `Barrier` / `Channel` を渡して並列ワーカー上で走ることを検証するテスト」が存在するため、**非純粋コールバックでは絶対にカットオフしてはならない**（S1）。

## 対象外

- `tzroutine` スケジューラ自体の M:N ワークスティーリング構造の変更。

## 決定事項

- **D1（既定案）**: 逐次カットオフは純粋コールバック限定・閾値 `256`〜`512` 要素（`chunk-boundary` 8,193 より十分小さい値）とする。
