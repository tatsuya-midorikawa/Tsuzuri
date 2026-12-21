# GA48: 関数が仮引数として受け取った `ref mut` の反復子を `Iterator.next it` で 2 回渡すと、反復子の種類によらず `E1014` になる（`pop_contents_value` のたどりが暗黙の再借用で止まる）

| 項目 | 内容 |
| --- | --- |
| ID | GA48 |
| 分類 | 不具合（借用検査。受理するべきプログラムを拒否する） |
| 優先度 | P2（反復子を受け取る補助関数を書くと当たる。フィールド越し（`ref mut w.inner`）か、本体で 1 回だけ呼ぶ形なら通る） |
| 規模 | M（借用検査の変更と、健全性の独立したレビュー） |
| 依存 | [PW08](../../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md) |
| 後続 | [PW10](../../../_perfs/_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) |
| 関連 | [GA27](GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md)（健全性のレビューで見つかった）, [GA35](GA35-class-method-call-result-holds-all-argument-borrows-before-specialization.md), [C23](C23-vec-and-hashmap-in-place-mutation-apis.md)（`Vec.pop_mut` で同じ形） |
| 親 | [PW10](../../../_perfs/_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) |
| 状態 | done |
| 起票 | 2026-12-18（Wave 8（PW08）の実装とレビューの中で見つけた問題。`train/all`（Wave 8 の 8 件を統合したコンパイラ）と、Wave 8 の前のコンパイラ（`tsuzuri 2026.12.14+stable.1`）で再現を確かめた。独立レビューは未実施） |
| 承認 | 不要の見込み（文書に書いた借用の分離の規則に、検査を合わせる）。借用検査が受理する範囲が広がるので、PR の前に健全性の独立したレビューを受ける |
| 影響 | `ref mut` の仮引数そのものを、要素を返す `next`（`Iterator.next it`、`Iter.next it`、`Iterator.next (ref mut (deref it))`）や `Vec.pop_mut` に 2 回渡し、2 つの要素を同時に使う形。総称関数でも、そうでない関数でも起きる |
| 主な影響ファイル | `src/ownership/checker_body.rs`, `tests/borrowed_records.rs`, `docs/language/05-control-and-expressions.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現（2026-12-18、macOS Arm64。Wave 8 の前のコンパイラと、Wave 8 を統合したコンパイラの両方で同じ結果）:

```text
def two :: ref mut Iter.SliceIter<i64> -> i64 = \it ->
    let a = Iterator.next it
    let b = Iterator.next it
    match (a, b) with
    | (Maybe.Some x, Maybe.Some y) -> deref x + deref y
    | _ -> 0
let xs = [1, 2, 3]
let mut it = Iter.slice (ref xs)
two (ref mut it)
// 3:27: error[E1014]: access conflicts with a live borrow; …
```

- 要素は元の配列の借用だけを持つので、受理されて `3` を返すのが期待する動作です（局所の反復子で同じことをする形は、GA35 で受理されます）。
- 見込みの原因（GA27 の健全性のレビューによる）: `src/ownership/checker_body.rs` の `pop_contents_value` のたどりが、印のないフィールドを持たない最初の借用で止まります。仮引数そのものを渡すと、その借用は仮引数の外側の借用ではなく暗黙の再借用なので、1 つ目の要素が排他の再借用を持ち続けます。
- `docs/language/05-control-and-expressions.md` の C19 の項は、GA35 の後の版で、この形をまだ拒否される形として挙げています。

## 進め方

1. 原因を確かめる。
2. たどりを仮引数の根の借用まで進める。lending の反復子（要素が反復子の中を指す）の要素を次の `next` の後に使う形は、今までどおり拒否する。確認: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership borrowed_records::`。
3. 再現のプログラム、`Vec.pop_mut` の形、lending の反復子で拒否される形をテストに足す。
4. 健全性の独立したレビューを受ける。
5. `docs/language/05-control-and-expressions.md` の C19 の項を、直した後の動作に合わせる。

## 受け入れ条件

- [x] 「現状」のプログラムが受理され、`3` を返す。
- [x] lending の反復子の拒否（`tests/borrowed_records.rs` の `c19_borrowed_value_iterators_enforce_lifetimes_exclusivity_and_lending`）が変わらない。
- [x] 健全性の独立したレビューの結果が、このチケットに記録してある。

## 実装・検証記録（2026-12-21）

- **原因**: `src/ownership/checker_body.rs` の `pop_contents_value` は `loan.parents` をたどるときに `loan.place.root == root && unmarked_fields(&loan.place).is_empty()` で停止していた。`ref mut` 仮引数を直接渡す場合の暗黙・明示の再借用ローン `L1` と外側の仮引数の根ローン `L0` の双方がこの条件を満たすため、たどりが `L1` で止まり、1 つ目の要素が排他再借用を保持し続けていた。
- **修正**: `pop_contents_value` の停止条件に `!loan.parents.iter().any(|&parent| self.loans[parent].place.root == root)` を追加し、同一 `root` の親ローンを持つ再借用を通過して根ローン `L0` までたどるようにした。
- **文書**: `docs/language/05-control-and-expressions.md`（C19）と `docs/language/03-types-and-memory.md` を更新。
- **テスト**: `tests/borrowed_records.rs` の `ga48_reference_parameter_iterator_and_pop_mut_walk_to_root_loan`（再現プログラム、`Iter.next it`、`Iterator.next (ref mut (deref it))`、`Vec.pop_mut v` 2 回、総称関数 `SliceIter<'t>`、フィールド再借用 `ref mut w.inner` の実行確認、および lending 反復子 `Own<i64>` と生存中の局所再借用 `let r = ref mut (deref it)` 別名競合の `E1014` 確認）。
- **検証**: `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`、`borrowed_records::` で確認済み。

## 独立した健全性レビュー（2026-12-21）

- **結果**: 健全性の不具合なし（No real soundness defect found）。
- **検証内容**: 実装とは別の読み取り専用レビュアが、lending イテレータ（`Own`・`OwnVec`・`Own2`）の `ref mut` パラメータ経由呼び出し、生存中の局所再借用（`let r = ref mut (deref it)`）や多段再借用（`r1 -> r2`）とのエイリアシング、フィールド再借用、`Vec.pop_mut` の生存中再借用競合、`deref it`・フィールド・`Vec` の生存中要素ありでの上書き、および局所借用のスコープ脱出について 30 件の反例プローブを実行した。すべて期待どおり `E1013` / `E1014` で拒否され、非 lending の安全な組み合わせ（`GA48` + `GA49` + `GA52` の統合形を含む）は受理された。

## 対象外

- パイプラインの形（[GA49](GA49-piped-method-call-keeps-all-argument-borrows.md)）。
