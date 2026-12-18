# GA49: パイプラインの形のメソッドの呼び出し（`ref mut it |> Iterator.next`）は、GA35 の後も結果がすべての引数の借用を持つ

| 項目 | 内容 |
| --- | --- |
| ID | GA49 |
| 分類 | 不具合（借用検査。直接の呼び出しとパイプラインの形で結果が違う） |
| 優先度 | P3（直接の呼び出し `Iterator.next (ref mut it)` と `|> Iter.next` は通る） |
| 規模 | S |
| 依存 | [PW08](../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md) |
| 後続 | [PW10](../_perfs/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) |
| 関連 | [GA35](_completed/GA35-class-method-call-result-holds-all-argument-borrows-before-specialization.md)（直接の呼び出しを直した。実装中に見つけた） |
| 親 | [PW10](../_perfs/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) |
| 状態 | todo |
| 起票 | 2026-12-18（Wave 8（PW08）の実装とレビューの中で見つけた問題。`train/all`（Wave 8 の 8 件を統合したコンパイラ）と、Wave 8 の前のコンパイラ（`tsuzuri 2026.12.14+stable.1`）で再現を確かめた。独立レビューは未実施） |
| 承認 | 不要（GA35 の規則をパイプラインの形にも当てはめる）。借用検査が受理する範囲が広がるので、PR の前に健全性の独立したレビューを受ける |
| 影響 | インスタンスの決まったメソッドを、パイプラインの右辺に書いて呼ぶ形 |
| 主な影響ファイル | `src/ownership/call_facts.rs`, `tests/borrowed_records.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現（2026-12-18、macOS Arm64。Wave 8 の前のコンパイラと、Wave 8 を統合したコンパイラの両方で同じ結果）:

```text
def f :: ref i64 -> i64 = \x ->
    let mut it = Iter.repeat_n 3 x
    let a = ref mut it |> Iterator.next
    let b = ref mut it |> Iterator.next
    match (a, b) with
    | (Maybe.Some p, Maybe.Some q) -> deref p + deref q
    | _ -> 0
f (ref 5)
// 4:13: error[E1014]: access conflicts with a live borrow; …
```

- 同じ処理を `Iterator.next (ref mut it)` と書くと、GA35 の後は受理されて `10` を返します。`|> Iter.next`（総称関数）も通ります。
- 見込みの原因（GA35 の調査による）: `piped_callee` が `direct_callee` を使い、GA35 が足した `known_callee`（`CheckedModule::method_instances`）を見ません。

## 進め方

1. 原因を確かめる。
2. パイプラインの形でも、インスタンスの決まったメソッドの呼び出しを、そのインスタンスの関数の呼び出しとして扱う。確認: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership borrowed_records::`。
3. 再現のプログラムと、lending の反復子で拒否される形をテストに足す（期待値は `10`）。
4. 健全性の独立したレビューを受ける。

## 受け入れ条件

- [ ] 「現状」のプログラムが受理され、`10` を返す。
- [ ] lending の反復子の拒否が変わらない。健全性のレビューの結果が、このチケットに記録してある。

## 対象外

- 仮引数の `ref mut` を 2 回渡す形（[GA48](GA48-reference-parameter-iterator-next-twice-fails-with-e1014.md)）。
