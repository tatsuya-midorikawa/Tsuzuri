# PW02: Wave 2: ランタイムのコンパイルの並行化、定数出力の直接下降、書式の入口の分割、`r64` の高速経路の拡張

| 項目 | 内容 |
| --- | --- |
| ID | PW02 |
| 分類 | Wave（実装単位の親チケット。性能改善計画（改訂 2）の Wave 2） |
| 優先度 | P1 |
| 規模 | L（子チケット 4 件。PB47 M、PM24 M、PM25 M、PR50 M。4 件は 1 つのレーンで順に実装する） |
| 依存 | [PW01](PW01-wave1-approval-free-p0-measures.md), [PB47](PB47-overlap-runtime-object-compiles-with-codegen-units.md), [PM24](PM24-literal-and-integer-io-puts-direct-utf8-write.md), [PM25](PM25-static-format-spec-entry-points-and-exact-fixed-formatter.md), [PR50](PR50-rational-exact-overflow-fast-path.md) |
| 後続 | [PW03](../PW03-wave3-conditional-measures-after-remeasurement.md)、Wave 3 の子チケット（[PB48](../PB48-numeric-runtime-family-partition-for-embedded-builds.md)・[PB49](../PB49-dominant-codegen-unit-deterministic-split.md)・[PB50](../PB50-finer-thinlto-partitions-for-edit-rebuilds.md)・[PM26](../PM26-wasm-write-only-module-allocator-exports.md)・[PM27](../PM27-os-decode-ascii-buffer-adoption.md)・[PR51](../PR51-gpu-matmul-register-blocked-tiles.md)・[PR52](../PR52-three-stage-array-pipeline-fusion.md)・[PR53](../PR53-closed-world-dyn-devirtualization.md)・[PR54](../PR54-map-set-single-level-chunk-lookup.md)） |
| 関連 | [PR04](PR04-number-formatting.md), [D07](../../_features/_completed/D07-string-interpolation.md), [D16](../../_features/_completed/D16-rational-primitives.md), [PM17](PM17-elide-unused-blocking-hooks-and-const-writeln-binary-size.md), [PR47](PR47-r64-alternating-harmonic-same-machine-ab-and-bisect.md)（Wave 0。PR50 の基準値と、退行の有無の結論）, [GA19](../../_features/_completed/GA19-runtime-ir-generator-clang-version-not-pinned.md)（Wave 1。`numeric.ll`・`math.ll` の作り直しの手順）, [PB51](PB51-whole-build-cache-evict-scans-metadata-on-every-store.md)（Wave 1。PB47 が使うキャッシュの掃除の入口） |
| 子チケット | PB47・PM24・PM25・PR50 |
| 状態 | done |
| 起票 | 2026-12-14（性能改善計画（改訂 2）の独立検証に基づく起票。HEAD `81f331fe`。2026-12-15 のレビューで、承認の項目、`numeric.ll`・`math.ll` の作り直しの手順、レーン、見送る子チケットの状態、基準値、テストの実行先、締めくくりを改めた。HEAD `c4c1db8e`） |
| 承認 | 子チケットのうち PM25 と PR50 は要承認。PM25 は D1（書式指定のために `numeric` へ関数を足す。D07 の範囲で、`math.ll` とすべてのプログラムの生成 IR の metadata の番号のずれを含む）と D5（Phase 2 の入口 `tz_soft_format_fixed_small` を PM13 の監査済みの表へ登録する。着手条件ではなく、承認がなければ登録だけをしない）。PR50 は D1（高速経路の判定と、文書化された半幅閾値の記述の改訂。Phase 2 の遅い経路の変更は D3 で承認不要）。PB47・PM24 は不要（PB47 は D5、PM24 は D6 に、承認不要の判断を記録する） |
| 改善する劣位 | 数値の書式（`{x:.6f}`）が、使わない shortest・exponent の変換と Schubfach 表をリンクする（`__text`＋`__const` 約 21 KB。実測モデル）。hello の `__text` が 9,552 B（実測）。`r64` の混合累積が 31.284 ms（公開値、Apple M1 Max）で、同じループの `f64`（1.009 ms。実測、高負荷下）の約 31 倍。ランタイムキャッシュが空のビルドで、ランタイムのオブジェクトを直列にコンパイルする（regex の `-O3` で約 1.0〜1.4 s 短くできる見込み。推定） |
| 手本にする既存実装 | バッチトレインの PR（AGENTS.md の CI 節、G70）と `node scripts/repo-kb.mjs train`。計測の記録は PX01 の形式と PX06 の記録の規約 |
| 主な影響ファイル | `benchmarks/results.md`, `benchmarks/results.html`, `benchmarks/algorithm/README.md`, `docs/benchmarks.md`, `docs/language.md`, `docs/architecture.md`, `_perfs/README.md`（締めくくりのコミットで変えるファイル。子チケットが変えるファイルは各子チケットの欄） |
| 計測対象 | Wave 2 の比較（PW01-after と同じ系列）: `benchmarks/run-build.mjs` の `build`（`--no-cache`）・`build-std-warm`・`build-runtime-cold`・`build-runtime-warm`（PB47）、`node benchmarks/metrics.mjs size`（`examples/hello`・`examples/io` の native と wasm32、algorithm の deflate・regex・dijkstra。PM24・PM25）、`benchmarks/run-rational.mjs`（PR50）、`benchmarks/run-algorithm.mjs`（deflate・regex・dijkstra）。子チケットだけの系列（PB47 の、試行ごとに空のキャッシュで測る algorithm の `-O3` のビルドなど）は、各子チケットの before / after で比べる。Wave 3 の before として、PW03 の計測対象のうち既存の系列も測る（実装手順 4） |

## 実装者向け早見

- このチケットは Wave 2 の親です。Wave 2 全体を 1 つのバッチトレインの PR（G70）にまとめ、子チケットごとに 1 つの自己完結したコミット、最後にこのチケットの締めくくりのコミットを置きます。子チケットのコミットは、そのチケットを `done` にして `_completed/` へ移し、移したファイルへのリンクも直します。
- 子チケットはどれも PW01 に依存するので、`node scripts/repo-kb.mjs train` は PW01 が `done` になってから選びます。着手の前に、PM25 の D1 と PR50 の D1 の承認を確かめてください。承認のない子チケットは、状態を `blocked`（理由と次に判断する時機）にし、このチケットの依存と子チケットの表から外して、残りで Wave を進めます（D1）。`todo` のまま残すと、次の `repo-kb train` が選びます。PM25 の D5 は着手条件ではありません。
- レーンは 1 つで、順序は PB47 → PM25 → PR50 → PM24 です（設計、D3）。PM25 → PR50 は PR50 の弱い依存 `(PM25)` で決まります。
- PM25 と PR50 は、それぞれのコミットの中で GA19（Wave 1）の手順で `numeric.ll`・`math.ll` を作り直します（設計、D2）。
- Wave 2 の before は PW01 が測る `target/perf/PW01-after` で、`target/perf/PW02-before` は作りません。PW01 の after を測ったコンパイラに含まれない Wave の外のコンパイラの変更が、このトレインの起点の `main` にあり、計測対象に効く場合だけ、測り直して作ります（D4）。
- 最初に読む: 子チケット 4 件の「実装者向け早見」、`target/perf/PW01-after`、GA19 の「直し方」、PB51 の「後続に提供するインターフェース」、PR47 の結論。

## 目的

Wave 1 の後の基準（`target/perf/PW01-after`）から、数値の書式と定数出力のコードサイズ、`r64` の演算速度、ランタイムキャッシュが空のときのビルド時間を改善し、Wave 2 の効果をまとめて測る。Wave 3 の取捨選択の材料になる Wave 2 の after（`target/perf/PW02-after`）を残す。

## 着手条件と停止条件

### 着手条件

