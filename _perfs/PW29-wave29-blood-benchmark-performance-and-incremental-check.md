# PW29: Wave 29: Blood `v0.0.22` 横断ベンチマーク比較から導出した性能・省メモリ・単発増分検査の改善（11 件）

| 項目 | 内容 |
| --- | --- |
| ID | PW29 |
| 分類 | Wave（実装単位の親チケット。Blood `v0.0.22` 10 言語横断ベンチマーク比較からの改善施策） |
| 優先度 | P1（Blood `v0.0.22` 横断ベンチマーク比較で判明した文字列 join/split・`utf8string` SSO・範囲証明・`std/Regex`・`tzroutine`・多倍長算術・単発 CLI 増分 `check` の全 11 施策を束ねる） |
| 規模 | XL（子チケット 11 件：S 2 件・M 7 件・L 2 件） |
| 依存 | [PB55](PB55-pre-analysis-warm-check-short-circuit.md), [PB56](PB56-disk-persisted-root-incremental-check-and-kg-reuse.md), [PM30](PM30-streaming-string-join-producer-fusion.md), [PM31](PM31-zero-copy-string-split-length-and-stack-views.md), [PM32](PM32-utf8string-inline-sso-and-untagged-borrow.md), [PM33](PM33-sort-last-use-buffer-theft-and-single-scratch-mut-sort.md), [PM34](PM34-pure-heap-early-free-and-slice-copy-new-array.md), [PR98](PR98-range-proof-length-aliases-heap-sift-and-32bit-div-parse.md), [PR99](PR99-tzroutine-scope-inline-caller-and-batch-multi-wakeup.md), [D33](../_features/D33-integer-carrying-add-borrowing-sub-and-mul-wide.md), [D34](../_features/D34-regex-simd-teddy-flat-dfa-and-onepass-captures.md) |
| 後続 | – |
| 関連 | [PW28](PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md), [PW06](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md), [PW07](_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md) |
| 子チケット | PB55・PB56・PM30・PM31・PM32・PM33・PM34・PR98・PR99・D33・D34 |
| 状態 | todo |
| 起票 | 2026-12-25（Blood `v0.0.22` との 10 言語・全 58 ワークロード + `build20` + `hello` 比較計測と全既存チケット重複監査に基づいて起票。生データ保存先: `target/perf/blood-comparison/`） |
| 承認 | 不要（承認が要った `PM32` D1・`D33` D1 は 2026-12-25 に D-78 で承認済み。全 11 件に着手可） |
| 主な影響ファイル | `src/llvm_strings.rs`, `src/llvm/emitter_expr.rs`, `src/llvm_bytes_search.rs`, `src/llvm_bulk.rs`, `src/llvm_drop_plan.rs`, `src/ranges.rs`, `src/ranges_flow.rs`, `src/runtime/integer_compact.ll`, `src/runtime/tzroutine.c`, `src/check_incremental.rs`, `src/kg/build.rs`, `std/String.tz`, `std/Regex.tz`, `std/PriorityQueue.tz`, `std/Array.tz` |

## 実装者向け早見

