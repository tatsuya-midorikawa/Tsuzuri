# PW00: Wave 0: 計測の是正と再基準化、後の Wave の前提になる既存の不具合の修正（性能改善計画（改訂 2）の第 1 段）

| 項目 | 内容 |
| --- | --- |
| ID | PW00 |
| 分類 | Wave（実装単位の親チケット。性能改善計画（改訂 2）の Wave 0） |
| 優先度 | P0（以降の Wave の効果は、この Wave で作り直す基準で測る。後の Wave の子チケットが前提にする修正（GA22・GA23・GA24）も含む） |
| 規模 | L（子チケット 9 件。PX05 M、PX06 S、PR47 S、GA14 S、GA20 M、GA21 S、GA22 L、GA23 S、GA24 S。最も長いレーンは GA22 の L） |
| 依存 | [PX05](PX05-benchmark-cache-conditions-and-build-rebaseline.md), [PX06](PX06-measurement-records-config-notes-and-ledger-summary.md), [PR47](PR47-r64-alternating-harmonic-same-machine-ab-and-bisect.md), [GA14](../../_features/_completed/GA14-benchmark-docs-label-no-cache-builds-as-first-builds.md), [GA20](../../_features/_completed/GA20-tensorio-docs-use-pre-ks05-open-mmap-names.md), [GA21](../../_features/_completed/GA21-language-docs-call-lto-full-the-default-despite-auto-thinlto.md), [GA22](../../_features/_completed/GA22-reference-not-synced-with-ks03-ks06-renames.md), [GA23](../../_features/_completed/GA23-macos-file-io-over-int-max-fails-with-einval.md), [GA24](../../_features/_completed/GA24-ci-skips-cpu-kernel-dispatch-stack-overflow-and-bindings-suites.md) |
| 後続 | [PW01](PW01-wave1-approval-free-p0-measures.md)、Wave 1 の子チケット（[PB46](PB46-fixed-array-init-direct-lowering-for-all-lengths.md)・[PM22](PM22-eliminate-remaining-data-section-in-single-thread-executables.md)・[PR49](PR49-gpu-matmul-on-missing-from-std-summary-keep-list.md)・[PM23](PM23-single-buffer-whole-file-read.md)・[PB51](PB51-whole-build-cache-evict-scans-metadata-on-every-store.md)・[GA15](../../_features/_completed/GA15-macos-bundled-zig-link-leaves-relocated-constants-writable.md)・[GA16](../../_features/_completed/GA16-macos-bundled-toolchain-executables-keep-extra-data-page.md)・[GA17](../../_features/_completed/GA17-macos-xcrun-shim-tool-memo-ignores-selected-clang.md)・[GA18](../../_features/_completed/GA18-cache-lock-left-by-interrupted-store-blocks-key-for-thirty-days.md)・[GA19](../../_features/_completed/GA19-runtime-ir-generator-clang-version-not-pinned.md)） |
| 関連 | [PX01](PX01-metrics.md), [PX03](PX03-build-benchmarks.md), [PW02](../PW02-wave2-runtime-and-formatter-measures.md)・[PW03](../PW03-wave3-conditional-measures-after-remeasurement.md)（後の Wave の親。各 Wave の before は前の親の締めくくりで測る。D5）。Wave の外の [GA25](../../_features/_completed/GA25-parallel-top-level-value-crashes-with-sigbus-on-apple-clang.md)（最優先の不具合。単独の PR で先に直す。まだ todo なら、このトレインに含めてよい。D4）と [GA26](../../_features/_completed/GA26-repo-kb-files-cell-ignores-html-and-part-paths.md)（`repo-kb` が「主な影響ファイル」の `.html`・`.part` を読まない） |
| 子チケット | PX05・PX06・PR47（`_perfs/`）、GA14・GA20・GA21・GA22・GA23・GA24（`_features/`） |
| 状態 | done |
| 起票 | 2026-12-14（性能改善計画（改訂 2）の独立検証に基づく起票。HEAD `81f331fe`）。2026-12-15 に子チケットを 9 件にし（GA14 の引き受けと GA22・GA23・GA24 の追加）、`r64` の前提、Wave の順序の決め方、締めくくりの手順を改めた（D2・D4〜D7。HEAD `c4c1db8e`）。2026-12-15 に、独立したレビュアーのレビューと、それに基づく修正を受けた |
| 承認 | 不要（子チケット 9 件はすべて承認不要。計測手順の是正、`r64` の退行の確認（退行なら修正）、文書の修正と Tsuzuri-Reference の同期、macOS のファイル入出力の修正（C ランタイムだけで、生成 IR は変わらない）、CI の検査の追加。PX05（D8）・PX06（D8）・PR47（D4）は、承認が要らない判断を決定事項に記録する） |
| 改善する劣位 | 公開しているビルド時間が、ベンチマークのハーネスの欠陥で約 2 秒大きい（regex `-O3` の公開値 4,737.7 ms のうち約 1.9 s 以上がハーネス由来【推定】）。この基準のままでは Wave 1 以降の施策の効果を正しく測れない。公開文書は `--no-cache` の値を「初回」「コールド」と書いている（GA14）。あわせて、`r64` の交互調和累積の値が、D16 完了時の記録（20.204 ms。Windows x86-64、AMD Ryzen AI 7 PRO 350、Clang 22.1.8）と HEAD（31.65 ms。Apple M1 Max、高負荷下。公開値は 31.284 ms）で約 1.57 倍違う。計測機が違うので、退行かどうかはまだ分からない。後の Wave の前提になる既存の問題もある: このリポジトリの文書と Tsuzuri-Reference が KS03〜KS06 の改名と LTO の既定に追従していない（GA20・GA21・GA22。Reference のコード例 244 件が `tsuzuri check` に失敗する）。macOS で 2 GiB 前後以上のファイルの読み書きが失敗し、`File.write_all` が既存の内容を失う（GA23）。CPU カーネル・CPU dispatch・スタックオーバーフロー報告・JS バインディングの Node スイートを、どの CI も走らせない（GA24） |
| 手本にする既存実装 | バッチトレインの PR（AGENTS.md の CI 節、G70）と `node scripts/repo-kb.mjs train`。計測の記録は PX01 の形式と、PX06 が `docs/benchmarks.md` に書く記録の規約 |
| 主な影響ファイル | `docs/benchmarks.md`, `docs/language.md`, `docs/architecture.md`, `_perfs/README.md`, `_features/README.md`（締めくくりのコミット。ほかに、子チケットが完了済みのフォルダへ移したファイルへのリンクを持つチケット） |
| 計測対象 | 子チケット: `benchmarks/algorithm/run.mjs`（deflate・regex・dijkstra のビルド時間。PX05）、`benchmarks/run-build.mjs`（`build-std-warm` など。PX05）、`benchmarks/run-algorithm.mjs --suites regex` の 3 試行と `examples/hello` のサイズ・ピーク RSS（PX06）、`benchmarks/run-rational.mjs`（PR47）。締めくくり: Wave 1 の before になる `target/perf/PW00-after`（実装手順 5） |

## 実装者向け早見

- このチケットは Wave 0 の親です。実装の単位は Wave で、Wave 0 全体を 1 つのバッチトレインの PR（G70）にまとめます。子チケットごとに 1 つの自己完結したコミットを作り、最後にこのチケットの締めくくりのコミットを置きます。
- 子チケットは 9 件です。計測の是正（PX05・PX06・PR47）、公開文書の是正と Tsuzuri-Reference の同期（GA14・GA20・GA21・GA22）、後の Wave の前提になる修正（GA23・GA24）です。
- PX06 以外の子チケットは、強い依存がすべて完了しているので、`node scripts/repo-kb.mjs train --limit 10 --lanes 4` の最初の計画で選ばれます。PX06 は PX05 に依存するので、PX05 の完了の後に選ばれます（レーン A で PX05 の後に実装する）。`--exclude` は使いません（D4）。このチケットは子チケットがすべて閉じてから着手でき、Wave 1 の子チケット（GA15〜GA19 を含む）は、このチケットの完了の後に選べるようになります。
- Wave の外の GA25（最優先の不具合）と GA26（`repo-kb` の解析の漏れ）が todo のままなら、同じ計画に出ます。GA25 は単独の PR で先に直すのが既定で、まだ直っていなければ、このトレインの最初のコミットにしてかまいません（D4）。
- 最初に読む: 子チケット 9 件の「実装者向け早見」（`_features/` のチケットは Wave の位置づけを書いた段落）、`_perfs/README.md` の「第6フェーズ（Wave 0〜3）の実装方針」。

## 目的

