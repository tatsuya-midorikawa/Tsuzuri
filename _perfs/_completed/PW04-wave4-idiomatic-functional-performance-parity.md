# PW04: Wave 4: 関数型プログラミング記述の汎用コンパイラ最適化・標準ライブラリ改善（`PR55`〜`PR60`・`PM28`・`PM29` の一括実装）

| 項目 | 内容 |
| --- | --- |
| ID | PW04 |
| 分類 | Wave（実装単位の親チケット。関数型記述のゼロコスト抽象化・性能パリティ Wave 4） |
| 優先度 | P0（特定の関数・ベンチマークに依存しない汎用コンパイラ改善 5 件と標準ライブラリ／API 改善 3 件を一括実装し、`Tsuzuri (FP)` と命令型 `Tsuzuri` の実行速度・メモリ・ビルド時間・バイナリサイズ格差を構造的に解消する） |
| 規模 | XL（子チケット 8 件：汎用コンパイラ 5 件 `PR55` M・`PR56` M・`PR57` L・`PM28` L・`PM29` M、API・標準ライブラリ 3 件 `PR58` S・`PR59` M・`PR60` M） |
| 依存 | [PW03](PW03-wave3-conditional-measures-after-remeasurement.md), [PR55](PR55-generic-pipeline-callback-specialization-and-uncurried-apply.md), [PR56](PR56-match-ref-readonly-copy-payload-views.md), [PR57](PR57-large-owned-value-internal-abi-and-sret-reuse.md), [PM28](PM28-recursive-union-niche-and-padding-tag-packing.md), [PM29](PM29-non-escaping-ce-thunk-and-small-buffer-stack-promotion.md), [PR58](PR58-priority-queue-owned-pop-hole-sift-and-tournament.md), [PR59](PR59-linear-owned-scratch-reuse-api-and-epoch-state-pattern.md), [PR60](PR60-functional-bulk-bytes-and-scanner-stdlib-combinators.md) |
| 後続 | – |
| 関連 | [PW02](PW02-wave2-runtime-and-formatter-measures.md), [PR52](PR52-three-stage-array-pipeline-fusion.md)（完了済み Wave 3 の `Array` 多段融合・名前つき関数非捕捉アダプタと、`PR55` の汎用 `Pipe` 正規化が補完関係にある：D2）, [PR03](PR03-zero-cost-abstractions.md), [PR20](PR20-large-byvalue-readonly-pointer-promotion.md), [PR27](PR27-higher-order-builtin-direct-call-and-stack-env.md), [PR39](PR39-native-alloc-noalias-literal-concat-fold-and-fold-direct-call.md), [PM01](PM01-value-layout.md), [PM06](PM06-allocation-elimination.md), [PM07](PM07-copy-elision.md), [PM12](PM12-non-escaping-small-array-stack-promotion.md), [PX06](PX06-measurement-records-config-notes-and-ledger-summary.md) |
| 子チケット | PR55・PR56・PR57・PM28・PM29・PR58・PR59・PR60 |
| 状態 | done |
| 起票 | 2026-12-16（`benchmarks/algorithm` への純粋関数型変種 `tsuzuri_fp` 追加・9 サンプル実測・LLVM IR / ARM64 逆アセンブリ / OS `malloc` トレース / `TSUZURI_TIME_PASSES=1` 分析に基づく起票。Wave 3 完了後 `ac87327f` で再基準化） |
| 承認 | 不要（全 8 件の子チケットがいずれも観測可能な言語意味論・所有権／借用規則・外部 C/WASM ABI を変更しない内部最適化および D-59/D-70 準拠の標準ライブラリ純追加である。各子チケットの決定事項と本 Wave の D1〜D6 に記録する） |
| 改善する劣位 | `benchmarks/algorithm` 3 スイートにおける純粋関数型 `Tsuzuri (FP)` 対 命令型 `Tsuzuri`（Wave 3 `ac87327f`）の全劣位：`deflate` 速度 1.59×（4.181 vs 2.627 ms、`malloc` 4,960 vs 34 回・39.9 vs 9.4 MB）・ビルド 1.41×（1,285.8 vs 911.4 ms）・サイズ 1.14×、`regex` 速度 **2.76×**（2.253 vs 0.817 ms、`dfa` 9.686 vs 2.959 ms・`captures` 1.998 vs 0.513 ms・`find_at` フレーム 5,888 vs 208 B）・ビルド 1.94×・サイズ 1.49×、`dijkstra` 速度 **2.02×**（5.563 vs 2.755 ms、`build` 3.044 vs 0.895 ms・`bidir` `malloc` 66.3 vs 11.9 MB）・ビルド 1.19×。これらは個別ベンチマーク固有ではなく、パイプライン高階関数・共有 `match`・線形所有状態スレッディング・ADT レイアウト・CE サンク・所有値標準コレクションという関数型コード全般の共通ボトルネックに起因する。 |
| 手本にする既存実装 | バッチトレインの PR（`AGENTS.md` CI 節、G70）、`node scripts/repo-kb.mjs train`、Wave 1〜3 の完了記録（[PW01](PW01-wave1-approval-free-p0-measures.md)・[PW02](PW02-wave2-runtime-and-formatter-measures.md)・[PW03](PW03-wave3-conditional-measures-after-remeasurement.md)）と `PX06` の計測記録規約 |
| 主な影響ファイル | `benchmarks/results.md`, `benchmarks/results.html`, `benchmarks/algorithm/README.md`, `docs/benchmarks.md`, `docs/language.md`, `docs/architecture.md`, `_perfs/README.md`（締めくくりのコミットで再合成・更新する共有ホットスポット。子チケットごとのソース変更は各子チケットの欄） |
| 計測対象 | `benchmarks/algorithm/run.mjs`（`deflate`・`regex`・`dijkstra` の `tsuzuri` と `tsuzuri_fp` 両方、9 サンプル：実行速度・ピーク RSS・`-O3`/`-O0` ビルド時間・バイナリサイズ・SLOC）、`benchmarks/run-apps.mjs`（命令型・既存関数型アプリに退行がないことの確認）、`TSUZURI_TIME_PASSES=1`・OS `malloc` プローブ・IR 行数／`@tz.alloc` 箇所数 |

