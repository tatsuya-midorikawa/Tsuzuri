# GB57: `Tensor.median` と分位点が、大きい `f16`・`f32` のテンソルで違う要素を選び、無限大や大きな値のデータで NaN や無限大を返す

| 項目 | 内容 |
| --- | --- |
| ID | GB57 |
| 分類 | 不具合（誤った結果。要素の型での位置の計算と、補間の式の誤り） |
| 優先度 | P2（有限の普通のデータで、もっともらしい誤った値が黙って返る。ただし `f16` は 2,050 要素、`f32` は 16,777,218 要素から。無限大のデータで NaN になる形は P3 相当） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | NC07 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（位置の計算は、中央値の定義との比較で見つけた。補間は、小さい配列の列挙で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（説明にある「中央値」「分位点」の定義どおりの値にする修正） |
| 影響 | `median*`・`nanmedian*`・`quantile*`・`quantiles`・`percentile*`・`nanquantile*`・`nanpercentile*`、`interp`・`interp_extrap`、`f16` の `linspace`・`linspace_open`。native の `-O0`・`-O3`・`--backend fast` と wasm32 の `-O0`・`-O3` で同じ結果になる |
| 主な影響ファイル | `std/tensor/06-cumulative-and-statistics.part`（`eval_sorted_quantile`、`slice_median`、`slice_nanmedian`、`interp_extrap`）, `std/tensor/01-types-and-views.part`（`linspace`、`linspace_open`）, `std/Tensor.tz`（`std/tensor/` から自動生成される）, `tests/tensor_stats.rs` |
| 再現 | 「現状」を参照 |

## 現状

行番号は HEAD `53d32133` のものです。

### A. 位置を要素の型で計算するので、大きい `f16`・`f32` のテンソルで違う要素を選ぶ

- 再現プログラム（`Main.tz`）: `f16` は 0〜9 のくり返しで、長さは 10 の倍数です。`f32` は、前半が 0、後半が 1 です。

```text
def line :: own i64 -> unit = \n ->
    let t: Tensor<f16> = Tensor.init [n] (\i -> (i % 10) as f16)
    let v = Tensor.view (ref t)
    do! IO.puts $"{n}: median {Tensor.median (ref v)}, nanmedian {Tensor.nanmedian (ref v)}, quantile 0.25 {Tensor.quantile 0.25 (ref v)}"

def half :: own i64 -> unit = \n ->
    let t: Tensor<f32> = Tensor.init [n] (\i -> if i < n / 2 then 0.0 else 1.0)
    do! IO.puts $"f32 {n}: median {Tensor.median (Tensor.view (ref t))}"

def main :: unit -> i32 = \() ->
    line 2000
    line 2050
    line 4000
    line 65530
    line 70000
    half 16777216
    half 16777218
    half 33554434
    0
```

- 実際の結果:

```text
$ tsuzuri run Main.tz
2000: median 4.5, nanmedian 4.5, quantile 0.25 2
2050: median 4, nanmedian 4, quantile 0.25 2
4000: median 5, nanmedian 5, quantile 0.25 2
65530: median 9, nanmedian 9, quantile 0.25 9
70000: median 9, nanmedian 9, quantile 0.25 9
f32 16777216: median 0.5
f32 16777218: median 0
f32 33554434: median 1
```

- 期待する結果と根拠: 中央値は、`f16` の 5 行ですべて 4.5、`f32` の 3 行ですべて 0.5、第 1 四分位数は 2 です。どれも要素の型で正確に表せます。`median` の説明（`std/tensor/06-cumulative-and-statistics.part` 361 行）は「Median of all elements (`NaN` propagated; traps when empty).」で、長さの制限はどの文書にもありません。
- 原因: `eval_sorted_quantile`（287 行）は、位置 `q * (n - 1)` を要素の型 `'a` で計算します（297 行の `(n - 1) as 'a`、302 行の `(mid as 'a) <= v`、303 行の `v - (lo as 'a)`）。`f16` は 2,048、`f32` は 16,777,216 を超える整数を正確に表せないので、位置が丸められます。`f16` では、65,520 以上の整数が無限大になり、302 行の比較が常に真になるので、最後の要素（最大値）が選ばれます。

### B. 補間の式が、無限大で NaN に、大きな値で無限大になる

- 再現プログラム（`Main.tz`）:

```text
def line :: own [f64] -> unit = \data ->
    let n = data.length
    let t = Tensor.of_array [n] (Array.copy (ref data))
    let v = Tensor.view (ref t)
    do! IO.puts $"{data}: median {Tensor.median (ref v)}, nanmedian {Tensor.nanmedian (ref v)}, quantile 0.9 {Tensor.quantile 0.9 (ref v)}"

def main :: unit -> i32 = \() ->
    let inf = 1.0 / 0.0
    line [3.0, inf, inf, inf]
    line [-inf, 2.0]
    line [-1.7e308, 1.7e308]
    let big = Tensor.of_array [3] [1.7e308, 1.7e308, 1.7e308]
    let midpoint = Tensor.QuantileOptions { method: Tensor.QuantileMethod.Midpoint, axis: Maybe.None, keepdims: false }
    do! IO.puts $"Midpoint 0.5: {Tensor.to_array (Tensor.quantile_with midpoint 0.5 (Tensor.view (ref big)))}"
    0
```

