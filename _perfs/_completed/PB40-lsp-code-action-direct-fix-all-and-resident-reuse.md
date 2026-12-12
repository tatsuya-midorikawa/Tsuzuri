# PB40: LSP textDocument/codeAction（Quick Fix）における単一ラウンド source.fixAll 短絡構築と ResidentSnapshot 再利用

| 項目 | 内容 |
| --- | --- |
| ID | PB40 |
| 分類 | LSP 応答速度（Quick Fix 要求時の不要なプロジェクト全量再読込・再解析の排除） |
| 優先度 | P1 |
| 規模 | S |
| 依存 | [PB08](PB08-lsp-refresh-cost.md), [PB11](PB11-resident-incremental-frontend.md), ([G17](../../_features/_completed/G17-incremental-compilation.md)) |
| 後続 | – |
| 関連 | [PB29](PB29-dependency-summary-for-language-server-and-generic-graph-rows.md) |
| 状態 | done |
| 起票 | 2026-12-12（`v2026.12.10` LSP ベンチマークにおける `codeAction` 51.9 ms の原因特定に基づく起票、HEAD `feda2d07`） |
| 承認 | 不要（LSP `textDocument/codeAction` の返却 JSON 仕様を完全に保った内部計算の高速化） |
| 改善する劣位 | `benchmarks/run-lsp.mjs` において、診断のないカーソル位置での `textDocument/codeAction` は 0.2 ms である一方、`big` プロジェクトで単一診断レンジを指定した Quick Fix 要求は 51.9 ms かかっている。`src/lsp.rs` の `fix_all` が、既に `state.diagnostics` に計算済みの修正情報があるにもかかわらず、毎回 `Project::load_for_editor` でディスクからプロジェクトを再読込し、`ResidentSnapshot` を使わないコールドな `crate::fix::analyze_project` で全モジュール＋`std` を再解析しているためである |
| 手本にする既存実装 | 保持済み診断からの個別 Quick Fix 構築: `src/lsp.rs` の `quick_fixes`。常駐スナップショット増分再解析: `src/lsp.rs` の `refresh`（`PB11`） |
| 主な影響ファイル | `src/lsp.rs`, `src/fix.rs`, `tests/lsp.rs`, `benchmarks/run-lsp.mjs`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/run-lsp.mjs` における `big`・`syn200`・`packages` の `textDocument/codeAction` レイテンシ（単一診断および複数 `Certain` 診断） |

## 実装者向け早見

- 範囲: `src/lsp.rs` の `code_actions` / `fix_all` において、① クライアントが `only: ["quickfix"]` 等で `source.fixAll` を求めていない場合や、② 当該ドキュメント内の `Certain` 修正が単一ラウンドで確定する場合のフル再解析を省略し、③ 多段ラウンドが必要な場合もインメモリソース複製＋常駐 `StdCheckedTemplate` / `ResidentSnapshot` を再利用する。
- 最初に読む: ① `src/lsp.rs:1494-1605`（`code_actions` と `fix_all`） ② `src/fix.rs` の `run` ループと終了条件。

## 目的

エディタ上で電球アイコンまたは `Cmd+.`（Quick Fix）を開いた際の `textDocument/codeAction` 応答レイテンシを、大規模プロジェクト（`big`）でも **`51.9 ms` から `1〜5 ms` 以下（10〜50 倍高速化）** へ引き下げる。

## 着手条件と停止条件

### 着手条件
- `benchmarks/run-lsp.mjs` および `tests/benchmark_lsp_golden.mjs` の変更前挙動と数値を `target/perf/PB40-before/` に記録していること。

### 停止条件
- **S1**: 1 ラウンド目の `Certain` 修正適用によって 2 ラウンド目の連鎖 `Certain` 修正（例: 不要 `mut` 除去後のさらなる確定修正など）が発生するケースで、`source.fixAll.tsuzuri` の編集結果が `tsuzuri fix` CLI と食い違う場合。
- **S2**: 修正適用後に新たなコンパイルエラーが生じるケース（`crate::fix::run` がロールバック／停止するケース）で誤って壊れた `fixAll` 編集を返してしまう場合。

## 現状と計測

- `src/lsp.rs:1528` の `fix_all` は、`state.diagnostics` 内に当該ファイルの `Applicability::Certain` 修正が 1 件でも存在すると：
  1. `Project::load_for_editor(directory, &overlays)` でディスク上の全ソースファイルを再スキャン・再読込する。
  2. `crate::fix::run(&mut project, &options, &mut crate::fix::analyze_project, cancelled)` を呼び、1 ラウンド目の適用確認のためにプロジェクト全体と組み込み `std` をコールド解析する（`51.9 ms`）。
- 実際には ① `state.project` は既にメモリ上にロード済みでありディスク再走査は不要、② `crate::fix::run` の 1 ラウンド目の診断は既に `state.diagnostics` そのものであるため 1 ラウンド目の再解析自体が完全に重複しており、2 ラウンド目の検証解析も `StdCheckedTemplate` / `ResidentSnapshot` を使えば数 ms で完了する！

## 変えてはいけない意味

- `source.fixAll.tsuzuri` が返す TextEdit 列が `tsuzuri fix` と同一であること、およびキャンセル要求時の `-32800` 応答。
- `tests/benchmark_lsp_golden.mjs` が検査する LSP トランスクリプトの意味的等価性。

## 仕様

### 前提とする他チケットのインターフェース
- `PB08` / `PB11`: `ProjectState` の保持済み `diagnostics`・`project` とプロセス内 `StdCheckedTemplate` / `ResidentSnapshot`。

### 後続に提供するインターフェース
- ディスク I/O ゼロかつ 1 ラウンド目解析ゼロのインメモリ `fix_all` エンジン。

## 設計

1. **ディスク再読込（`Project::load_for_editor`）の廃止**:
   - `state.project` は直近の `refresh` で開いているバッファ（`overlays`）込みで既に構築されているため、`state.project` からインメモリ複製を作って対象 `source_id` のテキストのみ書き換える。
2. **1 ラウンド目解析の既知 `state.diagnostics` 再利用と常駐解析コールバック接続**:
   - `crate::fix::run_from_initial_diagnostics`（仮称）を用意し、初回ラウンドは `state.diagnostics` をそのまま使ってインメモリ編集を適用する（重複していた 1 回目の全量解析を完全除去！）。
   - 編集後の検証ラウンド（2 ラウンド目）では、コールドな `crate::fix::analyze_project` ではなく `resident_eligible`（`StdCheckedTemplate` および本体編集 `ResidentSnapshot`）が有効なエディタ解析関数を渡す。さらに、構文木レベルで意味を変えない純粋局所整形系の確定修正などで安全性が静的に保証される場合は 2 ラウンド目検証も短絡可能か計測判断する。

## 実装手順

1. **変更**: `src/fix.rs`, `src/lsp.rs`。**内容**: 初回診断注入型の `fix::run` エントリとインメモリ `Project` 複製＋常駐テンプレート利用の解析コールバックを接続する。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_tooling -E 'test(/lsp|fix/)'`。
2. **変更**: `tests/lsp.rs`。**内容**: 単一および連鎖 `Certain` 修正での `source.fixAll.tsuzuri` 一致テストを確認・拡充する。**確認**: `node tests/benchmark_lsp_golden.mjs target/debug/tsuzuri` および `node benchmarks/run-lsp.mjs target/release/tsuzuri --out target/scratch/pb40-lsp`。

