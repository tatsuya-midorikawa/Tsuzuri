# GA43: ソースがターゲットで変わるプロジェクトで、ホストと違うターゲットの `build`・`test`（`-O0`）が、プロジェクトの知識グラフ（`target/tz/kg`）をそのターゲットのソースで書き換え、`manifest.json` にターゲットが残らない（`check --target` は E31 で書かなくなった）。そのグラフは `E2009` の理由が「sources changed」になり、`test --affected` の BASE にするとターゲットの違いを変更として数える

| 項目 | 内容 |
| --- | --- |
| ID | GA43 |
| 分類 | 不具合（知識グラフ。E31 の残り） |
| 優先度 | P3（知識グラフが、ホストではないターゲットのソースを何も示さずに表す。`kg` のコマンドの既定（グラフを作り直してから答える）と、ホストの `check` は直る。誤ったコードは作らない） |
| 規模 | M（知識グラフの書き出しの条件、`manifest.json` のフィールド 1 つ、`E2009` の理由、`test --affected`・`kg impact` の BASE の確認、テスト、文書） |
| 依存 | [PW05](../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md), ([GA38](GA38-fmt-and-package-hash-walks-ignore-nested-package-roots.md)) |
| 後続 | [GA42](GA42-tool-outputs-show-instance-segments-of-coexisting-series.md), [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md) |
| 関連 | [E31](_completed/E31-manifest-target-sources-and-check-target.md)（レビュー指摘への対応の 5 と、「残した課題」の 2 つ目）, [E32](_completed/E32-cfg-conditional-compilation-attribute.md)（`@cfg` もソースをターゲットで変える。E32 の統合で、知識グラフの入力のハッシュにターゲットが入った）, [E37](E37-cfg-residuals-duplicate-notes-hints-and-declaration-order.md)（E32 の統合の報告の 2 項目を、このチケットに入れた。E37 の D1）, [G27](_completed/G27-build-time-kb.md)・[G28](_completed/G28-kb-query-and-impact.md)（知識グラフと `test --affected`）, [PB41](../_perfs/_completed/PB41-elide-release-kg-and-parallel-debug-kg-publish.md)（既定で知識グラフを書くのは `check` と `-O0` の実行） |
| 親 | [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)（Wave 9。トレイン 1 の 8 番目のコミット） |
| 状態 | done |
| 起票 | 2026-12-17（Wave 5（PW05）の実装・レビューで見つけた問題。HEAD `f934cba6` と Wave 5 のトレイン）。2026-12-18 に、E32 の統合の報告の 2 項目（ほかのターゲットのグラフの `E2009` の理由と、`test --affected` の比較）を足した |
| 承認 | 不要（E31 が `check` に決めた規則（知識グラフはホストのターゲットのソースを表す。委任で決定）を、ほかのコマンドに広げる） |
| 影響 | `[sources]` か `@cfg` でソースがターゲットで変わるプロジェクト（`Project::cache_target` が `Some`）の、ホストと違う `--target` の `build -O0`・`test`。知識グラフを読む `kg` のコマンド（`--no-refresh`）、`test --affected`、`kg impact --from` |
| 主な影響ファイル | `src/main.rs`, `src/kg/settings.rs`, `src/kg/manifest.rs`, `src/kg/open.rs`, `src/kg/impact.rs`, `tests/packages.rs`, `docs/language/01-overview-and-declarations.md`, `docs/architecture/02-build-cache-and-platform.md` |
| 再現 | 「現状」を参照 |

## 実装者向け早見

- **Wave 9 の子チケット**: Wave 9（親 [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)）が子チケットとして引き受ける（2026-12-17）。トレイン 1 の 8 番目のコミットにする（`GA41` → `GA37` → `E38` → `GA36` → `GA39` → `GA40` → `GA38` → `GA43` → `GA42`）。`_features/README.md`・`_perfs/README.md` の行の更新と、`docs/language.md`・`docs/architecture.md` の再合成は、トレインの最後のコミットにまとめる。
- E31 の `check` の規則を `build`・`run`・`test` にそろえ、ソースがターゲットで変わるプロジェクトのグラフにはターゲットを記録します。読む側は、そのターゲットで `E2009` の理由を書き、`test --affected`・`kg impact` の BASE のターゲットの違いを見つけます。

