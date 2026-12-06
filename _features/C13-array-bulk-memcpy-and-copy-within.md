# C13: `Array.blit`・`Array.fill` の `memcpy`/`memset` 直接下降と同一配列内コピー `Array.copy_within`

| 項目 | 内容 |
| --- | --- |
| ID | C13 |
| 優先度 | P1（大量バイト／数値バッファ操作・LZ 展開・リングバッファ等の基本性能とコード簡潔さに直結） |
| 規模 | M |
| 依存 | [C04](_completed/C04-bulk-array-api.md), [C08](_completed/C08-mutable-slices.md) |
| 後続 | – |
| 関連 | [D18](D18-unaligned-byte-word-load-store.md), [PR09](../_perfs/PR09-collection-length-nonnegative-facts.md) |
| 状態 | todo |
| 起票 | 2026-12-06（`roc-deflate` を参考にした DEFLATE 実装と `libdeflate` v1.25 の比較検証から起票） |
| 承認 | 要確認（`Array.copy_within` の引数順と、LZ77 向けの重複繰り返しコピー API を含めるか別にするか） |
| 改善する劣位 | 現行の `std/Array.tz` の `Array.blit`・`Array.fill` は Tsuzuri の `while` 要素ループであり、同一配列内の部分コピー（`memmove` 相当や LZ 一致展開）は標準 API が存在せず自前ループ／SIMD 書出しが必要になる |
| 主な影響ファイル | `std/Array.tz`, `src/check/builtins.rs`, `src/llvm/emitter_builtins.rs`, `src/ownership/call_facts.rs`, `tests/std_argument_order.rs`, `tests/features.mjs`, `docs/language.md`, `docs/architecture.md` |

## 目的

1. `std/Array.tz` の `Array.blit`（互いに素な配列間コピー）と `Array.fill`（一定値埋め）について、`Copy` かつ平たい要素型（`Drop` なし・ヒープ所有なし）の場合は組み込み経由で `@llvm.memcpy`／`@llvm.memset`（0 埋めまたは 1 バイト要素）へ直接下降し、`-O0`〜`-O3` および WASM（`memory.copy` / `memory.fill`）のすべてで最速のバルク操作にする。
2. 同一の排他スライス `ref mut ['a..]` 内で領域が重なりうるコピーを行う `Array.copy_within`（`memmove` 相当）を標準ライブラリへ追加する。

## 現状

- `std/Array.tz` の `Array.fill`（1731 行）および `Array.blit`（1750 行）は、`while offset < count do Array.write ...` による Tsuzuri 側の逐次ループ実装になっている。
- LLVM `-O3` が単純なケースでループイディオム認識に成功することもあるが、`-O0`・WASM・複雑な周囲条件や境界検査が残る場合は要素ごとのループになりやすい。
- 同一配列内での部分コピー（`memmove` 相当）が `std/Array.tz` にない。`Array.blit` は `ref ['a]` と `ref mut ['a..]` を別引数で取るため、同一配列の共有借用と排他借用を同時に渡すと `E1014` で拒否される。
- 今回の DEFLATE 実装では、Stored ブロックのバルクコピー・Huffman デコード表の倍増コピー（`table[0..<n]` → `table[n..<2n]`）・Inflate の LZ77 一致コピーをすべて自前コード（`Bytes.tz` の `copy_bytes`・`copy_match`、`Inflate.tz` の `double_table`）で書く必要があった。

## 仕様（案）

