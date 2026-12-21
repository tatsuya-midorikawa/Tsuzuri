# GA49: パイプラインの形のメソッドの呼び出し（`ref mut it |> Iterator.next`）は、GA35 の後も結果がすべての引数の借用を持つ

| 項目 | 内容 |
| --- | --- |
| ID | GA49 |
| 分類 | 不具合（借用検査。直接の呼び出しとパイプラインの形で結果が違う） |
| 優先度 | P3（直接の呼び出し `Iterator.next (ref mut it)` と `|> Iter.next` は通る） |
| 規模 | S |
| 依存 | [PW08](../../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md) |
| 後続 | [PW10](../../../_perfs/_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) |
| 関連 | [GA35](GA35-class-method-call-result-holds-all-argument-borrows-before-specialization.md)（直接の呼び出しを直した。実装中に見つけた） |
| 親 | [PW10](../../../_perfs/_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) |
| 状態 | done |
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

- [x] 「現状」のプログラムが受理され、`10` を返す。
- [x] lending の反復子の拒否が変わらない。健全性のレビューの結果が、このチケットに記録してある。

## 実装・検証記録（2026-12-21）

- **原因**: `src/ownership/checker_body.rs` のパイプライン処理（`piped_callee`・`pipe_stores`・`BinaryOp::Pipe`）と `src/ownership/call_facts.rs` の複数箇所が `direct_callee` を使っていたため、`CheckedModule::method_instances` 経由でインスタンスが定まるメソッド呼び出しを解決できていなかった。また、`retention_eligible` が `region_sources.is_some()` の関数（`SliceIter::next`・`ByteLines::next` 等）を `completed` から除外するため、`BinaryOp::Pipe` 側で `region_sources` / `region_slots` を適用していなかった。
- **修正**:
  - `src/ownership/checker_body.rs`: `piped_callee`・`pipe_stores`・`BinaryOp::Pipe`（`returns_contents` 経路）で `direct_callee` を `known_callee(self.module, ...)` に置き換え、引数なしパイプライン（`ref mut it |> Iterator.next`）で `region_sources` が存在する場合に `argument_regions` を適用するよう追加（`current.absorb(&callee)` も保持）。
  - `src/ownership/call_facts.rs`: `BinaryOp::Pipe`・`shown_arity`・`applications`・`Own` 解析の各 `direct_callee` を `known_callee(module, ...)` に統一。
- **文書**: `docs/language/05-control-and-expressions.md`（C19）と `docs/language/03-types-and-memory.md` を更新。
- **テスト**: `tests/borrowed_records.rs` の `ga49_piped_method_call_resolves_known_callee_and_region_contracts`（`Iter.repeat_n`、`Iter.slice`（型注釈付き `[i64]`）、`Iter.lines_bytes`、`ref mut` パラメータとの組み合わせ（GA48 + GA49）の実行確認、および lending 反復子 `Own` の `E1014`・ブロック脱出の `E1013`）。
- **検証**: `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`、`borrowed_records::` で確認済み。

## 独立した健全性レビュー（2026-12-21）

- **結果**: 健全性の不具合なし（No real soundness defect found）。
- **検証内容**: 実装とは別の読み取り専用レビュアが、パイプライン経由の lending イテレータ（`Own`・領域付き lending イテレータ）、スライス脱出、複数引数・`Mutex` ストア、ユーザー定義単一領域イテレータ、`result_target == true` の `ref mut {a} Note {s}` / `ref {a} Note {s}` 戻り値、および `src/ownership/call_facts.rs` の全 `known_callee` 呼び出し箇所（2198, 2295, 2395, 2659, 2782, 3026, 4504, 4509, 4734, 4963）を監査し、32 件の反例プローブを実行した。すべて期待どおり `E1013` / `E1014` で拒否され、`call_facts.rs:2386` の残存 `direct_callee` は保守的フォールバックで安全性に影響しないことを確認済み。

## 対象外

- 仮引数の `ref mut` を 2 回渡す形（[GA48](GA48-reference-parameter-iterator-next-twice-fails-with-e1014.md)）。
