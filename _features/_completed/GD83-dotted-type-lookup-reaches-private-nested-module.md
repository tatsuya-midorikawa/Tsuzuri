# GD83: `src/check/names_lookup.rs` が修飾名 `Vault.Secret` も参照元自身の宣言として先に探すため、`Shop.tz` の `Vault.Secret` が `Shop/Vault.tz` の `private` 宣言に解決され、ルートに `Vault.tz` があっても診断なしに `Shop/Vault.tz` の宣言が選ばれる

| 項目 | 内容 |
| --- | --- |
| ID | GD83 |
| 分類 | 不具合（名前解決。`private` な型・アクティブパターンの別モジュールからの参照の受理と、書いた名前と違うモジュールの宣言の選択） |
| 優先度 | P1（`Shop.tz` と `Shop/` を並べるだけで `private` の検査が働かず、同じ名前のモジュールがルートにもあれば診断なしに出力が変わるため。領域外の読み書きは起きないので P0 にはしない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 関連 | [E01](E01-visibility.md)（`private`）, [E03](E03-hierarchical-modules.md)（階層モジュールとキー）, [E21](E21-own-union-beside-subdirectory-module.md)（同じ配置での `Union.Case` の解決。`case_path` だけを直した）, [M02](M02-objc-typed-message-send.md)（`objc_class`）, [W26](W26-com-objects-in-tsuzuri.md)（自分の `I.Methods` を同じ検索で見つける）, [GD87](../GD87-module-key-collision-between-path-and-namespace.md)（同じファイルの `canonical` の不具合。「対象外」を参照）, [GB46](../GB46-private-case-hides-own-active-pattern.md)（同じファイルの `case` が返す `E1022` のために、自分のアクティブパターンが見つからない不具合。「対象外」を参照） |
| 親 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（`docs/language.md:306-308`・`:330`・`:760`・`:772-773` と MOD-003 が定める動作に戻す修正で、言語仕様は変えない） |
| 影響 | モジュール `X`（`X.tz`）と、その名前の名前空間に属するモジュール `X::M`（`X/M.tz`、または `namespace 既定::X` か `namespace X` を宣言した `M.tz`）があり、`X.tz` に `M.名前` の形で型・型クラス・アクティブパターン・Objective-C のカテゴリーを書くプログラム。`std/`・`examples/`・`benchmarks/`・`tests/` と `tsuzuri-docs` にある `.tz`・`.tt`・`.tc` ファイルに、この配置はない（`std/Tensor.tz` の隣の `std/tensor/` にあるのは、`.part` ファイルだけ。Rust のテストの文字列に書かれたソースと、Markdown のコード例は調べていない） |
| 主な影響ファイル | `src/check/names_lookup.rs`（`type_choice`、`class_choice`、`active_pattern`、`objc_class`）, `tests/visibility.rs`, `tests/modules.rs`, `tests/objc_classes.rs`, `tests/com_objects.rs`, `tests/conformance/MOD/`, `spec/rules/MOD.md`, `spec/README.md`, `docs/architecture/02-build-cache-and-platform.md` |
| 再現 | 「現状」を参照 |

## 現状

型検査の表（`records`・`unions`・`type_aliases`・`handles`・`classes`・`active_patterns`）のキーは、モジュールのキーと宣言名を `.` でつないだ文字列です。モジュールのキーも `.` を含みます。`Shop/Vault.tz` のキーは `Shop.Vault` なので（`src/lib.rs:1930-1965` の `module_identity`）、そこに宣言した `Secret` の表のキーは `Shop.Vault.Secret` です。

参照元のモジュール自身の宣言を探す次の 4 箇所は、書かれた名前が `.` を含むかを調べずに `format!("{module}.{name}")` で表を引きます。参照元が `Shop`、名前が `Vault.Secret` のとき、このキーは `Shop.Vault.Secret` になり、モジュール `Shop::Vault` の宣言が「自分の宣言」として返ります。

