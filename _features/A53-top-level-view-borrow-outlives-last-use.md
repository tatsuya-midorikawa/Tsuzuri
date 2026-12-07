# A53: 入口のコード（トップレベル）で使い終えた排他スライスの借用が、結果の値まで生き続ける誤検出（`E1014`）

| 項目 | 内容 |
| --- | --- |
| ID | A53 |
| 優先度 | P2（正しいプログラムが `E1014` で拒否される。関数の中へ移せば通るので回避はできる） |
| 規模 | S〜M |
| 依存 | [A17](_completed/A17-last-use-move.md), [A31](_completed/A31-in-place-writes-keep-stored-borrows.md) |
| 後続 | – |
| 関連 | [C08](_completed/C08-mutable-slices.md), [C14](_completed/C14-vec-bulk-extend-and-slice-views.md) |
| 状態 | todo |
| 起票 | 2026-12-07（C14 の doc テストの作成中に発見） |
| 承認 | 不要（不具合の修正） |
| 改善する劣位 | 入口のコードで `let` に束縛した排他スライス・排他参照を関数へ渡したあと、最後の使用を過ぎても借用が終わらず、持ち主の move・複製を結果にすると `E1014` になる |
| 主な影響ファイル | `src/ownership/checker_body.rs`, `src/ownership.rs`, `tests/last_use.rs` |

## 現状

次のプログラムは、`s` の最後の使用（3 行目）の後に `values` を結果にしているだけなのに、4 行目で `E1014`（`access conflicts with a live borrow`）になります。注記は借用の位置（2 行目）だけを示し、借用を生かし続けている使用を示しません。

```text
let mut values = [1, 2, 3]
let s = ref mut values[0..]
Array.write 0 9 s
values
```

- 同じ本文を関数の中（`fn f _u = ...` が `values` を返す）に書くと通り、`9` を返します。
- `s` を使わない（2 行目だけ）、または結果を `values.length`・`values[0]`・`Debug.print ...` にすると通ります。
- `Array.write` の代わりに種でない `Array.swap_in 0 1 s` や std の `Array.set 0 9 s` でも同じです。`Vec.at_mut` の結果を `let` に束縛して `deref slot = 20` と書いた後に `Vec.to_array values` を結果にしても同じで、結果を `values[1]` にすると通ります。
- `let w = values` の後に `Vec.to_array w` を結果にすると、`let w = values` の行で `E1014` になり、`Vec.length (ref w)` を結果にすると通ります。結果がヒープの値（配列・`Vec` から作った配列）のときだけ、入口の局所値の排他借用が入口の終わりまで生きると扱われているように見えます。
- C14 の時点の `main` 相当のバイナリでも再現します（C14 の変更とは無関係）。

## 仕様（案）

- 入口のコードでも、関数の本文と同じく、排他借用は最後の使用で終わる（A17）。上の例と、`at_mut` の参照を書き換えた後に持ち主を結果にする例を受理する。
- 借用が本当に結果まで生きる場合（結果が借用を持つ、借用を後で使う）は、従来どおり `E1014`・`E1013` で拒否する。

## テスト計画

- `tests/last_use.rs` に、上の 4 行の例・`Array.swap_in` 版・`Vec.at_mut` 版が受理されること、関数の中の同じ本文と同じ結果になることを足す。
- 借用を結果の後で使う例（`values` を結果にした後に `s` を読む形にできないので、`let w = values` の後で `s` を使う例）が `E1014` のままであることを確かめる。

## 受け入れ条件

- [ ] 入口のコードで使い終えた排他スライス・排他参照が、持ち主の move・複製を結果にしても `E1014` にならない。
- [ ] 既存の所有権の拒否の例（`tests/last_use.rs`・`tests/vec.rs`・`tests/mutable_slices.rs` など）が変わらない。
