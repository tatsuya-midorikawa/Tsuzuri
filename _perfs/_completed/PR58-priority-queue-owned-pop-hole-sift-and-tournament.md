# PR58: `std/PriorityQueue` 所有値 `push`/`pop`/`pop_push` の単一ストアホールシフト・2 段トーナメント比較化と `HashMap` 単一プローブ所有インターン API

| 項目 | 内容 |
| --- | --- |
| ID | PR58 |
| 分類 | 実行速度（API・標準ライブラリ改善 / Wave 4 子チケット） |
| 優先度 | P1（命令型 `*_mut` と純粋関数型所有値 API のアルゴリズム格差を解消し、`dijkstra` `sssp`/`bidir`/`build` はじめ優先度キュー・辞書を使う全関数型コードに効く） |
| 規模 | S |
| 依存 | [PW03](PW03-wave3-conditional-measures-after-remeasurement.md), [PR33](PR33-indirect-for-range-and-monotone-shrinking-index-bounds.md), ([PR57](../PR57-large-owned-value-internal-abi-and-sret-reuse.md)) |
| 後続 | [PW04](../PW04-wave4-idiomatic-functional-performance-parity.md) |
| 関連 | [C22](../../_features/_completed/C22-priority-queue-four-ary-heap.md), [C23](../../_features/_completed/C23-vec-and-hashmap-in-place-mutation-apis.md), [PR59](../PR59-linear-owned-scratch-reuse-api-and-epoch-state-pattern.md) |
| 親 | [PW04](../PW04-wave4-idiomatic-functional-performance-parity.md) |
| 状態 | done |
| 起票 | 2026-12-16（`benchmarks/algorithm/dijkstra` `tsuzuri_fp` 対 `tsuzuri` のプロファイルおよび `std/PriorityQueue.tz`・`std/HashMap.tz` 監査に基づく起票。HEAD `8bd761ec`） |
| 承認 | 不要（`PriorityQueue` の既存 API はシグネチャ・計算量・順序意味論を一切変えない内部高速化。`HashMap` への単一プローブ所有値ヘルパ追加は D-59・D-70 準拠の純追加であり既存契約を壊さない。判断を D1〜D4 に記録する） |
| 改善する劣位 | (1) `std/PriorityQueue.tz:255-299, 341-355` において、命令型 `pop_mut` は単一ストアの 4-ary ホールシフト（`sift_down_hole`）＋容量温存を使うのに対し、関数型の所有値版 `push`・`pop`・`pop_push` は毎回 `Vec.truncate` を呼び、さらに `pop` は 2 ストア交換（`Array.swap_in` 連打の `sift_down`）、`pop_push` は 5 段の `Vec.pop`/`Vec.push_owned`/`swap_in` を踏む。また 4 子の最小探索ループが直列 3 分岐になっており 2 段トーナメント比較（`csel` 化）になっていない。(2) `std/HashMap.tz:781-810` の所有値 `get_or_insert` は `(map, value)` しか返さず「新規挿入か既存ヒットか」が判別できないため、ノード ID インターンのような典型パターン（`dijkstra/tsuzuri_fp/Dijkstra.tz:92-104`）が `HashMap.get` → `HashMap.insert` の 2 回ハッシュ＋2 回プローブを強いられている。 |
| 手本にする既存実装 | `std/PriorityQueue.tz:58-77, 297-313`（`sift_down_hole`・`pop_mut`・`push_mut`）、`std/HashMap.tz:720-785`（`get_or_insert_with_mut`・`get_or_insert`）、`tests/std_argument_order.rs`（D-59・D-70 準拠検査） |
| 主な影響ファイル | `std/PriorityQueue.tz`, `std/HashMap.tz`, `tests/priority_queue.rs`, `tests/hash_map.rs`, `tests/bounds_checks.rs`, `tests/std_argument_order.rs`, `benchmarks/algorithm/dijkstra/tsuzuri_fp/Dijkstra.tz`, `docs/language/05-control-and-expressions.md` |
| 計測対象 | `benchmarks/algorithm/run.mjs`（`dijkstra` `build`・`sssp`・`bidir` の `tsuzuri_fp` および `tsuzuri` 両方の速度） |

## 実装者向け早見

