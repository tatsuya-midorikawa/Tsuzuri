# PR49: `Gpu.matmul_on` が std 要約の保持リストから漏れ、ウォームキャッシュのビルドで `Gpu.matmul` が CPU 参照実装になる退行（PB36）を直し、キャッシュの有無によるビルドの同値テストを足す

| 項目 | 内容 |
| --- | --- |
| ID | PR49 |
| 分類 | 実行速度（退行の修正）・ビルドの再現性（同じソースから、std 要約のキャッシュの有無で別の成果物ができる） |
| 優先度 | P0（PB36 の後のリリース（`vsc-v2026.12.13` 以降の VSIX）に入っている退行。`Gpu.matmul`・`Gpu.matmul_relaxed` が、文書化された GPU の経路ではなく CPU 参照で動く） |
| 規模 | M（修正は保持リストへの 1 語と `src/gpu_devices.rs` との表の共有で小さい。縮小解析を受け入れたことを示す段、ビルド同値テストの補助とフィクスチャ、`src/` 全体の合成参照の監査（停止条件 S2 で修正が増えうる）、`run-gpu-ops.mjs`・`gpu_ops.mjs`・`frontend_cache.mjs` の変更、Vulkan のある機械での再計測を含む） |
| 依存 | [PW00](PW00-wave0-measurement-correction-and-rebaseline.md), [PB36](PB36-cli-frozen-stdlib-summary-and-body-skipping.md) |
| 後続 | [PR51](../PR51-gpu-matmul-register-blocked-tiles.md), [PW01](../PW01-wave1-approval-free-p0-measures.md) |
| 関連 | [NC13](../../_features/_completed/NC13-tensor-simd-parallel-and-gpu-kernels.md)（`Gpu.matmul`・`matmul_relaxed` のデバイスの経路と `benchmarks/run-gpu-ops.mjs`）, [F09](../../_features/_completed/F09-gpu-float-runtime.md)（`*_on` への付け替えと `Gpu.Auto`） |
| 親 | [PW01](../PW01-wave1-approval-free-p0-measures.md) |
| 状態 | done |
| 起票 | 2026-12-14（性能改善計画（改訂 2）の独立検証に基づく起票。HEAD `81f331fe`）。2026-12-15 に、独立したレビュアーのレビューと、それに基づく修正を受けた |
| 承認 | 不要（文書化された挙動に戻し、コールドビルドと一致させる。PB36 が約束した「縮小解析と全量解析で生成 IR が 1 バイトも変わらない」の回復で、言語の意味・公開 ABI・内部表現を変えない。ウォームキャッシュのビルドの出力が変わる判断を D6 に記録する） |
| 改善する劣位 | std 要約（PB36、`<cache>/frontend/std-*.tzs`）を使うウォームキャッシュのビルドでは、`Gpu.matmul`・`Gpu.matmul_relaxed` の呼び出しが `matmul_on` へ付け替えられず、どのデバイスでも CPU 参照（単一スレッド）で動く。1024² `f32` の `matmul_relaxed` は 81.92 ms【公開値】で、同じプログラムを `--no-cache` でビルドすると Vulkan で 7.3〜12.1 ms【実測。高負荷下】、PB36 以前の公開値は 7.65〜9.00 ms。CPU 並列の `Linalg` `f32`（10.62 ms）にも劣る。同じソースからウォームでは 120,824 B、`--no-cache` では 138,312 B の別の実行ファイルができる（ビルドの再現性の欠陥） |
| 手本にする既存実装 | 条件付きの保持: `src/package_summary.rs:1994-1999`（`List.try_item`・`HashMap.__try_at`）、常に残す集合: `is_std_pinned`（`src/package_summary.rs:1365-1421`）。キャッシュあり・なしのビルドの比較: `tests/package_summary.rs` の `build_run_and_test_reuse_the_dependency_summary`（`:966`）と `Scratch::run`。ビルド IR の比較: `tests/frontend_cache.mjs:458-505`（spy clang）。WebAssembly の import の検査: `tests/gpu_ops.mjs:461-486` |
| 主な影響ファイル | `src/package_summary.rs`, `src/gpu_devices.rs`, `src/lib.rs`（縮小解析を受け入れたときの段）, `std/Gpu.tz`（doc コメントとコメントだけ）, `src/check.rs`（コメントだけ）, `src/llvm_gpu.rs`（コメントだけ）, `tests/package_summary.rs`, `tests/fixtures/gpu_device_forms/Main.tz`（新規）, `tests/frontend_cache.mjs`, `tests/gpu_ops.mjs`, `benchmarks/run-gpu-ops.mjs`, `docs/architecture/03-frontend-and-types.md`（生成物の docs/architecture.md は PW01 の締めくくりで作り直す。監査で漏れが見つかった箇所は実装時に足す） |
| 計測対象 | `benchmarks/run-gpu-ops.mjs` の `gpu-matmul-f32-512`・`gpu-matmul-f32-1024`（`vulkan-warm`・`vulkan-roundtrip`・`auto`・`linalg-matmul-parallel`）の中央値（9 サンプル）を、std 要約のあるキャッシュでビルドして測る。GPU のフィクスチャのキャッシュなし・コールド・ウォームの成果物のバイト数と一致。`Gpu` を名指すフィクスチャの `check` の `total_ms`（std 要約のあるキャッシュで 9 回の中央値。PB36 の効果が残ること） |

## 実装者向け早見

- 範囲:
  - `src/package_summary.rs:1989-1993` の Gpu の保持リストに `matmul_on` を足す。リストは `src/gpu_devices.rs` の付け替えと 1 つの表で共有し、同じ漏れが起きないようにする。
  - キャッシュなし・コールド・ウォームの 3 通りのビルドで成果物が一致し、GPU の経路が残ることを確かめるビルド同値テストを、CI で走る Rust のテストに足す。ウォームは、`check` で std 要約だけを作ったキャッシュでの最初のビルドにする（同じ設定での 2 回目のビルドは、`-o` の出力先だけを変えても成果物のキャッシュに当たり、解析をしない）。
  - 縮小解析を受け入れたときだけ出る `TSUZURI_TIME_PASSES` の段を `src/lib.rs` に足し、ウォームのビルドがその経路を通ったことをテストで確かめる。
  - コンパイラが、利用者の書かない std 関数を名前で参照する箇所を監査する。
  - `Gpu.last_backend` の doc コメントと、付け替えの対象を古い一覧で書いたコメント（`std/Gpu.tz`・`src/check.rs`・`src/llvm_gpu.rs`）を直す（「ドキュメント」の節）。
  - 修正の後に `run-gpu-ops.mjs` で測り直す。`benchmarks/results.md:340` の注記は、その値で親 PW01 の締めくくりのコミットが外す。
- 最初に読む:
  1. `src/package_summary.rs:1982-1999`（`keep_named` と条件付きの保持）と `:1365-1421`（`is_std_pinned`）
  2. `src/gpu_devices.rs:164-214`（`retarget_calls`）と `:254-272`（`instances`）
  3. `std/Gpu.tz:224-311`（private の `*_on` と `last_backend`）
  4. `src/main.rs:4770-4808`（縮小解析を使うコマンド）と `src/lib.rs:889-1021`（std 要約の読み込みと縮小解析）
  5. `tests/package_summary.rs:2008-2092`・`:2212-2241` と `tests/frontend_cache.mjs:458-505`（PB36 の同値テスト）
- 進め方: Wave 1 の子チケット。Wave は 1 つのバッチトレイン PR で入る（AGENTS.md G70。子チケットごとに自己完結した 1 コミットと、親を閉じるコミット）。Wave 0 の親 PW00 が閉じるまで、`node scripts/repo-kb.mjs train` はこのチケットを選ばない。`docs/architecture/03-frontend-and-types.md` を PB46 と共有する（PR49 は `:94`、PB46 は `:595`）。両チケットが「主な影響ファイル」に挙げるので、`repo-kb train` は PB46 と PR49 を 1 つのレーンで順に進める。
- 健全性に関わる（保持の表の共有、`debug_assert!`、ビルド同値テストのウォームが縮小解析を通ること）ので、PR の前に独立したレビュアーのレビューを 1 回受ける（PW01 の設計）。
- ラベル: `ci:full`（キャッシュの変更。AGENTS.md の CI 節）。

## 目的

PB36 の std 要約が `Gpu.matmul_on` を落とすために、ウォームキャッシュのビルド・実行・テストで `Gpu.matmul`・`Gpu.matmul_relaxed` が CPU 参照に固定される退行を直す。文書（`docs/language/05-control-and-expressions.md:697-763`、生成後の `docs/language.md:4054-4120`）どおりの GPU の経路へ戻す。

- 1024² `f32` の `matmul_relaxed`: 81.92 → 約 7.6〜9.0 ms（約 9〜11 倍）【公開値に基づく見込み】。
- 同時に、コンパイラが利用者の書かない std 関数を参照する箇所を、1 つの表とビルド同値テストで守る。ウォームとコールドで同じソースから同じ成果物ができることを CI で確かめる。

## 着手条件と停止条件

### 着手条件

- Wave 0 の親 PW00 が閉じている。ベンチの計測条件の是正と再基準化の後に before を取る。
- 性能改善計画は、このチケットの「ビルド同値テストの設計」を Wave 0 に置いていた。起票時の PW00 はその設計を持たないので、このチケットの「設計」と「テスト計画」を使う。
- Vulkan のデバイスがある専用の計測機を使える（起票時の計測は Apple M1 Max・MoltenVK 1.4.2）。before を `target/perf/PR49-before` に保存している（実装手順 2）。

