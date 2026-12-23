# GB62: `do!` か `let!` のある本体の `let item: Item = …` の `Item` が参照として記録されず、レコードの名前の変更が拒否され、非推奨の型の警告 `W1005` も出ない

| 項目 | 内容 |
| --- | --- |
| ID | GB62 |
| 分類 | 不具合（型の参照の収集の抜け。言語サーバー・警告・知識グラフ） |
| 優先度 | P2（`do!` を使う `main` という普通のコードで、`--deny-warnings` が非推奨の型の使用を見逃し、できるはずの名前の変更が拒否される） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | G12・G19・A24・PB35 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（言語サーバーの調査で見つけ、別の担当が最初から再現して確かめた。`W1005` の抜けはその確認の中で見つかり、起票のときにもう一度再現した。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（`W1005` の対象は文書のとおりで、抜けていた使用が報告されるようになる） |
| 影響 | `W1005`（`check`・`build`・`run`・エディター）、`tsuzuri lsp` の名前の変更・参照の検索・定義への移動、知識グラフの `uses_type`。生成されるコードは変わらない |
| 主な影響ファイル | `src/semantic.rs`（`collect_with_declarations`、`collect_type_uses`）, `tests/lsp.rs`, `tests/warnings.rs`, `tests/kg.rs` |
| 再現 | 「現状」を参照 |

## 現状

### A. 名前の変更が拒否される

```text
record Item { price: i64 }

def main :: unit -> i32 = \() ->
    let item: Item = Item { price: 7 }
    do! IO.puts item.price
    0
```

- 実際の結果: 1 行目の `Item` を `Entry` に変えると（VS Code では `F2`）、拒否されます。参照の検索は、4 行目の注釈の `Item` を含まない 2 件を返します。

```text
rename would change the meaning of the program (E1004: unknown record, union, or type alias 'Item'); choose another name or rename manually
```

- 期待する結果: 1 行目と、4 行目の 2 か所の、合わせて 3 か所が編集されます。同じ `let` を `do!` のない関数に書くと、今も 3 か所が編集されます。

### B. 非推奨の型の警告が出ない

```text
// lib/Tsuzuri.toml
[package]
name = "lib"
version = "0.1.0"

// lib/Store.tz
namespace Lib

/// @deprecated use Article
record Item { price: i64 }

def make :: i64 -> Item = \n -> Item { price: n }

// shop/Tsuzuri.toml
[package]
name = "shop"
version = "0.1.0"

[dependencies]
lib = { path = "../lib" }

// shop/Main.tz
def cost :: i64 -> i64 = \n ->
    let item: Lib::Store.Item = Lib::Store.make n
    item.price

def main :: unit -> i32 = \() ->
    let item: Lib::Store.Item = Lib::Store.make 7
    do! IO.puts (item.price + cost 1)
    0
```

- 実際の結果: `tsuzuri check shop` は 2 行目だけを警告します。`cost` の注釈がなければ警告は 0 件になり、`tsuzuri check --deny-warnings shop` が終了コード 0 で成功します。

```text
Main.tz:2:26: warning[W1005]: 'Lib::Store.Item' is deprecated: use Article
```

- 期待する結果: 6 行目の 26 桁目にも同じ警告が出ます。`docs/language/01-overview-and-declarations.md` の「ドキュメントコメント」は、「参照の種類は、関数、record の構築と型の注釈（パターンの中の型注釈を除く）、union の case の構築とパターンで」と書いています。

### 原因

行番号は HEAD `53d32133` のものです。`src/semantic.rs` の `collect_with_declarations` は、`let` の型注釈を `ExprKind::Block` の束縛から集めます（1326〜1345 行）。ビルダー名を書かずに `do!` か `let!` を使う本体は、構文木では `ExprKind::Computation` のままで、注釈は `ComputationStatementKind::Let` と `LetAnd` の束縛にあります。これを読む処理がないので、参照が記録されません。同じ場所のパターンの型テスト `:? T` は、`computation_type_tests`（2272〜2318 行）がこれらの文をたどるので、記録されます。知識グラフのための `collect_type_uses`（1696〜1719 行）にも、同じ抜けがあります。`W1005`（`src/warnings.rs` の `deprecated_uses`）は、この索引の参照だけを調べます。

