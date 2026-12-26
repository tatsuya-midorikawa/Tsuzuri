# GC31: `new [T; N] (count, initializer)` と書くと、`E1005` を報告せずに、コンパイラと言語サーバーがパニックして終わる

| 項目 | 内容 |
| --- | --- |
| ID | GC31 |
| 分類 | 不具合（誤ったプログラムでのコンパイラのパニック） |
| 優先度 | P2（プログラムは元から誤りだが、位置も理由も示されず、ほかのエラーも失われる。エディターでは、入力した時点で言語サーバーが終了する） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW19](../../_perfs/_completed/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 関連 | – |
| 親 | [PW19](../../_perfs/_completed/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（モデルのためのテストを書いていて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（仕様に書かれた診断を報告する修正） |
| 影響 | `tsuzuri check`・`build`・`run` と `tsuzuri lsp`。最適化レベルとターゲットによらない |
| 主な影響ファイル | `src/check/checker_expr.rs`（`ExprKind::NewArray`・`ExprKind::NewList` の検査）, `tests/fixed_arrays.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def main :: unit -> i32 = \_ ->
    let squares = new [i64; 4] (4, \i -> i * i)
    do! IO.puts $"{squares[3]}"
    0
```

- 実際の結果: 終了コードは 101 です。`check --json`・`run`・`build` でも同じで、`check --json` は標準出力に何も書きません。

```text
$ tsuzuri check Main.tz

thread 'tsuzuri-frontend' (29115161) panicked at src/check/checker_expr.rs:2975:21:
internal error: entered unreachable code: the parser requires a collection type after 'new'
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
```

同じファイルの別の関数に型エラーがあっても、そのエラーは報告されません。`tsuzuri lsp` に、この式を含む文書を `textDocument/didOpen` で送ると、言語サーバーも同じパニックで終了します（終了コード 101）。

- 期待する結果と根拠: `new` の位置の `E1005` です。`docs/language/03-types-and-memory.md` の「スタックとヒープ（`new`）」は、「固定長配列 `[T; N]` も値型であり、`new` と組み合わせると `E1005` です。」と書いています。リテラルの形 `let squares: [i64; 4] = new [0, 1, 4, 9]` は、今も正しく `E1005`（`new_on_fixed_array`）になります。

- 原因（行番号は HEAD `53d32133` のもの）: `src/parser.rs` の `new_collection`（7477 行）は、`new` の後が `[` か `[|` であることだけを確かめ、型を `type_primary`（7512 行）で読みます。`type_primary` は `[T; N]` も受理します。
  `src/check/checker_expr.rs` の `NewArray`・`NewList` の検査（2971〜2976 行）は、型が `Type::Array` か `Type::List` だと仮定し、それ以外で `unreachable!` を呼びます。リテラルの形を検査する `NewLiteral`（2992 行付近）には、固定長配列の診断があります。

- 同じ原因のほかの形: `const N: i64 = 4` を使う `new [i64; N] (4, ..)` と、引数の型 `[i64; N]` の長さ `N` を使う `new [i64; N] (4, ..)` もパニックします。どこからも呼ばない関数の中でも同じです。`new [i64..] (4, ..)` は `E1005`、`new [|i64; 4|] (4, ..)` は `E0002` を正しく報告します。

- 見つけ方: 大きい値を持つ `HashMap` のテストを書いていて見つけました。モデルは使っていません。

## 進め方

1. `src/check/checker_expr.rs:2974` の `let … else` の `unreachable!` を、`DiagnosticKind::NewOnFixedArray` の診断を返す処理に変えます。位置は `expression.span` にします。リテラルの形の文言（`remove 'new'`）に従って `new` を消しても、この形は正しいプログラムになりません。
   そこで、`'new' creates a heap array or list; use 'FixedArray.init initializer' with an expected type '[T; N]' to create a fixed-length array value` と報告します。`let squares: [i64; 4] = FixedArray.init (\i -> i * i)` は、今も正しく動きます。
2. `tests/fixed_arrays.rs` の `fixed_array_literals_need_the_expected_length` に、`new [i64; 2] (2, \i -> i)` と、`const` の長さの形が `E1005` になるテストを足します。

## 受け入れ条件

- [x] `tsuzuri check Main.tz` が、2 行目の `new` の位置に `E1005` を 1 件報告して、終了コード 1 で終わる。`check --json` は、同じ診断を kind `new_on_fixed_array` で出力する。
- [x] `def broken :: i64 -> i64 = \x -> x + "a"` を `Main.tz` の先頭に足すと、`E1003` と `E1005` の両方が報告される。
- [x] `const N: i64 = 4` を使う `new [i64; N] (4, \i -> i)` と、`def f :: own [i64; N] -> i64` の本体の同じ式も `E1005` になる。
- [x] `new [[i64; 2]] (3, \i -> [i, i * i])`（固定長配列を要素に持つ配列）と `new [|i64|] (2, \i -> i)` は、今と同じく受理される。
- [x] `tsuzuri lsp` に `Main.tz` を `textDocument/didOpen` で送ると、`E1005` の診断が届き、言語サーバーは動き続ける。
- [x] `cargo nextest run --locked --test suite_stdlib fixed_arrays::` が通る。

## 対象外

- 言語サーバーが、検査中のパニックを捕まえて動き続けるようにすること。

## 実装と検証（2026-12-26）

- 実装:
  - `src/check/checker_expr.rs`: `ExprKind::NewArray`・`ExprKind::NewList` で注釈が `Type::FixedArray(..)` に解決された場合に `unreachable!` の代わりに `DiagnosticKind::NewOnFixedArray`（`E1005`、`'new' creates a heap array or list; use 'FixedArray.init initializer' with an expected type '[T; N]' to create a fixed-length array value`）を返すようにした（`ty.contains_error()` のときは `TypedExpr::error` を返す）。
  - `tests/fixed_arrays.rs`: `fixed_array_literals_need_the_expected_length` にリテラル長・`const` 長・型シグネチャ長パラメーターの `new [i64; ...] (...)` が `E1005` になる検証と、`new [[i64; 2]] (...)`・`new [|i64|] (...)` が受理される検証を追加した。
- 検証:
  - `cargo fmt --all -- --check`: 通過
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --all-targets -- -D warnings`: 通過（警告 0 件）
  - `suite_stdlib -E 'test(fixed_arrays::)'`: `23 passed, 377 skipped`
  - `target/debug/tsuzuri check`・`check --json`（stderr の JSON、`kind: "new_on_fixed_array"`）・`broken` 併用（`E1003`＋`E1005`）・`const N`・引数長パラメーター `N`・`new [[i64; 2]]`・`new [|i64|]`・`tsuzuri lsp` の `textDocument/didOpen`（`E1005` 受信後に `shutdown`/`exit` が終了コード 0）をすべて確認。
- `tsuzuri-docs` 同期対象: なし（既存仕様どおりの `E1005`）。
- 変更ファイル: `src/check/checker_expr.rs`, `tests/fixed_arrays.rs`, `_features/_completed/GC31-new-fixed-array-reports-e1005.md`。