- 標準ライブラリ規約（D-59: 書き込み先の排他スライスを最後の引数）に従う：
  - 既存 `Array.blit :: Copy<'a> => own i64 -> own i64 -> own i64 -> ref ['a] -> ref mut ['a..] -> unit`（境界検査・トラップ条件は現行どおり維持。平たい `Copy` 型で `@llvm.memcpy` を発行し、非平たい `Copy` 型は既存の複製・旧要素解放ループを保つ）。
  - 既存 `Array.fill :: Copy<'a> => own i64 -> own i64 -> own 'a -> ref mut ['a..] -> unit`（1 バイト型および 0 値埋めは `@llvm.memset`、その他平たい型は連続ストア、非平たい `Copy` 型は従来ループ）。
  - 新規 `Array.copy_within :: Copy<'a> => own i64 -> own i64 -> own i64 -> ref mut ['a..] -> unit`
    - 引数順: `source_index` → `target_index` → `count` → `values`（`Array.blit` の `source_index target_index count` と同一順序）。
    - 境界検査: `count >= 0 && source_index >= 0 && target_index >= 0 && source_index <= values.length - count && target_index <= values.length - count`（違反は `TrapKind::BoundsCheck`）。
    - 重なり（`source_index < target_index < source_index + count` 等）があっても `memmove` と同一の意味（元区間 `[source_index, source_index + count)` のスナップショットを `[target_index, target_index + count)` へ書き込む）を保証する。
    - 平たい `Copy` 型は `@llvm.memmove` へ直接下降し、非平たい `Copy` 型は重なり方向に応じて昇順／降順で複製・旧要素解放を行う。
- （任意検討・着手時に判断）LZ77 系の「書き込みながら先頭を繰り返す重複コピー」（`target_index > source_index` で前から 1 バイトずつ書いた結果と等価）は、`memmove` と意味論が異なるため `copy_within` に混ぜず、必要なら別名（例: `Bytes.copy_overlapping`）として [D18](D18-unaligned-byte-word-load-store.md) 側で検討する。

## 設計

1. `src/check/builtins.rs` に内部高速経路用の組み込み（`Array.__blit`・`Array.__fill`・`Array.__copy_within`、あるいは `Array.copy_within`）を追加する。
2. `src/llvm/emitter_builtins.rs` で要素型が平たい `Copy` 型（`!ty.needs_drop(module)` かつ借用・所有バッファなし）か判定し、該当するときのみ `@llvm.memcpy.p0.p0.i64` / `@llvm.memmove.p0.p0.i64` / `@llvm.memset.p0.i64` を発行する。該当しない `Copy` 型（例: `[i64]` を要素とする配列）は要素単位の複製＋旧要素解放へフォールバックする。
3. 借用追跡（A31、`src/ownership/call_facts.rs`）では、`Array.blit`・`Array.fill`・`Array.copy_within` が書き込む要素の借用をターゲット所有者に正しく残すことを保つ。
4. `docs/language.md`・`Tsuzuri-Reference`・`tests/std_argument_order.rs` を更新する。

## テスト計画

- `Array.blit`・`Array.fill`・`Array.copy_within` の境界テスト（`count = 0`、前方重なり、後方重なり、同一位置 `source_index == target_index`、範囲外・負の添字・オーバーフロー誘発でのトラップ）を native・WASM の `-O0`・`-O3` で検証する。
- 非平たい `Copy` 型（`[[i64]]` や借用を持つレコード）に対する `blit`・`fill`・`copy_within` で二重解放・リーク・ダングリング借用が起きないことを ASan 含め確認する。
- 平たい型（`ubyte`, `i32u`, `i64`, `f64`）の LLVM IR に `@llvm.memcpy`／`@llvm.memmove`／`@llvm.memset` が出力されることを確認する。

## 受け入れ条件

- [ ] `Array.copy_within` が重なりを含む全ケースで `memmove` と一致し、範囲外・負数で確実にトラップする。
- [ ] 平たい `Copy` 型の `Array.blit`・`Array.fill`・`Array.copy_within` が `@llvm.memcpy`／`@llvm.memset`／`@llvm.memmove` へ下降する。
- [ ] 非平たい `Copy` 型および借用を含む要素型でもメモリ安全性と A31 の借用規則が完全に保たれる。
- [ ] `tests/std_argument_order.rs`・`docs/language.md`・`Tsuzuri-Reference` が更新・通過している。

## 対象外

- 非 `Copy` 要素型の `copy_within`（要素の複製ができないため対象外）。
- 境界検査のない `unsafe` メモリコピー API。
