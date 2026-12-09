# G81: Edition 制の廃止と日付バージョン（CalVer）管理への統一

| 項目 | 内容 |
| --- | --- |
| ID | G81 |
| 優先度 | P0 |
| 規模 | L |
| 依存 | [NC17](NC17-edition-2028-inclusive-range-family.md) |
| 状態 | done |
| 主な影響ファイル | `Cargo.toml`, `crates/tsuzuri-stdlib/Cargo.toml`, `crates/tsuzuri-diagnostics/Cargo.toml`, `crates/tsuzuri-fast-backend/Cargo.toml`, `crates/tsuzuri-fast-backend/src/debug.rs`, `src/lib.rs`, `src/package.rs`, `src/main.rs`, `src/driver.rs`, `src/driver/project.rs`, `src/guide.rs`, `src/guide_std.rs`, `src/fix.rs`, `src/canonical.rs`, `src/parse_canonical.rs`, `src/doctest.rs`, `src/lsp.rs`, `src/check_incremental.rs`, `src/package_summary.rs`, `src/api_diff.rs`, `vsc/src/core.ts`, `vsc/src/test/core.test.ts`, `guide/AGENTS.md.tmpl`, `guide/card.md`, `guide/language.md`, `guide/ownership.md`, `guide/pitfalls.md`, `scripts/check-guide.mjs`, `scripts/check-docs.mjs`, `scripts/conformance/directives.mjs`, `scripts/conformance/discover.mjs`, `scripts/conformance/run.mjs`, `spec/rules/EDN.md`, `spec/README.md`, `tests/editions.rs`, `tests/guide.rs`, `tests/packages.rs`, `tests/fix.rs`, `tests/canonical_forms.rs`, `docs/stability.md`, `docs/ai-cost.md`, `docs/language/01-overview-and-declarations.md`, `docs/language/03-types-and-memory.md`, `docs/language/04-computation-and-concurrency.md`, `README.md` |

## 実装者向け早見

- 範囲: (1) 言語の Edition 制（`Tsuzuri.toml` の `edition` キー、CLI の `--edition`・`--from`・`--warn canonical`、`tsuzuri guide` の `edition` 分岐、`src/edition_migration.rs`、`W1013` のマニフェスト省略時注意）を廃止し、旧 Edition 2028 の言語規則を唯一の現行言語仕様に一本化する。(2) コンパイラおよび言語のバージョンを `0.1.0` から `main` マージ日付に基づく日付バージョン（CalVer: `2026.12.10`）へ移行する。
- 非競合境界（厳守）: 並列レーン（Lane 2: `C24`・`A54`・`A55`）とのファイル衝突を防止するため、`src/syntax.rs`、`src/parser.rs`、`src/parse_control.rs`、`src/lexer.rs`、`src/check.rs`、`src/check/**`、`src/polymorph*`、`src/llvm*`、`src/effects.rs`、`src/ownership*`、`src/formatter.rs`、`src/syntax_codec.rs`、`src/frontend_cache.rs`、`crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`、`std/**`、`docs/language/05-control-and-expressions.md`、`tests/arena.rs`、`tests/rc.rs`、および遅延合成ホットスポット（`docs/language.md`、`docs/architecture.md`、`docs/benchmarks.md`、`_features/README.md`、`_perfs/README.md`、`_features/GUIDE.md`、`_features/GUIDE-LITE.md`）は編集しないこと。
- 内部互換エントリの扱い: `src/syntax.rs` の `Edition` 型は既存の約 190 個の単体テスト（`tsuzuri::analyze` 経由で旧構文 AST ノードを検査するテスト群）の非破壊維持のための内部定数としてそのまま残し、すべての実ユーザー入力経路（`Project`、`Manifest`、CLI 全サブコマンド、REPL、doctest、LSP、MCP、`guide`、`fix`、`std`）が常に `Edition::LATEST`（単一現行仕様）のみを使用する構造にする。合わせて `src/lib.rs` に現行単一仕様で単体テストを実行する公開ヘルパー `analyze_current` / `analyze_modules_current` を追加する。

## 目的

