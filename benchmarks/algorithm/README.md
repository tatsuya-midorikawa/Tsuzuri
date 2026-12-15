# アルゴリズム比較ベンチマーク (`benchmarks/algorithm`)

実世界の中規模アルゴリズム実装を通じ、**Tsuzuri・C・C++・Rust・Zig・Go・C#・JavaScript・Python** の 9 言語を以下の **5 観点** で横断比較するベンチマークスイートです。

1. **処理速度（Execution Speed）**: ウォームアップ後のインプロセス単調時計ウォールタイム中央値（ms および MiB/s）
2. **メモリ（Memory / Peak RSS）**: 単一ワークロード実行プロセスに対する `/usr/bin/time` 最大常駐セットサイズ（MiB）
3. **SLOC（Source Lines of Code）**: 空行・コメント（ブロックコメント・Python docstring を含む）を除いた実行コード行数（コアライブラリ単体 SLOC / CLI ハーネス込み全体 SLOC）
4. **ビルド速度（Build Speed）**: リリースビルド（`-O3`）およびデバッグビルド（`-O0`）の所要時間（プロジェクトのキャッシュなし。Tsuzuri は std の要約とランタイム（`numeric` と C ランタイム）を計測対象プログラムで事前に構築したキャッシュで実行する `std・ランタイム warm` 条件）
5. **バイナリサイズ（Binary / Artifact Size）**: 生成された単体実行ファイルサイズ・Strip 後サイズ・コードセクション（`__text` / `.text`）サイズ（IL / スクリプト言語は成果物種別を明記）

> 最新スナップショットの全体統合レポートは [../results.md](../results.md) およびインタラクティブ可視化版 [../results.html](../results.html) に収録されています。本ディレクトリ配下のベンチマーク（`deflate`・`regex`・`dijkstra` ほか今後追加されるスイートを含む）はすべて両ファイルの反映対象です。

---

## 実行方法

```sh
# クイックスモーク実行（deflate + regex + dijkstra 全スイート・64 KiB コーパス + 境界ケース全検証）
node benchmarks/run-algorithm.mjs target/release/tsuzuri --quick

# フルベンチマーク実行（1 MiB コーパス・9 サンプル中央値 + JSON / Markdown 出力）
node benchmarks/run-algorithm.mjs target/release/tsuzuri \
  --suites deflate,regex,dijkstra \
  --samples 9 --build-runs 5 --rss-runs 5 \
  --out target/perf/algorithm/result.json \
  --markdown target/perf/algorithm/report.md

# schema-1 JSONL メトリクス出力（benchmarks/metrics.mjs 互換）
node benchmarks/run-algorithm.mjs target/release/tsuzuri --metrics target/perf/algorithm-run1
```

---

## 収録アルゴリズム 1: `deflate`（RFC 1951 Raw DEFLATE）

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

すべての実行において、各言語の圧縮出力を Node.js 標準の `zlib.inflateRawSync` で展開照合する **25 個の RFC 1951 境界ケース検証**（空入力、Stored 64 KiB 分割、Fixed Huffman、15-bit Kraft 長さ制限修復、32 KiB 窓境界、短距離周期 RLE 等）が自動実行されます。

### 最新実測スナップショット: `deflate`（Apple M1 Max / macOS arm64 / 1 MiB コーパス）

- **環境**: `tsuzuri 2026.12.14+stable.1`（`origin/main` `7530e6af`、SHA-256 `5c1df84c...`、PX05 ビルド再計測。処理速度・RSS・サイズは `tsuzuri 2026.12.10` / `59c13af5` 時点の既存値）、Apple Clang 21.0.0、`rustc 1.98.1`、`zig 0.16.0`（`ReleaseSafe`）、`go1.27.5`、.NET SDK `10.0.102`、Node.js `v20.19.6`、Python `3.14.7`（`cpu_mode: generic`）
- **入力**: 1,048,576 bytes（JSON ログ・ソースコード・周期バイナリレコード・高エントロピー領域の複合コーパス、正規圧縮ストリーム 194,181 B）

