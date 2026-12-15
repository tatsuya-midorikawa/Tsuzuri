# PX06: 性能計測の記録を是正する（main のコミットと生データの記録、ベンチ構成と VSIX 構成の差、`regex_dfa` の順位の再計測、台帳の最新実測サマリー）

| 項目 | 内容 |
| --- | --- |
| ID | PX06 |
| 分類 | 計測基盤（記録の是正） |
| 優先度 | P1（公開値の出所と比較の条件を、読者が確かめられるようにする。計測の基準そのものは PX05 で直す） |
| 規模 | S（文書と公開表の是正と、`regex` の 3 回の試行。コンパイラ・ベンチマークのソース・ハーネスの動作は変えない。ハーネスは `benchmarks/run-apps.mjs` の注記の文字列だけを直す） |
| 依存 | [PX01](PX01-metrics.md), [PX05](PX05-benchmark-cache-conditions-and-build-rebaseline.md) |
| 後続 | [PW00](PW00-wave0-measurement-correction-and-rebaseline.md) |
| 関連 | [PX03](PX03-build-benchmarks.md), [GA14](../../_features/_completed/GA14-benchmark-docs-label-no-cache-builds-as-first-builds.md)（PX05 の前に入る。ビルド時間の名前と注記）, [GA16](../../_features/_completed/GA16-macos-bundled-toolchain-executables-keep-extra-data-page.md)（同梱構成のサイズ。`docs/benchmarks.md` の hello の行に構成を書く）, [GA21](../../_features/_completed/GA21-language-docs-call-lto-full-the-default-despite-auto-thinlto.md)（同梱ツールチェーンの ThinLTO の書き方）, [PR47](PR47-r64-alternating-harmonic-same-machine-ab-and-bisect.md)（計測機の違う値を比べた例）, [PR53](../PR53-closed-world-dyn-devirtualization.md)・[PR54](../PR54-map-set-single-level-chunk-lookup.md)（このチケットが直す古い値と記述を見つけた） |
| 親 | [PW00](PW00-wave0-measurement-correction-and-rebaseline.md) |
| 状態 | done |
| 起票 | 2026-12-14（性能改善計画（改訂 2）の独立検証に基づく起票。HEAD `81f331fe`。2026-12-15 のレビューで記録の規約と VSIX の構成の表を改め、PR53・PR54 から古い公開値の是正を移した。HEAD `c4c1db8e`） |
| 承認 | 不要（計測の記録と文書の是正。言語仕様・内部表現・既定の出力を変えず、生データも書き換えない） |
| 改善する劣位 | 公開している記録を main から再現できない。`benchmarks/results.md` §2 のコンパイラのコミット `59c13af5` と、`docs/benchmarks.md` の基準ラン `8118df0d6f11` は、どちらも main の祖先ではない。ベンチマークの構成（開発ビルド・system clang・Apple ld）が VSIX の構成と 3 点で違うことも書かれていない。`regex_dfa` の C の公開値 3.871 ms は起票時の再計測（2.43〜2.73 ms）と大きく違い、C・C++ だけが DFA の表をマスクも検査もなしで引くことも示されていない。`_perfs/README.md` の「最新実測サマリー」（2026-12-11）は、PR38・PR45・PM15・PM17 より前の値と課題を載せている。`docs/benchmarks.md` の `map_count` の行は `Map`・`Set` を「永続関数型チャンク B-Tree」と誤って書き、`benchmarks/run-apps.mjs` の結果の注記は全言語が同じ「sorted-vector Map/Set」を使うと書く |
| 手本にする既存実装 | PX01 の記録の形式（`run_id`・`commit`・`dirty`・`host.tsuzuri_sha256`）と `node benchmarks/metrics.mjs report --baseline`。構成の表示は `tsuzuri toolchain info`（`src/main.rs:3178` の `toolchain_info`）。測定環境の書き方は `docs/benchmarks.md` の「測定環境（基準ラン `8118df0d6f11`）」 |
| 主な影響ファイル | `docs/benchmarks.md`, `benchmarks/results.md`, `benchmarks/results.html`, `benchmarks/algorithm/README.md`, `benchmarks/run-apps.mjs`, `_perfs/README.md`, `.github/instructions/benchmarks.instructions.md` |
| 計測対象 | `benchmarks/run-algorithm.mjs --suites regex` の 3 回の独立した試行（`regex_prefilter`・`regex_dfa`・`regex_captures` の中央値と 3 種目の幾何平均、全 9 言語）、`benchmarks/metrics.mjs size`（`examples/hello` の native・WASM のサイズ）、`benchmarks/metrics.mjs process`（`examples/hello` のピーク RSS） |

## 実装者向け早見

- 範囲: 公開している記録を 6 点直す。コンパイラ・ベンチマークのソース・ハーネスの動作は変えない。
  1. 記録の規約（コンパイラの main のコミットかソースの識別、版、SHA-256、構成、計測機、負荷、生データの保存先、試行の回数）を `docs/benchmarks.md` に書き、既存の記録の出所を注記する。
  2. ベンチマークの構成と VSIX の構成の違いを表にする。
  3. `regex` を 3 回の独立した試行で測り直し、順位と倍率の主張を試行の幅で見直す。DFA の表のマスクと検査の有無を注記する。
  4. `_perfs/README.md` の「最新実測サマリー」と、`docs/benchmarks.md` の `examples/hello` の値を新しくする。
  5. 再現しないプロファイルの値、出典のない比較値、計測機の違う値の比較を、公開文書とこの起票で作った Wave 0〜3 のチケットが結果として引いていないことを確かめる。
  6. 公開文書の古い値と誤った記述（`docs/benchmarks.md` の `map_count` の行と動的ディスパッチの値、`benchmarks/run-apps.mjs` の注記）を直す。PR53・PR54 の起票で見つけ、Wave 3 の締めくくりからこのチケットへ移した（D9）。
- Wave: Wave 0 の子チケット（親は PW00）。Wave 0 全体を 1 つのバッチトレインの PR（AGENTS.md の G70）にまとめ、子チケットごとに自己完結したコミットを 1 つ作り、最後に PW00 の締めくくりのコミットを置く。Wave 1 の子チケットは PW00 に依存するので、`node scripts/repo-kb.mjs train` は Wave 0 が閉じた後にだけそれらを選ぶ。
- 順序とレーン: GA14 → PX05 → PX06 の順に入れる（PX06 は PX05 に依存する）。`docs/benchmarks.md` と `_perfs/README.md` は G70 の共有ホットスポットなので、並列のレーンでは編集しない。このチケットの編集は、統合したトレインのブランチで PX05 のコミットの後に行い、1 つのコミットにまとめる。
- 最初に読む: ① PX05 が `docs/benchmarks.md` に足したビルド時間の計測条件の小節と、PX05 の記録（コンパイラの main のコミット・SHA-256） ② `benchmarks/results.md` の §2・§5.2・§7.2 ③ `docs/benchmarks.md` の「測定環境」（起票時の `:120-124`）・「スタックとフレームの大きさ」の 4.（`:217-218`）・「性能指標の記録」（`:356-366`） ④ `_perfs/README.md` の「最新実測サマリー」（起票時の `:36-43`）。

## 目的

公開している性能の値が、どのコンパイラ（main のどのコミット）・どの構成・どの条件で測った値かを、文書だけで確かめられるようにする。比較の条件が揃っていない値（DFA の表の引き方の違い、試行の幅を超えない順位、計測機の違う値）には、その旨を書く。Wave 1 以降の子チケットの完了報告と、Wave の親の締めくくりの基準値の記録（`target/perf/PW00-after` など）は、ここで決める記録の規約に従う。

## 着手条件と停止条件

### 着手条件

- PX05 が done で、アルゴリズムベンチのハーネスが是正され、公開表のビルド時間が新しい値になっていること。このチケットの `regex` の試行は是正したハーネスで行い、PX05 の条件の検査（`cache disabled` が出ない、計測中にランタイムと std の要約を作らない）が 3 試行のすべてで通ること。
- GA16 の状態を確かめる。`node scripts/repo-kb.mjs ticket GA16` の状態が `done` か、`_features/_completed/` に GA16 のファイルがあるかで判断する。GA14〜GA19 は 2026-12-15 に起票だけが main に入った（#322）ので、`_features/` にファイルがあることは直したことを意味しない。
  - GA16 は Wave 1 の子チケット（親 PW01。PW00 に依存する）で、`docs/benchmarks.md:217` などの `examples/hello` のサイズに構成を書く（GA16 の進め方 5）。Wave の順序では、このチケットが先に入るので、ふつうは次の項の「`done` でなければ」に当たる（PW00 の落とし穴、PW01 の設計）。
  - GA16 が `done` なら、その書き方に合わせる。`done` でなければ、このチケットが GA16 の進め方 5 と同じ形（「Apple の `ld` でリンクする開発構成」）で書き、GA16 がその行を書き直さなくてよいことを PR の説明に書く。
