# GD86: `src/const_type_expr.rs` の `pre_evaluate_type_constants` がインスタンスのメソッド本体や契約の条件などを走査せず、そこだけで長さや定数実引数に使った計算式の `i64`・`bool` 定数が `E1005` で拒否される

| 項目 | 内容 |
| --- | --- |
| ID | GD86 |
| 分類 | 不具合（型検査。正しいプログラムの拒否と、原因と違う内容の診断） |
| 優先度 | P2（誤ったコードは生成されず、定数の初期化式をリテラルにするか、関数のシグネチャでその定数を 1 回使えば避けられる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW19](../_perfs/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 関連 | [A45](_completed/A45-fixed-array-const-expr-length-and-byte-limit.md)（長さに使う定数の事前評価を導入）, [A49](_completed/A49-const-generic-function-specialization.md)（`f::<...>` の定数実引数）, [A21](_completed/A21-contracts-requires-ensures.md)（契約）, [GC33](GC33-type-level-constant-expressions-rejected.md)（同じ事前評価で、修飾した定数名を見つけられない欠陥）, [GC24](_completed/GC24-type-level-const-comparisons-evaluated-at-64-bits.md)（同じ事前評価で、比較を 64 ビットで計算する欠陥） |
| 親 | [PW19](../_perfs/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（`docs/language.md:1489`・`:4264` が定める書き方を受理する修正で、言語仕様は変えない） |
| 影響 | 初期化式がリテラル 1 個ではない `i64`・`bool` の `const`（`2 + 2`、`const def` の呼び出しなど）を、`instance` のメソッド本体・`instance` の制約・`class` の既定メソッド・スーパークラスの制約・`@requires`／`@ensures` の条件・`(#name: 型)` の制約・`extern class` などのメンバーの型だけで、長さか定数実引数に使うプログラム |
| 主な影響ファイル | `src/const_type_expr.rs`（`pre_evaluate_type_constants`、`collect_type_const_refs`、`collect_expr_type_const_refs`）, `tests/fixed_arrays.rs`, `tests/contracts.rs` |
| 再現 | 「現状」を参照 |

## 現状

再現の共通事項は次のとおりです。

- `tsuzuri` は `target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`、macOS arm64）です。プログラムごとに 1 つのディレクトリを作って `Main.tz` とほかのファイルを置き、そこで `tsuzuri run Main.tz -O0` を実行しました。
- 原因は型検査にあります。再現 1・再現 2・V1〜V15 は、`run` の `-O3` と `--backend fast`、`check`（ネイティブ、`--target wasm32`、`--target wasm64`）、`build` でも、同じ診断と終了コード 1 になりました。Linux と Windows では実行していません。
- `Debug.print` は標準エラー出力へ書きます。下の「出力」はその内容です。
- 「期待する出力」は、定数の初期化式を値のリテラルに書き換えたプログラム（再現 1 なら `const SIDE: i64 = 9`）を `-O0` と `-O3` で実行した出力です。終了コードは 0 です。

期待する動作の根拠は次の記述です。定数を使える位置を `def` の本体に限る記述は、`docs/` と `spec/` にありません。

- `docs/language.md:4264`: 長さには「コンパイル時に非負整数へ評価される `i64` 型の `const` 定数（`const SIZE: i64 = (1 <<< 11) + 294` のような算術・ビット演算・他の `const` 参照・`const def` 呼び出しを含みます）」を書けます。`E1005` は「負の値へ評価される定数・定数式や `i64` 以外の定数」の診断です。
- `docs/language.md:1489`: `関数名::<...>` には「整数・真偽値リテラル、トップレベル `const` 定数、括弧付き定数式、外側の関数の `const` パラメーター」を渡せます。

### 欠陥: 定数を使う位置の一部が、事前評価の走査に含まれていない

型の中で使う定数の値は `Names::const_scalars` に入ります。値を入れる処理は 2 つです。

- 初期化式がリテラル 1 個の定数は、宣言を登録するときに入ります（`src/check.rs:6416-6431`）。
- ほかの定数は、`pre_evaluate_type_constants`（`src/const_type_expr.rs:1832-1951`、呼び出しは `src/check.rs:7080`）が評価して入れます。評価するのは、`:1840-1909` のループが型の中で見つけた定数だけです。

このループは、次の位置を読みません。

| 読まれない位置 | 構文木のフィールド（`src/syntax.rs`） | 例 |
| --- | --- | --- |
| `instance` のメソッド本体 | `InstanceDecl.methods`（`:2309`） | 再現 1、V1〜V6 |
| `@requires`・`@ensures` の条件 | `FunctionDecl.contracts`（`:1671`） | 再現 2、V7 |
| `class` の既定メソッドの本体 | `ClassDecl.defaults`（`:2275`） | V8 |
| `instance` の制約 | `InstanceDecl.constraints`（`:2308`） | V9 |
| スーパークラスの制約 | `ClassDecl.superclasses`（`:2273`） | V10 |
| `(#name: 型)` の制約に書いた関数の型 | `ConstraintName::Function` の 2 つ目の値（`:2264`）。`:1888-1893` は `c.ty` と `c.extra_args` だけを読む | V11 |
| `extern class`・`extern category`・`extern protocol` のメンバーの型 | 各宣言の `members`（`:2024`・`:2131`・`:2086`） | V12、V14、V15 |
| `extern interface` のメソッドの型 | `ExternInterfaceDecl.methods`（`:1945`） | V13 |

これらの位置だけで使った定数には値が入らず、`Names::const_scalar`（`src/check/names_lookup.rs:2051-2075`）は `Some((id, None))` を返します。型の解決は、これを `i64` ではない定数と同じに扱い、次のどちらかの `E1005` を出します。定数の型は正しいので、どちらも原因と違う内容です。

- 長さ（`resolve_length`、`src/check.rs:11429-11437`）: `constant 'SIDE' cannot be a length; a length constant must have type 'i64'`
- 定数実引数と括弧付きの式（`resolve_named_const_or_param_mode`、`src/const_type_expr.rs:960-972`）: `constant 'LEN' cannot be used here; expected a compile-time constant of type 'i64'`

再現 1（メソッド本体）の `Traits.tt`:

```text
class Area<'a> {
    def area :: ref 'a -> i64
}
```

再現 1 の `Main.tz`:

```text
const SIDE: i64 = 3 * 3
record Box { w: i64 }
instance Traits.Area<Box> {
    fn area b =
        let cells: [i64; SIDE] = FixedArray.init (\i -> i)
        cells.length * b.w
}
Debug.print (Traits.Area.area (Box { w: 2 }))
```

5:26 の `E1005`（「長さ」のメッセージ）で、終了コードは 1 です。期待する出力は `18` です。

再現 2（契約）の `Main.tz`:

```text
const LEN: i64 = 2 + 2
def k<const K: i64> :: i64 -> i64
fn k x = x + K
def f :: i64 -> i64 = \x ->
    @requires (k::<LEN> x) > 0
    x + 1
Debug.print (f 1)
```

5:20 の `E1005`（「定数実引数」のメッセージ）で、終了コードは 1 です。期待する出力は `2` です。`build --contracts off` でも同じです。例外は `tsuzuri test . --contracts test` で、再現 2 と V7 は `E1005` になりません。この方式は、契約の条件を本体に含む関数 `$contract_f` を作る（`src/contracts.rs:1121`）ので、走査が `LEN` を見つけるためです。

ほかの形を次の表に示します。セルの中の `<br>` は改行です。「今の診断」はどれも `E1005` で、「長さ」と「実引数」は上の 2 つのメッセージを指します。

| 番号 | プログラム | 今の診断 | 期待する出力 |
| --- | --- | --- | --- |
| V1 | 再現 1 の `[i64; SIDE]` を `[i64; (SIDE + 1)]` に替える | 実引数 | `20` |
| V2 | 再現 1 の 1 行目を `const OFF: bool = not true`<br>`def pick<const F: bool> :: i64 -> i64`<br>`fn pick x = if F then x * 10 else x` に、メソッドを `fn area b = pick::<OFF> b.w` に替える | 実引数（`of type 'bool'`） | `2` |
| V3 | 再現 1 の 1 行目を `const def dbl :: i64 -> i64 = \x -> x * 2`<br>`const SIDE: i64 = dbl 4` に替える | 長さ | `16` |
| V4 | `Lib.tz` に `const LEN: i64 = 2 + 2` を置き、再現 1 の 1 行目を消して `[i64; Lib.LEN]` を使う | 長さ | `8` |
| V5 | `const PAD: i64 = 4 * 2`<br>`record R { id: i64 }`<br>`instance Drop<R> {`<br>`    fn drop r =`<br>`        let a: [i64; PAD] = FixedArray.init (\i -> i)`<br>`        Debug.print (a.length + r.id)`<br>`}`<br>`let r = R { id: 5 }`<br>`Debug.print r.id` | 長さ | `5` と `13`（2 行） |
| V6 | `const PAD: i64 = 2 + 1`<br>`def k<const K: i64> :: i64 -> i64`<br>`fn k x = x + K`<br>`record Tag { v: i64 }`<br>`instance Display<Tag> {`<br>`    fn display t = Display.display (k::<PAD> t.v)`<br>`}`<br>`Debug.print (Display.display (Tag { v: 4 }))` | 実引数 | `7` |
| V7 | 再現 2 の 5 行目を `    @ensures \r -> (k::<LEN> r) > 0` に替える | 実引数 | `2` |
| V8 | `Lib.tz`:<br>`const STEP: i64 = 1 + 1`<br>`def k<const K: i64> :: i64 -> i64`<br>`fn k x = x + K`<br>`Shape.tt`:<br>`class Shape<'a> {`<br>`    def base :: ref 'a -> i64`<br>`    def grown :: ref 'a -> i64`<br>`    fn grown s = Lib.k::<Lib.STEP> (Shape.base s)`<br>`}`<br>`Main.tz`:<br>`record Box { w: i64 }`<br>`instance Shape.Shape<Box> {`<br>`    fn base b = b.w`<br>`}`<br>`Debug.print (Shape.Shape.grown (Box { w: 2 }))` | 実引数（`Shape.tt` の 4:26） | `4` |
| V9 | 再現 1 の `Traits.tt` と、次の `Main.tz`:<br>`const LEN: i64 = 2 + 2`<br>`record Tag<'a, const N: i64> { v: ['a; N] }`<br>`record Box<'a> { w: 'a }`<br>`instance Copy<Tag<'a, LEN>> => Traits.Area<Box<'a>> {`<br>`    fn area _b = 1`<br>`}`<br>`Debug.print (Traits.Area.area (Box { w: 2 }))` | 長さ | `1` |
| V10 | `Lib.tz`:<br>`const LEN: i64 = 2 + 2`<br>`record Tag<'a, const N: i64> { v: ['a; N] }`<br>`Traits.tt`:<br>`class Copy<Lib.Tag<'a, Lib.LEN>> => Area<'a> {`<br>`    def area :: ref 'a -> i64`<br>`}`<br>`Main.tz`:<br>`record Box { w: i64 }`<br>`instance Traits.Area<Box> {`<br>`    fn area b = b.w`<br>`}`<br>`Debug.print (Traits.Area.area (Box { w: 2 }))` | 長さ（`Traits.tt` の 1:24） | `2` |
| V11 | `const LEN: i64 = 2 + 2`<br>`record P { x: i64 }`<br>`def cells :: P -> [i64; 4]`<br>`fn cells p = FixedArray.init (\i -> i + p.x)`<br>`def last :: 'T -> i64`<br>`    @'T : (#cells: 'T -> [i64; LEN]) = \v -> ('T.cells v)[3]`<br>`Debug.print (last (P { x: 5 }))` | 長さ | `8` |
| V12 | `const LEN: i64 = 2 + 2`<br>`record V<const N: i64> { xs: [i32; N] }`<br>`@trusted`<br>`extern class Probe : ObjC.Object {`<br>`    "read:" read :: ref V<LEN> -> i64`<br>`}`<br>`Debug.print 1` | 長さ | `1` |
| V13 | V12 の `extern class` の宣言を次に替える:<br>`extern interface IProbe : Com.IUnknown "11111111-2222-3333-4444-555555555555" {`<br>`    Read :: ref V<LEN> -> i32`<br>`}` | 長さ | `1` |
| V14 | V12 の `extern class` の宣言を次に替える:<br>`extern class Probe : ObjC.Object`<br>`@trusted`<br>`extern category Extras : Probe {`<br>`    "read:" read :: ref V<LEN> -> i64`<br>`}` | 長さ | `1` |
| V15 | V12 の `extern class` の宣言を次に替える:<br>`extern protocol Readable {`<br>`    "read:" read :: ref V<LEN> -> i64`<br>`}` | 長さ | `1` |

本体の検査は、メソッドが使われなくても行われます。型変数を持つ型の `instance`（`instance Traits.Area<Box<'a>>`）を 1 度も使わないプログラムと、V8 の `Main.tz` を `Debug.print 1` だけにしたプログラムも、同じ `E1005` になりました。

次の形では起きません（`-O0` で実行して確かめました）。1 行目と 2 行目は `-O3` でも確かめました。

| 形 | 出力 |
| --- | --- |
| 定数の初期化式がリテラル 1 個（再現 1、再現 2、V1〜V15 の「期待する出力」のプログラム） | 期待する出力 |
| 再現 1 に、`SIDE` を使う無関係な宣言 `def u :: [i64; SIDE] -> i64` と `fn u a = a.length`、または `type T = [i64; SIDE]` を、最後の行（`Debug.print`）の前に足す | `18` |
| 再現 2 の最後の行の前に `Debug.print (k::<LEN> 0)` を足す | `4` と `2`（2 行） |
| 再現 1 のメソッドを、同じ本体の `def area :: ref Box -> i64` に替える | `18` |
| 定数を値として使う: 再現 1 のメソッドを `fn area b = SIDE * b.w` に替える | `18` |
| `def` の本体のラムダの引数 `\(v: [i64; LEN])`、`match` のガード、`Maybe { }` の中、`select` の `send`、`test` の本体で `LEN` を使う | 正しい値 |

正しくない定数の診断も、同じ原因で変わります。どれも再現 1 の 1 行目だけを替えたプログラムです。「正しい診断」は、同じ本体を `def area :: ref Box -> i64` に書いた形で、今のコンパイラが出す診断です。

| 番号 | 1 行目 | 今の診断 | 正しい診断 |
| --- | --- | --- | --- |
| N1 | `const SIDE: i64 = 2 - 5` | `E1005`（長さ） | `E1005`（`constant 'SIDE' evaluates to -3, which is negative; …`） |
| N2 | `const SIDE: i64 = 65536 + 1` | `E1005`（長さ） | `E1010`（`fixed array length 65537 exceeds 65536 elements; …`） |
| N3 | `const SIDE: i64 = 1 / 0` | `E1005`（長さ） | `E1026`（`const division trapped on zero or signed overflow; …`、1:19） |
| N4 | `const SIDE: i64 = SIDE + 1` | `E1005`（長さ） | `E1026`（`cyclic const definition; …`、1:19） |
| N5 | `const SIDE: i32 = 4`、`const SIDE: f64 = 1.0 + 2.0`、`const SIDE: bool = not true` | `E1005`（長さ） | 今の診断と同じ |

### 形式モデルでの反例

`visited` は `:1840-1909` のループが読む位置、`implResolve` と `impl_resolve` はコンパイラの解決、`specResolve` と `spec_resolve` は仕様の解決です。Lean 4 の定理:

```text
theorem cex_instance_body_const_not_collected :
    implResolve progInstance (.instanceMethodBody, 0) = none ∧
    specResolve progInstance (.instanceMethodBody, 0) = some 4
theorem cex_resolution_depends_on_unrelated_site :
    implResolve { progInstance with uses := (.fnSignature, 0) :: progInstance.uses }
      (.instanceMethodBody, 0) = some 4
```

F* の補題:

```text
let cex_contract_clause_const_not_collected ()
  : Lemma (impl_resolve consts_one [(ContractClause, 0)] (ContractClause, 0) == None)
```

ループが読む位置で使った定数が仕様どおりの値になること（`resolve_complete_on_visited_sites`）と、リテラルの定数がどの位置でも仕様どおりになること（`resolve_complete_for_literals`）は証明しました。モデルは `(#name: 型)` の型と `extern` のメンバーを区別していません。V11〜V15 は、構文木のフィールドと走査を比べて見つけ、コンパイラで確かめたものです。

## 進め方

1. **`pre_evaluate_type_constants`（`src/const_type_expr.rs:1840-1909`）のループに、「現状」の最初の表の位置を足します**。
   - 型は `collect_type_const_refs`、式は `collect_expr_type_const_refs` で集めます。名前を解決するモジュールは、どの位置でも宣言があるモジュール `m` です。
   - 制約は、`c.ty`・`c.extra_args`・`ConstraintName::Function(_, Some(ty))` の `ty` を読む関数を 1 つ作り、`func.constraints`・`inst.constraints`・`class.superclasses` に使います。
   - `extern` の宣言は、`members` と `methods` の `parameters` と `result` を読みます。
   - `InstanceDecl`・`ClassDecl`・`FunctionDecl`・`ConstraintExpr` は、`..` を使わないパターンで分解し、読まないフィールドを `_` で受けます。フィールドが増えたときに、走査の漏れがコンパイルエラーになります。型を書ける宣言の一覧は、同じ走査をする `Program::has_anonymous_unions`（`src/syntax.rs:713-1015`）と照らし合わせます。
2. **契約の条件では、関数の `const` パラメーターと同じ名前の定数を集めないようにします**。
   - 手順 1 だけでは、今は受理される A1 が拒否されます。`k::<N>` の `N` は `f` の `const` パラメーターですが、走査はトップレベルの `const N` と読んで評価します。その初期化式の `Lib.A` は [GC33](GC33-type-level-constant-expressions-rejected.md) の欠陥で評価できず、`E1002` になります。A1 の `k::<N> x` を `f` の本体に書いたプログラムは、今のコンパイラでこの `E1002` になります。
   - `collect_expr_type_const_refs` に、`func.type_parameters` の名前のうち `#` で始まるものを渡します。型を複製して `bind_scoped_const_params`（`:1000`）を適用してから `collect_type_const_refs` に渡します。型検査も同じ関数で同じ名前を置き換えています（`src/polymorph.rs:3854`）。`func.body` にも同じ引数を渡します。
3. **型の名前としても見つかる定数は、評価に失敗してもエラーにしないようにします**。
   - `Grid<Row>` と `same::<Row>` の `Row` は、位置だけでは型か定数かが決まりません。走査は同じ名前の定数があれば集めるので、手順 1 だけでは A2 と A3 が拒否されます。A2 のメソッドの本体を `def` に書いたプログラムは、今のコンパイラで `E1002` になります。
   - `collect_type_const_refs` の `TypeExprKind::Apply` の引数と、`visit_expr_types` が渡す `TypeApply` の引数で、`names.named_type(module, name, span)` が `Ok` を返す名前は、`referenced` と別のリストに入れます。`[T; N]` の `N` は長さに決まっているので、これまでどおり `referenced` に入れます。
   - `referenced` を評価し終えてから、別のリストの定数を 1 つずつ評価します（`evaluate_deferred_via_subcheck` も 1 つずつ呼びます）。`Err` は捨て、値を入れません。その定数を本当に長さや定数実引数に使っていれば、型の解決が `E1005` を出します。
4. **すべての `i64`・`bool` 定数を、使う位置を調べずに評価する方法は採りません**。長さに使わない定数だけを持つ A4 と A5 が拒否されるためです。この 2 つに `def u :: [i64; LEN] -> i64` と `fn u a = a.length` を足して事前評価させると、今のコンパイラは `E1002` を出します。原因は [GC33](GC33-type-level-constant-expressions-rejected.md) の C で、GC33 を直した後の A4 と A5 の結果は確かめていません。
5. **診断のメッセージは変えません**。手順 1 の後に値のない定数が残るのは、型が `i64`・`bool` ではないとき（N5）と、手順 3 で `Err` を捨てたときだけです。`tests/fixed_arrays.rs:962-966` が今のメッセージを確かめています。
6. **回帰テストを足します**。
   - `tests/fixed_arrays.rs`（`suite_stdlib` の `fixed_arrays` モジュール）の `integer_constants_name_lengths`（`:941`）の隣に、再現 1・V1〜V6・V8〜V15・N1〜N5・A2〜A5 を置きます。複数のファイルのプログラムは `tsuzuri::analyze_modules_current` で検査します。再現 1・V1〜V6・V8〜V11 は、定数の初期化式を値のリテラルに書き換えたプログラムと `llvm::emit_target`（`llvm::Entry::Console`）の結果が一致することを、`wasm` が `false` と `true` の両方で確かめます（`tests/type_aliases.rs:47-52` と同じ方法です）。V12〜V15 は、検査が成功することを確かめます。
   - `tests/contracts.rs`（`suite_types` の `contracts` モジュール）に、再現 2・V7・A1 を置き、`analyze_modules_with_contracts` の `ContractMode::Check` と `ContractMode::Off` の両方で受理されることを確かめます。
7. **文書は変えません**。`docs/language.md:1489`・`:4264` と、`tsuzuri-docs` の `docs/types/generics.md`・`docs/types/primitive-types.md`・`docs/expressions/functions.md` の説明は、修正後の動作と一致します。プルリクエストの説明にその旨を書きます。

次のプログラムは今も受理されます。修正後も受理される必要があります（`run` の `-O0`・`-O3`・`--backend fast` と、`check --target wasm32` で確かめました）。どれも `Lib.tz` に `const A: i64 = 3` を置きます。

| 番号 | `Main.tz` | 今の出力 |
| --- | --- | --- |
| A1 | `const N: i64 = Lib.A + 1`<br>`def k<const K: i64> :: i64 -> i64`<br>`fn k x = x + K`<br>`def f<const N: i64> :: i64 -> i64`<br>`fn f x =`<br>`    @requires (k::<N> x) > 0`<br>`    x + N`<br>`Debug.print (f::<2> 1 + N)` | `7` |
| A2 | 再現 1 の `Traits.tt` も置く。<br>`const Row: i64 = Lib.A + 1`<br>`record Row { x: i64 }`<br>`record Grid<'a> { v: 'a }`<br>`record Box { w: i64 }`<br>`instance Traits.Area<Box> {`<br>`    fn area b =`<br>`        let g: Grid<Row> = Grid { v: Row { x: b.w } }`<br>`        g.v.x`<br>`}`<br>`Debug.print (Traits.Area.area (Box { w: 2 }) + Row)` | `6` |
| A3 | 再現 1 の `Traits.tt` も置く。<br>`const Row: i64 = Lib.A + 1`<br>`record Row { x: i64 }`<br>`def same<'a> :: own 'a -> 'a`<br>`fn same v = v`<br>`record Box { w: i64 }`<br>`instance Traits.Area<Box> {`<br>`    fn area b = (same::<Row> (Row { x: b.w })).x`<br>`}`<br>`Debug.print (Traits.Area.area (Box { w: 2 }) + Row)` | `6` |
| A4 | `const LEN: i64 = Lib.A + 1`<br>`Debug.print LEN` | `4` |
| A5 | `record Size { A: i64 }`<br>`const def pick :: i64 -> i64`<br>`fn pick x = { let a = Lib.A; let Lib = Size { A: x }; Lib.A + a }`<br>`const LEN: i64 = pick 3`<br>`Debug.print LEN` | `6` |

## 受け入れ条件

- [ ] 再現 1 が `18`、再現 2 が `2` を、`tsuzuri run Main.tz -O0` と `-O3` で標準エラー出力へ書き、終了コード 0 で終わります。
- [ ] V1〜V15 が、`tsuzuri run Main.tz -O0` と `-O3` で「期待する出力」の値を標準エラー出力へ書き、終了コード 0 で終わります。
- [ ] 再現 1・再現 2・V1〜V15 が、`tsuzuri check Main.tz --target wasm32` で終了コード 0 になります。
- [ ] N1〜N5 が、`tsuzuri check Main.tz` で「正しい診断」の列のコードとメッセージになり、終了コード 1 で終わります。
- [ ] A1〜A5 が、`tsuzuri run Main.tz -O0` と `-O3` で「今の出力」の値を標準エラー出力へ書き、終了コード 0 で終わります。
- [x] 「進め方」6 のテストがあり、`cargo nextest run --locked --test suite_stdlib fixed_arrays` と `cargo nextest run --locked --test suite_types contracts` が通ります。
- [x] 既存の定数と型別名のテスト `cargo nextest run --locked --test suite_frontend constants` と `cargo nextest run --locked --test suite_types type_aliases` が、期待値を変えずに通ります。
- [ ] `cargo nextest run --locked --workspace` と `node scripts/check-pr-ready.mjs` が通ります。（Lane 制約により T0/T1 対象テストのみ実行。全体検証は統合ブランチ・CI で実行）

## 実装と検証（2026-12-26）

- 実装:
  - `src/const_type_expr.rs` に `ConstPos`（`None` / `Required` / `Ambiguous`）と `TypeConstRefs`（`referenced` / `ambiguous`）、`collect_constraint_const_refs` を追加。
  - `collect_type_const_refs` と `visit_expr_types` で、`TypeExprKind::Apply` と `ExprKind::TypeApply` の引数を `ConstPos::Ambiguous` とし、`names.named_type(module, name, ty.span).is_ok()` の定数名を `ambiguous` に分けて best-effort 評価（失敗時は無視して `names.const_scalars` に入れない）に変更。
  - `collect_expr_type_const_refs` に `scoped_const_params: &[String]` を渡し、`#` で始まる関数の `const` パラメーターに `bind_scoped_const_params` を適用してトップレベル同名定数の誤収集を防止（`func.body` と `func.contracts`）。
  - `pre_evaluate_type_constants` で `ClassDecl`・`InstanceDecl`・`FunctionDecl`・`ConstraintExpr` を `..` なしで分解し、`class.superclasses`・`class.methods` の制約・`class.defaults`・`inst.constraints`・`inst.methods`・`ext.constraints`・`extern_interfaces` / `extern_classes` / `extern_categories` / `extern_protocols` のメンバー型・`func.contracts`・`ConstraintName::Function(_, Some(fn_ty))` を走査対象に追加。
  - `tests/fixed_arrays.rs` に `gd86_pre_evaluates_computed_consts_in_instances_classes_constraints_and_externs`（再現 1、V1〜V6、V8〜V15、N1〜N5、A2〜A5）を追加。
  - `tests/contracts.rs` に `gd86_contracts_pre_evaluate_computed_consts_and_respect_const_params`（再現 2、V7、A1、`ContractMode::Check` と `ContractMode::Off`）を追加。
- 検証:
  - `cargo fmt --all -- --check`: 通過
  - `cargo clippy --locked --workspace --lib --bins -- -D warnings`: 通過
  - `cargo nextest run --locked --test suite_stdlib -E 'test(fixed_arrays::)'`: 24 passed, 375 skipped（0 failed）
  - `cargo nextest run --locked --test suite_types -E 'test(contracts::) | test(type_aliases::)'`: 44 passed, 594 skipped（0 failed）
  - `cargo nextest run --locked --test suite_frontend -E 'test(constants::)'`: 39 passed, 608 skipped（0 failed）
  - 備考: CLI 手動実行、`cargo nextest run --workspace`、`node scripts/check-pr-ready.mjs` は Lane 方針により統合・CI へ委譲。
- 文書: `docs/language.md:1489`・`:4264` および `tsuzuri-docs`（`docs/types/generics.md`・`docs/types/primitive-types.md`・`docs/expressions/functions.md`）は修正後の動作と既に一致しているため変更なし。
- 変更ファイル: `src/const_type_expr.rs`, `tests/fixed_arrays.rs`, `tests/contracts.rs`, `_features/_completed/GD86-computed-const-in-instance-method-or-contract-type.md`

## 対象外

- 初期化式に修飾した名前を使う定数（`const SIDE: i64 = Lib.A + 1`）を長さに使うプログラムは、どの位置に書いても [GC33](GC33-type-level-constant-expressions-rejected.md) を直すまで拒否されます。どちらを先に直してもかまいません。
- 型別名の右辺の定数名が使う側のモジュールで解決される欠陥は [GD82](_completed/GD82-type-alias-length-constant-resolved-in-using-module.md)、型の中の式の選ばれない分岐の評価は [GC33](GC33-type-level-constant-expressions-rejected.md)、`Simd.alignr` の位置の引数の選ばれない分岐の評価は [GD97](GD97-simd-alignr-offset-folder-evaluates-both-operands.md)、値の位置と型の位置で定数の値が違う欠陥は [GC24](_completed/GC24-type-level-const-comparisons-evaluated-at-64-bits.md) で扱います。GC24 は値を計算する `fast_eval_expr` を、このチケットは評価する定数を集める走査を変えるので、どちらを先に直してもかまいません。
- 定数と同じ名前のローカル変数がある本体で、型の位置の名前が定数を指す動作は [GD99](GD99-local-shadows-constant-in-type-position.md) で扱います。
- COM と Objective-C のメンバーに `[i32; 4]` を直接書いた型は、長さがリテラルでも `E1008` で、修正後も拒否されます。