- PW01 が `done` で、Wave 1 の after（`target/perf/PW01-after`）が記録されていること。これが Wave 2 の before になる（D4）。PW01 の締めくくりは `benchmarks/run-rational.mjs` と `run-build.mjs` の `build-runtime-warm` も測る（PW01 の実装手順 4）。それでも PW01-after にない「計測対象」の系列があれば、PW01 が残したコンパイラ（`target/perf/PW01-compiler/tsuzuri`）で、同じ計測機で `target/perf/PW01-after` に測り足し、その旨を記録する。PW01 の S2 でトレインから外して Wave 2 へ移した子チケット（`blocked`）があれば、状態を `todo` に戻してこの Wave の中で直し、それまでの間は、それに頼る子チケットが代わりの手順を使う（PW01 の S2）。
- Wave 1 の GA19 と PB51 が `done` であること（PW01 の完了に含まれる。PW01 の S2 で Wave 2 へ移した場合は、前の項のとおりこの Wave の中で直す。PB47 は PB51 に依存するので、PB51 の完了の後の計画で選ばれる）。GA19 は `generate.py`・`generate_math.py` に clang・llvm-link 22.1.8 の固定と `--check` を足し、PB51 は PB47 が使う `EVICT_INTERVAL_MS`・`evict_if_due` を作る。どちらかが `rejected` で閉じた場合は、子チケットに書いた代わりの手順に従う（GA19 は PM25 の D4 の最後の項、PB51 は PB47 の設計 Phase 1 の 7 の最後の項）。
- Wave 0 の PR47 が `done` で、同じ計測機（Apple M1 Max）での `r64` の基準値と、退行の有無の結論が記録されていること（PR50 の着手条件）。
- PM25 の D1 と PR50 の D1 について、利用者の承認（または委任による決定）が各子チケットの決定事項に記録されていること。承認のない子チケットは `blocked` にして、この Wave から外す（実装手順 1、D1）。PM25 の D5 は着手条件ではない（承認がなければ、Phase 2 の入口を PM13 の表に登録しないだけで、PM25 は Wave 2 に残る）。

### 停止条件

- **S1**: PM25 の固定小数・指数の入口が、既存の経路（`tz_soft_format_spec`）と 1 バイトでも異なる出力を出す場合（-0.0、NaN、Inf、丸めの境界、精度 0・22・23・4096 を含む。PM25 の S1・S4）。
- **S2**: PR50 の変更で、`r64`・`r128` の値、トラップの有無と位置、`Display` が 1 件でも変わる場合（PR50 の S1）。
- **S3**: PB47 の並行化の前後、または `TSUZURI_THREADS=1` と `8` で、生成物・警告とメッセージ・成功したビルドのキャッシュの内容が 1 バイトでも変わる場合（PB47 の S1・S2）。
- **S4**: 子チケットの効果が専用の計測機で確かめられない場合（PB47 の S3、PM24 の S3、PM25 の S3、PR50 の S6）。その経路を既定にせず、結果を記録して判断を仰ぐ（`_perfs/README.md` の運用ルール）。
- **S5**: 子チケットの 1 件が深い CI の失敗を起こした場合。そのコミットをトレインから外し（`git rebase --onto`）、残りを先に進める（G70）。外した子チケットは、承認のない子チケットと同じく `blocked` にする（D1）。

## 現状と計測

起票時の見込み（性能改善計画（改訂 2）の到達見込みを、子チケットの起票とレビューで直した値）。サイズは Apple ld の構成で、`__TEXT` の実使用からページ単位に算出した。どれも Wave 1 の after（`target/perf/PW01-after`）で取り直す。

| 指標 | Wave 1 の後（見込み） | Wave 2 の後（見込み） | 根拠 | 主な子チケット |
| --- | ---: | ---: | --- | --- |
| deflate strip（Mach-O） | 約 132 KiB | 約 116 KiB | 推定（PM25 の削減量は実測モデル −21,308 B。`__text` −11,240 B、`__const` −10,068 B） | PM25 |
| regex strip | 約 165 KiB | 約 149 KiB | 同上 | PM25 |
| dijkstra strip | 約 116 KiB | 約 100 KiB | 同上 | PM25 |
| hello の `__text`（ファイルは約 34 KB のまま） | 9,552 B | 約 0.5〜1.0 KB | 今の値は実測、後は推定 | PM24 |
| hello の wasm32 `-O3` | 8,146 B | モジュール約 1.5〜2.5 KB | 今の値は実測、後は推定 | PM24 |
| `r64` の混合累積（10^6） | PR47 の後の値（起票時の公開値 31.284 ms、Apple M1 Max） | Phase 1 で約 8.5〜10 ms、Phase 2 も採れば約 5〜9 ms | 推定（C の模擬の比。Phase 1 で約 3.5 倍） | PR50 |
| ランタイムキャッシュが空の `-O3` ビルド（regex、system clang の自動 ThinLTO） | 直列（`numeric.ll` の `-O3` 1,773 ms を含む 3,191 ms の連鎖） | −1.0〜−1.4 s | 今の値は実測（高負荷下）、後は推定（直列の連鎖から得られる上限は −1.42 s） | PB47 |

- PB47 の効果は、ランタイムキャッシュが空のビルドと `--no-cache` のビルドだけに出る。温まったランタイムキャッシュ、VSIX の同梱ツールチェーンで `--cpu generic` の事前ビルドが一致するビルド、無変更のウォームビルドでは 0 で、悪化しないことを確かめる。同梱ツールチェーンの既定の `-O3` は単一モジュールなので、Phase 1 で重なるのはランタイム同士の分（約 −0.6 s。推定）だけである（module のコンパイルとも重ねるのは PB47 の Phase 2。D4）。
- PM25 の効果は、`__TEXT` の実使用がページ境界を越えたときだけファイルの大きさに現れる。Wave 1 の PB46・PM22 と組み合わせた状態で測り、子チケットごとの KiB を足し合わせない。ELF・PE・WASM と VSIX の同梱ツールチェーンは未計測。
- PM24 の効果は `__text` と WebAssembly のモジュールに出る。native の hello のファイルは既に C と同じページ数で、ほとんど変わらない。

## 子チケット

| ID | 題名 | 規模 | 承認 | レーンの中の順序と、共有するファイル |
| --- | --- | --- | --- | --- |
| [PB47](PB47-overlap-runtime-object-compiles-with-codegen-units.md) | ランタイムキャッシュが空のときの `numeric`・C ランタイム・report のコンパイルを、コード生成ユニットのコンパイルと並行に行う | M | 不要（D5 に判断を記録） | 1（`docs/architecture/02-build-cache-and-platform.md` を PM24 と共有。Wave 2 で `src/driver.rs` を変えるのは PB47 だけ） |
| [PM25](PM25-static-format-spec-entry-points-and-exact-fixed-formatter.md) | 書式指定から静的にフォーマッタの入口を選び、固定小数だけを使うプログラムに shortest・exponent の変換と Schubfach 表をリンクしない（Phase 2: 厳密な u128 固定小数） | M | 要（D1。D5 は Phase 2 の登録だけで、着手条件ではない） | 2（`src/runtime/numeric.c`・`numeric.ll`・`math.ll`・`tests/features.mjs` を PR50 と、`src/llvm/emitter_builtins.rs`・`tests/size.mjs` を PM24 と共有） |
| [PR50](PR50-rational-exact-overflow-fast-path.md) | `r64`・`r128` の四則演算の高速経路を、半幅閾値の判定から、未約分の結果が収まるかの判定（成分のビット長の和。D2）へ広げる（D16 の拡張） | M | 要（D1。Phase 2 は D3 で不要） | 3（PM25 の後。弱い依存 `(PM25)`。PM25 が `blocked` でも選べる） |
| [PM24](PM24-literal-and-integer-io-puts-direct-utf8-write.md) | リテラル・整数・`bool` を出力する `IO.puts` などの呼び出しを、コンパイル時の UTF-8 で `tsuzuri_io_write` へ直接下降する（PM17 の設計項目 2。旧名 `IO.writeln`） | M | 不要（D6 に判断を記録） | 4（PM25・PB47 との意味の順序はない。優先度 P2 なので最後に並ぶ） |

