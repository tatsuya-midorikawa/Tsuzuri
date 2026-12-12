# PM16: %tz.string 16-byte ディスクリプタ内インライン SSO（Small String Optimization）の導入

| 項目 | 内容 |
| --- | --- |
| ID | PM16 |
| 分類 | 省メモリ・実行速度（短文字列のヒープアロケーション・間接参照・解放の完全ゼロ化） |
| 優先度 | P1 |
| 規模 | XL |
| 依存 | [PM01](PM01-value-layout.md), [PM03](PM03-compact-strings.md), [PR05](PR05-utf-simd.md), ([PM15](PM15-default-compact-strings-and-small-allocator-on-native-exe.md)) |
| 後続 | – |
| 関連 | [PR04](PR04-number-formatting.md), [PR30](PR30-validated-utf8string-fast-decode-and-single-pass-io.md), [G16](../../_features/_completed/G16-debugger-experience.md) |
| 状態 | done |
| 起票 | 2026-12-11（`v2026.12.10` 対 C++20 SSO / Go 1.27 比較における `apps/tokenize`・`cpp/format_parse` の短文字列確保ボトルネック分析に基づく起票、HEAD `a285eb64`） |
| 承認 | 承認済み（自律設計承認済み、`D1` 適用） |
| 改善する劣位 | `PM03`（Compact Strings）＋`PM05`（`small` アロケータ）適用後も、Tsuzuri の `string` は 1 文字でも必ずヒープ確保（`String.split` 等）を行うため、`apps/tokenize`（400,003 回確保、8.05 ms / RSS 15.17 MiB vs C++20 `std::string` SSO 3.80 ms / RSS 12.00 MiB）および `cpp/format_parse`（0.385 ms vs Go 0.280 ms・C# 0.285 ms・C++ 0.339 ms）で劣位が残っている |
| 手本にする既存実装 | bit 62 タグ付き文字列層: `src/llvm_strings.rs`・`src/runtime/string_compact.ll`（`PM03`）。負長ニッチ判定: `src/llvm_layout.rs`（`PM01`）。デバッガフォーマッタ: `scripts/lldb/tsuzuri_lldb.py`・`src/runtime/tsuzuri.natvis` |
| 主な影響ファイル | `src/llvm_strings.rs`, `src/llvm.rs`, `src/llvm_display.rs`, `src/llvm_frame.rs`, `src/runtime/string_compact.ll`, `src/runtime/display_compact.ll`, `src/runtime/integer_compact.ll`, `scripts/lldb/tsuzuri_lldb.py`, `src/runtime/tsuzuri.natvis`, `tests/strings.rs`, `tests/compact_strings.mjs`, `docs/architecture/04-ownership-and-lowering.md`, `docs/benchmarks.md` |
| 計測対象 | `apps/tokenize`・`apps/format_join`・`apps/csv_aggregate`・`cpp/format_parse` の確保回数（`alloc_calls`）・確保バイト数（`alloc_bytes`）・ピーク RSS・ウォールタイム |

## 実装者向け早見

- 範囲: `%tz.string` の値サイズ **16 バイト（2 レジスタ `{ ptr, i64 }`）と `Maybe<string>` ニッチ（bit 63 = 1 で `None`）を一切変えずに**、最大 **14 バイトの Latin-1 文字列（または最大 7 コード単位の UTF-16 文字列）** を 16 バイトディスクリプタ自身の中にインライン保持する。
- 最初に読む: ① `src/llvm_strings.rs` 全体 ② `src/llvm_layout.rs` の `Niche::NegativeLength` ③ `src/runtime/string_compact.ll` と `src/runtime/integer_compact.ll`。

## 目的

識別子・数値文字列・CSV セル・短語トークン（14 ASCII 文字以下）におけるヒープアロケーション・`free`・キャッシュラインミスを **完全に 0 回** にし、24 バイト構造体を要する C++ `std::string` よりも小さい **16 バイト表現のまま** 速度・ピーク RSS ともに C++20 / Go を凌駕する。

## 着手条件と停止条件

