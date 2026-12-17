# GA31: `Array.map`・`List.map` の引数に部分適用を直接書くと `E1003` になる（`Array.map (add 3) xs`。`let` に束縛するか、ラムダ式で包むと通る）

| 項目 | 内容 |
| --- | --- |
| ID | GA31 |
| 分類 | 不具合（型検査。受理するべきプログラムを拒否する） |
| 優先度 | P2（部分適用をコールバックに渡す書き方は、関数型の書き方の基本の形である。`let add3 = add 3` と束縛するか、`\\v -> add 3 v` と書けば通る） |
| 規模 | S（型検査の、呼び出しの結果への期待型の伝播の 1 経路の見込み。原因の特定を含む） |
| 依存 | [PW04](../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md), ([GA29](GA29-let-bound-lambda-as-callback-fails-with-e1003.md)) |
| 後続 | [GA34](GA34-pipeline-lambda-parameter-not-inferred-from-left-operand.md), [PW08](../_perfs/PW08-wave8-defects-found-by-the-functional-style-audit.md) |
| 関連 | [GA29](GA29-let-bound-lambda-as-callback-fails-with-e1003.md)（`let` に束縛したラムダ式を同じ位置へ渡すと `E1003` になる。経路が別）, [G99](_completed/G99-generic-call-result-as-ref-argument-fails-with-e1003.md)（借用の仮引数への期待型の早い単一化）, [A27](_completed/A27-call-argument-reference-hint.md), [PW07](../_perfs/PW07-wave7-general-mechanisms-for-functional-style-parity.md)（関数型の書き方の計測） |
| 親 | [PW08](../_perfs/PW08-wave8-defects-found-by-the-functional-style-audit.md)（Wave 8。トレイン 1 のレーン A） |
| 状態 | todo |
| 起票 | 2026-12-17（性能の Wave 7 の起票の調査で見つけた既存の問題。HEAD `83f62df9`、`tsuzuri 2026.12.14+stable.1`。独立レビューは未実施） |
| 承認 | 不要（受理するべきプログラムを受理する。仕様どおりの動作だった場合は、手順 1 で記録して閉じる） |
| 影響 | edition 2027 以降で、名前 `Array.map`・`List.map` は、要素を借用で読む版（`Array.mapr` など）に解決される（[GA29](GA29-let-bound-lambda-as-callback-fails-with-e1003.md) の「原因」）。この位置に、2 引数以上の関数の部分適用を直接書くと拒否される |
| 主な影響ファイル | `src/check/checker_expr.rs`, `tests/parameter_conventions.rs`, `tests/frontend.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現（2026-12-17、macOS Arm64、`target/release/tsuzuri check <dir> --no-kg`）:

```text
def add :: i64 -> i64 -> i64 = \a b -> a + b
let xs = [1, 2, 3]
Array.sum (ref (Array.map (add 3) (ref xs)))
// 3:27: error[E1003]: expected ref an undetermined type, found i64
```

- 範囲（同じ日に確かめた結果）:

| 形 | 結果 |
| --- | --- |
| `Array.map (add 3) (ref xs)`、`xs \|> Array.map (add 3) \|> Array.sum` | `E1003` |
| `List.map (add 3) (ref xs)` | `E1003` |
| `let add3 = add 3` の後に `Array.map add3 (ref xs)` | 通る |
| `Array.map (\v -> add 3 v) (ref xs)` | 通る |
| `Array.fold add 0 (ref xs)`、`Array.filter (gt 1) (ref xs)`、`Iter.map (add 3) …`、`Maybe.map (add 3) …` | 通る |

- 見込みの原因（[GA29](GA29-let-bound-lambda-as-callback-fails-with-e1003.md) の調査による。確かめていない）: 呼び出しの式 `add 3` の結果の型を、実引数の検査の前に、期待型（要素を借用で読むコールバックの型）とそのまま単一化する（`call_expression_with_soft`、`src/check/checker_expr.rs:1291` から）。`let` に束縛した形は、期待型なしで `i64 -> i64` に決まってから、コールバックの規約の変換（adapter）を通る。

## 進め方

1. 原因を特定する。`Array.map (add 3) (ref xs)` の検査で、`ref` が入る場所を確かめる。仕様どおりの拒否だった場合は、理由をこのチケットに記録して閉じる。
2. 直接書いた部分適用を、`let` に束縛した形と同じ型に決め、同じ規約の変換を通す。[GA29](GA29-let-bound-lambda-as-callback-fails-with-e1003.md) の D1（adapter の 1 回目の試しを、制約が保たれるときだけ成功にする）と同じ関数を変える見込みなので、GA29 の後に着手する。確認: `cargo nextest run --locked --test suite_ownership parameter_conventions::` と `cargo nextest run --locked --test suite_frontend frontend::` が通る。
3. 「現状」の表の各行をテストに足す（`tests/parameter_conventions.rs`）。期待値は、`let` に束縛した形と同じ結果（`[4, 5, 6]` の合計 15）にする。

## 受け入れ条件

- [ ] 「現状」の表で `E1003` の 3 つの形が受理され、`let` に束縛した形と同じ結果を返す（Native と `wasm32`、`-O0` と `-O3`）。
- [ ] 表で「通る」の形と、G99・A27 のテストが変わらず通る。

## 対象外

- `let` に束縛したラムダ式（[GA29](GA29-let-bound-lambda-as-callback-fails-with-e1003.md)）。
- 部分適用をコールバックに渡したときの性能（[PR70](../_perfs/PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md)）。
