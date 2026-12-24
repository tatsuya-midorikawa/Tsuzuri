# GD55: `Fft.plan` が `2^61` を超える長さで終わらなくなり、偶数長の `Fft.r2c`・`Fft.c2r` が、`Fft.fwd`・`Fft.inv` なら有限の値になる `1e308` 程度の入力で `inf` と NaN を返す

| 項目 | 内容 |
| --- | --- |
| ID | GD55 |
| 分類 | 不具合（A: 整数のラップアラウンドによる無限ループ。B: 数値の誤り。途中の値のオーバーフロー） |
| 優先度 | P3（A: 確保できるメモリの量を超える長さでだけ起き、トラップの代わりに止まらなくなる。B: 正規化の前の変換の結果に、型の最大値の半分（`f64` で約 `9e307`）程度を超える項があるときだけ起きる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW26](../_perfs/PW26-wave26-p3-stdlib-collections-serde-regex-numerics-and-tensor.md) |
| 関連 | NC09 |
| 親 | [PW26](../_perfs/PW26-wave26-p3-stdlib-collections-serde-regex-numerics-and-tensor.md) |
| 状態 | todo |
| 起票 | 2026-12-23（`std/Fft.tz` の整数の計算を写した Lean 4 のモデルと、`Fft.fwd`・`Fft.inv` との比較で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜3 の修正は、`std/Fft.tz` の複製に当ててコンパイラを作り直して試し、`tests/fft.rs` と `node tests/features.mjs` の `fft` が通った。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（A は隣の長さと同じトラップに、B は文書に書いてある値にするだけである） |
| 影響 | A: `Fft.plan`・`plan_with` と、変換する線が 1 本もない入力で長さを指定する `fwd_with`・`inv_with`・`r2c_with`・`c2r_len`・`fwdn_with` など。B: `real_forward`・`real_inverse` を通る `r2c`・`c2r`・`r2h`・`h2r`・`r2cn`・`c2rn` など（偶数長、`f32`・`f64`）。どちらも native の `-O0`・`-O3`、`--backend fast`、wasm32 の `-O0`・`-O3` で起きる |
| 主な影響ファイル | `std/Fft.tz`（`next_smooth`、`real_forward`、`real_inverse`）, `tests/fft.rs` |
| 再現 | 「現状」を参照 |

## 現状

### A. `Fft.plan` が終わらない長さ

- 再現プログラム（`Main.tz`。長さは `2^61 + 1`）:

```text
def main :: unit -> i32 = \() ->
    let made: Result<Fft.Plan<f64>, Fft.Error> = Fft.plan 2305843009213693953 Fft.Direction.Direct
    match made with
    | Result.Ok p -> do! IO.puts $"a plan of length {Fft.plan_len p}"
    | Result.Error e -> do! IO.puts $"{e}"
    0
```

- 実際の結果: 何も出力せず、CPU を使い続けます（5 秒で打ち切り。既定、`-O0`、`-O3`、`--backend fast` で同じ）。`3 * 2^60 + 1` と `2^62 - 1` も終わりません。
- 期待する結果: トラップです。大きすぎる長さの動作は文書に書いてありませんが、`2^60 + 1`、`2^61 - 1`、`2^61`、`2^62`、`2^62 + 1` は、どれもすぐに `trap: allocation size overflow` になります。
- 原因（行番号は HEAD `53d32133` の `std/Fft.tz` のもの）: 2・3・5 の積でない長さ `n` では、`make_plan` の 343 行が、`2 * n - 1` 以上の 2・3・5 の積を `next_smooth` で探します。127 行の `doubled_to` は、`least` 以上になるまで値を 2 倍します。`least` が `2^62` を超えると、値は `2^62` の次に `-2^63`、その次に 0 へラップし、0 のまま 2 倍を繰り返します。`2^61` と `2^62` の間で、2・3・5 の積でない長さは、すべて終わりません。
- `Fft.fwd_with` などは、計画の前に線を長さ `n` まで 0 で埋めるので、普通はその確保でトラップします。形が `[0, 4]` のように線が 1 本もない入力では、確保する要素が 0 個なので計画へ進み、`n: Maybe.Some 2305843009213693953` で同じように終わらなくなります。

### B. `Fft.r2c`・`Fft.c2r` の途中の値のオーバーフロー

- 再現プログラム（`Main.tz`）:

