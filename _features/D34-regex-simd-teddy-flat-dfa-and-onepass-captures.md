# D34: `std/Regex` の 2-byte SIMD Teddy・単語境界多肢プレフィルタ・32B 開始状態スキップ・平坦 `i32` DFA・One-Pass キャプチャ DFA

| 項目 | 内容 |
| --- | --- |
| ID | D34 |
| 分類 | 機能・性能（`std/Regex` 内部アルゴリズム層の刷新。[D27](_completed/D27-regex-hybrid-dfa-and-simd-prefilters.md) の後続） |
| 優先度 | P2（`algorithm/regex` で Blood 0.834 ms が示した 2-byte SIMD Teddy・単語境界多肢プレフィルタ・32B 開始状態スキップ・単一ロード平坦 `i32` DFA・One-Pass キャプチャ DFA を `std/Regex` に統合する） |
| 規模 | L |
| 依存 | [GD17](_completed/GD17-regex-nullable-loop-priority.md), [PR89](../_perfs/PR89-regex-captures-cost-behind-match.md), ([PR98](../_perfs/PR98-range-proof-length-aliases-heap-sift-and-32bit-div-parse.md)) |
| 後続 | [PW29](../_perfs/PW29-wave29-blood-benchmark-performance-and-incremental-check.md) |
| 関連 | [D27](_completed/D27-regex-hybrid-dfa-and-simd-prefilters.md)・[F20](_completed/F20-simd-saturating-minmax-and-swizzle.md)・[F23](_completed/F23-simd-alignr-and-256bit-lane-swizzle.md)・[PR84](../_perfs/PR84-regex-counted-empty-body-compile-time.md)・[PR90](../_perfs/PR90-regex-find-all-quadratic-docs.md) |
| 親 | [PW29](../_perfs/PW29-wave29-blood-benchmark-performance-and-incremental-check.md) |
| 状態 | todo |
| 起票 | 2026-12-25（Blood `v0.0.22` 横断ベンチマーク比較・HEAD `15d56e32` / `2026.12.22+stable.1` / Apple M1 Max / `generic` 計測と `std/Regex.tz` 監査から起票） |
| 承認 | 不要（`std/Regex` の公開 API・マッチ意味論・状態上限超過時の線形時間フォールバックを 100% 維持する内部刷新） |
| 主な影響ファイル | `std/Regex.tz`, `tests/regex.rs`, `docs/language/05-control-and-expressions.md`, `docs/benchmarks.md` |

## 目的

[D27](_completed/D27-regex-hybrid-dfa-and-simd-prefilters.md) で高速化された `std/Regex.tz` に残る 4 つの性能ギャップ（1-byte 集合スキャン、`\b(?:A|B|...)\b` でのプレフィルタ脱落、2 段ロード・16B 開始状態スキップの Byte DFA、PikeVM のみのキャプチャ抽出）を解消し、標準ライブラリ `std/Regex` 単体で Blood / Rust `regex` 以上のスループットを実現する。

## 現状

`algorithm/regex`（1 MiB、Apple M1 Max、`-O3 --cpu generic`）では Blood `0.0.22` が幾何平均 **0.834 ms**（`prefilter` 0.343 ms / `dfa` 2.725 ms / `captures` 0.622 ms）を記録した（`benchmarks/algorithm/regex/tsuzuri/RegexEngine.tz` は 1.117 ms）。`std/Regex.tz` には次の 4 点の明確なボトルネックが残っている。

1. **多肢リテラルが 1-byte `find_any_byte_in`（上限 8 種類）かつ `\b(?:L0|L1|...)\b` でプレフィルタ脱落**:
   - `extract_multi_literal`（`std/Regex.tz:1291-1410`）は単一アンカー位置で `distinct <= 8` のときしか効かず、`find_any_byte_in`（`std/Regex.tz:2924-3002`）は 1 バイト比較で偽陽性率が高い。
   - `build_fast_plan` / `extract_prefix_info`（`std/Regex.tz:1412-1479`）は先頭 `\b` 付きの多肢選択を認識せず、`\b(?:ERROR|WARN|FATAL|CRITICAL|TIMEOUT|REFUSED)\b` が **SIMD プレフィルタなしの mode-2 Byte DFA** へ落ちる。
   - UTF-16 `fast_find_utf16`（`std/Regex.tz:3947-3963`）の `FAST_MULTI_LITERAL` もスカラー `O(n * k)` 走査。
