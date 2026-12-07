# C14: `Vec` のゼロコピー一括追記とスライス・要素排他借用ビュー（`Vec.extend_slice`・`as_slice`・`as_mut_slice`・`at_mut`）

| 項目 | 内容 |
| --- | --- |
| ID | C14 |
| 優先度 | P1（プロトコルエンコーダ・バッファ構築・スタック状態更新での一時ヒープ複製とバイト単位ループを解消する） |
| 規模 | M |
| 依存 | [C02](C02-growable-vec.md), [C08](C08-mutable-slices.md), [A31](A31-in-place-writes-keep-stored-borrows.md), ([C13](C13-array-bulk-memcpy-and-copy-within.md)) |
| 後続 | – |
| 関連 | [A41](../A41-fixed-array-mutable-slice.md), [PR12](../../_perfs/_completed/PR12-flat-array-slice-memcpy-and-memcmp.md), [A53](../A53-top-level-view-borrow-outlives-last-use.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-redis` を参考にした Redis 実装と `redis-rs` 1.6.0 の比較・ARM64 逆アセンブルから起票） |
| 承認 | 委任で決定（2026-12-07。API 名は案のとおり、引数の順序は D-59 のとおり対象の `Vec` を最後） |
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
   - 補足（実装時に確認）: `at_mut` の参照は `Vec` 全体の排他借用なので、同じ `Vec` の 2 つの要素を同時に `at_mut` で借りることも `E1014`。添字の形の `ref mut values[i]` は従来どおり `E1014` のまま。`@no_alloc`・`@no_copy`・`@no_trap` は std の `def` には付けず、効果の推論で `as_slice` は 3 つとも、`as_mut_slice` は `@no_alloc`・`@no_copy`、`at_mut` は `@no_alloc`・`@no_copy`（境界検査があるので `@no_trap` は不可）を満たす。
   - `extend_slice`・`as_mut_slice`・`at_mut` を通じて借用を含みうる要素を書き込んだ場合、A31（`src/ownership/call_facts.rs`）により書き込み先の `Vec` 所有者に借用が正しく記録される。

## 設計

1. `src/check/builtins.rs`・`src/llvm_bulk.rs` に `VecAsSlice`・`VecAtMut`・`VecExtendSlice`（および `ref ['a]` を直接読む `VecSpliceSlice`）を追加する。
   - 委任で決定: 4 つとも std の `Vec` だけが使う非公開の組み込み（`Vec.__as_slice`・`Vec.__at_mut`・`Vec.__extend_slice`・`Vec.__insert_slice`、ほかのモジュールからは `E1022`）にし、`std/Vec.tz` の公開関数がそれを呼ぶ。`Vec.set_capacity`・`Vec.insert` と同じ形で、`@complexity`・`@since`・doc テストを `def` に付けられ、複雑度の表にも載るため。`as_mut_slice` は既存の `Vec.__view` を呼ぶ。
   - 委任で決定: `VecSpliceSlice` は、削除を持たない挿入だけの `VecInsertSlice :: Copy<'a> => i64 -> ref ['a] -> ref mut Vec<'a> -> unit` にした。削除は既存の `Vec.__splice`（`remove_at`・`remove_range`）が受け持ち、`add_range`・`insert_range` は局所の `let mut` に `Vec` を移して `__extend_slice`・`__insert_slice` を呼ぶ。`extend_slice` は挿入の特別な場合だが、末尾への追記では後ろの要素をずらす `llvm.memmove` が要らないので別の組み込みにし、`llvm_bulk.rs` の同じ腕で生成する。
   - 容量の増え方は `add_range` と同じ .NET の `AddRange` の規則（`grow_vector`: 2 倍、足りなければ必要な個数）。clone の要らない要素（`needs_drop` でない型）は `llvm.memcpy` 1 回、配列や関数値など clone の要る `Copy` 要素は要素ごとの `clone_value` で複製する。
2. `src/ownership/call_facts.rs` に `Vec.extend_slice`（引数 0 の中身 → 引数 1 の `ref mut Vec` へ格納）および `as_mut_slice` / `at_mut` の借用引き継ぎ規則を登録する。
   - 委任で決定: `store_seed` の組を `(stored, Part, target)` に広げ、`VecExtendSlice` は `(0, Part::Contents, 1)`、`VecInsertSlice` は `(1, Part::Contents, 2)` とした。スライスの参照先の中身（要素が持つ借用）だけを `Vec` の持ち主へ格納し、スライス自体の借用は呼び出しで終わる（`Vec<ref i64>` へ追記した後も元の配列を move できる）。借用の有無は参照先の型で見る（`seed_stored_type`）。`as_slice`・`as_mut_slice`・`at_mut` の結果は、ほかの参照を返す組み込みと同じく引数の借用をすべて持つので、新しい規則は要らない。
3. `std/Vec.tz` に公開ラッパー・doc-test・`@complexity`・`@since` を追加し、`tests/std_argument_order.rs`・`tests/std_tags.rs`・`tests/std_examples.rs` を通す。
4. `docs/language.md`・`Tsuzuri-Reference`・`node scripts/gen-docs.mjs` を更新する。

## テスト計画

- `Vec.extend_slice`・`Vec.add_range`・`Vec.insert_range` で一時配列確保が発生しないこと（十分な `with_capacity` がある `Vec<ubyte>` への `extend_slice` で `Alloc.count` が `0` であること）を検証する。
- `Vec.as_slice` を `Simd.load` や `Array.sum` に渡し、`Vec.as_mut_slice` を `Array.sort_in_place` や `Simd.store` に渡し、`Vec.at_mut` でネストした `Vec<Record>` の要素をインプレース更新するテストを native・WASM の `-O0`・`-O3` で実行する。
- **安全性テスト（必須）**:
  - `let s = Vec.as_slice (ref v)` や `let m = Vec.at_mut 0 (ref mut v)` の生存中に `Vec.push x (ref mut v)` を行うコードが `E1014` で拒否されること。
  - A31 の局所借用格納（局所変数の参照を `extend_slice` / `at_mut` で外側の `Vec` に格納してスコープを抜ける不正コード）が `E1013` で拒否されること。

## 受け入れ条件

- [x] 容量確保済み `Vec<ubyte>` への `Vec.extend_slice` がヒープ確保 0 回かつ `@llvm.memcpy` に下降し、`Vec.add_range`／`insert_range` の一時複製も除去されている。
- [x] `Vec.as_slice`・`Vec.as_mut_slice`・`Vec.at_mut` がゼロコピーで動作し、借用中の `Vec` 変更が `E1014`、不正な借用格納が `E1013` で確実に拒否される。
- [x] `tests/std_argument_order.rs`・`tests/std_tags.rs`・`tests/std_examples.rs`・`gen-docs.mjs --check` がすべて通過する（`gen-docs` は章のファイルの複雑度の表を更新した。組み立てた `docs/language.md`・`docs/architecture.md` はバッチトレインの統合ブランチで生成する）。
- [x] `docs/language.md`・`Tsuzuri-Reference` が更新されている（`docs/language.md` は章のファイル `docs/language/03-types-and-memory.md`・`05-control-and-expressions.md` を更新した）。

## 対象外

- 未初期化領域のまま長さを伸ばす `set_len` 等の `unsafe` API。

## 実装と検証（2026-12-07）

- 組み込み（`src/check.rs`・`src/check/builtins.rs`）: `VecExtendSlice`・`VecInsertSlice`・`VecAsSlice`・`VecAtMut` を `VecSplice` の後に足し、効果（`src/effects.rs`: 2 つの複製は B38、`as_slice` は B1、`at_mut` は `VecAt` と同じ trap あり）、W19 の位置（`src/pinned_rules.rs`: Escaping）、非公開の検査（`src/polymorph.rs`: `E1022`）、能力のない非公開の組み込みの一覧（`src/capabilities.rs`、53 → 57）に登録した。
- 生成（`src/llvm_bulk.rs`）: `__extend_slice`・`__insert_slice` は `grow_vector` で容量を確保し、`__insert_slice` は後ろの要素を `llvm.memmove` でずらしてから、スライスの要素を `llvm.memcpy`（`needs_drop` でない要素）か要素ごとの `clone_value` で複製する。`__as_slice` は `__view` と同じ記述子、`__at_mut` は境界検査をした要素のアドレス。
- 所有権（`src/ownership/call_facts.rs`・`checker_body.rs`・`ownership.rs`）: `store_seed` に `Part` を足し、2 つの複製は `Part::Contents` の種。直接の呼び出しでは `argument_part` で借用した一時値も中身として扱う。
- std（`std/Vec.tz`）: 公開関数 `extend_slice`・`as_slice`・`as_mut_slice`・`at_mut`（`@complexity`・`@since 0.1.0`・doc テスト）を足し、`add_range`・`insert_range` を一時配列なしの形にした。
- 既存テストの期待値の変更: `tests/vec_dotnet.rs` の `shifts_lower_to_memmove_and_copies_to_memcpy` は、`add_range` も `llvm.memmove` を宣言することを確かめていた（旧実装は `__splice` の長さ 0 のずらしを生成していた）。末尾への追記はずらしを持たなくなったので、`add_range` の IR は `llvm.memcpy` だけを宣言し `llvm.memmove` を含まないことを確かめる形に改めた。`MEMBERS` には `CollectionExtensions.AddRange(List<T>, ReadOnlySpan<T>)`・`CollectionsMarshal.AsSpan`・`ref CollectionsMarshal.AsSpan(list)[index]` の 3 行を足した。
- 追加したテスト: `tests/vec.rs` に 7 件（ビューが生きている間の拒否 14 例と `Vec` より長く生きるビュー 2 例の `E1014`・`E1013`、A31 の借用の格納 5 例の `E1013` と中身だけを残す 3 例の受理、最後の使用で終わるビュー 6 例、memcpy への下降と一時配列のない IR（native・wasm32）、容量確保済みの複製とビューの確保 0 回（`Alloc`、native・wasm32 の -O0・-O3）、効果の表明）。`tests/features.mjs` に suite `vec_views`（`tests/fixtures/vec_views/Main.tz`、69 件と trap 5 件。空の `Vec`・空のスライス・容量をまたぐ増加・自身の複製の追記・clone の要る要素・`insert_range` の境界・`Simd.load`／`Simd.store`・`Array.sort_in_place`・`Vec<Record>` と入れ子の `Vec` の `at_mut`、native と WASM の -O0・-O3、漏れの検査つき）。
- 実行したコマンドと結果: `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`、`cargo clippy --test suite_stdlib -- -D warnings`、`cargo nextest run --locked --lib`（829 件通過）、`cargo nextest run --locked --test suite_stdlib`（237 件通過、効果の表明のテストを足した後に `vec::vec_views_keep_the_effect_promises` 1 件通過）、`suite_types` の `capabilities::`・`effects_alloc_conservative::`・`effects_alloc::`（42 件通過）、`suite_ownership`（396 件通過）、`node tests/features.mjs target/debug/tsuzuri` の `vec`（15 件）・`mutable_slices`（49 件）・`in_place_writes`（85 件）・`vec_views`（69 件）、`tsuzuri test --doc std --filter Vec`（-O0・-O3、73 件通過）、`node scripts/gen-docs.mjs`、Tsuzuri-Reference の `check-docs.mjs`（`docs/stdlib/collections/vec.md`・`docs/ownership/borrowing.md`）。
- 性能（Apple M1 Max、Homebrew clang 23.1.1、`tsuzuri bench -O3 --samples 11 --allocs`。容量 4096 を確保した `Vec<ubyte>` へ 64 バイトの配列を 64 回追記する 1 反復の中央値）: `extend_slice` 161 ns（確保 1 回、`with_capacity` の分）、`add_range` 158 ns（確保 1 回）、旧 `add_range` と同じ経路の「一時配列（`deref`）＋ `__splice`」1.82 µs（確保 65 回）、`push_mut` の 1 バイトずつのループ 2.36 µs（確保 1 回）。生成 IR は `llvm.memcpy` 1 回（`tests/vec.rs` が確かめる）。CI に速度の閾値は入れない。
- 見つけた既存の不具合: 入口のコード（トップレベル）で使い終えた排他スライスの借用が結果の値まで生き続ける誤検出を [A53](../A53-top-level-view-borrow-outlives-last-use.md) に起票した（`at_mut` の doc テストは、結果を `values[1]` にして避けた）。
- 更新した文書: `docs/language/05-control-and-expressions.md`（Vec の節、複雑度の表）、`docs/language/03-types-and-memory.md`（A31 の種）、`docs/architecture/03-frontend-and-types.md`（Vec の非公開の組み込み）、`docs/architecture/04-ownership-and-lowering.md`（`store_seed`）。Tsuzuri-Reference の `docs/stdlib/collections/vec.md`（要点・容量の規則・新しい節「スライス・要素の借用ビューと一括追記」・引数の順序・公開関数一覧・複雑度の表）と `docs/ownership/borrowing.md`。
