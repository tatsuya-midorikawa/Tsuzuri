# W47: Windows x86-64 `--backend fast` の大規模オブジェクト出力が COFF BigObj 形式で `invalid COFF string table offset` になる

| 項目 | 内容 |
| --- | --- |
| ID | W47 |
| 優先度 | P3（通常規模や CGU 分割ビルドでは発生しないが、単一 COFF オブジェクトのセクション数が標準 COFF 上限を超過する大規模プロジェクトで `--backend fast` が `E2002` で失敗する） |
| 規模 | S〜M（`crates/tsuzuri-fast-backend/src/lib.rs` の COFF 弱シンボル後処理が標準 16-bit COFF ヘッダのみを前提としているため、BigObj ヘッダおよび 20 バイトシンボルレコードに対応する） |
| 依存 | [PB24](../_perfs/_completed/PB24-windows-host-build-velocity-parity.md) |
| 後続 | – |
| 状態 | todo |
| 起票 | 2026-12-05（[PB25](../_perfs/_completed/PB25-compiler-binary-pgo-and-bolt.md) の計測中に発見。HEAD `8e136101`） |
| 承認 | 不要（既存 `--backend fast` COFF 後処理の不具合修正） |
| 主な影響ファイル | `crates/tsuzuri-fast-backend/src/lib.rs`, `tests/fast_backend.rs` |

## 現状

- `crates/tsuzuri-fast-backend/src/lib.rs` は COFF 出力時に `per_function_section(true)` と `per_data_object_section(true)` を有効化する。
- `benchmarks/build/generate.mjs` で生成した 1,000 モジュール（IO なしの純粋ライブラリ構成）を Windows x86-64 で `tsuzuri build <dir> --backend fast -O0 --emit object --no-cache --no-kg` にかけると、単一 COFF オブジェクト内のセクション数が標準 16-bit COFF の上限を超過し、`object::write::coff` が COFF BigObj 形式（56 バイトヘッダ・20 バイトシンボルレコード）を出力する。
- 後段の弱シンボル／COMDAT 書き換え処理（`coff_symbol_name` 等）が標準 COFF ヘッダ（20 バイト）・18 バイトシンボルレコードを前提としてオフセット計算するため、`error[E2002]: the fast backend cannot translate invalid COFF string table offset` で失敗する（500 モジュール以下では正常に成功する）。

## 進め方

1. `crates/tsuzuri-fast-backend/src/lib.rs` の COFF 後処理で、先頭マジック（`Sig1 = 0x0000`, `Sig2 = 0xFFFF`, `Version >= 2` および BigObj クラス ID）を判定し、標準 COFF と COFF BigObj の双方でセクション数・シンボルテーブルオフセット・シンボルレコード幅（18 バイト vs 20 バイト）・セクション番号幅（`i16` vs `i32`）を正しく処理する。
2. 最小再現テスト（セクション数が 65,279 を超える合成 IR または BigObj COFF 後処理の単体テスト）を `tests/fast_backend.rs` に追加し、Windows x86-64 で 1,000 モジュールの `--backend fast -O0 --emit object` が通過することを検証する。

## 受け入れ条件

- [ ] Windows x86-64 で 1,000 モジュールの `--backend fast -O0 --emit object` が COFF BigObj として正常出力され、標準 COFF の既存テストも全件通過する。
- [ ] 回帰テストが `tests/fast_backend.rs` に追加され、T1・T2 が通過する。
