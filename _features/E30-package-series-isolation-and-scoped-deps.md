# E30: パッケージ系列別アイソレーションと直接依存スコープ解決（`(name, series)` 複数メジャーバージョン共存・名前空間分離・オーファン規則）

| 項目 | 内容 |
| --- | --- |
| ID | E30 |
| 優先度 | P2（複数の `.tzlib` やパッケージが同一ライブラリの異なる非互換メジャーバージョン `1.x` と `2.x` を参照するダイヤモンド依存を、名前空間衝突・型クラス重複・シンボル衝突なしに透過的に共存させる） |
| 規模 | L |
| 依存 | [PW04](../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md), [E04](_completed/E04-packages.md), [E10](_completed/E10-package-registry.md), [E15](_completed/E15-trust-boundary-and-capabilities.md), [E28](_completed/E28-tzlib-portable-package-archive.md), [E29](_completed/E29-tzlib-distribution-registry-and-mvs.md) |
| 後続 | [PW05](../_perfs/PW05-wave5-package-distribution-and-target-conditional-sources.md) |
| 関連 | [A37](_completed/A37-index-base-place-borrow.md), [G19](_completed/G19-editions-compatibility.md), [G26](_completed/G26-facts-model.md), [PB20](../_perfs/_completed/PB20-dependency-package-analysis-and-object-cache.md) |
| 親 | [PW05](../_perfs/PW05-wave5-package-distribution-and-target-conditional-sources.md) |
| 状態 | todo |
| 起票 | 2026-12-16（HEAD `df74416d`） |
| 承認 | 確定（[GUIDE D-73](GUIDE.md#d-73-単一ファイルライブラリパッケージ-tzlib-とパッケージ系列別アイソレーションe28e30)：「解決策 2：コンパイラによるパッケージ系列別アイソレーション（Rust / Cargo 方式）」を採用） |
| 手本にする既存実装 | MVS シリーズ計算: `src/package.rs` の `Version::series` と `src/fetch.rs` の `newest` マップ。名前解決・`using`・無修飾選択: `src/check/names_lookup.rs` の `module_path_with`・`namespace_path`・`choose`。型クラスオーファン検査: `src/polymorph.rs` の `validate_orphan_instance`・`is_program_type`。パッケージ別権限集計: `src/capabilities.rs` の `PackageId` 単位グラフ（`Policy::build`）。縮小解析のパッケージ境界: `src/package_summary.rs` |
| 主な影響ファイル | `src/package.rs`, `src/fetch.rs`, `src/driver/project.rs`, `src/lib.rs`, `src/check.rs`, `src/check/names_lookup.rs`, `src/polymorph.rs`, `src/polymorph/classes.rs`, `src/capabilities.rs`, `src/package_summary.rs`, `src/llvm.rs`, `src/kg/build.rs`, `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`, `tests/packages.rs`, `tests/packages.mjs`, `tests/modules.rs`, `docs/language/01-overview-and-declarations.md`, `docs/language/07-diagnostics.md`, `docs/architecture/02-build-cache-and-platform.md`, `docs/architecture/03-frontend-and-types.md`, `docs/language.md`, `docs/architecture.md`, `README.md`, `_features/README.md`, `_features/GUIDE.md` |

## 実装者向け早見

- **Wave 5 の子チケット**: Wave 5（親 [PW05](../_perfs/PW05-wave5-package-distribution-and-target-conditional-sources.md)）が子チケットとして引き受ける（2026-12-17）。着手は [PW04](../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md) の完了の後で、Wave 5 のトレインの 3 番目のコミットにする（`E28` → `E29` → `E30` → `E31` → `E32`）。`docs/language.md`・`docs/architecture.md` の再合成と、`_features/README.md`・`_features/GUIDE.md` の更新は、`PW05` の締めくくりのコミットにまとめる。
- **ゴール**: `libA.tzlib` が `common 1.2.0`（`namespace = "Acme::Common"`）を、`libB.tzlib` が `common 2.0.0`（同じく `namespace = "Acme::Common"`）を参照している場合でも、**同一互換系列内は MVS で単一化しつつ、異なる互換系列（`(name, Version::series())`）は別パッケージインスタンスとして同時ロード・型分離・シンボル分離して共存**できるようにする（Rust / Cargo と同等のパッケージ系列別アイソレーション）。
- **単一系列プロジェクトの完全不変性**: グラフ内に同一パッケージ名または同一名前空間の複数インスタンスが存在しない通常のプロジェクトでは、内部モジュールキー・LLVM シンボル名・生成 IR・`Tsuzuri.lock`（`format: 1` / `format: 2`）を **1 byte も変えない**。
- **4 つの柱を必ずセットで入れる**:
  1. `(name, series)` 単位の MVS 解決と `Tsuzuri.lock` `format: 3`（および `[dependencies]` の任意 `package` / `namespace` エイリアス指定）。
  2. 複数系列同居時の内部モジュールキー分離（型 ID・単相化・LLVM シンボル衝突防止）と、参照元パッケージの `[dependencies]` に基づくスコープ付き名前空間解決。
  3. **直接依存スコープ隔離**: 各パッケージから名前空間参照・`using`・無修飾型/ケース探索（`Names::choose`）できる対象を「自パッケージ＋自身の `[dependencies]` で直接宣言したパッケージ（＋`std`）」のみに限定する。
  4. **パッケージ単位のオーファン規則（`E1016`）**・依存パッケージ内 `export def` の非外部 C シンボル化・異バージョン同名型の診断メッセージへの版番号併記。

## 目的

[E29](_completed/E29-tzlib-distribution-registry-and-mvs.md) の MVS 統合により、`1.1.0` と `1.3.0` のような互換バージョン差は単一の `1.3.0` に解決される。しかしエコシステムが成長すると、`libA.tzlib` は `common 1.2.0` を使い続け、`libB.tzlib` は破壊的変更後の `common 2.0.0`（または `0.1.0` と `0.2.0`）を使うケースが避けられない。

現行コンパイラは ① `fetch::select` がパッケージ名あたり 1 シリーズしか許さず `IncompatibleDependencyVersions`（`E1011`）で停止し、② `load_packages` が `manifest.namespace` の重複を `AmbiguousPackageRoot`（`E1011`）で拒否し、③ `Names` の `full_modules` と無修飾探索 `choose` が全パッケージを単一のフラット空間として扱うため、同一名前空間を持つ `v1` と `v2` を共存させられない。

本チケットでは、[GUIDE D-73](GUIDE.md#d-73-単一ファイルライブラリパッケージ-tzlib-とパッケージ系列別アイソレーションe28e30) の第 3 段階としてコンパイラ内部にパッケージ系列別アイソレーションと直接依存スコープ解決を導入し、ライブラリ作者に名前空間のリネームを強いることなく複数メジャーバージョンの安全な共存を実現する。

## 着手条件と停止条件

### 着手条件

- [E28](_completed/E28-tzlib-portable-package-archive.md) と [E29](_completed/E29-tzlib-distribution-registry-and-mvs.md) が完了していること。
- GUIDE-LITE §3 の基準コマンドが通り、ベースライン通過件数を控えていること。

### 停止条件

- 単一系列しか持たない既存プロジェクト（全 `examples/`・`benchmarks/`・既存 `tests/features.mjs`）の生成 LLVM IR や診断出力が変わる場合。
- 型クラスのコヒーレンスが破れ、同一具体型に対して `v1` と `v2` から異なる `instance` が選ばれる経路が残る場合。
- 「既存テストへの影響」に記載した箇所（`tests/packages.rs` の旧単一バージョン拒否テスト 2 ケース）以外の既存テストの期待値を変える必要が出た場合（もし間接依存を直接参照していたテストが見つかった場合は、勝手にテストを書き換えず状況を整理して確認する）。

## 現状

- `src/fetch.rs:400` の `Fetcher::select` はすでに `newest: BTreeMap<(&str, (u64, u64)), Version>` で互換シリーズ別に MVS 最新版を計算しているが、`418` 行目の `reached: BTreeMap<String, Requirement>` がパッケージ名単体で重複検査して異シリーズを `E1011`（`IncompatibleDependencyVersions`）で拒否している。
- `src/driver/project.rs:367` の `load_packages` は `namespaces: BTreeMap<String, PathBuf>` で全パッケージの `manifest.namespace` がグローバルに一意であることを要求している。
- `src/check/names_lookup.rs` の `Names::module_path_with`・`namespace_path` はグローバルな `self.full_modules` を引き、`Names::choose` は `ModuleOrigin::User` の全モジュールを一括で探索する（パッケージ境界を見ない）。
- `src/polymorph.rs:1585` の `validate_orphan_instance` は `ModuleOrigin::Std` 対 `ModuleOrigin::User` の 2 層のみを検査しており、ユーザーパッケージ A がユーザーパッケージ B の型に対して第三者クラスの孤児 `instance` を定義することを防いでいない。
- `src/capabilities.rs` はすでに `PackageId { name, root }` 単位で依存グラフを扱っているため、複数バージョン共存への親和性が高い。

## 変えてはいけない意味

1. **同一互換系列内の単一性**: 同じ `(name, Version::series())` に属する要求（例: `1.1.0` と `1.3.0`）は決して 2 インスタンスに分裂させず、必ず MVS で単一の `1.3.0` インスタンスに統合する。したがって `libA`（`common 1.1.0` 要求）が返す `Common::Token` を `libB`（`common 1.3.0` 要求）へそのまま渡すコードは型一致で通る。
2. **異メジャー系列間の厳格な型区別**: `common 1.2.0` の `Acme::Common::Token` と `common 2.0.0` の `Acme::Common::Token` は異なる公称型（別の `RecordId` / `UnionId` / `Handle`）であり、暗黙変換せず `E1003` で型不一致として報告する。
3. **単一パッケージ・非衝突グラフの IR 不変性**: 複数系列が同居しないグラフでは内部モジュールキーおよび生成 LLVM IR シンボルは従来と 1 byte も変わらない。

## 仕様

### 前提とする他チケットのインターフェース

- [E28](_completed/E28-tzlib-portable-package-archive.md) / [E29](_completed/E29-tzlib-distribution-registry-and-mvs.md): `tzlib::Archive`、`Tsuzuri.lock` `format: 3`、MVS 解決。

### 1. `(name, series)` 単位の依存解決とマニフェストエイリアス構文

- **シリーズ別 MVS 解決**:
  - レジストリ依存およびバージョン付き `.tzlib` 依存は `SeriesKey = (String, (u64, u64))`（`(package_name, version.series())`）を解決単位とする。
  - `Tsuzuri.lock` は、同一 `name` の複数シリーズを含む場合に `format: 3` を使用し、`packages` 配列を `(name, version)` の辞書順で記録する（`(name, version.series())` の重複は `E2007` `invalid_lockfile`）。単一シリーズのみの Git / レジストリプロジェクトでは従来の `format: 1` / `format: 2` を維持する。
- **マニフェストの `package` / `namespace` エイリアス指定**:
  1 つのパッケージが自身の `[dependencies]` で同一パッケージの `v1` と `v2` を両方直接使いたい場合、または異なる 2 パッケージが偶然同じ `namespace` を宣言している場合に備え、依存エントリに任意の `package = "<実パッケージ名>"` と `namespace = "<このパッケージ内での表示名前空間>"` を許可する：
  ```toml
  [dependencies]
  common-v1 = { package = "common", version = "1.2.0", namespace = "Acme::CommonV1", capabilities = [] }
  common-v2 = { package = "common", version = "2.0.0", namespace = "Acme::CommonV2", capabilities = [] }
  ```
  - `package` 省略時は従来どおり依存テーブルのキー名が実パッケージ名となる。
  - **1 つのパッケージ自身の直接依存の間**（および自パッケージの既定名前空間との間）で有効な表示名前空間が衝突する場合のみ、`E1011`（`duplicate_dependency_namespace`: `direct dependencies '...' and '...' both use namespace '...'; add namespace = "..." to one entry`）を報告する。異なる親パッケージがそれぞれ別のシリーズを同じ `Acme::Common` 名前空間で参照することは衝突にならない。

### 2. 内部モジュールキー分離と直接依存スコープ名前解決

- **衝突時のみの決定論的内部モジュールキー分離**:
  - ロードされたパッケージ集合の中で、他のパッケージと `manifest.namespace`（またはモジュールフルパス）が重なるパッケージ（代表例: `common 1.2.0` と `common 2.0.0` の 2 シリーズ同居時は 2 つ目以降のシリーズ、または明示的に全重複系列に決定論的プレフィックスを付与 — ただし単一系列のみのときは無変更！）の内部モジュールキー `key` を、パッケージ識別子を含む一意キー（例: `common$2_0_0.Acme.Common.Point` のように ASCII 識別子文字と `.` のみで構成し、既存の LLVM マングリング `@tz.fn.<key>.<name>`・`%tz.rec.<key>.<Type>`・`KEY_PATH` と完全互換な形式）にする。順序は `(manifest.name, parsed_version, canonical_root)` で決定的に定める。
- **パッケージ別可視スコープ（直接依存カプセル化）**:
  - マニフェストを持つパッケージ `P`（ルートパッケージ `None` を含む）に属するモジュール `requester` から参照可能なユーザーモジュール集合 `visible_from(P)` を、**「`P` 自身の全モジュール」∪「`P` の `[dependencies]` に直接列挙された各依存先パッケージ `D` の全モジュール（そのエッジに `namespace` エイリアスがあれば `D` の既定名前空間プレフィックスをエイリアスに置換した表示名で公開）」** と定義する。
  - `Names::module_path_with`・`Names::namespace_path`・`Names::imported`・`Names::check_module`・`Names::choose`・`Names::builder_in_sight` はすべて `visible_from(P)` の範囲内のみを探索する。
  - **効果**:
    1. `libA` 内では `Acme::Common::Point` が `common 1.2.0` に一意解決され、`libB` 内では `Acme::Common::Point` が `common 2.0.0` に一意解決される。
    2. `libA` が内部実装だけで使う推移的依存パッケージ `internal-util` は `App` からは名前空間でも無修飾型名でも見えず、`App` の無修飾型探索を汚染しない（`App` 自身が `internal-util` を使いたい場合は `App` の `Tsuzuri.toml` に明示記載する）。
    3. なお、`libA` の公開関数 `LibA::Api.make_token :: unit -> Acme::Common::Token` を `App` が呼び出して戻り値を変数 `let tok = LibA::Api.make_token ()` に束縛し、`LibA::Api.consume_token tok` に渡す操作は型推論された `Type::Named(RecordId)` を通じてそのまま動作する（`App` が型注釈で `Acme::Common::Token` の名前を直接書きたい場合のみ `App` 自身も `common` を `[dependencies]` に宣言する）。

### 3. パッケージ単位の型クラスオーファン規則・C ABI 保護・診断表示

- **パッケージ単位のオーファン規則（`E1016` `orphan_instance`）**:
  - `src/polymorph.rs` の `validate_orphan_instance` を全型クラス（組み込みクラスおよびユーザー定義 `.tt` クラス）とパッケージ境界 `Option<PackageId>` に拡張する。
  - パッケージ `P` が `instance C<T1, ...>` を宣言するとき、① 型クラス `C` が `P` 自身で宣言されているか、または ② `dispatch_positions` の少なくとも 1 つの位置の型ヘッド（`Type::Named` / `Type::Handle` 等）が `P` 自身で宣言された型でなければならない。違反時は `E1016`（`orphan_instance`）を報告する。
  - これにより、`common 1.2.0` と `common 2.0.0` がそれぞれ自身の型に対して定義する `instance` は決して重複せず、両者が `std` 型や第 3 のパッケージの型に対して重複 `instance` を定義することもコンパイル時に排除される。
- **依存パッケージ内の `export def` の扱い**:
  - ルートパッケージ以外の依存パッケージ内に書かれた `export def` は、ルートパッケージのビルド（`--emit exe` / `shared` / `object` / `wasm` / `header` / `bindings-*`）ではホスト公開 C ABI シンボル `tz_<name>` を生成せず、通常のパッケージ公開関数（`Visibility::Public, exported: false`）として扱う。これにより依存先同士や `common 1.x` / `2.x` 間で `tz_<name>` のリンク衝突が起きない。
- **異バージョン同名型の診断メッセージ明確化**:
  - `Type::display_with`（および `E1003` の `expected` / `found` 表示）において、プログラム内に同一表示名を持つ別の型 ID が存在する場合（例: `common 1.2.0` の `Acme::Common::Token` と `common 2.0.0` の `Acme::Common::Token`）、表示文字列に ` (package common 1.2.0)` / ` (package common 2.0.0)` を付与する（衝突がない通常時は表示を一切変えない）。
- **周辺サブシステムの整合**:
  - `src/package_summary.rs`（縮小解析）: 複数パッケージ系列同居時はパッケージ単位の到達グラフで安全に判定するか、同居検出時に保守的に完全解析へフォールバックして正しさを保証する（まずは保守的フォールバックまたはキーへのシリーズ反映で 1 byte 同一性を守る）。
  - `src/capabilities.rs`: `tsuzuri audit` のテキスト・JSON 出力で同一パッケージ名の複数バージョンが存在する場合も `PackageId` ごとに欠落なく出力されることを確認・テストする（`PackageInfo` はすでに `owner: Option<PackageId>` と `version` を保持している）。
  - `src/kg/`: 知識グラフのモジュール・宣言ノード ID は内部モジュールキー `key` を使うため、シリーズ分離されたキーによって自動的に衝突なく記録されることを検証する。

## 設計

1. **`package.rs` / `fetch.rs` / `driver/project.rs`**:
   - `Dependency` に `package_name: String`（実パッケージ名、既定はテーブルキー）と `namespace_alias: Option<String>` を追加する。
   - `Fetcher::select` の `reached` を `BTreeMap<(String, (u64, u64)), Version>` に変更し、`IncompatibleDependencyVersions` を「**単一パッケージ内の同一実パッケージに対する互換レンジ衝突（エイリアスなし）**、またはローカル提供パッケージのバージョン不足」に限定して、異なる親パッケージからの `1.x` と `2.x` 要求を共存させる。
   - `LoadedPackage` に `direct_dependencies: Vec<DirectDep { alias_namespace: Option<String>, target: PackageId }>` と `disambiguated_prefix: Option<String>` を持たせる。グラフ内で `manifest.namespace` が一意なパッケージは `disambiguated_prefix = None`（従来どおり）、重複するパッケージのみ決定論的プレフィックスを付与する。
2. **`check.rs` / `check/names_lookup.rs`**:
   - `ModuleInput` にパッケージの可視マップ情報を渡し、`Names` に `package_visible: BTreeMap<Option<PackageId>, PackageScope>`（自パッケージと直接依存パッケージの `full_module_name -> internal_key` マップおよび可視 `PackageId` 集合）を構築する。
   - `module_path_with`・`namespace_path`・`imported`・`check_module`・`choose`・`builder_in_sight` を `requester` の所属 `Option<PackageId>` スコープ経由に切り替える。
3. **`polymorph.rs` / `polymorph/classes.rs`**:
   - `is_program_type` を `is_local_package_type(ty, types, names, requester_package)` に一般化し、ユーザー定義 `.tt` クラスの `instance` 登録時にも `validate_orphan_instance` を呼び出す。
4. **診断表示と `export def` フィルタリング**:
   - `SourceInput` → `ModuleInput` で `package.is_some()` のモジュールの `export def` をホスト公開対象から除外する。
   - `Names::type_spelling` に同名異 ID 型検出時の `(package <name> <version>)` サフィックス付与を追加する。

## 実装手順

1. **ベースライン確認**: `cargo nextest run --locked --test suite_tooling`・`--test suite_frontend`・`--test suite_types` を実行し通過件数を控える。
2. **シリーズ別 MVS 解決と `Tsuzuri.lock` 複数系列対応**: `package.rs`（`package = ...`, `namespace = ...`, `format: 3` 複数系列）・`fetch.rs`・`driver/project.rs` を更新する。
3. **直接依存スコープ解決と内部キー分離**: `Names` のスコープ分離と、重複名前空間時の内部キー分離・依存 `export def` 非エクスポート化を実装する。単一系列プロジェクトの生成 IR が 1 byte も変わらないことをテストで確認する。
4. **パッケージ単位オーファン規則と型不一致診断**: `polymorph` のパッケージ単位 `orphan_instance` 検査と、異バージョン同名型の `E1003` バージョン併記を実装する。
5. **`.tzlib` ダイヤモンド共存 E2E・周辺ツール（`audit` / `kg` / `lsp` / 縮小解析）検証**: `lib-a.tzlib`（`common-1.2.0.tzlib` 依存）と `lib-b.tzlib`（`common-2.0.0.tzlib` 依存）を同時に使う `app` をネイティブおよび `wasm32` でビルド・実行し、ドキュメントを更新して `check-pr-ready.mjs` を通す。

## テスト計画

- **ダイヤモンド異メジャー共存テスト（`.tzlib` およびレジストリ）**:
  - `common 1.2.0`（`record Token { v1: i64 }`、`instance Display<Token>`、`export def helper`）と `common 2.0.0`（`record Token { v2: string }`、`instance Display<Token>`、`export def helper`）を `.tzlib` として用意し、`lib-a.tzlib`（`common 1.2.0` 使用）と `lib-b.tzlib`（`common 2.0.0` 使用）の双方を `app` から呼び出して、ネイティブ・`wasm32`（`-O0` / `-O3`）でリンク衝突も型クラス衝突もなく正しい結果を返すこと。
  - さらに `lib-c.tzlib` が `common 1.3.0` を要求する場合、`1.x` 系は MVS で `1.3.0` に統合されつつ `2.x` 系（`2.0.0`）と計 2 インスタンスで共存すること。
- **型安全性・カプセル化・オーファン規則テスト**:
  - `lib-a` から得た `common 1.2.0` の `Token` を `lib-b`（`common 2.0.0` の `Token` を要求）に渡すと `E1003` となり、メッセージに `common 1.2.0` と `common 2.0.0` が明示されること。
  - `app` の `Tsuzuri.toml` で `common` を `[dependencies]` に書いていない状態では、`app/Main.tz` から `Acme::Common::Token` や無修飾 `Token` を直接参照できずカプセル化されていること。
  - `app` の `Tsuzuri.toml` で `common-v1 = { package = "common", version = "1.2.0", namespace = "Acme::CommonV1" }` と `common-v2 = { package = "common", version = "2.0.0", namespace = "Acme::CommonV2" }` を書けば、`app` 自身から両バージョンを同時に明示利用できること。
  - 依存パッケージ `bad-dep` が別パッケージ `common` の型に対して `std` クラスまたは第 3 パッケージのクラスの孤児 `instance` を定義すると `E1016`（`orphan_instance`）で拒否されること。
- **ツール連携・IR 不変性テスト**:
  - 単一系列のみのプロジェクトで本変更前後の生成 LLVM IR が 1 byte も変わらないこと。
  - 複数系列同居プロジェクトで `tsuzuri audit`・`tsuzuri kg build`・`tsuzuri lsp`・2 回目以降の縮小解析（`package_summary`）がエラーや不整合なく動作すること。

### 既存テストへの影響

- `tests/packages.rs` の `registry_rejects_incompatible_and_missing_versions` 内の先頭 2 ケース（`app` が `gamma 1.1.0` と `beta 1.0.0`（内部で `gamma 2.0.0`）を要求するケース、および `zeta 0.1.0` と `eta 1.0.0`（内部で `zeta 0.2.0`）を要求するケース）は、旧仕様「1 パッケージ名＝1 バージョン固定」を検査していたものである。本チケットにより異メジャー系列の共存が合法となるため、これら 2 ケースは「共存成功（`format: 3` ロック生成・ビルド成功）の検証」へ更新し、代わりに「1 つのマニフェスト内で `namespace` エイリアスなしに同一名前空間の 2 シリーズを直接要求した場合の `E1011`（`duplicate_dependency_namespace`）検証」を追加する。それ以外の既存テストは変更しない。

## ドキュメント

- `docs/language/01-overview-and-declarations.md`・`docs/language/07-diagnostics.md`・`docs/architecture/02-build-cache-and-platform.md`・`docs/architecture/03-frontend-and-types.md` を更新し、`node scripts/gen-docs.mjs` を実行する。
- `README.md` および `Tsuzuri-Reference`（`docs/modules/packages.md`・`docs/modules/imports-and-visibility.md`・`docs/types/type-classes.md`・`docs/compiler/diagnostics.md`）を同期する。

## 決定事項

- **D1（確定：[GUIDE D-73](GUIDE.md#d-73-単一ファイルライブラリパッケージ-tzlib-とパッケージ系列別アイソレーションe28e30)）**: 異メジャー競合の解決には Go 風のパッケージ名改名強制ではなく、**コンパイラによる `(name, series)` アイソレーション＋直接依存スコープ解決（Rust / Cargo 方式）** を採用する。
- **D2（確定）**: 推移的依存の暗黙可視性を廃止し、各パッケージから名前解決できる外部パッケージを自身の `[dependencies]` の直接依存のみに限定する（カプセル化と無修飾名衝突防止のため）。
- **D3（確定）**: 複数パッケージ間で型クラスのコヒーレンスを静的に保証するため、オーファン規則（`E1016` `orphan_instance`）を全型クラス×パッケージ単位へ拡張する。

## 受け入れ条件

- [ ] 複数の `.tzlib`（またはレジストリパッケージ）が同一ライブラリの非互換メジャーバージョン（`1.x` と `2.x`、`0.1.x` と `0.2.x`）を参照しても共存してビルド・実行でき、同一互換系列内は引き続き MVS で単一バージョンに統合される。
- [ ] 直接依存スコープ隔離、パッケージ単位オーファン規則（`E1016`）、依存 `export def` の非外部化、および異バージョン同名型の版番号付き `E1003` 診断が機能している。
- [ ] 単一系列プロジェクトの生成 LLVM IR と既存ロックファイル（`format: 1` / `2`）が 1 byte も変わらない。
- [ ] `node scripts/check-pr-ready.mjs`・全 Rust テスト・関連 Node E2E スイートが通過している。

## 落とし穴

- `Names` で内部モジュールキーにプレフィックスを付けた際、ユーザー向けのエラーメッセージや `tsuzuri doc`・LSP ホバー表示に内部プレフィックス（`common$2_0_0.` 等）がそのまま露出しないよう、`Names::module_display` は元の論理名前空間（必要時のみ `(package common 2.0.0)` 注記）を返すように保つこと。
- `package_summary.rs` の `root_world` や `Summary::plan` は裸の名前とモジュール名の一致を前提にしているため、同一名前空間が複数シリーズ存在するグラフでは `Summary` キーにシリーズ構成を含めるか、複数シリーズ同居グラフでは縮小解析をスキップして完全解析とすることで誤省略を防ぐこと。

## 対象外

- 1 つのパッケージが依存先の型を自身の公開シグネチャで自動的に再エクスポートする `pub use` 構文（利用側が型名そのものをコードに書きたい場合は利用側の `[dependencies]` にも明示宣言する。型推論による値の受け渡しは宣言不要で動作する）。