- 実際の結果:

```text
$ tsuzuri run Main.tz
[3, inf, inf, inf]: median nan, nanmedian nan, quantile 0.9 nan
[-inf, 2]: median nan, nanmedian nan, quantile 0.9 nan
[-1.7e+308, 1.7e+308]: median inf, nanmedian inf, quantile 0.9 inf
Midpoint 0.5: [inf]
```

- 期待する結果と根拠: 中央値は、中央の要素か、中央の 2 要素の平均なので、`inf`・`-inf`・`0` です。`Midpoint 0.5` は、位置がちょうど中央の要素なので `[1.7e308]` です。`median` の説明は「`NaN` propagated」、`nanmedian`（387 行）は「Median ignoring `NaN` (`NaN` when empty or all `NaN`).」で、データに NaN はありません。1 行目の `quantile 0.9` も、両隣が `inf` なので `inf` です。
- 原因: 308 行の `sorted[lo] + frac * (sorted[ceil_idx] - sorted[lo])` は、両方が `inf` なら `inf - inf` で NaN に、片方が `-inf` なら `-inf + inf` で NaN になり、符号の違う大きな値では差がオーバーフローします。`slice_median`（321 行）と `slice_nanmedian`（344 行）も、`q = 1/2` の `Linear` としてこの式を使います。311 行の `Midpoint` は、`half * (a + b)` の和がオーバーフローします。
- 同じ式のほかの場所: `interp_extrap`（257 行。`interp` もこれを呼ぶ）の 283 行 `fd[lo] + t * (fd[hi] - fd[lo])` です。次の結果は `[nan, inf, nan, inf]` で、期待する値は `[1, inf, inf, inf]` です。1 つ目は区切り点 0 での値なので、`fp[0]` の 1 です。`t` が 0 でも、`0 * inf` で NaN になります。

```text
def main :: unit -> i32 = \() ->
    let inf = 1.0 / 0.0
    let xp = Tensor.of_array [3] [0.0, 1.0, 2.0]
    let fp = Tensor.of_array [3] [1.0, inf, inf]
    let q = Tensor.of_array [4] [0.0, 0.5, 1.5, 2.0]
    do! IO.puts $"{Tensor.to_array (Tensor.interp (Tensor.view (ref xp)) (Tensor.view (ref fp)) (Tensor.view (ref q)))}"
    0
```

### C. `f16` の `linspace` と `linspace_open` が、大きい点数で 0 と NaN になる

`Tensor.linspace 0.0 1.0 70000`（`f16`）は、添字 1〜65,519 が 0、65,520〜69,998 が NaN、最後だけが 1 です。`linspace_open` は最後も NaN です。`linspace` は 65,521 点、`linspace_open` は 65,520 点から起き、1 点少なければ起きません。A と同じく、点数を要素の型に変換するからです（`std/tensor/01-types-and-views.part` の 1203・1210・1222・1224 行）。分母が無限大になり、商が 0 か NaN（`inf / inf`）になります。

- 見つけ方: B は、7 種類の値（無限大と ±1.7e308 を含み、NaN を含まない）からなる長さ 1〜5 の配列 19,607 個の中央値を、定義と比べました。272 個が NaN に、56 個が無限大になります。A と C は、原因の行を読んで見つけ、実行で確かめました。原因は式を読めば分かるので、モデルの付録はありません。

## 進め方

1. 位置の計算を 1 つの private 関数にします。`0` から `n` までの整数がすべて `'a` で正確に表せるときは今の計算のまま、表せないときは `f64` で計算します。正確に表せるかどうかは、`n` と `n - 1` を `'a` に変換して `i64` に戻した値が元と同じかで分かります（連続する 2 つの整数の片方は 2 でも 10 でも割り切れないので、仮数の桁を超えると必ずその値が丸められる）。
   - 常に `f64` で計算する案は採りません。`f32` の `0.1` を `f64` に変換して 10 を掛けると 1 より大きくなるので、11 要素の `Higher` の結果が、今の添字 1 の要素から添字 2 の要素に変わります。
   - `f64` で計算した端数を `'a` に変換すると、0.5 や 1 に丸められることがあります（4,096 要素の `f16` で、`q` が 1/8192 なら端数 0.49988 が 0.5 に、1/4096 なら 0.99976 が 1 になる）。そこで、`Nearest` は、変換する前の端数を 0.5 と比べた結果（`position` の 3 つ目の値）で選びます。