- Tsuzuri の性能方針（`AGENTS.md`）は「同等の機能を持つ命令型 API と関数型（所有値）API が、実装差だけで別々の性能経路に落ちないようにすること」を要求している。
- `std/PriorityQueue.tz` ではまさに所有値版だけが古い低速経路に取り残されている：
  - `push`（`:255`）: `Vec.truncate index queue.items` を毎呼び出し実行（`count == Vec.len` なら不要；そもそも `push_mut` と同じく `index < Vec.len` なら `Array.write` で上書き可能）。
  - `pop`（`:275`）: `Vec.truncate` ＋ `Array.swap_in 0 (count - 1)` ＋ `Vec.pop` ＋ 2 ストア `sift_down`。
  - `pop_push`（`:341`）: `Vec.pop` → `Vec.push_owned` → `Array.swap_in` → `Vec.pop` → `Vec.push_owned` → `sift_down` の 5 段操作！
  - `sift_down` / `sift_down_hole`（`:39-77`）: 4 子すべて揃うホットパス（`remaining >= 4`）で `while child < limit` ループを回しており、`(c0 vs c1)` と `(c2 vs c3)` → 勝者比較の 2 段トーナメント比較（依存鎖長 2、LLVM が `csel` に落としやすい）になっていない。
- `std/HashMap.tz` では、所有値での単一プローブ挿入＋新規判定（`insert_or_get` / `try_insert` 等、D-59・D-70 準拠の簡潔名：D3）を追加すると、`dijkstra/tsuzuri_fp` の `intern_node` をはじめとする全インターン・重複排除コードのハッシュ＋プローブ回数が半分になる。
- **最初に読む**: `std/PriorityQueue.tz` 全体、 `std/HashMap.tz:700-820`、 `tests/priority_queue.rs`、 `tests/hash_map.rs`、 `tests/std_argument_order.rs`。

## 目的

1. `std/PriorityQueue` の所有値 API（`push`・`pop`・`pop_push`・`push_pop`）から冗長な `Vec.truncate` と多重 `Vec` 操作を撤去し、`sift_down` / `sift_down_hole` / `sift_up` の 4-ary ヒープ比較を 2 段トーナメント比較＋可能な限りの単一ストア・ホールシフトへ引き上げる（`pop_mut` 側も同時に恩恵を受ける）。
2. `std/HashMap` に、単一ハッシュ・単一プローブで「既存値または新規挿入値と、新規挿入か否かのフラグ（`(HashMap<'k, 'v> * 'v * bool)` 相当）」を返す所有値 API を追加し、関数型のインターン／登録処理で 2 重プローブを不要にする。

## 着手条件と停止条件

### 着手条件

- `PW03` が `done` であること（充足済み）。
- `tests/priority_queue.rs`・`tests/hash_map.rs`・`tests/std_argument_order.rs` が現行ベースラインで通過すること。

### 停止条件

- **S1**: 非 `Copy`・`Drop` 型（例: `PriorityQueue<string, i64>` や所有 `Vec` を要素に持つキュー）に対して、所有値 `push`・`pop`・`pop_push` のドロップ回数・ムーブ安全性が 1 ケースでも崩れる場合（`Copy` 制約を増やしてはいけない：D1）。
- **S2**: 2 段トーナメント比較の導入により境界検査（`PR33`）が復活して `sssp`/`bidir` が退行する場合（`first + 3 < count` の境界証明が LLVM と `ranges.rs` にそのまま通る形で書くこと）。

## 現状と計測

ベースライン（HEAD `8bd761ec`・Apple M1 Max・9 サンプル中央値）：

- `dijkstra/tsuzuri_fp` vs `tsuzuri`:
  - `build`: `3.113 ms` vs `0.869 ms`（3.58×）。`intern_node` が全 20,000+ エッジ × 2 端点 = 40,000+ 回で `HashMap.get` ＋未登録時 `HashMap.insert` の 2 回プローブを実行。
  - `sssp`: `6.525 ms` vs `4.169 ms`（1.57×）。
  - `bidir`: `8.651 ms` vs `5.826 ms`（1.48×）。

## 変えてはいけない意味

