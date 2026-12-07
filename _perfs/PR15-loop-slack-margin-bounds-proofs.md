# PR15: 可変ステップループに対する残りマージン関係証明（`pos + K <= xs.length`）による一括境界検査除去

| 項目 | 内容 |
| --- | --- |
| ID | PR15 |
| 分類 | 実行速度（フロントエンド境界検査除去・可変長ストリーム走査ループ） |
| 優先度 | P1（圧縮・伸長・字句解析・バイナリプロトコルの高速内側ループから残存境界検査を一括消去する） |
| 規模 | M |
| 依存 | [F12](../_features/_completed/F12-bounds-check-elimination.md), [PR02](_completed/PR02-integer-ranges.md), ([PR09](_completed/PR09-collection-length-nonnegative-facts.md)), ([PR10](_completed/PR10-bounds-check-assert-mask-and-field-length.md)) |
| 後続 | – |
| 関連 | [D18](../_features/_completed/D18-unaligned-byte-word-load-store.md), [F19](../_features/_completed/F19-simd-bitmask-reduction-and-bounds.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roc-deflate` を参考にした DEFLATE 実装の高速ループ逆アセンブルと `src/ranges.rs` の条件認識調査から起票） |
| 承認 | 不要（範囲外トラップの有無・位置・評価順序を一切変えない健全な線形マージン証明の追加） |
| 改善する劣位 | `src/ranges.rs` の `last_index_root` が `xs.length` と `xs.length - 1` しか認識せず、`while pos <= xs.length - 16` のような可変ステップ高速ループ内で `xs[pos + d]`・`Bytes.load_u64_le (pos + 8)`・`Simd.load xs pos` ごとに個別の境界検査が残る |
| 主な影響ファイル | `src/ranges.rs`, `src/ranges_intervals.rs`, `src/llvm/emitter_expr.rs`, `src/llvm/emitter_builtins.rs`, `src/llvm_simd.rs`, `tests/bounds_checks.rs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/bounds_shapes`、可変ステップ LZ77／Huffman／UTF-8／RESP ストリームループの生成命令数と実行時間（native `-O3`・`-O0`・WASM `-O3`） |

## 目的

`while` / `if` / `assert` の条件式で **`0 <= pos` かつ `pos + K <= xs.length`（または `pos <= xs.length - K`、`pos < xs.length - (K - 1)`）** が成り立つスコープにおいて、`pos` が変更されるまでの定数オフセット・定数幅アクセス（`xs[pos + d]`、`Bytes.load_u{16,32,64}`、`Bytes.store_u*`、`Simd.load` / `Simd.store`）の境界検査を `d >= 0 && d + width <= K` のもとで静的に一括消去する。

## 現状

- `src/ranges.rs`（386 行）の `last_index_root` は `BinaryOp::Subtract(length, Int(1))` の定数 `1` のみを特別扱いしており、`pos <= input.length - 16` や `out_pos <= out.length - 258` といったマージン付き条件を一切記録しない。
- 圧縮（`CompressFast` / `CompressLazy`）・伸長（`Inflate`）・プロトコルパーサの高速ループでは、添字 `in_pos` や `out_pos` が毎反復 **データ依存の可変幅**（`in_pos += match_len`、`in_pos += consumed_bytes`）で進むため、LLVM バックエンドの `ScalarEvolution`（アフィン誘導変数解析）が適用できない。
- さらに `in_pos` や `out_pos` は `let mut` 変数であるため、現行 `ranges.rs` の `self.stable.contains(&index)`（関数全体で一度も代入されないローカルのみ対象）でも弾かれてしまう。結果として、ループ入口で 16B や 258B の残り容量を検査済みであるにもかかわらず、本体内の全ロード・ストアに `cmp + b.hs trap` が残存する。

## 仕様（案）

- **1. フロー感度付きの局所マージン事実（Block-local Slack Facts）**:
  - `let mut pos` のような可変ローカルであっても、条件式 `if cond` / `while cond` / `assert cond` が評価された直後から、**`pos`（または対象配列 `xs` の長さ）へ次の代入・排他借用・変更しうるループ合流が発生するまでの直線経路（支配領域）** では、検査時点の `pos` の値に関する事実が健全に成立する。
  - 認識する条件形（`K >= 1` はコンパイル時正整数定数）：
    - 下界: `pos >= 0`、`0 <= pos`（あるいは非負区間から導出）。
    - 上界マージン `slack(pos, xs) >= K`:
      - `pos <= xs.length - K`（**注意**: `xs.length` は `>= 0` だが、`xs.length < K` のとき符号付き減算 `xs.length - K` は負になる。`0 <= pos && pos <= xs.length - K` が真なら必然的に `0 <= xs.length - K` すなわち `xs.length >= K` かつ `pos + K <= xs.length` がオーバーフローなしに数学的に成立する！一方、`pos >= 0` が未証明のまま `pos <= xs.length - K` だけがある場合は負の `pos` を許すため必ず下界 `pos >= 0` と対で要求する）。
      - `pos < xs.length - K`（`slack >= K + 1`、`pos >= 0` と対）。
      - `xs.length - pos >= K`（`0 <= pos <= xs.length` またはオーバーフロー安全条件と対）。
- **2. 定数オフセット・マルチバイト幅アクセスの証明**:
  - `slack(pos, xs) >= K` かつ `pos >= 0` が有効な地点で、添字式 `pos` または `pos + d`（`d >= 0` の定数）に対する幅 `W` 要素のアクセス：
    - 通常の要素添字 `xs[pos + d]`: `W = 1`
    - [D18](../_features/_completed/D18-unaligned-byte-word-load-store.md) の `Bytes.load_u{16,32,64}_*` / `store_*`: `W = 2, 4, 8`
    - [F19](../_features/_completed/F19-simd-bitmask-reduction-and-bounds.md) の `Simd.load` / `Simd.store`: `W = lanes`（`16` または `32` 等）
    - スライス切り出し `xs[pos + d1 ..< pos + d2]`（`0 <= d1 <= d2 <= K`）
    において **`d + W <= K`**（符号なし加算でオーバーフローなし）ならば、範囲内であることが 100% 証明されるため `BoundsCheck` ガードを省略する。
- **3. 無効化規則（健全性の核心）**:
  - `pos` に対する代入（`pos = ...`, `pos += ...`）または `ref mut pos` 借用が現れた瞬間、`pos` に関するマージン事実を即座に破棄する（ただし `pos += c` で `0 <= c <= K` の定数前進なら `slack` を `K - c` に減算して継続することも可能であり、安全に証明できる範囲で採用する）。
  - 内部に `pos` への代入を含みうるネストした `while` / `for` ループに入る際は、ループ本体に入る前に `pos` の事実を事前走査で無効化する（ループ反復後に `pos` が増えているため！）。
  - `xs` が長さ不変でない場合（`Vec` への変更や配列変数自体の再代入）も `xs` に関する事実を破棄する。

## 設計

1. `src/ranges.rs` に、各部分式・ループ本体の「書き換えうるローカル集合（`AssignedLocals`）」の軽量事前集計を追加し、`let mut` 変数でも未書き換え区間では条件事実を保持できるようにする。
2. `lower_term` / `upper_term` を一般化して `(local, array, margin_k)` を抽出し、`index_in_bounds` および幅 `W` 付き検査 `range_in_bounds(array, offset_expr, width)` を公開する。
3. `TypedExprKind::Index`・`TypedExprKind::Slice`・`Bytes` ワード読み書き・`SimdLoad`/`SimdStore`・`@no_trap`（`src/effects.rs`）から共通利用する。

## テスト計画

- `while pos >= 0 && pos <= data.length - 16` ループ内で `pos` を可変量 `pos += step` で進めるテストにおいて、`pos` 更新前の `data[pos]`・`data[pos + 15]`・`Simd.load data pos` の境界検査が消え、`data[pos + 16]` の境界検査は残ってトラップすることを `tests/bounds_checks.rs` で検証する。
- **健全性・負例テスト（必須）**:
  - `data.length == 4`（`data.length - 16 == -12`）かつ `pos == -15` のとき、`pos <= data.length - 16` 単独では `pos >= 0` がないため証明不成立となり、`data[pos]` が確実に `BoundsCheck` でトラップすること。
  - ループ途中で `pos += 8` した**後**の `data[pos + 12]`（合計 `pos_0 + 20 > K=16`）で境界検査が誤って消えず確実にトラップすること。
  - ネストした内側ループが `pos` を書き換える場合に外側条件のマージンが内側ループへ誤伝播しないこと。

## 受け入れ条件

- [ ] `pos >= 0 && pos <= xs.length - K` の支配下で、`pos` 更新前の `0 <= d` かつ `d + W <= K` を満たす添字・スライス・ワード／SIMD 読み書きの境界検査が一括除去される。
- [ ] `pos < 0`・`xs.length < K`・`pos` 更新後・ネストループ書き換えの全負例で境界検査が確実に維持される。
- [ ] `@no_trap`・native / WASM（`-O0` / `-O3`）の全テストが通過し、IR 出力が決定的である。

## 対象外

- 任意の非線形添字式（乗算 `i * stride` 等）に対する汎用整数計画ソルバーの導入。
