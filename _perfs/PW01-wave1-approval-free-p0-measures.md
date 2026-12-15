# PW01: Wave 1: 承認の要らない優先施策（`FixedArray.init` の直接下降、`__data` の全廃、GPU 行列積の退行の修正、単一バッファの読み込み、成果物キャッシュの掃除）と、同じコードに重なる既存の不具合（GA15〜GA19）

| 項目 | 内容 |
| --- | --- |
| ID | PW01 |
| 分類 | Wave（実装単位の親チケット。性能改善計画（改訂 2）の Wave 1） |
| 優先度 | P0（効果を実測モデルで確かめた、承認の要らない施策の束） |
| 規模 | XL（子チケット 10 件。PB46 S、PM22 M、PR49 M、PM23 S、PB51 M、GA15 M、GA16 M、GA17 S、GA18 S、GA19 M。最も長いレーンは 7 件（S 3 件・M 4 件）を順に進める。独立レビューと全ホストの CI を含む） |
| 依存 | [PW00](_completed/PW00-wave0-measurement-correction-and-rebaseline.md), [PB46](PB46-fixed-array-init-direct-lowering-for-all-lengths.md), [PM22](PM22-eliminate-remaining-data-section-in-single-thread-executables.md), [PR49](PR49-gpu-matmul-on-missing-from-std-summary-keep-list.md), [PM23](PM23-single-buffer-whole-file-read.md), [PB51](PB51-whole-build-cache-evict-scans-metadata-on-every-store.md), [GA15](../_features/GA15-macos-bundled-zig-link-leaves-relocated-constants-writable.md), [GA16](../_features/GA16-macos-bundled-toolchain-executables-keep-extra-data-page.md), [GA17](../_features/GA17-macos-xcrun-shim-tool-memo-ignores-selected-clang.md), [GA18](../_features/GA18-cache-lock-left-by-interrupted-store-blocks-key-for-thirty-days.md), [GA19](../_features/GA19-runtime-ir-generator-clang-version-not-pinned.md) |
| 後続 | [PW02](PW02-wave2-runtime-and-formatter-measures.md)、Wave 2 の子チケット（[PB47](PB47-overlap-runtime-object-compiles-with-codegen-units.md)・[PM24](PM24-literal-and-integer-io-puts-direct-utf8-write.md)・[PM25](PM25-static-format-spec-entry-points-and-exact-fixed-formatter.md)・[PR50](PR50-rational-exact-overflow-fast-path.md)） |
| 関連 | [PM17](_completed/PM17-elide-unused-blocking-hooks-and-const-writeln-binary-size.md), [PB36](_completed/PB36-cli-frozen-stdlib-summary-and-body-skipping.md), [A45](../_features/_completed/A45-fixed-array-const-expr-length-and-byte-limit.md), [PX06](_completed/PX06-measurement-records-config-notes-and-ledger-summary.md)（記録の規約。完了の記録と公開値の更新が従う） |
| 子チケット | PB46・PM22・PR49・PM23・PB51（`_perfs/`）、GA15・GA16・GA17・GA18・GA19（`_features/`） |
| 状態 | todo |
| 起票 | 2026-12-14（性能改善計画（改訂 2）の独立検証に基づく起票。HEAD `81f331fe`）。2026-12-15 に PB51 を加え、GA15〜GA19 を引き受けた（D2・D3。HEAD `c4c1db8e`）。2026-12-15 に、独立したレビュアーのレビューと、それに基づく修正を受けた |
| 承認 | 不要（子チケット 10 件はすべて承認不要。既定の出力や文書化された挙動が変わる 5 件は、その判断を決定事項に記録する: PB46 の D6（既定の生成 IR と `-O0` の機械語）、PM22 の D7（単一スレッドの実行ファイルの生成 IR、C ランタイムの機械語、`-O0` のデータの配置）、PR49 の D6（ウォームキャッシュのビルドの出力）、PM23 の D4（確保の失敗がトラップになる）、PB51 の D9（文書の上限を、値を変えずに守らせる）。GA16 は、進め方 2 で Apple の `ld` の案を選ぶ場合に、その判断を記録する） |
| 改善する劣位 | regex・deflate の `-O3` ビルドが C・Go より約 4〜6 倍遅い（PX05 の是正後の推定）主因の 1 つ（`FixedArray.init` のラッパー）、Mach-O の `__DATA` の 1 ページ（16 KiB）、`Gpu.matmul` のウォームビルドでの CPU フォールバック（81.92 ms）、ファイル読み込みの二重バッファによるピーク RSS（deflate で +0.81 MiB）、項目の多い成果物キャッシュで保存のたびに走る `evict` の走査（合成 4,000 項目で、コールドビルドの `cache` 段が +0.82〜1.06 s【実測、高負荷下】）と、4,096 項目を超えると効かない 2 GiB の上限。あわせて、同じコードに重なる既存の不具合 5 件を直す: VSIX の macOS の構成で、関数ポインタを持つ定数が実行中ずっと書き込める（GA15。セキュリティの多層防御の欠け）。VSIX の macOS の実行ファイルが 16 KiB の `__DATA` ページを余分に持ち、PM17・PM22 のサイズの削減が届かない（GA16）。xcrun のシムのツール識別のメモが、選ばれた Clang の切り替えを見ない（GA17）。中断した保存が残したロックが、そのキーの保存を 30 日止める（GA18）。ランタイム IR の生成スクリプトが clang の版を固定しない（GA19） |
| 手本にする既存実装 | バッチトレインの PR（AGENTS.md の CI 節、G70）と `node scripts/repo-kb.mjs train`。計測の記録は PX06 が `docs/benchmarks.md` に書く規約 |
| 主な影響ファイル | `docs/benchmarks.md`, `benchmarks/results.md`, `benchmarks/results.html`, `docs/language.md`, `docs/architecture.md`, `_perfs/README.md`, `_features/README.md`（締めくくりのコミット。ほかに、子チケットが完了済みのフォルダへ移したファイルへのリンクを持つチケット） |
| 計測対象 | `benchmarks/run-algorithm.mjs`（deflate・regex・dijkstra のビルド時間・サイズ・ピーク RSS・`regex_dfa`・`regex_captures`。after は全 9 言語）、`node benchmarks/metrics.mjs size`・`process`、`benchmarks/run-build.mjs` の `build-std-warm`・`build-runtime-cold`、`benchmarks/run-gpu-ops.mjs`（Vulkan のある専用機）。PB51 の `cache-evict` と GA16 の同梱構成のサイズは、各チケットの before・after の記録。Wave 2 の before として、Wave 2 の計測対象のうち既存の系列（`benchmarks/run-rational.mjs`、`run-build.mjs` の `build-runtime-warm`）も測る（実装手順 4） |

