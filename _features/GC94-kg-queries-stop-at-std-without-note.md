# GC94: `tsuzuri kg path`・`callees`・`callers` は、標準ライブラリの関数の中の呼び出しをたどらず、それを知らせずに「no path within depth 8」や少ない件数を答える

| 項目 | 内容 |
| --- | --- |
| ID | GC94 |
| 分類 | 不具合（ツールの出力と文書の説明の不足） |
| 優先度 | P3（読むだけの照会で、テストの選択や検査は使わない。たどらないこと自体は設計で、答えの文が誤解を招く） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | G27・G28・G29 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（実行して見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（たどる範囲は変えず、範囲を出力と文書に書く） |
| 影響 | `tsuzuri kg path`・`callees`・`callers`、MCP の `tz_path`・`tz_callers`・`tz_callees` |
| 主な影響ファイル | `src/kg/query.rs`（`calls`・`path`）, `src/check.rs`（`is_builtin_class`）, `tests/kg_query.rs`, `tests/golden/kg/queries/callees_main_3.txt`, `docs/architecture/02-build-cache-and-platform.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`。`name = "p"` の `Tsuzuri.toml` と同じディレクトリに置く）:

```text
def suffix :: ref string -> Maybe<string> = \name -> Path.ext name

def main :: unit -> i32 = \() -> match suffix (ref "a.b") with | Some _ -> 0 | None -> 1
```

std の `Path.ext` は、本体で `Path.base` を呼びます（`std/Path.tz` の 68 行）。

- 実際の結果: 2 つに分けた経路は両方とも見つかりますが、つないだ経路は「ない」と答えます。

| コマンド（どれも `tsuzuri kg` に続ける） | 結果 |
| --- | --- |
| `path Main.main Path.ext` | `summary: 2 steps` |
| `path Path.ext Path.base` | `summary: 1 step` |
| `path Main.main Path.base` | `summary: no path within depth 8`。JSON は `"found":false` |
| `callees Main.main --depth 8` | `Main.suffix` と `Path.ext` の 2 件。`Path.ext` が呼ぶ `Path.base` などは出ない |
| `callers Path.base --depth 8` | `Path.ext` の 1 件。`Main.suffix` と `Main.main` は出ない |

`Main.tz` に `Path.base` をじかに呼ぶ関数を足すと、`callers Path.base` は、その関数だけを答え、今度は std の `Path.ext` を出しません。

- 期待する結果と根拠: `docs/architecture/02-build-cache-and-platform.md` の「知識グラフの照会と変更の影響」は、「`callees` と `path` は始点を宣言する知識グラフ、`callers` はプロジェクトのものから」たどると定めています。結果はこのとおりです。しかし、利用者が読む文書は、`path` を「2 つのシンボル間の最短エッジ列を探索」（`tsuzuri-docs/docs/compiler/knowledge-graph.md`）と説明し、「解析範囲の既知の制限」（`knowledge-graph-format.md`）にもこの境界を書いていません。深さ 8 に収まる経路があるのに `no path within depth 8` と答えるのは、誤りです。
- 原因（行番号は HEAD `53d32133` のもの）: `src/kg/query.rs` の `graph_data`（579 行）が、プロジェクトか std のどちらか 1 つの知識グラフを選び、`calls`（596 行）と `path`（835 行）はその中だけを探します。プロジェクトの知識グラフでは、std の関数は辺の終点にしか現れません。どちらの関数も、ほかの知識グラフに続きがあることを調べません。

## 進め方

1. 範囲は変えずに、答えが途中で止まったことを出力に書きます。std の関数かどうかは、選んだ知識グラフに宣言のノードがない ID（`data.node(id)` が `None`。手順 2 の 2 つを除く）で判定します。std の知識グラフを新しく読む必要はありません。
   - `callees`: たどった深さが `--depth` より浅いところに、宣言のノードがない ID があれば、`summary:` の前に `note: calls inside std are not followed; ask for a std function by its ID (tsuzuri kg callees Path.ext)` を足します。例の ID は、最初に見つかったものにします。
   - `callers`: std の ID を尋ねたときは、いつも `note: only callers in the project are listed`（std の知識グラフを使ったときは `only callers in std are listed`）を足します。
   - `path`: 見つからず、`--rel` に `calls` があり（既定）、深さの上限より浅いところで宣言のノードがない ID に届いていたときは、`summary: no path within depth 8 (calls inside std are not followed)` にします。
   - JSON の `summary` の行には、上の場合だけ `"stopped_at_std":true` を足します。
2. 次の 2 つも同じ条件に当てはまりますが、std の中に続きの呼び出しがないので、知らせません。
   - 組み込み関数（`assert` など）: `crate::check::Builtin` の名前と比べて除きます。
   - 組み込みの class のメソッド（`$"{m}"` が呼ぶ `Display.display` など）: 最後の `.` より前を `crate::check::is_builtin_class` に渡して除きます。この関数の `#[cfg(test)]` は外します。除かないと、文字列の補間を使う関数のすべてに `note:` が出て、勧めた `tsuzuri kg callees Display.display` は 0 件と答えます。
3. `tests/kg_query.rs` の `forward_queries_of_std_functions_walk_the_std_graph` に、上の表の 3〜5 行目のテキストと JSON を足します。`tests/golden/kg/queries/callees_main_3.txt` は、深さ 2 で `IO.puts` と `IO.run` に届くので、`note:` の行を足します。
4. `tsuzuri-docs/docs/compiler/knowledge-graph-format.md` の「解析範囲の既知の制限」と `mcp.md` の `tz_path`・`tz_callers` の行に、この境界と `stopped_at_std` を書きます。

## 受け入れ条件

- [ ] `tsuzuri kg path Main.main Path.base` が、`summary: no path within depth 8 (calls inside std are not followed)` で終わる。`--json` の `summary` に `"stopped_at_std":true` がある。
- [ ] `tsuzuri kg callees Main.main --depth 8` と `tsuzuri kg callers Path.base --depth 8` に、手順 1 の `note:` の行が出る。
- [ ] `tsuzuri kg callees Main.suffix`（深さ 1）と、std の関数を呼ばない関数の `callees`・`path` の出力は、今と同じである（`tests/golden/kg/queries/` で変わるのは `callees_main_3.txt` だけである）。`assert` と `$"{n}"` だけを使うテストの `callees --depth 8` にも、`note:` の行は出ない。
- [ ] `cargo nextest run --locked --test suite_tooling kg_query` が通る。

## 対象外

- 2 つの知識グラフをまたいでたどること。ID は同じ形なので後から足せるが、std の知識グラフを作る時間が、プロジェクトだけの照会にもかかるようになる。
