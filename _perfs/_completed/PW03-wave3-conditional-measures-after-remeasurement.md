# PW03: Wave 3: Wave 2 の後の再計測で選ぶ条件付きの施策（ビルドの分割と再ビルド、WebAssembly のエクスポート、文字列の引き継ぎ、GPU・パイプライン・`dyn`・`Map` の高速化）

| 項目 | 内容 |
| --- | --- |
| ID | PW03 |
| 分類 | Wave（実装単位の親チケット。性能改善計画（改訂 2）の Wave 3） |
| 優先度 | P2（効果が未計測か小さい、または承認が要る施策の束。Wave 2 の後の再計測で取捨選択する） |
| 規模 | XL（子チケット 9 件。PB48 M、PB49 L、PB50 L、PM26 S、PM27 M、PR51 L、PR52 M、PR53 M、PR54 M。取捨選択の後の件数で変わる） |
| 依存 | [PW02](PW02-wave2-runtime-and-formatter-measures.md), [PB48](PB48-numeric-runtime-family-partition-for-embedded-builds.md), [PB49](PB49-dominant-codegen-unit-deterministic-split.md), [PB50](PB50-finer-thinlto-partitions-for-edit-rebuilds.md), [PM26](PM26-wasm-write-only-module-allocator-exports.md), [PM27](PM27-os-decode-ascii-buffer-adoption.md), [PR51](PR51-gpu-matmul-register-blocked-tiles.md), [PR52](PR52-three-stage-array-pipeline-fusion.md), [PR53](PR53-closed-world-dyn-devirtualization.md), [PR54](PR54-map-set-single-level-chunk-lookup.md) |
| 後続 | – |
| 関連 | [PB13](PB13-parallel-thinlto-and-lto-cache.md), [PB37](PB37-default-fast-backend-bundle-and-adaptive-thinlto-buckets.md), [PB43](PB43-embedded-ir-runtime-reachability-pruning-and-auto-thinlto-release.md), [PR43](PR43-direct-array-map-lowering-and-effect-proven-fold-fusion.md), [PR45](PR45-map-branchless-binary-search-bounds-proof-and-single-pass-update.md), [GA17](../../_features/_completed/GA17-macos-xcrun-shim-tool-memo-ignores-selected-clang.md)・[GA18](../../_features/_completed/GA18-cache-lock-left-by-interrupted-store-blocks-key-for-thirty-days.md)・[GA19](../../_features/_completed/GA19-runtime-ir-generator-clang-version-not-pinned.md)（Wave 1。PB49・PB50 の計測のキャッシュと、`numeric.ll` の作り直しの手順）, [GA21](../../_features/_completed/GA21-language-docs-call-lto-full-the-default-despite-auto-thinlto.md)（Wave 0。自動 ThinLTO の文書）, [GA22](../../_features/_completed/GA22-reference-not-synced-with-ks03-ks06-renames.md)（Wave 0。PM26・PM27・PR52 の Reference のページの改名の同期）, [GA24](../../_features/_completed/GA24-ci-skips-cpu-kernel-dispatch-stack-overflow-and-bindings-suites.md)（Wave 0。`tests/bindings.mjs` を `ci.yml` で走らせる）, [PX06](PX06-measurement-records-config-notes-and-ledger-summary.md)（Wave 0。PR53・PR54 の起票で見つけた古い公開値の是正） |
| 子チケット | PB48・PB49・PB50・PM26・PM27・PR51・PR52・PR53・PR54 |
| 状態 | done |
| 起票 | 2026-12-14（性能改善計画（改訂 2）の独立検証に基づく起票。HEAD `81f331fe`。2026-12-15 のレビューで、Phase ごとの承認、取捨選択の手順と見送る子チケットの状態、レーン、自動 ThinLTO の閾値などの扱い、Reference の同期の一覧、テストの実行先、締めくくりを改めた。HEAD `c4c1db8e`） |
| 承認 | 子チケットのうち PB48（Phase 2・3。D1）・PB49（Phase 2。D1）・PB50（Phase 2。D1）・PM26（D1）・PM27（D1）・PR54（Phase 2。D1）は要承認。PB48・PB49・PB50・PR54 の Phase 1（計測・試作・表現を変えない部分）は承認不要（D6。ただし PB48 の Phase 1 のコードは、D1 の承認まで main に入れない。PB48 の D7）。PR51・PR52・PR53 は不要（既定の生成物やランタイムの格子が変わる判断を、PR51 は D9、PR52 は D5、PR53 は D6 に記録する。PR52 の項目 A は `@no_alloc` の関数で受理するプログラムを増やすが、実装の誤りの修正として扱う判断を PR52 の D7 に記録する。PR51 の D6・D7 と PR53 の D7・D8 は要承認の別案で、既定案では行わない。PR53 は、作り直す unit が増える場合（S5）に判断を仰ぐ） |
| 改善する劣位 | 編集後の `-O3` 再ビルド（regex で約 1.1 s。ThinLTO を使うビルド）、埋め込みランタイムの経路のビルド（`run` などで `numeric.ll` 全体をコンパイルする）、支配的なコード生成ユニットによる critical path、書き出しだけの WebAssembly のエクスポート、`File.reads` のピーク RSS、`Gpu.matmul` の GPU カーネル（7.65 ms、理論値の 2.7%）、`filter` を含む配列パイプライン、名前つきの関数を `Array.fold`・`List.fold` などの読み取りの callback へ渡すときの要素ごとの確保（同じ意味のラムダの形より約 5.5 倍遅い）、`dyn` 呼び出し（A14 で 15.68 ms）、`Map` のチャンク探索（`map_count` 4.55 ms、Rust 3.52 ms） |
| 手本にする既存実装 | バッチトレインの PR（AGENTS.md の CI 節、G70）と `node scripts/repo-kb.mjs train`。計測の記録は PX01 の形式と PX06 の記録の規約 |
| 主な影響ファイル | `benchmarks/results.md`, `benchmarks/results.html`, `benchmarks/algorithm/README.md`, `docs/benchmarks.md`, `docs/language.md`, `docs/architecture.md`, `_perfs/README.md`（締めくくりのコミットで変えるファイル。子チケットが変えるファイルは各子チケットの欄） |
| 計測対象 | `benchmarks/run-algorithm.mjs`（regex・deflate・dijkstra の `-O3` のビルド時間・サイズ・速度。PB49）、`benchmarks/run-build.mjs`（`build-std-warm`。PB49・PB50。PB50 が足す `build-edit-body` の `-O3` と algorithm の編集の系列）、`benchmarks/run-gpu-ops.mjs`（Vulkan のある専用機。PR51）、`benchmarks/run-apps.mjs`（`map_count` と、PR52 が足す `filter_pipeline`）、`benchmarks/ordered/Main.tz`（PR54）、`benchmarks/run-dyn.mjs`（PR53 が足す版を含む）、`benchmarks/size.mjs`（hello の wasm32。PM26）、`File.reads` のプローブ（PM27）、埋め込みランタイムの経路のビルド（PB48） |

## 実装者向け早見

- このチケットは Wave 3 の親です。Wave 3 は「Wave 2 の後の再計測で選ぶ」施策の束で、最初の作業は取捨選択です（実装手順 1）。子チケットごとに「進める」「承認の要らない Phase 1 だけ進める」「`rejected`」「`blocked`」のどれかを決め、このチケットの決定事項に記録します（D1）。
- 再計測で効果の見込みがなくなった子チケットは `rejected`（理由を書いて `_completed/` へ移す）、承認が得られない子チケットは `blocked`（理由と次に判断する時機）にします。`todo` のまま残すと、`node scripts/repo-kb.mjs train` が選びます。承認の要る子チケットでも、承認の要らない Phase 1（PB48・PB49・PB50・PR54）だけを進めることができます（D6）。
- 選んだ子チケットは 1 つのバッチトレインの PR（G70）にまとめ、子チケットごとに 1 コミット、最後にこのチケットの締めくくりのコミットを置きます。承認の時期が子チケットごとに大きく異なる場合に限り、このチケットのもとで複数のトレインに分けてよい（D2）。
- レーンはほぼ 1 つです。`repo-kb train` の模擬では 9 件が 1 つのレーンに PR52 → PR53 → PR54 → PB49 → PB48 → PR51 → PM26 → PM27 → PB50 の順に並びます。弱い依存が決めるのは PB49 → PB48 → PB50 と PR52 → PR53 だけです（設計、D5）。
- 自動 ThinLTO の閾値、`--lto` を指定しないビルドの既定の LTO の方式、同梱ツールチェーンでの自動 ThinLTO の有効化は、この計画のどのチケットも扱いません（D3、対象外）。
- 最初に読む: 子チケット 9 件の「実装者向け早見」と承認の項目、`target/perf/PW02-after`（Wave 3 の before）、PB46 の後の支配ユニットの記録（PW01 が渡す）。

## 目的

Wave 2 の後の実測（`target/perf/PW02-after`）で効果と必要性を確かめてから、条件付きの施策を選んで実装する。効果を確かめられない施策は既定の経路にしない。性能改善計画（改訂 2）の完了として、各 Wave の実測の出所と、残る劣後を記録する。

## 着手条件と停止条件

### 着手条件

- PW02 が `done` で、Wave 2 の after（`target/perf/PW02-after`）が、この Wave の計測対象のうち既存の系列を含めて記録されていること。これが Wave 3 の before になる（`target/perf/PW03-before` は、PW02 の after を測ったコンパイラに含まれない Wave の外のコンパイラの変更が、このトレインの起点の `main` にあり、計測対象に効く場合だけ作る。D4）。
- 進める子チケットについて、要承認の決定事項の承認（または委任による決定）が記録されていること。PB48・PB49・PB50・PR54 の Phase 1 は承認なしで進めてよい（D6）。
- PB46 の後の支配ユニットの大きさとユニットごとの費用（PB46 の記録。PW01 の完了の記録に写してある）があること。PB49 は、選んだうえで Phase 1（再計測）を先に行い、PB49 の D4 の条件を満たさなければ `rejected` にする。再計測は PB49 自身の Phase 1 なので、この Wave の着手条件にはしない。
- PR51 を進める場合は、Vulkan のある専用の計測機（起票時は Apple M1 Max・MoltenVK 1.4.2）を使えること。使えなければ、PR51 を `blocked` にする。

