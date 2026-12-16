# PB49: 支配的なコード生成ユニットを決定的に分割し、`-O3` ビルドの critical path を短くする（PB46 の後の再計測で可否を決める）

| 項目 | 内容 |
| --- | --- |
| ID | PB49 |
| 分類 | ビルド速度（ThinLTO のコード生成ユニットの分割） |
| 優先度 | P2（PB46 の後の再計測で可否を決める条件付きの施策。効果は再計測まで見込みに含めない。効くのは ThinLTO を使うビルド（system clang の自動 ThinLTO と、明示の `--lto thin`）だけで、VSIX の同梱ツールチェーンの既定の `-O3` は単一モジュールなので効かない） |
| 規模 | L（Phase 1 の再計測・判定・試作だけで終わる場合は M） |
| 依存 | [PW02](PW02-wave2-runtime-and-formatter-measures.md), [PB46](PB46-fixed-array-init-direct-lowering-for-all-lengths.md), [PX05](PX05-benchmark-cache-conditions-and-build-rebaseline.md), [PB43](PB43-embedded-ir-runtime-reachability-pruning-and-auto-thinlto-release.md), [PB37](PB37-default-fast-backend-bundle-and-adaptive-thinlto-buckets.md) |
| 後続 | [PW03](../PW03-wave3-conditional-measures-after-remeasurement.md), [PB48](../PB48-numeric-runtime-family-partition-for-embedded-builds.md), [PB50](../PB50-finer-thinlto-partitions-for-edit-rebuilds.md) |
| 関連 | [PB13](PB13-parallel-thinlto-and-lto-cache.md), [PB07](PB07-incremental-codegen.md), [GA21](../../_features/_completed/GA21-language-docs-call-lto-full-the-default-despite-auto-thinlto.md), [GA18](../../_features/_completed/GA18-cache-lock-left-by-interrupted-store-blocks-key-for-thirty-days.md), [PR53](../PR53-closed-world-dyn-devirtualization.md) |
| 親 | [PW03](../PW03-wave3-conditional-measures-after-remeasurement.md) |
| 状態 | done |
| 起票 | 2026-12-14（性能改善計画（改訂 2）の独立検証に基づく起票。HEAD `81f331fe`）。2026-12-15 に、独立したレビュアーのレビューと、それに基づく修正を受けた |
| 承認 | 要（D1: 自動 ThinLTO と明示の `--lto thin` の既定の分割を変える。ThinLTO を使うかの判定と LTO の方式は変えない（D2・対象外）。PB07 の D1・PB37 の D2 の前例と、PB13 の実行性能ゲート。Phase 1 の再計測・判定・試作は承認不要） |
| 改善する劣位 | regex・deflate の `-O3` ビルドでは、1 つのコード生成ユニットが IR の 48〜61% を持ち、その ThinLTO の pre-link（約 0.5 s）とリンクの中のバックエンドが直列の critical path になっている（起票時、PB46 の前、system clang の自動 ThinLTO、高負荷下の実測）。PB46 の後はこのユニットが縮む（regex の bitcode 485,440 → 154,928 B、実測モデル）ので、劣位が残るかは再計測で決める |
| 手本にする既存実装 | ThinLTO の分割（`src/llvm_split.rs` の `place` `:1303-1335`、`bucket_mod` `:1617-1624`、`strongly_connected` `:1169-1171`）、IR の量だけから決めるバケット（`src/driver/units.rs:113-135`）、自動 ThinLTO の判定（`src/driver.rs:5517-5535`）とトラップの番号付け（`:4352-4378`）、決定性のテスト（`tests/lto.rs:1887-1965`）、編集の局所性のテスト（`tests/codegen_units.mjs:1409-1440`）、PB13 の実行性能ゲートの計測方法 |
| 主な影響ファイル | `src/llvm_split.rs`, `src/driver/units.rs`, `src/driver.rs`, `tests/lto.rs`, `tests/codegen_units.mjs`, `docs/architecture/02-build-cache-and-platform.md`, `docs/language/01-overview-and-declarations.md` |
| 計測対象 | `benchmarks/run-algorithm.mjs`（regex・deflate・dijkstra の `-O3` ビルド時間、サイズ、実行速度）、`benchmarks/run-build.mjs` の `build-std-warm`（PX05。合成 20・200 モジュールの `-O3`）、clang のラッパーで記録するユニットごとの pre-link とリンクの時間（内訳だけに使う）、`clang -ftime-trace` の関数ごとの費用、1 行の編集の後の `-O3` 再ビルド、PB13 の実行性能ゲート（`benchmarks/` の各スイートの単一モジュール比） |

## 実装者向け早見

- Wave 3 の子チケット（親は [PW03](../PW03-wave3-conditional-measures-after-remeasurement.md)）。実装は Wave の単位で進め、Wave 3 で選んだ子チケットを 1 つのバッチトレインの PR（AGENTS.md の CI 節、G70）にまとめる。このチケットは 1 つの自己完結したコミットで載せ、最後に PW03 の締めくくりのコミットが続く。
- このチケットは Wave 2 の親 PW02 と PB46 に依存するので、`node scripts/repo-kb.mjs train` は Wave 2 が閉じた後にだけこのチケットを選ぶ。Wave 3 では、`src/driver.rs`・`src/driver/units.rs`・`src/llvm_split.rs` などを共有する子チケットと同じレーンに入る（レーンの構成は PW03 の設計）。レーンの中ではこのチケットを PB48・PB50 より先に進める（PW03 の模擬の順では PR52 → PR53 → PR54 の後の 4 番目）。PB48・PB50 はこのチケットを弱い依存に持つので、`repo-kb train` はこのチケットを両者より先に並べる（弱い依存は着手を止めない）。
- 最初の仕事はコードではなく再計測（Phase 1）である。PB46 で支配ユニットが大きく縮むので、分割で縮められる時間が残っているかを確かめ、残っていなければ計測の記録を書いて `rejected` で閉じる（D4）。
- 範囲: ThinLTO（`--lto` を指定しない `-O2`／`-O3` の自動 ThinLTO と、明示した `--lto thin`）のユニットの分け方。効くのは ThinLTO を使うビルドだけで、VSIX の同梱ツールチェーンの既定の `-O3`（自動 ThinLTO を使わない。`src/driver.rs:2265-2269`）には効かない（明示の `--lto thin` には効く）。`-O0` の codegen units（PB07）、`--lto full`、`-g` のビルドと、ThinLTO を使うかの判定（閾値 192 KiB、既定の LTO の方式、同梱ツールチェーンの除外）は変えない（対象外）。
- 最初に読む: `src/llvm_split.rs:1-25`（分割の規則）と `place`（`:1303-1335`）、`src/driver/units.rs:113-135`、`src/driver.rs:4352-4378` と `:5517-5535`、`tests/lto.rs:1887-1965`、`tests/codegen_units.mjs:1409-1440`。
- 決定性と健全性に関わるので、PR の前に独立したレビュアーのレビューを 1 回受ける（PW03 の手順 4）。

## 目的

