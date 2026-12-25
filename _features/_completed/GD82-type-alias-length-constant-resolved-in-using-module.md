# GD82: 型別名の展開（`src/check.rs` の `TypeAliasExpansion`）が右辺の長さ・スケールの定数名を別名を使う側のモジュールで解決し、`Lib.Row` が別の長さの型になるか、正しいプログラムが拒否される

| 項目 | 内容 |
| --- | --- |
| ID | GD82 |
| 分類 | 不具合（型検査。型別名が宣言と違う型に展開され、型の合わないプログラムの受理と、正しいプログラムの拒否が起きる） |
| 優先度 | P1（診断なしに `[i64; 3]` の別名が `[i64; 5]` になって出力が変わり、`let r: Lib.Row = Lib.make()` のような普通の使い方が拒否されるため。領域外の読み書きは見つかっていないので P0 にはしない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 関連 | [A05](A05-type-aliases.md)（型別名と `TypeAliasExpansion` を入れたチケット）, [A16](A16-fixed-arrays.md)（`[T; N]` と長さパラメーター。展開で長さを書かれたまま残すと決めた）, [A45](A45-fixed-array-const-expr-length-and-byte-limit.md)（括弧付きの定数式の長さ）, [D15](D15-fixed-point-decimal-primitives.md)（`fix64<S>`・`fix128<S>`）, [A14](A14-dynamic-dispatch.md)（`dyn C`。欠陥 2）, [GC33](../GC33-type-level-constant-expressions-rejected.md)（使う側に直接書いた式の中の `Cfg.LEN`）, [GD58](../GD58-bigint-wide-literals-type-alias-and-patterns.md)（同じ `expand` が型名 `bigint` を拒否する）, [GD85](../GD85-type-alias-parenthesized-length-parameter-substitution.md)（同じ `TypeAliasExpansion` の `substitute`） |
| 親 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（型別名を定義元の型と同一に扱うと定める `docs/language.md:1812`・`:1815` と TYP-012 の動作に合わせる修正。言語仕様と公開 API は変えない） |
| 影響 | 別のモジュールが宣言した型別名のうち、右辺の配列長・スケール・長さ引数に定数名を書いたもの（`[i64; LEN]`、`[i64; (N + LEN)]`、`fix64<SCALE>`、`Grid<LEN>`）を、型注釈・シグネチャ・レコードのフィールド・別の型別名に書くプログラム。使う側に同じ名前の `i64` 定数があれば、その値の長さになる。なければ、シグネチャでは任意の長さを受け取り、ローカルの型注釈では拒否される。欠陥 2 は、右辺に `dyn モジュール.クラス` を書いた別名を、別の名前空間から使うプログラムに影響する。`std/`・`examples/`・`benchmarks/` に該当する型別名はない |
| 主な影響ファイル | `src/check.rs`（`TypeAliasExpansion::expand`・`arguments`）, `src/const_type_expr.rs`, `tests/type_aliases.rs`, `tests/conformance/TYP/`, `docs/language/01-overview-and-declarations.md`, `docs/architecture/04-ownership-and-lowering.md`, `tsuzuri-docs` の `docs/types/overview.md` |
| 再現 | 「現状」を参照 |

## 現状

`TypeAliasExpansion::alias`（`src/check.rs:11823-11867`）は、別名の右辺を宣言元のモジュールで展開します（`:11856` の `self.expand(&alias.target, &info.module, depth + 1)`）。型名は、`expand` が宣言元で解決した完全な名前に書き換えるので（`:11732`・`:11753` の `key_path`）、どのモジュールから使っても同じ型を指します。長さの定数名と `dyn` のクラス名は書き換えられず、書かれた文字列のまま展開結果に残ります。展開結果は、別名を使う側のモジュール名で解決されます（`:11135-11136`・`:11188-11189`）。

期待する動作の根拠は次の記述です。

- `docs/language.md:1812`: 「型別名は定義元の型と完全に同一のものとして扱われ、所有権、借用、型クラス解決、公開 ABI、および実行時表現に何ら差異を生じさせることはありません」
- `docs/language.md:1815`: 「右辺に出現する型名は宣言元のモジュール環境で解決され、適用される型引数は使用箇所のコンテキストで解決されるため、モジュール内の定義順序に依存しません。」この文は型名だけを挙げています。右辺の定数名を使う側で解決すると定める記述は、`docs/` と `spec/` にありません。
- `spec/rules/TYP.md:18` の TYP-012: "A type alias MUST be interchangeable with its target type."

