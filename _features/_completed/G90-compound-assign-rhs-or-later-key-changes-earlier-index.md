# G90: 複合代入の右辺か、後のキーが、前の添字の局所や参照を変更すると、読み取りと書き込みの要素が食い違う

| 項目 | 内容 |
| --- | --- |
| ID | G90 |
| 優先度 | P2（受理されたプログラムが、規則「場所を 1 回だけ評価する」と違う要素を更新する。添字の局所を右辺で進める書き方（`xs[i] += { i += 1; … }`）で起こる） |
| 規模 | M（複合代入の場所の展開で、単純な添字（局所）と参照の読み取りを、右辺と後のキーの前に確定する。確定の方法と、所有権の検査への影響の設計が要る） |
| 依存 | – |
| 後続 | – |
| 関連 | [G86](G86-compound-assign-index-reads-rebindable-base-after-key.md)（実装中に発見。同じ補助関数 `hoist_compound_place`）, [G89](G89-compound-assign-key-evaluates-without-shared-guard-on-base.md), [A38](A38-index-evaluation-order.md) |
| 状態 | done |
| 起票 | 2026-12-10（バッチトレイン 13 の G86 の実装で発見。G86 の範囲は「キーが参照を付け替える」場合で、右辺と後のキーは一緒に設計する方がよいので、分離して起票） |
| 承認 | 済（2026-12-11。候補 (a) を採用し、変更しない複合代入の `-O0` 生成 IR バイト一致を確認） |
| 主な影響ファイル | `src/check/checker_expr.rs`, `src/ownership/checker_body.rs`, `tests/compound_assignment.rs`, `docs/language/05-control-and-expressions.md` |

## 現状

- 再現（2026-12-10、win32-x64、`main` の `c7720c40` に G86 を載せたコンパイラと、2026-12-09 の `main` のコンパイラ。どちらも同じ結果）:

```text
def main :: unit -> i32 = \() ->
    let mut xs = [1, 2, 3]
    let mut i = 0
    xs[i] += { i = 2; 50 }
    do! IO.writeln ($"{xs[0]} {xs[1]} {xs[2]}")
    let mut ps = [1, 2, 3]
    let mut qs = [4, 5, 6]
    let mut r = ref mut ps
    (deref r)[0] += { r = ref mut qs; 50 }
    do! IO.writeln ($"{ps[0]} {qs[0]}")
    let mut grid = [[1, 2], [3, 4]]
    let mut j = 0
    grid[j][{ j = 1; 0 }] += 70
    do! IO.writeln ($"{grid[0][0]} {grid[1][0]}")
    0
```

- 出力は `1 2 51`、`1 51`、`1 73` である。
  - 1 行目: `xs[0]`（1）を読み、`xs[2]` へ書いている（規則どおりなら `51 2 3`）。
  - 2 行目: `ps[0]`（1）を読み、`qs[0]` へ書いている（規則どおりなら `51 4`）。
  - 3 行目: 後のキーが `j` を変えた後で前の添字を読み、`grid[1][0]` を更新している（規則どおりなら `71 3`）。
- 原因の見立て（G86 の実装者の報告による。確かめていない）: `src/check/checker_expr.rs` の `is_simple_compound_place` が単純と判定した場所は、読み取りと書き込みで 2 回評価される。`hoist_compound_place` は、単純な添字（`Local j`）を場所に残す。`src/ownership/checker_body.rs` の `collect_d9_mutable_ref_roots` の `walk` は `Index` を通らないので、D9 の守りが添字の場所に届かない。

### G86 の後に残った、同じ種類の形

G86 は、キーが場所の参照を付け替える場合に、参照の排他の再借用をキーの前に固定する。この固定の方式に由来する次の 3 つは、G86 の独立レビューと修正で確かめた（[G86](_completed/G86-compound-assign-index-reads-rebindable-base-after-key.md) の決定 D4・D7・D8。プログラムの全文はそのチケットにある）。G86 の実装者の見立てでは、所有権検査に「キーの評価中は共有、書き込みで排他」の借用を入れれば、3 つとも解消する（確かめていない）。

- **別名を通した付け替えの見落とし**: `let c = ref mut cell` の後の `(deref cell.items)[0][{ c.items = ref mut ds; 0 }] += 50`（要素が `IndexMut` の型）は受理され、付け替えた後のコンテナ（`ds`）を更新する。同じ式の `= 50` は `E1014` である。判定（`key_redirects_place`）が、場所を式の経路で比べるためである。型で別名とみなす案は、別のレコードの同じ型のフィールドへ代入するキー（`{ o.items = ref mut es; cell.items.length - 1 }`）を新たに拒否するので、採らなかった。
- **参照を持つレコードを置き換えるキー**: `(deref cell.items)[0][{ cell = { cell with tag = cell.tag + 1 }; 0 }] += 50` と `= 50`（要素が `IndexMut` の型）は、G86 の前は受理されて正しく動いていたが、G86 の後は `E1014`（help つき）である。キーは `items` を変えていない。
- **付け替える前の読み取り**: `(deref r)[{ let n = r.length; r = ref mut ys; n - 1 }] += 1` は、固定する経路（複合代入と、組み込みでない要素への書き込み）では `E1014`、組み込みの要素への `=` では受理である。