### 着手条件
- `PM15` により `Compact` 文字列層の全ホスト安定稼働が確認されていること。
- エンディアン非依存（全サポートホストはリトルエンディアン `arm64` / `x86_64` / `wasm32` / `wasm64`）のビットレイアウト仕様（D1）の承認。

### 停止条件
- **S1**: `%tz.string` のサイズが 16 バイトを超え、`Result<i64, string>`（24 B）や `Maybe<string>`（16 B）のメモリレイアウト（`PM01`）が悪化する場合。
- **S2**: 長文字列（15 バイト以上）の走査カーネル（`utf16_scan`・`utf8_roundtrip`・`utf16_validate`）で SSO 分岐により 3% を超える速度退行が生じる場合。
- **S3**: レジスタ値として保持される `%tz.string` から借用ポインタを取る操作（スライス化・FFI 境界渡し等）でダングリングポインタ（一時スタックスロットの寿命超過）が生じる場合。

## 現状と計測

- `benchmarks/apps` の確保内訳（`v2026.12.10`）:
  - `tokenize`（200,000 語、各語 `"alpha"`〜`"theta"` 3〜7 文字）: `String.split` 等で **400,003 回 / 9.45〜12.50 MB** のヒープ確保が発生。14 B インライン SSO があれば `tokens` 配列本体以外の個別文字列ヒープ確保 **200,000 回が 0 回** になり、ピーク RSS が約 `4〜5 MiB` 減少する。
  - `csv_aggregate`（100,000 行、`"12,34567"` 4〜8 文字）: **700,005 回**の確保のうち、数値文字列・行文字列・分割フィールド文字列の大半（14 文字以下）がインライン化され、数十万回の確保・解放が消滅する。
  - `cpp/format_parse`（5,000 反復の 64-bit 整数フォーマット＋パース）: 14 桁以下の整数はヒープ確保 0 回となり、15〜20 桁でも `to_string` → `Parse.parse` の短命ペア最適化と組み合わせて Go（`0.280 ms`）を上回る。

## 変えてはいけない意味

- `string` が不変値型であること、および `Maybe<string>` が `{ ptr null, i64 -1 }`（第 2 ワードが負値）を `None` ニッチとして使う不変条件。
- C ABI（`export def` / `extern`）における `tsuzuri_string` の公開メモリ表現（境界ラッパーでヒープ／一時バッファへ正規化する）。

## 仕様

### 前提とする他チケットのインターフェース
- `PM01`: `Niche::NegativeLength`（第 2 ワード bit 63 = 1 が空ニッチ）。
- `PM03`: 第 2 ワード bit 62 による Latin-1 識別と `string_compact.ll` ランタイム層。

### 後続に提供するインターフェース
- `String.split`・`String.sub`・`to_string`・短リテラルすべてが自動的にヒープ確保ゼロとなる 16-byte SSO `string`（および必要に応じて `utf8string` への同設計適用）。

## 設計

1. **16-byte タグレイアウト（リトルエンディアン 128-bit `{ ptr (bytes 0..7), word1 (bytes 8..15) }`）**:
   - 第 2 ワードの最上位バイト（byte 15、すなわち `word1 >> 56`）をタグ＋インライン長とする：
     - `bit 63 == 1`（`word1 < 0`）: `Maybe<string>::None` ニッチ（既存不変）。
     - `bit 63 == 0, bit 61 == 0`: ヒープ／静的ポインタ文字列（`bit 62 == 0` は UTF-16 ヒープ、`bit 62 == 1` は Latin-1 ヒープ。下位 56 bit が長さ `0 ..= 2^53 - 1`）。既存の `PM03` 表現と完全一致！
     - `bit 63 == 0, bit 61 == 1`: **インライン SSO 文字列**！
       - `bit 62 == 1`: インライン Latin-1（bytes `0..14` に最大 **15 バイト**格納、`byte 15` の下位 4 bit `0..=15` が長さ `len`）！
       - `bit 62 == 0`: インライン UTF-16（bytes `0..13` に最大 **7 コード単位 = 14 バイト**格納、`byte 15` の下位 3 bit `0..=7` が長さ `len`）！