PB46 の後でも 1 つのコード生成ユニットが `-O3` ビルドの critical path を決めているかを再計測で確かめる。決めている場合に限り、そのユニットを決定的に分けて、ビルド時間を短くする。決めていなければ、計測の記録を残して `rejected` で閉じ、同じ提案の繰り返しを防ぐ。

## 着手条件と停止条件

### 着手条件

- PW02 が `done` で、Wave 2 の after（`target/perf/PW02-after`）が記録されていること。PB46 が `done` であること。
- 計測は PX05 で是正した条件（std とランタイムのキャッシュは warm、プロジェクトはコールド。PX05 の `copyStdCache` で標本ごとに作る）と、専用の計測機のアイドル状態で行う。速度の閾値を共有 CI の合否にしない（AGENTS.md）。
- 着手直前の release のコンパイラを `target/perf/PB49/tsuzuri-before` に複写し、before を `target/perf/PB49-before` に保存していること（手順 1、GUIDE §14）。
- Phase 2 に進む前に、D1 の承認（または委任による決定）が記録されていること。Phase 1 は承認なしで進めてよい。

### 停止条件

- **S1**: Phase 1 の再計測が D4 の試作に進む条件を満たさない場合。Phase 2 に進まず、計測の表と理由を書いて `rejected` にする（手順 5）。
- **S2**: 分割の結果が、ホストの CPU 数・スレッド数・キャッシュの状態（空・温まった。温まったキャッシュは 1 回ビルドしたキャッシュから whole-build の項目だけを消したもので、テスト計画 1 で定める）・計測した時間に依存する場合（PB37・PB43 の停止条件 S2。`tests/lto.rs:1887-1965`）。`--no-cache` は埋め込みランタイムの経路になり、HEAD でも IR と実行ファイルが変わる（`src/driver.rs:4391-4401`）ので、比べるのはキャッシュあり同士にする。
- **S3**: `benchmarks/` のどれかのベンチの実行速度が、単一モジュール（`--lto full`）または現在の分割より有意に遅くなる場合（PB13 の実行性能ゲート）。
- **S4**: 閾値（D3 の (a) の判定と k の段階）をまたがない 1 モジュールの編集の後の `-O3` 再ビルドが遅くなる、または再コンパイルされるユニットが増える場合（`tests/codegen_units.mjs:1409-1440` の性質）。閾値をまたぐ編集で作り直す下位ユニットの数は、テスト計画 3 で記録する。
- **S5**: 現在の分割（HEAD の規則）と新しい分割のあいだで、Stable の番号、`--trap-info` の表、`.trap.json` がバイト単位で変わる場合。または、ユニットに分けるビルドで Dense の番号が選ばれる場合。逆の組み合わせ（Stable の番号で単一モジュールになるビルド）は HEAD でも起こり、害はない（現状と計測の「分割の仕組み」）。
- **S6**: D1 が承認されない場合。Phase 2 を行わず、Phase 1 の記録を残して `blocked`（理由と、次に判断する時機）にする。`todo` のままにすると `repo-kb train` が選ぶ。承認しないと決まった場合は、記録を残して `rejected` にする。

## 現状と計測

起票時の調査（2026-12-14、HEAD `81f331fe`、PB46 の前）の条件: Apple M1 Max（10 コア、64 GiB）、macOS 27.2、Apple clang 21（`/usr/bin/clang`。system clang の構成）、`target/release/tsuzuri`（`2026.12.14+stable.1`）、`-O3 --cpu generic --no-kg`。時間は、複数の計測が同時に走る高負荷下（負荷平均 9〜30）で変種を交互に 3 回実行した値で、絶対値は暫定である。判断には相対差だけを使い、Phase 1 で取り直す。

### ユニットの偏り

clang のラッパーで、`-O3 -flto=thin -c uNNNNN.ll` に渡されたユニットを記録した。deflate のユニット数は、下の確認で unit のキャッシュから数えた。

| ベンチ | ユニット数 | IR の合計（`.ll`） | 最大のユニット | 2 番目のユニット |
| --- | ---: | ---: | --- | --- |
| regex | 10 | 1,120,606 B | `u00005`: 535,434 B（47.8%）、bitcode 485,440 B | 263,684 B（23.5%） |
| deflate | 10 | 746,333 B | `u00008`: 457,896 B（61.4%）、bitcode 410,864 B | 未計測 |

- regex の `u00005` の pre-link は 0.46〜0.48 s（user）で、ほかの 9 ユニットは並列でそれぞれ 0.19 s 以下。ThinLTO のリンクは 2.35〜2.68 s（wall）・2.96〜2.97 s（user）で、user / wall が 1.1〜1.3 なので、ほぼ 1 本のバックエンドが律速している。
- deflate の `u00008` の pre-link は 0.46 s（user）だが、`u00000`（54,352 B）は 0.61 s（user）かかった。IR のバイト数はコンパイル時間の代理として当てにならない。リンクは 1,121 ms（wall）・1.43 s（user）。
- 支配ユニットの中身（2026-12-15 の確認。同じコンパイラで空の `TSUZURI_CACHE_DIR` に regex・deflate を `-O3 --cpu generic --no-kg` でビルドし、`<cache>/units/` の bitcode を `llvm-dis`（LLVM 21）で読んで、`define` の名前を数えた）:
  - regex: 最大の unit（bitcode 485,440 B）は、`RegexEngine` の 59 関数と、それだけが使う生成関数（`$builtin` 43、`Array`・`Vec` の総称関数の実体（`$mono`）12、ラムダ 4 など）からなる。1 つのモジュールの unit で、D3 の (b) に当たる。`Main` の関数は別の unit（98,688 B）にある。
  - deflate: 最大の unit（bitcode 410,864 B）は、`Deflate` の 16 関数と `Main` の 6 関数に、それらが使う生成関数（`$builtin` 32、`IO`・`Array` などの実体（`$mono`）26、ラムダ 9 など）が加わったもの。deflate のモジュール（関数の名前から数えて 12 個）はバケットの上限 8 を超えるので、モジュールはハッシュでバケットに束ねられ（`src/llvm_split.rs:2280-2282`・`:1330-1334`）、`Deflate` と `Main` が同じバケットに入った。D3 の (a) に当たる。deflate では `Main.tz` の編集でもこの unit を作り直す。
  - どちらも PB46 の前の状態なので、Phase 1 で取り直す。
- 是正前のハーネスの条件では、ビルドの中の clang の起動が次の順に直列に並んでいた: `numeric.ll` の `-O3` 1,773 ms → probe.c 79 ms → ユニットの pre-link（並列、最大の `u00005` が 703 ms）→ `runtime.c` 564 ms → oslog-darwin 72 ms → ThinLTO のリンク 2,105 ms。PX05 と PB47 の後は、ランタイムの区間が消えるか並行になり、ユニットとリンクが残る。

### 自動 ThinLTO と単一モジュール、編集の後の再ビルド

