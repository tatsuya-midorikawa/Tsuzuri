# GA42: 共存する系列（E30）の内部のセグメント（`1_2_0_common`）が、知識グラフ・`tsuzuri doc`・`-g` のデバッグ情報・MCP のパスに出て、知識グラフの brief は 2 つの系列の項目を 1 つのモジュールにまとめる。依存パッケージの `export def` は `"export": true` と記録され、`origin` に版がない

| 項目 | 内容 |
| --- | --- |
| ID | GA42 |
| 分類 | 不具合（ツールの出力の表示と、知識グラフの brief の内容。E29・E30 の残り。コンパイルの結果と生成コードは変わらない） |
| 優先度 | P3（同じパッケージの 2 つの系列が共存するグラフと、依存パッケージの `export def` だけで起きる。brief は AI のエージェントが読むので、2 つの系列の項目を取り違えさせる） |
| 規模 | M（知識グラフの捕捉と brief、`tsuzuri doc` のファイル名、デバッグ情報の名前、MCP のパス、メッセージ 1 つ） |
| 依存 | [PW05](../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md), ([GA43](GA43-build-and-test-for-another-target-rewrite-the-knowledge-graph.md)) |
| 後続 | [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md) |
| 関連 | [E30](_completed/E30-package-series-isolation-and-scoped-deps.md)（仕様 3 の知識グラフの訂正と、「残した制約」の 2・3・5 つ目）, [E29](_completed/E29-tzlib-distribution-registry-and-mvs.md)（ルートが名指しした `.tzlib` の版のメッセージ）, [G27](_completed/G27-build-time-kb.md)（知識グラフ）, [G29](_completed/G29-mcp-server.md)（MCP）, [E33](E33-isolate-packages-whose-source-namespaces-collide.md)（セグメントを付けるグラフを増やす） |
| 親 | [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)（Wave 9。トレイン 1 の 9 番目のコミット） |
| 状態 | done |
| 起票 | 2026-12-17（Wave 5（PW05）の実装・レビューで見つけた問題。HEAD `f934cba6` と Wave 5 のトレイン） |
| 承認 | 不要（表示と brief の修正。知識グラフの `export` の値の意味は D1） |
| 影響 | 同じパッケージの複数の系列を読み込むプロジェクトの知識グラフ・`tsuzuri doc`・`-g`・MCP。依存パッケージの `export def` の知識グラフの `export`（系列が 1 つのグラフも） |
| 主な影響ファイル | `src/kg_capture.rs`, `src/kg/brief.rs`, `src/kg/model.rs`, `src/docgen.rs`, `src/llvm_debug.rs`, `src/mcp/check.rs`, `src/driver/project.rs`, `src/package.rs`, `tests/packages.rs`, `docs/architecture/02-build-cache-and-platform.md` |
| 再現 | 「現状」を参照 |

## 実装者向け早見

- **Wave 9 の子チケット**: Wave 9（親 [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)）が子チケットとして引き受ける（2026-12-17）。トレイン 1 の 9 番目（最後）のコミットにする（`GA41` → `GA37` → `E38` → `GA36` → `GA39` → `GA40` → `GA38` → `GA43` → `GA42`）。`_features/README.md`・`_perfs/README.md` の行の更新と、`docs/language.md`・`docs/architecture.md` の再合成は、このコミットにまとめる。
- 規則は 1 つです: 利用者に見せる名前とパスは、内部のセグメントを使わず、ソースが書く名前とパッケージの名前・版で示す（E30 の診断の `package_note` と同じ考え）。系列が 1 つのグラフの出力は変えません（`export` の値を除く。D1）。

## 現状

- 再現（2026-12-17、macOS Arm64、Wave 5 のトレインの E31 の dev ビルド）: `common` 1.2.0 と 2.0.0（どちらも名前空間 `Common`、`Value.tz` に `export def make` と `record Token`）を `.tzlib` にし、`liba` が 1.2.0、`libb` が 2.0.0 を path の `.tzlib` で名指し、アプリケーションが `liba`・`libb` の `.tzlib` を名指すグラフ。`tsuzuri run` は正しい値（`4`）を出す。