## 実装者向け早見

- このチケットは **Wave 4（関数型プログラミング記述の汎用最適化＋標準ライブラリ改善）の親チケット** であり、8 件の子チケット（汎用コンパイラ 5 件＋API・標準ライブラリ 3 件）を **1 本のバッチトレイン PR（G70）** で一気に実装・検証・着地させるための統合計画である（D1）。
- すべての強依存は完了済みの `PW03`（Wave 3）以前のみに設定されており、いつでも即座にトレイン着手できる（D2）。
- 同一 Wave 内の実装順序は弱い依存で表しており、以下の 2 段階・最大 2 並列レーン（または 1 本の順次ウォームワークツリー）で衝突なく一気に進められる（D3）：
  - **コンパイラレーン（順次）**: `PR55`（汎用パイプライン特殊化・アンカリー化） → `PR56`（共有 `match` `Copy` ペイロード `views`） → `PR57`（大サイズ所有値 ABI・`sret`・インプレース `{ s with ... }`） → `PM28`（汎用再帰ニッチ・パディングタグ充填） → `PM29`（同期 CE 直接下降・小バッファスタック昇格）
  - **標準ライブラリ／API レーン（`PR58` は独立先行可、`PR59`・`PR60` は `PR55`/`PR57` の成果上で効果検証）**: `PR58`（`PriorityQueue`・`HashMap`） → `PR59`（線形所有 `Scratch` 再利用＋`Vec.fill`/`resize`） → `PR60`（`Vec.extend_within`・LE ワード追記・`Iter.split_byte`）
- 各子チケットは **1 チケット 1 コミット**（各コミットで `_perfs/_completed/` へ移動し状態 `done`・チェックボックス消化）とし、共有ホットスポット（`docs/language.md`・`docs/architecture.md` 再合成、`node scripts/gen-docs.mjs`、`benchmarks/results.md`/`results.html`/`algorithm/README.md` 再計測・同期、`_perfs/README.md` 更新）は最後の締めくくりコミット（`PW04` 完了）にまとめる（G70）。
- **最初に読む**: 8 件の子チケットの「実装者向け早見」、現行ベースラインの計測データ（`target/perf/PW03-after`・`target/perf/pw03-fp`）、`node scripts/repo-kb.mjs train --limit 8 --lanes 2`。