## 実装者向け早見

- このチケットは Wave 1 の親です。Wave 1 全体を 1 つのバッチトレインの PR（G70）にまとめ、子チケットごとに自己完結したコミットを置き、最後にこのチケットの締めくくりのコミットを置きます。例外は 2 件で、PM22（動作を変えない準備のコミットと本体のコミット。Phase 2 を行えばもう 1 つ）と GA19（生成スクリプトのコミットと、`numeric.ll`・`math.ll` の作り直しのコミット）です（D4）。
- 子チケットは 10 件です。性能の施策 5 件（PB46・PM22・PR49・PM23・PB51）と、同じコードに重なるので引き受けた既存の不具合 5 件（GA15〜GA19。D3）です。どれも PW00 に依存するので、`node scripts/repo-kb.mjs train` は Wave 0 が閉じた後にだけ選びます。`--exclude` は使いません（PW00 の D4）。
- Wave 1 の before は、PW00 の締めくくりで測った `target/perf/PW00-after` です（PW00 の D5）。PW00 の after を測ったコンパイラに含まれない Wave の外のコンパイラの変更が、このトレインの起点の `main` にあり、計測対象に効く場合だけ、測り直して `target/perf/PW01-before` にします（着手条件の 3 つ目）。after（`target/perf/PW01-after`）は同じ計測機で、このチケットの締めくくりで測り、Wave 2 の before にします。
- 最初に読む: 子チケット 10 件の「実装者向け早見」（`_features/` のチケットは「現状」の最初の Wave の段落）、PW00 の完了の記録（Wave 1 の before の表）、`docs/benchmarks.md` の記録の規約（PX06）。

## 目的

承認の要らない優先施策 5 件を 1 つの単位で実装し、Wave 0 の基準からの効果をまとめて測る。同じファイルを変える既存の不具合 5 件（GA15〜GA19）を同じトレインで直し、Wave 2 の前提（GA19 の `numeric.ll` の作り直しの手順、PB51 の掃除の間隔の入口）を整える。

## 着手条件と停止条件

### 着手条件

- PW00 が `done` で、Wave 1 の before（`target/perf/PW00-after`）が計測機にあり、その表が PW00 の完了の記録にあること。Wave 0 の GA23（`TZ_OS_IO_CHUNK`）・GA24（`ci.yml` のスイート）・GA22（Tsuzuri-Reference の改名）・GA21（Reference のキャッシュの表）が入っていること。PW00 の S4 でトレインから外して Wave 1 へ移した子チケット（`blocked`）があれば、この Wave の中で直し、それまでの間は代わりの確認を使う（GA24 なら、PM22 は 3 つのスイートを手元で走らせ、結果を PR の説明に書く）。
- 子チケットごとの before を `target/perf/<ID>-before` に保存していること（各子チケットの手順 1）。
- 前の Wave の締めくくりで after を測ったコンパイラ（`target/perf/PW00-compiler/tsuzuri`）に含まれない、Wave の外のコンパイラの変更（GA25 の修正など。前の Wave のトレインの起点より後に `main` へ入ったもの）が、このトレインの起点の `main` にあれば、完了の記録に書く。この Wave の計測対象に効く変更なら、その変更を含む `main` のコンパイラで同じ指標を測り直して `target/perf/PW01-before` とし、理由を書く。

### 停止条件

- **S1**: 子チケットの効果が計測で確かめられない場合。その子チケットの経路を既定にせず、結果を記録して判断を仰ぐ（`_perfs/README.md` の運用ルール。PB46 の S5、PM23 の S1 など）。
- **S2**: 子チケットの 1 件が深い CI の失敗を起こした場合。そのコミットをトレインから外し（`git rebase --onto`。2 つのコミットを持つチケットは両方を外す）、残りを先に進める（G70）。外した子チケットは状態を `blocked`（理由と再開の条件）にし、同じコミットで PW01 の依存と子チケットの表から外して、PW02 の依存と子チケットの表へ移し、子チケットの「親」の欄も PW02 に直す（PW00 の S4 と同じ扱い。PW02 の S5 で外した子チケットは、次の親へはすぐに移さず、PW03 の取捨選択で扱う）。外したチケットに依存する後続（PB46 → PB49、PR49 → PR51、PM23 → PM27、PB51 → PB47、GA19 → PM25・PR50 の再生成）は、その代わりの手順を各チケットの決定事項に従って使う。

## 現状と計測

Wave 1 の before は、PW00 の締めくくりで測った値（`target/perf/PW00-after`。着手条件の 3 つ目で測り直した場合は `target/perf/PW01-before`）を使う。起票時の見込み（性能改善計画（改訂 2）の到達見込み）は次のとおり。根拠は行ごとに違う: 時間は高負荷下の実測を公開値に換算した推定、サイズは Apple ld の構成でページ単位に算出した推定、ピーク RSS と `regex_dfa`・`regex_captures` は実測モデル（PM23 は単一バッファの読み込みの模擬、PB46 は IR の書き換えのモデル）、`Gpu.matmul_relaxed` は PB36 以前の既存のカーネルの公開値に基づく見込み、キャッシュの行と同梱構成の行の「Wave 0 の後」は起票時の実測（キャッシュの時間は高負荷下）である。

