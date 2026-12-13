# PB41: 最適化ビルドにおけるナレッジグラフ自動生成の既定省略とデバッグビルドにおける並列オーバーラップ公開

| 項目 | 内容 |
| --- | --- |
| ID | PB41 |
| 分類 | ビルド速度（リリースビルド時の不要なナレッジグラフ生成コスト除去および `-O0` デバッグビルド時の KG 公開時間隠蔽） |
| 優先度 | P0 |
| 規模 | S |
| 依存 | PB35, PB38 |
| 後続 | – |
| 関連 | PB27, PB28, PB34 |
| 状態 | done |
| 起票 | 2026-12-13（`-O3` リリースビルドプロファイリングおよび KG 生成ポリシー見直しに基づく起票、HEAD `f4245400`） |
| 承認 | リリース最適化ビルド（`-O1`〜`-O3`, `-Os`, `-Oz`）で既定のナレッジグラフ生成を行わず、デバッグビルド（`-O0`）および `check` のみで生成する仕様変更は承認済み |
| 改善する劣位 | `tsuzuri build -O3` 等のリリース最適化ビルドでも既定で `kg-capture`〜`kg-publish` が実行され、初回コールドビルドで 80 ms 超、大規模依存パッケージ構成（500 モジュール SDK）で約 400 ms および 100 MiB 超のピーク RSS オーバーヘッドが発生している。また `-O0` デバッグビルドでは `ownership` 完了後に KG 公開が直列実行され、コード生成開始を遅延させている |
| 手本にする既存実装 | ナレッジグラフ設定解決: `src/kg/settings.rs`。KG 鮮度検証とオンデマンド自動更新: `src/kg/open.rs`（`Refresh::Auto`）。位相非重複タイマー抑制: `crates/tsuzuri-diagnostics/src/timings.rs`（`without_timings`） |
| 主な影響ファイル | `src/kg/settings.rs`, `src/main.rs`, `tests/kg_build.rs`, `docs/language/01-overview-and-declarations.md` |
| 計測対象 | 合成 20・200 モジュールおよび依存パッケージ構成における `-O3` ビルドのフロントエンド時間・ピーク RSS、ならびに `-O0` ビルドのウォールタイム |

## 実装者向け早見

- 範囲: ① `KgMode::Default` の有効対象を `check` および `OptLevel::O0` の `build` / `run` / `test` に限定し、最適化有効ビルド（`-O1`〜`-O3`, `-Os`, `-Oz`）では既定 `Off`（明示 `--kg` または `TSUZURI_KG=1` 指定時は有効）にする。② `-O0` の `build` / `run` において、型・所有権検査完了後の `kg::build::complete` を `std::thread::scope`（`timings::without_timings` 適用）でコード生成・リンクと並列オーバーラップ実行する。
- 最初に読む: ① `src/kg/settings.rs` ② `src/main.rs:4480-4950` ③ `src/kg/open.rs` ④ `tests/kg_build.rs`。

## 目的

リリース最適化ビルドからナレッジグラフ（KG）生成の CPU・メモリ・ディスク I/O コストを完全に排除しつつ、日常開発の `check` および `-O0` デバッグビルドでは KG の自動更新を維持し、さらに `-O0` ビルドにおける KG 書き出し時間をバックエンド処理の裏へ隠蔽する。

## 着手条件と停止条件

### 着手条件
- `src/kg/open.rs` の `open_project` が `manifest::inspect` により `source_hash` を検証し、古い KG に対して `Refresh::Auto` で自動再構築（`Refresh::Never` では `E2009`）を行うことを確認していること。

### 停止条件
- **S1**: `TSUZURI_TIME_PASSES=1` 実行時に並列スレッドからのフェーズ記録が重複し、`tests/time_passes.rs` の「フェーズ合計 ≤ `total_ms`」不変条件に違反する場合。
- **S2**: `--kg` 明示指定時または `TSUZURI_KG=1` 指定時に `-O3` ビルドで KG が生成されなくなる場合。

## 現状と計測

- 合成 20 モジュールの初回コールド `build -O3` では `kg-capture`（15.3 ms）〜`kg-publish`（40.5 ms）に計 **81.4 ms** を要している。
- 500 モジュール依存 SDK のうち 3 モジュールを使用するアプリでは、KG 有効時と `--no-kg` 時の差が約 **450 ms / RSS +118 MiB** に達している。

## 変えてはいけない意味

- `tsuzuri check`・`tsuzuri kg build`・`-O0` 指定の `build` / `run` / `test` は既定で従来通り最新 KG を生成すること。
- 出力パス保護（`kg::build::protect` によるソース上書き防止・KG ディレクトリと出力バイナリの衝突検査）は並列化前と同様に機能すること。
- 生成されるバイナリ・LLVM IR・診断メッセージは 1 バイトも変化しないこと。

## 仕様

### 前提とする他チケットのインターフェース
- `PB35`: 差分 in-place `kg-publish`。
- `PB38`: ウォームビルド前段ショートサーキットの `kg_fresh` 判定（KG 不要ビルドでは `None` となり `stat` 検査自体を省略できる）。

### 後続に提供するインターフェース
- リリースビルドにおける `Plan::Off` 既定動作と、`-O0` ビルドにおける非ブロッキング KG 公開経路。

## 設計

