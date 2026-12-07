# PM13: コールグラフ静的スタック上限解析に基づく `tzroutine` のサイズクラス別小スタック割当（C10K〜C100K 省メモリ化）

| 項目 | 内容 |
| --- | --- |
| ID | PM13 |
| 分類 | メモリ（多数の並行 `tzroutine` 接続保持時の仮想／物理メモリ消費を 1/16〜1/32 に削減） |
| 優先度 | P2（Go の「2 KiB 動的スタック拡張」の省メモリ性と C/Rust の「ゼロ実行時スタック分割検査・C ABI 直結」の速度を両立する） |
| 規模 | L |
| 依存 | [TZ01](../_features/_completed/TZ01-tzroutine-runtime.md), [TZ02](../_features/_completed/TZ02-tzroutine-spawn.md), [PM09](_completed/PM09-stack-and-tail-calls.md) |
| 後続 | – |
| 関連 | [TZ08](../_features/_completed/TZ08-blocking-calls-netpoller.md), [TZ10](../_features/_completed/TZ10-preemption.md), [TZ16](../_features/_completed/TZ16-runtime-test-flakes.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roux-webserver` の `Churn`・SSE 多接続保持における Go 2 KiB goroutine スタックと Tsuzuri 1 MiB `tzroutine` スタックの比較から起票） |
| 承認 | 要確認（スタックサイズクラス段階と `extern` 呼び出しを含むが `tzr_blocking` で `g0` / OS スレッドスタックへ切り替わる経路の扱い） |
| 改善する劣位 | 現行の `src/runtime/tzroutine.c` はすべての `tzroutine` に一律 **1 MiB（＋128 KiB ガード領域）** の固定スタックを割り当て、キャッシュ上限も 64 本までのため、10,000〜100,000 本の並行接続で数 GiB〜数十 GiB の仮想メモリと大量の `mmap`/`munmap` システムコールが発生する |
| 主な影響ファイル | `src/llvm.rs`, `src/driver.rs`, `src/runtime/tzroutine.c`, `src/runtime/tzroutine-windows.h`, `tests/tzroutine.rs`, `tests/tzroutine_runtime.c`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | 10,000 本の待機 `tzroutine` 生成・維持・破棄時の最大 RSS、仮想メモリ使用量、`Churn` ベンチマークでの `mmap`/`munmap` 回数と生成レイテンシ（全 5 ホスト） |

## 目的

Tsuzuri の `tzroutine` は C ABI と同一の連続ネイティブスタック上で直接走るため、Go のような全関数プロローグでのスタック残量検査・スタックコピー再配置コストが **ゼロ** であり、これが `Plaintext (h2c)` で Go の **7.1〜10.3 倍** のスループットを出せた大きな武器になっている。

一方で、現行実装はすべての `tzroutine` に一律 `TZR_DEFAULT_STACK = 1 MiB`（＋ガードページ）を割り当てている。しかし Tsuzuri は全モジュール単相化コンパイラであり、[PM09](_completed/PM09-stack-and-tail-calls.md) で既に LLVM の `.stack_sizes` セクション／フレームサイズ検査基盤を持っている。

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

- [ ] 有界なコールグラフを持つ `tzroutine`（典型的な `Net` 接続ハンドラやワーカー）に小サイズクラスのスタックが安全に割り当てられる。
- [ ] 再帰・間接呼び出し・外部 C 呼び出しを含む `tzroutine` は 1 MiB クラスへ自動フォールバックし、TZ10（`SIGURG`）・TZ16（Windows XState）・ASan / TSan の全テストが 5 ホストで通過する。
- [ ] スラブ／プール改善により短命 `tzroutine` 大量生成・破棄時の `mmap`/`munmap` 連発が解消されている。

## 対象外

- Go 方式の動的スタック再確保・ポインタ書き換え（C FFI ゼロコストと内部参照ポインタ不変性を壊すため導入しない）。
