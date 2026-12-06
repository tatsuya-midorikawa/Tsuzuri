# C14: `Vec` のゼロコピー一括追記とスライス・要素排他借用ビュー（`Vec.extend_slice`・`as_slice`・`as_mut_slice`・`at_mut`）

| 項目 | 内容 |
| --- | --- |
| ID | C14 |
| 優先度 | P1（プロトコルエンコーダ・バッファ構築・スタック状態更新での一時ヒープ複製とバイト単位ループを解消する） |
| 規模 | M |
| 依存 | [C02](_completed/C02-growable-vec.md), [C08](_completed/C08-mutable-slices.md), [A31](_completed/A31-in-place-writes-keep-stored-borrows.md), ([C13](C13-array-bulk-memcpy-and-copy-within.md)) |
| 後続 | – |
| 関連 | [A41](A41-fixed-array-mutable-slice.md), [PR12](../_perfs/PR12-flat-array-slice-memcpy-and-memcmp.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roc-redis` を参考にした Redis 実装と `redis-rs` 1.6.0 の比較・ARM64 逆アセンブルから起票） |
| 承認 | 要確認（追加 API 名 `Vec.extend_slice` / `as_slice` / `as_mut_slice` / `at_mut` と D-59 引数順の確定） |
| 改善する劣位 | `Vec.add_range`／`insert_range` が `deref items` で一時配列を丸ごとヒープ複製しており、`ref mut Vec` へのスライス一括追記・`Vec` から共有／排他スライスへのゼロコピー借用・要素の排他参照 `at_mut` が公開されていない |
| 主な影響ファイル | `std/Vec.tz`, `src/check/builtins.rs`, `src/llvm_bulk.rs`, `src/ownership/call_facts.rs`, `src/effects.rs`, `src/pinned_rules.rs`, `tests/vec.rs`, `tests/vec_dotnet.rs`, `tests/std_argument_order.rs`, `docs/language.md`, `docs/architecture.md` |

## 目的

1. `Vec.add_range`・`Vec.insert_range` が内部で行っている不要な一時配列複製（`deref items`）を除き、さらに `ref mut Vec<'a>` へ直接スライスを一括追記する `Vec.extend_slice` を追加して平たい `Copy` 型で単一の `@llvm.memcpy` に下降させる。
2. `Vec<'a>` の有効要素領域 `[0, length)` をゼロコピーで借りる `Vec.as_slice`・`Vec.as_mut_slice`、および 1 要素を排他借用する `Vec.at_mut` を公開し、`Array`・`Simd`・`Net` のスライス API とシームレスに接続できるようにする。

## 現状

- `std/Vec.tz`（113 行・145 行）の `Vec.add_range` と `Vec.insert_range` は `Vec.__splice index 0 (deref items) values` と書かれており、渡された `ref ['a]` を一度ヒープ確保＋全要素コピーして所有配列を作り、`Vec.__splice` 内でさらに `Vec` バッファへコピーしてから一時配列を `@tz.free` している。
- また `ref mut Vec<ubyte>` にバイト列を追記する `extend_slice` がないため、今回の `Command.tz`・`Decoder.tz` では `while` で `Vec.push` を 1 バイトずつ呼ぶ必要があり、事前 `Vec.with_capacity` 済みでも毎バイト `realloc` 容量検査と `%tz.vec` 構造体ストアが生成された（事前配列確保＋SIMD コピーへの迂回でパイプラインエンコードが `28.5 → 23.0 µs` に短縮したが、`Array.zero_create` のゼロ初期化コストが残った）。
- `Vec.__view :: ref mut Vec<'a> -> ref mut ['a..]` は `std/Vec.tz` 内部専用であり、利用者コードから `ref Vec<'a>` を `ref ['a]` として借りることができないため、`Decoder.tz` ではスライス受け関数と `Vec` 受け関数を二重定義（約 47 SLOC）し、ネスト配列スタックの末尾フレーム更新も毎回 `Vec.pop` → `Vec.push` → `Vec.push` で出し入れする必要があった。

## 仕様（案）

すべて標準ライブラリ規約（D-59: 対象 `Vec` を最後の引数）および `std/Vec.tz` のタグ規約（`@complexity`・`@since`・G34 実行例）に従う：

1. **一括追記・挿入のゼロ一時確保化**:
   - 新規 `Vec.extend_slice :: Copy<'a> => ref ['a] -> ref mut Vec<'a> -> unit`（`@complexity amortized O(m), worst O(n + m)`）: `items` の要素を `values` 末尾へ直接コピー追記する（平たい `Copy` 型は容量確保後に `@llvm.memcpy` 1 回）。
   - 既存 `Vec.add_range`・`Vec.insert_range`: `Vec.__splice` のソース引数を `ref ['a]` 受け（または新しい内部組み込み）にし、`deref items` による一時ヒープ確保を完全に除去する。なお `Vec.extend_slice (Vec.as_slice (ref v)) (ref mut v)` のような同一 `Vec` の同時共有・排他借用は既存の借用検査が `E1014` で防ぐため、非重なり `@llvm.memcpy` が安全に成立する。
2. **スライス・要素借用ビューの公開**:
   - `Vec.as_slice :: ref Vec<'a> -> ref ['a]`（`@complexity O(1)`、`@no_alloc`・`@no_copy`・`@no_trap`）
   - `Vec.as_mut_slice :: ref mut Vec<'a> -> ref mut ['a..]`（`@complexity O(1)`、既存の `Vec.__view` を公開化）
   - `Vec.at_mut :: own i64 -> ref mut Vec<'a> -> ref mut 'a`（`@complexity O(1)`、範囲外は `Vec.at` と同じく `TrapKind::BoundsCheck` でトラップ）
3. **所有権・借用規則（A31 整合）**:
   - `as_slice`・`as_mut_slice`・`at_mut` が返す参照は元の `Vec` の場所を借用する。借用が生存している間、元の `Vec` への `push`・`reserve`・`clear`・move 等の再配置や競合アクセスはすべて `E1014` で拒否され、ダングリングポインタは起こり得ない。
   - `extend_slice`・`as_mut_slice`・`at_mut` を通じて借用を含みうる要素を書き込んだ場合、A31（`src/ownership/call_facts.rs`）により書き込み先の `Vec` 所有者に借用が正しく記録される。

## 設計

1. `src/check/builtins.rs`・`src/llvm_bulk.rs` に `VecAsSlice`・`VecAtMut`・`VecExtendSlice`（および `ref ['a]` を直接読む `VecSpliceSlice`）を追加する。
2. `src/ownership/call_facts.rs` に `Vec.extend_slice`（引数 0 の中身 → 引数 1 の `ref mut Vec` へ格納）および `as_mut_slice` / `at_mut` の借用引き継ぎ規則を登録する。
3. `std/Vec.tz` に公開ラッパー・doc-test・`@complexity`・`@since` を追加し、`tests/std_argument_order.rs`・`tests/std_tags.rs`・`tests/std_examples.rs` を通す。
4. `docs/language.md`・`Tsuzuri-Reference`・`node scripts/gen-docs.mjs` を更新する。

## テスト計画

- `Vec.extend_slice`・`Vec.add_range`・`Vec.insert_range` で一時配列確保が発生しないこと（十分な `with_capacity` がある `Vec<ubyte>` への `extend_slice` で `Alloc.count` が `0` であること）を検証する。
- `Vec.as_slice` を `Simd.load` や `Array.sum` に渡し、`Vec.as_mut_slice` を `Array.sort_in_place` や `Simd.store` に渡し、`Vec.at_mut` でネストした `Vec<Record>` の要素をインプレース更新するテストを native・WASM の `-O0`・`-O3` で実行する。
- **安全性テスト（必須）**:
  - `let s = Vec.as_slice (ref v)` や `let m = Vec.at_mut 0 (ref mut v)` の生存中に `Vec.push x (ref mut v)` を行うコードが `E1014` で拒否されること。
  - A31 の局所借用格納（局所変数の参照を `extend_slice` / `at_mut` で外側の `Vec` に格納してスコープを抜ける不正コード）が `E1013` で拒否されること。

## 受け入れ条件

- [ ] 容量確保済み `Vec<ubyte>` への `Vec.extend_slice` がヒープ確保 0 回かつ `@llvm.memcpy` に下降し、`Vec.add_range`／`insert_range` の一時複製も除去されている。
- [ ] `Vec.as_slice`・`Vec.as_mut_slice`・`Vec.at_mut` がゼロコピーで動作し、借用中の `Vec` 変更が `E1014`、不正な借用格納が `E1013` で確実に拒否される。
- [ ] `tests/std_argument_order.rs`・`tests/std_tags.rs`・`tests/std_examples.rs`・`gen-docs.mjs --check` がすべて通過する。
- [ ] `docs/language.md`・`Tsuzuri-Reference` が更新されている。

## 対象外

- 未初期化領域のまま長さを伸ばす `set_len` 等の `unsafe` API。