- 計測するコンパイラは、PX05 が写した `target/perf/PX05-compiler/tsuzuri`（main のコミットから作ったもの）とする。`shasum -a 256` が PX05 の記録と同じことと、そのコミットが `git merge-base --is-ancestor <sha> origin/main` で main の祖先であることを確かめる。
- 計測する作業ツリーは、`git status --porcelain` が空であること（未追跡のファイルも記録の `dirty` を真にする。`benchmarks/metrics.mjs:147`）。

### 停止条件

- **S1**: `regex` の 3 試行の幅が大きく（目安として、同じ言語の試行ごとの中央値が 10% 以上違う）、順位を判断できない場合。値を公開せず、負荷と順序の影響を記録して判断を仰ぐ。
- **S2**: GA16 と同じ行（`docs/benchmarks.md` の `examples/hello` のサイズ）の書き方が食い違う場合。先に入ったほうに合わせ、後のほうで書き直さない。
- **S3**: 公開表のある値について、main のコミットで出所を示せず、測り直す範囲でもない場合。値を消さずに「出所: 測り直していない」と注記し、全体の再計測を PW00 の判断に回す（D1）。

## 現状と計測

起票時の調査（2026-12-14、HEAD `81f331fe`）。時間の値は、複数の計測が重なった高負荷下（負荷平均 9〜44）で、条件を交互に実行して測った。絶対値は暫定である。2026-12-15 のレビューで、記録の規約 2、VSIX の構成の表、古い公開値の範囲を改めた（HEAD `c4c1db8e`。`81f331fe` からは `_features/` だけが変わった）。

### 1. 記録のコミットが main の祖先でない

- `benchmarks/results.md:35` は、コンパイラを「`tsuzuri 2026.12.10`（コミット `59c13af5`・`2026-12-14` Release ビルド、クリーンワークツリー `dirty: false`）」と書く。
  - `git merge-base --is-ancestor 59c13af5 81f331fe` は 1 を返す（main の祖先ではない。merge-base は `979cfb27`）。
  - `59c13af5` はバッチトレイン 23 の rebase 前の合成コミットで、main では `c601456a` に当たる。ただし `c601456a` は、rebase の先の main にあった NL01〜NL03（数値リテラルのサフィックス）を含むので、コンパイラのソース（`src/`・`crates/`・`std/`・`Cargo.*`）の 25 ファイルが違う（コンパイラに埋め込まれる `guide/` を含めると 27 ファイル）。`59c13af5` と同じコンパイラのソースを持つ main のコミットはない。
  - この記述は `c601456a` で入った。
- `docs/benchmarks.md:120` の「測定環境（基準ラン `8118df0d6f11`）」と、生成ブロック `perf-metrics` が表示する commit（`docs/benchmarks-data/metrics.json` の記録）も、main の祖先ではない。
  - `8118df0d6f11` は #293 のブランチのコミットで、main では squash 後の `c57d7f8a` に当たる。`src/`・`crates/`・`std/`・`guide/`・`Cargo.*` は同じである。
- 原因は同じで、PR やトレインのブランチで測った後に squash・rebase でマージすると、記録したコミットが main から消える。ただし、ソースの木の識別（`git rev-parse <コミット>:src` など）は squash・rebase の後も変わらない（`8118df0d6f11` と `c57d7f8a` で同じ）。
- PX01 の記録の `commit` は、ハーネスを動かした作業ツリーの HEAD である（`benchmarks/metrics.mjs` の `captureRun`）。コンパイラは `host.tsuzuri_sha256` で区別されるだけで、コンパイラのコミットは記録に残らない。
- `docs/benchmarks.md:124` は、基準ランの負荷条件を「`node scripts/slot.mjs` によるスロット排他制御下で計測（ロードアベレージ 7〜15）」と書く。`slot.mjs` は同時に走る重い処理の数を抑えるだけで、排他にはならない（既定のスロット数はコア数の 1/3、最低 2。`scripts/slot.mjs:1-4`・`:16`）。
- 版の記述も節によって違う。
  - `benchmarks/results.md` §2 は比較のツールチェーンを Node.js `v24.21.0` と書くが、アルゴリズムベンチの JavaScript は、ハーネスを動かした Node（`process.execPath`、`benchmarks/algorithm/run.mjs:253`）で走る。`benchmarks/algorithm/README.md:60`・`:119`・`:178` は `v20.19.6` と書いている。
  - `benchmarks/results.md:150`（deflate の表の「JavaScript（Node.js v24）」）と `benchmarks/results.html:729`（比較言語の「Node.js `v24.21.0`」）も、アルゴリズムベンチについては README と食い違う。
  - §10 のアルゴリズムベンチのコマンド（`benchmarks/results.md:371`）は、ほかのスイートの行と違って `npx --package=node@24` を使わない。起票時の手元の `node --version` も `v20.19.6` だった。
- `.github/instructions/benchmarks.instructions.md:15` は、`benchmarks/results.html` のアルゴリズムの配列を `ALGO_DATA` と呼ぶが、実際の名前は `ALGO_SUITES`（`benchmarks/results.html:1073`）である。

### 2. ベンチマークの構成と VSIX の構成の違いが書かれていない

公開値は、`distribution: none` のリリースバイナリ、`/usr/bin/clang`（Apple clang 21.0.0）、Apple の `ld` で測ったと推定される。公開値の記録（`benchmarks/results.md:37`、`docs/benchmarks.md:122`）は Apple Clang 21.0.0 の版だけを書き、`distribution` とリンカーを書いていない。推定は、この記録と起票時の `target/release/tsuzuri toolchain info`（`distribution: none`、`/usr/bin/clang`）による。VSIX の利用者の構成は、次の 3 点が違う。

| 項目 | ベンチマークの構成（公開値） | VSIX の構成 |
| --- | --- | --- |
| ランタイム（`numeric`・`math`・C ランタイム） | ソースからコンパイルし、`<cache>/runtime/` に保存する | `numeric`・`math` は `-O0`〜`-O3` の事前ビルド済みオブジェクトを使う。C ランタイムの事前ビルドは、`cpu.c`・`io.c` だけでできた単位（`TZ_REPORT_OSLOG`・`TZ_NO_BLOCKING_HOOKS` の変種を含む）と report-darwin にだけある。`os.c`・`net.c`・GPU・引数・tzroutine の部品を含むプログラム（アルゴリズム 3 種を含む）は、VSIX でもソースからコンパイルしてキャッシュに置く。`-Os`・`-Oz` の事前ビルドはない（`scripts/toolchain/runtime.mjs:65-107`）。事前ビルドを使うのは、同梱の clang と配布物のルートがあり、`TSUZURI_ZIG`・`TSUZURI_LLVM_CLANG` がなく、引数が一致する（`--cpu generic`）ときだけである（`src/runtime_cache.rs:302-325`） |
| 自動 ThinLTO（`-O2`・`-O3`、剪定後の IR が 192 KiB 以上） | 有効（PB43） | 無効。同梱の clang では `is_llvm_clang_tool` が偽を返す（`src/driver.rs:2265-2269`）ので、自動では ThinLTO を選ばない。`--lto thin` を明示すれば ThinLTO で動く（`auto_thinlto` は `--lto` を明示しないときだけ働く。`src/driver.rs:5517-5535`。GA21） |
| macOS のリンカー | Apple `ld`（chained fixups。`__data` が空なら `__DATA` のファイルページはない） | zig の Mach-O リンカー（`__la_symbol_ptr` と `__data` の `dyld_private` のため `__DATA` を 1 ページ（16 KiB）持つ）。`examples/hello` `-O3` は 34,776 B に対し 51,368 B（GA16 の計測） |

- したがって、公開しているビルド時間とサイズは、VSIX の利用者が見る値とは別物である。自動 ThinLTO に関わる施策は主に system clang の構成に効き、`__DATA` のページを減らす施策は macOS の同梱構成では GA16 が直るまで効かない。
- 同梱ツールチェーンで自動 ThinLTO を有効にすることは、この計画のどのチケットも扱わない（PW03 の対象外）。変える場合は、PB43 が同梱ツールチェーンを外した理由を確かめてから、要承認の別のチケットとして起票する。
- 構成によらず、ランタイムのオブジェクトを使わない経路では、`numeric.ll` 全体をモジュールに埋め込む（`src/llvm.rs:4523-4541`）。その経路は、`--no-cache`、`-g`、`--trap-info`（`run` の既定。`src/main.rs:2022-2025`）、`--trap-mode return`、`Domain.run` を使うプログラム、`--wasm-feature threads`、スタック検査を入れる wasm32 のビルド、native の実行ファイルと wasm32 の `.wasm` 以外の出力である（`src/driver.rs:4391-4401`）。