## 現状

- 再現（2026-12-17、macOS Arm64、Wave 5 のトレインの E31 の dev ビルド）: `[sources]` に `macos = ["Mac"]`・`wasm = ["Wasm"]`・`linux = ["Linux"]`・`windows = ["Windows"]` を書き、各ディレクトリの `Plat.tz`（`namespace App`）が `name` を定義し、`Main.tz` が `Plat.name ()` を呼ぶプロジェクト。各コマンドの後の `target/tz/kg/nodes.jsonl` が示すファイル:

| 実行（順に） | 知識グラフが示すファイル |
| --- | --- |
| `check app` | `Mac/Plat.tz` |
| `build app --target wasm32 -O0 -o app.wasm` | `Wasm/Plat.tz` |
| `check app --target wasm32` | `Wasm/Plat.tz`（E31: 書かないので前のまま） |
| `check app` の後の `test app --target wasm32` | `Wasm/Plat.tz` |
| `check app` の後の `build app --target x86_64-pc-windows-msvc -O0 …` | `Windows/Plat.tz`（この機械にはそのターゲットの C ヘッダーがなく、ランタイムのコンパイルが `E2002` で失敗するが、知識グラフは書き換わる） |

- `manifest.json` には、ターゲットのフィールドがありません（`schema`・`compiler`・`edition`・`project`・`version`・`complete`・`source_hash`・`counts`・`modules`・`files`）。
- `run --target wasm32` は `E2000`（`run` はネイティブのターゲットだけ）です。
- 原因: E31 は、`cli` で、`Project::cache_target` が `Some` でホストと違うターゲットの `check` だけ、知識グラフの設定を外しました（`--kg`・`TSUZURI_KG=1` のときは書く）。`build`・`run`・`test` は変えていません（E31 の「残した課題」）。`test --affected BASE` と `kg impact` は、2 つのグラフの違いから実行するテストを選ぶので、違うターゲットのグラフどうしを比べると、ターゲットの違いを変更として扱います。

### E32 の統合の後（2026-12-18 に追記）

E32 の統合で、`kg::input::source_hash` は、`Project::cache_target` が `Some` のプロジェクトでターゲットを含むようになりました（E32 の「レビューの後に見つけた不具合」）。ほかのターゲットで書いたグラフは、このマシンでは古い（stale）と判定され、作り直してから答える `kg` のコマンドは、このマシンのグラフに作り直します。残った 2 つを、Wave 5 のトレインの release のビルド（`tsuzuri-train-release`）で確かめました（macOS Arm64）。

- **`E2009` の理由（項目 3）**: `[sources]` のプロジェクト（上と同じ形）と `@cfg` のプロジェクト（`@cfg(os = "macos")` と `@cfg(family = "wasm")` の `name`）のどちらでも、`check` の後の `build --target wasm32 -O0` が知識グラフを wasm のソースで書き換えます（`[sources]` では `Wasm/Plat.tz`）。`manifest.json` にターゲットはありません。その後の `tsuzuri kg brief --project --path <dir> --no-refresh` は、`E2009`（`the KG at '…/target/tz/kg' is stale (sources changed); run tsuzuri kg build`）で止まります。変わったのはターゲットだけで、ソースは変わっていません。`kg::manifest::judge` は `source_hash` の違いしか見ないので、理由を `sources changed` と書きます。
- **`test --affected` と `kg impact`（項目 4）**: BASE がグラフのディレクトリのとき、`test --affected` は BASE を鮮度を判定せずに読み（`base_graph`）、この実行のグラフ（作り直したもの）と比べます。