```text
def show :: Result<Tensor<Complex<f64>>, Fft.Error> -> string = \r ->
    match r with
    | Result.Ok t -> $"{Tensor.as_array (ref t)}"
    | Result.Error e -> $"{e}"

def main :: unit -> i32 = \() ->
    let z = Tensor.of_array [2] [Complex.of 1e308 0.0, Complex.of 0.0 0.0]
    let x = Tensor.of_array [2] [1e308, 0.0]
    do! IO.puts $"fwd: {show (Fft.fwd (Tensor.view (ref z)))}"
    do! IO.puts $"r2c: {show (Fft.r2c (Tensor.view (ref x)))}"
    // 長さ 12 の実数の列の変換で、0 でない項は 8.5e307i（k = 5）と、その共役（k = 7）だけ
    let w = Tensor.of_array [12] (Array.init 12 (\k -> Complex.of 0.0 (if k == 5 then 8.5e307 elif k == 7 then -8.5e307 else 0.0)))
    let h = Tensor.of_array [7] (Array.init 7 (\k -> Complex.of 0.0 (if k == 5 then 8.5e307 else 0.0)))
    match (Fft.inv (Tensor.view (ref w)), Fft.c2r (Tensor.view (ref h))) with
    | (Result.Ok a, Result.Ok b) ->
        for i in 0 ..< 4 do
            do! IO.puts $"x[{i}]: inv {(Tensor.as_array (ref a))[i].re}, c2r {(Tensor.as_array (ref b))[i]}"
    | _ -> ()
    0
```

- 実際の結果（`tsuzuri run Main.tz`。既定、`-O0`、`-O3`、`--backend fast` で同じ）:

```text
fwd: [1e+308+0i, 1e+308+0i]
r2c: [inf+0i, inf+0i]
x[0]: inv 0, c2r 0
x[1]: inv -7.083333333333333e+306, c2r -7.083333333333331e+306
x[2]: inv 1.2268693220279546e+307, c2r inf
x[3]: inv -1.4166666666666664e+307, c2r -inf
```

- 期待する結果: `r2c` の行は `fwd` の行と、`c2r` の値は `inv` の値と、丸め誤差を除いて同じになることです。
  - `std/Fft.tz` の 1006〜1007 行（`r2c` の文書コメント）: 「The transform of real samples along the last axis: the first `n / 2 + 1` terms of `fwd`; the rest are their conjugates.」
  - 1044 行（`c2r` の文書コメント）: 「The inverse of `r2c` along the last axis, for an even number `2 (m - 1)` of real samples.」
- 原因: 偶数長の実数の変換は、長さ `n / 2` の複素数の変換 1 回で計算します。どちらの向きも、求める値の 2 倍を途中で作ります。
  - `real_forward` は、偶数番目と奇数番目の標本を実部と虚部に詰めて変換し、2 つの変換を取り出します。804〜811 行は、求める値の 2 倍を先に足し算で作り、最後に `half_scale`（`0.5 * scale`）を掛けます。詰めた変換の値そのものも、求める値の最大の 2 倍まで大きくなります（次の表の 2 行目）。
  - `real_inverse` は、844〜855 行で 2 つの項の和と差を詰めてから変換します。実部と虚部に別の標本が入るので、変換の途中の値が `inv` のものより大きくなります。

| 入力 | `fwd` か `inv` | 今の `r2c` か `c2r` |
| --- | --- | --- |
| `r2c`: `[1.7e308, 0, 0, 0]` | 3 項とも `1.7e308` | 3 項とも `inf` |
| `r2c`: `v = 5e307` の `[v, 0, 0, v, -v, 0, 0, -v]` の `k = 1` の項 | `2.9e307-7.1e307i` | `nan-infi` |
| `r2c`: `f32` の `[2e38, 0]` | 2 項とも `2e38` | 2 項とも `inf` |
| `r2c`: `[1e308, 0]`、`Norm.Forward` | 2 項とも `5e307` | 2 項とも `inf` |
| `c2r`: `k = 3` の項だけが `8.5e307i` の 8 項（長さ 14） | 絶対値が `1.2e307` 以下 | 14 個とも NaN |

奇数長は別の経路を通るので、`[1.7e308, 0, 0]` は正しい値になります。

- 見つけ方: A は、畳み込み長の計算を写したモデルを定義と比べたときに、`doubled_to` が前提とする範囲を調べて見つけました。B は、最大値に近い乱数の入力での比較です。長さが 2・3・5 の積の偶数のとき、`fwd` が有限になる 18,806 個のうち 11,874 個で `r2c` が有限でなく、`inv` が有限になる 14,044 個のうち 25 個で `c2r` が有限でない値を返しました。どちらも原因が数行の計算なので、付録はありません。

## 進め方

1. A: `next_smooth`（130 行）の先頭に `assert (least <= 2305843009213693952)`（`2^61`）を足し、129 行のコメントの前提を `1 <= least <= 2^61` に直します。
   - この範囲では、`value * 2`、`three * 3`、`five * 5` のどれもラップしません。許す長さは `2^60` までで、`Complex<f32>` でもその長さの配列は `2^63` バイトになるので、今動いている長さは 1 つも拒否しません。
   - `InvalidLength` を返す案は選びません。`2^61 - 1` などの隣の長さは確保でトラップするので、`Result` にしても、呼び出し側は大きすぎる長さを見分けられません。

