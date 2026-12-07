# D30: `Bytes` のゼロコピー分割・接頭辞／接尾辞・空白除去・SWAR/SIMD 大文字小文字無視 ASCII 比較 API

| 項目 | 内容 |
| --- | --- |
| ID | D30 |
| 優先度 | P2（HTTP リクエスト行・ヘッダ名・クエリ文字列解析の 80〜120 SLOC の手書きバイトスライスループを 1 行のゼロコピー標準呼び出しに置き換える） |
| 規模 | S |
| 依存 | [C03](_completed/C03-slices.md), [D18](_completed/D18-unaligned-byte-word-load-store.md), [D25](_completed/D25-simd-byte-search-memchr-memmem.md) |
| 後続 | – |
| 関連 | [D02](_completed/D02-string-library.md), [D19](_completed/D19-utf8string-zero-copy-bytes-and-validation.md), [PR12](../_perfs/_completed/PR12-flat-array-slice-memcpy-and-memcmp.md), [C19](C19-zero-alloc-value-iterator-protocol.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roux-webserver` の `Http.tz` リクエスト・ヘッダ・クエリ解析におけるバイト列操作ボイラープレートの分析から起票） |
| 承認 | 要確認（`Bytes` モジュール内の関数名と D-59 最終引数命名規約の確定） |
| 改善する劣位 | [D25](_completed/D25-simd-byte-search-memchr-memmem.md) はインデックス `Maybe<i64>` を返す検索のみを扱っており、`String` / `Utf8String` にある `starts_with`・`ends_with`・`trim` のような高水準操作や、`split_once`・大文字小文字無視の ASCII 等値比較（HTTP ヘッダ名照合）が `[ubyte]` スライスに存在しない |
| 主な影響ファイル | `std/Bytes.tz`（[D18](_completed/D18-unaligned-byte-word-load-store.md)）, `tests/std_argument_order.rs`, `tests/std_examples.rs`, `tests/strings.rs`, `docs/language.md`, `docs/architecture.md` |

## 目的

[D18](_completed/D18-unaligned-byte-word-load-store.md) と [D25](_completed/D25-simd-byte-search-memchr-memmem.md) で整備される `Bytes` モジュールの上に、**ヒープ確保ゼロ・コピーゼロ（元の `ref [ubyte]` の借用寿命をそのまま引き継ぐ部分スライス返却）・トラップゼロ** の高水準スライス操作と、HTTP / MIME / DNS 等のネットワークプロトコルで必須となる **SWAR / SIMD 大文字小文字無視 ASCII 比較** を提供する。

## 現状

- `String` と `Utf8String` の `split`・`trim` は**新しいヒープ文字列やヒープ配列を確保してコピーを返す** API であるため、ゼロ確保サーバーのホットパス（HTTP リクエスト行 `GET /catalog?search=x HTTP/1.1`、ヘッダ行 `Content-Length: 4096`、クエリ `datastar=...`）では使えない。
- そのため `roux-webserver` の `Http.tz` では：
  - 区切りバイト（`' '`・`'?'`・`':'`・`'='`・`'&'`）を探して前後スライス `(ref b[0..<i], ref b[i + 1..])` に切り分ける処理
  - OWS（先頭・末尾の `' '` / `'\t'`）のトリム
  - RFC 9110 準拠の ASCII 大文字小文字無視比較（`Connection: close` / `Upgrade: h2c` / `Content-Length`）
  をすべて 1 バイトずつの `while` ループで手書きする必要があり、これだけで約 90 SLOC を費やしていた（対して Rust は `slice.split_once`・`trim_ascii`・`eq_ignore_ascii_case` の各 1 行で書ける）。

## 仕様（案）

すべて標準ライブラリ規約（D-59: 対象の `bytes` / `haystack` を最後の引数。同じ型 `ref [ubyte]` を 2 つ取る関数は最後のパラメータ名を明確に統一）および借用透過規則（返り値のスライスは最後の引数 `bytes` の借用のみを保持し、`prefix` / `needle` の借用は保持しない：A28）に従う：

1. **ゼロコピー分割（元の借用寿命 `'r` を保持するスライス対を返す！）**:
   - `Bytes.split_once_byte :: own ubyte -> ref [ubyte] -> Maybe<(ref [ubyte] * ref [ubyte])>`
     - [D25](_completed/D25-simd-byte-search-memchr-memmem.md) の `Bytes.find_byte` を呼び、最初に見つかった位置 `i` で `(ref bytes[0..<i], ref bytes[i + 1..])` を返す。見つからなければ `None`。
   - `Bytes.rsplit_once_byte :: own ubyte -> ref [ubyte] -> Maybe<(ref [ubyte] * ref [ubyte])>`（`rfind_byte` ベース）
   - `Bytes.split_once :: ref [ubyte] -> ref [ubyte] -> Maybe<(ref [ubyte] * ref [ubyte])>`（引数順: `delimiter` → `bytes`、`find_slice` ベース。返り値の借用は第 2 引数 `bytes` のみから引き継ぐ！）
   - `Bytes.strip_prefix :: ref [ubyte] -> ref [ubyte] -> Maybe<ref [ubyte]>` / `Bytes.strip_suffix`（一致すれば残りのゼロコピースライス `Some`、不一致なら `None`。`if let Some rest = Bytes.strip_prefix "GET "B line` で境界検査なしに書ける！）
2. **接頭辞・接尾辞・ASCII 空白トリム**:
   - `Bytes.starts_with :: ref [ubyte] -> ref [ubyte] -> bool`（長さ比較 1 回＋`@memcmp`）
   - `Bytes.ends_with :: ref [ubyte] -> ref [ubyte] -> bool`
   - `Bytes.trim_ascii :: ref [ubyte] -> ref [ubyte]` / `trim_ascii_start` / `trim_ascii_end`（ASCII 空白 `0x09..=0x0D` および `0x20` を両端から除いたゼロコピー部分スライスを返す）
3. **SWAR / SIMD 大文字小文字無視 ASCII 比較**:
   - `Bytes.eq_ignore_ascii_case :: ref [ubyte] -> ref [ubyte] -> bool`
   - `Bytes.starts_with_ignore_ascii_case :: ref [ubyte] -> ref [ubyte] -> bool`
   - `'A'..'Z'`（`0x41..=0x5A`）と `'a'..'z'`（`0x61..=0x7A`）のみを同一視し、`0x80` 以上の非 ASCII バイトおよび記号（`'['` = `0x5B` と `'{'` = `0x7B` 等、単なる `| 0x20` では誤一致する文字！）は厳密に区別する。
   - 16B SIMD（`Simd.ge` / `Simd.le` による `'A'..'Z'` マスク生成＋`0x20` 加算比較）および端数処理により、1 バイト分岐ループより 4〜8 倍高速に判定する。
4. **効果保証**: すべての関数が `@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`・`pure` を満たす。

## 設計

1. A28 の借用透過性（`split_once` や `strip_prefix` で第 1 引数に一時スライス `"HTTP/1.1"B` を渡しても、返り値が第 2 引数 `line` の寿命だけを持つこと！）を `tests/ownership.rs` で確実に確認して実装する。
2. `std/Bytes.tz` に G34 doc-test と `@complexity` タグを付与し、`tests/std_argument_order.rs`・`docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- 空スライス、区切り文字が先頭・末尾・連続・不在の各ケースで `split_once_byte` / `rsplit_once_byte` / `split_once` / `strip_prefix` / `strip_suffix` / `trim_ascii` が正確であり、`Alloc.count` が `0` であることを native / WASM × `-O0` / `-O3` で検証する。
- `eq_ignore_ascii_case` で `'@'`（`0x40`）vs ``'`'``（`0x60`）、`'['`（`0x5B`）vs `'{'`（`0x7B`）、`0x80..=0xFF` の全 256×256 バイト対真理値表テストおよび 0〜80 バイト長の境界テストを行い、誤一致が **0 件** であることを検証する！

## 受け入れ条件

- [ ] `split_once*`・`strip_prefix` / `strip_suffix`・`starts_with` / `ends_with`・`trim_ascii*`・`eq_ignore_ascii_case` がすべて `@no_alloc`・`@no_trap`・`pure` で動作する。
- [ ] 一時リテラル区切り（`" "B` 等）を渡した際に返り値のスライスが入力バッファの寿命のみを借用する（`E1013` 偽陽性なし）。
- [ ] 全 256×256 バイト対の大文字小文字無視比較網羅テスト・`tests/std_argument_order.rs`・`docs/language.md`・`Tsuzuri-Reference` が通過する。

## 対象外

- Unicode 全般のケースフォールディング（UTF-8 / UTF-16 のロケール非依存 Unicode 正規化は `Unicode` / `String` モジュールの管轄）。
