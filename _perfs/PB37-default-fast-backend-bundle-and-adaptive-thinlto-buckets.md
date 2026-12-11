# PB37: fast-backend フィーチャーの標準有効化と --lto thin の IR サイズ適応バケット粒度スケーリング

| 項目 | 内容 |
| --- | --- |
| ID | PB37 |
| 分類 | ビルド速度（`-O0` デバッグビルドおよび `-O3 --lto thin` リリースビルドのバックエンド所要時間短縮） |
| 優先度 | P1 |
| 規模 | M |
| 依存 | [PB05](_completed/PB05-fast-debug-backend.md), [PB09](_completed/PB09-fast-backend-unit-cache.md), [PB13](_completed/PB13-parallel-thinlto-and-lto-cache.md), [PB24](_completed/PB24-windows-host-build-velocity-parity.md), ([PB25](_completed/PB25-compiler-binary-pgo-and-bolt.md)) |
| 後続 | – |
| 関連 | [PB07](_completed/PB07-incremental-codegen.md), [PB12](_completed/PB12-test-bench-runner-incremental-cache.md) |
| 状態 | todo |
| 起票 | 2026-12-11（`v2026.12.10` 対 Go 1.27.5 ビルド速度比較および ThinLTO フェーズ分析に基づく起票、HEAD `a285eb64`） |
| 承認 | `Cargo.toml` の default feature への `fast-backend` 追加および `--lto thin` 内部バケット粒度調整は承認不要。`build -O3` 未指定時の既定 LTO モード変更を行う場合のみ要承認（D2） |
| 改善する劣位 | ① ルート `Cargo.toml` に `default = ["fast-backend"]` がなく通常の `cargo build --release` バイナリで `--backend fast` が利用不可となっており、`-O0` で毎回外部 `clang` 起動（20 モジュールで 153〜350 ms、200 モジュールで約 870 ms）が発生する。② `--lto thin` は 200 モジュール `-O3` を 6.96 s → 3.29 s（編集時 `tool.clang` 181 ms）へ短縮する一方、小規模な 20 モジュール初回 `-O3 --lto thin` では細粒度バケット分割による `clang -cc1` 多重起動コストで `tool.clang` に 960 ms を要し、Go `-O3`（596 ms）に対して劣位となっている |
| 手本にする既存実装 | インプロセス高速バックエンドと CGU キャッシュ統合: `src/driver/units.rs`（`PB09`）。並列 ThinLTO パーティション分割: `src/driver/lto.rs`・`src/llvm_split.rs`（`PB13`） |
| 主な影響ファイル | `Cargo.toml`, `src/driver.rs`, `src/driver/units.rs`, `src/driver/lto.rs`, `scripts/toolchain/bundle.mjs`, `tests/fast_backend.mjs`, `tests/lto.rs`, `benchmarks/run-build.mjs`, `docs/architecture/02-build-cache-and-platform.md`, `docs/benchmarks.md` |
| 計測対象 | 合成 20・200・1,000 モジュールにおける `--backend fast -O0`（初回・`build-edit-body`）および `-O3 --lto thin`（初回・`build-edit-body`）のウォールタイム・`tool.clang` / `units` 時間・コンパイラ自身のビルド時間とバイナリサイズ |

## 実装者向け早見

- 範囲: ① ルート `Cargo.toml` で `fast-backend` を標準有効化して全標準ビルドで `--backend fast` を利用可能にし、② `--lto thin` のコード生成ユニット（バケット）上限を IR バイト数とホスト並列度に応じて適応スケーリングする。
- 最初に読む: ① `Cargo.toml:25-38` ② `src/driver/units.rs` の ThinLTO バケット数決定箇所 ③ `src/driver/lto.rs`。

## 目的

開発者が特別なビルドフラグなしで常にインプロセス `--backend fast`（＋CGU キャッシュ）を利用できるようにするとともに、小〜中規模プロジェクトでの `--lto thin` の `clang -cc1` 起動オーバーヘッドを削減し、デバッグ・リリースの双方で Go（594〜596 ms）に匹敵・凌駕するビルド体験を実現する。

## 着手条件と停止条件

### 着手条件
- 全 5 サポートホスト（`darwin-arm64`, `linux-x64`, `linux-arm64`, `win32-x64`, `win32-arm64`）の対象ターゲットで `crates/tsuzuri-fast-backend` が `unsafe_code = "forbid"` のままクリーンビルドできることを確認していること。

### 停止条件
- **S1**: `default = ["fast-backend"]` 有効化により、`--backend llvm`（既定）時の生成 IR・バイナリ・キャッシュキーが変化する場合。
- **S2**: ThinLTO の適応バケット数変更により、出力バイナリの決定性（同一入力・同一オプションに対するビット単位再現性）が損なわれる場合（注意: バケット数の決定式に実行マシンの `cpus().len()` を直接入れるとマシン間で生成物が変わるため、IR サイズのみから決定論的にバケット数を決めること！）。
- **S3**: `benchmarks/` 全スイートにおいて、適応バケット化後の `--lto thin` の実行速度または大規模（200・1,000 モジュール）ビルド時間が退行する場合。

## 現状と計測

