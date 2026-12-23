# GB78: パス依存のライブラリのファイルから名前を変えると、開いている利用側のプロジェクトの呼び出しが古い名前のまま残り、`E1002` になる

| 項目 | 内容 |
| --- | --- |
| ID | GB78 |
| 分類 | 不具合（言語サーバー。複数のプロジェクトにまたがる参照の抜け） |
| 優先度 | P3（返される編集が足りず、利用側がコンパイルできなくなる。誤りは必ずコンパイルエラーになり、編集を取り消せば戻る） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | G12・G39・PB29 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（言語サーバーの調査で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（`docs/architecture/02-build-cache-and-platform.md` に書いてある動作に合わせる） |
| 影響 | `tsuzuri lsp` の `textDocument/rename` と `textDocument/references`。パス依存のあるプロジェクトで、依存側のファイルからリクエストしたとき |
| 主な影響ファイル | `src/lsp.rs`（`Session::rename`、`Session::references`、`Session::document`）, `tests/lsp.rs`, `docs/architecture/02-build-cache-and-platform.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム: `money` と `shop` の 2 つのパッケージを、同じ親ディレクトリに置きます。

```text
// money/Tsuzuri.toml
[package]
name = "money"
version = "0.1.0"

// money/Tax.tz
namespace Money

def gross :: i64 -> i64 = \net -> net + net / 10

// shop/Tsuzuri.toml
[package]
name = "shop"
version = "0.1.0"

[dependencies]
money = { path = "../money" }

// shop/Main.tz
def main :: unit -> i32 = \() ->
    do! IO.puts (Money::Tax.gross 200)
    0
```

- 実際の結果: 両方の `.tz` を開き、`gross` を `total` に変えます。

| ワークスペースのフォルダー | 変更を始めるファイル | 編集されるファイル | 編集後の `tsuzuri check shop` |
| --- | --- | --- | --- |
| `shop` だけ | `money/Tax.tz` | `money/Tax.tz` だけ | `E1002`（`module 'Money::Tax' has no function or union case 'gross'`） |
| `money` と `shop` | `money/Tax.tz` | `money/Tax.tz` だけ | 上と同じ編集なので同じ |
| `money` と `shop` | `shop/Main.tz` | 両方 | 成功 |
| 親ディレクトリ 1 つ | `money/Tax.tz` | 両方 | 成功 |

`shop` だけを開いたとき、`gross` の参照の検索も、`money/Tax.tz` からは 1 件、`shop/Main.tz` からは 2 件を返します。

- 期待する結果と根拠: どのファイルから始めても両方が編集されます。`docs/architecture/02-build-cache-and-platform.md` の「依存パッケージの要約（PB20・PB27・PB28・PB29）」は「パス依存パッケージ配下のファイルからのリクエストは `Session::schedule` が利用側プロジェクトのルートへ統合します。」と書いています。
- 原因（行番号は HEAD `53d32133` のもの）: `src/lsp.rs` の `Session::document`（1144〜1163 行）は、`project_root`（463〜467 行）が選んだ 1 つのプロジェクトで答えます。`project_root` は、ファイルを含む最も内側のワークスペースのフォルダーか、なければファイルの親ディレクトリを返すので、`money/Tax.tz` では `money` になります。`rename`（1264〜1351 行）と `verify_edits`（1355〜1479 行）は、その索引だけを使います。文書の文にある `Session::schedule`（469〜479 行）は、同じファイルを読み込んだほかのプロジェクトも探しますが、再解析を予約するだけで、リクエストの答えには使われません。
- 見つけ方: 2 つのフォルダーを開いたサーバーに、同じ変更を両側からリクエストして比べました。モデルは関わらないので、付録はありません。

## 進め方

1. `src/lsp.rs` に、あるファイルを `sources` に持つプロジェクトの一覧を返す関数を作り、`schedule` と共有します。`rename` の処理では、変更する名前の定義があるファイルについてこの一覧を求め、再解析を待っているものを先に `refresh` します。
2. `rename` は、一覧の各プロジェクトで、定義のファイルと位置が同じ `Definition` を探し、その使用の編集を集めます。`verify_edits` を、集めた編集の全体を使ってプロジェクトごとに実行します。編集の範囲の `source` はプロジェクトごとの番号なので、ファイルのパスで対応させます。そのプロジェクトが読み込んでいないファイルへの編集は、未保存の内容としてだけ渡します。重複する編集は 1 件にします。どれかのプロジェクトに `Error` の診断があるか、検証に失敗したときは、全体を拒否し、メッセージにそのプロジェクトのディレクトリを書きます。
   - ローカル変数とパラメーターは、ほかのファイルから使えないので、今と同じく 1 つのプロジェクトだけで処理します。利用側のエラーで拒否される変更を増やさないためです。
   - 拒否だけを足す案もありますが、`shop/Main.tz` から始めると今も両方を編集できるので、同じ結果に揃える案を既定にします。
3. `references` も、同じ一覧の結果を合わせて返します。`documentHighlight` は 1 ファイルの中だけなので変えません。
4. `tests/lsp.rs` に、上の表の 4 行と、参照の件数、`shop` にエラーがあるときの拒否を足します。`live::Server` を使うテスト（`dependencies_outside_the_root_get_only_load_errors`）が、パス依存の 2 つのディレクトリの作り方の例です。
5. 文書の文を、`schedule` が再解析を予約し、`rename` と `references` が利用側の結果を合わせる、という内容に直します。

## 受け入れ条件

- [ ] 上の表の 4 行のどれでも、`money/Tax.tz` と `shop/Main.tz` の 2 か所が編集され、編集後の `tsuzuri check shop` が成功する。
- [ ] `shop` だけを開いたとき、`money/Tax.tz` からの `gross` の参照の検索が 2 件を返す。
- [ ] `shop/Main.tz` にエラーがあるとき、`money/Tax.tz` からの変更が、`shop` を示すメッセージで拒否される。
- [ ] `shop/Main.tz` にエラーがあっても、`money/Tax.tz` のパラメーター `net` の名前は変更できる。
- [ ] 手順 1 の関数が、依存のないプロジェクトのファイルに対して、そのプロジェクト 1 つだけを返す（`src/lsp.rs` の単体テスト）。
- [ ] `cargo nextest run --locked --test suite_tooling lsp::` が通る。

## 対象外

- サーバーがまだ読み込んでいないプロジェクトの呼び出しを探すこと。
- ワークスペースのフォルダーがないクライアントで、親のディレクトリの `Tsuzuri.toml` を探すこと。`docs/architecture/02-build-cache-and-platform.md` の「言語サーバー」は「未指定の場合は各ファイルの親ディレクトリが使われます」と決めています。
- `.tzlib` の依存（GB80）。
