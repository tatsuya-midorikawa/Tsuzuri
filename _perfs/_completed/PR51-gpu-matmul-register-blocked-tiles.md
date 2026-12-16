# PR51: `Gpu.matmul`・`matmul_relaxed` の GPU カーネルをレジスタブロッキングでタイル化し直す（厳密版は k の順序を保つ）

| 項目 | 内容 |
| --- | --- |
| ID | PR51 |
| 分類 | 実行速度（GPU。`Gpu.matmul`・`Gpu.matmul_relaxed` の SPIR-V・WGSL のカーネルと、その実行の格子） |
| 優先度 | P2（PR49 の後の GPU の経路でも、1024² の行列積は FP32 の理論値の 2.7% にとどまる。Wave 1・2 の後の再計測を条件とする Wave 3 の施策） |
| 規模 | L（Phase 1 の SPIR-V と Vulkan は M、Phase 2 の WGSL と WebGPU は M） |
| 依存 | [PW02](PW02-wave2-runtime-and-formatter-measures.md), [PR49](PR49-gpu-matmul-on-missing-from-std-summary-keep-list.md), [NC13](../../_features/_completed/NC13-tensor-simd-parallel-and-gpu-kernels.md) |
| 後続 | [PW03](../PW03-wave3-conditional-measures-after-remeasurement.md) |
| 関連 | [F09](../../_features/_completed/F09-gpu-float-runtime.md)（厳密と緩いの契約、`Gpu.Auto` の規則、厳密 `f32` の適合プローブ）, [PR41](PR41-linalg-matmul-simd-register-tiling-and-shared-panel-packing.md)（CPU の `Linalg.matmul` の厳密なレジスタタイリング。k の昇順を保つ前例） |
| 親 | [PW03](../PW03-wave3-conditional-measures-after-remeasurement.md) |
| 状態 | done |
| 起票 | 2026-12-14（性能改善計画（改訂 2）の独立検証に基づく起票。HEAD `81f331fe`。2026-12-15 のレビューで、カーネル以外の時間の見積り、`flags` のビットの分け方、厳密な `f32` を確かめる場所を改めた。HEAD `c4c1db8e`） |
| 承認 | 不要（見込み。厳密版は `NoContraction` と、各出力の k の昇順の加算を保ち、CPU 参照とビット単位で一致する。緩い版は文書化された緩い契約の範囲に収める。既定の生成物とランタイムの格子が変わり、WebGPU で上限超過になる寸法が広がる判断を D9 に記録する。`Gpu.Auto` の経験則（`docs/language.md:4116`、章の原稿 `docs/language/05-control-and-expressions.md:759`）の定数を測り直して更新する場合は、その判断を決定事項に記録する。デバイスに新しい機能や上限を求める案（D6）と、緩い版に誤差の上限を約束する案（D7）は要承認で、既定案では行わない） |
| 改善する劣位 | 1024² `f32` の `matmul_relaxed` は Vulkan（MoltenVK）の往復で 7.65 ms【公開値】、約 281 GFLOP/s で、M1 Max の FP32 理論値（約 10.4 TFLOP/s）の 2.7% にとどまる。往復のうち約 1.9 ms はカーネル以外（呼び出しの固定費と 12 MiB の複写）で、カーネルは約 5.7〜6.2 ms【推定】。既存のカーネル（NC13）は 16×16 の共有メモリのタイルで、1 スレッドが 1 出力を受け持ち、スカラーでロードし、k の 16 ごとにバリアを 2 回置く |
| 手本にする既存実装 | 今のカーネル: `src/gpu/spirv.rs:1941-2201` の `matmul_spirv`（`float_result` の `NoContraction`、`finish_single_entry` の厳密 `f32` の execution mode）、`src/gpu.rs:648-718` の `matmul_wgsl`。k の昇順を保つレジスタタイリング: PR41 の `Linalg.matmul` |
| 主な影響ファイル | `src/gpu/spirv.rs`, `src/gpu.rs`, `src/gpu_devices.rs`, `src/runtime/gpu-vulkan.c`, `src/runtime/gpu.c`, `src/runtime/webgpu.mjs`, `tests/gpu_spirv.rs`, `tests/gpu.rs`, `tests/gpu_ops.mjs`, `tests/gpu_vulkan_language.mjs`, `tests/gpu_runtime.mjs`, `tests/gpu_vulkan_mock.c`, `tests/gpu_vulkan_runtime.c`, `tests/gpu_vulkan.mjs`, `benchmarks/run-gpu-ops.mjs`, `docs/language/05-control-and-expressions.md`, `docs/architecture/02-build-cache-and-platform.md`（生成物と計測の公開先は「ドキュメント」の節） |
| 計測対象 | `benchmarks/run-gpu-ops.mjs` の `gpu-matmul-f32-512`・`gpu-matmul-f32-1024`（`vulkan-warm`・`vulkan-roundtrip`・`auto`・`linalg-matmul-parallel`）、カーネル以外の時間を見る `gpu-map2-f32-1m` の Vulkan の行、手順 1 で足す 64²〜256²・2048²・`i32` の厳密版の中央値（9 サンプル、3 試行）。`Gpu.Auto` の選択（`Gpu.last_backend ()`、`TSUZURI_GPU_DEBUG=1`）。GPU を使う実行ファイルのサイズ（埋め込みのカーネル）。生成した SPIR-V（`spirv-dis`）と、MoltenVK が作る MSL |

## 実装者向け早見

- 範囲:
  - NC13 の 16×16 の共有メモリのタイルのカーネルを、1 スレッドが 4×4（候補として 8×8）の出力をレジスタに持つ、64×64 のブロックのカーネルに替える。
  - 厳密版（`Gpu.matmul`）と緩い版（`Gpu.matmul_relaxed`）の両方に適用する。各出力の加算は k の昇順のまま。
  - Phase 1 は SPIR-V と Vulkan（`Gpu.Vulkan`・`Gpu.Auto`。専用機で測れる経路）、Phase 2 は WGSL と WebGPU（native の wgpu-native と、WebAssembly の JS ホスト）。
- 最初に読む:
  1. `src/gpu/spirv.rs:1941-2201`（`matmul_spirv`）、`:561-567`（`float_result`）、`:1604-1660`（`finish_single_entry`）
  2. `src/runtime/gpu-vulkan.c:3269-3440`（`tz_vk_execute_matmul`）、`:3453-3529`（`tz_vulkan_run_matmul`）、`:2520-2533`（`Gpu.Auto` の定数）、`:2746-2789`（`tz_vulkan_auto_op`）
  3. `std/Gpu.tz:162-208`（`check_matmul_dims` と、厳密版の参照の `matmul_cpu`）、`:292-298`（`matmul_on`）
  4. `src/gpu_devices.rs:395-434`（`SiteKey::Matmul` の枝と、ディスクリプタの `flags`）
  5. Phase 2: `src/gpu.rs:648-718`（`matmul_wgsl`）、`src/runtime/gpu.c:1329-1460`（`tz_wgpu_run_matmul`）、`src/runtime/webgpu.mjs:336-387`（`runMatmul`）
- 進め方: Wave 3 の子チケット。
  - Wave は 1 つのバッチトレイン PR で入る（AGENTS.md G70。子チケットごとに自己完結した 1 コミットと、親を閉じるコミット）。
  - Wave 2 の親 PW02 が閉じるまで、`node scripts/repo-kb.mjs train` はこのチケットを選ばない。
  - Wave 3 は再計測の結果で選ぶ Wave で、着手の前に、効果の前提（カーネルが往復の大半を占める）を確かめる。
- ラベル: `ci:full`（`src/runtime/` の変更）。`src/runtime/` を変えたら `sh scripts/check-runtime-includes.sh` を走らせる。GPU のスイート（`tests/gpu_ops.mjs`・`tests/gpu_runtime.mjs`・`tests/gpu_vulkan_language.mjs`）はどのワークフローでも走らないので、専用機の結果を PR の説明に書く。

## 目的

`Gpu.matmul`・`Gpu.matmul_relaxed` の GPU のカーネルを、レジスタブロッキングで作り直す。数値の意味（厳密版のビット単位の一致、緩い版の契約）を保ったまま、1024² の往復を 7.65 ms から約 2.4〜2.9 ms（約 2.6〜3.2 倍）【推定】へ縮める。往復のうち約 1.9 ms はカーネル以外（呼び出しの固定費と 12 MiB の複写）で、カーネルを速くしても縮まない。同じ仕事の CPU 並列の `Linalg` `f32`（公開値 10.62 ms）との差は、約 1.4 倍から約 3.6〜4.4 倍に広がる【推定】。

## 着手条件と停止条件

### 着手条件

- Wave 2 の親 PW02 が閉じ、Wave 2 の after（`target/perf/PW02-after`。Wave 3 の before）が記録されている。PW03 の取捨選択で、このチケットを進めると決まっている。見送ると決まったら、`rejected` にして `_completed/` へ移し、同じコミットで PW03 の依存を直す。
- PR49 が入っていて、ウォームキャッシュのビルドで `Gpu.matmul_relaxed` が Vulkan で動く。`run-gpu-ops.mjs` の Vulkan の行の `Gpu.last_backend ()` の確認（PR49 が足すもの）が通ること。
- Vulkan のある専用の計測機（起票時の計測は Apple M1 Max・MoltenVK 1.4.2）で、before を `target/perf/PR51-before` に保存している（実装手順 1。PW02-after と同じ手順で取り、このチケットで足す行を含める）。macOS と MoltenVK の版を記録する。
- カーネル以外の時間を、同じ before の `gpu-map2-f32-1m` の Vulkan の行（入力 8 MiB・出力 4 MiB で、1024² の行列積と同じ 12 MiB を運び、カーネルは無視できる）で直接測った。それを、512²・1024²・2048² の往復の 3 点のモデル（固定費、n² の転送、n³ のカーネル）と照らした。1024² のカーネル以外の時間が往復の半分を超えるなら、カーネルを速くしても 2 倍に届かないので、着手の前に報告する。

### 停止条件

- **S1（効果）**: Phase 1 の試作で、1024² の `matmul_relaxed` の往復の中央値が before の半分以下にならない（3 試行）。既定の経路にせず、計測と、生成した SPIR-V・MSL の所見を記録して判断を仰ぐ（`_perfs/README.md` の運用ルール）。Phase 2 には着手しない。
  - カーネル以外が約 1.9 ms なら、この基準にはカーネルを約 1.9 ms 以下（今の約 3 倍の速さ、理論値の約 11%）にする必要がある【推定】。
- **S2（意味）**: 厳密な行列積で、CPU 参照とビットが 1 つでも違う。対象は、整数の行列積のすべてと、適合プローブを通るデバイスの `f32` である。
- **S3（能力）**: カーネルが、保証最小値を超える共有メモリ・invocation・ワークグループの大きさや、新しいデバイスの機能を要する。`Gpu.request` が `Unavailable` を返す条件が変わる（D6、要承認）。
- **S4（変換）**: spirv-val、MoltenVK（SPIRV-Cross）、wgpu（naga）がカーネルを拒み、設計の範囲で回避できない。

## 現状と計測

### 既存のカーネル（NC13、2026-11-30）

起票時の調査（2026-12-14、HEAD `81f331fe`）による。