Wave 1〜3 の効果を正しく測るため、ビルド時間の計測条件を他言語と揃えて基準値を作り直し、計測の記録（コミット・構成・試行回数）を正す。`r64` の 2 つの値の差が退行かどうかを同じ計測機で確かめ（退行なら原因を特定して直し）、Wave 2 の PR50 が使う結論と値を決める。公開文書の食い違い（GA14・GA20・GA21）と Tsuzuri-Reference の同期漏れ（GA22）を直す。macOS で 2 GiB 前後以上のファイルの読み書きが失敗し、`File.write_all` が既存の内容を失う不具合（GA23）も、Wave 1 の PM23・PM22 が同じ `src/runtime/os.c` を変える前に、この Wave で直す。PM22 が確認に使う 3 つのスイートと `bindings.mjs` を `ci.yml` に載せる（GA24）。

## 着手条件と停止条件

### 着手条件

- 子チケットが受け入れ条件のとおり閉じていること。PX05・PR47・GA23 は `done` であること（PB46〜PB50 は PX05 に、PR50 は PR47 に、PM23 は GA23 に直接依存し、`node scripts/repo-kb.mjs train` は `rejected` の依存を満たされたとみなさない。`scripts/repo-kb/train.mjs:334`）。ほかの子チケットは `done` か、理由を記録した `rejected`、またはトレインから外して次の Wave へ移した `blocked`（S4）であること。
- PX05 の after が専用の計測機で負荷のない状態で測られ、公開値の差し替えが PX05 のコミットに入っていること（計測の日付・計測機・前後の負荷・コンパイラの main のコミットと版と SHA-256・生データの保存先が `docs/benchmarks.md` にあること）。
- PR47 の結論と、PR50・このチケットに渡す値が、PR47 の決定事項にあること。

### 停止条件

- **S1**: PR47 の同じ計測機での A/B で退行が確かめられ、bisect で見つけた原因が意図した変更（意味の修正など）の副作用だった場合（PR47 の S2）。PR47 の決定事項に記録して判断を仰ぎ、PR50 の基準をどちらのビルドの値にするかを決めてから締めくくる。
- **S2**: PX05 が停止条件 S4（負荷のない計測機を確保できない）に当たり、公開値の差し替えを保留した場合。Wave 1 の効果を測る基準がないので、PW00 を `blocked`（理由と、計測機を確保できる見込みの時機）にして判断を仰ぐ。
- **S3**: GA22 の Reference の PR の全ページの実行（`reference.yml`、Linux）も、introduction.md の block-8（`Parallel.init` の SIGBUS。GA25 の不具合）で止まる場合（GA22 の D6）。GA25 の修正と introduction.md の小さな PR を待つか、introduction.md の 1 ページを理由付きの例外として記録するかを締めくくりで決め、決定事項に書く。例外として記録する場合は、GA22 の D6 と受け入れ条件の `reference.yml` の項に introduction.md を例外として書いて GA22 を `done` にし、introduction.md の block-7（`IO.writeln`）の改名は GA25 の修正の後の小さな Reference の PR で入れる（その PR はトレインの PR の説明に書く。実装手順 6）。
- **S4**: 子チケットの 1 件が深い CI の失敗を起こし、Wave 0 の中で直せない場合（GA24 の最初の実行など）。そのコミットをトレインから外し（`git rebase --onto`。G70）、残りを先に進める。外した子チケットは状態を `blocked`（理由と再開の条件）にし、同じコミットでこのチケットの依存と子チケットの表から外して、PW01 の依存と子チケットの表へ移し、子チケットの「親」の欄も PW01 に直す（Wave 1 の中で直す）。外したチケットに頼る後続は、その代わりの確認を PR の説明に書く（GA24 なら、PM22 が `tests/cpu_kernels.mjs`・`tests/cpu_dispatch.mjs`・`tests/stack_overflow.mjs` を手元で走らせる）。PX05・PR47・GA23 は外さない（後続が直接依存する）。

## 現状と計測

起票時の調査（2026-12-14、HEAD `81f331fe`、リリースビルド `2026.12.14+stable.1`、Apple M1 Max）。時間は複数の計測が重なった高負荷下（負荷平均 9〜44）で、変種を交互に実行して測った。相対差は安定していたが、絶対値は PX05 で取り直す。

| 指標 | 公開値（`benchmarks/results.md`） | 起票時の再計測【実測、高負荷下】 | 公開値への換算【推定】 |
| --- | ---: | ---: | ---: |
| regex `-O3` ビルド | 4,737.7 ms | 5,172 → 3,088 ms（是正前 → PX05 の起票時の設計の条件） | 約 2.8 s |
| regex `-O0` ビルド | 1,021.8 ms | 1,158 → 433 ms | 約 0.38〜0.46 s |
| deflate `-O3` ビルド | 3,913.3 ms | 4,433 → 2,298 ms | 約 2.0 s |
| deflate `-O0` ビルド | 929.1 ms | 968 → 291 ms | 約 0.28〜0.33 s |
| dijkstra `-O3` ビルド | 3,059.7 ms | マーカーを写しランタイムを温めた条件で 735〜977 ms（是正前は同じ条件で未計測） | 換算しない |
| `r64` 交互調和累積（10^6） | 31.284 ms（Apple M1 Max） | 31.65 ms（同じ計測機）。D16 完了時の 20.204 ms は Windows x86-64 の値で、比べられない | ―（PR47 が同じ計測機で確かめる） |

- 換算は、公開値に同じ回の比（PX05 の起票時の設計の条件 / 是正前）を掛けた値で、`-O0` の範囲の上端は別の検証者の比による（PX05 の「是正の効果」）。PX05 の設計（計測するプログラムのランタイムと std の要約も温める）では、regex がさらに約 0.8 倍になった（2 標本、負荷平均 34〜37、暫定）。換算の列は上限として読む。
- これらの値の変化はハーネスの是正によるもので、コンパイラの改善ではない（落とし穴）。
- 起票時の検証で見つけた既存の問題（後の Wave の前提になるもの）:
  - GA22: Tsuzuri-Reference の 88 ページのコード例 244 件が、HEAD の `tsuzuri check` に失敗する（`E1040` など）。修飾付きの旧名は 1,316 か所残り、Reference の夜間の検証は 2026-12-13 から止まっている。Reference を直すほかのチケット（GA21・GA23、Wave 1 の PM23・PB51 など）の Reference の PR は、これを直すまで検査に通らない。
  - GA23: macOS で、`File.read_all`・`File.reads` は `INT_MAX` 以上のファイルで、`File.write_all`・`File.writes`・`File.append` などは 2^31 B 以上のデータで `InvalidInput`（os error 22）になる。`write_all`・`writes` は既存の内容を消してから失敗する【実測】。
  - GA24: `cpu_kernels.mjs`・`cpu_dispatch.mjs`・`stack_overflow.mjs`・`bindings.mjs` を、どのワークフローも走らせない。Wave 1 の PM22 は、前の 3 つで変更を確かめる。

## 子チケット

レーンは実装手順 1 の計画の出力（設計）。