### 3. `regex_dfa` の順位が不安定で、同じ仕事の比較になっていない

- 公開値（`benchmarks/results.md` §5.2.1）: C++ 2.372 ms、Zig 2.852 ms、Tsuzuri 3.081 ms、Rust 3.132 ms、Go 3.759 ms、C 3.871 ms。
- §5.2.1 と `ALGO_SUITES`（`benchmarks/results.html:1193-1201`）は、種目ごとの中央値のほかに、MiB/s、3 種目の幾何平均（`gmMs`）、「対 Tsuzuri 倍率」の列も公開している（`benchmarks/results.md:173-185`）。
- 起票時の再計測（同じコーパス、リリースビルド `2026.12.14+stable.1`、7 往復の交互実行、高負荷下）では、C が 2.43〜2.73 ms で C++（2.44〜2.47 ms）と同じ水準になり、公開値から大きく変わった。Tsuzuri は 3.15〜3.30 ms だった。参考として、C++ にマスクを足すと 2.70〜2.83 ms になった。
- DFA の遷移表の引き方は、言語によって違う（HEAD のソースで確かめた）。

| 実装 | 表の引き方 | 根拠 |
| --- | --- | --- |
| C | `trans[state \| text[p]]`（マスクなし、境界検査なし） | `benchmarks/algorithm/regex/c/regex_engine.c:1728`（`:1674` も同じ） |
| C++ | 同上 | `benchmarks/algorithm/regex/cpp/regex_engine.cpp:1314`（`:1140` も同じ） |
| Rust | `[(state \| b) & DFA_MASK]` | `benchmarks/algorithm/regex/rust/regex_engine.rs:1492` |
| Zig | 同上 | `benchmarks/algorithm/regex/zig/regex_engine.zig:1491` |
| Go | `[(state\|int(b))&dfaMask]` | `benchmarks/algorithm/regex/go/regex_engine.go:1754` |
| C# | `[(state \| b) & DfaMask]` | `benchmarks/algorithm/regex/csharp/RegexEngine.cs:1361` |
| JavaScript | `[(state \| b) & DFA_MASK]` | `benchmarks/algorithm/regex/javascript/regex_engine.mjs:1034` |
| Python | 同上 | `benchmarks/algorithm/regex/python/regex_engine.py:953` |
| Tsuzuri | `[(state \| b) & DFA_MASK]`（`DFA_MASK` は 65535） | `benchmarks/algorithm/regex/tsuzuri/RegexEngine.tz:1459` |

- `benchmarks/results.md` の §1（「Prefilter全言語1位」）と §5.2 の総括（「全 9 言語中 第 1 位」、「C の 1.14×」など）は、単一の実行の値に基づく順位と倍率である。

### 4. 台帳と文書の古い値

- `_perfs/README.md:36` の見出しは「最新実測サマリー（v2026.12.10、2026-12-11）」である。
  - `:40` は実アプリの残課題に「永続 `Map` の更新コスト」を挙げる。これは PR38（in-place のチャンク操作と単一探索の更新）・PR45（分岐のない二分探索と単一探索の `Map.change`）より前の記述である。`benchmarks/results.md` の `map_count` は 4.55 ms（Rust 3.52 ms）で、更新はすでに in-place である。
  - `:41` は `examples/hello` を `-O3` 50,648 B（`__text` 3,020 B、RSS 1.66 MiB）、WASM `-Oz` 4,407 B とする。これは PM15（compact 文字列と小さい確保のアロケータの既定化）・PM17（`__DATA` のページの除去）より前の値である。`benchmarks/results.md` §7.2 は 34,776 B（`__text` 9,552 B、RSS 1.75 MiB）、WASM `-Oz` 6,651 B とする。
  - `:40` の 38 種目の数（相対性能 1.000 が 17、0.990 以上が 29、0.974 以上が 35）と `:42` のビルドの値（hello の無変更ウォーム 33.9 ms など）も、`benchmarks/results.md` §1・§6 の新しい値と合わない。
- `docs/benchmarks.md` の「スタックとフレームの大きさ」の 4. の `examples/hello` の 2 項目（起票時の `:217-218`）も古い値を載せ、どの構成の値かを書いていない。
  - 古いのは、基準ランの値（`-O3` 50,648 B、`__text` 3,020 B など）、ピーク RSS 1.66 MiB、WASM の `-O0`/`-O3`/`-Os`/`-Oz` 9,220/7,262/4,716/4,407 B である。`:217` には PM17 の後の 34,792 B もある。
  - `benchmarks/results.md` §7.2 は、34,776 B、RSS 1.75 MiB、WASM 16,104/8,146/7,223/6,651 B とする。

### 5. 再現しない値・出典のない値・計測機の違う値の比較

- 初版の計画は、regex の支配ユニット（`u00005`、`.ll` 535,434 B、bitcode 485,440 B）の `clang -O3 -ftime-trace` の値として、`FixedArray.init` の OptFunction 700.5 ms、AArch64 の ISel 846.6 ms、Greedy RA 264.6 ms を挙げた。
  - HEAD では再現しなかった。`clang -O3 -c u00005.ll -ftime-trace -ftime-trace-granularity=0` と `-ftime-report` では、OptFunction の合計 1,005〜1,089 ms のうちラッパー 5 個は 377〜390 ms、ISel 455 ms、Greedy RA 310 ms、スケジューラ 240 ms、ユニット全体 1.92 s だった（高負荷下）。
- 「hello の C のビルドは約 40 ms」という比較値にも出典がない。`benchmarks/results.md` §6.1 の hello の行（Native `-O3` 357.1 ms）には C の比較値がない。
- D16 完了時の `rational_mixed_accum`（`r64` の交互調和累積）の記録 20.204 ms は、Windows x86-64（AMD Ryzen AI 7 PRO 350、Clang 22.1.8）の値である（`git show 22578530:docs/benchmarks.md` の 6056〜6067 行）。Apple M1 Max の公開値 31.284 ms（`benchmarks/results.md` §8.2）や起票時の再計測 31.65 ms とは、計測機が違う。初版の計画はこの差を退行として扱った。同じ計測機での比較は PR47 が行う。記録の規約には、計測機の違う値どうしを比べない規則がない。
- 初版のプロファイルの値と hello の C の値は、起票時のリポジトリの文書には入っていない（`git grep` で確認）。ただし、この起票で作った Wave 0〜3 のチケットは同じ計画から書かれているので、引いていないかを確かめる必要がある。

### 6. 公開文書の古い値と誤った記述（PR53・PR54 の起票時に見つけた）

- `docs/benchmarks.md:189`（「実アプリ型の比較」の表の `map_count` の行）:
  - 「分析・構造条件」の列が、Tsuzuri の `Map`・`Set` を「永続関数型チャンク B-Tree（C12 `Map` / `Set`）」と書く。実際の `Map`・`Set` は、一意に所有され構造を共有しない、チャンクに分けたソート済みの配列である（`std/Map.tz:6`。1 チャンクは 1〜512 項目。1,024 キーの `Map` は 3 チャンクで、探索はチャンクの末尾キーとチャンクの中の 2 段になる。PR54 の「現状と計測」）。
  - 比べる 5 言語の実装は、どれも平坦なソート済みの配列と二分探索である（`benchmarks/apps/reference.rs:85-120`、`reference.c:176-237`、`reference.cpp:211-240`、`reference.go:117-153`、`reference.zig:138-171`）。
  - Tsuzuri の 12.743 ms は、この行を最後に書いた #293（`c57d7f8a`、2026-12-11）の値で、PR38（2026-12-12）・PR45（2026-12-14）より前である。`benchmarks/results.md:121`（§4）は 4.55 ms（Rust 3.52 ms）とする。
- `docs/benchmarks.md:274`（「高精度数値型・動的ディスパッチ・線形代数・FFT・GPU」の「動的ディスパッチ」の項目）: `generic` 2.352 ms・`union` 4.011 ms・`dyn Shape` 16.207 ms は、この行を最後に書いた #292（`3fe7d852`、2026-12-11）の値である。`benchmarks/results.md:327`（§8.2）の 2.292 / 3.945 / 15.682 ms と違い、どちらの値かを書いていない。
- `benchmarks/run-apps.mjs:358`（結果の JSON の `note`）: 「sorted-vector Map/Set, stable bottom-up merge and CSR in every language」と書き、Tsuzuri だけがチャンクに分けた配列であることを示さない。この文字列を読むテストとスクリプトはない（`rg -n 'sorted-vector' tests benchmarks scripts docs` は `:358` だけを見つける）。

