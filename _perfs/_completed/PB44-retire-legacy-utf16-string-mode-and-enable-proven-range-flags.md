# PB44: レガシー TSUZURI_STRINGS=utf16 移行モードの廃止と TSUZURI_RANGE_FLAGS=proven 算術フラグの既定化

| 項目 | 内容 |
| --- | --- |
| ID | PB44 |
| 分類 | ビルド速度・コード純化（移行期脱出ハッチの撤廃による単一仕様化と証明済み算術フラグの標準有効化） |
| 優先度 | P1 |
| 規模 | M |
| 依存 | PM03, PM15, PM16, PR02 |
| 後続 | PB45, PR44 |
| 関連 | – |
| 状態 | done |
| 起票 | 2026-12-13（移行期仕様の一括廃止方針に基づく起票、HEAD `f4245400`） |
| 承認 | `TSUZURI_STRINGS=utf16` 等の移行期脱出ハッチを廃止し最新仕様のみを許容する方針は承認済み |
| 改善する劣位 | `PM15` / `PM16` でコンパクト文字列＋16B SSO が完成した後も移行期の `TSUZURI_STRINGS=utf16`（`StringForm::Utf16`）がコンパイラ・ビルドサーバー・CI マトリクスに残存しており、二重モードの保守・CI 実行時間・文字列ランタイム分岐コストを生んでいる。また `PR02` で全スイート監査済みの整数オーバーフロー証明フラグ（`nsw` / `nuw`）が `TSUZURI_RANGE_FLAGS=off` 既定のまま死蔵されている |
| 手本にする既存実装 | コンパクト文字列＋SSO ロワリング: `src/llvm_strings.rs`（`PM03`, `PM15`, `PM16`）。整数範囲証明と監査モード: `src/llvm_ranges.rs`（`PR02`） |
| 主な影響ファイル | `src/llvm_strings.rs`, `src/llvm_ranges.rs`, `src/server.rs`, `tests/compact_strings.rs`, `tests/compact_strings.mjs`, `tests/compact_strings_modes.mjs`, `tests/strings.rs`, `tests/strings.mjs`, `tests/primitives.mjs`, `tests/ffi_extensions.mjs`, `tests/rational.mjs`, `tests/server.mjs`, `tests/tzroutine.rs`, `tests/simd.rs`, `tests/string_interpolation.rs`, `tests/bounds_checks.rs`, `tests/reference_operands.rs`, `tests/objc_exceptions.mjs`, `tests/integer_ranges.rs`, `.github/workflows/targets.yml` |
| 計測対象 | 文字列ランタイム生成コードの簡素化、`targets.yml` 文字列テスト実行時間、および `benchmarks/range_flags` 等のループ最適化コード生成 |

## 実装者向け早見

- 範囲: ① `StringForm::Utf16` および環境変数 `TSUZURI_STRINGS` を廃止し、コンパクト文字列（Latin-1 + 64-bit SSO）を唯一の正規文字列表現に統一する。② `src/llvm_ranges.rs` の `RangeFlags::DEFAULT` を `Self::Proven` に昇格させ、証明済み非オーバーフロー演算に標準で `nsw` / `nuw` を付与する（検証用の `Audit` モードは `tests/range_flags_audit.mjs` 等のために維持する）。
- 最初に読む: ① `src/llvm_strings.rs:250-430` ② `src/llvm_ranges.rs` ③ `src/server.rs`（環境変数リスト） ④ `tests/compact_strings.rs`・`tests/integer_ranges.rs`。

## 目的

移行期の旧 UTF-16 専用モードと保守的 `off` 既定を撤廃して最新仕様に一本化し、コンパイラ内部・テストマトリクスを簡素化するとともに、区間証明に基づく LLVM 算術最適化を既定で有効化する。

## 着手条件と停止条件

