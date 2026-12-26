# Tsuzuri 性能改善チケット

Tsuzuri は、C/C++・Rust・Zig を上回る**超高速**な実行、**超省メモリ**、Go を上回る**超高速ビルド・コンパイル**を目指しています。
このディレクトリには、その実現に向けた性能改善を 1 施策 = 1 ファイルのチケットとして置きます。

チケットは計画であり、目標の達成を示すものではありません。
実装では [AGENTS.md](../AGENTS.md) の性能方針と、[_features/GUIDE.md](../_features/GUIDE.md) の規則（意味の保持、テスト、決定的な IR）に従います。
測定の手順と過去の結果は [docs/benchmarks.md](../docs/benchmarks.md) にあります。

- 起票: 2026-09-29。調査時点のコミットは `9012e92`。計測機は Apple M1 Max（10 コア）、macOS 27.0、Apple Clang 21.0.0。
- 状態: `todo`（未着手）／`doing`（実装中）／`done`（完了）／`blocked`（依存待ち・要判断）／`rejected`（却下。実装せずに閉じ、`_completed/` に置く）。
- 配置: `done` のチケットは [_completed/](_completed/) へ移し、この一覧のリンクを更新します。
- ID: **PX** 計測基盤、**PR** 実行速度、**PM** メモリと成果物サイズ、**PB** ビルド速度、**PW** Wave（実装単位の親チケット。[推奨フェーズ](#推奨フェーズ)の第6フェーズ以降）。
- 優先度・規模の定義は [_features/README.md](../_features/README.md) と同じです（P0 が最優先、S〜XL）。
- 独立レビューの有無は各チケットの「起票」の欄に書きます。着手前に、その時点のコードと計測でレビューします。

## 目標

| 目標 | 主な指標 | 比較の基準 |
| --- | --- | --- |
| 超高速な実行 | 同じ仕事の処理時間（中央値）、生成コードの命令 | C／C++／Rust／Zig の最速の実装。C#／Go／JavaScript は参考 |
| 超省メモリ | 最大 RSS、確保回数・確保量、値のサイズ、成果物のサイズ | C／Rust／Zig |
| 超高速なビルド | デバッグビルドとリリースビルドの時間（初回・再ビルド・1 ファイル変更後）、コンパイラの最大 RSS | デバッグは Go、リリースは C／C++／Rust／Zig |

数値目標は各チケットに書きますが、共有 CI の合否条件にはしません。専用の計測機で、同じ仕事・同じ条件の比較を記録して判断します。

## 性能改善の原則

- 意味を変えない。整数の折り返し、飽和、丸め、NaN、符号付きゼロ、評価順序、トラップ、所有権と借用を保つ。fast-math、再結合、暗黙の FMA、二重丸め、データ競合を性能のために導入しない。
- 最適化は型・所有権・借用・不変性から証明できる事実だけに基づける。根拠のない `noalias` などを付けない。
- 同じ仕事で比べる。アルゴリズム、データ構造、確保の方針、安全検査、コンパイラの版と最適化の指定をそろえ、そろえられない差は結果の表に明記する。
- 高速化を主張する前に、生成された IR・アセンブリを確認し、実測する。実装済みの経路と計画を区別して文書に書く。
- ハードウェア依存の経路には能力確認と移植可能な代替経路を持たせる。明示的に要求された経路が使えない場合はエラーにする。
- 既定の出力は、チケットが承認を得て変える場合を除いて変えない。

## 最新実測サマリー（v2026.12.14+stable.1、2026-12-20、Wave 6 `PW06-after` / Wave 4 `PW04-after` / Wave 3 `PW03-after`）

各領域の最新実測は [benchmarks/results.md](../benchmarks/results.md) および [docs/benchmarks.md](../docs/benchmarks.md) に収録します（以下は代表値と出所リンクのみ）。

- **横断ランタイム・実アプリ（[results.md §3](../benchmarks/results.md#3-多言語横断マイクロベンチマーク38-ワークロード--7-言語)・[§4](../benchmarks/results.md#4-実アプリケーションベンチマークapps-11-ワークロード--6-言語)）**: マイクロベンチ 38 種目のうち相対性能 `>= 0.99` が 33/38 種目・`>= 0.96` が 38/38 種目（`59c13af5` 値）。実アプリ（`Tsuzuri` は Wave 6 の `PW06-after`、参照実装は `PW03-after`、`dirty: false`）は 11 種目幾何平均 **4.28 ms**・ピーク RSS **5.25 MiB**（従来 10 種目 **5.24 ms** / **4.96 MiB**）。Wave 6 の前後で、`Tsuzuri` の 11 種目のうち ±1% を超えて動いたのは 4 種目（`map_count` +6.4%、`tree_transform` +1.5%、`graph_bfs` −1.2%、`format_join` +1.1%）で、参照実装の C・C++・Rust・Go も同じ程度、動きました。
- **アルゴリズム 5 観点比較（[results.md §5](../benchmarks/results.md#5-アルゴリズム-9-言語--5-観点ベンチマークbenchmarksalgorithm-deflate--regex--dijkstra)）**: Wave 6 `PW06-after`（`dirty: false`、静かな時間に取り直した 9 サンプル中央値、`target/perf/PW06-after`。`Tsuzuri` と `Tsuzuri (FP)` だけを測り直し、他 8 言語は前の計測値のまま）で、命令型 `Tsuzuri` は 3 種目の幾何平均で `deflate` **2.557 ms**（`-O3` ビルド 817.5 ms・Strip 115.6 KB）・`regex` **0.881 ms**・`dijkstra` **3.078 ms** です。1 サンプルあたりの実行命令数は Wave 6 の前後で ±0.2% で、時間の差は計測のゆらぎとして扱います。純粋関数型 `Tsuzuri (FP)` は [PW06](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) により、`regex` が **`1.654 → 1.187 ms`（−28.2%。1 サンプルあたり 95.84 M → 42.52 M 命令、`free(NULL)` は 1,868,137 回 → 0 回）**、`deflate` が **`3.433 → 3.188 ms`（−7.1%）**、`dijkstra` が **`4.944 → 4.624 ms`（−6.5%）** になりました（Before は着手時の `main` のコンパイラの測り直しで、Wave 4 の `PW04-after` とは別の計測です）。命令型との時間の比は、`regex` が 2.00 倍から 1.35 倍（41 サンプルの定常値は 1.11〜1.21 倍）、`deflate` が 1.35 倍から 1.25 倍、`dijkstra` が 1.76 倍から 1.50 倍です。
- **メモリ・成果物サイズ（[results.md §7](../benchmarks/results.md#7-メモリレイアウトバイナリサイズthinlto)・[docs/benchmarks.md](../docs/benchmarks.md#スタックとフレームの大きさ)）**: Apple の `ld` でリンクする開発構成（`PW03-after`、全単一スレッド実行ファイルで `writable_data_bytes = 0`）の `examples/hello` は Native `-O0` **34,328 B**・`-O3` **33,768 B**（`__text` **404 B**、`--strip` **33,736 B**、実行時ピーク RSS **1.64 MiB**）、`wasm32` は [PM26](_completed/PM26-wasm-write-only-module-allocator-exports.md) により `-O0` **2,102 B** / **`-O3`・`-Os`・`-Oz` すべて 194 B**（`CODE` **82 B**、`DATA` **0 B**、Wave 2 比 −95.7%）。中規模バイナリ（`--strip`）は `deflate` **115.6 KiB**・`regex` **132.2 KiB**・`dijkstra` **99.4 KiB**。ASCII `File.reads` は [PM27](_completed/PM27-os-decode-ascii-buffer-adoption.md) により読み込みバッファをゼロコピー引き継ぎ（100 MiB 読み込みピーク RSS `201.8 → 101.8 MiB`）。
- **ビルド速度・高精度数値・`dyn`・GPU（[results.md §6](../benchmarks/results.md#6-コンパイルビルドlsp-応答性能)・[§8.2](../benchmarks/results.md#82-高精度数値プリミティブ--ディスパッチ方式比較)・[§8.3](../benchmarks/results.md#83-線形代数混合基数-fftgpu-アクセラレーション)・[docs/benchmarks.md](../docs/benchmarks.md#ビルド時間の計測条件)）**: 合成 20 モジュール多言語比較（PX05 + [PB50](_completed/PB50-finer-thinlto-partitions-for-edit-rebuilds.md) Phase 1 `-O3` 編集列）は `std・ランタイム warm` で `-O0` **254.3 ms** / `-O3` **708.3 ms** / 無変更ウォーム **20.2 ms** / 本体編集 `-O0` **276.1 ms** / 本体編集 `-O3` **422.1 ms**（200 モジュール **992.8 ms**）。埋め込みランタイムは [PB48](_completed/PB48-numeric-runtime-family-partition-for-embedded-builds.md) で 6 族分割（`examples/io -g -O3` −22.1%）。[PR53](_completed/PR53-closed-world-dyn-devirtualization.md) により `dyn Shape` は `15.354 →` **4.600 ms**（3.34 倍高速、`dyn_random` 6.030 ms、`dyn_many` 15.639 ms）。GPU（MoltenVK 1.4.2、`PW03-after`）は [PR51](_completed/PR51-gpu-matmul-register-blocked-tiles.md) の 64×64 タイルにより `Gpu.matmul_relaxed` 512² Vulkan **0.859 ms**、1024² **`Gpu.Auto` 3.031 ms（Vulkan 自動選択、warm 3.068 ms・roundtrip 4.134 ms）**、`2048²` warm **16.927 ms**。
- **AI 作業コスト（[results.md §9](../benchmarks/results.md#9-ai-エージェント作業コスト37-タスク下位中央値)・[docs/ai-cost.md](../docs/ai-cost.md)）**: `impact` は `tsuzuri kg tests-for` **84 トークン・1 回**（6/6 完了）、`callers` は `tsuzuri kg callers` **98 トークン・1 回**（6/6 完了）。

## 一覧

### PW. Wave（実装単位の親チケット）

実装は Wave 単位で進めます。親チケットはその Wave の子チケットをすべて依存に持ち、次の Wave の子チケットは前の Wave の親チケットに依存します。
Wave 6 の子チケットは、利用者の指示で、`PW05` ではなく完了済みの `PW04` に依存します（`PW06` の D2）。Wave 8 の子チケットも、`PW07` ではなく完了済みの `PW04` に依存します。`PW07` に依存させると、Wave 7 の `PR71` が Wave 8 の `GA27` に依存しているので循環するためです（`PW08` の D2）。Wave 9 の子チケットは、`PW08` ではなく完了済みの `PW05` に依存します。Wave 5 の機能を直すか広げるチケットで、Wave 6〜8 の変更を前提にしないためです（`PW09` の D2）。Wave 10 の子チケットは、`PW09` ではなく完了済みの `PW08` に依存します。Wave 8 と同じコードの不具合の修正を、Wave 9 の完了まで待たないためです（`PW10` の D2）。Wave 11 の子チケットは、`PW10` ではなく完了済みの `PW06` に依存します。Wave 6 の統合で見つけた、無関係なコードの不具合の修正を、Wave 7 の完了まで待たないためです（`PW11` の D2）。Wave 12〜28 の子チケットは、どの Wave の親にも依存しません。「依存」に書いた子チケットどうしの順番のほかは、互いに独立した不具合・改善で、Wave ごとのバッチトレインでも 1 件ずつでも着地できるためです（`PW12` の D2。macOS CI 経過観察中で `blocked` の [G64](../_features/G64-macos-test-process-heap-corruption-abort.md) 1 件のみ Wave 外に置く）。
子チケットの行は種類別の表（PX・PR・PM・PB）と [_features/README.md](../_features/README.md)（GA14〜GA24、E28〜E32、GA27〜GA35、GA36〜GA43、E33〜E38、GA44〜GA59、GA62〜GA99・GB01〜GB10・GB14〜GB99・GC01〜GC99・GD01〜GD99・GE01〜GE11、D33〜D34）にあり、方針は[第6フェーズ](#第6フェーズwave-03の実装方針2026-12-14)、[第7フェーズ（Wave 4）](#第7フェーズwave-4関数型プログラミング記述の汎用最適化標準ライブラリ改善の実装方針2026-12-16)、[第8フェーズ（Wave 5）](#第8フェーズwave-5パッケージの配布とマルチプラットフォーム対応の実装方針2026-12-17)、[第9フェーズ（Wave 6）](#第9フェーズwave-6所有値のコード生成の方式の変更の実装方針2026-12-17)、[第10フェーズ（Wave 7）](#第10フェーズwave-7名前と構文の形による特別扱いの一般化の実装方針2026-12-17)、[第11フェーズ（Wave 8）](#第11フェーズwave-8関数型の書き方の調査で見つけた不具合の修正の実装方針2026-12-17)、[第12フェーズ（Wave 9）](#第12フェーズwave-9wave-5-の実装とレビューで見つけた問題の修正の実装方針2026-12-17)、[第13フェーズ（Wave 10）](#第13フェーズwave-10wave-8-の実装とレビューで見つけた問題の修正の実装方針2026-12-18)、[第14フェーズ（Wave 11）](#第14フェーズwave-11wave-6-の実装とレビューで見つけた問題の修正の実装方針2026-12-19)、[第15フェーズ（Wave 12〜28）](#第15フェーズwave-1228lean-4-と-f-の形式モデル検証で見つけた欠陥の修正の実装方針2026-12-24)、[第16フェーズ（Wave 29）](#第16フェーズwave-29blood-横断ベンチマーク比較からの性能省メモリ単発増分検査の改善の実装方針2026-12-25)にあります。

| ID | チケット | 優先 | 規模 | 依存 | 状態 |
| --- | --- | --- | --- | --- | --- |
| PW00 | [Wave 0: 計測の是正と再基準化、後の Wave の前提になる既存の不具合の修正（性能改善計画（改訂 2）の第 1 段）](_completed/PW00-wave0-measurement-correction-and-rebaseline.md) | P0 | L | PX05, PX06, PR47, GA14, GA20, GA21, GA22, GA23, GA24 | done（2026-12-15。子チケット 9 件＋Wave 外の GA25・GA26 を完了し、`docs/benchmarks.md` に PR47 の結論と基準値を記録、`docs/language.md`・`docs/architecture.md` を再合成、Wave 1 向けベースライン `target/perf/PW00-after` を取得。`benchmarks/size.mjs` の重複プロジェクト名衝突も解消） |
| PW01 | [Wave 1: 承認の要らない優先施策（`FixedArray.init` の直接下降、`__data` の全廃、GPU 行列積の退行の修正、単一バッファの読み込み、成果物キャッシュの掃除）と、同じコードに重なる既存の不具合（GA15〜GA19）](_completed/PW01-wave1-approval-free-p0-measures.md) | P0 | XL | PW00, PB46, PM22, PR49, PM23, PB51, GA15, GA16, GA17, GA18, GA19 | done（2026-12-15。子チケット 10 件すべて完了・GA16 既定案 C 採用・PM22 Phase 2 は D6 計測に基づき見送り。`PW01-after` を取得し `docs/benchmarks.md`・`benchmarks/results.md`・`results.html`・`docs/language.md`・`docs/architecture.md` を更新、Wave 2 向け `run-rational`・`build-runtime-warm` 基準値を記録） |
| PW02 | [Wave 2: ランタイムのコンパイルの並行化、定数出力の直接下降、書式の入口の分割、`r64` の高速経路の拡張](_completed/PW02-wave2-runtime-and-formatter-measures.md) | P1 | L | PW01, PB47, PM24, PM25, PR50 | done（2026-12-15。子チケット 4 件すべて完了・PB47 Phase 1+2・PM25 Phase 1+2+D5・PR50 Phase 1+Phase 2 候補 2+D5・PM24 採用。`PW02-after` を取得し `docs/benchmarks.md`・`benchmarks/results.md`・`results.html`・`benchmarks/algorithm/README.md`・`docs/language.md`・`docs/architecture.md` を更新、Wave 3 向け `build 200`・`apps`・`dyn`・`gpu-ops` 基準値を記録） |
| PW03 | [Wave 3: Wave 2 の後の再計測で選ぶ条件付きの施策（ビルドの分割と再ビルド、WebAssembly のエクスポート、文字列の引き継ぎ、GPU・パイプライン・`dyn`・`Map` の高速化）](_completed/PW03-wave3-conditional-measures-after-remeasurement.md) | P2 | XL | PW02, PB48, PB49, PB50, PM26, PM27, PR51, PR52, PR53, PR54 | done（2026-12-16。子チケット 9 件すべて完了・PB49 D3(a) 採用［D3(b) 棄却］・PB50 Phase 1 完了［Phase 2 は S1/S2/S3 により D6 で見送り］。静穏 `PW03-after` 全 2,886 行 `dirty: false` を取得し、性能改善計画（改訂 2）Wave 0〜3 全 4 Wave を完結） |
| PW04 | [Wave 4: 関数型プログラミング記述の汎用コンパイラ最適化・標準ライブラリ改善（`PR55`〜`PR60`・`PM28`・`PM29` の一括実装）](_completed/PW04-wave4-idiomatic-functional-performance-parity.md) | P0 | XL | PW03, PR55, PR56, PR57, PM28, PM29, PR58, PR59, PR60 | done（2026-12-16。子チケット 8 件すべて完了・独立コードレビュー 8/8 実施済。静穏 `PW04-after`［全 282 行 + `apps` 11 種目 `dirty: false`］を取得し、`Tsuzuri (FP)` で `deflate` −17.6%［Strip 116.1 KB］・`regex` −19.9%［`captures` 2.11 倍・JS 超］・`dijkstra` −18.0%［Go 超・RSS 4.86/5.09 MiB］を達成、`benchmarks/results.*`・`Tsuzuri-Reference` を同期） |
| PW05 | [Wave 5: パッケージの配布とマルチプラットフォーム対応（`.tzlib`・MVS・系列別アイソレーション・`[sources]`・`@cfg`）と、macOS の CI で起きた異常終了の調査を閉じる判定（`E28`〜`E32`・`G64` の一括実装）](_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md) | P2 | XL | PW04, E28, E29, E30, E31, E32 | done（2026-12-18。子チケット 5 件（E28〜E32）を 1 本のトレインで完了し、独立レビューの指摘 38 件と Copilot の指摘 11 件に対応した。`G64` は締めくくりの再集計で完了が 1 回だったので、経路 C で Wave から外した。この Wave の機能を使わない既存の入力 250 件の LLVM IR・終了状態・標準出力・標準エラーは Wave の前後で一致し、ビルド時間は計測の揺らぎを超えて遅くなっていない） |
| PW06 | [Wave 6: 所有値のコード生成を「静的な解放」と「その場更新の受け渡し」に変え、関数値の複製と `IO` の入れ子の実行をなくす（`PX07`・`PR61`〜`PR66` の一括実装）](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) | P0 | XL | PW04, PX07, PR61, PR62, PR63, PR64, PR65, PR66 | done（2026-12-20。子チケット 7 件を 1 本のトレイン（PR #346）で完了し、独立したレビューと GitHub Copilot のレビューの指摘（`PR64` の F1〜F6 ほか）を直した。FP 版の `regex` は 1 サンプルあたり 95.84 M から 42.52 M 命令（−55.6%。命令型との比は 3.04 倍から 1.35 倍。時間の比は 2.00 倍から 1.1〜1.35 倍）、`free(NULL)` は 1,868,137 回から 0 回、命令型は ±0.2% 以内。`PR64` の受け入れ条件 2 件は未達（D11）。`main` に前からあった不具合 4 件は Wave 11（`PW11`）に起票した） |
| PW07 | [Wave 7: 名前と構文の形による特別扱いを汎用の仕組みへ置き換え、関数型の書き方を手続型と同じ性能の経路に乗せる（`PX08`・`PR67`〜`PR73` の一括実装）](_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md) | P0 | XL | PW06, PX08, PR67, PR68, PR69, PR70, PR71, PR72, PR73 | done（2026-12-21。子チケット 8 件完了、`PR71` Phase 4 案 C 採用・`Seq.__state` 定数 3 確保化。`reduce/dot/grid/count/state-ce/closures/option-chain` が `-O3` で `0.86×`〜`1.12×`、`seq-map-filter` 解放 `2,000,003 → 3` 回、`filter_pipeline` 確保 `1 → 0` 回。`max/map-max`・`List` 3 変種・`list-scaling/ref-pattern` は完了記録に内訳を記載） |
| PW08 | [Wave 8: 関数型と手続型の書き方の対を測る調査で見つけた既存の不具合 9 件を直す（`GA27`〜`GA35` の一括実装。反復子のアダプタの借用検査、macOS の再確保のメモリ、コールバック・部分適用・パイプラインの型推論、`let rec` の解放の順序）](_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md) | P1 | XL | PW04, GA27, GA28, GA29, GA30, GA31, GA32, GA33, GA34, GA35 | done（2026-12-18。子チケット 9 件（GA27〜GA35）を 1 本のトレインで完了し、GA27・GA35 の健全性と GA29・GA30 の差分を独立にレビューした。GA29 の D2 はレビューの結果で外した。macOS で GA28 の再現の 100 万要素の 25 回の `peak memory footprint` は 197.0 MiB から 19.1 MiB になった。`run-apps`・`run-algorithm` は計測機の負荷が高く計測していない。実装とレビュー、CI で見つけた問題 12 件は Wave 10（PW10）にした） |
| PW09 | [Wave 9: Wave 5（パッケージの配布とマルチプラットフォーム対応）の実装とレビューで見つけた不具合と残りの課題 15 件を直す（`GA36`〜`GA43`・`E33`〜`E38`・`PB52` の一括実装。`watch`・`check`・`audit`・`fetch`・`fmt` の入力と走査、`.tzlib` の取得の上限、系列の共存の表示と分離、パッケージの範囲の規則の結果、`@cfg` の診断の残り、`api-diff`・`doc` のターゲット）](_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md) | P2 | XL | PW05, GA36, GA37, GA38, GA39, GA40, GA41, GA42, GA43, E33, E34, E35, E36, E37, E38, PB52 | done（2026-12-21。全 15 件完了、E34 D1 自律承認済み、PB52 衝突ワークロード `check-no-kg` 6.33 倍高速化、256 入力 + 3 依存グラフ差分 0 件） |
| PW10 | [Wave 10: Wave 8 の実装とレビューで見つけた既存の問題を直す（`GA44`〜`GA55` の一括実装。借用検査、型推論、診断、CI の網羅と安定性、実行時のメモリ、Windows の出力）](_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) | P2 | L | PW08, GA44, GA45, GA46, GA47, GA48, GA49, GA50, GA51, GA52, GA53, GA54, GA55 | done（2026-12-21。子チケット 12 件を 3 並列レーン・1 本のバッチトレインで完了。GA44/48/49/52 の独立健全性レビューで不具合なし。macOS `--trap-mode return` の 100 万要素 25 回 `peak memory footprint` は 16.7 MB（5 回 16.6 MB）。`tests/allocator.mjs` を `targets.yml` と `tests/platforms.mjs` に追加、Windows 実行ファイルの `dllexport` 除去、`ETXTBSY` リトライ追加） |
| PW11 | [Wave 11: Wave 6 の実装とレビューで見つけた既存の不具合を直す（`GA56`〜`GA59` の一括実装。自動 ThinLTO の一時ディレクトリの残留、コンパイル時評価の `while` の条件の中のジャンプ、`when` ガードの中のラムダ式の複製の一覧の漏れ、32 バイトを超える `Copy` の値を渡す相互再帰の保証された末尾呼び出し）](_completed/PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md) | P2 | M | PW06, GA56, GA57, GA58, GA59 | done（2026-12-21。子チケット 4 件を 3 並列ウォーム Worktree・1 本のバッチトレインで完了。`GA56` は macOS ThinLTO リンク時の `TMPDIR` 分離で `thinlto-*` 残留 1 → 0 件を確認、`GA57` は `while` 条件を `Task::Loop` 外で評価、`GA58` は `copies::sites` の `moves_binding` 除外を `read.binding.is_some()` に限定し `W1006`/`@no_copy` 検出を確認、`GA59` は相互再帰 SCC の適格 `> 32 B` `Copy` 引数で `musttail` を生成し 6 ターゲット `clang`・深さ 1,000,000 の Native `-O0`/`-O3`・`--backend fast`・WASM `--wasm-feature tail-call` を通過） |
| PW12 | [Wave 12: 最適化パス（範囲証明・簡約器・ストリーム融合・遅延文字列）とコード生成・解放計画・ABI のメモリ安全性を直す（P0 の 24 件の一括実装）](_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) | P0 | XL | GA68, GA62, GD80, GB84, GA70, GA71, GB31, GA63, GA72, GB18, GA90, GA92, GB86, GC26, GC57, GC58, GA99, GB01, GC59, GD67, GC60, GB32, GA98, GD66 | done（2026-12-24。子チケット 24 件を 3 レーン並列バッチトレインで実装・統合。`GB18` B は D-75 に従い `GC35` へ委譲、`GB86` `slots 3` は `GB88` B 依存） |
| PW13 | [Wave 13: 所有権・借用検査・パターン分解・`dyn`・`Seq` のメモリ安全性を直す（P0 の 13 件＋前提 P1 の 2 件、計 15 件の一括実装）](_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) | P0 | XL | GA69, GA74, GC46, GD62, GD63, GD64, GC34, GD48, GA89, GD65, GC61, GC56, GC55, GC79, GC77 | done（2026-12-25。子チケット 15 件を 3 レーン並列バッチトレインで実装・統合。PR #370 Round 1 指摘 4 件と GA27 std 重複抑止を反映） |
| PW14 | [Wave 14: 最適化パス（範囲入口・簡約器・ストリーム融合）・契約証明（`prove`）・純粋性・定数評価の欠陥を直す（P1 の 19 件＋関連 2 件、計 21 件の一括実装）](_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) | P1 | XL | GA91, GB85, GB87, GA93, GA94, GA76, GB34, GA73, GD68, GB88, GA77, GB89, GD14, GA66, GB05, GB06, GC97, GA64, GC78, GA65, GC24 | done |
| PW15 | [Wave 15: 借用検査・構文と計算式・名前と型別名の解決・常駐検査/REPL/影響テストの欠陥を直す（P1 の 22 件の一括実装）](_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) | P1 | XL | GA95, GA97, GB02, GD69, GD70, GD20, GD23, GD24, GD21, GD22, GD38, GD39, GD49, GD81, GD25, GD82, GD83, GD72, GD18, GD19, GC82, GC83 | done（2026-12-25。子チケット 22 件を 3 レーン並列バッチトレインで実装・統合。PR #376 Round 1 指摘 3 件を反映） |
| PW16 | [Wave 16: コード生成・ThinLTO・WebAssembly・ホスト ABI・FFI（C/ObjC/COM/Win32）の欠陥を直す（P1 の 19 件の一括実装）](_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) | P1 | XL | GA75, GC62, GC63, GC64, GB10, GC18, GB39, GD84, GC23, GB36, GC80, GC81, GD56, GD57, GB03, GD26, GD27, GD28, GD29 | done |

| PW17 | [Wave 17: 並行ランタイム（`tzroutine`）・OS 入出力とソケット・数値計算と正規表現（`Math`・`Rational`・`Linalg`・`Polynomial`・`Regex`）の欠陥を直す（P1 の 25 件の一括実装）](_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) | P1 | XL | GB37, GB38, GC19, GC20, GC21, GC22, GB04, GB07, GB08, GB09, GC98, GC99, GD01, GD02, GB44, GD71, GB35, GD17, GB40, GB41, GB42, GB43, GD40, GD41, GD50 | done |
| PW18 | [Wave 18: 所有権・借用検査の誤拒否と解放順序・コピー省略・借用検査計算量を改善する（P2 の 24 件の一括実装）](_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) | P2 | XL | GA81, GB14, GB15, GB16, GB17, GC42, GD88, GD42, GD43, GD44, GC67, GB63, GB64, GB33, GB45, GB91, GD90, PR77, PR83, PR95, GD05, PR86, PR87, PR97 | done |
| PW19 | [Wave 19: 構文解析・パターン網羅性・計算式・名前解決・型推論・コンパイル時定数評価の誤拒否を直す（P2 の 25 件の一括実装）](_completed/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) | P2 | XL | GA67, GA80, GC27, GD51, GD92, GD58, GC40, GD91, GD94, GA82, GB19, GB46, GB47, GB48, GB65, GC31, GC37, GD06, GD87, GA78, GA79, GC66, GC33, GD85, GD86 | done |
| PW20 | [Wave 20: 効果属性・契約証明・整形と自動修正（`fmt`・`fix`）・LSP/MCP/知識グラフ/REPL を改善する（P2 の 23 件の一括実装）](_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) | P2 | XL | GB54, GB90, GC85, GC86, GC84, GC36, GC35, GD31, GD03, GD89, GC38, GD93, GC39, GB61, GB62, GC43, GC44, GC88, GB59, GB60, GC41, GC89, GC90 | done |
| PW21 | [Wave 21: コード生成・保証された末尾呼び出し・高速バックエンド・WebAssembly・カバレッジとコンパイル時間を改善する（P2 の 20 件の一括実装）](PW21-wave21-p2-codegen-tail-calls-wasm-coverage-and-compile-time.md) | P2 | XL | PR74, GD04, PR75, GC32, PB54, PR85, PR88, GB55, GC70, GC25, GD59, GD76, GB22, GB24, GB23, GD74, GD95, GD75, PR78, PR82 | todo |
| PW22 | [Wave 22: 並行ランタイム（`tzroutine`）・OS 入出力とソケット・FFI/バインディング生成・macOS バンドルを改善する（P2 の 23 件の一括実装）](PW22-wave22-p2-runtime-concurrency-io-ffi-bindings-and-macos-bundle.md) | P2 | XL | GB20, GB51, GC28, GC29, GB21, GD46, GB58, GB95, GB98, GB96, GB97, GC87, GD30, GD32, GC68, GC69, GD60, GD61, GC02, GC03, GC04, GC05, GD07 | todo |
| PW23 | [Wave 23: 標準ライブラリ（コレクション・直列化・正規表現・数値・`Tensor`・`Linalg`・`Fft`・`Polynomial`）と GPU カーネルを改善する（P2 の 22 件の一括実装）](PW23-wave23-p2-stdlib-collections-serde-numerics-tensor-and-gpu.md) | P2 | XL | GB52, GB53, PR96, GC30, PR84, GB92, GD96, GB93, GB94, GD73, GB49, GB50, GC65, GD08, GD45, GD52, GD53, GB56, GB57, PR76, GB99, GC01 | todo |
| PW24 | [Wave 24: フロントエンド（字句・構文・計算式・パターン・型と定数式・借用検査・`deriving`）の軽微な不具合と計算量を直す（P3 の 25 件の一括実装）](PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) | P3 | XL | GE01, GE02, GD54, PR94, GB66, GD34, GD35, GA84, GA85, GC47, GD79, GD98, GD99, GE03, GC50, GD97, PB53, GA83, GA86, GB25, GB26, GD11, GD47, GD78, PR92 | todo |
| PW25 | [Wave 25: 最適化・コード生成・ランタイム（`tzroutine`・OS・ソケット・WASI）・FFI（COM・WinMD・macOS バンドル）の軽微な不具合を直す（P3 の 28 件の一括実装）](PW25-wave25-p3-backend-runtime-os-net-and-platform-ffi.md) | P3 | XL | GA96, PR91, PR80, GB27, GA87, GC45, GC17, GE08, GB75, GB28, GB82, GC48, GB70, GD15, GB72, GC11, GC15, GC16, GE04, GE05, GD36, GD37, GC73, GC74, GC75, GC76, GC13, GC14 | todo |
| PW26 | [Wave 26: 標準ライブラリ（コレクション・直列化・正規表現・乱数・数値・`Tensor`・`Linalg`・`Fft`・`Gen`）の軽微な不具合を直す（P3 の 15 件の一括実装）](PW26-wave26-p3-stdlib-collections-serde-regex-numerics-and-tensor.md) | P3 | XL | PR79, GC49, GC08, GC09, GC10, PR89, GB30, GC71, GD77, GB67, GB68, GB69, PR93, GD55, GE10 | todo |
| PW27 | [Wave 27: CLI・キャッシュ・証明表示・整形と自動修正・LSP・MCP・知識グラフ・図出力・REPL の軽微な不具合を直す（P3 の 23 件の一括実装）](PW27-wave27-p3-cli-cache-fmt-fix-lsp-mcp-kg-and-repl.md) | P3 | XL | GB29, GD33, GD16, GD09, GD10, GE06, GE07, GE09, GC51, PR81, GB78, GB79, GB80, GD12, GC52, GC53, GC54, GC92, GC93, GC94, GB77, GC95, GC96 | todo |
| PW28 | [Wave 28: 言語仕様・設計文書・`explain`・組み込みガイド・リファレンス検査を実装と一致させる（P3 の 15 件の一括実装）](PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md) | P3 | XL | GB73, GB83, GB74, GA88, GC06, GC07, GB76, GB81, GC72, GC91, GD13, GB71, GC12, GE11, PR90 | todo |
| PW29 | [Wave 29: Blood `v0.0.22` 横断ベンチマーク比較から導出した性能・省メモリ・単発増分検査の改善（11 件）](PW29-wave29-blood-benchmark-performance-and-incremental-check.md) | P1 | XL | PB55, PB56, PM30, PM31, PM32, PM33, PM34, PR98, PR99, D33, D34 | todo |

### PX. 計測基盤

| ID | チケット | 優先 | 規模 | 依存 | 状態 |
| --- | --- | --- | --- | --- | --- |
| PX01 | [性能指標の拡張と記録の継続](_completed/PX01-metrics.md) | P0 | M | – | done |
| PX02 | [実アプリ型ベンチマークと比較対象の拡充](_completed/PX02-workloads.md) | P0 | L | PX01 | done |
| PX03 | [ビルド速度ベンチマーク](_completed/PX03-build-benchmarks.md) | P0 | M | PX01 | done |
| PX04 | [知識グラフ `kg callers` の組込み関数ノード対応（完了率 6/6 化）と `tsuzuri fix` 無変更時の省トークン出力](_completed/PX04-kg-builtin-caller-nodes-and-compact-noop-fix-output.md) | P2 | S | G27, G31 | done（2026-12-12。`kg_capture` で `FunctionRef::Builtin` 関数値参照も `calls` 辺へ記録し `kg::query::resolve` に公開組込みターゲットを統合、`fix --json` 無変更時の重複 stderr 省略と `diagFix` の `certain` 判定を実装。`callers / kb` 完了率 2/6 → 6/6・中央値 107 tok、`diag-fix` 489 → 324 tok） |
| PX05 | [アルゴリズム・ビルド速度ベンチマークのキャッシュ条件を是正し、Tsuzuri のビルド時間を再基準化する](_completed/PX05-benchmark-cache-conditions-and-build-rebaseline.md) | P0 | M | PX01, PX03, (GA14) | done（2026-12-15。`benchmarks/tsuzuri-cache.mjs` を新設してアルゴリズムベンチマークの `std・ランタイム warm` キャッシュ条件を是正し、`run-build.mjs` に `build-std-warm` 系列を追加して公開ビルド時間表を再基準化） |
| PX06 | [性能計測の記録を是正する（main のコミットと生データの記録、ベンチ構成と VSIX 構成の差、`regex_dfa` の順位の再計測、台帳の最新実測サマリー）](_completed/PX06-measurement-records-config-notes-and-ledger-summary.md) | P1 | S | PX01, PX05 | done（2026-12-15。`docs/benchmarks.md` に記録の規約 8 項目・VSIX 同梱構成差・非祖先スナップショット注記を追加し、`regex` 独立 3 試行・`hello` サイズとピーク RSS を再計測、台帳の最新実測サマリーを刷新） |
| PX07 | [所有値の受け渡しと解放の計測を足す（最小プログラム `benchmarks/handoff`、実行命令数、`free(NULL)` の回数、出力 IR の解放呼び出し数、RSS の増分）](_completed/PX07-owned-handoff-and-drop-measurement.md) | P0 | S | PW04, PX01 | done（2026-12-19。`benchmarks/handoff` と `run-handoff.mjs` を足した。呼び出し 1 回あたりの命令数、1 サンプルあたりの命令数・`free(NULL)`・RSS の増分、出力 IR の解放の数を測る。`PW06` の before／after の基準） |
| PX08 | [同じ計算の命令型と関数型の書き方を対で測るランナーを足し、コンパイラが std の名前で判定する箇所を台帳のテストで固定する（`benchmarks/styles`、`benchmarks/run-styles.mjs`、`tests/std_name_ledger.rs`）](_completed/PX08-paired-style-benchmarks-and-special-case-ledger-test.md) | P0 | M | PW06, PX07, PX01 | done（2026-12-20。`benchmarks/styles` 8 プログラム・`run-styles.mjs`・`tests/std_name_ledger.rs` 132 件を追加し、`PW07-before` フル計測完了。S1 通過: 0.385% / 0.244%） |

### PR. 実行速度

| ID | チケット | 優先 | 規模 | 依存 | 状態 |
| --- | --- | --- | --- | --- | --- |
| PR01 | [所有権・借用から導く最適化情報の付与](_completed/PR01-ownership-facts.md) | P1 | L | PX01 | done |
| PR02 | [整数範囲の証明による算術フラグとループ最適化](_completed/PR02-integer-ranges.md) | P2 | L | PR01, (F12) | done |
| PR03 | [抽象化コストの除去（計算式・Maybe／Result・関数値）](_completed/PR03-zero-cost-abstractions.md) | P1 | L | PX01 | done |
| PR04 | [数値の表示・解析の高速化](_completed/PR04-number-formatting.md) | P1 | M | PX01 | done |
| PR05 | [UTF 変換・比較・検証の SIMD 化](_completed/PR05-utf-simd.md) | P1 | M | PX01, (F08) | done |
| PR06 | [Task プールの低遅延化と work stealing](_completed/PR06-task-scheduler.md) | P2 | L | PX01 | done |
| PR07 | [プロファイル誘導最適化（PGO）](_completed/PR07-pgo.md) | P2 | M | PX01, (PB01) | done |
| PR08 | [言語間 LTO と bitcode 出力](_completed/PR08-cross-language-lto.md) | P2 | M | (PB01), (E12) | done |
| PR09 | [配列・スライス・`Vec`・文字列の `.length >= 0` 不変条件の LLVM 伝達](_completed/PR09-collection-length-nonnegative-facts.md) | P1 | S | PR01, F12 | done（2026-12-07。記述子の引数・`.length`・`Vec.length` に `llvm.assume`。`benchmarks/length_facts` native `-O3` 124.5 → 99.5 ms・wasm32 156.1 → 126.0 ms、`-O0` の機械語は不変） |
| PR10 | [`ranges.rs` の境界検査除去の拡張（`assert` ガード・定数ビットマスク `& C`・レコード内不変長配列フィールド）](_completed/PR10-bounds-check-assert-mask-and-field-length.md) | P1 | M | F12, PR02, (PR09) | done（2026-12-07。`assert`・`@requires`・定数マスク・ガード済みの変数のマスク・`ref mut` レコードの配列フィールドの添字の境界検査を除去） |
| PR11 | [`Net` ランタイム同期 I/O のロックフリー参照と期限時計の遅延取得](_completed/PR11-net-sync-io-fast-path.md) | P2 | M | E09, (TZ08) | done（`src/runtime/net.c` のソケット表を 256 スロット固定長チャンク配列＋release/acquire 世代検査へ変更して `tz_net_find`／`tz_net_still_open` の大域ミューテックス獲得を撤廃し、`tz_net_now()` を待機または部分送信・再試行時まで遅延取得・再利用。即完了往復のロック獲得・時計取得とも `4 → 0` 回、Windows 11 x64 のループバック TCP RTT 中央値 `28,117 → 27,669 ns`（高負荷時 `-8.50%`）） |
| PR12 | [平たい `Copy` 配列の複製・スライス実体化の `@llvm.memcpy` 下降と構造的 `Eq`/`Ord` の `memcmp` 化](_completed/PR12-flat-array-slice-memcpy-and-memcmp.md) | P1 | M | C03, A11, (C13) | done（2026-12-07。平たい配列の複製・スライスの実体化・`Array.append`・`concat`・`Vec.clone` を `llvm.memcpy`、native の整数配列の `==` と `i8u` 配列の大小比較を `memcmp`） |
| PR13 | [ゼロ初期化・均一バイト初期化配列（`Array.zero_create`・`new [T](n, \_ -> 0)`）の `@calloc`・`@llvm.memset` 直接下降](_completed/PR13-zero-init-array-calloc-and-memset.md) | P1 | M | PM05, F13, (C13) | done（2026-12-07。ゼロ・均一バイト初期化配列の `@tz.calloc`/`@llvm.memset` 直接下降、64 MiB 単発 RSS −97.4%） |
| PR14 | [トップレベル `const` 定数配列の長さ事実伝達と静的テーブル直接添字化](_completed/PR14-const-array-length-facts-and-static-indexing.md) | P2 | S | D06, D11, F12, (PR10) | done（2026-12-08。トップレベル `const` 配列・レコード定数配列フィールドの長さ事実伝達と `@tz.static.*.data` 直接 GEP 添字化、`-O0` 命令数 −36.6%・Native `-O0` −49.0%） |
| PR15 | [可変ステップループに対する残りマージン関係証明（`pos + K <= xs.length`）による一括境界検査除去](_completed/PR15-loop-slack-margin-bounds-proofs.md) | P1 | M | F12, PR02, (PR09), (PR10) | done（2026-12-07。`pos >= 0 && pos <= xs.length - K` の窓で、位置が変わるまで可変の位置の添字・スライス・`Bytes` のワード・`Simd.load`／`store` の境界検査を除去。`pos = pos + c` は余裕を減らし、`if` の枝と `match` の腕は条件の時点の余裕から始まる） |
| PR16 | [`ref mut` レコード内所有配列フィールドとバイト書き込みの Scoped `noalias` 拡張](_completed/PR16-record-field-and-byte-slice-scoped-noalias.md) | P1 | M | PR01, A13, A31, A39 | done（2026-12-07。借用したレコードの記憶域と、関数の中で再代入されないスカラー要素の配列フィールドのバッファに scoped noalias を付与。生成コードは改善、時間は雑音の範囲） |
| PR17 | [内部関数の `fastcc` 呼び出し規約化と小規模集成体（スライス・多値タプル・`Result`）のレジスタ展開](_completed/PR17-internal-fastcc-and-small-aggregate-ssa.md) | P2 | L | PB16, PM09, PM02, (PB07) | done（2026-12-09。内部関数 `@tz.fn.*`・`@tz.specialized.*` の `fastcc` 統一と 32B・4 リーフ以下の非所有フラット集成体の直接 SSA 保持、`alloca` −57.1%・`win32-x64` 16B〜24B レジスタ直接受け渡し） |
| PR18 | [トラップガードおよびコールド異常系分岐への分岐重み（`!prof` `branch_weights`）付与](_completed/PR18-trap-guard-and-cold-branch-weights.md) | P2 | S | G04, (PR07), (F18) | done（2026-12-08。トラップガード分岐へモジュール共有 `!{!"branch_weights", i32 1048575, i32 1}` を付与。PGO・PB07 分割・PB15 統合・`--backend fast`・`--trap-mode return` 互換） |
| PR19 | [ユーザービルドの PGO 対象拡大（Windows・`--lto thin` 対応）と Linux Post-Link 最適化（BOLT）](_completed/PR19-pgo-windows-thinlto-and-bolt.md) | P3 | L | PR07, PB13, PB25, G10 | done |
| PR20 | [大サイズ不変 `Copy` 引数（32B 超のレコード・タプル・`[T; N]`）の内部読み取り専用ポインタ渡し昇格](_completed/PR20-large-byvalue-readonly-pointer-promotion.md) | P2 | M | PR01, A16, (PR17), (A45) | done（2026-12-07。32 B 超不変 `Copy` 引数の内部 `readonly nocapture` ポインタ昇格、PB07・末尾呼び出し UAR 安全） |
| PR21 | [tzroutine ネットポーラーの OS ネイティブ完了型・高スケーラブル I/O 化（Windows `IOCP`・Linux `io_uring`）](_completed/PR21-netpoller-windows-iocp-and-linux-io-uring.md) | P3 | XL | TZ08, E09, (PR11) | done |
| PR22 | [整数ベクトル `Simd.sum_lanes` の `@llvm.vector.reduce.add` 直接下降](_completed/PR22-integer-simd-sum-lanes-vector-reduce.md) | P1 | S | F04, F03, (F08), (D05) | done（2026-12-07。レーン数 8 以上の整数 10 型を native で `@llvm.vector.reduce.add` 1 回へ下降。2・4 レーンと WebAssembly は測定で退行するため連鎖のまま。`-O0` で 1.06〜4.03 倍、`-O3` は Apple clang 21 の `i32x8` が 1.25 倍） |
| PR23 | [`Vec.push`・`Vec.push_mut` のホット／コールド分離（再確保スローパスの `cold noinline` アウトライン化と単一比較化）](_completed/PR23-vec-push-hot-cold-split-and-single-check.md) | P1 | M | C02, (PB15) | done |
| PR24 | [動的ビットマスク上界証明・`else` 枝否定条件接続・`Vec`／文字列添字への境界検査除去拡張](_completed/PR24-dynamic-bitmask-else-branch-and-string-vec-bounds.md) | P1 | M | F12, PR02, PR10, (PR15) | done（2026-12-08。動的ビットマスク線形上界・`else` 枝否定条件接続・`string`/`utf8string`/`Vec` 境界検査除去、Native `-O0` −25.6%・`-O3` −9.3%・WASM `-O3` −6.9%） |
| PR25 | [不変配列 `[T]`・文字列および `frozen` 共有参照配下の `!invariant.load` 付与（関数呼び出し越しの再ロード除去）](_completed/PR25-immutable-array-and-frozen-ref-invariant-loads.md) | P2 | M | PR01, (PR16), (PR23) | done（2026-12-08。frozen 共有参照の関数スコープ `noalias.scope.decl`/`!alias.scope`/`!noalias` と `@tz.static.*` の `!invariant.load !{}` により呼出跨ぎ再ロードを 3 → 0 件化、Native `-O3` −16.9%・WASM `-O3` −20.8%） |
| PR26 | [POSIX ネットポーラー（`kqueue`・`epoll`）の常設エッジトリガ化・バッチ起床・ソケット期限タイマーの大域ロック競合解消](_completed/PR26-posix-netpoller-edge-triggered-batch-wakeup-and-local-timers.md) | P2 | L | TZ08, E09, (PR11) | done |
| PR27 | [高階組み込み関数（`Array.update`・`Mutex.with_lock`・`RwMutex.with_*`・`Anchor.*`・`OnceValue.get`・`Routine.with_locked_thread`・`Domain.run` 等）における非エスケープラムダの直接展開と捕捉環境スタック化](_completed/PR27-higher-order-builtin-direct-call-and-stack-env.md) | P1 | M | PR03, PM06, PM02 | done（2026-12-07。同期高階組み込み関数の非エスケープラムダ直接展開・捕捉環境スタック化、`Array.update`/`Mutex`/`Domain.run` 等） |
| PR28 | [文字列・バイト列リテラル群に対する `match` の「長さ `switch` ＋ 非整列 2/4/8B ワード比較決定木（Trie）」への自動下降](_completed/PR28-string-and-byte-literal-match-word-trie-lowering.md) | P2 | M | A03, C03, (A44), (D18) | done（2026-12-07。文字列・バイト列リテラル `match` の長さ `switch`＋範囲内非整列ワード比較木下降、14 ルート 1.69×） |
| PR29 | [UTF-8 検証・変換ランタイムの 32-bit Shift-DFA スカラー高速化と SIMD 窓境界跨ぎ継続](_completed/PR29-utf8-shift-dfa-and-simd-boundary-continuation.md) | P1 | M | PR05, (D19) | done |
| PR30 | [検証済み `utf8string` の無検証 UTF-16 高速計数・変換と標準 I/O・CBOR の UTF-8 二重検証解消](_completed/PR30-validated-utf8string-fast-decode-and-single-pass-io.md) | P2 | M | PR05, PM03, (D19), (PR29) | done（2026-12-08。`@tz.string.from_valid_utf8` レーン独立 SIMD 計数と `Os.decode`・`Os.split_names`・`IO.try_readln`・`Cbor.decode` 単一パス化、`utf_from_utf8` 1.36〜1.54×） |
| PR31 | [wasm32 で詰め物のある記述子の再読み込みが統合されず境界検査が残る問題](_completed/PR31-wasm32-padded-descriptor-reloads.md) | P3 | S | PR09 | done（2026-12-09。メモリ常駐 `%tz.vec` 記述子のフィールド単位スカラー GEP ロード統一・プロヴェナンス保持・`wasm32 -O3` 境界検査除去） |
| PR32 | [`IO.readln` ランタイム（`src/runtime/io.c`）の 1 バイトロック付き `fgetc` 廃止とストリーム位置保持高速走査化](_completed/PR32-io-readln-buffered-unlocked-scan.md) | P1 | S | E17, (TZ08) | done |
| PR33 | [非ゼロ変数範囲 `for idx in beg ..< fin`（CSR 走査）と単調縮小添字 `(i - 1) >>> K`（ヒープ／木構造）の境界検査除去](_completed/PR33-indirect-for-range-and-monotone-shrinking-index-bounds.md) | P1 | M | F12, PR02, PR09, PR10 | done |
| PR34 | [比較関数を渡す安定整列（`Array.sort_with`・`sort_by`・`Vec.sort_with`）が比較の呼び出しごとにヒープ確保する](_completed/PR34-sort-with-comparator-call-allocations.md) | P2 | S〜M | – | done |
| PR35 | [不変共有参照仮引数を無変更転送する自己末尾再帰の SSA ループ化](_completed/PR35-self-tail-recursion-unchanged-shared-borrow.md) | P1 | S〜M | PM09, TZ10, TZ12 | done（2026-12-11。`CheckedFunction::allows_self_tail_arguments` による不変共有参照仮引数の無変更転送ループ化・知識グラフ同期。`Routine.scope` 共存下の再帰 `cpp/array_sum` で 0.568 → 0.364 ms（−35.8%）・800 万要素 5.707 → 3.886 ms（−31.9%）、既定 `wasm32 -O0` 深さ 100 万完走） |
| PR36 | [コールグラフ到達可能性に基づく `tzroutine` スコープ境界・協調プリエンプション計装の局所化](_completed/PR36-callgraph-scoped-tzroutine-boundaries-and-preemption.md) | P2 | M | TZ10, TZ12, PB07 | done（2026-12-12。`src/llvm_concurrency.rs` の保守的コールグラフ到達可能性解析により `with_tzroutine_scopes`・`with_preemption_checks_for`・`with_stack_probes_for` と PB07 分割コード生成キャッシュキーを局所化。Windows x64 `-O3` で短時間 C ABI `export def` 200 万回が 1,383.12 → 7.00 ms（197× 高速化）、非並行 `fib(34)` が 40.42 → 24.82 ms（1.63×）、`Kernels.tz` のスコープ境界ラッパーが 11 → 1） |
| PR37 | [`Array` 安定マージソートにおける非所有要素の冗長ゼロクリア除去・バルクコピー化と小ラン挿入ソート導入](_completed/PR37-merge-sort-copy-zeroinit-elision-and-small-run-insertion.md) | P0 | M | PR34, PR12 | done（2026-12-12。マージループ・`move_array_run` の冗長 `zeroinitializer` 除去・自然整列・`@llvm.memcpy` 化・幅 16 安定挿入ソート導入。`apps/record_sort` 10.65 → 3.13 ms（C++ 比 0.887×）、IR `llvm.memset = 0`） |
| PR38 | [`Map` / `Set` チャンクの in-place 要素更新・バルクシフト組み込み化と単一探索 `Map.update` API](_completed/PR38-persistent-map-set-inplace-chunk-ops-and-single-pass-update.md) | P1 | M | PR12, PR23, (C23) | done（2026-12-12。Phase 1a/1b 実装（D1 準拠）：`replace_value` 等の `Vec.set` in-place 更新・サイズ半減 `locate`・内部バルク移動組込み `Vec.__insert_at`/`__remove_at`/`__split_off` を導入。`apps/map_count` 12.70 → 8.40 ms（-33.9%）、`@tz.vec.grow_one = 0`） |
| PR39 | [`@tz.alloc` の `noalias` 属性統一・文字列リテラル連結の定数畳み込み・`Array.fold` 系の既知クロージャ直接展開](_completed/PR39-native-alloc-noalias-literal-concat-fold-and-fold-direct-call.md) | P2 | M | PR01, PR27, PR34, PM06 | done（2026-12-13。全ヒープランタイムの `@tz.alloc` への `noalias` 付与、定数リテラル連結畳み込み、WASM 上限トラップ互換の連鎖 `(s1 + s2).length` 確保除去、および `Array.fold`/`fold_owned`/`foldr`/`fold_back`/`foldr_back` のインライン直接 `fastcc` ループ展開を実装。`computations/std_option_owned` `0.00158 ms`・確保 0 回） |
| PR40 | [`String.split` / `replace` の単一パス SIMD 走査化と容量一致 `Vec` のゼロコピー配列昇格](_completed/PR40-string-split-replace-single-pass-simd-and-vec-into-array.md) | P1 | M | PR05, PM03, PR12, (PM15) | done（2026-12-12。内部 `Vec.__into_array` ゼロコピー配列昇格（`len == cap` 1 確保）と 1 文字区切り 16B SIMD 単一パス `String.split`/`replace`・`Utf8String.split`・UTF-16 バルク `slice`/`join` を実装。`tokenize` 12.30 → 8.81 ms（-28.4%）・`format_join` 10.62 → 7.85 ms（-26.1%）） |
| PR41 | [純 Tsuzuri `Linalg.matmul` の厳密 IEEE 754 レジスタタイリング（`4×8` SIMD マイクロカーネル）と並列 `B` パネル共有](_completed/PR41-linalg-matmul-simd-register-tiling-and-shared-panel-packing.md) | P1 | L | NC08, PR15, TZ11 | done（2026-12-12。厳密非 FMA IEEE 754 3 層キャッシュブロック＋`4×8` SIMD レジスタタイリングと `matmul_parallel` の `pack_b` 共有・細粒度分割を実装。`1024×1024` 単一コア 138.82 → 101.92 ms（21.07 GFLOP/s、手書き C NEON 上限の 92〜97%）、`512×512` 並列 `B^T` 4.210 → 2.342 ms（-44.4%）） |
| PR42 | [`Parallel.reduce` / `sum` のチャンク内 SSA アキュムレータ化・整数ベクトルリダクションと小規模逐次カットオフ](_completed/PR42-parallel-reduce-ssa-accumulator-and-inline-sequential-cutoff.md) | P2 | M | TZ11, PR22, PR27 | done（2026-12-12。`ParallelReduce` の `Copy` アキュムレータ SSA `phi` 化と純粋コールバック限定 `<= 512` インライン逐次カットオフを実装。Windows x64 `-O3` の `small`（64）ウォーム平均で `Parallel.init` 0.0094 → 0.0002 ms（47.7×）・`Parallel.map` 0.0124 → 0.0003 ms（43.4×）・`Parallel.sum` 0.0121 → 0.0002 ms（60.2×）・事前確保 `sum-only` 0.0146 → 0.0001 ms（155.5×）） |
| PR43 | [エフェクト証明に基づく `Array.map` 直接展開と `Array.map \|> Array.fold` ストリーム融合](_completed/PR43-direct-array-map-lowering-and-effect-proven-fold-fusion.md) | P1 | M | PR27, PR39, PB45 | done（2026-12-14。`Array.map` 系の直接ループ下降と `FusionEffects` 証明による単一消費 `map -> fold` ゼロアロケーション融合を実装。`apps/closure_pipeline` 2.91 → 1.64 ms・中間 8 MB 確保 100% 除去） |
| PR44 | [非エスケープ `String.split` ループのゼロコピー借用走査化・8桁 SWAR 整数パース・一時文字列連結の直接比較下降](_completed/PR44-zero-copy-string-split-loop-swar-parse-and-concat-compare.md) | P1 | L | PR04, PM03, PM16, PR39, PR40, PR43 | done（2026-12-14。非エスケープ `String.split` ループの `<16 x i8>` ゼロコピー走査、8 桁 SWAR 基数 10 整数パーサ、および 2 セグメント仮想連結比較 `equal_concat2`/`compare_concat2` を実装。`apps/format_join` 7.35 → 4.71 ms・10 万回確保除去、`cpp/utf16_compare` 9.31 → 4.36 µs） |
| PR45 | [`Map` / `Set` の monobound 二分探索境界検査除去（完全 `csel` 化）と単一探索 `Map.change` / upsert 高速化](_completed/PR45-map-branchless-binary-search-bounds-proof-and-single-pass-update.md) | P1 | M | F12, PR10, PR24, PR33, PR38 | done（2026-12-13。`ranges.rs` の monobound 二分探索ループ不変条件証明による 9 命令ブランチレス `csel` 化、単一チャンク高速パス、および単一探索 `Map.change` API を実装。`apps/map_count` 8.39 → 4.83 ms） |
| PR46 | [`tzroutine` ワーカースレッドのバースト限定・遊休コア認識型短時間適応スピン](_completed/PR46-tzroutine-worker-burst-adaptive-spin.md) | P2 | S | PR06, TZ01, TZ02 | done（2026-12-13。ネイティブ `nprocs > 1` 環境の park 前経路に `spinning * 2 < nprocs` スロットル付き有界適応スピン `tzr_park_spin` を実装。`cpp/task_parallel` 0.282 → 0.246 ms） |
| PR47 | [`r64` の交互調和累積が D16 の記録（20.204 ms、Windows x86-64）より遅い差を同じ計測機の A/B で確かめ、退行なら特定して直す](_completed/PR47-r64-alternating-harmonic-same-machine-ab-and-bisect.md) | P1 | S | D16 | done（2026-12-15。Apple M1 Max の同一計測機 3 試行交互 A/B（`22578530` vs `7530e6af`）で `r64-lazy` 比 0.9936×〜1.0025× を確認し退行なしと確定（x86-64 は未確認）。`run-rational.mjs` に `f64` 参考変種を追加し PR50 向け基準値を `docs/benchmarks.md` へ記録） |
| PR49 | [`Gpu.matmul_on` が std 要約の保持リストから漏れ、ウォームキャッシュのビルドで `Gpu.matmul` が CPU 参照実装になる退行（PB36）を直し、キャッシュの有無によるビルドの同値テストを足す](_completed/PR49-gpu-matmul-on-missing-from-std-summary-keep-list.md) | P0 | M | PW00, PB36 | done（2026-12-15。`src/gpu_devices.rs` に `DEVICE_FORMS` 共有表を導入して `Gpu.matmul_on` を保持し、`std-summary-reduced` 段と wasm32/native ビルド同値テストを追加。MoltenVK 1.4.2 のウォームビルドで `Gpu.matmul_relaxed` 1024² `Gpu.Auto` が `82.122 → 7.897 ms`（`PW01-after` 8.053 ms、`backend: Vulkan`）へ回復） |
| PR50 | [`r64`・`r128` の四則演算の高速経路を、半幅閾値の判定から、未約分の結果が収まるかの判定（成分のビット長の和。D2）へ広げる（D16 の拡張）](_completed/PR50-rational-exact-overflow-fast-path.md) | P1 | M | PW01, PR47, D16, (PM25) | done（2026-12-15。Phase 1 の 1 段ビット長和 `llvm.ctlz` 高速経路と Phase 2 候補 2 `tz_rat64_op_gcd`・D5 `wasm64` CI 検証を実装し、`numeric.ll` `!N` 最大 549・`#N` 最大 29 / `math.ll` `!N` 最大 633・`#N` 最大 40 を Clang 22.1.8 で再生成。`rational_mixed_accum` `r64-lazy` 30.410 → 7.794 ms［0.256× / 3.90 倍高速］、`r128-lazy` 14.793 ms） |
| PR51 | [`Gpu.matmul`・`matmul_relaxed` の GPU カーネルをレジスタブロッキングでタイル化し直す（厳密版は k の順序を保つ）](_completed/PR51-gpu-matmul-register-blocked-tiles.md) | P2 | L | PW02, PR49, NC13 | done（2026-12-16。Phase 1 SPIR-V/Vulkan および Phase 2 WGSL/WebGPU に 64×64・16×16 WG・4×4 レジスタブロックタイルと k=8/16 二重共有メモリロードを導入、厳密版は `NoContraction` + k 昇順保持。MoltenVK 1.4.2 1024² `Gpu.Auto` 5.706 → 3.031 ms［warm 3.068・roundtrip 4.134 ms、純カーネル 4.11×］、512² 1.455 → 0.859 ms、実機 GPU 4 スイート＋`spirv-val` 98 組全通過） |
| PR52 | [`filter` を含む、または `map*` を 2 段以上つないだ `Array` パイプライン（`map \|> filter \|> fold` など）を 1 つのループに融合し（PR43 の対象外項目）、名前つきの関数を読み取りの callback へ渡すときの adapter を捕捉しない形にする](_completed/PR52-three-stage-array-pipeline-fusion.md) | P2 | M | PW02, PR43 | done（2026-12-16。項目 A の非捕捉名前つき関数 callback adapter（`@no_alloc` 通過・`E1008` 維持）と Phase 1/2 多段 `Array` 融合（`map`/`mapi`/`filter`/`fold` 最大 8 段）、11 種目目 `apps/filter_pipeline` を実装。`filter_pipeline` 0.574 ms・1 alloc・9.36 MiB、200×1M 名前つき `fold` 5.31× 高速・確保 0 回） |
| PR53 | [閉世界の `dyn` 呼び出しを、到達する具象型による分岐へ脱仮想化する](_completed/PR53-closed-world-dyn-devirtualization.md) | P2 | M | PW02, A14, (PR52) | done（2026-12-16。実行ファイル・スタンドアロン WASM 向け閉世界到達具象型収集（`<= 4` 実装で脱仮想化、`> 4`・ライブラリは間接呼び出し維持、SBO/ヒープ/`>4096 B` return-slot・協調プリエンプション `always_entry` 対応）を実装。`dyn Shape` 15.354 → 4.600 ms［3.34×］、`dyn_random` 6.030 ms、`dyn_many` 15.639 ms） |
| PR54 | [`Map`・`Set` の探索で、チャンク記述子をたどる外側の段をなくす（小さいマップの単層表現、またはチャンク末尾のエントリのフェンス配列）](_completed/PR54-map-set-single-level-chunk-lookup.md) | P2 | M | PW02, PR38, PR45 | done（2026-12-16。Phase 1 計測後 Phase 2 案 B 単層表現 `SINGLE_LIMIT = 1024` を `std/Map.tz`・`std/Set.tz` と LLDB/Natvis へ実装。`apps/map_count` 4.481 → 2.922 ms［0.652×、Rust 3.583 ms 逆転］、確保 20 → 16 回・45,056 → 36,768 B、`ordered/lookup_1000` −47.7%） |
| PR55 | [パイプライン（`\|>`）の汎用コールバック特殊化・非エスケープ統一と多引数クロージャのアンカリー化直接適用](_completed/PR55-generic-pipeline-callback-specialization-and-uncurried-apply.md) | P0 | M | PW03, PR03, PR27, PR39, PR52 | done（2026-12-16。`as_saturated_direct_call`・`CallbackSlot` 関数間不動点解析・多引数アンカリー化直接適用を実装、`Deflate.emit_block` `@tz.alloc` / `@tz.apply.` 0 件達成） |
| PR56 | [共有 `match` における読み取り専用 `Copy` ペイロードのインプレース参照化（`TypedMatchArm::views` 一般化）](_completed/PR56-match-ref-readonly-copy-payload-views.md) | P0 | M | PW03, PM07, A17, (PR55) | done（2026-12-16。読み取り専用 `Copy` ペイロード `match` ビュー一般化を実装、`regex_fp` `Prefilter` クローン／確保 0 回達成） |
| PR57 | [大サイズ所有レコード・タプルの内部 ABI 昇格（move-by-pointer・`sret`・状態更新スロット再利用、PR20 拡張）](_completed/PR57-large-owned-value-internal-abi-and-sret-reuse.md) | P0 | L | PW03, PR17, PR20, PM09, (PR55), (PR56) | done（2026-12-16。`SRET_THRESHOLD = 256` 汎用 `sret`・`PROMOTED_OWNED_THRESHOLD = 512` `OwnedMove`・定数長 `exact_memcpy_size`・最終使用 `{ s with ... }` インプレース更新を実装） |
| PR58 | [`std/PriorityQueue` 所有値 `push`/`pop`/`pop_push` の単一ストアホールシフト・2 段トーナメント比較化と `HashMap` 単一プローブ所有インターン API](_completed/PR58-priority-queue-owned-pop-hole-sift-and-tournament.md) | P1 | S | PW03, PR33, (PR57) | done（2026-12-16。`PriorityQueue` 所有演算の 4 分木 2 段トーナメントホールシフト化と `HashMap.try_insert` を追加） |
| PR59 | [線形所有値による純粋関数型スクラッチ／エポック状態再利用パターンと `tsuzuri_fp` への適用](_completed/PR59-linear-owned-scratch-reuse-api-and-epoch-state-pattern.md) | P1 | M | PW03, (PR57), (PR58) | done（2026-12-16。`Vec.fill`/`Vec.resize` 追加および `deflate`/`regex`/`dijkstra` `tsuzuri_fp` へ線形所有スクラッチ・64-bit エポック再利用を適用） |
| PR60 | [関数型スタイルからゼロ確保・ワード／SIMD 経路へ到達する `Vec`・`Bytes`・`Iter` バルク／スキャナ標準コンビネータ](_completed/PR60-functional-bulk-bytes-and-scanner-stdlib-combinators.md) | P1 | M | PW03, C19, C23, D18, D24, (PR55), (PR59) | done（2026-12-16。`Vec.extend_within`/`push_n`・`Bytes.append_u{16,32,64}_le`/`repeat_within`・`ByteWriter.u{16,32,64}_le`・`Iter.split_byte` SIMD 化を追加し `tsuzuri_fp` へ適用） |
| PR61 | [native の `@tz.free` の入口で null を判定し、ムーブ済みの値への解放呼び出しがランタイムへ届かないようにする](_completed/PR61-inline-null-check-in-free-wrapper.md) | P0 | S | PW04, (PX07) | done（2026-12-19。3 つの `@tz.free`（native の 2 つと WebAssembly threads の 1 つ）の入口で null を判定する。`alwaysinline` は付けない。Wave の締めくくりの計測で、`PR62` の後も残すと決めた（`PW06` の D9）） |
| PR62 | [ムーブ済みの値の解放とゼロ書き込みを、関数ごとの解放計画で静的に省く](_completed/PR62-static-drop-plan-for-moved-values.md) | P0 | L | PW04, (PX07), (PR61) | done（2026-12-19。関数ごとの解放計画 `DropPlan` で、ムーブ済みの値の解放とゼロ書き込みを出力しない。環境変数 `TSUZURI_DROP_PLAN`（`static`・`off`・`audit`）を足した。`regex` の FP は、1 サンプルあたりの `free(NULL)` が 1,868,137 回から 0 回になった。独立レビューの指摘（二重解放ほか）は修正済み） |
| PR63 | [関数の中で所有集約値を集約 SSA 値にせず、格納場所を引き継ぐ（分解パターン、`match`・`if` の合流、自己末尾再帰の引数）](_completed/PR63-owned-aggregate-slot-forwarding-within-functions.md) | P1 | L | PW04, (PX07), (PR62) | done（2026-12-19。32 B を超える所有集約値を、関数の中で 1 つの格納場所に置いたまま引き継ぐ。`main` にある、末尾の `if` と早い `return` の無効な IR（`E2002`）も直した） |
| PR64 | [所有引数を受け取って同じ型の値を返す内部関数を、呼び出し元の格納場所をその場で更新する呼び出し規約にする](_completed/PR64-in-place-owned-parameter-result-abi.md) | P0 | L | PW04, (PX07), (PR63) | done（2026-12-19。所有引数と同じ型の戻り値を、呼び出し元の格納場所で引き継ぐ内部の呼び出し規約。`handoff` の FP は 1 呼び出しあたり 305.2 命令から 93.0 命令（命令型は 38.0）。受け入れ条件の 2 件（FP は命令型の 1.5 倍以下、`find_at` のフレームは 1,024 B 未満）は満たしていない（`PW06` の D11）。レビューの指摘 F1〜F6 は修正済み） |
| PR65 | [関数値の最後の使用が呼び出しのとき、環境を複製せずに消費して呼ぶ](_completed/PR65-consuming-call-at-last-use-of-closure-values.md) | P2 | M | PW04, (PX07), (PR62) | done（2026-12-19。関数値の最後の使用が呼び出しのとき、環境を複製せずに消費する。`Rc`・`Arc`・`Drop`・外部オブジェクトがないプログラムに限る（`PW06` の D10）。`main` にある、解放済みの配列を読む融合の不具合と、一時クロージャの内部エラーも直した） |
| PR66 | [作ってすぐ実行する `IO` の値（`let!`・`do!`・`return!` の `IO.run (f args)`）を、関数値を作らずに本体の直接呼び出しへ下降し、末尾の自己再帰をループにする](_completed/PR66-io-direct-run-workers-and-tail-loops.md) | P2 | M | PW04, (PX07), (PR65) | done（2026-12-19。作ってすぐ実行する `IO` を、本体の直接呼び出しに書き換え、末尾の自己再帰をループにする。`regex` の FP の 1 サンプルあたりの RSS の増分は 1.05 MiB から 0.00 MiB になり、100 万回の再帰も定数スタックで動く） |
| PR67 | [網羅的な共用体の `match` の既定先を `unreachable` にし、タグの範囲を LLVM へ伝える](_completed/PR67-exhaustive-match-unreachable-default-and-tag-range.md) | P0 | S〜M | PW06, (PX08) | done（2026-12-20。Phase 1+2 完了。`TSUZURI_TAG_FACTS` 追加、`audit` 全量 0 trap を確認後既定を `proven` 化。`maybe-ce` / `std-ce` 2.14x → 1.48x、`user-ce` 1.48x → 1.42x） |
| PR68 | [所有リストの `h :: t` パターンで、対象が最後の使用のとき、tail が残りのリストを引き継ぐ](_completed/PR68-owned-list-cons-pattern-tail-consumes-at-last-use.md) | P0 | M | PW06, (PX08), (PR62) | done（2026-12-20。Phase 1+2 完了。`pattern` の tail を最終使用で引き継ぎ、非 Copy 消費腕を受理。N=32k で 25,550.36 → 13.62 命令/要素、解放 31,999 → 0 回） |
| PR69 | [自己末尾再帰を解析の前にループとして確定し、`for`・`while` と同じ範囲事実・メモリ事実を与える（関数値の仮引数を持つ再帰と、特殊化したワーカーのループ化を含む）](_completed/PR69-self-tail-loop-normalization-before-analyses.md) | P1 | L | PW06, (PX08) | done（2026-12-20。Phase 1〜5 完了。`self_tail::Plan`・範囲/メモリ事実・規則 4〜6・`&&`/`||` 末尾化。`-O0` の `user-fold-rec` が完走。`list-scaling` `ref-pattern` は `ListTail` view 対象外で継続課題） |
| PR70 | [型付き AST の上の汎用の簡約（既知の関数とラムダ式のインライン化、既知の関数値の伝播、既知コンストラクタの `match` の除去）を足し、名前で認識する経路を順に置き換える](_completed/PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md) | P0 | XL | PW06, (PX08), (PR67), (PR69) | done（2026-12-20。Phase 1〜4 + 4 根本原因修正完了。`state-ce` 18.86x → 0.99x（0 frees）、`reduce/let-callbacks`・`compose` 1.91x/2.34x → 1.00x（0 frees）、`option-chain`/`option-builder` 1.45x〜2.14x → 1.12x〜1.13x。合成 200 `-O3` wall 1.016x / exe 0.873x、`-O0` wall 1.208x のため `-O0` は無効維持） |
| PR71 | [コレクションのパイプラインの融合を、関数名の組み合わせの照合から 1 つの法則（構築と走査の打ち消し）へ置き換える（`fold` 以外の終端、配列・リスト・`Vec` の結果、`Iter` の skip つきの step、要素ごとにクロージャを確保しない `Seq`）](_completed/PR71-single-law-stream-fusion-and-state-machine-seq.md) | P1 | XL | PW06, PR70, GA27, (PX08), (PR67), (PR72) | done（2026-12-21。Phase 1〜4 完了・案 C 採用。`iter-chain`/`iter-slice-chain`/`pipeline-sum`/`let-callbacks`/`compose` `0.86×`、`map2-sum`/`zip-fold`/`map-count`/`mapir-mapi-sum` `1.00×`、`map-mapi` `0.91×`、`scan` `1.09×`、`filter-map` `1.10×`、`seq-map-filter` 解放 `2,000,003 → 3` 回。Step 13 は S8/D9/A31 により組み込み維持、`max/map-max` `2.67×`・`List` 3 変種は完了記録に内訳を記載） |
| PR72 | [範囲の事実を、ラムダ式の境界と内部関数の境界を越えて運ぶ（捕捉した値の事実、閉じた関数の入口の事実、`when` ガード）](_completed/PR72-facts-across-lambda-and-internal-function-boundaries.md) | P2 | M | PW06, PR70, (PX08), (PR69) | done（2026-12-21。`src/ranges_entry.rs` で捕捉値・内部関数入口・`when` ガードの範囲事実伝播を実装。`bounds_checks` / `integer_ranges` / `codegen_units.mjs` 通過） |
| PR73 | [コールバック特殊化の予算を関数の本体ごとに数え、打ち切った呼び出しを `check --report specialization` で報告する](_completed/PR73-per-function-specialization-budget-and-refusal-report.md) | P2 | S | PW06, (PX08) | done（2026-12-20。Phase 1+2 完了。本体単位 256 件・全体 16,384 件、`check --report specialization`、`W2001` 通知。予算内 15/15 プロジェクト IR バイト一致、`budget-last`/`budget-deep` `-O0` 完走） |
| PR74 | [`DropPlan`（`src/llvm_drop_plan.rs::Planner::tail`）の短絡評価 `&&`/`\|\|` 自己末尾再帰対応（動的解放フォールバック・冗長 `llvm.memset` / `null` に対する解放呼び出しの除去）](PR74-drop-plan-short-circuit-self-tail.md) | P2 | S | PW07 | todo |
| PR75 | [`staying_locals_with`（`src/llvm_escape.rs`）がパイプライン `x \|> f` の左辺と右辺を呼び出し `f x` と別の位置として分類し、右辺が関数値のときに左辺の文字列をスタックのバッファからヒープへコピーし直し、右辺のクロージャの捕捉環境をヒープに確保し、`@no_alloc` の検査は確保する関数を受理する](PR75-pipeline-function-value-callee-escape-classification.md) | P2 | S | – | todo |
| PR76 | [`Tensor.add_parallel` などに行やスカラーのブロードキャストを渡すと、要素ごとに整数の除算をくり返し、逐次版の 2.5〜3.5 倍の命令を実行する](PR76-tensor-parallel-broadcast-row-kernels.md) | P2 | M | – | todo |
| PR77 | [`xs = xs \|> Array.update_at i v` と書くと、呼び出しの形では起きない配列全体の複製が、更新のたびに起きる](_completed/PR77-pipeline-last-use-copies.md) | P2 | S | – | done |
| PR78 | [WebAssembly のヒープで、64 バイト以下の一時配列の確保と、512 バイトを超えるブロックの解放に、空きブロックの数に比例する時間がかかる](PR78-wasm-heap-linear-free-list-scans.md) | P2 | M | GC23 | todo |
| PR79 | [`Vec.push_n`・`Vec.resize`・`Vec.extend_within`・`HashMap.reserve_mut` が、必要な個数の 2 倍近い容量を確保し、WebAssembly では収まるはずの大きさでトラップする](PR79-vec-bulk-growth-takes-needed-capacity.md) | P3 | S | – | todo |
| PR80 | [`v = SmallVec.set i x v` のように結果を同じ変数へ代入すると、`O(1)` と書かれた操作が 1 回ごとにインライン容量 N 個分のメモリを 2 回以上複製する](PR80-assign-back-lends-slot-and-smallvec-complexity.md) | P3 | M | – | todo |
| PR81 | [`tsuzuri fmt` の時間が、1 行の長さの 2 乗に比例する（数値 16,000 個を 1 行に書いた 62 KB のファイルで約 2 秒）](PR81-fmt-quadratic-in-line-length.md) | P3 | S | – | todo |
| PR82 | [WebAssembly で `Vec.shrink` や `String.upper` の余ったメモリが返されず、残すデータが 2,000 バイトのプログラムでも 16 MiB の上限で中断する](PR82-wasm-realloc-returns-surplus-when-shrinking.md) | P2 | S | PR78 | todo |
| PR83 | [`Iter.unfold` が 1 歩ごとにステップ関数の環境を複製し、捕捉した配列の長さに比例する時間とメモリを使う](_completed/PR83-iter-unfold-clones-step-closure.md) | P2 | S | – | done |
| PR84 | [空の本体の回数指定を入れ子にしたパターン（`(?:(?:(?:){1000}){1000}){1000}` など）で、`Regex.compile` の時間が回数の積に比例して増え、資源上限でも止まらない](PR84-regex-counted-empty-body-compile-time.md) | P2 | S | – | todo |
| PR85 | [値を破棄する場所ごとに、型の木全体の解放コードが展開され、0.7 KB のプログラムのビルドに 87 秒かかることがある](PR85-drop-code-inlined-per-site.md) | P2 | M | PR86 | todo |
| PR86 | [型の性質を調べる処理が、同じ型を経路の数だけ調べ直し、型が 1 段深くなるごとに `tsuzuri check` の時間が 2 倍近くになる](_completed/PR86-type-walks-without-memo.md) | P2 | M | – | done |
| PR87 | [借用した引数のどちらかを返す関数の結果を続けて使うと、同じ場所の借用が増え続け、`tsuzuri check` の時間が 1 行ごとに約 2.8 倍になる](_completed/PR87-borrow-checker-duplicate-loans.md) | P2 | M | – | done |
| PR88 | [1 つの文字列補間に 50 個のプレースホルダを書くと、既定のビルドが 0.5 秒から 9 秒に延び、600 MB のメモリーを使う](PR88-interpolation-many-holes-compile-time.md) | P2 | S | – | todo |
| PR89 | [`Regex.captures` と、`${1}` などを含む `replace_all` が、一致より後ろの文字列まで Pike VM で読み、1 文字あたりの時間がグループの数とともに増える](PR89-regex-captures-cost-behind-match.md) | P3 | M | GD17 | todo |
| PR90 | [`Regex.find_all`・`replace_all`・`split` は文字列の長さの 2 乗の時間がかかることがあるのに、文書は線形時間を約束し、2 乗になると書いた文は D27 で消えている](PR90-regex-find-all-quadratic-docs.md) | P3 | S | – | todo |
| PR91 | [1 つの関数の中の配列のパイプラインの融合に、数のほぼ 3 乗の時間がかかり、97 個目からは融合されずに中間の配列が残る](PR91-fusion-analysis-cost-and-cap.md) | P3 | M | – | todo |
| PR92 | [1 つの関数の文の数が 2 倍になると、`tsuzuri check` とコード生成の時間がほぼ 4 倍になる](PR92-quadratic-in-statements.md) | P3 | S | – | todo |
| PR93 | [`Linalg.einsum "ni,nj,j->i"` が、行列どうしを先に掛ける順を選び、行列とベクトルを先に掛ける順の 30 倍の掛け算をする](PR93-einsum-path-cheapest-tree.md) | P3 | M | – | todo |
| PR94 | [丸括弧で始まる型引数 `Maybe<(i64 * …)>` を入れ子にすると、構文解析の時間が 1 段ごとに 2 倍になり、30 段の 500 バイトほどのソースが終わらない](PR94-exponential-parenthesized-type-arguments.md) | P3 | S | – | todo |
| PR95 | [`while let head :: tail = todo do` の本体で `todo = tail` と書いてリストを先頭から処理すると、1 要素ごとに残りのリストがすべて複製され、時間とメモリ確保が要素数の 2 乗で増える](_completed/PR95-list-tail-consumed-in-loops-copies-the-rest.md) | P2 | S | – | done |
| PR96 | [再帰型の `deriving (Ord)` の `<` と `deriving (Display)` の表示が、値の深さの 2 乗に比例する時間とメモリを使う](PR96-derived-order-and-display-quadratic-in-depth.md) | P2 | L | GC78 | todo |
| PR97 | [変数を束縛する OR パターンが重なるたびに `tsuzuri check` の時間が候補の数だけ掛け合わされ、`let A n \| B n \| C n \| D n = … else return` を 7 行続けた正しい関数が `E1017` で拒否される](_completed/PR97-nested-or-patterns-exponential-ownership-check.md) | P2 | M | GD65 | done |
| PR98 | [範囲証明の拡張（長さエイリアス・`Bytes.find` 事後条件・4 分木ヒープ）、32-bit 除算縮小、および特化 `u64`/`i64` SWAR 整数解析](PR98-range-proof-length-aliases-heap-sift-and-32bit-div-parse.md) | P1 | M | – | todo |
| PR99 | [`tsuzuri_tz_scope_run` のスタック一括確保、呼び出しスレッド計算参加、およびバッチ投入・並列起床（`tzr_wakep_n`）](PR99-tzroutine-scope-inline-caller-and-batch-multi-wakeup.md) | P2 | M | (GC19) | todo |

### PM. メモリと成果物サイズ

| ID | チケット | 優先 | 規模 | 依存 | 状態 |
| --- | --- | --- | --- | --- | --- |
| PM01 | [値のレイアウトの最適化（union・niche・フィールド順）](_completed/PM01-value-layout.md) | P1 | L | PX01 | done |
| PM02 | [関数値の表現の縮小](_completed/PM02-closure-representation.md) | P2 | M | PX01 | done |
| PM03 | [コンパクト文字列（Latin-1 の内部表現）](_completed/PM03-compact-strings.md) | P2 | XL | PX01, PR05 | done |
| PM04 | [連結リストの連続表現](_completed/PM04-list-representation.md) | P2 | L | PX01 | done |
| PM05 | [小さい確保のための size-class allocator](_completed/PM05-small-allocator.md) | P1 | L | PX01, (F13) | done |
| PM06 | [確保の除去とスタック化](_completed/PM06-allocation-elimination.md) | P1 | L | PX01 | done |
| PM07 | [複製の除去とバッファ再利用の一般化](_completed/PM07-copy-elision.md)（Phase 2 は [A17](../_features/_completed/A17-last-use-move.md)） | P1 | M | PX01, (A15) | done |
| PM08 | [成果物サイズの最小化](_completed/PM08-binary-size.md) | P2 | M | PB01 | done |
| PM09 | [スタック使用量の削減と末尾呼び出しの保証](_completed/PM09-stack-and-tail-calls.md) | P3 | L | PX01 | done |
| PM10 | [std の所有を移す関数の要素の複製の除去と、借用の根になる局所の最後の使用での移動（A17 の X1 の精密化）](_completed/PM10-std-consume-copies.md) | P1 | M | A17, PM07 | done（Phase 1–2: `Tensor`/`Matrix` の所有移行 9 関数の Copy 要素複製除去と `LastUses` X1 の loan 生存期間精密化） |
| PM11 | [`--allocator small` のフリーリスト高速パスインライン化と TLS 参照オーバーヘッド削減](_completed/PM11-small-allocator-inline-fast-path.md) | P2 | M | PM05, F13 | done（2026-12-07。`--allocator small` のフリーリスト高速パスインライン化と TLS 参照 CSE、6 ターゲット検証＋`tree_transform` −10.2%） |
| PM12 | [非エスケープ小定数長配列（`new [T](N, ...)`・`Array.zero_create N`）の関数フレーム `alloca` 自動昇格（`PM06` 拡張）](_completed/PM12-non-escaping-small-array-stack-promotion.md) | P2 | M | PM06, PM09, (PR13) | done（2026-12-07。非エスケープ小定数長配列の関数フレーム `alloca` 自動昇格、1 KiB/4 KiB 予算・全 5 ホスト＋WASM 対応） |
| PM13 | [コールグラフ静的スタック上限解析に基づく `tzroutine` のサイズクラス別小スタック割当（C10K〜C100K 省メモリ化）](_completed/PM13-tzroutine-static-stack-sizing-and-tiered-pools.md) | P2 | L | TZ01, TZ02, PM09 | done（2026-12-08。コールグラフ静的スタック上限解析＋48 KiB/128 KiB/1 MiB スラブプール、10,000 待機仮想メモリ −93.5%・バースト Churn 10.02×） |
| PM14 | [`HashMap`／`HashSet` の `slots` インデックス幅適応圧縮（1/2/4/8 B）とスカラーキーの冗長 `hash` 保持削減](_completed/PM14-hashmap-compact-slot-indices-and-scalar-keys.md) | P2 | M | C09, PM01 | done（2026-12-07。`HashMap`/`HashSet` の `slots` を 1/2/4/8 B 適応幅圧縮、小規模 `slots` −87.5%・35 万要素 −50.0%） |
| PM15 | [ネイティブ実行ファイルにおけるコンパクト文字列（`PM03`）および `small` アロケータ（`PM05`/`PM11`）の既定化検証と切替](_completed/PM15-default-compact-strings-and-small-allocator-on-native-exe.md) | P0 | L | PM03, PM05, PM11, (PR30) | done（2026-12-12。`StringForm::DEFAULT = Compact` とネイティブ実行ファイル既定 `Allocator::Small`（ライブラリ／`--emit llvm`／`Domain`／`--trap-mode return`／サニタイザ除外、脱出ハッチ維持）を切替。`tokenize` -67.5%・`format_join` -54.3%（RSS -27.5%）・`csv_aggregate` -65.0%・`tree_transform` -64.8%・`binary_trees` -59.0%、`hello` +832 B） |
| PM16 | [`%tz.string` 16-byte ディスクリプタ内インライン SSO（Small String Optimization）の導入](_completed/PM16-inline-small-string-optimization.md) | P1 | XL | PM01, PM03, PR05, (PM15) | done（2026-12-12。`%tz.string` 16B ディスクリプタの bit 61 をインライン SSO へ割当て（最大 15B Latin-1 / 7 UTF-16 符号単位、`Maybe<string>` bit 63 ニッチ維持、LLDB/Natvis 同期）。`apps/tokenize` 確保 400,003 → 3 回・2.51 ms（C++20 SSO 比 1.48〜1.82×）・RSS 8.97 MiB、`cpp/format_parse` 確保 50,000 → 0 回・2.621 ms） |
| PM17 | [非並行ビルドにおける未使用ブロッキングフック `__data` 除去と最小ネイティブバイナリサイズ削減](_completed/PM17-elide-unused-blocking-hooks-and-const-writeln-binary-size.md) | P2 | S | PM08, PB01, TZ08, (PR36) | done（2026-12-13。非並行単体実行ファイル向け `-DTZ_NO_BLOCKING_HOOKS` 事前ビルドオブジェクトとシングルスレッド `heap-small` のゼロフィル `.bss` 簡約を実装。`darwin-arm64` `examples/hello` `-O3` が `51,496 → 34,792 B`、`--strip -Oz` が `50,488 → 33,896 B`、`__DATA,__data` 0 B） |
| PM18 | [再帰 `union` ヒープノードの 24〜32B ランタイムヘッダ除去と死蔵ペイロード侵入型反復 Drop](_completed/PM18-recursive-union-headerless-nodes-and-intrusive-drop.md) | P0 | L | PM01, PM09, B07, (C10) | done（2026-12-12。単一自己再帰 `union` のヘッダレス化・単一ペイロードのタグレス `null` ニッチ化と 64 段インライン＋死蔵親ノード統合 LIFO 定数スタック Drop/Clone、DWARF/KG/LLDB/Natvis 同期を実装。`binary_trees` 確保量 48.86 → 16.29 MB（-66.7%）、`tree_transform` 38.04 → 19.02 MB（-50.0%）） |
| PM19 | [存在型 `dyn`（`%tz.dyn`）におけるポインタ幅 `Copy` 値のインライン SBO（ヒープ確保ゼロ化）](_completed/PM19-dyn-existential-inline-small-buffer-optimization.md) | P2 | M | A14, PM01, PM06 | done（2026-12-12。`target_storage_layout` に基づき 64bit `<= 8 B` / `wasm32` `<= 4 B` の `Copy` ペイロードを `%tz.dyn` 先頭ワードへインライン格納し、`null` drop/clone vtable 短絡と多段アップキャスト vtable 閉包を実装。対象型の確保・解放回数 -100%、`disassemblyBytes` -6.6%） |
| PM20 | [WebAssembly ヒープアロケータの小サイズ確保向けヘッダレス・スラブページ導入（`PM05b`）](_completed/PM20-wasm-headerless-small-slab-allocator.md) | P2 | L | PM05, F11 | done（2026-12-13。`heap-wasm.ll` / `heap-wasm64.ll` に 16/32/48/64 B 用 4 KiB ヘッダレススラブページ層と 16 MiB 単位遅延 2 段ページビットマップを導入。16 B オブジェクト 10 万個確保時の総線形メモリが `wasm32` で `50 → 26 pages`（`-48.0%`）・`wasm64` で `50 → 27 pages`（`-46.0%`）） |
| PM21 | [所有再帰 `union` の Late-Drop FBIP（コンストラクタセル再利用）最適化](_completed/PM21-recursive-union-late-drop-fbip-cell-reuse.md) | P1 | M | PM01, PM18 | done（2026-12-13。非 `Drop` ヘッダレス再帰 `union` の CFG 空シェル再利用および直接 `@tz.free` 解放を実装。`simplify` 機械語 `1,156 → 416 B`、`apps/tree_transform` `19.06 → 11.20 ms`（-41.2%、RSS 1.83 MiB で Go・C・Rust・C++ を凌駕）） |
| PM22 | [単一スレッドの実行ファイルで残る `__DATA,__data` を全廃する（PM17 の拡張。CRC 表の遅延生成は Phase 2）](_completed/PM22-eliminate-remaining-data-section-in-single-thread-executables.md) | P1 | M | PW00, PM17, (PM23) | done（2026-12-15。準備コミットで `generate_checksum.py` を `cpu.c` に揃え、Phase 1 で `cpu.c`/`os.c`/`stack.c`/単一スレッドアロケータ/`fast-backend` の書き込み可能初期値付き大域をゼロフィル化し全単一スレッド実行ファイルの `writable_data_bytes = 0`（`hello -O0` −16.5 KB、`io`/`dijkstra` −16.4 KB）。Phase 2 は `deflate --strip` `__TEXT` 実使用 112,946 B（7 ページ）のため D6 に従い見送り） |
| PM23 | [ファイル全体の読み込み（`tz_os_read_file`）を単一バッファにして、一時バッファと複写をなくす（POSIX・Windows）](_completed/PM23-single-buffer-whole-file-read.md) | P0 | S | PW00, E08, GA23 | done（2026-12-15。POSIX `os.c`（`TZ_OS_IO_CHUNK` 共有）および Windows `os-windows.h` の通常ファイル一括読み込みを厳密サイズの単一バッファ直接読み込みへ変更し OOM 時は D4 のとおり安全トラップ。ピーク RSS が `deflate` 圧縮 `4.13 → 3.30 MiB`、`regex` Captures `4.86 → 3.78 MiB`、`100 MiB` 読み込み −100 MiB） |
| PM24 | [リテラル・整数・`bool` を出力する `IO.puts` などの呼び出しを、コンパイル時の UTF-8 で `tsuzuri_io_write` へ直接下降する（PM17 の設計項目 2。旧名 `IO.writeln`）](_completed/PM24-literal-and-integer-io-puts-direct-utf8-write.md) | P2 | M | PW01, PM17 | done（2026-12-15。直接実行形・パイプライン形の文字列リテラル／8〜128-bit 整数／`bool` 出力を `tsuzuri_io_write`・`@tz.io.write_integer.*` へ直接下降。`examples/hello` Native `-O3` `__text` 9,552 → 404 B［−95.8%］・`rodata` 400 → 0 B・`-O0` 53,848 → 34,328 B・Object 10,592 → 3,328 B・`wasm32 -O3` 8,146 → 4,547 B・`-Oz` 6,651 → 3,455 B） |
| PM25 | [書式指定から静的にフォーマッタの入口を選び、固定小数だけを使うプログラムに shortest・exponent の変換と Schubfach 表をリンクしない（Phase 2: 厳密な u128 固定小数）](_completed/PM25-static-format-spec-entry-points-and-exact-fixed-formatter.md) | P1 | M | PW01, PR04, D07 | done（2026-12-15。Phase 1 `tz_soft_format_fixed`/`exponent` と Phase 2 厳密 `u128` 固定小数 `tz_soft_format_fixed_small` + `tz_format_limbs_decimal`［`minsize`、PM13 D5 3,072 B 登録］を実装し Clang 22.1.8 で `numeric.ll` `!N` 最大 548・`#N` 最大 29 / `math.ll` `!N` 最大 632・`#N` 最大 40 を再生成。`deflate`/`regex`/`dijkstra` strip 118,328/135,336/101,784 B［6/7/5 ページ］、`native-fixed` 3→1 ページ、`wasm-fixed` −83.9%、書式スタック 39,360 → 352 B） |
| PM26 | [書き出しだけを行う WebAssembly モジュールから `tsuzuri_alloc`・`tsuzuri_free` のエクスポートを外す](_completed/PM26-wasm-write-only-module-allocator-exports.md) | P3 | S | PW02, PM24 | done（2026-12-16。非 WASI WebAssembly で `tsuzuri_io_read`・`tsuzuri_host_write_bytes`・ホスト ABI `export def` を持たない書き出し専用モジュールから `tsuzuri_alloc`/`tsuzuri_free` エクスポートを除外（`--wasm-host wasi`・ライブラリは不変）。`examples/hello` `wasm32 -O3`/`-Os`/`-Oz` 4,547 → 194 B［`CODE` 82 B、`DATA` 0 B、−95.7%］） |
| PM27 | [`File.reads` が ASCII のファイルの読み込みバッファを複写せずに文字列のバッファとして引き継ぎ、ピーク RSS を減らす](_completed/PM27-os-decode-ascii-buffer-adoption.md) | P3 | M | PW02, PM23, PM15 | done（2026-12-16。`File.reads` の 16 B 以上 ASCII ファイル（`> 15 B`、全バイト `< 0x80`、非共有）を `@tz.str.adopt_ascii_buffer` でゼロコピー引き継ぎ、`Os.decode` は不変。100 MiB ASCII 読み込みピーク RSS `201.8 → 101.8 MiB`［−100.0 MiB］・1 MiB `4.14 → 3.16 MiB`、ASan/UBSan + `--allocator counting` `live == 0` 検証済） |
| PM28 | [共用体（`union`）の汎用再帰ニッチ探索（`bool`・内側タグ・複数 nullary）とペイロード内パディングへのタグ充填（PM01 拡張）](_completed/PM28-recursive-union-niche-and-padding-tag-packing.md) | P1 | L | PW03, PM01, PM18, (PR57) | done（2026-12-16。再帰ニッチ探索・`UnionLayout::TagInPadding`・DWARF/Natvis/KG 同期を実装、`Maybe<bool>` 1 B・`Visit` 12 B・`OnePassTrans` 16 B 達成） |
| PM29 | [非エスケープな同期 CE サンク・クロージャ環境および局所小バッファのスタック昇格と小アロケータ対消滅（PM06・PM12 拡張）](_completed/PM29-non-escaping-ce-thunk-and-small-buffer-stack-promotion.md) | P1 | M | PW03, PR03, PM06, PM12, (PR55) | done（2026-12-16。型・所有権検査後の `src/llvm_ce_inline.rs` による `std::Maybe`/`Result` CE 直接下降、`Frame::Vec` スタック昇格、`heap-small-native.ll` `"alloc-family"="tz_small"` を実装） |
| PM30 | [生成元から `String.join` / `Utf8String.join` へのストリーミング融合と出力バッファ直書込による一時文字列確保の全廃](PM30-streaming-string-join-producer-fusion.md) | P1 | M | – | todo |
| PM31 | [`String.split` 遅延ループの `.length` 許容、非エスケープ小配列のスタックビュー化、および一時 `offsets_ptr` 除去](PM31-zero-copy-string-split-length-and-stack-views.md) | P1 | M | (PR92) | todo |
| PM32 | [所有 `utf8string`（`%tz.utf8string`）の 15 バイトインライン SSO と無タグ `ref utf8string` 借用解決](PM32-utf8string-inline-sso-and-untagged-borrow.md) | P2 | M | – | todo |
| PM33 | [`Array.sort_with` / `sort_by` の最終使用バッファ引き継ぎと単一スクラッチ `sort_*_mut`](PM33-sort-last-use-buffer-theft-and-single-scratch-mut-sort.md) | P2 | S | (PR77), (GB53) | todo |
| PM34 | [純粋ヒープバッファの最終使用直後早期解放と添字複写 `new [T](n, \i -> src[i])` の `memcpy` 化](PM34-pure-heap-early-free-and-slice-copy-new-array.md) | P2 | M | – | todo |

### PB. ビルド速度

| ID | チケット | 優先 | 規模 | 依存 | 状態 |
| --- | --- | --- | --- | --- | --- |
| PB01 | [ランタイムの事前ビルドと必要部分だけのリンク](_completed/PB01-prebuilt-runtime.md) | P0 | M | PX03 | done |
| PB02 | [フロントエンドの確保削減と高速化](_completed/PB02-frontend-allocation.md) | P0 | L | PX03 | done |
| PB03 | [LLVM とリンカーへの受け渡しの高速化](_completed/PB03-llvm-handoff.md) | P1 | M | PX03 | done |
| PB04 | [フロントエンドの並列化](_completed/PB04-parallel-frontend.md) | P2 | L | PB02 | done |
| PB05 | [デバッグビルド用の高速バックエンド](_completed/PB05-fast-debug-backend.md) | P2 | XL | PB01, PB02 | done |
| PB06 | [常駐ビルドサーバーと watch モード](_completed/PB06-build-server.md) | P2 | L | PB02, (G17) | done |
| PB07 | [関数単位の増分コード生成と増分リンク](_completed/PB07-incremental-codegen.md) | P3 | XL | PB06, G17 | done |
| PB08 | [言語サーバーの 1 回の再解析と `check` の、捨てる診断を作る計算と重複した解析を除く](_completed/PB08-lsp-refresh-cost.md) | P1 | M | – | done（Phase 1・2。M1 は Phase 2 の後 hello 0.097 倍・big 0.335 倍・syn200 0.157 倍） |
| PB09 | [高速デバッグバックエンドと codegen unit キャッシュの統合（`--backend fast` × PB07）](_completed/PB09-fast-backend-unit-cache.md) | P1 | M | PB05, PB07 | done（Phase 1–2: `--backend fast` × `<cache>/units/` 統合。1 モジュール編集時の `backend.fast` 翻訳段は 200 mod で 88.0 → 4.8 ms、1,000 mod で 436.9 → 5.0 ms。初回分割コストとの比較から既定は `single` を維持） |
| PB10 | [LLVM IR 出力の関数単位並列化と直接 codegen unit 出力](_completed/PB10-parallel-llvm-emit-and-direct-units.md) | P1 | L | PB04, PB07 | done（Phase 1–2: 関数単位並列 `FunctionEmitter`、後処理なし native 分割での直接セクション出力・`build_key_chunks` 統合、全体テキスト後処理統合は PB22 へ引継。1,000 mod `emit` 6,163.5 → 3,554.9 ms） |
| PB11 | [常駐プロセスの std 検査結果凍結と本体編集時のインメモリ増分フロントエンド](_completed/PB11-resident-incremental-frontend.md) | P2 | XL | G17, PB06, PB08 | done（Phase 1–2: 常駐 `std` 検査テンプレートと `ResidentSnapshot` インメモリ増分再検査。LSP `refresh` は hello 63.5 → 7.1 ms・big 735.5 → 105.5 ms・syn200 554.2 → 125.8 ms、`serve check --no-kg` 本体編集は 200 mod 423.7 → 55.8 ms・1,000 mod 2,348.1 → 169.9 ms） |
| PB12 | [test・bench ランナーの runtime cache・whole-build cache・codegen unit cache 統合](_completed/PB12-test-bench-runner-incremental-cache.md) | P2 | M | PB01, PB05, PB07, PB09 | done（Phase 1–2: ランナー C ランタイム `<cache>/runtime/` 共用・ランナー全体キャッシュ・`-O0` codegen unit 分割統合。40 mod 再実行 616.3 → 338.1 ms、1 mod 編集 767.6 → 683.6 ms） |
| PB13 | [リリースビルドの codegen unit 分割と並列 ThinLTO・ThinLTO キャッシュ](_completed/PB13-parallel-thinlto-and-lto-cache.md) | P1 | XL | PB07, PR08, (PB10) | done（Phase 1–2: `--lto full\|thin`、64 バケット並列 ThinLTO・`<cache>/thinlto/`・同梱 Distributed ThinLTO。1,000 mod `-O3` 初回 94.2 → 20.3 s、1 mod 編集バックエンド 1.34 s・`--no-kg` 11.4 s、実行速度比 0.9999） |
| PB14 | [大規模 WASM `-O3` ビルドの非線形最適化爆発の解消と到達性剪定](_completed/PB14-large-wasm-o3-compile-time.md) | P1 | M | PX03, PB03, (PB13) | done（Phase 1–2: `WebAssemblyFixIrreducibleControlFlow` 超線形爆発解消と `Emit::Wasm` 到達性剪定。200 mod WASM `-O3` 103.4 → 12.1 s、`--lto thin` 併用 6.6 s、1,000 mod 完走） |
| PB15 | [単一モジュール（`-O1`〜`-O3`）経路における同一本文の生成関数の統合](_completed/PB15-deduplicate-identical-generated-functions.md) | P2 | M | PM02, PB07, PM08 | done（`-O1` 以上・`-g` なし・`--lto full` のビルドで、通し番号を除いた名前と本文が同一の生成関数を 1 定義に統合。特殊化 64 × 64 で関数 20,875 → 589、`tool.clang` 5,545 → 1,893 ms、全体 7,519 → 3,702 ms。inline されない具体化で wasm32 の `CODE` 123,854 → 27,085 byte。`tests/fixtures/` 171 件で関数 −10.6%。重複のないプログラムのパスは 15.2 ms で、`emit` 段の 3% の目標には未達（4.2〜4.6%）） |
| PB16 | [非借用・不変 Copy 束縛の直接 SSA 出力による冗長な entry `alloca` の削減](_completed/PB16-direct-ssa-immutable-locals.md) | P2 | L | PB05, PM06, PM09 | done（Phase 1–2: `-g` なしの出力で、不変・非借用の単一レジスター型の束縛・引数・範囲 `for` のカウンター・`match` の束縛をスロットなしの SSA 値で保持。合成 1,000 mod の `alloca` 102,125 → 33,050（−67.6%）、IR 40.78 → 35.03 MB（−14.1%。受け入れ条件の 20% には未達）、`-O0` 実行ファイル −7.7%、`control` 16 種目の `--backend fast -O0` 0.638 倍・`llvm -O0` 0.828 倍・`-O3` 0.991 倍。Phase 2 の集成体の `extractvalue` 化と `-g` の SSA 化は計測のうえ不採用） |
| PB17 | [Whole-build cache の入力キーによる前段ショートサーキット（無変更時の解析・IR 生成省略）](_completed/PB17-pre-analysis-build-cache-short-circuit.md) | P1 | M | G11, G17, PB03, PB18 | done（Phase 1–2: `<cache>/inputs/` 前段入力キー判定と警告再生・`--link` 通常ファイルダイジェスト包含。`build -O0` warm は hello 236.3 → 29.3 ms・200 mod 1,137.1 → 81.8 ms・1,000 mod 7,153.3 → 417.0 ms） |
| PB18 | [システムツール識別・自身ダイジェストのディスクメモ化と SHA-256 の共有・並列化](_completed/PB18-tool-identity-memo-and-parallel-sha256.md) | P1 | M | G11, PB03, PB06 | done（Phase 1–2: `<cache>/tools/` stat 署名メモ化、SHA-256 圧縮ループ展開、ソース群並列ハッシュ化） |
| PB19 | [`Project::load` の並列ファイル読み込みと UTF-8 検査](_completed/PB19-parallel-project-source-loading.md) | P2 | S | PB04, PB06 | done（`read_sources_batch` 並列 I/O・UTF-8 検証と `SourceMemo` 統合。1,000 mod `load` 132.1 → 40.5 ms） |
| PB20 | [依存パッケージ（`Tsuzuri.toml` `[dependencies]`）の事前解析要約・オブジェクトキャッシュ](_completed/PB20-dependency-package-analysis-and-object-cache.md) | P2 | XL | E04, G17, PB07, (PB11) | done（Phase 1: 診断だけを出す `check` が、依存パッケージの要約（`<cache>/frontend/s-<project key>.tzs`）を検証して、root から名前で参照できない依存関数の検査を省く。500 モジュールの依存パッケージの 3 モジュールを使う root の本体編集後の `check --no-kg` は wall 806 → 175 ms（0.217 倍）、CPU 時間 0.177 倍、最大 RSS 410 → 89 MB（0.216 倍。受け入れ条件の 0.20 倍には wall と RSS が僅かに未達）。知識グラフを構築する既定の `check` と build は 1.0 倍のまま（PB27・PB28 へ分離）。Phase 2: unit の object の project 横断の共有は PB07 の鍵で成立済みで、検査 C20 を追加） |
| PB21 | [単相化本体生成（`polymorph::specialize`）の並列化と単発 CLI 終了時の `CheckedModule` 個別解放省略](_completed/PB21-parallel-monomorphization-and-cli-fast-exit.md) | P2 | M | PB02, PB04, PB06 | done（Phase 1–2: 単発 CLI 終了時の AST・テンプレート・`CheckedModule`・`Project` 一括退避と `polymorph::specialize_saving` の世代単位並列具体化。8 スレッド時の `specialize` 段は合成 1,000 mod で 883.7 → 190.2 ms、256×256 = 65,536 特殊化で 1,836.3 → 508.3 ms（1 スレッド比 0.321 倍）、`check` 壁時計時間は 1,000 mod で 2,633.0 → 1,818.0 ms・65,536 特殊化で 4,467.7 → 3,029.3 ms） |
| PB22 | [巨大 LLVM IR 文字列に対する多重後処理スキャンの出力時統合](_completed/PB22-single-pass-ir-emission-without-post-scans.md) | P3 | M | PB03, (PB10) | done（emit の後の全文の複写を 0 回にした。closure の `alwaysinline` の省略と wasm の注記は emitter が書き（`llvm::Finish`）、`darwin_report` と wasm の後処理はその場の編集、`with_vector_alignment` は該当行だけを読み、`RuntimeSymbols` は emitter から持ち越す。IR は 262 プロジェクト × 43 構成で byte 単位で同一。合成 1,000 モジュールの `emit` は native `-O0` 2,074.6 → 1,947.6 ms（−6.1%）、`--emit llvm -O0` −7.2%、3,000 モジュール −7.0%・最大 RSS −60 MiB。PB15 の統合の解析は PB30 へ分離） |
| PB23 | [macOS ローカル `-g` デバッグビルドにおける debug map（`LC_OSO`）活用と `dsymutil` の遅延・省略](_completed/PB23-macos-debug-map-lazy-dwarf.md) | P2 | M | G16, PB07 | done（Phase なし。`build` の opt-in の `--debug-map`: codegen unit の object を `<cache>/units/` から直接リンクし、`dsymutil` と `.dwarf` を省く。1 モジュール編集後の `-O0 -g` の再ビルドで `tool.dsymutil` は 200 mod 644 → 0 ms・1,000 mod 4,229 → 0 ms、total はオプションなしの分割ビルドの 0.79 倍・0.70 倍（負荷のある共有機の参考値）。既定の `.dwarf` の出力は不変） |
| PB24 | [Windows ホストの開発速度パリティ（CGU 分割・Named Pipe `serve`・`--backend fast` COFF 対応）](_completed/PB24-windows-host-build-velocity-parity.md) | P1 | XL | PB05, PB06, PB07, (PB09) | done（Phase 1–3: Windows CGU 分割・ループバック TCP `serve`・x86-64 COFF `--backend fast` 解禁。200 mod `check` 760.5 → 124.1 ms、`-O0` `fast` 3,113.4 → 1,864.7 ms） |
| PB25 | [リリース配布 `tsuzuri` コンパイラバイナリ自身の PGO（および Linux BOLT）最適化](_completed/PB25-compiler-binary-pgo-and-bolt.md) | P3 | M | PX03, PB05 | done（Phase 1–2: `scripts/build-pgo.mjs`（Rust sysroot `llvm-profdata` 解決・Pass 1/2 同一 LTO メタデータ整合・隔離キャッシュ付き 46〜48 ステップ + 2 LSP セッション訓練・出力一致検証・Linux `--bolt` オプトイン）および `bundle.mjs` `TSUZURI_PGO=1`・`vscode.yml` 全 5 ホスト配布統合と G49 キャッシュキー追加。Windows x64 11 標本交互計測で `synthetic-200/1000` `check` −9.1%/−8.6%・`emit-llvm -O0` −8.6%/−9.2%・LSP `big`/`syn200` `refresh` −11.0%/−11.4%・`fast-backend` 翻訳 −12.1%/−16.9%・バイナリサイズ −6.1%、CLI 519 件・LSP 6 トランスクリプト・IR/オブジェクト全件 1 byte 一致。Fat LTO 単体はほぼ無差。計測中に発見した COFF BigObj 不具合は [W47](../_features/_completed/W47-fast-backend-coff-bigobj-postprocess.md) へ分離） |
| PB26 | [`--debug-map`（PB23）の適用範囲の拡張（VS Code のデバッグ起動、`test --index N -g -o`、`run -g` の `dsymutil` の遅延）](_completed/PB26-debug-map-for-vscode-test-runner-and-run.md) | P3 | M | PB23, G16, PB12 | done（Phase 1: VS Code 拡張が macOS の Debug Project を `--debug-map` でビルドし、`.dwarf` があるときだけ `target symbols add`。Phase 3: macOS の `run -O0 -g` は unit の cache の object からリンクし、`dsymutil` をトラップの後へ遅延（D2）。1,000 モジュールの 1 モジュール編集後の total は、拡張のビルド 24,761 → 14,223 ms、`run -g` 22,122 → 13,119 ms（共有機、load 109）で、`tool.dsymutil` は 0。同梱ツールチェーンの `zig cc` が拡張子のない unit の object を拒否する PB23 の不具合を、`artifact.o` のハードリンクで修正。Phase 2 は、分けないランナーの `dsymutil` が 2.5〜4.9% で、分けると 1 行のテストの列の breakpoint が本体に置かれないので見送り（D1、[G62](../_features/_completed/G62-split-debug-units-separate-entry-call-site.md)。G62 の修正の後に [PB31](_completed/PB31-debug-map-for-the-debug-test-runner.md) で実装）） |
| PB27 | [依存パッケージの要約（PB20）の適用範囲の拡張（知識グラフを構築する `check`・常駐プロセス・言語サーバー・名前の衝突・エラーのある実行）](_completed/PB27-dependency-summary-for-kg-and-resident.md) | P2 | L | PB20, G27, PB11 | done（Phase 1: 知識グラフを書く `check` が縮小解析を使い、依存パッケージのソースの行を完全解析の記録（`<cache>/frontend/g-<project key>.tzg`）から継ぐ。500 モジュールの依存パッケージの 3 モジュールを使う root の本体編集後の既定の `check` は wall 2,835 → 1,488 ms（0.525 倍）、CPU 時間 0.398 倍、最大 RSS 684 → 352 MB。受け入れ条件（`check --no-kg` の 1.5 倍以内）は 7.2 倍で未達（残りは知識グラフの書き出しと brief カードで、PB29 へ分離）。総称宣言に root が届く project は完全解析のまま。Phase 2: `watch check`・`serve` は PB11 の増分検査が答えられない編集に縮小解析を使う（`serve` 経由の `check --no-kg`: 長さの変わる本体編集 1,511 → 139 ms、instance を持つモジュールの本体編集 1,369 → 128 ms、長さの変わらない本体編集は snapshot を失った後 95 → 140 ms）。言語サーバーは未実装で PB29 へ分離。Phase 3: root の宣言名を書く依存関数とそれを名指せる関数だけを残す。Phase 4: root のソースだけのエラーを縮小解析から報告。あわせて、interface の符号がパターン引数の位置に依存していた不具合を修正） |
| PB28 | [build・run・test における依存パッケージの未到達関数の検査とコード生成前処理の省略（PB20 の build 側）](_completed/PB28-dependency-body-skipping-in-builds.md) | P3 | XL | PB20, PB03, PB07 | done（Phase 1: 到達根からの決定的 BFS 訪問順 `visit_order` に基づく出力時シンボル連番正規化 `EmittedNames`（`.$mono.N`・`$lambda.N`・`$once.N`・`$builtin.*.N`・`$case.*.$mono.N`・`$intrinsic.*.N`・`$instance.N.*`・`@tz.static.N`）と、到達関数・残存宣言ベースでの `named_types`（phantom／builtin／case 型引数を含む）・`user_drops`・`vtables`・`uses_dyn`・`host_abi` 決定を実装（D1 採用）。Phase 2: `AnalysisReduction::Build` と `SUMMARY_FORMAT = 4` の `llvm::program_build_flags` 13 ビット照合により、ネイティブ実行ファイル・スタンドアロン WASM の `build`、`run`、`test`（`--doc`・`--coverage` 除く）へ縮小解析を適用し、ライブラリ／LLVM／object／`--trap-mode return`／`--coverage` は完全解析を維持。Windows 11 x64 の 500 モジュール `sdk`・3 モジュール使用 `app`（9 回中央値）で `build-o0` 解析フロントエンド `1,570.05 → 245.83 ms`（0.157 倍）・`emit` `599.98 → 14.95 ms`（0.025 倍）・wall `6,684.82 → 3,351.02 ms`（`--no-kg` は `2,582.67 → 1,011.44 ms`）を達成し、Clang へ渡る LLVM IR の 1 byte 完全一致を検証） |
| PB29 | [依存パッケージの要約（PB20・PB27）の残りの適用範囲（言語サーバー、総称宣言を持つ依存パッケージの知識グラフ、常駐プロセスの縮小解析の snapshot、知識グラフの書き出しの固定費）](_completed/PB29-dependency-summary-for-language-server-and-generic-graph-rows.md) | P3 | L | PB27, PB20, G27, PB11 | done（Phase 1: 知識グラフ公開のダイジェスト一致ハードリンク引き継ぎと不変依存 brief カード再生成省略により 500 モジュール `sdk` の `kg-publish` `1,550.3 → 774.1 ms`（0.499 倍）。Phase 2: `GRAPH_FORMAT = 3` の構造署名キーで依存側具体化集計 `S_dep` を記録・併合し総称宣言・root 到達依存関数を含むプロジェクトを縮小解析化。Phase 3: 言語サーバーで `DependencySemantic` キャッシュ併合により `refresh-auto` `495.0 → 129.8 ms`（3.81 倍高速）。Phase 4: 常駐プロセスの縮小計画別スナップショット保持と全 11 種 `Counter` 正確再計数により `serve` 単相本体編集 `572.1 → 172.5 ms`（3.32 倍高速）、計画切替後 `957.4 → 169.5 ms`（5.65 倍高速）） |
| PB30 | [PB15 の同一生成関数の統合が IR のテキストを解析し直す時間の削減](_completed/PB30-dedup-without-reparsing-the-ir.md) | P3 | M | PB15, PB22 | done（候補を関数だけから選び、関数は `define ` の行で分けた断片ごとに作業スレッドで読み、定数・宣言・属性グループ・メタデータは候補が残ったときだけ読む。出力の IR は 247 プロジェクト × 10 構成で同一。重複なし 200 モジュールのパスは 5.98 → 3.64 ms（`emit` 段の 11.2% → 6.6%、load average 102〜161 の共有機。load average 約 11 の再計測で 13.4% → 6.3%）で、3% の目標には未達。目標は PB32 に分けた） |
| PB31 | [デバッグ用のテストランナー（`test --index N -g -o PATH`）の `--debug-map`（PB26 の Phase 2）](_completed/PB31-debug-map-for-the-debug-test-runner.md) | P2 | M | G62, PB26, PB23, PB12 | done（`test --index N -g -o PATH --debug-map` はランナーを unit に分けて unit の cache の object からリンクし、`PATH.dwarf` を書かない。VS Code 拡張のテストのデバッグも旗を付ける。1 モジュール編集後のランナーのビルドは 200 モジュールで 2,253 → 1,157 ms、1,000 モジュールで 12,068 → 6,830 ms、`tool.dsymutil` は 0） |
| PB32 | [PB30 の後に残る、同一生成関数の統合のパスの時間（`emit` 段の 3% の目標）](_completed/PB32-dedup-pass-share-after-pb28.md) | P3 | M | PB30, PB28 | done（チケットの案 A・C は採らず、計測で見つけた重い処理を軽くした。鍵の字句の走査は局所名と字句を始めない byte を 8 byte ずつ読み飛ばし、名前の鍵は確保なしで求め、鍵を 3 段から 2 段にして関数を読む作業スレッドが求める。呼び出し元のスレッドは断片を受け取りながら名前の表を作り、2 つ目の鍵は同じ作業スレッドが求めて起動し直さない。出力の IR は 248 プロジェクト × 10 構成と unit の分割 2 構成で同一。重複なし 200 モジュールのパスは 2.70 → 1.17 ms（`emit` 段の 6.2% → 2.7%）、同一の組がある合成 200・1,000 モジュールも 20.99 → 18.97 ms、96.16 → 88.74 ms） |
| PB33 | [未使用のカリー化・クロージャアダプタ（`@tz.apply.*`・`@tz.env.*`・`@tz.desc.*`）のオンデマンド生成](_completed/PB33-on-demand-closure-adapters.md) | P2 | M | PM02, PB07, (PB28) | done（2026-12-07。参照到達関数のみへ `@tz.desc.*`/`@tz.apply.*`/`@tz.env.*` をオンデマンド生成、PX03 IR −23.0%） |
| PB34 | [知識グラフの依存パッケージの行の記録を契約のモードごとに使えるようにし、`check`・`run` と `build` の交互の実行でも縮小解析を使う](_completed/PB34-kg-dependency-rows-per-contract-mode.md) | P2 | M | PB27, PB28, PB29 | done（2026-12-08。知識グラフ依存レコードを契約モード別ファイル `g-<project key>-<mode>.tzg` へ分離し `evict` 対象へ統合。500 モジュール交互実行で `alt-check` 0.585×・`alt-build-o0` 0.545×、RSS 0.519×〜0.547×） |
| PB35 | [ビルド時ナレッジグラフ出力（`kg-publish`）の差分 in-place 更新と個別 L2 ブリーフ小ファイル I/O 解消](_completed/PB35-kg-incremental-publish-and-packed-briefs.md) | P0 | M | G27, PB27, PB29, (PB34) | done（2026-12-12。排他ロック＋2 段階コミットマーカーによる $O(\Delta)$ 差分 in-place `kg-publish` と、`Capture` の `SemanticIndex` クローン廃止・`KgData::from_parts_lean` によるピーク RSS 分離を実装。`syn20 -O0` `kg-publish` 400.1 → 19.7 ms・合計 435.0 ms（Go 554 ms 未満）、`syn200 -O3 --lto thin` `kg-publish` 19.3 ms・RSS 312.2 → 244.5 MiB） |
| PB36 | [単発 CLI（`check` / `build` / `run`）における常時ロード `std` モジュールの事前検査要約と未到達本体検査省略](_completed/PB36-cli-frozen-stdlib-summary-and-body-skipping.md) | P1 | L | PB11, PB20, PB28, (PB27) | done（2026-12-12。安全 9 モジュールを `OPT_IN` へ移行し、共有 `StdSummary` キャッシュ（`std-*.tzs`）による未到達 `std` 関数本体スキップを統合。`examples/hello` 単発ウォーム `check` ウォール 110 → 20 ms・ピーク RSS 61.8 → 23.9 MiB、IR / 診断 / KG 1 バイト一致） |
| PB37 | [`fast-backend` フィーチャーの標準有効化と `--lto thin` の IR サイズ適応バケット粒度スケーリング](_completed/PB37-default-fast-backend-bundle-and-adaptive-thinlto-buckets.md) | P1 | M | PB05, PB09, PB13, PB24, (PB25) | done（2026-12-12。ルート `Cargo.toml` に `default = ["fast-backend"]` を設定し、IR バイト数のみから決定論的に選ぶ ThinLTO バケット粒度（`<2MB: (8,4)`, `<4MB: (16,8)`, `>=4MB: (64,16)`）を導入。標準ビルドで `syn20 -O0 --backend fast` 編集バックエンド＋リンク 72.4 ms、`syn20` 初回 `-O3 --lto thin` 1,616.6 → 1,486.9 ms、T0 clippy 5.93 s） |
| PB38 | [ウォーム無変更ビルドにおける `O(N)` `canonicalize` 解消と出力ファイル stat 一致時の再書き出し省略](_completed/PB38-warm-build-canonicalize-hoisting-and-output-stat-memo.md) | P0 | S | PB17, PB18, G11, (G27) | done（2026-12-12。`protect_sources`・`kg::build::protect` の出力解決ホイストおよび Unix `(dev, ino)` 比較・親ディレクトリメモ化と、`InputMemoRecord` format 2 による出力／サイドカー stat 一致時の再書出し省略・`evict()` の `store` 時限定化を実装。`syn200` 197.2 → 31.0 ms、`syn1000` 417.0 → 77.9 ms） |
| PB39 | [大規模フロントエンドの構文木早期解放とモジュール横断 `TypeId` インターニングによるピーク RSS 削減](_completed/PB39-frontend-ast-early-drop-and-module-type-interning.md) | P1 | XL | PB02, PB21, (PB36) | done（2026-12-12。Phase 1 で未型付け AST・補助表の早期解放と中間 `park_for_fast_exit` 撤去、Phase 2 で 64 シャード `TypeInterner`・`Arc` 化 `Type::Function`・`TypedExpr` 296 B → 104 B 縮小と単相化キャッシュを実装。`syn1000 check` ピーク RSS 741.5 → 415.7 MiB（-43.9%）・`specialize` 201.4 → 84.3 ms（2.39×）・IR 1 バイト一致） |
| PB40 | [LSP `textDocument/codeAction`（Quick Fix）における単一ラウンド `source.fixAll` 短絡構築と `ResidentSnapshot` 再利用](_completed/PB40-lsp-code-action-direct-fix-all-and-resident-reuse.md) | P1 | S | PB08, PB11, (G17) | done（2026-12-12。`lsp::fix_all`/`fix_edit` のディスク再走査撤去・`fix::run_with_initial` による初回診断再利用・`analyze_inputs_for_editor_diagnostics` の `ResidentSnapshot` 再利用を実装。`big` `codeaction-diagnostic-auto` 51.9 → 1.3 ms（39.9×）・`fixall` 1,165.1 → 1.4 ms（832×）、6/6 ゴールデン一致） |
| PB41 | [最適化ビルドにおけるナレッジグラフ自動生成の既定省略とデバッグビルドにおける並列オーバーラップ公開](_completed/PB41-elide-release-kg-and-parallel-debug-kg-publish.md) | P0 | S | PB35, PB38 | done（2026-12-13。既定の KG 生成を `check` および `-O0` デバッグ系のみに限定し、`build -O0` で `kg::build::complete` とバックエンド処理を並列オーバーラップ実行。`syn200 -O3 --emit llvm` 1,309.8 → 797.0 ms（-39.2%）・RSS -23.3%） |
| PB42 | [Windows ARM64 COFF 高速バックエンド対応と `-O0` デバッグビルドのインプロセス高速バックエンド既定化](_completed/PB42-windows-arm64-coff-fast-backend-and-default-o0-fast-build.md) | P0 | M | PB05, PB09, PB24, PB37 | done（2026-12-13。`tsuzuri-fast-backend` に `aarch64-pc-windows-msvc` COFF / BigObj 対応を追加して全 5 ホスト対応を完了し、適格な `-O0` ビルドで自動選択。`syn200 -O0` 1,826.8 → 1,059.7 ms（-42.0%）、`syn20 -O0` 編集 263.7〜264.9 ms） |
| PB43 | [埋め込み `.ll` ランタイムの到達可能性剪定とリリースビルド（`-O2`/`-O3`）の適応的並列 ThinLTO 既定化](_completed/PB43-embedded-ir-runtime-reachability-pruning-and-auto-thinlto-release.md) | P0 | L | PB03, PB13, PB37, (PB41), (PB42) | done（2026-12-13。`driver::prune` による未到達内部定義・宣言の $O(\|IR\|)$ 剪定、`probe_target_attributes` メモ化、および `>= 192 KiB` 自動並列 ThinLTO 選択を実装。`hello -O3` IR -66.6%、`syn20 -O3` -41.0%、`syn200 -O3` 12,523.6 → 2,615.9 ms（-79.1%）） |
| PB44 | [レガシー `TSUZURI_STRINGS=utf16` 移行モードの廃止と `TSUZURI_RANGE_FLAGS=proven` 算術フラグの既定化](_completed/PB44-retire-legacy-utf16-string-mode-and-enable-proven-range-flags.md) | P1 | M | PM03, PM15, PM16, PR02 | done（2026-12-13。`StringForm::Utf16` および `TSUZURI_STRINGS` 環境変数を廃止して単一正規コンパクト文字列に統一し、`RangeFlags::DEFAULT = Proven` へ昇格） |
| PB45 | [静的非ヒーププロヴェナンスによるデッド Drop 分岐除去と非再帰関数のダミー `loop` ブロック廃止](_completed/PB45-elide-static-dead-drops-and-nonrecursive-loop-blocks-in-ir.md) | P1 | M | PB16, PM12, PM16, PB44 | done（2026-12-13。非自己末尾再帰関数の冗長な `loop` プロローグ除去、リテラル・スタックバッファ・PM12 配列のデッド `@tz.free` 分岐除去、および `String`/`Utf8String`/`Array.len` 直接展開を実装） |
| PB46 | [`FixedArray.init` の直接呼び出しを要素数によらずインラインで下降し、定数の初期化子を memset にする（A45 の拡張）](_completed/PB46-fixed-array-init-direct-lowering-for-all-lengths.md) | P0 | S | PW00, PX05, A45, PR13 | done（2026-12-15。`src/closures.rs` の共通述語で全要素数とパイプライン形をインライン展開し、`src/llvm/emitter_expr.rs` で定数初期化子の `@llvm.memset`（`--coverage` 除外）と新規 `let` スロット直接書込みを実装。`regex -O3` ビルド `3,027.7 → 1,195.2 ms`（`PW01-after` 1,277.2 ms）・`__text` −41.3 KB、`deflate -O3` ビルド `2,080.7 → 1,094.5 ms`（`PW01-after` 1,190.6 ms）・`__text` −19.6 KB、`regex` 3 試行幾何平均 `0.891 → 0.817 ms`） |
| PB47 | [ランタイムキャッシュが空のときの `numeric`・C ランタイム・report のコンパイルを、コード生成ユニットのコンパイルと並行に行う](_completed/PB47-overlap-runtime-object-compiles-with-codegen-units.md) | P1 | M | PW01, PX05, PB51, PB01 | done（2026-12-15。`SlotPool`/`SlotGuard`/`parallel_with_slots` と `RuntimeJobs`・Phase 2 単一モジュール `split_single_module_compile` を実装し、全 10 ランタイム単位をユニットと並列化。自動 ThinLTO `-O3` `regex` 3.42 → 2.28 s［−33.3%］、単一モジュール `--lto full -O3` `regex` 4.28 → 2.45 s［−42.8%］、`synthetic (20)` `build-runtime-cold -O3` 1,620.3 → 1,082.4 ms、5 通りビルドのバイト同一性を確認） |
| PB48 | [`numeric.ll` を族単位の決定的な分割にし、埋め込みランタイムの経路と事前ビルドのない構成のコンパイル時間を減らす](_completed/PB48-numeric-runtime-family-partition-for-embedded-builds.md) | P2 | M | PW02, PX05, PB01, PB43, (PB49) | done（2026-12-16。`src/runtime_families.rs` で `numeric.ll` を 6 族（`core`/`int128`/`soft-format`/`fixed`/`decimal`/`rational`）へ決定論的に分割し、埋め込み経路・事前ビルドなし構成 `numeric-<set>.o`・`RuntimeJobs` へ統合、同梱ツールチェーンは D6 フォールバック（`smoke.mjs` `artifactFingerprint` 照合）維持。`examples/io -g -O3` −22.1%、`numeric-soft-format` −39.1%） |
| PB49 | [支配的なコード生成ユニットを決定的に分割し、`-O3` ビルドの critical path を短くする（PB46 の後の再計測で可否を決める）](_completed/PB49-dominant-codegen-unit-deterministic-split.md) | P2 | L | PW02, PB46, PX05, PB43, PB37 | done（2026-12-16。Phase 1 再計測で D4 通過を確認し、Phase 2 で D3(a) `>= 64 KiB` 支配モジュール昇格を実装［D3(b) 内部再分割は S3/サイズ増大のため棄却］。`deflate -O3` ビルド 1,075.6 → 911.4 ms［−15.3%］、`Main.tz` 1 行編集 −41.8%、バイナリサイズ 0 B 増、決定性全一致） |
| PB50 | [ThinLTO の分割を細かくし、1 行の編集の後の `-O3` 再ビルドで作り直す範囲を減らす](_completed/PB50-finer-thinlto-partitions-for-edit-rebuilds.md) | P3 | L | PW02, PX05, PB13, PB20, (PB49), (PB48) | done（2026-12-16。Phase 1 で `run-build.mjs` に `build-edit-body` `-O3` 多言語比較（C/C++/Go/Rust 非増分・増分、20/200 モジュール）と `ALGORITHM_EDIT_PROJECTS` を追加・計測。Tsuzuri 422.1 / 992.8 ms が Rust・C++・Go を下回り、`regex`/`deflate`/`dijkstra` も `PB49` 後に全モジュール分離済かつ critical path が単一支配ユニット内にあるため S1/S2/S3 により Phase 2 を見送り D6 で `done` 完了） |
| PB51 | [成果物キャッシュの保存のたびに `BuildCache::evict` が最大 4,096 項目の `metadata.json` を読み直し、コールドビルドの `cache` 段が項目数に比例して伸びる（4,096 項目を超えると 2 GiB の上限も効かない。`TSUZURI_CACHE_DIR=""` でもキーを計算する）](_completed/PB51-whole-build-cache-evict-scans-metadata-on-every-store.md) | P1 | M | PW00, PB07, PB38, (GA18) | done（2026-12-15。`EVICT_INTERVAL_MS`（10 分）間隔の `evict_if_due`、stat 統計＋256 区画窓按分・`.evicted` カーソル永続化・256 件上限、`TSUZURI_CACHE_DIR=""` 時の識別／キー省略を実装。4,000 項目 `hello-cold-store` `cache` 段 `3,297.8 → 86.6 ms`、6,000 項目 2.235 GiB が 4 回で 1.999 GiB へ収束、全 12 成果物 `cmp` 一致） |
| PB52 | [E30 の範囲の規則のもとで、縮小解析が「root の宣言名を書く依存パッケージの本文は root に届きうる」として扱う規則（`Summary::reaching`、PB27 の Phase 3）を見直す（root と依存パッケージが同じ型の名前を宣言するだけで、依存パッケージの要約が使われない）](_completed/PB52-reduced-analysis-root-name-rule-under-package-scope.md) | P2 | M | PW05 | done（2026-12-21。Wave 9（PW09）。E30 リーク 5 件修正 + `RootNames::owns` 強化 + 単語一致規則解除。`--collide-pair` の `check-no-kg` 437.3 → 69.1 ms） |
| PB53 | [`const def` の中の表で、要素を浅い値に置き換える代入（`table[i] = None` など）を繰り返すと、`tsuzuri check` の時間が要素数の 2 乗で増える](PB53-const-eval-quadratic-element-assignment.md) | P3 | S | – | todo |
| PB54 | [要素が 1,024 個を超える固定長配列を持つ値を返すか、`Vec.push`・関数値・`dyn` のメソッドに渡すか、代入の右辺の `if` で選ぶか、その型に `Drop` を付けると、最適化ビルドの時間が数秒から 1 分以上になる](PB54-large-aggregates-compile-time.md) | P2 | L | GC32 | todo |
| PB55 | [単発 CLI `tsuzuri check` の無変更時・前段入力キー短絡キャッシュ](PB55-pre-analysis-warm-check-short-circuit.md) | P1 | S | – | todo |
| PB56 | [単発 CLI `tsuzuri check` のディスク永続ルート増分検査（関数本体編集）とルート KG 再利用](PB56-disk-persisted-root-incremental-check-and-kg-reuse.md) | P1 | L | PB55, GD18, GD19, (GC82) | todo |

## `_features` との関係

機能チケットと重なる性能施策は、重複して仕様を書かず、次のように分担します。

| 機能チケット | 分担 |
| --- | --- |
| [F08](../_features/_completed/F08-wide-simd-multiversioning.md) 256-bit SIMD と CPU 多版化 | PR05・PR29・PR30 は UTF 処理のカーネルに F08 の仕組みを使う。[D19](../_features/_completed/D19-utf8string-zero-copy-bytes-and-validation.md) は `Utf8String.as_bytes`・`is_valid`・`from_slice` と `std/Utf8String.tz` 内の二重検証除去、[D32](../_features/_completed/D32-utf8-error-offset-lossy-and-streaming-decoder.md) はエラー位置・ゼロコピー借用検証・`U+FFFD` Lossy 置換・ストリーミングデコードの公開 API、PR29 は 32-bit Shift-DFA スカラー検証と SIMD 窓跨ぎ継続、PR30 は検証済み `utf8string` の無検証 UTF-16 変換と標準 I/O・CBOR の二重検証除去を分担する |
| [F11](../_features/_completed/F11-wasm-memory-limit.md) WASM メモリ上限 | PM05 の WASM allocator は F11 の上限設定と整合させる |
| [F12](../_features/_completed/F12-bounds-check-elimination.md) 境界検査の除去 | 境界検査の基礎は F12、整数範囲と算術フラグは PR02、長さ非負の LLVM 伝達は PR09、`assert`・定数マスク・レコード内不変長配列フィールドの境界検査除去は PR10、残りマージン関係証明は PR15、動的ビットマスク・`else` 枝否定・`Vec`／文字列添字への拡張は PR24、非ゼロ変数範囲 `for idx in beg ..< fin` と単調縮小添字 `(i - 1) >>> K` の証明は PR33、`Simd.load`/`store` の境界検査除去と `Simd.to_bitmask`・`any`/`all` リダクション下降は [F19](../_features/_completed/F19-simd-bitmask-reduction-and-bounds.md)、`Simd.sum_lanes` の整数リダクション下降は PR22 |
| [C09](../_features/_completed/C09-hash-map.md) ハッシュ表と `Vec` 更新 | `Vec` の `ref mut` 縮小・予約操作と `HashMap`／`HashSet` の `ref mut` 更新・単一プローブ `get_or_insert` 公開 API は [C23](../_features/_completed/C23-vec-and-hashmap-in-place-mutation-apis.md)、`HashMap`／`HashSet` の `slots` 幅適応圧縮（1/2/4/8 B）とスカラーキーの冗長 `hash` 保持削減は PM14 |
| [E08](../_features/_completed/E08-os-api.md) ファイルと標準入出力 | `File.read_into`・`write_slice` と 5 ホスト共通の `File.stdin`・`stdout`・`stderr` 公開 API は [E27](../_features/_completed/E27-file-buffer-io-and-standard-streams.md)、ストリーム共通の `BufReader`・`BufWriter` は [E24](../_features/_completed/E24-buffered-io-reader-and-writer.md)、`IO.readln` の C ランタイム（`io.c`）1 バイト `fgetc` 廃止は PR32 |
| [C13](../_features/_completed/C13-array-bulk-memcpy-and-copy-within.md) 配列一括操作 | `Array.blit`・`Array.fill`・`Array.copy_within` は C13、`Vec` の一括追記・借用ビューは [C14](../_features/_completed/C14-vec-bulk-extend-and-slice-views.md)、`Vec.push`・`Vec.push_mut` のホット／コールド分離は PR23、スライス `deref`／配列複製の `@llvm.memcpy` 化と構造的 `Eq`/`Ord` の `@memcmp` 化は PR12 |
| [E09](../_features/_completed/E09-network.md) ネットワーク API | `Net.read_into`・`write_slice`・`set_nodelay` は [E22](../_features/_completed/E22-net-buffer-io-and-nodelay.md)、`write_vectored`・Unix ドメインソケットは [E23](../_features/_completed/E23-net-vectored-write-and-unix-sockets.md)、バッファ付き I/O は [E24](../_features/_completed/E24-buffered-io-reader-and-writer.md)、リスナー構成・Keep-Alive・`Context` キャンセルは [E25](../_features/_completed/E25-net-listen-options-keepalive-and-context-cancel.md)、ゼロコピーファイル送信は [E26](../_features/_completed/E26-net-zero-copy-sendfile.md)、`src/runtime/net.c` のロックフリー参照と期限時計遅延は PR11、tzroutine ネットポーラーの Windows `IOCP`・Linux `io_uring` 化は PR21、POSIX `kqueue`・`epoll` の常設エッジトリガ・バッチ起床・局所タイマー化は PR26 |
| [F13](../_features/_completed/F13-custom-allocators.md) allocator の差し替え | ホスト提供の allocator は F13、内部 allocator の性能は PM05・PM11、スコープ付き線形バンプアロケータは [C17](../_features/_completed/C17-bump-arena-scoped-allocator.md) |
| [G11](../_features/_completed/G11-incremental-build.md) whole-build cache | PB01 の事前ビルド成果物は G11 と同じ cache の規則を使う。入力キーによる前段判定は PB17、ツール識別のディスクメモ化は PB18 |
| [G16](../_features/_completed/G16-debugger-experience.md) デバッガ体験 | DWARF・CodeView・LLDB 整形は G16、macOS ローカル `-g` での debug map 活用と `dsymutil` 省略は PB23 |
| [G17](../_features/_completed/G17-incremental-compilation.md) 増分コンパイル | モジュール単位のフロントエンド cache（構文解析の結果と interface の要約、ディスク上）は G17、常駐プロセスと watch は PB06、常駐インメモリ増分検査は PB11、関数単位の増分コード生成と codegen unit の並列コンパイルは PB07・PB09、フロントエンド・`emit` の並列化は PB04・PB10・PB19・PB21。旧 G17 Phase 0 の計測は PX01・PX03 が持つ |
| [E04](../_features/_completed/E04-packages.md) パッケージ管理 | マニフェスト・ロック・依存解決は E04、依存パッケージの要約による `check` の縮小解析は PB20、その適用範囲の拡張は PB27（知識グラフを書く `check`、常駐プロセス、名前の重なり、エラー）と PB29（言語サーバー、総称宣言、知識グラフの書き出しの固定費）、build 側の省略は PB28、知識グラフの行の記録を契約のモードごとに使うのは PB34、E30 のパッケージの範囲の規則のもとでの root の宣言名の判定（`Summary::reaching`）の見直しは PB52 |
| [F10](../_features/_completed/F10-concurrency-primitives.md) 並行プリミティブ | `Atomic`・`Mutex` の利用者 API は F10、task プールの実装は PR06。内部可変な型の判定 `Type::has_interior_mutability` は F10、属性への反映（`Type::is_frozen`）は PR01、関数呼び出し跨ぎの `frozen` 共有参照・不変配列への不変ロード証明は PR25 |
| [C19](../_features/_completed/C19-zero-alloc-value-iterator-protocol.md) 値の反復子 | 借用を持つ反復子（`Iter.slice` など）にアダプタを重ねたときの借用検査の不具合は [GA27](../_features/_completed/GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md)、`Iter` の連鎖を 1 つのループにする生成コードは PR71。PR71 は GA27 の Phase 1・2 の後に着手する |
| [E12](../_features/_completed/E12-ffi-extensions.md) FFI の拡張 | `extern` の構文とリンク指定は E12、bitcode 出力と言語間 LTO は PR08 |
| [D07](../_features/_completed/D07-string-interpolation.md) 文字列補間 | 書式指定で `numeric.ll` に関数を足すのは D07（要承認）、数値の表示・解析の高速化は PR04 |
| [G18](../_features/_completed/G18-bench-coverage.md) 言語内ベンチマーク | 利用者向けの `tsuzuri bench` は G18、リポジトリの計測基盤は PX01–PX03 |
| [A15](../_features/_completed/A15-copy-cost-visibility.md) 暗黙の複製の可視化 | 複製の除去そのものは PM07 |
| [A17](../_features/_completed/A17-last-use-move.md) 最後の使用での移動 | A17 の X1（借用の根の局所を関数全体で移動しない）の精密化は PM10。[A39](../_features/_completed/A39-field-exclusive-borrow.md) のフィールドの排他借用と [NC20](../_features/_completed/NC20-compound-assignment-and-mutable-index-views.md) の `+=` などの対象の借用が作る借用の根も PM10 が扱う。A39・NC20 の構文と意味はそれぞれのチケット |
| [A16](../_features/_completed/A16-fixed-arrays.md) 固定長配列 | 値型の配列による確保の削減は A16、既存の型の配置は PM01 |
| [D10](../_features/_completed/D10-f16-hardware.md) f16 のハードウェア経路 | 数値型の演算経路は D10 |

## 推奨フェーズ

### 第16フェーズ（Wave 29：Blood 横断ベンチマーク比較からの性能・省メモリ・単発増分検査の改善）の実装方針（2026-12-25）

Blood `v0.0.22` との 10 言語・全 58 ワークロード・`build20`・`hello` の横断ベンチマーク比較（Apple M1 Max、`-O3 --cpu generic`、独立 3 試行、生データ `target/perf/blood-comparison/`）と、`src/`・`std/`・全既存チケットの重複監査から特定した非重複施策 **11 件**（`_perfs/` の `PB55`・`PB56`・`PM30`〜`PM34`・`PR98`・`PR99` と、`_features/` の `D33`・`D34`）を、独立した Wave 29（[PW29](PW29-wave29-blood-benchmark-performance-and-incremental-check.md)）に束ねました（`PW12`〜`PW28` の 369 件の件数・構造は変更しません）。

| Wave | 親 | 子チケット | 承認 |
| --- | --- | --- | --- |
| 29. Blood `v0.0.22` 横断ベンチマーク比較からの性能・省メモリ・単発増分検査の改善（11 件） | [PW29](PW29-wave29-blood-benchmark-performance-and-incremental-check.md) | [PB55](PB55-pre-analysis-warm-check-short-circuit.md)・[PB56](PB56-disk-persisted-root-incremental-check-and-kg-reuse.md)・[PM30](PM30-streaming-string-join-producer-fusion.md)・[PM31](PM31-zero-copy-string-split-length-and-stack-views.md)・[PM32](PM32-utf8string-inline-sso-and-untagged-borrow.md)・[PM33](PM33-sort-last-use-buffer-theft-and-single-scratch-mut-sort.md)・[PM34](PM34-pure-heap-early-free-and-slice-copy-new-array.md)・[PR98](PR98-range-proof-length-aliases-heap-sift-and-32bit-div-parse.md)・[PR99](PR99-tzroutine-scope-inline-caller-and-batch-multi-wakeup.md)・[D33](../_features/D33-integer-carrying-add-borrowing-sub-and-mul-wide.md)・[D34](../_features/D34-regex-simd-teddy-flat-dfa-and-onepass-captures.md) | 承認済み（2026-12-25、D-78: PM32・D33）。ほか 9 件は不要 |

- 5 本のファイル非重複レーン（① `PB55 → PB56`、② `PM30 → PM31 → PM32 → PM33 → PM34`、③ `PR98 → D33`、④ `D34`、⑤ `PR99`）で並列実装可能です。

### 第15フェーズ（Wave 12〜28：Lean 4 と F* の形式モデル検証で見つけた欠陥の修正）の実装方針（2026-12-24）

Lean 4 と F* による形式モデル検証の 3 回の調査（`_features/` の GA62〜GA88・GD80〜GE11、`_perfs/` の PR74・PR75 の計 60 件）と 71 領域の網羅調査（`_features/` の GA89〜GA99・GB01〜GB10・GB14〜GB99・GC01〜GC99・GD01〜GD79、`_perfs/` の PB53・PB54・PR76〜PR97 の計 309 件）で見つけた全未着手 `todo` チケット **369 件**を、優先度（P0 → P1 → P2 → P3）× 機能領域ごとに 1 Wave あたり 15〜28 件のキリの良い **17 個の Wave（`PW12`〜`PW28`）** に再編成しました（macOS CI 経過観察中で `blocked` の [G64](../_features/G64-macos-test-process-heap-corruption-abort.md) 1 件のみ Wave 外とします）。調べた範囲と方法は [PW12-appendix-coverage.md](_completed/PW12-appendix-coverage.md) にあります。

| Wave | 親 | 子チケット | 承認 |
| --- | --- | --- | --- |
| 12. 最適化パス（範囲証明・簡約器・ストリーム融合・遅延文字列）とコード生成・解放計画・ABI のメモリ安全性（P0・24 件） | [PW12](_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) | [GA68](../_features/_completed/GA68-ranges-flow-facts-after-own-assignment.md)・[GA62](../_features/_completed/GA62-ranges-flow-cfg-soundness.md)・[GD80](../_features/_completed/GD80-ensures-index-check-removed-after-early-return.md)・[GB84](../_features/_completed/GB84-simplify-keep-value-when-place-replaces-it.md)・[GA70](../_features/_completed/GA70-simplifier-lent-temporary-lifetime-and-release-order.md)・[GA71](../_features/_completed/GA71-simplifier-pipe-block-copies-borrowed-place.md)・[GB31](../_features/_completed/GB31-inlined-checked-body-caught-by-caller-try.md)・[GA63](../_features/_completed/GA63-fusion-law-soundness.md)・[GA72](../_features/_completed/GA72-fusion-moves-statements-across-producer.md)・[GB18](../_features/_completed/GB18-fusion-pipe-argument-order-and-nested-drops.md)・[GA90](../_features/_completed/GA90-fusion-ignores-casts-in-indexes-lengths-and-arguments.md)・[GA92](../_features/_completed/GA92-fusion-misreads-reference-elements.md)・[GB86](../_features/_completed/GB86-fusion-delays-drops-of-callee-locals.md)・[GC26](../_features/_completed/GC26-fusion-replaces-borrowed-or-late-array-length-by-its-count.md)・[GC57](../_features/_completed/GC57-unreachable-move-gives-away-live-slot.md)・[GC58](../_features/_completed/GC58-pattern-takes-part-of-meeting-slot.md)・[GA99](../_features/_completed/GA99-tail-call-argument-early-return-clobbers-result.md)・[GB01](../_features/_completed/GB01-jump-after-record-wrapper-argument-double-free.md)・[GC59](../_features/_completed/GC59-for-source-dropped-before-body-locals-on-return.md)・[GD67](../_features/_completed/GD67-string-views-read-text-after-its-owner-is-freed.md)・[GC60](../_features/_completed/GC60-recursive-cell-reused-while-value-is-bound.md)・[GB32](../_features/_completed/GB32-nocapture-exclusive-slice-elements.md)・[GA98](../_features/_completed/GA98-arm64-o0-aggregate-argument-layout.md)・[GD66](../_features/_completed/GD66-rational-parse-stack-buffer-overflow.md) | 不要 |
| 13. 所有権・借用検査・パターン分解・`dyn`・`Seq` のメモリ安全性（P0・15 件） | [PW13](_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) | [GA69](../_features/_completed/GA69-region-contract-stores-borrow-of-temporary.md)・[GA74](../_features/_completed/GA74-serial-callback-analysis-skips-active-pattern-steps.md)・[GC46](../_features/_completed/GC46-store-memo-key-skips-second-callback-call.md)・[GD62](../_features/_completed/GD62-recursive-and-list-move-functions-lose-stored-borrows.md)・[GD63](../_features/_completed/GD63-chosen-references-and-shares-lose-borrows-early.md)・[GD64](../_features/_completed/GD64-operand-of-operator-not-borrowed.md)・[GC34](../_features/_completed/GC34-operator-result-drops-operand-borrows.md)・[GD48](../_features/_completed/GD48-reject-writes-through-shared-references.md)・[GA89](../_features/_completed/GA89-list-literal-element-moved-without-relocation.md)・[GD65](../_features/_completed/GD65-pattern-copy-kept-as-view.md)・[GC61](../_features/_completed/GC61-dyn-slot-store-facts-by-vtable-slot.md)・[GC56](../_features/_completed/GC56-dyn-slot-adapter-parameter-count.md)・[GC55](../_features/_completed/GC55-dyn-method-callback-frees-stack-environment.md)・[GC79](../_features/_completed/GC79-seq-hidden-state-capture-check.md)・[GC77](../_features/_completed/GC77-captured-seq-closure-clone-calls-null.md) | 承認済み（2026-12-24、D-75: GC34）。ほかは不要 |
| 14. 最適化パス（範囲入口・簡約器・ストリーム融合）・契約証明（`prove`）・純粋性・定数評価の欠陥修正（P1・21 件） | [PW14](_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) | [GA91](../_features/_completed/GA91-let-rec-group-entry-facts.md)・[GB85](../_features/_completed/GB85-simplify-preserve-explicit-ref-temporary-lifetime.md)・[GB87](../_features/_completed/GB87-simplify-borrowed-callback-copy-dangles.md)・[GA93](../_features/_completed/GA93-callback-through-two-wrappers-invalid-ir.md)・[GA94](../_features/_completed/GA94-let-else-jump-in-value-block-invalid-ir.md)・[GA76](../_features/_completed/GA76-simplifier-unsubstituted-inlined-parameter-panics.md)・[GB34](../_features/_completed/GB34-simplifier-keeps-tail-call-kinds.md)・[GA73](../_features/_completed/GA73-fusion-ignores-exits-of-producer-and-consumer.md)・[GD68](../_features/_completed/GD68-fusion-moves-loop-header-pushes-past-exits.md)・[GB88](../_features/_completed/GB88-fusion-panics-on-new-element-type-and-lost-binding.md)・[GA77](../_features/_completed/GA77-fused-allocation-size-trap-kind.md)・[GB89](../_features/_completed/GB89-fusion-loses-negative-length-and-heap-limit-traps.md)・[GD14](../_features/_completed/GD14-fused-output-allocated-before-producer-traps.md)・[GA66](../_features/_completed/GA66-prove-smt-contract-div-and-pattern-bind.md)・[GB05](../_features/_completed/GB05-prove-ignores-traps-in-user-drop.md)・[GB06](../_features/_completed/GB06-prove-skips-generic-and-active-pattern-contracts.md)・[GC97](../_features/_completed/GC97-contract-tests-early-return.md)・[GA64](../_features/_completed/GA64-pure-rules-pipe-and-comprehension-bypass.md)・[GC78](../_features/_completed/GC78-pure-check-misses-element-instances.md)・[GA65](../_features/_completed/GA65-const-machine-fill-return-and-utf8-mask.md)・[GC24](../_features/_completed/GC24-type-level-const-comparisons-evaluated-at-64-bits.md) | 承認済み（2026-12-24、D-75: GD14）。ほかは不要 |
| 15. 借用検査・構文と計算式・名前と型別名の解決・常駐検査/REPL/影響テストの欠陥修正（P1・22 件） | [PW15](_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) | [GA95](../_features/_completed/GA95-partial-callbacks-keep-exclusive-captures.md)・[GA97](../_features/_completed/GA97-callee-keeps-borrow-of-temporary-argument.md)・[GB02](../_features/_completed/GB02-operand-store-target-loses-borrow.md)・[GD69](../_features/_completed/GD69-callback-result-borrow-proof-lost-at-joins-and-returns.md)・[GD70](../_features/_completed/GD70-pipeline-topic-skips-escape-checks.md)・[GD20](../_features/_completed/GD20-moved-exclusive-reference-skips-kept-borrow.md)・[GD23](../_features/_completed/GD23-lender-parameter-keeps-callee-local.md)・[GD24](../_features/_completed/GD24-function-value-handing-out-writer-is-no-sink.md)・[GD21](../_features/_completed/GD21-callback-store-through-local-wrapper-lost.md)・[GD22](../_features/_completed/GD22-unseen-function-value-lends-its-own-value.md)・[GD38](../_features/_completed/GD38-implicit-computation-body-builder-selection.md)・[GD39](../_features/_completed/GD39-bare-return-operand-and-interpolation-b-hole.md)・[GD49](../_features/_completed/GD49-brace-first-indented-body-ends-early.md)・[GD81](../_features/_completed/GD81-brace-block-branch-with-do-bang-not-executed.md)・[GD25](../_features/_completed/GD25-while-let-in-builder-recurses-instead-of-while.md)・[GD82](../_features/_completed/GD82-type-alias-length-constant-resolved-in-using-module.md)・[GD83](../_features/_completed/GD83-dotted-type-lookup-reaches-private-nested-module.md)・[GD72](../_features/_completed/GD72-index-assignment-moves-or-misreads-exclusive-reference.md)・[GD18](../_features/_completed/GD18-resident-body-edit-panics-or-misses-e1013.md)・[GD19](../_features/_completed/GD19-resident-knowledge-graph-loses-tests.md)・[GC82](../_features/_completed/GC82-affected-tests-ignore-const-type-manifest-changes.md)・[GC83](../_features/_completed/GC83-repl-merge-replaces-wrong-items.md) | 承認済み（2026-12-24、D-75: GD38・GD49・GC83；D-76: GD81）。ほかは不要 |
| 16. コード生成・ThinLTO・WebAssembly・ホスト ABI・FFI（C/ObjC/COM/Win32）の欠陥修正（P1・19 件） | [PW16](_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) | [GA75](../_features/_completed/GA75-match-i128-switch-wrong-arm-at-o0-aarch64.md)・[GC62](../_features/_completed/GC62-let-rec-direct-call-sees-slice-writes-to-captured-array.md)・[GC63](../_features/_completed/GC63-ensures-body-needs-its-own-scope-for-early-return.md)・[GC64](../_features/_completed/GC64-recursive-cell-leaf-lost-across-alternatives.md)・[GB10](../_features/_completed/GB10-jump-leaks-formatted-hole-buffer.md)・[GC18](../_features/_completed/GC18-thinlto-unify-equal-struct-layouts.md)・[GB39](../_features/_completed/GB39-mask8x32-crosses-cpu-version-boundary.md)・[GD84](../_features/_completed/GD84-wasm-simd128-lane-logical-right-shift.md)・[GC23](../_features/_completed/GC23-wasm-heap-grows-every-round.md)・[GB36](../_features/_completed/GB36-trap-boundary-restores-caller-thread-state.md)・[GC80](../_features/_completed/GC80-trap-return-stale-tracked-entry-double-free.md)・[GC81](../_features/_completed/GC81-shared-libraries-share-tsuzuri-alloc.md)・[GD56](../_features/_completed/GD56-header-callback-types-panic.md)・[GD57](../_features/_completed/GD57-export-replaces-runtime-helper.md)・[GB03](../_features/_completed/GB03-bindgen-narrow-stack-arguments-apple-arm64.md)・[GD26](../_features/_completed/GD26-com-clone-cast-of-temporary-panics.md)・[GD27](../_features/_completed/GD27-objc-block-state-lost-in-parallel-emission.md)・[GD28](../_features/_completed/GD28-pin-callbacks-called-from-objc-release.md)・[GD29](../_features/_completed/GD29-windows-extern-collides-with-runtime-declarations.md) | 承認済み（2026-12-24、D-75: GD57；D-76: GD84；D-77: GD84）。ほかは不要 |
| 17. 並行ランタイム（`tzroutine`）・OS 入出力とソケット・数値計算と正規表現の欠陥修正（P1・25 件） | [PW17](_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) | [GB37](../_features/_completed/GB37-false-deadlock-while-host-thread-will-wake.md)・[GB38](../_features/_completed/GB38-wasm-threads-false-deadlock-help-rule.md)・[GC19](../_features/_completed/GC19-wake-an-idle-processor-after-handoff-and-yield.md)・[GC20](../_features/_completed/GC20-refresh-running-record-after-blocking-call.md)・[GC21](../_features/_completed/GC21-preempt-loops-of-bulk-copies-and-fills.md)・[GC22](../_features/_completed/GC22-keep-readiness-for-every-waiter-of-a-socket.md)・[GB04](../_features/_completed/GB04-seq-callback-missing-from-concurrency-callgraph.md)・[GB07](../_features/_completed/GB07-tzroutine-stack-bound-undercounts-aggregate-spills.md)・[GB08](../_features/_completed/GB08-net-read-frame-jumps-over-tzroutine-stack-guard.md)・[GB09](../_features/_completed/GB09-tzroutine-stack-bound-ignores-llvm-inlining.md)・[GC98](../_features/_completed/GC98-process-run-overlap-sigpipe-and-inherited-pipe.md)・[GC99](../_features/_completed/GC99-file-write-to-broken-pipe-ends-process-by-sigpipe.md)・[GD01](../_features/_completed/GD01-concurrent-io-gets-mixes-lines-over-1025-bytes.md)・[GD02](../_features/_completed/GD02-closed-std-descriptor-reused-by-opened-file.md)・[GB44](../_features/_completed/GB44-net-accept-unix-drops-closed-client-on-macos.md)・[GD71](../_features/_completed/GD71-rational-approximate-and-zero-plus-min.md)・[GB35](../_features/_completed/GB35-floor-div-and-ieee-remainder-wrong-integer-quotient.md)・[GD17](../_features/_completed/GD17-regex-nullable-loop-priority.md)・[GB40](../_features/_completed/GB40-linalg-pivot-tolerance-false-singular.md)・[GB41](../_features/_completed/GB41-svd-rotation-threshold-never-settles.md)・[GB42](../_features/_completed/GB42-cholesky-solve-batched-factor-vector-rhs.md)・[GB43](../_features/_completed/GB43-einsum-ellipsis-different-ranks-trap.md)・[GD40](../_features/_completed/GD40-eig-scale-invariance.md)・[GD41](../_features/_completed/GD41-eig-shared-blocks-and-shift-stalls.md)・[GD50](../_features/_completed/GD50-polynomial-roots-balance-companion-matrix.md) | 承認済み（2026-12-24、D-75: GB37・GB38・GC99・GB40・GD50）。ほかは不要 |
| 18. 所有権・借用検査の誤拒否と解放順序・コピー省略・借用検査計算量の改善（P2・24 件） | [PW18](_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) | [GA81](../_features/_completed/GA81-compound-assignment-to-let-mut-record-field.md)・[GB14](../_features/_completed/GB14-move-of-shared-reference-holder-rejected-while-reborrowed.md)・[GB15](../_features/_completed/GB15-serial-callback-forwarding-and-list-fold-rejected.md)・[GB16](../_features/_completed/GB16-optional-index-of-temporary-rejected.md)・[GB17](../_features/_completed/GB17-stored-callback-through-adapter-rejected-as-local-borrow.md)・[GC42](../_features/_completed/GC42-declared-capture-constraint-not-checked-at-calls.md)・[GD88](../_features/_completed/GD88-arena-bracket-write-without-base-guard.md)・[GD42](../_features/_completed/GD42-borrow-ends-after-last-use-within-a-statement.md)・[GD43](../_features/_completed/GD43-pipe-stage-checked-like-a-direct-call.md)・[GD44](../_features/_completed/GD44-tuple-assign-position-and-internal-names-in-diagnostics.md)・[GC67](../_features/_completed/GC67-std-lambda-ownership-errors-without-call-site.md)・[GB63](../_features/_completed/GB63-pattern-view-of-owned-function-rejected.md)・[GB64](../_features/_completed/GB64-consuming-list-arm-rejects-owned-functions.md)・[GB33](../_features/_completed/GB33-simplifier-drop-order-when-a-later-argument-jumps.md)・[GB45](../_features/_completed/GB45-maybe-result-blocks-keep-arc-owners-and-drop-time.md)・[GB91](../_features/_completed/GB91-drop-order-spec-and-implementation-mismatches.md)・[GD90](../_features/_completed/GD90-self-tail-forwarded-argument-listed-as-copy.md)・[PR77](_completed/PR77-pipeline-last-use-copies.md)・[PR83](_completed/PR83-iter-unfold-clones-step-closure.md)・[PR95](_completed/PR95-list-tail-consumed-in-loops-copies-the-rest.md)・[GD05](../_features/_completed/GD05-simplify-inlined-lambda-copies.md)・[PR86](_completed/PR86-type-walks-without-memo.md)・[PR87](_completed/PR87-borrow-checker-duplicate-loans.md)・[PR97](_completed/PR97-nested-or-patterns-exponential-ownership-check.md) | 承認済み（2026-12-24、D-75: GD43・GB64・GB45・GB91・GD05）。ほかは不要 |
| 19. 構文解析・パターン網羅性・計算式・名前解決・型推論・コンパイル時定数評価の誤拒否修正（P2・25 件） | [PW19](_completed/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) | [GA67](../_features/_completed/GA67-exhaustiveness-long-bytestring-signature.md)・[GA80](../_features/_completed/GA80-parenthesized-pattern-nested-negative-literal.md)・[GC27](../_features/_completed/GC27-function-guard-condition-read-as-pattern.md)・[GD51](../_features/_completed/GD51-multiline-application-and-let-block-layouts.md)・[GD92](../_features/_completed/GD92-contract-lines-before-record-update-body.md)・[GD58](../_features/_completed/GD58-bigint-wide-literals-type-alias-and-patterns.md)・[GC40](../_features/_completed/GC40-counted-loop-rejected-in-computation-body.md)・[GD91](../_features/_completed/GD91-implicit-builder-inference-destructuring-let-and-literals.md)・[GD94](../_features/_completed/GD94-space-before-bang-read-as-computation-keyword.md)・[GA82](../_features/_completed/GA82-unsuffixed-literal-group-typing-order.md)・[GB19](../_features/_completed/GB19-pure-def-callback-hidden-by-purity-cast.md)・[GB46](../_features/_completed/GB46-private-case-hides-own-active-pattern.md)・[GB47](../_features/_completed/GB47-instance-overlap-budget-counts-disjoint-heads.md)・[GB48](../_features/_completed/GB48-function-type-alias-parameter-count.md)・[GB65](../_features/_completed/GB65-marker-constraints-not-entailed-structurally.md)・[GC31](../_features/_completed/GC31-new-fixed-array-reports-e1005.md)・[GC37](../_features/_completed/GC37-rec-required-on-std-function-from-instance.md)・[GD06](../_features/_completed/GD06-dyn-partial-application-order.md)・[GD87](../_features/_completed/GD87-module-key-collision-between-path-and-namespace.md)・[GA78](../_features/_completed/GA78-const-utf8string-of-str-lone-surrogate.md)・[GA79](../_features/_completed/GA79-const-eval-vec-holding-locals-false-e1026.md)・[GC66](../_features/_completed/GC66-const-def-nested-vec-push-skips-nesting-limit.md)・[GC33](../_features/_completed/GC33-type-level-constant-expressions-rejected.md)・[GD85](../_features/_completed/GD85-type-alias-parenthesized-length-parameter-substitution.md)・[GD86](../_features/_completed/GD86-computed-const-in-instance-method-or-contract-type.md) | 承認済み（2026-12-24、D-75: GC27・GD51・GD58・GA82・GD06；D-76: GD94・GD87）。ほかは不要 |
| 20. 効果属性・契約証明・整形と自動修正（`fmt`・`fix`）・LSP/MCP/知識グラフ/REPL の改善（P2・23 件） | [PW20](_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) | [GB54](../_features/_completed/GB54-effects-callbacks-in-exclusive-slices.md)・[GB90](../_features/_completed/GB90-no-trap-accepts-negative-vec-capacity.md)・[GC85](../_features/_completed/GC85-no-trap-accepts-negative-parallel-count.md)・[GC86](../_features/_completed/GC86-no-trap-array-rest-and-active-pattern-index.md)・[GC84](../_features/_completed/GC84-terminates-recursion-through-function-values.md)・[GC36](../_features/_completed/GC36-effect-check-counts-drops-that-never-run.md)・[GC35](../_features/_completed/GC35-hidden-drops-in-effect-checks-and-fusion.md)・[GD31](../_features/_completed/GD31-effect-summary-limit-counts-whole-program.md)・[GD03](../_features/_completed/GD03-prove-pipes-tuple-equality-pattern-parameters.md)・[GD89](../_features/_completed/GD89-while-let-false-w1003-on-in-place-slice-update.md)・[GC38](../_features/_completed/GC38-fmt-refuses-accepted-layouts.md)・[GD93](../_features/_completed/GD93-formatter-keyword-member-names-and-and-bang.md)・[GC39](../_features/_completed/GC39-fix-certain-edits-punned-field-and-renamed-builtin.md)・[GB61](../_features/_completed/GB61-lsp-rename-misses-uses.md)・[GB62](../_features/_completed/GB62-type-annotation-in-do-body-has-no-reference.md)・[GC43](../_features/_completed/GC43-mcp-tz-check-ignores-capabilities.md)・[GC44](../_features/_completed/GC44-mcp-root-removed-from-wrong-paths.md)・[GC88](../_features/_completed/GC88-kg-missing-implicit-call-edges.md)・[GB59](../_features/_completed/GB59-diagram-types-escape-region-braces.md)・[GB60](../_features/_completed/GB60-diagram-ownership-false-transitions-and-lost-events.md)・[GC41](../_features/_completed/GC41-api-diff-active-pattern-payloads.md)・[GC89](../_features/_completed/GC89-layout-block-span-and-repl-statement-boundaries.md)・[GC90](../_features/_completed/GC90-trap-position-prefix-match.md) | 承認済み（2026-12-24、D-75: GB90・GC85・GC84・GC35・GD31・GB60）。ほかは不要 |
| 21. コード生成・保証された末尾呼び出し・高速バックエンド・WebAssembly・カバレッジとコンパイル時間の改善（P2・20 件） | [PW21](PW21-wave21-p2-codegen-tail-calls-wasm-coverage-and-compile-time.md) | [PR74](PR74-drop-plan-short-circuit-self-tail.md)・[GD04](../_features/GD04-mutual-tail-calls-lose-the-guarantee-and-overflow-the-stack.md)・[PR75](PR75-pipeline-function-value-callee-escape-classification.md)・[GC32](../_features/GC32-wasm-more-than-1000-parameters.md)・[PB54](PB54-large-aggregates-compile-time.md)・[PR85](PR85-drop-code-inlined-per-site.md)・[PR88](PR88-interpolation-many-holes-compile-time.md)・[GB55](../_features/GB55-cpu-functions-accepted-by-check-fail-to-build.md)・[GC70](../_features/GC70-freestanding-x86-64-rounding-calls-libm.md)・[GC25](../_features/GC25-fast-backend-tzroutine-stack-bound.md)・[GD59](../_features/GD59-debug-info-lost-with-trap-info-in-wrappers.md)・[GD76](../_features/GD76-size-levels-ignored-by-clang-23-for-ir-input.md)・[GB22](../_features/GB22-overflow-report-and-coverage-skip-instance-methods.md)・[GB24](../_features/GB24-coverage-counts-lines-after-early-exit.md)・[GB23](../_features/GB23-bench-hoists-work-out-of-measured-loop.md)・[GD74](../_features/GD74-wasm-memcmp-undefined-for-wide-comparisons.md)・[GD95](../_features/GD95-wasm32-o0-byte-match-table-invalid-module.md)・[GD75](../_features/GD75-wasm-js-hosts-use-stale-instances-and-views.md)・[PR78](PR78-wasm-heap-linear-free-list-scans.md)・[PR82](PR82-wasm-realloc-returns-surplus-when-shrinking.md) | 承認済み（2026-12-24、D-75: GD04・GB55・GD76・GB24・GB23）。ほかは不要 |
| 22. 並行ランタイム（`tzroutine`）・OS 入出力とソケット・FFI/バインディング生成・macOS バンドルの改善（P2・23 件） | [PW22](PW22-wave22-p2-runtime-concurrency-io-ffi-bindings-and-macos-bundle.md) | [GB20](../_features/GB20-context-done-outlives-last-handle.md)・[GB51](../_features/GB51-idle-host-thread-silences-deadlock-report.md)・[GC28](../_features/GC28-rwmutex-readers-starve-under-continuous-writers.md)・[GC29](../_features/GC29-select-first-choice-of-new-tzroutines-is-not-random.md)・[GB21](../_features/GB21-recursion-through-data-has-no-preemption-check.md)・[GD46](../_features/GD46-clock-loop-has-no-preemption-check.md)・[GB58](../_features/GB58-net-wasm-close-wakes-read-and-write.md)・[GB95](../_features/GB95-io-try-functions-report-earlier-stdio-error.md)・[GB98](../_features/GB98-io-gets-then-file-stdin-loses-buffered-bytes.md)・[GB96](../_features/GB96-bufio-read-line-resumed-after-error.md)・[GB97](../_features/GB97-bufio-file-reads-above-1gib.md)・[GC87](../_features/GC87-file-close-hangs-after-trapped-read.md)・[GD30](../_features/GD30-inherited-foreign-members-in-top-level-code.md)・[GD32](../_features/GD32-bindgen-objc-system-headers.md)・[GC68](../_features/GC68-bindgen-prune-deletes-other-generated-modules.md)・[GC69](../_features/GC69-winmd-shared-count-drops-length.md)・[GD60](../_features/GD60-python-bindings-names-and-views.md)・[GD61](../_features/GD61-bool-view-gap-bytes.md)・[GC02](../_features/GC02-app-bundle-publication-deletes-or-refuses-existing-output.md)・[GC03](../_features/GC03-plist-date-with-multibyte-character-panics.md)・[GC04](../_features/GC04-macos-thin-lto-debug-info-lost.md)・[GC05](../_features/GC05-macos-lld-thinlto-cache-flag.md)・[GD07](../_features/GD07-link-c-source-stale-binary.md) | 承認済み（2026-12-24、D-75: GB20・GC28・GB98・GD61・GD07）。ほかは不要 |
| 23. 標準ライブラリ（コレクション・直列化・正規表現・数値・`Tensor`・`Linalg`・`Fft`・`Polynomial`）と GPU カーネルの改善（P2・22 件） | [PW23](PW23-wave23-p2-stdlib-collections-serde-numerics-tensor-and-gpu.md) | [GB52](../_features/GB52-std-functions-reject-function-and-reference-elements.md)・[GB53](../_features/GB53-nan-inside-keys-breaks-library-orders.md)・[PR96](PR96-derived-order-and-display-quadratic-in-depth.md)・[GC30](../_features/GC30-parallel-fold-partial-combine-trap-contract.md)・[PR84](PR84-regex-counted-empty-body-compile-time.md)・[GB92](../_features/GB92-packed-record-derived-decode-range-check.md)・[GD96](../_features/GD96-cbor-large-integral-float-changes-value.md)・[GB93](../_features/GB93-tsv-empty-first-field-dropped.md)・[GB94](../_features/GB94-tensor-codec-malformed-input-checks.md)・[GD73](../_features/GD73-fixed-rounding-overflow-unreported.md)・[GB49](../_features/GB49-elementary-functions-exceed-one-ulp.md)・[GB50](../_features/GB50-complex-functions-nan-from-intermediate-overflow.md)・[GC65](../_features/GC65-random-binomial-small-p-and-btpe-acceptance.md)・[GD08](../_features/GD08-f16-mean-and-variance-of-many-elements.md)・[GD45](../_features/GD45-linalg-edge-values.md)・[GD52](../_features/GD52-fft-real-transforms-empty-axes.md)・[GD53](../_features/GD53-polynomial-fit-column-lengths-and-least-norm.md)・[GB56](../_features/GB56-tensor-digitize-decreasing-bins-right-flag.md)・[GB57](../_features/GB57-tensor-quantile-positions-and-interpolation.md)・[PR76](PR76-tensor-parallel-broadcast-row-kernels.md)・[GB99](../_features/GB99-gpu-relaxed-nonfinite-constant-invalid-wgsl.md)・[GC01](../_features/GC01-gpu-accepted-kernels-without-valid-wgsl-or-spirv.md) | 承認済み（2026-12-24、D-75: GB53・GC30・GB92・GB94・GD73・GB49・GD08・GD53・GC01；D-76: GD96；D-77: GD96）。ほかは不要 |
| 24. フロントエンド（字句・構文・計算式・パターン・型と定数式・借用検査・`deriving`）の軽微な不具合と計算量の修正（P3・25 件） | [PW24](PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) | [GE01](../_features/GE01-numeric-literal-exponent-limits-and-0byte.md)・[GE02](../_features/GE02-lone-cr-handling-differs-between-tools.md)・[GD54](../_features/GD54-let-if-else-owner.md)・[PR94](PR94-exponential-parenthesized-type-arguments.md)・[GB66](../_features/GB66-pure-function-type-nested-lambda-rejected.md)・[GD34](../_features/GD34-punned-literal-of-record-named-like-builder.md)・[GD35](../_features/GD35-semicolon-discard-rejected-in-do-body.md)・[GA84](../_features/GA84-tuple-assignment-duplicate-element-targets.md)・[GA85](../_features/GA85-false-w1003-rest-pattern-intersect-nesting-limit.md)・[GC47](../_features/GC47-missing-unreachable-warning-anonymous-union-bigint.md)・[GD79](../_features/GD79-type-level-comparison-operand-sort.md)・[GD98](../_features/GD98-type-argument-product-factors-checked-as-lengths.md)・[GD99](../_features/GD99-local-shadows-constant-in-type-position.md)・[GE03](../_features/GE03-collection-iterator-records-not-opaque.md)・[GC50](../_features/GC50-const-rejects-char-ascii-and-fixed-float-casts.md)・[GD97](../_features/GD97-simd-alignr-offset-folder-evaluates-both-operands.md)・[PB53](PB53-const-eval-quadratic-element-assignment.md)・[GA83](../_features/GA83-destructuring-let-ref-rvalue-and-own-034-wording.md)・[GA86](../_features/GA86-e1014-note-for-captured-let-mut.md)・[GB25](../_features/GB25-parallel-map-over-closures-rejected-by-unrelated-functions.md)・[GB26](../_features/GB26-routine-scope-rejects-shared-value-holding-references.md)・[GD11](../_features/GD11-exclusive-reference-in-tuple-parameter.md)・[GD47](../_features/GD47-callback-results-through-patterns-rejected.md)・[GD78](../_features/GD78-derived-union-instance-moves-borrow-carrying-payload.md)・[PR92](PR92-quadratic-in-statements.md) | 承認済み（2026-12-24、D-75: GD54・GD79・GA83・GB26・GD11；D-76: GE02・GD99・GE03）。ほかは不要 |
| 25. 最適化・コード生成・ランタイム（`tzroutine`・OS・ソケット・WASI）・FFI（COM・WinMD・macOS バンドル）の軽微な不具合修正（P3・28 件） | [PW25](PW25-wave25-p3-backend-runtime-os-net-and-platform-ffi.md) | [GA96](../_features/GA96-exponential-simplify-time-nested-over-application.md)・[PR91](PR91-fusion-analysis-cost-and-cap.md)・[PR80](PR80-assign-back-lends-slot-and-smallvec-complexity.md)・[GB27](../_features/GB27-tail-jump-forwarded-parameter-drop-order.md)・[GA87](../_features/GA87-checked-lcm-i128-fast-backend-e2002.md)・[GC45](../_features/GC45-fast-wasm-select-large-phi.md)・[GC17](../_features/GC17-freestanding-object-refers-to-memset-pattern16-and-bzero.md)・[GE08](../_features/GE08-debug-info-column-above-65535.md)・[GB75](../_features/GB75-lone-surrogate-trap-kind.md)・[GB28](../_features/GB28-main-stack-overflow-without-report.md)・[GB82](../_features/GB82-checksum-runtime-functions-declared-readonly.md)・[GC48](../_features/GC48-timer-stop-discards-values-sent-by-the-program.md)・[GB70](../_features/GB70-netpoller-retry-after-descriptor-exhaustion.md)・[GD15](../_features/GD15-accept-flood-test-counts-refused-connections.md)・[GB72](../_features/GB72-net-wasm-keepalive-and-unix-socket-results.md)・[GC11](../_features/GC11-wasi-env-var-nul-and-pre-1970-mtime.md)・[GC15](../_features/GC15-os-interrupted-reaches-the-caller.md)・[GC16](../_features/GC16-windows-dir-ls-of-a-drive-lists-its-root.md)・[GE04](../_features/GE04-time-unix-and-file-stat-range-checks.md)・[GE05](../_features/GE05-process-run-macos-headerless-file-shell.md)・[GD36](../_features/GD36-com-object-iid-out-pointer-and-uncounted-buffer.md)・[GD37](../_features/GD37-bindgen-std-type-name-shadow.md)・[GC73](../_features/GC73-winmd-unchecked-limits-break-generated-module.md)・[GC74](../_features/GC74-winmd-architecture-variants-take-the-name.md)・[GC75](../_features/GC75-winmd-decodes-unused-attributes.md)・[GC76](../_features/GC76-winmd-name-collisions-renamed-silently.md)・[GC13](../_features/GC13-app-bundle-resource-checks-late-and-link-chain-escape.md)・[GC14](../_features/GC14-plist-deep-data-lines-differ-from-plutil.md) | 承認済み（2026-12-24、D-75: PR80・GC17・GC48・GB72・GC11・GD36・GC76）。ほかは不要 |
| 26. 標準ライブラリ（コレクション・直列化・正規表現・乱数・数値・`Tensor`・`Linalg`・`Fft`・`Gpu`・`Gen`）の軽微な不具合修正（P3・15 件） | [PW26](PW26-wave26-p3-stdlib-collections-serde-regex-numerics-and-tensor.md) | [PR79](PR79-vec-bulk-growth-takes-needed-capacity.md)・[GC49](../_features/GC49-iter-lines-keep-final-carriage-return.md)・[GC08](../_features/GC08-decoders-report-later-error-before-duplicate-key.md)・[GC09](../_features/GC09-streaming-json-decode-misreads-user-error-offset.md)・[GC10](../_features/GC10-json-put-raw-ignores-depth-limit.md)・[PR89](PR89-regex-captures-cost-behind-match.md)・[GB30](../_features/GB30-property-counterexample-lost-while-shrinking.md)・[GC71](../_features/GC71-random-uniform-high-and-extreme-parameters.md)・[GD77](../_features/GD77-fixed-rational-parse-exponent-remainder.md)・[GB67](../_features/GB67-tensor-set-functions-merge-elements-with-nan.md)・[GB68](../_features/GB68-tensor-correlate-same-shorter-left-window.md)・[GB69](../_features/GB69-tensor-stack-cov-arange-edge-arguments.md)・[PR93](PR93-einsum-path-cheapest-tree.md)・[GD55](../_features/GD55-fft-huge-plan-length-and-real-transform-overflow.md)・[GE10](../_features/GE10-fft-parallel-2d-empty-axis-error.md) | 承認済み（2026-12-24、D-75: PR79・PR89・GB30・GC71・GD77・GB67・PR93）。ほかは不要 |
| 27. CLI・キャッシュ・証明表示・整形と自動修正・LSP・MCP・知識グラフ・図出力・REPL の軽微な不具合修正（P3・23 件） | [PW27](PW27-wave27-p3-cli-cache-fmt-fix-lsp-mcp-kg-and-repl.md) | [GB29](../_features/GB29-test-runner-cache-key-misses-link-attribute-names.md)・[GD33](../_features/GD33-build-cache-keeps-stale-link-library.md)・[GD16](../_features/GD16-help-test-options-and-stale-limits-in-documents.md)・[GD09](../_features/GD09-prove-counterexample-values-and-precondition-traps.md)・[GD10](../_features/GD10-prove-inlining-work-limit.md)・[GE06](../_features/GE06-diagnostic-caret-column-shift.md)・[GE07](../_features/GE07-fix-dry-run-repeats-ineffective-fix.md)・[GE09](../_features/GE09-e1042-fix-offered-for-temporary-base.md)・[GC51](../_features/GC51-fmt-prefix-operator-in-parentheses.md)・[PR81](PR81-fmt-quadratic-in-line-length.md)・[GB78](../_features/GB78-lsp-rename-across-path-dependents.md)・[GB79](../_features/GB79-lsp-definition-of-generated-locals.md)・[GB80](../_features/GB80-lsp-rename-edits-tzlib-cache.md)・[GD12](../_features/GD12-rename-union-named-like-module.md)・[GC52](../_features/GC52-mcp-server-writes-package-store.md)・[GC53](../_features/GC53-mcp-text-limits-differ-from-schema.md)・[GC54](../_features/GC54-mcp-follows-link-swapped-after-check.md)・[GC92](../_features/GC92-find-skips-dyn-hkt-and-computed-lengths.md)・[GC93](../_features/GC93-audit-unclassified-gpu-and-main-thread-builtins.md)・[GC94](../_features/GC94-kg-queries-stop-at-std-without-note.md)・[GB77](../_features/GB77-diagram-missing-transitions-effect-colors-packed-layout.md)・[GC95](../_features/GC95-repl-output-lost-on-trap.md)・[GC96](../_features/GC96-repl-display-name-captured.md) | 承認済み（2026-12-24、D-75: GC53・GC54・GC93；D-76: GE07）。ほかは不要 |
| 28. 言語仕様・設計文書・`explain`・組み込みガイド・リファレンス検査の整合（P3・15 件） | [PW28](PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md) | [GB73](../_features/GB73-explain-pages-describe-removed-editions.md)・[GB83](../_features/GB83-guide-denies-early-return-and-let-patterns.md)・[GB74](../_features/GB74-reference-names-missing-from-std.md)・[GA88](../_features/GA88-docs-mismatches-range-flags-generics-example-const-callable.md)・[GC06](../_features/GC06-default-o0-backend-documents.md)・[GC07](../_features/GC07-language-reference-contradictions.md)・[GB76](../_features/GB76-interpolated-ref-and-nullary-call-documents.md)・[GB81](../_features/GB81-vec-append-order-contradicts-argument-rule.md)・[GC72](../_features/GC72-format-parse-fill-characters-in-specification.md)・[GC91](../_features/GC91-trap-kind-table-lists-18-of-20.md)・[GD13](../_features/GD13-jump-drops-waiting-argument-first.md)・[GB71](../_features/GB71-net-reuse-port-macos-documentation.md)・[GC12](../_features/GC12-gpu-reduce-operand-order-undocumented.md)・[GE11](../_features/GE11-docs-tensor-arange-and-regex-errors.md)・[PR90](PR90-regex-find-all-quadratic-docs.md) | 承認済み（2026-12-24、D-75: GC07・GB81・GD13・GC12；D-76: GE11）。ほかは不要 |

- 子チケットは、前の Wave の親に依存させません（`PW12` の D2）。同じファイルを変えるチケットは、各親チケットの「レーン」の表の順にマージします。
- 優先度をまたぐ直接の前提依存（`GC61 → GC56`、`GC79 → GC77`、`GA77 → GB89 → GD14`）は先行側の Wave に同梱し、Wave 番号順（`PW12 → … → PW28`）に対して依存が逆転しないようにしています（`PW12` の D1）。
- 承認が要る決定（D-75 の 72 件、D-76・D-77 の 10 件）は、2026-12-24 にすべて承認済みです（[GUIDE](../_features/GUIDE.md) の D-75〜D-77）。性能を下げずに直すことを最優先とし、実装でも今正しく動くプログラムの命令数・使用メモリ・確保回数・コードの大きさを増やさないことを確かめます。

### 第14フェーズ（Wave 11：Wave 6 の実装とレビューで見つけた問題の修正）の実装方針（2026-12-19）

Wave 6（[PW06](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md)）の計測と独立レビューで見つけた、`main` に前からある不具合 4 件（`_features/` の GA56〜GA59）を、Wave 6 を統合したコンパイラで再現してから起票し、Wave 11 の親チケット [PW11](_completed/PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md) に束ねました。性能の向上は主張しません。2026-12-21 に全 4 件を完了しました。

| Wave | 親 | 子チケット | 承認 |
| --- | --- | --- | --- |
| 11. Wave 6 の実装とレビューで見つけた問題の修正（自動 ThinLTO の一時ディレクトリの残留、コンパイル時評価の `while` の条件の中のジャンプ、`when` ガードの中のラムダ式の複製の一覧の漏れ、32 バイトを超える `Copy` の値を渡す相互再帰の保証された末尾呼び出し） | [PW11](_completed/PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md) | [GA56](../_features/_completed/GA56-macos-thinlto-link-leaves-temporary-directory.md)・[GA57](../_features/_completed/GA57-const-evaluation-jump-in-while-condition-targets-the-while.md)・[GA58](../_features/_completed/GA58-when-guard-lambda-capture-copy-missing-from-copy-inventory.md)・[GA59](../_features/_completed/GA59-mutual-tail-call-loses-guarantee-for-copy-aggregate-over-32-bytes.md) | 不要

- 子チケットは、完了済みの `PW06` に依存させました（`PW11` の D2）。
- レーンは、コンパイル時評価の `GA57`、ビルドの後始末の `GA56`、複製の一覧の `GA58`、保証された末尾呼び出しの `GA59` の 4 本です。変えるファイルが重なりません（`PW11` の D3）。

### 第13フェーズ（Wave 10：Wave 8 の実装とレビューで見つけた問題の修正）の実装方針（2026-12-18）

Wave 8（[PW08](_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md)）の実装と独立レビュー、統合の作業、PR #342 のレビューと CI、マージの後の `main` の CI で見つけた問題 12 件（`_features/` の GA44〜GA55）を、Wave 8 を統合したコンパイラで再現してから起票し、Wave 10 の親チケット [PW10](_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) に束ねました。性能の向上は主張しません。2026-12-21 に全 12 件を完了しました。

| Wave | 親 | 子チケット | 承認 |
| --- | --- | --- | --- |
| 10. Wave 8 の実装とレビューで見つけた問題の修正（借用検査、型推論、診断、CI の網羅と安定性、実行時のメモリ、Windows の出力） | [PW10](_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) | [GA44](../_features/_completed/GA44-pipeline-over-a-temporary-list-fails-with-e1013-in-some-modules.md)・[GA45](../_features/_completed/GA45-allocator-suite-runs-in-no-workflow.md)・[GA46](../_features/_completed/GA46-nested-partial-application-as-read-callback-fails-with-e1003.md)・[GA47](../_features/_completed/GA47-open-element-type-callback-copies-heap-owning-copy-elements.md)・[GA48](../_features/_completed/GA48-reference-parameter-iterator-next-twice-fails-with-e1014.md)・[GA49](../_features/_completed/GA49-piped-method-call-keeps-all-argument-borrows.md)・[GA50](../_features/_completed/GA50-piped-explicit-borrow-of-iterator-fails-with-e1005.md)・[GA51](../_features/_completed/GA51-ref-mut-temporary-in-function-value-reports-at-the-call.md)・[GA52](../_features/_completed/GA52-generic-receiver-method-call-keeps-all-argument-borrows.md)・[GA53](../_features/_completed/GA53-trap-return-mach-o-realloc-retains-freed-large-blocks.md)・[GA54](../_features/_completed/GA54-windows-run-prints-linker-import-library-line.md)・[GA55](../_features/_completed/GA55-test-runner-spawn-fails-with-text-file-busy.md) | 不要。`GA48`・`GA49`・`GA52`（および `GA44`）の独立健全性レビュー実施済み |

- 子チケットは、完了済みの `PW08` に依存させました（`PW10` の D2）。
- レーンは、型推論の `GA46` → `GA47` → `GA50` → `GA51`、借用検査の `GA48` → `GA49` → `GA52`、CI の `GA45` → `GA55`、原因の調査の `GA44`・`GA54`、実行時の `GA53` の 5 本です（`PW10` の D3）。

### 第12フェーズ（Wave 9：Wave 5 の実装とレビューで見つけた問題の修正）の実装方針（2026-12-17）

Wave 5（[PW05](_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md)）の E28〜E31 の実装とレビューで、直さずに残した問題と、Wave 5 より前からある問題を 13 件起票し（`_features/` の GA36〜GA43・E33〜E36 と、ビルド速度の [PB52](_completed/PB52-reduced-analysis-root-name-rule-under-package-scope.md)）、利用者の指示で、Wave 9 の親チケット [PW09](_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md) に束ねました。2026-12-18 に、E32（`@cfg`）の統合で残した項目の E37 と、トレインの統合のレビューで見つけた `api-diff`・`doc` のターゲットの E38 を足しました。性能の向上は、PB52 の縮小解析のほかは主張しません。2026-12-21 に全 15 件（E34 の自律承認を含む）を完了しました。

| Wave | 親 | 子チケット | 承認 |
| --- | --- | --- | --- |
| 9. Wave 5 の実装とレビューで見つけた問題の修正（`watch`・`check`・`audit`・`fetch`・`fmt` の入力と走査、`.tzlib` の取得の上限、系列の共存の表示と分離、パッケージの範囲の規則の結果、`@cfg` の診断の残り、`api-diff`・`doc` のターゲット） | [PW09](_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md) | [GA36](../_features/_completed/GA36-watch-runs-twice-for-a-manifest-project-given-by-a-relative-path.md)・[GA37](../_features/_completed/GA37-check-audit-and-fix-refuse-a-library-directory-without-main.md)・[GA38](../_features/_completed/GA38-fmt-and-package-hash-walks-ignore-nested-package-roots.md)・[GA39](../_features/_completed/GA39-watch-ignores-tzlib-inputs-and-reads-every-manifest-at-each-scan.md)・[GA40](../_features/_completed/GA40-standalone-tzlib-cannot-get-a-lockfile-and-input-messages.md)・[GA41](../_features/_completed/GA41-tzlib-download-limit-depends-on-curl-and-fetch-has-no-time-limit.md)・[GA42](../_features/_completed/GA42-tool-outputs-show-instance-segments-of-coexisting-series.md)・[GA43](../_features/_completed/GA43-build-and-test-for-another-target-rewrite-the-knowledge-graph.md)・[E33](../_features/_completed/E33-isolate-packages-whose-source-namespaces-collide.md)・[E34](../_features/_completed/E34-registry-index-entry-with-several-series-of-one-package.md)・[E35](../_features/_completed/E35-dependency-orphan-rule-when-packaging.md)・[E36](../_features/_completed/E36-diagnostics-and-editor-for-names-out-of-package-scope.md)・[E37](../_features/_completed/E37-cfg-residuals-duplicate-notes-hints-and-declaration-order.md)・[E38](../_features/_completed/E38-api-diff-and-doc-read-only-the-host-target.md)・[PB52](_completed/PB52-reduced-analysis-root-name-rule-under-package-scope.md) | E34 D1 自律承認済み（完了）。PB52 と E33 の独立レビュー実施済み |

- 子チケットは、完了済みの `PW05` に依存させました。Wave の順序の規則どおり `PW08` に依存させると、Wave 6〜8 の完了まで着手できませんが、子チケットはそれらの変更を前提にしません（`PW09` の D2）。
- Wave 6〜8 のトレインとファイルが重なるので（`src/main.rs`・`src/lib.rs`・`src/driver.rs`・`src/check.rs`・`src/check/checker_expr.rs`・`src/polymorph.rs`・`src/kg_capture.rs`・章の原稿）、同じトレインに入れません。起票時は Wave 5 のトレインが進行中で、Wave 9 はそのマージの後の `main` から始めます。
- トレインは 2 本で、どちらも 1 本のレーンです。1 本目は不具合の `GA41` → `GA37` → `E38` → `GA36` → `GA39` → `GA40` → `GA38` → `GA43` → `GA42`、2 本目は範囲の規則と系列の共存の追補と `@cfg` の残りの `PB52` → `E35` → `E36` → `E37` → `E33` → `E34` です。各トレインの子チケットは影響ファイルでつながる 1 つの連結成分なので、並列のレーンに分けません（`PW09` の D3）。どちらも `ci:full` で CI を回します。
- `node scripts/repo-kb.mjs train` は Wave 6〜8 のチケットも同じ計画に選ぶので、トレインの構成は `PW09` の D3 に従います。

### 第11フェーズ（Wave 8：関数型の書き方の調査で見つけた不具合の修正）の実装方針（2026-12-17）

Wave 7（[PW07](_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md)）の起票の調査で見つけた既存の不具合 9 件（`_features/` の GA27〜GA35）を、利用者の指示で、Wave 8 の親チケット [PW08](_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md) に束ねました。性能の向上は、GA28 のメモリの使用量のほかは主張しません。2026-12-18 に完了しました（`PW08` の「完了の記録」）。

| Wave | 親 | 子チケット | 承認 |
| --- | --- | --- | --- |
| 8. 関数型の書き方の調査で見つけた不具合の修正（反復子のアダプタの借用検査、macOS の再確保のメモリ、コールバック・部分適用・パイプラインの型推論、`let rec` の解放の順序） | [PW08](_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md) | [GA27](../_features/_completed/GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md)・[GA28](../_features/_completed/GA28-macos-realloc-doubling-retains-freed-large-blocks.md)・[GA29](../_features/_completed/GA29-let-bound-lambda-as-callback-fails-with-e1003.md)・[GA30](../_features/_completed/GA30-capturing-let-rec-first-round-drops-last.md)・[GA31](../_features/_completed/GA31-inline-partial-application-as-read-callback-fails-with-e1003.md)・[GA32](../_features/_completed/GA32-two-parameter-lambda-calling-debug-print-fails-with-e1015.md)・[GA33](../_features/_completed/GA33-iter-zip-as-direct-argument-fails-with-e1005.md)・[GA34](../_features/_completed/GA34-pipeline-lambda-parameter-not-inferred-from-left-operand.md)・[GA35](../_features/_completed/GA35-class-method-call-result-holds-all-argument-borrows-before-specialization.md) | GA29 の D2 だけ要承認（GA29 の手順 4。承認がなければ外す）。GA27 の Phase 2 と GA35 は、PR の前に健全性の独立したレビューを受ける |

- 子チケットは、完了済みの `PW04` に依存させました。Wave の順序の規則どおり `PW07` に依存させると、`PR71` → `GA27` → `PW07` の循環になるためです（`PW08` の D2）。Wave 5〜7 の完了を待たずに着手できます。
- Wave 5・6 のトレインとファイルが重なるので（`src/driver.rs`・`src/llvm.rs`・`src/polymorph.rs`・実行時のヒープの `.ll`・`src/llvm/emitter_expr.rs`）、同じトレインに入れません。起票時は Wave 5 のトレインが進行中で、Wave 8 はそのマージの後の `main` から始めます。着手の位置は、Wave 6 のトレイン 1 の前を勧めます（`PW08` の D5）。GA28 が `PX07` の RSS の計測に入り、`PR61` と同じ実行時のファイルを変え、GA27 が `PR71` の前提だからです。
- トレインは 1 本にしました（`PW08` の D4）。6 本のレーン（型推論の `GA29` → `GA31` → `GA34`、`GA33`、`GA32`、実行時の `GA28`、コード生成の `GA30`、借用検査の `GA27` → `GA35`）を並列に進め、`ci:full` で CI を回しました（`PW08` の D3）。
- `node scripts/repo-kb.mjs train` は Wave 5・6 のチケットも同じ計画に選ぶので、トレインの構成は `PW08` の D3・D4 に従います。

### 第10フェーズ（Wave 7：名前と構文の形による特別扱いの一般化）の実装方針（2026-12-17）

Wave 6（[PW06](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md)）は、所有値の解放と受け渡し、関数値と `IO` の実行を扱います。それとは別に、同じ処理を手続型と関数型の書き方で書いた対を約 90 通り測り、コード生成が std の関数名・モジュール名と構文の形で分岐する箇所をソースで確かめました。単純な集計では、`Array.fold`・再帰・自作の高階関数・クロージャの受け渡しは、手続型と同じ命令数でした。差が残るのは、コンパイラが認識できた書き方だけを速くしていて、同じ意味の別の書き方が遅い経路になる箇所です。この分岐を汎用の仕組みへ置き換える 8 件を、Wave 7 の親チケット [PW07](_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md) に束ねました。

| Wave | 親 | 子チケット | 承認 |
| --- | --- | --- | --- |
| 7. 名前と構文の形による特別扱いの一般化（計測、`match` のタグの事実、所有リストの分解、自己末尾再帰、型付き AST の簡約、融合の法則、事実の受け渡し、特殊化の予算） | [PW07](_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md) | [PX08](_completed/PX08-paired-style-benchmarks-and-special-case-ledger-test.md)・[PR67](_completed/PR67-exhaustive-match-unreachable-default-and-tag-range.md)・[PR68](_completed/PR68-owned-list-cons-pattern-tail-consumes-at-last-use.md)・[PR69](_completed/PR69-self-tail-loop-normalization-before-analyses.md)・[PR70](_completed/PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md)・[PR71](_completed/PR71-single-law-stream-fusion-and-state-machine-seq.md)・[PR72](_completed/PR72-facts-across-lambda-and-internal-function-boundaries.md)・[PR73](_completed/PR73-per-function-specialization-budget-and-refusal-report.md) | 承認の要らない Phase だけで進められる。要承認の決定は 5 つ（`PR67` の Phase 2、`PR68` の Phase 2、`PR69` の Phase 4・5、`PR71` の Phase 4）で、「実装担当者へ」の表にある |

- 起票時の実測（2026-12-17、Apple M1 Max、`tsuzuri 2026.12.14+stable.1`、既定の `-O3`、1 要素あたりの実行命令数の比）: 終端が `fold` でないパイプライン 1.5〜1.7 倍、`let` に束縛したコールバック 1.91 倍、`f >> g` 2.34 倍、`Maybe.bind` の連鎖 2.05 倍、`Array.scan` 2.85 倍、`List` のパイプライン 2.07 倍、自作の State ビルダーの計算式 14.4 倍、`Seq` の連鎖 27 倍。所有リストを `v :: rest` で分解する再帰は、要素数の 2 乗の命令数になります。`-O0` では `Iter` の連鎖が 13.4 倍で、同等が LLVM の `-O3` に依存しています。
- 原因と子チケットの対応は次のとおりです。網羅済みの `match` のタグの事実が LLVM に伝わらない: `PR67`。所有リストの tail の束縛が複写になる: `PR68`。自己末尾再帰が `for`・`while` と別の扱いになる: `PR69`。型付き AST に汎用の簡約がなく、std の名前ごとの書き換えで補っている: `PR70`。融合が std の `Array` の関数名の組み合わせの照合である: `PR71`。範囲の事実がラムダ式と関数の境界で止まる: `PR72`。特殊化の予算がプログラム全体で 1 つである: `PR73`。`PX08` は、これらを測るランナーと、コード生成の std 名の判定を一覧に固定するテストです。
- 子チケットは、Wave の順序の規則どおり、前の Wave の親 `PW06` に依存させました。Wave 6 と同じファイル（`src/llvm/emitter_expr.rs`・`src/llvm_control.rs`・`src/llvm.rs`）を変えるためです。
- トレインは 3 本に分けます。`PX08` → `PR67` → `PR68` → `PR69` → `PR73`、`PR70`、`PR72` → `PR71` の順です（`PW07` の D3・D4）。`PR70` と `PR71` は規模が XL で、Phase ごとに着地します。
- `PR71` は、機能チケット [GA27](../_features/_completed/GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md)（借用を持つ反復子にアダプタを重ねると std の行でエラーになる不具合）の Phase 1・2 の後に着手します。調査の中で見つけた不具合 9 件は、[_features/README.md](../_features/README.md) の GA27〜GA35 に起票し、Wave 8（[PW08](_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md)）に束ねました。
- 新しい中間表現は足しません。`PR70` は、既存の型付き AST を PM29 と同じ層で書き換えます（性能改善計画の B-05 の見送りを変えない。`PW07` の D6）。
- `{ s with … }` の連鎖（2.5 倍）、二分探索の再帰（1.10 倍）、相互末尾再帰の状態機械（1.12 倍）は、原因を確かめていないので起票していません。`PX08` が対を記録し、Wave の締めくくりで測り直します（`PW07` の D7）。

### 第9フェーズ（Wave 6：所有値のコード生成の方式の変更）の実装方針（2026-12-17）

Wave 4（[PW04](_completed/PW04-wave4-idiomatic-functional-performance-parity.md)）の後も、`benchmarks/algorithm` の純粋関数型の実装 `Tsuzuri (FP)` は、命令型 `Tsuzuri` に対して 3 種目の幾何平均で `deflate` 1.34 倍、`regex` 2.21 倍、`dijkstra` 1.64 倍遅いままです。原因を、実行命令数、`free(NULL)` の回数、出力 IR、逆アセンブリ、プロファイル、最小プログラムで調べ、コンパイラの下降方式にある 3 つの原因を、Wave 6 の親チケット [PW06](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) に束ねました。FP 版のソースと標準ライブラリは変えません。

| Wave | 親 | 子チケット | 承認 |
| --- | --- | --- | --- |
| 6. 所有値のコード生成の方式の変更（静的な解放、その場更新の受け渡し、関数値と `IO` の実行） | [PW06](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) | [PX07](_completed/PX07-owned-handoff-and-drop-measurement.md)・[PR61](_completed/PR61-inline-null-check-in-free-wrapper.md)・[PR62](_completed/PR62-static-drop-plan-for-moved-values.md)・[PR63](_completed/PR63-owned-aggregate-slot-forwarding-within-functions.md)・[PR64](_completed/PR64-in-place-owned-parameter-result-abi.md)・[PR65](_completed/PR65-consuming-call-at-last-use-of-closure-values.md)・[PR66](_completed/PR66-io-direct-run-workers-and-tail-loops.md) | 不要（7 件とも、言語の意味と外部の ABI を変えない内部最適化と計測の追加。`PR62` は環境変数 `TSUZURI_DROP_PLAN` を足す） |

- 原因と子チケットの対応は次のとおりです。(A) ムーブ済みの値への解放呼び出しが実行される: `PR61`・`PR62`。(B) 所有レコードを受け渡すたびに全体が複写される: `PR63`・`PR64`。(C) 関数値の呼び出しが環境を複製し、`IO` の再帰が入れ子で実行される: `PR65`・`PR66`。`PX07` は、これらを測るランナーです。
- 起票時の実測（2026-12-17、Apple M1 Max、コンパイラ SHA-256 `abe82e4a…`、Apple clang 21.0.0）: 既定のビルド（自動 ThinLTO）の `regex` の FP 版は、1 サンプルあたり 1,867,766 回の `free(NULL)` を実行し、実行命令数は命令型の 3.05 倍です。`@tz.free` の入口に null 判定を入れる IR の差し替えで、命令数は 34.4% 減ります。所有値を受け渡す書き方の呼び出しは 1 回あたり 305 命令で、同じ状態を `ref mut` で渡す書き方は 37 命令です。
- 子チケットは、完了済みの `PW04` に依存させました。起票時は Wave の順序の規則どおり `PW05` に依存させていましたが、2026-12-17 の利用者の指示で外しました。Wave 6 は、Wave 5 の完了を待たずに着手できます。`PW05` の `E30`・`E32` と `src/llvm.rs`・`src/check.rs` が重なるので、2 つの Wave のチケットを同じトレインに入れません。`node scripts/repo-kb.mjs train` は 2 つの Wave のチケットを同じ計画に選ぶので、トレインの構成は `PW06` の D7・D8 に従います（`PW06` の D2）。
- 7 件は影響ファイルが重なるので、並列レーンに分けません。`PX07` → `PR61` → `PR62` → `PR63` → `PR66` → `PR65` → `PR64` の順の 1 本のトレイン（G70）で実装しました（`PW06` の D7・D8）。
- 完了時の実測（2026-12-20。Apple M1 Max、before は `origin/main` `f74e03dd0` の release ビルド）: 既定のビルドの 1 サンプルあたりの実行命令数は、FP 版の `regex` が 95.84 M から 42.52 M（−55.6%。命令型との比は 3.04 倍から 1.35 倍）、`deflate` が 164.32 M から 149.87 M（−8.8%）、`dijkstra` が 128.43 M から 126.06 M（−1.8%）に減りました。FP 版の `free(NULL)` は、1 サンプルあたり最大 1,868,137 回から 0 回、RSS の増分は 1.07〜1.41 MiB から 0 MiB 前後になりました。命令型の命令数は ±0.2% 以内です。`handoff` の FP は、1 呼び出しあたり 305.2 命令から 93.0 命令になりました（命令型は 38.0）。`PR64` の受け入れ条件 2 件は満たしていません（`PW06` の D11）。
- `dijkstra` の FP 版の差は、標準コレクション（`HashMap`・`PriorityQueue`）と命令型の手書きのデータ構造の差が主因で、この Wave の変更では縮まらない見込みです。共用体のレイアウト、標準コレクションの実装、`deflate` の FP 版の確保は、調べたうえで対象外にしました（`PW06` の「現状と計測」）。

### 第8フェーズ（Wave 5：パッケージの配布とマルチプラットフォーム対応）の実装方針（2026-12-17）

Wave 4（[PW04](_completed/PW04-wave4-idiomatic-functional-performance-parity.md)）の対象外で未完了のまま残るチケットを棚卸ししました。`_features/` に 6 件あり、`_perfs/` には Wave 4 のほかに未完了のチケットはありません。この 6 件すべてを、Wave 5 の親チケット [PW05](_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md) に束ねました。性能施策は含みません。Wave の親の ID（`PW`）はこのディレクトリにあり、`_features/` の子チケットを束ねた前例（PW00・PW01）もあるので、親チケットはここに置きます。

| Wave | 親 | 子チケット | 承認 |
| --- | --- | --- | --- |
| 5. パッケージの配布とマルチプラットフォーム対応、macOS の CI で起きた異常終了の調査（**完了**） | [PW05](_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md) | [E28](../_features/_completed/E28-tzlib-portable-package-archive.md)・[E29](../_features/_completed/E29-tzlib-distribution-registry-and-mvs.md)・[E30](../_features/_completed/E30-package-series-isolation-and-scoped-deps.md)・[E31](../_features/_completed/E31-manifest-target-sources-and-check-target.md)・[E32](../_features/_completed/E32-cfg-conditional-compilation-attribute.md)・[G64](../_features/G64-macos-test-process-heap-corruption-abort.md)（条件付き。締めくくりで外した） | 不要（`E28`〜`E30` は GUIDE D-73、`E31`・`E32` は GUIDE D-74 で確定済み。`G64` は調査） |

- `E28`〜`E32` は `PW04` に強く依存させました。`E30` と `E32` が、Wave 4 の子チケットと同じファイル（`src/llvm.rs`・`src/check.rs`・`docs/architecture/03-frontend-and-types.md`）を変えるためです。依存にしないと、`node scripts/repo-kb.mjs train` が Wave 4 の計画に `E28` と `E31` を入れます。
- 5 件は影響ファイルが重なるので、並列レーンに分けません。1 本のバッチトレイン PR（G70）の中で、`E28` → `E29` → `E30` → `E31` → `E32` の順にコミットし、`PW05` の締めくくりのコミットを最後に置きます。
- `G64` は、次の発生か、`targets (darwin-arm64, tests-1)` の 150 回の完了を待つ調査です。`PW05` の弱い依存にし、Wave の着手時と締めくくり時に数え直して、閉じるか、原因を直すか、Wave から外すかを選びます。2026-12-17 の再集計では、完了は 98 回でした。ただし、2026-12-11 に、コンパイラの子プロセスが標準エラーに何も書かずに失敗した候補が 1 回あります。150 回は、終了ステータスと `tsuzuri` 本体の crash report を残す変更が入った run から数え直します。
- 性能の向上は主張しません。この Wave の機能を使わない既存プロジェクトの生成 LLVM IR が Wave の前後でバイト一致することと、`benchmarks/run-build.mjs` のビルド時間が遅くならないことだけを確かめます。

2026-12-18 に完了しました。`E28`〜`E32` を 1 本のトレインに 1 件 1 コミットで入れ、`.tzlib` の出力・取得・公開、互換の範囲の要求を 1 つの版にまとめる最小版選択、互換の範囲が違う版の共存と直接依存だけを名指しできる名前解決、`[sources]` と `check`・`audit` の `--target`、`@cfg(...)` が使えるようになりました。`G64` は、締めくくりの再集計で完了が 1 回（`main` の run #863 から）だったので、経路 C で Wave から外しました。`G64` は blocked のまま、次の発生か 150 回の完了を待ちます。この Wave の機能を使わない既存の入力 250 件の LLVM IR・終了状態・標準出力・標準エラーは、Wave の前後で一致し、ビルド時間は計測の揺らぎを超えて遅くなっていません。記録は [PW05 の「完了の記録」](_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md#完了の記録2026-12-18)にあります。

### 第7フェーズ（Wave 4：関数型プログラミング記述の汎用最適化・標準ライブラリ改善）の実装方針（2026-12-16）

`benchmarks/algorithm` に追加した純粋関数型変種 `tsuzuri_fp`（`Tsuzuri (FP)`）と命令型 `tsuzuri` の 9 サンプル計測・LLVM IR・ARM64 逆アセンブリ・OS `malloc` トレース・`TSUZURI_TIME_PASSES=1` 分析から特定した構造的ボトルネックを、特定モジュールへの特化ではなく汎用コンパイラ改善 5 件（`PR55`・`PR56`・`PR57`・`PM28`・`PM29`）と標準ライブラリ／API 改善 3 件（`PR58`・`PR59`・`PR60`）へ分解し、Wave 3（[PW03](_completed/PW03-wave3-conditional-measures-after-remeasurement.md)）の次段となる一括実装用 Wave 親チケット [PW04](_completed/PW04-wave4-idiomatic-functional-performance-parity.md) として編成・完了しました。

| Wave | 親 | 子チケット | 承認 |
| --- | --- | --- | --- |
| 4. 関数型プログラミング記述の汎用最適化・標準ライブラリ改善（**完了**） | [PW04](_completed/PW04-wave4-idiomatic-functional-performance-parity.md) | [PR55](_completed/PR55-generic-pipeline-callback-specialization-and-uncurried-apply.md)・[PR56](_completed/PR56-match-ref-readonly-copy-payload-views.md)・[PR57](_completed/PR57-large-owned-value-internal-abi-and-sret-reuse.md)・[PM28](_completed/PM28-recursive-union-niche-and-padding-tag-packing.md)・[PM29](_completed/PM29-non-escaping-ce-thunk-and-small-buffer-stack-promotion.md)・[PR58](_completed/PR58-priority-queue-owned-pop-hole-sift-and-tournament.md)・[PR59](_completed/PR59-linear-owned-scratch-reuse-api-and-epoch-state-pattern.md)・[PR60](_completed/PR60-functional-bulk-bytes-and-scanner-stdlib-combinators.md) | 不要（全 8 件が意味・外部 ABI 不変の内部最適化または D-59/D-70 準拠の標準ライブラリ純追加） |

- `PW04` の子チケットはすべて完了済みの `PW03`（Wave 3）以前のみに強く依存しており、1 本のバッチトレイン PR（G70、8 子コミット＋`PW04` 締めくくり 1 コミット）で完了しました。
- 完了時に同一計測機・9 サンプルで `target/perf/PW04-after`（`dirty: false`）を取得して公開ベンチマークレポート（`benchmarks/results.*`・`benchmarks/algorithm/README.md`・`docs/benchmarks.md`）へ反映済みです。

### 第6フェーズ（Wave 0〜3）の実装方針（2026-12-14）

2026-12-14 の性能改善計画（改訂 2。ビルド時間・成果物サイズ・実行速度・メモリの 4 軸）の施策を、HEAD `81f331fe` のコードと実測で独立に検証してから起票しました。
各チケットは計画書がなくても読めるように、根拠のコード行・計測値・変えてはいけない意味を自身に書いています。
実装は Wave 単位で進めます。1 つの Wave を 1 つのバッチトレインの PR（子チケットごとに 1 コミット。[AGENTS.md](../AGENTS.md) の G70。例外は PW01 の D4 と PW03 の D2）にし、
親チケットがその Wave の着手条件、レーンと統合の順序、完了の判定を持ちます。

| Wave | 親 | 子チケット | 承認 |
| --- | --- | --- | --- |
| 0. 計測の是正と再基準化、後の Wave の前提になる既存の不具合 | [PW00](_completed/PW00-wave0-measurement-correction-and-rebaseline.md) | [PX05](_completed/PX05-benchmark-cache-conditions-and-build-rebaseline.md)・[PX06](_completed/PX06-measurement-records-config-notes-and-ledger-summary.md)・[PR47](_completed/PR47-r64-alternating-harmonic-same-machine-ab-and-bisect.md)・[GA14](../_features/_completed/GA14-benchmark-docs-label-no-cache-builds-as-first-builds.md)・[GA20](../_features/_completed/GA20-tensorio-docs-use-pre-ks05-open-mmap-names.md)・[GA21](../_features/_completed/GA21-language-docs-call-lto-full-the-default-despite-auto-thinlto.md)・[GA22](../_features/_completed/GA22-reference-not-synced-with-ks03-ks06-renames.md)・[GA23](../_features/_completed/GA23-macos-file-io-over-int-max-fails-with-einval.md)・[GA24](../_features/_completed/GA24-ci-skips-cpu-kernel-dispatch-stack-overflow-and-bindings-suites.md) | 不要 |
| 1. 承認の要らない優先施策と、同じコードに重なる既存の不具合 | [PW01](_completed/PW01-wave1-approval-free-p0-measures.md) | [PB46](_completed/PB46-fixed-array-init-direct-lowering-for-all-lengths.md)・[PM22](_completed/PM22-eliminate-remaining-data-section-in-single-thread-executables.md)・[PR49](_completed/PR49-gpu-matmul-on-missing-from-std-summary-keep-list.md)・[PM23](_completed/PM23-single-buffer-whole-file-read.md)・[PB51](_completed/PB51-whole-build-cache-evict-scans-metadata-on-every-store.md)・[GA15](../_features/_completed/GA15-macos-bundled-zig-link-leaves-relocated-constants-writable.md)・[GA16](../_features/_completed/GA16-macos-bundled-toolchain-executables-keep-extra-data-page.md)・[GA17](../_features/_completed/GA17-macos-xcrun-shim-tool-memo-ignores-selected-clang.md)・[GA18](../_features/_completed/GA18-cache-lock-left-by-interrupted-store-blocks-key-for-thirty-days.md)・[GA19](../_features/_completed/GA19-runtime-ir-generator-clang-version-not-pinned.md) | 不要（既定の出力や文書化された挙動が変わる PB46・PM22・PR49・PM23・PB51 は判断を決定事項に記録。PW01 の承認の欄） |
| 2. ランタイムのコンパイル・定数出力・書式・`r64` | [PW02](_completed/PW02-wave2-runtime-and-formatter-measures.md) | [PB47](_completed/PB47-overlap-runtime-object-compiles-with-codegen-units.md)・[PM24](_completed/PM24-literal-and-integer-io-puts-direct-utf8-write.md)・[PM25](_completed/PM25-static-format-spec-entry-points-and-exact-fixed-formatter.md)・[PR50](_completed/PR50-rational-exact-overflow-fast-path.md) | PM25・PR50 は承認済（2026-12-15 完了） |
| 3. Wave 2 の後の再計測で選ぶ条件付きの施策 | [PW03](_completed/PW03-wave3-conditional-measures-after-remeasurement.md) | [PB48](_completed/PB48-numeric-runtime-family-partition-for-embedded-builds.md)・[PB49](_completed/PB49-dominant-codegen-unit-deterministic-split.md)・[PB50](_completed/PB50-finer-thinlto-partitions-for-edit-rebuilds.md)・[PM26](_completed/PM26-wasm-write-only-module-allocator-exports.md)・[PM27](_completed/PM27-os-decode-ascii-buffer-adoption.md)・[PR51](_completed/PR51-gpu-matmul-register-blocked-tiles.md)・[PR52](_completed/PR52-three-stage-array-pipeline-fusion.md)・[PR53](_completed/PR53-closed-world-dyn-devirtualization.md)・[PR54](_completed/PR54-map-set-single-level-chunk-lookup.md) | 全 9 件承認済（2026-12-16 完了。PB50 は S1/S2/S3 により Phase 1 のみで `done`） |

承認不要とした子チケットのうち、既定の生成コード・出力や文書化された挙動を変えるもの（Wave 1 の上記と、Wave 2 の PM24、Wave 3 の PR51・PR52・PR53 など）は、PR13・PR17・PR43 などの前例に倣い、観測できる意味・トラップ・ABI・文書化された契約を変えない判断（PR49・PM23・PB51 は、実装を文書化された契約に揃える判断。PR51 は、文書が値を約束していない上限の超過によるトラップが減る判断）を各チケットの決定事項に記録しています。
運用ルールの「要承認」に当たると利用者が判断する場合は、そのチケットの承認の欄を要承認に改めます。

順序の規則:

- 親チケットはその Wave の子チケットをすべて依存に持ち、次の Wave の子チケットは前の Wave の親チケットに依存します。このため `node scripts/repo-kb.mjs train` は、前の Wave の親が `done` になるまで次の Wave の子を選びません。Wave の中の順序は、子チケットの弱い依存（括弧で書いた依存。着手は止めない）で表します。
- 効果は Wave 0 で作り直す基準で測ります。各 Wave の before は、直前の親チケットが締めくくりで測る after（`target/perf/PW00-after` など）です。その after を測ったコンパイラ（`target/perf/PW00-compiler/tsuzuri` など）に含まれない、Wave の外のコンパイラの変更（GA25 の修正など。前の Wave のトレインの起点より後に `main` へ入ったもの）が次のトレインの起点の `main` にあれば完了の記録に書き、測る指標に効く場合だけ、測り直して `target/perf/PWnn-before` にします（PW01 の着手条件、PW02・PW03 の D4）。
- 承認の要る子チケットは、承認がなければその Wave から外し、状態を `blocked`（理由と再判断の時機）にします（承認の要らない Phase 1 だけを進める場合を除く。PW03 の D6）。`todo` のまま残すと、次の `repo-kb train` が選びます。進めるときは、その時点の Wave の親の依存と子チケットの表へ移します。
  承認は実装の許可で、測定で効果を確認できない既定の切り替えの許可ではありません。
- 別の調査で起票された [GA14](../_features/_completed/GA14-benchmark-docs-label-no-cache-builds-as-first-builds.md)〜[GA19](../_features/_completed/GA19-runtime-ir-generator-clang-version-not-pinned.md)（#322 で main に入った）も Wave に入れました。GA14 は PX05・PX06 と同じ公開文書を直すので Wave 0 に入れました。GA15〜GA18 は Wave 1 の子チケットと同じコード（Mach-O のリンク、キャッシュ）を変え、GA19（ランタイムの IR の生成スクリプトの clang の版の固定）は Wave 2 の PM25・PR50 が `numeric.ll` を作り直す前に要るので、GA15〜GA19 を Wave 1 に入れ、PW00 に依存させました（PW01 の D3）。どのチケットも Wave の外に残すと、どのトレインでも選ばれるためです（`repo-kb train --exclude` は、外したチケットのファイルをすべてロックし、Wave の子チケットまで外すので使いません）。
- Wave の外のチケットは [GA25](../_features/_completed/GA25-parallel-top-level-value-crashes-with-sigbus-on-apple-clang.md)（最優先の不具合。単独の PR で先に直す）と [GA26](../_features/_completed/GA26-repo-kb-files-cell-ignores-html-and-part-paths.md)（`repo-kb` の解析の漏れ）です。まだ `todo` なら、Wave 0 のトレインに含めてかまいません（GA25 はトレインの最初のコミットにする。PW00 の D4）。

計画の施策と計画外の発見事項の対応（F-1〜F-11 は計画書の改訂 2 の発見事項、F-12〜F-22 は起票時の検証で見つけて改訂 2.1 で足したもの）:

| チケット | 計画の施策 | 計画外の発見事項 |
| --- | --- | --- |
| PX05 | X-01（アルゴリズムベンチのキャッシュ欠陥）、X-02（`run-build.mjs` のキャッシュ条件。`build-std-warm` を新設し、`build-runtime-warm` では代えない） | – |
| PX06 | X-03（計測の記録）、X-04（ベンチの構成と VSIX の構成の差） | F-5（最新実測サマリーが古い）、F-7（`regex_dfa` の C の値の変動）、F-8（基準のスナップショットが main の祖先でない）、F-18（`docs/benchmarks.md` と `benchmarks/run-apps.mjs` の古い公開値と説明） |
| PR47 | R-06 の第 1 段（同じ計測機での A/B。退行が確かめられたときだけ bisect して直す） | F-1（`r64` の交互調和累積の 20.204 ms（D16、Windows x86-64）と 31.65 ms（HEAD、Apple M1 Max）の差。計測機が違い、退行は確かめられていない） |
| GA20 | – | F-4（KS04〜KS06 で改名する前の名前が、このリポジトリの文書・std とコードのコメントに残る） |
| GA21 | – | F-9（`--lto full`（既定）の記述） |
| PB46 | B-01 | F-3（`docs/architecture.md` の `FixedArray.init` の記述） |
| PM22 | S-01 | F-10（hello の `-O0` の `_tz_small_tc`）、F-16（`generate_checksum.py` の出力が `cpu.c` と食い違う） |
| PR49 | R-02 | F-2（ウォームキャッシュとコールドで異なるバイナリ）、F-17（`Gpu.last_backend` の doc コメント） |
| PM23 | M-01 | – |
| PB47 | B-06 | – |
| PM24 | S-02 | – |
| PM25 | S-03 | F-6（`{x:.6f}` の経路の約 38.4 KiB のスタック。Phase 2） |
| PR50 | R-06 の第 2・3 段 | – |
| PB48 | B-02b | – |
| PB49 | B-03 | – |
| PB50 | B-04 | – |
| PM26 | S-02b | – |
| PM27 | M-03 | – |
| PR51 | R-04a | – |
| PR52 | R-05a | F-22（名前つきの関数を読み取りの callback へ渡すと、要素ごとに確保する。項目 A） |
| PR53 | R-05b | – |
| PR54 | R-07 | – |
| GA22 | – | F-12（Tsuzuri-Reference が KS03〜KS06 の改名に追従していない。コード例 244 件が `tsuzuri check` に失敗する） |
| GA23 | – | F-13（macOS で 2 GiB 前後以上のファイルの読み書きが EINVAL で失敗し、`File.write_all` は元の内容を失う） |
| GA24 | – | F-14（CPU カーネル・CPU dispatch・スタックオーバーフロー報告・JS バインディングのスイートを、どの CI も走らせない） |
| PB51 | – | F-15（成果物キャッシュの保存のたびに `metadata.json` を最大 4,096 件読み直し、2 GiB の上限も 4,096 項目を超えると効かない） |
| GA25 | – | F-20（macOS arm64 の Apple clang 21 で、`Parallel.*` か spawn（`tzroutine { }` など）をどこか（呼ばれない `def` も含む）に持つプログラムのトップレベルのコードが、spawn に届かずに整数・文字・浮動小数点の値で終わると、`-O1` 以上の実行ファイルが SIGBUS で落ちる。PR36 からの退行。Wave の外。最優先） |
| GA26 | – | F-21（`repo-kb` が「主な影響ファイル」の `.html`・`.part` などのパスを読まず、それらのファイルがレーンの計算と `files` の照会から漏れる。Wave の外） |
| 起票しない | B-05・S-04・S-05・R-04b（見送り）、R-01・R-03・M-02（取り下げ。既存の実装と重なるか、前提が誤り）、R-04c（言語の変更として `_features` で扱う。未起票） | F-11（GA14〜GA19 との重なり。上の規則と各チケットの「関連」で扱う）、F-19（同梱ツールチェーンで自動 ThinLTO を使わない理由が記録されていない。下の委任の最後の項） |

起票時に委任で決定した点:

- 計画書の ID 案は起票時の空き番号で確定し直しました。R-06 は、同じ計測機での退行の確認（PR47、承認不要。退行が確かめられたときだけ特定して直す）と高速経路の拡張（PR50、要承認）に分け、R-02 は不具合票ではなく PR49 にしました（PB36 の退行で、性能の台帳で追う）。
- 計画は R-02 のビルド同値テストの設計を Wave 0 に置いていましたが、修正と同じ PR49（Wave 1）に置きました（PW00 の決定事項）。
- `PR48` は欠番にします。GitHub の PR #48 として本文に多数登場し、`repo-kb` の ID の正規表現が拾うためです。
- F-4・F-9 は文書だけの不具合なので `_features/` の GA20・GA21 にしました。GA20 はこのリポジトリの文書と std・コードのコメント、GA22 は Tsuzuri-Reference を受け持ちます。
- 起票時の検証で見つけた既存の問題のうち、後の Wave の前提になるもの（GA22・GA23・GA24）は Wave 0 に、PB51 は Wave 1 に入れ、GA25（最優先の不具合）と GA26 は Wave の外にしました。
- 自動 ThinLTO の閾値・`--lto` を指定しないときの既定の方式・同梱ツールチェーンでの自動 ThinLTO の有効化は、この計画のどのチケットも扱いません（PW03 の対象外）。

#### Wave ごとの実測

各 Wave の基準値・前後比較の数値本体は [docs/benchmarks.md](../docs/benchmarks.md) および各 Wave 親チケットの完了記録に置きます（台帳へ生数値を重複転記しない。PX06 D6）。

- **Wave 0（2026-12-15 完了、PR `#324`）**:
  - **公開基準値の記録**: ビルド時間条件是正と再基準化は [docs/benchmarks.md（ビルド時間の計測条件）](../docs/benchmarks.md#ビルド時間の計測条件)、`r64` 同一計測機 A/B 検証と基準値は [docs/benchmarks.md（有理数 `r64` の同一計測機 A/B 検証と基準値）](../docs/benchmarks.md#有理数-r64-の同一計測機-ab-検証と基準値pr472026-12-15)、記録の規約は [docs/benchmarks.md（記録の規約）](../docs/benchmarks.md#記録の規約) を参照。
  - **Wave 1 向けベースライン（`PW00-after`）**: [PW00 完了記録](_completed/PW00-wave0-measurement-correction-and-rebaseline.md) を参照。
    - 生データ保存先: `target/perf/PW00-after`（アルゴリズム・ビルド・サイズ・プロセス。計測機: Apple M1 Max・macOS arm64、Apple clang 21.0.0 `/usr/bin/clang`、`node v20.19.6`）
    - コンパイラバイナリ: `target/perf/PW00-compiler/tsuzuri`（版 `tsuzuri 2026.12.14+stable.1`、SHA-256 `461ed61237125200d08a014e71bacae8d42afadb4f00ecc057b87abf98294c78`）
    - ソースツリー識別（記録の規約 2、`git rev-parse HEAD:src HEAD:crates HEAD:std HEAD:guide HEAD:Cargo.toml HEAD:Cargo.lock`）:
      `src` `c3a9e264927fbd6a01bc4d0af1f2f4e1b25c3d7e` / `crates` `a7abb7838c09ebd02b420effc45cefb622609a94` / `std` `6c74c7d420b61532505388425b8a8f2ec82ab84a` / `guide` `99f96874e6acde8d434b0a7ad795a3dddecb646e` / `Cargo.toml` `34233528ee5ec5a076e76ff4961444fa13f694ed` / `Cargo.lock` `cc9a51e3395a56916ccf890a39198987f21bf659`
- **Wave 1（2026-12-15 完了、PR `#325`）**:
  - **公開基準値の記録**: ビルド時間・`PB51` `cache-evict`・Wave 1 再計測メタデータは [docs/benchmarks.md（ビルド時間の計測条件）](../docs/benchmarks.md#ビルド時間の計測条件)、成果物サイズと GA16 同梱 LLD 化は [docs/benchmarks.md（スタックとフレームの大きさ）](../docs/benchmarks.md#スタックとフレームの大きさ)、PR49 の Vulkan / `Gpu.Auto` 回復は [docs/benchmarks.md（並行ランタイム・データ並列・数値・GPU）](../docs/benchmarks.md#並行ランタイムデータ並列数値gpu)、詳細比較表と `PB46` 支配ユニット記録は [PW01 完了記録](_completed/PW01-wave1-approval-free-p0-measures.md) を参照。
  - **起票時見込みとの差異（1 行要約）**: 全 10 指標が起票時見込みを達成または上回り（`regex` `-O3` ビルド 1,277 ms、`deflate` `-O3` ビルド 1,191 ms、`deflate`/`regex`/`dijkstra` strip 131.7/164.4/115.5 KiB、GA16 VSIX `hello -O3` 34,704 B、RSS `deflate` 3.30 / `regex` 3.78 MiB、`regex_captures` 0.513 ms、`Gpu.Auto` 1024² 8.053 ms、`PB51` 4,000 項目 `cache` 段 86.6 ms）、`PM22` Phase 2 のみ `deflate --strip` `__TEXT` 112,946 B（7 ページ）のため D6 に従い見送った。
  - **Wave 2 向けベースライン（`PW01-after`）**: 生データ `target/perf/PW01-after`（`build-runtime-warm`・`run-rational`・`run-gpu-ops` 含む、`dirty: false`）・`target/perf/PW01-regex-t2`・`t3`、コンパイラ `target/perf/PW01-compiler/tsuzuri`（SHA-256 `29defe72cb0803dc261c46428fab2fcffb641159b38eec2bfdbfc2a47575c4c4`）。
- **Wave 2（2026-12-15 完了、PR `#327`）**:
  - **公開基準値の記録**: ビルド時間・`PB47` 構成別短縮量・Wave 2 再計測メタデータは [docs/benchmarks.md（ビルド時間の計測条件）](../docs/benchmarks.md#ビルド時間の計測条件)、`PM24`・`PM25` 成果物サイズと未計測構成注記は [docs/benchmarks.md（スタックとフレームの大きさ）](../docs/benchmarks.md#スタックとフレームの大きさ)、`PR50` の `r64`/`r128` 速度は [docs/benchmarks.md（有理数 `r64` の同一計測機 A/B 検証と基準値）](../docs/benchmarks.md#有理数-r64-の同一計測機-ab-検証と基準値pr472026-12-15)、詳細比較表と `!N`/`#N` 最大値・Wave 3 向け引き継ぎは [PW02 完了記録](_completed/PW02-wave2-runtime-and-formatter-measures.md) を参照。
  - **起票時見込みとの差異（1 行要約）**: `deflate`/`regex`/`dijkstra` strip（115.6/132.2/99.4 KiB、うち `regex` は見込み 149 KiB を 1 ページ超過達成）・`hello` `__text`（404 B）・`r64` 混合累積（7.794 ms、`0.256×`）・`PB47` 自動 ThinLTO / 単一モジュール空キャッシュ短縮（−1.14 / −1.83 s）のすべてが起票時見込みを達成または上回り、`hello` wasm32 `-O3`（4,547 B、`-Oz` 3,455 B）のみ残り CODE が `tsuzuri_alloc`/`tsuzuri_free` エクスポート（Wave 3 `PM26` 対象）で占められるため見込み 1.5〜2.5 KB には `PM26` 後の到達予定となった。
  - **Wave 3 向けベースライン（`PW02-after`）**: 生データ `target/perf/PW02-after`（`build 20,200`・`apps`・`dyn.txt`・`gpu-ops`・`rational`・`algorithm`・`size`・`process` 含む、2,723 行すべて `dirty: false`）、コンパイラ `target/perf/PW02-compiler/tsuzuri`（SHA-256 `83993005137816f28ee9c36220a25a138dd6ddadf6ee0c8eda85e92de2530896`）。
- **Wave 3（2026-12-16 完了、PR `#328`）**:
  - **公開基準値の記録**: Wave 3 再計測メタデータ・`PB50` `-O3` 本体編集比較表・9 施策要約は [docs/benchmarks.md（ビルド時間の計測条件）](../docs/benchmarks.md#ビルド時間の計測条件)、`PM26` WASM `194 B` は [docs/benchmarks.md（スタックとフレームの大きさ）](../docs/benchmarks.md#スタックとフレームの大きさ)、`PR51` GPU 64×64 タイルと `PR53` `dyn` 脱仮想化は [docs/benchmarks.md（並行ランタイム・データ並列・数値・GPU）](../docs/benchmarks.md#並行ランタイムデータ並列数値gpu)、`PR52`・`PR54` 実アプリ 11 種目とアルゴリズム 3 種は [benchmarks/results.md](../benchmarks/results.md) および [PW03 完了記録](_completed/PW03-wave3-conditional-measures-after-remeasurement.md) を参照。
  - **起票時見込みとの差異（1 行要約）**: `PM26`（194 B）・`PR54`（2.922 ms）・`PR52`（0.574 ms / 名前つき 0 alloc）・`PR53`（4.600 ms）・`PM27`（−100 MiB / 100 MiB）・`PB49`（`deflate -O3` −15.3%）はいずれも見込みを達成または上回り、`PR51` 1024² roundtrip（4.134 ms、見込み 2.4〜2.9 ms、warm 3.068 ms・`Gpu.Auto` 3.031 ms・純 GPU カーネル 4.11×）は MoltenVK 転送・コマンド同期オーバーヘッドが下限となり、`PB48`（`examples/io -g -O3` −22.1%）と `PB50`（Phase 1 比較で Tsuzuri が Rust/C++/Go を下回り S1/S2/S3 により Phase 2 見送り）は実測根拠どおりに着地した。
  - **完了時点の生データ（`PW03-after`）**: 生データ `target/perf/PW03-after`（`algorithm`・`build 20,200`・`size`・`apps` 11 種目・`dyn`・`gpu-ops`・`process` 含む、全 2,886 行 `dirty: false`）、コンパイラ `target/perf/PW03-compiler/tsuzuri`（SHA-256 `cb118a3209bfe086bf008214d19ee7d56bdf7b176252a174db48ad41fcecbfb3`）。
- **性能改善計画（改訂 2）完了の総括（2026-12-16）**:
  - **Wave 0〜3 全 4 Wave 完了（`#324`・`#325`・`#327`・`#328`、子チケット全 32 件＋Wave 外 GA25・GA26 すべて `done`、`blocked` のまま残る子チケット 0 件）**。
  - **次期計画へ引き継ぐ残る劣後・対象外事項**: (1) `deflate_default`（9.283 ms 対 C++ 8.750 ms）・`inflate`（0.925 ms 対 C++ 0.844 ms）・`dijkstra`（2.755 ms 対 C 2.457 ms）・`binary_trees`（22.87 ms 対 Go 20.95 ms）のアルゴリズム微差、(2) 単一支配モジュール内部（`Regex`・`Deflate` 本体の 1 行編集 `-O3` 再ビルド critical path：PB49 D3(b)・PB50 Phase 2 はサイズ増と編集局所性のトレードオフで見送り）、(3) VSIX 同梱ツールチェーンの自動 ThinLTO 有効化・閾値変更（PW03 D3 対象外、PB43 の経緯確認後に要承認チケットとして別起票）、(4) GPU 常駐バッファと `Tensor` 融合（計画 R-04c、言語拡張として `_features/` で別起票）、(5) 厳密 `f32` GPU 適合プローブを通る非 MoltenVK Vulkan デバイス（Linux/Windows デスクトップ GPU）および `x86-64` 実機での `PR47`・`PR51` 計測。

### 第5フェーズ2件の実装方針（2026-10-20）

PB07・PM09 は、全フェーズの実装と判断を許可した 2026-10-20 の依頼に基づいて進めます。
起票時の「Phase 1 だけを実装する」「承認前は着手しない」「要承認」の注記は今回の依頼には適用せず（PB07 は D1・D10、PM09 は D1・D6 を承認済み）、
意味の保持と検証の条件は維持します。承認は実装の許可で、測定で効果を確認できない既定の切り替えの許可ではありません。
変更前の基準は `a8875f38`（第4フェーズの PR #28 と dev-velocity の #29 の後）、保存したコンパイラは `target/perf/phase5-baseline/tsuzuri-before` です。
2 チケットはどちらも起票時の `f8dc655` に対して書かれています。着手前に現行のコードと実測で照合し、食い違いを各チケットの
「着手時の再検討（2026-10-20）」に記録して、次のとおり方針を改めました。

共通:

- 第2〜4フェーズ（PB01〜PB06・PM01〜PM08・PR01〜PR08 など）までは実装済みです。旧コードの行番号、未実装を前提とした停止条件、第4フェーズより前の測定値は使わず、
  現行の型・ABI・生成 IR・配布形式を基準にします。チケット内の `_docs/...` は `_tsuzuri/language-reference/...` に読み替えます（GUIDE §8.1）。
- 検証は [AGENTS.md](../AGENTS.md) の T0〜T2 です（`node scripts/slot.mjs -- cargo nextest run --locked`、dev binary での node suite、`node scripts/check-docs.mjs <変更したページ>`）。
  チケットの `cargo test --locked ...` と `target/release/tsuzuri` の確認は、同じ範囲をこの手順で行います。
- 2 チケットは別々の worktree（`perf/p5-PM09`・`perf/p5-PB07`）で並行して開発し、PM09 → PB07 の順に統合しました。PB07 の分割器は PM09 が足す IR の行
  （`llvm.lifetime.*`・`musttail`）を読むので、PB07 が後です。統合のたびに全 suite を確認し、既定の出力が変わる箇所を各チケットの宣言と照合しました。
  各チケットは、実装とは別の code-review agent の審査を受けています。
- 共有機で並行して進めたので、各チケットの時間の測定は負荷を記録した参考値で、統合後に同じ機械で測り直しました（常駐の作業があり、静かな機械ではありません。負荷を記録した参考値です。共有 CI に速度の合否閾値は置きません）。
  実装済みの経路と計画を区別して書きます。

- **PM09**（実装済み。全フェーズ。Phase 1a・1b・1c、Phase 2a・2b）。着手時に見つけた食い違いと、実装した内容:
  - 食い違い: PM04 の後、リストのスタック領域は `alloca { ptr, i64, i64, [N x T] }`（1 chunk。`list_stack_storage`）で、起票時の `[4 x { ptr, i64 }]` の例と `frame_bytes` の見積もりは古くなっていました。
    PM06 の後、文字列の連結 buffer と closure の環境も entry の alloca で、`MAX_FUNCTION_BUFFER_BYTES`（4 KiB。再帰する関数には置かない）の上限が既にあります（`Frame::String` は alloca を持ちません）。
    PB05 の fast backend は `llvm.lifetime.*` を読み飛ばしますが、`musttail` は `E2002` で拒否するので、何もしないと相互再帰を持つ全 project の `--backend fast` が壊れます。
    `--wasm-feature` は `simd128`・`threads`・`jspi`・`webgpu`・`net` の 5 つで、`tail_groups` は `llvm_escape.rs` の強連結成分を一般化して使えます。文書は `_tsuzuri/language-reference/` と `docs/` です。
  - 寿命の印（1a）: スタックに置く配列とリストのリテラルの領域に `llvm.lifetime.start`／`end`（`start` は最初の store の前、`end` は `drop_framed` の `frame_test` が真の枝だけ。大きさは対象のレイアウトの正確な値）。
    実装の途中で、`if`・`match` の枝のように 1 つの値が複数の frame を持ち得る場合と `let mut` の初期化では、LLVM の stack coloring が寿命の重ならない領域に同じ slot を与え、アドレスの比較（`frame_test`）が誤った frame を選ぶと分かりました
    （wasm32 `-O3` の `features` で検出し、差分 fuzz で再現）。その frame と SIMD を含む frame には印を付けません（D15・D17）。文字列の連結 buffer と closure の環境は、印を付けると `-O3` のフレームが 108 project の合計で +23,872 bytes 増えたので付けません。
  - 上限（1b）: `MAX_FRAME_BYTES`（64 KiB）を、literal・連結 buffer・環境を合わせた関数あたりの合計の上限にしました（4 KiB の buffer の上限と、再帰する関数に置かない規則は維持）。
  - 末尾呼び出し（2a）: 同じ直接呼び出しの強連結成分の関数への、末尾位置の完全適用の呼び出しを `musttail` にします。順序は、引数の評価 → 残りの所有値の解放（`drop_all`）→ `musttail call` → `ret` です。
    保証の対象は関数の型だけで決まります（結果が `bool`・`unit`・`char`・64 bit 以下の数。D16。借用・捕捉・`task`・`@cpu` を含む関数は対象外）。`--backend fast` は `musttail` を Cranelift の `return_call`（`CallConv::Tail`、引数は全部値渡し）へ翻訳し、
    翻訳できない形（アドレスを取られた関数、大きな集成体の引数）は通常の呼び出しにして、文書に書きました。
  - `--wasm-feature tail-call`（2b）: wasm32・wasm64 だけ。clang に `-mtail-call`（指定なしは `-mno-tail-call` を明示）、`--emit llvm` の注記、検証、build cache の鍵。既定の WASM の出力は変わりません（相互再帰の program の IR と `.wasm` が baseline と byte 単位で同じ）。
    wasm32 の `--backend fast` と併用すると `E2000` です。
  - 既定の出力: `examples/`・`tests/fixtures/` の 108 project のうち、native の IR が baseline と違うのは 48（寿命の印の行だけが 42、`musttail` を含むのが 6）、wasm32 は 103 のうち 44（印の行だけ）です。
    **観測できる変更**: `Drop` を実装した値のデストラクタは、保証された末尾呼び出しでは、呼ばれた関数が動く前に実行されます（文書に書きました）。
  - 検証: Rust のテスト 1,669 件（`TSUZURI_STRINGS=compact` も）、`control`（659 件。`TSUZURI_ASAN=1` も）、`features`（19,662 件）、`stack`、`user_drop`、`--backend fast` の `programs`・`wasm`・`parity` が通りました。独立した reviewer の指摘（SIMD の印の大きさ、保証の結果の型の文書とコードの不一致、Windows の CI の文）はすべて直しました。
  - 実装していないこと・確かめていないこと: Windows 実機（型検査だけ）、x86-64 と Linux の実行（Docker の Ubuntu で確かめた分を除き CI）、関数値を介した呼び出しと集成体を返す関数の保証（対象外のまま）。
    `-O3` で、使われない確保を含む相互再帰（`control` の fixture の `tz_tail_texts`）が遅くなる形があります（`docs/benchmarks.md` の「スタックとフレームの大きさ」）。
- **PB07**（実装済み。全フェーズ。分割は opt-in で、既定は単一 unit）。着手時に見つけた食い違いと、実装した内容:
  - 食い違い: 現行の既定の最適化は `-O3`（`build`・`run`）で、`-O0` は `test`・`--backend fast` の既定と明示指定だけです。`run` は常に `--trap-info` を付けるので、Phase 1（トラップ情報なし）は `tsuzuri run` を対象にしません。
    起票時の IR にない形が現行の IR にあり、停止条件 1・2 に当たっていました: `internal thread_local global`（Async）、`weak hidden global`（`@tsuzuri_trap_hooks`）、`define weak`（`@tsuzuri_alloc`・`@tsuzuri_free`・埋め込みの数値ランタイムの `@tz_soft_*`）、
    PM02 の関数値の記述子（関数を指す `@tz.desc.*` の constant）。実行時 C と数値・数学ランタイムの別 object は PB01 の runtime object cache が既に持つので、起票時の unit `c.runtime` は作りません。`KEY_ENVIRONMENT` は 22 個です。
  - 実装（Phase 1）: `src/llvm_split.rs`（IR の最上位の行の解析、unit の割り当て（module ごとに 1 つと 16 個の bucket）、内容で決める安定名、本文が同じ生成関数の統合、自己完結した unit の text の組み立て）、unit ごとの object の cache（`<キャッシュ>/units/`、`BuildCache` の保護を再利用）、
    保存していない unit だけを少数の Clang で並列にコンパイルして 1 回でリンクする経路（`src/driver/units.rs`）、`TSUZURI_CODEGEN_UNITS=single|auto|split`（ほかの値は `E2000`）、`TSUZURI_TIME_PASSES` の段 `split`・`units`。非定数の global と `weak` の定義は持ち主の unit に 1 つだけ置きます。
  - 実装（Phase 2）: `--trap-info`（分けるビルドだけ、site の番号をソースのパスと範囲から決めるので、別の module の編集で番号が動かない。`tsuzuri run -O0` も分ける）、`-g`（unit ごとの DICompileUnit。macOS は dsymutil が同じ object を読む）、wasm32 の `--emit wasm`（`--wasm-feature tail-call` を含む）、native の `--emit object`
    （`clang -r` の後に、unit が hidden にした symbol を局所化）、生成関数を使う関数の unit に置く規則。Windows のホストは分けません（実機がなく、型検査だけ。`/INCREMENTAL` は未測定）。`--backend fast`・`--emit shared`・PGO・`--freestanding`・`--trap-mode return`・`test`/`bench` の runner と `-O1` 以上は常に 1 つの module です。
  - **既定は `single`（分けない）**: 未設定・空・`single` のとき、IR・object・実行ファイル・whole-build の鍵は PB07 より前と byte 単位で同じです（105 構成で確認）。`auto` は IR が 16 MB 以上の対象だけを分け、`split` は対象をすべて分けます。
    測定（1 分の load average 10〜25、`single` との差）: キャッシュなしの初回は 200 module 以上で −9〜−13%、100 module 以下では +5〜+16%。キャッシュありの初回はどの大きさでも +8〜+23%（unit の cache の書き込み）。
    編集の後は −12〜−36% で、`tool.clang` は 1,000 module で 4,748 → 239 ms です。キャッシュありの初回が遅れるので、既定の切り替えは行わず、opt-in にしました。
  - 検証: Rust のテスト 1,669 件、`tests/codegen_units.mjs`（26 件。macOS と Linux の AArch64 の container）、40 の suite を `single` と `split` の両方で実行。独立した reviewer の指摘（`--link` した host の object との symbol の衝突、相対パスの `TSUZURI_CLANG`）は直しました。
  - 実装していないこと・確かめていないこと: リンカーの増分リンク（ld64・GNU ld・LLD にない）、Windows 実機と `/INCREMENTAL`、Linux の x86-64、`test`/`bench` の runner の分割、core の数や負荷が違う機械での `auto` の閾値。
    `compile_runtime_object` が相対パスの `TSUZURI_CLANG` で失敗するのは、第5フェーズ前からの既存の制限です（変えていません）。

### 第4フェーズ7件の実装方針（2026-10-17）

PB05・PB06・PM02・PM03・PM04・PR07・PR08 は、全フェーズの実装と判断を許可した依頼に基づいて進めます。
起票時の Phase 1 限定と `要承認` の注記は今回の依頼には適用せず、意味の保持と検証の条件は維持します。
変更前の基準は `9dd0fbbc`（第3フェーズの PR #27 の後）、保存したコンパイラは `target/perf/phase4-baseline/tsuzuri-before` です。
7 チケットはどれも起票時の `f8dc655` に対して書かれています。着手前に現行のコードと実測で照合し、食い違いを各チケットの
「着手時の再検討（2026-10-17）」に記録して、次のとおり方針を改めました。

- 第3フェーズ（PM01・PM05・PR03・PB03・PB04・PR06・PM08・PR02）までは実装済みです。旧コードの行番号、未実装を前提とした停止条件、第3フェーズより前の測定値は使わず、
  現行の型・ABI・配布形式・生成 IR を基準にします。
- 効果が測れない最適化と既定の切り替えは行いません。テスト済みの opt-in として出荷するか、証拠を残して段を取り下げます。承認は実装の許可で、既定の切り替えの許可ではありません
  （PB05 の既定のバックエンドは `llvm` のままです）。実装済みの経路と計画、共有機の参考値と静かな機械での正式値を区別します。
- 7 チケットは別々の worktree で並行して開発し、重なる箇所の順に統合します。`src/main.rs`・`src/driver.rs`・`src/cache.rs` を触る PR07 → PR08 → PB06、
  生成 IR と runtime の PM02 → PM04 → PM03、生成 IR を読むため最後に PB05 の順で、統合のたびに全 suite を確認し、既定の出力が変わる箇所をチケットごとに宣言したものと照合します。
  共有機で並行して進めるため、時間の測定は負荷を記録した参考値とし、静かな機械での正式な前後比較は統合後にまとめて記録します（共有 CI に速度の合否閾値は置きません）。

- **PB05**（実装済み。全フェーズ。D12 は行わず、既定は `llvm`）: `--backend fast`（cargo feature `fast-backend`、Cranelift 0.121.2。`=` で固定）が、`-O0` の native（`--emit exe|object`、macOS・Linux の AArch64・x86-64）と
  wasm32（`--emit wasm|object`。D13: Clang を使わず再配置可能な wasm の object を書き、`wasm-ld` でリンク）で、Tsuzuri の出す LLVM IR を Clang に渡さずに翻訳します。
  `build`・`run`・`test`、`--trap-info`、`-g`（行の DWARF。gimli）、`--allocator small|counting`、`--freestanding`、`--trap-mode return` に対応し、範囲外は `E2000`、翻訳できない構成要素は `E2002` です。
  Windows のホストでは `E2000` のままです（実行できる機械がなく、Windows の IR の `__multi3` などの 128 bit の署名を翻訳器が拒むため。MSVC の 2 target は型検査だけ）。
  合成 1,000 module の `build-edit-body` は `llvm` の 0.53 倍（native）・0.46 倍（wasm32）、200 module は 0.53 倍と 0.43 倍（静かな機械での測り直し。共有機の参考値は 0.56・0.47）で、短くなるのは Clang の時間だけです（残りは frontend が約 9 割）。
  生成コードの実行時間は `llvm -O0` の 0.81 倍（native）・1.10 倍（wasm32）、成果物は 15〜17%・40〜43% 大きく、feature つきの `tsuzuri` は 9.47 → 13.5 MiB です（既定の build には入りません）。
  意味の一致: `examples/`・`tests/fixtures/` の実行ファイル 21 個・library 85 個、wasm32 の 96 module、約 820 の演算（Clang と bit 単位。NaN の payload を除く）、既存の 27 suite（compact の 7 suite を含む）が `llvm` と一致し、
  旗なしの出力は PB05 を入れる前の統合 branch（`63a12d4a`）と byte 単位で同じです（576 件）。macOS の AArch64 で全部、Linux は AArch64・x86-64 の Docker コンテナで driver と test を実行しました。
  確認で見つけたこと: Cranelift の x86-64 は署名に `i128` があると panic する、`llvm.fmuladd` は x86-64 で融合しない、Windows 向けの IR の `__multi3` は翻訳器が `E2002` で拒む。
  実装していないこと: D12、Windows のホストでの有効化、`-O1` 以上・`--cpu native`・`--emit shared|bitcode`・`--profile-*`・wasm32 の SIMD・threads などの `E2000`、wasm32 の配列・list の loop の構造化（1.3〜1.5 倍の差が残る）。
  Copilot のレビュー（PR #28）の後、`test --index N -g -o PATH`（デバッガ用の runner）も、`build` と `test` の runner と同じく、fast backend には機械の f16 の経路ではなく `Soft` を渡します（`f16_path_for`。macOS の AArch64 では `half` 命令が `E2002` になっていました）。
  また、x86-64 の Linux の wasm32 の比較で、`Math.copysign` が見せる NaN の符号（f64 の NaN の符号は機械が決めます）が LLVM と fast で食い違ったので、`tests/fixtures/json` の `number_sign` は NaN に 0 を返します。
- **PB06**（実装済み）: `tsuzuri watch check|build|test` と、プロジェクトごとの常駐サーバー `tsuzuri serve DIR`（Unix のソケット）、client の `--no-server` を実装しました。
  `main.rs` は `cli(raw, program_arguments, out, err)` に分け、サーバーは `check` と `build` だけを実行して出力・終了コード・成果物を `--no-server` と同じに返します
  （51 のコマンドと 115 project・345 コマンドで基準と一致）。コンパイラのパス・作業ディレクトリ・環境（`KEY_ENVIRONMENT`・`TSUZURI_*`・ツールとロケールの変数。
  drift test が `src/` の読み取りを走査）・プロジェクトのルートが違う要求は断り、client が黙って自分で実行します。常駐するのはソースの本文と digest（`FileStamp` で検証）と
  起動したコンパイラの識別（`src/resident.rs`）で、G17 が parse の cache だけで `check` の結果を使い回さないため、G1（100 ms 級）は取り下げました。
  共有機（load 19〜48）で、1 module の本文を書き換えた後の `check` は 200 module で 0.87〜0.89 倍（426 → 370、391 → 347 ms）、1,000 module で 0.62〜0.70 倍（1,884 → 1,317、
  1,975 → 1,223 ms。`load` 476〜642 → 18〜29 ms）、`build -O0` は 0.86〜1.00 倍（Clang が支配）で、`watch` は編集から結果まで 200 module で約 368 ms です。
  サーバーの RSS は 1,000 module で約 675 MiB、常駐 bytes は 3.5 MiB。frontend pack の常駐はゲート（`parse`＋`cache` が 10% 超）に届かず（4.9〜8.0%）実装していません。
  LSP と REPL は同じ `ResidentState` を自分のプロセスの中で使います（条件を満たした測定。REPL の cache hit −7〜9%（`-O0`）・約 −30%（`-O3`）、LSP の 1,000 module で −455〜480 ms）。
  Windows の named pipe・socket での LSP と REPL の共有・`build_key` のツール問い合わせの memo は採りませんでした。速度は参考値で、Linux・x86-64・Windows の実機では動かしていません。
- **PM02**（実装済み。P2-a は測って取り下げ、P2-c は取り下げ）: 起票時の `{ 静的記述子, 環境 }`（32 → 16 bytes、wasm32 は 16 → 8）を実装しました。
  記述子 `@tz.desc.<名前>.<捕捉数>`（`%tz.closure.desc = { code, clone, drop }`、`internal unnamed_addr constant`）は `closure_wrappers` が `@tz.apply.*` と一緒に出し、
  コードの読み出しは `closure_parts` に集めました（先に IR 同一の整理を入れ、119 プログラム × native・wasm32 で WP2 とバイト一致）。起票時の見込みから変わった点は 4 つです。
  (1) 即値の捕捉と捕捉なしの関数値の clone／drop を null にする P2-b を Phase 1 に移しました（付けないと `closure_churn` が +28.7%、付けると機械語が基準と同一）。
  (2) 大きさの模型は `layout_bound` の上限 `(16, 8)` と下限 `(8, 4)`（PR01 の `dereferenceable`）の 2 本で、E1010 の見積もりと `stack_size` は 32 のままです（PM01 D4 の前例）。
  (3) 記述子が adapter を参照し続けるので LLVM の「最後の呼び出し」の inline の加点が消え、属性なしの native は hello +14%・`closures` の probe が畳まれませんでした。
  native だけ `@tz.apply.*` と `$lambda` の worker（`-g -O0` を除く）を `alwaysinline` にして hello +3.1%・probe `ret 51`。WebAssembly は付けると +30〜50% になるので付けず、`-O3` は +0.4〜1.4%（tasks の fixture +3.6%）です。
  (4) `Maybe<関数値>` は null の記述子を `None` にして 40 → 16 bytes（P2-d。wasm32 でも使う）。`!invariant.load`（P2-a）は機械語が変わらず入れていません。
  結果は関数値 32→16、2 つの record 64→32、`Result<fn, string>` 40→24、`task_parallel` の確保量 1,024→768 bytes、`closure_pipeline` の配列 128→64 bytes。停止条件 7 の 4 種目の時間は変わらず
  （比 0.999〜1.003。load average 34〜103 の共有機）、機械語が変わる関数は control 1・cpp 3・apps 1 だけです。代償は `-Os`・`-Oz` の小さなプログラムの増加（native の `-Oz` hello +30%）と `-O0` の使われない記述子（+0.2〜1.8%）です。
  この環境の `lldb` は `run` で固まるので、formatter の形の判定は `tests/debugger_static.mjs`（プロセスなし）で確かめました。
- **PM03**（実装済み。`compact` は opt-in、既定は `utf16`）: 起票の D1（長さ語の bit 63）は PM01 の `Maybe<string>` の niche（長さ −1、`icmp slt i64 len, 0`）と衝突するため bit 62 に改め、
  `TSUZURI_STRINGS=utf16|compact`（不正値は `E2000`、ビルドキャッシュの鍵、`serve` の環境の比較）で形式を選ぶ二本立てにしました。`utf16` の IR は統合ブランチ（PM03 なし）と 116 project × 5 variants = 580 build で byte 同一です。
  runtime は追加層（`string_latin1.ll`・`string_compact.ll`・`display_compact.ll`・`character_compact.ll`・`format_compact.ll`・`integer_compact.ll`）で、HEAD の関数 17 個の `define` 行だけを include 時に `.utf16` へ改名して振り分けます。
  生成側は語を `string_length`／`string_is_latin1`／`string_unit` だけで読み（raw-word の lint）、リテラル・連結・数と `char` の表示・補間・`from_code_units`・`slice`／`join`（確保 1 回）・`from_utf8` が Latin-1 を作ります。
  host の ABI は UTF-16 のままで、`export` の結果は `to_utf16`、import の引数は `borrow_utf16` です。LLDB・natvis も両形式を読みます。
  Phase 2 は `generate_utf.py` が書く 128-bit の Latin-1 kernel（native と simd128）と、非 ASCII の Latin-1 も 1 回の確保にする `utf8_scan`、PR05 の差分 harness の拡張です。
  確保 bytes は cpp の 5 種目が −30〜−50%、apps の文字列系が −24〜−39%（calls は同じ）、最大 RSS は `ascii_words` −28%・`latin1_csv` −30% ですが、runtime の IR が約 61 KB（+31〜49%）、hello の wasm32 が +15%、
  clang を含むビルドが +23% 増え、host へ短い文字列を返す呼び出しは約 2 倍になるため既定は `utf16` のままです（D11 の M4 を満たさない）。
  `cjk_lines` の `-O3` の RSS +17% は、確保の列が同じで、baseline でも 24 回に 2 回出る malloc の返却の時機の差でした。
  live の LLDB（この機械では baseline でも `run` が戻らない）・Windows・Linux・x86 は未検証です。
  Copilot のレビュー（PR #28）で、`compact` が utf16 と食い違う 2 点が見つかり、直しました。`for unit in <string>` の loop 変数への参照を反復より長く持つと、Latin-1 の code unit は 16 bit の実体がなく、
  反復ごとに上書きされる widen 用の slot を指します（`-O3` で関数から返すと dangling）。そこで `string` の走査の loop 変数への借用は、その反復で終わるものにしました（持ち越すと utf16・compact のどちらでも `E1013`。
  配列・リスト・Vec と `utf8string` は従来どおり）。これは utf16 の既定にも及ぶ小さな言語の変更です。もう 1 点は、callback を取る host の呼び出しが `ref string` の UTF-16 の複製を引数の評価の途中で作り、
  あとの引数が `raise` すると漏れることで、複製を最後の引数のあと、呼び出しの直前に作るようにしました。
- **PM04**（実装済み。全フェーズ。Phase 2b の `heap_copy` の `memcpy` だけ取り下げ）: リスト `[|T|]` を、要素ごとのノードの連結から、要素を連続して並べた chunk の連結列にしました。`%tz.list = { ptr, i64 }` は据え置き、
  先頭の chunk `{ ptr next, i64 rest, i64 capacity, [0 x T] }`（header 24 bytes。native・wasm32・wasm64 で同じ）を持ちます。一度に作るリスト（`new`・リテラル・複製・`Array.to_list`・`List.map`・`reverse`）は要素数ちょうどの 1 つの chunk、
  `List.cons` は先頭の空き slot に書き、満杯なら 1.5 倍（header 込みで 32 KiB が上限、最初は 32 bytes）の chunk を足します。起票の「倍々」は、macOS の malloc の丸め（1 KiB 超で 23〜25%）と WASM heap の 16 bytes の header を踏まえて改めました（D3'）。
  `List.tail`・パターンの tail は同じ chunk に短い長さを組み合わせた view です。表現を知るのは新しい `src/llvm_list.rs` だけで、表現を変える flag はなく（PM01・PM06 と同じ）、gate を測って残しました。
  走査（`for`・`List.fold_ref`・clone・hash・display・`List.to_array`）は chunk ごとの二重 loop で、内側は配列の loop と同じ形なので LLVM がベクトル化します（`for` の総和は 1.20 → 0.12 ns/要素。cursor を `select` にした版は node と同じ約 1 ns で、slot を `phi` にして 0.58、二重 loop で 0.12）。
  比較は run ごとの loop ですが、要素ごとに早く抜けるのでベクトル化されません。drop 不要な要素の clone・`List.to_array`・`Array.to_list` は `llvm.memcpy` で（`-O3` では loop idiom が先に同じ `memcpy` にするので、効くのは `-O0` と `List.to_array`）、`heap_copy` の `memcpy` は asm が同一で取り下げました。
  結果（n = 1,000,000 の `i64`、native `-O3`、main と交互の 9 標本の中央値）: 構築 19.7 → 0.55 ms、`List.cons` の構築 19.5 → 1.14 ms（確保 1,000,000 → 261 回）、複製 38.6 → 1.08 ms、`for` の総和 34.7 → 2.48 ms、比較 62.3 → 7.69 ms、
  peak RSS 17.0 → 9.3 MB、`index_walk`（n = 10,000）50.4 → 0.016 ms、`control/list_sum` 1.808 → 0.0447 ms（40 倍）。WASM の既定の 16 MiB の heap に入る `i64` のリストは 400,000 個 → 1,000,000 個です。
  悪化も測って記録しました。小さいリストは要求 bytes が増え（`i64` の 1 個で 16 → 32 bytes、`List.cons` の 2 個で 32 → 72、4 個で 64 → 128。257 個以上は node 以下）、要素数が定数の小さなリストを同じ関数で作って使って捨てる処理は、node の連結では LLVM が確保を全部消して 1 回約 1 ns でしたが、
  `List.map`・`List.reverse` で約 25 ns、`List.copy` で約 45 ns、`List.cons` の連鎖で約 55〜65 ns、文字列のリストで約 75〜80 ns かかります（`new` のリテラルの走査は約 1 ns のまま）。2026-10-18 の判断で受け入れ、`list.md`・`docs/language.md`・`docs/benchmarks.md` に数値と原因を書きました。
  デバッガ（G16）は DWARF の `<list>.chunk` と LLDB の `ListProvider` で chunk をたどります（実機の LLDB は未実行で、実際の DWARF の型と模擬の process で検査）。W1006 の文言を配列と同じ形に変えました（D13）。A17 の last-use 解析が `for` の source の局所変数を除外するため、
  同じ関数の `List.cons` の loop と `for` は毎回複製して $O(n^2)$ です（範囲外。`W1006` で見える）。
- **PR07**（実装済み。opt-in）: `--profile-generate DIR`・`--profile-use PATH`（`build` と `run`）。Tsuzuri の IR は変えず、本体の `clang -x ir` に `-fprofile-generate`・`-fprofile-use` を足すだけで、旗なしの成果物と cache の鍵は変わりません（798 件の比較で不一致 0）。
  許可リストは native の `exe`・`object` と wasm32 の `wasm` で、`bitcode`・`--backend fast` などは `E2000` です。`.profraw` のディレクトリは `llvm-profdata merge`（`TSUZURI_LLVM_PROFDATA`、Clang の隣、resource dir の順。PATH は見ない）で 1 つにし、合わない関数は `W2001` の 1 行です。配布物の launcher は旗を落とすので `E2002` にしました。
  効果は一様ではなく、`closure_*` が 0.83〜0.88 倍、`tail_*` が約 1.20 倍、`match_dispatch` が約 1.64 倍の時間で、C・C++・Rust は後者 2 つが変わりません（悪化した種目も記録）。全員が PGO を使うと Tsuzuri は `tail_*` で C の約 1.20 倍、`closure_churn` で 1.57 倍です。
  wasm32 は host が raw profile（Clang 21、version 10）を書く opt-in で、counts は native と一致し、Node 24 の apps で 5〜14% 短く、Node 20 の `closure_capture` は 1.52 倍に悪化します。
  D6（ランタイム object の計装）と D9（trap への `!prof`）は、測定で根拠がなく取り下げました。Linux・x86-64・Windows と ThinLTO との併用は未確認です。
  Copilot のレビュー（PR #28）の後、wasm32 の writer（`<out>.wasm.profile.mjs` の `writeProfile`）は、呼び出しごとに新しい file を排他的に作り（複数の writer や Worker が同じ directory へ書いても上書きしません）、
  書いたあとにその instance の counter を 0 に戻します（各 file は前回からの差になり、`--profile-use DIR` の merge は数えた回数と一致します）。i32 の global は符号なしで読みます（stack が約 2 GiB 以上の module でも profile の section を読めます）。
- **PR08**（実装済み。`--emit bitcode` は新しい opt-in の出力で、既定の出力は変えません）: プログラムと必要な C ランタイムを 1 つの ThinLTO の LLVM bitcode にします。
  native（Windows 以外）と `--target wasm32` で、C・C++ のホストが同じ Clang の `-flto=thin`（Linux は `-fuse-ld=lld`、wasm32 は `wasm-ld`）でリンクすると、
  `tz_add` のような小さな公開関数をホストのループへ inline できます。IR の全 `define` に、同じ Clang が C の関数に付ける `target-cpu`・`tune-cpu` を足します
  （`src/driver/lto.rs`）。起票の「3 鍵を全 define に付ける」案は、group が F08 の `@cpu` 版の `"target-features"` を上書きして消すので、`--cpu native` と
  wasm32 の `simd128` だけ features も付ける形に改めました。C ランタイムは `-S -emit-llvm` → `llvm-link --internalize`（Clang の隣も探す）で内部になり、
  外から見える強い定義は export だけです。出力の magic を検査し、`-flto` を落とす Clang や launcher は `E2002`（同梱の `tsuzuri-clang` は `-flto*` を渡すよう直しました）。
  Windows・wasm64・`--freestanding`・`--strip`・リンク入力は `E2000`、cache は使いません。`lto/small_call`（n = 10 億、9 標本 × 4 回、M1 Max、load 12〜18 の共有機の目安）は、
  `--emit object` のリンク 1021〜1163 ms に対し bitcode 549〜674 ms（範囲は重ならない）で、C で書いた同じ関数（534〜676 ms）とは範囲が重なり差がありません。
  `main` の中の `tz_add` への命令は 1 → 0。Linux・x86-64・Windows の実行と native の Rust のホストは未確認で、wasm32 の Rust は手で確認しました。

### 第3フェーズ8件の実装方針（2026-10-16）

PM01・PM05・PR03・PB03・PB04・PR06・PM08・PR02 は、全フェーズの実装と判断を許可した依頼に基づいて進めます。
起票時の Phase 1 限定と `要承認` の注記は今回の依頼には適用せず、意味の保持と検証の条件は維持します。
変更前の基準は `6d15b437`（第2フェーズの PR #26）、保存したコンパイラは `target/perf/phase3-baseline/tsuzuri-before` です。
8 チケットはどれも起票時の `f8dc655` に対して書かれています。着手前に現行のコードと実測で照合し、食い違いを各チケットの
「着手時の再検討（2026-10-16）」に記録して、次のとおり方針を改めました。

- 第2フェーズ（PB01・PB02・PR01・PM06・PM07・PR04・PR05）と A17 は実装済みです。旧コードの行番号、未実装を前提とした停止条件、
  PM06・PM07・PR01 より前の測定値は使わず、現行の型・ABI・配布形式・生成 IR を基準にします。
- 効果が測れない最適化は既定にしません。テスト済みの opt-in として出荷するか、結果を記録して段を取り下げます。
  実装済みの経路と計画、共有機での参考値と静かな機械での正式値を区別します。

- **PB03**（実装済み）: PB01 の runtime object の事前ビルド・cache で、C runtime の並行 compile（D2）の対象は cold・`--no-cache`・
  常に直接 compile の `threads.c`・`wasi.c`・`stack.c`（`-g`）に縮んだため、これらを `compile_runtime_object` の cache に載せました。
  並行 compile は、cold の build だけの上限が 35〜259 ms で、`compile_runtime_object` を計画・実行・保存に分ける約 400 行の変更が要るため、実施せず数値を記録しました
  （並行する tool は 1 つの `tool.clang` 区間として計上する規約と、`tests/time_passes.rs` の「段の和 ≤ total」は保ったままです）。
  到達関数の剪定（D1）は `emit_native_build` の native 実行ファイル（`Entry::Console`）だけで、`--emit llvm|object|wasm|shared` の出力は変えません
  （W2 の `-O0` の CPU 時間が 8,567 → 2,966 ms、`-O3` が 9,340 → 6,022 ms の参考値）。PB03 の範囲外で見つけた、配布物の同梱 resource を毎ビルド全件ハッシュする費用
  （約 19,600 file・759 MB で、`cache` 段が 40〜51 s の壁時計）は、`src/bundle_identity.rs` で一度だけ計算して stat の署名の背後に memo する形にし、
  cache の鍵は従来と byte 同一にしました（85〜170 ms）。Homebrew の `wasm-ld`（`lld` への symlink）で `--version` が失敗し、wasm の whole-build cache が無効になる問題も直しました。
  リンカー（D6）は配布物の `tsuzuri-clang` が全 OS で zig 内蔵 LLD を使い、macOS では ld64.lld が Apple ld より遅いため、明示的な opt-in `TSUZURI_LINKER=lld` だけです
  （未設定は現行。見つからなければ `E2002`、不正値と Windows は `E2000` で、黙って戻しません）。bitcode の受け渡し（D7）は 1〜2% で採用せず、
  `wasm` の剪定（D9）は出力が byte 同一で採用せず、D8 は 2% 未満で記録だけです。
- **PM05**（実装済み。native の `small` は opt-in）: Phase 1 は WASM の heap（`heap-wasm.ll`・`heap-wasm64.ll`・`heap-wasm-threads.ll`）を 1a（wasm32 と threads）・
  1b（wasm64）・1c（末尾ブロックの in-place 伸長と `memory.copy`）で作り直し、boundary tag・32 本の容量別リスト・即時の結合・末尾の返却を入れました。
  F11 の上限の 3 行と F13 の関数名の置換、`size 0` の容量、threads の OOM trap の種別（`.unlocked` の誤分類）は保ち、後者は直しました。
  ヘッダーが残るため Phase 1 はメモリ量を減らしません。成果は確保・解放の O(1) 化と即時の結合で、ランダムな置換の負荷は共有機の参考値で 0.13〜0.18 倍の時間です。
  heap 単体は 1,819 → 3,699 bytes に増えます。ヘッダーのない小さい確保は別施策（PM05b）として記録しました。
  Phase 2 の native `--allocator small` は C（`src/runtime/heap-small.c`）から `generate_heap.py` で IR を生成して実装し、既定は変えません
  （wasm・`--freestanding`・`--trap-mode return` との併用は `E2000`）。Phase 3 の既定の切り替え（D10）は、複数 OS での測定・sanitizer・全 suite の通過が揃わず
  （Linux の `record_sort` が `small` で 1.75〜2.3 倍遅い、専用機での 2 OS 以上の測定がない）、満たしていない gate と根拠を `docs/benchmarks.md` に記録して opt-in のままにしました。
- **PR02**（実装済み）: F12 の `RangeFacts` は配列の添字専用の表で、区間の仕組みはなかったため、Phase 2 は整数の区間の解析器（`src/interval.rs`・`src/ranges_intervals.rs`）の新設になりました。
  整数の `+ - *` は言語定義で折り返すため、`nsw`／`nuw` は「その命令でその旗の overflow が起きない」証明のある箇所だけに付けます。
  LLVM の IndVarSimplify が同じ旗を自力で付けるので、先に生成コードで証拠を取り（Gate A）、12 の corpus のうち 8 は asm が同一、残りも 1〜8 命令の差で
  ベクトル化と境界検査は変わりませんでした。そのため旗は既定で出さず（`off`）、`TSUZURI_RANGE_FLAGS=proven` と、旗の代わりに `with.overflow` の trap を出す
  テスト専用の `audit` を opt-in として出荷し、全 suite を audit で通しています。演算子形と `Add.add` 形が別の経路になっていた点（`$intrinsic` の呼び出し）は
  旗と独立の欠陥なので、同じチケットで揃え、これは既定で有効です。
- **PR06**（実装済み）: 起票は F10（Channel・Mutex・`Task.scope`）と E14（trap 境界）より前で、D7（`remaining` を消して `helpers` を足す）と
  「解錠してから signal し、その後に claim する」順は F10 のデッドロック検出と white-box テストを壊すため採りませんでした。
  代わりに group ごとの atomic な `next`（claim）、不変の `length`、参加者ごとにまとめて 1 回だけ減らす `remaining`、
  mutex の下の CAS による失敗・trap の停止、release と `busy`／`idle` の更新を同じ critical section に入れる変更（F10 に既にあった、
  group の終わり直後に単一 host の 2 段 pipeline を誤ってデッドロックと判定する競合の修正を含む）で、既存のプール試験を変えずに通しました。deque は使っていません。
  起こす worker は、全員への broadcast をやめ、submit で 1 本、join した worker が最大 2 本ずつ起こす形です。spin は測定のうえ不採用で、既定は 0 のままです。
  WASM threads の pool は 28 byte の `ThreadState`・import・poison bit の規約を保ち、lock-free の claim とまとめた release、長さ 1 の group の inline 実行にしました。
  lock 回数は 257 要素の group で 259／515 回から `2 + (N-1)` 回以下になり、C の試験で assert しています。1 ms 休んだ後の起床は共有機の参考値で 0.17〜0.47 倍です。
  `cpp/task_parallel`（0.768）は 2026-10-13 の集計で 0.94 に更新済みで、Phase 1 では動かない形（16 件 × 約 79 µs）なので、この種目の改善は主張しません（Node 24 での前後測定は未実施）。
- **PM01**（実装済み。Phase 3b は実施せず）: union の tag を読み書きする箇所は起票の 3 か所ではなく 10 か所以上あり（`match_expression` の `load i32`、`case_switch`、
  手書き IR の `Parse.parse`・`Utf8Char.of_u32`、`static_constant`、Async、`Seq.next`、`parallel_result_tasks`）、大きさのモデルも 4 つではなく 6 つでした
  （`Dyn.of` の確保サイズと PR01 の `dereferenceable` の下限を含む）。そこで、先に tag・フィールドの全経路を helper に通す IR 同一の整理
  （`src/llvm_layout.rs`）を行い、その後に tag の幅（`i8`／`i16`／`i32`）、General の領域（`unit = min(最大アラインメント, 16)`、
  B07 の Drop 共用体は `units 0`）、niche の順に切り替えました。niche は `Seq.next` の `zeroinitializer` による空値を明示構築に直してから入れ、
  G16 のデバッガ契約（`$tag`・LLDB・natvis）を保つため DWARF の `$niche` と formatter を入れました。単一ポインターの niche（null）は native だけで、
  wasm32／wasm64 は `--stack-first` でアドレス 0 が有効なため使いません。レコードの並べ替え（Phase 3a）は `record_slots`／`field_slot` を通し、
  `layout_bound` の下限も物理順にしています。結果は `Color` 4→1、`Maybe<bool>` 8→2、`Small` 32→2、`Maybe<string>` 24→16、`Result<i64, string>`・`Shape` 32→24、
  `Mixed` 32→24、`Tagged` 24→16、`Maybe<ref Point>` 16→8（native）で、配列の要素の合計は 188→109 MB、RSS は共有機の目安で 165.9→110.9 MB です。
  `Maybe<i64>`・`Result` の機械語と時間、コンパイル時間は変わりません。タプルの並べ替え（Phase 3b）は、`Mutex` の cell（`(i32u * T)`。offset 0 を C／LL の runtime が lock word として読む）と、
  添字を手書きする約 10 の builtin に衝突するため実施せず、サイズの表と前提を記録しました。`Dyn.of` と vtable の確保サイズはモデルでなく `sizeof` の定数式です。
  E1010 の見積もりと `stack_size` は保守的な上限のままで、「実際の大きさ ≤ モデル」をテストで固定しています。
- **PR03**（実装済み）: 残る問題は、`ce_std_option`・`ce_std_option_owned` に inline 後も残る union の `phi` と `switch`（K1）だけでした。
  residual な利用者呼び出し（K2）と間接呼び出し（K3）は `-O3` の 10 組で出ず、F3（`inlinehint`）は不要でした。起票の F1（全 exit を return slot にする）は
  `Maybe` を返す相互末尾再帰の末尾呼び出しを壊し（`parity_deep(1e8)` が `-O2`／`-O3` で segfault）、1 exit の関数の `memory(none)` も失わせるため採らず、
  循環しうる呼び出しへ転送する exit がない関数で、exit が 2 つ以上・領域が 1 KiB 以下・再帰でも `Enum` でもない union の戻り値だけを
  1 つの slot にまとめる後処理（`src/llvm_return_slot.rs`）を実装しました。`ce_std_option` は `direct` と同じ形（IR 35→22 行、arm64 34→24 命令）になりました。
  特殊化の worker 予算（1,024）は、使い切ったときだけ参照順の depth-first で再生成し（300 連鎖で間接呼び出し 300→0）、予算内のプログラムの出力は変わりません。
  型付き IR での展開（Phase 3、D3）は、`-O3` に差が残らず、`-O0` に残る差（`__text` 3.0 倍、実行 4.3 倍、Clang の compile 3.2 倍）も
  worker の `alwaysinline` では埋まらなかったため、証拠を記録して実施しません（再開の条件は `docs/benchmarks.md`）。
- **PB04**（実装済み）: parse だけの Phase 1 は 1,000 module の `check` の 9.6% で単独の効果が小さく、並列化の本体は所有権（16.9%）・本体検査（13.6%）・
  finish（7.8%）でした。`Send`／`Sync` の障害は 2 つ（`recursive.rs` の `Cache` と `intern.rs` の `Rc<str>`）で、新 crate も `unsafe` も使っていません。
  `src/parallel.rs` の `ordered_for_each`（8 MiB の worker、項目順に結果を渡す）で、所有権 → finish → 本体 → frontend cache の `&self` lookup／`&mut self` commit 分割 → parse の順に
  並列化しました。既定は CLI だけ自動（`min(コア数, 8)`）で、library・LSP・REPL・`publish` は 1、`TSUZURI_THREADS=1` が従来の経路、不正値は `E2000` です。
  診断・IR・pack の byte は thread 数で変わらず、thread 数はキャッシュの鍵に入りません。共有機での参考値は、1,000 module の `check` が 1.39〜1.46 倍、
  hello が 1.48 倍、parse が 4.0 倍で、CPU 時間は 37〜49% 増えます。Linux と Windows の scale は未測定で、G1 は期待値で CI の閾値ではありません。
- **PM08**（実装済み）: PB01 の Phase 3 がリンク時の dead strip を実装済みで、D1 は取り下げでした。hello（`-O3`）は 67,256 bytes ではなく 50,664 bytes（cache あり）、
  wasm の hello は 59 bytes ではなく 35,714 bytes（`IO.writeln` を使うため）で、整数を表示するプログラムの `__text` の約 80% は
  `tz_soft_format` と PR04 の表でした。主な成果は D2（整数の表示・書式指定・`Parse` を手書き IR の `src/runtime/integer.ll` に分け、`numeric.ll` に依存させない変更）で、
  native の hello は 50,664 → 33,896 bytes（`__text` 13,304 → 2,724）、wasm の hello は 35,714 → 6,833 bytes（`-Oz` 3,905）になりました。これは第3フェーズの統合後の値で、PM08 の branch 単体では `__text` 2,604、wasm の hello は 6,357 bytes（`-Oz` 2,587、`-Oz --wasm-opt` 2,156）でした。差は PM05 の WASM ヒープと、統合時の `integer.ll` の 2 つの変更（128 bit の除算をやめた: Windows の x86-64 で桁が壊れたため。`digits` を 2 桁ずつにした: `format_parse` が 10〜18% 遅くなったため）です。
  `-Os`／`-Oz` は build・run だけ（既定の `-O3` は変えず、`test`・`bench` は `E2000`）、`--strip` は opt-in、`wasm-opt` は明示的な `--wasm-opt`（`TSUZURI_WASM_OPT`）だけで、
  自動検出も同梱もせず、使えなければ `E2002` です。embedded 経路（`--no-cache`・`--trap-info`・`-g`）にもリンク時 GC を入れました。
  `numeric.c`・`numeric.ll`・`math.ll`・`numeric_tables.h` は変更せず、`integer.ll` は独立した Python の参照（format 47,029・spec 15,200・parse 71,235 件）と照合しています。
  サイズは利用者が得る cache あり既定を主とし、`--no-cache` は別に表示します。float・decimal の `tz_soft_format` の分割は実施していません。
- 8 チケットは別々の worktree で並行して開発し、重なる箇所の順に統合します。`src/driver.rs` を触る PB03 → PM08 → PB04、runtime の PR06・PM05、
  `src/llvm.rs` の PM01 → PR03 → PR02 の順で、統合のたびに生成 IR の差分（既定の出力が変わらないこと）と全 suite を再確認します。
  共有機で並行して進めるため、時間の測定は排他的な窓で行い、負荷を記録します。各チケットの時間の数値は参考値で、
  静かな機械での正式な前後比較は統合後にまとめて記録します（共有 CI に速度の合否閾値は置きません）。

### 第2フェーズ7件の実装方針（2026-10-14）

PB01・PB02・PR01・PM06・PM07・PR04・PR05 は、全フェーズの実装と判断を許可した依頼に基づいて進めます。
起票時の Phase 1 限定と承認待ちの注記は今回の依頼には適用せず、意味の保持と検証の条件は維持します。
変更前の基準は `a621fada`、保存したコンパイラは `target/perf/phase2-baseline/tsuzuri-before` です。

- PX01〜PX03、F08・F10、C08、A13・A15・A16、B07、G14・G17 は実装済みです。旧コードの行番号や
  未実装を前提とする停止条件ではなく、現行の型・ABI・配布形式を基準にします。
- PR01 は `Type::is_frozen` で凍結を証明し、opaque std・共有可変状態・隠れた環境を不変と推測しません。
  値渡しの slice 記述子に pointer 属性を付けず、alias metadata と TBAA は確定した scalar の由来に限定します。
  byte・aggregate／union payload・未知の pointer 由来に型名だけで metadata を付けず、trap・分岐・反復・未知呼出しの memory effects は推測しません。
- PB02 は本体・Local の所有権移動と子列の確保省略を先に行い、型述語に private TypeId／hash-consed Vec arena を実装します。
  公開 AST・Type・診断順と資源上限を保ち、全面 AST arena 移行や並列化へ範囲を広げません。
- PM07 の旧 Phase 2 は A17 に置き換わっています。古い所有権検査の `live` 集合を渡す方式を復活させず、
  型付き IR の最終使用解析と、所有する match 対象の束縛の移動を同じ実装・複製一覧へ接続します。
- PM06 と PM07 は同じ連結・frame 経路を使うため、frame を持つ左辺には `realloc` を使いません。
  小さな連結・局所環境をスタックへ置く場合も、移送・解放・再帰と Task の制限を保ちます。
- PB01 は現在の Windows と cross target も壊さず、配布 object とローカル cache の鍵に実際の runtime 内容、
  Clang／Zig・配布 resource、target、CPU、最適化・計装・environment を含めます。
  runtime identity はコンパイラ実行ファイル自体に依存させず、`--no-cache` と自己完結した IR 出力は維持します。
- PR04 は既存の数値表示・解析の文字列とビットを維持し、表は整数演算で生成します。PR05 は既定の WASM を
  scalar のまま保ち、SIMD と CPU 多版化を能力確認・境界検査・移植可能な fallback と共に検証します。
- 測定は同時のビルド・テストと分離し、利用できる実機の結果だけを報告します。長期の数値目標と、
  完成した実装・確認できた効果は区別します。

### PX01・PX03・PX02 の実装方針（2026-10-13）

今回の実装は PX01 → PX03 → PX02 の順に、各チケットの全実装フェーズを対象にします。
Phase 1 だけに限定する起票時の注記より、全フェーズの実装と判断を許可した依頼を優先します。
Go・Zig は計測用のローカルなツールとして扱い、既定の名前が見つからない場合は理由付きで skip、
`TSUZURI_GO`・`TSUZURI_ZIG` に明示した実行ファイルが使えない場合はエラーにします。

着手時の `dadc6d8b` と起票時の仕様の差は、次のように扱います。

- G17 の frontend cache は実装済みです。初回の `check` は `TSUZURI_CACHE_DIR=` で両方の cache を無効にし、
  再ビルド・編集後の計測だけ専用の一時 cache を使います。`parse` は cache からの構文木の復号も含み、
  `cache` は frontend cache の準備・保存と whole-build cache の操作を合算します。段は入れ子にしません。
- Apple のリンカーは、変更前のコンパイラでも Mach-O 実行ファイルの `LC_UUID` と、それに依存する署名を
  毎回変えます。既定の成果物を変えないため、この 2 領域だけを除いた SHA-256 で実行ファイルの決定性を検査します。
  コード・データ・その他のメタデータと成果物サイズは照合対象のままです。IR・header・object・WASM は byte 単位で照合します。
- control は `array_index_sum` を含む 16 種目です。既存種目を消さず、件数の検査は現行の種目表に合わせます。
  C#・JavaScript に欠けていた同種目の参照も補い、定数長の追加後は統合 runner が 38 種目になります。
- 合成プロジェクトの `main :: unit -> i32` は現行の IO の記法で `let! line = IO.readln ()` とします。
  通常の `let` は IO の値を実行しないため、起票時の略記をそのまま生成コードには使いません。
- PX03 Phase 2 は C++ と Rust の single／workspace も含めます。Zig の最適化版は安全検査を保つ
  ReleaseSafe とし、実際のコマンド・ツールの版・Go の環境は補助 manifest に記録します。
  C／C++ の高速な連続編集には GNU make の `--what-if=<変更ファイル>` を使い、最終実行ファイルだけを
  計測前に削除して必ず再リンクします。秒単位の mtime による誤った変更なしビルド・再リンクの省略を防ぎ、
  変更していないソースと object は保持します。
- 現行の LLVM 21（Apple 21.0.0 と upstream 21.1.8 の両方）では、合成 1,000 module の WASM `-O3` が
  10 分の単一プロセス予算を超えます。最適化 pass の sampling と before の出力を残し、これを高速化とは扱いません。
  標準の本計測はその 1 組だけ理由付きで除外し、WASM `-O3` は 200 module と実プロジェクトで測ります。
  `--large-wasm` を明示すれば元の全組を要求でき、timeout はエラーです。native 1,000 module と WASM `-O0` は
  標準の検査・計測に残します。意味や LLVM の最適化指定を変えて通すことはしません。
- 1,000 module の native `-O0` では、変更前から Apple のリンカーが memcpy／bzero などの import stub の
  順序を変え、呼び出しのアドレスと実行ファイルの fingerprint が 2 通りになります。同じ symbol への呼び出し、
  参照値、サイズは一致します。コードの byte を追加で正規化して隠さず、この既存の変動を理由付きの warning と
  補助 manifest の fingerprint 列に残します。IR／WASM と、それ以外の組の厳密な比較は維持します。
- C09・C10・C11・D08 は実装済みですが、PX02 の比較条件は変えません。Map／Set は整列配列、
  spectral norm は規定の逐次加算を用い、追加の HashMap・Arena・JSON 種目は今回の対象外です。
- 旧 `_docs/tools/command-line.md` の更新先は、現在の tsuzuri-docs の
  [docs/compiler/options.md](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/compiler/options.md) と
  [docs/compiler/cli.md](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/compiler/cli.md) です。
- データの外部保管先や専用 Linux 実機を新たに契約・調達しません。実装の移植性検査と、実際に利用できる
  macOS 実機の測定を分け、未実測のホストの性能を主張しません。生データは引き続き `target/perf/` に保存します。

| フェーズ | 目的 | チケット（推奨順） |
| --- | --- | --- |
| 1. 計測 | 同じ条件で差を測れる状態にする | PX01 → PX03、PX02 |
| 2. 即効性の高い改善 | 計測で判明した大きな無駄を除く | PB01、PB02、PR01、PM06、PM07、PR04、PR05 |
| 3. 表現と実行基盤 | 値の表現・確保・並列実行を改善する | PM01、PM05、PR03、PB03、PB04、PR06、PM08、PR02 |
| 4. 大型の施策 | 既定の表現や生成方式を変える | PB05、PB06、PM02、PM03、PM04、PR07、PR08 |
| 5. 長期 | 研究開発を伴う施策（2026-10-20 に全フェーズを実装。PB07 の分割は opt-in） | PB07、PM09 |
| 6. デバッグ再ビルド・リリースビルド律速の解消（2026-11-30 追加） | 無変更時の即時ヒット、大規模時の WASM `-O3` 爆発・単一 IR `-O3` 直列最適化・フロントエンド／`emit` 全体再実行の解消、パッケージ・OS 別パリティの確立 | ① 即効・承認不要基盤: PB18 → PB17、PB19、PB14、PB09、PB10、PB22 → ② テスト・単発・リリース並列化: PB12、PB21、PB15、PB13、PB23 → ③ 大型基盤・OS 横断・配布最適化: PB24、PB16、PB11、PB20、PB25、PB26（PB23 の後続）、PB27・PB28（PB20 の後続） |

## 依存関係図

```mermaid
graph LR
  PX01 --> PX02
  PX01 --> PX03
  PX03 --> PB01
  PX03 --> PB02
  PX03 --> PB03
  PB02 --> PB04
  PB01 --> PB05
  PB02 --> PB05
  PB02 --> PB06
  PB06 --> PB07
  G17 --> PB07
  PB05 --> PB09
  PB07 --> PB09
  PB04 --> PB10
  PB07 --> PB10
  G17 --> PB11
  PB06 --> PB11
  PB08 --> PB11
  PB01 --> PB12
  PB05 --> PB12
  PB07 --> PB12
  PB09 -.-> PB12
  PB07 --> PB13
  PR08 --> PB13
  PB10 -.-> PB13
  PX03 --> PB14
  PB03 --> PB14
  PB13 -.-> PB14
  PM02 --> PB15
  PB07 --> PB15
  PM08 --> PB15
  PB05 --> PB16
  PM06 --> PB16
  PM09 --> PB16
  G11 --> PB17
  G17 --> PB17
  PB03 --> PB17
  PB18 -.-> PB17
  G11 --> PB18
  PB03 --> PB18
  PB06 --> PB18
  PB04 --> PB19
  PB06 --> PB19
  E04 --> PB20
  G17 --> PB20
  PB07 --> PB20
  PB11 -.-> PB20
  PB02 --> PB21
  PB04 --> PB21
  PB06 --> PB21
  PB03 --> PB22
  PB10 -.-> PB22
  G16 --> PB23
  PB07 --> PB23
  PB05 --> PB24
  PB06 --> PB24
  PB07 --> PB24
  PB09 -.-> PB24
  PX03 --> PB25
  PB23 --> PB26
  G16 --> PB26
  PB20 --> PB27
  G27 --> PB27
  PB11 --> PB27
  PB20 --> PB28
  PB27 --> PB29
  PB20 --> PB29
  G27 --> PB29
  PB11 --> PB29
  PB15 --> PB30
  PB22 --> PB30
  PB26 --> PB31
  G62 --> PB31
  PB30 --> PB32
  PB28 --> PB32
  PB27 --> PB34
  PB28 --> PB34
  PB29 --> PB34
  PB03 --> PB28
  PB07 --> PB28
  PB12 --> PB26
  PB05 --> PB25
  PB01 --> PM08
  PB01 -.-> PR07
  PB01 -.-> PR08
  PX01 --> PR01 --> PR02
  F12 -.-> PR02
  PX01 --> PR03
  PX01 --> PR04
  PX01 --> PR05
  F08 -.-> PR05
  PR05 --> PM03
  PX01 --> PR06
  PX01 --> PM01
  PX01 --> PM02
  PX01 --> PM04
  PX01 --> PM05
  F13 -.-> PM05
  PX01 --> PM06
  PX01 --> PM07
  PX01 --> PM09
  PM07 --> PM10
  A17 --> PM10
```

### 第6フェーズ（Wave 0〜3）の依存関係

親チケット（PWnn）とその子チケット、子チケットの依存（完了済みのチケットを含む）です。点線は弱い依存（Wave の中の順序）です。

```mermaid
graph LR
  subgraph W0["Wave 0"]
    PX05
    PX06
    PR47
    GA14
    GA20
    GA21
    GA22
    GA23
    GA24
    PW00
  end
  subgraph W1["Wave 1"]
    PB46
    PM22
    PR49
    PM23
    PB51
    GA15
    GA16
    GA17
    GA18
    GA19
    PW01
  end
  subgraph W2["Wave 2"]
    PB47
    PM24
    PM25
    PR50
    PW02
  end
  subgraph W3["Wave 3"]
    PB48
    PB49
    PB50
    PM26
    PM27
    PR51
    PR52
    PR53
    PR54
    PW03
  end
  PX01 --> PX05
  PX03 --> PX05
  GA14 -.-> PX05
  PX01 --> PX06
  PX05 --> PX06
  D16 --> PR47
  KS04 --> GA20
  KS05 --> GA20
  KS06 --> GA20
  PB43 --> GA21
  KS03 --> GA22
  KS04 --> GA22
  KS05 --> GA22
  KS06 --> GA22
  E08 --> GA23
  E27 --> GA23
  G74 --> GA24
  PX05 --> PW00
  PX06 --> PW00
  PR47 --> PW00
  GA14 --> PW00
  GA20 --> PW00
  GA21 --> PW00
  GA22 --> PW00
  GA23 --> PW00
  GA24 --> PW00
  PW00 --> PB46
  PX05 --> PB46
  A45 --> PB46
  PR13 --> PB46
  PW00 --> PM22
  PM17 --> PM22
  PM23 -.-> PM22
  PW00 --> PR49
  PB36 --> PR49
  PW00 --> PM23
  E08 --> PM23
  GA23 --> PM23
  PW00 --> PB51
  PB07 --> PB51
  PB38 --> PB51
  GA18 -.-> PB51
  PW00 --> GA15
  PW00 --> GA16
  PW00 --> GA17
  PW00 --> GA18
  PW00 --> GA19
  PW00 --> PW01
  PB46 --> PW01
  PM22 --> PW01
  PR49 --> PW01
  PM23 --> PW01
  PB51 --> PW01
  GA15 --> PW01
  GA16 --> PW01
  GA17 --> PW01
  GA18 --> PW01
  GA19 --> PW01
  PW01 --> PB47
  PX05 --> PB47
  PB51 --> PB47
  PB01 --> PB47
  PW01 --> PM24
  PM17 --> PM24
  PW01 --> PM25
  PR04 --> PM25
  D07 --> PM25
  PW01 --> PR50
  PR47 --> PR50
  D16 --> PR50
  PM25 -.-> PR50
  PW01 --> PW02
  PB47 --> PW02
  PM24 --> PW02
  PM25 --> PW02
  PR50 --> PW02
  PW02 --> PB48
  PX05 --> PB48
  PB01 --> PB48
  PB43 --> PB48
  PB49 -.-> PB48
  PW02 --> PB49
  PB46 --> PB49
  PX05 --> PB49
  PB43 --> PB49
  PB37 --> PB49
  PW02 --> PB50
  PX05 --> PB50
  PB13 --> PB50
  PB20 --> PB50
  PB49 -.-> PB50
  PB48 -.-> PB50
  PW02 --> PM26
  PM24 --> PM26
  PW02 --> PM27
  PM23 --> PM27
  PM15 --> PM27
  PW02 --> PR51
  PR49 --> PR51
  NC13 --> PR51
  PW02 --> PR52
  PR43 --> PR52
  PW02 --> PR53
  A14 --> PR53
  PR52 -.-> PR53
  PW02 --> PR54
  PR38 --> PR54
  PR45 --> PR54
  PW02 --> PW03
  PB48 --> PW03
  PB49 --> PW03
  PB50 --> PW03
  PM26 --> PW03
  PM27 --> PW03
  PR51 --> PW03
  PR52 --> PW03
  PR53 --> PW03
  PR54 --> PW03
```

## 運用ルール

- 着手時に状態を `doing`、完了時に `done` にし、`done` のチケットは `git mv` で `_completed/` へ移してリンクを更新する。
- 利用者から見える振る舞いや、言語リファレンスに書いた性能特性（計算量、SIMD・並列・GPU の対応、ビルドの速さなど）を変えたら、同じ PR で
  `_tsuzuri/language-reference/` の関連ページを最新にする（[GUIDE §8](../_features/GUIDE.md#8-ドキュメント更新規約)）。
- 計測結果は、日付・計測機・コミット・コンパイラの版・生データの保存先とともに [docs/benchmarks.md](../docs/benchmarks.md) に記録する。
- before／after は PX01 形式で `target/perf/<ID>-before`・`<ID>-after` に保存し、
  `node benchmarks/metrics.mjs report <after> --baseline <before>` の表を完了報告に添える。
  quick の測定は公開せず、比較の判定を CI の合否に使わない。
- 高速化の効果が計測で確認できない場合は、既定の経路にせず、チケットに結果を記録して判断を仰ぐ。
- 言語仕様・内部表現・既定の出力を変える施策は、チケットの「決定事項」で `要承認` とし、承認を得てから実装する。

## 実装担当者へ

各チケットは 2026-09-29 に HEAD `f8dc655` で、小さいモデルでも設計判断なしに実装できる粒度まで詳細化しています（コードの参照は grep で確認済み、
手順ごとに確認コマンド付き）。着手の前に [_features/GUIDE.md](../_features/GUIDE.md) の §0・§1・§3.1・§11.1・§13・§14 を読んでください。
共通の計測手順は GUIDE §14、結果の形式は PX01、ビルド時間の計測は PX03 にあります。
チケット内の `_docs/...` のパスは旧構成です。GUIDE §8.1 の表で `_tsuzuri/language-reference/` のページに読み替えてください。

承認が必要な決定（承認までは該当する Phase／段に着手しない）:

| チケット | 要承認の決定 |
| --- | --- |
| PX01 | D3（生データの長期保管）、D8（専用 Linux 計測機）。ソフトウェアの全フェーズとは別の運用・調達 |
| PR03 | D3（Phase 3 の型付き IR での展開） |
| PR04 | D4（表の追加による約 20 KB の増加） |
| PR05 | D7（Phase 2） |
| PR06 | なし（D1・D4・D7 は起票時の案を置き換える既定案。見直し提案を確認する） |
| PM01 | D1・D2（Phase 1）、D5（Phase 2）、D7（Phase 3a）、D10（Phase 3b） |
| PM02 | D1（関数値の表現） |
| PM03 | D1（チケット全体） |
| PM04 | D1（チケット全体） |
| PM05 | D2（Phase 2）、D10（Phase 3: 既定の切り替え） |
| PM06 | D1（確保失敗・スタック枯渇の文言） |
| PM08 | D8（`wasm-opt`） |
| PM09 | D1（末尾呼び出しの保証）、D6（`--wasm-feature tail-call`） |
| PB01 | D9（Phase 2）、D10（Phase 3） |
| PB02 | D9（Phase 2） |
| PB03 | D6（Linux の既定リンカー）、D7（bitcode の受け渡し） |
| PB04 | D8（Phase 2） |
| PB05 | D1・D2・D3（チケット全体。D12 の既定のバックエンドの変更は本チケットでは行わない） |
| PB06 | D2（Phase 2: 常駐サーバー） |
| PB07 | D1（既定の codegen unit 分割）、D10（Phase 2） |
| PB08 | なし（D7（Phase 2: 言語サーバーも名前を書いた opt-in の std だけを読む。D-40 の変更）は 2026-11-19 に承認済み。Phase 1 の計測で目標に届かないときだけ行うという条件は、2026-11-20 の利用者の指示で外れた） |
| PB09 | Phase 1 はなし。D4（Phase 2: `--backend fast` 時の `TSUZURI_CODEGEN_UNITS` 未設定の既定を `auto` に切り替えるか） |
| PB10・PB11・PB12・PB14 | なし（意味論・公開仕様・既定の単一モジュール出力を変えない） |
| PB13 | D1（CLI `--lto full\|thin` の公開フラグ名）、D5（Phase 2 以降: 大規模時の既定切り替えの可否） |
| PB15 | D1（既定の `-O1`〜`-O3` / `-Os` / `-Oz` における同一本文の生成関数統合による生成 IR の変更） |
| PB16 | なし（D1（既定の生成 LLVM IR における不変・非借用 Copy ローカル変数の直接 SSA 化）は、2026-12-03 の依頼による委任で承認済み） |
| PB17・PB18・PB19・PB21・PB22 | なし（意味論・公開仕様・生成物を変えない内部最適化） |
| PB20 | なし（D1（依存パッケージの要約の形式と、`check` における未参照の依存関数の検査の省略規則）は、2026-12-03 の依頼による委任で承認済み。保存先は `<cache>/frontend/s-<project key>.tzs`） |
| PB23 | なし（D1 は 2026-12-03 の委任による決定で、既定の `.dwarf` を保ち、`build` の opt-in の `--debug-map` を足す案に決定・実装済み） |
| PB24 | Phase 1・2 はなし（Unix で出荷済みの仕様の Windows 展開）。Phase 3 は Windows 実機 CI 検証を条件とする |
| PB25 | なし（Phase 1 は不要。Phase 2 の D2 は 2026-12-05 の委任判断で、主要ワークロード −8.6%〜−11.4%・G49 キャッシュ統合を確認して `vscode.yml` へ導入済み） |
| PB26 | なし（Phase 1 はもともと不要。D2（Phase 3: `run -g` の `dsymutil` をトラップ時まで遅延）は委任による決定で採用・実装済み。D1（Phase 2: `test --index N -g -o` の `--debug-map`）は委任による決定で見送り） |
| PB27 | なし（Phase 1・3・4 はもともと不要。Phase 2 の D1（言語サーバーが依存パッケージの参照されない関数の検査を省く）は、2026-12-04 に利用者が承認済みで、その実装は PB29 の Phase 3 に移した） |
| PB28 | なし（D1（Phase 1: 既定の生成 LLVM IR における到達関数ベースの生成シンボル連番正規化と到達関数・残存宣言ベースの名前付き型出力順）は 2026-12-06 の自律設計判断で採用・実装済み） |
| PB29 | Phase 1・2・4 はなし。Phase 3 は PB27 の D1（承認済み）の範囲。Phase 2 で効果の根拠の選び方（知識グラフの出力）を変える場合は D-60 の改訂として諮る |
| PB30 | なし（出力の IR を変えない内部最適化） |
| PB31 | 承認済み（PB26 の D1。2026-12-05 に利用者が承認） |
| PB32 | なし（出力の IR を変えない内部最適化） |
| PB34 | なし（出力を変えない、frontend cache の知識グラフの行の記録の持ち方の変更） |
| PR01・PR02・PR07・PR08・PM07 | なし |
| PM10 | なし（D1・D3〜D7 は 2026-11-25 に [GUIDE D-66](../_features/GUIDE.md#d-66-自然な添字範囲演算子d-65-の改訂a37nc16nc20) の委任で決定。D2 は既定案） |
| PM25 | D1: 書式指定のために `numeric` へ関数を足すのは D07 の範囲で要承認。`_perfs/README.md` の「`_features` との関係」の表の D07 の行。Phase 2 の入口を PM13 の監査済みの表へ登録する D5 も、別に要承認。D5 は着手条件ではなく、承認がなければ登録だけをしない |
| PR50 | D1: 高速経路の判定条件の変更と、文書化された半幅閾値の記述の改訂。D16 の「観測できる差を出さない」不変条件（オーバーフローの有無を含む）を再検証する |
| PB48 | D1: 埋め込みの経路の IR と、残る関数の機械語（インライン化の文脈が変わる。`decimal_scaled` 228 → 454 命令）と、ランタイムキャッシュの単位名とキーの契約が変わる。事前ビルドのマニフェストは D4 の既定案では変えない（族のオブジェクトを事前ビルドする場合は改めて承認を得る）。Phase 1 は承認不要 |
| PB49 | D1: 自動 ThinLTO と明示の `--lto thin` の既定の分割を変える。ThinLTO を使うかの判定と LTO の方式は変えない（D2・対象外）。PB07 の D1・PB37 の D2 の前例と、PB13 の実行性能ゲート。Phase 1 の再計測・判定・試作は承認不要 |
| PB50 | D1: 分割の規則はキャッシュの状態によらず常に同じにするので、キャッシュのないコールドのビルドも含めて既定の出力が変わる。unit のキーの数が増える（キャッシュキーの契約）。PB13 の実行性能ゲート（S2）とコールドのビルドの非退行（S3）が条件。Phase 1 の比較ベンチマークと内訳は承認不要 |
| PM26 | D1: 書き出しだけの WebAssembly モジュールから、公開 ABI（`docs/stability.md:15`）の `tsuzuri_alloc`・`tsuzuri_free` のエクスポートを外す。生成する JS バインディングは `tsuzuri_io` を import するモジュールを受け付けないので影響しないが、利用者が書いたホストが使いうる |
| PM27 | D1: compact 文字列の所有権の規則を std の内部で変える。`File.reads` だけが、読み込んだすべて ASCII のバイト列のバッファを、複写せずにヒープの Latin-1 文字列のバッファとして引き継ぐ。公開 API と `Os.decode` は変えない。承認または委任による決定が記録されるまで着手しない |
| PR51 | なし（既定案。D6・D7 は要承認の別案で、既定案では行わない） |
| PR53 | なし（既定案。D7・D8 は要承認の別案で、既定案では行わない。作り直す unit が増える場合は S5 で判断を仰ぐ） |
| PR54 | D1: オペークな `Map`・`Set` の内部表現（`rest` が空の間の `head` の上限、またはチャンクの構造）を変える。PR45 の停止条件 S2（`MAX_CHUNK = 512` を維持し、`std/Map.tz:84-88` の `chunk_count` の doctest を壊さない）と、`docs/language.md:4287-4288`（章の原稿 `docs/language/05-control-and-expressions.md:930-931`）のチャンクの記述に触れる。Phase 1 の計測と、表現を変えない外側の探索の分岐の除去（D2）は承認不要で、PR38 の Phase 1 の前例に倣う |
| PX07・PR61・PR63・PR64・PR65・PR66 | なし（言語の意味と外部の ABI を変えない内部最適化と計測の追加。判断は各チケットの決定事項に「委任で決定」として記録してある） |
| PR62 | なし（D4: 環境変数 `TSUZURI_DROP_PLAN`（`static`・`off`・`audit`）を足し、ビルドキャッシュのキーに入れる。`TSUZURI_RANGE_FLAGS` の前例にそろえる。委任で決定） |
| PX08・PR70・PR72・PR73 | なし（計測の追加と、言語の意味・外部の ABI・文書に書いた保証を変えない内部最適化。`PR70` は環境変数 `TSUZURI_SIMPLIFY`、`PR73` は `check --report specialization` を足す。判断は各チケットの決定事項に「委任で決定」として記録してある） |
| PR67 | D6（Phase 2）: 既定を `TSUZURI_TAG_FACTS=proven` に切り替える。`docs/language/05-control-and-expressions.md:137` の、網羅性検査を通ったコードにも安全なトラップコードを埋め込むという記述が変わる。Phase 1（仕組みを入れる。既定は今の出力のまま）は承認不要 |
| PR68 | D6（Phase 2）: `Copy` でない要素のリストを `h :: t` で分解する形（今は `E1012`）を受理する。所有権の規則の変更になる。Phase 1（`Copy` の要素のリスト）は承認不要 |
| PR69 | D1（Phase 4）: 関数値を持つ仮引数をそのまま転送する自己末尾呼び出しを、ループにする。D8（Phase 5）: `ref mut T`、部分スライス、`&&`・`\|\|` の右辺の自己末尾呼び出しを、ループにする。どちらも、言語仕様が「通常の呼び出しになる」と書いている形を変え、`Drop` の走る時点が変わる。Phase 1〜3 は承認不要 |
| PR71 | D13（Phase 4）: `Vec.iter` など 8 つの `iter` 関数の戻り値の型を、`Seq` から具体的な反復子の型に変え、`Seq` を状態機械にする。公開 API の変更になる。Phase 1〜3 は承認不要 |
| PR74 | なし（言語の意味論・公開 ABI を変えない内部最適化。`emit_tail` 既存の `&&`/`\|\|` 自己末尾再帰を `Planner::tail` へそろえる） |
| PR75 | なし（言語の意味・公開 API・ABI を変えない内部最適化。`staying_locals_with` のパイプラインの分類を `Call` にそろえる。経路 3 の形の `@no_alloc` の関数は、`docs/language.md` の `alloc` の規則どおり `E1031` になる） |
| PB53・PB54・PR76・PR77・PR78・PR81・PR82・PR83・PR84・PR85・PR86・PR87・PR88・PR90・PR91・PR92・PR94・PR95・PR96・PR97 | なし（言語の意味と公開 ABI を変えない性能の修正） |
| PR79 | 承認済み（2026-12-24、D-75）: D1。`push_n`・`resize`・`extend_within`・`HashMap.reserve_mut` の容量を仕様の規則に合わせ、`reserve` の規則は例外として仕様に書く。使うメモリが減る |
| PR80 | 承認済み（2026-12-24、D-75）: D1。同じ変数への代入の形で値全体の複製をなくし、`O(1)` の記載を残す。`clone`・`of_slice`・`of_array` の記載は `O(n + k)` に直す |
| PR89 | 承認済み（2026-12-24、D-75）: D1。グループの範囲を、スレッドごとの配列ではなく共有する記録に持たせ、一致の範囲だけを読む。仕様の計算量の文を変えずに、実装が守る |
| PR93 | 承認済み（2026-12-24、D-75）: D1。掛け算が減るときだけ、貪欲法の順を最も安い順に置き換え、その規則を仕様に書く。段の計算の無駄な複製を省き、どの形も今より遅くしない |
| PM32 | 承認済み（2026-12-25、D-78）: D1（案 A）。64-bit ターゲットの所有 `utf8string` への 15B インライン SSO と借用境界での無タグ解決を導入（`wasm32` と外部 C ABI は不変） |
| PB55・PB56・PM30・PM31・PM33・PM34・PR98・PR99 | なし（言語の意味・公開 API・外部 ABI を変えない内部最適化） |

第2フェーズの 7 件（PB01・PB02・PR01・PM06・PM07・PR04・PR05）の `要承認` は 2026-10-14 の依頼で、第3フェーズの 8 件
（PM01・PM05・PR03・PB03・PB04・PR06・PM08・PR02）の `要承認` は 2026-10-16 の全フェーズ実装の依頼で、第4フェーズの 7 件
（PB05・PB06・PM02・PM03・PM04・PR07・PR08）の `要承認` は 2026-10-17 の全フェーズ実装の依頼で、第5フェーズの 2 件（PB07・PM09）の `要承認` は 2026-10-20 の全フェーズ実装の依頼で承認済みです。
承認は実装の許可で、測定で効果を確認できない既定の切り替え（PM05 D10 の native 既定、PB03 D6 の既定リンカー、PR02 の旗の既定出力、PB05 D12 の既定のバックエンド、
PM03 の `TSUZURI_STRINGS` の既定など）を行うものではありません。
PB15 の D1 は、2026-12-03 の依頼（全フェーズの実装と設計判断の委任）で承認済みです。
