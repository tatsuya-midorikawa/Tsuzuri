# PB50: ThinLTO の分割を細かくし、1 行の編集の後の `-O3` 再ビルドで作り直す範囲を減らす

| 項目 | 内容 |
| --- | --- |
| ID | PB50 |
| 分類 | ビルド速度（再ビルド。`-O2`・`-O3` の ThinLTO のコード生成ユニットの分割の粒度と、編集の後に作り直す範囲） |
| 優先度 | P3（効果は推定（1.1 s → 0.5〜0.8 s）。効くのは ThinLTO を使うビルド（system clang の自動 ThinLTO と、明示の `--lto thin`）だけで、VSIX の同梱ツールチェーンの既定の `-O3` には効かない。無変更の再ビルド（21 ms）とプロジェクト横断の共有は既存のキャッシュが担っている。既定の出力が変わるので承認が要る） |
| 規模 | L（Phase 1 の同じ仕事の比較ベンチマークと内訳は M、Phase 2 の分割の規則の変更は L） |
| 依存 | [PW02](_completed/PW02-wave2-runtime-and-formatter-measures.md), [PX05](_completed/PX05-benchmark-cache-conditions-and-build-rebaseline.md), [PB13](_completed/PB13-parallel-thinlto-and-lto-cache.md), [PB20](_completed/PB20-dependency-package-analysis-and-object-cache.md), ([PB49](PB49-dominant-codegen-unit-deterministic-split.md)), ([PB48](PB48-numeric-runtime-family-partition-for-embedded-builds.md)) |
| 後続 | [PW03](PW03-wave3-conditional-measures-after-remeasurement.md) |
| 関連 | [PB07](_completed/PB07-incremental-codegen.md), [PB15](_completed/PB15-deduplicate-identical-generated-functions.md), [PB17](_completed/PB17-pre-analysis-build-cache-short-circuit.md), [PB38](_completed/PB38-warm-build-canonicalize-hoisting-and-output-stat-memo.md), [PR53](PR53-closed-world-dyn-devirtualization.md), [PB51](_completed/PB51-whole-build-cache-evict-scans-metadata-on-every-store.md), [GA17](../_features/_completed/GA17-macos-xcrun-shim-tool-memo-ignores-selected-clang.md), [GA18](../_features/_completed/GA18-cache-lock-left-by-interrupted-store-blocks-key-for-thirty-days.md), [GA21](../_features/_completed/GA21-language-docs-call-lto-full-the-default-despite-auto-thinlto.md) |
| 親 | [PW03](PW03-wave3-conditional-measures-after-remeasurement.md) |
| 状態 | todo |
| 起票 | 2026-12-14（性能改善計画（改訂 2）の独立検証に基づく起票。HEAD `81f331fe`）。2026-12-15 に、独立したレビュアーのレビューと、それに基づく修正を受けた |
| 承認 | 要（D1: 分割の規則はキャッシュの状態によらず常に同じにするので、キャッシュのないコールドのビルドも含めて既定の出力が変わる。unit のキーの数が増える（キャッシュキーの契約）。PB13 の実行性能ゲート（S2）とコールドのビルドの非退行（S3）が条件。Phase 1 の比較ベンチマークと内訳は承認不要） |
| 改善する劣位 | regex の `Main.tz` の 1 行（`let sep`）を編集した後の `-O3` 再ビルドが 1,115〜1,178 ms かかり、そのうち `tool.clang` が 647〜678 ms を占める（system clang、自動 ThinLTO、unit と ThinLTO のキャッシュあり、高負荷下の実測）。フロントエンド・emit・リンクの下限（コメントだけの編集で全キャッシュに当たった deflate で 336 ms）を除いた残りの大部分が Clang の作り直しである。同じ仕事で他言語と比べる `-O3` の編集後の再ビルドの公開ベンチマークもない（`docs/benchmarks.md` の多言語の表は `-O0` の編集だけ） |
| 手本にする既存実装 | IR の大きさだけで決める決定的な分割: `src/driver/units.rs` の `thinlto_buckets`（PB37。ホストのコア数を使わない）。分割の規則と、編集で名前が動かない改名: `src/llvm_split.rs`（PB07。`m.<module>` とハッシュのバケット、通し番号の名前を本文のハッシュで改名）。全体の事実を unit のキーに入れる前例: PR36 の到達ビット（`src/llvm_split.rs:98-101`、`src/driver/units.rs:497` の `unit_key`）。決定性の検査: `tests/lto.rs:1891`・`:1972`。ベンチマークの系列と検査: `benchmarks/run-build.mjs` の `build-edit-body`（`editModule`、`:123-135`）と `tests/benchmark_report.mjs` の `VARIANTS` の検査 |
| 主な影響ファイル | `src/driver/units.rs`, `src/llvm_split.rs`, `src/cache.rs`, `src/driver.rs`, `tests/lto.rs`, `benchmarks/run-build.mjs`, `tests/benchmark_report.mjs`, `docs/language/01-overview-and-declarations.md`, `docs/architecture/02-build-cache-and-platform.md` |
| 計測対象 | 新設する「1 関数本体編集後の `-O3` 再ビルド」（`benchmarks/run-build.mjs` の `build-edit-body` の `-O3`。合成 20・200 モジュールで、C・C++（`make -j` の増分。ccache も記録してよい）、Rust（`CARGO_INCREMENTAL=1` と既定の両方）、Go（温まった `GOCACHE`）と同じ仕事で比べる）。algorithm の regex（`Main.tz` と `RegexEngine.tz` の関数本体の編集）と deflate（`Deflate.tz` の関数本体と `Main.tz` の 1 行）の編集後の `-O3` 再ビルド（`run-build.mjs` に足す系列）。非退行の確認として、コールドの `-O3` ビルド（`run-build.mjs` の `build-std-warm` と `run-algorithm.mjs`。PX05 の条件）、実際に unit に分かれるワークロードの実行時間（PB13 の実行性能ゲート）、`__text` の大きさ、`<cache>/units`・`<cache>/thinlto` の項目の数と大きさ |

## 実装者向け早見