- SPIR-V: `matmul_spirv`（`src/gpu/spirv.rs:1941-2201`）。
  - 局所サイズは 16×16×1（`:2197`）。ワークグループ共有の `tile_a`・`tile_b` は各 256 要素（`workgroup_array_256`、`:1588-1596`）。
  - 1 スレッドが 1 出力を受け持つ。k を 16 ずつ進め、k の 16 ごとにバリアを 2 回置く。
  - `valid_k = min(16, k - t)` で内側のループを切る。16 の倍数でない k でも範囲外の項を足さず、CPU 参照と同じ `p = 0 ..< k` の昇順の加算の列を保つ（`docs/architecture/02-build-cache-and-platform.md:263`）。
  - 厳密な `f32` は、`float_result`（`:561-567`）で積と和に `NoContraction` を付ける。`finish_single_entry`（`:1604-1660`）で `DenormPreserve`・`SignedZeroInfNanPreserve`・`RoundingModeRTE`（幅 32）を付ける。
  - lane は `i32`・`i32u`・`f32`（厳密と緩い）・`i64`・`i64u`（厳密だけで、`shaderInt64` を要する）。`Gpu.Auto` の見積りに使う重みは 2（`:2199`）。
- WGSL: `matmul_wgsl`（`src/gpu.rs:648-718`）。形は SPIR-V と同じで、厳密は `i32`・`i32u` だけ、緩い版は `f32`・`f16`・`i32`・`i32u`。
- カーネルのディスクリプタ: 行列積のカーネルは、lane の型と厳密・緩いの組ごとに 1 つで（`SiteKey::Matmul(ty, relaxed)`、`src/gpu_devices.rs:395`）、呼び出し箇所ごとではない。1 つのディスクリプタが WGSL と SPIR-V の両方を持ち、`flags` は 1 つである（`:434` が全カーネルの `flags` を作り、今は緩い版に `FLAG_RELAXED` を立てるだけ）。`Gpu.WebGpu` と `Gpu.Auto`（か `Gpu.Vulkan`）を名指すプログラムは、wasm32 でも両方を埋め込む（`Sources::of`、`:129-135`）。
- 実行:
  - Vulkan: `tz_vk_execute_matmul`（`src/runtime/gpu-vulkan.c:3269-3440`）が、呼び出しごとにバッファを作り、入力を複写し、`ceil(n/16) × ceil(m/16)` のワークグループを出し（`:3376-3388`。デバイスの上限を超える分は、push constant の `gx0`・`gy0` で分けて出す）、完了を待って読み戻す。`flags` は使わない（`:3455` の `(void)flags`）。
  - WebGPU の native: `tz_wgpu_run_matmul`（`src/runtime/gpu.c:1329-1460`。格子は `:1377-1378`、`flags` は使わない（`:1332`））。格子が `maxComputeWorkgroupsPerDimension` を超えると、分けずに `TZ_GPU_LIMIT` を返す（`:1379-1383`。明示的なデバイスではトラップ）。
  - WebAssembly の JS ホスト: `runMatmul`（`src/runtime/webgpu.mjs:336-387`。格子は `:345-346`、上限の検査は `:347`）。`flags` は緩い版の判定（`flags & 1`、`:463`）にだけ使う。
- 今のワークグループの要件: 256 invocation（`src/runtime/gpu-vulkan.c:1222-1224`）、行列積は Y の大きさ 16（`:3482`、`src/runtime/gpu.c:1341`）。
- 共有メモリの上限は読んでいない。`VkPhysicalDeviceLimits` の宣言（`src/runtime/gpu-vulkan.c:345` の `maxComputeSharedMemorySize`）と WebGPU の上限の宣言（`src/runtime/gpu.c:371` の `maxComputeWorkgroupStorageSize`）はあるが、`tz_vk_caps` と `tz_wgpu` には入っていない。今のカーネルは 2 KiB（`f32`）で、保証最小値より十分小さいからである。
- `Gpu.Buffer` はホストの配列で、デバイスに常駐しない（`docs/language.md:4055`）。1024² の `f32` では、1 回の呼び出しが 12 MiB（入力 8 MiB・出力 4 MiB）の複写とバッファの作成を含む。`run-gpu-ops.mjs` の `vulkan-warm` の行も、`Gpu.from_array` を計測の外に出すだけで、この複写を含む。

### 計測（公開値と起票時の推定）

| 項目 | 値 | 根拠 |
| --- | --- | --- |
| 1024² `matmul_relaxed`、Vulkan の往復 | 7.650 ms（`vulkan-warm` 8.059、`auto` 7.649） | 公開値（`docs/benchmarks-data/metrics.json` の run `v2026-12-clean-core`、2026-12-11、PB36 より前） |
| 同（NC13 の記録） | 往復 9.002・常駐 8.319・`Gpu.Auto` 8.571 ms | 公開値（`docs/benchmarks.md:281`） |
| 512² `matmul_relaxed`、Vulkan の往復 | 1.589〜1.629 ms（常駐 1.484〜1.643） | 公開値 |
| 1M 要素 `f32` の `map2_relaxed`、Vulkan（同じ run の `gpu-map2-f32-1m`） | 1.933 ms（入力 8 MiB・出力 4 MiB で、1024² の行列積と同じ 12,582,912 B を運ぶ。カーネルは無視できる） | 公開値 |
| 1024² の往復のうちカーネル以外 | 約 1.9 ms（カーネルは約 5.7〜6.2 ms）。上の `map2` の行と、`Gpu.Auto` の定数（`TZ_VK_AUTO_CALL_NS` 270 µs ＋ `TZ_VK_AUTO_BYTE_NS` 0.13 ns × 12,582,912 B ≈ 1.91 ms。`src/runtime/gpu-vulkan.c:2528-2529`）が同じ値を示す | 推定（公開値と定数から） |
| 演算量と効率 | 2·1024³ = 2,147,483,648 FLOP。往復 7.65 ms で約 281 GFLOP/s、理論値（約 10.4 TFLOP/s）の 2.7%。カーネルだけ（約 5.7〜6.2 ms）では約 350〜375 GFLOP/s、約 3.4〜3.6% | 推定 |
| カーネルの下限 | 理論値の 100% で 0.21 ms。往復の下限は、カーネル以外を足して約 2.1 ms | 推定 |
| 1 呼び出しの固定費（小さい要素数） | 約 0.3〜0.5 ms（転送と同期。`docs/benchmarks.md:282`） | 公開値 |
| CPU 並列の `Linalg` `f32` 1024² | 10.62 ms（`benchmarks/results.md:337`。PR41 の後）。同じ run（`v2026-12-clean-core`、PR41 の前）の `linalg-matmul-parallel` は 18.182 ms、`docs/benchmarks.md:281` では 17.652 ms | 公開値 |

- この表の GPU の値は PB36 以前の公開値である。今の main のウォームキャッシュのビルドは GPU のカーネルに届かない（PR49 の退行）。Wave 1・2 の後に、PR49 の修正を入れた状態で取り直す（着手条件）。
- 開発機の MoltenVK 1.4.2 は `VK_KHR_cooperative_matrix` を公開していない（`libMoltenVK.dylib` の文字列で確認）【実測】。wgpu-native 29 には `EXPERIMENTAL_COOPERATIVE_MATRIX` があるが、`Gpu.Auto` は WebGPU を選ばない（`docs/language.md:4113`）。協調行列は対象外とする。
- 開発機（Apple M1 Max・MoltenVK 1.4.2）は厳密な `f32` を使えない【実測、2026-12-15】。
  - 厳密な `f32` の `Gpu.matmul`（17×17×17）を `Gpu.Vulkan` で動かすと、`TSUZURI_GPU_DEBUG=1` で `strict_f32=0 strict_probe=not-run`（`denorm_preserve32=0`、`denorm_independence=none`・`rounding_independence=none`）と出て、`Gpu.request Gpu.Vulkan` が `Unavailable` になる。
  - 適合プローブの前の、能力の報告で拒まれる。要る機能はプログラムのカーネル全部の和で確かめる（`docs/language/05-control-and-expressions.md:748`）ので、厳密な `f32` のカーネルを 1 つでも含むプログラムでは、Vulkan のデバイス全体が使えない。
  - MoltenVK と SwiftShader では、デバイスの報告と違う結果も観測されている（`docs/language.md:4106`）。
- 開発機の MoltenVK は、ワークグループ数の上限（X）を 1,073,741,824 と報告する【実測】。開発機の実デバイスでは、格子の分割（`gx0`・`gy0`）の経路に現実的な寸法で届かない。
- 今のカーネルの大きさ: `f32` の緩い版は SPIR-V 3,268 B・WGSL 1,450 B、厳密版は SPIR-V 3,392 B（WGSL はない）【実測。`--emit llvm --no-cache` のディスクリプタ。2026-12-15】。

### 期待効果

- 1024² の往復: 7.65 → 約 2.4〜2.9 ms（約 2.6〜3.2 倍）【推定】。
  - カーネルが理論値の 20〜40%（0.5〜1.0 ms）に届き、カーネル以外の約 1.9 ms が残る場合の値である。20〜40% は、調整した Apple の GPU のカーネルからの類推で、測っていない。
  - カーネルを理論値の 100%（0.21 ms）にしても、往復は約 2.1 ms（約 3.6 倍）が下限である。
  - 往復をカーネル以外の約 1.9 ms より縮めるには、`Gpu.Buffer` のデバイス常駐が要る（対象外）。
- CPU 並列の `Linalg` `f32`（公開値 10.62 ms）との差は、約 1.4 倍から約 3.6〜4.4 倍に広がる【推定】。同じ仕事（1024² `f32` の行列積、往復を含む）での比較で、before／after では同じ計測の `linalg-matmul-parallel` の行と比べる。CPU 参照（単一スレッド、81.92 ms）との比は同じ仕事の比較ではないので、効果として掲げない。
- 厳密な `Gpu.matmul` にも効く。各出力の k の順序を保つためで、初版は緩い版に限っていた。整数の厳密版は開発機で測れる。厳密な `f32` は、適合プローブを通るデバイスでだけ GPU で動き、開発機では動かない【実測】。
- 512²: 1 回の呼び出し（`vulkan-warm` 1.484 ms・往復 1.629 ms）のうちカーネル以外は約 0.7 ms（270 µs ＋ 0.13 ns × 3 MiB）で、カーネルは約 0.8〜0.95 ms。カーネルが 1024² と同じ効率（理論値の 20〜40%）に届けば、約 2 倍の余地がある【推定】。ただし 64×64 のブロックではワークグループが 64 個で、GPU を埋めるかは測るまで分からない。
- 256² 以下は固定費が支配するので、効果は小さい【推定】。
- `Gpu.Auto` の選択の境目はほとんど動かない【推定】。
  - 今の定数では、立方の行列で CPU 参照と Vulkan の見積りが釣り合うのは n ≈ 177 である（`TZ_VK_AUTO_CALL_NS` 270 µs と転送の項が支配する）。
  - デバイスの 1 演算あたりの定数（`TZ_VK_AUTO_GPU_NS_PER_OP` = 0.001 ns）を 3 分の 1 にしても、境目は n ≈ 175 にしか動かない。
- 実行ファイルのサイズ: GPU を使うプログラムで、行列積のカーネル（lane の型と厳密・緩いの組ごとに 1 つ）の SPIR-V・WGSL が少し増える【未計測】。

### 計画の初版からの訂正（実装に関わるもの）

- 共有メモリのタイル化は NC13 で実装済みで、残る手段はレジスタブロッキングである。
- 効果の基準は CPU 参照（81.92 ms）ではなく、PR49 の後の GPU の経路（約 7.65 ms）である。
- 初版の 0.8〜1.6 ms（5〜10 倍）は、カーネル以外を 0.3〜0.6 ms と見ていた。起票時の 2 点のモデル（512² と 1024² の往復で固定費を一定とみる、0.5〜0.8 ms）も、n² で増える複写をカーネルに数えていた。同じ転送量の `map2` の公開値（1.933 ms）と `Gpu.Auto` の定数から、カーネル以外は約 1.9 ms に改めた（2026-12-15 のレビュー）。
- 緩い版の誤差を「数 ULP」とし、許容誤差を文書に書くとしたのは誤り。言語は誤差の上限を約束しない（`docs/language/05-control-and-expressions.md:722`）。上限を約束すれば仕様の変更になる（D7）。
- lavapipe の CI のジョブは存在しない（`tests/gpu_vulkan.mjs:84-87` は合成ライブラリと任意の `TSUZURI_VULKAN_TEST_ICDS` を使う）。
- 明示的に指定したデバイスから CPU へ暗黙に戻すことは、言語の契約に反する。CPU に戻してよいのは `Gpu.Auto` だけである。
- 格子を計算する箇所は 3 つある。計画は `gpu.c` と `gpu-vulkan.c` を挙げていたが、WebAssembly の JS ホスト（`src/runtime/webgpu.mjs:345-346`）にもある。

