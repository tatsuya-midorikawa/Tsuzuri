# GA46: 部分適用を入れ子にしてコールバックに直接書くと `E1003` になる（`Array.map (twice (add 3)) xs`。`let t = twice (add 3)` と束縛すると通る）

| 項目 | 内容 |
| --- | --- |
| ID | GA46 |
| 分類 | 不具合（型検査。受理するべきプログラムを拒否する） |
| 優先度 | P2（GA31 が直した直接の部分適用の、1 段深い形。`let` で束縛すれば通る） |
| 規模 | S |
| 依存 | [PW08](../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md) |
| 後続 | [PW10](../_perfs/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) |
| 関連 | [GA31](_completed/GA31-inline-partial-application-as-read-callback-fails-with-e1003.md)（実装中に見つけた。同じ仕組みの 1 段深い形）, [GA29](_completed/GA29-let-bound-lambda-as-callback-fails-with-e1003.md) |
| 親 | [PW10](../_perfs/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) |
| 状態 | todo |
| 起票 | 2026-12-18（Wave 8（PW08）の実装とレビューの中で見つけた問題。`train/all`（Wave 8 の 8 件を統合したコンパイラ）と、Wave 8 の前のコンパイラ（`tsuzuri 2026.12.14+stable.1`）で再現を確かめた。独立レビューは未実施） |
| 承認 | 不要（受理するべきプログラムを受理する） |
| 影響 | 要素を借用で読むコールバックの位置に、総称関数の部分適用の引数として別の部分適用を書く形 |
| 主な影響ファイル | `src/check/checker_expr.rs`, `tests/parameter_conventions.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現（2026-12-18、macOS Arm64。Wave 8 の前のコンパイラと、Wave 8 を統合したコンパイラの両方で同じ結果）:

```text
def add :: i64 -> i64 -> i64 = \a b -> a + b
def twice :: own ('a -> 'a) -> own 'a -> 'a = \f x -> f (f x)
let xs = [1, 2, 3]
Array.sum (ref (Array.map (twice (add 3)) (ref xs)))
// 4:34: error[E1003]: expected ref an undetermined type, found i64
```

- `let t = twice (add 3)` と束縛してから `Array.map t` に渡すと通ります（GA31 の調査の結果）。
- 見込みの原因（GA31 の調査による）: 外側の呼び出し `twice …` の結果の型と期待型の早い単一化が、制約がないので成功し、内側の `add 3` を検査する前に `'a` が `ref T` に決まります。GA31 の `leaves_hint_to_adapter`（`call_expression_with_soft`）は、外側の呼び出しの結果だけを見ています。

## 進め方

1. 原因を確かめる。
2. 内側の実引数が外側の型変数を値の型に決める場合も、`let` に束縛した形と同じ型に決める。確認: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership parameter_conventions::`。
3. 再現をテストに足す。期待値は `let` に束縛した形の結果（`7 + 8 + 9 = 24`）。

## 受け入れ条件

- [ ] 「現状」のプログラムが受理され、`24` を返す。
- [ ] GA29・GA31 のテストが変わらず通る。

## 対象外

- 部分適用の性能（[PR70](../_perfs/_completed/PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md)）。