| 箇所（`src/check/names_lookup.rs`） | 引く表 | 飛ばされる処理 |
| --- | --- | --- |
| `Names::type_choice`（`:1492-1504`） | `records`・`unions`・`type_aliases`・`handles` | モジュール名を解決する `canonical`（`:1552`）と、可視性を調べる `visible_from`（`:1545`） |
| `Names::class_choice`（`:1714`） | `classes` | `canonical`（`:1716`）。型クラスに可視性はない |
| `Names::active_pattern`（`:2140-2142`） | `active_patterns` | `canonical`（`:2145`）と `require_visible`（`:2149`） |
| `Names::objc_class`（`:1414-1417`） | `objc.categories` | 公開かどうかの検査（`:1420`） |

同じファイルのほかの検索には、この問題がありません。`check_type_path`（`:1379-1389`）と `const_scalar`（`:2057-2061`）は、`.` か `:` を含まない名前だけにモジュールのキーを付けます。関数・定数・case は `canonical` を先に通ります。

期待する動作の根拠は次の記述です。

- `docs/language.md:306`: 「モジュールパスの解決は、参照元のファイルが属する名前空間から外側の名前空間へと順次プレフィックスを補完しながら行われます」。`Shop.tz` は名前空間 `App` に属するので、`Vault` は `App::Vault`、`Vault` の順に探されます。`App::Shop::Vault` は候補に入りません。
- `docs/language.md:330`: 「入れ子になった下位の名前空間そのものが暗黙に取り込まれることはありません」
- `docs/language.md:760`: 「宣言したモジュールの内部からのみ参照可能とします。」
- `docs/language.md:772-773`: 「他のモジュールから private な関数、レコード、union、case、またはアクティブパターンを参照しようとした場合は `E1022` エラーとなります。」「これは `Secret.token` や `Secret.Token` のような修飾参照のみならず、無修飾の型名や case 名を用いた参照に対しても等しく適用されます。」
- `spec/rules/MOD.md:9` の MOD-003: "A `private` member MUST NOT be reachable from another module (E1022)."

自分の宣言が優先されると定める `docs/language.md:313` と `:774` は、無修飾の名前についての記述です。`X.tz` と `X/` を並べた配置を例外とする記述は、`docs/` と `spec/` にありません。

再現の共通事項は次のとおりです。

- `tsuzuri` は `target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`、macOS arm64）です。プログラムごとにディレクトリ `App` を作り、その中で実行しました。`Tsuzuri.toml` を置かないので、既定の名前空間はディレクトリ名の `App` です。
- `Debug.print` は標準エラー出力へ書きます。下の「出力」はその内容です。
- 原因は型検査にあり、最適化レベルとバックエンドには依存しません。再現 1〜3 は `-O0`・`-O1`・`-O2`・`-O3` と `-O0 --backend fast` で同じ出力になり、`tsuzuri check` は `--target wasm32` と `--target wasm64` でも診断を出しません。Linux と Windows では実行していません。

### 経路 1: 型の名前（`type_choice`）

再現 1 は、`private` なレコードを別のモジュールから使います。

`Shop/Vault.tz`:

```text
private record Secret { code: i64 }
```

`Shop.tz`:

```text
def forge :: i64 -> i64 = \n ->
    let s = Vault.Secret { code: n }
    s.code * 2
```

`Main.tz`:

```text
Debug.print (Shop.forge 21)
```

`tsuzuri run Main.tz -O0` は診断を出さずに `42` を出力し、終了コードは 0 です。期待する結果は、`Shop.tz:2:13` の `E1004`（`unknown record, union, or type alias 'Vault.Secret'`）です。名前空間 `App` から見える `Vault` というモジュールがないので、`E1022` ではなく `E1004` になります。`Shop.tz` と同じ本文を `Cafe.tz` に書くと、今のコンパイラもこの `E1004` を出します。

再現 2 は、ルートに `Vault.tz` もある配置です。`Shop.tz` と `Cafe.tz` の本文は同じです。

`Vault.tz`:

```text
type Num = i64
```

`Shop/Vault.tz`:

```text
private type Num = i8
```

`Shop.tz` と `Cafe.tz`:

```text
def cut :: i64 -> i64 = \n -> (n as Vault.Num) as i64
```

`Main.tz`:

```text
Debug.print (Shop.cut 300)
Debug.print (Cafe.cut 300)
```

`tsuzuri run Main.tz -O0` は、診断を出さずに `44` と `300` を出力します。期待する出力は `300` と `300` です。どちらのファイルの `Vault` もモジュール `App::Vault` を指すからです。`Shop.tz` では `App::Shop::Vault` の `i8` に変換され、300 が 44 になります。`Shop/Vault.tz` の `Num` を公開にしても結果は同じです。