複数の言語版（Edition 2026 / 2027 / 2028）の併存によるマニフェスト設定・CLI オプション・移行コマンド・ドキュメント分岐の複雑性を解消し、旧 Edition 2028 の仕様を Tsuzuri の単一仕様として確定する。同時に、バージョン体系を `0.1.0` からマージ日付に基づく `YYYY.MM.DD`（先頭ゼロなし 10 進数、例: `2026.12.10`）へ統一する。

## 着手条件と停止条件

### 着手条件

- `origin/main` から分岐したクリーンな worktree 上で作業する。
- 重い `cargo` コマンドはすべて `node scripts/slot.mjs --` 経由で実行する。

### 停止条件

- 非競合境界で禁止したファイルへの変更が必要になった場合。
- `DiagnosticKind` の既存バリアント削除や `spec/rules/` の既存 ID 削除が必要に見えた場合（G23・G33 の不変条件に従い、`DiagnosticKind` は維持し、`spec/rules/EDN.md` の廃止項目は `retired` に変更する）。

## 仕様

### 1. 日付バージョン（CalVer `2026.12.10`）

- ワークスペース内全クレート（`Cargo.toml`、`crates/tsuzuri-stdlib/Cargo.toml`、`crates/tsuzuri-diagnostics/Cargo.toml`、`crates/tsuzuri-fast-backend/Cargo.toml`）の `version` を `"2026.12.10"` に設定する。
- `tsuzuri --version` は `tsuzuri 2026.12.10` を出力し、REPL 起動バナーは `Tsuzuri 2026.12.10 REPL; enter :quit to exit` を出力する。
- `crates/tsuzuri-fast-backend/src/debug.rs`、`src/kg/manifest.rs`、`src/kg/impact.rs` 等のテスト期待値で `"0.1.0"` をハードコードしている箇所を現行バージョンまたは `env!("CARGO_PKG_VERSION")` に整合させる（ユーザーパッケージ `Tsuzuri.toml` のサンプル `version = "0.1.0"` はパッケージ自身の初期バージョンであるため維持してよい）。
- `docs/language/01-overview-and-declarations.md` の見出しを `# Tsuzuri 2026.12.10 言語仕様` に更新し、`README.md`・`docs/stability.md`・`docs/ai-cost.md` 内の `Tsuzuri 0.1.0` / `tsuzuri 0.1.0` 表記を `2026.12.10` に更新する（`scripts/check-cli-docs.mjs --only version` が通過すること）。

### 2. マニフェストと CLI からの Edition 廃止

- `Tsuzuri.toml` の `[package]` セクションで許可するキーを `name`、`version`、`namespace` の 3 つに限定する。`edition` キーが指定された場合は `E0002`（`unknown_manifest_key`、メッセージ `unknown package key; expected name, version, or namespace`）で拒否する。
- `Manifest` 構造体から `pub edition` フィールドを削除し、`tsuzuri new` が生成する `Tsuzuri.toml` に `edition` 行を含めない。
- `vsc/src/core.ts` のマニフェストパーサーから `'edition'` キーの受理を削除し、`vsc/src/test/core.test.ts` を更新する。
- CLI から `--edition`（全サブコマンド）、`tsuzuri fix` の `--from`、および `--warn canonical` を削除する。`src/edition_migration.rs` を削除し、`tsuzuri fix` は診断自動修正コマンド（`tsuzuri fix [--dry-run] [--json] [--applicability ...] <path>`）として動作させる。
- 正準形違反 `E0004` の診断メッセージ（`src/canonical.rs`）から `"in edition 2027"` / `"in edition 2028"` の文言を除去し、`"'<spelling>' is not allowed; write '<canonical>'"` に統一する。またマニフェスト省略時の `BareSliceRangeMeaningChanged`（`W1013`）の発行を停止する。

### 3. ガイド・適合性仕様・フィクスチャの単一仕様化