| 計測 | regex | deflate |
| --- | --- | --- |
| 剪定の後の IR | 1,106,242 B | 738,007 B |
| 自動 ThinLTO / `--lto full`（ランタイムのキャッシュは warm、3 回の中央値） | 3,457 / 3,819 ms（ThinLTO が 0.36 s 速い） | 2,568 / 2,306 ms（ThinLTO が 0.26 s 遅い、+11%） |
| 1 行の編集の後の `-O3` 再ビルド（`Main.tz:39` の `let sep` を変更） | 自動 ThinLTO（ユニットと ThinLTO のキャッシュあり）1,115〜1,178 ms（`tool.clang` 647〜678 ms）、`--lto full` 3,420 ms（`tool.clang` 3,129 ms） | 未計測 |
| 無変更の再ビルド | 21.1 ms | ― |

単一モジュールに戻すと、編集の後の再ビルドが約 3 倍遅くなる。初版の「並列度ゼロの直列二重 `-O3`」「二重 ThinLTO 830 ms（17%）」は誤りで、ユニットは `-flto=thin -c`（ThinLTO の pre-link のパイプライン。コード生成なし。`src/driver.rs:5757-5764`）で並列にコンパイルされ、2 回の完全な `-O3` が走るわけではない。単一モジュールとの差は ±10% である。

### 関数ごとの費用と、分割の効果の上限

regex の単一モジュール（1,106,242 B）を `clang -O3 -ftime-trace -ftime-trace-granularity=1000 -c` で測った。

- 3.57 s（real）・3.16 s（user）。Optimizer 2,049 ms、CodeGenPasses 1,467 ms（RA 398 ms、ISel 382 ms、scheduler 311 ms）。
- OptFunction の合計 1,407 ms のうち、`RegexEngine.compile` が 551.6 ms（39%）、`Main.main` が 178.3 ms、`$builtin.FixedArray.init.8` が 160.8 ms。
- 1 つの関数は分割で並列にできないので、最も重い関数の最適化とコード生成が、分割で縮められる時間の上限を決める。

### PB46 の後の見込み

PB46 の実測モデル（ラッパーを宛先渡し＋`alwaysinline` に書き換えた IR を、ビルドと同じ引数でリンクし直した組）では、支配ユニットの bitcode が regex 485,440 → 154,928 B、deflate 410,864 → 167,632 B に縮み、ThinLTO のリンクは 2.0〜2.5 s から 0.6〜0.7 s になる。このリンクの値は、上の「ユニットの偏り」の 2.35〜2.68 s とは別の計測の組である。regex のユニットの pre-link とリンクの合計は 3.06〜3.19 s から 0.89〜1.13 s になる。分割で縮められるのはこの残りの一部で、効果は推定していない（到達見込みに含めない）。初版の「30〜45% 短縮」は計測の裏付けがない。

### 分割の仕組み（HEAD）

- ThinLTO では、関数は名前のモジュールで決まるバケット `bucket_mod(module, limit)` に入る（`src/llvm_split.rs:1330-1334`）。上限は IR の量だけから決まり、2 MB 未満では 8 個のモジュールのバケットと 4 個の汎用のバケットである（`thinlto_buckets`、`src/driver/units.rs:127-135`）。モジュールの数が上限以下なら、モジュールごとに 1 ユニットになる（`src/llvm_split.rs:2280-2282`）。
- 1 つのソースのモジュールは必ず 1 つのユニットに入り、モジュールの中を分ける仕組みはない。呼び出しグラフの SCC（Tarjan、`:1169-1171`）は、通し番号の名前を持つ生成関数の改名と配置（`:1369`・`:1503`）だけに使う。
- 決定性（PB37・PB43 の停止条件 S2）: 閾値と分割は IR のバイト数だけから決め、ホストの CPU 数を使わない。現在のコードは満たしている（`src/driver/units.rs:113-135`。`units::jobs()` の `:187-192` は並列度だけを決める）。
- トラップの番号付け: ユニットに分けるビルドは Stable（ソースのファイルのパスと位置で番号が決まり、報告の関数はモジュールごとに 1 つ。`src/llvm_traps.rs:218-227`）、分けないビルドは Dense（出現順の通し番号）である。Stable と Dense を選ぶ `numbering`（`src/driver.rs:4352-4378`）の `auto_thin_possible`（`:4357-4370`）は、自動 ThinLTO の判定（`:5517-5535`）の条件の一部（`--lto` の明示、`-g`、最適化レベル、IR の大きさ、`is_llvm_clang_tool`、`thinlto_eligible`）だけを、剪定の前の IR の長さ（`src/llvm.rs:1503`）で見る。リンカー・`Domain`・fast バックエンドの条件は見ない。そのため、Stable の番号で単一モジュールになるビルドは HEAD でも起こる（2026-12-15 の確認: 整数の除算を 1 か所持つ 5 行のプログラムの `build -O3 --trap-info` は、番号が 925040642 などの Stable で、`<cache>/units/` ができない。`--lto full --trap-info` は 2・3・22 などの Dense）。site の kind・path・位置の集合は、どちらのビルドでも同じ 22 件だった。逆の組み合わせ（ユニットに分けるビルドで Dense）は起こらない。

### 構成の違い

- VSIX の同梱ツールチェーンでは自動 ThinLTO を使わない（`is_llvm_clang_tool` が `ToolSource::Bundled` で偽を返す。`src/driver.rs:2265-2269`）ので、`-O3` は常に単一モジュールになる。このチケットが効くのは、system clang の構成（ベンチマーク、CI、system clang の利用者）と、明示した `--lto thin`（同梱ツールチェーンでは Distributed ThinLTO）に限られる。
- 文書との食い違い: `docs/architecture/02-build-cache-and-platform.md:20` は自動 ThinLTO を選ぶリンカーに「同梱ランチャー」を挙げているが、HEAD の同梱ツールチェーンは上の判定で除外される。この記述と、`docs/language/01-overview-and-declarations.md:59`・`:72` の「`--lto full`（既定）」は、GA21（Wave 0）が HEAD の動作に合わせて直す。このチケットは GA21 の後の記述を前提にする。

## 変えてはいけない意味

- プログラムの出力、トラップの種類と位置、`--trap-info` の表と `.trap.json`、公開シンボルの集合。
- 決定性: 同じ入力と同じオプションから、ホストの CPU 数・スレッド数・キャッシュの状態（空・温まった）によらず、同じユニットの鍵、同じ bitcode、同じ実行ファイルを作る。`--no-cache` は埋め込みランタイムの経路になり、HEAD でも実行ファイルが変わる（dijkstra の `-O3` でキャッシュあり 141,448 B、`--no-cache` 158,040 B）ので、比べない。
- 編集の局所性: 閾値をまたがない 1 つのモジュールの編集で再コンパイルされるのは、そのモジュールを含むユニットだけである（分割したモジュールでは、編集した関数を含む下位ユニットだけ）。
- トラップの番号の安定性（Stable: 他のファイルの編集で番号が変わらない）。
- `-g` のビルドと明示した `--lto full` は単一モジュールのまま。`-O0` の codegen units（PB07）の分け方は変えない。
- `<cache>/units/`・`<cache>/thinlto/` の鍵の完全性（同じ鍵から違う成果物を出さない）。

## 仕様

