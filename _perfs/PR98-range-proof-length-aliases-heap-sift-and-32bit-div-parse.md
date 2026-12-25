# PR98: 範囲証明の拡張（長さエイリアス・`Bytes.find` 事後条件・4 分木ヒープ）、32-bit 除算縮小、および特化 `u64`/`i64` SWAR 整数解析

| 項目 | 内容 |
| --- | --- |
| ID | PR98 |
| 分類 | 性能（境界検査除去・算術命令縮小・整数パース高速化） |
| 優先度 | P1（`std/Regex`・`RegexEngine`・`PriorityQueue`・`Dijkstra` の残留境界検査と `graph_bfs` の 64-bit 除算、`format_join` / `csv_aggregate` の 1〜7 桁・20 桁整数解析オーバーヘッドを一括解消する） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW29](PW29-wave29-blood-benchmark-performance-and-incremental-check.md) |
| 関連 | [PR15](_completed/PR15-loop-slack-margin-bounds-proofs.md)・[PR33](_completed/PR33-indirect-for-range-and-monotone-shrinking-index-bounds.md)・[PR44](_completed/PR44-zero-copy-string-split-loop-swar-parse-and-concat-compare.md)・[PR58](_completed/PR58-priority-queue-owned-pop-hole-sift-and-tournament.md)・[GA91](../_features/_completed/GA91-let-rec-group-entry-facts.md)・[D34](../_features/D34-regex-simd-teddy-flat-dfa-and-onepass-captures.md) |
| 親 | [PW29](PW29-wave29-blood-benchmark-performance-and-incremental-check.md) |
| 状態 | todo |
| 起票 | 2026-12-25（Blood `v0.0.22` 横断ベンチマーク比較・HEAD `15d56e32` / `2026.12.22+stable.1` / Apple M1 Max / `generic` 計測と `src/` 監査から起票） |
| 承認 | 不要（トラップ条件・数値意味論・公開 API を変えない内部最適化） |
| 主な影響ファイル | `src/ranges.rs`, `src/ranges_flow.rs`, `src/ranges_intervals.rs`, `src/llvm_ranges.rs`, `src/llvm/emitter_expr.rs`, `src/llvm/emitter_builtins.rs`, `src/llvm_control.rs`, `src/runtime/integer_compact.ll`, `std/PriorityQueue.tz`, `tests/bounds_checks.rs`, `tests/integer_ranges.rs` |

## 目的

Blood `v0.0.22` との比較（`algorithm/regex` `0.834 vs 1.117 ms`、`algorithm/dijkstra` `2.858 vs 3.419 ms`、`apps/graph_bfs` `4.175 vs 4.666 ms`、`apps/format_join` / `csv_aggregate`、`control/integer128_mix`）の調査で特定した、コンパイラ範囲証明・除算幅縮小・整数パースの取りこぼしを一括で解消する。

## 現状と根本原因

1. **`let len = text.length` で `PR15` スラック窓証明が完全に失効する**:
   - `length_root`（`src/ranges.rs:1611-1623`）は構文上の `TypedExprKind::Length` / 直接 `Array.len`・`Vec.len` のみ認識し、`facts.fixed` の不変ローカルエイリアスを解決しない。
   - 結果、`benchmarks/algorithm/regex/tsuzuri/RegexEngine.tz:1358, 1428` および `std/Regex.tz:2934-2984, 3025-3063` の `while p >= 0 && p + 16 <= len do` / `while p < len do` で `window_term`（`src/ranges.rs:1808-1848`）が `None` を返し、全 `text[p]`・`Simd.load text p` に境界検査が残留している。
2. **`Bytes.find` / `find_from` の `Some idx` 事後条件が未登録**:
   - `src/ranges_flow.rs` / `src/ranges_intervals.rs` が `0 <= idx < bytes.length` を種付けしないため、`Dijkstra.tz:140` などの下流スライス・添字が未証明になる。
3. **2 分木・4 分木ヒープの `sift_down_hole` と `PriorityQueue.push_mut`**:
   - `std/PriorityQueue.tz:82-116`・`Dijkstra.tz:288-328` の `let mut hole = 0`（`hole = best_i` で再代入）に対し `hole >= 0` の帰納的非負性と `(hole <<< k) + 1 < count - c`（`count <= view.length`）が証明できず、各レベル 5 回の境界検査が残留。
   - `PriorityQueue.push_mut`（`std/PriorityQueue.tz:311`）のみスワップ版 `sift_up`（3 ロード + 3 ストア/段）を呼び、[PR58](_completed/PR58-priority-queue-owned-pop-hole-sift-and-tournament.md) の `sift_up_hole`（1 ロード + 1 ストア/段）を使っていない。
