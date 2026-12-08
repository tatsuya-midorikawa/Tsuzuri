# PR24: 動的ビットマスク上界証明・`else` 枝否定条件接続・`Vec`／文字列添字への境界検査除去拡張

| 項目 | 内容 |
| --- | --- |
| ID | PR24 |
| 分類 | 実行速度（フロントエンド境界検査除去の対象型・制御枝・動的 2 冪テーブルへの拡張） |
| 優先度 | P1（`unsafe` 添字を導入せずに 2 冪サイズの実行時構築 DFA 遷移表・ハッシュ表・文字列スキャナの内側境界検査をゼロにする） |
| 規模 | M |
| 依存 | [F12](../../_features/_completed/F12-bounds-check-elimination.md), [PR02](PR02-integer-ranges.md), [PR10](PR10-bounds-check-assert-mask-and-field-length.md), ([PR15](PR15-loop-slack-margin-bounds-proofs.md)) |
| 後続 | – |
| 関連 | [PR09](PR09-collection-length-nonnegative-facts.md), [PR14](../PR14-const-array-length-facts-and-static-indexing.md), [A20](../../_features/_completed/A20-effect-summary-and-checked-attributes.md) |
| 状態 | done（2026-12-08） |
| 起票 | 2026-12-07（`roc-regex` を参考にした正規表現 DFA ループの境界検査分析と `src/ranges.rs`・`src/llvm/emitter_expr.rs` 精査から起票） |
| 承認 | 不要（トラップの有無・種類・位置を一切変えない健全な証明規則と対象コレクションの拡張） |
| 改善する劣位 | (1) 実行時サイズに合わせた変数マスク `table[x & mask]` が PR10（定数マスクのみ）で証明できない。(2) `enter_else_condition` が emitter から呼ばれておらずガード反転 `if i < 0 \|\| i >= xs.length then ... else xs[i]` で検査が残る。(3) `string`・`utf8string`・`Vec` の添字が `ranges.rs` の対象外になっている |
| 主な影響ファイル | `src/ranges.rs`, `src/ranges_flow.rs`, `src/ranges_intervals.rs`, `src/interval.rs`, `src/llvm/emitter_expr.rs`, `src/llvm_frame.rs`, `src/kg/sites.rs`, `tests/bounds_checks.rs`, `docs/architecture/05-llvm-wasm-and-abi.md` |
| 計測対象 | 実行時構築 2 冪 DFA 遷移表・ハッシュ表プローブ・`utf8string`／`string`／`Vec` スキャンループの `-O3`・`-O0`・WASM 実行時間と残存境界検査数 |

## 目的

[PR10](PR10-bounds-check-assert-mask-and-field-length.md)（定数マスク `x & C` と `assert` 伝播）および [PR15](PR15-loop-slack-margin-bounds-proofs.md)（`pos + K <= xs.length` スラック証明）と重複しない残りの 3 つの構造的盲点を塞ぎ、Tsuzuri の「`unsafe`／unchecked 添字は入れず、証明で境界検査を消す」方針を実用データ構造の全域へ行き届かせる。

1. **動的（実行時ローカル変数）ビットマスク `expr & mask` の上界証明**: 実行時の要素数・状態数に応じて確保された 2 冪テーブル（DFA 遷移表やオープンアドレスハッシュ表）で境界検査ゼロを実現する。
2. **`if` の `else` 枝における否定条件事実の LLVM コード生成への接続**: すでに `@no_trap` 効果検査（A20）向けに実装済みの `RangeFacts::enter_else_condition` を emitter にも適用する。
3. **`string`・`utf8string`・長さ不変 `Vec<T>` 添字への境界検査除去の適用**。

## 現状

1. **動的サイズの DFA／ハッシュ表における定数マスクの限界（`roc-regex` が断念したレバー）**:
   - `roc-regex`（`PERFORMANCE.md`「Bounds-checked loads」）では、DFA 遷移表 `atable: [u16]` の上位ビットに `nullability`・`skip` フラグをパックして「1 バイトあたり 6 回の境界検査付きロード → 2 ロード＋1 比較」へ削減する最適化を試みたが、未検査添字がないためマスク処理のコストで逆転し断念している。
   - パターンごとに状態数が異なる実行時構築 DFA（例: 9 状態 → 16 状態 × 128 = 2,048 要素 = 4 KiB で L1 キャッシュに収める）や動的サイズ `HashMap` では、マスク値 `mask` はコンパイル時定数 `C` ではなく実行時に決まる不変ローカル `let state_mask = cap_states - 1` になる。[PR10](PR10-bounds-check-assert-mask-and-field-length.md) は定数リテラル `C` しか扱わないため、`atable[((s & state_mask) <<< 7) ||| (b & 127)]` や `slots[hash & slot_mask]` の境界検査が消えない。
