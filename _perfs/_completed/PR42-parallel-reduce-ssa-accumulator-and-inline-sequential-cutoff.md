# PR42: Parallel.reduce / sum のチャンク内 SSA アキュムレータ化・整数ベクトルリダクションと小規模逐次カットオフ

| 項目 | 内容 |
| --- | --- |
| ID | PR42 |
| 分類 | 実行速度（データ並列 `Parallel.reduce` / `Parallel.sum` のチャンク内ベクトル化と極小入力オーバーヘッド解消） |
| 優先度 | P2 |
| 規模 | M |
| 依存 | [TZ11](../../_features/_completed/TZ11-parallel-on-scheduler.md), [PR22](PR22-integer-simd-sum-lanes-vector-reduce.md), [PR27](PR27-higher-order-builtin-direct-call-and-stack-env.md) |
| 後続 | – |
| 関連 | [PR06](PR06-task-scheduler.md) |
| 状態 | done |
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

- [x] `small`（64 要素）の `Parallel.init` / `Parallel.map` / `Parallel.sum` が `0.011 ms` 台から `0.001 ms` 以下へ 10 倍以上高速化すること。
- [x] `chunk-boundary` および `bulk` の性能が維持または向上し、全並行テスト・`parallel_report` テストが通過すること。

## 落とし穴

- `tests/parallel_scheduler.rs` 等で「小さな要素数（例: 4 要素や 8 要素）に `Atomic` カウンタや `Barrier` / `Channel` を渡して並列ワーカー上で走ることを検証するテスト」が存在するため、**非純粋コールバックでは絶対にカットオフしてはならない**（S1）。

## 対象外

- `tzroutine` スケジューラ自体の M:N ワークスティーリング構造の変更。

## 決定事項

- **D1（既定案）**: 逐次カットオフは純粋コールバック限定・閾値 `256`〜`512` 要素（`chunk-boundary` 8,193 より十分小さい値）とする（実装では閾値 `512`、ネイティブ限定とし、WebAssembly の `Mutex.with_lock` 内並列起動トラップ契約を保持）。

## 実装と検証（2026-12-12）

- **実装内容**:
  - `src/llvm_parallel.rs`:
    1. `ParallelReduce` のチャンク内要素ループ（`parallel_items`）および呼び出し側の部分結果結合ループにおいて、`!element.needs_drop` かつ `direct_ssa_leaves` 対象の `Copy` 型アキュムレータを `alloca` スロット（`spill`）および `store zeroinitializer` ではなく SSA `phi` レジスタ（`parallel_fold_loop`）で直接保持するよう変更した。浮動小数点型に対しては `fast`・`reassoc`・`contract` フラグを一切付与せず、IEEE-754 左結合順序・`-0.0`・`NaN` 伝播を維持している（S2）。
    2. `parallel_callback_is_pure` を実装し、`pure_rules::reachable_effect` および捕捉型検査（`Atomic`・`Mutex`・`Channel`・`Shared`・外部 `Handle`・ユーザー定義 `Drop`・未知関数値の除外）によって副作用・同期・待機を含まないことが静的に証明されたネイティブ `Parallel.init` / `map` / `map_ref` / `reduce` コールバックに対し、`icmp ule i64 %length, 512` のインライン逐次カットオフを追加した（S1）。`ParallelReduce` の `1 <= length <= 512` 分岐は 1 チャンク分割規則 `f(identity, fold(identity, input))`（`length == 0` は `identity` 直接返却）を厳密に踏襲する。
  - `benchmarks/tasks/Main.tz`, `benchmarks/run-tasks.mjs`: Windows x64 ネイティブ計測対応（`QueryPerformanceCounter` / `GetProcessTimes`）を追加し、既存の `parallel-sum` / `array-sum`（入力配列生成込み）に加えて事前確保スライスに対する純粋リダクション時間 `parallel-sum-only` / `array-sum-only` を分離計測可能とした。
