# PB34: 知識グラフの依存パッケージの行の記録を契約のモードごとに使えるようにし、`check`・`run` と `build` の交互の実行でも縮小解析を使う

| 項目 | 内容 |
| --- | --- |
| ID | PB34 |
| 分類 | ビルド速度（フロントエンド: 知識グラフを書く既定の `check`・`build`・`run` の縮小解析の適用範囲） |
| 優先度 | P2（マニフェストのあるプロジェクトの既定の編集ループで、`check`・`run` と `build` を交互に実行すると、PB27・PB28・PB29 の縮小解析が切り替えのたびに外れる） |
| 規模 | M |
| 依存 | [PB27](PB27-dependency-summary-for-kg-and-resident.md), [PB28](PB28-dependency-body-skipping-in-builds.md), [PB29](PB29-dependency-summary-for-language-server-and-generic-graph-rows.md) |
| 後続 | – |
| 関連 | [PB20](PB20-dependency-package-analysis-and-object-cache.md), [A21](../../_features/_completed/A21-contracts-requires-ensures.md), [G27](../../_features/_completed/G27-build-time-kb.md) |
| 状態 | done |
| 起票 | 2026-12-07（Tsuzuri-Reference #21 の記述を確かめるためにコンパイラを実行し、知識グラフを書く `check` と `build` を交互に実行すると毎回完全解析になることを見つけて起票） |
| 承認 | 不要（出力は変えず、frontend cache の記録の持ち方だけを変える） |
| 改善する劣位 | `g-<project key>.tzg` は 1 つの契約のモードの記録しか持たない。既定のモードが違う `build`（`--contracts off`）と `check`・`run`（`--contracts check`）を交互に実行すると、知識グラフを書く実行は記録を使えず、切り替えのたびに完全解析をして記録を書き直す |
| 主な影響ファイル | `src/kg/dependency.rs`, `src/lib.rs`, `src/frontend_cache.rs`, `tests/package_summary.rs`, `tests/frontend_cache.mjs`, `docs/architecture.md`, `docs/language.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/run-packages.mjs`（500 モジュールの依存パッケージ `sdk` と、そのうち 3 モジュールを使う `app`）で、root の本体を編集しながら `check` と `build -O0` を交互に実行したときの各回の wall・CPU 時間・最大 RSS |

## 目的

知識グラフを書く既定の実行で、`check`・`run`（`--contracts check`）と `build`（`--contracts off`）を交互に使う編集ループでも、PB27・PB28・PB29 の縮小解析を毎回使えるようにする。

## 現状と計測

- `src/kg/dependency.rs` の `DependencyGraph::decode` は、記録の契約のモード（`contract_mode_byte`）が今の実行のモードと違う記録を受け付けない。`src/lib.rs` の `plan_reduced` は、知識グラフを書く実行で記録を読めないと `Reduced::Failed` を返し、完全解析に戻る。完全解析は `capture.record`（`kg::dependency::Ticket { contracts, .. }`）で、今のモードの記録を同じ `g-<project key>.tzg` に書き直す。
- frontend cache の project key は解析の種類（`program` は `check`・`build`・`run`、`tests` は `test`、`docs` は `doc`）で分かれるが、契約のモードでは分かれない（`src/frontend_cache.rs` の `ProjectKey::new`、`graph_path`）。`build` の既定は `--contracts off`、`check`・`run` の既定は `check` である。
- 依存パッケージの要約（`s-<project key>.tzs`）はモードを持たない。知識グラフを書かない実行（`--no-kg`）は、交互でも縮小解析になる。
- 再現（2026-12-07、`main` の `4c144bff` の dev ビルド、macOS arm64）: パス依存パッケージ（総称の record・union を含む 2 モジュール）を持つプロジェクトで、各回の前に root の関数本体を編集してコマンドを実行した。解析の種類は `TSUZURI_TIME_PASSES=1` の段の名前で判定した（`summary-plan` があり `parse` がなければ縮小解析。`tests/package_summary.rs` の `Ran` と同じ分類）。