- 範囲: Phase 1（承認不要）で、`-O3` の編集後の再ビルドを他言語と同じ仕事で比べるベンチマークを足し、再ビルドで作り直す unit・ThinLTO のバックエンド・リンクの内訳を測る。Phase 2（D1 の承認の後）で、編集が届く範囲が小さくなるように ThinLTO の分割の規則を細かくする。分割はキャッシュの状態やコア数によらず常に同じにする。
- 計画の初版の「関数単位の `-O3` のキャッシュで 30〜50 ms」は採らない。関数単位の `-O3` のオブジェクトは、インライン化した呼び出し先と呼び出し側の最適化に依存するので、普通の `-O3` と同じ出力にならない。編集があればフロントエンドだけで 190〜330 ms かかる。
- 効く範囲: ThinLTO を使うビルドだけである。HEAD では同梱ツールチェーンが自動 ThinLTO から外れている（`src/driver.rs:2265-2269` の `is_llvm_clang_tool` が `ToolSource::Bundled` で偽を返す）ので、VSIX の既定の `-O3` は単一モジュールで、本チケットの効果は出ない。効くのは system clang の構成（自動 ThinLTO）と、明示の `--lto thin`（同梱ツールチェーンでは Distributed ThinLTO）に限られる。
- Wave: 本チケットは Wave 3 の子チケットで、親は PW03。実装は Wave ごとに進め、各 Wave は 1 つのバッチトレインの PR（AGENTS.md の CI 節、G70）にまとめる。子チケットごとに 1 つの自己完結したコミットを作り、最後に PW03 の締めくくりのコミットを置く。本チケットは Wave 2 の親 PW02 に依存するので、`node scripts/repo-kb.mjs train` は Wave 2 が閉じてから本チケットを選ぶ。Wave 3 は Wave 2 の後の再計測で取捨選択する（PW03 の D1）。Wave 3 では、`src/driver/units.rs`・`src/llvm_split.rs`・`src/driver.rs` などを共有する子チケットと同じレーンに入る（レーンの構成は PW03 の設計）。レーンの中では PB49 → PB48 → 本チケットの順に進め、この順は依存の欄の弱い依存（半角の括弧）で `repo-kb train` に伝える（弱い依存は着手を止めない。理由は着手条件）。分割の規則を PB49 と共有する。
- Phase 1 だけで止まる場合の状態は D6 による（S1 に当たれば Phase 1 を入れて `done`、D1 の承認が得られなければ `blocked`）。
- 最初に読む: ① `src/llvm_split.rs:1-25`（分割の規則）・`:2273-2290`（バケットの上限の適用） ② `src/driver/units.rs:113-140`（`AUTO_THINLTO_MIN_BYTES`・`thinlto_buckets`）・`:455-500`（unit のキー） ③ `src/driver.rs:5516-5545`（自動 ThinLTO の判定）・`:8952-9026`（ThinLTO のキャッシュのリンクの引数） ④ `src/cache.rs:649-679`（`unit_key_prefix`） ⑤ `tests/lto.rs:1891-2100` ⑥ `benchmarks/run-build.mjs:13-23`・`:123-135`・`:375-440`（系列、`editModule`、キャッシュを持つ系列の準備）。

## 目的

1 関数本体の編集の後の `-O3` 再ビルドを、regex（`Main.tz` の編集）で約 1.1 s から約 0.5〜0.8 s（推定。約 1.4〜2.2 倍）にする（ThinLTO を使うビルド）。コールドの `-O3` ビルドと実行性能を退行させない。あわせて、`-O3` の編集後の再ビルドを他言語と同じ仕事で比べる公開ベンチマークを作る。

## 着手条件と停止条件

### 着手条件

- PW02 が `done` で、Wave 2 の after（`target/perf/PW02-after`）が記録されていること。PW03 の取捨選択で、本チケットを進めると決まっていること。
- PB49（支配的なユニットの決定的な分割）と PB48 のそれぞれが、Phase 1 を終えている（`done`・`rejected`、または承認待ちの `blocked`）か、PW03 の取捨選択で Wave 3 から外れていること。順序の理由は次のとおりで、依存の欄の弱い依存で表す。
  - PB49: 本チケットの規則は PB49 の規則の上に重ねる（D3）。分割の規則を 1 つにするため、PB49 を先に入れる（PB49 の D6）。PB49 が承認待ちの `blocked` なら、本チケットの Phase 2 は PB49 の D1 の判断を待つ（Phase 1 は進めてよい）。PB49 の Phase 1 の再計測の記録（ユニットごとの費用、支配ユニットの内訳、編集の後の再ビルド）を、本チケットの Phase 1 の出発点にする。
  - PB48: system clang の構成で、ThinLTO のリンクの入力の `numeric` のオブジェクト（族の集合）を変える。本チケットの before と after を、その後の同じ状態で測る。どちらも `src/driver.rs` を変える。
- PB46（Wave 1）の後は支配的なユニットが縮む（PB46 の実測モデルで regex の bitcode 485,440 → 154,928 B）ので、起票時の値は取り直す。
- Phase 2: D1 の承認（または委任による決定）が記録されていること。
- before を `target/perf/PB50-before` に保存していること。計測は専用の計測機で、負荷のない状態で行う（標本は 9 以上。GUIDE §14）。

### 停止条件

- **S1**: Phase 1 の内訳で、編集した unit の ThinLTO の前段（pre-link）と、無効になったモジュールの ThinLTO のバックエンドの合計が、再ビルドの壁時計時間の半分に満たない場合。分割を細かくして縮むのはその部分だけなので、Phase 2 に進まず結果を記録する（D6）。
- **S2**: 新しい分割で、実際に unit に分かれるワークロードのランタイムベンチマークのどれか 1 つが、今の分割より有意に遅くなる場合（9 標本以上を交互に測り、標本の範囲が重ならない遅れ。PB13 の実行性能ゲート。モジュールをまたぐインライン化は ThinLTO の import の閾値に制限される）。既定にしない。
- **S3**: regex・deflate・dijkstra（`run-algorithm.mjs`）と合成 20・200 モジュール（`run-build.mjs` の `build-std-warm`）のコールドの `-O3` ビルドが、before の標本の範囲を超えて遅くなる場合。どちらも PX05 の条件（std とランタイムのキャッシュは warm、プロジェクトはコールド）で、既定の経路を測る。`build`（`--no-cache`。埋め込みランタイムの既定でない経路）の値は参考に記録するだけにする。
- **S4**: unit の分け方（unit の名前・本文の SHA-256・鍵）か実行ファイルが、キャッシュの状態（空・温まった。温まったキャッシュは 1 回ビルドしたキャッシュから whole-build の項目だけを消したもので、テスト計画の「決定性」で定める）、`TSUZURI_THREADS`、ホストのコア数で変わる場合（PB37・PB43 の停止条件 S2 と同じ決定性の条件）。`--no-cache` は HEAD でも埋め込みランタイムの経路になり、IR と実行ファイルが変わる（`src/driver.rs:4391-4401`。dijkstra の `-O3` でキャッシュあり 141,448 B、`--no-cache` 158,040 B）ので、比べるのはキャッシュあり同士にする。
- **S5**: 閾値をまたがない 1 関数本体の編集で、その関数を含む unit 以外の unit の本文が変わる場合（境界が編集で動く。編集の局所性の破れ）。閾値（IR の大きさによるバケットの数の段階など）をまたぐ編集で作り直す unit の数は、テスト計画で記録する。