4. **32-bit に収まる 64-bit `/`・`%` と狭幅 `for` ループの冗長 `@llvm.assume`**:
   - `apps/graph_bfs`（`Main.tz:215`）は被除数が `[0, 2^32-1]`、除数が `[1, 1_000_000]` と証明可能だが 800,000 回の 64-bit `urem i64` を実行する。
   - `narrow_range_loop`（`src/llvm_control.rs:437-446`）は始点・終点が静的に `[T::MIN, T::MAX]` 内に収まる `for` ループでも毎反復 `@llvm.assume` を出力して最適化を妨げる。
5. **1〜7 桁整数パースが SWAR を通らず、20 桁 `u64` で毎回 `udiv i64 %limit, 10` を実行**:
   - `@tz.integer.parse.latin1`（`src/runtime/integer_compact.ll:5-158`）は `8 <= len` 未満（`apps/csv_aggregate` の 100%）でスカラーループへ落ち、20 桁 `u64`（`apps/format_join` の 45.8%）では `lead.last.check`（line 94）で動的 `udiv i64 %limit, 10` を実行し、全呼び出しが `alloca i64` と `@tz.integer.scan.latin1`（`src/runtime/integer.ll:433-489`）を経由している。

## 進め方

### Phase 1: 境界検査除去の拡張と `PriorityQueue.push_mut` のホールシフト化
- `src/ranges.rs`（`length_root`・`window_term`・`upper_term`）で、`root` が `facts.stable` に属する場合に `facts.fixed` 不変ローカルが `Length(root)` と等価または上界拘束されることを解決する。
- `src/ranges_flow.rs` で `Bytes.find`・`find_from`・`rfind`・`rfind_from` の `Some idx` 腕に `0 <= idx < bytes.length` を種付けする。
- 帰納的非負 `hole >= 0`（`hole = (hole <<< k) + c` 再代入で保存）と `count <= view.length` からの `first + c < view.length` 導出を `src/ranges_flow.rs` / `src/ranges_intervals.rs` に追加し、`std/PriorityQueue.tz:311` の `push_mut` を `sift_up_hole` に切り替える。

### Phase 2: 32-bit 除算縮小と `narrow_range_loop` 冗長 `@llvm.assume` 除去
- `src/llvm_ranges.rs` / `src/llvm/emitter_expr.rs` で、範囲事実により両被演算子が `[0, u32::MAX]` に収まる 64-bit `udiv`/`urem`（および非負 `sdiv`/`srem`）を `i32` に縮小して `zext` で戻す（`0` 除算トラップ条件はそのまま保持）。
- `src/llvm_control.rs:437-446`（`narrow_range_loop`）で、開始・終了式が既に狭幅整数型の `[T::MIN, T::MAX]` 内にあるときループ本体内の `@llvm.assume` を省略する。

### Phase 3: 特化レジスタ戻り `{ i64, i1 }` `u64`/`i64` 10 進 Latin-1 高速パーサ
- `src/llvm/emitter_builtins.rs:1502-1607` から `alloca i64`・`@tz.integer.scan.latin1` をバイパスする高速経路 `@tz.integer.parse_u64.latin1` / `parse_i64.latin1`（先頭バイトが `'1'..'9'` または単一 `'0'` のときのみ進入）を追加し、長さ別に展開する:
  - `1..=3` 桁: 分岐なしアンロール積算
  - `4..=7` 桁: `i32` 4 バイト SWAR ＋ 0〜3 バイト末尾
  - `8..=19` 桁: ループなし `i64` 8 バイト SWAR（1〜2 回）＋末尾
  - `20` 桁（`u64`）: 8B SWAR×2 ＋ 3 桁 ＋ コンパイル時定数 `u64::MAX / 10`（`1844674407370955161`、余り `5`）判定（`udiv` 全廃）
- 符号・`'_'`・`0x`/`0b`・非数字を含む入力は既存の `@tz.integer.parse.latin1` へフォールバックし、意味論を 100% 保持する。

## 受け入れ条件

- [ ] `let len = text.length` を用いたループおよび `std/PriorityQueue.tz` `sift_down_hole` の境界検査が IR 上で除去され、`Bytes.find` の `Some idx` 添字が境界検査なしになる。
- [ ] `apps/graph_bfs` の `urem i64` が `urem i32` に縮小され、`narrow_range_loop` の冗長 `@llvm.assume` が消える。
- [ ] `u64`/`i64` 10 進パースの 1〜20 桁境界値（`0`, `u64::MAX`, `u64::MAX + 1`, `i64::MIN`, `i64::MAX`, `0x`, `_` 混入）が既存パーサと全件一致する。
- [ ] `tests/bounds_checks.rs`・`tests/integer_ranges.rs`・`tests/priority_queue.rs`・`tests/integers.rs` が native / wasm32 の `-O0`・`-O3` で通過する。
