# E30: パッケージ系列別アイソレーションと直接依存スコープ解決（`(name, series)` 複数メジャーバージョン共存・名前空間分離・オーファン規則）

| 項目 | 内容 |
| --- | --- |
| ID | E30 |
| 優先度 | P2（複数の `.tzlib` やパッケージが同一ライブラリの異なる非互換メジャーバージョン `1.x` と `2.x` を参照するダイヤモンド依存を、名前空間衝突・型クラス重複・シンボル衝突なしに透過的に共存させる） |
| 規模 | L |
| 依存 | [PW04](../../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md), [E04](E04-packages.md), [E10](E10-package-registry.md), [E15](E15-trust-boundary-and-capabilities.md), [E28](E28-tzlib-portable-package-archive.md), [E29](E29-tzlib-distribution-registry-and-mvs.md) |
| 後続 | [PW05](../../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md) |
| 関連 | [A37](A37-index-base-place-borrow.md), [G19](G19-editions-compatibility.md), [G26](G26-facts-model.md), [PB20](../../_perfs/_completed/PB20-dependency-package-analysis-and-object-cache.md) |
| 親 | [PW05](../../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md) |
| 状態 | done（2026-12-17。記録は「実装と検証（2026-12-17）」） |
| 起票 | 2026-12-16（HEAD `df74416d`） |
| 承認 | 確定（[GUIDE D-73](../GUIDE.md#d-73-単一ファイルライブラリパッケージ-tzlib-とパッケージ系列別アイソレーションe28e30)：「解決策 2：コンパイラによるパッケージ系列別アイソレーション（Rust / Cargo 方式）」を採用） |
| 手本にする既存実装 | MVS シリーズ計算: `src/package.rs` の `Version::series` と `src/fetch.rs` の `newest` マップ。名前解決・`using`・無修飾選択: `src/check/names_lookup.rs` の `module_path_with`・`namespace_path`・`choose`。型クラスオーファン検査: `src/polymorph.rs` の `validate_orphan_instance`・`is_program_type`。パッケージ別権限集計: `src/capabilities.rs` の `PackageId` 単位グラフ（`Policy::build`）。縮小解析のパッケージ境界: `src/package_summary.rs` |
| 主な影響ファイル | `src/package.rs`, `src/fetch.rs`, `src/driver/project.rs`, `src/lib.rs`, `src/check.rs`, `src/check/names_lookup.rs`, `src/polymorph.rs`, `src/polymorph/classes.rs`, `src/capabilities.rs`, `src/package_summary.rs`, `src/check_incremental.rs`, `src/docgen.rs`, `src/lsp.rs`, `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`, `src/explain/codes/E1011.md`, `src/explain/codes/E1016.md`, `tests/packages.rs`, `tests/packages.mjs`, `tests/lsp.rs`, `docs/language/01-overview-and-declarations.md`, `docs/language/07-diagnostics.md`, `docs/architecture/02-build-cache-and-platform.md`, `docs/architecture/03-frontend-and-types.md`, `docs/language.md`, `docs/architecture.md`, `README.md`, `_features/README.md`, `_features/GUIDE.md`（2026-12-17 に実装に合わせて訂正。`src/llvm.rs`・`src/kg/build.rs`・`tests/modules.rs` は変更が要らなかった） |

## 実装者向け早見

- **Wave 5 の子チケット**: Wave 5（親 [PW05](../../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md)）が子チケットとして引き受ける（2026-12-17）。着手は [PW04](../../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md) の完了の後で、Wave 5 のトレインの 3 番目のコミットにする（`E28` → `E29` → `E30` → `E31` → `E32`）。`docs/language.md`・`docs/architecture.md` の再合成と、`_features/README.md`・`_features/GUIDE.md` の更新は、`PW05` の締めくくりのコミットにまとめる。
- **ゴール**: `libA.tzlib` が `common 1.2.0`（`namespace = "Acme::Common"`）を、`libB.tzlib` が `common 2.0.0`（同じく `namespace = "Acme::Common"`）を参照している場合でも、**同一互換系列内は MVS で単一化しつつ、異なる互換系列（`(name, Version::series())`）は別パッケージインスタンスとして同時ロード・型分離・シンボル分離して共存**できるようにする（Rust / Cargo と同等のパッケージ系列別アイソレーション）。
- **単一系列プロジェクトの完全不変性**: グラフ内に同一パッケージ名または同一名前空間の複数インスタンスが存在しない通常のプロジェクトでは、内部モジュールキー・LLVM シンボル名・生成 IR・`Tsuzuri.lock`（`format: 1` / `format: 2`）を **1 byte も変えない**。
- **4 つの柱を必ずセットで入れる**:
  1. `(name, series)` 単位の MVS 解決と `Tsuzuri.lock` `format: 3`（および `[dependencies]` の任意 `package` / `namespace` エイリアス指定）。
  2. 複数系列同居時の内部モジュールキー分離（型 ID・単相化・LLVM シンボル衝突防止）と、参照元パッケージの `[dependencies]` に基づくスコープ付き名前空間解決。
  3. **直接依存スコープ隔離**: 各パッケージから名前空間参照・`using`・無修飾型/ケース探索（`Names::choose`）できる対象を「自パッケージ＋自身の `[dependencies]` で直接宣言したパッケージ（＋`std`）」のみに限定する。
  4. **パッケージ単位のオーファン規則（`E1016`）**・依存パッケージ内 `export def` の非外部 C シンボル化・異バージョン同名型の診断メッセージへの版番号併記。

## 目的

[E29](E29-tzlib-distribution-registry-and-mvs.md) の MVS 統合により、`1.1.0` と `1.3.0` のような互換バージョン差は単一の `1.3.0` に解決される。しかしエコシステムが成長すると、`libA.tzlib` は `common 1.2.0` を使い続け、`libB.tzlib` は破壊的変更後の `common 2.0.0`（または `0.1.0` と `0.2.0`）を使うケースが避けられない。

現行コンパイラは ① `fetch::select` がパッケージ名あたり 1 シリーズしか許さず `IncompatibleDependencyVersions`（`E1011`）で停止し、② `load_packages` が `manifest.namespace` の重複を `AmbiguousPackageRoot`（`E1011`）で拒否し、③ `Names` の `full_modules` と無修飾探索 `choose` が全パッケージを単一のフラット空間として扱うため、同一名前空間を持つ `v1` と `v2` を共存させられない。

本チケットでは、[GUIDE D-73](../GUIDE.md#d-73-単一ファイルライブラリパッケージ-tzlib-とパッケージ系列別アイソレーションe28e30) の第 3 段階としてコンパイラ内部にパッケージ系列別アイソレーションと直接依存スコープ解決を導入し、ライブラリ作者に名前空間のリネームを強いることなく複数メジャーバージョンの安全な共存を実現する。

## 着手条件と停止条件

### 着手条件

- [E28](E28-tzlib-portable-package-archive.md) と [E29](E29-tzlib-distribution-registry-and-mvs.md) が完了していること。
- GUIDE-LITE §3 の基準コマンドが通り、ベースライン通過件数を控えていること。

### 停止条件

- 単一系列しか持たない既存プロジェクト（全 `examples/`・`benchmarks/`・既存 `tests/features.mjs`）の生成 LLVM IR や診断出力が変わる場合。
- 型クラスのコヒーレンスが破れ、同一具体型に対して `v1` と `v2` から異なる `instance` が選ばれる経路が残る場合。
- 「既存テストへの影響」に記載した箇所（`tests/packages.rs` の旧単一バージョン拒否テスト 2 ケース）以外の既存テストの期待値を変える必要が出た場合（もし間接依存を直接参照していたテストが見つかった場合は、勝手にテストを書き換えず状況を整理して確認する）。

## 現状

- `src/fetch.rs` の `Fetcher::select` はすでに `newest: BTreeMap<(&str, (u64, u64)), Version>` で互換シリーズ別に MVS 最新版を計算しているが、`reached: BTreeMap<String, Requirement>` がパッケージ名単体で重複検査して異シリーズを `E1011`（`IncompatibleDependencyVersions`）で拒否している（E29 の後は 494 行目からの関数の 578 行目。起票時の `400`・`418` 行から動いていた。2026-12-17 に訂正）。
- `src/driver/project.rs` の `load_packages`（E29 の後は 324 行目から）は `namespaces: BTreeMap<String, PathBuf>` で全パッケージの `manifest.namespace` がグローバルに一意であることを要求している。
- `src/check/names_lookup.rs` の `Names::module_path_with`・`namespace_path` はグローバルな `self.full_modules` を引き、`Names::choose` は `ModuleOrigin::User` の全モジュールを一括で探索する（パッケージ境界を見ない）。
- `src/polymorph.rs:1585` の `validate_orphan_instance` は `ModuleOrigin::Std` 対 `ModuleOrigin::User` の 2 層のみを検査しており、ユーザーパッケージ A がユーザーパッケージ B の型に対して第三者クラスの孤児 `instance` を定義することを防いでいない。検査するのは `dispatch_positions` を持つ組み込みクラス（`Iterator`・`Index`・`IndexMut`・算術・複合代入）だけで、そのほかの組み込みクラス（`Display`・`Format` など）と `.tt` のクラスには呼ばれない（2026-12-17 に追記）。
- `src/capabilities.rs` はすでに `PackageId { name, root }` 単位で依存グラフを扱っているため、複数バージョン共存への親和性が高い。

## 変えてはいけない意味

1. **同一互換系列内の単一性**: 同じ `(name, Version::series())` に属する要求（例: `1.1.0` と `1.3.0`）は決して 2 インスタンスに分裂させず、必ず MVS で単一の `1.3.0` インスタンスに統合する。したがって `libA`（`common 1.1.0` 要求）が返す `Common::Token` を `libB`（`common 1.3.0` 要求）へそのまま渡すコードは型一致で通る。
2. **異メジャー系列間の厳格な型区別**: `common 1.2.0` の `Acme::Common::Token` と `common 2.0.0` の `Acme::Common::Token` は異なる公称型（別の `RecordId` / `UnionId` / `Handle`）であり、暗黙変換せず `E1003` で型不一致として報告する。
3. **単一パッケージ・非衝突グラフの IR 不変性**: 複数系列が同居しないグラフでは内部モジュールキーおよび生成 LLVM IR シンボルは従来と 1 byte も変わらない。

## 仕様

### 前提とする他チケットのインターフェース

- [E28](E28-tzlib-portable-package-archive.md) / [E29](E29-tzlib-distribution-registry-and-mvs.md): `tzlib::Archive`、`Tsuzuri.lock` `format: 3`、MVS 解決。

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
  - ロードされたパッケージ集合の中で、他のパッケージと `manifest.namespace`（またはモジュールフルパス）が重なるパッケージ（代表例: `common 1.2.0` と `common 2.0.0` の 2 シリーズ同居時は 2 つ目以降のシリーズ、または明示的に全重複系列に決定論的プレフィックスを付与 — ただし単一系列のみのときは無変更！）の内部モジュールキー `key` を、パッケージ識別子を含む一意キー（例: `2_0_0_common.Acme.Common.Point` のように ASCII 識別子文字と `.` のみで構成し、既存の LLVM マングリング `@tz.fn.<key>.<name>`・`%tz.record.<key>.<Type>`・`KEY_PATH` と完全互換な形式）にする。順序は `(manifest.namespace, manifest.name, parsed_version)` で決定的に定める。
  - **2026-12-17 に訂正（キーの形）**: 起票時の例 `common$2_0_0.…` は「ASCII 識別子文字と `.` のみ」と食い違っていた。`$` は識別子の文字ではなく、コンパイラは名前に `$` を含む関数と型を生成物として扱う（`find.rs` の検索の索引と候補、`llvm.rs` の `source_function_name` が除く）ので、`$` を含むキーのパッケージではこれらの機能が働かなくなる。採用した形は `<MAJOR>_<MINOR>_<PATCH>_<パッケージ名の - を _ にしたもの>`（`package::instance_segment`。`common 1.2.0` は `1_2_0_common`）で、キーの先頭の 1 セグメントにする。識別子の文字だけなので LLVM の名前と `KEY_PATH`（`::` ＋ `.` 区切りの修飾名）をそのまま通る。数字で始まるので、ソースが書けるどの名前空間とも重ならず、表示の側は先頭のセグメントが数字で始まるかどうかだけで見分けて除ける（`package::without_instance`）。パッケージ名の各部分は英字で始まるので、先頭の 3 つの数値が版、残りがパッケージ名と一意に読み戻せる（`package::instance_label`）。`check_modules_collect` のモジュール名の規則（各セグメントが識別子）は、このセグメントを除いた名前に適用する（マングリングと `KEY_PATH` は変えていない）。LLVM の型の名前は `%tz.rec.` ではなく `%tz.record.` である。
  - **2026-12-17 に訂正（付ける範囲と順序）**: 名前空間を共有するパッケージの**すべて**にセグメントを付ける（「2 つ目以降」ではない）。キーがパッケージ名と版だけで決まり、ほかにどのパッケージがあるかで変わらないからである。`canonical_root` は順序にもキーにも使わない（マシンごとに違う絶対パスが IR に影響しないようにする）。その代わり、名前空間が同じでパッケージ名と `Version::series` も同じ 2 つのパッケージ、または `version` が `MAJOR.MINOR.PATCH` の形でないパッケージは、これまでどおり `E1011`（`ambiguous_package_root`）で拒否する。同じ系列の 2 つの版を別インスタンスにしないので、「変えてはいけない意味」の 1 は path 依存にも成り立つ。
- **パッケージ別可視スコープ（直接依存カプセル化）**:
  - マニフェストを持つパッケージ `P`（ルートパッケージ `None` を含む）に属するモジュール `requester` から参照可能なユーザーモジュール集合 `visible_from(P)` を、**「`P` 自身の全モジュール」∪「`P` の `[dependencies]` に直接列挙された各依存先パッケージ `D` の全モジュール（そのエッジに `namespace` エイリアスがあれば `D` の既定名前空間プレフィックスをエイリアスに置換した表示名で公開）」** と定義する。
  - `Names::module_path_with`・`Names::namespace_path`・`Names::imported`・`Names::check_module`・`Names::choose`・`Names::builder_in_sight` はすべて `visible_from(P)` の範囲内のみを探索する。
  - **効果**:
    1. `libA` 内では `Acme::Common::Point` が `common 1.2.0` に一意解決され、`libB` 内では `Acme::Common::Point` が `common 2.0.0` に一意解決される。
    2. `libA` が内部実装だけで使う推移的依存パッケージ `internal-util` は `App` からは名前空間でも無修飾型名でも見えず、`App` の無修飾型探索を汚染しない（`App` 自身が `internal-util` を使いたい場合は `App` の `Tsuzuri.toml` に明示記載する）。逆向きも同じで、依存パッケージはルートパッケージのモジュールを名指しできない（2026-12-17 に追記。これに当たる既存のテストが 1 件あった。「既存テストへの影響」）。
    3. コンパイラがキーから作る名前（`KEY_PATH`。derive・単相化・エイリアス展開）と、解決済みのキーで引く検索（`searchable`・`function`・`member_function`）には範囲を適用しない（2026-12-17 に追記）。なお、`libA` の公開関数 `LibA::Api.make_token :: unit -> Acme::Common::Token` を `App` が呼び出して戻り値を変数 `let tok = LibA::Api.make_token ()` に束縛し、`LibA::Api.consume_token tok` に渡す操作は型推論された `Type::Named(RecordId)` を通じてそのまま動作する（`App` が型注釈で `Acme::Common::Token` の名前を直接書きたい場合のみ `App` 自身も `common` を `[dependencies]` に宣言する）。

### 3. パッケージ単位の型クラスオーファン規則・C ABI 保護・診断表示

- **パッケージ単位のオーファン規則（`E1016` `orphan_instance`）**:
  - `src/polymorph.rs` の `validate_orphan_instance` を全型クラス（組み込みクラスおよびユーザー定義 `.tt` クラス）とパッケージ境界 `Option<PackageId>` に拡張する。
  - パッケージ `P` が `instance C<T1, ...>` を宣言するとき、① 型クラス `C` が `P` 自身で宣言されているか、または ② `dispatch_positions` の少なくとも 1 つの位置の型ヘッド（`Type::Named` / `Type::Handle` 等）が `P` 自身で宣言された型でなければならない。違反時は `E1016`（`orphan_instance`）を報告する。
  - **2026-12-17 に訂正**: この規則を適用するのは**依存パッケージ**だけで、ルートパッケージとマニフェストのないプログラムには適用しない。理由は 2 つある。(1) 既存のテスト `package_summary::instances_of_the_root_and_the_dependency_are_checked_together` が、ルートパッケージの `instance Format<Sdk::Shapes.Tone>`（std のクラスを依存パッケージの型に実装する）を通る前提にしていて、ルートにも適用すると「既存テストへの影響」の外の期待値が変わる。(2) マニフェストのない単一のプログラムが std のクラスを std の型に実装する（`instance Monoid<i64>`）ことは今も書けて、これを拒否すると単一系列のプロジェクトの診断が変わる。ルートに依存するパッケージはないので、同じパッケージの 2 つの版がそれぞれ同じインスタンスを宣言する経路は、依存パッケージへの適用だけで塞がる。ルートのインスタンスがほかのパッケージのインスタンスと重なるときは、これまでどおり重複の `E1016` になる。`dispatch_positions` が空のクラス（型引数が 1 つの型クラス）では、その 1 つの型を位置として使う。組み込みクラスへの従来の検査（プログラムの型が要る）は先に行い、メッセージも変えていない。残る制限: ルートとして検査を通ったライブラリが、依存として読まれたときに初めて `E1016` になることがある（`--emit tzlib` の時点では検出しない）。
  - これにより、`common 1.2.0` と `common 2.0.0` がそれぞれ自身の型に対して定義する `instance` は決して重複せず、両者が `std` 型や第 3 のパッケージの型に対して重複 `instance` を定義することもコンパイル時に排除される。
- **依存パッケージ内の `export def` の扱い**:
  - ルートパッケージ以外の依存パッケージ内に書かれた `export def` は、ルートパッケージのビルド（`--emit exe` / `shared` / `object` / `wasm` / `header` / `bindings-*`）ではホスト公開 C ABI シンボル `tz_<name>` を生成せず、通常のパッケージ公開関数（`Visibility::Public, exported: false`）として扱う。これにより依存先同士や `common 1.x` / `2.x` 間で `tz_<name>` のリンク衝突が起きない。
- **異バージョン同名型の診断メッセージ明確化**:
  - `Type::display_with`（および `E1003` の `expected` / `found` 表示）において、プログラム内に同一表示名を持つ別の型 ID が存在する場合（例: `common 1.2.0` の `Acme::Common::Token` と `common 2.0.0` の `Acme::Common::Token`）、表示文字列に ` (package common 1.2.0)` / ` (package common 2.0.0)` を付与する（衝突がない通常時は表示を一切変えない）。
  - **2026-12-17 に訂正**: 付ける条件は「その型のパッケージが、ほかの読み込み済みパッケージと名前空間を共有している」こと（キーに instance のセグメントがあること）にした。同じ表示名の型が実際にあるかは調べない。`Type::display` は型検査の後の段（単相化・所有権・コード生成）でも `TypeContext` だけから呼ばれ、型の一覧を引けない場所があるので、キーだけで決まる条件にして、どの段の診断でも同じ表示にする。名前空間を共有するパッケージがないプロジェクトの表示は変わらない。
- **周辺サブシステムの整合**:
  - `src/package_summary.rs`（縮小解析）: 複数パッケージ系列同居時はパッケージ単位の到達グラフで安全に判定するか、同居検出時に保守的に完全解析へフォールバックして正しさを保証する（まずは保守的フォールバックまたはキーへのシリーズ反映で 1 byte 同一性を守る）。
  - `src/capabilities.rs`: `tsuzuri audit` のテキスト・JSON 出力で同一パッケージ名の複数バージョンが存在する場合も `PackageId` ごとに欠落なく出力されることを確認・テストする（`PackageInfo` はすでに `owner: Option<PackageId>` と `version` を保持している）。
  - `src/kg/`: 知識グラフのモジュール・宣言ノード ID は内部モジュールキー `key` を使うため、シリーズ分離されたキーによって自動的に衝突なく記録されることを検証する。
    - **2026-12-17 に訂正**: ノード ID はキーではなく表示名（`Acme::Common::Token`）である。同じ表示名の 2 つ目以降には `kg::ids` の既存の規則で `#2` が付くので、2 つの系列は別のノードとして記録される（`kg verify` も通る）。ファイルのパスは instance のディレクトリから始まる（`2_0_0_common/Acme/Common/Token.tz`）。`src/kg/` は変更していない。

## 設計

1. **`package.rs` / `fetch.rs` / `driver/project.rs`**:
   - `Dependency` に `package_name: String`（実パッケージ名、既定はテーブルキー）と `namespace_alias: Option<String>` を追加する（実装した名前は `Dependency::package` と `Dependency::namespace`。2026-12-17 に追記）。
   - `Fetcher::select` の `reached` を `BTreeMap<(String, (u64, u64)), Version>` に変更し、`IncompatibleDependencyVersions` を「**単一パッケージ内の同一実パッケージに対する互換レンジ衝突（エイリアスなし）**、またはローカル提供パッケージのバージョン不足」に限定して、異なる親パッケージからの `1.x` と `2.x` 要求を共存させる。
   - `LoadedPackage` に `direct_dependencies: Vec<DirectDep { alias_namespace: Option<String>, target: PackageId }>` と `disambiguated_prefix: Option<String>` を持たせる。グラフ内で `manifest.namespace` が一意なパッケージは `disambiguated_prefix = None`（従来どおり）、重複するパッケージのみ決定論的プレフィックスを付与する。
   - **2026-12-17 に訂正**: 実装は `LoadedPackage::instance: String`（空なら付けない）と、既存の `LoadedPackage::dependency_roots`（キーと依存先のルート）である。型検査へ渡す形は `package::PackageScope { index, namespace, instance, dependencies: Vec<(usize, Option<String>)> }` で、`Project::packages`（パッケージのルートから `PackageScope`）が持ち、`SourceInput::scope`・`ModuleInput::scope` がソースごとに参照する。E29 の `provided` はパッケージ名ごとの一覧にし、版の要求は、ルートが名指しした `.tzlib` のうち互換の範囲が同じものに向ける。範囲が合う `.tzlib` がなければ、E29 と同じ `E1011`（`incompatible_dependency_versions`）である（registry には問い合わせない。E29 のテスト `vendored_tzlib_stands_for_the_version_requirements_of_its_name` の期待値を保つ）。
2. **`check.rs` / `check/names_lookup.rs`**:
   - `ModuleInput` にパッケージの可視マップ情報を渡し、`Names` に `package_visible: BTreeMap<Option<PackageId>, PackageScope>`（自パッケージと直接依存パッケージの `full_module_name -> internal_key` マップおよび可視 `PackageId` 集合）を構築する（実装は `Names::packages: Vec<PackageNames>`（`PackageScope::index` で引く。`modules` と `visible`）と `Names::module_packages`。パッケージが 2 つ以上あるときだけ `Names::scope_packages` が 1 回作り、1 つ以下なら検索は `full_modules` のままで追加の検索も確保もない。2026-12-17 に追記）。
   - `module_path_with`・`namespace_path`・`imported`・`check_module`・`choose`・`builder_in_sight` を `requester` の所属 `Option<PackageId>` スコープ経由に切り替える。
3. **`polymorph.rs` / `polymorph/classes.rs`**:
   - `is_program_type` を `is_local_package_type(ty, types, names, requester_package)` に一般化し、ユーザー定義 `.tt` クラスの `instance` 登録時にも `validate_orphan_instance` を呼び出す（実装は、従来の検査のための `is_program_type` を残し、型を宣言したモジュールを返す `declaring_module` を足した。パッケージは `Names::owner`・`Names::dependency` で引く。2026-12-17 に追記）。
4. **診断表示と `export def` フィルタリング**:
   - `SourceInput` → `ModuleInput` で `package.is_some()` のモジュールの `export def` をホスト公開対象から除外する。
   - `Names::type_spelling` に同名異 ID 型検出時の `(package <name> <version>)` サフィックス付与を追加する（`check::type_display` にも同じ付与を入れた。`Type::display` が通るのはこちらである。2026-12-17 に追記）。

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
- **2026-12-17 に追記（実装で分かったこと）**:
  - 上の 2 ケースの共存を実行結果でも確かめるために、同じテストの `beta 1.0.0`・`eta 1.0.0` のソースを、要求した版の `gamma`・`zeta` の値を読むものに変えた。
  - 型とメッセージの機械的な追従: `Tsuzuri.lock` の項目のキーが `LockKey`（名前と系列）になったので、`tests/packages.rs` の lockfile を作る・引く箇所を補助関数 `locked`・`lock_key` に置き換えた（期待する lockfile の文字列は変えていない）。path 依存のキーの一覧を示すメッセージに `namespace` が加わったので、`tests/capabilities.rs` の `a_dependency_key_after_native_must_be_capabilities` と `src/package.rs` の `parses_the_native_opt_in_of_a_dependency` の文字列を変えた。`ModuleInput` を組み立てる `tests/parameter_conventions.rs` に `scope: None` を足した。
  - **3 件目の既存テストの変更（2026-12-17、委任で決定）**: `tests/package_summary.rs` の `a_graph_with_a_dependency_that_reaches_the_root_uses_reduced_analysis` は、依存パッケージ `sdk` の関数が、ルートパッケージ `app` のモジュールを `Tools.helper ()` と名指ししていた。直接依存だけを名指しできる規則（D2）では `sdk` から `app` は見えず、依存を循環させられないのでマニフェストでも解消できない。テストの名前と、縮小解析についての検査（最初は完全解析、記録は 1 件、以降とルートの本体の編集後は縮小解析で、知識グラフが完全解析と同じ）は保ち、ルートのコードに届く経路だけを型クラスに変えた。`sdk` が `Tools.tt` に型クラス `Helper` を宣言し、総称関数 `near` がそのメソッドを呼び、`app` が `Tools.tz` にインスタンスを書く。`near` の本文は `Tools`（`sdk` の型クラスのモジュールで、ルートのモジュールと同じ名前）を書くので、変更前と同じく `Summary::reaching` の対象に入り、縮小解析で検査し直される（テストと同じプロジェクトを手で再現して確かめた。記録した `.tzg` の `reaching_nodes` に `Sdk::Near.near` があり、`near` のノード・辺・事実の行は記録されない）。ルートのインスタンスの本体に効果と確保を足すと、縮小解析の知識グラフの `near` の事実に `Debug.print` が現れることも検査に足した。ただし、ルートの `Main.tz` が `near` を呼ぶので、`near` が `reaching` の対象から外れても縮小解析は `near` を残し、その事実を作り直す。ルートのモジュールを `Things` に改名して `near` を `reaching` の対象から外したテストも通った（`.tzg` には `near` の行が記録される）。このテストは `reaching` の経路を通るが、`reaching` が関数を見落とす誤りは検出しない。E30 では依存パッケージがルートの宣言を名指しできないので、依存パッケージのテキストがルートの宣言の名前を含むのは、このテストの `Tools` のように語が偶然一致するときだけである。
  - **4 件目の既存テストの変更（2026-12-17、委任で決定。PR #338 の Copilot のレビューの 3 回目への対応）**: `tests/api_diff.rs` の `effective_path_dependencies_resolve_without_becoming_root_api` は、path 依存の `shapes` を `0.1.0` から `0.2.0` に変え、公開する `type Local = Shapes::Point` と `read` が変わらない（`pure` を足しただけで non-breaking）ことを確かめていた。`api-diff --effective` が依存パッケージの型を版の互換の範囲で区別するようにしたので（「チケットから外れた判断」）、`0.1.0` と `0.2.0` の `Shapes::Point` は別の型になり、このテストは 2 件の breaking を報告する。このテストが確かめるのは、path 依存が解決されてルートの API にならないことと、`pure` を足す変更が non-breaking であることなので、期待値は変えず、`shapes-new` の版を同じ互換の範囲の `0.1.1` にした。互換の範囲が違う版への変更が変更として報告されることは、`tests/packages.rs` の `effective_api_diff_tells_the_versions_of_a_package_apart` が確かめる。

## ドキュメント

- `docs/language/01-overview-and-declarations.md`・`docs/language/07-diagnostics.md`・`docs/architecture/02-build-cache-and-platform.md`・`docs/architecture/03-frontend-and-types.md` を更新し、`node scripts/gen-docs.mjs` を実行する。
- `README.md` および `Tsuzuri-Reference`（`docs/modules/packages.md`・`docs/modules/imports-and-visibility.md`・`docs/types/type-classes.md`・`docs/compiler/diagnostics.md`）を同期する。

## 決定事項

- **D1（確定：[GUIDE D-73](../GUIDE.md#d-73-単一ファイルライブラリパッケージ-tzlib-とパッケージ系列別アイソレーションe28e30)）**: 異メジャー競合の解決には Go 風のパッケージ名改名強制ではなく、**コンパイラによる `(name, series)` アイソレーション＋直接依存スコープ解決（Rust / Cargo 方式）** を採用する。
- **D2（確定）**: 推移的依存の暗黙可視性を廃止し、各パッケージから名前解決できる外部パッケージを自身の `[dependencies]` の直接依存のみに限定する（カプセル化と無修飾名衝突防止のため）。
- **D3（確定）**: 複数パッケージ間で型クラスのコヒーレンスを静的に保証するため、オーファン規則（`E1016` `orphan_instance`）を全型クラス×パッケージ単位へ拡張する。

## 受け入れ条件

- [x] 複数の `.tzlib`（またはレジストリパッケージ）が同一ライブラリの非互換メジャーバージョン（`1.x` と `2.x`、`0.1.x` と `0.2.x`）を参照しても共存してビルド・実行でき、同一互換系列内は引き続き MVS で単一バージョンに統合される。
- [x] 直接依存スコープ隔離、パッケージ単位オーファン規則（`E1016`）、依存 `export def` の非外部化、および異バージョン同名型の版番号付き `E1003` 診断が機能している（オーファン規則は依存パッケージに適用。仕様 3 の訂正）。
- [x] 単一系列プロジェクトの生成 LLVM IR と既存ロックファイル（`format: 1` / `2`）が 1 byte も変わらない（既存の入力 250 件の IR と診断、E29 のコンパイラとの依存グラフ 3 種の IR の比較。「実装と検証」）。
- [x] `node scripts/check-pr-ready.mjs`・全 Rust テスト・関連 Node E2E スイートが通過している（`PW05` の締めくくりのコミットを載せたトレインで、`check-pr-ready.mjs` の 9 項目、全 Rust テスト 4,730 件、関連する Node E2E スイート、生成文書の検査がすべて通過した。詳細は `PW05` の完了の記録の「T2 の検証」にある）。

## 落とし穴

- `Names` で内部モジュールキーにプレフィックスを付けた際、ユーザー向けのエラーメッセージや `tsuzuri doc`・LSP ホバー表示に内部プレフィックス（`2_0_0_common.` 等。2026-12-17 に訂正）がそのまま露出しないよう、`Names::module_display` は元の論理名前空間（必要時のみ `(package common 2.0.0)` 注記）を返すように保つこと。
- `package_summary.rs` の `root_world` や `Summary::plan` は裸の名前とモジュール名の一致を前提にしているため、同一名前空間が複数シリーズ存在するグラフでは `Summary` キーにシリーズ構成を含めるか、複数シリーズ同居グラフでは縮小解析をスキップして完全解析とすることで誤省略を防ぐこと。

## 対象外

- 1 つのパッケージが依存先の型を自身の公開シグネチャで自動的に再エクスポートする `pub use` 構文（利用側が型名そのものをコードに書きたい場合は利用側の `[dependencies]` にも明示宣言する。型推論による値の受け渡しは宣言不要で動作する）。

## 実装と検証（2026-12-17）

Wave 5（[PW05](../../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md)）のトレインの 3 番目のコミットとして、手順 1〜4 と、手順 5 のうち章ファイル・`README.md` の更新と検証を実装した。レビューの後に修正された E29（`3502d50e`）の上に載せてある。下の表は、レビュー指摘への対応の後に実行し直した結果である。PR #338 の Copilot のレビューの 3 回目への対応の後（E28・E29 を載せ替えたあと）に実行し直したのは、fmt と clippy、6 つのテストバイナリの nextest、`packages.mjs`、`check-cli-docs`、250 件の IR の比較である。ほかの行はその前のビルドの結果で、そのあとの変更（`.tzlib` のファイルの出力保護、内容が同じ `.tzlib` の path 依存の比較、`publish` と `fetch` のパッケージ名、セグメントを持つパッケージの `std` の検査、`api-diff --effective` が依存パッケージの型に付ける名前）は、それらの行が比べる単一系列のプログラムの出力を変えない。

### 実装した内容

- `src/package.rs`: 依存の項目の `package = "..."`（取得元の前）と `namespace = "..."`（取得元のあと、`capabilities` より前）を `Dependency::package`・`Dependency::namespace` に読む。`LockKey`（名前と、registry のパッケージでは `Version::series`）を `parse_lock`・`render_lock` のキーにし、同じ名前の項目が複数あれば `format` 3 で書く。`PackageScope`（`index`・`namespace`・`instance`・`dependencies`、`written`、`hash`）、`instance_segment`・`without_instance`・`instance_label`。
- `src/fetch.rs`: `Fetcher::old`・`new`・`select` の `reached` を `(名前, 系列)` で引く。互換の範囲が違う要求を `E1011` にする分岐を削った。
- `src/driver/project.rs`: `load_packages` が、名前空間を共有するパッケージをパッケージ名と系列で区別して受け入れ（区別できなければ従来の `ambiguous_package_root`）、`provided` を名前ごとの一覧にして要求の系列で選び、走査の後でパッケージを名前空間・名前・版の順に並べて `LoadedPackage::instance` を付け、直接依存の名前空間の重複を `duplicate_dependency_namespace` で報告する。ルートパッケージには instance を付けない（キーが名前空間を含まないので重ならない）。`Project::packages`・`Project::scope`、instance のディレクトリから始まる `relative_path`、`offline_package` の `LockKey`。
- `src/lib.rs`: `SourceInput::scope`、`module_identity` の第 4 引数 instance。
- `src/check.rs`・`src/check/names_lookup.rs`: `ModuleInput::scope`、`Names::packages`（`PackageNames`）・`module_packages`・`scope_packages`・`modules_in_sight`・`in_sight`・`owner`・`dependency`。`module_path_with`・`namespace_path`・`imported`・`check_module`・`choose`・`builder_in_sight` を範囲つきにした。`namespace_display` が instance を除き、`type_display`・`type_spelling` が `(package <名前> <版>)` を付ける。依存パッケージの関数の `exported` を落とす。
- `src/polymorph.rs`・`src/polymorph/classes.rs`: `validate_orphan_instance` を全クラスの登録で呼び、依存パッケージのインスタンスにパッケージ単位の規則を加えた（`declaring_module`）。
- `src/package_summary.rs`・`src/check_incremental.rs`: instance を持つパッケージがあるプロジェクトでは縮小解析を使わない（`applies`）。要約のキーと常駐状態のキーに `PackageScope::hash` を入れ、`SUMMARY_FORMAT` を 5 にした。E31 がターゲットをキーに足すときは `dependency_key` に項目を足せばよく、`applies` の条件は変えなくてよい。
- `src/lsp.rs`（`ModuleNames::scoped`）、`src/docgen.rs`（`module_title`）、`src/capabilities.rs`（同じ名前のパッケージを版の順に並べる）。
- `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`: `since "2026.12.14+stable.1"` の組に `duplicate_dependency_namespace`（`E1011`）を足した。診断コードの番号は増やしていない。`src/explain/codes/E1011.md`・`E1016.md` を合わせた。

### 検証（macOS arm64、dev ビルド）

| コマンド | 結果 |
| --- | --- |
| `cargo nextest run --locked --test suite_tooling --test suite_frontend --test suite_types`（着手前） | 1786 件中 1785 件通過、2 件スキップ（`suite_tooling` 597、`suite_frontend` 590、`suite_types` 598。`packages::` 42、`modules::` 22）。失敗は `explain::the_docs_list_every_kind` だけ |
| `cargo nextest run --locked --lib --bin tsuzuri --test suite_tooling --test suite_frontend --test suite_types --test suite_ffi --no-fail-fast`（実装後） | 3148 件中 3147 件通過、3 件スキップ（`--lib` 907、`--bin tsuzuri` 53、`suite_tooling` 606、`suite_frontend` 591、`suite_types` 598、`suite_ffi` 393。`packages::` 50、`package_summary::` 27、`lsp::` 95、`modules::` 22）。失敗は `explain::the_docs_list_every_kind` だけ（着手前と同じ。生成文書の再生成で通る） |
| `cargo nextest run --locked --test suite_ownership parameter_conventions::`（`ModuleInput` を組み立てるテスト） | 58 件通過（レビュー指摘への対応の前の実行。対応ではこのテストと `ModuleInput` を変えていない） |
| `node tests/packages.mjs target/debug/tsuzuri` | 通過（E30 の節は、registry の `.tzlib` で `token-kit 1.2.0` と `2.0.0` を同居させ、`format` 3 の lockfile に両方の版があること、native と `wasm32` の `-O0`／`-O3` の結果が 42 であること、依存パッケージの `export def` が WASM の export にないことを確かめる） |
| `node tests/<suite>.mjs target/debug/tsuzuri`（依存パッケージの fixture を持つ `e2e`・`cache`・`frontend_cache`・`wasm_memory`・`ffi_extensions`・`host_bindings`・`server`・`codegen_units`） | 8 件とも通過（`overlapping instance for` の表示を直す前のビルドで実行した。そのあとのコンパイラの変更は、instance を持つキーを出す診断の文だけである） |
| 既存の入力 250 件（`examples/`・`benchmarks/algorithm/`・`tests/fixtures/**/Main.tz`）の `--emit llvm` と終了状態・標準出力・標準エラーを、トレインの基点のコンパイラの出力と比較 | 250 件のすべてで差分なし（`diff -rq` が 0 件。245 件がビルドに成功し、5 件は基点のコンパイラでも同じ診断で失敗する） |
| 依存を持つ単一系列のグラフ 3 種（1 つの系列のダイヤモンド（依存が `dyn Display` を書く）、`.tzlib` の path 依存、ディレクトリの path 依存）の `--emit llvm` を、E29 のコンパイラ（修正前の `a11d4967` のビルド。修正は取得の経路だけ）の出力と比較 | 3 種ともバイト単位で一致（280,376 バイト、1,749 バイト、1,749 バイト） |
| `tests/fixtures/*` と `examples/*` のディレクトリ 214 件を、それぞれ依存パッケージとして包んだプロジェクトの `check` の出力と終了状態を、E29 のコンパイラと比較 | 214 件とも一致（対応の前のコミットでは `dyn_dispatch` と `generic_records` が `E1016` で違った） |
| キーを出す診断（`unknown method`・`missing method`・`no instance for`・`has no field`（record の式と更新）・`the fields of`（2 か所）・`overlapping instance for`）と曖昧な名前の案内（record の型・union の型・型クラス・union のケース・アクティブパターン・ビルダーの別名）の 14 の入力と成功する 1 つを、単一系列の 3 つの形（マニフェストなし、パッケージ 1 つ、ルートと依存パッケージ 2 つ）で出して、E29 のコンパイラの `check` の出力と比較 | 45 件ともバイト単位で一致。ルートのモジュールも候補になる曖昧な名前の 7 件も一致（依存パッケージの中のコードは、E29 でも曖昧にならない形で書いた） |
| 同じ 15 の入力を、2 つの系列を同居させたプロジェクトで出して、`ba55d282` のコンパイラと比較 | `ba55d282` では 14 の診断のどれにもセグメントが出るか、書けない名前が並んだ。修正後はどの出力もセグメントを含まず、曖昧な名前の案内は `C1::Value.Token or C2::Value.Token`（`namespace = "Acme::CommonV1"` のときは `Acme::CommonV1::Value.Token`）のように示す |
| `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings` | 警告なし |
| `TSUZURI_BIN=target/debug/tsuzuri node scripts/check-cli-docs.mjs` | 4 検査とも通過（100 個のフラグ、27 個のコマンド、20 個の変数、74 個のコード） |
| `TSUZURI_BIN=target/debug/tsuzuri node scripts/gen-docs.mjs --check` | 失敗（想定どおり。`docs/language.md`・`docs/architecture.md` が章のファイルと違うことと、診断 kind の表の差分だけで、締めくくりのコミットで再生成する。`TSUZURI_BIN` を付けないと、このワークツリーにある古い `target/release/tsuzuri` が使われ、`tsuzuri doc std` が失敗する） |

テストはすべてオフラインで動く。期待する lockfile はテストに書いた文字列（`lock_json`）で、`.tzlib` のバイト列は E28 のテストの `reference_tzlib` で作る。足したテストは、`tests/packages.rs` の 7 件（`incompatible_versions_of_a_package_coexist_through_the_registry`、`incompatible_versions_of_a_package_coexist_as_vendored_tzlib_files`、`packages_name_their_direct_dependencies_and_own_their_instances`、`diagnostics_of_two_versions_show_the_names_that_sources_write`、`manifest_and_lock_name_two_versions_of_a_package`、`published_entries_name_the_packages_of_aliased_dependencies`、`effective_api_diff_tells_the_versions_of_a_package_apart`）、`tests/lsp.rs` の 1 件（`packages_of_one_namespace_resolve_in_the_package_of_each_file`）、`src/package.rs`・`src/lib.rs` の単体テスト各 1 件、`tests/packages.mjs` の E30 の節（native と `wasm32` の `-O0`／`-O3`）である。

### チケットから外れた判断

- キーの形、instance を付ける範囲、区別できないパッケージの扱い、オーファン規則の適用範囲、パッケージ名と版を表示に付ける条件、知識グラフの ID は、各節の「2026-12-17 に訂正」に書いた。
- 縮小解析は、複数の系列が同居するプロジェクトでは使わない（完全解析に任せる）。単一系列のプロジェクトでは使い、要約のキーに各ソースの範囲（依存の一覧と `namespace`）を足した。依存の一覧だけを変えたマニフェストで古い要約を使わないためである。
- 名指しできない名前の診断は、存在しない名前と同じ文である（「`[dependencies]` に足す」という案内は出さない）。案内を足すなら別チケットにする。
- `tests/modules.rs` には足していない。範囲の規則はマニフェストのあるプロジェクトでだけ働くので、`tests/packages.rs` と `tests/lsp.rs` で確かめた。
- `api-diff --effective` は、依存パッケージの型を、パッケージ名と版の互換の範囲（`Version::series`。E29・E30 が版をまとめる単位）で区別する（2026-12-17、委任で決定）。どのパッケージの型かは、名前ではなくモジュールの持ち主（`ModuleInput::package`）で決めるので、instance のセグメントの有無によらない。同じ互換の範囲の新しい版への更新は変更にならない。公開した型の依存パッケージを互換の範囲が違う版に変えると、型の名前が同じでもルートの利用者には別の型になるので、変更（breaking）として報告する。

### 残した制約（別チケットの候補）

- 依存パッケージのインスタンスの規則は、ルートパッケージには適用しない（2026-12-17、委任で決定。ルートに依存するパッケージはなく、インスタンスの表は 1 つなので、ルートのインスタンスがほかのパッケージのものと重なれば重複の `E1016` になる）。ルートとして検査したライブラリは通り、そのライブラリを依存にした利用側で初めて `E1016` になる（`instance Monoid<i64>` を持つライブラリで、`tsuzuri check` と `--emit tzlib` が通り、その `.tzlib` を依存にしたアプリケーションが `E1016` になることを確かめた）。`--emit tzlib` と `publish` で依存パッケージの規則を適用するのは別チケットにする。ルートを依存として検査するには、解析の入口に「この規則ではルートを依存として扱う」指定を通す必要がある（`dependency_package` がルートを返すようにする変更では実現しない）。
- 知識グラフは、依存パッケージの `export def` を `"export": true` と記録し、`origin` は `dependency:common` で版を含まない。
- instance のセグメントは、知識グラフの `span.path`、`tsuzuri doc` のファイル名、`-g` の `DISubprogram` の名前に、パスや名前の一部として現れる。
- 名前の候補（did-you-mean）は、名指しできないパッケージの名前を含むことがある。名指しできない名前の診断に「`[dependencies]` に足す」という案内はない。言語サーバーの、名前空間のないキーで探す経路は、パッケージの範囲を見ない。
- ルートが名指しした `.tzlib` の版が複数あるときの `E1011` のメッセージは、`provides version 1.3.0 and 2.0.0` と版を並べる。
- 1 つのパッケージの 2 つの版を要求するパッケージ（`package` が同じ 2 つの項目を持つマニフェスト）は、`publish` で公開できない（`E1011` `incompatible_dependency_versions`）。index の項目の `dependencies` はパッケージ名から版への対応で、1 つの名前に 1 つの版しか書けないからである。複数の版を書ける index の形式は別チケットにする（PR #338 の Copilot のレビューへの対応、2026-12-17、委任で決定）。
- マニフェストの名前空間が違い、ソースの `namespace` 宣言が同じ名前空間を書く 2 つのパッケージ（`namespace = "CommonV1"` の `common` 1.x と `namespace = "CommonV2"` の 2.x が、どちらも `namespace Acme::Common` と宣言するなど）は、セグメントが付かず、`E1011`（`module ... is declared by more than one file`）になる。セグメントを付けるかどうかは、ソースを読む前に `load_packages` がマニフェストの名前空間だけで決めるからである。仕様 2 の「（またはモジュールフルパス）」は実装していない（PR #338 の Copilot のレビューへの対応、2026-12-17）。

### レビュー指摘への対応（2026-12-17）

実装者と別のレビュアーが、コミット `ba55d282` に 6 件を指摘した。6 件とも対応し、このコミットに含めた。判断を仰いだ 2 点（上の 3 件目の既存テストと、オーファン規則をルートに適用しないこと）は、委任で決定した。対応を確かめる途中で、指摘 2 と同じ原因で `E1016` の `overlapping instance for` にもセグメントが出ることが分かったので、合わせて直した。

| 指摘 | 対応 | テスト |
| --- | --- | --- |
| 1. 依存パッケージが `dyn <組み込みクラス>` を書くと、コンパイラが生成する `Display<dyn Display>` が孤児として `E1016` になった（単一系列のグラフでも起きる） | `validate_orphan_instance` が、クラスの識別子が `Provenance::Generated` のインスタンスにパッケージ単位の規則を適用しない（最後の引数を `Span` から `&Ident` に変えた）。`Type::Dyn` では見分けないので、依存パッケージが手で書いた `instance <他パッケージのクラス><dyn Display>` は `E1016` のままである。`deriving` が生成するインスタンスも対象から外れるが、型はそのモジュールが宣言したものなので、規則を適用しても通る | `packages_name_their_direct_dependencies_and_own_their_instances`（`dyn Display` を書く依存パッケージを持つプログラムが動くことと、手書きの `instance Shapes::Shape.Shape<dyn Display>` の拒否）。fixture を依存として包んだ比較（下の表）。`dyn Display`・`dyn Hash`・ほかのパッケージの型クラスの `dyn` を書く依存パッケージの実行結果が E29 と同じことも手で確かめた |
| 2. 2 つの系列が同居すると、キーをそのまま出す診断に instance のセグメントが出た（`E1005`・`E1016` の 2 つ・`E1007`） | instance を持つキーだけ、ソースが書く名前とパッケージ名・版で表示する（`package::package_note`）。`E1007` は record の式と更新の 2 か所で、フィールドの一覧を示す help（`the fields of '…' are`）と `overlapping instance for` も同じ表示にした。instance のないキーの文は変えていない | `diagnostics_of_two_versions_show_the_names_that_sources_write`（キーを出す 6 つの文（`has no field` は record の式と更新の 2 か所）と、標準エラーが `_common` を含まないこと）。単一系列の文が E29 と同じバイト列であることは手で比較した（下の表） |
| 3. 無修飾の名前が曖昧なときの案内が、同じ名前を 2 つ並べ、参照元が書けない名前を示した | 型・型クラス・union のケース・アクティブパターン・ビルダーの別名の案内を、参照元のパッケージが書く名前で示す（`Names::module_display_from`。`class_result` と `ambiguous_alias` に参照元の引数を足した）。パッケージが 1 つ以下のときの文は変えていない | 同じテスト（5 つの文） |
| 4. ルートのディレクトリが、マニフェストが依存に付けた `namespace` と同じ名前だと、診断なしでその依存を隠した | `module_namespace_collision` の検査が、その `namespace` とも比べる。`Dependency::namespace` はファイルのパスから作るモジュール名と同じドット区切りで持つので、`Acme::CommonV2` のような 2 階層の名前空間も同じ比較で見つかる | 同じテスト（1 階層の `C1` と 2 階層の `Acme::CommonV2`。その隣の `app/Acme/Other.tz` は通る） |
| 5. ルートのマニフェストで、同じパッケージを `.tzlib` と版の要求の両方で書くと、キーのアルファベット順で結果が変わった | ルートのマニフェストは、ほかの項目が `.tzlib` で名指ししたパッケージへの版の要求を最後に読む。並べ替えるのはルートの項目だけで、E30 より前のマニフェストは 1 つのパッケージを 2 つの項目に書けないので、その順序は変わらない | `incompatible_versions_of_a_package_coexist_as_vendored_tzlib_files`（両方の順序）。両方の順序で `tsuzuri fetch` が lockfile を作らずに成功することも手で確かめた |
| 6. `package` の値が合わないときも「dependency key must match…」と出た。自分の名前空間と重なる依存のメッセージにテストがなかった。`E1011.md` から `incompatible_dependency_versions` が落ちていた | `package = "…" must match the dependency package name '…'` を足した（キーが合わないときの文は変えていない）。テストを足し、`E1011.md` に戻した。`E1011.md` の「What it covers」には、名指しした `.tzlib` が版の要求を満たさないときと書いた（互換の範囲が違う新しい版の `.tzlib` でも出るので「古い」とは書かない） | `diagnostics_of_two_versions_show_the_names_that_sources_write` |

指摘 1・4・5 の修正を元に戻したビルドで、対応するテストが失敗することを確かめた（1: 手書きの `dyn Display` のインスタンスの検査で `orphan_instance` が 2 件になる。4: `app/C1/Value.tz` を置いた検査が成功する。5: キーを入れ替えた順序で `E2007` になる）。2・3・6 のテストは標準エラーが期待する文を含むことを確かめ、修正前の文（`ba55d282` のコンパイラで出した）はどれも期待する文を含まない。

**Copilot のレビュー（PR #338、2026-12-17）**: トレインの中間 PR #338 に Copilot が付けた指摘のうち、このコミットの 3 件に対応した。

| 指摘 | 対応 | テスト |
| --- | --- | --- |
| 3. instance のセグメントを持つ依存パッケージのモジュールは、`full` がセグメントで始まるので、`namespace std::Extra` の宣言が予約の検査を通った（同じパッケージのほかの版がないときは拒否される） | `check_modules_collect` の `std` の検査を、`package::without_instance` でセグメントを除いた名前に対して行う | `diagnostics_of_two_versions_show_the_names_that_sources_write`（2 つの版を読み込んだときも 1 つのときも `E1011`） |
| 4. マニフェストの名前空間が違い（`CommonV1`・`CommonV2`）、ソースが同じ `namespace Acme::Common` を宣言する 2 つの系列にセグメントが付かず、重複したモジュールとして拒否された | 対応していない（残した制約）。セグメントとキーのディレクトリは、ソースを読む前に `load_packages` と `load_from_root_with` が決め、`namespace` 宣言はソースを字句解析した後でしか分からない。直すには、マルチパッケージのグラフの依存パッケージのソースのヘッダーを、キーを決める前に読む処理と、`relative_path`・範囲・キャッシュのキーの作り直しが要り、約 100 行を大きく超える。今の動作は `E1011`（duplicate module）の明示的な拒否である | なし |
| 5. `common-v1 = { package = "common", ... }` を持つライブラリを公開すると、index の項目の `dependencies` にキーの `common-v1` が入り、利用側が `index/common-v1.json` を探した。項目を直しても、`fetch_registry_package` がキーで比べるので一致しなかった | `fetch::publication` が `Dependency::package` を index の項目の名前にし、`fetch_registry_package` もマニフェストの要求を `Dependency::package` で引いて比べる。同じパッケージを名指しする 2 つの項目は index の項目で表せないので、`publish` は `E1011`（`incompatible_dependency_versions`）で拒否し、`fetch_registry_package` は不一致（`it requires two versions of one package`）とする（委任で決定） | `published_entries_name_the_packages_of_aliased_dependencies`（publish、index、fetch、run の往復と、2 つの版を要求するライブラリの拒否。git と `.tzlib` の両方の形） |

指摘 3 の修正と、指摘 5 のうち `fetch_registry_package` の修正を元に戻したビルドで、2 つのテストが失敗することを確かめた（3: `std` の名前空間の宣言が通る。5: 利用側の `fetch` が `its dependencies differ` になる）。

**Copilot のレビューの 2 回目（PR #338、2026-12-17）**: このコミットに 1 件の指摘があった。

| 指摘 | 対応 | テスト |
| --- | --- | --- |
| 1. `common` 1.2.0 と 2.0.0 を `C1`・`C2` として読み込むと、`api-diff --effective` が、公開関数の引数を `ref C1::Value.Token` から `ref C2::Value.Token` に変えた変更を「変更なし」と比べた。`semantic_api::collect` が `ResolvedApi::public_names` を `Names::module_display` で作り、2 つの系列のモジュールがどちらも `Common::Value` になっていた | `public_names` の名前に、instance を持つキーだけ `package::package_note` を付ける。`semantic_api.rs` で表示名をキーにしているもう 1 か所、COM の `interface_bases`（キーと親）にも同じ注記を付けた。`api_diff.rs` の表（`by_key`・`known_modules`・`iface_defs`・`local_types`）はルートパッケージの宣言だけを持ち、ルートには instance が付かないので変えていない。これらの名前は変更を判定する正規形（`Item::header`・`Member::text`）にだけ使われ、報告が引く宣言（`shown`）はソースの形のままである。instance のないグラフの比較は変わらない | `effective_api_diff_tells_the_versions_of_a_package_apart`（2 つの系列の C1 から C2 への変更が breaking で、報告の文はソースの形。1 つの系列の比較の出力は、修正の前のコンパイラと同じ文） |

指摘 1 の修正を元に戻したビルドで、このテストが失敗することを確かめた（2 つの系列の変更が終了コード 0 になる）。

**Copilot のレビューの 3 回目（PR #338、2026-12-17）**: 2 回目の対応に 1 件の指摘があった。

| 指摘 | 対応 | テスト |
| --- | --- | --- |
| 3. 比べる名前に `(package common 1.2.0)` が付くのは、2 つ目の系列があってグラフが instance のセグメントを使うときだけだった。使わない `common` 2.0.0 を `C2` として足すと、変わっていない `ref C1::Value.Token` の引数が変わった（breaking）と報告された | `semantic_api::collect` が、依存パッケージのモジュール（`ModuleInput::package` を持つもの）の名前に、パッケージ名と版の互換の範囲（`PackageScope::series` に足した `Version::series` の値）を付ける。`public_names` と `interface_bases`（キーと親）の両方で使い、名前の文字列からは読まない。同じ互換の範囲の新しい版は同じ型で、範囲が違う版への変更は変更として報告する（委任で決定。上の「チケットから外れた判断」）。報告の文は変えていない | `effective_api_diff_tells_the_versions_of_a_package_apart`（使わない 2 つ目の系列を足しても変更なし、`C1` から `C2` への変更は breaking、1.2.0 から 1.3.0 への更新は変更なし、`C1` を 2.0.0 に向けると breaking） |

### 更新した文書

`docs/language/01-overview-and-declarations.md`（節「直接依存だけを名指しできる名前解決と版の共存」を足し、ローカルパッケージ・registry・版の統合の節を直した。以前との違い 3 点: 間接依存と自分に依存しているパッケージを名指しできない、依存パッケージの `export def` はホストのシンボルにならない、依存パッケージのインスタンスはパッケージ単位の規則に従う）、`docs/language/07-diagnostics.md`（`E1011`・`E1016` の行）、`docs/architecture/02-build-cache-and-platform.md`（「パッケージ」の節と `SUMMARY_FORMAT`）、`docs/architecture/03-frontend-and-types.md`（「多相性」）、`README.md`。`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_features/GUIDE.md`・`_perfs/README.md` と Tsuzuri-Reference は、トレインの締めくくりで更新する。
