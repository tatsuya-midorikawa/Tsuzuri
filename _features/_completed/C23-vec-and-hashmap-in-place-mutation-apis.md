# C23: `Vec` の `ref mut` 変更操作の完結（`pop_mut`・`clear_mut`・`truncate_mut`・`reserve_mut`）と `HashMap`／`HashSet` の `ref mut` 更新・単一プローブ `get_or_insert` API

| 項目 | 内容 |
| --- | --- |
| ID | C23 |
| 優先度 | P1（状態レコード内の `Vec` / `HashMap` に対する `E1012` ムーブ不能エラーを解消し、ID 採番・Interner パターンの二重ハッシュ計算と二重プローブを半減させる） |
| 規模 | M |
| 依存 | [C02](C02-growable-vec.md), [C09](C09-hash-map.md), [C14](C14-vec-bulk-extend-and-slice-views.md), [A13](A13-exclusive-borrow-fields.md), [A31](A31-in-place-writes-keep-stored-borrows.md) |
| 後続 | – |
| 関連 | [C16](C16-vec-extend-from-within-and-word-push.md), [PM14](../../_perfs/_completed/PM14-hashmap-compact-slot-indices-and-scalar-keys.md), [PR23](../../_perfs/_completed/PR23-vec-push-hot-cold-split-and-single-check.md) |
| 状態 | done |
| 起票 | 2026-12-07（`langs-bench-dijkstra` 実装時に `ref mut` 経由で `Vec.clear`・`Vec.pop`・`HashMap.insert` が呼べず発生した `E1012` と、`get_idx` の二重検索コスト分析から起票） |
| 承認 | 要確認（公開関数名 `pop_mut` / `clear_mut` / `truncate_mut` / `reserve_mut`・`insert_mut` / `remove_mut`・`get_or_insert` / `get_or_insert_with` と引数順の確定） |
| 改善する劣位 | ① `Vec` に `push_mut` はあるが `pop_mut` / `clear_mut` 等がなく `ref mut` 構造体フィールド内の `Vec` を再利用できない、② `HashMap` / `HashSet` に `ref mut` 更新関数がない、③ `HashMap` に単一プローブの `get_or_insert` がなく未登録キー挿入時に必ず 2 回ハッシュ・線形探索が走る |
| 主な影響ファイル | `std/Vec.tz`, `std/HashMap.tz`, `std/HashSet.tz`, `src/check/builtins.rs`, `src/llvm/emitter_builtins.rs`, `src/llvm_bulk.rs`, `src/ownership/call_facts.rs`, `src/effects.rs`, `tests/vec.rs`, `tests/hash_map.rs`, `tests/std_argument_order.rs`, `tests/std_examples.rs`, `tests/std_tags.rs`, `docs/language.md`, `docs/architecture.md` |

## 目的

1. [C14](C14-vec-bulk-extend-and-slice-views.md) で導入された `Vec.push_mut`・`extend_slice`・`as_mut_slice`・`at_mut` と対になる **`Vec` の `ref mut` 縮小・容量操作（`pop_mut`・`clear_mut`・`truncate_mut`・`reserve_mut`・`ensure_capacity_mut`）** を揃え、`ref mut State` 内の `Vec` バッファを自前 `{ data: [T], len: i64 }` ラッパーなしに完全再利用できるようにする。
2. `HashMap` および `HashSet` に **`ref mut` インプレース更新操作（`insert_mut`・`remove_mut`・`clear_mut`・`reserve_mut`）** を追加し、`ref mut Graph` 等のレコードフィールドに置いたマップ／セットを所有権の出し入れなしに更新できるようにする。
3. C++ `try_emplace`・Rust `entry(k).or_insert_with(...)`・.NET `GetOrAdd` に相当する **単一ハッシュ・単一プローブの `HashMap.get_or_insert` / `get_or_insert_with`**（所有版および `ref mut` 版）を提供し、「未登録なら連番や初期値を入れてその値を返す」処理の検索回数を 2 回から 1 回へ半減させる。

※ `Vec` の自己履歴コピー `Vec.extend_from_within` とワード追記は既存の [C16](C16-vec-extend-from-within-and-word-push.md) の範囲、`HashMap` の内部スロット配列のメモリ圧縮は [PM14](../../_perfs/_completed/PM14-hashmap-compact-slot-indices-and-scalar-keys.md) の範囲とし、本チケットはそれらと重複しない公開 API の完結を扱う。

## 現状

`langs-bench-dijkstra` の Tsuzuri 実装において、以下の 3 箇所で直接の障壁・性能ロスが発生した：

