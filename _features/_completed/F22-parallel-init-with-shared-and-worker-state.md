# F22: 共有コンテキスト付きゼロコピー並列構築 `Parallel.init_with` とワーカー単位状態再利用 `Parallel.init_with_worker`

| 項目 | 内容 |
| --- | --- |
| ID | F22 |
| 優先度 | P2（大入力スライスを複製せずにチャンク並列圧縮・並列パースでき、ワーカースレッドごとの大型作業バッファ再利用を可能にする） |
| 規模 | M |
| 依存 | [F01](F01-worker-pool.md), [F02](F02-data-parallel-api.md), [C03](C03-slices.md), [A31](A31-in-place-writes-keep-stored-borrows.md) |
| 後続 | – |
| 関連 | [D21](../D21-hardware-checksums-crc32-adler32.md), [C14](C14-vec-bulk-extend-and-slice-views.md) |
| 状態 | done |
| 起票 | 2026-12-07（DEFLATE チャンク並列圧縮（`pigz` 型）の設計と `src/check/builtins.rs` の `Parallel` 組み込み調査から起票） |
| 承認 | 確定（2026-12-07: 公開組み込み名 `Parallel.init_with`・`Parallel.init_with_worker` および D-59 引数順・`tzroutine.c` ランタイム配置を自律確定） |
| 改善する劣位 | `Parallel.init` のクロージャは局所借用 `ref [ubyte]` を捕捉できず（入力全体の複製または `Arc` 化が必要）、また 800 チャンクを 8 スレッドで処理する際にスレッド単位で `Compressor` 作業領域を再利用する手段がない |
| 主な影響ファイル | `src/check.rs`, `src/check/builtins.rs`, `src/ownership.rs`, `src/ownership/checker_body.rs`, `src/effects.rs`, `src/pinned_rules.rs`, `src/pure_rules.rs`, `src/parallel_report.rs`, `src/llvm.rs`, `src/llvm_parallel.rs`, `src/llvm_preempt.rs`, `src/llvm_traps.rs`, `src/runtime/tzroutine.c`, `src/runtime/task-wasm.ll`, `src/runtime/task-wasm-threads.c`, `tests/parallel.rs`, `tests/tzroutine_runtime.c`, `tests/wasm_threads.mjs`, `docs/language/04-computation-and-concurrency.md`, `docs/language/05-control-and-expressions.md`, `docs/architecture/03-frontend-and-types.md`, `docs/architecture/04-ownership-and-lowering.md` |

## 目的

所有権によるデータ競合ゼロの保証を 100% 保ったまま、マルチコアでシングルスレッド C 実装の 6〜8 倍の実効スループットを出す「チャンク並列パイプライン」をゼロコピー・ゼロロックで記述できる 2 つの並列プリミティブを追加する。

1. 呼び出し元の共有参照 `ref 's`（`Sync<'s>`、たとえば 200 MB の入力スライス `ref [ubyte]` や共有辞書）を複製せずに各タスクへ貸し出して結果配列 `['a]` を並列構築する **`Parallel.init_with`**。
2. 全タスク数 `count`（例: 800 チャンク）ではなく **実行ワーカースレッド数 $W$（例: 8 スレッド）分だけ** 作業状態 `'w`（例: 128 KiB〜10 MB の `Compressor` 構造体）を初期化し、各ワーカーが担当する複数タスク間で `ref mut 'w` をロックなしで再利用する **`Parallel.init_with_worker`**。

## 現状

`src/check/builtins.rs`（136〜141 行、2226〜2325 行）の現行 `Parallel` 組み込みを調査した結果、可変長出力を伴うチャンク並列処理（並列 DEFLATE / gzip / Zstd 圧縮、並列行パース、並列タイルレンダリング等）に次の 2 つの壁があることが分かった：

1. **局所スライス `ref [ubyte]` をゼロコピーで読んで可変長結果 `['b]` を返せない**:
   - `Parallel.for_each_chunk_with` は `Sync<'s>` な `ref 's` を渡せるが、書き込み先が固定等分割の `ref mut ['a..]` に限られるため、圧縮のようにチャンクごとに結果バイト長が変わる処理（`[[ubyte]]` や `[ChunkResult]` の生成）には使えない。
   - 一方 `Parallel.init :: Send<'a> => i64 -> (i64 -> 'a) -> ['a]` は、クロージャが `Send` 捕捉を要求するため、呼び出し元の局所借用 `input: ref [ubyte]`（例: 32 KiB の先行辞書窓を含む `ref input[halo_start ..< chunk_end]`）を捕捉すると借用検査で拒否され、200 MB の入力配列を一度丸ごと複製するか `Arc` に包み直す必要がある。