| 出力 | 今の値 |
| --- | --- |
| 知識グラフの `nodes.jsonl` の `make` | `"export":true`、`"origin":"dependency:common"`（2 つの系列で同じ）、`"span":{"path":"1_2_0_common/Common/Value.tz",…}` と `2_0_0_common/…`。node の ID は `Common::Value.make` と `Common::Value#2.make#2` |
| 系列が 1 つのグラフ（`common` 1.2.0 だけ） | `"export":true`、`"origin":"dependency:common"`、`"path":"Common/Value.tz"` |
| 知識グラフのファイル名 | `brief/L1/1_2_0_common.Common.Value.md`・`2_0_0_common.…`、`layout/1_2_0_common.Common.Value.jsonl`・`2_0_0_common.…`。`facts/` は `2_0_0_common.Common.Value.jsonl` の 1 つだけで、2 つの系列の facts が入る |
| `brief/L0.md` | `- Common::Value (1_2_0_common/Common/Value.tz): record Token, Token; def make, make, token, token` と `- Common::Value#2 (2_0_0_common/Common/Value.tz): (no public items)`。「Exports」に 2 つの `make`、「Dependencies」は `Libb::Api -> Common::Value`（2.0.0 は `Common::Value#2`） |
| `brief/L1/2_0_0_common.Common.Value.md` | 見出しが `# Common::Value (1_2_0_common/Common/Value.tz)` で、2 つの系列の 6 項目（`record Token` が 2 つなど）を並べる |
| `tsuzuri doc` のファイル名 | `1_2_0_common.Common.Value.md`・`2_0_0_common.Common.Value.md`（見出しと索引の文は `Common::Value (package common 1.2.0)` で正しい） |
| `tsuzuri build -g -O0 --emit llvm` | `DISubprogram(name: "1_2_0_common.Common.Value.make"`、`"2_0_0_common.Common.Value.token"` など |
| MCP の `tz_check`・`tz_fix_plan` のパス | ルートの外の依存パッケージのファイルは `source.relative_path`（`src/mcp/check.rs` の `shown_path`）で示すので、`1_2_0_common/Common/Value.tz` になる（コードを読んで確かめた） |
| `E1011`（`incompatible_dependency_versions`） | ルートが `common` 1.2.0 と 2.0.0 の `.tzlib` を名指し、依存パッケージが `3.0.0` を要求すると、`…but the root package provides version 1.2.0 and 2.0.0; provide common 3.0.0 or a later compatible version` |

- `kg verify` は通ります（node の ID は E30 のとおり別です）。
- 原因: 知識グラフの `export` は構文の印（`kg_capture.rs` の `node.export = declaration.exported`）で、E30 が依存パッケージの関数の `exported` を落とした型検査の結果を見ていません。`origin` は `format!("dependency:{}", package.name)` です。brief・facts・layout のまとめ方とファイル名、`tsuzuri doc` のファイル名、デバッグ情報の名前、MCP のパスは、内部のモジュールのキーかソースの `relative_path`（E30 から instance のディレクトリで始まる）から作ります。brief は、表示のモジュール名（`Common::Value`）でまとめるので、2 つの系列を 1 つにします。メッセージは `versions.join(" and ")` です。

## 修正方針

1. 知識グラフ:
   - `export` を、コンパイラがホストのシンボルを作るか（型検査の結果の `exported`）にする（D1）。`signature` の文（`export def make …`）は書いたとおりに残す。
   - 系列のセグメントを持つパッケージの `origin` を `dependency:common@1.2.0` にする（D2）。セグメントのないパッケージは今の `dependency:common` のままにする。
   - `span.path` と edges のパスから、セグメントを除く（パッケージのルートからのパス。どの系列かは `origin` が示す）。
   - brief・facts・layout は、表示のモジュール名ではなくモジュールの node（`Common::Value` と `Common::Value#2`）ごとにまとめ、ファイル名も node の ID から作る（L2 の `Common.Value%232.make%232.md` と同じ規則）。
2. `tsuzuri doc` のファイル名を、セグメントの代わりにパッケージの名前と版で区別する（D3）。系列が 1 つのグラフのファイル名は変えない。
3. `-g` の `DISubprogram` の名前から、セグメントを除く。同じ名前の関数が複数の系列にあるときは、名前の後ろに `@common-1.2.0` のように付ける（D3）。`linkageName`（シンボル）は変えない。
4. MCP のパスは、1 の `span.path` と同じ規則にする。
5. メッセージは、版が 2 つ以上のとき `provides versions 1.2.0 and 2.0.0`（3 つ以上は `1.0.0, 1.2.0, and 2.0.0`）にする。

## 変えてはいけない意味

- 生成コード、シンボル、診断の文（5 のメッセージを除く）、lockfile、`.tzlib`。
- 系列が 1 つのグラフの知識グラフ・`tsuzuri doc`・デバッグ情報（D1 の `export` の値を除く）。
- 知識グラフの node の ID（E30 の訂正）。

## テスト計画

- `tests/packages.rs` に、「現状」の 2 つの系列のグラフ（既存の E30 のテストの組み立て方を使う）で、次を確かめるテストを足す: `nodes.jsonl` と `edges.jsonl` と知識グラフのファイル名に `_common` が出ないこと、2 つの `make` の `origin` が `dependency:common@1.2.0` と `@2.0.0` であること、`brief/L0.md` の 2 つのモジュールがそれぞれの系列の項目だけを挙げること、`export` が偽であること、`tsuzuri doc` のファイル名と `-g` の IR の `DISubprogram` の名前にセグメントがないこと、5 のメッセージ。
- 系列が 1 つのグラフで、知識グラフ（`export` を除く）・`tsuzuri doc` の出力・`-g` の IR が修正の前と同じバイト列であること。