`Maybe { … }` のようにビルダー名を書いた本体は、先に展開されて `Block` になるので、正しく記録されます。

### 同じ抜けのほかの形

どれも、名前の変更が同じ `E1004` で拒否されます。下の 3 行は、`do!` の有無に関わらず起きます。

| 型を書く場所 | 抜けている処理 |
| --- | --- |
| `let! item: Item = load ()`、`let! a: Item = m` と `and! b: Item = m` | `Computation` の文の注釈 |
| `for`・`while`・`if` の中の文の `let inner: Item = …` | 内側の `ComputationBlock` の文の注釈 |
| スクリプト形式の `Main.tz` の `let item: Item = …`（後に `do!` があるとき） | `Computation` の文の注釈 |
| `instance Mul<i64, Vec2, Vec2>` の 2 つ目以降の型 | `InstanceDecl::extra_args`（1206〜1216 行は `instance.ty` だけを読む） |
| `nothing::<Item> ()` | `ExprKind::TypeApply` の型引数 |
| 制約 `def total :: Iterator<'a, Item> => 'a -> i64` の `Item` | `ConstraintExpr` の `ty` と `extra_args`（どちらの関数も制約を読まない） |

`instance Mul<i64, Lib::Store.Item, i64>` と `nothing::<Lib::Store.Item> ()` では、`W1005` も出ません。

見つけ方: 型を書ける場所ごとに小さいプログラムを作り、名前の変更と参照の件数を調べました。モデルは関わらないので、付録はありません。

## 進め方

1. `src/semantic.rs` に、式が直接持つ型の注釈を集める関数を 1 つ作り、`collect_with_declarations` と `collect_type_uses` の両方で使います。今の `Block`・`ArenaCyclic`・`Cast`・`NewArray`・`NewList` に、次を足します。
   - `ExprKind::Computation`: `Let`・`LetAnd` の `annotation` を集め、`If`・`IfLet`・`For`・`While`・`WhileLet`・`Match` の内側の `ComputationBlock` へ再帰します。たどり方は `computation_type_tests` と同じです。文の中の式は `Expr::visit` が別に訪れるので、たどりません。
   - `ExprKind::TypeApply`: 型引数
2. 両方の関数の `instance` の処理で、`instance.ty` の後に `instance.extra_args` も読みます。関数と `instance` の `constraints`、クラスの `superclasses` の各 `ConstraintExpr` の `ty` と `extra_args` も読みます。
3. テストを足します。
   - `tests/lsp.rs`: A のプログラムと、表の各形の名前の変更と参照の件数
   - `tests/warnings.rs`: B のプログラムの 2 件の `W1005`、`instance` と `::<…>` の `W1005`
   - `tests/kg.rs`: B の `main` から `Lib::Store.Item` への `uses_type`
4. 警告が増えるので、`tsuzuri check` をリポジトリの `examples` と `benchmarks` に実行し、新しい `W1005` が出ないことを確かめます。

## 受け入れ条件

- [ ] A のプログラムで、`Item` の変更が 3 か所を編集し、参照の検索が注釈を含む 3 件を返す。
- [ ] 表の 6 つの形で、名前の変更が受理され、編集後のプログラムがコンパイルできる。
- [ ] B の `tsuzuri check shop` が、2 行目と 6 行目の `W1005` を 1 件ずつ出す。`cost` を消しても、`tsuzuri check --deny-warnings shop` が終了コード 1 になる。
- [ ] ビルダー名を書いた本体の `let` の注釈で、`W1005` と参照が 2 重にならない。
- [ ] B の知識グラフに、`main` から `Lib::Store.Item` への `uses_type` が 1 件ある。
- [ ] `cargo nextest run --locked --test suite_tooling lsp::`、`--test suite_tooling kg::`、`--test suite_frontend warnings::` が通る。

## 対象外

- パターンの中の型注釈（`\(p: Item) -> …`、`Some (v: Item)`）。`W1005` の対象から除くことが文書に書かれており、名前の変更の制限は A24 に記録されています。
- 型別名を通した使用。
- 注釈の中の型名のホバー。
