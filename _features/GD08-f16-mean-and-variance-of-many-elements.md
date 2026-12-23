# GD08: `f16` の `Array.average`・`Tensor.mean`・`Tensor.var` などが、65,520 要素以上で 0 か NaN を返し、それより短くても平均から大きく外れる

| 項目 | 内容 |
| --- | --- |
| ID | GD08 |
| 分類 | 不具合（標準ライブラリの数値計算。個数の変換のオーバーフローと、和の精度の不足） |
| 優先度 | P2（有限の普通のデータで、もっともらしい誤った値が黙って返る。2,000 要素で平均が 4.5 から 4.117 に、4,000 要素で重みつき平均が 8.48 になる。要素が `f16` のときだけ起きる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | GB57 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（標準ライブラリのソースを読んで見つけ、別の担当が再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない。「進め方」の式は、利用者のプログラムに書いて試した） |
| 承認 | 要承認: D1（`f16` の和を `f64` で累積するか）。0 と NaN をなくす「進め方」1 は不要 |
| 影響 | `f16` の `Array`・`List` の `average`・`average_by` と、`Tensor` の `mean`・`var`・`std`・`nanmean`・`nanvar`・`cov`・`corrcoef`・`average` とその軸の版。最適化レベルとバックエンドによらない |
| 主な影響ファイル | `std/tensor/05-slice-and-reductions.part`（`slice_mean`、`slice_var`、`slice_nanmean`、`slice_nanvar`、`average`、`average_axis`）, `std/tensor/06-cumulative-and-statistics.part`（`cov_with`）, `std/Array.tz`・`std/List.tz`（`average`、`average_by`）, `std/Tensor.tz`（生成）, `tests/tensor_stats.rs`, `tests/fixtures/array_fsharp/Main.tz`, `tests/fixtures/list_fsharp/Main.tz` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def line :: own i64 -> unit = \n ->
    // 0〜9 のくり返し。平均は 4.5、分散は 8.25
    let xs = new [f16] (n, \i -> (i % 10) as f16)
    let t = Tensor.of_array [n] (Array.copy (ref xs))
    let ones: Tensor<f16> = Tensor.init [n] (\_ -> 1.0)
    let v = Tensor.view (ref t)
    do! IO.puts $"{n}: {Array.average (ref xs)} {Tensor.mean (ref v)} {Tensor.var (ref v)} {Tensor.average (Tensor.view (ref ones)) (ref v)}"

def main :: unit -> i32 = \() ->
    line 2000
    line 4000
    line 65510
    line 65520
    0
```

- 実際の結果: 既定・`-O0 --backend llvm`・`-O0 --backend fast`・`-O3` で同じです。列は、`Array.average`、`Tensor.mean`、`Tensor.var`、重みがすべて 1 の `Tensor.average` です。

```text
$ tsuzuri run Main.tz
2000: 4.117 4.117 8.09 4.117
4000: 4.34 4.34 7.254 8.48
65510: 0.5005 0.5005 inf 16
65520: 0 0 nan 16
```

70,000 要素では、`Tensor.nanmean`・`Array.average_by`・`List.average`・`List.average_by` も 0、`Tensor.nanvar`・`Tensor.std`・`Tensor.cov` も NaN です。

- 期待する結果と根拠: 4 行とも `4.5 4.5 8.25 4.5` です。どれも `f16` で正確に表せます。`Array.average` の説明（`std/Array.tz` 1102 行）は「The mean of the elements; traps when `values` is empty.」、`Tensor.mean` の説明（`std/tensor/05-slice-and-reductions.part` 415 行）は「Arithmetic mean of all elements (`NaN` when empty).」で、長さの制限も誤差も書いていません。
- 原因は 2 つあります（行番号は HEAD `53d32133` のもの）。
  1. 個数を要素の型に変換して割ります。`f16` では、65,520 以上の個数が無限大になります。平均は有限の値を無限大で割った 0、分散は `inf / inf` の NaN です。場所は、`std/tensor/05-slice-and-reductions.part` の 18・25・30・117・129・135 行、`std/tensor/06-cumulative-and-statistics.part` の `cov_with`、`std/Array.tz` の 1111・1122 行、`std/List.tz` の 997・1008 行です。
  2. 和を要素の型で累積します。`f16` の和は、足す値が和の最後の桁の半分より小さくなると増えません。上のデータの和は、`32770` と表示される値で止まり、65,520 要素より短くても平均が外れます。重みつきの `Tensor.average` は、重みの和が 2,048 で止まるので、平均が 16 になります。
- 見つけ方: モデルは使わず、個数を要素の型に変換する行を探し、実行して確かめました。付録はありません。

## 決定事項（要承認）

- **D1 `f16` の和の累積**
  - 案 A（既定）: 平均・分散・共分散と重みつき平均の中だけ、`f16` の値を `f64` で累積し、最後に 1 回 `f16` へ変換する。正しい値に近づくが、今 0 や NaN でない結果も変わる（2,000 要素の平均は 4.117 から 4.5 になる）。NumPy も、`float16` の平均を広い型（`float32`）で累積する。
  - 案 B: 累積を変えず、「進め方」1 だけを入れる。65,520 要素の平均は 0 ではなく 0.5 になる。各関数の説明と `tsuzuri-docs` に、`f16` の和は要素の型で累積されるので、長い入力では平均が外れると書く。

## 進め方

1. 個数で割る式を、次の private 関数に置き換えます。`Tensor`・`Array`・`List` の 3 つのモジュールに、それぞれ置きます。個数が無限大になるのは `f16` だけなので、ほかの型の結果はビット単位で変わりません。`f128` と 10 進の型を常に `f64` で計算すると精度が落ちるので、条件を外しません。

```text
private def quotient :: Float<'a> => own 'a -> own i64 -> 'a = \total count ->
    let divisor = count as 'a
    if Math.is_infinite divisor then ((total as f64) / (count as f64)) as 'a else total / divisor