### 前提とする他チケットのインターフェース

- PB43: `AUTO_THINLTO_MIN_BYTES`（192 KiB、`src/driver/units.rs:117-121`）、自動 ThinLTO の判定（`src/driver.rs:5517-5535`）、剪定の後の IR の長さ `pre_lto_ir_len`。
- PB37: `thinlto_buckets`（`src/driver/units.rs:123-135`）と停止条件 S2。
- PB13: ThinLTO のユニットとキャッシュ、実行性能ゲート（PB13 の本文 28 行目: ThinLTO が単一モジュールの `-O3` より有意に遅くなるベンチが 1 つでもあれば、既定の `-O3` を変えない）。
- PB07: `llvm_split` の分割の規則（`src/llvm_split.rs:1-25`）と、既定の分割を変える決定を要承認とした前例（PB07 の D1）。
- PB46: 支配ユニットの縮小と、その後の大きさとユニットごとの費用の記録。
- PX05: 是正したハーネス（`benchmarks/tsuzuri-cache.mjs` の `primeStdCache`・`copyStdCache`、`run-build.mjs` の `build-std-warm`）。PW02: Wave 2 の after の基準値（`target/perf/PW02-after`）。

### 後続に提供するインターフェース

- Phase 1 の再計測の記録（ユニットごとの費用、支配ユニットの内訳、`--lto full` との差、編集の後の再ビルド）。PB50 の基準にもなる。
- Phase 2 を行う場合: IR の量だけから決まる分割の規則（`llvm_split` の配置の種類の追加）と、その決定性と編集の局所性のテスト。PB50 はこの規則の上に自分の規則を重ねる（PB50 の D3）。

## 設計

### Phase 1: 再計測、判定、試作（承認不要。M）

1. **再計測**: PB46 と Wave 2 の後のコンパイラで、regex・deflate・dijkstra の `-O3` ビルドを測る。clang のラッパー（Rust の shim。実行ファイル名の stem は `clang`）で、ユニットごとの入力の大きさ、pre-link の時間、リンクの wall と user を記録する。ラッパーは内訳の記録だけに使い、ビルド時間の比較はラッパーなしの値で行う（手順 2）。支配ユニットの内訳（どのモジュールの関数が入っているか）を `define` の名前（`@tz.fn.<module>.`、生成関数は `$mono`・`$builtin`・`$lambda`）で数える。支配ユニットと 2 番目のユニットを `clang -x ir -O3 -c`（pre-link とバックエンドの近似）と `-flto=thin -c`（pre-link だけ）で個別に測り、`-ftime-trace` で関数ごとの費用を取る。あわせて `--lto full` との差と、1 行の編集の後の再ビルドを測る。計測の記録には PR53（同じ Wave の `dyn` の脱仮想化）が入っているかを書く。
2. **判定（D4）**: 支配ユニットが critical path にあり、分割で縮められる時間の上限が `-O3` ビルド時間の 10% 以上で、揺らぎより大きい場合だけ試作に進む。上限は「支配ユニットの所要時間 − max（2 番目に重いユニットの所要時間, 支配ユニットの中で最も重い関数の最適化とコード生成の時間）」とする。ユニットの所要時間は pre-link と、リンクの中のそのモジュールのバックエンドの和とし、和は `clang -x ir -O3 -c` で近似する。満たさなければ `rejected` にする。
3. **試作（D3）**: 支配ユニットが複数のモジュールの衝突なら（起票時の deflate）、モジュール単位の決定的な再配置を先に試す。1 つのモジュールなら（起票時の regex）、モジュール内を SCC ごとにまとめ、安定した名前のハッシュで下位ユニットに分ける。どちらも、規則に入れる量は IR から求めたものだけにする（S2）。
4. **試作の計測**: cold の `-O3` ビルド、編集の後の再ビルド、サイズ、PB13 の実行性能ゲートを、現在の分割と比べる。D4 の採用の条件を満たした場合だけ、D1 の承認を求める。

### Phase 2: 既定化（要承認 D1。L の残り）

1. 承認された規則を、自動 ThinLTO と明示した `--lto thin` の既定の分け方にする。
2. 部分 1（IR が 1 MiB 未満で 1 つのユニットが支配的なら単一モジュールにする案）は採らない（D2）。ThinLTO を使うかの判定（`auto_thinlto` と `auto_thin_possible`）、閾値、既定の LTO の方式は変えない。これらはこの計画のどのチケットも扱わない（PW03 の対象外）。変える場合は、PB43 が同梱ツールチェーンを外した理由を確かめてから、要承認の別のチケットとして起票する（そのチケットは `src/driver.rs:4357-4370` と `:5517-5535` を同時に変える。落とし穴）。
3. Stable の番号付けの報告の関数（モジュールごとに 1 つ）を、分けたモジュールのどの下位ユニットに置くかを、IR だけから決定的に決める。
4. private な定数（文字列のリテラル、クロージャの記述子、トラップの文言）は、使うユニットごとに複製される（`src/llvm_split.rs:14-17`）。下位ユニットが増えると IR と object の量が増えるので、`node benchmarks/metrics.mjs size` でサイズを測る。

## 実装手順

1. **変更**: なし。**内容**: before を保存する。着手直前の release のコンパイラを `target/perf/PB49/tsuzuri-before` に複写し、PX05 の条件で測る。**確認**: `node benchmarks/run-algorithm.mjs target/perf/PB49/tsuzuri-before --suites deflate,regex,dijkstra --languages tsuzuri --cpu generic --metrics target/perf/PB49-before`、`node benchmarks/run-build.mjs target/perf/PB49/tsuzuri-before --out target/perf/PB49-before --sizes 20,200 --languages tsuzuri --variants build-std-warm`。

### Phase 1

2. **変更**: `target/scratch/pb49/bin/clang`（計測用のラッパー。コミットしない）。**内容**: 本物の clang を同じ引数で呼び、引数・入力の `.ll` の大きさ・開始と終了の時刻を JSON Lines で記録するラッパーを、`tests/prebuilt_runtime.mjs:44-61` と同じ Rust の shim で作る（ファイル名の stem は `clang`）。Node のスクリプトにしない: native の実行ファイルでないとツールの識別のメモが効かず（`src/cache.rs:376-380`）、clang の起動のたびに Node の起動の費用が加わる。ラッパーは内訳の記録だけに使い、ビルド時間の比較はラッパーなしの `run-algorithm.mjs` の値で行う。キャッシュは次のとおり用意する。
   - 基底のキャッシュは、計測するプログラム（regex・deflate・dijkstra）を、ラッパーを `TSUZURI_CLANG` に置いた捨てるキャッシュでビルドして作る（PX05 の `primeStdCache`。ランタイムと std の要約だけを残す。ラッパーのパスと中身はツールの識別としてキャッシュの鍵に入る）。
   - 標本ごとに、PX05 の `copyStdCache` で基底から新しいディレクトリへ複写する（マーカー `.tsuzuri-cache`・`runtime/`・`tools/`・`frontend/std-*.tzs` だけ。whole-build の項目・`units/`・`thinlto/`・`inputs/`・`frontend/` の `p-`・`m-`・`s-` は複写しない）。同じディレクトリを使い回すと、2 回目からは whole-build・unit・ThinLTO のキャッシュに当たり（無変更の再ビルドは 21 ms）、ユニットのコンパイルが記録されない。

   `target/scratch/pb49/` に複写した regex・deflate・dijkstra をビルドし、ユニットごとの時間と支配ユニットの内訳を記録する。**確認**: 標本ごとに `TSUZURI_CACHE_DIR=<複写したキャッシュ> TSUZURI_CLANG=$PWD/target/scratch/pb49/bin/clang TSUZURI_TIME_PASSES=1 target/release/tsuzuri build target/scratch/pb49/regex -O3 --cpu generic --no-kg -o target/scratch/pb49/regex.out`。各標本で `<複写したキャッシュ>/units/` が空から作られ、ラッパーの記録にユニットのコンパイルがあることを確かめる。
