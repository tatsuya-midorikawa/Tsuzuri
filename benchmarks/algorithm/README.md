# アルゴリズム比較ベンチマーク (`benchmarks/algorithm`)

実世界の中規模アルゴリズム実装を通じ、**Tsuzuri・C・C++・Rust・Zig・Go・C#・JavaScript・Python** の 9 言語を以下の **5 観点** で横断比較するベンチマークスイートです。

1. **処理速度（Execution Speed）**: ウォームアップ後のインプロセス単調時計ウォールタイム中央値（ms および MiB/s）
2. **メモリ（Memory / Peak RSS）**: 単一ワークロード実行プロセスに対する `/usr/bin/time` 最大常駐セットサイズ（MiB）
3. **SLOC（Source Lines of Code）**: 空行・コメント（ブロックコメント・Python docstring を含む）を除いた実行コード行数（コアライブラリ単体 SLOC / CLI ハーネス込み全体 SLOC）
4. **ビルド速度（Build Speed）**: ユーザーコードのコールドリリースビルド（`-O3`）およびデバッグビルド（`-O0`）の所要時間
5. **バイナリサイズ（Binary / Artifact Size）**: 生成された単体実行ファイルサイズ・Strip 後サイズ・コードセクション（`__text` / `.text`）サイズ（IL / スクリプト言語は成果物種別を明記）

> 最新スナップショットの全体統合レポートは [../results.md](../results.md) およびインタラクティブ可視化版 [../results.html](../results.html) に収録されています。本ディレクトリ配下のベンチマーク（`deflate` ほか今後追加されるスイートを含む）はすべて両ファイルの反映対象です。

---

## 収録アルゴリズム: `deflate`（RFC 1951 Raw DEFLATE）

外部の圧縮ライブラリ（`libz` / `zlib` / `flate` 等）を一切呼び出さず、各言語の標準プリミティブと特有のイディオムのみで **RFC 1951 準拠の圧縮器 2 種＋高速展開器** を自己完結実装しています。

- **`compress_fast`（高速圧縮・L1 相当）**: 32 KiB スライド窓、4 バイト乗算ハッシュ表、64-bit / 32-bit ワード XOR＋`ctz` 一致長延長、2 キュー線形時間＋Kraft 修復による長さ制限付きカノニカル Huffman 符号生成（最大 15 bit / precode 7 bit）、非圧縮ブロックの Stored 自動フォールバック、64-bit ビットバッファ出力。
- **`compress_default`（標準圧縮・L6 相当）**: `head` / `prev` ハッシュ鎖探索＋1 ステップ Lazy マッチング＋動的 Huffman ブロック符号化。
- **`decompress`（高速展開・Inflate）**: Stored（`BTYPE=00`）・Fixed Huffman（`BTYPE=01`）・Dynamic Huffman（`BTYPE=10`）全対応、2 段ルックアップテーブル（10-bit 主表＋部分表）＋64-bit ビットリーダ＋8 バイト非整列ワード複写／短距離周期 RLE 展開。

### 各言語実装における主なイディオム・高速化手法

| 言語 | ディレクトリ | 採用した言語固有イディオム・最適化 |
| --- | --- | --- |
| **Tsuzuri** | [deflate/tsuzuri](./deflate/tsuzuri) | `const def` によるコンパイル時 `.rodata` テーブル構築（D22）、スタック固定長配列 `[T; N]`（A45）＋排他スライス（A41）、`Bytes.load_u64_le` / `store_u64_le`（D18）、`Bytes.copy_within_repeat` SIMD 周期複写（D24）、`Checksum.crc32` ハードウェア CRC、`@inline(always)` / `@cold`（F18）、早期 `return`（B11）・タプル再代入（B14）・`unsafe` ゼロ |
| **C (C11)** | [deflate/c](./deflate/c) | `restrict` ポインタ修飾、`memcpy` イディオムによる UB なし非整列 16/32/64-bit ロード／ストア、`__builtin_ctzll` 8 バイト一致延長 |
| **C++ (C++20)** | [deflate/cpp](./deflate/cpp) | `consteval` による全テーブルのコンパイル時定数生成、`std::span`、`std::countr_zero`、`std::array` スクラッチ再利用、`noexcept` |
| **Rust** | [deflate/rust](./deflate/rust) | `#![forbid(unsafe_code)]` 安全 Rust、`const fn` 静的テーブル構築、固定長スライス `from_le_bytes` / `to_le_bytes`、`trailing_zeros` / `reverse_bits` |
| **Zig (0.16)** | [deflate/zig](./deflate/zig) | `comptime` テーブル生成、`std.mem.readInt` / `writeInt`、`@ctz` / `@bitReverse`、`ReleaseSafe`（境界安全性維持） |
| **Go (1.27)** | [deflate/go](./deflate/go) | `encoding/binary.LittleEndian` コンパイラ intrinsic、`math/bits.TrailingZeros64` / `Reverse16`、事前確保 `Scratch` 構造体による GC 確保ゼロ化 |
| **C# (.NET 10)** | [deflate/csharp](./deflate/csharp) | `AllowUnsafeBlocks=false` 安全 C#、`Span<T>` / `ReadOnlySpan<T>`、`stackalloc`、`BinaryPrimitives`、`BitOperations.TrailingZeroCount`、TieredPGO |
| **JavaScript** | [deflate/javascript](./deflate/javascript) | `Uint8Array` / `Uint16Array` / `Uint32Array` 事前確保、`DataView` LE アクセス、`Math.imul`・`Math.clz32` による 32-bit SMI TurboFan 最適化（`BigInt` ボクシング回避） |
| **Python 3** | [deflate/python](./deflate/python) | 純 Python 実装（`zlib` 不使用）、任意精度 `int` 64-bit 一括ビットフラッシュ、`bytearray` スライス一括比較・周期スライス代入、ローカルシンボル束縛 |