2. 中央値は、位置を使わず、整数の添字 `(n - 1) / 2` と `n / 2` の要素から求めます。NaN の検査（294 行）は `slice_median` にも残します。
3. 補間は、差が有限なら今の式で計算します。有限でなければ、片方でも無限大なら `a + b`、両方が有限なら `(1 - t) * a + t * b` です。両方が有限で差がオーバーフローするのは、符号の違う大きな値のときだけなので、後の式はオーバーフローしません。`between` は `0 < t` のときだけ呼びます。`interp_extrap` は、`t` が 0 なら `fd[lo]` を返し、それ以外は `between` を呼びます。`Midpoint` も、和が有限でないときは `half * a + half * b` にします。`-inf` と `inf` の間は、今と同じ NaN です。

```text
private def between :: Float<'a> => own 'a -> own 'a -> own 'a -> 'a = \t a b ->
    let d = b - a
    if Math.is_finite d then a + t * d
    elif Math.is_infinite a || Math.is_infinite b then a + b
    else ((1i64 as 'a) - t) * a + t * b

// 端数が 0.5 より小さければ -1、等しければ 0、大きければ 1
private def half_order :: Float<'a> => own 'a -> i64 = \t ->
    let half = (1i64 as 'a) / (2i64 as 'a)
    if t < half then -1 elif t > half then 1 else 0

private def position :: Float<'a> => own 'a -> own i64 -> i64 * 'a * i64 = \q n ->
    let last = n - 1
    if ((last as 'a) as i64) == last && ((n as 'a) as i64) == n then
        let v = q * (last as 'a)
        let mut lo = v as i64
        if lo > last then lo = last
        let t = v - (lo as 'a)
        (lo, t, half_order t)
    else
        let v = (q as f64) * (last as f64)
        let mut lo = v as i64
        if lo > last then lo = last
        let t = v - (lo as f64)
        (lo, t as 'a, half_order t)
```

   これらの関数と手順 2 の規則を、`std` ではなく普通の関数として書いて実行しました。B の 19,607 個の配列で、中央値と 7 種類の `q` の `Linear` の分位点のうち、今の結果が有限のものはすべて等しく、有限のデータの中央値が無限大になる例も、`-inf` と `inf` の平均のほかで NaN になる例もありません。A の `f16` と `f32` の長さでは、すべて期待する値になりました。`std` に組み込んだ結果と、`interp_extrap` と `Nearest` の結果は確かめていません。

4. `linspace` と `linspace_open` は、`denom` が無限大のときだけ、`i / denom` を `f64` で計算して `'a` に変換します。`denom` が有限のときの式は変えません。
5. `tests/tensor_stats.rs` に、A の `f16` の 5 つの長さ、B の 4 つの入力と `interp` の例、C の 2 つの関数を足します。`f32` の 1,600 万要素の確認は、メモリーと時間がかかるので手元だけで実行します。`node scripts/gen-docs.mjs` で `std/Tensor.tz` を作り直します。

## 受け入れ条件

- [ ] A の再現プログラムが、`-O0`・`-O3`・`--backend fast` で、`f16` の中央値をすべて 4.5、`quantile 0.25` をすべて 2、`f32` の中央値をすべて 0.5 と出力する
- [ ] B の再現プログラムの `median` と `nanmedian` が、順に `inf`・`-inf`・`0` になり、1 行目の `quantile 0.9` が `inf`、最後の行が `[1.7e+308]` になる
- [ ] B の `interp` のプログラムが `[1, inf, inf, inf]` を出力する
- [ ] `Tensor.init [4096] (\i -> i as f16)` で、`q = 1/4096`（位置 0.99976）の `Lower` が 0（今は 1）、`q = 3/8192`（位置 1.49963）の `Nearest` が 1（今は 2）を返す。`f32` の 0〜10 の 11 要素では、`q = 0.1` の `Higher` が今と同じ 1 を返す
- [ ] `f16` の `Tensor.linspace 0.0 1.0 70000` と `Tensor.linspace_open 0.0 1.0 70000` に NaN がなく、値が減らずに並び、添字 35,000 の値が 0.5 である
- [ ] `[-inf, inf]` の中央値は NaN のままで、NaN を含むデータの `median` は NaN を返す
- [ ] `cargo nextest run --locked --test suite_numeric tensor_stats::` が、既存の期待値を変えずに通る

## 対象外

- 両端の差がオーバーフローする `linspace`。`Tensor.linspace (-1.7e308) 1.7e308 5` は、中の 3 点が無限大になる。原因の行は同じ関数にあるが、点数とは関係がない。
- `q` 自身の精度。`f16` の 0.3 は約 0.30005 なので、70,000 要素では位置が数個ずれる。引数の型が要素の型である限り避けられない。
- 添字がすべて正確に表せる長さでの、端数の丸め。`f16` の 0〜1,999 の 2,000 要素で `q = 0.75` の位置 1499.25 は 1499 に丸められ、`Higher` は 1500 ではなく 1499 を返す。手順 1 は、この範囲の計算を変えない。
- `f16` の `mean`・`var` など、和を要素の型で累積する縮約。65,000 要素で和が増えなくなるので、個数の変換を直しても正しい平均にならない。累積の型を変えるかどうかは別に決める。