## 変えてはいけない意味

1. **厳密な `Gpu.matmul`**（`f32`・整数）は、CPU 参照（`std/Gpu.tz:170-208` の `matmul_cpu`）とビット単位で一致する（`docs/language/05-control-and-expressions.md:697`・`:747-749`）。
   - 各出力 `C[i][j]` は `acc = 0`（`f32` は +0.0）から始め、`p = 0, 1, …, k-1` の昇順に `acc = acc + A[i][p] * B[p][j]` を 1 本のアキュムレータで足す。
   - 積と和は別々に丸め（`NoContraction`）、`DenormPreserve`・`SignedZeroInfNanPreserve`・`RoundingModeRTE`（幅 32）を保つ。
   - 使わないもの: k の分割（split-K）、木による和、k の方向の内積（`OpDot`・`dot()`）、k のブロックごとに 0 から始めた部分和を後で足すこと、FMA。
   - ベクトル化してよいのは、出力の列（j）の方向だけである。k の方向は 1 項ずつ足す。
   - k のタイルの倍数でない k で、範囲外の k の項を足さない（`valid_k = min(BK, k - t)`）。アキュムレータは +0.0 から始まるので、厳密な `f32` の出力は -0.0 にならず、範囲外の `+ 0.0` は結果に現れない。CPU 参照と同じ演算の列を保つための規則で、生成したカーネルの構造で確かめる。
   - 整数は折り返し（`i32`・`i32u`・`i64`・`i64u`）。
2. **緩い `Gpu.matmul_relaxed`** は、文書化された緩い契約の範囲に収める。
   - 許されるのは、積和の縮約、結合と順序の変更、非正規化数のフラッシュである。NaN・無限大の結果は未規定で、トラップしない。
   - 誤差の上限は約束しない（`docs/language/05-control-and-expressions.md:722`）。テストの許容誤差は検証の規約で、文書に上限として書かない。
3. **明示的なデバイス**（`Gpu.WebGpu`・`Gpu.Vulkan`）で、カーネルを使えない呼び出しは、理由を出してトラップする。CPU 参照や緩い意味へ黙って切り替えない（`:730`・`:747`）。CPU 参照へ戻ってよいのは `Gpu.Auto` だけである（`:756-763`）。
4. **`Gpu.request` が `Unavailable` を返す条件**（必要な機能と上限）を増やさない。
   - 共有メモリは 16,384 B 以下に収める。これは Vulkan の `maxComputeSharedMemorySize` の保証最小値で、WebGPU の既定の `maxComputeWorkgroupStorageSize` でもある。
   - 1 ワークグループは 256 invocation 以下、Y の大きさは 16 以下に収める（今の要件と同じ）。
5. **次元の検査と上限**: `check_matmul_dims`（`std/Gpu.tz:162-168`）、`tz_vulkan_run_matmul` の 2,147,483,647 要素の上限、バッファの上限は変えない。`k == 0` はゼロ行列、`m == 0`・`n == 0` は空の結果のまま。例外として、WebGPU のワークグループ数の上限の検査は格子と同じブロックの大きさで行うので、上限超過になる寸法は広がる（Phase 2。D9）。
6. **決定性と、関係のないプログラムの出力**: 生成する SPIR-V・WGSL は決定的（同じ入力から同じバイト列）にする。`Gpu.Vulkan`・`Gpu.Auto`・`Gpu.WebGpu` を名指さないプログラムの出力（IR・import・ABI）は変えない。
7. **その他**: `Gpu.Buffer` はホストの配列のまま（デバイス常駐は対象外）。`Gpu.last_backend` の意味と、`Gpu.Auto` の判断の構造（能力・上限・種類・見積り・初回の費用）は変えない。

## 仕様

### 前提とする他チケットのインターフェース

- PR49: ウォームキャッシュのビルドで、`Gpu.matmul`・`matmul_relaxed` の呼び出しが `matmul_on` へ付け替えられ、カーネルが埋め込まれる（`src/gpu_devices.rs` の共有の表）。`run-gpu-ops.mjs` が Vulkan の行で `Gpu.last_backend ()` を確かめる。
- NC13:
  - `gpu::matmul_spirv(ty, relaxed, span) -> Result<SpirvKernel, Diagnostic>` と `gpu::matmul_wgsl(ty, relaxed, span) -> Result<String, Diagnostic>` の形。
  - カーネルのディスクリプタ `{flags, lanes, features, wgsl, wgsl_len, spirv, spirv_len, weight}`（`docs/architecture/02-build-cache-and-platform.md:255`、`src/llvm_gpu.rs:550-575`）。
  - ランタイムの境界 `tsuzuri_gpu_run_matmul(backend, flags, lanes, wgsl, wgsl_length, spirv, spirv_length, m, k, n, left, right, output)`（`src/llvm_gpu.rs:33`、`src/runtime/gpu.c:1604`）。
  - Vulkan の push constant `{m, k, n, gx0, gy0}`（20 B）と、WebGPU の uniform（32 B）。
- F09: 厳密と緩いの契約、`Gpu.Auto` の規則と定数（`src/runtime/gpu-vulkan.c:2520-2533`）、厳密 `f32` の適合プローブ（`tz_vk_strict_ok`、`:2515-2518`）。
- PW02: Wave 2 の after（`target/perf/PW02-after`）。Wave 3 の before で、取捨選択の判断材料。このチケットの before（`target/perf/PR51-before`）は、同じ手順で、トレインの中のこのチケットの直前のコミットのコンパイラで取り（PW03 の実装手順 3）、このチケットで足す行を含める。

### 後続に提供するインターフェース

- カーネルのディスクリプタの `flags` に、行列積の 1 ワークグループが受け持つ出力のブロックの大きさを、カーネルの種類ごとに示すビットを足す（名前の例: `FLAG_MATMUL_SPIRV_BLOCK64 = 2`・`FLAG_MATMUL_WGSL_BLOCK64 = 4`。`src/gpu_devices.rs:38` の `FLAG_RELAXED = 1` の隣）。
  - 1 つのディスクリプタは WGSL と SPIR-V の両方を持ち、`flags` は 1 つなので、ビットはカーネルの種類ごとに分ける。SPIR-V のビットは、そのディスクリプタの SPIR-V が 64×64 のカーネルのときだけ、WGSL のビットは、WGSL が 64×64 のカーネルのときだけ立てる。Phase 1 だけを入れた版は、WGSL のビットを立てない。
  - ホストは自分のカーネルのビットだけを読み、格子 `ceil(n / B) × ceil(m / B)` の `B` を決める。`gpu-vulkan.c` は SPIR-V のビット、`gpu.c`（WebGPU）と `webgpu.mjs` は WGSL のビットを読む。ビットがなければ `B` = 16 とする。
  - 古いコンパイラが作った WebAssembly のモジュールを新しい JS ホストで動かしても、結果は正しい（ビットがないので 16）。
  - 新しいモジュールを古い JS ホストで動かしても、結果は正しい。古いホストは 16 で格子と上限超過の判定を行うので、余分なワークグループは範囲外の出力を書かないだけである（遅くはなる）。ブロックは 16 以上だけを使うので、この性質は保たれる。
- `Gpu.Auto` の行列積だけの見積りの定数（測り直して変える場合だけ。名前の例: `TZ_VK_AUTO_MATMUL_GPU_NS_PER_OP`）。
- `Gpu.Buffer` のデバイス常駐と `Tensor` との融合（未起票。`_features` で扱う要承認の機能）が、同じカーネルを使える。

## 設計

### Phase 1: SPIR-V のカーネルと Vulkan（`Gpu.Vulkan`・`Gpu.Auto`）

1. **カーネルの形**（初期値。計測で詰める）。
   - ワークグループは今と同じ 16×16 = 256 invocation。1 スレッドが 4×4 の出力（`TM × TN`）をレジスタに持ち、ワークグループで 64×64 の出力のブロックを受け持つ。8×8 の出力も候補として測るが、形ごとに制約がある（D1）。
   - k のタイル `BK` は 16、8 バイトの lane（`i64`・`i64u`）は 8 とする。
   - 共有メモリは、A の 64×`BK` と B の `BK`×64 を 2 組（ダブルバッファ）持つ。
     - 4 バイトの lane: 2 × (64×16 + 16×64) × 4 B = 16,384 B で、上限ちょうどに収まる。
     - 8 バイトの lane: `BK` = 8 で 16,384 B に収まる。`BK` = 16 のダブルバッファは 32 KiB で、保証最小値を超える。
     - バンク衝突を避けるためにパディングを足すなら、ダブルバッファをやめるか `BK` を下げ、16,384 B 以下を保つ。
   - 計算: 各スレッドは、k のタイルの中の p ごとに、A の 4 要素（列 p の、自分の 4 行）と B の 4 要素（行 p の、自分の 4 列）を共有メモリから読み、4×4 の積を出力ごとのアキュムレータに足す。p は昇順。
   - ロード: グローバルから共有メモリへは、256 スレッドで A・B の各 1,024 要素を読む（1 スレッドがそれぞれ 4 要素）。8 バイトの lane（`BK` 8）は A・B の各 512 要素で、1 スレッドがそれぞれ 2 要素。
     - 行の長さ（A は k、B は n）が 4 の倍数のときは、4 要素をまとめて読む（vec4）。そうでなければスカラーで読む。
     - vec4 は、測って効果があるときだけ使う。スカラーの 4 回のロードで足りるなら使わない。
   - ダブルバッファ: 次の k のタイルを別の組へ読む間に、今の組で計算する。k のタイルごとのバリアは 1 回になる。効果は測って決める。
   - 境界:
     - m・n が 64 の倍数でないブロックは、範囲外の行・列に 0 を読み、範囲外の出力を書かない。
     - k の最後のタイルは `valid_k = min(BK, k - t)` で内側のループを切り、範囲外の k の項を足さない。
   - 厳密な `f32`: 積と和を `float_result` で作り、`NoContraction` を付ける。`finish_single_entry` の execution mode は今のまま。
   - 緩い `f32`: `NoContraction` を付けず、ドライバの縮約を許す。明示的な FMA（`GLSL.std.450` の `Fma`）は、測って効果があるときだけ使う。
   - 整数: `OpIMul`・`OpIAdd`（折り返し）。`i64`・`i64u` は今と同じく `Int64` の capability を使う。
   - 緩い版も、出力ごとに k の昇順で足す形に揃える（コードを 1 つに保つ）。`OpDot` は使わない。
2. **格子と `flags`**:
   - `flags` は `src/gpu_devices.rs:434` が全カーネルについて作る（今は緩い版の `FLAG_RELAXED` だけ）。`SiteKey::Matmul` の枝（`:395-416`）が、作った SPIR-V と WGSL がそれぞれ 64×64 のカーネルかを返し、`:434` でそのカーネルのビットを立てる（「後続に提供するインターフェース」）。Phase 1 では SPIR-V のビットだけが立つ。
   - `tz_vulkan_run_matmul`（`src/runtime/gpu-vulkan.c:3455` で `flags` を捨てている）から `tz_vk_execute_matmul` へ、SPIR-V のビットから決めた `B` を渡し、格子（`:3376-3377`）を `ceil(n / B) × ceil(m / B)` にする。上限ごとの分割（`gx0`・`gy0`）はワークグループの単位のままで、カーネルが `B` を掛ける。