1. **`ref mut Vec` を空にすることも末尾取り出しすることもできない**:
   - チャンク境界跨ぎの行バッファ `carry: ref mut Vec<ubyte>` や再利用経路バッファ `route: ref mut Vec<i32>`、ヒープ配列 `tree: ref mut Vec<i64u>` に対し、`deref carry = Vec.clear (deref carry)` と書くと **`error[E1012]: cannot move a non-Copy value out of a reference`** となる（`Vec` は常に非 `Copy` のため、`ref mut` から一度ムーブして戻す書き方は借用検査で禁止されている）。
   - その結果、`Vec` が標準にあるにもかかわらず、わざわざ `record OutBuf { data: [ubyte], len: i64 }` や `record MinHeap { data: [i64u], len: i64 }` と倍増再確保関数を手書きする必要があった（約 40 SLOC の冗長化）。
2. **`ref mut Record` 内の `HashMap` を更新できない**:
   - `record Graph { id2idx: HashMap<i32, i32>, ... }` に対して `g: ref mut Graph` 経由で `g.id2idx = HashMap.insert id assigned g.id2idx` と書くと、同じく `E1012` で拒否されるため、`Graph` から `id2idx` だけを分離して全パース関数の引数と戻り値タプル `(i32 * HashMap<i32, i32>)` でバケツリレーさせる必要があった。
3. **`HashMap.get` ＋ `HashMap.insert` による二重ハッシュ計算と二重テーブル走査**:
   - 頂点 ID 採番（207 万回呼び出し、うち新規 35.4 万頂点）で `match HashMap.get id (ref map) with | Some i -> i | None -> HashMap.insert id next map` と書くしかなく、ミス時に SipHash-1-3 / Murmur3 mix と `probe`・`locate` が重複実行されていた。

## 仕様（案）

すべて標準ライブラリ規約（D-59: 対象の `Vec` / `HashMap` / `HashSet` が最後の引数）および `TAGGED` モジュール規約（`@complexity`・`@since`・G34 doc-test 例の付与）に従う：

### 1. `std/Vec.tz` の `ref mut` 操作追加

- `Vec.pop_mut :: ref mut Vec<'a> -> Maybe<'a>`（`@complexity O(1)`）
  - 空なら `Maybe.None`、非空なら長さを `1` 減らして末尾要素の所有権を取り出し `Maybe.Some item` を返す（容量は維持、余分な drop や複製なし）。
- `Vec.clear_mut :: ref mut Vec<'a> -> unit`（`@complexity O(n)`、平たい要素型では要素 drop 不要で長さ `0` 代入のみの $O(1)$ に下降！）
  - 初期化済み要素 `[0 ..< length)` を先頭から順に drop して `length = 0` にし、確保済み容量はそのまま残す。
- `Vec.truncate_mut :: own i64 -> ref mut Vec<'a> -> unit`（`@complexity O(n)`）
  - `Vec.truncate` と同じ契約（負数はトラップ、`new_len < length` のとき `[new_len ..< length)` の要素を drop して長さを縮め、`new_len >= length` のときは何もしない）。
- `Vec.reserve_mut :: own i64 -> ref mut Vec<'a> -> unit` および `Vec.ensure_capacity_mut :: own i64 -> ref mut Vec<'a> -> unit`（`@complexity O(k)`）

### 2. `std/HashMap.tz`・`std/HashSet.tz` の `ref mut` 操作と単一プローブ挿入

- **`ref mut` インプレース更新**:
  - `HashMap.insert_mut :: (Hash<'key>, Eq<'key>) => own 'key -> own 'value -> ref mut HashMap<'key, 'value> -> Maybe<'value>`（または `unit` と既存値返却 `replace_mut` の整理を着手時に確定。Rust `HashMap::insert` と同様に旧値 `Maybe<'value>` を返すと不要な再検索も防げる。A31 格納借用規則により、`key` や `value` が借用を含む場合は `map` の所有者に借用が伝播する）。
  - `HashMap.remove_mut :: (Hash<'key>, Eq<'key>) => ref 'key -> ref mut HashMap<'key, 'value> -> Maybe<'value>`（キーのクローンなしに削除して取り出せる）。
  - `HashMap.clear_mut :: ref mut HashMap<'key, 'value> -> unit`（内部の `entries` / `slots` 容量を保ったまま空にする）。
  - `HashSet` にも対称な `insert_mut :: ... -> ref mut HashSet<'a> -> bool`・`remove_mut :: ... -> ref mut HashSet<'a> -> bool`・`clear_mut` を追加する。