| プロジェクト | BASE | 結果 |
| --- | --- | --- |
| `[sources]`（テスト 2 つ。ソースは変えていない） | `build --target wasm32 -O0` が書いた `target/tz/kg` | `affected: 1 of 2 tests (…/target/tz/kg)`（`App::Plat` が変わったと数えた） |
| 同じ | `check` が書いたホストのグラフの写し | `affected: 0 of 2 tests` |
| `@cfg`（テスト 1 つ） | wasm のグラフ | `affected: all 1 tests (the manifest or a dependency changed)`（`source_hash` が違い、変わったモジュールがないとき） |
| 同じ（`kg impact --from <wasm のグラフ> --path <dir>`） | wasm のグラフ | `tests: all 1 (the manifest or a dependency changed)` |

- この例では、変更が届くテストを選び漏らしてはいません（選ぶテストが増える）。ただ、理由の文が違い、ターゲットの違いだけで `--affected` の絞り込みが効かなくなります。
- BASE がプロジェクトのディレクトリか git の版のときは、`select_affected`（`src/main.rs`）が BASE をこの実行のターゲットで読み込み、そのグラフを作り直すので、ターゲットは同じです（コードを読んで確かめた）。

## 修正方針

1. `build`・`run`・`test` も `check` と同じ規則にする: `Project::cache_target` が `Some` で、ターゲットがホストと違う実行は、知識グラフの既定の書き出しをしない（`--kg`・`TSUZURI_KG=1` のときは書く）（D1）。
2. `Project::cache_target` が `Some` のプロジェクト（ソースがターゲットで変わる）のグラフには、`manifest.json` に `"target"`（`TargetProfile::cache_key` の文字列）を記録する。ホストのグラフにも書く。ソースがターゲットで変わらないプロジェクトのグラフには書かない（今のグラフと同じバイト列）（D2）。
3. 知識グラフを読む側で、ターゲットを確かめる（D3）:
   - 作り直してから答える `kg` のコマンドは、今のとおり、このマシンのグラフに作り直す（E32 の統合の後の動作）。
   - 作り直さない読み（`--no-refresh`）の `E2009` は、`manifest.json` の `"target"` がこの実行のターゲットと違うとき、理由を `written for target wasm32, not aarch64-apple-darwin` のようにターゲットで書く（今は `sources changed`）。ソースも違うときは、今の理由のままにする。
   - `test --affected` と `kg impact --from`・`--to` の BASE がグラフのディレクトリのとき、BASE の `"target"` と、比べる相手（この実行のグラフ）のターゲットが違えば、両方のターゲットを挙げる `E2000` にする。BASE がプロジェクトのディレクトリか git の版のときは、今のとおり、この実行のターゲットで作り直す。
4. `docs/language/01-overview-and-declarations.md` の `check --target` の段落と、`docs/architecture/02-build-cache-and-platform.md` の知識グラフの書き出しの条件を合わせる。

## 変えてはいけない意味

- ソースがターゲットで変わらないプロジェクトの知識グラフ（`--target` の有無によらない）。
- ソースがターゲットで変わらないプロジェクトの `manifest.json` のバイト列（ターゲットで変わるプロジェクトには `"target"` が増える。D2）。
- `--kg`・`TSUZURI_KG`・`--kg-dir` の意味。

## テスト計画

- `tests/packages.rs`（E31 の `checks_for_another_target_keep_the_knowledge_graph_of_this_machine` の隣）: 「現状」のプロジェクトで、`build --target wasm32 -O0` と `test --target wasm32` の後も知識グラフがホストのソースを示すこと。`--kg` を付けると書き、`manifest.json` に `"target"` があること。その知識グラフを `kg brief --project --no-refresh` で読むと、理由にターゲットを書いた `E2009` になり、既定の `kg` のコマンドはホストのグラフに作り直すこと。`[sources]` と `@cfg` のプロジェクトで、wasm のグラフを BASE にした `test --affected` と `kg impact --from` が `E2000` になり、ホストのグラフを BASE にしたときは今のとおり選ぶこと（「E32 の統合の後」の表）。ソースがターゲットで変わらないプロジェクトでは、`--target wasm32` の `build -O0` が今のとおり知識グラフを書くこと。

## 受け入れ条件

