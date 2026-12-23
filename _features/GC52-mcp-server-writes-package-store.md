# GC52: 読み取り専用のはずの `tsuzuri mcp` が、`.tzlib` に依存するプロジェクトを読むと、ビルドキャッシュを作って `.tzlib` を展開する

| 項目 | 内容 |
| --- | --- |
| ID | GC52 |
| 分類 | 不具合（文書の約束に反するファイルの書き込み） |
| 優先度 | P3（書くのはコンパイラ自身のキャッシュだけで、プロジェクトのファイルと答えは変わらない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | G29・E28 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（実行の前後のファイルの一覧を比べて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（「ファイルを書かず」という仕様に合わせる） |
| 影響 | `.tzlib` の path 依存があるプロジェクトで、プロジェクトを読み込むすべてのツールと、`tz://kg/brief/…` のリソース |
| 主な影響ファイル | `src/mcp/backend.rs`（`ProjectBackend::call`・`read_resource`）, `tests/mcp_knowledge.rs`, `docs/language/01-overview-and-declarations.md`, `docs/architecture/02-build-cache-and-platform.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム: `lib/` に `Shapes.tz` と `Tsuzuri.toml`（`name = "geometry"`、`version = "1.0.0"`）、`app/` に `Main.tz` と `Tsuzuri.toml` を置きます。

`lib/Shapes.tz`:

```text
def area :: i64 -> i64 -> i64 = \w h -> w * h
```

`app/Main.tz` と `app/Tsuzuri.toml`:

```text
def main :: unit -> i32 = \() ->
    do! IO.puts (Geometry::Shapes.area 2 3)
    0
```

```toml
[package]
name = "app"
version = "0.1.0"

[dependencies]
geometry = { path = "geometry.tzlib" }
```

- 実際の結果: 空のディレクトリを `TSUZURI_CACHE_DIR` に指定して `tz_check` を 1 回呼ぶと、ファイルが 3 つできます。既定の設定では、ホームディレクトリの下のキャッシュに同じものができます。

```text
$ tsuzuri build --emit tzlib lib -o app/geometry.tzlib
$ mkdir store
$ printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}' \
    '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"tz_check","arguments":{}}}' \
    | TSUZURI_CACHE_DIR="$PWD/store" tsuzuri mcp --root app > answer.txt
$ (cd store; find . -type f)
./.tsuzuri-cache
./packages/tzlib/7a48e3d7ea31b81656b5b5eec2e82b0a49b6c9cf99a0149383a2b745b18e584c/Tsuzuri.toml
./packages/tzlib/7a48e3d7ea31b81656b5b5eec2e82b0a49b6c9cf99a0149383a2b745b18e584c/Shapes.tz
```

`tz_symbol`・`tz_fix_plan`・`tz_impact`・`tz_diagram` でも同じです。`tz_guide` と `tz_explain` は何も書きません。展開先の `Shapes.tz` を書き換えてから `tz_check` を呼ぶと、サーバーが元の内容に戻します。

- 期待する結果と根拠: 1 つもファイルができません。`docs/language/01-overview-and-declarations.md` の「知識グラフ（kg）」は、MCP のツールを「ファイルを書かず、子プロセスとネットワークを使わず、知識グラフが古ければメモリの上に作る」と書いています。`tsuzuri --help` にも「It never writes a file.」とあります。一方、同じ章の「単一ファイルのパッケージ（`.tzlib`）」は、検証を通った `.tzlib` が展開されない場合の一覧に MCP を挙げていません。
- 原因（行番号は HEAD `53d32133` のもの）: `Project::load` は、`.tzlib` の依存を `dependency_archive`（`src/driver/project.rs` の 1164 行）で読み、`crate::tzlib::store()`（`src/tzlib.rs` の 85〜90 行）が返す保存先へ展開します。`store()` は、保存先がなければ作ります。スレッドが `InMemoryScope` の中にあるときだけ `None` を返し、ソースはメモリの上の内容から読まれます。`src/mcp/` は `InMemoryScope` に入りません。`tests/mcp.rs` の `mcp_sources_use_no_process_env_fs_writes_or_stdout` は `src/mcp/` のソースの文字列だけを、`tests/mcp_knowledge.rs` の `kg_acquisition_writes_nothing` は `.tzlib` のないプロジェクトのルートだけを見るので、この書き込みを検出しません。
- 見つけ方: 各ツールの実行の前後で、キャッシュのディレクトリの一覧を比べました。モデルは関わらないので、付録はありません。

## 進め方

1. `src/mcp/backend.rs` の `ProjectBackend::call` と `read_resource` の先頭で、`let _in_memory = crate::tzlib::InMemoryScope::enter(true);` を書きます。`call` の中なので、答えのキャッシュの照合（`src/mcp/cache.rs` の `inputs`）の読み込みも含みます。`InMemoryScope` はスレッドごとの状態です。依存の走査は呼び出したスレッドで動くので、作業のスレッドで入れば足ります（`build --no-cache` と同じ使い方）。
2. 表示が 1 つ変わります。依存の関数の宣言を指す `note` のパスが、`Geometry/Shapes.tz` から `geometry.tzlib/Shapes.tz` になります。仕様が、展開しないときのパスを「`.tzlib` のパスの下の名前」と定めているので、この表示を受け入れます（`TSUZURI_CACHE_DIR=` を付けた今のサーバーで、この表示と同じ診断を確かめました）。知識グラフの入力のハッシュ（`src/kg/input.rs` の `source_hash`）は `path` ではなく `relative_path` を使うので、ディスクの上の知識グラフは今と同じく再利用されます。展開して作った知識グラフがある `app` で `TSUZURI_CACHE_DIR= tsuzuri check app` を実行しても、`target/tz/kg/manifest.json` は書き直されませんでした。
3. `tests/mcp_knowledge.rs` に、`.tzlib` の依存があるプロジェクトのテストを足します。テストのプロセスの環境変数は変えずに、`tsuzuri mcp` を子プロセスで起動し、空の `TSUZURI_CACHE_DIR` を渡して、`tz_check`・`tz_symbol`・`tz_fix_plan`・`tz_impact`・`tz_diagram` とリソース `tz://kg/brief/L0` の後で、そのディレクトリが空であることを確かめます。
4. `docs/language/01-overview-and-declarations.md` の、展開されない場合の一覧（「キャッシュの保存先がないとき（`TSUZURI_CACHE_DIR=`）…」の項目）に `tsuzuri mcp` を足し、`docs/architecture/02-build-cache-and-platform.md` の「MCP サーバー」に手順 1 を書いて、`node scripts/gen-docs.mjs` を実行します。

## 受け入れ条件

- [ ] 再現の手順の後で `store` が空であり、`tz_check` の答えが今と同じ `OK: 0 errors, 0 warnings in 2 files` である。`tz_symbol`・`tz_fix_plan`・`tz_impact`・`tz_diagram` の後でも `store` が空である。
- [ ] `app/Main.tz` の `3` を `"x"` に変えると、`tz_check` が `Main.tz:2:42` の `E1003` を返し、`related` の `path` が `geometry.tzlib/Shapes.tz` になる。
- [ ] `tsuzuri check app` は、今と同じく `.tzlib` を保存先へ展開する。
- [ ] `cargo nextest run --locked --test suite_tooling mcp_knowledge::` が通る。

## 対象外

- git・registry・`.tzlib` の URL の依存。サーバーは、`tsuzuri fetch` が展開した内容を読むだけで、取得も展開もしない（`src/driver/project.rs` の `offline_package`）。
