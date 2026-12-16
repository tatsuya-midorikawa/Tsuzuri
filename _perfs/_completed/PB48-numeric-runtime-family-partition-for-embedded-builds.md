# PB48: `numeric.ll` を族単位の決定的な分割にし、埋め込みランタイムの経路と事前ビルドのない構成のコンパイル時間を減らす

| 項目 | 内容 |
| --- | --- |
| ID | PB48 |
| 分類 | ビルド速度（`numeric.ll` の族単位の切り出し。埋め込みランタイムの経路のビルドごとの費用と、事前ビルドのない構成のランタイムキャッシュの初回の費用） |
| 優先度 | P2（ビルドごとの費用が減るのは埋め込みランタイムの経路（`run`・`-g`・`--trap-info`・`--no-cache`、`Domain` のプログラム、wasm64）だけで、キャッシュキーごとの費用は事前ビルドの組がない構成に限られる。実行ファイルの大きさは減らない） |
| 規模 | M（Phase 1 の族の表と計測は S） |
| 依存 | [PW02](PW02-wave2-runtime-and-formatter-measures.md), [PX05](PX05-benchmark-cache-conditions-and-build-rebaseline.md), [PB01](PB01-prebuilt-runtime.md), [PB43](PB43-embedded-ir-runtime-reachability-pruning-and-auto-thinlto-release.md), ([PB49](PB49-dominant-codegen-unit-deterministic-split.md)) |
| 後続 | [PW03](../PW03-wave3-conditional-measures-after-remeasurement.md), [PB50](../PB50-finer-thinlto-partitions-for-edit-rebuilds.md) |
| 関連 | [GA19](../../_features/_completed/GA19-runtime-ir-generator-clang-version-not-pinned.md), [PM25](PM25-static-format-spec-entry-points-and-exact-fixed-formatter.md), [PR50](PR50-rational-exact-overflow-fast-path.md), [PB47](PB47-overlap-runtime-object-compiles-with-codegen-units.md), [PB51](PB51-whole-build-cache-evict-scans-metadata-on-every-store.md) |
| 親 | [PW03](../PW03-wave3-conditional-measures-after-remeasurement.md) |
| 状態 | done |
| 起票 | 2026-12-14（性能改善計画（改訂 2）の独立検証に基づく起票。HEAD `81f331fe`）。2026-12-15 に、独立したレビュアーのレビューと、それに基づく修正を受けた |
| 承認 | 要（D1: 埋め込みの経路の IR と、残る関数の機械語（インライン化の文脈が変わる。`decimal_scaled` 228 → 454 命令）と、ランタイムキャッシュの単位名とキーの契約が変わる。事前ビルドのマニフェストは D4 の既定案では変えない（族のオブジェクトを事前ビルドする場合は改めて承認を得る）。Phase 1 は承認不要） |
| 改善する劣位 | IR が `tz_soft_`・`tz_bid`・`tz_fix`・`tz_rat` のどれか 1 つでも参照すると、`numeric.ll` 全体（1,413,885 B、126 関数）をコンパイルする。埋め込みランタイムの経路では毎ビルド、モジュールに全体が付き、4 行の `$"{x:.6f}"` のプログラムで `run` が 1,150 ms（`build -O3` は 327 ms）かかる。事前ビルドの組がない構成（system clang、`--cpu native`、`-Os`・`-Oz`）では、ランタイムキャッシュのキーごとに 1.12〜1.14 s かかる |
| 手本にする既存実装 | IR の字句の規則と到達の解析: `src/driver/prune.rs`（PB43。注釈と文字列の中の `@` を読まない）。リンクの入力の有無の判定: `src/driver.rs:4752` の `links.is_empty()`（PB43 では weak の `tz_small_stats` を消すかだけに使う）。埋め込みの `.ll` から派生したテキストを 1 回だけ作る: `src/runtime_cache.rs` の `numeric_declarations`・`math_source`（OnceLock）。事前ビルドの側で同じ変換をする前例: `scripts/toolchain/runtime.mjs` の `mathObjectSource` |
| 主な影響ファイル | `src/runtime_cache.rs`, `src/llvm.rs`, `src/driver.rs`, `src/driver/prune.rs`, `tests/prebuilt_runtime.mjs`, `tests/prebuilt_runtime.rs`, `scripts/toolchain/smoke.mjs`, `docs/architecture/02-build-cache-and-platform.md` |
| 計測対象 | 族の集合ごとの小さなプログラム（`f64` の書式 `$"{x:.6f}"`、`d64` の演算と書式、`Fixed` の書式、`r64` の書式、全族）と algorithm の regex・deflate について: (1) 埋め込みランタイムの経路（`run` の初回と編集後、`build -g`、`build --trap-info`、`build --no-cache`）の壁時計時間と `TSUZURI_TIME_PASSES=1` の内訳、(2) ランタイムオブジェクトの経路の初回（system clang、`runtime/` のない std warm のキャッシュ、native・wasm32、`-O0`・`-O3`）と、族の集合のテキストを直接コンパイルした時間、(3) 書式・演算の速度（`benchmarks/run-numeric.mjs --runtime` と、bid・fix・rat の族を通す作業用の実行ファイル）、(4) `node benchmarks/metrics.mjs size --project` の `__text`・ファイルの大きさ。`benchmarks/run-build.mjs` の `build-runtime-cold` は `numeric` を使わない対照としてだけ使う |

## 実装者向け早見

- 範囲: `numeric.ll` の `weak hidden` の入口を 6 つの族（soft-format・soft-arith・bid32・bid64・fix・rat）に決定的に分ける。プログラムが参照する入口の族の集合（族の間の呼び出しで閉じたもの）に必要な定義だけを、(1) 埋め込みランタイムの経路でモジュールに付け、(2) 事前ビルドの組がない構成（system clang、`--cpu native`、`-Os`・`-Oz` など。D6）で 1 つのオブジェクトにコンパイルする。どちらもリンクの入力がない native の実行ファイルと単独の WASM に限る（D5）。
- 効かない場面: VSIX の同梱ツールチェーンで事前ビルドの組がある構成（`-O0`〜`-O3`、`--cpu generic`、native と wasm32）のランタイムオブジェクトの経路（事前ビルドの全体オブジェクトを使い、照合が外れても全体をコンパイルする。D6）、温まったランタイムキャッシュ、実行ファイルの大きさ（未使用の族は既に dead strip されている）。
- Wave: 本チケットは Wave 3 の子チケットで、親は PW03。実装は Wave ごとに進め、各 Wave は 1 つのバッチトレインの PR（AGENTS.md の CI 節、G70）にまとめる。子チケットごとに 1 つの自己完結したコミットを作り、最後に PW03 の締めくくりのコミットを置く。本チケットは Wave 2 の親 PW02 に依存するので、`node scripts/repo-kb.mjs train` は Wave 2 が閉じてから本チケットを選ぶ。Wave 3 は Wave 2 の後の再計測で取捨選択する（PW03 の D1）。Wave 3 では、`src/driver.rs`・`src/llvm.rs` などを共有する子チケットと同じレーンに入る（レーンの構成は PW03 の設計）。レーンの中では PB49 の後に進め、この順は依存の欄の弱い依存（半角の括弧）で `repo-kb train` に伝える（弱い依存は着手を止めない。理由は着手条件）。
- 承認: Phase 1（族の表と計測）は不要。Phase 2・3 は D1 の承認（または委任による決定）の後に着手する。承認が得られなければ、Phase 1 のコードを main に入れず（D7）、計測の記録を残して `blocked`（理由と次に判断する時機）にする。
- 最初に読む: ① `src/llvm.rs:4523-4541`（埋め込みの経路） ② `src/driver.rs:4391-4401`（`runtime_objects` の条件）・`:5483-5508`（ランタイムオブジェクトの経路）・`:4744-4756`（PB43 の剪定の条件） ③ `src/runtime_cache.rs:235-262`（`numeric_declarations`・`math_source`）・`:302-422`（事前ビルドの照合） ④ `src/driver/prune.rs`（字句の規則） ⑤ `scripts/toolchain/runtime.mjs:38`・`:65-73`（事前ビルドの組と数）。

