# GB49: `f64` の `Math.sinh`・`cosh`・`tanh`・`asinh`・`acosh`・`atanh`・`sinc` と `f32` の `Math.atan2` の誤差が、文書の約束の 1 ulp を超え、`Math.logaddexp` は打ち消し合う引数で 1 桁も合わない

| 項目 | 内容 |
| --- | --- |
| ID | GB49 |
| 分類 | 不具合（数値の精度。文書の精度の約束との不一致） |
| 優先度 | P2（結果は最大で約 2.5 ulp ずれるだけだが、文書は 1 ulp 以内と約束している。`logaddexp` は、2 つの確率の和が 1 に近いときに有効数字がなくなる） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | NC01・D03 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（60 桁の 10 進の値との比較で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正は、ソースの複製に当てて試した。複製では、`math.ll` を LLVM 23.1.8 で作り、GB35 と GB50 の修正も入れて、`suite_numeric` の 215 件と `tests/math.mjs --nc01-only` が通った。`mpmath` を使う `tests/math.mjs` の全体は実行していない。リポジトリのテスト全体は実行していない） |
| 承認 | 要承認: D1（`Math.logaddexp` と `Math.logaddexp2` の誤差の約束を、結果が 0 に近いときだけ緩める） |
| 影響 | `f64` の 7 つの関数、`f32` の `Math.atan2`、両方の型の `Math.logaddexp`・`Math.logaddexp2`、これらを使う `Tensor` の同じ名前の関数。native の `-O0`・`-O3`、`--backend fast`、wasm32 で同じ値になる |
| 主な影響ファイル | `src/runtime/math_ext.c`（`tz_math_sinh_f64` ほか）, `src/runtime/math.c`, `src/runtime/math_dd.h`（新規）, `src/runtime/generate_math.py`, `src/runtime/math.ll`（再生成）, `tests/math.mjs`, `tests/math_reference.py`, `tests/complex.rs`, `docs/language/06-numerics-recursion-abi.md`, `docs/architecture/06-verification-and-roadmap.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
/// `got` の誤差が、有効桁 `bits` ビットの形式で何 ulp かを返す。`exact` は 60 桁で計算した値
def ulps :: i32 -> f64 -> f128 -> f64 = \bits got exact ->
    match Math.frexp got with
    | (_, e) -> (Math.abs (got as f128 - exact) / (Math.ldexp 1.0 (e - bits) as f128)) as f64

def main :: unit -> i32 = \() ->
    do! IO.puts $"sinc   {ulps 53i32 (Math.sinc 45.81400000000001) (-0.003832765842176796197944250141845409f128):.3}"
    do! IO.puts $"tanh   {ulps 53i32 (Math.tanh 0.19851) 0.1959429459944585988434012263102058f128:.3}"
    do! IO.puts $"cosh   {ulps 53i32 (Math.cosh 5.991981) 200.1045666099553940749058043674965f128:.3}"
    do! IO.puts $"sinh   {ulps 53i32 (Math.sinh 0.47936) 0.4979304527730783178903582820914204f128:.3}"
    do! IO.puts $"asinh  {ulps 53i32 (Math.asinh 1.14107) 0.9776934991587941614927258669577104f128:.3}"
    do! IO.puts $"acosh  {ulps 53i32 (Math.acosh 1.0074252689) 0.1217875030430600972057707824657407f128:.3}"
    do! IO.puts $"atanh  {ulps 53i32 (Math.atanh 0.24028) 0.2450712476081101863464447917114521f128:.3}"
    do! IO.puts $"logaddexp  {Math.logaddexp (Math.log 0.3) (Math.log 0.7)}"
    do! IO.puts $"atan2 (f32)  {ulps 24i32 (Math.atan2 5.285714f 20.714285f as f64) 0.2498408647187862633272323192849088f128:.3}"
    0
```

- 実際の結果（既定、`-O0`、`-O3`、`--backend fast` で同じ）:

```text
$ tsuzuri run Main.tz
sinc   2.265
tanh   1.740
cosh   1.650
sinh   1.476
asinh  1.460
acosh  1.377
atanh  1.245
logaddexp  -1.1102230246251565e-16
atan2 (f32)  1.388
```

