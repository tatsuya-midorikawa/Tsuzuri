# E28: 単一ファイルライブラリパッケージ `.tzlib`（Thin 正規化ソースアーカイブの出力・検証・ローカル参照・CLI 対応）

| 項目 | 内容 |
| --- | --- |
| ID | E28 |
| 優先度 | P2（ソースパッケージ方式の全機能を 100% 維持したまま、Git リポジトリなしでも単一ファイル `.tzlib` としてライブラリを検証・配布・ベンダリング可能にする） |
| 規模 | M |
| 依存 | [PW04](../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md), [E04](_completed/E04-packages.md), [E10](_completed/E10-package-registry.md), [E15](_completed/E15-trust-boundary-and-capabilities.md) |
| 後続 | [E29](E29-tzlib-distribution-registry-and-mvs.md), [E30](E30-package-series-isolation-and-scoped-deps.md), [PW05](../_perfs/PW05-wave5-package-distribution-and-target-conditional-sources.md) |
| 関連 | [E31](E31-manifest-target-sources-and-check-target.md), [G17](_completed/G17-incremental-compilation.md), [G19](_completed/G19-editions-compatibility.md) |
| 親 | [PW05](../_perfs/PW05-wave5-package-distribution-and-target-conditional-sources.md) |
| 状態 | todo |
| 起票 | 2026-12-16（HEAD `df74416d`） |
| 承認 | 確定（[GUIDE D-73](GUIDE.md#d-73-単一ファイルライブラリパッケージ-tzlib-とパッケージ系列別アイソレーションe28e30)：案A「正規化ソースアーカイブ型 Thin `.tzlib`」を採用） |
| 手本にする既存実装 | 内容ハッシュ計算: `src/package.rs` の `content_sha256`。バイナリヘッダー・LEB/固定幅読み書き・末尾 SHA-256 検証: `src/frontend_cache.rs` の `PACK_MAGIC`・`Sha256` と `src/package_summary.rs` の `HEADER_BYTES`・`CHECKSUM_BYTES`。安全なパッケージストア配置: `src/fetch.rs` の `download`・一時ディレクトリからの原子的 `rename`。`Main.tz` 不要のパッケージ解析: `src/driver/project.rs` の `load_for_tests_with_parallelism`・`load_for_docs_with_parallelism`・`load_for_api_with_parallelism` |
| 主な影響ファイル | `src/tzlib.rs`（新規）, `src/lib.rs`, `src/package.rs`, `src/driver.rs`, `src/driver/project.rs`, `src/main.rs`, `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`, `tests/packages.rs`, `tests/packages.mjs`, `docs/language/01-overview-and-declarations.md`, `docs/language/07-diagnostics.md`, `docs/architecture/02-build-cache-and-platform.md`, `docs/language.md`, `docs/architecture.md`, `README.md`, `_features/README.md`, `_features/GUIDE.md` |

## 実装者向け早見

- **Wave 5 の子チケット**: Wave 5（親 [PW05](../_perfs/PW05-wave5-package-distribution-and-target-conditional-sources.md)）が子チケットとして引き受ける（2026-12-17）。着手は [PW04](../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md) の完了の後で、Wave 5 のトレインの 1 番目のコミットにする（`E28` → `E29` → `E30` → `E31` → `E32`）。`docs/language.md`・`docs/architecture.md` の再合成と、`_features/README.md`・`_features/GUIDE.md` の更新は、`PW05` の締めくくりのコミットにまとめる。
- **ゴール**: パッケージを検証済みの単一ファイル `.tzlib`（Thin 正規化ソースアーカイブ）として出力（`tsuzuri build <input> --emit tzlib -o <name>.tzlib`）でき、`Tsuzuri.toml` の `[dependencies]` でローカル `.tzlib` ファイル（`foo = { path = "vendor/foo-1.0.0.tzlib" }`）を参照できるほか、`tsuzuri check`・`api-diff`・`doc`・`audit` が単体 `.tzlib` ファイルを直接入力に取れるようにする。
- **最重要の不変条件（Thin パッケージ原則）**: `.tzlib` には**ルートパッケージ自身の `Tsuzuri.toml` と正規化済み `.tz` / `.tt` / `.tc` ソースのみ**を格納し、依存パッケージの実体は一切同梱しない（依存関係は `Tsuzuri.toml` の `[dependencies]` メタデータとしてのみ保持する）。これにより後続の [E29](E29-tzlib-distribution-registry-and-mvs.md)（MVS 統合）と [E30](E30-package-series-isolation-and-scoped-deps.md)（系列別アイソレーション）で重複定義なしに解決できる。
- **外部クレート追加ゼロ**: `std` と既存の `crate::cache::Sha256` のみで実装する（圧縮クレート・`tar`・`zip` 等は追加しない）。

## 目的

Tsuzuri 向けのライブラリは、ジェネリクス（`'a`）や型クラス（`.tt`）の静的単相化、コンピュテーション式（`.tc`）の構文展開、所有権・借用検査、効果推論、および `[capabilities]` 権限検査をプログラム全体で実行するため、C ABI 共有ライブラリ（`--emit shared`）では表現力が制限される。一方、ディレクトリや Git リポジトリ単位でしかパッケージを受け渡しできない現状では、GitHub Releases アセットとしての単一ファイル配布、オフライン環境への持ち込み、社内アーティファクト置き場や `vendor/` ディレクトリへの単一ファイルベンダリングが行いにくい。

本チケットでは、[GUIDE D-73](GUIDE.md#d-73-単一ファイルライブラリパッケージ-tzlib-とパッケージ系列別アイソレーションe28e30) の第 1 段階として **「案A：正規化ソースアーカイブ型 Thin `.tzlib`」** を導入する。コンパイラのバージョンアップに対して前方互換性を保ち、全 5 ネイティブホスト＋`wasm32`/`wasm64`・全アロケータ・LTO・デバッグ情報・LSP ホバー/定義移動・`///` ドキュメントと **100% 同一の機能** を単一 `.tzlib` ファイルで提供する。

## 着手条件と停止条件

### 着手条件

- [E04](_completed/E04-packages.md)・[E10](_completed/E10-package-registry.md)・[E15](_completed/E15-trust-boundary-and-capabilities.md) が完了していること（`_features/_completed/` で確認済み）。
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

- [E04](_completed/E04-packages.md) / [E10](_completed/E10-package-registry.md): `package::parse_manifest`、`package::content_sha256`、`driver::load_packages`。
- [E15](_completed/E15-trust-boundary-and-capabilities.md): `capabilities::Policy::build`、`tsuzuri audit`。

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
  - アーカイブ最大サイズ: `64 MiB`（超過は `E1017` `tzlib_too_large`）。`Tsuzuri.toml` は `1 MiB` 以下、各ソースは `MAX_SOURCE_BYTES`（`1 MiB`）以下、ソース数は `1 ..= 4,096`。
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

- **D1（確定：[GUIDE D-73](GUIDE.md#d-73-単一ファイルライブラリパッケージ-tzlib-とパッケージ系列別アイソレーションe28e30)）**: `.tzlib` の内部表現は **案A（正規化ソースアーカイブ型 Thin パッケージ）** とする。コンパイラの内部 AST・メモリ配置最適化が進化しても過去の `.tzlib` が壊れず、ソースパッケージ方式と 100% 同一の言語機能・マルチターゲット出力・デバッグ情報を維持するため。
- **D2（確定）**: ローカル `.tzlib` 参照は新キーを増やさず既存の `path = "vendor/foo.tzlib"` を拡張して受理する（リモート URL 参照は [E29](E29-tzlib-distribution-registry-and-mvs.md) で導入）。

## 受け入れ条件

- [ ] `tsuzuri build <pkg> --emit tzlib -o <pkg>.tzlib` がパッケージを検証したうえで決定論的な Thin `.tzlib` を出力し、CRLF/LF の違いによらず全ホストでバイト一致する。
- [ ] `[dependencies]` の `path = ".../*.tzlib"` でジェネリクス・型クラス（`.tt`）・計算式（`.tc`）・`const def`・`[capabilities]` を含むライブラリをソースパッケージと同一の意味・同一の生成 IR で利用できる。
- [ ] `tsuzuri check`・`api-diff`・`doc`・`audit` が単体 `.tzlib` 入力を受け付け、破損ファイルや上限超過が安定した診断コード（`E2007` / `E1017`）で拒否される。
- [ ] `node scripts/check-pr-ready.mjs`、対象 Rust テスト、および Node E2E スイートがすべて通過している。

## 落とし穴

- TOC の `offset + length` 計算では必ず `u64::checked_add` を使い、細工された `.tzlib` で整数オーバーフローやスライスパニックを起こさないこと。
- ストア `<cache_root>/packages/tzlib/<sha256>/` へ展開する際は `BuildCache::evict` が触れない `packages/` 配下に置き、並列プロセスからの同時展開に対して一時ディレクトリ＋原子的 `rename` で競合安全にすること（`src/fetch.rs` の `download.commit` と同じ形にする）。

## 対象外

- HTTPS / `file:///` URL からの `.tzlib` 取得、レジストリインデックスでの `.tzlib` 公開、および複数 `.tzlib` 間の MVS バージョン統合（[E29](E29-tzlib-distribution-registry-and-mvs.md) で実装）。
- 非互換メジャーバージョン（例: `1.x` と `2.x`）の同時ロードとパッケージ系列別アイソレーション（[E30](E30-package-series-isolation-and-scoped-deps.md) で実装）。
- ソースコードの難読化・暗号化や事前ネイティブオブジェクト同梱。