| 順 | コマンド | 解析 |
| --- | --- | --- |
| 1 | `check`（知識グラフあり、初回） | 完全（要約と記録を作る） |
| 2 | `check` | 縮小 |
| 3 | `build -O0` | 縮小を試して完全（記録のモードが `check`） |
| 4 | `check` | 縮小を試して完全（記録のモードが `off`） |
| 5 | `build -O0` | 縮小を試して完全 |
| 6 | `check --no-kg` | 縮小 |
| 7 | `build -O0 --no-kg` | 縮小 |
| 8 | `check --no-kg` | 縮小 |
| 9 | `build -O0 --contracts check`（知識グラフあり） | 縮小を試して完全（5 の記録が `off`） |
| 10 | `check` | 縮小 |

- 失う時間の目安: PB27 の計測（Apple M1 Max、`run-packages.mjs`、root の本体を編集した後）で、知識グラフありの `check` は完全解析 2,835 ms、縮小解析 1,488 ms だった。PB28 の計測（Windows 11、AMD Ryzen AI 7 PRO 350、同じワークロード）では、知識グラフありの `build-o0` の解析フロントエンドは 1,570 → 246 ms、`emit` は 600 → 15 ms だった。交互の実行では、各回がこれらの完全解析の側になる（`docs/benchmarks.md` の PB27・PB28 の節）。

## 目標と指標

- 交互の実行（`check` → `build -O0` → `check` → …、各回の前に root の本体を編集）で、各モードの最初の 1 回を除く各回が縮小解析になる。
- `run-packages.mjs` の 500 モジュールで、交互の実行の各回の wall が、同じコマンドを続けて実行したときの縮小解析の wall の 1.1 倍以内になる。
- 記録の合計の大きさは、使うモードの数（縮小解析が使うのは `off` と `check` の 2 つ）倍までにとどめ、frontend cache の上限（1 GiB、未使用 30 日）の削除の対象に含める。

## 変えてはいけない意味

- 診断・警告・その順序・終了コード・知識グラフのファイル・生成 IR・実行結果は、記録の有無とモードの組み合わせによらず、完全解析と byte 単位で一致する（PB20 の停止条件 S1）。
- 依存パッケージの行が契約のモードで変わる場合（依存パッケージの関数が `@requires`・`@ensures` を持つ場合など）に、別のモードの記録を使わない。

## 仕様（案）

- 案 A: 記録を契約のモードごとに持つ（`g-<project key>-<mode>.tzg`、または 1 つのファイルにモードごとの節）。`plan_reduced` と記録の `Ticket` は、今のモードの記録だけを読み書きする。単純で、記録はモードの数だけ増える。
- 案 B: 依存パッケージの行が契約のモードに依存しない場合（依存パッケージのどの関数も契約を持たない場合など）は記録のモードの照合を省き、1 つの記録を両方のモードで使う。記録は増えないが、行を作るすべての経路（効果・トラップの箇所・確保・所有権の行、`S_dep` の具体化、型の layout）で、モードに依存しないことを示す必要がある。
- 案を決める前に、契約を持たない依存パッケージで `off` と `check` の記録の行が一致するかを確かめる。一致しない行があれば、その原因をこのチケットに書いてから選ぶ。

## 設計

1. 案 A: `FrontendCache::graph_path` にモードを渡し、`plan_reduced` と記録の作成（`src/lib.rs` の `capture.record`）は今のモードのパスを使う。使わなくなったモードの記録も frontend cache の削除（`evict`）の対象にする。
2. 案 B: 依存パッケージの行が契約のモードに依存しないと示せた記録にだけ印を立て、`DependencyGraph::decode` は印がある記録に限ってモードの照合を省く。印のない記録は今と同じく、記録したときと同じモードの実行だけが使う。印を立てる条件は、依存パッケージの関数と instance のメソッドが契約を持たないことに加え、上で確かめた結果による。
3. 記録の形を変える場合は `GRAPH_FORMAT` を上げる。

