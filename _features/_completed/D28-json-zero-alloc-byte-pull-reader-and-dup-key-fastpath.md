# D28: `std/Json` プルパーサのゼロ確保再利用（`Reader` インプレース更新・`[ubyte]` 直接入力）と重複キー検査の高速化

| 項目 | 内容 |
| --- | --- |
| ID | D28 |
| 優先度 | P1（HTTP クエリ・SSE シグナル・JSON-RPC 等のリクエストごとの JSON 読み取りで発生する数十回のヒープ確保と $O(k^2)$ 重複検査を解消する） |
| 規模 | M |
| 依存 | [D08](D08-json-serialization.md), [C03](C03-slices.md), [A13](A13-exclusive-borrow-fields.md), ([D19](D19-utf8string-zero-copy-bytes-and-validation.md)), ([D20](../D20-ascii-integer-byte-parse-and-format.md)) |
| 後続 | ([D29](../D29-direct-streaming-utf8-json-derive.md)) |
| 関連 | [C14](C14-vec-bulk-extend-and-slice-views.md), [D25](../D25-simd-byte-search-memchr-memmem.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roux-webserver` の `/sse` Datastar JSON シグナル解析における `std/Json.reader` のヒープ確保調査と `std/Json.tz` 精査から起票） |
| 承認 | 委任で決定（2026-12-07。API と互換の方針は「決定事項（実装時、委任で決定）」） |
| 改善する劣位 | `std/Json.tz` の `Json.reader` は ① `utf8string` を要求してネットワークの `ref [ubyte]` スライスを直接読めず、② `Json.next` のたびに `Reader` 値と内部 `Vec` 状態を作り直し、object が閉じるたびにキーを UTF-16 の `string` に復号して重複を検査し、③ `Json.parse` の `parse_object` が 1 キー以上の object で `offsets` の `Vec` を確保し、33 キー以上では全キーを複製して整列していた（「現状」の訂正を参照） |
| 主な影響ファイル | `std/Json.tz`, `crates/tsuzuri-stdlib/src/lib.rs`, `tests/json.rs`, `tests/json.mjs`, `tests/std_argument_order.rs`, `tests/fixtures/json_slice_reader/Main.tz`, `docs/language/05-control-and-expressions.md`（`docs/language.md`・`docs/benchmarks.md` はバッチトレインの統合で生成・更新） |

## 目的

[D08](D08-json-serialization.md) で導入された `std/Json.tz` の RFC 8259 厳格準拠（深さ上限 128・不正サロゲート拒否・重複キー拒否・数値境界）を **100% 維持したまま**、以下の 3 点を改善し、手書きのバイト状態機械を書かなくても標準 `Json` モジュールだけでゼロ確保・最高速の JSON 読み取りを行えるようにする：

1. **バイトスライス `ref [ubyte]` をコピーなしで直接走査し、`ref mut` で状態をインプレース更新・再利用できるゼロ確保プルパーサ API** の提供。
2. **エスケープを含まない JSON キー・文字列・数値トークンのゼロコピー UTF-8 スライス参照**（必要なときだけデコード・整数変換する遅延評価）。
3. **`Json.parse` の `parse_object` / 重複キー検査の高速化**（0〜1 キー時の即時完了、少数キーのオフセット比較、多数キー時のハッシュ索引による $O(k^2) \to O(k)$ 化）。

## 現状

`roux-webserver` 検証の `/sse?datastar=%7B%22delay%22%3A0%7D` ワークロードにおいて、標準ライブラリの `Json.reader` + `Json.next` をそのまま使った場合と `std/Json.tz` の内部実装を精査した結果、以下のボトルネックが確認された：

> **着手時の訂正（2026-12-07、HEAD f45be594 と照合）**: 起票時の記述には HEAD と食い違う点があった。実際のシグネチャは `Json.reader :: ref utf8string -> Result<Reader, Error>`・`Json.next :: ref utf8string -> own Reader -> Result<(Event * Reader), Error>`（借用の `utf8string`。`Token` ではなく `Event`）で、文字列と数値のトークンはすでに入力のバイト範囲 `Lexeme { start, finish, escaped }` だった（`token_text`・`token_numeral` を呼んだときだけ確保する）。確保の主な出所は、`Reader` の `containers`・`keys`・`marks` の `Vec` と、object が閉じるたびに全キーを `parse_string` で UTF-16 に復号する重複検査（`repeated_key`）である（変更前の計測: 下の `{"delay":0,"search":"hat","min_price":10}` を `token_matches`・`token_numeral` で読むと 1 回 15 確保）。`first_duplicate` は 32 メンバー以下が線形（$O(k^2)$、最大 496 対）で、33 メンバー以上はすでに整列による $O(k \log k)$ だったが、全キーを `clone_string` で複製していた（k 回の確保）。`offsets` の `Vec` は 1 メンバー以上の object で確保していた。以下の 1〜3 は起票時の記述のまま残す。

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
     - `NumberRaw (ref [ubyte])`（RFC 8259 の数値文法検証済みのスライス。そのまま [D20](../D20-ascii-integer-byte-parse-and-format.md) の `parse_i64_ascii` 等でヒープ確保 0 回で整数化できる！）
   - `skip_value`: 未知の JSON フィールド（例: クライアントが送ってきた余分なプロパティ）を深さカウンタと [D25](../D25-simd-byte-search-memchr-memmem.md) のクォート走査だけで **1 バイトも確保せずに高速スキップ** する関数を提供する（[D29](../D29-direct-streaming-utf8-json-derive.md) の構造体 `Decode` で絶大な効果を発揮する！）。
2. **`Json.parse` 内の重複キー検査の高速化**:
   - `members.length <= 1` なら重複検査自体を即スキップし、`offsets` 用の別 `Vec` も不要化する（エラー位置は軽量タプルまたは必要時再走査で保持可能）。
   - キー数が小さい間（例: `<= 8`）は長さ＋先頭文字フィルタ付き線形比較、キー数が大きい場合（`> 8`）はハッシュ表（またはソートインデックス検査）へ切り替えることで、最悪計算量を $O(k^2)$ から $O(k)$（または $O(k \log k)$）へ改善し、**最初の重複キーのバイトオフセットを報告する既存仕様（`DuplicateKey`）を 1 byte の狂いもなく保つ**。

## 決定事項（実装時、委任で決定）

利用者は判断を委任している（委任で決定、2026-12-07）。「仕様（案）」の例示と異なる点とその理由を記録する。

- **D1 API の名前と形**: 不透明なレコード `Json.SliceReader` と、`Json.slice_reader :: ref [ubyte] -> Result<SliceReader, Error>`（64 MiB 超は `TooLarge`）、`Json.next_token :: ref [ubyte] -> ref mut SliceReader -> Result<Event, Error>`、`Json.skip_value :: ref [ubyte] -> ref mut SliceReader -> Result<Event, Error>`、`Json.token_equals :: ref utf8string -> ref [ubyte] -> ref Lexeme -> bool`、`Json.unescape_into :: ref [ubyte] -> ref Lexeme -> ref mut Vec<ubyte> -> Result<unit, Error>` の 5 関数。`SliceReader`・`skip_value` は仕様（案）の名前で、[D29](../D29-direct-streaming-utf8-json-derive.md) もこの名前で参照している。入力は `Json.next` と同じく呼び出しごとに渡し、レコードに借用のフィールドを持たせない（リージョンの引数がなく、5 個の整数だけの Copy の値になり、`let saved = reader` で保存・再開できる）。D-59: 読む・書く対象（`SliceReader`・`Lexeme`、書き込み先の `Vec<ubyte>`）が最後。`tests/std_argument_order.rs` の `Json` の行の対象の型に `SliceReader` と `Vec` を足した。
- **D2 トークンの型**: 新しい `ByteToken`（`KeyRaw (ref [ubyte])` など）は作らず、`Json.next` と同じ `Event`・`Lexeme` を返す。`Lexeme` のバイト範囲はすでにゼロコピーで（`ref input[token.start ..< token.finish]`）、借用をペイロードに持つ共用体はトークンにリージョンの引数が要り、2 つの読み手で `match` を共有できなくなるため。
- **D3 入れ子の状態**: `[u64; 2]` の代わりに `i64u` のフィールド 2 個（`objects` が 1〜64 段、`deeper` が 65〜128 段。1 が object）。添字の境界検査がなく、レコードは 40 バイトのまま。
- **D4 インプレース更新と誤り**: 成功したときだけ状態を進める。`next_token`・`skip_value` は誤りのとき状態を呼び出し前に戻すので、もう一度呼ぶと同じ誤りを返す。`skip_value` は飛ばした値の最初のトークンを返し、値以外が続く位置（キー、配列・object の終わり、入力の終わり）ではそのトークンを 1 つ読む（`next_token` と同じ）。
- **D5 厳密さ**: 種類と位置は `parse` と同じ。加えて文字列の中の UTF-8 を RFC 3629 で検査する（`utf8string` でないバイト列を読むため）。整形式の列が許さない最初のバイトの位置で `InvalidUtf8`、列の途中で入力が終われば入力の長さの位置で `UnexpectedEnd`（ほかの誤りと同じく「入力を不正にした最初のバイト」）。文字列の外の 0x80 以上は従来どおり `Syntax`。重複キーは `SliceReader` では検査しない（キーの数に比例する記憶が要り、ゼロ確保と両立しない。D29 は既知のフィールドの重複をビットマスクで検出する）。`Json.parse`・`Json.reader` は従来どおり検査する。
- **D6 補助関数**: `token_equals` は `utf8string` の期待値とエスケープをその都度解きながら比較する（確保なし）。真になるのは入力の `start - 1` から `finish` までが正しい文字列リテラルのときだけで、エスケープの有無は利用者が書ける `token.escaped` ではなく入力から判定する（レビューの指摘で修正。下の「レビュー後の修正」）。`unescape_into` はエスケープを解いた UTF-8 を `Vec<ubyte>` の末尾に足す（容量が足りれば確保なし）。UTF-8 にできない孤立サロゲートのエスケープは `LoneSurrogate`（その `\` の位置）で、誤りのとき `Vec` は変えない。`unescape_string` は足さない（`Vec` から `Utf8String.from_bytes` で作れる）。整数化は [D20](../D20-ascii-integer-byte-parse-and-format.md) に任せる。
- **D7 走査**: `"`・`\`・制御文字・UTF-8 を 1 回のバイトのループで検査する（SWAR は使わない）。[D25](../D25-simd-byte-search-memchr-memmem.md)（`Bytes.find_byte*`）はこのバッチトレインの別の lane で実装中のため、その検索への置き換えは後の変更とする。
- **D8 コードの共有**: `Json.parse` と `Json.reader`／`Json.next` も同じバイトの走査（`skip_space`・`scan_number`・`keyword`・`scan_string`・`parse_string`）を `Utf8String.as_bytes`（複製なし）で使う。`Json.next` は `SliceReader` の 1 段（`step`）に、重複検査のためのキーの記録（`keys`・`marks`）を足した薄い層になり、`containers: Vec<bool>` はビットの段になった。`Reader` の表現は変わったが不透明で、観測できる結果（誤りの種類・位置、重複キーの報告の時点）は同じ（`tests/json.mjs` の 297 入力で確認）。
- **D9 `Json.parse` の重複検査**: メンバーが 1 個以下なら検査しない。16 個以下は線形の比較（文字列の `==`）。それを超えるとメンバーの番号を（長さ、コード単位）の順に安定な下からのマージソートで整列し（配列 2 本、クロージャなし、キーの複製なし）、隣り合う等しいキーの後ろの番号の最小値を最初の重複とする（従来と同じ定義）。ハッシュ表は採らない: 固定のハッシュ関数では衝突を狙った入力で $O(k^2)$ になるが、整列はどの入力でも $O(k \log k)$ の比較で済む。組み込みの `Array.__sort_with` は計測で退けた（キーを比べるクロージャで比較 1 回に約 1 回確保し、1000 キーの `parse` が 1 回 14,866 確保になった。変更前は 4,020）。`offsets` の `Vec` は廃止し、報告するキーの位置は重複があるときだけ、その object をバイトの読み手で読み直して求める（`key_offset`）。閾値は 32 から 16 に下げた（32 キーで整列の方が速い。下の計測）。
- **D10 リテラル**: 読み手の内部では `Json.Value` を作らない（ペイロードを持つ `Value` は 48 バイトのヒープの節点で、`true`・`false` を読むたびに確保していたことをゼロ確保のテストで見つけた）。

## 設計

1. 深さ 128 ビットスタックを用いたヒープ確保ゼロの状態機械を `std/Json.tz` 内に構築し、既存の `Json.reader` もその上に薄く実装してコード重複を防ぐ。
2. [D25](../D25-simd-byte-search-memchr-memmem.md) が利用可能な場合は `"` / `\` / 制御文字スキャンに SIMD 検索を活用する（未完了でも 8B SWAR またはクリーンなループで先行実装可能）。
3. `tests/std_argument_order.rs`・`docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- 既存の `tests/json.rs`・`tests/json.mjs`（RFC 8259 テストスイート、深さ 128/129 境界、孤立サロゲート `\uD800`、不正エスケープ、制御文字、不正 UTF-8、重複キーのオフセット報告、`-0`、指数表記）が 100% そのまま通過すること。
- `{"delay":0,"search":"hat","min_price":10}` を新プルリーダで読み取ってフィールドを抽出した際、`Alloc.count` によるヒープ確保回数が **`0` 回**であることを native / WASM × `-O0` / `-O3` で検証する。
- 1,000 個のユニークキーを持つ JSON オブジェクトの `Json.parse` 時間が線形にスケールし、末尾の重複キーでも正確な最初の重複オフセットを返すことを検証する。

## 受け入れ条件

- [x] 深さ 128 ビットスタックと `ref [ubyte]` スライス入力により、エスケープなし JSON のプル読み取り・未知値スキップがヒープ確保 **0 回** で動作する（エスケープのあるキーの比較と、容量のある `Vec` への `unescape_into` も 0 回。native／wasm32 × `-O0`／`-O3` の `Alloc.since`）。
- [x] `Json.parse` の重複キー検査が少数キーでの余分確保を除きつつ多数キーで $O(k)$ / $O(k \log k)$ になり、エラーメッセージとオフセットが既存仕様と完全一致する（$O(k \log k)$ の整列。`tests/json.mjs` の既存の重複キーの全入力と、新しい 1000 キーの末尾・閾値の前後・整列順と文書順が異なる場合のテスト）。
- [x] 全 RFC 8259 境界テスト・`tests/std_argument_order.rs`・`docs/language.md`・`Tsuzuri-Reference` が通過する（`docs/language.md` は章のソース `docs/language/05-control-and-expressions.md` を更新し、生成はバッチトレインの統合で行う。この lane では `gen-docs --check` を実行していない）。

## 対象外

- `deriving (Encode, Decode)` のコード生成自体のストリーミング化（後続の [D29](../D29-direct-streaming-utf8-json-derive.md) で扱う）。

## 実装と検証（2026-12-07）

仕様の 1（バイト列のプル型パーサ）と 2（`Json.parse` の重複キー検査）を、「決定事項」の D1〜D10 のとおり実装した。

### 実装

- `std/Json.tz`:
  - 走査の部品（`skip_space`・`digits_end`・`scan_number`・`keyword`・`parse_string`）を `ref [ubyte]` にした。`keyword` は期待する語を `ref utf8string` で受け取り、終わりの位置だけを返す（従来は語のリテラルを `own` で渡していたため、`true`・`false`・`null` を読むたびに語の複製を 1 回確保していた。`Value` は `parse_value` が `literal_value` で包む）。`Json.parse`・`is_numeral`・`token_text`・`repeated_key` は `Utf8String.as_bytes`（複製なし）で同じ部品を使う。数値の字句の `Numeral` は `Utf8String.from_slice` で作る。
  - 新しい不透明な `record SliceReader { position, depth, objects: i64u, deeper: i64u, state }`（Copy）と、その 1 段 `step`（キーはコロンの前で止まる、状態 5）・`colon`・`read_value`・`read_key`・`open_container`・`close_container`・`literal`・`in_object`・`after_value`。`scan_string` はバイト列の上で `"`・`\`・制御文字に加えて UTF-8 を 1 回のループで検査する（`utf8_end`）。
  - 公開関数 `slice_reader`・`next_token`・`skip_value`・`token_equals`・`unescape_into`（doc の例つき）と、その補助 `hex_unit`・`escape_point`（サロゲート対を 1 つの符号位置に、対のないものを -1 に）・`utf8_length`・`utf8_byte`・`lone_surrogate`・`decoded_equals`。
  - `record Reader` を `{ cursor: SliceReader, keys, marks }` にし、`Json.next` を `step` と `colon` の上に書き直した（キーの記録と object が閉じるときの重複検査、誤りのときの `reader_failure` は従来どおり）。旧来の `utf8string` 版の `scan_string`・`read_literal` などは削除した。
  - `parse_object` から `offsets` を除き、`object_failure` は重複があるときだけ `key_offset`（`SliceReader` で object を読み直す）で位置を求める。`first_duplicate` は 16 メンバー以下を線形、それを超えると `key_order`（`key_less` の順の安定なマージソート）で整列する（`same_key` で隣を比べる）。
- `crates/tsuzuri-stdlib/src/lib.rs`: `opaque_record` に `Json.SliceReader`。
- `tests/std_argument_order.rs`: `Json` の行の対象の型に `SliceReader` と `Vec`（`unescape_into` の書き込み先）を足した（この行だけ）。
- `tests/fixtures/json_slice_reader/Main.tz`（新規）: 5 個の公開関数を使う `export`（`tests/effects_alloc_conservative.rs` のコーパスに実体を置くため）。

### 検証

- `cargo nextest run --locked --test suite_stdlib json:: std_argument_order::`: 42 件成功（39 → 42。新規 3 件）。
  - `json::byte_reader_type_checks_and_stays_opaque`: 新しい API の型検査（native と wasm の IR の決定性も）と、`SliceReader` の構築・フィールドの読み出しが `E1022`。
  - `json::byte_reader_allocates_nothing_and_checks_as_parse_does`: native／wasm32 × `-O0`／`-O3` の `run_tests` で 64 件のテスト。`{"delay":0,"search":"hat","min_price":10}` の 3 フィールドの抽出が `Alloc.since` で `allocs == 0 && reallocs == 0 && frees == 0`。未知のメンバー（入れ子の配列・object、`true`・`false`・`null`、エスケープのある文字列）の `skip_value` とエスケープのあるキー（`"de\u006cay"`）の `token_equals` も 0 回。容量のある `Vec` への `unescape_into`（全種類のエスケープとサロゲート対）も 0 回。孤立サロゲートの `LoneSurrogate` の位置（4・15・25）と `Vec` が変わらないこと、入力の文字列でないトークンの拒否（`token_equals` は数値トークン、終わりや始まりを 1 バイト削った範囲、エスケープのある文字列に `escaped: false` を付けた範囲を拒否し、本物のトークンは `escaped` の値によらず等しい）、`skip_value` の 12 通りの戻り値と失敗後に状態が戻ること。境界の 56 入力（期待値は RFC 8259・RFC 3629 と `parse` の位置の規則から手で求めた）: 深さ 128 段は成功・129 段は位置 128 の `TooDeep`、`{"a":` の 129 段は位置 640、配列と object を交互に 128 段（ビットの 2 語の両方に両方の種類）と、64 段目・65 段目の閉じ括弧の取り違えの `Syntax`、UTF-8 の不正な先頭（C0・C1・80・F5・FF）・続きの不正・冗長な 3／4 バイト（E0 80・F0 8F）・サロゲート（ED A0）・U+10FFFF 超（F4 90）と境界の正しい列（E0 A0 80・ED 9F BF・EE 80 80・F0 90 80 80・F4 8F BF BF）、列の途中の閉じ引用符（`InvalidUtf8` 3）と入力の終わり（`UnexpectedEnd` 3・4）、キーの中の不正な UTF-8、制御文字と不正な UTF-8 の先後、文字列の外の 0x80 以上と BOM の `Syntax`、制御文字 0x00・0x1F・タブ（0x7F は受理）、不正なエスケープ、数値の文法（`01`・`-01`・`-`・`1.`・`1.e5`・`1e+`、`-0`・`1E5`・`0.5e-3`・`-12.25E+2` は受理）、重複キーの入力は受理（`SliceReader` は検査しない）。各入力で、誤りの後にもう一度呼ぶと同じ誤り、`EndOfInput` の後も `EndOfInput` であることも確かめる。
  - `json::duplicate_keys_of_large_objects_report_the_first_offset`: native／wasm32 × `-O0`／`-O3` で 14 件。1000 個の異なるキーの `parse`（1000 メンバー）、その末尾に `"k500"` を足すと最後の `"k500"` の位置の `DuplicateKey`（期待値は Rust 側で `rfind` から求めた）とメッセージのキー、`k5`・`k2` の順に重複させた 12・16・17・42 メンバー（線形と整列の境目の前後。整列順では `k2` が先でも文書順で先に繰り返す `k5` を報告）、構文誤りの前後の重複キー、値が失敗する重複キー、入れ子の object の重複、エスケープで同じになるキー、0・1 メンバー。
- `cargo nextest run --locked --test suite_stdlib`（全体）: 254 件成功。
- `cargo nextest run --locked --test suite_types effects_alloc_conservative:: effects_alloc::`: 23 件成功（std の全公開関数がコーパスに実体を持つ検査を含む）。`cargo nextest run --locked --lib opt_in_modules_are_reached_only_through_their_names honors_the_exact_specialization_limit`: 2 件成功。
- `node tests/json.mjs target/debug/tsuzuri`: 297 入力（233 受理・64 拒否）、2,820 検査（2,523 → 2,820）。既存の検査は変えずに、各入力を `SliceReader` で読んで `Json.writer` に書き直す `slice_hash` を足した（native と WASM の `-O0`／`-O3`、`live == 0`、WASM の import なし）。文字列トークンごとに `unescape_into` と `token_equals` が既存の `token_text` と一致する（UTF-8 にできない孤立サロゲートは `LoneSurrogate`）ことも確かめる。重複キーの 7 入力は、`SliceReader` が検査しないので、重複を残した出力か後ろの構文誤りを期待値として明記した。期待値を 1 つ変えると失敗することも確かめた。`TSUZURI_MODES_SUITES=json node tests/compact_strings_modes.mjs target/debug/tsuzuri quick compact utf16`: 両方の形で成功。
- `node tests/features.mjs target/debug/tsuzuri json`: 165 件成功。
- `TSUZURI_CLANG=$(brew --prefix llvm)/bin/clang target/debug/tsuzuri test --doc std --filter Json`: `-O0`・`-O3` とも 33 件成功（新規 5 件）。
- `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`: 成功。
- Tsuzuri-Reference: `check-docs.mjs` で変更した 2 ページ（9 例、native の `-O0`／`-O3` で 18 回の実行）が成功。
- 実行していないもの: ワークスペース全体の `cargo nextest`（バッチトレインの統合ブランチで実行する）、`node scripts/gen-docs.mjs`・`--check`（`docs/language.md` の生成は統合で行う）。

### 計測（Apple M1 Max、Homebrew Clang 23.1.1、`tsuzuri bench --allocs --samples 21`、native `-O3`）

- 生成コードの計測なので、コンパイラは dev ビルド（同じ IR を出す）。前は HEAD の `std/Json.tz` を埋め込んだコンパイラ、後はこの木。同じ機械で他の lane のビルドが動いていた（load average 100〜120）ため、交互に 2 回ずつ実行し、2 回の最小値を示す。確保の数は 1 反復あたり（`alloc_calls`）。
- `{"delay":0,"search":"hat","min_price":10}` の 3 フィールドの抽出: `SliceReader`（`next_token`・`token_equals`・`skip_value`、数値は桁のループ）は 104.8 ns・0 確保（下の「レビュー後の修正」の後。修正前は 95.7 ns、修正の前後を交互に測った回では 97.4 ns）。同じ処理を `Json.reader`／`Json.next`（`token_matches`・`token_numeral`・`to_i64`）で書くと 583.4 ns・15 確保 → 532.1 ns・14 確保（`containers` の `Vec` がビットの段になった分）。
- `Json.parse` で object を読む時間（前 → 後）と確保の数: 2 キー 246.8 → 211.8 ns（9 → 8）、8 キー 897 → 809 ns（29 → 27）、16 キー 1.780 → 1.658 µs（55 → 52）、32 キー 4.092 → 3.206 µs（105 → 103）、100 キー 13.05 → 9.81 µs（414 → 309）、1000 キー 123.1 → 102.2 µs（4,020 → 3,012）、2000 キー 271.8 → 230.9 µs（9,022 → 7,013）、4000 キー 571.1 → 490.2 µs（19,024 → 15,014）、8000 キー 1.164 → 1.013 ms（39,026 → 31,015）。キー数を倍にしたときの時間の比は 2.26・2.12・2.07 倍で、ほぼ線形（$O(k \log k)$ の整列とキーの文字列・節点の確保）。1000 キーで減った 1,008 確保は、キーの複製（1000）と `offsets` の伸長の分。
- 退けた案の計測: 組み込みの `Array.__sort_with` にキーを比べるクロージャを渡すと、1000 キーの `parse` が 1 回 14,866 確保・約 152 µs（最小）で、前より遅かった（D9）。
- `.wasm` の速さは計測していない（確保の数は上のテストで wasm32 の `-O0`／`-O3` でも 0 回）。SIMD・SWAR は使っていない（D7）。

### レビュー後の修正（`token_equals`）

- 原因: `token_equals` は `token.escaped` が偽なら文字列の検証より先にバイトを比べていたため、`[12, "ab"]` の数値トークン `Lexeme { start: 1, finish: 3, escaped: false }` を `u8"12"` と等しいと判定し、終わりや始まりを削った範囲や、エスケープのある文字列に `escaped: false` を付けた範囲も、生のバイトが一致すれば等しいとしていた（`unescape_into` は両方の経路で検証していた）。
- 修正: 開始の `"`（`start - 1`）を確かめ、エスケープの有無を入力から判定する。期待値と同じ長さなら、エスケープがあれば文字列は短くなるので同じバイトだけが一致でき、期待値に `"`・`\`・制御バイトがなく `finish` に `"` があればその範囲は文字列リテラルそのものなので、走査せずに決まる（`plain_text`）。期待値より長ければエスケープが要るので `scan_string` で検証し、`finish` で終わりエスケープがあるときだけ `decoded_equals` で比べる。期待値より短い範囲と、先頭が `\` でなく期待値の先頭と異なる範囲（最初のエスケープまでは文字列は自分のバイトそのもの）は走査せずに偽。確保は 0 回のまま。
- テスト: `tests/json.rs` に「token_equals holds only for a string token of the input that spells the text」を足した（上の 64 件の 1 つ）。修正前のコンパイラでは、数値トークン・終わりを削った範囲・始まりを削った範囲・`escaped: false` を付けたエスケープのある範囲の 4 つが `true`、本物のエスケープのあるトークンに `escaped: false` を付けたものが `false` になることを確かめた。
- 計測（上と同じ方法、修正前と修正後を交互に 2 回、最小値。load average 約 45〜50）: 修正前 97.4 ns、修正後 104.8 ns（+7.6%、0 確保）。比較のたびに `scan_string` で検証する素朴な形は 143.2 ns、長さと先頭のバイトで偽を先に決めるだけの形は 125.2 ns だったので、同じ長さの場合を走査なしで決める形にした。
- 2 回目のレビューの指摘: 上の修正で長さ `finish - start` を範囲の検査より先に計算したため、`Lexeme { start: 9223372036854775807, finish: -9223372036854775808 }` では差が 1 に折り返し、偽を返す代わりに `input[start - 1]` で範囲外のトラップになっていた。`finish < start` を先に拒否し、長さは `finish >= start >= 1` の後だけで求める（差は桁あふれしない）。この両端値の範囲を `token_equals`・`unescape_into` の拒否の試験に足し、修正前はトラップで失敗することを確かめた。

### 更新した文書

- `docs/language/05-control-and-expressions.md`（`docs/language.md` の章のソース）の「Json」: `InvalidUtf8` の説明、重複キーの検査の方式（1 個以下は省略、16 個以下は線形、それを超えると整列、位置は読み直し）、バイト列のプル型パーサの項（5 関数の型、`SliceReader` の状態と Copy、ゼロコピーのトークン、UTF-8 の検査と位置、重複キーを検査しないこと、誤りの後に状態を戻すこと、`skip_value`・`token_equals`・`unescape_into` の振る舞い、`Json.next` がこの上にあること）。
- Tsuzuri-Reference: `docs/stdlib/encoding/json.md`（冒頭と要点、「バイト列のプル型パーサ `Json.SliceReader`」の節と実行例、資源上限の重複キーの検査と UTF-8、引数の順序、公開 API の型と 5 関数の表）、`docs/stdlib/conventions.md`（構造化データの行）。
- `docs/benchmarks.md`・`_features/README.md`・`docs/language.md` の生成はバッチトレインの統合で行う。

### 変更したファイル

- `std/Json.tz`
- `crates/tsuzuri-stdlib/src/lib.rs`
- `tests/json.rs`
- `tests/json.mjs`
- `tests/std_argument_order.rs`
- `tests/fixtures/json_slice_reader/Main.tz`（新規）
- `docs/language/05-control-and-expressions.md`
- `_features/D28-json-zero-alloc-byte-pull-reader-and-dup-key-fastpath.md` → `_features/_completed/`（状態、決定事項、訂正、本節）
