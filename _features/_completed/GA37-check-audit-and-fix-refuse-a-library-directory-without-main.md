# GA37: `Main.tz` のないライブラリのディレクトリを `tsuzuri check`・`audit`・`fix` に渡すと、`E2001`（cannot inspect source '…/Main.tz'）になる（`test`・`doc`・`api-diff` と、同じパッケージの `.tzlib` は通る）

| 項目 | 内容 |
| --- | --- |
| ID | GA37 |
| 分類 | 不具合（CLI。ライブラリのパッケージを検査できない。Wave 5 より前からある問題） |
| 優先度 | P2（ライブラリの作者が最初に使う `check <dir>` と、権限を確かめる `audit <dir>` が使えない。回避は、型検査も行う `test <dir>` か、`--emit tzlib` で作った `.tzlib` の `check`。誤った結果は出さない） |
| 規模 | S〜M（読み込み方を選ぶ関数 1 つと、それを使う 4 か所、テスト、文書） |
| 依存 | [PW05](../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md), ([GA41](GA41-tzlib-download-limit-depends-on-curl-and-fetch-has-no-time-limit.md)) |
| 後続 | [E38](E38-api-diff-and-doc-read-only-the-host-target.md), [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md) |
| 関連 | [E28](_completed/E28-tzlib-portable-package-archive.md)（`.tzlib` の入力と `--emit tzlib` は入口なしで読み込む）, [E31](_completed/E31-manifest-target-sources-and-check-target.md)（`check --target`・`audit --target`）, [E35](E35-dependency-orphan-rule-when-packaging.md)（ライブラリのディレクトリの `check` に依存パッケージのインスタンスの規則を使わない理由）, [E38](E38-api-diff-and-doc-read-only-the-host-target.md)（同じ読み込みの関数に、`api-diff`・`doc` のターゲットを渡す） |
| 親 | [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)（Wave 9。トレイン 1 の 2 番目のコミット） |
| 状態 | done |
| 起票 | 2026-12-17（Wave 5（PW05）の実装・レビューで見つけた問題。HEAD `f934cba6` と Wave 5 のトレイン） |
| 承認 | 不要（今 `E2001` で止まる入力を、`test`・`doc` と同じ読み込みで検査する。`Main.tz` のあるディレクトリと、マニフェストのないディレクトリの動作は変えない） |
| 影響 | `Tsuzuri.toml` があり `Main.tz` がないディレクトリを、`check`・`audit`・`fix`・`watch check` に渡すとき |
| 主な影響ファイル | `src/main.rs`, `src/watch.rs`, `src/driver/project.rs`, `tests/packages.rs`, `docs/language/01-overview-and-declarations.md` |
| 再現 | 「現状」を参照 |

## 実装者向け早見

- **Wave 9 の子チケット**: Wave 9（親 [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)）が子チケットとして引き受ける（2026-12-17）。トレイン 1 の 2 番目のコミットにする（`GA41` → `GA37` → `E38` → `GA36` → `GA39` → `GA40` → `GA38` → `GA43` → `GA42`）。`_features/README.md`・`_perfs/README.md` の行の更新と、`docs/language.md`・`docs/architecture.md` の再合成は、トレインの最後のコミットにまとめる。
- 入口なしで読み込む条件を 1 つの関数にまとめ、`check`・`audit`・`fix`・`watch check` がそれを使います。`build`・`run` は変えません。

## 現状

- 再現（2026-12-17、macOS Arm64。`main` の release のコンパイラ `target/perf/PW05-base/tsuzuri` と、Wave 5 のトレインの E31 の dev ビルド）:

```sh
mkdir -p lib
printf '[package]\nname = "geometry"\nversion = "1.0.0"\n' > lib/Tsuzuri.toml
printf 'def area :: i64 -> i64 -> i64 = \\w h -> w * h\n' > lib/Shapes.tz
tsuzuri check lib --no-kg
```

```text
lib/Main.tz:1:1: error[E2001]: cannot inspect source 'lib/Main.tz': No such file or directory (os error 2)
```

| コマンド | `main` | Wave 5（E31 のビルド） |
| --- | --- | --- |
| `check lib`（`--no-kg` を含む） | `E2001` | `E2001`（`--target wasm32` も同じ） |
| `audit lib` | `E2001` | `E2001`（`--target wasm32` も同じ） |
| `fix lib` | `E2001` | `E2001` |
| `test lib`・`bench lib` | 通る | 通る |
| `doc lib -o out`・`api-diff lib lib`・`fmt --check lib` | 通る | 通る |
| `build lib --emit tzlib` | （なし） | 通る |
| 同じパッケージの `.tzlib` の `check`・`audit` | （なし） | 通る |
| `build lib`・`run lib` | `E2001` | `E2001`（入口が要るので、変えない） |

- 原因: `cli`（`src/main.rs`）は、`test`・`bench`・`doc` と、入力が `.tzlib` のときと `--emit tzlib` のとき（E28）だけ入口なしで読み込みます（`AnalysisKind::Tests`・`Docs`。`Project::load_without_entry_with`）。`check` は、ほかの場合は `AnalysisKind::Program`（ディレクトリなら `Main.tz` を読む）を使います。`audit_command`（E31 では入力が `.tzlib` のときだけ `Tests`）と `fix_command`（`Project::load_with_parallelism`）も同じです。`watch check` の `observe`（`src/watch.rs`）も `Program` で読むので、`cli` だけを直すと、ライブラリのディレクトリの監視は読み込みの失敗の監視のままになります。

