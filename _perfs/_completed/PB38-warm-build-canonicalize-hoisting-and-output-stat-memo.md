# PB38: ウォーム無変更ビルドにおける O(N) canonicalize 解消と出力ファイル stat 一致時の再書き出し省略

| 項目 | 内容 |
| --- | --- |
| ID | PB38 |
| 分類 | ビルド速度（無変更ウォームビルド `build-warm` のシステムコールおよび I/O オーバーヘッド削減） |
| 優先度 | P0 |
| 規模 | S |
| 依存 | [PB17](PB17-pre-analysis-build-cache-short-circuit.md), [PB18](PB18-tool-identity-memo-and-parallel-sha256.md), [G11](../../_features/_completed/G11-incremental-build.md), ([G27](../../_features/_completed/G27-build-time-kb.md)) |
| 後続 | – |
| 関連 | [PB35](PB35-kg-incremental-publish-and-packed-briefs.md) |
| 状態 | done |
| 起票 | 2026-12-12（`v2026.12.10` ウォームビルド実測における計測フェーズ外オーバーヘッド特定に基づく起票、HEAD `feda2d07`） |
| 承認 | 不要（キャッシュヒット条件・ソース上書き保護・出力バイナリ内容を一切変えない I/O 最適化） |
| 改善する劣位 | 無変更ウォームビルド（`build-warm`）が合成 200 モジュールで 197.2 ms、1,000 モジュールで 417.0 ms かかっており、C `make`（37.9 ms）や Rust `cargo`（46.3 ms）に対して 4〜9 倍遅い。実測では `load`（7.8 ms）＋`cache`（16.2 ms）は計 24 ms で完了しており、残りの大半が計測フェーズ外の ① `kg::build::protect` と `driver::protect_sources` による 4N 回の `fs::canonicalize`（1,000 モジュールで 4,000 回の `realpath`）、および ② 既に一致している出力バイナリの毎回の一時書き出し・`cache.evict()` 全走査・`rename` 上書きで消費されている |
| 手本にする既存実装 | 前段入力キー短絡判定: `src/driver.rs` の `lookup_pre_analysis_cache`（`PB17`）。stat 署名メモ化: `src/cache.rs`（`PB18`） |
| 主な影響ファイル | `src/kg/build.rs`, `src/driver.rs`, `src/cache.rs`, `src/main.rs`, `tests/cache.mjs`, `benchmarks/run-build.mjs`, `docs/architecture/02-build-cache-and-platform.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/run-build.mjs` の `examples/hello`・合成 20 / 200 / 1,000 モジュールにおける `build-warm` ウォールタイムおよびピーク RSS |

## 実装者向け早見

- 範囲: ① `kg::build::protect` と `driver::protect_sources` のループ内 `canonicalize` をループ外 1 回＋`dev/ino`（または親ディレクトリメモ）へ削減し、② `finish_pre_analysis_build` で既存の出力ファイルが当該キャッシュエントリから公開済みの stat 署名と一致する場合はバイナリ再書き出しをスキップし、`BuildCache::evict` も書き込み発生時のみ実行する。
- 最初に読む: ① `src/kg/build.rs:69-90`（`ancestor_of` と `protect`） ② `src/driver.rs:8829-8875`（`protect_sources` と `same_file`） ③ `src/driver.rs:3560-3605`（`finish_pre_analysis_build`）。

## 目的

200〜1,000 モジュール規模のプロジェクトにおける無変更ウォームビルドのウォールタイムを **`197〜417 ms` から `25〜45 ms` 水準（C `make` / Rust `cargo` と同等）** へ短縮する。

## 着手条件と停止条件

### 着手条件
- `syn20`・`syn200`・`syn1000` の変更前 `build-warm` 計測値を `target/perf/PB38-before/` に保存していること。

### 停止条件
- **S1（ソース上書き保護の厳守）**: シンボリックリンク・ハードリンク・相対パス経由で `-o` が入力ソースやマニフェストを指しているケース、または `--kg-dir` がソースディレクトリを含んでいるケースを見逃す場合（`PB17` S1 厳守）。
- **S2**: ユーザーが出力バイナリを削除・改変・`chmod` した後のウォームビルドで、再出力がスキップされて古い／壊れた出力ファイルが残る場合。

## 現状と計測