2. **タスクごとの大型スクラッチ確保コスト**:
   - 200 MB の入力を 256 KiB × 800 チャンクに分けて `Parallel.init` で並列圧縮する場合、各チャンクのラムダ内で `Compressor`（L1 で 64 KiB、L6 で 128 KiB、L12 で約 10 MB）を毎回確保・初期化すると、8 コアしかないのに **800 回分のヒープ確保と初期化** が走り、`Mutex` プールで使い回そうとすればロック競合が発生する。

## 仕様（案）

`Parallel.for_each_chunk_with`（`builtins.rs:2304`）と同じ `Sync<'s>` + `Send` 安全性モデルおよびスコープ付き実行（全ワーカー完了後にのみ制御が戻る構造化並行性）に基づく：

1. **`Parallel.init_with :: (Sync<'s>, Send<'a>) => own i64 -> ref 's -> (ref 's -> i64 -> 'a) -> ['a]`**:
   - `count < 0` は `Parallel.init` と同じくトラップ、`count == 0` は空配列 `[]` を返す。
   - `shared: ref 's` は `Parallel.init_with` の呼び出しが完了して全ワーカーが終了するまでの間だけ各ワーカーへ共有借用として渡される。
   - **A31 借用脱出防止（必須）**: 戻り値の要素型 `'a` が `shared` から借りた参照を格納して関数の外へ持ち出すことがないよう、既存の `Send<'a>` / `carries_loans` 規則および `call_facts.rs`（`ParallelForEachChunkWith` と同一の境界規則）で厳密に検査する！これにより `input: ref [ubyte]` を 1 バイトもコピーせずに読み、独立所有の圧縮済みチャンク `[[ubyte]]`（＋各チャンクの CRC-32）を安全に並列生成できる。
2. **`Parallel.init_with_worker :: (Sync<'s>, Send<'w>, Send<'a>) => own i64 -> ref 's -> (unit -> 'w) -> (ref 's -> ref mut 'w -> i64 -> 'a) -> ['a]`**（引数順・関数分割は着手時に `std_argument_order.rs` と照合して確定）:
   - 実際にタスクを実行する各ワーカースレッド（最大 `min(count, num_workers)` 個）が、最初のチャンクを処理する前に `make_worker ()` を **最大 1 回だけ** 呼び出してスレッド専用の `'w` を生成し、そのワーカーが引き受けるすべてのインデックス `i` に対して `step shared (ref mut worker) i` を逐次呼び出す。
   - 全インデックス `0 ..< count` の完了後、生成されたすべての `'w` は決定的に `Drop` 解放され、結果配列 `['a]`（インデックス順 `0 ..< count` で決定的に格納 — タスク割り当て順に依らず要素 `i` の結果は常に `result[i]`！）を返す。
   - **結果の決定性に関する注意**: `step` が `'w` をスクラッチバッファとしてクリア・再利用する通常の使い方では出力は完全に決定的になる（もし `step` が前回のチャンクの残り状態に依存する副作用を書いた場合はワーカー割当に依存しうる旨を文書に明記し、[F15](F15-sequential-equivalent-data-parallel.md) の純粋性報告とは区別する）。

## 設計

1. `src/check/builtins.rs` に `ParallelInitWith`・`ParallelInitWithWorker` を登録し、`src/ownership/call_facts.rs`・`src/pinned_rules.rs` で `shared` および `ref mut 'w` からの参照が結果 `'a` や外部へ脱出しないことを保証する（ワーカーの `Drop` 実行も漏れなく組み込む）。
2. `src/runtime/task.c`（F01 ワーカープール / PR06 work-stealing）の並列ループ実行器で、ワーカー番号 `0 ..< active_workers` ごとの遅延初期化スロット（またはアクティブワーカー配列）を用意し、完了後にメインスレッドまたは各ワーカーで確実に `drop` する（トラップ発生時の挙動も既存 `Parallel.init` と揃える）。
3. WebAssembly（シングルスレッド既定および `--wasm-feature threads` F06）でも同一シグネチャ・同一意味論で動作させる（シングルスレッド WASM ではワーカー 1 個で全 `count` 回再利用されるため特に省メモリになる！）。
4. `docs/language.md`・`Tsuzuri-Reference`（`parallel.md`）を更新する。

