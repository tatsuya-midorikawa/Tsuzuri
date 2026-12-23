# GB29: `@link` のライブラリ名だけを変えて `tsuzuri test` か `bench` を実行すると、前の名前でリンクした古い実行ファイルがキャッシュから実行される

| 項目 | 内容 |
| --- | --- |
| ID | GB29 |
| 分類 | 不具合（ビルドキャッシュ。キーの不足） |
| 優先度 | P3（`extern` を使い、名前だけを変えたときに限る。リンクできないソースのテストが合格する） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | PB12・W17・M20 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（キャッシュのキーに入る値をソースで調べ、名前だけを変えたプログラムで見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（キャッシュがない場合と同じ結果に直す修正） |
| 影響 | ネイティブの `tsuzuri test`（`-O0`・`-O3`・`--backend fast`）と `tsuzuri bench`。`@link("名前")` と `@link(framework = "名前")` |
| 主な影響ファイル | `src/test_runner.rs`（`compile_native_runner`）, `tests/test_runner.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
@link("m")
extern "cos" def c_cos :: f64 -> f64

test "cos" = assert (c_cos 0.0 == 1.0)

bench "cos" = Bench.of (\() -> c_cos 0.0)
```

- 実際の結果: 1 回実行してから、`@link("m")` を、存在しない `@link("no_such_library")` に書き換えます。2 回目も合格します（リンカーの警告は省きました）。

```text
$ tsuzuri test Main.tz
ok 1 - Main cos
$ sed -i.bak 's/"m"/"no_such_library"/' Main.tz
$ tsuzuri test Main.tz
ok 1 - Main cos
```

  `tsuzuri test` の `-O3`・`--backend fast` と、`tsuzuri bench` でも同じです。`@link(framework = "Foundation")` を `@link(framework = "NoSuch")` に変えたときも、`test` と `bench` は成功します。

- 期待する結果: 2 回目は、キャッシュが空のときと同じ次のエラー（`E2002`）で終わります。新しい空のディレクトリを `TSUZURI_CACHE_DIR` に指定すると、このエラーになります。同じ書き換えの後の `tsuzuri build`（`main` を足したもの）も、このエラーになります。

```text
ld: library 'no_such_library' not found
clang: error: linker command failed with exit code 1 (use -v to see invocation)
```

- 根拠: `docs/language/01-overview-and-declarations.md` の「リンク入力」に「Tsuzuri がリンクするネイティブ出力（`build --emit exe`・`shared`、`run`、`test`、`bench`）でリンク入力の後ろに `-l<名前>` または macOS の `-framework <名前>` が追加されます」とあります。

- 原因（行番号は HEAD `53d32133` のもの）: `compile_native_runner` は、`@link` の名前から `sys_libraries` と `sys_frameworks` を求めます（`src/test_runner.rs:1343-1346`）。しかし、キャッシュのキーに入れる `native_summary`（1420 行）に、この 2 つはありません。
  `runner_build_key` がほかにハッシュするのは、ランナーの IR、`links.paths`（`src/cache.rs:1065`）、コンパイラとツール、環境変数です。`@link` の名前は IR に現れないので、名前だけを変えるとキーが同じになります。
  コマンドラインの `-l` は、`LinkInputs::is_cacheable`（`src/driver.rs:149`）がキャッシュを止めるので、この誤りは起きません。
- 見つけ方: ソースを読み、上のプログラムで確かめました。キーの項目の抜けなので、モデルの付録はありません。

## 進め方

1. `compile_native_runner` の `native_summary` に、`sys_libraries` と `sys_frameworks` を足します（`:libs={sys_libraries:?}:frameworks={sys_frameworks:?}`）。どちらもこの行より前に、順序の決まった一覧として求めてあります。キャッシュを止める案は、W17 の D5（`@link` ではビルドキャッシュを止めない）に反するので採りません。D5 は、`@link` の名前がソースと IR に入っていてキーに含まれることを理由にしていますが、ランナーのキーはソースを含まず、IR にも名前がないので、この手順で足します。名前ごとにキーが分かれるので、名前を変えると必ずリンクし直されます【推定】。
2. 回帰テストを `tests/test_runner.rs` に足します（Unix だけ）。1 つのキャッシュディレクトリで、上のプログラムの `test` と `bench` を実行し、名前を `no_such_library` に変えて、どちらも `E2002` になることを確かめます。名前を `m` に戻すと、また成功します。

## 受け入れ条件

- [ ] 上の手順の 2 回目の `tsuzuri test Main.tz` が `E2002` で終わる。`tsuzuri test` の `-O3`・`--backend fast` と、`tsuzuri bench Main.tz` でも同じである。
- [ ] macOS で、`@link(framework = "Foundation")` を `@link(framework = "NoSuch")` に変えた後の `test` と `bench` が `E2002` で終わる。
- [ ] ソースを変えずに `tsuzuri test Main.tz` を 2 回実行すると、2 回目は Clang のリンクが実行されない（`runner_caches_runtime_whole_binary_and_split_units_while_rerunning_tests` と同じく、`TSUZURI_CLANG` のラッパーの記録で確かめる）。
- [ ] `cargo nextest run --locked --test suite_tooling test_runner::` が通る。

## 対象外

- 名前が同じまま、ライブラリのファイルの内容だけが変わったときの古いキャッシュ。`tsuzuri build` にもある別の誤りなので、GD33 で直す。