### 停止条件

- **S1**: 子チケットの効果が計測で確かめられない場合（PB48 の S5、PB49 の S1、PB50 の S1、PM26 の S2、PM27 の S1、PR51 の S1、PR52 の S3、PR53 の S1、PR54 の S1）。その経路を既定にせず、結果を記録して判断を仰ぐ（`_perfs/README.md` の運用ルール）。
- **S2**: PB49・PB50 で、unit の分け方か実行ファイルが、キャッシュの状態（空・温まった。温まったキャッシュは 1 回ビルドしたキャッシュから whole-build の項目だけを消したもので、PB49 のテスト計画 1 と PB50 のテスト計画の「決定性」で定める）・`TSUZURI_THREADS`・ホストのコア数で変わる場合（決定性の破れ）。`--no-cache` は埋め込みランタイムの経路で、HEAD でも実行ファイルが変わる（dijkstra の `-O3` でキャッシュあり 141,448 B、`--no-cache` 158,040 B）ので、比べるのはキャッシュあり同士にする。
- **S3**: 子チケットの 1 件が深い CI の失敗を起こした場合。そのコミットをトレインから外し（`git rebase --onto`）、残りを先に進める（G70）。外した子チケットは `blocked` にする（D1）。

## 現状と計測

起票時の見込み（性能改善計画（改訂 2）の到達見込みを、子チケットの起票とレビューで直した値）。根拠は行ごとに違う。どれも Wave 2 の after（`target/perf/PW02-after`）で取り直す。

| 指標 | Wave 2 の後（見込み） | Wave 3 の後（見込み） | 根拠 | 主な子チケット |
| --- | ---: | ---: | --- | --- |
| regex の `-O3` の 1 行編集の後の再ビルド（system clang の自動 ThinLTO） | 約 1,100 ms（1,115〜1,178 ms） | 約 500〜800 ms | 今の値は実測（起票時、高負荷下）、後は推定 | PB50 |
| regex・deflate の `-O3` ビルド | PW02-after の値 | PB49 の再計測次第（見込みに含めない） | 未計測 | PB49 |
| 埋め込みランタイムの経路のビルド（`run`・`-g`・`--trap-info`・`--no-cache`、`Domain` のプログラム、wasm64） | `numeric.ll` 全体（1.35 MiB）を付けてコンパイル | 1 ビルドあたり −0.5〜−0.8 s | 推定（4 つのプログラムの実測から） | PB48 |
| 事前ビルドの組がない構成の `numeric` の初回のコンパイル（`-O3`） | 1.12〜1.14 s | soft-format の集合で約 0.3〜0.4 s | 今の値は実測、後は推定 | PB48 |
| hello の wasm32 `-O3` | モジュール約 1.5〜2.5 KB（PM24 の後） | 約 150〜250 B | 推定 | PM26 |
| `File.reads` のピーク RSS（1 MiB の ASCII） | 3.812 MiB（PM23 の後も変わらない。実測モデル） | 約 2.81 MiB（入力 1 MiB あたり約 −1 MiB） | 今の値は実測、後は推定 | PM27 |
| `Gpu.matmul_relaxed` 1024²（往復） | 約 7.6〜9.0 ms（PR49 の後） | 約 2.4〜2.9 ms（下限は約 2.1 ms。往復のうち約 1.9 ms はカーネル以外） | 推定 | PR51 |
| `filter` を含む配列パイプライン（1M 要素の i64 の `map → filter → fold`） | 1.40〜1.43 ms | 0.61〜0.63 ms | 実測モデル（模擬と手書きのループ、高負荷下） | PR52 |
| 名前つきの 2 引数の関数を渡す `map → fold`（200 回 × 1,000,000 要素、`-O3`） | 0.50 s（1,000 要素の `Array.fold` で確保 1,001〜1,003 回） | 約 0.09 s（確保 0 回。同じ意味のラムダの形と同じ） | 今の値は実測（負荷平均 約 8）、後は実測モデル（同じ条件のラムダの形） | PR52（項目 A） |
| `dyn` ディスパッチ（A14） | 15.68 ms | 約 4.0 ms | 今の値は公開値（`benchmarks/results.md:327`）、後は実測モデル（脱仮想化の模擬 4.03 ms） | PR53 |
| apps の `map_count` | 4.55 ms | 約 3.1〜3.3 ms | 今の値は公開値（`benchmarks/results.md:121`）、後は推定 | PR54 |

- ビルドの行（PB49・PB50）は system clang の構成（自動 ThinLTO）の値である。VSIX の同梱ツールチェーンは自動 ThinLTO を使わない（`src/driver.rs:2265-2269`）ので、明示の `--lto thin` のときだけ効く。PB48 の事前ビルドの組がない構成の行も、同梱ツールチェーンの既定（事前ビルドの全体のオブジェクト）には効かない。
- PR51 の値は Vulkan のある専用機（Apple M1 Max・MoltenVK）の値である。
- `docs/benchmarks.md` の古い値（`map_count` の行と動的ディスパッチの値）は、Wave 0 の PX06 が出所を注記して直す（PX06 の D9）。上の表は `benchmarks/results.md` の公開値を使う。

## 子チケット

レーンの中の順序は、`repo-kb train` の模擬の順（設計）である。

| ID | 題名 | 規模 | 承認 | レーンの中の順序と、共有するファイル |
| --- | --- | --- | --- | --- |
| [PR52](PR52-three-stage-array-pipeline-fusion.md) | `filter` を含む、または `map*` を 2 段以上つないだ `Array` パイプライン（`map \|> filter \|> fold` など）を 1 つのループに融合し（PR43 の対象外項目）、名前つきの関数を読み取りの callback へ渡すときの adapter を捕捉しない形にする | M | 不要（D5・D7 に判断を記録） | 1（`src/llvm/emitter_expr.rs` を PR53 と、`src/llvm.rs` を PB48・PR53・PM27 と、`docs/architecture/04-ownership-and-lowering.md` を PM27 と、`docs/language/05-control-and-expressions.md` を PR51・PR54 と共有。項目 A の `src/check/checker_expr.rs` はほかと共有しない） |
| [PR53](PR53-closed-world-dyn-devirtualization.md) | 閉世界の `dyn` 呼び出しを、到達する具象型による分岐へ脱仮想化する | M | 不要（D6 に判断を記録。作り直す unit が増える場合は S5 で判断を仰ぐ。D7・D8 は要承認の別案で、既定案では行わない） | 2（PR52 の後。弱い依存 `(PR52)`。`src/llvm.rs` を PB48・PR52・PM27 と、`tests/codegen_units.mjs` を PB49 と、章の原稿を PB49・PB50・PR54 と共有） |
| [PR54](PR54-map-set-single-level-chunk-lookup.md) | `Map`・`Set` の探索で、チャンク記述子をたどる外側の段をなくす（小さいマップの単層表現、またはチャンク末尾のエントリのフェンス配列） | M | 要（Phase 2 の D1。Phase 1 と案 A（D2）は不要） | 3（`docs/language/05-control-and-expressions.md` を PR51・PR52 と、`docs/architecture/03-frontend-and-types.md` を PR53 と共有。`std/Map.tz`・`std/Set.tz` はほかと共有しない。意味の順序はない） |
| [PB49](PB49-dominant-codegen-unit-deterministic-split.md) | 支配的なコード生成ユニットを決定的に分割し、`-O3` ビルドの critical path を短くする（PB46 の後の再計測で可否を決める） | L | 要（Phase 2 の D1。Phase 1 の再計測・判定・試作は不要） | 4（`src/driver.rs`・`src/driver/units.rs`・`src/llvm_split.rs`・`tests/lto.rs` を PB50 と、`tests/codegen_units.mjs` を PR53 と共有。PB48・PB50 の弱い依存で、両者より先に並ぶ） |
| [PB48](PB48-numeric-runtime-family-partition-for-embedded-builds.md) | `numeric.ll` を族単位の決定的な分割にし、埋め込みランタイムの経路と事前ビルドのない構成のコンパイル時間を減らす | M | 要（Phase 2・3 の D1。Phase 1 は不要だが、そのコードは承認まで main に入れない。D7） | 5（PB49 の後。弱い依存 `(PB49)`。`src/driver.rs` を PB49・PB50・PM26 と、`src/llvm.rs` を PR52・PR53・PM27 と共有） |
| [PR51](PR51-gpu-matmul-register-blocked-tiles.md) | `Gpu.matmul`・`matmul_relaxed` の GPU カーネルをレジスタブロッキングでタイル化し直す（厳密版は k の順序を保つ） | L | 不要（D9 に判断を記録。D6・D7 は要承認の別案で、既定案では行わない） | 6（`docs/architecture/02-build-cache-and-platform.md` を PB48・PB49・PB50・PM26 と、`docs/language/05-control-and-expressions.md` を PR52・PR54 と共有するだけ。意味の順序はない） |
| [PM26](PM26-wasm-write-only-module-allocator-exports.md) | 書き出しだけを行う WebAssembly モジュールから `tsuzuri_alloc`・`tsuzuri_free` のエクスポートを外す | S | 要（D1） | 7（`src/driver.rs`・`docs/architecture/02-build-cache-and-platform.md` を PB48・PB49・PB50 と、`tests/os.mjs`・`docs/language/02-io-trap-debug-test.md` を PM27 と共有。`src/llvm.rs` は変えない。意味の順序はない） |
| [PM27](PM27-os-decode-ascii-buffer-adoption.md) | `File.reads` が ASCII のファイルの読み込みバッファを複写せずに文字列のバッファとして引き継ぎ、ピーク RSS を減らす | M | 要（D1） | 8（`src/llvm.rs` を PB48・PR52・PR53 と、`tests/os.mjs`・`docs/language/02-io-trap-debug-test.md` を PM26 と、`docs/architecture/04-ownership-and-lowering.md` を PR52 と共有。`std/Os.tz` は変えない。意味の順序はない） |
| [PB50](PB50-finer-thinlto-partitions-for-edit-rebuilds.md) | ThinLTO の分割を細かくし、1 行の編集の後の `-O3` 再ビルドで作り直す範囲を減らす | L | 要（Phase 2 の D1。Phase 1 の比較ベンチマークと内訳は不要） | 9（PB49・PB48 の後。弱い依存 `(PB49)`・`(PB48)`） |