## 現状と計測

### 既存のキャッシュ（計画の初版が提案したものの大部分は既にある）

| 仕組み | 内容 | 根拠 |
| --- | --- | --- |
| ビルドの成果物のキャッシュ（PB17・PB38） | 無変更の再ビルドは解析の前に成果物を返す。regex `-O3` で 21.1 ms、合成 200 モジュールで 31.0 ms | 起票時の実測、`docs/benchmarks.md:328` |
| unit のキャッシュ（PB07・PB13） | `<cache>/units/` に、`-flto=thin` の bitcode の unit を内容のキーで保存する。キーは `unit_key_prefix`（引数・環境・Clang の識別・PGO のプロファイル。`src/cache.rs:649-679`）と、unit の本文と到達ビット（`src/driver/units.rs:497`） | コード |
| プロジェクト横断の共有（PB20） | unit のキーにプロジェクトのパスを含めないので、同じ依存パッケージの unit は別のプロジェクトでも当たる | PB20 の Phase 2 |
| ThinLTO のバックエンドのキャッシュ（PB13） | `<cache>/thinlto/` を、macOS の ld では `-Wl,-cache_path_lto`、lld では `--thinlto-cache-dir`（`cache_size_bytes=1073741824`）でリンカーに渡す（`src/driver.rs:8952-9026`）。PGO のときはプロファイルごとに分ける（`src/cache.rs:1579`） | コード。1 回のビルドで `llvmcache-*` が 14 個できた |
| 掃除 | 上限 2 GiB・未使用 30 日（`src/cache.rs:2052-2053`）。unit のキャッシュは保存したビルドだけが 10 分ごとに掃除する（`UNIT_EVICT_INTERVAL_MS`、`:24`）。whole-build と `runtime/` の掃除は PB51（Wave 1）が同じ間隔つきの方式にする | コード |

### 分割の規則（HEAD `81f331fe`）

- `src/llvm_split.rs:6-9`: 関数 `@tz.fn.<module>.<name>` は unit `m.<module>` に置く。ランタイムと型の名前の補助関数は、名前のハッシュで選ぶ汎用のバケット `g.<16 進>` に置く。生成された関数（ラムダ、総称関数の実体）は、使う関数がすべて同じ unit にあればそこに、なければバケットに置く。
- `src/driver/units.rs:127-135` の `thinlto_buckets`: IR が 2 MB 未満で（モジュールのバケット 8、汎用のバケット 4）、4 MB 未満で（16、8）、それ以上で（64、16）。ソースのモジュールの数が上限を超えると、モジュールをハッシュでバケットに束ねる（`src/llvm_split.rs:2280-2282`）。そのとき 1 つのモジュールを編集すると、同じバケットのモジュールも作り直す。IR の大きさが 2 MB・4 MB をまたぐ編集では、バケットの数が変わり、多くの unit を作り直す。
- 1 つのソースのモジュールは、必ず 1 つの unit に入る（モジュールの中を分ける規則はない）。
- 自動 ThinLTO（PB43）: `--lto` を指定しない `-O2`・`-O3` で、剪定後の IR が 192 KiB 以上（`AUTO_THINLTO_MIN_BYTES`、`src/driver/units.rs:121`）なら ThinLTO にする（`src/driver.rs:5516-5535`）。同梱ツールチェーンは外れる（`:2265-2269`）。なお、`docs/architecture/02-build-cache-and-platform.md:20` は自動 ThinLTO の対象のリンカーに「同梱ランチャー」を挙げており、コードと合わない。この食い違いは [GA21](../_features/_completed/GA21-language-docs-call-lto-full-the-default-despite-auto-thinlto.md)（Wave 0）が HEAD の動作に合わせて直すので、本チケットは GA21 の後の記述を前提にする。

### 計測（起票時の調査）

条件: 2026-12-14、HEAD `81f331fe`、`target/release/tsuzuri`（`2026.12.14+stable.1`）、Apple M1 Max、`/usr/bin/clang`（Apple clang 21）、`-O3 --cpu generic --no-kg`、ランタイムキャッシュは温めた状態。時間は複数の計測が重なった高負荷下（負荷平均 9〜44）で測った。絶対値は暫定で、専用の計測機で取り直す。

| ワークロード | 結果 |
| --- | --- |
| regex、無変更の再ビルド | 21.1 ms |
| regex、`Main.tz` の 1 行（`let sep`）の編集の後、自動 ThinLTO（unit・ThinLTO のキャッシュあり） | 1,115〜1,178 ms（うち `tool.clang` 647〜678 ms） |
| 同じ編集、`--lto full`（単一モジュール） | 3,420 ms（うち `tool.clang` 3,129 ms） |
| deflate、コメントだけの編集（すべての unit と ThinLTO のキャッシュに当たる） | 336 ms（cache 57.9、check 24.2、emit 38.1、units 14.8、リンクの `tool.clang` 56.8 ms） |
| 編集の後の Clang 以外の段（cache・parse・check・specialize・ownership・emit） | 190〜330 ms |
| regex の unit の構成 | 10 個、合計 1,120,606 B。最大 535,434 B（47.8%）、次 263,684 B（23.5%）。最大の unit の ThinLTO の前段はユーザー CPU 0.46〜0.48 s。コールドの ThinLTO のリンクは 2.35〜2.68 s（ユーザー CPU 2.96〜2.97 s） |
| deflate の unit の構成 | 10 個、合計 746,333 B。最大 457,896 B（61.4%、前段 0.46 s）。ただし 54,352 B の `u00000` の前段が 0.61 s で、IR の大きさはコンパイル時間の代わりにならない |
| regex を単一モジュールで `-O3`（`clang -O3 -ftime-trace`） | 3.57 s（ユーザー CPU 3.16 s）。Optimizer 2,049 ms、CodeGen 1,467 ms。関数ごとの最適化は `RegexEngine.compile` 551.6 ms、`Main.main` 178.3 ms、`$builtin.FixedArray.init.8` 160.8 ms |

