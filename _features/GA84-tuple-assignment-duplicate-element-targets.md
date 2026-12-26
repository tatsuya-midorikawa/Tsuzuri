# GA84: タプル一括代入の重複検査が、境界付きの排他スライス（`ref mut xs[0..]`）を通る要素と、同じ代入で先に代入した変数を添字にする要素（`(i, xs[i], xs[i]) = ...`）を比較せず、同じ配列要素へ 2 回書く代入を `E1014` にしないで受理する

| 項目 | 内容 |
| --- | --- |
| ID | GA84 |
| 分類 | 不具合（型検査の誤受理。文書が `E1014` と定めるタプル一括代入を受理する） |
| 優先度 | P3（誤ったプログラムを受理する不具合で、2 回の格納は左から右へ順に実行されて古い値は 1 回ずつ解放されるため、メモリ安全性と正しいプログラムの意味には影響しない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 関連 | [B14](_completed/B14-tuple-destructuring-assignment.md)（この重複検査を追加したチケット）, [A51](_completed/A51-array-element-exclusive-borrow-and-at-mut.md)（`Array.at_mut`・`ref mut arr[i]`）, [C08](_completed/C08-mutable-slices.md)（排他スライス）, [C24](_completed/C24-arena-inplace-cyclic-and-place-indexing.md)（`extract_static_assign_path` に `Arena.at_mut` の扱いを足したコミット `913702de` のチケット）, [A56](_completed/A56-postfix-at-lookup-operators.md)（後置ルックアップの `(h@[g], h@[g]) = ...` を同じ重複検査の対象にしたチケット） |
| 親 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（`docs/language.md:4063` が `E1014` と定める同じ場所への複数回の書き込みを、重複検査が比較していない 2 種類の書き方にも報告する修正。言語仕様は変えず、文書には対象になる書き方の例を足す） |
| 影響 | タプル一括代入の左辺に、(1) 境界を持つ排他スライス式（`ref mut xs[0..]`、`ref mut xs[1..]`、`ref mut xs[..2]` など）をその場に書き、`Array.at_mut` または添字で要素を指すターゲットがあって、同じ配列の同じ要素（またはその要素のフィールド）を別のターゲットも指すプログラム、(2) 左辺で先に代入したローカル変数を、後ろの 2 つ以上のターゲットの添字に使うプログラム。どちらも 2 回目の格納が 1 回目の値を上書きして破棄する。同じ要素へ 2 回書かないプログラムの結果は変わらない |
| 主な影響ファイル | `src/check/checker_expr.rs`（`StaticAssignStep`、`static_index_step`、`extract_static_assign_path`）, `tests/tuples.rs`, `docs/language/05-control-and-expressions.md`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

タプル一括代入の重複検査（[B14](_completed/B14-tuple-destructuring-assignment.md)）は、左辺の各要素（以下「ターゲット」）を 2 段階で調べます。

- 型検査側: `Checker::check_tuple_assign_static_overlaps`（`src/check/checker_expr.rs:8411-8496`）が、各ターゲットを `extract_static_assign_path`（`:8329-8409`）で「ルートのローカル変数と、フィールド・添字のステップ列」（以下「静的パス」）に変換します。ルートが同じで、一方のステップ列がもう一方の先頭部分と一致する組を `E1014` にします（`:8459-8463`）。添字のステップは `static_index_step`（`:8267-8327`）が作ります。
- 所有権検査側: `E::Assign` の arm（`src/ownership/checker_body.rs:10980-11007`）と、`ref mut` のターゲットを扱う `E::Borrow` の arm（`:10780-10808`）が、ターゲットの `Place` の重なりを調べます。配列の全要素は 1 つの場所 `ELEMENT` で表されます（`src/ownership.rs:77-78`）。条件 `!prev.fields.contains(&ELEMENT) || !tracked.fields.contains(&ELEMENT)`（`:10791-10792`、`:10990-10991`）があるため、2 つのターゲットがどちらも要素を通るときは報告しません。

そのため、同じ配列の要素どうしの重複を見つけるのは型検査側だけです。型検査側の静的パスに次の 2 件の欠陥があり、該当する組はどちらの段階でも報告されません。

再現は、HEAD `e01404da` の `target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`、macOS arm64）で、プログラムを 1 個ずつ別のディレクトリに `Main.tz` として置き、そのディレクトリで実行した結果です。下のコマンドの `target/debug/tsuzuri` は、リポジトリのルートにあるこのバイナリを指します。マニフェストのないソースは edition 2028 で読まれます（`src/syntax.rs:37` の `Edition::LATEST`）。`Debug.print` は標準エラー出力へ書きます。