2. **開始状態スキップが構文上の先頭クラス限定・16B・2 比較**:
   - `find_ascii_class_bytes`（`std/Regex.tz:3005-3071`）は `PRE_ASCII_FIRST_CLASS` 限定で `i8ux16` の `ge &&& le`（2 比較 + AND）を使う。NFA 開始状態 ε 閉包からの範囲導出と 32B 符号なし減算 `(chunk - lo) <= (hi - lo)` スキップを持たない。
3. **Byte DFA 内側ループが 2 段依存ロード（`dfa_byte_class[b]` → `Vec<i64>` 遷移表）**:
   - `eager_fwd_bytes` / `lazy_fwd_bytes`（`std/Regex.tz:3129-3316`）は 1 バイトごとに `i32` クラス表ロード → `i64` 遷移表ロードの 2 ロードを行う。Blood の平坦 2 冪 `i32` 遷移表（`ftrans[(state | b) & DFA_MASK]`）は前方 **9 命令/byte**・単一ロード。
4. **One-Pass キャプチャ DFA の欠如**:
   - [PR89](../_perfs/PR89-regex-captures-cost-behind-match.md) は PikeVM が一致末尾より後を読まないように直すが、ログ解析等の曖昧性のないパターンに対する `O(match_len)`・スレッドキューゼロの One-Pass キャプチャ DFA は未実装。

## 進め方

[GD17](_completed/GD17-regex-nullable-loop-priority.md) および [PR89](../_perfs/PR89-regex-captures-cost-behind-match.md) の後に着手し、[PR98](../_perfs/PR98-range-proof-length-aliases-heap-sift-and-32bit-div-parse.md) の長さエイリアス範囲証明を活用する。

1. **2-byte ニブルマスク SIMD Teddy＋`\b` 多肢プレフィルタ＋UTF-16 高速化**:
   - `find_multi_lit_bytes` を `Simd.swizzle`（16B）/ `Simd.swizzle_lanes16`（32B）による 2-byte Teddy（最大 8 バケット・64 リテラル以上対応）へ置き換える。
   - `extract_prefix_info` / `build_fast_plan` が先頭 `\b`・`^`・`\A` 越しの多肢リテラルを認識するようにする。
   - `fast_find_utf16` の `FAST_MULTI_LITERAL` にも 16-bit SIMD プレフィルタを導入する。
2. **NFA 開始 ε 閉包導出の 32B 開始状態スキップ**:
   - `<= 3` 範囲のとき先頭 1 バイトのスカラー即判定＋`i8ux32` の `(chunk - lo) <= (hi - lo)` スキップを行う。
3. **平坦 2 冪 `i32` Lazy DFA**:
   - 状態数・メモリ上限内で `ftrans[(state | b) & DFA_MASK]`（単一 `i32` ロード・前処理済み状態 ID・境界マスク付き）の高速ループを導入し、上限超過時は従来のクラス圧縮テーブル／線形時間 NFA へ安全にフォールバックする。
4. **アンカー付き One-Pass キャプチャ DFA**:
   - 曖昧性のないキャプチャパターンをコンパイル時に検出して `O(match_len)` 単一テーブル走査を実行し、非適合時は [PR89](../_perfs/PR89-regex-captures-cost-behind-match.md) の有界 PikeVM へフォールバックする。

## 受け入れ条件

- [ ] `std/Regex.tz` の既存テスト全件（空マッチ前進・CRLF・Unicode・不正 UTF-8・DFA 状態上限フォールバック）と [GD17](_completed/GD17-regex-nullable-loop-priority.md)・[PR89](../_perfs/PR89-regex-captures-cost-behind-match.md) の回帰テストが完全一致で通過する。
- [ ] `\b(?:ERROR|WARN|FATAL|CRITICAL|TIMEOUT|REFUSED)\b` が 2-byte SIMD Teddy プレフィルタ経由になり、32B 開始状態スキップ・平坦 `i32` DFA・One-Pass キャプチャが `tests/regex.rs`（native・wasm32 `-O0` / `-O3`）で検証される。
- [ ] 1 MiB コーパス上の実測を `docs/benchmarks.md` に記録する（共有 CI には速度閾値を置かない）。
