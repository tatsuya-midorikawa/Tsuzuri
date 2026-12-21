# GA40: 版の要求を持つ `.tzlib` を単体で検査するための `Tsuzuri.lock` を作る手段がない（`tsuzuri fetch pkg.tzlib` が `E2000`）。`lockfile_missing` の文は git の依存だけを挙げ、`.tzlib` の入力の `E2000` の文は `publish` を挙げない

| 項目 | 内容 |
| --- | --- |
| ID | GA40 |
| 分類 | 不具合（CLI の手段の欠落と、メッセージの誤り。E28・E29 の残り） |
| 優先度 | P3（回避は、`.tzlib` を作ったプロジェクトのディレクトリで検査するか、その `Tsuzuri.lock` を `.tzlib` の隣に写すこと。誤った結果は出さない） |
| 規模 | M（`fetch` の入力に `.tzlib` を足す、メッセージ 2 つ、テスト、文書） |
| 依存 | [PW05](../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md), ([GA39](GA39-watch-ignores-tzlib-inputs-and-reads-every-manifest-at-each-scan.md)) |
| 後続 | [GA38](GA38-fmt-and-package-hash-walks-ignore-nested-package-roots.md), [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md) |
| 関連 | [E28](_completed/E28-tzlib-portable-package-archive.md)（`.tzlib` の入力）, [E29](_completed/E29-tzlib-distribution-registry-and-mvs.md)（入力の `.tzlib` の lockfile。「残した制約」の 1・2・6 つ目）, [E10](_completed/E10-package-registry.md)（`tsuzuri fetch` と lockfile）, [GA41](GA41-tzlib-download-limit-depends-on-curl-and-fetch-has-no-time-limit.md)（同じ `src/fetch.rs` を変える） |
| 親 | [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)（Wave 9。トレイン 1 の 6 番目のコミット） |
| 状態 | done |
| 起票 | 2026-12-17（Wave 5（PW05）の実装・レビューで見つけた問題。HEAD `f934cba6` と Wave 5 のトレイン） |
| 承認 | 不要（`fetch` が新しい入力の形を受け付け、メッセージを直す。`Tsuzuri.lock` の形式と置き場所は変えない） |
| 影響 | registry の版の要求か `.tzlib` の URL 依存を持つ `.tzlib` を、`check`・`audit`・`doc`・`api-diff --effective`・`publish` に直接渡すとき。`lockfile_missing` の文は、git 以外の依存を持つすべてのプロジェクト |
| 主な影響ファイル | `src/main.rs`, `src/fetch.rs`, `src/driver/project.rs`, `tests/packages.rs`, `docs/language/01-overview-and-declarations.md`, `README.md`, `src/explain/codes/E2007.md` |
| 再現 | 「現状」を参照 |

## 実装者向け早見

- **Wave 9 の子チケット**: Wave 9（親 [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)）が子チケットとして引き受ける（2026-12-17）。トレイン 1 の 6 番目のコミットにする（`GA41` → `GA37` → `E38` → `GA36` → `GA39` → `GA40` → `GA38` → `GA43` → `GA42`）。`_features/README.md`・`_perfs/README.md` の行の更新と、`docs/language.md`・`docs/architecture.md` の再合成は、トレインの最後のコミットにまとめる。
- 入力の `.tzlib` の lockfile は、E29 のとおり `.tzlib` の隣の `Tsuzuri.lock` です（`lockfile_path`）。このチケットは置き場所を変えず、そこへ書く `fetch` を足します。

## 現状

- 再現（2026-12-17、macOS Arm64、Wave 5 のトレインの E31 の dev ビルド。registry は `file:///` の index の git リポジトリで、`common` 1.0.0 の `.tzlib` を登録した）:

