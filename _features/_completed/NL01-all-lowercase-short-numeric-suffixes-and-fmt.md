# NL01: 数値リテラルの全小文字短縮サフィックス体系（案 A ＋ `fx`／`qfx`）と `tsuzuri fmt` 正規化

| 項目 | 内容 |
| --- | --- |
| ID | NL01 |
| 優先度 | P1 |
| 規模 | M |
| 依存 | – |
| 後続 | NL02, NL03 |
| 状態 | done |
| 起票 | 2026-12-14（[GUIDE D-71](GUIDE.md#d-71-数値リテラルの全小文字短縮サフィックス優先化と期待型省略推論精度損失検査nl01nl03)。HEAD `83be87df` で確認） |
| 承認 | 承認済み（2026-12-14、D-71） |
| 改善する劣位 | 完全型名サフィックス（`1200d64`・`12i64`）は数値部とビット幅の数字が連続して視認性が低く、かつ `E0004` が短縮サフィックスを一律拒否している。また `i32`・`f64`・`r64`・`r128`・`fix64<S>`・`fix128<S>` に短縮サフィックスが存在せず、旧短縮サフィックス（`l`/`L`・`f`/`F`・`m`/`M`・`I`）にはグリフ混同と大小誤認リスクがあった |
| 手本にする既存実装 | `src/numeric.rs`（`SHORT_SUFFIXES`・`fixed_point_literal`）、`src/lexer.rs`（`Lexer::number`・`numeric_suffix`）、`src/formatter.rs`（`print_tokens`）、`tests/diagnostic_kinds.rs`（`RETIRED`） |
| 主な影響ファイル | `src/numeric.rs`, `src/lexer.rs`, `src/parser.rs`, `src/parse_canonical.rs`, `src/canonical.rs`, `src/formatter.rs`, `src/check/checker_expr.rs`, `src/explain/codes/E0004.md`, `src/explain/codes/W1007.md`, `src/explain/invalid_numeric_literal.md`, `tests/specs.rs`, `tests/canonical_forms.rs`, `tests/editions.rs`, `tests/formatter.rs`, `tests/diagnostic_kinds.rs` |

## 実装者向け早見

1. **範囲**: D-71 の全小文字短縮サフィックス（21 具象スカラー型＋固定小数点 `fx`／`qfx`）を字句解析・構文解析・型検査へ導入し、完全型名サフィックスおよび `I` との共存（`E0004` `short_literal_suffix_rejected` / `W1007` `short_literal_suffix` の退役）と、`tsuzuri fmt` による正準短縮サフィックスへの自動正規化を実装する。
2. **触ってはいけない**: `vsc/`、`docs/`、`guide/`、`spec/`（これらは並列レーンの NL03 および Phase 2 統合で更新する）。また `DiagnosticKind::ShortLiteralSuffix` / `ShortLiteralSuffixRejected` の enum バリアント自体は削除せず `tests/diagnostic_kinds.rs` の `RETIRED` へ登録する。
3. **完了の見分け方**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_frontend --test suite_tooling` が通過し、`cargo fmt --all -- --check` と `cargo clippy --workspace --lib --bins -- -D warnings` が警告ゼロで通過する。

## 目的

すべての数値プリミティブ型に対して、16進リテラル・指数表記と衝突せず、大文字・小文字誤認や `1`/`l`/`I` グリフ混同を起こさない短縮サフィックスを提供し、完全型名サフィックスとの後方互換を維持しつつ `tsuzuri fmt` で短縮サフィックスへ統一できるようにする。

## 着手条件と停止条件

### 着手条件

- 依存チケットなし。重い `cargo` コマンドは `node scripts/slot.mjs --` 経由で実行する。

### 停止条件

- `tsuzuri fmt` の正規化結果で `ast_fingerprint` が変化するケースが発生した場合。
- `DiagnosticKind` の既存バリアントを削除しようとした場合（`RETIRED` リストで管理すること）。

## 仕様

1. **短縮サフィックス対応表（正準短縮形）**:
   - 符号付き整数: `y` = `i8`（`sbyte`）、`s` = `i16`、`i` = `i32`、`il` = `i64`、`q` = `i128`（別名 `iq` も受理し `fmt` で `q` に正規化）。
   - 符号なし整数: `uy` = `i8u`（`ubyte`、`byte`）、`us` = `i16u`、`u` = `i32u`、`ul` = `i64u`、`uq` = `i128u`。
   - 多倍長整数: `n` = `bigint`（旧 `I` も受理し `fmt` で `n` に正規化。小数・指数付き `1.5n`／`1.5I` は `BigintSuffixWithFraction` `E0001`）。
   - 2進浮動小数点: `hf` = `f16`、`f` = `f32`、`lf` = `f64`、`qf` = `f128`。
   - 10進浮動小数点: `hm` = `d32`、`m` = `d64`、`qm` = `d128`。
   - 固定幅有理数: `r` = `r64`、`qr` = `r128`。
   - 10進固定小数点: `fx`／`fx<S>` = `fix64<S>`（$0 \le S \le 18$）、`qfx`／`qfx<S>` = `fix128<S>`（$0 \le S \le 38$）。`<S>` 省略時はリテラルの実効小数桁数 `max(0, fractional_digits - exponent - trailing_zeros? いや記述小数桁数: 指数なしなら '.' 以降の文字数、指数ありなら max(0, fractional_digits - exp))` から `S` を決定する（`12.50fx` は記述どおり小数 2 桁なので `fix64<2>`、`1200fx` は `fix64<0>`、`1.2e-3fx` は `fix64<4>`）。上限超過スケールは `FixedPointScaleOutOfRange`（`E1003`）、`0.125fx2` のような有効桁超過は `FixedPointLiteralInexact`（`E1003`）、`0x`/`0b` 基数への付与は `FloatSuffixOnHexOrBinaryLiteral`（`E0001`）で拒否する。
   - 廃止した旧短縮サフィックス `l`・`L`・`UL`・`F`・`M` は `InvalidNumericLiteral`（`E0001`）とし、それぞれ対応する新サフィックス（`il`, `q`, `uq`, `qf` または `f`, `qm` または `m`）を案内する `help` を付与する。
2. **型名サフィックスとの共存と正準形検査の更新**:
   - `Parser::literal` での `record_short_suffix` 呼び出しを廃止し、短縮サフィックスおよび完全型名サフィックス（`i8`〜`r128`、`sbyte`・`ubyte`・`byte`、`I`）の双方を `E0004` / `W1007` なしで受理する。
   - `ShortLiteralSuffix` と `ShortLiteralSuffixRejected` を発行しないようにし、`tests/diagnostic_kinds.rs` の `RETIRED` に `DiagnosticKind::ALL` 順で追加する。
3. **`tsuzuri fmt` における短縮サフィックス正規化**:
   - `formatter::print_tokens` で `TokenKind::Integer`・`TokenKind::Float`・`TokenKind::BigInteger` を出力する際、`lexer::numeric_suffix` で元ソース上のサフィックスを切り出し、完全型名サフィックス（`i8`〜`r128`, `sbyte`, `ubyte`, `byte`）および別名（`iq`, `I`）を正準短縮サフィックス（`y`〜`qr`, `q`, `n`）へ置換して出力する。サフィックスなしリテラル（`0xFFf` のような 16進数を含む）および `fx`／`qfx` リテラルは元の綴りを維持する。

## 設計

- `fx`／`qfx` リテラルは `Lexer::number` でスケール `S` を検証・確定したうえで `TokenKind::Float(format!("{digits}fix{bits}_{scale}"))` に符号化し、`numeric::literal_parts` と `numeric::primitive` で `"fix64_2"` ↔ `Type::FixedPoint(64, Box::new(Type::Length(2)))` を解決する。これにより AST・`syntax_codec`・`constants.rs`・LLVM バックエンドを変更せず、`Checker` の `ExprKind::Float` および単項負符号 `UnaryOp::Negate`（通常経路と `a40` 経路の双方）で `numeric::fixed_point_literal` を呼ぶだけで定数式・パターンマッチ・実行時評価のすべてが動作する。

## 実装手順

1. `src/numeric.rs` と `src/lexer.rs` に案 A の `SHORT_SUFFIXES`、正準短縮サフィックス逆引き `canonical_short_suffix`、`fx`／`qfx` スケール解析、および旧 `l`/`L`/`UL`/`F`/`M` 向け `help` 付きエラーを実装する。
2. `src/check/checker_expr.rs` の `ExprKind::Float` および `UnaryOp::Negate`（`unary_expression_today_with_soft`・`a40_unary_inner`）で `Some(Type::FixedPoint(bits, scale))` サフィックス付きリテラルを `fixed_point_literal` へ接続する。
3. `src/parser.rs`・`src/parse_canonical.rs`・`src/canonical.rs` から `ShortSuffix` の記録・発行を外し、`tests/diagnostic_kinds.rs` の `RETIRED` と `src/explain/` の該当説明を更新する。
4. `src/formatter.rs` の `print_tokens` で数値トークンのサフィックスを正準短縮形へ正規化し、`tests/specs.rs`・`tests/canonical_forms.rs`・`tests/editions.rs`・`tests/formatter.rs` を更新・拡充する。

## テスト計画

- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_frontend --test suite_tooling`

## 受け入れ条件

- [x] 全 21 スカラー型＋`fix64<S>`／`fix128<S>` の短縮サフィックス（`y, uy, s, us, i, u, il, ul, q, iq, uq, n, hf, f, lf, qf, hm, m, qm, r, qr, fx, qfx`）が 10進・16進・2進・負数・`const` を含め仕様どおり型付けされる
- [x] 完全型名サフィックス（`1200d64`, `86i8u`, `99I` 等）も `E0004` なしで共存受理され、旧 `l`/`L`/`UL`/`F`/`M` は `E0001`＋`help` で拒否される
- [x] `tsuzuri fmt` が完全型名サフィックス・`iq`・`I` を正準短縮サフィックスへ決定的に正規化し、全コーパスでべき等性と `ast_fingerprint` 一致を保つ
- [x] `suite_frontend` および `suite_tooling`（`diagnostic_kinds`・`formatter`・`canonical_forms`・`editions` を含む）がすべて通過する

## 実装と検証（2026-12-14）

- **字句解析・数値リテラル体系（`src/numeric.rs`, `src/lexer.rs`, `src/stdlib.rs`, `src/check/checker_expr.rs`）**:
  - 20 種のスカラー短縮サフィックス（`y`, `uy`, `s`, `us`, `i`, `u`, `il`, `ul`, `q`, `iq`, `uq`, `hf`, `f`, `lf`, `qf`, `hm`, `m`, `qm`, `r`, `qr`）、多倍長整数サフィックス `n`（`I` と共存）、および 10進固定小数点サフィックス `fx`/`fx<S>`（`fix64<S>`）・`qfx`/`qfx<S>`（`fix128<S>`）を実装。
  - `fx`/`qfx` のスケール省略時は記述小数桁数と指数から実効スケールを導出し、`Checker` の正値・単項負符号（通常経路・`a40` 経路双方）で `numeric::fixed_point_literal` へ接続。また `stdlib::sources_for` で `n`・`r`/`qr`・`fx`/`qfx` リテラルによる `BigInt`・`Rational`・`Fixed` モジュールの遅延ロードに対応。
  - 旧短縮サフィックス `l`, `L`, `UL`, `F`, `M` を `InvalidNumericLiteral`（`E0001`）＋新サフィックス案内の `help` へ移行。
- **正準形検査とフォーマッタ正規化（`src/parser.rs`, `src/parse_canonical.rs`, `src/canonical.rs`, `src/formatter.rs`）**:
  - `ShortSuffix` の非正準記録・診断発行を停止して `ShortLiteralSuffix` / `ShortLiteralSuffixRejected` を `tests/diagnostic_kinds.rs` の `RETIRED` へ登録し、短縮サフィックスと完全型名サフィックスの共存を実現。
  - `formatter::print_tokens` で `numeric::canonical_short_suffix` を用いて完全型名サフィックス（`i8`〜`r128`, `sbyte`, `ubyte`, `byte`）および別名（`iq`, `I`）を正準短縮形へ正規化し、`suffix_type` での `sbyte`/`ubyte`/`byte` 正規化により全コーパスで `ast_fingerprint` 一致を維持。
- **検証結果**:
  - `cargo fmt --all -- --check`: 通過
  - `cargo clippy --workspace --lib --bins -- -D warnings`: 警告ゼロで通過
  - `cargo nextest run --locked --lib --test suite_frontend --test suite_tooling`: 2031 passed, 0 failed
  - `cargo nextest run --locked --test suite_types specs::`: 10 passed, 0 failed