- **単一プローブの `get_or_insert` 系**:
  - `HashMap.get_or_insert_with_mut :: (Hash<'key>, Eq<'key>, Copy<'value>) => own 'key -> own (unit -> 'value) -> ref mut HashMap<'key, 'value> -> 'value`（および非 `Copy` 値でも参照を返す `get_or_insert_with_ref_mut :: ... -> ref 'value` または `get_or_insert_mut`）：
    - ハッシュ計算を **1 回だけ** 行い、キーが存在すれば `f` を評価せずに既存値（または参照）を返し、存在しない場合のみ必要に応じてテーブルを拡張した上で `f ()` を 1 回だけ評価して空スロットへ直接格納する。
  - パイプライン向けの所有渡し版 `HashMap.get_or_insert` / `get_or_insert_with`（`(HashMap<'key, 'value> * 'value)` を返す形）も提供する。

## 設計

1. `Vec` の `pop_mut`・`clear_mut`・`truncate_mut`・`reserve_mut` は、既存の組み込み（または `VecPopMut` / `VecTruncateMut` / `VecReserveMut`）を追加し、平たい要素型（`!needs_drop`）の `clear_mut` / `truncate_mut` がループなしの長さストア 1 命令に落ちることを確認する。
2. `src/ownership/call_facts.rs` に、`HashMap.insert_mut` / `get_or_insert*_mut` / `HashSet.insert_mut` が引数 `key`・`value` の持つ借用を `ref mut` コンテナの所有者へ格納（A31）する事実を漏れなく登録する。
3. `std/HashMap.tz` 内部を `Vec.push_mut`・`as_mut_slice`・`clear_mut` ベースで整理し、所有版 `HashMap.insert` も内部で `insert_mut` を呼ぶ形に統一してコード重複をなくす。
4. `tests/std_argument_order.rs`・`tests/std_tags.rs`（`Vec`・`HashMap`・`HashSet` はすべて `TAGGED` 対象のため `@complexity`・`@since` 必須）・`tests/std_examples.rs`・`docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- `ref mut State` レコード内の `Vec<string>`・`HashMap<string, Vec<i64>>`・`HashSet<string>` に対し、ムーブなしで `push_mut` → `pop_mut` → `clear_mut`、`insert_mut` → `get_or_insert_with_mut` → `remove_mut` → `clear_mut` を繰り返すテストを実行し、容量保持（再確保 0 回）と非 `Copy` / `Drop` 要素の正確な解放（ASan 含む）を native / WASM（`-O0` / `-O3`）で検証する。
- `get_or_insert_with_mut` で、(a) 既存キーに対してコールバックが **0 回** しか呼ばれないこと、(b) 未登録キーでテーブル拡張（`rebuild`）が発生する境界（8 → 16 → 32 スロット）でもハッシュ再計算なしで正確な位置に入り `longest_probe` / 全要素検索が整合することを検証する。
- **安全性テスト（A31 必須）**: 短命な局所変数への参照 `ref local` を `HashMap.insert_mut` で外側の長命な `HashMap<i64, ref i64>` に格納してスコープを抜けるコードが `E1013` で確実にコンパイル拒否されることを検証する。

## 受け入れ条件

- [x] `Vec` の `pop_mut`・`clear_mut`・`truncate_mut`・`reserve_mut`（および `ensure_capacity_mut`）が実装され、平たい型の `clear_mut` / `truncate_mut` が要素ループなしで動作する。
- [x] `HashMap` / `HashSet` の `ref mut` 更新 API と単一プローブ `get_or_insert` / `get_or_insert_with` が実装され、未登録時の二重プローブが解消されている。
- [x] A31 格納借用検査・`Drop` 解放回数・`tests/std_argument_order.rs`・`tests/std_tags.rs`・`tests/std_examples.rs` がすべて通過している。
- [x] `docs/language.md`・`Tsuzuri-Reference`・`node scripts/gen-docs.mjs` が更新・通過している（分割章 `docs/language/05-control-and-expressions.md`・`docs/architecture/03-frontend-and-types.md` を更新済み。合成ホットスポット `docs/language.md`・`docs/architecture.md`・`gen-docs.mjs` はバッチトレイン統合時に一括再生成する）。

## 対象外

- `HashMap` の `slots` 配列の 1/2/4/8 バイト幅適応圧縮や整数キーの `hash` フィールド省略（[PM14](../../_perfs/_completed/PM14-hashmap-compact-slot-indices-and-scalar-keys.md) で扱う）。
- Rust の `Entry` enum のような排他借用ビュー共用体の返却（[A46](../A46-union-named-regions.md) 完了後に必要であれば別途検討でき、実用上の大半は `get_or_insert_with_mut` でより簡潔に書ける）。

## 決定事項（実装時、委任で決定）

- `Vec` の `ref mut` 公開 API は `std/Vec.tz` に `pop_mut`・`clear_mut`・`truncate_mut`・`reserve_mut`・`ensure_capacity_mut`（いずれも D-59 に従い対象 `ref mut Vec<'a>` を最終引数、`@complexity`・`@since 0.1.0`・doc-test 付与）として定義し、実装は `std/Vec.tz` 専用の非公開組み込み `Vec.__pop_mut`・`Vec.__clear_mut`・`Vec.__truncate_mut`・`Vec.__reserve_mut`・`Vec.__set_capacity_mut` へ委譲した。平たい要素型（`!needs_drop`）の `Vec.__clear_mut` は長さフィールドへの `store i64 0` 1 命令（分岐・ループなし）、`Vec.__truncate_mut` は要素ループなしの長さストアへ下降する。
- `HashMap.insert_mut` は既存キー置換時に旧値を `Maybe.Some old`、新規挿入時に `Maybe.None` を返すシグネチャ（`own 'key -> own 'value -> ref mut HashMap<'key, 'value> -> Maybe<'value>`）とし、`HashMap.remove_mut` は `ref 'key -> ref mut HashMap<'key, 'value> -> Maybe<'value>`、`HashSet.insert_mut`・`HashSet.remove_mut` は変更有無を `bool` で返す対称設計とした。単一プローブ API は `get_or_insert_mut`・`get_or_insert_with_mut`・`get_or_insert_with_ref_mut {r}`（非 `Copy` 値対応）・所有版 `get_or_insert`・`get_or_insert_with` を揃え、未拡張時は `probe` で見つけた空きスロットをそのまま書き込む真の単一ハッシュ・単一プローブとした。
- `Vec.push_mut` 既存の直接呼び出し向け `region_slots` 契約（`tests/mutable_slices.rs`・`tests/parameter_conventions.rs`）を 100% 維持するため、`std/Vec.tz`・`std/HashMap.tz` 専用の非公開組み込み `Vec.__push_mut`（PR23 の `@tz.vec.grow_one` 経路を共有し、A31 `store_seed` として格納借用を追跡）を追加した。
- `Vec.__pop_mut` および `ref mut` 経由で取り出した所有要素の中身のみを返す関数（`Vec.pop_mut`・`HashMap.insert_mut`・`HashMap.remove_mut`）について、所有権解析の A37 `contents_returns` を `ref mut` 引数へ拡張し、`apply_facts` 適用後の所有元 loan を `pop_contents_value` で引き継ぎつつコンテナ自体の排他借用を解除するようにした（`facts.drops_write` 下でも `found.hidden` に `Part::Value` 流出がない限り正当性を維持）。

