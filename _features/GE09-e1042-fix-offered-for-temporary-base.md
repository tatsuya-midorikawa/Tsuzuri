# GE09: `E1042` の `certain` の修正案 `(ref ...)` が、一時値を基底にした添字にも付き、適用しても `E1013` などで拒否されるため、`tsuzuri fix` がプロジェクトのほかの修正も適用せずに `E2008` で止まる

| 項目 | 内容 |
| --- | --- |
| ID | GE09 |
| 分類 | 不具合（診断の `certain` の修正案と助言の誤り） |
| 優先度 | P3（元のプログラムはもともと拒否され、ファイルは書き換わらない。`E2008` のメッセージが正しい直し方を示し、言語サーバーはこの修正案を出さない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW27](../_perfs/PW27-wave27-p3-cli-cache-fmt-fix-lsp-mcp-kg-and-repl.md) |
| 関連 | [NC16](_completed/NC16-index-ref-and-zero-alloc-element-reads.md)（`E1042` とこの修正案を足したチケット）, [A37](_completed/A37-index-base-place-borrow.md)（一時値の基底を `E1013` にする規則）, [G24](_completed/G24-tsuzuri-fix.md)（`tsuzuri fix` の全か無の検証）, [GC39](_completed/GC39-fix-certain-edits-punned-field-and-renamed-builtin.md)（同じ種類の不具合。`W1001` と `E1040` の `certain` の修正案を直す）, [GB16](_completed/GB16-optional-index-of-temporary-rejected.md)（一時値への `?[k]` の誤った拒否を直す）, [GD72](_completed/GD72-index-assignment-moves-or-misreads-exclusive-reference.md)（同じ `index_access_typed` の、排他借用の対象の渡し方を直す） |
| 親 | [PW27](../_perfs/PW27-wave27-p3-cli-cache-fmt-fix-lsp-mcp-kg-and-repl.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（`certain` を「意味を変えない確実な書き換え」とする文書と、NC16 の受け入れ条件に合わせる。受理するプログラムは変わらない） |
| 影響 | 結果が基底を借用する `Index` の添字（`Tensor`・`Matrix`・`Arena` の窓、利用者のインスタンス）を、関数の結果・`if`・リテラルなどの一時値に `ref` なしで書いたソース。`tsuzuri fix`、`check --json` の `fixes`、テキスト出力の `help` と `fix` に現れる。生成コードには影響しない |
| 主な影響ファイル | `src/check/checker_expr.rs`（`index_access_typed`、`:7644-7678`）, `tests/index_class.rs`, `tests/fix.rs`, `src/explain/codes/E1042.md` |
| 再現 | 「現状」を参照 |

## 現状

以下の結果は、`target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`、macOS arm64）で、プログラムを 1 個ずつ別のディレクトリに `Main.tz` として置いて実行したものです。型検査の中の判定なので、最適化レベルとターゲットには関係しません。Linux と Windows では実行していません。

### 欠陥 1: 基底がプレースかどうかを調べずに、`certain` の修正案を付ける

- `Checker::index_access_typed` は、選んだインスタンスの結果が基底を借用し（`resolved.borrows_base`）、`ref` が添字を覆っていない（`IndexBorrowCover::Uncovered`）とき、`E1042` に「添字の式を `(ref ...)` で包む」`Applicability::Certain` の修正案を付けます（`src/check/checker_expr.rs:7644-7678`）。引数の `value` が基底の型付きの式ですが、この分岐は `value` を見ません。
- `(ref ...)` で包んだ添字を受理するかどうかは、型検査の後の所有権検査が決めます。基底がプレースでも、`self` の先の中身だけを返すインスタンス（`returns_contents`）でもなければ、`E1013` です（`src/ownership/checker_body.rs:9954-9971`）。
- 所有権検査は型エラーがあると実行されないので、利用者に見えるのは `E1042` だけです。`E1013` は、修正案を適用した後に初めて現れます。
- `tsuzuri fix` は、1 ラウンドで診断が増えると、そのラウンドの編集をすべて戻して `E2008` で止まります（`src/fix.rs` の `worsened`（`:558`）と `run_with_initial`）。この動作は G24 の D2 の決定どおりで、誤っているのは修正案を出す側です。

再現プログラムは次のとおりです。

```text
def make :: i64 -> Tensor<i64> = \n -> Tensor.init [n, 4] (\i -> i)

let rows = (make 3)[[Slice.range 0 2]]
Debug.print (Tensor.count rows)
```

`tsuzuri check Main.tz` と `tsuzuri fix .` の結果です（どちらも標準エラー出力、終了コード 1）。

```text
./Main.tz:3:12: error[E1042]: this index gives Tensor.View<i64>, which borrows its base; write 'ref' before it
  3 | let rows = (make 3)[[Slice.range 0 2]]
    |            ^
  help: an index whose result borrows its base is written like an array slice, for example 'ref t[[...]]'
  fix (certain): wrap the index expression in '(ref ...)'
```

```text
<command line>:1:1: error[E2008]: the fixes would introduce E1013 in 'Main.tz' at line 3: borrow requires a local place; bind the temporary with 'let' first; no file was changed; review the fixes with tsuzuri check --json
```

メッセージの助言（`write 'ref' before it`）に従って `let rows = ref (make 3)[[Slice.range 0 2]]` と書いても、`E1013` になります。その `help` は `bind the value with 'let' first, as in 'let base = ...', and index 'base'` で、`E1042` の助言と食い違います。

同じディレクトリに次の `Lib.tz` を足すと、`tsuzuri fix .` は同じ `E2008` で止まり、`Lib.tz` の `to_string` を `str` に直す `E1040` の `certain` の修正案も適用しません。

```text
def show :: i64 -> string = \n -> to_string n
```

期待する結果は次のとおりです。

- `E1042` は今の位置とコードのまま報告され、`certain` の修正案は付かず、`help` が「`let` で束縛してから `ref` を付ける」と案内します。`let base = make 3` と `let rows = ref base[[Slice.range 0 2]]` に書き換えたプログラムは、今も受理されて `8` を出力します。
- `tsuzuri fix .` は `Lib.tz` を直し、残った `E1042` を標準エラー出力に出します。

根拠は次のとおりです。

- `tsuzuri-docs` の `docs/compiler/diagnostics.md:51`: 「`certain` は意味を変えない確実な書き換え」。`README.md` の「修正案の適用」: 「既定は意味論を維持する `certain` のみ」。
- `tsuzuri-docs` の `docs/ownership/borrowing.md:313`: 「`ref (make_tensor ())[[Slice.range 0 2]]` のように一時値をベースとしてビューを切り出すことはできません（先に `let` で束縛します。ただし `ref t[1..=2, ..][0, ..]` のような既存ビューからの連鎖切り出しは元の所有者 `t` の借用を引き継ぐため有効です）」。
- NC16 の受け入れ条件: 「`E1042` の `index_view_requires_ref` の修正案は `certain` で、`tsuzuri fix` の後のソースが通る」。同じチケットの仕様 1 は「一時値の土台（`ref (mk ())[[A]]`）は A37 の規則で `E1013`」としていて、修正案の設計はこの場合を除いていません。

### 基底の形ごとの結果

今のコンパイラは、次の表のすべての基底に `certain` の修正案を付けます。「適用の結果」は `tsuzuri fix` の結果です。添字は、断りのない行では `[[Slice.range 0 2]]` です。`make` は再現プログラムの関数、`mkbox` は `Tensor<i64>` のフィールド `data` を持つレコード `Box` を返す関数、`h` は `Tensor<i64>` のフィールド `t` と `i64` のフィールド `k` を持つレコードの変数です。

| 基底（`t` は `Tensor<i64>` のローカル変数） | 適用の結果 |
| --- | --- |
| `(make 3)`、`(3 \|> make)`、`(if true then make 3 else make 2)`、`match` の式 | `E2008`（`E1013`） |
| 一時値のフィールド: `(mkbox 3).data`、`(Box { data: make 3 }).data`、`{ h with k = 2 }.t` | `E2008`（`E1013`） |
| `Matrix<i64>` を返す関数の結果（添字は `[(Slice.all(), Slice.all())]`）、`Arena<i64>` を返す関数の結果（添字は 2 つのハンドルの `[h1, h2]`） | `E2008`（`E1013`） |
| `Tensor.Mut` を返す `(Tensor.borrow_mut [2, 2] (ref mut xs))`（添字は `[Slice.rest(), 0]`）、`MatrixView.Mut` を返す `(MatrixView.of_array_mut 2 2 (ref mut xs))`（添字は `[(Slice.rest(), Slice.rest())]`） | `E2008`（`E1013`） |
| 要素が参照の一時値 `(Tensor.of_array [2] [ref x, ref x])`（添字は `[[Slice.range 0 1]]`） | `E2008`（`E1013`） |
| 配列リテラルの要素 `[make 3][0]` | `E2008`（`E1012`） |
| 型の決まらない `(Tensor.zeros [3, 4])` | 結果に型注釈があれば `E2008`（`E1013`）、なければ `E2008`（`E1015`） |
| 後置の `[Slice.range 0 2]@[make 3]` | `E2008`（`E1013`） |
| ローカル変数 `t`、フィールド `b.data`、要素 `ts[0]`、`(deref r)`、参照の変数 `r`、`match` で束縛した変数 | 適用され、実行できる |
| 窓の窓 `(ref t[[Slice.range 0 2]])`、`Tensor.View` を返す関数の結果 `(Tensor.view (ref t))`、そのフィールドと `if`、`MatrixView` を返す `(MatrixView.of_array 2 2 (ref xs))`（添字は `[(Slice.all(), Slice.all())]`） | 適用され、実行できる |

最後の行の基底は、`TypedExpr::is_place`（`src/check.rs:4196-4212`）が `false` を返す式ですが、修正案は正しく働きます。`Index<Tensor.View<'a>, …>` のインスタンスは `self.data`（元のデータへの参照）を返し、`self` そのものを借用しないからです。

利用者のインスタンスと定数では、次の表のように分かれます。表の 1 行目のプログラムは次のとおりで、`tsuzuri fix .` の後に `2` を出力します。ほかの行は、レコード、`index` の本体、基底を表のものに替えます。添字は、断りのない行では `[1]` です。

```text
record R { r } { b: ref { r } [i64] }
record Win { r } { items: ref { r } [i64] }
instance Index<Win, i64, R> {
    fn index i self = R { b: ref self.items[(deref i)..] }
}
let xs = [1, 2, 3]
let r = (Win { items: ref xs })[1]
Debug.print r.b[0]
```

| 基底 | インスタンスの本体・キー | 適用の結果 |
| --- | --- | --- |
| 参照を持つ利用者のレコードの一時値 `(Win { items: ref xs })` | 参照のフィールドを返す（`ref self.items[(deref i)..]`、`items` は `ref { r } [i64]`） | 適用され、実行できる |
| 参照と所有する配列を持つレコードの一時値 `(Both { a: ref xs, b: [4, 5, 6] })` | 所有する配列を借用する（`ref self.b[(deref i)..]`） | `E2008`（`E1013`） |
| 参照を持たないレコードの一時値 `(Holder { items: [1, 2, 3] })` | 所有する配列を借用する | `E2008`（`E1013`） |
| 参照を持たないレコードの一時値 `(Tag { n: 1 })` | 定数の配列 `CS` を借用する（`ref CS[(deref i)..]`） | 適用され、実行できる |
| `Holder` の定数 `HH`、定数の一部 `OO.h`・`HS[0]` | キーが定数の `HH[1]`・`OO.h[1]`・`HS[0][1]`、キーを先に評価する `i@[HH]` | 適用され、実行できる |
| 定数 `HH` | キーが定数でない `HH[i]`・`HH[1 + 0]` | `E2008`（`E1013`） |

言語サーバーは適用後の解析で確かめた修正案だけを返すので、再現プログラムではこの修正案を出しません。

既存のテスト `index_view_requires_ref_fix_is_certain_and_check_clean`（`tests/index_class.rs:1278`）は、基底がローカル変数のプログラムだけを調べます。

### 形式モデルでの反例

Lean 4 のモデルでは、`implOffers` が今の実装の修正案の条件、`refAccepted` が所有権検査の受理、`project` がフィールドと要素の並びです。F* のモデルは、根と射影の列と窓の数で基底を表します。

```text
theorem refused_on_every_path (p : List Bool) : refAccepted (project p .call) = false
theorem impl_right_iff (e : Base) : (implOffers e = true → refAccepted e = true) ↔ refAccepted e = true
theorem one_temporary_blocks_all (before after : List Base) :
    runApplies implOffers (before ++ .call :: after) = 0
theorem fixed_keeps_places (e : Base) (h : isPlace e = true) : fixedOffers e = true
```

```text
let certain_fix_rejected (p:list step) (w:nat)
  : Lemma (let b = { root = Temporary; path = p; windows = w } in offered b /\ not (accepted b))
let repaired_applies_the_rest (project:list base) : Lemma (applied repaired project == length (filter repaired project))
```

一時値から始まるどのフィールド・要素の並びでも修正案は拒否され、1 か所あるだけで、プロジェクトの修正が 1 つも適用されません。受理される基底だけに修正案を付ければ、プレースの修正案は失われず、残りの修正はすべて適用されることも証明しました。モデルはプレースでない式を 1 種類にまとめているので、`Tensor.View` を返す関数の結果や定数が受理されることは表していません。直すときの条件は、上の 2 つの表に合わせます。

## 進め方

1. **修正案を付ける条件を `Checker` の関数に分けます（`src/check/checker_expr.rs`）**。`Uncovered` の分岐（`:7644`）から呼び、基底 `value` と、関数の先頭（`:7480`）で求めた `base_first` を渡します。次の順に調べます。この条件に変えたコンパイラは、まだ作っていません。

   | 条件 | 修正案 |
   | --- | --- |
   | `value.is_place()` | `certain`（今と同じ） |
   | 基底の型が std の `Tensor.View` か `MatrixView.MatrixView` | `certain`（今と同じ） |
   | `(self.plain_constant(&value) \|\| self.constant_part(&value)) && !base_first`（定数を静的データとして借用する場合） | `certain`（今と同じ） |
   | 基底が利用者のレコードか共用体で、型が借用を持つ（`Type::carries_loans`） | `likely`。インスタンスの本体で結果が変わり、型検査の時点では決まらないため。関数値のフィールドも借用に数えられる |
   | それ以外 | 付けない |

   - `is_place()` だけを条件にすると、窓の窓や `Tensor.view` の結果で正しく働いている修正案が失われます。`t[[A]][[B]]` は 2 ラウンドで直っているので、`tsuzuri fix` の後に `E1042` が残るようになります。
   - 逆に、型が借用を持つかどうかだけで `certain` にすると、`Tensor.Mut`・`MatrixView.Mut` と `Tensor<ref i64>` の一時値で今の不具合が残ります。
   - `is_place()` は、`Index` の土台の型を `value.ty` のまま調べます。型検査の途中では未解決の型変数のことがあるので、`self.inference.resolve` で解決した型を使います。型の名前の調べ方は `is_std_tensor_family`（`:3506`）と `is_std_matrix_family`（`:6873`）にならいます。
   - 参照を持たないレコードのインスタンスが定数の配列を借用する形（2 つ目の表の `Tag`）では、正しく働いている修正案がなくなります。インスタンスの本体を型検査の時点で調べられないためです。手順 2 の `help` のとおりに `let` で束縛すれば通ります。
2. **修正案を付けない場合のメッセージと `help` を変えます**。コード `E1042`、kind `index_view_requires_ref`、位置は変えません。文言の例は次のとおりです。
   - メッセージ: `this index gives Tensor.View<i64>, which borrows its base; the base is not a local place`
   - `help`: `bind the base with 'let' first, as in 'let base = ...', and write 'ref base[...]'`

   `HH[i]` のように、一時値ではない基底にもこの文言が出ます。`HH[i]` も、`let base = HH` と `ref base[i]` に書き換えれば通ります。`certain` と `likely` の修正案を付ける場合の文言は今のままにします。
3. **回帰テストを足します**。
   - `tests/index_class.rs`（`suite_types`）: 「基底の形ごとの結果」の 2 つの表の基底について、`analyze` が返す `E1042` の `fixes` の数と `applicability`、`help` を調べます。`certain` の基底では、編集を当てたソースが `analyze` を通ることも確かめます。`[[make 3]] |> Array.map (\ts -> Tensor.count ts[0][[Slice.range 0 2]])` のように、ラムダの引数の要素を基底にする形も入れます。
   - `tests/fix.rs`（`suite_frontend`）: 再現プログラムの `Main.tz` と `Lib.tz` を 1 つのプロジェクトに置き、`tsuzuri fix` が `Lib.tz` だけを直すことを確かめます。`t[[Slice.range 0 2]][[Slice.range 0 1]]` が 2 つの修正で直ることも確かめます。
4. **文書を合わせます**。
   - `src/explain/codes/E1042.md` の `## Fixes` に、一時値の基底は `let` で束縛してから `ref` を付けることを足します。
   - `docs/language/07-diagnostics.md` の、修正案を持つ診断を挙げる段落（46 行）に、`E1042` の修正案と、それが付く基底の条件を足し、`node scripts/gen-docs.mjs` で `docs/language.md` を作り直します。
   - `tsuzuri-docs` の `docs/compiler/diagnostics.md:163` の「`certain` 修正案付き」に、基底が一時値のときは付かないことを足します。

[GC39](_completed/GC39-fix-certain-edits-punned-field-and-renamed-builtin.md) とは直す関数が違うので、どちらが先でもかまいません。GC39 と [GE07](GE07-fix-dry-run-repeats-ineffective-fix.md) も `docs/language/07-diagnostics.md` の 46 行を変えるので、後からマージするチケットで文を合わせます。[GD72](_completed/GD72-index-assignment-moves-or-misreads-exclusive-reference.md) は同じ `index_access_typed` の `wants_mut_window` の分岐を変えますが、このチケットの分岐とは重なりません。

## 受け入れ条件

- [ ] 再現プログラムの `tsuzuri check Main.tz` が、3 行 12 列の `E1042`（kind `index_view_requires_ref`）を 1 件だけ報告し、`fix (certain)` の行がなく、`help` が `let` での束縛を案内する。終了コードは 1 のまま。
- [ ] `Lib.tz` を足したプロジェクトの `tsuzuri fix .` が、`Lib.tz` の `to_string n` を `str n` に直し、`Main.tz` を変えず、`E1042` を標準エラー出力に出す。終了コードは、直せない型エラーが残る今の場合と同じ 0。
- [ ] 1 つ目の表の `E2008` の基底のすべてで、`E1042` に修正案が付かず、`tsuzuri fix .` が `E2008` にならない。
- [ ] 1 つ目の表の「適用され、実行できる」の基底のすべてで、修正案が `certain` のまま付き、`tsuzuri fix .` の後のプログラムが実行できる。`t[[Slice.range 0 2]][[Slice.range 0 1]]` は 2 つの修正で直る。
- [ ] 2 つ目の表で、`Win` と `Both` の修正案が `likely`、`Holder`・`Tag`・`HH[i]`・`HH[1 + 0]` は修正案なし、`HH[1]`・`OO.h[1]`・`HS[0][1]`・`i@[HH]` は `certain` になる。
- [ ] `let base = make 3` と `let rows = ref base[[Slice.range 0 2]]` のプログラムが、今と同じく `8` を出力する。
- [ ] `cargo nextest run --locked --test suite_types index_class` と `cargo nextest run --locked --test suite_types multi_index` が通る。`index_view_requires_ref_and_absorbs_ref` の `check_req_ref` の 7 つのプログラムは、修正案が `certain` のまま通る。
- [ ] `cargo nextest run --locked --test suite_frontend fix::` が通る。
- [ ] `node scripts/gen-docs.mjs --check` が通り、`tsuzuri-docs` で `node scripts/check-docs.mjs docs/compiler/diagnostics.md`（`TSUZURI_BIN` と `TSUZURI_REPO` を指定）が通る。

## 対象外

- 一時値の基底を受理すること。`ref (make 3)[[...]]` の `E1013` は A37 の規則どおりです。
- 窓や基底を作る式に、`ref` とは別の借用の誤りがあるプログラム。たとえば、関数のローカル変数 `t` の窓 `t[[Slice.range 0 2]]` を結果にする関数、`make 3 |> $[[Slice.range 0 2]]`、`(Tensor.view (make 3))[[Slice.all()]]` では、修正案を適用すると窓の寿命や別の一時値の `E1013` が現れ、今と同じく `E2008` になります。型エラーがあるあいだは借用の検査が実行されないので、修正案を出す時点では分かりません。
- キーが定数でないときに、定数の基底 `ref HH[i]` が `E1013` になること。このチケットは、受理する範囲を変えません。
- `W1001` と `E1040` の誤った `certain` の修正案（[GC39](_completed/GC39-fix-certain-edits-punned-field-and-renamed-builtin.md)）、一時値への `?[k]` の誤った拒否（[GB16](_completed/GB16-optional-index-of-temporary-rejected.md)）、`ref mut` の変数を通した添字代入の不具合（[GD72](_completed/GD72-index-assignment-moves-or-misreads-exclusive-reference.md)）。
- 適用してもエラーを消さない `E1021` の `maybe` の修正案の繰り返し（[GE07](GE07-fix-dry-run-repeats-ineffective-fix.md)）。
- `E2008` の原因になった修正案だけを捨てて続けること。G24 の D2 が却下した案です。
