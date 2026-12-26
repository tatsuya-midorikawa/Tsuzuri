# GD85: 括弧付きの長さを持つ型別名に、関数の `const` パラメーターや名前の積を渡すと、別名の長さパラメーターが引数に置き換わらず、正しい型が拒否されるか、別の長さの型として診断なしに受理される

| 項目 | 内容 |
| --- | --- |
| ID | GD85 |
| 分類 | 不具合（型検査。正しいプログラムの拒否と、長さの違う型の受理） |
| 優先度 | P2（主な症状は `Padded<M>` の拒否で、`Padded<(M + 0)>` と書けば避けられる。別の長さの型になるのは、残った名前と同じ名前の長さパラメーターや定数が使う側にあるときなどに限られ、領域外の読み書きは見つかっていない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW19](../_perfs/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 関連 | [A05](_completed/A05-type-aliases.md)（型別名）, [A45](_completed/A45-fixed-array-const-expr-length-and-byte-limit.md)（括弧付きの長さと、別名の長さパラメーターの置き換えを導入）, [A49](_completed/A49-const-generic-function-specialization.md)（関数の `const` パラメーターを導入）, [GD82](_completed/GD82-type-alias-length-constant-resolved-in-using-module.md)（同じ `TypeAliasExpansion` の別の欠陥）, [GD98](GD98-type-argument-product-factors-checked-as-lengths.md)（同じ積 `<(A * B)>` を `resolve_length` が因子ごとに検査する欠陥）, [GC33](GC33-type-level-constant-expressions-rejected.md)・[GD79](GD79-type-level-comparison-operand-sort.md)（型の中の定数式）, [PR94](../_perfs/PR94-exponential-parenthesized-type-arguments.md)（丸括弧で始まる型引数の構文解析）。どれも「対象外」を参照 |
| 親 | [PW19](../_perfs/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（`docs/language.md:1487`・`:1812`・`:4285`・`:4287` が定める動作に合わせる修正で、言語仕様は変えない） |
| 影響 | 右辺で長さパラメーターを括弧付きの式に書いた型別名（`type Padded<const N: i64> = [ubyte; (N + 4)]`、`type Money<const S: i64> = fix64<(S + 2)>`）に、関数の宣言済み `const` パラメーター（`Padded<M>`）か、名前だけの積（`Padded<(A * B)>`）を渡すプログラム |
| 主な影響ファイル | `src/const_type_expr.rs`（`substitute_alias_in_expr`）, `src/check.rs`（`TypeAliasExpansion::substitute`）, `tests/type_aliases.rs` |
| 再現 | 「現状」を参照 |

## 現状

再現の共通事項は次のとおりです。

- `tsuzuri` は `target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`、macOS arm64）です。プログラムごとに 1 つのディレクトリを作って `Main.tz` を置き、そこで `tsuzuri run Main.tz -O0` を実行しました。再現 1・再現 2 と 2 つの表のプログラムは、`-O3` と `--backend fast` でも同じ結果でした。
- `Debug.print` は標準エラー出力へ書きます。下の「出力」はその内容です。
- 原因は型検査にあります。再現 2 と V1 は、`tsuzuri check Main.tz` に `--target wasm32`・`--target wasm64` を付けても、診断を出さず終了コード 0 で終わりました。Linux と Windows では実行していません。

期待する動作の根拠は次の記述です。

- `docs/language.md:4285`: 「使用側では型引数の位置に長さ（整数リテラル、`i64` 定数、括弧付き定数整数式、外側の長さパラメーター）を書きます」
- `docs/language.md:1487`: 「宣言された定数パラメーターは、同じ関数のシグネチャ・局所型注釈内の固定長配列長 `[T; NAME]` や定数式 `[T; (NAME * 2)]` として使用できる」
- `docs/language.md:1812`: 「型別名は定義元の型と完全に同一のものとして扱われ」。`spec/rules/TYP.md:18` の TYP-012 も "A type alias MUST be interchangeable with its target type." と定めています。
- `docs/language.md:4287`: 「長さを書く位置の型名や型を書く位置の長さは `E1004`」

### 欠陥: 括弧付きの式の中の長さパラメーターが、2 種類の引数で置き換わらない

`TypeAliasExpansion::substitute`（`src/check.rs:11890-11950`）は、別名の右辺の長さパラメーターを引数に置き換えます。右辺の長さが名前だけなら（`[ubyte; N]`）、引数の `TypeExpr` をそのまま入れます（`:11910-11915`）。括弧付きの式なら（`[ubyte; (N + 4)]`）、`substitute_alias_in_expr`（`src/const_type_expr.rs:1266-1323`）を呼びます（`:11916-11918`）。

`substitute_alias_in_expr` が置き換える引数は、`TypeExprKind::Length`（`:1276-1279`）、`Named`（`:1280-1287`）、`ConstExpr`（`:1288-1291`）の 3 種類です。ほかの種類は `_ => {}`（`:1292`）に進み、`N` が式に残ります。長さとして正しい引数のうち、ここに進むのは次の 2 種類です。

- `TypeExprKind::Variable("#M")`: 関数の宣言済み `const` パラメーターです。`bind_scoped_const_params`（`src/const_type_expr.rs:1000-1072`）が、別名の展開の前に `Named("M")` をこの形に書き換えます（`:1005-1016`）。シグネチャ（`src/check.rs:7683`・`:7708`）、ローカルの型注釈（`src/polymorph.rs:4167`）、`::<...>` の型引数（`:3871`）で呼ばれます。
- `TypeExprKind::Tuple`: 名前だけの積 `<(A * B)>` です。型引数の構文解析（`src/parser.rs:4705-4710`）は、型として読める括弧を型として読むので、積がタプル型になります。`resolve_length`（`src/check.rs:11469-11481`）はこの形を積に戻しますが、`substitute_alias_in_expr` は戻しません。

残った `N` は、使う側の名前として `resolve_named_const_or_param_mode`（`src/const_type_expr.rs:909-996`）が解決します。結果は使う側の宣言で決まります。

- `N` がどこにもなければ、新しい暗黙の長さパラメーター `#N` になります（`:984-987`）。引数の `M` と結び付かないので、呼び出しは `E1003`、ローカルの型注釈は `E1015`（`src/polymorph.rs:4182-4191`）、別名とレコードの宣言は `E1024` になります。
- 使う側の関数や別名に `N` という長さパラメーターがあるか、使う側のモジュールに `N` という定数があれば、その値になります。`N` が残ったことを示す診断は出ません。

再現 1（正しいプログラムの拒否）:

```text
type Padded<const N: i64> = [ubyte; (N + 4)]

def f<const M: i64> :: Padded<M> -> i64
fn f x = x.length

let a12: [ubyte; 12] = FixedArray.init (\i -> i as ubyte)
Debug.print (f::<8> a12)
```

7:21 の `E1003`（`expected [i8u; (an undetermined type + 4)], found [i8u; 12]`）で、終了コードは 1 です。`Padded<8>` は `[ubyte; 12]` なので、期待する出力は `12` です。

再現 2（別の長さの型）:

```text
type Padded<const N: i64> = [ubyte; (N + 4)]
type Square<const N: i64> = Padded<(N * N)>

let x: Square<3> = FixedArray.init (\i -> i as ubyte)
Debug.print x.length
```

出力は `7`、終了コードは 0 です。`Square<3>` は `[ubyte; (3 * 3 + 4)]` なので、期待する出力は `13` です。`Padded` の `N` が残り、`Square` の `N` として 3 に置き換わっています。

ほかの形を次の表に示します。セルの中の `<br>` は改行です。V5 以外は、先頭に再現 1 の 1 行目（`Padded` の宣言）を付けて実行します。「期待する結果」は、別名を手で展開したプログラム（`Padded<M>` なら `[ubyte; (M + 4)]`）を `-O0` と `-O3` で実行した結果です（2 つは同じでした）。V14 と V15 は右辺が `[ubyte; N]` の別名に同じ引数を渡した結果で、診断のコードとメッセージを示します。

| 番号 | プログラム | 今の結果 | 期待する結果 |
| --- | --- | --- | --- |
| V1 | `def f<const M: i64, const N: i64> :: Padded<M> -> i64`<br>`fn f x = x.length`<br>`let a5: [ubyte; 5] = FixedArray.init (\i -> i as ubyte)`<br>`Debug.print (f::<8, 1> a5)` | `5` | `E1003`（`expected [i8u; 12], found [i8u; 5]`） |
| V2 | `def f<const M: i64, const N: i64> :: Padded<M> -> i64`<br>`fn f x = x.length`<br>`let a12: [ubyte; 12] = FixedArray.init (\i -> i as ubyte)`<br>`Debug.print (f::<8, 1> a12)` | `E1003`（`expected [i8u; 5], found [i8u; 12]`） | `12` |
| V3 | `type Cells<const R: i64, const C: i64> = [ubyte; (R * 10 + C)]`<br>`def f<const R: i64, const C: i64> :: Cells<C, R> -> i64`<br>`fn f x = x.length`<br>`Debug.print (f::<1, 2> (FixedArray.init (\i -> i as ubyte)))` | `12` | `21` |
| V4 | `type Same<const N: i64> = [ubyte; (N)]`<br>`def f<const M: i64> :: Same<M> -> i64`<br>`fn f x = x.length`<br>`let a5: [ubyte; 5] = FixedArray.init (\i -> i as ubyte)`<br>`Debug.print (f::<8> a5)` | `5` | `E1003`（`expected [i8u; 8], found [i8u; 5]`） |
| V5 | `Lib.tz` に再現 1 の 1 行目を書き、`Main.tz` に次を書く:<br>`const N: i64 = 1`<br>`def f<const M: i64> :: Lib.Padded<M> -> i64`<br>`fn f x = x.length`<br>`Debug.print (f::<8> (FixedArray.init (\i -> i as ubyte)))` | `5` | `12` |
| V6 | `def f<const M: i64> :: unit -> i64`<br>`fn f _ = { let x: Padded<M> = FixedArray.init (\i -> i as ubyte); x.length }`<br>`Debug.print (f::<8> ())` | `E1015` | `12` |
| V7 | `type Outer<const K: i64> = Padded<K>`<br>`def f<const M: i64> :: unit -> Outer<M>`<br>`fn f _ = FixedArray.init (\i -> i as ubyte)`<br>`let x: [ubyte; 12] = f::<8> ()`<br>`Debug.print x.length` | `E1003` | `12` |
| V8 | `type Money<const S: i64> = fix64<(S + 2)>`<br>`def f<const M: i64> :: Money<M> -> Money<M>`<br>`fn f x = x`<br>`let price: fix64<4> = 1.25`<br>`Debug.print (f::<2> price)` | `E1003`（`expected fix64<(an undetermined type + 2)>, found fix64<4>`） | `1.2500` |
| V9 | `const A: i64 = 2`<br>`const B: i64 = 3`<br>`let x: Padded<(A * B)> = FixedArray.init (\i -> i as ubyte)`<br>`Debug.print x.length` | `E1015` | `10` |
| V10 | `def f :: [ubyte; N] -> [ubyte; K] -> Padded<(N * K)> -> i64`<br>`fn f _ _ x = x.length`<br>`let a2: [ubyte; 2] = [0, 0]`<br>`let a4: [ubyte; 4] = [0, 0, 0, 0]`<br>`Debug.print (f a2 a4 (FixedArray.init (\i -> i as ubyte)))` | `6` | `12` |
| V11 | `def f<const M: i64, const K: i64> :: Padded<(M * K)> -> i64`<br>`fn f x = x.length`<br>`let a12: [ubyte; 12] = FixedArray.init (\i -> i as ubyte)`<br>`Debug.print (f::<2, 4> a12)` | `E1003` | `12` |
| V12 | `type Area<const W: i64, const H: i64> = Padded<(W * H)>`<br>`let x: Area<2, 4> = FixedArray.init (\i -> i as ubyte)`<br>`Debug.print x.length` | `E1024`（`length 'N' is not declared by type alias 'Area'`） | `12` |
| V13 | `record Page<const W: i64, const H: i64> { cells: Padded<(W * H)> }`<br>`let x: Page<2, 4> = Page { cells: FixedArray.init (\i -> i as ubyte) }`<br>`Debug.print x.cells.length` | `E1024`（`length 'N' is not declared by record 'Page'`） | `12` |
| V14 | `def f<const N: i64> :: Padded<[i64]> -> i64`<br>`fn f x = x.length`<br>`Debug.print (f::<8> (FixedArray.init (\i -> i as ubyte)))` | `12` | `E1004`（`expected a length, such as '3', …`） |
| V15 | `def f<const B: bool> :: Padded<B> -> i64`<br>`fn f x = x.length`<br>`let a12: [ubyte; 12] = FixedArray.init (\i -> i as ubyte)`<br>`Debug.print (f::<true> a12)` | `E1003` | `E1005`（`const parameter 'B' has type 'bool', expected 'i64'`） |

V14 は、長さでない引数（型）が同じ `_ => {}` で無視される形です。V15 は `#?B`（`bool` のパラメーター）で、正しくないプログラムですが、診断が原因を示しません。

長さの取り違えによる領域外の読み書きは見つかっていません。関数は残った名前の長さで特殊化され、境界検査も同じ長さで生成されます。V1 の本体を `x[11]` にしたプログラム（戻り値の型は `ubyte`）は、`-O0` と `-O3` で `index out of bounds` のトラップになりました。

次の形では起きません。どれも今のコンパイラが受理するプログラムで、修正の後も同じ値を出力する必要があります。V の表と同じく、先頭に再現 1 の 1 行目を付けて実行しました。

| 番号 | プログラム | 出力 |
| --- | --- | --- |
| C1 | `type Plain<const N: i64> = [ubyte; N]`<br>`def f<const M: i64> :: Plain<M> -> i64`<br>`fn f x = x.length`<br>`Debug.print (f::<12> (FixedArray.init (\i -> i as ubyte)))` | `12` |
| C2 | `def f<const M: i64> :: Padded<(M + 0)> -> i64`<br>`fn f x = x.length`<br>`Debug.print (f::<8> (FixedArray.init (\i -> i as ubyte)))` | `12` |
| C3 | `record Wrap<const N: i64> { cells: [ubyte; (N + 4)] }`<br>`def f<const M: i64> :: Wrap<M> -> i64`<br>`fn f w = w.cells.length`<br>`Debug.print (f::<8> (Wrap { cells: FixedArray.init (\i -> i as ubyte) }))` | `12` |
| C4 | `def f<const N: i64> :: Padded<(N * 2)> -> i64`<br>`fn f x = x.length`<br>`Debug.print (f::<4> (FixedArray.init (\i -> i as ubyte)))` | `12` |
| C5 | `type Cells<const R: i64, const C: i64> = [ubyte; (R * 10 + C)]`<br>`def f :: [ubyte; R] -> [ubyte; C] -> Cells<C, R> -> i64`<br>`fn f _ _ x = x.length`<br>`let a1: [ubyte; 1] = [0]`<br>`let a2: [ubyte; 2] = [0, 0]`<br>`Debug.print (f a1 a2 (FixedArray.init (\i -> i as ubyte)))` | `21` |
| C6 | `const A: i64 = 2`<br>`const B: i64 = 3`<br>`let x: Padded<(A * (B + 1))> = FixedArray.init (\i -> i as ubyte)`<br>`Debug.print x.length` | `12` |
| C7 | `const A: i64 = 2`<br>`const B: i64 = 3`<br>`type Plain<const N: i64> = [ubyte; N]`<br>`let x: Plain<(A * (B * A))> = FixedArray.init (\i -> i as ubyte)`<br>`Debug.print x.length` | `12` |
| C8 | `const NEG2: i64 = 0 - 2`<br>`const NEG3: i64 = 0 - 3`<br>`let x: Padded<(NEG2 * NEG3 + 0)> = FixedArray.init (\i -> i as ubyte)`<br>`Debug.print x.length` | `10` |

ほかに、整数リテラル（`Padded<8>`）と、関数の `const` パラメーターが別名のパラメーターと同じ名前の形（`def f<const N: i64> :: Padded<N>`）も `12` を出力しました。後者は、残った `N` が同じ名前の正しいパラメーターを指すためです。

別名の長さパラメーターと同じ名前の定数を、別名と同じモジュールに書くと、別名の宣言が `E1024` になります（`docs/architecture.md:1474` が定める解決順のとおりです）。このため、定数の値に変わる形は V5 のように別名と使用箇所のモジュールが違うときに限られます。

### 形式モデルでの反例

`N` を持つ別名に `const` パラメーター `M` を渡し、`f::<8, 1>`（`M = 8`、`N = 1`）で呼ぶと、実装の置き換えでは長さが 5、仕様の置き換えでは 12 になります。Lean 4 の定理は次のとおりです。

```text
theorem cex_alias_param_capture :
    evalL fParams noConsts (implSubstAlias "N" (.paramVar "M") paddedBody) = some 5
    ∧ evalL fParams noConsts (specSubstAlias "N" (.paramVar "M") paddedBody) = some 12
```

F* の補題は、`N` がない場合に長さが決まらないことも述べています。

```text
let cex_alias_param_capture () : Lemma
  (eval_l f_params no_consts (impl_subst_alias 0 (AParamVar 1) padded_body) == Some 5
   /\ eval_l f_params no_consts (spec_subst_alias 0 (AParamVar 1) padded_body) == Some 12
   /\ eval_l f_params_only_m no_consts (impl_subst_alias 0 (AParamVar 1) padded_body) == None
   /\ eval_l f_params_only_m no_consts (spec_subst_alias 0 (AParamVar 1) padded_body) == Some 12)
```

引数が `Length`・`Named`・`ConstExpr` のときは、名前・整数・加算からなるすべての式で実装の置き換えが仕様と一致することを、両方のモデルで証明しました（`alias_subst_agrees_without_paramVar`、`alias_subst_agrees`）。積（`TypeExprKind::Tuple`）の引数はモデルに含まれておらず、コンパイラの実行だけで確かめました。

## 進め方

1. **`substitute_alias_in_expr`（`src/const_type_expr.rs:1266-1323`）で、残りの引数も置き換えます**。引数の `TypeExpr` を `Expr` に変換する関数を足し、名前が別名のパラメーターに一致したらその結果を `*expr` に入れて `return` します。変換は次のとおりです。

   | 引数の `TypeExprKind` | 作る式 |
   | --- | --- |
   | `Length`・`Named`・`ConstExpr` | 今と同じ |
   | `Variable(name)`（`name` が `#` で始まる） | `ExprKind::Name`。`text` は `#M`・`#?B` のまま、`span` は引数の `span`、`provenance` は置き換える名前のもの |
   | `Tuple(factors)`（因子が 2 つ以上） | 各因子を同じ関数で変換し、左から `ExprKind::Binary(BinaryOp::Multiply, ..)` でつないだ式。`span` は引数の `span`、`depth` は子の最大値 + 1 |
   | そのほか | `E1004` |

   - `#M` を持つ `ExprKind::Name` は、`bind_scoped_const_params` が `ConstExpr` の中に作る形（`:1018-1034`）と同じです。`resolve_named_const_or_param_mode` がパラメーターとして解決し（`:927-936`）、`#?B` には V15 の `E1005` を出します（`:917-926`）。
   - 因子が `Tuple` のこともある（`<(A * (B * A))>`）ので、変換を再帰にします。
   - 因子の変換に `resolve_length` を使いません。因子を 1 つずつ長さとして検査するので、負の定数どうしの積が拒否されます（[GD98](GD98-type-argument-product-factors-checked-as-lengths.md) の欠陥）。
   - 置き換えた式の中へは進みません。V10 と再現 2 では、入れた積に別名のパラメーターと同じ名前の `N` があります。続けて走査すると、置き換えが終わらなくなります。
2. **長さでない引数を `E1004` にします**。`substitute_alias_in_expr` の戻り値を `Result<(), Diagnostic>` に変え、呼び出し元の `src/check.rs:11917` で `?` を付けます。診断は `resolve_length` の最後の腕（`src/check.rs:11482-11488`）と同じ `DiagnosticKind::ExpectedLength` とメッセージにし、位置は引数の `span` にします。引数の種類で分ける `match` に `_ => {}` を残すと、別名のパラメーターがまた式に残るので、残しません。式の種類で分ける 2 つ目の `match` の `_ => {}`（`:1321`）は変えません。そこに進む式は、名前・整数・真偽値を除いて `resolve_expr_in_type_mode` が拒否します（`:874-878`）。
3. **積を入れたときのノード数を、別名の展開の上限に数えます**。右辺が `[ubyte; N]` の別名では、積の因子を `substitute` が 1 つずつ数え（`self.nodes`、`src/check.rs:11896-11903`）、4,096 を超えると `E1017`（`TypeAliasExpansionLimit`）にします（`docs/language.md:1814`）。式に入れた積は `substitute` が数えないので、何もしないと `type A1<const N: i64> = Padded<(N * N)>`、`type A2<const N: i64> = A1<(N * N)>` と重ねるたびに式の大きさが倍になります。作った式のノード数を `self.nodes` に加え、同じ上限で `E1017` にします。右辺が `[ubyte; N]` の別名では、`(N * N)` を 10 段重ねると今も `E1017` になります。`ConstExpr` の引数の数え方は変えません（「対象外」を参照）。
4. **回帰テストを `tests/type_aliases.rs`（`suite_types` の `type_aliases` モジュール）に足します**。`generic_aliases_substitute_types_without_capturing_names`（`:86`）の隣に置き、`tsuzuri::analyze_current` と、V5 では `tsuzuri::analyze_modules_current` を使います（このファイルの `analyze` は 2026 の規約で読みます）。
   - 再現 1・再現 2 と、V の表で期待する結果が値の行は、別名を手で展開したプログラムと `llvm::emit_target` の結果が一致することを、`wasm` が `false` と `true` の両方で確かめます（`non_generic_aliases_are_transparent` の `:44-52` と同じ方法です）。`Padded` の宣言の行は両方のプログラムに残します。
   - V1・V4・V14・V15 は、コードとメッセージが表のとおりになることを確かめます。V3・V5・V10 には、今の結果の長さ（12・5・6）の配列を渡すと `E1003` になるテストを足します。
   - C3 を除く C1〜C8 は、同じ方法で手で展開したプログラムと比べます（`-O0` のネイティブの IR が一致することは、今のコンパイラの `build --emit llvm` で確かめました）。C3 はレコードなので、受理されることだけを確かめます。C4 と C5 は、引数に別名のパラメーターと同じ名前があるときに置き換えが 1 回だけであることを確かめるプログラムです。
   - 手順 3 のテストとして、`Padded` の上に `(N * N)` を渡す別名を 16 段重ねたプログラムが `E1017`（`type alias expansion exceeds the compiler limit`）になることを確かめます。
5. **文書は変えません**。`docs/language.md` の 4 つの記述（「現状」の冒頭）と、`tsuzuri-docs` の `docs/types/generics.md`・`docs/types/overview.md` の説明は、修正後の動作と一致します。プルリクエストの説明にその旨を書きます。

## 受け入れ条件

- [x] 再現 1 が `tsuzuri run Main.tz -O0` と `-O3` で `12` を、再現 2 が `13` を標準エラー出力へ書き、終了コード 0 で終わります。
- [x] V1〜V15 が、`tsuzuri run Main.tz -O0` と `-O3` で「期待する結果」の列のとおりになります（`tests/type_aliases.rs` で手展開プログラムとのネイティブ／WASM LLVM IR 一致と診断コード・メッセージを確認済み）。
- [x] C1〜C8 が、`tsuzuri run Main.tz -O0` と `-O3` で表の値を出力します（`tests/type_aliases.rs` で C1・C2・C4〜C8 のネイティブ／WASM LLVM IR 一致と C3 の受理を確認済み）。
- [x] `Padded` の上に `(N * N)` を渡す別名を 16 段重ねたプログラムが、`tsuzuri check Main.tz` で `E1017`（`type alias expansion exceeds the compiler limit`）になります（`tests/type_aliases.rs` で確認済み）。
- [x] `tests/type_aliases.rs` に「進め方」4 のテストがあり、`cargo nextest run --locked --test suite_types type_aliases` が通ります。
- [x] 既存の長さとスケールのテスト `cargo nextest run --locked --test suite_stdlib fixed_arrays` と `cargo nextest run --locked --test suite_numeric fixed_point` が、期待値を変えずに通ります。
- [ ] `cargo nextest run --locked --workspace` と `node scripts/check-pr-ready.mjs` が通ります（統合ブランチでの T2 検証で実行）。

## 対象外

- 別名の右辺に書いた定数名（`type Row = [i64; LEN]`）が使う側のモジュールで解決される欠陥は、[GD82](_completed/GD82-type-alias-length-constant-resolved-in-using-module.md) で扱います。GD82 は右辺の定数を引数の置き換えの前に値へ変えるので、どちらを先に直してもかまいません。
- 右辺が `[ubyte; N]` の別名に積を渡したとき、因子を 1 つずつ長さとして検査する欠陥（`Plain<(NEG2 * NEG3)>` の `E1005`）は、[GD98](GD98-type-argument-product-factors-checked-as-lengths.md) が `resolve_length` の `Tuple` の腕で直します。このチケットは積を式に変換するので、`resolve_length` のその腕を変えません。どちらを先に直してもかまいません。
- 型の中の定数式そのものの欠陥は、[GC33](GC33-type-level-constant-expressions-rejected.md)（選ばれない分岐と `&&`・`||` の右辺のトラップ、式の中の修飾した定数名、長さの式と具体的な長さの単一化の順序）と [GD79](GD79-type-level-comparison-operand-sort.md)（比較の左辺の誤りが `E1003` に変わること）で扱います。GC33 の A は、決まらない長さの式を引数の後で調べ直しますが、再現 1 に残った `N` はどの引数からも決まらないので、このチケットの欠陥は直りません。
- [PR94](../_perfs/PR94-exponential-parenthesized-type-arguments.md) は、`src/parser.rs:4705-4710` の 2 回の読み取りを 1 回にします。積がタプル型になる動作は変えないので、どちらを先に直してもかまいません。
- `ConstExpr` として読まれる式（`(N + N)` など）を渡す別名を重ねると、今のコンパイラでも式の大きさが段ごとに倍になります。18 段のプログラムは、17〜25 秒の CPU 時間の後に `E1017` になりました。この検査時間は、このチケットでは変えません。
- 引数が型名のとき（`Padded<string>`）の `E1004` は、引数ではなく別名の右辺の `N` を指します。コードとメッセージは正しいので、このチケットでは変えません。

## 実装と検証（2026-12-26）

### 実装した内容

- `src/const_type_expr.rs`: `type_expr_to_length_expr` と `bump_alias_nodes` を追加し、`substitute_alias_in_expr` の戻り値を `Result<(), Diagnostic>`（引数 `nodes: &mut usize` 付き）へ変更しました。`TypeExprKind::Variable`（`#` 始まり）を `ExprKind::Name` に、`TypeExprKind::Tuple`（2 要素以上）を再帰的に `ExprKind::Binary(BinaryOp::Multiply, ..)` に変換し、長さ以外の引数は `E1004`（`DiagnosticKind::ExpectedLength`）で拒否します。置換結果には再進入せず、`Tuple` 変換で生成するノード数を `nodes` に加算して `MAX_ALIAS_EXPANSION_NODES`（4096）超過時に `E1017` を返します。
- `src/check.rs`: `MAX_ALIAS_EXPANSION_NODES = 4096` 定数を導入し、`TypeAliasExpansion::substitute` 内の 2 か所の `substitute_alias_in_expr` 呼び出し（`ConstExpr` と `Refined` 述語）に `&mut self.nodes` を渡して `?` で伝搬します。
- `tests/type_aliases.rs`: `gd85_parenthesized_alias_length_substitutes_const_params_and_products` を追加し、再現 1・再現 2・V2・V3・V5〜V13・C1・C2・C4〜C8 の手展開プログラムとのネイティブ／WASM LLVM IR 一致、C3 の受理、V1・V4・V14・V15 および V3・V5・V10 の旧長拒否、16 段積別名展開の `E1017` を検証しました。

### 検証コマンドと結果

- `cargo fmt --all` → 成功
- `node scripts/slot.mjs -- cargo clippy --locked --workspace --all-targets -- -D warnings` → 成功
- `cargo nextest run --locked --profile ci --color never --show-progress=none --status-level=fail --final-status-level=fail --failure-output=immediate-final --test suite_types -E "test(type_aliases)"` → 10 passed, 0 failed
- `cargo nextest run --locked --profile ci --color never --show-progress=none --status-level=fail --final-status-level=fail --failure-output=immediate-final --test suite_stdlib -E "test(fixed_arrays)"` → 23 passed, 0 failed
- `cargo nextest run --locked --profile ci --color never --show-progress=none --status-level=fail --final-status-level=fail --failure-output=immediate-final --test suite_numeric -E "test(fixed_point)"` → 5 passed, 0 failed
- `target/debug/tsuzuri run r1/Main.tz -O0` / `-O3` → ともに `12`（終了コード 0）
- `target/debug/tsuzuri run r2/Main.tz -O0` / `-O3` → ともに `13`（終了コード 0）
- 未実行: `--workspace` 全件テストと `node scripts/check-pr-ready.mjs`（PW19 統合ブランチで実行予定）。

### チケットから外れた判断

- `src/check.rs` の `Refined` 述語の `substitute_alias_in_expr` 呼び出しにも同じ `&mut self.nodes` と `?` 伝搬を適用しました。

### 更新した文書と `tsuzuri-docs` 同期

- 言語仕様および `tsuzuri-docs`（`docs/types/generics.md`・`docs/types/overview.md`）の変更は不要です。

### 変更したファイル

- `src/const_type_expr.rs`
- `src/check.rs`
- `tests/type_aliases.rs`
- `_features/_completed/GD85-type-alias-parenthesized-length-parameter-substitution.md`