- `guide/*.md`（およびテンプレート）から `<!--if edition=...-->` 条件ブロックと `{{edition}}` プレースホルダーを除去し、単一仕様（旧 2028 側）の内容のみを残す。`tsuzuri guide --json` の出力から `"edition"` フィールドを除去し、`scripts/check-guide.mjs`・`scripts/check-docs.mjs` から `edition` オプションを除去する。
- `spec/rules/EDN.md` の Edition 固有ルール（`EDN-001`, `EDN-002`, `EDN-003`, `EDN-007`, `EDN-008`, `EDN-010`, `EDN-011`, `EDN-012`）を `retired`（Doc・Tests 列は `-`）に変更し、`EDN-004`・`EDN-006`・`EDN-009` の記述と対応する `tests/conformance/` テストを単一仕様に合わせる。`scripts/conformance/*` から `edition` ディレクティブを除去し、他エリアの適合性テストで `// edition:` や `edition = "..."` を使用していた箇所を現行正準構文へ移行したうえで `node scripts/check-spec.mjs --write` を実行する。
- `tests/fixtures/*/Tsuzuri.toml` および `benchmarks/` 内の `edition = "..."` 行をすべて削除し、旧 2026/2027 構文を使用していたフィクスチャ（`canonical_2026`, `control`, `conventions`, `kg_basic`, `kg_shop`, `kg_shop_head`, `range_forms`, `reference_operands`）を現行正準構文へ更新する。
- `tests/edition_2027.rs`・`tests/edition_2028.rs`・`tests/edition_migration.rs` を削除して `tests/suite_frontend.rs` から外し、`tests/editions.rs` を「`edition` マニフェストキー拒否・`--edition` CLI フラグ拒否・正準構文強制」の検証テストに再構成する。

## 設計

- ドキュメント・コードコメント・診断文言では、意味が一意に定まる漢語・カタカナ外来語を曖昧な和語より優先する。
- `docs/stability.md` の「edition」節を「バージョンと互換性」節へ改訂し、Edition 制を廃止して `YYYY.MM.DD` 形式の言語バージョンで管理する方針を明記する（仕様規則マーカー `<!-- rule: EDN-004 -->` 等の整合を維持する）。

## 実装手順

1. `Cargo.toml` およびサブクレート `Cargo.toml` のバージョンを `2026.12.10` に更新し、バージョン文字列を参照するテストを更新する。
2. `src/package.rs`・`src/main.rs`・`src/driver*`・`src/canonical.rs`・`src/parse_canonical.rs`・`src/fix.rs`・`src/guide.rs`・`src/guide_std.rs`・`src/doctest.rs`・`src/lsp.rs`・`src/api_diff.rs`・`src/package_summary.rs`・`src/check_incremental.rs` からユーザー向けの Edition 分岐と `src/edition_migration.rs` を除去し、`src/lib.rs` に `analyze_current` / `analyze_modules_current` を追加する。
3. `vsc/`、`guide/`、`scripts/check-guide.mjs`、`scripts/check-docs.mjs`、`scripts/conformance/*`、`spec/rules/EDN.md`、`tests/conformance/**`、`tests/fixtures/**`、`benchmarks/**` を単一仕様へ更新する。
4. `docs/stability.md`、`docs/ai-cost.md`、`docs/language/01-overview-and-declarations.md`、`docs/language/03-types-and-memory.md`、`docs/language/04-computation-and-concurrency.md`、`README.md` の記述を更新する。
5. 対象スイートで検証後、本チケットを `_features/_completed/G81-abolish-editions-and-calver.md` へ `git mv` し、状態を `done` に更新してコミットする（末尾 `[skip ci]`）。

## テスト計画

- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_frontend --test suite_tooling`
- `node scripts/check-spec.mjs --require-markers`
- `node scripts/slot.mjs -- cargo build --locked --bin tsuzuri` の上で `TSUZURI_BIN=target/debug/tsuzuri node scripts/check-guide.mjs`、`node scripts/conformance.mjs target/debug/tsuzuri --jobs 2`、`node tests/control.mjs target/debug/tsuzuri`
- `(cd vsc && npm run check-types && npm run lint && npm run test:unit)`

## 受け入れ条件

- [x] 全ワークスペースクレートのバージョンが `2026.12.10` に更新され、`tsuzuri --version` が `tsuzuri 2026.12.10` を出力する
- [x] `Tsuzuri.toml` の `edition` キーが `E0002` で拒否され、CLI の `--edition`・`--from`・`--warn canonical` が廃止されている
- [x] `guide/`・`spec/rules/EDN.md`・`tests/conformance/`・`tests/fixtures/`・`vsc/` から Edition 分岐が除去され、全検査が通過する
- [x] 非競合境界のファイルおよび遅延合成ホットスポットに未変更で、クリーンな 1 コミットにまとまっている

## 実装と検証（2026-12-10）

### 実装概要

- **日付バージョン（CalVer `2026.12.10`）への統一**: `Cargo.toml`、`crates/tsuzuri-stdlib/Cargo.toml`、`crates/tsuzuri-diagnostics/Cargo.toml`、`crates/tsuzuri-fast-backend/Cargo.toml`、`Cargo.lock` のパッケージバージョンを `2026.12.10` に統一し、DWARF producer・KG マニフェスト・CLI `--version`・REPL バナー・ドキュメント（`README.md`、`docs/stability.md`、`docs/ai-cost.md`、`docs/language/01-overview-and-declarations.md`、`03-types-and-memory.md`、`04-computation-and-concurrency.md`）のバージョン表記を `2026.12.10` に整合させた。
- **マニフェスト・CLI・コンパイラ駆動経路からの Edition 廃止**: `Manifest` 構造体から `edition` フィールドを除去し、`[package]` セクションは `name`・`version`・`namespace` のみを許可（`edition` 指定時は `E0002` `unknown_manifest_key` で拒否）とした。CLI から `--edition`・`--from`・`--warn canonical` を除去し、`src/edition_migration.rs` を削除、すべてのユーザー入力経路（`Project`、CLI 全サブコマンド、REPL、doctest、LSP、MCP、`guide`、`fix`、`diagram`、`api-diff`）を `Edition::LATEST` の単一現行仕様に統一した。`src/lib.rs` に `analyze_current` / `analyze_modules_current` を追加し、`E0004` メッセージから Edition 文言を除去、`W1013`（`BareSliceRangeMeaningChanged`）のマニフェスト省略時発行を停止した。
- **VS Code 拡張・ガイド・適合性仕様・フィクスチャの単一仕様化**: `vsc/src/core.ts` と単体テスト、`guide/*.md`・テンプレート・`scripts/check-guide.mjs`・`scripts/check-docs.mjs`、`spec/rules/{EDN,CTL,DIA,NUM,OWN}.md`・`spec/README.md`・`scripts/conformance/*`・`tests/conformance/**`、全 `tests/fixtures/**`・`tests/golden/kg/**`・`benchmarks/**` を単一現行仕様へ移行し、`tests/edition_2027.rs`・`tests/edition_2028.rs`・`tests/edition_migration.rs` を削除して `tests/editions.rs` 等を再構成した。

### 検証結果

- `cargo fmt --all -- --check`: 通過
- `node scripts/slot.mjs -- cargo clippy --locked --workspace --all-targets -- -D warnings`: 通過（警告 0 件）
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_frontend --test suite_tooling`: 1,113 / 1,113 件通過
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership -E 'test(parameter_conventions::) | test(reference_operands::) | test(ownership::a52)'`: 73 / 73 件通過
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_codegen --test suite_types -E 'test(trap_locations::) | test(prove::) | test(anonymous_unions::find_)'`: 25 / 25 件通過
- `TSUZURI_BIN=target/debug/tsuzuri node scripts/check-guide.mjs`: 9 サンプル・17 ネイティブ実行（O0/O3）・2 テストプロジェクト通過
- `TSUZURI_BIN=target/debug/tsuzuri node scripts/check-cli-docs.mjs --only cli` / `--only version`: 99 フラグ・27 コマンド・20 環境変数・バージョン表記 4 箇所通過
- `node scripts/check-spec.mjs --require-markers`: 273 active / 20 retired / 283 tests 通過
- `node tests/conformance_harness.mjs target/debug/tsuzuri`: 47 / 47 件通過
- `node scripts/conformance.mjs target/debug/tsuzuri --jobs 2`: 283 / 283 件通過
- `node tests/control.mjs target/debug/tsuzuri`: 711 ケース（native/WASM, O0/O3）通過
- `node tests/features.mjs target/debug/tsuzuri range_forms` / `node tests/script.mjs target/debug/tsuzuri`: 通過
- `(cd vsc && npm run check-types && npm run lint && npm run test:unit)`: 48 / 48 件通過

