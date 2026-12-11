# G91: レコードが持つ排他参照越しの複合代入 `(deref h.items)[k] op= e` が、参照をレコードからムーブする

| 項目 | 内容 |
| --- | --- |
| ID | G91 |
| 優先度 | P2（受理されるべきプログラムが `E1012` になる。排他参照をフィールドに持つレコード（ビュー、カーソル）で、同じ参照越しの複合代入を 2 回書けない。単純代入の同じ形との差は確かめていない） |
| 規模 | S（`hoist_compound_place` の `Dereference` の分岐で、参照のムーブを再借用に置き換える。G86 の `pin_reference` を使える見込み） |
| 依存 | [G86](G86-compound-assign-index-reads-rebindable-base-after-key.md)（`pin_reference`） |
| 後続 | – |
| 関連 | [G88](G88-exclusive-reborrow-through-record-field-not-tracked.md)（この修正で受理される形の一部は、G88 の後で `E1014` になる）, [A38](A38-index-evaluation-order.md) |
| 状態 | done |
| 起票 | 2026-12-10（バッチトレイン 13 の G86 の実装で発見。G86 の修正の前後で同じ動作の既存の不具合なので、分離して起票） |
| 承認 | 不要（拒否していたプログラムを、文書の規則どおりに受理する） |
| 主な影響ファイル | `src/check/checker_expr.rs`, `tests/compound_assignment.rs` |

## 現状

- 再現（2026-12-10、win32-x64、`main` の `c7720c40` に G86 を載せたコンパイラ）:

```text
record Cell {r} { items: ref mut {r} [i64], tag: i64 }

def main :: unit -> i32 = \() ->
    let mut xs = [1, 2, 3]
    let mut h = Cell { items: ref mut xs, tag: 0 }
    (deref h.items)[h.tag] += 50
    (deref h.items)[h.tag + 1] += 70
    do! IO.writeln ($"{xs[0]} {xs[1]}")
    0
```

- 2 つ目の複合代入が `E1012`（`use of moved or partially moved value 'h'`。ムーブの位置は 1 つ目の複合代入の `h.items`）になる。期待する結果は、受理されて `51 72` である。
- 原因の見立て（G86 の実装者の報告による。確かめていない）: `src/check/checker_expr.rs` の `hoist_compound_place` の `Dereference` の分岐が、`$compound.ref. = inner` と束縛し、`inner`（`h.items`）の場所を消費する。局所の参照 `r` では、同じ束縛が再借用として扱われるので起きない。

## 進め方

1. 上のプログラムと、単純代入の同じ形、キーが作用を持たない形（`(deref h.items)[0] += 50` を 2 回）を検査として書き、今の結果を記録する。
2. `Dereference` の分岐の束縛を、参照の再借用（G86 の `pin_reference` と同じ木）に置き換える。局所の参照の場合の生成 IR が変わらないことを確かめる。
3. [G88](G88-exclusive-reborrow-through-record-field-not-tracked.md) の形（キーが `h` を排他借用する）を、この修正が新しく受理しないことを確かめる。受理する場合は、G88 を先に直す。

## 受け入れ条件

- [x] 上のプログラムが受理され、`51 72` を出力する（native と WebAssembly、`-O0`・`-O3`）。
- [x] 局所の参照越しの複合代入の生成 IR が、変更の前とバイト単位で一致する。
- [x] G86 のテストが、変更なしで通過する。

## 対象外

- 所有権検査の、フィールド経由の再借用の追跡（[G88](G88-exclusive-reborrow-through-record-field-not-tracked.md)）。

## 調査・実装記録（2026-12-11）

- **手順 1 の調査結果**: 修正前のコンパイラでは、単純代入 `(deref h.items)[h.tag] = 51` 2 回は受理されて `51 72` を出力する一方、複合代入はキーの作用有無を問わず `(deref h.items)[h.tag] += 50`・`(deref h.items)[0] += 50`・排他スライス `h.items[h.tag] += 50`・`Vec` `(deref h.items)[h.tag] += 50`・スカラー `deref c.value += c.step` のいずれも 1 回目の複合代入で `hoist_compound_place` が `$compound.ref. = inner` と束縛してフィールド参照をムーブするため、2 回目が `E1012`（`use of moved or partially moved value`）になっていた。
- **実装**（`src/check/checker_expr.rs`）: `pin_reference` の再借用木生成を `reborrow_reference_to_local` として共通化し、`hoist_compound_place` の `Dereference` 分岐で `inner` が非局所の排他参照プレース（`inner.is_place() && matches!(inner_ty, Type::Reference(_, true))`）である場合に `$compound.ref.` へ再借用を束縛するように修正。局所参照 `Local(_)` の分岐は先にそのまま返すため不変である。
- **検証**:
  - `tests/compound_assignment.rs` に `g91_compound_assign_through_record_held_reference_reborrows_without_moving` を追加し、native と `wasm32` の `-O0`・`-O3` で `51 72`（および定数キー・排他スライス・`Vec`・スカラー）が出力されること、ならびに G88 の競合形 `(deref h.items)[poke (ref mut h)] += 50` が引き続き `E1014` で拒否されることを確認。
  - 変更前後のバイナリで局所参照越しの複合代入プログラムおよび `tests/fixtures/compound_assignment/Main.tz` の `--emit llvm -O0`（native・wasm32 計 4 ファイル）を `cmp` 比較し、バイト単位の完全一致を確認。G86 のテストおよび `suite_frontend` 全件通過を確認。