## 目的

`numeric` を使うプログラムの、埋め込みランタイムの経路のビルドを 1 回あたり約 0.5〜0.8 s（推定）短くする。事前ビルドの組がない構成で、`numeric` の初回のコンパイルを 1.12〜1.14 s から、`f64` の書式だけを使うプログラムで約 0.3〜0.4 s（推定）にする。書式・解析・演算の結果は変えず、残る関数の機械語の変化（承認の範囲）による速度と大きさの非退行を確かめる。

## 着手条件と停止条件

### 着手条件

- PW02 が `done` で、Wave 2 の after（`target/perf/PW02-after`）が記録されていること。PW03 の取捨選択で、本チケットを進めると決まっていること。
- PM25 と PR50（どちらも Wave 2 で `numeric.c` を変えて `numeric.ll` を再生成する。どちらも要承認）が `done`・`rejected`、または承認待ちの `blocked`（Wave 2 から外れた）であること。PM25 は書式指定から選ぶ入口を足し、PR50 は `tz_rat` の入口を足しうるので、起票時の数（入口 81、定義 126、1,413,885 B）と族の構成は変わる。着手時に、族の表と大きさをそのときの `numeric.ll` で取り直す。`blocked` のものが後で入って入口が増えた場合は、族の規則の単体テスト（テスト計画）が規則に当たらない入口を捉える。
- PB49 が Phase 1 を終えていること（`done`・`rejected`、または承認待ちの `blocked`）か、PW03 の取捨選択で Wave 3 から外れていること。順序の理由: PB49 の Phase 1 は、Wave 2 の after と同じ状態の system clang の `-O3` ビルドを測る。本チケットの Phase 3 は system clang の構成の `numeric` のオブジェクト（ThinLTO のリンクの入力）を変えるので、PB49 の再計測の後に入れる。どちらも `src/driver.rs` を変える。依存の欄の弱い依存で表す。
- Phase 2・3: D1 の承認（または委任による決定）が記録されていること。
- before を `target/perf/PB48-before` に保存していること。計測は専用の計測機で、負荷のない状態で行う（標本は 9 以上。GUIDE §14）。

### 停止条件

- **S1**: どの族にも属さない `weak hidden` の定義があるか、2 つ以上の族に属する定義がある場合。Windows の `lld-link` は、同じシンボルの弱い定義を持つ 2 つのオブジェクトを COMDAT なしでは結合できない（`docs/architecture/05-llvm-wasm-and-abi.md:200`）ので、入口の所属は必ず 1 つにする。
- **S2**: 書式・解析・演算の結果が、1 文字・1 ビットでも変わる場合（-0.0、NaN、Inf、丸めの境界、トラップの有無と位置を含む）。
- **S3**: VSIX の同梱ツールチェーンで事前ビルドの組がある構成（`-O0`〜`-O3`、`--cpu generic`、native と wasm32）のランタイムオブジェクトの経路が、事前ビルドの全体オブジェクト（照合が外れた場合は全体のコンパイル）を使わなくなる場合。VSIX の利用者に、今は発生しないコンパイル時間が発生してしまう。
- **S4**: 実行ファイルの大きさが、どのワークロードでも 16 KiB のページ境界をまたいで増える場合、または書式・演算の速度が before より有意に遅くなる場合（9 標本以上を交互に測り、標本の範囲が重ならない遅れ）。
- **S5**: 専用の計測機で、埋め込みの経路の 1 ビルドあたりの短縮が確かめられない場合。既定の経路にせず、結果を記録して判断を仰ぐ（`_perfs/README.md` の運用ルール）。判断を待つ間は `blocked`、見送ると決まれば `rejected` にする（`_completed/` へ移し、本チケットを強い依存に持つチケットの依存を同じコミットで直す）。

## 現状と計測

### コード（HEAD `81f331fe`）

- **ランタイムオブジェクトの経路**: `src/driver.rs:5483-5508`。IR が `tz_soft_`・`tz_bid`・`tz_fix`・`tz_rat` のどれかの接頭辞を参照すると、`numeric.ll` 全体を `compile_runtime_object("numeric", ...)` に渡す。オブジェクトは事前ビルド → `<cache>/runtime/` → コンパイルの順に探す（PB01）。事前ビルドに当たらなければ、同じ `numeric.ll` 全体を同じ Clang と引数でコンパイルする（`:9088-9098`）。照合が外れても、リンクするのは同じソース・Clang・引数から作った全体のオブジェクトである。
- **埋め込みの経路**: `src/llvm.rs:4523-4541`。同じ条件で、`instrumentation.runtime_objects` が偽なら `numeric.ll` 全体をモジュールに付ける（真なら `runtime_cache::numeric_declarations()` の宣言だけを付ける）。
- **`runtime_objects` が偽になる条件**: `src/driver.rs:4391-4401`。`--no-cache`、`-g`、`--trap-info`（`run` は常に付く: `src/main.rs:2022-2025`）、`--trap-mode return`、`Domain.run` を使うプログラム、wasm threads、スタック検査、実行ファイルと wasm32 のモジュール以外の出力。wasm64 は常にこの経路である（ランタイムオブジェクトは wasm32 だけ）。`--trap-mode return` は native の object・llvm・header・shared・bitcode・bindings の出力だけに使える（`src/driver.rs:1339-1350`）ので、D5 で全体のままになり、本チケットの対象にならない。
- **PB43 の剪定は `numeric` の入口を残す**: `src/driver/prune.rs:149`・`:216-219` が取り除くのは `internal`・`private` の定義だけである。`numeric.ll` の入口は `weak hidden` なので根として残り、入口から届く `internal` も残るので、埋め込みの経路でも実質的に全体が残る。剪定は `-O0` と `-g` では走らない（`src/driver.rs:4744-4751`）。リンクの入力の有無は剪定の条件ではなく、weak の `tz_small_stats` を消すかだけを決める（`:4752`）。
- **事前ビルド（PB01）**: `scripts/toolchain/runtime.mjs:65-73` が `numeric`・`math` を O0〜O3 × native・wasm32 の simd／scalar でコンパイルし、manifest に単位名・ソースのダイジェスト・引数を書く。`src/runtime_cache.rs:302-422` は同梱ツールチェーンのときだけ、この 3 つが一致するオブジェクトを返す（`:402-405` でダイジェストを比べる）。照合は、`SOURCE_DATE_EPOCH`・`INCLUDE`・`LIB`・`CPATH`・`SDKROOT` などの環境変数が manifest と違う場合（`:9-24`・`:356-372`）、`TSUZURI_ZIG`・`TSUZURI_LLVM_CLANG` を設定した場合（`:308-317`）、オブジェクトの大きさか SHA-256 が合わない場合（`:417-419`）にも外れる。切り出したソースはダイジェストが変わるので一致しない。事前ビルドの数は `runtimeObjectCount`（`runtime.mjs:38`。darwin 53、ほか 44）で、`scripts/toolchain/bundle.mjs:167` と `smoke.mjs:62` が検査する。
- **未使用のコードは既に除かれる**: 実行ファイルのリンク（`-dead_strip`・`--gc-sections`。PM08 D10）が、使わない `numeric` の関数を取り除く。

### `numeric.ll` の構成（起票時の静的解析）

- 1,413,885 B（1.35 MiB）、35,294 行。1 行目は「Generated from numeric.c by generate.py. Do not edit.」で、手で編集しない。
- 定義 126（`weak hidden` 81、`internal` 45）と、`internal`・`private` の定数 6（`@tzrt_schubfach_g` `[1234 x i64]`＝9,872 B、`@tzrt_pow5` `[1302 x i64]`＝10,416 B、`@tz_bid_pow10_u64`、`@tz_bid_pow5_small`、`@.str`、`@.str.1`）。
- 入口の族と、各族の閉包（入口から届く定義と定数。他の族の入口に届いたらそこで止める）。テキストの大きさは定義と定数の行の合計である（2026-12-15 に別の解析で数え直した。件数は一致し、大きさの差は 40 B 以内だった。soft-format は定義 291,495 B と定数 63,428 B）:

