# GA05: `|?>` のペイロードの場所の段で、`$` を通した組み込みの複合代入と `key@[$]` が拒否される

| 項目 | 内容 |
| --- | --- |
| ID | GA05 |
| 優先度 | P2（A58 の前に受理されて正しく動いていたプログラムが、`E1012`・`E1005` で拒否される。A58 の停止条件 2 と仕様 3 に反する。回避の書き方はある） |
| 規模 | S（`src/check/checker_expr.rs` の場所の判定 3 か所と、検査） |
| 依存 | – |
| 後続 | – |
| 関連 | [A58](_completed/A58-pipe-topic-borrows-immutable-place.md)（`$` をペイロードの場所 `UnionPayload` にした変更）, [G86](_completed/G86-compound-assign-index-reads-rebindable-base-after-key.md)（`hoist_compound_place`）, [A56](_completed/A56-postfix-at-lookup-operators.md)（`is_simple_index_place` の順序の検査） |
| 状態 | todo |
| 起票 | 2026-12-11（バッチトレイン 13 の後の、統合後の `main` の検証レビューで発見。レビュー、反証の検証、起票者の 3 回の独立した実行で再現した。A58 の変更に起因し、トレインのチケットの範囲外なので、分離して起票） |
| 承認 | 不要（A58 の仕様どおりに受理する） |
| 主な影響ファイル | `src/check/checker_expr.rs`, `tests/arena.rs`, `tests/fixtures/arena/Main.tz` |

## 現状

- 再現（2026-12-11、win32-x64。`main` の `9a4e40dc`（A58）と、その直前の `7e2fa907` のコンパイラ）:

```text
record Bag { label: string, count: i64 }

def one :: unit -> i64 = \() -> 1

def main :: unit -> i32 = \() ->
    let mut bag = Bag { label: "m", count: 1 }
    let m = Maybe.Some (ref mut bag)
    let a = m |?> { $.count += 5; $.count }
    do! IO.writeln ($"{Maybe.default_value 0 a} {bag.count}")
    let rows = Maybe.Some [["a", "bb"], ["ccc"]]
    let b = rows |?> (one ())@[$].length
    do! IO.writeln ($"{Maybe.default_value 0 b}")
    0
```

- `7e2fa907` は受理し、`6 6` と `1` を出力する。`9a4e40dc` は次の 2 つで拒否する（2 つ目だけを残すと 1 つ目が出る）。
  - `E1012`（`use of moved or partially moved value 'm'`、位置は 2 つ目の `$`、注記 `part of the value moved here` は `$.count += 5` の `$`）。
  - `E1005`（`'@[...]' cannot evaluate this key before this container where the element stays a place`、kind `postfix_at_place_order`）。

### 複合代入（`E1012`）

- 条件: `lhs |?> rhs` の `lhs` が、所有の不変の局所（`let`、`own` の仮引数。入れ子の段を含む）で、型が `Maybe<ref mut T>` のとき、右辺の `$` を通した、組み込みの型への複合代入（`$.count += 5`、`$.label += "x"`、`$[0] += 9`、`0@[$] += 9`、`(deref $).count += 5`）が、`ref mut` のペイロードを生成束縛へムーブする。同じ段の中で、その後に `$` を使うと `E1012` になる。
- 影響しない形: 段の中の `op=` が 1 回だけで、後に `$` を使わない形。`AddAssign` の instance を通る型。`$.count = $.count + 5`。`{ m } |?> …`。`let r = $; r.count += 5`。`let r = ref mut bag; r |> { $.count += 5; $.count }`（`|>` の段）。
- `9a4e40dc` の中の不整合: `m |?> { $.count += 5; 1 }` の後の `m |?> $.count` は `E1012`、同じ形の `$.count = $.count + 5` は受理である（文書は、組み込みの `p op= e` を `p = p op e` の意味とする）。
- 原因の見立て（レビューの読解による。修正は作っていない）: A58 は、非 `Copy` のペイロードを持つ所有の不変の `Maybe` に対して、`$` を `UnionPayload(m)` の場所にする（`optional_pipe_expression`、`ref mut T` のペイロードも含む）。`is_simple_compound_place` は、`Dereference` の中が `Local` のときだけ単純とするので、`Field(Dereference(UnionPayload(Local m)), count)` は単純でなくなり、`hoist_compound_place` の `Dereference` の腕が、中の参照を `$compound.ref.` の生成束縛へ束縛する。A58 の前は、`$` が段の局所だったので、`Dereference(Local $)` は単純だった。

### `key@[$]`（`E1005`）

- 条件: 上と同じ段（ペイロードが非 `Copy`）で、組み込みの `key@[c]` が次の 3 つを満たす。(1) コンテナ `c` が `$`、`$` のフィールドの連鎖（`$.rows`）、または `$` の参照外し（ペイロードが `ref mut [..]`）。(2) 要素が場所のまま使われる（非 `Copy` の要素の読み取り、代入、`ref`）。(3) キーが、定数でも、不変の局所だけの式でもない（関数の呼び出し、`let mut` の局所）。
- 影響しない形: 左辺が値か `{ m }`。`Copy` の要素の読み取り。定数か不変の局所のキー。`$[key]`。`key?@[$]`。`Maybe` でない変数の `|>` の場所の段。`key@[rows]` と直接書く形。
- 原因の見立て（同上）: `is_simple_index_place` と `is_immutable_ref_chain` が `Local`・`Field`・`Dereference` だけを認めるので、`UnionPayload(lhs)` は A56 の順序の検査を通らない。不変の局所のペイロードは、キーの評価で付け替えられないので、拒否は健全性のためには要らない。

### 契約

- A58 の停止条件 2（今受理されているプログラムの実行結果が、仕様 3 以外の点で変わった場合は停止）と、仕様 3（変わるのは破棄の時点だけ）、仕様 2.2（読み取り・共有借用・`ref mut` の再借用だけの右辺は `lhs` をムーブしない）に反する。`docs/language/05-control-and-expressions.md` も、この拒否を書いていない。
- `tests/arena.rs` の A58 の検査は、`ref mut` のペイロードについて `m_ref_mut |?> bump` だけを見ている。

## 進め方

1. 上の 2 つの形と、「同じ変化の形」を検査として書く（`tests/arena.rs`。実行時の値は `tests/fixtures/arena/Main.tz`）。
2. 場所の判定に、不変の場所の上の `UnionPayload` の射影を加える: `is_simple_compound_place`（`Dereference` の中）、`is_simple_index_place`、`is_immutable_ref_chain`。`is_simple_index_place` は、ほかの経路からも呼ばれるので、`$` を含まない段の生成 IR が変わらないことを確かめる（A58 の停止条件 1）。
3. 根が不変であることが前提なので、`let mut` の `Maybe`（束縛の段のまま）で結果が変わらないことを確かめる。

## 受け入れ条件

- [ ] 上のプログラムが通り、`6 6` と `1` を出力する（native と WebAssembly、`-O0` と `-O3`）。
- [ ] 「複合代入」と「`key@[$]`」の節の、A58 の前に受理されていた形が、すべて受理される。
- [ ] `$` を含まない段と、束縛の段の生成 IR が、変更の前とバイト単位で一致する。
- [ ] `cargo nextest run --locked --test suite_ownership --test suite_types --test suite_frontend` が通過する。

## 対象外

- レコードのフィールドが持つ `ref mut` を通した複合代入が参照をムーブする既存の動作（`h.inner.count += 5` の後の `h.inner.count`。[G91](_completed/G91-compound-assign-through-record-held-reference-moves-the-reference.md)）。
