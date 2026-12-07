# D20: バイトスライス直結のゼロ確保 ASCII 整数パース・フォーマット API（`[ubyte]` 版 `atoi` / `itoa`）

| 項目 | 内容 |
| --- | --- |
| ID | D20 |
| 優先度 | P2（RESP・HTTP・JSON・CSV 等のワイヤプロトコルで頻出する数値ヘッダ処理のヒープ確保排除と重複実装解消） |
| 規模 | M |
| 依存 | [D01](D01-display-parse-format.md), [C08](C08-mutable-slices.md), ([PR04](../../_perfs/_completed/PR04-number-formatting.md)) |
| 後続 | – |
| 関連 | [D18](D18-unaligned-byte-word-load-store.md), [D19](D19-utf8string-zero-copy-bytes-and-validation.md), [C14](C14-vec-bulk-extend-and-slice-views.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-redis` を参考にした Redis 実装と `std/Net.tz`・`std/Json.tz`・`std/Cbor.tz` の重複調査から起票） |
| 承認 | 自律決定（2026-12-07。D18 の決定に合わせて `Bytes` モジュールに `std/Bytes.tz` を併設し、符号付き・符号なし 10 進と符号なし 16 進の 13 関数を採用。構文規則・効果・実装方式は末尾「実装と検証」に記録） |
| 改善する劣位 | 標準の `Parse.parse` と `to_string` は UTF-16 `string` 経由でヒープ確保を伴うため、バイト列上のプロトコル実装（および `std` 内部の複数モジュール）が毎回オーバーフロー安全な ASCII 整数変換ループを手書きしている |
| 主な影響ファイル | `std/Bytes.tz`, `src/runtime/integer.ll`, `src/check.rs`, `src/check/builtins.rs`, `src/polymorph.rs`, `src/effects.rs`, `src/pinned_rules.rs`, `src/capabilities.rs`, `src/ownership/call_facts.rs`, `src/llvm.rs`, `src/llvm/emitter_builtins.rs`, `src/stdlib.rs`, `crates/tsuzuri-stdlib/src/lib.rs`, `tests/bytes.rs`, `tests/integers.rs`, `tests/integer_format.mjs`, `tests/fixtures/bytes_ascii/Main.tz`, `tests/features.mjs`, `tests/std_argument_order.rs`, `tests/std_examples.rs`, `docs/language/05-control-and-expressions.md`, `docs/architecture/03-frontend-and-types.md` |

## 目的

バイトスライス `ref [ubyte]` からのヒープ確保ゼロの ASCII 10 進（および 16 進）整数読み取りと、排他バイトスライス `ref mut [ubyte..]` への直接書き出し API を標準ライブラリに提供し、プロトコルパーサ・シリアライザの速度と記述簡潔さ・境界安全性（`i64::MIN` 等）を同時に高める。

## 現状

- `Parse.parse` と `Display`／`to_string` は `string`（UTF-16）を対象としており、`[ubyte]` から直接呼ぶには UTF-8 検証＋UTF-16 変換のヒープ確保が必要になる。
- そのため今回の Redis 実装では、`Command.tz` に桁数計算 `decimal_digits` と書出し `write_decimal_buf`、`Decoder.tz` に `-9223372036854775808` を特別扱いする `parse_signed_decimal_slice` と `parse_length_slice` を計約 110 SLOC 手書きした。
- さらに標準ライブラリ内でも、`std/Net.tz`（`parse_port`・`parse_v4`・`hex_digit_value`）、`std/Json.tz`（`scan_number`・`hex_value`）、`std/Cbor.tz`（`number`）がそれぞれ同種の ASCII 桁走査を個別に持っている。
- 一方、ランタイム（`integer.ll`、[PR04](../../_perfs/_completed/PR04-number-formatting.md)）には既に 2 桁テーブルを用いた高速な 10 進変換ロジックが存在する。

## 仕様（案）

配置先は `Int`（または [D18](D18-unaligned-byte-word-load-store.md) で新設される `Bytes`）とし、標準ライブラリ規約（D-59: 読み取り・書き込み対象のスライスを最後の引数）に従う：

1. **ゼロ確保 ASCII パース（厳格一致版と先頭プレフィックス版）**:
   - スライス全体が厳密に整数のとき `Some value` を返す（空白・`+` 記号の扱い・アンダースコア不可を明記。`Parse` と整合する厳格規則、`i64::MIN = -9223372036854775808` およびオーバーフロー境界を網羅）：
     - `parse_i64_ascii :: ref [ubyte] -> Maybe<i64>`
     - `parse_u64_ascii :: ref [ubyte] -> Maybe<i64u>`
     - `parse_u64_hex_ascii :: ref [ubyte] -> Maybe<i64u>`（大文字・小文字 16 進、`0x` 接頭辞なし、HTTP chunked サイズやエスケープ処理向け）
   - オフセット `start` から連続する数字列を読み、`Some (value, next_offset)` を返すストリームパーサ向け関数（1 桁もないかオーバーフローなら `None`）：
     - `read_i64_ascii :: own i64 -> ref [ubyte] -> Maybe<(i64 * i64)>`
     - `read_u64_ascii :: own i64 -> ref [ubyte] -> Maybe<(i64u * i64)>`
2. **ゼロ確保 ASCII フォーマット**:
   - `ascii_digits_i64 :: own i64 -> i64` / `ascii_digits_u64 :: own i64u -> i64`（符号を含む必要バイト数 `1..=20`、`@no_alloc`・`@no_trap`・`pure` — RESP の事前サイズ計算 `pipeline_size` 等で直接使える）。
   - `write_i64_ascii :: own i64 -> own i64 -> ref mut [ubyte..] -> i64`（位置 `pos` から書き出し、書き込んだ直後のオフセット `pos + written` を返す。スライス残り容量不足や `pos < 0` は `BoundsCheck` でトラップし、トラップ時は 1 バイトも書き換えない。内部は 2 桁テーブルで高速出力）。
   - `write_u64_ascii :: own i64 -> own i64u -> ref mut [ubyte..] -> i64`
3. **効果保証**: すべて `@no_alloc`・`@no_copy`・`@terminates`（パース系・桁数系は `@no_trap`・`pure` も満たす）。

## 設計

1. [D18](D18-unaligned-byte-word-load-store.md) のモジュール名決定と合わせて公開先（`Int` または `Bytes`）を統一する。
2. 2 桁ルックアップテーブルによる書出しと、`u64` 算術を用いた分岐の少ないオーバーフロー安全デコーダを実装する（全 5 ホスト＋WASM で 100% 同一動作）。
3. `std/Net.tz` 等で置き換え可能な内部箇所があれば意味を変えない範囲で共用化する。
4. `docs/language.md`・`Tsuzuri-Reference`・`tests/std_argument_order.rs` を更新する。

## テスト計画

- 境界値（`0`, `-0`, `1`, `-1`, `i64::MAX`, `i64::MIN`, `u64::MAX`、その ±1 のオーバーフロー文字列 `9223372036854775808` / `-9223372036854775809` / `18446744073709551616`、空スライス、符号のみ `"-"B` / `"+"B`、先頭ゼロ、末尾ゴミ文字、20 桁超）を徹底検証する（`tests/display_parse_exhaustive.mjs` のテストケースと照合）。
- `write_*_ascii` の容量ぴったり・1 バイト不足でのトラップ（部分書き込みなし）・全桁数 `1..=20` で `to_string` のバイト列と完全一致することを native・WASM の `-O0`・`-O3` で確認する。
- `Alloc.count` により全関数のヒープ確保が `0` 回であることを検証する。

## 受け入れ条件

- [x] 符号付き・符号なし・16 進のゼロ確保 ASCII バイト列パース／書出し／桁数取得が全境界値で正確に動作する。
- [x] 全関数がヒープ確保 0 回（`@no_alloc`）で動作し、`write_*` の範囲外トラップ時にバッファを汚さない。
- [x] `tests/std_argument_order.rs`・`docs/language.md`（分割章 `docs/language/05-control-and-expressions.md`、統合生成はバッチトレイン統合時に実施）・`Tsuzuri-Reference`（更新対象: `docs/stdlib/encoding/bytes.md`）が更新・通過している。

## 対象外

- 浮動小数点数のバイトスライス直結 Dragonbox / Eisel-Lemire パース・書出し（必要なら別チケットで検討）。

## 実装と検証（2026-12-07）

### 決定事項（自律決定）

1. **公開先は `Bytes` モジュール（オプトイン `std/Bytes.tz`＋D18 組み込みの併存）**: D18 の決定 1 と D-59（バイトスライスを最終引数とする規約）に統一し、`std/Bytes.tz` を `SOURCES`・`OPT_IN` へ登録した（`Bytes` は `RESERVED_MODULES`・`vsc/src/core.ts`・`STD_PAGES` へ登録済み）。
2. **16 進対応を含む 13 関数**: 符号付き 10 進（`parse_i64_ascii`・`read_i64_ascii`・`ascii_digits_i64`・`write_i64_ascii`）、符号なし 10 進（`parse_u64_ascii`・`read_u64_ascii`・`ascii_digits_u64`・`write_u64_ascii`）、符号なし 16 進（`parse_u64_hex_ascii`・`read_u64_hex_ascii`・`ascii_hex_digits_u64`・`write_u64_hex_lower_ascii`・`write_u64_hex_upper_ascii`）を提供した。
3. **構文規則**: 前後空白・アンダースコア `_`・`0x`/`0b` 接頭辞は不可。10 進は省略可能な `+`（符号付きは `-` も可）に続く 1 桁以上の ASCII 数字、16 進は符号なしの `[0-9a-fA-F]+`。先頭ゼロは値が表現範囲内なら受理し（20 桁超も可）、`-0` は符号付きで `0`・符号なしで `None`。範囲外オフセットやオーバーフロー（後続に非数字がある場合も含む）は `None` を返す。
4. **2 桁ルックアップテーブルと単一境界検査書出し**: `src/runtime/integer.ll` に 200 バイトの 2 桁テーブル `@tz.integer.pairs`（`i32` インデックス GEP で native/wasm32 共通）と桁数計算 `@tz.integer.digits_u64` を追加し、`@tz.integer.digits` もテーブル参照へ高速化した。書出し 4 関数は `std/Bytes.tz` 限定の非公開組み込み `Bytes.__write_{i64,u64,u64_hex}_ascii` を介し、必要バイト数を先に計算して 1 回だけ `BoundsCheck` を検証したうえで `integer.ll` へ直接出力する（範囲外時は 1 バイトも書き換えない）。
5. **他モジュール共用化の扱い**: `std/Net.tz` は先頭ゼロ禁止・`+` 禁止の専用構文を持ち、`std/Json.tz` は別レーン（D28/D29）の変更対象と競合を避けるため本チケットでは無変更とした。

### 検証

- `sh scripts/check-runtime-includes.sh`: 69 ファイル通過。
- `cargo fmt --all -- --check`・`cargo clippy --workspace --all-targets -- -D warnings`: 通過。
- `cargo nextest run --locked --lib`: 全件通過（`stdlib::tests` のオプトイン・シャドウ検査・全組み込み監査を含む）。
- `cargo nextest run --locked --test suite_stdlib -E 'test(/^bytes::|^std_argument_order::|^std_examples::|^std_tags::/)'`: 35 件通過（全 13 関数の `@no_alloc`/`@no_copy`/`@no_trap`/`@terminates`/`pure` 検査、IR 決定性、`Alloc.snapshot` による native/WASM × `-O0`/`-O3` ゼロ確保実行確認を含む）。
- `cargo nextest run --locked --test suite_numeric -E 'test(/^integers::/)'`: 5 件通過（`numeric.ll` 共存時の宣言一意性を含む）。
- `target/debug/tsuzuri test --doc std --filter Bytes`: 13 件通過。
- `node tests/integer_format.mjs`: 47,029 format・15,200 spec・71,235 parse・`digits_u64`・4 sweeps が O0/O3/Os/Oz の native/WASM で通過。
- `node tests/features.mjs target/debug/tsuzuri bytes`（392 件）・`bytes_ascii`（537 件、native/WASM × O0/O3 + WASM トラップ時メモリ未変更検証、`TSUZURI_STRINGS=compact` 含む）通過。