```text
geometry/Tsuzuri.toml   [dependencies] common = { version = "1.0.0" }、[registry] index = "file:///…/index"
$ tsuzuri fetch geometry
$ tsuzuri build geometry --emit tzlib -o standalone/geometry.tzlib       # 通る
$ tsuzuri check standalone/geometry.tzlib
standalone/geometry.tzlib/Tsuzuri.toml:6:1: error[E2007]: Tsuzuri.lock is missing; run tsuzuri fetch to download git dependencies and record them
$ tsuzuri fetch standalone/geometry.tzlib
<command line>:1:1: error[E2000]: fetch requires a Tsuzuri.toml in the project directory      # 終了コード 2
$ tsuzuri build standalone/geometry.tzlib
standalone/geometry.tzlib:1:1: error[E2000]: a .tzlib is an input of check, doc, api-diff, and audit only; to build with it, name it in [dependencies] as { path = "..." }
$ tsuzuri publish common-1.0.0.tzlib --tzlib-url file:///…/common-1.0.0.tzlib   # 通る（index の項目を出す）
```

- `audit`・`doc` も同じ `E2007` になります。`run`・`test` も同じ `E2000` の文です。
- `lockfile_missing` の文は、registry の依存だけのアプリケーション（`main` の release のコンパイラでも同じ文）と、`.tzlib` の URL 依存（`{ tzlib = "file:///…", sha256 = "…" }`）を持つアプリケーションでも、「download git dependencies」です。E10 では registry のパッケージも git で取得していましたが、E29 から registry の版は `.tzlib` でも配布できます。
- 文の場所: `src/driver/project.rs`（`lockfile_missing`）、`src/main.rs`（`fetch` の `E2000` と、`.tzlib` の入力の `E2000`）。文を固定しているテスト（`tests/packages.rs`）: `offline_build_reads_store_and_detects_tampering`（git の依存の `lockfile_missing` の全文）、`fetch_cli_rejects_bad_arguments`（`fetch requires a Tsuzuri.toml in the project directory`。`Main.tz` のファイルと、マニフェストのないディレクトリ）、`check_doc_audit_and_api_diff_take_a_tzlib`（`a .tzlib is an input of check, doc, api-diff, and audit only`）。
- `--emit tzlib` の既定の出力先はプロジェクトのディレクトリ（`<dir>/<package_name>.tzlib`）なので、そこに置いたままの `.tzlib` は、プロジェクトの `Tsuzuri.lock` で検査できます。

## 修正方針

1. `tsuzuri fetch <pkg.tzlib>` を受け付ける。`.tzlib` を検証し（`Archive::read`）、そのマニフェストの依存を、プロジェクトのディレクトリと同じ規則（MVS、`.tzlib` の URL、ネットワークは `fetch` だけ）で解決して、`.tzlib` の隣の `Tsuzuri.lock`（`lockfile_path`）に書く。拒否する場合は D1 に従う。
2. `lockfile_missing` の文を、マニフェストが書く取得元に合わせる（D2）。git の依存だけのときは今の文のままにし、既存のテストの全文を保つ。
3. `.tzlib` の入力の `E2000` の文に `publish` を足す（`a .tzlib is an input of check, doc, api-diff, audit, and publish only; …`）。`check_doc_audit_and_api_diff_take_a_tzlib` の期待する文を合わせる（既存テストへの影響）。
4. `README.md` のコマンド書式（`tsuzuri fetch directory [--json]`）と `--help`、`docs/language/01-overview-and-declarations.md` の入力の `.tzlib` の lockfile の段落、`src/explain/codes/E2007.md` を合わせる。

## 変えてはいけない意味

- `Tsuzuri.lock` の形式と、入力の `.tzlib` が読む lockfile の場所（E29）。
- ネットワークに触れるのは `fetch` と `publish` だけであること。
- git の依存だけのプロジェクトの `lockfile_missing` の全文。

## テスト計画

- `tests/packages.rs`（registry は既存の `RegistryFixture`、取得は `file:///`。ネットワークを使わない）:
  - 「現状」の `standalone/geometry.tzlib` で、`fetch` が隣に `Tsuzuri.lock` を書き、その後の `check`・`audit`・`doc` が通ること。期待する lockfile は、テストに書いた文字列（`lock_json` の形）にする。
  - D1 の拒否の 2 つ（隣に `Tsuzuri.toml` がある、隣にほかの `.tzlib` があり lockfile が要る）が `E2000` になり、何も書かないこと。
  - `lockfile_missing` の文が、registry・`.tzlib` の URL・入力の `.tzlib` の 3 つで D2 の文になり、git だけのときは今の文のままであること。
  - `build`・`run`・`test`・`bench` の `E2000` の文に `publish` があること。