## 変えてはいけない意味

- 生データ（`target/perf/*`、`docs/benchmarks-data/*.json`）の値と `commit` は書き換えない。出所は文書の注記で示す。
- ベンチマークのソース（9 言語の `regex` の実装を含む）とコンパイラは変えない。DFA の表の引き方の違いは、直さずに注記する（D4）。
- ハーネスの動作と記録のキーは変えない。`benchmarks/run-apps.mjs` は、結果の JSON の `note` の文字列だけを直す。
- 生成ブロック（`docs/benchmarks.md` の `benchmark-summary`・`perf-metrics`）は手で直さない。
- 共有 CI に速度の合否の閾値を入れない（AGENTS.md）。

## 仕様

### 前提とする他チケットのインターフェース

- PX01: 記録の形式、`readRecords`、`node benchmarks/metrics.mjs report <dir> --baseline <dir>`。
- PX05: 是正したアルゴリズムベンチのハーネス（`checkStdCacheBuild` の検査を含む）、再基準化したビルド時間、`docs/benchmarks.md` のビルド時間の計測条件の小節、計測に使ったコンパイラ（`target/perf/PX05-compiler/tsuzuri` と、その main のコミット・SHA-256）。
- GA14: `docs/benchmarks.md` の「ビルド速度」の節と `benchmarks/results.md` §6 の名前と注記（PX05 の前に入る）。

### 後続に提供するインターフェース

- `docs/benchmarks.md` の記録の規約。PW00〜PW03 の締めくくり（Wave ごとの after。Wave 1 の before になる `target/perf/PW00-after` など）と、Wave 1〜3 の子チケットの完了報告がこれに従う。
- ベンチマークの構成と VSIX の構成の違いの表。Wave 1〜3 の子チケットは、効果が VSIX の利用者に届くかを書くときにこれを引く。例: `__data` の全廃の効果は、macOS の同梱構成では GA16 が直るまで届かない。ランタイムのオブジェクトのコンパイルを重ねる効果は、`os.c` などを含むプログラムでは VSIX にも届く。
- `regex` の 3 試行の値（`target/perf/PX06-regex-t1`〜`t3`）。PB46 が `regex_dfa`・`regex_captures` を比べるときの参照に使う（PB46 自身の before は別に測る）。

## 設計

### 1. 記録の規約と既存の記録の出所

- `docs/benchmarks.md` の「性能指標の記録」（起票時の `:356` の節。生成ブロックの前）に、記録の規約を足す。
  1. 公開する値には、計測したコンパイラ（規約 2）、版（`tsuzuri --version`）、SHA-256、`tsuzuri toolchain info` の要約（`distribution` と `TSUZURI_CLANG`）、計測機（CPU・OS）、日付、前後の負荷（`uptime`）、生データの保存先（`target/perf/<run_id>`）、試行の回数を添える。
  2. PR やトレインのブランチのコミットは squash・rebase で main から消えるので、その SHA だけを書かない。
     - main のコミットから作ったコンパイラで測った値は、そのコミットを書く（`git merge-base --is-ancestor <sha> origin/main` が成功するもの）。
     - トレインの中で、子チケットの変更を含むコンパイラで測った値（Wave の親の締めくくりの after など）は、squash・rebase で変わらないソースの識別と PR の番号を書く。識別は `git rev-parse HEAD:src HEAD:crates HEAD:std HEAD:guide HEAD:Cargo.toml HEAD:Cargo.lock` の 6 つの値である（`guide/` はコンパイラに埋め込まれる。`src/guide.rs`）。マージの後に同じ識別を持つ main のコミットが分かれば、次にその節を更新するチケットが書き足す。
     - ハーネスを変えたトレインの中で測った値は、ハーネスを変えたチケットの ID と PR の番号を書く（PX05 の記録がこの例）。
  3. PX01 の記録の `commit` はハーネスを動かした作業ツリーの HEAD で、コンパイラは `host.tsuzuri_sha256` で区別する。コンパイラは、規約 2 のとおり別に書く。
  4. 言語どうしの順位や倍率（表の倍率の列を含む）は、独立した 3 回の試行の幅（試行ごとの中央値の最小〜最大）が重ならないときだけ書く。重なるときは「同等」と書く。この規約は、このチケット以降に書く順位・倍率に当てる。それより前の記述は消さず、この節と `benchmarks/results.md` §2 に「規約 4 より前の順位・倍率は、独立 3 試行の幅で確かめていない」と 1 回書く（D1 と同じ扱い）。
  5. プロファイルの値（`TSUZURI_TIME_PASSES`、`clang -ftime-trace`・`-ftime-report`）は、入力（ユニットのファイルなど）とコマンドとともに書き、手元で再現しない値は引かない。
  6. 他言語の比較値は、同じ計測器と同じ標本数で測った値だけを使う。出典のない値は書かない。
  7. 同じ仕事でない比較（安全検査の有無、アルゴリズムやデータ構造の違い）は、表の注記に書く。
  8. 前後の比較（版の間の比較を含む）は、同じ計測機・OS・構成の値どうしで行う。計測機の違う値を並べるときは計測機を書き、差を退行や改善と呼ばない。例: D16 完了時の `rational_mixed_accum` 20.204 ms（Windows x86-64）と、Apple M1 Max の 31.284 ms は比べられない（同じ計測機での比較は PR47 が行う）。
- 既存の記録には出所を注記する（D1）。
  - `benchmarks/results.md` §2: このチケットと PX05 で測り直した節は、規約 2 のとおりに、コンパイラ（main のコミット）・版・ハーネス（PX05・PX06 と PR の番号）を書く。測り直していない節は、「`59c13af5`（バッチトレイン 23 の rebase 前のコミット。main の祖先ではなく、同じコンパイラのソースを持つ main のコミットはない）で測った値」と書く。
  - `docs/benchmarks.md` の「測定環境」と、`perf-metrics` の生成ブロックの前: 「`8118df0d6f11` は #293 のブランチのコミットで、main では `c57d7f8a`（コンパイラのソースは同じ）」と書く。生データの `commit` は変えない。同じ節の負荷条件（起票時の `:124`）の「スロット排他制御下」は、「`node scripts/slot.mjs` で同時に走る重い処理の数を抑えた状態（排他ではない）」に直す。
  - `docs/benchmarks.md:9` の「本ドキュメントの数値は…再実測した記録です」の後に、手書きの値はその行を書いた時点の値で、`benchmarks/results.md` のほうが新しいことがあると書く（項目ごとの出所は、その項目に書く。設計 6）。
  - 各ツールチェーンの版は節ごとに書く。アルゴリズムベンチの Node.js の版は `benchmarks/algorithm/README.md` の「環境」（`v20.19.6`）に合わせる。
    - `benchmarks/results.md` §2 に「アルゴリズムベンチの JavaScript は `v20.19.6`（ハーネスを動かした `node`）」と書き足す。
    - `benchmarks/results.md:150` の「Node.js v24」を同じ版に直す。
    - `benchmarks/results.html:729` の比較言語の行に、アルゴリズムベンチの JavaScript の版を書き足す（ほかのスイートは `npx --package=node@24` で走るので、`v24.21.0` はそのまま）。
- `.github/instructions/benchmarks.instructions.md` に、規約 1・2 を指す 1 行を足し、`ALGO_DATA` を `ALGO_SUITES` に直す。

### 2. ベンチマークの構成と VSIX の構成の違い

- 「現状と計測」の 2 の表と、その下の 3 点（公開値は VSIX の利用者の値ではないこと、同梱ツールチェーンの自動 ThinLTO を扱うチケットがないこと、埋め込みランタイムの経路）を、`docs/benchmarks.md` の冒頭の計測条件（「表の読み方」の後）に足す。同梱構成のサイズの値（GA16 の 51,368 B）は写さない（D7）。
- `benchmarks/results.md` §2 には、「構成」の行（`distribution: none`、`/usr/bin/clang`、Apple ld）と、この節へのリンクを足す。
- VSIX の構成の列（値）は足さない（D2）。同梱構成のサイズの値は、GA16 が `docs/architecture/02-build-cache-and-platform.md` にだけ書く。

### 3. `regex` の 3 試行と、DFA の表の引き方の注記