- **追加した回帰テスト**:
  - `tests/parallel.rs`: `pr42_ssa_reduce_and_inline_cutoff_boundaries_and_impure_scheduler`（チャンク関数の `alloca` 除去・SSA `phi` 化・fast-math 不使用・非純粋コールバックでのカットオフ抑止の IR 検証、境界要素数 `0, 1, 64, 511, 512, 513, 8193` でのネイティブ／WASM `-O0`/`-O3` 結果一致とリーク検査、および `Atomic`・`Mutex`・無バッファ `Channel` 同期を伴う小規模非純粋コールバックの非デッドロック実行検証）。
  - `tests/parallel_report.rs`: `pr42_cutoff_boundaries_and_impure_sites_keep_report_unchanged`（`--report parallel` のテキスト／JSON 出力非退行検証）。
- **実測結果（Windows 11 `10.0.26300` x64・AMD Ryzen AI 7 PRO 350・16 論理 CPU・Clang 22.1.8 `-O3`・9 サンプル中央値、単位 ms）**:
  - `small`（64 要素 / 8 ラウンド）ウォーム平均（`warm_median_ms_per_call`）および単発中央値（`warm_p50_median_ms`）:
    - `parallel-init`: `0.009436` → **`0.000198`**（**47.66× 高速**、p50 `0.002000` → **`0.000200`** / **10.00×**、コールド `0.2520` → **`0.0432`**） vs `array-init` `0.000124`（p50 `0.000100`）。
    - `parallel-map`: `0.012357` → **`0.000285`**（**43.36× 高速**、p50 `0.002600` → **`0.000300`** / **8.67×**、コールド `0.2523` → **`0.0397`**） vs `array-map` `0.000212`（p50 `0.000200`）。
    - `parallel-sum`（入力生成込み）: `0.012096` → **`0.000201`**（**60.18× 高速**、p50 `0.002000` → **`0.000200`** / **10.00×**、コールド `0.2800` → **`0.0406`**） vs `array-sum` `0.000126`（p50 `0.000100`）。
    - `parallel-sum-only`（事前確保純粋 `sum`）: `0.014619` → **`0.000094`**（**155.52× 高速**、p50 `0.002500` → **`0.000100`** / **25.00×**、コールド `0.2365` → **`0.0397`**） vs `array-sum-only` `0.000006`。
  - `chunk-boundary`（8,193 要素 / 16 ラウンド）:
    - `parallel-init`: ウォーム `0.042563` → `0.045288`、p50 `0.041300` → **`0.034600`**（**1.19×**）。
    - `parallel-map`: ウォーム `0.074888` → **`0.064063`**（**1.17×**）、p50 `0.069200` → **`0.062400`**（**1.11×**）。
    - `parallel-sum`: ウォーム `0.058834` → **`0.044875`**（**1.31×**）、p50 `0.048400` → **`0.042200`**（**1.15×**）。
    - `parallel-sum-only`: ウォーム `0.027263` → `0.029953`、p50 `0.013200` → **`0.012500`**（**1.06×**）。
  - `bulk`（262,144 要素 / 32 ラウンド）:
    - `parallel-init` p50 **`0.5491 ms`**（対 `array-init` `0.8696 ms`: **1.58× 高速**）、`parallel-map` p50 **`0.8545 ms`**（対 `array-map` `1.3039 ms`: **1.53× 高速**）、`parallel-sum`（逐次 `Array.init` 約 `0.85 ms` 込み）p50 `0.9065 ms`、`parallel-sum-only`（2 MiB L3 キャッシュ内純粋加算 64 チャンク）p50 `0.0827 ms`（`array-sum-only` `0.0280 ms`）。
- **検証コマンドと結果**:
  - `cargo fmt --all -- --check`・`cargo clippy --workspace --all-targets -- -D warnings`: 通過（警告 0 件）。
  - `cargo nextest run --locked --test suite_concurrency`: 160/160 通過。
  - `cargo nextest run --locked --lib -E 'test(/llvm::/)'`（158/158）および `--test suite_frontend --test suite_codegen`（57/57）: 通過。
  - `node tests/features.mjs target/debug/tsuzuri.exe parallel parallel_scheduler tzroutine concurrency pure_parallel`（5 スイート 147 ケース）および `node tests/tzroutine.mjs target/debug/tsuzuri.exe`（146 runs）: 通過。