### 欠陥 1: 境界付きスライスを通るターゲットに静的パスがなく、比較から外れる（`src/check/checker_expr.rs:8372-8380`、`:8406`、`:8458`）

- `extract_static_assign_path` がスライスを通過して元の配列へ進むのは、スライスがパターン `TypedExprKind::Slice { value: inner, start: None, end: None }`（`:8372-8380`）に一致するときだけです。境界のないこの形は、`ref mut xs` を `ref mut [T..]` へ暗黙変換する `Checker::whole_view`（`:13079-13092`）が作ります。
- 境界を持つスライス（`ref mut xs[0..]`、`ref mut xs[1..]`、`ref mut xs[0..2]`、`ref mut xs[..2]`）は `_ => return None`（`:8406`）に進み、ターゲット全体の静的パスがなくなります。
- `check_tuple_assign_static_overlaps` は、静的パスのあるターゲットだけを比較して `seen` に記録します（`if let Some((root, steps)) = path`、`:8458`）。静的パスのないターゲットは、前のターゲットとも後ろのターゲットとも比較されません。
- 文書が配列全体の排他スライスの書き方として挙げるのは `ref mut xs[0..]` です（`docs/language.md:4154`。`ref mut xs[..]` は `E0002` で、その診断も `ref mut xs[0..]` を勧めます）。この書き方をターゲットの中に書くと、比較から外れます。

再現 1:

```text
let mut xs = [["p"], ["q"], ["r"]]
(deref (Array.at_mut 1 (ref mut xs[0..])), deref (Array.at_mut 1 (ref mut xs[0..]))) = (["one"], ["two"])
Debug.print xs
```

コマンド:

```text
target/debug/tsuzuri check Main.tz
target/debug/tsuzuri run Main.tz -O0
```

観測した結果: `check` は診断を出さず、終了コード 0 で終わります。`run` は終了コード 0 で次を出力します。`xs[1]` に `["one"]` が格納され、続けて `["two"]` で上書きされます。

```text
[["p"], ["two"], ["r"]]
```

`run Main.tz -O3` と `run Main.tz -O0 --backend fast` も同じ出力で、`check Main.tz --target wasm32` も終了コード 0 です。

期待する結果は、`check` が `E1014` を報告することです。2 行目の `ref mut xs[0..]` を 2 か所とも `ref mut xs` に替えた対照プログラムは、`check` が終了コード 1 で次を報告します。

```text
./Main.tz:2:39: error[E1014]: cannot assign to duplicate or overlapping places in the same tuple assignment
  2 | (deref (Array.at_mut 1 (ref mut xs)), deref (Array.at_mut 1 (ref mut xs))) = (["one"], ["two"])
    |                                       ^
  note: first assigned here in the same tuple assignment
    --> ./Main.tz:2:2
  2 | (deref (Array.at_mut 1 (ref mut xs)), deref (Array.at_mut 1 (ref mut xs))) = (["one"], ["two"])
    |  ^
```

仕様の根拠は次のとおりです。

- `docs/language.md:4063`: 「同一の一括代入内で重複・重なり合う場所（`(x, x) = ...`、`(r, r.f) = ...`、同一添字 `(a[i], a[i]) = ...`、エイリアス参照 `(deref p, x) = ...` など）への複数回書き込みは `E1014` で拒否されます」。
- `docs/language.md:2774`: 可変な配列から `ref mut [T..]` への暗黙変換は「配列全体の排他スライス（`ref mut values[0..]` と同じ）」です。`ref mut xs` と `ref mut xs[0..]` は同じスライスです。
- `docs/language.md:4154`: 「全体は `ref mut values[0..]`。`ref mut values[..]` は `E0002`」。
- `docs/architecture.md:1602`: 「静的重複・包含パス検査（`check_tuple_assign_static_overlaps`）および所有権検査側の `tuple_assign_arms` 排他検査により同一プレースや重なり合うパスへの重複書き込みを `E1014` で拒否します」。
- `tests/tuples.rs:468-475` は、`ref mut xs` と書いた同じ形（`Array.at_mut 0` を 2 回）に `E1014` を期待しています。

再現 1 の 2 行目の左辺を、`xs` の要素 1 を指す 7 通りの書き方の組に替えた 49 個のプログラムを `check` しました。行が 1 つ目のターゲット、列が 2 つ目のターゲットで、`A` は終了コード 0、`R` は `E1014` です。

