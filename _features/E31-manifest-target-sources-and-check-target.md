# E31: マニフェストのターゲット別ソース選択 `[sources]` と `check` / `audit` のターゲット対応

| 項目 | 内容 |
| --- | --- |
| ID | E31 |
| 優先度 | P2（単一パッケージ・単一 `.tzlib` 内で `MacOS/`・`Windows/`・`Linux/` 等の大規模 OS バックエンドディレクトリを `common = ["*"]` からの自動除外で共存させ、開発機上から別 OS ターゲットの静的検査を実行できるようにする） |
| 規模 | M |
| 依存 | [PW04](../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md), [E04](_completed/E04-packages.md), [E15](_completed/E15-trust-boundary-and-capabilities.md), [G15](_completed/G15-platform-targets.md), ([E28](_completed/E28-tzlib-portable-package-archive.md)), ([E30](_completed/E30-package-series-isolation-and-scoped-deps.md)) |
| 後続 | [E32](E32-cfg-conditional-compilation-attribute.md), [PW05](../_perfs/PW05-wave5-package-distribution-and-target-conditional-sources.md) |
| 関連 | [E28](_completed/E28-tzlib-portable-package-archive.md), [G17](_completed/G17-incremental-compilation.md), [PB20](../_perfs/_completed/PB20-dependency-package-analysis-and-object-cache.md) |
| 親 | [PW05](../_perfs/PW05-wave5-package-distribution-and-target-conditional-sources.md) |
| 状態 | todo |
| 起票 | 2026-12-16（HEAD `877dc284`）。2026-12-17 に「ドキュメント」「決定事項」「受け入れ条件」「落とし穴」「対象外」の節を追加 |
| 承認 | 確定（[GUIDE D-74](GUIDE.md#d-74-ターゲット別ソース選択と条件付きコンパイル属性e31e32)） |
| 手本にする既存実装 | マニフェスト解析・相対パス検証: `src/package.rs` の `parse_manifest`・`relative_path`・`content_sha256`。モジュール探索とパッケージグラフ走査: `src/driver/project.rs` の `collect_sources`・`load_packages`・`audit`。ターゲット表現: `crates/tsuzuri-diagnostics/src/target.rs` の `Target`・`Platform`・`Os`。解析キャッシュ: `src/frontend_cache.rs`・`src/package_summary.rs`・`src/resident.rs` |
| 主な影響ファイル | `crates/tsuzuri-diagnostics/src/target.rs`, `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`, `src/package.rs`, `src/fetch.rs`, `src/driver.rs`, `src/driver/project.rs`, `src/frontend_cache.rs`, `src/package_summary.rs`, `src/resident.rs`, `src/main.rs`, `tests/packages.rs`, `tests/packages.mjs`, `docs/language/01-overview-and-declarations.md`, `docs/language/07-diagnostics.md`, `docs/architecture/02-build-cache-and-platform.md`, `docs/language.md`, `docs/architecture.md`, `README.md`, `_features/README.md`, `_features/GUIDE.md` |

## 実装者向け早見

- **Wave 5 の子チケット**: Wave 5（親 [PW05](../_perfs/PW05-wave5-package-distribution-and-target-conditional-sources.md)）が子チケットとして引き受ける（2026-12-17）。着手は [PW04](../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md) の完了の後で、Wave 5 のトレインの 4 番目のコミットにする（`E28` → `E29` → `E30` → `E31` → `E32`）。`docs/language.md`・`docs/architecture.md` の再合成と、`_features/README.md`・`_features/GUIDE.md` の更新は、`PW05` の締めくくりのコミットにまとめる。`E28`〜`E30` の後に実装するので、着手条件の「`E28` が先にマージされている場合」に当たる。`E29`・`E30` と組み合わせたときの確認は、`PW05` の「コミット順から決まる追加の確認」にある。
- **ゴール**:
  1. `Tsuzuri.toml` に `[sources]` セクション（受付キー: `common`・`excludes`・`macos`・`windows`・`linux`・`unix`・`wasm`）を追加し、`common = ["*"]`（または `common` 省略）の指定時に他ターゲットキーで登録されたディレクトリと `excludes` 指定ディレクトリを共通ソース収集から自動除外して、ビルド対象の単一ターゲットに合致するディレクトリのみを収集できるようにする。
  2. `excludes` に指定されたフォルダ（内部ドキュメント・サンプル・ベンチマーク・ツール等）は、ディレクトリ走査自体をスキップしてビルド・検査・`fmt`・`audit`・`package::content_sha256`・`--emit tzlib`・Git 依存取得のすべてから一貫して除外する（アーカイブ展開後などフォルダが存在しない環境でもエラーにしない）。
  3. ルートパッケージだけでなく依存パッケージ（`path`・`git`・レジストリ・[E28](_completed/E28-tzlib-portable-package-archive.md) の `.tzlib`）にも同一ターゲット条件および `excludes` 規則で `[sources]` を適用する。
  4. `tsuzuri check` および `tsuzuri audit` に `--target <native|wasm32|wasm64|TRIPLE>` を追加し、開発機と異なる OS 向けの静的検査を可能にする。
  5. `tsuzuri fmt`・`package::content_sha256`・`--emit tzlib`・`tsuzuri audit` では、ターゲット別の絞り込みは行わず全ターゲットの和集合（`common` ∪ 全ターゲットキー − `excludes`）を対象として構文検証・収録・`extern` 監査を行う。
- **既存プロジェクトの不変性**: `[sources]` を持たず `--target` も指定しない既存プロジェクトでは、収集ファイル順序と生成 LLVM IR を **1 byte も変えない**。構文パック `TZFRONT` はターゲットに依存させない。プロジェクトマニフェストと `TZDEPS` はキーにターゲットが加わるが、既定のターゲットでの 2 回目以降の実行は、従来どおりキャッシュを使う（「仕様」3 の 2、D5）。

## 目的

UI フレームワークや OS 連携ライブラリ（例: `akari`）では、`MacOS/`（AppKit・Metal・Objective-C `extern class`）、`Windows/`（Win32・Direct3D 11・COM `extern interface`）、`Linux/`（Wayland・Vulkan）のように数千行規模の OS 固有バックエンドがディレクトリ単位で分かれる。現行の `collect_sources` はパッケージ配下の全 `.tz` ファイルを無条件に収集するため、単一パッケージ内に複数 OS のバックエンドを同居させると非対応 OS 側の宣言（データシンボル `E1008`、`MainThread` や `Com.create` の `PlatformUnsupportedApi`、同名モジュールの `DuplicateModule`）でビルドが失敗する。また、`docs/`・`examples/`・`benchmarks/`・内部ツール置き場などのパッケージに含めたくないフォルダに `.tz` サンプルやシンボリックリンク・多数のサブディレクトリが置かれていると、ビルド・`.tzlib` 収録・ディレクトリ上限検査（`E1017`）やシンボリックリンク不追従検査（`E1011`）へ意図せず巻き込まれる。さらに、`common` に共通ディレクトリを毎回手作業で列挙する方式では、開発規模の拡大に伴って設定の保守コストが増大する。

本チケットでは、[GUIDE D-74](GUIDE.md#d-74-ターゲット別ソース選択と条件付きコンパイル属性e31e32) の第 1 段階として `common = ["*"]` とターゲット別ディレクトリ自動除外・`excludes` 除外フォルダ指定を備えた `[sources]` セクション、および `check` / `audit` の `--target` 対応を実装する。小粒度の宣言切替を担う `@cfg(...)` 属性は後続の [E32](E32-cfg-conditional-compilation-attribute.md) で追加する。

## 着手条件と停止条件

### 着手条件

- [E04](_completed/E04-packages.md)・[E15](_completed/E15-trust-boundary-and-capabilities.md)・[G15](_completed/G15-platform-targets.md) が完了していること（`_features/_completed/` で確認済み）。
- [E28](_completed/E28-tzlib-portable-package-archive.md) が先にマージされている場合は、`src/tzlib.rs` のアーカイブ生成・展開経路にも本チケットの規則を適用する（未マージの場合は `package::content_sha256` と `Project` ロード層で先に契約を固定し、E28 側がそのまま呼べる形にする）。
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
5. **集合選択と依存パッケージへの適用**:
   - ルートパッケージおよび全依存パッケージ（`path`・`git`・レジストリ・`.tzlib`）のそれぞれで、`excludes` 集合 $E$・全ターゲット登録ディレクトリ和集合 $R$・単一 `TargetProfile` で有効なターゲット登録ディレクトリ和集合 $A \subseteq R$ に基づき、以下の 2 モードでソース集合を決定する：
     - **選択ターゲットモード `Selected(profile)`**（`build`（`tzlib` 以外）・`check`・`test`・`run`・`bench`・`doc`・`api-diff`・`lsp`・`kg`・`audit` のアクティブ解析）:
       - `common` がワイルドカード（省略または `["*"]`）のとき: ルート直下のソースファイル ＋ $E \cup (R \setminus A)$ を除く全サブディレクトリ配下のソース集合。
       - `common` が明示リスト $C$ のとき: ルート直下のソースファイル ＋ ディレクトリ集合 $C \cup A$ 配下のソース集合（未登録ディレクトリおよび $E$ は走査しない）。
     - **全ターゲットモード `AllTargets`**（`fmt`・`package::content_sha256`・`--emit tzlib`・Git 依存取得・`audit` の全ソース走査）:
       - `common` がワイルドカード（省略または `["*"]`）のとき: ルート直下のソースファイル ＋ $E$ を除く全サブディレクトリ配下のソース集合。
       - `common` が明示リスト $C$ のとき: ルート直下のソースファイル ＋ ディレクトリ集合 $C \cup R$ 配下のソース集合（未登録ディレクトリおよび $E$ は走査しない）。
       - いずれの場合も `AllTargets` はすべての `TargetProfile` に対する `Selected(profile)` の和集合と一致する。

### 3. CLI・キャッシュ・`.tzlib`・Git 依存・監査の動作仕様

1. **`tsuzuri check` / `tsuzuri audit` の `--target` 対応**:
   - `tsuzuri check [<input>] [--target <target>] [--json] [--deny-warnings] ...` を受理し、指定された `--target`（未指定時はホストネイティブ）から求めた `TargetProfile` でルートおよび全依存パッケージの `[sources]` を評価して型検査する。
   - `tsuzuri audit [<path>] [--target <target>] [--json] [--deny-warnings]` も同様に `--target` を受理する。
2. **キャッシュキーと常駐サーバーの分離**:
   - `src/frontend_cache.rs` の構文パック（`TZFRONT`）はファイル単位のまま全ターゲットで共有し、プロジェクトマニフェスト `m-<project key>.json`・`src/package_summary.rs`（`TZDEPS`）・`src/resident.rs` のプロジェクト識別キーに `TargetProfile::cache_key()` を含める（既定ターゲット単体で使う場合のヒット率は従来どおり維持する）。
3. **`tsuzuri fmt`（`--check` 含む）**:
   - `[sources]` のディレクトリ検証を実行したうえで、`AllTargets` モードで収集した**全ターゲットのソース**（`excludes` および明示 `common` 外を除く）を一括でパース・整形する。
4. **`package::content_sha256`・`--emit tzlib`・Git 依存取得（`src/fetch.rs`）**:
   - すべて `AllTargets` モードで収集したソース（`excludes` および明示 `common` 外を除く全ターゲットのソース）をハッシュ計算・収録対象にする。
   - `src/fetch.rs` の `download` / `parse_tree` はリポジトリルートの `Tsuzuri.toml` を先に読み出して `[sources]` を解析し、`AllTargets` に含まれないパス（`excludes` 配下、および明示 `common` 指定時の `C ∪ R` 外）をストア書き込みと `content_sha256` 計算の前に除外する。これにより、ローカル作業木（`package_sha256`）・`tsuzuri publish`・Git 依存取得・`--emit tzlib` のすべてで SHA-256 が完全に一致する（`[sources]` を持たない既存パッケージでは動作不変）。
   - [E28](_completed/E28-tzlib-portable-package-archive.md) の `--emit tzlib` 実行時は、ホストターゲットの `analyze_all` に加え、`AllTargets` に含まれる非アクティブ `[sources]` ディレクトリ内の全ソースに対しても `parser::parse_with_source` を通して構文エラーが 0 件であることを確認する（`excludes` 配下のファイルはアーカイブに含めず、構文検査も対象外とする）。また `.tzlib` デコード時（`tzlib::decode`）は `Tsuzuri.toml` の `[sources]` に反して `AllTargets` 外（`excludes` 配下等）のパスが混入しているアーカイブを `E2007`（`tzlib_invalid`）で拒否する。
5. **`tsuzuri audit` の全ターゲット `extern` 監査**:
   - 選択された `TargetProfile` に対する型付き `capabilities::analyze` に加え、`AllTargets` に含まれる非アクティブ `[sources]` ディレクトリ内の全ソースファイルをパースして `extern`（`extern def`・`extern view`・`extern class`・`extern interface`）と `@trusted` 属性を走査し、未許可 `ffi` 権限の使用（`E1036`）・未信頼 `extern` 警告（`W1010`）・`Report` の `extern` 一覧へ重複なく統合する（別 OS ディレクトリに同名モジュールがあっても `DuplicateModule` を起こさない。`excludes` 配下はパッケージ構成ソースではないため監査対象外）。

### 他チケットへの提供インターフェース

- `tsuzuri_diagnostics::target::TargetProfile`（`from_target`, `os`, `arch`, `family`, `matches_source_key`, `cache_key`）および `Project` の非アクティブ AST `extern` 監査補助関数を公開し、[E32](E32-cfg-conditional-compilation-attribute.md) の `@cfg` 述語評価と監査統合がそのまま再利用する。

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

## ドキュメント

- `docs/language/01-overview-and-declarations.md`（`Tsuzuri.toml` の `[sources]`、`check`・`audit` の `--target`）、`docs/language/07-diagnostics.md`（診断 kind `invalid_sources_entry`・`duplicate_sources_entry`・`nested_sources_directory`）、`docs/architecture/02-build-cache-and-platform.md`（`TargetProfile`、ソース収集の `Selected(profile)` と `AllTargets`、ターゲット別のキャッシュキー）を更新し、`node scripts/gen-docs.mjs` で `docs/language.md`・`docs/architecture.md` を再生成する。
- `README.md` の「パッケージ管理 (`Tsuzuri.toml`)」と CLI の概要（`check`・`audit` の `--target`）を更新し、`node scripts/check-cli-docs.mjs` を通す。
- `Tsuzuri-Reference` を同期する。対象は、`docs/modules/packages.md`（`[sources]`）、`docs/compiler/cli.md`・`docs/compiler/options.md`（`check`・`audit` の `--target`）、`docs/compiler/platforms.md`（開発機と違う OS 向けの検査）、`docs/compiler/directives.md`（「`Tsuzuri.toml` によるプロジェクト設定」）、`docs/compiler/diagnostics.md`（診断 kind）である。ほかに記述が要るページがないかを、`[sources]`・`--target`・診断 kind の名前で全ページを検索して確かめる。

## 決定事項

- **D1（確定：[GUIDE D-74](GUIDE.md#d-74-ターゲット別ソース選択と条件付きコンパイル属性e31e32)）**: ディレクトリ単位の分離と除外は `Tsuzuri.toml` の `[sources]` が担い、宣言単位の切り替えは [E32](E32-cfg-conditional-compilation-attribute.md) の `@cfg(...)` が担う。C/C++ 風のテキストプリプロセッサ（`#ifdef`）と汎用の glob は導入しない。
- **D2（確定：GUIDE D-74）**: 受付キーは 7 種に固定し、`common` の省略と `common = ["*"]` を同じ意味にする。共通ディレクトリを毎回列挙する保守を無くすため。
- **D3（確定：GUIDE D-74。`excludes` は 2026-12-17 に追記）**: 明示の `common` とターゲット 5 キーのディレクトリは、ターゲットが有効かどうかにかかわらず、実在・通常ディレクトリ・大文字小文字の一致を検査する。`excludes` だけは不在を許す。`--emit tzlib` と Git 依存のストアの展開後は、`excludes` のフォルダが存在しないため。
- **D4（確定：GUIDE D-74）**: ソースの集合は `Selected(profile)` と `AllTargets` の 2 つのモードで決める。`fmt`・`package::content_sha256`・`--emit tzlib`・Git 依存の取得・`audit` の全ソースの走査は `AllTargets` を使う。`content_sha256` をホスト OS と `--target` に依存させないため。
- **D5（2026-12-17、利用者の承認）**: 「実装者向け早見」の「構文キャッシュ・縮小解析キャッシュを 1 byte も変えない」を、「構文パック `TZFRONT` はターゲットに依存させず、プロジェクトマニフェストと `TZDEPS` のキーにターゲットを加える」に改めた。「仕様」3 の 2 と文言が食い違っていたためである。構文パックと `TZDEPS` のキーはコンパイラの identity（実行ファイルのハッシュと `FRONTEND_FORMAT`）を含むので、このチケットを実装したコンパイラは、前のコンパイラが書いたキャッシュをもともと使わない。キャッシュのファイルが変わらないことは確かめられず、保つのは既定のターゲットでのキャッシュの使われ方である。

## 受け入れ条件

- [ ] `Tsuzuri.toml` の `[sources]`（`common`・`excludes`・`macos`・`windows`・`linux`・`unix`・`wasm`）を解析し、`common = ["*"]`（または `common` の省略）で、ほかのターゲットキーのディレクトリと `excludes` のディレクトリを共通ソースから除く。ビルド対象のターゲットに合うディレクトリだけを収集する。
- [ ] 依存パッケージ（`path`・`git`・レジストリ・`.tzlib`）の `[sources]` も、利用側のパッケージと同じターゲットで評価する。
- [ ] `tsuzuri check` と `tsuzuri audit` が `--target <native|wasm32|wasm64|TRIPLE>` を受け付け、開発機と違う OS のディレクトリを検査する。`--target` を変えた実行の間で、キャッシュを取り違えない。
- [ ] `tsuzuri fmt`・`package::content_sha256`・`--emit tzlib`・Git 依存の取得・`tsuzuri audit` の `extern` の走査が `AllTargets` を対象にする。ローカルディレクトリ・Git 依存の取得・`.tzlib` で `content_sha256` が一致する。
- [ ] `excludes` のフォルダは、存在しなくてもエラーにならず、存在する場合は走査されない。
- [ ] 「仕様」2 の構文とディレクトリの誤り（未知キー、`"*"` の混在、glob 文字、重複、親子ネスト、不在、通常ファイル、シンボリックリンク、大文字小文字の不一致）を、指定の診断（`E0002`／`E1011`）で拒否する。
- [ ] `[sources]` を持たず `--target` も指定しない既存プロジェクトで、収集するファイルの順序と生成 LLVM IR が 1 byte も変わらない。既存のテストの期待値の変更は、「既存テストへの影響」の 1 か所だけである。
- [ ] 構文パック `TZFRONT` がターゲットに依存しない。既定のターゲットだけを使うプロジェクトで、2 回目以降の実行がプロジェクトマニフェストと `TZDEPS` のキャッシュを使う。
- [ ] 「テスト計画」の項目をすべてテストにして、通過している。
- [ ] 「ドキュメント」の文書と `Tsuzuri-Reference` を更新している。`node scripts/check-pr-ready.mjs`、対象の Rust テスト、`node tests/packages.mjs` が通過している。

## 落とし穴

- macOS と Windows の既定のファイルシステムは大文字と小文字を区別しないので、ディスク上の `MacOS` に対する `"macOS"` の存在確認は成功する。大文字小文字の一致は、親ディレクトリの `fs::read_dir` のエントリ名と比べて判定する（「仕様」2 の 4）。Linux でだけ結果が変わるテストにしない。
- `excludes` に一致したディレクトリは、配下に入る前にスキップする。先に再帰走査してから除くと、配下のシンボリックリンク（`E1011`）とディレクトリ数・深さの上限（`E1017`）に当たる。
- ターゲットを含めるキーは、プロジェクトマニフェスト `m-<project key>.json`・`TZDEPS`・常駐サーバーのプロジェクト識別キーである。構文パック `TZFRONT` には含めない（含めると、ターゲットごとにパックが分かれる）。
- キーにターゲットを足した結果、既定のターゲットでも毎回キャッシュを作り直す実装にしない。`[sources]` も `--target` も使わないプロジェクトで、2 回目の `check` がキャッシュを使うことをテストで確かめる。
- `src/fetch.rs` の `download`・`parse_tree` は、ストアへの書き込みと `content_sha256` の計算の前に、`AllTargets` に含まれないパスを除く。書き込んだ後に除くと、ローカルの作業木のハッシュと一致しない。
- `audit` は、非アクティブなディレクトリのソースを型検査に渡さず、パースした AST から `extern` と `@trusted` を読む。型検査に渡すと、別の OS のディレクトリにある同名のモジュールが `DuplicateModule` になる。

## 対象外

- トップレベル宣言の単位での切り替え（`@cfg(...)`）。[E32](E32-cfg-conditional-compilation-attribute.md) で実装する。
- 汎用の glob パターン（`*`・`?`・`[`）と、ファイル単位の指定。`[sources]` はディレクトリ単位だけを扱う。
- 7 種のほかの受付キーの追加。
- C/C++ 風のテキストプリプロセッサ（`#ifdef`）。