## 受け入れ条件

- [x] 「現状」の表の出力のどれにも、内部のセグメントが出ない。
- [x] brief・facts・layout が、系列ごとに別の項目とファイルになる。
- [x] 依存パッケージの `export def` の `export` が偽になり、その理由が設計文書にある。
- [x] `kg verify` と、知識グラフの既存のテスト（`tests/kg.rs` と golden）が通る。期待値を変えたものは、理由を PR に書く。（golden の更新は 0 件）

## 落とし穴

- `export` の値は、系列が 1 つのグラフでも変わる（依存パッケージの `export def`）。知識グラフの golden に依存パッケージの `export def` があれば、期待値が変わる。
- Windows の CodeView も同じ名前を使う（`windows.yml` で確かめる。Wave 9 のトレイン 1 は `ci:full`）。
- [E33](E33-isolate-packages-whose-source-namespaces-collide.md)（トレイン 2）は、セグメントを付けるグラフを増やす。E33 はこのチケットの規則を保つ。

## 決定事項

- **D1**（委任で決定。既定案）: 知識グラフの `export` は、ホストのシンボルの有無を示す（言語仕様の「`export` は C 言語や WASM ホスト環境に対する公開指定」）。E30 から依存パッケージの `export def` はホストのシンボルにならないので、偽にする。構文の印は `signature` の文に残る。
- **D2**（委任で決定。既定案）: 版を `origin` に入れるのは、系列のセグメントを持つパッケージだけにする。系列が 1 つのグラフの知識グラフを変えないためである。
- **D3**（委任で決定。既定案）: `tsuzuri doc` のファイル名は `Common.Value@common-1.2.0.md`、デバッグ情報の名前は `Common.Value.make@common-1.2.0` の形にする（`@` の後ろはパッケージの名前と版）。実装の時点で、ドキュメントのリンクとデバッガーの名前の表示で使えない文字があれば、別の区切りにして理由を書く。

## 実装と検証

- `src/package.rs`: `instance_tag`（`common-1.2.0`）と `without_instance_path`（先頭の `1_2_0_common/` を除去）を追加。
- `src/kg_capture.rs`: 依存パッケージの `node.export` を `false` に変更（`signature` の `export def` 表記は維持）、セグメント付きパッケージの `origin` を `dependency:<name>@<version>` に変更（セグメントなしは不変）。`ids::disambiguate` 後に確定したモジュールノード ID を `modules`・`module_ids`・`node.module`・`test.module` へ反映し、2 つの系列の項目が混ざる不具合を解消。
- `src/kg/write.rs`・`src/kg/model.rs`・`src/kg/layout.rs`・`src/kg/brief.rs`・`src/kg/build.rs`・`src/kg/store.rs`: `write::module_file_key`（`key` からセグメントを除き、ノード ID の `#n` 接尾辞を保持して `%232` で符号化。単一系列および root モジュールのファイル名は完全に不変のため golden 更新 0 件）を追加し、`brief/L1/`・`facts/`・`layout/`・`build_dependency_graph`・`splice`・`KgData::fact` で使用。`SpanTable`・`dependency_paths`・`diagnostics_jsonl`・`ModuleEntry::path` に `without_instance_path` を適用。
- `src/docgen.rs`: セグメント付きパッケージのファイル名（および `index.md` のリンク）を `<module>@<pkg>-<version>.md` に変更（セグメントなしは不変）。
- `src/llvm_debug.rs`: `DISubprogram` の `name` のセグメントを除いて `@<pkg>-<version>` を付与（`linkageName` は不変）。
- `src/mcp/check.rs`: `shown_path` に `without_instance_path` を適用し、単体テストを追加。
- `src/driver/project.rs`: `incompatible_dependency_versions` を 2 件で `provides versions A and B`、3 件以上で `provides versions A, B, and C` に変更（1 件は `provides version A` のまま）。
- 文書: `docs/architecture/02-build-cache-and-platform.md` を更新。
- テスト: `tests/packages.rs` に `coexisting_series_outputs_hide_instance_segments_and_mark_dependency_exports_false` を追加。
- 検証: `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --lib --bins -- -D warnings`、`cargo nextest run --locked --lib -E 'test(/^mcp::check::/)'`、`cargo nextest run --locked --test suite_tooling -E 'test(/^(packages|kg|kg_brief|kg_build|kg_query|kg_impact)::/)'` 通過。Windows の CodeView 名は `windows.yml` で確認予定。