## 目的

「特定の関数やベンチマークに特化したパッチ」ではなく、関数型プログラミングで自然に書くすべての表現（パイプライン `|>`・多引数クロージャ・共有 `match`・線形所有状態レコード・ADT 共用体・同期 CE・所有値標準コレクション）をコンパイラと標準ライブラリの根本から高速化することで、

1. `benchmarks/algorithm` 3 スイートすべてで **`Tsuzuri (FP)` が命令型 `Tsuzuri` に匹敵する実行速度・同等以下の RSS・短いビルド時間・小さなバイナリサイズ** へ到達する。
2. 同様の関数型パターンを使う標準ライブラリおよびユーザープログラム全体が、一切の書き換えなしに自動的に同じ恩恵を受ける。
3. 既存命令型プログラムの実行速度・ビルド時間・サイズ・意味論に一切の退行を出さない。

## 着手条件と停止条件

### 着手条件

- `PW03` が `done` であること（充足済み）。
- `benchmarks/algorithm` に `tsuzuri_fp`（`Tsuzuri (FP)`）の 9 サンプルベースラインが取得済みであること（Wave 3 完了後 `ac87327f`、`target/perf/pw03-fp` に保存済み；トレイン起点の `main` がコンパイラを変更していれば同一計測機で `target/perf/PW04-before` を再取得する：D4）。
- 8 件の子チケットの「変えてはいけない意味」とテスト計画を確認済みであること。

### 停止条件

- **S1**: いずれかの子チケットで、観測可能な意味論・所有権／借用安全性・ドロップ回数・トラップ・決定性・5 ホストまたは Native/WASM 互換性のいずれかが破れ、安全な設計へ修正できない場合。
- **S2**: いずれかの子チケットが既存の命令型ベンチマーク（`benchmarks/algorithm` の `tsuzuri` または `benchmarks/run-apps.mjs`）を有意に退行させる場合（閾値調整や条件絞り込みで解消できなければ既定経路にしない）。
- **S3**: バッチトレインの CI で 1 つの子チケットのみが深いプラットフォーム固有失敗を起こした場合。`git rebase --onto` で該当コミットをトレインから分離して `blocked` とし、健全な他チケット群の着地を妨げない（G70）。

## 現状と計測

ベースライン（Apple M1 Max・macOS arm64・Wave 3 完了後 HEAD `ac87327f`・`tsuzuri 2026.12.14+stable.1`・SHA-256 `197b13e8…`・1 MiB コーパス・9 サンプル中央値、`target/perf/pw03-fp`）：

| 指標 | `Tsuzuri`（命令型・`PW03-after`） | `Tsuzuri (FP)` Before（`ac87327f`） | Before 比（FP / 命令型） | Wave 4 後の目標見込み | 主に寄与する子チケット |
| --- | ---: | ---: | ---: | ---: | --- |
| `deflate` 幾何平均速度（ms） | 2.627 | 4.181 | 1.59× | **~2.7–3.1 ms（1.03–1.18×）** | PR55, PR60, PM28, PM29, PR59 |
| `deflate` fast OS `malloc` 回数 / 総量 | 34 / 9.4 MB | 4,960 / 39.9 MB | 145.9× | **< 60 回 / ~10 MB** | PR55, PR59, PM29 |
| `deflate` `-O3` ビルド時間（ms） | 911.4 | 1,285.8 | 1.41× | **~950–1,050 ms** | PR55, PM29 |
| `regex` 幾何平均速度（ms） | 0.817 | 2.253 | 2.76× | **~0.9–1.2 ms（1.1–1.45×）** | PR56, PR57, PM28, PM29, PR59 |
| `regex` `find_at` スタックフレーム（B） | 208 | 5,888 | 28.3× | **< 1,024 B** | PR57, PR56 |
| `regex` `-O3` ビルド時間（ms） | 1,190.1 | 2,309.6 | 1.94× | **~1,250–1,550 ms** | PR57, PR55, PM29 |
| `regex` strip バイナリサイズ（KB） | 132.2 | 196.8 | 1.49× | **~135–155 KB** | PR56, PR57, PM29 |
| `dijkstra` 幾何平均速度（ms） | 2.755 | 5.563 | 2.02× | **~2.9–3.4 ms（1.05–1.23×）** | PR55, PR58, PR59, PR60, PM28, PM29 |
| `dijkstra` `bidir` OS `malloc` 総量 | 11.9 MB | 66.3 MB | 5.57× | **~12–16 MB** | PR59, PM28, PR55 |
| 全スイート RSS（`tsuzuri_fp`） | 3.08–5.77 MiB | 3.45–5.53 MiB | 0.95–1.20× | **全項目で命令型同等以下** | PM28, PR59, PR55 |