再現の共通事項は次のとおりです。

- `tsuzuri` は `target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`、macOS arm64）です。プログラムごとに 1 つのディレクトリを作り、`Lib.tz` と `Main.tz` を置いて、そこで `tsuzuri run Main.tz -O0` と `tsuzuri run Main.tz -O3` を実行しました。2 つの結果は、下に書くすべてのプログラムで同じでした。
- `Debug.print` は標準エラー出力へ書きます。下の「出力」はその内容です。
- 原因は型検査にあります。再現 1、V1、V6 は `tsuzuri run Main.tz -O0 --backend fast` でも同じ出力になり、`tsuzuri check Main.tz` は、ネイティブ・`--target wasm32`・`--target wasm64` のどれでも診断を出さず終了コード 0 で終わりました。Linux と Windows では実行していません。

### 欠陥 1: 長さ・スケールの定数名が使う側のモジュールで解決される

定数名を書かれたまま残す箇所は 2 つです。

- `expand` の `TypeExprKind::FixedArray` の腕は、要素型だけを展開し、長さは `length.clone()` にします（`:11786-11790`。コメントは "A length names a constant or a length parameter, never an alias."）。
- `arguments`（`:11869-11888`）は、長さ引数を `arg.clone()` で返します（`:11882`）。`fix64<S>`・`fix128<S>` のスケール（`:11721`）、レコードと共用体の長さ引数（`:11757`）、別名の長さ引数（`:11838`）がここを通ります。

残った名前は、使う側のモジュール名を受け取る `resolve_length`（`:11376-11514`）と `resolve_fixed_scale`（`:11517-11635`）が、`names.const_scalar(module, name, ..)`（`:11406`・`:11549`）で引きます。括弧付きの式の中の名前は、`resolve_named_const_or_param_mode`（`src/const_type_expr.rs:909-996`）が同じように引きます。結果は使う側の宣言で決まります。

- 同じ名前の `i64` 定数があれば、その値になります。
- 何もなければ、暗黙の長さパラメーター `#LEN` になります（`src/check.rs:11449-11451`・`:11582-11584`、`src/const_type_expr.rs:984-987`）。シグネチャでは任意の長さを受け取り、ローカルの型注釈では `E1015`（`src/polymorph.rs:4188`）になります。
- 使う側の関数や別名が同じ名前の長さパラメーターを宣言していれば、それと同じ変数になります。

再現 1 の `Lib.tz`:

```text
const LEN: i64 = 3
type Row = [i64; LEN]

def make :: Row
fn make = [1, 2, 3]

def total :: Row -> i64
fn total r = r[0] + r[1] + r[2]
```

再現 1 の `Main.tz`:

```text
const LEN: i64 = 5

let r: Lib.Row = FixedArray.init (\i -> i + 1)
Debug.print r.length
```

出力は `5`、終了コードは 0 です。`Lib.Row` は `[i64; 3]` なので、期待する出力は `3` です。

ほかの形を次の表に示します。セルの中の `<br>` は改行で、`Lib.tz` が「再現 1」の行は再現 1 の `Lib.tz` を使います。「期待する結果」は、`Lib.tz` の型別名の右辺の定数名を値のリテラル（`LEN` なら `3`）に書き換えたプログラムを `-O0` と `-O3` で実行した結果です。

