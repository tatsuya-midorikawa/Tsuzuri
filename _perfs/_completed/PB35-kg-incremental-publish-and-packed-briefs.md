# PB35: ビルド時ナレッジグラフ出力（kg-publish）の差分 in-place 更新と個別 L2 ブリーフ小ファイル I/O 解消

| 項目 | 内容 |
| --- | --- |
| ID | PB35 |
| 分類 | ビルド速度・コンパイル時メモリ（インクリメンタルビルドのファイルシステム I/O およびピーク RSS 削減） |
| 優先度 | P0 |
| 規模 | M |
| 依存 | [G27](../../_features/_completed/G27-build-time-kb.md), [PB27](PB27-dependency-summary-for-kg-and-resident.md), [PB29](PB29-dependency-summary-for-language-server-and-generic-graph-rows.md), ([PB34](PB34-kg-dependency-rows-per-contract-mode.md)) |
| 後続 | – |
| 関連 | [PB07](PB07-incremental-codegen.md), [PB13](PB13-parallel-thinlto-and-lto-cache.md) |
| 状態 | done |
| 起票 | 2026-12-11（`v2026.12.10` 多言語ビルド比較の再実測および `TSUZURI_TIME_PASSES=1` フェーズ監査に基づく起票、HEAD `a285eb64`） |
| 承認 | Phase 1（出力ディレクトリ構造・ファイル内容を 1 バイトも変えない差分 in-place 更新）は不要。個別 `brief/L2/*.md` の索引パック化（出力ファイル構成変更）を選ぶ場合のみ要承認 |
| 改善する劣位 | 合成 20 モジュールの 1 モジュール本体編集 `-O0` 再ビルド（835.1 ms、Go 554.0 ms・C++20 574.7 ms・Rust 740.6 ms に対して劣位）において、`kg-*` 全体で 456.2 ms（うち `kg-publish` 単体で 400.1 ms＝全体の 52%）を消費している。合成 200 モジュールの `-O3 --lto thin` 本体編集（2,534.7 ms）でも、`tool.clang`（181.1 ms）に対し `kg-*` が 1,204.2 ms（47.5%）と追加ピーク RSS +103.5 MiB（208.7 → 312.2 MiB）を消費している |
| 手本にする既存実装 | ダイジェスト比較とマーカー検証: `src/kg/write.rs` の `publish_with_deferred`・`has_marker`・`read_marker`、`src/kg/manifest.rs` の `Manifest`。遅延ブリーフ描画: `src/kg/brief.rs` の `DeferredBriefs` |
| 主な影響ファイル | `src/kg/write.rs`, `src/kg/brief.rs`, `src/kg/manifest.rs`, `src/kg/mod.rs`, `src/lib.rs`, `tests/kg.rs`, `tests/kg_build.rs`, `benchmarks/run-build.mjs`, `docs/architecture/02-build-cache-and-platform.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/run-build.mjs` の合成 20・200・1,000 モジュールにおける `build-edit-body`・`build-edit-signature`（`-O0` および `-O3 --lto thin`）のウォールタイム・`kg-*` 各フェーズ時間・ピーク RSS |

## 実装者向け早見

- 範囲: `src/kg/write.rs` の公開経路における全ファイルステージング＋全ファイル `unlink` 往復の解消と、`CheckedModule`・知識グラフ間のピークメモリ重複の削減。
- 最初に読む: ① `src/kg/write.rs:180-405`（`unlink_files_parallel` と `publish_with_deferred`） ② `src/kg/brief.rs`（`DeferredBriefs`） ③ `src/lib.rs` の `kg-*` フェーズ呼び出し順序。

## 目的

知識グラフ（`target/tz/kg`）の決定性と既存 CLI クエリ契約（`tsuzuri kg show` / `brief` / `tests-for` / `callers`）を完全に維持したまま、1 モジュール編集時の `kg-publish` 所要時間を **数百 ms から数十 ms 以下へ短縮**し、20 モジュール `-O0` インクリメンタル再ビルドで Go（554 ms）・C++20（575 ms）を上回る 400 ms 台を達成する。

