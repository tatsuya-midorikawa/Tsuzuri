# GA52: 受け手の型が型変数を含むメソッドの呼び出し（総称関数の本文で `xs: ref ['t]` から作った `Iter.slice xs` への `Iterator.next (ref mut it)`）は、GA35 の後も結果がすべての引数の借用を持つ

| 項目 | 内容 |
| --- | --- |
| ID | GA52 |
| 分類 | 不具合（借用検査。受理するべきプログラムを拒否する） |
| 優先度 | P3（`Iter.next (ref mut it)` で書くと通る。受け手の型が型変数を含まない呼び出しは GA35 で直った） |
| 規模 | S〜M（健全性の独立したレビューを含む） |
| 依存 | [PW08](../../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md) |
| 後続 | [PW10](../../../_perfs/_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) |
| 関連 | [GA35](GA35-class-method-call-result-holds-all-argument-borrows-before-specialization.md)（受け手の型が型変数を含まない呼び出しを直した。その健全性の独立したレビューで見つけた）, [GA49](GA49-piped-method-call-keeps-all-argument-borrows.md)（パイプラインの形） |
| 親 | [PW10](../../../_perfs/_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) |
| 状態 | done |
| 起票 | 2026-12-18（GA35 の健全性の独立したレビューで見つけた。GA35 のコミットのコンパイラ、Wave 8 を統合したコンパイラ、Wave 8 の前のコンパイラ（`tsuzuri 2026.12.14+stable.1`）で再現を確かめた。独立レビューは未実施） |
| 承認 | 不要（GA35 の規則を、受け手の型が型変数を含む呼び出しにも当てはめる）。借用検査が受理する範囲が広がるので、PR の前に健全性の独立したレビューを受ける |
| 影響 | 総称関数の本文で、型変数を含む型の反復子に `Iterator.next` を直接呼ぶ形と、その要素を `for` で外の変数へ持ち越す形 |
| 主な影響ファイル | `src/polymorph/classes.rs`（`Classes::method_instances`）, `tests/borrowed_records.rs`, `docs/language/05-control-and-expressions.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現（2026-12-18、macOS Arm64。GA35 のコミットのコンパイラ、Wave 8 を統合したコンパイラ、Wave 8 の前のコンパイラで同じ結果）:

```text
def two :: ref ['t] -> i64 = \xs ->
    let mut it = Iter.slice xs
    let a = Iterator.next (ref mut it)
    let b = Iterator.next (ref mut it)
    match (a, b) with
    | (Maybe.Some _, Maybe.Some _) -> 2
    | _ -> 0
let xs = [1, 2, 3]
two (ref xs)
// 4:27: error[E1014]: access conflicts with a live borrow; …
```

- 総称関数の本文の `for v in Iter.slice xs do kept = v`（`kept` は外の `let mut`）も `E1014` です。
- 同じ処理を `Iter.next (ref mut it)` と書くと受理されます。受け手の型が型変数を含まない形（`[i64]` の `Iter.slice`）は、GA35 の後は受理されます。
- 原因（GA35 の実装と独立レビューによる）: `Classes::method_instances` は、受け手の型に型変数も未解決の部分もない呼び出しだけを表に入れます。受け手の型が `SliceIter<'t>` の呼び出しは表に入らず、特殊化の前の本文の所有権検査は、結果にすべての引数の借用を持たせます。

## 進め方

1. 受け手の型が型変数を含むときに、特殊化が呼ぶ instance の関数が型引数によらず 1 つに決まる条件（重なるインスタンスがない、算術のクラスでない）を確かめる。
2. その条件のときに受け手の型を表に入れ、特殊化の前の本文の検査で instance の関数の契約と事実を使う。確認: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership borrowed_records::`。
3. 「現状」の 2 つの形と、型変数を含む lending の反復子（`Own<'a>`）で拒否される形をテストに足す。
4. 健全性の独立したレビューを受ける。

## 受け入れ条件

- [x] 「現状」の 2 つの形が受理される。
- [x] lending の反復子の拒否が変わらない。健全性のレビューの結果が、このチケットに記録してある。
- [x] `docs/language/05-control-and-expressions.md` の C19 の箇条から、受け手の型が型変数を含む形の制限の文が消えている。

## 実装・検証記録（2026-12-21）

- **原因**: `src/polymorph/classes.rs` の `generic_iterator_method` は、制約なし・全型変数が相異なる `Type::Record` の `Iterator` インスタンスしか解決していなかったため、制約付き総称 `Iterator` インスタンスや非 `Iterator` の総称クラスメソッドが `CheckedModule::method_instances` に入らなかった。
- **修正**: `generic_iterator_method` を `unique_generic_method` へ置き換えた。未解決の `Infer` / `Error` / `Application` / `Partial` / 開いた定数式、裸の型変数受け手、および `Iterator` 以外の組み込みクラス（組込み・構造的インスタンスが `self.instances` 外に存在しうる）を除外したうえで、受け手の型変数をフレッシュ化した潜在重複検査で一致インスタンスがちょうど 1 件であることを確かめ（重複インスタンス自体は宣言時に `src/polymorph/classes.rs` の `overlapping_instance_diagnostic` により `E1016` で拒否済み）、さらに受け手の型変数を剛体のまま保った包摂検査（rigid subsumption）を通過したときのみインスタンスの関数 ID を返す。
- **文書**: `docs/language/05-control-and-expressions.md`（C19）と `docs/language/03-types-and-memory.md` を更新。
- **テスト**: `tests/borrowed_records.rs` の `ga52_unique_generic_method_instances_keep_source_borrow`（再現 2 件: `def two :: ref ['t] -> i64` と総称関数内の `for v in Iter.slice xs do kept = v`、制約付き総称 `Iterator` インスタンス `Classes.Eq1<'t> => Iterator<BoxIter<'t>, ref 't>`、非 `Iterator` 総称クラスメソッド `Classes.Peek.peek` on `Wrap<'t>` の実行確認、および総称 lending 反復子 `Own<'t>`・裸の型変数受け手 `Iterator<'it, ref 'a>` の `E1014` 確認）。
- **検証**: `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`、`borrowed_records::`、`iteration_protocol::` で確認済み。

## 独立した健全性レビュー（2026-12-21）

- **結果**: 健全性の不具合なし（No real soundness defect found）。
- **検証内容**: 実装とは別の読み取り専用レビュアが、総称 lending イテレータ（レコード・共用体・固定長配列）、`Take`/`Filter`/`Map` アダプタ越しの lending イテレータ、制約付き lending/委譲インスタンス、互いに素な lending/非 lending インスタンス（曖昧な `Pair<'t, 'u>` と lending 側 `Pair<'t, bool>` の拒否、非 lending 側 `Pair<i64, 'u>` の受理）、対角インスタンス（`Pair<'a, 'a>` に対する `Pair<'t, 't>` の一致と `Pair<'t, 'u>` の拒否）、デフォルトメソッド、および局所借用をストアする総称クラスメソッドについて 19 件の反例プローブを実行し、`Iterator` 組み込みインスタンスが利用者オーバーライド不可（`classes.rs:2515-2534`）であることも確認した。すべて期待どおり拒否・受理された。

## 対象外

- パイプラインの形（[GA49](GA49-piped-method-call-keeps-all-argument-borrows.md)）、仮引数の `ref mut` を 2 回渡す形（[GA48](GA48-reference-parameter-iterator-next-twice-fails-with-e1014.md)）。