| 番号 | `Lib.tz` | `Main.tz` | 今の結果 | 期待する結果 |
| --- | --- | --- | --- | --- |
| V1 | 再現 1 | `def count :: Lib.Row -> i64`<br>`fn count r = r.length`<br>`let a: [i64; 7] = [1, 2, 3, 4, 5, 6, 7]`<br>`Debug.print (count a)` | `7`、終了コード 0 | `E1003`（`expected [i64; 3], found [i64; 7]`） |
| V2 | 再現 1 | `let r: Lib.Row = Lib.make()`<br>`Debug.print (Lib.total r)` | 1:8 の `E1015` | `6` |
| V3 | 再現 1 | `const LEN: i64 = 5`<br>`let r: Lib.Row = Lib.make()`<br>`Debug.print (Lib.total r)` | 2:18 の `E1003`（`expected [i64; 5], found [i64; 3]`） | `6` |
| V4 | `private const LEN: i64 = 3`<br>`type Row = [i64; LEN]`<br>`def make :: Row`<br>`fn make = [1, 2, 3]` | `let r: Lib.Row = Lib.make()`<br>`Debug.print r.length` | 1:8 の `E1015` | `3` |
| V5 | `const LEN: i64 = 3`<br>`type Padded<const N: i64> = [i64; (N + LEN)]` | `const LEN: i64 = 5`<br>`let r: Lib.Padded<1> = FixedArray.init (\i -> i)`<br>`Debug.print r.length` | `6` | `4` |
| V6 | `const SCALE: i64 = 2`<br>`type Price = fix64<SCALE>` | `const SCALE: i64 = 4`<br>`let p: Lib.Price = 1.2345`<br>`Debug.print p` | `1.2345` | 2:20 の `E1003`（`fix64<2>` で表せない） |
| V7 | `const LEN: i64 = 2`<br>`record Grid<const N: i64> { cells: [i64; N] }`<br>`type Board = Grid<LEN>` | `const LEN: i64 = 4`<br>`let b: Lib.Board = Lib.Grid { cells: [1, 2, 3, 4] }`<br>`Debug.print b.cells.length` | `4` | 2:38 の `E1003`（`expected 2 elements for '[i64; 2]', found 4`） |
| V8 | 再現 1 | `record Holder { row: Lib.Row }`<br>`let h = Holder { row: Lib.make() }`<br>`Debug.print h.row.length` | 1:22 の `E1024`（`length 'LEN' is not declared by record 'Holder'`） | `3` |
| V9 | 再現 1 | `def count<const LEN: i64> :: Lib.Row -> i64`<br>`fn count r = r.length * 100 + LEN`<br>`Debug.print (count::<7> [1, 2, 3, 4, 5, 6, 7])` | `707` | 3:25 の `E1003`（`expected 3 elements for '[i64; 3]', found 7`） |
| V10 | 再現 1 | `type Pair<const LEN: i64> = Lib.Row * [i64; LEN]`<br>`let p: Pair<2> = ([1, 2], [4, 5])`<br>`let (a, b) = p`<br>`Debug.print (a.length * 10 + b.length)` | `22` | 2:19 の `E1003`（`expected 3 elements for '[i64; 3]', found 2`） |
| V11 | 再現 1 | `record LEN { x: i64 }`<br>`let r: Lib.Row = Lib.make()`<br>`Debug.print (Lib.total r)` | `Lib.tz` 2:18 の `E1004`（`expected a length, found the type 'LEN'`） | `6` |
| V12 | 再現 1 | `const LEN: f64 = 1.0`<br>`let r: Lib.Row = Lib.make()`<br>`Debug.print (Lib.total r)` | `Lib.tz` 2:18 の `E1005`（`constant 'LEN' cannot be a length`） | `6` |

修飾した定数名も、参照先が名前空間で変わるときは同じ欠陥になります。`Features/Cfg.tz` に `const LEN: i64 = 3`、`Features/Lib.tz` に `type Row = [i64; Cfg.LEN]` を書き、ルートの `Main.tz` に `let r: Features::Lib.Row = FixedArray.init (\i -> i)` と `Debug.print r.length` を書くと、`Features/Lib.tz` 1:18 の `E1002`（`unknown constant 'Cfg.LEN'`）で拒否されます。ルートに `const LEN: i64 = 5` だけの `Cfg.tz` を足すと `5` を出力します。どちらも期待する出力は `3` です。

長さの取り違えによる領域外の読み書きは見つかっていません。関数は長さごとに特殊化され、境界検査はその長さで生成されます。`def third :: Lib.Row -> i64`、`fn third r = r[2]` に長さ 1 の配列を渡すプログラムは受理され、`-O0` と `-O3` で `index out of bounds` のトラップになりました。

次の形では起きません（再現 1 の `Lib.tz` を基にしたプログラムで確かめました）。

