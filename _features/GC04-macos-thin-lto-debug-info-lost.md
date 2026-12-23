# GC04: macOS で `-g --lto thin` を付けたビルドが成功しても、`.dwarf` と `.dSYM` に関数も行も 1 つも入らない

| 項目 | 内容 |
| --- | --- |
| ID | GC04 |
| 分類 | 不具合（デバッグ情報の消失） |
| 優先度 | P2（公開されている 2 つのオプションの組で、デバッガーもトラップの呼び出し履歴も使えなくなる。プログラムの動作は正しい。`--lto thin` を明示したときだけで、自動の ThinLTO は `-g` では選ばれない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | GA56・PB13・PB23 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（オプションの組を列挙して見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（仕様どおりの `.dwarf` を書く） |
| 影響 | macOS の native の `--emit exe`・`--emit app` と `tsuzuri run` の、`-O1`〜`-O3`・`-Os`・`-Oz` に `-g --lto thin` を付けたビルド。Linux と Windows では確かめていない |
| 主な影響ファイル | `src/driver.rs`（`thinlto_native_link_args`、`isolate_linker_tmp`、macOS の `-g` のリンク）, `tests/lto.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現（`Main.tz`）:

```text
def rec dig :: ref [i64] -> i64 -> i64 = \xs i ->
    if i > 6 then xs[i] else 1 + dig xs (i + 1)

def main :: Array<string> -> i32 = \args ->
    let xs = Array.init 5 (\i -> i + args.length)
    dig (ref xs) xs[0] as i32
```

- 実際の結果: どのビルドも終了コードは 0 です。`dwarfdump --debug-info app.dwarf` の `DW_TAG_subprogram` の数を数えました。

| オプション | 関数の数 | 実行ファイルの debug map（`N_OSO`） |
| --- | --- | --- |
| `-O1 -g`、`-O3 -g` | 3 | 一時ディレクトリの `module.o` |
| `-O1 -g --lto full` | 3 | 一時ディレクトリの `module.o` |
| `-O1 -g --lto thin`、`-O3 -g --lto thin` | 0 | 空の名前 |

`--lto thin` のときは、`dsymutil` の次の警告が出ます。原因も直し方も分かりません。`--emit app -g --lto thin` の `.dSYM` も、関数は 0 個です。

```text
warning: (arm64)   unable to open object file: No such file or directory
warning: no debug symbols in executable (-arch arm64)
```

`tsuzuri run -O1 -g` は、トラップの報告の後に `at Main.dig` を出しますが、`-O1 -g --lto thin` は出しません（`TSUZURI_LLVM_SYMBOLIZER` を設定して実行しました）。

- 期待する結果: `--lto thin` でも、`-g` だけのビルドと同じ関数が入ります。`docs/language/01-overview-and-declarations.md` は、「オプションなしの `-g` と同じく `dsymutil` を実行して `<出力>.dwarf` を書きます。該当するのは、`-O0` 以外（`--lto thin` の bitcode の unit を含む）」と書いています。
- 原因（行番号は HEAD `53d32133` のもの）: ThinLTO では、リンカーが bitcode から object を作り、その object の DWARF を `dsymutil` が読みます。`thinlto_native_link_args`（`src/driver.rs` の 8988 行から）の Mach-O の分岐は、object の置き場所を指定しません。Clang は `$TMPDIR/thinlto-XXXXXX` を作って使い、終わるときに消します。`dsymutil` が動くのはその後です（6723 行）。
  GA56 の `isolate_linker_tmp`（8969 行）は、この `TMPDIR` をビルドの一時ディレクトリの中に移しましたが、Clang が消すことは変わりません。
- 原因の確認: リンクの引数に `-Wl,-object_path_lto,<残しておくディレクトリ>` だけを足す、Clang のラッパーを使いました。関数の数は、`-O1` でも `-O3` でも 3 になります。`Regex.compile` を使うプログラム（最適化前の IR は 1,854,782 バイト）の `-O3 -g` では、`--lto full` が 135、ラッパーなしの `--lto thin` が 0、ラッパーありが 139 です。リンクのキャッシュ（`<cache>/thinlto/`）だけを残した 2 回目のビルドでも 139 でした。`TSUZURI_LINKER=lld` と `--no-cache` の組でも、同じ引数で 3 になりました。
- 見つけ方: `-g` と一緒に使えるオプションの組 181 通りをビルドし、関数の数を比べました。関数が消えたのは、`--lto thin` の native の実行ファイル 36 通りだけです。モデルを使わないので、付録はありません。

## 進め方

1. macOS の `-g` のリンク（6644 行の `thinlto_native_link_args` の後）で、`thinlto_args` が空でないとき、ビルドの一時ディレクトリに `lto-objects` を作り、`-Wl,-object_path_lto,<その絶対パス>` を足します。一時ディレクトリは `dsymutil` の後まで残るので、寿命は足ります。`-g` のないリンク（6363 行）には足しません。
   - 同梱ツールチェーンのランチャー（`bundled_launcher`）は、別の分岐で引数を作る。同じ引数を受け付けるかを先に確かめる。確かめていない。
2. `dsymutil` が終わった後、`.dwarf` に DWARF の項目が 1 つもなければ、成功にせずに誤りにする案もあります。関数が全部取り除かれた正しいプログラムを拒むおそれがあるので、既定案には入れません。
3. `tests/lto.rs` に、macOS だけで動くテストを足します。上の `Main.tz` を `-O1 -g --lto thin` でビルドし、`dwarfdump` の出力に `dig` と `main` があることを確かめます。

## 受け入れ条件

- [ ] `-O1`・`-O3` の `-g --lto thin` のビルドで、`app.dwarf` の `DW_TAG_subprogram` が 3 個になり、`dsymutil` の警告が出ない。
- [ ] 同じコマンドを、`--no-cache` を付けた場合と、`<cache>/thinlto/` だけが残る 2 回目のビルドで実行しても、同じ数になる。
- [ ] `tsuzuri run -O1 -g --lto thin` の報告に、`at Main.dig` が出る。
- [ ] `--emit app -g --lto thin` の `.dSYM` に、`-g` だけのときと同じ関数がある。
- [ ] ビルドの後に、出力先と `$TMPDIR` に新しいファイルが残らない（GA56）。
- [ ] `-g` のない `--lto thin` のリンクの引数が、修正の前後で変わらない。

## 対象外

- `--debug-map` と `--lto thin` の組で、キャッシュの object を直接参照すること。今と同じく `.dwarf` を書く。