| 指標 | Wave 0 の後 | Wave 1 の後（見込み） | 主な子チケット |
| --- | ---: | ---: | --- |
| regex `-O3` ビルド | 約 2,800 ms【推定】 | 約 900〜1,350 ms【推定】 | PB46 |
| deflate `-O3` ビルド | 約 2,000 ms【推定】 | 約 1,250〜1,400 ms【推定】 | PB46 |
| deflate strip（Mach-O、Apple ld） | 180.0 KiB | 約 132 KiB【推定】 | PB46・PM22 |
| regex strip | 212.8 KiB | 約 165 KiB【推定】 | PB46・PM22 |
| dijkstra strip | 131.6 KiB | 約 116 KiB【推定】 | PM22 |
| `examples/hello` `-O3`（macOS の同梱ツールチェーン（VSIX）の構成） | 51,368 B【実測】 | 35,000 B 以下（GA16 の既定案 C を入れた場合）【推定】 | GA16 |
| deflate ピーク RSS（圧縮） | 4.13 MiB | 約 3.31 MiB【実測モデル】 | PM23 |
| regex ピーク RSS（Captures） | 4.86 MiB | 約 3.83 MiB【実測モデル】 | PM23 |
| `regex_dfa` / `regex_captures` | 3.081 / 0.559 ms | 約 2.87〜2.93 / 0.52〜0.53 ms【実測モデル】 | PB46 |
| `Gpu.matmul_relaxed` 1024² | 81.92 ms | 約 7.6〜9.0 ms（PB36 以前の公開値に基づく見込み） | PR49 |
| hello `-O3` のコールドビルドの `cache` 段（合成 4,000 項目のキャッシュ） | 約 0.88〜1.09 s【実測、高負荷下】 | 0 項目のときと同程度（起票時 37〜56 ms）【推定】 | PB51 |

- 「Wave 0 の後」のビルド時間は PX05 の換算の上限である。計測するプログラムのランタイムと std の要約も温める PX05 の設計では、さらに約 0.8 倍になる見込み（regex の 2 標本、暫定）。サイズ・RSS・速度の「Wave 0 の後」は公開値で、PW00-after で取り直す。
- 効果が最も大きいのは PB46 である（regex `-O3` のビルドで −1.6〜−2.1 s、`__text` −37,312 B【実測モデル】）。サイズはページ単位でしか変わらないので、子チケットの効果を KiB で足し合わせない（落とし穴）。
- GA15・GA17・GA18・GA19 は正しさとセキュリティの修正で、性能の指標を変えない（GA18 は、ロックが残ったキーのコンパイルのやり直しをなくす）。

## 子チケット

レーンは実装手順 1 の計画の出力（設計）。

| ID | 題名 | 規模 | 承認 | レーン |
| --- | --- | --- | --- | --- |
| [PM23](PM23-single-buffer-whole-file-read.md) | ファイル全体の読み込み（`tz_os_read_file`）を単一バッファにして、一時バッファと複写をなくす（POSIX・Windows） | S | 不要（判断を記録。D4） | A（最初） |
| [PM22](PM22-eliminate-remaining-data-section-in-single-thread-executables.md) | 単一スレッドの実行ファイルで残る `__DATA,__data` を全廃する（PM17 の拡張。CRC 表の遅延生成は Phase 2） | M | 不要（判断を記録。D7） | A（PM23 の後。弱い依存 `(PM23)`。コミットは 2 つ。D4） |
| [GA17](../_features/GA17-macos-xcrun-shim-tool-memo-ignores-selected-clang.md) | macOS で xcrun のシム `/usr/bin/clang` のツール識別のメモがシムの stat だけで引かれ、`xcode-select -s` や Command Line Tools・Xcode の更新で走る Clang が変わっても古い識別でキャッシュを再利用する | S | 不要 | A |
| [GA15](../_features/GA15-macos-bundled-zig-link-leaves-relocated-constants-writable.md) | 同梱ツールチェーン（zig cc）でリンクした macOS の実行ファイルで、再配置の要る定数（クロージャの記述子 `_tz.desc.*` など）が実行中ずっと書き込める `__DATA,__const` に残る | M | 不要 | A |
| [GA18](../_features/GA18-cache-lock-left-by-interrupted-store-blocks-key-for-thirty-days.md) | キャッシュの保存中にプロセスが終わると `.lock-<key>` が残り、そのキーは少なくとも 30 日保存されず、ビルドのたびにコンパイルし直される | S | 不要 | A（PB51 の前） |
| [PB51](PB51-whole-build-cache-evict-scans-metadata-on-every-store.md) | 成果物キャッシュの保存のたびに `BuildCache::evict` が最大 4,096 項目の `metadata.json` を読み直し、コールドビルドの `cache` 段が項目数に比例して伸びる（4,096 項目を超えると 2 GiB の上限も効かない。`TSUZURI_CACHE_DIR=""` でもキーを計算する） | M | 不要（判断を記録。D9） | A（GA18 の後） |
| [GA16](../_features/GA16-macos-bundled-toolchain-executables-keep-extra-data-page.md) | macOS の同梱ツールチェーン（VSIX）で作る実行ファイルが、zig のリンカーのために 16 KiB の `__DATA` ページを余分に持ち、PM17 のサイズ削減が届かない | M | 不要（Apple の `ld` の案を選ぶ場合は判断を記録） | A（最後） |
| [PB46](PB46-fixed-array-init-direct-lowering-for-all-lengths.md) | `FixedArray.init` の直接呼び出しを要素数によらずインラインで下降し、定数の初期化子を memset にする（A45 の拡張） | S | 不要（判断を記録。D6） | B |
| [PR49](PR49-gpu-matmul-on-missing-from-std-summary-keep-list.md) | `Gpu.matmul_on` が std 要約の保持リストから漏れ、ウォームキャッシュのビルドで `Gpu.matmul` が CPU 参照実装になる退行（PB36）を直し、キャッシュの有無によるビルドの同値テストを足す | M | 不要（判断を記録。D6） | B（PB46 の後） |
| [GA19](../_features/GA19-runtime-ir-generator-clang-version-not-pinned.md) | `src/runtime/generate.py`・`generate_math.py` が clang の版を固定も検査もせず、別の版で `numeric.ll`・`math.ll` を作り直すとファイル全体が書き換わる | M | 不要 | C（コミットは 2 つ。D4） |