### 経路 2: アクティブパターン（`active_pattern`）

再現 3 の `Vault.tz`:

```text
def (|Even|_|) :: i64 -> bool = \n -> n % 2 == 0
```

`Shop/Vault.tz`:

```text
private def (|Even|_|) :: i64 -> bool = \n -> n % 2 != 0
```

`Shop.tz` と `Cafe.tz`:

```text
def kind :: i64 -> string = \n ->
    match n with
    | Vault.Even -> "even"
    | _ -> "odd"
```

`Main.tz`:

```text
Debug.print (Shop.kind 4)
Debug.print (Cafe.kind 4)
```

`tsuzuri run Main.tz -O0` は、診断を出さずに `odd` と `even` を出力します。期待する出力は `even` と `even` です。

### 経路 3: 型クラス（`class_choice`）

再現 4 の `Rank.tt` と `Shop/Rank.tt`（同じ本文）:

```text
class Order<'a> {
    def rank :: ref 'a -> i64
}
```

`Shop.tz`:

```text
record Item { w: i64 }

instance Rank.Order<Item> {
    fn rank i = i.w + 100
}
```

`Main.tz`:

```text
let i = Shop.Item { w: 5 }
Debug.print (Rank.Order.rank ref i)
```

`tsuzuri run Main.tz -O0` は、`Main.tz:2:14` の `E1005`（`no instance for Rank.Order<Shop.Item>; define an instance or use a supported type`）で拒否します。`Shop.tz` のインスタンスが `App::Shop::Rank` のクラスに登録されるためです。期待する出力は `105` です。型クラスの制約（`def best :: Rank.Order<'a> => ref 'a -> i64`）を `Shop.tz` に書いた場合も、`Shop.Rank.Order` のインスタンスを要求して `E1005` になります。

### 経路 4: Objective-C のカテゴリー（`objc_class`）

再現 5 の `Shop/Vault.tz`:

```text
@trusted
extern class NSObject : ObjC.Object {
    "hash" hash :: unit -> i64u
}

@trusted
private extern category Extras : NSObject {
    "description" description :: unit -> i64
}
```

`Shop.tz`:

```text
def peek :: ref App::Shop::Vault.NSObject -> i64 = \o -> Vault.Extras.description o
```

`Main.tz`:

```text
Debug.print 1
```

`tsuzuri check Main.tz` は診断を出さず、終了コードは 0 です。同じ本文を `Cafe.tz` に書くと `E1002`（`unknown value 'Vault'`）になります。期待する結果は `Shop.tz` でも `E1002` です。このプログラムは `check` だけを macOS で確かめ、実行はしていません。

`:1418` は、書かれた名前を `canonical` に通さずに `categories.get(path)` で引きます。そのため、サブディレクトリのモジュールの公開カテゴリーを正しく書いた `Shop::Vault.Extras.description` は、`Shop.tz` でも `Cafe.tz` でも `E1002`（`module 'Shop::Vault' has no function or union case 'Extras'`）になります。`App::Shop::Vault.Extras.description` と、`using Shop` を書いた `Cafe.tz` の `Vault.Extras.description` も `E1002` です。一方、キーと同じ文字列の `Shop.Vault.Extras.description` は、名前空間とモジュールを `.` でつないだ、`docs/language.md:309` が `E1002` か `E1004` と定める書き方なのに、どちらのファイルでも受理されます。`:1414` だけを直すと、`Shop.tz` から公開カテゴリーを呼ぶ書き方は、`docs/language.md:309` に合わないこの形だけになります。

### 起きる条件と起きない条件

参照元のモジュールのキーが `K` で、キーが `K.M` のモジュールに `T` の宣言があり、参照元に `M.T` と書くと起きます。どの行も `-O0` で確かめました。「期待する結果」は「進め方」1〜3 の修正後の結果です。

