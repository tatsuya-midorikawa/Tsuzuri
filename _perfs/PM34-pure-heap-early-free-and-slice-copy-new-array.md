# PM34: 純粋ヒープバッファの最終使用直後早期解放と添字複写 `new [T](n, \i -> src[i])` の `memcpy` 化

| 項目 | 内容 |
| --- | --- |
| ID | PM34 |
| 分類 | 性能（ピーク RSS・ページフォルト削減・実行速度） |
| 優先度 | P2（`apps/graph_bfs` のピーク RSS を 14.33 → 約 12.2 MiB へ削減して Blood 12.23 MiB に並べ、添字複写配列構築を `@llvm.memcpy` へ単一パス化する） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW29](PW29-wave29-blood-benchmark-performance-and-incremental-check.md) |
| 関連 | [PR13](_completed/PR13-zero-init-array-calloc-and-memset.md)・[PR62](_completed/PR62-static-drop-plan-for-moved-values.md)・[GB91](../_features/_completed/GB91-drop-order-spec-and-implementation-mismatches.md)・[PR74](PR74-drop-plan-short-circuit-self-tail.md)・[PR85](PR85-drop-code-inlined-per-site.md) |
| 親 | [PW29](PW29-wave29-blood-benchmark-performance-and-incremental-check.md) |
| 状態 | todo |
| 起票 | 2026-12-25（Blood `v0.0.22` 横断ベンチマーク比較・HEAD `15d56e32` / `2026.12.22+stable.1` / Apple M1 Max / `generic` 計測と `src/` 監査から起票） |
| 承認 | 不要（`Drop` 順序・`Alloc.since` 計数・WASM メモリ上限トラップ・意味論不変） |
| 主な影響ファイル | `src/llvm_drop_plan.rs`, `src/llvm/emitter_expr.rs`, `tests/drop_plan.rs`, `tests/arrays.rs` |

## 目的

観測可能な副作用（利用者 `Drop`・参照カウント・外部ハンドル・クロージャ）を持たない純粋ヒープバッファを最終使用直後に早期解放して後続確保でウォームページを再利用し、また添字複写 `new [T](n, \i -> src[i])` を `@llvm.memcpy` へ直接下降する。

## 現状

`benchmarks/apps/Main.tz:208-246` の `apps/graph_bfs`（`size = 100,000`、Apple M1 Max、`-O3 --cpu generic`）:

| 実装 | 時間 (ms) | ピーク RSS (MiB) |
| --- | ---: | ---: |
| Tsuzuri | 4.666 | 14.33 |
| C / C++ / Rust | 4.515〜4.590 | 14.31〜14.39 |
| Blood `0.0.22` | 4.175 | 12.23 |

1. **7 バッファ全生存による RSS +2.10 MiB**:
   - `edges`（6.40 MB）・`degrees`（0.80 MB）・`offsets`（0.80 MB）・`cursor`（0.80 MB）・`adjacent`（3.20 MB）・`distances`（0.80 MB）・`queue`（0.80 MB）の計 `13,600,008 B` がすべてスコープ終了（`Main.tz:246`）まで生存する。
   - Blood は生存区間終了で `degrees` を `offsets` 構築後、`edges` と `cursor` を CSR scatter 後（`distances`/`queue` 確保前）に解放するため、ピーク生存量が `10.68 MiB`（RSS `12.23 MiB`）に収まり、新規 OS ゼロフィル・ページフォルトも回避している。
2. **添字複写 `new [i64](size, \index -> starts[index])`（`Main.tz:224`）のスカラーループ**:
   - `src/llvm/emitter_expr.rs:3791`（`NewArray`）は定数埋め（[PR13](_completed/PR13-zero-init-array-calloc-and-memset.md)）には `calloc`/`memset` を使うが、`starts[index]` のような恒等添字複写は 100,000 回の境界検査付きスカラーループを出力している（C は `memcpy`、Rust は `offsets[..n].to_vec()`）。

## 進め方

1. **純粋ヒープバッファの最終使用直後 `@tz.free`（`src/llvm_drop_plan.rs`）**:
   - 対象を「利用者 `Drop`・`Rc`/`Arc`・外部ハンドル（ObjC/COM/`File` 等）・関数値を含まない `Array` / `Vec` / `String` / `Utf8String` の静的ローカル」に厳格に限定する（[GB91](../_features/_completed/GB91-drop-order-spec-and-implementation-mismatches.md) の `Drop` 順と無関係）。
   - 同一ブロック内の後続に確保が存在し、かつ残りの読み取りおよび推移的借用がゼロになった地点で `@tz.free` を発行し、`DropPlan` 上で移動済み（スコープ末尾の解放を省略）にマークする。
   - `Alloc.since` の `used.frees` 期待値と WASM `--wasm-max-memory` トラップ位置を保つため、`--allocator counting` および `wasm_limited_heap` では無効化する。
2. **恒等添字複写 `NewArray` の `@llvm.memcpy` 化（`src/llvm/emitter_expr.rs:3791`）**:
   - `!needs_drop` なフラット `Copy` 要素型の `new [T](n, \i -> src[i])` および `new [T](n, \i -> src[base + i])`（`src` は `Array`・スライス・`FixedArray`・`Vec`、`n` と `base` は副作用なし）を、単回の境界検査（`n >= 0`・`base >= 0`・`base + n <= src.length`）＋ `@llvm.memcpy` へ下降する。

## 受け入れ条件

- [ ] `apps/graph_bfs` のピーク RSS が `14.33 → 約 12.2 MiB` へ減少し、`Main.tz:224` の生成 LLVM IR に `@llvm.memcpy` が現れる。
- [ ] 利用者 `Drop`・`Rc`/`Arc`・借用中のバッファが早期解放されないこと、`--allocator counting` の `used.frees` と `--wasm-max-memory` トラップ位置が不変であることを `tests/drop_plan.rs`・`tests/arrays.rs`（native・wasm32 `-O0` / `-O3`、ASan）で確認する。
- [ ] 0 要素、`n < 0`、`base + n > src.length` オーバーフロー境界でトラップ種別と結果が既存動作と一致する。