```text
                                               1 2 3 4 5 6 7
1 xs[1]                                        R R R A A A A
2 deref (ref mut xs[1])                        R R R A A A A
3 deref (Array.at_mut 1 (ref mut xs))          R R R A A A A
4 deref (Array.at_mut 1 (ref mut xs[0..]))     A A A A A A A
5 deref (Array.at_mut 0 (ref mut xs[1..]))     A A A A A A A
6 deref (Array.at_mut 1 (ref mut xs[0..2]))    A A A A A A A
7 deref (Array.at_mut 1 (ref mut xs[..2]))     A A A A A A A
```

境界付きスライスを含まない 9 組は `E1014` で、1 つでも含む 40 組は受理されます。文書が `ref mut xs` と同じスライスだと明記しているのは、4 の `ref mut xs[0..]` です。5 は、スライスの開始位置を添字に足すと同じ要素になる書き方です。6 と 7 は、開始位置が 0 または省略で、終了位置を持つ書き方です。重複検査がスライスの位置をどこまで計算するかを、文書は定めていません。このチケットでは、開始位置が定数か省略のスライス（4〜7 の全部）を修正の対象にします（「進め方」2）。

再現 1 を次のように変えたプログラムの結果です。

| 再現 1 からの変更 | `check` | `run -O0`・`-O3` の出力 |
| --- | --- | --- |
| 左辺を `(xs[1], deref (Array.at_mut 1 (ref mut xs[0..])))` に替える。2 つのターゲットを入れ替えた形も同じ | 終了コード 0 | `[["p"], ["two"], ["r"]]` |
| 左辺を `(xs[1], deref (Array.at_mut 0 (ref mut xs[1..])))` に替える | 終了コード 0 | `[["p"], ["two"], ["r"]]` |
| 左辺を `(deref (ref mut (ref mut xs[0..])[1]), xs[1])` に替える（`Array.at_mut` を使わず、スライスを添字で引く形。起票時に追加で実行） | 終了コード 0 | `[["p"], ["two"], ["r"]]` |
| 2 行目の前に `let s = ref mut xs[0..]` を置き、左辺を `(deref (Array.at_mut 1 s), deref (Array.at_mut 1 s))` に替える（スライスがローカル変数で、それ自身がルートになる） | `E1014`（3:28） | – |
| 左辺を `(xs, deref (Array.at_mut 0 (ref mut xs[0..])))`、右辺を `([["w"]], ["two"])` に替える。ターゲットと右辺の要素を入れ替えた形も同じ | `E1014`（所有権検査側が、配列全体と要素の重なりを報告する） | – |
| 左辺を `(deref (Array.at_mut 0 (ref mut xs[0..1])), deref (Array.at_mut 0 (ref mut xs[2..])))` に替える | 終了コード 0（要素 0 と要素 2 への書き込みなので正しい） | `[["one"], ["q"], ["two"]]` |
| `ref mut xs[0..]` を 2 か所とも `ref mut xs[..]` に替える | `E0002`（`a slice needs at least one bound; write 'ref mut xs[0..]' for an exclusive slice of the whole array`） | – |

要素と、その要素のフィールド（`docs/language.md:4063` の `(r, r.f)` の形）も、境界付きスライスを通ると受理されます。

```text
record R { s: [string], n: i64 }
let mut rs = [R { s: ["p"], n: 1 }]
(rs[0].s, deref (Array.at_mut 0 (ref mut rs[0..]))) = (["one"], R { s: ["two"], n: 2 })
Debug.print rs[0].s
```

`check` は終了コード 0 で、`run Main.tz -O0` と `-O3` は `["two"]` を出力します。3 行目の `ref mut rs[0..]` を `ref mut rs` に替えると、`check` は 3:11 に `E1014` を報告します。

利用者定義の `Drop` を持つ値で同じ形を実行すると、各値のデストラクタは 1 回ずつ実行されます。

```text
record Ticket { id: i64 }

instance Drop<Ticket> {
    fn drop value = do! IO.puts ("drop " + str value.id)
}

def main :: unit -> i32 = \() ->
    let mut ts = [Ticket { id: 1 }, Ticket { id: 2 }]
    (deref (Array.at_mut 0 (ref mut ts[0..])), deref (Array.at_mut 0 (ref mut ts[0..]))) = (Ticket { id: 10 }, Ticket { id: 20 })
    do! IO.puts "assigned"
    0
```