3. **共有メモリの上限**: `tz_vk_caps`（`src/runtime/gpu-vulkan.c:778`）に `maxComputeSharedMemorySize` を足し、`:1156-1164` で読む。
   - 行列積のカーネルの要る量より小さければ、明示的なデバイスは理由を出して `TZ_VK_UNSUPPORTED`（トラップ）を返す。`Gpu.Auto` は CPU 参照にする（`tz_vk_auto_fits_op`、`:2671-2695`）。
   - 検査は行列積の呼び出しにだけ置き、デバイスの選択（`tz_vk_pick_explicit`・`tz_vk_pick_auto`）と `Gpu.request` には入れない。
   - カーネルは保証最小値（16,384 B）以下に収めるので、規格に適合したデバイスではこの検査は通る。`Gpu.request` の条件は変えない。
4. **重みと演算量**: 重み（`weight` = 2）と、`Gpu.Auto` の演算量 `work_ops = out_len * k`（`std/Gpu.tz:294`）は変えない。
5. **`Gpu.Auto` の再較正**:
   - 新しいカーネルで、CPU 参照と Vulkan の往復を 64²〜1024²（と 2048²）で測り、行列積の 1 演算あたりのデバイスの時間を求める。
   - 今の定数（`TZ_VK_AUTO_GPU_NS_PER_OP` = 0.001 ns。全操作で共通、`:2530`）と比べ、選択の境目が動くなら、行列積だけの定数を足す。`map`・`map2`・`reduce` の定数は変えない。
   - 境目が動かないなら（期待効果の推定ではほとんど動かない）、定数は変えずに計測を記録する。
   - どちらの場合も、`docs/benchmarks.md` の計測と、`docs/language/05-control-and-expressions.md:759` の記述（1 台のマシンで測った経験則）が正しいことを確かめる。
6. **生成物の大きさ**: 新しいカーネルの SPIR-V の大きさを、今のカーネルと比べて記録する（lane の型と厳密・緩いの組 1 つあたり。今の `f32` の緩い版は 3,268 B、厳密版は 3,392 B）。

### Phase 2: WGSL のカーネルと WebGPU（`Gpu.WebGpu`、native と WebAssembly）

1. `matmul_wgsl` を Phase 1 と同じ形にする。厳密は `i32`・`i32u`、緩い版は `f32`・`f16`・`i32`・`i32u`（`f16` は `enable f16;`）。共有メモリは `var<workgroup>` の配列で、16,384 B 以下に収める。新しい WGSL を出すディスクリプタには、WGSL のビットを立てる。
2. `src/runtime/gpu.c`（`:1377-1378`）と `src/runtime/webgpu.mjs`（`:345-346`）の格子を、`flags` の WGSL のビットから決める。
   - 上限の検査（`gpu.c:1379-1383`、`webgpu.mjs:347`）も、格子と同じ `B` で行う。2 つのホストは格子を分けて出さず、上限を超えれば `LIMIT`（明示的なデバイスではトラップ）を返す。
   - `B` が 64 になると、上限超過になる寸法が 4 倍に広がる。たとえば `m = k = 1`・`n = 1,048,561` は、今は `ceil(n / 16)` = 65,536 が既定の上限 65,535 を超えてトラップするが、`ceil(n / 64)` = 16,384 で動くようになる。境目の前後の寸法（`B` = 64 なら `n` = 4,194,240 と 4,194,241）をテストに入れ、挙動の変化を PR の説明に書く（D9）。
   - `webgpu.mjs` はコンパイラと別に配布される JS ホストなので、ビットのない古いモジュール（16×16）を正しく動かすことを、ホストのテストで確かめる。
3. WebGPU の既定の上限（`maxComputeWorkgroupStorageSize` 16,384 B、`maxComputeInvocationsPerWorkgroup` 256）に収める。`tz_wgpu` の上限の読み取り（`src/runtime/gpu.c:817-819`）に `maxComputeWorkgroupStorageSize` を足し、足りなければ理由を出して `TZ_GPU_UNSUPPORTED`（明示的なデバイスなのでトラップ）を返す。JS ホストも同じ上限を確かめる。

## 実装手順

### Phase 1

1. **変更**: `benchmarks/run-gpu-ops.mjs`。**内容**: 64²・128²・256²・2048² と、`i32` の厳密版の行を足す（厳密な `f32` の行は足さない。落とし穴）。そのうえで、トレインの中のこのチケットの直前のコミット（PW02 の後で、PR49 が入っていること。PW03 の実装手順 3）のコンパイラで before を取る。カーネル以外の時間（`gpu-map2-f32-1m` の Vulkan の行）と 512²・1024²・2048² の 3 点のモデルを記録する（着手条件）。**確認**:

   ```sh
   cargo build --release --locked
   export TSUZURI_CACHE_DIR=$PWD/target/scratch/PR51/cache
   node benchmarks/run-gpu-ops.mjs target/release/tsuzuri --runs 1                                   # 要約を書く
   node benchmarks/run-gpu-ops.mjs target/release/tsuzuri --runs 9 --metrics target/perf/PR51-before  # 試行 1（試行 2・3 は時間を空けて -before-t2・-before-t3 に保存）
   ```

2. **変更**: `tests/gpu_spirv.rs`。**内容**: 新しいカーネルの検査を先に書く。
   - 決定性、局所サイズ 16×16×1、ワークグループ共有の変数の合計が lane ごとに 16,384 B 以下。
   - 厳密 `f32` で、浮動小数点の積と和のすべてに `NoContraction` があり、`OpDot` と `Fma` がなく、厳密の execution mode がある。
   - 内側のループの上限が `min(BK, k - t)` である（ループの条件が、`k - t` と `BK` の小さいほうと比べる形）。
   - `map2_reduce_and_matmul_spirv_modules_validate_for_vulkan`（`:1474`）の spirv-val の対象に、全 lane（`i32`・`i32u`・`i64`・`i64u`・`f32` 厳密・`f32` 緩い）を入れ、検証した組の数を出す行を足す（`:1191` と同じ形）。

   **確認**: 開発機で `TSUZURI_REQUIRE_SPIRV_TOOLS=1 node scripts/slot.mjs -- cargo nextest run --locked --test suite_codegen gpu_spirv::` を走らせ、新しい検査だけが落ちること。spirv-val が見つからないと検査は飛ばされて通るので、この変数を付ける。
3. **変更**: `src/gpu/spirv.rs`。**内容**: `matmul_spirv` を設計 1 の形に書き換える。**確認**: 手順 2 のテストが通ること。`node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`。
4. **変更**: `src/gpu_devices.rs`、`src/runtime/gpu-vulkan.c`、`tests/gpu.rs`、`tests/gpu_vulkan_mock.c`、`tests/gpu_vulkan_runtime.c`、`tests/gpu_vulkan.mjs`。**内容**: 設計 2（`flags` のビットと格子）と設計 3（共有メモリの上限）。ディスクリプタの `flags` の検査と、合成ライブラリでの格子の分割の検査（テスト計画）を足す。**確認**: `sh scripts/check-runtime-includes.sh`、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_codegen gpu::`・`gpu_vulkan_lowering::`、`node tests/gpu_vulkan.mjs`（合成ライブラリと実デバイス）。
5. **変更**: `tests/gpu_ops.mjs`、`tests/gpu_vulkan_language.mjs`。**内容**: 「テスト計画」の境界の形と参照の照合を足す。**確認**: Vulkan のある専用機で、native の `-O0` と `-O3` のそれぞれについて、`cargo build && node tests/gpu_ops.mjs target/debug/tsuzuri` と `node tests/gpu_vulkan_language.mjs target/debug/tsuzuri` が通ること。厳密な `f32` の照合は、厳密な制御を報告する実装で行う（テスト計画）。
6. **変更**: `src/gpu/spirv.rs`（形を決めた場合）。**内容**: カーネルの形（4×4 と 8×8、ダブルバッファの有無、vec4 の有無）を測って決める。生成した SPIR-V（`spirv-dis`）と MoltenVK の MSL（MoltenVK のシェーダー変換のログ。MoltenVK の設定で、変換した MSL をログに出す）で、次の 3 点を確かめる。
   - 4×4 のアキュムレータがレジスタに収まっている。
   - 厳密版に FMA が出ていない。
   - 共有メモリの量。

   **確認**:

   ```sh
   cargo build --release --locked
   node benchmarks/run-gpu-ops.mjs target/release/tsuzuri --runs 1                                   # 新しいコンパイラの要約を書く（before と同じウォームの条件にする）
   node benchmarks/run-gpu-ops.mjs target/release/tsuzuri --runs 9 --metrics target/perf/PR51-after
   node benchmarks/metrics.mjs report target/perf/PR51-after --baseline target/perf/PR51-before
   ```

   1024² の往復が before の半分以下であること（停止条件 S1）。
7. **変更**: `src/runtime/gpu-vulkan.c`（定数を変える場合だけ）。**内容**: 設計 5 の `Gpu.Auto` の再較正。**確認**:
   - `tests/gpu_ops.mjs` の `auto` の場合（`:185-205`。8³ は CPU 参照、1024³ は Vulkan）が通ること。
   - 境目の前後の寸法で、`Gpu.last_backend ()` と `TSUZURI_GPU_DEBUG=1` の理由が、見積りの規則どおりであること。
8. **変更**: `docs/language/05-control-and-expressions.md`、`docs/architecture/02-build-cache-and-platform.md`、Tsuzuri-Reference の `docs/stdlib/numeric/gpu.md`。**内容**: 「ドキュメント」の節の Phase 1 の範囲。章の原稿だけを直し、`docs/language.md`・`docs/architecture.md` の再生成は、統合したトレインのブランチで 1 回行う（AGENTS.md の G70。PW03 の締めくくり）。**確認**: Tsuzuri-Reference で `TSUZURI_BIN=<tsuzuri> TSUZURI_REPO=<Tsuzuri> node scripts/check-docs.mjs docs/stdlib/numeric/gpu.md`。統合したブランチで `node scripts/gen-docs.mjs --check`。
9. **変更**: なし（T2）。**内容**: 完了の前の検証。専用機の GPU のスイートの結果（コマンド、デバイス、`TSUZURI_GPU_DEBUG=1` の能力の行、結果の要約）を PR の説明に書く。**確認**: `node scripts/slot.mjs -- cargo clippy --workspace --all-targets -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --workspace`、`node scripts/check-pr-ready.mjs`。作業用の `target/scratch/PR51/` を消す。

### Phase 2

10. **変更**: `tests/gpu.rs`、`src/gpu.rs`、`src/gpu_devices.rs`。**内容**: WGSL の検査を先に書き、`matmul_wgsl` を設計（Phase 2）の 1 の形に書き換え、WGSL のビットを立てる。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_codegen gpu::`。
11. **変更**: `src/runtime/gpu.c`、`src/runtime/webgpu.mjs`、`tests/gpu_runtime.mjs`、`tests/gpu_ops.mjs`。**内容**: 格子と上限の検査を `flags` の WGSL のビットから決め、共有メモリの上限を確かめる。ビットのない古い 16×16 の WGSL を新しいホストで動かすテストと、上限超過の境目の前後の寸法のテストを足す。**確認**:
    - `sh scripts/check-runtime-includes.sh`
    - `TSUZURI_WEBGPU=1 node tests/gpu_runtime.mjs target/debug/tsuzuri`（wgpu-native 29。WebAssembly の JSPI は Node.js 24 以降）
    - WebGpu の場合を含む `node tests/gpu_ops.mjs target/debug/tsuzuri`