| 族 | 入口 | 入口の例 | 閉包の定義（うち `internal`） | 閉包の定数 | 閉包の定義と定数のテキスト |
| --- | ---: | --- | ---: | --- | ---: |
| soft-format | 3 | `tz_soft_format`・`tz_soft_format_spec`・`tz_soft_parse` | 21（18） | `tzrt_pow5`・`tzrt_schubfach_g`・`.str`・`.str.1` | 354,898 B |
| soft-arith | 7 | `tz_soft_op`・`tz_soft_cast`・`tz_soft_cmp` | 14（7） | なし | 294,243 B |
| bid32 | 21 | `tz_bid32_add`・`tz_bid32_format_spec` | 32（11） | `tz_bid_pow10_u64`・`tz_bid_pow5_small`・`tzrt_pow5` | 198,571 B |
| bid64 | 21 | `tz_bid64_add`・`tz_bid64_format_spec` | 35（14） | 同上 | 218,519 B |
| fix | 11 | `tz_fix64_mul_mode`・`tz_fix_format` | 23（12） | `tz_bid_pow10_u64` | 245,256 B |
| rat | 18 | `tz_rat64_op`・`tz_rat_format` | 33（15） | なし | 484,890 B |

- **族の間の呼び出し**: bid32・bid64 の入口が、`tz_soft_format_spec`・`tz_soft_parse`（soft-format）と `tz_soft_cast`（soft-arith）を呼ぶ（それぞれ 6 か所）。ほかの族は他の族の入口を呼ばない。
- **共有する項目**: 20 個（`internal` の関数 17 と表 3。テキストで 211,828 B、関数だけで 177,998 B）が 2 つ以上の族から届く。`decode`・`divide`・`magnitude`・`pack`・`power` は soft-arith・soft-format・fix・rat の 4 族から、`decimal_scaled` は soft-format・fix・rat から、表の `tzrt_pow5` は bid32・bid64・soft-format から届く。族ごとの閉包のテキストの合計は 1,796,377 B で、全体より 27% 多い。
- **依存で閉じた族の集合**: bid32・bid64 を含む集合は soft-format と soft-arith を含むので、空でない集合は 27 通りである（bid を含まない集合 15、含む集合 3 × 4）。

### 計測（起票時の調査）

条件: 2026-12-14、HEAD `81f331fe`、`target/release/tsuzuri`（`2026.12.14+stable.1`）、Apple M1 Max、`/usr/bin/clang`（Apple clang 21）。時間は複数の計測が重なった高負荷下（負荷平均 9〜44）で測った。絶対値は暫定で、専用の計測機で取り直す。大きさはバイト単位の実測。

| 対象 | 結果 |
| --- | --- |
| `numeric.ll` 全体の `-O3`（`clang -x ir -Wno-override-module -O3 -fPIC -mmacosx-version-min=12.0 -ffunction-sections -fdata-sections -c`、3 回） | 1.12〜1.14 s（ユーザー CPU 1.08〜1.09 s）、オブジェクト 145,184 B |
| `tz_soft_format_spec` の閉包の切り出し（12 定義＋3 定数、定義と定数で 237 KB、ファイル 274 KB）の `-O3` | 0.26〜0.29 s（ユーザー CPU 0.23 s）、オブジェクト 30,408 B（`__text`＋`__const` 27,588 B） |
| 同じ 2 つの `-O0` | 0.13 s と 0.05 s |
| 残る関数の機械語（`otool -tV` の命令数、切り出し対全体） | `decimal_scaled` 454 対 228、`magnitude` 241 対 137、`power` 136 対 147、ほかは同数。インライン化の文脈が変わり、出力のバイト列が変わる |
| deflate・regex の `-O3` 実行ファイルにリンクされる `numeric` の記号（`nm -n`） | `decode`・`power`・`magnitude`・`divide`・`tz_soft_format`・`format_binary_fast`・`format_float`・`tz_soft_format_spec`・`format_fixed`・`format_exponent`・`layout_decimal`・`decimal_scaled` と `_tzrt_schubfach_g` だけ。`tz_bid`・`tz_rat`・`tz_fix` の関数は dead strip 済み。剪定後の `module.ll` が宣言する入口は `@tz_soft_format_spec` だけ |
| 4 行の `$"{x:.6f}"` のプログラム（`TSUZURI_TIME_PASSES=1`） | `run` 1,150 ms（`tool.clang` 662 ms。IR が 192 KiB を超えて自動 ThinLTO になった）、編集後の `run` 793 ms、`--no-cache` の `run` 933 ms、`build -O3` 327 ms |
| 4 行の `$"{x:.6f}"` のプログラムの実行ファイル（`build -O3 --cpu generic`、2026-12-15） | キャッシュありで 68,200 B、`--no-cache`（埋め込みの経路）で 68,520 B。経路によって HEAD でもバイト列が違う |

既存のハーネスはどれも、切り出しの前後の違いを測れない（2026-12-15 に `--emit llvm` で確かめた）。`benchmarks/run-build.mjs` の合成プロジェクトと `REAL_PROJECTS`、`benchmarks/size.mjs` の `SIZE_PROJECTS` は `numeric` の入口を参照しない。`run-decimal.mjs`・`run-fixed.mjs`・`run-rational.mjs` は `--emit object -O3 --no-cache`（D5 で全体のまま）でビルドする。`run-numeric.mjs` は既定では `src/runtime/numeric.ll` を clang で直接コンパイルする（`--runtime` で差し替えられる）。

### 効果の見込み

| 構成 | 今 | 本チケットの後 | 根拠 |
| --- | --- | --- | --- |
| 埋め込みの経路（`run`・`-g`・`--trap-info`・`--no-cache`、`Domain` のプログラム、wasm64） | モジュールに `numeric.ll` 全体（1.35 MiB）が付く | 1 ビルドあたり −0.5〜−0.8 s。起票時の族では、どの集合のテキストも 192 KiB を超える（最小の fix でも 245,256 B）ので、`numeric` を使うプログラムは切り出しの後も自動 ThinLTO とトラップの番号の付け方の判定が変わらない。ThinLTO の unit（`g.*` のバケット）に入る `numeric` の関数が減る | 推定（上の 4 行のプログラムの実測から） |
| 事前ビルドの組がない構成（system clang、`--cpu native`、`-Os`・`-Oz`）、ランタイムキャッシュが空、`-O3` | 1 キャッシュキーにつき 1.12〜1.14 s | soft-format の集合で約 0.3〜0.4 s（−0.7〜−0.85 s） | `tz_soft_format_spec` の閉包の切り出しは 0.26〜0.29 s（実測）。soft-format の族はそれより大きい（推定） |
| 同、`-O0` | 0.13 s | 0.05〜0.07 s | 切り出しの実測と推定 |
| VSIX の同梱ツールチェーン、事前ビルドの組がある構成、ランタイムオブジェクトの経路 | 事前ビルドの全体オブジェクト | 変わらない（0。照合が外れても全体をコンパイルする） | 設計（S3・D6） |
| 温まったランタイムキャッシュ | 読み出しだけ | 0 | ― |
| 実行ファイルの大きさ | ― | 取り除けるコードは 0 B（未使用の族は既に dead strip 済み）。残る関数の機械語が変わるので、`__text` の増減は未計測 | 実測（`nm`）と未計測 |

PB47 の後は、ランタイムオブジェクトの経路の `numeric` のコンパイルが unit のコンパイルと並行に走る。壁時計時間が縮むのは、`numeric` が critical path を決めている場合（unit のコンパイルより長い場合）に限られる。

### 計画の初版からの訂正

- 「`numeric.ll` は 1.55 MiB」は誤りで、1.35 MiB（1,413,885 B）である。
- 「毎ビルド `numeric.ll` をコンパイルする」は誤り。ランタイムキャッシュ（PB01）があり、毎ビルドかかるのは埋め込みの経路だけである。公開値の約 2 s の水増しはベンチマークのハーネスの欠陥によるもので、PX05 の範囲である。
- 「事前ビルドの `.o` に分けるとインライン化が阻害される」は当たらない。`weak` の入口は interposable で、もともと利用者のコードへインライン化されない（PB01）。
- 「実行ファイルが約 16 KB 縮む」は誤りで、取り除けるコードは 0 B である。
- 「残る関数の機械語は変わらない」は誤り（上の命令数）。承認が要る。