### 1. 処理速度（9 サンプル中央値）

| 言語 | `compress_fast` (ms) | Fast (MiB/s) | `compress_default` (ms) | Default (MiB/s) | `decompress` (ms) | Inflate (MiB/s) | 3種目幾何平均 (ms) | 圧縮後サイズ (Fast / Default) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **Tsuzuri** | 2.014 | 496.5 | 9.263 | 108.0 | 0.940 | 1063.8 | 2.598 | 230,360 / 204,610 B |
| **C** | 2.114 | 473.0 | 8.837 | 113.2 | **0.835** | 1197.6 | 2.499 | 230,360 / 204,610 B |
| **C++** | 2.005 | 498.9 | **8.808** | 113.5 | 0.879 | 1137.8 | **2.494** | 230,360 / 204,610 B |
| **Rust** | **1.876** | 533.1 | 9.182 | 108.9 | 0.997 | 1003.4 | 2.580 | 230,360 / 204,610 B |
| **Zig** | 2.321 | 430.9 | 9.377 | 106.6 | 0.919 | 1087.7 | 2.715 | 230,360 / 204,610 B |
| **Go** | 3.377 | 296.1 | 11.256 | 88.8 | 0.991 | 1009.4 | 3.352 | 230,360 / 204,610 B |
| **C#** | 2.954 | 338.6 | 11.150 | 89.7 | 1.024 | 976.8 | 3.230 | 230,360 / 204,610 B |
| **JavaScript** | 4.838 | 206.7 | 14.559 | 68.7 | 2.135 | 468.3 | 5.318 | 230,360 / 204,610 B |
| **Python** | 215.895 | 4.6 | 874.415 | 1.1 | 56.002 | 17.9 | 219.476 | 230,360 / 204,610 B |

### 2. メモリ・SLOC・ビルド速度・バイナリサイズ（9 回中央値）

| 言語 | ピーク RSS: 圧縮 / 展開 (MiB) | コア SLOC / 全体 SLOC | リリース `-O3` ビルド (ms) | デバッグ `-O0` ビルド (ms) | 成果物サイズ (`-O3` / Strip) | コード `__text` (KB) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| **Tsuzuri** | 4.13 / 3.34 | 829 / 955 | 1937.1（std・ランタイム warm） | 291.4（std・ランタイム warm、ウォーム ~21 ms） | 186.9 KB / 180.0 KB | 104.1 |
| **C** | **3.06 / 2.89** | 836 / 971 | 341.4 | 154.1 | **50.8 KB / 50.1 KB** | **18.4** |
| **C++** | 4.11 / 2.94 | 795 / 924 | 1484.1 | 1175.0 | 72.0 KB / 69.3 KB | 22.6 |
| **Rust** | 3.23 / 3.06 | 1085 / 1241 | 2832.5 | 310.1 | 488.8 KB / 396.9 KB | 259.7 |
| **Zig** | 4.22 / 3.05 | 926 / 1082 | 7640.7 | 1821.4 | 498.5 KB / 266.0 KB | 299.0 |
| **Go** | 5.88 / 5.52 | 1018 / 1177 | 390.7 | 352.3 | 2490.5 KB / 1631.9 KB | 661.4 |
| **C#** | 42.59 / 42.06 | 891 / 1006 | 1065.1 | 1057.1 | 21.0 KB (.dll) | - |
| **JavaScript** | 59.56 / 57.56 | **764 / 866** | 49.8 (`--check`) | 0 (AOT不要) | 29.9 KB (script) | - |
| **Python** | 24.34 / 20.66 | 832 / 955 | 558.2 (`py_compile`) | 0 (AOT不要) | 33.4 KB (script) | - |

