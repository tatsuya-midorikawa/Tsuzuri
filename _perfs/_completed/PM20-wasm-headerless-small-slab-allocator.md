# PM20: WebAssembly ヒープアロケータの小サイズ確保向けヘッダレス・スラブページ導入（PM05b）

| 項目 | 内容 |
| --- | --- |
| ID | PM20 |
| 分類 | WASM 省メモリ・実行速度（WebAssembly 線形メモリ上の小サイズオブジェクトにおける 16-byte ヘッダ排除） |
| 優先度 | P2 |
| 規模 | L |
| 依存 | [PM05](PM05-small-allocator.md), [F11](../../_features/_completed/F11-wasm-memory-limit.md) |
| 後続 | – |
| 関連 | [PM11](PM11-small-allocator-inline-fast-path.md), [PM18](PM18-recursive-union-headerless-nodes-and-intrusive-drop.md) |
| 状態 | done（2026-12-13。`heap-wasm.ll` および `heap-wasm64.ll` に 16/32/48/64 B 用 4 KiB アライン・ヘッダレススラブページ層と 16 MiB 単位 2 段ページビットマップ、および `@tz.alloc` の `noalias` 属性を導入。16 B オブジェクト 10 万個保持時の WASM ヒープ領域が 49 ページ `3,211,264 B` から `wasm32` で 25 ページ `1,638,400 B`（`−49.0%`、64 KiB スタック構成の総線形メモリでも `3,276,800 B` → `1,703,936 B` で `−48.0%`）、`wasm64` で 26 ページ `1,703,936 B`（`−46.9%`、総線形メモリ `−46.0%`）へ削減） |
| 起票 | 2026-12-12（`PM05` 完了時に将来課題 `PM05b` として記録されていた WASM 16B ヘッダオーバーヘッドの正式起票、HEAD `feda2d07`） |
| 承認 | 不要（`--wasm-max-memory` 上限契約・OOM トラップ種別・WASM インポートゼロ保証を維持した内部ヒープ改善） |
| 改善する劣位 | `src/runtime/heap-wasm.ll` および `heap-wasm64.ll` は全ブロックに 16 B ヘッダを置き最小容量を 32 B としているため、16 B 以下の小オブジェクト（短文字列・クロージャ環境・再帰ノード・リストチャンク）で 100% のメモリオーバーヘッド（実効サイズ 2 倍）が発生し、既定 16 MiB の WASM 線形メモリ上限内で扱える要素数が半減している |
| 手本にする既存実装 | ネイティブサイズクラス別ヘッダレススラブ: `src/runtime/heap-small.c`（`PM05` Phase 2）。WASM フリーリスト・上限置換・スレッドロック層: `src/runtime/heap-wasm.ll`・`heap-wasm64.ll`・`heap-wasm-threads.ll` |
| 主な影響ファイル | `src/runtime/heap-wasm.ll`, `src/runtime/heap-wasm64.ll`, `src/runtime/heap-wasm-threads.ll`, `src/llvm.rs`, `tests/wasm_memory.mjs`, `tests/wasm64.mjs`, `docs/architecture/04-ownership-and-lowering.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/run-managed.mjs`（WASM モード）および `list_sum`・`apps/tokenize`・`apps/binary_trees` における `wasm_memory_bytes`（線形メモリページ数）とウォールタイム |

## 実装者向け早見

- 範囲: `heap-wasm.ll`（および `heap-wasm64.ll`）において、サイズ 16 / 32 / 48 / 64 B 用の 64 KiB アライン（または 4 KiB アライン）スラブチャンクを導入し、チャンク先頭のメタデータとアドレスマスク判定によって個別ブロックの 16 B ヘッダをゼロにする。
- 最初に読む: ① `src/runtime/heap-wasm.ll` 全体 ② `src/llvm.rs` の `with_wasm_heap_limit` と単体テスト `wasm_heap_limit_lines_are_unique` ③ `src/runtime/heap-wasm-threads.ll` の `tsuzuri_thread_heap_live_bytes`。

## 目的

WebAssembly（`wasm32` / `wasm64`）における小オブジェクトのメモリ消費量を最大 **50% 削減** し、既定の 16 MiB 線形メモリ上限内で実行可能なワークロード規模を倍増させる。

## 着手条件と停止条件

### 着手条件
- `tests/wasm_memory.mjs`・`tests/wasm64.mjs`・`tests/wasm_threads.mjs` の現行テスト要件を確認し、変更前の WASM 線形メモリサイズを `target/perf/PM20-before/` に保存していること。

### 停止条件
- **S1（`F11` 上限置換との完全互換）**: `llvm::with_wasm_heap_limit` が行一致で置換する 3 行のパターンや、上限超過時の `AllocationFailure` トラップ位置・種別が壊れる場合。
- **S2（`wasm-threads` live bytes 会計一致）**: `tsuzuri_thread_heap_live_bytes` が返す生存バイト数が、全解放後に `0` に戻らない場合。
- **S3**: 単体で `heap-wasm.ll` をコンパイルするハーネス（`-mbulk-memory` なし環境を含む場合はその制約）が失敗する場合。

