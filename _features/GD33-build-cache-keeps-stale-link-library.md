# GD33: `@link` で名前を指定したライブラリのファイルを新しい内容に置き換えても、`tsuzuri build`・`run`・`test` が、古いライブラリをリンクした実行ファイルをキャッシュから使う

| 項目 | 内容 |
| --- | --- |
| ID | GD33 |
| 分類 | 不具合（ビルドキャッシュ。キーの不足） |
| 優先度 | P3（`@link` で指定したライブラリを、リンカーの既定の探索先か `LIBRARY_PATH` のディレクトリで置き換えたときに限る。警告なしに古いコードが動き、`--no-cache` で避けられる） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | W17・M20・E12・PB12・PB17・PB38 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（キャッシュのキーに入る値をソースで調べ、ライブラリを置き換えるプログラムで見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（`@link` でビルドキャッシュを維持する W17 の D5 を変えずに、キャッシュがない場合と同じ結果に直す修正） |
| 影響 | ネイティブの `build`・`run`（`-O0`・`-O3`・`--backend fast`）と `test`。`bench` は、`test` と同じ関数でキーを作るので同じ【推定】。Linux と Windows は確かめていない |
| 主な影響ファイル | `src/driver.rs`（`lookup_pre_analysis_cache`、`build_complete`、新しい関数）, `src/cache.rs`（`build_key`、`runner_build_key`、`InputMemoRecord`）, `src/test_runner.rs`（`compile_native_runner`）, `tests/link_attribute.rs`, `docs/language/01-overview-and-declarations.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）と、ライブラリを作る `lib.sh`:

```text
@link("scale")
extern "scale_by" def scale_by :: i64 -> i64

def main :: unit -> i32 = \() ->
    do! IO.puts (scale_by 5)
    0