### 停止条件

- **S1**: `matmul_on` を保持しても、ウォームのビルドの成果物がキャッシュなしのビルドと一致しない。別の合成参照の漏れか、要約以外の差がある。原因を特定してから進め、同値テストの期待値を書き換えて通さない。
- **S2**: 監査で、Gpu 以外にも「利用者のソースに名前がなくても参照され、見つからないと黙って別の経路をとる」箇所が見つかった。
  - 保持の表に足して直るものは、このチケットで直し、フィクスチャを足す。直すと利用者に見える挙動（トラップ・結果のビット）が変わるものは、PR の説明と完了報告に列挙する。
  - 要約の形式やキーの変更が要るものは、止めて報告する。
- **S3**: 修正の後のウォームのビルドで、1024² の `vulkan-roundtrip` が PB36 以前の公開値（7.65〜9.00 ms）の 2 倍を超える。カーネルかランタイムに別の退行がある。計測を記録して報告する（専用機での判断で、CI の合否にはしない）。

## 現状と計測

### 原因

起票時の調査（2026-12-14、HEAD `81f331fe`）による。

1. `src/package_summary.rs:1989-1993` は、`saw_gpu_trigger` のときに `keep_named("Gpu", …)` で `request_on`・`init_on`・`map_on`・`map2_on`・`reduce_on` の 5 つだけを残す。`matmul_on` がない。
   - `git log -S matmul_on -- src/package_summary.rs` は空で、PB36（`6af722a9`、2026-12-12）から HEAD まで変わっていない。
   - `plan`（`:1722`）と `extend_dep_plan`（`:1784`）は、どちらも `solve_removed`（`:1904`）を通る。std 要約だけの縮小でも、依存パッケージの要約（PB20）との併用でも起きる。
2. `std/Gpu.tz:292` の `matmul_on` は private。`Gpu.matmul`（`:210`）は `_device` を使わずに `matmul_cpu` を呼び、`Gpu.matmul_relaxed`（`:221`）は `matmul` を呼ぶ。付け替えがなければ、デバイスによらず CPU 参照で動く。
3. `src/gpu_devices.rs:182` が `find("matmul_on")` で探し、`:194-195` で `matmul`・`matmul_relaxed` の付け替え先にする。
   - 見つからないと付け替えを黙って省く。エラーにはならない。
   - `request`・`request_on`・`init_on`・`map_on` のどれかが見つからないときは、全部の付け替えを黙って省く（`:172-179`）。
4. トリガー: `saw_gpu_trigger` は、利用者のソースに `Gpu`・`WebGpu`・`Vulkan`・`Cuda`・`Metal`・`Auto` の語があると立つ（`src/package_summary.rs:1743-1749`・`:1837-1843`・`:1867-1873`）。`:1423-1425` の注釈は「`Gpu.*_on` を残す」と書いており、仕組みは既にある。漏れているのはリストの 1 語だけである。
5. 影響するコマンド:
   - 縮小解析（`AnalysisReduction::Build`）を使うのは、`build` の `--emit exe`・`--emit wasm`（`--trap-mode return` なし）、`run`（`--trap-mode return` なし）、`test`（doc テストとカバレッジを除く）である（`src/main.rs:4792-4805`）。
   - 既定の契約のモード（`build` は `off`、`run`・`test`・`check` は `check`。`src/main.rs:2131-2140`）では使う。`--contracts test`・`--contracts prove`、`--warn implicit-copy`・`untrusted-extern`・`unwrap`、`--report parallel`、権限の強制があるときは使わない（`src/main.rs:4774-4781`）。
   - 要約は、縮小解析を使える実行（`check` と上の `build`・`run`・`test`）が、要約のないまま全量解析を通したときに書く（`src/lib.rs:1023-1025`・`:1210-1222`。`check` は `AnalysisReduction::Check` で、`src/main.rs:4790-4791`）。成果物のキャッシュに当たらない次の実行が読む（`src/lib.rs:889-909`。`std-summary-plan` の段は `:998`）。
   - キーはコンパイラの識別子と std の入力のパスの並び（opt-in のモジュールを含む）だけで決まり（`std_summary_key`、`src/package_summary.rs:1354-1363`）、プロジェクトに依らない。同じ std の入力を使う別のプロジェクトの `check` やビルドでも温まる。
   - 同じプロジェクトを同じ設定でもう一度ビルドすると、成果物のキャッシュに当たり、解析をしない（`TSUZURI_TIME_PASSES` の段は `load`・`cache` だけ。起票後の確認で `examples/hello` について再現）。このビルドは要約を使わない。実行ファイルのキーは `-o` の出力先を含まない（含むのは macOS の `-g` のビルドと共有ライブラリだけ。`src/cache.rs:889-905`）ので、出力先だけを変えても同じである。
6. 影響しないもの: 空のキャッシュでの最初のビルド、`--no-cache`、`TSUZURI_CACHE_DIR=`、`--emit llvm`・`--emit object` などの他の出力（`AnalysisReduction::None`）、`--trap-mode return`。とくに `--emit llvm` は要約を使わないので、この不具合を見せない。

### 計測

条件: Apple M1 Max（10 コア、64 GiB）、macOS 27.2、MoltenVK 1.4.2、`target/release/tsuzuri`（`2026.12.14+stable.1`、HEAD `81f331fe`）、`-O3`。

- 時間の値は、複数の計測が同時に走る高負荷下（負荷平均 10〜44）で、変種を交互に 6 往復して取った。絶対値は暫定で、アイドル状態の計測機で取り直す。
- サイズはバイト単位で決まる。

| 条件 | 1024² `matmul_relaxed` の 1 回 | 実行ファイル | 根拠 |
| --- | --- | --- | --- |
| ウォーム（`TSUZURI_TIME_PASSES=1` に `std-summary-plan` が出るビルド） | 84.6〜87.9 ms（CPU 参照） | 120,824 B | 実測（高負荷下） |
| `--no-cache` | 1 回目 142 ms（パイプラインの作成を含む）、2〜6 回目 7.3〜12.1 ms（Vulkan） | 138,312 B | 実測（高負荷下） |
| `benchmarks/results.md:340` の注記（`658dafb6` 時点） | 81.92 ms（512² は 9.22 ms）。CPU 参照 | ― | 公開値 |
| PB36 以前: `docs/benchmarks-data/metrics.json` の run `v2026-12-clean-core`（2026-12-11） | `vulkan-warm` 8.059・`vulkan-roundtrip` 7.650・`auto` 7.649 ms（`linalg-matmul-parallel` 18.182 ms） | ― | 公開値 |
| PB36 以前: `docs/benchmarks.md:281`（2026-12-11 の再計測 `3fe7d852`。PB36 より前） | Vulkan 常駐 8.319・往復 9.002・`Gpu.Auto` 8.571 ms（`Linalg.matmul_parallel` 17.652 ms） | ― | 公開値 |
| 比較: CPU 並列の `Linalg` `f32`（`benchmarks/results.md:337`） | 10.62 ms | ― | 公開値 |

再現の手順（起票時のプログラムは `run-gpu-ops.mjs` の 1024² の部分を切り出したもの。実装では手順 1 のフィクスチャを使う）:

```sh
S=target/scratch/PR49; mkdir -p $S/cache
export TSUZURI_CACHE_DIR=$PWD/$S/cache
target/release/tsuzuri check <dir> --no-server                        # 要約だけを書く（成果物の項目は作らない）
TSUZURI_TIME_PASSES=1 target/release/tsuzuri build <dir> -O3 -o $S/warm 2>&1 | grep -c '"name":"std-summary-plan"'   # 1
target/release/tsuzuri build <dir> -O3 --no-cache -o $S/nocache
stat -f %z $S/warm $S/nocache                                         # 起票時: 120,824 / 138,312
```

- 要約を書く `check` を `build` に替えない。同じプロジェクトを同じ設定でビルドし直すと、`-o` の出力先が違っても 2 回目は成果物のキャッシュに当たって解析をしないので、`std-summary-plan` は出ず（`grep -c` は 0）、成果物は 1 回目と同じになる。

### 期待効果

- 1024² `matmul_relaxed`（Vulkan、ウォームキャッシュ）: 81.92 → 約 7.6〜9.0 ms（約 9〜11 倍）【公開値に基づく見込み】。根拠は PB36 以前の既存カーネルの公開値（上の表）。
- CPU 並列の `Linalg` `f32`（10.62 ms）との比は約 1.2〜1.4 倍。100 倍級の改善ではない。カーネル自体の改善は PR51 が扱う。
- 512²: CPU 参照の 9.22 ms → Vulkan で 1.48〜1.64 ms【公開値】。
- `Gpu.Auto`: 1024² は文書の規則どおり Vulkan へ出す（`auto` 7.649 ms【公開値】）。
- WebGpu（native の wgpu-native と、`--wasm-feature webgpu` の wasm32）でも、ウォームのビルドの `matmul_relaxed` が GPU に戻る【未計測】。
- 実行ファイル: GPU を使うプログラムでは、カーネルと実行時の経路が戻るので大きくなる（起票時のプログラムで 120,824 → 138,312 B）。GPU を名指さないプログラムは変わらない。
- フロントエンドの時間: `Gpu` を名指すプログラムだけ、`matmul_on` とその本体から届く関数の検査が残る【未計測。無視できる見込み】。手順 2・6 で、GPU のフィクスチャの `check` の `total_ms` を修正の前後で記録する。

