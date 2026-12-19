# アルゴリズム比較ベンチマーク (`benchmarks/algorithm`)

実世界の中規模アルゴリズム実装を通じ、**Tsuzuri（命令型最適化版および純粋関数型版 `Tsuzuri (FP)`）・C・C++・Rust・Zig・Go・C#・JavaScript・Python** の 9 言語・10 実装を以下の **5 観点** で横断比較するベンチマークスイートです。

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
| **Tsuzuri (FP)** | [deflate/tsuzuri_fp](./deflate/tsuzuri_fp) | コア実装で `let mut`・`ref mut`・`while`・`for`・`break`・`continue`・`return` ゼロの純粋関数型実装。`union Token` / `DecodeEntry` 代数的データ型、パイプライン（`\|>`）＋ `Iter.fold`・`Array.init`・`Result` CE、末尾再帰（`def rec` / `let rec`）による不変ビットストリーム・LZ77・カノニカル Huffman 符号化／展開 |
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

- **環境**: `tsuzuri 2026.12.14+stable.1`（`Tsuzuri`・`Tsuzuri (FP)` の 2 行は 2026-12-20 Wave 6 `PW06-after`、`dirty: false`、SHA-256 `44aa41c3…`、開発構成 Apple `ld`、生データ `target/perf/PW06-after`。他の 8 言語は 2026-12-16 Wave 4 `PW04-after` の値で、再計測していません）、Apple Clang 21.0.0、`rustc 1.98.1`、`zig 0.16.0`（`ReleaseSafe`）、`go1.27.5`、.NET SDK `10.0.102`、Node.js `v20.19.6`、Python `3.14.7`（`cpu_mode: generic`）
- **入力**: 1,048,576 bytes（JSON ログ・ソースコード・周期バイナリレコード・高エントロピー領域の複合コーパス、正規圧縮ストリーム 194,181 B）

### 1. 処理速度（9 サンプル中央値）

| 言語 | `compress_fast` (ms) | Fast (MiB/s) | `compress_default` (ms) | Default (MiB/s) | `decompress` (ms) | Inflate (MiB/s) | 3種目幾何平均 (ms) | 圧縮後サイズ (Fast / Default) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **Tsuzuri** | 2.064 | 484.5 | 9.168 | 109.1 | 0.883 | 1132.5 | 2.557 | 230,360 / 204,610 B |
| **Tsuzuri (FP)** | 2.438 | 410.2 | 11.142 | 89.8 | 1.193 | 838.2 | 3.188 | 230,360 / 204,610 B |
| **C** | 2.233 | 447.8 | 9.042 | 110.6 | **0.843** | **1186.2** | 2.572 | 230,360 / 204,610 B |
| **C++** | 2.022 | 494.5 | **8.888** | **112.5** | 0.846 | 1182.1 | **2.477** | 230,360 / 204,610 B |
| **Rust** | **1.903** | **525.5** | 9.002 | 111.1 | 0.941 | 1062.8 | 2.526 | 230,360 / 204,610 B |
| **Zig** | 2.388 | 418.7 | 9.326 | 107.2 | 0.854 | 1171.2 | 2.669 | 230,360 / 204,610 B |
| **Go** | 3.230 | 309.6 | 11.027 | 90.7 | 0.951 | 1052.0 | 3.235 | 230,360 / 204,610 B |
| **C#** | 2.941 | 340.0 | 11.009 | 90.8 | 0.975 | 1025.6 | 3.160 | 230,360 / 204,610 B |
| **JavaScript** | 4.690 | 213.2 | 14.618 | 68.4 | 2.023 | 494.4 | 5.176 | 230,360 / 204,610 B |
| **Python** | 207.619 | 4.8 | 844.152 | 1.2 | 58.485 | 17.1 | 217.225 | 230,360 / 204,610 B |

### 2. メモリ・SLOC・ビルド速度・バイナリサイズ（RSS 9 回中央値、ビルド 9 回中央値）

