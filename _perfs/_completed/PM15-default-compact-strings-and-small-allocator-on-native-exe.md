# PM15: ネイティブ実行ファイルにおけるコンパクト文字列（PM03）および small アロケータ（PM05/PM11）の既定化検証と切替

| 項目 | 内容 |
| --- | --- |
| ID | PM15 |
| 分類 | 省メモリ・実行速度（Latin-1 1-byte 文字列と TLS サイズクラス別スラブアロケータのネイティブ実行ファイル既定化） |
| 優先度 | P0 |
| 規模 | L |
| 依存 | [PM03](PM03-compact-strings.md), [PM05](PM05-small-allocator.md), [PM11](PM11-small-allocator-inline-fast-path.md), ([PR30](PR30-validated-utf8string-fast-decode-and-single-pass-io.md)) |
| 後続 | ([PM16](../PM16-inline-small-string-optimization.md)) |
| 関連 | [F13](../../_features/_completed/F13-custom-allocators.md), [TZ14](../../_features/_completed/TZ14-thread-storage-across-parallel-waits.md) |
| 状態 | done |
| 起票 | 2026-12-11（`v2026.12.10` 対 Go / C++ / Rust 実アプリ比較における `compact` + `small` 実測結果に基づく起票、HEAD `a285eb64`） |
| 承認 | 承認済み（自律設計承認済み、`D1`・`D2` 適用） |
| 改善する劣位 | `TSUZURI_STRINGS=compact` と `--allocator small` は実装・最適化（`PM11`）完了済みだが、既定が `utf16` + `system` のまま据え置かれているため、`apps` ベンチマーク既定計測で `tokenize`（12.40 ms / 16.31 MiB）・`format_join`（10.74 ms / 17.92 MiB）・`csv_aggregate`（20.75 ms / 9.52 MiB）・`tree_transform`（20.64 ms）・`binary_trees`（26.07 ms）が本来の実力の 1/2〜1/2.8 の速度および +28〜39% 多いメモリ確保量に留まっている |
| 手本にする既存実装 | コンパクト文字列層: `src/llvm_strings.rs`・`tests/compact_strings.mjs`（`PM03`）。インライン TLS 高速パス付きスラブアロケータ: `src/runtime/heap-small-native.ll`・`tests/small_allocator.mjs`（`PM05`・`PM11`） |
| 主な影響ファイル | `src/driver.rs`, `src/llvm.rs`, `src/llvm_strings.rs`, `src/main.rs`, `scripts/lldb/tsuzuri_lldb.py`, `src/runtime/tsuzuri.natvis`, `tests/compact_strings.mjs`, `tests/small_allocator.mjs`, `docs/language/03-types-and-memory.md`, `docs/architecture/04-ownership-and-lowering.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/run-apps.mjs`（10 種目：ウォールタイム・ピーク RSS・確保バイト数）、`benchmarks/run-managed.mjs`（38 種目）、`benchmarks/size.mjs`（実行ファイルサイズ増分）の前後比較（macOS / Linux / Windows） |

## 実装者向け早見

- 範囲: `PM11`（TLS フリーリストインライン化）完了後の現行コードベース上で、`PM03` D11 および `PM05` D10 が定めた全ゲート条件（全 5 ホスト＋WASM テスト・ASan/UBSan/TSan・`tzroutine` スレッド間移動安全性・FFI/共有ライブラリ境界の自動 `system` 維持・デバッガ表示）を検証し、適合するターゲットで既定を切り替える。
- 最初に読む: ① `src/llvm_strings.rs:90-140`（`StringForm`） ② `src/driver.rs` の `Allocator` 解決箇所と `Domain` / `--emit` 制約検査 ③ `_perfs/_completed/PM03-compact-strings.md` と `_perfs/_completed/PM05-small-allocator.md` の完了条件節。

## 目的

観測可能な言語意味論および C ABI 互換性を一切損なわずに、ASCII/Latin-1 テキストのヒープ消費量を半減させ、小オブジェクトの確保・解放コストを劇的に引き下げることで、実アプリケーション領域で Go・Rust・C を速度と省メモリ性の両面で上回る既定性能を実現する。

