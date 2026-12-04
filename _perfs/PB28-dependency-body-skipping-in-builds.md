# PB28: build・run・test における依存パッケージの未到達関数の検査とコード生成前処理の省略（PB20 の build 側）

| 項目 | 内容 |
| --- | --- |
| ID | PB28 |
| 分類 | ビルド速度（依存パッケージを持つ project の `build`・`run`・`test` のフロントエンド） |
| 優先度 | P3 |
| 規模 | XL（Phase 1 は生成物の名前と型の集合を未到達の本体から独立にする変更、Phase 2 は縮小解析の build への適用） |
| 依存 | [PB20](_completed/PB20-dependency-package-analysis-and-object-cache.md), [PB03](_completed/PB03-llvm-handoff.md), [PB07](_completed/PB07-incremental-codegen.md) |
| 後続 | – |
| 関連 | [PB22](_completed/PB22-single-pass-ir-emission-without-post-scans.md), [PB15](_completed/PB15-deduplicate-identical-generated-functions.md), [PB27](_completed/PB27-dependency-summary-for-kg-and-resident.md) |
| 状態 | todo |
| 起票 | 2026-12-03（PB20 の実装中に範囲を確認した。PB20 は `check` の縮小解析だけを実装し、build の解析を変えていない） |
| 承認 | 要承認: D1（Phase 1: 既定の生成 LLVM IR の中の特殊化関数の名前（`.$mono.N`）と名前付き型の出力順を変える。意味論と実行結果は変えない） |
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

- [ ] `benchmarks/run-packages.mjs` の `build-O0` のフロントエンドの時間が、PB20 の後の `check-no-kg` の 2 倍以内になる。
- [ ] cache の有無で、診断・警告・生成 IR・実行ファイルの実行結果が一致する（PB20 の S1）。
- [ ] T1・T2 がすべて通る。

## 対象外

- 事前コンパイル済みバイナリパッケージの配布（PB20 の対象外と同じ）。