## 変えてはいけない意味

- PM24・PM25 は出力のバイト列を変えない。PR50 は `r64`・`r128` の値、トラップの有無と位置、`@checked` の例外、`Display`・`Hash`・比較の結果を変えない。PB47 は生成物、警告とメッセージの内容と順序、成功したビルドのキャッシュの内容を変えず、出力と診断の順序はスレッド数によらない。
- 生成 IR の決定性（同じ入力から同じ IR。並列の emit を含む）を保つ。
- PM25・PR50 の `numeric.ll`・`math.ll` の作り直しでは、`FIRST_METADATA`（`src/llvm.rs:5959-5973`）を通じて、すべてのプログラムの生成 IR の metadata の番号が同じ量だけずれる。意味と出力は変わらない（PM25 の D1 の承認の範囲）。

## 仕様

### 前提とする他チケットのインターフェース

- PW01: Wave 1 の after（`target/perf/PW01-after`）。Wave 2 の before で、この Wave の計測対象の系列を含む。
- PR47（Wave 0）: 同じ計測機（Apple M1 Max）での `r64` の基準値（`target/perf/PR47-after`）と、退行の有無の結論。退行がなければ HEAD の値がそのまま基準になる。`run-rational.mjs` の `f64` の変種（PR47 の D3）。
- PX05（Wave 0）: 是正したハーネス（`build-std-warm` の新設と、ランタイムキャッシュを空にする系列と温める系列の区別）。
- GA19（Wave 1）: `generate.py`・`generate_math.py` の clang・llvm-link 22.1.8 の固定と版の検査、出力の正規化、`--check`、`generate.py` → `generate_math.py` の順の実行。
- PB51（Wave 1）: 定数 `crate::cache::EVICT_INTERVAL_MS`（10 分）と `evict_if_due`。複数の項目を保存する呼び出し側は、項目ごとに `store_entry` を呼び、最後に 1 回だけ `evict_if_due(EVICT_INTERVAL_MS)` を呼んで、その失敗をメッセージにしない（PB47 の D6）。
- PB46・PM22（Wave 1）: Wave 1 の後の `__TEXT` の実使用（PM25 のページ単位の見込みの起点）。

### 後続に提供するインターフェース

- PW03 へ: Wave 2 の after（`target/perf/PW02-after`）と、それを測ったコンパイラ（`target/perf/PW02-compiler/tsuzuri`）。Wave 3 の before で、取捨選択の判断材料になる。Wave 3 の子チケットの計測対象のうち既存の系列を含む（実装手順 4）。
- PB48 へ: PB47 のランタイムのオブジェクトの仕事の一覧（仮称 `RuntimeJobs`。族の集合ごとの `numeric` のオブジェクトをここに載せる）と、PM25・PR50 の後の `numeric.ll` の入口と大きさ（PB48 は族の表と大きさを取り直す。PM25 が足す `tz_soft_format_fixed`・`tz_soft_format_exponent`・`tz_soft_format_fixed_small` は、名前の規則で soft-format の族に入る）。
- PM26 へ: PM24 の後の、書き出しだけの WebAssembly モジュール（`-O1` 以上では出力の経路が文字列の変換とヒープを参照せず、ヒープに届くのは `tsuzuri_alloc`・`tsuzuri_free` の定義とエクスポートからだけになる）。
- `numeric.ll`・`math.ll` の `!N`・`#N` の最大値（PM25 と PR50 の完了報告）。後で `numeric.c` を変えるチケットの差分の基準になる。

## 設計

- **レーン（D3）**: `repo-kb train` の模擬では、Wave 2 の 4 件は 1 つの連結成分になり、1 つのレーンに PB47 → PM25 → PR50 → PM24 の順に並ぶ。4 件をつなぐファイルは次のとおり。
  - PB47 と PM24: `docs/architecture/02-build-cache-and-platform.md`。
  - PM24 と PM25: `src/llvm/emitter_builtins.rs`・`tests/size.mjs`。
  - PM25 と PR50: `src/runtime/numeric.c`・`numeric.ll`・`math.ll`・`tests/features.mjs`。
  - 章の原稿（`docs/language/*.md`・`docs/architecture/*.md`）は `scripts/repo-kb/train.mjs` の共有の合成ホットスポット（生成後の `docs/language.md`・`docs/architecture.md` など）ではないので、レーンをつなぐ。
  - 順序のうち PM25 → PR50 は、作り直す生成物を共有するので PR50 の弱い依存 `(PM25)` で表す。PB47 が先頭で PM24 が最後なのは `repo-kb train` の並べ方（優先度 → CI の範囲 → 規模 → ID）によるもので、意味の順序はない。1 つの温まった worktree で順に実装する。見送る子チケットがあれば、実装手順 1 の後で `repo-kb train` を計画し直し、その出力に従う。
- **`numeric.ll`・`math.ll` の作り直し（D2）**: PM25 と PR50 は、それぞれのコミットの中で `numeric.c` を直し、GA19 の手順で `numeric.ll` と `math.ll` を作り直す。生成のときだけ `TSUZURI_CLANG`・`TSUZURI_LLVM_LINK` を clang・llvm-link 22.1.8 にし、`generate.py`、`generate_math.py` の順に実行して、両方の `--check` が 0 で終わることを確かめる。`numeric.c` と作り直した 2 つのファイルは、子チケットの 1 つのコミットに入れる（G70）。GA19 の D2 の「別のコミット」は GA19 自身の `math.ll` の作り直しのことで、Wave 2 の子チケットには当てはまらない。
  - 確かめること（PM25 の D4・実装手順 2）: `!N`・`#N` を伏せた差分が、`numeric.ll` では足した・変えた関数とそれをインライン展開した関数、metadata の行だけであること。`math.ll` では番号のずれだけ（伏せた差分が 0 行）であること。2 つを続けた IR を LLVM 21・22 の `llvm-as` が受理すること。
  - `!N` の最大値が増えるのは想定どおりで、止める理由にしない（PM25 の Phase 1 の試行で 526 → 532）。`math.ll` の番号のずれは、すべてのプログラムの生成 IR の metadata の番号に及ぶ（変えてはいけない意味）。最大値は各子チケットの完了報告に書き、PR50 は PM25 の後の値と比べる。
  - GA19 が `rejected` で閉じた場合だけ、PM25 の D4 の最後の項に従う（`generate.py` の作業用の複製を `target/scratch/<ID>/` に置き、77 行目の正規化だけを直して clang 22.1.8 で実行する。リポジトリの `generate.py` は変えない）。
  - トレインの載せ直しで `numeric.ll`・`math.ll` が衝突したら、手で併合せず、併合した `numeric.c` から同じ手順で作り直す。
  - 作り直すと、ランタイムキャッシュのキーと、VSIX の事前ビルドの `numeric`・`math` のオブジェクト（`scripts/toolchain/runtime.mjs` が `.ll` の本文の hash で区別する）も変わる。`vscode.yml`（`ci:full`）で確かめる。