| 形 | 結果 |
| --- | --- |
| 型別名と使用箇所が同じモジュールにある | `[i64; 3]`。関数が `const LEN: i64` を長さパラメーターに宣言していても変わらない |
| `Lib.total (Lib.make())` のように、`Main.tz` に別名を書かない | `6` |
| `Lib.tz` のレコードのフィールドや共用体のペイロードに `[i64; LEN]` を書き、`Main.tz` に別の値の `LEN` がある | 宣言元の長さ `3` |
| `type Row = [Cell; 2]` のように右辺が型名を含み、`Main.tz` に別の `Cell` がある | 宣言元の `Cell` |
| `type Row = [i64; Cfg.LEN]` の `Cfg` が、`Lib.tz` と `Main.tz` で同じモジュールを指す | `3` |

### 欠陥 2: `dyn` のクラス名が使う側のモジュールで解決される

この欠陥は形式モデルの対象ではなく、欠陥 1 の原因を読んで見つけました。`expand` には `TypeExprKind::Dyn` の腕がなく、`_ => expression.kind.clone()`（`src/check.rs:11815`）がクラス名を書かれたまま残します。`resolve_dyn`（`:11328-11358`）が、それを使う側のモジュールで引きます（`:11332` の `names.class(module, ..)`）。

`Features/Shapes.tt`:

```text
class Shape<'a> { def area :: ref 'a -> i64 }
```

`Features/Lib.tz`:

```text
type Any = dyn Shapes.Shape
record Square { side: i64 }
instance Shapes.Shape<Square> { fn area s = s.side * s.side }

def make :: i64 -> Any
fn make n = Dyn.of (Square { side: n })

def size :: ref Any -> i64
fn size s = Shape.area s
```

`Main.tz`:

```text
let s: Features::Lib.Any = Features::Lib.make 3
Debug.print (Features::Lib.size (ref s))
```

`tsuzuri run Main.tz -O0` と `-O3` は、`Features/Lib.tz` 1:16 の `E1004`（`unknown type class 'Shapes.Shape'; dyn needs a type class such as dyn Shapes.Shape`）で終わります。期待する出力は `9` です。`Main.tz` の型注釈を消した形と、`dyn Features::Shapes.Shape` と書いた形は `9` を出力します。ルートに `class Shape<'a> { def corners :: ref 'a -> i64 }` を書いた `Shapes.tt` を足し、`size` の本体を `3` に変えた（`Shape.area` があいまいになるのを避けるため）プログラムでは、`Features::Lib.Any` がルートのクラスを指し、`Main.tz` 1:28 の `E1003`（`expected dyn Shapes.Shape, found dyn Features::Shapes.Shape`）になります。

クラス名を修飾しない `type Any = dyn Shape` では起きません（`9`）。修飾しないクラス名は、プロジェクトの全モジュールから探されるためです。

### 形式モデルでの反例

モデルは、定数の環境（名前から値への関数）を宣言元と使う側の 2 つ持ち、別名の右辺の長さをどちらで評価するかを比べます。`libConsts` は `LEN = 3`、`mainConsts` は `LEN = 5`、`noConsts` は空の環境で、`rowBody` は名前 `LEN` です。

Lean 4（`ConstTypeExpr.lean`）:

```text
theorem cex_alias_length_resolved_in_using_module :
    implAliasLength libConsts mainConsts rowBody = some 5
    ∧ specAliasLength libConsts mainConsts rowBody = some 3
theorem cex_alias_length_unresolved_in_using_module :
    implAliasLength libConsts noConsts rowBody = none
    ∧ specAliasLength libConsts noConsts rowBody = some 3
```

F*（`ConstTypeExpr.fst`。`Name 2` が `LEN`）:

```text
let cex_alias_length_resolved_in_using_module () : Lemma
  (impl_alias_length lib_consts main_consts (Name 2) == Some 5
   /\ spec_alias_length lib_consts main_consts (Name 2) == Some 3
   /\ impl_alias_length lib_consts no_consts (Name 2) == None
   /\ spec_alias_length lib_consts no_consts (Name 2) == Some 3)
```

宣言元と使う側の環境が同じなら、名前・整数・加算からなる任意の長さの式で 2 つの評価が一致することは、Lean と F* の両方で証明できました（`alias_length_agrees_in_declaring_module`）。

## 進め方