## 修正方針

1. 入口なしで読み込む条件を 1 つの関数にする（`src/driver/project.rs`。たとえば `AnalysisKind` を入力とコマンドから選ぶ関数）。`check`・`audit`・`fix` は、入力が `Tsuzuri.toml` を持ち `Main.tz` を持たないディレクトリのとき、`AnalysisKind::Tests` で読み込む（D1）。`.tzlib` の入力と `--emit tzlib` の今の条件も、この関数へ移す。
2. `cli`・`audit_command`・`fix_command`・`watch::observe` が、この関数で読み込み方を決める。解析は、`check pkg.tzlib`（E28）と同じ経路を使う。
3. 知識グラフの既定の書き出しは、マニフェストのあるディレクトリの `check` と同じ規則にする（`kg::settings`。入力が `.tzlib` のときだけ書かない今の規則は変えない）。
4. `build`・`run` と、入口が要る `--emit` の出力は、今のとおり `E2001` にする。

## 変えてはいけない意味

- `Main.tz` のあるディレクトリの `check`・`audit`・`fix` の結果（診断、知識グラフ、キャッシュの鍵）。
- マニフェストのないディレクトリの動作（`Main.tz` がなければ `E2001`）。
- `test`・`doc`・`api-diff`・`.tzlib` の入力の動作。

## テスト計画

- `tests/packages.rs`: ライブラリのディレクトリで、`check`・`check --no-kg`・`check --target wasm32`・`audit`・`audit --json`・`fix` が終了コード 0 で終わること。型エラーを入れたライブラリで、そのファイルの位置の `E1003` が出ること（ソースを本当に検査していることの確認）。`build`・`run` と、マニフェストも `Main.tz` もないディレクトリの `check` が、今のとおり `E2001` になること。
- `src/watch.rs` の単体テスト: ライブラリのディレクトリの `Watcher`（`tests` が偽）がソースを監視し、保存を変更として見つけること（`tests_read_the_project_without_an_entry` の隣に置く）。

## 受け入れ条件

- [x] `check`・`audit`・`fix`（`--target` を含む）が、`Main.tz` のないライブラリのディレクトリを検査し、エラーのないパッケージで終了コード 0 を返し、エラーのあるパッケージでそのファイルの位置の診断を出す。
- [x] `watch check <ライブラリのディレクトリ>` が、ソースの保存で再実行する。
- [x] `build`・`run` と、マニフェストのないディレクトリの動作が変わらない。
- [x] `docs/language/01-overview-and-declarations.md` の `check`・`audit` の入力の説明と、Tsuzuri-Reference の `docs/compiler/cli.md` が同じ内容になっている。（注: 本章ソース `docs/language/01-overview-and-declarations.md` を更新済み。`Tsuzuri-Reference` の同期は統合後の別 PR / 作業で実施）

## 落とし穴

- `tsuzuri serve` が動いているときの `check` は、サーバーへ転送される（`server::request`）。サーバーの側の読み込みも同じ関数を通ることを確かめる。
- `fix` は、読み込んだソースを書き換える。入口なしで読み込んだプロジェクトでも、書き換えの対象はルートのパッケージのソースだけであることを確かめる。

## 対象外

- マニフェストのない、`Main.tz` のないディレクトリの `check`（D1）。
- ライブラリのディレクトリの `check` に、依存パッケージのインスタンスの規則を使うこと（[E35](E35-dependency-orphan-rule-when-packaging.md) の D1）。

## 決定事項

- **D1**（委任で決定。既定案）: 入口なしで読み込むのは、`Tsuzuri.toml` があり `Main.tz` がないディレクトリだけにする。理由: マニフェストのあるディレクトリはパッケージで、入口がないことはライブラリであることを示す。マニフェストのないディレクトリで `Main.tz` がないときは、パスの書き誤りのことが多く、今の `E2001` のほうが原因を示す。別案: `test` と同じく、どのディレクトリも入口なしで読む。

## 実装と検証

- `src/driver/project.rs`: `Project::analysis_kind_for_check(input, emit_tzlib)` を追加し、`.tzlib`・`--emit tzlib`・`Tsuzuri.toml` があり `Main.tz` が存在しないディレクトリに対して `AnalysisKind::Tests` を返すようにした。
- `src/main.rs`: `cli`（`Action::Check` のロードおよび `analyze_cached` 用 `kind`）、`audit_command`（ロードおよび `analyze_cached`）、`fix_command` で `Project::analysis_kind_for_check` を使用。`serve` は同じ `cli` を実行するため自動的に対応。`build`・`run` およびマニフェストのないディレクトリは従来どおり `AnalysisKind::Program`（`E2001`）。`fix.rs` は `project.dependency_package(file).is_some()` で依存パッケージの書き換えを除外済み。`kg::settings::is_project` は `Tsuzuri.toml` あり・非 `.tzlib` で `true` を返す。
- `src/watch.rs`: `observe` で `!tests` のときに `Project::analysis_kind_for_check(input, false)` を使用。
- テスト: `tests/packages.rs` に `check_audit_and_fix_accept_a_library_directory_without_main`、`src/watch.rs` に `library_directory_without_main_is_watched_without_tests_flag` を追加。
- 文書: `docs/language/01-overview-and-declarations.md` を更新。
- 検証: `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --lib --bins -- -D warnings`、`cargo nextest run --locked --lib -E 'test(/^watch::/)'`、`cargo nextest run --locked --test suite_tooling -E 'test(/^packages::/)'` 通過。