## 変えてはいけない意味

- 子チケットはどれも、言語の意味・トラップ・公開 ABI を変えない。PR49 は文書化された挙動（ウォームビルドでも GPU の経路を使う）に戻す。PM23 の確保の失敗は、`docs/language/02-io-trap-debug-test.md:82`（生成物は `docs/language.md`）のとおりトラップになる。PB51 は成果物とキャッシュキーを変えない。GA17 は、`TOOLCHAINS` を設定しないときのキャッシュキーを変えない。GA15 は ELF・COFF・WebAssembly の IR を変えない。
- 生成 IR の決定性（同じ入力から同じ IR）を保つ。
- GA19 は `numeric.ll` の ident の 1 行だけを変え、`math.ll` は同じ C ソースから作り直す。`Math` の結果は変えない（GA19 の受け入れ条件）。

## 仕様

### 前提とする他チケットのインターフェース

- PW00: Wave 1 の before（`target/perf/PW00-after`）と、その表（PW00 の完了の記録）。
- PX05（Wave 0）: 是正したハーネス（アルゴリズムベンチの std・ランタイム warm の条件と、`run-build.mjs` の `build-std-warm`）。子チケットの before と after は、これで測る。
- PX06（Wave 0）: `docs/benchmarks.md` の記録の規約。トレインの中で測った値には、ソースの識別と PR の番号を書く（規約 2）。
- GA23（Wave 0）: `src/runtime/os.c` の 1 回の `read(2)`・`write(2)` の要求の上限 `TZ_OS_IO_CHUNK`（1 GiB）と、ハーネス `tests/os_runtime.c` の段 `chunks`。PM23 の新しい読み込みの経路はこの定数を使い、独自の定数を足さない（PM23 の依存と D5）。PM22 の多スレッドの段も、この上限の下で走る。
- GA24（Wave 0）: `tests/cpu_kernels.mjs`・`tests/cpu_dispatch.mjs`（`ci.yml` のスライス 4。`cpu_kernels.mjs` は `TSUZURI_CPU_EXPECT=sse4.2,avx2`）と `tests/stack_overflow.mjs`（スライス 3）を linux-x64 で走らせる。PM22 の確認に使う。
- GA22・GA21（Wave 0）: Tsuzuri-Reference の改名の同期と、`docs/compiler/cli.md` のキャッシュの表。PM23・PB51・GA15 の Reference の PR は、この上に重ねる。

### 後続に提供するインターフェース

- Wave 2 の before: `target/perf/PW01-after`（締めくくりで、PW00-after と同じ計測機で測る）と、その表（このチケットの完了の記録）。Wave 2 の計測対象のうち既存の系列（PR50 の `benchmarks/run-rational.mjs`、PB47 の `build-runtime-warm`）を含む（実装手順 4。PR47 の「後続に提供するインターフェース」、PW02 の着手条件）。測ったコンパイラ `target/perf/PW01-compiler/tsuzuri` も残す。
- GA19: 固定した clang の版（22.1.8）と `--check` による `numeric.ll`・`math.ll` の作り直しの手順。Wave 2 の PM25・PR50 は、この手順で `numeric.ll` を作り直す（PM25 の D4）。
- PB51: 定数 `crate::cache::EVICT_INTERVAL_MS` と `evict_if_due(EVICT_INTERVAL_MS)` の呼び方（Wave 2 の PB47 の D6 が使う）。
- PB46: 支配ユニットが縮んだ後の大きさと、ユニットごとの費用の記録（Wave 3 の PB49 の判断材料）。
- PR49: GPU の経路の回復（Wave 3 の PR51 が前提にする）。
- PM23: 通常のファイルの全体の読み込みの単一バッファ（Wave 3 の PM27 が前提にする）。
- PM22: C ランタイムの静的記憶域をゼロで初期化する規約と、`benchmarks/size.mjs` の `writable_data_bytes`。

## 設計

- **レーン**（`node scripts/repo-kb.mjs train --limit 12 --lanes 3` の出力。2026-12-15 に、Wave 0 を完了とみなし、PB51 の弱い依存 `(GA18)` を足して計画を模擬した）:
  - A: PM23 → PM22 → GA17 → GA15 → GA18 → PB51 → GA16。共有するファイル: PM23 と PM22 は `src/runtime/os.c`・`tests/os_runtime.c`。PM22 と GA15 は `src/runtime/cpu.c`・`src/llvm.rs`・`crates/tsuzuri-fast-backend/src/lib.rs`。PM22・PB51・GA16 は `src/driver.rs`・`docs/architecture/02-build-cache-and-platform.md`。GA17・GA18・PB51・GA16 は `src/cache.rs`（GA16 を除き `tests/cache.mjs` も）。GA15・PB51・GA16 は `scripts/toolchain/smoke.mjs`。PM22 と GA16 は `tests/size.mjs`。順序は弱い依存で決める: PM22 の `(PM23)`、PB51 の `(GA18)`（GA18 の古いロックの判定を、PB51 が新しい走査のロックとステージングの段へ移す。PB51 の設計 Phase 1 の 5）。ほかは優先度・規模・ID の順。
  - B: PB46 → PR49（`docs/architecture/03-frontend-and-types.md` を共有する。PB46 は `:595`、PR49 は `:94`）。
  - C: GA19（Wave 1 のほかの子チケットと影響ファイルが重ならない）。
  - PB51 の依存に弱い依存 `(GA18)` がないと、`train` はレーン A を PM23 → PB51 → PM22 → GA17 → GA15 → GA18 → GA16 の順に出す。その場合も GA18 を PB51 の前に実装する。