- **CI**: トレインの PR に `ci:full` を付ける。PB47 は子プロセスとキャッシュ（`targets.yml`・`windows.yml` の `tests/prebuilt_runtime.mjs`・`tests/codegen_units.mjs`、`windows.yml` の `tests/cache.mjs`）、PM25・PR50 は `src/runtime/`（全ホスト。`targets.yml`・`windows.yml` の数値の参照と、`vscode.yml` の事前ビルド）、PM24 は `targets.yml` だけで走る `tests/io.mjs` に触れる（テスト計画）。
- **独立レビュー**: PM25（丸めの正しさと D5 の上限。Phase 2 を入れる場合）と PR50（高速経路の健全性）は、PR の前に独立したレビュアーのレビューを 1 回受ける。
- **共有の合成ホットスポット**: `docs/benchmarks.md`・`docs/language.md`・`docs/architecture.md`・`_perfs/README.md` は子チケットのコミットでは直さない。章の原稿は各子チケットのコミットで直し、`node scripts/gen-docs.mjs` の再生成、公開値の記録、台帳の更新は締めくくりのコミットで 1 回だけ行う（G70）。
- **Phase**: 子チケットの Phase 2 は、各チケットの規則で採否を決める。PB47 は Phase 1 の after の後に D4 で決める。PM25 は Phase 1 の after の後に行い、Wave 2 のトレインに間に合わなければ Phase 1 で `done` にして、Phase 2 を新しいチケットにする（PM25 の D3）。PR50 は Phase 2 の候補を 1 つずつ測り、効果のあるものだけを残す。

## 実装手順

1. **変更**: このチケット（決定事項、依存、子チケットの表）と、見送る子チケットのファイル（状態と決定事項）。見送りがなければ変えない。**内容**: 着手条件を確かめる（`target/perf/PW01-after`、GA19・PB51・PR47 の状態、PM25 の D1 と PR50 の D1 の承認）。承認のない子チケットは、状態を `blocked` にし、理由と次に判断する時機（既定は PW03 の取捨選択）をその子チケットとこのチケットの決定事項に書き、このチケットの依存と子チケットの表から外す（D1）。この記録は、トレインのブランチの最初のコミット（親チケットのコミット）にする。**確認**: `node scripts/repo-kb.mjs build`（警告なし）。`node scripts/repo-kb.mjs train --limit 4 --lanes 3` の selected が、進める子チケットだけで、設計の順に 1 つのレーンに並ぶこと。Wave の外の todo のチケット（たとえば GA25・GA26 が残っている場合）も同じ計画に出て、件数の上限で子チケットを押し出しうるので、進める子チケットがすべて入らなければ `--limit` を上げる。ほかのチケットが選ばれたら、その扱いを決定事項に書く（`--exclude` は使わない。D3）。
2. **変更**: 子チケットの各ファイルと、それぞれの「主な影響ファイル」。**内容**: 設計のレーンの順に、子チケットごとに 1 つの自己完結したコミットで実装する。
   - 子チケットの before（`target/perf/<ID>-before`）は、トレインの中のそのコミットの親コミットのコンパイラで取る（PB47・PM25・PR50 の実装手順 1）。
   - 各コミットは、子チケットを `done` にして `_completed/` へ移し、移したファイルへのリンク（このチケット、ほかの子チケット、Wave 3 のチケット）を直す。
   - 再計測で見送る子チケットは `rejected` にして同じように移し、そのチケットを依存に持つチケットの依存を同じコミットで直す（`repo-kb train` は `rejected` の依存を満たされたとみなさない。`scripts/repo-kb/train.mjs:334-335`）。PM24 を見送るなら PM26 の依存も直す。

   **確認**: 各子チケットの「確認」の手順と T0〜T1。
3. **変更**: なし（レビューの指摘は、該当する子チケットのコミットに入れる）。**内容**: 統合したブランチで T2 を実行し、PM25 と PR50 の独立したレビューを受ける。**確認**: `node scripts/check-pr-ready.mjs`、`cargo clippy --workspace --all-targets -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --workspace`、`sh scripts/check-runtime-includes.sh`、`cargo build` の後の領域の Node のスイート（テスト計画の表）。
4. **変更**: なし（`target/perf/PW02-after` だけ）。**内容**: Wave 2 の after を、PW01-after と同じ計測機の負荷のない状態で測る（D4）。Wave 2 の全コミットを入れた統合したブランチから作ったコンパイラを `target/perf/PW02-compiler/tsuzuri` に写して使い、PW03 の比較のために残す。比較の基準は PW01-after で、D4 の例外で before を測り直した場合は `target/perf/PW02-before` にする。
   - 対象は、この Wave の「計測対象」（Wave 1 の after と比べる）と、Wave 3 の子チケットの計測対象のうち既存の系列（`run-build.mjs` の 200 モジュール、`run-apps.mjs`、`run-dyn.mjs`。Wave 3 の before になる）。子チケットが足す系列（`filter_pipeline`・`dyn_random`・`build-edit-body` の `-O3` など）は、Wave 3 の各子チケットの before で測る。
   - `benchmarks/run-gpu-ops.mjs` は Vulkan のある専用機で測る（`--runs 9 --metrics target/perf/PW02-after`）。測れなければ、その旨を記録し、PR51 の before で取る。
   - 記録は PX01 の形式と PX06 の記録の規約に従う（ブランチのコミットの代わりに、ソースの識別と PR の番号を書く。PX06 の D10）。

   **確認**:

   ```sh
   node scripts/slot.mjs -- cargo build --release --locked
   mkdir -p target/perf/PW02-compiler && cp target/release/tsuzuri target/perf/PW02-compiler/tsuzuri
   T=target/perf/PW02-compiler/tsuzuri
   shasum -a 256 $T && $T --version && $T toolchain info && git status --porcelain && uptime
   git rev-parse HEAD:src HEAD:crates HEAD:std HEAD:guide HEAD:Cargo.toml HEAD:Cargo.lock
   TSUZURI_ZIG=target/toolchain/zig/zig node benchmarks/run-algorithm.mjs $T \
     --suites deflate,regex,dijkstra --metrics target/perf/PW02-after \
     --out target/perf/PW02-after/algorithm.json --markdown target/perf/PW02-after/algorithm.md
   node benchmarks/run-build.mjs $T --out target/perf/PW02-after --sizes 20,200 \
     --languages tsuzuri --variants build,build-std-warm,build-runtime-cold,build-runtime-warm
   node benchmarks/metrics.mjs size $T --out target/perf/PW02-after --project examples/hello --project examples/io \
     --project benchmarks/algorithm/deflate/tsuzuri --project benchmarks/algorithm/regex/tsuzuri \
     --project benchmarks/algorithm/dijkstra/tsuzuri
   node benchmarks/run-rational.mjs $T --samples 9 --out target/perf/PW02-after
   node benchmarks/run-apps.mjs $T --metrics target/perf/PW02-after
   node benchmarks/run-dyn.mjs $T > target/perf/PW02-after/dyn.txt   # --metrics は PR53 が足す
   uptime
   node benchmarks/metrics.mjs report target/perf/PW02-after --baseline target/perf/PW01-after
   ```
5. **変更**: `docs/language.md`・`docs/architecture.md`（再生成）、`docs/benchmarks.md`、`benchmarks/results.md`、`benchmarks/results.html`、`benchmarks/algorithm/README.md`、`_perfs/README.md`、このチケット。**内容**: 締めくくりのコミット。
   - `node scripts/gen-docs.mjs` を 1 回だけ実行し、子チケットの章の原稿の変更を `docs/language.md`・`docs/architecture.md` に反映する。
   - Wave 2 の before / after の表と、子チケットが渡す値（PB47 の構成ごとの短縮量、PM24 の hello の大きさ、PM25 のサイズの表とページ数と未計測の構成、PR50 の before・Phase 1・after と D2 の比較）を、計測機・ソースの識別と PR の番号・コンパイラと clang の版・生データの保存先とともに書く。サイズは Apple ld の構成であることを書く。公開値の書き方は `.github/instructions/benchmarks.instructions.md` に従う（`docs/benchmarks.md` の生成された表の値を変えるなら `docs/benchmarks-data/*.json` を直して `node scripts/gen-docs.mjs` で作り、`benchmarks/results.html` は表と図のデータの両方を直す）。
   - 実装手順 4 の `report` の表を、コンパイラの SHA-256・ソースの識別・前後の負荷とともに、このチケットの完了の記録（締めくくりで足す節）に貼る。
   - 台帳（`_perfs/README.md`）の PB47・PM24・PM25・PR50 と PW02 の行を直し、第6フェーズの節の「Wave ごとの実測」に、Wave 2 の before / after の出所（`docs/benchmarks.md` の節と、このチケットの完了の記録へのリンク）と、見込み（この「現状と計測」）との違いを 1 行で書く。数値は写さない（PX06 の D6）。`blocked` のまま残した子チケットがあれば、その行と理由を書く。
   - このチケットを `done` にして `_completed/` へ移し、移したファイルへのリンク（Wave 3 のチケットの依存など）を直す。トレインの PR の説明に、Wave 2 の Tsuzuri-Reference の PR（または更新がない旨）を書く。

   **確認**: `node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`、`node scripts/repo-kb.mjs build`（警告なし）、`node scripts/repo-kb.mjs verify`、`node scripts/check-pr-ready.mjs`。