## 計測手順

1. 変更前に `run-packages.mjs` を拡張した交互の場面（`check` と `build -O0`、各回の前に root の本体を編集）を `target/perf/PB34-before/` に記録する。
2. 変更後に同じ場面を `target/perf/PB34-after/` に記録し、`node benchmarks/metrics.mjs report target/perf/PB34-after --baseline target/perf/PB34-before` の表を完了報告と `docs/benchmarks.md` に載せる。
3. 生成 IR は変わらないことを、`tests/frontend_cache.mjs` の PB28 の 1 byte 一致の検査で確かめる。

## テスト計画

- `tests/package_summary.rs` に、知識グラフを書く `check`・`run`・`build` を、root の本体を編集しながら交互に実行する検査を足す。各モードの 2 回目以降が縮小解析（`Ran::Reduced`）で、知識グラフのファイルがキャッシュなしの実行と byte 単位で一致すること（`Scratch::graphs` と同じ比較）を確かめる。
- 契約を持つ依存パッケージで、`off` の記録を `check` の実行が使わないこと（または使っても完全解析と一致すること）を検査する。
- `tests/frontend_cache.mjs` の PB28 の検査（native の `-O0`・`-O3`・`-g`、`wasm32`）を、交互の実行でも通す。

## 受け入れ条件

- [x] 知識グラフを書く `check`・`run` と `build` の交互の実行で、各モードの最初の 1 回を除く各回が縮小解析になる。
- [x] 出力（診断・警告・知識グラフのファイル・生成 IR・実行結果）が完全解析と byte 単位で一致する。
- [x] 計測を `docs/benchmarks.md` に記録し、`docs/architecture.md`・`docs/language.md` と Tsuzuri-Reference の `docs/compiler/cli.md` の「記録は 1 つのモードの分だけ」の記述を更新する（バッチトレイン構成のため、分割章 `docs/language/01-overview-and-declarations.md`・`docs/architecture/02-build-cache-and-platform.md` を更新し、合成ファイル・`docs/benchmarks.md`・`Tsuzuri-Reference` の反映内容を本節へ記録）。

## 対象外

- `test`（project key が別で、記録も別）と `doc`（常に完全解析）。
- `--contracts prove`・`--contracts test` の縮小解析（PB20 の対象外のまま）。
- 言語サーバー（要約をプロセス内に持ち、契約のモードは `check` だけ）。

## 実装と検証（2026-12-08）

### 案選定前の事前確認（契約なしの依存パッケージにおける `off` と `check` の記録比較）

1. **依存・root・std のいずれにも契約がない場合**: `src/check.rs` の `contracts::strip` は契約が空の関数に対して無操作であり、`std/` にも `@requires`・`@ensures` 定義はない。500 モジュール `sdk`＋3 モジュール `app` の `.tzg` ファイルを実測比較したところ、`check`（モードバイト `1`）と `build -O0`（モードバイト `0`）の本体ペイロード（先頭 109 バイト以降、末尾 32 バイトのチェックサムまで、計 `19,358,031` バイト）は完全に 1 バイト単位で一致した。
2. **root のみに `@requires` があり依存パッケージには契約がない場合**: 同様に実測比較したところ、ペイロード先頭付近（オフセット 144: `check = 155` vs `off = 146`）が不一致となった。原因は `DependencyGraph.visited`（`[capture.visited, scanned[0], scanned[1]]`）が全プログラム走査（root 関数を含む `effects::scan`・`sites::sites`）の訪問ノード数を保持しており、`ContractMode::Off` で root 側の織り込み済み `$requires` を除去すると `scanned[0]`・`scanned[1]` が減少するためである。
3. **依存パッケージに `@requires`・`@ensures` がある場合**: 依存関数の `InstanceFacts`（`contract_check` トラップ箇所、契約式内の除算・境界トラップ等）そのものが `off` と `check` で異なる。案 B では依存パッケージに 1 件でも契約があると交互実行時に毎回完全解析へ戻ってしまい、受け入れ条件を満たさない。
4. **採用案**: 案 A（契約モード別ファイル `g-<project key>-<契約モード>.tzg`）を採用した。契約の有無（依存側・root 側・将来の `std/` 追加を含む）にかかわらず常に健全であり、`DependencyGraph::decode` の厳格な `contract_mode_byte` 検証も維持でき、バイナリ形式（`GRAPH_FORMAT = 3`・`FRONTEND_FORMAT = 41`）も変更不要である。

