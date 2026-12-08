# D32: UTF-8 エラー位置特定・ゼロコピー借用検証・Lossy 置換（`U+FFFD`）・チャンク跨ぎストリーミングデコード API

| 項目 | 内容 |
| --- | --- |
| ID | D32 |
| 優先度 | P2（ネットワーク・ファイルチャンク読み込み・外部プロセス出力・バイナリ解析で必須となるエラー位置診断・ゼロコピー文字列借用・`U+FFFD` 修復を標準提供する） |
| 規模 | M |
| 依存 | [D02](D02-string-library.md), [C03](C03-slices.md), [D19](D19-utf8string-zero-copy-bytes-and-validation.md), ([PR29](../../_perfs/_completed/PR29-utf8-shift-dfa-and-simd-boundary-continuation.md)) |
| 後続 | – |
| 関連 | [E24](../E24-buffered-io-reader-and-writer.md), [D28](D28-json-zero-alloc-byte-pull-reader-and-dup-key-fastpath.md), [A28](A28-function-results-retain-ref-arguments.md), [PR05](../../_perfs/_completed/PR05-utf-simd.md) |
| 状態 | done |
| 起票 | 2026-12-07（[A Better UTF-8 Automaton](https://orlp.net/blog/utf8-dfa/) の `partial(s)` エラー回復特性の評価と `Utf8String` / `String` API の機能ギャップ調査から起票） |
| 承認 | 承認済み（`Utf8String.Error`・`valid_up_to`・`try_borrow`・`validate`・`from_slice_lossy`・`String.from_utf8_lossy`・`StreamDecoder`・`StreamStep`・`empty_decoder`・`decoder_has_pending`・`decode_step`・`push_lossy`・`finish_lossy` を実装） |
| 改善する劣位 | ① [D19](D19-utf8string-zero-copy-bytes-and-validation.md) でも `ref [ubyte]` からヒープ確保なしで `ref utf8string` を借りる逆方向ゼロコピー検証 API がない点、② UTF-8 検証失敗時に「不正位置」と「チャンク末尾の途中切断か不正バイト列か」を取得できない点、③ 不正バイト列を Unicode 標準通りに `U+FFFD` へ置換する Lossy 変換 API がない点 |
| 主な影響ファイル | `std/Utf8String.tz`, `src/check.rs`, `src/check/builtins.rs`, `src/llvm.rs`, `src/llvm_bulk.rs`, `src/llvm_strings.rs`, `src/llvm_layout.rs`, `src/effects.rs`, `src/pinned_rules.rs`, `src/runtime/generate_utf.py`, `src/runtime/string_scalar.ll`, `src/runtime/string_v128.ll`, `src/runtime/string_cpu.ll`, `src/runtime/cpu.c`, `tests/strings.rs`, `tests/strings.mjs`, `tests/utf_simd.mjs`, `tests/std_argument_order.rs`, `docs/language/01-overview-and-declarations.md`, `docs/language/03-types-and-memory.md`, `docs/architecture/04-ownership-and-lowering.md` |

## 目的

[D19](D19-utf8string-zero-copy-bytes-and-validation.md)（`Utf8String.as_bytes`・`is_valid`・`from_slice`）と重複しない上位テキスト境界機能として、32-bit Shift-DFA（[PR29](../../_perfs/_completed/PR29-utf8-shift-dfa-and-simd-boundary-continuation.md)）が持つ **「未完了消費バイト数 `partial(s)` の $O(1)$ 抽出」** を活かし、以下の 4 機能を提供する：

1. **ゼロコピー借用検証（`ref [ubyte]` → `Result<ref utf8string, Utf8String.Error>`）**: 検証に成功したバイトスライスを**ヒープ確保 0 回・コピー 0 回**のまま `ref utf8string` として借用返却する（`as_bytes` の逆方向ゼロコピー変換）。
2. **正確なエラー位置と途中切断の判別（`valid_up_to`・`Error`）**: Rust の `std::str::Utf8Error` と同様に、先頭からの有効プレフィックス長 `valid_up_to` と、不正部分長 `error_len: Maybe<i64>`（`None`＝入力末尾での 1〜3B 途中切断、`Some (1..=3)`＝確定した不正 maximal subpart 長）を返す。
3. **Unicode / WHATWG 準拠の Lossy 置換変換（`from_slice_lossy`・`String.from_utf8_lossy`）**: 不正 UTF-8 シーケンスを Unicode Standard §3.9 D93b（WHATWG Encoding Standard）の maximal subpart 規則に従って `U+FFFD`（`EF BF BD` / `0xFFFD`）へ決定的に置換する。
4. **ヒープ確保ゼロのチャンク跨ぎストリーミングデコーダ**: `File.read` や `Net.read` / [E24](../E24-buffered-io-reader-and-writer.md) `BufReader` の任意バイト境界チャンク列を、最大 3 バイトのインライン保留状態のみで安全にテキスト化する。

## 現状

- **逆方向ゼロコピー借用の欠如**:
  - `%tz.array`（`[ubyte]`）と `%tz.utf8string` はどちらも実行時表現が `{ ptr, i64 }` で完全に同一である。[D19](D19-utf8string-zero-copy-bytes-and-validation.md) は `as_bytes :: ref utf8string -> ref [ubyte]` で順方向のゼロコピー借用を導入するが、逆方向の `from_slice :: ref [ubyte] -> Maybe<utf8string>` は所有 `utf8string` を新規ヒープ確保して `memcpy` する。そのため、ソケット受信バッファやメモリマップ領域 `ref [ubyte]` を `Json.parse` や `Regex.find_utf8` 等の `ref utf8string` を取る API に渡すだけで毎回コピーが発生する。
- **エラー位置・途中切断情報の欠如**:
  - `is_valid` / `from_slice` / `from_bytes` はすべて `bool` または `Maybe` のみを返す。パーサの診断メッセージで不正 UTF-8 のバイトオフセットを報告したり、ストリーム読み込みで「チャンク末尾で 3 バイト文字の 2 バイト目まで届いているだけなので次の `read` を待つべき」なのか「その場で `InvalidEncoding` を返すべき」なのかを区別したりするには、利用者が自前で UTF-8 状態機械を書くしかない。
- **Lossy 変換の欠如**:
  - UTF-16 `string` には孤立サロゲートを `U+FFFD` に置換する `String.to_well_formed` が存在するが、外部プロセス出力（`Process.run`）・ログ・古いテキスト混在データを落とさずに読むための UTF-8 Lossy 変換が標準ライブラリに存在しない。

## 仕様（案）

標準ライブラリ規約（D-59: 対象の `bytes` / `decoder` を最後の引数）および借用安全性規則（A28）に従う：

1. **エラー型と有効プレフィックス検査**:
   - `record Error { valid_up_to: i64, error_len: Maybe<i64> } deriving (Eq, Display)`（`Utf8String` モジュール内）
     - `valid_up_to`: `0 <= valid_up_to < bytes.length` を満たす最大の整形式 UTF-8 文字境界オフセット（`bytes[0..<valid_up_to]` は常に有効な UTF-8 であることが保証される）。
     - `error_len`:
       - `Maybe.None`: `bytes[valid_up_to..]`（長さ 1〜3 バイト）が有効なマルチバイト文字の先頭プレフィックスであり、続きのバイトが来れば有効になり得る状態（途中切断）。
       - `Maybe.Some len`（`1 <= len <= 3`）: `bytes[valid_up_to ..< valid_up_to + len]` が Unicode Standard D93b の maximal subpart であり、後続に何が来ても不正が確定している状態。
   - `Utf8String.valid_up_to :: ref [ubyte] -> i64`
     - 全体が有効なら `bytes.length`、不正または末尾切断があれば上記の `valid_up_to` を返す。`@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`・`pure`。
2. **ゼロコピー借用検証**:
   - `Utf8String.validate :: ref [ubyte] -> Result<ref utf8string, Error>`（および簡易版 `Utf8String.try_borrow :: ref [ubyte] -> Maybe<ref utf8string>`）
     - 有効な場合は、入力 `bytes` と同一の `{ ptr, length }` を指す共有借用 `ref utf8string` を **ヒープ確保 0 回・コピー 0 回** で返す。
     - 返却された `ref utf8string` は入力 `bytes` の共有借用を保持する（A28 規則により、一時配列からの逃避は `E1013`、借用生存中の変更は `E1014` でコンパイル時に拒否される）。
     - `@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`・`pure`。
3. **Shift-DFA の `partial(s)` を用いた WHATWG / Unicode 準拠 Lossy 変換**:
   - `Utf8String.from_slice_lossy :: ref [ubyte] -> utf8string`
   - `String.from_utf8_lossy :: ref [ubyte] -> string`
   - アルゴリズムと意味論：
     - 先頭から SIMD バリデータ（[PR29](../../_perfs/_completed/PR29-utf8-shift-dfa-and-simd-boundary-continuation.md)）で有効区間を高速走査し、入力全体が有効な場合（通常ケース）は `from_slice` / `String.from_utf8` と同じく 1 回の確保と一括コピー／SIMD 変換で完了する。
     - 不正区間を含む場合は 32-bit Shift-DFA で `t = step(s, b)` を進め、`is_error(t)` となった時点で `p = partial(s)`（`0..=3`）を読む：
       - `p == 0` のとき：`b` 自体が不正開始バイトなので 1 バイト消費して `U+FFFD` を出力し、`s = DFA_ACCEPT` で `i + 1` へ進む。
       - `p > 0` のとき：直前の `p` バイト（例: `0xE0` の後に `0x80` が来た場合の `0xE0` 1 バイト、または `0xE4 0xB8` の後に `'A'` が来た場合の 2 バイト）を 1 個の `U+FFFD` に置換し、現在のバイト `b` は消費せずに `s = DFA_ACCEPT` から再評価する。
       - 入力末尾で `s != DFA_ACCEPT`（`partial(s) > 0`）のまま終端に達した場合は、末尾の不完全プレフィックス全体を 1 個の `U+FFFD` に置換する。
     - これにより、`0xE0 0x80` → `"\u{FFFD}\u{FFFD}"`、`0xED 0xA0 0x80`（UTF-8 化されたサロゲート）→ `"\u{FFFD}\u{FFFD}\u{FFFD}"`、`0xE4 0xB8 0x41` → `"\u{FFFD}A"` といった Unicode / WHATWG / Node `TextDecoder("utf-8", { fatal: false })` / Rust `String::from_utf8_lossy` の仕様と全入力で 1 ビットも違わず一致する！
4. **値型ストリーミングデコーダ（ヒープ確保ゼロ）**:
   - `record StreamDecoder { ... }`（内部に `pending: [ubyte; 3]` と `pending_len: ubyte` のみを持つ 4 バイト `Copy` 値型）
   - チャンク `chunk: ref [ubyte]`（および `eof: bool`）を受け取り、前回末尾の 1〜3B 保留分を結合した先頭 1 文字と、残りのゼロコピー有効プレフィックスを切り出せる補助関数（`StreamDecoder.empty`・`push` / `finish`）を提供し、4 KiB チャンク境界でマルチバイト文字が分断されても文字化けや不要な全体コピーを起こさないようにする。

## 設計

1. [PR29](../../_perfs/_completed/PR29-utf8-shift-dfa-and-simd-boundary-continuation.md) の SIMD バリデータ＋32-bit Shift-DFA を共通利用し、「SIMD で最初の不正 16/32B 窓まで一気にスキップ → その窓の先頭から Shift-DFA の `step` / `is_error` / `partial` で正確な `valid_up_to` と `error_len` を算出」する共通ランタイム関数 `@tz.utf8string.validate_detail(ptr, i64) -> { i64, i64 }` を設ける。
2. `src/ownership/call_facts.rs` に、`Utf8String.validate` / `try_borrow` が引数 `bytes` の共有借用を結果（`Result` / `Maybe` 内の `ref utf8string` — 必要に応じて [A46](../A46-union-named-regions.md) の共用体 region または専用組み込み表現と連携）へ引き継ぐ規則を登録する。もし [A46](../A46-union-named-regions.md) 着手前に先行実装する場合は、`Maybe<ref utf8string>`（niche 最適化済みポインタ／長さ表現、`Array.try_findr` と同じ既存の `Maybe<ref T>` 仕組み）を Phase 1 として先行提供し、`Result<ref utf8string, Error>` または `(Maybe<ref utf8string> * Maybe<Error>)` の形を選べるようにする。
3. `docs/language.md`・`Tsuzuri-Reference`・`tests/std_argument_order.rs` を更新する。

## テスト計画

- **参照実装との全件照合**:
  - Node.js の `new TextDecoder("utf-8", { fatal: false }).decode(bytes)` を参照オラクルとして、`from_slice_lossy` と `String.from_utf8_lossy` の出力が Unicode 表 3-7 の全不正パターン（過長 `0xC0 0xAF`、`0xE0 0x80 0x80`、サロゲート `0xED 0xA0 0x80`、`0xF4 0x90 0x80 0x80`、1〜3B 切断＋直後の ASCII、連続不正バイト、空入力、純 ASCII、長大混在文字列）で 100% 一致することを native（全 5 ホスト）および WASM（`simd128` 有無、`-O0` / `-O3`、`compact` 文字列モード含む）で検証する。
- **`valid_up_to` / `error_len` 境界検証**:
  - 有効なマルチバイト文字の 1B 目・2B 目・3B 目でスライスを切った場合に `error_len == None` かつ `valid_up_to` がその先頭バイト位置を指すこと、および確定不正バイト（例: `0xFF` や `0xE0 0x80`）では即座に `error_len == Some 1` になることを検証する。
- **ゼロコピー・借用安全性検証**:
  - `Alloc.count` により `valid_up_to`・ゼロコピー借用検証がヒープ確保 **0 回** で動作すること、および一時バッファから借用 `ref utf8string` を外へ返すと `E1013` になることを確認する。
- **ストリーミング境界テスト**:
  - ASCII・2B・3B・4B・不正バイトを含むバイト列を **1 バイト刻み・3 バイト刻み・7 バイト刻み・16 バイト刻み** の全分割幅で `StreamDecoder` に流し込み、一括 `from_slice_lossy` / `validate` と結果が完全一致することを検証する。

## 受け入れ条件

- [x] `valid_up_to`・`Error`（途中切断 `None` と確定不正 `Some (1..=3)` の区別）・ゼロコピー `ref utf8string` 借用検証が実装され、確保 0 回かつ借用安全（`E1013` / `E1014`）に動作する。
- [x] `from_slice_lossy` と `String.from_utf8_lossy` が全テストケースで WHATWG / `TextDecoder` の `U+FFFD` 置換結果と 100% 一致する。
- [x] チャンク分割ストリーミングデコードが任意のチャンク境界（1B 刻みを含む）で一括処理と同一結果を返す。
- [x] `tests/std_argument_order.rs`・`docs/language.md`・`Tsuzuri-Reference` が更新・通過している。

## 対象外

- UTF-8 以外のレガシー文字コード（Shift_JIS・EUC-JP・ISO-8859-*・UTF-16LE/BE バイトストリーム）の変換テーブル同梱（標準ライブラリ肥大化を避けるため外部パッケージ領域とする）。

## 実装と検証（2026-12-08）

- **共有 `ref utf8string` の 16 バイト記述子値渡し化（`Type::is_descriptor_ref`）**:
  - `ref [T]`（`C03`）と同様に共有借用 `ref utf8string` を `%tz.utf8string`（`{ ptr, i64 }`）の 16 バイト値記述子として引き渡し、`Maybe<ref utf8string>` に `Niche::NegativeLength`（`length == -1` が `None`）を適用した。これにより一時スロットへのポインタを経由せず、`ref [ubyte]` の部分スライスから `Result<ref utf8string, Utf8String.Error>` や `Maybe<ref utf8string>`、レコード `StreamStep { r }` を関数呼び出し境界を越えてヒープ確保 0 回・コピー 0 回で返却でき、`E1013`（一時配列からの逃避）および `E1014`（借用生存中の変更）も静的に検査される。
- **SIMD＋Shift-DFA `partial(s)` による `@tz.utf8string.validate_detail` と Lossy 変換**:
  - `src/runtime/string_scalar.ll`・`src/runtime/generate_utf.py`（`string_v128.ll`）・`src/runtime/cpu.c`（`tsuzuri_cpu_utf8_detail`: `baseline`/`sse42`/`avx2`/`avx512`）・`src/runtime/string_cpu.ll` に `@tz.utf8string.validate_detail(ptr, i64) -> { i64, i64 }` を実装した。SIMD 境界跨ぎ検査で最初の不正窓まで $O(n/W)$ でスキップし、Shift-DFA の `PARTIAL_PACKED = 0x2010114084044003`（`(PARTIAL_PACKED >> (2 * (s & 31))) & 3`）から $O(1)$ で `valid_up_to` と途中切断（`-1`）／確定不正 maximal subpart 長（`1..=3`）を決定する。
  - `@tz.utf8string.from_slice_lossy` および `@tz.string.from_utf8_lossy`（UTF-16 モード・`TSUZURI_STRINGS=compact` モード双方）を実装し、整形式入力では単発確保・高速変換経路（`@tz.string.from_valid_utf8` / `llvm.memcpy`）をそのまま通り、不正区間のみ Unicode Standard §3.9 D93b（WHATWG Encoding Standard）に従って `U+FFFD`（`EF BF BD` / `0xFFFD`）へ置換する。
- **`std/Utf8String.tz` の公開 API と 4 バイト `Copy` ストリーミングデコーダ**:
  - `Error { valid_up_to: i64, error_len: Maybe<i64> }`、不透明 4 バイト値型 `StreamDecoder`（`E1022` で内部表現を保護）、`StreamStep { r }`、`valid_up_to`、`try_borrow`、`validate`、`empty_decoder`、`decoder_has_pending`、`decode_step`、`push_lossy`、`finish_lossy` を実装した（`valid_up_to`・`try_borrow`・`validate`・`empty_decoder`・`decoder_has_pending`・`decode_step` はすべて `@no_alloc @no_copy @no_trap @terminates` を満たす）。
- **検証**:
  - `tests/strings.rs`（`utf8_error_offset_zero_copy_borrow_lossy_and_streaming`）で Native/WASM（`-O0`/`-O3`）および `utf16`/`compact` の全組み合わせ、`Alloc.snapshot` による確保 0 回証明、`E1013`/`E1014`/`E1022` 負例、`1B`/`3B`/`7B`/`16B` チャンク分割一致を確認。
  - `tests/strings.mjs` で Node.js `new TextDecoder("utf-8", { fatal: false })` との全件照合（Unicode 表 3-7 全不正パターン・チャンク分割ストリーミング含む）を `utf16`/`compact`・Native/WASM・`-O0`/`-O3` で確認。
  - `tests/utf_simd.mjs --quick` でガードページ隣接バッファおよび CPU ディスパッチ（`baseline`/`auto`）・WASM（scalar/`simd128`）の全差分テスト通過を確認。