> ビルド時間の列は 2026-12-15 の PX05 再計測値（9 回中央値、コンパイラ `origin/main` `7530e6af` / `tsuzuri 2026.12.14+stable.1`、生データ `target/perf/PX05-after`）。旧値との差はハーネスのキャッシュ条件是正によるもので、コンパイラの高速化ではありません。

---

## 収録アルゴリズム 2: `regex`（線形時間 正規表現エンジン）

外部の正規表現ライブラリや標準組み込みエンジン（Rust `regex`、Go `regexp`、C# `System.Text.RegularExpressions`、JavaScript `RegExp`、Python `re`、PCRE2 / RE2 等）を一切使用せず、各言語の標準プリミティブ・SIMD・イディオムのみで **構文解析・AST リテラル抽出・SIMD プリフィルタ・遅延構築 DFA（Lazy DFA）・単一パス捕捉 DFA（OnePass）・Thompson PikeVM フォールバック** の多段線形時間（$O(N)$）正規表現エンジンを自己完結実装しています。

- **`regex_prefilter`（多重キーワード／複合リテラル走査）**: `(?:ERROR|FATAL|CRITICAL) \[[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z\]|(?:https?|wss?)://[A-Za-z0-9._-]+/[A-Za-z0-9/_.-]+|[A-Za-z0-9._%+-]+@tsuzuri-lang\.org` — AST から必須プリフィックス／固定インフィックス候補群を抽出し、Teddy 2-byte ニブルシャッフル SIMD または高速部分バイト列探索で候補位置へスキップした上で遅延 DFA 検証を実行（一致 2,151 件）。
- **`regex_dfa`（高密度トークン・純粋状態遷移ループ）**: `\b(?:[A-Za-z_][A-Za-z0-9_]{3,15}\s*=\s*(?:0x[0-9a-fA-F]+|\d+(?:\.\d+)?)|[0-9]{1,3}(?:\.[0-9]{1,3}){3}:\d{2,5})\b` — 共通リテラルを持たない複合パターンに対する初期状態バイト範囲 SIMD スキップ＋1-Load マスク付き遅延構築 DFA（単語境界 `\b` 用の前文字クラス文脈付き状態キャッシュ）による高頻度一致走査（一致 24,407 件）。
- **`regex_captures`（構造化ログ部分マッチ捕捉）**: `ts=(\d{4}-\d{2}-\d{2})T(\d{2}:\d{2}:\d{2})Z\s+level=(INFO|WARN|ERROR|DEBUG)\s+req=([a-f0-9]{8})-([a-f0-9]{4})\s+lat=(\d+)us` — 固定アンカー探索＋曖昧性のない捕捉グループを DFA 遷移ごとのスロットビットマスク操作のみで確定する **OnePass DFA**（非 OnePass パターンは Thompson **PikeVM** へ自動フォールバック）による 6 グループ同時抽出（一致 2,616 件）。

すべての実行において、Node.js `RegExp` オラクルと全一致スパン・全キャプチャグループを照合する **28 個の境界ケース検証**（空文字列・ゼロ長一致進行・非貪欲量指定子 `*?`/`+?`/`??`・`\b`/`\B` 境界・入れ子反復・多バイト UTF-8 スカラー・OnePass 非適用時の PikeVM 自動切替等）および 1 MiB コーパスの FNV-1a チェックサム完全一致検証が自動実行されます。

### 各言語実装における主なイディオム・高速化手法

