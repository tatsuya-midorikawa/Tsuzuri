# PR11: `Net` ランタイム同期 I/O のロックフリー参照と期限時計の遅延取得

| 項目 | 内容 |
| --- | --- |
| ID | PR11 |
| 分類 | 実行速度（ネットワーク同期 I/O・RTT 当たり固定オーバーヘッド削減） |
| 優先度 | P2（リクエスト／レスポンス型プロトコルや DB・RPC クライアントの逐次 RTT レイテンシを改善する） |
| 規模 | M |
| 依存 | [E09](../../_features/_completed/E09-network.md), ([TZ08](../../_features/_completed/TZ08-blocking-calls-netpoller.md)) |
| 後続 | – |
| 関連 | [E22](../../_features/_completed/E22-net-buffer-io-and-nodelay.md), [E23](../../_features/_completed/E23-net-vectored-write-and-unix-sockets.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-redis` を参考にした Redis 実装と `redis-rs` 1.6.0・`hiredis` の比較検証から起票） |
| 承認 | 不要（公開 API・エラーコード・TZ08 並行クローズ安全性を変えないランタイム内部最適化） |
| 改善する劣位 | 毎回の `Net.read`／`Net.write` でソケット表の排他ロック取得・解放と即完了経路での `clock_gettime` が走り、逐次ワークロードで `redis-rs`／`hiredis` 比 1〜2%（約 0.8〜1.2 µs/RTT）の固定差が生じる |
| 主な影響ファイル | `src/runtime/net.c`, `tests/net_api.rs`, `tests/net.mjs`, `docs/architecture/05-llvm-wasm-and-abi.md`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | ループバック TCP の逐次往復（PING/PONG・小ペイロード echo）のレイテンシと CPU 時間（macOS / Linux / Windows） |

## 目的

`src/runtime/net.c` のストリーム／データグラム送受信ホットパスから、通常の非競合・即完了時に不要な大域ミューテックス獲得および単調時計取得を除き、TZ08 の世代検査と並行クローズ安全性を完全に保ったまま I/O 呼び出し当たりの固定オーバーヘッドを最小化する。

## 現状

- `roc-redis` 準拠のライブ Redis 7.4.2 ベンチマーク（macOS M1 Max、15 サンプル中央値）において、パイプライン処理では Tsuzuri が `redis-rs` を +3〜+11% 上回った一方、逐次 5 ワークロードすべてで一貫して `redis-rs`／`hiredis` より 1〜2%（約 0.8〜1.2 µs/RTT）遅かった（Linux ループバックのような ~15 µs RTT 環境では相対差がさらに拡大しうる）。
- `src/runtime/net.c` を確認すると、1 回の `Net.write`＋`Net.read` ごとに次の固定費が発生している：
  1. `tz_net_find` が毎回プロセス全体で 1 つの `tz_net_table_lock`（`pthread_mutex` / `SRWLOCK`）をロック・アンロックしている（複数 tzroutine が別ソケットで通信するとキャッシュライン競合も起きる）。
  2. `timeout = Maybe.Some ms` を渡すと、`send` や到着済み `recv` が 1 回目のシステムコールで即座に完了する場合でも、入口の `tz_net_deadline(timeout)` が必ず `tz_net_now()`（`clock_gettime` / `QueryPerformanceCounter`）を呼び、さらに `EWOULDBLOCK` で `tz_net_wait` へ入ると直後にもう一度 `tz_net_now()` を呼んでいる。

## 仕様（案）

- **公開仕様・エラー契約の不変性**: `std/Net.tz` の型・戻り値・タイムアウト粒度・クローズ済みハンドルに対する `InvalidInput`（`EBADF` 相当）・TZ08 の並行クローズ起床契約を一切変えない。
- **期限時計の遅延計算**:
  - `tsuzuri_net_read`・`tsuzuri_net_write`・`tsuzuri_net_accept`・`tsuzuri_net_open` では、最初の非ブロッキング `recv`／`send`／`accept`／`connect` を試行する前には `tz_net_now()` を呼ばない。
  - `TZ_NET_WOULD_BLOCK`（または部分送信後の待機）に到達して初めて `deadline = tz_net_deadline(timeout)` を計算し、その計算時の時刻をそのまま初回 `tz_net_wait` の残り時間算出にも再利用して二重の時計取得をなくす。
- **ソケット表のロックフリー読み取り**:
  - `tz_net_sockets` を再配置で移動しない固定サイズチャンク配列（例: 64〜256 スロット単位のセグメント表）に変更し、スロット内の `generation`・`kind`・`descriptor` を atomic に読み取れる構造にする。
  - 登録（`tz_net_register`）と解放（`tz_net_forget`）のみミューテックスを取り、`tz_net_find` は atomic load（acquire）だけで世代・種別・記述子を検証できるようにする。TZ08 の `tz_net_still_open` とクローズ順序の不変条件（解放後の再利用・記述子誤認防止）を厳密に維持する。

## 設計

1. `src/runtime/net.c` の期限計算ヘルパーを遅延初期化構造（未計算センチネル＋初回待機時確定）に整理する。
2. ソケット表をチャンク分割＋atomic 世代検査へ変更し、TSan（ThreadSanitizer）下で並列 `open`/`read`/`write`/`close` ストレステストを通す。
3. `sh scripts/check-runtime-includes.sh` と全 5 ホストの対象ビルドを確認する。

## テスト計画

- 既存の `tests/net_api.rs`・`tests/net.mjs`・`tests/net_wasm.mjs`・tzroutine 並行クローズテストが全件通ることを確認する。
- TSan 有効環境で、多数スレッド／tzroutine からの同時 `connect`/`read`/`write`/`close`（別スレッドからのクローズ競合を含む）にデータ競合や誤ハンドル参照がないことを検証する。
- ループバック TCP の逐次往復ベンチマーク（`Some 5000` タイムアウト付き）で変更前後のシステムコール回数と中央値レイテンシを計測する。

## 受け入れ条件

- [x] 即完了する `Net.read`／`Net.write`（タイムアウト指定あり）で時計取得システムコールが 0 回になる。
- [x] `tz_net_find` が大域ミューテックスを取らずに世代・種別を検証でき、TSan でデータ競合が報告されない。
- [x] 既存の `Net`・`tzroutine` 全テスト（5 ホスト＋WASM）が通過し、エラー分類・並行クローズの意味論が維持される。

## 対象外

- ソケットの `O_NONBLOCK` 方針自体の変更（TZ08 ネットポーラーおよびタイムアウト制御の前提のため維持）。
- 新規公開 API の追加（[E22](../../_features/_completed/E22-net-buffer-io-and-nodelay.md)・[E23](../../_features/_completed/E23-net-vectored-write-and-unix-sockets.md) で扱う）。

## 実装と検証（2026-12-07）

- **ロックフリーなチャンク分割ソケット表（`src/runtime/net.c`）**:
  - `realloc` によりアドレスが移動していた単一配列 `tz_net_sockets` を、256 スロット固定長の非移動チャンク配列（先頭チャンク `tz_net_chunk0` は静的 BSS 配置で 256 同時接続までヒープ確保 0 回、以降のチャンクは `tz_net_table_lock` 下で確保し `memory_order_release` で `tz_net_chunks` に公開）へ置換した。
  - 各スロットは `_Atomic uintptr_t descriptor` と `_Atomic uint64_t state`（`(generation << 32) | (family << 8) | kind`、クローズ時は `0`）を保持する。登録時は `descriptor` に続き `state` を release ストアし、解放時は `state` を `0` へ release ストアする。`tz_net_find` および `tz_net_still_open` は `tz_net_table_lock` を獲得せず、`state` の acquire ロード → `descriptor` の acquire ロード → `state` の再 acquire ロード一致検証により、並行クローズ後のスロット再利用や記述子誤認を防ぎつつ完全にデータ競合なしで検証する。
- **期限時計の遅延取得（`struct tz_net_timer`）**:
  - `tsuzuri_net_read`・`tsuzuri_net_write`・`tsuzuri_net_accept`・`tsuzuri_net_open` で初回システムコール前の `tz_net_now()` 呼び出しを廃止し、`TZ_NET_WOULD_BLOCK`／`TZ_NET_CONNECT_PENDING` で `tz_net_wait` に入った初回のみ `tz_net_now()` を 1 回取得して `deadline` 確定と初回残り待機時間の算出に共用するよう変更した（`timeout == 0` の即時試行および負値タイムアウトの意味論は完全維持）。
- **計測結果**（Windows NT 10.0.26300.0 x64、AMD Ryzen AI 7 PRO 350 8C/16T、Clang `-O3`、`timeout = 5000 ms` 指定、同一プロセス交互実行 15 サンプル中央値）:
  - 時計取得・排他ロック回数（`tests/net.mjs` 計装ハーネスで決定論的に検証）: 即完了する `tsuzuri_net_write`＋`tsuzuri_net_read` 1 往復（クライアント＋サーバー計 4 呼び出し）あたり、`tz_net_now()` 呼び出し **4 回 → 0 回**、`tz_net_table_lock` 獲得 **4 回 → 0 回**。
  - 1 スレッド即完了 `write`＋`read` ペア（250×32 = 8,000 ペア/サンプル、15 サンプル中央値）: **7,426 ns/pair → 7,228 ns/pair**（**-198 ns / -2.67%**；高負荷時再計測では **13,156 ns → 12,626 ns**、**-530 ns / -4.03%**）。
  - ループバック TCP 逐次 4 バイト `PING`／`PONG` 往復 RTT（1,000 RTT/サンプル、15 サンプル中央値）: **28,117 ns/RTT → 27,669 ns/RTT**（**-448 ns / -1.59%**；高負荷時再計測では **47,568 ns → 43,524 ns**、**-4,044 ns / -8.50%**）。
- **テスト検証**:
  - `tests/net_api.rs`（280 個の同時ソケットによる複数チャンク跨ぎ送受信・解放後 `EBADF`・0／負値／短時間タイムアウト・並行 `tzroutine` 読み書きと並行 `Net.close` 起床）および `tests/net.mjs`（`portable` 複数チャンク検証＋`runtime` 計装ハーネスによる時計 0 回／ロック 0 回検証・マルチスレッド並列チャーン）を追加し、`sh scripts/check-runtime-includes.sh`・`suite_stdlib` 全件・`tests/net.mjs` の通過を確認した。