## 検証・計測結果

- `cargo fmt --all -- --check`: 通過
- `cargo clippy --workspace --lib --bins -- -D warnings`: 通過（警告 0 件）
- `cargo nextest run --locked --test suite_stdlib -E 'test(/vec|hash_map|std_argument_order|std_examples|std_tags/)'`: 67/67 通過（新設 `vec_mut_ops_lower_flat_clear_and_truncate_without_loops`, `vec_pop_mut_preserves_content_loans_and_releases_vec_borrow`, `vec_mut_ops_preserve_capacity_and_drop_counts`, `hash_mut_apis_enforce_a31_stored_borrow_soundness`, `hash_mut_and_single_probe_get_or_insert_runtime` を含む）
- `cargo nextest run --locked --test suite_ownership`: 399/399 通過（`alloc_contracts::std_allocation_contracts_hold_on_native_and_wasm32_at_o0_and_o3` の単独再検証を含む全件通過）
- 計測確認: `Vec.clear_mut` / `HashMap.clear_mut` / `HashSet.reserve_mut` 後の再利用で `Alloc.since` の `allocs == 0 && reallocs == 0 && frees == 0`、`HashMap.get_or_insert_with_mut` の 3 周×30 キー（0 → 8 → 16 → 32 → 64 スロット拡張込み）でコールバック呼出回数が厳密に 30 回（既存キーヒット時は 0 回）、`Drop` カウンタが `pop_mut`・置換・`remove_mut`・`truncate_mut`・`clear_mut` の各操作で 1 回ずつ正確に発火することを native / WASM の `-O0`・`-O3` で確認。