## 変えてはいけない意味

- 子チケットはどれも、言語の意味・トラップ・評価順序を変えない。PB49・PB50 は、キャッシュの状態・`TSUZURI_THREADS`・ホストのコア数で生成物を変えない（決定性。比べるのはキャッシュあり同士）。PR51 の厳密版は `NoContraction` と各出力の k の昇順を保つ。PR53 はエフェクトの属性の判定を変えない。PM26 は `--wasm-host wasi` などのモジュールのエクスポートを変えず、PM27 は `Os.decode` の結果と確保を変えない。
- 生成 IR の決定性（同じ入力から同じ IR）を保つ。

## 仕様

### 前提とする他チケットのインターフェース

- PW02: Wave 2 の after（`target/perf/PW02-after`）と、それを測ったコンパイラ（`target/perf/PW02-compiler/tsuzuri`）。Wave 3 の before で、取捨選択の判断材料になる。
- PB46（Wave 1）: 支配ユニットが縮んだ後の大きさとユニットごとの費用（PB49 の Phase 1 の出発点）。
- PB49: 分割の規則（Phase 2 を行う場合）と、Phase 1 の再計測の記録（PB50 の基準。PB49 が `rejected` でも渡す。PB49 の D6）。
- PB47（Wave 2）: ランタイムのオブジェクトの仕事の一覧（仮称 `RuntimeJobs`。PB48 が族の集合のオブジェクトを載せる）。
- PM25・PR50（Wave 2）: 両方の後の `numeric.ll` の入口と大きさ（PB48 が族の表と大きさを取り直す）。
- PB48: 族の集合の単位名の規則と、構成の判定（PB50 は、system clang の構成の ThinLTO のリンクの入力がこの規則の族の集合のオブジェクトになることを前提にする）。
- PM24（Wave 2）: 定数出力の直接下降（PM26 の効果の前提）。PM23（Wave 1）: 単一バッファの読み込み（PM27 の前提）。PR49（Wave 1）: GPU の経路の回復と `Gpu.last_backend ()` の確認（PR51）。
- PX05（Wave 0）: 是正したハーネス（`build-std-warm`、`copyStdCache`）。PB51（Wave 1）: キャッシュの掃除の方式（PB48・PB50 のキャッシュの項目が増えるときの前提）。
- GA21・GA22・GA24（Wave 0）: Reference の `docs/compiler/cli.md` のキャッシュの表の `units/`・`thinlto/` の行（GA21）、Reference のページの改名の同期（GA22。PM26・PM27・PR52 のページの `check-docs.mjs` の前提）、`tests/bindings.mjs` を `ci.yml` で走らせること（GA24）。

### 後続に提供するインターフェース

- 性能改善計画（改訂 2）の完了時の実測（`target/perf/PW03-after` と、各 Wave の実測の出所）。本計画で残る劣後（`inflate`・`deflate_default`・dijkstra の速度、`binary_trees` など）と、`blocked` のまま残る子チケットを次の計画で扱うための記録。

## 設計

- **取捨選択（D1・D6）**: 統合するトレインのブランチで、`target/perf/PW02-after` と承認の状況から、子チケットごとに次の 4 つのどれかを決める。PW02 で `blocked` にした子チケット（PM25・PR50 など）も、ここで判断する。

  | 結論 | 条件 | 状態と記録 |
  | --- | --- | --- |
  | 進める | 要承認の決定事項の承認（または委任による決定）があり、PW02-after で効果の前提が崩れていない | `todo` のまま、トレインで実装する |
  | 承認の要らない Phase 1 だけ進める | PB48・PB49・PB50・PR54 で、Phase 2 以降の承認がない | `todo` のまま Phase 1 を実装し、各子チケットの規則で閉じる（下の一覧） |
  | `rejected` | 再計測で効果の見込みがなくなった、前提が崩れた、または承認しないと決まった | 理由を書いて `_completed/` へ移し、このチケットの依存と、そのチケットへのリンク（弱い依存を含む）を同じコミットで直す |
  | `blocked` | 承認がまだない、または計測の環境がない | 理由と次に判断する時機を書き、このチケットの依存と子チケットの表から外す。`todo` のままにしない |

  - Phase 1 だけで閉じる場合の状態:
    - PB48: 族の表とテキストの関数は `#[cfg(test)]` に置いたまま main に入れない（PB48 の D7）。計測の記録を PB48 に書いて `blocked`（承認待ち）にするか、S5 に当たれば `rejected` にする。
    - PB49: 再計測・判定・試作（試作はマージしない。PB49 の D5）。D4 を満たさなければ `rejected`、満たせば D1 の承認を求め、承認がなければ `blocked`（PB49 の S6）。
    - PB50: 比較ベンチマーク（`build-edit-body` の `-O3` と algorithm の編集の系列）を入れる。S1 に当たれば Phase 2 を行わずに `done`、D1 の承認がなければ `blocked`、承認しないと決まれば `done`（PB50 の D6）。
    - PR54: 計測と、効果を確かめられた場合の案 A（D2）を入れて閉じる。Phase 2 は承認の後に新しいチケットにする（PR54 の D6）。
  - 子チケットの前提で判断が分かれるもの:
    - PM26: PM24 が `rejected` なら、効果は 1 モジュールあたり数十 B に留まるので、見送りを判断する。PM24 が `blocked`（PW02 の S5 など）なら、この取捨選択で PM24 も進めるか（状態を `todo` に戻し、このチケットの依存と子チケットの表へ移す。PM26 はその完了の後の計画で選ばれる）、PM26 を `blocked` にする。
    - PM27: PM23 が `rejected` なら、依存を直すか `rejected` にする（PM27 の着手条件）。
    - PR51: PW02-after の `gpu-map2-f32-1m` の Vulkan の行で、1024² の往復のうちカーネル以外の時間が半分を超えるなら、進める前に報告する（PR51 の着手条件）。Vulkan のある専用機がなければ `blocked`。
    - PB48: 着手条件で PM25・PR50 が `done`・`rejected`、または承認待ちの `blocked`（Wave 2 から外れた）であることを求める（PB48 の着手条件）。`blocked` の PM25・PR50 を後で入れて `numeric` の入口が増えたら、PB48 の族の規則の単体テストが捉える。
    - PR52: 融合（Phase 1・2）と項目 A は独立している。融合を見送る場合も、項目 A だけを進めるかを別に決める（PR52 の D7。S3 は融合の効果の判定で、項目 A の停止条件は S5）。
    - PR53: 承認は不要だが、unit に分けるビルドで作り直す unit が増える場合（PR53 の S5）は判断を仰ぐ。増える見込みなので、判断の時機を決めておく。
  - 記録の置き場所: 結論はこのチケットの決定事項（D7 として追記）と、見送る子チケットの決定事項に書く。この記録はトレインのブランチの最初のコミット（親チケットのコミット）にする。台帳（`_perfs/README.md`）は締めくくりのコミットで直す。
- **レーン（D5）**: `repo-kb train` の模擬では、9 件が 1 つの連結成分になり、1 つのレーンに PR52 → PR53 → PR54 → PB49 → PB48 → PR51 → PM26 → PM27 → PB50 の順に並ぶ。
  - コードのファイルだけで、7 件がつながる: `src/driver.rs`（PB48・PB49・PB50・PM26）、`src/llvm.rs`（PB48・PR52・PR53・PM27）、`tests/os.mjs`（PM26・PM27）、`tests/codegen_units.mjs`（PB49・PR53）、`src/driver/units.rs`・`src/llvm_split.rs`・`tests/lto.rs`（PB49・PB50）、`src/llvm/emitter_expr.rs`（PR52・PR53）。
  - PR51 と PR54 は章の原稿だけでつながる: PR51 は `docs/architecture/02-build-cache-and-platform.md`（PB48・PB49・PB50・PM26）と `docs/language/05-control-and-expressions.md`（PR52・PR54）、PR54 は `docs/language/05-control-and-expressions.md`（PR51・PR52）と `docs/architecture/03-frontend-and-types.md`（PR53）。章の原稿は `scripts/repo-kb/train.mjs` の共有の合成ホットスポット（生成後の `docs/language.md`・`docs/architecture.md` など）ではないので、レーンをつなぐ。
  - 順序のうち弱い依存が決めるのは、PB49 → PB48 → PB50（PB48 の `(PB49)`、PB50 の `(PB49)`・`(PB48)`。分割の規則を 1 つにし、PB49 の再計測を Wave 2 の after と同じ状態で行う）と、PR52 → PR53（PR53 の `(PR52)`。`src/llvm/emitter_expr.rs` を順に変え、独立したレビューの後に同じファイルを変えるコミットを続けない）だけである。PR52 が先頭なのは、項目 A のために優先度が P2 で、CI の範囲が狭く規模が M だからである。PR54・PR51・PM26・PM27 の位置も `repo-kb train` の並べ方（優先度 → CI の範囲 → 規模 → ID）によるもので、意味の順序はない。
  - PR52・PR53・PR54 は PB49 より先に並ぶが、PB49 が測る regex・deflate・dijkstra と合成のプロジェクト（`benchmarks/build/generate.mjs`）は、`Array`・`List` の callback（`map`・`fold` など）、`dyn`、`Map`・`Set` を使わない（起票時の確認）ので、計測の対象のプログラムの IR は変わらない。子チケットの before は、トレインの中のそのコミットの親コミットで取り、先に入った子チケットを記録に書く。
  - 取捨選択の後に `repo-kb train` を計画し直し、その出力に従う（見送る子チケットがあると、レーンが分かれることがある）。Wave の外のチケットを `--exclude` で外すことはしない（外したチケットのファイルがロックされ、Wave の子チケットまで選ばれなくなる。`scripts/repo-kb/train.mjs:309-315`・`:340-343`）。