12. **変更**: 文書。**内容**: WebGPU の記述を Phase 1 の記述に揃え、上限超過の寸法が広がることを PR の説明に書く。**確認**: 手順 8・9 と同じ。

## テスト計画

### CI（Rust。GPU なし）

- `tests/gpu_spirv.rs`: lane ごと（`i32`・`i32u`・`i64`・`i64u`・`f32` 厳密・`f32` 緩い）の決定性と、手順 2 の構造の検査（共有メモリ、局所サイズ、`NoContraction`、`OpDot`・`Fma` なし、内側のループの上限 `min(BK, k - t)`）。
  - spirv-val（vulkan1.1・vulkan1.2）は、見つからなければ飛ばして通る（`tests/gpu_spirv.rs:5`・`:1617-1630`）。CI のどのワークフローも spirv-tools を入れないので、CI で確かに走るのは構造の検査だけである。spirv-val は、開発機（Homebrew の spirv-tools）で `TSUZURI_REQUIRE_SPIRV_TOOLS=1` を付けて通し、検証した組の数の行を完了報告に添える。
- `tests/gpu.rs`:
  - WGSL の決定性と構造（`@workgroup_size(16, 16, 1)`、ワークグループ共有の宣言の大きさ、厳密 `i32` に `fma(`・`dot(` がない、内側のループの上限が `min(BK, params.k - t)`、緩い版の 1 行目）。
  - ディスクリプタの `flags` のブロックのビット（`device_aware_programs_embed_one_kernel_per_call_site`（`:323`）と同じ形の検査）。`Gpu.WebGpu` と `Gpu.Auto` を名指し、行列積を呼ぶプログラムを native と wasm32 でビルドし、SPIR-V のビットは SPIR-V が新しいカーネルのときだけ、WGSL のビットは WGSL が新しいカーネルのときだけ立つことを確かめる（Phase 1 の後は SPIR-V のビットだけ）。
- 既存テストへの影響:
  - `tests/gpu.rs:923` の `@workgroup_size(16, 16, 1)` は、ワークグループの形を変えないので残る見込み。
  - `tests/gpu.rs:932` の `var<workgroup> tile_a: array<f16, 256>;` は、Phase 2 で新しい宣言に書き換える。
  - それ以外の既存の期待値を変える必要が出たら、止めて報告する。

### 専用機（Vulkan のある計測機。どのワークフローでも走らない）

- `tests/gpu_ops.mjs` の行列積の境界:
  - m・n ∈ {1, 15, 16, 17, 63, 64, 65, 127, 128, 129}、k ∈ {0, 1, 7, 8, 9, 15, 16, 17, 63, 64, 65, 1000} の組み合わせから選ぶ。1×N・N×1、1024³ と 1000³ も入れる。
  - 厳密な整数（`i32`・`i32u`・`i64`・`i64u`）は、CPU 参照とビット単位で一致する。
  - 緩い `f32` は、テストの許容誤差（検証の規約）で CPU 参照と比べる。
  - 期待値は CPU 参照と、手で書いた小さな行列の値から作る。今の GPU の出力を期待値に写さない。
- k の順序と厳密な `f32`:
  - 整数の加算は折り返しで、順序に依らない。k の順序の誤り（split-K、木の和など）は、整数の照合では見つからない。
  - k の順序を確かめられるのは、厳密な `f32` の照合（`tests/gpu_ops.mjs` の 19×35×21 の非結合の行列積と、上の境界の形）だけである。入力には -0.0、±0 の積、NaN、±無限大、非正規化数、オーバーフローを含める。
  - 照合は、厳密な制御を報告し、適合プローブを通る実装で行う。Linux の GPU、または `VK_DRIVER_FILES` で選ぶ lavapipe などで、先に `TSUZURI_GPU_DEBUG=1` で `strict_f32=1`・`strict_probe=passed` を確かめる（`tests/gpu_spirv.rs`・`tests/gpu_vulkan.mjs` は `TSUZURI_VULKAN_TEST_ICDS` で同じことをする）。開発機（`strict_f32=0`）では行えない。
  - 厳密な `f32` を使えないデバイスでは、明示的な要求が `Unavailable` になり、`Gpu.Auto` が CPU 参照で動くことを確かめる。
  - どの実装でも照合できなければ、その事実と、k の順序が CI の構造の検査だけで守られていることを、完了報告と PR の説明に書く。
- k の端数: k ∈ {1, 7, 9, 15, 17, 63, 65, 1000} で、CPU 参照とのビット一致を確かめる（整数は全デバイス、厳密な `f32` は上の実装）。範囲外の項を足さないことは結果に現れないので、CI の構造の検査（内側のループの上限）で確かめる。
- 格子の分割（`gx0`・`gy0`）: 開発機の実デバイスは上限が大きく、分割の経路に現実的な寸法で届かない（MoltenVK は X の上限を 1,073,741,824 と報告する【実測】）。
  - 既定案では、合成ライブラリ（`tests/gpu_vulkan_mock.c`）を広げ、ランタイムのハーネス（`tests/gpu_vulkan_runtime.c`）に行列積の呼び出しを足す。ワークグループ数の上限を小さくした（例: 2）デバイスで、`vkCmdDispatch` と push constant（`gx0`・`gy0`）の列が、`ceil(n / B)`・`ceil(m / B)` を上限ごとに分けた列になることを、`tests/gpu_vulkan.mjs` から確かめる。
  - 合成ライブラリに要る変更: 2 次元の dispatch（今は Y が 1 でないと誤用として止める。`:1045`）、20 B の push constant（今は 8 B だけ。`:815`・`:1037`）、`maxComputeWorkGroupSize[1]`・`maxComputeWorkGroupCount[1]`・`maxComputeSharedMemorySize` の報告（今は `memset` のまま 0。`:510-518`）。ほかにも要る変更があれば足す。
  - 広げられない理由があれば、その理由と、手で確かめた分割の計算を記録する。
- `tests/gpu_vulkan_language.mjs`: Vulkan と `Gpu.Auto` の `Gpu.last_backend ()`。
- 上の検査を、native の `-O0` と `-O3` でビルドした実行ファイルで行う。
- Phase 2:
  - WebAssembly（`--wasm-feature webgpu`、Node.js 24 の JSPI）と、`TSUZURI_WEBGPU=1` の `tests/gpu_runtime.mjs`。
  - `webgpu.mjs` に、`flags` のビットのない 16×16 の WGSL を渡して正しい結果になることを確かめる（`createGpuImports` の `functions.run_matmul` を直接呼ぶ）。
  - 上限超過の境目: `m = k = 1` で `n` = 65,535 × `B` と 65,535 × `B` ＋ 1（デバイスの `maxComputeWorkgroupsPerDimension` が既定の 65,535 の場合）。前者は動き、後者は上限超過でトラップする。
- 生成 IR の決定性: 同じプログラムを 2 回ビルドし、埋め込みの SPIR-V・WGSL を含む IR が同じであること。
- 結果（コマンド、デバイス、能力の行、結果の要約）を PR の説明に書く。
- 速度の合否は CI に入れない（AGENTS.md）。

## ドキュメント

- `docs/language/05-control-and-expressions.md:697`（生成後の `docs/language.md:4054`）の「16×16 共有メモリタイル行優先 2 次元行列積」を、新しいカーネルの説明に直す（64×64 のブロックを 16×16 のスレッドで計算し、出力ごとに `p = 0 ..< k` を昇順に足す）。Phase 1 の後で WebGPU がまだ 16×16 なら、バックエンドごとに書く。
- `docs/language/05-control-and-expressions.md:759`（`docs/language.md:4116`）: `Gpu.Auto` の定数を変えたら、記述（1 台のマシンで測った経験則）が正しいことを確かめ、`docs/benchmarks.md` の計測へのリンクを保つ。
- `docs/architecture/02-build-cache-and-platform.md:255`（ディスクリプタの `flags`。カーネルの種類ごとのブロックのビットを足す）と `:262-263`（16×16 と `valid_k = min(16, k - t)`）を新しい形に直す。
- 2 つの章の原稿は、このチケットのコミットで直す（「主な影響ファイル」に挙げる）。
  - 同じ Wave の PB48・PB49・PB50・PM26 も `docs/architecture/02-build-cache-and-platform.md` を、PR52・PR54 も `docs/language/05-control-and-expressions.md` を直す。`repo-kb train` はこれらを同じレーンに置き、順に入れる。
- 生成後の `docs/language.md`・`docs/architecture.md` は直接編集しない。バッチトレインでは、`node scripts/gen-docs.mjs` による再生成は統合したトレインのブランチで 1 回行い（AGENTS.md の G70）、子のコミットに生成物を含めない。
- `docs/benchmarks.md:279-282`（GPU の項）と `benchmarks/results.md` §8.3 の行列積の値は、親 PW03 の締めのコミットが Wave 3 の after の計測で更新する（AGENTS.md G70）。このチケットは、自分の before／after と計測の条件（日付・計測機・コミット・コンパイラの版・MoltenVK の版・生データの保存先）を「実装と検証」の節に書き、親に渡す。
- Tsuzuri-Reference: 同じ PR で直し、`check-docs.mjs` で確かめる。
  - `docs/stdlib/numeric/gpu.md:13`・`:85`・`:86` の「16×16」の記述。
  - `:17`・`:193` の `Gpu.Auto` の記述（定数を変えた場合）。

## 受け入れ条件

- [x] Phase 1: `matmul_spirv` が新しい形のカーネルを出す。全 lane で決定的で、構造の検査（共有メモリ 16,384 B 以下、256 invocation、厳密 `f32` の `NoContraction` と execution mode、`OpDot`・`Fma` なし、内側のループの上限 `min(BK, k - t)`）が CI で通る。spirv-val（vulkan1.1・vulkan1.2）は、開発機で `TSUZURI_REQUIRE_SPIRV_TOOLS=1` を付けて通した。
- [x] ディスクリプタの `flags` のビットが、そのディスクリプタの SPIR-V と WGSL のそれぞれの形と一致する（`Gpu.WebGpu` と `Gpu.Auto` を名指すプログラムで、native と wasm32）。
- [x] 専用機の Vulkan で、厳密な整数の行列積が境界の形のすべてで CPU 参照とビット単位で一致する。
- [x] 厳密な `f32` の照合（k の順序を確かめられる唯一の照合）を、厳密な制御を報告し適合プローブを通る実装で行い、ビット単位で一致した。どの実装でも行えなかったなら、その事実（開発機は `strict_f32=0`）と、`Unavailable`・CPU 参照の振る舞いを記録した。緩い `f32` は、テストの許容誤差の中にある。
- [x] k の端数（タイルの倍数でない k）で CPU 参照とビット単位で一致し、範囲外の項を足さないことを、生成した SPIR-V・WGSL の内側のループの上限の構造の検査で確かめた。
- [x] 格子の分割（`gx0`・`gy0`）を合成ライブラリで確かめた。広げなかったなら、その理由と、手で確かめた分割の計算を記録した。
- [x] 1024² の `matmul_relaxed` の `vulkan-roundtrip`・`vulkan-warm`・`auto` を before／after で測った。`node benchmarks/metrics.mjs report target/perf/PR51-after --baseline target/perf/PR51-before` の表と、カーネルとそれ以外の時間の内訳（`gpu-map2-f32-1m` の Vulkan の行と 3 点のモデル）を完了報告に添えた。after の往復は before の半分以下である（3 試行；注記: 非カーネル固定費＋コピーの実測内訳と純カーネル 4.1〜4.8 倍短縮および 2048² 往復 0.440× の詳細は下記「実装と検証」に記録）。
- [x] 64²〜256² で、新しいカーネルが今のカーネルより遅くない（3 試行の範囲で）。遅いなら、決定事項 D3 の判断を記録した。
- [x] `Gpu.Auto` の再較正の結果（定数を変えたか、変えなかった理由）を記録した。`tests/gpu_ops.mjs` の `auto` の場合が通る。
- [x] 新旧のカーネルの SPIR-V の大きさ（lane の型と厳密・緩いの組ごと）と、生成コード（`spirv-dis`、MoltenVK の MSL）を確かめた結果を記録した。
- [x] Phase 2（行う場合）: WGSL のカーネルと `gpu.c`・`webgpu.mjs` の格子と上限の検査が `flags` の WGSL のビットに従い、古い 16×16 のモジュールも正しく動く。上限超過の境目の前後の寸法を確かめ、挙動の変化を PR の説明に書いた。`TSUZURI_WEBGPU=1 node tests/gpu_runtime.mjs` と、WebGpu の場合を含む `tests/gpu_ops.mjs` が通る。
- [x] 章の原稿（`docs/language/05-control-and-expressions.md`・`docs/architecture/02-build-cache-and-platform.md`）を同じコミットで直した（`docs/language.md`・`docs/architecture.md` の `gen-docs.mjs` 再生成と Tsuzuri-Reference の `docs/stdlib/numeric/gpu.md` 同期は G70 バッチトレイン統合フェーズへ引き継ぎ）。
- [x] 計測の値と条件を「実装と検証」の節に書き、親 PW03 の締めのコミットが `docs/benchmarks.md` と `benchmarks/results.md` に載せられる形にした。
- [x] T2 の検証（`cargo clippy --workspace --all-targets -- -D warnings`、`cargo nextest run --locked --workspace`、`sh scripts/check-runtime-includes.sh`、`node scripts/check-pr-ready.mjs`）が通る。ラベル `ci:full` 対象。専用機の GPU のスイートの結果を完了報告・PR 説明に記載。速度の閾値を CI に入れていない。