| ID | 題名 | 規模 | 承認 | レーン |
| --- | --- | --- | --- | --- |
| [GA14](../../_features/_completed/GA14-benchmark-docs-label-no-cache-builds-as-first-builds.md) | ベンチマーク文書が `--no-cache` のビルド時間を「初回」「コールド」と示し、`docs/benchmarks.md` の手書きのビルド比較表が `benchmarks/results.md` と食い違う | S | 不要 | A（最初。公開文書の名前・注記・手書きの表） |
| [PX05](PX05-benchmark-cache-conditions-and-build-rebaseline.md) | アルゴリズム・ビルド速度ベンチマークのキャッシュ条件を是正し、Tsuzuri のビルド時間を再基準化する | M | 不要（判断を記録。D8） | A（GA14 の後。弱い依存 `(GA14)`） |
| [PX06](PX06-measurement-records-config-notes-and-ledger-summary.md) | 性能計測の記録を是正する（main のコミットと生データの記録、ベンチ構成と VSIX 構成の差、`regex_dfa` の順位の再計測、台帳の最新実測サマリー） | S | 不要（判断を記録。D8） | A（PX05 の完了の後の計画で選ばれる） |
| [PR47](PR47-r64-alternating-harmonic-same-machine-ab-and-bisect.md) | `r64` の交互調和累積が D16 の記録（20.204 ms、Windows x86-64）より遅い差を同じ計測機の A/B で確かめ、退行なら特定して直す | S | 不要（判断を記録。D4） | B（`benchmarks/run-rational.mjs`。修正が要る場合は原因のファイルを PR47 の主な影響ファイルに足し、計画をやり直す） |
| [GA23](../../_features/_completed/GA23-macos-file-io-over-int-max-fails-with-einval.md) | macOS で、INT_MAX（2 GiB − 1 B）以上のファイル全体の読み込みと 2 GiB 以上の書き込みが `InvalidInput`（os error 22）で失敗し、`File.write_all`・`File.writes` は既存の内容を失う（`src/runtime/os.c` が残り全部を 1 回の `read(2)`・`write(2)` で要求する） | S | 不要 | C（`src/runtime/os.c`・`tests/os_runtime.c`・`tests/os.mjs`。`README.md` を GA24・GA21・GA20 と共有） |
| [GA24](../../_features/_completed/GA24-ci-skips-cpu-kernel-dispatch-stack-overflow-and-bindings-suites.md) | CI が CPU カーネル・CPU dispatch・スタックオーバーフロー報告・JS バインディングの Node スイート（`cpu_kernels.mjs`・`cpu_dispatch.mjs`・`stack_overflow.mjs`・`bindings.mjs`）をどのワークフローでも実行しない | S | 不要 | C（`.github/workflows/ci.yml`・`tests/platforms.mjs` など。`README.md`、GA20 と `docs/architecture/01-overview-and-principles.md` を共有） |
| [GA21](../../_features/_completed/GA21-language-docs-call-lto-full-the-default-despite-auto-thinlto.md) | `docs/language.md` の PB15 の説明が `--lto full` を既定と書き、system clang の構成で 192 KiB 以上の IR を自動で thin にする現在の動作（PB43）と食い違う | S | 不要 | C（章の原稿と `README.md`。Reference の options.md・cli.md） |
| [GA20](../../_features/_completed/GA20-tensorio-docs-use-pre-ks05-open-mmap-names.md) | 言語仕様・設計文書・README・std とコードのコメントが、KS04〜KS06 で改名する前の関数名（`TensorIO.open_mmap_*`・`Fft.fft` など）を使っている | M | 不要 | C（章の原稿・`README.md`・std の doc コメント（作り直す `std/Tensor.tz` を含む）と、`src/` の 19 ファイルのコメント。`src/runtime/os.c` を GA23 と共有） |
| [GA22](../../_features/_completed/GA22-reference-not-synced-with-ks03-ks06-renames.md) | Tsuzuri-Reference が KS03〜KS06 の改名に追従しておらず、コード例 244 件が E1040 などで `tsuzuri check` に失敗し、本文にも改名前の名前が残る | L | 不要 | D（Tsuzuri-Reference の PR が主。このリポジトリでは `scripts/check-cli-docs.mjs`・`tests/check_cli_docs.mjs` だけ） |

## 変えてはいけない意味

- この Wave は、計測・記録・文書の是正、Tsuzuri-Reference の同期、`r64` の退行の確認（退行なら修正）、GA23 の macOS のファイル入出力の修正（C ランタイムの `src/runtime/os.c` だけ。生成 IR は変えない）、CI の検査の追加を行う。言語の意味、生成コード（PR47 が同じ計測機で退行を確かめ、その原因を戻す場合を除く）、公開 ABI は変えない。
- 他言語の計測条件（std・ランタイムのキャッシュの扱い）は変えず、Tsuzuri の条件をそれに揃える。`run-build.mjs` の既存の系列の定義と記録のキーは変えない（PX05）。

## 仕様

### 前提とする他チケットのインターフェース

- PX01: before / after の保存形式（`target/perf/<ID>-before`・`-after`）と `node benchmarks/metrics.mjs report`。
- PX03: `benchmarks/run-build.mjs` の `VARIANTS`・`--variants`・`before`／`after` のフックと、`TSUZURI_TIME_PASSES` の段。
- PX05: 是正したアルゴリズムベンチのハーネス（`checkStdCacheBuild` の検査）と、`run-build.mjs` の `build-std-warm`（std・ランタイム warm。PX05 で新設）。完全コールドは `build-runtime-cold`（PX03・PB01）。`build-runtime-warm` はプロジェクトのキャッシュを残すので、基準に使わない。
- PX06: `docs/benchmarks.md` の記録の規約。トレインの中で測った値には、squash・rebase で変わらないソースの識別と PR の番号を書く（規約 2。PX06 の D10）。
- PR47: `docs/benchmarks.md` に載せる `r64` の値（計測機・コミット・コンパイラと clang の版・生データの保存先）と結論。PR47 の決定事項に書かれ、このチケットの締めくくりで `docs/benchmarks.md` に反映する。
- GA20・GA21・GA23・GA24: 章の原稿（`docs/language/*.md`・`docs/architecture/*.md`）の修正。`docs/language.md`・`docs/architecture.md` は締めくくりで 1 回だけ作り直す（GA20 の D3、GA21 の D4、GA23・GA24 の進め方）。
- GA22: Tsuzuri-Reference の改名の同期の PR（Wave 0〜3 のほかの Reference の PR の前提）。D6（introduction.md の扱い）と D8（改名のずれを防ぐ新しい検査のチケットを起票するか）の判断は、このチケットの締めくくりに渡される。

### 後続に提供するインターフェース

- Wave 1〜3 が効果を測るための基準値。ビルド時間は `benchmarks/run-build.mjs` の `build-std-warm`（std とランタイムのキャッシュを持ち、プロジェクトのキャッシュは空）と `build-runtime-cold`（完全コールド）、アルゴリズムベンチは是正したハーネスの値。既存の `build-runtime-warm` は whole-build の項目だけを消す系列で、`units/`・`thinlto/`・`frontend/` が残るので、std・ランタイム warm の基準にしない。サイズは Mach-O のページ単位（Apple ld の構成）、RSS は macOS の値。
- Wave 1 の before: `target/perf/PW00-after`（実装手順 5。Wave 0 の全コミットを入れたコンパイラを、是正したハーネスで測る）と、その `report` の表（このチケットの完了の記録）。Wave 2・3 の before も同じく、前の Wave の親が締めくくりで測る `target/perf/PW01-after`・`target/perf/PW02-after` である（D5）。`target/perf/PX05-before`・`-after` は PX05 自身の比較にだけ使う。
- 計測の記録の規約（PX06）。Wave 1〜3 の子チケットの完了報告と、Wave の親の締めくくりの記録が従う。
- GA23: `src/runtime/os.c` の POSIX 部の `TZ_OS_IO_CHUNK`（1 回の要求の上限。1 GiB）と、ハーネス `tests/os_runtime.c` の段 `chunks`（PM23・PM22 が前提にする）。
- GA24: `ci.yml` の段（`cpu_kernels.mjs`・`cpu_dispatch.mjs`・`bindings.mjs` はスライス 4、`stack_overflow.mjs` はスライス 3。linux-x64）。PM22 の確認に使う。
- GA22・GA21: 改名を直した Tsuzuri-Reference と、`docs/compiler/cli.md` のキャッシュの表。Wave 1〜3 の Reference の PR は、この上に重ねる。
- PR47: 退行の有無の結論と、同じ計測機での `r64` の値（PR50 へ）。

## 設計

- **レーン**（`node scripts/repo-kb.mjs train --limit 10 --lanes 4` の出力。2026-12-15 に、GA25・GA26 を完了とみなして計画を模擬した）:
  - A: GA14 → PX05 → PX06（`benchmarks/results.md`・`benchmarks/algorithm/README.md` などの公開文書とベンチマークのハーネス）。順序は、PX05 の弱い依存 `(GA14)` と、PX06 の PX05 への依存で決まる。PX06 は PX05 の完了の後の計画で選ばれる。
  - B: PR47（`benchmarks/run-rational.mjs`）。
  - C: GA23 → GA24 → GA21 → GA20（`README.md` を共有する。行は重ならない。GA24 と GA20 は `docs/architecture/01-overview-and-principles.md` も、GA23 と GA20 は `src/runtime/os.c` も共有する。GA20 が直すのはコメントだけ）。順序は優先度・規模・ID で決まり、どの順でもよい。後に実装するほうは、先に入ったコミットの上で行番号を読み直す。
  - D: GA22（Tsuzuri-Reference の PR が主）。
  - `--lanes 3` では PR47 がレーン A に入る。`benchmarks/results.html`（GA14・PX05・PX06）と `std/tensor/*.part`（GA20）は `repo-kb` が読まない（GA26）が、ほかの共有ファイルで同じレーンになるので、レーンは変わらない。
  - GA25・GA26 が todo のままの計画（2026-12-15 の実際の出力）では、10 件が選ばれ、GA25 がレーン C の先頭に入る（GA20 と `src/llvm.rs`・`docs/architecture/03-frontend-and-types.md`・`05-llvm-wasm-and-abi.md` を共有する）。GA26 はどの子チケットともファイルを共有しないが、`--lanes 4` では PR47 と同じレーン B に PR47 の前に並ぶ。ほかのレーンは変わらない。