## テスト計画

PM24・PM25・PR50 は数値の意味と共通の下降に触れるので、native と WASM の `-O0`・`-O3`（fast バックエンドは `-O0` だけ）で確かめる（AGENTS.md）。生成 IR の決定性（2 回の `--emit llvm` の一致）は、各子チケットのテストで確かめる。

| 子チケット | スイート・検査 | 走る場所 |
| --- | --- | --- |
| PB47 | `tests/lto.rs`（5 通りのビルドの生成物とメッセージの同一性。`TSUZURI_THREADS=1` と `8`、ランタイムキャッシュが空と温まった状態） | `ci.yml`（`rust` のスライス） |
| PB47 | `tests/prebuilt_runtime.mjs`（記録用のラッパーの 1 行 1 回の書き込み、wasm32 の高速バックエンドの待ち合わせ）、`tests/codegen_units.mjs` | `targets.yml`（strings-tools）・`windows.yml` |
| PB47 | `tests/cache.mjs` | `windows.yml`（W6） |
| PB47・PM25 | `tests/fast_backend.mjs`（既定と `wasm`） | `targets.yml`（fast。`wasm` はここだけ）・`windows.yml`（既定・`inventory`・`programs`） |
| PM24 | `tests/trap_locations.rs`（呼び出しの形とパイプラインの形の IR、整数の境界値と `print ""` のバイト列、閉じた標準出力と `--trap-info`） | `ci.yml`（`rust`） |
| PM24 | `tests/io.mjs`（直接実行の本体の節） | `targets.yml` の strings-tools（`tests/compact_strings_modes.mjs` の quick から。`ci.yml`・`windows.yml` にはない） |
| PM24・PM25 | `tests/size.mjs` | `targets.yml`（strings-tools）・`windows.yml` |
| PM24 | `tests/integer_format.mjs` | `targets.yml`（strings-tools）・`windows.yml` |
| PM25 | `tests/display_parse.mjs`・`tests/display_parse_exhaustive.mjs`（差分テスト。CI のコマンドは変えない） | `targets.yml`（strings-tools）・`windows.yml` の「Numeric display and parse references」 |
| PM25・PR50 | `tests/features.mjs`（`string_interpolation`・`display_parse`・`byte_writer`・`rational`。wasm64 と simd128 の行を含む） | `ci.yml`（suites） |
| PM25 | `src/llvm/tests.rs`・`tests/string_interpolation.rs`・`tests/byte_writer.rs` | `ci.yml`（`rust`） |
| PM25（Phase 2・D5） | `tests/tzroutine.mjs`（Class 0 の上限で `{x:.6f}`） | `ci.yml`・`targets.yml`・`windows.yml` |
| PR50 | `tests/rational.mjs`（境界の参照。D5 で wasm64 の部分と、`ci.yml` の wasm64 の行の `rational` を足す） | `ci.yml`・`targets.yml`・`windows.yml` |
| PR50 | `tests/rational.rs`（IR の形） | `ci.yml`（`rust`） |
| PR50 | `node scripts/conformance.mjs target/debug/tsuzuri --rule NUM-034,NUM-035,NUM-036` | 手元（適合性のスイート全体は `targets.yml`） |
| PM25・PR50 | `numeric.ll`・`math.ll` の作り直しの検査（両方の `--check`、`!N`・`#N` を伏せた差分、LLVM 21・22 の `llvm-as`）と `sh scripts/check-runtime-includes.sh` | 手元だけ（CI に clang 22.1.8 がない。GA19） |
| PM25・PR50 | 作り直した `numeric`・`math` の事前ビルド | `vscode.yml` |
| 全体 | 計測（サイズ・速度の閾値は CI の合否にしない） | 専用の計測機だけ |

- `targets.yml`・`windows.yml`・`vscode.yml` は、PR では `ci:full`（または該当する `ci:*`）のラベルがあるときだけ走る。Wave 2 の PR は `ci:full` を付けるので、表の行はすべて走る。ラベルのない後の PR でも退行を捉えるため、PM24 は同じ検査を `tests/trap_locations.rs`（`ci.yml`）にも置く。
- `node scripts/gen-docs.mjs --check`・`node scripts/check-cli-docs.mjs` は `docs.yml` で走る（`docs/`・`README.md` を変える PR）。

## ドキュメント

- 章の原稿は各子チケットのコミットで直し、`node scripts/gen-docs.mjs` は締めくくりのコミットで、統合したブランチに 1 回だけ実行する（G70。`docs/language.md`・`docs/architecture.md` は直接編集しない）。
  - PB47: `docs/architecture/02-build-cache-and-platform.md` の「事前ビルドしたランタイム（PB01）」（キャッシュにないランタイムのオブジェクトを unit のコンパイルと並行に作ること、同時に走る仕事の上限が `units::jobs()` であること、メッセージと失敗の順序が直列のときと同じであること）。
  - PM24: `docs/architecture/02-build-cache-and-platform.md:373-384`（標準入出力。直接実行の形の出力を `tsuzuri_io_write` の 1 回の呼び出しへ下降することと、その条件）。
  - PM25: `docs/architecture/03-frontend-and-types.md:293`・`:345`、`docs/architecture/04-ownership-and-lowering.md:266`。Phase 2 を入れたら `docs/language/03-types-and-memory.md:690` も直す。
  - PR50: `docs/language/06-numerics-recursion-abi.md:91` の半幅閾値（トラップの規則の `:92` は変えない）と `docs/architecture/01-overview-and-principles.md:106`。D5 のとおり、`README.md:1261`（`tests/rational.mjs` の説明）と `.github/workflows/ci.yml` の wasm64 の行も直す。
- `docs/benchmarks.md`・`benchmarks/results.md`・`benchmarks/results.html`・`benchmarks/algorithm/README.md`: Wave 2 の before / after と子チケットが渡す値を、締めくくりのコミットで書く（実装手順 5）。
- Tsuzuri-Reference: Wave 2 の Reference の PR は、要る場合だけ 1 つにまとめ、トレインの PR の説明にその PR を書く。要らなければ、説明にその旨と理由を書く。
  - PB47: `docs/compiler/options.md:214` の `TSUZURI_THREADS` の行は、今は構文解析・型検査・所有権検査の並列スレッド数の上限とだけ書く。PB47 の後は、ランタイムのオブジェクトの Clang の同時起動の上限にもなり、`1` で直列になる。直すかどうかを PR の説明に書き、直すなら Wave 2 の Reference の PR で直す。
  - PM24・PM25: 更新しない。利用者に見える振る舞いも、Reference に書いた性能特性も変わらない（PM25 は `grep -rn 'tz_soft\|Schubfach\|numeric\.ll' docs/` が空）。
  - PR50: 起票時の調査では、半幅の判定や `r64` の高速経路を書いたページはない（`grep -rn '半幅\|遅延約分\|GCD' docs/` は `r64` に関する行を返さない）。実装時にもう一度確かめ、該当がなければ PR の説明にその旨を書く。