- **共有の合成ホットスポット**: `docs/benchmarks.md`・`docs/language.md`・`docs/architecture.md`・`_perfs/README.md`・`_features/README.md`・`_features/GUIDE.md`・`_features/GUIDE-LITE.md` は、並列のレーンでは編集しない（`scripts/repo-kb/train.mjs:6-14`、G70）。章の原稿は各子チケットのコミットで直し、`node scripts/gen-docs.mjs` の再生成と台帳の更新は締めくくりで 1 回だけ行う。ホットスポットを直す子チケット（GA16 の `docs/benchmarks.md`・`_features/GUIDE.md`・`_features/README.md`、GA19 の `_features/GUIDE.md`・`_features/GUIDE-LITE.md`）は、その部分を統合したブランチで同じチケットのコミットに入れる（PW00 の PX05 と同じく、`git commit --amend` か、`git commit --fixup` と `git rebase --autosquash`）。GA16 が直す `docs/benchmarks.md` の hello の構成は、Wave 0 の PX06 が同じ形ですでに書いていれば、書き直さない（PX06 の着手条件）。
- **コミットの単位（D4）**: 子チケットごとに 1 つの自己完結したコミットにし、そのコミットでチケットを `_completed/` へ移す。例外は 2 件である。PM22 は、動作を変えない準備のコミット（`generate_checksum.py` を HEAD の `cpu.c` に揃え、一致の検査を足す。PM22 の D8）と本体のコミットの 2 つにし、Phase 2（CRC 表の遅延生成）を行う場合は、統合したブランチで 3 つ目のコミットにする（PM22 の D6。`tests/checksum.rs` と `docs/architecture/03-frontend-and-types.md` も直す）。GA19 は、生成スクリプトのコミット（直し方 1〜4）と `numeric.ll`・`math.ll` の作り直しのコミットの 2 つにする（GA19 の D2）。同じチケットのコミットは並べて置き、トレインから外すときは一緒に外す。移したファイルへの、ほかのチケットと台帳からのリンクは、締めくくりのコミットで直す（PW00 の設計と同じ）。
- **独立レビュー**: 健全性とセキュリティに関わる子チケットは、PR の前に独立したレビュアーのレビューを 1 回受ける。PB46（2 か所の条件の同期と、宛先への直接書き込み）、PR49（保持の表と付け替えの表の共有、`debug_assert!`、ビルド同値テストのウォームが縮小解析を通ること（段 `std-summary-reduced`））、PM23（バッファの伸長・縮小と EOF の確認）、PM22（CPU 機能の値の符号化と、Darwin の pthread の初期値を置き換える 1 回だけの初期化）、PB51（ほかのプロセスが使っている項目の掃除、`.evicted` のカーソル、区画の割合による上限の按分）、GA15（Mach-O でだけセクションを付ける判定、fast バックエンドの配置、書き込めるセグメントの定数の検査）。
- **CI**: Wave 1 の PR には `ci:full` を付ける。`src/runtime/`（PM22・PM23・GA15）、キャッシュ（PB51・GA16・GA17・GA18）、ツールチェーン（GA15・GA16 の `scripts/toolchain/`）、全ターゲットの生成コード（PB46）に触れるためである。`docs.yml` も、`src/`・`std/`・`docs/`・`benchmarks/` の変更で走る。
- **VSIX の利用者への効果**: PM22 の `__DATA` の削減は、Apple ld の構成でだけ効く。VSIX の macOS の同梱ツールチェーン（zig のリンカー）に届くのは、GA16 の既定案 C（同梱の LLD での最終リンク）が入ったときである。GA16 が C を見送った場合（GA16 の進め方 2）は、Wave 1 の後も VSIX の構成には届かないことを、締めくくりの記録に書く。既定案 C は GA15 の定数の置き場所も Apple ld と同じにするが、GA15 はリンカーに頼らず、コード生成でセクションを付ける（GA15 の D1）。

## 実装手順

