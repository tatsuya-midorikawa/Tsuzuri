# PM13: コールグラフ静的スタック上限解析に基づく `tzroutine` のサイズクラス別小スタック割当（C10K〜C100K 省メモリ化）

| 項目 | 内容 |
| --- | --- |
| ID | PM13 |
| 分類 | メモリ（多数の並行 `tzroutine` 接続保持時の仮想／物理メモリ消費を 1/16〜1/32 に削減） |
| 優先度 | P2（Go の「2 KiB 動的スタック拡張」の省メモリ性と C/Rust の「ゼロ実行時スタック分割検査・C ABI 直結」の速度を両立する） |
| 規模 | L |
| 依存 | [TZ01](../../_features/_completed/TZ01-tzroutine-runtime.md), [TZ02](../../_features/_completed/TZ02-tzroutine-spawn.md), [PM09](PM09-stack-and-tail-calls.md) |
| 後続 | – |
| 関連 | [TZ08](../../_features/_completed/TZ08-blocking-calls-netpoller.md), [TZ10](../../_features/_completed/TZ10-preemption.md), [TZ16](../../_features/_completed/TZ16-runtime-test-flakes.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roux-webserver` の `Churn`・SSE 多接続保持における Go 2 KiB goroutine スタックと Tsuzuri 1 MiB `tzroutine` スタックの比較から起票） |
| 承認 | 要確認（スタックサイズクラス段階と `extern` 呼び出しを含むが `tzr_blocking` で `g0` / OS スレッドスタックへ切り替わる経路の扱い） |
| 改善する劣位 | 現行の `src/runtime/tzroutine.c` はすべての `tzroutine` に一律 **1 MiB（＋128 KiB ガード領域）** の固定スタックを割り当て、キャッシュ上限も 64 本までのため、10,000〜100,000 本の並行接続で数 GiB〜数十 GiB の仮想メモリと大量の `mmap`/`munmap` システムコールが発生する |
| 主な影響ファイル | `src/llvm.rs`, `src/driver.rs`, `src/runtime/tzroutine.c`, `src/runtime/tzroutine-windows.h`, `tests/tzroutine.rs`, `tests/tzroutine_runtime.c`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | 10,000 本の待機 `tzroutine` 生成・維持・破棄時の最大 RSS、仮想メモリ使用量、`Churn` ベンチマークでの `mmap`/`munmap` 回数と生成レイテンシ（全 5 ホスト） |

## 目的

Tsuzuri の `tzroutine` は C ABI と同一の連続ネイティブスタック上で直接走るため、Go のような全関数プロローグでのスタック残量検査・スタックコピー再配置コストが **ゼロ** であり、これが `Plaintext (h2c)` で Go の **7.1〜10.3 倍** のスループットを出せた大きな武器になっている。

一方で、現行実装はすべての `tzroutine` に一律 `TZR_DEFAULT_STACK = 1 MiB`（＋ガードページ）を割り当てている。しかし Tsuzuri は全モジュール単相化コンパイラであり、[PM09](PM09-stack-and-tail-calls.md) で既に LLVM の `.stack_sizes` セクション／フレームサイズ検査基盤を持っている。

本チケットでは、**`tzroutine { ... }` のエントリ関数から到達可能なコールグラフが非再帰（または有界）でありフレーム合計上限がコンパイル時に確定する場合、より小さいサイズクラス（例: 16 KiB または 64 KiB）のスタックプールから割り当てる** ことで、**実行時のプロローグ検査コスト 0 を維持したまま C10K〜C100K 並行接続のメモリ消費と `Churn` 時の `mmap`/`munmap` 負荷を劇的に削減**する。

## 現状

- `src/runtime/tzroutine.c` では：
  - 既定スタックサイズ `tzr_sched.stack_size` は 1 MiB（環境変数 `TSUZURI_TZROUTINE_STACK_KIB` でプロセス全体を一律変更することはできるが、深い再帰を行う 1 本のルーチンに合わせて全体を大きくせざるを得ない）。
  - スタック再利用キャッシュ（`tzr_stacks`）の上限が **64 本** に固定されているため、`Churn` ワークロードやバースト接続で同時 256〜4,096 接続が誕生・終了を繰り返すと、64 本を超えた分は毎回カーネルの `mmap` + `mprotect` + `munmap`（TLB シュートダウンを伴う重いシステムコール！）を直撃する。
  - 10,000 本のアイドル SSE / WebSocket 接続ルーチンを張ると、仮想アドレス空間を約 **11.25 GiB** 消費し、各ルーチンが 1 ページ（macOS arm64 では **16 KiB**！）触るだけでも 160 MiB 以上、Windows Fiber やカーネル VMA 管理構造体も含めるとさらに大きなオーバーヘッドになる。

## 仕様（案）

### 変えてはいけない意味

1. **スタック枯渇の安全性（ガードページ保護・TZ16 XState 保証）**:
   - 小サイズクラス（例: 16 KiB / 32 KiB / 64 KiB）であっても、必ず下端にハードウェアガード領域を設け、万一の超過時はメモリ破壊ではなく確実にスタック枯渇トラップ（`E2005`）として捕捉する。
   - **重要（TZ10 シグナルハンドラ・TZ16 Windows AMX XState 余裕）**: POSIX の非同期プリエンプション `SIGURG`（別シグナルスタック `sigaltstack` を使うか G スタックに乗るか）や OS 割り込み／例外ディスパッチ（Windows x64 の `CONTEXT` 最大約 12 KiB、TZ16）に必要な安全マージン（最低 +16 KiB〜32 KiB、または `tzr_fiber_guarantee` 加算）を必ず足したサイズクラスにする！
2. **保守的フォールバック（100% 安全側）**:
   - コールグラフ内に ① 再帰 SCC、② ターゲット不明の関数ポインタ／`dyn` 仮想呼び出し、③ G スタック上で直接実行される未知フレーム量の `extern` 呼び出し（注：TZ08 で別スレッド／システムスタックへ切り替わるか、G スタック上でそのまま C 関数を呼ぶかを正確に区別し、G スタック上で C 関数を呼ぶ場合は既定 1 MiB にフォールバック！）が 1 つでも含まれる `tzroutine` は、従来どおり既定の `tzr_sched.stack_size`（1 MiB）を使う。

### 設計

1. **ランタイムのサイズクラス別スタックプール（`src/runtime/tzroutine.c`）**:
   - 例として 3 クラス（Class 0: 32 KiB ユーザ領域、Class 1: 128 KiB ユーザ領域、Class 2: 既定 1 MiB、`TSUZURI_TZROUTINE_STACK_KIB` 指定時はオーバーライド規則を明記）を設ける。
   - 小スタッククラス（32 KiB 等）は 1 回の 2 MiB スラブ `mmap` から複数本を切り出すか、`P` ローカルキャッシュ＋大きめのグローバルキャッシュ上限を持たせることで、`Churn` 時の `mmap`/`munmap` と `mprotect` TLB シュートダウンを **0 回**（定常状態）にする！
   - `tsuzuri_tz_spawn_sized(entry, env, min_stack_bytes)`（既存 `tsuzuri_tz_spawn` は既定サイズへ委譲）を追加する。
2. **コンパイラ側の静的コールグラフ上限推計**:
   - Phase 1（MIR / 型付き IR 保守推計またはリンク前オブジェクト `.stack_sizes` 解析）: 非再帰・間接呼び出しなし・`extern` なし（純粋な Tsuzuri コードと既知の有界ランタイム組み込み `Net.*`・`Channel.*`・`Mutex.*`・`Time.*` のみ）の `tzroutine` について各関数のローカルフレーム上限を合算し、安全マージンを加えた要求バイト数を `tsuzuri_tz_spawn_sized` に渡す。

## テスト計画

- 10,000 本の並行 `tzroutine`（`Channel` 待機およびループバックソケット待機）を起動するテストで、クラッシュなく完走し、最大 RSS と仮想メモリ確保量が従来の 1 MiB 固定時より大幅に減少することを全 5 ホストで確認する。
- 再帰関数や間接関数呼び出し、`extern` C 関数（スタック上に 256 KiB 配列を取る C 関数！）を呼ぶ `tzroutine` が自動的に 1 MiB クラスへフォールバックし、スタック枯渇しないことを検証する（特に TZ16 の Windows x64 環境を含む）。
- `Churn` 型マイクロベンチマーク（100,000 回の短命 `tzroutine` 生成・合流）で `mmap`/`munmap` が定常 0 回になりスループットが向上することを確認する。

## 受け入れ条件

- [x] 有界なコールグラフを持つ `tzroutine`（典型的な `Net` 接続ハンドラやワーカー）に小サイズクラスのスタックが安全に割り当てられる。
- [x] 再帰・間接呼び出し・外部 C 呼び出しを含む `tzroutine` は 1 MiB クラスへ自動フォールバックし、TZ10（`SIGURG`）・TZ16（Windows XState）・ASan / TSan の全テストが 5 ホストで通過する。
- [x] スラブ／プール改善により短命 `tzroutine` 大量生成・破棄時の `mmap`/`munmap` 連発が解消されている。

## 対象外

- Go 方式の動的スタック再確保・ポインタ書き換え（C FFI ゼロコストと内部参照ポインタ不変性を壊すため導入しない）。

## 実装と検証（2026-12-08）

### 実装概要

1. **モジュール全体 IR による 100% 保守的コールグラフ・スタック上限解析（`src/llvm_tzroutine_stack.rs`, `src/llvm.rs`）**:
   - 特殊化・高階組み込みインライン展開・`Drop` ローワリング・`with_blocking_externs`・`with_preemption_checks` 完了後のネイティブ LLVM IR に対して `tzroutine_stack::with_sized_spawns` を実行する。
   - 各 `define` のプロローグ（256 B）・仮引数退避枠・`entry:` ブロックの静的 `alloca`・全 SSA 値定義の `-O0` 保守的スピル上限・最大呼び出し実引数領域を合算し、反復型 Tarjan 強連結成分分解（SCC）と循環検出付きメモ化探索で `@tz.tzroutine.start.*` からの最深スタック消費量を算出する。
   - `IO.pure`／`IO.map`（`IO.writeln`・`Net.read`・`Net.write`・`Net.close` 等）と直後の `IO.run` 対、およびゼロクリア済みムーブ元スロットに対する `@tz.closure.drop` を静的に解決する。`Net.read`（`src/runtime/net.c` の 64 KiB スタックバッファ `TZ_NET_STACK_READ`）には 70 KiB を計上して Class 1 へ誘導し、`Net.read_into`／`Net.write` 等のゼロコピー経路は Class 0 へ割り当てる。
   - 再帰 SCC、未解決の間接呼び出し（`Owned.call`・`dyn` ディスパッチ・関数ポインタ・インライン `asm`・`invoke`）、非エントリまたは動的要素数の `alloca`、監査済み有界ランタイム補助関数表外の外部シンボル（ユーザー `extern` C 関数・`Net.resolve`・`Process`・`Gpu`・`Routine.with_locked_thread`・`Domain.run` 等）に到達する `tzroutine` は従来どおり `@tsuzuri_tz_go`（既定 1 MiB）を維持する。有界な `tzroutine` には安全マージン `+32 KiB` を加算して `@tsuzuri_tz_spawn_sized(ptr, ptr, i64)` を出力する。
2. **3 段階のサイズクラスと 2 MiB スラブ／クラス別プール（`src/runtime/tzroutine.c`, `src/runtime/tzroutine-windows.h`, `src/runtime/tzroutine-jspi.h`）**:
   - 公開ランタイム ABI として `tsuzuri_tz_spawn_sized` および `tsuzuri_tz_spawn`（`tsuzuri_tz_go` と同様に `min_stack_bytes = 0` で既定クラスへ委譲）を追加した。
   - 実行時 OS ページサイズ（`tzr_page_size()`：macOS arm64 の 16 KiB や Linux arm64 の 64 KiB を含む）の整数倍に切り上げた 3 クラスを実装した：
     - **Class 0（小スタック）**: ユーザ領域 48 KiB（POSIX ガード 16 KiB、合計 64 KiB スロット；Windows Fiber は `48 KiB + 16 KiB + tzr_fiber_guarantee` を 64 KiB 粒度へ切り上げた 64 KiB 予約・初期コミット 8 KiB、Intel AMX XState 有効 VM では 128 KiB 予約）。
     - **Class 1（中スタック）**: ユーザ領域 128 KiB（POSIX ガード 16 KiB、合計 144 KiB スロット；Windows Fiber は 192 KiB 予約）。
     - **Class 2（既定スタック）**: `tzr_sched.stack_size`（既定 1 MiB、POSIX ガード 128 KiB）。`TSUZURI_TZROUTINE_STACK_KIB`（64〜1048576）指定時は全クラス選択をオーバーライドする。ASan / TSan ビルドでは計装フレーム増大に合わせて Class 0 / Class 1 を 256 KiB / 512 KiB へ自動拡張する。
   - POSIX では Class 0（1 スラブ 32 本）・Class 1（1 スラブ 14 本）を 2 MiB 匿名スラブから切り出し、各スロット下端の `PROT_NONE` ガード領域を初回切り出し時の 1 回のみ設定し、`g->guard_size` を介して `tsuzuri_tz_stack_guard_hit`（`E2005`）・ASan・TZ10 非同期プリエンプション（`TZR_ASYNC_BUDGET = 8 KiB`, `TZR_ASYNC_MARGIN = 8 KiB`）と整合させた。クラス別 `P` ローカルキャッシュ＋拡大グローバルキャッシュ（POSIX Class 0 最大 8,192 本・Windows Class 0 最大 2,048 本）により `Churn` 時のシステムコール連発を解消した。

### 計測結果（`win32-x64`、Clang `-O3`）

| ワークロード | 指標 | 変更前（Class 2: 1 MiB 固定・キャッシュ 64） | 変更後（PM13 Class 0: 64 KiB Fiber 予約・キャッシュ 2,048） | 改善率 |
| --- | --- | --- | --- | --- |
| 10,000 本の並行待機 `tzroutine`（`Channel` 待機） | 仮想アドレス空間増加量（Virtual Memory） | 10,031.81 MiB（9.80 GiB） | **657.06 MiB（0.64 GiB）** | **1/15.3（-93.5%）**（POSIX は 11,250 MiB → 625 MiB で **1/18.0**） |
| 10,000 本の並行待機 `tzroutine`（`Channel` 待機） | コミット済みプライベートメモリ増加量（Private Bytes） | 778.30 MiB | **213.11 MiB** | **1/3.65（-72.6%）** |
| 100,000 回バースト `Churn`（同時 1,000 本 × 100 波） | 所要時間 / OS スタック確保・解放回数 | 805.06 ms（確保 93,600 回 / 解放 93,600 回） | **80.37 ms**（定常解放 **0 回**） | **10.02 倍高速（-90.0%）** |
| 100,000 回定常 `Churn`（同時 500 本 × 200 波、ウォーム後） | 所要時間 / OS スタック確保・解放回数 | 45.72 ms（確保 374 回 / 解放 374 回） | **42.75 ms**（確保 **0 回** / 解放 **0 回**） | 定常 `mmap`/`munmap`・Fiber 再生成 **完全 0 回** |

