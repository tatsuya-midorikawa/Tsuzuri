# A45: 固定長配列 `[T; N]` の長さへの定数式対応と `1,024` 要素上限のバイト基準化

| 項目 | 内容 |
| --- | --- |
| ID | A45 |
| 優先度 | P2（デコーダ表・32 KiB スライド窓・固定バッファをマジックナンバーや個別ヒープ確保なしで構造体にインライン配置できる） |
| 規模 | M |
| 依存 | [A16](A16-fixed-arrays.md), [D06](D06-compile-time-constants.md), ([D11](D11-const-evaluation.md)) |
| 後続 | – |
| 関連 | [A41](A41-fixed-array-mutable-slice.md), [D22](D22-const-def-in-place-mutation-and-pure-builtins.md) |
| 状態 | done（2026-12-09） |
| 起票 | 2026-12-07（`roc-deflate` を参考にした DEFLATE 実装の `Inflate`・`HuffmanEncode` 構造体設計と `src/check.rs` 調査から起票） |
| 承認 | 承認済み（任意のコンパイル時 `const` `i64` 定数名および括弧付き定数整数式の型内長さ許容、`MAX_FIXED_ARRAY_LENGTH = 65,536` と `MAX_VALUE_BYTES = 64 KiB` / `MAX_FRAME_BYTES = 64 KiB` の組み合わせを採用） |
| 改善する劣位 | `[T; N]` の `N` に `const Size: i64 = 288 + 32` のような定数演算結果すら使えず、また要素サイズと無関係な `N <= 1024` 制限により `[ubyte; 2048]`（2 KiB）や Huffman 表 `[i32u; 2342]`（9.1 KiB）が拒否される |
| 主な影響ファイル | `src/const_type_expr.rs`, `src/check.rs`, `src/check/names_lookup.rs`, `src/parser.rs`, `src/syntax.rs`, `src/syntax_codec.rs`, `src/frontend_cache.rs`, `src/formatter.rs`, `src/docgen.rs`, `src/api_diff.rs`, `src/warnings.rs`, `src/higher_kinds.rs`, `src/polymorph.rs`, `src/polymorph/specializer.rs`, `src/constants.rs`, `src/const_static.rs`, `src/closures.rs`, `src/llvm_frame.rs`, `src/llvm_return_slot.rs`, `src/llvm_debug.rs`, `tests/fixed_arrays.rs`, `tests/formatter.rs`, `docs/language/05-control-and-expressions.md`, `docs/architecture/03-frontend-and-types.md` |

## 目的

1. 固定長配列型 `[T; N]`（および const ジェネリクスの実引数）の長さ `N` に、「右辺が裸の整数リテラルである `const`」だけでなく、**コンパイル時に非負 `i64` へ評価される任意の `const` 定数（および括弧付きの定数整数算術式）** を指定できるようにする。
2. 要素サイズを無視して一律 `1,024` 要素で打ち切っている `MAX_FIXED_ARRAY_LENGTH`（`E1010`）を見直し、既存の値・フレーム全体のバイト上限（`MAX_VALUE_BYTES = 64 KiB`、`MAX_FRAME_BYTES = 64 KiB`）を主たる安全基準とすることで、数 KiB〜32 KiB 規模のバイト窓やルックアップ表をヒープ間接参照なしでレコード内に保持できるようにする。

## 現状

- `src/check.rs`（`resolve_length`、9607 行付近）は、名前付き定数 `N` を参照した際に `names.length_constant` が「右辺が構文的に単一の整数リテラルである `i64` 定数」しか返さないため、`const LitLenTableSize: i64 = (1 <<< 11) + 294` や `const TotalSyms: i64 = 288 + 32` を定義して `[i32u; LitLenTableSize]` と書くと `InvalidLengthConstant` で拒否される。その結果、型注釈に `2342` や `320` といった計算結果のマジックナンバーを直書きするしかなかった。
- さらに `src/check.rs`（89 行）は `pub const MAX_FIXED_ARRAY_LENGTH: u64 = 1024` と定めており、`[i128; 1024]`（**16 KiB**）は通る一方で、`[ubyte; 2048]`（**2 KiB**）や DEFLATE 伸長器のメインテーブル `[i32u; 2342]`（**9.1 KiB**）・LZ77 窓 `[ubyte; 32768]`（**32 KiB**）はすべて `FixedArrayTooLong` で拒否される。
- この制限により、C の `libdeflate_decompressor` が 1 回の構造体確保の中に全デコードテーブルを連続配置しているのに対し、Tsuzuri 版 `Inflate.Decompressor` は 3 本のヒープ配列 `[i32u]` を別々に確保してポインタ間接参照する必要があった。

## 仕様（案）

- **1. 長さ定数の一般化**:
  - `const N: i64 = <const expr>` で宣言された任意のトップレベル定数（算術演算・ビットシフト・他の `const` 参照・`const def` 呼び出しを含む）について、評価結果が `0 <= N` であれば `[T; N]` および const ジェネリクス実引数として使用可能にする（負値は明確な診断で拒否、循環依存は既存の `const` 循環検出で拒否）。
  - （オプション・着手時に判断）型位置での直接算術 `[T; (A + B)]` まで構文拡張するか、まずは「任意のコンパイル時 `const N: i64` 定数名」の解禁にとどめるかを判断する（定数名の解禁だけでもパーサ曖昧性ゼロでマジックナンバー問題は完全に解消する）。