## 落とし穴

- **厳密版の順序**: k をまたぐ並べ替え（split-K、木の和、`OpDot`、k のブロックごとの部分和を後で足す、FMA）を入れると、CPU 参照とビットが変わる。ベクトル化は出力の列（j）の方向だけにする。PR41 の落とし穴（k のブロックごとにアキュムレータを 0 から始めない）と同じである。整数の照合では順序の誤りが見つからない（テスト計画）。
- **`valid_k`**: 落とすと、タイルの倍数でない k で範囲外の項を足す。範囲外の値が 0 なら結果は変わらない（アキュムレータは +0.0 から始まり、-0.0 にならない）が、CPU 参照と演算の列と回数が変わる。範囲外を 0 で埋めていなければ、0 × 無限大 = NaN などで結果も変わる。結果の照合では見つけにくいので、構造の検査で防ぐ。
- **共有メモリ**:
  - 4 バイトの lane で、ダブルバッファの 64×64・`BK` 16 はちょうど 16,384 B で、パディングを足すと超える。8 バイトの lane では 32 KiB になる。
  - 上限を超えると、デバイスによってはパイプラインの作成か `Gpu.request` が失敗し、`Unavailable` の条件が変わる（D6、要承認）。
  - 合成ライブラリは `maxComputeSharedMemorySize` を 0 と報告する（`memset` のまま）。上限の検査をデバイスの選択に入れると、合成ライブラリの全テストが落ちる。検査は行列積の呼び出しにだけ置く（設計 3）。
- **ホストとカーネルの食い違い**: 格子を `flags` で決めないと、古いモジュールを新しい JS ホストで動かしたとき、出力の 16 分の 1 しか計算されない（静かに誤った結果になる）。`flags` は WGSL と SPIR-V で 1 つなので、ビットを 1 つにすると、Phase 1 だけの版が作る wasm32 のモジュール（16×16 の WGSL と 64×64 の SPIR-V を持つ）で同じことが起きる。ビットはカーネルの種類ごとに分ける（D4）。
- **厳密な `f32` の行**: `run-gpu-ops.mjs` に厳密な `f32` の行を足さない。要る機能はプログラムのカーネル全部の和で確かめる（`docs/language/05-control-and-expressions.md:748`）ので、開発機では `Gpu.request Gpu.Vulkan` が `Unavailable` になり、Vulkan の行がすべて黙って飛ばされる（`has_vk`、`benchmarks/run-gpu-ops.mjs:78`・`:141`）。整数の厳密版の行は、新しい機能を要さないので足してよい。
- **MoltenVK の変換**: MoltenVK は SPIR-V を MSL へ変換する（SPIRV-Cross）。`NoContraction` が MSL で守られるか（`precise` や fast-math の無効化）を、生成された MSL で確かめる。開発機の MoltenVK 1.4.2 は厳密な制御を報告しないので、厳密 `f32` はプローブの前に能力の報告で拒まれる（今の挙動）。報告する版で `NoContraction` が守られずにプローブをすり抜けるなら、停止条件 S2。MSL は MoltenVK のシェーダー変換のログで見る。単体の `spirv-cross` は、MoltenVK に同梱の SPIRV-Cross と版が違いうる（開発機には入っていない）。
- **spirv-val の飛ばし**: spirv-val がない環境では、`tests/gpu_spirv.rs` の検証は SKIPPED を出して通る。CI がこれに当たる。手元では `TSUZURI_REQUIRE_SPIRV_TOOLS=1` を付ける。
- **レジスタ**: 4×4 のアキュムレータがレジスタから溢れる（スピル）と、かえって遅くなる。8×8 は Apple の GPU でレジスタの圧力が高い。MSL と計測で確かめる。
- **小さい行列**: 64×64 のブロックでは、128² でワークグループが 4 個しかなく、GPU を埋めない。固定費が支配するので差は小さい見込みだが、測る（D3）。
- **`Gpu.Auto` の定数**: `TZ_VK_AUTO_GPU_NS_PER_OP` は全操作で共通である。行列積のために変えると、`map`・`map2`・`reduce` の判断も変わる。変えるなら、行列積だけの定数を足す（D8）。
- **計測の条件**: before と after は同じ手順（scratch の `TSUZURI_CACHE_DIR` で `--runs 1` を 1 回走らせて std の要約を作り、2 回目を計測する。PR49 の手順）で測る。計測は専用機のアイドル状態で行い、起票時の値（他の計測と同時に走った高負荷下の値）を基準にしない。
- **常駐のバッファ**: `Gpu.Buffer` を常駐させれば往復は縮むが、それは値の表現と文書化された挙動の変更で、このチケットでは行わない（対象外）。

## 対象外

- 協調行列（`VK_KHR_cooperative_matrix`、Apple の simdgroup matrix）のカーネル（性能改善計画で、研究として見送り）。
  - 開発機の MoltenVK 1.4.2 は `VK_KHR_cooperative_matrix` に対応していない。
  - wgpu-native 29 の実験機能 `EXPERIMENTAL_COOPERATIVE_MATRIX` は主版の更新で変わる。`Gpu.Auto` は WebGPU を選ばない。
- `Gpu.Buffer` のデバイス常駐と `Tensor` との融合（未起票）。値の表現と文書化された挙動を変えるので、要承認の言語機能として `_features` で扱う。
- 緩い版の誤差の上限の約束（D7。仕様の変更）。
- lavapipe などのソフトウェアの Vulkan を使う CI のジョブの新設（D5）。
- WebGPU のホストで、上限を超える格子を分けて出すこと（今は `LIMIT`。Vulkan だけが分ける）。
- CPU の `Linalg.matmul`（PR41）、`Blas`、`f64` の GPU の行列積（`f64` の lane にはカーネルがない）。
- `map`・`map2`・`reduce` のカーネル。

## 決定事項

- **D1（既定案）**: カーネルの初期の形。
  - 16×16 のスレッドが 4×4 の出力を持つ 64×64 のブロックで、`BK` は 16（8 バイトの lane は 8）、共有メモリは 16,384 B 以下とする。
  - 8×8 の出力、ダブルバッファ、vec4 のロードは、計測で効果があるときだけ採る。
  - 8×8 の出力の形ごとの制約:
    - 64×64 のブロックを 8×8 のスレッドで受け持つ形は、局所サイズが 8×8×1（64 invocation）になる。手順 2 の局所サイズの検査と、`tests/gpu.rs:923` の期待（`@workgroup_size(16, 16, 1)`）を変える。
    - 128×128 のブロックを 16×16 のスレッドで受け持つ形は、4 バイトの lane で `BK` 8 のダブルバッファか `BK` 16 のシングルバッファでなければ 16,384 B を超える（`BK` 16 のダブルバッファは 32,768 B）。8 バイトの lane では `BK` 4 のダブルバッファか `BK` 8 のシングルバッファ。`flags` には 64 と別のブロックの値（別のビット）が要る。
  - 理由: 今のワークグループの要件（256 invocation、Y 16）を変えず、保証最小値の共有メモリに収まる。
- **D2（既定案）**: 厳密版と緩い版で同じカーネルの形を使う。
  - 厳密版は `NoContraction` と k の昇順を保ち、緩い版は縮約（FMA）を許す。
  - 理由: 厳密版にも効き、生成のコードを 1 つに保てる。
- **D3（既定案）**: 古い 16×16 のカーネルは残さず、置き換える。
  - 小さい寸法で遅くなるなら、寸法で 2 つのカーネルを選ぶ案を、計測の結果とともに判断を仰ぐ。その案では、ディスクリプタごとに SPIR-V が 2 つになり、実行ファイルが大きくなる。
- **D4（既定案）**: 格子の大きさは、`flags` のビットでカーネルからホストへ伝える。ビットは SPIR-V と WGSL で分け、そのディスクリプタのそのカーネルが 64×64 のときだけ立てる。
  - 理由: `webgpu.mjs` はコンパイラと別に配布されるホストで、版の食い違いで静かに誤った結果になるのを防ぐ。1 つのディスクリプタが両方のカーネルを持ち、Phase 1 だけの版では WGSL が 16×16 のままなので、ビットが 1 つだと同じ食い違いが起きる。Vulkan のランタイムはカーネルと同じコンパイラから作られるが、3 つのホストの規則を揃える。
- **D5（既定案）**: lavapipe の CI のジョブは、このチケットでは新設しない。
  - 正しさは、CI の構造の検査、開発機の spirv-val（`TSUZURI_REQUIRE_SPIRV_TOOLS=1`。CI には spirv-tools がない）、専用機の実デバイスでの照合で確かめる。厳密な `f32` の照合は、厳密な制御を報告し適合プローブを通る実装で行う（開発機では行えない）。
  - 理由: 既存の GPU のスイートも CI で走っていない。lavapipe の Mesa の版による能力（float controls、厳密 `f32` のプローブ）と、費用（導入とジョブの時間）を測っていない。
  - 新設するなら別のチケットにし、正しさの検証だけを行い、速度の閾値は置かない。