| 言語 | ディレクトリ | 採用した言語固有イディオム・最適化 |
| --- | --- | --- |
| **Tsuzuri** | [regex/tsuzuri](./regex/tsuzuri) | アリーナ添字型 `Copy` AST によるヒープ確保・再帰 Drop 排除、`const def` コンパイル時文字クラス表、`Bytes.find_sub` / `Bytes.find_from`、16 レーン `Simd.swizzle` + `Simd.to_bitmask` による 2-byte Teddy SIMD および初期状態バイト範囲一括スキップ、`Bool.likely` / `Bool.unlikely`、マスク添字 1-Load Lazy DFA + OnePass DFA（`unsafe` ゼロ） |
| **C (C11)** | [regex/c](./regex/c) | `restrict` ポインタ修飾、ARM NEON (`vqtbl1q_u8`) / x86 SSSE3 (`_mm_shuffle_epi8`) による 16 バイト Teddy & 初期範囲スキップ、`memchr` / `memcmp`、事前確保スクラッチバッファによるホットループ `malloc` ゼロ |
| **C++ (C++20)** | [regex/cpp](./regex/cpp) | `consteval` 文字クラス・ニブル表生成、`std::span<const uint8_t>`、`[[likely]]` / `[[unlikely]]`、NEON / SSSE3 16 レーン SIMD スキップ、再利用 `Scratch` 構造体 + `noexcept` |
| **Rust** | [regex/rust](./regex/rust) | `#![forbid(unsafe_code)]` 安全 Rust、`const fn` テーブル生成、スライスイテレータによる SIMD 化バイト探索、8 レーン展開 2-byte ビットマスクフィルタ、固定長パワーオブ 2 配列マスク（`& 0xFFFF`）による境界検査消去 Lazy DFA + OnePass |
| **Zig (0.16)** | [regex/zig](./regex/zig) | `comptime` テーブル構築、`@Vector(16, u8)` ポータブル SIMD による初期範囲・2-byte フィルタ、`std.mem.indexOfScalarPos` / `indexOfPos`、`ReleaseSafe`（安全性検査維持） |
| **Go (1.27)** | [regex/go](./regex/go) | `bytes.Index` / `bytes.IndexByte`（ランタイムアセンブリ SIMD）によるリテラル・アンカー探索、固定長配列 `& 0xFFFF` マスク添字 Lazy DFA、事前確保 `Scratch` による GC アロケーションゼロ化 |
| **C# (.NET 10)** | [regex/csharp](./regex/csharp) | `AllowUnsafeBlocks=false` 安全 C#、`ReadOnlySpan<byte>`、`System.Buffers.SearchValues<byte>`（ランタイム自動ベクトル化プリフィルタ）、`stackalloc` スロット退避、TieredPGO |
| **JavaScript** | [regex/javascript](./regex/javascript) | 組み込み `RegExp` 不使用、`Int32Array` / `Uint8Array` フラット状態遷移表、`Buffer.prototype.indexOf` ネイティブ部分列探索、32-bit SMI ビットマスク OnePass（`BigInt` 不使用） |
| **Python 3** | [regex/python](./regex/python) | 標準 `re` モジュール不使用、`bytes.find` による C レベル高速プリフィルタ／アンカースキップ、1 次元 `list[int]` フラット遷移表 Lazy DFA + OnePass、ローカル変数束縛最適化 |

### 最新実測スナップショット: `regex`（Apple M1 Max / macOS arm64 / 1 MiB コーパス）

- **環境**: `tsuzuri 2026.12.14+stable.1`（`origin/main` `7530e6af`、SHA-256 `5c1df84c...`、PX05 ビルド再計測・PX06 処理速度 3 試行再計測。RSS・サイズは `tsuzuri 2026.12.10` / `59c13af5` 時点の既存値）、Apple Clang 21.0.0、`rustc 1.98.1`、`zig 0.16.0`（`ReleaseSafe`）、`go1.27.5`、.NET SDK `10.0.102`、Node.js `v20.19.6`、Python `3.14.7`（`cpu_mode: generic`）
- **入力**: 1,048,576 bytes（構造化ログ・URL/メール・コード設定・IPv4 エンドポイント・UTF-8 テキストの複合コーパス、一致数 `2,151 / 24,407 / 2,616`・FNV-1a チェックサム全言語完全一致）

#### 1. 処理速度（独立 3 試行 × 9 サンプルの中央値と最小〜最大）