`check` は終了コード 0 で、`run Main.tz -O0` と `-O3` は `drop 1`、`drop 10`、`assigned`、`drop 20`、`drop 2` の順に出力します。1 回目に格納した値 10 は、2 回目の格納で解放されます。

### 欠陥 2: 同じ代入で先に代入したローカル変数を添字にすると、読み取りごとに別のキーになる（`src/check/checker_expr.rs:8279-8281`、`:8321-8325`、`:8476-8478`）

- `check_tuple_assign_static_overlaps` は、ステップ列が空のターゲット（ローカル変数そのもの）を見つけると、その変数を `assigned_locals` に入れます（`:8476-8478`）。
- `static_index_step` がローカル変数の添字に `LocalIndex(id)` を返すのは、`!assigned_locals.contains(id)` のときだけです（`:8279-8281`。末尾からの添字 `^i` の `FromEndLocal(id)` も同じ条件です、`:8294-8296`）。
- `assigned_locals` に入った変数を添字にすると、既定の arm（`:8321-8325`。`^i` は `:8297-8301`）が、読み取りごとに新しい番号の `DynamicIndex` を返します。`DynamicIndex` は番号が違えば等しくありません。
- そのため `(i, xs[i], xs[i])` の 2 つの `xs[i]` は、間に `i` への代入がなく同じ要素を指すのに、異なるキーとして比較されます。`IndexMut` の添字（`m[i, 1]`）と `Array.at_mut i ...` のキーも同じ `static_index_step` を通るので（`:8403`、`:8449-8453`）、同じ結果になります。

再現 2:

```text
let mut xs = [["p"], ["q"], ["r"]]
let mut i = 0
(i, xs[i], xs[i]) = (1, ["one"], ["two"])
Debug.print xs
```

コマンド:

```text
target/debug/tsuzuri check Main.tz
target/debug/tsuzuri run Main.tz -O0
```

観測した結果: `check` は診断を出さず、終了コード 0 で終わります。`run` は終了コード 0 で次を出力します。

```text
[["p"], ["two"], ["r"]]
```

`run Main.tz -O3` と `run Main.tz -O0 --backend fast` も同じ出力で、`check Main.tz --target wasm32` も終了コード 0 です。

期待する結果は、`check` が 3 行目に `E1014`（`cannot assign to duplicate or overlapping places in the same tuple assignment`）を報告することです。`docs/language.md:4063` は、同一添字 `(a[i], a[i]) = ...` を `E1014` の例に挙げ、「左辺の各プレースを左から右へ順次評価・格納する」と定めています。2 つの `xs[i]` はどちらも `i = 1` の格納の後で評価され、`xs[1]` を指します。`tsuzuri-docs` の `docs/expressions/bindings-and-values.md:148` も、`(a[i], a[i]) = ...` は「コンパイル時に **`E1014`** で拒否されます」と書いています。

再現 2 の 3 行目を次のように替えたプログラムの結果です。

| 3 行目 | `check` | `run -O0`・`-O3` の出力 |
| --- | --- | --- |
| `(i, deref (Array.at_mut i (ref mut xs)), deref (Array.at_mut i (ref mut xs))) = (1, ["one"], ["two"])` | 終了コード 0 | `[["p"], ["two"], ["r"]]` |
| `(i, (xs[i], xs[i])) = (1, (["one"], ["two"]))`（入れ子のタプル。起票時に追加で実行） | 終了コード 0 | `[["p"], ["two"], ["r"]]` |
| `(i, xs[^i], xs[^i]) = (2, ["one"], ["two"])`（起票時に追加で実行） | 終了コード 0 | `[["two"], ["q"], ["r"]]` |
| `(xs[i], xs[i], i) = (["one"], ["two"], 1)`（添字を読んだ後で `i` に代入する） | `E1014`（3:9） | – |
| `(i, xs[1], xs[1]) = (1, ["one"], ["two"])`（添字が定数） | `E1014`（3:12） | – |
| 2 行目の後に `let mut j = 0` を置き、`(j, xs[i], xs[i]) = (1, ["one"], ["two"])`（先に代入するのが別の変数） | `E1014`（4:12） | – |
| `(i, xs[i], i, xs[i]) = (1, ["one"], 2, ["two"])`（`i` を 2 回代入する。起票時に追加で実行） | `E1014`（3:12。2 つ目の `i` が重複） | – |
| `(xs[i], i, xs[i]) = (["one"], 1, ["two"])` | 終了コード 0（`xs[0]` と `xs[1]` への書き込みなので正しい） | `[["one"], ["two"], ["r"]]` |

