# GA56: macOS の自動 ThinLTO のリンクが、一時ディレクトリ `thinlto-XXXXXX` を `$TMPDIR` に毎回残す

| 項目 | 内容 |
| --- | --- |
| ID | GA56 |
| 分類 | 不具合（ビルドの後始末。一時ファイルの残留） |
| 優先度 | P3（ビルドの結果は正しい。リンクのたびに 250 KB 前後が残り、開発機のディスクを使い続ける） |
| 規模 | S |
| 依存 | [PW06](../_perfs/_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) |
| 後続 | [PW11](../_perfs/PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md) |
| 関連 | [PB13](../_perfs/_completed/PB13-parallel-thinlto-and-lto-cache.md)（自動 ThinLTO と `-Wl,-cache_path_lto`）, [PB50](../_perfs/_completed/PB50-finer-thinlto-partitions-for-edit-rebuilds.md)（ThinLTO の分割） |
| 親 | [PW11](../_perfs/PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md) |
| 状態 | todo |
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

- [ ] macOS で、ThinLTO のリンクを含むビルドの前後で、`$TMPDIR` の `thinlto-*` の個数が増えない。
- [ ] 実行ファイルの内容、ビルドキャッシュのキー、診断が変わらない。
- [ ] `TMPDIR` を指定したビルドの後で、その `TMPDIR` に `thinlto-*` が残らない。

## 対象外

- すでに残っている `thinlto-*` の削除。
- ThinLTO の分割とキャッシュの規則（PB13・PB49・PB50 の範囲）。
