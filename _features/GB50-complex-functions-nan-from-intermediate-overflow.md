# GB50: `Complex.pow` で 0 を 2 乗すると NaN になり、`Complex.tanh`・`exp`・`sqrt`・`log` と複素除算も、途中の値がオーバーフローかアンダーフローすると、NaN・`inf`・桁を失った値を返す

| 項目 | 内容 |
| --- | --- |
| ID | GB50 |
| 分類 | 不具合（数値の誤り。途中の値のオーバーフローとアンダーフロー） |
| 優先度 | P2（`z = z^2 + c` の反復を 0 から `Complex.pow` で計算すると、1 回目から NaN になる。ほかの形は、`f32` の `tanh` の実部が 89.5 以上のときや、`f64` の約 1e308 に近い値と 1e-291 より小さい値で起きる。エラーは出ない） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | NC01・NC21 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（分数と 90 桁の 10 進で計算した値との比較で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜4 の修正は、ソースの複製に当てて試した。複製では、GB35 と GB49 の修正も入れて、`suite_numeric` の 215 件と、`Complex` の文書の例 32 件が通った。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（NaN・`inf`・桁を失った値を、数学の値に直すだけである。公開関数の型と制約は変えない） |
| 影響 | `Complex.pow`・`tanh`・`tan`・`exp`・`sinh`・`cosh`・`sin`・`cos`・`sqrt`・`log`（`f32`・`f64`）と、`/`・`Complex.div`（`Float` の型。`Linalg` の固有ベクトルの計算も使う）。native の `-O0`・`-O3`、`--backend fast`、wasm32 で同じ値になる |
| 主な影響ファイル | `std/Complex.tz`, `tests/complex.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def main :: unit -> i32 = \() ->
    let zero = Complex.of 0.0 0.0
    do! IO.puts $"0 ^ 2: {Complex.pow zero (Complex.of 2.0 0.0)}"
    do! IO.puts $"tanh 90 (f32): {Complex.tanh (Complex.of 90.0f 0.0f)}"
    do! IO.puts $"exp 1000: {Complex.exp (Complex.of 1000.0 0.0)}"
    do! IO.puts $"sqrt 1e308: {Complex.sqrt (Complex.of 1e308 0.0)}"
    do! IO.puts $"log: {Complex.log (Complex.of 1.5e308 1.5e308)}"
    do! IO.puts $"div: {Complex.of 1e-300 0.0 / Complex.of 3.5e-323 1.5e-323}"
    0
```

- 結果（既定、`-O0`、`-O3`、`--backend fast` で同じ。wasm32 の `-O0`・`-O3` でも同じ値）:

| 行 | 実際 | 期待する値 |
| --- | --- | --- |
| `0 ^ 2` | `nan+nani` | `0+0i` |
| `tanh 90 (f32)` | `nan+nani` | `1+0i` |
| `exp 1000` | `inf+nani` | `inf+0i` |
| `sqrt 1e308` | `inf+0i` | `1e+154+0i` |
| `log` | `inf+0.7853981633974483i` | `709.9482473405542+0.7853981633974483i` |
| `div` | `2.530028166341383e+22-10842977855748782000000i` | `2.442785815777887e+22-10469082067619516000000i` |

- 期待する結果の根拠: どの値も、文書が書いている式の値で、`f32` か `f64` で表せます。
  - `tsuzuri-docs` の「Complex」（`tsuzuri-docs/docs/stdlib/numeric/complex.md`）は、`Complex.pow` を「複素累乗 $\exp(\text{exponent} \cdot \log(\text{base}))$（`0 + 0i` の `0 + 0i` 乗は `1 + 0i`）」、`Complex.log` を「主自然対数 $\ln|z| + i\,\text{arg}(z)$」と定めています。NaN になる入力があるとは書いていません。
  - 除算について、`std/Complex.tz` の 139 行は「Divides `left` by `right` using scaled Smith's algorithm to avoid intermediate overflow and underflow.」と書いています。

- 原因（行番号は `std/Complex.tz` の、HEAD `53d32133` のもの）:

