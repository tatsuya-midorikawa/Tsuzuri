# W47: Windows x86-64 `--backend fast` の大規模オブジェクト出力が COFF BigObj 形式で `invalid COFF string table offset` になる

| 項目 | 内容 |
| --- | --- |
| ID | W47 |
| 優先度 | P3（通常規模や CGU 分割ビルドでは発生しないが、単一 COFF オブジェクトのセクション数が標準 COFF 上限を超過する大規模プロジェクトで `--backend fast` が `E2002` で失敗する） |
| 規模 | S〜M（`crates/tsuzuri-fast-backend/src/coff.rs` に x86-64 COFF / COFF BigObj 直接ライターを実装し、標準 COFF と COFF BigObj の双方で 1 パス出力する） |
| 依存 | [PB24](../../_perfs/_completed/PB24-windows-host-build-velocity-parity.md) |
| 後続 | – |
| 状態 | done |
| 起票 | 2026-12-05（[PB25](../../_perfs/_completed/PB25-compiler-binary-pgo-and-bolt.md) の計測中に発見。HEAD `8e136101`） |
| 承認 | 不要（既存 `--backend fast` COFF 出力の不具合修正） |
| 主な影響ファイル | `crates/tsuzuri-fast-backend/src/coff.rs`, `crates/tsuzuri-fast-backend/src/lib.rs`, `tests/fast_backend.rs`, `docs/architecture/01-overview-and-principles.md`, `docs/architecture/02-build-cache-and-platform.md`, `docs/architecture.md` |

## 現状

- `crates/tsuzuri-fast-backend/src/lib.rs` は COFF 出力時に `per_function_section(true)` と `per_data_object_section(true)` を有効化し、さらに各関数の Win64 アンワインド情報として `.xdata`・`.pdata` セクションを 1 つずつ生成する。
- `benchmarks/build/generate.mjs` で生成した 1,000 モジュール（IO なしの純粋ライブラリ構成）を Windows x86-64 で `tsuzuri build <dir> --backend fast -O0 --emit object --no-cache --no-kg` にかけると、単一 COFF オブジェクト内のセクション数が標準 COFF の 1-based セクション番号上限 `IMAGE_SYM_SECTION_MAX`（`0xFEFF` = 65,279）および `u16::MAX`（65,535）を超過する。
- `cranelift-object 0.121.2` が利用する `object 0.36.7` の COFF ライター（`object::write::coff`）は COFF BigObj 出力を未実装であり、`reserve_section_headers(self.sections.len() as u16)` および `SymbolSection::Section(id) => id.0 as u16 + 1` でセクション数とセクション番号を 16 ビットへ切り捨てる。このため、65,280〜65,535 セクションではシンボル番号が予約値 `0xFF00..=0xFFFF`（`IMAGE_SYM_ABSOLUTE` / `IMAGE_SYM_DEBUG` 等）と衝突し、65,536 セクション以上ではヘッダ予約サイズ不足によりデバッグビルドで `object/src/write/util.rs` の `debug_assert!` パニックが発生し、リリースビルドでは全オフセットが `65536 * 40` バイトずれた破損 COFF が出力されて後段の `patch_coff_weak_externals` が `error[E2002]: the fast backend cannot translate invalid COFF string table offset` で失敗する（500 モジュール以下では正常に成功する）。

## 進め方

1. `crates/tsuzuri-fast-backend/src/coff.rs` に x86-64 COFF / COFF BigObj ライターを実装し、`Format::Coff` では `cranelift-object` および後処理書き換え（`patch_coff_weak_externals`）を介さず 1 パスで直接出力する。セクション数が `IMAGE_SYM_SECTION_MAX`（65,279）以下では標準 COFF（20 バイトヘッダ・18 バイトシンボル）、超過時は COFF BigObj（56 バイト `AnonObjectHeaderBigobj`・`Sig1 = 0x0000`・`Sig2 = 0xFFFF`・`Version = 2`・BigObj クラス ID・20 バイト `ImageSymbolEx`・32 ビット `section_number`・`ImageAuxSymbolSection::high_number` による 32 ビット連想 COMDAT）を自動選択し、`IMAGE_SYM_CLASS_WEAK_EXTERNAL` と `AuxWeakExternal`（`IMAGE_WEAK_EXTERN_SEARCH_ALIAS`）および `tz.weak.<name>` COMDAT リーダーを直接出力する。
2. 境界条件（65,279 vs 65,280 セクション、32 ビット連想 COMDAT、長セクション名の `/` および `//` Base64 符号化、再配置数オーバーフロー）の単体テストを `crates/tsuzuri-fast-backend/src/coff.rs` に、セクション数が 65,279 を超える合成 IR（弱シンボル・COMDAT・アンワインド情報を含む）の COFF BigObj 出力・決定性・リンク実行の回帰テストを `tests/fast_backend.rs` に追加し、Windows x86-64 で 1,000 モジュールの `--backend fast -O0 --emit object` が COFF BigObj として正常出力・リンク実行できることを検証する。

