# D19: `Utf8String` と `[ubyte]` のゼロコピー借用・非消費 UTF-8 検証（`as_bytes`・`is_valid`・`from_slice`）

| 項目 | 内容 |
| --- | --- |
| ID | D19 |
| 優先度 | P1（ネットワーク・ファイル・バイナリプロトコルと UTF-8 テキスト間の不要なヒープ複製と二重検証を解消する） |
| 規模 | M |
| 依存 | [D02](_completed/D02-string-library.md), [C03](_completed/C03-slices.md), ([PR05](../_perfs/_completed/PR05-utf-simd.md)) |
| 後続 | – |
| 関連 | [D14](_completed/D14-text-class.md), [PR12](../_perfs/PR12-flat-array-slice-memcpy-and-memcmp.md), [E22](E22-net-buffer-io-and-nodelay.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roc-redis` を参考にした Redis 実装と `std/Utf8String.tz`・`src/llvm_bulk.rs` の調査から起票） |
| 承認 | 要確認（公開関数名 `Utf8String.as_bytes`・`is_valid`・`from_slice` の確定） |
| 改善する劣位 | `Utf8String.to_bytes`／`from_bytes` がともに所有権消費のみのため借用変換に毎回コピーが要り、さらに `Utf8String.slice`／`trim`／`split` が境界確認済み部分列を 1 バイトずつ push した上で UTF-8 全体を再検証している |
| 主な影響ファイル | `std/Utf8String.tz`, `src/check/builtins.rs`, `src/llvm_bulk.rs`, `src/ownership/call_facts.rs`, `src/effects.rs`, `src/pinned_rules.rs`, `tests/strings.rs`, `tests/strings.mjs`, `tests/std_argument_order.rs`, `docs/language.md`, `docs/architecture.md` |

## 目的

1. `ref utf8string` の内部 UTF-8 バイト列をヒープ確保・コピーなしで `ref [ubyte]` として借りる `Utf8String.as_bytes`、および借用バイトスライス `ref [ubyte]` を消費せずに検証・構築する `Utf8String.is_valid`・`Utf8String.from_slice` を提供する。
2. `std/Utf8String.tz` 内部で既に有効な UTF-8 であることが不変条件により保証されている操作（`slice`・`sub`・`trim*`・`split`・`join`・`to_ascii_lower`・`to_ascii_upper`・`repeat`・`replace`）から、1 バイトずつの `Vec.push_owned` ループと冗長な `from_bytes` 再検証を除去する。

## 現状

- `Utf8String` のバイト変換 API は現在 `from_bytes :: [i8u] -> Maybe<utf8string>` と `to_bytes :: utf8string -> [i8u]` の 2 つだけで、どちらも所有値を消費する（`src/llvm_bulk.rs` 58〜90 行では `from_bytes` 失敗時に渡された配列ポインタを `@tz.free` する）。
- そのため、Redis の `BulkString (bytes: [ubyte])` を借用したまま UTF-8 妥当性を検査したり（`roc-redis` の `Reply.utf8` 相当）、逆に `ref utf8string` のコマンド名・引数をソケット送信やバイナリバッファへ書き込んだりする際、必ず `Utf8String.clone` や配列丸ごとコピーが発生した。
- さらに `std/Utf8String.tz`（90〜100 行ほか）を読むと、`Utf8String.slice` は `boundary text first && boundary text last` で文字境界を確認した後、`append_range` で 1 バイトずつ `Vec.push_owned` してコピーし、最後に `Utf8String.from_bytes` を呼んで `@tz.string.try_decode_utf8` ループによる UTF-8 検証を最初からやり直している。また `from_bytes` 自体も [PR05](../_perfs/_completed/PR05-utf-simd.md) の SIMD UTF-8 検証ではなく 1 文字ずつの `try_decode_utf8` ループになっている。

## 仕様（案）

標準ライブラリ規約（D-59: 対象を最後の引数）に従う：

1. **新規公開 API**:
   - `Utf8String.as_bytes :: ref utf8string -> ref [ubyte]`
     - 受け取った `ref utf8string` と同じメモリ領域・長さを指す共有スライス `ref [ubyte]` を返す。`@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`・`pure`。
     - 返却スライスは元の `utf8string` の共有借用を保持する（A28 / C03 と同一規則で、一時値から外へ逃がすと `E1013`、生存中の変更は `E1014`）。
   - `Utf8String.is_valid :: ref [ubyte] -> bool`
     - `bytes` が整形式 UTF-8（サロゲート符号位置 `U+D800..U+DFFF`・過長符号・`U+10FFFF` 超過を含まない）であるかを判定する。`@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`・`pure`。
   - `Utf8String.from_slice :: ref [ubyte] -> Maybe<utf8string>`
     - `is_valid bytes` のときのみ 1 回確保＋`@llvm.memcpy` で `Some utf8string` を返し、不正な場合は**一切ヒープ確保を行わずに** `None` を返す。
2. **既存 `from_bytes` と `std/Utf8String.tz` 内部の高速化**:
   - `is_valid`・`from_slice`・`from_bytes` の検証経路に [PR05](../_perfs/_completed/PR05-utf-simd.md) の高速 UTF-8 バリデータ（ASCII / マルチバイト SIMD 経路、全ホスト＋WASM で 100% 同一判定）を用いる。
   - `std/Utf8String.tz` 専用の非公開組み込み（例: `Utf8String.__from_valid_slice :: own i64 -> own i64 -> ref utf8string -> utf8string` および所有バッファを検証なしで包む内部関数）を用意し、文字境界確認済みの `slice`・`trim*`・`split` や ASCII 変換済みの `to_ascii_lower`／`upper` で二重検証と 1 バイト push ループをなくす（公開 API には未検証変換を絶対に出さない）。

## 設計

1. `src/check/builtins.rs`・`src/llvm_bulk.rs` に `Utf8StringAsBytes`・`Utf8StringIsValid`・`Utf8StringFromSlice`（および `std/Utf8String.tz` 専用の内部スライス切り出し組み込み）を追加する。
2. `src/ownership/call_facts.rs` で `Utf8String.as_bytes` が引数 0 の共有借用を結果スライスへ引き継ぐ（`Array.at` / スライス式と同じ扱い）ことを登録する。
3. 既存の UTF-8 検証ランタイム（`strings.ll` / PR05 SIMD 経路）を `is_valid`・`from_slice`・`from_bytes` で共通利用する。
4. `docs/language.md`・`Tsuzuri-Reference`・`tests/std_argument_order.rs` を更新する。

## テスト計画

- `Utf8String.as_bytes` がヒープ確保 0 回（`Alloc.count`）で動作し、一時値 `Utf8String.as_bytes (Utf8String.clone s)` を関数外へ返そうとすると `E1013` で拒否されることを確認する。
- `is_valid`・`from_slice`・`from_bytes` が有効な ASCII / 多言語 UTF-8、不正な継続バイト、過長エンコード、サロゲート半分、`0xF4 0x90 ...`、末尾切断のすべてで一致し、不正入力時の `from_slice` のヒープ確保回数が `0` であることを検証する（native / WASM、`-O0` / `-O3`、`compact` 文字列モード含む）。
- `Utf8String.slice`・`trim`・`split`・`to_ascii_lower` の全境界テスト（文字途中オフセットで `None` になるケースを含む）が維持されることを確認する。

## 受け入れ条件

- [ ] `Utf8String.as_bytes`・`Utf8String.is_valid`・`Utf8String.from_slice` が実装され、借用安全性と全エッジケースの UTF-8 判定が既存仕様と完全一致する。
- [ ] 不正バイト列に対する `from_slice` が確保 0 回で `None` を返し、`as_bytes` も確保・コピー 0 回で動作する。
- [ ] `Utf8String.slice` 等の標準関数から 1 バイト push ループと二重 UTF-8 検証が除去されている。
- [ ] `tests/std_argument_order.rs`・`docs/language.md`・`Tsuzuri-Reference` が更新・通過している。

## 対象外

- 不正バイト列を未検証で `utf8string` に変換する公開 `unsafe` 関数（`utf8string` の整形式不変条件を守るため公開しない）。