1. **変更**: なし。**内容**: 着手条件を確かめ、トレインを計画する（`--exclude` は使わない。PW00 の D4）。出力に Wave 1 の子チケット 10 件（PW00 の S4 で移した子チケットがあれば、状態を `todo` に戻したうえで、それも）がすべて入り、レーン A で GA18 が PB51 の前にあることを確かめる。入らなければ `--limit` を上げる（Wave の外の todo のチケットも同じ計画に出て、件数の上限で子チケットを押し出しうる）。Wave の外のチケットが出たら、このトレインでは実装しない（計画の出力から外す）。**確認**: `node scripts/repo-kb.mjs ticket PW00`、`node scripts/repo-kb.mjs train --limit 12 --lanes 3`。
2. **変更**: 子チケットの各ファイル（レーンの作業ツリー）。**内容**: レーン A・B・C で、子チケットごとに 1 つのコミットで実装する（PM22・GA19 は 2 つ。D4）。各子チケットは、自分の before を測ってから変更する。**確認**: 各子チケットの「確認」の手順と T0〜T1。
3. **変更**: PM22 のコミット（Phase 2 の判定の記録。Phase 2 を行う場合は 3 つ目のコミット）、GA16・GA19 のコミット（ホットスポットの部分）。**内容**: レーンの作業を統合したブランチに入れ、T2 を実行し、独立レビューを受ける。PB46 と PM22 の Phase 1 を入れた状態で deflate の `__TEXT` の実使用を測り、PM22 の D6 のとおり Phase 2 を行うか見送るかを決めて、PM22 の決定事項に書く。GA16・GA19 のホットスポットの部分を、統合したブランチでそれぞれのコミットに入れる（設計）。**確認**: `cargo clippy --workspace --all-targets -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --workspace`、`sh scripts/check-runtime-includes.sh`、deflate の `--strip` の実行ファイルの `otool -l` の `__TEXT` の実使用。
4. **変更**: なし（`target/perf/PW01-after` だけ）。**内容**: Wave 1 の after を、PW00-after と同じ計測機で測る。Wave 1 の全コミットを入れた統合したブランチから `cargo build --release --locked` で作ったコンパイラを `target/perf/PW01-compiler/tsuzuri` に写して使う。アルゴリズムベンチは全 9 言語を同じ実行で測る（公開表の列を 1 回の実行の値にする。PX05 の D5 と同じ考え方）。PW01-after は Wave 2 の before を兼ねるので、Wave 2 の計測対象のうち既存の系列（PR50 の `run-rational.mjs`、PB47 の `build-runtime-warm`）も測る（PW02 の着手条件）。記録には、PX06 の記録の規約 2 のとおり、ソースの識別とトレインの PR の番号を書く。Vulkan のある機械なら、PR49 の GPU の行列積も測る（下の最後のコメントの行）。PB51 の `cache-evict` と GA16 の同梱構成のサイズは、それぞれのチケットの before・after の記録を使う（PB51 の `measure.mjs` は作業用でコミットしない）。比較の基準は PW00-after で、着手条件の 3 つ目で before を測り直した場合は `target/perf/PW01-before` にする。**確認**:

   ```sh
   node scripts/slot.mjs -- cargo build --release --locked
   mkdir -p target/perf/PW01-compiler && cp target/release/tsuzuri target/perf/PW01-compiler/tsuzuri
   T=target/perf/PW01-compiler/tsuzuri
   shasum -a 256 $T && $T --version && $T toolchain info && git status --porcelain && uptime
   git rev-parse HEAD:src HEAD:crates HEAD:std HEAD:guide HEAD:Cargo.toml HEAD:Cargo.lock
   TSUZURI_ZIG=target/toolchain/zig/zig node benchmarks/run-algorithm.mjs $T \
     --suites deflate,regex,dijkstra --metrics target/perf/PW01-after \
     --out target/perf/PW01-after/algorithm.json --markdown target/perf/PW01-after/algorithm.md
   node benchmarks/run-build.mjs $T --out target/perf/PW01-after --sizes 20 \
     --languages tsuzuri --variants build,build-std-warm,build-runtime-cold,build-runtime-warm
   node benchmarks/metrics.mjs size $T --out target/perf/PW01-after --project examples/hello --project examples/io \
     --project benchmarks/algorithm/deflate/tsuzuri --project benchmarks/algorithm/regex/tsuzuri \
     --project benchmarks/algorithm/dijkstra/tsuzuri
   node benchmarks/metrics.mjs process $T --out target/perf/PW01-after
   node benchmarks/run-rational.mjs $T --samples 9 --out target/perf/PW01-after   # Wave 2 の PR50 の before
   uptime
   node benchmarks/metrics.mjs report target/perf/PW01-after --baseline target/perf/PW00-after
   # Vulkan のある機械なら: node benchmarks/run-gpu-ops.mjs $T --runs 9 --metrics target/perf/PW01-after
   ```

5. **変更**: `docs/benchmarks.md`、`benchmarks/results.md`、`benchmarks/results.html`、`docs/language.md`・`docs/architecture.md`（再生成）、`_perfs/README.md`、`_features/README.md`、このチケット、子チケットへのリンクを持つチケット。**内容**: Wave 1 の締めくくりのコミット。
   - 実装手順 4 の `report` の表を、コンパイラの SHA-256・ソースの識別・前後の負荷とともに、このチケットの完了の記録（締めくくりで足す節）に貼る。
   - 公開値: `docs/benchmarks.md`・`benchmarks/results.md`・`benchmarks/results.html` の、Wave 1 で変わった値（アルゴリズムベンチのビルド時間・サイズ・RSS・`regex_dfa`・`regex_captures`、hello の値）を PW01-after の値にし、PX06 の記録の規約のとおりに出所を書く。成果物サイズの値には、Apple ld の構成の値であることを書く（PM22）。
   - PR49 の分: `benchmarks/results.md` §8.3 の注記（起票時の `:340`）を外し、`Gpu.matmul_relaxed` の 512²・1024²（Vulkan と `Gpu.Auto`）の行を測り直した値にする。`docs/benchmarks.md` の GPU の項（起票時の `:279-282`）を直し、PB36（`6af722a9`）から PR49 までのウォームのビルドが CPU 参照で動いていたことを 1 行で書く。
   - PB51 の分: `cache-evict` の before・after の表（PB51 の記録）を `docs/benchmarks.md` に記録する。
   - `node scripts/gen-docs.mjs` を 1 回だけ実行する（子チケットの章の原稿。ドキュメントの節）。
   - 台帳: `_perfs/README.md` の PB46・PM22・PR49・PM23・PB51 の行と、`_features/README.md` の GA15〜GA19 の行（PW00 の S4 で移した子チケットがあれば、その行も）を `done` にし、`_completed/` のパスへ直す（S2 で PW02 へ移した子チケットの行は `blocked` のままにする）。第6フェーズの節の「Wave ごとの実測」に、Wave 1 の before / after の出所（`docs/benchmarks.md` の節と、このチケットの完了の記録へのリンク）と、見込み（この「現状と計測」）との違いを 1 行で書く。
   - 子チケットが `_completed/` へ移したファイルへのリンクを、このチケット・Wave 2・3 のチケット・台帳・ほかの文書で直す。
   - PB46 の支配ユニットの記録（PB46 の手順 9）を、このチケットの完了の記録に写し、PB49 と PW03 が参照できるようにする。
   - 利用者に見える変化を、トレインの PR の説明に書き、次の VSIX のリリースの項目として引き継ぐ（`vsc/CHANGELOG.md` は、このコミットでは変えず、リリースのときに書く）: PR49 の D6 の 3 点、GA17 の D2（修正の前に Xcode を切り替えたことがあれば、キャッシュを一度消す）、PB51（項目の多いキャッシュで、上限によって消える項目が増える）、GA16 の既定案 C を入れた場合の、VSIX の macOS の実行ファイルのリンクとサイズの変化。
   - PW01 を `done` にして `_completed/` へ移す。

   **確認**: `node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`、`node scripts/repo-kb.mjs build`（警告なし）、`node scripts/repo-kb.mjs verify`、`node scripts/check-guide-lite.mjs`（GA19 が GUIDE-LITE を直す）、`node scripts/check-pr-ready.mjs`。`benchmarks/results.html` をブラウザーで開いて、表示とコンソールのエラーがないことを確かめる。
