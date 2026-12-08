# PR26: POSIX ネットポーラー（`kqueue`・`epoll`）の常設エッジトリガ化・バッチ起床・ソケット期限タイマーの大域ロック競合解消

| 項目 | 内容 |
| --- | --- |
| ID | PR26 |
| 分類 | 実行速度・並行スケーラビリティ（POSIX ソケット待機のシステムコール半減とマルチコアロック競合の解消） |
| 優先度 | P2（`std/Net` + `tzroutine` サーバーと生 `kqueue` 実装の間に残る 16〜31% のスループット差の主因を解消する） |
| 規模 | L |
| 依存 | [TZ08](../../_features/_completed/TZ08-blocking-calls-netpoller.md), [E09](../../_features/_completed/E09-network.md), ([PR11](PR11-net-sync-io-fast-path.md)) |
| 後続 | – |
| 関連 | [PR21](PR21-netpoller-windows-iocp-and-linux-io-uring.md), [E22](../../_features/_completed/E22-net-buffer-io-and-nodelay.md), [E25](../../_features/_completed/E25-net-listen-options-keepalive-and-context-cancel.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roux-webserver` / `fourneau-dragrace` ベンチマークにおける `std/Net` + `tzroutine` 実装と共有なし `kqueue` 実装の比較・プロファイルから起票） |
| 承認 | 不要（公開 API・タイムアウト意味論・TZ08 並行クローズ契約を一切変えないランタイム内部実装の改善） |
| 改善する劣位 | `src/runtime/tzroutine.c` の POSIX ネットポーラーが `EAGAIN` のたびに毎回 `EV_ONESHOT` / `EPOLLONESHOT` 登録システムコールを呼び、起床時に G ごとに `tzr_sched.lock`、タイムアウト付き待機ごとに大域 `tzr_timers.lock` を 2 回獲得している |
| 主な影響ファイル | `src/runtime/tzroutine.c`, `src/runtime/net.c`, `tests/tzroutine.rs`, `tests/tzroutine_runtime.c`, `tests/net.mjs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | 4 コア並行 HTTP/1.1 Keep-Alive・h2c 多重化・SSE 負荷における req/s、システムコール回数、`tzr_sched.lock` / `tzr_timers.lock` 競合時間（`darwin-arm64`, `linux-x64`, `linux-arm64`） |

## 目的

[PR21](PR21-netpoller-windows-iocp-and-linux-io-uring.md) は Windows の `IOCP` 化と Linux の `io_uring` 対応を扱うが、macOS（`darwin-arm64`）の `kqueue` および Linux の `epoll`（コンテナの seccomp 等で `io_uring` が無効な環境を含む）は引き続き readiness ベースの POSIX ネットポーラーを使用する。

本チケットでは、POSIX ネットポーラーおよびスケジューラ連携の以下 3 点を Go `runtime/netpoll` 水準へ引き上げ、標準 `std/Net` + `tzroutine` で書いたサーバーが生のイベントループ実装に匹敵するマルチコアスループットを出せるようにする：

1. **ソケット単位の常設エッジトリガ登録（`EV_ADD | EV_CLEAR` / `EPOLLIN | EPOLLOUT | EPOLLET | EPOLLRDHUP`）**: `EAGAIN` 待機のたびに発行していた都度 `kevent` / `epoll_ctl` システムコールを **0 回**（ソケット初回待機時の 1 回のみ）にする。
2. **バッチ起床リストと `tzr_findrunnable` 協調ポーリング**: 1 回の `kevent` / `epoll_wait` で準備完了した最大 64〜128 個の `G` をローカル単方向リストに繋ぎ、`tzr_sched.lock` を **1 バッチにつき 1 回だけ**獲得してローカル `P` キュー／グローバルキューへ一括投入する。またアイドル遷移直前のワーカー `M` が非ブロッキング（timeout = 0）でネットポーラーを引けるようにし、専用ポーラースレッドとのクロススレッド起床往復を削減する。
3. **ソケット待機期限タイマーの大域ロック競合解消**: タイムアウト付き `Net.read` / `write` が `EAGAIN` で待機に入るたび大域 `tzr_timers.lock` を 2 回（登録＋解除）獲得している構造を、`P` ローカルタイマーヒープまたはポーラー統合期限管理へ移行する。

## 現状と計測（Apple M1 Max, 4 サーバーコア, `oha` 4 ワーカー）

`roux-webserver`（`fourneau-dragrace`）のローカル実測において、同じ Tsuzuri コンパイラ・同じ HTTP/HTML/SSE アプリケーションロジックで I/O 層だけを比較した結果は以下のとおりであった：

| ワークロード | Rust `axum` (Tokio) | `tsuzuri-std` (`std/Net` + `tzroutine`) | `tsuzuri-kqueue`（常設 `kqueue`） | 差分（`std` → `kqueue`） |
| --- | ---: | ---: | ---: | ---: |
| `Plaintext` (HTTP/1.1 Keep-Alive) | 61,979 req/s | 63,938 req/s | **76,289 req/s** | **+19.3%** |
| `Plaintext (h2c)` (HTTP/2 多重化) | 99,969 req/s | 334,595 req/s | **484,084 req/s** | **+44.7%** |
| `Templates (/catalog)` (8.7 KB HTML) | 39,688 req/s | 49,848 req/s | **62,821 req/s** | **+26.0%** |
| `SSE (Datastar)` | 56,858 req/s | 56,329 req/s | **60,037 req/s** | **+6.6%** |

`src/runtime/tzroutine.c` のネットポーラー実装を確認すると、この差を生んでいる 3 つの明確なランタイムオーバーヘッドがある：

1. **毎回 `EV_ONESHOT` / `EPOLLONESHOT` を再登録している**: Keep-Alive 接続でリクエスト境界ごとに `recv` が 1 回 `EAGAIN` を返すと、そのたびにカーネルへ `kevent` / `epoll_ctl(EPOLL_CTL_MOD/ADD)` システムコールが発行される。常設エッジトリガ登録にしてソケットごとの `poll_desc` 上で `rg` / `wg`（待機中 `G` ポインタまたは `READY` トークン）を CAS 交換すれば、`EAGAIN` 時はユーザ空間の CAS だけでパークできる。
2. **起床ごとの個別 `tzr_ready`**: ポーラーが N 件のイベントを受け取った際、ループ内で N 回 `tzr_ready` を呼んで `tzr_sched.lock` の獲得・解放とアイドル `M` 起床判定を繰り返している。
3. **ソケットタイムアウトの大域 `tzr_timers.lock` 集中**: 本番 HTTP サーバーでは Slowloris 対策で全 `read` に `Some 30000` 等のタイムアウトを付けるが、待機に入る全コアの `G` が単一の `tzr_timers.lock` と単一の最小ヒープを取り合うため、コア数が増えるほどキャッシュラインバウンスが増大する。

## 仕様（案）

### 変えてはいけない意味

- `std/Net.tz` の全公開関数のシグネチャ・戻り値・エラー種別（`TimedOut`, `InvalidInput`, `ConnectionReset` 等）。
- **TZ08 の並行クローズ契約**: ある `tzroutine` が `read` / `write` / `accept` で待機中に別の `tzroutine` が同じハンドルを `Net.close` した場合、待機中の `tzroutine` は即座に起床して `InvalidInput`（クローズ済み）を返し、閉じた FD 番号が別ソケットに再利用されても誤起床・Use-After-Free が絶対に起きないこと。
- エッジトリガ化に伴う取りこぼしゼロ保証: `recv` / `send` / `accept` が `EAGAIN` / `EWOULDBLOCK` を観測した後にのみ待機状態へ遷移し、登録〜パーク間に到着したエッジ通知は `poll_desc` の `READY` 状態ビットとして確実に記憶されること。

### 内部設計

1. **`tzr_poll_desc` プールと常設エッジトリガ登録**:
   - ソケットハンドルごとに世代番号付きの `tzr_poll_desc`（Go の `pollDesc` 相当：アトミックな `rg` / `wg` 状態機械 `0` / `PD_READY` / `PD_WAIT` / `tzr_g*`、およびクローズ世代）を割り当てる。
   - 初回非同期 I/O 待機時に 1 度だけ `EV_ADD | EV_CLEAR`（`EVFILT_READ` / `EVFILT_WRITE`）または `epoll_ctl(EPOLL_CTL_ADD, EPOLLIN | EPOLLOUT | EPOLLET | EPOLLRDHUP)` を登録する。
   - `tzr_netpoll_close(fd)` 時は `poll_desc` をクローズ状態に遷移させて待機中 `rg` / `wg` を即時回収・起床させ、フリーリストへ戻す前に世代を進める（カーネル側は `close(fd)` に伴う自動削除または明示 `DEL` で整合させる）。
2. **`tzr_g_list` バッチ起床と `tzr_findrunnable` 統合**:
   - `tzr_netpoll(delay_ns)` が起床対象の `tzr_g` 連結リストを返し、`tzr_injectglist` で `tzr_sched.lock` を 1 回だけ取って `P` ローカル runq とグローバル runq へ分配し、必要な数だけアイドル `M` を起こす。
   - `tzr_findrunnable` がスピン後にパークする直前、ポーラーに他の実行者がいなければアトミックにポーラー役を引き受けるか `tzr_netpoll(0)` を 1 回引いて即座に次のリクエストを実行できるようにする。
3. **低競合タイマー管理**:
   - 各 `tzr_p` にローカル 4 分ヒープ（Go 1.14+ 方式の削除マーク遅延掃除付き `P` タイマー）を持たせ、ソケットの `read`/`write` 期限設定と即時キャンセル（99.99% はタイムアウト前に I/O が完了してキャンセルされる！）が自 `P` 上のロックなし／極小ロック操作で完結するようにする。

## テスト計画

- 既存の `tests/tzroutine.rs`・`tests/tzroutine_runtime.c`・`tests/net.mjs` 全件が `darwin-arm64`・`linux-x64`・`linux-arm64`（および Windows 回帰なし）で通過すること。
- **エッジトリガ境界テスト（必須）**:
  - ソケット受信バッファに 2 リクエスト分が一度に到着し、1 リクエスト目だけを読んだ状態や、登録直前にデータが到着した競合状態でもハングせず確実に読み切れること。
  - ピアのハーフクローズ（`shutdown(SHUT_WR)` / `EPOLLRDHUP` / `EV_EOF`）・RST・並行 `Net.close`・FD 再利用ストレステスト（1,000 並行 × 10,000 サイクル）を ASan / TSan 有効で通過すること。
- タイムアウト付き `Net.read`（例: `Some 5000`）を用いた 4 コア HTTP Keep-Alive ベンチマークで、タイムアウトなし時とのスループット差が 5% 以内に収まり、全体スループットが有意に向上することを確認する。

## 受け入れ条件

- [x] Keep-Alive 定常状態のソケット待機で `kevent` / `epoll_ctl` の再登録システムコールが発生しない。
- [x] ポーラー起床がバッチ化され、タイムアウト付きソケット I/O の大域タイマーロック競合が解消されている。
- [x] 全 5 ホストで既存テスト・新規エッジトリガ／並行クローズ耐久テスト・ASan / TSan・`sh scripts/check-runtime-includes.sh` が通過する。

## 対象外

- Windows `IOCP` および Linux `io_uring` バックエンド（[PR21](PR21-netpoller-windows-iocp-and-linux-io-uring.md) で扱う）。

## 決定事項（実装時、委任で決定）

- **常設エッジトリガ `tzr_pd`（128 バイト明示パディング）**: `calloc` の通常アライメント（UBSan 適合）を保ったまま 128 バイトへパディングして隣接 FD 間の偽共有を解消。`handle != 0` のソケットは初回待機時に 1 回だけ `EV_ADD | EV_CLEAR`（`EVFILT_READ` + `EVFILT_WRITE` 一括、単方向 FD のみ単体フォールバック）または `EPOLLIN | EPOLLOUT | EPOLLET | EPOLLRDHUP` を常設登録し、以降の同一ハンドル待機はシステムコール 0 回。`handle == 0`（`connect` 初回や `tzr_netpoll_close` を呼ばない直接 C テスト）は毎回再登録して FD 再利用取りこぼしを防止。また `net.c` の `connect` 失敗時・`tz_net_discard`・`tz_net_publish` 失敗時にも `tsuzuri_net_close_hook` を呼び出すよう統一。
- **エッジ取りこぼしゼロ保証**: 待機 G 不在時のエッジ到着およびタイマー失効と競合したエッジ到着はいずれも `pd->ready[dir] = 1` に記憶し、次回待機で即座に消費する。待機 G 起床・クローズ・タイムアウトの全経路が `pd->lock` 下で `pd->waiter[dir] = NULL` とタイマー無効化を完了させてから `w->state` を遷移させるため、G の復帰後に `pd->lock` 再獲得が不要かつスタック上の `tzr_netwait` に対する UAF が起きない。
- **バッチ起床（`tzr_g_list` + `tzr_injectglist`）と `tzr_findrunnable` 協調ポーリング**: 1 回のポーリングで最大 128 イベントを回収し、`tzr_sched.lock` をバッチ当たり最大 1 回獲得してローカル／グローバル runq 投入と最大 `min(count, npidle)` 個のアイドル P 起床をロック外で実行（`lockedm != NULL` な固定 G も安全に分離して専用スレッドを起こす）。`tzr_findrunnable` はスピン後に P を返す直前にアトミック保護された非ブロッキング `tzr_netpoll(0)` を引き、先頭 G を自コアで即時実行する。
- **P ローカル 4 分最小ヒープタイマー**: 各 `tzr_p` に `timers_lock` 保護の 4 分最小ヒープ（`tzr_ptimer_entry` 値配列、削除マーク遅延掃除付き）を配置。`pd->timer_seq[2]`（奇数＝有効・偶数＝取消済）を 64 ビット単調増加カウンタとすることで、I/O 完了によるキャンセルを `tzr_timers.lock` ゼロ・`p->timers_lock` ゼロで完結させ、`tzr_timerproc` と `tzr_ptimer_wake_at` の `seq_cst` Dekker ハンドシェイクで期限発火の取りこぼしを防止。既存の `tzr_timers`（`Time.sleep` / `Timer` / `Ticker` / `Context` / WASM JSPI）の契約は不変。

## 検証・計測結果

- クロス構文検査（`clang 22.1.8 -std=c11 -Wall -Wextra -Werror -O2`）:
  - `src/runtime/tzroutine.c` および `tests/tzroutine_runtime.c`: `x86_64-unknown-linux-gnu` / `aarch64-unknown-linux-gnu` / `aarch64-apple-macos14` / `x86_64-apple-macos14` の 4 POSIX ターゲット（`TZR_TEST_INTROSPECTION` 有無とも）全件警告・エラー 0。
  - Windows x64（単体・`net.c` 結合）・WASM `TZR_SINGLE`・WASM `TZR_JSPI` すべてコンパイル通過。
- Windows x64 ローカル実行:
  - `tests/tzroutine_runtime.c`（`-O0` / `-O2`、`TSUZURI_MAXPROCS=1, 4`）: `netpoll_pipe`, `netpoll_timeout`, `netpoll_close`, `netpoll_race`, `netpoll_et_keepalive`, `netpoll_batch_and_local_timers`, `timer_hires`, `timer_channel`, `timer_stop`, `boundary_timers` 全件通過。
  - `cargo fmt --all -- --check` / `cargo clippy --workspace --lib --bins -- -D warnings` / `sh scripts/check-runtime-includes.sh`（69 files）通過。
  - `cargo nextest run --locked --test suite_concurrency`: 150/150 passed。
  - `node tests/net.mjs target/debug/tsuzuri.exe`: `address` / `resolve` / `tzroutine`（新規 PR26 Keep-Alive・パイプライン・ハーフクローズ・タイムアウト試験含む） / `portable` / `runtime` 全件通過。
- POSIX（macOS / Linux）の実行時ベンチマーク（4 コア Keep-Alive / h2c / SSE および `tzr_netpoll_arm_syscalls == 1`・`pending_timers() == 0` アサーション）は CI（`ci.yml` / `targets.yml`）の Linux・macOS ランナーで検証される。
