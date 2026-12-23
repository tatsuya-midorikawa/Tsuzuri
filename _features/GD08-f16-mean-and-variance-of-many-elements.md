# GD08: `f16` の `Array.average`・`Tensor.mean`・`Tensor.var` などが、65,520 要素以上で 0 か NaN を返し、それより短くても平均から大きく外れる

| 項目 | 内容 |
| --- | --- |
| ID | GD08 |
| 分類 | 不具合（標準ライブラリの数値計算。個数の変換のオーバーフローと、和の精度の不足） |
| 優先度 | P2（有限の普通のデータで、もっともらしい誤った値が黙って返る。2,000 要素で平均が 4.5 から 4.117 に、4,000 要素で重みつき平均が 8.48 になる。要素が `f16` のときだけ起きる） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | GB57 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（標準ライブラリのソースを読んで見つけ、別の担当が再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。起票のときは、修正を試していない。「進め方」の式は、利用者のプログラムに書いて試した。2026-12-24 に、既定案を性能を優先する案へ替え、HEAD `f9bf9498` の複製に当てて試した（D-75）） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。`f16` の平均・分散・共分散を `f64` で累積する。型の判定はコンパイル時に消し、ほかの型のコードは 1 命令も変えない |
| 影響 | `f16` の `Array`・`List` の `average`・`average_by` と、`Tensor` の `mean`・`var`・`std`・`nanmean`・`nanvar`・`cov`・`corrcoef`・`average` とその軸の版。最適化レベルとバックエンドによらない |
| 主な影響ファイル | `std/tensor/05-slice-and-reductions.part`（`slice_mean`、`slice_var`、`slice_nanmean`、`slice_nanvar`、`average`、`average_axis`）, `std/tensor/06-cumulative-and-statistics.part`（`cov_with`）, `src/polymorph/specializer.rs`（`substitute_and_prune_const`）, `src/check.rs`（`body_mentions_const_param`）, `src/llvm_math.rs`（`half_cast`）, `std/Array.tz`・`std/List.tz`（`average`、`average_by`）, `std/Tensor.tz`（生成）, `tests/tensor_stats.rs`, `tests/f16_hardware.rs`, `tests/types_ownership.rs`, `docs/language/06-numerics-recursion-abi.md`, `tests/fixtures/array_fsharp/Main.tz`, `tests/fixtures/list_fsharp/Main.tz` |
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

## 決定事項

- **D1**（既定案）: 平均・分散・共分散と重みつき平均の中だけ、`f16` の値を `f64` で累積し、最後に 1 回 `f16` へ変換します。
  - 直る理由: `f16` の値は 2^-24 の倍数で 65,504 以下（40 ビット）なので、`f64` の和は、どのデータでも 8,192 要素まで誤差がなく、それより長くても `f16` の精度に影響しません。個数も `f64` で割ります。足す順序は添字の順に固定なので、結果はターゲットと最適化レベルによりません。乱数の 100・10,000・1,000,000 要素の平均、分散、重みつき平均、共分散は、すべて有理数で計算した厳密な値を `f16` に丸めた値と一致しました。
  - 今 0 や NaN でない結果も変わります（2,000 要素の平均は 4.117 から 4.5 になる）。NumPy も、`float16` の平均を広い型（`float32`）で累積します。
  - `f16` の計算は速くなります。今の `f16` の和は、加算のたびに NaN をそろえ、順序も変えられないので、ベクトル化されません。`f64` の累積では、変換がベクトル化され、加算だけが 1 つずつ残ります。
  - ほかの型は変わりません。`f32`・`f64`・`f128`・`d32`・`d64`・`d128` で、影響する関数をすべて呼ぶプログラムの LLVM IR と機械語は、`-O0` と `-O3` で修正の前と同じでした（関数の番号を除く）。

  | 1 要素あたり（macOS arm64、`-O3`、今 → 修正後） | サイクル数、100 要素 | 10,000 要素 | 1,000,000 要素 | 命令数、10,000 要素 |
  | --- | --- | --- | --- | --- |
  | `Array.average` | 49.0 → 2.0 | 15.4 → 2.9 | 14.8 → 2.7 | 13.3 → 5.9 |
  | `Tensor.var` | 99.6 → 14.8 | 31.7 → 6.8 | 31.0 → 6.7 | 42.0 → 14.5 |
  | `Tensor.nanvar` | 92.1 → 16.8 | 32.5 → 8.8 | 32.0 → 8.6 | 44.8 → 22.3 |
  | `Tensor.average`（同じ形の重み） | 100.9 → 5.5 | 34.1 → 6.1 | 32.6 → 6.0 | 30.7 → 11.9 |
  | `Tensor.average_axis 0`（10 行、同じ形の重み） | 47.5 → 5.0 | 4.0 → 1.7 | 3.1 → 1.6 | 10.7 → 8.1 |
  | `Tensor.cov_with`（10 変数） | 366 → 32.5 | 103 → 30.1 | 101 → 30.2 | 294 → 233 |

  - 測った 16 の呼び方（軸の版と、広げる重みを含む）は、3 つの長さのどれでも CPU 時間とサイクル数が減ります。命令数だけは、1,000,000 要素の `average_axis 0`（7.4 → 7.8）と `cov_with true`（227 → 233）で少し増えます。最大メモリはどれも増えません。重みつき平均の作業用の配列は、最大 3 つから 0 になります（連続した配列の場合）。
  - wasm32 の `-O3` では、`Array.average` が 1 要素 410 ns から約 1 ns に、`cov_with` が 10 µs から 19 ns になります。「進め方」2 の変換を入れないと、`f64` の累積は 1 要素 1,200 ns かかり、今より遅くなります。`-O0` の既定の `--backend fast` も同じです（macOS arm64 の `Array.average` は、1 要素 1,100 サイクルが、変換を入れないと 3,800、入れると 7 になる）。
  - 残るコスト: `std/Tensor.tz` が約 180 行増え、`Tensor` を使うプログラムのコンパイルの命令数が約 1% 増えます（時間の差は測定の誤差以下）。
  - 採らない案は、累積を変えず、個数で割る式だけを `f64` にする案です。65,520 要素の平均は 0 ではなく 0.5 になり、誤りが残ります。型の判定を実行時に行う案も採りません。`65520i64 as 'a` が、`f128` と 10 進の型ではランタイム関数の呼び出しになり、`-O3` でも消えません。4 つの `f64` に分けて足す案は、`Array.average` の時間がさらに約 4 割減りますが、命令数が今より増えます。

