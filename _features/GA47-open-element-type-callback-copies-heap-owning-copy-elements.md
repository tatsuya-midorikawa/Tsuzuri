# GA47: 要素の型がまだ決まっていない位置で `let` のラムダ式を渡すと、ヒープを持つ `Copy` 型の要素を 1 つずつコピーしながら受理する（`let m = Array.map eq_self` の後の `m (ref bags)`。Wave 8 の前は `E1005`）

| 項目 | 内容 |
| --- | --- |
| ID | GA47 |
| 分類 | 不具合（型検査。隠れたコピーによる性能の問題） |
| 優先度 | P3（結果は正しく、`@no_copy` の関数では `E1031` で報告される。ヒープを持つ `Copy` 型の要素を、直接書いた形の 1 回に対して 12〜13 回確保する） |
| 規模 | M（関数の最後に遅らせた検査が要る） |
| 依存 | [PW08](../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md) |
| 後続 | [PW10](../_perfs/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) |
| 関連 | [GA29](_completed/GA29-let-bound-lambda-as-callback-fails-with-e1003.md)（D8 が型の決まった要素について同じ規則を入れた。この形は GA29 の記録に制限として書いてある） |
| 親 | [PW10](../_perfs/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) |
| 状態 | todo |
| 起票 | 2026-12-18（Wave 8（PW08）の実装とレビューの中で見つけた問題。`train/all`（Wave 8 の 8 件を統合したコンパイラ）と、Wave 8 の前のコンパイラ（`tsuzuri 2026.12.14+stable.1`）で再現を確かめた。独立レビューは未実施） |
| 承認 | 不要（GA29 の D8 の規則を、要素の型が後で決まる場合にも当てはめる。Wave 8 の前と同じく拒否に戻る） |
| 影響 | 要素の型がまだ推論変数のまま、`let` に束縛したラムダ式を値で読むコールバックに渡し、後でヒープを持つ `Copy` 型（`[i64]`、配列のフィールドを持つレコードなど）の要素に適用する形 |
| 主な影響ファイル | `src/check/checker_expr.rs`, `src/polymorph.rs`, `tests/parameter_conventions.rs`, `docs/language/03-types-and-memory.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現（2026-12-18、macOS Arm64）:

```text
record Bag { items: [i64], tag: i64 } deriving (Eq)
let bags = [Bag { items: [1], tag: 1 }, Bag { items: [2], tag: 2 }]
let eq_self = \b -> b == b
let m = Array.map eq_self
Array.len (ref (m (ref bags)))
```

- Wave 8 を統合したコンパイラは受理し、`2` を返します。Wave 8 の前のコンパイラは `E1005 no instance for Eq<ref Main.Bag>` です。`Array.mapr eq_self (ref bags)` も同じです。
- GA29 の調査では、10 個の `Bag` で 12〜13 回確保しました（ラムダ式を直接書くと 1 回）。
- `@no_copy` の関数では、`E1031`（`this expression implicitly copies every element`）で報告されます（2026-12-18 に確かめた）。複写の検査は、このコピーを見ています。
- 原因: GA29 の D8（`copies_heap_data`）は、コールバックの位置で要素の型が決まっていないと判定できません。

## 進め方

1. 関数の最後（`finish`）で、値で読むアダプタを作った位置の要素の型を確かめ、ヒープを持つ `Copy` 型なら GA29 の D8 と同じ扱い（参照のまま。結果として Wave 8 の前の `E1005`）にする方法を設計する。
2. 実装し、再現のプログラムが Wave 8 の前と同じ結果になることを確かめる。確認: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership parameter_conventions::`。
3. `docs/language/03-types-and-memory.md` の GA29 の段落の制限の記述を、直した後の動作に合わせる。

## 受け入れ条件

- [ ] 「現状」の 2 つの形が、要素の型が先に決まる形（GA29 の D8）と同じ結果になる。
- [ ] GA29 のテストが変わらず通る。

## 対象外

- ヒープを持たない `Copy` 型の要素（GA29 で完了）。