（上記「目標見込み」は起票時の分析推定であり、最終評価は同一計測機・9 サンプル実測 `target/perf/PW04-after` で確定する。）

## 変えてはいけない意味

1. 各子チケット（`PR55`〜`PR60`・`PM28`・`PM29`）が定める全セマンティクス不変条件（評価順序・オーバーフロー・NaN・符号付きゼロ・飽和・トラップ・所有権／借用・ドロップ回数・外部 C/WASM ABI・決定性・5 ホストおよび Native/WASM 互換性）を完全に維持する。
2. `benchmarks/algorithm/*/tsuzuri_fp/` コア実装の純粋関数型規律（`let mut`・`ref mut`・`while`・`for`・`break`・`continue`・`return` ゼロ）を厳守し、ベンチマークの入力・出力・比較公平性（`.github/instructions/benchmarks.instructions.md`）を損なわない。
3. 新規公開標準ライブラリ API（`PR58`・`PR59`・`PR60`）はすべて D-59（subject-last）・D-70（簡潔命名・モジュール名非重複）を満たし、`tests/std_argument_order.rs` と `Tsuzuri-Reference` を完全同期する。

## 仕様

### 子チケット一覧と責務分担

| 区分 | ID | 内容 | 優先 | 規模 | 主な効果 |
| --- | --- | --- | --- | --- | --- |
| 汎用コンパイラ #1 | [PR55](PR55-generic-pipeline-callback-specialization-and-uncurried-apply.md) | パイプライン `\|>` 汎用コールバック特殊化・非エスケープ統一＋多引数クロージャのアンカリー化直接適用 | P0 | M | `deflate` 4,576 回 `malloc` 根絶、全 `Iter`/`Maybe`/`Result`/ユーザー高階関数のゼロ確保化 |
| 汎用コンパイラ #2 | [PR56](PR56-match-ref-readonly-copy-payload-views.md) | 共有 `match` の読み取り専用 `Copy` ペイロードのインプレース参照化（`TypedMatchArm::views` 一般化） | P0 | M | `regex` 毎マッチの配列／レコードディープコピー根絶 |
| 汎用コンパイラ #3 | [PR57](PR57-large-owned-value-internal-abi-and-sret-reuse.md) | 大サイズ所有レコード・タプルの内部 ABI 昇格（move-by-pointer・汎用 `sret`・最終使用 `{ s with ... }` インプレース化） | P0 | L | `regex` 5,888 B フレーム・60 命令コピー解消、IR・ビルド時間・バイナリサイズ大幅削減、線形状態スレッディングのゼロコピー化 |
| 汎用コンパイラ #4 | [PM28](PM28-recursive-union-niche-and-padding-tag-packing.md) | 共用体の汎用再帰ニッチ探索（`bool`・内側タグ・複数 nullary）＋ペイロード内パディングへのタグ充填 | P1 | L | `Visit`/`OnePassTrans`/`Token`/`DecodeEntry` 等の ADT サイズ 25–60% 削減、キャッシュ効率・RSS 改善 |
| 汎用コンパイラ #5 | [PM29](PM29-non-escaping-ce-thunk-and-small-buffer-stack-promotion.md) | 標準同期 CE（`Maybe`/`Result`）直接分岐下降＋非エスケープ小バッファスタック昇格＋`alloc-family` 統一 | P1 | M | CE ラムダ生成・捕捉コピー 0 回、一時小配列のヒープ確保除去、ビルド時間短縮 |
| API・ライブラリ #1 | [PR58](PR58-priority-queue-owned-pop-hole-sift-and-tournament.md) | `PriorityQueue` 所有値 `push`/`pop`/`pop_push` ホールシフト・2 段トーナメント比較＋`HashMap` 単一プローブ所有インターン API | P1 | S | `dijkstra` `sssp`/`bidir`/`build` 高速化、所有値 API と `*_mut` の性能パリティ |
| API・ライブラリ #2 | [PR59](PR59-linear-owned-scratch-reuse-api-and-epoch-state-pattern.md) | 線形所有値による純粋関数型スクラッチ／エポック状態再利用パターン＋`Vec.fill`/`Vec.resize`＋`tsuzuri_fp` 適用 | P1 | M | `dijkstra` `bidir` 146 KB × 128 回確保根絶、全スイートの作業バッファ 0 再確保化 |
| API・ライブラリ #3 | [PR60](PR60-functional-bulk-bytes-and-scanner-stdlib-combinators.md) | 所有値 `Vec.extend_within`・LE ワード追記・ゼロ確保 `Iter.split_byte` スキャナ＋`tsuzuri_fp` 適用 | P1 | M | `deflate` LZ77 デコード・ビット書込の `D24`/`D18` 到達、`dijkstra` CSV 単一パス化 |