## 変えてはいけない意味

- 書式・解析・演算の結果（文字列とビット列）。丸め、NaN、符号付きゼロ、Inf、トラップの有無と位置。
- `numeric` の入口の名前・型・`weak hidden` の linkage（`--link` するホストのオブジェクトから見える。リンクの入力があるビルドは全体のまま: D5）。
- `--emit object`・`shared`・`bitcode`・`llvm`・`header`・bindings の出力（`numeric.ll` 全体を付けたまま）。
- `--no-cache` はキャッシュも事前ビルドも使わない。
- 同じ入力から同じ IR とオブジェクトができる。キャッシュの状態、スレッド数、事前ビルドの照合の結果（環境変数や壊れたオブジェクトによる外れを含む）によらない（D6）。
- 同梱ツールチェーンで事前ビルドの組がある構成のランタイムオブジェクトの経路では、全体の `numeric` を使う（事前ビルドに当たらなければ全体をコンパイルする）。

## 仕様

### 前提とする他チケットのインターフェース

- PB01: `compile_runtime_object`、`runtime_cache::prebuilt`、`numeric_declarations`。
- PB43: `src/driver/prune.rs` の字句の規則（`scan_define`・`parse_at_symbol`）と、リンクの入力の一覧（`src/driver.rs:4752` の `links`）。
- PB47: ランタイムのオブジェクトの仕事の一覧（仮称 `RuntimeJobs`。族の集合のオブジェクトはここに載せ、unit のコンパイルと並行に作る）。PB47 が見送られた場合は、今の直列の呼び出しを使う（設計の Phase 3）。
- PM25・PR50: 両方の後の `numeric.ll`（入口と大きさ）。PM25 が足す `tz_soft_format_fixed`・`tz_soft_format_exponent`・`tz_soft_format_fixed_small` は名前の規則で soft-format に入る。
- PX05: 是正したハーネス（`benchmarks/tsuzuri-cache.mjs`）。PW02: Wave 2 の after の基準値（`target/perf/PW02-after`）。
- PB49: 順序だけ（弱い依存。着手条件）。

### 後続に提供するインターフェース

- `runtime_cache::numeric_families()`: 入口ごとの族の表と、族の依存の表（コミット済みの `numeric.ll` から決定的に作る）。
- `runtime_cache::numeric_source_for(set)`: 族の集合に必要な定義だけの `.ll` のテキスト（集合ごとに 1 回だけ作る）。
- ランタイムキャッシュの単位名の規則 `numeric-<族の集合>`。
- 構成の判定（D6）: 同梱ツールチェーンで事前ビルドの組がある構成かどうか。PB50 は、system clang の構成の ThinLTO のリンクの入力がこの規則の族の集合のオブジェクトになることを前提にする。

## 設計

### 族の表と切り出しのテキスト（全 Phase で共通）

1. **族の規則**: 入口の名前から決める。`tz_soft_` で始まり `format` か `parse` を含むもの → soft-format、そのほかの `tz_soft_` → soft-arith、`tz_bid32_` → bid32、`tz_bid64_` → bid64、`tz_fix` → fix、`tz_rat` → rat（D3）。規則に当たらない `weak hidden` の定義が現れたら、テストで失敗させる（PM25・PR50 などで入口が増えたときに気付くため）。PM25 が足す `tz_soft_format_fixed`・`tz_soft_format_exponent`・`tz_soft_format_fixed_small` は soft-format に入る。PM25 の後は、固定小数だけを使うプログラムの到達範囲が soft-format の族より小さくなるので、soft-format を「固定小数・指数の入口」と「shortest・解析の入口」の 2 族に分けるかを Phase 1 の計測で決める（分ける場合は、依存で閉じた集合の数を数え直す）。
2. **族の依存**: 入口の本体が他の族の入口を呼ぶ関係から作る（起票時は bid32・bid64 → soft-format・soft-arith だけ）。プログラムが参照する族の集合は、この依存で閉じる。
3. **テキスト**: 族の集合 S について、`numeric.ll` のトップレベルの項目を元の順序のまま走査し、S の入口と、そこから届く `internal` の関数と定数だけを残す。型の定義、属性のグループ、metadata、`declare` はすべて残す。metadata の番号は変えない（`src/llvm.rs:5959-5973` の `FIRST_METADATA` は `numeric.ll` と `math.ll` の最大の番号から決まる。`math.ll` の番号は `numeric.ll` の後ろにずらしてあり、2 つのファイルは同じモジュールに続けて入る）。
4. **字句の規則**: PB43 の `prune.rs` に揃える（注釈と文字列定数の中の `@` を読まない、`@"..."` の名前を読む）。結果は集合ごとに 1 回だけ作る（`numeric_declarations`・`math_source` と同じく OnceLock か、集合のビットで引く表）。
5. **決定性**: S は族の数（起票時は 6）のビットの集合で、テキストは S だけで決まる。キャッシュの状態、スレッド数、ホストに依存しない。

### Phase 1（承認不要）: 族の表と計測

- 族の表とテキストの関数を `src/runtime_cache.rs` に `#[cfg(test)]` で足し、単体テストだけから使う（D7）。ビルドの経路にはまだつながないので、生成物は変わらない。テストからしか使わない関数を `#[cfg(test)]` の外に置くと、`cargo clippy --workspace --lib --bins -- -D warnings` が `dead_code` で失敗する。
- 計測（作業用のスクリプトと出力は `target/scratch/PB48/` に置き、終わったら消す。記録は `benchmarks/metrics.mjs` の `captureRun`・`measureProcess`・`processRecords`・`writeRecords` で PX01 の形式にする）:
  - 族の集合ごとのテキストを、事前ビルドと同じ引数で native・wasm32（simd／scalar）× O0〜O3 にコンパイルし、時間とオブジェクトの大きさと関数ごとの命令数を全体と比べる。
  - D2 の比較: 複数の族を使うプログラム（`f64` の書式と `d64` の演算、`f64` と `Fixed` の書式、`r64` の書式）の実行ファイルの `__text`・`__const`・ファイルの大きさを、A（族ごとのオブジェクトを複数リンク）と B（集合の和を 1 つのオブジェクト）で測る。
  - 埋め込みの経路の before: 族の集合ごとのプログラム（計測対象の欄）、regex、deflate の `run`（初回・編集後）・`build -g`・`build --trap-info`・`build --no-cache` の壁時計時間と内訳（9 標本以上）。
  - ランタイムオブジェクトの経路の初回: 同じプログラムを system clang で、標本ごとに `runtime/` を除いた std warm のキャッシュ（PX05 の `copyStdCache` の複写から `runtime/` を消したもの）でビルドする（native・wasm32、`-O0`・`-O3`）。C のランタイムのコンパイルも含むので、`numeric` の分は上の直接のコンパイルの値で見る。
  - ランタイムキャッシュの初回の累計: 集合ごとに初回のコンパイルが要るので、集合の違うプログラムを順にビルドすると、累計は全体の 1 回（1.12〜1.14 s）を超えうる。代表的な順序（soft-format → soft-format＋soft-arith＋bid64 → それに rat を足した集合）の累計を測って記録する。
  - 速度: 書式・解析は `node benchmarks/run-numeric.mjs --runtime <soft-format の集合のテキスト>` と全体（`--runtime` なし）を比べる（PR04 の書式・解析）。bid・fix・rat の族は、既存の `run-decimal.mjs`・`run-fixed.mjs`・`run-rational.mjs` が `--emit object`（D5 で全体のまま）を使うので切り出しを通らない。同じ計算を `main` で回して時間を測る Tsuzuri のプログラム（`target/scratch/PB48/` に置き、コミットしない）を作り、Phase 2・3 の試作と before のコンパイラで `build -O3`（system clang、キャッシュあり）にして、9 標本以上を交互に測る。
- 結果を本チケットに追記し、D2 を確定する。

### Phase 2（要承認 D1）: 埋め込みランタイムの経路