- **自動 ThinLTO の閾値などの扱い（D3）**: 自動 ThinLTO の閾値（192 KiB、`AUTO_THINLTO_MIN_BYTES`）、`--lto` を指定しないビルドの既定の LTO の方式、同梱ツールチェーンでの自動 ThinLTO の有効化は、この計画のどのチケットも変えない。PB49 は分割の規則だけ（単一モジュールへの切り替えを D2 で採らない）、PB50 は分割の粒度だけ、PB48 は IR の大きさだけを変え、GA21 は文書だけを直す。
- **CI**: トレインの PR に `ci:full` を付ける。PB48・PB49・PB50・PR51・PM27 は `src/runtime/`、キャッシュ、子プロセス、複数ホストのどれかに触れ、PB48 は `windows.yml`（`lld-link`）と `vscode.yml`（`smoke.mjs --discover`）、PM26 は `targets.yml`・`windows.yml`・`vscode.yml` で走るスイートが要る。`ci:full` を要する子チケットをどれも進めない場合でも、PR52（`tests/benchmark_apps.mjs`・`run-apps.mjs --quick`・`tests/trap_return.mjs`）、PR53（`tests/codegen_units.mjs`・`tests/fast_backend.mjs`）、PR54（std の doctest）の検査は `targets.yml`（と `windows.yml`）でだけ走るので、`ci:targets` を付ける（PM26 を含むなら `ci:full`）。
- **独立レビュー**: PB49（Phase 2 を行う場合）・PB50（Phase 2 を行う場合）・PR53・PM27 は、PR の前に独立したレビュアーのレビューを 1 回受ける（決定性と健全性、所有権の規則）。
- **共有の合成ホットスポット**: `docs/benchmarks.md`・`docs/language.md`・`docs/architecture.md`・`_perfs/README.md` は子チケットのコミットでは直さない。章の原稿は各子チケットのコミットで直し、`node scripts/gen-docs.mjs` の再生成、公開値の記録、台帳の更新は締めくくりのコミットで 1 回だけ行う（G70）。

## 実装手順

1. **変更**: このチケット（決定事項、依存、子チケットの表）と、見送る子チケットのファイル（状態と決定事項）。**内容**: 設計の取捨選択を行い、子チケットごとの結論・理由・根拠の値の出所・次に判断する時機を、このチケットの決定事項（D7）に表で書く。`rejected` の子チケットは `_completed/` へ移してリンクを直し、`blocked` の子チケットはこのチケットの依存と子チケットの表から外す。この記録はトレインのブランチの最初のコミットにする。**確認**: `node scripts/repo-kb.mjs build`（警告なし）。`node scripts/repo-kb.mjs train --limit 9 --lanes 5` の selected が、進める（Phase 1 だけを含む）と決めた子チケットだけであること。Wave の外の todo のチケット（たとえば GA26 が残っている場合）も同じ計画に出て、件数の上限で子チケットを押し出しうるので、進める子チケットがすべて入らなければ `--limit` を上げる（ほかのチケットが選ばれたら、その扱いを決定事項に書く。`--exclude` は使わない）。
2. **変更**: なし。**内容**: 手順 1 の `repo-kb train` の出力でレーンと順序を確かめる（設計のレーンから、見送った子チケットを除いた順になる）。Wave 3 の before は `target/perf/PW02-after` で、`target/perf/PW03-before` は D4 の例外（PW02 の after を測ったコンパイラに含まれない Wave の外のコンパイラの変更が、このトレインの起点の `main` にあり、計測対象に効く場合）でだけ作る。**確認**: 同上の出力。
3. **変更**: 子チケットの各ファイルと、それぞれの「主な影響ファイル」。**内容**: レーンの順に、子チケットごとに 1 つの自己完結したコミットで実装する。
   - 子チケットの before（`target/perf/<ID>-before`）は、トレインの中のそのコミットの親コミットのコンパイラで取る。
   - 各コミットは、子チケットの状態を結果に合わせ（`done`・`rejected` は `_completed/` へ移す。Phase 1 だけで閉じる子チケットは設計の一覧のとおり）、移したファイルへのリンク（このチケット、ほかの子チケット）を直す。`rejected` にした子チケットを依存に持つチケットの依存も、同じコミットで直す（`repo-kb train` は `rejected` の依存を満たされたとみなさない。`scripts/repo-kb/train.mjs:334-335`）。
   - Phase 1 で `blocked` になった子チケット（承認待ち）は、そのコミットでこのチケットの依存と子チケットの表から外す。

   **確認**: 各子チケットの「確認」の手順と T0〜T1。
4. **変更**: なし（レビューの指摘は、該当する子チケットのコミットに入れる）。**内容**: 統合したブランチで T2 を実行し、PB49・PB50（Phase 2 を行う場合）・PR53・PM27 の独立したレビューを受ける。PR51 の GPU のスイートは Vulkan のある専用機で実行する。**確認**: `node scripts/check-pr-ready.mjs`、`cargo clippy --workspace --all-targets -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --workspace`、`sh scripts/check-runtime-includes.sh`（PR51・PM27 は `src/runtime/` を変える）、`cargo build` の後の領域の Node のスイート（テスト計画の表）。
5. **変更**: なし（`target/perf/PW03-after` だけ）。**内容**: Wave 3 の after を、PW02-after と同じ計測機の負荷のない状態で測る。Wave 3 の全コミットを入れた統合したブランチから作ったコンパイラを `target/perf/PW03-compiler/tsuzuri` に写して使う。比較の基準は PW02-after で、D4 の例外で before を測り直した場合は `target/perf/PW03-before` にする。
   - 対象はこの Wave の「計測対象」。子チケットが足した系列（PB50 の `build-edit-body` の `-O3` と algorithm の編集の系列、PR52 の `filter_pipeline`、PR53 の `dyn_random`・`union_random`・`dyn_many`、PR54 の `churn`・`set_churn`）も測る。PB48 の埋め込みランタイムの経路と PM27 の `File.reads` のプローブは、各子チケットの手順の測り方で測る。
   - PR51 の行（`node benchmarks/run-gpu-ops.mjs $T --runs 9 --metrics target/perf/PW03-after`）は、Vulkan のある専用機で測る。
   - 記録は PX01 の形式と PX06 の記録の規約に従う（ソースの識別と PR の番号。PX06 の D10）。

   **確認**:

   ```sh
   node scripts/slot.mjs -- cargo build --release --locked
   mkdir -p target/perf/PW03-compiler && cp target/release/tsuzuri target/perf/PW03-compiler/tsuzuri
   T=target/perf/PW03-compiler/tsuzuri
   shasum -a 256 $T && $T --version && $T toolchain info && git status --porcelain && uptime
   git rev-parse HEAD:src HEAD:crates HEAD:std HEAD:guide HEAD:Cargo.toml HEAD:Cargo.lock
   TSUZURI_ZIG=target/toolchain/zig/zig node benchmarks/run-algorithm.mjs $T \
     --suites deflate,regex,dijkstra --metrics target/perf/PW03-after \
     --out target/perf/PW03-after/algorithm.json --markdown target/perf/PW03-after/algorithm.md
   node benchmarks/run-build.mjs $T --out target/perf/PW03-after --sizes 20,200 \
     --languages tsuzuri --variants build,build-std-warm,build-runtime-cold,build-runtime-warm
   node benchmarks/metrics.mjs size $T --out target/perf/PW03-after --project examples/hello --project examples/io \
     --project benchmarks/algorithm/deflate/tsuzuri --project benchmarks/algorithm/regex/tsuzuri \
     --project benchmarks/algorithm/dijkstra/tsuzuri
   node benchmarks/run-apps.mjs $T --metrics target/perf/PW03-after
   node benchmarks/run-dyn.mjs $T --metrics target/perf/PW03-after   # PR53 を進めなかったら標準出力を dyn.txt に残す
   uptime
   node benchmarks/metrics.mjs report target/perf/PW03-after --baseline target/perf/PW02-after
   ```
6. **変更**: `docs/language.md`・`docs/architecture.md`（再生成）、`docs/benchmarks.md`、`benchmarks/results.md`、`benchmarks/results.html`、`benchmarks/algorithm/README.md`、`_perfs/README.md`、このチケット。**内容**: 締めくくりのコミット。
   - `node scripts/gen-docs.mjs` を 1 回だけ実行し、子チケットの章の原稿の変更を `docs/language.md`・`docs/architecture.md` に反映する。
   - Wave 3 の before / after の表と、子チケットが渡す値（「ドキュメント」の公開値の一覧）を、計測機・ソースの識別と PR の番号・コンパイラと clang の版・生データの保存先とともに書く。公開値の書き方は `.github/instructions/benchmarks.instructions.md` に従う（`docs/benchmarks.md` の生成された表の値を変えるなら `docs/benchmarks-data/*.json` を直して `node scripts/gen-docs.mjs` で作り、`benchmarks/results.html` は表と図のデータの両方を直す）。
   - 実装手順 5 の `report` の表を、コンパイラの SHA-256・ソースの識別・前後の負荷とともに、このチケットの完了の記録（締めくくりで足す節）に貼る。
   - 台帳（`_perfs/README.md`）の Wave 3 の子チケットと PW03 の行を直し、第6フェーズの節に性能改善計画（改訂 2）の完了の記録を書く: 「Wave ごとの実測」に Wave 3 の before / after の出所（`docs/benchmarks.md` の節と、このチケットの完了の記録へのリンク）と、見込み（この「現状と計測」）との違いを 1 行で書き、残る劣後と、`blocked` のまま残る子チケットとその理由を書く。数値は写さない（PX06 の D6）。
   - このチケットを `done` にして `_completed/` へ移し、移したファイルへのリンクを直す。トレインの PR の説明に、Wave 3 の Tsuzuri-Reference の PR と、どのワークフローでも走らない GPU のスイートの結果（コマンド、デバイス、能力の行、結果の要約）を書く。

   **確認**: `node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`、`node scripts/repo-kb.mjs build`（警告なし）、`node scripts/repo-kb.mjs verify`、`node scripts/check-pr-ready.mjs`。

