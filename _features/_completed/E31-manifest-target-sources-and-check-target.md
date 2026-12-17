# E31: マニフェストのターゲット別ソース選択 `[sources]` と `check` / `audit` のターゲット対応

| 項目 | 内容 |
| --- | --- |
| ID | E31 |
| 優先度 | P2（単一パッケージ・単一 `.tzlib` 内で `MacOS/`・`Windows/`・`Linux/` 等の大規模 OS バックエンドディレクトリを `common = ["*"]` からの自動除外で共存させ、開発機上から別 OS ターゲットの静的検査を実行できるようにする） |
| 規模 | M |
| 依存 | [PW04](../../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md), [E04](E04-packages.md), [E15](E15-trust-boundary-and-capabilities.md), [G15](G15-platform-targets.md), ([E28](E28-tzlib-portable-package-archive.md)), ([E30](E30-package-series-isolation-and-scoped-deps.md)) |
| 後続 | [E32](E32-cfg-conditional-compilation-attribute.md), [PW05](../../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md) |
| 関連 | [E28](E28-tzlib-portable-package-archive.md), [G17](G17-incremental-compilation.md), [PB20](../../_perfs/_completed/PB20-dependency-package-analysis-and-object-cache.md) |
| 親 | [PW05](../../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md) |
| 状態 | done（2026-12-17。記録は「実装と検証（2026-12-17）」） |
| 起票 | 2026-12-16（HEAD `877dc284`）。2026-12-17 に「ドキュメント」「決定事項」「受け入れ条件」「落とし穴」「対象外」の節を追加 |
| 承認 | 確定（[GUIDE D-74](../GUIDE.md#d-74-ターゲット別ソース選択と条件付きコンパイル属性e31e32)） |
| 手本にする既存実装 | マニフェスト解析・相対パス検証: `src/package.rs` の `parse_manifest`・`relative_path`・`content_sha256`。モジュール探索とパッケージグラフ走査: `src/driver/project.rs` の `collect_sources`・`load_packages`・`audit`。ターゲット表現: `crates/tsuzuri-diagnostics/src/target.rs` の `Target`・`Platform`・`Os`。解析キャッシュ: `src/frontend_cache.rs`・`src/package_summary.rs`・`src/resident.rs` |
| 主な影響ファイル | `crates/tsuzuri-diagnostics/src/target.rs`, `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`, `src/package.rs`, `src/fetch.rs`, `src/tzlib.rs`, `src/driver.rs`, `src/driver/project.rs`, `src/capabilities.rs`, `src/frontend_cache.rs`, `src/package_summary.rs`, `src/lib.rs`, `src/watch.rs`, `src/doctest.rs`, `src/main.rs`, `src/explain/codes/E1011.md`, `tests/packages.rs`, `tests/package_summary.rs`, `tests/packages.mjs`, `tests/server.mjs`, `docs/language/01-overview-and-declarations.md`, `docs/language/06-numerics-recursion-abi.md`, `docs/language/07-diagnostics.md`, `docs/architecture/01-overview-and-principles.md`, `docs/architecture/02-build-cache-and-platform.md`, `docs/language.md`, `docs/architecture.md`, `README.md`, `_features/README.md`, `_features/GUIDE.md`（2026-12-17 に実装に合わせて訂正。`src/resident.rs` は変更が要らなかった） |

## 実装者向け早見

- **Wave 5 の子チケット**: Wave 5（親 [PW05](../../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md)）が子チケットとして引き受ける（2026-12-17）。着手は [PW04](../../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md) の完了の後で、Wave 5 のトレインの 4 番目のコミットにする（`E28` → `E29` → `E30` → `E31` → `E32`）。`docs/language.md`・`docs/architecture.md` の再合成と、`_features/README.md`・`_features/GUIDE.md` の更新は、`PW05` の締めくくりのコミットにまとめる。`E28`〜`E30` の後に実装するので、着手条件の「`E28` が先にマージされている場合」に当たる。`E29`・`E30` と組み合わせたときの確認は、`PW05` の「コミット順から決まる追加の確認」にある。
- **ゴール**:
  1. `Tsuzuri.toml` に `[sources]` セクション（受付キー: `common`・`excludes`・`macos`・`windows`・`linux`・`unix`・`wasm`）を追加し、`common = ["*"]`（または `common` 省略）の指定時に他ターゲットキーで登録されたディレクトリと `excludes` 指定ディレクトリを共通ソース収集から自動除外して、ビルド対象の単一ターゲットに合致するディレクトリのみを収集できるようにする。
  2. `excludes` に指定されたフォルダ（内部ドキュメント・サンプル・ベンチマーク・ツール等）は、ディレクトリ走査自体をスキップしてビルド・検査・`fmt`・`audit`・`package::content_sha256`・`--emit tzlib`・Git 依存取得のすべてから一貫して除外する（アーカイブ展開後などフォルダが存在しない環境でもエラーにしない）。
  3. ルートパッケージだけでなく依存パッケージ（`path`・`git`・レジストリ・[E28](E28-tzlib-portable-package-archive.md) の `.tzlib`）にも同一ターゲット条件および `excludes` 規則で `[sources]` を適用する。
  4. `tsuzuri check` および `tsuzuri audit` に `--target <native|wasm32|wasm64|TRIPLE>` を追加し、開発機と異なる OS 向けの静的検査を可能にする。
  5. `tsuzuri fmt`・`package::content_sha256`・`--emit tzlib`・`tsuzuri audit` では、ターゲット別の絞り込みは行わず全ターゲットの和集合（`common` ∪ 全ターゲットキー − `excludes`）を対象として構文検証・収録・`extern` 監査を行う。
- **既存プロジェクトの不変性**: `[sources]` を持たず `--target` も指定しない既存プロジェクトでは、収集ファイル順序と生成 LLVM IR を **1 byte も変えない**。構文パック `TZFRONT` はターゲットに依存させない。プロジェクトマニフェストと `TZDEPS` は、ソースの集合がターゲットで変わるプロジェクトでだけキーにターゲットが加わり、既定のターゲットでの 2 回目以降の実行は、従来どおりキャッシュを使う（「仕様」3 の 2、D5、D6）。

## 目的

UI フレームワークや OS 連携ライブラリ（例: `akari`）では、`MacOS/`（AppKit・Metal・Objective-C `extern class`）、`Windows/`（Win32・Direct3D 11・COM `extern interface`）、`Linux/`（Wayland・Vulkan）のように数千行規模の OS 固有バックエンドがディレクトリ単位で分かれる。現行の `collect_sources` はパッケージ配下の全 `.tz` ファイルを無条件に収集するため、単一パッケージ内に複数 OS のバックエンドを同居させると非対応 OS 側の宣言（データシンボル `E1008`、`MainThread` や `Com.create` の `PlatformUnsupportedApi`、同名モジュールの `DuplicateModule`）でビルドが失敗する。また、`docs/`・`examples/`・`benchmarks/`・内部ツール置き場などのパッケージに含めたくないフォルダに `.tz` サンプルやシンボリックリンク・多数のサブディレクトリが置かれていると、ビルド・`.tzlib` 収録・ディレクトリ上限検査（`E1017`）やシンボリックリンク不追従検査（`E1011`）へ意図せず巻き込まれる。さらに、`common` に共通ディレクトリを毎回手作業で列挙する方式では、開発規模の拡大に伴って設定の保守コストが増大する。

本チケットでは、[GUIDE D-74](../GUIDE.md#d-74-ターゲット別ソース選択と条件付きコンパイル属性e31e32) の第 1 段階として `common = ["*"]` とターゲット別ディレクトリ自動除外・`excludes` 除外フォルダ指定を備えた `[sources]` セクション、および `check` / `audit` の `--target` 対応を実装する。小粒度の宣言切替を担う `@cfg(...)` 属性は後続の [E32](E32-cfg-conditional-compilation-attribute.md) で追加する。

## 着手条件と停止条件

### 着手条件

- [E04](E04-packages.md)・[E15](E15-trust-boundary-and-capabilities.md)・[G15](G15-platform-targets.md) が完了していること（`_features/_completed/` で確認済み）。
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

2026-12-17 に、`E28`〜`E30` の後のコードと照合して次を足した。

- `tsuzuri fmt <directory>` は、指定したディレクトリの直下の `.tz`／`.tt`／`.tc` だけを整形し、マニフェストを読まない（`src/driver.rs` の `format_sources`、`docs/language.md` の「1 ファイル = 1 モジュール」、`tests/formatter.rs` が下位のディレクトリのファイルを変えないことを確かめている）。起票時の仕様は、`fmt` がパッケージのソースを再帰的に集める前提で書かれていた（「仕様」3 の 3 の訂正）。
- 常駐プロセス（`watch`・`serve`）が保持する解析のキーは、`src/resident.rs` ではなく `src/check_incremental.rs` の `options_key`・`inputs_key` が作る。`src/resident.rs` にプロジェクト識別キーはない（「仕様」3 の 2 の訂正）。
- `tests/frontend_cache.mjs` は、native のビルドが記録した依存パッケージの要約を、同じプロジェクトの `--target wasm32` のビルドが使うことを確かめている。キーに常にターゲットを入れると、このテストの期待値が変わる（「仕様」3 の 2 の訂正）。
- `.tzlib` のファイルを集めるのは `tzlib::package(&Project)` だけで、ファイルの規則は `tzlib::check_files`（`Archive::encode` と `Archive::decode` の両方が通る）にある。ストアの照合は `fetch::store_sha256`（`package_sha256`）、取得したパッケージの照合は `load_from_root_with` が読んだソースから計算する。パッケージのインスタンスごとのマニフェストは `LoadedPackage::manifest` にある（E28〜E30）。

## 既存テストへの影響

- `src/main.rs` の CLI 引数単体テストにある `assert!(parse(&["check", "app", "--target", "x86_64-unknown-linux-gnu"]).is_err());`（1 か所）は、`tsuzuri check --target <TRIPLE>` を正式サポートするため `is_ok()` および解決後ターゲットの検証へ更新する。
- 2026-12-17 に、型と列挙の変更に合わせた書き換えを足した。期待する振る舞いを変えたのは上の 1 か所だけである。
  - 節の順序の診断のメッセージは、受け付ける節を列挙している。`[sources]` を足したので、このメッセージを照合する 3 か所（`src/package.rs` の `rejects_malformed_native_link_section`・`rejects_malformed_capabilities`、`tests/packages.rs` の `manifest_accepts_registry_dependencies_and_index`）の文字列を `expected [package] followed by optional [dependencies], [sources], [wasm], ...` にした。
  - 型に足した項目と引数に合わせて、テストの書き方をそろえた。`src/main.rs` の `parses_audit_arguments` の `AuditArguments` のリテラル 2 か所（`target: None`）とテストの中の `parse` の `.ok()`（`parse_audit_arguments` が `Result` を返すようにしたため。「レビュー指摘への対応」の 6）、`src/cache.rs` 3 か所と `src/driver/tests.rs` 1 か所の `Project` のリテラル（`target`・`cache_target`・`inactive`）、`src/driver/tests.rs` の `Project::for_doc_example` の呼び出し 4 か所と `src/driver/project.rs` の `load_from_root_with` の呼び出し 7 か所（ターゲットの引数）、`src/package_summary.rs` の `the_key_follows_the_dependencies_and_the_shape_of_the_root` の `dependency_key` の呼び出し、`src/frontend_cache.rs`・`src/lib.rs` の `ProjectKey::new` の呼び出し、`src/watch.rs` の単体テストの `observe` の呼び出し 3 か所（ターゲットの引数）である。

## 変えてはいけない意味

1. `[sources]` セクションを持たないパッケージのモジュール収集順序・名前空間解決・生成 LLVM IR は従来と完全に一致させる。
2. `package::content_sha256` はホスト OS や `--target` に依存せず、パッケージ内の `Tsuzuri.toml` と全ターゲット有効ソース（`AllTargets`：`excludes` および明示 `common` 外を除く全ターゲット分の `.tz` / `.tt` / `.tc`）から決定論的に同一の SHA-256 を算出する。ローカルディレクトリ・Git 依存取得・`.tzlib` アーカイブの間でハッシュ規則を完全に一致させる。
3. 走査対象ディレクトリに対するシンボリックリンク不追従（`E1011` `symlink_not_followed`）および 1,024 ディレクトリ / 深さ 16 / 4,096 ファイルの上限（`E1017` `module_discovery_limit`）を維持する（`excludes` に該当し走査をスキップしたディレクトリ配下は上限カウントおよびシンボリックリンク検査の対象外）。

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
excludes = ["docs", "examples"]
macos = ["MacOS"]
windows = ["Windows"]
linux = ["Linux"]
```

1. **受付キー（7 種固定）**:
   - `common`・`excludes`・`macos`・`windows`・`linux`・`unix`・`wasm` のみを受け付ける。
   - 未知キーは `E0002`（`unknown_manifest_key`: `unknown sources key; expected common, excludes, macos, windows, linux, unix, or wasm`）、同一キーの重複は `E0002`（`duplicate_manifest_key`）とする。
   - `TargetProfile` との一致規則:
     - `macos`: `os == Some("macos")`
     - `windows`: `os == Some("windows")`
     - `linux`: `os == Some("linux")`
     - `unix`: `family == "unix"`（`macos` および `linux` で真）
     - `wasm`: `family == "wasm"`（`wasm32` および `wasm64` で真）
2. **`common` と `"*"` の構文規則**:
   - `common` キー省略時と `common = ["*"]`（1 要素のみ）は同一の意味（ルート直下の `.tz`/`.tt`/`.tc` ファイル ＋ `excludes` 集合 $E$ および全ターゲットキー登録ディレクトリの和集合 $R$ を除く全サブディレクトリ）として扱う。
   - `common = ["Core", "Layout"]` のような明示ディレクトリ配列（空配列 `[]` を含む）も許可する。明示リスト指定時も、パッケージルート直下の `.tz`/`.tt`/`.tc` ファイルは常に共通ソースに含める。
   - `excludes` は除外する相対ディレクトリパスの配列（空配列 `[]` 許可）とする。
   - `"*"` と他パスの混在（`common = ["*", "Core"]`）、`common` 以外のキー（`excludes` を含む）での `"*"` 指定、および `*`・`?`・`[` を含む文字列はすべて `E0002`（新規診断 kind `invalid_sources_entry`）で拒否する。
3. **パス形式と親子（ネスト）禁止規則**:
   - `"*"` 以外の各要素は `/` 区切りの相対ディレクトリパス（`backends/windows`・`docs/samples` のような多段パス可）とし、空文字列・先頭または末尾 `/`・空セグメント・`.`・`..`・`.` 始まりセグメント・`\` を含む指定は `E0002`（`invalid_sources_entry`）で拒否する。
   - 同一キー内での重複（ASCII 大文字・小文字のみ異なる重複を含む）、明示 `common` 配列とターゲットキー間での同一パス重複、および `excludes` と他キー（明示 `common`・全ターゲットキー）との間の同一パス重複は `E0002`（`duplicate_sources_entry`）で拒否する。
   - 異なるターゲットキー間での同一パス共有（例: `macos = ["MacOS", "Unix"]` と `linux = ["Linux", "Unix"]`）は許可する。
   - 異なる 2 つのパス間で一方が他方の親ディレクトリ（プレフィックス）になる指定（例: `"Windows"` と `"Windows/Arm64"`、`"Unix"` と `"Unix/Compat"`、`"docs"` と `"docs/samples"`、`macos = ["MacOS"]` と `excludes = ["MacOS/Scratch"]`。ASCII 大文字・小文字無視で比較）は、包含関係の矛盾を防ぐため `E0002`（`nested_sources_directory`）で拒否する。
   - **2026-12-17 に追記**: パスの形の検査（`invalid_sources_entry`）は、`:` と制御文字を含むパスも拒否する。`C:` は Windows でだけドライブ名として読まれ、パッケージのルートの外を指すためである（`tzlib::check_files` が path 依存に課している規則と同じ理由）。ASCII の大文字・小文字だけが違う 2 つの書き方（`"Unix"` と `"unix"`）は、ターゲットのキーどうしでも `duplicate_sources_entry` にする。大文字・小文字を区別するファイルシステムでは別のディレクトリ、区別しないファイルシステムでは同じディレクトリになり、ホストで意味が変わるためである。
4. **ディレクトリ実在・通常ディレクトリ・大文字小文字一致検査**:
   - **`common`（明示リスト）およびターゲット 5 キー（`macos`・`windows`・`linux`・`unix`・`wasm`）**: パッケージロード時、現在のターゲットで有効かどうかにかかわらず、記載されたすべてのディレクトリパスについて以下を検査する：
     - パスがシンボリックリンクである場合は `E1011`（既存の `symlink_not_followed`）。
     - パスが存在しない、または通常ディレクトリでない（通常ファイル等）場合は `E1011`（既存の `invalid_source_path`）。
     - 各パスセグメントが親ディレクトリの `fs::read_dir` エントリ名と ASCII 大文字・小文字まで完全一致しない場合（例: ディスク上は `MacOS` なのに `"macOS"` と記述）は `E1011`（既存の `source_filename_case_mismatch`）。
     - 実在する空ディレクトリ（内部に `.tz`/`.tt`/`.tc` が 0 件）は許可する。
   - **`excludes` キーの特則**:
     - 指定されたディレクトリパス（またはその途中セグメント）がディスク上に**存在しない場合はエラーにしない**（`--emit tzlib` や Git 依存ストア展開後は `excludes` フォルダ自体が含まれないため、存在チェックを必須にすると展開後のロードが必ず失敗する）。
     - パス（または途中セグメント）がディスク上に存在する場合、各セグメントが親ディレクトリの `fs::read_dir` エントリ名と ASCII 大文字・小文字違いでのみ一致するとき（例: ディスク上は `Docs` なのに `"docs"` と記述）は、OS 間の挙動差異を防ぐため `E1011`（`source_filename_case_mismatch`）で拒否する。
     - 指定されたパスまたは途中セグメントが通常ファイル（ディレクトリではない）の場合は `E1011`（`invalid_source_path`）で拒否する（`excludes` はディレクトリ単位専用とする）。
     - 一致したディレクトリ（対象がディレクトリへのシンボリックリンクの場合も含め、リンク先を辿らずに）はその時点で走査をスキップし、配下のファイル・サブディレクトリに対するシンボリックリンク検査や 1,024 ディレクトリ / 深さ 16 の上限カウントの対象外とする。
   - **2026-12-17 に追記（ストアのパッケージ）**: パッケージストアにあるパッケージ（git 依存、registry 依存、URL で取得した `.tzlib`）では、`common` とターゲットのキーのディレクトリも、不在をエラーにしない。ストアと `.tzlib` はソースだけを持つので、ソースのないディレクトリ（空のディレクトリ、ソース以外のファイルだけのディレクトリ）は取得した側に存在しない。不在をエラーにすると、「空のディレクトリを許可する」規則を使ったパッケージが、配布した先で必ず読み込めなくなる。大文字・小文字の一致、通常ファイル、シンボリックリンクの検査は、存在するパスに対して同じに行う。path 依存の `.tzlib` と、入力として渡した `.tzlib` は、ディスクのディレクトリではなく検証済みの中身を読むので、ディレクトリの検査の代わりに `tzlib::check_files` の検査を受ける（「仕様」3 の 4）。
   - **2026-12-17 に追記（診断の位置）**: ディレクトリの検査の診断は、そのパッケージの `Tsuzuri.toml` のパスに、キーと書いたパスを含むメッセージで出す（`[sources] macos lists 'macOS', but the directory entry is 'MacOS'; write it exactly as it is, including case`）。マニフェストの中の span は付けない。
5. **集合選択と依存パッケージへの適用**:
   - ルートパッケージおよび全依存パッケージ（`path`・`git`・レジストリ・`.tzlib`）のそれぞれで、`excludes` 集合 $E$・全ターゲット登録ディレクトリ和集合 $R$・単一 `TargetProfile` で有効なターゲット登録ディレクトリ和集合 $A \subseteq R$ に基づき、以下の 2 モードでソース集合を決定する：
     - **選択ターゲットモード `Selected(profile)`**（`build`（`tzlib` 以外）・`check`・`test`・`run`・`bench`・`doc`・`api-diff`・`lsp`・`kg`・`audit` のアクティブ解析）:
       - `common` がワイルドカード（省略または `["*"]`）のとき: ルート直下のソースファイル ＋ $E \cup (R \setminus A)$ を除く全サブディレクトリ配下のソース集合。
       - `common` が明示リスト $C$ のとき: ルート直下のソースファイル ＋ ディレクトリ集合 $C \cup A$ 配下のソース集合（未登録ディレクトリおよび $E$ は走査しない）。
     - **全ターゲットモード `AllTargets`**（`fmt`・`package::content_sha256`・`--emit tzlib`・Git 依存取得・`audit` の全ソース走査）:
       - `common` がワイルドカード（省略または `["*"]`）のとき: ルート直下のソースファイル ＋ $E$ を除く全サブディレクトリ配下のソース集合。
       - `common` が明示リスト $C$ のとき: ルート直下のソースファイル ＋ ディレクトリ集合 $C \cup R$ 配下のソース集合（未登録ディレクトリおよび $E$ は走査しない）。
       - いずれの場合も `AllTargets` はすべての `TargetProfile` に対する `Selected(profile)` の和集合と一致する。
   - **2026-12-17 に訂正（走査）**: 読み込みは、どのモードでも `AllTargets` を走査し、`Selected(profile)` はその中から選ぶ。`AllTargets` に入って `Selected(profile)` に入らないソースは、型検査に渡さずに保持する（`Project::inactive`。取得したパッケージの内容のハッシュの照合、`--emit tzlib`、`audit` が使う）。このため、ほかのターゲットのディレクトリにあるシンボリックリンク（`E1011`）と上限（`E1017`）は、どのターゲットの実行でも同じに報告される。ホストや `--target` によって読み込みの成否が変わることはない。グラフ全体の 4,096 件の上限は、保持するソースも数える。

### 3. CLI・キャッシュ・`.tzlib`・Git 依存・監査の動作仕様

1. **`tsuzuri check` / `tsuzuri audit` の `--target` 対応**:
   - `tsuzuri check [<input>] [--target <target>] [--json] [--deny-warnings] ...` を受理し、指定された `--target`（未指定時はホストネイティブ）から求めた `TargetProfile` でルートおよび全依存パッケージの `[sources]` を評価して型検査する。
   - `tsuzuri audit [<path>] [--target <target>] [--json] [--deny-warnings]` も同様に `--target` を受理する。
2. **キャッシュキーと常駐サーバーの分離**:
   - `src/frontend_cache.rs` の構文パック（`TZFRONT`）はファイル単位のまま全ターゲットで共有し、プロジェクトマニフェスト `m-<project key>.json`・`src/package_summary.rs`（`TZDEPS`）・`src/resident.rs` のプロジェクト識別キーに `TargetProfile::cache_key()` を含める（既定ターゲット単体で使う場合のヒット率は従来どおり維持する）。
   - **2026-12-17 に訂正**: ターゲットをキーに含めるのは、グラフのどれかのパッケージが `[sources]` にターゲットのキー（`macos`・`windows`・`linux`・`unix`・`wasm`）を持つプロジェクトだけにした（`Project::cache_target`。D6）。それ以外のプロジェクトは、ソースの集合がターゲットで変わらないので解析の結果も変わらず、キーもファイル名も以前と同じである。キーに常にターゲットを入れると、native のビルドが記録した要約を `--target wasm32` のビルドが使えなくなり、それを確かめている既存のテスト `tests/frontend_cache.mjs` の期待値が変わる（停止条件に当たる）。対象のファイルは、マニフェスト `m-`、要約 `s-`、知識グラフの依存パッケージ行 `g-` の 3 種で、パック `p-` は共有する。
   - **2026-12-17 に訂正（常駐プロセス）**: `src/resident.rs` にプロジェクト識別キーはない。常駐プロセスが保持する解析のキーは `src/check_incremental.rs` の `options_key`（モジュール名・名前空間・パッケージ・範囲の一覧）で、保持した解析は、モジュールごとの構文のハッシュを比べてから使われる。ターゲットを変えた実行は、モジュールの一覧が違えば別のキーになり、一覧が同じ（OS ごとのディレクトリのファイルが同じ `namespace` を宣言している）ならハッシュの違いからソースの編集と同じ経路で再解析される。このチケットではキーを変えず、`tests/server.mjs` で、1 つのサーバーがターゲットを変えた `check` に、サーバーなしの実行と同じ出力を返すことを確かめた。
3. **`tsuzuri fmt`（`--check` 含む）**:
   - `[sources]` のディレクトリ検証を実行したうえで、`AllTargets` モードで収集した**全ターゲットのソース**（`excludes` および明示 `common` 外を除く）を一括でパース・整形する。
   - **2026-12-17 に訂正**: この動作になるのは、`tsuzuri fmt <directory>` に渡したディレクトリの `Tsuzuri.toml` に `[sources]` の見出しの行があるときだけである（D7）。`fmt <directory>` は直下のファイルだけを整形する仕様で（「現状」の追記）、すべてのディレクトリで再帰に変えると、`[sources]` を持たない既存プロジェクトの `fmt` の結果と `tests/formatter.rs` の期待値が変わる。見出しのないディレクトリではマニフェストを解析しないので、マニフェストに誤りのある既存プロジェクトの `fmt` も変わらない。ファイルを 1 つ渡した `fmt <file>` は、これまでどおりそのファイルだけを整形する。
4. **`package::content_sha256`・`--emit tzlib`・Git 依存取得（`src/fetch.rs`）**:
   - すべて `AllTargets` モードで収集したソース（`excludes` および明示 `common` 外を除く全ターゲットのソース）をハッシュ計算・収録対象にする。
   - `src/fetch.rs` の `download` / `parse_tree` はリポジトリルートの `Tsuzuri.toml` を先に読み出して `[sources]` を解析し、`AllTargets` に含まれないパス（`excludes` 配下、および明示 `common` 指定時の `C ∪ R` 外）をストア書き込みと `content_sha256` 計算の前に除外する。これにより、ローカル作業木（`package_sha256`）・`tsuzuri publish`・Git 依存取得・`--emit tzlib` のすべてで SHA-256 が完全に一致する（`[sources]` を持たない既存パッケージでは動作不変）。
   - [E28](E28-tzlib-portable-package-archive.md) の `--emit tzlib` 実行時は、ホストターゲットの `analyze_all` に加え、`AllTargets` に含まれる非アクティブ `[sources]` ディレクトリ内の全ソースに対しても `parser::parse_with_source` を通して構文エラーが 0 件であることを確認する（`excludes` 配下のファイルはアーカイブに含めず、構文検査も対象外とする）。また `.tzlib` デコード時（`tzlib::decode`）は `Tsuzuri.toml` の `[sources]` に反して `AllTargets` 外（`excludes` 配下等）のパスが混入しているアーカイブを `E2007`（`tzlib_invalid`）で拒否する。
   - **2026-12-17 に訂正と追記**: `tzlib::decode` は `tzlib::Archive::decode` である。規則は `tzlib::check_files` に足したので、`Archive::encode`（`--emit tzlib`、`publish --tzlib-url`）と `Archive::decode`（path 依存、URL と registry の取得、`publish --tzlib`、入力の `.tzlib`）の両方に適用される。`check_files` は、`[sources]` の書き方と ASCII の大文字・小文字だけが違うディレクトリを持つ `.tzlib` も `tzlib_invalid` で拒否する（ディスクのディレクトリの検査に当たる）。非アクティブなソースの構文の確認は `tzlib::package` が行い、構文エラーはそのファイルの位置の `E0002` になる。`fetch::download` は、`parse_tree` を 2 回呼ぶ。1 回目は `Tsuzuri.toml` だけを選んで中身を読み、2 回目は `[sources]` から作った述語で `AllTargets` にないパスを、パス・モード・上限の検査の前に除く。解析できないマニフェストは `[sources]` なしとして扱い、その誤りは、取得の後の読み込みが報告する。
5. **`tsuzuri audit` の全ターゲット `extern` 監査**:
   - 選択された `TargetProfile` に対する型付き `capabilities::analyze` に加え、`AllTargets` に含まれる非アクティブ `[sources]` ディレクトリ内の全ソースファイルをパースして `extern`（`extern def`・`extern view`・`extern class`・`extern interface`）と `@trusted` 属性を走査し、未許可 `ffi` 権限の使用（`E1036`）・未信頼 `extern` 警告（`W1010`）・`Report` の `extern` 一覧へ重複なく統合する（別 OS ディレクトリに同名モジュールがあっても `DuplicateModule` を起こさない。`excludes` 配下はパッケージ構成ソースではないため監査対象外）。
   - **2026-12-17 に追記**: 非アクティブなソースの宣言は、型検査をしないので、どのコードから使われるかを調べられない。そのため、宣言を使われるものとして扱う。宣言の 1 つ 1 つを権限 `ffi` の使用の地点とし（位置は宣言の名前。`E1036` の対象）、`@trusted` のない宣言は、使用がなくても `W1010` の対象と `untrusted_externs` の数に入れる。アクティブなソースの `extern` は、これまでどおり使用があるときだけ `W1010` になる。`W1010` のメッセージは `extern function 'f' is in a source for another target and not marked '@trusted'; review its contract and add '@trusted' above its declaration` で、「最初に使われた位置」の関連情報は付けない。報告の `extern` の行には、テキストでは末尾の `other target`、JSON では `"inactive":true` を付け、`used` は 0 にする。非アクティブなソースの構文エラーは `audit` の失敗（終了コード 1）にする。対象の宣言は `extern def`・`extern view`・データシンボル・`extern class`・`extern category`・`extern protocol`・`extern interface` で、`extern type` はこれまでどおり行を持たない。

### 他チケットへの提供インターフェース

- `tsuzuri_diagnostics::target::TargetProfile`（`from_target`, `os`, `arch`, `family`, `matches_source_key`, `cache_key`）および `Project` の非アクティブ AST `extern` 監査補助関数を公開し、[E32](E32-cfg-conditional-compilation-attribute.md) の `@cfg` 述語評価と監査統合がそのまま再利用する。
- **2026-12-17 に確定した名前とシグネチャ**:
  - `TargetProfile::from_target(target: Target, triple: Option<Triple>) -> TargetProfile`、`TargetProfile::host() -> TargetProfile`、`os(self) -> Option<&'static str>`、`arch(self) -> &'static str`、`family(self) -> &'static str`、`matches_source_key(self, key: &str) -> bool`、`cache_key(self) -> &'static str`。`TargetProfile` は `Copy` で、`crate::target`・`crate::driver` からも名指しできる。
  - `Project::target: TargetProfile`（読み込んだターゲット）、`Project::cache_target: Option<TargetProfile>`（解析がターゲットで変わるプロジェクトでだけ `Some`）、`Project::inactive: Vec<SourceFile>`、`Project::inactive_index(position) -> usize`、`Project::load_for_target(input, kind: AnalysisKind, target, parallelism)`。
  - `capabilities::Analysis::add_inactive_externs(&mut self, program: &syntax::Program, module: &str, package: Option<PackageId>)`。構文の `Program` から `extern` の宣言を読んで、`Analysis::sites` と `Analysis::externs` に足す。`Project::audit` が、非アクティブなソースごとに呼ぶ。`@cfg` で除いた宣言だけを持つ `Program` を渡せば、同じ経路に合流する。
  - `package_summary::dependency_key(identity, target: Option<TargetProfile>, inputs)`、`frontend_cache::ProjectKey::new(root, kind, target: Option<TargetProfile>)`、`FrontendCache::target() -> Option<TargetProfile>`。`Some` を渡すとターゲット別のキーになる。`@cfg` を使うソースがあるプロジェクトをターゲット別にするときは、`Project::cache_target` を `Some` にする条件を足す。

## 設計

1. **`TargetProfile` と診断 `kind` の追加**:
   - `crates/tsuzuri-diagnostics/src/target.rs` に `TargetProfile` を追加する。
   - `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs` に `InvalidSourcesEntry`（`invalid_sources_entry`, `E0002`）・`DuplicateSourcesEntry`（`duplicate_sources_entry`, `E0002`）・`NestedSourcesDirectory`（`nested_sources_directory`, `E0002`）を追加し、`node scripts/gen-docs.mjs` で診断表を同期する。
2. **`Manifest::sources` のパース（`src/package.rs`）**:
   - `SourcesSettings { pub common: CommonSources, pub excludes: Vec<PathBuf>, pub targets: BTreeMap<SourceTargetKey, Vec<PathBuf>> }`（`CommonSources::All` 既定 / `Explicit(Vec<PathBuf>)`）を `Manifest` に追加し、`parse_manifest` で構文・重複（`excludes` 含む）・親子プレフィックス禁止を検証する。
   - 相対パスが `AllTargets` に含まれるかを判定する純粋関数 `SourcesSettings::includes_all_targets_path(&self, relative: &str) -> bool`（および `excludes` 一致判定）を提供し、`src/driver/project.rs`・`src/fetch.rs`・（E28 マージ後の）`src/tzlib.rs` で共有する。
3. **ディレクトリ検証とターゲット別 `collect_sources`（`src/driver/project.rs`, `src/fetch.rs`）**:
   - パッケージごとに `validate_sources_directories(root, &manifest.sources)` を実行し、`common` 明示リストおよびターゲット 5 キーは実在・通常ディレクトリ・非シンボリックリンク・大文字小文字完全一致を検証し、`excludes` は不在を許容しつつ存在時の大文字小文字一致・非通常ファイルを検証する。
   - `collect_package_sources(root, package_roots, &manifest.sources, mode)`（`mode`: `Selected(TargetProfile)` または `AllTargets`）を用意し、`build` / `test` / `check` / `lsp` / `doc` / `api-diff` は `Selected(profile)`、`fmt` / `content_sha256` / `tzlib` 収録は `AllTargets` を渡す。
   - `src/fetch.rs` の `package_sha256` が `collect_package_sources(..., AllTargets)` を使うようにし、`download` / `parse_tree` も `Tsuzuri.toml` の `manifest.sources` に基づいて `AllTargets` 外のエントリ（`excludes` 配下等）を除外する。
4. **`check` / `audit` の `--target` とキャッシュキー更新（`src/main.rs`, `src/frontend_cache.rs`, `src/package_summary.rs`, `src/resident.rs`）**:
   - `Action::Check` と `audit_command` で `--target` を解析して `Project` ロードへ `TargetProfile` を渡し、`AllTargets` の非アクティブディレクトリの AST `extern` 監査を `Project::audit` に統合する。
5. **2026-12-17 に訂正（実装した形）**:
   - `SourcesSettings` のディレクトリは `Vec<PathBuf>` ではなく `/` 区切りの `Vec<String>` にした。集合の判定を、ホストのパスの区切りによらない文字列の比較だけで書くためである。判定の関数は `holds`（ディレクトリ）・`enters`（走査が入るか）・`includes_all_targets_path`・`selects(relative, profile)` の 4 つで、`entries` がキーの名前とパスの組を列挙する。
   - 走査は `collect_sources(root, package_roots, sources)` の 1 つで、常に `AllTargets` を集める（`collect_package_sources(..., mode)` は作らなかった。「仕様」2 の 5 の訂正）。`Selected(profile)` は、読み込みが各ファイルに `selects` を当てて決める。
   - `validate_sources_directories(root, sources, stored)` の `stored` は、ストアのパッケージで不在を許すための引数である（「仕様」2 の 4 の追記）。
   - ターゲットは、`Project::load_for_target(input, kind, target, parallelism)` から `load_from_root_with` まで引数で渡す。既存の入口（`load`・`load_for_tests`・`load_for_docs`・`load_for_api`・`load_with_overlays`・`load_for_editor` と `_with_parallelism` の各版）はシグネチャを変えず、`TargetProfile::host()` を渡す。doc の例は別のスレッドで読み込まれるので、スレッドローカルの値では渡さず、`for_doc_example` の引数にした。`cli` は `build`・`run`・`test`・`bench`・`check` のすべてで `--target` のプロファイルを渡し、`watch`（`Watcher::for_target`）と `test --affected` の基準のプロジェクトも同じターゲットで読む。

## 実装手順

1. **ベースライン確認**: `cargo clippy --workspace --lib --bins -- -D warnings` と `cargo nextest run --locked --test suite_tooling packages::` を実行し通過件数を控える。
2. **`TargetProfile`・診断 `kind`・`parse_manifest` の `[sources]` 実装**: `SourcesSettings`（`common`・`excludes`・ターゲット 5 キー）のパースと構文エラー（未知キー、`"*"` 混在、`excludes` での `"*"`、glob 文字、重複、親子ネスト）の単体テストを追加して通す。
3. **ディレクトリ検証・ターゲット別 `collect_sources`・`fetch` 整合の実装**: ルートパッケージおよび依存パッケージで `common = ["*"]` からの自動除外、`excludes` の走査スキップ（不在許容・存在時ケース一致/通常ファイル拒否・配下シンボリックリンク/上限回避）、明示 `common` 時の `AllTargets` 絞り込み、複数 OS キー間の `Unix/` 共有、空ディレクトリ許容、不在パス・シンボリックリンク・大文字小文字不一致の `E1011` 拒否、および `src/fetch.rs` での `content_sha256` 一致を実装し、`tests/packages.rs` で検証する。
4. **`check --target`・キャッシュキー分離・`fmt` / `audit` 全ターゲット対応**: `tsuzuri check --target <TRIPLE>`、ターゲット別 `TZDEPS` / フロントエンドマニフェストキー、`fmt` の全ターゲット整形（`excludes` 除外）、`audit` の非アクティブ OS ディレクトリ内 `extern` / `@trusted` 検出（`excludes` 除外）を実装し、CLI 統合テストを通す。
5. **ドキュメント同期・ゲート検証**: `docs/language.md`・`docs/architecture.md`・`README.md` を更新し、`node scripts/gen-docs.mjs --check`・`node scripts/check-cli-docs.mjs`・`node scripts/check-pr-ready.mjs` および T2 テストを通す。

## テスト計画

- **単体テスト（`tests/packages.rs`, `src/main.rs`）**:
  - `common = ["*"]`（および `common` 省略）＋ `macos` / `windows` / `linux` 指定時に、各 `TargetProfile` で該当 OS ディレクトリのみが収集され他 OS ディレクトリが除外されること。
  - `excludes = ["docs", "examples/demo"]` を指定したとき、`docs/` や `examples/demo/` 配下の `.tz` / `.tt` / `.tc` が `check` / `build` / `fmt` / `audit` / `package::content_sha256` / Git 依存取得（`fetch`・`publish`）のすべてから除外されること。
  - `excludes` 指定ディレクトリがディスク上に存在しない場合でも正常にロードできること（展開済み `.tzlib`・Git ストア前提）。
  - `excludes` 指定ディレクトリ配下にシンボリックリンクや深いサブディレクトリがあっても `E1011` / `E1017` にならずスキップされる一方、`Docs` に対する `"docs"` のケース不一致は `E1011`（`source_filename_case_mismatch`）、通常ファイル指定は `E1011`（`invalid_source_path`）で拒否されること。
  - `common = ["Core"]` のような明示リスト指定時、`Core` およびターゲットキーに属さない未登録ディレクトリ配下の `.tz` が `AllTargets`（`fmt`・`content_sha256`・`--emit tzlib`・`audit`）にも含まれないこと。
  - 依存パッケージ側の `[sources]`（`excludes` 含む）が消費者パッケージの `--target` に連動して切り替わること。
  - `macos = ["MacOS", "Unix"]`・`linux = ["Linux", "Unix"]` 共有時に macOS/Linux で 1 回だけ収集され Windows で除外されること、および空の `Windows/` ディレクトリが許容されること。
  - `"*"` 混在、`excludes = ["*"]`、glob 文字、存在しないソースディレクトリ、通常ファイル指定、シンボリックリンク、`MacOS` に対する `"macOS"` ケース不一致、`excludes` と他キー間の重複、`excludes` 内やキー間の親子ネスト（`"Windows"` と `"Windows/Arm64"`、`"docs"` と `"docs/samples"` 等）が指定どおりの診断コード（`E0002` / `E1011`）で拒否されること。
- **CLI / E2E テスト（`tests/packages.mjs`）**:
  - `MacOS/Backend.tz` と `Windows/Backend.tz` に同名関数を持ち、`excludes = ["docs", "examples"]`（配下に構文エラーや別 `Main.tz` を含む `.tz` を配置）を宣言したパッケージに対し、同一ホスト上から `tsuzuri check --target aarch64-apple-darwin`・`tsuzuri check --target x86_64-pc-windows-msvc`・`tsuzuri fmt --check`・`tsuzuri audit` がすべて期待どおり動作し、キャッシュ汚染が起きないこと。
  - 非アクティブ OS ディレクトリ内の未整形ファイルで `tsuzuri fmt --check` が失敗し、非アクティブ OS ディレクトリ内の `@trusted` なし `extern` が `tsuzuri audit --deny-warnings` で検出されること（`excludes` 配下のファイルでは失敗・検出しないこと）。
- **2026-12-17 に追記（置いた場所と、ホストによらない書き方）**:
  - マニフェストの解析と集合の判定は `src/package.rs` の単体テスト（`parses_the_sources_section`・`sources_select_paths_by_target`・`rejects_malformed_sources`）、`TargetProfile` は `crates/tsuzuri-diagnostics/src/target.rs` の単体テスト、ディレクトリの選択と検査は `tests/packages.rs` の `sources_select_the_directories_of_each_target`・`sources_excludes_are_not_walked`・`sources_directories_are_checked_for_every_target` に置いた。明示の `common` のときに、どのキーにもないディレクトリが内容のハッシュ（ローカルのディレクトリと git の commit）・パッケージストア・`.tzlib`・`fmt`・`audit` から除かれることは、`sources_with_an_explicit_common_leave_unlisted_directories_out` に置いた。どのテストも、8 つのターゲット（5 つの OS の triple、`wasm32`、`wasm64`、`native`）を名指しして読み込むので、実行するホストによらず同じ期待値になる（`native` の期待値だけ `cfg!` で決める）。シンボリックリンクを使う部分は `#[cfg(unix)]` である。
  - [PW05](../../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md) の「機能を組み合わせた確認」は、`tests/packages.rs` の `sources_follow_the_target_in_dependencies_of_every_kind`（ローカルのディレクトリ・git の commit・`.tzlib` の `content_sha256` の一致と、6 種類の依存での `check --target`。6 種類は、ディレクトリの path 依存、`.tzlib` の path 依存、`file:///` の `tzlib` URL 依存、git 依存、commit を指す registry の項目、`.tzlib` を指す registry の項目）と、`tests/package_summary.rs` の `package_instances_select_their_own_sources_for_each_target`（`common 1.x` と `common 2.x` の共存）に置いた。OS ごとのディレクトリが同じモジュールを別の型で宣言するので、別のターゲットや別のインスタンスのディレクトリを読むと型検査が通らない。
  - キャッシュは `tests/package_summary.rs` の `targets_share_the_summary_of_a_project_without_target_directories`・`each_target_keeps_its_summary_and_the_targets_share_the_parses` と、`tests/server.mjs` の節で確かめる。
  - `tests/packages.mjs` の `fmt` と `audit` の項目は、macOS と Windows の両方のディレクトリにファイルを置き、`audit` は `--target` を名指しして、どのホストでも「ほかのターゲットのディレクトリ」が検査されるようにした。同じ節で、`[capabilities]` が `ffi` を許さないときにほかのターゲットの宣言が `E1036` になること、ほかのターゲットのソースの構文エラーで `audit` が終了コード 1 になり `check` は通ることも確かめる。

## ドキュメント

- `docs/language/01-overview-and-declarations.md`（`Tsuzuri.toml` の `[sources]`、`check`・`audit` の `--target`）、`docs/language/07-diagnostics.md`（診断 kind `invalid_sources_entry`・`duplicate_sources_entry`・`nested_sources_directory`）、`docs/architecture/02-build-cache-and-platform.md`（`TargetProfile`、ソース収集の `Selected(profile)` と `AllTargets`、ターゲット別のキャッシュキー）を更新し、`node scripts/gen-docs.mjs` で `docs/language.md`・`docs/architecture.md` を再生成する。
- `README.md` の「パッケージ管理 (`Tsuzuri.toml`)」と CLI の概要（`check`・`audit` の `--target`）を更新し、`node scripts/check-cli-docs.mjs` を通す。
- `Tsuzuri-Reference` を同期する。対象は、`docs/modules/packages.md`（`[sources]`）、`docs/compiler/cli.md`・`docs/compiler/options.md`（`check`・`audit` の `--target`）、`docs/compiler/platforms.md`（開発機と違う OS 向けの検査）、`docs/compiler/directives.md`（「`Tsuzuri.toml` によるプロジェクト設定」）、`docs/compiler/diagnostics.md`（診断 kind）である。ほかに記述が要るページがないかを、`[sources]`・`--target`・診断 kind の名前で全ページを検索して確かめる。

## 決定事項

- **D1（確定：[GUIDE D-74](../GUIDE.md#d-74-ターゲット別ソース選択と条件付きコンパイル属性e31e32)）**: ディレクトリ単位の分離と除外は `Tsuzuri.toml` の `[sources]` が担い、宣言単位の切り替えは [E32](E32-cfg-conditional-compilation-attribute.md) の `@cfg(...)` が担う。C/C++ 風のテキストプリプロセッサ（`#ifdef`）と汎用の glob は導入しない。
- **D2（確定：GUIDE D-74）**: 受付キーは 7 種に固定し、`common` の省略と `common = ["*"]` を同じ意味にする。共通ディレクトリを毎回列挙する保守を無くすため。
- **D3（確定：GUIDE D-74。`excludes` は 2026-12-17 に追記）**: 明示の `common` とターゲット 5 キーのディレクトリは、ターゲットが有効かどうかにかかわらず、実在・通常ディレクトリ・大文字小文字の一致を検査する。`excludes` だけは不在を許す。`--emit tzlib` と Git 依存のストアの展開後は、`excludes` のフォルダが存在しないため。
- **D4（確定：GUIDE D-74）**: ソースの集合は `Selected(profile)` と `AllTargets` の 2 つのモードで決める。`fmt`・`package::content_sha256`・`--emit tzlib`・Git 依存の取得・`audit` の全ソースの走査は `AllTargets` を使う。`content_sha256` をホスト OS と `--target` に依存させないため。
- **D6（2026-12-17、委任で決定）**: キャッシュのキーにターゲットを入れるのは、グラフのどれかのパッケージが `[sources]` にターゲットのキーを持つプロジェクトだけにする。ターゲットでソースが変わらないプロジェクトの、ターゲットをまたいだキャッシュの共有（native が記録した要約を wasm32 が使う）を保つためである。常に入れる案は、既存のテスト `tests/frontend_cache.mjs` の期待値を変えるので採らなかった。キーは `TargetProfile::cache_key` なので、`[sources]` では区別できない `wasm32` と `wasm64`、1 つの OS の 2 つのアーキテクチャも、別のキャッシュになる（性能だけの違いで、結果は変わらない）。
- **D7（2026-12-17、委任で決定）**: `tsuzuri fmt <directory>` がパッケージの全ターゲットのソースを整形するのは、そのディレクトリの `Tsuzuri.toml` に `[sources]` があるときだけにする。`fmt <directory>` は直下のファイルだけを整形する仕様で、既存プロジェクトの `fmt` の結果を変えないためである。
- **D8（2026-12-17、委任で決定）**: 読み込みは常に `AllTargets` を走査し、非アクティブなソースも読んで保持する。取得したパッケージの内容のハッシュの照合、`--emit tzlib`、`audit` が同じソースを使い、ほかのターゲットのディレクトリの誤り（シンボリックリンク、上限）がホストによらず同じに報告される。ソースを読めない誤り（UTF-8 でない、4 MiB を超える）も同じで、ほかのターゲットのディレクトリにあっても、どのコマンドも失敗する。
- **D9（2026-12-17、委任で決定）**: ストアのパッケージでは、`common` とターゲットのキーのディレクトリの不在をエラーにしない（D3 を `excludes` 以外へ広げた）。ストアと `.tzlib` はソースだけを持ち、ソースのないディレクトリは配布した先に存在しないためである。
- **D10（2026-12-17、委任で決定）**: `audit` は、非アクティブなソースの `extern` の宣言を、使われるものとして扱う（宣言が `ffi` の使用の地点になり、`@trusted` のない宣言は `W1010`）。型検査をしないソースでは使用を調べられないので、見落としのない側に倒す。
- **D5（2026-12-17、利用者の承認）**: 「実装者向け早見」の「構文キャッシュ・縮小解析キャッシュを 1 byte も変えない」を、「構文パック `TZFRONT` はターゲットに依存させず、プロジェクトマニフェストと `TZDEPS` のキーにターゲットを加える」に改めた。「仕様」3 の 2 と文言が食い違っていたためである。構文パックと `TZDEPS` のキーはコンパイラの identity（実行ファイルのハッシュと `FRONTEND_FORMAT`）を含むので、このチケットを実装したコンパイラは、前のコンパイラが書いたキャッシュをもともと使わない。キャッシュのファイルが変わらないことは確かめられず、保つのは既定のターゲットでのキャッシュの使われ方である。

## 受け入れ条件

- [x] `Tsuzuri.toml` の `[sources]`（`common`・`excludes`・`macos`・`windows`・`linux`・`unix`・`wasm`）を解析し、`common = ["*"]`（または `common` の省略）で、ほかのターゲットキーのディレクトリと `excludes` のディレクトリを共通ソースから除く。ビルド対象のターゲットに合うディレクトリだけを収集する。
- [x] 依存パッケージ（`path`・`git`・レジストリ・`.tzlib`）の `[sources]` も、利用側のパッケージと同じターゲットで評価する（E30 の系列ごとのインスタンスを含む）。
- [x] `tsuzuri check` と `tsuzuri audit` が `--target <native|wasm32|wasm64|TRIPLE>` を受け付け、開発機と違う OS のディレクトリを検査する。`--target` を変えた実行の間で、キャッシュを取り違えない。
- [x] `tsuzuri fmt`・`package::content_sha256`・`--emit tzlib`・Git 依存の取得・`tsuzuri audit` の `extern` の走査が `AllTargets` を対象にする。ローカルディレクトリ・Git 依存の取得・`.tzlib` で `content_sha256` が一致する（`fmt` は D7 の条件のディレクトリ）。
- [x] `excludes` のフォルダは、存在しなくてもエラーにならず、存在する場合は走査されない。
- [x] 「仕様」2 の構文とディレクトリの誤り（未知キー、`"*"` の混在、glob 文字、重複、親子ネスト、不在、通常ファイル、シンボリックリンク、大文字小文字の不一致）を、指定の診断（`E0002`／`E1011`）で拒否する。
- [x] `[sources]` を持たず `--target` も指定しない既存プロジェクトで、収集するファイルの順序と生成 LLVM IR が 1 byte も変わらない（既存の入力 250 件と、E30 のコンパイラとの依存グラフ 3 種の比較。「実装と検証」）。既存のテストの期待値の変更は、「既存テストへの影響」の 1 か所と、そこに挙げた型と引数に合わせた書き換えだけである。
- [x] 構文パック `TZFRONT` がターゲットに依存しない。既定のターゲットだけを使うプロジェクトで、2 回目以降の実行がプロジェクトマニフェストと `TZDEPS` のキャッシュを使う。
- [x] 「テスト計画」の項目をすべてテストにして、通過している（macOS arm64。ほかのホストはトレインの CI で確かめる）。
- [x] 「ドキュメント」の文書と `Tsuzuri-Reference` を更新している。`node scripts/check-pr-ready.mjs`、対象の Rust テスト、`node tests/packages.mjs` が通過している（章ファイルと `README.md` を更新し、`docs/language.md`・`docs/architecture.md` は `PW05` の締めくくりのコミットで作り直した。`Tsuzuri-Reference` はブランチ `docs/wave5-packages-and-targets` で更新し、トレインのマージの後にマージする。トレインで、`check-pr-ready.mjs` の 9 項目、全 Rust テスト 4,730 件、`node tests/packages.mjs` がすべて通過した。詳細は `PW05` の完了の記録の「T2 の検証」にある）。

## 落とし穴

- macOS と Windows の既定のファイルシステムは大文字と小文字を区別しないので、ディスク上の `MacOS` に対する `"macOS"` の存在確認は成功する。大文字小文字の一致は、親ディレクトリの `fs::read_dir` のエントリ名と比べて判定する（「仕様」2 の 4）。Linux でだけ結果が変わるテストにしない。
- `excludes` に一致したディレクトリは、配下に入る前にスキップする。先に再帰走査してから除くと、配下のシンボリックリンク（`E1011`）とディレクトリ数・深さの上限（`E1017`）に当たる。
- ターゲットを含めるキーは、プロジェクトマニフェスト `m-<project key>.json`・`TZDEPS`・常駐サーバーのプロジェクト識別キーである。構文パック `TZFRONT` には含めない（含めると、ターゲットごとにパックが分かれる）。2026-12-17 に訂正: 含めるのは、ソースがターゲットで変わるプロジェクトだけである。常駐プロセスのキーは変えていない（「仕様」3 の 2 の訂正）。
- 空のディレクトリ、ソース以外のファイルだけのディレクトリは、git の commit にも `.tzlib` にもストアにも入らない。ストアのパッケージでディレクトリの実在を求めると、配布した先でだけ読み込みが失敗する（「仕様」2 の 4 の追記）。
- doc の例は、`doctest::run` が別のスレッドで読み込む。ターゲットをスレッドローカルの値で渡すと、例だけがホストのターゲットで読み込まれる。
- キーにターゲットを足した結果、既定のターゲットでも毎回キャッシュを作り直す実装にしない。`[sources]` も `--target` も使わないプロジェクトで、2 回目の `check` がキャッシュを使うことをテストで確かめる。
- `src/fetch.rs` の `download`・`parse_tree` は、ストアへの書き込みと `content_sha256` の計算の前に、`AllTargets` に含まれないパスを除く。書き込んだ後に除くと、ローカルの作業木のハッシュと一致しない。
- `audit` は、非アクティブなディレクトリのソースを型検査に渡さず、パースした AST から `extern` と `@trusted` を読む。型検査に渡すと、別の OS のディレクトリにある同名のモジュールが `DuplicateModule` になる。

## 対象外

- トップレベル宣言の単位での切り替え（`@cfg(...)`）。[E32](E32-cfg-conditional-compilation-attribute.md) で実装する。
- 汎用の glob パターン（`*`・`?`・`[`）と、ファイル単位の指定。`[sources]` はディレクトリ単位だけを扱う。
- 7 種のほかの受付キーの追加。
- C/C++ 風のテキストプリプロセッサ（`#ifdef`）。

## 実装と検証（2026-12-17）

Wave 5（[PW05](../../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md)）のトレインの 4 番目のコミットとして、手順 1〜4 と、手順 5 のうち章ファイル・`README.md` の更新と検証を実装した。レビューの後に修正された E28〜E30（E30 は `2275211c`）の上に載せてある。下の表のうち、`cargo fmt`・`clippy`、Rust のテスト、`node tests/packages.mjs`・`server.mjs`・`frontend_cache.mjs`・`watch.mjs`、`check-cli-docs.mjs`、既存の入力 250 件の比較は、載せ替えと「レビュー指摘への対応（2026-12-17）」の後に実行し直した結果である。ほかの行は、載せ替えの前（E30 の `ba55d282` の上）の結果である。

### 実装した内容

- `crates/tsuzuri-diagnostics/src/target.rs`: `TargetProfile`。triple のない native は `Platform::HOST` の答えから OS とアーキテクチャを求める。`crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`: `since "2026.12.14+stable.1"` の組に `invalid_sources_entry`・`duplicate_sources_entry`・`nested_sources_directory`（`E0002`）を足した。診断コードの番号は増やしていない。
- `src/package.rs`: `[sources]` の解析（`Manifest::sources`、`SourcesSettings`・`CommonSources`・`SourceTargetKey`）、集合の判定（`holds`・`enters`・`includes_all_targets_path`・`selects`・`entries`）、マニフェストのテキストから `[sources]` だけを取り出す `sources_of`。
- `src/driver/project.rs`: `collect_sources` の第 3 引数（走査が入らないディレクトリは、種類を調べる前に飛ばす）、`validate_sources_directories`、読み込みで各ファイルを `selects` によって `Project::sources` と `Project::inactive` に分ける処理、`Project::target`・`cache_target`・`inactive_index`・`load_for_target`、`source_for_span` の非アクティブなソース、`Project::audit` の非アクティブなソースの `extern`。
- `src/capabilities.rs`: `Analysis::add_inactive_externs`、`ExternUse::inactive`・`ExternReport::inactive`、非アクティブな宣言の `W1010` の文、報告の `other target` と `"inactive":true`。
- `src/frontend_cache.rs`（`ProjectKey::selected`・`ProjectKey::target`・`FrontendCache::target`）、`src/package_summary.rs`（`dependency_key` のターゲット）、`src/lib.rs`（要約のキーにキャッシュのターゲットを渡す。言語サーバーは `None`）。
- `src/tzlib.rs`: `package` が非アクティブなソースも収録し、その構文を確かめる。`check_files` が `AllTargets` にないパスと、`[sources]` の書き方と大文字・小文字だけが違うディレクトリを拒否する。`src/fetch.rs`: `download` が commit の `Tsuzuri.toml` を先に読み、`parse_tree` の述語で `AllTargets` にないパスを検査の前に除く。`package_sha256` は `[sources]` に従って走査する。
- `src/driver.rs`（`format_sources`）、`src/watch.rs`（`Watcher::for_target`、`discover` が各ルートの `[sources]` に従って走査する）、`src/doctest.rs`（doc の例にプロジェクトのターゲットを渡す）、`src/main.rs`（`check --target`、`audit --target`、`--help`、診断の表示に非アクティブなソースを足した）。

### 検証（macOS arm64、dev ビルド）

| コマンド | 結果 |
| --- | --- |
| `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings` | 警告なし（引き継いだ時点の `src/watch.rs` は `cargo fmt` に通らなかったので、整形した） |
| `cargo nextest run --locked --lib --bin tsuzuri --test suite_tooling --test suite_frontend --test suite_types --no-fail-fast` | 2,766 件中 2,765 件通過、3 件スキップ（`--lib` 910、`--bin tsuzuri` 53、`suite_tooling` 614、`suite_frontend` 590、`suite_types` 598。`packages::sources_` の 6 件と `packages::checks_for_another_target_keep_the_knowledge_graph_of_this_machine` を含む）。失敗は、トレインの記録と同じ `explain::the_docs_list_every_kind`（生成文書の再生成で通る）だけである。載せ替えの直後の実行では、`--lib` の `server::serve_tests::servers_that_start_together_are_one_server`（4 つのサーバーを同時に起動するテスト）が機械の負荷で 1 回失敗し、単独で 3 回、`server::` の 29 件をまとめて 1 回実行し直して、すべて通過した。このチケットは `src/server.rs` を変えていない |
| `cargo nextest run --locked -p tsuzuri-diagnostics` | 39 件通過 |
| `node tests/packages.mjs target/debug/tsuzuri`、`server.mjs`、`cache.mjs`、`frontend_cache.mjs`、`watch.mjs` | 5 件とも通過（レビュー指摘への対応の後は、`cache.mjs` を除く 4 件を実行し直した） |
| `TSUZURI_BIN=target/debug/tsuzuri node scripts/check-cli-docs.mjs` | 4 検査とも通過（100 個のフラグ、27 個のコマンド、20 個の変数、74 個のコード） |
| 既存の入力 250 件（`examples/`・`benchmarks/algorithm/`・`tests/fixtures/**/Main.tz`）の `--emit llvm` と終了状態・標準出力・標準エラーを、トレインの基点のコンパイラの出力と比較 | 250 件のすべてで差分なし（`diff -rq` が 0 件。245 件がビルドに成功し、5 件は基点のコンパイラでも同じ診断で失敗する） |
| `[sources]` を持たない依存グラフ 3 種（ディレクトリの path 依存、`.tzlib` の path 依存、`file:///` の `tzlib` URL 依存）を、E30 のコミット（`ba55d282`）のコンパイラと比較 | `--emit tzlib` のバイト列（314 バイト）、`--emit llvm`（`-O3` の 3 種、`-O0` の 2 種、`wasm32` の 1 種）、`tsuzuri fetch` が書く `Tsuzuri.lock`（273 バイト）がすべてバイト単位で一致 |
| キャッシュ（D5・D6）: 依存を持つプロジェクトの `check` を `TSUZURI_TIME_PASSES=1` で実行 | `[sources]` なし: 1 回目が要約を記録し、2 回目、`--target wasm32`、`--target aarch64-apple-darwin` が同じ要約を使う（`m-` 1、`s-` 1、`p-` 1）。依存に OS のディレクトリがある: 既定のターゲットの 2 回目と、ホストと同じキーの `--target aarch64-apple-darwin` は要約を使う。`x86_64-pc-windows-msvc` は 1 回目に自分の要約を記録して 2 回目に使い、`wasm32` も 1 回目は自分の要約を記録する（`m-` 3、`s-` 3、`p-` 1）。E30 のコンパイラは `[sources]` なしのプロジェクトで同じ記録と使用をする |
| `node scripts/gen-docs.mjs --check` | 失敗（想定どおり。`docs/language.md`・`docs/architecture.md` の再合成と、診断 kind の表の 3 件だけが差分で、締めくくりのコミットで再生成する） |

引き継いだ時点の実装に対して、テストの空白を 3 つ埋めた。registry の `.tzlib` の項目を `sources_follow_the_target_in_dependencies_of_every_kind` の依存の種類に足した。明示の `common` のときの `AllTargets` を確かめる `sources_with_an_explicit_common_leave_unlisted_directories_out` を足した。`tests/packages.mjs` に、ほかのターゲットの宣言の `E1036` と、ほかのターゲットのソースの構文エラーで `audit` が失敗することの確認を足した。

### チケットから外れた判断

- 走査の形（常に `AllTargets` を走査し、非アクティブなソースを保持する）、集合の判定の関数、ストアのパッケージのディレクトリの検査、`fmt <directory>` の条件、キャッシュのキーにターゲットを入れる条件、`audit` の非アクティブな宣言の扱いは、「仕様」「設計」の「2026-12-17 に訂正」「2026-12-17 に追記」と、「決定事項」の D6〜D10 に書いた。
- `check --target` が行うのは、ソースの選択と型検査までである。コード生成で出る診断（ターゲットにない API の `E2002` など）は `check` では出ない（`docs/language/01-overview-and-declarations.md` に書いた）。

### 残した課題

- `tsuzuri fmt <directory>`（`[sources]` のあるディレクトリ）が走査しないのは、マニフェストが path で直接名指す依存パッケージのディレクトリだけである（「レビュー指摘への対応」の 1）。依存パッケージがさらに path で名指すパッケージのディレクトリがこのパッケージの中にあると、`fmt` はそれも整形する（読み込みはグラフのすべてのパッケージのルートを除く）。除くには `load_packages` の結果が要る。下位のディレクトリを `excludes` に書くと整形されない。`fetch::package_sha256` は、以前からパッケージのルートを渡さずに走査している。
- 知識グラフを書かないのは、ホストと違うターゲットの `check` だけである（「レビュー指摘への対応」の 5）。`build`・`run`・`test` にホストと違うターゲットを指定した実行（`build --target wasm32 -O0` など）は、これまでどおり、そのターゲットのソースの知識グラフを書く。`test --affected` は知識グラフを読むので、同じ扱いにするかは、その経路を確かめてから決める。
- `watch` の `discover` は、1 秒ごとの走査のたびに、各パッケージのマニフェストを読んで `[sources]` を解析する（「レビュー指摘への対応」の 8）。

### 更新した文書

`docs/language/01-overview-and-declarations.md`（節「ターゲット別のソース（`[sources]`）」を足し、`fmt <directory>` の段落に 1 文を足した）、`docs/language/06-numerics-recursion-abi.md`（`--target` を受けるコマンド）、`docs/language/07-diagnostics.md`（`E0002`・`E1011`・`W1010` の行）、`docs/architecture/01-overview-and-principles.md`（`src/target.rs`・`src/package.rs` の行）、`docs/architecture/02-build-cache-and-platform.md`（「Frontend cache」「Target と Platform」「パッケージ」の節）、`README.md`（パッケージ管理、`tsuzuri audit`、コマンド書式、`--target` の行）、`src/explain/codes/E1011.md`。`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_features/GUIDE.md`・`_perfs/README.md` と Tsuzuri-Reference は、トレインの締めくくりで更新する。

### トレインの統合で直したこと（2026-12-17）

レビューの後に修正された E28〜E30（E30 は `4efbd202`）の上に載せたときに、E28 の `Project::input_files`（出力が置き換えないファイルと、コマンドが置き換えるディレクトリが持ってはいけないファイル）が、ほかのターゲットのソース（`Project::inactive`）を含んでいないことが分かった。`input_files` は、このチケットより前に書かれたためである。含めないと、ほかのターゲットのソースの別名（ハードリンク）への `build -o` が拒否されなかった。ほかのターゲットのソースを持つようになった `doc -o` のディレクトリは置き換えられ、そのソースが消えた（macOS で、`[sources]` の `windows` に足した `docs` の中のソースが、2 回目の `doc` で消えることを確かめた）。`input_files` が `Project::inactive` のファイルも返すようにした。`src/driver.rs` の出力の保護と `doc` の出力、`src/kg/build.rs` の `protect`、`src/app_bundle.rs` の `.app` と dSYM の置き換えは、どれもこの関数を使う。知識グラフのディレクトリは、走査が印（`.tsuzuri-kg`）を見て入らないので（G27）、ソースを持つことがない。テストは `packages::outputs_leave_the_sources_of_other_targets_alone` で、`wasm` のディレクトリ（テストを動かすどのマシンでも、ほかのターゲットのもの）のソースへのハードリンクの `build -o`（Unix だけ）と、そのディレクトリを足した `doc -o` が `E2003` で止まり、ソースが残ることを確かめる。修正の前は、どちらの項目も失敗した。統合した後の `cargo clippy --workspace --all-targets -- -D warnings` は警告なし、`cargo nextest run --locked --test suite_tooling packages::` は 58 件とも通過した。

**トレインの統合のレビュー（2026-12-18）**: 統合したトレインの独立したレビューが、このチケットのコードに 3 件の不具合と、文書の不足 1 件を見つけた（トレインの release ビルドで再現した）。どれもこのコミットで直した。足したテストは、修正の前のコードで失敗することを確かめた。

1. **ほかのターゲットのソースしか持たないパッケージ（不具合）**: `[sources]` の `wasm = ["Web"]` に `Web/Api.tz` だけを持つパッケージ（macOS では `windows = ["Win"]` も同じ）で、`build --emit tzlib`、`publish`（`--git` と `--tzlib-url`）、その `.tzlib` の `check`・`audit`・`doc`・`api-diff`・`publish` が、`E2000`（`input directory has no .tz, .tt, or .tc sources`）で止まった。macOS のソースだけを持つパッケージは macOS で動くので、すべてのターゲットのソースを読むコマンドの結果が、ホストで変わっていた（不変条件 2、D4）。`load_without_entry_with`（`src/driver/project.rs`）が `Project::sources` だけを数えていたためで、`Project::inactive` も数えるようにした。`docgen::render_project` の `has_user` も同じにした（そうしないと、`doc` が std を文書にする経路に入る）。`root_directory()` は変えていない。テストは `packages::a_package_with_sources_for_other_targets_only_is_packed_on_every_machine`（`build --emit tzlib` の出力が `reference_tzlib` と同じ、`publish --tzlib-url` が内容のハッシュを示す、`.tzlib` の `check` と `audit` が通る、`doc` が std のページを書かない）。
2. **`watch` がほかのターゲットのソースを見ていなかった（不具合）**: `watch::observe` が `Project::sources` のファイルだけを記録したので、`watch build kit --emit tzlib`（と `watch check`）は、ほかのターゲットのソースを変えても実行し直さなかった。読み込みはそのファイルを毎回読み、`--emit tzlib` は収録する。`Project::inactive` のファイルも記録するようにした。テストは `watch::tests::a_source_of_another_target_is_watched`（ファイルが記録され、書き換えると `polls` が変化を報告する）。
3. **`.tzlib` の `[sources]` の項目を部分ごとに調べていなかった（不具合）**: `tzlib::check_files` は、項目全体を小文字にしたものだけを、アーカイブのパスと比べていた。ストアに置いたパッケージは部分ごとに調べる（`validate_sources_directories` の `stored`。`fetch::respelled_sources_directory` も同じ）ので、`macos = ["Mac/OS"]` とファイル `mac/Other.tz`、または `macos = ["Mac.tz"]` とルートのファイル `Mac.tz` を持つ手作りのアーカイブは、path 依存としては読み込めるのに、`fetch` がストアに置いた後は、どの `check` もストアのマニフェストの位置の `E1011` で失敗した。`check_files` は、項目の部分ごと（前から順の接頭辞ごと）に、アーカイブのパスを小文字にしたものと比べ、書き方が違う部分と、ファイルである部分を拒否する（`[sources] macos of Tsuzuri.toml lists 'Mac.tz', but 'Mac.tz' is a file; [sources] lists directories`）。`decode` と `encode` は、ストアが拒否するものを拒否する。テストは `tzlib::tests::sources_entries_are_checked_part_by_part`（両方の場合）。
4. **`api-diff` の節の説明の不足（文書）**: `api-diff` と `doc` は、このマシンのターゲットのソースと宣言だけを読む。`docs/language/01-overview-and-declarations.md` の E31 と E32 の節はそう書いていたが、「公開 API の差分（api-diff）」の節は、その結果を書いていなかった。ほかのターゲットの宣言やディレクトリだけの変更は報告されず、終了コードが 0 のままであることと、両方のコマンドの `--target` は後続のチケット E38（PW09）が扱うことを、その節に足した。

文書は、`docs/language/01-overview-and-declarations.md`（「公開 API の差分（api-diff）」の節、「すべてのターゲットのソースを対象にする処理」の `build --emit tzlib` の項目）と、`docs/architecture/02-build-cache-and-platform.md`（「watch（PB06）」の記録するファイル）を直した。

## レビュー指摘への対応（2026-12-17）

`c6343902` の独立したレビューの指摘 8 件に、次のとおり対応した。指摘 1〜4・6・7 は、レビューが dev ビルドで再現したものである。

1. **`fmt` が path 依存のパッケージのディレクトリに入る（不具合）**: 対応した。`driver::format_sources` は、マニフェストが path で名指す依存パッケージのディレクトリ（`input.join(path)`）を `collect_sources` の `package_roots` に渡す。依存でない下位のパッケージ（`Tsuzuri.toml` を持つだけのディレクトリ）は、読み込みと同じにこのパッケージの一部として扱う。テストは `tests/packages.mjs` の `fmt` の項目で、`multi` の中の `vendor/dep`（自分の `excludes` の中に構文エラーのファイル、未整形のファイル）を path 依存にして、`fmt --check`・`fmt`・各ターゲットの `check` が通り、`vendor/dep/Raw.tz` が書き換わらないことを確かめる。
2. **`publish --tzlib-url`・`--tzlib` が、ほかのターゲットのソースの構文エラーをマニフェストの位置に出す（不具合）**: 対応した。指摘 4 の関数を `publish` が両方の形の前に呼び、誤りを `Project::source_for` のファイルの位置に出す。このため、`fetch::publish_tzlib` に渡るプロジェクトでは、`tzlib::package` の誤りはマニフェストの誤りだけになる（`publish_tzlib` の文書に前提として書いた）。テストは `sources_follow_the_target_in_dependencies_of_every_kind` の構文エラーのループで、`publish --tzlib-url` と `publish --tzlib-url … --tzlib` の `E0002` がそのファイルを指すことを確かめる。
3. **git 依存の commit が `[sources]` のディレクトリを大文字・小文字だけ違う名前で持つと、そのディレクトリのソースが黙って消える（リスク）**: 対応した。`fetch::download` は、`[sources]` のディレクトリを commit が大文字・小文字だけ違う名前で持つとき（`respelled_sources_directory`。`validate_sources_directories` と同じく、パスの部分ごとに比べる）、`E1011`（`source_filename_case_mismatch`）で止める。メッセージは `[sources] <キー> of git dependency '<名前>' lists '<書いたパス>', but the directory in its commit is '<commit の名前>'; the package must write it exactly as it is, including case` である。テストは `sources_of_a_git_dependency_are_spelled_as_its_commit_has_them`（明示の `common`、明示の `common` とターゲットのキー、`excludes` の 3 通り）。
4. **`publish --git` が、ほかのターゲットのソースを構文解析しない（リスク）**: 対応した。`tzlib::package` の中の構文解析を `Project::parse_inactive_sources` に移し、`--emit tzlib`（`tzlib::package`）と `publish` の両方の形が同じ関数を使う。テストは、指摘 2 と同じループの `publish --git`。
5. **ほかのターゲットの `check` が `target/tz/kg` を書き換える（リスク）**: 対応した（委任で決定: 知識グラフはホストのターゲットのソースを表す）。`cli` は、`Project::cache_target` が `Some` で、ターゲットがホストと違う `check` では、知識グラフの設定を外す。`--kg`（`TSUZURI_KG=1`）を付けたときは書く。`build`・`run`・`test` は変えていない（「残した課題」）。テストは `checks_for_another_target_keep_the_knowledge_graph_of_this_machine`。文書は、`docs/language/01-overview-and-declarations.md` の `check --target` の段落と、`docs/architecture/02-build-cache-and-platform.md` の「キャッシュ」の項目に書いた。
6. **`audit --target` の未知のターゲットが、使い方の文だけを出す（軽微）**: 対応した。`parse_audit_arguments` は `Result<AuditArguments, Diagnostic>` を返し、未知のターゲットは `check` と同じ `E2000`（`unknown_target`。`unknown target '…'; use native, …`）になる。ほかの誤りはこれまでどおり使い方の文（`audit_usage`）で、終了コードはどちらも 2 である。テストは `src/main.rs` の `parses_audit_arguments`。既存の期待値は、テストの中の `parse` に `.ok()` を足して、そのままにした。
7. **ハッシュが 3 つの形で一致するという文（文書）**: 対応した。`docs/language/01-overview-and-declarations.md` の文を、ソースの改行が LF のときに限った。CRLF のソースを持つパッケージは `.tzlib` にすると別のハッシュになり、照合はそれぞれの形の中で行われることを書き足した。
8. **`watch` の `discover` が走査のたびにマニフェストを読む（性能、任意）**: 変えていない。読み込みが読んだマニフェストを使うには、`Observation` にルートごとの `[sources]` を持たせ、最初の観測と、読み込みに失敗した後の観測ではファイルを読む経路も残す必要があり、数行では済まない。1 秒ごとの走査は、もともとすべてのパッケージのすべてのディレクトリを一覧するので、ルートごとにマニフェストを 1 つ読む費用は、それに比べて小さい。

レビューの判断どおり変えなかった点: Windows で使えないディレクトリ名（`"docs."`・`"CON"` など）を解析の時点で受け付けること、非アクティブなソースの `extern` に常に `W1010` を出すこと（D10、「仕様」3 の 5）。レビューの 2 つの注記（ほかのターゲットのディレクトリでも読めないソースはどのコマンドも失敗させること、`[sources]` では区別できないターゲットも別のキャッシュになること）は、D8 と D6 に書き足した。

### Copilot のレビュー（PR #339、2026-12-18）

トレインの PR #339 への Copilot のレビューの 1 回目が、このコミットのコードに 4 件を指摘した。4 件とも直した。足したテストは、直す前のコードで失敗することを確かめた。

| 指摘 | 対応 | テスト |
| --- | --- | --- |
| 1. `[sources]` の検査は、項目ごとに前のすべての項目と、小文字にした文字列を作って比べていた。1 MiB のマニフェストに入る 50,000 件の `excludes` では、約 12.5 億回の比較になった（ダウンロードしたパッケージのマニフェストでも同じ） | 項目を、大文字・小文字を区別しないパスの索引に入れ、同じパス・上のディレクトリ・下のディレクトリにある前の項目だけと比べる。上限は足していない。メッセージと、その優先順位（書いた順で最初の項目）は変えていない | `package::tests::sources_entries_meet_only_related_entries`（20,000 件の項目で、比べる項目は 1 件。関係する前の項目が複数あるときは、最初の項目をメッセージが名指す）。直す前は 200,030,001 件と比べた |
| 2. `fmt` は、`dep = { path = "vendor/../vendor/dep" }` の依存パッケージのディレクトリを、書いた path のまま走査のパスと比べたので、依存のファイルを整形した。依存自身の `[sources]` が除くファイルでは失敗した | 依存の path を、依存の走査（`dependency_directory`）と同じに部分ごとに解決する（`.` を飛ばし、`..` で 1 つ上がる） | `packages::fmt_leaves_a_path_dependency_with_a_parent_part_alone`。直す前は、依存の `docs/Broken.tz` の構文エラーで止まった |
| 3. git の依存の検査は、commit のディレクトリの名前だけを集めていたので、`[sources]` の `Windows` の場所にファイルかシンボリックリンクを持つ commit が通った。同じパッケージのディレクトリは拒否される | `fetch::sources_directory_error` が、項目の部分ごとに、commit の項目の種類（ディレクトリ、ファイル、シンボリックリンク）を、ソースを絞り込む前に調べる。メッセージは、パッケージのディレクトリの検査と同じ（`which is not a directory; [sources] lists directories`、`which is or passes through a symbolic link; module discovery does not follow symbolic links`）。大文字・小文字だけ違う名前のファイルは `but the entry in its commit is '…'` とする。`excludes` のシンボリックリンクと、commit にないディレクトリは、これまでどおり受け付ける | `packages::sources_of_a_git_dependency_are_directories_of_its_commit`（ローカルの git リポジトリ） |
| 4. `FrontendCache::finish` は、この解析が使った entry だけをパックに残したので、macOS・Windows・macOS の順の検査は、3 回目に macOS のソースを構文解析し直し、ターゲットの間で共有するパックを書き換えた | 解析の前に、ほかのターゲットのソース（`Project::inactive`）の entry を、前のパックにあれば、読まずに新しいパックに残す（`FrontendCache::retain`） | `tests/frontend_cache.mjs` の 14（3 回目の検査は、パックとマニフェストを書き換えない）。直す前は、3 回目がパックを書き換えた |

文書は、`docs/language/01-overview-and-declarations.md`（git の依存の `[sources]` の検査、`fmt` の path 依存）と、`docs/architecture/02-build-cache-and-platform.md`（「Frontend cache（G17）」のパックの共有、`[sources]` の検査）を直した。

**2 回目**: このコミットのコードに 2 件の指摘があった。2 件とも直した。足したテストは、直す前のコードで失敗することを確かめた。

| 指摘 | 対応 | テスト |
| --- | --- | --- |
| 5. `validate_sources_directories` は、項目の部分ごとに親のディレクトリの一覧を読み直したので、ルートに 4,096 件のソースがあるパッケージの、50,000 件のない `excludes` は、読み込みのたびに 2 億回を超える名前の比較になった | 項目が通るディレクトリは、検査の中で 1 回だけ一覧を読み、名前の集合と、小文字にした名前の索引（一覧の順で最後の名前）を作る。メッセージとその優先順位は変えていない | `driver::project::tests::sources_directories_are_listed_once_each`（2,000 件のない `excludes` と 2 件の項目で、一覧を読むのは 2 回。大文字・小文字の違い、ないディレクトリ、ファイルのメッセージも確かめる）。直す前は 2,003 回読んだ |
| 6. 統合で直した D1 の後、`wasm = ["Web"]` のソースだけのパッケージは読み込めるようになったが、`test pkg --doc --list` は std の例を示し、`--list` がないと実行した。`doctest::checked_sources` と `doctest::run` が、このターゲットのソースだけを見て std と判定したため | 2 つの判定（`doctest::std_project`）が、ほかのターゲットの利用者のソース（`Project::inactive`）も数える（`docgen` と同じ） | `packages::a_package_with_sources_for_other_targets_only_has_no_doc_examples_here`（例が 1 件もない）。直す前は std の例を 632 件示した |

2 回目の文書は、`docs/language/01-overview-and-declarations.md`（ほかのターゲットのソースだけのパッケージの `test --doc`）と、`docs/architecture/02-build-cache-and-platform.md`（`validate_sources_directories` の一覧）を直した。

**3 回目**: このコミットのコードに 3 件の指摘があった。3 件とも直した。足したテストは、直す前のコードで失敗することを確かめた。

| 指摘 | 対応 | テスト |
| --- | --- | --- |
| 7. `excludes = ["Docs.tz"]` で `Docs.tz` がディレクトリへのシンボリックリンクのとき、`validate_sources_directories` は除外を受け付けるが、走査が名前の `.tz` でソースとみなし、`symlink_not_followed` で止まった | `collect_sources` が、シンボリックリンクを名前の拡張子で調べる前に、`excludes` に書いたパス（`SourcesSettings::excluded`）を飛ばす | `packages::an_excluded_link_with_the_name_of_a_source_is_left_out`（Unix。`check` と `fmt --check` が通る）。直す前は `symlink_not_followed` だった |
| 8. `sources_directory_error` の大文字・小文字を区別しない照合は、commit にない項目の部分ごとに、tree のすべてのパスを調べた。50,000 件のない `excludes` と 100,000 件のファイルでは、`fetch` が 50 億回を超える比較をした | ディレクトリとファイルの名前の索引（小文字にした名前ごとに、ソートした順で最初の名前）を、最初に要るときに 1 回だけ作って引く。メッセージが示す名前は変わらない | `fetch::tests::sources_check_of_a_commit_reads_the_names_once`（2,000 件のない `excludes` と 3,002 件のファイルで、索引のために読む名前は 3,006 件以下。示す名前は、ソートした順で最初の `MACOS`）。直す前は 6,012,000 件を読んだ |
| 9. `excludes` に書いた `Docs.tz` という git のシンボリックリンクは、`sources_directory_error` が受け付けるのに、`includes_all_targets_path` がルートのパスとして選び、`parse_tree` が通常のファイルでないとして拒否した | ソースを選ぶ述語が、`excludes` に書いたパスそのもの（`SourcesSettings::excluded`）も除く | `packages::sources_of_a_git_dependency_are_directories_of_its_commit` に足した `excludes = ["Docs.tz"]` の項目（ローカルの git リポジトリ）。直す前は `E2007` で止まった |

3 回目の文書は、`docs/architecture/02-build-cache-and-platform.md`（「ターゲット別のソース」の読み込みと、git の依存の検査。1 回目に名前を変えた `fetch::sources_directory_error` も、ここで文書に反映した）を直した。4 回目のレビューは求めず、CI の前に直した。
