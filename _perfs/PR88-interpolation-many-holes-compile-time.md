# PR88: 1 つの文字列補間に 50 個のプレースホルダを書くと、既定のビルドが 0.5 秒から 9 秒に延び、600 MB のメモリーを使う

| 項目 | 内容 |
| --- | --- |
| ID | PR88 |
| 分類 | 性能（コンパイル時間。文字列補間のコピーがすべて 1 つの関数にインライン化される） |
| 優先度 | P2（HTML やレポートの 1 行を 50 個以上のプレースホルダで書くと起きる。生成したプログラムの値は正しい） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | D07・PM03 |
| 親 | [PW14](PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（プレースホルダの数を変えてビルドを測って見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64、LLVM 23.1.8。修正は試していない。IR の書き換えだけを試した） |
| 承認 | 不要（出力する文字列も、受理するプログラムも変わらない） |
| 影響 | `-O1`〜`-O3` の `build`・`run`・`test` で、数値のプレースホルダの多い `$"..."` と、種類によらずプレースホルダの多い `u8$"..."`。`string` だけの `$"..."` は 50 個でも遅くならない。`-O0` は影響を受けない。wasm32 と `--backend fast` は確かめていない |
| 主な影響ファイル | `src/llvm_display.rs`（`interpolation`、`compact_interpolation`、`compact_fill`、`write_fill`）, `tests/compact_strings.rs`, `tests/string_interpolation.rs`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

時間は、`/usr/bin/time -l` で測った CPU 時間（`user` と `sys` の和。起動された Clang を含む）です。ほかの処理が動いているマシンで 1 回ずつ測ったので、桁と増え方だけを見てください。

- 再現プログラム（`Main.tz`。プレースホルダは 50 個）:

```text
def row :: i64 -> i64 = \n ->
    let s = $"{n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n} {n}"
    s.length

def main :: unit -> i32 = \() ->
    do! IO.puts (str (row 3))
    0
```

- 実際の結果: どのビルドも、実行すると正しく `99` を出力します。

| プレースホルダの数 | 既定のビルド（`-O3`） | 最大のメモリー |
| --- | --- | --- |
| 10 | 0.65 秒 | 73 MB |
| 50 | 9.31 秒 | 595 MB |
| 50（`-O0`） | 0.44 秒 | 60 MB |
| 50（`u8$"..."` に変えたもの） | 5.82 秒 | 536 MB |

上のプログラムは `row 3` の `3` が定数として伝わるので、40 個までは遅くなりません（0.78 秒）。`main` を `Array<string>` を受け取る形にして `row args.length` を呼ぶと、少ない数から遅くなります。

| プレースホルダ（値は実行時に決まる） | 既定のビルド | 最大のメモリー |
| --- | --- | --- |
| `i64` を 3 個 | 0.71 秒 | 76 MB |
| `i64` を 10 個 | 0.80 秒 | 83 MB |
| `i64` を 25 個 | 1.74 秒 | 122 MB |
| `i64` を 40 個 | 4.52 秒 | 297 MB |
| `i64` を 50 個 | 9.34 秒 | 595 MB |
| `i64` と `string` を交互に 50 個 | 3.65 秒 | 215 MB |
| `string` を 50 個 | 0.82 秒 | 83 MB |
| `u8$"..."` で `string` を 50 個 | 5.64 秒 | 535 MB |

- 期待する結果と根拠: 時間は、プレースホルダの数にほぼ比例するはずです。`docs/language/03-types-and-memory.md` の「文字列補間」は、「1 リテラルのプレースホルダは 1024 個まで」と決めているので、50 個は上限の 20 分の 1 です。仕様はビルド時間を約束していません。
- 原因（行番号は HEAD `53d32133` のもの）: `src/llvm_display.rs` の `compact_interpolation`（183 行）は、本文とプレースホルダの 1 個ごとに `@tz.format.put(output, offset, ...)` の呼び出しを書き（295 行と 306 行）、次の位置を `offset = add i64 offset, count` で求めます（297 行と 309 行）。上のプログラムでは、呼び出しは 99 個です。
  LLVM は、`@tz.format.put`（`src/runtime/format_compact.ll` の 34 行）と、その中のコピーのループを、すべての呼び出しの場所にインライン化します。後ろのループほど、開始アドレスが多くの実行時の長さの和になり、Loop Strength Reduction パスの時間が急に増えます。
  `u8$"..."` の `interpolation`（82 行）も、`@tz.utf8string.copy` の呼び出しで同じ形になります。

  上のプログラムの `--emit llvm -O3` の IR を `clang -O3 -c` で翻訳した結果です。

| IR | CPU 時間 | 命令数 | 最大のメモリー |
| --- | --- | --- | --- |
| そのまま | 8.77 秒 | 94.9 G | 593 MB |
| `-mllvm -disable-lsr` を付ける | 1.05 秒 | 10.0 G | 106 MB |
| `row` の中の `@tz.format.put` の呼び出しに `noinline` を付ける | 0.31 秒 | 2.9 G | 75 MB |

`clang -ftime-report` では、合計 8.4 秒のうち 7.2 秒が Loop Strength Reduction です。`u8$"..."` の IR も、`@tz.utf8string.copy` の呼び出しに `noinline` を付けると、5.18 秒が 0.20 秒になります。`noinline` を付けた IR のプログラムは実行していません。

- 見つけ方: プレースホルダの数と種類を変えて測りました。原因は LLVM の中の時間なので、モデルと付録はありません。

## 進め方

1. `compact_interpolation` と `interpolation` で、書き込みの数（空でない本文、プレースホルダ、パディングの和）を先に数えます。16 を超えるリテラルでは、書き込みの呼び出しの末尾に `noinline` を付けます（`call void @tz.format.put(...) noinline`）。対象は次の呼び出しです。
   - `compact_interpolation`: `@tz.format.put` と、`compact_fill` の `@tz.format.fill`
   - `interpolation`: `{copy}` の 2 か所（136 行と 157 行）、`@tz.format.widen`、`write_fill` の補助関数
2. 関数の定義ではなく呼び出しに付けるのは、書き込みが 16 個以下の補間（間に本文があるとき、プレースホルダが 8 個まで）で、今のインライン化を残すためです。定義に付けると、短い補間の実行も遅くなります。
3. 境目 16 は【推定】です。上の表では、`i64` が 10 個（書き込み 19 個）までは 3 個のときとの差が 0.1 秒で、25 個（49 個）では 1 秒です。プレースホルダが 4・8・16・25 個の補間を 100 万回作るプログラムで、ビルドと実行の時間を境目の前後で比べ、実行時間が延びない値にします。
4. 別の案は、データのポインターと長さをスタックの表に書き、実行時の関数を 1 回呼んでループでコピーすることです。生成コードはさらに小さくなりますが、パディングと所有値の扱いも表に入れる必要があるので、既定案にしません。
5. 回帰テストを足します。`tests/compact_strings.rs` に、プレースホルダ 50 個の IR で `@tz.format.put` の呼び出しのすべてに `noinline` があり、3 個の IR には 1 つもないこと。`tests/string_interpolation.rs` に、Latin-1 と UTF-16 とパディングが混ざる 50 個の補間の値を確かめるテスト。
6. `docs/architecture/03-frontend-and-types.md` の「文字列補間と書式指定」に規則を書き、`node scripts/gen-docs.mjs` を実行します。

## 受け入れ条件

- [ ] 上のプログラムと、`u8$"..."` に変えたものの既定のビルドの CPU 時間が、プレースホルダ 10 個のときの 2 倍以内である（手元で測る。CI の合否にはしない）。どちらも `99` を出力する。`row args.length` を呼ぶ形の 50 個でも同じである。
- [ ] プレースホルダが 3 個の補間の `--emit llvm` の出力が、修正の前後で変わらない。
- [ ] 手順 5 のテストが、native と wasm32 の `-O0`・`-O3` で通る。
- [ ] `cargo nextest run --locked --test suite_stdlib --test suite_frontend` が通る。

## 対象外

- プレースホルダの数の上限（1,024 個）の変更。
- 書き込みが 16 個以下のリテラルを、1 つの関数に多く並べたときの時間。プレースホルダが 4 個のリテラルを 10・30・60 個並べると 0.96・2.23・3.83 秒で、ほぼ数に比例します。
- 数百個を超えるプレースホルダで、SLP Vectorizer など、ほかのパスにかかる時間。手順 1 の後に測り、残っていれば別に扱います。