- `src/llvm.rs:4523-4541` で、ドライバーが許すときだけ、`numeric.ll` 全体の代わりに `numeric_source_for(S)` を付ける。S は IR が参照する入口の族の集合を、族の依存で閉じたものである。
- ドライバーが許す条件は D5 による: 出力が native の実行ファイル（`Emit::Executable`）か単独の WASM（`Emit::Wasm`。wasm32 と wasm64）で、`--link`・`@link` などのリンクの入力がない（`links.is_empty()`）。最適化レベルと `-g` は問わない。それ以外は今のまま全体を付ける。
- 起票時の族では、どの集合のテキストも 192 KiB を超えるので、自動 ThinLTO（剪定の後の IR の長さを見る。`src/driver.rs:5517-5535`）とトラップの番号の付け方（剪定の前の IR の長さを見る。`:4352-4378`）の判定は変わらない。PM25 の後に soft-format を 2 族に分け、どちらかの集合が 192 KiB を下回る場合に限り、判定が変わりうる。その変化は IR の大きさだけで決まり決定的なので、出力の変化として D1 の範囲に含める。
- 分割したビルドでは、`llvm_split` が `numeric` の `internal` の補助関数を `tz.rt.<名前>` に改名する（`src/llvm_split.rs:18-23`）。残る関数が減るだけで、規則は変わらない。

### Phase 3（要承認 D1）: 事前ビルドの組がない構成のランタイムオブジェクト

- 全体と族の集合のどちらを使うかは、事前ビルドの照合の結果ではなく、構成で決める（D6）。照合の結果で決めると、同じソースと同じツールチェーンから、環境変数や壊れたオブジェクトによって違う実行ファイルができる（残る関数の機械語が変わるため）。
- 同梱ツールチェーン（`resolve_tool` が `ToolSource::Bundled`）で事前ビルドの組がある構成（`-O0`〜`-O3`、`--cpu generic`、native と wasm32 の simd／scalar。`scripts/toolchain/runtime.mjs:65-73`）では、今と同じく `runtime_cache::prebuilt("numeric", numeric.ll 全体, args, identity)` を試し、外れても全体をコンパイルする（S3）。
- それ以外の構成（system clang と `TSUZURI_CLANG` の指定、同梱ツールチェーンの `--cpu native`・`-Os`・`-Oz`）では、D2 の既定案（B）で、S の和のテキストを 1 つのオブジェクトにする。単位名は S から決定的に作り、ファイル名に使える文字だけにする（例: `numeric-soft-format`、`numeric-soft-arith+soft-format+bid64`）。単位名とテキストはランタイムキャッシュのキーに入るので、族の規則が変わればキーも変わる。
- D5 のとおり、リンクの入力があるビルドでは、どの構成でも全体のオブジェクトを使う。
- PB47 のランタイムの仕事の一覧に載せ、unit のコンパイルと並行に作る。PB47 が見送られた場合は、今の `compile_runtime_object` の直列の呼び出し（`src/driver.rs:5483-5508`）で作る。
- wasm32 も同じ扱いにする。`--backend fast` の wasm32 は、リンクする `numeric` のオブジェクトから 128 bit の結果の返し方を決める（`src/driver.rs:5596`・`:5674` の `wasm_multivalue`）。オブジェクトの中身が変わるので、`node tests/fast_backend.mjs wasm`（数値を使う projects を llvm と fast で作って比べる）で確かめる。

### 採らない案

- **入口ごとの到達範囲で切り出す案**（計画の初版の B-02b）: 81 個の入口の組み合わせごとに、キャッシュキーと機械語の版が増え続け、試験できない。事前ビルドとも一致しない。
- **`numeric` を bitcode（`-flto=thin`）にして ThinLTO に入れる案**: `weak` の入口はインライン化されないので得がなく、LTO の仕事が増え、生成コードが変わる。今も ThinLTO のリンクの入力は `units/*.o` と `numeric.o`（145,184 B）である。
- **共有する `internal` を hidden にして共通のオブジェクトへ移す案**: 族の中のインライン化が切れ、書式・演算が遅くなりうる。
- **`generate.py` で族ごとの `.ll` を生成する案**: 生成物とその検査（GA19 の `--check`）が族の数だけ増える。ビルド時にコミット済みの `numeric.ll` から作れば、`generate.py` に触れない。
- **事前ビルドの照合の結果で全体と族の集合を選ぶ案**: 上の Phase 3 のとおり、環境で実行ファイルが変わる（D6）。

## 実装手順

