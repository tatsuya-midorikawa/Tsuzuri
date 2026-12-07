# PR30: 検証済み `utf8string` の無検証 UTF-16 高速計数・変換と標準 I/O・CBOR の UTF-8 二重検証解消

| 項目 | 内容 |
| --- | --- |
| ID | PR30 |
| 分類 | 実行速度・メモリ効率（型不変条件に基づく冗長な UTF-8 再検証パスと中間ヒープ確保の除去） |
| 優先度 | P2（`String.from_utf8`・文字列表示・`File.read_text`・`IO.readln`・`Cbor.decode` の UTF-8 走査パス数と一時バッファ確保を削減する） |
| 規模 | M |
| 依存 | [PR05](_completed/PR05-utf-simd.md), [PM03](_completed/PM03-compact-strings.md), ([D19](../_features/_completed/D19-utf8string-zero-copy-bytes-and-validation.md)), ([PR29](_completed/PR29-utf8-shift-dfa-and-simd-boundary-continuation.md)) |
| 後続 | – |
| 関連 | [D02](../_features/_completed/D02-string-library.md), [E08](../_features/_completed/E08-os-api.md), [D08](../_features/_completed/D08-json-serialization.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`Utf8String` 関連処理全般の横断調査における `src/llvm.rs`・`std/Os.tz`・`std/IO.tc`・`std/Cbor.tz` のパス数分析から起票） |
| 承認 | 不要（公開 API・エラー値・トラップ契約を変えない内部ランタイム・標準ライブラリ実装の最適化） |
| 改善する劣位 | ① 型不変条件で整形式が保証された `utf8string` を `String.from_utf8` / `to_string` / `Display` で変換する際も毎回 UTF-8 妥当性検証をやり直している点、② `Os.decode`（`File.read_text`）・`Os.split_names`・`IO.try_readln`・`Cbor.decode` が中間 `utf8string`（および一時 `[ubyte]`）を確保して UTF-8 検証を 2 回実行している点 |
| 主な影響ファイル | `src/llvm.rs`, `src/llvm/emitter_builtins.rs`, `src/llvm_display.rs`, `src/llvm_bulk.rs`, `src/check/builtins.rs`, `src/runtime/generate_utf.py`, `src/runtime/string_scalar.ll`, `src/runtime/string_v128.ll`, `src/runtime/string_cpu.ll`, `src/runtime/string_compact.ll`, `src/runtime/cpu.c`, `std/Os.tz`, `std/IO.tc`, `std/Cbor.tz`, `tests/strings.mjs`, `tests/os.mjs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/run-utf.mjs`（`utf_from_utf8`）、`benchmarks/run-cpp.mjs`（`cpp/utf8_roundtrip`）、`File.read_text`／`Cbor.decode` テキスト配列の実行時間および `Alloc.count`／`Alloc.bytes` |

## 目的

1. コンパイラの型不変条件によって **常に整形式 UTF-8 であることが保証されている `utf8string` 値** から `string`（UTF-16、または `PM03` の Latin-1 コンパクト文字列）への変換において、冗長な UTF-8 構造検証を省き、レーン独立な SIMD バイト分類（`popcount` / ベクトル加算）だけで出力長を高速計数する。
2. 標準ライブラリの `[ubyte]` → `string` 境界（`Os.decode`・`Os.split_names`・`IO.try_readln`・`Cbor.decode`）から、中間 `utf8string` や一時コピー配列のヒープ確保と **2 回目の UTF-8 全量検証** を除去する。

※ `std/Utf8String.tz` 内部の `utf8string -> utf8string` 操作（`slice`・`trim*`・`split` 等）における二重検証除去は [D19](../_features/_completed/D19-utf8string-zero-copy-bytes-and-validation.md) の範囲であり、本チケットはそれと重複しない **`utf8string -> string` 変換および `[ubyte] -> Result/Maybe<string>` 境界** を対象とする。

## 現状

1. **検証済み `utf8string` に対する冗長な再検証**:
   - `String.from_utf8`（`src/llvm.rs` 8959 行 `Builtin::StringFromUtf8`）、`to_string`（`src/llvm/emitter_builtins.rs` 781 行）、および `Display`／補間（`src/llvm_display.rs` 643 行）は、いずれも入力が `Type::Utf8String`（構築時点で検証済み）であるにもかかわらず `@tz.string.from_utf8` を呼んでいる。
   - `@tz.string.from_utf8` の計数段は過長符号・サロゲート・継続バイト整合・窓境界完結性をすべて検査するため、複雑なシャッフルと境界条件判定を伴う。しかし**既に有効な UTF-8 バイト列であれば、UTF-16 コード単位数は隣接バイトに一切依存しない単純な式 `count(sbyte >= -64) + count(ubyte >= 240)` と厳密に一致する**（1/2/3B 文字は先頭バイト 1 個＝1 UTF-16 単位、4B 文字は先頭バイト `>= 0xF0` がさらに +1 されてサロゲートペア 2 単位になるため）。
   - `TSUZURI_STRINGS=compact`（`src/runtime/string_compact.ll` 336 行 `@tz.string.from_utf8`）でも、整形式が既知なら継続バイト構造検査は不要であり、全バイトが `< 0x80` ならそのまま ASCII `memcpy`、全バイトが `< 0xC4`（すなわち最大コードポイントが `U+00FF` 以下）なら `count(sbyte >= -64)` 個の Latin-1 文字列へ直行できる。
2. **標準 I/O・OS・CBOR での二重検証と中間ヒープ確保**:
   - `std/Os.tz` の `Os.decode`（`File.read_text` が使用）および `std/IO.tc` の `IO.try_readln` は、`Utf8String.from_bytes bytes` で UTF-8 全体を検証した直後に `String.from_utf8 (ref text)` を呼び、**同じバイト列をもう一度最初から検証＋計数**した上で中間 `text` のバッファを解放している。
   - `std/Os.tz` の `Os.split_names`（`Dir.list`・`Env.args` が使用）は、NUL 区切りごとに `new [ubyte](...)` でヒープ配列を新規確保してコピーし、`Utf8String.from_bytes`（検証 1 回目）→ `String.from_utf8`（検証 2 回目）→ 一時バッファ解放を繰り返している。
   - `std/Cbor.tz`（337 行、major type 3 テキスト文字列）は、1 バイトずつ `Vec.push_owned` でコピーしてから `Vec.to_array` → `Utf8String.from_bytes`（検証 1 回目）→ `String.from_utf8`（検証 2 回目）を行っている。

## 仕様（案）

1. **ランタイムの検証付き入口の維持と検証済み専用入口の分離**:
   - **重要（既存テスト契約の保護）**: `tests/strings_runtime.c` 等の C ランタイムハーネスは `@tz.string.from_utf8` に不正 UTF-8 を直接渡して 28 件のトラップ（`runtime_trap_count`）を検査している。したがって `@tz.string.from_utf8` のシグネチャと未検証入力に対するトラップ動作は 1 ビットも変えない。
   - 新たに内部ランタイム関数 `@tz.string.from_valid_utf8(ptr %source, i64 %byte_length) -> %tz.string`（および CPU ディスパッチ版）を用意し、コンパイラが `Type::Utf8String` から変換する箇所（`Builtin::StringFromUtf8`・`to_string`・`Display`）のみをこちらへ接続する：
     - 計数段は 16/32/64B ベクトルで `(sbyte >= -64)` と `(ubyte >= 240)` を数えるだけの純粋リダクションとし、窓境界跨ぎによるスカラー脱落ゼロで UTF-16 単位数を算出する（上限 `2^53 - 1` 検査は維持する）。
     - `units == byte_length` なら全 ASCII が確定するため即座に `@tz.string.from_ascii`（`compact` 時は Latin-1 `memcpy`）を実行する。
2. **標準ライブラリ内部専用の単一パス変換組み込み**:
   - `std` 非公開組み込み `String.__try_from_utf8_slice :: ref [ubyte] -> Maybe<string>` を追加する：
     - 既存の検証付き計数器（`@tz.string.utf8_to_utf16_length` / `tsuzuri_cpu_utf8_to_utf16(ptr, len, null)`、および `compact` の `@tz.string.utf8_scan`）を **1 回だけ** 呼び、不正（`< 0`）なら **ヒープ確保 0 回** で `Maybe.None` を返し、有効なら最終の `%tz.string` だけを 1 回確保して書き込む。
   - `std/Os.tz`（`Os.decode`・`Os.split_names`）、`std/IO.tc`（`IO.try_readln`）、`std/Cbor.tz`（major type 3）を、入力スライス `ref bytes[start ..< end]` に対する `String.__try_from_utf8_slice` 1 回呼び出しへ置き換え、中間 `Vec<ubyte>` / `[ubyte]` / `utf8string` の確保・コピーと二重検証を完全に除去する。

## 設計

1. `src/runtime/generate_utf.py`・`src/runtime/cpu.c`・`src/runtime/string_compact.ll` に `@tz.string.from_valid_utf8` を追加し、`src/llvm_strings.rs` の `STRING_TAKEN` 層とも整合させる。
2. `src/check/builtins.rs`・`src/llvm_bulk.rs` に `std` 専用組み込み `String.__try_from_utf8_slice` を追加し、公開名前空間には露出させない（[D19](../_features/_completed/D19-utf8string-zero-copy-bytes-and-validation.md) の `__from_valid_slice` と同じ可視性規則）。
3. `std/Os.tz`・`std/IO.tc`・`std/Cbor.tz` を更新し、エラー種別・エラーオフセット（特に `Cbor.decode` の `InvalidUtf8` 位置 `start`）が既存仕様と完全一致することを保つ。

## テスト計画

- `tests/strings.mjs`（`runtime_trap_count` 28 件を含む全ケース）・`tests/utf_simd.mjs`・`tests/os.mjs`・`tests/json.mjs`（CBOR スイート含む）が native / WASM（`simd128` 有無）・`-O0` / `-O3`・`TSUZURI_STRINGS=utf16|compact` の全組み合わせで通過することを確認する。
- `Alloc.count` テストにより：
  - 不正 UTF-8 バイト列に対する `Os.decode` および `Cbor.decode` のテキスト復号失敗時に不要な中間文字列確保が発生しないこと。
  - 有効な UTF-8 に対する `Os.split_names` と `Cbor.decode` の確保回数が要素あたり 1 回（最終 `string` のみ）に削減されること。
- `benchmarks/run-utf.mjs`（`utf_from_utf8`）と `benchmarks/run-cpp.mjs`（`cpp/utf8_roundtrip`）の前後比較を記録する（注意: `Alloc.count` を固定検査している既存ベンチマーク行がある場合は M3 変化を明記して整合を確認する）。

## 受け入れ条件

- [ ] `Type::Utf8String` からの `String.from_utf8` / `to_string` / `Display` が再検証なしのレーン独立 SIMD 計数経路を通る一方、`@tz.string.from_utf8` の直接呼び出しトラップ契約（28 件）が維持されている。
- [ ] `Os.decode`・`Os.split_names`・`IO.try_readln`・`Cbor.decode` から中間コピーと二重 UTF-8 検証が除去され、全境界ケース（空文字・サロゲート・過長・末尾切断・CBOR エラー位置）が既存と完全一致する。
- [ ] 全対応ターゲット（5 ホスト＋WASM、`utf16` / `compact`）でテストが通過し、計測結果が `docs/benchmarks.md` に記録されている。

## 対象外

- 利用者向けの公開 `[ubyte] -> Result<string, Utf8String.Error>` や Lossy 変換 API の新設（[D32](../_features/D32-utf8-error-offset-lossy-and-streaming-decoder.md) で扱う）。