## 着手条件と停止条件

### 着手条件
- `PM03`・`PM05`・`PM11`・`TZ14` が `done` であること（すべて完了済み）。
- D1・D2（既定切り替え範囲と明示的エスケープハッチ）の承認確認。

### 停止条件
- **S1（マルチスレッド・`tzroutine` 健全性）**: `Routine.spawn` / `Routine.scope` / `Parallel.*` / `Channel` で或る OS ワーカー上で確保したオブジェクトが別 OS ワーカーへ移動して解放されるワークロードにおいて、`--allocator small` でメモリリーク・二重解放・データ競合（TSan 検出を含む）・無制限なスラブ膨張が 1 件でも発生する場合。
- **S2（C ABI / 共有ライブラリ境界）**: `--emit object|shared|static|header|bindings-*`、`--trap-mode return`、`Domain` 使用プログラム、または ASan/LSan 有効時に誤って `small` が選ばれて混在 `free` 事故を起こす場合（これらは必ず `Allocator::System` を維持すること）。
- **S3（性能退行ゼロゲート）**: `control`・`computations`・`cpp`・`apps`・`tasks` の全種目で有意な速度退行またはピーク RSS 悪化が発生する場合（その場合は効果と安全性が確認できた片方のみを先行既定化する）。

## 現状と計測

`tsuzuri 2026.12.10`（Apple M1 Max、`-O3 generic`）における `benchmarks/run-apps.mjs` フルスケール実測値（現行既定 `utf16 + system` 対 `compact + small`）は以下のとおりである：

| ワークロード | 現行既定 (`utf16 + system`) | `compact + small` 実測値 | 改善率・他言語比較 |
| --- | ---: | ---: | --- |
| `tokenize` | `12.40 ms` / `16.31 MiB` (`12.50 MB` 確保) | **`8.05 ms` / `15.17 MiB`** (`9.45 MB` 確保) | 時間 `−35.1%`・確保量 `−24.4%`（Go `9.19 ms`・Rust `11.53 ms` を逆転） |
| `format_join` | `10.74 ms` / `17.92 MiB` (`15.04 MB` 確保) | **`6.68 ms` / `12.97 MiB`** (`9.12 MB` 確保) | 時間 `−37.8%`・**ピーク RSS `−27.6%`**・確保量 `−39.4%`（C++ `6.27 ms` に肉薄） |
| `csv_aggregate` | `20.75 ms` / `9.52 MiB` (`13.41 MB` 確保) | **`10.68 ms` / `8.75 MiB`** (`9.90 MB` 確保) | 時間 **`−48.5%`（1.94× 高速）**・RSS `−8.1%`（Go `15.82 ms`・Rust `19.88 ms` を大幅逆転） |
| `tree_transform` | `20.64 ms` / `1.95 MiB` | **`7.45 ms` / `1.86 MiB`** | 時間 **`−63.9%`（2.77× 高速）**（Go `12.00 ms` / `10.0 MiB` を速度・RSS ともに凌駕） |
| `binary_trees` | `26.07 ms` / `1.84 MiB` | **`10.77 ms` / `1.86 MiB`** | 時間 **`−58.7%`（2.42× 高速）**（全 6 言語中で圧倒的 1 位） |

## 変えてはいけない意味

- `string` のコード単位意味論（`s.length`、添字アクセス、サロゲート扱い、辞書順比較、ハッシュ値、WASM ヒープ上限トラップ条件）。
- `Maybe<string>` 等の負長ニッチ表現（bit 63 = 0 不変条件）および LLDB / Natvis デバッガ表示。
- オブジェクト／共有ライブラリ出力時の `malloc`/`free` ABI 契約と `--allocator system` エスケープハッチ。

## 仕様

### 前提とする他チケットのインターフェース
- `PM03`: `StringForm::{Utf16, Compact}`、`TSUZURI_STRINGS`。
- `PM05` / `PM11`: `Allocator::Small`、`src/runtime/heap-small.c` / `heap-small-native.ll`。

