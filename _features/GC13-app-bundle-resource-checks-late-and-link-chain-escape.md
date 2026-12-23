# GC13: `build --emit app` が `resources` のディレクトリの中の誤りをコンパイルとリンクの後まで報告せず、別のリンクを通って外へ出るシンボリックリンクはコピーしてしまう

| 項目 | 内容 |
| --- | --- |
| ID | GC13 |
| 分類 | 不具合（診断の時期と、入力の検査の漏れ） |
| 優先度 | P3（A は同じ誤りの報告が遅れるだけ。B は外のファイルの中身をコピーせず、外を指すリンクがバンドルに入るだけ） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | M15・M16 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（仕様どおりの時期に報告し、仕様が拒むと書いているリンクを拒む） |
| 影響 | macOS の `tsuzuri build --emit app` で、`[macos]` の `resources` か `embed` にディレクトリを書いたプロジェクト |
| 主な影響ファイル | `src/app_bundle.rs`（`build_app`、`copy_entry`、`copy_tree`、`link_stays_inside`）, `tests/macos_bundle.mjs` |
| 再現 | 「現状」を参照 |

## 現状

どちらの期待も、`docs/language/06-numerics-recursion-abi.md` の `resources`・`embed`・`icon` のコピーの説明が根拠です。行番号は HEAD `53d32133` のものです。実行では、署名を `TSUZURI_CODESIGN` に指定した何もしないスクリプトで置き換えました。

### A. ディレクトリの中の誤りが、リンクの後に報告される

- 再現: `Main.tz` は `def main :: unit -> i32 = \() -> 0` です。`[macos]` には `bundle_id = "dev.example.probe"` と `resources = ["assets"]` を書きます。`assets/hosts` は `/etc/hosts` へのシンボリックリンクです。存在しないライブラリを `-l` で渡すと、リンクが失敗するので、報告の順序が分かります（パスは省きました）。

```text
$ tsuzuri build . --emit app -l tz_no_such_library -o out/In.app
Main.tz:1:1: error[E2002]: 'clang' failed (exit status: 1):
$ tsuzuri build . --emit app -o out/In.app
Main.tz:1:1: error[E2001]: the symbolic link 'assets/hosts' points outside 'assets'; a bundle keeps only relative links that stay inside the copied directory
```

- 期待する結果: どちらのコマンドでも、下の `E2001` が出ます。仕様は「入力の誤りは、実行ファイルをビルドする前に報告します」と書いています。`assets` そのものがないときは、今も先に報告されます。
- 同じ原因のほかの形: どれも、リンクが失敗するビルドでは `E2002` だけになります。

| 入力 | リンクできるときの報告 |
| --- | --- |
| 読む権限のない `assets/a.txt` | `cannot read macOS bundle input 'assets/a.txt': Permission denied` |
| 名前付きパイプ `assets/pipe` | `'assets/pipe' is not a file, a directory or a symbolic link` |
| `resources = ["r1/É.txt", "r2/é.txt"]`（既定のボリュームでは同じ名前） | `cannot read macOS bundle input 'r2/é.txt': File exists`（原因が分からない） |
| 出力先が `assets/In.app` | `'assets' nests directories deeper than 64 levels`（原因が違う） |

- 原因: `Inputs::read`（`src/app_bundle.rs` の 517 行）は、各項目のメタデータだけを調べます。ディレクトリをたどり、ファイルを開き、リンクを検査するのは `copy_entry`（696 行）と `copy_tree`（706 行）で、`build_app` はこれを `build_bundle_executable` の後（1186 行と 1195 行）に呼びます。
  出力先が `assets` の中にあると、一時ディレクトリも `assets` の中にできるので、`copy_tree` は自分のコピーを 64 段までコピーし続けます。

### B. 別のリンクを通って外へ出るリンクがコピーされる

- 再現: プロジェクトの外の `res` を `resources = ["../res"]` で指定します（プロジェクトの中のディレクトリへのリンクは、モジュール探索が `E1011` で拒むためです）。

```text
$ mkdir -p res/d; echo outside > secret.txt; ln -s .. res/d/up
$ ln -s ../secret.txt res/leak; tsuzuri build proj --emit app -o out/Chain.app
proj/Main.tz:1:1: error[E2001]: the symbolic link '../res/leak' points outside '../res'; a bundle keeps only relative links that stay inside the copied directory
$ ln -sfn d/up/../secret.txt res/leak; cat res/leak
outside
$ tsuzuri build proj --emit app -o out/Chain.app; echo $?
0
```

