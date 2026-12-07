# D23: ビット・シフト複合代入演算子とシフト量の整数型柔軟化

| 項目 | 内容 |
| --- | --- |
| ID | D23 |
| 優先度 | P2（ビットストリーム・ハッシュ・圧縮・暗号・プロトコル実装での大量のシフト量キャストと左辺反復を解消する） |
| 規模 | M |
| 依存 | [NC20](_completed/NC20-compound-assignment-and-mutable-index-views.md), [D04](_completed/D04-integer-intrinsics.md), [A38](_completed/A38-index-evaluation-order.md) |
| 後続 | – |
| 関連 | [A40](_completed/A40-reference-operands.md), [B14](B14-tuple-destructuring-assignment.md), [G69](G69-leading-bitwise-operators-and-multiline-call-help.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-deflate` を参考にした DEFLATE 実装の `BlockOut`・`Inflate`・`HuffmanEncode` 記述から起票） |
| 承認 | 承認済み（バッチトレイン 4 委任により実装時に確定） |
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

- [x] ビット論理・シフト複合代入がローカル変数・フィールド・配列／スライス添字（1 回評価保証）で動作する。
- [x] `i64` 等のシフト量で `i8u`〜`i128u` / `i8`〜`i128` を手動キャストなしにシフトでき、既存の型推論を一切壊さない。
- [x] `tsuzuri fmt`・VS Code ハイライト（該当する場合）・native / WASM 全テストが通過し、`docs/language.md`・`Tsuzuri-Reference` が更新されている（本バッチトレインコミットでは分割章 `docs/language/03-types-and-memory.md`・`05-control-and-expressions.md`・`06-numerics-recursion-abi.md` を更新。`docs/language.md` の統合生成および `Tsuzuri-Reference` 同期はバッチトレイン統合段で実施。VS Code TextMate 文法 `vsc/syntaxes/tsuzuri.tmLanguage.json` は既存 `[+*/%=!<>&|^~?\\-]+` パターンで全 8 演算子を網羅済みのため変更不要）。

## 対象外

- シフト量オーバーフロー時にトラップする別演算子の新設（検査付きシフトが要る場合は `Int` 関数群の領域）。

## 決定事項（実装時、委任で決定）

1. **ビット・シフト複合代入の記号と字句・構文**:
   - 既存の二項ビット演算子（`&` / `&&&`、`|` / `|||`、`^` / `^^^`、`<<<`、`>>>`）と同一方針で、`&=`・`|=`・`^=`・`&&&=`・`|||=`・`^^^=`・`<<<=`・`>>>=` の全 8 トークンを等価に受理する（非正準警告なし、`tsuzuri fmt` は元の記号表記を保持しつつ空白と改行後インデントを正規化）。
   - `>>>=` が 3 段ネストのジェネリック閉じ括弧直後の `=`（`Wrap<Wrap<Wrap<i64>>>= ...`）や制約矢印 `>>>=>` と衝突しないよう、`src/lexer.rs` で `>>>=>` を `TripleGreater` + `FatArrow` として分離し、`src/parser.rs` の `type_close` と `src/formatter.rs` の `generic_tokens` で `TripleGreaterEqual` を 3 個の `>` と `=` へ分割処理する。
   - トークン・構文規則追加に伴い `src/frontend_cache.rs` の `FRONTEND_FORMAT` を `43` から `44` へ更新した。
2. **ビット・シフト複合代入の型範囲と所有権**:
   - 組み込み `Bits` インスタンスを持つスカラー整数型（`i8`〜`i128`・`i8u`〜`i128u`）および非浮動小数点 SIMD ベクトル型（整数ベクトル・マスク型）を対象とし、`let mut`・レコードフィールド（edition 2027 以降）・配列／固定長配列／`Vec`／`Tensor` 要素添字・`deref` において NC20 と完全に同一の 1 回評価・共有ガード所有権検査（`E1014`）で下降する。
   - `bool` は二項 `&`/`|`/`^` と同じく `E1005`（`Bits<bool>` なし）、非組み込み型（ユーザー `record` や `Tensor` 書き込み窓）では新規の予約クラス（`BitAndAssign` 等）を増設せず `E1005`（`compound_assign_unsupported_target`、`Bits` インスタンスが存在する場合は `write 'x = x op y'` の補助文付き）で拒否する。
3. **シフト右辺の整数型柔軟化（案 A 採用）**:
   - 既存コードの型推論・リテラル既定型・生成 IR・GPU カーネルへの退行をゼロに抑えるため、従来の同一型検査を最優先で試行し、`E1003`/`E1005`/`E1009` または無効参照制約で失敗した場合のみウォーターマーク巻き戻し後に柔軟シフト規則を適用する（`binary_expression_today_with_soft`・`a40_binary_inner`・`compound_builtin_rhs` の 3 経路）。
   - スカラー整数型（`Integer` 制約付き型変数・整数リテラルを含む）または整数 SIMD ベクトル型（`SimdKind::Signed | SimdKind::Unsigned`）を左辺、任意のスカラー整数型を右辺として受理し、結果型は常に左辺と同一とする。
   - LLVM IR 生成では、スカラー右辺幅が左辺幅と異なるとき `trunc`（縮小）または `zext`（拡大）の直後に既存の `and {ty} {rhs}, {bits - 1}` でマスクする（全整数幅 $W \le 128$ で下位最大 7 ビットのみ参照し最小整数幅 8 ビット未満のため、負値・幅超過値を含め 2 の補数マスク意味論が全幅で数学的に完全一致する）。整数 SIMD ベクトルへのスカラーシフトは要素幅へ変換・マスク後に `insertelement` + `shufflevector` で全レーンへブロードキャストする。
   - `src/prove_smt.rs`（`QF_BV` ビット幅調整）および `src/ranges_intervals.rs`（異幅定数シフトの区間解析）も併せて対応した。

## 検証結果

- `rustfmt --edition 2024 --check`（変更全 16 Rust ファイル）: 差分 0 件で通過（`cargo fmt --all -- --check` では親ブランチ `train/batch-4-wave-2` 由来の未変更ファイル `src/control.rs` のみ既知差分）。
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 警告 0 件で通過。
- `node scripts/slot.mjs -- cargo nextest run --locked --lib`: 全 828 件中 827 件通過後、`prove_smt` テスト関数名フィルタ修正して `prove::smt::tests::`・`lexer::tests::` 15/15 通過（全 828 件通過）。
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_frontend --test suite_numeric --test suite_ownership`: 1148 件中 `suite_frontend` 全件通過、`suite_ownership` 全件通過、`suite_numeric` は D23 関連全件（`integers::`・`simd::`・`compound_assignment::`・`formatter::` 49/49 再実行含め）通過（残る 2 件の失敗 `bounds_checks::llvm_removes_the_checks_that_a_guarded_length_covers`（Windows clang の CRLF）および `integer_ranges::proven_mode_differs_from_off_mode_only_by_flag_words`（既存コミット `76e4dcad` の `src/runtime/string_scalar.ll` の `add nuw nsw`）はベースブランチ既知・D23 無関係であることを確認済み）。
- E2E 実行（native + WASM、`-O0` / `-O3`、JS `BigInt` 独立参照値照合）:
  - `node tests/features.mjs target/debug/tsuzuri.exe compound_assignment`: 26/26 通過（全 10 整数幅 `i8`〜`i128`・`i8u`〜`i128u`、負・幅超過シフト量 `0, 1, 3, 7, 8, 16, 32, 64, 128, 1000, -1, -3, -128`、SIMD ベクトル・スカラーシフト、添字 1 回評価 `xs[inc_idx (ref mut idx)] |= ...` / `<<<=` / `>>>=` / `^^^=`）。
  - `TSUZURI_TEST_WASM_SIMD=1 node tests/features.mjs target/debug/tsuzuri.exe compound_assignment`: 26/26 通過。
  - `node tests/features.mjs target/debug/tsuzuri.exe compound_assignment_2028`: 5/5 通過。
  - `node tests/features.mjs target/debug/tsuzuri.exe simd`: 1083/1083 通過。
  - `node tests/features.mjs target/debug/tsuzuri.exe reference_operands`: 8/8 通過。