1. **最適化レベルに応じた `KgSettings` 既定判定**:
   - `KgSettings::wants`（または `main.rs` 側の呼び出し判定）にコマンド種別・最適化レベルを渡し、`KgMode::Default` の場合は `is_project(project) && (action == Check || optimization == OptLevel::O0)` のときのみ `true` を返す（注意: `test` の既定最適化レベルが `O0` であることを確認し、`test` 既定実行は引き続き KG を生成し、`test -O3` 等では省略する。また `build` の既定は `OptLevel::O3` のため `tsuzuri build .` は KG 省略、`tsuzuri build . -O0` や `tsuzuri build . --kg` は KG 生成となる）。
2. **`-O0` ビルド時の `kg::build::complete` とコード生成の並列実行**:
   - `main.rs` で `analysis` 成功後、`Action::Build` 等で `pending.is_some()` の場合、`std::thread::scope` を用いてバックグラウンドスレッド（`tsuzuri::timings::without_timings` 内）で `tsuzuri::kg::build::complete(pending, &project, Ok(&module))` を走らせ、メインスレッドのコード生成・リンク完了後に `join` して `kg_notice` を受け取る。

## 実装手順

1. **変更**: `src/kg/settings.rs`, `src/main.rs`。**内容**: 最適化ビルド時の `KgMode::Default` 無効化と `-O0` 時の並列 KG 完了処理を実装し、CLI ヘルプ文字列を同期する。**確認**: `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`。
2. **変更**: `tests/kg_build.rs`, `docs/language/01-overview-and-declarations.md`。**内容**: `build -O0` で KG が生成され、`build`（既定 `-O3`）では既定省略され、`build --kg` では生成され、かつ `build -O3` 後の `kg` クエリが自動リフレッシュされる回帰テストを追加・更新し、仕様章を更新する。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_kg`。

## テスト計画

- `cargo nextest run --locked --test suite_kg` で既存の全 KG テストおよび新規境界テスト（`build -O0` vs `build -O3` vs `build -O3 --kg` vs `TSUZURI_KG=1`）が通過すること。
- `TSUZURI_TIME_PASSES=1` 下で `-O0` ビルドを実行し、フェーズ時間の和が `total_ms` を超えないことを確認すること。

## ドキュメント

- `docs/language/01-overview-and-declarations.md`（および `main.rs` の CLI ヘルプ記述がある場合は `check-cli-docs.mjs` 整合箇所）を更新する。共有ホットスポット（`docs/language.md` 等）は統合フェーズで更新する。

## 受け入れ条件

- [x] 既定のリリースビルド（`-O1`〜`-O3`, `-Os`, `-Oz`）で KG が生成されず、`--kg` または `TSUZURI_KG=1` 指定時は生成されること。
- [x] `check` および `-O0` の `build` / `run` / `test` では既定で KG が生成され、かつ `build -O0` で KG 公開とコード生成が並列実行されること。
- [x] `TSUZURI_TIME_PASSES=1` の非重複不変条件と `check-cli-docs.mjs` の整合が保たれていること。

## 結果と実測

- **実装内容**:
  - `src/kg/settings.rs`: `KgSettings` に `default_enabled`（`with_default_enabled`）と出力パス重複検査 `paths_may_overlap` を追加し、`KgMode::Default` の有効対象を `check` および `OptLevel::O0` の `build` / `run` / `test` に限定した（明示 `--kg`・`TSUZURI_KG=1` は全最適化レベルで有効を維持）。
  - `src/main.rs`: `Action::Build` 実行時に `pending` が存在し、スレッド数 `>= 2` かつ出力パスが KG ディレクトリとオーバーラップしない場合、`std::thread::scope`（8 MiB スタック・`timings::without_timings` 適用）で `kg::build::complete` をバックエンド処理と並列実行して `join` 後に `kg_notice` および `record_pre_analysis_cache` へ合流させる経路を実装した。
- **実測結果（Release ビルド、交互計測中央値）**:

| ワークロード / バリアント | 指標 | 変更前 | 変更後 | 変化 |
| --- | --- | ---: | ---: | ---: |
| `synthetic-200 / build -O3 --emit llvm` | ウォールタイム | `1,309.8 ms` | **`797.0 ms`** | **`-39.2%`**（1.64× 高速化） |
| `synthetic-200 / build -O3 --emit llvm` | ピーク RSS | `181.1 MiB` | **`138.9 MiB`** | **`-23.3%`**（`-42.2 MiB`） |
| `synthetic-20 / build -O3 --emit llvm` | ウォールタイム | `536.2 ms` | **`421.1 ms`** | **`-21.5%`** |
| `synthetic-20 / build -O3 --emit llvm` | ピーク RSS | `55.5 MiB` | **`50.1 MiB`** | **`-9.7%`** |
| `synthetic-20 / build -O0`（初回 KG 生成） | コンパイラ `total_ms` | `1,063.6 ms` | **`811.4 ms`** | **`-23.7%`**（`kg-model`〜`kg-publish` 244.6 ms をコード生成と並列隠蔽） |

- **検証**: `cargo clippy --workspace --lib --bins -- -D warnings`、`cargo nextest run --locked --test suite_tooling -E 'test(/kg_build|time_passes/)'`（全件通過）、`node scripts/check-cli-docs.mjs`（4/4 通過）。

## 落とし穴

- `main.rs` の `HELP` テキストを変更する場合は `scripts/check-cli-docs.mjs` が検査するフラグ一覧を壊さないこと。
- `tests/kg_build.rs` の `test_run_and_build_create_the_kg` 等で最適化フラグなしの `build`（既定 `-O3`）を呼んでいる箇所は `-O0` ビルドでの生成確認と `-O3` での非生成確認の両方をテストすること。

## 対象外

- `tsuzuri kg` サブコマンド自体のスキーマ変更。