1. **変更**: `src/runtime_cache.rs`、`src/driver/prune.rs`（字句の関数を `pub(crate)` で共有する場合）。**内容**: 族の表、族の依存、`numeric_source_for` と単体テストを `#[cfg(test)]` で足す（Phase 1。ビルドの経路にはつながない。D7）。**確認**: `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --lib -E 'test(/runtime_cache|prune/)'`（実行したテストの数が 0 でないこと）。
2. **変更**: なし（作業用のスクリプトは `target/scratch/PB48/`。コミットしない）。**内容**: 設計の Phase 1 の計測を行い、結果を本チケットに追記して D2 を確定する。着手直前の release のコンパイラを `target/perf/PB48/tsuzuri-before` に複写し、before を保存する。**確認**: 作業用のスクリプトが PX01 の形式の記録を `target/perf/PB48-before` に書くこと。`node benchmarks/metrics.mjs size target/perf/PB48/tsuzuri-before --out target/perf/PB48-before --project <族の集合ごとのプログラム>… --project benchmarks/algorithm/regex/tsuzuri --project benchmarks/algorithm/deflate/tsuzuri`、`node benchmarks/run-numeric.mjs --compiler target/perf/PB48/tsuzuri-before --runtime <soft-format の集合のテキスト> --metrics target/perf/PB48-phase1-numeric`（と `--runtime` なし）。各標本は 9 以上。
3. **変更**: `src/llvm.rs`、`src/driver.rs`、`src/runtime_cache.rs`。**内容**: Phase 2（D1 の承認の後）。Phase 1 の関数を `#[cfg(test)]` の外へ移し、ドライバーから切り出しを許す条件（D5）を渡して、`numeric_source_for(S)` を付ける。**確認**: `cargo build`、`node tests/display_parse.mjs target/debug/tsuzuri`、`node tests/decimal_fast_path.mjs target/debug/tsuzuri`、`node tests/fixed_point.mjs target/debug/tsuzuri`、`node tests/rational.mjs target/debug/tsuzuri`、`node tests/numeric_casts.mjs target/debug/tsuzuri`、`node tests/prebuilt_runtime.mjs target/debug/tsuzuri`（手順 5 の埋め込みの経路と wasm64 の検査）。
4. **変更**: `src/driver.rs`、`src/runtime_cache.rs`。**内容**: Phase 3（D1 の承認の後）。D6 の構成の判定を足し、事前ビルドの組がない構成では族の集合のオブジェクトを PB47 の仕事の一覧（PB47 が見送られた場合は直列の呼び出し）で作る。**確認**: `node tests/prebuilt_runtime.mjs target/debug/tsuzuri`、`node tests/fast_backend.mjs wasm target/debug/tsuzuri`、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_codegen -E 'test(/prebuilt|lto/)'`、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_numeric`。
5. **変更**: `tests/prebuilt_runtime.mjs`、`tests/prebuilt_runtime.rs`、`scripts/toolchain/smoke.mjs`。**内容**: テスト計画の検査を足し、`"numeric.ll"` のコンパイルの回数の検査（`tests/prebuilt_runtime.mjs:84`・`:156`）を族の集合の入力の名前に合わせる。**確認**: `node tests/prebuilt_runtime.mjs target/debug/tsuzuri`、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_codegen -E 'test(/prebuilt/)'`。`smoke.mjs` の検査は同梱ツールチェーンのアーカイブが要るので、手元で `node scripts/toolchain/smoke.mjs <アーカイブ> --discover` を実行するか、`vscode.yml`（PR では `ci:full`）の結果で確かめる。
6. **変更**: なし。**内容**: after を before と同じ条件と同じスクリプトで測り、大きさと速度の非退行を確かめる。**確認**: 作業用のスクリプトの記録を `target/perf/PB48-after` に書き、`node benchmarks/metrics.mjs size target/release/tsuzuri --out target/perf/PB48-after --project …`（手順 2 と同じ対象）、`node benchmarks/metrics.mjs report target/perf/PB48-after --baseline target/perf/PB48-before`。
7. **変更**: `docs/architecture/02-build-cache-and-platform.md`。**内容**: ドキュメントの節のとおり章の原稿だけを直す。`docs/architecture.md` の再生成と、`docs/benchmarks.md` の before／after の記録は、統合したトレインのブランチで PW03 の締めくくりに 1 回行う（G70）。**確認**: `node scripts/check-cli-docs.mjs`、統合したブランチで `node scripts/gen-docs.mjs --check`。
8. **変更**: なし。**内容**: T2 を実行し、`ci:full` のラベルで CI を通す（キャッシュ・ツールチェーン・複数ホストの変更）。PB48 は Windows の `lld-link` の重複定義の規則に関わるので `windows.yml` の結果を、事前ビルドの選択に関わるので `vscode.yml` の `smoke.mjs --discover` の結果を、必ず確かめる。**確認**: `node scripts/check-pr-ready.mjs`、`cargo clippy --workspace --all-targets -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --workspace`。

## テスト計画

- **単体（`src/runtime_cache.rs`）**: すべての `weak hidden` の定義がちょうど 1 つの族に属すること。全族の入口の和が `numeric.ll` の入口のすべてであること。族の依存が入口の本体の呼び出しと一致すること。どの集合のテキストでも、残した関数が参照する `@名前` が、残した定義か `declare` か LLVM の intrinsic であること。同じ集合のテキストを 2 回作ると同じバイト列になること。metadata と属性のグループの行が全体と同じであること。表を件数の定数で検査しない（PM25・PR50・GA19 の再生成で入口が変わるため）。D6 の構成の判定が `scripts/toolchain/runtime.mjs:65-73` の組と同じであること。
- **書式・解析・演算の結果（既存の suite）**: `tests/display_parse.mjs`・`tests/decimal_fast_path.mjs`・`tests/fixed_point.mjs`・`tests/rational.mjs`・`tests/numeric_casts.mjs` と `suite_numeric` を通す。これらの native のプログラムは `run`（埋め込みの経路）か `--no-cache` で作り、wasm32 はキャッシュありの `build`（ランタイムオブジェクトの経路）で作る（`display_parse.mjs:186`・`:192`、`decimal_fast_path.mjs:207`、`fixed_point.mjs:179`、`numeric_casts.mjs:140`、`rational.mjs:81-103`）。native のランタイムオブジェクトの経路と wasm64 を通る suite はない。
- **書式・解析・演算の結果（足す検査、`tests/prebuilt_runtime.mjs`）**: 族の集合ごとのプログラム（`f64` の書式、`d64` の演算と書式、`Fixed` の書式、`r64` の書式、全族）を、native のランタイムオブジェクトの経路（キャッシュありの `build`、system clang）と埋め込みの経路（`run`・`--no-cache`）、wasm32、wasm64（常に埋め込みの経路）で、`-O0` と `-O3` で作って実行し、出力が同じであることを確かめる。
- **`tests/display_parse_exhaustive.mjs`**: ドライバーを通らず、host の clang で `src/runtime/numeric.ll` を直接コンパイルする（`:34-39`）ので、経路・wasm32・`-O0` の検査にはならない。切り出した soft-format の集合のテキストを `--baseline-runtime` に渡し、全体と書式・解析の結果が一致することの照合に使う（手元。CI では `targets.yml`・`windows.yml` が既定の baseline で走る）。
- **事前ビルド（S3・D6）**: `node scripts/toolchain/smoke.mjs <アーカイブ> --discover`（`vscode.yml`。PR では `ci:full` か `ci:vscode`）で確かめる。事前ビルドの組がある構成で `numeric` をコンパイルしないこと（今の検査）と、壊したオブジェクトで照合を外したビルド（`:226-237`）が全体をコンパイルし、照合が当たったビルドとバイト単位で同じ実行ファイルになること（足す検査。HEAD で同じにならない場合は、作り直した `numeric` のオブジェクトの大きさと SHA-256 を事前ビルドの記録と比べる）。`tests/prebuilt_runtime.mjs` は `TSUZURI_CLANG` に置いた shim を使う（`:45`・`:64`）ので事前ビルドを使わない。この suite では `<cache>/runtime/` の項目と、族の集合の入力の名前を検査する。
- **リンクの入力（D5）**: `--link` した C のオブジェクトが、Tsuzuri の IR が参照しない族の入口（たとえば `tz_rat64_op`）を呼ぶプログラムが、埋め込みの経路とランタイムオブジェクトの経路（system clang）の両方でリンクでき、モジュールとオブジェクトが全体のままであること。Clang に渡る入力は `TSUZURI_CLANG` の shim で記録して確かめる（PB22 の検証と同じ方法。`tests/prebuilt_runtime.mjs`）。
- **Windows**: すべての族を使うプログラムを、Windows の `lld-link` でリンクできること（`tests/prebuilt_runtime.mjs` を `windows.yml` が実行する。PR では `ci:full`）。
- **決定性**: `TSUZURI_THREADS=1` と `8`、ランタイムキャッシュが空と温まった状態で、生成物が同じであること。事前ビルドの照合が外れても選択が変わらないこと（上の `smoke.mjs` の検査）。`tests/lto.rs:1891`（スレッド数による決定性）と `:1972`（既定の選択）を通す。
- **大きさと速度（CI には入れない）**: `node benchmarks/metrics.mjs size` に族の集合ごとのプログラムと regex・deflate を `--project` で渡し、ページ境界をまたぐ増加がないこと。書式・演算の速度は Phase 1 と同じ方法で、9 標本以上で before より有意に遅くならないこと（S4）。

`tests/prebuilt_runtime.mjs` は `targets.yml`（PR では `ci:targets` か `ci:full`）と `windows.yml` が実行する。`decimal_fast_path.mjs`・`fixed_point.mjs`・`rational.mjs` は `ci.yml` でも走る。

## ドキュメント

- `docs/architecture/02-build-cache-and-platform.md` の「事前ビルドしたランタイム（PB01）」に、族の分割、`numeric` のオブジェクトの選択（同梱ツールチェーンで事前ビルドの組がある構成は全体、それ以外は `<cache>/runtime/` の族の集合 → コンパイル）、埋め込みの経路で切り出す条件（D5）を書く。章の原稿だけを直し、`docs/architecture.md` は統合したブランチで `node scripts/gen-docs.mjs` で作り直す（直接編集しない。G70）。`docs/language/01-overview-and-declarations.md:60` の `tz.rt.power` などの例が、切り出しの後も正しいことを確かめる。
- `docs/benchmarks.md`（G70 の共有ホットスポット）: before / after の値を、日付・計測機・コミット・コンパイラの版・生データの保存先とともに本チケットに記録し、PW03 の締めくくりのコミットで載せる。
- Tsuzuri-Reference: `grep -rn 'numeric\|数値ランタイム\|runtime/\|事前ビルド' docs/` で該当するページを探す（起票時は `docs/compiler/cli.md` の「ビルドキャッシュ機構」の表の `runtime/` の行（`:524`）が該当する。上限の書き方は PB51 が、`units/`・`thinlto/` の行は GA21 が先に直す）。記述が変わらなければ、PR の説明にその旨を書く。`run`・`-g` のビルドの速さを書いたページがあれば、同じトレインの Reference の PR で直す。

## 受け入れ条件

- [x] Phase 1 の計測の結果が本チケットに記録され、D2 が確定していること。
- [x] 専用の計測機で、埋め込みの経路（`run`・`build -g`・`build --no-cache`）の 1 ビルドあたりの短縮が、族の集合ごとのプログラムと regex・deflate で、before と標本の範囲が重ならない差であること（9 標本以上）。短縮量を本チケットに記録すること（`docs/benchmarks.md` への掲載は PW03 の締めくくり）。
- [x] 事前ビルドの組がない構成で、ランタイムキャッシュが空の `numeric` のコンパイル時間が短くなり、その値と集合の累計を記録していること。
- [x] 同梱ツールチェーンで事前ビルドの組がある構成が、照合が外れた場合も含めて全体のオブジェクトを使い続けること（S3・D6）。
- [x] 書式・解析・演算の結果が、native（両方の経路）・wasm32・wasm64、`-O0` と `-O3` で変わらないこと。
- [x] 実行ファイルの大きさがページ境界をまたいで増えず、書式・演算の速度が遅くならないこと。
- [x] リンクの入力、Windows でのリンク、決定性のテストが通ること。
- [x] `node benchmarks/metrics.mjs report target/perf/PB48-after --baseline target/perf/PB48-before` の表を完了報告に添えていること。
- [x] ドキュメントと Tsuzuri-Reference の確認が済み、T2 と `ci:full` の CI（`windows.yml`・`vscode.yml` を含む）が通ること。
- [x] Phase 2・3 を行わない場合は、Phase 1 のコードを main に入れず、計測の記録とともに `blocked`（承認待ち。理由と次に判断する時機）か `rejected` になっていること。

## 落とし穴

- **事前ビルドの迂回**: 切り出したテキストを先に試すと、事前ビルドの照合（ソースのダイジェスト）に当たらず、VSIX の利用者に今はないコンパイルが発生する。同梱ツールチェーンで事前ビルドの組がある構成では、全体の事前ビルドを必ず使う（S3）。
- **照合の結果による選択**: 照合は環境変数（`SOURCE_DATE_EPOCH`、Visual Studio の開発者プロンプトの `INCLUDE`・`LIB`・`LIBPATH`、`CPATH`、`SDKROOT` など）、`TSUZURI_ZIG`・`TSUZURI_LLVM_CLANG`、壊れたオブジェクトでも外れる。外れたときに族の集合を使うと、同じソースとツールチェーンから、シェルの環境で違う実行ファイルができる（D6）。
- **事前ビルドの組の判定の重複**: D6 の構成の判定は、`scripts/toolchain/runtime.mjs:65-73` の組と同じ条件を Rust に書く。組を変えるとき（D4）は、両方を同じ PR で変える（単体テストで突き合わせる）。
- **Windows の重複する弱い定義**: 族ごとのオブジェクトを複数リンクする案（A）では、入口の所属を 1 つにしないと `lld-link` で失敗する。`internal` の定義と定数はオブジェクトごとに複製されるので、リンクは通るが大きさが増える。
- **キャッシュキーの数と初回の累計**: 依存で閉じた空でない族の集合は 27 通りで（族を 7 つに分ければ数え直す）、構成（最適化レベル・target・CPU・Clang）ごとに掛かる。入口ごとの切り出しのように増え続けはしないが、`<cache>/runtime/` の項目は増える（上限 2 GiB・未使用 30 日: `src/cache.rs:2052-2053`。掃除の方式は PB51 の後のもの）。集合ごとに初回のコンパイルが要るので、集合の違うプログラムを順にビルドする CI や多くのプロジェクトを持つ利用者では、初回の累計が全体の 1 回（1.12〜1.14 s）を超えうる（Phase 1 で測る）。
- **metadata の番号**: metadata や属性のグループを取り除くと、`math.ll` の番号のずらしと `FIRST_METADATA` の前提が崩れる。関数と定数以外の項目は残す。
- **PM25・PR50 の後の入口**: PM25 は書式の入口を足し、PR50 は `tz_rat` の入口を足しうる。族の規則（名前の接頭辞と `format`・`parse`）に当たることをテストで確かめる。
- **既存のテストの前提**: `tests/prebuilt_runtime.mjs:84`・`:156` は、ランタイムキャッシュが空のビルドと環境を変えたビルドで、`"numeric.ll"` のコンパイルが 1 回であることを数える。`src/runtime_cache.rs` の `runtime_declarations_follow_generated_sources` は、`numeric_declarations()` の行数が `weak hidden` の定義の数と同じであることを検査する。宣言は全部の入口について出したままにする（使わない宣言は害がない）。
- **IR の大きさによる判定**: 起票時の族では、どの集合のテキストも 192 KiB を超えるので、埋め込みの経路の自動 ThinLTO とトラップの番号の付け方の判定は変わらない。PM25 の後に soft-format を 2 族に分け、どちらかの集合が 192 KiB を下回る場合だけ変わりうる。その場合も出力の変化として D1 の範囲で扱い、決定性のテストで確かめる。
- **`--backend fast` の wasm32**: 128 bit の結果の返し方は、リンクする `numeric` のオブジェクトから決まる（`src/driver.rs:5596`・`:5674`）。
- **PB47 の後の効果**: ランタイムオブジェクトの経路では、`numeric` のコンパイルが unit と並行に走るので、壁時計時間の短縮は `numeric` が critical path を決めている場合に限られる。CPU 時間の短縮は残る。
- **計測用のラッパーのファイル名**: Clang に渡る IR を複写したり時刻を記録したりするために `TSUZURI_CLANG` に置くラッパーは、ファイル名の stem を `clang` か `clang-<数字>` にする。それ以外の名前では自動 ThinLTO が黙って無効になり（`src/driver.rs:2265-2290`）、`run` の経路を測り違える。
- **生成物の手編集**: 本チケットは `numeric.c`・`generate.py`・`numeric.ll` を変えない。再生成が要る変更は別のチケットにし、[GA19](../../_features/_completed/GA19-runtime-ir-generator-clang-version-not-pinned.md)（Wave 1）の手順（clang 22.1.8 の固定、出力の正規化、`--check`）で作り直す。GA19 が見送られた場合だけ、PM25 の D4 と PR50 の手順（clang 22.1.8 と `generate.py:77` の正規化だけを直した作業用の複製から作り直し、`generate.py` は変えない）に従う。族の表はコミット済みのテキストからビルド時に作るので、再生成でテキストが変わっても表は作り直される（単体テストで確かめる）。
- **Phase 1 のコード**: テストからしか使わない関数を `#[cfg(test)]` の外に置くと、lib の対象で `dead_code` になり、`cargo clippy --workspace --lib --bins -- -D warnings` が失敗する（D7）。