- 期待する結果と根拠: `logaddexp` の行のほかは、すべて 1 以下です。`logaddexp` の厳密な値は `-8.569561064103279e-17` です。
  - `tsuzuri-docs` の「Math」（`tsuzuri-docs/docs/stdlib/numeric/math.md`）は、`Elementary<'a>` の関数について「非 NaN の結果は 1 ulp 以内の精度でターゲット・最適化レベルを問わずビット単位で一致します」と書いています。
  - `docs/language/06-numerics-recursion-abi.md` の「数学 API」は、`atan2` を含む関数について「最終計算結果の誤差は厳格に 1 ulp（Unit in the Last Place）以内に抑制されます」と書いています。

- 原因（行番号は HEAD `53d32133` のもの）: どの関数も、1 ulp 近い誤差のある途中の値を倍精度（`f32` の `atan2` は単精度）に丸めてから、さらに計算します。

| 関数 | 誤差が重なる場所 | 乱数 45,000 個のうち 1 ulp を超えた個数 | 最大（ulp） |
| --- | --- | --- | --- |
| `sinh`・`cosh` | `src/runtime/math_ext.c` の 531 行と 553 行（`expm1` の結果の加算と除算）、535〜536 行と 558〜559 行（`exp(x / 2)` の 2 乗） | 1,012・668 | 1.93・1.74 |
| `tanh` | 574 行と 577 行（`expm1` の結果の加算と除算） | 1,518 | 1.98 |
| `asinh`・`acosh` | 594 行と 615 行（`log1p` の引数の丸め）、596 行と 618 行（`log` の引数の丸め） | 133・223 | 1.47・1.83 |
| `atanh` | 634 行と 636 行（`log1p` の引数の丸め） | 157 | 1.41 |
| `sinc` | 693〜699 行（`pi * r`、`sin`、`pi * ax`、除算の 4 回の丸め） | 3,049 | 2.51 |
| `logaddexp`・`logaddexp2` | 656 行と 673 行（`log1p(exp(lo - hi))` を丸めてから `hi` に足す。符号が逆で大きさが近いと、丸めの誤差だけが残る） | 826・1,611 | 上限なし |
| `atan2`（`f32`） | `src/runtime/musl/atan2f.c` の 75 行（`y / x` を単精度に丸めてから `atanf` に渡す） | 90,000 組のうち 139 | 1.49 |

  乱数は、`sinh`・`cosh` は 0〜711、`tanh` は 0〜23、`asinh` は 0〜1e300、`acosh` は 1〜1e300、`atanh` は 0〜1、`sinc` は 0〜1e4 で、小さい値も含むように上限を変えながら取りました。`logaddexp`・`logaddexp2` は -15〜15 の 2 つの値です。`f32` の `atan2` の 90,000 組は `(i / 7, j / 7)`（1 ≤ i, j ≤ 300）で、最大は -20〜20 の別の乱数 4,000 万組で測りました。`f32` のほかの関数は `f64` で計算してから 1 回丸めるので、`logaddexp` と `logaddexp2` を除いて、1 ulp を超えません。`exp`・`log`・`sin`・`atan`・`expm1`・`log1p` も、測った範囲では 1 ulp に収まっています。

- 今のテストで見つからなかった理由: `tests/math.mjs` は、31 行の `elementary` の 15 個の関数だけを `mpmath` の値と比べます。NC01 が足した関数は、native と wasm32 の値が同じことだけを確かめます（345 行から）。`f32` の `atan2` は比べていますが、1 ulp を超える組は 0.1% しかなく、入力に含まれていません。
- 見つけ方: 60 桁の 10 進の計算と結果を比べました。誤差は式の丸めの回数で説明できるので、モデルと付録はありません。

## 進め方

