# E28: 単一ファイルライブラリパッケージ `.tzlib`（Thin 正規化ソースアーカイブの出力・検証・ローカル参照・CLI 対応）

| 項目 | 内容 |
| --- | --- |
| ID | E28 |
| 優先度 | P2（ソースパッケージ方式の全機能を 100% 維持したまま、Git リポジトリなしでも単一ファイル `.tzlib` としてライブラリを検証・配布・ベンダリング可能にする） |
| 規模 | M |
| 依存 | [PW04](../../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md), [E04](E04-packages.md), [E10](E10-package-registry.md), [E15](E15-trust-boundary-and-capabilities.md) |
| 後続 | [E29](E29-tzlib-distribution-registry-and-mvs.md), [E30](E30-package-series-isolation-and-scoped-deps.md), [PW05](../../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md) |
| 関連 | [E31](E31-manifest-target-sources-and-check-target.md), [G17](G17-incremental-compilation.md), [G19](G19-editions-compatibility.md) |
| 親 | [PW05](../../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md) |
| 状態 | done（2026-12-17。記録は「実装と検証（2026-12-17）」） |
| 起票 | 2026-12-16（HEAD `df74416d`） |
| 承認 | 確定（[GUIDE D-73](../GUIDE.md#d-73-単一ファイルライブラリパッケージ-tzlib-とパッケージ系列別アイソレーションe28e30)：案A「正規化ソースアーカイブ型 Thin `.tzlib`」を採用） |
| 手本にする既存実装 | 内容ハッシュ計算: `src/package.rs` の `content_sha256`。バイナリヘッダー・LEB/固定幅読み書き・末尾 SHA-256 検証: `src/frontend_cache.rs` の `PACK_MAGIC`・`Sha256` と `src/package_summary.rs` の `HEADER_BYTES`・`CHECKSUM_BYTES`。安全なパッケージストア配置: `src/fetch.rs` の `download`・一時ディレクトリからの原子的 `rename`。`Main.tz` 不要のパッケージ解析: `src/driver/project.rs` の `load_for_tests_with_parallelism`・`load_for_docs_with_parallelism`・`load_for_api_with_parallelism` |
| 主な影響ファイル | `src/tzlib.rs`（新規）, `src/lib.rs`, `src/package.rs`, `src/driver.rs`, `src/driver/project.rs`, `src/main.rs`, `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`, `tests/packages.rs`, `tests/packages.mjs`, `docs/language/01-overview-and-declarations.md`, `docs/language/07-diagnostics.md`, `docs/architecture/02-build-cache-and-platform.md`, `docs/language.md`, `docs/architecture.md`, `README.md`, `_features/README.md`, `_features/GUIDE.md` |

## 実装者向け早見

- **Wave 5 の子チケット**: Wave 5（親 [PW05](../../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md)）が子チケットとして引き受ける（2026-12-17）。着手は [PW04](../../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md) の完了の後で、Wave 5 のトレインの 1 番目のコミットにする（`E28` → `E29` → `E30` → `E31` → `E32`）。`docs/language.md`・`docs/architecture.md` の再合成と、`_features/README.md`・`_features/GUIDE.md` の更新は、`PW05` の締めくくりのコミットにまとめる。
- **ゴール**: パッケージを検証済みの単一ファイル `.tzlib`（Thin 正規化ソースアーカイブ）として出力（`tsuzuri build <input> --emit tzlib -o <name>.tzlib`）でき、`Tsuzuri.toml` の `[dependencies]` でローカル `.tzlib` ファイル（`foo = { path = "vendor/foo-1.0.0.tzlib" }`）を参照できるほか、`tsuzuri check`・`api-diff`・`doc`・`audit` が単体 `.tzlib` ファイルを直接入力に取れるようにする。
- **最重要の不変条件（Thin パッケージ原則）**: `.tzlib` には**ルートパッケージ自身の `Tsuzuri.toml` と正規化済み `.tz` / `.tt` / `.tc` ソースのみ**を格納し、依存パッケージの実体は一切同梱しない（依存関係は `Tsuzuri.toml` の `[dependencies]` メタデータとしてのみ保持する）。これにより後続の [E29](E29-tzlib-distribution-registry-and-mvs.md)（MVS 統合）と [E30](E30-package-series-isolation-and-scoped-deps.md)（系列別アイソレーション）で重複定義なしに解決できる。
- **外部クレート追加ゼロ**: `std` と既存の `crate::cache::Sha256` のみで実装する（圧縮クレート・`tar`・`zip` 等は追加しない）。

## 目的

Tsuzuri 向けのライブラリは、ジェネリクス（`'a`）や型クラス（`.tt`）の静的単相化、コンピュテーション式（`.tc`）の構文展開、所有権・借用検査、効果推論、および `[capabilities]` 権限検査をプログラム全体で実行するため、C ABI 共有ライブラリ（`--emit shared`）では表現力が制限される。一方、ディレクトリや Git リポジトリ単位でしかパッケージを受け渡しできない現状では、GitHub Releases アセットとしての単一ファイル配布、オフライン環境への持ち込み、社内アーティファクト置き場や `vendor/` ディレクトリへの単一ファイルベンダリングが行いにくい。

本チケットでは、[GUIDE D-73](../GUIDE.md#d-73-単一ファイルライブラリパッケージ-tzlib-とパッケージ系列別アイソレーションe28e30) の第 1 段階として **「案A：正規化ソースアーカイブ型 Thin `.tzlib`」** を導入する。コンパイラのバージョンアップに対して前方互換性を保ち、全 5 ネイティブホスト＋`wasm32`/`wasm64`・全アロケータ・LTO・デバッグ情報・LSP ホバー/定義移動・`///` ドキュメントと **100% 同一の機能** を単一 `.tzlib` ファイルで提供する。

## 着手条件と停止条件

### 着手条件

- [E04](E04-packages.md)・[E10](E10-package-registry.md)・[E15](E15-trust-boundary-and-capabilities.md) が完了していること（`_features/_completed/` で確認済み）。
- GUIDE-LITE §3 の基準コマンドが通り、手順 1 のベースライン通過件数を控えていること。

### 停止条件

- 外部クレート（圧縮・アーカイブ用クレート等）や `unsafe` を追加したくなった場合。
- `.tzlib` を使わない既存のビルド・検査の生成 IR・診断出力・キャッシュ形式が変わる場合。
- 既存の `tests/packages.rs`・`tests/packages.mjs`・`tests/modules.rs` の期待値を書き換える必要が生じた場合。

## 現状

- `tsuzuri build --emit` が受け付ける出力種別は 17 種（`exe`・`object`・`llvm`・`header`・`wasm`・`wgsl`・`wgsl-relaxed`・`spirv`・`spirv-relaxed`・`shared`・`bitcode`・`bindings-*`・`app`）であり、Tsuzuri 向けのポータブルなパッケージ成果物を出力する種別は存在しない（`src/driver.rs`）。
- `src/driver/project.rs` の `dependency_directory` は `[dependencies]` の `path = "..."` に対してディレクトリのみを許可し、通常ファイルを渡すと拒否される。
- `src/package.rs:644` の `content_sha256` はすでに `/` 区切り相対パスをキーとする `BTreeMap<String, Bytes>`（`Tsuzuri.toml` と全 `.tz` / `.tt` / `.tc`）から決定論的な SHA-256 を計算しており、`.tzlib` とソースディレクトリで同一のパッケージ内容ダイジェストを共有できる土台がある。

## 変えてはいけない意味

1. `.tzlib` を使用しない既存プロジェクトの構文・型検査・所有権検査・生成 LLVM IR・`Tsuzuri.lock` の出力バイト列を 1 byte も変えない。
2. `[capabilities]` の積集合規則（E15）および `@trusted` 監査（`tsuzuri audit`）は、ディレクトリ形式の `path` 依存と `.tzlib` 形式の `path` 依存で完全に同一に適用される。
3. シンボリックリンク不追従（`E1011` `symlink_not_followed`）・出力上書き保護（`E2003`）・サイズ上限検査（`E1017`）を維持する。

## 仕様

### 前提とする他チケットのインターフェース

- [E04](E04-packages.md) / [E10](E10-package-registry.md): `package::parse_manifest`、`package::content_sha256`、`driver::load_packages`。
- [E15](E15-trust-boundary-and-capabilities.md): `capabilities::Policy::build`、`tsuzuri audit`。

### 1. `.tzlib` コンテナバイナリ形式（`TZLIB` format 1）

リトルエンディアン固定・パディングなしの決定論的バイナリ形式とする：

```text
Offset  Size   Field
0       8      Magic: b"TZLIB\0\0\x01"
8       4      format_version: u32 LE (= 1)
12      32     content_sha256: [u8; 32]（package::content_sha256 の 32 バイト生値）
44      4      entry_count: u32 LE（2 ..= 4097: Tsuzuri.toml 1 件 + ソース 1..=4096 件）
48      var    Table of Contents（entry_count 件、path の辞書順＝バイト昇順で厳密単調増加）:
                 path_len: u32 LE（1 ..= 1024）
                 path: [u8; path_len]（正規化済み UTF-8 相対パス）
                 offset: u64 LE（Payload 先頭からの相対バイトオフセット）
                 length: u64 LE（エントリ本文バイト長）
...     var    Payload（TOC 順に隙間なく連結された UTF-8 本文バイト列）
EOF-32  32     archive_sha256: [u8; 32]（先頭 0 .. EOF-32 の Sha256::finalize()）
```

- **改行正規化と決定性**: パッケージング時に `Tsuzuri.toml` および全 `.tz` / `.tt` / `.tc` テキストの `\r\n` を `\n` に正規化してから格納し、その正規化後バイト列に対して `content_sha256` を計算する。これにより Windows・Linux・macOS のどのホストで `--emit tzlib` を実行してもビット単位で完全に同一の `.tzlib` が生成される。
- **収録対象（Thin 原則）**: ルートパッケージ直下およびサブディレクトリの通常ファイルのうち、`Tsuzuri.toml` と `.tz` / `.tt` / `.tc` のみを収録する（`.` 始まりパス、`.tsuzuri-kg` を持つ生成ディレクトリ、`Tsuzuri.lock`、依存パッケージのサブツリー、Markdown や画像などその他の拡張子は除外する）。[E31](E31-manifest-target-sources-and-check-target.md) の `[sources]` が導入された後は、`[sources]` の `excludes` 指定ディレクトリ（および明示 `common` ∪ 全ターゲットキー外のディレクトリ）も同様に収録および `content_sha256` 計算の対象外とする。
- **マニフェスト制約**: 移植性を保つため、`[native]` セクションを持つパッケージは `--emit tzlib` で `E2000`（`native_link_setting_not_allowed`）として拒否する（`extern` の `@link("...")` 属性はソース宣言の一部として収録可能であり、利用側の `[capabilities]` `ffi` と `tsuzuri audit` で検査される）。`Tsuzuri.toml` が存在しない単一ファイル・ディレクトリからの `--emit tzlib` は `E2000`（`project_manifest_missing`）とする。
- **サイズ上限と検証規則**:
  - アーカイブ最大サイズ: `64 MiB`（超過は `E1017` `tzlib_too_large`）。`Tsuzuri.toml` は `1 MiB` 以下、各ソースは `MAX_SOURCE_BYTES`（`4 MiB`。起票時の記述は `1 MiB` で、HEAD の `src/syntax.rs` の値と違っていたので 2026-12-17 に直した）以下、ソース数は `1 ..= 4,096`。
  - デコード時は ① 最小長（`80 B`）と最大長、② マジックと `format_version == 1`、③ `archive_sha256` 一致、④ パスの妥当性（UTF-8、`Tsuzuri.toml` がちょうど 1 件、他はすべて安全な相対 `.tz`/`.tt`/`.tc`、`..`・`\`・空要素・`.` 始まり・ASCII 大文字小文字のみの重複パスなし、厳密昇順）、⑤ オフセット連続性と UTF-8 妥当性および `\r` 非含有、⑥ 再計算した `content_sha256` とヘッダー `content_sha256` の一致、をすべて検証する。破損・不一致は `E2007`（`tzlib_invalid` または `tzlib_checksum_mismatch`）で拒否する。

### 2. CLI `tsuzuri build --emit tzlib`

- `tsuzuri build <dir_or_file> --emit tzlib [-o <output>.tzlib]`
  - `Main.tz` が存在しないライブラリディレクトリもそのまま受け付ける（`load_for_tests_with_parallelism` と同様に全モジュール＋依存を読み込み、`analyze_all` で型・所有権・公開 ABI・契約・権限検査を完全実行し、エラーが 0 件のときのみ `.tzlib` を書き出す。`--deny-warnings` 指定時は警告でも停止）。
  - `-o` 省略時の既定出力先は `<dir>/<package_name>.tzlib`（ファイル指定時は親ディレクトリの `<package_name>.tzlib`）。`-o` 指定時は拡張子 `.tzlib`（大小文字区別なし）を必須とし、それ以外は `E2000`（`output_extension_invalid`）。
  - `--emit tzlib` と両立しないフラグ（`--target`・`-O*`・`-Os`/`-Oz`・`--cpu`・`--backend`・`-g`・`--strip`・`--lto`・`--profile-*`・`--bolt-use`・`--emit-relocs`・`--trap-info`・`--trap-mode`・`--overflow-report`・`--allocator`・`--freestanding`・`--wasm-*`・`--subsystem`・リンク入力群）の併用は `BuildOptions::validate` で `E2000` とする。

### 3. ローカル `.tzlib` 依存と単体 CLI 入力

- **`[dependencies]` でのローカル `.tzlib` 指定**:
  ```toml
  [dependencies]
  geometry-core = { path = "vendor/geometry-core-0.2.0.tzlib", capabilities = [] }
  ```
  `path` の先が拡張子 `.tzlib` の通常ファイル（シンボリックリンク不可：`E1011`）である場合、`.tzlib` アーカイブとして検証ロードする。依存キー名と `.tzlib` 内 `[package] name` の一致検査、循環検査、名前空間重複検査、`capabilities` 積集合、`trusted = true` の扱いはディレクトリ `path` 依存と完全に同一とする。
  なお、`.tzlib` パッケージ内部の `Tsuzuri.toml` が相対ディレクトリ `path` 依存を持つ場合は、パッケージング時（`--emit tzlib`）およびロード時に `E1011`（`dependency_kind_not_allowed`: `a .tzlib package cannot declare directory path dependencies`）として拒否する（`.tzlib` からの依存はレジストリ `version` 要求、または同一 `vendor/` 解決可能な `.tzlib` 要求とする）。
- **ストア展開とキャッシュ無効時の直接ロード**:
  - キャッシュルートが利用可能な場合（既定）、検証済み `.tzlib` を `<cache_root>/packages/tzlib/<content_sha256_hex>/` に原子的に展開（既存なら再利用し読み込み時に `content_sha256` を再照合）する。これにより `tsuzuri lsp` の定義ジャンプや `-g` デバッグ情報（DWARF / PDB）が実ファイルパスを指せる。
  - `--no-cache` または `TSUZURI_CACHE_DIR=""` の場合でもエラーにせず、メモリ上でデコードした仮想ソースマップから直接 `Project` を構築する。
- **単体 `.tzlib` への CLI サブコマンド対応**:
  - `tsuzuri api-diff <old.tzlib_or_dir> <new.tzlib_or_dir> [--effective] [--json]`
  - `tsuzuri doc <pkg.tzlib> -o <outdir>`
  - `tsuzuri audit <pkg.tzlib> [--json]`
  - `tsuzuri check <pkg.tzlib> [--json] [--deny-warnings]`

### 他チケットへの提供インターフェース

- 実装した形（2026-12-17）: `tzlib::Archive { pub content_sha256: String, pub files: BTreeMap<String, String> }`、`Archive::encode(&files) -> Result<Vec<u8>, Diagnostic>`、`Archive::decode(bytes, span) -> Result<Archive, Diagnostic>`、`Archive::read(path, span)`（ファイルを読んで `decode`）、`Archive::manifest(&self) -> Result<Manifest, Diagnostic>`、`Archive::materialize_in_store(&self, store) -> Result<PathBuf, Diagnostic>`（`store` は `tzlib::store()` が返すパッケージストア）。ファイルを集める処理は `tzlib::package(&Project)`、ファイルの規則は `tzlib::check_files` の 1 か所ずつにある。読み込み側は `driver::Origin::Tzlib { file, archive }`、`LoadedPackage::archive: Option<(PathBuf, Archive)>`、`Project::archives`（パッケージのルートから `.tzlib` のファイルへの対応）、`Project::file_of` を使う。
- `crate::tzlib::Archive`（`encode`, `decode`, `materialize_in_store`, `content_sha256`, `manifest`）を `pub mod tzlib` として公開し、[E29](E29-tzlib-distribution-registry-and-mvs.md) のリモート取得・`publish`・MVS 解決と [E30](E30-package-series-isolation-and-scoped-deps.md) の複数系列 `.tzlib` ロードがそのまま再利用する。

## 設計

1. **`src/tzlib.rs` の新設**:
   - `Archive { pub content_sha256: String, pub files: BTreeMap<String, String> }` を定義する。
   - `encode(files: &BTreeMap<String, String>) -> Result<Vec<u8>, Diagnostic>` で CRLF→LF 正規化・サイズ検査・`package::content_sha256` 算出・TOC 構築・末尾 `Sha256` 付与を行う。
   - `decode(bytes: &[u8], span: Span) -> Result<Archive, Diagnostic>` で境界・オーバーフロー検査（`checked_add`）・パス安全性・ASCII ケース衝突・UTF-8・二重 SHA-256 照合を行う。
2. **`Emit::Tzlib` と `BuildOptions::validate`（`src/driver.rs`, `src/main.rs`）**:
   - `Emit::Tzlib` を追加し、`--emit` の一覧と `--help` を更新する。
   - `build` アクションで `options.emit == Emit::Tzlib` のときは `Project::load_for_tests_with_parallelism` 経路でルートパッケージと依存パッケージを読み込み（`Main.tz` 不要）、`analyze_all` 成功後にルートパッケージ自身のソース群と `Tsuzuri.toml` のみを抽出して `tzlib::encode` し、出力保護を通したうえで一時ファイル＋`rename` で書き出す。
3. **`Project` 読み込みとローカル `.tzlib` 依存（`src/driver/project.rs`）**:
   - `dependency_directory` を拡張し、`.tzlib` 通常ファイルを検出した場合は `tzlib::decode` → ストア展開（利用不可時はインメモリオーバーレイ保持）でパッケージルートを返す。
   - `load_for_api`・`load_for_docs`・`load_for_tests` が単一 `.tzlib` ファイル入力を受け取れるようにする。
4. **診断 `kind` 登録（`crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`）**:
   - `TzlibInvalid`（`tzlib_invalid`, `E2007`）、`TzlibChecksumMismatch`（`tzlib_checksum_mismatch`, `E2007`）、`TzlibTooLarge`（`tzlib_too_large`, `E1017`）を登録し、`node scripts/gen-docs.mjs` で診断表を更新する。

## 実装手順

1. **ベースライン確認**: `cargo clippy --workspace --lib --bins -- -D warnings` と `cargo nextest run --locked --test suite_tooling packages::` を実行し通過件数を控える。
2. **`src/tzlib.rs` と診断 `kind` の実装**: `TzlibInvalid`・`TzlibChecksumMismatch`・`TzlibTooLarge` を追加し、`tzlib::encode` / `decode` の単体テスト（正常往復、CRLF 正規化一致、1 ビット改ざん、TOC 順序違反、`..` パス、ケース衝突、サイズ超過）を通す。
3. **`--emit tzlib` の実装**: `Emit::Tzlib`・引数検証・出力保護・Thin パッケージ抽出を実装し、`Main.tz` なしライブラリからの生成と `[native]` / ディレクトリ `path` 依存を含むパッケージの拒否をテストする。
4. **ローカル `.tzlib` 依存と単体 CLI サブコマンド対応**: `[dependencies]` の `path = ".../*.tzlib"` 解決（ストア展開および `TSUZURI_CACHE_DIR=""` インメモリ経路）と、`check` / `api-diff` / `doc` / `audit` の `.tzlib` 直接入力を実装する。
5. **E2E・ドキュメント同期・T2 検証**: ジェネリクス・`.tt` 型クラス・`.tc` 計算式・`const def`・`[capabilities]` を含むライブラリを `.tzlib` 化し、利用側アプリからネイティブおよび `wasm32`（`-O0` / `-O3`）でビルド・実行してソースパッケージ依存と生成 IR・実行結果が完全一致することを検証する。

## テスト計画

- **単体テスト（`src/tzlib.rs`, `tests/packages.rs`）**:
  - LF ソースと CRLF ソースから生成した `.tzlib` がバイト単位で完全一致すること。
  - ヘッダー・TOC・ペイロード・末尾 SHA-256・`content_sha256` の各破損パターンがパニックせず `E2007`（`tzlib_invalid` / `tzlib_checksum_mismatch`）になること。
  - 型エラーのあるパッケージや `[native]` を持つパッケージでは `.tzlib` が生成されないこと。
  - ジェネリック関数・レコード・`union`・`.tt` 型クラス・`.tc` ビルダー・`/// @deprecated` を持つ `.tzlib` を `path = "vendor/foo.tzlib"` で参照した際、通常のディレクトリ `path` 依存と同一の型検査・警告（`W1005`）・権限検査（`E1036`）・生成 IR になること。
  - `TSUZURI_CACHE_DIR=""` でもローカル `.tzlib` 依存の `check` / `build` / `run` が成功すること。
  - `tsuzuri api-diff v1.tzlib v2.tzlib --effective`、`tsuzuri doc v1.tzlib -o out`、`tsuzuri audit app` が正しく動作すること。
- **E2E テスト（`tests/packages.mjs`）**:
  - ネイティブおよび `--target wasm32` で `.tzlib` 依存アプリのビルド・実行結果がソースパッケージと一致すること。

### 既存テストへの影響

- なし（既存の `path` / `git` / `registry` テストの期待値は変更しない）。

## ドキュメント

- `docs/language/01-overview-and-declarations.md`・`docs/language/07-diagnostics.md`・`docs/architecture/02-build-cache-and-platform.md` を更新し、`node scripts/gen-docs.mjs` で `docs/language.md`・`docs/architecture.md` を再生成する。
- `README.md` の `--emit` 説明と `Tsuzuri-Reference`（`docs/modules/packages.md`、`docs/compiler/options.md`、`docs/compiler/cli.md`、`docs/compiler/diagnostics.md`）を同期し、`node scripts/check-cli-docs.mjs` を通す。

## 決定事項

- **D1（確定：[GUIDE D-73](../GUIDE.md#d-73-単一ファイルライブラリパッケージ-tzlib-とパッケージ系列別アイソレーションe28e30)）**: `.tzlib` の内部表現は **案A（正規化ソースアーカイブ型 Thin パッケージ）** とする。コンパイラの内部 AST・メモリ配置最適化が進化しても過去の `.tzlib` が壊れず、ソースパッケージ方式と 100% 同一の言語機能・マルチターゲット出力・デバッグ情報を維持するため。
- **D2（確定）**: ローカル `.tzlib` 参照は新キーを増やさず既存の `path = "vendor/foo.tzlib"` を拡張して受理する（リモート URL 参照は [E29](E29-tzlib-distribution-registry-and-mvs.md) で導入）。

## 受け入れ条件

- [x] `tsuzuri build <pkg> --emit tzlib -o <pkg>.tzlib` がパッケージを検証したうえで決定論的な Thin `.tzlib` を出力し、CRLF/LF の違いによらず全ホストでバイト一致する。（macOS arm64 で、LF と CRLF のソースから同じバイト列になることと、Python で求めた基準のバイト列に一致することを確かめた。ほかのホストはトレインの CI で確かめる）
- [x] `[dependencies]` の `path = ".../*.tzlib"` でジェネリクス・型クラス（`.tt`）・計算式（`.tc`）・`const def`・`[capabilities]` を含むライブラリをソースパッケージと同一の意味・同一の生成 IR で利用できる。
- [x] `tsuzuri check`・`api-diff`・`doc`・`audit` が単体 `.tzlib` 入力を受け付け、破損ファイルや上限超過が安定した診断コード（`E2007` / `E1017`）で拒否される。
- [x] `node scripts/check-pr-ready.mjs`、対象 Rust テスト、および Node E2E スイートがすべて通過している。（`PW05` の締めくくりのコミットを載せたトレインで、`check-pr-ready.mjs` の 9 項目、全 Rust テスト 4,730 件、Node E2E スイート、生成物の `docs/language.md`・`docs/architecture.md`・診断 kind の表の検査がすべて通過した。詳細は `PW05` の完了の記録の「T2 の検証」にある）

## 落とし穴

- TOC の `offset + length` 計算では必ず `u64::checked_add` を使い、細工された `.tzlib` で整数オーバーフローやスライスパニックを起こさないこと。
- ストア `<cache_root>/packages/tzlib/<sha256>/` へ展開する際は `BuildCache::evict` が触れない `packages/` 配下に置き、並列プロセスからの同時展開に対して一時ディレクトリ＋原子的 `rename` で競合安全にすること（`src/fetch.rs` の `download.commit` と同じ形にする）。

## 対象外

- HTTPS / `file:///` URL からの `.tzlib` 取得、レジストリインデックスでの `.tzlib` 公開、および複数 `.tzlib` 間の MVS バージョン統合（[E29](E29-tzlib-distribution-registry-and-mvs.md) で実装）。
- 非互換メジャーバージョン（例: `1.x` と `2.x`）の同時ロードとパッケージ系列別アイソレーション（[E30](E30-package-series-isolation-and-scoped-deps.md) で実装）。
- ソースコードの難読化・暗号化や事前ネイティブオブジェクト同梱。

## 実装と検証（2026-12-17）

Wave 5（[PW05](../../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md)）のトレインの 1 番目のコミットとして、手順 1〜5 を実装した。

### 実装した内容

- `src/tzlib.rs`（新規）: `Archive`（`encode`・`decode`・`read`・`manifest`・`materialize_in_store`）、ファイルの規則 `check_files`、`--emit tzlib` のファイル収集 `package`、パッケージストアの取得 `store`、`--no-cache` 用の `InMemoryScope`、`has_extension`・`is_archive`・`member_text`。
- `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`: `since "2026.12.14+stable.1"` の組に `tzlib_too_large`（`E1017`）、`tzlib_checksum_mismatch`・`tzlib_invalid`（`E2007`）を足した。診断コードの番号は増やしていない。
- `src/driver.rs`・`src/main.rs`: `Emit::Tzlib`、`BuildOptions::validate` の `validate_tzlib`、`tzlib_output_error`、`build_tzlib`、`--emit` の一覧と `--help`。`--emit tzlib` は `load_for_tests` と同じ読み込みで `cli` の通常の経路（解析、権限検査、警告、`--deny-warnings`）を通り、最後に `.tzlib` を書く。
- `src/driver/project.rs`: `Origin::Tzlib`、`LoadedPackage::archive`・`LoadedPackage::archive_files`、`Project::archives`・`Project::archive_files`・`Project::file_of`・`Project::input_files`、`copies_disagree`、`dependency_directory` の `.tzlib` 対応と `dependency_archive`、`load_packages`・`load_from_root_with`・`load_without_entry_with` の `.tzlib` 入力。
- `src/cache.rs`・`src/fetch.rs`: ストアを開く処理を `cache::open_package_store(root, kind)` にまとめ、`Fetcher::store` と `.tzlib` の両方から使う（`fetch` の動作とメッセージは同じ）。`fetch::store_sha256` を `pub(crate)` にした。`src/package.rs` に `content_digest`（`content_sha256` の 32 バイト）を足した。
- `src/watch.rs`・`src/kg/settings.rs`: `.tzlib` のパッケージのファイルを監視と走査から外し、入力が `.tzlib` のときは知識グラフの既定の書き出しをしない。

### 検証（macOS arm64、dev ビルド）

| コマンド | 結果 |
| --- | --- |
| `cargo nextest run --locked --test suite_tooling packages::`（着手前） | 24 件通過 |
| 同上（実装後） | 34 件通過（足した 10 件: `tzlib_emit_writes_the_same_bytes_for_lf_and_crlf_sources`、`tzlib_emit_refuses_packages_that_do_not_check_or_do_not_travel`、`tzlib_dependency_builds_as_the_package_directory_does`、`tzlib_dependencies_are_verified_and_follow_the_package_rules`、`check_doc_audit_and_api_diff_take_a_tzlib`、`tzlib_dependency_states_registry_requirements`、`tzlib_dependency_is_not_replaced_by_an_output`、`tzlib_files_of_one_content_are_one_package`、`tzlib_store_entry_is_replaced_while_other_processes_load`、`tzlib_dependency_is_trusted_as_its_directory_is`） |
| `cargo nextest run --locked --test suite_tooling`（スイート全体） | 589 件通過、2 件スキップ。同じ機械でほかの作業が動いていて負荷が高かった 1 回目は、この変更が触れていない `kg::concurrent_publish_stress_preserves_valid_graph` がロックの時間切れで失敗した。単独の実行と 2 回目の全体の実行では通過した |
| `cargo nextest run --locked --lib tzlib` | 9 件通過（`tzlib::tests` 8 件と `watch::tests::a_tzlib_that_is_read_in_memory_is_not_watched`） |
| `cargo nextest run --locked --lib tzlib watch:: capabilities:: driver:: kg:: cache::` | 263 件通過 |
| `cargo nextest run --locked --bin tsuzuri` | 53 件通過（足した 1 件: `emit_tzlib_takes_no_code_generation_option`） |
| `cargo nextest run --locked --test suite_frontend modules:: explain:: diagnostic_kinds::` | 46 件中 45 件通過。`explain::the_docs_list_every_kind` だけが失敗する。`docs/language.md` の生成ブロックに新しい kind がまだないためで、`TSUZURI_BIN=target/debug/tsuzuri node scripts/gen-docs.mjs` の後は通ることを確かめた（生成物はこのコミットに入れていない） |
| `node tests/packages.mjs target/debug/tsuzuri` | 通過（`.tzlib` 依存のアプリの native と `wasm32` の `-O0`／`-O3` の実行結果と IR が、ディレクトリ依存と一致。キャッシュなしと `--no-cache` も確認） |
| `node tests/bindings.mjs target/debug/tsuzuri`・`node tests/watch.mjs target/debug/tsuzuri` | 通過（`bindings.mjs` はレビュー指摘への対応の前の木で実行した。対応は `bindings.mjs` が通る経路を変えていない） |
| `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings` | 警告なし |
| `TSUZURI_BIN=target/debug/tsuzuri node scripts/check-cli-docs.mjs` | 4 検査とも通過 |
| `node scripts/gen-docs.mjs --check` | 失敗（想定どおり。診断 kind の表と `docs/language.md`・`docs/architecture.md` は締めくくりのコミットで再生成する） |

`src/tzlib.rs` の単体テストの基準値（222 バイト、ファイル全体の SHA-256 `b01b3421…56cb`）は、Python の `hashlib` と `struct` で形式の表から求めた。同じ Python の実装が、4 ファイルのライブラリについても `--emit tzlib` の出力と同じバイト列を作ることを手元で確かめた。

### チケットの記述を直した点

- 仕様の「各ソースは `MAX_SOURCE_BYTES`（`1 MiB`）」を `4 MiB` に直した（`src/syntax.rs` の値）。

### チケットが決めていなかった点の判断（委任で決定）

- **上限の診断**: ファイル全体の 64 MiB のほか、ソースの件数・大きさ、`Tsuzuri.toml` の大きさ、パスの長さ（1,024 バイト・16 要素）、ディレクトリの数（1,023 個。モジュール探索の上限と同じ）の超過も `E1017`（`tzlib_too_large`）にした。
- **パスの規則**: ソースのパスはモジュールのパスに限る。各ディレクトリ名と、拡張子を除いたファイル名が識別子（`_` と予約語を除く。型検査がモジュール名に使う字句解析と同じ判定）で、ファイル名は ASCII の大文字で始まり、各要素は 255 バイト以下である。チケットの項目（`..`・`\`・空要素・`.` 始まり）はこの規則に含まれる。読み込みが拒否する名前（`two.tz`・`1.tz`・`A*B.tz` など）を `decode` の時点で拒否するので、診断は依存の項目に出て、ストアには展開されない。ディレクトリ名の大文字・小文字だけの違いも拒否する。
- **マニフェストの path 依存**: `\` か `:` を含むパスは `E2007`（`tzlib_invalid`）にする（書き出し時と読み込み時）。Windows だけが `\` を区切り、`:` をドライブ名として読むので、同じ `.tzlib` がホストによって違うファイルを指すのを防ぐ。
- **`\n` が続かない `\r`**: `decode` が `\r` を拒否するので、`encode` も拒否する（`E2007` `tzlib_invalid`）。黙って別の文字に置き換えない。
- **`.tzlib` の依存**: 仕様の「レジストリ `version` 要求、または `.tzlib` 要求とする」に従い、git 依存も `E1011`（`dependency_kind_not_allowed`。メッセージは `a .tzlib package cannot declare git dependencies; use a version requirement or the path of a .tzlib`）で拒否する（書き出し時と読み込み時）。読み込み時の `[native]` も `E2000`（`native_link_setting_not_allowed`）で拒否する。`.tzlib` を指す path は、その `.tzlib` のあるディレクトリからの相対パスとして解決する。`.tzlib` で終わらない path は、指す先を調べる前に `E1011` にする（検証できないマニフェストのパスで、プロジェクトの外を調べないため）。
- **診断の位置**: `.tzlib` の形式・ハッシュ・マニフェストの規則の誤りは、そのファイルを指す依存の項目（入力として渡したときはそのファイル）に出す。利用者が直せるのはその項目だからである。
- **展開先の役割と再照合**: マニフェストとソースの内容は、展開の有無によらず、検証した `.tzlib` から取る。展開先は、エディターとデバッグ情報が開く実ファイルのパスを与えるだけである。このため、ほかのプロセスが展開先を置き換えている間も読み込みは失敗しない。既存の展開先は内容のハッシュを計算し直し、一致しなければ `.tzlib` の内容で置き換える（エラーにしない）。新しい展開先は、書いたファイルの内容のハッシュを確かめてから置く（Windows のデバイス名のように、名前どおりに保存されないファイルがあれば展開しない）。ストアを使えない、または書けないときは、エラーにせず、`.tzlib` のパスをルートにする。
- **パッケージの同一性**: 内容が同じ `.tzlib` は、置き場所が違っても 1 つのパッケージとして扱う（走査の中で、最初に見つけたファイルのルートを共有する）。展開の有無で、読み込めるかどうかと診断（循環、名前空間の重複）が変わらない。
- **出力保護**: `Project::archives` で依存の `.tzlib` のファイルを覚え、出力がそのファイルを置き換えるのを `E2003` で拒否する（展開の有無によらない）。
- **入力としての `.tzlib`**: `check`・`doc`・`audit`・`api-diff` の入力の `.tzlib` は展開しない（隣にも書かない。`check` の知識グラフも書かない）。入力の `.tzlib` が持つ `.tzlib` の依存は、依存の規則で展開する。`build`・`run`・`test`・`bench` に渡すと `E2000`（`input_extension_invalid`）にした。
- **`--no-cache`**: `cli` と `watch` が `tzlib::InMemoryScope` を有効にして読み込む（スレッドローカル。`CheckOnlyScope` と同じ形）。
- **`BuildOptions::validate`**: 既定値のあるオプション（`--target`・`-O*`・`--cpu`）は、指定の有無を `validate` から判別できないので、kernel の出力（`--emit wgsl` など）と同じく `src/main.rs` の引数解析で `E2000` にする。ほかは `validate_tzlib` で `E2000` にする。`--profile-*`・`--bolt-use`・リンク入力・`--emit-relocs`・`--debug-map` は、既存の検査が `E2000` にする。
- **既存のテストの期待値**: `--emit` の値の一覧のメッセージに `tzlib` が増えたので、`src/main.rs` の単体テストと `tests/bindings.mjs` の期待値の文字列を 1 か所ずつ更新した。停止条件の 3 ファイル（`tests/packages.rs` の既存のテスト、`tests/packages.mjs` の既存の検査、`tests/modules.rs`）の期待値は変えていない。

### 残した制約（別チケットの候補）

- `tsuzuri watch` は `.tzlib` の差し替えを監視しない。`Project::archives` が依存の `.tzlib` のパスを持つので、`Watcher` がバイナリのファイルを本文なしで比べられるようにすれば解消できる（`Watcher` は本文の文字列で変更を判定する）。
- Windows のデバイス名に当たるモジュール名（`CON.tz`・`NUL.tz`・`aux/` など）を持つ `.tzlib` は、Windows では展開されず、`.tzlib` のパスをルートにして読み込む。この経路は macOS では確かめられないので、Windows の CI では通常のテストが通ることだけを確かめる。
- 版の要求を持つ `.tzlib` を入力として `check`・`doc`・`audit`・`api-diff --effective` に渡すと、隣に `Tsuzuri.lock` がないので `E2007`（`lockfile_missing`）になる。

### 更新した文書

- `docs/language/01-overview-and-declarations.md`（「単一ファイルのパッケージ（`.tzlib`）」の節と、`doc`・`api-diff`・ローカルパッケージ・`--emit` からの参照）、`docs/language/07-diagnostics.md`（`E1017`・`E2007` の行）、`docs/architecture/02-build-cache-and-platform.md`（「パッケージ」の節）、`README.md`（機能表、`.tzlib` の段落、コマンド書式、`--emit` の行）、`src/explain/codes/E2007.md`。
- `docs/language.md`・`docs/architecture.md`、診断 kind の表、`_features/README.md`・`_features/GUIDE.md`・`_perfs/README.md`、`Tsuzuri-Reference` は、`PW05` の締めくくりのコミットで更新する。

### 変更したファイル

`src/tzlib.rs`（新規）、`src/lib.rs`、`src/package.rs`、`src/cache.rs`、`src/fetch.rs`、`src/driver.rs`、`src/driver/project.rs`、`src/main.rs`、`src/watch.rs`、`src/kg/settings.rs`、`src/capabilities.rs`（テスト用の構造体の初期化）、`src/explain/codes/E2007.md`、`crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`、`tests/packages.rs`、`tests/packages.mjs`、`tests/bindings.mjs`、`docs/language/01-overview-and-declarations.md`、`docs/language/07-diagnostics.md`、`docs/architecture/02-build-cache-and-platform.md`、`README.md`、このチケットと、リンク先を直した `E29`・`E30`・`E31`・`E32`・`PW05`。

### レビュー指摘への対応（2026-12-17）

実装者と別のレビュアーが、コミット `40dc9247` に 8 件を指摘した。8 件とも直し、このコミットに含めた。

| 指摘 | 対応 | テスト |
| --- | --- | --- |
| 1. ストアを使うとき、`-o` で依存の `.tzlib` を上書きできた | `Project::archives` と `Project::file_of` で、`.tzlib` のパッケージのソースの代わりに `.tzlib` のファイルを出力保護の対象にした | `tzlib_dependency_is_not_replaced_by_an_output` |
| 2. 壊れた展開先の置き換えが、ほかのプロセスの読み込みと競合した | 展開した場合も、マニフェストとソースを検証済みの内容から取る | `tzlib_store_entry_is_replaced_while_other_processes_load` |
| 3. 同じプロジェクトが、ストアがあると読み込め、ないと読み込めなかった | 内容が同じ `.tzlib` に 1 つのルートを割り当てる（`archive_roots`） | `tzlib_files_of_one_content_are_one_package` |
| 4. 展開したファイルを確かめずに置いていた | rename の前に、書いたファイルの内容のハッシュを確かめる | `tzlib::tests::the_store_entry_is_written_once_reused_and_repaired` |
| 5. 存在しないディレクトリを指す path が `E2001` になった | `.tzlib` で終わらない path を、調べる前に `E1011` にする | `tzlib_dependencies_are_verified_and_follow_the_package_rules` |
| 6. `watch build --no-cache` がストアに書いた | `watch_main` が `InMemoryScope` に入る | `tzlib_dependency_builds_as_the_package_directory_does` |
| 7. モジュールにならないパスが `decode` を通り、展開されていた | `check_files` がモジュールのパスだけを受け入れる | `tzlib::tests::paths_that_are_no_module_and_merging_names_are_refused_both_ways` |
| 8. マニフェストの path 依存の読み方がホストで違った | `\` か `:` を含むパスを拒否する | 同上と `tzlib_dependencies_are_verified_and_follow_the_package_rules` |

修正の前後で、指摘 1・2・3・5 を dev バイナリで再現した。前: ストアありの `-o` が終了コード 0 で依存を上書きした。8 並列の `check` 160 回のうち 4 回が `E2001` で失敗した。同じ内容の 2 つの `.tzlib` がストアなしで `E1011`（multiple roots）になった。存在しないディレクトリが `E2001` になった。後: `-o` はどちらの場合も `E2003`、並列の失敗は 160 回中 0 回、2 つの `.tzlib` はどちらの場合も読み込め、循環はどちらの場合も `cyclic package dependency`、存在しないディレクトリは `E1011` になった。

**Copilot のレビュー（PR #338、2026-12-17）**: トレインの中間 PR #338 に Copilot が付けた指摘のうち、このコミットの 2 件を直した。どちらも、直す前の E28 のビルドで再現した。

| 指摘 | 対応 | テスト |
| --- | --- | --- |
| 1. 内容が同じ `.tzlib` を 2 か所で名指しすると、`Project::archives` には 1 つのファイルしか入らず、もう 1 つを `-o` で上書きできた（`--no-cache` でも同じ） | 走査がたどり着いたすべてのファイルを `LoadedPackage::archive_files` に記録し、`Project::archive_files` にまとめた。パッケージは 1 つのままである。`protect_sources` と `protect_documentation` はこの一覧も調べる | `tzlib_files_of_one_content_are_one_package`（2 つのファイルのどちらも、ストアありと `--no-cache` の両方で `-o` が `E2003`、ファイルは変わらない） |
| 2. `tsuzuri doc out/library.tzlib -o out` が、出力先を置き換えるときに入力の `.tzlib` を消した。展開しない `.tzlib` のソースのパス（`library.tzlib/Point.tz`）は実在しないので、`protect_documentation` の `canonicalize` が失敗し、検査から漏れていた | `protect_documentation` が、ソースのパスでなく `project.file_of(source)`（実在するファイル）で出力先に含まれるかを調べる | `check_doc_audit_and_api_diff_take_a_tzlib`（`E2003` で拒否され、`.tzlib` が残る） |

対応の後の検証: `cargo build`、`cargo clippy --workspace --all-targets -- -D warnings` は警告なし、`cargo nextest run --locked --test suite_tooling packages::` は 34 件通過、`cargo nextest run --locked --lib tzlib` は 9 件通過。

**Copilot のレビューの 2 回目（PR #338、2026-12-17）**: このコミットに 2 件の指摘があった。どちらも、同じ種類の箇所をまとめて直した。

| 指摘 | 対応 | テスト |
| --- | --- | --- |
| 2. `tsuzuri kg build app --kg-dir G --force` が、`G` の中にある依存の `.tzlib` を、ディレクトリを置き換えるときに消した（`kg::build::protect` がソースのパスだけを調べていた） | 出力が入力に重ならないことを確かめる処理を `Project::input_files`（ソースとマニフェストの `file_of` と `archive_files`）にまとめ、`protect_sources`、`protect_documentation`、`kg::build::protect`、`app_bundle::Outputs::check` の 4 か所がこれを使う。`kg::build::protect` は `check` の既定の知識グラフと `kg clean` も守り、`protect_sources` はビルド・`.app` の横の出力・テストの出力・`--emit tzlib` を守る。`fmt`・`fix` はソースをその場で書き換えるので対象外で、`bindgen` はプロジェクトを読まず、マーカーで始まる `.tz` だけを書く | `tzlib_dependency_is_not_replaced_by_an_output`（`kg build --force` と `kg clean` が、ストアありとなしの両方で `E2009`、`.tzlib` は残る）、`tests/macos_bundle.mjs`（依存の `.tzlib` を含む `.app` を置き換えない。ストアありとなし） |
| 3. 内容が同じ 2 つの `.tzlib` を 1 つのパッケージにすると、2 つ目のファイルの依存は走査されないので、それぞれの隣にある違う `leaf.tzlib` の片方が黙って使われた | 内容が同じファイルを 2 つ目に見つけたとき、内容の path 依存が、どちらのファイルのディレクトリからも同じファイルか内容が同じファイルを指すことを確かめる（内容が同じファイルどうしは、その path 依存を同じ規則で比べる）。違えば `E1011`（`conflicting_dependency_source`）で、メッセージは 2 つのファイルと依存のキーを示す。path 依存のないコピーは今までどおり 1 つのパッケージにする（委任で決定） | `tzlib_copies_are_one_package_only_with_the_same_dependencies`（違う `leaf` は、ストアありとなしの両方で拒否。同じ `leaf` は 1 つのパッケージとして実行できる）。`tzlib_files_of_one_content_are_one_package` は変えていない |

**Copilot のレビューの 3 回目（PR #338、2026-12-17）**: 2 回目の対応で足した、内容が同じ `.tzlib` の比較（`copies_disagree`）に 2 件の指摘があった。

| 指摘 | 対応 | テスト |
| --- | --- | --- |
| 1. 比較が path 依存を `fs::canonicalize` で解決したので、シンボリックリンクを通る path が受け入れられた。`b/leaf.tzlib -> a/leaf.tzlib` のとき、2 つの `bridge.tzlib` が 1 つのパッケージになり、走査が 2 つ目の `bridge.tzlib` の依存を読まないので、`symlink_not_followed` が出なかった | 比較が path 依存を走査と同じ `dependency_directory` で解決する。2 つ目のファイルの依存の誤りは、走査が出すものと同じ診断になる（そのファイルのマニフェストの項目の位置。`.tzlib` でないものを指すときは、そのファイルを名指しした項目の位置）。同一性（内容のハッシュ）は、解決できたあとで比べる。1 つ目のファイルの依存の誤りは、そのファイルの走査が出す | `tzlib_copies_are_one_package_only_with_the_same_dependencies`（Unix。シンボリックリンクの `leaf.tzlib` は、ストアありとなしの両方で `E1011` `symlink_not_followed`） |
| 2. 比較が読んだ `.tzlib`（2 つ目の `leaf.tzlib` など）が `Project::archive_files` に入らないので、`build app --emit llvm -o app/vendor/b/leaf.tzlib` がその `.tzlib` を上書きできた | 比較が読んだ `.tzlib` を、両方の側のすべての深さで、その内容のパッケージの `LoadedPackage::archive_files` に入れる（走査がまだそのパッケージを読み込んでいなければ、読み込んだときに入れる）。`Project::input_files` がそれを守る | 同じテスト（2 つの `bridge.tzlib` と 2 つの `leaf.tzlib` のどれを `-o` にしても、ストアありとなしの両方で `E2003`。ファイルは変わらない） |

### トレインの統合のレビューで直したこと（2026-12-18）

統合したトレインの独立したレビューが、このコミットのコードに 1 件の不具合を見つけた（トレインの release ビルドで再現した）。`Main.tz` のないライブラリの `watch build <ライブラリ> --emit tzlib -o out.tzlib` は 1 回しか実行されず、ソースを書き換えても実行し直さなかった。`watch_main`（`src/main.rs`）が、`test` のときだけ、エントリなしで読み込む `Watcher` を作っていたためである。`Watcher` は、ライブラリをプログラムとして読み込んで `Main.tz` がないことで失敗し、その失敗が変わるのだけを待っていた。`--emit tzlib` の実行はパッケージをエントリなしで読み込むので、`build --emit tzlib` でも、`test` と同じにエントリなしで読み込む `Watcher` を作るようにした。テストは `tests/watch.mjs` の 7c（`Main.tz` のないライブラリの `watch build lib --emit tzlib -o out/lib.tzlib` で、`One.tz` を書き換えると 2 回目が実行され、`out/lib.tzlib` が新しい本文を持つ）で、修正の前のコンパイラでは「no run 2 after 60 s」で失敗することを確かめた。文書は、`docs/architecture/02-build-cache-and-platform.md` の「watch（PB06）」に書いた。

### CI（PR #339）で直したこと（2026-12-18）

PR #339 の CI（head `cdb26904`）で、このコミットの 2 つのテストが、Windows の 2 つのホスト（`windows.yml` の win32-x64 と win32-arm64）だけで失敗した。どちらもテストの前提の誤りで、コンパイラのコードは変えていない。`.tzlib` の中のファイルのパスは、読み込み（`load_from_root_with`）でもストアへの展開（`Archive::materialize_in_store`）でも、`/` で区切った名前を部分ごとに `Path::join` でつないで作られ、ディレクトリのパッケージと同じ区切り文字になる。

| テスト | 原因 | 対応 |
| --- | --- | --- |
| `watch::tests::a_tzlib_that_is_read_in_memory_is_not_watched` | 最初の観測は `Watcher::new` に渡したルートの綴りのまま走査し、読み込みの後の走査は `fs::canonicalize` したルートで行う。綴りが違うと、最初の走査ですべてのファイルが増えたと判定される（[GA36](../GA36-watch-runs-twice-for-a-manifest-project-given-by-a-relative-path.md) と同じ仕組み）。テストは `TemporaryDirectory`（`cache::real_path`）の綴りを渡していて、Windows ではそれが `fs::canonicalize` の綴り（`\\?\` 付き）と違う。macOS でも、親にシンボリックリンクを含む綴りを渡すと、同じ表明で失敗した | テストが、読み込みと同じ綴り（`fs::canonicalize`）のルートを `Watcher::new` に渡す（E31 の `a_source_of_another_target_is_watched` と同じ）。macOS と Linux では `cache::real_path` と同じ綴りなので、テストの内容は変わらない |
| `packages::check_doc_audit_and_api_diff_take_a_tzlib` | `audit` の報告の場所は、どのホストでも、パッケージのルートからの `/` 区切りのパスである（`SourceInfo::path`。Wave 5 より前から同じで、ディレクトリのパッケージも同じ）。テストが Windows では `Shapes\Area.tz` を期待していた。失敗したのは 1 つ目の環境（ストアあり）で、ルートの `.tzlib` はどちらの環境でも展開せずに読むので、2 つ目の環境も同じ報告になる | 期待を `Shapes/Area.tz` にし、2 つの環境の報告が同じことも確かめる。ディレクトリの依存と `.tzlib` の依存の監査の報告が同じこと（`tzlib_dependency_builds_as_the_package_directory_does`）は、Windows でも通っていた |

- Windows では、`\\?\` のない絶対パスを渡しても GA36 が起きる（GA36 の「影響」は、相対パスとシンボリックリンクを含むパスだけを挙げている）。