## 進め方

1. `f16` かどうかの判定を、単相化のときに消します。`std` では、総称の関数の `if` に `Math.is_infinite (65520i64 as 'a)` と直接書きます。65,520 は `f16` で無限大になる最小の整数で、この式が真になる `Float` の型は `f16` だけです。
   - `src/polymorph/specializer.rs` の `substitute_and_prune_const`（3166 行）で、型を代入した後の「`i64` の整数リテラルを変換した値への `Math.is_infinite`」を、`Bool` に置き換えます。変換先が `f16` で、絶対値が 65,520 以上のときだけ真です。この関数は、条件が `Bool` の `if` の、選ばれない枝をすでに取り除きます。
   - 同じ形の式を含む関数でこの処理が動くように、`src/check.rs` の `body_mentions_const_param`（10669 行）もこの形で真を返すようにします。
   - 別の関数に判定を分けると消えません。
2. `half` の命令がない経路（wasm、既定の x86-64、`--backend fast`）の `f16` から `f32`・`f64` への変換を、`tz_soft_cast` の呼び出しから、インラインの整数命令と乗算 1 回に替えます。`src/llvm_math.rs` の `half_cast`（465 行）で、`path.widens()` が偽のときに次の計算を出力します（`f64` の場合）。

```text
magnitude = bits & 0x7FFF
finite    = bitcast((zext magnitude) << 42) * 2^1008      // 非正規化数も厳密。f32 は << 13 と 2^112
special   = magnitude > 0x7C00 ? 0x7FF8000000000000 : 0x7FF0000000000000
result    = (magnitude < 0x7C00 ? finite : special) | sign
```

   有限の `f16` の 63,488 個すべてと、無限大・NaN・-0 の結果は、wasm32 の `-O0` と `-O3` で、今の変換と同じでした。NaN の符号も保ちます。
3. `Array`・`List` の `average` と `average_by`、`slice_mean`・`slice_var`・`slice_nanmean`・`slice_nanvar` に、`f16` の枝を足します。今の式は、`else` の枝にそのまま残します。`Array.average` は次のようになります。

```text
def average :: Float<'a> => ref ['a] -> 'a = \values ->
    assert (values.length > 0)
    if Math.is_infinite (65520i64 as 'a) then
        let mut total = 0.0
        for value in values do total = total + (value as f64)
        (total / (values.length as f64)) as 'a
    else sum values / (values.length as 'a)
```

   - 分散は、平均も、差の積の和も `f64` のまま計算し、最後だけ変換します。
