# GA32: 引数を 2 つ取るラムダ式の本体で `Debug.print` に式を渡すと、`let` の行で `E1015`（infinite inferred type）になる

| 項目 | 内容 |
| --- | --- |
| ID | GA32 |
| 分類 | 不具合（型検査。原因と関係の薄い文言のエラーになる） |
| 優先度 | P3（`let show: i64 -> i64 -> unit = …` と型を書けば通る。起きる形が狭い） |
| 規模 | S（原因の特定を含む） |
| 依存 | [PW04](../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md), ([GA33](GA33-iter-zip-as-direct-argument-fails-with-e1005.md)) |
| 後続 | [PW08](../_perfs/PW08-wave8-defects-found-by-the-functional-style-audit.md) |
| 関連 | [GA29](GA29-let-bound-lambda-as-callback-fails-with-e1003.md)（調査の中で見つけた）, [G99](_completed/G99-generic-call-result-as-ref-argument-fails-with-e1003.md)（`Debug.print` の借用の仮引数への期待型） |
| 親 | [PW08](../_perfs/PW08-wave8-defects-found-by-the-functional-style-audit.md)（Wave 8。トレイン 1 のレーン A） |
| 状態 | todo |
| 起票 | 2026-12-17（性能の Wave 7 の起票の調査で見つけた既存の問題。HEAD `83f62df9`、`tsuzuri 2026.12.14+stable.1`。独立レビューは未実施） |
| 承認 | 不要（受理するべきプログラムを受理する。仕様どおりの動作だった場合は、手順 1 で記録して閉じる） |
| 影響 | 型注釈のない 2 引数のラムダ式の本体で、未確定の型の式を `Debug.print` へ渡す形 |
| 主な影響ファイル | `src/check/checker_expr.rs`, `tests/frontend.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現（2026-12-17、macOS Arm64、`target/release/tsuzuri check <dir> --no-kg`）:

```text
let show = \a b -> Debug.print (a + b)
show 1 2
// 1:32: error[E1015]: infinite inferred type
```

- 範囲（同じ日に確かめた結果）:

| 形 | 結果 |
| --- | --- |
| `let show = \a b -> Debug.print (a + b)` | `E1015`（`let` の行） |
| `let show = \a b -> Debug.print a` の後に `show 1 2` | `E1013`（`borrow requires a local place`。呼び出しの行） |
| `let show = \a -> Debug.print a` の後に `show 1` | 通る |
| `let show: i64 -> i64 -> unit = \a b -> Debug.print (a + b)` | 通る |
| `let add = \a b -> a + b`、`let f = \a b -> String.len (a + b)` | 通る |
| 利用者の `def g :: ref i64 -> i64` に対する `let f = \a b -> g (a + b)` | 通る |

- 見込みの原因（[GA29](GA29-let-bound-lambda-as-callback-fails-with-e1003.md) の調査による。確かめていない）: `coerce_argument`（`src/check/checker_expr.rs:6386` から）が、型変数のままの値の型を、`Debug.print` の仮引数の `ref 'a` と単一化する。

## 進め方

1. 原因を特定する。2 行目の形の `E1013` が同じ原因かも確かめる。仕様どおりの拒否だった場合は、理由と、利用者に見せる文言の改善案をこのチケットに記録する。
2. 型が未確定の値の式を借用の仮引数へ渡すとき、型変数を参照の型に決めない。G99 の修正（値の式の実引数への、外側の借用のヒントの早い単一化をやめる）と同じ扱いにする。確認: `cargo nextest run --locked --test suite_frontend frontend::` が通る。
3. 「現状」の表の各行をテストに足す（`tests/frontend.rs`）。

## 受け入れ条件

- [ ] 「現状」の表の 1 行目と 2 行目の形が受理され、`show 1 2` が `3`（2 行目は `1`）を出力する。
- [ ] G99 のテスト（`g99_generic_call_result_as_borrowed_argument_borrows_temporary`）が変わらず通る。

## 対象外

- `Debug.print` 以外の組み込み関数で同じ形が起きるかの網羅。手順 1 で、原因の経路から対象を決める。
