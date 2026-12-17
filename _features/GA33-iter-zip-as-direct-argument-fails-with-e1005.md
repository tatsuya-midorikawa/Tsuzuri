# GA33: `Iter.zip` を、`Iterator` の制約を持つ別の関数の引数に直接書くと、`E1005`（no Iterator instance）になる（第 1 引数が呼び出しの式のとき）

| 項目 | 内容 |
| --- | --- |
| ID | GA33 |
| 分類 | 不具合（型推論の順序。受理するべきプログラムを拒否する） |
| 優先度 | P2（2 つの反復子を組にする基本の形が、書き方によって通らない。`let` に束縛するか、パイプラインで書けば通る） |
| 規模 | S〜M（原因の箇所は未特定。原因の特定を含む） |
| 依存 | [PW04](../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md), ([GA34](GA34-pipeline-lambda-parameter-not-inferred-from-left-operand.md)) |
| 後続 | [GA32](GA32-two-parameter-lambda-calling-debug-print-fails-with-e1015.md), [PW08](../_perfs/PW08-wave8-defects-found-by-the-functional-style-audit.md) |
| 関連 | [C19](_completed/C19-zero-alloc-value-iterator-protocol.md)（`std/Iter.tz`）, [GA27](GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md)（調査の中で見つけた。参照の要素とは無関係）, [PR71](../_perfs/PR71-single-law-stream-fusion-and-state-machine-seq.md)（`Iter` の連鎖を使う） |
| 親 | [PW08](../_perfs/PW08-wave8-defects-found-by-the-functional-style-audit.md)（Wave 8。トレイン 1 のレーン A） |
| 状態 | todo |
| 起票 | 2026-12-17（性能の Wave 7 の起票の調査で見つけた既存の問題。HEAD `83f62df9`、`tsuzuri 2026.12.14+stable.1`。独立レビューは未実施） |
| 承認 | 不要（受理するべきプログラムを受理する） |
| 影響 | `Iter.count`・`Iter.fold` など、`Iterator<'it, 'a>` の制約を持つ関数の引数に `Iter.zip (呼び出しの式) (…)` を直接書く形 |
| 主な影響ファイル | `src/check/checker_expr.rs`, `src/polymorph.rs`, `tests/iteration_protocol.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現（2026-12-17、macOS Arm64、`target/release/tsuzuri check <dir> --no-kg`）:

```text
Iter.count (Iter.zip (Iter.range 0 4) (Iter.range 0 3))
// 1:6: error[E1005]: no Iterator instance for Iter.Zip<Iter.RangeIter, an undetermined type>
```

- 範囲（同じ日に確かめた結果。[GA27](GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md) の調査の結果を含む）:

| 形 | 結果 |
| --- | --- |
| `Iter.count (Iter.zip (Iter.range 0 4) (Iter.range 0 3))` | `E1005` |
| `Iter.count (Iter.zip (Iter.slice (ref xs)) (Iter.slice (ref xs)))` | `E1005` |
| `let z = Iter.zip (Iter.range 0 4) (Iter.range 0 3)` の後に `Iter.count z` | 通る |
| 第 1 引数が局所値（`let a = Iter.range 0 4` の後に `Iter.count (Iter.zip a (Iter.range 0 3))`） | 通る |
| パイプライン（`a \|> Iter.zip b \|> Iter.count`）、`for (a, b) in Iter.zip … do` | 通る |
| `Iter.chain` を同じ形で書く | 通る |

- 見込みの原因（確かめていない）: 外側の関数の `Iterator` の制約を、`zip` の第 2 引数の型が決まる前に解決する。`Iter.zip` の署名は `(Iterator<'first, 'a>, Iterator<'it, 'b>) => own 'first -> own 'it -> Zip<'first, 'it>`（`std/Iter.tz:706`）で、主語（最後の引数）の型 `'it` が、結果の型の第 2 引数になる。

## 進め方

1. 原因を特定する。`Iter.chain`（同じ形で通る）との違いを、インスタンスの解決の時点で比べる。
2. 入れ子の呼び出しの引数の型が決まってから、外側の制約を解決する。確認: `cargo nextest run --locked --test suite_stdlib iteration_protocol::` が通る。
3. 「現状」の表の各行をテストに足す（`tests/iteration_protocol.rs`）。期待値は、短い方の長さ（3）と、`let` に束縛した形の結果から決める。

## 受け入れ条件

- [ ] 「現状」の表で `E1005` の 2 つの形が受理され、`let` に束縛した形と同じ結果を返す。
- [ ] 表で「通る」の形が変わらず通る。インスタンスのない型（反復子でない値を `Iter.zip` へ渡す形）は、今までどおり `E1005` になる。

## 対象外

- 参照の要素を持つ反復子のアダプタの借用検査（[GA27](GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md)）。
