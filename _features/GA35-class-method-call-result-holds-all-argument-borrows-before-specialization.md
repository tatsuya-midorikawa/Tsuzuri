# GA35: 総称でない関数で、型クラスのメソッド（`Iterator.next`）を直接呼んだ結果が、すべての引数の借用を持つ（参照の要素を 2 つ同時に使うと `E1014`。`Iter.next` 経由と総称関数では通る）

| 項目 | 内容 |
| --- | --- |
| ID | GA35 |
| 分類 | 不具合（借用検査。同じ処理が、書く場所によって受理・拒否に分かれる） |
| 優先度 | P2（`Iter.next` を使う形と、要素型が型変数の総称関数に書く形は通る。利用者が自分の反復子のアダプタを書くと当たる） |
| 規模 | M（特殊化の前の本文の検査へ、インスタンスの契約を渡す仕組みが要る見込み。原因の確認を含む） |
| 依存 | [PW04](../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md), ([GA27](GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md)) |
| 後続 | [PW08](../_perfs/PW08-wave8-defects-found-by-the-functional-style-audit.md) |
| 関連 | [GA27](GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md)（調査の中で見つけた。GA27 は特殊化の後の検査の不具合で、直す場所が違う）, [C19](_completed/C19-zero-alloc-value-iterator-protocol.md)（反復子の `next` の region の契約） |
| 親 | [PW08](../_perfs/PW08-wave8-defects-found-by-the-functional-style-audit.md)（Wave 8。トレイン 2 のレーン D。PR の前に健全性のレビューを受ける） |
| 状態 | todo |
| 起票 | 2026-12-17（性能の Wave 7 の起票の調査で見つけた既存の問題。HEAD `83f62df9`、`tsuzuri 2026.12.14+stable.1`。独立レビューは未実施） |
| 承認 | 不要の見込み（文書に書いた region の規則に、検査を合わせる）。借用検査が受理する範囲が広がるので、PR の前に、健全性の独立したレビューを受ける。規則そのものを変える必要が分かった場合は、手順 1 で止めて判断を仰ぐ |
| 影響 | 総称でない関数の本体で、`Iterator.next (ref mut it)` を直接書き、参照の要素を次の `next` の後も使う形。`for x in it do kept = x` のように、`for` の要素を外の `let mut` へ持ち越す形。region を持つ利用者の反復子のアダプタが、内側の反復子の `Iterator.next` へ委ねる形（`E1013` になる見込み） |
| 主な影響ファイル | `src/ownership.rs`, `src/ownership/checker_body.rs`, `tests/borrowed_records.rs`, `tests/iteration_protocol.rs`, `docs/language/05-control-and-expressions.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現（2026-12-17、macOS Arm64、`target/release/tsuzuri check <dir> --no-kg`）:

```text
def f :: ref i64 -> i64 = \x ->
    let mut it = Iter.repeat_n 3 x
    let a = Iterator.next (ref mut it)
    let b = Iterator.next (ref mut it)   // E1014: access conflicts with a live borrow
    match (a, b) with
    | (Maybe.Some p, Maybe.Some q) -> deref p + deref q
    | _ -> 0
f (ref 5)
```

- 要素が値（`Iter.range 0 n` の `i64`）のときは通る。要素が参照のときだけ拒否される。
- [GA27](GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md) の調査の結果: 同じ処理を、要素型が型変数の総称関数に書くと受理される。`Iter.next`（総称関数）を使う形、`Iter.fold`・`Iter.last` を使う形、`for` の中で `Vec.push_mut` に入れる形も通る。
- 見込みの原因（GA27 の調査による。読んだ範囲の結果で、実行の追跡はしていない）: 特殊化の前の本文では、メソッドの呼び出しが `TypedExprKind::Method` のままで、`call_contract` が契約を返さない（`src/ownership.rs:2647-2688`）。そのため、結果がすべての引数の借用を持つ（`src/ownership/checker_body.rs:10181`）。`Iter.repeat_n 3 x` の要素は `x` を指し、反復子の排他の借用とは無関係だが、検査は、要素が `ref mut it` の借用を持つものとして扱う。

## 進め方

1. 原因を確かめる。総称の関数に書いた形と、総称でない関数に書いた形で、検査がどの段階で分かれるかを確かめる。
2. 特殊化の前の本文の検査で、メソッドの呼び出しがどのインスタンスへ解決されるかが決まっているとき、そのインスタンスの関数の契約（C19 の `next {a r}` の契約と、`returns_contents` の事実）を使う。決まっていないときは、今の保守的な扱いのままにする。確認: `cargo nextest run --locked --test suite_ownership borrowed_records::` と `cargo nextest run --locked --test suite_stdlib iteration_protocol::` が通る。
3. `tests/borrowed_records.rs:2437-2441`・`2460-2464` の期待するコードを見直す。GA27 の調査によると、これらは今、この原因の `E1014` でも拒否される。直した後に、本来の理由で拒否されることを確かめる。
4. 「現状」の形と、lending の反復子（要素が反復子の中を指す）で 2 つの要素を同時に使う形をテストに足す。後者は、直した後も拒否されなければならない。

## 受け入れ条件

- [ ] 「現状」のプログラムが受理され、`10` を返す。
- [ ] lending の反復子で、要素を次の `next` の後に使う形が、今までどおり拒否される（`tests/iteration_protocol.rs` の `c19_borrowed_value_iterators_enforce_lifetimes_exclusivity_and_lending` が通る）。
- [ ] 健全性の独立したレビューの結果が、このチケットに記録してある。

## 対象外

- 特殊化の後の検査で、参照の仮引数を通った契約の結果が、再借用そのものを持つ不具合（[GA27](GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md) の Phase 2）。
- インスタンスの head や型変数に region を書く構文。