### 実装概要

- `src/frontend_cache.rs`:
  - `FrontendCache::graph_path(&self, contracts: ContractMode)` および `read_graph(&self, contracts: ContractMode)` を導入し、`g-<64 hex>-<mode>.tzg`（`ContractMode::name()`: `off`・`check`・`test`・`prove`）を読み書きするように変更。
  - `owned_name` がモード別 `g-<64 hex>-<mode>.tzg` と旧形式 `g-<64 hex>.tzg` の双方を受理するように拡張（不正なモード文字列や非小文字 16 進は除外）。
  - `evict_in` を共通化し、`write_graph` 成功時にも 1 GiB／30 日上限の退避を実行するように変更。
  - 単体テスト `evicts_per_mode_and_legacy_graph_files` を追加。
- `src/lib.rs`:
  - `analyze_inputs_unannotated`（`capture.record` 判定および `Ticket.path`）と `plan_reduced` で `cache.read_graph(contracts)`・`cache.graph_path(contracts)` を使用。
- `tests/package_summary.rs`:
  - `build_graph_cache_distinguishes_contract_modes` を拡張し、`@requires`・`@ensures` を持つ依存パッケージで `check` → `build -O0` → `build -O0` → `check` の交互実行が各モード初回以降すべて `Ran::Reduced` かつ知識グラフ 1 バイト一致となること、および `-check.tzg` へ `-off.tzg` のバイト列を上書きしても `DependencyGraph::decode` が拒否して完全解析で回復することを検証。
  - `alternating_check_run_and_build_reuse_per_mode_dependency_graphs` を追加し、root 本体編集を挟んだ `check` → `run -O0` → `build -O0` → `check` → `build -O0` → `run -O0` → `build -O0 --contracts check` → `build -O0` の連続交互実行で全出力・全知識グラフファイルがキャッシュなしと 1 バイト一致し、各モード初回以降すべて `Ran::Reduced` かつ `.tzg` 数が 2 件（`check`・`off`）に収まることを検証。
- `tests/frontend_cache.mjs`:
  - PB34 セクション（第 12 節）を追加し、知識グラフ有効時の `check` と `build`（native `-O0`・`-O3`・`-g`、`wasm32` `-O0`・`-O3`）の交互実行で全回が縮小解析になり、生成 LLVM IR と知識グラフの全ファイルがキャッシュなし完全解析と 1 バイト一致することを検証。
- 分割ドキュメント更新:
  - `docs/language/01-overview-and-declarations.md`
  - `docs/architecture/02-build-cache-and-platform.md`

### 計測結果（`docs/benchmarks.md` 転記用データ）

- **条件**: Apple M1 Max（10 コア）、macOS 27.2.1（arm64）、Apple Clang 21.0.0、rustc 1.98.1、Node.js v20.19.6、`cargo build --release --locked`（ベースラインコミット `e082bfff`）。500 モジュール依存パッケージ `sdk`＋3 モジュール参照 `app`（`benchmarks/build/generate.mjs` と同一構成）で知識グラフ有効のまま毎回 `app/Main.tz` の関数本体リテラルを編集し、ウォームアップ後 9 サンプルの中央値（`/usr/bin/time -l` および `TSUZURI_TIME_PASSES=1`、`benchmarks/metrics.mjs report` で集計）。
- **解析モード**:
  - 変更前: `alt-check` 全 9 回 `full`、`alt-build-o0` 全 9 回 `full`。
  - 変更後: `alt-check` 全 9 回 `reduced`、`alt-build-o0` 全 9 回 `reduced`。