- PX05 で是正したハーネスで、`regex` を 3 回、別々に実行する（D3）。試行ごとに言語の順序を変える（ハーネスは `--languages` の順に測る。`benchmarks/algorithm/run.mjs:835`）。各試行の前後の `uptime` を記録する。
- 言語と種目ごとに、試行ごとの中央値の中央値を公開値にし、最小〜最大を幅として示す。
- 3 種目の幾何平均は試行ごとに求め、その中央値と最小〜最大を書く。MiB/s は中央値の中央値から求める（コーパスは 1 MiB なので 1,000 / ms）。「対 Tsuzuri 倍率」の列は、試行ごとの比の中央値と幅で書く。
- 順位と倍率（倍率の列を含む）は規約 4 で判断する。幅が重なれば「同等」と書く。
- `benchmarks/results.md` §5.2.1 の表の下、`benchmarks/algorithm/README.md` の regex の速度の表の下、`benchmarks/results.html` の regex の説明に、「現状と計測」の 3 の表を要約した注記を置く。「C・C++ はマスクも境界検査もなしで表を引き、ほかの 7 実装は `& DFA_MASK` でマスクする。`regex_dfa` は同じ仕事ではない」。境界検査の有無を言語ごとに書く場合は、各言語の最適化後の機械語で確かめてから書く。
- §1 の regex の行と §5.2 の総括の順位・倍率の文を、規約 4 に合わせて書き直す。

### 4. 台帳の最新実測サマリーと hello の値

- `_perfs/README.md` の「最新実測サマリー」を書き直す（D6）。
  - 見出しに版・日付・main のコミットを書く。
  - 項目は短くし、数値は `benchmarks/results.md` の節へのリンクとともに示す。残す数値には出所（節と main のコミット）を書く。
  - 完了したチケットと矛盾する課題（永続 `Map` の更新コスト）は消す。`map_count` の残りの差を書くなら、Map のチャンク探索が 2 段であることを原因の候補として書く（Wave 3 の PR54 の候補で、まだ実装していない）。
  - hello の値は構成を書く（Apple ld の開発構成。同梱構成の値は GA16 に従う）。ビルド時間は PX05 の条件の名前とともに書く。
- `docs/benchmarks.md` の「スタックとフレームの大きさ」の 4. の `examples/hello` の 2 項目（起票時の `:217-218`）を、測り直した開発構成の値にし、構成を書く（D7）。サイズは `benchmarks/metrics.mjs size` で、ピーク RSS は `benchmarks/metrics.mjs process`（既定で `examples/hello` を測る。`benchmarks/metrics.mjs:583-587`）で測る。`benchmarks/results.md` §7.2 は、値が変わらなければ出所の注記だけを直す。

### 5. 再現しない値・出典のない値・計測機の違う値の比較の確認

- 公開文書とこの起票で作ったチケットを検索し、次の値を結果として引いていないことを確かめる。引いていれば、HEAD で再現した値（「現状と計測」の 5）とコマンドに置き換えるか、消す。訂正の記録として触れている行（このチケット、PX05、PB46、PR47 など）はそのままでよい。
  - 初版のプロファイルの値（700.5・846.6・264.6 ms）。
  - 高負荷下で再現しなかった regex `-O0` の 306.0 ms。
  - 出典のない比較値（hello の C の約 40 ms）。
  - D16 の 20.204 ms を、計測機を書かずに今の値と比べ、退行として扱う文（規約 8）。
- hello の C のビルド時間は、比較に使わないので測らない（D5）。

### 6. 公開文書の古い値と誤った記述

方針は D9（値は書き換えずに出所を書き、誤った記述だけを直す）。

- `docs/benchmarks.md` の `map_count` の行（起票時の `:189`）:
  - 「分析・構造条件」の列を、「Tsuzuri はチャンクに分けたソート済みの配列（C12 の `Map`・`Set`）、ほかの言語は平坦なソート済みの配列。RSS は Go の約 1/2.4」に直す。
  - 値は書き換えない（同じ表のほかの行と同じ時点の値なので）。表の下に「`map_count` の Tsuzuri の値は PR38・PR45 より前の値。最新の値は `benchmarks/results.md` §4」と書く。
- `docs/benchmarks.md` の動的ディスパッチの項目（起票時の `:274`）: 値は書き換えず、「#292 の計測の値。最新の値は `benchmarks/results.md` §8.2」と出所を書く。
- `benchmarks/run-apps.mjs` の `note`（起票時の `:358`）: 「sorted-vector Map/Set, … in every language」を、Tsuzuri とほかの言語で書き分ける。例: 「sorted Map/Set as chunked vectors in Tsuzuri (std Map/Set) and as flat vectors elsewhere; stable bottom-up merge and CSR in every language」。ほかの文と、ハーネスの動作・記録のキーは変えない。PR54 が `Map` の表現を変えたら、PR54 がこの注記を新しい表現に合わせる。

## 実装手順

1. **変更**: なし。**内容**: 着手条件を確かめる。コンパイラの main のコミット・版・SHA-256・`toolchain info` は PX05 の記録から引く。**確認**:

   ```sh
   git fetch origin && node scripts/repo-kb.mjs ticket GA16
   T=target/perf/PX05-compiler/tsuzuri; SHA=<PX05 の記録の main のコミット>
   git merge-base --is-ancestor $SHA origin/main && echo on-main
   $T --version && shasum -a 256 $T && $T toolchain info && git status --porcelain
   ```

2. **変更**: `docs/benchmarks.md`（「性能指標の記録」「測定環境」と冒頭の `:9` の後）、`benchmarks/results.md`（§2 と `:150`）、`benchmarks/results.html`（`:729`）、`benchmarks/algorithm/README.md`（各ベンチの「環境」）、`.github/instructions/benchmarks.instructions.md`。**内容**: 設計 1。**確認**: 新しく書いた main のコミットのすべてについて、`git merge-base --is-ancestor <sha> origin/main` が 0 で終わること。注記した `59c13af5`・`8118df0d6f11` は、注記の文のとおり main の祖先でないこと。`git diff --stat 8118df0d6f11 c57d7f8a -- src crates std guide Cargo.toml Cargo.lock` が何も出さないこと。
3. **変更**: `docs/benchmarks.md`、`benchmarks/results.md`（§2）。**内容**: 設計 2。**確認**: 表の「ベンチマークの構成」の列が `$T toolchain info` の出力と合うこと。表の file:line を `sed -n` で開いて、記述と合うこと。
4. **変更**: なし（計測）。**内容**: 設計 3 の 3 試行。他のセッションの重い処理が止まっている時間に行う。**確認**:

   ```sh
   T=target/perf/PX05-compiler/tsuzuri
   for t in 1 2 3; do
     case $t in
       1) L=tsuzuri,c,cpp,rust,zig,go,csharp,javascript,python ;;
       2) L=go,zig,rust,cpp,c,tsuzuri,python,javascript,csharp ;;
       3) L=c,tsuzuri,go,cpp,zig,rust,javascript,csharp,python ;;
     esac
     shasum -a 256 $T; uptime
     TSUZURI_ZIG=target/toolchain/zig/zig node benchmarks/run-algorithm.mjs $T --suites regex \
       --languages $L --metrics target/perf/PX06-regex-t$t --out target/perf/PX06-regex-t$t.json
     uptime
   done
   node -e 'import("./benchmarks/metrics.mjs").then(({ readRecords }) => {
     const rows = {}, push = (key, value) => (rows[key] ??= []).push(value);
     for (const t of [1, 2, 3]) {
       const trial = {};
       for (const r of readRecords(`target/perf/PX06-regex-t${t}`))
         if (r.metric === "wall_time" && /^regex-(prefilter|dfa|captures)$/.test(r.workload)) {
           push(`${r.workload} ${r.language}`, r.median);
           (trial[r.language] ??= []).push(r.median);
         }
       const gm = Object.fromEntries(Object.entries(trial).filter(([, v]) => v.length === 3)
         .map(([language, v]) => [language, Math.cbrt(v[0] * v[1] * v[2])]));
       for (const [language, value] of Object.entries(gm)) {
         push(`geomean ${language}`, value);
         if (gm.tsuzuri) push(`ratio-to-tsuzuri ${language}`, value / gm.tsuzuri);
       }
     }
     for (const [key, values] of Object.entries(rows).sort()) {
       const s = [...values].sort((a, b) => a - b);
       console.log(key, "median", s[1], "min", s[0], "max", s.at(-1));
     }
   })'
   node benchmarks/metrics.mjs report target/perf/PX06-regex-t2 --baseline target/perf/PX06-regex-t1
   node benchmarks/metrics.mjs report target/perf/PX06-regex-t3 --baseline target/perf/PX06-regex-t1
   ```

   集計は種目ごとの中央値、3 種目の幾何平均、Tsuzuri に対する比（ほかの言語の幾何平均 / Tsuzuri の幾何平均。公開表の「対 Tsuzuri 倍率」と同じ向き）を、試行ごとの値の中央値・最小・最大で出す（レビューのときに、偽の記録 3 試行で動くことを確かめた）。