- [x] 「現状」の表の 2 行目・4 行目・5 行目の後も、知識グラフがホストのソース（`Mac/Plat.tz`）を示す。
- [x] ソースがターゲットで変わるプロジェクトのグラフに `"target"` があり、`--no-refresh` の `E2009` がターゲットの違いを理由に書き、`test --affected`・`kg impact` がほかのターゲットの BASE を `E2000` で拒否する。
- [x] ソースがターゲットで変わらないプロジェクトの知識グラフが、修正の前と同じバイト列である。

## 対象外

- 知識グラフをターゲットごとに別のディレクトリへ書くこと。
- `kg` のコマンドに `--target` を足すこと。

## 決定事項

- **D1**（委任で決定。既定案）: `build`・`run`・`test` も、E31 の `check` と同じく、ソースがターゲットで変わるプロジェクトでホストと違うターゲットのときは、既定で書かない。理由: 知識グラフはホストのターゲットのソースを表す（E31 の委任で決定）。別案: 書いて、`manifest.json` のターゲットで区別する（読む側のすべてが確かめる必要がある）。
- **D2**（委任で決定。既定案。2026-12-18 に変更）: `"target"` は、ソースがターゲットで変わるプロジェクト（`Project::cache_target` が `Some`）のグラフに、ホストのグラフも含めて置く。ソースがターゲットで変わらないプロジェクトのグラフには置かず、バイト列を変えない。ホストのグラフに書かないと、ほかの機械で書いたグラフや、`--target` の違う実行と比べるときに、ターゲットが分からないためである。最初の案（ホストと違うターゲットのグラフにだけ置く）は、この理由で変えた。知識グラフの形式の番号（`tz-kg/1`）を上げるかは、G27 の形式の規則（フィールドを足す変更の扱い）に従って実装の時点で決め、理由を書く。
- **D3**（委任で決定。既定案）: 比べる 2 つのグラフのターゲットが違うときは、黙って比べず `E2000` にする。比べると、ターゲットの違いが変更として数えられ、選ぶテストが変わるか、すべてのテストになる（「E32 の統合の後」の表）。`--no-refresh` の読みは、E32 の統合で `E2009` になったので、理由の文だけを直す。

## 実装と検証

- `src/main.rs`: `kg_settings` フィルタから `|| arguments.action != Action::Check` を外し、`build`・`run`・`test`・`check` のすべてで `cache_target.is_some() && target != host` のときに既定の KG 書き出しを抑止（`--kg` / `TSUZURI_KG=1` は維持）。
- `src/kg/manifest.rs`: `SCHEMA = "tz-kg/1"` を維持（`target` は `cache_target.is_some()` のみ出力される追加の任意フィールドであり、ターゲット非依存プロジェクトの `manifest.json` バイト列が変わらないため）。`Manifest::target: Option<String>` と `Freshness::Stale(Cow<'static, str>)` を追加。
- `src/kg/input.rs`: `source_hash_for_profile` を追加。`project.sources` と `project.inactive` を各パッケージの `SourcesSettings::selects`（`source.path.strip_prefix(&package.root)`）で絞り込み、`profile.cache_key()` をハッシュに含める。
- `src/kg/open.rs`・`src/main_kg.rs`: `refine_freshness` で `manifest.target` が `TargetProfile::from_cache_key` 経由で `source_hash_for_profile` と一致すれば `written for target <actual>, not <expected>` を返す。
- `src/kg/store.rs`・`src/kg/impact.rs`・`src/kg/build.rs`・`src/kg/std_kg.rs`: `Meta::target` と `impact::check_targets` を追加し、`select_affected` と `impact_graphs` で異ターゲット比較を `E2000` で拒否。
- 文書: `docs/language/01-overview-and-declarations.md`、`docs/architecture/02-build-cache-and-platform.md` を更新。
- テスト: `tests/packages.rs` の `checks_for_another_target_keep_the_knowledge_graph_of_this_machine` を拡張。
- 検証: `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --lib --bins -- -D warnings`、`cargo nextest run --locked --test suite_tooling -E 'test(/^(packages|kg_build|kg_impact|kg_query)::/)'` 通過。