2. **`enter_else_condition` が emitter で未使用**:
   - `src/ranges.rs`（146〜175 行）には `enter_else_condition` が既に実装されているが、コメントに `Only the effect summary calls it (A20); the emitter does not` とあるとおり、`std/Regex.tz` の `scalar8`（`if index < 0 || index >= text.length then -1 else ...`）のような早期ガード形式の `else` 枝で境界検査がそのまま残っている。
3. **文字列と `Vec` が完全に対象外**:
   - `src/llvm/emitter_expr.rs`（1641〜1663 行）の `string` / `utf8string` 添字は `self.ranges.index_in_bounds` を呼んですらいない。
   - `src/ranges.rs`（84 行）の `index_in_bounds` は `matches!(array.ty, Type::Array(_))` に限定されており、`for i in 0 ..< Vec.length (ref v)` や `if i >= 0 && i < Vec.length (ref v)` の下で `v[i]` を読んでも毎回境界検査が出る。

## 仕様（案）

- **1. 非負変数マスクの上界関係証明**:
  - 不変ローカル `mask: i64` について `0 <= mask` かつ `mask < table.length`（またはシフト合成 `((x & state_mask) <<< K) ||| low` で `state_mask >= 0`・`low` の上界 `< (1 <<< K)`・`(state_mask <<< K) + ((1 <<< K) - 1) < table.length` が `assert` や `if` で証明済み）のとき、任意の `i64` 式 `x` に対して **`0 <= (x &&& mask) <= mask < table.length`** が符号付き 2 の補数表現で恒真（`mask` の符号ビットが `0` なので `x &&& mask` の符号ビットも必ず `0`、かつ各ビット `<= mask` より値も `<= mask`！）であることを用いて `index_in_bounds` を `true` にする。
- **2. `else` 枝への `enter_else_condition` 接続**:
  - `src/llvm/emitter_expr.rs`・`src/llvm_frame.rs`（条件分岐の下降）の `else` 枝生成時に `self.ranges.enter_else_condition(self.module, condition)` / `leave_condition` を呼び、`if idx < 0 || idx >= xs.length then default else xs[idx]` の `else` 枝で境界検査を安全に除去する（[PR15](PR15-loop-slack-margin-bounds-proofs.md) と組み合わせる場合は `condition` 評価中に書き換えられるローカルを除外）。
- **3. `string`・`utf8string`・共有借用 `Vec<T>` への拡張**:
  - `root`・`is_collection_length`（`Array.length`, `.length`, `String.length`, `Utf8String.length`, `Vec.length`）を拡張し、不変の `string` / `utf8string`、およびスコープ内で長さを変える操作（`push_mut` / `clear` / 再代入等）を受けない `Vec<T>`（特に `ref Vec<T>` 引数！）に対して同じ `index_in_bounds` 証明を適用する。

## 設計

1. `src/ranges.rs` にローカル変数同士の順序事実 `upper_bounds: Vec<(usize, usize)>`（`0 <= mask < len(table)` およびシフト＋下位ビット合成）を追加し、`x &&& mask` の結果が `[0, mask]` に収まる規則を実装する。
2. `src/llvm_control.rs` の `if` 下降の `else` ブロック前後で `enter_else_condition` / `leave_condition` を呼び出す。
3. `src/ranges.rs` の対象型に `Type::String`・`Type::Utf8String`・長さ安定な `Type::Vec` を加え、`src/llvm/emitter_expr.rs` の文字列添字と `Vec` 添字（`VecAt` / `Index`）で `proven` のとき `BoundsCheck` ガードを省略する。

## テスト計画

- **動的マスクの正例・負例テスト（必須）**:
  - `assert (mask >= 0 && mask < tab.length)` の下で `tab[hash &&& mask]` の境界検査が消えること。
  - `mask >= 0` の表明がない場合（`mask = -1` なら `(-1) &&& (-1) == -1 < 0 < tab.length` となり危険！）は**絶対に証明成立せず**、`BoundsCheck` で確実にトラップすること！
  - シフト合成 `((s &&& state_mask) <<< 7) ||| (b as i64 &&& 127)`（`assert (state_mask >= 0 && state_mask <= 4095 && tab.length >= (state_mask + 1) * 128)`）の正例とサイズ 1 不足の負例を検証する。
