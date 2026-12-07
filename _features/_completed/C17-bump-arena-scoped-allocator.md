# C17: 一括リセット可能なスコープ付き線形バンプアロケータ（`BumpArena`）

| 項目 | 内容 |
| --- | --- |
| ID | C17 |
| 優先度 | P1（1 リクエスト／1 パイプラインバッチ内の異種バイト列・スライス群を個別 `malloc`/`free` ゼロで高速確保・一括再利用できる） |
| 規模 | L |
| 依存 | [A09](A09-named-lifetimes.md), [C08](C08-mutable-slices.md), [A31](A31-in-place-writes-keep-stored-borrows.md), ([A46](../A46-union-named-regions.md)) |
| 後続 | – |
| 関連 | [C10](C10-shared-ownership.md), [F13](F13-custom-allocators.md), [PM05](../../_perfs/_completed/PM05-small-allocator.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-redis` を参考にした Redis パイプライン応答構築のアロケーション分析と `std/Arena.tz` 調査から起票） |
| 承認 | 確定（2026-12-07 実装時確定: モジュール名・型名は名前付き領域 `{r}` との衝突を避け `BumpArena` を採用。確保要素型は真の $O(1)$ `reset` と `{r}` 領域健全性を保証するため `Drop` 不要かつ借用を保持しない平たい `Copy` 型（`is_copy && !needs_drop && !carries_loans`）限定を採用。`reset` は既存チャンク連結リストを保持したまま先頭へ $O(1)$ 巻き戻しし 2 バッチ目以降の OS ヒープ確保 0 回を保証。D-59 は `subject(&["BumpArena"])` として最終引数に統一） |
| 改善する劣位 | 既存の `std/Arena.tz` は単一型 `'a` の世代付きハンドルグラフ用であり、C の `ngx_pool_t` や Rust の `bumpalo` のように異種サイズのバイトスライス・配列をポインタ加算 2 命令で確保してバッチ終端に $O(1)$ リセットする手段がない |
| 主な影響ファイル | `std/BumpArena.tz`（新規）, `crates/tsuzuri-stdlib/src/lib.rs`, `src/stdlib.rs`, `src/check.rs`, `src/check/builtins.rs`, `src/polymorph.rs`, `src/polymorph/specializer.rs`, `src/ownership/call_facts.rs`, `src/ownership/checker_body.rs`, `src/effects.rs`, `src/pinned_rules.rs`, `src/capabilities.rs`, `src/llvm.rs`, `src/llvm_bulk.rs`, `tests/bump_arena.rs`（新規）, `tests/suite_ownership.rs`, `tests/std_argument_order.rs`, `tests/std_examples.rs`, `docs/language/*.md`, `docs/architecture/*.md` |

## 目的

リクエスト処理・プロトコルバッチ（例: 100〜1,000 件の Redis パイプライン応答）・コンパイラパス・フレーム単位計算向けに、連続メモリチャンクからポインタ加算だけでバイトスライスや平たい配列を切り出し、スコープ終了または `reset` 呼び出し時に **個別 `free` ゼロ・$O(1)$ 時間** で領域全体を再利用できる型安全な線形バンプアロケータを提供する。

## 現状

- 既存の `std/Arena.tz`（[C10](C10-shared-ownership.md)）は `record Arena<'a> { id, values: Vec<'a>, owners: Vec<i64>, slots: Vec<Slot>, free }` であり、同一の型 `'a` のノードを `Handle<'a>` で参照する循環グラフ向けコレクションである。可変長の `[ubyte]` や異なる型のスライスを連続領域から切り出す用途には使えない。
- Redis の `decode_arr_1000_bulks` では、`--allocator system` で `61.4 µs`、`--allocator small` で `34.1 µs` であり、1,000 個の 8B バルク文字列に対する 1,000 回の確保と 1,000 回の解放が時間の約半分を占めている。バンプアロケータなら 1 チャンク内でのポインタ加算のみになり、解放コストは完全に **0** になる。

## 仕様（案）

`unsafe` を一切使わず、Tsuzuri の既存の借用検査と内部可変性のないチャンク管理だけで 100% のメモリ安全性を保証する設計とする：

1. **所有権と借用によるダングリング防止の仕組み（核心）**:
   - **問題**: Rust の `bumpalo` は `&Bump`（共有参照＋内部可変性）から `&mut [T]` を切り出すため、`reset(&mut bump)` との排他性は守れるものの、内部チャンク管理に `unsafe` を使っている。Tsuzuri でも同じ外見契約を安全に実現できる：
     - `BumpArena` を不透明ハンドル／組み込み型とし、切り出し操作 `alloc_bytes :: own i64 -> ref BumpArena -> ref [ubyte]`（または書き込み付き `alloc_slice_copy :: Copy<'a> => ref ['a] -> ref BumpArena -> ref ['a]`、初期化関数付き `alloc_init`）は **`BumpArena` の共有借用 `ref BumpArena` を受け取り、その loan を結果スライス `ref ['a]` に引き継ぐ**！
     - 既存のチャンクに収まらないときは、古いチャンクを **絶対に `realloc` 移動せず**（移動すると既に返した `ref ['a]` がダングリングになるため！）、新しいチャンクをチャンク連結リストに追加する。これにより既存の全 `ref ['a]` ポインタは `BumpArena` がリセットまたは破棄されるまで不動・有効であり続ける！
     - そして **`BumpArena.reset :: ref mut BumpArena -> unit`**（および `BumpArena` 自体の破棄）は **排他参照 `ref mut BumpArena`** を要求するため、切り出したスライス（や [A46](../A46-union-named-regions.md) の `RespView {r}`）が 1 つでも生存している間は、Tsuzuri の標準借用検査が **`reset` 呼び出しを `E1014` でコンパイル時に 100% 阻止**する！
2. **対象要素型（Phase 1）**:
   - 個別のデストラクタ走査を不要にして真の $O(1)$ `reset` を保証するため、Phase 1 では **`Copy` かつ平たい型（または `Copy` 型で内部ヒープ所有を持たない型：`ubyte`・数値・タプル・借用ビュー `[RespView {r}]` 等）** に限定する。
3. **主な API 候補**（D-59: 対象 `BumpArena` が資源ハンドルかコレクションかを明確化し、`tests/std_argument_order.rs` に登録）：
   - `with_capacity :: own i64 -> BumpArena` / `empty :: BumpArena`
   - `copy_slice {r} :: Copy<'a> => ref ['a] -> ref {r} BumpArena -> ref {r} ['a]`（平たい型制約または専用マーカー）
   - `init_slice {r} :: Copy<'a> => own i64 -> own (i64 -> 'a) -> ref {r} BumpArena -> ref {r} ['a]`
   - `reset :: ref mut BumpArena -> unit`（最大チャンクまたは先頭チャンクを保持したままカーソルを `0` に戻す）
   - `allocated_bytes :: ref BumpArena -> i64`

## 設計

1. `RESERVED_MODULES`・`stdlib::OPT_IN`・不透明レコード・`Drop`（全チャンク解放）として `BumpArena` を登録する。
2. アラインメント（16 バイト境界または要素アラインメント）を守ったインライン可能なポインタ加算 fast path（`cursor + aligned <= end` なら 3 命令、溢れたら `alloc_chunk_slow`）を実装する。
3. **スレッド安全性**: `ref BumpArena` から内部カーソルを進めるため、`BumpArena` は **`Sync` ではない**（`Send` のみ可：`tzroutine` へ所有移動してそのルーチン内で使うことはでき、複数スレッドから `ref BumpArena` を同時共有して競合バンプすることは型システムで禁止する！`Rc` と同じ `Send` / `!Sync` 区別に注意して `Type::can_send` / 共有規則を設定する）。

## テスト計画

- 10,000 個の可変長スライスを `BumpArena` に連続確保し、`reset` を挟んで 100 バッチ反復した際、2 バッチ目以降の OS ヒープ確保回数（`Alloc.count`）が **0 回** であることを検証する。
- チャンク境界を跨ぐ確保でも、それ以前に切り出した全スライスの内容が 1 byte も壊れず有効であることを ASan 下で検証する。
- **安全性テスト（必須）**:
  - 切り出した `let s = BumpArena.copy_slice data (ref pool)` の生存中に `BumpArena.reset (ref mut pool)` や `pool` の move を行うと `E1014` で拒否されること。
  - `BumpArena` のスコープ外へ `s` を返そうとすると `E1013` で拒否されること。
  - 複数 `tzroutine` 間での `&BumpArena` 同時共有によるデータ競合が型検査で確実に拒否されること。

## 受け入れ条件

- [x] `BumpArena` でスライスの $O(1)$ ポインタ加算確保と $O(1)$ `reset` 再利用が動作し、ウォームアップ後のバッチ反復で追加 `malloc`/`free` が 0 回になる。
- [x] チャンク成長時のポインタ不動性、`reset` 時の借用排他性（`E1014`）、スコープ脱出防止（`E1013`）、スレッド安全性（データ競合防止）がすべて満たされる（ASan 通過）。
- [x] `tests/std_argument_order.rs`・`docs/language/*.md`・`docs/architecture/*.md` が更新・通過している（`docs/language.md` 統合生成および `Tsuzuri-Reference` 同期はバッチトレイン統合後に対処）。

## 対象外

- `Drop` を要する任意所有値を格納して逆順デストラクタリストを辿る汎用ドロッパブル・アリーナ（必要なら Phase 2 で検討）。
