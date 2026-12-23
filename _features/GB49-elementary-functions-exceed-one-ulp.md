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
| 起票 | 2026-12-23（60 桁の 10 進の値との比較で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。double-double の案（D2 の採らない案）は、ソースの複製に当てて試した。複製では、`math.ll` を LLVM 23.1.8 で作り、GB35 と GB50 の修正も入れて、`suite_numeric` の 215 件と `tests/math.mjs --nc01-only` が通った。`mpmath` を使う `tests/math.mjs` の全体は実行していない。リポジトリのテスト全体は実行していない。2026-12-24 に、既定案を性能を優先する案へ替え、HEAD `f9bf9498` の複製に当てて試した（D-75）） |
| 承認 | 承認済み（2026-12-24、D-75）: D1（`Math.logaddexp` と `Math.logaddexp2` の誤差の約束を、結果が 0 に近いときだけ緩める）と D2（double-double を使わず、低位の項を最後の 1 段だけで足す式に替える。どの関数も今より遅くしない） |
| 影響 | `f64` の 7 つの関数、`f32` の `Math.atan2`、両方の型の `Math.logaddexp`・`Math.logaddexp2`、これらを使う `Tensor` の同じ名前の関数。native の `-O0`・`-O3`、`--backend fast`、wasm32 で同じ値になる |
| 主な影響ファイル | `src/runtime/math_ext.c`（`tz_math_sinh_f64` ほか）, `src/runtime/musl/atan2f.c`（削除）, `src/runtime/generate_math.py`, `src/runtime/math.ll`（再生成）, `tests/math_minimax.py`（新規）, `tests/math.mjs`, `tests/math_reference.py`, `tests/complex.rs`, `docs/language/06-numerics-recursion-abi.md`, `docs/architecture/06-verification-and-roadmap.md` |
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