Apple M1 Max（`tsuzuri 2026.12.10` Release）における `syn200` ウォームビルド実測：
- 既定ウォームビルド: `total_ms = 341.9 ms`（2 回目以降 `132.6〜197.2 ms`）に対し、`phases` 内訳は `load: 7.8 ms` + `cache: 16.2 ms` = **計 `24.0 ms`** のみ。
- コード追跡で判明した未計上ボトルネック:
  1. `src/kg/build.rs:76` の `protect(dir, project)` がユーザーソース $N$ 個すべてに対し毎回 `canonicalize(dir)` と `canonicalize(&source.path)` を呼んでいる（$2N$ 回の `realpath`）。
  2. `src/driver.rs:8829` の `protect_sources(project, output)` が、既存の `output` に対してループ内で毎回 `canonicalize(output)`（同一パスを $N$ 回！）と `canonicalize(input)`（$N$ 回）を呼んでいる。
  3. `src/driver.rs:3565` の `finish_pre_analysis_build` が、キャッシュ読み出しだけで完結するウォームヒット時にも毎回バイナリ全量を一時ディレクトリへ書き出して `output` へ `rename`（macOS では新規 Mach-O inode に対するカーネル署名検証を再誘発）し、さらに毎回 `<cache>/build/` 全エントリの `evict()` ディレクトリ走査を行っている。

## 変えてはいけない意味

- シンボリックリンク・ハードリンク・大文字小文字非区別ファイルシステムを含む全ホストでの入力ソース上書き拒否（`OutputOverwritesInput`）および `KgNotOurs` 診断。
- 出力ファイルおよび全サイドカー（`.dwarf`, `.pdb`, `sites.json`, `overflow.json`, インポートライブラリ）のパーミッションと内容の一致保証。

## 仕様

### 前提とする他チケットのインターフェース
- `PB17`: `<cache>/inputs/` メモと `PreAnalysisHit`。

### 後続に提供するインターフェース
- ソースファイル数 $N$ に対してシステムコール数が実質定数または軽量 `stat` のみでスケールする出力保護・ウォーム公開経路。

## 設計

1. **`protect_sources` の $O(1)$ `output` 解決と `same_file` 優先化**:
   - `protect_sources` の入口で `output` の拡張子検査と `symlink_metadata(output)`（および必要な場合のみ 1 回だけの `canonicalize(output)`）を実行する。
   - Unix では `same_file`（`dev == out_dev && ino == out_ino`、シンボリックリンク解決後の `fs::metadata(output)` 1 回と各 `input` の `fs::metadata` 比較 — あるいは `Project::load` 時に取得済みのメタデータ再利用）のみで同一実体判定が完結するため、$N$ 回の `canonicalize(input)` を全廃する。Windows でも `output` の解決は 1 回に留め、親ディレクトリ単位でキャッシュする。
2. **`kg::build::protect` の親ディレクトリ単位メモ化**:
   - `dir` が存在しない場合は親を辿って 1 回だけ正規化し、各ソースは自身の親ディレクトリ集合（ユニークなディレクトリ数はモジュール数より桁違いに少ない）に対してのみ正規化比較を行う。
3. **出力ファイル stat メモ一致時の再書き出し省略と `evict` 分離**:
   - `<cache>/inputs/`（または出力メモ）に前回公開直後の出力先パス＋`(size, mtime_nsec, ino, mode)` と `artifact_key` を記録し、ウォームヒット時に現在の `output`（および要求された全サイドカー）の `symlink_metadata` が完全一致すれば `BuildCache::load`（数 MB のバイナリ読込）・一時書き出し・`rename`・`evict()` をすべて省略して即座に成功終了する（`evict()` は新規キャッシュ書き込み時のみ実行する）。

## 実装手順

