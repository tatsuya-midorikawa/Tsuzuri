# D28: `std/Json` プルパーサのゼロ確保再利用（`Reader` インプレース更新・`[ubyte]` 直接入力）と重複キー検査の高速化

| 項目 | 内容 |
| --- | --- |
| ID | D28 |
| 優先度 | P1（HTTP クエリ・SSE シグナル・JSON-RPC 等のリクエストごとの JSON 読み取りで発生する数十回のヒープ確保と $O(k^2)$ 重複検査を解消する） |
| 規模 | M |
| 依存 | [D08](_completed/D08-json-serialization.md), [C03](_completed/C03-slices.md), [A13](_completed/A13-exclusive-borrow-fields.md), ([D19](_completed/D19-utf8string-zero-copy-bytes-and-validation.md)), ([D20](D20-ascii-integer-byte-parse-and-format.md)) |
| 後続 | ([D29](D29-direct-streaming-utf8-json-derive.md)) |
| 関連 | [C14](_completed/C14-vec-bulk-extend-and-slice-views.md), [D25](D25-simd-byte-search-memchr-memmem.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roux-webserver` の `/sse` Datastar JSON シグナル解析における `std/Json.reader` のヒープ確保調査と `std/Json.tz` 精査から起票） |
| 承認 | 要確認（新規ゼロ確保プル API のシグネチャと既存 `Json.reader` / `Json.next` との互換維持方針の確定） |
| 改善する劣位 | `std/Json.tz` の `Json.reader` は ① `own utf8string` を要求してネットワークの `ref [ubyte]` スライスを直接読めず、② `Json.next` のたびに `Reader` 値と内部 `Vec` 状態と UTF-16 `string` トークンを新規確保し、③ `Json.parse` の `parse_object` が 0〜1 キーでも `Vec` 2 本を確保して $O(k^2)$ で重複キーを線形走査している |
| 主な影響ファイル | `std/Json.tz`, `tests/json.rs`, `tests/json.mjs`, `tests/std_argument_order.rs`, `docs/language.md`, `docs/benchmarks.md` |

## 目的

[D08](_completed/D08-json-serialization.md) で導入された `std/Json.tz` の RFC 8259 厳格準拠（深さ上限 128・不正サロゲート拒否・重複キー拒否・数値境界）を **100% 維持したまま**、以下の 3 点を改善し、手書きのバイト状態機械を書かなくても標準 `Json` モジュールだけでゼロ確保・最高速の JSON 読み取りを行えるようにする：

1. **バイトスライス `ref [ubyte]` をコピーなしで直接走査し、`ref mut` で状態をインプレース更新・再利用できるゼロ確保プルパーサ API** の提供。
2. **エスケープを含まない JSON キー・文字列・数値トークンのゼロコピー UTF-8 スライス参照**（必要なときだけデコード・整数変換する遅延評価）。
3. **`Json.parse` の `parse_object` / 重複キー検査の高速化**（0〜1 キー時の即時完了、少数キーのオフセット比較、多数キー時のハッシュ索引による $O(k^2) \to O(k)$ 化）。

## 現状

`roux-webserver` 検証の `/sse?datastar=%7B%22delay%22%3A0%7D` ワークロードにおいて、標準ライブラリの `Json.reader` + `Json.next` をそのまま使った場合と `std/Json.tz` の内部実装を精査した結果、以下のボトルネックが確認された：

1. **ネットワーク受信スライス `ref [ubyte]` から `utf8string` へのコピー確保**:
   - URL デコード済みのスタック／再利用スライス `ref [ubyte]` が手元にあっても、`Json.reader :: own utf8string -> Reader` と `Json.parse :: ref utf8string -> ...` は所有 `utf8string` を要求するため、読む前にまず `Utf8String` のヒープ確保が必要になる。
2. **`Json.next` の関数的状態遷移とトークンごとの UTF-16 変換**:
   - `Json.next :: own Reader -> Result<(Token * Reader), Error>` は 1 トークン進むごとにネストスタック `Vec` を持つ `Reader` を値渡しで返し、さらに文字列キー（例: `"delay"`）や数値トークンを読むたびにヒープ上の `string`（UTF-16）または `Numeral { text: utf8string }` を確保する。`{"delay":0}` というわずか 11 バイトの入力を読むだけで複数回の `malloc`/`free` が発生していた。
3. **`parse_object`（`std/Json.tz` 258〜312 行付近）の不要確保と $O(k^2)$ 重複キー検査**:
   - オブジェクトを 1 つ読むたびに `members: Vec<(string * Value)>` に加えて `offsets: Vec<i64>` を確保し、最後に `object_failure` で全キー対を二重ループで比較して `DuplicateKey` を探している。キー数が 50〜500 個ある設定ファイルや API レスポンスで $O(k^2)$ の文字列比較が走るうえ、0〜1 キーの小さなオブジェクトでも余分な `Vec` 確保が発生する。

## 仕様（案）

既存の `Json.parse`・`Json.reader`・`Json.next` は 100% 後方互換のまま維持し（内部も高速化し）、ゼロ確保用のスライス直結プルリーダを追加する（D-59 準拠）：

1. **インプレース更新・再利用可能なバイトプルパーサ（例: `Json.SliceReader` / `Json.ByteToken`）**:
   - ネスト状態に `[u64; 2]`（128 ビットのビットスタック！ RFC 8259 深さ上限が 128 なので、各階層の「Object か Array か」は **ヒープ `Vec` を一切使わず `i64u` 2 個＝16 バイトの固定ビットマスクだけで深さ 128 まで完全に表現できる**！）を使うことで、**リーダ構造体自体のヒープ確保を完全に 0 回**にする！
   - `ByteToken`:
     - `BeginObject` / `EndObject` / `BeginArray` / `EndArray` / `Null` / `Bool bool`
     - `KeyRaw (ref [ubyte])` / `StringRaw (ref [ubyte])`（バックスラッシュ `\` を含まない 99% の ASCII / 有効 UTF-8 文字列は入力スライスをゼロコピー借用！ エスケープを含む場合のみアンエスケープ用ヘルパー `unescape_into` / `unescape_string` を呼ぶかタグで区別する。もちろん走査時に RFC 8259 の制御文字 `< 0x20` と UTF-8 妥当性は厳密に検査する！）
     - `NumberRaw (ref [ubyte])`（RFC 8259 の数値文法検証済みのスライス。そのまま [D20](D20-ascii-integer-byte-parse-and-format.md) の `parse_i64_ascii` 等でヒープ確保 0 回で整数化できる！）
   - `skip_value`: 未知の JSON フィールド（例: クライアントが送ってきた余分なプロパティ）を深さカウンタと [D25](D25-simd-byte-search-memchr-memmem.md) のクォート走査だけで **1 バイトも確保せずに高速スキップ** する関数を提供する（[D29](D29-direct-streaming-utf8-json-derive.md) の構造体 `Decode` で絶大な効果を発揮する！）。
2. **`Json.parse` 内の重複キー検査の高速化**:
   - `members.length <= 1` なら重複検査自体を即スキップし、`offsets` 用の別 `Vec` も不要化する（エラー位置は軽量タプルまたは必要時再走査で保持可能）。
   - キー数が小さい間（例: `<= 8`）は長さ＋先頭文字フィルタ付き線形比較、キー数が大きい場合（`> 8`）はハッシュ表（またはソートインデックス検査）へ切り替えることで、最悪計算量を $O(k^2)$ から $O(k)$（または $O(k \log k)$）へ改善し、**最初の重複キーのバイトオフセットを報告する既存仕様（`DuplicateKey`）を 1 byte の狂いもなく保つ**。

## 設計

1. 深さ 128 ビットスタックを用いたヒープ確保ゼロの状態機械を `std/Json.tz` 内に構築し、既存の `Json.reader` もその上に薄く実装してコード重複を防ぐ。
2. [D25](D25-simd-byte-search-memchr-memmem.md) が利用可能な場合は `"` / `\` / 制御文字スキャンに SIMD 検索を活用する（未完了でも 8B SWAR またはクリーンなループで先行実装可能）。
3. `tests/std_argument_order.rs`・`docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- 既存の `tests/json.rs`・`tests/json.mjs`（RFC 8259 テストスイート、深さ 128/129 境界、孤立サロゲート `\uD800`、不正エスケープ、制御文字、不正 UTF-8、重複キーのオフセット報告、`-0`、指数表記）が 100% そのまま通過すること。
- `{"delay":0,"search":"hat","min_price":10}` を新プルリーダで読み取ってフィールドを抽出した際、`Alloc.count` によるヒープ確保回数が **`0` 回**であることを native / WASM × `-O0` / `-O3` で検証する。
- 1,000 個のユニークキーを持つ JSON オブジェクトの `Json.parse` 時間が線形にスケールし、末尾の重複キーでも正確な最初の重複オフセットを返すことを検証する。

## 受け入れ条件

- [ ] 深さ 128 ビットスタックと `ref [ubyte]` スライス入力により、エスケープなし JSON のプル読み取り・未知値スキップがヒープ確保 **0 回** で動作する。
- [ ] `Json.parse` の重複キー検査が少数キーでの余分確保を除きつつ多数キーで $O(k)$ / $O(k \log k)$ になり、エラーメッセージとオフセットが既存仕様と完全一致する。
- [ ] 全 RFC 8259 境界テスト・`tests/std_argument_order.rs`・`docs/language.md`・`Tsuzuri-Reference` が通過する。

## 対象外

- `deriving (Encode, Decode)` のコード生成自体のストリーミング化（後続の [D29](D29-direct-streaming-utf8-json-derive.md) で扱う）。
