# C16: `Vec` の自己履歴コピー `Vec.extend_from_within` と `Vec<ubyte>` へのワード直接追記

| 項目 | 内容 |
| --- | --- |
| ID | C16 |
| 優先度 | P1（出力上限のゼロ埋め配列確保を不要にし、圧縮・伸長・バイナリシリアライザを `Vec<ubyte>` の未初期化スペア容量へ安全に直書きできる） |
| 規模 | M |
| 依存 | [C02](_completed/C02-growable-vec.md), [C14](_completed/C14-vec-bulk-extend-and-slice-views.md), [D18](_completed/D18-unaligned-byte-word-load-store.md) |
| 後続 | – |
| 関連 | [C13](_completed/C13-array-bulk-memcpy-and-copy-within.md), [PR13](../_perfs/PR13-zero-init-array-calloc-and-memset.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roc-deflate` を参考にした DEFLATE 実装の出力バッファ設計と [C14](_completed/C14-vec-bulk-extend-and-slice-views.md)・[D18](_completed/D18-unaligned-byte-word-load-store.md) の境界分析から起票） |
| 承認 | 要確認（公開 API 名 `Vec.extend_from_within`・`Vec.resize`、およびワード追記関数の配置先 `Bytes` / `Vec` の確定） |
| 改善する劣位 | `Vec<ubyte>` に対して同一バッファ内の過去領域を末尾へ複写する手段（借用規則で `as_slice` と `extend_slice` を併用不能）と、64-bit ビットバッファ等を 1 回の容量検査でスペア容量へ直接書き込む手段がない |
| 主な影響ファイル | `std/Vec.tz`, `std/Bytes.tz`（[D18](_completed/D18-unaligned-byte-word-load-store.md)）, `src/check/builtins.rs`, `src/llvm_bulk.rs`, `src/ownership/call_facts.rs`, `src/effects.rs`, `tests/vec.rs`, `tests/std_argument_order.rs`, `docs/language.md`, `docs/architecture.md` |

## 目的

`unsafe` な `set_len` や未初期化メモリの露出を一切導入することなく、`Vec<'a>`（特に `Vec<ubyte>`）の未初期化スペア容量 `[length ..< capacity]` を 100% メモリ安全に活用する以下のプリミティブを提供する。

1. 同じ `Vec` の初期化済み領域 `[start ..< start + count]` を末尾へ一括追記する **`Vec.extend_from_within`**（および LZ77 伸長向けの距離繰り返しコピーまたは `Vec.resize`）。
2. `ref mut Vec<ubyte>` の末尾スペア容量へ 16/32/64-bit 整数をリトル／ビッグエンディアンで 1 回の容量検査＋単一非整列 `store` で追記するワード書き込み API。

## 現状

- `libdeflate`（C）や `roc-deflate`（`List.with_capacity`）は、未初期化の動的バッファへ直接出力を書き込むため、出力バッファ全体の事前ゼロ初期化コストが一切かからない。
- 一方 Tsuzuri では、[C14](_completed/C14-vec-bulk-extend-and-slice-views.md)（`Vec.extend_slice`・`as_slice`・`as_mut_slice`）と [D18](_completed/D18-unaligned-byte-word-load-store.md)（`Bytes.store_u64_le`）が入っても、なお次の 2 つの壁が残る：
  1. **借用規則による自己参照追記の禁止**: `Vec.extend_slice (ref (Vec.as_slice (ref v))[start ..< start + count]) (ref mut v)` は、`v` の共有借用と排他借用が同時に生存するため `E1014` でコンパイルエラーになる。その結果、DEFLATE 伸長（`Inflate`）のバックリファレンス複写を `Vec<ubyte>` 上で行うには 1 バイトずつ `let b = v[src]; Vec.push b (ref mut v)` を回すしかない。
  2. **ワードフラッシュ時の 8 回 `push` または事前ゼロ埋め**: `BlockOut` で 64-bit ビットバッファを `Vec<ubyte>` に吐き出す際、`Bytes.store_u64_le` は初期化済みスライス `ref mut [ubyte..]` しか受け取れないため、8 回 `Vec.push` を呼ぶか、`[ubyte; 8]` 一時配列を作って `extend_slice` するか、あるいは最初に最大サイズ（Silesia `mozilla` で 50 MB）の `[ubyte]` を確保してゼロ埋めする必要があった。

## 仕様（案）

すべて標準ライブラリ規約（D-59: 対象 `Vec` を最後の引数）に従う：

1. **同一 `Vec` 内の範囲追記**:
   - `Vec.extend_from_within :: Copy<'a> => own i64 -> own i64 -> ref mut Vec<'a> -> unit`
     - 引数順は `(start, count, values)`（`Array.sub` / `String.sub` の `first count subject` と統一）。
     - `start < 0 || count < 0 || start + count > values.length`（オーバーフロー含む）のときは何も書き換えずに `TrapKind::BoundsCheck` でトラップする。
     - `count == 0` なら（`start == values.length` を含め有効範囲検査通過後）何もしない。
     - 必要なら `values` を再確保（`reserve`）した**後に**、再確保後の自身のデータポインタ `ptr + start` から `ptr + length` へ `count` 要素を複写し（コピー元 `[start, start + count)` とコピー先 `[length, length + count)` は互いに素なので平たい `Copy` 型は単一の `@llvm.memcpy` で安全！借用含有 `Copy` 型でも同一 `Vec` 内の複製なので A31 の所有者借用集合は不変）、`length += count` する。
   - （あわせて検討）`Vec.resize :: Copy<'a> => own i64 -> 'a -> ref mut Vec<'a> -> unit`（新長さが短ければ切り詰め・drop、長ければ追加分だけ値埋め／`memset`）や、LZ77 の重複距離（`distance < count` の RLE 展開）も 1 関数で安全に行える `Bytes.extend_lz_match :: own i64 -> own i64 -> ref mut Vec<ubyte> -> unit`（`distance`, `length`, `out`）。
2. **`Vec<ubyte>` へのエンディアン指定ワード追記**:
   - 配置先は [D18](_completed/D18-unaligned-byte-word-load-store.md) の `Bytes`（例: `Bytes.push_u16_le` / `push_u32_le` / `push_u64_le` および `_be`、型 `own i64u -> ref mut Vec<ubyte> -> unit` 等）または `Vec` とする。
   - 下降: `len + W <= cap` のホットパス（事前 `Vec.with_capacity` 済み）では分岐 1 回＋`store i{16,32,64} ..., align 1` 1 命令＋`len + W` ストア 1 命令のみにインライン展開し、容量不足のスローパスのみ成長ヘルパーを呼ぶ。

## 設計

1. `src/check/builtins.rs`・`src/llvm_bulk.rs` に `VecExtendFromWithin` および `BytesPushU{16,32,64}{Le,Be}` を追加する。
2. 再確保が発生するケースで、**必ず `realloc` 完了後の新しいベースポインタから `src = new_ptr + start` を計算する**（`realloc` 前のポインタを握らないこと！ASan で強制検証）。
3. `std/Vec.tz`・`std/Bytes.tz` に公開関数・doc-test・`@complexity` を追加し、`tests/std_argument_order.rs`・`docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- `Vec.extend_from_within`:
  - 容量内の追記（`Alloc.count == 0`）と、**容量を超えて `realloc`（バッファ移動）が必ず発生する追記**の両方を ASan 有効下でテストし、解放済み旧バッファ参照が絶対に起きないことを検証する。
  - 境界値（`count == 0`、`start == len && count == 0`、`start < 0`、`count < 0`、`start + count > len`、`start + count` の `i64` オーバーフロー）を native / WASM の `-O0`・`-O3` で検証する。
  - `Copy` だが参照を含む要素型（例: `Vec<ref i64>`）で A31 の借用追跡が健全に保たれることを確認する。
- `push_u{16,32,64}_{le,be}`:
  - 非整列長さ（1, 2, 3, 5, 7 バイト時点）からの追記、容量境界ぴったり／1 バイト超過で `realloc` が走る境界、および [D18](_completed/D18-unaligned-byte-word-load-store.md) の `load_u*` での読み戻し一致を全 5 ホスト＋WASM で検証する。

## 受け入れ条件

- [ ] `Vec.extend_from_within` が `realloc` 発生時を含め全境界で安全に動作し、平たい `Copy` 型で `@llvm.memcpy` に下降する。
- [ ] `Vec<ubyte>` への 16/32/64-bit LE/BE 追記が容量確保済みホットパスで確保 0 回・単一非整列ストアに下降する。
- [ ] 未初期化メモリが読み取られる経路が一切なく、ASan・`tests/std_argument_order.rs`・native / WASM 全テストが通過する。
- [ ] `docs/language.md`・`Tsuzuri-Reference` が更新されている。

## 対象外

- 利用者に未初期化スライスを生のまま渡す API や `unsafe set_len`。