2. B: `real_forward` で、標本を詰めるとき（799 行）に 0.25 を掛け、取り出すとき（811 行）に `2 * scale` を掛けます。791 行の `half_scale` は、次の 2 行に置き換えます。

```text
    let quarter = 0.25 as 'a
    let twice = (2.0 as 'a) * scale
    // 799 行
    packed[j] = Complex { re: quarter * source[origin + 2 * j * stride], im: quarter * source[origin + (2 * j + 1) * stride] }
    // 811 行
    out[dest + k * stride] = Complex { re: (er + pi) * twice, im: (ei - pr) * twice }
```

   - 変換の後（804 行の前）で小さくする案では、「現状」B の表の 2 行目が直りません。0.5 を掛けて詰め、`scale` を掛けて取り出す案では、実部と虚部がどちらも最大値に近い項で、上の 18,806 個のうち 10 個が `inf` か NaN のまま残りました。

3. B: `real_inverse` の偶数長の経路では、読んだ項に 0.5 を掛けてから足し引きし、書くときに `2 * scale` を掛けます。835 行の後に `half_one` と `twice` を足し、次の行を置き換えます。

```text
    let half_one = 0.5 as 'a
    let twice = (2.0 as 'a) * scale
    // 842・843 行
    let first = half_one * source[origin].re
    let last = half_one * source[origin + half * stride].re
    // 848〜851 行
    let sr = half_one * a.re + half_one * b.re
    let si = half_one * a.im - half_one * b.im
    let dr = half_one * a.re - half_one * b.re
    let di = half_one * a.im + half_one * b.im
    // 859・860 行
    out[dest + 2 * j * stride] = z.re * twice
    out[dest + (2 * j + 1) * stride] = z.im * twice
```

   - 2 と 3 の後は、上の乱数の比較で、`fwd` か `inv` が有限なのに `r2c` か `c2r` が有限でない入力は 0 個になりました。
   - 0.25 倍と 0.5 倍は、途中の値が非正規化数にならない限り正確なので、普通の入力の結果はビットまで変わりません。長さ 1〜130、正規化 3 種類、大きさ `1`・`2^600`・`2^-900` の `r2c` と `c2r` の 1,170 個ずつが、今とビットまで一致しました。1,024 点の `r2c` と `c2r` を 30,000 回ずつ呼ぶ CPU 時間も、今と同じ約 1.0 秒でした（macOS arm64、`-O3`）。
   - 非正規化数の入力では、最小の非正規化数の数倍の誤差が出ます。例えば `r2c [5e-324, 0]` は、今は 2 項とも `5e-324` ですが、直した後は 0 になります。

4. `tests/fft.rs` に、B の再現プログラムと表の入力を、`fwd`・`inv` と比べるテストを足します。A は、トラップで終わることを、時間の上限を付けた子プロセスで確かめるテストにします。`docs/language/05-control-and-expressions.md` と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

## 受け入れ条件

- [ ] A の再現プログラムと、長さを `3458764513820540929`（`3 * 2^60 + 1`）にしたものが、既定、`-O0`、`-O3`、`--backend fast` で、実行を始めてから 1 秒以内にトラップで終わる。
- [ ] 形が `[0, 4]` のテンソルに `n: Maybe.Some 2305843009213693953` の `Fft.fwd_with` と `Fft.r2c_with` を呼ぶと、1 秒以内にトラップで終わる。
- [ ] B の再現プログラムで、`r2c` の行が `fwd` の行と同じ値になり、`x[2]` と `x[3]` の `c2r` の値が、`inv` の値と相対誤差 `1e-14` 以内で一致する。
- [ ] B の表の 5 つの入力で、`r2c`・`c2r`（4 行目は `r2c_with`）の各項が、同じ正規化の `fwd`・`inv` の値と、結果の最大の絶対値の `1e-14` 倍（`f32` は `1e-6` 倍）以内の誤差で一致する。
- [ ] 長さ 1〜130 の普通の大きさの入力で、`r2c` と `c2r` の結果が修正前とビットまで一致する。
- [ ] `cargo nextest run --locked --test suite_numeric fft::` と `node tests/features.mjs target/debug/tsuzuri fft` が通る。

## 対象外

- `Fft.fwd`・`Fft.inv` の結果も有限にならない入力（`[1e308, 1e308]` など）。
- `Complex` の関数の途中の値のオーバーフロー（GB50）と、`Fft` の長さ 0 の軸の扱い（GD52）。後者は同じ 2 つの関数の別の行を変えるので、1 つずつマージする。