- **共有の合成ホットスポット**: `docs/benchmarks.md`・`docs/language.md`・`docs/architecture.md`・`_perfs/README.md`・`_features/README.md` は、並列のレーンでは編集しない（`scripts/repo-kb/train.mjs:6-14`、G70）。章の原稿（`docs/language/*.md`・`docs/architecture/*.md`）は各子チケットのコミットで直し、`node scripts/gen-docs.mjs` の再生成と台帳の更新は締めくくりのコミットで 1 回だけ行う。`docs/benchmarks.md` を直す子チケット（GA14・PX05・PX06）のコミットは、統合したブランチで作る。PX05 は、ハーネスの変更をレーン A の作業ツリーで作って統合したブランチへ移し、公開値の差し替えを同じコミットに入れる（実装手順 3）。
- **コミットの単位**: 子チケットごとに 1 つの自己完結したコミットにし、そのコミットでチケットのファイルを `_completed/` へ移す（移したファイルの中の相対リンクも直す）。ほかのチケット（このチケット、Wave 1〜3 のチケット）と台帳から移したファイルへのリンクは、締めくくりのコミットでまとめて直す。同じ行（たとえばこのチケットの依存の行）を並列のレーンが書き換えて衝突しないようにするためである。
- **Tsuzuri-Reference の PR**: GA22 の Reference の PR を最初に出す。改名はすでに Tsuzuri の `main` にあるので、トレインを待たずに検証してマージしてよい（GA22 の D2）。GA21（`docs/compiler/options.md`・`docs/compiler/cli.md`）と GA23（`docs/stdlib/sys/file.md`）の Reference の PR は、その上に重ねる。
- **独立レビュー**: GA23（`src/runtime/os.c` の 3 つのループの要求の上限）は、PR の前に独立したレビュアーのレビューを 1 回受ける（GA23 の進め方）。PR47 が生成コードを直す場合も同じ。
- **CI**: Wave 0 の PR には `ci:full` を付ける。GA23 が `src/runtime/os.c` を変えるうえ、PX05 の `benchmarks/run-build.mjs --quick`・`tests/benchmark_report.mjs` と PX06 の `tests/benchmark_apps.mjs` は `targets.yml` でだけ走り、GA24 の `tests/platforms.mjs` は `targets.yml`・`vscode.yml` でも走るためである。GA24 が足す `ci.yml` の段は、ラベルによらず PR ごとに走る。`docs.yml` も、`docs/`・`README.md`・`std/`・`src/`・`benchmarks/`・`scripts/check-cli-docs.mjs` の変更で走る（GA14・GA20〜GA24・PX05・PX06）。

## 実装手順

1. **変更**: なし。**内容**: 子チケットの状態を確かめ、トレインを計画する。`--exclude` は使わない（D4）。出力に、Wave 0 の子チケットのうち PX06 を除く 8 件がすべて入ることを確かめる。入らなければ `--limit` を上げる。GA25・GA26 が出た場合、GA25 は単独の PR がまだ入っていなければトレインの最初のコミットにし、GA26 は計画の出力のレーン（`--lanes 4` では PR47 と同じレーン B。共有するファイルはない）で入れてよい。ほかの Wave の外のチケットが出たら、このトレインでは実装しない（計画の出力から外す）。**確認**: `git fetch origin`、`node scripts/repo-kb.mjs ticket GA25`、`node scripts/repo-kb.mjs train --limit 10 --lanes 4`。
2. **変更**: 子チケットの各ファイル（レーンの作業ツリー）。**内容**: レーン A〜D で、子チケットごとに 1 つのコミットで実装する。PX05 は before を main のコンパイラで測ってからハーネスを変え、after を専用の計測機で測る（PX05 の手順 1〜5）。PR47 は同じ計測機の A/B から始め、退行が確かめられたときだけ bisect する。GA20 は `std/Tensor.tz` を自分のコミットで作り直す（`node scripts/gen-tensor-operators.mjs`）。GA22 は Reference の PR を先に出す。**確認**: 各子チケットの「確認」の手順と T0〜T1。
3. **変更**: GA14・PX05・PX06 のそれぞれのコミット（統合したブランチ）。**内容**: レーンの作業を統合したブランチに入れ、GA14 → PX05 → PX06 の順にする。PX05 の公開値の差し替え（`benchmarks/results.md`・`benchmarks/results.html`・`benchmarks/algorithm/README.md`・`docs/benchmarks.md`）は PX05 のコミットに入れる。PX05 のコミットが統合したブランチの先頭にあれば `git commit --amend` で、ほかのコミットが上にあれば `git commit --fixup=<PX05 のコミット>` の後に `git rebase --autosquash <統合の起点>` で入れる（Git 2.44 以降は `-i` なしで動く。対話的な rebase は使わない）。PX06 は、PX05 のコミットの後に、統合したブランチで 1 つのコミットにする。**確認**: `git log --oneline <統合の起点>..HEAD` で GA14・PX05・PX06 のコミットがこの順にあり、PX05 の公開値の差し替えが PX05 のコミットの差分にあること。各子チケットの確認の手順。
4. **変更**: なし。**内容**: 統合したブランチで T2 を実行し、GA23 の独立レビューを受ける。**確認**: `cargo clippy --workspace --all-targets -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --workspace`、`sh scripts/check-runtime-includes.sh`、`node tests/platforms.mjs`。
5. **変更**: なし（`target/perf/PW00-after` だけ）。**内容**: Wave 1 の before を測る（D5）。Wave 0 の全コミットを入れた統合したブランチから `cargo build --release --locked` で作ったコンパイラを `target/perf/PW00-compiler/tsuzuri` に写し、Wave 1 の子チケットの「計測対象」のうち、今のハーネスで測れる指標を、PX05 と同じ専用の計測機で測る。PB51 の `cache-evict` と GA16 の同梱構成のサイズは、それぞれのチケットが作る計測なので、各チケットが自分の before を測る。Vulkan のある機械なら、PR49 の GPU の行列積も測る（下の最後のコメントの行）。記録には、PX06 の記録の規約 2 のとおり、ソースの識別（下の `git rev-parse` の 6 つの値）とトレインの PR の番号を書く。`report` の表を、コンパイラの SHA-256・ソースの識別・前後の負荷とともに、このチケットの完了の記録（締めくくりで足す節）に貼る。**確認**:

   ```sh
   node scripts/slot.mjs -- cargo build --release --locked
   mkdir -p target/perf/PW00-compiler && cp target/release/tsuzuri target/perf/PW00-compiler/tsuzuri
   T=target/perf/PW00-compiler/tsuzuri
   shasum -a 256 $T && $T --version && $T toolchain info && git status --porcelain && uptime
   git rev-parse HEAD:src HEAD:crates HEAD:std HEAD:guide HEAD:Cargo.toml HEAD:Cargo.lock
   TSUZURI_ZIG=target/toolchain/zig/zig node benchmarks/run-algorithm.mjs $T \
     --suites deflate,regex,dijkstra --languages tsuzuri --metrics target/perf/PW00-after
   node benchmarks/run-build.mjs $T --out target/perf/PW00-after --sizes 20 \
     --languages tsuzuri --variants build,build-std-warm,build-runtime-cold
   node benchmarks/metrics.mjs size $T --out target/perf/PW00-after --project examples/hello --project examples/io \
     --project benchmarks/algorithm/deflate/tsuzuri --project benchmarks/algorithm/regex/tsuzuri \
     --project benchmarks/algorithm/dijkstra/tsuzuri
   node benchmarks/metrics.mjs process $T --out target/perf/PW00-after
   uptime
   node benchmarks/metrics.mjs report target/perf/PW00-after --baseline target/perf/PX05-after
   # Vulkan のある機械なら: node benchmarks/run-gpu-ops.mjs $T --runs 9 --metrics target/perf/PW00-after
   ```

   PR47 が生成コードを直していなければ、`PX05-after` との時間の差は揺らぎの範囲で、サイズの差は GA23 の `os.c` の変更の分だけのはずである。そうでなければ、原因を確かめてから締めくくる。