## 受け入れ条件

- [x] 子チケット 4 件（PW01 の S2 で移した子チケットがあれば、それも）が、`done`（`_completed/` へ移した）、理由を記録した `rejected`（`_completed/` へ移し、それを依存に持つチケットの依存を同じコミットで直した）、または承認がないか深い CI の失敗（S5）で外した理由と次に判断する時機を記録した `blocked`（このチケットの依存と子チケットの表から外した）のどれかであること。
- [x] PM25・PR50 の `numeric.ll`・`math.ll` が、それぞれのコミットの中で GA19 の手順で作り直され、両方の `--check` が通り、差分が設計のとおりであること。`!N`・`#N` の最大値が各子チケットの完了報告にあること。
- [x] テスト計画のスイートが表の場所で通り、`ci:full` の CI（`ci.yml`・`targets.yml`・`windows.yml`・`vscode.yml`）が通ること。PM25 と PR50 の独立したレビューを受けていること。
- [x] Wave 2 の before / after の比較表（`node benchmarks/metrics.mjs report target/perf/PW02-after --baseline target/perf/PW01-after`。D4 で測り直した場合は `--baseline target/perf/PW02-before`）が、専用の計測機の値で記録されていること。
- [x] `target/perf/PW02-after` が、Wave 3 の子チケットの計測対象のうち既存の系列を含み、PW03 の取捨選択の材料が揃っていること。
- [x] `node scripts/gen-docs.mjs` を統合したブランチで 1 回だけ実行し、`--check` と `node scripts/check-cli-docs.mjs` が通ること。Wave 2 の Tsuzuri-Reference の PR（または更新がない旨）が、トレインの PR の説明にあること。
- [x] 台帳の Wave 2 の行と、第6フェーズの節の「Wave ごとの実測」の Wave 2 の出所が更新され、このチケットが `_completed/` にあること。

## 落とし穴

- `numeric.ll`・`math.ll` は生成物なので、手で直さない。`numeric.c` を直して、設計の手順で作り直す。リポジトリの `generate.py`・`generate_math.py` は Wave 2 では変えない（GA19 が Wave 1 で直す）。
- 生成のときだけ `TSUZURI_CLANG`・`TSUZURI_LLVM_LINK` を 22.1.8 にする。ビルドの Clang は LLVM 21 のままでよい（GA19 の落とし穴）。`numeric.ll` だけを作り直すと、`math.ll` と metadata の番号が重なり、`numeric` と `Math` の両方を使うプログラムを埋め込みの経路でビルドすると `error: Metadata id is already used` になる。
- PM25 は D1 の承認が前提。承認の前に `numeric` へ関数を足さない。
- 子チケットの before は、トレインの中のそのコミットの親コミットで取る。トレインの起点で取ると、先に入る子チケットの変更（たとえば PM25 の `numeric.ll` の作り直しによる `-O3` の時間の変化）が混ざる。Wave の before / after は PW01-after（D4 で測り直した場合は PW02-before）と PW02-after で比べる。
- `TSUZURI_CLANG` に置く計測用のラッパーは、ファイル名を `clang` か `clang-<数字>` にする。ほかの名前では、自動 ThinLTO と `-O0` の自動の高速バックエンドが黙って無効になる（PB47 の落とし穴）。
- サイズの効果はページ単位でしか現れない。PM25 の Phase 2 と PM22 の CRC 表の遅延生成を組み合わせたときの deflate の 1 ページを、PM25 だけの効果として報告しない（PM25 の落とし穴）。
- 複数のセッションが同じ機械を使う。時間の値は、専用の計測機か、`node scripts/slot.mjs` で他の作業が止まっている時間に測る。

## 対象外

- Wave 3 の施策（`numeric.ll` の族ごとの切り出しは PB48）。生成スクリプトの版の固定（GA19）。キャッシュの掃除の方式と間隔（PB51）。
- PR50 の、i128 の φ でアキュムレータを持って約分を遅らせる案（演算ごとのトラップの規則と両立しないため採らない。PR50 の D6）。

## 決定事項

- **D1（既定案。起票時、委任で決定。2026-12-15 に見送りの状態を改めた）**: 性能改善計画（改訂 2）の Tier A のうち、承認が要るもの（PM25・PR50）と、優先度 P1〜P2 のもの（PB47・PM24）を Wave 2 とする。承認が得られない子チケットは、状態を `blocked`（理由と、次に判断する時機。既定は PW03 の取捨選択）にして Wave から外し、Wave 全体は止めない。外した子チケットは、このチケットの依存と子チケットの表から同じコミットで外し、後で進めるときは、その時点の Wave の親の依存と子チケットの表へ移す。`todo` のまま残すと、`repo-kb train` が次のトレインで選ぶ（`scripts/repo-kb/train.mjs:321`）。再計測で見送る子チケットは `rejected` にして `_completed/` へ移し、それを依存に持つチケットの依存を同じコミットで直す（PM24 なら PM26）。
- **D2（既定案。2026-12-15、委任で決定）**: `numeric.ll`・`math.ll` は、PM25・PR50 がそれぞれのコミットの中で、GA19 の手順で作り直す（設計）。理由: 子チケットごとに 1 つの自己完結したコミット（G70）にし、`numeric.c` と生成物を同じコミットに置けば、どのコミットでも `--check` が通り、コミットの載せ直しや外し（S5）でも生成物が食い違わない。GA19 の D2 の「別のコミット」は、GA19 自身の `math.ll` の作り直しのことである。代わりの案（作り直しを本来の変更と別のコミットにする）は、コミットの間に `--check` が通らない状態ができるので採らない。
- **D3（既定案。2026-12-15、委任で決定）**: レーンは `repo-kb train` の模擬のとおり 1 つで、PB47 → PM25 → PR50 → PM24 の順にする（設計）。順序のうち意味のある PM25 → PR50 だけを PR50 の弱い依存 `(PM25)` で表し、ほかは `repo-kb train` の並べ方に任せる。`repo-kb train --exclude` で Wave の外のチケットを外すことはしない。理由: 外したチケットのうち未完了のものはファイルがロックされ（`scripts/repo-kb/train.mjs:309-315`）、ファイルが重なる Wave の子チケットまで選ばれなくなる（`:340-343`）。
- **D4（既定案。2026-12-15、委任で決定）**: Wave 2 の before は、PW01 が締めくくりで測る `target/perf/PW01-after` とし、`target/perf/PW02-before` は作らない。締めくくりで測る `target/perf/PW02-after` は、Wave 2 の比較と、Wave 3 の before（PW03 の計測対象のうち既存の系列）を兼ねる。子チケットの before は、トレインの中のそのコミットの親コミットで取り、子チケットごとの効果の比較だけに使う。ただし、前の Wave の締めくくりで after を測ったコンパイラ（`target/perf/PW01-compiler/tsuzuri`）に含まれない、Wave の外のコンパイラの変更（GA25 の修正など。前の Wave のトレインの起点より後に `main` へ入ったもの）が、このトレインの起点の `main` にあれば、完了の記録に書く。この Wave の計測対象に効く変更なら、その変更を含む `main` のコンパイラで同じ指標を測り直して `target/perf/PW02-before` とし、理由を書く（PW01 の着手条件と同じ扱い）。理由: Wave の比較の基準を前の Wave の after に揃え、同じ状態を二度測らない。

## 完了の記録（2026-12-15）

### 実行サマリーと D4 基準妥当性