## 対象外

- `math.ll`（`tz_math_`）の分割。PB01 で standalone 化済みで、本チケットでは扱わない。
- `numeric.c`・`generate.py` の変更と `numeric.ll` の再生成（PM25・PR50・GA19 の範囲）。
- 書式指定からの入口の静的な選択と、実行ファイルの大きさの削減（PM25 の範囲）。
- `tsuzuri test`・`bench` のランナーのランタイム。
- ベンチマークのハーネスの是正（PX05 の範囲）。
- 自動 ThinLTO の閾値（192 KiB）・`--lto` を指定しないビルドの既定の LTO の方式・同梱ツールチェーンの自動 ThinLTO の変更。この計画のどのチケットも扱わない（PW03 の対象外）。変える場合は、PB43 が同梱ツールチェーンを外した理由を確かめてから、要承認の別のチケットとして起票する。本チケットの切り出しは IR の大きさを変えるだけで、判定の規則は変えない。

## 決定事項

- **D1（要承認 — 2026-12-16 承認済）**: 2026-12-16 の利用者による `PW03`（Wave 3）完遂指示により承認。族単位の分割を、埋め込みランタイムの経路（Phase 2）と、事前ビルドの組がない構成のランタイムオブジェクト（Phase 3）の既定にする。変わるものは次の 3 つである。①残る関数の機械語（インライン化の文脈が変わる）。②ランタイムキャッシュの単位名とキー（`numeric-<族の集合>`。キャッシュキーの契約）。③埋め込みの経路の IR の大きさ（6 族のままなので最小族でも `283 KiB > 192 KiB` であり自動 ThinLTO・トラップ番号付けの判定は不変）。事前ビルドのマニフェスト（`scripts/toolchain/runtime.mjs` の組と `runtimeObjectCount`）は、D4 の既定案どおり変えない。
- **D2（既定案。2026-12-16 Phase 1 計測で確定）**: オブジェクトの単位は、族の集合ごとに 1 つ（B）とする。Wave 2（PM25・PR50）後の `numeric.ll`（1,467,445 B・84 `weak hidden` 入口・46 `internal`・6 定数）に対し、6 族（`soft-format` 6 入口（PM25 の `tz_soft_format_fixed`・`tz_soft_format_exponent`・`tz_soft_format_fixed_small` と内部 `tz_format_limbs_decimal` を含む）・`soft-arith` 7・`bid32` 21・`bid64` 21・`fix` 11・`rat` 18）を維持する。`soft-format` を細分化しないことで、依存閉包の集合数を 27 通りに抑え、すべての族集合の切り出し IR が 192 KiB 以上に留まる。
- **D3（既定案）**: 族の規則は入口の名前の接頭辞で決め、表はビルド時にコミット済みの `numeric.ll` から作る。`generate.py` は変えない。
- **D4（既定案）**: 族のオブジェクトは事前ビルドしない。VSIX は全体のオブジェクトを第一候補に保ち、`scripts/toolchain/runtime.mjs` と `runtimeObjectCount`（darwin 53、ほか 44）を変えない。事前ビルドに加える場合は、`runtimeObjectCount`・`scripts/toolchain/bundle.mjs:167`・`smoke.mjs:62` の検査と manifest、D6 の構成の判定を同じ PR で変え、改めて承認を得る。
- **D5（既定案）**: 切り出すのは、出力が native の実行ファイルか単独の WASM（wasm32・wasm64）で、リンクの入力がない（`links.is_empty()` かつ `module.link_libraries.is_empty()`・`module.link_frameworks.is_empty()`）ビルドだけにする。最適化レベルと `-g` は問わない。Phase 2 と Phase 3 の両方に適用し、リンクの入力があるビルドでは、埋め込みの経路でもランタイムオブジェクトの経路でも全体を使う。
- **D6（既定案）**: 全体と族の集合の選択は、事前ビルドの照合の結果ではなく構成（`runtime_cache::prebuilt_numeric_config`）で決める。同梱ツールチェーン（`ToolSource::Bundled`）で事前ビルドの組がある構成（`-O0`〜`-O3`、`--cpu generic`、ホスト native と wasm32）では、照合が外れても全体をコンパイルする（HEAD と同じ）。族の集合のオブジェクトは、事前ビルドの組がない構成（system clang と `TSUZURI_CLANG` の指定、同梱ツールチェーンの `--cpu native`・`-Os`・`-Oz`・クロスビルド）だけで使う。
- **D7（既定案）**: Phase 1〜3 を承認に基づき統合完了。