- regex のソースは `Main.tz`（7,734 B）と `RegexEngine.tz`（65,670 B）で、`RegexEngine.tz` の関数本体の編集の後の再ビルドは測っていない（未計測）。支配的な unit の前段とバックエンドを作り直すので、最も遅い場合になる見込みである。1 つの関数の最適化（`RegexEngine.compile` の 552 ms）は、どう分割しても並列にできない。
- 支配的な unit の中身（2026-12-15 の確認。unit のキャッシュの bitcode を `llvm-dis` で読んだ。PB49 の現状と計測）: deflate の最大の unit（bitcode 410,864 B）は `Deflate` と `Main` の関数を持つ。deflate のモジュール（関数の名前から数えて 12 個）はバケットの上限 8 を超え、`Deflate` と `Main` が同じバケットに入る。そのため deflate の `Main.tz` の 1 行の編集でも、この unit を作り直す（候補 a の効果が最も出る編集）。regex の `Main` は別の unit（98,688 B）にある。
- Clang の起動の固定費: unit 1 つにつき cc1 の準備に約 8 ms の CPU 時間と、プロセスの起動に約 7 ms（PB07 の測定）。
- 650 ms の `tool.clang` の内訳（どの unit の前段を作り直したか、ThinLTO のバックエンドを何モジュール作り直したか、thin link とネイティブのリンクの時間）は測っていない（未計測。Phase 1 で測る）。

### 効果の見込み（推定）

| 指標 | 今 | 本チケットの後 |
| --- | --- | --- |
| regex `Main.tz` の 1 行の編集の後の `-O3` 再ビルド（system clang、自動 ThinLTO） | 1,115〜1,178 ms（高負荷下の実測） | 約 500〜800 ms（約 1.4〜2.2 倍）。下限はフロントエンド・emit・リンク（約 0.3 s） |
| コールドの `-O3` ビルド | ― | 0（unit が増える分の起動の費用が増えうる。S3 で確かめる） |
| 無変更の再ビルド | 21 ms | 変わらない |
| VSIX の同梱ツールチェーンの既定の `-O3` | 単一モジュール（自動 ThinLTO が外れている） | 変わらない（明示の `--lto thin` のときだけ効く） |

### 計画の初版からの訂正

- 「関数単位のキャッシュで `-O3` の再ビルドが 30〜50 ms」は届かない。編集があればフロントエンドだけで 190〜330 ms かかり、すべてのキャッシュに当たるコメントだけの編集でも deflate で 336 ms かかる。初版の比較は、キャッシュに当たった時間を他言語のコールドビルドと比べていた。同じ仕事の比較は、無変更どうし（`docs/benchmarks.md:331-342` の「無変更ウォーム」の列）、編集の後どうしで行う。
- 「関数単位の `-O3` のオブジェクトは普通の `-O3` と同じ」は誤り。関数の `-O3` のコードは、インライン化した呼び出し先の本体と、`internal` の関数では呼び出し側の最適化（IPSCCP、使わない引数の除去、特殊化、属性の推論）に依存する。正しい関数単位のキーはその閉包を含む必要があり、それは ThinLTO のモジュール単位のキー（モジュールのハッシュ、import・export、シンボルの解決）が既に行っている。PB15 の正規化したハッシュ（`src/llvm_dedup.rs:1-14`）は、通し番号の名前の生成関数だけが対象で、呼び出し側を反映しない。
- 「fast-opt の Phase 3（高速バックエンドと LLVM の `-O3` の混成）を置き換える」は誤り。そのような計画はない。PB05 の範囲は `-O0` だけで（`src/driver.rs:1573` の「`--backend fast` supports only -O0」）、高速バックエンドは Cranelift である。
- 「プロジェクト横断の永続キャッシュと 1〜2 GiB の上限が新たに要る」は既にある（上の表）。

## 変えてはいけない意味

- プログラムの意味、トラップの有無と位置、`--trap-info` の位置の番号（分割したビルドでは、ソースのファイルのパスと範囲から決まる: `docs/language/01-overview-and-declarations.md:60`）、公開する記号。
- 同じ入力から同じ生成物ができる。分割は IR とモジュールの一覧だけで決まり、キャッシュの状態（空・温まった）、`TSUZURI_THREADS`、ホストのコア数によらない。`--no-cache` は埋め込みランタイムの経路で IR と実行ファイルが変わるので、比べるのはキャッシュあり同士にする（S4）。
- 明示の `--lto full` と `-g` は単一モジュールのまま。
- PGO のプロファイルによるキーの分離（`--profile-use` の SHA-256 を unit のキーと `<cache>/thinlto/` のサブディレクトリに入れる）。

## 仕様

### 前提とする他チケットのインターフェース

- PB13: `<cache>/units/` と `<cache>/thinlto/`、`--lto thin`。PB37: `thinlto_buckets`。PB43: 自動 ThinLTO（192 KiB）。PB20: プロジェクト横断の unit の共有。
- PB49: 支配的な unit を分ける規則（採られた場合）と、Phase 1 の再計測の記録。
- PB48: `numeric` のオブジェクトの選択（system clang の構成では族の集合のオブジェクト）。
- PX05: 是正したハーネス（`benchmarks/tsuzuri-cache.mjs` の `copyStdCache`、`run-build.mjs` の `build-std-warm`）。PW02: Wave 2 の after の基準値（`target/perf/PW02-after`）。
- PB51（Wave 1）: whole-build と `runtime/` の掃除の方式（間隔つき、メタデータを読まない統計）。
- GA21（Wave 0）: Tsuzuri-Reference の `docs/compiler/cli.md` の「ビルドキャッシュ機構」の表の `units/`・`thinlto/` の行。

### 後続に提供するインターフェース