## テスト計画

共通の下降を変える PR52・PR53 と、`std` を変える PR54 は、native と WASM の `-O0`・`-O3`（fast バックエンドは `-O0` だけ）で確かめる（AGENTS.md）。生成 IR の決定性は各子チケットのテストで確かめる。進めない子チケットの行は除く。

| 子チケット | スイート・検査 | 走る場所 |
| --- | --- | --- |
| PB49・PB50 | `tests/lto.rs`（決定性: `TSUZURI_JOBS`・`TSUZURI_THREADS` が 1 と 8、キャッシュが空と温まった状態。温まった状態は、1 回ビルドしたキャッシュから whole-build の項目（ルート直下の 64 桁の 16 進の名前）だけを消したもので、同じ設定でのビルドのやり直しは whole-build のキャッシュに当たって分割を通らないので標本にしない。比べるのはキャッシュあり同士で、`--no-cache` とは実行結果だけを比べる）、`src/llvm_split.rs` の単体テスト | `ci.yml`（`rust` のスライス） |
| PB49・PB50・PR53 | `tests/codegen_units.mjs`（編集の局所性、分割したビルドの `dyn`） | `targets.yml`（strings-tools）・`windows.yml` |
| PB49・PB50 | `tests/pgo.mjs`（`--lto thin` と PGO） | `targets.yml`（strings-tools） |
| PB50 | `tests/benchmark_report.mjs`（`build-edit-body` の記録の形） | `targets.yml` |
| PB48 | `tests/prebuilt_runtime.mjs`（族の集合の入力の名前、リンクの入力、Windows の `lld-link` で weak 定義が重ならないこと） | `targets.yml`（strings-tools）・`windows.yml` |
| PB48 | `tests/prebuilt_runtime.rs` | `ci.yml`（`rust` の `suite_codegen`） |
| PB48 | `node scripts/toolchain/smoke.mjs <アーカイブ> --discover`（事前ビルドの照合が外れても全体を使うこと。PB48 の S3・D6） | `vscode.yml` |
| PB48 | `tests/decimal_fast_path.mjs`・`tests/fixed_point.mjs`・`tests/rational.mjs`／`tests/display_parse.mjs`／`tests/numeric_casts.mjs`、`suite_numeric` | `ci.yml`・`targets.yml`・`windows.yml`／`targets.yml`・`windows.yml`／`windows.yml`、`ci.yml`（`rust`） |
| PB48 | `tests/display_parse_exhaustive.mjs --baseline-runtime <soft-format の集合のテキスト>` | 手元（CI は既定の baseline で `targets.yml`・`windows.yml`） |
| PM26 | `tests/io.mjs`・`tests/host_imports.mjs`・`tests/host_bindings.mjs` | `targets.yml` の strings-tools（`tests/compact_strings_modes.mjs` の quick。`host_bindings.mjs` は `windows.yml` でも） |
| PM26 | `tests/os.mjs`（段 18 の WASI のエクスポートが変わらないこと）・`tests/wasm64.mjs`・`tests/tzroutine_wasm.mjs` | `ci.yml` |
| PM26 | `tests/bindings.mjs` | `ci.yml`（GA24 の後。GA24 が入っていなければ、手元の結果を PR の説明に書く） |
| PM26 | `tests/fast_backend.mjs wasm` | `targets.yml`（fast） |
| PM26 | `tests/net.mjs`・`tests/net_wasm.mjs` | `vscode.yml` |
| PM26 | `tests/wasm_threads.mjs` | `windows.yml` |
| PM27 | `tests/strings.rs`・`tests/compact_strings.rs` | `ci.yml`（`rust`） |
| PM27 | `tests/compact_strings.mjs`・`tests/compact_strings_raw.mjs`・`tests/compact_strings_modes.mjs` | `targets.yml`（strings-tools） |
| PM27 | `tests/os.mjs`（native と WASI の `File.reads`、段 16 の ASan・UBSan と確保追跡 `live == 0`、WASI の `--wasm-max-memory 4MiB` のトラップ） | `ci.yml` |
| PR51 | `tests/gpu_spirv.rs`・`tests/gpu.rs`（構造と決定性、ディスクリプタの `flags` のビット。spirv-val は CI では見つからず飛ばす） | `ci.yml`（`rust`） |
| PR51 | `TSUZURI_REQUIRE_SPIRV_TOOLS=1` の `tests/gpu_spirv.rs`（spirv-val）、`tests/gpu_ops.mjs`・`tests/gpu_runtime.mjs`・`tests/gpu_vulkan_language.mjs`（実機）、`tests/gpu_vulkan.mjs`（合成ライブラリでの格子の分割）、厳密な `f32` の照合（適合プローブを通る実装） | どのワークフローでも走らない。Vulkan のある専用機（と手元）の結果を PR の説明に書く |
| PR52 | `tests/arrays.rs`（融合の `pr52_multi_stage_array_pipeline_fusion` と、項目 A の `pr52_named_function_read_callback_adapter`。native・Wasm32 × `-O0`・`-O3`、fast バックエンドの `-O0`、`Domain.run`） | `ci.yml`（`rust`） |
| PR52（項目 A） | `tests/effects_higher_order.rs`（`@no_alloc` の関数の中で、確保しない名前つきの関数を渡す `Array.fold` が `check` を通り、確保する関数や部分適用を渡す形は今と同じく `E1031` であること） | `ci.yml`（`rust`） |
| PR52 | `tests/trap_return.mjs`（`--trap-mode return`） | `targets.yml`・`windows.yml` |
| PR52 | `tests/benchmark_apps.mjs`（11 種目）・`node benchmarks/run-apps.mjs --quick` | `targets.yml`（strings-tools） |
| PR53 | `tests/dyn_dispatch.rs`（`suite_types`。`Backend::Fast` を含む）・`tests/features.mjs` の `dyn_dispatch` | `ci.yml` |
| PR53 | `tests/fast_backend.mjs` | `targets.yml`（fast）・`windows.yml` |
| PR54 | `tests/map_set.rs`・`tests/map_set_chunks.rs`、`tests/features.mjs` の `map_set`・`map_set_chunks`、`tests/debugger.mjs` | `ci.yml` |
| PR54 | std の doctest（`tsuzuri test --doc std` の `-O0`・`-O3`） | `targets.yml`（strings-tools の Documentation examples）だけ |
| 全体 | 計測（速度・サイズの閾値は CI の合否にしない） | 専用の計測機（PR51 は Vulkan のある専用機）だけ |

- `targets.yml`・`windows.yml`・`vscode.yml` は、PR では `ci:full`（または該当する `ci:*`）のラベルがあるときだけ走る。Wave 3 の PR は `ci:full` を付けるので、表の行はすべて走る（設計の CI）。
- `node scripts/gen-docs.mjs --check`・`node scripts/check-cli-docs.mjs` は `docs.yml` で走る（`docs/`・`README.md` を変える PR）。

## ドキュメント

- 章の原稿は各子チケットのコミットで直し、`node scripts/gen-docs.mjs` は締めくくりのコミットで、統合したブランチに 1 回だけ実行する（G70。`docs/language.md`・`docs/architecture.md` は直接編集しない）。直す箇所は各子チケットの「ドキュメント」の節が正で、起票時の箇所は次のとおり。
  - PB48: `docs/architecture/02-build-cache-and-platform.md` の「事前ビルドしたランタイム（PB01）」。
  - PB49・PB50（Phase 2 を行う場合）: `docs/architecture/02-build-cache-and-platform.md:20`、`docs/language/01-overview-and-declarations.md:59`（GA21 が直した記述に書き足す）。
  - PM26: `docs/language/02-io-trap-debug-test.md:39-43`、`docs/architecture/02-build-cache-and-platform.md:382`、`docs/architecture/05-llvm-wasm-and-abi.md:160`・`:205-206`、`docs/stability.md` の「既知の例外」。
  - PM27: `docs/architecture/04-ownership-and-lowering.md:320`、`docs/language/02-io-trap-debug-test.md:101-110`。
  - PR51: `docs/language/05-control-and-expressions.md:697`（`Gpu.Auto` の定数を変えたら `:759` も）、`docs/architecture/02-build-cache-and-platform.md:255`・`:262-263`。
  - PR52: `docs/architecture/04-ownership-and-lowering.md:437`（融合）。項目 A は利用者に見える（`@no_alloc` の関数で受理するプログラムが増える）ので、`docs/language/03-types-and-memory.md:176`（callback の adapter）と `docs/language/05-control-and-expressions.md:829`（`alloc` の規則）も直す（PR52 の D7）。
  - PR53: `docs/architecture/03-frontend-and-types.md:600-607`、`docs/language/01-overview-and-declarations.md:1389`（性能の特性の 1 文。PR53 の D9）。
  - PR54: `docs/language/05-control-and-expressions.md:930-931`、`docs/architecture/03-frontend-and-types.md:376-378`、`README.md:173`（どれも Phase 2 を行う場合。案 A だけなら外側の探索の形だけを書く）。