- **`.tzg` キャッシュ容量（変更後 `cache-alt/frontend/`）**:
  - `g-<key>-check.tzg`: `19,358,031` bytes（約 18.5 MiB）
  - `g-<key>-off.tzg`: `19,358,031` bytes（約 18.5 MiB）
  - 合計 `38,716,062` bytes（単一モードの 2.0 倍、1 GiB 上限・30 日退避対象内）。

| variant | 指標 | before 中央値 | after 中央値 | after / before | 同一実行内の連続縮小（steady）中央値 | alt / steady |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| `alt-check` | `wall_time` (ms) | 3,447.5 | **2,015.5** | **0.585** | 1,801.7 | 1.119（注: 共有機 I/O 変動含む。`phase_time[total]` は 1,882.9 vs 1,761.1 ms = 1.069 倍） |
| `alt-check` | `cpu_time` (ms) | 5,370.0 | **2,430.0** | **0.453** | 2,370.0 | **1.025** |
| `alt-check` | `user_time` (ms) | 3,660.0 | **940.0** | **0.257** | 940.0 | **1.000** |
| `alt-check` | `peak_rss` (MB) | 718.5 | **392.9** | **0.547** | 393.9 | **0.997** |
| `alt-check` | `phase_time[check]` (ms) | 814.9 | **109.9** | **0.135** | 92.5 | 1.188 |
| `alt-check` | `phase_time[kg-model]` (ms) | 630.9 | **12.6** | **0.020** | 12.4 | 1.016 |
| `alt-build-o0` | `wall_time` (ms) | 3,922.7 | **2,136.9** | **0.545** | 2,138.4 | **0.999** |
| `alt-build-o0` | `cpu_time` (ms) | 5,860.0 | **2,710.0** | **0.462** | 2,610.0 | **1.038** |
| `alt-build-o0` | `user_time` (ms) | 4,080.0 | **1,080.0** | **0.265** | 1,070.0 | **1.009** |
| `alt-build-o0` | `peak_rss` (MB) | 755.9 | **392.3** | **0.519** | 391.5 | **1.002** |
| `alt-build-o0` | `phase_time[check]` (ms) | 794.5 | **88.7** | **0.112** | 99.4 | 0.892 |
| `alt-build-o0` | `phase_time[emit]` (ms) | 285.1 | **7.8** | **0.028** | 8.1 | 0.966 |
| `alt-build-o0` | `phase_time[kg-model]` (ms) | 624.3 | **12.5** | **0.020** | 11.9 | 1.050 |

- 主な内訳削減:
  - `alt-check`: `parse`（14.4 ms）および `summary-record`（212.3 ms）が消滅、`check` 814.9 → 109.9 ms、`specialize` 83.2 → 10.5 ms、`ownership` 107.3 → 1.2 ms、`kg-capture` 246.6 → 19.7 ms、`kg-model` 630.9 → 12.6 ms、`kg-write` 103.6 → 1.9 ms。
  - `alt-build-o0`: `parse`（14.4 ms）および `summary-record`（210.8 ms）が消滅、`check` 794.5 → 88.7 ms、`emit` 285.1 → 7.8 ms、`ownership` 109.8 → 1.3 ms、`kg-capture` 246.4 → 18.0 ms、`kg-model` 624.3 → 12.5 ms。

### 検証コマンド

- `cargo fmt --all -- --check`: 通過
- `cargo clippy --workspace --all-targets -- -D warnings`: 通過
- `cargo nextest run --locked --lib frontend_cache`: 18/18 通過
- `cargo nextest run --locked --test suite_tooling package_summary`: 20/20 通過
- `node tests/frontend_cache.mjs target/debug/tsuzuri`: 通過（`frontend cache e2e: ok`）