6. **変更**: なし。**内容**: AGENTS.md の CI 節のとおりに PR を作り、`ci:full` を付ける。CI で走らない検査の結果（テスト計画）と、Wave 1 の Tsuzuri-Reference の PR を、PR の説明に書く。**確認**: `gh run list --branch <トレインのブランチ>` のすべてのワークフローが通ること。

## テスト計画

- 統合したブランチで T2。PB46 は native と WASM の `-O0`・`-O3`（fast バックエンドは `-O0` だけ）で確かめる。
- PM22・PM23 は `sh scripts/check-runtime-includes.sh`、`tests/os.mjs`（`ci.yml`）、`tests/size.mjs`（`targets.yml`・`windows.yml`）と、Windows を含む全ホストの CI（`ci:full`）。PM22 は `tests/cpu_kernels.mjs`・`tests/cpu_dispatch.mjs`・`tests/stack_overflow.mjs` でも確かめる。GA24（Wave 0）の後、この 3 つは `ci.yml`（linux-x64）で走る。macOS ではどの CI でも走らないので、手元（macOS arm64）の結果を PR の説明に書く。
- PR49 のビルド同値テストは、CI で走る Rust のテストに置く（PR49 の D3）。`tests/gpu_ops.mjs` と `benchmarks/run-gpu-ops.mjs` は CI で走らないので、Vulkan のある専用機の結果を PR の説明に書く。
- `tests/cache.mjs` は、CI では `windows.yml` の W6 でだけ走る。PB51・GA17・GA18 の Node の検査は、手元の macOS と Linux でも走らせ、結果を PR の説明に書く（GA17 の macOS だけの E2E を含む）。PB51 は `cargo nextest run --locked --lib cache::tests` と、同梱ツールチェーンの smoke（`vscode.yml`）でも確かめ、生成物が変わらないことを `cmp` で確かめる。
- GA15 は、`tests/macos_hardening.mjs`（`targets.yml`。Apple ld の構成）、同梱構成の判定（`scripts/toolchain/smoke.mjs`。`vscode.yml` の darwin-arm64）、darwin-arm64 の `tests/fast_backend.mjs`（`targets.yml`）で確かめる。ELF・COFF・WebAssembly の `--emit llvm` の出力が変わらないことも確かめる。
- GA16 の同梱構成のサイズの計測は、`targets.yml` の darwin-arm64 の `strings-tools` の job で走る（GA16 の D2）。
- GA19 の `--check` は、CI に clang 22.1.8 がないので手元で確かめ、結果を PR の説明に書く（GA19 の対象外）。`math.ll` の作り直しは、`cargo nextest run --locked --test suite_numeric math::`、`node tests/math.mjs target/release/tsuzuri`（Node 24）、`cargo nextest run --locked --workspace` で確かめる。
- 速度の閾値を共有 CI の合否にしない（AGENTS.md）。

## ドキュメント

- 章の原稿は各子チケットのコミットで直し、`node scripts/gen-docs.mjs` は締めくくりで 1 回だけ実行する: PB46（`docs/architecture/03-frontend-and-types.md:595`）、PR49（同 `:94`）、PM22（`docs/architecture/01-overview-and-principles.md`・`02-build-cache-and-platform.md`）、PM23（`docs/architecture/01-overview-and-principles.md:244`、`docs/language/02-io-trap-debug-test.md:110`）、PB51（`docs/architecture/02-build-cache-and-platform.md:8`・`:13`）、GA15（`docs/language/06-numerics-recursion-abi.md`）、GA16（`docs/architecture/01-overview-and-principles.md`・`02-build-cache-and-platform.md`）、GA17・GA18（`docs/architecture/02-build-cache-and-platform.md`）、GA19（`docs/architecture/06-verification-and-roadmap.md`）。
- Tsuzuri-Reference（Wave 0 の GA22・GA21 の Reference の PR の後に重ね、トレインの PR の説明にすべて書く）: PM23（`docs/stdlib/sys/file.md`。PM23 の D6）、PB51（`docs/compiler/cli.md` の「ビルドキャッシュ機構」の表と段落）、GA15（`docs/compiler/platforms.md` の表）、GA16（`TSUZURI_LINKER` の説明を変える場合だけ `docs/compiler/options.md`）。PB46・PM22・PR49・GA17・GA18・GA19 は Reference を変えない見込みで、着手時に確かめ、理由を PR の説明に書く。
- `docs/benchmarks.md`・`benchmarks/results.md`・`benchmarks/results.html` の Wave 1 の後の値（実装手順 5）。
- 利用者に見える変化（実装手順 5）を、トレインの PR の説明と、次の VSIX のリリースの項目に書く。

## 受け入れ条件