### 既存のテストが漏れを見逃した理由

- `tests/package_summary.rs:2008-2092`（`std_summary_matches_full_check_and_kg_across_examples_and_fixtures`）は、`check` の診断と KG だけを比べる。`check` は付け替えをしない。フィクスチャの `tests/fixtures/gpu_surface` は `Gpu.CpuReference` だけを使う。
- `tests/frontend_cache.mjs:458-505` は、`examples/hello`（native `-O0`・`-O3`、wasm32 `-O0`）と `examples/polymorphism`（native `-O0`）のビルド IR を spy clang で比べる。しかし `Gpu.*_on` を使うフィクスチャがなく、この Node スイートは CI で走らない（README の手動のコマンドだけ）。
- `tests/package_summary.rs:2236-2237`（`pb36_std_summary_preserves_list_postfix_optional_index`）は `--emit llvm` の IR を比べる。`--emit llvm` は縮小解析を使わない（`src/main.rs:4790-4807`）ので、この比較は要約の経路を通らない。
- `tests/gpu.rs:943-960` は `analyze` の全量解析で `@tsuzuri_gpu_run_matmul(` を確かめるので、要約の経路を通らない。
- PB36 のテストは、縮小解析を `std-summary-plan` の段で確かめる。この段は計画を作った時点で出る（`src/lib.rs:998`）ので、縮小解析が全量解析へ戻った場合（`StdReduced::Fallback`、`:1574`・`:1648`）にも出る。同じ名前の段は合算される（`crates/tsuzuri-diagnostics/src/timings.rs:38-46`）ので、`parse` の数でも区別できない。
- GPU の Node スイート（`tests/gpu_ops.mjs` など）は CI で走らず、既定のキャッシュを使う。
- `benchmarks/run-gpu-ops.mjs:214` も既定のキャッシュでビルドし、どのバックエンドが動いたかを確かめない。そのため、CPU 参照の時間を Vulkan の行として記録できてしまう。

### 計画の初版からの訂正（実装に関わるもの）

- 初版の効果「約 3.5 ms（23 倍）」には出典がなかった。既存カーネルの公開値から、約 7.6〜9.0 ms（約 9〜11 倍）とした。
- 初版の回避策「`Gpu` か CPU 以外のバックエンドを名指したときだけ `*_on` を残す」は既存の仕組み（`saw_gpu_trigger`）で、直すのはリストの 1 語である。
- 初版の「残存懸念ゼロ」は誤り。ウォームのビルドの挙動が文書どおりに変わる（「変えてはいけない意味」と決定事項 D6）。

## 変えてはいけない意味

- PB36 の不変条件: 縮小解析（std 要約）と全量解析で、診断・警告・LLVM IR・知識グラフが 1 バイトも変わらない（`docs/architecture/03-frontend-and-types.md:94`）。成果物の一致はその帰結で、本チケットのビルド同値テストで確かめる。修正は縮小解析の出力を全量解析に合わせるもので、全量解析の出力は変えない。
- `TSUZURI_TIME_PASSES` を付けないビルドの出力。設計 3 で足す段は、`TSUZURI_TIME_PASSES=1` の報告にだけ現れる。
- `Gpu` の文書化された契約（`docs/language/05-control-and-expressions.md:697-763`）:
  - 明示的な WebGpu・Vulkan のデバイスで、カーネルのない厳密な呼び出しは、理由を出してトラップする。CPU 参照や緩い意味へ黙って切り替えない（`:730`・`:747`）。
  - CPU 参照へ戻ってよいのは `Gpu.Auto` だけ（`:756-763`）。
- `Gpu` を名指さないプログラムの std 要約の効果と出力。保持の集合が増えるのは `saw_gpu_trigger` が立つときだけである。
- 要約の形式とキー（`STD_SUMMARY_FORMAT`、`std_summary_key`）。保持の表は要約を読む側（`solve_removed`）で使うので、形式を変えずに直る。
- 生成 IR の決定性。

## 仕様

### 前提とする他チケットのインターフェース

- PB36: `StdSummary::plan`（`src/package_summary.rs:1722`）・`extend_dep_plan`（`:1784`）・`solve_removed`（`:1904`）、`keep_named`（`:1982-1988`）、`is_std_pinned`（`:1365-1421`）、`run_std_reduced`（`src/lib.rs:1513-1651`）、`TSUZURI_TIME_PASSES` の `std-summary-plan` の段（`src/lib.rs:998`）。
- F09・NC13: `gpu_devices::retarget_calls`（`src/gpu_devices.rs:164-214`）と `instances`（`:254-272`）、`std/Gpu.tz` の private の `*_on`（`:224-298`）。
- PW00（子の PX05）: 再基準化したベンチの計測条件（std とランタイムのキャッシュは温め、プロジェクトはコールド）と、その条件を作る共有の関数（`benchmarks/tsuzuri-cache.mjs` の `primeStdCache`。名前は PX05 の実装に従う）、計測のメタデータの記録先。

### 後続に提供するインターフェース

- `src/gpu_devices.rs` の、デバイス対応の std 関数の 1 つの表（名前の例: `DEVICE_FORMS`）。
  - 1 行は、付け替え先の `*_on`、それを使う公開の名前（`init`・`init_relaxed`・…・`matmul_relaxed`）、厳密か緩いか、`DeviceOp` を持つ。`request_on` も表に入れる。
  - `retarget_calls`・`instances`・`StdSummary` の Gpu の保持は、この表から作る。
- ビルド同値テストの補助（Rust）: フィクスチャを、キャッシュなし・コールド・ウォームの 3 通りでビルドし、成果物の一致と、ウォームが縮小解析を通ったこと（設計 3 で足す段）を確かめる。ウォームは、空のキャッシュで `check` を走らせて std 要約だけを作り、そのキャッシュでの最初のビルドとする。後のチケットが、コンパイラの合成する std 参照を足すときに、フィクスチャを 1 つ足すだけで使える。
- `TSUZURI_TIME_PASSES` の段 `std-summary-reduced`（名前は例）: 縮小解析の結果を全量解析の代わりとして受け入れた実行にだけ出る。縮小解析を確かめるテストは、`std-summary-plan` ではなくこの段を見る。
- PR51 の前提: ウォームキャッシュのビルドで `Gpu.matmul`・`matmul_relaxed` が `matmul_on` へ付け替えられ、GPU のカーネルに届く。

## 設計

### 1. 1 つの表

- `src/gpu_devices.rs` に、デバイス対応の std 関数の表を `&'static` の定数で置く。
- `retarget_calls` の配列（`:185-196`）と `instances` の `match`（`:262-269`）は、この表から作る。付け替えの結果は関数の番号の `BTreeMap` に入るので、表の順序は生成 IR に影響しない。
- `solve_removed` の Gpu の保持（`src/package_summary.rs:1989-1993`）は、表の付け替え先の名前をすべて `keep_named("Gpu", …)` する。これで `matmul_on` が入る。
- 付け替えの検査: 公開の名前の関数があるのに、付け替え先の `*_on` が見つからないときは、黙って省かずに不変条件の違反として扱う（`debug_assert!`）。全量解析では両方が必ずあるので、これが成り立たないのは縮小解析の保持の漏れだけである。dev のビルドで走るテストが、同じ種類の漏れを検出する。

### 2. 表と `std/Gpu.tz` の一致

- `src/gpu_devices.rs` の単体テストで、`std/Gpu.tz` の本文（`include_str!("../std/Gpu.tz")` か、埋め込みの std を読む既存の関数）から `private def <name>_on` を列挙する。その集合が表の付け替え先の集合と等しいことを確かめる。
- 表の公開の名前が `std/Gpu.tz` の `def <name>` にあることも確かめる。
- 将来 `*_on` を足して表に足し忘れると、このテストが落ちる。

### 3. ビルド同値テスト（CI で走る Rust のテスト）

- 新しいフィクスチャ `tests/fixtures/gpu_device_forms/Main.tz`:
  - `Gpu.Vulkan`・`Gpu.WebGpu`・`Gpu.Auto` を名指す。表のすべての公開の名前（`init`・`map`・`map2`・`reduce`・`matmul` と各 `_relaxed`）を呼ぶ。
  - GPU のない機械でも動くようにする。`Gpu.request` が `Unavailable` のときの分岐はプログラムに書く。`Gpu.Auto` のデバイスは常に作れる。
  - 出力は整数の厳密な結果のチェックサムだけにする。緩い呼び出しの結果は出力しない（実行ごとの一致を約束しないため。`docs/language/05-control-and-expressions.md:722`）。
  - native 用の `main` と、wasm32 用の `export def` を持つ。`tests/gpu_ops.mjs` の `CORE_PROGRAM`（`:38`）と `:462-474` の WebGpu のプログラムが書き方の手本になる。
  - `tests/parallel_frontend.mjs`（`targets.yml`）は、すべてのフィクスチャを `check` してスレッド数ごとの出力を比べる。このフィクスチャもそこに入るので、診断を出さないプログラムにする。