### 後続に提供するインターフェース
- `PM16`（インライン SSO）の土台となる既定 `Compact` 文字列ランタイム層。

## 設計

1. **アロケータ既定解決の精密化（`src/driver.rs`, `src/main.rs`）**:
   - CLI で `--allocator` 未指定の場合、`BuildOptions` 検証後に「`target == Native` かつ `emit == Exe` かつ `!trap_return` かつ `!uses_domain` かつサニタイザ無効」のときにのみ `Allocator::Small` を選択し、それ以外（`--emit object|shared|static|llvm|header|bindings-*`、WASM、`Domain` 使用時）は `Allocator::System` を選択する。
   - `tzroutine` の M:N ワーカー間で確保スレッドと解放スレッドが異なるクロススレッド `free` ケース（`Channel` 経由の所有権移動など）に対する `heap-small.c` の返却リスト／ロックフリーまたは try-lock 経路を TSan および長時間 Churn ストレステストで徹底検証する。
2. **コンパクト文字列の既定化と契約文書同期（`src/llvm_strings.rs`）**:
   - `StringForm::DEFAULT` を `Compact` に切り替え（`TSUZURI_STRINGS=utf16` で従来経路を選択可能に維持）、既存の IR パターン固定単体テストには明示的に `StringForm::Utf16` または対応アサーションを設定する。
   - `docs/language/03-types-and-memory.md`（および `Tsuzuri-Reference`）の `String.to_code_units` 記述を「UTF-16 内部保持時はゼロコピー、Latin-1 内部保持時は 16-bit 配列への拡張を行う」へ正確に更新する（`PM03` D14）。

## 実装手順

1. **変更**: `tests/small_allocator.mjs`, `tests/compact_strings.mjs`。**内容**: `tzroutine` クロススレッド送受信 Churn テストおよびデバッガ表示回帰テストを拡充し、全ホスト条件を確認する。**確認**: `TSUZURI_STRINGS=compact` および `TSUZURI_TEST_ALLOCATOR=small` で主要 E2E スイートを実行。
2. **変更**: `src/driver.rs`, `src/main.rs`, `src/llvm_strings.rs`, ドキュメント群。**内容**: ネイティブ単体実行ファイルの既定アロケータ解決と `StringForm::DEFAULT` を切り替え、`gen-docs.mjs` とベンチマーク再計測を実施する。**確認**: `node scripts/check-pr-ready.mjs` および T2 全スイート。

## テスト計画

- 全 Rust 統合テスト（11 バイナリ）および `tests/features.mjs`・`tests/compact_strings.mjs`・`tests/small_allocator.mjs`・`tests/debugger.mjs`・`tests/tzroutines.mjs` の `-O0` / `-O3` 通過。
- Linux / macOS / Windows（`ci:full`）での ASan・UBSan・TSan およびサイズ増分（`hello` 増加 4 KiB 以下）の検証。

## ドキュメント

- `docs/language/03-types-and-memory.md`、`docs/architecture/04-ownership-and-lowering.md`、`docs/benchmarks.md`、および対応する `Tsuzuri-Reference` ページ（`string.md`・`cli.md`）を更新する。

## 受け入れ条件

- [x] 既定オプションでの `benchmarks/run-apps.mjs` において、`tokenize`・`format_join`・`csv_aggregate`・`tree_transform`・`binary_trees` のウォールタイムが 30〜60% 短縮され、`format_join` のピーク RSS が 20% 以上削減されること。
- [x] `control`・`computations`・`cpp`・`tasks` の全種目で有意な退行が 0 件であること。
- [x] 全 5 ホスト＋WASM の CI（サニタイザ・デバッガ含む）が緑であること。

## 完了記録（2026-12-12）

Apple M1 Max（`darwin-arm64`、`-O3 generic`、リリースビルド `target/release/tsuzuri`）での検証結果：

