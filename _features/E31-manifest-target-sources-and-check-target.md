# E31: マニフェストのターゲット別ソース選択 `[sources]` と `check` / `audit` のターゲット対応

| 項目 | 内容 |
| --- | --- |
| ID | E31 |
| 優先度 | P2（単一パッケージ・単一 `.tzlib` 内で `MacOS/`・`Windows/`・`Linux/` 等の大規模 OS バックエンドディレクトリを `common = ["*"]` からの自動除外で共存させ、開発機上から別 OS ターゲットの静的検査を実行できるようにする） |
| 規模 | M |
| 依存 | [E04](_completed/E04-packages.md), [E15](_completed/E15-trust-boundary-and-capabilities.md), [G15](_completed/G15-platform-targets.md), ([E28](E28-tzlib-portable-package-archive.md)) |
| 後続 | [E32](E32-cfg-conditional-compilation-attribute.md) |
| 関連 | [E28](E28-tzlib-portable-package-archive.md), [G17](_completed/G17-incremental-compilation.md), [PB20](../_perfs/_completed/PB20-dependency-package-analysis-and-object-cache.md) |
| 状態 | todo |
| 起票 | 2026-12-16（HEAD `877dc284`） |
| 承認 | 確定（[GUIDE D-74](GUIDE.md#d-74-ターゲット別ソース選択と条件付きコンパイル属性e31e32)） |
| 手本にする既存実装 | マニフェスト解析・相対パス検証: `src/package.rs` の `parse_manifest`・`relative_path`・`content_sha256`。モジュール探索とパッケージグラフ走査: `src/driver/project.rs` の `collect_sources`・`load_packages`・`audit`。ターゲット表現: `crates/tsuzuri-diagnostics/src/target.rs` の `Target`・`Platform`・`Os`。解析キャッシュ: `src/frontend_cache.rs`・`src/package_summary.rs`・`src/resident.rs` |
| 主な影響ファイル | `crates/tsuzuri-diagnostics/src/target.rs`, `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`, `src/package.rs`, `src/driver.rs`, `src/driver/project.rs`, `src/frontend_cache.rs`, `src/package_summary.rs`, `src/resident.rs`, `src/main.rs`, `tests/packages.rs`, `tests/packages.mjs`, `docs/language/01-overview-and-declarations.md`, `docs/language/07-diagnostics.md`, `docs/architecture/02-build-cache-and-platform.md`, `docs/language.md`, `docs/architecture.md`, `README.md`, `_features/README.md`, `_features/GUIDE.md` |

## 実装者向け早見

- **ゴール**:
  1. `Tsuzuri.toml` に `[sources]` セクション（受付キー: `common`・`macos`・`windows`・`linux`・`unix`・`wasm`）を追加し、`common = ["*"]`（または `common` 省略）の指定時に他ターゲットキーで登録されたディレクトリを共通ソース収集から自動除外して、ビルド対象の単一ターゲットに合致するディレクトリのみを収集できるようにする。
  2. ルートパッケージだけでなく依存パッケージ（`path`・`git`・レジストリ・[E28](E28-tzlib-portable-package-archive.md) の `.tzlib`）にも同一ターゲット条件で `[sources]` を適用する。
  3. `tsuzuri check` および `tsuzuri audit` に `--target <native|wasm32|wasm64|TRIPLE>` を追加し、開発機と異なる OS 向けの静的検査を可能にする。
  4. `tsuzuri fmt`・`package::content_sha256`・`--emit tzlib`・`tsuzuri audit` では非アクティブな `[sources]` ディレクトリも除外せず構文検証・収録・`extern` 監査の対象に含める。
- **既存プロジェクトの不変性**: `[sources]` を持たず `--target` も指定しない既存プロジェクトでは、収集ファイル順序・構文キャッシュ・縮小解析キャッシュ・生成 LLVM IR を **1 byte も変えない**。

## 目的

UI フレームワークや OS 連携ライブラリ（例: `akari`）では、`MacOS/`（AppKit・Metal・Objective-C `extern class`）、`Windows/`（Win32・Direct3D 11・COM `extern interface`）、`Linux/`（Wayland・Vulkan）のように数千行規模の OS 固有バックエンドがディレクトリ単位で分かれる。現行の `collect_sources` はパッケージ配下の全 `.tz` ファイルを無条件に収集するため、単一パッケージ内に複数 OS のバックエンドを同居させると非対応 OS 側の宣言（データシンボル `E1008`、`MainThread` や `Com.create` の `PlatformUnsupportedApi`、同名モジュールの `DuplicateModule`）でビルドが失敗する。また、`common` に共通ディレクトリを毎回手作業で列挙する方式では、開発規模の拡大に伴って設定の保守コストが増大する。

本チケットでは、[GUIDE D-74](GUIDE.md#d-74-ターゲット別ソース選択と条件付きコンパイル属性e31e32) の第 1 段階として `common = ["*"]` とターゲット別ディレクトリ自動除外を備えた `[sources]` セクション、および `check` / `audit` の `--target` 対応を実装する。小粒度の宣言切替を担う `@cfg(...)` 属性は後続の [E32](E32-cfg-conditional-compilation-attribute.md) で追加する。

## 着手条件と停止条件

### 着手条件

- [E04](_completed/E04-packages.md)・[E15](_completed/E15-trust-boundary-and-capabilities.md)・[G15](_completed/G15-platform-targets.md) が完了していること（`_features/_completed/` で確認済み）。
- [E28](E28-tzlib-portable-package-archive.md) が先にマージされている場合は、`src/tzlib.rs` のアーカイブ生成・展開経路にも本チケットの規則を適用する（未マージの場合は `package::content_sha256` と `Project` ロード層で先に契約を固定し、E28 側がそのまま呼べる形にする）。
- GUIDE-LITE §3 の基準コマンドが通り、手順 1 のベースライン通過件数を控えていること。

### 停止条件

- `[sources]` を持たない既存パッケージのビルド・検査出力や IR が 1 byte でも変わる場合。
- 「既存テストへの影響」に記載した 1 か所以外の既存テストの期待値を変更しないと通らない場合。
- 汎用 glob 展開クレート等の外部依存や `unsafe` を追加したくなった場合。

## 現状

- `src/package.rs` の `parse_manifest` にはソース選択セクションがなく、`[windows]`・`[macos]` セクションはルートパッケージでのみ有効である。
- `src/driver/project.rs` の `collect_sources` は `.` 始まりエントリ・`.tsuzuri-kg`・依存パッケージルート以外の全サブディレクトリを再帰走査する。
- `src/main.rs` は `--target` を `build`・`test`・`run`・`bench` のみで受け付け、`tsuzuri check --target <TRIPLE>` は `E2000` で拒否される。
- `src/frontend_cache.rs` のプロジェクトマニフェスト（`m-<project key>.json`）と `src/package_summary.rs`（`TZDEPS`）はターゲット識別子をキーに含めていない。

## 既存テストへの影響

- `src/main.rs` の CLI 引数単体テストにある `assert!(parse(&["check", "app", "--target", "x86_64-unknown-linux-gnu"]).is_err());`（1 か所）は、`tsuzuri check --target <TRIPLE>` を正式サポートするため `is_ok()` および解決後ターゲットの検証へ更新する。

## 変えてはいけない意味

1. `[sources]` セクションを持たないパッケージのモジュール収集順序・名前空間解決・生成 LLVM IR は従来と完全に一致させる。
2. `package::content_sha256` はホスト OS や `--target` に依存せず、パッケージ内の `Tsuzuri.toml` と全ディレクトリの `.tz` / `.tt` / `.tc` から決定論的に同一の SHA-256 を算出する。
3. シンボリックリンク不追従（`E1011` `symlink_not_followed`）および 1,024 ディレクトリ / 深さ 16 / 4,096 ファイルの上限（`E1017` `module_discovery_limit`）を維持する。

## 仕様

### 1. ターゲットプロファイル `TargetProfile`（`crates/tsuzuri-diagnostics/src/target.rs`）

ビルドおよび静的検査のターゲット条件を一元判定する値型 `TargetProfile` を定義し、後続の [E32](E32-cfg-conditional-compilation-attribute.md)（`@cfg` 属性）と共有する：

- `Target::Wasm32` → `arch = "wasm32"`, `family = "wasm"`, `os = None`
- `Target::Wasm64` → `arch = "wasm64"`, `family = "wasm"`, `os = None`
- `Target::Native`（`Triple` 指定時はその `Platform`、未指定時はホスト `Platform::host()`）:
  - `Os::MacOs` → `os = Some("macos")`, `family = "unix"`
  - `Os::Linux` → `os = Some("linux")`, `family = "unix"`
  - `Os::Windows` → `os = Some("windows")`, `family = "windows"`
  - `arch` は `"aarch64"` または `"x86_64"`
- キャッシュキー用の正準識別文字列 `TargetProfile::cache_key(&self) -> &'static str`（例: `"macos-aarch64"`, `"linux-x86_64"`, `"linux-aarch64"`, `"windows-x86_64"`, `"windows-aarch64"`, `"wasm32"`, `"wasm64"`）を提供する。

### 2. `Tsuzuri.toml` の `[sources]` セクション仕様

`[package]` の後に任意で最大 1 回記述できる `[sources]` セクションを追加する：

```toml
[sources]
common = ["*"]
macos = ["MacOS"]
windows = ["Windows"]
linux = ["Linux"]
```

1. **受付キー（6 種固定）**:
   - `common`・`macos`・`windows`・`linux`・`unix`・`wasm` のみを受け付ける。
   - 未知キーは `E0002`（`unknown_manifest_key`: `unknown sources key; expected common, macos, windows, linux, unix, or wasm`）、同一キーの重複は `E0002`（`duplicate_manifest_key`）とする。
   - `TargetProfile` との一致規則:
     - `macos`: `os == Some("macos")`
     - `windows`: `os == Some("windows")`
     - `linux`: `os == Some("linux")`
     - `unix`: `family == "unix"`（`macos` および `linux` で真）
     - `wasm`: `family == "wasm"`（`wasm32` および `wasm64` で真）
2. **`common` と `"*"` の構文規則**:
   - `common` キー省略時と `common = ["*"]`（1 要素のみ）は同一の意味（ルート直下の `.tz`/`.tt`/`.tc` ファイル ＋ 全ターゲットキー登録ディレクトリの和集合 $R$ を除く全サブディレクトリ）として扱う。
   - `common = ["Core", "Layout"]` のような明示ディレクトリ配列（空配列 `[]` を含む）も許可する。明示リスト指定時も、パッケージルート直下の `.tz`/`.tt`/`.tc` ファイルは常に共通ソースに含める。
   - `"*"` と他パスの混在（`common = ["*", "Core"]`）、`common` 以外のキーでの `"*"` 指定、および `*`・`?`・`[` を含む文字列はすべて `E0002`（新規診断 kind `invalid_sources_entry`）で拒否する。
3. **パス形式と親子（ネスト）禁止規則**:
   - `"*"` 以外の各要素は `/` 区切りの相対ディレクトリパス（`backends/windows` のような多段パス可）とし、空文字列・先頭または末尾 `/`・空セグメント・`.`・`..`・`.` 始まりセグメント・`\` を含む指定は `E0002`（`invalid_sources_entry`）で拒否する。
   - 同一キー内での重複（ASCII 大文字・小文字のみ異なる重複を含む）、および明示 `common` 配列とターゲットキー間での同一パス重複は `E0002`（`duplicate_sources_entry`）で拒否する。
   - 異なるターゲットキー間での同一パス共有（例: `macos = ["MacOS", "Unix"]` と `linux = ["Linux", "Unix"]`）は許可する。
   - 異なる 2 つのパス間で一方が他方の親ディレクトリ（プレフィックス）になる指定（例: `"Windows"` と `"Windows/Arm64"`、または `"Unix"` と `"Unix/Compat"`。ASCII 大文字・小文字無視で比較）は、非アクティブ親とアクティブ子の矛盾を防ぐため `E0002`（`nested_sources_directory`）で拒否する。
4. **ディレクトリ実在・通常ディレクトリ・大文字小文字一致検査**:
   - パッケージロード時、現在のターゲットで有効かどうかにかかわらず、`[sources]` に記載されたすべてのディレクトリパスについて以下を検査する：
     - パスがシンボリックリンクである場合は `E1011`（既存の `symlink_not_followed`）。
     - パスが存在しない、または通常ディレクトリでない（通常ファイル等）場合は `E1011`（既存の `invalid_source_path`）。
     - 各パスセグメントが親ディレクトリの `fs::read_dir` エントリ名と ASCII 大文字・小文字まで完全一致しない場合（例: ディスク上は `MacOS` なのに `"macOS"` と記述）は `E1011`（既存の `source_filename_case_mismatch`）。
   - 実在する空ディレクトリ（内部に `.tz`/`.tt`/`.tc` が 0 件）は許可する。
5. **集合選択と依存パッケージへの適用**:
   - ルートパッケージおよび全依存パッケージ（`path`・`git`・レジストリ・`.tzlib`）のそれぞれで、ビルド／検査の単一 `TargetProfile` に基づいて有効ソース集合を決定する：
     - `common` がワイルドカード（省略または `["*"]`）のとき: パッケージ配下の全ソースから、非アクティブなターゲット専用ディレクトリ集合 $R \setminus A$ 配下を除外した集合。
     - `common` が明示リスト $C$ のとき: ルート直下のソースファイル ＋ ディレクトリ集合 $C \cup A$ 配下のソース集合。

### 3. CLI・キャッシュ・`.tzlib`・監査の動作仕様

1. **`tsuzuri check` / `tsuzuri audit` の `--target` 対応**:
   - `tsuzuri check [<input>] [--target <target>] [--json] [--deny-warnings] ...` を受理し、指定された `--target`（未指定時はホストネイティブ）から求めた `TargetProfile` でルートおよび全依存パッケージの `[sources]` を評価して型検査する。
   - `tsuzuri audit [<path>] [--target <target>] [--json] [--deny-warnings]` も同様に `--target` を受理する。
2. **キャッシュキーと常駐サーバーの分離**:
   - `src/frontend_cache.rs` の構文パック（`TZFRONT`）はファイル単位のまま全ターゲットで共有し、プロジェクトマニフェスト `m-<project key>.json`・`src/package_summary.rs`（`TZDEPS`）・`src/resident.rs` のプロジェクト識別キーに `TargetProfile::cache_key()` を含める（既定ターゲット単体で使う場合のヒット率は従来どおり維持する）。
3. **`tsuzuri fmt`（`--check` 含む）**:
   - `[sources]` のディレクトリ実在・ケース一致検査を実行したうえで、ターゲットによる除外を行わず**パッケージ内の全ディレクトリのソース**を一括でパース・整形する。
4. **`package::content_sha256` と `--emit tzlib`**:
   - 全ディレクトリのソースをハッシュ計算・収録対象にする。[E28](E28-tzlib-portable-package-archive.md) の `--emit tzlib` 実行時は、ホストターゲットの `analyze_all` に加え、非アクティブ `[sources]` ディレクトリ内の全ソースに対しても `parser::parse_with_source` を通して構文エラーが 0 件であることを確認する。
5. **`tsuzuri audit` の全ディレクトリ `extern` 監査**:
   - 選択された `TargetProfile` に対する型付き `capabilities::analyze` に加え、非アクティブ `[sources]` ディレクトリ内の全ソースファイルをパースして `extern`（`extern def`・`extern view`・`extern class`・`extern interface`）と `@trusted` 属性を走査し、未許可 `ffi` 権限の使用（`E1036`）・未信頼 `extern` 警告（`W1010`）・`Report` の `extern` 一覧へ重複なく統合する（別 OS ディレクトリに同名モジュールがあっても `DuplicateModule` を起こさない）。

### 他チケットへの提供インターフェース

- `tsuzuri_diagnostics::target::TargetProfile`（`from_target`, `os`, `arch`, `family`, `matches_source_key`, `cache_key`）および `Project` の非アクティブ AST `extern` 監査補助関数を公開し、[E32](E32-cfg-conditional-compilation-attribute.md) の `@cfg` 述語評価と監査統合がそのまま再利用する。

## 設計

1. **`TargetProfile` と診断 `kind` の追加**:
   - `crates/tsuzuri-diagnostics/src/target.rs` に `TargetProfile` を追加する。
   - `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs` に `InvalidSourcesEntry`（`invalid_sources_entry`, `E0002`）・`DuplicateSourcesEntry`（`duplicate_sources_entry`, `E0002`）・`NestedSourcesDirectory`（`nested_sources_directory`, `E0002`）を追加し、`node scripts/gen-docs.mjs` で診断表を同期する。
2. **`Manifest::sources` のパース（`src/package.rs`）**:
   - `SourcesSettings { pub common: CommonSources, pub targets: BTreeMap<SourceTargetKey, Vec<PathBuf>> }`（`CommonSources::All` 既定 / `Explicit(Vec<PathBuf>)`）を `Manifest` に追加し、`parse_manifest` で構文・重複・親子プレフィックス禁止を検証する。
3. **ディレクトリ検証とターゲット別 `collect_sources`（`src/driver/project.rs`）**:
   - パッケージごとに `validate_sources_directories(root, &manifest.sources)` を実行し、`fs::symlink_metadata` と親 `fs::read_dir` 照合で実在・非シンボリックリンク・大文字小文字完全一致を確認する。
   - `collect_package_sources(root, package_roots, &manifest.sources, mode)`（`mode`: `Selected(TargetProfile)` または `AllDirectories`）を用意し、`build` / `test` / `check` / `lsp` / `doc` / `api-diff` は `Selected(profile)`、`fmt` / `content_sha256` / `tzlib` 収録は `AllDirectories` を渡す。
4. **`check` / `audit` の `--target` とキャッシュキー更新（`src/main.rs`, `src/frontend_cache.rs`, `src/package_summary.rs`, `src/resident.rs`）**:
   - `Action::Check` と `audit_command` で `--target` を解析して `Project` ロードへ `TargetProfile` を渡し、非アクティブディレクトリの AST `extern` 監査を `Project::audit` に統合する。

## 実装手順

1. **ベースライン確認**: `cargo clippy --workspace --lib --bins -- -D warnings` と `cargo nextest run --locked --test suite_tooling packages::` を実行し通過件数を控える。
2. **`TargetProfile`・診断 `kind`・`parse_manifest` の `[sources]` 実装**: `SourcesSettings` のパースと構文エラー（未知キー、`"*"` 混在、glob 文字、重複、親子ネスト）の単体テストを追加して通す。
3. **ディレクトリ検証とターゲット別 `collect_sources` の実装**: ルートパッケージおよび依存パッケージで `common = ["*"]` からの自動除外、複数 OS キー間の `Unix/` 共有、空ディレクトリ許容、不在パス・シンボリックリンク・大文字小文字不一致の `E1011` 拒否を実装し、`tests/packages.rs` で検証する。
4. **`check --target`・キャッシュキー分離・`fmt` / `audit` 全ディレクトリ対応**: `tsuzuri check --target <TRIPLE>`、ターゲット別 `TZDEPS` / フロントエンドマニフェストキー、`fmt` の全ディレクトリ整形、`audit` の非アクティブ OS ディレクトリ内 `extern` / `@trusted` 検出を実装し、CLI 統合テストを通す。
5. **ドキュメント同期・ゲート検証**: `docs/language.md`・`docs/architecture.md`・`README.md` を更新し、`node scripts/gen-docs.mjs --check`・`node scripts/check-cli-docs.mjs`・`node scripts/check-pr-ready.mjs` および T2 テストを通す。

## テスト計画

- **単体テスト（`tests/packages.rs`, `src/main.rs`）**:
  - `common = ["*"]`（および `common` 省略）＋ `macos` / `windows` / `linux` 指定時に、各 `TargetProfile` で該当 OS ディレクトリのみが収集され他 OS ディレクトリが除外されること。
  - 依存パッケージ側の `[sources]` が消費者パッケージの `--target` に連動して切り替わること。
  - `macos = ["MacOS", "Unix"]`・`linux = ["Linux", "Unix"]` 共有時に macOS/Linux で 1 回だけ収集され Windows で除外されること、および空の `Windows/` ディレクトリが許容されること。
  - `"*"` 混在、glob 文字、存在しないディレクトリ、通常ファイル指定、シンボリックリンク、`MacOS` に対する `"macOS"` ケース不一致、`"Windows"` と `"Windows/Arm64"` の親子ネストが指定どおりの診断コード（`E0002` / `E1011`）で拒否されること。
- **CLI / E2E テスト（`tests/packages.mjs`）**:
  - `MacOS/Backend.tz` と `Windows/Backend.tz` に同名関数を持つパッケージに対し、同一ホスト上から `tsuzuri check --target aarch64-apple-darwin` と `tsuzuri check --target x86_64-pc-windows-msvc` が両方成功し、キャッシュ汚染が起きないこと。
  - 非アクティブ OS ディレクトリ内の未整形ファイルで `tsuzuri fmt --check` が失敗し、非アクティブ OS ディレクトリ内の `@trusted` なし `extern` が `tsuzuri audit --deny-warnings` で検出されること。