4. `cov_with` の `f16` の枝では、平均を `[f64]` に入れ、`view` の `strides` で元の要素を直接読みます。今の `own view` の複製を作らないので、平均の配列が変数 1 個あたり 6 バイト増えても、最大メモリは増えません。
5. `average` と `average_axis` の `f16` の枝では、重みの和と、重みと値の積の和を `f64` で累積します。積は `f32` で計算します（11 ビットどうしの積なので厳密で、`f64` で計算するより命令が少ない）。
   - 重みは、`full` と `mul_or_trap` で配列に広げる代わりに `broadcast_to` で広げ、連続した `view` はそのまま読みます。連続していないときだけ `own` で複製します。
   - `average_axis` で軸の後ろに次元があるときは、行ごとに足します。列を 256 列ずつに区切り、2 つの `[f64]`（4 KiB）に累積します。1 列ずつ足すと、10 行 × 1,000 列で今の約 2 倍の時間がかかりました。
   - ループの前に、各行のスライスを同じ長さで取ります。ループの中に境界検査が残ると、ベクトル化されません。
   - 重みの和が 0 のときと、形が合わないときのトラップは残します。
6. `Array.sum`・`Tensor.sum` は変えません。
7. `std/tensor/*.part` を直した後、`node scripts/gen-tensor-operators.mjs` で `std/Tensor.tz` を作り直します。
8. 回帰テストを足します。
   - `tests/tensor_stats.rs` には `Tensor` の関数を、`tests/fixtures/array_fsharp/Main.tz` と `tests/fixtures/list_fsharp/Main.tz` には `average`・`average_by` を、4 つの長さで入れます。`average_axis` には、10 行 × 300 列（区切りをまたぐ）、広げる重み、転置した `view` も入れます。
   - `tests/f16_hardware.rs` に、`Soft` の経路の `f16` から `f64` と `f32` への変換を、すべての有限の値で確かめるテストを足します。`tests/types_ownership.rs` の `retains_exact_software_conversions_for_wide_and_decimal_types` から、`("f16", "f32")` を外します。
   - `f32` の `Array.average` の IR に、`65520` も `double` もないことを確かめます。
9. 文書を直します。`docs/language/06-numerics-recursion-abi.md` の「f16 の計算経路」の表で、`half` の命令がないビルドの `f16`→`f32`／`f64` をインラインの整数命令と乗算と書きます。`tsuzuri-docs/docs/stdlib/numeric/tensor.md`・`tsuzuri-docs/docs/stdlib/collections/array.md`・`tsuzuri-docs/docs/stdlib/collections/list.md` に、平均と分散の `f16` の累積の型を書きます。

## 受け入れ条件

- [ ] 「現状」のプログラムが、既定・`-O0 --backend llvm`・`-O0 --backend fast`・`-O3` で、4 行とも `4.5 4.5 8.25 4.5` を表示する。
- [ ] 70,000 要素の `f16` で、`Tensor.nanmean`・`Array.average_by`・`List.average`・`List.average_by` が 0 を返さず、`Tensor.nanvar`・`Tensor.std`・`Tensor.cov` が NaN を返さない。
- [ ] `f32`・`f64`・`f128`・`d32`・`d64`・`d128` で「影響」の関数をすべて呼ぶプログラムの `--emit llvm` の出力が、`-O0` と `-O3` で、関数の番号を除いて修正の前と同じである。
- [ ] `f16` の平均・分散・共分散・重みつき平均の命令数が、修正の前を超えない。10,000 要素に各関数を 2,000 回適用し（毎回 1 要素を書き換える）、結果の和を表示するプログラムを `-O3` の native で作り、`/usr/bin/time -l`（Linux では `perf stat -e instructions`）の値を比べる。CI では測らない。
- [ ] `cargo nextest run --locked --test suite_numeric tensor_stats` と `cargo nextest run --locked --test suite_stdlib fsharp` が通る。

## 対象外

- `f32` の和の精度。1.0 を 33,554,432 個並べた `Array.average` は、和が 16,777,216 で止まるので 0.5 を返す。個数の変換は無限大にならず、要素の型での累積の誤差として扱う。精度が要るときは `Array.sum_kahan` か `f64` を使う。
- `f16` の `sum`・`sum_kahan`。和が 65,504 を超えれば、要素の型では表せない。
- 分位数と `linspace` の、同じ個数の変換（GB57）。
- `f16` の `Tensor.corrcoef` の、共分散を `f16` に丸めた後の計算。分散が 65,504 を超えるデータでは NaN を返す。
- `half` の命令がない経路の、`f16` の四則演算と、`f64` から `f16` への変換の速さ。