1. **既存シグネチャと型制約の維持**: `PriorityQueue.push`・`pop`・`pop_push`・`push_pop` に `Copy` 制約を追加してはならない（非 `Copy`・`Drop` 要素を引き続きサポートする：D1）。
2. **NaN 順序と厳密弱順序（`priority_lt`）**: `std/PriorityQueue.tz:15-17` の NaN 先行規則を厳密に保持する。
3. **容量保持と論理長不変条件**: `queue.count <= Vec.len (ref queue.items)` の不変条件と、`pop_mut` が `items` の末尾スロットを遅延上書きする挙動と所有値 API の混在呼び出し（`push_mut` → `pop` や `pop_mut` → `push`）でリークやゴミ要素の出現が起きないこと。
4. **標準ライブラリ命名・引数順序規約（D-59・D-70）**: 新規追加する `HashMap` API は subject（`map`）を最後の引数とし、モジュール名を繰り返さない簡潔な名前を付け、`tests/std_argument_order.rs` を通す。

## 仕様

### 1. `std/PriorityQueue` の高速化

- **冗長 `Vec.truncate` の回避**:
  - `push`・`pop`・`pop_push` で `Vec.len (ref items) > count` のときだけ `Vec.truncate count items` を行う（通常、所有値 API だけを使っている間は常に `Vec.len == count` なので 0 コストの分岐 1 回のみになる）。
  - `push` で `index < Vec.len (ref items)` の場合は `push_mut` と同じく `Array.write index entry` で直接上書きし、`Vec.truncate`＋`Vec.push_owned` を省く。
- **`sift_down` / `sift_down_hole` のフル 4 子 2 段トーナメント比較**:
  - `first + 3 < count`（4 子すべて存在するフル内部ノード：ヒープ操作の 95% 以上）の高速パスを分離し、
    - `best01 = if priority_lt c1 c0 then first + 1 else first`
    - `best23 = if priority_lt c3 c2 then first + 3 else first + 2`
    - `best = if priority_lt c_best23 c_best01 then best23 else best01`
    の 2 段トーナメント比較で最小子を特定する（分岐依存鎖長 3 → 2、`csel` 下降促進、かつ `first + 3 < count` により 4 子すべての添字境界検査を 1 回で証明可能）（D2）。
  - 残り 1〜3 子の末尾ノードのみ既存ループで処理する。
- **`pop_push` の簡略化**:
  - `count == 1` 以外で 5 段の `Vec.pop`/`Vec.push_owned` をやめ、`Array.swap_in` 等で root と新要素を直接入れ替えて 1 回の `sift_down` で完了させる（`Array.swap` / 既存の `Array.write` と `Vec.pop` の最小手順で非 `Copy`・`Drop` 安全を保つ）。
- **`Copy` 向け所有値ホールシフト（任意最適化・確認対象）**:
  - `sift_down`（非 `Copy` 汎用）でも、ホールを `Array.swap_in` の代わりに `sift_down` の 2 段トーナメント化だけで十分速くなるかを計測し、さらに `Array.swap_in` 2 ストアがボトルネックとして残る場合のみ、`Copy` 型に対して `pop_copy` 等を増やすのではなくコンパイラ／`Vec` 側の単一ストア化（`Vec.__swap_remove_hole` 等の内部ヘルパで非 `Copy` でも安全な 1-store move）で統一する（D1）。

### 2. `std/HashMap` の単一プローブ所有インターン API

- `HashMap` に単一ハッシュ・単一プローブで「既存値があればそのまま `(map, existing, false)`、なければ挿入して `(map, inserted_val, true)`」を返す所有値関数を追加する（仮名 `HashMap.insert_new` または `HashMap.put_if_absent` — 実装前に `std/HashMap.tz` の既存命名群 `insert`, `get_or_insert`, `get_or_insert_with`, `change` と整合させ D-70 に従い確定する：D3）。
  - シグネチャ例: `def get_or_insert_entry` ではなく簡潔に `HashMap.try_insert :: (Hash<'key>, Eq<'key>, Copy<'value>) => own 'key -> own 'value -> own HashMap<'key, 'value> -> (HashMap<'key, 'value> * 'value * bool)`（subject `map` 最後、D-59・D-70 準拠）。
  - 内部では単一の `hash_of_parts`＋`probe_parts` を実行し、既存時は即 `(map, existing, false)`、未登録時は既存スロット（またはリサイズ後スロット）へ直接挿入して `(map, value, true)` を返す。