- 公開値（締めくくりのコミットで `docs/benchmarks.md`・`benchmarks/results.md`・`benchmarks/results.html`・`benchmarks/algorithm/README.md` に書く。実装手順 6）:
  - Wave 3 の before / after の表と、子チケットの before / after（PB48・PB49・PM26・PM27 の値を含む）。
  - PB50: 多言語の表（`docs/benchmarks.md:331-342`）に「1 モジュール本体編集（`-O3`）」の列を足し、比べる相手の条件（Rust の増分の有無、Go の `GOCACHE`、C の make の増分）を書く。
  - PR51: `docs/benchmarks.md:279-282` の GPU の項と、`benchmarks/results.md` §8.3 の行列積の値（MoltenVK の版を書く）。
  - PR52: apps に `filter_pipeline` を足した場合は、apps の幾何平均の対象が 11 種目になったことを書き、従来の 10 種目の幾何平均も併記する。注記に、参照実装は段ごとに中間配列を作り Tsuzuri は融合で作らないことと、Rust の反復子の連鎖など中間配列を作らない慣用的な書き方が各言語にあることを書く（PR52 の D3。`_perfs/README.md` の「そろえられない差は結果の表に明記する」）。
  - PR53: `benchmarks/results.md:327` の §8.2 の行と「コスト比 `1 : 1.7 : 6.8`」、`docs/benchmarks.md` の動的ディスパッチの項目と足した版の値。注記に、`dyn` の値が脱仮想化の後の値であることと、間接呼び出しの費用は `dyn_many` で測ることを書く。
  - PR54: `benchmarks/results.md:121` の `map_count` と表の注記、`docs/benchmarks.md` の `map_count` の行の構造の記述を、Phase 2 の表現と after の値に合わせる（`benchmarks/run-apps.mjs` の `note` は PR54 が直す）。
  - PR53・PR54 の起票で見つけた古い公開値は、Wave 0 の PX06 が直した（PX06 の D9）。締めくくりは Wave 3 の after の値だけを書く。
- Tsuzuri-Reference: Wave 3 の Reference の PR を 1 つにまとめ、トレインの PR の説明にその PR を書く。更新しない子チケットは、説明にその旨と理由を書く。PM26・PM27・PR52 のページは、GA22（Wave 0）の改名の同期の後に `check-docs.mjs` が通ることを前提にする。通らなければ GA22 の状態を確かめ、改名の同期は Wave 3 では行わない。
  - PB49・PB50（Phase 2 を行う場合）: `docs/compiler/options.md:43`（`--lto` の行の「最大 64 個の決定的なバケット」）。同じ行なので、PB49 → PB50 の順に 1 回で書く。
  - PB50: `docs/compiler/cli.md` の「ビルドキャッシュ機構」の表の `units/`・`thinlto/` の行（GA21 が直した行）は、分割の変更で中身が変わる場合だけ直す。
  - PB48: `docs/compiler/cli.md:524`（`runtime/` の行）は、記述が変わる場合だけ直す（上限の書き方は PB51、`units/`・`thinlto/` の行は GA21 が先に直す）。
  - PM26: `docs/stdlib/sys/io.md:172`、`docs/compiler/webassembly.md`（`:8` と `:82`）、`docs/compiler/stability.md`（「標準ライブラリ拡張に伴う既知の例外」の節）。
  - PM27: `docs/stdlib/sys/file.md`（`File.reads` の説明と関数の表）。`docs/stdlib/sys/os.md` と `docs/stdlib/text/utf8string.md` は、`Os.decode` を変えないので直さない。
  - PR51: `docs/stdlib/numeric/gpu.md:13`・`:85`・`:86`（`Gpu.Auto` の定数を変えたら `:17`・`:193` も）。
  - PR53: `docs/types/type-classes.md` の動的ディスパッチの節（`dyn C` と `Dyn.of`）。
  - PR54: `docs/stdlib/collections/map.md`（`:3`・`:113`・`:115-117`）・`docs/stdlib/collections/set.md`（`:3`・`:103`・`:107`）。Phase 2 を行う場合だけ。
  - PR52: 項目 A は `docs/stdlib/collections/array.md`・`docs/stdlib/collections/list.md` の「コールバックの借用モード」の節と、`docs/expressions/contracts-and-attributes.md` の高階関数の効果の段落（`:208`）を直す（GA22 が改名を直した後のページに重ねる）。融合の拡張は、言語の文書にも書いていない内部の下降なので更新しない。

## 受け入れ条件

- [x] 取捨選択の結果（子チケットごとの結論・理由・根拠の値の出所・次に判断する時機）が決定事項に記録され、子チケットの状態がそれと一致すること（`done`・`rejected` は `_completed/` にあり、`blocked` はこのチケットの依存と子チケットの表から外れている）。
- [x] 進めると決めた子チケットが `done`（S3 でトレインから外したものは `blocked` で、このチケットの依存と子チケットの表から外れている）で、Phase 1 だけで閉じた子チケットが各チケットの規則のとおりの状態であること。
- [x] Wave 3 の before / after の比較表（`node benchmarks/metrics.mjs report target/perf/PW03-after --baseline target/perf/PW02-after`。D4 で測り直した場合は `--baseline target/perf/PW03-before`）が、専用の計測機の値で記録されていること（PR51 の行は Vulkan のある専用機）。
- [x] テスト計画のスイートが表の場所で通り、`ci:full` の CI が通ること。どのワークフローでも走らない GPU のスイートの結果が PR の説明にあること。PB49・PB50（Phase 2 を行う場合）・PR53・PM27 の独立したレビューを受けていること。
- [x] `node scripts/gen-docs.mjs` を統合したブランチで 1 回だけ実行し、`--check` と `node scripts/check-cli-docs.mjs` が通ること。Wave 3 の Tsuzuri-Reference の PR がトレインの PR の説明にあり、変えたページで `check-docs.mjs` が通ること。
- [x] 性能改善計画（改訂 2）の完了の記録（「Wave ごとの実測」の Wave 3 の出所、残る劣後、`blocked` のまま残る子チケット）が第6フェーズの節にあり、このチケットが `_completed/` にあること。

## 落とし穴

- 承認の要る子チケットが多い。承認を待つあいだに、承認の要らない子チケット（PR51・PR52・PR53）と Phase 1 だけでトレインを先に進めるかは、決定事項に記録してから判断する（D2）。PR53 は承認不要だが、unit に分けるビルドで作り直す unit が増える場合（PR53 の S5。実装の本体の編集で dispatch 関数の名前が変わるので、増える見込み）は判断を仰ぐ。
- 見送る子チケットを `todo` のまま残さない。`repo-kb train` は `todo` で依存を満たすチケットをすべて選ぶ（`scripts/repo-kb/train.mjs:321`）。
- `src/llvm.rs` を PB48・PR52・PR53・PM27 が、`src/driver.rs` を PB48・PB49・PB50・PM26 が変えるので、`repo-kb train` はこれらを同じレーンに置く（PM26 は `src/llvm.rs` を変えない）。意味の依存は弱い依存の分（PB49 → PB48 → PB50、PR52 → PR53）だけで、ほかの順序は `repo-kb train` の並べ方に従う。
- PB48 の Phase 1 の族の表とテキストの関数は `#[cfg(test)]` に置く。テストからしか使わない関数を外に置くと、`cargo clippy --workspace --lib --bins -- -D warnings` が `dead_code` で失敗する（PB48 の D7）。
- PB49・PB50 の効果は、ThinLTO を使うビルド（system clang の自動 ThinLTO と、明示の `--lto thin`）にだけ出る。VSIX の利用者の既定の `-O3` は単一モジュールなので、利用者全体の改善として書かない。
- `TSUZURI_CLANG` に置く計測用のラッパーは、ファイル名を `clang` か `clang-<数字>` にする。ほかの名前では、自動 ThinLTO が黙って無効になる（PB49・PB50 の落とし穴）。
- 計測の途中でビルドを中断すると、キャッシュの保存のロックが残る。GA18（Wave 1）の後も 10 分より新しいロックは残るので、中断したら計測用のキャッシュを作り直す。
- PR52 が apps に 11 種目目を足すと、10 種目を前提にした `tests/benchmark_apps.mjs` と apps の幾何平均が変わる。PR52 のコミットでテストを直し、公開値は締めくくりで 10 種目の幾何平均と併記する。

## 対象外

- 性能改善計画（改訂 2）で見送った施策（B-05 の独自 MIR と libLLVM・lld の同梱、S-04 の `optsize` の付与、S-05 の共有ランタイムの動的リンク、R-04b の協調行列のカーネル）と、取り下げた施策（R-01 の `& DFA_MASK` の除去、R-03 の `Map` の `rc == 1` での更新、M-02 の `heap-small` のスラブの段階成長とストリーミング。どれも既存の実装と重なるか、前提が誤りだった）。R-04c の GPU 常駐バッファと `Tensor` の融合は、言語の変更として `_features` で扱う（未起票）。
- 自動 ThinLTO の閾値（192 KiB、`AUTO_THINLTO_MIN_BYTES`）の変更、`--lto` を指定しないビルドの既定の LTO の方式の変更、同梱ツールチェーンでの自動 ThinLTO の有効化。この計画のどのチケットも扱わない（PB49 は D2 で単一モジュールへの切り替えを採らず、PB50 は分割の粒度だけ、PB48 は IR の大きさだけを変え、GA21 は文書だけを直す。D3）。変える場合は、PB43 が同梱ツールチェーンを外した理由を確かめてから、要承認の別のチケットとして起票する。

## 決定事項