- **子チケット 4 件すべて完了（`done`）**: [PB47](PB47-overlap-runtime-object-compiles-with-codegen-units.md)（Phase 1 + Phase 2 採用）・[PM25](PM25-static-format-spec-entry-points-and-exact-fixed-formatter.md)（Phase 1 + Phase 2 厳密 `u128` 固定小数 + D1・D5 承認済登録）・[PR50](PR50-rational-exact-overflow-fast-path.md)（Phase 1 1 段ビット長和 `llvm.ctlz` 高速経路 + Phase 2 候補 2 `tz_rat64_op_gcd` + D1 承認済・D5 `wasm64` CI）・[PM24](PM24-literal-and-integer-io-puts-direct-utf8-write.md)（直接実行・パイプライン定数/整数/`bool` 直接下降）。全 4 件に対して独立コードレビューを実施し、検出した不備（`PB47` の `wait_pre_unit` `PreUnit` エラー上書きおよび Windows COFF/PE デバッグタイムスタンプ、`PM24` の `tests/io.mjs` オラクル、`PM25` の `display_parse_exhaustive.c` ストライド固定と `tz_format_limbs_decimal` 予約記号規約）を各子チケットコミットへ反映済み。
- **D4 基準妥当性**: `PW01` マージ（`df74416d`）後に `origin/main` へ入ったコミットは PR `#326`（`741d030e`、`E28`〜`E30` の文書・チケット追加のみ）だけであり、コンパイラ・ランタイム・`std`・`crates` の変更はゼロ。したがって `target/perf/PW01-after` をそのまま Wave 2 の before とし、`target/perf/PW02-before` は作成しない。
- **PR 番号**: `#327`（Tsuzuri 本体の Wave 2 バッチトレイン PR。`Tsuzuri-Reference` は `tatsuya-midorikawa/Tsuzuri-Reference#54` で `PB47` の `TSUZURI_THREADS` 1 行更新をマージ同期済み、`PM24`/`PM25`/`PR50` は利用者可視ドキュメントへの該当箇所なし）。

### 計測環境・コンパイラ識別（記録の規約 1・2）

- **計測機**: Apple M1 Max（10 コア）、macOS arm64、Apple clang 21.0.0（`/usr/bin/clang`）、システム Zig（`target/toolchain/zig/zig`）、Node.js `v20.19.6`（`run-apps.mjs`・`wasm64` は Node.js `v24` 実行）、MoltenVK 1.4.2（`gpu-ops`）。
- **コンパイラ**: `target/perf/PW02-compiler/tsuzuri`（`tsuzuri 2026.12.14+stable.1`、開発構成 `distribution: none`・Apple `ld`）
  - SHA-256: `83993005137816f28ee9c36220a25a138dd6ddadf6ee0c8eda85e92de2530896`
- **ソースツリー識別**（`git rev-parse HEAD:src HEAD:crates HEAD:std HEAD:guide HEAD:Cargo.toml HEAD:Cargo.lock`）:
  - `src`: `eea8a9c12d74da727f8d37b812121e528685f3ab`
  - `crates`: `88ad8a0c076c596b4aba1d876089b30e26350339`
  - `std`: `7c6d7d6e13c9dc4d68d1986c5ed57a5bcb0fbc90`
  - `guide`: `99f96874e6acde8d434b0a7ad795a3dddecb646e`
  - `Cargo.toml`: `34233528ee5ec5a076e76ff4961444fa13f694ed`
  - `Cargo.lock`: `cc9a51e3395a56916ccf890a39198987f21bf659`
- **生データ保存先**: `target/perf/PW02-after`（全 2,723 行 `dirty: false`）
- **計測前後の負荷（`uptime`）**:
  - 開始前: `3:46 up 7 days, 9:19, load averages: 11.73 13.61 30.28`
  - 終了後: `4:16 up 7 days, 9:49, load averages: 9.91 11.04 14.42`

### 起票時見込みと実測の対照

| 指標 | Wave 1 実測 (`PW01-after`) | Wave 2 見込み | Wave 2 実測 (`PW02-after`) | 判定 |
| --- | ---: | ---: | ---: | --- |
| `deflate --strip`（Apple `ld`） | 134,856 B（131.7 KiB, 7p） | 約 116 KiB | **118,328 B（115.6 KiB, 6p）** | 達成（書式スタック 39,360 → 352 B） |
| `regex --strip`（Apple `ld`） | 168,376 B（164.4 KiB, 9p） | 約 149 KiB | **135,336 B（132.2 KiB, 7p）** | 超過達成（−2 ページ / −33,040 B） |
| `dijkstra --strip`（Apple `ld`） | 118,312 B（115.5 KiB, 6p） | 約 100 KiB | **101,784 B（99.4 KiB, 5p）** | 超過達成（100 KiB 未満） |
| `hello` Native `-O3` `__text` | 9,552 B（`rodata` 400 B） | 約 0.5〜1.0 KB | **404 B（`rodata` 0 B, −95.8%）** | 超過達成（`-O0` も 53,848 → 34,328 B） |
| `hello` `wasm32 -O3` / `-Oz` | 8,146 B / 6,651 B | 約 1.5〜2.5 KB | **4,547 B / 3,455 B** | `PM24` 単体 −44.2% / −48.1%。残余 CODE は `tsuzuri_alloc`/`free` エクスポートのみで Wave 3 `PM26` 対象 |
| `r64` 混合累積（$10^6$） | 30.410 ms | Phase 1: 8.5〜10 / Phase 2: 5〜9 ms | **7.794 ms（`0.256×` / 3.90 倍）** | 達成（`r128-lazy` 21.114 → **14.793 ms**） |
| ランタイムキャッシュ空 `-O3` (`regex` 自動 ThinLTO) | 3.42 s（`PB47-before`） | −1.0〜−1.4 s | **2.28 s（−1.14 s / −33.3%）** | 達成（単一モジュール `--lto full`: 4.28 → **2.45 s** / −42.8%） |

### `metrics.mjs report target/perf/PW02-after --baseline target/perf/PW01-after` 抜粋（Tsuzuri 主指標）

