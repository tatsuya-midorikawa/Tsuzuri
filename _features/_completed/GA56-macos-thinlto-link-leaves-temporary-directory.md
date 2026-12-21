# GA56: macOS の自動 ThinLTO のリンクが、一時ディレクトリ `thinlto-XXXXXX` を `$TMPDIR` に毎回残す

| 項目 | 内容 |
| --- | --- |
| ID | GA56 |
| 分類 | 不具合（ビルドの後始末。一時ファイルの残留） |
| 優先度 | P3（ビルドの結果は正しい。リンクのたびに 250 KB 前後が残り、開発機のディスクを使い続ける） |
| 規模 | S |
| 依存 | [PW06](../../_perfs/_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) |
| 後続 | [PW11](../../_perfs/_completed/PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md) |
| 関連 | [PB13](../../_perfs/_completed/PB13-parallel-thinlto-and-lto-cache.md)（自動 ThinLTO と `-Wl,-cache_path_lto`）, [PB50](../../_perfs/_completed/PB50-finer-thinlto-partitions-for-edit-rebuilds.md)（ThinLTO の分割） |
| 親 | [PW11](../../_perfs/_completed/PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md) |
| 状態 | done |
| 起票 | 2026-12-19（Wave 6 の計測の最中に、`$TMPDIR` の `thinlto-*` が 7,910 個（0.73 GB）あることに気づいた。後の調査で 28,976 個に増えていた。1 回のビルドで 1 個ずつ残ることと、`clang` のプロセスの環境変数 `TMPDIR` で残る場所を変えられることを、2026-12-19 に確かめた。独立レビューは未実施） |
| 承認 | 不要（`clang` の一時ファイルの置き場所だけを変える。出力は変えない） |
| 影響 | macOS で自動 ThinLTO を使うビルド（IR が大きく、codegen unit に分けて作る `-O1`〜`-O3`・`-Os`・`-Oz` の native 実行ファイル）。Linux と Windows では確認していません |
| 主な影響ファイル | `src/driver.rs`（native のリンカーを起動する箇所。`thinlto_native_link_args` を使う呼び出し元） |
| 再現 | 「現状」を参照 |

## 現状

- 計測機（macOS arm64、Apple の `ld` は `ld-27106.1`）の `$TMPDIR`（`/var/folders/…/T/`）に、2026-12-12 から `thinlto-XXXXXX` というディレクトリが 28,976 個たまっています。無作為に選んだ 193 個の平均は 247 KB で、全体は約 6.8 GB です。中身は `0.arm64.thinlto.o`、`1.arm64.thinlto.o` … で、リンク数が 2 のファイルがあります。
- 再現（`$TMPDIR` の `thinlto-*` の個数を、前後で `find "$TMPDIR" -maxdepth 1 -name 'thinlto-*' | wc -l` で数える）:
  1. 空のキャッシュ（`TSUZURI_CACHE_DIR`）で `tsuzuri build benchmarks/algorithm/regex/tsuzuri_fp -o out` を実行すると、1 個増えます。
  2. 同じキャッシュでもう一度実行すると、リンクが起きないので増えません。
  3. `def main :: unit -> i32 = \() -> 0` だけのプログラムは、ThinLTO を使わないので増えません。
- 実行中の `ld` の引数に `-object_path_lto /var/folders/…/T/thinlto-XXXXXX` があります。`clang` が `$TMPDIR` の下にこの名前を決めて、`ld` に渡しています。リンクの引数のほかの部分は `-O3 -flto=thin -Wl,-cache_path_lto,<cache>/thinlto` です（`src/driver.rs` の `-Wl,-cache_path_lto`）。`-Wl,-cache_path_lto` を外しても、`-Wl,-object_path_lto,<path>` を足しても、ディレクトリは 1 個できます。`clang` のプロセスだけ環境変数 `TMPDIR` を別のディレクトリにして実行すると、ディレクトリはそこにできました。`clang` の終了の直後（`tsuzuri` が何かを消す前）に、ディレクトリはもう残っています。
- 結果の実行ファイルは正しく、実行に影響はありません。

## 進め方