| 言語 | `regex_prefilter` (ms) | Prefilter (MiB/s) | `regex_dfa` (ms) | DFA (MiB/s) | `regex_captures` (ms) | Captures (MiB/s) | 3種目幾何平均 (ms) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **Tsuzuri** | **0.381** (0.377〜0.417) | **2624.7** | 3.132 (3.091〜3.192) | 319.3 | 0.569 (0.560〜0.581) | 1757.5 | 0.891 (0.867〜0.906) |
| **C** | 0.554 (0.443〜0.557) | 1805.1 | 2.486 (2.431〜2.501) | 402.3 | 0.515 (0.495〜0.516) | 1941.7 | 0.882 (0.822〜0.894) |
| **C++** | 0.459 (0.438〜0.485) | 2177.5 | 2.374 (2.344〜2.448) | 421.3 | 0.501 (0.496〜0.507) | 1995.5 | 0.821 (0.798〜0.841) |
| **Rust** | 0.799 (0.732〜0.875) | 1251.9 | 3.025 (2.986〜3.084) | 330.6 | 0.783 (0.768〜0.798) | 1276.4 | 1.229 (1.204〜1.284) |
| **Zig** | 0.770 (0.769〜0.903) | 1298.4 | 2.834 (2.771〜2.865) | 352.9 | 0.526 (0.504〜0.526) | 1901.9 | 1.050 (1.047〜1.080) |
| **Go** | 0.775 (0.724〜0.856) | 1290.5 | 3.520 (3.425〜3.562) | 284.1 | 0.534 (0.521〜0.537) | 1873.4 | 1.140 (1.099〜1.161) |
| **C#** | 1.351 (1.347〜1.384) | 740.2 | 3.809 (3.806〜3.850) | 262.5 | 0.549 (0.548〜0.569) | 1819.8 | 1.424 (1.419〜1.429) |
| **JavaScript** | 2.334 (2.284〜2.971) | 428.4 | 4.695 (4.654〜5.747) | 213.0 | 0.973 (0.947〜1.016) | 1027.4 | 2.201 (2.159〜2.588) |
| **Python** | 18.364 (17.591〜24.391) | 54.5 | 104.118 (98.673〜107.443) | 9.6 | 20.641 (20.344〜22.808) | 48.4 | 35.199 (32.808〜37.819) |

> **DFA 遷移表の引き方の差異**: C・C++ はマスクも境界検査もなしで表を引き（`regex_engine.c:1728`・`regex_engine.cpp:1314`）、ほかの 7 実装は `& DFA_MASK` でマスクする。`regex_dfa` は同じ仕事ではない。
> 2026-12-15 PX06 再計測（言語順序を変えた独立 3 試行、生データ `target/perf/PX06-regex-t1`〜`t3`）。太字は全 9 言語と 3 試行の幅が重ならない厳密 1 位のみに付す。3 種目幾何平均では Tsuzuri（0.867〜0.906 ms）と C（0.822〜0.894 ms）は幅が重なり同等。

#### 2. メモリ・SLOC・ビルド速度・バイナリサイズ（RSS 5 回中央値、ビルド 9 回中央値）

