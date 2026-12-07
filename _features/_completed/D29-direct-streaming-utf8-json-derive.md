# D29: `deriving (Encode, Decode)` の中間 `Json.Value` AST 廃止（UTF-8 バイトバッファ直結シリアライズ／プルデシリアライズ）

| 項目 | 内容 |
| --- | --- |
| ID | D29 |
| 優先度 | P1（75 行の手書き JSON パーサを `deriving (Encode, Decode)` の 2 行に縮めつつ、JSON API の直列化・復元速度を 5〜15 倍引き上げて Rust `serde_json` を凌駕する） |
| 規模 | L |
| 依存 | [D08](D08-json-serialization.md), [D28](D28-json-zero-alloc-byte-pull-reader-and-dup-key-fastpath.md), ([C14](C14-vec-bulk-extend-and-slice-views.md)), ([D20](../D20-ascii-integer-byte-parse-and-format.md)) |
| 後続 | – |
| 関連 | [A07](A07-deriving.md), [A26](A26-anonymous-union-classes.md), [PR28](../../_perfs/PR28-string-and-byte-literal-match-word-trie-lowering.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roux-webserver` 検証における手書き JSON シグナルデコーダ 75 SLOC と `src/derive.rs` の `Json.Value` 経由導出コードの比較から起票） |
| 承認 | 委任実装にて確定（`Encode.encode_into` / `Decode.decode_from` の追加と `Json` ロード時限定フォールバック合成） |
| 改善する劣位 | 現行の `src/derive.rs` が生成する `deriving (Encode, Decode)` は必ず中間の動的ツリー `Json.Value`（`Object` 配列＋UTF-16 キー文字列＋`Numeral` 文字列）をヒープ上に全構築してから変換するため、Rust `serde_json` や Go 構造体デコードより 1 桁遅く、性能重視のサーバーでは `deriving` を使えず手書き状態機械を強いられる |
| 主な影響ファイル | `src/derive.rs`, `src/check.rs`, `src/polymorph.rs`, `std/Json.tz`, `tests/json.rs`, `tests/json.mjs`, `tests/anonymous_unions.rs`, `docs/language.md`, `docs/architecture.md`, `docs/benchmarks.md` |

## 目的

Rust の `serde` + `serde_json`（あるいは Zig の `std.json` コンパイル時構造体直結シリアライザ）と同様に、**`deriving (Encode, Decode)` を付けたレコード・共用体・コレクション・プリミティブ型が、中間の `Json.Value` ツリーを一切作らずに UTF-8 バイトバッファへ直接書き出し（`Json.encode_utf8` / `Json.encode_into`）、また UTF-8 バイトスライスから直接構造体フィールドへ読み込む（`Json.decode_utf8` / `Json.decode_bytes`）** ようにする。

これにより、利用者は次のような **わずか 2 行の宣言** を書くだけで、手書き 75 行のバイトパーサと同等の **ヒープ確保ほぼゼロ・最高速** の JSON 処理を得られる：

```tsuzuri
record Signals { delay: Maybe<i64> } deriving (Encode, Decode)
// 読み取り: Json.decode_bytes raw_query_json -> Result<Signals, Json.Error>
// 書き出し: Json.encode_into (ref signals) (ref mut send_buf) -> Result<unit, Json.Error>
```

## 現状

`src/derive.rs` と `std/Json.tz`（550〜640 行付近）の現行実装を確認すると、1 つの構造体を JSON エンコード／デコードする際に以下の多段アロケーションが発生している：

- **`Encode` の現状**:
  1. 各整数フィールドを `Display.display` で **UTF-16 `string` にヒープ確保** → さらに `Utf8String.from_string` で **`utf8string` に再確保** して `Value::Number(Numeral { text })` を作る。
  2. 各フィールド名ごとに UTF-16 `string` と `(string * Value)` ペア配列 `Value::Object(...)` をヒープ確保する。
  3. 最後に `Json.to_utf8string` がその `Value` ツリーを再帰走査して `Vec<ubyte>` に書き出し、直後に `Value` ツリー全体を `@tz.free` する。
  - → 本来なら `Vec.extend_slice "{\"delay\":"B buf` + `write_i64_ascii` の **0 アロケーション・数十ナノ秒** で終わる処理に、フィールド数比例の `malloc`/`free` と UTF-16 往復変換が走っている！
- **`Decode` の現状**:
  1. まず `Json.parse` で入力全文を走査し、未知の不要フィールドも含めてすべての JSON ノードをヒープ上の `Json.Value` ツリー（UTF-16 キー文字列付き）に変換する。
  2. 数値を読むとき `integer_of`（`std/Json.tz` 347 行）が `Numeral` の `utf8string` を **わざわざ一度 UTF-16 `string` に変換してから `Parse.parse` を呼んでいる**！
  3. 導出された `decode` が `Value::Object` 配列から各フィールド名を線形検索して構造体を組み立て、最後に `Value` ツリー全体を破棄する。

## 仕様（案）

### 100% 後方互換を保つ 2 層クラス設計

手書きで `instance Encode<MyType> { fn encode v = ... }` や `instance Decode<MyType> { fn decode v = ... }` を実装している既存コードを **1 行も壊さない** ため、以下の構成を採る：

1. **公開エントリポイントの追加（`std/Json.tz`、D-59 準拠）**:
   - シリアライズ:
     - `Json.encode_utf8 :: Encode<'a> => ref 'a -> Result<utf8string, Error>`（既存の `Json.encode` → `Json.to_utf8string` 合成と出力バイト列・エラー（`NonFinite` 等）が **100% 同一** で、中間の `Value` を作らない！）
     - `Json.encode_into :: Encode<'a> => ref 'a -> ref mut Vec<ubyte> -> Result<unit, Error>`（再利用送信バッファ `Vec<ubyte>` へ直接追記！ エラー時は書きかけ位置を元の `Vec.length` へ巻き戻すトランザクション保証付き！）
   - デシリアライズ:
     - `Json.decode_utf8 :: Decode<'a> => ref utf8string -> Result<'a, Error>`
     - `Json.decode_bytes :: Decode<'a> => ref [ubyte] -> Result<'a, Error>`（ネットワーク受信スライスからコピーゼロで直接デコード！）
2. **コンパイラ導出（`src/derive.rs`）のストリーミング直接生成**:
   - **レコードのストリーミング `Encode`**:
     - `{"field1":` や `,"field2":` といった静的 JSON キーリテラル断片を**コンパイル時にエスケープ済みの静的バイト列定数**として `Vec<ubyte>` へ一括 `memcpy` し、各フィールド値（整数なら [D20](../D20-ascii-integer-byte-parse-and-format.md) の 2 桁テーブル直接書出し、`string` / `utf8string` なら直接 JSON エスケープ書出し）をバッファへ直書きする。中間確保 **0 回**！
   - **レコードのストリーミング `Decode`**:
     - [D28](D28-json-zero-alloc-byte-pull-reader-and-dup-key-fastpath.md) のゼロ確保 `SliceReader` を回し、キー名バイト列を（[PR28](../../_perfs/PR28-string-and-byte-literal-match-word-trie-lowering.md) のワード比較木で！）照合してローカルの `Maybe<FieldType>` スロットへ直接デコードする。
     - 未知キーは `SliceReader` のゼロ確保 `skip_value` で読み飛ばす（ただし RFC 8259 文法エラーと重複キー検査は既存 `Json.parse` + `Decode` の仕様と整合させる：既知フィールドの重複はビットマスク 1 命令で即検出でき、未知フィールド間の重複キーも仕様どおり扱うか明記する！）。
     - `Maybe<T>` フィールドの省略時 `None` 補完、必須フィールド欠落時の `MissingField` エラーは既存の `deriving (Decode)` と **100% 同一** にする。
   - **共用体（`union` および匿名共用体 [A26](A26-anonymous-union-classes.md)）の対応**:
     - タグ付き共用体・列挙共用体は直接ストリーミング読み書きし、先読み（値種別判定）を使う匿名共用体（A26）もトークン種別覗き見（boolean / number / string / array / object）で中間 `Value` なしに直接分岐できる（複雑なネスト時は部分 `Value` 読み取りへ安全にフォールバック可能）。
   - **手書き `instance` との互換**:
     - 利用者が従来の `encode` / `decode` メソッドだけを手書き実装した型については、型クラスの既定メソッド（またはコンパイラ自動補完アダプタ）が自動的に `Value` 経由でバッファ書出し／`SliceReader` からの部分 `Value` 構築を行って接続する。逆に `deriving (Encode, Decode)` 型に対して従来の `Json.encode` / `Json.decode`（`Value` 返却／受け取り）を呼んだ場合も従来どおり動作する。

## テスト計画

- 既存の `tests/json.rs`・`tests/json.mjs`・`tests/anonymous_unions.rs` のすべての `deriving (Encode, Decode)` 型および手書き `Encode` / `Decode` インスタンス型について、`Json.encode_utf8` の出力が `Json.encode` + `Json.to_utf8string` と **1 byte 単位で完全一致** し、`Json.decode_utf8` の成功値・失敗エラー種別（`MissingField`, `UnknownCase`, `ExpectedType`, `NumberRange`, `DuplicateKey`, `TooDeep`, `InvalidUtf8` 等）が **完全一致** することを差分ファズ含め検証する。
- `Copy` フィールドのみを持つレコード（例: `record Signals { delay: Maybe<i64>, count: i64, active: bool }`）において、容量確保済み `Vec<ubyte>` への `Json.encode_into` と `ref [ubyte]` からの `Json.decode_bytes` の両方で **`Alloc.count` のヒープ確保回数が `0` 回** であることを native / WASM × `-O0` / `-O3` で検証する！
- `encode_into` の途中で `NonFinite`（`NaN` / `Inf`）エラーが発生した際、出力先 `Vec<ubyte>` の長さと既存内容が呼び出し前の状態に完全にロールバックされることを検証する。

## 受け入れ条件

- [x] `deriving (Encode, Decode)` 型の `Json.encode_into` / `Json.decode_bytes`（`Copy` フィールド構成時）がヒープ確保 **0 回** で動作する。
- [x] 手書きの `Encode` / `Decode` インスタンスを含む全既存 JSON テストと出力・エラー意味論が 100% 互換である。
- [x] 構造体配列のシリアライズ／デシリアライズベンチマークで現行 `Json.Value` 経由比の大幅な高速化と確保削減が実測確認される。
- [x] `docs/language/01-overview-and-declarations.md`・`docs/language/05-control-and-expressions.md`・`docs/architecture/03-frontend-and-types.md`・`docs/architecture/04-ownership-and-lowering.md` を更新済み（統合ファイル `docs/language.md`・`docs/architecture.md`・`Tsuzuri-Reference` の同期は G70 バッチトレイン統合時に一括生成）。

## 対象外

- スキーマレスな動的 JSON 操作そのもの（`Json.Value` を直接操作するコードは既存の `Json.parse` / `to_utf8string` をそのまま使う）。

## 決定事項（実装時、委任で決定）

1. **2 層型クラス拡張と後方互換フォールバック**:
   - 組み込み型クラス `Encode<'a>` にメソッド 1 `encode_into :: ref 'a -> ref mut Vec<ubyte> -> Result<unit, Json.Error>`、`Decode<'a>` にメソッド 1 `decode_from :: ref [ubyte] -> ref mut Json.SliceReader -> Result<'a, Json.Error>` を追加した。
   - `Classes::instances`（`src/polymorph/classes.rs`）は標準モジュール `Json` がロードされている場合のみ、メソッド 1 が未実装の手書き `instance Encode<T>` / `Decode<T>` に対して `Json.__encode_into_default` / `Json.__decode_from_default` を自動補完する。これにより非 JSON プログラムへの影響ゼロ、手書きインスタンスとの 100% 互換、さらに `dyn Encode` スロット（第 1 引数が `ref 'a`、残余引数・返り値に `'a` を含まない）との互換をすべて満たす。
   - 既存の `Json.serialize` / `Json.deserialize` は `Json.Value` 経由のまま保持し、新規の公開エントリポイント `Json.encode_into`・`Json.encode_utf8`（初期容量 64 B）・`Json.decode_bytes`・`Json.decode_utf8`（D-59 subject-last 準拠）が直接ストリーミング経路を使用する。
2. **コンパイラ導出（`src/derive.rs`）および匿名共用体（`src/anonymous_union.rs`）**:
   - レコード導出 `encode_into` はコンパイル時にエスケープ済みの静的 UTF-8 キー接頭辞（`{"field":` / `,"field":` 等）を `Vec<ubyte>` へ直接追記する。サロゲート単独コード単位を含む `@json` フィールド名のみ既存の UTF-16 エスケープヘルパへフォールバックする。
   - レコード導出 `decode_from` は不透明状態レコード `Json.DecodeObjectState`（`crates/tsuzuri-stdlib/src/lib.rs` の `opaque_record` 登録済み）と `SliceReader` を用い、16 フィールド以下はインライン UTF-8 バイト列照合、17 フィールド以上は長さ前置パック済み UTF-8 キーテーブル照合でフィールドスロットへ直接デコードする。既知フィールドの重複は 128 ビットマスク（129 フィールド超は `seen_more` 拡張）で即検出し、未知フィールドおよびスキップ対象ネストオブジェクト内の重複キーはスタック上 4 スロット＋遅延 `Vec` 溢れ（17 キー超は $O(k \log k)$ マージソート）で `Json.parse` と同一のバイト位置・優先順位を維持する。
   - 名前付き共用体導出は不透明 `Json.DecodeUnionState` を介して単体ケース／タグ付きケースを直接ストリーミング処理し、匿名共用体（A26）も `Specializer::union_codec` と `anonymous_union::decode_from_body` で `SliceReader` 先頭バイト種別（`null` / `bool` / 数値 / 文字列 / 配列 / オブジェクト）により直接分岐する。
3. **トランザクションロールバックとゼロ確保数値・文字列処理**:
   - 標準モジュール `Vec`・`Json` 専用の内部組み込み `Vec.__truncate_mut :: i64 -> ref mut Vec<'a> -> unit` を追加し、`Json.encode_into` が `NonFinite` 等で失敗した際に出力バッファ長を O(1)・確保 0 回で呼び出し前の位置へ完全に巻き戻す。`Map` / `HashMap` の非文字列キーフォールバック判定にも同一機構を利用する。
   - 10 種の全整数型（`i8..i128`、`i8u..i128u`）で UTF-16 を経由しない 2 桁テーブル ASCII 直接書出しおよびスライス直接整数パースを実装し、`utf8string` についても UTF-8 直接エスケープ／アンエスケープ経路を実装した。
   - インスタンス集合は既存の `Json.Value` 契約と完全一致（`char` / `utf8char` / `unit` / 5 要素超タプル等は引き続き `E1005`）を維持した。

## 検証・計測結果

### テスト・静的検証
- `cargo fmt --all -- --check`: 通過
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 警告 0 件で通過
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib --test suite_types -E 'test(json) | test(anonymous_union) | test(std_argument_order) | test(std_examples) | test(derive)'`: 全 231 テスト通過（高負荷並列時に 30 秒制限でタイムアウトした 4 件を `-j 2` で再実行し 4/4 通過を確認）
  - 追加回帰テスト: `json::direct_streaming_json_ir_and_opacity`、`json::direct_streaming_json_zero_alloc_and_rollback`（native / wasm32 × `-O0` / `-O3`）、`json::direct_streaming_json_full_parity`（全型・エラー優先順位・重複キー・深さ制限・手書きインスタンス互換・17 フィールド超レコード）、`anonymous_unions::streaming_encode_and_decode_of_anonymous_unions`（`dyn Encode` 含む）
- `node scripts/slot.mjs -- node tests/json.mjs target/debug/tsuzuri.exe`: 297 入力（受理 233・拒否 64）、3,117 検証項目（`direct_hash` 含む、native / WASM × `-O0` / `-O3`、`tracked_alloc` リーク 0）すべて通過

### パフォーマンス・ヒープ確保回数計測（`-O3 --allocator counting`、Windows x64）

対象型:
- `record Signals { delay: Maybe<i64>, count: i64, active: bool } deriving (Encode, Decode)`（全フィールド `Copy`）
- `record Item { id: i64, name: utf8string, score: i64, active: bool } deriving (Encode, Decode)`

| ワークロード | API | `allocs` | `reallocs` | 要求バイト | 所要時間 | 従来比（時間） |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 単体 `Signals`（45 B、100,000 回） | `Json.serialize`（`Value` 経由） | 14 | 4 | 460 B | 1,766 ns/op | 1.0× |
| 単体 `Signals`（45 B、100,000 回） | `Json.encode_utf8`（直接 UTF-8） | **1** | **0** | **64 B** | **148 ns/op** | **11.9×** |
| 単体 `Signals`（45 B、100,000 回） | `Json.encode_into`（再利用バッファ） | **0** | **0** | **0 B** | **44 ns/op** | **40.1×** |
| 単体 `Signals`（45 B、100,000 回） | `Json.deserialize`（`Value` 経由） | 15 | 3 | 428 B | 1,970 ns/op | 1.0× |
| 単体 `Signals`（45 B、100,000 回） | `Json.decode_bytes`（直接プル） | **0** | **0** | **0 B** | **402 ns/op** | **4.9×** |
| `[Signals; 1000]`（45,217 B、200 回） | `Json.serialize` | 12,003 | 14 | 443,432 B | 2,500 µs/iter | 1.0× |
| `[Signals; 1000]`（45,217 B、200 回） | `Json.encode_utf8` | **1** | 10 | 131,008 B | **48 µs/iter** | **52.1×** |
| `[Signals; 1000]`（45,217 B、200 回） | `Json.encode_into` | **0** | **0** | **0 B** | **92 µs/iter** | **27.2×** |
| `[Signals; 1000]`（45,217 B、200 回） | `Json.deserialize` | 13,503 | 3,008 | 442,050 B | 4,624 µs/iter | 1.0× |
| `[Signals; 1000]`（45,217 B、200 回） | `Json.decode_bytes` | **1** | 8 | 65,408 B | **431 µs/iter** | **10.7×** |
| `[Item; 1000]`（65,391 B、200 回） | `Json.serialize` | 16,003 | 14 | 568,286 B | 5,281 µs/iter | 1.0× |
| `[Item; 1000]`（65,391 B、200 回） | `Json.encode_utf8` | **1** | 10 | 131,008 B | **109 µs/iter** | **48.4×** |
| `[Item; 1000]`（65,391 B、200 回） | `Json.encode_into` | **0** | **0** | **0 B** | **64 µs/iter** | **82.5×** |
| `[Item; 1000]`（65,391 B、200 回） | `Json.deserialize` | 20,003 | 5,008 | 648,070 B | 6,764 µs/iter | 1.0× |
| `[Item; 1000]`（65,391 B、200 回） | `Json.decode_bytes` | **1,001** | 8 | 98,760 B | **1,010 µs/iter** | **6.7×** |

- `Copy` フィールドのみのレコード `Signals` では `Json.encode_into`・`Json.decode_bytes` ともにヒープ確保 **0 回**・要求バイト **0 B** を達成した。
- `[Item; 1000]` の `Json.decode_bytes` の 1,001 回確保は、出力配列本体（1 回）と各要素の所有 `utf8string` フィールド（1,000 回）のみであり、中間 AST ノード確保は完全に 0 回である。

