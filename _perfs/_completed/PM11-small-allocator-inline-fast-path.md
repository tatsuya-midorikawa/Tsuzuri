# PM11: `--allocator small` のフリーリスト高速パスインライン化と TLS 参照オーバーヘッド削減

| 項目 | 内容 |
| --- | --- |
| ID | PM11 |
| 分類 | メモリ・実行速度（小サイズ確保・解放の関数呼び出し・TLS 解決コスト削減） |
| 優先度 | P2（短命な小バイト配列・共用体ノード・クロージャ環境を多用するプロトコル／AST 処理の確保コストをさらに半減させる） |
| 規模 | M |
| 依存 | [PM05](PM05-small-allocator.md), [F13](../../_features/_completed/F13-custom-allocators.md) |
| 後続 | – |
| 関連 | [PM02](PM02-closure-representation.md), [PM06](PM06-allocation-elimination.md), [PR13](PR13-zero-init-array-calloc-and-memset.md), [C18](../../_features/_completed/C18-small-bytes-and-small-vec.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-redis` を参考にした Redis 実装の `--allocator small` 実測と `src/runtime/heap-small.ll` 検査から起票） |
| 承認 | 不要（公開 ABI・共有ライブラリ境界の解放契約・統計整合性を変えない内部ランタイム IR 改善。既定アロケータ切り替えを伴う場合のみ別途承認） |
| 改善する劣位 | `src/runtime/heap-small.ll` の `@tz_small_alloc`／`@tz_small_free` が `noinline` であり、512B 以下のフリーリスト hit 時でも毎回関数呼び出しと macOS `_tlv_get_addr` 等の TLS アドレス解決が走る（PM05 で `closure_pipeline` が 1.06× 退行した一因） |
| 主な影響ファイル | `src/runtime/heap-small.c`, `src/runtime/heap-small.ll`, `src/runtime/heap-small-native.ll`, `src/runtime/generate_heap.py`, `src/llvm.rs`, `tests/allocator.mjs`, `tests/small_allocator.mjs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/allocation`・`closure_pipeline`・32B〜256B 配列確保／解放マイクロベンチマーク（native 全 5 ホスト `-O3`、最大 RSS・バイナリサイズ・実行時間） |

## 目的

[PM05](PM05-small-allocator.md) で導入されたサイズクラスアロケータ（`--allocator small`）について、スレッドローカル・フリーリストに空きスロットがある最頻経路（fast path）の関数呼び出しと冗長な TLS ルックアップを削減し、小サイズ確保・解放のレイテンシを極小化するとともに、PM05 時点で `closure_pipeline` に残っていた僅かな退行（1.06×）の原因を取り除く。

## 現状

- Redis Codec 単体ベンチマーク（macOS arm64、`-O3`）において、`--allocator system` から `--allocator small` に切り替えただけで `encode_set_32b` が `141.7 → 53.0 ns`（2.67× 高速）、`decode_bulk_32b` が `100.7 → 49.5 ns`（2.03× 高速）に改善した一方、1 回の確保＋解放あたり依然として約 25〜35 ns がアロケータ処理に費やされている。
- `src/runtime/heap-small.ll`（10 行）を確認すると、`@tz_small_alloc` は `noinline` 属性付きで定義されており、呼び出し元でサイズ `N <= 512`（例: 定数 16B / 32B のクロージャ環境や小バッファ）がコンパイル時に確定していても、サイズクラス計算 `(N + (N != 0)) >> 4` が定数畳み込みされず、毎回関数呼び出し＋TLS アドレス解決（macOS では `_tlv_get_addr` 呼び出し）＋分岐を実行している。

## 仕様（案）

- **共有ライブラリ境界の不変条件の厳守**:
  - 共有ライブラリごとに独立した `@tz_small_own` / `@tz_small_shared` 状態を持ち、そのライブラリの `tsuzuri_free` で解放される契約（`docs/language.md`）および `tests/heap_small_test.c` の不変条件を 100% 維持する。
- **1. 定数サイズ・小サイズ fast path のインライン化**:
  - `@tz_small_alloc` の入口（`size <= 512` かつ TLS キャッシュ非 null かつ該当サイズクラスのフリーリスト先頭が非 null の数命令）をインライン展開可能な薄いラッパーとし、補充が必要な場合や `size > 512` のみを `noinline cold` な `@tz_small_alloc_slow` へフォールバックさせる。
  - 呼び出し側で確保サイズが定数の場合、サイズクラス添字 `0..31` がコンパイル時に定数へ畳み込まれるようにする。
  - コードサイズ膨張（PM08）を防ぐため、`--Oz` / `--Os` や `-O0` では非インライン呼び出しを維持し、`-O2`/`-O3` でもバイナリサイズ増加を計測して閾値を決める。
- **2. 同一関数内の連続確保における TLS アドレス解決の共通部分式除去（CSE）**:
  - TLS ポインタ取得ヘルパーに適切な LLVM 属性（スレッド内でアドレスが不変であることを示す ` memory(none)` / `@llvm.threadlocal.address` の可視化）を与え、1 関数内で複数回 `@tz.alloc` を呼ぶ際（例: `Command` の複数パーツ生成や `closure_pipeline`）に TLS ルックアップが 1 回に統合されるようにする。

## 設計

1. `src/runtime/heap-small.c` と `src/runtime/generate_heap.py` を確認し、fast path と slow path の分離および生成 `.ll` の決定性を整える（`sh scripts/check-runtime-includes.sh` を通す）。
2. 定数サイズ `tz.alloc(32)` が `-O3` でサイズクラス `2` への直接アクセスに畳み込まれること、および連続確保で `_tlv_get_addr` 等が 1 回にまとまることを ARM64 / x86-64 逆アセンブルで確認する。
3. `closure_pipeline`・`benchmarks/allocation`・hello バイナリサイズを前後計測する。

## テスト計画

- `tests/allocator.mjs`・`tests/small_allocator.mjs`・複数共有ライブラリ間の確保／解放テスト・マルチスレッド／tzroutine 間のクロススレッド解放テストを ASan / TSan 含め全 5 ホストで検証する。
- `benchmarks/allocation` および `closure_pipeline` で PM05 時の退行が解消するか 9 サンプル以上で計測する。

## 受け入れ条件

- [x] `--allocator small` の定数小サイズ確保でサイズクラス計算が畳み込まれ、fast path が最小命令列に下降する。
- [x] マルチスレッド解放・共有ライブラリ独立性・全既存テストが 5 ホストすべてで通過する。
- [x] `sh scripts/check-runtime-includes.sh` が通り、hello および標準ベンチマークのバイナリサイズに過度な膨張がない。

## 実装結果

- **フリーリスト高速パスの分離とレイアウト改善（`src/runtime/heap-small.c`, `src/runtime/generate_heap.py`, `src/runtime/heap-small.ll`, `src/runtime/heap-small-native.ll`）**:
  - `struct tz_small_cache` の先頭（オフセット 0）へ `slot[32]` を配置してスロットアドレス計算の `+8` オフセットを除去し、`tz_small_alloc_slow`・`tz_small_free_slow`・`tz_small_flush` へ `cold noinline` を付与した（6 ネイティブターゲットすべてでのアセンブル通過を確認）。
  - `heap-small-native.ll` へインライン展開可能な `@tz.alloc.fast` と `cold noinline` の `@tz.alloc.slow`（`llvm_traps.rs` で `TrapKind::AllocationFailure` 登録）を追加。定数サイズ `<= 512` ではサイズ上限検査・クラス計算が単一の定数オフセット参照へ畳み込まれ、同一関数内の連続確保では `@llvm.threadlocal.address(@tz_small_tc)` が 1 回へ CSE される。
- **デッド確保除去・コードサイズ・TZ10/TZ14 安全性との両立（`src/llvm.rs`, `src/llvm_traps.rs`）**:
  - `-O1`〜`-O3` の `--allocator small` ビルドでのみ非クロージャ確保経路を `@tz.alloc.fast` へ切り替え、クロージャ環境（`@tz.env.*`・`@tz.apply.*`）・ホスト ABI ラッパー・`-O0`/`-Os`/`-Oz`・ライブラリ `emit_with_options` は `@tz.alloc`（`noinline allockind`）を維持した。これにより LLVM の未使用確保除去（`record_sort` および `probe_pair`）と `-O0`/`-Os`/`-Oz` バイナリサイズを損なわず、spawn・待機 `Parallel.*` プログラムでは `llvm_preempt::thread_bound` が `@tz.alloc.fast` を自動で `noinline` 化してスレッド跨ぎ TLS キャッシュを防止する。
- **実測（macOS arm64、Apple M1 Max、`-O3`、`benchmarks/run-small.mjs --rounds 5`）**:
  - `tree_transform`: 8.080 ms → **7.252 ms**（**-10.2%**、対 system 0.352×）
  - `binary_trees`: 11.92 ms → **10.88 ms**（**-8.7%**、対 system 0.414×）
  - `tokenize`: 6.838 ms → **6.696 ms**（**-2.1%**、対 system 0.575×）
  - `record_sort`: 25.14 ms → **24.98 ms**（退行なし、対 system 0.292×）
  - `examples/hello` バイナリサイズ: `-O3` 51,464 B（system 比 +816 B）、`-Oz` 51,560 B（system 比 +464 B、fast path 非展開）、`-O0` 53,144 B（system 比 +448 B）。
  - ARM64 逆アセンブル（`build_tree`）および `tests/small_allocator.mjs` の `cse_three` で定数オフセットロード・`cold` フォールバック・TLS 解決の 1 回化を確認。

## 対象外

- 既定アロケータの `system` から `small` への変更（全スイートの前後計測結果を見て別途判断）。
- WASM 線形メモリアロケータ（`heap-wasm.ll`）のアルゴリズム変更。