| 関数 | 行 | 誤る計算 |
| --- | --- | --- |
| `pow` | 233〜236 | 指数が 0 のときだけ、底の 0 を特別に扱う。ほかの指数では、`log 0` の実部 `-inf` に指数の虚部 0 を掛けて NaN になる |
| `tanh`・`tan` | 280・259 | `sinh z / cosh z` と `sin z / cos z` を計算する。両方が `inf` になると NaN になる。`inf` にならない範囲でも、`tanh` の虚部（`tan` の実部）は大きい 2 つの数の差になり、桁を失う |
| `exp`・`sinh`・`cosh`・`sin`・`cos` | 216〜217・266・273・243・251 | `Math.exp`・`Math.cosh`・`Math.sinh` が先に `inf` になり、1 より小さい `cos` や `sin` を後から掛ける。0 を掛けると NaN になる |
| `sqrt` | 201〜207 | `(r + z.re) * half` は、`r + z.re` が最大値を超えると `inf` に、`r` が最小の非正規化数だと 0 になる |
| `log` | 224 | `Math.hypot` が、有限の成分から `inf` を返すか、非正規化数に丸めた値を返す |
| `/`・`Complex.div` | 122〜135・363〜376 | 比 `ri / rr` や積 `li * r` が、0 か非正規化数に丸められてから使われる。111〜120 行のスケーリングは、大きい値だけを調べる。被除数の片方の成分が最大値に近いと、もう片方の非正規化数にも 1/4 を掛けて桁を失う。同じ計算が 2 箇所にある |

- 同じ原因のほかの形:

| 式 | 今の結果 | 正しい値 |
| --- | --- | --- |
| `z = Complex.pow z (Complex.of 2.0 0.0) + c` の反復（`z` の初期値は 0） | 1 回目から `nan+nani` | 1 回目は `c` |
| `0 ^ (2 + 1i)`、`tan (1 + 800i)` | `nan+nani` | `0+0i`、`0+1i` |
| `tanh (20 + 1i)` の虚部 | `5.1689176813177355e-17` | `7.726035185161155e-18` |
| `exp (709.9 + 0.7853981633974483i)` | `inf+infi` | 両方の成分が `1.4293471013865737e+308` |
| `cosh (710.6 + 0.7853981633974483i)` | `inf+infi` | 両方の成分が `1.4391757976662107e+308` |
| `sinh 800`、`sin (800i)`、`cos (800i)` | `inf+nani`、`nan+infi`、`inf+nani` | `inf+0i`、`0+infi`、`inf-0i` |
| `sqrt (5e-324i)` | `0+infi` | 両方の成分が `1.5717277847026288e-162` |
| `log (5e-324 + 5e-324i)` の実部 | `-744.4400719213812` | `-744.0934983311013` |
| `(1e-25 + 1e308i) / (1e10 + 1e-320i)` の実部 | `1e-35` | `1.000988867182683e-32` |
| `(1e308 + 1.5e-323i) / (1e-310 + 0i)` の虚部 | `1.9762625833649923e-13` | `1.482196937523744e-13` |
| `1e-300 / (3.5e-323 + 1.5e-323i)`（実数 ÷ 複素数）、`Complex.div` | 上の `div` と同じ | 上の `div` と同じ |

  NaN の符号は最適化レベルで変わり、`cos (800i)` は `-O0` では `inf-nani` と表示されます。`tanh` の虚部は、普通の大きさの値でも桁を失います。実部が -5〜5、虚部が -3〜3 の乱数 600 個のうち、248 個で誤差が 64 ulp を超えました（最大は約 20,000 ulp）。

- 見つけ方: 結果を、分数（除算）と 90 桁の 10 進（ほかの関数）で計算した値と比べました。式の計算の順序だけが原因なので、モデルと付録はありません。

## 進め方