## 受け入れ条件

- [x] Windows x86-64 で 1,000 モジュールの `--backend fast -O0 --emit object` が COFF BigObj として正常出力され、標準 COFF の既存テストも全件通過する。
- [x] 回帰テストが `tests/fast_backend.rs` に追加され、T1・T2 が通過する。

## 実装と検証（2026-12-06）

- **根本原因の特定**: `object 0.36.7`（`cranelift-object 0.121.2` の依存クレート）は COFF BigObj 出力を未実装であり、`reserve_section_headers(self.sections.len() as u16)` および `SymbolSection::Section(id) => id.0 as u16 + 1` でセクション数とシンボルセクション番号を 16 ビットに切り捨てていた。デバッグビルドでは `object/src/write/util.rs` の `debug_assert!` でパニックし、リリースビルドでは全オフセットが `65536 * 40` バイトずれた破損 COFF が出力されて後段の `patch_coff_weak_externals` が `invalid COFF string table offset` で失敗していた。
- **実装内容**:
  - `crates/tsuzuri-fast-backend/src/coff.rs` を新設し、x86-64 PE/COFF および COFF BigObj の 1 パス直接ライター（`CoffBuilder`）を実装。セクション数が `IMAGE_SYM_SECTION_MAX`（65,279）以下では標準 COFF（20 バイト `ImageFileHeader`・18 バイト `ImageSymbol`）、超過時は COFF BigObj（56 バイト `AnonObjectHeaderBigobj`・`Sig1 = 0x0000`・`Sig2 = 0xFFFF`・`Version = 2`・`ANON_OBJECT_HEADER_BIGOBJ_CLASS_ID`・20 バイト `ImageSymbolEx`・32 ビット `section_number`・`ImageAuxSymbolSection::high_number` による 32 ビット連想 COMDAT）を自動選択し、`IMAGE_SYM_CLASS_WEAK_EXTERNAL` + `ImageAuxSymbolWeak`（`IMAGE_WEAK_EXTERN_SEARCH_ALIAS`）および `tz.weak.<name>` COMDAT リーダーを直接出力する。
  - `crates/tsuzuri-fast-backend/src/lib.rs` の `Format::Coff` 経路を `CoffBuilder` へ切り替え、旧 `emit_coff_unwind_and_comdats`・`coff_symbol_name`・`patch_coff_weak_externals` を削除した（ELF・Mach-O 経路は不変）。
  - `crates/tsuzuri-fast-backend/src/coff.rs` に単体テスト 5 件（65,279 / 65,280 セクション境界、65,540 セクションでの `high_number == 1` 連想 COMDAT、長セクション名 `/` および `//` Base64 符号化、65,536 再配置の `IMAGE_SCN_LNK_NRELOC_OVFL`）を追加し、`tests/fast_backend.rs` に回帰テスト `coff_bigobj_emits_and_links_above_standard_section_limit`（65,536 関数 + 弱関数 + 弱グローバルにより弱リーダーをセクション番号 65,536 超に配置した COFF BigObj 生成・`high_number >= 1` 連想 COMDAT 検証・スレッド数決定性・Windows x86-64 での標準 COFF との COMDAT 統合およびホスト強定義上書きのリンク実行）を追加した。
- **検証結果（Windows x86-64）**:
  - `benchmarks/build/generate.mjs` の 1,000 モジュール純粋ライブラリ（`syn1000-lib`）に対する `tsuzuri build ... --backend fast -O0 --emit object --no-cache --no-kg`: 104,089 セクション・166,204 シンボル・16,423,400 バイトの COFF BigObj を正常出力し、`llvm-readobj -h` で検証、`clang` リンク後の実行結果が `--backend llvm` と完全一致（`2582926373213034848`）。
  - `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo clippy --workspace --all-targets --features fast-backend -- -D warnings`: すべて通過。
  - `cargo nextest run --locked --workspace --features fast-backend`: 4,084 件通過（0 件失敗、4 件スキップ）。
  - `node tests/fast_backend.mjs target/debug/tsuzuri.exe`: 14 ステップ全通過。
  - `node tests/fast_backend.mjs programs target/debug/tsuzuri.exe`: `same-output=38 same-exports=62 differ=0`。
  - `node tests/windows.mjs target/debug/tsuzuri.exe`: 全項目通過。
  - `node scripts/gen-docs.mjs --check`・`node scripts/check-cli-docs.mjs`・`node scripts/check-pr-ready.mjs`（9 項目）: すべて通過。
- **文書更新**: `docs/architecture/01-overview-and-principles.md`、`docs/architecture/02-build-cache-and-platform.md`、`docs/architecture.md`、`docs/benchmarks.md`、`_features/README.md`、`_perfs/README.md`、`_perfs/_completed/PB25-compiler-binary-pgo-and-bolt.md` を更新（利用者向け仕様・CLI オプション・診断に変更がないため `docs/language.md` および `Tsuzuri-Reference` の変更は不要）。