| 言語 | ピーク RSS: DFA / Captures (MiB) | コア SLOC / 全体 SLOC | リリース `-O3` ビルド (ms) | デバッグ `-O0` ビルド (ms) | 成果物サイズ (`-O3` / Strip) | コード `__text` (KB) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| **Tsuzuri** | 4.64 / 4.86 | 1512 / 1684 | 2862.1（std・ランタイム warm） | 440.0（std・ランタイム warm、ウォーム ~21 ms） | 220.6 KB / 212.8 KB | 156.1 |
| **C** | **2.92 / 2.98** | 1832 / 2010 | 510.7 | 227.4 | **67.4 KB / 66.7 KB** | **31.2** |
| **C++** | 3.27 / 3.41 | 1428 / 1591 | 1856.3 | 1377.8 | 73.8 KB / 68.1 KB | 42.5 |
| **Rust** | 3.47 / 3.61 | 1539 / 1682 | 2973.5 | 364.8 | 490.9 KB / 397.1 KB | 269.5 |
| **Zig** | 3.81 / 3.97 | 1513 / 1711 | 8196.7 | 1978.9 | 790.3 KB / 538.5 KB | 322.0 |
| **Go** | 6.05 / 6.16 | 1859 / 2055 | 460.3 | 369.6 | 2539.0 KB / 1664.6 KB | 678.9 |
| **C#** | 43.42 / 43.25 | 1412 / 1559 | 1159.7 | 1130.1 | 33.5 KB (.dll) | - |
| **JavaScript** | 39.16 / 38.56 | **1070 / 1186** | 50.6 (`--check`) | 0 (AOT不要) | 45.1 KB (script) | - |
| **Python** | 22.36 / 22.39 | 1109 / 1235 | 604.5 (`py_compile`) | 0 (AOT不要) | 45.4 KB (script) | - |

> ビルド時間の列は 2026-12-15 の PX05 再計測値（9 回中央値、コンパイラ `origin/main` `7530e6af` / `tsuzuri 2026.12.14+stable.1`、生データ `target/perf/PX05-after`）。旧値との差はハーネスのキャッシュ条件是正によるもので、コンパイラの高速化ではありません。

---

## 収録アルゴリズム 3: `dijkstra`（道路網グラフ構築 & 最短経路探索）