- `benchmarks/algorithm/dijkstra/tsuzuri_fp/Dijkstra.tz` の `intern_node` をこの API へ切り替え、2 重プローブを解消する。

## 設計

- **4 子トーナメント比較と境界検査除去**:
  - `let first = (index <<< 2) + 1` に対し、`if first + 3 < count`（かつ `count <= view.length` が不変条件）の枝では `first`, `first + 1`, `first + 2`, `first + 3` がすべて `0 <= idx < view.length` であることを `src/ranges.rs`（`PR33`）が証明できるか IR で確認し、境界検査が残る場合は `first + 3 < view.length` 形で書いて 0 トラップ分岐にする。
- **非 `Copy` 安全な単一ストア・ホールシフト（`sift_down` / `sift_up` 共通）**:
  - `sift_down` の非 `Copy` 版でも、`Array.swap_in` 1 回のコストが `Entry<i32, i32>`（8 B）ならレジスタ上で非常に軽量だが、LLVM がループ越しに不要な 2 回目ストアを削れるか逆アセンブリを確認する。もし `sift_down` の 2 ストアが残って `pop_mut` より明確に遅い場合は、ランタイム／組み込みで非 `Copy` でも所有権安全に 1 要素を移動できる内部プリミティブ、または `sift_down_hole` と同じ命令列へ畳める書き方を採用する。

## 実装手順

1. `std/PriorityQueue.tz` の `push`・`pop`・`pop_push` から不要な `Vec.truncate`・冗長 `Vec` 操作を取り除き、`sift_down`・`sift_down_hole` にフル 4 子 2 段トーナメント比較を導入する。
2. `std/HashMap.tz` に単一プローブ所有インターン API（`HashMap.try_insert` 等、D3）と doc-comment（`@complexity`・`@since`・doctest）を追加する。
3. `benchmarks/algorithm/dijkstra/tsuzuri_fp/Dijkstra.tz` の `intern_node` を新 API に更新する。
4. `tests/priority_queue.rs`・`tests/hash_map.rs`・`tests/bounds_checks.rs`・`tests/std_argument_order.rs` にテストを追加・実行する。
5. `docs/language/05-control-and-expressions.md`（または該当標準ライブラリ節）および `Tsuzuri-Reference` の `HashMap` ページを更新し、`node scripts/gen-docs.mjs --check` と `tests/benchmark_algorithm.mjs` を通す。

## テスト計画

- **`PriorityQueue` 境界・所有権テスト**（`tests/priority_queue.rs`）:
  - 要素数 0, 1, 2, 3, 4, 5, 16, 17, 1000（4-ary の境界すべて）での `push`・`pop`・`pop_push`・`push_pop` の完全昇順出力。
  - `Drop` カウンタ付き非 `Copy` 要素での `push`/`pop`/`pop_push`、および `push_mut`/`pop_mut` と所有値 `push`/`pop` を交互に混在させたときの正確なドロップ回数と値一致。
  - `NaN` を含む `f64` 優先度の順序保持。
  - `tests/bounds_checks.rs` で 4 子トーナメント比較の内側ループに余分な境界検査トラップが増えないことを確認。
- **`HashMap` 単一プローブテスト**（`tests/hash_map.rs`）:
  - 空マップ・既存キー・新規キー・リサイズ境界（負荷率 0.5 超過）・ハッシュ衝突時の `(map, value, inserted)` 戻り値検証。
- **規約検査**: `tests/std_argument_order.rs`、`tests/std_tags.rs`、`tests/doctest.rs`。

## ドキュメント

- `std/HashMap.tz` の新規公開関数について、`docs/language/` の該当節および `Tsuzuri-Reference` の `HashMap` ページを更新し、引数順序（D-59）と `@complexity` を同期する（`node scripts/gen-docs.mjs` で生成表も同期）。

## 受け入れ条件

