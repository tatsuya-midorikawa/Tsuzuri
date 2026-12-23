# GC05: macOS で `TSUZURI_LINKER=lld` を設定すると、`--lto thin` のビルドと、IR が 192 KiB 以上のプログラムの既定のビルドが `E2002` で失敗する

| 項目 | 内容 |
| --- | --- |
| ID | GC05 |
| 分類 | 不具合（リンカーに渡す引数の誤り。正しいプログラムがビルドできない） |
| 優先度 | P2（リンカーに LLD を選ぶと、小さいプログラムはビルドでき、`Regex` を使う程度のプログラムは、オプションなしでも失敗する。環境変数を外せば避けられる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | PB13・PB43 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（オプションの組を列挙して見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（仕様と `README.md` が使えると書いている組を動かす） |
| 影響 | macOS で `TSUZURI_LINKER=lld` を設定した native の実行ファイルのビルド。Apple のリンカー、`--no-cache`、`--lto full` には影響しない |
| 主な影響ファイル | `src/driver.rs`（`thinlto_native_link_args`）, `tests/handoff_tools.mjs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現（`Main.tz`）: `ld64.lld`（LLD 23.1.8 で確かめました）を `PATH` に置いて実行します。

```text
def main :: unit -> i32 = \() ->
    match Regex.compile "^[a-z]+[0-9]$" with
    | Ok re -> do! IO.puts $"{Regex.is_match (ref re) "tea5"}"
    | Error e -> do! IO.puts e.message
    0
```

- 実際の結果:

```text
$ TSUZURI_LINKER=lld tsuzuri run Main.tz
Main.tz:1:1: error[E2002]: 'clang' failed (exit status: 1):
ld64.lld: error: unknown argument '--thinlto-cache-dir=<cache>/thinlto'
```

| `TSUZURI_LINKER=lld` のときのオプション | 結果 |
| --- | --- |
| なし（既定の `-O3`。自動で ThinLTO になる） | 上の `E2002` |
| `-O1`、`--lto full`、`--no-cache` | `true` |

`def main :: unit -> i32 = \() -> 21` だけのプログラムは、オプションなしならビルドできますが、`--lto thin` を付けると同じ誤りになります。診断の最後の案内（`needs LLD ... next to Clang or on PATH`）は、LLD が見つかっているので、原因と合いません。

- 期待する結果: Apple のリンカーと同じく `true` です。`README.md` は「`TSUZURI_LINKER=lld` は、ネイティブ実行ファイルと共有ライブラリの最終リンクに Clang へ `-fuse-ld=lld` を渡す opt-in」と書き、`tsuzuri build --help` は `ld64.lld` を挙げています。
- 原因: `thinlto_native_link_args`（`src/driver.rs` の 8988 行から。行番号は HEAD `53d32133` のもの）の、Mach-O で LLD を使う分岐（9032〜9042 行）が、ELF の LLD の書き方 `--thinlto-cache-dir=<dir>` を使っています。`ld64.lld --help` にあるのは、Apple のリンカーと同じ `-cache_path_lto <path>` と、`--thinlto-cache-policy=`・`--thinlto-jobs=` です。
- 原因の確認: この引数だけを `-Wl,-cache_path_lto,<dir>` に書き換える Clang のラッパーを使うと、`--lto thin` のビルドが成功し、`<cache>/thinlto/` に `llvmcache-*` のファイルができました。
- 見つけ方: LLD を使うオプションの組 26 通りを、Apple のリンカーの結果と比べました。モデルを使わないので、付録はありません。

## 進め方

1. Mach-O の分岐で、キャッシュのディレクトリは、LLD でも Apple のリンカーでも `-Wl,-cache_path_lto,<dir>` で渡します。`--thinlto-jobs` と `--thinlto-cache-policy` は、今のまま LLD だけに渡します。
2. Mach-O の引数を作る部分を、LLD かどうか・ジョブの数・キャッシュのディレクトリを受け取る関数に分け、`src/driver.rs` に単体テスト `mach_o_thinlto_link_args`（新規）を足します。今の関数は環境変数 `TSUZURI_LINKER` を直接読むので、そのままでは両方の場合を並列に走るテストで確かめられません。Apple のリンカーでは今と同じ引数、LLD では `-cache_path_lto` があり `--thinlto-cache-dir` がないことを確かめます。
3. `tests/handoff_tools.mjs` の LLD のテストは、`-O0` の小さいプログラムだけを使うので、この誤りを見つけられません。`haveLld` のときに、キャッシュを使う `--lto thin` のビルドと、上の `Main.tz` の既定のビルドを足します。

## 受け入れ条件

- [ ] macOS で `TSUZURI_LINKER=lld tsuzuri run Main.tz` が `true` を出力する。
- [ ] `TSUZURI_LINKER=lld` の `-O1 --lto thin` と `-O3 --lto thin` のビルドが成功し、`<cache>/thinlto/` にファイルができる。
- [ ] Apple のリンカー、ELF の LLD、Windows に渡す引数が、修正の前後で変わらない（Apple のリンカーは `cargo test --locked --lib mach_o_thinlto_link_args`、ELF と Windows は関数のほかの分岐に差分がないこと）。

## 対象外

- LLD と Apple のリンカーのリンク時間の比較。
- 同梱ツールチェーンのランチャー（`bundled_launcher`）の分岐。別の引数の組で、確かめていない。