1. `f64` の 7 つの関数と `logaddexp`・`logaddexp2` は、途中の値を 2 つの `double` の和（double-double）で持ち、最後に 1 回だけ丸めます。`src/runtime/math.c` の `dd_add`・`dd_multiply`・`dd_divide` を `src/runtime/math_dd.h`（新規）に移して両方の C ファイルで使い、次の 3 つを足します。表は同梱のものを使います。
   - `exp_dd`: `src/runtime/musl/exp.c` の表と多項式で、最後の `scale + scale * tmp` を足す前の 2 つの値で返す。2 のべきは指数として別に返し、最後に `scalbn` で掛ける（709.78 を超える `sinh` と `cosh` がオーバーフローしない）。
   - `log_dd`: `src/runtime/musl/pow.c` の `log_inline` と同じ計算。上位と下位を返す。
   - `log1p_dd(w)`: `u = 1 + w` と、その丸めの残りを求め、`log_dd(u)` に `(残り + w の下位) / u` を足す。

   | 関数 | 直した後の式（`ax = \|x\|`。途中の値は、すべて double-double） | 最大（ulp） | 1 回の時間（ns） |
   | --- | --- | --- | --- |
   | `sinh`・`cosh` | (`exp(ax)` ∓ `exp(-ax)`) / 2。`sinh` は、`ax < 0.25` では `x` に級数の残りを足す | 0.52・0.51 | 11.5 → 8.3・11.2 → 7.6 |
   | `tanh` | (`exp(ax)` − `exp(-ax)`) / (`exp(ax)` + `exp(-ax)`)。`ax < 0.25` では `sinh` と `cosh` の級数の商 | 0.54 | 12.0 → 21.0 |
   | `asinh` | `log(ax + sqrt(ax² + 1))`。`ax < 0.25` では `log1p(ax + ax² / (1 + sqrt(1 + ax²)))` | 0.65 | 8.5 → 16.1 |
   | `acosh` | `log(x + sqrt(x² - 1))`。`x < 2` では、`t = x - 1` として `log1p(t + sqrt(2t + t²))` | 0.50 | 6.6 → 17.6 |
   | `atanh` | `log1p(2ax / (1 - ax)) / 2` | 0.50 | 12.9 → 26.6 |
   | `sinc` | `sin(pi * r) / (pi * ax)`。`r` は最も近い整数までの距離で、厳密に求まる。`r > 0.25` では `cos(pi * (0.5 - r))` | 0.77 | 28.1 → 35.4 |
   | `logaddexp`・`logaddexp2` | `hi + log1p(exp(lo - hi))`。`lo - hi < -60` では `hi + exp(lo - hi)` | D1 の範囲の 0.51 倍・0.57 倍 | 27.1 → 21.0・14.4 → 43.7 |

   - 右の 2 列は、この修正をソースの複製に入れて測った値です（最大は「現状」の表と同じ乱数 45,000 個、時間は macOS arm64 の `-O2`）。遅くなる関数もありますが、約束した精度を優先します。
   - `tanh`・`asinh`・`atanh` は、`ax < 2^-28` で `x` を返します。`asinh` と `acosh` は、2^28 以上で `log(ax) + ln 2` にします（`ax²` がオーバーフローしない）。NaN・無限大・定義域の外の処理は残します。
   - `dd_multiply` は値を 2^27 倍するので、1.3e300 を超える値を渡すと NaN になります。`logaddexp` の `-60` の分岐は、この掛け算より前に置きます。
   - `exp_dd` で表を引く添字は、`exp.c` と同じ `idx = 2 * (ki % N)` のまま書きます。`i = ki % N` をほかの計算にも使うと、`math.ll` に `getelementptr i8, ptr <表>, i64 %n` ができます。この形の `math.ll` を LLVM 23.1.8 で wasm32 の `-O0` のオブジェクトにすると、`sinh` を使うモジュールが無効になりました（`i64.load` のアドレスが `i64` になる）。`math.ll` を作ったら、この形がないことを確かめます。
   - FDLIBM の分岐に置き換える案は使いません。`cosh` は 1 ulp に収まりますが、`sinh` は 1.69 ulp、`tanh` は 1.93 ulp のままで、`asinh`・`acosh`・`atanh` は今の式がすでに FDLIBM のものです。

2. `f32` の `atan2` は、`src/runtime/math.c` で `(float)atan2((double)y, (double)x)` にします。ここの `atan2` は、改名した musl の `f64` の関数です。誤差は D03 の測定で最大 1.035 ulp なので、単精度へ 1 回丸めた誤差は 0.51 ulp 以下です。`src/runtime/generate_math.py` の `sources` から `atan2f` を外します。複製では、同じ 4,000 万組の最大が 0.50 ulp、1 回の時間が 14 ns から 18 ns になりました。`Math.atan2 inf 1.0f` のような値も、`1.5707963` から、π/2 に最も近い `1.5707964` に変わります。0・無限大・NaN の組の結果のうち、ほかに変わるものはありません。`f64` の `Math.atan2` のルーチンを使う案は、1 回 323 ns かかるので選びません。

