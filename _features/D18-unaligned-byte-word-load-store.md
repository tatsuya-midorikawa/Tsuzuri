# D18: バイト列の非整列ワード読み書き組み込み（`Bytes.load_u{16,32,64}_{le,be}`・`store_*`）

| 項目 | 内容 |
| --- | --- |
| ID | D18 |
| 優先度 | P1（圧縮・暗号・ハッシュ・ネットワーク・バイナリ形式パーサの性能と記述性に直結） |
| 規模 | M |
| 依存 | [C08](_completed/C08-mutable-slices.md), [D04](_completed/D04-integer-intrinsics.md) |
| 後続 | – |
| 関連 | [PR09](../_perfs/PR09-collection-length-nonnegative-facts.md), [C13](C13-array-bulk-memcpy-and-copy-within.md), [F04](_completed/F04-portable-simd-types.md) |
| 状態 | todo |
| 起票 | 2026-12-06（`roc-deflate` を参考にした DEFLATE 実装と `libdeflate` v1.25 の比較検証から起票） |
| 承認 | 要確認（新規 std モジュール名 `Bytes` か `Array` 配下か、および引数順・トラップ契約の確定） |
| 改善する劣位 | バイト配列 `[ubyte]` から 2/4/8 バイト整数を読み書きする標準組み込みがなく、シフト合成を手書きすると LoadCombine 失敗やインライン展開失敗で 4〜8 倍の命令列・関数呼び出しに退化し、コード量も肥大化する |
| 主な影響ファイル | `std/Bytes.tz`（新規、または `std/Array.tz`）, `src/check/builtins.rs`, `src/llvm/emitter_builtins.rs`, `src/ownership/call_facts.rs`, `src/pinned_rules.rs`, `tests/std_argument_order.rs`, `tests/features.mjs`, `docs/language.md`, `docs/architecture.md` |

## 目的

バイト列 `ref [ubyte]` および排他スライス `ref mut [ubyte..]` に対する、境界検査 1 回の非整列 16/32/64-bit リトルエンディアン／ビッグエンディアン読み書き組み込みを提供する。全 5 ホストおよび WebAssembly で意味論（エンディアン・範囲外トラップ・評価順序）を完全に一致させつつ、ネイティブ／WASM のいずれでも LLVM の単一非整列ロード／ストア命令（`load/store i{16,32,64}, align 1` + BE は `@llvm.bswap`）へ確実に下降させる。

## 現状

- 現在 Tsuzuri には `[ubyte]` から `i16u`・`i32u`・`i64u` を直接読み書きする組み込みがない（`Simd.load`／`Simd.store` は 16/32 バイトのベクトル型専用で、4/8 バイトには使えず、16 バイト未満の末尾でも使えない）。
- `roc-deflate` 相当の DEFLATE 実装での実測・ARM64 逆アセンブル結果：
  - 8 バイトシフト合成をヘルパー関数 `load_u64` に書くと、LoadCombine 前の IR に 8 個の境界検査ブロックが含まれるため LLVM のインライン閾値を超え、ホットループ内（`Matchfinder.lz_extend`・`Inflate.decompress_into`）で毎ワード `bl load_u64` の関数呼び出しが発生した。
  - 呼び出し側へ手動インライン展開しても、ループ PHI 変数（`Inflate` の `in_next`）では LLVM が結合に失敗し 40 命令の `ldrb` 列が残った。`Simd.load`（`i8ux16`、境界検査 1 回）＋ `Simd.extract` へ迂回して単一 `ldr x` 化したところ、`xml` 展開速度が `1,729 → 2,098 MB/s`（+21%）に改善した。
  - これら自前ヘルパーと手動展開だけで約 150〜200 SLOC を要した。

## 仕様（案）

