# D23: ビット・シフト複合代入演算子とシフト量の整数型柔軟化

| 項目 | 内容 |
| --- | --- |
| ID | D23 |
| 優先度 | P2（ビットストリーム・ハッシュ・圧縮・暗号・プロトコル実装での大量のシフト量キャストと左辺反復を解消する） |
| 規模 | M |
| 依存 | [NC20](_completed/NC20-compound-assignment-and-mutable-index-views.md), [D04](_completed/D04-integer-intrinsics.md), [A38](_completed/A38-index-evaluation-order.md) |
| 後続 | – |
| 関連 | [A40](_completed/A40-reference-operands.md), [B14](B14-tuple-destructuring-assignment.md), [G69](G69-leading-bitwise-operators-and-multiline-call-help.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roc-deflate` を参考にした DEFLATE 実装の `BlockOut`・`Inflate`・`HuffmanEncode` 記述から起票） |
| 承認 | 要確認（ビット複合代入の記号: `&=`・`|=`・`^=` と語形式 `&&&=`・`|||=`・`^^^=` の両方か一方か、およびシフト演算子右辺の許容型の確定） |
| 改善する劣位 | 複合代入が算術 5 種しかなく `bitbuf |= code <<< n`・`bitbuf >>>= count` が書けない。さらに `<<<`／`>>>` の右辺が左辺と完全同一の整数型を要求するため、DEFLATE 実装だけで 65 箇所以上の `(count as i64u)` 等のキャストノイズが発生した |
| 主な影響ファイル | `src/lexer.rs`, `src/parser.rs`, `src/syntax.rs`, `src/syntax_codec.rs`, `src/formatter.rs`, `src/check/checker_expr.rs`, `src/llvm/emitter_expr.rs`, `tests/integers.rs`, `docs/language.md`, `docs/architecture.md` |

## 目的

1. [NC20](_completed/NC20-compound-assignment-and-mutable-index-views.md) で導入された算術複合代入（`+=`, `-=`, `*=`, `/=`, `%=`）をビット論理・シフト演算（`&=`, `|=`, `^=`, `<<<=`, `>>>=` 等）へ拡張し、左辺プレースの 1 回評価と簡潔なビット更新を実現する。
2. ビットシフト演算において、`i64`（または `i32u` 等の標準ビット数型）で表されたシフト量を毎回左辺の整数幅（`i8u`, `i16u`, `i32u`, `i64u`, `i128` 等）へ手動 `as` キャストしなくて済むようにする。

## 現状

- `src/parser.rs`（4999 行）は複合代入トークンとして `PlusEqual`, `MinusEqual`, `StarEqual`, `SlashEqual`, `PercentEqual` の 5 種のみを認識しており、ビット積・ビット和・排他的論理和・左右シフトの複合代入が存在しない。そのため `state.freqs[sym] = state.freqs[sym] | flag` や `st.bitbuf = st.bitbuf >>> count` のように左辺を繰り返す必要があった。
- また Tsuzuri では `x <<< n`・`x >>> n` が同一型二項演算 `'a -> 'a -> 'a` として型付けされている一方、配列添字・ループ変数・テーブルから取り出したビット長は `i64` や `i32u` であり、シフト対象のビットバッファ（`i64u`）や符号語（`i16u`）と型が異なるのが常態である。
  - 実際、`Int.rotate_left`・`Int.rotate_right` は第 2 引数（回転ビット数）を `i64` として受け取る設計になっているにもかかわらず、`<<<` / `>>>` だけが同一型を要求するため、3,470 SLOC の DEFLATE 実装中に **65 箇所以上のシフト右辺専用の `as` キャスト**（`bitbuf >>> ((entry & 255i32u) as i64u)`、`1i16u <<< (len as i16u)` 等）が必要になった。

## 仕様（案）

- **1. ビット・シフト複合代入演算子**:
  - 既存の二項ビット演算子（`|` / `|||`, `^` / `^^^`, `&` / `&&&`, `<<<`, `>>>`）に対応する複合代入 `|=`（`|||=`）、`^=`（`^^^=`）、`&=`（`&&&=`）、`<<<=`、`>>>=` を追加する（記号の正規形と `tsuzuri fmt` の扱いは既存の `|` vs `|||` 方針に完全に揃える）。
  - 対象プレース（ローカル `let mut`、フィールド、配列／スライス／`Vec`／`Tensor` 添字、`deref`）、評価順序（左辺プレースの添字は 1 回だけ評価）、所有権検査は [NC20](_completed/NC20-compound-assignment-and-mutable-index-views.md) と 100% 同一とする。
  - `bool` に対する `&=` / `|=` / `^=`（非短絡ビット論理。あるいは整数・`Bits` インスタンス型のみに限定）の範囲を明記する。
- **2. シフト量の整数型柔軟化（既存コード完全後方互換）**:
  - 以下の 2 案のうち型推論への副作用が最も少ない方を採用する（着手時に既存テスト全件で推論退行がないことを確認）：
    - **案 A（演算子右辺の緩和）**: スカラー整数 `x` に対する `x <<< n`・`x >>> n`（および `<<<=`・`>>>=`）において、右辺 `n` が左辺と同じ型 `'a` である場合に加え、右辺が **`i64`（または任意の整数プリミティブ型）** であっても受理する。Tsuzuri のシフト意味論は既に「ビット幅 $W$ に対し `n & (W - 1)` でマスクする（2 の補数下位 $\log_2 W$ ビットのみ参照）」と定義されているため（`docs/language.md`）、どの整数幅（`W <= 128` なので下位 7 ビット）からマスクしても `0 <= n < W` の全ケースを含め数学的に完全に一意かつ既存と同一の動作になる！なお右辺が無型整数リテラル `x <<< 8` の場合は従来どおり問題なく推論される（右辺リテラル時は `i64` デフォルトまたは左辺型への単一化）。SIMD ベクトルシフト `vec <<< vec` は従来どおり同型ベクトルを維持する（あるいはスカラー `i64` 右辺による全レーン一括シフトも同時に解禁できるとなお良い）。
    - **案 B（`Int.shl` / `Int.shr` 関数併設）**: 演算子の型規則を変えたくない場合の最小案として、`Int.rotate_left :: own i64 -> 'a -> 'a` と同じシグネチャ順（D-59 数値関数規約確認）のシフト関数を追加する。ただし記述簡潔さでは案 A が圧倒的に優れるため、型推論との相性を確認した上で案 A を第一候補とする。

## 設計

1. `src/lexer.rs`・`src/parser.rs`・`src/syntax.rs`・`src/formatter.rs`（および VS Code TextMate 文法 `vsc/syntaxes/` に演算子パターンがある場合はそちらも確認！）に複合代入トークンを追加する。
2. `src/check/checker_expr.rs` の `compound_assign` およびシフト二項演算の型検査を更新し、右辺整数型が異なる場合の LLVM `zext`/`trunc` マスク生成を `src/llvm/emitter_expr.rs` に実装する。
3. `docs/language.md`・`Tsuzuri-Reference`・`node scripts/check-cli-docs.mjs` を更新する。

## テスト計画

- 全整数型（`i8`〜`i128`, `i8u`〜`i128u`）および配列要素 `arr[f ()] |= mask`（`f ()` がちょうど 1 回だけ呼ばれること）・SIMD ベクトルに対する `&=`, `|=`, `^=`, `<<<=`, `>>>=` を native / WASM（`-O0` / `-O3`）で検証する。
- `bitbuf: i64u` に対する `bitbuf <<< (count: i64)`・`code: i16u` に対する `1i16u <<< (len: i64)`・負やビット幅以上のシフト量のマスク動作が全整数幅で仕様どおり一致することを検証する。
- 無型整数リテラル `1 <<< 8`・`(x <<< 3) : i32u` 等の既存型推論テストが 1 件も退行しないことを確認する。
- `tsuzuri fmt` の往復テストを追加する。

## 受け入れ条件

- [ ] ビット論理・シフト複合代入がローカル変数・フィールド・配列／スライス添字（1 回評価保証）で動作する。
- [ ] `i64` 等のシフト量で `i8u`〜`i128u` / `i8`〜`i128` を手動キャストなしにシフトでき、既存の型推論を一切壊さない。
- [ ] `tsuzuri fmt`・VS Code ハイライト（該当する場合）・native / WASM 全テストが通過し、`docs/language.md`・`Tsuzuri-Reference` が更新されている。

## 対象外

- シフト量オーバーフロー時にトラップする別演算子の新設（検査付きシフトが要る場合は `Int` 関数群の領域）。