2 つの `leak` は同じ `secret.txt` を指しますが、2 つ目はコピーされます。バンドルの中の `leak` は、`Contents/Resources/res` の外の `Contents/Resources/secret.txt` を指します。

- 期待する結果: 2 つ目も `E2001` です。仕様は「ディレクトリの中のシンボリックリンクは、相対で、コピー対象ディレクトリの外へ出ないものだけを同じリンクとしてコピーし、それ以外は `E2001`（`macos_bundle_input_invalid`）です」と書いています。
- 原因: `link_stays_inside`（675〜692 行）は、名前を 1 段下、`..` を 1 段上として数えるだけで、名前がリンクかどうかを見ません。`d/up` は `res` そのものなのに、2 段下として数えます。
- 見つけ方: この規則と POSIX のパス解決を Lean 4 で書き、リンク 2 つの組を、リンクの置き場所ごとに 17,940 組ずつ比べました。`res` の直下では 147 組、`res/d` では 27 組が、受理されるのに外へ出ます。途中にリンクのない組に、外へ出るものはありませんでした。A は実行で見つけました。

## 進め方

1. `build_app` で、`resources` と `embed` のコピーを `build_bundle_executable` の前に移します。一時ディレクトリを作った直後に、`Contents/Resources` と `Contents/Frameworks` を組み立てます。`Info.plist`・実行ファイル・署名の順序は変えません。検査だけの走査を別に足すと、検査とコピーの規則が 2 か所に分かれるので、既定案にはしません。
   - 【推定】コンパイルかリンクが失敗するビルドでは、コピーの時間が無駄になる。型検査の誤りはこの前に出るので、影響するのはリンクの失敗だけである。
2. 出力先か一時ディレクトリが、`resources` か `embed` のディレクトリの中にあるときは、一時ディレクトリを作る前に `E2003`（`output_overwrites_input`）にします。この形は今も必ず失敗するので、受理されるプロジェクトは減りません。比べ方は `macos_input_holds` と同じです。`build_app` は、その前に `create_dir_all` で出力先の親ディレクトリを作ります。親がまだないときも `assets` の中に何も残らないように、存在する一番近い親を解決して、作る前に比べます。
3. 同じ名前へのコピー（`AlreadyExists`）は、`E2001`（`macos_bundle_input_invalid`）で、2 つの入力が出力先のボリュームでは同じ名前になると報告します。
4. `link_stays_inside` に、コピー元のディレクトリの根を渡します。リンクの先を 1 成分ずつたどり、成分がリンクならその先もたどり、1 度でも根の外へ出るか絶対パスになれば `false` を返します。存在しない成分から後は、今と同じく段数で数えます。たどるリンクは 32 個までとし、超えたら（循環）根の外へは出ないので `true` を返します。
   「途中の成分がリンクなら拒む」という規則は使いません。framework の `Foo -> Versions/Current/Foo` は、途中の `Current` がリンクです。
5. 単体テスト `links_stay_inside_the_copied_tree` を、実際のディレクトリを使う形に変えて B の例を足し、`tests/macos_bundle.mjs` の E3 と E10 に A の表の形を足します。

## 受け入れ条件

- [ ] `-l tz_no_such_library` を付けたビルドで、`/etc/hosts` へのリンク、読めないファイル、名前付きパイプ、`É.txt` と `é.txt` の 4 つが、どれも `E2002` ではなく `E2001` になる。
- [ ] `É.txt` と `é.txt` の誤りの文が、両方の入力のパスを含む。
- [ ] 出力先が `assets/In.app` のビルドと、`assets/new/In.app`（`new` はまだない）のビルドが `E2003` になり、`assets` に何も残らない。
- [ ] B の 2 つ目の `leak` が、1 つ目と同じ `E2001` になる。
- [ ] `Versions/Current -> A` と `Foo -> Versions/Current/Foo` を持つ framework を `embed` に書いたビルドが、今と同じく成功する（`node tests/macos_bundle.mjs target/debug/tsuzuri --stage bundle`）。

## 対象外

- `-o ..app` の `cannot place executable` という分かりにくい誤り。出力の名前の誤りで、入力の検査ではない。