1. `src/runtime/math_ext.c` の 7 つの関数と `logaddexp`・`logaddexp2` を、[付録](#付録-測ったソース)のソースに置き換えます（524 行のコメントから `tz_math_sinc_f32` まで）。表は、同梱の `exp` と `log` のもの（`exp_data.h`、`log_data.h`）を使います。`exp` と `log` は、最後の加算の前の「上位 + 下位」の形で使い、下位の項と一緒に 1 回だけ丸めます。FMA も double-double の演算も使いません。

   | 関数 | 直した後の式（`ax = \|x\|`） |
   | --- | --- |
   | `sinh`・`cosh` | `exp(ax)` と `exp(-ax)` は、引数の縮小を共有し、多項式の奇数次の符号だけを変えて求める。`ax ≥ 22` では `exp(-ax)` を省き、1/8 倍で計算して最後に 4 倍する（709.78 を超えてもオーバーフローしない）。`sinh` の `ax < 0.35` は多項式 |
   | `tanh` | `ax < 0.55` は多項式。それより上は `1 - 2 / (exp(2ax) + 1)` で、除算は 1 回。`exp` は表を引かず、多項式だけで求める。`ax ≥ 20` は ±1 |
   | `asinh` | `ax < 0.525` は多項式。それより上は `s = sqrt(ax² + 1)`、`u = ax + s` として `log(u)`。`s - ax` は厳密に求まり、`1 / u` に近いので、除算なしで `sqrt` と加算の丸めの残りを補正する |
   | `acosh` | `x < 1.5` は `2 asinh(sqrt((x - 1) / 2))`（`asinh` と同じ多項式）。それより上は `asinh` と同じ形 |
   | `atanh` | `ax < 0.25` は多項式。それより上は `log((1 + ax) / (1 - ax)) / 2` で、除算は 1 回。商の残りは、上位 24 ビットどうしの厳密な積から求める |
   | `sinc` | `ax = n + r`（`\|r\| ≤ 1/2`、厳密）として `(-1)^n * r * S(r²) / ax`。`S(r²)` は `sinc(r)` の多項式で、π は係数の中にだけある。`fmod` と `sin` を呼ばない |
   | `logaddexp`・`logaddexp2` | `hi + log(1 + exp(lo - hi))`。`exp` の 2 つの部分を足さずに `log` の表へ渡す。`lo - hi ≤ -40`（底が 2 では -60）では `hi + exp(lo - hi)` |
   | `atan2`（`f32`） | 2 つの引数を `f64` に変換し、小さい方 / 大きい方の 1 回の除算と、`atan` の多項式で求める。象限は、分岐ではなく 8 個の表で選ぶ |

   - 時間と精度の実測は D2 の表にあります。
   - `Math.atan2 inf 1.0f` のような値は、`1.5707963` から、π/2 に最も近い `1.5707964` に変わります。0・無限大・NaN・非正規化数の結果のうち、ほかに変わるものはありません。
   - 2^28 以上の `asinh`・`acosh` は `log(ax) + ln 2` にします（`ax²` がオーバーフローしない）。
   - `atan2`（`f32`）の 2 つの引数は、付録のとおり 1 つの `<2 x float>` で変換します。スカラーの変換（x86-64 の `cvtss2sd`）を 2 回使うと、書き込み先のレジスタの上位が前の値に依存するため、連続する呼び出しが並列に進みません（Rosetta で 71 サイクルが 20 サイクルになりました）。
   - 表の添字は、`exp.c` と同じ `idx = 2 * (ki % N)` のまま書きます。`i = ki % N` をほかの計算にも使うと、`math.ll` に `getelementptr i8, ptr <表>, i64 %n` ができます。この形の `math.ll` を LLVM 23.1.8 で wasm32 の `-O0` のオブジェクトにすると、`sinh` を使うモジュールが無効になりました（`i64.load` のアドレスが `i64` になる）。付録のソースから作った `math.ll` には、この形がありません。
2. `src/runtime/generate_math.py` の `sources` から `atan2f` を外し、`src/runtime/musl/atan2f.c` を削除します。記号 `tz_math_atan2_f32` は、付録の関数が定義します。`math.ll` を、固定した LLVM 22.1.8 で作り直します。
3. 多項式の係数を計算するスクリプトを `tests/math_minimax.py`（新規、約 50 行、`mpmath` の 60 桁）に置きます。`z = x²` の区間 `(0, b]` で、相対誤差の最大値を最小にする多項式を Remez の方法で求め、係数を `double` に丸めます。次の条件で実行すると、付録の係数がすべて同じ値で得られました。

   | 対象 | 近似する関数 | `b` | 次数 | 相対誤差 |
   | --- | --- | --- | --- | --- |
   | `sinh` | `(sinh(x) / x - 1) / z` | 0.35² | 4 | 2^-61.6 |
   | `tanh` | `(tanh(x) / x - 1) / z` | 0.55² | 10 | 2^-60.7 |
   | `tanh` の `exp`（偶数次） | `(cosh(x) - 1) / z` | 0.1203 | 5 | 2^-70.6 |
   | `tanh` の `exp`（奇数次） | `(sinh(x) / x - 1) / z`（重み `x³`） | 0.1203 | 4 | 2^-64.0 |
   | `asinh`・`acosh` | `(asinh(x) / x - 1) / z` | 0.28 | 11 | 2^-58.5 |
   | `atanh` | `(atanh(x) / x - 1) / z` | 0.25² | 8 | 2^-62.8 |
   | `sinc` | `(sinc(x) - 1 + π² z / 6) / z²`（重み `z² / sinc(x)`） | 0.25 | 6 | 2^-61.2 |
   | `atan2`（`f32`） | `(atan(x) / x - 1) / z` | 1 | 9 | 2^-31.4 |

4. テストを足します。
   - `tests/math.mjs` の `elementary` と `tests/math_reference.py` の `reference` に、7 つの関数と `logaddexp`・`logaddexp2` を足し、1 ulp（`logaddexp` は D1 の範囲）で比べる。入力には、式が変わる境界（`sinh` の 0.35・22、`tanh` の 0.55・20、`asinh` の 0.525、`acosh` の 1.5、`atanh` の 0.25、`sinc` の 0.5・2^52、`asinh` と `acosh` の 2^28、`logaddexp` の差 -40、`logaddexp2` の差 -60）、`sinh` と `cosh` の 709.78〜710.48、`acosh` の `1 + 2^-52`、`atanh` の `1 - 2^-53`、`sinc` の整数の隣を入れる。
   - `f32` の `atan2` に、1 ulp を超える組（`(5.285714, 20.714285)` と、`i / 7`・`j / 7` の組）を足す。
   - `tests/complex.rs` の `extended_math_and_int_builtins_accuracy_and_edges` は、許す誤差が 1e-14 で、CI で動く唯一の値の検査である。再現プログラムを足し、各行が 1 以下であることを確かめる。
5. `docs/architecture/06-verification-and-roadmap.md` の初等超越関数の段落（今は `f64` の `atan2` だけを直したと書いている）、`docs/language/06-numerics-recursion-abi.md` の「高精度化された独自の `f64 atan2` ルーチン」の文、`tsuzuri-docs` の「Math」（D1）を直し、`node scripts/gen-docs.mjs` を実行します。

## 受け入れ条件

- [ ] 再現プログラムの `logaddexp` 以外の 8 行が、native の `-O0`・`-O3` と `--backend fast` で 1 以下になる。`logaddexp` の行と `-8.569561064103279e-17` の差が 2^-59 以下になる。
- [ ] `node tests/math.mjs target/debug/tsuzuri`（`mpmath` を入れた Python を `TSUZURI_MATH_PYTHON` で指定する）が、足した関数と入力を含めて、native と wasm32 の `-O0`・`-O3` で通る（`mpmath` の値との差が 1 ulp 以下、`logaddexp`・`logaddexp2` は D1 の範囲で、4 つの結果がビット単位で同じ）。
- [ ] `(i / 7, j / 7)`（1 ≤ i, j ≤ 300）の `f32` の `Math.atan2` で、1 ulp を超える組が 0 になる。
- [ ] 特殊な値が今と同じである: `sinh`・`tanh`・`asinh`・`atanh` の ±0、`cosh 0.0` の 1、`acosh 1.0` の 0、`acosh 0.5` の NaN、`atanh 1.0` の `inf`、`sinc` の 0 で 1、0 以外の整数と無限大で 0、`logaddexp x (-inf)` の `x`、`logaddexp 1.7e308 (-1.7e308)` の `1.7e308`。
- [ ] 10 個の関数のどれも、命令数が修正の前を超えない。`-O3` の native で、D2 の表の範囲の乱数 4,096 個に関数を 5,000 回ずつ適用し、結果の和を表示するプログラムを関数ごとに作り、`/usr/bin/time -l`（Linux では `perf stat -e instructions`）の値を比べる。CI では測らない。
- [ ] `src/runtime/math.ll` に `getelementptr i8, ptr <表>, i64` の形がない。
- [ ] `python3 -I src/runtime/generate_math.py --check` と `cargo nextest run --locked --test suite_numeric` が通る。

## 決定事項

- **D1**（既定案）: `Math.logaddexp`・`Math.logaddexp2` の約束を、「誤差は、結果の 1 ulp と 2^-59 の大きい方以下」にします。`f64` では結果の絶対値が 2^-7 以上なら、`f32` では 2^-36 以上なら、今の文書と同じ 1 ulp です。2^-60 にすると、`f32` の `logaddexp2` が、`f64` の誤差と単精度への丸めの和で範囲を超えます（結果が 2^-37 の近くで、最大 1.14 倍）。結果が 0 に近いときも 1 ulp にするには、`exp` と `log1p` を 100 ビットを超える精度で計算する必要があり、遅くなります。D2 の式でも、2^-59 より小さい上限を遅くせずに約束する方法は見つかりませんでした。計算を変えず、文書に「結果が 0 に近いと誤差の上限がない」と書く案は、確率の対数の和を求める普通の使い方で有効数字がなくなるので選びません。

- **D2**（既定案）: 途中の値を double-double で計算せず、「最後の 1 回の加算の前まで、上位と、小さい下位の 2 つで持つ」式（「進め方」1）にします。1 ulp を超える原因は、1 ulp 近い誤差のある値を丸めてから計算を続けることなので、丸めを最後の 1 回にすれば直ります。下位の項は 2^-60 程度の相対誤差でよく、double-double の乗算と除算は要りません。

  | 関数（測った範囲） | 最大（ulp） | 1 回の時間（ns） 今 → D2 | 命令数 今 → D2 | double-double の時間（ns）・命令数 |
  | --- | --- | --- | --- | --- |
  | `sinh`（-5〜5） | 0.54 | 9.8 → 4.1 | 128 → 87 | 9.0・167 |
  | `cosh`（-5〜5） | 0.51 | 9.5 → 3.5 | 123 → 83 | 8.4・158 |
  | `tanh`（-5〜5） | 0.84 | 9.2 → 7.3 | 126 → 106 | 20.9・221 |
  | `asinh`（-5〜5） | 0.76 | 8.9 → 5.8 | 125 → 92 | 15.7・180 |
  | `acosh`（1〜10） | 0.80 | 6.1 → 5.0 | 105 → 86 | 16.4・173 |
  | `atanh`（-1〜1） | 0.59 | 12.2 → 6.1 | 138 → 91 | 25.9・186 |
  | `sinc`（-10〜10） | 0.72 | 21.4 → 7.5 | 174 → 103 | 30.6・251 |
  | `logaddexp`（-15〜15） | D1 の範囲の 0.71 倍 | 11.8 → 10.4 | 172 → 153 | 20.6・222 |
  | `logaddexp2`（-15〜15） | D1 の範囲の 0.88 倍 | 11.1 → 10.9 | 168 → 159 | 43.9・305 |
  | `atan2`（`f32`、-10〜10） | 0.51 | 15.4 → 4.7 | 115 → 80 | 19.6・142 |

  - 時間と命令数は、macOS arm64（M1 Max）の `-O3` で、独立な呼び出しを続けたときの値です。前の結果を次の引数に使う遅延も、小さい値・大きい値・境界を含む 34 の範囲のサイクル数と命令数も、すべて今以下です。差が最も小さいのは、`acosh` の 3〜10,000（15.3 → 15.2 サイクル、101 → 86 命令）です。
  - 最大の誤差は、範囲ごとに 40 万個以上の乱数を MPFR の 200 ビットの値と比べたもので、境界の近くは 300 万〜900 万個を足しました。
  - arm64、x86-64（Rosetta）、wasm32 の `-O0` と `-O3` の結果は、関数ごとに 200 万個の入力でビット単位で同じです。
  - 大きさも減ります。10 個の関数のコードと定数は 31,868 バイトから 26,128 バイトになり（double-double は 27,880 バイト）、増える表は `atan2` の 128 バイトだけです。`math.ll` のテキストは 371,210 バイトから 397,551 バイトに増えますが、コンパイルの時間は変わりません。
  - 付録のソースから LLVM 23.1.8 で作った `math.ll` で、`suite_numeric` の 215 件と、`tests/math.mjs` の `--nc01-only`・`--elementary-only` が通り、再現プログラムの 8 行はすべて 0.54 以下になりました。固定した LLVM 22.1.8 では作っていません。
  - 測った範囲に、今より遅い引数はありません。x86-64 の実機では測っていません。Rosetta では、10 個すべてのサイクル数が減りました。
  - 採らない案は、すべての途中の値を double-double にする案（最大 0.77 ulp）です。表のとおり、`sinh` と `cosh` のほかは今より遅くなります。
  - FDLIBM の分岐に置き換える案も採りません。`sinh` は 1.69 ulp、`tanh` は 1.93 ulp のままで、`asinh`・`acosh`・`atanh` は今の式がすでに FDLIBM のものです。`f32` の `atan2` に `f64` の `Math.atan2` のルーチンを使う案は、1 回 323 ns かかるので採りません。

## 対象外

- 誤差を 0.5 ulp（正確な丸め）にすること。文書は、正確な丸めとは区別すると書いている。
- `exp`・`log`・`sin` など、1 ulp に収まっている関数。
- `Math.floor_div` と `Math.ieee_remainder`。GB35 で直す。`src/runtime/math_ext.c` と `src/runtime/math.ll` を両方が変えるので、1 つずつマージする。

## 付録: 測ったソース

D2 の値を測った `src/runtime/math_ext.c` の部分です。`<math.h>` の定数のほかは、同じファイルと同梱の musl の定義だけを使います。

```c
/* Hyperbolic and inverse hyperbolic functions, logaddexp, sinc and the f32 atan2 (<= 1 ulp).
 * One rounding decides the result: the last step adds a small low part to a high part that is exact or keeps its error.
 * The tables are those of exp and log. The polynomials are minimax (Remez) fits; tests/math_minimax.py computes them.
 */
#include "libm.h"
#include "exp_data.h"
#include "log_data.h"

#define TZ_INLINE static inline __attribute__((always_inline))

typedef struct { double high, low; } tz_pair;

/* The first 24 bits: the product of two heads, and of a head and a constant with 29 bits, is exact. */
TZ_INLINE double tz_head(double x) { return (double)(float)x; }

/* exp(x + tail) = scale * (1 + rest) without the last rounding (error below 2^-61); 0 <= |x| < 700. */
TZ_INLINE tz_pair tz_exp_parts(double x, double tail) {
    double kd = __exp_data.invln2N * x + __exp_data.shift;
    uint64_t ki = asuint64(kd), idx = 2 * (ki % (1 << EXP_TABLE_BITS));
    kd -= __exp_data.shift;
    double r = x + kd * __exp_data.negln2hiN + kd * __exp_data.negln2loN, r2 = r * r;
    double rest = (asdouble(__exp_data.tab[idx]) + tail) + r + r2 * (__exp_data.poly[0] + r * __exp_data.poly[1]) + r2 * r2 * (__exp_data.poly[2] + r * __exp_data.poly[3]);
    return (tz_pair){ asdouble(__exp_data.tab[idx + 1] + (ki << (52 - EXP_TABLE_BITS))), rest };
}

TZ_INLINE tz_pair tz_exp2_parts(double x, double tail) {
    double kd = x + __exp_data.exp2_shift;
    uint64_t ki = asuint64(kd), idx = 2 * (ki % (1 << EXP_TABLE_BITS));
    kd -= __exp_data.exp2_shift;
    double r = x - kd, r2 = r * r;
    const double *c = __exp_data.exp2_poly;
    double rest = (asdouble(__exp_data.tab[idx]) + tail * c[0]) + r * c[0] + r2 * (c[1] + r * c[2]) + r2 * r2 * (c[3] + r * c[4]);
    return (tz_pair){ asdouble(__exp_data.tab[idx + 1] + (ki << (52 - EXP_TABLE_BITS))), rest };
}

/* log(u + u_low) + more * log(2) + tail for a normal u >= 1.06; the unrounded sum has an absolute error of about 2^-61. */
TZ_INLINE tz_pair tz_log_parts(double u, int has_low, double u_low, int more, double tail) {
    uint64_t ix = asuint64(u), tmp = ix - 0x3fe6000000000000;
    int i = (tmp >> (52 - LOG_TABLE_BITS)) % (1 << LOG_TABLE_BITS);
    double kd = (double)((int)((int64_t)tmp >> 52) + more), z = asdouble(ix - (tmp & 0xfffULL << 52));
    double low_part = has_low ? u_low * asdouble(0x3ff0000000000000 - (tmp & 0xfffULL << 52)) - __log_data.tab2[i].clo : -__log_data.tab2[i].clo;
    double r = (z - __log_data.tab2[i].chi) + low_part;
    r *= __log_data.tab[i].invc;
    double r2 = r * r;
    const double *a = __log_data.poly;
    double w = kd * __log_data.ln2hi + __log_data.tab[i].logc, high = w + r;
    double low = w - high + r + (kd * __log_data.ln2lo + tail);
    return (tz_pair){ high, low + r2 * a[0] + r * r2 * (a[1] + r * a[2] + r2 * (a[3] + r * a[4])) };
}

/* sinh(x) / x - 1 for |x| < 0.35, z = x^2; relative error of the result 2^-61. */
TZ_INLINE double tz_sinh_tail(double z) {
    double z2 = z * z;
    return z * (0x1.5555555555559p-3 + z * 0x1.111111110f48ap-7 + z2 * (0x1.a01a01b0d8cf0p-13 + z * 0x1.71ddf5b35193ap-19 + z2 * 0x1.af63ae2e0e202p-26));
}

/* (exp(ax) - exp(-ax)) / 2 with `minus`, else (exp(ax) + exp(-ax)) / 2; ax < 711. */
TZ_INLINE double tz_half_exp_sum(double ax, int minus) {
    if (ax >= 22.0) { /* exp(-ax) is below 2^-63 of the result */
        tz_pair e = tz_exp_parts(ax, -0.0);
        double eighth = asdouble(asuint64(e.high) - (3ULL << 52)); /* exp(ax) itself can overflow */
        return (eighth + eighth * e.low) * 4.0;
    }
    /* The two exponentials share the reduction: r changes its sign, so only the odd terms do. */
    double kd = __exp_data.invln2N * ax + __exp_data.shift;
    uint64_t ki = asuint64(kd), up = 2 * (ki % (1 << EXP_TABLE_BITS)), down = 2 * (-ki % (1 << EXP_TABLE_BITS));
    kd -= __exp_data.shift;
    double r = ax + kd * __exp_data.negln2hiN + kd * __exp_data.negln2loN, r2 = r * r;
    double even = r2 * (__exp_data.poly[0] + r2 * __exp_data.poly[2]), odd = r + r * r2 * (__exp_data.poly[1] + r2 * __exp_data.poly[3]);
    double e = asdouble(__exp_data.tab[up + 1] + (ki << (52 - EXP_TABLE_BITS)) - (1ULL << 52));
    double i = asdouble(__exp_data.tab[down + 1] + (-ki << (52 - EXP_TABLE_BITS)) - (1ULL << 52));
    double e_low = e * (asdouble(__exp_data.tab[up]) + (even + odd)), i_low = i * (asdouble(__exp_data.tab[down]) + (even - odd));
    double high = minus ? e - i : e + i;
    return high + (minus ? ((e - high) - i) + (e_low - i_low) : ((e - high) + i) + (e_low + i_low));
}

double tz_math_sinh_f64(double x) {
    double ax = __builtin_fabs(x), res;
    if (ax < 0.35) res = ax + ax * tz_sinh_tail(ax * ax);
    else if (ax < 711.0) res = tz_half_exp_sum(ax, 1);
    else res = x != x ? x : INFINITY;
    return __builtin_copysign(res, x);
}

float tz_math_sinh_f32(float x) {
    return (float)tz_math_sinh_f64((double)x);
}

double tz_math_cosh_f64(double x) {
    double ax = __builtin_fabs(x);
    if (ax < 711.0) return tz_half_exp_sum(ax, 0);
    return x != x ? x : INFINITY;
}

float tz_math_cosh_f32(float x) {
    return (float)tz_math_cosh_f64((double)x);
}

double tz_math_tanh_f64(double x) {
    double ax = __builtin_fabs(x), res;
    if (ax >= 20.0) return __builtin_copysign(1.0, x);
    if (ax < 0.55) {
        double z = ax * ax, z2 = z * z, z4 = z2 * z2;
        /* The constant term is added last, so that p has one rounding. */
        double p = -0x1.555555555554fp-2 + (z * 0x1.11111111107ebp-3 + (z2 * (-0x1.ba1ba1b981b0ep-5 + z * 0x1.664f485a554b2p-6)
            + z4 * ((-0x1.226e2f30b7e7ep-7 + z * 0x1.d6d29fe744f30p-9) + z2 * (-0x1.7d90099990c93p-10 + z * 0x1.34855e3dc96a4p-11)
            + z4 * (-0x1.e98080e4feda6p-13 + z * 0x1.5da330498b46dp-14 + z2 * -0x1.4782296a3d57cp-16))));
        res = ax + ax * z * p;
    } else {
        if (x != x) return x;
        /* 1 - 2 / (exp(2 ax) + 1); exp(2 ax) = 2^k (1 + r + rest), |r| <= ln(2) / 2 */
        double kd = ax * (2 * 1.44269504088896338700) + 0x1.8p52;
        uint64_t ki = asuint64(kd);
        kd -= 0x1.8p52;
        double r = 2.0 * ax - kd * 6.93147180369123816490e-01, tail = kd * -1.90821492927058770002e-10;
        double near_r = r + tail, z = near_r * near_r, z2 = z * z;
        double even = (0x1.0000000000000p-1 + z * 0x1.555555555555cp-5) + z2 * ((0x1.6c16c16c13ee3p-10 + z * 0x1.a01a01b192a07p-16) + z2 * (0x1.27e4c4d9363e8p-22 + z * 0x1.1f958371821d6p-29));
        double odd = (0x1.555555555555cp-3 + z * 0x1.111111110eb7ep-7) + z2 * ((0x1.a01a01b3cfc48p-13 + z * 0x1.71ddef5f77d58p-19) + z2 * 0x1.af6d29518e77bp-26);
        double scale = asdouble((ki << 52) + 0x3ff0000000000000);
        double sum = scale + 1.0, part = scale * r, near = sum + part, more = scale * (tail + z * (even + near_r * odd)), d = near + more;
        double low = ((scale - sum) + 1.0) + ((sum - near) + part) + ((near - d) + more);
        double q = 2.0 / d, high = 1.0 - q;
        res = high + (((1.0 - high) - q) + q * (q * 0.5) * low);
    }
    return __builtin_copysign(res, x);
}

float tz_math_tanh_f32(float x) {
    return (float)tz_math_tanh_f64((double)x);
}

/* asinh(y) / y - 1 for z = y^2 <= 0.28, relative error of the result 2^-59; acosh(1 + t) = 2 asinh(sqrt(t / 2)). */
TZ_INLINE double tz_asinh_tail(double z) {
    double z2 = z * z, z4 = z2 * z2;
    double p = (-0x1.5555555555513p-3 + z * 0x1.333333332b209p-4) + z2 * (-0x1.6db6db684313ap-5 + z * 0x1.f1c71a981b86bp-6)
        + z4 * ((-0x1.6e8b73ab38bcfp-6 + z * 0x1.1c4bc18eb3b0bp-6) + z2 * (-0x1.c95787733540cp-7 + z * 0x1.7893debf7228ep-7) + z4 * ((-0x1.359283e441e10p-7 + z * 0x1.da3ccbf73a672p-8) + z2 * (-0x1.205d8ac04fe52p-8 + z * 0x1.8622b793e15a6p-10)));
    return z * p;
}

double tz_math_asinh_f64(double x) {
    double ax = __builtin_fabs(x), res;
    if (ax < 0.525) {
        res = ax + ax * tz_asinh_tail(ax * ax);
    } else {
        tz_pair l;
        if (ax < 0x1p28) {
            /* log(u), u = ax + s. s - ax is exact and close to 1 / u, so e = 1 - (s - ax)(s + ax) is ax^2 + 1 - s^2. */
            double s = __builtin_sqrt(ax * ax + 1.0), u = ax + s, d = s - ax, d2 = d * d;
            double rest = (s - u) + ax, e = (1.0 - d * u) - d * rest;
            l = tz_log_parts(u, 0, 0.0, 0, (rest + e * d * (1.0 - 0.74 * d2)) * d);
        } else if (ax < INFINITY) {
            l = tz_log_parts(ax, 0, 0.0, 1, -0.0);
        } else {
            return x;
        }
        res = l.high + l.low;
    }
    return __builtin_copysign(res, x);
}

float tz_math_asinh_f32(float x) {
    return (float)tz_math_asinh_f64((double)x);
}

double tz_math_acosh_f64(double x) {
    if (x < 1.5) {
        if (x < 1.0) return (x - x) / (x - x);
        /* s = sqrt(2t): a head whose square is exact, and the rest. */
        double t = x - 1.0, s = __builtin_sqrt(t + t), head = tz_head(s);
        if (t == 0.0) return 0.0;
        return head + ((t + t - head * head) / (s + head) + s * tz_asinh_tail(0.5 * t));
    }
    tz_pair l;
    if (x < 0x1p28) {
        double s = __builtin_sqrt(x * x - 1.0), u = x + s, d = x - s, d2 = d * d;
        double rest = (x - u) + s, e = d * u - 1.0;
        l = tz_log_parts(u, 0, 0.0, 0, (rest + e * d * (1.0 + d2)) * d);
    } else if (x < INFINITY) {
        l = tz_log_parts(x, 0, 0.0, 1, -0.0);
    } else {
        return x; /* infinity or NaN */
    }
    return l.high + l.low;
}

float tz_math_acosh_f32(float x) {
    return (float)tz_math_acosh_f64((double)x);
}

double tz_math_atanh_f64(double x) {
    double ax = __builtin_fabs(x), res;
    if (ax < 0.25) {
        double z = ax * ax, z2 = z * z, z4 = z2 * z2;
        double p = (0x1.555555555555ap-2 + z * 0x1.99999999983a3p-3) + z2 * (0x1.24924925bfaa3p-3 + z * 0x1.c71c70c9ec1a1p-4)
            + z4 * ((0x1.745d5353b7a87p-4 + z * 0x1.3b0b1d84c54a5p-4) + z2 * (0x1.11d137488d996p-4 + z * 0x1.cdd63bdc06701p-5) + z4 * 0x1.1f89788e17257p-4);
        res = ax + ax * z * p;
    } else if (ax < 1.0) {
        /* log((1 + ax) / (1 - ax)) / 2: the remainder of the division needs only two digits of 1 / (1 + ax). */
        double a = 1.0 + ax, b = 1.0 - ax, q = a / b, head = tz_head(q), b_head = tz_head(b);
        double rest = ((a - head * b_head) - head * (b - b_head)) - (q - head) * b + ((ax - (a - 1.0)) - q * ((1.0 - b) - ax));
        tz_pair l = tz_log_parts(q, 0, 0.0, 0, rest * (1.29 - 0.395 * a));
        res = 0.5 * (l.high + l.low);
    } else {
        if (ax == 1.0) return __builtin_copysign(INFINITY, x);
        return x != x ? x : (x - x) / (x - x);
    }
    return __builtin_copysign(res, x);
}

float tz_math_atanh_f32(float x) {
    return (float)tz_math_atanh_f64((double)x);
}

/* log(exp(x) + exp(y)); `base2` selects log2(2^x + 2^y). Absolute error of log(1 + exp(d)) below 2^-60. */
TZ_INLINE double tz_logaddexp(double x, double y, int base2) {
    double hi = x > y ? x : y, lo = x > y ? y : x, d = lo - hi;
    if (!(d > (base2 ? -60.0 : -40.0))) { /* log(1 + e) is e to 57 bits */
        if (x == y || x != x || y != y) return x == y ? x : x + y;
        return hi + (base2 ? tz_math_exp2_f64(d) * 1.44269504088896340735992468100189214 : tz_math_exp_f64(d));
    }
    if (base2 && d == 0.0) return x + 1.0;
    double v = d - lo, d_low = (lo - (d - v)) - (hi + v);
    tz_pair e = base2 ? tz_exp2_parts(d, d_low) : tz_exp_parts(d, d_low), l;
    double part = e.high * e.low;
    if (e.high < 0.0625 && __builtin_fabs(hi) < 0.25) { /* the result can be small: keep the relative error */
        const double *b = __log_data.poly1;
        double r = e.high + part, r2 = r * r, r3 = r * r2;
        l.high = e.high;
        l.low = part + (r2 * b[0] + r3 * (b[1] + r * b[2] + r2 * b[3] + r3 * (b[4] + r * b[5] + r2 * b[6] + r3 * (b[7] + r * b[8] + r2 * b[9] + r3 * b[10]))));
    } else {
        double sum = 1.0 + e.high, u = sum + part, rest = (1.0 - sum) + e.high + ((sum - u) + part);
        l = tz_log_parts(u, 1, rest, 0, -0.0);
    }
    if (base2) {
        double head = tz_head(l.high), low = l.high - head + l.low;
        l.low = low * 0x1.7154765000000p+0 + (l.high + l.low) * 0x1.5c17f0bbbe880p-31;
        l.high = head * 0x1.7154765000000p+0;
    }
    double sum = hi + l.high, w = sum - hi;
    return sum + (((hi - (sum - w)) + (l.high - w)) + l.low);
}

double tz_math_logaddexp_f64(double x, double y) { return tz_logaddexp(x, y, 0); }

float tz_math_logaddexp_f32(float x, float y) {
    return (float)tz_math_logaddexp_f64((double)x, (double)y);
}

double tz_math_logaddexp2_f64(double x, double y) { return tz_logaddexp(x, y, 1); }

float tz_math_logaddexp2_f32(float x, float y) {
    return (float)tz_math_logaddexp2_f64((double)x, (double)y);
}

/* Normalized sinc: sin(pi * x) / (pi * x), 1.0 at x == 0, 0.0 at non-zero integers and +-Inf.
 * ax = n + r with |r| <= 1/2 exactly, and sinc(x) = (-1)^n * r * sinc(r) / ax, so pi appears only in the coefficients. */
double tz_math_sinc_f64(double x) {
    double ax = __builtin_fabs(x);
    if (!(ax < 0x1p52)) return x != x ? x : 0.0;
    double shifted = ax + 0x1p52, r = ax - (shifted - 0x1p52);
    double r_head = tz_head(r), r_low = r - r_head, z = r * r, z_head = tz_head(z), z2 = z * z;
    double z_low = (r_head * r_head - z_head) + r_low * (r + r_head);
    double q = (0x1.9f9cb402bc440p-1 + z * -0x1.86a8e4720acd1p-3) + z2 * ((0x1.ac6805ccda7ddp-6 + z * -0x1.338169ac1a5f1p-9) + z2 * (0x1.3746a73e622bfp-13 + z * -0x1.d3e853695c4fcp-18 + z2 * 0x1.075d6c11e2b1bp-22));
    /* sinc(r) = 1 - pi^2 / 6 * z + q * z^2 */
    double product = z_head * 0x1.a51a662000000p+0, high = 1.0 - product;
    double low = ((1.0 - high) - product) - (z_low * 0x1.a51a662000000p+0 + z * 0x1.4c1f4c8c39ec5p-30) + q * z2;
    if (ax <= 0.5) return high + low;
    double s = high + low, s_head = tz_head(s), s_low = (high - s_head) + low;
    double inverse = 1.0 / ax, ax_head = tz_head(ax), t = tz_head(r * s * inverse);
    double rest = ((r_head * s_head - t * ax_head) + (r_low * s_head - t * (ax - ax_head))) + r * s_low;
    double res = t + rest * inverse;
    return asdouble(asuint64(res) ^ (asuint64(shifted) << 63)) + 0.0;
}

float tz_math_sinc_f32(float x) {
    return (float)tz_math_sinc_f64((double)x);
}

/* The quotient and the polynomial are f64, so one rounding decides the f32 result (<= 0.51 ulp).
 * The octant selects table entries, not branches: its bits are random for ordinary points. */
float tz_math_atan2_f32(float y, float x) {
    static const struct { double base, sign; } octants[] = {
        { 0.0, 1.0 }, { M_PI_2, -1.0 }, { M_PI, -1.0 }, { M_PI_2, 1.0 },
        { -0.0, -1.0 }, { -M_PI_2, 1.0 }, { -M_PI, 1.0 }, { -M_PI_2, -1.0 },
    };
    /* One packed conversion: the scalar one keeps the upper half of its register on x86, which chains the calls. */
    typedef float tz_v2f __attribute__((vector_size(8)));
    typedef double tz_v2d __attribute__((vector_size(16)));
    tz_v2d wide = __builtin_convertvector(((tz_v2f){ y, x }), tz_v2d);
    double dy = wide[0], dx = wide[1], ay = __builtin_fabs(dy), ax = __builtin_fabs(dx);
    double q = (ay < ax ? ay : ax) / (ax > ay ? ax : ay), z = q * q, z2 = z * z, z4 = z2 * z2;
    double p = (-0x1.5555515fcf791p-2 + z * 0x1.9997fd0b837e8p-3) + z2 * (-0x1.24750334e6881p-3 + z * 0x1.c50713e7ec861p-4)
        + z4 * ((-0x1.69385ac3f62fap-4 + z * 0x1.14df4f9e9ccebp-4) + z2 * (-0x1.7033b0c217600p-5 + z * 0x1.74e80d8eee4cdp-6) + z4 * (-0x1.e673ac392dbf9p-8 + z * 0x1.2980c2c3ac078p-10));
    int octant = (ay > ax) + (int)(asuint64(dx) >> 63) * 2 + (int)(asuint64(dy) >> 63) * 4;
    double angle = q + q * z * p;
    if (q != q) {
        double sum = ay + ax; /* NaN only for a NaN argument */
        if (sum != sum) return (float)sum;
        angle = sum == 0.0 ? 0.0 : M_PI_4; /* both zero, or both infinite */
    }
    return (float)(octants[octant].base + octants[octant].sign * angle);
}
```