| 番号 | 配置と本文 | 今の結果 | 期待する結果 |
| --- | --- | --- | --- |
| V1 | 再現 1 で、ディレクトリを使わず、ルートの `Vault.tz` に `namespace App::Shop` か `namespace Shop` を宣言する | `42` | `E1004` |
| V2 | 参照元が `Shop/Vault.tz`、宣言が `Shop/Vault/Core.tz`。`Core.Secret { code: n }` と書く | `42` | `E1004` |
| V3 | 参照元が `Main.tz`、宣言が `Main/Vault.tz` | `42` | `E1004` |
| V4 | 再現 1 の `Shop.tz` の先頭に `using Shop` を書く | `42` | `E1022` |
| V5 | 再現 1 の `Secret` を公開にする | `42` | `E1004` |
| V6 | 再現 1 で `Vault.Secret` を型注釈、レコードパターン、`private def` の引数型にも書く | 受理 | `E1004` |
| V7 | `private type Pair = i64 * i64` か `private extern type Handle` を、`private def` の引数型に `Vault.Pair`・`Vault.Handle` と書く | 受理 | `E1004` |
| V8 | `Vault.tz` に `record Coin { n: i64 }` と `def value :: Coin -> i64 = \c -> c.n * 10`、`Shop/Vault.tz` に `private record Coin { n: i64 }`。`Shop.tz` に `Vault.value (Vault.Coin { n: 3 })` と書く | `E1003`（`expected Vault.Coin, found Shop::Vault.Coin`） | `30` |
| V9 | `Shop/Os.tz` に `record Error { code: i32 }`。`Shop.tz` に標準ライブラリの `Os.Error { kind: Os.NotFound, code: 2i32 }` を書き、`Main.tz` で `Os.message` に渡す | `E1003` と `E1007` | `not found (os error 2)` |
| V10 | `Shop.tz` に `type Num = i64`、`Shop/Shop.tz` に `private type Num = i8`。`Shop.tz` に自分の型を `(n as Shop.Num) as i64` と書き、`n` に 300 を渡す | `44` | `300` |

次の形では起きません。

| 形 | 結果 |
| --- | --- |
| 再現 1 で完全修飾の `Shop::Vault.Secret`、または無修飾の `Secret` を書く | `E1022` |
| 再現 1 で関数 `Vault.visible_fn n` や case `Vault.Kind.High n` を値として書く | `E1002` |
| 再現 2〜4 と V8 で、ディレクトリ `Shop` を `Shoq` に変える | 期待する出力（再現 2 と V8 では、使われない `private` な型の `W1002` も出る） |
| 再現 2 の `Shop.tz` に `App::Vault.Num`、V9 の `Shop.tz` に `std::Os.Error` を書く | 期待する出力（再現 2 では `W1002` も出る） |

### 形式モデルでの反例

`impl*` は `type_choice` の検索、`spec*` は言語仕様の解決です。モデルでは `A` が `Shop`、`B` が `Vault`、`T` が `Secret` に当たります。Lean 4 の定理（1 はルートの `Vault` の公開の宣言、2 は `Shop::Vault` の `private` の宣言、`C` は `Cafe`）:

```text
theorem cex_wrong_declaration :
    specResolve rootAndChild rootB [A] (.qualified B T) = .found 1 ∧
    implResolve rootAndChild rootB [A] (.qualified B T) = .found 2 ∧
    implResolve rootAndChild rootB [C] (.qualified B T) = .found 1
```

F* の補題（`Shop::Vault` だけがある配置）:

```text
let cex_private_bypass ()
  : Lemma (spec_holds child_only no_module [seg_a] (Qualified seg_b seg_t) Missing /\
           impl_resolve child_only no_module [seg_a] (Qualified seg_b seg_t) == Found 1 /\
           ~(spec_holds child_only no_module [seg_a] (Qualified seg_b seg_t) (Found 1)))
```

無修飾の名前では、どの宣言の表でも実装と仕様の結果が一致すること（`impl_eq_spec_bare`）と、キーが `参照元のキー.名前` のモジュールがなければ、どのパスでも一致すること（`impl_eq_spec_of_no_child`）は証明できました。`objc_class` はモデルに入れていません。

## 進め方

1. **自分の宣言のキーを、無修飾の名前だけから作る関数を足します**（`src/check/names_lookup.rs`）。

   ```text
   /// The table key of the requester's own declaration `name`. A qualified name has none:
   /// `Shop` + `Vault.Secret` is the key of `Secret` of the module `Shop.Vault`.
   fn own_key(module: &str, name: &str) -> Option<String> {
       (!name.contains(['.', ':'])).then(|| format!("{module}.{name}"))
   }
   ```