---

## 実行方法

```sh
# クイックスモーク実行（64 KiB コーパス + 25 境界ケース全検証）
node benchmarks/run-algorithm.mjs target/release/tsuzuri --quick

# フルベンチマーク実行（1 MiB コーパス・9 サンプル中央値 + JSON / Markdown 出力）
node benchmarks/run-algorithm.mjs target/release/tsuzuri \
  --samples 9 --build-runs 5 --rss-runs 5 \
  --out target/perf/algorithm/result.json \
  --markdown target/perf/algorithm/report.md

# schema-1 JSONL メトリクス出力（benchmarks/metrics.mjs 互換）
node benchmarks/run-algorithm.mjs target/release/tsuzuri --metrics target/perf/algorithm-run1
```

すべての実行において、各言語の圧縮出力を Node.js 標準の `zlib.inflateRawSync` で展開照合する **25 個の RFC 1951 境界ケース検証**（空入力、Stored 64 KiB 分割、Fixed Huffman、15-bit Kraft 長さ制限修復、32 KiB 窓境界、短距離周期 RLE 等）が自動実行されます。

---

## 最新実測スナップショット（Apple M1 Max / macOS arm64 / 1 MiB コーパス）

- **環境**: `tsuzuri 2026.12.10`、Apple Clang 21.0.0、`rustc 1.98.1`、`zig 0.16.0`（`ReleaseSafe`）、`go1.27.5`、.NET SDK `10.0.102`、Node.js `v20.19.6`、Python `3.14.7`（`cpu_mode: generic`）
- **入力**: 1,048,576 bytes（JSON ログ・ソースコード・周期バイナリレコード・高エントロピー領域の複合コーパス、正規圧縮ストリーム 194,181 B）

### 1. 処理速度（9 サンプル中央値）

| 言語 | `compress_fast` (ms) | Fast (MiB/s) | `compress_default` (ms) | Default (MiB/s) | `decompress` (ms) | Inflate (MiB/s) | 3種目幾何平均 (ms) | 圧縮後サイズ (Fast / Default) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **Tsuzuri** | 2.111 | 473.7 | 9.264 | 107.9 | 0.867 | 1153.4 | 2.569 | 230,360 / 204,610 B |
| **C** | 2.073 | 482.4 | 8.842 | 113.1 | 0.870 | 1149.4 | 2.517 | 230,360 / 204,610 B |
| **C++** | 2.020 | 495.0 | **8.639** | 115.7 | **0.829** | 1207.0 | **2.436** | 230,360 / 204,610 B |
| **Rust** | **1.969** | 507.9 | 9.215 | 108.5 | 0.942 | 1061.7 | 2.576 | 230,360 / 204,610 B |
| **Zig** | 2.377 | 420.7 | 9.379 | 106.6 | 0.872 | 1147.0 | 2.689 | 230,360 / 204,610 B |
| **Go** | 3.457 | 289.2 | 11.421 | 87.6 | 0.987 | 1013.0 | 3.391 | 230,360 / 204,610 B |
| **C#** | 3.057 | 327.1 | 11.351 | 88.1 | 1.024 | 976.6 | 3.288 | 230,360 / 204,610 B |
| **JavaScript** | 5.180 | 193.1 | 16.245 | 61.6 | 2.109 | 474.1 | 5.620 | 230,360 / 204,610 B |
| **Python** | 225.112 | 4.4 | 904.097 | 1.1 | 59.203 | 16.9 | 229.255 | 230,360 / 204,610 B |

### 2. メモリ・SLOC・ビルド速度・バイナリサイズ（5 回中央値）

| 言語 | ピーク RSS: 圧縮 / 展開 (MiB) | コア SLOC / 全体 SLOC | リリース `-O3` ビルド (ms) | デバッグ `-O0` ビルド (ms) | 成果物サイズ (`-O3` / Strip) | コード `__text` (KB) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| **Tsuzuri** | 4.09 / 3.28 | 829 / 955 | 4098.9 | 1041.5（ウォーム ~30 ms） | 185.1 KB / 180.0 KB | 110.4 |
| **C** | **3.06 / 2.88** | 836 / 971 | **333.9** | **141.7** | **50.8 KB / 50.1 KB** | **18.4** |
| **C++** | 4.11 / 2.92 | 795 / 924 | 1427.7 | 1128.8 | 72.0 KB / 69.3 KB | 22.6 |
| **Rust** | 3.25 / 3.06 | 1085 / 1241 | 2846.3 | 313.6 | 488.8 KB / 396.9 KB | 259.7 |
| **Zig** | 4.23 / 3.05 | 926 / 1082 | 7489.1 | 1759.4 | 498.5 KB / 266.0 KB | 299.0 |
| **Go** | 5.80 / 5.44 | 1018 / 1177 | 353.8 | 317.7 | 2490.5 KB / 1631.9 KB | 661.4 |
| **C#** | 42.52 / 42.06 | 891 / 1006 | 1026.1 | 1012.0 | 21.0 KB (.dll) | - |
| **JavaScript** | 43.42 / 39.44 | **764 / 866** | 44.3 (`--check`) | 0 (AOT不要) | 29.9 KB (script) | - |
| **Python** | 24.28 / 20.67 | 832 / 955 | 540.4 (`py_compile`) | 0 (AOT不要) | 33.4 KB (script) | - |