- `benchmarks/run-build.mjs` の `build-edit-body` の `-O3` の系列と、algorithm の編集の系列。PW03 の締めくくりで `docs/benchmarks.md` の多言語の表に足す「1 モジュール本体編集（`-O3`）」の列の値。
- 分割の規則の関数（仮称 `units::thinlto_partition`）。入力は IR とモジュールの一覧だけで、決定的。

## 設計

### Phase 1（承認不要）: 同じ仕事の比較ベンチマークと内訳

1. **比較ベンチマーク**: `benchmarks/run-build.mjs` の `VARIANTS` に `["build-edit-body", "native", "O3"]` を足す。合成プロジェクトの真ん中のモジュールの本体を編集する既存の仕組み（`editModule`、`:123-135`）を使う。比べる相手は次のとおりで、条件を表に明記する。
   - C・C++: `make -j` の増分（既存の `--what-if` の仕組み）。ccache を使った値も記録してよい。
   - Rust: 単一の crate とモジュール別の workspace で、`cargo build --release` の既定（増分なし）と `CARGO_INCREMENTAL=1` の両方。
   - Go: 温まった `GOCACHE`。
   - Zig: `ReleaseSafe` で、増分がない場合はその旨を記録する。
2. **実プロジェクトの編集**: `run-build.mjs` に、algorithm の regex・deflate の編集の系列を足す（D7）。編集は regex の `Main.tz` の `let sep` の行と `RegexEngine.tz` の関数本体 1 つ、deflate の `Deflate.tz` の関数本体 1 つと `Main.tz` の 1 行で、標本ごとに値を変える（`build-edit-body` の `salt` と同じ）。今の `run-build.mjs` は実プロジェクトで `build-edit*` を飛ばし（`:383`）、実プロジェクトを元の場所でビルドするので、作業ディレクトリに複写してから編集する（リポジトリのファイルは書き換えない）。キャッシュは PX05 の `copyStdCache` で std・ランタイム warm にし、1 回目のビルドでプロジェクトのキャッシュを温めてから、標本ごとに編集する。
3. **内訳**: 各編集について、`TSUZURI_TIME_PASSES=1` の段に加え、`TSUZURI_CLANG` に置いた記録用のラッパーで、作り直した unit の数と入力の大きさ、ThinLTO の前段の時間、ThinLTO のバックエンドを作り直したモジュールの数（`<cache>/thinlto/` に増えた項目の数）、thin link とネイティブのリンクの時間を記録する。ラッパーは PB49 の手順 2 と同じ Rust の shim にし（ファイル名の stem は `clang` か `clang-<数字>`。それ以外では `is_llvm_clang_tool`（`src/driver.rs:2265-2290`）が偽になり、自動 ThinLTO が黙って無効になる）、内訳の記録だけに使う。時間の比較はラッパーなしの値で行う。コンパイラに計測用の出力を足す場合は `TSUZURI_TIME_PASSES` の段の名前に限り、利用者向けのオプションは足さない。
4. **同梱ツールチェーン**: 明示の `--lto thin`（Distributed ThinLTO）でも同じ編集を測り、既定の単一モジュールの値と並べる。
5. **判断**: S1 に当たれば Phase 2 に進まない（D6）。進む場合は、作り直しの大部分を占める要素（モジュールのバケットの共有、汎用のバケット、支配的な unit）から、Phase 2 の規則を選ぶ。

### Phase 2（要承認 D1）: 分割の規則を細かくする

- **候補 a（モジュールの分離）**: ソースのモジュールごとに 1 つの unit にする上限を引き上げ、編集したモジュールのバケットに他のモジュールが同居しないようにする（起票時の deflate では `Deflate` と `Main` が同居する）。小さいモジュール（閾値は Phase 1 で決める）はハッシュのバケットに束ね、Clang の起動の固定費を抑える。
- **候補 b（汎用のバケットの細分）**: 生成された関数とランタイムの補助関数を置く汎用のバケット（IR が 2 MB 未満で 4 個）を増やし、生成関数の 1 つが変わったときに作り直す本文を小さくする。PB37 は、コールドの合成 20 モジュールの `-O3 --lto thin` を 1,616.6 → 1,486.9 ms にするためにバケットを減らした（`docs/benchmarks.md:329`）ので、コールドとの交換を測る。
- **候補 c（大きいモジュールの中の分割）**: 閾値を超えるモジュールを、関数の名前の安定なハッシュで k 個の unit に分ける。PB49 の規則があればそれを使う。
- 規則は IR とモジュールの一覧だけで決め、閾値は定数にする。境界は関数の名前のハッシュで決め、累積バイト数のように 1 か所の編集で後ろの境界がずれる規則は使わない（D3、S5）。閾値の段階は少なくし、段階をまたいでも大半の関数が動かない割り当て（jump consistent hash など）を使う。
- キャッシュの状態で分割を変えない（キャッシュが温まっているときだけ細かく分ける案は、出力がキャッシュの状態に依存するので採らない）。
- unit が増えると `<cache>/units/` と `<cache>/thinlto/` の項目が増える。上限（2 GiB、lld の ThinLTO のキャッシュは 1 GiB）と掃除の間隔と範囲（`UNIT_EVICT_INTERVAL_MS`、`scan_entries` 32,768、`remove_entries` 1,024: `src/cache.rs:2066-2067`）が足りるかを、PB51 の後の掃除の方式で確かめ、足りなければ `src/cache.rs` で見直す。

### キーの完全性

unit のキーは「Clang の識別・引数・環境・PGO のプロファイル」の接頭辞と、unit の本文と到達ビットからできている。分割を細かくしても仕組みは変わらないが、次を確かめる。

- Clang の識別: `ToolIdentity`。macOS の xcrun のシムでは、選ばれた Clang の変化をメモが見ない（GA17）。
- target 属性・`-mcpu`・data layout・module flags: target 属性は `bitcode_ir` が unit の本文に書き込み（`src/driver.rs:9029-9072`）、`-mcpu` などは引数に、data layout と module flags は本文に入る。
- PGO のプロファイル: 接頭辞のプロファイルの欄と、`<cache>/thinlto/` のサブディレクトリ。
- unit の本文に現れない全体の事実: PR36 の到達ビット（`REACH_SCOPE_BOUNDARY`・`REACH_PREEMPT`・`REACH_STACK_PROBE`）は既にキーに入る。PR53（閉世界の `dyn` の脱仮想化）では、候補の adapter の名前が dispatch 関数の本文に現れるので、実装型の集合は unit の本文を通してキーに入る（PR53 の「後続に提供するインターフェース」）。本文に現れない情報でコードが変わる変更を足す場合だけ、その情報をキーに入れる。
- ThinLTO のバックエンドのキーはリンカー（LLVM）が作る（モジュールのハッシュ、import・export、シンボルの解決、設定）。その中身は確かめていない。