3. **変更**: なし。**内容**: 支配ユニットと 2 番目のユニットの `.ll` を、`clang -x ir -O3 -c -ftime-trace -ftime-trace-granularity=0` と `-flto=thin -c` で 3 回ずつ測り、関数ごとの OptFunction・コード生成の費用と、費用の代理（IR のバイト数、命令数、基本ブロック数）の対応を表にする。**確認**: 生データを `target/perf/PB49-phase1/` に置き、表をこのチケットに書く。
4. **変更**: なし。**内容**: 自動 ThinLTO と `--lto full` の差と、1 行の編集の後の `-O3` 再ビルドを、9 回以上の交互実行で測る（GUIDE §14）。編集は regex の `Main.tz:39` と、deflate の `Deflate.tz` の同じ程度の 1 行と `Main.tz` の 1 行（起票時は `Main` も支配ユニットにある）。**確認**: 同上。
5. **変更**: このチケット。**内容**: D4 の判定。満たさなければ、状態を `rejected` にし、計測の表と理由を書いて `git mv` で `_perfs/_completed/` へ移す（Wave 3 のトレインのこのチケットのコミットにする）。このチケットを強い依存に持つチケット（起票時は PW03）の依存を同じコミットで直す（`repo-kb train` は `rejected` の依存を満たされたとみなさない。PB48・PB50 の弱い依存はそのままでよい）。満たせば手順 6 へ進む。**確認**: `node scripts/repo-kb.mjs build`（警告なし）。
6. **変更**: `src/llvm_split.rs`, `src/driver/units.rs`（試作。D5 のとおりマージしない）。**内容**: D3 の方式で試作し、`src/llvm_split.rs` の単体テスト（`max_module_buckets` を使う `:4590-4620` 付近のテスト）と同じ形で、決定性と編集の局所性を確かめる。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --lib -E 'test(/^llvm::split::/)'`（`llvm_split.rs` は `llvm::split` として組み込まれる（`src/llvm.rs:44-45`）ので、`llvm_split` の名前では 1 件も選ばれない。実行したテストの数が 0 でないことを確かめる）、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_codegen lto`、`node scripts/slot.mjs -- cargo build` の後に `node tests/codegen_units.mjs target/debug/tsuzuri`。
7. **変更**: なし。**内容**: 試作の release ビルドで、D4 の採用の条件を測る（cold の `-O3`、dijkstra と合成 20・200 モジュール（`run-build.mjs` の `build-std-warm`）、編集の後の再ビルド、サイズ、PB13 の実行性能ゲート: `benchmarks/` の各スイートを単一モジュール・現在の分割・試作の分割で 9 標本ずつ交互に測る。PB13 の手順 3 と同じ方法）。**確認**: `node benchmarks/run-algorithm.mjs target/release/tsuzuri --suites deflate,regex,dijkstra --languages tsuzuri --cpu generic --metrics target/perf/PB49-after`、`node benchmarks/run-build.mjs target/release/tsuzuri --out target/perf/PB49-after --sizes 20,200 --languages tsuzuri --variants build-std-warm`、`node benchmarks/metrics.mjs report target/perf/PB49-after --baseline target/perf/PB49-before`。
8. **変更**: このチケット。**内容**: 結果を記録し、D1 の承認を求める（比較表を添える）。承認がなければ Phase 2 に進まず、S6 のとおりにする。**確認**: 決定事項に承認の記録がある。

### Phase 2

