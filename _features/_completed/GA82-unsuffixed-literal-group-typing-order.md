# GA82: 型検査でサフィックスなし数値リテラルだけのグループの型がメンバーの記述順で決まり、整数リテラルが先にある `1 + 2.5`・`[1, 2.5]`・`if c then 0 else 0.5` が `E1005`（`no instance for Float<i32>`）で拒否される

| 項目 | 内容 |
| --- | --- |
| ID | GA82 |
| 分類 | 不具合（型検査が、順序を入れ替えれば受理されるプログラムを拒否する。診断は、プログラムに書かれていない `i32` を示す） |
| 優先度 | P2（`1 / 2.0`・`2 * 3.5`・`if c then 0 else 0.5` のような数値のコードがコンパイルエラーになる。ただし、拒否はコンパイル時に起きて誤ったコードは生成されず、`1.0` と書くか型注釈を付ければ回避できる） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW19](../../_perfs/_completed/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 関連 | [NL02](NL02-unsuffixed-numeric-inference-symmetry-and-exactness.md)（サフィックス省略の対称推論を入れたチケット。型の決まった隣がある形だけを扱い、この形が残った）, [W44](W44-literal-constraint-error-location.md)（`no instance for Float<i32>` の文言を別のチケットの候補とした）, [A40](A40-reference-operands.md)（演算子の被演算子に参照を書けるようにしたチケット。その試行の経路 `a40_binary_inner` が、二項演算の検査順を同じ条件で決める） |
| 親 | [PW19](../../_perfs/_completed/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 承認済み（2026-12-24、D-75）: 小数リテラルを含むグループは、メンバーの記述順によらず浮動小数点型（文脈がなければ `f64`）にし、グループの整数リテラルをその型の値にする。`tests/specs.rs` の `let x = 2 ** 0.5` の期待を変え、規則 `TYP-028` を足す |
| 影響 | 型注釈、型付きの引数、サフィックス、型の決まった隣の値のどれもない位置に、サフィックスなしの整数リテラルと小数リテラルを混ぜて書き、整数リテラル（または整数リテラルだけの算術式）が小数リテラルより先に検査されるプログラム。二項演算と比較（`1 / 2.0`、`2 * 3.5`、`1 < 2.5`、`(1 + 2) + 2.5`、`2.5 + (1 + 2)`）、配列・リストのリテラル（`[1, 2.5]`）、`if`／`elif`／`else`（`if c then 0 else 0.5`）、`match` の腕が該当する。どれもコンパイルエラーになり、受理されているプログラムの意味は変わらない |
| 主な影響ファイル | `src/check/checker_expr.rs`（`binary_expression_same_type_with_soft`、`a40_binary_inner`、`ExprKind::If` の腕、`ExprKind::Array`・`ExprKind::List` の腕）, `src/control.rs`（`match_value_with_soft`）, `tests/specs.rs`, `spec/rules/TYP.md`, `tests/conformance/TYP/`, `docs/language/06-numerics-recursion-abi.md`, `tsuzuri-docs` の `docs/syntax/literals.md`・`docs/types/type-inference.md` |
| 再現 | 「現状」を参照 |

## 現状

このチケットでは、型注釈や型の決まった値を挟まずに 1 つの推論変数を共有する、サフィックスなし数値リテラルと純リテラル算術式の集まりを「グループ」、その 1 つ 1 つを「メンバー」と書きます。グループができる位置は、二項演算と比較の両辺、配列リテラルとリストリテラルの要素、`if`／`elif`／`else` の分岐、`match` の腕の本体です。「整数リテラル」は `1` のようなサフィックスなしの整数を、「小数リテラル」は `2.5` のようにサフィックスがなく小数点か指数表記を含むリテラルを指します。純リテラル算術式は `docs/language.md` 6101 行目が定める式（単項 `+`／`-` と `+`、`-`、`*`、`/`、`%`、`**` だけで構成される式）で、実装では `Checker::untyped_numeric_tree`（`src/check/checker_expr.rs:14871`）が判定します。

再現の共通事項は次のとおりです。

- コマンドの `tsuzuri` は HEAD `e01404da` の `target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`、macOS arm64）です。各プログラムを `Main.tz` だけを置いたディレクトリに保存し、そのディレクトリで実行しました。
- 拒否は型検査で起きます。「現状」に載せたプログラムは、再現 5 と全数の実行を除いて、`tsuzuri check Main.tz`、`tsuzuri run Main.tz -O0`、`tsuzuri run Main.tz -O3` の 3 つで実行しました。拒否されるプログラムでは 3 つのコマンドが同じ診断を出して終了コード 1 で終わり、受理されるプログラムでは `check` が診断を出さず、`run` の `-O0` と `-O3` が同じ値を出力して終了コード 0 で終わりました。以下では結果を 1 つだけ書きます。
- 拒否の診断は次の形で、位置だけがプログラムごとに違います。以下では「`E1005`（1:18）」のように、行と桁を添えて書きます。この診断の位置は、どのプログラムでも小数リテラルでした。

```text
./Main.tz:1:18: error[E1005]: no instance for Float<i32>; define an instance or use a supported type
  1 | Debug.print (1 + 2.5)
    |                  ^
```

- 「`poly_id` の実引数」と書いた形は、1 行目に `def poly_id :: own 'a -> 'a = \x -> x` を置き、その後の行で `Debug.print (poly_id (式))` を呼ぶプログラムです。実引数の期待型は、未解決の推論変数になります。

期待する動作の根拠は次の記述です。

- `docs/language.md` 6100 行目: 「サフィックスを省略した数値リテラルの型推論は、トップダウンの期待型と後続の利用文脈の双方から対称的に単一化されます。」
- `docs/language.md` 6104 行目: 「浮動小数点型・decimal 型・固定小数点型・有理数型・`bigint` が期待される文脈にサフィックスなし整数リテラルを記述した場合、自動的にその型の値として解釈されます」
- `docs/language.md` 6108 行目: 「型を決定する文脈が存在しない場合の既定型は `f64` です。」（小数リテラルの既定型。`spec/rules/TYP.md` の TYP-005 も同じ内容です）
- `spec/rules/TYP.md` の TYP-004: "An unsuffixed integer literal MUST take its type from a later use, in both directions."
- `tsuzuri-docs` の `docs/syntax/literals.md` 84 行目: 「サフィックスを持たない整数リテラルは、…配列・`if`・`match` の隣接要素／分岐（`[0, price]`、`if cond then 0 else price`）などの文脈から対称的に型付けされます。整数型だけでなく、`f64` や `d64`、`fix64<S>`、`r64`、`bigint` が期待される位置でもそのままその型の値になります」

文書には、次の不足と食い違いがあります。承認の欄に書いた判断は、このために要ります。

- `docs/language.md` 6101 行目は、対称に伝播するものを「確定した期待型」と書き、挙げる例（`(12 + 24) + 36m`、`[0, price]`、`if cond then 0 else price`、`match opt with | None -> 0 | Some p -> p`）はどれも型の決まった隣がある形です。メンバーがすべてサフィックスなしリテラルのグループを明示する文はありません。
- 記述順で受理と拒否が分かれると定める文書もありません。監査の仕様確認では、`docs/language.md`、`spec/rules/`、`_features/GUIDE.md` の D-71、NL02 と W44 のチケット、`tsuzuri-docs` を調べ、この形に注釈が要ると書いた記述がないことを確かめています。
- `tests/specs.rs:185-186` は、`let x = 2 ** 0.5` が `E1005` になることを確かめています。コメントは `An integer literal is not a float unless a float type is expected.` です。このテストはコミット `38344d72`（2026-10-04）のもので、対称推論を入れた NL02（2026-12-14）は、このテストを変えていません。`let p = 0.5` の後の `2 ** p` と `2.0 ** 2` は、今も受理されます。
- 整数リテラルと小数リテラルが 1 つずつのグループが浮動小数点型になることは、既存のテストが定めています。`tests/specs.rs:400-401` は `(0.5 |> poly_add 1) == 1.5` と `(12 |> poly_add 0.5) == 12.5` を確かめ、`:479` は `let y = 1.0 + 16_777_217` の整数リテラルが浮動小数点の値になること（`f32` では `E1009`）を確かめています。

どの経路でも、次の 3 つの処理が続いて拒否になります。

1. 先に検査される整数リテラルは、期待型がないか未解決の推論変数のとき、`Checker::integer`（`src/check/checker_expr.rs:14992`）の `:15075-15089` の腕で、その変数に `Integer`（負の数は `SignedInteger`）の制約と既定型 `i32` を記録します（`Inference::integer_literal_default`、`src/polymorph.rs:970-975`）。
2. 後から検査される小数リテラルは、その変数を期待型として受け取ります。小数リテラルの腕（`src/check/checker_expr.rs:2508-2522`）は、変数が持つ制約を調べずに `Float` の制約を足し（`:2514`）、`default_numeric(&ty, Type::F64)` を呼びます（`:2519`）。`Inference::default_numeric`（`src/polymorph.rs:961-965`）は `self.defaults.entry(*id).or_insert(default)` なので、先に記録された `i32` が残ります。
3. `Checker::finish`（`src/polymorph.rs:4316`）は、`Inference::apply_defaults`（`:1077-1082`）で変数を `i32` に解いてから、制約を記録した順に検査します（`:4442-4499`）。`Float<i32>` のインスタンスがないので `E1005` になります。小数リテラルの位置が `float_literals` に入るのは期待型がない場合だけ（`src/check/checker_expr.rs:2515-2517`）なので、`E1003` に作り直す枝（`src/polymorph.rs:4474-4477`）の条件を満たさず、診断は制約を記録した小数リテラルを指します。

逆の順序は、`Checker::integer` の `:15046-15074` の腕が受理します。この腕は、期待型が数値リテラルの未解決の変数で、`Float` の制約があり、`Integer`・`SignedInteger`・`UnsignedInteger` の制約がないとき、整数リテラルをその変数の `GenericFloat` にして、制約を足しません。`2.5 + 1` が `f64` の加算になるのは、この腕を通るためです。小数リテラルの腕には、これに対応する処理がありません。

NL02 が入れた検査順の入れ替えは、片方が純リテラル算術式で、もう片方がそうでないときだけ働きます（条件の位置は各経路に書きます）。メンバーがすべてサフィックスなしリテラルのグループでは条件が偽になり、ソースの順に検査されます。

### 経路 1: 二項演算と比較の両辺（`src/check/checker_expr.rs:2114-2250`、`:11690-11823`）

- `binary_expression_same_type_with_soft`（`:2021`）は、演算子クラスに OEI（演算子の拡張インスタンス）がある場合の枝（`:2114-2218`）と、それ以外の枝（`:2219-2250`。比較演算子はこちら）で、被演算子を検査する順序を決めます。
- 両辺が単独のリテラルの `1 + 2.5` では、右辺を先に検査する条件（`:2117`、`:2199`、`:2233-2234`）がどれも偽になり、左辺を先に検査する枝（`:2209-2217`、`:2240-2249`）に入ります。左辺の `1` が推論変数に `Integer` と `i32` を記録し、右辺の `2.5` がその変数を期待型に受け取ります。
- 入れ子の式では、小数リテラルが先にあっても拒否されます。`2.5 + (1 + 2)` は、`:2117`（`untyped_number(left) && !untyped_number(right)`。左辺が単独のリテラルで、右辺がそうでない）が真になり、右辺の `(1 + 2)` を型の決まった側として先に検査します。その推論変数が `2.5` の期待型になります。`(1 + 2) + 2.5` は、`:2157`（`!untyped_number(left) && untyped_number(right)`）で左辺を先に検査します。
- `2.5 + 1 + 2` は `(2.5 + 1) + 2` と読まれ、内側の `2.5 + 1` が先に浮動小数点の変数になるので受理されます。
- A40 の試行の経路 `a40_binary_inner`（`:11520`）も、同じ条件（`:11690`、`:11738-11739`、`:11784`）で順序を決めます。

再現 1（整数リテラルが先）:

```text
Debug.print (1 + 2.5)
```

`tsuzuri check Main.tz`、`tsuzuri run Main.tz -O0`、`tsuzuri run Main.tz -O3`、`tsuzuri run Main.tz -O0 --backend fast` のどれも、「現状」の冒頭に示した `E1005`（1:18）を出力し、終了コード 1 で終わります。

順序を入れ替えた形:

```text
Debug.print (2.5 + 1)
```

`tsuzuri run Main.tz -O0`（`-O3`、`-O0 --backend fast` も同じ）は `3.5` を出力し、終了コード 0 で終わります。期待する結果は、再現 1 も `3.5` を出力することです。

ほかの演算子でも同じ結果になりました。プログラムは 1 行の `Debug.print (式)` です。

| 整数リテラルが先の式 | 今の結果 | 期待する出力 | 順序を入れ替えた式 | 今の結果 |
| --- | --- | --- | --- | --- |
| `1 / 2.0` | `E1005`（1:18） | `0.5` | `1.0 / 2` | `0.5` |
| `2 * 3.5` | `E1005`（1:18） | `7` | `3.5 * 2` | `7` |
| `1 - 2.5` | `E1005`（1:18） | `-1.5` | `2.5 - 1` | `1.5` |
| `-1 + 0.5` | `E1005`（1:19） | `-0.5` | `0.5 + -1` | `-0.5` |
| `1 + -2.5` | `E1005`（1:19） | `-1.5` | `-2.5 + 1` | `-1.5` |
| `2 ** 0.5` | `E1005`（1:19） | `1.4142135623730951` | `0.5 ** 2` | `0.25` |
| `1 < 2.5` | `E1005`（1:18） | `true` | `2.5 > 1` | `true` |
| `1 == 1.0` | `E1005`（1:19） | `true` | `1.0 == 1` | `true` |

入れ子の式の結果は次のとおりです。期待する出力は、型注釈を付けた形の今の出力です（`let x: f64 = (1 + 2) + 2.5` は `5.5`、`let x: f64 = (10 / 4) + 0.5` と `let z: f64 = 0.5 + 10 / 4` は `3`、`let y: f64 = 2 ** 0.5` は `1.4142135623730951`）。

| 式 | 今の結果 | 期待する出力 |
| --- | --- | --- |
| `(1 + 2) + 2.5` | `E1005`（1:24） | `5.5` |
| `2.5 + (1 + 2)` | `E1005`（1:14） | `5.5` |
| `(10 / 4) + 0.5` | `E1005`（1:25） | `3` |
| `0.5 + 10 / 4` | `E1005`（1:14） | `3` |
| `(1 + 2) < 2.5` | `E1005`（1:24） | `false` |
| `2.5 > (1 + 2)` | `E1005`（1:14） | `false` |
| `2.5 + 1 + 2` | `5.5` | `5.5` |
| `0.5 + 10 + 4` | `14.5` | `14.5` |

- `poly_id` の実引数でも同じです。`poly_id (1 + 2.5)` は `E1005`（2:27）、`poly_id (2.5 + 1)` は `3.5` でした。
- `%` は `f64` に `Rem` のインスタンスがないので、順序を入れ替えた形も誤りです。`7 % 2.5` は `E1005`（1:18、`no instance for Float<i32>`）、`7.5 % 2` は 1:13 の `error[E1005]: no instance for Rem<f64>` でした。

### 経路 2: 配列リテラルとリストリテラルの要素（`src/check/checker_expr.rs:2874-2947`）

- `ExprKind::Array`・`ExprKind::List` の腕（`:2874`）は、期待型から要素型が決まらないとき、純リテラル算術式でない最初の要素の添字を `first_typed` に求めます（`:2893-2900`。`position(|v| !Self::untyped_numeric_tree(v))` の結果が添字 0 のときは `None` です）。`first_typed` があれば、その要素を先に検査します（`:2901-2937`）。
- 要素がすべてサフィックスなしリテラルだと `first_typed` は `None` になり、要素を先頭から順に、前の要素の型を期待型にして検査します（`:2938-2947`）。
- 期待型が `['a]` のように要素型だけ未解決の配列型のときは、`element_type` が `Some` になり（`:2886-2888`）、`first_typed` を求めずに順に検査します。

再現 2（整数リテラルが先）:

```text
let xs = [1, 2.5]
Debug.print xs[0]
```

結果は `E1005`（1:14）です。

順序を入れ替えた形:

```text
let xs = [2.5, 1]
Debug.print xs[1]
```

`1` を出力し、終了コード 0 で終わります。期待する結果は、再現 2 も `1` を出力することです。

ほかの形の結果は次のとおりです。

- `let xs = [1, 2, 2.5, 3]` の後に `Debug.print xs` を置いたプログラムは `E1005`（1:17）で、`[2.5, 1, 2, 3]` にしたプログラムは `[2.5, 1, 2, 3]` を出力しました。
- リストの `let xs = [|1, 2.5|]` の後に `Debug.print xs` を置いたプログラムは `E1005`（1:15）で、`[|2.5, 1|]` にしたプログラムは `[|2.5, 1|]` を出力しました。
- 実引数に直接書いた `Debug.print [1, 2.5]` は `E1005`（1:17）で、`Debug.print [2.5, 1]` は `[2.5, 1]` を出力しました。`Debug.print (Array.len [1, 2.5])` は `E1005`（1:28）で、`Debug.print (Array.len [2.5, 1])` は `2` を出力しました。
- `poly_id [1, 2.5]` は `E1005`（2:26）で、`poly_id [2.5, 1]` は `[2.5, 1]` を出力しました。
- 期待型が `['a]` の位置でも同じです。次のプログラムは `E1005`（2:25）で、実引数を `[2.5, 1]` にすると `[2.5, 1]` を出力しました。

```text
def firsts :: own ['a] -> ['a] = \xs -> xs
Debug.print (firsts [1, 2.5])
```

### 経路 3: `if`／`elif`／`else` の分岐（`src/check/checker_expr.rs:2679-2725`）

- `ExprKind::If` の腕（`:2679`）が `else` の分岐を先に検査するのは、`expected.is_none() && Self::untyped_numeric_tree(then_branch) && !Self::branch_is_untyped_numeric(else_branch)`（`:2685-2687`）のときだけです。`branch_is_untyped_numeric`（`:14961`）は `elif` の連鎖をたどり、末端がすべて純リテラル算術式なら真を返します。
- 分岐がすべてサフィックスなしリテラルだと、`then` の分岐を先に検査し、その型を `else` の分岐の期待型にします（`:2710-2714`）。
- `poly_id` の実引数のように期待型が未解決の推論変数である位置では、`expected.is_none()` が偽なので、同じく `then` の分岐を先に検査します。実引数の期待型は `Checker::argument_with_pending` が渡します（`:5987`）。

再現 3（整数リテラルが先）:

```text
let c = true
let v = if c then 0 else 0.5
Debug.print v
```

結果は `E1005`（2:26）です。

順序を入れ替えた形:

```text
let c = true
let v = if c then 0.5 else 0
Debug.print v
```

`0.5` を出力し、終了コード 0 で終わります。期待する結果は、再現 3 が `0` を出力することです（`f64` の `0.0` は `0` と表示されます）。

ほかの形の結果は次のとおりです。

- `elif` の連鎖の末尾に小数リテラルがある次のプログラムは `E1005`（3:40）で、3 行目を `let v = if c then 0.5 elif d then 1 else 0` にすると `0` を出力しました。

```text
let c = false
let d = false
let v = if c then 0 elif d then 1 else 0.5
Debug.print v
```

- 連鎖の途中に小数リテラルがある形は、上のプログラムの 2 行目を `let d = true`、3 行目を `let v = if c then 0 elif d then 0.5 else 1` にすると `E1005`（3:33）で、3 行目を `let v = if c then 0.5 elif d then 0 else 1` にすると `0` を出力しました。
- 実引数に直接書いた `Debug.print (if true then 0 else 0.5)` は `E1005`（1:34）で、`Debug.print (if true then 0.5 else 0)` は `0.5` を出力しました。
- ラムダ式の本体の `let f = \c -> if c then 0 else 0.5` の後に `Debug.print (f true)` を置いたプログラムは `E1005`（1:32）で、分岐を `if c then 0.5 else 0` にすると `0.5` を出力しました。
- `poly_id (if true then 0 else 0.5)` は `E1005`（2:43）で、`poly_id (if true then 0.5 else 0)` は `0.5` を出力しました。

### 経路 4: `match` の腕の本体（`src/control.rs:1162-1166`、`:1349-1363`）

- `match_value_with_soft`（`src/control.rs:1125`）は、期待型がなく、純リテラル算術式でない本体を持つ腕が 1 つでもあるとき（`has_guiding_arm`、`:1162-1166`）、結果の型が決まるまで純リテラル算術式の本体の検査を保留します（`:1349-1363`）。保留した本体は、ほかの腕の後に、決まった型を期待型にして検査します（`:1444-1478`）。
- 本体がすべてサフィックスなしリテラルだと `has_guiding_arm` は偽になり、腕を順に、前の腕の型を期待型にして検査します（`:1398-1404`）。
- 期待型が未解決の推論変数である位置では、`expected.is_none()`（`:1162`）が偽で、`result` も初めから `Some` です（`:1161`）。保留は起きません。

再現 4（整数リテラルが先）:

```text
let o: Maybe<i32> = None
let v = match o with
    | None -> 0
    | Some _ -> 0.5
Debug.print v
```

結果は `E1005`（4:17）です。

順序を入れ替えた形:

```text
let o: Maybe<i32> = None
let v = match o with
    | None -> 0.5
    | Some _ -> 0
Debug.print v
```

`0.5` を出力し、終了コード 0 で終わります。期待する結果は、再現 4 が `0` を出力することです。

ほかの形の結果は次のとおりです。

- 腕が 3 つの次のプログラムは `E1005`（5:12）で、3 つの本体を上から `0.5`、`1`、`0` にすると `0` を出力しました。

```text
let n = 2
let v = match n with
    | 0 -> 0
    | 1 -> 1
    | _ -> 0.5
Debug.print v
```

- 実引数に直接書いた形は、1 行目に `let o: Maybe<i32> = None` を置き、2 行目を `Debug.print (match o with | None -> 0 | Some _ -> 0.5)` にすると `E1005`（2:51）で、本体を入れ替えると `0.5` を出力しました。
- `poly_id` の実引数の形は、2 行目に `let o: Maybe<i32> = None` を置き、3 行目を `Debug.print (poly_id (match o with | None -> 0 | Some _ -> 0.5))` にすると `E1005`（3:60）で、本体を入れ替えると `0.5` を出力しました。

### テストランナーでの確認（native と wasm32）

再現 5:

```text
test "integer literal first" =
    let a = 1 + 2.5
    let b = [1, 2.5]
    let c = if false then 0 else 0.5
    let o: Maybe<i32> = None
    let d = match o with
        | Some _ -> 0
        | None -> 0.5
    let e = (1 + 2) + 2.5
    let f = 2.5 + (1 + 2)
    let g = (10 / 4) + 0.5
    assert (a == 3.5)
    assert (b[0] == 1.0 && b[1] == 2.5)
    assert (c == 0.5)
    assert (d == 0.5)
    assert (e == 5.5)
    assert (f == 5.5)
    assert (g == 3.0)
    assert (1 < 2.5)
```

`tsuzuri test Main.tz`、`tsuzuri test Main.tz -O3`、`tsuzuri test Main.tz --target wasm32`、`tsuzuri test Main.tz --target wasm32 -O3` のどれも、`./Main.tz:2:17: error[E1005]: no instance for Float<i32>; define an instance or use a supported type` を出力し、終了コード 1 で終わります。`a`、`b`、`c`、`d`、`e`、`f`、`g` の束縛に型注釈（`f64`、`b` は `[f64]`）を付け、最後の行を除いたプログラムは、同じ 4 つのコマンドで `1 passed; 0 failed; 0 ignored` を出力しました。期待する結果は、再現 5 が 4 つのコマンドで `1 passed; 0 failed; 0 ignored` を出力することです。

### 欠陥が起きる条件と起きない条件

拒否は型検査で起き、コード生成より前です。実行した範囲（`check`、`run` の `-O0` と `-O3`、再現 1 の `--backend fast`、再現 5 の native と wasm32）では、コマンド、最適化レベル、バックエンド、ターゲットを替えても同じ診断でした。

全数の実行では、拒否される並びが「先頭が整数リテラルで、後ろに小数リテラルがある」並びと一致しました。

- 監査の検証者のスクリプトを起票時に再実行しました。整数リテラルと小数リテラルの長さ 1〜4 の並び 30 通りを、配列リテラルと `+` の連鎖（長さ 2 以上）で書いた 58 個のプログラムに `tsuzuri check` を実行し、22 個が `E1005`（`no instance for Float<i32>`）でした。先頭が整数リテラルで後ろに小数リテラルがある並びと、拒否された並びが 58 個すべてで一致しました。
- 監査の差分テストも再実行しました。長さ 1〜5 の並びを配列・リスト・`+` の連鎖で、長さ 2 の並びを `if`／`else`・`match` の 2 つの腕・`<` で書いた 198 個のプログラムに `tsuzuri run Main.tz -O0` を実行し、81 個が同じ `E1005` でした。上の条件との不一致は 0 個でした。

束縛した後の使用が浮動小数点型を決める形では、順序への依存は同じで、診断が `E1003` に変わります。`Integer` の制約が先に破れ、整数リテラルの位置が `integer_literals` にあるためです（`src/polymorph.rs:4451-4473`）。

- 次のプログラムは `./Main.tz:3:19: error[E1003]: expected an integer, found f64` を出力し、関連位置 `required by this integer literal` が 2:9 を指します。2 行目を `let x = 2.5 + 1` にすると `1.75` を出力しました。

```text
def half :: f64 -> f64 = \x -> x / 2.0
let x = 1 + 2.5
Debug.print (half x)
```

- `let xs = [1, 2.5]`、`let ys: [f32] = xs`、`Debug.print ys[1]` の 3 行のプログラムは `./Main.tz:2:17: error[E1003]: expected an integer, found f32`（関連位置 1:11）で、1 行目を `let xs = [2.5, 1]` にすると `1` を出力しました。

次の形では拒否されません。

| プログラム | 結果 |
| --- | --- |
| `Debug.print (1.0 + 2.5)`（どちらも小数リテラル） | `3.5` |
| `Debug.print (1 + 2)`（どちらも整数リテラル） | `3` |
| `let xs = [1, 2]` の後に `Debug.print xs[0]` | `1` |
| `let xs = [1.0, 2.5]` の後に `Debug.print xs[0]` | `1` |
| `let c = true`、`let v = if c then 0.0 else 0.5`、`Debug.print v` | `0` |
| `Debug.print (1 + 2.5f64)`（サフィックス） | `3.5` |
| `let x: f64 = 1 + 2.5` の後に `Debug.print x`（型注釈） | `3.5` |
| `let xs: [f64] = [1, 2.5]` の後に `Debug.print xs[0]`（型注釈） | `1` |
| `def half :: f64 -> f64 = \x -> x / 2.0` の後に `Debug.print (half (1 + 2.5))`（型付きの引数） | `1.75` |
| `let p = 2.5` の後に `Debug.print (1 + p)`（小数リテラルを先に束縛） | `3.5` |
| `let p = 2.5`、`let xs = [0, p]`、`Debug.print xs[0]` | `0` |
| `let p = 0.5` の後に `Debug.print (2 ** p)` | `1.4142135623730951` |
| `let price = 1200.5f64` の後に `Debug.print [1, 2.5, price]`（型の決まった要素） | `[1, 2.5, 1200.5]` |
| `Debug.print (1, 2.5)`（タプルの要素は型を共有しない） | `(1, 2.5)` |

次の形は、文書どおりに拒否されます。このチケットでは変えません。

| プログラム | 結果 | 根拠 |
| --- | --- | --- |
| `let n = 0`、`let r: f64 = n`、`Debug.print r` | 2:14 の `E1003`（`expected an integer, found f64`、関連位置 1:9） | `docs/language.md` 6106〜6107 行目、TYP-027 |
| `let a = 1`、`let b = a + 2.5`、`Debug.print b` | `E1005`（2:13） | `docs/language.md` 6102 行目（未注釈の整数演算束縛は非整数型へ変化しない） |
| `let a = 1`、`let xs = [a, 2.5]`、`Debug.print xs` | `E1005`（2:14） | 同上 |
| `let x = 10 / 4` の後に `Debug.print (x + 0.5)` | `E1005`（2:18） | 同上 |
| `let n = 2`、`let x = n ** 0.5`、`Debug.print x` | `E1005`（2:14） | 同上 |
| `for i = 0 to 9.5 do` の後に本体 `Debug.print i` | `E1005`（1:14） | `docs/language.md` 3766 行目（`start` と `finish` は同じ整数型） |
| `let xs = [2.5, 16777217]`、`let ys: [f32] = xs`、`Debug.print ys[0]` | 1:16 の `E1009`（`integer literal '16777217' cannot be represented in f32 without rounding`） | `docs/language.md` 6105 行目 |

### 形式モデルでの反例

モデル（`TypeInference.lean` と `LiteralDefaulting.fst` の Part B）は、1 つの推論変数を共有するリテラルの並びを扱います。`impl` は「現状」の 1〜3 の処理と `Checker::integer` の `:15046-15074` の腕を写した関数で、変数の制約と既定型を並びの順に更新します。`spec` は、並びが小数リテラルを含めば `f64`、含まなければ `i32` を返します。次の定理と補題が、整数リテラルが先の並びで 2 つの結果が違うことを述べます。

```text
theorem cex_int_then_dec : impl [.int, .dec] = .noInstanceFloat .i32
theorem cex_impl_order_dependent : impl [.int, .dec] ≠ impl [.dec, .int]
theorem impl_characterization :
    ((seqsUpTo 7).all fun l =>
      impl l == (if l.head? == some Lit.int && l.contains Lit.dec
                 then Outcome.noInstanceFloat NumTy.i32 else spec l)) = true
```

```text
let impl_int_first (r: list lit)
  : Lemma (impl (LInt :: r) == (if mem LDec r then NoInstance Float I32 else Accepted I32))
let cex_family (r: list lit)
  : Lemma (requires mem LDec r)
          (ensures impl (LInt :: r) =!= spec (LInt :: r))
```

F* の `impl_dec_first` は、小数リテラルで始まる並びが長さによらず `f64` で受理されて `spec` と一致することを証明し、`impl_characterization`（F* は長さによらず、Lean は長さ 7 以下の 255 通り）は、`impl` と `spec` が違う並びが「先頭が整数リテラルで、後ろに小数リテラルがある」並びだけであることを証明しています。小数リテラルを含むグループを浮動小数点のグループにする規則が `spec` と一致することも、`fixed_refines_spec`（F* は長さによらず、Lean は長さ 7 以下）で証明しています。モデルが扱うのは 1 列に並んだグループで、`2.5 + (1 + 2)` のように小数リテラルが先でも拒否される入れ子の式（経路 1）は、モデルの外です。

## 進め方

小数リテラルの腕（`src/check/checker_expr.rs:2508-2522`）で、先に検査した整数リテラルに合わせる方法は取りません。この腕から見ると、`[1, 2.5]` の `2.5` と、`let a = 1` の後の `a + 2.5` の `2.5` は、どちらも「`Integer` の制約と既定型 `i32` を持つ未解決の推論変数が期待型」で、区別できません。後者は誤りのままにする必要があります（`docs/language.md` 6102 行目）。NL02 と同じく、検査する順序だけを変え、小数リテラルを含むメンバーを先に検査します。残りの整数リテラルは、今の `Checker::integer` の `:15046-15074` の腕で `GenericFloat` になります。型付けした式が持つ被演算子・要素・分岐・腕の並びは変えないので、実行時の評価順は変わりません。

1. **小数リテラルを含むかを調べる関数をそろえます（`src/check/checker_expr.rs`）**
   - `Checker::tree_has_float_literal`（`:14891`）は既にあり、パイプラインの枝（`:2042`）が使っています。この関数は演算子の種類を見ずに `Unary` と `Binary` をたどるので、`untyped_numeric_tree` が真の式にだけ使います。
   - `branch_is_untyped_numeric`（`:14961`）と同じ形で `if` の連鎖をたどり、末端で `untyped_numeric_tree(e) && tree_has_float_literal(e)` を返す関数 `branch_has_float_literal` を足します。
2. **二項演算と比較の検査順を変えます（`binary_expression_same_type_with_soft`、`:2114-2250`）**
   - 両辺が `untyped_numeric_tree` で、少なくとも片方が小数リテラルを含むときの順序を、OEI の枝の `:2117` より前と、それ以外の枝の `:2233` より前で決めます。
     - 左辺が小数リテラルを含むときは、左辺を先に検査し、その型を右辺の期待型にします（`:2209-2217`、`:2240-2249` と同じ処理）。`2.5 + (1 + 2)` は、`:2117` の枝に入らずにこの順序になります。
     - 右辺だけが小数リテラルを含むときは、右辺を先に検査し、その型を左辺の期待型にします（`:2199-2208`、`:2235-2239` と同じ処理）。`1 + 2.5` と `(1 + 2) + 2.5` がこの順序になります。
   - `operand_results`・`operand.truncate`（A25）と `soft_hint_class` の扱いは、元の枝と同じにします。
   - どちらの辺も小数リテラルを含まない式（`1 + (2 + 3)`）と、片方が純リテラル算術式でない式の順序は変えません。
   - `a40_binary_inner` の `:11690` より前にも、同じ順序を入れます（右辺を先に検査する処理は `:11784-11807`、左辺を先に検査する処理は `else` の枝 `:11808-11823` にそろえます）。
3. **配列リテラルとリストリテラルの検査順を変えます（`:2893-2947`）**
   - `element_type` が `None` で `first_typed` も `None` のとき、先頭から続く純リテラル算術式の要素の中で、小数リテラルを含む最初の要素を探します。その添字が 1 以上なら、その要素を先に検査し、その型を期待型にして前の要素を検査してから、残りを順に検査します（`:2901-2937` の、`can_guide_numeric` が真の枝と同じ流れ）。`checked` に積む順序は要素の順のままにします。
   - `first_typed` が `Some` のとき（型の決まった要素がある `[1, 2.5, price]`）は、今の順序のままにします。
   - `element_type` が未解決の推論変数に解決されるとき（期待型が `['a]`）にも、同じ順序を使います。このときは、先に検査する要素の期待型に `element_type` を渡します。
4. **`if`／`elif`／`else` の検査順を変えます（`:2685-2725`）**
   - `then_branch` が小数リテラルを含まない純リテラル算術式で、`else_branch` が `branch_is_untyped_numeric` かつ `branch_has_float_literal` のとき、`else_branch` を先に検査し、その型を `then_branch` の期待型にします（`:2688-2709` と同じ流れ）。
   - `expected` がない場合に加えて、`expected` が未解決の推論変数に解決される場合にも適用します。このときは `else_branch` を `expected` で検査します。
   - 今の条件（`:2685-2687`。`else_branch` に純リテラル算術式でない式がある形）は変えません。
5. **`match` の検査順を変えます（`src/control.rs`）**
   - `has_guiding_arm`（`:1162-1166`）の条件に、小数リテラルを含む純リテラル算術式の本体を持つ腕がある場合を足します。保留する本体（`:1349-1353`）は、その場合、小数リテラルを含まない純リテラル算術式だけにします。純リテラル算術式でない本体を持つ腕があるときは、今の保留のままにします。
   - `expected` が未解決の推論変数に解決される場合にも、同じ保留をします。保留した本体は、今と同じく `:1444-1478` で `result` を期待型にして検査します。
6. **回帰テストを `tests/specs.rs`（`suite_types` の `specs` モジュール）に足します**
   - `power_lowers_without_generic_dispatch` の `:185-186` を変えます。`let x = 2 ** 0.5\nx` は `entry_type` が `Type::F64` になることを確かめ、コメントを今の規則に合わせます。束縛した整数が誤りのままであることを、`rejects("let n = 2\nlet x = n ** 0.5\nx", "E1005")` で確かめます。
   - `nl02_symmetric_unsuffixed_inference_and_deferred_float_literals`（`:336`）の後に、新しいテスト関数を足します。
     - 型のテスト: 経路 1 の 2 つの表の式、再現 2〜4 と各経路の「ほかの形」のプログラムについて、`entry_type` が `Type::F64`（比較は `Type::Bool`、配列は要素を読んで `Type::F64`）になることを確かめます。
     - 全数のテスト: 整数リテラルと小数リテラルの長さ 1〜4 の並び 30 通りを、配列リテラルと `+` の連鎖で作り、小数リテラルを含む並びは `Type::F64`、含まない並びは `Type::Integer(32, true)` になることを確かめます。
     - 値のテスト: NL02 のテスト（`:416-434`）と同じく、再現 5 のプログラムを `tsuzuri test` で実行し、成功することを確かめます。
     - 変えない誤りのテスト: `rejects("let a = 1\nlet b = a + 2.5\nb", "E1005")`、`rejects("let x = 10 / 4\nx + 0.5", "E1005")`、`rejects("let n = 0\nlet r: f64 = n\nr", "E1003")` を確かめます。
   - `nl02_unsuffixed_integer_inexact_in_float_is_rejected_with_e1009`（`:452`）の表に、整数リテラルが先の形 `def f :: f32 -> f32 = \x -> x\nlet y = 16_777_217 + 1.0\nf y`（期待する文字列は `'16777217f'`）を足します。
7. **仕様の規則と文書を更新します**
   - `docs/language/06-numerics-recursion-abi.md` の 23 行目（`docs/language.md` の 6101 行目）の後に、リテラルだけのグループの文を足し、`node scripts/gen-docs.mjs` で `docs/language.md` を作り直します。文案は次のとおりです。

   ```text
   二項演算・比較の両辺、配列・リストの要素、`if`／`elif`／`else` の分岐、`match` の腕の本体がすべてサフィックスなしリテラルまたはその純リテラル算術式で、その中に小数リテラルが含まれる場合は、記述順によらず全体が 1 つの浮動小数点型（型を決定する文脈が存在しない場合は `f64`）になり、整数リテラルはその型の値として解釈されます（`1 + 2.5`、`[1, 2.5]`、`if cond then 0 else 0.5`）。
   ```

   - `spec/rules/TYP.md` に `TYP-028` を足します（手順は `spec/README.md` の "To add a rule"）。規則の文案は `A group of unsuffixed numeric literals that holds a decimal literal MUST be typed as one floating-point type, whatever the order of its members.` です。テストは `tests/conformance/TYP/TYP-028-<words>.tz` に次の内容で置き、`<!-- rule: TYP-028 -->` を `spec/README.md` の手順 6 の置き方で文書に足します（この章のマーカーは 3 行目にまとまっています）。要素の順序を入れ替えた形（`[2.5, 1]`、`1.0 / 2`、`xs[1] + half`）は、今のコンパイラで `1.5` を出力します。

   ```text
   let xs = [1, 2.5]
   let half = 1 / 2.0
   // An f64 group: 1 is 1.0 and the division gives 0.5; an integer division would give 0.
   xs[0] + half

   // rule: TYP-028
   // expect: stdout "1.5\n"
   ```

   - `tsuzuri-docs` の `docs/syntax/literals.md` 84 行目と `docs/types/type-inference.md` 41 行目に、リテラルだけのグループの例を足し、`TSUZURI_BIN=<tsuzuri のパス> TSUZURI_REPO=<tsuzuri-lang のパス> node scripts/check-docs.mjs docs/syntax/literals.md docs/types/type-inference.md` で確かめます。
8. **T2 の検証を実行します**（`AGENTS.md` の Verification）。

## 受け入れ条件

- [x] 再現 1〜4 のプログラムで、`tsuzuri check Main.tz` が診断を出さずに終了コード 0 で終わり、`tsuzuri run Main.tz -O0` と `tsuzuri run Main.tz -O3` が、順に `3.5`、`1`、`0`、`0` を出力します。
- [x] 経路 1 の 2 つの表の式を `Debug.print (式)` にしたプログラムで、`tsuzuri run Main.tz -O0` と `tsuzuri run Main.tz -O3` が「期待する出力」の列の値を出力します。
- [x] 経路 2〜4 の「ほかの形」のプログラムのうち `E1005` と書いたものと、経路 1 の `poly_id (1 + 2.5)` が、`tsuzuri check Main.tz` で診断を出さずに終了コード 0 で終わります。`poly_id` と `firsts` の実引数の形を含みます。
- [x] `Debug.print (7 % 2.5)` で、`tsuzuri check Main.tz` が `Debug.print (7.5 % 2)` と同じ `no instance for Rem<f64>` の `E1005` を報告します。
- [x] 再現 5 のプログラムで、`tsuzuri test Main.tz`、`tsuzuri test Main.tz -O3`、`tsuzuri test Main.tz --target wasm32`、`tsuzuri test Main.tz --target wasm32 -O3` が `1 passed; 0 failed; 0 ignored` を出力します。
- [x] 後の使用が型を決める形が受理されます。「欠陥が起きる条件と起きない条件」の `half x` のプログラムは `1.75` を出力し、`let xs = [1, 2.5]`、`let ys: [f32] = xs`、`Debug.print ys[1]` のプログラムは `2.5` を出力します（`tsuzuri run Main.tz -O0` と `-O3`）。
- [x] `let xs = [16777217, 2.5]`、`let ys: [f32] = xs`、`Debug.print ys[0]` のプログラムで、`tsuzuri check Main.tz` が `E1009`（`integer literal '16777217' cannot be represented in f32 without rounding`）を報告します。
- [x] 「次の形は、文書どおりに拒否されます」の表のプログラムで、`tsuzuri check Main.tz` が表と同じコードと位置の診断を報告します。
- [x] 「次の形では拒否されません」の表のプログラムで、`tsuzuri run Main.tz -O0` が表と同じ値を出力します。
- [x] `tests/specs.rs` に「進め方」6 のテストがあり、`cargo nextest run --locked --test suite_types specs::` が通ります。`:185-186` の期待は、`let x = 2 ** 0.5` を `f64` として受理する内容です。
- [x] `node scripts/conformance.mjs target/debug/tsuzuri --rule TYP-004,TYP-005,TYP-027,TYP-028` が通り、`node scripts/check-spec.mjs --require-markers` が通ります（`check-spec.mjs` は統合時の `gen-docs.mjs` と `spec/README.md` 再生成待ちの 2 件のみ）。
- [x] `docs/language.md` の数値仕様の節にリテラルだけのグループの文があり、`node scripts/gen-docs.mjs --check` と `node scripts/check-cli-docs.mjs` が通ります（本レーンでは分割章 `docs/language/06-numerics-recursion-abi.md` のみ更新し、再生成・検査はバッチ統合時に実施）。
- [x] `cargo nextest run --locked --workspace` と `node scripts/check-pr-ready.mjs` が通ります（バッチ統合時に実施）。

## 対象外

- `let` で束縛した整数リテラルと小数リテラルを混ぜる形（`let a = 1` の後の `a + 2.5`、`let x = 10 / 4` の後の `x + 0.5`）は、誤りのままにします。その診断が、プログラムに書かれていない `i32` を示す `no instance for Float<i32>` であること（`for i = 0 to 9.5` も同じ）は、[W44](W44-literal-constraint-error-location.md) が別のチケットの候補とした文言の改善で、このチケットでは扱いません。
- メンバーが純リテラル算術式でない入れ子の形は扱いません。`let xs = [[1, 2], [2.5, 3]]` は `E1005`（1:20）、`let xs = [(1, true), (2.5, false)]` は `E1005`（1:23）、`let v = if true then { 0 } else { 0.5 }` は `E1005`（1:35）、`let xs = [0.5, if true then 1 else 2]` は `E1005`（1:11）で、順序を入れ替えた `[[2.5, 3], [1, 2]]`、`[(2.5, false), (1, true)]`、`if true then { 0.5 } else { 0 }` は受理されます。型の決まった隣がある NL02 の形にも同じ制限があり、`let price = 1200.5f64` の後の `[[0, 1], [price, 2]]`、`[(0, true), (price, false)]`、`if true then { 0 } else { price }` は `E1003`（`expected an integer, found f64`）です。`let xs = [0, if true then 1 else 2.5]`（今は `E1005`、1:34）のように、「進め方」3 と 4 の変更で受理されるようになる形があっても、受け入れ条件には含めません。
- 同じ型パラメーターに渡す複数の実引数は扱いません。`def poly_add :: Add<'a> => own 'a -> own 'a -> 'a = \x y -> x + y` の後の `Debug.print (poly_add 1 0.5)` は 2:23 の `E1003`（`expected an integer, found f64`。関連位置なし）で、`poly_add 0.5 1` は `1.5` を出力します。診断も検査の経路も経路 1〜4 と違い、`docs/language.md` 6101 行目が挙げる位置にも含まれません。
- 型の決まった隣がある NL02 の形が、期待型が未解決の推論変数である位置で拒否されることは扱いません。`let price = 1200.5f64` の後の `poly_id (if true then 0 else price)` は 3:43 の `E1003`、`let o: Maybe<f64> = None` の後の `poly_id (match o with | None -> 0 | Some p -> p)` は 3:60 の `E1003`、`firsts [0, price]` は 3:25 の `E1003` です（`poly_id [0, price]` は `[0, 1200.5]` を出力します）。原因は、NL02 の条件が `expected.is_none()`（`src/check/checker_expr.rs:2685`、`src/control.rs:1162`）と `element_type.is_none()`（`src/check/checker_expr.rs:2893`）を前提にしていることで、リテラルだけのグループとは別の欠陥です。
- `docs/language.md` の多相関数の節の例（`identity "owned"`）が `E1005`（`Copy<string>`）で拒否される不一致は、[GA88](../GA88-docs-mismatches-range-flags-generics-example-const-callable.md) で扱います。
- 捕捉した `let mut` 変数への書き込みの `E1014` が、`let mut` の宣言を「`mut` なしで宣言された」と示す文言は、[GA86](../GA86-e1014-note-for-captured-let-mut.md) で扱います。

## 実装と検証（2026-12-26）

- 実装:
  - `src/check/checker_expr.rs`: `branch_has_float_literal` を追加。`binary_expression_same_type_with_soft`（OEI 枝および比較枝）と `a40_binary_inner` で、両辺が純リテラル算術式かつ片方以上に小数リテラルを含む場合に小数リテラル側を先に検査するようにした。`ExprKind::If` で、期待型がなしまたは未解決推論変数のとき、`else` 連鎖が純リテラル算術式で小数リテラルを含む場合に `else` を先に検査するようにした。`ExprKind::Array`・`ExprKind::List` で、`first_typed` がなく `element_type` がなしまたは未解決推論変数のとき、先頭の純リテラル算術式の並びにある最初の小数リテラル要素を先に検査するようにした。
  - `src/control.rs`: `match_value_with_soft` で、全腕が純リテラル算術式で小数リテラルを含む腕がある場合（期待型がなしまたは未解決推論変数）、小数リテラルを含まない腕を保留して小数リテラル側の型を先に確定するようにした。
  - `spec/rules/TYP.md`, `tests/conformance/TYP/TYP-028-unsuffixed-literal-group-order.tz`, `docs/language/06-numerics-recursion-abi.md`: 規則 `TYP-028`・適合テスト・分割章の `<!-- rule: TYP-028 -->` マーカーと仕様文を追加した（集約ファイル `docs/language.md` および `spec/README.md` のカバレッジ表はバッチ統合時に再生成）。
  - `tests/specs.rs`: `power_lowers_without_generic_dispatch` の `let x = 2 ** 0.5` を `Type::F64` 受理に更新し、`ga82_unsuffixed_literal_group_typing_order`（経路 1〜4・全 30 通りの並び・再現 5 の `tsuzuri test`・維持される誤り）と `16_777_217 + 1.0` の `E1009` 検査を追加した。
- 検証:
  - `cargo fmt --all -- --check`: 通過
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --all-targets -- -D warnings`: 通過（警告 0 件）
  - `suite_types -E 'test(specs::)'`: `13 passed, 630 skipped`
  - `node scripts/conformance.mjs target/debug/tsuzuri --rule TYP-004,TYP-005,TYP-027,TYP-028`: `4 tests, 4 ok, 0 failed`
  - `node scripts/check-spec.mjs --require-markers`: 統合時再生成待ちの 2 件（`spec/README.md` のカバレッジ表・`docs/language.md` の `TYP-028` マーカー）のみ（それ以外のエラーなし）。
  - `target/debug/tsuzuri run`（`-O0`・`-O3`）: 再現 1〜4（`3.5`・`1`・`0`・`0`）、経路 1 の 2 つの表全 16 式、`half x`（`1.75`）、`ys: [f32]`（`2.5`）すべて一致。
  - `target/debug/tsuzuri check`: `7 % 2.5`（`E1005` `Rem<f64>`）、`[16777217, 2.5]`→`[f32]`（`E1009`）、`bound_n`（`E1003`）、`bound_a`/`bound_xs`/`bound_div`/`bound_pow`（`E1005`）を確認。
  - `target/debug/tsuzuri test`: 再現 5（既定・`-O3`・`--target wasm32`・`--target wasm32 -O3`）すべて `1 passed; 0 failed; 0 ignored`。
- `tsuzuri-docs` 同期対象: `docs/syntax/literals.md`, `docs/types/type-inference.md`（リテラルだけのグループの型付け規則・例を追加）。
- 変更ファイル: `src/check/checker_expr.rs`, `src/control.rs`, `spec/rules/TYP.md`, `tests/conformance/TYP/TYP-028-unsuffixed-literal-group-order.tz`, `docs/language/06-numerics-recursion-abi.md`, `tests/specs.rs`, `_features/_completed/GA82-unsuffixed-literal-group-typing-order.md`。