## 着手条件と停止条件

### 着手条件
- 変更前の `syn20`・`syn200` における `build-edit-body`（既定および `--no-kg`）の `TSUZURI_TIME_PASSES=1` 内訳とピーク RSS を `target/perf/PB35-before/` に記録していること。

### 停止条件
- **S1**: 差分更新後の `target/tz/kg` 配下の全ファイル集合および各ファイルのバイト列が、クリーン出力時と 1 バイトでも食い違う場合。
- **S2**: 並行する複数プロセスが同一 `target/tz/kg` へ書き込んだ際に、新旧リビジョンのファイル混在（torn write）が発生しうる場合。
- **S3**: Windows（NTFS ファイルロック）・macOS（APFS）・Linux（ext4/tmpfs）のいずれかで置換失敗や残骸ディレクトリが発生する場合。

## 現状と計測

Apple M1 Max（macOS arm64、`tsuzuri 2026.12.10` Release、`dirty: false`）での実測値は以下のとおりである。

- **合成 20 モジュール `-O0` 本体編集再ビルド**:
  - 既定（KG あり）: `total_ms = 876.45 ms`（RSS `91.9 MiB`）— 内訳: `check` `90.0 ms`, `kg-capture` `21.7 ms`, `kg-model` `12.9 ms`, `kg-brief` `13.3 ms`, **`kg-publish` `400.06 ms`**, `emit` `17.2 ms`, `tool.clang` `163.6 ms`。
  - `--no-kg` 指定時: `total_ms = 445.78 ms`（RSS `78.7 MiB`）— Go 1.27.5（`554.0 ms`）・C++20（`574.7 ms`）・Rust 単一 crate（`740.6 ms`）より高速。
  - `syn20` の `target/tz/kg` には **327 個**の通常ファイル（主にシンボル別の `brief/L2/*.md`）が生成されており、毎回ステージングディレクトリへの 327 回の `hard_link` / `write` と、ディレクトリ `rename` 後の旧 327 ファイルに対する並列 `remove_file` が APFS ディレクトリロック競合を招いている。
- **合成 200 モジュール `-O3 --lto thin` 本体編集再ビルド**:
  - `total_ms = 2,534.70 ms`（RSS `312.2 MiB`）のうち、`tool.clang` は `181.14 ms` に過ぎない一方、`kg-*` 合計が **`1,204.2 ms`**（うち `kg-publish` `665.06 ms`、`kg-model` `230.76 ms`、`kg-capture` `131.32 ms`）を占め、ピーク RSS も `--lto thin` 初回（`208.7 MiB`）比で **`+103.5 MiB`** 増加している。

## 変えてはいけない意味

- `.tsuzuri-kg` マーカーによるコンパイラ探索除外契約（マーカー欠落ディレクトリを誤削除・上書きしない安全検査 `not_ours` を含む）。
- `manifest.json`・`nodes.jsonl`・`edges.jsonl`・`facts/*.jsonl`・`layout/*.jsonl`・`brief/**`・`views/**` のスキーマおよび決定論的な出力内容。
- 並行ビルド時の排他整合性（別プロセスとの競合時に壊れた中間状態を公開しないこと）。

## 仕様

### 前提とする他チケットのインターフェース
- `G27` / `PB29`: `src/kg/write.rs` のマーカー形式・`manifest.json` のファイル別 SHA-256 マップ・`DeferredBriefs`。

### 後続に提供するインターフェース
- 1 モジュール編集時に変更ファイル数 $O(\Delta)$ のシステムコールのみで完了する高速 `kg::write::publish`。

## 設計

