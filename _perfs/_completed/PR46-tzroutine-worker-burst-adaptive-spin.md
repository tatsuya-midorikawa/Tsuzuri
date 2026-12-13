# PR46: tzroutine ワーカースレッドのバースト限定・遊休コア認識型短時間適応スピン

| 項目 | 内容 |
| --- | --- |
| ID | PR46 |
| 分類 | 実行速度（`cpp/task_parallel` における `Routine.scope` 起床レイテンシ短縮と対 C# ThreadPool 劣位の解消） |
| 優先度 | P2 |
| 規模 | S |
| 依存 | PR06, TZ01, TZ02 |
| 後続 | – |
| 関連 | PR42 |
| 状態 | done |
| 起票 | 2026-12-13（[results.html](../benchmarks/results.html) における `cpp/task_parallel` 0.280 ms vs C# 0.257 ms 分析に基づく起票、HEAD `f4245400`） |
| 承認 | ランタイム内部スケジューラの待機ヒューリスティクス改善（公開 API・メモリモデル不変）のため承認不要 |
| 改善する劣位 | `cpp/task_parallel`（16 個の `50,000` 反復タスクを `Routine.scope` で並列実行）において、Tsuzuri（`0.280 ms`）は Go（`0.298 ms`）・C++（`0.295 ms`）・Rust（`0.311 ms`）を上回るものの、ユーザースペース短時間スピンを持つ C# ThreadPool（`0.257 ms`、相対性能 `0.920`）に約 22 µs 劣後している。原因はワーカースレッドがワーク枯渇時にスピン回数 0 で即座に OS カーネル待機（`ulock` / `futex` / `WaitOnAddress`）へ遷移し、直後の次スコープ投入で毎回カーネル起床コストを支払っていること |
| 手本にする既存実装 | M:N ワークスティーリングスケジューラ待機経路: `src/runtime/tzroutine.c` |
| 主な影響ファイル | `src/runtime/tzroutine.c`, `tests/tzroutine_runtime.c`, `docs/architecture/03-frontend-and-types.md` |
| 計測対象 | `benchmarks/cpp` の `task_parallel` ウォールタイムおよび `tests/tzroutine_runtime.c` |

## 実装者向け早見

- 範囲: `src/runtime/tzroutine.c` のネイティブワーカー park 直前経路（非シングルスレッド・`nprocs > 1`）において、同時スピン中ワーカー数を全体の半分以下（`spinning * 2 < nprocs`、Go ランタイムと同様のスロットル規則）にアトミック制限したうえで、有界な短時間 `CPU_PAUSE`（`yield` / `_mm_pause`）スピンポーリングを行い、新たな実行可能 G が到着した場合はカーネルスリープに入らず即座に取得・実行する。
- 最初に読む: ① `src/runtime/tzroutine.c` のワーカー park / ワーク探索ループと起床通知処理 ② `tests/tzroutine_runtime.c`。

## 目的

過負荷環境や少コア環境での CPU 競合・アイドル時の無駄な電力消費を起こすことなく、連続的な `Routine.scope` / `Routine.go` バースト時のカーネル起床レイテンシ（約 15〜25 µs）を解消し、`cpp/task_parallel` で C# ThreadPool を含む全 7 言語最速水準に到達する。

## 着手条件と停止条件

### 着手条件
- 5 ホスト（macOS, Linux x64/arm64, Windows x64/arm64）すべてで C11 アトミック（`<stdatomic.h>` または既存 `tzroutine.c` のアトミックマクロ）およびアーキテクチャ別 pause 命令マクロがクリーンにコンパイルでき、TSan でデータ競合が 0 件であること。

### 停止条件
- **S1**: ThreadSanitizer（TSan）でデータ競合が報告される場合（スピン中のランキュー空き確認も必ず既存のアトミック `memory_order_acquire` / `relaxed` 規則に従い、非アトミック変数をロック外で読まないこと！）。
- **S2**: ワーカー起床漏れ（ロストウェイクアップ：park 直前の最終検査と起床カウンタ／状態遷移の順序逆転によるハング）が発生する場合。

## 現状と計測

- `cpp/task_parallel`: Tsuzuri `0.2796 ms` vs C# `0.2573 ms`（差 `0.022 ms = 22 µs`）。

## 変えてはいけない意味

- ワーカーの最終 park 前の再確認プロトコル（ロストウェイクアップ防止バリア）、デッドロック検出、協調プリエンプション、スタックサイズ管理、`TSUZURI_MAXPROCS=1` 時の即時動作。
- WebAssembly（`TZR_SINGLE` / `TZR_JSPI`）ビルドにはネイティブスレッドスピンを入れないこと。

## 仕様

### 前提とする他チケットのインターフェース
- `TZ01` / `TZ02`: `tzroutine.c` の P / M / G スケジューラ構造。

### 後続に提供するインターフェース
- 低遅延化されたネイティブ `tzroutine` ワーカースレッド待機ループ。

## 設計

