# E29: `.tzlib` のリモート配布・レジストリ統合と MVS 単一バージョン解決（URL 取得・`publish`・互換バージョン統合）

| 項目 | 内容 |
| --- | --- |
| ID | E29 |
| 優先度 | P2（Git リポジトリなしでの `.tzlib` URL 配布・カスタムレジストリ公開と、複数 `.tzlib` が同一ライブラリの異なる互換バージョンを参照するダイヤモンド依存の MVS 単一解決を実現する） |
| 規模 | M |
| 依存 | [PW04](../../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md), [E28](E28-tzlib-portable-package-archive.md), [E10](E10-package-registry.md) |
| 後続 | [E30](E30-package-series-isolation-and-scoped-deps.md), [PW05](../../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md) |
| 関連 | [E04](E04-packages.md), [E15](E15-trust-boundary-and-capabilities.md), [E31](E31-manifest-target-sources-and-check-target.md) |
| 親 | [PW05](../../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md) |
| 状態 | done（2026-12-17。記録は「実装と検証（2026-12-17）」） |
| 起票 | 2026-12-16（HEAD `df74416d`） |
| 承認 | 確定（[GUIDE D-73](../GUIDE.md#d-73-単一ファイルライブラリパッケージ-tzlib-とパッケージ系列別アイソレーションe28e30)：「MVS（最小版選択）による互換範囲内の単一バージョン解決」＋`.tzlib` リモート/レジストリ配布） |
| 手本にする既存実装 | MVS バージョン選択とインデックス読み込み: `src/fetch.rs` の `Fetcher::select`・`Index`・`url_allowed`。マニフェスト・ロックファイル・インデックス JSON 解析: `src/package.rs` の `parse_manifest`・`parse_lock`・`render_lock`・`parse_index`・`render_index_entry`。外部ツール解決: `src/driver.rs` の `tool`・`src/server.rs` の `system32_tool`（Windows 専用モジュールの非公開関数なので呼べない。同じ探し方を `src/fetch.rs` の `curl_program` に書いた。2026-12-17 に追記） |
| 主な影響ファイル | `src/package.rs`, `src/fetch.rs`, `src/tzlib.rs`, `src/driver/project.rs`, `src/main.rs`, `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`, `tests/packages.rs`, `tests/packages.mjs`, `docs/language/01-overview-and-declarations.md`, `docs/language/07-diagnostics.md`, `docs/architecture/02-build-cache-and-platform.md`, `docs/language.md`, `docs/architecture.md`, `README.md`, `_features/README.md`, `_features/GUIDE.md` |

## 実装者向け早見

- **Wave 5 の子チケット**: Wave 5（親 [PW05](../../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md)）が子チケットとして引き受ける（2026-12-17）。着手は [PW04](../../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md) の完了の後で、Wave 5 のトレインの 2 番目のコミットにする（`E28` → `E29` → `E30` → `E31` → `E32`）。`docs/language.md`・`docs/architecture.md` の再合成と、`_features/README.md`・`_features/GUIDE.md` の更新は、`PW05` の締めくくりのコミットにまとめる。
- **ゴール**:
  1. `Tsuzuri.toml` の `[dependencies]` で HTTPS / `file:///` の `.tzlib` 直接取得（`{ tzlib = "https://...", sha256 = "<64 hex>" }`）と、レジストリインデックス `index/<name>.json` における `.tzlib` 配布エントリおよび `tsuzuri publish ... --tzlib-url <url>` をサポートする。
  2. 複数の `.tzlib`（レジストリ経由、URL 依存、ローカル `vendor/*.tzlib`）が同一ライブラリの異なる互換バージョン（例: `libA.tzlib` が `common 1.1.0`、`libB.tzlib` が `common 1.3.0`）を要求した際、**MVS（最小版選択）** によって単一の `common 1.3.0` に決定論的に統合する。
- **ネットワークアクセス分離の維持**: ネットワークおよび外部取得コマンドに触れるのは `tsuzuri fetch` と `tsuzuri publish` のみとし、`check`・`build`・`run`・`test`・`doc`・`lsp` は `Tsuzuri.lock` とローカルストアの SHA-256 照合のみで完全オフライン動作する。

## 目的

[E28](E28-tzlib-portable-package-archive.md) で単一ファイル `.tzlib` の生成とローカル参照が可能になるが、実用的なエコシステム配布には ① GitHub Releases や社内アーティファクトサーバーに置いた `.tzlib` を URL＋SHA-256 またはカスタムレジストリ経由で取得・公開する仕組みと、② 複数の `.tzlib` が共通依存ライブラリの別々のマイナー/パッチ版（例: `1.1.0` と `1.3.0`）を参照した際に重複エラーを起こさず 1 つの互換バージョンへ統合する仕組みが必要である。

本チケットでは、[GUIDE D-73](../GUIDE.md#d-73-単一ファイルライブラリパッケージ-tzlib-とパッケージ系列別アイソレーションe28e30) の第 2 段階として `.tzlib` のリモート・レジストリ配布と **MVS による互換バージョン単一化** を実装する。

## 着手条件と停止条件

### 着手条件

- [E28](E28-tzlib-portable-package-archive.md) が完了していること。
- GUIDE-LITE §3 の基準コマンドが通り、ベースライン通過件数を控えていること。

### 停止条件

- HTTP / TLS 用の外部 Rust クレートを `Cargo.toml` に追加したくなった場合（`file:///` は `std::fs`、`https://` はシステム標準の `curl` / `TSUZURI_CURL` を使用する）。
- テスト実行にインターネット接続が必要になった場合（テストはすべてローカルの `file:///.../*.tzlib` とローカル bare git インデックスで完結させる）。
- `.tzlib` を使わない既存の Git / レジストリプロジェクトで `Tsuzuri.lock` の `format: 1` / `format: 2` 出力が 1 byte でも変わる場合。

## 現状

- `src/package.rs` の `DependencySource` は `Path(PathBuf)`・`Git { url, rev }`・`Registry(Version)` の 3 種のみで、URL＋SHA-256 固定の `.tzlib` ソースを持たない。
- `IndexEntry`（`index/<name>.json`）と `LockEntry`（`Tsuzuri.lock`）は `git`＋`rev` を必須フィールドとして要求しており、Git リポジトリを持たず `.tzlib` アーティファクト URL のみで公開されるバージョンを表現できない。
- ローカル `path = "vendor/*.tzlib"` で複数の `.tzlib` を配置した際、子 `.tzlib` 内の `Tsuzuri.toml` が `common = { version = "1.1.0" }` と `common = { version = "1.3.0" }` を要求していても、親プロジェクトに提供されたローカル `common-1.3.0.tzlib` へ MVS で束ねる経路がない。

## 変えてはいけない意味

1. 既存の Git 依存のみのプロジェクトは `Tsuzuri.lock` `format: 1`、Git ベースのレジストリ依存のみのプロジェクトは `format: 2` をそのまま出力し、既存ロックファイルとのバイト単位互換性を維持する。
2. `https://` で取得したパッケージ（`.tzlib` 含む）が `file:///` URL の依存を参照することは `fetch::url_allowed` と同じく `E2007`（`file_url_after_https`）で拒否する。
3. SHA-256 検証を通過していないダウンロード済みバイト列は決してパッケージストアへコミットしない。

## 仕様

### 前提とする他チケットのインターフェース

- [E28](E28-tzlib-portable-package-archive.md): `tzlib::Archive`（`decode`, `content_sha256`, `materialize_in_store`）。
- [E10](E10-package-registry.md): `Version::satisfies`・`Version::series`、`Fetcher::select`。

### 1. マニフェストの `.tzlib` URL 依存構文

`[dependencies]` に URL＋`sha256` 固定の `.tzlib` 指定を追加する（後ろに既存の `, capabilities = [...]`・`, trusted = true` を任意で付与可）：

```toml
[dependencies]
geometry-core = { tzlib = "https://example.org/releases/geometry-core-1.2.0.tzlib", sha256 = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef", capabilities = [] }
```

- `tzlib` URL 規則は `valid_git_url` と同一（`https://` または `file:///` 始まり、最大 2,048 ASCII 印字文字、資格情報 `@`・`?`・`#`・`\` 禁止、末尾 `.tzlib` 必須。違反は `E0002`）。末尾の検査は、ホストの後のパスの最後の要素に適用する（`https://example.tzlib` のようなホストだけの URL は不可。レビューの指摘 6 で 2026-12-17 に追記）。
- `sha256` は 64 文字の小文字 16 進文字列で、`.tzlib` の **`content_sha256`**（`package::content_sha256` と同一）を指定する（アーカイブ自身の 32B トレーラー検証に加え、展開内容の `content_sha256` がこの値と完全一致することを検証する）。

### 2. レジストリインデックスと `tsuzuri publish` の `.tzlib` 対応

- `index/<name>.json` の各バージョン要素は、従来の Git 形式 `{"version", "git", "rev", "sha256", "dependencies"}` に加え、`.tzlib` 形式を受理する：
  ```json
  {
    "version": "1.2.0",
    "tzlib": "https://example.org/releases/geometry-core-1.2.0.tzlib",
    "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    "dependencies": {
      "common": "1.1.0"
    }
  }
  ```
  1 エントリ内で `git`/`rev` と `tzlib` の同時指定や両方欠落は `E2007`（`registry_index_invalid`）とする。
- `tsuzuri publish <dir_or_tzlib> --tzlib-url <url> [--tzlib <built.tzlib>]`:
  - `<dir_or_tzlib>` が `.tzlib` ファイルならそのアーカイブを検証＋型検査し、ディレクトリなら `--tzlib <built.tzlib>`（または一時生成）と `content_sha256`（[E31](E31-manifest-target-sources-and-check-target.md) の `[sources]` `excludes` および明示 `common` ∪ 全ターゲットキー規則を含む）が完全一致することおよび `MAJOR.MINOR.PATCH` 版・レジストリ依存のみ・`[native]` なしを検証したうえで、上記 JSON エントリを標準出力へ出力する（`--git` / `--rev` との併用は `E2000`）。

### 3. MVS（最小版選択）による複数 `.tzlib` 間の単一バージョン解決

1. **レジストリ経由の MVS 解決**:
   - `App` が `lib-a`（内部で `common = { version = "1.1.0" }`）と `lib-b`（内部で `common = { version = "1.3.0" }`）を参照する場合（`lib-a` / `lib-b` 自体がレジストリ `.tzlib`、URL `.tzlib`、またはローカル `path` `.tzlib` のいずれであっても）、グラフ内の全 `Registry(Version)` 要求を `Fetcher::select` が収集し、同一互換系列内で最大の最小要求版（`1.3.0`）を 1 つ選択して取得する。
2. **完全オフライン・ベンダリング構成での MVS 束ね**:
   - ルートパッケージが `common = { path = "vendor/common-1.3.0.tzlib" }`（または URL `.tzlib`）を明示提供しているとき（起票時は「ルートパッケージ（またはローカルパッケージ群）」と書いていた。依存パッケージの項目まで対象にすると、要求と提供のどちらを先に走査するかで結果が変わるので、2026-12-17 にルートパッケージの項目だけに直した。設計 3 の「ルート側で明示指定された」と同じ範囲である）、依存先の `.tzlib` が `common = { version = "1.1.0" }` や `common = { version = "1.3.0" }` を要求している場合は、現在のように即座に `ConflictingDependencySource` にせず、**提供された単一の `.tzlib` パッケージの `[package] version`（`1.3.0`）がその全要求を `Version::satisfies` で満たす限り、その `.tzlib` インスタンスへ統一解決する**（満たさない場合、たとえば `1.4.0` 要求に対して `1.3.0` しか提供されていない場合は `E1011` で不足バージョンを明示報告する）。これにより `[registry]` なしの完全オフライン `vendor/*.tzlib` 配布でもダイヤモンド依存が綺麗に単一解決される。

### 4. `Tsuzuri.lock` `format: 3` と取得手段

- ロック対象に `.tzlib` ソースのエントリが 1 件以上含まれる場合のみ `Tsuzuri.lock` の `"format"` を `3` とし、各エントリを `{"name", ["version"], "tzlib", "sha256"}`（または Git エントリの `{"name", ["version"], "git", "rev", "sha256"}`）で出力する。Git エントリのみのプロジェクトでは `format: 1` / `format: 2` を維持する。
- `tsuzuri fetch` の `.tzlib` 取得:
  - `file:///` URL はファイルパスへ変換し（`%XX` はデコードする）、通常ファイルであることを確かめてから、64 MiB と 1 バイトまでを読んで `tzlib::Archive::decode` で検証する（上限 `64 MiB`。Windows では、デコードした後のパスがドライブで始まる URL だけを受け付ける。起票時は `cache::read_regular` と書いていたが、この関数は種類の誤りと大きさの超過を同じエラーにするので、上限の超過を E28 と同じ `E1017` `tzlib_too_large` にできない。2026-12-17 に直した）。
  - `https://` URL は環境変数 `TSUZURI_CURL`（未設定時は Windows では `System32\curl.exe` 優先、他ホストは `PATH` の `curl`）を `--globoff --proto =https --fail --silent --show-error --location --max-redirs 5 --max-filesize 67108864 -o <temp>` で起動して取得し（`--globoff` はレビューの指摘 1 で 2026-12-17 に足した。URL の `[`・`]`・`{`・`}` を curl がパターンとして展開しないようにする）、`tzlib::decode` と指定 `sha256` 照合を通過したものだけを `<cache_root>/packages/tzlib/<sha256>/` へコミットする。失敗時は `E2007`（`tzlib_download_failed`）。

### 他チケットへの提供インターフェース

- `IndexEntrySource`（`Git { git, rev }` / `Tzlib { url }`）、`LockEntry` の `format: 3` 読み書き、および `.tzlib` を含む MVS 解決グラフを [E30](E30-package-series-isolation-and-scoped-deps.md) に引き継ぐ。
- 実装した形（2026-12-17）:
  - `package::DependencySource::Tzlib { url: String, sha256: String }`、`package::valid_tzlib_url(&str) -> bool`、`package::TZLIB_FORM`・`TZLIB_URL_RULE`・`TZLIB_SHA256_RULE`。
  - `package::IndexEntrySource { Git { git: String, rev: String }, Tzlib { url: String } }` と、そのメソッド `url(&self) -> &str`・`store_directory(&self) -> &'static str`（`"git"` か `"tzlib"`）。`IndexEntry { source, sha256, dependencies }` と `LockEntry { source, sha256, version }` の両方が `source: IndexEntrySource` を持つ。
  - `package::parse_lock` は `format` 1〜3 を読み、`render_lock` は `Tzlib` の項目があるときだけ `format` 3 を書く。`parse_index`・`render_index_entry` は `tzlib` の形を読み書きする。
  - `fetch::publish_tzlib(input: &Path, project: &Project, built: Option<&Path>, url: &str) -> Result<String, SourceError>`。内容のハッシュは `tzlib::package` と `tzlib::Archive::decode` から求める。
  - `fetch.rs` の中の `download_tzlib(store, url, location) -> Result<tzlib::Archive, SourceError>`（取得と検証だけを行い、ストアには書かない）、`Fetcher::resolve_tzlib`、`Fetcher::select(manifest, root, provided)`、`open_store(kind, location)`、`curl_program()`、`file_url_path(url, windows) -> Option<Result<PathBuf, &'static str>>`（`windows` はホストが Windows かどうか。`None` は `file:///` でない URL、`Err` は読めない URL の理由）。
  - `driver::Origin::TzlibUrl { url, sha256 }`、`LoadedPackage::tzlib: bool`（path か URL で名指しした `.tzlib` のパッケージ）。`load_packages` の中の `provided`（ルートの項目が `.tzlib` に解決したパッケージ名）と `required`（その名前への版の要求）が、ベンダリングの統合を受け持つ。

## 設計

1. `src/package.rs`: `DependencySource::Tzlib { url: String, sha256: String }`、`IndexEntrySource` 列挙型（起票時は `IndexSource`・`LockSource` の 2 つと書いていたが、形が同じなので、提供インターフェースの名前の 1 つにまとめ、index の項目と lockfile の項目の両方に持たせた。2026-12-17 に直した）を追加し、`parse_manifest`・`parse_index`・`render_index_entry`・`parse_lock`（format `1 | 2 | 3`）・`render_lock` を更新する。
2. `src/fetch.rs`: `download_tzlib`（`file:///` 直接読込と `curl` HTTPS 取得＋`tzlib::decode`＋`sha256` 照合＋ストア展開）を追加し、`Fetcher::resolve` と `Fetcher::select` が `.tzlib` の `[dependencies]` も走査して MVS 選択するように統合する。また `publish_tzlib` を追加する。
3. `src/driver/project.rs`: `load_packages` において、ルート側で明示指定された `.tzlib` が子 `.tzlib` の `Registry(req)` 要求を `Version::satisfies` で満たす場合の単一統合ルールを実装する（起票時は「`.tzlib` / ローカルパッケージ」と書いていた。仕様 3 の 2 が述べるのは `.tzlib` だけなので、ディレクトリのパッケージは対象にしていない。2026-12-17 に直した）。
4. `src/main.rs`: `tsuzuri publish` に `--tzlib-url` / `--tzlib` オプションを追加し、`tsuzuri toolchain info` に `TSUZURI_CURL` の解決表示も必要に応じて整合させる（`toolchain info` が表示するのはコード生成のツールだけで、`fetch` が使う `git` も表示しないので、`curl` は足していない。2026-12-17 に追記）。

## 実装手順

1. **マニフェスト・インデックス・ロックファイル（`format: 3`）の拡張**: `src/package.rs` に構文・JSON 解析と直列化を追加し、既存の `format: 1` / `format: 2` 単体テストが無変更で通ることを確認する。
2. **`fetch` と `publish` の `.tzlib` 対応**: `file:///` および `TSUZURI_CURL` モックを用いた取得・SHA-256 不一致拒否・`file_url_after_https` 拒否・`publish --tzlib-url` を実装する。
3. **複数 `.tzlib` のダイヤモンド MVS 統合**: レジストリ経由（`common 1.1.0` と `1.3.0` → `1.3.0` 選択）およびオフライン `vendor/*.tzlib` ベンダリング構成の双方で単一の `common 1.3.0` に解決されることを実装・検証する。
4. **ドキュメント同期と T2 検証**: `docs/`・`README.md`・`Tsuzuri-Reference` を更新し、`check-cli-docs.mjs` と `check-pr-ready.mjs` を通す。

## テスト計画

- **単体・統合テスト（`tests/packages.rs`）**:
  - `lib-a-1.0.0.tzlib`（`common = { version = "1.1.0" }`）と `lib-b-1.0.0.tzlib`（`common = { version = "1.3.0" }`）をレジストリ `.tzlib` として公開し、`app` から両方を参照したとき MVS が `common-1.3.0.tzlib` 1 つのみを選択して `Tsuzuri.lock`（`format: 3`）に記録し、オフラインで `check` / `build` / `run` が通ること。
  - レジストリなしの `vendor/` 構成で `lib-a.tzlib`・`lib-b.tzlib`・`common-1.3.0.tzlib` を `path` 指定した際、`1.3.0` に単一統合されてビルド成功し、`common-1.0.0.tzlib` に下げた場合は要求未充足として `E1011` で拒否されること。
  - `sha256` 改ざん、`https://` 親からの `file:///` 参照、サイズ超過、壊れた `.tzlib` がすべて `E2007` / `E1017` で拒否されストアに残らないこと。
  - ダミー `TSUZURI_CURL` スクリプトを用いて `curl` への引き渡し引数（`--proto =https` 等）と失敗時の `E2007` をネットワークなしで検証すること（ダミーはシェルスクリプトなので、このテストは Unix のホストだけで動く。`https://` 親からの `file:///` 参照もこのテストで確かめる。2026-12-17 に追記）。

### 既存テストへの影響

- Git のみ／既存レジストリのみのロックファイル出力は `format: 1` / `format: 2` のまま不変で、その期待値は変えない。
- 起票時は「なし」と書いていたが、HEAD のテストと食い違っていたので、2026-12-17 に次のとおり直した。
  - `tests/packages.rs` の `lock_rejects_invalid_files` の 1 ケースは、`"format": 3` の lockfile が `format must be 1 or 2` で拒否されることを確かめていた。`format: 3` は有効になったので、このケースを `"format": 4` と `format must be 1, 2, or 3` に変えた。
  - 同じファイルの `manifest_rejects_invalid_git_dependencies` の 1 ケースの期待値 `expected a path, git, or version dependency` を、形が 1 つ増えた `expected a path, git, version, or tzlib dependency` に変えた。
  - `LockEntry` と `IndexEntry` の `git`・`rev` が `source` になったので、テストが `LockEntry` を作る 4 か所と `IndexEntry` の `git` を読む 1 か所の書き方を合わせた。期待する値は変えていない。

## ドキュメント

- `docs/language/01-overview-and-declarations.md`・`docs/language/07-diagnostics.md`・`docs/architecture/02-build-cache-and-platform.md` を更新し、`node scripts/gen-docs.mjs` を実行する。
- `README.md` および `Tsuzuri-Reference`（`docs/modules/packages.md`・`docs/compiler/cli.md`・`docs/compiler/options.md`）を更新する。

## 決定事項

- **D1（確定：[GUIDE D-73](../GUIDE.md#d-73-単一ファイルライブラリパッケージ-tzlib-とパッケージ系列別アイソレーションe28e30)）**: 同一互換系列内のバージョン差は MVS（最小版選択）で単一バージョンへ統合する。
- **D2（確定）**: 外部クレート追加禁止の原則（GUIDE §1）を守り、`https://` の `.tzlib` 取得には OS 標準搭載の `curl`（`TSUZURI_CURL` 上書き可）と必須 SHA-256 検証を用いる。

## 受け入れ条件

- [x] `{ tzlib = "...", sha256 = "..." }` 依存、`.tzlib` レジストリインデックスエントリ、および `tsuzuri publish ... --tzlib-url` が動作する。
- [x] 複数 `.tzlib` が同一ライブラリの異なる互換バージョンを要求するダイヤモンド依存が、レジストリ構成・ローカル `vendor/` 構成の双方で単一バージョンへ決定論的に解決される。
- [x] 通常ビルド・検査は一切ネットワークに触れず、既存プロジェクトの `Tsuzuri.lock`（`format: 1` / `2`）が 1 byte も変わらない。（lockfile の全文を比べる既存のテストが、期待値を変えずに通る。`check`・`doc`・`build`・`test --list`・`run` が curl を起動しないことは、Unix のホストで、起動を記録するダミーの `TSUZURI_CURL` で確かめた。Windows はトレインの CI で、`file:///` の経路のテストを確かめる）
- [x] `node scripts/check-pr-ready.mjs`・Rust テスト・Node E2E がすべて通過している。（`PW05` の締めくくりのコミットを載せたトレインで、`check-pr-ready.mjs` の 9 項目、全 Rust テスト 4,730 件、Node E2E スイート、生成物の `docs/language.md`・`docs/architecture.md`・診断 kind の表の検査がすべて通過した。詳細は `PW05` の完了の記録の「T2 の検証」にある）

## 落とし穴

- Windows には `C:\Windows\System32\curl.exe` が標準搭載されているが、PowerShell のエイリアスとは無関係にプロセス直接起動（`Command::new`）で呼ぶこと。また Git Bash 等の古い `curl` 混入を避けるため `TSUZURI_CURL` 未設定時の Windows は `system32_tool("curl.exe")` を優先し、存在しない場合のみ `PATH` へフォールバックする。

## 対象外

- 非互換メジャーバージョン（例: `common 1.2.0` と `common 2.0.0`）の同時ロードとパッケージ系列別アイソレーション（次チケット [E30](E30-package-series-isolation-and-scoped-deps.md) で実装）。

## 実装と検証（2026-12-17）

Wave 5（[PW05](../../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md)）のトレインの 2 番目のコミットとして、手順 1〜3 と、手順 4 のうち章ファイルと `README.md` の更新を実装した。当初の E28 のコミット（`40dc9247`）の上で実装し、レビューの後に修正された E28（`4ec430ec`）の上へ載せ替えた。下の表は、載せ替えの後に実行し直した結果である。

### 実装した内容

- `src/package.rs`: `DependencySource::Tzlib { url, sha256 }` と `[dependencies]` の `{ tzlib = "...", sha256 = "..." }`（`Line::tzlib_dependency`、`valid_tzlib_url`）。`IndexEntrySource`（`Git { git, rev }`／`Tzlib { url }`）を `IndexEntry::source` と `LockEntry::source` に持たせた。`parse_lock` は `format` 1〜3 を読み、`render_lock` は `Tzlib` の項目があるときだけ `format` 3 を書く。`parse_index`・`render_index_entry` は `tzlib` の形を読み書きする。
- `src/fetch.rs`: `download_tzlib`（`file:///` の読み込みと curl による `https://` の取得。どちらも、64 MiB と 1 バイトまでを読んで `tzlib::Archive::decode` で検証する）、`Fetcher::resolve_tzlib`（URL 依存）、`Fetcher::fetch_registry_package` の `Tzlib` の分岐（registry の版）、`curl_program`、`file_url_path`、`open_store`、`publish_tzlib`。git の `publish` と共通の検査を `publication` にまとめた。`Fetcher::select` は、ルートが `.tzlib` で名指ししたパッケージ名を index に問い合わせない。
- `src/driver/project.rs`: `Origin::TzlibUrl`、`LoadedPackage::tzlib`、`load_packages` の `provided`・`required`（ベンダリングの統合と `E1011`）、`offline_package` の URL 依存と `packages/tzlib/` の参照、`read_lockfile` の入力の `.tzlib` の扱い（`lockfile_path`）。
- `src/main.rs`: `tsuzuri publish` の `--tzlib-url`・`--tzlib` と `--help`。`src/tzlib.rs`: `--emit tzlib` が URL 依存を持つパッケージを受け入れることと、メッセージ `URL_DEPENDENCIES`。
- `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`: `since "2026.12.14+stable.1"` の組に `invalid_tzlib_dependency`（`E0002`）、`invalid_publish_tzlib_url`（`E2000`）、`tzlib_download_failed`（`E2007`）を足した。診断コードの番号は増やしていない。

### 検証（macOS arm64、dev ビルド）

| コマンド | 結果 |
| --- | --- |
| `cargo nextest run --locked --test suite_tooling packages::`（着手前） | 30 件通過（当初の E28 の上。修正後の E28 では 34 件） |
| 同上（実装後） | 42 件通過（修正後の E28 の 34 件と、足した 8 件: `manifest_lock_and_index_name_tzlib_urls`、`registry_selects_one_tzlib_for_compatible_requirements`、`registry_tzlib_entries_are_checked_against_the_file`、`registry_is_not_asked_about_a_tzlib_that_the_application_names`、`vendored_tzlib_stands_for_the_version_requirements_of_its_name`、`tzlib_url_dependencies_are_fetched_verified_and_locked`、`https_tzlib_urls_are_downloaded_by_curl_and_only_by_fetch`、`publish_prints_tzlib_index_entries`） |
| `cargo nextest run --locked --test suite_tooling`（スイート全体） | 597 件通過、2 件スキップ（レビューへの対応の前の木。対応の後は `packages::` の 42 件を実行し直した） |
| `cargo nextest run --locked --lib fetch:: package:: tzlib:: capabilities:: watch:: driver:: kg::` | 232 件通過（足した 1 件: `fetch::tests::file_urls_name_a_path_with_its_escapes_decoded`。`package::tests::parses_dependency_capabilities_for_every_source_kind` に URL 依存の行を足した）。レビューへの対応の後は、変えた `fetch`・`package` の 16 件（`--lib fetch:: package::`）を実行し直して通過 |
| `cargo nextest run --locked --bin tsuzuri` | 53 件通過（増減なし） |
| `cargo nextest run --locked --test suite_frontend explain:: diagnostic_kinds:: modules::` | 46 件中 45 件通過。`explain::the_docs_list_every_kind` だけが失敗する。`docs/language.md` の生成ブロックに新しい kind がまだないためで、載せ替えの前の木で、`TSUZURI_BIN=target/debug/tsuzuri node scripts/gen-docs.mjs` の後は、このテストと `gen-docs.mjs --check` が通り、`check-links.mjs` で `docs/language.md`・`docs/architecture.md`・このチケットへのリンク切れが 0 件であることを確かめた（生成物はこのコミットに入れていない） |
| `node tests/packages.mjs target/debug/tsuzuri` | 通過（registry の `.tzlib` のダイヤモンドを `publish --tzlib-url` の出力から組み立て、`format` 3 の lockfile と、native・`wasm32` の `-O0`／`-O3` の実行結果を確認） |
| `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`、`cargo clippy --workspace --all-targets -- -D warnings` | 警告なし |
| `TSUZURI_BIN=target/debug/tsuzuri node scripts/check-cli-docs.mjs` | 4 検査とも通過（`--tzlib-url`・`--tzlib`・`TSUZURI_CURL` を含む 100 個のフラグ、27 個のコマンド、20 個の変数） |
| `node scripts/gen-docs.mjs --check` | 失敗（想定どおり。診断 kind の表と `docs/language.md`・`docs/architecture.md` は締めくくりのコミットで再生成する） |

テストはすべてオフラインで動く。`.tzlib` は `file:///` の URL で、index はローカルの bare リポジトリで、`https://` は `TSUZURI_CURL` に渡したシェルスクリプトで代える。lockfile と index の項目の期待値は、テストに書いた文字列である（コンパイラの出力を写していない）。`.tzlib` のバイト列は、E28 のテストの `reference_tzlib`（形式の表から書いた実装）で作る。

### チケットの記述を直した点

- 仕様 3 の 2・設計 3: 版の要求の代わりになる `.tzlib` を名指しできるのは、ルートパッケージの `[dependencies]` だけにした。対象はディレクトリのパッケージではなく `.tzlib` である。
- 仕様 4: `file:///` の読み込みは `cache::read_regular` ではなく、通常ファイルの確認の後の、上限つきの読み込みと `tzlib::Archive::decode` にした。curl の引数に `--globoff` を足した（レビューの指摘 1）。
- 設計 1: `IndexSource`・`LockSource` を `IndexEntrySource` の 1 つにまとめた。
- 設計 4: `tsuzuri toolchain info` は変えていない。
- 「既存テストへの影響」: 「なし」を、期待値を変えた 2 ケースと、書き方を合わせた 5 か所の記録に直した。
- テスト計画: ダミーの `TSUZURI_CURL` のテストが Unix だけで動くことを書いた。

### チケットが決めていなかった点の判断（委任で決定）

- **新しい診断 kind**: `tzlib_download_failed` のほかに、マニフェストの項目の誤りに `invalid_tzlib_dependency`（`E0002`）、`--tzlib-url` の URL の誤りに `invalid_publish_tzlib_url`（`E2000`）を足した（git の `invalid_git_dependency`・`invalid_publish_git_url` と同じ分け方）。内容のハッシュの不一致は E28 の `tzlib_checksum_mismatch`、registry の版の不一致は `registry_checksum_mismatch`、`--tzlib` の不一致は `published_package_mismatch`、満たされない版の要求は `incompatible_dependency_versions`、`--git`・`--rev` との併用は `option_conflict` を使う。
- **URL の末尾**: `.tzlib` の大文字・小文字は区別しない（E28 の `tzlib::has_extension` と同じ）。`https://example.org/.tzlib` のように名前のないものは拒否する。
- **`.tzlib` の中の URL 依存**: path で読んだ `.tzlib` も URL で読んだ `.tzlib` も、`tzlib = "<URL>"` の依存を持てる（URL と内容のハッシュで固定されるので、版の要求と同じく持ち運べる）。`--emit tzlib` も受け入れる。URL で読んだ `.tzlib` の path 依存と git 依存は `E1011`（`dependency_kind_not_allowed`。メッセージは `a .tzlib that a url names can declare only version requirements and tzlib url dependencies`）にした。基準になるディレクトリがないためである。registry の `.tzlib` は、git の registry パッケージと同じく、版の要求だけを持てる。
- **`file:///` の後の `https://`**: URL で読んだ `.tzlib` の URL を `parent_url` として渡すので、`https://` の `.tzlib` の `file:///` 依存は git と同じメッセージの `E2007`（`file_url_after_https`）になる。
- **URL と registry の `.tzlib` の読み込み元**: path 依存の `.tzlib`（E28）は、コマンドのたびにファイルを検証し、その内容からマニフェストとソースを読む。URL と registry の `.tzlib` には、オフラインのコマンドが読み直せるファイルがない。そのため、git のパッケージと同じく、ストアに展開した内容を読み、lockfile の `sha256` と毎回照合する。
- **ストアにある内容の再利用**: `packages/tzlib/<sha256>/` の内容のハッシュが項目の `sha256` と一致すれば、URL を読まない（内容で識別するストアなので、同じハッシュは同じパッケージである）。
- **lockfile の読み手**: `format` 3 の lockfile は、`.tzlib` の項目がなくても読む（`format` 2 が `version` のない lockfile を読むのと同じ）。
- **`publish`**: URL のファイルは取得しない（公開の前に項目を作れるようにするため）。ディレクトリを渡したときの `sha256` は、`tzlib::package` が作るバイト列を `Archive::decode` して求める（「一時生成」をメモリ上で行う）。
- **入力の `.tzlib` の lockfile**: 版の要求を持つ `.tzlib` を `publish`・`check`・`doc`・`audit`・`api-diff --effective` に渡すと、そのファイルと同じディレクトリの `Tsuzuri.lock` を使う。`publish <pkg.tzlib>` が「アーカイブを検証＋型検査」するには依存の解決が要るので、E28 の「残した制約」のうち、入力の `.tzlib` の lockfile の項目を、この形で解消した。
- **registry との併用**: ルートが `.tzlib` で名指ししたパッケージ名は、registry のパッケージの要求も含めてその `.tzlib` に解決し、`fetch` は index に問い合わせない（問い合わせると、使わないパッケージが lockfile に入るか、index にないというエラーになる）。
- **curl の引数**: 仕様の引数と `--globoff` を渡す。利用者の `.curlrc` は無効にしていない（プロキシの設定に使われる。内容は SHA-256 で照合する）。`--proto =https` は、curl の仕様でリダイレクト先にも適用される。
- **`file:///` の `%XX`**: デコードする（Node.js の `pathToFileURL` が書く URL を読めるようにするため）。エスケープにならない `%` はそのまま残す。
- **AI 向けガイド**: `guide/language.md` の `[dependencies]` の 1 行は変えていない。章の上限 8,500 字に対して 8,489 字で、足す余地がない。

### 残した制約（別チケットの候補）

- `Tsuzuri.lock` がないときのメッセージ（`run tsuzuri fetch to download git dependencies and record them`）は、URL の `.tzlib` と入力の `.tzlib` にも同じ文で出る。既存のテストがこの文を固定しているので変えていない。
- `build`・`run`・`test`・`bench` に `.tzlib` を渡したときのメッセージ（`a .tzlib is an input of check, doc, api-diff, and audit only`）は、`publish` に触れていない（E28 のテストが固定している）。
- 依存パッケージ（ルート以外）が `.tzlib` で名指ししたパッケージへの版の要求は、まとめない。走査の順序によらない規則にするには、依存パッケージのマニフェストを先に読む段が要る。
- ディレクトリのパッケージは、版の要求の代わりにならない。
- ダウンロードの大きさの上限は、curl の `--max-filesize` に任せている。curl 8.4.0 より前の版は、サーバーが `Content-Length` を送らない応答にこの上限を適用しないので、一時ファイルが 64 MiB を超えて大きくなることがある（読み込むのは 64 MiB と 1 バイトまでで、一時ファイルはコマンドの終わりに消える）。curl の標準出力をコンパイラが上限つきで読み、超えたら curl を止める形にすれば、curl の版によらず保証できる。接続と転送全体の時間の上限も同じチケットで決める。
- `tsuzuri fetch` は `.tzlib` を入力に取らない。パッケージのディレクトリの外に置いた `.tzlib` の版の要求には、lockfile を作る手段がない（エラーは `tsuzuri fetch` の実行を勧める）。
- Windows の既定の `curl.exe`（System32）を選ぶ分岐と、実際の `https://` の取得は、テストしていない（テストはネットワークを使わず、ダミーの curl は Unix のシェルスクリプトである）。

### 更新した文書

- `docs/language/01-overview-and-declarations.md`（「URL と registry で配布する `.tzlib`」「複数の `.tzlib` が要求する版の統合」の節、git 依存・registry 依存・`.tzlib` の節からの参照、入力の `.tzlib` の lockfile）、`docs/language/07-diagnostics.md`（`E2007` の行）、`docs/architecture/02-build-cache-and-platform.md`（「パッケージ」の節）、`README.md`（機能表、`.tzlib` の段落、コマンド書式）、`src/explain/codes/E2007.md`。
- `docs/language.md`・`docs/architecture.md`、診断 kind の表、`_features/README.md`・`_features/GUIDE.md`・`_perfs/README.md`、`Tsuzuri-Reference`（`docs/modules/packages.md`・`docs/compiler/cli.md`・`docs/compiler/options.md`・`docs/compiler/diagnostics.md`）は、`PW05` の締めくくりのコミットで更新する。

### 変更したファイル

`src/package.rs`、`src/fetch.rs`、`src/driver/project.rs`、`src/main.rs`、`src/tzlib.rs`、`src/capabilities.rs`（テスト用の構造体の初期化）、`src/explain/codes/E2007.md`、`crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`、`tests/packages.rs`、`tests/packages.mjs`、`docs/language/01-overview-and-declarations.md`、`docs/language/07-diagnostics.md`、`docs/architecture/02-build-cache-and-platform.md`、`README.md`、このチケットと、リンク先を直した `E28`・`E30`・`PW05`。

### レビュー指摘への対応（2026-12-17）

実装者と別のレビュアーが、コミット `a11d4967` に 8 件を指摘した。8 件とも対応し、このコミットに含めた。

| 指摘 | 対応 | テスト |
| --- | --- | --- |
| 1. curl が URL の `[1-3]`・`{a,b}` をパターンとして展開し、1 つの項目から複数のリクエストが送られた | curl の引数の先頭に `--globoff` を足した | `https_tzlib_urls_are_downloaded_by_curl_and_only_by_fetch`（引数の全体と、`n[1-3].tzlib` の URL が 1 回の起動でそのまま渡ること） |
| 2. Windows で、ドライブのない `file:///` が作業ディレクトリからの相対パスになり、`//host/share` がネットワークの共有を開いた（コードの読解による指摘） | `file_url_path` が、Windows ではドライブで始まるパスだけを返す。ほかは `E2007`（`tzlib_download_failed`） | `fetch::tests::file_urls_name_a_path_with_its_escapes_decoded`（ホストを引数にしたので、どのホストでも Windows の規則を確かめる） |
| 3. ダウンロードの 64 MiB の上限が curl の版に依存する | 関数の説明と章の記述を、保証している範囲（読み込む大きさ）に直した。ダウンロードの上限は「残した制約」に書き、別チケットにする | なし（記述の訂正） |
| 4. 「照合の前に展開する」誤りを、Windows でも動くテストが検出できなかった | registry の版と URL 依存の両方で、拒否したファイル自身の内容のハッシュのディレクトリがストアにないことを確かめる | `registry_tzlib_entries_are_checked_against_the_file`、`tzlib_url_dependencies_are_fetched_verified_and_locked` |
| 5. ルートの項目より先に、要求から `.tzlib` を読み込む分岐を通るテストがなかった | 名前の順で `common` より前になる `alpha` を足した | `vendored_tzlib_stands_for_the_version_requirements_of_its_name` |
| 6. `https://example.tzlib`（ホストだけ）が URL の規則を通った | 末尾の検査を、ホストの後のパスに適用する | `manifest_lock_and_index_name_tzlib_urls` |
| 7. 読む権限のない `file:///` のファイルが `E2001`（`io_failure`）になった | 読み込みの誤りを `E2007`（`tzlib_download_failed`）にした | `tzlib_url_dependencies_are_fetched_verified_and_locked`（Unix） |
| 8. ルート以外のパッケージが `.tzlib` で名指しした場合の診断が、走査の順序で変わることを書いていなかった | 章の記述を直した | なし（記述の訂正） |

指摘 4 のテストは、`materialize_in_store` の呼び出しを照合の前へ移した版で確かめた。その版では、`registry_tzlib_entries_are_checked_against_the_file` と `tzlib_url_dependencies_are_fetched_verified_and_locked` が、足した検査の行で失敗する。指摘 1・6・7 は、対応の後の dev バイナリで再現した。ダミーの curl は `--globoff` を先頭に受け取り、`n[1-3].tzlib` の URL は 1 回の起動でそのまま渡る。`https://example.tzlib` は `publish --tzlib-url` で `E2000`、マニフェストで `E0002`（`invalid_tzlib_dependency`）になる。読む権限のないファイルは `E2007`（`tzlib_download_failed`、`Permission denied`）になる。実際の curl 8.7.1 でも、`file://` の URL を使ってオフラインで、`--globoff` がないと `n[1-3]` が 3 つの転送になり、あると 1 つのファイルだけを読むことを確かめた。

対応の後に実行し直した検証は、`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`packages::` の 42 件、`--lib fetch:: package::` の 16 件、`--bin tsuzuri` の 53 件、`node tests/packages.mjs`、`check-cli-docs.mjs` で、すべて通過した。テストの件数は変わらない（検査は既存のテストに足した）。