[`reki2000/langs-bench-dijkstra`](https://github.com/reki2000/langs-bench-dijkstra) の都市道路網 CSV 最短経路ベンチマークを題材に、外部グラフライブラリを一切使用せず各言語の標準プリミティブと最速イディオムのみで **CSV パース＋頂点インターニング＋順方向・逆方向 CSR（Compressed Sparse Row）構築＋4 分木トーナメントヒープ単一始点最短経路（SSSP）＋エポックスタンプ付き双方向 Dijkstra** を自己完結実装しています。

- **`dijkstra_build`（CSV パース & 双方向 CSR 構築）**: `XCoord,YCoord,START_NODE,END_NODE,EDGE,LENGTH` 形式の 1 MiB 道路網 CSV（22,629 有向辺・9,131 頂点）をインメモリで走査し、非連番 `NodeId` を出現順 `0..V-1` へインターニング（2 のべき乗 Fibonacci オープンアドレス表／C バックエンド `dict`）した上で、小数第 2 位切り捨て整数重み（$\lfloor \text{LENGTH} \times 100 \rfloor$）の順方向・逆方向フラット CSR グラフを構築。
- **`dijkstra_sssp`（単一始点全頂点最短経路・16 クエリ）**: 16 組の始点・終点ペアに対し、早期終了なしで到達可能全頂点を確定する標準単一始点 Dijkstra（合計 `130,338` 頂点確定）＋最短経路ノード列の完全復元を実行。
- **`dijkstra_bidir`（点対点 双方向 Dijkstra・64 クエリ）**: 順方向 CSR・逆方向 CSR の両方から交互展開し、`(epoch << 32) | dist` パック状態配列によりクエリごとの $O(V)$ ゼロクリアを完全排除、厳密停止条件 $\text{top}_f + \text{top}_b \ge \mu$ で打ち切り、合流頂点から始点〜終点の完全最短経路を復元（64 クエリ中 59 件到達）。

すべての実行において、独立 JavaScript オラクルと最短距離・ホップ数・復元ノード列を完全照合する **28 個の境界ケース検証**（空グラフ・自己ループ・多重平行辺・ゼロ重み鎖・非連結成分・有向一方通行の非対称性・10 段階ダイヤモンド DAG・双方向探索で誤った早期終了が起きやすい長距離直接辺 vs 短距離多段迂回路・CRLF 空白行等）および 1 MiB コーパスの全 FNV-1a チェックサム一致検証が自動実行されます。

### 各言語実装における主なイディオム・高速化手法

| 言語 | ディレクトリ | 採用した言語固有イディオム・最適化 |
| --- | --- | --- |
| **Tsuzuri** | [dijkstra/tsuzuri](./dijkstra/tsuzuri) | `Bytes.find_from` SIMD 改行探索、2 のべき乗マスク Fibonacci ハッシュ表、64-bit パック CSR 辺 `((w << 32) \| dst)`、2 段トーナメント比較＋ホールシフト 4 分木ヒープ、64-bit パック `(epoch << 32) \| dist` 双方向状態配列、`Array.fill`・`@inline(always)`・`Bool.unlikely`（`unsafe` ゼロ） |
| **C (C11)** | [dijkstra/c](./dijkstra/c) | `restrict` ポインタ修飾、`memchr` SIMD 改行探索、2 のべき乗 Fibonacci ハッシュ表、64-bit パック CSR・4 分木トーナメントヒープ・64-bit エポックパック双方向探索 |
| **C++ (C++20)** | [dijkstra/cpp](./dijkstra/cpp) | `std::span<const uint8_t>`、`std::memchr`、`__restrict` ポインタ、`[[likely]]` / `[[unlikely]]`、`noexcept`、事前確保 `Scratch` 再利用 + 4 分木トーナメントヒープ |
| **Rust** | [dijkstra/rust](./dijkstra/rust) | `#![forbid(unsafe_code)]` 安全 Rust、単一パス高速 CSV 走査、`& mask` スライス添字による境界検査消去、`&data[c0..c0+4]` 固定幅スライスによる 4 子一括境界検査 4 分木ヒープ |
| **Zig (0.16)** | [dijkstra/zig](./dijkstra/zig) | 単一パス CSV 走査、`@memset`、`data[c0..][0..4]` 固定長スライス 4 分木トーナメントヒープ、64-bit パック CSR・双方向探索、`ReleaseSafe`（安全性検査維持） |
| **Go (1.27)** | [dijkstra/go](./dijkstra/go) | 単一パス CSV 走査、BCE ヒント `data[c0 : c0+4 : c0+4]`＋コールド末尾分離（`//go:noinline`）4 分木ヒープ、事前確保 `Scratch` によるクエリあたり GC 確保ゼロ化 |
| **C# (.NET 10)** | [dijkstra/csharp](./dijkstra/csharp) | `AllowUnsafeBlocks=false` 安全 C#、`ReadOnlySpan<byte>.IndexOf` ベクトル化改行探索、`AsSpan(c0, 4)` 境界検査集約、`AggressiveOptimization` + TieredPGO |
| **JavaScript** | [dijkstra/javascript](./dijkstra/javascript) | `Buffer.prototype.indexOf` ネイティブ探索、`Int32Array` / `Uint32Array` SoA フラット CSR、`Math.imul` 32-bit SMI Fibonacci ハッシュ・SMI 並列配列 4 分木ヒープ（`BigInt` ボクシング回避） |
| **Python 3** | [dijkstra/python](./dijkstra/python) | C 実装 `bytes.splitlines` / `split` / `dict` による高速 CSV 構築、C 拡張 `_heapq`（`heappush` / `heappop`）＋単一整数ビットパック `(dist << shift) \| node`、エポックスタンプ配列 |

### 最新実測スナップショット: `dijkstra`（Apple M1 Max / macOS arm64 / 1 MiB コーパス）

- **環境**: `tsuzuri 2026.12.14+stable.1`（`origin/main` `7530e6af`、SHA-256 `5c1df84c...`、PX05 ビルド再計測。処理速度・RSS・サイズは `tsuzuri 2026.12.10` / `59c13af5` 時点の既存値）、Apple Clang 21.0.0、`rustc 1.98.1`、`zig 0.16.0`（`ReleaseSafe`）、`go1.27.5`、.NET SDK `10.0.102`、Node.js `v20.19.6`、Python `3.14.7`（`cpu_mode: generic`）
- **入力**: 1,048,576 bytes（多階層都市道路網 CSV、`V=9,131` 頂点・`E=22,629` 有向辺、`sssp_visited=130,338`・`bidir_reachable=59/64`・全 FNV-1a チェックサム全言語完全一致）

#### 1. 処理速度（9 サンプル中央値）

| 言語 | `dijkstra_build` (ms) | Build (MiB/s) | `dijkstra_sssp` 16Q (ms) | SSSP (queries/s) | `dijkstra_bidir` 64Q (ms) | Bidir (queries/s) | 3種目幾何平均 (ms) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **Tsuzuri** | 0.816 | 1225.5 | 4.160 | 3846 | 5.469 | 11702 | 2.648 |
| **C** | 0.752 | 1329.8 | **3.895** | **4108** | **5.182** | **12350** | 2.476 |
| **C++** | **0.726** | **1376.9** | 3.909 | 4093 | 5.318 | 12036 | **2.472** |
| **Rust** | 0.846 | 1182.7 | 4.058 | 3943 | 5.419 | 11811 | 2.649 |
| **Zig** | 1.108 | 902.8 | 4.296 | 3724 | 5.989 | 10687 | 3.055 |
| **Go** | 1.131 | 883.9 | 8.733 | 1832 | 10.040 | 6374 | 4.629 |
| **C#** | 1.101 | 908.5 | 8.055 | 1986 | 9.383 | 6821 | 4.365 |
| **JavaScript** | 1.963 | 509.5 | 10.991 | 1456 | 14.032 | 4561 | 6.714 |
| **Python** | 21.684 | 46.1 | 94.807 | 169 | 146.742 | 436 | 67.068 |

#### 2. メモリ・SLOC・ビルド速度・バイナリサイズ（RSS 5 回中央値、ビルド 9 回中央値）

| 言語 | ピーク RSS: SSSP / Bidir (MiB) | コア SLOC / 全体 SLOC | リリース `-O3` ビルド (ms) | デバッグ `-O0` ビルド (ms) | 成果物サイズ (`-O3` / Strip) | コード `__text` (KB) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| **Tsuzuri** | 5.20 / 5.78 | 589 / 733 | 811.4（std・ランタイム warm） | 293.5（std・ランタイム warm、ウォーム ~32 ms） | 138.1 KB / 131.6 KB | 80.4 |
| **C** | **4.69 / 4.94** | 648 / 807 | 275.4 | 139.6 | **34.4 KB / 34.2 KB** | **9.8** |
| **C++** | 5.25 / 5.27 | 541 / 676 | 1259.3 | 1072.3 | 53.5 KB / 51.7 KB | 13.6 |
| **Rust** | 4.88 / 5.11 | 585 / 709 | 2789.2 | 287.2 | 472.7 KB / 380.9 KB | 245.7 |
| **Zig** | 5.78 / 5.77 | 610 / 780 | 7712.0 | 1818.9 | 499.1 KB / 250.0 KB | 297.2 |
| **Go** | 8.23 / 8.20 | 602 / 773 | 334.3 | 324.9 | 2456.1 KB / 1599.2 KB | 649.7 |
| **C#** | 43.19 / 43.72 | 571 / 708 | 993.6 | 1031.5 | 15.0 KB (.dll) | - |
| **JavaScript** | 38.70 / 41.27 | 522 / 637 | 46.2 (`--check`) | 0 (AOT不要) | 17.8 KB (script) | - |
| **Python** | 27.52 / 27.38 | **300 / 406** | 510.5 (`py_compile`) | 0 (AOT不要) | 12.8 KB (script) | - |

> ビルド時間の列は 2026-12-15 の PX05 再計測値（9 回中央値、コンパイラ `origin/main` `7530e6af` / `tsuzuri 2026.12.14+stable.1`、生データ `target/perf/PX05-after`）。旧値との差はハーネスのキャッシュ条件是正によるもので、コンパイラの高速化ではありません。

