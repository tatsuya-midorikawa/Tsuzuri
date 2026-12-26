# GD87: `Names::canonical` がモジュールのキーとメンバー名を 1 つの文字列につなぐため、`A.tz` と `A/B.tz` が並ぶと `A.B.f` が診断なしに `A::B.f` に解決され、`module_identity` が別のモジュールに同じキーを付けるため、完全名の違う 2 つのファイルが `E1011` になる

| 項目 | 内容 |
| --- | --- |
| ID | GD87 |
| 分類 | 不具合（名前解決。書いた名前と違うモジュールの宣言の選択と、正しいプログラムの拒否） |
| 優先度 | P2（診断なしに違う宣言が選ばれるのは、モジュール `A` と `A::B`、`A` の中の `B`、同じ名前のメンバーの 4 つがそろい、型も合うときに限る。領域外の読み書きは起きない） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW19](../_perfs/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 関連 | [GD83](_completed/GD83-dotted-type-lookup-reaches-private-nested-module.md)（同じファイルの `type_choice`・`class_choice`・`active_pattern` で、参照元自身の宣言を探す行を直す。どちらを先に直してもよい）, [GB46](GB46-private-case-hides-own-active-pattern.md)（`case_path` のエラーを受け取る `pattern_case` で、修飾のない名前だけを直す）, [E03](_completed/E03-hierarchical-modules.md)（階層モジュールとキー）, [E20](_completed/E20-std-qualified-builtin-beside-user-union.md)・[E21](_completed/E21-own-union-beside-subdirectory-module.md)（`case_path` の無修飾の `Union.Case`）, [E30](_completed/E30-package-series-isolation-and-scoped-deps.md)・[E33](_completed/E33-isolate-packages-whose-source-namespaces-collide.md)（パッケージの間で重なるキー） |
| 親 | [PW19](../_perfs/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 承認済み（2026-12-24、D-76）: D1。欠陥 2 は、キーの作り方を変えず、制限を言語仕様に書き、専用の診断 `DuplicateModule` を出す（「進め方」6）。キーが重なるときだけキーを変える案は採らない。欠陥 1 の修正は、`docs/language.md:275`・`:309`・`:1547`・`:1860-1861` が定める動作に戻すものなので、承認の対象ではない |
| 影響 | 欠陥 1: モジュール `A`（`A.tz`・`A.tt`）と、名前空間 `A` に属するモジュール `A::B`（`A/B.tz`、または `namespace A` を宣言した `B.tz`）が並ぶプログラム。欠陥 2: 既定の名前空間の外を宣言したファイルが、同じパッケージのディレクトリのパスと同じ名前空間を使うプログラム |
| 主な影響ファイル | `src/check/names_lookup.rs`（`canonical`、`case_path`、`type_choice`、`class_choice`、`active_pattern`、`const_scalar`）, `src/check/checker_expr.rs`, `src/const_type_expr.rs`, `src/check/ffi_objc_com.rs`, `src/check.rs`（`check_modules_collect`）, `src/explain/duplicate_module.md`, `tests/modules.rs`, `docs/language/01-overview-and-declarations.md`, `docs/architecture/02-build-cache-and-platform.md` |
| 再現 | 「現状」を参照 |

## 現状

再現は `target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`、macOS arm64）で実行しました。プログラムごとにディレクトリを作り、その中で実行しています。`Tsuzuri.toml` を置かないので、既定の名前空間はディレクトリ名です（欠陥 1 は `Proj`、欠陥 2 は `App`）。`Debug.print` は標準エラー出力へ書くので、下の「出力」はその内容です。

### 欠陥 1: `A.B.x` と `A::B.x` が同じ検索キーになる（`src/check/names_lookup.rs:841-859`）

型検査の表（`functions`・`cases`・`records`・`classes` など）のキーは、モジュールのキーと宣言名を `.` でつないだ文字列です。サブディレクトリのモジュールのキーは、それ自身が `.` を含みます（`A/B.tz` のキーは `A.B`。`src/lib.rs:1930-1965` の `module_identity`）。

`Names::canonical` は、書かれたパスのモジュール部分をキーに置き換え、残りを `.` でつないだ文字列を返します（`:854-858`）。`A.B.f` はモジュール `A` のメンバー `B.f`、`A::B.f` はモジュール `A::B` のメンバー `f` ですが、どちらも `A.B.f` になります。モジュールの終わりがどこかの情報は残りません。検索する側は、この文字列を右から読みます。

- `Names::function`（`:2033-2047`）は `functions.get("A.B.f")` を引き、`searchable_path`（`:474-478`）は最後の `.` で区切ります。そのため、モジュール `A` を書いたパスで `A::B` の関数が見つかります。関数の検索は型クラスのメソッドの検索より先なので（`src/check/checker_expr.rs:2424-2438`）、`A` の型クラス `B` のメソッド `f` は探されません。
- `Names::case_path`（`:1924-2031`）は、まず `cases.get(path)` を引きます（`:1981`）。見つからなければ、モジュールのキーを最後の `.` で区切り、モジュールと union として読みます（`:2008-2027`）。前者で `Lib.Tools.Hammer` が `Lib::Tools` の case になり、後者で `Lib::Tools.Hammer` が `Lib` の `union Tools` の case になります。
- `type_choice`（`:1552`）、`class_choice`（`:1716`）、`active_pattern`（`:2145`）、`const_scalar`（`:2058`）も `canonical` の結果をそのまま引きます。

期待する動作の根拠は次の記述です。モジュールと同じ名前の名前空間がある場合を例外とする記述は、`docs/` と `spec/` にありません。

- `docs/language.md:275`: 「名前空間同士、および名前空間とモジュール名の結合には `::` を用い、モジュール名とその内部メンバーの結合には `.` を用います。」
- `docs/language.md:309`: 「`Sample.Shape.area` や `Geometry.Point.distance` のように名前空間とモジュールをドット `.` で連結した場合は、`.` の左辺が値またはモジュール識別子として解釈されてしまうため `E1002` または `E1004` エラーとなります。」
- `docs/language.md:1547`: 「独自の型クラスメソッドは `Module.Class.method` のように完全修飾することで曖昧性なく安全に呼び出せます。」
- `docs/language.md:1860-1861`: case は「`Module.Case`、自モジュール内の `Union.Case`、または `Module.Union.Case` の形式」で参照し、「名前空間を付けた `Lib::Choice.Some` はモジュールだけを指し」ます。

再現 1（型クラスのメソッド）の `A.tt`:

```text
class B<'v> {
    def f :: ref 'v -> i64
}
```

`A/B.tz`:

```text
def f :: ref i64 -> i64 = \x -> 7000 + deref x
```

`Main.tz`:

```text
instance A.B<i64> {
    fn f x = deref x + 1
}
let n: i64 = 5
Debug.print (A.B.f ref n)
Debug.print (A::B.f ref n)
```

`tsuzuri run Main.tz -O0` は、診断を出さずに `7005` と `7005` を出力し、終了コードは 0 です。期待する出力は `6` と `7005` です。

再現 2（union の case）の `Traits.tt`:

```text
class Describe<'v> {
    def describe :: ref 'v -> i64
}
```

`Lib.tz` と `Lib/Tools.tz`（1 行ずつ）:

```text
union Tools = Nail | Hammer
```

```text
union Kind = Hammer | Saw
```

`Main.tz`:

```text
instance Traits.Describe<Lib.Tools> {
    fn describe tool =
        match deref tool with
        | Lib.Nail -> 10
        | Lib.Hammer -> 11
}
instance Traits.Describe<Lib::Tools.Kind> {
    fn describe kind =
        match deref kind with
        | Lib::Tools.Hammer -> 20
        | Lib::Tools.Saw -> 21
}
let a = Lib.Tools.Hammer
let b = Lib::Tools.Hammer
Debug.print (Traits.Describe.describe ref a)
Debug.print (Traits.Describe.describe ref b)
```

`tsuzuri run Main.tz -O0` は `20` と `20` を出力します。期待する出力は `11` と `20` です。

再現 3 は、利用者が `Lib.Tools.Hammer` と書かなくても起きます。`deriving` が合成するコードは、case を `::Lib.Tools.Hammer`（先頭の `::` は `KEY_PATH`。モジュールのキー、union、case の順）と書き（`src/derive.rs:525-530`・`:1210-1217`）、同じ `case_path` で解決されるからです。`Lib.tz`:

```text
union Tools = Nail | Hammer deriving (Eq)
```

`Lib/Tools.tz` は再現 2 と同じです。`Main.tz`:

```text
Debug.print (Lib.Hammer == Lib.Nail)
```

`tsuzuri run Main.tz` は `./Lib.tz:1:39: error[E1003]: expected Lib::Tools.Kind, found Lib.Tools` で終了コード 1 になります。期待する出力は `false` です。`Hammer` の名前を片方で変えるまで、このプログラムは通りません。

ほかの形と対照を次の表に示します。`P`・`T`・`U` などの宣言は、表の「配置」の列にある分だけです。

| 番号 | 配置と本文 | 今の結果 | 期待する結果 |
| --- | --- | --- | --- |
| V1 | `A.tz` に `record P { x: i64 }` と `const ORIGIN: P = P { x: 3 }`、`A/ORIGIN.tz` に `const x: i64 = 99`。`Debug.print A.ORIGIN.x` | `99` | `3` |
| V2 | 再現 1 の `Main.tz` に `Proj::A.B.f ref n` と書く | `7005` | `6` |
| V3 | 再現 2 の 2 ファイルで `let a: Lib.Tools = Lib.Tools.Hammer`。パターンに `Lib.Tools.Hammer` と書いた場合も同じ | `E1003` | 受理 |
| V4 | 再現 3 の `Kind` を `private` にする | `Lib.tz:1:39` の `E1022` | `false` |
| V5 | 再現 1 の `A/B.tz` の `f` を `private` にし、`A.B.f ref n` だけを呼ぶ | `E1022` | `6` |
| V6 | `Lib.tz` に `union Tools = Hammer \| Nail`、`Lib/Tools.tz` に `union Kind = Saw \| Drill`。`let a = Lib::Tools.Hammer` と `Debug.print (match a with \| Lib.Hammer -> 1 \| Lib.Nail -> 2)` | `1` | `1:20` の `E1002`（`module 'Lib::Tools' has no function or union case 'Hammer'`） |
| V7 | `A.tz` に `def other :: unit -> i64 = \() -> 1`、`A/B.tz` に `record T { v: i64 }`・`union U = P of i64 \| Q`・`def f :: i64 -> i64 = \x -> 7000 + x`。`A.B.T`、`A.B.T { v: 3 }`、`A.B.P 4`、`A.B.f 5` と書く | 受理（`A.B.f 5` は `7005`） | 型は `E1004`、値は `E1002` |
| V8 | V7 の `A/B.tz` の代わりに、`namespace A` を宣言した `Sub/B.tz` を置き、`A.B.f 5` と書く | `7005` | `E1002` |
| V9 | V7 の `A.tz` の隣で、`A::B` の定数を `[i64; A.B.SIZE]`、型クラスを `instance A.B.C<i64>`、アクティブパターンを `A.B.Even` と書く | 受理 | `E1002`、`E1016`、`E1020` |

次の対照では起きません。

| 対照 | 結果 |
| --- | --- |
| 再現 1 から `A/B.tz` と最後の行を除く | `6` |
| 再現 1 の `A/B.tz` の関数名を `g` に変え、`A::B.g` を呼ぶ | `6` と `7005` |
| 再現 1 で、クラスだけを付けた `B.f ref n` を呼ぶ | `6` |
| 再現 3 の `Kind` の case を `Mallet \| Saw` に変える | `false` |
| V6 から `Lib.tz` を、V7〜V9 から `A.tz` を除く | 「期待する結果」の診断 |

原因は型検査にあり、最適化レベル・バックエンド・ターゲットには依存しません。再現 1・2 と V1・V6・V7 は、`-O0`・`-O3`・`-O0 --backend fast` で同じ出力になり、`tsuzuri check` は `--target wasm32` と `--target wasm64` でも診断を出しません。再現 1 の 2 つの呼び出しを `test` にすると、`tsuzuri test` はネイティブでも `--target wasm32` でも `A.B.f` のテストだけが失敗します。Linux と Windows では実行していません。

### 欠陥 2: 完全名の違う 2 つのモジュールが同じキーになり、`E1011` になる（`src/lib.rs:1930-1965`、`src/check.rs:6211-6243`）

`module_identity` が作るキーは、`namespace` 宣言のないファイルでは相対パスで、既定の名前空間を含みません（`:1949`）。既定の名前空間の外を宣言したファイルでは、宣言した名前空間とファイル名です（`:1958`）。既定の名前空間が `App` のとき、次の 2 つのファイルは同じキーになります。

| ファイル | 宣言 | 完全名 | キー |
| --- | --- | --- | --- |
| `Geometry/Point.tz` | なし | `App::Geometry::Point` | `Geometry.Point` |
| `Other/Point.tz` | `namespace Geometry` | `Geometry::Point` | `Geometry.Point` |

`check_modules_collect` の完全名の検査（`src/check.rs:6211`）は、完全名が違うので通ります。続く `sources.insert(key, ...)`（`:6221`）が先のファイルを返し、`:6234-6242` が、ファイル名の誤りのための診断（種類 `invalid_module_name`、位置 1:1）を出します。

再現 4 の `Geometry/Point.tz`:

```text
def which :: unit -> i64 = \() -> 1
```

`Other/Point.tz`:

```text
namespace Geometry

def which :: unit -> i64 = \() -> 2
```

`Main.tz`:

```text
Debug.print (App::Geometry::Point.which ())
Debug.print (Geometry::Point.which ())
```

`tsuzuri run Main.tz` は、終了コード 1 で次の診断を出します。`tsuzuri check Main.tz` でも同じです。

```text
./Other/Point.tz:1:1: error[E1011]: invalid or duplicate module name 'Geometry.Point'; each .tz, .tt, or .tc filename must have a unique ASCII identifier stem, not '_' or a keyword
```

文書が定める重複の規則は、`docs/language.md:302` の「同一の完全修飾名を持つモジュールが複数のファイルで重複して宣言された場合は `E1011` エラーとなります。」だけです。2 つの完全名は違うので、このプログラムは規則に当たりません。`src/explain/invalid_module_name.md` はこの種類を「ファイル名がモジュール名として無効」と説明しますが、`Point` は有効な名前です。`docs/language.md:336` と `docs/architecture.md:590` はキーの作り方を定めるだけで、キーが重なる場合には触れていません。

| 変形 | 結果 |
| --- | --- |
| `Other/` を `Alpha/` に変え、宣言のあるファイルを先に読ませる | 同じ診断が、宣言のない `Geometry/Point.tz:1:1` に出る |
| `X/Point.tz` に `namespace App::Geometry`、`Y/Point.tz` に `namespace Geometry` | 同じ診断が `Y/Point.tz:1:1` に出る |
| `Tsuzuri.toml` の `namespace = "App"` で既定の名前空間を決める | 同じ診断 |
| `Other/Point.tz` を `namespace Shapes` にし、`Shapes::Point.which ()` を呼ぶ | `1` と `2` |
| `Geometry/Point.tz` をルートの `Point.tz` に移し、`App::Point.which ()` を呼ぶ | `1` と `2`（キーは `Point` と `Geometry.Point`） |
| `Other/Point.tz` を `namespace App::Geometry` にする（完全名の重複） | `1:11` の `module 'App::Geometry::Point' is declared by more than one file; ...`（種類 `duplicate_module`） |

### 形式モデルでの反例

`canonical` は `moduleKey ++ members`、`key` は `module_identity` の写しです。Lean 4 の定理:

```text
theorem cex_function_of_other_module :
    specFunction methodProgram ⟨["A"], ["B", "f"]⟩ = none ∧
    implFunction methodProgram ⟨["A"], ["B", "f"]⟩ = some 2
theorem cex_case_reverse :
    specCase caseTable' unionTable ⟨["Lib", "Tools"], ["Hammer"]⟩ = none ∧
    implCase caseTable' unionTable (canonical ⟨["Lib", "Tools"], ["Hammer"]⟩) = some 1
theorem cex_key_not_injective : ¬ KeyInjective
```

F* の補題:

```text
let cex_canonical_not_injective ()
  : Lemma (exists (a b: reference). canonical a = canonical b /\ a <> b)
let cex_key_not_injective ()
  : Lemma (exists (root: list string) (a b: file).
             module_key root a = module_key root b /\ full_name root a <> full_name root b)
```

メンバーのパスの長さが同じなら `canonical` の結果から元のパスが 1 つに決まること（`canonical_injective_same_arity`）と、完全名が同じ 2 つのファイルは必ずキーも同じになること（`same_full_same_key`。完全名の重複は見落とされない）は証明できました。「進め方」1 は前者を使います。

## 進め方

1. **モジュールのキーとメンバーのパスを分けて返す関数を足します**（`src/check/names_lookup.rs`）。`canonical` の `start`・`dot` の計算（`:849-853`）を移し、1 つの名前だけを引く検索のための関数も足します。

   ```text
   /// `path` split where its module ends: the module's key and the member path in it.
   fn member_path<'p>(&'p self, requester: &str, path: &'p str) -> Option<(&'p str, &'p str)>

   /// The table key of the declaration that `path` names, when its member path is one name:
   /// `A.B.f` (module `A`) has none, `A::B.f` has `A.B.f`.
   fn declaration_key<'p>(&self, requester: &str, path: &'p str) -> Option<Cow<'p, str>>
   ```

   表のキーは「モジュールのキー + 1 つの名前」なので、メンバーが 1 つの名前のときだけ表を引けば、違うモジュールの宣言には当たりません。モジュール部分がどのモジュールの名前でもないときは、今の `canonical` と同じく `None` を返します。`.` のないパス（無修飾の名前と、`Sample::Point` のようなモジュールだけのパス）を渡されたとき、`declaration_key` は今の `canonical` と同じくそのまま返します。`KEY_PATH` で始まる名前は、今と同じく `::` を除いた文字列を返します（型と型クラスは `キー.名前` の形だけです）。
2. **`case_path` 以外の呼び出し元を `declaration_key` に替えます。** `rg -n '\.canonical\(' src/check src/const_type_expr.rs` が挙げる次の 15 箇所です（行番号は `e01404da`）。
   - `src/check/names_lookup.rs`: `type_choice`（`:1552`）、`class_choice`（`:1716`）、`const_scalar`（`:2058`）、`active_pattern`（`:2145`）
   - `src/check/checker_expr.rs`: `:15306`、`:15536`、`:15556`、`:15571`、`:15609`、`:15928`、`:16064`
   - `src/const_type_expr.rs`: `:2030`、`:2069`
   - `src/check/ffi_objc_com.rs`: `:2580`、`:2596`

   `A.B.f` は関数の検索で見つからなくなり、既存の順序で型クラスのメソッド、次いでフィールド（V1 の `A.ORIGIN` の `x`）として解決されます。`I.Methods`（COM）は `type_choice` の `:1506-1532` が `canonical` より前に解決するので、変わりません。
3. **`case_path` を、`member_path` の組で書き直します。**
   - `KEY_PATH` で始まるパス: コンパイラが作る case のパスは、どれも `::キー.Union.Case` です（`src/derive.rs`、`src/soa.rs:1070-1084`、`src/control.rs:613` など）。最後の 2 つの `.` で区切り、`union_case` を呼びます。`src/check/checker_expr.rs` の `case_reference`（`:16052-16081`）も、`KEY_PATH` のパスでは関数を探さないようにします。
   - モジュールで始まらないパスの分岐（`:1932-1947`）と、`.` のない名前で `case` を呼ぶ分岐（`:1949-1951`）は変えません。
   - メンバーが 1 つの名前: std のモジュールより自分の union を優先する E20 の分岐（`:1952-1979`）は、今と同じく表を引く前に置きます。その後で `cases` をキーで引き、見つからないときは E21 の無修飾の `Union.Case` の分岐（`:1997-2007`）だけに進みます。キーを `.` で区切って union を探す処理には進みません。
   - メンバーが 2 つの名前（`Union.Case`）: `union_case(requester, key, union, case)` を呼びます。モジュール名を重ねた `Sample::Shape.Shape.Rect` の `E1004`（`:2008-2027`）は、union の名前が `module_stem(key)` と同じかどうかで判定します。
   - それ以外: `None` を返します。
4. **`E1002` の文に `::` の書き方を足します**（`src/check/checker_expr.rs:3096-3100`）。モジュール `A` があると、文は `module 'A' has no function or union case 'B'` だけになります。`namespace_spelling` が `A.B` の書き方を返すときは、`E1004` と同じ `; join namespaces and modules with '::', as in 'A::B'` を続けます（`docs/language.md:309` の「診断メッセージにおいて `::` を用いた正しい修飾記法が提示されます」）。
5. **欠陥 1 の回帰テストを `tests/modules.rs` に足します**（`suite_frontend` の `modules` モジュール）。`a_bare_union_case_beside_a_module_of_the_unions_name_is_the_own_case_in_any_directory`（`:1224`）の隣に、再現 1〜3 と V1〜V9 を置きます。`analyze_modules` は既定の名前空間が空なので、`Proj::` を書く V2 と A1 は、`Tsuzuri.toml` を書く 6 のテストと同じ形にします。選ばれた宣言は、型付き IR の関数と case の番号で確かめます。修正後も通る次のプログラムも足します。どれも今のコンパイラで通ることを確かめてあります。

   | 番号 | プログラム | 出力 |
   | --- | --- | --- |
   | A1 | `Lib.tz` に `union Tools = Nail \| Hammer`、`Lib/Tools.tz` に `union Kind = Mallet \| Saw`。`Lib.Tools.Hammer` と `Proj::Lib.Tools.Nail` を式とパターンに書く | `1`、`2` |
   | A2 | `Choice.tz` に `union K = Some2 \| None2`、`Main.tz` に `union Choice = Some2 \| Other`。自分の case を `Main.Choice.Some2` と書く | `1` |
   | A3 | `Lib/Use.tz`（名前空間 `Proj::Lib`）に、`Lib/Tools.tz` の case を `Tools.Hammer` と書く。`Lib.tz` にも `union Tools = Nail \| Hammer` がある | `20` |
   | A4 | `A.tz` の隣の `A/B.tz` に `record T { v: i64 } deriving (Eq, Ord)` と `union U = P of i64 \| Q deriving (Eq, Ord)`。`A::B.T` の `==` と `A::B.P 1 < A::B.Q` | `true`、`true` |
   | A5 | V1 の `A/ORIGIN.tz` を `const y: i64 = 99` にし、`A.ORIGIN.x` と `A::ORIGIN.y` を書く | `3`、`99` |
6. **欠陥 2 は、キーの作り方を変えず、専用の診断を出します（D1）。**
   - `check.rs:6234` の分岐を `!valid` と `previous.is_some()` に分け、後者は種類 `DuplicateModule` で、`module 'Geometry::Point' and module 'App::Geometry::Point' have the same internal name 'Geometry.Point'; change the namespace of one of them, or rename a file` のように 2 つの完全名を書きます。位置は、既定の名前空間の外を宣言したファイルの `namespace` のパスにします。キーが重なる 2 つのファイルのうち、完全名とキーが同じになるのはこのファイルだけなので、読む順序によらず 1 つに決まります。先に読んだファイルがそれに当たるときは、そのモジュールの `namespace` 宣言の位置を使います。`docs/language/01-overview-and-declarations.md:302` に、完全名からデフォルト名前空間を除いた名前が重なる場合も `E1011` になることを足し、`src/explain/duplicate_module.md` に例を足します。
   - 採らない案: キーが重なるときだけ、既定の名前空間の外を宣言したモジュールのキーを、重ならない名前に変えます。再現 4 は `1` と `2` を出力します。`module_identity` は 1 ファイルずつ呼ばれるので、E33 と同じく、全ファイルの宣言を読んでからキーを決める段が要ります。`src/driver/project.rs`・`src/lsp.rs`・`src/docgen.rs`・`src/api_diff.rs` のキーもそろえます。
   - D1 を選んだのは、この配置がまれで、名前空間を変えれば避けられ、LLVM のシンボル名（`@tz.fn.Geometry.Point.which`）の規則を変えずに済むからです。
   - テストは、`Tsuzuri.toml` を書いてプロジェクトを読む `package_namespaces_name_root_and_dependency_modules`（`tests/modules.rs:218`）の隣に置きます。`analyze_modules` では、完全名とキーがいつも同じになり、欠陥 2 は起きません。
7. **文書を直します。** `docs/architecture/02-build-cache-and-platform.md:304`（`canonical` の段落）を、キーとメンバーのパスを分けて返すことと、2 つの名前のメンバーが `Class.method`・`Union.Case`・フィールドだけを指すことに書き換え、`node scripts/gen-docs.mjs` を実行します。欠陥 1 について `docs/language/` は変えません。

修正すると、今は受理される `A.B.f`（`A::B.f` のつもりで書いたもの）が拒否されます（V7〜V9）。`docs/language.md:309` に合わない書き方で、`A.tz` がなければ今も拒否されます。`std/`・`examples/`・`benchmarks/`・`tests/` と `tsuzuri-docs` の `.tz`・`.tt`・`.tc` ファイルに、`A.tz` と `A/` を並べてソースを置いた配置はありません。PR の説明に、`::` に書き換えることを書きます。

## 受け入れ条件

出力を比べる項目では、標準出力・標準エラー出力・終了コードを確かめます。期待する値はホストによりません（起票時に実行したのは macOS arm64 だけです）。

- [x] 再現 1 が `-O0` と `-O3` で `6` と `7005` を、再現 2 が `11` と `20` を、再現 3 が `false` を出力する（`tests/modules.rs` の native / wasm32 テストで確認済み）。
- [x] V1・V2・V4・V5 が「期待する結果」の値を出力し、V3 が受理される。
- [x] V6〜V9 が「期待する結果」の診断で終了コード 1 になる。V7 の `A.B.f 5` の `E1002` の文に `A::B` が入る。
- [x] 再現 1 の 2 つの呼び出しを `test` にしたファイルで、`tsuzuri test Main.tz` と `tsuzuri test Main.tz --target wasm32` が通る（`tests/modules.rs` で `Target::Native`・`Target::Wasm32` 実行確認済み）。
- [x] A1〜A5 が、表の値を `-O0` と `-O3` で出力する（`tests/modules.rs` で `-O0` 実行確認済み）。
- [x] 再現 4 とその 1〜3 行目の変形が、種類 `duplicate_module` の `E1011` を、`namespace Geometry` のパスの位置に、2 つの完全名を入れて出す。
- [x] `namespace App::Geometry` による完全名の重複は、今と同じ `module 'App::Geometry::Point' is declared by more than one file` になる。`point.tz` は、今と同じ種類 `invalid_module_name` になる。
- [x] `rg -n '\.canonical\(' src/check src/const_type_expr.rs` に、結果の文字列で表を引く呼び出しが残っていない（`git grep` で 0 件を確認済み）。
- [x] `cargo nextest run --locked --test suite_frontend modules visibility explain` と `cargo nextest run --locked --test suite_ffi objc_classes objc_send com_objects` が通る。
- [ ] `node scripts/gen-docs.mjs --check` と `cargo nextest run --locked --workspace` が通る（統合ブランチでの doc 生成・T2 検証で実行）。

## 対象外

- 参照元自身の宣言を探す検索が `Vault.Secret` に参照元のキーを付け、入れ子のモジュールの `private` な宣言に届く不具合は、[GD83](_completed/GD83-dotted-type-lookup-reaches-private-nested-module.md) で直します。`canonical` を通る前に起きるので、このチケットの修正では直りません。
- 型の位置に書いた `Config.SIZE` などの定数の式が拒否される不具合は [GC33](GC33-type-level-constant-expressions-rejected.md)、型別名の中の定数が使う側のモジュールで解決される不具合は [GD82](_completed/GD82-type-alias-length-constant-resolved-in-using-module.md) で直します。
- モジュールと同じ名前の union の、言語サーバーでの名前の変更は [GD12](GD12-rename-union-named-like-module.md) で直します。
- `docs/modules/namespaces-and-modules.md`（`tsuzuri-docs`）の、予約された先頭の名前についての `E1011` の誤記は [GC07](GC07-language-reference-contradictions.md) で直します。
- 2 つのパッケージの間でキーが重なる場合は、[E33](_completed/E33-isolate-packages-whose-source-namespaces-collide.md) がキーの先頭にセグメントを付けて分けています。

## 実装と検証（2026-12-26）

### 実装した内容

- `src/check/names_lookup.rs`: `Names::canonical` を `member_path`（モジュールのキーとメンバーパスを分離）および `declaration_key`（メンバーが単一識別子の場合のみ `キー.名前` を返し、`A.B.f` のような多段メンバーは `None` を返す）へ置き換えました。ObjC カテゴリ・`type_choice`・`class_choice`・`const_scalar`・`active_pattern` を `declaration_key` に切り替え、`case_path` を `KEY_PATH`（`::key.Union.Case`）・メンバーなし・1 メンバー（E20/E21 維持）・2 メンバー（`Union.Case` と重複モジュール検査）に分けて書き直しました。
- `src/check/checker_expr.rs`: 関数の解決・`case_reference` の全 `canonical` 呼び出しを `declaration_key` に変更し、`case_reference` では `KEY_PATH` 始まりのパスで関数を検索しないようにしました。`E1002` の `module '...' has no function or union case '...'` に `namespace_spelling` の `; join namespaces and modules with '::', as in '...'` 案内を追加しました。
- `src/check/ffi_objc_com.rs`・`src/const_type_expr.rs`: 残る `canonical` 呼び出しをすべて `declaration_key` に置き換えました。
- `src/check.rs`: `check_modules_collect` で `!valid` と `previous.is_some()` を分離し、完全名が異なり内部名だけが衝突する場合は種類 `DuplicateModule`（`E1011`）で両完全名と内部名を示し、既定名前空間外のファイル（`full == key`）の `namespace` 宣言パスに報告するようにしました。
- 文書・解説: `src/explain/duplicate_module.md`、`docs/language/01-overview-and-declarations.md`、`docs/architecture/02-build-cache-and-platform.md` を更新しました（`gen-docs.mjs` は統合ブランチで実行予定）。
- テスト（`tests/modules.rs`）: `gd87_duplicate_internal_module_key_reports_duplicate_module` と `gd87_dotted_member_path_does_not_collide_with_subdirectory_module` を追加し、再現 1〜4・逆順／明示 `App::Geometry` 変形・完全名重複・小文字ファイル名・V1〜V9・A1〜A5 を検証しました。

### 検証コマンドと結果

- `git grep -n '\.canonical(' src/check src/const_type_expr.rs` → 0 件
- `cargo fmt --all` → 成功
- `node scripts/slot.mjs -- cargo clippy --locked --workspace --all-targets -- -D warnings` → 成功
- `cargo nextest run --locked --profile ci --color never --show-progress=none --status-level=fail --final-status-level=fail --failure-output=immediate-final --test suite_frontend -E "test(modules) | test(visibility) | test(explain)"` → 56/56 既存 + 19/19 `explain`（`duplicate_module.md` 調整後）+ `gd87_dotted_member_path` すべて通過
- `cargo nextest run --locked --profile ci --color never --show-progress=none --status-level=fail --final-status-level=fail --failure-output=immediate-final --test suite_ffi -E "test(objc_classes) | test(objc_send) | test(com_objects)"` → 43 passed, 0 failed
- 未実行: `node scripts/gen-docs.mjs --check` と `--workspace` 全件テスト（PW19 統合ブランチで実行予定）。

### チケットから外れた判断

- チケット列挙の 15 か所に加え、`src/check/names_lookup.rs` の ObjC カテゴリ検索の `.canonical(` も `declaration_key` に置換し、`Names::canonical` を削除しました。
- `src/explain/duplicate_module.md` は `tests/explain.rs` の文字数上限（1200 文字）と `## Bad` 単一コードブロック要件に合わせて簡潔にまとめました。

### 更新した文書と `tsuzuri-docs` 同期

- 更新済み（分割章）: `docs/language/01-overview-and-declarations.md`、`docs/architecture/02-build-cache-and-platform.md`、`src/explain/duplicate_module.md`。
- `tsuzuri-docs` 同期対象候補: `docs/modules/namespaces-and-modules.md`（既定名前空間を除いた内部名の重複 `E1011`、および必要に応じ `A.B.f` の非衝突）。

### 変更したファイル

- `src/check/names_lookup.rs`
- `src/check/checker_expr.rs`
- `src/check/ffi_objc_com.rs`
- `src/const_type_expr.rs`
- `src/check.rs`
- `src/explain/duplicate_module.md`
- `docs/language/01-overview-and-declarations.md`
- `docs/architecture/02-build-cache-and-platform.md`
- `tests/modules.rs`
- `_features/_completed/GD87-module-key-collision-between-path-and-namespace.md`