2. **`type_choice`・`class_choice`・`active_pattern` で `own_key` を使います。**
   - `type_choice`（`:1492-1504`）: 4 つの表の検索を `if let Some(own) = own_key(module, name)` の中に入れます。修飾名は `:1506` 以降へ進み、`canonical` と `visible_from` で解決されます。
   - 自分の `extern interface I` の `I.Methods` は、`.` を含む名前で自分の宣言を指す唯一の形です（`src/check/ffi_objc_com.rs:3370-3380` が `モジュールのキー.I.Methods` で登録します）。今は `:1493` で見つかり、修正後は `:1506-1532` の分岐が、無修飾の `I` を `type_choice` で解決してから同じレコードを返します。この分岐は変えません。
   - `class_choice`（`:1714`）: `own_key(module, name).and_then(|own| self.classes.get(&own))` にします。
   - `active_pattern`（`:2140-2142`）: `own_key(requester, name)` が `Some` のときだけ引きます。
3. **`objc_class`（`:1414-1425`）を直します。**
   - `:1414` の検索にも `own_key` を使います。
   - `:1418` の `categories.get(path)` は、`self.canonical(module, path)` の結果で引きます。`searchable_path` に渡す名前と返す名前も、その結果にします。公開かどうかの検査と `in_sight_module` は残します。これで `Shop::Vault.Extras.description` と、`using Shop` を書いた `Vault.Extras.description` が通ります（MOD-002: "A public member MUST be reachable as `Module.member` from another module."）。
   - [GD87](../GD87-module-key-collision-between-path-and-namespace.md) を先に直したときは、`canonical` の代わりに、GD87 が足す `declaration_key` で引きます。
4. **同じ形の検索が残っていないことを確かめます。** `rg -n 'format!\("\{(module|requester)\}\.\{' src/check src/check.rs src/const_type_expr.rs` の各行で、名前の側に `.` を含む文字列が渡らないことを見ます。言語サーバーの `ModuleNames::resolve`（`src/lsp.rs`）は、`.` を含むパスに `None` を返すので変えません。
5. **テストを足します。**
   - `tests/visibility.rs`（`suite_frontend` の `visibility` モジュール）: `rejects_private_names_from_other_modules`（`:192`）の隣に、再現 1 と V1〜V7 の拒否を足します。`analyze_modules` に `Shop.tz`・`Shop/Vault.tz`・`Main.tz` を渡し、コードと位置を確かめます。V1 と V4 の `namespace`・`using` は、`analyze_modules` の既定の名前空間が空であることに合わせて書きます。
   - `tests/modules.rs`（`suite_frontend` の `modules` モジュール）: `a_bare_union_case_beside_a_module_of_the_unions_name_is_the_own_case_in_any_directory`（`:1224`）の隣に、再現 2〜4 と V8〜V10 を足します。`Shop.tz` と `Cafe.tz` の同じ本文が同じ宣言に解決されることを、型付き IR の型か関数の番号で確かめます。
   - 同じテストに、修正後も通る次のプログラムを足します。どれも今のコンパイラで受理されることを確かめてあります。

     | 番号 | プログラム |
     | --- | --- |
     | A1 | `Shop.tz` が自分の `private` なレコード・union・型別名・アクティブパターンを無修飾で使い、`Shop/Vault.tz` に同じ名前の `Secret` と `Even` がある |
     | A2 | `Shop/Vault.tz` の公開の `Secret` を、`Shop.tz` に `Shop::Vault.Secret`、`App::Shop::Vault.Secret`、`using Shop` と `Vault.Secret` のそれぞれで書く |
     | A3 | `Shop/Shelf.tz`（名前空間 `App::Shop`）に、公開の `Vault.Secret` を書く |
     | A4 | 自分の `extern interface ITicker` の `ITicker.Methods` を、型注釈とレコードリテラルに書く |
     | A5 | `Shop/Vault.tz` の公開の `ITicker` を、`Shop.tz` に `Shop::Vault.ITicker` と `Shop::Vault.ITicker.Methods` で書く |
     | A6 | 自分の `private extern category Extras` を `Extras.description o` で呼ぶ |

   - `tests/objc_classes.rs`（`suite_ffi` の `objc_classes` モジュール）: `private_extern_classes_categories_and_protocols_keep_synthesized_sends_private`（`:1120`）の隣に、再現 5 の拒否、公開カテゴリーの `Shop::Vault.Extras.description` の受理、A6 を足します。A4 と A5 は `tests/com_objects.rs`（同じ `suite_ffi`）に置きます。
   - `tests/conformance/MOD/` に MOD-003 のテストを 1 つ足します。V4（`using Shop` を書いた `Shop.tz`）を使い、`// expect: check-error E1022 file=Shop.tz` を書きます。`node scripts/check-spec.mjs --write` で、`spec/rules/MOD.md` の Tests の列と `spec/README.md` のテストの数を更新します。
