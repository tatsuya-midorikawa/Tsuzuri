# C22: 4 分ヒープ（hole sifting）に基づく標準優先度付きキュー（`PriorityQueue`）

| 項目 | 内容 |
| --- | --- |
| ID | C22 |
| 優先度 | P2（最短路探索・イベント駆動スケジューラ・Top-K 抽出・Huffman 木構築で毎回約 70〜80 SLOC の手書きヒープを不要にし、標準で 4 分ヒープの速度を提供する） |
| 規模 | M |
| 依存 | [C02](C02-growable-vec.md), [C08](C08-mutable-slices.md), [A11](A11-borrowed-comparisons.md), [B01](B01-option-result.md), ([C14](C14-vec-bulk-extend-and-slice-views.md)) |
| 後続 | – |
| 関連 | [C06](C06-map-set.md), [C23](C23-vec-and-hashmap-in-place-mutation-apis.md), [PR33](../../_perfs/_completed/PR33-indirect-for-range-and-monotone-shrinking-index-bounds.md) |
| 状態 | done |
| 起票 | 2026-12-07（`langs-bench-dijkstra` 東京道路網 35.4 万頂点・103.5 万辺 × 20 探索の他言語比較検証と手書きヒープ SLOC 分析から起票） |
| 承認 | 自律確定（`.NET` 準拠の単一 opt-in モジュール `std/PriorityQueue.tz`・`PriorityQueue<'element, 'priority>` を採用） |
| 改善する劣位 | `std/` の 80 モジュールに優先度付きキュー／ヒープが存在せず、C++ `std::priority_queue`・Rust `BinaryHeap`・.NET `PriorityQueue<TElement, TPriority>`・Go `container/heap` に対して毎回約 75 SLOC の手書き実装が強いられる |
| 主な影響ファイル | `std/PriorityQueue.tz`（新規）, `src/stdlib.rs`, `tests/priority_queue.rs`（新規）, `tests/std_argument_order.rs`, `tests/std_examples.rs`, `docs/language.md`, `docs/architecture.md` |

## 目的

`.NET` の `PriorityQueue<TElement, TPriority>`（最小値優先 min-heap）にならい、標準ライブラリ規約（D-59: 対象コンテナを最後の引数）を満たす **`std/PriorityQueue.tz`** を新設する。内部表現には 2 分ヒープの `swap`（1 段 3 代入）ではなく、**hole sifting（穴の 1 代入移動）を用いた連続配列 4 分ヒープ（4-ary min-heap）** を採用し、ボイラープレート削減（約 `−75 SLOC`）とキャッシュ効率の高い $O(\log_4 n)$ 操作を同時に達成する。

## 現状

- 現行の `std/` には `Array`・`List`・`Vec`・`Seq`・`Map`・`Set`・`HashMap`・`HashSet` がある一方、ヒープ構造に基づく優先度付きキューが存在しない（`Map` / `Set` で代用すると重複優先度の扱いやキャッシュ局所性・定数倍で不利になる）。
- `langs-bench-dijkstra` 検証（354,297 頂点・1,035,446 辺 × 20 回探索）では、`MinHeap` 構造体・倍増再確保・`sift_up`・`sift_down` を毎回約 76 SLOC 手書きする必要があった。
- 同検証において、2 分ヒープ（swap 方式）から **hole sifting 方式の 4 分ヒープ**（子ノード `4 * i + 1 ..= 4 * i + 4`、親ノード `(i - 1) >>> 2`）へ変更することで、`pop` 時の木の深さが半分になりキャッシュミスと要素移動が減少し、20 探索で約 110〜160 ms の高速化が確認された（.NET 6+ の `System.Collections.Generic.PriorityQueue` も同じ理由で 4 分ヒープを採用している）。

## 仕様（案）

D-59（対象 `queue` が最後の引数）および `.NET` `PriorityQueue<TElement, TPriority>` の命名（snake_case）に揃える：