1. 除算の計算を `instance Div<Complex<'a>>` の中の 1 箇所だけに置き、`Complex.div` は `left / right`、実数 ÷ 複素数は `from_real (deref left) / deref right` にします。`div_smith` は消します。今 2 箇所にあるのは、インスタンスから `'a` の `/` を使う関数を呼ぶと、その関数が再帰とみなされて `E1019` になるからです。
   - スケーリング（352〜361 行）は、357 行の条件だけを `l_huge && Math.min (Math.abs lr) (Math.abs li) >= one` に変える。小さい方の成分が 1 より小さければ、足しても最大値を超えないので、1/4 を掛ける必要がない。この条件は `l_huge` の後に書く（先に評価すると、どの除算も約 3 ns 遅くなる）。その後で、除数の成分のうち絶対値が大きい方を `big`、小さい方を `small`、`r = small / big`、被除数の成分の絶対値の最大を `largest`（`if` ではなく `Math.max` で求める）、`m = largest * r` とする。
   - 今の式は、無限大か NaN があるとき、`small` か `largest` が 0 のとき、`r * r`・`big * big`・`m * m` がどれも 0 でないときに使う。2 乗が 0 でない値は、最小の正規化数よりずっと大きい（`f64` では約 1.6e-162 以上）ので、結果に影響する積は桁を失わない。
   - それ以外は、次の式を使う（`real_first` は、`big` が実部のとき真）。

```text
                let lost = Math.is_infinite (one / r)                // `r` is 0 or subnormal
                let tiny = m * m == zero && Math.abs big < one       // a product of the dividend may be subnormal
                let unit = tiny || big * big == zero                 // `small * r` may be subnormal
                let x = if tiny then lr / big else lr
                let y = if tiny then li / big else li
                let xr = if !lost then x * r elif Math.is_infinite (x / big) then x * small / big else x / big * small
                let yr = if !lost then y * r elif Math.is_infinite (y / big) then y * small / big else y / big * small
                let d = if unit then one + r * r else big + small * r
                let re = (if real_first then x + yr else y + xr) / d
                let im = (if real_first then y - xr else yr - x) / d
                if unit && !tiny then Complex { re: re / big, im: im / big } else Complex { re: re, im: im }
```

   - 複製では、成分が 2^-60〜2^60 の `f64` の 20,000 組の結果が、今とビット単位で同じだった。境界の近くと 0・最大値・最小値を含む 36,000 組では、誤差が 8 ulp を超える組が 1,314 から 0 になり、最大は 2.8 ulp だった（ulp は、分子の 2 つの項の大きい方で測る）。`f32` の 24,000 組でも 958 から 0 になった。時間は 1 回 4.4 ns から 6.1 ns になった（macOS arm64 の `-O3`）。
   - 分子の 2 つの項を別々に `big` で割ってから足す案は使わない。両方が `inf` になると、`inf` を返すべき成分が NaN になる。

2. `tanh` は、`a = z.re`・`b = z.im` として、次の式にします。`tan z` は `w = tanh (-z.im + z.re * i)` を求めて `w.im - w.re * i` を返します。乱数で測った誤差は最大 5.2 ulp になり、時間は 70 ns から 37 ns になりました。
   - `!(|a| >= 32)` のとき: `h = sinh a`、`d = h * h + cos b * cos b` として、実部は `h * cosh a / d`、虚部は `sin b * cos b / d`。
   - それ以外: 実部は `copysign 1 a`、虚部は `e = exp (-|a|)` として `4 * sin b * cos b * e * e`。
   - 条件を `|a| < 32` と書くと、`a` が NaN のとき 1 を返します。

3. `exp`・`sinh`・`cosh`・`sin`・`cos` の積 `r * t`（`r` は `exp x`・`cosh x`・`sinh x`、`t` は `cos` か `sin`）を、補助関数に置き換えます。`r` が有限なら `r * t` のままです。`r` が無限大で `r * t` が NaN なら `Math.sign r * t` を返します（`t` の 0 が残る）。それ以外は、`h = exp (|x| / 2)` として `Math.sign r * t * h * h` を左から計算します（`sinh` と `cosh` では、最後の `h` の前に 1/2 を掛ける）。`exp` の時間は 16 ns から 18 ns になりました。