| 種目 | variant | target | opt | 指標 | `PW01-after` | `PW02-after` | `after/before` | 広がり | 判定 |
| --- | --- | --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| `algorithm/deflate` | default | native | O3 | `executable_bytes` | 141,176 | 124,360 | 0.881 | 0 | 改善 |
| `algorithm/deflate` | default | native | O3 | `text_bytes` / `rodata_bytes` | 86,676 / 23,613 | 71,316 / 13,357 | 0.823 / 0.566 | 0 | 改善 |
| `algorithm/deflate` | strip | native | O3 | `executable_bytes` | 134,856 | 118,328 | 0.877 | 0 | 改善 |
| `algorithm/regex` | default | native | O3 | `executable_bytes` | 175,656 | 142,344 | 0.810 | 0 | 改善 |
| `algorithm/regex` | default | native | O3 | `text_bytes` / `rodata_bytes` | 118,740 / 12,605 | 103,380 / 2,349 | 0.871 / 0.186 | 0 | 改善 |
| `algorithm/regex` | strip | native | O3 | `executable_bytes` | 168,376 | 135,336 | 0.804 | 0 | 改善 |
| `algorithm/dijkstra` | default | native | O3 | `executable_bytes` | 124,888 | 108,088 | 0.865 | 0 | 改善 |
| `algorithm/dijkstra` | default | native | O3 | `text_bytes` / `rodata_bytes` | 82,708 / 11,621 | 67,348 / 1,365 | 0.814 / 0.117 | 0 | 改善 |
| `algorithm/dijkstra` | strip | native | O3 | `executable_bytes` | 118,312 | 101,784 | 0.860 | 0 | 改善 |
| `size/hello` | default | native | O0 | `executable_bytes` / `text_bytes` | 53,848 / 17,476 | 34,328 / 2,096 | 0.637 / 0.120 | 0 | 改善 |
| `size/hello` | default | native | O3 | `executable_bytes` / `text_bytes` / `rodata_bytes` | 34,776 / 9,552 / 400 | 33,768 / 404 / 0 | 0.971 / 0.042 / 0.000 | 0 | 改善 |
| `size/hello` | strip | native | O3 / Oz | `executable_bytes` | 33,944 / 33,896 | 33,736 / 33,736 | 0.994 / 0.995 | 0 | 改善 |
| `size/hello` | object | native | O3 / Oz | `object_bytes` | 10,592 / 9,064 | 3,328 / 3,128 | 0.314 / 0.345 | 0 | 改善 |
| `size/hello` | default | wasm32 | O0 / O3 / Oz | `wasm_bytes` | 16,104 / 8,146 / 6,651 | 7,986 / 4,547 / 3,455 | 0.496 / 0.558 / 0.519 | 0 | 改善 |
| `process/examples/hello` | build / build-object / build-wasm | native/wasm32 | O3 | `wall_time (ms)` | 383.957 / 394.795 / 295.255 | 231.811 / 191.984 / 212.456 | 0.604 / 0.486 / 0.720 | 76.4 / 174.5 / 76.3 | 改善 |
| `process/examples/hello` | execute | native | O3 | `peak_rss (bytes)` | 1,835,008 | 1,720,320 | 0.938 | 16,384 | 改善 |
| `build/synthetic (20)` | build / build-runtime-cold | native | O3 | `wall_time (ms)` | 987.170 / 1,620.272 | 710.052 / 1,082.426 | 0.719 / 0.668 | 675.0 / 858.6 | 差なし（広がり内） |
| `build/synthetic (20)` | build-runtime-warm | native | O0 / O3 | `wall_time (ms)` | 314.034 / 287.173 | 258.480 / 267.413 | 0.823 / 0.931 | 120.2 / 117.7 | 差なし（悪化なし） |
| `rational/rational_mixed_accum (10^6)` | r64-lazy | native | O3 | `wall_time (ms)` | 30.410 | 7.794 | **0.256** | 1.092 | 改善 |
| `rational/rational_mixed_accum (10^6)` | r128-lazy | native | O3 | `wall_time (ms)` | - (PR50-before 21.114) | 14.793 | - | - | 片側のみ |
| `rational/rational_chain_6op (10^6)` | r64-lazy | native | O3 | `wall_time (ms)` | 0.501 | 0.560 | 1.118 | 0.016 | 単発揺らぎ（同一機械語 75/75 命令一致・交互 A/B 3 試行すべて `差なし`、下記注記） |

- 注 1（`rational_chain_6op` 交互 A/B 確認・PR50 §S4）: 単発のクロスセッション比較（`PW01-after` 0.501 ms 対 `PW02-after` 0.560 ms）に対し、`PW01-compiler`（`29defe72`）と `PW02-compiler`（`83993005`）で同一セッション 3 ラウンド交互 A/B（各 9 サンプル、`TSUZURI_CLANG=/usr/bin/clang`）および `_tz_chain_r64` の逆アセンブリ比較を実施した。結果は Round 1 `0.492 vs 0.516 ms`（`1.049`・広がり `0.037`・`差なし`）、Round 2 `0.517 vs 0.517 ms`（`1.000`・広がり `0.123`・`差なし`）、Round 3 `0.496 vs 0.498 ms`（`1.004`・広がり `0.045`・`差なし`）で 3 試行幅が完全重複し、`_tz_chain_r64` の生成 ARM64 機械語（75 命令）も 1 バイトの違いもなく完全同一（遅い経路呼出し 0 件）であることを確認した。したがって `PR50` §S4 の非退行条件を満たす。
- 注 2: `size/deflate`・`size/regex`・`size/dijkstra` の単独 `--emit object`（`object_bytes`）は `PM25` の新入口による約 +3.9 KB の増加があるが、最終実行ファイルでは未参照経路がリンク除去され `−16,528〜−33,040 B` の大幅削減となっている。

### Wave 3（`PW03`）向け引き継ぎ情報

1. **`numeric.ll` / `math.ll` の最終メタデータ・属性グループ最大値（`PB48` 向け）**:
   - `PM25` 完了後: `numeric.ll` `!N` 最大 **548**（変更前 526）・`#N` 最大 **29**（変更前 28）、`math.ll` `!N` 最大 **632**・`#N` 最大 **40**。
   - `PR50` 完了後（Wave 2 最終）: `numeric.ll` `!N` 最大 **549**（`+1`）・`#N` 最大 **29**（`±0`）、`math.ll` `!N` 最大 **633**（`+1`）・`#N` 最大 **40**（`±0`）。両ファイルとも Clang 22.1.8 + `llvm-link` 22.1.8 による `generate.py --check`・`generate_math.py --check` 通過、および結合 IR の LLVM 21・22 `llvm-as` 受理を確認済み。
   - `PM25` が追加した `tz_soft_format_fixed`・`tz_soft_format_exponent`・`tz_soft_format_fixed_small`・`tz_format_limbs_decimal` はいずれも `PB48` の soft-format 族へ分類可能。
2. **`PB47` `RuntimeJobs` インターフェース（`PB48` 向け）**:
   - `src/driver.rs` に全 10 ランタイム単位の宣言・並列起動を集約する `RuntimeJobs` と `src/driver/units.rs` の `SlotPool`/`SlotGuard`/`parallel_with_slots` を整備済み。`PB48` は族ごとの `numeric` オブジェクトを `RuntimeJobs` へ直接載せられる。
3. **`PM24` 後の書き出し専用 WASM モジュール（`PM26` 向け）**:
   - `examples/hello` `wasm32 -O3`（4,547 B、CODE 4,357 B）・`-Oz`（3,455 B、CODE 3,256 B）では出力経路が文字列変換・ヒープを一切参照せず、残余の CODE は `tsuzuri_alloc`/`tsuzuri_free` の定義とエクスポートのみとなった（`PM26` で外す対象が明確に分離）。
4. **Wave 3 before 系列（`target/perf/PW02-after` 保存済、`dirty: false`）**:
   - `build.jsonl` (`synthetic (200)`): `build` native O0 **604.753 ms** / O3 **1,659.833 ms**；`build-std-warm` native O0 **674.031** / O3 **1,889.411** / wasm32 O0 **567.486** / O3 **1,719.688 ms**；`build-runtime-cold` native O0 **1,034.824** / O3 **2,416.882** / wasm32 O0 **892.830** / O3 **1,997.393 ms**；`build-runtime-warm` native O0 **620.426** / O3 **697.524** / wasm32 O0 **537.084** / O3 **632.843 ms**。
   - `apps.jsonl`: 200 行（`dirty: false`、Node.js v24 実行）。
   - `dyn.txt`: `dyn` **15.354 ms**（6,858 B）、`union` **3.815 ms**（5,577 B）、`generic` **2.280 ms**（22,405 B）。
   - `gpu-ops.jsonl`（MoltenVK 1.4.2、9 サンプル）: `512²` cpu 9.100 / linalg-par 1.291 / vulkan-warm **1.455** / roundtrip **1.530 ms**；`1024²` linalg-par 8.608 / vulkan-warm **6.580** / roundtrip **7.885** / **`auto` 5.706 ms (`[backend: Vulkan]`)**；`map2-1m` cpu 0.334 / vulkan 1.940 ms；`reduce-1m` cpu 1.781 / vulkan **1.498 ms**。
5. **次の VSIX リリースノート向け引き継ぎ**:
   - `PB47`: `TSUZURI_THREADS` がフロントエンド並列スレッド数に加えてコード生成ユニット・未キャッシュランタイム単位の Clang 同時起動上限にも適用される（`1` で直列実行）。
   - `PM25`・`PR50`: `numeric.ll`・`math.ll` 再生成に伴い、ランタイムキャッシュキーおよび VSIX 同梱事前ビルドオブジェクトのハッシュが更新される。