## 設計

### バッチトレインのレーン構成とコミット計画（G70）

- 1 本のトレインブランチ（例: `perf/wave4-functional-parity`）を単一のウォームワークツリーで運用し、`target/` の増分ビルドを温存しながら 8 コミット＋締めくくり 1 コミット＝計 9 コミットを積む（並列化したい場合は、独立ファイル集合の `PR58` だけを別レーンで先行させ、コンパイラ 5 件を直列、最後に `PR59`・`PR60` を統合する：D3）。
- 推奨コミット順序：
  1. `PR55`（汎用パイプライン特殊化＋アンカリー化直接適用）
  2. `PR56`（共有 `match` `Copy` ペイロード `views`）
  3. `PR57`（大サイズ所有値 move-by-pointer・汎用 `sret`・`{ s with ... }` インプレース化）
  4. `PM28`（汎用再帰ニッチ＋パディング内タグ充填）
  5. `PM29`（同期 CE 直接下降＋小バッファスタック昇格＋`alloc-family` 統一）
  6. `PR58`（`PriorityQueue` 2 段トーナメント・ホールシフト＋`HashMap` 単一プローブ所有インターン）
  7. `PR59`（`Vec.fill`/`resize`＋線形所有 `Scratch` 再利用）
  8. `PR60`（`Vec.extend_within`・LE ワード追記・`Iter.split_byte`）
  9. `PW04` 締めくくり（`docs/language.md`・`docs/architecture.md` 再合成、`node scripts/gen-docs.mjs`、`target/release/tsuzuri` での 9 サンプル再計測、`benchmarks/results.md`・`benchmarks/results.html`・`benchmarks/algorithm/README.md`・`docs/benchmarks.md` 同期、`_perfs/README.md` 更新、`PW04` を `_perfs/_completed/` へ移動）
- `PM29` が `src/runtime/heap-small-native.ll` を変更するため、最終 CI トリガーコミット時には `ci:full` ラベルを付与し、全 5 ホスト（`darwin-arm64`, `linux-x64`, `linux-arm64`, `win32-x64`, `win32-arm64`）と WebAssembly（`wasm32`, `wasm64`, `simd128`）をすべて検証する（D5）。
- マージ方式は `gh pr merge <PR> --rebase`（または `--merge`）とし、8 つの子チケットコミットが個別に `git bisect` / `git revert` 可能な履歴を保つ（`AGENTS.md` CI 節）。

## 実装手順

