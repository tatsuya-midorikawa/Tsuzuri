# GB80: `.tzlib` の依存にある関数の名前を変えると、言語サーバーがビルドキャッシュの展開先を編集し、次のビルドで元に戻って `E1002` になる

| 項目 | 内容 |
| --- | --- |
| ID | GB80 |
| 分類 | 不具合（言語サーバー。書き換えてはいけないファイルへの編集） |
| 優先度 | P3（`.tzlib` にある他人の関数の名前を変えたときだけ起き、結果は必ずコンパイルエラーになる。編集を取り消せば戻る） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | G12・E28 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（言語サーバーの調査で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（残らない編集を返す代わりに拒否する修正で、言語の意味も文書の約束も変えない） |
| 影響 | `tsuzuri lsp` の `textDocument/prepareRename` と `textDocument/rename`。`.tzlib` の依存があるプロジェクト |
| 主な影響ファイル | `src/lsp.rs`（`rename_target`、`Session::rename`、`Session::fix_edit`）, `tests/lsp.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム:

```text
// money/Tsuzuri.toml
[package]
name = "money"
version = "0.1.0"

// money/Tax.tz
namespace Money

def gross :: i64 -> i64 = \net -> net + net / 10

// app/Tsuzuri.toml
[package]
name = "app"
version = "0.1.0"

[dependencies]
money = { path = "vendor/money.tzlib" }

// app/Main.tz
def main :: unit -> i32 = \() ->
    do! IO.puts (Money::Tax.gross 200)
    0
```

- 実際の結果: `app/vendor` を作り、`tsuzuri build money --emit tzlib -o app/vendor/money.tzlib` を実行してから、エディターで `app` を開いて `app/Main.tz` の `gross` を `total` に変えます。変更は受理され、2 つのファイルへの編集が返されます。

```text
app/Main.tz                                                2:29 -> total
<キャッシュの保存先>/packages/tzlib/<sha256>/Tax.tz        3:5  -> total
```

編集を適用した後の `tsuzuri check app` は、展開先を `.tzlib` の内容に戻し、次のエラーになります。

```text
Main.tz:2:29: error[E1002]: module 'Money::Tax' has no function or union case 'total'
```

- 期待する結果と根拠: 標準ライブラリの名前と同じく、理由を示して拒否されます。`docs/language/01-overview-and-declarations.md` の「単一ファイルのパッケージ（`.tzlib`）」は、「すでにある展開先は、内容のハッシュが一致すれば再利用され、一致しなければ `.tzlib` の内容で置き換えられます。」と書いています。展開先への編集は残りません。
- 原因（行番号は HEAD `53d32133` のもの）: `src/lsp.rs` の `rename_target` は、定義のファイルが利用者のものかを `is_user` で調べます（2250 行）。`is_user`（1872〜1876 行）は `origin == ModuleOrigin::User` だけを見ますが、依存パッケージのソースの `origin` も `User` です。`verify_edits` は、編集後の内容をエディターの未保存の内容として渡すので、ハッシュの不一致に気付きません。`tsuzuri fix` は、`src/fix.rs` の `validate`（304〜311 行）で `project.dependency_package(file).is_some()` も調べ、依存パッケージへの編集を避けています。
- 同じ症状のほかの形: `gross` で「定義へ移動」を使うと、展開先の `Tax.tz` が開きます。そのファイルの中で `gross` を `total` に変えても、展開先への編集が返されます。展開先はワークスペースのフォルダーの外にあるので、`Session::project_root` は `Tax.tz` の親ディレクトリを選び、`money` は依存ではなくルートのパッケージとして読まれます。`tsuzuri fix` と同じ条件だけでは、この形を防げません。
- 確かめた範囲: git の依存では、検証がハッシュの不一致で失敗するので、今も拒否されます（`E2007`）。URL とレジストリから取得した `.tzlib` は確かめていません。
- 見つけ方: 依存の種類ごとに、名前の変更の結果を適用して再びコンパイルしました。モデルは関わらないので、付録はありません。

## 進め方

1. `src/lsp.rs` に、ファイルが配布されたパッケージのものかを調べる関数を 1 つ作り、`rename_target` で、定義のファイルがこれに当たるときは `-32803` で拒否します。配布されたパッケージのものとするのは、次の 2 つの条件のどちらかを満たすファイルです。
   - `project.dependency_package(file)` が返すパッケージの `root` が `project.archives`（`.tzlib` から読んだパッケージの一覧。`src/driver/project.rs` の `Project`）にある。
   - パスが、`crate::cache::package_store()`（`src/cache.rs` の 1231 行）を正準化したディレクトリの下にある。展開先のファイルを直接開いた形は、こちらで見つかります。
   - メッセージは `cannot rename 'gross' because it is defined in the packaged dependency 'money'` とします。
   - `Session::rename` は、集めた編集の中に、このファイルへの編集が 1 つでもあるときも拒否します。ディレクトリのパス依存の関数を、`.tzlib` のソースが使う場合のためです【推定】。
   - ディレクトリを指すパス依存は拒否しません。編集がそのディレクトリのソースに残り、今も正しく変更できるためです。
2. `Session::fix_edit`（1718〜1739 行）にも同じ条件を足し、`.tzlib` の展開先への修正案を出さないようにします。
3. `tests/lsp.rs` に、上のプログラムで `prepareRename` と `rename` が拒否されるテスト、展開先の `Tax.tz` を開いて始めた変更が拒否されるテスト、同じ依存をディレクトリへのパスに変えると 2 か所の編集が返るテストを足します。

## 受け入れ条件

- [ ] 上のプログラムで、`app/Main.tz` の `gross` への `prepareRename` と `rename` が、パッケージ名 `money` を含むメッセージで拒否される。
- [ ] 展開先の `Tax.tz` を開いて `gross` とパラメーター `net` の名前を変えるリクエストが、拒否される。
- [ ] `money = { path = "../money" }` に変えると、`app/Main.tz` から始めた変更が `app/Main.tz` と `money/Tax.tz` を編集し、編集後の `tsuzuri check app` が成功する。
- [ ] `app` の中で定義した関数の名前は、`.tzlib` の依存があっても変更できる。
- [ ] `cargo nextest run --locked --test suite_tooling lsp::` が通る。

## 対象外

- `.tzlib` を作り直して名前を変えること。
- git の依存。今も拒否されます。手順 1 の 2 つ目の条件で、`E2007` の代わりに同じ拒否のメッセージになることは、かまいません。