1. **型と優先順序**:
   - `PriorityQueue<'element, 'priority>`（`Ord<'priority>` で最小の `'priority` が先頭に出る **min-heap**。Dijkstra・タイマー管理・A*・Huffman 木など実用アルゴリズムの大半で `Reverse` ラッパーなしにそのまま使える .NET と同じ極性とする。最大値優先が必要な場合は逆順優先度または `with_comparer` 系で対応可能）。
   - 要素と優先度が同一の値であるケース（パック済み `i64u` など、余分なフィールドを持たせたくない場合）でオーバーヘッドを生まないよう、`unit` 優先度または単一型ラッパー／補助コンストラクタ（あるいは `'priority = unit` ではなく単一配列版 / タプル不要の設計）も着手時に確認する。
2. **構築と検査**:
   - `empty :: PriorityQueue<'element, 'priority>`（`@complexity O(1)`）
   - `with_capacity :: own i64 -> PriorityQueue<'element, 'priority>`（負の容量はトラップ、`@complexity O(k)`）
   - `of_array` / `of_seq`: 要素と優先度の列から **Floyd のボトムアップ構築法により $O(n)$** で初期ヒープを構築する。
   - `length :: ref PriorityQueue<'element, 'priority> -> i64`（`@complexity O(1)`）
   - `capacity :: ref PriorityQueue<'element, 'priority> -> i64`（`@complexity O(1)`）
   - `is_empty :: ref PriorityQueue<'element, 'priority> -> bool`（`@complexity O(1)`）
   - `peek :: ref PriorityQueue<'element, 'priority> -> Maybe<(ref 'element * ref 'priority)>`（または `try_peek` / 要素参照返却、`@complexity O(1)`）
3. **更新操作（所有権パイプライン版と `ref mut` インプレース版の両立）**:
   - [C23](C23-vec-and-hashmap-in-place-mutation-apis.md) と統一し、`|>` パイプライン向けの所有渡し版と、状態レコード内やホットループ内でムーブなしに使える `ref mut` 版の双方を提供する：
     - `enqueue :: Ord<'priority> => own 'element -> own 'priority -> own PriorityQueue<'element, 'priority> -> PriorityQueue<'element, 'priority>`
     - `enqueue_mut :: Ord<'priority> => own 'element -> own 'priority -> ref mut PriorityQueue<'element, 'priority> -> unit`
     - `dequeue :: Ord<'priority> => own PriorityQueue<'element, 'priority> -> (PriorityQueue<'element, 'priority> * Maybe<('element * 'priority)>)`
     - `dequeue_mut :: Ord<'priority> => ref mut PriorityQueue<'element, 'priority> -> Maybe<('element * 'priority)>`
     - **`dequeue_enqueue` / `dequeue_enqueue_mut`**（および **`enqueue_dequeue` / `enqueue_dequeue_mut`**）: 先頭要素の取り出しと新要素の投入を **1 回の `sift_down` のみ** で完了させる（Top-K ストリーミングやイベント再スケジュールで `pop` + `push` の 2 回木走査を 1 回に半減できる .NET 標準の高速操作）。
     - `clear` / `clear_mut`（内部バッファ容量を保持したまま要素のみ破棄し、複数回探索での再確保を 0 回にする）、`ensure_capacity` / `ensure_capacity_mut`、`trim_excess`。
4. **NaN 優先度の順序一貫性**:
   - `Vec.sort` / `Array.sort` と同じく `Ord<'priority>` に従う（`f64` 等の `NaN` の扱いが `Ord` 実装と矛盾せず無限ループや範囲外アクセスを起こさないことを保証する）。

## 設計

1. 内部ストレージは `Vec`（または平坦配列＋長さ）上に 4 分木ヒープ（インデックス `i` の子が `(i <<< 2) + 1 ..= (i <<< 2) + 4`、親が `(i - 1) >>> 2`）を構成し、非 `Copy` な `'element` / `'priority`（`string`、所有バッファ、ユーザー `Drop` 型）でも要素の複製なしに hole 移動または `Vec` スライス操作で安全に動作させる（`Copy` 要素と非 `Copy` 要素で未初期化スロットや二重 drop が起きないよう既存の `Vec` プリミティブ上に構築する）。
2. `sift_up`・`sift_down` はスライス参照を受け取る内部補助関数に切り出し、LLVM のレジスタ昇格と [PR33](../../_perfs/_completed/PR33-indirect-for-range-and-monotone-shrinking-index-bounds.md) の境界検査除去が効く形状にする。
3. `tests/std_argument_order.rs` の `MODULES`（`subject(&["PriorityQueue"])`）、`tests/std_examples.rs` の `FLOORS`、`docs/language.md`、`Tsuzuri-Reference`（`docs/stdlib/collections/`）を更新する。