9. **変更**: `src/llvm_split.rs`, `src/driver/units.rs`, 必要なら `src/driver.rs`。**内容**: 承認された規則を既定にする（設計の Phase 2 の 1〜4）。**確認**: `cargo fmt --all -- --check`、`node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_codegen lto`。
10. **変更**: `tests/lto.rs`, `tests/codegen_units.mjs`。**内容**: テスト計画の 1〜4 を足す。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_codegen lto`、`node tests/codegen_units.mjs target/debug/tsuzuri`、`node tests/pgo.mjs target/debug/tsuzuri`。
11. **変更**: `docs/architecture/02-build-cache-and-platform.md`, `docs/language/01-overview-and-declarations.md`, Tsuzuri-Reference の `docs/compiler/options.md`。**内容**: ドキュメントの節のとおり章の原稿だけを直す。`docs/language.md`・`docs/architecture.md` の再生成は、統合したトレインのブランチで PW03 の締めくくりに 1 回行う（G70）。**確認**: `node scripts/check-cli-docs.mjs --reference-dir ../Tsuzuri-Reference`、Tsuzuri-Reference で `TSUZURI_BIN=<Tsuzuri>/target/debug/tsuzuri TSUZURI_REPO=<Tsuzuri> node scripts/check-docs.mjs docs/compiler/options.md`、統合したブランチで `node scripts/gen-docs.mjs --check`。
12. **変更**: なし。**内容**: T2、独立したレビュアーのレビュー、`ci:full`（D7）。**確認**: `node scripts/slot.mjs -- cargo clippy --workspace --all-targets -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --workspace`、`TSUZURI_THREADS=8 node scripts/slot.mjs -- cargo nextest run --locked --test suite_codegen lto`、`node scripts/check-pr-ready.mjs`。

## テスト計画

1. **決定性**: `tests/lto.rs:1887-1965`（`thinlto_adaptive_buckets_are_deterministic_across_thread_counts`）に、支配的なモジュールを持つ合成プロジェクトを足し、`TSUZURI_JOBS`／`TSUZURI_THREADS` が 1 と 8、キャッシュが空と温まった状態で、ユニットの鍵と bitcode の SHA-256 と出力が同じことを確かめる。温まったキャッシュは、同じプロジェクトを 1 回ビルドしたキャッシュから whole-build の項目（ルート直下の 64 桁の 16 進の名前）だけを消したもの（`units/`・`thinlto/` は残す。`build-runtime-warm` と同じ）とする。同じ設定でのビルドのやり直しは whole-build のキャッシュに当たって分割を通らないので、温まったキャッシュの標本にしない。
2. **自動 ThinLTO の選択**: `tests/lto.rs:1967-2111`（hello は単一モジュール、20 モジュールは自動 ThinLTO、明示した `--lto full`／`--lto thin` を守る）がそのまま通る。
3. **編集の局所性**: `tests/codegen_units.mjs:1409-1440`（1 モジュールの編集で再コンパイルするユニットが 1 つ）がそのまま通り、分割したモジュールの 1 関数の編集で再コンパイルするのが下位ユニット 1 つであることを足す。wasm32 の `--lto thin`（`:1430-1438`）も確かめる。閾値（D3 の (a) の判定と k の段階）をまたぐ編集で作り直す下位ユニットの数を出力する検査も足す（合否にはしない。S4 の範囲外で、数を Phase 2 の記録に残す）。
4. **出力の同値**: 単一モジュール（`--lto full`）と分割で、実行結果が同じこと（`benchmarks/build/generate.mjs` の `expectedOutput`、ベンチのチェックサム）。`--lto full` は Dense、分割は Stable の番号なので、`--trap-info` の表は番号を比べず、site の kind・path・位置の集合が同じことを確かめる（`tests/lto.rs` に足す。`tests/trap_locations.rs` には分割の比較がない）。before と after のコンパイラで、分割したビルドの `.trap.json` がバイト単位で同じことを手元で確かめる（S5）。
5. **分割の単体テスト**: `src/llvm_split.rs` の単体テストに、支配的なモジュールの配置と、同じ IR から同じ配置になることを足す。
6. **計測（CI には入れない）**: D4 の判定と採用の条件。PB13 の実行性能ゲート。
7. **PGO**: `node tests/pgo.mjs target/debug/tsuzuri` の `:997` の節（`--lto thin` と `--profile-generate`・`--profile-use`、`<cache>/thinlto/` をプロファイルの SHA-256 で分けること）が通ること。分割の規則はプロファイルによらない（`thinlto_eligible` はプロファイルを見ない。`src/driver/units.rs:137-156`）。CI では `targets.yml` が実行する（PR では `ci:targets` か `ci:full`）。

`tests/codegen_units.mjs` は `targets.yml` と `windows.yml` が実行する。どちらも PR では `ci:full` のラベルで走る。

## ドキュメント

- Phase 1 だけで終わる場合: このチケットに計測の表と判定の理由を書き、`rejected` として `_completed/` へ移す。`docs/` は変えない。
- Phase 2 を行う場合: `docs/architecture/02-build-cache-and-platform.md:20`（ThinLTO の分割の説明）に分割の規則を足し、`docs/language/01-overview-and-declarations.md:59`（`--lto thin` のバケットの説明）を直す。章の原稿だけを直し、生成後の `docs/language.md`・`docs/architecture.md` は統合したブランチで 1 回作り直す（G70。直接編集しない）。Tsuzuri-Reference の `docs/compiler/options.md:43`（`--lto` の行の「最大 64 個の決定的なバケット」）も同じトレインの Reference の PR で更新する。PB50 も同じ行を直すので、PB49 → PB50 の順に 1 回で書く。
- 既存の食い違い（`docs/architecture/02-build-cache-and-platform.md:20` の「同梱ランチャー」、`docs/language/01-overview-and-declarations.md:59`・`:72` の「`--lto full`（既定）」）は GA21 が Wave 0 で直す。Phase 2 では、GA21 で直した記述に分割の規則を書き足す。
- 計測の結果は PW03 の締めくくりで `docs/benchmarks.md`・`benchmarks/results.md`・`benchmarks/results.html` に反映する。

## 受け入れ条件

- [x] Phase 1 の再計測の表（ユニットごとの費用、支配ユニットの内訳、`--lto full` との差、編集の後の再ビルド）が、専用の計測機の値でこのチケットに記録されていること。
- [x] D4 の判定の結果が記録され、試作に進む条件か採用の条件を満たさない場合は、`rejected` として `_completed/` へ移り、このチケットを強い依存に持つチケットの依存が同じコミットで直っていること。D1 の承認が得られない場合は `blocked` で、理由と次に判断する時機が書かれていること。
- [x] （Phase 2 を行う場合）D1 の承認が記録されていること。
- [x] （Phase 2 を行う場合）before / after の比較表（`node benchmarks/metrics.mjs report target/perf/PB49-after --baseline target/perf/PB49-before`）で、regex か deflate の cold の `-O3` ビルドが計測の揺らぎを超えて縮み、ほかのビルド、編集の後の再ビルド、サイズ、実行速度（PB13 の実行性能ゲート）が悪化していないこと。
- [x] （Phase 2 を行う場合）テスト計画の 1〜5 と 7 が通り、T2 と `ci:full` の CI が通ること。
- [x] （Phase 2 を行う場合）章の原稿と Tsuzuri-Reference が更新され、統合したブランチで `node scripts/gen-docs.mjs --check` と `node scripts/check-cli-docs.mjs` が通ること。

## 落とし穴

- **単一モジュールへの切り替え**: 部分 1 は、1 行の編集の後の再ビルドを約 3 倍遅くする（regex で 1.1 → 3.4 s【実測】）。regex では ThinLTO の方が速かった。D2 のとおり採らない。
- **費用の代理**: IR のバイト数はコンパイル時間の代理として当てにならない（deflate の 54,352 B のユニットが 0.61 s、457,896 B のユニットが 0.46 s）。分割の規則に使う量は Phase 1 の関数ごとの費用と突き合わせて選ぶ。ただし、計測した時間そのものを規則に入れない（S2）。
- **均等化と編集の局所性**: 大きさで並べて詰め込むと、編集のたびに多くの関数の配置が動き、編集の後の再ビルドが遅くなる。名前のハッシュのような、編集で動かない配置を使う。IR の量で決まる閾値（(a) の判定、k の段階）は、またぐ編集で多くの関数を動かすので、段階を少なくし、段階が変わっても大半の関数が動かない割り当てにする（D3）。
- **トラップの番号付け**: このチケットは ThinLTO を使うかの判定を変えない（D2・対象外）。別のチケットで変える場合は、`auto_thin_possible`（`src/driver.rs:4357-4370`）と自動 ThinLTO の判定（`:5517-5535`）を同時に変える。片方だけ変えると、ユニットに分けるビルドで Dense の番号が使われ、他のファイルの編集で番号がずれる（S5）。
- **インライン化の弱まり**: モジュールを分けると、pre-link でのモジュール内のインライン化が弱まる。ThinLTO の import で戻る分と戻らない分があるので、PB13 の実行性能ゲートで必ず確かめる。
- **計測のラッパー**: `TSUZURI_CLANG` に差し込むラッパーのファイル名の stem は `clang`（または `clang-NN`）にする。ほかの名前では自動 ThinLTO が黙って無効になり、全体が単一モジュールでコンパイルされる（`src/driver.rs:2265-2290`）。ラッパーのパスと中身はツールの識別としてキャッシュの鍵に入る（`src/cache.rs:352-391`）ので、基底のキャッシュはラッパーを通したビルドで温めてから測る（手順 2）。
- **リンクの並列度**: macOS の system ld（ld64）の ThinLTO には `--thinlto-jobs` を渡していない（`src/driver.rs:9008-9010`）。並列度はリンカーの既定に任されるので、仮定せずに user / wall の比で測る。
- **計測の中断**: 計測の途中でビルドを中断すると、キャッシュの保存のロック `.lock-<key>` が残り、そのキーが保存されなくなる。[GA18](../../_features/_completed/GA18-cache-lock-left-by-interrupted-store-blocks-key-for-thirty-days.md)（Wave 1）の後も、10 分より新しいロックは残る。中断したら、基底と標本ごとの計測用のキャッシュを作り直す。
- **同梱ツールチェーン**: VSIX の利用者は自動 ThinLTO を使わないので、このチケットの効果は既定の `-O3` には及ばない（明示の `--lto thin` だけに効く）。効果を利用者全体の改善として書かない。

## 対象外

- 自動 ThinLTO の閾値（192 KiB、`AUTO_THINLTO_MIN_BYTES`）の変更、`--lto` を指定しないビルドの既定の LTO の方式の変更（部分 1 の単一モジュールへの切り替えと、`--lto full` の既定化を含む）、同梱ツールチェーンでの自動 ThinLTO の有効化。この計画のどのチケットも扱わない（PW03 の対象外）。変える場合は、PB43 が同梱ツールチェーンを外した理由を確かめてから、要承認の別のチケットとして起票する。
- `-O0` の codegen units（PB07・PB09、`TSUZURI_CODEGEN_UNITS`）と fast バックエンド。
- 1 行の編集の後の再ビルドのための細かい分割（PB50）。関数単位のキャッシュ。
- 1 つの関数の中の並列化（LLVM の範囲）。

## 決定事項

- **D1（要承認・Phase 2 — 2026-12-16 承認済）**: 2026-12-16 の利用者による `PW03`（Wave 3）完遂指示により承認。支配ユニットの分割の規則（D3(a)）を、自動 ThinLTO（`--lto` を指定しない `-O2`／`-O3`）と明示した `--lto thin` の既定の出力にする。変えるのは分割だけで、ThinLTO を使うかの判定と LTO の方式は変えない（D2・PW03 D3）。PB37 は `--lto thin` の内部のバケットの粒度の調整を承認不要としたが、その時点の ThinLTO は明示した場合だけの経路だった。PB43 で自動 ThinLTO が system clang の構成の `-O3` の既定の経路（剪定の後の IR が 192 KiB 以上）になったので、分割の変更は既定の出力（成果物のバイト列と、利用者のキャッシュの項目）を変える。PB07 の D1（既定の codegen unit の分割）と PB37 の D2（`-O3` の既定の LTO モード）の前例に倣って要承認とし、PB13 の実行性能ゲートを条件にする。
- **D2（既定案）**: 部分 1（IR が 1 MiB 未満で 1 つのユニットが支配的なら単一モジュールにする案）は採らない。測った差は ±10% で、regex ではむしろ ThinLTO が 0.36 s 速い。単一モジュールでは 1 行の編集の後の再ビルドが約 3 倍遅くなる。閾値と既定の LTO の方式の変更は、この計画のどのチケットも扱わない（対象外）。
- **D3（既定案）**: 分割の方式。(a) 支配ユニットが複数のモジュールのハッシュの衝突でできているなら（起票時の deflate: `Deflate` と `Main`）、まずモジュール単位の決定的な再配置を試す（モジュール自身の IR が `64 KiB`（`DEDICATED_MODULE_MIN_BYTES`）以上の大きいモジュールを専用の `m.<module>` unit へ決定論的に昇格し、残りは従来の `bucket_mod` で配る）。(b) 1 つのモジュール内を SCC 単位で k 個の下位ユニットへ分ける案は Phase 1 試作で検証した結果、`deflate-compress-default` 実行速度 +7.2% 退行（S3 違反）・`deflate` `rodata_bytes` +7.3%（定数表複製）・`regex` `executable_bytes` +736 B となり D4 採用条件を満たさなかったため不採用とした。(c) 規則に入れる量は IR から求めたモジュール自身の IR バイト数だけにし、ホストの CPU 数と計測した時間は入れない。(d) モジュールごとの固定閾値 1 段階（`64 KiB`）なので、他モジュールの編集では昇格有無が変わらず、`tests/codegen_units.mjs` の閾値跨ぎ観測でも再コンパイル unit 数は 1 個であった。
- **D4（既定案）**: 可否の判定。Phase 1 の再計測（PB46 と Wave 2 の後、PX05 の条件、専用の計測機、9 回以上の交互の標本）で、regex か deflate のどちらかの、分割で縮められる時間の上限（設計の Phase 1 の 2: 支配ユニットの所要時間 − max（2 番目に重いユニットの所要時間, 最も重い関数の時間）。所要時間は pre-link とリンクの中のバックエンドの和で、`clang -x ir -O3 -c` で近似する）が `-O3` ビルド時間の 10% 以上あり、揺らぎ（9 標本の範囲）より大きい場合だけ試作に進む。10% は既定案である。起票時の計測（高負荷下、3 回）では、自動 ThinLTO と単一モジュールの差が ±10% の範囲にあり、それより小さい差を判断に使える精度で測れていない。試作は次をすべて満たす場合だけ採用の候補にする: regex か deflate の cold の `-O3` の中央値が範囲の重ならない差で縮む、dijkstra と合成 20・200 モジュール（`build-std-warm`）の `-O3` が遅くならない、閾値をまたがない編集の後の再ビルドが遅くならず再コンパイルするユニットが増えない、PB13 の実行性能ゲートを満たす、サイズが増えない。満たさなければ `rejected` にし、計測の表を残す。これらは専用の計測機での判断で、CI の合否にはしない。
- **D5（既定案）**: 試作は main にマージせず、試作のための環境変数も足さない（足すと `node scripts/check-cli-docs.mjs` と文書の対象になる）。D1 の承認と D4 の採用の条件が揃ってから、既定の規則として 1 コミットで入れる。
- **D6（既定案）**: PB50（編集の後の再ビルドのための細かい分割）も `src/llvm_split.rs`・`src/driver/units.rs` の分割の規則を変える。Wave 3 のレーンでこのチケットを先に進め（PB48・PB50 はこのチケットを弱い依存に持つ）、分割の規則は 1 つにする。このチケットが `rejected` になった場合も、Phase 1 の計測の記録を PB50 の基準として渡す。
- **D7（既定案）**: Phase 2 は ThinLTO の分割とキャッシュ（`<cache>/units/`・`<cache>/thinlto/`）と全ホストのリンクに触れるので、PR に `ci:full` を付ける。PR の前に独立したレビュアーのレビューを 1 回受ける。

## 計測と採用の記録（2026-12-16、PW02 後、PR53 未適用）

計測環境: Apple M1 Max（10 コア、64 GiB）、macOS 27.2.1、Apple clang 21.0.0（`/usr/bin/clang`）、`-O3 --cpu generic --no-kg`、PX05 `primeStdCache` / `copyStdCache`（std・ランタイムキャッシュ温存、プロジェクトコールド）。ベースラインは `PW02` 完了バイナリ（`target/perf/PB49/tsuzuri-before`、SHA-256 `83993005...`、PR53 未適用）。生データは `target/perf/PB49-before/`・`target/perf/PB49-phase1/`・`target/perf/PB49-after/`。

### Phase 1 再計測と D4 判定

| ベンチ | ユニット数 | 合計 IR | 最大ユニット（内訳・比率） | 最大ユニット `-O3 -c` (ms) | 2 番目ユニット `-O3 -c` (ms) | 最重関数 `OptFunction` (ms) | 削減上限 (ms / `-O3` 比) | アイドル `-O3` 中央値 [広がり] (`PW02-after`) | D4 試作判定 |
| --- | ---: | ---: | --- | ---: | ---: | --- | ---: | ---: | --- |
| `deflate` | 10 | 723,371 B | `u00008.ll`: 435,985 B（60.3%、`Deflate` 16 関数 200,432 B + `Main` 6 関数 129,216 B + `IO` 14 + `Array` 10、D3(a) 衝突） | 505.9 | 103.1 (`u00001.ll`, 65,877 B) | 45.2 (`Deflate.decompress`) | 402.8 ms (37.4%) | 1,075.6 ms [155.1 ms] | 通過（>=10% かつ >広がり） |
| `regex` | 10 | 1,105,235 B | `u00005.ll`: 522,779 B（47.3%、`RegexEngine` 59 関数 475,573 B + `$builtin` 38 + `Array` 7 + `Vec` 5、D3(b) 単一モジュール） | 432.7 | 256.2 (`u00008.ll`, 263,522 B `Main`) | 22.2 (`RegexEngine.pikevm_exec`) | 176.5 ms (16.1%) | 1,093.1 ms [114.0 ms] | 通過（>=10% かつ >広がり） |
| `dijkstra` | 9 | 673,541 B | `u00004.ll`: 210,270 B（31.2%、`Dijkstra` 20 関数 173,101 B + `Os` 3 関数 12,144 B） | 242.8 | 177.4 (`u00007.ll`, 190,931 B `Main`) | — | 65.4 ms (9.6%) | 683.1 ms [236.3 ms] | 対象外（均衡） |

- リンクの並列度（`user / wall`）: `deflate` 491.6 ms wall / 985.5 ms user（2.00x）、`regex` 576.1 ms wall / 1,472.4 ms user（2.56x）、`dijkstra` 361.7 ms wall / 955.0 ms user（2.64x）。
- 自動 ThinLTO vs `--lto full`（9 標本交互）: `regex` 1,280.2 vs 2,002.4 ms、`deflate` 1,210.7 vs 1,483.8 ms、`dijkstra` 910.1 vs 1,562.9 ms（全 3 種目で自動 ThinLTO が高速）。
- `-ftime-trace` 上位関数（`OptFunction` 中央値 3 回、命令数 / 基本ブロック数）:
  - `deflate/u00008.ll`（Optimizer 306.6 ms / CodeGenPasses 214.1 ms）: `Deflate.decompress` 45.2 ms（618 inst / 170 BB）、`Main.main` 26.2 ms（2,877 / 554）、`Deflate.emit_block` 22.3 ms（1,187 / 267）、`Deflate.compress_default` 19.2 ms（670 / 135）、`Deflate.build_huffman_codes` 17.8 ms（724 / 210）。
  - `regex/u00005.ll`（Optimizer 227.0 ms / CodeGenPasses 200.0 ms）: `RegexEngine.pikevm_exec` 22.2 ms（522 / 155）、`RegexEngine.compile` 12.2 ms（828 / 134）、`RegexEngine.compile_ast` 8.8 ms（416 / 120）、`RegexEngine.build_onepass` 7.8 ms（868 / 169）。

### 試作の比較と D3(a) の採用（Phase 2）

1. **D3(a)+D3(b) 試作（不採用）**: `Deflate`（200 KiB）を SCC `k=2`、`RegexEngine`（476 KiB）を SCC `k=4` へモジュール内分割したところ、`deflate` のコールドビルドは -20.3% 短縮した一方、`deflate` の `rodata_bytes` が 13,357 → 14,328 B（+7.3%、定数表複製）、`text_bytes` が +1.3%、`deflate-compress-default` 実行時間が 9.138 `[9.077..9.469]` → 9.797 `[9.570..9.930]` ms（+7.2%、標本範囲非重複）と **S3（PB13 実行性能ゲート）および D4 サイズ条件に違反**。`regex` も `executable_bytes` +736 B でビルド短縮なし（-0.0%）。
2. **D3(a) 単独（採用: `DEDICATED_MODULE_MIN_BYTES = 64 KiB`、`SplitOptions::promote_dominant_modules`）**:

| 指標（9 標本交互 A/B または `run-algorithm.mjs`） | before | after（D3(a)） | 変化 |
| --- | ---: | ---: | --- |
| `deflate` 最大ユニット IR 比率 | 435,985 B (60.3%) | 237,923 B (32.9%, `m.Deflate`) + 198,865 B (`m.Main`) | 衝突解消 |
| `deflate` コールド `-O3` ビルド（9 標本交互 A/B 2 組） | 1,562.6 / 1,350.9 ms | 1,275.5 / 1,125.5 ms | **-18.4% / -16.7%** |
| `deflate` `Main.tz:35` 1 行編集再ビルド（9 標本交互） | 944.8 ms (1 unit) | 550.3 ms (1 unit) | **-41.8%** |
| `deflate` `Deflate.tz:131` 1 行編集再ビルド（9 標本交互） | 1,013.0 ms (1 unit) | 913.1 ms (1 unit) | **-9.9%** |
| `regex` コールド `-O3` / `Main.tz:39` 編集（9 標本交互） | 1,560.6 / 974.0 ms | 1,463.6 / 980.8 ms (1 unit) | -6.2% / +0.7%（差なし） |
| `dijkstra` / `synthetic (20)` / `synthetic (200)` コールド `-O3`（9 標本交互） | 841.7 / 707.5 / 2,134.1 ms | 873.0 / 739.3 / 2,160.0 ms | 標本範囲重複（差なし） |
| バイナリサイズ (`deflate` / `regex` / `dijkstra` `-O3`) | 124,360 / 142,344 / 108,088 B | 124,360 / 142,344 / 108,040 B | **+0 / +0 / -48 B** |
| `rodata_bytes` (`deflate` / `regex` / `dijkstra`) | 13,357 / 2,349 / 1,365 B | 13,357 / 2,349 / 1,365 B | **+0 / +0 / +0 B** |
| PB13 実行性能ゲート（`deflate`・`regex`・`dijkstra` 全 9 種目） | 基準 | 全種目「差なし」 | 退行なし |
| S5 `.trap.json` バイト単位一致（`regex` / `deflate` / `dijkstra`） | 328,217 / 200,549 / 177,382 B | 同一 SHA-256（100% 一致） | 合格 |
| 閾値跨ぎ観測（`tests/codegen_units.mjs`: `BigA` を 64 KiB 未満へ縮小） | — | 再コンパイル unit 数 = **1** | 記録済 |