- **D1（既定案。起票時、委任で決定。2026-12-15 に結論の種類を改めた）**: 性能改善計画（改訂 2）の Tier B の 9 件を Wave 3 とし、Wave 2 の後の再計測で取捨選択する。子チケットごとの結論は「進める」「承認の要らない Phase 1 だけ進める」「`rejected`」「`blocked`」の 4 つで、条件と記録の仕方は設計の取捨選択の表のとおりとする。`todo` のまま残さないのは、`repo-kb train` が次のトレインで選ぶためである（`scripts/repo-kb/train.mjs:321`）。`blocked` の子チケットは、このチケットの依存と子チケットの表から外し、後で進めるときは、その時点の親チケット（次の計画の Wave の親）の依存と子チケットの表へ移し、子チケットの「親」の欄も直す。取捨選択の結果は D7 として追記する。
- **D2（既定案。起票時、委任で決定）**: Wave 3 は既定で 1 つのトレインにまとめる。承認の時期が子チケットごとに大きく異なる場合に限り、このチケットのもとで複数のトレインに分けてよい（その判断を決定事項に記録する）。
- **D3（既定案。2026-12-15、委任で決定）**: 自動 ThinLTO の閾値（192 KiB、`AUTO_THINLTO_MIN_BYTES`）の変更、`--lto` を指定しないビルドの既定の LTO の方式の変更、同梱ツールチェーンでの自動 ThinLTO の有効化は、この計画のどのチケットも扱わない（対象外）。PB49 は分割の規則だけ（D2 で単一モジュールへの切り替えを採らない）、PB50 は分割の粒度だけ、PB48 は IR の大きさだけを変え、GA21 は文書を HEAD の実装に合わせるだけである。変える場合は、PB43 が同梱ツールチェーンを外した理由を確かめてから、要承認の別のチケットとして起票する。理由: どれも既定の出力と VSIX の利用者のビルドを変える判断で、起票時の計画とこの計画の子チケットのどれにも、その根拠の計測がない。
- **D4（既定案。2026-12-15、委任で決定）**: Wave 3 の before は、PW02 が締めくくりで測る `target/perf/PW02-after` とし、`target/perf/PW03-before` は作らない。子チケットの before は、トレインの中のそのコミットの親コミットで取り、子チケットごとの効果の比較だけに使う（`filter_pipeline`・`dyn_random`・`build-edit-body` など、子チケットが足す系列はその子チケットの before で測る）。ただし、前の Wave の締めくくりで after を測ったコンパイラ（`target/perf/PW02-compiler/tsuzuri`）に含まれない、Wave の外のコンパイラの変更（GA25 の修正など。前の Wave のトレインの起点より後に `main` へ入ったもの）が、このトレインの起点の `main` にあれば、完了の記録に書く。この Wave の計測対象に効く変更なら、その変更を含む `main` のコンパイラで同じ指標を測り直して `target/perf/PW03-before` とし、理由を書く（PW01 の着手条件と同じ扱い）。理由: Wave の比較の基準を前の Wave の after に揃え、同じ状態を二度測らない。
- **D5（既定案。2026-12-15、委任で決定）**: レーンは `repo-kb train` の模擬のとおり 1 つで、PR52 → PR53 → PR54 → PB49 → PB48 → PR51 → PM26 → PM27 → PB50 の順にする（設計）。意味のある順序（PB49 → PB48 → PB50、PR52 → PR53）だけを子チケットの弱い依存で表し、PM26・PM27 には弱い依存を付けない（隣の子チケットとの意味の順序がない）。`repo-kb train --exclude` で Wave の外のチケットを外すことはしない（外したチケットのファイルがロックされ、Wave の子チケットまで選ばれなくなる。`scripts/repo-kb/train.mjs:309-315`・`:340-343`）。章の原稿だけでつながる PR51・PR54 を別のレーンに分けることはしない（`repo-kb train` の計画と食い違わせない）。
- **D6（既定案。承認不要の判断の記録。2026-12-15、委任で決定）**: 承認の要る子チケットのうち PB48・PB49・PB50・PR54 は、各子チケットの承認の欄のとおり、Phase 1（計測・試作・表現を変えない部分）を承認なしでこのトレインで進めてよい。Phase 1 は既定の出力を変えないか（PB48 の Phase 1 のコードは `#[cfg(test)]` に置いて main に入れない。PB49 の試作はマージしない）、変えても承認不要の判断を各子チケットに記録した範囲（PB50 の比較ベンチマーク、PR54 の案 A。PR54 の D2）に留まる。Phase 2 以降は、各子チケットの D1 の承認の後に行う。
- **D7（2026-12-16、Wave 3 着手時取捨選択）**: `PW02` 完了（`877dc284`、`target/perf/PW02-after`、全 2,723 行 `dirty: false`）および 2026-12-16 の利用者による `PW03` 完遂指示（要承認項目 D1 への明示的承認）に基づき、子チケット 9 件の取捨選択を以下のとおり決定した（Wave 外の `E28` は `.tzlib` パッケージ機能であり Wave 3 対象外のため本トレインへ含めない。`--exclude` は使わない）。各条件付きチケットの Phase 1 停止条件（`PB49` D4、`PB50` S1〜S3、`PR54` S1 等）に該当した場合は、各子チケットのコミットで規定どおり `rejected` または Phase 1 完了へ切り替える。

  | ID | 結論 | 承認 | 根拠の値の出所（`PW02-after` / `PW01` 引き継ぎ） | 次に判断する時機 |
  | --- | --- | --- | --- | --- |
  | `PR52` | 進める（項目 A + Phase 1・2） | 不要（D5・D7） | 名前つき関数 callback 確保（5.5× 遅延）と 3 段パイプライン融合の前提維持 | – |
  | `PR53` | 進める（全フェーズ） | 不要（D6。S5 再ビルド範囲は実測確認） | `PW02-after/dyn.txt`: `dyn` 15.354 ms 対 `union` 3.815 ms・`generic` 2.280 ms（6.73×） | S5 に該当する場合のみ再判断 |
  | `PR54` | 進める（Phase 1 + Phase 2） | D1 承認済（2026-12-16） | `PW02-after/apps.jsonl`: `map_count` 4.481 ms 対 Rust 3.505 ms（20 回・45,056 B） | Phase 1 計測で S1 に該当時は案 A のみ／見送り |
  | `PB49` | 進める（Phase 1 D4 再計測 → 通過時 Phase 2） | D1 承認済（2026-12-16） | `PW01` `PB46` 引き継ぎ: 支配ユニット `u00005.ll` 533.5 ms / `u00008.ll` 481.2 ms | Phase 1 で D4 不達なら `rejected` |
  | `PB48` | 進める（Phase 1〜3） | D1 承認済（2026-12-16） | `PM25`・`PR50`・`PB47` `RuntimeJobs` 完了済（`numeric.ll` `!N` 549・`#N` 29） | S5 に該当時は見送り |
  | `PR51` | 進める（Phase 1 SPIR-V/Vulkan + Phase 2 WGSL/WebGPU） | 不要（D9） | `PW02-after/gpu-ops.jsonl`: `map2` Vulkan 1.940 ms / `1024²` roundtrip 7.885 ms = **24.6% < 50%**、M1 Max MoltenVK 1.4.2 稼働可 | S1 に該当時は見送り |
  | `PM26` | 進める | D1 承認済（2026-12-16） | `PW02-after/size.jsonl`: `hello wasm32` `-O3` 4,547 B・`-Oz` 3,455 B（残余 CODE は `tsuzuri_alloc`/`free` のみ） | – |
  | `PM27` | 進める → `done` | D1 承認済（2026-12-16） | `PM23` 単一バッファ読込み完了済（`File.reads` ASCII ゼロコピー引き継ぎ実装） | – |
  | `PB50` | 進める → Phase 1 のみ完了（`done`、Phase 2 は S1/S2/S3 により見送り） | D1 承認済（2026-12-16） | Phase 1 実測で Tsuzuri `-O3` 編集 422.1 / 992.8 ms が Rust・C++・Go を下回り、`regex`/`deflate`/`dijkstra` も `PB49` 後に全モジュール分離済のため D6 に従い `done` | – |

## 完了の記録（2026-12-16）

### 計測環境とソース識別（記録の規約 1・2）

- **Wave 3 トレイン PR**: `#328`（起点 `origin/main` = `877dc284` [`PW02` `#327` マージコミット]、Wave 外の変更なしのため `PW03-before` は作成せず `target/perf/PW02-after` を基準とした［D4］）
- **Tsuzuri-Reference PR**: `tatsuya-midorikawa/Tsuzuri-Reference#55`（13 ページ同期、`check-docs.mjs` + `check-cli-docs.mjs` 通過、CI `verify` 通過・`c8a7614` マージ済）
- **計測機**: Apple M1 Max（10 コア, arm64, macOS 27.2.1）
- **コンパイラ**: `target/perf/PW03-compiler/tsuzuri`（版 `tsuzuri 2026.12.14+stable.1`、SHA-256 `cb118a3209bfe086bf008214d19ee7d56bdf7b176252a174db48ad41fcecbfb3`）
- **ツール構成**: `distribution: none`（開発構成 Apple `ld`）、Apple Clang 21.0.0（`/usr/bin/clang`）、`/opt/homebrew/bin/wasm-ld`、`/opt/homebrew/opt/llvm@21/bin/llvm-objdump`、Node.js `v20.19.6`（`run-apps.mjs`・`wasm64` は `v24.21.0`）、MoltenVK 1.4.2（`vulkan-loader 1.4.363.0`）、`wgpu-native 29.0.1.1`、`spirv-tools 1.4.363.0`
- **ソースツリー識別（`git rev-parse HEAD:src HEAD:crates HEAD:std HEAD:guide HEAD:Cargo.toml HEAD:Cargo.lock`）**:
  - `src`: `a8b9a3d4a3369571668571ed7abb03625d784c85`
  - `crates`: `88ad8a0c076c596b4aba1d876089b30e26350339`
  - `std`: `4d7adfa791edcdf11c0a0fdf3c15581e617e8d7d`
  - `guide`: `99f96874e6acde8d434b0a7ad795a3dddecb646e`
  - `Cargo.toml`: `34233528ee5ec5a076e76ff4961444fa13f694ed`
  - `Cargo.lock`: `cc9a51e3395a56916ccf890a39198987f21bf659`
- **生データ保存先**: `target/perf/PW03-after`（全 2,886 行 `dirty: false`、開始 `13:10 up 7 days, 18:43, load averages: 17.12 29.72 52.65` → 終了 `13:43 up 7 days, 19:17, load averages: 14.25 16.47 20.70`）

### 起票時見込みと実測の比較