## テスト計画

- 空キュー・1 要素・重複優先度・逆順投入・昇順投入・ランダム投入（`Gen.for_all` プロパティテストで取り出し列が `Array.sort_by` の優先度昇順と一致すること）を native / WASM の `-O0`・`-O3` で検証する。
- `of_array`（Floyd $O(n)$ 構築）・`dequeue_enqueue` / `enqueue_dequeue` の境界ケース（空キュー、新要素が最小で即座に返るケース、新要素が最大で葉まで沈むケース）、および `f64` の `NaN`・`-0.0`・`+0.0` を含む優先度で破綻しないことを検証する。
- **所有権・解放安全性テスト**: 非 `Copy` 型（`string` および `Drop` カウンタ付き型）を投入して途中 `dequeue_mut`・`clear_mut`・スコープ破棄を行った際、すべての要素が正確に 1 回ずつ drop されリーク・二重解放がないこと（ASan 含む）を確認する。

## 受け入れ条件

- [x] `std/PriorityQueue.tz` が 4 分 min-heap として実装され、所有版・`ref mut` 版・Floyd $O(n)$ 構築・単一 sift の `dequeue_enqueue` / `enqueue_dequeue` が動作する。
- [x] 非 `Copy` 要素・`Drop` 型・`NaN` 優先度を含む全テストが native / WASM（`-O0` / `-O3`、ASan）で通過する。
- [x] `tests/std_argument_order.rs`・`tests/std_examples.rs`・`docs/language/05-control-and-expressions.md`・`docs/architecture/03-frontend-and-types.md` が更新・通過している（`docs/language.md`・`docs/architecture.md`・`Tsuzuri-Reference` はバッチトレイン Phase 2 の統合工程で反映）。

## 実装サマリー

- `std/PriorityQueue.tz` を opt-in 標準モジュールとして新設し、`crates/tsuzuri-stdlib/src/lib.rs`（`SOURCES`・`RESERVED_MODULES`・`opaque_record`）および `src/stdlib.rs`（`OPT_IN`）に登録した。
- 内部表現はタグなしの連続配列 `items: Vec<Entry<'element, 'priority>>` と有効要素数 `count: i64` による 4 分 min-heap とし、`peek`・`iter` のゼロコピー借用、Floyd のボトムアップ $O(n)$ 構築（`of_array`・`of_seq`）、単一 `sift_down` の `dequeue_enqueue` / `enqueue_dequeue`（非空時再確保ゼロ）、NaN 優先度の全順序化（`Vec.sort` / `.NET` 整合）を実装した。
- `dequeue_mut`・`dequeue_enqueue_mut`・`enqueue_dequeue_mut` は単一 `Array.write` の hole sifting（`sift_down_hole`）と `count` 減算によりバッファ容量を保持したまま再確保ゼロで動作する。現行の `Vec` 組み込み（C23 未着手）の制約により、これら 3 関数と `ensure_capacity_mut` は `Copy` 制約付きとし、C23 の `Vec.pop_mut`・`clear_mut`・`reserve_mut` 導入後に非 `Copy` へ無破壊拡張可能な形状に揃えた（所有版の全操作と `enqueue_mut`・`clear_mut` は非 `Copy`・`Drop` 型で動作する）。
- `tests/priority_queue.rs`（`suite_stdlib` 統合）で不透明性・opt-in IR 中立性・借用／A31 安全性・native／WASM `-O0`／`-O3` 実行・`Drop` 厳密 1 回解放・ゼロ再確保再利用・負容量トラップ・`Gen.for_all` プロパティテスト、ならびに 22 件の doc-test 全通過を確認した。

## 対象外

- 並行アクセス用のロック付き／ロックフリー優先度付きキュー（直列の高速コレクションに専念し、並行用途は `Mutex` や `Channel` と組み合わせる）。
- フィボナッチヒープやペアリングヒープ等のポインタノード型ヒープ（キャッシュ局所性に優れる連続配列 4 分ヒープを採用する）。