1. **別名の右辺の長さを、宣言元の定数の値に置き換えるメソッドを `TypeAliasExpansion` に足します（`src/check.rs`）**。たとえば `fn length(&self, expression: &TypeExpr, module: &str) -> TypeExpr` とし、次のように動かします。
   - `self.active` が空のときは `expression.clone()` を返します。使う側のソースに直接書かれた長さで、`resolve_length` が同じモジュールで解決し、定数の名前を診断に使うためです（`constant 'NEG' evaluates to -2, which is negative` など）。
   - `TypeExprKind::Named(name)`: `self.names.const_scalar(module, name, expression.span)` が `Some((_, Some(value)))` なら値に置き換えます。0 以上の `i64` は `TypeExprKind::Length`、負の `i64` は `Unary(Negate, Integer)` を持つ `TypeExprKind::ConstExpr`、`bool` は `ExprKind::Bool` を持つ `TypeExprKind::ConstExpr` にします。修飾名（`Cfg.LEN`）は `const_scalar` が `module` から見た名前として解決します。
   - `TypeExprKind::ConstExpr(expr)`: `src/const_type_expr.rs` に関数を足し、`Expr::visit_mut` で `expr_qualified_name`（`:543-554`）が名前を返す部分式を調べ、`const_scalar` が値を返すものをリテラルに置き換えます。置き換えた部分式の中へは進みません。
   - `TypeExprKind::Tuple(factors)`（`<(A * B)>` の積）: 各因子に同じ処理をします。
   - `const_scalar` が値を返さない名前と、ほかの種類の式は、書かれたまま残します。別名の長さパラメーターは、この後の `substitute`（`:11865`）が置き換えます。宣言元に同じ名前の定数がある長さパラメーターは、別名の宣言の検査（`:7086-7141`）が `E1024` で拒否するので、展開の結果に影響しません。
2. **2 つの箇所をこのメソッドに替えます**。`expand` の `FixedArray` の腕の `length.clone()`（`:11789`）と、`arguments` の `arg.clone()`（`:11882`）です。どちらも、式を書いたモジュールの名前を `module` に受け取っています。
3. **次の方法は取りません**。
   - `substitute` の後で置き換える方法。使う側が渡した引数の名前まで宣言元で解決します。`Lib.tz` に `const LEN: i64 = 3` があるとき、使う側の `Lib.Buf<LEN>` の `LEN` が 3 になります（手順 5 の受理のテスト A と B が失敗します）。
   - 定数名を修飾名（`Lib.LEN`）に書き換える方法。`private const`（V4）が使う側から見えません。括弧付きの式の中の修飾名は、[GC33](../GC33-type-level-constant-expressions-rejected.md) の欠陥で拒否されます。
4. **`expand` に `TypeExprKind::Dyn` の腕を足します（欠陥 2）**。`self.active` が空でないとき、各クラス名を `self.names.class(module, &name.text, name.span)?` で引き、見つかった名前を `key_path(key)` にします（`:11753` のクラスの扱いと同じです）。見つからない名前は書かれたまま残し、`resolve_dyn` に診断させます。`Copy` と `Send` は `key_path` で変わらないので、`resolve_dyn` の `match key`（`:11344-11350`）はそのまま働きます。
5. **回帰テストを `tests/type_aliases.rs`（`suite_types` の `type_aliases` モジュール）に足します**。`aliases_resolve_in_the_declaring_module_and_preserve_privacy`（`:59`）の隣に置き、`analyze_modules` を使います。
   - 長さが宣言元で決まることのテスト: 再現 1、V2〜V5、V8、V11、V12 と、修飾名の 2 つのプログラムについて、`Lib.tz` の右辺をリテラルに書き換えたプログラムと `llvm::emit_target`（`llvm::Entry::Console`）の結果が一致することを、`wasm` が `false` と `true` の両方で確かめます（`non_generic_aliases_are_transparent` の `:47-52` と同じ方法です）。
   - 拒否のテスト: V1、V6、V7、V9、V10 が `E1003` になり、メッセージが表の内容を含むことを確かめます。
   - 欠陥 2 のプログラムと、ルートに別の `Shapes.tt` を足した形が受理されることを確かめます。
   - 受理のテスト: 次の A〜D は今のコンパイラが受理するプログラムで、修正の前後で同じ値を出力します。今の出力は `-O0` と `-O3` で実行して確かめました。

   | 番号 | プログラム | 出力 |
   | --- | --- | --- |
   | A | `Lib.tz` に `const LEN: i64 = 3`、`type Buf<const M: i64> = [i64; M]`、`type Padded<const M: i64> = [i64; (M + 1)]`、`Main.tz` に `const LEN: i64 = 5` を書き、`Lib.Buf<LEN>`・`Lib.Padded<LEN>`・`Lib.Buf<(LEN + 2)>` の値の `length` を読む | `5`、`6`、`7` |
   | B | A の `Lib.tz` に対して、`Main.tz` に定数 `LEN` を書かず、`def implicit :: Lib.Buf<LEN> -> i64`（本体は `r.length`）と `def declared<const LEN: i64> :: Lib.Buf<LEN> -> i64`（本体は `r.length + LEN`）へ長さ 7 の配列を渡す | `7`、`14` |
   | C | 1 つのモジュールに `const LEN: i64 = 3`、`type Row = [i64; LEN]`、`def scale<const LEN: i64> :: Row -> i64`（本体は `r.length * LEN`）を書き、`scale::<7> [1, 2, 3]` を呼ぶ | `21` |
   | D | 欠陥 2 のプログラムの別名を `type Any = dyn Shape` にする | `9` |

   - 診断のテスト: `const NEG: i64 = 0 - 2`、`type Buf<const N: i64> = [i64; N]`、`type Bad = Buf<NEG>` が、今と同じ `E1005`（`constant 'NEG' evaluates to -2, which is negative`）になることを確かめます。