6. **変更**: `docs/benchmarks.md`（PR47 の結論と値）、`docs/language.md`・`docs/architecture.md`（再生成）、`_perfs/README.md`、`_features/README.md`、このチケット、子チケットへのリンクを持つチケット。**内容**: Wave 0 の締めくくりのコミット。
   - PR47 の結論と値を、計測機・コミット・コンパイラと clang の版・生データの保存先とともに `docs/benchmarks.md` に書く（PX06 の記録の規約に従う。D16 の 20.204 ms とは計測機が違い、比べられないことも書く）。
   - `node scripts/gen-docs.mjs` を 1 回だけ実行する（GA20・GA21・GA23・GA24 の章の原稿）。
   - 台帳: `_perfs/README.md` の PX05・PX06・PR47 の行と、`_features/README.md` の GA14・GA20〜GA24 の行を `done` にし、`_completed/` のパスへ直す（S4 で PW01 へ移した子チケットの行は `blocked` のままにする）。第6フェーズの節に「Wave ごとの実測」の小節を作り、Wave 0 の基準値の出所（`docs/benchmarks.md` の節へのリンク、このチケットの完了の記録、`target/perf/PW00-after`、ソースの識別と PR の番号）を書く。数値は写さない（PX06 の D6）。
   - 子チケットが `_completed/` へ移したファイルへのリンクを、このチケット・Wave 1〜3 のチケット・台帳・ほかの文書で直す。
   - GA22 の D6（introduction.md）と D8（改名のずれを防ぐ新しい検査のチケットを起票するか）の判断を、このチケットの決定事項に書く（S3）。
   - PW00 を `done` にして `_completed/` へ移す。
   - トレインの PR の説明に、Wave 0 の Tsuzuri-Reference の PR（GA22 と、その上に重ねた GA21・GA23。GA22 の D6 で introduction.md を GA22 の PR から外した場合は、GA25 の修正の後の introduction.md の小さな PR も）と、Reference を変えない子チケットとその理由を書く。

   **確認**: `node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`、`node scripts/repo-kb.mjs build`（警告なし）、`node scripts/repo-kb.mjs verify`、`node scripts/check-pr-ready.mjs`（移したチケットへのリンクを検査する）。
7. **変更**: なし。**内容**: AGENTS.md の CI 節のとおりに PR を作り、`ci:full` を付ける。CI で走らない検査の結果（テスト計画）を PR の説明に書く。**確認**: `gh run list --branch <トレインのブランチ>` のすべてのワークフローが通ること。

## テスト計画

- 統合したブランチで T2（`cargo clippy --workspace --all-targets -- -D warnings`、`cargo nextest run --locked --workspace`、`node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`）と `sh scripts/check-runtime-includes.sh`（GA23 が `src/runtime/os.c` を変える）。Wave 0 の PR には `ci:full` を付ける（設計の CI）。
- 子チケットの検査のうち CI で走らないものは、手元で走らせた結果を PR の説明に書く: `tests/benchmark_algorithm.mjs`（PX05）、`benchmarks/run-rational.mjs`（PR47）、GA23 の大きなファイルの段（macOS で `TSUZURI_OS_LARGE_FILE=1 node scripts/slot.mjs -- node tests/os.mjs target/debug/tsuzuri`）、Tsuzuri-Reference の `check-docs.mjs`（GA22・GA21・GA23。Reference の PR の CI でも走る）。
- PR47 が生成コードを直す場合は、`r64`・`r128` の native と WASM の `-O0`・`-O3` の境界値テストを通す（PR47 のテスト計画）。
- GA24 が `ci.yml` に足す 4 つのスイートは、Wave 0 の PR の CI で初めて走る。製品の不具合で落ちた場合は GA24 の D8 のとおりに扱い（原因ごとに不具合のチケットを起票し、段を外すかを決めて GA24 に記録する）、Wave 0 の中で直せなければ、GA24 のコミットをトレインから外す（`git rebase --onto`。G70）。
- 速度の閾値を共有 CI の合否にしない（AGENTS.md）。

## ドキュメント

- 章の原稿は各子チケットのコミットで直し、`node scripts/gen-docs.mjs` は締めくくりで 1 回だけ実行する: GA20（`docs/language/03-types-and-memory.md`・`05-control-and-expressions.md`、`docs/architecture/01-overview-and-principles.md`・`03-frontend-and-types.md`・`05-llvm-wasm-and-abi.md`）、GA21（`docs/language/01-overview-and-declarations.md`、`docs/architecture/02-build-cache-and-platform.md`）、GA23（`docs/language/02-io-trap-debug-test.md`）、GA24（`docs/architecture/01-overview-and-principles.md`）。`README.md` は GA20・GA21・GA23・GA24 がそれぞれのコミットで直す。
- `docs/benchmarks.md`・`benchmarks/results.md`・`benchmarks/results.html`・`benchmarks/algorithm/README.md` は、GA14・PX05・PX06 がそれぞれのコミットで直す（設計）。PR47 の値は締めくくりで `docs/benchmarks.md` に書く。
- Tsuzuri-Reference（トレインの PR の説明にすべて書く）: GA22（全ページの改名の同期。最初に出す）、GA21（`docs/compiler/options.md`・`docs/compiler/cli.md`）、GA23（`docs/stdlib/sys/file.md`）。GA21・GA23 の PR は GA22 の PR の後に重ねる。GA22 の D6 で introduction.md を GA22 の PR から外した場合は、GA25 の修正の後の introduction.md の小さな PR（GA22 の D6）も書く。PX05・PX06・PR47・GA14・GA20・GA24 は Reference を変えない（各チケットの「ドキュメント」の節にある理由を PR の説明に書く）。

## 受け入れ条件

- [x] 子チケット 9 件が閉じているか、S4 で PW01 へ移してある。PX05・PR47・GA23 は `done` である。ほかは `done` か、理由を記録した `rejected`、または S4 でトレインから外した `blocked`（このチケットの依存と子チケットの表から外し、PW01 の依存と子チケットの表へ移した）で、`rejected` にした子チケットに依存するチケットの依存は、同じコミットで直してある（`node scripts/repo-kb.mjs train` は `rejected` の依存を満たされたとみなさない）。
- [x] ビルド時間の公開値が、他言語と揃えた条件で取り直され、条件と生データの保存先が記録されている（PX05）。
- [x] Wave 1 の before（`target/perf/PW00-after`）が計測機に保存され、その `report` の表と、コンパイラの SHA-256・ソースの識別・PR の番号・前後の負荷が、このチケットの完了の記録にある。
- [x] PR47 の結論と値が `docs/benchmarks.md` にある。
- [x] `_perfs/README.md` の第6フェーズの節に「Wave ごとの実測」の小節があり、Wave 0 の基準値の出所を示している。台帳の PX05・PX06・PR47・GA14・GA20〜GA24 の行が `done`（`rejected` にしたものは `rejected`）で、`_completed/` を指している。S4 で PW01 へ移した子チケットの行は `blocked` のままである。
- [x] Wave 0 の Tsuzuri-Reference の PR（GA22、その後の GA21・GA23）がマージされ、トレインの PR の説明に書いてある。GA22 の Reference の全ページの実行（`reference.yml`、Linux）が通るか、introduction.md を理由付きの例外として決定事項に記録してある（S3）。
- [x] `node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`、`node scripts/repo-kb.mjs build`（警告なし）、`node scripts/repo-kb.mjs verify`、`node scripts/check-pr-ready.mjs` が通り、`ci:full` の CI がすべて通る。

## 落とし穴

- ハーネスの是正はコンパイラの改善ではない。この Wave の値の変化を、施策の効果として報告しない（公開表の注記、コミットメッセージ、PR の説明のどれでも）。
- 高負荷の機械で測った値を公開値にしない。計測は専用の計測機で行う。同じ機械をほかのセッションと共有する場合は、ほかの重い処理が止まっている時間に測り、前後の `uptime` を記録する（`node scripts/slot.mjs` は同時に走る重い処理の数を抑えるだけで、排他にはならない）。負荷の目安は子チケットに従う（PX05 は負荷平均 2 以上の値を公開しない。PR47 は 1 分の負荷平均が 1.0 を超えた試行をやり直す）。
- 計測機の違う値を比べない。`r64` の 20.204 ms（Windows x86-64）と 31.65 ms（Apple M1 Max）の差を、退行とも改善とも書かない（PX06 の規約 8）。
- `--exclude` で Wave の外のチケットを外さない。外したチケットの影響ファイルがロックされ、それと重なる Wave の子チケットまで選ばれなくなる（D4）。
- `target/perf/` は計測機の手元にしかない。Wave 1 の after は PW00-after と同じ計測機で測る（ほかの機械の値とは比べられない）。表はこのチケットの完了の記録に残す。
- `docs/benchmarks.md` の生成ブロック（`benchmark-summary`・`perf-metrics`）を手で直さない。`node benchmarks/metrics.mjs report --publish` も使わない。公開の基準ラン（`docs/benchmarks-data/metrics.json`）を、一部の指標だけの計測で置き換えないためである（D6）。
- Reference の PR は GA22 の後に出す。先に GA21・GA23 の Reference の PR を出すと、変えたページの改名前のコード例で検査が止まる。
- GA16（Wave 1）は、PX06 と同じ `docs/benchmarks.md` の `examples/hello` のサイズの行に構成を書く。PX06 の時点では GA16 は `done` でないので、PX06 が GA16 の進め方 5 と同じ形（Apple の `ld` でリンクする開発構成）で書き、GA16 はその行を書き直さない（PX06 の着手条件、PW01 の設計）。