test "scale" = assert (scale_by 5 == 15)
```

```sh
mkdir -p lib
echo "long long scale_by(long long x) { return x * $1; }" > scale.c
cc -c scale.c -o scale.o && rm -f lib/libscale.a && ar rcs lib/libscale.a scale.o
```

- 実際の結果: 3 倍を返すライブラリでビルドしてから、同じパスのファイルを、7 倍を返すものに置き換えます。`LIBRARY_PATH` の値は、最後まで同じです（リンカーの警告とテストの集計の行は省きました）。

```text
$ export LIBRARY_PATH=$PWD/lib
$ sh lib.sh 3
$ tsuzuri build Main.tz -o app && ./app
15
$ tsuzuri run Main.tz
15
$ tsuzuri test Main.tz
ok 1 - Main scale
$ sh lib.sh 7
$ tsuzuri build Main.tz -o app && ./app
15
$ tsuzuri run Main.tz
15
$ tsuzuri test Main.tz
ok 1 - Main scale
$ tsuzuri run --no-cache Main.tz
35
```

  `app` を消してからビルドしても `15` です。`run -O0` と `run -O0 --backend fast` も、置き換える前の値を出します。
  共有ライブラリでは、起動できない実行ファイルになります。`libscale.dylib` のリンク先を `libscale.1.dylib` から `libscale.2.dylib` に変えて古いファイルを消すと、`run` は `dyld: Library not loaded: …libscale.1.dylib` と `E2005`（終了コード 1）で終わり、`build` は、起動できない実行ファイルを出力します。`run --no-cache` は動きます。

- 期待する結果: 置き換えた後の `build` と `run` のプログラムが `35` を出力し、`test` が `not ok 1 - Main scale` と `E2006` で失敗します。`build` と `run` に `--no-cache` を付けるか、新しい空のディレクトリを `TSUZURI_CACHE_DIR` に指定すると、この結果になります。
- 根拠: `tsuzuri-docs` の CLI のページの「ビルドキャッシュ機構」に「キャッシュの有無によって診断の順序・警告・生成コードの意味が変わることはありません。」とあります。
  `docs/language/01-overview-and-declarations.md` の「リンク入力」は、`-l` などのリンク入力について「ビルドキャッシュは外部ライブラリファイルの内容ハッシュを追跡できないため、リンク入力が指定されている間はビルドキャッシュの使用を安全に迂回します。」と書き、`@link` については「ビルドキャッシュは維持します」と書いています。`@link` のライブラリの内容が追跡されないことは、どちらの文書にもありません。W17 の D5 がキャッシュを維持する理由も「`@link` の名前はソースと IR に入っていて鍵が覆う」で、内容の変化には触れていません。

- 原因（行番号は HEAD `53d32133` のもの）: キャッシュを使ってよいかを決める `LinkInputs::is_cacheable`（`src/driver.rs:149`）は、コマンドラインとマニフェストのリンク入力だけを見ます。`@link` の名前は、解析の後に `system_libraries_from_symbols`（`src/driver.rs:398`）が求めてリンカーに渡しますが、リンカーが見つけるファイルの内容は、次の 3 つのキーのどれにも入りません。
  - ビルド全体のキー（`src/cache.rs:1339` の `build_key`）と、`test`・`bench` のキー（1025 行の `runner_build_key`）: ハッシュするのは `links.paths`（`--link` のファイル）の内容と、`LIBRARY_PATH` などの環境変数の文字列です。ディレクトリの中身は見ません。
  - 解析の前に引くキー（2129 行の `input_build_key`）: ソースの本文から作るので、`@link` の名前もまだ分かりません。このキーの記録（1919 行の `InputMemoRecord`）が見つかると、解析もリンクもせずに終わります。
- 見つけ方: ソースを読み、上のプログラムで確かめました。キーの項目の抜けなので、モデルの付録はありません。

## 進め方

1. `src/driver.rs` に、`@link` の名前の一覧から、リンカーが読む可能性のあるファイルのパスと内容のハッシュの一覧を返す関数を足します。
   - 探すディレクトリは、`LIBRARY_PATH`（Windows は `LIB`）の各ディレクトリと、リンカーの既定の探索先（macOS と Linux の `/usr/local/lib`、Linux の `/usr/lib`・`/lib`・`lib64`・multiarch のディレクトリ）です【推定。Linux の一覧は、CI の環境の `clang -v` の `-L` で確かめる】。macOS では、Apple の `/usr/bin/clang` が `-L/usr/local/lib` を足し、Homebrew の Clang は足しません（`-v` と `-Wl,-v` で確かめました）。
   - `TSUZURI_SYSROOT` を使うクロスビルドでは、`LIBRARY_PATH` のほかに、sysroot の中の同じディレクトリを探します。どちらの変数も、今は文字列だけがキーに入ります（`src/cache.rs` の `KEY_ENVIRONMENT`）。
   - 探すファイルは、`lib<名前>.dylib`・`.tbd`・`.so`・`.a`（Windows は `<名前>.lib`）です。シンボリックリンクは、リンク先のパスと内容をハッシュします。
   - 見つかった候補を全部入れます。リンカーが選ばないファイルが混ざっても、余分なミスが起きるだけで、古い結果は使われません。
   - SDK のライブラリと framework は対象にしません。その内容が変わるのは、OS か SDK を更新したときだけだからです。
2. `build_key` と `runner_build_key` に、この一覧を足します。到達した `@link` の名前がないときは何も足さず、今のキーを変えません。
3. `InputMemoRecord` に、名前とハッシュの一覧を足します。`lookup_pre_analysis_cache`（`src/driver.rs:3722`）は、記録を見つけたら一覧を計算し直し、違えばミスとして扱います。出力がそのまま残っているときに解析を省く経路（3839 行）にも、同じ検査を入れます。引いた後に記録を検査する形は、`--debug-map` の `src/driver/debug_map.rs`（`alive`）と同じです。
4. 次の 2 つの案は採りません。
   - `@link` に到達したらキャッシュを止める: W17 の D5 と上の仕様の文に反し、`@link` を使うプログラムのビルドが毎回最初からになります。
   - 読んだファイルをリンカーに出力させる: macOS の `ld` には `-dependency_info` がありますが、リンカーごとに形式が違い、Windows の `link.exe` に同じ機能があるかは確かめていません。
5. 回帰テストを `tests/link_attribute.rs` に足します（Unix だけ）。1 つのキャッシュディレクトリで上の手順を実行し、`build`・`run`・`test` が新しいライブラリの結果になることを確かめます。
6. 「リンク入力」の `@link` の文に、`LIBRARY_PATH` と既定の探索先のライブラリは内容の変化も検出されることを足し、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs` も同じ内容にします。

## 受け入れ条件

- [ ] 上の手順で、`sh lib.sh 7` の後の `build` と `run` のプログラムが `35` を出力し、`test` が `E2006` で失敗する。`run -O0` と `run -O0 --backend fast` も `35` を出力する。
- [ ] 共有ライブラリのリンク先を変えた後の `run` が、`--no-cache` と同じ結果になる。
- [ ] ライブラリを変えずに 2 回目の `build` を実行すると、Clang のリンクが実行されない。`tests/link_attribute.rs` の `link_attribute_keeps_the_build_cache` が、そのまま通る。
- [ ] `@link` のないプログラムでは、`LIBRARY_PATH` のディレクトリにあるライブラリを置き換えても、2 回目の `build` で Clang が実行されない。
- [ ] `cargo nextest run --locked --test suite_ffi link_attribute::` と `node tests/cache.mjs target/debug/tsuzuri` が通る。

## 対象外

- `@link` の名前を変えたときに、`test` と `bench` が古い実行ファイルを使う誤り。GB29 で直す。どちらも `compile_native_runner` のキーを変えるので、1 つずつマージする。