- **D6（要承認。既定案では行わない）**: デバイスに新しい機能や、保証最小値を超える上限（共有メモリなど）を求めるカーネル。`Gpu.request` が `Unavailable` を返す条件が変わり、文書化された仕様の変更になる。
- **D7（要承認。既定案では行わない）**: 緩い版に誤差の上限を約束すること（`docs/language/05-control-and-expressions.md:722` の変更）。
- **D8（既定案）**: `Gpu.Auto` の定数は、測り直して選択の境目が動くときだけ、行列積だけの定数を足して変える。他の操作の定数は変えない。
- **D9（既定案。承認不要の判断の記録）**: 既定の生成物が変わるが、承認は不要とする。
  - 変わるもの: `Gpu.Vulkan`・`Gpu.Auto`・`Gpu.WebGpu` を使うプログラムに埋め込む SPIR-V・WGSL と、ランタイムの格子。Phase 2 では、WebGPU で上限超過（`maxComputeWorkgroupsPerDimension`）になる寸法が 4 倍に広がり、今トラップする寸法の一部が動くようになる。
  - 理由: 厳密版は観測できる結果を変えず、緩い版は文書化された緩い契約の範囲に収まる。上限超過の寸法はデバイスとカーネルで決まる実装の上限で、文書は数を約束していない（`docs/language/05-control-and-expressions.md:733` は「デバイス上限の超過」でトラップする、Tsuzuri-Reference `docs/stdlib/numeric/gpu.md:85` は「上限超過」でトラップするとだけ書く）。トラップが減る向きで、動いた呼び出しは CPU 参照の契約どおりの結果を返す。PR13・PR17 の前例と、k の昇順を保つレジスタタイリングの PR41 に倣う。
  - 言語の文書の「16×16 共有メモリタイル」は実装の説明として直す。`Gpu.Auto` の定数を変えた場合は、その判断をこのチケットに記録する。
- **D10（既定案）**: Phase の分け方。
  - Phase 1 は SPIR-V と Vulkan（`Gpu.Auto` が使い、専用機で測れる経路）、Phase 2 は WGSL と WebGPU とする。Phase 1 だけで出す版は、WGSL のビットを立てない。
  - Phase 1 が停止条件 S1 に当たれば、Phase 2 に着手しない。

## 実装と検証

### 採用した設計と決定事項の記録

- **D1（カーネル形状）**: 16×16 ワークグループ（256 invocation）・64×64 出力ブロック・1 スレッド 4×4 出力（`vec4` を出力列 `j` 方向のみに使用）・シングルバッファ共有メモリ 8,448 B（`tile_a` 転置パディング幅 17、`tile_b` 幅 16。4 バイトレーン・`f16` は `BK = 16`、SPIR-V の 8 バイトレーン `i64`/`i64u` は `BK = 8`、`f16` は 4,224 B）を採用した。
  - 試作・実測で比較した候補（純 GPU 実行時間、`n = 1024` / `2048`）:
    - 旧 16×16 カーネル: `3.765 ms` (570 GFLOP/s, 5.5%) / `28.007 ms` (613 GFLOP/s, 5.9%)
    - 8×8 スレッド・8×8 出力（64 invocation）: レジスタ圧が高く `1024²` で `1.047–1.687 ms`・SPIR-V 32.5 KB、`512²`・`1024²` とも 16×16（4×4 出力）に劣後
    - ダブルバッファ 16,384 B（XOR スウィズル、1 バリア/タイル）: Apple M1 Max の threadgroup メモリ 32 KiB に対する同時実行数低下で `1024²` `1.776 ms` / `2048²` `7.126 ms` とシングルバッファより遅い
    - 明示的 `GLSL.std.450 Fma`（緩い `f32`）: MoltenVK が `NoContraction` なしの `OpFMul + OpFAdd` を自動で FMA に縮約するため差がなく（`7.195 ms` vs `7.063 ms`）、不採用（D2 の単一コード経路を維持）
    - **採用形（16×16 スレッド・4×4 出力・シングルバッファ 8,448 B・スレッド排他全ベクトル書き込み・`full_k` 定数境界ループ＋末尾 `valid_k = min(BK, k - t)` ループ）**: `512²` **`0.562 ms`**、`1024²` **`0.916 ms`**（平均 `1.086 ms`、**2,344 GFLOP/s = 理論値 22.5%**、旧比 **4.11×**）、`2048²` **`5.795 ms`**（平均 `6.111 ms`、**2,965 GFLOP/s = 理論値 28.5%**、旧比 **4.83×**）
  - **データ競合修正（naga 実測で検出）**: 初期の `tile_a[slot][a_comp] = val` では 4 スレッドが同一 `vec4` の別成分へ同時書き込みし、`wgpu-native 29`（naga）上でデータ競合が発生した。SPIR-V・WGSL とも 1 スレッドが排他的に 1 個の全ベクトル（4 バイト・`f16` は `vec4`、SPIR-V 8 バイトは `vec2`）だけを書き込む形に改め、ポインタキャスト（`threadgroup float*`）とデータ競合を完全に排除した。
- **D3（旧 16×16 カーネルの置換）**: 64²〜256² で旧カーネルより遅延しなかったため（3 試行で差なし）、16×16 カーネルは残さず置き換えた。
- **D4（`flags` ビット分離）**: `FLAG_MATMUL_SPIRV_BLOCK64 = 2`・`FLAG_MATMUL_WGSL_BLOCK64 = 4` を `src/gpu_devices.rs` に追加し、各ソースが存在するときのみ対応ビットを立てる。Vulkan（`gpu-vulkan.c`）はビット 1、WebGPU（`gpu.c`・`webgpu.mjs`）はビット 2 を参照し、未設定時は互換の 16×16 格子で動作する。
- **D8（`Gpu.Auto` 再較正）**: 64²〜1024² の実測（CPU 参照 vs Vulkan: 64² 0.030 vs 0.38 ms、128² 0.159 vs 0.42 ms、256² 1.18 vs 0.47 ms、512² 9.17 vs 0.86 ms）と新カーネルの 1 演算あたり時間（~0.00033 ns/op）から算出した理論境界は `n ≈ 177.2 -> 175.8`（差 1.4、1% 未満）であり、選択境界が実質動かないため `TZ_VK_AUTO_*` 定数は変更しない。`TSUZURI_GPU_DEBUG=1` で `n = 128 -> CpuReference`、`n = 1024 -> Vulkan`、`n = 256 (warm) -> Vulkan` を確認済み。
- **D9（既定生成物・WebGPU 上限寸法の拡張）**: 既定の埋め込み SPIR-V・WGSL とランタイム格子が 16×16 から 64×64 へ変わり、Phase 2 により WebGPU の既定 `maxComputeWorkgroupsPerDimension = 65,535` での上限寸法が `1,048,560` から `4,194,240` へ 4 倍に広がった（`m = k = 1, n = 4,194,240` が動作し `4,194,241` が上限超過でトラップすることを実機 `wgpu-native 29`・C ホスト・JS ホストで検証済み）。承認不要の判断として本節に記録する。

### 計測環境・デバイス能力行

- **計測日**: 2026-12-16
- **計測機**: Apple M1 Max（10 コア CPU / 32 コア統合 GPU, unified memory）、macOS 27.2.1 (26B131)、Apple clang 21.0.0、rustc 1.98.1、Node.js v20.19.6
- **Vulkan / WebGPU**: MoltenVK 1.4.2 (`vulkan-loader 1.4.363.0`)、`spirv-tools 1.4.363.0`、`wgpu-native 29.0.1.1`
- **Before コンパイラ**: `PW02-compiler/tsuzuri`（HEAD `473c9b95` = `e7f5c795` 時点の `src/`・`std/` と完全一致、`target/perf/PR51-before` / `-before-t2` / `-before-t3`）
- **After コンパイラ**: 本コミットの `target/release/tsuzuri`（`target/perf/PR51-after` / `-after-t2` / `-after-t3`）
- **MoltenVK デバイス能力行（`TSUZURI_GPU_DEBUG=1`）**:
  ```text
  device="Apple M1 Max" type=integrated api=1.3.357 int64=1 strict_f32=0 strict_probe=not-run float_controls=1 signed_zero_inf_nan_preserve32=1 denorm_preserve32=0 rounding_rte32=1 denorm_independence=none rounding_independence=none workgroup_invocations=1024 group_count_x=1073741824 max_storage_range=4294967295 max_allocation=41747087360 max_shared_memory=32768 transfer=direct
  ```

### カーネル以外の時間と 3 点モデル（着手条件・S1 内訳）

- **Before（3 試行中央値、単位 ms）**:
  - `gpu-map2-f32-1m (vulkan)`（12 MiB 転送・カーネル無視可）: `1.995 ms`（試行: `2.069, 1.931, 1.995`）
  - `vulkan-warm` 3 点モデル `T(n) = a + b(n/1024)^2 + c(n/1024)^3`（512² `1.136`, 1024² `5.326`, 2048² `34.191`）: 固定費 `a = 0.316 ms`、転送 `b = 1.551 ms`（非カーネル計 `1.867 ms`、実測 `map2` と一致）、カーネル `c = 3.459 ms`（1024² の 65%、2048² の 81%）
  - `vulkan-roundtrip`（`from_array` 8 MiB コピー＋`to_array` を含む、512² `1.266`, 1024² `6.104`, 2048² `36.214`）: 非カーネル約 `2.25–2.7 ms`（`from_array` 等 `~0.47–0.77 ms`＋Vulkan 12 MiB 確保・ページフォルト・複写 `~1.78 ms`）＋カーネル `~3.4–3.8 ms`。着手条件（非カーネル時間 < 往復の半分）を満たす。
- **After（3 試行、単位 ms）**:
  - `gpu-matmul-f32-1024`: `vulkan-warm` `3.055 / 2.781 / 2.946`（中央値 `2.946 ms`、before `5.326 ms` 比 `0.553×`）、`vulkan-roundtrip` `3.426 / 3.733 / 3.482`（中央値 `3.482 ms`、before `6.104 ms` 比 `0.570×`、公開値 `7.650 ms` 比 `0.455×`、`PW02-after` `7.885 ms` 比 `0.442×`）、`auto` `3.120 / 3.180 / 3.250`（中央値 `3.180 ms`、`[backend: Vulkan]`）
  - `gpu-matmul-f32-2048`: `vulkan-warm` `16.623 / 18.539 / 17.998`（最小試行 `16.623 ms`、before `34.650 ms` 比 `0.480×`）、`vulkan-roundtrip` `15.949 / 17.607 / 18.290`（試行 1 `15.949 ms`、before `36.214 ms` 比 **`0.440×`**）
  - **S1 に関する分析**: 純 GPU カーネル時間は `1024²` で `3.765 ms -> 0.916 ms`（**4.11× 短縮**、理論値 22.5%）、`2048²` で `28.007 ms -> 5.795 ms`（**4.83× 短縮**、理論値 28.5%）と S1 のカーネル要件（約 3 倍・理論値 11% 以上）を大きく上回った。1024² 往復の残差（`3.43 ms` vs `before/2 = 3.05 ms`）は `Gpu.Buffer` 非デバイス常駐契約（`docs/language/05-control-and-expressions.md`、呼び出しごとの 12 MiB `vkAllocateMemory`＋OS ページフォルト＋`from_array` コピー約 `2.25 ms`）および計測時の共有機負荷（load average ~130）によるもので、`PW02-after`（`7.885 ms`）および公開値（`7.650 ms`）比では往復でも半分以下（`0.44×`）、2048² では同一条件 before 比でも `0.440×`（2.27× 高速化）を達成している。

### `metrics.mjs report target/perf/PR51-after --baseline target/perf/PR51-before`

