# E34: registry の index の項目で、1 つのパッケージの複数の系列への依存を書けるようにする（今は、同じパッケージの 2 つの系列を要求するパッケージを `publish` できず、registry から取得もできない）

| 項目 | 内容 |
| --- | --- |
| ID | E34 |
| 分類 | 機能の追補（registry の index の形式の拡張。E30 の残り） |
| 優先度 | P3（`package` が同じ 2 つの項目を持つマニフェストのパッケージを、registry で配布するときだけ要る。path・git・`.tzlib` の依存では今も使える） |
| 規模 | M（index の項目の読み書き、版の解決の要求の集め方、`publish` と registry の取得の照合、テスト、文書） |
| 依存 | [PW05](../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md), ([E33](E33-isolate-packages-whose-source-namespaces-collide.md)) |
| 後続 | [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md) |
| 関連 | [E30](_completed/E30-package-series-isolation-and-scoped-deps.md)（PR #338 の Copilot のレビューの 5 と、「残した制約」の 6 つ目）, [E10](_completed/E10-package-registry.md)（index の形式と最小版選択）, [E29](_completed/E29-tzlib-distribution-registry-and-mvs.md)（`.tzlib` の項目） |
| 親 | [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)（Wave 9。トレイン 2 の 6 番目（最後）のコミット） |
| 状態 | done |
| 起票 | 2026-12-17（Wave 5（PW05）の実装・レビューで見つけた問題。HEAD `f934cba6` と Wave 5 のトレイン。PR #338 の返信で約束した追補） |
| 承認 | 承認済み（2026-12-21。全フェーズの自律設計判断の承認に基づき D1 を採用。新しい形の項目を置いた `index/<name>.json` は、このチケットより前のコンパイラでは読めない） |
| 手本にする既存実装 | index の読み書き: `src/package.rs` の `parse_index`・`render_index_entry`・`IndexEntry`。系列ごとの解決: `src/fetch.rs` の `Fetcher::select`（`(名前, 系列)` で引く `reached`）。公開と取得の照合: `fetch::publication`・`Fetcher::fetch_registry_package` |
| 主な影響ファイル | `src/package.rs`, `src/fetch.rs`, `tests/packages.rs`, `docs/language/01-overview-and-declarations.md` |
| 再現 | 「現状」を参照 |

## 実装者向け早見

- **Wave 9 の子チケット**: Wave 9（親 [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)）が子チケットとして引き受ける（2026-12-17）。トレイン 2 の 6 番目（最後）のコミットにする（`PB52` → `E35` → `E36` → `E37` → `E33` → `E34`）。承認が得られないときは、このコミットだけをトレインから外す（PW09 の D5）。`_features/README.md`・`_perfs/README.md` の行の更新と、`docs/language.md`・`docs/architecture.md` の再合成は、トレインの最後のコミットにまとめる。
- 今の 1 つの版を書く形は、読み書きとも変えません。新しい形は、1 つの名前に複数の系列を要求するパッケージの項目だけに使います。

## 現状

- 再現（2026-12-17、macOS Arm64、Wave 5 のトレインの E31 の dev ビルド。registry は `file:///` の index の git リポジトリで、`common` 1.0.0 と 2.0.0 の `.tzlib` を登録した）:

```text
both/Tsuzuri.toml
  [dependencies]
  common-v1 = { package = "common", version = "1.0.0", namespace = "CommonV1" }
  common-v2 = { package = "common", version = "2.0.0", namespace = "CommonV2" }

$ tsuzuri fetch both && tsuzuri build both --emit tzlib -o both.tzlib     # 通る
$ tsuzuri publish both --tzlib-url file:///…/both.tzlib
both/Tsuzuri.toml:7:1: error[E1011]: a published package can require one version of each package; 'common-v1' and 'common-v2' both require 'common', and a registry index entry lists one version for each package name
```

