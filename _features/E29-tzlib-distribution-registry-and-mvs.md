# E29: `.tzlib` のリモート配布・レジストリ統合と MVS 単一バージョン解決（URL 取得・`publish`・互換バージョン統合）

| 項目 | 内容 |
| --- | --- |
| ID | E29 |
| 優先度 | P2（Git リポジトリなしでの `.tzlib` URL 配布・カスタムレジストリ公開と、複数 `.tzlib` が同一ライブラリの異なる互換バージョンを参照するダイヤモンド依存の MVS 単一解決を実現する） |
| 規模 | M |
| 依存 | [PW04](../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md), [E28](_completed/E28-tzlib-portable-package-archive.md), [E10](_completed/E10-package-registry.md) |
| 後続 | [E30](E30-package-series-isolation-and-scoped-deps.md), [PW05](../_perfs/PW05-wave5-package-distribution-and-target-conditional-sources.md) |
| 関連 | [E04](_completed/E04-packages.md), [E15](_completed/E15-trust-boundary-and-capabilities.md), [E31](E31-manifest-target-sources-and-check-target.md) |
| 親 | [PW05](../_perfs/PW05-wave5-package-distribution-and-target-conditional-sources.md) |
| 状態 | todo |
| 起票 | 2026-12-16（HEAD `df74416d`） |
| 承認 | 確定（[GUIDE D-73](GUIDE.md#d-73-単一ファイルライブラリパッケージ-tzlib-とパッケージ系列別アイソレーションe28e30)：「MVS（最小版選択）による互換範囲内の単一バージョン解決」＋`.tzlib` リモート/レジストリ配布） |
| 手本にする既存実装 | MVS バージョン選択とインデックス読み込み: `src/fetch.rs` の `Fetcher::select`・`Index`・`url_allowed`。マニフェスト・ロックファイル・インデックス JSON 解析: `src/package.rs` の `parse_manifest`・`parse_lock`・`render_lock`・`parse_index`・`render_index_entry`。外部ツール解決: `src/driver.rs` の `tool`・`src/server.rs` の `system32_tool` |
| 主な影響ファイル | `src/package.rs`, `src/fetch.rs`, `src/tzlib.rs`, `src/driver/project.rs`, `src/main.rs`, `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`, `tests/packages.rs`, `tests/packages.mjs`, `docs/language/01-overview-and-declarations.md`, `docs/language/07-diagnostics.md`, `docs/architecture/02-build-cache-and-platform.md`, `docs/language.md`, `docs/architecture.md`, `README.md`, `_features/README.md`, `_features/GUIDE.md` |

## 実装者向け早見

- **Wave 5 の子チケット**: Wave 5（親 [PW05](../_perfs/PW05-wave5-package-distribution-and-target-conditional-sources.md)）が子チケットとして引き受ける（2026-12-17）。着手は [PW04](../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md) の完了の後で、Wave 5 のトレインの 2 番目のコミットにする（`E28` → `E29` → `E30` → `E31` → `E32`）。`docs/language.md`・`docs/architecture.md` の再合成と、`_features/README.md`・`_features/GUIDE.md` の更新は、`PW05` の締めくくりのコミットにまとめる。
- **ゴール**:
  1. `Tsuzuri.toml` の `[dependencies]` で HTTPS / `file:///` の `.tzlib` 直接取得（`{ tzlib = "https://...", sha256 = "<64 hex>" }`）と、レジストリインデックス `index/<name>.json` における `.tzlib` 配布エントリおよび `tsuzuri publish ... --tzlib-url <url>` をサポートする。
  2. 複数の `.tzlib`（レジストリ経由、URL 依存、ローカル `vendor/*.tzlib`）が同一ライブラリの異なる互換バージョン（例: `libA.tzlib` が `common 1.1.0`、`libB.tzlib` が `common 1.3.0`）を要求した際、**MVS（最小版選択）** によって単一の `common 1.3.0` に決定論的に統合する。
- **ネットワークアクセス分離の維持**: ネットワークおよび外部取得コマンドに触れるのは `tsuzuri fetch` と `tsuzuri publish` のみとし、`check`・`build`・`run`・`test`・`doc`・`lsp` は `Tsuzuri.lock` とローカルストアの SHA-256 照合のみで完全オフライン動作する。

## 目的

[E28](_completed/E28-tzlib-portable-package-archive.md) で単一ファイル `.tzlib` の生成とローカル参照が可能になるが、実用的なエコシステム配布には ① GitHub Releases や社内アーティファクトサーバーに置いた `.tzlib` を URL＋SHA-256 またはカスタムレジストリ経由で取得・公開する仕組みと、② 複数の `.tzlib` が共通依存ライブラリの別々のマイナー/パッチ版（例: `1.1.0` と `1.3.0`）を参照した際に重複エラーを起こさず 1 つの互換バージョンへ統合する仕組みが必要である。

本チケットでは、[GUIDE D-73](GUIDE.md#d-73-単一ファイルライブラリパッケージ-tzlib-とパッケージ系列別アイソレーションe28e30) の第 2 段階として `.tzlib` のリモート・レジストリ配布と **MVS による互換バージョン単一化** を実装する。

## 着手条件と停止条件

### 着手条件

- [E28](_completed/E28-tzlib-portable-package-archive.md) が完了していること。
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

- [E28](_completed/E28-tzlib-portable-package-archive.md): `tzlib::Archive`（`decode`, `content_sha256`, `materialize_in_store`）。
- [E10](_completed/E10-package-registry.md): `Version::satisfies`・`Version::series`、`Fetcher::select`。

### 1. マニフェストの `.tzlib` URL 依存構文

`[dependencies]` に URL＋`sha256` 固定の `.tzlib` 指定を追加する（後ろに既存の `, capabilities = [...]`・`, trusted = true` を任意で付与可）：

```toml
[dependencies]
geometry-core = { tzlib = "https://example.org/releases/geometry-core-1.2.0.tzlib", sha256 = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef", capabilities = [] }
```

- `tzlib` URL 規則は `valid_git_url` と同一（`https://` または `file:///` 始まり、最大 2,048 ASCII 印字文字、資格情報 `@`・`?`・`#`・`\` 禁止、末尾 `.tzlib` 必須。違反は `E0002`）。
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
   - ルートパッケージ（またはローカルパッケージ群）が `common = { path = "vendor/common-1.3.0.tzlib" }`（または URL `.tzlib`）を明示提供しているとき、依存先の `.tzlib` が `common = { version = "1.1.0" }` や `common = { version = "1.3.0" }` を要求している場合は、現在のように即座に `ConflictingDependencySource` にせず、**提供された単一の `.tzlib` パッケージの `[package] version`（`1.3.0`）がその全要求を `Version::satisfies` で満たす限り、その `.tzlib` インスタンスへ統一解決する**（満たさない場合、たとえば `1.4.0` 要求に対して `1.3.0` しか提供されていない場合は `E1011` で不足バージョンを明示報告する）。これにより `[registry]` なしの完全オフライン `vendor/*.tzlib` 配布でもダイヤモンド依存が綺麗に単一解決される。

### 4. `Tsuzuri.lock` `format: 3` と取得手段

- ロック対象に `.tzlib` ソースのエントリが 1 件以上含まれる場合のみ `Tsuzuri.lock` の `"format"` を `3` とし、各エントリを `{"name", ["version"], "tzlib", "sha256"}`（または Git エントリの `{"name", ["version"], "git", "rev", "sha256"}`）で出力する。Git エントリのみのプロジェクトでは `format: 1` / `format: 2` を維持する。
- `tsuzuri fetch` の `.tzlib` 取得:
  - `file:///` URL はファイルパスへ変換して `cache::read_regular` で直接読み込む（上限 `64 MiB`）。
  - `https://` URL は環境変数 `TSUZURI_CURL`（未設定時は Windows では `System32\curl.exe` 優先、他ホストは `PATH` の `curl`）を `--proto =https --fail --silent --show-error --location --max-redirs 5 --max-filesize 67108864 -o <temp>` で起動して取得し、`tzlib::decode` と指定 `sha256` 照合を通過したものだけを `<cache_root>/packages/tzlib/<sha256>/` へコミットする。失敗時は `E2007`（`tzlib_download_failed`）。

### 他チケットへの提供インターフェース

- `IndexEntrySource`（`Git { git, rev }` / `Tzlib { url }`）、`LockEntry` の `format: 3` 読み書き、および `.tzlib` を含む MVS 解決グラフを [E30](E30-package-series-isolation-and-scoped-deps.md) に引き継ぐ。

## 設計

1. `src/package.rs`: `DependencySource::Tzlib { url: String, sha256: String }`、`IndexSource`・`LockSource` 列挙型を追加し、`parse_manifest`・`parse_index`・`render_index_entry`・`parse_lock`（format `1 | 2 | 3`）・`render_lock` を更新する。
2. `src/fetch.rs`: `download_tzlib`（`file:///` 直接読込と `curl` HTTPS 取得＋`tzlib::decode`＋`sha256` 照合＋ストア展開）を追加し、`Fetcher::resolve` と `Fetcher::select` が `.tzlib` の `[dependencies]` も走査して MVS 選択するように統合する。また `publish_tzlib` を追加する。
3. `src/driver/project.rs`: `load_packages` において、ルート側で明示指定された `.tzlib` / ローカルパッケージが子 `.tzlib` の `Registry(req)` 要求を `Version::satisfies` で満たす場合の単一統合ルールを実装する。
4. `src/main.rs`: `tsuzuri publish` に `--tzlib-url` / `--tzlib` オプションを追加し、`tsuzuri toolchain info` に `TSUZURI_CURL` の解決表示も必要に応じて整合させる。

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
  - ダミー `TSUZURI_CURL` スクリプトを用いて `curl` への引き渡し引数（`--proto =https` 等）と失敗時の `E2007` をネットワークなしで検証すること。

### 既存テストへの影響

- なし（Git のみ／既存レジストリのみのロックファイル出力は `format: 1` / `format: 2` のまま不変）。

## ドキュメント

- `docs/language/01-overview-and-declarations.md`・`docs/language/07-diagnostics.md`・`docs/architecture/02-build-cache-and-platform.md` を更新し、`node scripts/gen-docs.mjs` を実行する。
- `README.md` および `Tsuzuri-Reference`（`docs/modules/packages.md`・`docs/compiler/cli.md`・`docs/compiler/options.md`）を更新する。

## 決定事項

- **D1（確定：[GUIDE D-73](GUIDE.md#d-73-単一ファイルライブラリパッケージ-tzlib-とパッケージ系列別アイソレーションe28e30)）**: 同一互換系列内のバージョン差は MVS（最小版選択）で単一バージョンへ統合する。
- **D2（確定）**: 外部クレート追加禁止の原則（GUIDE §1）を守り、`https://` の `.tzlib` 取得には OS 標準搭載の `curl`（`TSUZURI_CURL` 上書き可）と必須 SHA-256 検証を用いる。

## 受け入れ条件

- [ ] `{ tzlib = "...", sha256 = "..." }` 依存、`.tzlib` レジストリインデックスエントリ、および `tsuzuri publish ... --tzlib-url` が動作する。
- [ ] 複数 `.tzlib` が同一ライブラリの異なる互換バージョンを要求するダイヤモンド依存が、レジストリ構成・ローカル `vendor/` 構成の双方で単一バージョンへ決定論的に解決される。
- [ ] 通常ビルド・検査は一切ネットワークに触れず、既存プロジェクトの `Tsuzuri.lock`（`format: 1` / `2`）が 1 byte も変わらない。
- [ ] `node scripts/check-pr-ready.mjs`・Rust テスト・Node E2E がすべて通過している。

## 落とし穴

- Windows には `C:\Windows\System32\curl.exe` が標準搭載されているが、PowerShell のエイリアスとは無関係にプロセス直接起動（`Command::new`）で呼ぶこと。また Git Bash 等の古い `curl` 混入を避けるため `TSUZURI_CURL` 未設定時の Windows は `system32_tool("curl.exe")` を優先し、存在しない場合のみ `PATH` へフォールバックする。

## 対象外

- 非互換メジャーバージョン（例: `common 1.2.0` と `common 2.0.0`）の同時ロードとパッケージ系列別アイソレーション（次チケット [E30](E30-package-series-isolation-and-scoped-deps.md) で実装）。