1. **Phase 1（ロックファイルまたは世代トークン付きの差分 in-place 更新）**:
   - `output`（`target/tz/kg`）が既に有効な `.tsuzuri-kg` マーカーと `manifest.json` を持ち、かつ排他ロック（例: 親ディレクトリ上の短期ロックまたは世代マーカー更新）を獲得できた場合、未変更の数百〜数千ファイルをステージングへ `hard_link` して旧ファイルを `unlink` する処理を省略する。
   - 旧 `manifest.json` と新 `manifest.json` の SHA-256 マップを比較し、① 新規・変更されたパスのみ一時ファイル書き出し＋原子的 `rename` で上書きし、② 新マニフェストから消滅した旧パスのみ `remove_file` し、③ 最後に `manifest.json` と `.tsuzuri-kg` マーカーを更新する。
   - ロック競合時または初回作成時は、現行のステージングディレクトリ一括 `rename` 経路へ安全にフォールバックする。
2. **Phase 2（`kg-model` / `kg-capture` のメモリピーク分離と不要データの早期解放）**:
   - `build` 実行時において、`CheckedModule` からの LLVM IR 生成（`emit`）と知識グラフ構築のライフタイム重複を整理し、不要になった中間構造体を `kg-model` 構築前に解放（またはモジュール単位ストリーム化）して `+103 MiB` のピーク RSS 増加を抑える。

## 実装手順