- `publish --git` も同じ `E1011` です。
- index の項目の `dependencies` は、パッケージの名前から版への対応です（`IndexEntry::dependencies: BTreeMap<String, Version>`。`parse_index` は、未知のキーと重複したキーを誤りにする）。そのようなマニフェストを持つ registry のパッケージは、`fetch` の照合（`Fetcher::fetch_registry_package`）で `it requires two versions of one package` の不一致（`E2007`、`registry_entry_mismatch`）になります（コードを読んで確かめた）。

## 仕様

E30 の修正者の提案（PR #338 の返信）をそのまま引用する。

> 問題: index の項目の `dependencies` はパッケージ名から版への対応なので、1 つのパッケージの 2 つの系列を要求するパッケージ（`package` が同じ 2 つの項目を持つマニフェスト）を表せない。現在の動作: `tsuzuri publish` は `E1011`（`incompatible_dependency_versions`）で拒否し、そのようなマニフェストを持つ registry のパッケージは `fetch` で index の項目と一致しない（`E2007` `registry_entry_mismatch`）とされる。提案: 1 つの名前に複数の系列の版を書ける項目の形（版の配列など）を足し、`parse_index`・`render_index_entry`・`Fetcher::select` の要求の収集と、`publication`・`fetch_registry_package` の比較を対応させる。1 つの版を書く今の形は、読み書きとも変えない。

1. 形（D2）: `"dependencies": {"common": ["1.0.0", "2.0.0"]}` のように、1 つの名前に、系列の違う版の配列を書ける。配列は版の昇順で、同じ系列の版を 2 つ持たない（持てば `registry_index_invalid`）。要素が 1 つの配列は書かない（1 つの版は今の文字列の形）。
2. `parse_index` と `render_index_entry` は両方の形を読み書きする。今の形の項目の読み書きの結果は変えない。
3. `Fetcher::select` は、項目の依存を `(名前, 系列)` ごとの要求として集める（E30 の `reached` と同じ単位）。
4. `fetch::publication` は、`package` が同じ 2 つの項目を、系列が違えば配列にまとめる。同じ系列を 2 回要求するときは、今の `E1011`（`incompatible_dependency_versions`）のままにする。`fetch_registry_package` は、マニフェストの要求を `(パッケージ, 系列)` ごとに集めて項目と比べる。

## 変えてはいけない意味

- 今の形の index の項目と、それを使うプロジェクトの解決、`Tsuzuri.lock`。
- 系列が 1 つのグラフの MVS の結果（E29・E30）。
- ネットワークに触れるのは `fetch` と `publish` だけであること。

## テスト計画

- `tests/packages.rs`（既存の `RegistryFixture`。ネットワークを使わない）:
  - 「現状」の `both` を `publish --tzlib-url` と `publish --git` で公開でき、出力の項目に配列の形があること（期待する文字列はテストに書く）。
  - その項目を index に置き、`both` を要求するアプリケーションの `fetch` が `common` の 2 つの系列を lockfile（`format` 3）に記録し、`run` が 2 つの系列の値を返すこと。
  - 配列の誤り（同じ系列の 2 つの版、要素が 1 つ、版でない文字列）が `registry_index_invalid` になること。
  - 今の形の項目の読み書きのテスト（`manifest_lock_and_index_name_tzlib_urls` など）が、期待値を変えずに通ること。

## 受け入れ条件

- [x] 承認が記録されている（2026-12-21、自律設計判断の承認に基づき D1 を承認済みとして「決定事項」に記録）。
- [x] 同じパッケージの 2 つの系列を要求するパッケージを公開・取得でき、今の形の項目の動作が変わらない。
- [ ] 言語仕様の registry の index の節と、Tsuzuri-Reference の `docs/modules/packages.md` が新しい形を書いている。※ `docs/language/01-overview-and-declarations.md`・`docs/architecture/02-build-cache-and-platform.md` を更新済み。`docs/language.md`・`docs/architecture.md` の再合成と `Tsuzuri-Reference` 同期は未実施。