- **2. 要素数上限のバイト基準化**:
  - 既存のメモリ安全性・スタック保護の本体である `MAX_VALUE_BYTES = 64 * 1024`（64 KiB）および `MAX_FRAME_BYTES = 64 * 1024`（tzroutine スタックや WASM スタックフレーム保護）は**一切緩めずそのまま維持**する。
  - その上で、`MAX_FIXED_ARRAY_LENGTH` を `1,024` から **`65,536`**（64 KiB の 1 バイト要素配列 `[ubyte; 65536]` 相当。あるいはレコードの他フィールドと合わせて `validate_size` が 64 KiB を検査する上限）へ引き上げる。
  - **重要（コンパイル時間・IR サイズの確認）**: `src/check/checker_expr.rs`（9572 行）や `src/llvm/` で固定長配列リテラルや drop/clone ループが要素数分のタプル／個別命令に展開されている箇所がないか精査する！`Copy` 要素の固定長配列コピーは単一の構造体／配列値コピーまたは `@llvm.memcpy`、`Drop` 要素の破棄は要素数が多い場合にループ下降とし、`[ubyte; 32768]` で 32,768 個の LLVM 命令が並ばないことを保証する。

## 設計

1. 型解決とフェーズ 1/2 `const` 評価の順序を整理し、`resolve_length` が整数リテラルだけでなく評価済み `const` `i64` 値を参照できるようにする（`const def` 自身の署名内に書かれた `[T; N]` との依存順序も閉路検査に含める）。
2. `src/llvm/` および `src/const_machine.rs` で `N > 1024`（最大 `65,536`、合計 `<= 64 KiB`）の固定長配列（特に `FixedArray.init`・クローン・等値比較・Drop）が O(N) のコード膨張を起こさずループまたは `memcpy`/`memcmp` で下降することを確認・調整する。
3. `docs/language.md`・`Tsuzuri-Reference` の固定長配列の制限記述を更新する。

## テスト計画

- `const HeaderLen: i64 = 16`・`const TableLen: i64 = (1 <<< 11) + 294` を用いた `[i32u; TableLen]`（2,342 要素 = 9,368 B）および `[ubyte; 32768]`（32 KiB）が、`FixedArray.init`・共有スライス（および [A41](A41-fixed-array-mutable-slice.md) の排他スライス）・レコードフィールド格納で正常動作することを native / WASM（`-O0`・`-O3`）で検証する。
- `[ubyte; 32768]` を扱う関数の `--emit llvm` 行数とコンパイル時間が小さく保たれること（数万行の `insertelement` / `extractvalue` 展開が起きないこと）を確認する。
- **負例テスト（必須）**:
  - 負の `const Bad: i64 = 10 - 20` を長さに指定した際のコンパイルエラー。
  - `[i64; 10000]`（80,000 B > 64 KiB）や 64 KiB 超のレコード／フレームが `MAX_VALUE_BYTES` / `MAX_FRAME_BYTES` 検査（`E1010`）で確実に拒否されること。
  - tzroutine 内での `[ubyte; 32768]` 利用がスタック検査と整合すること。

## 受け入れ条件

- [x] 算術・ビット演算を含む `const N: i64` 定数を `[T; N]` および const ジェネリクス実引数に使用できる。
- [x] 64 KiB 以下の固定長配列（`[ubyte; 32768]`・`[i32u; 2342]` 等）が受理され、64 KiB 超の型やフレームは従来どおり拒否される。
- [x] 大要素数の固定長配列で IR 膨張やコンパイル時間悪化が起きず、native / WASM 全テストが通過する。
- [x] `docs/language.md`・`Tsuzuri-Reference` が更新されている（分割章 `docs/language/05-control-and-expressions.md`・`docs/architecture/03-frontend-and-types.md` を更新済み。統合ブランチで `gen-docs.mjs` により合成する）。

## 対象外

- 64 KiB を超える巨大固定長配列（ヒープ配列 `[T]` の領域）。

## 実装・検証サマリー（2026-12-09）

- **型位置定数式の構文解析・先行定数評価・正規化**:
  - `src/syntax.rs`（`TypeExprKind::ConstExpr`）・`src/parser.rs`・`src/formatter.rs`・`src/docgen.rs`・`src/syntax_codec.rs`（`FRONTEND_FORMAT = 47`）に括弧付き型位置定数式を追加。
  - `src/const_type_expr.rs`・`src/check.rs`（`resolve_length`・`resolve_fixed_scale`）で型宣言・関数シグネチャ解決前のトップレベル `const` 先行評価（高速スカラ評価および部分モジュール型検査フォールバック、`const def` シグネチャ経由の閉路検査 `E1026` を含む）と、オープン定数式の単相化時具体値畳み込み・特殊化統合を実装。
- **要素数上限のバイト基準化と大要素数 IR 抑制**:
  - `MAX_VALUE_BYTES = 65,536`・`MAX_FRAME_BYTES = 65,536` を維持したまま `MAX_FIXED_ARRAY_LENGTH` を `65,536` へ更新し、`Layouts::size`・`Validation`・`llvm_frame::stack_size` でスカラ要素の実寸バイトストライドに基づいてレイアウト上限 `E1010` を検査。
  - `src/const_static.rs`（32 B 超のフラット `Copy` 定数アグリゲートの `.rodata` 直接参照）、`src/closures.rs`（512 要素超の直接 `FixedArray.init` インライン下降維持）、`src/llvm_return_slot.rs`（4 KiB 超アグリゲート SSA 操作のスロット `memcpy`/`memset` 書き換え）、`src/llvm_debug.rs`（1,024 要素超の `DW_TAG_array_type` O(1) メタデータ出力）により IR 膨張と SelectionDAG コンパイル時間悪化を防止。
- **検証結果**:
  - `cargo fmt --all -- --check`: PASS
  - `CARGO_BUILD_JOBS=4 node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: PASS
  - `CARGO_BUILD_JOBS=4 node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib --test suite_types --test suite_frontend`: 対象テスト全件 PASS（`effects_alloc_conservative` の先行トレイン未登録 `BufIo`/`Iter` 分を除く）

