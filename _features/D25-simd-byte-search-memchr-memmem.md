# D25: SIMD バイト・部分列検索標準 API（`Bytes.find_byte`・`find_byte2`・`find_byte3`・`find_slice` = `memchr` / `memmem` 族）

| 項目 | 内容 |
| --- | --- |
| ID | D25 |
| 優先度 | P1（手書きの 64B SIMD ループ 30〜50 SLOC を 1 行の標準呼び出しに置き換え、ループ内境界検査ゼロで最速のデリミタ探索を提供する） |
| 規模 | M |
| 依存 | [C03](_completed/C03-slices.md), [F04](_completed/F04-portable-simd-types.md), ([D18](_completed/D18-unaligned-byte-word-load-store.md)), ([F19](_completed/F19-simd-bitmask-reduction-and-bounds.md)) |
| 後続 | – |
| 関連 | [D02](_completed/D02-string-library.md), [D19](_completed/D19-utf8string-zero-copy-bytes-and-validation.md), [F08](_completed/F08-wide-simd-multiversioning.md), [PR05](../_perfs/_completed/PR05-utf-simd.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roc-redis` を参考にした Redis 行終端スキャンと Rust `memchr` クレートの SLOC・速度比較から起票） |
| 承認 | 要確認（配置先モジュール `Bytes`（D18）または `Array`、戻り値型 `Maybe<i64>` か負値 `-1` かの統一の確定） |
| 改善する劣位 | バイトスライスから `\r`／`\n`・区切り文字・マルチバイト境界 `"\r\n\r\n"B` を高速検索する標準 API がなく、利用者が毎回 `Simd` ベクトルループと端数処理を 30〜50 行手書きする必要がある |
| 主な影響ファイル | `std/Bytes.tz`（[D18](_completed/D18-unaligned-byte-word-load-store.md)）, `std/Utf8String.tz`, `src/check/builtins.rs`, `src/llvm/emitter_builtins.rs`, `tests/simd.rs`, `tests/strings.rs`, `tests/std_argument_order.rs`, `docs/language.md`, `docs/architecture.md` |

## 目的

バイトスライス `ref [ubyte]` 上で 1〜3 個のターゲットバイト（前方・後方）および任意長のバイト部分列を検索する高速プリミティブ（C の `memchr` / `memrchr` / `memmem`、Rust の `memchr` クレート相当）を標準提供し、プロトコル・テキスト処理の速度と記述簡潔さを同時に引き上げる。

## 現状

- `redis-rs`（および内部の `combine` クレート）が短いコードで高いスループットを出している大きな要因の 1 つは、`\r\n` 探索を SIMD 最適化済みの `memchr` クレート 1 呼び出しに任せている点にある。
- 一方 Tsuzuri では、`Array.find_index` は汎用コールバックのスカラー走査であり、`std/Utf8String.tz`（19 行 `matches_at`）の `find` / `rfind` / `split` も **1 オフセットずつずらして内側の `while` を回す素朴な $O(N \cdot M)$ スカラー探索** になっている！
- 今回の Redis デコーダでも `\r` または `\n` を探すためだけに 64B 手動展開 NEON コード（約 30 SLOC）を自前で書く必要があり、しかも言語レベルから `Simd.load` を 4 回呼ぶためループ内に境界検査も残っていた。

## 仕様（案）

[D18](_completed/D18-unaligned-byte-word-load-store.md) の `Bytes` モジュールに配置し、標準ライブラリ規約（D-59: 検索対象の `haystack: ref [ubyte]` を最後の引数、戻り値は `Array.index_of` / `Utf8String.find` と揃えた `Maybe<i64>` または開始位置付き `_from`）に従う：

1. **単一・複数バイト前方／後方検索**:
   - `Bytes.find_byte :: own ubyte -> ref [ubyte] -> Maybe<i64>`（およびオフセット指定 `find_byte_from :: own i64 -> own ubyte -> ref [ubyte] -> Maybe<i64>`）
   - `Bytes.find_byte2 :: own ubyte -> own ubyte -> ref [ubyte] -> Maybe<i64>`（`\r` または `\n`、`"` または `\` 等、最初に現れた位置を返す）
   - `Bytes.find_byte3 :: own ubyte -> own ubyte -> own ubyte -> ref [ubyte] -> Maybe<i64>`
   - `Bytes.rfind_byte :: own ubyte -> ref [ubyte] -> Maybe<i64>`（後方検索 `memrchr`）
2. **部分バイト列検索（`memmem` 相当）**:
   - `Bytes.find_slice :: ref [ubyte] -> ref [ubyte] -> Maybe<i64>`（引数順: `needle` → `haystack`。空 `needle` は `Some 0`）
   - `Bytes.rfind_slice :: ref [ubyte] -> ref [ubyte] -> Maybe<i64>`
   - 先頭・末尾のレアバイト対を `find_byte` SIMD で絞り込んでから `@memcmp` 確認し、周期入力でも最悪計算量が $O(N + M)$（Two-Way 法フォールバック）に収まる実装とする（悪意ある反復入力での $O(N \cdot M)$ DoS を防ぐ！）。
3. **既存 `std/Utf8String.tz` への還流**:
   - `Utf8String.find`・`rfind`・`contains`・`split`・`replace` の内部検索をこの `Bytes.find_slice` / `rfind_slice` に置き換え、既存の UTF-8 検索も同時に SIMD + $O(N + M)$ 化する！
4. **全ターゲット一致と効果**:
   - 全 5 ホスト（ARM64 NEON / x86-64 SSE2・AVX2）および WebAssembly（simd128 有効・無効とも）で戻り値が 100% 一致し、`@no_alloc`・`@no_copy`・`@no_trap`（`_from` の範囲外仕様は `clamp` か `None` に統一して `@no_trap` を保つ）・`@terminates`・`pure` を満たす。

## 設計

1. [F19](_completed/F19-simd-bitmask-reduction-and-bounds.md) の `Simd.to_bitmask`（または内部ランタイム／組み込みの 64B ベクトルループ）を用い、ポインタ範囲 `[ptr, ptr + len)` 上でループ内境界検査ゼロの 64B アンロール走査を実装する。
2. `find_slice` に SIMD 先頭・末尾フィルタ＋Two-Way 線形時間保証を組み込み、`std/Utf8String.tz` の `find` / `rfind` から呼び出す。
3. `tests/std_argument_order.rs`（`haystack` 名または `Bytes` 規則）・`docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- 長さ `0..=200` の全長さと全ヒット位置 `0..len`（16B / 32B / 64B 境界前後の全オフセット・非整列スライス `ref arr[1..]`・ヒットなし）でスカラー参照実装と結果が 100% 一致することを native（arm64 / x64）および WASM（スカラー / simd128）の `-O0`・`-O3` で網羅検証する。
- `"aaaa...aaab"` のような最悪周期入力（64 KiB）で `find_slice` および `Utf8String.find` が二次時間にならず数ミリ秒以内に完了することを検証する。

## 受け入れ条件

- [ ] `find_byte`・`find_byte2`・`find_byte3`・`rfind_byte`・`find_slice`・`rfind_slice` が全ホスト・WASM・全アラインメント境界で正確に動作する。
- [ ] `find_slice` と `Utf8String.find` が SIMD 加速かつ最悪 $O(N + M)$ 時間を保証する。
- [ ] すべて `@no_alloc`・`@no_trap`・`pure` を満たし、`tests/std_argument_order.rs`・`docs/language.md`・`Tsuzuri-Reference` が通過する。

## 対象外

- 正規表現検索の置換（`std/Regex.tz` の範囲）。
