# GD07: `--link answer.c` で渡した C のソースが読み込むヘッダーを変えても、`run`・`build`・`test` が変更前の実行ファイルをキャッシュから使う

| 項目 | 内容 |
| --- | --- |
| ID | GD07 |
| 分類 | 不具合（ビルドキャッシュ。内容だけでは結果が決まらないファイルをキーに使う） |
| 優先度 | P2（警告なしに古いコードが動く。仕様は C のソースではなくオブジェクトを渡すよう勧めていて、`--no-cache` で避けられる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | PB17・E12・GD33 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（別の不具合を確かめている途中で、実行で見つけた。起票のときに再現プログラムを作り直し、もう一度実行して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。リンク入力があるビルドのキャッシュを残し、仕様の文を実装に合わせる |
| 影響 | `--link` か `[native]` の `link` に、オブジェクトと静的ライブラリ以外のファイルを渡した `build`・`run`・`test`。`script` と `bench` も同じ関数で判定するので同じ【推定】。Linux と Windows では確かめていない |
| 主な影響ファイル | `src/driver.rs`（`LinkInputs::is_cacheable`）, `tests/cache.mjs`, `docs/language/01-overview-and-declarations.md`, `docs/architecture/01-overview-and-principles.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）と C のソース（`answer.c`）:

```text
extern "answer" def answer :: unit -> i32

def main :: unit -> i32 = \() ->
    do! IO.puts (answer ())
    0

test "answer" = assert (answer () == 1)
```

```c
#include "value.h"
int answer(void) { return VALUE; }
```

- 実際の結果: ヘッダーを変えても、`run` と `build` は `1` を出力し、`test` は成功します。`run -O0` と `run -O0 --backend fast` も同じです。

```text
$ echo '#define VALUE 1' > value.h
$ tsuzuri run Main.tz --link answer.c
1
$ tsuzuri build Main.tz -o app --link answer.c && ./app
1
$ tsuzuri test Main.tz --link answer.c
ok 1 - Main answer
$ echo '#define VALUE 2' > value.h
$ tsuzuri run Main.tz --link answer.c
1
$ tsuzuri build Main.tz -o app --link answer.c && ./app
1
$ tsuzuri test Main.tz --link answer.c
ok 1 - Main answer
$ tsuzuri run --no-cache Main.tz --link answer.c
2
```

- 期待する結果と根拠: 2 回目の `run` と `build` は `2` を出力し、`test` は `E2006` で失敗するはずです（空のキャッシュディレクトリでは、`test` は失敗します）。`docs/language/01-overview-and-declarations.md` の「リンク入力」は「リンク入力が指定されている間はビルドキャッシュの使用を安全に迂回します。」と書いています。C のソースについては「C のソースはその場でコンパイルされますが、オプションは決まっておらず検証していません」とあり、受け付けられる入力です。

- 原因（行番号は HEAD `53d32133` のもの）: PB17 の Phase 2 で、`LinkInputs::is_cacheable`（`src/driver.rs` 149〜160 行）が、`--link` のファイルだけのビルドをキャッシュの対象にしました。条件は、パスが通常のファイルであることだけです。3 つのキー（`src/cache.rs` の 1065・1434・2190 行）には、パスとそのファイル自身の内容のハッシュが入ります。オブジェクトや静的ライブラリではこれで足りますが、C のソースの結果は `#include` 先の内容でも変わります。`answer.c` 自身を変えたときと、オブジェクトを作り直したときは、今も新しい結果になります。
  仕様と `docs/architecture/01-overview-and-principles.md`（288 行。「リンク入力が指定されている間はビルドキャッシュの使用を安全のためにバイパスします」）の文は、Phase 2 の後も直されていません。
- 同じ原因のほかの形: メンバーをパスで参照する thin archive（`ar rcsT`、先頭が `!<thin>`）は、メンバーを変えても内容が 1 バイトも変わりません。macOS のリンカーは thin archive を `unknown file type` で拒否するので、古い結果になることは確かめていません。Linux では起きる見込みです【推定】。
- 見つけ方: キャッシュのキーに入る値をソースで調べ、実行で確かめました。モデルは使っていないので、付録はありません。

## 進め方

1. `is_cacheable` の `paths` の条件を、「通常のファイルで、先頭のバイト列が、それだけで完結する形式のもの」に変えます。

   | 形式 | 先頭のバイト列 |
   | --- | --- |
   | 静的ライブラリ | `!<arch>\n`（`!<thin>\n` は含めない） |
   | ELF | `7f 45 4c 46` |
   | Mach-O | `cf fa ed fe`、universal は `ca fe ba be` |
   | COFF のオブジェクト | 機械の種類 `64 86`（x64）・`64 aa`（Arm64）。`/bigobj` の `00 00 ff ff` |

   どれにも当たらないファイル（C・アセンブリのソース、リンカースクリプト、`.tbd`、LLVM のビットコード、thin archive）が 1 つでもあれば、`-l` を使うときと同じくキャッシュを使いません。拡張子では判定しません。`libx.so` がリンカースクリプトのテキストのことがあるからです。
   `is_cacheable` は 3 か所（`src/driver.rs` の 3752・5542 行、`src/test_runner.rs` の 1432 行）から呼ばれるので、この 1 つの変更で `build`・`run`・`test` が直ります。
2. 「リンク入力」のキャッシュの文を、次の内容に直します: リンク入力が `--link`（と `[native]` の `link`）だけで、どれもオブジェクトか静的ライブラリのときは、その内容をキーに含めてキャッシュを使う。`-l`・`-L`・`--framework`・`-F`・`--rpath` か、ほかの形式のファイルがあるときは使わない。`docs/architecture/01-overview-and-principles.md` の元の章も直し、`node scripts/gen-docs.mjs` を実行します。
3. `tests/cache.mjs` の PB17 Phase 2 のテスト（209 行から）の隣に、上の手順を足します。
4. GD33 は、`src/cache.rs` のキーと「リンク入力」の同じ段落を変えます。変更の小さいこのチケットを先にマージし、そちらは直した文に `@link` の説明を足します。

## 決定事項

- **D1**（既定案）: オブジェクトと静的ライブラリのキャッシュを残し、仕様の文を実装に合わせる。`tests/cache.mjs` は、オブジェクトを渡したビルドがキャッシュを使うことを今も確かめている。
- 代案: 仕様の文のとおり、リンク入力があれば必ず迂回する。PB17 の Phase 2 の短縮がなくなる。
- 採らない案: C のソースのヘッダーを Clang の `-MD` で求めてキーに入れる。仕様が勧めていない使い方のために、解析の前のキャッシュの検索でも Clang を実行することになる。

## 受け入れ条件

- [ ] 上の手順の 2 回目の `run` と `build` のプログラムが `2` を出力し、`test` が `E2006` で失敗する。`run -O0` と `run -O0 --backend fast` も `2` を出力する。
- [ ] `--link` にオブジェクトを渡した 2 回目のビルドは、今と同じくキャッシュを使い、オブジェクトを作り直すと新しい結果になる（`tests/cache.mjs` の今のテスト）。静的ライブラリでも同じになる。
- [ ] `ar rcsT` で作ったファイルを渡すと、`is_cacheable` が `false` を返す（`src/driver.rs` の単体テスト）。
- [ ] `node tests/cache.mjs target/debug/tsuzuri` と `node scripts/gen-docs.mjs --check` が通る。

## 対象外

- `@link` で名前を指定したライブラリの内容（GD33）。
- C のソースを渡すときの Clang のオプションを決めること。