`IndexMut` の添字を使う次のプログラムも受理されます（起票時に追加で実行）。`check` は終了コード 0 で、`run Main.tz -O0` と `-O3` は `2` を出力します。3 行目を `(m[i, 1], m[i, 1], i) = (1.0, 2.0, 1)` に替えると、`check` は 3:11 に `E1014` を報告します。

```text
let mut m: Tensor<f64> = Tensor.zeros [2, 2]
let mut i = 0
(i, m[i, 1], m[i, 1]) = (1, 1.0, 2.0)
Debug.print m[1, 1]
```

欠陥 1 の `Drop` のプログラムの 9 行目を、`let mut i = 1` と `(i, ts[i], ts[i]) = (0, Ticket { id: 10 }, Ticket { id: 20 })` の 2 行に替えると、`check` は終了コード 0 で、`run Main.tz -O0` と `-O3` は `drop 1`、`drop 10`、`assigned`、`drop 20`、`drop 2` の順に出力します。

### 形式モデルでの反例

Lean 4 の `OwnershipBorrows.lean` と F* の `OwnershipBorrows.fst` は、ターゲットが指す場所を仕様として定義し（`den`。`ref mut values` と `ref mut values[0..]` を同じ場所にし、代入後の同じ変数の 2 回の読み取りを同じキーにします）、仕様の判定（`specReject`・`spec_overlap`）と、2 段階の検査を書き写した実装の判定（`implAccept`・`impl_accept`）を比べます。次の定理は、仕様が拒否する組を実装が受理することを述べます。上のブロックが Lean、下のブロックが F* で、どちらも 1 つ目が欠陥 1、2 つ目が欠陥 2 です。

```text
theorem cex_at_mut_bounded_slice_twice :
    specReject [.atMut (.const 0) (.loc 0) (some 0), .atMut (.const 0) (.loc 0) (some 0)] = true ∧
    implAccept [.atMut (.const 0) (.loc 0) (some 0), .atMut (.const 0) (.loc 0) (some 0)] = true
theorem cex_assigned_index_twice :
    specReject [.loc 5, .index (.loc 0) (.assigned 5), .index (.loc 0) (.assigned 5)] = true ∧
    implAccept [.loc 5, .index (.loc 0) (.assigned 5), .index (.loc 0) (.assigned 5)] = true
```

```text
let w_slice0 : target = { troot = 0; segs = [AtMut (KConst 0) (Some 0)] }
let cex_at_mut_bounded_slice_twice : unit =
  assert_norm (spec_overlap w_slice0 w_slice0 && impl_accept w_slice0 w_slice0)
let w_assigned : target = { troot = 0; segs = [Index (KAssigned 5)] }
let cex_assigned_index_twice : unit =
  assert_norm (spec_overlap w_assigned w_assigned && impl_accept w_assigned w_assigned)
```

境界付きスライスも、同じ代入で代入済みの変数の添字も含まないターゲットでは、型検査側の静的パスが仕様の場所と一致し（Lean の `extract_eq_den`、F* の `extract_static`）、仕様が拒否する組を実装も拒否することが証明されています（F* の `sound_without_bounded_slices` はモデルの任意の組、Lean の同名の定理は深さ 2 以下の 182 × 182 組）。Lean の `divergences_need_a_bounded_slice_or_an_assigned_key` は、926 × 926 組のうち仕様が拒否して実装が受理する 6944 組のどれもが、この 2 つのどちらかを含むことを示します。2 つのモデルは、起票時に Lean 4.37.1 と F* で検査し直して通りました。

## 進め方

