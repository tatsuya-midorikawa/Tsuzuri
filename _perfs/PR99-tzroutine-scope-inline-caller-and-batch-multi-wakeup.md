# PR99: `tsuzuri_tz_scope_run` のスタック一括確保、呼び出しスレッド計算参加、およびバッチ投入・並列起床（`tzr_wakep_n`）

| 項目 | 内容 |
| --- | --- |
| ID | PR99 |
| 分類 | 性能（並行ランタイム `tzroutine`・フォークジョイン低遅延化） |
| 優先度 | P2（`cpp/task_parallel` の 1 呼び出しあたり 18 回ヒープ確保・50 回超ロック獲得・直列カーネル起床連鎖・呼び出しスレッド休眠を解消し、0.2911 ms 対 Blood 0.2506 ms の 40.5 µs 差を詰める） |
| 規模 | M |
| 依存 | ([GC19](../_features/_completed/GC19-wake-an-idle-processor-after-handoff-and-yield.md)) |
| 後続 | [PW29](PW29-wave29-blood-benchmark-performance-and-incremental-check.md) |
| 関連 | [PR46](_completed/PR46-tzroutine-worker-burst-adaptive-spin.md)・[TZ01](../_features/_completed/TZ01-tzroutine-runtime.md)・[TZ11](../_features/_completed/TZ11-parallel-on-scheduler.md) |
| 親 | [PW29](PW29-wave29-blood-benchmark-performance-and-incremental-check.md) |
| 状態 | todo |
| 起票 | 2026-12-25（Blood `v0.0.22` 横断ベンチマーク比較・HEAD `15d56e32` / `2026.12.22+stable.1` / Apple M1 Max / `generic` 計測と `src/runtime/tzroutine.c` 監査から起票） |
| 承認 | 不要（公開 API・デッドロック検出・プリエンプション・トラップ伝播の意味論不変） |
| 主な影響ファイル | `src/runtime/tzroutine.c`, `src/llvm_parallel.rs`, `tests/tzroutine.rs`, `tests/parallel.rs` |

## 目的

`Routine.scope` および `Parallel.*` のフォークジョイン（特にホストスレッドからの短時間バースト）で発生しているクロススレッド確保、ロック嵐、呼び出しスレッド遊休、直列カーネル起床連鎖を除去し、persistent ワーカープール（Blood `PoolTasks` / C++ / Rust）と同等以下の起動・合流遅延を達成する。

## 現状

`benchmarks/cpp/Kernels.tz:131-138` の `cpp/task_parallel`（16 分割、Apple M1 Max 10 コア、`-O3 --cpu generic`）:

- Blood `0.0.22`（`PoolTasks` / `run_workers`、ワーカー 0 を呼び出しスレッドで実行）: **0.2506 ms**
- Tsuzuri（`Routine.scope` → `tsuzuri_tz_scope_run`、`src/runtime/tzroutine.c:3934-3949`）: **0.2911 ms**（差 **+40.5 µs**）

`src/runtime/tzroutine.c` に次の 4 つの複合オーバーヘッドがある。

1. **1 呼び出しあたり 18 回の `malloc`/`calloc`/`free`（うち 16 回がクロススレッド解放）**:
   - `tsuzuri_tz_scope_enter` と `tsuzuri_tz_scope_run` がそれぞれ `calloc(1, sizeof(tzr_scope))` + `free`（`tzroutine.c:2704, 2750, 3948`）し、さらに `16 × malloc(sizeof(tzr_scope_child))` を呼び出しスレッドで確保してワーカースレッド側で `free` する（`tzroutine.c:3930, 3944`）。
2. **ホスト呼び出しスレッド（pseudo-G、`m == NULL`）が計算ゼロで 2 回の OS スリープ／起床を払う**:
   - `tsuzuri_tz_scope_run` は 16 個の G を spawn した直後に `tzr_scope_wait` → `tzr_park` → `ulock_wait`（`tzroutine.c:2081, 3947`）で休眠し、最後の子完了時の `ulock_wake` を待つ（Blood や C++・Tsuzuri 自身の `tsuzuri_tz_parallel` は呼び出しスレッドでチャンク 0 を直接実行する）。
3. **50 回超のグローバルロック獲得**:
   - `m == NULL` のため 16 回の `tzr_spawn` ごとに `gfree_lock`（`tzroutine.c:2369`）・`scope->lock`（`tzroutine.c:2727`）・`tzr_sched.lock`（`tzroutine.c:1308`）を個別に獲得する。
4. **`tzr_wakep` の直列デイジーチェーン起床（`tzroutine.c:1388-1402, 1793`）**:
   - [PR46](_completed/PR46-tzroutine-worker-burst-adaptive-spin.md) の `tzr_park_spin`（`(cur + 1) * 2 < nprocs`、`tzroutine.c:1618`）は 10 コア環境でスピン数を最大 4 に制限するため、残り 5〜6 ワーカーがカーネル休眠に入る。
   - `tzr_wakep()` の `nmspinning: 0 → 1` CAS が 1 体だけ起こし、起きた M がロック獲得・G 取得・`nmspinning` 減少後に次の M を起こす直列連鎖（5〜6 ホップ × 5〜7 µs ≈ **25〜35 µs**）が発生する。

## 進め方

[GC19](../_features/_completed/GC19-wake-an-idle-processor-after-handoff-and-yield.md) 完了後に同じファイル（`src/runtime/tzroutine.c`）を触る前提で以下を実装する。

1. **`tzr_scope` と `tzr_scope_child[<= 32]` のスタック一括確保**: `n <= 32` では呼び出しスタック（超過時のみ 1 回の連続ヒープ確保）に配置し、16〜18 回の `malloc`/`free` とクロススレッド解放をゼロにする。
2. **バッチ G 確保・一括投入（`tzr_spawn_batch`）**: `tsuzuri_tz_scope_run` および `tsuzuri_tz_parallel`（`tzroutine.c:3844-3860`）で、`k` 個の G を `gfree_lock` 1 回・`tzr_sched.lock` 1 回で一括確保・一括投入する。
3. **並列起床（`tzr_wakep_n(need)`）**: `need` 個の仕事を投入した際、最大 `min(need, idle_p)` 個の休眠 P/M を 1 度のロック区間で取り出し、`tzr_note_wake` を一斉に発行して直列起床連鎖を解消する。
4. **呼び出しスレッドのインライン実行**: `tsuzuri_tz_scope_run` のチャンク 0（トラップ捕捉・`scope` 記録と整合させた範囲）を呼び出しスレッドで直接実行し、他ワーカー完了待ちが必要な場合のみ残りの期間だけ待機する。

## 受け入れ条件

- [ ] `cpp/task_parallel` で `tsuzuri_tz_scope_run` の `malloc`/`free` が 0 回（`n <= 32`）になり、Blood（`0.2506 ms`）との 40.5 µs 差が大幅に短縮される。
- [ ] `n = 0, 1, 16, 32, 33`、子タスク内トラップ伝播、ネスト `Routine.scope`、デッドロック検出が `tests/tzroutine.rs`・`tests/parallel.rs`（TSan・ASan 含む）で全件通過する。
- [ ] `sh scripts/check-runtime-includes.sh` が通過し、`tests/platforms.mjs` 契約を保つ。
