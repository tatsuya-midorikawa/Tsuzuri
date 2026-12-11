# G89: 組み込みの型の複合代入 `xs[k] op= e` が、キーの評価中にベースを置き換えるプログラムを受理する

| 項目 | 内容 |
| --- | --- |
| ID | G89 |
| 優先度 | P2（単純代入 `xs[k] = e` の同じ形は `E1014` で拒否される。複合代入だけが受理し、キーが置き換えた後のコンテナを更新する。文書の規則「キーの評価中は、ベースに共有のガード」と合わない） |
| 規模 | S（所有権検査の、複合代入の生成束縛のガードの 1 経路と、検査） |
| 依存 | – |
| 後続 | – |
| 関連 | [G86](G86-compound-assign-index-reads-rebindable-base-after-key.md)（実装中に発見）, [G90](G90-compound-assign-rhs-or-later-key-changes-earlier-index.md), [A38](A38-index-evaluation-order.md)（添字の評価順と D9 の守り） |
| 状態 | done |
| 起票 | 2026-12-10（バッチトレイン 13 の G86 の実装で発見。G86 の修正の前後で同じ動作の既存の不具合なので、分離して起票） |
| 承認 | 不要（文書の規則の適用漏れの修正。新しく拒否される形は、単純代入ではすでに拒否している） |
| 主な影響ファイル | `src/ownership/checker_body.rs`, `tests/compound_assignment.rs`, `docs/language/05-control-and-expressions.md` |

## 現状

- 再現（2026-12-10、win32-x64、`main` の `c7720c40` に G86 を載せたコンパイラと、2026-12-09 の `main` のコンパイラ。どちらも同じ結果）:

```text
def grow :: ref mut [i64] -> i64 = \zs ->
    deref zs = [7, 8, 9]
    2

def main :: unit -> i32 = \() ->
    let mut zs = [1, 2]
    zs[grow (ref mut zs)] += 50
    do! IO.writeln ($"{zs[0]} {zs[1]} {zs[2]}")
    let mut xs = [1, 2, 3]
    xs[{ xs = [9, 9, 9]; 0 }] += 50
    do! IO.writeln ($"{xs[0]} {xs[1]} {xs[2]}")
    0
```

- 受理され、`7 8 59` と `59 9 9` を出力する（どちらも、キーが置き換えた後の配列を更新している）。
- 単純代入の同じ形 `xs[{ xs = [9, 9, 9]; 0 }] = 50` は `E1014`（`access conflicts with a live borrow`）である。
- 原因の見立て（G86 の実装者の報告による。確かめていない）: `src/ownership/checker_body.rs` の `eval_block` が守るのは、生成束縛の `$compound.key.` と `$compound.rhs.` だけで、作用を持つ添字のキーを先に束縛する `$compound.idx.`（`src/check/checker_expr.rs` の `hoist_compound_place`）に守りが無い。

## 進め方

1. 上のプログラムと、単純代入の同じ形を検査として書く。ベースが、局所・フィールド・参照越し・入れ子の添字の場合を並べる。
2. `$compound.idx.` の束縛の評価中に、ベースへ共有のガードを置く（単純代入と同じ結果にする）。
3. キーがベースを読むだけの形（`xs[xs.length - 1] += 1`）と、G86 が受理する形（キーが参照を付け替え、ベースの配列そのものは変えない）は、今のとおり受理されることを確かめる。

## 受け入れ条件

- [x] 上の 2 つの複合代入が `E1014` になる（単純代入と同じ位置と文言）。
- [x] キーがベースを読むだけの複合代入と、G86 のテストが、変更なしで通過する。
- [x] `docs/language/05-control-and-expressions.md` の複合代入の規則が、この動作を書いている。

## 対象外

- 右辺と、後のキーによる変更（[G90](G90-compound-assign-rhs-or-later-key-changes-earlier-index.md)）。

## 実装と検証（2026-12-11）

- `src/ownership/checker_body.rs` の `eval_block` で、組み込み型の複合代入が生成する添字束縛 `$compound.idx.` の評価中に対象の添字ベース `idx_base`（通常添字・飽和添字・末尾相対添字・入れ子添字に対応）へ共有借用ガードを設定するよう修正した。
- `tests/compound_assignment.rs` に局所・レコードフィールド・参照越し・入れ子添字・末尾相対添字の `E1014`（単純代入との診断文言・位置の一致検証）およびキーからのベース読み取り・G86 参照付け替えの受理維持検査を追加し、`suite_frontend`・`suite_ownership` 全件通過を確認した。
- `docs/language/05-control-and-expressions.md` の複合代入の評価順序規則に、組み込みの添字を含む全添字でキー評価中はベースに共有ガードが置かれることを明記した。