## 受け入れ条件

- [x] 版の要求を持つ `.tzlib` を、`tsuzuri fetch <file>` の後に単体で `check`・`audit`・`doc` できる。
- [x] `lockfile_missing` の文が、マニフェストの取得元を正しく挙げ、入力の `.tzlib` には `tsuzuri fetch <file>` を示す。
- [x] `.tzlib` の入力の `E2000` の文が `publish` を挙げる。
- [x] `README.md`・`--help`・言語仕様・Tsuzuri-Reference（`docs/compiler/cli.md`・`docs/modules/packages.md`）が同じ内容になっている（`node scripts/check-cli-docs.mjs` が通る）。（注: 本章ソース `docs/language/01-overview-and-declarations.md`・`README.md`・`--help`・`src/explain/codes/E2007.md` を更新済み。`docs/language.md` の再合成・`check-cli-docs.mjs`・`Tsuzuri-Reference` の同期は統合時に実施）

## 対象外

- `.tzlib` ごとに別の lockfile（`name.tzlib.lock` など）を置く形（D1 の別案）。
- 依存パッケージ（ルート以外）が `.tzlib` で名指ししたパッケージへの版の要求をまとめること（E29 の「残した制約」の 3 つ目）。

## 決定事項

- **D1**（委任で決定。既定案）: `fetch <pkg.tzlib>` は、`.tzlib` の隣に `Tsuzuri.toml` があるときと、隣にほかの `.tzlib` があってそのどれかが lockfile を要するとき（registry の版の要求か URL 依存を持つ）に、`E2000` で拒否して何も書かない。前者の lockfile はそのマニフェストのもので、`tsuzuri fetch <directory>` で作る。後者は、1 つの `Tsuzuri.lock` を複数の `.tzlib` が読むので、1 つの `.tzlib` の要求で書き直すと、ほかの `.tzlib` の検査が壊れる。別案: 同じディレクトリのすべての `.tzlib` の要求を 1 回の解決にまとめる（`read_lockfile` が要求より多い項目を受け付けるかを確かめる必要がある）。`.tzlib` ごとの lockfile を置く（E29 の置き場所の規則を変える）。
- **D2**（委任で決定。既定案）: `lockfile_missing` の文は、git の依存だけのときは今の文のままにする（既存のテストが全文を固定している）。git 以外の取得元を含むときは、マニフェストの依存の取得元を `git`・`registry`・`.tzlib url` の順に挙げる（例: `Tsuzuri.lock is missing; run tsuzuri fetch to download the registry and .tzlib url dependencies and record them`）。入力が `.tzlib` のときは、`run tsuzuri fetch <そのファイル> to …` とする。

## 実装と検証

- `src/fetch.rs`: `check_standalone_tzlib` を追加し、D1 の 2 条件（同一ディレクトリの `Tsuzuri.toml`、または他の `.tzlib` が共存しかついずれかが registry/`.tzlib url` 依存を持つ）を `E2000` で拒否。`fetch` で `crate::driver::lockfile_path(directory)` を使うように変更。
- `src/driver/project.rs`: `lockfile_path` を `pub(crate)` に変更し、`lockfile_missing_message` を追加（git のみは既存文を完全維持、その他は `git`・`registry`・`.tzlib url` の順、`.tzlib` 入力時は `tsuzuri fetch <file>` を案内）。
- `src/main.rs`: `fetch_dependencies` で `.tzlib` 入力を受理（`E2000` は終了コード 2）。`.tzlib` 入力の `E2000` メッセージと `--help` を更新。
- 文書: `README.md`（併せて E38 の `doc`/`api-diff` の `--target` も一覧へ反映）、`docs/language/01-overview-and-declarations.md`、`src/explain/codes/E2007.md` を更新。
- テスト: `tests/packages.rs` の `check_doc_audit_and_api_diff_take_a_tzlib` を更新し、`standalone_tzlib_fetch_and_lockfile_missing_messages` を追加。
- 検証: `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --lib --bins -- -D warnings`、`cargo nextest run --locked --test suite_tooling -E 'test(/^packages::/)'` 通過。