| 言語 | ピーク RSS: 圧縮 / 展開 (MiB) | コア SLOC / 全体 SLOC | リリース `-O3` ビルド (ms) | デバッグ `-O0` ビルド (ms) | 成果物サイズ (`-O3` / Strip) | コード `__text` (KB) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| **Tsuzuri** | 3.28 / 3.08 | 829 / 955 | 817.5（std・ランタイム warm、PB49） | 251.1（std・ランタイム warm、ウォーム ~21 ms） | 121.3 KB / 115.6 KB | 68.6 |
| **Tsuzuri (FP)** | 3.81 / 4.38 | 860 / 1010 | 1110.5（std・ランタイム warm） | 435.3（std・ランタイム warm） | 139.6 KB / 132.2 KB | 82.8 |
| **C** | **3.06 / 2.88** | 836 / 971 | 830.5 | 144.6 | **50.8 KB / 50.1 KB** | **18.4** |
| **C++** | 4.11 / 2.92 | 795 / 924 | 1383.8 | 1125.0 | 72.0 KB / 69.3 KB | 22.6 |
| **Rust** | 3.23 / 3.05 | 1085 / 1241 | 2842.3 | 335.5 | 488.8 KB / 396.9 KB | 259.7 |
| **Zig** | 4.23 / 3.05 | 926 / 1082 | 7250.7 | 1677.3 | 498.5 KB / 266.0 KB | 299.0 |
| **Go** | 5.78 / 5.52 | 1018 / 1177 | 431.5 | 372.1 | 2490.5 KB / 1631.9 KB | 661.4 |
| **C#** | 42.55 / 42.03 | 891 / 1006 | 1013.7 | 1024.1 | 21.0 KB (.dll) | - |
| **JavaScript** | 43.14 / 39.70 | **764 / 866** | 47.0 (`--check`) | 0 (AOT不要) | 29.9 KB (script) | - |
| **Python** | 24.27 / 20.61 | 832 / 955 | 644.5 (`py_compile`) | 0 (AOT不要) | 33.4 KB (script) | - |