1. **変更**: `src/driver.rs`, `src/kg/build.rs`。**内容**: `protect_sources` および `kg::build::protect` の重複 `canonicalize` を排除する。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_tooling`。
2. **変更**: `src/driver.rs`, `src/cache.rs`。**内容**: 出力 stat 一致時のウォーム再書き出しスキップおよびヒット時 `evict()` 省略を実装する。**確認**: `node tests/cache.mjs target/debug/tsuzuri`。

## テスト計画

- `tests/cache.mjs` に、① 2 回目の無変更 `build` で出力ファイルの inode / mtime が保持されること、② 出力ファイルを削除・1 バイト改変・`chmod -x` した直後の `build` では確実に再出力・権限復元されること、③ シンボリックリンク経由のソース上書きが引き続き拒否されることを追加する。

## ドキュメント

- `docs/architecture/02-build-cache-and-platform.md` および `docs/benchmarks.md` のウォームビルド性能表を更新する。

## 受け入れ条件

- [x] 合成 200 モジュールの `build-warm` ウォールタイムが `197.2 ms` から `45 ms` 以下へ、1,000 モジュールで `417.0 ms` から `80 ms` 以下へ短縮されること。
- [x] 全 5 ホストで `tests/cache.mjs` およびソース保護テストが通過すること。

## 結果と実測

Apple M1 Max（macOS arm64、Release ビルド、`TSUZURI_TIME_PASSES=1`、中央値）での変更前後実測値:

| ワークロード | 指標 | 変更前（チケット基準 / 同環境実測） | 変更後（PB38） | 判定 |
| --- | --- | --- | --- | --- |
| `syn200` `-O0` `build-warm` | ウォールタイム | 197.2 ms / 76.13 ms | **30.97 ms**（`total_ms` 9.25 ms） | **≤ 45 ms**（C `make` 37.9 ms・Rust `cargo` 46.3 ms より高速） |
| `syn200` `-O0` `build-warm` | 計測フェーズ外（`other`） | ~173 ms / 36.30 ms | **1.33 ms** | 27× 短縮 |
| `syn200` `-O0` `build-warm` | ピーク RSS | – / 10.1 MiB | **7.9 MiB** | -2.2 MiB |
| `syn1000` `-O0` `build-warm` | ウォールタイム | 417.0 ms / 292.63 ms | **77.94 ms**（`total_ms` 62.55 ms） | **≤ 80 ms** |
| `syn1000` `-O0` `build-warm` | 計測フェーズ外（`other`） | ~290 ms / 152.08 ms | **5.01 ms** | 30× 短縮 |
| `syn1000` `-O0` `build-warm` | ピーク RSS | – / 22.4 MiB | **12.0 MiB** | -10.4 MiB |

### 実装の要点
- **`driver::protect_sources` のホイスト**: `source_kind(output)` と `symlink_metadata(output)` をループ外へ 1 回に集約し、Unix では `(dev, ino)` 比較のみで同一実体を判定して $N$ 回の `canonicalize` を撤廃した。Windows では `cache::real_path(output)` と `same_file::Handle` を 1 回だけ解決し、各入力の親ディレクトリを `cache::real_path` でメモ化して解決する。
- **`kg::build::protect` の親ディレクトリメモ化**: 出力先ディレクトリを `resolve_target_dir`（既存時は `cache::real_path` 1 回、未作成時は最寄り既存祖先から `..` を正規化）で 1 回だけ解決し、各ソースの親ディレクトリを `HashMap` でメモ化した（シンボリックリンクソースは個別解決）。
- **出力 stat メモ・知識グラフ鮮度メモ・`evict` 分離**: `InputMemoRecord`（`INPUT_MEMO_FORMAT = 2`）に出力本体・全サイドカー（`.trap.json`・`.overflow.json`・`.dwarf`・`.lib`・`.pdb`）および完全な知識グラフ（`.tsuzuri-kg`・`manifest.json`）の `PublishedFileMemo`（正規化パス・サイズ・更新時刻（秒＋ナノ秒）・Unix `dev`/`ino`/`mode`/`ctime`・Windows 属性・SHA-256）を記録した。ウォームヒット時は保護チェックを必ず通したうえで、全ファイルが通常ファイル（非シンボリックリンク）かつ stat 署名一致（25 ms の粗粒度クロック窓内は SHA-256 も照合）かつキャッシュメタデータ存在なら `manifest.json` 全量パース・`BuildCache::load`・一時書き出し・`rename` を省略する（`--debug-map` は対象外）。`BuildCache::evict()` は新規 `store` 時のみ実行し、純粋なキャッシュヒット経路からは除去した。
- **回帰テスト**: `tests/cache.mjs` に 2 回目ビルドの inode・mtime 保持、削除・1 バイト改変・`chmod -x` 時の復元、シンボリックリンク経由ソース上書き拒否（`output_overwrites_input`）を追加し、`tests/cache.mjs` および `cargo nextest run --locked --test suite_tooling` 全 562 件の通過を確認した。

## 落とし穴

- mtime 粒度が粗い環境や同一ミリ秒内の高速書き換えテストで誤スキップしないよう、`size`・`mtime`（秒＋ナノ秒）・Unix `dev/ino`・`mode` の全一致かつ通常ファイル（非シンボリックリンク）であることを必須条件とすること。

## 対象外

- ソース変更時の増分ビルド（`PB35`・`PB37` の範囲）。

## 決定事項

- **D1（既定案）**: `BuildCache::evict()` はキャッシュミス後の `store` 時のみ走らせ、純粋な読み取りヒット時には走らせない。