1. トレインブランチ `perf/wave4-functional-parity` を最新 `origin/main` から作成し、必要ならベースライン `target/perf/PW04-before` とベースラインバイナリ `target/perf/PW04-compiler/tsuzuri` を保存する（D4）。
2. `PR55` → `PR56` → `PR57` → `PM28` → `PM29` → `PR58` → `PR59` → `PR60` の順に各チケットを実装する。
   - 各コミットで、対象チケットの T0/T1 テスト（対象 Rust テスト＋関連 Node スイート＋Native/WASM `-O0`/`-O3`）を通し、各チケットファイルを `_perfs/_completed/` へ移動・状態 `done`・チェックボックス消化まで 1 コミットで完結させる。
   - 各コミット後、`benchmarks/algorithm/run.mjs` のクイック計測または IR / `malloc` プローブでそのチケット単体の効果を確認・メモする（効果が出ない場合は停止条件 S1/S2 に従って原因を詰めてから次へ進む）。
3. 全 8 コミット完了後、フル T2 検証を実行する：
   - `cargo fmt --all -- --check`
   - `cargo clippy --workspace --all-targets -- -D warnings`
   - `node scripts/slot.mjs -- cargo nextest run --locked --workspace`
   - `sh scripts/check-runtime-includes.sh`
   - `node scripts/gen-docs.mjs`（および `--check`）・`node scripts/check-cli-docs.mjs`
   - `tests/benchmark_algorithm.mjs`・`tests/benchmark_report.mjs`・`tests/codegen_units.mjs`・`tests/debugger.mjs`・`tests/small_allocator.mjs`・`tests/computations.mjs`
4. リリースビルド（`cargo build --release --locked`）を作成し、同一計測機・9 サンプルで `benchmarks/algorithm/run.mjs`（3 スイート全 10 エントリ）と `benchmarks/run-apps.mjs` を再計測して `target/perf/PW04-after` に保存する。
5. `benchmarks/algorithm/README.md`・`benchmarks/results.md`・`benchmarks/results.html`・`docs/benchmarks.md`・`_perfs/README.md` を同期し、`PW04` 完了記録を追記して `_perfs/_completed/` へ移動する締めくくりコミットを作成する。
6. `TSUZURI_BIN=target/release/tsuzuri node scripts/check-pr-ready.mjs` を通し、`[skip ci]` で PR 作成 → レビュー収束 → `ci:full` ラベル付与・CI トリガー → 全グリーン確認後に `--rebase` でマージする。
7. companion リポジトリ `tatsuya-midorikawa/Tsuzuri-Reference` の新規標準ライブラリ API ページ（`HashMap`, `Vec`, `Bytes`, `ByteWriter`, `Iter`）を同期し、`check-docs.mjs` で検証する（D6）。

## テスト計画

- **各子チケットの単体・統合・IR・WASM テスト**: 各子チケットの「テスト計画」節をすべて実施する。
- **Wave 4 統合検証**:
  - フルワークスペース Rust テスト（`cargo nextest run --locked --workspace`）。
  - Native `-O0`/`-O3` および WebAssembly（`wasm32`, `wasm64`, `simd128`）での回帰検証。
  - `tests/benchmark_algorithm.mjs`（3 スイート全境界ケース・1 MiB コーパス一致・純粋関数型静的ガード・schema-1 検証）。
  - `tests/benchmark_report.mjs`・`node scripts/gen-docs.mjs --check`・`node scripts/check-cli-docs.mjs`・`sh scripts/check-runtime-includes.sh`・`node scripts/check-pr-ready.mjs`。
  - 9 サンプル before/after 比較で、`tsuzuri_fp` の大幅改善と命令型 `tsuzuri` / `run-apps.mjs` の無退行を確認する。

## ドキュメント

- 各子チケットが変更する章ソース（`docs/architecture/*.md`・`docs/language/*.md`）を締めくくりコミットで `docs/architecture.md`・`docs/language.md` へ再合成する（`node scripts/gen-docs.mjs`）。
- 再計測結果を [benchmarks/algorithm/README.md](../../benchmarks/algorithm/README.md)・[benchmarks/results.md](../../benchmarks/results.md)・[benchmarks/results.html](../../benchmarks/results.html)・[docs/benchmarks.md](../../docs/benchmarks.md) に反映する（`.github/instructions/benchmarks.instructions.md` と `PX06` 記録規約に準拠）。
- [_perfs/README.md](../README.md) の表と Wave 4 実測要約を更新する。
- companion リポジトリ `Tsuzuri-Reference` の更新対象ページ（`PR58`/`PR59`/`PR60` で追加された公開 API）を同期する。