## 進め方

1. 上の 3 つの形を検査として書き、今の結果を記録する。フィールドの添字、スライス、`Vec`、Tensor、利用者の `IndexMut` の場合も並べる。
2. 直し方を決める。候補: (a) 右辺か後のキーが、場所の中の局所か参照を変更しうるとき（G86 の `key_redirects_place` と同じ種類の判定）だけ、その値を先に生成束縛へ確定する。(b) その形を `E1014` で拒否する（単純代入で、右辺が添字の局所を変える形の今の扱いと比べる）。変更しない形の生成 IR が、変更の前と一致することを条件にする。
3. 実装し、文書の複合代入の規則に、この場合の動作を書く。

## 受け入れ条件

- [x] 上の 3 つの形が、規則どおりの要素を更新する（`51 2 3`、`51 4`、`71 3`）か、決めた診断で拒否される。
- [x] 「G86 の後に残った、同じ種類の形」の 3 つの扱い（直すか、今のまま文書に残すか）を決め、結果を検査で固定している。
- [x] 右辺と後のキーが場所を変更しない複合代入の生成 IR が、変更の前とバイト単位で一致する（G86 が使った fixture、`-O0`）。
- [x] `docs/language/05-control-and-expressions.md` と `Tsuzuri-Reference` が、この場合の動作を書いている。（分割章 `docs/language/05-control-and-expressions.md` を更新済み。`docs/language.md` の合成と `Tsuzuri-Reference` 同期はバッチトレイン統合フェーズで実施）

## 対象外

- キーの評価中にベースのコンテナそのものを置き換える形（[G89](G89-compound-assign-key-evaluates-without-shared-guard-on-base.md)）。

## 決定・実装・検証（2026-12-11）

- **設計判断（候補 (a) の採用）**: 言語規則「対象の場所 `p` の部分式を 1 回だけ評価する」に合致し、`xs[i] += { i += 1; … }` のような自然な添字更新を受理しつつ、右辺・後続キーが場所を変更しないすべてのプログラムで生成 IR を一切変えない候補 **(a)** を採用した。
  - 後続キーによる先行添字局所の変更: `hoist_compound_place` に後続キー列 `later` を渡し、単純添字が読む局所を後続キーが代入・排他借用する場合のみ `$compound.idx.` へ先行束縛する。
  - 右辺による先行添字局所・参照の変更: `compound_builtin_rhs` 検査後の型付き右辺式（暗黙 `ref mut` や右辺内の複合代入を含む）が先行添字局所を変更するか場所内の排他参照を付け替える場合のみ、`hoist_compound_place_for_rhs` でソース順の位置へ `$compound.idx.` または `$index.pin.` を挿入する（`compound_assign_non_builtin`・`compound_assign_indexed` の参照付け替えも同様に固定）。
- **G86 残件 3 種の扱い**:
  1. **別名を通した付け替え（解消）**: `is_guardable_index_place` を拡張して確定済み添字を持つ `Index` ベースもガード対象としたことで、`let c = ref mut cell` 生存下の `(deref cell.items)[0][{ c.items = ref mut ds; 0 }] += 50` は単純代入 `= 50` と同じく `E1014` となり、無関係な別レコード `o` への代入は従来どおり受理される（旧「既知の制限」を解消）。
  2. **参照保持レコードの更新キー**: 排他参照のムーブを伴う `{ cell with tag = ... }` は単純代入・複合代入ともに `E1014`（`let` 先行束縛 help 付き）として維持・テスト固定。
  3. **付け替え前の参照経由読み取り**: 排他再借用による先行固定の帰結として従来どおり `E1014`（help 付き）を維持・テスト固定。
- **検証**:
  - 配列・レコードフィールド・排他スライス・`Vec`・Tensor・利用者 `IndexMut`・`AddAssign` について native / wasm32 の `-O0`・`-O3` で規則どおりの出力（`51 2 3`、`51 4`、`71 3` 等）を確認し、G86 残件 3 種をテストで固定した。
  - G86 と同一の 8 フィクスチャおよび単純参照・添字プログラムの計 18 ファイル（native / wasm32、`--emit llvm -O0`）が変更前後でバイト単位完全一致することを確認した。