1. **代入済みのローカル変数の添字を、代入の前後で区別するステップにします（欠陥 2、`src/check/checker_expr.rs:59-69`、`:8267-8327`）**
   - `StaticAssignStep::LocalIndex(usize)` と `FromEndLocal(usize)` に、「この一括代入がその変数へ代入した後で読んだか」を表す `bool` を足します（例: `LocalIndex(id, assigned_locals.contains(id))`）。`:8279` と `:8294` の条件 `if !assigned_locals.contains(id)` を外し、代入済みの変数にも `DynamicIndex` ではなくこのステップを返します。
   - これで、代入の後の 2 回の読み取りは等しくなり（`(i, xs[i], xs[i])` は `E1014`）、代入の前の読み取りと後の読み取りは異なるステップになります（`(xs[i], i, xs[i])` は受理のまま）。
   - `bool` は 1 つで足ります。同じ変数を 2 回ターゲットにした代入は `(i, ..., i)` の重複として `E1014` になり、別名を通る書き込み（`let p = ref mut i` の後の `(i, deref p)`）は所有権検査側が `E1014` にします（`tests/tuples.rs:184-192`）。受理される一括代入が変数名を通して同じ変数へ代入するのは、1 回までです。
   - ターゲットの添字の式の中でその変数へ代入する一括代入（`(i, xs[i], ys[{ i = 2; 0 }], xs[i]) = (1, 10, 5, 20)`）では、その変数の添字に今と同じ `DynamicIndex` を返します。2 つの `xs[i]` の間で `i` が変わるので、`bool` が同じでも同じ要素とは限りません。この代入は今は受理され、`xs[1]` と `xs[2]` へ書きます（`tsuzuri run Main.tz -O0` の `xs[1] + xs[2]` は 30。Copilot のレビューを受けて確認）。ターゲットの式を先に走査し、ターゲットそのもの以外の位置で代入されるローカル変数の集合を作って判定します。
   - `Construct` と `TupleIndex` の再帰（`:8304-8320`）は同じ関数を呼ぶので、`m[i, 1]` のような `IndexMut` の添字にも同じ変更が適用されます。
2. **境界付きスライスを通過して元の配列へ進みます（欠陥 1、`:8329-8409`）**
   - `extract_static_assign_path` に、境界を持つ `TypedExprKind::Slice { value: inner, start, end }` の arm を足します。スライスを引く添字のステップ（`Array.at_mut` の arm が `:8403` で、`Index` の arm が `:8369` で直前に積んだもの）をスライスの位置に合わせて書き換え、`cur = inner` で元の配列へ進みます。
   - スライスの参照を外す `Deref` が、添字のステップとスライスの間に積まれているときは取り除きます（`Array.at_mut` の arm の `:8394-8398` と同じ扱い）。`(ref mut xs[0..])[1]` の静的パスを `xs[1]` と同じにするためです。`Checker::autoderef`（`:10692-10702`）がスライスの参照に `Dereference` を挟むと読めますが、起票時には型付き式を出力して確かめていません。手順 4 の `deref (ref mut (ref mut xs[0..])[1])` のテストで確かめます。
   - 開始位置の式は、キーと同じ方法で分類します（`Cast`・`SaturatingIndex` を外して `Int`・`GenericInteger` を見る、`:8273-8278`。`lifted` に入った生成ローカル変数は束縛された式を見る、`:8365-8368`）。
   - 書き換えの規則は次のとおりです。「`DynamicIndex` にします」は、新しい番号の `DynamicIndex` に置き換える意味です。
     - ステップが `FromEndConst`・`FromEndLocal`（末尾からの添字）のとき: 開始位置に関係なく、スライスに終了位置がなければ変えず（スライスの末尾は配列の末尾と同じ）、あれば `DynamicIndex` にします。
     - それ以外のステップで、開始位置がない（`[..b]`）か定数 0 のとき: 変えません。
     - それ以外のステップで、開始位置が 0 以外の定数 `s` のとき: `ConstIndex(k, false)` は `ConstIndex(k + s, false)` にします（`k + s` があふれるときは `DynamicIndex`）。他のステップは `DynamicIndex` にします。
     - それ以外のステップで、開始位置が定数でないとき: `DynamicIndex` にします。
   - `DynamicIndex` にしたターゲットも、ルートと手前のステップ列を持ちます。他の要素とは「実行時にだけ分かる添字」として比較され、今の `(a[i], a[j])` と同じく受理されます。互いに重ならない 2 つのスライス（`xs[0..1]` と `xs[2..]` の要素 0）は、`ConstIndex(0)` と `ConstIndex(2)` になって受理のままです。