## 対象外

- Wave 1 以降の施策の実装。
- 全スイートの再計測と、公開の基準ラン（`docs/benchmarks-data/metrics.json`）の置き換え（D6）。
- 本計画で扱わない劣後（`inflate`・`deflate_default`・dijkstra の速度、`binary_trees` など）の調査。
- 自動 ThinLTO の閾値、`--lto` を指定しないときの既定の方式、同梱ツールチェーンでの自動 ThinLTO の有効化。この計画のどのチケットも扱わない（PW03 の対象外）。
- GA25 の修正の内容（GA25 が持つ）と、改名のずれを防ぐ新しい検査の実装（GA22 の D8。締めくくりで起票するかを決めるだけ）。

## 決定事項

- **D1（起票時、委任で決定。既定案）**: 性能改善計画（改訂 2）の Wave 0 を、子チケットとこの親チケットに分けて起票する。親チケットは子チケットすべてに依存し、Wave 1 の子チケットはこの親チケットに依存する。こうすると `node scripts/repo-kb.mjs train` は Wave の順にしかチケットを選ばない。子チケットは 2026-12-15 に 9 件になった（D2）。
- **D2（起票時、委任で決定。2026-12-15 に改めた。既定案）**: 承認の要らない文書の修正 GA20・GA21 に加えて、起票中の検証で見つけた既存の問題のうち、後の Wave の前提になる 3 件を Wave 0 に含める。GA22（Tsuzuri-Reference の KS03〜KS06 の改名の同期。後の Wave の Reference の PR は、例が失敗するページに触れるので、これの後でないと検査に通らない）、GA23（macOS のファイル入出力の修正。データの消失を含み、Wave 1 の PM23・PM22 が同じ `src/runtime/os.c`・`tests/os_runtime.c` を変える前に入れる）、GA24（CI に 4 つのスイートを載せる。PM22 が確認に使う）である。別の調査で起票された GA14（#322 で `main` に入った）も、PX05・PX06 と同じ公開文書を直し、PX05 とは同じ表を直すので Wave 0 に入れ、GA14 → PX05 → PX06 の順にする（PX05 の D7）。どれも承認は要らない。
- **D3（起票時、委任で決定。既定案）**: 性能改善計画（改訂 2）は R-02 のビルド同値テストの設計を Wave 0 に置いていたが、設計は修正と同じ PR49（Wave 1）に置き、Wave 0 では扱わない。PR49 の「設計」と「テスト計画」がそれを持つ。理由: テストは保持リストの共有と同じコミットで入れないと、修正前のコードで落ちるテストになる。設計だけを先に分けても、Wave 0 の基準値には効かない。
- **D4（2026-12-15、委任で決定。既定案）**: Wave の順序は依存だけで決める。次の Wave の子チケットはすべて前の Wave の親に強く依存し（別の調査で起票された GA15〜GA19 も PW00 に依存させ、Wave 1 に入れた。PW01 の D3）、Wave の中の順序は弱い依存で表す（Wave 0 では PX05 の `(GA14)`）。`node scripts/repo-kb.mjs train` の `--exclude` は使わない。理由: `planTrain` は、外したチケットのうち開いているものの影響ファイルをロックし（`scripts/repo-kb/train.mjs:309-315`）、それと重なるチケットを `file_conflict_with_excluded` で外す（`:340-343`）。GA15〜GA17 を Wave の外に置いて外す模擬（PW01 の D3 の前）では、どの Wave でも子チケットの大半が選ばれなかった。Wave の外に残る GA25（最優先の不具合）と GA26（`repo-kb` の解析の漏れ）は、todo のまま計画に出たら、このトレインに含めてよい。GA25 は単独の PR で先に直すのが既定で、トレインに含める場合は最初のコミットにする。そのほかの Wave の外のチケットが計画に出たら、このトレインでは実装しない。
- **D5（2026-12-15、委任で決定。既定案）**: Wave N の before は、前の Wave の親が締めくくりで測る after とする（Wave 1 は `target/perf/PW00-after`、Wave 2 は `PW01-after`、Wave 3 は `PW02-after`）。`target/perf/PX05-before`・`-after` は PX05 自身の比較にだけ使う。理由: PX05 の after は、Wave 0 のコンパイラの変更（PR47・GA23）を含まない main のコンパイラで測る。前の Wave のすべてを含むコンパイラで測った値だけが、次の Wave の効果を分けて示せる。前の Wave の after を測ったコンパイラに含まれない Wave の外のコンパイラの変更が、次のトレインの起点の `main` にある場合の測り直し（`target/perf/PW01-before` など）は、PW01 の着手条件と PW02・PW03 の D4 に書く。
- **D6（2026-12-15、委任で決定。既定案）**: PX06 の D1 の代わりの案（Wave 0 の締めくくりで全スイートを main のコミットで測り直す）は採らない。測り直していない節は、PX06 が出所を注記して残す。`target/perf/PW00-after` は Wave 1 の子チケットの計測対象の指標だけを測り、公開の基準ラン（`docs/benchmarks-data/metrics.json`）は置き換えない。理由: 全スイートの再計測は専用の計測機を長く使い、その値は Wave 1〜3 の変更ですぐ古くなる。Wave 1 の効果を測るのに要るのは、その指標の基準だけである。
- **D7（2026-12-15、委任で決定。既定案）**: 起票時は、`r64` の交互調和累積を、D16 完了時の 20.204 ms から 31.65 ms への退行として扱っていた（性能改善計画（改訂 2）の F-1）。2 つの値の計測機が違う（20.204 ms は Windows x86-64、31.65 ms と公開値 31.284 ms は Apple M1 Max）ので、この Wave では退行の疑いとして扱い、PR47 の同じ計測機の A/B で確かめる（PR47 の D1・D5）。
- **D8（2026-12-15、締めくくりで確定。GA22 の D6 / S3）**: `tatsuya-midorikawa/Tsuzuri-Reference#49` の全ページ実行（`reference.yml`、Linux / ubuntu-24.04、[run 49410737127](https://github.com/tatsuya-midorikawa/Tsuzuri-Reference/actions/runs/49410737127)）は `docs/overview/introduction.md` を含む全 148 ページ（675 プロジェクト・1,252 ネイティブ実行）を通過した。さらに同一バッチトレインの先頭コミットで GA25（Apple clang 21 `-O1` 以上における `@main` `alloca` ホイスト修正）を完了し、macOS arm64 ローカルでも `introduction.md` の通過を確認したため、S3 の例外記録は不要とする。
- **D9（2026-12-15、締めくくりで確定。GA22 の D8）**: 改名ドリフト検出の新規検査チケット（Reference CI での `old-names.mjs` 実行や `docs.yml` への `--reference-dir` 取り込み）の起票は見送り、GA22 に残した 3 本の補助スクリプト（`examples.mjs`・`old-names.mjs`・`bare-names.mjs`）と意図的残存行一覧（D5）を設計材料として保持する。今後の大規模改名または Reference CI 刷新時に改めて判断する。
- **D10（2026-12-15、締めくくりで記録。GA20 の D5・`benchmarks/size.mjs`）**: ユーザー指示に基づき GA20 D5 で `TensorCodec`・`TensorIO` の不要な形式サフィックス（`_npy`・`_st`・`_npz`・`_csv`）を廃止し、`encode`/`decode`/`encode_archive`/`decode_archive`/`save`/`load`/`mmap`/`mmap_entry` 等の統一 API へ整理した。Reference の CI は `main` ブランチのコンパイラに対して検証するため、`docs/stdlib/encoding/tensor-codec.md`・`tensor-io.md` を追従させるフォローアップ `Tsuzuri-Reference` PR は Wave 0 の `main` マージ直後に発行・マージする。あわせて、手順 5 の `benchmarks/metrics.mjs size` で同名プロジェクトディレクトリ（`benchmarks/algorithm/{deflate,regex,dijkstra}/tsuzuri`）が同一ワークロード名 `tsuzuri` へ衝突する問題を `benchmarks/size.mjs`（親ディレクトリ付き識別と `tests/benchmark_report.mjs` 回帰テスト）で解消し、締めくくりコミットに含めた。

## 実装と検証（2026-12-15）

### Wave 0 バッチトレイン構成（全 12 コミット）

- Wave 0 子チケット（9 件）＋ Wave 外随伴チケット（2 件、D4）＋ 締めくくり（1 件）を 1 チケット 1 コミットで構成:
  1. `GA25` — `@main` および未プローブ入口ブロックの `alloca` ホイスト（Apple clang 21 SIGBUS 解消）
  2. `GA23` — `src/runtime/os.c` POSIX 部の `read(2)`/`write(2)` 要求を `TZ_OS_IO_CHUNK`（1 GiB）でチャンク化
  3. `GA24` — `ci.yml` に `cpu_kernels.mjs`・`cpu_dispatch.mjs`・`stack_overflow.mjs`・`bindings.mjs` を追加、`tests/platforms.mjs` で網羅検証
  4. `GA21` — `--lto` 既定・自動 ThinLTO・PB15 文書を PB43 の実装に整合
  5. `GA20` — KS04〜KS06 旧名同期と `TensorCodec`/`TensorIO` サフィックス廃止・アーカイブ API 統合（D5）
  6. `GA22` — `scripts/check-cli-docs.mjs` `STD_PAGES` 5 モジュール追加と Reference 同期完了記録
  7. `GA26` — `scripts/repo-kb/repo.mjs` `expandCell` の任意拡張子・ルート直下追跡ファイル対応
  8. `PR47` — Apple M1 Max 同一計測機 A/B 確定（退行なし・x86-64 未確認）と `run-rational.mjs` `f64` 参考変種追加
  9. `GA14` — ベンチマーク文書の `--no-cache` 明示と手書きビルド比較表のリンク置換
  10. `PX05` — `benchmarks/tsuzuri-cache.mjs` 新設・`build-std-warm` 追加・公開ビルド時間表の再基準化
  11. `PX06` — 記録の規約 8 項目・VSIX 構成差・`regex` 独立 3 試行・`hello` サイズ/RSS 再計測・台帳サマリー刷新
  12. `PW00`（本コミット）— `benchmarks/size.mjs` 重複ワークロード名解消、`docs/benchmarks.md` へ PR47 結論と基準値を追記、`docs/language.md`・`docs/architecture.md` 一括再合成、`_perfs/README.md`・`_features/README.md` 台帳更新・`Wave ごとの実測` 追加、移動済み 12 チケットへの相対リンク一括更新、`PW00-after` ベースライン記録

### `Tsuzuri-Reference` の同期状況

- マージ済み PR:
  - `tatsuya-midorikawa/Tsuzuri-Reference#49`（GA22、`c2911d8`）: KS03〜KS06 全 148 ページ同期、Linux `reference.yml` 全ページ実行（[run 49410737127](https://github.com/tatsuya-midorikawa/Tsuzuri-Reference/actions/runs/49410737127)）通過
  - `tatsuya-midorikawa/Tsuzuri-Reference#50`（GA21、`704b68d`）: `docs/compiler/options.md`・`docs/compiler/cli.md` 更新
  - `tatsuya-midorikawa/Tsuzuri-Reference#51`（GA23、`7502997`）: `docs/stdlib/sys/file.md` 更新
- フォローアップ PR（Wave 0 の `main` マージ直後に発行・マージ）:
  - GA20 D5（`TensorCodec`/`TensorIO` サフィックス廃止）に伴う `docs/stdlib/encoding/tensor-codec.md`・`tensor-io.md` 同期（Reference CI が `main` のコンパイラで検証するため。D10）
- Reference 未変更チケット: PX05・PX06・PR47・GA14（ベンチマーク・計測記録のみ、Reference に該当数値なし）、GA24（CI 設定のみ）、GA25・GA26（コンパイラ内部修正・`repo-kb` ツール修正のみ）

### Wave 1 向けベースライン計測（`target/perf/PW00-after`）

- **計測日**: `2026-12-15`
- **計測機**: Apple M1 Max（10 コア: 8P+2E、`arm64`）、macOS、`cpu_mode: generic`
- **コンパイラ**: `target/perf/PW00-compiler/tsuzuri`（PR `#324`、クリーン作業ツリー `dirty: false`）
  - **版**: `tsuzuri 2026.12.14+stable.1`
  - **SHA-256**: `461ed61237125200d08a014e71bacae8d42afadb4f00ecc057b87abf98294c78`
  - **6 つのソースツリー識別**（`git rev-parse HEAD:src HEAD:crates HEAD:std HEAD:guide HEAD:Cargo.toml HEAD:Cargo.lock`、記録の規約 2）:
    - `src`: `c3a9e264927fbd6a01bc4d0af1f2f4e1b25c3d7e`
    - `crates`: `a7abb7838c09ebd02b420effc45cefb622609a94`
    - `std`: `6c74c7d420b61532505388425b8a8f2ec82ab84a`
    - `guide`: `99f96874e6acde8d434b0a7ad795a3dddecb646e`
    - `Cargo.toml`: `34233528ee5ec5a076e76ff4961444fa13f694ed`
    - `Cargo.lock`: `cc9a51e3395a56916ccf890a39198987f21bf659`
- **`tsuzuri toolchain info` 要約**: `distribution: none`、`TSUZURI_CLANG: path /usr/bin/clang (Apple clang version 21.0.0 (clang-2100.4.1.1))`、`node: v20.19.6`
- **前後の負荷（`uptime`）**: algorithm + build 開始時 `11:20`（`8.26 22.99 77.72`）、size + process 開始時 `11:35`（`28.73 28.10 42.96`）→ 終了時 `11:40`（`14.52 18.27 33.56`）
- **生データ保存先**: `target/perf/PW00-after`（`algorithm.jsonl`・`build.jsonl`・`size.jsonl`・`process.jsonl`・`projects.json`）

#### `PW00-after` vs `PX05-after` 比較サマリー（`node benchmarks/metrics.mjs report target/perf/PW00-after --baseline target/perf/PX05-after`）

- 実行速度（`wall_time`）・ピーク RSS・実行ファイルサイズ（`executable_bytes`）・`rodata_bytes`・ビルド時間（`build-std-warm`・`build-runtime-cold`・`build`）はすべて揺らぎの範囲（`差なし`）。
- `text_bytes` のわずかな増加（`deflate` `+76 B`、`dijkstra` `+76 B`、`regex` `+12 B`）はすべて GA23 の `src/runtime/os.c`（`TZ_OS_IO_CHUNK` 1 GiB チャンクループ）によるもので、Mach-O ページ境界未満のため `executable_bytes` は 0 バイト差。

##### アルゴリズム（`algorithm/*`、`tsuzuri`）

| 種目 | variant | opt | 指標 | `PX05-after` 中央値 | `PW00-after` 中央値 | after/before | 広がり | 判定 |
| --- | --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| `algorithm/deflate` | default | O3 | executable_bytes (bytes) | 191336 | 191336 | 1.000 | 0 | 差なし |
| `algorithm/deflate` | default | O3 | text_bytes (bytes) | 106552 | 106628 | 1.001 | 0 | 悪化（GA23 `os.c` +76 B） |
| `algorithm/deflate` | strip | O3 | executable_bytes (bytes) | 184344 | 184344 | 1.000 | 0 | 差なし |
| `algorithm/deflate-build (955)` | build-cold | O0 | wall_time (ms) | 291.384 | 287.666 | 0.987 | 176.664 | 差なし |
| `algorithm/deflate-build (955)` | build-cold | O3 | wall_time (ms) | 1937.072 | 1912.638 | 0.987 | 214.579 | 差なし |
| `algorithm/deflate-compress-default (1048576)` | default | O3 | wall_time (ms) | 9.522 | 9.377 | 0.985 | 0.912 | 差なし |
| `algorithm/deflate-compress-fast (1048576)` | default | O3 | wall_time (ms) | 2.113 | 2.076 | 0.982 | 0.251 | 差なし |
| `algorithm/deflate-decompress (1048576)` | default | O3 | wall_time (ms) | 0.904 | 0.884 | 0.978 | 0.162 | 差なし |
| `algorithm/dijkstra` | default | O3 | executable_bytes (bytes) | 141448 | 141448 | 1.000 | 0 | 差なし |
| `algorithm/dijkstra` | default | O3 | text_bytes (bytes) | 82360 | 82436 | 1.001 | 0 | 悪化（GA23 `os.c` +76 B） |
| `algorithm/dijkstra` | strip | O3 | executable_bytes (bytes) | 134744 | 134744 | 1.000 | 0 | 差なし |
| `algorithm/dijkstra-build (733)` | build-cold | O0 | wall_time (ms) | 293.524 | 256.851 | 0.875 | 100.400 | 差なし |
| `algorithm/dijkstra-build (733)` | build-cold | O3 | wall_time (ms) | 811.428 | 681.943 | 0.840 | 278.562 | 差なし |
| `algorithm/dijkstra-sssp (1048576)` | default | O3 | wall_time (ms) | 4.276 | 4.164 | 0.974 | 0.203 | 差なし |
| `algorithm/dijkstra-bidir (1048576)` | default | O3 | wall_time (ms) | 5.546 | 5.563 | 1.003 | 0.286 | 差なし |
| `algorithm/regex` | default | O3 | executable_bytes (bytes) | 225944 | 225944 | 1.000 | 0 | 差なし |
| `algorithm/regex` | default | O3 | text_bytes (bytes) | 159800 | 159812 | 1.000 | 0 | 悪化（GA23 `os.c` +12 B） |
| `algorithm/regex` | strip | O3 | executable_bytes (bytes) | 217864 | 217864 | 1.000 | 0 | 差なし |
| `algorithm/regex-build (1684)` | build-cold | O0 | wall_time (ms) | 440.021 | 341.113 | 0.775 | 135.960 | 差なし |
| `algorithm/regex-build (1684)` | build-cold | O3 | wall_time (ms) | 2862.083 | 2732.377 | 0.955 | 289.418 | 差なし |
| `algorithm/regex-dfa (1048576)` | default | O3 | wall_time (ms) | 3.190 | 3.151 | 0.988 | 0.314 | 差なし |
| `algorithm/regex-captures (1048576)` | default | O3 | wall_time (ms) | 0.583 | 0.566 | 0.971 | 0.019 | 差なし |
| `algorithm/regex-prefilter (1048576)` | default | O3 | wall_time (ms) | 0.377 | 0.361 | 0.958 | 0.211 | 差なし |

##### ビルド時間（`build/synthetic (20)`・`build/examples/hello`、`tsuzuri`）

| 種目 | variant | target | opt | 指標 | `PX05-after` 中央値 | `PW00-after` 中央値 | after/before | 広がり | 判定 |
| --- | --- | --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| `build/synthetic (20)` | build-std-warm | native | O0 | wall_time (ms) | 254.260 | 305.729 | 1.202 | 75.921 | 差なし |
| `build/synthetic (20)` | build-std-warm | native | O3 | wall_time (ms) | 708.334 | 694.593 | 0.981 | 281.994 | 差なし |
| `build/synthetic (20)` | build-std-warm | wasm32 | O0 | wall_time (ms) | 211.469 | 229.190 | 1.084 | 64.384 | 差なし |
| `build/synthetic (20)` | build-std-warm | wasm32 | O3 | wall_time (ms) | 588.058 | 564.630 | 0.960 | 165.267 | 差なし |
| `build/synthetic (20)` | build-runtime-cold | native | O0 | wall_time (ms) | 698.919 | 738.724 | 1.057 | 130.986 | 差なし |
| `build/synthetic (20)` | build-runtime-cold | native | O3 | wall_time (ms) | 1449.624 | 1419.395 | 0.979 | 208.608 | 差なし |
| `build/synthetic (20)` | build-runtime-cold | wasm32 | O0 | wall_time (ms) | 532.984 | 516.493 | 0.969 | 81.731 | 差なし |
| `build/synthetic (20)` | build-runtime-cold | wasm32 | O3 | wall_time (ms) | 919.921 | 843.026 | 0.916 | 594.252 | 差なし |
| `build/synthetic (20)` | build | native | O0 | wall_time (ms) | 393.493 | 348.546 | 0.886 | 98.733 | 差なし |
| `build/synthetic (20)` | build | native | O3 | wall_time (ms) | 1005.869 | 957.638 | 0.952 | 209.863 | 差なし |
| `build/examples/hello` | build-std-warm | native | O0 | wall_time (ms) | 267.487 | 237.355 | 0.887 | 107.076 | 差なし |
| `build/examples/hello` | build-std-warm | native | O3 | wall_time (ms) | 436.084 | 344.502 | 0.790 | 177.918 | 差なし |
| `build/examples/hello` | build-std-warm | wasm32 | O0 | wall_time (ms) | 240.195 | 187.087 | 0.779 | 197.856 | 差なし |
| `build/examples/hello` | build-std-warm | wasm32 | O3 | wall_time (ms) | 410.595 | 300.775 | 0.733 | 175.261 | 差なし |
| `build/examples/hello` | build-runtime-cold | native | O0 | wall_time (ms) | 633.582 | 582.428 | 0.919 | 183.150 | 差なし |
| `build/examples/hello` | build-runtime-cold | native | O3 | wall_time (ms) | 906.042 | 679.235 | 0.750 | 382.220 | 差なし |
| `build/examples/hello` | build | native | O0 | wall_time (ms) | 250.841 | 208.790 | 0.832 | 152.962 | 差なし |
| `build/examples/hello` | build | native | O3 | wall_time (ms) | 429.191 | 377.949 | 0.881 | 169.043 | 差なし |

##### サイズ・プロセス新規ベースライン（`PW00-after`、`size/*`・`process/examples/hello`）

| 種目 | variant | target | opt | `executable_bytes` / `wasm_bytes` | `text_bytes` | `rodata_bytes` |
| --- | --- | --- | --- | ---: | ---: | ---: |
| `size/hello` | default | native | O0 | 70,360 B | 17,476 B | 274 B |
| `size/hello` | default / strip | native | O3 | 34,776 B / 33,944 B | 9,552 B | 400 B |
| `size/hello` | strip | native | Oz | 33,896 B | 5,448 B | 354 B |
| `size/io` | default | native | O0 | 124,104 B | 69,776 B | 1,472 B |
| `size/io` | default / strip | native | O3 | 69,656 B / 67,912 B | 28,332 B | 486 B |
| `size/io` | strip | native | Oz | 67,944 B | 18,244 B | 1,642 B |
| `size/deflate/tsuzuri` | default / strip | native | O3 | 191,336 B / 184,344 B | 106,628 B | 23,698 B |
| `size/deflate/tsuzuri` | strip | native | Oz | 151,352 B | 83,988 B | 24,506 B |
| `size/regex/tsuzuri` | default / strip | native | O3 | 225,944 B / 217,864 B | 159,812 B | 12,658 B |
| `size/regex/tsuzuri` | strip | native | Oz | 184,872 B | 129,364 B | 13,342 B |
| `size/dijkstra/tsuzuri` | default / strip | native | O3 | 141,448 B / 134,744 B | 82,436 B | 11,610 B |
| `size/dijkstra/tsuzuri` | strip | native | Oz | 118,264 B | 59,540 B | 12,554 B |

| `process/examples/hello` variant | target | opt | `wall_time` (ms) | `peak_rss` (bytes) | 成果物サイズ |
| --- | --- | --- | ---: | ---: | ---: |
| `build` | native | O0 | 229.624 | 47,464,448 | 70,360 B |
| `build` | native | O3 | 445.643 | 44,433,408 | 34,776 B |
| `build-object` | native | O3 | 453.035 | 44,302,336 | 10,592 B |
| `build-wasm` | wasm32 | O3 | 280.404 | 43,859,968 | 8,146 B |
| `check` | native | none | 84.661 | 39,927,808 | – |
| `execute` | native | O0 | 20.681 | 1,851,392 | – |
| `execute` | native | O3 | 22.916 | 1,835,008 | – |

### 締めくくり静的ゲート検証

- `TSUZURI_BIN=target/debug/tsuzuri node scripts/gen-docs.mjs --check`: `11 blocks checked, 0 stale`
- `TSUZURI_BIN=target/debug/tsuzuri node scripts/check-cli-docs.mjs`: `4 checks, 0 failed`
- `node scripts/repo-kb.mjs build` / `verify`: `tickets=576 decisions=72 modules=183 diagnostics=89 tests=505 docs=6 warnings=0`、`fresh`
- `node scripts/check-guide-lite.mjs`: `87 references checked, 0 failed`
- `TSUZURI_BIN=target/debug/tsuzuri node scripts/check-pr-ready.mjs --base origin/main`: `14 checks passed`（133 changed files）
- `node scripts/repo-kb.mjs train --limit 10 --lanes 4`: Wave 1 子チケット 10 件（`PB46`・`PR49`・`PM23`・`PB51`・`PM22`・`GA15`〜`GA19`）が 3 つの非競合レーンでアンロックされることを確認