- `syn20`（20 モジュール）における Apple M1 Max 実測:
  - `-O3` 既定（`--lto full`）: `1,305.8 ms`（`tool.clang` `1,071.7 ms`）
  - `-O3 --lto thin`（初回）: `1,611.0 ms`（`units` `103.2 ms`, `tool.clang` `960.3 ms`）— 小規模 IR を多数のバケットに分割するため初回は単一モジュールよりわずかに遅い。
  - `-O3 --lto thin`（1 モジュール本体編集、`--no-kg` 相当バックエンド）: `units` `47.8 ms` + `tool.clang` `134.1 ms` = **計 `181.9 ms`**（単一モジュール比 **約 5.9× 高速**）。
- `syn200`（200 モジュール）における実測:
  - `-O3` 既定（`--lto full`）: `6,958.1 ms`
  - `-O3 --lto thin`（初回）: **`3,292.4 ms`（2.11× 高速）**、1 モジュール編集時の `tool.clang` は **`181.1 ms`（約 34× 高速）**。

## 変えてはいけない意味

- 決定論的ビルド出力（ホストのコア数に依存せず、同一ソースとオプションからは常に同一バケット分割・同一オブジェクトが得られること）。
- `--lto full` 既定時の生成コードおよび単一モジュール全体最適化の性能。

## 仕様

### 前提とする他チケットのインターフェース
- `PB05` / `PB09`: `tsuzuri-fast-backend` クレートと `<cache>/units/` 統合。
- `PB13`: `--lto full|thin` オプションと ThinLTO キャッシュ `<cache>/thinlto/`。

### 後続に提供するインターフェース
- 標準バイナリで常時利用可能な `--backend fast` と、小規模から 1,000 モジュール規模まで滑らかにスケールする `--lto thin`。

## 設計

1. **`fast-backend` の標準フィーチャー化**:
   - `Cargo.toml` に `default = ["fast-backend"]` を設定し、`scripts/toolchain/bundle.mjs`・CI・ローカル `cargo build` の差異をなくす。
   - `--backend fast` 時の `TSUZURI_CODEGEN_UNITS` 既定（`PB09` D4）について、インプロセス翻訳では Clang 起動固定費が存在しないため、中規模以上の IR で `auto` 分割キャッシュを有効化した際の初回・編集再ビルド時間を再計測して最適閾値を設定する。
2. **`--lto thin` の決定論的・IR サイズ適応バケット数スケーリング**:
   - 合計 IR バイト数 `total_ir_bytes`（および分割可能ユニット数）のみを入力とする決定論的な関数 `thin_bucket_count(total_ir_bytes)`（例: 1 バケットあたり最小 `64〜128 KiB` を目安に `1, 4, 8, 16, 32, 64` の段階値へ丸める）を導入する（ただし増分編集時のユニットキャッシュヒット率を落とさないよう、モジュール単位ハッシュバケットの上限固定と再ビルド粒度のバランスを実測で選定する）。

## 実装手順

1. **変更**: `Cargo.toml`, `scripts/toolchain/bundle.mjs`。**内容**: `default = ["fast-backend"]` を有効化し、T0 `clippy` 時間およびバイナリサイズへの影響を確認する。**確認**: `node scripts/slot.mjs -- cargo clippy --workspace --all-targets -- -D warnings` および `node scripts/slot.mjs -- cargo nextest run --locked --test fast_backend --test fast_backend_ops`。
2. **変更**: `src/driver/units.rs`, `src/driver/lto.rs`。**内容**: ThinLTO バケット粒度および `--backend fast` の `auto` 分割閾値を調整し、20 / 200 / 1,000 モジュールで実測比較する。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_codegen -E 'test(/lto/)'` および `node tests/fast_backend.mjs target/debug/tsuzuri`。

## テスト計画

- `tests/fast_backend.mjs`・`tests/codegen_units.mjs`・`tests/lto.rs` が標準ビルドバイナリで全件通過することを確認する。
- 並列スレッド数（`TSUZURI_JOBS=1` と `TSUZURI_JOBS=8`）を変えても `--lto thin` の分割ユニットキーと生成成果物が一致する決定性テストを追加する。

## ドキュメント

- `docs/architecture/02-build-cache-and-platform.md`・`README.md`・`docs/benchmarks.md` を更新する。

## 受け入れ条件

- [ ] 追加の `--features` 指定なしの `cargo build --release` バイナリで `--backend fast` が動作し、20 モジュール `-O0` 編集再ビルドのバックエンド＋リンクが `80 ms` 以下になること。
- [ ] `syn20` 初回 `-O3 --lto thin` のウォールタイムが現行（`1,611 ms`）から改善し、かつ `syn200`・`syn1000` の初回・編集再ビルドが退行しないこと。
- [ ] T0 `cargo clippy --workspace --lib --bins` 所要時間が 15 秒閾値以内に収まること。

## 落とし穴

- モジュール追加でバケット総数自体が頻繁に変わると、全バケットのハッシュ割当が変わって `<cache>/units/` が全ミスになる。小規模時のみ統合するか、1 モジュール＝1 `.bc` ユニットのコンパイルバッチ渡し（1 回の Clang 複数入力または適切な固定モジュラス）を使うなど、編集時のキャッシュ局所性を壊さない設計を選ぶこと。

## 対象外

- LLVM バックエンド自体のパス構成変更。

## 決定事項

- **D1（既定案）**: `fast-backend` クレートは外部クレート依存を持たない純 Rust 実装（`crates/tsuzuri-fast-backend`）であるため、標準 `default` フィーチャーに含める。
- **D2（保留・要承認）**: `tsuzuri build`（`-O3`）の既定 LTO を `full` から大規模時 `thin` へ自動切替するかは、本チケットの実測データをもって別途判断する。