## 現状と計測

- `PM05` 実測のとおり、16 B オブジェクト 100,000 個を保持するワークロードで WASM 線形メモリが 3.2 MB（最小 32 B/個）以上膨張し、`apps/tokenize`（200,000 語）や `format_join`（100,000 要素）は既定 16 MiB 上限では OOM トラップに達する。
- スラブチャンク（例: 4 KiB 境界アライン、先頭 64 B のみページヘッダ `{ magic_or_flag, class_size, in_use_count, free_head, next_slab, prev_slab }`、残り 4,032 B をヘッダなしスロット配列として使用）を導入すれば、16 B オブジェクトは 1 個あたり約 **16.25 B** で格納でき、空になったスラブは既存の汎用大ブロックアロケータへ丸ごと返却・結合できる！

## 変えてはいけない意味

- アラインメント保証（16 B クラスは 16 B アライン、32 / 48 / 64 B も 16 B アライン）。
- `@tz.free(null)` の安全性、`@tz.realloc` によるスラブスロットから大ブロックへの正確なコピー移行、および全解放後のトップ縮小／再利用性。

## 仕様

### 前提とする他チケットのインターフェース
- `PM05`: `@tz.alloc` / `@tz.free` / `@tz.realloc` と `.unlocked` / `.base` 改名規則。
- `F11`: `--wasm-max-memory` 書き換え契約。

### 後続に提供するインターフェース
- `wasm32` / `wasm64` 共通の省メモリスラブ＋大ブロックハイブリッドアロケータ。

## 設計

1. **ページアライン判定またはチャンクビットマップによる O(1) スラブ識別**:
   - 大ブロックアロケータから 4 KiB 整列された 4 KiB チャンクを切り出し、チャンク番号 `addr >> 12` のスラブビット（または 64 KiB WASM ページ先頭ディレクトリ）で「スラブ内ポインタか通常ヘッダ付きブロックか」を `@tz.free` / `@tz.realloc` が $O(1)$ で分岐する。
   - スラブ内ポインタであれば `page_base = addr & -4096` のヘッダからサイズクラスとフリーリスト先頭を読み、1 ストアでフリーリストへ返却し、`in_use_count == 0` になった空スラブは大ブロックフリーリストへ返却して隣接結合する（これにより `live_bytes == 0` 不変条件が完全に保たれる！）。

## 実装手順

1. **変更**: `src/runtime/heap-wasm.ll`, `src/runtime/heap-wasm64.ll`, `src/runtime/heap-wasm-threads.ll`。**内容**: 16〜64 B 用 4 KiB スラブ層と空スラブ返却・`live_bytes` 会計を追加する。**確認**: `sh scripts/check-runtime-includes.sh` および `node scripts/slot.mjs -- cargo nextest run --locked --test suite_codegen`。
2. **変更**: `tests/wasm_memory.mjs`, `tests/wasm64.mjs`。**内容**: 小オブジェクト大量確保でのメモリ削減検証・スラブ⇔大ブロック間の `realloc` テスト・全解放後の再利用テストを追加する。**確認**: `node tests/wasm_memory.mjs target/debug/tsuzuri` および `node tests/wasm64.mjs target/debug/tsuzuri`。

## テスト計画

- `tests/features.mjs` の `wasmReallocationChecks`・`tests/wasm_threads.mjs`・`tests/wasm_memory.mjs`・`tests/wasm64.mjs` 全件通過。
- 16 B オブジェクト 10 万個確保時の `memory.size` ページ数が現行の約半分に減少することをアサートする。

## ドキュメント

- `docs/architecture/04-ownership-and-lowering.md` の WASM ヒープ節および `docs/benchmarks.md` を更新する。

## 受け入れ条件

- [x] 16 B オブジェクト大量確保時の WASM 線形メモリ消費量が現行比 40% 以上削減されること（10 万個確保時、64 KiB スタック総線形メモリが `wasm32` で `3,276,800 B` 50 ページ → **`1,703,936 B` 26 ページ `−48.0%`**、`wasm64` で **`1,769,472 B` 27 ページ `−46.0%`**、ヒープ増分単体で **`−49.0%` / `−46.9%`**）。
- [x] `wasm32`・`wasm32 threads`・`wasm64` の全メモリ上限・リーク会計テストが通過すること。

## 落とし穴

- 48 B クラスではスロット先頭アドレスが `64 + 48 * k`（すべて 16 の倍数！）になるため、16 B アラインメント（SIMD `v128` ストア要件）が自然に満たされることを確認すること。
- `@tz.realloc(ptr, old_size, new_size)` でスラブ内ポインタを拡大する際、コピー長には `min(class_size, new_size)` を使いスラブ境界外を読まないこと。

## 対象外

- ホスト提供アロケータ（`--allocator host`）の挙動。

## 決定事項

- **D1（既定案）**: スラブ対象サイズクラスを `16, 32, 48, 64` バイトの 4 クラスとし、65〜512 B は既存の `@tz.heap.fast` / `@tz.heap.small` 経路をそのまま維持する。