## 受け入れ条件

- [x] 全 8 件の子チケット（`PR55`・`PR56`・`PR57`・`PM28`・`PM29`・`PR58`・`PR59`・`PR60`）が完了し、各自の受け入れ条件を満たして `_perfs/_completed/` へ移動されている（やむなく分離・見送る場合は理由と状態を明記）。
- [x] `target/perf/PW04-after`（9 サンプル・`dirty: false`）で `benchmarks/algorithm` 3 スイートの `Tsuzuri (FP)` がベースライン（`deflate` 4.181 ms / `regex` 2.253 ms / `dijkstra` 5.563 ms）から有意に高速化され、OS `malloc` 回数・`-O3` ビルド時間・バイナリサイズも改善している。
- [x] 命令型 `Tsuzuri`（`benchmarks/algorithm` および `benchmarks/run-apps.mjs`）に有意な退行がない。
- [x] `tsuzuri_fp` コア 3 ファイルが純粋関数型規律（`let mut`・`ref mut`・`while`・`for` ゼロ）を維持したまま全境界・1 MiB コーパス完全一致を通過する。
- [x] 全 T2 検証・`node scripts/check-pr-ready.mjs`・`ci.yml`＋`ci:full`（全 5 ホスト＋WASM）がすべてグリーンである。
- [x] 公開ドキュメント（`docs/language.md`・`docs/architecture.md`・`docs/benchmarks.md`・`benchmarks/results.*`・`_perfs/README.md`・`Tsuzuri-Reference`）が同期されている。

## 落とし穴

- **共有ホットスポットの途中編集によるマージ競合**: 子チケットコミット内では `docs/language/*.md`・`docs/architecture/*.md`・`std/*.tz` のみを編集し、`docs/language.md`・`docs/architecture.md`・`benchmarks/results.*`・`_perfs/README.md` の生成・更新は締めくくりコミット 1 回に集約すること（G70）。
- **負荷変動による見せかけの改善／退行**: 9 サンプル計測は他の重いビルド・テストをすべて止めたアイドル状態で連続実施し、必ずシステム負荷平均・コンパイラ SHA-256・`dirty: false` を記録すること（`PX06` 規約）。
- **完了済み `PW03`（`PR52`）との優先順位維持**: `PW03` で導入済みの `PR52`（`Array` 多段融合フック・名前つき関数非捕捉アダプタ）と本 Wave の `PR55` は共に `src/llvm/emitter_expr.rs` と `src/llvm_escape.rs` を編集するため、`Array` 多段融合フックが先にマッチしそれ以外が汎用 `Pipe` 正規化へ落ちる優先順位を守り、`apps/filter_pipeline` の退行を防ぐこと。

## 対象外

- 完了済みの `PW03` の施策（`PB48`〜`PB50`, `PM26`, `PM27`, `PR51`〜`PR54`）。
- 特定のベンチマーク名や関数名に依存する特殊ケース最適化。
- 新規言語構文の追加や既存所有権・借用規則の変更。

## 決定事項

- **D1**: 8 件の子チケットは 1 本のバッチトレイン PR（G70、1 チケット 1 コミット＋締めくくり 1 コミット）で一括実装し、`--rebase` でマージして個別 bisect 可能に保つ。
- **D2**: Wave 4 の子チケットは完了済みの `PW03`（Wave 3）以前のみに強く依存させ、Wave 順序規則（`_perfs/README.md`）に従って `PW03` の次段として即時実行可能にする。`PR52` の `Array` 多段融合フックとの共存は `PR55` で優先順位を明確化して保守する。
- **D3**: 同一 Wave 内の実装順序は弱い依存（`PR55 -> PR56 -> PR57 -> PM28`, `PR55 -> PM29`, `PR57 -> PR58 -> PR59 -> PR60`）で表し、`node scripts/repo-kb.mjs train` で全 8 件を一括選択できるようにする。
- **D4**: Before 基準は Wave 3 完了後 `ac87327f`（`target/perf/PW03-after`・`target/perf/pw03-fp`）とし、Wave 4 着手時の `main` にコンパイラ差分があれば同一計測機で `target/perf/PW04-before` を取り直す。
- **D5**: `PM29` が `src/runtime/heap-small-native.ll` を変更するため、トレイン PR の CI 実行には `ci:full` ラベルを付与して全 5 ホスト＋WASM を検証する。
- **D6**: 新規標準ライブラリ API（`PR58`・`PR59`・`PR60`）の公開ドキュメントは同一 Wave 完了と合わせて `Tsuzuri-Reference` へ同期する。