1. **変更**: `src/kg/write.rs`。**内容**: 既存 `manifest.json` との差分計算に基づく $O(\Delta)$ 原子的ファイル更新経路と排他制御・フォールバックを実装する。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_tooling -E 'test(/kg/)'`。
2. **変更**: `src/lib.rs`, `src/kg/mod.rs`。**内容**: `kg-capture` / `kg-model` と `emit` の保持データ順序を整理しピーク RSS の重なりを削減する。**確認**: `TSUZURI_TIME_PASSES=1` で `syn20`・`syn200` の `kg-*` 時間と `/usr/bin/time -l` の最大 RSS を確認する。

## テスト計画

- `tests/kg.rs`・`tests/kg_build.rs` に、1 モジュール本体編集・公開関数追加・シンボル削除・モジュール削除を繰り返した後の `target/tz/kg` ディレクトリ全ファイルが、毎回クリーン生成した結果と 1 バイト単位で完全一致するテストを追加する。
- 複数スレッド／プロセスからの同時 `publish` 競合テストでファイル混在やパニックが起きないことを検証する。

## ドキュメント

- `docs/architecture/02-build-cache-and-platform.md` の知識グラフ公開方式の説明、および `docs/benchmarks.md` の多言語ビルド比較表を更新する。

## 受け入れ条件

- [x] 合成 20 モジュールの `build-edit-body`（`-O0`）における `kg-publish` が `400 ms` から `30 ms` 以下へ短縮され、合計ウォールタイムが Go（`554 ms`）を下回ること。
- [x] 合成 200 モジュールの `build-edit-body` における `kg-publish` が `50 ms` 以下へ短縮され、ピーク RSS が現行比 `50 MiB` 以上減少すること。
- [x] 生成される `target/tz/kg` の全ファイルがクリーンビルド時と 1 バイト完全一致し、T2 検証および `check-pr-ready.mjs` が通過すること。

## 結果と実測

Apple M1 Max（macOS arm64、Release ビルド、`TSUZURI_TIME_PASSES=1`、中央値）での変更前後実測値:

| ワークロード | 指標 | 変更前（チケット基準 / 同環境実測） | 変更後（PB35） | 判定 |
| --- | --- | --- | --- | --- |
| `syn20` `-O0` `build-edit-body`（KG あり） | `kg-publish` | 400.06 ms / 883.06 ms | **19.70 ms** | ≤ 30 ms |
| `syn20` `-O0` `build-edit-body`（KG あり） | ウォールタイム | 876.45 ms / 2,244.59 ms | **434.98 ms**（`total_ms` 421.20 ms） | < Go 554.0 ms |
| `syn20` `-O0` `build-edit-body`（KG あり） | ピーク RSS | 91.9 MiB / 91.5 MiB | **82.3 MiB** | -9.2 MiB |
| `syn200` `-O3 --lto thin` `build-edit-body`（KG あり） | `kg-publish` | 665.06 ms / 1,807.99 ms | **19.34 ms** | ≤ 50 ms |
| `syn200` `-O3 --lto thin` `build-edit-body`（KG あり） | ピーク RSS | 312.2 MiB / 322.5 MiB | **244.5 MiB**（`--no-kg`: 208.6 MiB） | **-67.7 MiB / -78.0 MiB**（≥ 50 MiB 削減） |
| `syn200` `-O3 --lto thin` `build-edit-body`（KG あり） | ウォールタイム | 2,534.70 ms / 5,398.10 ms | **1,451.94 ms**（`total_ms` 1,433.34 ms） | 大幅短縮 |

### 実装の要点
- **Phase 1（差分 in-place 更新と 2 段階コミット）**: `src/kg/write.rs` に親ディレクトリの排他ロック（`.tsuzuri-kg-lock-<hash>`、Drop 自動削除および 5 秒超の無ロック残骸回収付き）と 2 段階マーカーコミット（更新開始前に `.tsuzuri-kg` へ `state updating` を原子的書き出し→削除ファイルを先行削除・空ディレクトリ回収→変更・新規ファイルのみ一時ファイル経由で原子的 `rename`→`manifest.json`・確定 `.tsuzuri-kg` を原子的書き出し）を実装した。初回ビルド・`--force`・ロック競合・中断残骸・Windows `PermissionDenied` 等は既存のステージング置換経路（競合時はロック取得後にスワップ）へ安全にフォールバックする。`src/kg/manifest.rs`・`src/kg/store.rs` でも `state updating` 中の短時間待機・再試行およびスワップ中の欠落再試行を追加した。
- **Phase 2（ピーク RSS の分離）**: `Capture` から完全な `SemanticIndex` のクローン保持を廃止して型参照のみの `Capture::type_uses`（`semantic::collect_type_uses` / `type_uses_from_index`）に置換し、`collect_abstract` 内で即時解放するとともに `name_uses` をインデックス作成直後に破棄した。`src/kg/facts.rs`・`src/kg/model.rs` で中間スキャン配列を早期解放し、`src/kg/build.rs` で JSONL 生成直後に `KgModel` を破棄し、`brief`・`views` 生成に `raw` JSON ツリーと `layout/` を持たない `KgData::from_parts_lean` および `diagram::Input::from_kg_views` を使用した。依存パッケージがないプロジェクトでは `compute_reusable_briefs` の不要な旧ファイル再読込も省略した。
- **回帰テスト**: `tests/kg_build.rs`（`incremental_publish_matches_clean_build_across_edits_and_deletions`）および `tests/kg.rs`（`concurrent_publish_stress_preserves_valid_graph`）を追加し、`cargo nextest run --locked --test suite_tooling -E 'test(/kg/)'` 全 133 件の通過を確認した。

## 落とし穴

- Windows では開かれているファイルへの `rename` が `PermissionDenied` になりうるため、既存の Windows リトライ規約およびフォールバック経路を維持すること。
- 更新途中のクラッシュ時に次回の `publish` が不整合なキャッシュを信頼しないよう、更新開始前に一時状態印を記録し完了後に確定 `manifest.json` を書く 2 段階コミットとすること。

## 対象外

- `tsuzuri kg` サブコマンドの CLI オプション追加やクエリ出力フォーマットの変更。

## 決定事項

- **D1（既定案）**: 既存のディレクトリ・ファイル構造（`brief/L2/*.md` 等）を完全に維持したまま差分 in-place 更新を行う（外部ツールのパス互換性を壊さないため）。
