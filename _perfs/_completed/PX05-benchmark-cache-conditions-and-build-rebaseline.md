# PX05: アルゴリズム・ビルド速度ベンチマークのキャッシュ条件を是正し、Tsuzuri のビルド時間を再基準化する

| 項目 | 内容 |
| --- | --- |
| ID | PX05 |
| 分類 | 計測基盤（計測是正） |
| 優先度 | P0（Wave 1 以降の施策の効果は、このチケットで是正するハーネスと条件で測る） |
| 規模 | M（Phase 1 はアルゴリズムベンチのハーネス、Phase 2 は `run-build.mjs` の系列。どちらもコンパイラは変えない） |
| 依存 | [PX01](PX01-metrics.md), [PX03](PX03-build-benchmarks.md), ([GA14](../../_features/_completed/GA14-benchmark-docs-label-no-cache-builds-as-first-builds.md)) |
| 後続 | [PB46](PB46-fixed-array-init-direct-lowering-for-all-lengths.md), [PB47](../PB47-overlap-runtime-object-compiles-with-codegen-units.md), [PB48](../PB48-numeric-runtime-family-partition-for-embedded-builds.md), [PB49](../PB49-dominant-codegen-unit-deterministic-split.md), [PB50](../PB50-finer-thinlto-partitions-for-edit-rebuilds.md), [PX06](PX06-measurement-records-config-notes-and-ledger-summary.md), [PW00](PW00-wave0-measurement-correction-and-rebaseline.md) |
| 関連 | [PB01](PB01-prebuilt-runtime.md), [PB43](PB43-embedded-ir-runtime-reachability-pruning-and-auto-thinlto-release.md), [PB51](PB51-whole-build-cache-evict-scans-metadata-on-every-store.md)（空に近いキャッシュでは見えない `evict` の走査）, [GA17](../../_features/_completed/GA17-macos-xcrun-shim-tool-memo-ignores-selected-clang.md)・[GA18](../../_features/_completed/GA18-cache-lock-left-by-interrupted-store-blocks-key-for-thirty-days.md)（基準のキャッシュを写すときの注意） |
| 親 | [PW00](PW00-wave0-measurement-correction-and-rebaseline.md) |
| 状態 | done |
| 起票 | 2026-12-14（性能改善計画（改訂 2）の独立検証に基づく起票。HEAD `81f331fe`。2026-12-15 のレビューで基準のキャッシュの作り方と GA14 との順序を改めた。HEAD `c4c1db8e`） |
| 承認 | 不要（ベンチマークの計測手順の是正。コンパイラ・言語・生成物は変えない。公開している比較表の Tsuzuri の値は変わる） |
| 改善する劣位 | 公開しているアルゴリズム 3 種（deflate・regex・dijkstra）の Tsuzuri のビルド時間は、ハーネスの欠陥でビルド・ランタイム・ユニットのキャッシュがすべて無効になった状態の値である（regex `-O3` の公開値 4,737.7 ms のうち約 1.9 s 以上がハーネス由来。起票時とレビュー時の高負荷下の計測からの換算【推定】）。`run-build.mjs` の多言語比較では、Tsuzuri だけが `--no-cache`（std を毎回解析し、ランタイムをキャッシュなしでコンパイルする、既定でない経路）で測られ、手順の残っていない Go の「標準 `std` キャッシュ済」の値と並んでいる |
| 手本にする既存実装 | `benchmarks/algorithm/run.mjs` の `prepareSharedCaches`（Go の `GOCACHE` に std のパッケージだけを入れ、Zig のグローバルキャッシュを温める）。`benchmarks/run-build.mjs` の `build-runtime-cold`・`build-runtime-warm`（PB01 D11）の `before`／`after` のフックと、`TSUZURI_TIME_PASSES` の段の検査。キャッシュの構成は `src/cache.rs` の `BuildCache::open` と `src/frontend_cache.rs` の `std-*.tzs`（PB36） |
| 主な影響ファイル | `benchmarks/tsuzuri-cache.mjs`（新規）, `benchmarks/algorithm/run.mjs`, `benchmarks/run-build.mjs`, `tests/benchmark_report.mjs`, `benchmarks/algorithm/README.md`, `benchmarks/results.md`, `benchmarks/results.html`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/run-algorithm.mjs`（deflate・regex・dijkstra の `-O3`・`-O0` のビルド時間を全 9 言語で。Tsuzuri の実行ファイルのバイト一致）、`benchmarks/run-build.mjs`（合成 20 モジュールと `examples/hello` の `build`（`--no-cache`）・`build-runtime-cold`・`build-std-warm`（新規）と、§6.1・§6.2 の列の `check`・`emit-llvm`・`build-wasm`・`build-warm`・`build-edit-body`・`build-edit-signature`。Go の `build`・`build-std-warm`）。指標は経過時間の中央値・最小・最大、`TSUZURI_TIME_PASSES` の段別時間、計測したビルドの stderr のキャッシュの警告 |

## 実装者向け早見

- 範囲: ベンチマークのハーネスだけを直し、測り直した値で公開表を差し替える。コンパイラ（`src/`）は変えない。
  - Phase 1: `benchmarks/algorithm/run.mjs` の `makeColdProjectCache`（`:330-337`）がキャッシュのルートマーカー `.tsuzuri-cache` を写さないため、Tsuzuri の計測ビルドはキャッシュがすべて無効の状態で走っている。マーカーを写す。さらに、基準のキャッシュを、計測するプログラムを捨てるキャッシュでビルドして作る（`runtime/`・`tools/`・`frontend/std-*.tzs` だけを残す）。今のプレウォーム（`examples/io`）では、プログラムごとに違う C ランタイムの単位 `native-c` と std の要約が、計測ビルドの中で作られる。
  - Phase 2: `benchmarks/run-build.mjs` に、std とランタイムのキャッシュを持ち、プロジェクトのキャッシュは空の系列 `build-std-warm` を足す（Tsuzuri と Go）。公開表では Tsuzuri の条件を行名に書く。
- これは基準の訂正で、コンパイラの高速化ではない。値の変化を施策の効果として報告しない（公開表の注記、コミットメッセージ、PR の説明のどれでも）。ビルド時間について、言語どうしの順位・倍率の文は足さない（1 回の実行の値なので。PX06 の規約 4）。
- Wave: Wave 0 の子チケット（親は PW00）。Wave 0 全体を 1 つのバッチトレインの PR（AGENTS.md の G70）にまとめ、子チケットごとに自己完結したコミットを 1 つ作り、最後に PW00 の締めくくりのコミットを置く。Wave 1 の子チケットは PW00 に依存するので、`node scripts/repo-kb.mjs train` は Wave 0 が閉じた後にだけそれらを選ぶ。
- 順序とレーン: GA14 → PX05 → PX06 の順に入れる（3 件とも `benchmarks/results.md`・`benchmarks/results.html`・`docs/benchmarks.md` を直す）。依存の `(GA14)` は弱い依存で、`repo-kb train` にこの順序を伝える。選択は止めないので、着手条件で GA14 が `done` であることを確かめる。`docs/benchmarks.md` は G70 の共有ホットスポットなので、並列のレーンでは編集しない。ハーネスの変更はレーンの作業ツリーで行い、公開値の差し替え（`docs/benchmarks.md` を含む）は統合したブランチで、このチケットのコミットに入れる（実装手順 6）。
- 最初に読む: ① `benchmarks/algorithm/run.mjs:285-368`（`prepareSharedCaches` と `buildLanguageSpec` の Tsuzuri） ② `src/cache.rs:2018-2049`（`BuildCache::open`） ③ `src/driver.rs:4852-4872`・`:5909-5951`（`native-c` を、プログラムが参照する部品で組み立てる） ④ `benchmarks/run-build.mjs:79-89`・`:379-470` ⑤ GA14 の「直し方」（このチケットは、GA14 が直した名前と表の形の上で値を差し替える）。

## 目的

Tsuzuri のビルド時間を、他言語と同じ条件（標準ライブラリとランタイムは準備済み、利用者のコードはキャッシュなし）で測り直す。公開している比較表の値と、Wave 1 以降の before を測るハーネスを、この条件にする。あわせて、完全コールドの値と `--no-cache` の値を、測った条件の名前を付けて示す。

## 着手条件と停止条件

### 着手条件

- PX01・PX03 が done であること（`_perfs/README.md` の一覧で確かめる）。
- GA14 が `done` であること。`node scripts/repo-kb.mjs ticket GA14` の状態が `done` か、`_features/_completed/` に GA14 のファイルがあることで確かめる。
  - GA14〜GA19 は 2026-12-15 に起票だけが main に入った（#322、`c4c1db8e`）。`_features/` にファイルがあることは、直したことを意味しない。
  - Wave 0 のトレインでは、GA14 のコミットを PX05 のコミットより前に置く。GA14 は、`docs/benchmarks.md` の「ビルド速度」の節、`benchmarks/results.md` §1・§6、`benchmarks/results.html` のビルド比較の名前と注記を直し、`docs/benchmarks.md:312-344` の手書きの表と文を扱う（GA14 の直し方 1〜4 と D1）。
  - このチケットは、GA14 が残した形の上で値と条件を差し替える。同じ名前と表を書き換え直さない。
- 計測するコンパイラは、main 上のコミットから `cargo build --release --locked` で作り、`target/perf/PX05-compiler/tsuzuri` に写したものとする（実装手順 1）。
  - 作る作業ツリーの `src/`・`crates/`・`std/`・`guide/`・`Cargo.toml`・`Cargo.lock` が、そのコミットと同じことを確かめる（`guide/` はコンパイラに埋め込まれる。`src/guide.rs`）。
  - トレインのブランチのコミットは rebase で変わり、Wave 0 の統合したブランチには PR47 などのコンパイラの変更が入りうる。`target/release/tsuzuri` をそのまま使わない。
  - このチケットは `src/` を変えないので、before と after は同じバイナリで測り、`shasum -a 256` を記録する。
- ハーネスを変える前に、before を `target/perf/PX05-before` に保存すること（実装手順 1）。

### 停止条件

- **S1**: 是正の前後で、同じソースから作った Tsuzuri の実行ファイルのバイト列が変わる場合。キャッシュの状態で生成物が変わる不具合（PB36 の保持リストの漏れと同じ種類）の可能性があるので、止めて報告する。
- **S2**: 基準のキャッシュを写しても、計測したビルドの中でランタイムのオブジェクトか std の要約が作られる場合。目印は、`<cache>/runtime/` の項目か `frontend/std-*.tzs` が増えること、stderr の `cache disabled`、`TSUZURI_TIME_PASSES` の `std-summary-record` である。キャッシュキーが合わない原因を調べてから進める。原因の候補は次の 3 つ。
  - プライムと計測とで、引数・環境・clang の識別が違う。
  - プログラムの使う機能で、ランタイムの単位のソースが変わる。`native-c` は `os.c`・`net.c`・引数などの部品をプログラムごとに組み立て、そのテキストをキーにする（`src/driver.rs:4852-4872`・`:5909-5951`・`:6064-6075`）。
  - std の集合が違う。std の要約のキーは、コンパイラの識別と std の入力の一覧である（`src/package_summary.rs:1354-1363`）。
- **S3**: GA14 が `done` でなく、同じレーンでこのチケットより前にも置かれていないまま、このチケットに着手する場合（弱い依存は選択を止めない）。同じ表を 2 回書き換えないよう止めて、GA14 を同じレーンで先に入れるかを PW00 の判断に回す。PW00 の設計どおりレーン A で GA14 → PX05 の順に入れる場合は当たらない。
- **S4**: 負荷のない計測機を確保できない場合。高負荷下の値は公開値にしない。ハーネスの変更だけを入れ、公開値の差し替えは計測できるまで保留し、PW00 に記録する。

## 現状と計測

起票時の調査（2026-12-14、HEAD `81f331fe`、リリースビルド `tsuzuri 2026.12.14+stable.1`、Apple M1 Max、macOS 27.2、Apple clang 21）。時間は複数の計測が重なった高負荷下（負荷平均 9〜44）で、条件を交互に実行して測った。相対差は安定していたが、絶対値は暫定である。サイズはバイト単位で公開値と一致した。2026-12-15 のレビューで、プログラムごとに違うランタイムと std の要約を起票時の設計が温めていないことが分かり、設計を改めた（HEAD `c4c1db8e`。`81f331fe` から `src/` は変わっていない）。

### アルゴリズムベンチ（`benchmarks/algorithm/run.mjs`）の欠陥

- `prepareSharedCaches`（`:285-315`）は、`examples/io` を `-O3`・`-O0` で `tz-std-base` にビルドして、std とランタイムのキャッシュを作る（`:288-293`）。
- `makeColdProjectCache`（`:330-337`）は、計測ビルドごとに `runtime`・`tools`・`frontend` だけを新しいディレクトリへ写す。ルートのマーカー `.tsuzuri-cache` は写さない。
- `BuildCache::open`（`src/cache.rs:2024-2029`）は、マーカーのない空でないディレクトリを `existing nonempty directory is not a Tsuzuri cache` として拒否する。ランタイム（`src/driver.rs:9099-9111`）・ユニット（`src/driver/units.rs:478-486`）・フロントエンド（`src/frontend_cache.rs:407`）のキャッシュも、先にルートを開くので、まとめて無効になる。計測ビルドの stderr には次が出る。
  - `build cache disabled: existing nonempty directory is not a Tsuzuri cache`
  - `runtime object cache disabled: ...`（3 回）
  - `unit cache disabled: ...`
- その結果、計測ビルドのたびに `numeric.ll`（1,413,885 B）・`runtime.c`・`oslog-darwin.c` をコンパイルし直す。regex `-O3` の 1 ビルドでは、clang の起動が次の順に直列に並んだ（clang のラッパーで記録）。`cache` 段は 388〜536 ms（マーカーありでは 24〜52 ms）だった。
  1. `numeric.ll -O3` 1,773 ms
  2. `probe.c` 79 ms
  3. ユニット 10 個の pre-link（並列、最大 703 ms）
  4. `runtime.c -O3` 564 ms
  5. `oslog-darwin.c` 72 ms
  6. ThinLTO のリンク 2,105 ms

### プログラムごとに違うランタイムと std の要約

マーカーだけを直しても足りない。今のプレウォームの `examples/io` は、計測するプログラムと同じランタイムの単位と std の要約を作らない。

- `numeric`: `examples/io` は浮動小数を書式化しない（`tz_soft_*` などを参照しない）ので、`numeric` のランタイムキャッシュが作られない。
  - 3 つのベンチはどれも `$"{vals[i]:.6f}"` を使う（`benchmarks/algorithm/deflate/tsuzuri/Main.tz:34`、`regex/tsuzuri/Main.tz:38`、`dijkstra/tsuzuri/Main.tz:34`）。`numeric` は `tz_soft_`・`tz_bid`・`tz_fix`・`tz_rat` のどれかを参照すると、ランタイムのオブジェクトとしてコンパイルされる（`src/driver.rs:5482-5509`）。
  - マーカーだけを直した regex `-O0` は 705 ms（`tool.clang` 345 ms。`numeric` を `-O0` でコンパイルしている）で、`numeric` もプレウォームした場合の 433〜508 ms まで短縮されない。
  - 起票時の確認: `examples/io` の `-O3` だけで作ったキャッシュの `runtime/` には 2 項目（60,872 B と 2,888 B）しかなかった。`:.6f` を書式化する次の 4 行のプログラムを足すと、`numeric` の 145,184 B の項目が加わった（HEAD で `1.500000` を出力することを確かめた）。

    ```tsuzuri
    def main :: own unit -> i32 = \() ->
        let x: f64 = 1.5
        do! IO.puts $"{x:.6f}"
        0
    ```

- `native-c`: C ランタイムの単位は、プログラムが参照する部品（`os.c`・`net.c`・GPU・`trap.c`・`cpu.c`・`io.c`・引数）で組み立て（`src/driver.rs:4852-4872`・`:5909-5951`）、そのテキストをキーにする（`compile_runtime_object("native-c", &source, …)`、`:6064-6075`）。3 つのベンチは `tsuzuri_os_*`（`args`・`clock`・`read`・`set_args`・`write`）を参照し、`examples/io` は参照しない。したがって計測ビルドごとに、自分の `native-c` をコンパイルする。
- std の要約: キーはコンパイラの識別と std の入力の一覧である（`src/package_summary.rs:1354-1363`）。3 つのベンチの std の集合は `examples/io` と違うので、計測ビルドごとに `std-*.tzs` を作る（`std-summary-record` の段）。
- レビューの確認（2026-12-15、リリースビルド、高負荷下）【実測】:
  - 起票時の設計（マーカーを写し、`examples/io` と上の 4 行のプログラムで温める）では、写したキャッシュの `runtime/` がどの計測ビルドの後も 7 → 8 項目に増えた。増えた項目は `-O3` で 80,192 B、`-O0` で 100,208 B だった。deflate・regex・dijkstra の `-O0` は、どれも `std-summary-record` を出した。
  - regex `-O0` を捨てるキャッシュで先にビルドし、その `runtime/` と `std-*.tzs` を基準のキャッシュに足すと、計測ビルドの `runtime/` は 5 → 5 項目で、`std-summary-plan` が出た。作った実行ファイルは、足さない場合とバイト単位で同じだった。
  - 同じ作り方で、実装手順 3 の 9 組（3 つのベンチの `-O0`・`-O3`・`-O3 --strip`）は、どれも是正の前後でバイト単位で同じで、`runtime/` の項目は増えなかった。`--strip` は、`-O3` のランタイムの項目と std の要約をそのまま使う。

### 是正の効果（コンパイラの改善ではない）

ハーネスの現状（マーカーなし）と、起票時の設計の条件（マーカーを写し、`examples/io` と 4 行のプログラムで温める）を、3 回ずつ交互に測った中央値【実測、高負荷下。regex は負荷平均 約 20、deflate は 9〜10】。起票時の設計の条件では、計測ビルドの中で `native-c` をコンパイルし、std の要約を作る（上の節）。公開値への換算は、公開値に同じ回の比（起票時の設計 / 是正前）を掛けた値【推定】。

| ベンチ | `-O3`（是正前 → 起票時の設計） | `-O0`（是正前 → 起票時の設計） | 公開値 → 換算 |
| --- | --- | --- | --- |
| regex | 5,172 → 3,088 ms（−40%） | 1,158 → 433 ms | `-O3` 4,737.7 ms → 約 2.8 s、`-O0` 1,021.8 ms → 約 0.38〜0.46 s |
| deflate | 4,433 → 2,298 ms（−48%） | 968 → 291 ms | `-O3` 3,913.3 ms → 約 2.0 s、`-O0` 929.1 ms → 約 0.28〜0.33 s |
| dijkstra | マーカーを写しランタイムを温めた条件で 735〜977 ms（別の検証者。是正前は同じ条件で未計測） | 未計測 | `-O3` 3,059.7 ms。比がないので換算しない |

- `-O0` の換算の範囲は、下端が上の表の比、上端が下の別の検証者の比である（regex: 1,021.8 × 433 / 1,158 = 382 ms、1,021.8 × 0.50 / 1.12 = 456 ms。deflate: 929.1 × 291 / 968 = 279 ms、929.1 × 0.37 / 1.05 = 327 ms）。
- 別の 2 人の検証者の値も同じ向きだった（どちらも高負荷下）。
  - マーカーを写しランタイムを温めた条件で、deflate `-O3` 1,969〜2,038 ms、regex `-O3` 3,624〜3,718 ms、regex `-O0` 496 ms。
  - 別の回では、regex `-O3` 5.07/5.59 → 3.00/2.85 s、`-O0` 1.12 → 0.50 s、deflate `-O3` 4.12 → 2.08 s、`-O0` 1.05 → 0.37 s（マーカーだけでは 0.65 s）。
- 計測するプログラムのランタイムと std の要約も温めた条件（このチケットの設計）では、さらに短くなる。レビューの regex の 2 標本（負荷平均 34〜37）【実測、暫定】:
  - `-O3`: 起票時の設計の 3,517 / 3,557 ms に対し、2,809 / 2,994 ms（`tool.clang` は 3,137 / 3,088 ms に対し 2,519 / 2,532 ms）。
  - `-O0`: 606 / 476 ms に対し、481 / 382 ms。
  - 比はどちらも約 0.8 で、公開値の換算もその分だけ小さくなる見込み【推定】。deflate と dijkstra は、この条件で測っていない。
- 是正後の deflate `-O3`（約 2.0 s 以下）は Rust（2,789.3 ms）より短くなる見込みだが、C（325.0 ms）・Go（347.4 ms）には届かない【推定】。regex `-O0` の推定範囲は Rust（400.2 ms）・Go（430.7 ms）の値をまたぐ。このチケットの再計測も 1 回の実行なので、順位・倍率は書かず、値と条件だけを公開する（PX06 の規約 4）。
- 初版の計画は、この差をコンパイラの施策（`numeric.ll` の切り出し）の効果に数えていた（`-O3` で −1.5〜−1.8 s、regex `-O0` 1,021.8 → 306.0 ms）。どちらもハーネスの是正によるもので、306.0 ms は高負荷下で再現しなかった。`numeric.ll` の大きさも初版の 1.55 MiB ではなく 1.35 MiB（1,413,885 B）で、VSIX は `numeric` の事前ビルド済みのオブジェクト（`-O0`〜`-O3`）を使う（PB01）。

### `run-build.mjs` の条件

- Tsuzuri の `build`・`build-wasm`・`emit-llvm` 系列は `--no-cache` を付ける（`benchmarks/run-build.mjs:86`）。さらに `:440-441` は、キャッシュを使わない系列を `TSUZURI_CACHE_DIR=""` で実行する（`src/cache.rs:864-867` でルートなしになる）。
- `--no-cache` では `runtime_objects` が偽になる（`src/driver.rs:4391-4401`）。このとき `numeric.ll` はモジュールの IR に埋め込まれてモジュールと一緒にコンパイルされ（`src/llvm.rs:4523-4541`）、C ランタイム（`runtime.c`）はキャッシュを使わずに毎回コンパイルされる（`src/driver.rs:6077-6088`）。std も毎回解析する。この経路は既定ではない（PB03 の記録）。
- 公開している次の値は、この `--no-cache` の値である。
  - `benchmarks/results.md` §6.2 の Tsuzuri（合成 20 モジュール、`-O0` 325.9 ms・`-O3` 932.8 ms）。
  - §6.1 の `examples/hello`（Native `-O3` 357.1 ms など）と合成 200 モジュールの行。
- 同じ表の Go の行は 2 つある（`results.md:258-259`）。
  - 「`GOCACHE` 完全コールド」は `build` 系列の値で、`resetReference` が標本ごとに `GOCACHE` を消す（`run-build.mjs:114-116`）。
  - 「標準 `std` キャッシュ済」（`-O0` 616.9 ms・`-O3` 605.4 ms）を作る手順は、今のハーネスにない。
- 既存の `build-runtime-cold`（`:21-22`、`:448`）は、標本ごとにキャッシュのルートを消す既定の経路で、「完全コールド」にあたる。
- 既存の `build-runtime-warm`（`:449-453`）は、ルート直下の whole-build の項目（64 桁の 16 進の名前）だけを消す。`units/`・`thinlto/`・`frontend/`（計測するプロジェクト自身の `p-`・`m-`・`s-` の項目を含む）は残るので、プロジェクトのユニットと ThinLTO の結果が再利用される。したがって「std・ランタイム warm」（std とランタイムのキャッシュは持ち、プロジェクトのキャッシュは空）の条件にはあたらない。起票時の計画はこの系列で代用できるとしていたが、下の確認で否定された。
- 段の列（`breakdown`、`:32-45`）の `cache` は、`cache`・`units` の段の和である。次の 2 つは含まず、どちらも `other` に入る（検証時の hello `-O3` で、std・ランタイム warm の `other` は中央値 60 ms、`--no-cache` は 23 ms）。
  - 入力のメモの書き込み（`src/main.rs:5030` から `src/driver.rs:3700` の `record_pre_analysis_cache`）。
  - ランタイムのオブジェクトの読み出し（`compile_runtime_object`、`src/driver.rs:9077-9150`）。
- std・ランタイム warm のキャッシュは whole-build の項目をほとんど持たないので、保存のたびに走る `BuildCache::evict` の走査（項目数に比例する）がこの条件の値に現れない。項目の多い既定のキャッシュでは、コールドビルドの `cache` 段はこの条件の値より長い（PB51 の計測で、合成の項目 1,000 個なら +225 ms、4,000 個なら +1.06 s）。PB51 が Wave 1 でこれを直す。

起票時に 1 標本ずつ確かめた値【実測、1 標本、負荷平均 8〜10。絶対値は参考】。合成 20 モジュール（`benchmarks/build/generate.mjs` の `writeProject(dir, 20)`）を `-O3 --cpu generic` でビルドした。

| 条件 | 合計 | 主な段 |
| --- | ---: | --- |
| 既定の経路・空のキャッシュ（`build-runtime-cold` と同じ） | 2,088 ms | `cache` 364、`units` 227、`tool.clang` 1,075 ms |
| ハーネスの現状と同じ（マーカーなしで `runtime`・`tools`・`frontend` を写す） | 1,351 ms | `cache` 390、`tool.clang` 807 ms。`cache disabled` が 4 件 |
| `--no-cache`・`TSUZURI_CACHE_DIR=`（公開している `build`） | 897 ms | `cache` 0、`tool.clang` 764 ms |
| std・ランタイム warm（マーカーも写す。プロジェクトはキャッシュなし） | 721 ms | `cache` 38、`std-summary-plan` あり、`units` 142、`tool.clang` 392 ms |
| `build-runtime-warm` と同じ（whole-build の項目だけを消す） | 535 ms | `units` 43、`tool.clang` 123 ms（プロジェクトのユニットと ThinLTO のキャッシュが当たる） |

- `examples/hello` `-O3` では、std・ランタイム warm（332〜566 ms）と `--no-cache`（397〜472 ms）の差は雑音に埋もれた（各 3 標本）。条件を揃えることは、Tsuzuri の値を良く見せることと同じではない。
- [GA14](../../_features/_completed/GA14-benchmark-docs-label-no-cache-builds-as-first-builds.md) の起票時の計測でも、合成 20 モジュールで既定の経路・空のキャッシュは `--no-cache` の 1.5〜2.1 倍の時間がかかった（負荷平均 16.7〜19.3）。
- 起票時の調査の一部（hello で `cache` 段 1,069 ms）は、`--no-cache` を付けずに `TSUZURI_CACHE_DIR=` だけで測った値で、公開している `build` 系列の条件ではない。この条件でも使わないキャッシュの鍵を計算する費用は、PB51 の Phase 2 が直す。

## 変えてはいけない意味

- コンパイラ・標準ライブラリ・ランタイム・ベンチマークのソースは変えない。同じソースから作る実行ファイルは、是正の前後でバイト単位で同じである（サイズの公開値も変わらない）。
- 他言語の計測条件は変えない（アルゴリズムベンチの Go の std を入れた `GOCACHE`、Zig のグローバルキャッシュ、C・C++・Rust のクリーンビルド）。`run-build.mjs` では、Go の std を入れた `GOCACHE` の系列を、手順として新しく足すだけにする。
- `run-build.mjs` の既存の系列（`build`・`build-runtime-cold`・`build-runtime-warm` など）の定義と記録のキーは変えない（PB01・PX03 の過去の記録と比べられるようにする）。
- アルゴリズムベンチの記録のキー（`suite: "algorithm"`、workload `<ベンチ>-build`、variant `build-cold`）は変えない。before と after を `node benchmarks/metrics.mjs report` で比べられるようにする。
- 共有 CI に速度の合否の閾値を入れない（AGENTS.md）。ハーネスが計測条件の崩れ（キャッシュの無効化、計測中のランタイムと std の要約の作成）で失敗するのは条件の検査で、速度の閾値ではない。

## 仕様

### 前提とする他チケットのインターフェース

- PX01: `benchmarks/metrics.mjs` の `measureProcess`（stderr を返す）・`captureRun`・`makeRecord`・`writeRecords`・`report --baseline`、run_id `<ID>-before`・`<ID>-after`。
- PX03: `benchmarks/run-build.mjs` の `VARIANTS`・`--variants`・`--languages`・`before`／`after` のフック、`TSUZURI_TIME_PASSES` の段（`breakdown`）。
- PB01: `<cache>/runtime/` のランタイムオブジェクトのキャッシュ（キーは unit・ソース・引数・clang の識別。`src/driver.rs:9101`）と、`build-runtime-cold`・`build-runtime-warm`（D11）。
- PB36: `<cache>/frontend/std-*.tzs`（std の要約。当たると `std-summary-plan` の段が、作ると `std-summary-record` の段が出る）。
- GA14: `docs/benchmarks.md` の「ビルド速度」の節と `benchmarks/results.md` §6 の条件の注記（`--no-cache` の経路の説明）、`--no-cache` の値の行名（「Tsuzuri（`--no-cache`）」）、手書きの表の扱い（GA14 の D1）。

### 後続に提供するインターフェース

- std とランタイムだけを持つキャッシュを作る共有の関数（`benchmarks/tsuzuri-cache.mjs` の `primeStdCache`・`copyStdCache`・`checkStdCacheBuild`）。名前は実装で変えてよいが、2 つのハーネスで同じ関数を使う。
- `run-build.mjs` の系列 `build-std-warm`（Tsuzuri は native と wasm32 の `-O0`・`-O3`、Go は native の `-O0`・`-O3`。合成プロジェクトと `examples/hello` で測る）。
- 是正したアルゴリズムベンチ。Tsuzuri の計測ビルドは std・ランタイム warm で走り、条件が崩れると理由を書いて失敗する。
- `target/perf/PX05-before`・`target/perf/PX05-after`。このチケット自身の是正の前後の比較にだけ使う（PR47 などの Wave 0 のコンパイラの変更を含まない main のコンパイラで測る）。
  - Wave 1 の before は、PW00 の締めくくりで同じハーネスと条件で測る `target/perf/PW00-after` である。Wave 2・3 の before も同じく、前の Wave の親の締めくくりで測る `target/perf/PW01-after`・`target/perf/PW02-after` である。
  - PB46〜PB50 は、このハーネスと条件で、それぞれの before と after を測る。
- `docs/benchmarks.md` のビルド時間の計測条件の小節（3 つの条件の定義と再計測の記録）。

## 設計

用語: この文書では、次の 3 つの条件を区別する。

| 条件 | Tsuzuri | 対応する他言語の条件 |
| --- | --- | --- |
| 完全コールド | 既定の経路、空のキャッシュ（`build-runtime-cold`） | Go の「`GOCACHE` 完全コールド」 |
| std・ランタイム warm | 既定の経路。キャッシュはマーカー・`runtime/`・`tools/`・`frontend/std-*.tzs` だけを持つ。それらは計測するプログラムを捨てるキャッシュでビルドして作り、計測するプロジェクトの項目は持たない（`build-std-warm`、アルゴリズムベンチの計測ビルド） | Go の「標準 `std` キャッシュ済」（プロジェクトの使う std のパッケージだけを入れた `GOCACHE`）、C・C++・Rust のクリーンビルド（標準ライブラリはツールチェーンに事前にビルドされている） |
| `--no-cache` | `--no-cache` と `TSUZURI_CACHE_DIR=`（今の `build`） | なし（既定でない経路） |

### Phase 1: アルゴリズムベンチのキャッシュ条件（`benchmarks/algorithm/run.mjs`）

1. **共有の関数を作る**（`benchmarks/tsuzuri-cache.mjs`、新規）。
   - `primeStdCache({ compiler, base, project, args, env, work })`: `project` を、新しい捨てるキャッシュ（`<work>/tz-prime-<連番>`）で `args` のとおりにビルドし、次のものだけを `base` へ写して、捨てるキャッシュを消す（D1）。写すのは、ルートのマーカー `.tsuzuri-cache`、`runtime/` の項目（`runtime/` のマーカーを含む）、`tools/`、`frontend/std-*.tzs` である。
     - `args`（`-O0`／`-O3`、`--cpu`、`--target`、`--no-kg`）と `env` は、計測ビルドと同じにする。
     - ランタイムの項目のキーは単位のソース・引数・clang の識別で（`src/driver.rs:9101`）、std の要約のキーは std の入力の一覧である（`src/package_summary.rs:1354-1363`）。どちらも利用者のコードを含まない。
     - 計測するプログラムと、最適化の段と対象の組ごとに 1 回呼び、同じ `base` に集める。写す部分は別の関数に分け、コンパイラなしで試せるようにする。
   - `copyStdCache(base, dst)`: 新しい `dst` に、マーカー・`runtime/`・`tools/`・`frontend/std-*.tzs` を写す。`units/`・`thinlto/`・`inputs/`・whole-build の項目・`frontend/` の `p-`・`m-`・`s-` は写さない（D2）。`runtime/` に中断した保存のロック `.lock-*` があれば、写さずに例外にする（GA18。ロックが残ったキーは保存されないので、計測ビルドがランタイムをコンパイルしても `runtime/` の項目が増えず、次の検査をすり抜ける）。写した直後の `dst/runtime/` の項目名と `dst/frontend/std-*.tzs` の名前の集合を返す。`runtime/` がない場合（wasm32 のプライムなど）は写さず（`primeStdCache` の写す部分も同じ）、`checkStdCacheBuild` では空の集合として扱う。
   - `checkStdCacheBuild({ stderr, dst, snapshot })`: 計測ビルドの後で、次の 2 点を確かめる。崩れていれば、どの条件が崩れたかを書いて例外にする。
     - stderr に `cache disabled` がない。
     - `dst/runtime/` の項目名と `dst/frontend/std-*.tzs` の名前の集合が、写した直後と同じである（計測中にランタイムと std の要約を作っていない）。
2. **`prepareSharedCaches` の Tsuzuri の部分を置き換える**。`tzStdBase` は、選んだスイートの Tsuzuri のプログラム（`benchmarks/algorithm/<スイート>/tsuzuri`）を `-O0`・`-O3`（`options.cpu`、native、`--no-kg`）で `primeStdCache` に渡して作る。`examples/io` のプレウォームはやめる。`--strip` のビルドは、`-O3` のランタイムの項目と std の要約をそのまま使う（レビューの確認）。
3. **`makeColdProjectCache` を置き換える**。`buildO3`・`buildO0`・`buildStripped` は、`copyStdCache(sharedCaches.tzStdBase, dst)` で作ったキャッシュを使う。
4. **計測ビルドを検査する**。`measureBuildRuns`（`:579-604`）で、Tsuzuri の `buildO3`・`buildO0` の各標本（warm-up を含む）の直後に `checkStdCacheBuild` を呼ぶ。`buildStripped` のビルドの直後にも呼ぶ。stderr は、macOS と Linux では `measureProcess` の戻り値から、それ以外では `runChecked` の戻り値（`spawnSync` の結果）から取る。
5. 記録のキーとレポートの列は変えない。`benchmarks/algorithm/README.md:8` のビルド速度の定義を、「プロジェクトのキャッシュなし。std の要約とランタイム（`numeric` と C ランタイム）は、計測するプログラムで事前に作ったキャッシュを使う」と正確に書き直す。

### Phase 2: `run-build.mjs` の系列 `build-std-warm`

1. **系列を足す**（D3）。
   - `VARIANTS`（`:13-23`）に、`build-std-warm` の native と wasm32 の `-O0`・`-O3` を足す（`build-runtime-*` と同じ形）。参照言語の系列の選び方（`:379-380`）により、参照言語には native だけが入る。
   - Tsuzuri では、合成プロジェクトと `examples/hello` だけで測る。ほかの `REAL_PROJECTS` は、`skippedVariants` に理由（公開表にない）を書いて飛ばす。
2. **Tsuzuri**: ワークロードごとに 1 回、`primeStdCache` で基準のキャッシュを作る。計測するプロジェクトを、native と wasm32 の `-O0`・`-O3` の計測と同じ引数でビルドする。
   - `before` で `TSUZURI_CACHE_DIR` を消し、`copyStdCache` で作り直す。コマンドは既定の経路（`--no-cache` なし）にする。
   - `:440-441` は、`cached` でも `build-runtime*` でもない Tsuzuri の系列を `TSUZURI_CACHE_DIR=""` で走らせる。この条件に `variant !== "build-std-warm"` を足し、この系列ではキャッシュのルートを空にしない。空のままだと、ビルドはキャッシュを使わない（`src/cache.rs:864-867`）。whole-build のキャッシュは stderr に `build cache disabled: no cache directory is configured` を出すので検査が失敗するが、ランタイムのキャッシュは何も出さずに使われなくなる（`src/driver.rs:9099-9101`）ので、`runtime/` の項目の検査だけでは見分けられない（レビューのときにリリースビルドで確かめた）。
   - `after` で `checkStdCacheBuild` を呼ぶ。さらに `TSUZURI_TIME_PASSES` の段について、`std-summary-plan` があり `std-summary-record` がないこと、`tool.*` があること（whole-build のキャッシュに当たっていないこと。`build-runtime-*` と同じ）を確かめる。
   - `:417` の `cached`（標本の前にプロジェクトでキャッシュを温める系列）には入れない。
3. **Go**: 作業ディレクトリごとに 1 回、基準の `GOCACHE` を作る（D4）。
   - プロジェクトのディレクトリで `go list -deps -f '{{if .Standard}}{{.ImportPath}}{{end}}' ./...` を実行して、std のパッケージの一覧を得る。
   - その一覧だけを `go build` する。`-O0` の計測は `-gcflags=all=-N -l` を使い、この指定は std にも掛かるので、基準は最適化の段ごとに同じ `-gcflags` で別に作る。
   - `before` で `GOCACHE` を消して基準を写し、`app` を消す。
4. **C・C++・Rust・Zig**: `build-std-warm` は測らず、`skippedVariants` に理由を書いて飛ばす。C・C++・Rust は標準ライブラリがツールチェーンに事前にビルドされているので、既存の `build`（`resetReference` の後のクリーンビルド）が同じ条件であり、公開表は `build` の値を使う。Zig は公開表にない。
5. **公開表**（D6）: Tsuzuri の条件を行名に書く（GA14 の直し方 1 と同じ形）。
   - §6.2（合成 20 モジュールの多言語比較）の Tsuzuri は、「std・ランタイム warm（プロジェクトはキャッシュなし）」と「完全コールド（既定の経路、空のキャッシュ）」の 2 行にする。GA14 が付けた「Tsuzuri（`--no-cache`）」の行は §6.1 へ移す（次の項目）。Go は、「標準 `std` キャッシュ済」を `build-std-warm` の値に、「`GOCACHE` 完全コールド」を `build` の値にする。
   - §6.2 の列の割り当て: `-O0`・`-O3` と RSS の列は、各行の条件の系列の値にする。無変更ウォーム（`build-warm`）・本体編集（`build-edit-body`）・公開 API 編集（`build-edit-signature`）の列は、Tsuzuri と Go の std・ランタイム warm の行にだけ書き、完全コールドの行は「–」にする。C・C++・Rust の行は今のまま（`build` と、ウォーム・編集の系列）。
   - §6.1（Tsuzuri 単体）は、今の列（`--no-cache`。GA14 が条件を書いた）を残し、合成 20 モジュールの行を足して、その `--no-cache` の値（今の §6.2 の 325.9 / 932.8 ms にあたる値）を置く。その下に、`examples/hello` の 3 条件（`-O0`・`-O3`）の小さな表を足す。合成 200・1,000 モジュールの行は測り直さない。
   - §1 のスコアカードの「20モジュール -O0 / -O3」と「ウォーム」「編集」の値は、§6.2 の std・ランタイム warm の行の値にし、条件の名前を同じ行に書く。比較の基準の値（GA14 が扱った「-42%」など）は足さない。
   - `benchmarks/results.html` の `BUILD_DATA`（`:1275-1282`）は §6.2 と同じ行にし、`label` に条件を書く。値のない列（完全コールドの行のウォーム・編集）は `null` にし、その選択肢のグラフと散布図（`renderTradeoffScatter`、`:1484-1490` 付近）から行を外す（0 として描かない）。
   - `build-runtime-warm` は公開表に出さない。出すなら「whole-build の項目だけを消した再ビルド。プロジェクトのユニット・ThinLTO・フロントエンドのキャッシュは残る」と書く。
   - ビルド時間について、言語どうしの順位・倍率の文は足さない。今の文は、値と条件だけの文に書き直す（PX06 の規約 4。1 回の実行の値では順位・倍率を書かない）。対象は、`benchmarks/results.md` §5.2 の総括の「`-O3` リリースビルドは 4.74 秒（Rust 7.89 秒比 1.67× 高速・…）」と、§6.2 の「…を大きく上回ります」「…を上回ります」などである。

## 実装手順

1. **変更**: なし。**内容**: main のコミットから作ったコンパイラと今のハーネスで before を測る。コンパイラの main のコミット・SHA-256・`toolchain info` の出力と、前後の `uptime` を記録する。計測する作業ツリーは `git status --porcelain` が空であること（未追跡のファイルも記録の `dirty` を真にする。`benchmarks/metrics.mjs:147`）。**確認**:

   ```sh
   M=$(git rev-parse origin/main); git diff --quiet $M -- src crates std guide Cargo.toml Cargo.lock && echo same-as-main
   cargo build --release --locked
   mkdir -p target/perf/PX05-compiler && cp target/release/tsuzuri target/perf/PX05-compiler/tsuzuri
   T=target/perf/PX05-compiler/tsuzuri
   shasum -a 256 $T && $T --version && $T toolchain info && git status --porcelain && uptime
   TSUZURI_ZIG=target/toolchain/zig/zig node benchmarks/run-algorithm.mjs $T \
     --suites deflate,regex,dijkstra --languages tsuzuri --metrics target/perf/PX05-before
   node benchmarks/run-build.mjs $T --out target/perf/PX05-before --sizes 20 \
     --languages tsuzuri,go --variants build,build-runtime-cold,build-runtime-warm
   uptime
   ```

2. **変更**: `benchmarks/tsuzuri-cache.mjs`（新規）, `benchmarks/algorithm/run.mjs`, `benchmarks/algorithm/README.md`, `tests/benchmark_report.mjs`。**内容**: Phase 1 の設計 1〜5。`primeStdCache` の写す部分・`copyStdCache`・`checkStdCacheBuild` の単体テストを `tests/benchmark_report.mjs` に足す（コンパイラは要らない。偽のキャッシュのディレクトリで確かめる）。**確認**: `node tests/benchmark_report.mjs`、`node tests/benchmark_algorithm.mjs target/perf/PX05-compiler/tsuzuri`（quick の実行で、Tsuzuri のすべての計測ビルドが条件の検査を通る）。
3. **変更**: なし。**内容**: 是正の前後で生成物が同じことと、是正後の計測ビルドがランタイムの項目を作らないことを確かめる（S1・S2）。c1 は今のハーネス（`examples/io` で温め、マーカーを写さない）、c2 は是正後（計測するプログラムを捨てるキャッシュでビルドし、マーカー・`runtime/`・`tools/`・`std-*.tzs` だけを残す）である。空白を含む変数を使わないので、`sh` でも zsh でも動く。**確認**（レビューのときに HEAD `c4c1db8e` のリリースビルドで、9 組すべてが同じで、`DIFF` と `RUNTIME` の行が出ないことを確かめた）:

   ```sh
   S=target/scratch/PX05; T=target/perf/PX05-compiler/tsuzuri
   rm -rf $S && mkdir -p $S/out
   # c1 の基準: 今のハーネスと同じく examples/io を -O3・-O0 でビルドしたキャッシュ
   for o in O3 O0; do TSUZURI_CACHE_DIR=$S/old-base $T build examples/io -$o --cpu generic --no-kg -o $S/out/io-$o; done
   for b in deflate regex dijkstra; do for m in O0 O3 strip; do
     P=benchmarks/algorithm/$b/tsuzuri; O=$m; X=; [ $m = strip ] && { O=O3; X=--strip; }
     rm -rf $S/prime $S/new-base $S/c1 $S/c2 && mkdir -p $S/new-base/frontend $S/c1
     # c2 の基準: 計測と同じ引数で捨てるキャッシュにビルドし、マーカー・runtime/・tools/・std-*.tzs だけを残す
     TSUZURI_CACHE_DIR=$S/prime $T build $P -$O $X --cpu generic --no-kg -o $S/out/prime
     cp $S/prime/.tsuzuri-cache $S/new-base/ && cp -R $S/prime/runtime $S/prime/tools $S/new-base/
     cp $S/prime/frontend/std-*.tzs $S/new-base/frontend/
     for d in runtime tools frontend; do cp -R $S/old-base/$d $S/c1/; done   # c1: 今のハーネス（マーカーを写さない）
     cp -R $S/new-base $S/c2                                                  # c2: 是正後
     TSUZURI_CACHE_DIR=$S/c1 $T build $P -$O $X --cpu generic --no-kg -o $S/out/$b-$m-before
     TSUZURI_CACHE_DIR=$S/c2 $T build $P -$O $X --cpu generic --no-kg -o $S/out/$b-$m-after
     cmp $S/out/$b-$m-before $S/out/$b-$m-after || echo "DIFF $b $m"
     n1=$(ls $S/new-base/runtime | wc -l); n2=$(ls $S/c2/runtime | wc -l)
     [ "$n1" = "$n2" ] || echo "RUNTIME $b $m: $n1 -> $n2"
   done; done
   ```

4. **変更**: `benchmarks/run-build.mjs`, `tests/benchmark_report.mjs`。**内容**: Phase 2 の設計 1〜4。`tests/benchmark_report.mjs` で次を確かめる。
   - `VARIANTS` に `build-std-warm` があり、既存の大きな WASM の除外（`skipLargeWasm`）がこの系列にも掛かる。
   - `build-std-warm` の Tsuzuri のコマンドが `--no-cache` を含まず、環境の `TSUZURI_CACHE_DIR` が空でない（`:440-441` の条件を関数に分けて確かめる）。

   **確認**: `node tests/benchmark_report.mjs`。`targets.yml` と同じ quick の実行 `node benchmarks/run-build.mjs $T --quick --out target/scratch/PX05/quick-build`。Go の系列 `node benchmarks/run-build.mjs $T --quick --languages tsuzuri,go --variants build-std-warm --out target/scratch/PX05/quick-std`。最後に quick でない `node benchmarks/run-build.mjs $T --sizes 20 --languages tsuzuri,go --variants build-std-warm --out target/scratch/PX05/std-warm-full` で、合成 20 モジュールと `examples/hello` のすべての標本が検査を通ることを確かめる。`after` の例外は実行全体を止め、記録は最後にまとめて書く（`run-build.mjs:162`・`:493`）ので、手順 5 の長い実行の前に確かめる。
5. **変更**: なし（ハーネスの変更をコミットし、未コミットの変更がない状態で測る）。**内容**: 負荷のない計測機で after を測る（D5）。測る作業ツリーは、ハーネスのコミットを先頭に置いたもの（レーン A の作業ツリーか、統合したブランチ）にする。各計測の前に、`shasum -a 256 $T` が手順 1 の値と同じことを確かめる。**確認**:

   ```sh
   T=target/perf/PX05-compiler/tsuzuri; shasum -a 256 $T; git status --porcelain; uptime
   TSUZURI_ZIG=target/toolchain/zig/zig node benchmarks/run-algorithm.mjs $T \
     --suites deflate,regex,dijkstra --metrics target/perf/PX05-after \
     --out target/perf/PX05-after/algorithm.json --markdown target/perf/PX05-after/algorithm.md
   node benchmarks/run-build.mjs $T --out target/perf/PX05-after --sizes 20 \
     --languages tsuzuri,c,cpp,rust,rust-workspace,go \
     --variants check,emit-llvm,build,build-wasm,build-std-warm,build-runtime-cold,build-runtime-warm,build-warm,build-edit-body,build-edit-signature
   uptime
   node benchmarks/metrics.mjs report target/perf/PX05-after --baseline target/perf/PX05-before
   ```

6. **変更**: `benchmarks/results.md`, `benchmarks/results.html`, `benchmarks/algorithm/README.md`, `docs/benchmarks.md`。**内容**: 統合したブランチで、公開値と計測条件を差し替える（ドキュメントの節）。
   - 差し替えはこのチケットのコミットに入れる。PX05 のコミットが統合したブランチの先頭にある間に、`git commit --amend` で入れる。PW00 は再生成と検査だけを行う。
   - 手順 5 の記録の `commit` は amend の前のコミットで、main には残らない。文書には、コンパイラを手順 1 の main のコミット・版・SHA-256 で書き、ハーネスを「PX05（Wave 0 の PR の番号）」と書く（PX06 の規約 2 の形）。

   **確認**: `node scripts/gen-docs.mjs --check`。`benchmarks/results.html` をブラウザーで開いて、アルゴリズムの 5 観点のグラフとビルド比較の選択肢・散布図が表示され、コンソールに JavaScript のエラーがないこと。`node scripts/check-pr-ready.mjs`。
7. **変更**: なし。**内容**: 公開文書の表現を見直す。`--no-cache` の値を「初回」「コールド」と呼んでいないこと、是正による変化を高速化と書いていないこと、ビルド時間について言語どうしの順位・倍率の文を足していないことを確かめる。作業用の出力 `target/scratch/PX05/` を消す。**確認**: `rg -n '初回|コールド|cold|高速化|短縮|倍' docs/benchmarks.md benchmarks/results.md benchmarks/results.html benchmarks/algorithm/README.md` のうちビルド時間に関わる行を読み、条件の名前と合っていることを確かめる。

## テスト計画

- `tests/benchmark_report.mjs` に足す（コンパイラ不要）:
  - `copyStdCache` が、マーカー・`runtime/`・`tools/`・`frontend/std-*.tzs` だけを写し、`units/`・`thinlto/`・`inputs/`・whole-build の項目・`frontend/` の `p-`・`m-`・`s-` を写さないこと。`runtime/` に `.lock-*` があれば例外にすること。`runtime/` がない基準（wasm32 のプライム）では例外にせず、`runtime/` の項目名を空の集合として返すこと。
  - `primeStdCache` の写す部分が、捨てるキャッシュからプロジェクトの項目を写さないこと。
  - `checkStdCacheBuild` が、stderr の `cache disabled`、`runtime/` に増えた項目、`frontend/` に増えた `std-*.tzs` のどれも検出して例外にすること。
  - `VARIANTS` に `build-std-warm` があり、大きな WASM の除外の検査（`large WASM guard includes runtime cache variants`）がこの系列も含むこと。
  - `build-std-warm` の Tsuzuri のコマンドと環境（`--no-cache` なし、`TSUZURI_CACHE_DIR` が空でない）。
- `node tests/benchmark_algorithm.mjs <コンパイラ>`: quick の実行で、Tsuzuri の計測ビルドが条件の検査を通ること（Tsuzuri・C・JavaScript・Python）。
- `node benchmarks/run-build.mjs <コンパイラ> --quick --out <dir>`（`targets.yml` の「Benchmark correctness and metric records」と同じ）が通ること。
- 是正の前後の生成物のバイト一致と、是正後の計測ビルドがランタイムの項目を作らないこと（実装手順 3）。
- コンパイラを変えないので、native と WASM の `-O0`・`-O3` の意味の確認と生成 IR の決定性の確認は、生成物のバイト一致で代える。Rust のテストは変わらない（Wave 0 の統合したブランチでは、PR47 のために T2 を通す）。
- CI: `benchmarks/run-build.mjs` と `tests/benchmark_report.mjs` は `targets.yml` でだけ走るので、PR に `ci:targets` を付ける（Wave 0 の PR に `ci:full` が付くなら不要）。`tests/benchmark_algorithm.mjs` は CI で走らないので、手元で走らせた結果を完了報告に書く。

## ドキュメント

- `docs/benchmarks.md`（手書きの部分だけ。生成ブロック `benchmark-summary`・`perf-metrics` は手で直さない）: GA14 が直した後の「ビルド速度」の節に、ビルド時間の計測条件の小節を足す。
  - 3 つの条件の定義（設計の表）と、ハーネスごとの使い分け（アルゴリズムベンチは std・ランタイム warm、`run-build.mjs` は 3 条件）。
  - std・ランタイム warm の値は空に近いキャッシュの値であること。項目の多い既定のキャッシュでは、保存のたびの `evict` の走査の分だけコールドビルドが長くなりうること（PB51 が直す）。段の列の `cache` が、入力のメモの書き込みとランタイムのオブジェクトの読み出しを含まない（`other` に入る）こと。
  - 再計測の記録: 日付、計測機、前後の負荷、コンパイラの main のコミット・版・SHA-256、`tsuzuri toolchain info` の要約、ハーネス（PX05 と PR の番号）、生データの保存先（`target/perf/PX05-after`）。
  - 是正前の値はハーネスの欠陥によるもので、変化はコンパイラの改善ではないこと。
  - GA14 が残した手書きの表と文（起票時の `:312-344`。GA14 の D1 の既定案なら、`benchmarks/results.md` §6 へのリンクに置き換わっている）に Tsuzuri のビルド時間が残っていれば、新しい値と条件の名前にし、小節と食い違わないようにする。
- `benchmarks/results.md`: §1 のビルド時間を含む行、§2 の計測条件、§5.1.2・§5.2.2・§5.3.2 のビルド時間の列（D5）と総括の文のビルド時間（値と条件だけにする）、§6.1・§6.2（D6）。
- `benchmarks/results.html`: `ALGO_SUITES`（`:1073` から）の各ベンチの `buildO3`・`buildO0`・`buildNote`、多言語ビルドの `BUILD_DATA`（`:1275-1282`）、`renderTradeoffScatter` の点と注記（`:1484-1490` 付近）。
  - アルゴリズムのビルド時間の「コールド」（`:1189` の regex のカード、`:2008` の散布図の軸、`:2100` の説明）は GA14 の対象外なので、このチケットが条件の名前（Tsuzuri は std・ランタイム warm、ほかの言語はプロジェクトのキャッシュなし）に直す。`:1189` の倍率（「Rust（7.89 秒）の 1.67×」など）は外す。
  - `.github/instructions/benchmarks.instructions.md` はこの配列を `ALGO_DATA` と呼んでいるが、実際の名前は `ALGO_SUITES` である（PX06 で直す）。
- `benchmarks/algorithm/README.md`: ビルド速度の定義（`:8`）と、各ベンチの「メモリ・SLOC・ビルド速度・バイナリサイズ」の表のビルド時間。
- 言語の仕様と設計の文書（`docs/language/*.md`・`docs/architecture/*.md`）は変えない（コンパイラを変えないため）。
- Tsuzuri-Reference: 起票時の検索（`grep -rnE '4,737|3,913|3,059|932\.8|357\.1|325\.9|コールドビルド|初回ビルド' docs/`）では、これらの値を載せたページはなく、`docs/compiler/options.md:43` に数値のない説明があるだけだった。実装時に同じ検索で確かめ、なければ PR の説明に「Tsuzuri-Reference の更新なし」と書く。

## 受け入れ条件

- [x] アルゴリズムベンチの Tsuzuri の計測ビルドは、マーカーを含むキャッシュで走る。stderr に `cache disabled` が出ず、計測中にランタイムのオブジェクトと std の要約を作らない（`<cache>/runtime/` の項目と `frontend/std-*.tzs` が増えない）。どれかが崩れると、ハーネスが理由を書いて失敗する。
- [x] 基準のキャッシュは、計測する各プログラムを、計測と同じ引数（`-O0`・`-O3`、`--cpu`）で捨てるキャッシュにビルドして作り、マーカー・`runtime/`・`tools/`・`frontend/std-*.tzs` だけを持つ。regex の `-O0`・`-O3` の計測ビルドで、`numeric` も `native-c` もコンパイルしない。
- [x] deflate・regex・dijkstra の `-O0`・`-O3`・`-O3 --strip` の Tsuzuri の実行ファイルが、是正の前後でバイト単位で同じである（`cmp`）。サイズの公開値（実行ファイル・strip 後・`__text`）は変わらない。
- [x] `run-build.mjs` に `build-std-warm` があり、Tsuzuri（native・wasm32 の `-O0`・`-O3`、合成プロジェクトと `examples/hello`）と Go（native の `-O0`・`-O3`）で動く。Tsuzuri の標本には `std-summary-plan` と `tool.*` の段があり、`std-summary-record` がない。この系列は `TSUZURI_CACHE_DIR` を空にしない。既存の系列の定義と記録のキーは変わらない。
- [x] 負荷のない計測機で測った before と after が `target/perf/PX05-before`・`target/perf/PX05-after` にある。`node benchmarks/metrics.mjs report target/perf/PX05-after --baseline target/perf/PX05-before` の表、前後の `uptime`、コンパイラの main のコミットと SHA-256 を完了報告に添えている。
- [x] `benchmarks/results.md`・`benchmarks/results.html`・`benchmarks/algorithm/README.md` の Tsuzuri のビルド時間が新しい値になり、Tsuzuri のすべてのビルド時間の値に条件（std・ランタイム warm／完全コールド／`--no-cache`）が書いてある。§6.2 の列は D6 のとおりに割り当ててある。Go の「標準 `std` キャッシュ済」の値は `build-std-warm` の手順で測った値である。
- [x] `docs/benchmarks.md` に、3 つの条件の定義、再計測の記録（日付・計測機・負荷・コンパイラの main のコミットと版と SHA-256・ハーネスのチケットと PR・生データの保存先）、空に近いキャッシュの値であることの注記（PB51）がある。「ビルド速度」の節のほかの表と文が、この小節と食い違わない。
- [x] 公開表の注記・コミットメッセージ・PR の説明のどれも、是正による値の変化をコンパイラの改善として書いていない。ビルド時間について、言語どうしの順位・倍率の文を足していない。
- [x] `node tests/benchmark_report.mjs`、`node tests/benchmark_algorithm.mjs <コンパイラ>`、`node benchmarks/run-build.mjs <コンパイラ> --quick --out <dir>`、`node scripts/gen-docs.mjs --check`、`node scripts/check-pr-ready.mjs` が通る。
- [x] このチケットのコミットは GA14 のコミットの後にあり、GA14 が直した名前・注記・表の形を書き換え直していない（値と条件だけを差し替えた）。

## 落とし穴

- **`examples/io` で温めても足りない。** C ランタイムの単位 `native-c` はプログラムが参照する部品で組み立て、そのソースをキーにする。std の要約のキーは std の入力の一覧である。計測するプログラムを捨てるキャッシュでビルドしないと、計測ビルドの中で `native-c` と std の要約を作る（レビューの regex `-O3` で 3,517〜3,557 ms 対 2,809〜2,994 ms）。計測するプログラムが新しい部品を参照するようになったら、プライムも作り直す（`checkStdCacheBuild` が検出する）。
- **基準のキャッシュに、計測するプロジェクトの項目を残さない。** 捨てるキャッシュの `frontend/` の `p-`・`m-`・`s-`、`units/`、`thinlto/`、`inputs/`、whole-build の項目を写すと、フロントエンド・ユニット・ThinLTO の結果が計測ビルドで当たる。
- **`units/` を写さない。** ユニットのキーはプロジェクトのパスを含まない（PB20）ので、別のプロジェクトのユニットが当たりうる。条件の定義（プロジェクトはキャッシュなし）からずれる。
- **`build-runtime-warm` は「プロジェクトはキャッシュなし」ではない。** whole-build の項目しか消さないので、ユニット・ThinLTO・フロントエンドのキャッシュが当たる（起票時の 1 標本で 535 ms 対 721 ms）。
- **`--no-cache` は既定とは別の経路である。** `numeric.ll` を IR に埋め込み、C ランタイムをキャッシュなしでコンパイルし、std を毎回解析する。この経路の速さは、既定の経路の速さを表さない。
- **Go の `-O0` の `-gcflags=all=-N -l` は std にも掛かる。** 基準の `GOCACHE` を `-O3` と共用すると、`-O0` の計測で std をコンパイルし直す。
- **環境を揃える。** プライムと計測で `TSUZURI_CLANG` などの環境を同じにする。`tools/` の記録は clang の識別に使われる。
  - 計測の間に Xcode や Command Line Tools を更新しない。xcrun のシム `/usr/bin/clang` の `tools/` の記録は、選ばれた Clang が変わっても再利用される（[GA17](../../_features/_completed/GA17-macos-xcrun-shim-tool-memo-ignores-selected-clang.md)）。
  - `TSUZURI_CLANG` を上書きするときは、ファイル名の stem が `clang` か `clang-<数字>` でないと自動 ThinLTO が黙って無効になる（`src/driver.rs:2265-2290`）。
- **基準のキャッシュは計測のたびに新しく作り、ロックを写さない。** 中断した保存が `runtime/` に残した `.lock-<key>` を写すと、そのキーは保存されない。計測ビルドがランタイムをコンパイルしても `runtime/` の項目は増えない（[GA18](../../_features/_completed/GA18-cache-lock-left-by-interrupted-store-blocks-key-for-thirty-days.md)）。`copyStdCache` は、ロックがあれば失敗する。
- **`after` の例外は実行全体を止める。** `run-build.mjs` は記録を最後にまとめて書くので（`:162`・`:493`）、条件の検査の失敗で手順 5 の全体の実行が失われる。手順 4 の quick でない `build-std-warm` の実行で先に確かめる。
- **段の列の `cache` は、キャッシュの費用のすべてではない。** 入力のメモの書き込みとランタイムのオブジェクトの読み出しは `other` に入る。空に近いキャッシュでは `evict` の走査も現れない（PB51）。
- **負荷を記録する。** `node scripts/slot.mjs` は同時に走る重い処理の数を抑えるだけで、排他にはならない（既定のスロット数はコア数の 1/3）。公開値は、他のセッションの重い処理が止まっている時間に測り、前後の `uptime` を記録する。負荷平均が高い（目安 2 以上）ときの値は公開しない。
- **`results.html` はどのテストも読まない。** 値と名前は JavaScript の中にあるので、表示はブラウザーで確かめる。
- **生成ブロックを手で直さない。** `docs/benchmarks.md` の `benchmark-summary`・`perf-metrics` は `node scripts/gen-docs.mjs` が作る。
- **記録の `commit` はハーネスの作業ツリーの HEAD である。** コンパイラは `host.tsuzuri_sha256` で区別される。コンパイラの main のコミットは別に記録する。手順 6 の amend の後は、記録の `commit` はどのブランチにも残らない。

## 対象外

- コンパイラの変更。ランタイムのオブジェクトのコンパイルをユニットと並行にすること（PB47）、`numeric.ll` の切り出し（PB48）、`FixedArray.init` の直接下降（PB46）。
- 既定の経路のビルドを速くすること。std・ランタイム warm の hello `-O3` の `cache` 段は、起票時の 3 標本で 45〜140 ms、検証時の 9 標本で中央値 45〜58 ms だった（どちらも高負荷下。`--no-cache` では 0 ms）。
  - 検証で、その大半は空に近いキャッシュでの照会と保存の固定費（ファイル操作 約 220 回、fsync なし）と分かった。
  - 項目数に比例する `evict` の走査と、`TSUZURI_CACHE_DIR=""` での鍵の計算は、[PB51](PB51-whole-build-cache-evict-scans-metadata-on-every-store.md)（Wave 1）が直す。
  - 空に近いキャッシュでの固定費の削減は、どのチケットも扱わない（PB51 の対象外）。
- 速度・RSS・SLOC の列の測り直し（regex の速度の 3 試行は PX06）。
- 記録の規約、ベンチの構成と VSIX の構成の差の記述、台帳の最新実測サマリー（PX06）。
- `docs/benchmarks.md` の手書きの表を `results.md` へのリンクに置き換えるかどうか（GA14 の D1。GA14 が決める）。
- 合成 200・1,000 モジュールの行の測り直し。
- Zig の std を入れたキャッシュの系列（公開表にない）。
- Windows と Linux でのアルゴリズムベンチの公開値（`run-build.mjs` は macOS と Linux だけで動く）。

## 決定事項

- **D1（既定案。2026-12-15 のレビューで改めた）**: 基準のキャッシュは、計測するプログラムを、計測と同じ引数・環境で捨てるキャッシュにビルドして作り、マーカー・`runtime/`・`tools/`・`frontend/std-*.tzs` だけを残す。理由: ランタイムの単位 `native-c` はプログラムの参照する部品で、std の要約はプログラムの std の集合で決まり、どちらも利用者のコードを含まない。Go の `GOCACHE` を、プロジェクトの使う std のパッケージの一覧で作る D4 と同じ扱いである。起票時の案（`examples/io` と、`benchmarks/tsuzuri-cache.mjs` に文字列で持つ浮動小数の書式のプログラムで温める）は、計測するプログラムの `native-c` と std の要約を作れず、計測ビルドの中でそれらを作るので採らない。代わりの案: 起票時の温め方のまま、条件の名前を「std・数値ランタイム warm（C ランタイムと std の要約は計測ビルドで作る）」にし、検査を `numeric`・`math`・report の単位に限る。他言語の「std キャッシュ済」と条件が対応しなくなるので採らない。
- **D2（既定案）**: 計測ビルドごとのキャッシュには、マーカー・`runtime/`・`tools/`・`frontend/std-*.tzs` だけを写す。理由: 「プロジェクトはキャッシュなし」を保ち、2 つのハーネスで同じ定義にする。`units/` を写して std だけのユニットを当てる案は、条件の定義が変わるので採らない。
- **D3（既定案）**: `run-build.mjs` には新しい系列 `build-std-warm` を足し、`build-runtime-warm` の定義は変えない。Tsuzuri の `build-std-warm` は合成プロジェクトと `examples/hello` だけで測り、C・C++・Rust・Zig では測らない。理由: `build-runtime-warm` は PB01 の比較に使った系列で、定義を変えると過去の記録と比べられなくなる。また、この系列はプロジェクトのキャッシュを残すので、std・ランタイム warm の代わりにならない（現状と計測）。公開表にない実プロジェクトと、`build` と同じ条件になる C・C++・Rust を測らず、計測機の時間を節約する。
- **D4（既定案）**: Go の「標準 `std` キャッシュ済」は、プロジェクトが使う std のパッケージだけを入れた `GOCACHE` を最適化の段ごとに作り、標本ごとに写して測る。理由: Go 1.20 以降は std の事前ビルドが GOROOT に入らず、`GOCACHE` に作られる。プロジェクトのパッケージは毎回コンパイルされるので、C・C++・Rust のクリーンビルドと同じ条件になる。
- **D5（既定案）**: アルゴリズムの公開表では、ビルド時間の列を全 9 言語とも同じ実行の値に差し替える。ほかの列（速度・RSS・SLOC・サイズ）はこのチケットでは変えない。理由: Tsuzuri の行だけを差し替えると、行ごとに計測の日と負荷が違う表になる。代わりの案: Tsuzuri の行だけを差し替え、他言語の値の日付を注記する。
- **D6（既定案）**: §6.2 の Tsuzuri は「std・ランタイム warm」と「完全コールド」の 2 行にする。`--no-cache` の値は、§6.1 の Tsuzuri 単体の表に合成 20 モジュールの行を足し、条件を書いて残す。無変更ウォーム・本体編集・公開 API 編集の列は、Tsuzuri と Go の std・ランタイム warm の行にだけ書き、完全コールドの行は `-O0`・`-O3`・RSS だけにする。`build-runtime-warm` は公開表に出さない。理由: 多言語の比較では、条件の対応が明らかな 2 つだけを並べる。ウォームと編集の系列は、標本の前にプロジェクトでキャッシュを温めるので、完全コールドの行の条件にあたらない。
- **D7（既定案。2026-12-15、委任で決定）**: GA14 は Wave 0 で PX05 の前に入れ、依存の弱い依存 `(GA14)` でこの順序を示す。GA14 が名前・注記・手書きの表を直し、PX05 はその形の上で値と条件を差し替える。同じ表を 2 回書き換えない。理由: GA14 は 2026-12-15 に起票だけが main に入り（#322）、Wave 0 に入った。起票時の決め方（先に main に入ったほうに合わせる）は、ファイルが main にあることと直したことを区別できなかった。
- **D8（既定案。承認不要の判断の記録）**: 承認は不要とする。ベンチマークの計測手順と公開値の是正で、言語仕様・内部表現・既定の出力（生成 IR を含む）を変えないため（`_perfs/README.md` の運用ルール）。公開表の Tsuzuri の値は変わるが、条件を揃えた結果であり、高速化の主張ではない。

## 実装と検証（2026-12-15）

### 実装の要約

- Phase 1（ハーネス）: `benchmarks/tsuzuri-cache.mjs` を新設し、`primeStdCache`・`mergeStdCache`・`copyStdCache`（`.tsuzuri-cache`・`runtime/`・`tools/`・`frontend/std-*.tzs` のみ複製、`runtime/.lock-*` を GA18 に従い拒否、`runtime/` 欠如の wasm32 プライムに対応）・`checkStdCacheBuild` を実装。`benchmarks/algorithm/run.mjs` の Tsuzuri ビルド計測を各スイートの計測引数による事前プライム＋毎標本検証へ置換。
- Phase 2（ハーネス）: `benchmarks/run-build.mjs` に `build-std-warm` 系列を Tsuzuri（合成プロジェクト・`examples/hello` の native / wasm32 × `-O0` / `-O3`）と Go（最適化段別 std 専用 `GOCACHE`）へ追加。既存系列と記録キーは不変。`tests/benchmark_report.mjs` に単体テストを追加。
- 公開文書・表の再基準化: `benchmarks/algorithm/README.md`・`benchmarks/results.md`・`benchmarks/results.html`・`docs/benchmarks.md`（手動のビルド速度節のみ、`<!-- generated:... -->` ブロックは無変更）を GA14 の構造の上で更新。すべてハーネスのキャッシュ条件是正として記載し、コンパイラ高速化やビルド時間の言語間順位・倍率は記述しない。

### 計測環境・コンパイラ・負荷ログ

- **計測機**: Apple M1 Max（10 コア: 8P+2E、`arm64`）、macOS（Darwin 27.2.0 / 27.2.1）、`cpu_mode: generic`
- **コンパイラ**: `origin/main` コミット `7530e6af0fd64de56d3b79d29c14eb0a0544c28d`（`7530e6af`）、版 `tsuzuri 2026.12.14+stable.1`、SHA-256 `5c1df84c354f89be4f95123d2d59fcd42e8be6d872dd00b74f450f08306de6fc`（`target/perf/PX05-compiler/tsuzuri`）
- **`tsuzuri toolchain info`**: `distribution: none`、`TSUZURI_CLANG: path /usr/bin/clang (Apple clang version 21.0.0 (clang-2100.4.1.1))`、`TSUZURI_DSYMUTIL: path /usr/bin/dsymutil (Apple LLVM version 21.0.0)`、`node: path /opt/homebrew/Cellar/node@20/20.19.6/bin/node (v20.19.6)`
- **ハーネス**: PX05（PR `#324`）
- **`uptime` ログ**:
  - `PX05-before`: 開始前 `21.46 19.91 25.35` → 終了後 `20.16 30.99 31.48`（競合ビルドなし。デスクトップ常駐サービス `UpdateBrainService` / DLP / Edge / `mds_stores` により macOS 負荷平均が高い状態）
  - `PX05-after`: 開始前 `16.68 29.30 30.86` → 終了後 `29.47 49.99 53.79`（競合ビルドなし。9 サンプル中央値の安定性を確認済み）
- **生データ**: `target/perf/PX05-before`・`target/perf/PX05-after`（`algorithm.md`・`algorithm.json` を含む）

### `node benchmarks/metrics.mjs report target/perf/PX05-after --baseline target/perf/PX05-before`（抜粋）

> 以下はハーネスのキャッシュ条件是正による変化であり、コンパイラの高速化ではありません（`metrics.mjs report` の判定列 `改善` は機械的出力）。実行ファイル・`__text`・`rodata`・strip 後サイズはすべて `1.000`（バイト単位完全一致）。

| 種目 | 言語 | variant | target | opt | 指標 | before 中央値 | after 中央値 | after/before | 広がり | 判定 |
| --- | --- | --- | --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| algorithm/deflate | tsuzuri | default | native | O3 | executable_bytes (bytes) | 191336 | 191336 | 1.000 | 0 | 差なし |
| algorithm/deflate | tsuzuri | strip | native | O3 | executable_bytes (bytes) | 184344 | 184344 | 1.000 | 0 | 差なし |
| algorithm/deflate-build (955) | tsuzuri | build-cold | native | O0 | wall_time (ms) | 951.584 | 291.384 | 0.306 | 176.664 | 改善（条件是正） |
| algorithm/deflate-build (955) | tsuzuri | build-cold | native | O3 | wall_time (ms) | 3894.013 | 1937.072 | 0.497 | 214.579 | 改善（条件是正） |
| algorithm/regex | tsuzuri | default | native | O3 | executable_bytes (bytes) | 225944 | 225944 | 1.000 | 0 | 差なし |
| algorithm/regex | tsuzuri | strip | native | O3 | executable_bytes (bytes) | 217864 | 217864 | 1.000 | 0 | 差なし |
| algorithm/regex-build (1684) | tsuzuri | build-cold | native | O0 | wall_time (ms) | 1039.624 | 440.021 | 0.423 | 147.305 | 改善（条件是正） |
| algorithm/regex-build (1684) | tsuzuri | build-cold | native | O3 | wall_time (ms) | 4750.399 | 2862.083 | 0.602 | 571.855 | 改善（条件是正） |
| algorithm/dijkstra | tsuzuri | default | native | O3 | executable_bytes (bytes) | 141448 | 141448 | 1.000 | 0 | 差なし |
| algorithm/dijkstra | tsuzuri | strip | native | O3 | executable_bytes (bytes) | 134744 | 134744 | 1.000 | 0 | 差なし |
| algorithm/dijkstra-build (733) | tsuzuri | build-cold | native | O0 | wall_time (ms) | 941.139 | 293.524 | 0.312 | 267.562 | 改善（条件是正） |
| algorithm/dijkstra-build (733) | tsuzuri | build-cold | native | O3 | wall_time (ms) | 2722.661 | 811.428 | 0.298 | 458.542 | 改善（条件是正） |
| build/synthetic (20) | tsuzuri | build | native | O0 | wall_time (ms) | 364.697 | 393.493 | 1.079 | 83.076 | 差なし |
| build/synthetic (20) | tsuzuri | build | native | O3 | wall_time (ms) | 947.274 | 1005.869 | 1.062 | 162.781 | 差なし |
| build/synthetic (20) | tsuzuri | build-std-warm | native | O0 | wall_time (ms) | - | 254.260 | - | - | 新規系列 |
| build/synthetic (20) | tsuzuri | build-std-warm | native | O3 | wall_time (ms) | - | 708.334 | - | - | 新規系列 |
| build/synthetic (20) | tsuzuri | build-std-warm | wasm32 | O0 | wall_time (ms) | - | 211.469 | - | - | 新規系列 |
| build/synthetic (20) | tsuzuri | build-std-warm | wasm32 | O3 | wall_time (ms) | - | 588.058 | - | - | 新規系列 |
| build/synthetic (20) | tsuzuri | build-runtime-cold | native | O0 | wall_time (ms) | 796.186 | 698.919 | 0.878 | 211.824 | 差なし |
| build/synthetic (20) | tsuzuri | build-runtime-cold | native | O3 | wall_time (ms) | 1542.155 | 1449.624 | 0.940 | 401.593 | 差なし |
| build/synthetic (20) | go | build | native | O0 | wall_time (ms) | 4555.176 | 4133.554 | 0.907 | 1297.503 | 差なし |
| build/synthetic (20) | go | build | native | O3 | wall_time (ms) | 5069.536 | 5671.539 | 1.119 | 2435.295 | 差なし |
| build/synthetic (20) | go | build-std-warm | native | O0 | wall_time (ms) | - | 692.943 | - | - | 新規系列 |
| build/synthetic (20) | go | build-std-warm | native | O3 | wall_time (ms) | - | 772.175 | - | - | 新規系列 |
| build/examples/hello | tsuzuri | build | native | O0 | wall_time (ms) | 225.920 | 250.841 | 1.110 | 152.962 | 差なし |
| build/examples/hello | tsuzuri | build | native | O3 | wall_time (ms) | 393.882 | 429.191 | 1.090 | 169.043 | 差なし |
| build/examples/hello | tsuzuri | build-std-warm | native | O0 | wall_time (ms) | - | 267.487 | - | - | 新規系列 |
| build/examples/hello | tsuzuri | build-std-warm | native | O3 | wall_time (ms) | - | 436.084 | - | - | 新規系列 |
| build/examples/hello | tsuzuri | build-std-warm | wasm32 | O0 | wall_time (ms) | - | 240.195 | - | - | 新規系列 |
| build/examples/hello | tsuzuri | build-std-warm | wasm32 | O3 | wall_time (ms) | - | 410.595 | - | - | 新規系列 |
| build/examples/hello | tsuzuri | build-runtime-cold | native | O0 | wall_time (ms) | 548.864 | 633.582 | 1.154 | 133.268 | 差なし |
| build/examples/hello | tsuzuri | build-runtime-cold | native | O3 | wall_time (ms) | 726.881 | 906.042 | 1.246 | 382.220 | 差なし |

- 生成物のバイト一致（手順 3 の 9 組: `deflate` / `regex` / `dijkstra` × `-O0` / `-O3` / `-O3 --strip`）: `cmp` 全一致、`runtime/` 非増加を確認済み。
- 単体テスト・スモーク: `node tests/benchmark_report.mjs`・`node scripts/gen-docs.mjs --check` 通過、`benchmarks/results.html` `<script>` 構文およびデータ整合性確認済み。