- `if i < 0 || i >= s.length then 0i16u else s[i]`（`string` / `utf8string` / `Array` / `ref Vec`）の `else` 枝から境界検査が消え、`if i < 0 && i >= s.length`（誤った演算子）では消えないことを検証する。
- `let mut v: Vec<i64>` で途中で `Vec.truncate` や再代入されうるケースでは `Vec` の境界検査が消えない健全性テストを行う。

## 受け入れ条件

- [x] `0 <= mask < tab.length` が証明済みの動的ビットマスク `tab[x &&& mask]` から境界検査が除去され、`mask < 0` 等の負例では確実にトラップが維持される。
- [x] `if` の `else` 枝および `string`・`utf8string`・不変 `Vec` の添字で境界検査除去が機能し、`@no_trap` の判定と一致する。
- [x] native / WASM（`-O0` / `-O3`、compact 文字列モード含む）の全テストが通過し、IR 出力が決定的である。

## 対象外

- 定数マスク `x & C` 単体（[PR10](PR10-bounds-check-assert-mask-and-field-length.md) の範囲）および `pos + K <= xs.length` スラック証明（[PR15](PR15-loop-slack-margin-bounds-proofs.md) の範囲）。

## 実装・検証結果

- **実装内容**:
  1. `src/interval.rs`・`src/ranges_intervals.rs` に `BitOr`／`BitXor` 区間演算を追加し、`src/ranges.rs`・`src/ranges_flow.rs` の `UpperBound` を 64-bit 符号付きオーバーフロー不在検証付きのアフィン上界 `scale * local + extra <= target` へ一般化して、動的ビットマスク `x &&& mask` およびシフト合成 `((s &&& state_mask) <<< K) ||| low` の上界証明を実装した。
  2. `src/llvm/emitter_expr.rs`（`emit_tail`・`emit_expression_mode`）・`src/llvm_frame.rs`・`src/ranges_flow.rs`・`src/kg/sites.rs` の `If` 下降の `else` 枝に `enter_else_condition`／`leave_condition`（De Morgan 反転、`assigned_locals` 除外、PR02 オーバーフローフラグ区間不変）を接続した。
  3. `src/ranges.rs` の対象コレクション型と長さ取得式（`.length`・`Array.length`・`String.length`・`Utf8String.length`・`Vec.length`）を `Type::String`・`Type::Utf8String`・長さ安定な `Type::Vec` へ拡張し、`emitter_expr.rs` の文字列添字（UTF-16／`compact` 両対応）および `Vec` 添字（`Index`・`Vec.at`）で証明済み時の `BoundsCheck` ガードを除去した。
- **定量的計測結果**（`darwin-arm64`、実行時サイズ 2,048 要素の動的 2 冪 DFA 遷移表 `tab[((s &&& state_mask) <<< 7) ||| ((b as i64) &&& 127)]` ＋ `else` 枝 `utf8string`・`string`・`Vec<i64>` 添字スキャン `1,000,000 × 64` 遷移、7 回中央値）:
  - ループ内残存境界検査数（`-O0` 生成 IR `dfa_scan` 内 `BoundsCheck` トラップおよび `icmp ult i64`）: **4 件 → 0 件**（WASM `-O3` の `vec4` でも `@llvm.trap()` が **4 件 → 0 件** となり、4 回のバイト読み取りが単一の `i64.load32_u` へ LoadCombine 結合されることを確認）。
  - Native `-O0`: `692.83 ms → 515.29 ms`（**-25.6%**）
  - Native `-O3`: `141.32 ms → 128.11 ms`（**-9.3%**）
  - WASM `-O0`: `612.59 ms → 609.84 ms`（**-0.4%**）
  - WASM `-O3`: `229.53 ms → 213.75 ms`（**-6.9%**）
- **テスト検証**: `src/interval.rs`（1〜4 bit 全区間網羅検証）、`src/ranges.rs`、`tests/bounds_checks.rs`（Native／WASM `-O0`・`-O3`、`TSUZURI_STRINGS=utf16`・`compact` での値一致・負例トラップ・`@no_trap` 一致・IR 決定性検証）を含む `suite_frontend`・`suite_numeric` 全 769 テスト通過。