- このチケットは **Wave 29（PW29）の親チケット**です。Blood `v0.0.22` との横断ベンチマーク比較（Apple M1 Max、`-O3 --cpu generic`、独立 3 試行）で明確な改善余地が確認され、既存の `todo` / `_completed` チケットと重複しない **11 件**を束ねています。
- `PW12`〜`PW28`（形式モデル検証の 369 件）の件数・構造を変更しないため、独立した Wave 29 として起票しました。
- `PM32`（D1）と `D33`（D1）は 2026-12-25 に [GUIDE D-78](../_features/GUIDE.md#d-78-wave-29-の要承認事項-2-件の承認pm32d33) で承認済みです。全 11 件が、各前提チケット（`PB56`: `GD18`・`GD19`、`D34`: `GD17`・`PR89`）を満たせば着手可能です。

## 目的

1. `apps`（`format_join`・`tokenize`・`csv_aggregate`・`record_sort`・`graph_bfs`）における Blood `0.0.22` との確保回数・ピーク RSS・時間差を逆転または解消する。
2. コンパイラ範囲証明（長さエイリアス・`Bytes.find`・4 分木ヒープ）、32-bit 除算縮小、特化 SWAR 整数解析、および `std/Regex.tz` の 2-byte SIMD Teddy / 平坦 `i32` DFA / One-Pass キャプチャ DFA によりアルゴリズム層の到達性能を底上げする。
3. `Routine.scope` のスタック一括確保・並列起床・呼び出しスレッド参加と、多倍長キャリー組み込み（要承認）で並行・128-bit 数値ワークロードを改善する。
4. 単発 CLI `tsuzuri check` へ前段入力キー短絡キャッシュとディスク永続ルート増分検査＋ルート KG 再利用を導入し、Blood の非デーモン増分 `check` 性能を上回る。

## 子チケット一覧

| ID | 内容 | 優先 | 規模 | 承認 |
| --- | --- | --- | --- | --- |
| [PB55](PB55-pre-analysis-warm-check-short-circuit.md) | 単発 CLI `tsuzuri check` の無変更時・前段入力キー短絡キャッシュ | P1 | S | 不要 |
| [PB56](PB56-disk-persisted-root-incremental-check-and-kg-reuse.md) | 単発 CLI `tsuzuri check` のディスク永続ルート増分検査とルート KG 再利用 | P1 | L | 不要 |
| [PM30](PM30-streaming-string-join-producer-fusion.md) | 生成元から `String.join` / `Utf8String.join` へのストリーミング融合 | P1 | M | 不要 |
| [PM31](PM31-zero-copy-string-split-length-and-stack-views.md) | `String.split` 遅延ループの `.length` 許容・スタックビュー・`offsets_ptr` 除去 | P1 | M | 不要 |
| [PM32](PM32-utf8string-inline-sso-and-untagged-borrow.md) | 所有 `utf8string` の 15B インライン SSO と無タグ `ref utf8string` 借用解決 | P2 | M | 承認済み（D-78: D1） |
| [PM33](PM33-sort-last-use-buffer-theft-and-single-scratch-mut-sort.md) | `Array.sort_with` / `sort_by` 最終使用バッファ引き継ぎと単一スクラッチ `sort_*_mut` | P2 | S | 不要 |
| [PM34](PM34-pure-heap-early-free-and-slice-copy-new-array.md) | 純粋ヒープバッファ早期解放と添字複写 `new [T](n, \i -> src[i])` の `memcpy` 化 | P2 | M | 不要 |
| [PR98](PR98-range-proof-length-aliases-heap-sift-and-32bit-div-parse.md) | 範囲証明拡張・32-bit 除算縮小・特化 `u64`/`i64` SWAR 整数解析 | P1 | M | 不要 |
| [PR99](PR99-tzroutine-scope-inline-caller-and-batch-multi-wakeup.md) | `tsuzuri_tz_scope_run` スタック一括確保・呼び出しスレッド参加・並列起床 | P2 | M | 不要 |
| [D33](../_features/D33-integer-carrying-add-borrowing-sub-and-mul-wide.md) | `Int.carrying_add`・`borrowing_sub`・`mul_wide` 組み込み関数 | P2 | M | 承認済み（D-78: D1） |
| [D34](../_features/D34-regex-simd-teddy-flat-dfa-and-onepass-captures.md) | `std/Regex` の 2-byte SIMD Teddy・平坦 `i32` DFA・One-Pass キャプチャ DFA | P2 | L | 不要 |

## レーン構成（ファイル非重複・並列実装単位）

| レーン | 子チケット（着手の順） | 前提となる既存チケット |
| --- | --- | --- |
| 1. 単発増分 `check` | `PB55` → `PB56` | `PB56` は `GD18`・`GD19`（弱: `GC82`） |
| 2. 文字列・ソート・メモリ | `PM30` → `PM31` → `PM32` → `PM33` → `PM34` | `PM31` 弱: `PR92`、`PM33` 弱: `PR77`・`GB53` |
| 3. 範囲証明・パース・多倍長算術 | `PR98` → `D33` | – |
| 4. 正規表現エンジン | `D34` | `GD17`・`PR89`（弱: `PR98`） |
| 5. 並行ランタイム | `PR99` | 弱: `GC19` |

## 受け入れ条件

- [ ] 子チケット 11 件すべてが完了し、`_completed/` へ移動されている。
- [ ] 各チケットの回帰テスト・`node scripts/check-pr-ready.mjs`・必要な `ci:*` ラベル付き CI がすべて通過している。
- [ ] 実装前後で Blood `v0.0.22` 比較計測を再実行し、`docs/benchmarks.md` に記録する。