### 着手条件
- `TSUZURI_RANGE_FLAGS=audit` で既存テストスイートがトラップせず通過する証明健全性が `PR02` 以降維持されていること（万一 `Proven` 昇格で誤った `nsw`/`nuw` が発覚した場合は該当証明規則を先に修正すること）。

### 停止条件
- **S1**: `RangeFlags::Proven` 既定化により、ラップアラウンド演算の意味論（`i64::MAX + 1 == i64::MIN` 等）が 1 ケースでも変化する場合（`Audit` テストで検証）。

## 現状と計測

- 27 ファイルおよび `targets.yml` に `TSUZURI_STRINGS` のモード分岐・二重実行が残存している。
- `RangeFlags::DEFAULT` が `Off` のため、通常ビルドで証明済みの `add nsw` / `sub nsw` 等が出力されていない。

## 変えてはいけない意味

- コンパクト文字列の意味論（全コードユニット `<= 0xFF` の Latin-1 格納、サロゲートを含む任意の UTF-16 文字列の保持、64-bit ターゲットの 15B インライン SSO、WASM メモリ上限トラップ）は一切変えない。
- 証明のない整数加減乗算は引き続きフラグなしの折り返し演算として出力する。

## 仕様

### 前提とする他チケットのインターフェース
- `PM15`, `PM16`: コンパクト文字列と SSO。
- `PR02`: `RangeFlags::Proven` / `RangeFlags::Audit`。

### 後続に提供するインターフェース
- 単一の `Compact` 文字列表現を前提とする `llvm_strings.rs`（後続の `PB45`・`PR44` が単一表現のみを扱えるようになる）。

## 設計

1. **`TSUZURI_STRINGS` と `StringForm::Utf16` の撤廃**:
   - `StringForm` から `Utf16` バリアントおよび環境変数読み取り（`TSUZURI_STRINGS`、`DiagnosticKind` が他で未使用なら注意して確認：診断コードレジストリの番号自体は欠番・互換規則を確認して安全に扱う）を削除し、常に `Compact` として動作させる。
   - `src/server.rs` のクライアント環境比較リストから `TSUZURI_STRINGS` を除外し、`tests/` 内の `utf16` 比較ループや `TSUZURI_STRINGS` 指定を単一正規仕様の検証へ更新する。`.github/workflows/targets.yml` の `utf16` 引数指定も更新する。
2. **`RangeFlags::DEFAULT = RangeFlags::Proven` 化**:
   - `src/llvm_ranges.rs` の既定値を `Self::Proven` に変更し、`tests/integer_ranges.rs` 等の期待 IR アサーションを同期する（明示 `TSUZURI_RANGE_FLAGS=audit` および比較ベンチマーク用の `off` 指定は `RangeFlags::from_environment` で受け付けるか、`audit` のみ検査用に維持する — `benchmarks/run-range-flags.mjs` が `off` と `proven` を比較している点を確認し、`off` / `proven` / `audit` の値自体は残しつつ `DEFAULT = Self::Proven` にするのが最もクリーンでベンチマークも壊さない）。

## 実装手順

1. **変更**: `src/llvm_strings.rs`, `src/server.rs`, 関連 `tests/*`, `.github/workflows/targets.yml`。**内容**: `StringForm::Utf16` と `TSUZURI_STRINGS` を廃止し、関連テストを単一仕様へ更新する（他ファイルから `llvm::StringForm` を参照する箇所があれば `src/llvm_strings.rs` / `src/llvm.rs` 内で完結させるか最小限に整理する）。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib -E 'test(/compact_strings|strings/)'` および `node tests/compact_strings.mjs target/debug/tsuzuri --quick`。
2. **変更**: `src/llvm_ranges.rs`, `tests/integer_ranges.rs`。**内容**: `RangeFlags::DEFAULT = Self::Proven` に切り替え、監査モードテストで健全性を確認する。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_codegen -E 'test(/integer_ranges/)'` および `node tests/range_flags_audit.mjs target/debug/tsuzuri`。

