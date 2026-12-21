# GA50: 領域の引数を持つ反復子（`Iter.slice` など）の排他借用をパイプラインの左辺に書くと、`ref mut it |> Iter.next` が `E1005`（no Iterator instance）になる

| 項目 | 内容 |
| --- | --- |
| ID | GA50 |
| 分類 | 不具合（型推論。直接の呼び出しとパイプラインの形で結果が違う） |
| 優先度 | P3（直接の呼び出し `Iter.next (ref mut it)` は通る。`Iter.repeat_n` などの領域の引数を持たない反復子では、パイプラインの形も通る） |
| 規模 | S（原因の特定を含む） |
| 依存 | [PW08](../../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md) |
| 後続 | [PW10](../../_perfs/_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) |
| 関連 | [GA35](_completed/GA35-class-method-call-result-holds-all-argument-borrows-before-specialization.md)（実装中に見つけた）, [GA34](_completed/GA34-pipeline-lambda-parameter-not-inferred-from-left-operand.md)・[GA33](_completed/GA33-iter-zip-as-direct-argument-fails-with-e1005.md)（パイプラインと反復子の型推論の近い修正） |
| 親 | [PW10](../../_perfs/_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) |
| 状態 | done |
| 起票 | 2026-12-18（Wave 8（PW08）の実装とレビューの中で見つけた問題。`train/all`（Wave 8 の 9 件を統合したコンパイラ）と、Wave 8 の前のコンパイラ（`tsuzuri 2026.12.14+stable.1`）で再現を確かめた。独立レビューは未実施） |
| 承認 | 不要（受理するべきプログラムを受理する） |
| 影響 | `ref mut it`（または `ref mut` を束縛した値）をパイプラインの左辺に書き、右辺で `Iterator<'it, 'a>` の制約を持つ関数（`Iter.next` など）を呼ぶ形のうち、反復子の型が領域の引数を持つもの（`Iter.SliceIter<'a> {{ r }}`） |
| 主な影響ファイル | `src/check/checker_expr.rs`, `tests/frontend.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現（2026-12-18、macOS Arm64。Wave 8 の前のコンパイラと、Wave 8 を統合したコンパイラの両方で同じ結果）:

```text
let xs = [1, 2, 3, 4]
let mut it = Iter.slice (ref xs)
let a = ref mut it |> Iter.next
match a with
| Maybe.Some v -> deref v
| Maybe.None -> 0
// 3:28: error[E1005]: no Iterator instance for ref mut Iter.SliceIter<an undetermined type>
```

- 範囲（Wave 8 を統合したコンパイラで確かめた結果）:

| 形 | 結果 |
| --- | --- |
| `ref mut it \|> Iter.next`（`it` は `Iter.slice (ref xs)`） | `E1005` |
| `let r = ref mut it` の後に `r \|> Iter.next` | `E1005` |
| 直接の呼び出し `Iter.next (ref mut it)` | 通る（`1`） |
| `ref mut it \|> Iter.next`（`it` は `Iter.repeat_n 3 x`） | 通る（`5`） |

- メッセージの型 `ref mut Iter.SliceIter<…>` から、`Iter.next :: Iterator<'it, 'a> => ref mut 'it -> Maybe<'a>` の `'it` に、左辺の `ref mut` を外さずに当てているように見えます。原因の箇所は特定していません。

## 進め方

1. 原因を確かめる。パイプラインの左辺の型と、右辺の関数の主語の仮引数 `ref mut 'it` の単一化の時点と、領域の引数を持つ型の扱いを確かめる。
2. 直接の呼び出しと同じ型に決める。確認: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_frontend frontend::` と `--test suite_stdlib iteration_protocol::`。
3. 「現状」の表の各行をテストに足す（期待値は直接の呼び出しの `1`）。

## 受け入れ条件

- [x] 「現状」の表で `E1005` の 2 つの形が受理され、直接の呼び出しと同じ結果を返す。
- [x] 表で通る形が変わらず通る。

## 対象外

- パイプラインの形のメソッドの呼び出しの借用（[GA49](GA49-piped-method-call-keeps-all-argument-borrows.md)）。

## 実装と検証（2026-12-21）

- **原因**: `xs = [1, 2, 3, 4]` から作った `it = Iter.slice (ref xs)` の型は `SliceIter<{integer}>` で、`ref mut it` の型は `Type::Reference(SliceIter<{integer}>, true)` になる。`ref mut it |> Iter.next` で `coerce_argument` が `expected = Type::Reference(?it, true)` の内側の `?it` に対して `literal_match` を呼んだ際、`literal_match` が `Type::Reference` の内側までたどって `{integer}` を開き（`open = true`）、`ref mut SliceIter<{integer}>` を `?it` に単一化して `true` を返していた。そのため `reborrow_operand` がスキップされ、`E1005: no Iterator instance for ref mut Iter.SliceIter<...>` になっていた。
- **変更**:
  - `src/check/checker_expr.rs`: `literal_match` で `actual` と `expected` の両方を `resolve` し、`actual` が `Type::Reference(..)` で `expected` が `Type::Reference(..)` でない場合は `false` を返すようにした。
  - `tests/frontend.rs`: `piped_explicit_borrow_of_iterator_reborrows_like_direct_call` を追加（`ref mut it |> Iter.next`、`let r = ref mut it; r |> Iter.next`、`Iter.next (ref mut it)`、`Iter.repeat_n 3 x` の `ref mut it |> Iter.next`、`ref mut it |> Iterator.next` の全 5 ケースを edition 2027/2028 で実行確認）。
- **検証**:
  - `cargo fmt --all -- --check`: 成功
  - `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 成功
  - `node scripts/slot.mjs -- cargo test --locked --test suite_frontend frontend::`: 14 passed（既存 13 + 新規 1）
  - `node scripts/slot.mjs -- cargo test --locked --test suite_stdlib iteration_protocol::`: 15 passed
- **変更ファイル**: `src/check/checker_expr.rs`, `tests/frontend.rs`, `_features/_completed/GA50-piped-explicit-borrow-of-iterator-fails-with-e1005.md`
- **注記**: 遅延されるホットスポット文書（`docs/language.md`, `docs/architecture.md`, `_features/README.md`, `_perfs/README.md`）および `gen-docs` / `repo-kb build` はバッチ統合時にまとめて更新する。