## 完了の記録（2026-12-16）

- **子チケット全 8 件完了（G70 1 チケット = 1 完結コミット＋締めくくり 1 コミット）**: `PR55`・`PR56`・`PR57`・`PM28`・`PM29`・`PR58`・`PR59`・`PR60` すべて独立コードレビュー（計 16 件の実害不具合修正・回帰テスト追加）およびフル T2 検証（`cargo nextest` 4,644/4,644、Node E2E 6 スイート、`tsuzuri test --doc std -O0/-O3` 1,887×2、`cargo clippy` 既定／`--no-default-features`、`sh scripts/check-runtime-includes.sh` 72 ファイル）を通過。
- **静穏 `PW04-after` 9 サンプル実測（`b1b19bdd`、SHA-256 `abe82e4a…`、`dirty: false` 全 282 行＋`apps` 全 11 種目、生データ `target/perf/PW04-after`）**:
  - `deflate` `Tsuzuri (FP)`: 幾何平均 **`4.181 → 3.445 ms`（−17.6%、対命令型 `1.59x → 1.34x`）**、`compress_fast` **`3.933 → 2.913 ms`（−25.9%、Go・C# 超え）**、`inflate` **`1.456 → 1.212 ms`（−16.8%）**、`-O3` ビルド `1,285.8 → 1,196.2 ms`（−7.0%）、`--strip` **`132.2 → 116.1 KB`（−12.2%）**。命令型も `2.627 → 2.570 ms`（−2.2%）と無退行。
  - `regex` `Tsuzuri (FP)`: 幾何平均 **`2.253 → 1.805 ms`（−19.9%、JavaScript 超え）**、`regex_captures` **`1.998 → 0.949 ms`（−52.5%・2.11 倍高速化、JavaScript 超え）**、`regex_dfa` `9.686 → 9.461 ms`、Captures RSS `3.55 → 3.42 MiB`。命令型 `-O3` ビルド `1,190.1 → 1,132.3 ms`（−4.9%）。
  - `dijkstra` `Tsuzuri (FP)`: 幾何平均 **`5.563 → 4.560 ms`（−18.0%、Go 4.708 ms 超え）**、`build` **`3.044 → 2.207 ms`（−27.5%）**、`sssp` **`6.493 → 5.682 ms`（−12.5%）**、`bidir` **`8.709 → 7.563 ms`（−13.2%）**、ピーク RSS **`5.08/5.53 → 4.86/5.09 MiB`（命令型・Rust より省メモリ）**、`-O3` ビルド `913.2 → 889.6 ms`。命令型 `-O3` ビルド `766.5 → 676.7 ms`（−11.7%）。
  - 既存 `apps` 11 種目（Node `v24.21.0`、`dirty: false`）: `csv_aggregate` −9.4%・`format_join` −6.8%・`tokenize` −6.3%・`filter_pipeline` −0.6% を含め全 11 種目で退行なし。
- **ドキュメント・レポート同期**: `node scripts/gen-docs.mjs` による `docs/language.md`・`docs/architecture.md` 再合成、`benchmarks/results.md`・`benchmarks/results.html`（`WORKLOADS`・`ALGO_SUITES`・全 13 DOM セクション VM 検証）・`benchmarks/algorithm/README.md`・`docs/benchmarks.md`・`_perfs/README.md` 同期、および companion リポジトリ `Tsuzuri-Reference` 6 ページ同期（`check-docs.mjs` 49 実行例・`check-cli-docs.mjs` 全 1,929 公開関数一致）を完了。