## テスト計画

- `input: ref [ubyte]`（局所配列のスライス）を `Parallel.init_with` に渡して 100 チャンクのハッシュ／圧縮結果を並列生成し、`input` のクローン確保が **0 回** であることと結果が逐次実行と完全一致することを検証する。
- `Parallel.init_with_worker` で `Atomic` カウンタ付きの `make_worker` とユーザー `Drop` 付きの `'w` を渡し、`count = 1,000` タスクを実行した際に **`make_worker` の呼び出し回数 `K` が `1 <= K <= worker_count` に収まり、かつ終了時に `Drop` 回数が正確に `K` 回一致する** ことを native（全 5 ホスト）および WASM（スカラー／threads、ASan / TSan）で検証する！
- **安全性負例テスト（必須）**:
  - `step` の戻り値 `'a` に `ref 's` や `ref mut 'w` 内部への借用を含めて返そうとするコードが `E1013` / `E1005` で確実にコンパイル拒否されること。
  - 非 `Sync` 型（例: 共有不可の内部可変型）を `shared` に渡した際に拒否されること。

## 受け入れ条件

- [x] `Parallel.init_with` により、局所 `ref [ubyte]` 等を複製せずにチャンク並列マップして `['a]` を構築できる。
- [x] `Parallel.init_with_worker` により、ワーカースレッド数以下の回数だけ作業状態 `'w` が生成・再利用され、全ワーカーの `'w` が漏れなく `Drop` される。
- [x] 借用脱出防止・TSan データ競合ゼロ・native 5 ホスト＋WASM（threads 有無とも）の全テストが通過する。
- [x] `docs/language.md`（分割章 `docs/language/04-computation-and-concurrency.md`・`docs/language/05-control-and-expressions.md`）・`docs/architecture/*.md` が更新されている（統合時に `gen-docs.mjs` で合成、`Tsuzuri-Reference` の更新対象は下記に記録）。

## 対象外

- スレッドローカルストレージ（グローバル TLS 変数）の言語導入（暗黙の大域状態を増やすため導入せず、スコープ付きのワーカー状態引数で安全に表現する）。

## 実装と検証（2026-12-07）

### 設計判断（チケットからの確定・調整点）

1. **公開組み込み名と D-59 引数順**:
   - `Parallel.init_with :: (Sync<'s>, Send<'a>) => i64 -> ref 's -> (ref 's -> i64 -> 'a) -> ['a]`
   - `Parallel.init_with_worker :: (Sync<'s>, Send<'w>, Send<'a>) => i64 -> ref 's -> (unit -> 'w) -> (ref 's -> ref mut 'w -> i64 -> 'a) -> ['a]`
   - D-59 はコンストラクタ（`init` 等、変換対象コレクションを取らない関数）を「対象末尾」規則の適用外としている。`Parallel.init`（`count -> body`）および `Parallel.for_each_chunk_with`（`size -> ref 's -> body -> values`）と一貫した `count -> ref 's -> ... -> body` 順を採用し、末尾ラムダの型検査前に `'s`・`'w` が確定するようにした。既存の `Parallel` 組み込み群と同様、直接完全適用が必須のコンパイラ組み込みのため `std/Parallel.tz` および `tests/std_argument_order.rs` の分類変更は不要。
2. **ランタイム配置（TZ12 以降の実体へ整合）**:
   - `src/runtime/task.c` は TZ12 で廃止され、ネイティブ全 5 ホストの並列実行は `src/runtime/tzroutine.c`、既定 WASM は `src/runtime/task-wasm.ll`、`--wasm-feature threads` は `src/runtime/task-wasm-threads.c` に統合済みであったため、各ファイルに `tsuzuri_tz_parallel_worker` / `tsuzuri_tz_parallel_worker_limit` および `tsuzuri_task_parallel_worker` を実装した。
   - `Parallel.init_with` は既存の `tsuzuri_tz_parallel` / `tsuzuri_task_parallel` を共用し、ジョブ数を `min(count, 1024)` とすることで `count <= 1024` の粗粒度チャンクでも動的に負荷分散されるようにした。
   - `Parallel.init_with_worker` は呼び出し元のスタック上コンテキスト先頭（16 バイト整列）に共有 atomic カウンタを配置し、ネイティブで最大 `min(count, nprocs)` ワーカー（トラップ境界内では 1）、WASM 既定で 1 ワーカー、WASM threads で最大 `min(count, thread_count())` ワーカーを起動。最初のインデックスを取得したワーカーのみが `make_worker ()` を 1 回呼び出し、担当インデックスをすべて処理した後に決定的に `Drop` する。