```

   この 1 だけでは、65,520 要素の平均は 0.5、分散は NaN ではなく `inf`（差の積の和のオーバーフロー）になります。
2. 案 A のときは、要素の型が `f16` の場合だけ `f64` で累積します。`Math.is_infinite (65520i64 as 'a)` が真になる `Float` の型は `f16` だけなので（`f16`・`f32`・`f64`・`f128`・`d32`・`d64`・`d128` で実行して確かめました）、これで分けます。次の `mean` は、上の 4 つの長さで 4.5 を返し、`f128`・`d64`・`f32` の `[1.0, 2.0, 4.5]` で 2.5 を返しました。

```text
private def mean :: Float<'a> => ref ['a] -> 'a = \values ->
    if Math.is_infinite (65520i64 as 'a) then
        let mut total = 0.0
        for x in values do total = total + (x as f64)
        (total / (values.length as f64)) as 'a
    else quotient (Array.sum values) values.length
```

   - 分散と共分散は、平均も、差の積の和も `f64` のまま計算し、最後だけ変換します。同じ書き方の分散は、4 つの長さで 8.25 を返しました。
   - 重みつき平均は、重みの和と、重みと値の積の和を `f64` で累積します。`average` と `average_axis` は、今は積の配列を `mul_or_trap` で要素の型のまま作るので、積も `f64` で計算するように変えます。重みの和が 0 のときのトラップは残します。
   - `Array.sum`・`Tensor.sum` は変えません。
3. `std/tensor/*.part` を直した後、`node scripts/gen-tensor-operators.mjs` で `std/Tensor.tz` を作り直します。
4. 回帰テストを足します。`tests/tensor_stats.rs` には `Tensor` の関数を、`tests/fixtures/array_fsharp/Main.tz` と `tests/fixtures/list_fsharp/Main.tz` には `average`・`average_by` を、4 つの長さで入れます。
5. `tsuzuri-docs/docs/stdlib/numeric/tensor.md`・`tsuzuri-docs/docs/stdlib/collections/array.md`・`tsuzuri-docs/docs/stdlib/collections/list.md` に、案 A なら `f16` の累積の型を、案 B なら制限を書きます。

## 受け入れ条件

- [ ] （案 A）「現状」のプログラムが、既定・`-O0 --backend llvm`・`-O0 --backend fast`・`-O3` で、4 行とも `4.5 4.5 8.25 4.5` を表示する。
- [ ] （案 B）`f16` の 65,520 要素の `Array.average` と `Tensor.mean` が 0.5 を返し、`Tensor.var` が NaN を返さない。各関数の説明が制限を書いている。
- [ ] 70,000 要素の `f16` で、`Tensor.nanmean`・`Array.average_by`・`List.average`・`List.average_by` が 0 を返さず、`Tensor.nanvar`・`Tensor.std`・`Tensor.cov` が NaN を返さない。
- [ ] `f32`・`f64`・`f128`・`d64` の平均と分散が、修正の前とビット単位で同じである（丸めが起きる 1,000 要素の入力で比べる）。
- [ ] `cargo nextest run --locked --test suite_numeric tensor_stats` と `cargo nextest run --locked --test suite_stdlib fsharp` が通る。

## 対象外

- `f32` の和の精度。1.0 を 33,554,432 個並べた `Array.average` は、和が 16,777,216 で止まるので 0.5 を返す。個数の変換は無限大にならず、要素の型での累積の誤差として扱う。精度が要るときは `Array.sum_kahan` か `f64` を使う。
- `f16` の `sum`・`sum_kahan`。和が 65,504 を超えれば、要素の型では表せない。
- 分位数と `linspace` の、同じ個数の変換（GB57）。