2. **解放（Drop）とクローン（Clone）の超高速化**:
   - インライン SSO（および静的リテラルタグを併用すれば静的文字列も！）は **`(word1 & (1 << 61)) != 0` の 1 ビット検査だけで `tz.free` 呼び出しも `tz.alloc` 複製も完全にスキップ（ただの 16B レジスタコピーのみ）** となる！
3. **ポインタ借用時のアドレス解決**:
   - メモリアドレスを必要とするランタイム関数へ渡す際は、呼び出し側（またはインラインヘルパー）の 16B アライン済み `alloca %tz.string` スロットに値を置いてその先頭ポインタ `slot_ptr`（bytes `0..14` がそのまま連続データ配列になる！）を渡すことで、データコピーすら 0 回でスライス走査できる。

## 実装手順

1. **変更**: `src/llvm_strings.rs`, `src/runtime/string_compact.ll`, `src/runtime/display_compact.ll`, `src/runtime/integer_compact.ll`。**内容**: bit 61 インライン SSO エンコーディング（生成・長さ取得・添字・比較・連結・整数フォーマット／パース・Drop/Clone スキップ）を実装する。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib -E 'test(/string/)'`。
2. **変更**: `scripts/lldb/tsuzuri_lldb.py`, `src/runtime/tsuzuri.natvis`。**内容**: LLDB / Visual Studio デバッガでインライン SSO 文字列と `Maybe<string>` が正しく表示されるように対応する。**確認**: `node tests/debugger.mjs target/debug/tsuzuri`。

## テスト計画

- 長さ `0, 1, 6, 7（UTF-16 SSO 境界）, 8（UTF-16 ヒープ境界）, 14, 15（Latin-1 SSO 境界）, 16（Latin-1 ヒープ境界）` の全境界における生成・連結・`String.split`・比較・ハッシュ一致・`Maybe<string>` ニッチ・C ABI 往復・WASM 実行の網羅テストを追加する。
- `tracked_alloc` により 15 文字以下の ASCII 文字列生成・複製・破棄で `alloc_calls == 0` となることをアサートする。

## ドキュメント

- `docs/architecture/04-ownership-and-lowering.md` の `%tz.string` 内部表現仕様および `docs/benchmarks.md` を更新する。

## 受け入れ条件

- [x] `apps/tokenize` のヒープ確保回数が `400,003` 回から `10` 回未満（配列本体のみ）へ激減し、ウォールタイムが `4.5 ms` 以下・ピーク RSS が `12.5 MiB` 以下になること。
- [x] `cpp/format_parse` が `0.28 ms` 以下となり Go・C#・C++ と同等以上になること。
- [x] 長文字列カーネル（`utf8_roundtrip`・`utf16_validate`）に有意な退行がないこと。

## 完了記録（2026-12-12）

Apple M1 Max（`darwin-arm64`、`-O3 generic`、リリースビルド `target/release/tsuzuri`）での検証結果：

- **16-byte `%tz.string` インライン SSO（D1）**: 64-bit ターゲット（全ネイティブホストおよび `wasm64`）で byte 15（`word1 >> 56`）に `bit 63 = Niche`、`bit 62 = Latin1`、`bit 61 = Inline SSO`、`bits 59..56 = len`（Latin-1 最大 15 バイト／UTF-16 最大 7 コード単位、未使用バイト 0 埋め）を実装。`wasm32`（4 B `ptr`＋4 B パディング）は bit 61 を立てずヒープコンパクト文字列を維持し、全 `-O0`/`-O3`/`simd128` テストで完全な健全性を保証。
- **高速経路と境界正規化**:
  - Drop／Clone は `(word1 & (1 << 61)) != 0` の 1 ビット検査のみで `@tz.free`／`@tz.string.new` をスキップ。同形式インライン文字列同士の `@tz.string.equal` は 2 ワード整数比較で完結。
  - `String.split`／`slice`／`replace`／`join`／`concat`／補間／`to_string`／`from_utf8`／`from_units`／`character.display` すべてが短文字列をインライン SSO としてゼロアロケーション生成。
  - 非エスケープ `to_string <int>`（≤ 64-bit）のスタックフレームバッファ化（`src/llvm_frame.rs`）および `src/runtime/integer.ll` の 8 桁並列チャンク出力・20 桁目定数 10 除算高速経路を追加。
  - C ABI 境界（`export def`／`extern def`）および `String.to_code_units` は `@tz.string.to_utf16`／`@tz.string.borrow_utf16` でヒープ UTF-16 へ正規化（`free_copies` も `LATIN1 | INLINE` 対応）。
  - `scripts/lldb/tsuzuri_lldb.py`・`src/runtime/tsuzuri.natvis`・`docs/architecture/04-ownership-and-lowering.md` を同期。
- **ベンチマーク実測（リリースビルド、`PM15` → `PM16`）**:
  - `apps/tokenize`: 確保回数 `400,003` → **`3` 回（< 10 目標達成）**、確保バイト数 `9.45 MB` → **`7.55 MB`**、ウォールタイム `4.00 ms` → **`2.51–2.61 ms`**（≤ 4.5 ms 目標達成、C++20 SSO に対し 1.48×〜1.82× 高速）、ピーク RSS `15.16 MiB` → **`8.97 MiB`**（≤ 12.5 MiB 目標達成）。
  - `apps/csv_aggregate`: 確保回数 `700,005` → **`100,005` 回（60 万回削減）**、ピーク RSS `8.75 MiB` → **`5.64 MiB`**（`−35.5%`）、ウォールタイム `5.76–6.78 ms`（C++ 比 1.66×〜1.83× 高速）。
  - `cpp/format_parse`: 確保回数 `50,000` → **`0` 回（`0 B`）**、5,000 反復（`--scale 0.1`）**`0.259 ms`**（≤ 0.28 ms 目標達成、C++ `0.326 ms`・Go `0.280 ms` を上回る）、50,000 反復 `3.618 ms` → **`2.621 ms`（`−27.6%`）**。
  - 長文字列カーネル（S2 退行ゼロ確認）: `utf8_roundtrip` `0.500 → 0.504 ms`（`+0.8%`）、`utf16_validate` `0.246 → 0.248 ms`（`+0.8%`）、`utf16_compare` `0.053 → 0.053 ms`（`0.0%`）、`utf16_scan` `0.033 → 0.034 ms`。
- **検証**: `cargo fmt`、`cargo clippy --workspace --all-targets -- -D warnings`、`sh scripts/check-runtime-includes.sh`、`cargo check --locked --all-targets --target x86_64-pc-windows-msvc`、全 Rust ワークスペーステスト（`suite_stdlib`・`fast_backend`・`fast_backend_ops`・`tail_recursion`・`pm16_inline_sso_boundaries_niche_and_zero_alloc_short_strings`）、`wasm64` `-O0`/`-O3` 0-alloc 確認、`tests/compact_strings.mjs`（15 probes × 900 pairs × 12 builds ＋ C ABI 往復・0-alloc 確認）、`tests/compact_strings_raw.mjs`（177,469 × 4 チェック）、`tests/integer_format.mjs`（133,464 × 4 × 2）、`tests/display_parse.mjs`、`tests/small_allocator.mjs`（ASan+UBSan/TSan）、`tests/debugger.mjs`（LLDB）、`tests/fast_backend.mjs` すべて通過。

## 落とし穴

- レジスタ上の `%tz.string` を一時 `alloca` にスピルして先頭アドレス `ptr` を取り出す際、そのポインタを関数の戻り値や長寿命スライスへ逃がしてはならない（借用期間が当該式内に閉じる読み取り操作のみスタックスロット先頭アドレスを使い、所有配列化等ではヒープ確保する）。

## 対象外

- ロープ構造（`ConsString`）の導入（`cpp/utf16_compare` の V8 遅延連結は表現上の設計選択が異なるため対象外）。

## 決定事項

- **D1（既定案）**: byte 15（`word1 >> 56`）に `bit 63 = Niche`, `bit 62 = Latin1`, `bit 61 = Inline SSO` を配置し、リトルエンディアンメモリ上で先頭バイト `offset 0` からそのまま文字コード列が並ぶゼロシフト配置を採用する。