### 採らない案

- 関数単位の `-O3` のオブジェクトのキャッシュ（計画の初版）: 上の「計画の初版からの訂正」のとおり、普通の `-O3` と同じ出力にならず、正しいキーは ThinLTO のモジュール単位のキーと同じ閉包になる。
- 高速バックエンドと LLVM の `-O3` の混成: PB05 の範囲（`-O0`）の外で、第 2 の最適化器を保守することになる。
- 小さい IR を単一モジュールにする案（計画の B-03 の部分 1）: 編集の後の再ビルドが約 3 倍遅くなる（regex の `--lto full` で 1.1 → 3.4 s）。PB49 の D2 でも採らない。
- キャッシュが温まっているときだけ細かく分ける案: 出力がキャッシュの状態に依存する（S4）。

## 実装手順

1. **変更**: `benchmarks/run-build.mjs`, `tests/benchmark_report.mjs`。**内容**: Phase 1 の比較ベンチマーク（`build-edit-body` の `-O3`）と、algorithm の編集の系列（設計の Phase 1 の 2）を足す。比べる相手の条件を記録に残す。`tests/benchmark_report.mjs` で、`VARIANTS` に新しい系列があることと、編集の対象のファイルと行があることを確かめる（コンパイラは要らない）。**確認**: `node tests/benchmark_report.mjs`、`node benchmarks/run-build.mjs target/release/tsuzuri --out target/scratch/PB50 --quick --sizes 20 --variants build-edit-body`。
2. **変更**: なし。**内容**: 着手直前の release のコンパイラを `target/perf/PB50/tsuzuri-before` に複写し（GUIDE §14）、before を測り、設計の Phase 1 の内訳を記録する。結果と S1 の判断を本チケットに追記する。**確認**: `node benchmarks/run-build.mjs target/perf/PB50/tsuzuri-before --out target/perf/PB50-before --sizes 20,200 --variants build,build-std-warm,build-edit-body` と、algorithm の編集の系列（9 標本以上、`TSUZURI_TIME_PASSES=1`）、`node benchmarks/run-algorithm.mjs target/perf/PB50/tsuzuri-before --suites deflate,regex,dijkstra --languages tsuzuri --cpu generic --metrics target/perf/PB50-before`。`build`（`--no-cache`）の値は参考に残し、S3 の判定は `build-std-warm` で行う。
3. **変更**: `src/driver/units.rs`、`src/llvm_split.rs`、`src/driver.rs`。**内容**: Phase 2（D1 の承認の後）。Phase 1 の内訳から選んだ規則を実装する。A/B は before と after の 2 つのコンパイラで行い、利用者に見える切り替えは足さない（D4）。**確認**: `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_codegen -E 'test(/lto/)'`、`node tests/codegen_units.mjs target/debug/tsuzuri`。
4. **変更**: `tests/lto.rs`。**内容**: テスト計画の検査を足す（編集の局所性、キャッシュの状態とスレッド数による決定性、閾値をまたぐ編集で作り直す unit の数の記録）。`:1891`・`:1972` の検査を新しい分割に合わせる。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_codegen -E 'test(/lto/)'`。
5. **変更**: （必要な場合）`src/cache.rs`。**内容**: 項目の数が増えたときの掃除の設定を、PB51 の後の方式で見直す。**確認**: `node tests/cache.mjs target/debug/tsuzuri`。
6. **変更**: なし。**内容**: after を before と同じ条件で測る。編集の後の再ビルド、コールドのビルド、ランタイムベンチマーク、`__text` の大きさを比べる（S2・S3）。ランタイムベンチマークは、control・computations・cpp・apps・algorithm の各 `run-*.mjs` のうち、実際に unit に分かれるワークロード（unit の数を記録し、2 以上のもの）に限る。`run-numeric.mjs` は `numeric.ll` を clang で直接コンパイルし、分割を通らないので外す。測り方は PB49 の手順 7 と同じ（各ベンチ 9 標本以上、今の分割と新しい分割を交互）。**確認**: `node benchmarks/run-build.mjs target/release/tsuzuri --out target/perf/PB50-after --sizes 20,200 --variants build,build-std-warm,build-edit-body`、`node benchmarks/run-algorithm.mjs target/release/tsuzuri --suites deflate,regex,dijkstra --languages tsuzuri --cpu generic --metrics target/perf/PB50-after`、`node benchmarks/metrics.mjs report target/perf/PB50-after --baseline target/perf/PB50-before`。
7. **変更**: `docs/language/01-overview-and-declarations.md`、`docs/architecture/02-build-cache-and-platform.md`、Tsuzuri-Reference の `docs/compiler/options.md`（必要なら `docs/compiler/cli.md`）。**内容**: ドキュメントの節のとおりに章の原稿と Reference を直す。`docs/language.md`・`docs/architecture.md` の再生成と、`docs/benchmarks.md` の列と before／after は、統合したトレインのブランチで PW03 の締めくくりに 1 回行う（G70）。**確認**: `node scripts/check-cli-docs.mjs --reference-dir ../Tsuzuri-Reference`、Tsuzuri-Reference で `TSUZURI_BIN=<tsuzuri> TSUZURI_REPO=<Tsuzuri> node scripts/check-docs.mjs docs/compiler/options.md`（`cli.md` を直した場合はそれも）、統合したブランチで `node scripts/gen-docs.mjs --check`。
8. **変更**: なし。**内容**: T2 を実行し、独立したレビュアーのレビューを受け（PW03 の手順 4）、`ci:full` のラベルで CI を通す（キャッシュ・子プロセス・全ホストの変更）。**確認**: `node scripts/check-pr-ready.mjs`、`cargo clippy --workspace --all-targets -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --workspace`。

## テスト計画

- **編集の局所性**: 合成のプロジェクトをビルドし、1 つの関数の本体を編集して再ビルドし、`<cache>/units/` に増えた項目が、編集した関数を含む unit（D3 の規則で決まる数）だけであることを確かめる（`tests/lto.rs`）。閾値をまたぐ編集（IR の大きさがバケットの数の段階をまたぐ編集など）では、作り直した unit の数を出力する（合否にはしない。S5 の範囲外で、数を Phase 2 の記録に残す）。既存の `tests/codegen_units.mjs:1409-1440`（1 モジュールの編集で再コンパイルする unit が 1 つ。wasm32 の `--lto thin` を含む）もそのまま通す。
- **決定性**: 空のキャッシュと温まったキャッシュのビルドで、unit の鍵・bitcode の SHA-256・実行ファイルがバイト単位で同じこと。温まったキャッシュは、同じプロジェクトを 1 回ビルドしたキャッシュから whole-build の項目（ルート直下の 64 桁の 16 進の名前）だけを消したもの（`units/`・`thinlto/` は残す。`build-runtime-warm` と同じ）とする。同じ設定でのビルドのやり直しは whole-build のキャッシュに当たって分割を通らないので、温まったキャッシュの標本にしない。`TSUZURI_THREADS=1` と `8` で同じこと（`tests/lto.rs:1891` の形）。`--no-cache` のビルドとは実行結果だけを比べる。既定の選択（`:1972`: hello は単一モジュール、中規模は自動 ThinLTO、明示の `--lto full` は単一モジュール）が保たれること。
- **トラップの位置の番号**: before と after のコンパイラで、分割したビルドの `--trap-info` の表と `.trap.json` がバイト単位で同じこと（分割したビルドの番号はソースのパスと範囲から決まる。手元で確かめる）。`--lto full`（出現順の番号）とは番号を比べず、site の kind・path・位置の集合を比べる（`tests/lto.rs`）。
- **実行性能ゲート（CI には入れない）**: 実際に unit に分かれるワークロードについて、今の分割と新しい分割を 9 標本以上ずつ交互に測り、有意に遅くなるものがないこと（S2。PB49 の手順 7 と同じ方法）。`__text` の大きさの変化も記録する（ThinLTO の import による複製が増えうる）。
- **PGO**: `node tests/pgo.mjs target/debug/tsuzuri` の `:997` の節（`--lto thin` と `--profile-generate`・`--profile-use`、プロファイルの SHA-256 で `<cache>/thinlto/` を分けること）が通ること（PR19 の既存のテスト。CI では `targets.yml` が実行し、PR では `ci:targets` か `ci:full`）。
- **全ホスト**: `ci:full` のラベルで、Windows の `lld-link`（`/lldltocache`）と Linux の `ld.lld`、macOS の ld の ThinLTO のキャッシュの経路を確かめる（`tests/codegen_units.mjs` は `targets.yml`・`windows.yml` が実行する）。共通の下降は変えないが、生成物の同一性は native と wasm32 の `-O2`・`-O3` で確かめる（ThinLTO は `-O0` を使わない）。

## ドキュメント

- Phase 1 だけで終わる場合（D6）: `docs/` の章の原稿と Tsuzuri-Reference は変えない。比較ベンチマークの値と条件は本チケットに記録し、PW03 の締めくくりで `docs/benchmarks.md` に載せる。
- `docs/language/01-overview-and-declarations.md:59` の `--lto thin` の分割の記述（「合計 IR バイト数から決定論的に選ぶモジュールハッシュバケット（8〜64 個）」）を新しい規則に合わせる。1 関数本体の編集で作り直す unit の bitcode（`<cache>/units/`）はその関数の unit だけであること（ThinLTO のバックエンドは、その関数を import するモジュールも作り直しうる）と、IR の大きさの閾値をまたぐ編集では多くの unit を作り直すことも書く。同じ章の `:72`（`--lto full` が既定という記述。GA21 の範囲）とは別の箇所である。
- `docs/architecture/02-build-cache-and-platform.md:20` の分割の規則（`thinlto_buckets`）を直す。同じ段落の自動 ThinLTO の対象（「同梱ランチャー」の記述）は GA21 が直すので、GA21 の後の文に合わせて書く。
- 章の原稿だけを直し、`docs/language.md`・`docs/architecture.md` は統合したブランチで `node scripts/gen-docs.mjs` で 1 回作り直す（G70。生成後のファイルは直接編集しない）。
- `docs/benchmarks.md`（G70 の共有ホットスポット。PW03 の締めくくりのコミットで直す）: 多言語の表（`:331-342`）に「1 モジュール本体編集（`-O3`）」の列を足し、比べる相手の条件（Rust の増分の有無、Go の `GOCACHE`、C の make の増分）を明記する。before / after を、日付・計測機・コミット・コンパイラの版・生データの保存先とともに記録する。本チケットは、その値と条件を決定事項か完了報告に残す。
- Tsuzuri-Reference: `docs/compiler/options.md:43`（`--lto` の行の「最大 64 個の決定的なバケット」）を同じトレインの Reference の PR で直す。PB49 も同じ行を直すので、PB49 → PB50 の順に 1 回で書く。`docs/compiler/cli.md` の「ビルドキャッシュ機構」の表は、GA21 が直した `units/`・`thinlto/` の行を、分割の変更で中身が変わる場合だけ直す。

## 受け入れ条件

- [ ] Phase 1: `build-edit-body` の `-O3` の系列と実プロジェクトの編集の系列があり、比べる相手の条件と値が本チケットに記録されていること（`docs/benchmarks.md` への掲載は PW03 の締めくくり）。内訳と S1 の判断が本チケットに記録されていること。
- [ ] Phase 2（行う場合）: 専用の計測機で、regex の `Main.tz` の編集の後の `-O3` 再ビルドが短くなり、見込み（約 0.5〜0.8 s）に届いたかを記録していること。届かない場合は、既定にするかの判断を仰いでいること。
- [ ] 編集の局所性・決定性・トラップの位置の番号・PGO のテストが通ること。
- [ ] 実行性能ゲート（S2）とコールドのビルド（S3）で退行がないこと。
- [ ] `node benchmarks/metrics.mjs report target/perf/PB50-after --baseline target/perf/PB50-before` の表を完了報告に添えていること。
- [ ] （Phase 2 を行う場合）章の原稿と Tsuzuri-Reference が同じ PR で直っており（再生成は統合したブランチ）、T2、独立したレビュー、`ci:full` の CI が通ること。
- [ ] Phase 2 を行わない場合は、D6 のとおりの状態（S1 なら `done`、承認待ちなら `blocked` と理由と次に判断する時機）になっていること。

## 落とし穴

- **出力の変化**: unit の境界が変わると、ThinLTO のモジュールをまたぐインライン化（import の閾値）が変わり、実行性能と `__text` が変わる。D1 の承認と S2 のゲートが前提である。
- **境界が動く規則**: 累積バイト数や関数の並び順で境界を決めると、1 つの関数の編集で後ろの unit がすべて作り直しになり、目的と逆になる（S5）。
- **閾値をまたぐ編集**: IR の大きさで段階が変わる規則（`thinlto_buckets` の 2 MB・4 MB。`src/driver/units.rs:127-135`）は、段階をまたぐ編集で多くの unit を作り直す。新しい閾値も同じなので、段階を少なくし、段階をまたいでも大半の関数が動かない割り当てにする。S5 は閾値をまたがない編集に限り、またぐ編集は記録する。
- **起動の固定費**: unit を増やすと、unit ごとに Clang の起動（約 15 ms）と ThinLTO のバックエンドの仕事が増え、コールドのビルドが遅くなりうる（PB37 はこの理由でバケットを減らした）。
- **同梱ツールチェーン**: VSIX の既定の `-O3` は単一モジュールなので、本チケットの効果は出ない（明示の `--lto thin` だけに効く）。同梱ツールチェーンで自動 ThinLTO を有効にするかは、本チケットでは変えない（D5）。
- **閉世界の情報**: PR53 の脱仮想化の後は、実装型の集合が変わったときだけでなく、`dyn` の実装の本体を 1 つ直しただけでも、連番を持つ名前の付け直し（`src/llvm_split.rs:10-13`）が実装・adapter・dispatch 関数に及び、dispatch 関数を呼ぶすべての unit の本文が変わる（PR53 の設計 5・S5）。編集後の再ビルドの計測では PR53 の有無を記録する。
- **キャッシュの正しさと頑健さ**: unit が増えるほど、次の問題の影響を受けるキーが増える。
  - [GA17](../_features/_completed/GA17-macos-xcrun-shim-tool-memo-ignores-selected-clang.md)（Wave 1。macOS の xcrun のシム `/usr/bin/clang` の識別のメモが、選ばれた Clang の変化を見ない）: 直らないまま（`rejected` で閉じたなど）macOS の system clang で測る場合は、計測の間に Xcode・Command Line Tools を切り替えず、更新しない。
  - [GA18](../_features/_completed/GA18-cache-lock-left-by-interrupted-store-blocks-key-for-thirty-days.md)（Wave 1。中断した保存が残すロック）: GA18 の後も、10 分より新しいロックは残る。計測を中断したら、計測用のキャッシュを作り直す。
  - 両者の状況を完了報告に書く。
- **IR の大きさは時間の代わりにならない**: deflate の 54,352 B の unit の前段が、457,896 B の unit より長かった（0.61 s 対 0.46 s）。規則の閾値は時間の実測で決める。

## 対象外

- 自動 ThinLTO の閾値（192 KiB、`AUTO_THINLTO_MIN_BYTES`）の変更、`--lto` を指定しないビルドの既定の LTO の方式の変更、同梱ツールチェーンでの自動 ThinLTO の有効化。この計画のどのチケットも扱わない（PW03 の対象外）。変える場合は、PB43 が同梱ツールチェーンを外した理由を確かめてから、要承認の別のチケットとして起票する。
- フロントエンドの増分化（編集の後の Clang 以外の段 190〜330 ms）。常駐プロセスの増分のフロントエンドは PB11 の範囲。
- 支配的な unit を cold build の critical path のために分ける規則そのもの（PB49）。本チケットはその規則を編集の局所性の点で確かめて使う。
- `-O0` の分割（`TSUZURI_CODEGEN_UNITS`）と高速バックエンドの unit のキャッシュ（PB07・PB09）。

## 決定事項

- **D1（要承認）**: ThinLTO の既定の分割を、編集の局所性のために細かくする。分割はキャッシュの状態で変えないので、キャッシュのないコールドのビルドも含めて既定の出力が変わる。unit のキーの数が増える（キャッシュキーの契約）。PB13 の実行性能ゲート（S2）とコールドのビルドの非退行（S3）を満たすことを条件とする。
- **D2（既定案）**: Phase 1 を先に行い、停止条件 S1 で Phase 2 の可否を決める。Phase 1 の比較ベンチマークは、Phase 2 を行わない場合も残す。
- **D3（既定案）**: 分割の境界は関数の名前（通し番号の名前は PB07 の本文のハッシュによる改名の後の名前）の安定なハッシュで決め、累積バイト数や並び順の境界は使わない。閾値の段階は少なくし、段階をまたいでも大半の関数が動かない割り当てにする。PB49 の規則が入っている場合は、その規則がこの条件を満たすことを確かめて使う。
- **D4（既定案）**: A/B は before と after の 2 つのコンパイラで行い、利用者に見える切り替え（環境変数・オプション）は足さない。
- **D5（既定案）**: 同梱ツールチェーンの自動 ThinLTO（HEAD では無効）、自動 ThinLTO の閾値、既定の LTO の方式は変えない。この計画のどのチケットも扱わない（PW03 の対象外）。変える場合は、PB43 が同梱ツールチェーンを外した理由を確かめてから、要承認の別のチケットとして起票する。
- **D6（既定案）**: Phase 1 だけで終わる場合の状態。S1 に当たった場合は、Phase 1 の比較ベンチマークと algorithm の編集の系列を入れ、計測の表と Phase 2 を行わない理由を書いて `done` にする（D2。`rejected` は実装せずに閉じるときの状態なので使わない）。S1 を通っても D1 の承認が得られない場合は、Phase 1 を入れたうえで `blocked`（理由と、次に判断する時機）にする（`todo` のままにすると `repo-kb train` が選ぶ）。承認しないと決まった場合は、Phase 2 を行わない理由を書いて `done` にする。
- **D7（既定案）**: algorithm の編集の系列は `benchmarks/run-build.mjs` に置く。ハーネスの変更を 1 つのファイルにまとめ、合成の `build-edit-body` と同じ記録の形（suite `build`）で比べられるようにする。代わりの案: PX05 の後の `benchmarks/algorithm/run.mjs` に置く（algorithm の他言語と並ぶが、編集の仕組みを二重に持つ）。