- [ ] 子チケット 10 件と PW00 の S4 で移した子チケットのうち、S2 でトレインから外したものを除くすべてが `done`（または理由を記録した `rejected`）であること。S2 で外した子チケットは `blocked` で、PW01 の依存と子チケットの表から外し、PW02 の依存と子チケットの表へ移してあること。`rejected` にした子チケットに依存するチケット（PB46 → PB49、PR49 → PR51、PM23 → PM27、PB51 → PB47）は、同じコミットで依存を直すか `rejected` にする（`node scripts/repo-kb.mjs train` は `rejected` の依存を満たされたとみなさない）。GA19 を `rejected` にする場合は、Wave 2 の `numeric.ll` の作り直しの手順を PW02 で決め直す。
- [ ] Wave 1 の after（`target/perf/PW01-after`）が、PW00-after と同じ計測機で測られ、`report --baseline target/perf/PW00-after`（着手条件の 3 つ目で測り直した場合は `--baseline target/perf/PW01-before`）の表と、コンパイラの SHA-256・ソースの識別・PR の番号・前後の負荷が、このチケットの完了の記録にある。
- [ ] `_perfs/README.md` の第6フェーズの節の「Wave ごとの実測」に、Wave 1 の before / after の出所（`docs/benchmarks.md` の節へのリンク）と、見込み（この「現状と計測」）との違いが 1 行で書かれている。
- [ ] PR49 の `Gpu.matmul_relaxed` の行と注記、PM22 の成果物サイズの構成、PB51 の `cache-evict` の表が、公開文書に反映されている。
- [ ] Wave 1 の Tsuzuri-Reference の PR（PM23・PB51・GA15、変える場合は GA16）がマージされ、トレインの PR の説明に書いてある。
- [ ] `node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`、`node scripts/repo-kb.mjs build`（警告なし）、`node scripts/repo-kb.mjs verify`、`node scripts/check-pr-ready.mjs` が通り、`ci:full` の CI がすべて通る。

## 落とし穴

- サイズの効果はページ単位でしか現れない。子チケットの効果を KiB で足し合わせず、組み合わせた状態で測る。
- macOS の VSIX の同梱ツールチェーンでは、GA16 の既定案 C が入るまで、PM22 の `__DATA` の削減は現れない。計測は Apple ld の構成で行い、その旨を記録する（設計）。
- `target/perf/` は計測機の手元にしかない。after は PW00-after と同じ計測機で測る。ほかの機械の値とは比べない（PX06 の規約 8）。
- `--exclude` で Wave の外のチケットを外さない（PW00 の D4）。
- PB51 と GA18 は、`src/cache.rs` の `evict` の同じループを変える。GA18 を先に入れ、PB51 はその古いロックの判定を新しい段へ移す。逆の順にすると、PB51 が書き直したループに GA18 を入れ直すことになる。
- ホットスポット（`docs/benchmarks.md`・`_features/GUIDE.md` など）を並列のレーンで直さない。GA16・GA19 のその部分は、統合したブランチで同じチケットのコミットに入れる（設計）。

## 対象外

- Wave 2 以降の施策と、承認が要る変更。
- 自動 ThinLTO の閾値、`--lto` を指定しないときの既定の方式、同梱ツールチェーンでの自動 ThinLTO の有効化（この計画のどのチケットも扱わない。PW03 の対象外）。

## 決定事項

- **D1（起票時、委任で決定。既定案）**: 性能改善計画（改訂 2）の Tier A のうち、承認が要らず優先度の高い 4 件（PB46・PM22・PR49・PM23）を Wave 1 とする。PM22（P1）は PM23 と `src/runtime/os.c` を共有するので、同じ Wave に入れる。
- **D2（2026-12-15、委任で決定。既定案）**: PB51（P1、承認不要）を Wave 1 に加える。理由: 既定の経路（ソースを変えた後のビルド）の `cache` 段が項目数に比例して伸び、文書の 2 GiB の上限が 4,096 項目を超えると効かない既存の問題で、承認が要らない。Wave 2 の PB47 が PB51 の `evict_if_due(EVICT_INTERVAL_MS)` を使うので、PB47 より前の Wave に置く。
- **D3（2026-12-15、委任で決定。既定案）**: 別の調査で起票された GA15〜GA19（#322 で `main` に入った）を Wave 1 の子チケットにし、依存を PW00 にする。理由: どれも Wave 1 の子チケットと同じコードを変える。GA15 は PM22 と `src/runtime/cpu.c`・`src/llvm.rs`・高速バックエンドの `lib.rs` を、GA16 は PM22・PB51 と `src/driver.rs`・`src/cache.rs`・`tests/size.mjs`・章の原稿を、GA17・GA18 は PB51 と `src/cache.rs`・`tests/cache.mjs` を共有する。GA19 は、Wave 2 の PM25・PR50 が `numeric.ll` を作り直す前に、clang の版の固定と `--check` を入れる。GA16 の既定案 C は、PM22 の `__DATA` の削減を VSIX の利用者に届ける。Wave の外に残すと、どの Wave のトレインの計画にも出る。`--exclude` で外すと、外したチケットの影響ファイルがロックされ、Wave の子チケットの大半が選ばれなくなる（PW00 の D4）。どれも承認は要らない（GA16 は、Apple の `ld` の案を選ぶ場合に判断を記録する）。
- **D4（2026-12-15、委任で決定。既定案）**: 子チケットごとに 1 つの自己完結したコミット（G70）の例外として、PM22 と GA19 を 2 つのコミットにする。PM22 は、動作を変えない準備のコミット（生成元を HEAD の `cpu.c` に揃え、一致の検査を足す。PM22 の D8）を本体の前に置き、Phase 2 を行う場合は統合したブランチで 3 つ目のコミットにする（PM22 の D6）。GA19 は、生成スクリプトの変更と `math.ll` の作り直しを分ける（GA19 の D2）。理由: PM22 は、生成元のずれを先に直すと、本体のコミットの再生成の差分がキャッシュの行だけになり、準備のコミットは単独で戻せる（PM22 の D8）。GA19 は、`math.ll` の約 1.5 万行の再生成の差分を、生成スクリプトの変更と分けてレビューできるようにする（GA19 の D2）。同じチケットのコミットは並べて置き、トレインから外すときは一緒に外す。