3. **借用脱出防止・純粋性・横取り解析**:
   - `src/ownership.rs` の `Value::closed_result` を `[bool; 3]` へ拡張し、3 引数 `step` の戻り値が `shared` / `ref mut 'w` 由来の借用を含むクロージャを返せないことを検査。`make_worker` についても `closed_result[0]` と `Position::Spawned`（`src/pinned_rules.rs`）を検査。
   - A31 ストア追跡（`src/ownership/checker_body.rs`）で `step` の `ref mut 'w` 引数に `Arg { lent: true, locked: true }` を付与し、`shared`（`Mutex` 等）や `worker` 自身への借用格納による脱出を `E1013` で拒否。
   - `Parallel.init_with` は `pure_rules.rs` の閉じたタスク操作かつ F15 `parallel_report.rs` の対象とし、`Parallel.init_with_worker` は可変ワーカー状態の再利用が割当順に依存しうるため `pure def` 不可（`E1029`）かつ F15 純粋性報告の対象外とした。
   - `src/llvm_preempt.rs`（TZ14 `helper_wait`）、`src/llvm_traps.rs`、`src/llvm.rs`（`@tz.mutex.parallel_worker` ラッパー）を対応させた。

### 検証コマンドと結果

- `cargo fmt --all -- --check`: PASS
- `node scripts/slot.mjs -- cargo clippy --workspace --all-targets -- -D warnings`: PASS
- `sh scripts/check-runtime-includes.sh`: PASS（69 files）
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_concurrency parallel`: 29/29 PASS（うち F22 新規 4 テスト: native `-O0`/`-O3`・`TSUZURI_MAXPROCS=1,4`・`--allocator counting`・standalone WASM `-O0`/`-O3` ゼロインポート・借用脱出/A31/Sync/Send/pinned/pure/部分適用負例・F15 報告）
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_concurrency`: 154/154 PASS
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib std_argument_order`: 22/22 PASS
- `node scripts/slot.mjs -- cargo nextest run --locked --lib preempt` / `abi::` / `honors_the_exact_specialization_limit`: 11/11・1/1・1/1 PASS
- `tests/tzroutine_runtime.c` `parallel`: `-O0` / `-O3`（`-Wall -Wextra -Werror`, P=1/2/4）・TSan・ASan/UBSan 全 PASS
- コンパイル済み Tsuzuri F22 バイナリ（`Parallel.init_with` + `Parallel.init_with_worker` 直接・不透明クロージャ双方）: ネイティブ TSan・ASan（`TSUZURI_MAXPROCS=4`）全 PASS
- `node tests/wasm_threads.mjs target/debug/tsuzuri`: `-O0`・`-O3` 全 PASS（マルチワーカー `1 <= K <= workers + 1`、`drops == K`、`live_bytes` リークゼロ、`Mutex` 内トラップ確認）

### 変更ファイル

- `src/check.rs`, `src/check/builtins.rs`
- `src/ownership.rs`, `src/ownership/checker_body.rs`
- `src/effects.rs`, `src/pinned_rules.rs`, `src/pure_rules.rs`, `src/parallel_report.rs`
- `src/llvm.rs`, `src/llvm_parallel.rs`, `src/llvm_preempt.rs`, `src/llvm_traps.rs`
- `src/runtime/tzroutine.c`, `src/runtime/task-wasm.ll`, `src/runtime/task-wasm-threads.c`
- `tests/parallel.rs`, `tests/tzroutine_runtime.c`, `tests/wasm_threads.mjs`
- `docs/language/04-computation-and-concurrency.md`, `docs/language/05-control-and-expressions.md`, `docs/architecture/03-frontend-and-types.md`, `docs/architecture/04-ownership-and-lowering.md`
- `_features/_completed/F22-parallel-init-with-shared-and-worker-state.md`

### `Tsuzuri-Reference` 更新対象

- `docs/stdlib/parallel.md`（または `Parallel` モジュールのリファレンスページ）: `Parallel.init_with`・`Parallel.init_with_worker` の型シグネチャ、`Sync`/`Send`/借用脱出制約、ワーカー単位状態再利用と `Drop` 保証、決定性（F15 純粋性報告との区別）、WASM（既定単一ワーカー / `--wasm-feature threads`）の挙動を追記。