3. テストを足します。
   - `tests/math.mjs` の `elementary` と `tests/math_reference.py` の `reference` に、7 つの関数と `logaddexp`・`logaddexp2` を足し、1 ulp（`logaddexp` は D1 の範囲）で比べる。入力には、式が変わる境界（0.25、2^-28、2、2^28）、`sinh` と `cosh` の 709.78〜710.48、`acosh` の `1 + 2^-52`、`atanh` の `1 - 2^-53`、`sinc` の整数の隣を入れる。
   - `f32` の `atan2` に、1 ulp を超える組（`(5.285714, 20.714285)` と、`i / 7`・`j / 7` の組）を足す。
   - `tests/complex.rs` の `extended_math_and_int_builtins_accuracy_and_edges` は、許す誤差が 1e-14 で、CI で動く唯一の値の検査である。再現プログラムを足し、各行が 1 以下であることを確かめる。
4. `math_ext.c` の 524 行のコメント、`docs/architecture/06-verification-and-roadmap.md` の初等超越関数の段落（今は `f64` の `atan2` だけを直したと書いている）、`docs/language/06-numerics-recursion-abi.md` の「高精度化された独自の `f64 atan2` ルーチン」の文、`tsuzuri-docs` の「Math」（D1）を直し、`node scripts/gen-docs.mjs` を実行します。

## 受け入れ条件

- [ ] 再現プログラムの `logaddexp` 以外の 8 行が、native の `-O0`・`-O3` と `--backend fast` で 1 以下になる。`logaddexp` の行と `-8.569561064103279e-17` の差が 2^-59 以下になる。
- [ ] `node tests/math.mjs target/debug/tsuzuri`（`mpmath` を入れた Python を `TSUZURI_MATH_PYTHON` で指定する）が、足した関数と入力を含めて、native と wasm32 の `-O0`・`-O3` で通る（`mpmath` の値との差が 1 ulp 以下、`logaddexp`・`logaddexp2` は D1 の範囲で、4 つの結果がビット単位で同じ）。
- [ ] `(i / 7, j / 7)`（1 ≤ i, j ≤ 300）の `f32` の `Math.atan2` で、1 ulp を超える組が 0 になる。
- [ ] 特殊な値が今と同じである: `sinh`・`tanh`・`asinh`・`atanh` の ±0、`cosh 0.0` の 1、`acosh 1.0` の 0、`acosh 0.5` の NaN、`atanh 1.0` の `inf`、`sinc` の 0 で 1、0 以外の整数と無限大で 0、`logaddexp x (-inf)` の `x`、`logaddexp 1.7e308 (-1.7e308)` の `1.7e308`。
- [ ] `python3 -I src/runtime/generate_math.py --check` と `cargo nextest run --locked --test suite_numeric` が通る。

## 決定事項

- **D1**（既定案）: `Math.logaddexp`・`Math.logaddexp2` の約束を、「誤差は、結果の 1 ulp と 2^-59 の大きい方以下」にします。`f64` では結果の絶対値が 2^-7 以上なら、`f32` では 2^-36 以上なら、今の文書と同じ 1 ulp です。2^-60 にすると、`f32` の `logaddexp2` が、`f64` の誤差と単精度への丸めの和で範囲を超えます（結果が 2^-37 の近くで、最大 1.14 倍）。結果が 0 に近いときも 1 ulp にするには、`exp` と `log1p` を 100 ビットを超える精度で計算する必要があり、どの引数でも遅くなります。計算を変えず、文書に「結果が 0 に近いと誤差の上限がない」と書く案は、確率の対数の和を求める普通の使い方で有効数字がなくなるので選びません。

## 対象外

- 誤差を 0.5 ulp（正確な丸め）にすること。文書は、正確な丸めとは区別すると書いている。
- `exp`・`log`・`sin` など、1 ulp に収まっている関数。
- `Math.floor_div` と `Math.ieee_remainder`。GB35 で直す。`src/runtime/math_ext.c` と `src/runtime/math.ll` を両方が変えるので、1 つずつマージする。