- 縮小解析を受け入れたことを示す段: `run_std_reduced` が要約の結果を受け入れた分岐（`src/lib.rs:1628-1638` の `Some(outcome)`）で、段 `std-summary-reduced`（名前は例）を記録する。時間は 0 に近くてよく、段があるかだけを使う。`std-summary-plan` は縮小解析が全量解析へ戻った場合にも出る（「既存のテストが漏れを見逃した理由」）ので、それだけではウォームが縮小解析を通ったことを示せない。
- ビルド: 構成（wasm32 `--wasm-feature webgpu` の `-O0`・`-O3`、native の `-O0`）ごとに新しいキャッシュを使い、同じフィクスチャを 3 通りでビルドする。どのコマンドにも `--no-server` を付ける。
  - (a) キャッシュなし: `TSUZURI_CACHE_DIR=`。
  - (b) コールド: 空のキャッシュ B での最初のビルド。全量解析で std 要約と成果物の項目を書く（`std-summary-record` の段がある）。
  - (c) ウォーム: 空のキャッシュ C で `tsuzuri check` を走らせて std 要約だけを作り（成果物の項目は作らない）、C での最初のビルドを (c) とする（`tests/frontend_cache.mjs:463-466` と同じ手順）。
  - 同じキャッシュで同じプロジェクトを同じ設定でもう一度ビルドすると、`-o` の出力先が違っても成果物のキャッシュに当たって解析をしない（`TSUZURI_TIME_PASSES` の段は `load`・`cache` だけ）ので、これを (c) にしない。
- 確かめること:
  - wasm32 `--wasm-feature webgpu` の `-O0` と `-O3`: 3 つの `.wasm` がバイト単位で一致し、import に `tsuzuri_gpu.run_matmul` がある（バイト列に `run_matmul` がある）。
  - native の実行ファイル `-O0`: 3 通りとも `TSUZURI_CODEGEN_UNITS=single` を付け、出力のファイル名を揃えて別のディレクトリに出す。3 つがバイト単位で一致し、実行の結果（終了コードと標準出力）も一致する。起票後の確認では、`examples/hello` の native `-O0` でこの 3 通りがバイト単位で一致した。
  - (c) の `TSUZURI_TIME_PASSES=1` に `std-summary-plan` と `std-summary-reduced` があり、`std-summary-record` がない（縮小解析を受け入れたことの確認）。std の入力の並びが `check` とビルドで違ってキーが変わり、(c) が要約を読まない場合も、ここで落ちる。
  - 修正の前にこのテストが落ちることを確かめてから修正する（手順 1。段は先に足す）。落ち方は、wasm の import に `run_matmul` がない、または成果物が一致しない、のどちらかで、(c) の段の確認は通る。
- native のバイト一致が、要約と関係のない理由（署名・ユニットの分割など）で成り立たないときは、その理由を記録する。そのうえで native は、spy clang で clang へ渡す IR を比べる形（`tests/frontend_cache.mjs:458-505` と同じ）に替える。wasm のバイト一致は必ず残す。
- 既存の PB36 の `check`・KG の同値テストのプロジェクトの一覧（`tests/package_summary.rs:2015-2032`）に、同じフィクスチャを足す。
- 手元のスイート: `tests/frontend_cache.mjs` の §13（`:458-505`）にも GPU のフィクスチャを足す。CI では走らないが、README の手動の検証で使う。

### 4. 合成する std 参照の監査

- 対象: コンパイラが、利用者の書かない std 関数を名前で参照する箇所。
  - 条件付きの保持: Gpu の `*_on`（この修正）、`List.try_item`・`HashMap.__try_at`（`src/package_summary.rs:1994-1999`。`0?@[xs]` のような省略可能な添字（`has_opt_index_syntax`、`:1778`）か `HashMap` の語があるとき）。
  - 常に残す集合: `is_std_pinned`（`:1365-1421`）。`exceptions`・`derive`・`checker_expr`・`control`・`polymorph/classes`・`anonymous_union` の各パスが合成する呼び出しを持つ。
  - 付け替え: Edition 2027 の借用 API の付け替え（`crate::check::BORROWING_APIS`。`src/package_summary.rs:1929-1967` と `:1698` が扱う）。
- 方法: `src/` で、std 関数を名前で探す箇所を検索する。たとえば `ModuleOrigin::Std` と関数名の比較、`std_gpu_function` のような検索、`function.module == "<Module>" && function.name == "<name>"` がそれに当たる。各箇所について、次の 2 点を表にする。
  - (a) 利用者のソースにその名前が書かれていなくても参照されるか。
  - (b) 見つからないときに、エラーになるか、黙って別の経路をとるか。エラーなら PB36 は全量解析へ戻るので安全側である。
  - 危険なのは (a) かつ「黙って別の経路」の組み合わせで、Gpu の付け替えがそれに当たる。
- 結果: (a) の各箇所が、保持の表か `is_std_pinned` に入っていることを確かめる。入っていなければ足し、ビルド同値テストのフィクスチャを 1 つ足す。Gpu 以外の漏れの扱いは停止条件 S2 に従う。
- `pb36_std_summary_preserves_list_postfix_optional_index`（`tests/package_summary.rs:2212-2241`）の IR の比較は `--emit llvm` で、要約を通らない。ビルド同値テストの補助に移し、`List.try_item`・`HashMap.__try_at` の経路を成果物の一致で確かめる。

### 5. 計測の保護

- `benchmarks/run-gpu-ops.mjs`:
  - Vulkan の最初の行列積（`:150` の `_w0`）の直後に `Gpu.last_backend ()` が `Gpu.Vulkan` であることを確かめ、そうでなければ失敗させる。CPU 参照の時間を Vulkan の行に記録しないためである。`has_vk` が偽のときは今までどおり Vulkan の行を飛ばす。
  - `auto` の行は、計測の後に選ばれたバックエンドを出力する。
  - ビルドのキャッシュの条件を PW00 の条件に合わせる。計測専用のキャッシュを PX05 の `primeStdCache` で温め（std 要約とランタイム）、測るプログラムはそのキャッシュでの最初のビルドにする（プロジェクトはコールド）。そのビルドの `TSUZURI_TIME_PASSES=1` の報告に `std-summary-reduced` がなければ失敗させる。
- `tests/gpu_ops.mjs`: scratch の `TSUZURI_CACHE_DIR` を使い、最初に `check` で std 要約を作ってから各プログラムをビルドする。どのビルドもウォームの経路を通るので、実デバイスでの E2E が利用者の既定の状態（ウォーム）を確かめる。

## 実装手順