## テスト計画

- `suite_stdlib`（`strings`, `compact_strings`）、`tests/compact_strings.mjs --quick`、`tests/compact_strings_raw.mjs --quick`、`tests/server.mjs`、`tests/range_flags_audit.mjs` が通過すること。
- `node scripts/check-cli-docs.mjs`（環境変数ドキュメント整合）を確認すること（`docs/language/` 章ソースに `TSUZURI_STRINGS` の記載があれば併せて削除する）。

## ドキュメント

- `docs/architecture/04-ownership-and-lowering.md`（および必要に応じ環境変数記載箇所）を更新する。

## 受け入れ条件

- [x] `StringForm::Utf16` と `TSUZURI_STRINGS` 環境変数が撤廃され、コンパクト文字列単一仕様で全文字列テストが通過すること。
- [x] 既定ビルドで証明済み整数演算に `nsw` / `nuw` が付与され、`tests/range_flags_audit.mjs` が全件通過すること。

## 結果と実測

- **実装内容**:
  - `src/llvm_strings.rs`・`src/llvm.rs`・`src/llvm/emitter_builtins.rs`・`src/llvm_bytes_search.rs` から `StringForm::Utf16` バリアントおよび環境変数 `TSUZURI_STRINGS` の読み取りを撤廃し、コンパクト文字列（Latin-1 ＋ 64-bit 16B インライン SSO）を唯一の正規内部表現に統一した。UTF-16 ヒープ文字列スライスおよび `compact_strings_raw.mjs` から参照される `<name>.utf16` ランタイム関数群（`@tz.integer.parse.utf16` 等）はコンパクト文字列レイヤー内部に保持した。
  - `.github/workflows/targets.yml` の `compact_strings_modes.mjs` から `utf16` 二重実行引数を除去し、`linux-x64` テストジョブの冗長な `TSUZURI_STRINGS: compact` 指定を整理した。関連する Rust / Node テストスイートおよび `docs/architecture/04-ownership-and-lowering.md`・`docs/language/03-types-and-memory.md` を単一正規仕様へ同期した。
  - `src/llvm_ranges.rs` の `RangeFlags::DEFAULT` を `Self::Proven` に昇格させ、区間証明済みの非オーバーフロー整数演算およびループカウンタに標準で `nsw` / `nuw` フラグを付与した（`TSUZURI_RANGE_FLAGS` の `off` / `proven` / `audit` 切り替え自体は監査スイート・比較ベンチマーク向けに維持）。
- **検証結果**:
  - `suite_stdlib`（`compact_strings`, `strings` 43 件）、`suite_numeric`（`integer_ranges`, `simd`, `bounds_checks` 20 件）、`suite_ownership`（`alloc_contracts`, `reference_operands` 19 件）、`suite_frontend`（`string_interpolation` 18 件）、`suite_concurrency`（3 件）、`lib` 単体テスト（36 件）が全件通過。
  - `tests/compact_strings.mjs --quick`（1,500 プローブ × 6 ビルド一致、リーク 0）、`tests/compact_strings_raw.mjs --quick`（99,920 ケース × 4 構成一致）、`tests/server.mjs`、`tests/rational.mjs`、`tests/platforms.mjs`、`scripts/check-cli-docs.mjs`、および `tests/range_flags_audit.mjs`（`audit` / `proven` 全 14 スイート＋`integer_ranges_fuzz` 1,492,686 呼び出し一致）が全件通過。

## 落とし穴

- `scripts/check-cli-docs.mjs` は `src/` 内の `TSUZURI_*` 環境変数とドキュメントの対応を検査するため、`TSUZURI_STRINGS` を削除した際は `docs/language/` 側の該当環境変数記述も一致させること（ただし他レーンと衝突しないようファイル境界を確認する）。

## 対象外

- 文字列の 16B メモリレイアウト自体の変更。