## 計測と検証の記録（2026-12-16、PW02 + PB49 後）

計測環境: Apple M1 Max（10 コア、64 GiB）、macOS 27.2.1、Apple clang 21.0.0（`/usr/bin/clang`）、`cpu_mode: generic`、ベースライン `target/perf/PB48/tsuzuri-before`（`c157529e`）。生データ: `target/perf/PB48-before/`・`target/perf/PB48-after/`。

### 1. Post-PW02 `numeric.ll` 6 族構成と直接 Clang コンパイル時間（9 標本交互）

| 単位 | 入口数 | 閉包 IR (B) | `-O0` object (B) | `-O0` コンパイル (ms) | `-O3` object (B) | `-O3` コンパイル (ms) | 全体比 (`-O3`) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `full` (`numeric.ll`) | 84 | 1,467,445 | 251,712 | 147.7 `[142.1..225.3]` | 150,496 | 1,184.3 `[1161.1..1349.7]` | 1.000x |
| `soft-format` | 6 | 437,147 | 78,024 | 64.0 `[57.4..86.3]` | 52,896 | 362.4 `[346.9..388.6]` | **0.306x (-69.4%)** |
| `soft-format+soft-arith+bid64` | 34 | 836,614 | 147,088 | 103.5 `[88.0..220.7]` | 94,240 | 648.8 `[616.5..692.4]` | **0.548x (-45.2%)** |
| `fix` | 11 | 283,363 | 42,256 | 59.9 `[53.5..104.9]` | 23,232 | 324.3 `[305.9..429.5]` | **0.274x (-72.6%)** |
| `rat` | 18 | 531,181 | 81,304 | 81.3 `[72.8..88.9]` | 39,040 | 509.4 `[494.5..648.3]` | **0.430x (-57.0%)** |

### 2. 埋め込みランタイム経路およびランタイムキャッシュ初回（9 標本交互 A/B）

| ワークロード / 経路 | before 中央値 [範囲] (ms) | after 中央値 [範囲] (ms) | 変化 |
| --- | ---: | ---: | ---: |
| `soft-format` `build --no-cache -O3` | 796.6 `[725.7..1053.5]` | 549.5 `[493.6..652.0]` | **-31.0%**（非重複） |
| `fix` `build --no-cache -O3` | 821.4 `[712.4..919.6]` | 487.6 `[432.8..592.4]` | **-40.6%**（非重複） |
| `rat` `build --no-cache -O3` | 810.1 `[719.8..1105.8]` | 606.5 `[576.5..710.4]` | **-25.1%**（非重複） |
| `bid64` `build --no-cache -O3` | 791.5 `[747.5..1008.3]` | 670.4 `[595.0..953.1]` | **-15.3%** |
| `soft-format` `run -O3` | 1,502.9 `[1320.9..2326.1]` | 1,233.5 `[999.4..1487.2]` | **-17.9%** |
| `soft-format` `build -g -O0` | 969.7 `[891.6..1207.0]` | 849.3 `[706.0..1098.8]` | **-12.4%** |
| `deflate` `build --no-cache -O3` | 1,240.0 `[1107.6..1365.5]` | 1,085.7 `[1030.3..1675.4]` | **-12.4%** |
| `regex` `build --no-cache -O3` | 1,480.9 `[1415.4..1581.4]` | 1,357.6 `[1241.7..1918.1]` | **-8.3%** |
| `deflate` `build --trap-info -O3` | 1,878.4 `[1670.5..2198.0]` | 1,756.2 `[1576.8..1981.2]` | **-6.5%** |
| `soft-format` runtime-cold `-O3`（system clang） | 1,677.2 `[1411.1..1760.7]` | 711.9 `[581.7..849.4]` | **-57.6%**（非重複） |
| `fix` runtime-cold `-O3`（system clang） | 1,539.7 `[1468.6..1817.3]` | 640.6 `[603.2..875.6]` | **-58.4%**（非重複） |
| `rat` runtime-cold `-O3`（system clang） | 1,553.6 `[1463.3..1853.8]` | 886.4 `[783.7..1063.4]` | **-42.9%**（非重複） |
| `bid64` runtime-cold `-O3`（system clang） | 1,533.2 `[1454.0..1747.0]` | 1,034.5 `[960.8..1140.9]` | **-32.5%**（非重複） |
| 累計初回（`soft-format` → `bid64` → `bid64+rat`、5 標本） | 2,465.0 | 2,971.8 | +20.6%（集合毎初回） |

### 3. 意味・サイズ・実行速度（S2 / S4）

- **S2 差分検証 (`tests/display_parse_exhaustive.mjs --baseline-runtime numeric-soft-format.ll`)**: `f32` 200,000 件・`f64` 200,000 件・`f16` 固定/指数全件 65,536 件・spec 5 種 200,000 件（計 665,536 値）で **0 不一致**。
- **S4 サイズ (`benchmarks/metrics.mjs size` + `regex`/`deflate`)**: `soft-format`・`bid64`・`fix`・`rat`・`all` の全最適化レベル（`O0`/`O3`/`Os`/`Oz`/`strip`/`nocache`、native・wasm32）で `executable_bytes`・`wasm_bytes` は全件 **1.000x（増減 0 B）**、`regex` 142,344 → 142,344 B（9 ページ）、`deflate` 124,360 → 124,360 B（8 ページ）。16 KiB ページ境界の超過ゼロ。
- **S4 実行速度 (`benchmarks/run-numeric.mjs` + `speed-bid64`/`fix`/`rat`)**: float/decimal 書式・解析の全種目で退行なし（`f32-parse-pi` 0.832x 改善、`f32-parse-tenth` 0.920x 改善、`numeric/runtime` object は native `-O3` 150,496 → 52,896 B、wasm32 `-O3` 191,273 → 64,922 B）。`bid64`/`fix`/`rat` ループもすべて「差なし」。