1. native のリンクで `clang` を起動するとき、ビルドの一時ディレクトリ（ビルドの最後に消すもの）を環境変数 `TMPDIR` として渡す。ThinLTO のキャッシュのパスは変えない。
2. Linux の `ld.lld`、Windows の `lld-link`、同梱ツールチェーンの `zig cc` でも、同じ名前のディレクトリが残らないかを確かめる。残る場合は、同じ方法で直す。
3. 前後で、実行ファイル、キャッシュのキー、診断が変わらないことを確かめる。

## 受け入れ条件

- [x] macOS で、ThinLTO のリンクを含むビルドの前後で、`$TMPDIR` の `thinlto-*` の個数が増えない。
- [x] 実行ファイルの内容、ビルドキャッシュのキー、診断が変わらない。
- [x] `TMPDIR` を指定したビルドの後で、その `TMPDIR` に `thinlto-*` が残らない。

## 対象外

- すでに残っている `thinlto-*` の削除。
- ThinLTO の分割とキャッシュの規則（PB13・PB49・PB50 の範囲）。

## 完了の記録（2026-12-21）

- `src/driver.rs`: `isolate_linker_tmp` を追加し、`thinlto_native_link_args` の 2 つの呼び出し元（通常実行ファイルのリンクと、`dwarf_sidecar` を伴う macOS デバッグ実行ファイルのリンク）で、`thinlto_args` が非空のときに `temporary.path.join("linker-tmp")` を作成してリンカープロセスの環境変数 `TMPDIR` に渡すように変更した。`-Wl,-cache_path_lto` / `--thinlto-cache-dir` およびキャッシュキーの入力は変更していない。`linker-tmp` はビルド完了・失敗のいずれでも `TemporaryDirectory::drop` で削除される。
- `tests/macos_link_inputs.mjs`: 隔離した `TMPDIR` と `TSUZURI_CACHE_DIR` で `benchmarks/algorithm/regex/tsuzuri_fp` を `--lto thin -O2` ビルドし、初回・キャッシュ再利用時の双方で `TMPDIR` に `thinlto-*` が残らないこと、キャッシュディレクトリ `<cache>/thinlto` が作られること、生成バイナリが実行可能（`rss dfa <sample> 0`）で診断とバイナリ内容が一致することを確認するテストケースを追加した。
- リンカー別の確認: `-object_path_lto` による `thinlto-XXXXXX` ディレクトリ生成は Apple `ld64` 固有であり、`thinlto_native_link_args` 上の Linux `ld.lld`、Windows `lld-link`、同梱ツールチェーン `zig cc`（`--thinlto-cache-dir` / `/lldltocache` 経路）はいずれも Apple `ld64` の `-object_path_lto` を使用しない（非 macOS 実機および同梱 `tsuzuri-clang` 未配置環境での実行確認は本セッションでは未実施）。
- 実測（macOS arm64、システム `clang`、`benchmarks/algorithm/regex/tsuzuri_fp` `-O3`）:
  - 修正前: `thinlto-*` 件数 `1`（`thinlto-5bacd0`）、出力 SHA-256 `79980341af1f12a392dad85abb607366dc942e4e88707f30d3e7152a0f20d587`、stderr 空、キャッシュキー `e754e80129d228bb0e191029a3ba2f974f817c0bbc53d54115feaa2b970fd1e3`。
  - 修正後: `thinlto-*` 件数 `0`（初回・キャッシュ再利用時とも `0`）、出力 SHA-256 `79980341af1f12a392dad85abb607366dc942e4e88707f30d3e7152a0f20d587`（完全一致）、実行確認 `rss dfa ... 0` 成功、stderr 空。キャッシュキーが `f3925f7e3aa35ac9f04d4b5beb07cfb76c3d28e46c3daac0909764f52b3c7845` へ変わったのはコンパイラバイナリ自体の SHA-256（`src/cache.rs` の `compiler_digest()`）を含むためで、`TMPDIR` やキャッシュキー規則の変更はない。
  - デバッグ経路（`-g --lto thin -O2` および `-g --lto thin -O2 --debug-map`）: 修正前後とも `thinlto-*` 件数 `0`、出力サイズ `219352` バイト・`.dwarf` `20638` バイト、既存の `dsymutil` 警告 2 行も同一。
- 検証: `cargo fmt --all -- --check`、`cargo test --locked --lib driver`（126 passed; 0 failed）、`cargo build`、`cargo clippy --workspace --lib --bins -- -D warnings`、`node tests/macos_link_inputs.mjs target/debug/tsuzuri` がすべて成功した。