- 標準ライブラリ規約（D-59: **対象コレクションを最後の引数にする**）に従う。`tests/std_argument_order.rs` の `MODULES` 表へ登録する。
- 候補 API（モジュール名は `Bytes` または `Array` 配下を着手前に確定する）：
  - 読み取り（`pos: i64` の位置から `W` バイトを読み取る。`pos < 0` または `pos > bytes.length - W` は `TrapKind::BoundsCheck` でトラップ）：
    - `Bytes.load_u16_le :: own i64 -> ref [ubyte] -> i16u` / `load_u16_be`
    - `Bytes.load_u32_le :: own i64 -> ref [ubyte] -> i32u` / `load_u32_be`
    - `Bytes.load_u64_le :: own i64 -> ref [ubyte] -> i64u` / `load_u64_be`
    - 必要に応じて符号付き版（`load_i16_le` 等）または `as i32` キャスト利用を判断する。
  - 書き込み（`pos: i64` の位置へ `W` バイトを書き込む。範囲外は `TrapKind::BoundsCheck` でトラップ。書き込み失敗時は 1 バイトも書き換えない）：
    - `Bytes.store_u16_le :: own i64 -> own i16u -> ref mut [ubyte..] -> unit` / `store_u16_be`
    - `Bytes.store_u32_le :: own i64 -> own i32u -> ref mut [ubyte..] -> unit` / `store_u32_be`
    - `Bytes.store_u64_le :: own i64 -> own i64u -> ref mut [ubyte..] -> unit` / `store_u64_be`
- 評価順序は左から右。すべての引数を評価した後に 1 回だけ範囲検査（`bytes.length >= W && pos >= 0 && pos <= bytes.length - W`、あるいは符号なし 1 回の比較に等価な安全式）を行う。
- 効果解析（A20）では `@no_alloc`・`@no_copy`・`@terminates` を満たす（境界外トラップしうるため `trap` 効果は持つ）。`store_*` は数値のみを書き込むため `Simd.store` と同様に借用を格納しない（`src/ownership/call_facts.rs`）。

## 設計

1. `src/check/builtins.rs` に組み込みバリアントを追加し、型スキームと標準ライブラリラッパー（`std/Bytes.tz` 等）を整備する。
2. `src/llvm/emitter_builtins.rs` で `Simd.load`／`Simd.store` と同じ構造で下降する：
   - 長さから `W` を引いた安全な 1 回の境界検査（`sub` + 符号なし比較）を `guard(..., TrapKind::BoundsCheck)` で発行。
   - `getelementptr inbounds i8, ptr %data, i64 %pos` に対して `load i{16,32,64}, ptr %p, align 1` / `store i{16,32,64} %v, ptr %p, align 1` を発行。
   - ターゲットエンディアンと異なる場合のみ `@llvm.bswap.i{16,32,64}` を挟む（x86-64 / arm64 / wasm32・wasm64 はいずれもリトルエンディアンなので LE は 0 オーバーヘッド、BE は `rev` / `bswap` 1 命令）。
3. `src/ranges.rs`・`src/ownership/call_facts.rs`・`src/pinned_rules.rs`・`src/effects.rs` に新組み込みを登録する。
4. `docs/language.md`・`Tsuzuri-Reference`・`scripts/gen-docs.mjs` を更新する。

## テスト計画

- 正常ケース（先頭・中間・非整列アドレス `pos = 1, 3, 5, 7`・末尾ちょうど `len - W`）の LE/BE 往復とビットパターン一致を native・WASM の `-O0`・`-O3` で検証する。
- 境界トラップ（空配列、`len == W - 1`、`pos = -1`、`pos = len - W + 1`、`pos = i64::MAX` による加算オーバーフロー誘発）がすべて `TrapKind::BoundsCheck` でトラップし、`store_*` のトラップ時に配列内容が変化しないことを確認する。
- `-O3` の生成 IR／オブジェクトで、1 回の境界検査＋`load/store ..., align 1`（BE は `llvm.bswap`）が生成され、呼び出し元へインライン化されることを確認する。
- `tests/std_argument_order.rs` が通ることを確認する。

## 受け入れ条件

- [ ] `load_u{16,32,64}_{le,be}` と `store_u{16,32,64}_{le,be}` が全 5 ホストおよび WebAssembly の `-O0`・`-O3` で同一結果を返す。
- [ ] 範囲外（負位置・末尾超過・`i64::MAX` 付近のラップ境界）が確実に `BoundsCheck` でトラップし、不正書き込みが起きない。
- [ ] 最適化ビルドで `load/store ..., align 1` の単一命令に下降する。
- [ ] `docs/language.md`・`Tsuzuri-Reference`・`tests/std_argument_order.rs` が更新・通過している。

## 対象外

- 境界検査を省略する `unchecked` 版の追加。
- 任意構造体の生バイト再解釈（`transmute`／`unsafe` キャスト）。