3. **所有権検査側（`src/ownership/checker_body.rs:10780-10808`、`:10980-11007`）は変えません**。静的パスのないターゲットを配列全体として扱って要素どうしの重なりを報告する方法は、互いに重ならない 2 つの境界付きスライスへの書き込み（欠陥 1 の「再現 1 からの変更」の表の 6 行目。今は受理され、それが正しい動作です）を拒否するので採りません。
4. **回帰テストを `tests/tuples.rs` の `tuple_destructuring_assignment_checks_types_places_and_rejections`（`:98-206`）に足します**。次のソースは、起票時に `tsuzuri check`（edition 2028）が受理することを確認しました。テストの `rejects_2027`・`accepts_2027`（edition 2027）では実行していません。コマンドラインからは edition を選べないためです（マニフェストの `edition` キーは `E0002` になります。`tests/editions.rs:163-170`）。
   - `rejects_2027(source, "E1014")` の並び（`:130-204`）に足すもの:
     - `"let mut xs = [1, 2]\n(deref (Array.at_mut 0 (ref mut xs[0..])), deref (Array.at_mut 0 (ref mut xs[0..]))) = (10, 20)\nxs[0]"`
     - `"let mut xs = [1, 2]\n(xs[0], deref (Array.at_mut 0 (ref mut xs[0..]))) = (10, 20)\nxs[0]"` と、2 つのターゲットを入れ替えた形
     - `"let mut xs = [1, 2]\n(xs[1], deref (Array.at_mut 0 (ref mut xs[1..]))) = (10, 20)\nxs[1]"`
     - `"let mut xs = [1, 2, 3]\n(deref (ref mut xs[1]), deref (Array.at_mut 1 (ref mut xs[..2]))) = (10, 20)\nxs[1]"`
     - `"let mut xs = [1, 2, 3]\n(deref (ref mut (ref mut xs[0..])[1]), xs[1]) = (10, 20)\nxs[1]"`
     - `"record R { s: [i64], n: i64 }\nlet mut rs = [R { s: [1], n: 1 }]\n(rs[0].s, deref (Array.at_mut 0 (ref mut rs[0..]))) = ([2], R { s: [3], n: 2 })\nrs[0].n"`
     - `"let mut xs = [1, 2, 3]\nlet mut i = 0\n(i, xs[i], xs[i]) = (1, 10, 20)\nxs[1]"`
     - `"let mut xs = [1, 2, 3]\nlet mut i = 0\n(i, (xs[i], xs[i])) = (1, (10, 20))\nxs[1]"`
     - `"let mut xs = [1, 2, 3]\nlet mut i = 0\n(i, deref (Array.at_mut i (ref mut xs)), deref (Array.at_mut i (ref mut xs))) = (1, 10, 20)\nxs[1]"`
     - `"let mut xs = [1, 2, 3]\nlet mut i = 1\n(i, xs[^i], xs[^i]) = (2, 10, 20)\nxs[1]"`
     - `"let mut m: Tensor<f64> = Tensor.zeros [2, 2]\nlet mut i = 0\n(i, m[i, 1], m[i, 1]) = (1, 1.0, 2.0)\n0"`
   - 欠陥 1 の 49 組の一覧にある 7 通りの書き方を 2 重のループで組み合わせ、`"let mut xs = [[\"p\"], [\"q\"], [\"r\"]]\n(A, B) = ([\"one\"], [\"two\"])\nxs[1].length"` の 49 個のソースが 49 個とも `E1014` になることを確かめるテストを足します。
   - `accepts_2027` の並び（`:100-127`）に足すもの（かっこ内は、起票時に `tsuzuri run Main.tz -O0` が出力した値）:
     - `"let mut xs = [1, 2, 3]\nlet mut i = 0\n(xs[i], i, xs[i]) = (10, 1, 20)\nxs[0] + xs[1]"`（30）
     - `"let mut xs = [1, 2, 3, 4]\nlet (left, right) = Array.split_at_mut 2 (ref mut xs)\n(deref (Array.at_mut 0 left), deref (Array.at_mut 0 right)) = (10, 30)\nxs[0] + xs[2]"`（40）
     - `"let mut xs = [1, 2]\nlet i = 0\nlet j = 1\n(xs[i], xs[j]) = (xs[j], xs[i])\nxs[0]"`（2）
     - `"let mut xs = [1, 2, 3]\n(deref (Array.at_mut 0 (ref mut xs[0..1])), deref (Array.at_mut 0 (ref mut xs[2..]))) = (10, 20)\nxs[0] + xs[2]"`（30）
     - `"let mut xs = [1, 2, 3]\n(xs[0], deref (Array.at_mut 0 (ref mut xs[1..]))) = (10, 20)\nxs[0] + xs[1]"`（30。定数の開始位置を足した結果が別の要素になる）
     - `"let mut xs = [1, 2, 3]\nlet k = 1\n(xs[0], deref (Array.at_mut k (ref mut xs[1..]))) = (10, 20)\nxs[0] + xs[2]"`（30。開始位置が 0 以外でキーが変数なので `DynamicIndex` になる）
     - `"let mut xs = [1, 2, 3]\nlet mut ys = [0]\nlet mut i = 0\n(i, xs[i], ys[{ i = 2; 0 }], xs[i]) = (1, 10, 5, 20)\nxs[1] + xs[2]"`（30。添字の式の中で `i` へ代入するので、2 つの `xs[i]` は別の要素になる）