> 2026-12-20 Wave 6 `PW06-after`（Apple `ld` 開発構成、`dirty: false`、SHA-256 `44aa41c3…`、生データ `target/perf/PW06-after`）は、`Tsuzuri` と `Tsuzuri (FP)` の 2 行だけです。他の 8 言語は Wave 4 `PW04-after` の値です。Wave 6（`PR61`〜`PR66`）の前後（`PW06-before` → `PW06-after`、同じ計測機・静かな時間）で、`Tsuzuri (FP)` の幾何平均は `3.433 → 3.188 ms`（−7.1%）、`compress_fast` は `2.884 → 2.438 ms`（−15.5%）、1 サンプルあたりの実行命令数は `164.32 M → 149.87 M`（−8.8%）に減り、FP と命令型の時間の比は `1.35 → 1.25` になりました。命令型は実行命令数が変わらず（113.49 M）、時間の差（`2.540 → 2.557 ms`、+0.7%）は計測のゆらぎです。ビルド時間は、同じ処理をする命令型でも before と after で 18〜25% 違う（ビルドの実行命令数は同じ）ので、判定に使いません（[docs/benchmarks.md](../../docs/benchmarks.md#ビルド時間の計測条件) の Wave 6 の記録）。`Tsuzuri (FP)` の Strip サイズ 132.2 KB は、Wave 4 の記録値 116.1 KB より大きく、増えたのは Wave 6 の前の `main` の時点です（原因は調べていません。Wave 6 の前後では変わりません）。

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
| **Tsuzuri (FP)** | [regex/tsuzuri_fp](./regex/tsuzuri_fp) | コア実装で `let mut`・`ref mut`・`while`・`for`・`break`・`continue`・`return` ゼロの純粋関数型実装。代数的データ型（`union Ast` / `Prefilter` / `DfaTarget` / `OnePassTrans`）、パターンマッチ＋`Iter` パイプライン・線形所有 `DfaCache` 状態スレッディングによる Lazy DFA・OnePass DFA・PikeVM 実装 |
| **C (C11)** | [regex/c](./regex/c) | `restrict` ポインタ修飾、ARM NEON (`vqtbl1q_u8`) / x86 SSSE3 (`_mm_shuffle_epi8`) による 16 バイト Teddy & 初期範囲スキップ、`memchr` / `memcmp`、事前確保スクラッチバッファによるホットループ `malloc` ゼロ |
| **C++ (C++20)** | [regex/cpp](./regex/cpp) | `consteval` 文字クラス・ニブル表生成、`std::span<const uint8_t>`、`[[likely]]` / `[[unlikely]]`、NEON / SSSE3 16 レーン SIMD スキップ、再利用 `Scratch` 構造体 + `noexcept` |
| **Rust** | [regex/rust](./regex/rust) | `#![forbid(unsafe_code)]` 安全 Rust、`const fn` テーブル生成、スライスイテレータによる SIMD 化バイト探索、8 レーン展開 2-byte ビットマスクフィルタ、固定長パワーオブ 2 配列マスク（`& 0xFFFF`）による境界検査消去 Lazy DFA + OnePass |
| **Zig (0.16)** | [regex/zig](./regex/zig) | `comptime` テーブル構築、`@Vector(16, u8)` ポータブル SIMD による初期範囲・2-byte フィルタ、`std.mem.indexOfScalarPos` / `indexOfPos`、`ReleaseSafe`（安全性検査維持） |
| **Go (1.27)** | [regex/go](./regex/go) | `bytes.Index` / `bytes.IndexByte`（ランタイムアセンブリ SIMD）によるリテラル・アンカー探索、固定長配列 `& 0xFFFF` マスク添字 Lazy DFA、事前確保 `Scratch` による GC アロケーションゼロ化 |
| **C# (.NET 10)** | [regex/csharp](./regex/csharp) | `AllowUnsafeBlocks=false` 安全 C#、`ReadOnlySpan<byte>`、`System.Buffers.SearchValues<byte>`（ランタイム自動ベクトル化プリフィルタ）、`stackalloc` スロット退避、TieredPGO |
| **JavaScript** | [regex/javascript](./regex/javascript) | 組み込み `RegExp` 不使用、`Int32Array` / `Uint8Array` フラット状態遷移表、`Buffer.prototype.indexOf` ネイティブ部分列探索、32-bit SMI ビットマスク OnePass（`BigInt` 不使用） |
| **Python 3** | [regex/python](./regex/python) | 標準 `re` モジュール不使用、`bytes.find` による C レベル高速プリフィルタ／アンカースキップ、1 次元 `list[int]` フラット遷移表 Lazy DFA + OnePass、ローカル変数束縛最適化 |

### 最新実測スナップショット: `regex`（Apple M1 Max / macOS arm64 / 1 MiB コーパス）

- **環境**: `tsuzuri 2026.12.14+stable.1`（`Tsuzuri`・`Tsuzuri (FP)` の 2 行は、処理速度・RSS・ビルド・サイズとも 2026-12-20 Wave 6 `PW06-after` の単一実行、`dirty: false`、SHA-256 `44aa41c3…`、開発構成 Apple `ld`、生データ `target/perf/PW06-after`。他の 8 言語の処理速度は Wave 1 独立 3 試行 `PW01-after`・`PW01-regex-t2`・`t3`、RSS・ビルド・サイズは Wave 4 `PW04-after`）、Apple Clang 21.0.0、`rustc 1.98.1`、`zig 0.16.0`（`ReleaseSafe`）、`go1.27.5`、.NET SDK `10.0.102`、Node.js `v20.19.6`、Python `3.14.7`（`cpu_mode: generic`）
- **入力**: 1,048,576 bytes（構造化ログ・URL/メール・コード設定・IPv4 エンドポイント・UTF-8 テキストの複合コーパス、一致数 `2,151 / 24,407 / 2,616`・FNV-1a チェックサム全言語完全一致）

#### 1. 処理速度（他の 8 言語は独立 3 試行 × 9 サンプルの中央値と最小〜最大、`Tsuzuri`・`Tsuzuri (FP)` は Wave 6 の単一実行の 9 サンプル中央値）

| 言語 | `regex_prefilter` (ms) | Prefilter (MiB/s) | `regex_dfa` (ms) | DFA (MiB/s) | `regex_captures` (ms) | Captures (MiB/s) | 3種目幾何平均 (ms) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **Tsuzuri** | 0.462 | 2164.5 | 2.997 | 333.7 | 0.494 | 2024.3 | 0.881 |
| **Tsuzuri (FP)** | 0.600 | 1666.7 | 4.636 | 215.7 | 0.602 | 1661.1 | 1.187 |
| **C** | 0.500 (0.499〜0.677) | 2000.0 | 2.473 (2.399〜2.730) | 404.4 | 0.516 (0.491〜0.518) | 1938.0 | 0.853 (0.847〜0.984) |
| **C++** | 0.496 (0.436〜0.597) | 2015.6 | 2.489 (2.460〜2.655) | 401.8 | 0.501 (0.498〜0.514) | 1996.3 | 0.850 (0.813〜0.934) |
| **Rust** | 0.799 (0.795〜0.877) | 1250.8 | 2.982 (2.958〜3.052) | 335.4 | 0.755 (0.754〜0.793) | 1325.0 | 1.236 (1.210〜1.264) |
| **Zig** | 0.913 (0.752〜1.035) | 1095.8 | 2.824 (2.762〜2.947) | 354.1 | 0.518 (0.503〜0.520) | 1930.3 | 1.103 (1.025〜1.153) |
| **Go** | 0.764 (0.755〜0.780) | 1308.6 | 3.539 (3.488〜3.549) | 282.6 | 0.545 (0.543〜0.545) | 1835.6 | 1.138 (1.134〜1.140) |
| **C#** | 1.332 (1.331〜1.384) | 750.8 | 3.864 (3.859〜3.872) | 258.8 | 0.555 (0.548〜0.573) | 1802.6 | 1.433 (1.414〜1.437) |
| **JavaScript** | 2.291 (2.275〜2.307) | 436.6 | 4.726 (4.711〜4.787) | 211.6 | 0.956 (0.950〜0.961) | 1045.7 | 2.176 (2.175〜2.194) |
| **Python** | 17.717 (17.695〜17.719) | 56.4 | 98.057 (97.444〜98.079) | 10.2 | 20.189 (20.171〜20.267) | 49.5 | 32.720 (32.657〜32.778) |

> **DFA 遷移表の引き方の差異**: C・C++ はマスクも境界検査もなしで表を引き（`regex_engine.c:1728`・`regex_engine.cpp:1314`）、ほかの 7 実装は `& DFA_MASK` でマスクする。`regex_dfa` は同じ仕事ではない。
> 他の 8 言語は 2026-12-15 Wave 1 独立 3 試行（言語順序を変えた 3 試行、`target/perf/PW01-after`・`PW01-regex-t2`・`t3`）の値です。`Tsuzuri`・`Tsuzuri (FP)` は 2026-12-20 Wave 6 `PW06-after` の単一実行（9 サンプル中央値）で、3 試行の幅がないので、太字（全 9 言語と 3 試行の幅が重ならない厳密 1 位）を付けず、順位を主張しません（記録の規約 4）。`Tsuzuri` の Wave 1 の 3 試行値（幾何平均 0.817 ms、`regex_prefilter` 0.365 ms）との差は、0.5 ms 未満の `regex_prefilter` が同じ実行ファイルでも実行ごとに 10〜35% 動くためです。Wave 6 の before 計測（`PW06-before`）は、幾何平均 0.828 ms・`regex_prefilter` 0.390 ms でした。命令型の実行命令数は Wave 6 の前後で変わりません（31.49 M → 31.50 M）。

#### 2. メモリ・SLOC・ビルド速度・バイナリサイズ（RSS 9 回中央値、ビルド 9 回中央値）

| 言語 | ピーク RSS: DFA / Captures (MiB) | コア SLOC / 全体 SLOC | リリース `-O3` ビルド (ms) | デバッグ `-O0` ビルド (ms) | 成果物サイズ (`-O3` / Strip) | コード `__text` (KB) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| **Tsuzuri** | 3.56 / 3.75 | 1512 / 1684 | 1034.1（std・ランタイム warm） | 321.8（std・ランタイム warm、ウォーム ~21 ms） | 138.9 KB / 132.2 KB | 95.8 |
| **Tsuzuri (FP)** | 4.25 / **3.42** | 1614 / 1785 | 1758.3（std・ランタイム warm） | 461.7（std・ランタイム warm） | 172.8 KB / 164.5 KB | 127.0 |
| **C** | **2.92 / 2.98** | 1832 / 2010 | 494.7 | 218.7 | **67.4 KB / 66.7 KB** | **31.2** |
| **C++** | 3.27 / 3.41 | 1428 / 1591 | 1728.3 | 1249.6 | 73.8 KB / 68.1 KB | 42.5 |
| **Rust** | 3.47 / 3.63 | 1539 / 1682 | 2796.7 | 350.6 | 490.9 KB / 397.1 KB | 269.5 |
| **Zig** | 3.80 / 3.95 | 1513 / 1711 | 7491.0 | 1785.3 | 790.3 KB / 538.5 KB | 322.0 |
| **Go** | 6.08 / 6.13 | 1859 / 2055 | 412.1 | 382.3 | 2539.0 KB / 1664.6 KB | 678.9 |
| **C#** | 43.45 / 43.17 | 1412 / 1559 | 1037.6 | 1038.2 | 33.5 KB (.dll) | - |
| **JavaScript** | 38.92 / 38.59 | **1070 / 1186** | 50.1 (`--check`) | 0 (AOT不要) | 45.1 KB (script) | - |
| **Python** | 22.20 / 22.28 | 1109 / 1235 | 512.7 (`py_compile`) | 0 (AOT不要) | 45.4 KB (script) | - |

> 2026-12-20 Wave 6 `PW06-after`（Apple `ld` 開発構成、`dirty: false`、SHA-256 `44aa41c3…`、生データ `target/perf/PW06-after`）は、`Tsuzuri` と `Tsuzuri (FP)` の 2 行だけです。他の 8 言語は Wave 4 `PW04-after` の値です。Wave 6（`PR61`〜`PR66`）の前後（`PW06-before` → `PW06-after`、同じ計測機・静かな時間）で、`Tsuzuri (FP)` の幾何平均は `1.654 → 1.187 ms`（−28.2%）、`regex_dfa` は `9.765 → 4.636 ms`、`regex_captures` は `1.006 → 0.602 ms`、1 サンプルあたりの実行命令数は `95.84 M → 42.52 M`（−55.6%）、Strip サイズは `201,448 → 168,424 B`（−16.4%）に縮みました。FP と命令型の時間の比は `2.00 → 1.35`（9 サンプルの 2 回の計測で 1.22 と 1.35、41 サンプル 4 回の定常値は 1.11〜1.21）、実行命令数の比は `3.04 → 1.35` です。ビルド時間は、同じ処理をする命令型でも before と after で 9% 違う（ビルドの実行命令数は同じ）ので、判定に使いません（[docs/benchmarks.md](../../docs/benchmarks.md#ビルド時間の計測条件) の Wave 6 の記録）。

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
| **Tsuzuri (FP)** | [dijkstra/tsuzuri_fp](./dijkstra/tsuzuri_fp) | コア実装で `let mut`・`ref mut`・`while`・`for`・`break`・`continue`・`return` ゼロの純粋関数型実装。`Iter.lines_bytes \|> Iter.skip 1 \|> Iter.fold` 宣言的 CSV パイプライン＋`Maybe` CE（`Bytes.find_from` / `Bytes.read_i64`）、標準 `HashMap.try_insert`・`Array.scan` CSR 累積和・`PriorityQueue`（4 分木トーナメント所有操作）・線形所有 64-bit エポックパック `SearchScratch`＋末尾再帰 SSSP／双方向探索（コア **384 SLOC**） |
| **C (C11)** | [dijkstra/c](./dijkstra/c) | `restrict` ポインタ修飾、`memchr` SIMD 改行探索、2 のべき乗 Fibonacci ハッシュ表、64-bit パック CSR・4 分木トーナメントヒープ・64-bit エポックパック双方向探索 |
| **C++ (C++20)** | [dijkstra/cpp](./dijkstra/cpp) | `std::span<const uint8_t>`、`std::memchr`、`__restrict` ポインタ、`[[likely]]` / `[[unlikely]]`、`noexcept`、事前確保 `Scratch` 再利用 + 4 分木トーナメントヒープ |
| **Rust** | [dijkstra/rust](./dijkstra/rust) | `#![forbid(unsafe_code)]` 安全 Rust、単一パス高速 CSV 走査、`& mask` スライス添字による境界検査消去、`&data[c0..c0+4]` 固定幅スライスによる 4 子一括境界検査 4 分木ヒープ |
| **Zig (0.16)** | [dijkstra/zig](./dijkstra/zig) | 単一パス CSV 走査、`@memset`、`data[c0..][0..4]` 固定長スライス 4 分木トーナメントヒープ、64-bit パック CSR・双方向探索、`ReleaseSafe`（安全性検査維持） |
| **Go (1.27)** | [dijkstra/go](./dijkstra/go) | 単一パス CSV 走査、BCE ヒント `data[c0 : c0+4 : c0+4]`＋コールド末尾分離（`//go:noinline`）4 分木ヒープ、事前確保 `Scratch` によるクエリあたり GC 確保ゼロ化 |
| **C# (.NET 10)** | [dijkstra/csharp](./dijkstra/csharp) | `AllowUnsafeBlocks=false` 安全 C#、`ReadOnlySpan<byte>.IndexOf` ベクトル化改行探索、`AsSpan(c0, 4)` 境界検査集約、`AggressiveOptimization` + TieredPGO |
| **JavaScript** | [dijkstra/javascript](./dijkstra/javascript) | `Buffer.prototype.indexOf` ネイティブ探索、`Int32Array` / `Uint32Array` SoA フラット CSR、`Math.imul` 32-bit SMI Fibonacci ハッシュ・SMI 並列配列 4 分木ヒープ（`BigInt` ボクシング回避） |
| **Python 3** | [dijkstra/python](./dijkstra/python) | C 実装 `bytes.splitlines` / `split` / `dict` による高速 CSV 構築、C 拡張 `_heapq`（`heappush` / `heappop`）＋単一整数ビットパック `(dist << shift) \| node`、エポックスタンプ配列 |

### 最新実測スナップショット: `dijkstra`（Apple M1 Max / macOS arm64 / 1 MiB コーパス）

- **環境**: `tsuzuri 2026.12.14+stable.1`（`Tsuzuri`・`Tsuzuri (FP)` の 2 行は 2026-12-20 Wave 6 `PW06-after`、`dirty: false`、SHA-256 `44aa41c3…`、開発構成 Apple `ld`、生データ `target/perf/PW06-after`。他の 8 言語は 2026-12-16 Wave 4 `PW04-after` の値で、再計測していません）、Apple Clang 21.0.0、`rustc 1.98.1`、`zig 0.16.0`（`ReleaseSafe`）、`go1.27.5`、.NET SDK `10.0.102`、Node.js `v20.19.6`、Python `3.14.7`（`cpu_mode: generic`）
- **入力**: 1,048,576 bytes（多階層都市道路網 CSV、`V=9,131` 頂点・`E=22,629` 有向辺、`sssp_visited=130,338`・`bidir_reachable=59/64`・全 FNV-1a チェックサム全言語完全一致）

#### 1. 処理速度（9 サンプル中央値）

| 言語 | `dijkstra_build` (ms) | Build (MiB/s) | `dijkstra_sssp` 16Q (ms) | SSSP (queries/s) | `dijkstra_bidir` 64Q (ms) | Bidir (queries/s) | 3種目幾何平均 (ms) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **Tsuzuri** | 1.231 | 812.3 | 4.326 | 3699 | 5.477 | 11685 | 3.078 |
| **Tsuzuri (FP)** | 2.337 | 427.9 | 5.565 | 2875 | 7.600 | 8421 | 4.624 |
| **C** | **0.735** | **1360.5** | 3.908 | 4094 | 5.147 | 12434 | **2.454** |
| **C++** | 0.778 | 1284.6 | **3.726** | **4294** | **5.130** | **12475** | 2.460 |
| **Rust** | 0.966 | 1035.2 | 4.122 | 3882 | 5.398 | 11856 | 2.780 |
| **Zig** | 1.082 | 924.1 | 4.145 | 3860 | 5.525 | 11584 | 2.915 |
| **Go** | 1.139 | 877.7 | 8.926 | 1792 | 10.261 | 6237 | 4.708 |
| **C#** | 1.097 | 911.9 | 8.145 | 1964 | 9.432 | 6785 | 4.384 |
| **JavaScript** | 2.219 | 450.7 | 11.105 | 1441 | 14.097 | 4540 | 7.029 |
| **Python** | 21.934 | 45.6 | 96.118 | 166 | 153.386 | 417 | 68.639 |

#### 2. メモリ・SLOC・ビルド速度・バイナリサイズ（RSS 9 回中央値、ビルド 9 回中央値）

| 言語 | ピーク RSS: SSSP / Bidir (MiB) | コア SLOC / 全体 SLOC | リリース `-O3` ビルド (ms) | デバッグ `-O0` ビルド (ms) | 成果物サイズ (`-O3` / Strip) | コード `__text` (KB) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| **Tsuzuri** | 5.19 / 5.77 | 589 / 733 | 627.4（std・ランタイム warm） | 245.2（std・ランタイム warm、ウォーム ~32 ms） | 105.3 KB / 99.4 KB | 64.0 |
| **Tsuzuri (FP)** | 4.84 / 5.08 | 384 / 542 | 840.4（std・ランタイム warm） | 323.2（std・ランタイム warm） | 123.6 KB / 115.6 KB | 76.8 |
| **C** | **4.69 / 4.94** | 648 / 807 | 259.4 | 134.1 | **34.4 KB / 34.2 KB** | **9.8** |
| **C++** | 5.25 / 5.25 | 541 / 676 | 1210.2 | 1045.4 | 53.5 KB / 51.7 KB | 13.6 |
| **Rust** | 4.88 / 5.11 | 585 / 709 | 2666.4 | 257.2 | 472.7 KB / 380.9 KB | 245.7 |
| **Zig** | 5.78 / 5.78 | 610 / 780 | 7435.3 | 1745.5 | 499.1 KB / 250.0 KB | 297.2 |
| **Go** | 8.00 / 8.13 | 602 / 773 | 278.8 | 272.8 | 2456.1 KB / 1599.2 KB | 649.7 |
| **C#** | 43.23 / 43.72 | 571 / 708 | 968.3 | 946.9 | 15.0 KB (.dll) | - |
| **JavaScript** | 38.59 / 41.44 | 522 / 637 | 49.1 (`--check`) | 0 (AOT不要) | 17.8 KB (script) | - |
| **Python** | 27.53 / 27.61 | **300 / 406** | 376.0 (`py_compile`) | 0 (AOT不要) | 12.8 KB (script) | - |

> 2026-12-20 Wave 6 `PW06-after`（Apple `ld` 開発構成、`dirty: false`、SHA-256 `44aa41c3…`、生データ `target/perf/PW06-after`）は、`Tsuzuri` と `Tsuzuri (FP)` の 2 行だけです。他の 8 言語は Wave 4 `PW04-after` の値です。Wave 6（`PR61`〜`PR66`）の前後（`PW06-before` → `PW06-after`、同じ計測機・静かな時間）で、`Tsuzuri (FP)` の幾何平均は `4.944 → 4.624 ms`（−6.5%）、`dijkstra_build` は `2.887 → 2.337 ms`（−19.1%）、1 サンプルあたりの実行命令数は `128.43 M → 126.06 M`（−1.8%）に減り、FP と命令型の時間の比は `1.76 → 1.50` になりました。FP の幾何平均 4.624 ms は Go 4.708 ms と同等（差 1.8%）で、C# 4.384 ms より大きく、JavaScript 7.029 ms より小さい値です。ピーク RSS は `4.84 / 5.08 MiB` で、命令型（5.19 / 5.77 MiB）と Rust（4.88 / 5.11 MiB）より小さい値です。命令型の `dijkstra_build`（1 ms 前後）は 1.231 ms と測れ、`PW06-before` の 0.908 ms、Wave 4 の記録値 0.922 ms より高くなりました。命令型の実行命令数は変わらず（79.62 M → 79.49 M）、1 ms 未満の種目は同じ実行ファイルでも実行ごとに 10〜35% 動くので、計測のゆらぎとして扱います。ビルド時間は、同じ処理をする命令型でも before と after で 10〜15% 違う（ビルドの実行命令数は同じ）ので、判定に使いません（[docs/benchmarks.md](../../docs/benchmarks.md#ビルド時間の計測条件) の Wave 6 の記録）。`--strip` の 99.4 KB（100 KB 未満）は、Wave 6 の前後で変わりません。

