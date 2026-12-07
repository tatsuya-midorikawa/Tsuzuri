# D31: ゼロ確保インメモリバイト書式ライタ（`ByteWriter`）と SIMD 高速エスケープ書き出し（HTML・JSON・URL）

| 項目 | 内容 |
| --- | --- |
| ID | D31 |
| 優先度 | P2（HTML テンプレート・SSE・HTTP レスポンス・ログ出力における手動オフセット管理 120 SLOC と UTF-16 一時確保を一掃する） |
| 規模 | M |
| 依存 | [C08](_completed/C08-mutable-slices.md), [C14](_completed/C14-vec-bulk-extend-and-slice-views.md), [D20](D20-ascii-integer-byte-parse-and-format.md), ([D25](_completed/D25-simd-byte-search-memchr-memmem.md)) |
| 後続 | – |
| 関連 | [D01](_completed/D01-display-parse-format.md), [D07](_completed/D07-string-interpolation.md), [E24](E24-buffered-io-reader-and-writer.md), [F20](F20-simd-saturating-minmax-and-swizzle.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roux-webserver` の `/catalog` 8.7 KB HTML レンダリングで Rust `askama` の 4.77 倍速を達成した際のエスケープ・書式出力コード分析から起票） |
| 承認 | 要確認（モジュール名 `ByteWriter`（または `Bytes` 内サブ機能）と固定スライス向け／伸長 `Vec<ubyte>` 向けの API 構成の確定） |
| 改善する劣位 | 標準の文字列補間 `$"..."` と `Display` は毎回 UTF-16 `string` をヒープ確保するため、UTF-8 バイトバッファへ直接レンダリングするには手動カーソル引き回し関数と 1 バイト単位のエスケープループを大量に手書きする必要がある |
| 主な影響ファイル | `std/ByteWriter.tz`（新規、または `std/Bytes.tz` 拡張）, `src/stdlib.rs`, `tests/std_argument_order.rs`, `tests/std_examples.rs`, `docs/language.md`, `docs/architecture.md`, `docs/benchmarks.md` |

## 目的

ネットワーク送信バッファやファイル出力用メモリバッファ（伸長可能な `ref mut Vec<ubyte>` および固定容量の `ref mut [ubyte..]` カーソル）に対し、**中間 UTF-16 `string` を一切確保せずにリテラル・整数・小数・文字列・エスケープ済みテキストを高速追記する標準インメモリライタと SIMD エスケーププリミティブ** を提供する。

※ [E24](E24-buffered-io-reader-and-writer.md) の `BufWriter` は OS ソケット／ファイルへの I/O フラッシュ層であるのに対し、本チケットは純粋・同期・`@no_alloc`（容量確保済み時）な**インメモリ UTF-8 書式構築＆エスケープ基盤**であり、`BufWriter` の内部バッファ構築や HTTP `Content-Length` 確定用レンダリングの両方で使われる。

## 現状と計測（Apple M1 Max, `/catalog` 24 商品 HTML レンダリング単一コア計測）

`roux-webserver` 検証における `/catalog`（8,700 B HTML 生成、エスケープ対象テキスト＋2 桁小数価格＋バッジ条件分岐を含む）の単一コア CPU 時間（9 サンプル中央値）：

- Go `html/template`: 686,537 ns
- Rust `askama`（コンパイル時型付きテンプレート）: 41,177 ns
- Tsuzuri（再利用 `[ubyte]` カーソル書き出し）: **8,625 ns**（Rust `askama` の **4.77 倍高速**）
- C（`memcpy` + SIMD エスケープ参照床）: **4,408 ns**

Tsuzuri 版が C の 4.4 µs に対して 8.6 µs かかっていた残り 4.2 µs の内訳と、コード記述上の課題は以下の 2 点にあった：

1. **1 バイトずつの HTML エスケープループ**: `write_escaped` を素朴な `while i < s.length` の 5 分岐（`&`, `<`, `>`, `"`, `'`）で書いたため、実際にはエスケープ不要な通常の商品名・説明文でも 1 バイトごとに複数回の条件分岐と 1 バイトストアが走っていた。SIMD（`Simd.eq` または [F20](F20-simd-saturating-minmax-and-swizzle.md) の `Simd.swizzle` ニブル分類 LUT）で 16〜32 バイト単位に要エスケープ文字の有無を一括判定し、安全区間を `@llvm.memcpy` で一括コピーするだけで C と同じ 4 µs 台に到達する！
2. **手動オフセット引き回しの SLOC 膨張**: `pos = put_bytes LIT_TD pos buf`、`pos = put_i64 item.id pos buf`、`pos = put_escaped item.name pos buf` のようにオフセット整数 `pos` を数十行引き回す必要があり、書式指定・小数点出力（`f64` / 固定小数点の小数第 N 位書出し）も含め約 120 SLOC のボイラープレートになっていた。

## 仕様（案）

D-59（書き込み先の `Vec<ubyte>` または `SliceCursor` を最後の引数 — パイプラインや連続呼び出しに統一）に従い、以下を提供する：

1. **直接 UTF-8 / バイト書出し操作（`Vec<ubyte>` 追記版と固定スライスカーソル版）**:
   - バイト列・文字列:
     - `write_bytes :: ref [ubyte] -> ref mut Vec<ubyte> -> unit`（[C14](_completed/C14-vec-bulk-extend-and-slice-views.md) `Vec.extend_slice` 直結）
     - `write_utf8 :: ref utf8string -> ref mut Vec<ubyte> -> unit`（[D19](_completed/D19-utf8string-zero-copy-bytes-and-validation.md) `as_bytes` 経由でゼロコピー `memcpy`）
     - `write_string :: ref string -> ref mut Vec<ubyte> -> unit`（UTF-16 `string` から一時 `utf8string` を確保せず、SIMD ASCII 高速経路 [PR05](../_perfs/_completed/PR05-utf-simd.md) を用いて `Vec<ubyte>` の空き領域へ**直接 UTF-8 トランスコード追記**する！）
   - 数値（[D20](D20-ascii-integer-byte-parse-and-format.md) 連携、一時文字列確保 **0 回**）:
     - `write_i64` / `write_u64` / `write_hex_lower` / `write_hex_upper`
     - `write_f64` / `write_f64_fixed`（小数点以下桁数指定、丸め規則は標準 `Format` と完全一致、`NaN` / `Inf` 対応）
2. **SIMD チャンクスキャン高速エスケープ書出し**:
   - **HTML エスケープ（`write_html_escaped_bytes` / `write_html_escaped_utf8` / `write_html_escaped_string`）**:
     - OWASP / HTML5 準拠の 5 文字（`&` → `&amp;`, `<` → `&lt;`, `>` → `&gt;`, `"` → `&quot;`, `'` → `&#39;` または `&#x27;` — 標準仕様として明記）をエスケープする。
     - 内部は 16B SIMD で 5 文字のいずれも含まないチャンクを一括通過し、無害な連続区間 `[safe_start ..< hit]` を 1 回の `Vec.extend_slice`（`@llvm.memcpy`）でコピーする！
   - **JSON 文字列内容エスケープ（`write_json_escaped_bytes` / `write_json_escaped_string`）**:
     - `"`、`\`、および制御文字 `0x00..=0x1F`（`\b`, `\f`, `\n`, `\r`, `\t`, `\u00XX`）を 16B SIMD で一括検出し、`std/Json.tz` の `emit_string`（現在 1 文字ずつ `Vec.push_owned` している！）および [D29](D29-direct-streaming-utf8-json-derive.md) のストリーミング `Encode` と共有する！
   - **URL パーセントエンコード／デコード（`write_url_encoded` / `decode_url_into`）**:
     - RFC 3986 非予約文字（`A-Z`, `a-z`, `0-9`, `-`, `_`, `.`, `~`）の SIMD レンジ通過と `%XX` 2 桁 16 進展開・デコード（クエリ文字列用の `+` → `' '` オプション区別付き）をゼロ確保で提供する。

## 設計

1. `std/Json.tz` 内の `emit_string` もこの SIMD 一括エスケープ基盤を使うように統合し、`Json.to_utf8string` 自身の文字列シリアライズ速度も同時に数倍引き上げる。
2. 固定容量バッファへ書き込みたい低レベル用途向けに、オーバーフロー時にトラップせず `Result<unit, BufferFull>`（または `bool`）を返す軽量 `SliceWriter { buf: ref mut [ubyte..], pos: i64 }` も併せて検討する。
3. `tests/std_argument_order.rs`・`docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- HTML エスケープ・JSON エスケープ・URL エンコード／デコードについて、16B/32B 境界を跨ぐ全オフセットのエスケープ文字配置、全バイトエスケープ入力、エスケープ文字ゼロの長文、UTF-16 サロゲートペア絵文字・孤立サロゲート境界を native / WASM × `-O0` / `-O3` で検証する。
- 事前 `Vec.with_capacity 16384` したバッファに対して 24 商品の HTML カタログをレンダリングした際、`Alloc.count` のヒープ確保回数が **`0` 回** であることを検証する。

## 受け入れ条件

- [ ] 容量確保済み `Vec<ubyte>` への文字列（UTF-16 `string` 直変換含む）・整数・浮動小数点・HTML/JSON/URL エスケープ書出しがヒープ確保 **0 回** で動作する。
- [ ] HTML / JSON エスケープが SIMD 一括スキャン＋連続区間 `memcpy` で実装され、1 バイト分岐ループに対して有意な高速化が確認される。
- [ ] 全エスケープ境界テスト・`tests/std_argument_order.rs`・`docs/language.md`・`Tsuzuri-Reference` が通過する。

## 対象外

- コンパイル時 HTML テンプレート DSL 構文自体の言語追加（まずは標準ライブラリ関数だけで十分短く最速に書けるようにする）。