## テスト計画

- `tests/lsp.rs` の既存 `fixAll` テスト全件（連鎖修正・ロールバック・キャンセル応答）および `tests/benchmark_lsp_golden.mjs` の通過を確認する。

## ドキュメント

- `docs/benchmarks.md` の LSP Quick Fix レイテンシ表を更新する。

## 受け入れ条件

- [x] `benchmarks/run-lsp.mjs` における `big` の単一診断 `codeAction` レイテンシが `51.9 ms` から `10 ms` 以下へ短縮されること（実測 **1.3 ms**）。
- [x] `source.fixAll.tsuzuri` の出力が `tsuzuri fix` と完全一致し、全 LSP テストが通過すること。

## 計測・検証結果（2026-12-12, Apple M1 Max, release build, 9 サンプル中央値）

| バリアント（`big`, `TSUZURI_THREADS=unset`） | 変更前 (`18f818a6`) | 変更後 (`PB40`) | 倍率 |
| --- | ---: | ---: | ---: |
| `codeaction-cursor-auto` | 0.2 ms | **0.1 ms** (0.1–0.2 ms) | 2.0× |
| `codeaction-diagnostic-auto` | 42.9 ms (起票時 51.9 ms) | **1.3 ms** (1.2–1.4 ms) | 33.0× (起票比 39.9×) |
| `codeaction-quickfix-auto` (`only: ["quickfix"]`) | 42.8 ms | **1.3 ms** (1.2–1.3 ms) | 32.9× |
| `codeaction-document-auto` (6 Quick Fix + `fixAll`) | 4,851.6 ms | **52.0 ms** (51.1–52.6 ms) | 93.3× |
| `codeaction-fixall-auto` (`only: ["source.fixAll"]`) | 1,165.1 ms | **1.4 ms** (1.4–1.6 ms) | 832.2× |

- ゴールデン検証: `node benchmarks/lsp/golden.mjs compare`（`hello` / `hello.types` / `big` / `big.types` / `json` / `json.types`）で 6/6 完全一致（`same: 6, differ: 0`）。
- テスト: `cargo clippy --workspace --all-targets -- -D warnings`、ユニットテスト 43/43、`suite_tooling` LSP・fix テスト 103/103、`tests/benchmark_lsp_golden.mjs` 全通過。
- 注記: 共有ホットスポット `docs/benchmarks.md` および `_perfs/README.md` の更新はバッチトレイン Phase 2 統合時に実施する。

## 落とし穴

- `refresh` 保留中（バッファ変更後まだ `refresh_due` が走っていない状態）に `codeAction` が来た場合の既存ハンドリング順序を変えないこと。

## 対象外

- 新規の自動修正ルール（Quick Fix 診断種別）自体の追加。

## 決定事項

- **D1（既定案）**: ロールバック安全性（S2）を 100% 維持するため、初回診断の再利用＋`StdCheckedTemplate`/`ResidentSnapshot` 経由のインメモリ検証を基本経路とする。
