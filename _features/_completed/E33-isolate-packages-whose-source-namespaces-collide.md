# E33: ソースの `namespace` 宣言が同じモジュールの名前を作る 2 つのパッケージ（系列）を、マニフェストの名前空間が違っても分離する（E30 の仕様 2 の「モジュールフルパス」の部分）

| 項目 | 内容 |
| --- | --- |
| ID | E33 |
| 分類 | 機能の追補（E30 の残り。今は `E1011` で拒否される構成を受け付ける） |
| 優先度 | P3（マニフェストの名前空間を変えた 2 つの系列と、ソースが同じ名前空間を宣言する 2 つのパッケージだけで起きる。今の動作は明示的な拒否で、誤った結果は出さない） |
| 規模 | L（依存パッケージのソースのヘッダーを、キーを決める前に読む段。セグメントの規則の拡張。`relative_path`・`PackageScope`・キャッシュのキーを、セグメントを決めた後に作る。字句解析を 2 回しない受け渡し） |
| 依存 | [PW05](../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md), ([E37](E37-cfg-residuals-duplicate-notes-hints-and-declaration-order.md)) |
| 後続 | [E34](E34-registry-index-entry-with-several-series-of-one-package.md), [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md) |
| 関連 | [E30](_completed/E30-package-series-isolation-and-scoped-deps.md)（仕様 2。PR #338 の Copilot のレビューの 4 と、「残した制約」の 7 つ目）, [GA42](GA42-tool-outputs-show-instance-segments-of-coexisting-series.md)（セグメントの表示）, [PB52](../../_perfs/_completed/PB52-reduced-analysis-root-name-rule-under-package-scope.md)（`package_summary::applies` はセグメントのあるグラフで縮小解析を使わない）, [G17](_completed/G17-incremental-compilation.md)（構文のキャッシュ） |
| 親 | [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)（Wave 9。トレイン 2 の 5 番目のコミット） |
| 状態 | done |
| 起票 | 2026-12-17（Wave 5（PW05）の実装・レビューで見つけた問題。HEAD `f934cba6` と Wave 5 のトレイン。PR #338 の返信で約束した追補） |
| 承認 | 不要（[GUIDE D-73](GUIDE.md#d-73-単一ファイルライブラリパッケージ-tzlib-とパッケージ系列別アイソレーションe28e30) で承認済みの E30 の仕様 2「manifest.namespace（またはモジュールフルパス）が重なる」を実装する。今受理されるグラフのキーと IR は変えない） |
| 手本にする既存実装 | セグメントの付け方: `src/driver/project.rs` の `load_packages`（`LoadedPackage::instance`）と `src/package.rs` の `instance_segment`。ソースのヘッダーだけを読む処理: `crate::declared_header`（言語サーバーの `ModuleNames` が使う）。モジュールのキー: `src/lib.rs` の `module_identity` |
| 主な影響ファイル | `src/driver/project.rs`, `src/lib.rs`, `src/package.rs`, `tests/packages.rs`, `tests/packages.mjs`, `docs/language/01-overview-and-declarations.md`, `docs/architecture/02-build-cache-and-platform.md` |
| 再現 | 「現状」を参照 |

## 実装者向け早見

- **Wave 9 の子チケット**: Wave 9（親 [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)）が子チケットとして引き受ける（2026-12-17）。トレイン 2 の 5 番目のコミットにする（`PB52` → `E35` → `E36` → `E37` → `E33` → `E34`）。`_features/README.md`・`_perfs/README.md` の行の更新と、`docs/language.md`・`docs/architecture.md` の再合成は、トレインの最後のコミットにまとめる。
- セグメントを付けるかどうかを、マニフェストの名前空間だけでなく、ソースが作るモジュールの名前でも決めます。重なりのないグラフのキーと IR は 1 byte も変えません。
- PR の前に、独立したレビューを受けます（キーとキャッシュのキーを変えるため。PW09 の「承認とレビューの一覧」）。

## 現状

- 再現（2026-12-17、macOS Arm64、Wave 5 のトレインの E31 の dev ビルド）: `common` 1.2.0（マニフェストの `namespace = "CommonV1"`）と 2.0.0（`namespace = "CommonV2"`）が、どちらも `Value.tz` で `namespace Acme::Common` と宣言する。`liba` が 1.2.0、`libb` が 2.0.0 を `.tzlib` で名指し、アプリケーションが `liba`・`libb` を名指す。

```text
$ tsuzuri run app
…/packages/tzlib/a0b1705e…/Value.tz:1:11: error[E1011]: module 'Acme::Common::Value' is declared by more than one file; rename a file or change its namespace
  1 | namespace Acme::Common
    |           ^
```

- 原因（E30 の記録）: セグメントを付けるかどうかは、ソースを読む前に `load_packages` がマニフェストの名前空間だけで決めます（`load_from_root_with` がキーのディレクトリを決める）。ソースの `namespace` 宣言は、字句解析の後でしか分かりません。2 つの別のパッケージがソースで同じ名前空間を宣言する場合も、E30 より前から同じ `E1011` です。

## 仕様

E30 の修正者の提案（PR #338 の返信）をそのまま引用する。

> 問題: セグメントを付けるかどうかは `load_packages` がマニフェストの `namespace` だけで決めるので、マニフェストの名前空間が違い（`CommonV1`・`CommonV2`）、ソースの `namespace` 宣言が同じ名前空間を書く 2 つの系列や 2 つのパッケージは、モジュールのキーが重なる（入れ子の名前空間のパスで重なる場合も同じ）。現在の動作: `E1011`（`module ... is declared by more than one file`）で拒否される。提案: マルチパッケージのグラフに限り、キーを決める前に依存パッケージのソースのヘッダー（`namespace` 宣言）を読み、セグメントのないキーがほかのパッケージと重なるパッケージにもセグメントを付ける。読んだ宣言は解析に渡して同じソースを 2 回字句解析しない。`relative_path`・`PackageScope`・キャッシュのキーはセグメントを決めたあとで作り、重なりのないグラフのキーと IR は変えない。

1. パッケージが 2 つ以上あるグラフだけで、キーを決める前に、依存パッケージの各ソースのヘッダー（`namespace` 宣言）を読み、セグメントのないキー（モジュールのフルパス）を求める。
2. セグメントのないキーが、ほかのパッケージのキーと重なるパッケージ（入れ子の名前空間のパスで重なる場合を含む）にも、E30 と同じ規則でセグメントを付ける（`instance_segment`。パッケージの名前と版だけで決まる）。名前と `Version::series` が同じ 2 つのパッケージと、`version` が `MAJOR.MINOR.PATCH` でないパッケージは、今のとおり `E1011`（`ambiguous_package_root`）にする。
3. ルートのパッケージにはセグメントを付けない（E30 と同じ）。ルートのモジュールと依存パッケージのモジュールが重なるときは、依存パッケージの側にセグメントを付ける。
4. 読んだヘッダーは解析に渡し、同じソースを 2 回字句解析しない（`SourceInput` に持たせるか、構文のキャッシュと同じ鍵で共有する）。
5. `relative_path`・`PackageScope`・frontend cache と依存パッケージの要約のキーは、セグメントを決めた後に作る。

## 変えてはいけない意味

- 重なりのないグラフのモジュールのキー、`relative_path`、キャッシュのキー、生成 IR、診断（E30 の「変えてはいけない意味」）。
- 同じソースを 1 回だけ字句解析すること（`run-packages.mjs` の読み込みと解析の時間を変えない。PW09 の D4）。
- 2 つの系列のどちらの診断にも、内部のセグメントを出さないこと（E30 の `package_note`、[GA42](GA42-tool-outputs-show-instance-segments-of-coexisting-series.md)）。

## テスト計画

- `tests/packages.rs`:
  - 「現状」のグラフが動き、2 つの系列の値を正しく返すこと（native と `wasm32` の `-O0`・`-O3`。`tests/packages.mjs` の E30 の節に足す）。
  - ソースで同じ名前空間を宣言する、別の名前の 2 つのパッケージが、別々のパッケージから名指されるときに共存すること。入れ子の名前空間のパスで重なる場合も同じこと。
  - ルートのモジュールと重なる依存パッケージに、依存の側だけセグメントが付くこと。
  - 同じ名前と系列の 2 つのパッケージが、今のとおり `ambiguous_package_root` になること。
- 重なりのないグラフ（E30 の比較と同じ: 既存の入力 250 件と、ディレクトリ・`.tzlib`・URL の `.tzlib` の依存のグラフ 3 種）の IR とキャッシュのキーが、修正の前のコンパイラと同じこと。
- ヘッダーの読み込みが字句解析を増やさないことを、`TSUZURI_TIME_PASSES` の `parse` の時間と、構文のキャッシュの記録の数で確かめる。

## 受け入れ条件

- [x] 「現状」のグラフが `E1011` にならずに動く。
- [x] 重なりのないグラフのキーと IR が変わらない（既存の E28/E29/E30 テストと `packages_name_their_direct_dependencies_and_own_their_instances` が変更なしで通過）。
- [ ] `benchmarks/run-packages.mjs` の変種が 2% を超えて遅くならない（PW09 の D4）。※ release 計測は Phase 2 の合成で確認する。
- [ ] 言語仕様（セグメントを付ける条件）と設計文書、Tsuzuri-Reference の `docs/modules/packages.md` が同じ内容になっている。※ 章ファイル（`docs/language/01-overview-and-declarations.md`、`docs/architecture/02-build-cache-and-platform.md`）を更新済み。`docs/language.md`・`docs/architecture.md` の再合成と `Tsuzuri-Reference` 同期は未実施。

## 実装と検証

- `src/lexer.rs`: 先頭の `namespace` 宣言（および `include_usings = true` のときは後続の `[@cfg(...)] using` 行）だけを字句解析し、最初の非ヘッダートークンで停止する `lexer::lex_header` を追加。
- `src/lib.rs`: `read_header_path` を抽出し、`lex_header(..., false)` のみで `namespace` 宣言を読む `declared_namespace` を追加。`declared_header` も `lex_header(..., true)` へ切り替えて本文全体の不要な字句解析を排除。
- `src/driver/project.rs`: `load_from_root_with` を読み込み段階とキー確定段階へ分割。`packages.len() > 1` のときのみ、全ターゲットのユーザーソース（`inactive` を含む）に対して `declared_namespace` とセグメントなし `module_identity` を計算し、衝突する組に同じパッケージ名かつ `Version::series`（または非 semver）があれば `E1011`（`AmbiguousPackageRoot`）を報告、それ以外は非ルート側のパッケージに `instance_segment` を付与してから `relative_path`・`SourceFile::name`・`PackageScope` を確定する（ルートには付与せず、既存の `load_packages` のセグメントと衝突のないグラフのキー・IR は不変）。
- `tests/packages.rs` (`packages_whose_source_namespaces_collide_are_isolated`): マニフェストの名前空間が違う 2 つの `common` 系列、別名の 2 パッケージ、入れ子の名前空間パス衝突、ルート対依存（依存側のみセグメント付与）、同じ名前・系列の `ambiguous_package_root` を検証。
- `tests/packages.mjs`: E33 の `CommonV1`/`CommonV2`（どちらも `namespace Acme::Common`）を native / `wasm32` の `-O0`・`-O3` で検証。
- `docs/language/01-overview-and-declarations.md`、`docs/architecture/02-build-cache-and-platform.md` を更新。
- 検証:
  - `cargo fmt --all` / `cargo clippy --locked --workspace --lib --bins -- -D warnings`: 通過
  - `cargo nextest run --locked --test suite_tooling packages`: 通過
  - `cargo nextest run --locked --test suite_tooling lsp`: 通過
  - `node tests/packages.mjs target/debug/tsuzuri`: 通過（E33 の native / `wasm32` `-O0`/`-O3` を含む）
  - `node tests/frontend_cache.mjs target/debug/tsuzuri`: 通過
  - `TSUZURI_TIME_PASSES=1`（41 ファイルの 2 パッケージグラフ、debug ビルド）: `load` 0.983 ms（`namespace` なし）/ 1.109 ms（`namespace` あり、warm）、`parse` 1.919 ms / 1.892 ms（warm）、キャッシュファイル 5 個（`m`/`p`/`s`/`std` 各 1 件＋マーカー）で不変。

## 落とし穴

- `[sources]`（E31）と `@cfg`（E32）でソースはターゲットで変わる。ヘッダーを読む対象は、読み込みのすべてのソース（`Project::inactive` を含む）にするか、ターゲットのソースだけにするかで、セグメントがターゲットで変わりうる。セグメントがターゲットで変わらないように、すべてのターゲットのソースのヘッダーで決める。
- `package_summary::applies` は、セグメントを持つパッケージのあるグラフで縮小解析を使わない。セグメントを付けるグラフが増えると、縮小解析を使わないグラフも増える（意図どおり）。[PB52](../../_perfs/_completed/PB52-reduced-analysis-root-name-rule-under-package-scope.md) の計測には、セグメントのないグラフを使う。
- 言語サーバーの `ModuleNames` も、同じ規則のキーを使う（`scoped`）。

## 対象外

- ソースの `namespace` 宣言をパッケージの名前空間で書き換えること。
- 2 つのパッケージが同じファイルの名前を持つ場合の、エディターでのファイルの表示。