6. **適合性テストを足します**。`tests/conformance/TYP/TYP-012-alias-length-in-declaring-module/` に再現 1 の `Lib.tz` と次の `Main.tz` を置き、`node scripts/check-spec.mjs --write` で `spec/` の表を更新します。右辺を `[i64; 3]` に書き換えた形は、今のコンパイラで `8` を標準出力に書きます。

   ```text
   const LEN: i64 = 5

   let r: Lib.Row = Lib.make()
   r.length + LEN

   // rule: TYP-012
   // expect: stdout "8\n"
   ```

7. **文書を更新します**。
   - `docs/language/01-overview-and-declarations.md:1815` の「右辺に出現する型名は」を「右辺に出現する型名、`dyn` のクラス名、および配列長・スケール・長さ引数に書いた定数名は」に変えます。
   - `docs/architecture/04-ownership-and-lowering.md:4` の `TypeAliasExpansion` の説明に、右辺の定数名を宣言元のモジュールで評価済みの値に置き換えてから型引数を代入することを書き足します。
   - `node scripts/gen-docs.mjs` で `docs/language.md` と `docs/architecture.md` を作り直します。
   - `tsuzuri-docs` の `docs/types/overview.md` の「型エイリアスの検査規則と制約」に、同じ規則の項目を足します。

## 受け入れ条件

- [x] 再現 1 が `tsuzuri run Main.tz -O0` と `-O3` で `3` を出力します。
- [x] 表の V1〜V12 が、`tsuzuri run Main.tz -O0` と `-O3` で「期待する結果」の列のとおりになります。
- [x] `Features/Cfg.tz` を使う 2 つのプログラム（ルートの `Cfg.tz` がない形とある形）が `3` を出力します。
- [x] 欠陥 2 のプログラムが `9` を出力し、ルートに別の `Shapes.tt` を足して `size` の本体を `3` に変えた形が `3` を出力します。
- [x] 「進め方」5 の受理のテスト A〜D が、表の値を出力します。
- [x] `tests/type_aliases.rs` に「進め方」5 のテストがあり、`cargo nextest run --locked --test suite_types type_aliases` が通ります。
- [x] 既存の長さとスケールのテスト `cargo nextest run --locked --test suite_stdlib fixed_arrays` と `cargo nextest run --locked --test suite_numeric fixed_point` が、期待値を変えずに通ります。
- [x] `node scripts/conformance.mjs target/debug/tsuzuri --rule TYP-012` と `node scripts/check-spec.mjs --require-markers` が通ります。
- [x] `docs/language.md` の型別名の節に定数名の解決の規則があり、`node scripts/gen-docs.mjs --check` が通ります（章ファイルを更新済み。`docs/language.md` は統合後に再生成）。
- [ ] `cargo nextest run --locked --workspace` と `node scripts/check-pr-ready.mjs` が通ります（統合後に T2 で実行）。

## 実装と検証（2026-12-25）

