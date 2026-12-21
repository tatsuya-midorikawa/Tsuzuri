# GA51: 関数値の本体で `ref mut` の仮引数へ一時値を渡すと、ラムダ式の本体の位置ではなく、関数値を呼ぶ位置で `E1003`（expected ref mut …, found i32）になる

| 項目 | 内容 |
| --- | --- |
| ID | GA51 |
| 分類 | 不具合（診断の位置と文言） |
| 優先度 | P3（拒否されるプログラムで、エラーの位置と文言が原因を指さない。受理するべきプログラムを拒否してはいない） |
| 規模 | S |
| 依存 | [PW08](../../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md) |
| 後続 | [PW10](../../_perfs/_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) |
| 関連 | [GA32](_completed/GA32-two-parameter-lambda-calling-debug-print-fails-with-e1015.md)（実装中に見つけた。共有参照の `ref 'a` の仮引数を直した） |
| 親 | [PW10](../../_perfs/_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) |
| 状態 | done |
| 起票 | 2026-12-18（Wave 8（PW08）の実装とレビューの中で見つけた問題。`train/all`（Wave 8 の 9 件を統合したコンパイラ）と、Wave 8 の前のコンパイラ（`tsuzuri 2026.12.14+stable.1`）で再現を確かめた。独立レビューは未実施） |
| 承認 | 不要（診断の位置と文言を直す。受理するプログラムは変えない） |
| 影響 | 型を書かない `let` のラムダ式の本体で、`ref mut 'a` の仮引数に演算の結果などの一時値を渡す形 |
| 主な影響ファイル | `src/check/checker_expr.rs`, `tests/parameter_conventions.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現（2026-12-18、macOS Arm64。Wave 8 を統合したコンパイラ）:

```text
def bump :: ref mut 'a -> unit = \_x -> ()
let f = \a b -> bump (a + b)
f 1 2
// 3:3: error[E1003]: expected ref mut an undetermined type, found i32
// 3:5: error[E1003]: expected ref mut an undetermined type, found i32
```

- 一時値 `a + b` は排他借用の場所にならないので、プログラムを拒否するのは正しい動作です。ただし、エラーは呼び出し `f 1 2` の実引数の位置に出て、原因の `bump (a + b)` を指しません。
- GA32 は、共有参照の `ref 'a` の仮引数への同じ形（`Debug.print (a + b)`）を直しました。`ref mut 'a` の場合は、型変数が `ref mut` の型に決まり、呼び出しの位置で整数と合わずにエラーになります。

## 進め方

1. 原因を確かめる（GA32 の `coerce_argument` の変更が、`ref mut` を対象にしていない理由と、型変数が決まる時点）。
2. `bump (a + b)` の位置で、一時値を排他借用できないことを示す診断にする。確認: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership parameter_conventions::`。
3. 再現のプログラムで、エラーの位置が `a + b` を指すことを確かめるテストを足す。

## 受け入れ条件

- [x] 「現状」のプログラムのエラーが、`bump (a + b)` の `a + b` の位置に出て、一時値を排他借用できないことを示す。
- [x] GA32 のテストが変わらず通る。

## 対象外

- 一時値を `ref mut` の仮引数へ渡せるようにすること（言語の規則の変更）。

## 実装と検証（2026-12-21）

- **原因**: `src/check/checker_expr.rs` の `argument_with_pending` が、場所にならない一時値の式を `self.shared_reference(expected)` のときだけ `temporary_argument` に渡していた。`ref mut 'a` では `bump (a + b)` が `self.expression(expression, Some(expected))` へ落ち、`ref mut ?a` が `a` と `b` に伝播して呼び出し位置 `f 1 2` の `E1003` になっていた。
- **変更**:
  - `src/check/checker_expr.rs`: `exclusive_reference` を追加し、`argument_with_pending` で場所にならない一時値式（`BinaryOp::Pipe` を除く `Binary`、`Unary`、`Cast`、`String`、`ByteString`、`Interpolated`、`Array`、`List`、`Tuple`）を `exclusive_reference(expected)` の場合にも `temporary_argument` に渡すようにした。`ExprKind::Checked(inner)` は `checked_arithmetic = true` を設定して元の期待参照型のまま `argument_with_pending(inner, expected, pending)` へ委譲する（`bump (@checked (ref mut x))` を受理しつつ `bump (@checked (a + b))` は `E1013`: Copilot Round 2 指摘）。`BinaryOp::Pipe` は `ref mut x |> pick_mut` が `ref mut` を返すため除外し、数値リテラル等も既存テストとの互換のため変更しなかった。
  - `temporary_argument` を `Type::Reference(inner, mutable)` 対応にし、`mutable` で `value.ty` が `Type::Reference(_, true)` でも `Type::Error` でもない場合は引数式の `span` で `E1013`（`DiagnosticKind::BorrowOfTemporary`: `"borrow requires a local place; bind the temporary with 'let' first"`）を返すようにした。
  - `tests/parameter_conventions.rs`: `ref_mut_temporary_arguments_report_at_the_argument` を追加（`f 1 2`・未呼び出し `let f = \a b -> bump (a + b); 0`・`bump (1 + 2)`・`bump (@checked (a + b))` がそれぞれ引数式の位置で `E1013` になること、および `bump (ref mut x |> pick_mut)`・`bump (@checked (ref mut x))` が 2026/2027/2028 で通ることを確認）。
- **検証**:
  - `cargo fmt --all -- --check`: 成功
  - `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 成功
  - `node scripts/slot.mjs -- cargo test --locked --test suite_ownership parameter_conventions::`: 67 passed（既存）
  - `node scripts/slot.mjs -- cargo test --locked --test suite_ownership parameter_conventions::ref_mut_temporary_arguments_report_at_the_argument`: 1 passed（新規）
  - `node scripts/slot.mjs -- cargo test --locked --test suite_frontend`: 634 passed（`diagnostics`, `diagnostic_kinds`, `diagnostic_v2` を含む。`suite_diagnostics` ターゲットはこのリポジトリに存在しないため、`suite_frontend` 全体を実行）
- **変更ファイル**: `src/check/checker_expr.rs`, `tests/parameter_conventions.rs`, `_features/_completed/GA51-ref-mut-temporary-in-function-value-reports-at-the-call.md`
- **注記**: 遅延されるホットスポット文書（`docs/language.md`, `docs/architecture.md`, `_features/README.md`, `_perfs/README.md`）および `gen-docs` / `repo-kb build` はバッチ統合時にまとめて更新する。
