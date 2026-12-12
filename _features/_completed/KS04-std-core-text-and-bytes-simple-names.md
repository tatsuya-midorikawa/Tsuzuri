# KS04: `Maybe` / `Result`・文字列・バイト列・I/O バッファモジュールの関数名シンプル化と重複排除

| 項目 | 内容 |
| --- | --- |
| ID | KS04 |
| 優先度 | P1（日常的に頻出する基本値・テキスト・バイナリ処理 API から説明的接尾辞とモジュール名重複を除去する） |
| 規模 | L |
| 依存 | KS03 |
| 後続 | KS05 |
| 状態 | done（2026-12-13。11 モジュール 112 旧関数名の改名と `String.char_count` → `String.len` 統合、8 組み込みと内部フック同期、`E1040` 1 ラウンド自動移行を完了） |
| 起票 | 2026-12-11（[GUIDE D-70](../GUIDE.md#d-70-linux-kernel-coding-style-準拠と標準ライブラリ関数名のシンプル化重複排除ks01ks06)。HEAD `434b917f` で確認） |
| 承認 | 承認済み（2026-12-11、D-70。改名一覧および `docs/stability.md` の「既知の例外」扱いを承認） |
| 改善する劣位 | `Maybe.default_value`（13文字）、`ByteWriter.slice_write_json_escaped_bytes`（30文字・`ByteWriter` に `write_` と `_bytes` が重複）、`Bytes.find_byte`／`trim_ascii`（`Bytes` に `_byte` が重複）、`ZString.to_string`／`ZUtf8String.to_utf8string`、`String.char_count`（`length` と完全重複）など、冗長・重複した名前が多い |
| 手本にする既存実装 | KS03（`renamed_std_function` による `E1040` + `tsuzuri fix`）、NS05（`--warn unwrap` の `Result.get_error` 検出）、G35（`complexity:String` 生成ブロック） |
| 主な影響ファイル | `std/Maybe.tc`, `std/Result.tc`, `std/String.tz`, `std/Utf8String.tz`, `std/ZString.tz`, `std/ZUtf8String.tz`, `std/Bytes.tz`, `std/SmallBytes.tz`, `std/ByteWriter.tz`, `std/BufIo.tz`, `std/Json.tz`, `src/check/builtins.rs`, `src/check/checker_expr.rs`, `src/constants.rs`, `src/derive.rs`, `src/find.rs`, `src/hints.rs`, `src/llvm_strings.rs`, `src/ranges.rs`, `tests/std_argument_order.rs`, `tests/std_examples.rs`, `tests/std_tags.rs`, `tests/removed_features.rs`, `docs/stability.md`, `docs/language/03-types-and-memory.md`, `docs/language/05-control-and-expressions.md`, `docs/language.md`, `guide/card.md`, `guide/language.md` |

## 実装者向け早見

1. **範囲**: `Maybe`, `Result`, `String`, `Utf8String`, `ZString`, `ZUtf8String`, `Bytes`, `SmallBytes`, `ByteWriter`, `BufIo`, `Json` の公開関数名をシンプル化し、モジュール名との意味重複を解消する。コンパイラ組み込み関数（`String.from_code_units` 等）と内部フック（`src/derive.rs`, `src/constants.rs`, `src/ranges.rs`, `--warn unwrap`）を同期し、全旧名を `E1040`（`renamed_std_function`）＋ `tsuzuri fix` に登録する。
2. **触ってはいけない**: `string`（UTF-16）・`utf8string`（UTF-8）の表現とコンパクト文字列（`TSUZURI_STRINGS=compact`）の意味論・最適化経路、D-59 の引数順序、`String.slice` の `llvm_strings.rs` フック、`Json` の `derive` 用プロトコル関数（`decode_field`, `case_index`）の引数順序。
3. **最初に読む**: ① [GUIDE D-70](../GUIDE.md#d-70-linux-kernel-coding-style-準拠と標準ライブラリ関数名のシンプル化重複排除ks01ks06)、② `src/derive.rs`（`Result.is_error` / `Result.get_error` 参照箇所）、③ `src/constants.rs`・`src/ranges.rs`・`src/llvm_strings.rs`（`String.*` / `Utf8String.*` 参照箇所）、④ `tests/std_argument_order.rs` の `ByteWriter` / `Bytes` / `String` / `Utf8String` エントリ。
4. **完了の見分け方**: 旧名の参照が `E1040` テスト・説明以外で 0 件になり、`TSUZURI_STRINGS=compact` を含む全文字列スイート・T2・`gen-docs.mjs --check`・`check-guide.mjs`・`check-pr-ready.mjs` が通る。

## 目的

1. パイプラインで頻出する `Maybe` / `Result` のフォールバック・エラー操作を最短の語彙（`Maybe.or 0`, `Result.map_err f`）にする。
2. `ByteWriter`（全関数で `write_` 重複）、`Bytes`（`_byte`・`_ascii` 重複）、`ZString` / `ZUtf8String`（型名重複）、`BufIo`（`_buf` 重複）から冗長語を一掃し、`String.char_count` と `String.length` の二重定義を `String.len` 1 つに統合する。

## 着手条件と停止条件

### 着手条件

- KS03 が `done`（`renamed_std_function` 基盤が稼働していること）。

### 停止条件

- **S1**: `TSUZURI_STRINGS=compact` で `String.of_u16` / `String.to_u16` や `String.len` の最適化・拡縮経路が外れ、生成 IR またはテスト結果が退行する。
- **S2**: `--warn unwrap`（NS05、`W1011`）が新しい `Result.err` を検出しなくなる。
- **S3**: `deriving`（`Encode` / `Decode` 等、`src/derive.rs`）が生成するコードが旧名 `Result.is_error` / `Result.get_error` を呼んで `E1040` になる。

## 現状（HEAD `434b917f` で確認）

- コンパイラ内部（`src/`）で文字列一致により認識されている対象関数:
  - `Result.is_error`, `Result.get_error`: `src/derive.rs`, `src/main.rs`, および `--warn unwrap` 検査箇所。
  - `Maybe.default_value`: `src/stdlib.rs`（単体テスト等）。
  - `String.length`（11 ファイル: `checker_expr.rs`, `constants.rs`, `find.rs`, `hints.rs` 等）、`String.from_code_units` / `String.to_code_units`（`builtins.rs`, `constants.rs`, `llvm_strings.rs`）。
  - `Utf8String.length`（`constants.rs`, `ranges.rs`）、`Utf8String.from_string`（`builtins.rs`）。
  - `Bytes` の組み込み（`Bytes.find_byte`, `Bytes.rfind_byte`, `Bytes.find_slice`, `Bytes.rfind_slice`: `builtins.rs`）。
- `String.char_count`（`std/String.tz:122`）と `Utf8String.char_count`（`std/Utf8String.tz`）:
  - `String.char_count` は `text.length` をそのまま返すだけの `String.length` の完全重複関数。一方 `Utf8String.char_count` は UTF-8 スカラー数を数える別機能（バイト長 `Utf8String.len` とは異なる）なので区別が必要（仕様 1 参照）。

## 変えてはいけない意味

- プロパティ構文 `s.length`・`xs.length`（フィールドアクセス構文自体は言語仕様の組込みプロパティであり、本チケットの対象はモジュール関数 `String.len` 等である点に注意。プロパティ構文を変える場合は別チケットとする）。
- D-59 の対象末尾規則（特に `String`・`Utf8String` の末尾仮引数名 `text` / `parts`、`Bytes` の末尾仮引数名 `bytes`）。
- 大文字始まりの関数名禁止（`ByteWriter` の大文字 16 進は `HEX` ではなく小文字 `hex_up` とする）。

## 仕様

### 1. 確定した改名表

| モジュール | 旧関数名 → **新関数名** | 備考 |
| --- | --- | --- |
| `Maybe` | `default_value` → **`or`**, `default_with` → **`or_fn`** | 他の 11 関数は維持 |
| `Result` | `default_value` → **`or`**, `default_with` → **`or_fn`**, `is_error` → **`is_err`**, `get_error` → **`err`**, `map_error` → **`map_err`** | `--warn unwrap` の対象も `Result.err` に更新 |
| `String` | `length` → **`len`**, `char_count` → **`len`**（統合廃止、`FLOORS` 21 → 20）, `starts_with` → **`has_pfx`**, `ends_with` → **`has_sfx`**, `to_ascii_lower` → **`lower`**, `to_ascii_upper` → **`upper`**, `from_code_units` → **`of_u16`**, `to_code_units` → **`to_u16`** | `Char.of_u16` / `to_u16` と対称化 |
| `Utf8String` | `length` → **`len`**, `char_count` → **`count_chars`**（または `scalars`、`len` はバイト数のため維持分離）, `starts_with` → **`has_pfx`**, `ends_with` → **`has_sfx`**, `to_ascii_lower` → **`lower`**, `to_ascii_upper` → **`upper`**, `from_string` → **`of_str`**, `empty_decoder` → **`decoder`**, `decoder_has_pending` → **`has_pending`** | 型名 `string` / `decoder` 重複の排除 |
| `ZString` / `ZUtf8String` | `ZString.to_string` → **`ZString.str`**, `ZUtf8String.to_utf8string` → **`ZUtf8String.utf8`** | モジュール名自身の反復を排除 |
| `Bytes` | `find_byte` → **`find`**, `find_byte_from` → **`find_from`**, `rfind_byte` → **`rfind`**, `find_slice` → **`find_sub`**, `rfind_slice` → **`rfind_sub`**, `split_once_byte` → **`split_byte`**, `rsplit_once_byte` → **`rsplit_byte`**, `starts_with` → **`has_pfx`**, `ends_with` → **`has_sfx`**, `eq_ignore_ascii_case` → **`eq_fold`**, `starts_with_ignore_ascii_case` → **`has_pfx_fold`**, `trim_ascii` → **`trim`**, `trim_ascii_start` → **`trim_start`**, `trim_ascii_end` → **`trim_end`**, `parse_i64_ascii` → **`parse_i64`**, `parse_u64_ascii` → **`parse_u64`**, `parse_u64_hex_ascii` → **`parse_hex`**, `read_i64_ascii` → **`read_i64`**, `read_u64_ascii` → **`read_u64`**, `read_u64_hex_ascii` → **`read_hex`**, `write_i64_ascii` → **`put_i64`**, `write_u64_ascii` → **`put_u64`**, `write_u64_hex_lower_ascii` → **`put_hex`**, `write_u64_hex_upper_ascii` → **`put_hex_up`**, `ascii_digits_i64` → **`digits_i64`**, `ascii_digits_u64` → **`digits_u64`**, `ascii_hex_digits_u64` → **`hex_digits`** | `Bytes` 内の `_byte`・`_ascii` 重複を解消 |
| `SmallBytes` | `of_bytes` → **`of`**, `to_bytes` → **`to_array`**, `inline_capacity` → **`inline_cap`**, `length` → **`len`**, `capacity` → **`cap`** | `SmallBytes` 内の `_bytes` 重複を排除 |
| `ByteWriter` | `write_byte` → **`u8`**, `write_bytes` → **`put`**, `write_i64` → **`i64`**, `write_u64` → **`u64`**, `write_f64` → **`f64`**, `write_f64_fixed` → **`f64_fixed`**, `write_string` → **`str`**, `write_utf8` → **`utf8`**, `write_hex_lower` → **`hex`**, `write_hex_upper` → **`hex_up`**, `write_json_escaped_bytes` → **`json_esc`**, `write_json_escaped_string` → **`json_esc_str`**, `write_json_escaped_utf8` → **`json_esc_utf8`**, `write_html_escaped_bytes` → **`html_esc`**, `write_html_escaped_string` → **`html_esc_str`**, `write_html_escaped_utf8` → **`html_esc_utf8`**, `write_url_encoded` → **`url_enc`**, `decode_url_into` → **`url_dec_into`**; スライス書込み版 `slice_writer` → **`buf`**, `slice_as_bytes` → **`buf_bytes`**, `slice_written` → **`buf_len`**, `slice_remaining` → **`buf_rem`**, `slice_write_*` → **`buf_u8`**, **`buf_put`**, **`buf_i64`**, **`buf_u64`**, **`buf_f64`**, **`buf_f64_fixed`**, **`buf_str`**, **`buf_utf8`**, **`buf_hex`**, **`buf_hex_up`**, **`buf_json_esc`**, **`buf_html_esc`**, **`buf_url_enc`** | `ByteWriter` の `write_` / `_bytes` 重複（最長30文字）を完全解消 |
| `BufIo` | `fill_buf` → **`fill`**, `reader_capacity` → **`rcap`**, `reader_inner` → **`rinner`**, `reader_inner_mut` → **`rinner_mut`**, `reader_into_inner` → **`into_rinner`**, `reader_with_capacity` → **`reader_cap`**, `writer_capacity` → **`wcap`**, `writer_buffered` → **`wlen`**, `writer_inner` → **`winner`**, `writer_inner_mut` → **`winner_mut`**, `writer_into_inner` → **`into_winner`**, `writer_into_parts` → **`into_wparts`**, `writer_with_capacity` → **`writer_cap`**, `cursor_position` → **`pos`**, `cursor_remaining` → **`rem`** | `BufIo` の `_buf` と長い型名接頭辞を整理 |
| `Json` | `write_json` → **`put_raw`**, `to_utf8string` → **`to_utf8`**, `to_utf8string_pretty` → **`to_utf8_pretty`**, `serialize_pretty` → **`encode_pretty`** | `Json.write_json` の `Json` 重複を排除 |

## 設計

1. **組み込みとコンパイラフックの同時更新**:
   - `Builtin::name`（`src/check/builtins.rs`）の `"String.from_code_units"` → `"String.of_u16"`, `"String.to_code_units"` → `"String.to_u16"`, `"Utf8String.from_string"` → `"Utf8String.of_str"`, `"Bytes.find_byte"` → `"Bytes.find"`, `"Bytes.find_byte_from"` → `"Bytes.find_from"`, `"Bytes.rfind_byte"` → `"Bytes.rfind"`, `"Bytes.find_slice"` → `"Bytes.find_sub"`, `"Bytes.rfind_slice"` → `"Bytes.rfind_sub"` を更新する。
   - `grep -rn "from_code_units\|to_code_units\|String\.length\|Utf8String\.length\|get_error\|is_error" src/` で全フック（`src/llvm_strings.rs`, `src/constants.rs`, `src/ranges.rs`, `src/derive.rs`, `src/hints.rs`, `src/find.rs`, `--warn unwrap` 検査）を漏れなく更新する。
2. **`FLOORS` と生成ブロック**:
   - `tests/std_examples.rs` の `("String", 21)` を `("String", 20)` に更新し、`char_count` 統合の理由コメントを添える。
   - `node scripts/gen-docs.mjs` を実行して `docs/language.md` の `complexity:String` ブロックを再生成する。

## 実装手順

### 手順 1: `src/` 組み込み・フックおよび `std/` 対象 11 モジュールの改名と `E1040` 登録

- **変更**: 対象 `std/` 11 ファイル, `src/check/builtins.rs`, `src/check/checker_expr.rs`, `src/constants.rs`, `src/derive.rs`, `src/llvm_strings.rs`, `src/ranges.rs`, `src/hints.rs`, `src/find.rs`, `tests/std_examples.rs`, `tests/removed_features.rs`
- **確認**:
  ```sh
  cargo nextest run --locked --test std_argument_order --test std_examples --test std_tags --test removed_features
  ```

### 手順 2: リポジトリ全体の呼び出し箇所更新（`tsuzuri fix` 活用）とコンパクト文字列検証

- **変更**: 他 `std/*.tz`, `tests/**`, `examples/**`, `benchmarks/**`, `guide/**`, `vsc/**`
- **確認**:
  ```sh
  cargo build --locked
  target/debug/tsuzuri test --doc std
  node scripts/slot.mjs -- cargo nextest run --locked --workspace
  TSUZURI_STRINGS=compact node tests/features.mjs target/debug/tsuzuri strings
  ```

### 手順 3: `docs/`・`guide/`・`Tsuzuri-Reference` の同期と最終ゲート

- **変更**: `docs/stability.md`, `docs/language/{03-types-and-memory,05-control-and-expressions}.md`, `docs/language.md`, `guide/{card,language}.md`, `Tsuzuri-Reference` 対応ページ
- **確認**:
  ```sh
  node scripts/gen-docs.mjs --bin target/debug/tsuzuri
  TSUZURI_BIN=target/debug/tsuzuri node scripts/check-guide.mjs
  node scripts/check-cli-docs.mjs --bin target/debug/tsuzuri
  node scripts/check-pr-ready.mjs
  ```

## テスト計画

- `tests/removed_features.rs`: 全旧名の `E1040` と `tsuzuri fix` 自動変換（組み込みから変わった `String.from_code_units` 等を含む）。
- `--warn unwrap` のテスト（`tests/warn_unwrap.rs` 等）で `Result.err` が `W1011` を出すこと。
- `TSUZURI_STRINGS=utf16` および `TSUZURI_STRINGS=compact` での文字列 E2E スイート（native / WASM × `-O0` / `-O3`）。

## ドキュメント

- `docs/stability.md`, `docs/language.md`（`complexity:String` 生成表を含む）, `guide/card.md`, `guide/language.md`, `Tsuzuri-Reference` の該当 11 モジュールページ。

## 受け入れ条件

- [x] 11 モジュールの全対象関数が仕様 1 の新名で動作し、旧名はすべて `E1040` + `tsuzuri fix` で 1 ラウンド変換される。
- [x] `ByteWriter` の `write_` / `_bytes`、`Bytes` の `_byte` / `_ascii`、`ZString.to_string` 等の意味重複が解消されている。
- [x] `TSUZURI_STRINGS=compact`・`--warn unwrap`・`deriving`・`const` 評価が退行なく通る。
- [x] T2 全テスト・`gen-docs.mjs --check`・`check-guide.mjs`・`check-pr-ready.mjs` が通過する（共有ホットスポット合成 `gen-docs.mjs`・`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_features/GUIDE.md` および `Tsuzuri-Reference` 同期はバッチトレイン Phase 2 統合で実施）。

## 落とし穴

- `ByteWriter` に `def i64`・`def u64`・`def f64`・`def str` を定義するとき、`ByteWriter.tz` のファイル内部で型位置以外に無修飾の `i64` 等は式に出ないが、後続 KS06 で無修飾組み込み `str`（旧 `to_string`）を導入する際、`ByteWriter.tz` や `ZString.tz` 内部で無修飾 `str` を呼ぶと自身の `def str`（`local_function`）に解決される。`ByteWriter.tz` / `ZString.tz` 内部では文字列化に `Display.display` または文字列補間 `$"..."` を使うようにしておく。
- `@see` タグ（`std/Vec.tz` や `std/String.tz` 等の `/// @see Module.fn`）が旧名を指していると `tests/std_tags.rs` と `gen-docs.mjs` が失敗するため、`@see` も同時に新名へ更新する。

## 対象外

- コレクション（`Array`, `Vec`, `List`, `Map`, `HashMap`, `PriorityQueue` 等）と `Fft` / `ObjC`（KS05 で実施）、`IO` と無修飾組み込み（KS06 で実施）。

## 決定事項

- **D1**: `String.char_count` は `String.len` と完全に同一であるため `String.len` に統合し、`Utf8String` のスカラー数計数のみ別名 `Utf8String.count_chars` で残す（D-70）。

## 実装と検証（2026-12-13）

- 対象 11 モジュール（`Maybe`, `Result`, `String`, `Utf8String`, `ZString`, `ZUtf8String`, `Bytes`, `SmallBytes`, `ByteWriter`, `BufIo`, `Json`）の全 112 旧関数名を改名し、`String.char_count` を `String.len` へ統合（`FLOORS` 21 → 20）。コンパイラ組み込み 8 件（`String.of_u16`/`to_u16`, `Utf8String.of_str`, `Bytes.find`/`find_from`/`rfind`/`find_sub`/`rfind_sub`）と全内部フック（`src/derive.rs`, `src/warnings.rs`, `src/constants.rs`, `src/const_rules.rs`, `src/ranges.rs`, `src/hints.rs`, `src/find.rs`, `src/stdlib.rs`）および `renamed_std_function`（`E1040` + 1 ラウンド `tsuzuri fix`）を同期した。
- 検証結果:
  - `cargo fmt --all -- --check`・`cargo clippy --locked --workspace --all-targets -- -D warnings`: 警告 0 で通過。
  - `target/debug/tsuzuri test --doc std`: 1,883 passed, 0 failed。
  - `cargo nextest run --locked --test suite_stdlib --test suite_frontend`: 923/923 全件通過（新規 `ks04_*` 3 テスト・`warn_unwrap`・`baseline_diagnostics` を含む）。
  - `node tests/compact_strings.mjs target/debug/tsuzuri`: 12 ビルド（`utf16`/`compact` × native/wasm/wasm-simd128 × `-O0`/`-O3`）全通過・未解放確保 0。
  - `node tests/features.mjs target/debug/tsuzuri string_library bytes bytes_search bytes_ascii byte_writer maybe_result json`（`compact` および `TSUZURI_STRINGS=utf16`）および `node tests/strings.mjs target/debug/tsuzuri`: 全件通過。
  - `node tests/ai_cost.mjs target/debug/tsuzuri`: 44 passed, 0 failed。
  - `TSUZURI_BIN=target/debug/tsuzuri node scripts/check-guide.mjs`（9 checked examples, 17 native runs, 2 test projects）および `node scripts/check-cli-docs.mjs --bin target/debug/tsuzuri`（4 checks, 0 failed）通過。
