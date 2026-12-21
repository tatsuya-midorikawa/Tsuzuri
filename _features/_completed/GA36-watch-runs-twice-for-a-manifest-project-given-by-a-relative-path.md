# GA36: マニフェストのあるプロジェクトを相対パス（またはシンボリックリンクを含むパス。Windows では `\\?\` のない絶対パスでも）で `tsuzuri watch` に渡すと、起動の約 1 秒後に、ファイルを変えていないのに 2 回目の実行が始まる

| 項目 | 内容 |
| --- | --- |
| ID | GA36 |
| 分類 | 不具合（`tsuzuri watch`。変更のない実行が 1 回増える。Wave 5 より前からある問題） |
| 優先度 | P3（増えるのは起動の後の 1 回だけで、結果は 1 回目と同じ。macOS と Linux では、実パスの絶対パスを渡せば起きない。Windows では、`\\?\` で始まるパスを渡したときのほかは、起動のたびに起きる） |
| 規模 | S（`src/watch.rs` の `observe` の最初の観測のルートの綴り、単体テスト 1 つ、E28 の単体テストのルートの綴り、`tests/watch.mjs` の検査 1 つ） |
| 依存 | [PW05](../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md), ([E38](E38-api-diff-and-doc-read-only-the-host-target.md)) |
| 後続 | [GA39](GA39-watch-ignores-tzlib-inputs-and-reads-every-manifest-at-each-scan.md), [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md) |
| 関連 | [PB06](../_perfs/_completed/PB06-build-server.md)（`tsuzuri watch` の監視の仕組み）, [GA37](GA37-check-audit-and-fix-refuse-a-library-directory-without-main.md)・[GA39](GA39-watch-ignores-tzlib-inputs-and-reads-every-manifest-at-each-scan.md)（同じ `observe` を変える）, [E28](_completed/E28-tzlib-portable-package-archive.md)（「CI（PR #339）で直したこと」。Windows だけで失敗した単体テスト） |
| 親 | [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)（Wave 9。トレイン 1 の 4 番目のコミット） |
| 状態 | done |
| 起票 | 2026-12-17（Wave 5（PW05）の実装・レビューで見つけた問題。HEAD `f934cba6` と Wave 5 のトレイン）。2026-12-18 に、PR #339 の CI で見つけた Windows の形を足した |
| 承認 | 不要（変更のない実行をなくす修正。各実行の出力と終了コードは変えない） |
| 影響 | `tsuzuri watch check`・`build`・`test` に、`Tsuzuri.toml` のあるディレクトリ（またはその中のファイル）を、相対パスか、シンボリックリンクを含む絶対パス（macOS の `/tmp/...` など）で渡したとき。Windows では、`\\?\` のない絶対パス（`tsuzuri watch check C:\proj\app` など）で渡したときも |
| 主な影響ファイル | `src/watch.rs`, `tests/watch.mjs` |
| 再現 | 「現状」を参照 |

## 実装者向け早見

- **Wave 9 の子チケット**: Wave 9（親 [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)）が子チケットとして引き受ける（2026-12-17）。トレイン 1 の 4 番目のコミットにする（`GA41` → `GA37` → `E38` → `GA36` → `GA39` → `GA40` → `GA38` → `GA43` → `GA42`）。`_features/README.md`・`_perfs/README.md` の行の更新と、`docs/language.md`・`docs/architecture.md` の再合成は、トレインの最後のコミットにまとめる。
- 直すのは、`observe` の最初の観測が走査するルートの綴りだけです。監視の周期と比較の規則は変えません。

## 現状

- 再現（2026-12-17、macOS Arm64。`main` の release のコンパイラ `target/perf/PW05-base/tsuzuri` と、Wave 5 のトレインの E31 の dev ビルドで同じ結果）:

```sh
mkdir -p ga36/app
printf '[package]\nname = "app"\nversion = "0.1.0"\n' > ga36/app/Tsuzuri.toml
printf 'def main :: unit -> i32 = \\() ->\n    0\n' > ga36/app/Main.tz
tsuzuri watch check ga36/app --no-kg            # 3.5 秒で止める
```

```text
watch: run 1 finished with exit code 0
watch: run 2 finished with exit code 0
```

- 入力の形ごとの実行の回数（3.5 秒。ファイルは変えていない）:

| 入力 | 回数 |
| --- | --- |
| 相対パスのディレクトリ（マニフェストあり） | 2 |
| 相対パスの `Main.tz`（マニフェストあり） | 2 |
| 相対パスの `watch test`・`watch build`（マニフェストあり） | 2 |
| シンボリックリンクを含む絶対パス（マニフェストあり） | 2 |
| 実パスの絶対パス | 1 |
| 相対パスのディレクトリ（マニフェストなし） | 1 |

- 2 回目の後は、ファイルを変えない限り実行は増えません（5.5 秒で 2 回）。
- 原因（`src/watch.rs` の `observe`）: 最初の観測（`previous` が `None`）は、入力の綴りのままのディレクトリ（`project_directory`）をルートにして `discover` で走査し、結果を `Observation::discovered` に入れます。読み込みの後は、ルートを `project.manifests` の親と `root_package.root` に置き換えます。マニフェストのあるプロジェクトでは、これらは `load_from_root_with` が `fs::canonicalize` した実パスです。1 秒ごとの走査（`poll_with` の `scan`）は置き換えたルートで `discover` を呼び、綴りの違うパスの集合を `discovered` と比べるので、ファイルが増えたと判定して実行します。2 回目の観測からは前の観測のルートで走査するので、綴りがそろって止まります。マニフェストのないプロジェクトは、読み込みの後もルートが入力の綴りのまま（`roots.insert(directory)`）なので起きません。
- Windows では、`\\?\` のない絶対パス（`tsuzuri watch check C:\proj\app` など）を渡しても、起動の約 1 秒後に 2 回目の実行が始まります。Windows の `fs::canonicalize` は `\\?\` で始まる綴り（`\\?\C:\proj\app`）を返すので、実パスの絶対パスでも、最初の走査の綴り（渡したとおり）と読み込みの後の走査の綴りが違うためです。表の「実パスの絶対パス」の 1 回は、macOS の結果です。
  - 2026-12-18 に、PR #339 の CI で見つけました。E28 の単体テスト `watch::tests::a_tzlib_that_is_read_in_memory_is_not_watched` が、Windows の 2 つのホスト（`windows.yml` の win32-x64 と win32-arm64）だけで、変更なしを確かめる `poll` の表明で失敗しました。テストは `TemporaryDirectory` の綴り（`cache::real_path`。`\\?\` なし）のルートを渡していました。macOS でも、親にシンボリックリンクを含む綴りを渡すと、同じ表明で失敗します。Windows の `tsuzuri watch` そのものは、まだ実行していません。
  - このテストは今、`fs::canonicalize` したルートを渡して、この仕組みを避けています（[E28](_completed/E28-tzlib-portable-package-archive.md) の「CI（PR #339）で直したこと」）。

## 修正方針

1. 最初の観測でも、読み込みと同じ綴りのルートで走査する。`project_directory(input)` に `Tsuzuri.toml` があるときは、`fs::canonicalize` した実パスをルートと `project_root` にする（`load_from_root_with` が、パッケージがあるときだけ `canonicalize` するのと同じ条件）。`canonicalize` が失敗したときは今の綴りを使う（読み込みが同じ誤りを報告する）。Windows では、このルートは `\\?\` で始まる（読み込みのパスと同じ）。
2. 読み込みに失敗したときの `Observation`（`roots: vec![directory]`）にも、1 と同じルートを入れる。読み込みが直った後の観測で、同じ食い違いが起きないようにする。
3. マニフェストのないプロジェクトの綴りは変えない。読み込みのソースのパスと、読み込みの前に取る stamp の表のキーが、今と同じ綴りで一致するためである。

## 変えてはいけない意味

- 各実行の出力と終了コード、ファイルを保存したときの実行（`tests/watch.mjs` の既存の検査）。
- 読み込みの前に stamp を取る順序（読み込みの間の書き込みを見逃さない）。
- マニフェストのないプロジェクトの監視の動作。

## テスト計画

- `src/watch.rs` の単体テスト（Unix だけ）: 実ディレクトリへのシンボリックリンクを親に持つパス（`link/app`。入力そのものはリンクでない）で `Watcher::new` を作り、`DISCOVER_EVERY` 回の `poll` が変更なしを返すこと。相対パスは作業ディレクトリに依存し、テストのスレッドで変えられないので、シンボリックリンクで同じ綴りの違いを作る。修正を戻すと失敗することを確かめる。
- E28 の単体テスト `watch::tests::a_tzlib_that_is_read_in_memory_is_not_watched`（すべてのホスト）: ルートの `fs::canonicalize` を外し、`TemporaryDirectory` の綴りのまま通ることを確かめる。Windows では、この綴り（`\\?\` なし）が読み込みの綴りと違うので、修正を戻すと失敗する（macOS と Linux では同じ綴りなので失敗しない）。
- `tests/watch.mjs`: マニフェストのあるプロジェクトを `cwd` からの相対パスで `watch check` し、走査 2 回分（2.5 秒）待って実行が 1 回であること、その後の保存で 2 回目が始まること。Windows では、`\\?\` のない絶対パスでも同じ検査をする。時間の合否ではなく、実行の回数を検査する。
- `tests/watch.mjs` は `ci.yml` では走らず、`targets.yml`・`windows.yml` で走る（Wave 9 のトレイン 1 は `ci:full` で CI を回す）。足す検査は Windows でも走らせる（`process.platform` で飛ばさない）。macOS と Linux では起きない形が Windows にあるので、`windows.yml` の結果で確かめる。

## 受け入れ条件

- [x] 「現状」の表で 2 回だった入力と、Windows の `\\?\` のない絶対パスが、どれも 1 回になる（Windows は `windows.yml` の `tests/watch.mjs` で確かめる）。
- [x] 足したテストが通り、修正を戻すと失敗する。
- [x] `node tests/watch.mjs target/debug/tsuzuri` の既存の検査がすべて通る。

## 対象外

- `watch` が `.tzlib` の入力と依存を監視しないこと（[GA39](GA39-watch-ignores-tzlib-inputs-and-reads-every-manifest-at-each-scan.md)）。
- `Main.tz` のないライブラリのディレクトリの `watch check`（[GA37](GA37-check-audit-and-fix-refuse-a-library-directory-without-main.md)）。

## 実装と検証

- `src/watch.rs`: `observe` で、`directory.join("Tsuzuri.toml")` が存在するとき（`symlink_metadata`）のみ `fs::canonicalize(&directory).unwrap_or(directory)` をルートおよび `project_root`（失敗時の `Observation` を含む）に使う。マニフェストのないプロジェクトは変更なし。
- テスト: `src/watch.rs` の `a_tzlib_that_is_read_in_memory_is_not_watched` で `Watcher::new` の前の `fs::canonicalize` 回避を外し、`manifest_project_under_symlinked_parent_does_not_rerun_on_scan`（Unix）を追加。`tests/watch.mjs` に相対パス（Windows では非 verbatim 絶対パスも）のマニフェスト付きプロジェクトの検証を追加。
- 検証: `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --lib --bins -- -D warnings`、`cargo nextest run --locked --lib -E 'test(/^watch::/)'`、`cargo build --locked --bin tsuzuri && node tests/watch.mjs target/debug/tsuzuri` 通過。Windows の `\\?\` なし絶対パスは `windows.yml` で確認予定。