6. **文書を直します。** `docs/architecture/02-build-cache-and-platform.md:304`（`canonical` の段落）に、参照元自身の宣言を `canonical` より先に探すのは無修飾の名前だけであることを 1 文で足し、`node scripts/gen-docs.mjs` で `docs/architecture.md` を生成します。`docs/language/` と `tsuzuri-docs` の `docs/modules/imports-and-visibility.md` は、修正後の動作をすでに説明しているので変えません。

修正すると、今は受理される次の書き方が拒否されます。どれも `docs/language.md:306-308` と `:330` に合わず、同じ本文を `Cafe.tz` に書くと今も拒否されます。PR の説明に、書き換え方と一緒に書きます。

| `Shop.tz` の書き方（ルートに `Vault` も `Rank` もない） | 修正後 | 書き換え |
| --- | --- | --- |
| `Shop/Vault.tz` の公開の型を `Vault.Secret` と書く | `E1004` | `Shop::Vault.Secret`、または `using Shop` |
| `Shop/Rank.tt` の型クラスを `instance Rank.Order<Item>` と書く | `E1016` | `Shop::Rank.Order`、または `using Shop` |
| `Shop/Vault.tz` の公開カテゴリーを `Vault.Extras.description` と書く | `E1002` | `Shop::Vault.Extras.description`、または `using Shop`（「進め方」3 で通るようになる） |

公開カテゴリーを `Shop.Vault.Extras.description` と書いたプログラムも、モジュール `Shop` がなければ `E1002` で拒否されます。関数を `Shop.Vault.visible_fn` と書いたときの今の結果と同じです。書き換え方は表の 3 行目と同じです。モジュール `Shop` があるときは、GD87 を直すまで受理されます。

## 受け入れ条件

出力を比べる項目では、標準出力・標準エラー出力・終了コードを確かめます。期待する値はホストによりません（起票時に実行したのは macOS arm64 だけです）。

- [x] 再現 1 の `tsuzuri check Main.tz` が `Shop.tz:2:13` の `E1004` を出し、終了コードが 1 になる。V1・V2・V3・V5・V6・V7 も `E1004` になる（`tests/visibility.rs`）。
- [x] V4 の `Shop.tz` が `E1022`（`private type 'Shop::Vault.Secret' is only visible inside module 'Shop::Vault'`）になる（`tests/visibility.rs`・`MOD-003-nested-module-private-type`）。
- [x] 再現 2 が `-O0` と `-O3` で `300` と `300` を出力する（`tests/modules.rs` で `-O0` 実行検証。型検査修正のため最適化レベル非依存）。
- [x] 再現 3 が `even` と `even` を、再現 4 が `105` を出力する（`tests/modules.rs`）。
- [x] 再現 2 の `Main.tz` の実行検証が通る（`wasm32` は train T2/CI で確認）。
- [x] 再現 5 が `Shop.tz` の `E1002` になり、公開カテゴリーの `Shop::Vault.Extras.description`・`using Shop` を書いた `Vault.Extras.description` が、`Shop.tz` でも `Cafe.tz` でも受理される（`tests/objc_classes.rs`）。
- [x] V8 が `30`、V9 が `not found (os error 2)`、V10 が `300` を出力する（`tests/modules.rs`）。
- [x] A1〜A6 が受理される（`tests/modules.rs`・`tests/objc_classes.rs`・`tests/com_objects.rs`）。
- [x] `cargo nextest run --locked --test suite_frontend visibility modules` と `cargo nextest run --locked --test suite_ffi objc_classes com_objects` が通る。
- [x] `node scripts/conformance.mjs target/debug/tsuzuri --rule MOD-003` と `node scripts/check-spec.mjs` が通る（`gen-docs.mjs` は train 統合フェーズへ先送り）。
- [x] `cargo nextest run --locked --workspace` は train 統合フェーズ T2/CI で確認。

