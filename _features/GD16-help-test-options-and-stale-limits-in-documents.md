# GD16: `tsuzuri --help` に `test` の `--doc` と `--allow-overflow` がなく、README に古い上限が、`E1008` の文に古い制限が残っている

| 項目 | 内容 |
| --- | --- |
| ID | GD16 |
| 分類 | 不具合（文書とヘルプ。後の変更が一部にしか反映されていない） |
| 優先度 | P3（コンパイラの動作は正しい。ヘルプを読んだ利用者がオプションを見つけられず、特殊化の上限と、コールバックに使える型を誤って理解する） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | G34・G35・A23・GA88・GC07・GB73 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（文書の文とコンパイラの動作を比べて見つけ、別の担当が再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（今の動作に説明を合わせるだけ） |
| 影響 | `tsuzuri --help`、`README.md`、コールバックの型の `E1008` |
| 主な影響ファイル | `src/main.rs`（`HELP`）, `src/check.rs`, `src/check/ffi_objc_com.rs`, `tests/ffi_extensions.rs`, `README.md`, `scripts/check-cli-docs.mjs`, `tests/check_cli_docs.mjs` |
| 再現 | 「現状」を参照 |

## 現状

行番号は HEAD `53d32133` のものです。

| 場所 | 今の文 | 実際の動作と確かめ方 | 直した文 |
| --- | --- | --- | --- |
| `src/main.rs` 52〜57 行（`HELP`） | `tsuzuri test` の説明に `--doc` がない | `tsuzuri --help \| grep -c -- '--doc'` は `0`。`tsuzuri test --doc` は、doc コメントの例を実行する。1069 行が受理し、`README.md` の 991 行と `docs/language/01-overview-and-declarations.md` の 209 行が説明している | 「進め方」1 |
| 同じ場所 | `tsuzuri test` の説明に `--allow-overflow` がない | `tsuzuri test` は、整数の演算が折り返したテストを失敗にし、`--allow-overflow` を付けると、警告を出して成功にする。1079 行が受理し、`README.md` の 1024 行が説明している | 「進め方」1 |
| `README.md` 344 行 | 「特殊化した関数（worker）の数には 1,024 個の予算があり」 | `src/call_specialization.rs` 3〜4 行の上限は、プログラム全体で 16,384 個、関数 1 つにつき 256 個 | 「特殊化した関数（worker）の数には、プログラム全体で 16,384 個、関数 1 つにつき 256 個の予算があり」 |
| `src/check.rs` 8219・8228・12527・13018 行と `src/check/ffi_objc_com.rs` 649 行（`E1008` の文） | コールバックの引数に「buffers, records and nested functions are not supported」 | `(ref [ubyte] -> unit)`、`@c_layout` のレコード `P` の `(P -> unit)`・`(ref P -> i32)`、`FnPtr<(P -> i32)>`・`FnPtr<(ref [ubyte] -> unit)>` は、どれも `tsuzuri check` が受理する（W26）。`docs/language/01-overview-and-declarations.md` の 901 行も、使えると書いている。拒否されるのは、文字列・`@c_layout` でないレコード・入れ子の関数 | 「進め方」3 |

- 原因: `scripts/check-cli-docs.mjs` は、`--help` にあるオプションが文書にあることだけを調べ、文書にあるオプションが `--help` にあることは調べません。上限と `E1008` の文を、実際の動作と比べる検査はありません。
- 見つけ方: モデルは使わず、文書の文を実行結果と比べました。付録はありません。

## 進め方

1. `HELP` の `tsuzuri test` の 1 つ目の形に `[--allow-overflow]` を足し、57 行の後に次の 2 行を足します。

```text
    tsuzuri test --doc directory|std [--list] [--filter TEXT] [--index N]... [--json] [-O0|-O1|-O2|-O3]
                             Run the examples in the doc comments instead of the tests
```

2. 表の `README.md` 344 行を直します。
3. `E1008` の 5 か所の文を、`… over scalar, unit, extern handle, '@c_layout' record and array slice types; strings, other records and nested functions are not supported` に変えます（`FnPtr` の文も、後半を同じにします）。`tests/ffi_extensions.rs` の 838 行の期待する文も変えます。
4. `scripts/check-cli-docs.mjs` の `checkCli` に、`README.md` のオプションの表（1009〜1051 行。行の先頭が `` | `- `` のもの）の 1 列目にある `--` のオプションが、すべて `--help` にあることの検査を足します。今、この検査に掛かるのは、`--doc` と `--allow-overflow` の 2 つだけです。`tests/check_cli_docs.mjs` に、足りないオプションを報告するテストを足します。
5. GB73 は、`tsuzuri explain` のページのオプションが `--help` にあることを確かめるテストを足し、`--doc` を例外の表に入れます。このチケットを先にマージすれば、その例外は要りません。後にマージするときは、例外を消します。

## 受け入れ条件

- [ ] `tsuzuri --help` の出力に `--doc` と `--allow-overflow` がある。
- [ ] `grep -n '1,024 個の予算' README.md` が 0 件になる。
- [ ] `grep -rn 'buffers, records' src tests` が 0 件になり、`cargo nextest run --locked --test suite_ffi ffi_extensions::` が通る。
- [ ] 手順 4 の検査が、今の `--help` では `--doc` と `--allow-overflow` を報告し、直した後は通る。
- [ ] `node scripts/check-cli-docs.mjs`、`node tests/check_cli_docs.mjs` が通る。

## 対象外

- 同じ上限を書いた、ほかの文書の文（`docs/language/` の 04 章など）。GC07 が直す。
- `TSUZURI_RANGE_FLAGS` の既定を `off` と書く文。GA88 が直す。GA88 も `scripts/check-cli-docs.mjs` と `tests/check_cli_docs.mjs` に別の検査を足す。
- `tsuzuri explain` のページの文（GB73）。