- **ネイティブ単体実行ファイル既定アロケータ（D1）**: `BuildOptions::allocator_explicit` を導入し、`--allocator` 未指定かつ `Native && Executable && !trap_return && !freestanding && !uses_alloc_counter && domain_calls.is_empty()` の場合のみ `Allocator::Small` を自動選択。`--emit object|shared|static|llvm|header|bindings-*`、WASM、`--trap-mode return`、`Domain` 使用プログラム、`Alloc` カウンタ使用時は `Allocator::System` を維持（S2）。`--allocator system` で明示オプトアウト可能。
- **コンパクト文字列既定化（D2）**: `StringForm::DEFAULT` を `StringForm::Compact` へ切替（`TSUZURI_STRINGS=utf16` で明示オプトアウト可能）。`docs/language/03-types-and-memory.md`（`String.to_code_units` の Latin-1 拡張契約を含む）および `docs/architecture/04-ownership-and-lowering.md` を更新。
- **`hello` 実行ファイルサイズ増分**: `50,648 B`（`utf16 + system`）→ `51,480 B`（既定 `compact + small`）で **`+832 B`（`+0.81 KiB` ≤ 4 KiB 目標）**。
- **`benchmarks/run-apps.mjs` 実測（ベースライン `18f818a6` `utf16 + system` → `PR37/38/40 + PM15` `compact + small`）**:
  - `tokenize`: `12.30 ms` / `16.27 MiB`（`12.50 MB`）→ **`4.00 ms` / `15.16 MiB`**（`9.45 MB`、時間 **`−67.5%`**）
  - `format_join`: `10.62 ms` / `17.89 MiB`（`15.04 MB`）→ **`4.85 ms` / `12.97 MiB`**（`9.12 MB`、時間 **`−54.3%`**、**ピーク RSS `−27.5%`**）
  - `csv_aggregate`: `20.95 ms` / `9.52 MiB`（`13.41 MB`）→ **`7.33 ms` / `8.75 MiB`**（`9.90 MB`、時間 **`−65.0%`**）
  - `tree_transform`: `20.42 ms` / `1.89 MiB` → **`7.18 ms` / `1.84 MiB`**（時間 **`−64.8%`**）
  - `binary_trees`: `25.77 ms` / `1.84 MiB` → **`10.57 ms` / `1.84 MiB`**（時間 **`−59.0%`**）
- **`benchmarks/run-cpp.mjs`（12 種目、`utf16` → 既定 `compact`）**: 退行 0 件（`utf16_scan −13.5%`、`utf16_compare −33.7%`、`utf16_validate −2.7%`、`utf8_roundtrip −3.5%`、`format_parse −2.1%`、数値計算・タスク系 `−1.9%`〜`+0.4%`）。
- **検証**: 全 Rust テスト 4,457 件（13 バイナリ）、`cargo clippy --workspace --all-targets -- -D warnings`、`node scripts/check-cli-docs.mjs`、`tests/small_allocator.mjs`（`-O0`/`-O3`/ASan+UBSan/TSan、`TSUZURI_MAXPROCS=8` クロススレッド `Channel` Churn S1、既定 exe / `Domain` S2）、`tests/compact_strings.mjs --quick`、`tests/debugger.mjs`、`tests/fast_backend.mjs`、`tests/strings.mjs`、`tests/primitives.mjs` すべて通過。

## 落とし穴

- `benchmarks/run-apps.mjs` や `tests/` の `instrumentAllocations`（`@malloc` 置換による確保回数計測）は `--emit llvm`（`Allocator::System`）を対象とするため、`--emit llvm` 時に `Allocator::Small` へ変えてしまうと確保追跡ハーネスが壊れる。必ずネイティブ実行ファイル生成時のみ自動選択すること（`PM05` 要点どおり）。

## 対象外

- 16-byte ディスクリプタ内へのインライン短文字列格納（後続の `PM16` で扱う）。

## 決定事項

- **D1（既定案）**: `--allocator` 未指定時の `Small` 自動選択はネイティブ単体実行ファイル（`Domain` 未使用）に限定し、ライブラリ・オブジェクト・IR 出力では `System` を維持する。
- **D2（既定案）**: `TSUZURI_STRINGS=utf16`（および必要に応じ CLI オプション）による明示的 UTF-16 固定経路を残す。