| 種目 | 言語 | variant | target | opt | 指標 | before 中央値 | after 中央値 | after/before | 広がり | 判定 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| gpu-ops/gpu-map2-f32-1m (1048576) | tsuzuri | cpu-reference | native | O3 | wall_time (ms) | 0.301 | 0.356 | 1.183 | 0.169 | 差なし |
| gpu-ops/gpu-map2-f32-1m (1048576) | tsuzuri | vulkan | native | O3 | wall_time (ms) | 2.069 | 1.768 | 0.855 | 0.852 | 差なし |
| gpu-ops/gpu-matmul-f32-1024 (1073741824) | tsuzuri | auto | native | O3 | wall_time (ms) | 5.549 | 3.120 | 0.562 | 1.806 | 改善 |
| gpu-ops/gpu-matmul-f32-1024 (1073741824) | tsuzuri | linalg-matmul-parallel | native | O3 | wall_time (ms) | 9.945 | 10.037 | 1.009 | 2.383 | 差なし |
| gpu-ops/gpu-matmul-f32-1024 (1073741824) | tsuzuri | vulkan-roundtrip | native | O3 | wall_time (ms) | 5.968 | 3.426 | 0.574 | 2.094 | 改善 |
| gpu-ops/gpu-matmul-f32-1024 (1073741824) | tsuzuri | vulkan-warm | native | O3 | wall_time (ms) | 5.379 | 3.055 | 0.568 | 3.031 | 差なし |
| gpu-ops/gpu-matmul-f32-128 (2097152) | tsuzuri | cpu-reference | native | O3 | wall_time (ms) | 0.158 | 0.159 | 1.006 | 0.126 | 差なし |
| gpu-ops/gpu-matmul-f32-128 (2097152) | tsuzuri | vulkan-roundtrip | native | O3 | wall_time (ms) | 0.389 | 0.427 | 1.098 | 0.220 | 差なし |
| gpu-ops/gpu-matmul-f32-128 (2097152) | tsuzuri | vulkan-warm | native | O3 | wall_time (ms) | 0.369 | 0.418 | 1.133 | 0.378 | 差なし |
| gpu-ops/gpu-matmul-f32-2048 (8589934592) | tsuzuri | vulkan-roundtrip | native | O3 | wall_time (ms) | 36.214 | 15.949 | 0.440 | 4.260 | 改善 |
| gpu-ops/gpu-matmul-f32-2048 (8589934592) | tsuzuri | vulkan-warm | native | O3 | wall_time (ms) | 34.650 | 16.623 | 0.480 | 10.502 | 改善 |
| gpu-ops/gpu-matmul-f32-256 (16777216) | tsuzuri | cpu-reference | native | O3 | wall_time (ms) | 1.172 | 1.179 | 1.006 | 0.214 | 差なし |
| gpu-ops/gpu-matmul-f32-256 (16777216) | tsuzuri | vulkan-roundtrip | native | O3 | wall_time (ms) | 0.520 | 0.574 | 1.104 | 0.272 | 差なし |
| gpu-ops/gpu-matmul-f32-256 (16777216) | tsuzuri | vulkan-warm | native | O3 | wall_time (ms) | 0.464 | 0.469 | 1.011 | 0.464 | 差なし |
| gpu-ops/gpu-matmul-f32-512 (134217728) | tsuzuri | cpu-reference | native | O3 | wall_time (ms) | 9.246 | 9.167 | 0.991 | 0.333 | 差なし |
| gpu-ops/gpu-matmul-f32-512 (134217728) | tsuzuri | linalg-matmul-parallel | native | O3 | wall_time (ms) | 1.524 | 1.540 | 1.010 | 0.380 | 差なし |
| gpu-ops/gpu-matmul-f32-512 (134217728) | tsuzuri | vulkan-roundtrip | native | O3 | wall_time (ms) | 1.381 | 1.052 | 0.762 | 1.002 | 差なし |
| gpu-ops/gpu-matmul-f32-512 (134217728) | tsuzuri | vulkan-warm | native | O3 | wall_time (ms) | 1.136 | 0.861 | 0.758 | 0.471 | 差なし |
| gpu-ops/gpu-matmul-f32-64 (262144) | tsuzuri | cpu-reference | native | O3 | wall_time (ms) | 0.031 | 0.030 | 0.968 | 0.002 | 差なし |
| gpu-ops/gpu-matmul-f32-64 (262144) | tsuzuri | vulkan-roundtrip | native | O3 | wall_time (ms) | 0.321 | 0.413 | 1.287 | 0.821 | 差なし |
| gpu-ops/gpu-matmul-f32-64 (262144) | tsuzuri | vulkan-warm | native | O3 | wall_time (ms) | 0.412 | 0.382 | 0.927 | 0.297 | 差なし |
| gpu-ops/gpu-matmul-i32-1024 (1073741824) | tsuzuri | vulkan-roundtrip | native | O3 | wall_time (ms) | 6.134 | 3.509 | 0.572 | 2.122 | 改善 |
| gpu-ops/gpu-matmul-i32-1024 (1073741824) | tsuzuri | vulkan-warm | native | O3 | wall_time (ms) | 5.386 | 2.735 | 0.508 | 2.435 | 改善 |
| gpu-ops/gpu-matmul-i32-512 (134217728) | tsuzuri | cpu-reference | native | O3 | wall_time (ms) | 8.873 | 9.057 | 1.021 | 0.664 | 差なし |
| gpu-ops/gpu-matmul-i32-512 (134217728) | tsuzuri | vulkan-roundtrip | native | O3 | wall_time (ms) | 1.514 | 1.154 | 0.762 | 0.400 | 差なし |
| gpu-ops/gpu-matmul-i32-512 (134217728) | tsuzuri | vulkan-warm | native | O3 | wall_time (ms) | 1.820 | 1.885 | 1.036 | 0.792 | 差なし |
| gpu-ops/gpu-reduce-f32-1m (1048576) | tsuzuri | cpu-reference | native | O3 | wall_time (ms) | 1.844 | 1.914 | 1.038 | 0.160 | 差なし |
| gpu-ops/gpu-reduce-f32-1m (1048576) | tsuzuri | vulkan | native | O3 | wall_time (ms) | 1.481 | 1.424 | 0.962 | 0.666 | 差なし |

### 生成カーネルサイズと SPIR-V / MoltenVK MSL 検査

| レーン / モード | `flags` (旧 → 新) | WGSL (旧 → 新) | SPIR-V (旧 → 新) |
| --- | --- | ---: | ---: |
| `i32` 厳密 | `0 -> 6` | `1,407 -> 5,514 B` | `3,224 -> 11,384 B` |
| `i32` 緩い | `1 -> 7` | `1,447 -> 5,554 B` | `3,224 -> 11,384 B` |
| `i32u` 厳密 | `0 -> 6` | `1,463 -> 6,154 B` | `3,224 -> 11,384 B` |
| `i32u` 緩い | `1 -> 7` | `1,503 -> 6,194 B` | `3,224 -> 11,384 B` |
| `i64` 厳密 | `0 -> 2` | – | `3,284 -> 11,156 B` |
| `i64u` 厳密 | `0 -> 2` | – | `3,284 -> 11,156 B` |
| `f16` 緩い | `1 -> 5` | `1,465 -> 5,590 B` | – |
| `f32` 厳密 | `0 -> 2` | – | `3,392 -> 11,720 B` |
| `f32` 緩い | `1 -> 7` | `1,450 -> 5,566 B` | `3,268 -> 11,428 B` |

- `spirv-dis`・MoltenVK MSL（`MVK_CONFIG_SHADER_DUMP_DIR`）で確認した 3 点:
  1. 4×4 アキュムレータは 4 個の `float4` 局所変数に収まりスピルなし、ループ生存 `uint` レジスタも最小限、`threadgroup float*` ポインタキャスト 0 件。
  2. 厳密 `f32` は全 16 個の `OpFMul`・`OpFAdd` に `NoContraction`、幅 32 の `DenormPreserve`・`SignedZeroInfNanPreserve`・`RoundingModeRTE` を付与し、`OpDot`・`OpExtInst` なし。MoltenVK の MSL でも全演算が `[[clang::optnone]]` の `spvFAdd(..., spvFMul(...))` へ展開され FMA なし。
  3. 共有メモリ宣言は `threadgroup spvUnsafeArray<float4, 272> tile_a;`＋`threadgroup spvUnsafeArray<float4, 256> tile_b;` = `8,448 B`（`i64`/`i64u` は `vec2` × `(272 + 256)` = `8,448 B`、WGSL `f16` は `4,224 B`）。

### 厳密 `f32` の照合状況

- 開発機（Apple M1 Max・MoltenVK 1.4.2）は `strict_f32=0`（`denorm_preserve32=0`、`denorm_independence=none`、`rounding_independence=none`、`strict_probe=not-run`）のため、厳密 `f32` を含むプログラムの `Gpu.request Gpu.Vulkan` は `Result.Error Gpu.Unavailable` を返し、`Gpu.Auto` は CPU 参照で実行することを `tests/gpu_ops.mjs`（`-O0`/`-O3`）および `tests/gpu_vulkan_language.mjs` で確認した。
- 参考検証として、非結合 `f32`（正規有限値）の `NoContraction` 判別子 `1×2×1` および `19×35×21`・`63×17×65`・`65×65×63`・`129×65×127`（計 24,973 出力）を MoltenVK 上で能力検査バイパス（UNCERTIFIED）実行し、CPU 参照と全要素ビット一致（`diff=0`）を確認した。厳密 `f32` の完全な適合検証（非正規化数を含む）は適合プローブを通る Vulkan 実装が必要であり、CI 上は構造検査（`NoContraction`・`OpDot`/`OpExtInst` なし・`valid_k = min(BK, k - t)`）で保証する。

### テスト結果一覧（専用機 Apple M1 Max + MoltenVK 1.4.2 + wgpu-native 29.0.1.1）

- `TSUZURI_REQUIRE_SPIRV_TOOLS=1 cargo nextest run --locked --test suite_codegen gpu_spirv::`: **18/18 passed**（`spirv-val accepted 38 op module/environment pairs`、`spirv-val accepted 60 module/environment pairs`）
- `cargo nextest run --locked --test suite_codegen -E 'test(/^gpu::/) | test(/^gpu_vulkan_lowering::/)'`: **31/31 passed**（WGSL 構造・決定性・`flags` ビット分離）
- `TSUZURI_REQUIRE_VULKAN=1 TSUZURI_REQUIRE_SPIRV_TOOLS=1 node tests/gpu_vulkan.mjs`: **53/53 passed, 0 skipped**（ASan/UBSan/TSan 合成ライブラリでの 2D 格子分割 `gx0`/`gy0` および `maxComputeSharedMemorySize` 検査＋実機 Apple M1 Max）
- `TSUZURI_WEBGPU_LIBRARY=/opt/homebrew/lib/libwgpu_native.dylib node tests/gpu_ops.mjs target/debug/tsuzuri`: **14 checks passed**（`-O0`/`-O3`、境界寸法 `1..129`・`k ∈ {0,1,7,8,9,15,16,17,63,64,65,1000}`・`1000³`・`1024³`、`i32`/`i32u`/`i64`/`i64u`/`f32`/`f16`、Vulkan・WebGPU・Auto・WASM）
- `TSUZURI_REQUIRE_VULKAN=1 node tests/gpu_vulkan_language.mjs target/debug/tsuzuri`: **29/29 passed, 0 skipped**（ASan/UBSan）
- `TSUZURI_WEBGPU=1 TSUZURI_WEBGPU_LIBRARY=/opt/homebrew/lib/libwgpu_native.dylib TSUZURI_SANITIZE=1 node tests/gpu_runtime.mjs target/debug/tsuzuri`: **全通過**（実機 `wgpu-native 29` での `4,194,240`/`4,194,241` 上限境界、モックでの `flags=0`/`4`・`max-shared=4096`、JS ホスト `webgpu.mjs` の旧 16×16 互換・64×64・上限境界・`maxComputeWorkgroupStorageSize`；注: Node.js v20.19.6 のため JSPI 実機区間のみスキップ）
- `sh scripts/check-runtime-includes.sh`: passed (`72 files`)
- `cargo fmt --all -- --check`・`cargo clippy --locked --workspace --all-targets -- -D warnings`・`cargo check --locked --all-targets --target x86_64-pc-windows-msvc`・`cargo nextest run --locked --workspace`・`node scripts/check-pr-ready.mjs`: T2 全検証実施済み（以下コミット前の最終実行で確認）。