4. 残りの関数は、次のようにします。どれも、普通の大きさの値では今の式のままです。
   - `sqrt`: 有限の `z` で `s = hypot + |z.re|` が無限大か、`s * s` が 0 のとき、`z` に 2^-4 か 2^108 を掛けて今の式で求め、結果に 2^2 か 2^-54 を掛ける。
   - `log`: `hypot` が無限大か、`Math.frexp` の指数が -125 より小さいとき、`z` を 2^k で割ってから対数を取り、`log (2^k)` を足す。
   - `pow`: 底が 0 で、指数の実部が正、虚部が有限なら `0+0i` を返す（虚部が NaN か無限大なら、今と同じ NaN のままにする）。`z^w` の絶対値は、`z` が 0 に近づくと 0 に近づく。
   - 2 のべきは `Math.ldexp`、1 は `Math.sign (Math.e())`、加算は `Math.fma` で書く。`Div` や `Ord` を制約に足すと、これらを呼ぶ利用者の総称関数が型検査で拒否される。

5. テストと文書を直します。
   - `tests/complex.rs` に、再現プログラムと「ほかの形」の式を `-O0` と `-O3` で確かめるテストを足す。期待値は、Python の `cmath` で確かめられる。Python 3.9 の複素除算には同じ桁落ちがあるので、除算の期待値は `fractions` で計算する。
   - `std/Complex.tz` の `tan`・`tanh`・`pow` の文書コメントと、`tsuzuri-docs` の「Complex」（`pow` の 0 の扱いと、`tan`・`tanh` の「Smith 法除算」）を直す。`docs/language` には、これらの関数の説明がない。

## 受け入れ条件

- [ ] 再現プログラムの 6 行が、native の `-O0`・`-O3`、`--backend fast`、wasm32 の `-O0`・`-O3` で期待する値になる（`div` は、どちらの成分も 4 ulp 以内）。
- [ ] 「ほかの形」の表の式が、同じ経路で正しい値になる（0・1・無限大は一致し、ほかは 8 ulp 以内）。`z^2 + c` の反復が NaN にならない。
- [ ] 成分が 2^-60〜2^60 の値で、`/`・`Complex.div`・`sqrt`・`log` の結果が今とビット単位で同じである。成分が -600〜600 の値で、`exp`・`sinh`・`cosh`・`sin`・`cos` も同じである。
- [ ] `0 ^ 0` が `1+0i`、`0 ^ (-1)` と `0 ^ (2 + NaN i)` が NaN、`tanh (NaN + 0i)` の実部が NaN のままである。`(1e300 + 1e-10i) / (1e-20 + 1e-320i)` の実部が `inf`、虚部が `-9.999888670826832e+19`（8 ulp 以内）のままである。
- [ ] `cargo nextest run --locked --test suite_numeric` が通る（`complex_is_pure_no_alloc_and_opt_in` の、ヒープ確保がないことの検査を含む）。

## 対象外

- 無限大か NaN の成分を持つ入力を C99 の Annex G に合わせること。`exp (inf + 0i)`・`sinh (inf + 0i)`・`tanh (inf + 0i)` などの NaN はこの修正で正しい値になるが、それ以外の規則は足さない。
- `Complex.mul` と `Complex.norm_sq` の途中のオーバーフロー。
- 実部が 1419 を超え、虚部が非正規化数の `Complex.exp`（`sinh`・`cosh`・`sin`・`cos` の同じ大きさの入力も含む）。`exp (|x| / 2)` もオーバーフローするので、`inf` のままになる。
- 絶対値が 1 に近い値の `Complex.log` の実部の精度。`hypot` を丸めた後に対数を取るので、桁を失う。
- 指数の実部が 0 以下のときの 0 の累乗（`0 ^ 0` を除く）。値が決まらないので、NaN のままにする。
- `f16` と 10 進型の、最小の正規化数に近い値の除算の精度。確かめたのは `f32` と `f64` で、`f16` と `f128` は例を 1 つずつ実行しただけである。