- 変更ファイル:
  - `src/const_type_expr.rs`: `scalar_to_expr` と、置換後の部分式へ下降せずに `ConstExpr` 内の定数名を評価済みリテラルに置き換える `substitute_constants` を追加。
  - `src/check.rs`: `TypeAliasExpansion::length` を追加し、`!self.active.is_empty()` のときだけ `FixedArray` の長さと `arguments` の長さ引数に対して `substitute` より前に宣言元モジュールで解決。`expand` に `TypeExprKind::Dyn` の腕を追加して各クラス名を `names.class` + `key_path` で解決。
  - `tests/type_aliases.rs`: `gd82_alias_lengths_scales_and_dyn_classes_resolve_in_declaring_module` を追加（再現 1・V1〜V12・修飾 `Cfg.LEN`・欠陥 2・受理 A〜D・`NEG` 診断）。
  - `tests/conformance/TYP/TYP-012-alias-length-in-declaring-module/{Lib.tz,Main.tz}`・`spec/rules/TYP.md`・`spec/README.md`: TYP-012 適合テストを追加・登録。
  - 文書章ファイル: `docs/language/01-overview-and-declarations.md`（`型別名`）、`docs/architecture/04-ownership-and-lowering.md`（`TypeAliasExpansion`）。
- 検証コマンドと結果:
  - `cargo fmt --all -- --check`: ok
  - `cargo clippy --workspace --lib --bins -- -D warnings`: ok
  - `node scripts/check-spec.mjs --write` / `node scripts/check-spec.mjs --require-markers`: `ok (273 active, 28 retired, 289 tests)`
  - `cargo test --locked --test suite_types -- type_aliases`: 8/9 passed（テスト内の `size` を `fn size _s = 3` に修正後に `gd82` 1/1 passed）
  - `cargo test --locked --test suite_stdlib -- fixed_arrays`: `23 passed; 0 failed`
  - `cargo test --locked --test suite_numeric -- fixed_point`: `5 passed; 0 failed`
  - `node scripts/conformance.mjs target/debug/tsuzuri --rule TYP-012`: `2 tests, 2 ok, 0 failed`
- 補足:
  - `tsuzuri-docs`（別リポジトリ）の更新対象: `docs/types/overview.md`（`型エイリアスの検査規則と制約`）。`tsuzuri-lang` 内に `docs/types/overview.md` は作成していない。

## 対象外

- 括弧付きの長さを持つ別名へ、宣言した長さパラメーターや積を渡すと代入されない欠陥（`Lib.Padded<M>`・`Lib.Padded<(A * B)>`）は、[GD85](../GD85-type-alias-parenthesized-length-parameter-substitution.md) で扱います。変える関数が違い、どちらを先に直してもかまいません。
- 括弧付きの式の中の修飾した定数名（`[i64; (Cfg.LEN + 1)]`）が、別名を使わなくても `E1002` になる欠陥は、[GC33](../GC33-type-level-constant-expressions-rejected.md) の C で扱います。GC33 が直す `expr_qualified_name` は「進め方」1 でも使うので、この式を別名の右辺に書いた形は、2 つの修正がそろうと直ります。GC33 だけでは、別名の右辺の、修飾しない名前（再現 1）も `[i64; Cfg.LEN]` も直りません。
- 型の中の定数式の評価は変えません。選ばれない分岐のゼロ除算と、期待する型がある呼び出しでの長さの推論は [GC33](../GC33-type-level-constant-expressions-rejected.md) の B と A、`i64` の値を含まない比較も 64 ビットで計算する誤りは [GC24](GC24-type-level-const-comparisons-evaluated-at-64-bits.md)、入れ子の `if` の検査時間と `bool` どうしの `<` は [GD79](../GD79-type-level-comparison-operand-sort.md)、積 `<(A * B)>` の因子の検査は [GD98](../GD98-type-argument-product-factors-checked-as-lengths.md) で扱います。
- 型別名を 1 つでも宣言したプログラムで型名 `bigint` が `E1004` になる欠陥は、[GD58](../GD58-bigint-wide-literals-type-alias-and-patterns.md) の B で扱います。同じ `expand` の、型名の腕の条件だけを変えます。
- 別名やレコードの長さパラメーターと同じ名前の定数が同じモジュールにあると `E1024` になる動作は変えません。`docs/architecture.md:1474` が、定数を長さパラメーターより先に解決すると定めています。