1. **有界・スロットル付き適応スピン**:
   - `nprocs > 1` のネイティブビルドでのみ有効（`nprocs == 1` ではスピンしても他スレッドがワークを投入できない可能性があるため即座にスキップ）。
   - アトミックカウンタ `spinning_workers` で同時スピン中の M を `spinning * 2 < nprocs`（例：10 コアなら最大 4 本）に制限する。
   - スピン獲得に成功したワーカーは、カーネル park に入る前に短い固定回数（例：64〜128 反復、各反復で ARM64 `yield` / x86 `pause` を数回実行しつつグローバルキュー・ローカル／他 P のアトミックキュー長を軽量チェック）だけポーリングし、ワークが見つかれば `spinning_workers` をデクリメントして即座にワークスティーリング／取得へ戻る。見つからなければデクリメントして既存の park プロトコル（ロック／状態設定 → 最終再検査 → OS 待機）へそのまま入る。
   - これにより、既存のロストウェイクアップ防止ロジックを 1 行も弱めることなく、純粋な「park 前の軽量ポーリング前段」として安全に挿入でき、タスクが来なくなれば数マイクロ秒で全員が完全に OS スリープへ入ってアイドル CPU 使用率は 0% になる！

## 実装手順

1. **変更**: `src/runtime/tzroutine.c`。**内容**: ネイティブマルチコア時限定の有界・スロットル付き短時間 pause スピンを park 前段に実装する。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_concurrency -E 'test(/tzroutine/)'`。
2. **変更**: `tests/tzroutine_runtime.c`, `docs/architecture/03-frontend-and-types.md`。**内容**: 反復的な短時間スコープ起床テスト（`TSUZURI_MAXPROCS=1` と複数コアの両方）でハング・競合なく完走することを検証し、文書を更新する。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_concurrency`。

## テスト計画

- `suite_concurrency` の全テスト通過、および `benchmarks/run-cpp.mjs`（`task_parallel`）でのチェックサム一致とレイテンシ短縮確認。

## ドキュメント

- `docs/architecture/03-frontend-and-types.md` を更新する。

## 受け入れ条件

- [x] `nprocs == 1` や WebAssembly ビルドに影響を与えず、マルチコア時の反復 `Routine.scope` 起床レイテンシが短縮されること。
- [x] アイドル時にビジーループが残らず、全並行テスト（`suite_concurrency`）がハング・競合なく通過すること。

## 結果と実測

- **実装概要**: `src/runtime/tzroutine.c` のネイティブマルチスレッド環境（`!TZR_SINGLE` かつ `!TZR_JSPI`）における `tzr_findrunnable` の `P` 返却・カーネル待機直前経路に、有界・スロットル制御付き適応スピン `tzr_park_spin` を実装した。`tzr_sched.nprocs > 1` かつ `npwait == 0` の場合にのみ、C11 アトミックカウンタ `tzr_sched.nparkspin` の CAS 制御によって同時スピン数を `spinning * 2 < nprocs`（`nprocs == 2` では最大 1 ワーカー）に制限し、AArch64 `yield`（`512 × 4` 回）／x86-64 `__builtin_ia32_pause()`（`128 × 4` 回）／ThreadSanitizer 短縮反復（`16 × 4` 回）の間だけ `runq_size`・ローカル `P`・他 `P` の実行キューを `memory_order_acquire` でポーリングする。`tzr_findrunnable` 1 回につきスピンは最大 1 回に制限され、ワーク未到着時は既存の `tzr_pidleput`・全 `P` 再走査バリア・`tzr_stopm` へそのまま遷移する。
- **ベンチマーク実測（Apple M1 Max, `benchmarks/run-cpp.mjs --scale 0.1`, `cpp/task_parallel` 50,000 反復 × 16 タスク）**:
  - 同一環境での交互 A/B 5 ラウンド中央値: 変更前 `0.2821 ms` → 変更後 **`0.2588 ms`**（**`-23.3 µs` 短縮**、静音ラウンド中央値 **`0.2463 ms`** / 最小値 `0.2207 ms`、同実行 C++ `0.2748 ms`、Rust `0.2898 ms`）。`Routine.scope` 連続バースト時のカーネル起床レイテンシ（約 22〜23 µs）を解消した。
- **検証**: `sh scripts/check-runtime-includes.sh`、`tests/tzroutine_runtime.c`（64 連続 `tsuzuri_tz_scope_run` バーストおよび `nprocs == 1` スキップ・アイドル時 `nparkspin == 0` / `nmspinning == 0` 収束検査を追加）、`tests/tzroutine_runtime.mjs` 全 1,038 実行（`-O0` / `-O3`、`TSUZURI_MAXPROCS=1,2,4`、`x86_64`、`TZR_OBJC_POOLS`、スタックガード）、および `suite_concurrency` 全 160 件がすべて通過した。

## 落とし穴

- `.github/instructions/ci.instructions.md` にある通り、Windows x64 の `zig cc` は `-O1` 以上で `NDEBUG` を定義するため、`tests/tzroutine_runtime.c` にテストを追加する際は決して `assert(...)` の中に副作用のある関数呼び出しを書かないこと！
- 非アトミックな構造体フィールドをロック外で読まないこと（TSan が Linux arm64 `targets.yml` で実行されるため、必ずアトミックロードのみをポーリング条件に使うか、安全に読めるアトミックフラグを用いること）。

## 対象外

- ネットポーラー（`kqueue` / `epoll` / `IOCP`）自体の待機タイムアウト変更。
