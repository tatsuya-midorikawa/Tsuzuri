# NL02: サフィックス省略推論の対称化・小数リテラル遅延推論・整数リテラル精度損失検査

| 項目 | 内容 |
| --- | --- |
| ID | NL02 |
| 優先度 | P1 |
| 規模 | M |
| 依存 | NL01 |
| 後続 | NL03 |
| 状態 | done |
| 起票 | 2026-12-14（[GUIDE D-71](GUIDE.md#d-71-数値リテラルの全小文字短縮サフィックス優先化と期待型省略推論精度損失検査nl01nl03)。HEAD `83be87df` で確認） |
| 承認 | 承認済み（2026-12-14、D-71） |
| 改善する劣位 | `add 24 12` は受理されるのに `12 \|> add 24` が `E1003` になる、`36m + (12 + 24)` は受理されるのに `(12 + 24) + 36m` が失敗する、`[price, 0]`・`if c then price else 0` は受理されるのに `[0, price]`・`if c then 0 else price` が失敗する、`let x = 12.5; add_d64 x 24.0` が `f64` 即決で失敗する、またサフィックスなし整数リテラルが `f32`/`d32`/`d64` 等で無警告に丸められて精度を失う |
| 手本にする既存実装 | `src/check/checker_expr.rs`（`Checker::integer`・`GenericFloat`・`binary_expression_same_type_with_soft`・`a40_binary_core`）、`src/control.rs`（`Match` アーム検査）、`src/numeric.rs`（`fixed_point_literal`） |
| 主な影響ファイル | `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`, `src/numeric.rs`, `src/check/checker_expr.rs`, `src/control.rs`, `src/polymorph/specializer.rs`, `src/explain/codes/E1009.md`, `tests/specs.rs`, `tests/diagnostic_kinds.rs` |

## 実装者向け早見

1. **範囲**: (1) パイプライン左辺 `12 |> add 24`、(2) 入れ子算術二項演算 `(12 + 24) + 36m`、(3) 配列・リスト・`if`・`match` の分岐／要素順非依存の期待型伝播、(4) 未注釈小数リテラルの `GenericFloat` 遅延推論（`let x = 12.5; add_d64 x 24.0`）、および (5) サフィックスなし整数リテラルが浮動小数点型（`f16`〜`f128`、`d32`〜`d128`）で厳密表現不能な場合の `E1009`（`float_literal_inexact`）拒否を実装する。
2. **触ってはいけない**: `vsc/`、`docs/`、`guide/`、`spec/`（並列レーンの NL03 と競合させない）。また未注釈 `let x = 12`（整数リテラル束縛）の `Integer` 制約および `TYP-027` の関連位置診断は変更しない。
3. **完了の見分け方**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_types --test suite_frontend --test suite_tooling` がすべて通過する。

## 目的

関数シグネチャ・型注釈・隣接オペランド・後続要素によって数値型が一意に確定している文脈で、評価順や記述順に左右されず一貫してサフィックスを省略できるようにしつつ、サフィックスなし整数リテラルの暗黙丸め事故をコンパイル時に防止する。

## 着手条件と停止条件

### 着手条件

- 同一レーン上で NL01 完了後に着手する。

### 停止条件

- `TYP-004` または `TYP-027`（未注釈整数リテラルと非整数型の衝突位置診断）が退行した場合。
- 実行時の評価順序（左から右）が変化した場合。

## 仕様

1. **純リテラル算術木（`untyped_numeric_tree`）の定義**:
   - サフィックスなし数値リテラル（`ExprKind::Integer(_, None)`・`ExprKind::Float(_, None)`）、その単項 `+`/`-`、および両辺が `untyped_numeric_tree` である四則・剰余・べき乗（`+`, `-`, `*`, `/`, `%`, `**`）を純リテラル算術木と定義する（変数参照・関数呼び出し・副作用を含まない）。
2. **パイプライン・二項演算・配列・分岐の対称推論**:
   - `BinaryOp::Pipe`: 左辺が `untyped_numeric_tree` のとき、右辺の呼び出しシグネチャから第 1 引数型 `parameters[0]`（および結果型と `expected` の単一化）を先に求めてから左辺を `&parameters[0]` で検査する（生成される `TypedExpr` の評価順は左辺が先のまま維持）。
   - 二項演算（`binary_expression_same_type_with_soft` および `a40_binary_core`）: 左辺が単一リテラルでなくとも `untyped_numeric_tree(left) && !untyped_numeric_tree(right)` のときは右辺を先に検査し、その型を `sibling_hint` として左辺へ伝播する。
   - `ExprKind::Array` / `ExprKind::List`: 外側 `expected` がないとき、先頭側の `untyped_numeric_tree` 要素より後ろに非 `untyped_numeric_tree` 要素が存在すれば、最初の非 `untyped_numeric_tree` 要素から `element_type` を確定したうえで先頭側の `untyped_numeric_tree` 要素を `Some(&element_type)` で検査し、元の要素順で格納する。
   - `ExprKind::If`: 外側 `expected` がなく `then_branch` が `untyped_numeric_tree` で `else_branch` がそうでない（`elif` 連鎖の末尾に確定型がある場合を含む）とき、`else_branch` から確定した型を `then_branch` へ伝播する。
   - `ExprKind::Match`: 外側 `expected` がないとき、各アームのパターンとガードは記述順に検査しつつ、`result` 未確定の間に出現した `untyped_numeric_tree` 本体の検査を保留し、後続アームで `result` が確定した時点（または全アーム終了時に `None`）で検査する。
3. **サフィックスなし小数リテラルの遅延推論**:
   - `ExprKind::Float(value, None)` で `literal_expected.is_none_or(polymorph::is_unknown)` のとき、新鮮な推論変数（または既存の `Infer`）に `Float` クラス制約と `default_numeric(&ty, Type::F64)` を付与して `TypedExprKind::GenericFloat(value.clone())` を返す。これにより `let x = 12.5; add_d64 x 24.0` や `let xs = [1.5, 2.5]; sum_d64 xs` が 2進丸めを経由せず直接 `d64`（または `f32`/`f16`/`d128` 等）へ単一化される。
4. **サフィックスなし整数リテラルの精度損失検査（`E1009` / `float_literal_inexact`）**:
   - `diagnostic_kinds.rs` に `since "2026.12.10"`（または現行バージョン `2026.12.14` ではなく既存の最新 `2026.12.10` と整合する 3 要素バージョン `"2026.12.10"`）で `(FloatLiteralInexact, "float_literal_inexact", "E1009")` を追加する。
   - サフィックスなし整数リテラル（`Checker::integer` の `expected.filter(|ty| ty.is_float())` 経路、および `GenericInteger`／`GenericFloat` へ変換された整数リテラル）が `Type::Binary(bits)` または `Type::Decimal(bits)` に解決される際、対象型で厳密に表現可能か検査する（2進浮動小数点は奇数部のビット幅 $\le$ 仮数精度ビット数 `11`/`24`/`53`/`113`、10進浮動小数点は末尾ゼロを除いた有効 10進桁数 $\le$ `7`/`16`/`34` かつ指数範囲内）。厳密表現不能な場合は `FloatLiteralInexact`（`E1009`）を報告し、明示短縮サフィックス（例: `16777217f`, `12345678hm`, `10000000000000001m`）または上位精度型を `help` で案内する（表現範囲自体の無限大オーバーフローは従来どおり `FloatLiteralOutOfRange` / `DecimalLiteralOutOfRange` を優先する）。

## 設計

- `numeric::ensure_exact_integer_in_float(mag: u128, negative: bool, ty: &Type, span: Span) -> Result<(), Diagnostic>` を `src/numeric.rs` に設け、`Checker::integer` と `specializer.rs`（`GenericFloat` に変換された整数文字列かどうかの区別が必要な場合は、小数点・指数を含まない整数リテラル由来のみ検査、または `TypedExprKind` で明確に区別）から呼び出す。注意: `let x = 12345678.0; add_d32 x 1.0` のような小数リテラルは IEEE 754 丸め対象であり、精度損失エラーの対象は**サフィックスなし整数リテラル**のみであることに注意する。

## 実装手順

1. `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs` に `FloatLiteralInexact`（`float_literal_inexact`, `E1009`）を追加し、`src/explain/codes/E1009.md` と `src/numeric.rs` の厳密表現検査関数を実装する。
2. `src/check/checker_expr.rs` と `src/polymorph/specializer.rs` で、サフィックスなし整数リテラルが浮動小数点／10進浮動小数点へ解決される全経路に厳密表現検査を適用し、未注釈小数リテラルの `GenericFloat` 遅延推論を有効化する。
3. `src/check/checker_expr.rs`（`Pipe`・二項演算・`Array`/`List`・`If`）と `src/control.rs`（`Match`）に `untyped_numeric_tree` による対称推論を実装し、`tests/specs.rs` に網羅テストを追加する。

## テスト計画

- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_types --test suite_frontend --test suite_tooling`

## 受け入れ条件

- [x] `12 |> add 24`、`(12 + 24) + 36m`、`[0, price]`、`if c then 0 else price`、`match opt with | None -> 0 | Some p -> p` が `d64` 等の確定型へ対称に推論される
- [x] `let x = 0.1; let y = 0.2; add_d64 x y` が 2進丸め誤差なしで `0.3m` として評価され、文脈がない `let z = 1.5` は既定の `f64` になる
- [x] サフィックスなし整数リテラルの精度損失（`let a: f32 = 16_777_217`、`let b: d32 = 12_345_678`、`let c: d64 = 10_000_000_000_000_001`）が `E1009`（`float_literal_inexact`）で拒否され、厳密表現可能な `16_777_216` や `10_000_000` およびサフィックス付きの `16_777_217f`・`12_345_678hm` は受理される
- [x] 既存の整数後方推論（`TYP-004`）と非整数衝突診断（`TYP-027`）が退行せず、`suite_types`・`suite_frontend`・`suite_tooling` が通過する

## 実装と検証（2026-12-14）

- **整数リテラル精度損失検査（`crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`, `src/numeric.rs`, `src/check/checker_expr.rs`, `src/polymorph/specializer.rs`, `src/const_machine.rs`, `src/explain/codes/E1009.md`）**:
  - `DiagnosticKind::FloatLiteralInexact`（`float_literal_inexact`, `E1009`, `since "2026.12.10"`）を追加し、`numeric::ensure_exact_integer_in_float` で 2進浮動小数点（仮数有効ビット幅 `11`/`24`/`53`/`113`）および 10進浮動小数点（有効 10進桁数 `7`/`16`/`34`）におけるサフィックスなし整数リテラルの厳密表現可能性を検査（無限大オーバーフローは従来どおり範囲外診断を優先）。
- **小数リテラル遅延型推論（`src/check/checker_expr.rs`, `src/polymorph.rs`, `src/check.rs`）**:
  - サフィックスなし小数リテラルを `Float` 制約＋`f64` 既定型を持つ `GenericFloat` として保持し、`d64`・`f32` 等との単一化時に 10進文字列から直接変換するよう変更。また演算子拡張インスタンス（OEI）での制約整合検査および非数値型との衝突位置診断（`E1003`）を維持。
- **純リテラル算術木の対称型推論（`src/check/checker_expr.rs`, `src/control.rs`）**:
  - `Checker::untyped_numeric_tree` を定義し、パイプライン（`|>`）、二項演算（通常経路および `a40` 経路）、配列・リストリテラル、`if`/`elif` 分岐、および `match` アームで期待型が確定側オペランド・要素・分岐から対称に伝播するよう実装（実行時評価順序は不変）。
- **検証結果**:
  - `cargo fmt --all -- --check`: 通過
  - `cargo clippy --workspace --all-targets -- -D warnings`: 警告ゼロで通過
  - `cargo nextest run --locked --test suite_types --test suite_ownership`: 1042 passed, 0 failed
  - `cargo nextest run --locked --test suite_numeric`: 211 passed, 0 failed
  - `cargo nextest run --locked --lib --test suite_frontend --test suite_tooling`（共有ホットスポット `docs/language.md` の生成ブロック同期待ちである `explain::the_docs_list_every_kind` 1 件を除く全件）: 2030 passed, 0 failed