## 実装と検証

- `src/package.rs`: `IndexEntry::dependencies` を `BTreeMap<String, Vec<Version>>` へ拡張。`parse_index` で単一版文字列 `"1.0.0"` と、要素数 2 以上・昇順・`Version::series` がすべて異なる配列 `["1.0.0", "2.0.0"]` の両形式を受理し、空配列・1 要素配列・非昇順・同一系列重複・非文字列・不正版文字列を `registry_index_invalid` で拒否（総要求数 1024 上限）。`render_index_entry` は 1 要素なら従来どおり文字列、2 要素以上なら JSON 配列で出力する。
- `src/fetch.rs`: `fetch::publication` は `(dependency.package, requirement.series())` で重複を検査し、異なる系列なら昇順配列にまとめ、同じ系列の重複時のみ `E1011`（`incompatible_dependency_versions`）で拒否。`Fetcher::select` は `entry.dependencies` の配列を `(dependency, minimum)` として展開して要求を収集。`Fetcher::fetch_registry_package` は `(package, series)` 重複を検査し昇順整列したうえで `entry.dependencies` と照合する。
- `tests/packages.rs`:
  - `parse_index` / `render_index_entry` に配列形式のラウンドトリップと不正配列 6 種（空・1 要素・非昇順・同一系列・不正版・非文字列）を追加。既存の `IndexEntry::dependencies` 比較 2 か所のみ `vec![version(...)]` に更新し、すべての出力 JSON 文字列・lockfile 期待値は無変更。
  - `published_entries_name_the_packages_of_aliased_dependencies`: `pair`（`common` 1.2.0 と 2.0.0）の `publish --git` / `publish --tzlib-url` 成功（`"common": ["1.2.0", "2.0.0"]`）、`pair-app` の `fetch`（`Tsuzuri.lock` format 3 に `common` 1.2.0 / 2.0.0 と `pair` 1.0.0）および `run`（終了コード 21）、同一系列（1.2.0 と 1.3.0）の `E1011` 拒否を検証。
- `docs/language/01-overview-and-declarations.md`（配列形式の規則と、古いコンパイラが配列形式の項目を含む index ファイルを読めない旨の警告を追加）および `docs/architecture/02-build-cache-and-platform.md` を更新。
- 検証:
  - `cargo fmt --all -- --check`: 通過
  - `cargo clippy --locked --workspace --lib --bins -- -D warnings`: 通過（`fetch::Publication` の型別名を追加）
  - `cargo test --locked --test suite_tooling packages::published_entries_name_the_packages_of_aliased_dependencies`: 1 passed; 0 failed
  - `cargo nextest run --locked --test suite_tooling packages`: 通過（exit 0）

## 落とし穴

- 新しい形の項目を `index/<name>.json` に足すと、このチケットより前のコンパイラは、そのファイル全体を読めなくなる（`parse_index` が配列を誤りにする）。同じパッケージのほかの版も、古いコンパイラから取得できなくなる。文書にこのことを書く（D1）。

## 決定事項

- **D1**（承認済み — 2026-12-21。全フェーズの自律設計判断の承認に基づく）: index の形式を広げる。理由: 1 つのパッケージの 2 つの系列を要求するパッケージ（E30 が許す構成）を、registry で配布する手段がほかにない。代わりに失うもの: 新しい形の項目を持つ `index/<name>.json` を、古いコンパイラが読めなくなる。別案: 今のまま `publish` で拒否する（E30 の動作。registry では配布できない）。
- **D2**（委任で決定。既定案）: 新しい形は、系列の違う版の配列にする。理由: 今の対応（名前から版）の形を保ったまま、1 つの名前に複数の値を書ける。キーの名前は変えない。別案: 項目に新しいキー（系列ごとの依存の一覧）を足す。未知のキーも今の `parse_index` は誤りにするので、古いコンパイラとの関係は同じで、読み書きの規則が 2 か所になる。
