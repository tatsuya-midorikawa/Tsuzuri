# PR14: トップレベル `const` 定数配列の長さ事実伝達と静的テーブル直接添字化

| 項目 | 内容 |
| --- | --- |
| ID | PR14 |
| 分類 | 実行速度（定数ルックアップテーブルの境界検査除去・間接参照削減） |
| 優先度 | P2（ハッシュ・圧縮・暗号・文字分類・数値近似など `const` テーブルを引く全ホットループに効く） |
| 規模 | S |
| 依存 | [D06](../_features/_completed/D06-compile-time-constants.md), [D11](../_features/_completed/D11-const-evaluation.md), [F12](../_features/_completed/F12-bounds-check-elimination.md), ([PR10](_completed/PR10-bounds-check-assert-mask-and-field-length.md)) |
| 後続 | – |
| 関連 | [PR02](_completed/PR02-integer-ranges.md), [PR09](_completed/PR09-collection-length-nonnegative-facts.md), [PB07](_completed/PB07-incremental-codegen.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roc-deflate` を参考にした DEFLATE 実装の `DeflateTables` 逆アセンブルと `src/ranges.rs` 調査から起票） |
| 承認 | 不要（範囲外トラップの位置と有無を変えず、静的に確定済みの `const` 長さを証明器と emitter に渡す内部最適化） |
| 改善する劣位 | `src/ranges.rs` が同一関数内のローカル配列リテラルの長さしか知らず、モジュールレベルの `const` 配列（`LengthSlotTab` 等）に対する `Table[x & 511]` で境界検査や `%tz.array` 記述子ロードが残る |
| 主な影響ファイル | `src/ranges.rs`, `src/constants.rs`, `src/const_static.rs`, `src/llvm/emitter_expr.rs`, `tests/bounds_checks.rs`, `tests/constants.rs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | モジュール横断 `const` テーブル参照（単一モジュール `-O3`／`-O0`、PB07 分割ビルド、`--lto thin`、WASM）の生成命令数とループ実行時間 |

## 目的

コンパイル時に要素数が確定しているトップレベル `const` 配列（および `const` 文字列）の長さ情報を `src/ranges.rs` の境界検査証明器と LLVM IR 生成器に伝達し、[PR10](_completed/PR10-bounds-check-assert-mask-and-field-length.md) のマスク・区間証明と組み合わせて定数テーブル引きを境界検査ゼロ・静的グローバルへの直接 1 命令ロードへ下降させる。

## 現状

- `src/ranges.rs`（`literal_length` および `RangeFacts.lengths`）は現在、関数本体内のローカル `let` 束縛に直書きされた `TypedExprKind::Array` / `NewLiteral` / `NewArray(Int, _)` だけを記録している。
- そのため、別モジュールや同一モジュール先頭で宣言された `const LengthSlotTab: [ubyte] = ...`（513 要素）や `const OffsetSlotTab: [ubyte] = ...`（512 要素）を関数内から `DeflateTables.OffsetSlotTab[offset & 511]` のように参照すると、`ranges.rs` 上では対象配列がローカル変数でも既知長でもないため常に `index_in_bounds == false` となる。
- 単一モジュール `-O3` では LLVM が `@tz.static.*` 定数記述子の長さを畳み込める場合があるが、PB07 の codegen unit 分割ビルドや `--lto thin`・`-O0`・`--backend fast`、あるいは `@no_trap` 効果検査（`src/effects.rs`）では静的長が認識されず、記述子ロードと `icmp ult + br` 境界検査が残存する。

## 仕様（案）

- **1. `const` 配列・文字列の確定長の公開**:
  - `CheckedModule`（またはコンパイル時定数評価結果）から、不変のトップレベル `const` 宣言 `id` ごとの確定要素数 `u64`（`[T]`・`string`・`utf8string`、およびレコード定数の不変配列フィールド）を `ranges.rs` から O(1) で引けるようにする。
- **2. `RangeFacts` での定数テーブル境界証明**:
  - `array` 式がトップレベル `const` 配列（またはそれを不変 `let` に束縛したローカル）を指す場合、その確定長 `N` を `RangeFacts` の既知長として扱う。
  - これにより、`for i in 0..<N` ループ、定数添字 `Table[42]`、および [PR10](_completed/PR10-bounds-check-assert-mask-and-field-length.md) のマスク添字 `Table[x & 255]`・`ubyte as i64` 添字のすべてで `0 <= index < N` がフロントエンド段階で証明され、`@no_trap` 検査でもトラップなしと判定される。
- **3. 静的配列データへの直接 GEP ロード**:
  - 添字アクセス `const_array[index]` において、`const_array` が直接トップレベル `const` 配列を指し、かつ要素型が借用解決済みの読み取りである場合、`%tz.array` 構造体を構築・`extractvalue` する中間 IR を省き、確定長 `N`（範囲未証明時は定数 `N` との `icmp ult`）と静的データ本体 `@tz.static.data.*` への直接 `getelementptr inbounds` を出力する（PB07 分割ユニットを跨ぐ参照ではユニットキャッシュ独立性を壊さない範囲で定数長比較または `available_externally` 定数を用いる）。

## 設計

1. `src/constants.rs` / `src/check/` で評価済み `const` 配列の要素数を保持し、`src/ranges.rs` の `root` / `lengths` をローカル変数だけでなく定数 ID にも対応させる。
2. `src/effects.rs` と `src/kg/sites.rs` が同じ `RangeFacts` 結果を通じて `const` テーブルの安全添字を `proven` と扱うことを確認する。
3. `src/llvm/emitter_expr.rs` の `TypedExprKind::Index` で、定数配列に対する定数長ガード省略・直接要素ロードを行う。

## テスト計画

- 別モジュールに置いた 256 要素 `const` テーブルに対し、`Table[b as i64]`（`b: ubyte`）や `Table[x & 255]` を引く関数が `@no_trap` 属性検査を通過し、生成 LLVM IR から `TrapKind::BoundsCheck` が消えることを `tests/bounds_checks.rs`・`tests/constants.rs` で検証する。
- **負例テスト（必須）**: 256 要素の `const` テーブルに対する `Table[256]` や `Table[x & 511]` で境界検査が確実に残り、実行時に `BoundsCheck` でトラップすることを検証する。
- PB07 分割ビルド（`tests/codegen_units.mjs`）で、`const` テーブルの要素数を変更して再ビルドした際に参照側ユニットが正しく再コンパイルされキャッシュ不整合を起こさないことを確認する。

## 受け入れ条件

- [ ] トップレベル `const` 配列（同一・別モジュールとも）に対する範囲内添字で境界検査が静的に除去され、`@no_trap` でも証明される。
- [ ] 範囲外になりうる添字では従来どおり確実にトラップし、PB07 分割ビルドのキャッシュ健全性も保たれる。
- [ ] native / WASM（`-O0` / `-O3`）の全テストが通過し、IR 出力が決定的である。

## 対象外

- 実行時に初期化されるグローバル可変状態（Tsuzuri は可変グローバル変数を持たない）。