- [x] `std/PriorityQueue` の所有値 `push`・`pop`・`pop_push` が冗長な `Vec.truncate` および多重 `Vec` 操作を行わず、4 子フル分岐の 2 段トーナメント比較を使う。
- [x] 非 `Copy`・`Drop` 要素・NaN 優先度・`*_mut` と所有値 API の混在呼び出しがすべて正しく動作し、ドロップ回数が厳密に一致する。
- [x] `std/HashMap` に単一プローブで `(map, value, inserted)` を返す所有値 API が D-59・D-70 準拠で追加され、`tests/std_argument_order.rs`・`tests/doctest.rs` を通る。
- [x] `dijkstra/tsuzuri_fp` の `build`・`sssp`・`bidir` がベースラインより改善し、命令型 `dijkstra/tsuzuri` にも退行がない（または同じく改善する）。
- [x] 関連ドキュメント（`docs/language/`・`Tsuzuri-Reference`）が同期されている。

## 落とし穴

- **`pop_mut` との混在時の `count < Vec.len` 状態**: `pop_mut` は `Vec` の物理長を縮めずに `queue.count` だけを減らす（`Copy` 要素のみ）。その直後に所有値 `pop` や `push` を呼ばれた場合、`Vec.len (ref items) > count` チェックを外すと末尾の古いゴミ要素を `Vec.pop` してしまう。必ず `if Vec.len (ref items) > count` ガードを保持すること。
- **`PriorityQueue` 要素の `Drop` 漏れ**: `pop_push` を簡略化するとき、追い出される元の root 要素を `Maybe.Some` で返却し、新規要素のみをヒープに収めること（一時的な二重所有や早期ドロップを起こさないこと）。

## 対象外

- `PriorityQueue` を 2-ary や Pairing Heap 等へデータ構造変更すること（4-ary ヒープ `C22` を維持）。
- `HashMap` のハッシュテーブル構造（Robin Hood / SwissTable 等）の全面刷新。

## 決定事項

- **D1**: 所有値 `PriorityQueue.push`/`pop`/`pop_push` は非 `Copy`・`Drop` 要素のサポートを維持し、`Copy` 制約を増やさない。
- **D2**: 4 子フル分岐（`first + 3 < count`）の 2 段トーナメント比較は `sift_down`・`sift_down_hole` の両方に導入し、所有値 API と `*_mut` API の双方を高速化する。
- **D3**: `HashMap` の新規単一プローブ所有値 API の名前は D-59（`map` 最後）・D-70（`HashMap.` と重複しない簡潔名：`try_insert` 等）に準拠して確定し、既存 `get_or_insert` 群とドキュメント上で相互参照（`@see`）させる。
- **D4**: `PriorityQueue` の公開 API シグネチャ変更は行わない。

## 完了の記録（2026-12-16）

- `std/PriorityQueue.tz`:
  - 所有値 `push`・`pop`・`pop_push`・`grow`・`shrink` の冗長 `Vec.truncate` を `Vec.len (ref items) > count` ガード化し、`push` で末尾スロット再利用（`Array.write`）、`pop` / `pop_push` で `Vec.pop_mut` / `Vec.push_mut` による最小手順化（非 `Copy`・`Drop` 安全維持、`clear_mut` の容量保持化）を実施。
  - `sift_down`・`sift_down_hole` にフル 4 子 2 段トーナメント比較（`c3 = first + 3`, `c3 >= 3 && c3 < count`）と `sift_up` の事前境界ガードを導入し、`sift_down_hole` 内ループの境界検査トラップを 0 件化（`ranges.rs` PR33 で静的証明、`view[hole] = view[best]` 直接代入）。
- `std/HashMap.tz`:
  - D-59・D-70 準拠の単一プローブ所有インターン API `HashMap.try_insert :: (Hash<'key>, Eq<'key>, Copy<'value>) => own 'key -> own 'value -> own HashMap<'key, 'value> -> (HashMap<'key, 'value> * 'value * bool)` を追加し、`@complexity`・`@since`・`@see`・doctest を整備。
- `benchmarks/algorithm/dijkstra/tsuzuri_fp/Dijkstra.tz`: `intern_node` を `HashMap.try_insert` へ更新（純粋関数型規律を維持）。
- テスト・検証: `tests/priority_queue.rs`・`tests/hash_map.rs`・`tests/bounds_checks.rs`・`tests/std_argument_order.rs`・`tests/std_tags.rs`・`tsuzuri test --doc std`・`tests/benchmark_algorithm.mjs` すべて通過。`docs/language/05-control-and-expressions.md` 更新済み（`docs/language.md` 統合および生成ブロック同期はトレイン最終合成で実施）。