5. **文書を更新します**
   - `docs/language/05-control-and-expressions.md:341`（`docs/language.md:4063` の元の章）の例の並びに、境界付き排他スライスを通る形（`(a[i], deref (Array.at_mut i (ref mut a[0..]))) = ...`）と、同じ代入で先に代入した変数を添字にする形（`(i, a[i], a[i]) = ...`）を足します。
   - `docs/architecture/04-ownership-and-lowering.md:40`（`docs/architecture.md:1602` の元の章）の `check_tuple_assign_static_overlaps` の説明に、スライスの定数の開始位置を添字に足すことと、代入済みのローカル変数の添字を代入の前後で区別することを足します。
   - `node scripts/gen-docs.mjs` で `docs/language.md` と `docs/architecture.md` を作り直します。
   - `tsuzuri-docs` の `docs/expressions/bindings-and-values.md:148` に同じ 2 つの例を足し、`TSUZURI_BIN=<tsuzuri> TSUZURI_REPO=<tsuzuri-lang> node scripts/check-docs.mjs docs/expressions/bindings-and-values.md` で確かめます。
6. **検証します**。`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_frontend tuple_destructuring_assignment`、`node scripts/slot.mjs -- cargo nextest run --locked --workspace`、`node scripts/check-pr-ready.mjs` を実行します。`std/`・`benchmarks/`・`tests/`・`examples/` に、この修正で新しく `E1014` になるタプル一括代入は、起票時の検索では見つかりませんでした。

## 受け入れ条件

- [ ] 再現 1 と再現 2 のプログラムで、`target/debug/tsuzuri check Main.tz` が終了コード 1 になり、`error[E1014]: cannot assign to duplicate or overlapping places in the same tuple assignment` を報告します（`check Main.tz --target wasm32` も同じです）。
- [ ] 欠陥 1 の 49 組の一覧にある 7 通りの書き方の 49 組が、手順 4 のテストで 49 組とも `E1014` になります。
- [ ] 手順 4 の `rejects_2027` に足した 12 個のソース（入れ替えた形を含む）が `E1014` になります。
- [ ] 手順 4 の `accepts_2027` に足した 7 個のソースが受理され、`target/debug/tsuzuri run Main.tz -O0` と `-O3` が 30、40、2、30、30、30、30 を出力します。
- [ ] `node scripts/slot.mjs -- cargo nextest run --locked --test suite_frontend tuple_destructuring_assignment` が通り、既存のケース（`tests/tuples.rs:150-203`、`:457-485`）の結果が変わりません。
- [ ] `node scripts/slot.mjs -- cargo nextest run --locked --workspace` が通ります。
- [ ] `node scripts/gen-docs.mjs --check` と `node scripts/check-pr-ready.mjs` が通り、`docs/language.md` と `docs/architecture.md` に手順 5 の記述が入っています。

## 対象外

- 実行時にだけ一致する添字（`(a[i], a[j])` で `i == j`、`(i, xs[i], xs[1])` で `i` に 1 を代入する形）。[B14](_completed/B14-tuple-destructuring-assignment.md) の定めどおり、左から右へ順に格納します。
- 式の計算や比較が要る添字（`(xs[i + 0], xs[i + 0])`、`(xs[0 + 1], xs[1])`、`(xs[r.k], xs[r.k])`）。今は受理されます（起票時に、3 つの形とも `check` が終了コード 0 になることを確認しました）。定数の畳み込みと式どうしの比較は、この修正では足しません。
- 一括代入が代入しないローカル変数を添字にした 2 つのターゲットの間で、別のターゲットの添字の式がその変数へ代入する形（`(xs[i], ys[{ i = 2; 0 }], xs[i]) = (10, 5, 20)`）。2 つの `xs[i]` は別の要素ですが、今は `E1014` になります。この拒否は今の動作で、この修正では変えません。
- 開始位置が定数でないスライスと、開始位置が 0 以外でキーが変数のスライス。「進め方」2 のとおり `DynamicIndex` として扱い、受理のままにします。
- 所有権検査側が配列の全要素を 1 つの場所 `ELEMENT` として扱う設計の変更。
- `let mut` レコードのフィールドへの複合代入が `E1014`・`E1012` で拒否される問題（[GA81](_completed/GA81-compound-assignment-to-let-mut-record-field.md)）。
- キャプチャした `let mut` への書き込みの `E1014` に付く note の文言（[GA86](GA86-e1014-note-for-captured-let-mut.md)）。
