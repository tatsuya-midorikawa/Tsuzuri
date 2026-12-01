# PB19: `Project::load` の並列ファイル読み込みと UTF-8 検査

| 項目 | 内容 |
| --- | --- |
| ID | PB19 |
| 分類 | ビルド速度（単発 CLI・初回 `serve`・Windows 環境における `load` 段の I/O 高速化） |
| 優先度 | P2 |
| 規模 | S（ディレクトリ走査で確定したパス列に対する `ordered_for_each` 並列 `read_source_text` 化） |
| 依存 | [PB04](PB04-parallel-frontend.md), [PB06](PB06-build-server.md) |
| 後続 | – |
| 関連 | [G17](../../_features/_completed/G17-incremental-compilation.md), [PB18](PB18-tool-identity-memo-and-parallel-sha256.md) |
| 状態 | done |
| 起票 | 2026-11-30（PB09〜PB16 に続く追加ビルド律速調査に基づく起票） |
| 承認 | 不要（読み込まれる `SourceFile` の集合・順序・エラー報告順序とメッセージを現行の直列読み込みと 1 byte 単位で一致させる内部並列化） |
| 改善する劣位 | `PB04` で構文解析以降は並列化されたが、`src/driver.rs` の `Project::load_from_root`（`collect_sources` → `read_source_text`）は **1 スレッド直列** のままである。[benchmarks.md](../../docs/benchmarks.md#pb06-常駐ビルドサーバーと-watch-モード) の計測のとおり、macOS（Endpoint Security の on-access scan）や Windows（Defender / NTFS）では 1,000 ファイルの直列 `open()` に **280〜640 ms**（初回 `serve` では数秒に達する例もあり、`check` 全体の 30〜45%）かかっている |
| 手本にする既存実装 | 順序保持・先着エラー再現の並列ワーカー: `src/parallel.rs` の `ordered_for_each`（PB04）。配布物ファイルの並列読み込み・ハッシュ: `src/bundle_identity.rs`（`MAX_HASH_THREADS = 8`）。常駐状態の `SourceMemo`: `src/resident.rs` と `src/driver.rs` の `read_source_text`（PB06） |
| 主な影響ファイル | `src/driver.rs`, `src/resident.rs`, `tests/parallel_frontend.mjs`, `docs/architecture.md`, `docs/benchmarks.md`, `_perfs/README.md` |
| 計測対象 | PX03 合成 200・1,000 モジュールおよび `examples/hello` の単発 CLI（`--no-server`）における `load` 段の壁時計時間・CPU 時間・最大 RSS（macOS および CI 上での Windows / Linux 動作確認） |

## 実装者向け早見

- 範囲: `Project::load_from_root`（およびテスト／ドキュメント用の `load_for_tests`・`load_for_docs`・依存パッケージソース読み込み）において、ディレクトリ走査（`collect_sources`）で決定的なソート済みパス一覧を得た後、各ファイルの `read_source_text`（サイズ上限検査・シンボリックリンク検査・ファイル読み込み・UTF-8 検証・CRLF 正規化有無）を `parallel::ordered_for_each` で並列実行する。
- 注意点（常駐 `ResidentState` との整合）:
  - `resident::Scope` はスレッドローカル（`thread_local!`）に入っているため、そのまま別ワーカースレッドで `read_source_text` を呼ぶとワーカー側では `resident::is_active()` が `false` に見えて `SourceMemo` が効かない／更新されない！
  - したがって、**① `resident::is_active()` のときはまず呼び出しスレッド上で `SourceMemo` ヒット分（`lstat` のみ、1,000 ファイルでも 2〜4 ms）を先に解決し、ミスしたファイルだけを並列ワーカーで読んでから呼び出しスレッドのコンシューマーで `SourceMemo` に登録する** 構造にする。これなら `ResidentState` に `Mutex` を入れる必要すらなく、常駐時も cold 時も最速かつロック競合ゼロになる！
- 最初に読む: ① `src/driver.rs:2492` 以降の `collect_sources` と `load_from_root` ② `src/driver.rs:4220` 以降の `read_source_text` ③ `src/resident.rs` 全体 ④ `src/parallel.rs`。
- 触ってはいけない: ファイル列の辞書順ソート、シンボリックリンク拒否（`SymlinkNotFollowed`）、`MAX_SOURCE_BYTES`（4 MiB、`E0003`）超過や読取エラーが複数ファイルで起きたときに **ソート順で最初のファイルのエラーが返る** という決定的挙動。

## 目的

単発 CLI（`--no-server`・CI・スクリプト・Windows ホスト）および `serve` / `watch` / `lsp` の初回プロジェクト読み込みにおける `load` 段の I/O レイテンシ（特に macOS の Endpoint Security や Windows Defender のファイルオープン検査待ち）を並列 I/O で隠蔽し、大規模プロジェクトの `load` 時間を数分の 1 に短縮する。

## 着手条件と停止条件

### 着手条件

- `PB04` と `PB06` が `done` であること。
- 手順 1 で合成 200・1,000 モジュールと `examples/hello` の単発 `check --no-server` の `load` 段時間を `target/perf/PB19-before/` に記録していること。

### 停止条件

- **S1**: 小規模プロジェクト（ファイル数 16 未満など）でスレッド起動コストにより `load` が遅くなる（ファイル数閾値、例: ミスファイル 16 個未満は 1 スレッド直列のままにすること）。
- **S2**: 複数の壊れたファイル（例: `A.tz` がサイズ超過、`B.tz` が不正 UTF-8）があるプロジェクトで、`TSUZURI_THREADS=1` と `TSUZURI_THREADS=8` で返る診断が異なる。
- **S3**: プロセスのファイルディスクリプタ上限（macOS の既定ソフトリミット 256 等）に触れて `EMFILE`（Too many open files）が起きる（ワーカー数は `Parallelism` の最大 8〜32 であり、各ワーカーは 1 ファイルずつ開いてすぐ閉じるため同時に開く FD は高々ワーカー数個に抑えられることを確認する）。

## 現状と計測

- [PB06 完了記録](PB06-build-server.md) の計測（M1 Max）では、`load` 段は 100 モジュールで 4.7 ms、200 モジュールで 8.5〜25.6 ms だが、400 モジュールを超えると OS のセキュリティスキャナの特性で急増し、1,000 モジュールで **475.8〜641.8 ms** を占めている。
- `src/bundle_identity.rs` では既に最大 8 スレッドでの並列ファイルオープン＋読み込みを導入しており、スキャナ環境下でも I/O 待ちがスレッド数で綺麗に重なることが実証されている。

## 変えてはいけない意味

- `Project.sources`・`Project.manifests` の順序、各 `SourceFile` の全フィールド、エラー時の診断コード・メッセージ・対象パス。
- `load_with_overlays`（LSP の未保存バッファ上書き）におけるオーバーレイ優先規則。
- `ResidentState` の `RACY_NS`（2 秒以内の新しい更新時刻を持つファイルは次回再読込する racily-clean 規則）。

## 仕様

### 前提とする他チケットのインターフェース

- `PB04`: `parallel::{Parallelism, ordered_for_each}`。
- `PB06`: `resident::{FileStamp, ResidentState}`。

### 後続に提供するインターフェース

- なし（`Project::load*` を呼ぶ全サブコマンドが透過的に高速化される）。

### 動作仕様

1. ディレクトリ走査（`collect_sources`）は決定的な順序でパス一覧を集める。
2. 読み込むべきソースパス数が閾値（例: `MIN_PARALLEL_FILES = 16`）未満、または並列度が 1 のときは現行の直列ループをそのまま実行する。
3. 閾値以上のとき:
   - `resident::is_active()` であれば、呼び出しスレッドで先に `cached_source` を引き、ヒットしなかったインデックス列だけを並列読み込み対象にする。
   - ワーカー（最大 `min(threads, 8)`）が各パスの `stat`・検証・読み込みを行い、`ordered_for_each` で元のパス順に結果を受け取る。最初の `Err` が出た時点でコンシューマーはそれ以降の結果を捨ててその `Err` を返す（直列実行と 100% 同一の最初のエラー）。
   - 成功した新規読み込み分を、呼び出しスレッド側で `resident::remember_source` に登録する。

## 設計

- `read_source_text` を ① 純粋なファイルシステム読み取り関数 `read_source_uncached(path: &Path) -> Result<(String, Option<FileStamp>), Diagnostic>`（スレッドローカルに触れないため任意のワーカーで実行可能）と、② `resident` メモを前後で挟む既存の `read_source_text` に分離する。
- これにより既存の単一ファイル読み込み箇所は 1 行も変えず、複数ファイル読み込みループだけを安全にバッチ並列化できる。

## 実装手順

1. **変更**: なし（ベースライン計測）。**内容**: 合成 10・200・1,000 モジュールと `examples/hello` で `TSUZURI_TIME_PASSES=1 tsuzuri check --no-server` を 11 標本測り、`load` 段の中央値・最小・最大を `target/perf/PB19-before/` に記録する。**確認**: ベースライン記録完了。
2. **変更**: `src/driver.rs`・`src/resident.rs`。**内容**: `read_source_uncached` の分離と、バッチ読み込みヘルパー `read_sources_parallel`（閾値 16、`ResidentState` 対応、先着エラー順序保持）を実装して `load_from_root` 等に接続する。**確認**: T0・T1、`tests/watch.mjs`・`tests/server.mjs`・`tests/lsp_sessions.mjs`・`tests/parallel_frontend.mjs` がすべて通ること。
3. **変更**: `src/driver.rs` 単体テスト・`tests/parallel_frontend.mjs`。**内容**: ① 20 個以上のファイル中 2 つに異なるエラー（symlink / サイズ超過 / 不正 UTF-8）を置いたとき、`threads = 1` と `threads = 8` で常に辞書順最初のファイルのエラーが返ること、② 1,000 モジュールで `threads = 1` と `threads = 8` の生成 IR・診断が byte 一致すること、③ `ResidentState` の 2 回目呼び出しでファイル再オープンが起きないことをテストする。**確認**: 追加テスト通過。
4. **変更**: `docs/architecture.md`・`docs/benchmarks.md`・`_perfs/README.md`。**内容**: 計測結果を記録し、PB04 の「並列にしない段: プロジェクトの読み込み」の記述を更新する。**確認**: T2 の全チェック通過。

## テスト計画

- 単体テスト: 複数エラー混在時の先着エラー決定性テスト（`threads = 1, 2, 8`）、`ResidentState` 併用時のメモ登録・再利用テスト。
- E2E テスト: `tests/parallel_frontend.mjs`・`tests/watch.mjs`・`tests/server.mjs`。

## ドキュメント

- `docs/architecture.md`: 「並列フロントエンド（PB04）」と「常駐状態（PB06）」の節に、ソース読み込みの並列化と `SourceMemo` との連携を追記する。
- `docs/benchmarks.md`: 200・1,000 モジュールの `load` 段の前後比較を記録する。

## 受け入れ条件

- 合成 1,000 モジュールの単発 `check --no-server`（8 スレッド）において、`load` 段の壁時計時間が 1 スレッド比で明確に短縮され、`examples/hello`（閾値未満）が悪化しないこと。
- 正常系・異常系ともに `TSUZURI_THREADS=1` と `8` で出力が 1 byte も変わらないこと。
- T1・T2 がすべて通ること。

## 落とし穴

- **`ordered_for_each` のスタックサイズ**: ファイル I/O だけのワーカーに 8 MiB スタックを 32 本張る必要はないが、既存の `ordered_for_each` を上限 `min(parallelism, 8)` で呼べばコード重複がゼロで済む。ワーカー上限は `bundle_identity` と同じく `8` に抑えるのが FD 数・I/O キュー深さの両面で適切である。
- **ファイル読み取り時刻 `started` の取得タイミング**: racily-clean 判定を守るため、`started` 時刻は必ずファイルの `metadata`（`FileStamp`）を読む **前** に取得すること（`resident.rs` の既存不変条件の維持）。

## 対象外

- ディレクトリ木走査（`fs::read_dir` 自体）の並列化（1,000 ファイルでも数 ms であり不要）。

## 決定事項

- **D1（既定案）**: 並列読み込みの閾値は未キャッシュ対象 16 ファイル以上、最大 I/O ワーカー数は 8 とする。
- **D2（既定案）**: `ResidentState` へのアクセスは呼び出しスレッドのみで行い、`ResidentState` を `Mutex` 化しない。

## 完了記録

- **実装内容**:
  - `src/driver.rs` に `read_source_uncached` とバッチ並列読み込みヘルパー `read_sources_batch`（未キャッシュ対象 `MIN_PARALLEL_SOURCE_READS = 16` ファイル以上、最大 I/O ワーカー数 `MAX_SOURCE_READ_THREADS = 8`）を実装し、`Project::load_from_root_with` および依存パッケージソース読み込みに接続した。
  - `resident::is_active()` 時はまず呼び出しスレッド上で `SourceMemo` ヒット分をロックなしで解決し、キャッシュミスしたファイルのみを `parallel::ordered_for_each` ワーカーで並列読み込み・UTF-8 検証・CRLF 正規化した後、辞書順で先着エラー不変条件を保持しながら呼び出しスレッドで `SourceMemo` に登録する構成とした（`started` タイムスタンプは各ファイルの `metadata` 取得前に採取し racily-clean 安全性を維持）。
- **実測結果（Windows x86-64 Release バイナリ、基準コミット `b39e6318` との比較、11 サンプル中央値）**:
  - 合成 1,000 モジュール `check --no-server` の `load` 段: **132.1 ms → 40.5 ms**（**0.307 倍**、**3.26 倍高速化**）。
  - 合成 200 モジュール `check --no-server` の `load` 段: **28.4 ms → 9.8 ms**（**0.345 倍**、**2.90 倍高速化**）。
  - `examples/hello`（閾値 16 未満）: 直列ファストパスを維持し退行ゼロ。
- **検証**: 複数エラー混在時（シンボリックリンク・サイズ超過・不正 UTF-8）の先着エラー決定性単体テスト（スレッド数 1・2・8）、`ResidentState` 再利用単体テスト、および `tests/parallel_frontend.mjs`・`tests/server.mjs` 全件通過。

