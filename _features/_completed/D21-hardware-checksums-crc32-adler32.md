# D21: ハードウェア加速付きチェックサム（CRC-32・CRC-32C・Adler-32）

| 項目 | 内容 |
| --- | --- |
| ID | D21 |
| 優先度 | P2（gzip・zlib・PNG・ZIP・Parquet・ストレージ／通信フレームで、1〜3 GB/s の圧縮伸長よりチェックサムが律速になる問題を防ぐ） |
| 規模 | M |
| 依存 | [C03](C03-slices.md), [D04](D04-integer-intrinsics.md), [F05](F05-runtime-cpu-dispatch.md) |
| 後続 | – |
| 関連 | [D18](D18-unaligned-byte-word-load-store.md), [F04](F04-portable-simd-types.md), [F20](../F20-simd-saturating-minmax-and-swizzle.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-deflate` を参考にした DEFLATE 実装と `libdeflate` の gzip/zlib 構成調査・`std/` 全モジュール照合から起票） |
| 承認 | 承認済み（予約モジュール `std/Checksum.tz` の `crc32`・`crc32_update`・`crc32_combine`・`crc32c`・`crc32c_update`・`adler32`・`adler32_update` を実装） |
| 改善する劣位 | `std` に CRC-32・CRC-32C・Adler-32 がなく、純 Tsuzuri のスカラー表引き実装（~1 GB/s）では ARM64 `+crc`/`pmull` や x86 `pclmulqdq`/`crc32q`（15〜40 GB/s）に対して 10〜25 倍遅れ、gzip/zlib 全体の速度が半減する |
| 主な影響ファイル | `std/Checksum.tz`, `src/runtime/cpu.c`, `src/runtime/generate_checksum.py`, `src/runtime/checksum_scalar.ll`, `src/runtime/checksum_v128.ll`, `src/runtime/checksum_cpu.ll`, `src/check/builtins.rs`, `src/llvm.rs`, `src/llvm/emitter_builtins.rs`, `vsc/src/core.ts`, `tests/checksum.rs`, `tests/std_argument_order.rs`, `docs/language/01-overview-and-declarations.md`, `docs/language/05-control-and-expressions.md`, `docs/architecture/03-frontend-and-types.md` |

## 目的

アーカイブ・画像・通信・ストレージフォーマットで不可欠な **IEEE CRC-32**（gzip / PNG / ZIP / Ethernet）、**Castagnoli CRC-32C**（iSCSI / RocksDB / Parquet / ext4）、および **Adler-32**（zlib）を、ハードウェア命令による 10 GB/s 超の高速経路と全ターゲット共通の決定的なポータブル代替経路を備えて提供する。

## 現状

- `std/` の全 87 モジュールには現在チェックサム計算 API がなく、またコンパイラ組み込みにもキャリーなし乗算（`pmull` / `pclmulqdq`）やハードウェア CRC 命令への下降が存在しない。
- `libdeflate` は生 DEFLATE だけでなく `gzip`（CRC-32）と `zlib`（Adler-32）を同梱しており、ハードウェア CRC／SIMD ベクトル化によりチェックサムコストを全体の数 % 以下に抑えている。一方、DEFLATE 伸長が Tsuzuri で既に ~1〜2.8 GB/s に到達しているため、チェックサムをスカラー表引きで書くとチェックサム側が最大のボトルネックになる。

## 仕様（案）

- **1. 公開 API（D-59 準拠: 読み取る対象スライス `data: ref [ubyte]` を最後の引数）**:
  - ワンショット計算とストリーミング（チャンク分割）更新の双方をゼロ確保で提供する（例: `Checksum` モジュール）：
    - `crc32 :: ref [ubyte] -> i32u` / `crc32_update :: own i32u -> ref [ubyte] -> i32u`（IEEE 802.3 多項式 `0xEDB88320`、初期値 `0`、前後反転込みの標準 CRC-32。結合 `crc32_combine :: own i32u -> own i32u -> own i64 -> i32u` も備えると並列圧縮と相性が良い）
    - `crc32c :: ref [ubyte] -> i32u` / `crc32c_update :: own i32u -> ref [ubyte] -> i32u`（Castagnoli 多項式 `0x82F63B78`）
    - `adler32 :: ref [ubyte] -> i32u` / `adler32_update :: own i32u -> ref [ubyte] -> i32u`（RFC 1950、初期値 `1`）
  - 効果属性: すべて `@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`・`pure`。
- **2. 5 ホスト＋WebAssembly におけるハードウェア加速と可搬フォールバック**:
  - **`aarch64`（`darwin-arm64`, `linux-arm64`, `win32-arm64`）**: `src/runtime/cpu.c` の機能判定（Apple Silicon は標準搭載、Linux/Windows ARM64 も実行時判定）により ARMv8 CRC32 命令（`__crc32d` / `__crc32cd` + `pmull` 折りたたみ）を使用し、非対応環境では Slice-by-8 テーブル実装へフォールバックする。
  - **`x86_64`（`linux-x64`, `win32-x64`）**: 実行時 CPU 判定により CRC-32C は SSE4.2 `crc32q`、IEEE CRC-32 は `pclmulqdq` 折りたたみを使用し、非対応 CPU では Slice-by-8 テーブル実装へフォールバックする。
  - **Adler-32**: 16/32 バイト単位の SIMD ベクトル積和（`5552` バイトごとの `65521` 剰余でオーバーフロー回避）とスカラー端数処理を用いる。
  - **WebAssembly**: ポータブル Slice-by-8（`--wasm-feature simd128` 時は Adler-32 で SIMD 経路可）を使用する。
  - **不変条件**: どのホスト・どの CPU 経路・どのチャンク分割単位で呼んでも、出力される `i32u` 値は **1 bit の差もなく 100% 同一**であること（整数演算のみのため丸め差は一切生じない）。

## 設計

1. `src/runtime/`（`cpu.c` の既存ディスパッチ機構を活用）または LLVM target-feature 付き内部関数として、CRC-32・CRC-32C・Adler-32 のハードウェア経路とポータブル Slice-by-8 経路を実装する（`sh scripts/check-runtime-includes.sh` で追跡確認）。
2. 新規 `std` モジュールを追加する場合は `RESERVED_MODULES`・`tests/std_argument_order.rs`・`vsc/` の予約モジュール一覧（`check-pr-ready.mjs` 対象）を漏れなく更新する。
3. `docs/language.md`・`Tsuzuri-Reference`（引数順セクション・`@complexity O(n)`・doc-test 含む）を更新する。

## テスト計画

- 標準テストベクタ（空バイト列 `""B`、`"123456789"B` → CRC-32 `0xCBF43926` / CRC-32C `0xE3069283` / Adler-32 `0x091E01DE`）を検証する。
- アライメントずれ（先頭オフセット `0..15`）・長さ境界（`0..256` 全長、`5552` 前後の Adler-32 法境界、数 MiB バッファ）・任意のチャンク分割 `update` が、ハードウェア経路と強制ポータブル経路の双方で 100% 一致する差分テストを実装する（全 5 ホスト＋WASM、`-O0`・`-O3`）。
- 1 MiB バッファでのスループットを計測し、`docs/benchmarks.md` の方針に沿って記録する。

## 受け入れ条件

- [x] CRC-32・CRC-32C・Adler-32（ワンショットおよびストリーミング更新）が全 5 ホスト＋WASM でビット単位で同一の結果を返す。
- [x] ARM64 / x86-64 の対応 CPU でハードウェア命令経路が選択され、非対応環境・WASM でポータブル経路が動作する。
- [x] 全関数が `@no_alloc`・`@no_trap`・`pure` を満たし、`check-runtime-includes.sh`・`std_argument_order.rs`・`docs/language.md`・`Tsuzuri-Reference` が通過する。

## 対象外

- SHA-256 や暗号学的 MAC／AEAD（暗号プリミティブは別領域として分離）。

## 実装と検証（2026-12-08）

- **公開モジュール `std/Checksum.tz` と非公開プリミティブ**:
  - D-59（対象スライス `data: ref [ubyte]` を最後の引数）に準拠し、`crc32`・`crc32_update`・`crc32_combine`・`crc32c`・`crc32c_update`・`adler32`・`adler32_update` の 7 関数（すべて `pure` かつ `@no_alloc @no_copy @no_trap @terminates`）を提供した。
  - `crc32_combine` は $\mathbb{F}_2[x]/(P(x))$ 上のレジスタ多項式べき乗（有界 `for` ループ）で実装し、ヒープ確保・スタック配列索引を一切伴わない。
- **ハードウェア加速経路と可搬フォールバック（`src/runtime/cpu.c`・`src/runtime/generate_checksum.py`）**:
  - `x86_64`: CPUID により `pclmulqdq` / AVX2 VEX `vpclmulqdq` 4 レーン 64 バイト折りたたみ（IEEE 定数 `0x154442bd4` / `0x1c6e41596`、Castagnoli 定数 `0x0740eef02` / `0x09e4addf8`）、SSE4.2 `crc32q` / `crc32b`（CRC-32C 端数および 128B 未満）、および SSE4.2/AVX2/AVX-512 ベクトル積和 Adler-32 を実行時選択する。
  - `aarch64`: Apple Silicon 標準・Linux `getauxval(AT_HWCAP)`・Windows `IsProcessorFeaturePresent` により ARMv8 `pmull` 64 バイト折りたたみ＋`crc32x` / `crc32cx` および NEON 16 バイトベクトル Adler-32 を選択する。
  - 可搬経路・WebAssembly: `TSUZURI_CPU_FORCE=baseline`・非対応 CPU・`--emit object`・WASM では Slice-by-8 テーブル実装（`checksum_scalar.ll` / `checksum_v128.ll`）および WASM `simd128` 16 バイトベクトル Adler-32／`5552` バイト剰余スカラー Adler-32 を使用し、全経路で 1 ビットの差もない同一 `i32u` を返す。
- **1 MiB（`1,048,576` バイト）スループット計測（Windows x86-64, `-O3`, 9 サンプル中央値）**:

| 対象（1 MiB） | 純 Tsuzuri 256 要素表引き | Native 可搬経路（`baseline`） | Native ハードウェア経路（`auto`: AVX2+VPCLMULQDQ / SSE4.2） | WASM32 scalar | WASM32 `simd128` |
| --- | --- | --- | --- | --- | --- |
| `Checksum.crc32` | 1,676.5 µs（0.63 GB/s） | 372.0 µs（2.82 GB/s, **4.51x**） | **52.75 µs（19.88 GB/s, 31.8x）** | 410.0 µs（2.56 GB/s） | 411.9 µs（2.55 GB/s） |
| `Checksum.crc32c` | — | 397.9 µs（2.64 GB/s） | **52.82 µs（19.85 GB/s, 31.7x）** | 423.0 µs（2.48 GB/s） | 412.4 µs（2.54 GB/s） |
| `Checksum.adler32` | — | 212.8 µs（4.93 GB/s） | **27.87 µs（37.62 GB/s, 7.63x vs scalar）** | 252.4 µs（4.15 GB/s） | **44.92 µs（23.34 GB/s, 5.62x）** |