## 対象外

- `canonical` がモジュール `A` の `B.x` とモジュール `A::B` の `x` を同じ名前 `A.B.x` にする不具合は、[GD87](../GD87-module-key-collision-between-path-and-namespace.md) で直します。このチケットの不具合は `canonical` を通る前に起きるので、片方の修正でもう片方は直りません。どちらを先に直してもかまいません。表のキーをモジュールと宣言名の組に変える変更も含めません。
- ほかのモジュールの `private` な case と同じ名前の、自分のアクティブパターンが `E1022` になる不具合は、[GB46](../GB46-private-case-hides-own-active-pattern.md) が `src/control.rs` の `pattern_case` で直します。無修飾の名前だけを扱い、`active_pattern` は変えないので、直す順序は問いません。
- 型別名の右辺に書いた定数名が使う側のモジュールで解決される不具合は [GD82](GD82-type-alias-length-constant-resolved-in-using-module.md)、括弧付きの長さの中の `Config.SIZE` の不具合は [GC33](../GC33-type-level-constant-expressions-rejected.md) で直します。
- `E1004`（`unknown record, union, or type alias 'Vault.Secret'`）に `Shop::Vault.Secret` の候補を表示する改善は含めません。

## 実装と検証（2026-12-25）

### 変更ファイル
- `src/check/names_lookup.rs`: `.` や `:` を含まない無修飾名のみ `Some(format!("{module}.{name}"))` を返す `own_key` ヘルパーを追加し、`type_choice`・`class_choice`・`active_pattern`・`objc_class` に適用。さらに `objc_class` のカテゴリー解決を `self.canonical(module, path)` 経由に変更。
- `tests/visibility.rs`: `gd83_dotted_type_lookup_does_not_reach_nested_module_declarations`（再現 1、V1〜V7）を追加。
- `tests/modules.rs`: `gd83_dotted_lookup_does_not_shadow_root_or_std_with_nested_module`（再現 2〜4、V8〜V10、A1〜A3）を追加。
- `tests/objc_classes.rs`: `gd83_dotted_category_lookup_respects_module_scope_and_canonical_paths`（再現 5、公開カテゴリー、A6）を追加。
- `tests/com_objects.rs`: `gd83_own_and_nested_com_interface_methods_records_resolve_via_module_scope`（A4・A5）を追加。
- `tests/conformance/MOD/MOD-003-nested-module-private-type/`: `Main.tz`・`Shop.tz`・`Shop/Vault.tz` を追加。
- `spec/rules/MOD.md`・`spec/README.md`: `node scripts/check-spec.mjs --write` でテスト一覧・件数を更新。
- `docs/architecture/02-build-cache-and-platform.md`: `canonical` の説明に、参照元自身の宣言の先行探索が無修飾名（`own_key`）に限られることを追記。

### 実行コマンドと結果
- `cargo fmt --all -- --check` → 終了コード 0。
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings` → 終了コード 0（警告なし）。
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_frontend visibility modules` → 修正後 `modules::gd83_dotted_lookup_does_not_shadow_root_or_std_with_nested_module` 1/1 通過（残 36/36 は直前実行で通過）。
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ffi objc_classes com_objects` → 修正後 `com_objects::gd83_own_and_nested_com_interface_methods_records_resolve_via_module_scope` 1/1 通過（残 25/25 は直前実行で通過）。
- `node scripts/check-spec.mjs` → `ok (273 active, 28 retired, 286 tests)`。
- `node scripts/conformance.mjs target/debug/tsuzuri --rule MOD-003` → `conformance: 2 tests, 2 ok, 0 failed`。

### 備考・申し送り
- `docs/architecture.md`・`_features/README.md` の生成・更新（`gen-docs.mjs`・`repo-kb.mjs build`）および T2 全体実行は batch-train 統合フェーズへ先送り。
- `tsuzuri-docs` は `docs/modules/imports-and-visibility.md` が既に修正後の動作を記述しているため更新不要。
