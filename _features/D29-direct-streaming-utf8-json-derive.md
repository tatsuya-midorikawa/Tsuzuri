# D29: `deriving (Encode, Decode)` の中間 `Json.Value` AST 廃止（UTF-8 バイトバッファ直結シリアライズ／プルデシリアライズ）

| 項目 | 内容 |
| --- | --- |
| ID | D29 |
| 優先度 | P1（75 行の手書き JSON パーサを `deriving (Encode, Decode)` の 2 行に縮めつつ、JSON API の直列化・復元速度を 5〜15 倍引き上げて Rust `serde_json` を凌駕する） |
| 規模 | L |
| 依存 | [D08](_completed/D08-json-serialization.md), [D28](_completed/D28-json-zero-alloc-byte-pull-reader-and-dup-key-fastpath.md), ([C14](_completed/C14-vec-bulk-extend-and-slice-views.md)), ([D20](_completed/D20-ascii-integer-byte-parse-and-format.md)) |
| 後続 | – |
| 関連 | [A07](_completed/A07-deriving.md), [A26](_completed/A26-anonymous-union-classes.md), [PR28](../_perfs/_completed/PR28-string-and-byte-literal-match-word-trie-lowering.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roux-webserver` 検証における手書き JSON シグナルデコーダ 75 SLOC と `src/derive.rs` の `Json.Value` 経由導出コードの比較から起票） |
| 承認 | 要確認（`Encode` / `Decode` 型クラスへのストリーミングメソッド追加と既存の手書き `instance Encode<T>` / `Decode<T>` に対する既定フォールバック設計の確定） |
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
     - `{"field1":` や `,"field2":` といった静的 JSON キーリテラル断片を**コンパイル時にエスケープ済みの静的バイト列定数**として `Vec<ubyte>` へ一括 `memcpy` し、各フィールド値（整数なら [D20](_completed/D20-ascii-integer-byte-parse-and-format.md) の 2 桁テーブル直接書出し、`string` / `utf8string` なら直接 JSON エスケープ書出し）をバッファへ直書きする。中間確保 **0 回**！
   - **レコードのストリーミング `Decode`**:
     - [D28](_completed/D28-json-zero-alloc-byte-pull-reader-and-dup-key-fastpath.md) のゼロ確保 `SliceReader` を回し、キー名バイト列を（[PR28](../_perfs/_completed/PR28-string-and-byte-literal-match-word-trie-lowering.md) のワード比較木で！）照合してローカルの `Maybe<FieldType>` スロットへ直接デコードする。
     - 未知キーは `SliceReader` のゼロ確保 `skip_value` で読み飛ばす（ただし RFC 8259 文法エラーと重複キー検査は既存 `Json.parse` + `Decode` の仕様と整合させる：既知フィールドの重複はビットマスク 1 命令で即検出でき、未知フィールド間の重複キーも仕様どおり扱うか明記する！）。
     - `Maybe<T>` フィールドの省略時 `None` 補完、必須フィールド欠落時の `MissingField` エラーは既存の `deriving (Decode)` と **100% 同一** にする。
   - **共用体（`union` および匿名共用体 [A26](_completed/A26-anonymous-union-classes.md)）の対応**:
     - タグ付き共用体・列挙共用体は直接ストリーミング読み書きし、先読み（値種別判定）を使う匿名共用体（A26）もトークン種別覗き見（boolean / number / string / array / object）で中間 `Value` なしに直接分岐できる（複雑なネスト時は部分 `Value` 読み取りへ安全にフォールバック可能）。
   - **手書き `instance` との互換**:
     - 利用者が従来の `encode` / `decode` メソッドだけを手書き実装した型については、型クラスの既定メソッド（またはコンパイラ自動補完アダプタ）が自動的に `Value` 経由でバッファ書出し／`SliceReader` からの部分 `Value` 構築を行って接続する。逆に `deriving (Encode, Decode)` 型に対して従来の `Json.encode` / `Json.decode`（`Value` 返却／受け取り）を呼んだ場合も従来どおり動作する。

## テスト計画

- 既存の `tests/json.rs`・`tests/json.mjs`・`tests/anonymous_unions.rs` のすべての `deriving (Encode, Decode)` 型および手書き `Encode` / `Decode` インスタンス型について、`Json.encode_utf8` の出力が `Json.encode` + `Json.to_utf8string` と **1 byte 単位で完全一致** し、`Json.decode_utf8` の成功値・失敗エラー種別（`MissingField`, `UnknownCase`, `ExpectedType`, `NumberRange`, `DuplicateKey`, `TooDeep`, `InvalidUtf8` 等）が **完全一致** することを差分ファズ含め検証する。
- `Copy` フィールドのみを持つレコード（例: `record Signals { delay: Maybe<i64>, count: i64, active: bool }`）において、容量確保済み `Vec<ubyte>` への `Json.encode_into` と `ref [ubyte]` からの `Json.decode_bytes` の両方で **`Alloc.count` のヒープ確保回数が `0` 回** であることを native / WASM × `-O0` / `-O3` で検証する！
- `encode_into` の途中で `NonFinite`（`NaN` / `Inf`）エラーが発生した際、出力先 `Vec<ubyte>` の長さと既存内容が呼び出し前の状態に完全にロールバックされることを検証する。

## 受け入れ条件

- [ ] `deriving (Encode, Decode)` 型の `Json.encode_into` / `Json.decode_bytes`（`Copy` フィールド構成時）がヒープ確保 **0 回** で動作する。
- [ ] 手書きの `Encode` / `Decode` インスタンスを含む全既存 JSON テストと出力・エラー意味論が 100% 互換である。
- [ ] 構造体配列のシリアライズ／デシリアライズベンチマークで現行 `Json.Value` 経由比の大幅な高速化と確保削減が実測確認される。
- [ ] `docs/language.md`・`Tsuzuri-Reference` が更新されている。

## 対象外

- スキーマレスな動的 JSON 操作そのもの（`Json.Value` を直接操作するコードは既存の `Json.parse` / `to_utf8string` をそのまま使う）。
