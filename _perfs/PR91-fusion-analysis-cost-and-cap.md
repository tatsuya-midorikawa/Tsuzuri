# PR91: 1 つの関数の中の配列のパイプラインの融合に、数のほぼ 3 乗の時間がかかり、97 個目からは融合されずに中間の配列が残る

| 項目 | 内容 |
| --- | --- |
| ID | PR91 |
| 分類 | 性能（コンパイル時間と、配列の融合の上限） |
| 優先度 | P3（1 つの関数に融合できるパイプラインが 40 個以上あるときだけ、差が見える。値は正しい） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW15](PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | PR71・PR39・PR43 |
| 親 | [PW15](PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（パイプラインの数を変えて、ビルドの時間と残る確保の数を測って見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64、LLVM 23.1.8。修正は試していない） |
| 承認 | 不要（値は変わらない。上限は、仕様にもアーキテクチャの文書にも書かれていない） |
| 影響 | `-O1`〜`-O3`（`TSUZURI_SIMPLIFY=on`）の `build`・`run`・`test`。生成したコードや長いテスト関数。`-O0` は影響を受けない |
| 主な影響ファイル | `src/fusion_law.rs`（`run`、`rewrite_expr`、`try_fuse_in_block`）, `tests/fusion_law.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

時間は CPU 時間（`user` と `sys` の和）です。ほかの処理が動いているマシンで 1 回ずつ測ったので、桁と増え方だけを見てください。

- 再現プログラム: 次のコマンドで `Main.tz` を作ります。最後の `160` が、パイプラインの数 n です。

```sh
node -e '
const n = Number(process.argv[1]);
const lines = Array.from({ length: n }, (_, i) => `    s = s + Array.sum (Array.map (\\x -> x + ${i}) xs)`);
console.log(`def total :: ref [i64] -> i64 = \\xs ->
    let mut s = 0
${lines.join("\n")}
    s

def main :: unit -> i32 = \\() ->
    let xs = Array.init 5 (\\i -> i)
    do! IO.puts (str (total (ref xs)))
    0`);' 160 > Main.tz
```

- 実際の結果: n = 160 のプログラムは、正しく `65200` を出力します。`tsuzuri build Main.tz --emit llvm -O1 -o o.ll` の時間と、IR の関数 `@tz.fn.Main.total` に残る `@tz.alloc` の数です。

| n | 命令数 | CPU 時間 | `total` の中の `@tz.alloc` |
| --- | --- | --- | --- |
| 40 | 3.28 G | 0.45 秒 | 0 |
| 80 | 14.43 G | 1.29 秒 | 0 |
| 96 | 22.78 G | 2.16 秒 | 0 |
| 97 | 22.78 G | 2.11 秒 | 1 |
| 160 | 23.90 G | 2.15 秒 | 64 |
| 160（パイプラインを 1 個ずつ別の関数に書く） | 2.12 G | 0.29 秒 | – |

上限は、パイプラインの書き方によらず、1 つの関数の合計に掛かります。

| 同じ関数の中の書き方 | `total` の中の `@tz.alloc` |
| --- | --- |
| `let y0 = Array.map … xs` と `let s0 = Array.sum y0` の組を 97 個 | 1 |
| `Array.sum (Array.map … xs)` を `+` でつないだ 1 つの式に 97 個 | 1 |
| `if` の 2 つの分岐に 60 個ずつ | 24 |

既定のビルドは、n = 160 で 3.63 秒、別の関数に書くと 1.49 秒です。

- 期待する結果と根拠: 96 個目と 97 個目の同じ式は、同じコードになるはずです。`AGENTS.md` の Development policy は「Equivalent builtin and operator forms must not accidentally select different performance paths.」と決めています。
  `docs/architecture/04-ownership-and-lowering.md` の「配列」は、`src/llvm_simplify.rs::run` と `src/fusion_law.rs::run` を「最大 12 回不動点反復する」と書いていますが、1 つの関数の融合が 96 個で止まることは、どこにも書いていません。
- 原因（行番号は HEAD `53d32133` の `src/fusion_law.rs` のもの）:
  - **上限**: `rewrite_expr`（233 行）は、1 個を融合するとその走査を終えます（258 行の `break`）。`run` は、1 つの関数でこれを 8 回まで繰り返し（`MAX_PASSES_PER_FN`、33 行と 69 行）、`src/llvm.rs` の 3012 行が `run` を 12 回まで呼びます。8 × 12 = 96 個で、報告なしに止まります。
  - **時間**: 走査のたびに、関数の本体を先頭からたどり直します。束縛ごとに初期化式を複製してから調べ（254 行）、別名の表 `aliases` にもう 1 回複製します（261 行）。
    さらに、入れ子のブロックに入るたびに、それまでの初期化式を全部持つ表を丸ごと複製します（250 行と 623 行）。融合したパイプラインは入れ子のブロックになるので、1 回の走査が n の 2 乗、n 個の融合で n の 3 乗になります。
- 見つけ方: パイプラインの数を変えて測りました。上限は 2 つの定数の積なので、付録はありません。

## 進め方

1. **別名の表**: `aliases` を、親の表への参照と、自分のブロックの束縛だけを持つスコープの連鎖に変えます。値は `Rc<TypedExpr>` にします。入れ子のブロックに入るときに複製しません。`try_fuse_in_block` の `local_aliases` は、`p_idx` より前の束縛だけが見えるように、位置で絞って引きます。後ろの束縛が見えると、まだ評価されていない式を前へ動かす誤りになります。
2. **複製の順序**: `rewrite_expr` は `&TypedExpr` を受け取り、書き換えたときだけ新しい式を作ります。今は、書き換えない式も複製します。
3. **1 回の走査で全部融合する**: 1 個を融合しても走査を終えず、次の 3 か所で残りへ進みます。1 か所目だけを直すと、上の表の 3 つの形に上限が残ります。
   - `Block` のアームは、束縛を書き換えた後も次の束縛と結果の式へ進みます。
   - `If`・`Match`・`Call`・`Binary`・`Tuple` など、子を複数持つアーム（今は、最初に書き換えた子で `return` する）は、残りの子も走査します。
   - `Block` そのものの融合（`try_fuse_in_block`。`let y0 = …` と `let s0 = Array.sum y0` の形）は、1 回の呼び出しで 1 組だけを融合します。融合できる組がなくなるまで繰り返します。回数は、最初の束縛の数を上限にします。

   続ける前に、次の 2 つを更新します。
   - `fn_mutated` に、新しい式の中の可変のローカル変数を足します（今は走査の後に `collect_mutated` で作り直す）。
   - 書き換えた束縛の別名は、新しい式で登録します。古い式を登録すると、融合で消えた生産者をもう一度使います。

   `MAX_PASSES_PER_FN` と 12 回の上限は残します。意味は「1 つの連鎖の深さの上限」に変わり、独立なパイプラインの数には掛かりません。
4. 副作用・トラップ・早期脱出の条件（E1〜E7）の判定は変えません。
5. 回帰テストを `tests/fusion_law.rs` に足します。n = 97 と 160、「現状」の 2 つ目の表の 3 つの形で、`total` の中に `@tz.alloc` と `Array.sum` の呼び出しがないことと、値を確かめます。
6. `docs/architecture/04-ownership-and-lowering.md` の「配列」に、残る上限（1 つの連鎖について 8 × 12）を書き、`node scripts/gen-docs.mjs` を実行します。

## 受け入れ条件

- [ ] n = 97 と n = 160 の `-O1` の IR と、「現状」の 2 つ目の表の 3 つの形で、`total` の中の `@tz.alloc` が 0 個である。n = 160 のプログラムは `-O0`・`-O3`・`--backend fast` で `65200` を出力する。
- [ ] n = 160 の `--emit llvm -O1` の命令数が、n = 80 のときの 3 倍以内で、n = 80 の命令数が今の 14.43 G より小さい（手元で測る。CI の合否にはしない）。
- [ ] `benchmarks/apps/Main.tz` の `--emit llvm -O3` の出力で、`@tz.alloc` の呼び出しの数が、修正の前より増えない。
- [ ] `cargo nextest run --locked --test suite_stdlib fusion_law::` が通る。

## 対象外

- 融合できる生産者と消費者の種類を増やすこと。
- `src/llvm_simplify.rs` の時間。