5. **変更**: `benchmarks/results.md`（§1 の regex の行、§5.2.1、§5.2 の総括）、`benchmarks/results.html`（`ALGO_SUITES` と `WORKLOADS` の regex の値、regex の説明）、`benchmarks/algorithm/README.md`（regex の速度の表と注記）。**内容**: 設計 3 の値・幅・注記（MiB/s・幾何平均・倍率の列を含む）と、順位と倍率の文の書き直し。**確認**: `benchmarks/results.html` をブラウザーで開き、regex の 5 観点のグラフとカードが表示され、コンソールに JavaScript のエラーがないこと。`rg -n '1 ?位|最速|倍' benchmarks/results.md benchmarks/results.html benchmarks/algorithm/README.md` の regex に関わる行が、3 試行の幅と合うこと。
6. **変更**: `docs/benchmarks.md`（「スタックとフレームの大きさ」の 4. の `examples/hello` の 2 項目）、`benchmarks/results.md`（§7.2 の出所）。**内容**: 設計 4 の hello の値。**確認**: 次の 2 つの出力の `examples/hello` の値と、文書の値（サイズとピーク RSS）が一致すること。

   ```sh
   T=target/perf/PX05-compiler/tsuzuri
   TSUZURI_OBJDUMP=/opt/homebrew/opt/llvm/bin/llvm-objdump node benchmarks/metrics.mjs size $T --out target/perf/PX06-size
   node benchmarks/metrics.mjs process $T --out target/perf/PX06-process
   ```

7. **変更**: `_perfs/README.md`（「最新実測サマリー」）。**内容**: 設計 4 の台帳の書き直し。**確認**: 残した数値のそれぞれについて、出所の節に同じ値があること。`sed -n '/^## 最新実測サマリー/,/^## 一覧/p' _perfs/README.md | rg -n '永続 .Map. の更新コスト|50,648|4,407'` が何も見つけないこと。
8. **変更**: なし（引いている行があれば、その文書かチケット）。**内容**: 設計 5 の確認。**確認**: `rg -n '700\.5|846\.6|264\.6|306\.0 ms|約 ?40 ms|20\.204' docs benchmarks _perfs _features` の各行を読む。どの行も、初版の値を結果として引いておらず（訂正の記録として触れているだけ）、20.204 ms を計測機を書かずに退行として扱っていないこと。
9. **変更**: `docs/benchmarks.md`（`map_count` の行と表の下、動的ディスパッチの項目）、`benchmarks/run-apps.mjs`（`note`）。**内容**: 設計 6。**確認**: `rg -n '永続関数型|B-Tree|sorted-vector' docs/benchmarks.md benchmarks/run-apps.mjs` が何も見つけないこと。`node --check benchmarks/run-apps.mjs`。CI では、`targets.yml` の「Benchmark correctness and metric records」の `node tests/benchmark_apps.mjs` が `run-apps.mjs --quick` を走らせる。
10. **変更**: なし。**内容**: 仕上げ。作業用の出力（`target/scratch/PX06/` を使った場合）を消す。**確認**: `node scripts/gen-docs.mjs --check`、`node scripts/check-pr-ready.mjs`。

## テスト計画

- コンパイラとハーネスの動作を変えないので、Rust のテストとベンチマークのテストへの影響はない。Wave 0 の統合したブランチの T2 で確かめる。
- `benchmarks/run-apps.mjs` は `note` の文字列だけを変える。`node --check` と、`targets.yml` の `node tests/benchmark_apps.mjs` で確かめる（Wave 0 の PR には `ci:targets` か `ci:full` が付く。PX05 のテスト計画）。
- 文書: `node scripts/gen-docs.mjs --check`（生成ブロックを手で変えていないこと）、`node scripts/check-pr-ready.mjs`（`docs/benchmarks.md` と編集した Markdown へのリンク）。
- `benchmarks/results.html`: どのテストも読まないので、ブラウザーで表示を確かめる。
- 記録: 文書に書いたコミットの `git merge-base --is-ancestor`、`regex` の 3 試行の生データと試行間の `report` の表、`examples/hello` のサイズとピーク RSS の生データ。
- 計測の手順の確認として、PX05 のハーネスの条件の検査（`cache disabled` が出ないこと、計測中にランタイムと std の要約を作らないこと）が 3 試行のすべてで通ること。

## ドキュメント

- `docs/benchmarks.md`: 記録の規約、冒頭の注記、測定環境と生成ブロックの前の出所の注記（負荷条件の `slot.mjs` の記述を含む）、ベンチマークの構成と VSIX の構成の違い、`examples/hello` のサイズとピーク RSS、`map_count` の行と動的ディスパッチの項目。手書きの部分だけを直す。
- `benchmarks/results.md`: §1 の regex の行、§2（コミット・版・構成・出所・規約 4 の注記）、`:150` の Node.js の版、§5.2（3 試行の値・幅・注記・総括）、§7.2 の出所。
- `benchmarks/results.html`: regex の値と注記、`:729` の比較言語の行。
- `benchmarks/algorithm/README.md`: 各ベンチの「環境」の版とコミット、regex の速度の表と注記。
- `benchmarks/run-apps.mjs`: 結果の `note` の `Map`・`Set` の書き分け。
- `_perfs/README.md`: 「最新実測サマリー」。
- `.github/instructions/benchmarks.instructions.md`: 記録の規約への 1 行と、`ALGO_SUITES` の名前。
- 言語の仕様と設計の文書（`docs/language/*.md`・`docs/architecture/*.md`）は変えない。
- Tsuzuri-Reference: 起票時の検索（`grep -rnE '3\.081|3\.871|2\.372|regex_dfa|50,648|34,776|4,407|6,651' docs/`）では、これらの値を載せたページはなかった。実装時に同じ検索に `12\.743|2\.352|16\.207|B-Tree` を足して確かめ、なければ PR の説明に「Tsuzuri-Reference の更新なし」と書く。

## 受け入れ条件

- [x] `docs/benchmarks.md` に記録の規約（設計 1 の 1〜8）がある。
- [x] `benchmarks/results.md` §2 と、このチケットと PX05 で測り直した節が、規約 2 のとおりにコンパイラ（main の祖先であるコミット。`git merge-base --is-ancestor` が成功）・版・ハーネスのチケットと PR・生データの保存先を書いている。測り直していない節には、`59c13af5` の出所（main の祖先でないこと）と、規約 4 より前の順位・倍率であることが書いてある。
- [x] `docs/benchmarks.md` の「測定環境」と生成ブロックの前に、`8118df0d6f11` の出所（#293 のブランチのコミット、main では `c57d7f8a`）が書いてあり、負荷条件が `slot.mjs` を排他と書いていない。生データの `commit` は変わっていない。
- [x] `docs/benchmarks.md` が、ベンチマークの構成と VSIX の構成の 3 点の違いを、根拠の file:line とともに示している。`benchmarks/results.md` §2 に、構成の行とその節へのリンクがある。同梱構成のサイズの値は、どちらの文書にも写していない（D7）。
- [x] `regex` の 3 種目が全 9 言語で 3 回の独立した試行で測り直され、試行ごとの中央値の中央値と最小〜最大が公開されている。3 種目の幾何平均と「対 Tsuzuri 倍率」の列も、試行ごとの値の中央値と幅で示している。順位と倍率の文と列は、幅が重ならない場合だけ残っている（重なる場合は「同等」）。
- [x] DFA の表の引き方の違い（C・C++ はマスクも境界検査もなし、ほかの 7 実装はマスク）が、`benchmarks/results.md`・`benchmarks/results.html`・`benchmarks/algorithm/README.md` に注記されている。
- [x] アルゴリズムベンチの JavaScript の Node.js の版が、`benchmarks/results.md` §2・`:150`、`benchmarks/results.html:729`、`benchmarks/algorithm/README.md` で食い違っていない。
- [x] `_perfs/README.md` の「最新実測サマリー」の見出しに版・日付・main のコミットがあり、残した数値に出所がある。永続 `Map` の更新コストを課題とする記述がない。
- [x] `docs/benchmarks.md` の「スタックとフレームの大きさ」の 4. の `examples/hello` の値（サイズとピーク RSS）が、測り直した開発構成の値で、構成が書いてある。
- [x] 初版のプロファイルの値、hello の C の約 40 ms、計測機を書かない 20.204 ms との比較を、公開文書とこの起票で作ったチケットが結果として引いていない（実装手順 8 の検索）。
- [x] `docs/benchmarks.md` の `map_count` の行が `Map`・`Set` を正しく書き、`map_count` と動的ディスパッチの値に出所が書いてある。`benchmarks/run-apps.mjs` の `note` が、Tsuzuri とほかの言語の `Map`・`Set` を書き分けている。
- [x] `.github/instructions/benchmarks.instructions.md` が `ALGO_SUITES` と呼び、記録の規約を指している。
- [x] `node scripts/gen-docs.mjs --check` と `node scripts/check-pr-ready.mjs` が通り、`benchmarks/results.html` がブラウザーで表示できる。
- [x] 3 試行の生データ（`target/perf/PX06-regex-t1`〜`t3`）と試行間の `report` の表、前後の `uptime`、コンパイラの SHA-256 を完了報告に添えている。