| 指標 | `PW02-after`（before） | Wave 3 見込み | `PW03-after`（after） | 主な子チケット・所見 |
| --- | ---: | ---: | ---: | --- |
| `deflate` `-O3` ビルド（自動 ThinLTO） | 1,075.6 ms | PB49 次第 | **911.4 ms**（−15.3%） | `PB49` D3(a)（`Main.tz` 1 行編集 −41.8%、0 B 増） |
| 編集後 `-O3` 再ビルド（20 / 200 mod） | 未計測 | 500〜800 ms（regex） | **422.1 / 992.8 ms**（regex `Main.tz` 619.2 ms） | `PB50` Phase 1（Rust/C++/Go 超。Phase 2 は S1/S2/S3 で見送り） |
| 埋め込みランタイム（`examples/io -g -O3`） | 全体 1.35 MiB | −0.5〜−0.8 s | **−22.1%**（`numeric-soft-format` −39.1%） | `PB48`（6 族決定論分割・`wasm-ld`/Windows `lld-link` 検証済） |
| `examples/hello` `wasm32 -O3` / `-Oz` | 4,547 / 3,455 B | 150〜250 B | **194 / 194 B**（`CODE` 82 B、`DATA` 0 B） | `PM26`（見込み達成、−95.7%） |
| `File.reads` ASCII ピーク RSS | 201.8 MiB (100 MiB) | −1 MiB / MiB | **101.8 MiB**（1 MiB: 4.14 → 3.16 MiB） | `PM27`（見込みどおり −1.00 MiB/MiB） |
| `Gpu.matmul_relaxed` 1024²（MoltenVK） | 7.885 ms (roundtrip) / 5.706 ms (Auto) | 2.4〜2.9 ms | **4.134 ms** (roundtrip) / **3.068 ms** (warm) / **3.031 ms** (Auto) | `PR51`（純 GPU カーネル 4.11×、MoltenVK 転送・同期が下限） |
| `apps/filter_pipeline`（1M `map\|>filter\|>fold`） | 1.40〜1.43 ms（模擬） | 0.61〜0.63 ms | **0.574 ms**（1 alloc・9.36 MiB） | `PR52`（見込み超過達成） |
| 名前つき関数 `Array.fold`（200×1M） | 0.50 s（1,001 確保） | 約 0.09 s（0 確保） | **5.31× 高速・確保 0 回** | `PR52` 項目 A（`@no_alloc` 通過・`E1008` 維持） |
| `dyn Shape` ディスパッチ（A14） | 15.354 ms | 約 4.0 ms | **4.600 ms**（`dyn_random` 6.030 ms、`dyn_many` 15.639 ms） | `PR53`（3.34× 高速化、コスト比 `1 : 1.7 : 2.0`） |
| `apps/map_count`（200,000） | 4.481 ms（Rust 3.505） | 3.1〜3.3 ms | **2.922 ms**（16 allocs・36,768 B、Rust 3.583 ms 逆転） | `PR54` 案 B（`SINGLE_LIMIT=1024`、見込み超過達成） |

### `metrics.mjs report` 主要抜粋（`PW03-after` vs `PW02-after`）

`node benchmarks/metrics.mjs report target/perf/PW03-after --baseline target/perf/PW02-after` の主要 Tsuzuri 行（全行は `target/perf/PW03-after` に保存）:

| 種目 | 言語 | variant | target | opt | 指標 | before 中央値 | after 中央値 | after/before | 広がり | 判定 |
| --- | --- | --- | --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| algorithm/deflate-build (955) | tsuzuri | build-cold | native | O3 | wall_time (ms) | 1075.567 | 911.375 | 0.847 | 204.947 | 差なし |
| algorithm/dijkstra-build (733) | tsuzuri | build-cold | native | O0 | wall_time (ms) | 331.007 | 280.507 | 0.847 | 196.096 | 差なし |
| algorithm/regex-build (1684) | tsuzuri | build-cold | native | O3 | wall_time (ms) | 1093.079 | 1190.116 | 1.089 | 211.078 | 差なし |
| apps/closure_pipeline (1000000) | tsuzuri | default | native | O3 | wall_time (ms) | 1.622 | 1.627 | 1.003 | 0.062 | 差なし |
| apps/filter_pipeline (1000000) | tsuzuri | default | native | O3 | wall_time (ms) | - | 0.574 | - | - | 片側のみ |
| apps/filter_pipeline (1000000) | tsuzuri | default | native | O3 | alloc_calls (count) | - | 1 | - | - | 片側のみ |
| apps/map_count (200000) | tsuzuri | default | native | O3 | wall_time (ms) | 4.481 | 2.922 | 0.652 | 0.525 | 改善 |
| apps/map_count (200000) | tsuzuri | default | native | O3 | alloc_calls (count) | 20 | 16 | 0.800 | 0 | 改善 |
| apps/map_count (200000) | tsuzuri | default | native | O3 | alloc_bytes (bytes) | 45056 | 36768 | 0.816 | 0 | 改善 |
| dyn/generic (6000000) | tsuzuri | default | native | O3 | wall_time (ms) | - | 2.270 | - | - | 片側のみ |
| dyn/union (6000000) | tsuzuri | default | native | O3 | wall_time (ms) | - | 3.948 | - | - | 片側のみ |
| dyn/dyn (6000000) | tsuzuri | default | native | O3 | wall_time (ms) | - | 4.600 | - | - | 片側のみ |
| dyn/dyn_random (6000000) | tsuzuri | default | native | O3 | wall_time (ms) | - | 6.030 | - | - | 片側のみ |
| dyn/dyn_many (6000000) | tsuzuri | default | native | O3 | wall_time (ms) | - | 15.639 | - | - | 片側のみ |
| gpu-ops/gpu-matmul-f32-512 (134217728) | tsuzuri | vulkan-warm | native | O3 | wall_time (ms) | 1.455 | 0.859 | 0.590 | 0.425 | 改善 |
| gpu-ops/gpu-matmul-f32-512 (134217728) | tsuzuri | vulkan-roundtrip | native | O3 | wall_time (ms) | 1.530 | 0.967 | 0.632 | 0.841 | 差なし |
| gpu-ops/gpu-matmul-f32-1024 (1073741824) | tsuzuri | auto | native | O3 | wall_time (ms) | 5.706 | 3.031 | 0.531 | 4.298 | 差なし |
| gpu-ops/gpu-matmul-f32-1024 (1073741824) | tsuzuri | vulkan-warm | native | O3 | wall_time (ms) | 6.580 | 3.068 | 0.466 | 4.175 | 差なし |
| gpu-ops/gpu-matmul-f32-1024 (1073741824) | tsuzuri | vulkan-roundtrip | native | O3 | wall_time (ms) | 7.885 | 4.134 | 0.524 | 8.308 | 差なし |
| gpu-ops/gpu-matmul-f32-2048 (8589934592) | tsuzuri | vulkan-warm | native | O3 | wall_time (ms) | - | 16.927 | - | - | 片側のみ |
| gpu-ops/gpu-reduce-f32-1m (1048576) | tsuzuri | vulkan | native | O3 | wall_time (ms) | 1.498 | 1.427 | 0.953 | 0.824 | 差なし |
| size/hello | tsuzuri | default | native | O3 | executable_bytes (bytes) | 33768 | 33768 | 1.000 | 0 | 差なし |
| size/hello | tsuzuri | default | wasm32 | O0 | wasm_bytes (bytes) | 7986 | 2102 | 0.263 | 0 | 改善 |
| size/hello | tsuzuri | default | wasm32 | O3 | wasm_bytes (bytes) | 4547 | 194 | 0.043 | 0 | 改善 |
| size/hello | tsuzuri | default | wasm32 | O3 | wasm_code_bytes (bytes) | 4357 | 82 | 0.019 | 0 | 改善 |
| size/hello | tsuzuri | default | wasm32 | Oz | wasm_bytes (bytes) | 3455 | 194 | 0.056 | 0 | 改善 |

### 実機 GPU スイート検証と MoltenVK デバイス能力（CI 非実行項目の記録）

- **デバイス能力行（`TSUZURI_GPU_TRACE=1`）**:
  `device="Apple M1 Max" type=integrated api=1.3.357 int64=1 strict_f32=0 strict_probe=not-run float_controls=1 signed_zero_inf_nan_preserve32=1 denorm_preserve32=0 rounding_rte32=1 denorm_independence=none rounding_independence=none workgroup_invocations=1024 group_count_x=1073741824 max_storage_range=4294967295 max_allocation=41747087360 max_shared_memory=32768 transfer=direct`
- **実行コマンドと結果**:
  - `TSUZURI_REQUIRE_SPIRV_TOOLS=1 cargo nextest run --locked --workspace`: **4,615 / 4,615 通過**（`spirv-val` 98 組含む）
  - `node tests/gpu_vulkan.mjs target/debug/tsuzuri`: **53 / 53 通過**（ASan / UBSan / TSan 含む）
  - `node tests/gpu_vulkan_language.mjs target/debug/tsuzuri`: **29 / 29 通過**（ASan / UBSan 含む）
  - `node tests/gpu_runtime.mjs target/debug/tsuzuri`: **通過**（実機 `wgpu-native 29.0.1.1` + fake + JS ホスト `webgpu.mjs`）
  - `node tests/gpu_ops.mjs target/debug/tsuzuri`: **14 / 14 通過**
  - MoltenVK 非認証厳密 `f32` 照合: **0 / 24,973 ビット差**（非認証参考値。厳密 `f32` 適合プローブを通る GPU 実機での確認は次期課題）

### 独立コードレビュー記録

全 9 子チケット（必須指定の `PB49`・`PR53`・`PM27` に加え `PR52`・`PR54`・`PB48`・`PR51`・`PM26`・`PB50`）を実装とは別のサブエージェントで独立レビューし、全 14 件の指摘を各子チケットコミットへ修正反映した（`PR53` の `>4096 B` return-slot 新規 SSA 生成と `DynDispatch` `always_entry`、`PR52` の `direct_only_externs` `E1008` 維持、`PB48` の `smoke.mjs` `artifactFingerprint` COFF 時刻正規化、`PR51` の `webgpu.mjs` 事前検証・`gpu.c` `max_workgroup_storage` ガード除去、`PM27` の Windows テストと `cpu_dispatch=true` 検証、`PB49` の `>64 KiB` 昇格テスト、`PB50` の `CARGO_INCREMENTAL` 隔離等）。