1. **変更**: `src/lib.rs`、`tests/fixtures/gpu_device_forms/Main.tz`（新規）、`tests/package_summary.rs`。**内容**: 設計 3 の段（`std-summary-reduced`）と、フィクスチャとビルド同値テストを足し、修正の前のまま落ちることを確かめる（テストを先に書く）。PB36 の `check`・KG の一覧にもフィクスチャを足す。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_tooling package_summary::` で、新しいテストだけが落ちること。落ちた理由が `run_matmul` の欠落か成果物の不一致で、(c) の段の確認（`std-summary-reduced` がある）は通っていること。
2. **変更**: なし（before の計測）。**内容**: 修正の前のリリースビルドで、要約のあるキャッシュを使って before を取る。`run-gpu-ops.mjs` は実行ごとに新しい一時ディレクトリでビルドする（`:208`）ので、同じ `TSUZURI_CACHE_DIR` で 2 回走らせると、2 回目は成果物のキャッシュに当たらず、1 回目が書いた要約を読む。**確認**:

   ```sh
   node scripts/slot.mjs -- cargo build --release --locked
   export TSUZURI_CACHE_DIR=$PWD/target/scratch/PR49/cache
   node benchmarks/run-gpu-ops.mjs target/release/tsuzuri --runs 1                                   # 1 回目: 全量解析で要約を書く（このビルドは GPU の経路）
   node benchmarks/run-gpu-ops.mjs target/release/tsuzuri --runs 9 --metrics target/perf/PR49-before  # 2 回目: 要約を読む（退行を再現）
   ```

   2 回目の `gpu-matmul-f32-1024` の `vulkan-roundtrip` が CPU 参照の時間（数十 ms）であること。あわせて `check` の時間を取る。同じキャッシュで `target/release/tsuzuri check tests/fixtures/gpu_device_forms --no-server` を 1 回走らせ（std の入力の並びが違って要約がなければ、ここで書く）、続けて `TSUZURI_TIME_PASSES=1` で 9 回走らせて `total_ms` の中央値を記録する（速度の閾値にはしない）。
3. **変更**: `src/gpu_devices.rs`、`src/package_summary.rs`、`std/Gpu.tz`（doc コメントとコメントだけ）、`src/check.rs`・`src/llvm_gpu.rs`（コメントだけ）。**内容**: 設計 1（表と `matmul_on` の保持と `debug_assert!`）と設計 2（`std/Gpu.tz` との一致の単体テスト）。設計 2 で `std/Gpu.tz` を読むので、「ドキュメント」の節の doc コメントとコメントもこの手順で直す。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --lib gpu_devices::` と、手順 1 のテストが通ること。`node scripts/slot.mjs -- cargo nextest run --locked --test suite_codegen gpu::` と `gpu_vulkan_lowering::` が通ること。`node scripts/slot.mjs -- cargo build` の後に `target/debug/tsuzuri test --doc std -O0` が通ること（std の doc の例は、CI では `targets.yml` の Documentation examples でだけ走る）。
4. **変更**: `tests/package_summary.rs` と、監査で見つかった箇所。**内容**: 設計 4 の監査。表をこのチケットの「実装と検証」の節に書く。`pb36_std_summary_preserves_list_postfix_optional_index` の比較を、成果物の一致へ移す。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_tooling package_summary::`。
5. **変更**: `tests/frontend_cache.mjs`、`tests/gpu_ops.mjs`、`benchmarks/run-gpu-ops.mjs`。**内容**: 設計 3 の手元のスイートと、設計 5 の計測の保護。**確認**: `node scripts/slot.mjs -- cargo build` の後に `node tests/frontend_cache.mjs target/debug/tsuzuri`。Vulkan のある専用機で `node tests/gpu_ops.mjs target/debug/tsuzuri` と `node tests/gpu_vulkan_language.mjs target/debug/tsuzuri`。
6. **変更**: なし（after の計測）。**内容**: 修正後のリリースビルドで after を取り、比べる。手順 5 の後の `run-gpu-ops.mjs` は計測専用のキャッシュを自分で温め、縮小解析を通ったことを確かめるので、1 回だけ走らせる。`check` の時間は手順 2 と同じ手順で、新しいキャッシュ（`rm -rf target/scratch/PR49/cache` の後）で取る。**確認**:

   ```sh
   node scripts/slot.mjs -- cargo build --release --locked
   node benchmarks/run-gpu-ops.mjs target/release/tsuzuri --runs 9 --metrics target/perf/PR49-after
   node benchmarks/metrics.mjs report target/perf/PR49-after --baseline target/perf/PR49-before
   ```

   `vulkan-roundtrip`・`vulkan-warm`・`auto` が、PB36 以前の公開値（7.65〜9.00 ms）と同じ桁であること。
7. **変更**: `docs/architecture/03-frontend-and-types.md`。**内容**: 「ドキュメント」の節の、このチケットのコミットで直す部分。章の原稿だけを直し、`docs/architecture.md` の再生成と `node scripts/gen-docs.mjs --check` は PW01 の締めくくりのコミットで行う（AGENTS.md の G70 の 2）。計測の値と条件は「実装と検証」の節に書き、親 PW01 に渡す。**確認**: `git diff docs/architecture/03-frontend-and-types.md` が `:94` の段落だけを変えていること。
8. **変更**: このチケット。**内容**: 完了の前の検証と記録。独立したレビュアーのレビュー（保持の表と付け替えの共有、`debug_assert!`、ビルド同値テストのウォームが縮小解析を通ること）を受け、T2 を通す。状態を `done` にして、`git mv` で `_perfs/_completed/` へ移す（G70 の 2。台帳とほかのチケットからのリンクは PW01 の締めくくりで直す）。作業用の `target/scratch/PR49/` を消す。**確認**: `node scripts/slot.mjs -- cargo clippy --workspace --all-targets -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --workspace`、`rm -rf target/scratch/PR49`。`node scripts/check-pr-ready.mjs` と `node scripts/gen-docs.mjs --check` は、PW01 の締めくくりの後の統合したブランチで通す（このコミットは生成物を作り直さないので、生成物の検査はここでは落ちる）。

## テスト計画

- CI（Rust）:
  - ビルド同値テスト（設計 3）。wasm32 `-O0`・`-O3` と native `-O0` で、キャッシュなし・コールド・ウォームの成果物が一致し、GPU の経路（`run_matmul` の import）が残る。ウォームは `check` で要約だけを作ったキャッシュでの最初のビルドで、縮小解析を受け入れたこと（`std-summary-reduced`）を確かめる。
  - 表と `std/Gpu.tz` の一致の単体テスト（設計 2）。
  - PB36 の `check`・KG の同値テストに GPU のフィクスチャを足す。
  - `List.try_item`・`HashMap.__try_at` の経路を成果物の一致で確かめる（設計 4）。
- 専用機（Vulkan のある機械。CI では走らない）:
  - `tests/gpu_ops.mjs` と `tests/gpu_vulkan_language.mjs` を、ウォームのキャッシュで走らせる。期待値は文書の契約から作り、CPU 参照の結果と照合する。
  - ウォームのビルドで `Gpu.matmul_relaxed` が Vulkan で動くこと（`Gpu.last_backend ()`）。
- GPU のない CI では、実行時の違いは見えない。`Gpu.Auto` は CPU 参照で動き、`Gpu.last_backend ()` も `CpuReference` のままだからである。そのため CI では成果物の一致で確かめる。
- 速度の合否は CI に入れない（AGENTS.md）。

## ドキュメント

- 計測の公開: `benchmarks/results.md` と `docs/benchmarks.md` は、親 PW01 の締めくくりのコミットが Wave 1 の after の計測で更新する（AGENTS.md G70）。このチケットは、自分の before／after と計測の条件（日付・計測機・コミット・コンパイラの版・MoltenVK の版・生データの保存先）を「実装と検証」の節に書き、親に次の 2 点を渡す。
  - `benchmarks/results.md`: §8.3 の注記（`:340`）を外し、再計測した `Gpu.matmul_relaxed` の 512²・1024²（Vulkan と `Gpu.Auto`）の行と計測の条件を書く。
  - `docs/benchmarks.md`: GPU の項（`:279-282`）を after の計測で更新し、PB36（`6af722a9`）から PR49 までのウォームのビルドが CPU 参照で動いていたことを 1 行で書く。
- `docs/architecture/03-frontend-and-types.md:94`（PB36 の段落）に、次の 3 点を書く。このチケットのコミットで直す。
  - Gpu の保持が `src/gpu_devices.rs` と共有の表から作られること。
  - 縮小解析と全量解析の一致を、要約を通るビルド（exe・wasm）の成果物で確かめていること。`--emit llvm` は要約を使わない。ウォームのビルドは、`check` で要約だけを作ったキャッシュでの最初のビルドで確かめる（同じ設定のビルドのやり直しは成果物のキャッシュに当たる）。
  - `TSUZURI_TIME_PASSES` の段: 要約が見つかった実行の `std-summary-plan`、縮小解析を受け入れた実行だけの `std-summary-reduced`、要約を記録した実行の `std-summary-record`。
- この章の原稿は PB46 も直す（`:595`）。両チケットが「主な影響ファイル」に挙げるので、`repo-kb train` は PB46 と PR49 を 1 つのレーンで順に進める。直す段落は離れている。
- 生成物の `docs/architecture.md` は、PW01 の締めくくりのコミットが `node scripts/gen-docs.mjs` で 1 回だけ作り直す（AGENTS.md の G70 の 2）。このチケットのコミットでは作り直さず、直接編集もしない。
- std の doc コメントとコメント（このチケットのコミットで直す。手順 3）:
  - `std/Gpu.tz:300-302`（`last_backend` の doc コメント）: 「the most recent `Gpu.init` or `Gpu.map` call (relaxed or not)」を、`Gpu.init`・`Gpu.map`・`Gpu.map2`・`Gpu.reduce`・`Gpu.matmul`（と各 `_relaxed`）の呼び出しに直す。`map2_on`・`reduce_on`・`matmul_on` も `Gpu.__select_op` でバックエンドを記録する（`std/Gpu.tz:277`・`:285`・`:295`、`src/llvm_gpu.rs:273` の `@tz.gpu.last` への書き込み）。doc コメントは編集器の補完に出る（`src/lsp.rs:3082`）。例のコード（doc テスト）は変えない。設計 5 と受け入れ条件は、行列積の後の `Gpu.last_backend ()` を使う。
  - `std/Gpu.tz:224-226`: private の `*_on` が置き換える公開の関数を `request`・`init`・`map`・`init_relaxed`・`map_relaxed` だけと書いている。`map2`・`reduce`・`matmul` と各 `_relaxed` を足すか、設計 1 の表を指す文にする。
  - `src/check.rs:2636-2637`（`GpuLast`）と `src/llvm_gpu.rs:12-13`（`LAST`）: タグを書くのは `Gpu.__select` だけと書いている。`Gpu.__select_op` も書く、に直す。
  - `src/llvm_gpu.rs:40`（`emit` の doc コメント）: 定義する組み込みの一覧に、`:72-79` の分岐が定義する `Gpu.__select_op`、NC13 の `__run_map2`・`__run_reduce`・`__run_matmul`、surface の組み込みがない。一覧に足す。
  - 言語の文書（`docs/language/05-control-and-expressions.md:763`、生成後の `docs/language.md:4120`）と Tsuzuri-Reference（`docs/stdlib/numeric/gpu.md:76`）は、`last_backend` を正しく書いているので変えない。
- 言語の文書（`docs/language/*.md`）と Tsuzuri-Reference: 挙動が文書どおりに戻るだけなので変えない。PR の説明にそう書く。
- 互換性の注記: PR の説明に、ウォームキャッシュのビルドで挙動が文書どおりに戻る 3 点（決定事項 D6）を書く。`vsc/CHANGELOG.md` はこのチケットのコミットでは変えない。3 点を完了の記録に書き、PW01 の締めくくりで次のリリースの項目として引き継ぐ。

## 受け入れ条件

- [x] `src/package_summary.rs` の Gpu の保持が `matmul_on` を含む。保持は `src/gpu_devices.rs` の 1 つの表から作られ、`retarget_calls`・`instances` も同じ表を使う。
- [x] 公開の名前があるのに付け替え先が見つからない場合を、`debug_assert!` が検出する。
- [x] 表と `std/Gpu.tz` の `private def *_on`・公開の名前の一致を確かめる単体テストがあり、通る。
- [x] GPU のフィクスチャのビルド同値テストが CI の Rust のテスト（`suite_tooling`）にある。修正の前（手順 1 で段だけを足した状態）で落ち、修正後に通る。
  - wasm32 `--wasm-feature webgpu` の `-O0`・`-O3` で、3 通りの `.wasm` がバイト単位で一致し、`tsuzuri_gpu.run_matmul` を import する。
  - native `-O0` の 3 通りが一致する（または、記録した理由により、spy clang の IR が一致する）。
  - ウォーム（`check` で要約だけを作ったキャッシュでの最初のビルド）の報告に `std-summary-plan` と `std-summary-reduced` があり、`std-summary-record` がない。
- [x] `TSUZURI_TIME_PASSES` の段 `std-summary-reduced`（名前は例）が、縮小解析を受け入れた実行にだけ出る。
- [x] PB36 の `check`・KG の同値テストの一覧に GPU のフィクスチャがある。
- [x] 監査の表（参照の箇所、利用者のソースに名前がなくても参照されるか、見つからないときの振る舞い、保持の手段、テスト）をこのチケットの「実装と検証」に記録した。漏れがあれば直し、フィクスチャを足した。
- [x] `pb36_std_summary_preserves_list_postfix_optional_index` の比較が、要約を通る成果物で行われる。
- [x] `benchmarks/run-gpu-ops.mjs` が Vulkan の行で `Gpu.last_backend ()` を確かめ、PX05 の条件（std 要約とランタイムは温め、プロジェクトはコールド）でビルドして `std-summary-reduced` を確かめる。`tests/gpu_ops.mjs` がウォームのキャッシュで走る。
- [x] `std/Gpu.tz` の `last_backend` の doc コメントが `Gpu.map2`・`Gpu.reduce`・`Gpu.matmul`（と各 `_relaxed`）を含む。`std/Gpu.tz:224-226`・`src/check.rs:2636-2637`・`src/llvm_gpu.rs:12-13`・`:40` のコメントが、`Gpu.__select_op` と NC13 の組み込みを含む今の実装と一致する。`tsuzuri test --doc std -O0` が通る。
- [x] 専用機で、要約のあるキャッシュでのビルドの `gpu-matmul-f32-512`・`gpu-matmul-f32-1024` の before／after を `target/perf/PR49-before`・`target/perf/PR49-after` に保存した。`node benchmarks/metrics.mjs report target/perf/PR49-after --baseline target/perf/PR49-before` の表を完了報告に添えた。after の 1024² が CPU 参照の時間ではなく、PB36 以前の公開値（7.65〜9.00 ms）と同じ桁である。
- [x] GPU のフィクスチャの `check` の `total_ms` の中央値（std 要約のあるキャッシュ、修正の前後で各 9 回）を「実装と検証」に記録した（速度の閾値にはしない）。
- [x] `docs/architecture/03-frontend-and-types.md:94` を「ドキュメント」の節の 3 点で更新した。`docs/architecture.md` の再生成と `node scripts/gen-docs.mjs --check` は、統合したブランチで PW01 の締めくくりが行う。
- [x] 計測の値と条件を「実装と検証」の節に書いた。親 PW01 の締めくくりのコミットが、`benchmarks/results.md:340` の注記を外し、`docs/benchmarks.md` の GPU の項を更新できる形になっている。
- [x] PR の説明に、互換性の注記（D6 の 3 点）を書いた。`vsc/CHANGELOG.md` は変えず、3 点を完了の記録に書いた（Wave 1 PR 作成時に本文へ転記）。
- [x] 独立したレビュアーのレビュー（保持の表と付け替えの共有、`debug_assert!`、ビルド同値テストのウォームが縮小解析を通ること）を受けた。
- [x] T2 の検証（`cargo clippy --workspace --all-targets -- -D warnings`、`cargo nextest run --locked --workspace`）が通る。`node scripts/check-pr-ready.mjs` は統合したブランチで通る。ラベル `ci:full` を付けた（Wave 1 PR 作成時に付与）。

## 落とし穴

- **`--emit llvm` で確かめない。** 要約を使わない（`src/main.rs:4790-4807`）ので、修正の前でも GPU の経路が出る。
- **要約を読むのは、成果物のキャッシュに当たらない解析だけである。** 同じプロジェクトを同じ設定でもう一度ビルドすると、`-o` の出力先が違っても成果物のキャッシュに当たり、要約を読まない。逆に、std の入力の並びが同じなら、別のプログラムの `check` やビルドでも要約は温まる（キーはプロジェクトに依らない）。`run-gpu-ops.mjs` は実行ごとに新しい一時ディレクトリでビルドする（`:208`）ので、同じ `TSUZURI_CACHE_DIR` で 2 回走らせれば 2 回目が要約を読む。
- **`std-summary-plan` だけで縮小解析を確かめない。** この段は、縮小解析が全量解析へ戻った実行にも出る。テストとハーネスは `std-summary-reduced` を見る。
- **計測のキャッシュの条件。** 今の `run-gpu-ops.mjs` は既定のキャッシュでビルドする（`:214`）。`TSUZURI_CACHE_DIR` を計測専用にし、PW00 で決めた条件に合わせる（設計 5）。ベンチの文書がキャッシュなしのビルドを「初回」「コールド」と書いている問題は、[GA14](../../_features/_completed/GA14-benchmark-docs-label-no-cache-builds-as-first-builds.md) と PW00 が扱う。
- **native の比較。** macOS のリンカーは ad-hoc の署名の識別子に出力のファイル名を使う。比べる実行ファイルは、同じファイル名で別のディレクトリに出す。ユニットの分割の違いを避けるため、比べるビルドのすべてに `TSUZURI_CODEGEN_UNITS=single` を付ける。
- **GPU のない CI では実行時の差が見えない。** 実行の結果だけでなく、成果物の一致を必ず確かめる。
- **フィクスチャの出力に緩い結果を入れない。** 実デバイスでは実行ごとに変わりうる。
- **ウォームのビルドの挙動が文書どおりに変わる**（D6）。修正の後に `tests/gpu_ops.mjs` などがウォームのキャッシュで新しく落ちたら、テストを直す前に文書と照らす。
- **保持の代わりに「`Gpu` を名指すプログラムでは要約を使わない」にしない。** PB36 の効果を失い、同じ種類の漏れ（Gpu 以外）を隠す。
- **要約の形式の版を上げない。** 保持の表は要約を読む側で使うので、古い要約もそのまま正しく働く。コンパイラの識別子がキーに入るので、新しいコンパイラは要約を作り直す。
- **常駐サーバー（`tsuzuri serve`）経由のビルド。** 縮小解析を使う条件（`src/lib.rs:889-909`）を確かめる。使うなら、同じ `solve_removed` を通るので同じ修正で直る。`tests/server.mjs` が、サーバーの build の成果物が `--no-server` と同じことを確かめる（Unix）。手元の検証に足す。

## 対象外

- GPU のカーネルの速さ（PR51）。
- `Gpu.Buffer` のデバイス常駐と `Tensor` との融合（性能改善計画の R-04c。値の表現と文書化された挙動を変えるので、要承認の言語機能として `_features` で扱う）。
- 合成参照を自動で導く仕組み（要約を作るときにコンパイラのパスを走らせるなど）への作り直し。
- GPU の Node スイートを、CI の実デバイスで走らせること。
- 既存の PB36 のテストの `std-summary-plan` の確認を `std-summary-reduced` に替えること。替えると、今まで黙って全量解析へ戻っていたプロジェクトがあれば落ちる。新しいテストだけが新しい段を見る。

## 決定事項

- **D1（既定案）**: 起票の形。不具合票（GA）ではなく、性能チケット PR49 として起票する。
  - 理由: 効果が実行速度の回復で、PX01 の計測を伴う。
- **D2（既定案）**: 修正の形。保持リストへの 1 語の追加だけでなく、`src/gpu_devices.rs` の表を共有する。
  - 理由: 同じ名前の一覧が 3 か所（`retarget_calls`・`instances`・保持リスト）にあり、`*_on` を足すたびに同じ漏れが起きうる。
- **D3（既定案）**: ビルド同値テストで比べる対象。
  - CI で走る Rust のテストで、wasm32 の `.wasm` のバイト一致を必須にする。native は、実行ファイルのバイト一致（成り立たなければ spy clang の IR）で比べる。
  - 理由: wasm は署名もネイティブのリンカーの差もなく決定的で、GPU のない CI でも漏れが成果物に現れる（`run_matmul` の import）。
- **D4（既定案）**: 監査の範囲と扱い。
  - 範囲は、条件付きの保持（Gpu・`List.try_item`・`HashMap.__try_at`）、`is_std_pinned`、`BORROWING_APIS` の付け替え、std 関数を名前で探す箇所の検索。
  - 漏れが見つかれば同じ手順で直し、利用者に見える変化を列挙する。要約の形式の変更が要るものは別のチケットにする（停止条件 S2）。
- **D5（既定案）**: 計測の保護（`run-gpu-ops.mjs` のバックエンドの確認と、`tests/gpu_ops.mjs` のウォームのキャッシュ）をこのチケットに含める。
  - 理由: この退行が公開値として記録された原因の一つで、変更は小さい。
- **D6（既定案。承認不要の判断の記録）**: ウォームキャッシュのビルドの既定の出力（IR・実行ファイル・wasm）が変わるが、承認は不要とする。
  - 理由: 文書どおりの挙動とコールドビルドの出力に戻すもので、PB36 が約束した不変条件の回復である。
  - 利用者に見える変化（PR の説明と完了の記録に書く。`vsc/CHANGELOG.md` はこのチケットのコミットでは変えず、PW01 の締めくくりで次のリリースの項目として引き継ぐ）:
    1. 明示的な WebGpu・Vulkan のデバイスで、カーネルのない厳密な `Gpu.matmul`（たとえば WebGpu の `f32`、Vulkan の `f64`）は、文書どおり理由を出してトラップする。今までのウォームのビルドでは CPU 参照で動いていた。
    2. `Gpu.matmul_relaxed` は GPU で動き、下位のビットが CPU 参照と変わりうる（緩い契約の範囲）。
    3. `Gpu.Auto` は、規模の大きい行列積を Vulkan へ出し始める。
- **D7（既定案）**: 縮小解析を受け入れたことを示す段 `std-summary-reduced`（名前は例）を `src/lib.rs` に足す。
  - 理由: `std-summary-plan` は全量解析へ戻った実行にも出て、同じ名前の段は合算されるので、今の報告ではウォームが縮小解析を通ったことをテストで示せない。修正の後に別の理由で全量解析へ戻ると、ビルド同値テストは何も守らないまま通ってしまう。
  - 段は `TSUZURI_TIME_PASSES=1` の報告にだけ現れ、ビルドの出力は変えない。

## 実装と検証（2026-12-15）

### 実装の概要

- **共有表と保持リスト（`src/gpu_devices.rs`, `src/package_summary.rs`）**: `DeviceOp`・`DeviceForm`・`DEVICE_FORMS`（`request_on`・`init_on`・`map_on`・`map2_on`・`reduce_on`・`matmul_on` と全 11 公開名の対応）を `src/gpu_devices.rs` の単一の表に集約し、`retarget_calls`・`instances`・`StdSummary::solve_removed` の 3 か所が同一の表を参照するようにした。`retarget_calls` では公開関数が存在するのに `*_on` が欠落した場合を `debug_assert!` で検出し、`Gpu.request` を書かずに `Maybe<Gpu.Device>` 等経由で `Gpu.matmul` を呼ぶプログラム（ウォーム縮小解析で `request` のみ除去されるケース）でも `DEVICE_FORMS` の付け替えをスキップせず適用する。`gpu_devices::tests::device_forms_table_matches_std_gpu_sources` で `std/Gpu.tz` の `private def *_on` と `def <name>` の完全一致を検証する。
- **縮小解析受理フェーズと計測スキーマ（`src/lib.rs`, `benchmarks/metrics.mjs`, `tests/benchmark_report.mjs`）**: `run_std_reduced` が `Some(outcome)` を受理した分岐でのみ `timings::finish("std-summary-reduced", timings::start())` を記録し、`benchmarks/metrics.mjs` の `phasePattern` と `tests/benchmark_report.mjs` の `parseTimePasses` 検証へ `std-summary-reduced` を追加した。
- **ビルド同値テスト（`tests/fixtures/gpu_device_forms/Main.tz`, `tests/package_summary.rs`）**: 全 11 公開形式を呼ぶフィクスチャと再利用可能な `assert_std_summary_build_equivalence`（キャッシュなし・コールド・`check` 直後のウォームビルドの 3 通りを比較し、wasm32 は生バイト一致、native 実行ファイルは `normalize_native_artifact` で PE タイムスタンプ・Mach-O `LC_UUID`/`LC_CODE_SIGNATURE` のみ正規化して一致＋`std-summary-reduced` を検証）を追加。修正前はウォームビルドの wasm32 成果物から `tsuzuri_gpu.run_matmul` が欠落して失敗することを確認し（Step 1）、修正後は wasm32 `-O0`/`-O3` および native `-O0` の全 3 通りで一致と実行出力一致、`Gpu.request` なしの回帰テスト `pr49_std_summary_retargets_gpu_ops_without_spelling_request` も通ることを確認した。あわせて `pb36_std_summary_preserves_list_postfix_optional_index` を `--emit llvm` 比較から `List.try_item` + `HashMap.__try_at` の wasm32/native ビルド成果物同値検証へ移行した。
- **計測保護と E2E（`benchmarks/run-gpu-ops.mjs`, `tests/gpu_ops.mjs`, `tests/frontend_cache.mjs`）**: `run-gpu-ops.mjs` は Vulkan ウォームアップ直後に `Gpu.last_backend () == Gpu.Vulkan` を検証し、`auto` 選択バックエンドを表示し、PX05 の `primeStdCache` で専用キャッシュを温めて `std-summary-reduced` を検証するようにした。`tests/gpu_ops.mjs` は `check` で温めた scratch キャッシュ上で `std-summary-reduced` を検証しつつ全 E2E を実行し、`tests/frontend_cache.mjs` §13 に `gpu_device_forms` を追加した。
- **コメントとドキュメント（`std/Gpu.tz`, `src/check.rs`, `src/llvm_gpu.rs`, `docs/architecture/03-frontend-and-types.md`）**: `Gpu.last_backend` の doc コメントとコメント群を現行の `Gpu.__select_op`・NC13 組み込み・`DEVICE_FORMS` に合わせ、`docs/architecture/03-frontend-and-types.md:94` に共有表・成果物同値検証・`TSUZURI_TIME_PASSES` 3 段を追記した（`docs/architecture.md` 再生成は PW01 締めくくりで一括実行）。`docs/language/*.md` と `Tsuzuri-Reference` は文書どおりの挙動への復帰のため更新不要。

### 合成 std 参照の監査表（設計 4・停止条件 S2）

`src/` 全体で `ModuleOrigin::Std`・`names.functions`・`ExprKind::QualifiedFunction`・`local_function`・`BORROWING_APIS` を検索し、利用者のソースに名前が書かれていなくてもコンパイラが参照しうる std 関数をすべて監査した。

| 参照箇所 | 対象の std 関数 | 未記述でも参照されるか (a) | 欠落時の挙動 (b) | 保持の手段 | テスト |
| --- | --- | --- | --- | --- | --- |
| `src/gpu_devices.rs` (`retarget_calls`) | `Gpu.{request_on, init_on, map_on, map2_on, reduce_on, matmul_on}` | はい（`Gpu` / 非 CPU バックエンド指定時） | **黙って別経路（CPU 参照）** → PR49 で `debug_assert!` 追加 | `StdSummary::solve_removed`（`saw_gpu_trigger` で `DEVICE_FORMS` 全 `target` を保持） | `pr49_std_summary_build_equivalence_preserves_gpu_device_forms`, `device_forms_table_matches_std_gpu_sources`, `tests/gpu_ops.mjs`, `tests/frontend_cache.mjs` |
| `src/check/checker_expr.rs:13419` | `List.try_item` | はい（`?[...]` / `?@[...]` 構文） | パニック / エラー（全量フォールバック） | `StdSummary::solve_removed`（`saw_opt_index`） | `pb36_std_summary_preserves_list_postfix_optional_index`（成果物同値） |
| `src/check/checker_expr.rs:13466` | `HashMap.__try_at` | はい（`?[...]` / `HashMap` 使用時） | パニック / エラー（全量フォールバック） | `StdSummary::solve_removed`（`saw_opt_index` / `saw_hashmap`） | `pb36_std_summary_preserves_list_postfix_optional_index`（成果物同値） |
| `src/check/checker_expr.rs:13466` | `Map.__try_at` | はい（`Map` への `?[...]`） | パニック / エラー（全量フォールバック） | `is_std_pinned("Map", "__try_at")` | `std_summary_matches_full_check_and_kg_across_examples_and_fixtures` |
| `src/check/checker_expr.rs:7036,13286,14163` | `Arena.{at, at_mut, get, reserve, put}` | はい（Arena 添字・挿入構文） | パニック / エラー | `is_std_pinned("Arena", ...)` | `tests/package_summary.rs` |
| `src/check/checker_expr.rs` (`BORROWING_APIS`) | `Array.mapr`, `List.foldr_back`, `Vec.push_mut` 等 | はい（Edition 2027+ リダイレクト / `*_owned`） | 解決エラー（全量フォールバック） | `StdSummary::build` 事前インターン + `solve_removed` 逆引き展開 | `pb36_std_summary_preserves_edition_2027_borrowing_api_redirects` |
| `src/exceptions.rs:157,235` | `Exception.of_code`, `BigInt.make` | はい（`try` / `I` リテラル） | `StdItemMissing` エラー（全量フォールバック） | `is_std_pinned` | `tests/package_summary.rs` |
| `src/control.rs:606,731` | `Channel.receive`, `ReceiveOnly.receive`, `Seq.next` | はい（`for ... in` / `select`） | 解決エラー（`Seq.next` は組み込み） | `is_std_pinned`（`Seq.next` は組み込み） | `std_summary_matches_full_check_and_kg_across_examples_and_fixtures` |
| `src/derive.rs` (42 件) | `Json.*` (38 関数), `Gen.{constant,map,one_of,pair}` | はい（`deriving (Json, Arbitrary)`） | 解決エラー（全量フォールバック） | 全 42 件が `is_std_pinned` に登録済みであることを機械照合で確認 | `std_summary_matches_full_check_and_kg_across_examples_and_fixtures` (`tests/fixtures/json`) |
| `src/anonymous_union.rs:2228,2231` | `Json.{peek_kind, reject_kind}` | はい（匿名共用体の Json 変換） | `std_shape` エラー（全量フォールバック） | `is_std_pinned` | `std_summary_matches_full_check_and_kg_across_examples_and_fixtures` (`tests/fixtures/anonymous_unions`) |
| `src/polymorph/classes.rs:1379,1385` | `Json.{__encode_into_default, __decode_from_default}` | はい（`Encode`/`Decode` デフォルト実装） | 解決エラー（全量フォールバック） | `is_std_pinned` | `std_summary_matches_full_check_and_kg_across_examples_and_fixtures` (`tests/fixtures/json`) |
| `src/derive.rs` / `src/computation.rs` | `Maybe.*`, `Result.*`, `IO.*` | はい（`deriving` / `do!`・`let!`） | 削除不可（`.tc` ファイル） | `removable()` が `SourceKind::Code` 以外をスキップ | `tests/package_summary.rs` |
| `src/soa.rs` | `Vec.__*`, `$soa$*` | はい（`@soa`） | 組み込みまたは生成関数 | 削除対象外（組み込み / 生成） | `tests/suite_stdlib` |

監査の結果、`Gpu.matmul_on` 以外に欠落している合成 std 参照はなかった（停止条件 S2 クリア）。

### 検証結果

- `cargo fmt --all -- --check`: PASS
- `cargo clippy --workspace --all-targets -- -D warnings`: PASS
- `cargo nextest run --locked --lib -E 'test(gpu_devices)'`: 1 passed (`device_forms_table_matches_std_gpu_sources`)
- `cargo nextest run --locked --test suite_tooling -E 'test(package_summary)'`: **26 passed**（`pr49_std_summary_build_equivalence_preserves_gpu_device_forms`・`pb36_std_summary_preserves_list_postfix_optional_index`・`std_summary_matches_full_check_and_kg_across_examples_and_fixtures` を含む）
- `cargo nextest run --locked --test suite_codegen -E 'test(gpu::) | test(gpu_vulkan_lowering::)'`: **29 passed**
- `target/debug/tsuzuri test --doc std -O0`: **1,875 passed; 0 failed; 0 ignored**
- `node tests/frontend_cache.mjs target/debug/tsuzuri`: PASS（`gpu_device_forms` native `-O0`・wasm32 `--wasm-feature webgpu` `-O0` で `std-summary-reduced` と IR バイト一致）
- `node tests/gpu_ops.mjs target/debug/tsuzuri`: **14 checks passed**（ウォームキャッシュ `std-summary-reduced` 検証付き: `Vulkan dispatch verified; Auto matmul 1024^3 selected Vulkan; WebGPU dispatch verified; Vulkan i64 map2/reduce/matmul verified; WebGPU f16 map2/reduce/matmul verified`）
- `node tests/gpu_vulkan_language.mjs target/debug/tsuzuri`: **29 of 29 checks passed, 0 skipped**（Apple M1 Max, MoltenVK 1.4.2, sanitizers: on）
- `node tests/server.mjs target/debug/tsuzuri`: PASS
- `tests/fixtures/gpu_device_forms` の並列チェック（`TSUZURI_THREADS=1` vs `4`）: 診断 0 件・JSON 完全一致
- `cargo nextest run --locked --workspace`: **4,579 passed, 0 failed, 4 skipped**

### 計測結果（Step 2 / Step 6 — PW01 引き継ぎ用）

- **計測条件**: 2026-12-15、Apple M1 Max（arm64, 10 cores, macOS 27.2.1）、`molten-vk 1.4.2`、`vulkan-loader 1.4.363.0`、Apple clang 21.0.0、`tsuzuri 2026.12.14+stable.1`（PB46 適用後 `91a65881` 上での before/after）、`-O3`、9 サンプル中央値、PX05 是正後条件（`primeStdCache` による std・ランタイム warm / プロジェクト cold、`std-summary-reduced` 確認済み）。
- **生データ保存先**: `target/perf/PR49-before/gpu-ops.jsonl`, `target/perf/PR49-after/gpu-ops.jsonl`。
- **`metrics.mjs report target/perf/PR49-after --baseline target/perf/PR49-before`**:

| 種目 | 言語 | variant | target | opt | 指標 | before 中央値 | after 中央値 | after/before | 広がり | 判定 |
| --- | --- | --- | --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| gpu-ops/gpu-map2-f32-1m (1048576) | tsuzuri | cpu-reference | native | O3 | wall_time (ms) | 1.854 | 0.321 | 0.173 | 0.111 | 改善 |
| gpu-ops/gpu-map2-f32-1m (1048576) | tsuzuri | vulkan | native | O3 | wall_time (ms) | 1.839 | 1.692 | 0.920 | 4.544 | 差なし |
| gpu-ops/gpu-matmul-f32-1024 (1073741824) | tsuzuri | auto | native | O3 | wall_time (ms) | 82.122 | **7.897** (`Vulkan`) | **0.096** | 44.252 | 改善 |
| gpu-ops/gpu-matmul-f32-1024 (1073741824) | tsuzuri | linalg-matmul-parallel | native | O3 | wall_time (ms) | 8.846 | 8.423 | 0.952 | 1.764 | 差なし |
| gpu-ops/gpu-matmul-f32-1024 (1073741824) | tsuzuri | vulkan-roundtrip | native | O3 | wall_time (ms) | 81.992 | **8.199** | **0.100** | 4.865 | 改善 |
| gpu-ops/gpu-matmul-f32-1024 (1073741824) | tsuzuri | vulkan-warm | native | O3 | wall_time (ms) | 81.727 | **8.549** | **0.105** | 4.089 | 改善 |
| gpu-ops/gpu-matmul-f32-512 (134217728) | tsuzuri | cpu-reference | native | O3 | wall_time (ms) | 9.128 | 8.995 | 0.985 | 0.208 | 差なし |
| gpu-ops/gpu-matmul-f32-512 (134217728) | tsuzuri | linalg-matmul-parallel | native | O3 | wall_time (ms) | 1.304 | 1.163 | 0.892 | 0.324 | 差なし |
| gpu-ops/gpu-matmul-f32-512 (134217728) | tsuzuri | vulkan-roundtrip | native | O3 | wall_time (ms) | 9.273 | **1.682** | **0.181** | 7.912 | 差なし |
| gpu-ops/gpu-matmul-f32-512 (134217728) | tsuzuri | vulkan-warm | native | O3 | wall_time (ms) | 9.155 | **1.511** | **0.165** | 0.966 | 改善 |
| gpu-ops/gpu-reduce-f32-1m (1048576) | tsuzuri | cpu-reference | native | O3 | wall_time (ms) | 1.817 | 1.792 | 0.986 | 0.096 | 差なし |
| gpu-ops/gpu-reduce-f32-1m (1048576) | tsuzuri | vulkan | native | O3 | wall_time (ms) | 1.500 | 1.340 | 0.893 | 1.415 | 差なし |

- **成果物サイズとバイト一致（`tests/fixtures/gpu_device_forms`, `-O3`, `TSUZURI_CODEGEN_UNITS=single`）**: キャッシュなし **189,448 B**・コールド **189,448 B**・ウォーム（`std-summary-reduced`）**189,448 B**（`cmp` 1 バイト一致）。
- **フロントエンド `check` の `total_ms` 中央値（`tests/fixtures/gpu_device_forms`, std 要約ウォームキャッシュ, 各 9 回）**:
  - before: **21.805 ms**（標本: 28.30, 23.31, 21.49, 21.76, 22.01, 20.90, 21.80, 20.28, 22.33）
  - after: **21.815 ms**（標本: 25.26, 21.88, 21.86, 21.82, 21.53, 21.59, 21.86, 21.79, 21.54）— 差分 +0.010 ms で PB36 の効果を維持。
- **PW01 への文書反映引き継ぎ**:
  - `benchmarks/results.md` §8.3 の注記（`:340`）を除去し、上記 after 値（512² Vulkan warm 1.511 ms / roundtrip 1.682 ms、1024² Vulkan warm 8.549 ms / roundtrip 8.199 ms / `Gpu.Auto` 7.897 ms `[Vulkan]`）と計測条件へ更新する。
  - `docs/benchmarks.md` GPU 項（`:279-282`）を after 値へ更新し、PB36（`6af722a9`）〜PR49 の間ウォームビルドが CPU 参照で動作していた旨を 1 行記録する。
- **互換性の注記（D6 — PR 説明および `vsc/CHANGELOG.md` 引き継ぎ用）**:
  1. 明示的な `Gpu.WebGpu`・`Gpu.Vulkan` デバイスでカーネルのない厳密な `Gpu.matmul`（例: WebGpu の `f32`、Vulkan の `f64`）は、文書どおり理由を出力してトラップするようになる（従来のウォームビルドでは CPU 参照で動作していた）。
  2. `Gpu.matmul_relaxed` がウォームビルドでも GPU で実行されるようになり、下位ビットが CPU 参照と変わりうる（緩い契約の範囲）。
  3. `Gpu.Auto` が規模の大きい行列積を Vulkan へディスパッチするようになる。