## 落とし穴

- **squash と rebase でコミットが消える。** 記録には main のコミットか、規約 2 のソースの識別と PR の番号を書く。トレインの中で測るときは、main のコミットから作ったコンパイラを使うか、ソースの識別を記録する。
- **記録の `commit` はコンパイラのコミットではない。** PX01 の `commit` はハーネスを動かした作業ツリーの HEAD で、コンパイラは SHA-256 でしか区別されない。
- **生データを書き換えない。** `docs/benchmarks-data/metrics.json` の `commit` は測ったときの値のまま残し、文書の注記で main の対応するコミットを示す。
- **試行の条件を揃える。** 3 試行は同じコンパイラ・同じハーネス・同じ Node で行う。PX05 の 1 回の実行の値と混ぜない。`node scripts/slot.mjs` は排他にならないので、他のセッションの重い処理が止まっている時間に測り、前後の `uptime` を記録する。
- **C の値の揺れの原因は分かっていない。** 原因（負荷・熱・コードの配置など）を推測で書かない。幅が重なるなら「同等」と書く。必要なら、C を同じ出力のパスに 2 回ビルドして写し取り、同じバイナリかを確かめる。出力のパスが違うと、macOS では ad-hoc 署名の識別子と UUID が変わり、`cmp` が違いを報告する。比べるときは `benchmarks/metrics.mjs` の `artifactFingerprint`（Mach-O の UUID と署名を除く）を使ってもよい。同じなら、実行時の要因として幅で示す。
- **ベンチマークのソースを変えない。** C・C++ にマスクを足したり、ほかの言語からマスクを外したりすると、9 言語で共通の仕事の定義が変わる（D4）。
- **Node の版を揃えたまま測る。** アルゴリズムベンチの JavaScript は、ハーネスを動かした Node で走る（`TSUZURI_NODE` で変えられる）。今の公開値は `v20.19.6` で測ったと読める（`benchmarks/algorithm/README.md:60`・`:119`・`:178`。§10 のコマンドは素の `node` で走り、起票時の手元の `node` も `v20.19.6`）。同じ Node で測り、版を書く。
- **計測機の違う値を比べない。** 前後の比較は同じ計測機・OS・構成の値どうしで行う（規約 8）。
- **`results.html` はどのテストも読まない。** 値と名前は JavaScript の中にあるので、表示はブラウザーで確かめる。
- **生成ブロックを手で直さない。** 出所の注記は、生成ブロックの外（前）に書く。
- **GA16 と同じ行を直す。** GA16 は `docs/benchmarks.md:217` などの hello のサイズに構成を書く。先に `done` になったほうに合わせる。GA14 は PX05 の前に入るので、このチケットの着手時には入っている。
- **台帳を数値の写しにしない。** 手書きの写しは古くなる（GA14 が示した例では、3 日で 2 回ずれた）。台帳には見出しの値と出所だけを置く。
- **`run-apps.mjs` は文字列だけを変える。** `note` の外の行、ワークロード、記録のキーを変えると、過去の記録と比べられなくなる。

## 対象外

- ハーネスとコンパイラの変更（PX05、Wave 1 以降）。
- ベンチマークのソースの変更（DFA の表のマスクの有無を揃えること）。揃えるなら、9 言語の仕事の定義を変える別の判断にする。
- `regex_dfa` の Tsuzuri と C++ の差の原因の調査（Wave 1 の PB46 が −6% を見込む）と、C の値の揺れの原因の調査。
- 全スイートの再計測（Wave 0 の締めくくりで行うかは PW00 が判断する）。
- `docs/benchmarks.md` の手書きの値を新しい値にそろえることと、手書きの表を `benchmarks/results.md` へのリンクに置き換えること（GA14 の D1 と同じ判断を、ビルド速度の節の外に広げるかどうか）。
- `Map`・`Set` の表現の変更（PR54）と、`dyn` の呼び出しの高速化（PR53）。
- VSIX の構成でのビルド時間の計測。同梱構成のサイズの計測と検査は GA16 で行う。
- アルゴリズムベンチの JavaScript を Node 24 で測り直すこと（次の全体の再計測で揃える）。
- hello の WASM のサイズの増加（2026-12-11 の記録の `-O3` 7,262 B から 8,146 B）の原因の調査。このチケットは値と構成の記録だけを直す。
- 生データの `commit` の書き換え。

## 決定事項

- **D1（既定案）**: 測り直していない節は、値を残して出所（`59c13af5` が main の祖先でないこと）を注記する。規約 4 より前の順位・倍率も消さず、確かめていないことを 1 回注記する。全スイートの再計測はこのチケットでは行わない。理由: 規模 S の範囲で、Wave 0 で測り直す値（ビルド時間・`regex` の速度・hello のサイズと RSS）の出所を先に正す。代わりの案: Wave 0 の締めくくりで全スイートを main のコミットで測り直す（PW00 が判断する）。
- **D2（既定案）**: VSIX の構成は、違いを表で示し、値の列は足さない。同梱構成のサイズは GA16 の計測（`tests/size.mjs` の同梱モード）に任せ、同梱構成のビルド時間は測らない。理由: 同梱構成を作る手順（`scripts/toolchain/bundle.mjs`）と計測の場所（`targets.yml` の darwin-arm64 の `strings-tools` の job。GA16 の D2）は GA16 が決める。ビルド時間が必要になったら別に起票する。
- **D3（既定案）**: 3 試行は、ハーネスを 3 回別々に実行し、試行ごとに言語の順序を変える。公開値は試行ごとの中央値の中央値、幅は最小〜最大とする。幾何平均と倍率は試行ごとに求めてから中央値と幅を取る。理由: 既存の横断ベンチの「独立 3 トライアル」（`docs/benchmarks.md:93`）と同じ考え方で、ハーネスを変えずに済む。代わりの案: `run-algorithm.mjs` に試行の回数の引数を足す（ハーネスの変更になるので採らない）。
- **D4（既定案）**: DFA の表の引き方の違いは、ベンチマークのソースを変えずに注記する。理由: マスクを揃えると 9 言語で共通の仕事の定義が変わり、他の公開値との比較も崩れる。代わりの案: マスクを足した C・C++ の行を参考として足す（別の判断にする）。
- **D5（既定案）**: hello の C のビルド時間は比較に使わず、測らない。理由: 公開表に C の比較値はなく、Wave 1〜3 にも hello のビルド時間を対象にする施策がない。使う場合は記録の規約 6 に従って測る。
- **D6（既定案）**: 台帳の「最新実測サマリー」は短くし、数値は出所の節へのリンクとともに示す。理由: 台帳の写しは公開表より古くなりやすく、古い課題（永続 `Map` の更新コスト）が誤った起票を招いた（初版の計画は、この記述から `rc == 1` での in-place 更新を提案したが、PR38・PR45 で実装済みだった）。
- **D7（既定案）**: `docs/benchmarks.md` の hello の値は、測り直した開発構成（Apple ld）の値にして構成を書く。同梱構成の値は、GA16 の進め方 5 のとおり `docs/architecture/02-build-cache-and-platform.md` にだけ書き、このチケットは写さない。GA16 が先に `done` になっていれば、その書き方に合わせる。
- **D8（既定案。承認不要の判断の記録）**: 承認は不要とする。計測の記録と文書の是正だけで、言語仕様・内部表現・既定の出力を変えず、生データも書き換えないため（`_perfs/README.md` の運用ルール）。
- **D9（既定案。2026-12-15、委任で決定）**: PR53・PR54 の起票で見つけた古い値と誤った記述（`docs/benchmarks.md` の `map_count` の行と動的ディスパッチの値、`benchmarks/run-apps.mjs` の注記）は、Wave 3 の締めくくりではなく、このチケット（Wave 0）で直す。値は書き換えずに出所を書き、誤った記述だけを直す。理由: 記録の是正はこのチケットの範囲で、Wave 3 を待つと誤った記述が 3 つの Wave の間残る。同じ表のほかの行は同じ時点の値なので、1 行だけを新しい値にすると、表の中で計測の時点が混ざる（PX05 の D5 と同じ理由）。代わりの案: `benchmarks/results.md` §4・§8.2 の値を写し、出所を書く。
- **D10（既定案。2026-12-15、委任で決定）**: 記録の規約 2 は、ブランチのコミットの代わりに、squash・rebase で変わらないソースの識別と PR の番号を使う。理由: Wave 1〜3 の親は、統合したブランチで子チケットの変更をすべて含むコンパイラで after を測るので、起票時の規約（ブランチのコミットは使わず、マージの後に main で測り直すか、含まない子チケットを書く）には従えない。ソースの識別は、`8118df0d6f11` と `c57d7f8a` のように squash・rebase の後も同じである。

## 実装と検証（2026-12-15）

### 計測環境・コンパイラ・前提検証

- **計測機**: Apple M1 Max（10 コア: 8P+2E、`arm64`）、macOS（Darwin 27.2.0 / 27.2.1）、`cpu_mode: generic`
- **コンパイラ**: `origin/main` コミット `7530e6af0fd64de56d3b79d29c14eb0a0544c28d`（`7530e6af`）、版 `tsuzuri 2026.12.14+stable.1`、SHA-256 `5c1df84c354f89be4f95123d2d59fcd42e8be6d872dd00b74f450f08306de6fc`（`target/perf/PX05-compiler/tsuzuri`）
- **`tsuzuri toolchain info`**: `distribution: none`、`TSUZURI_CLANG: path /usr/bin/clang (Apple clang version 21.0.0 (clang-2100.4.1.1))`、`TSUZURI_DSYMUTIL: path /usr/bin/dsymutil (Apple LLVM version 21.0.0)`、`node: path /opt/homebrew/Cellar/node@20/20.19.6/bin/node (v20.19.6)`
- **Git 祖先検証**:
  - `git merge-base --is-ancestor 7530e6af origin/main` → 0（祖先）
  - `git merge-base --is-ancestor c57d7f8a origin/main` → 0（祖先）
  - `git merge-base --is-ancestor 59c13af5 origin/main` → 1（非祖先）
  - `git merge-base --is-ancestor 8118df0d6f11 origin/main` → 1（非祖先）
  - `git diff --stat 8118df0d6f11 c57d7f8a -- src crates std guide Cargo.toml Cargo.lock` → 空（コンパイラソース完全一致）
- **GA16 状態**: `todo`（未完了）。D7 に従い、`docs/benchmarks.md` には「Apple の `ld` でリンクする開発構成」と明記し、同梱構成のサイズ値は写さない。
- **VSIX 構成表の `file:line` 検証**: `train/all` 上で `scripts/toolchain/runtime.mjs:65-107`・`src/runtime_cache.rs:302-325`・`src/driver.rs:2265-2269`・`:4391-4401`・`:5517-5535`・`src/llvm.rs:4530-4550`（GA25 後の実測行）・`src/main.rs:2022-2025` を全件照合済み。
- **`uptime` ログ**:
  - `PX06-regex-t1`: `34.51 49.08 53.32` → `37.66 50.59 53.19`
  - `PX06-regex-t2`: `37.66 50.59 53.19` → `42.75 37.31 44.98`
  - `PX06-regex-t3`: `42.75 37.31 44.98` → `28.59 28.14 38.33`
  - `PX06-size` / `PX06-process` 完了後: `21.56 35.71 40.40`
  （競合ビルドなし。macOS デスクトップ常駐サービスにより負荷平均が高い状態だが、3 試行の中央値と幅で安定性を確認）

### `regex` 独立 3 試行の集計（`target/perf/PX06-regex-t1`〜`t3`）

| 言語 | `regex_prefilter` (ms, 幅) | `regex_dfa` (ms, 幅) | `regex_captures` (ms, 幅) | 3 種目幾何平均 (ms, 幅) | 対 Tsuzuri 倍率 (幅) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Tsuzuri | **0.381** (0.377〜0.417) | 3.132 (3.091〜3.192) | 0.569 (0.560〜0.581) | 0.891 (0.867〜0.906) | 1.00x (1.00〜1.00x) |
| C++20 | 0.459 (0.438〜0.485) | 2.374 (2.344〜2.448) | 0.501 (0.496〜0.507) | 0.821 (0.798〜0.841) | 0.94x (0.88〜0.95x) |
| C (C11) | 0.554 (0.443〜0.557) | 2.486 (2.431〜2.501) | 0.515 (0.495〜0.516) | 0.882 (0.822〜0.894) | 1.00x (0.91〜1.02x、同等) |
| Zig 0.16 | 0.770 (0.769〜0.903) | 2.834 (2.771〜2.865) | 0.526 (0.504〜0.526) | 1.050 (1.047〜1.080) | 1.18x (1.16〜1.25x) |
| Go 1.27 | 0.775 (0.724〜0.856) | 3.520 (3.425〜3.562) | 0.534 (0.521〜0.537) | 1.140 (1.099〜1.161) | 1.28x (1.21〜1.34x) |
| Rust | 0.799 (0.732〜0.875) | 3.025 (2.986〜3.084) | 0.783 (0.768〜0.798) | 1.229 (1.204〜1.284) | 1.42x (1.33〜1.44x) |
| C# (.NET 10) | 1.351 (1.347〜1.384) | 3.809 (3.806〜3.850) | 0.549 (0.548〜0.569) | 1.424 (1.419〜1.429) | 1.60x (1.57〜1.64x) |
| JavaScript | 2.334 (2.284〜2.971) | 4.695 (4.654〜5.747) | 0.973 (0.947〜1.016) | 2.201 (2.159〜2.588) | 2.54x (2.42〜2.86x) |
| Python 3.14 | 18.364 (17.591〜24.391) | 104.118 (98.673〜107.443) | 20.641 (20.344〜22.808) | 35.199 (32.808〜37.819) | 40.58x (36.83〜41.75x) |

- 試行間レポート (`metrics.mjs report`):
  - `t2` vs `t1`: 27 種目中 25 種目が `差なし`、`regex-prefilter` で C (`0.554 → 0.443`, `0.800x`)・Rust (`0.875 → 0.732`, `0.836x`) が試行間揺らぎを示したが、全言語とも Tsuzuri (`0.377〜0.417`) とは非重複。
  - `t3` vs `t1`: 27 種目中 25 種目が `差なし`、`regex-prefilter` で Zig (`0.769 → 0.903`, `1.174x`)・Python (`17.591 → 18.364`, `1.044x`) が揺らぎ。全 3 試行で PX05 の `checkStdCacheBuild` を通過。

### `examples/hello` サイズ・RSS（`target/perf/PX06-size`・`PX06-process`、Apple `ld` 開発構成）

- Native: `-O0` `70,360 B` (`__text` `17,476 B`), `-O3` `34,776 B` (`__text` `9,552 B`, `rodata` `400 B`, `--strip` `33,944 B`), `-Os` `34,680 B`, `-Oz` `34,904 B` (`--strip` `33,896 B`, `__text` `5,448 B`), `--emit object` `-O3` `10,592 B` / `-Oz` `9,064 B`。
- WebAssembly (`wasm32`): `-O0` `16,104 B`, `-O3` `8,146 B`, `-Os` `7,223 B`, `-Oz` `6,651 B` (`CODE` `6,139 B`, `DATA` `250 B`)。
- 実行時ピーク RSS (`PX06-process`): `-O3` `1,835,008 B` (`1.75 MiB`, min `1,835,008`..max `1,851,392`), `-O0` `1,851,392 B`。

### 検証結果

- 手順 8 の検索 (`rg -n '700\.5|846\.6|264\.6|306\.0 ms|約 ?40 ms|20\.204' docs benchmarks _perfs _features`): 公開文書・Wave 0〜3 チケットで旧値を結果として引用する箇所や計測機なしの `20.204 ms` 比較は 0 件。
- 手順 9 の検索 (`rg -n '永続関数型|B-Tree|sorted-vector' docs/benchmarks.md benchmarks/run-apps.mjs`): 0 件。
- 手順 7 の検索 (`sed -n '/^## 最新実測サマリー/,/^## 一覧/p' _perfs/README.md | rg -n '永続 .Map. の更新コスト|50,648|4,407'`): 0 件。
- `node --check benchmarks/run-apps.mjs`・`tests/benchmark_apps.mjs`・`benchmarks/results.html` JS 構文/DOM 検証・`docs/benchmarks.md` 生成ブロック無変更確認済み。
- `Tsuzuri-Reference` 検索（PX05・PX06 の全数値・キーワード）: `docs/compiler/options.md:43`（`--lto` 説明の数値なしテキスト）の 1 件のみで数値参照なし → **Tsuzuri-Reference の更新なし**。
