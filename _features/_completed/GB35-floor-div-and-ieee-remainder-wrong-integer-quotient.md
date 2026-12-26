# GB35: `Math.floor_div 2.5 0.7` が 3 ではなく 2 を返し、`Math.ieee_remainder` が非正規化数に近い除数で、最も近い整数商ではない余りを返す

| 項目 | 内容 |
| --- | --- |
| ID | GB35 |
| 分類 | 不具合（数値の誤り。丸めた中間値で整数の商を決める） |
| 優先度 | P1（A は、小数第 1 位までの数の組の約 3% で、エラーを出さずに 1 小さい商を返す。B は、絶対値が 2^-1021 より小さい除数だけで起きる P3 の誤りで、同じファイルを直すので一緒に扱う） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 関連 | NC01・NC06・NC21 |
| 親 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正は、ソースの複製に当てて試し、分数で計算した厳密な値とも比べた。複製では、`math.ll` を LLVM 23.1.8 で作り、GB49 と GB50 の修正も入れて、`suite_numeric` の 215 件と `tests/math.mjs --nc01-only` が通った。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（文書に書いてある値を返すように直すだけである） |
| 影響 | A: `Math.floor_div`（`f64` の商、絶対値が 2^29 を超える `f32` の商、両方の型の 0 の符号）、`Tensor.floor_divide_float`、`Tensor.divmod_float`。B: `Math.ieee_remainder`、`Tensor.ieee_remainder`。どの経路も `src/runtime/math.ll` の同じルーチンを呼ぶので、native と wasm32 の `-O0`・`-O3`、`--backend fast` で同じ値になる |
| 主な影響ファイル | `src/runtime/math_ext.c`（`tz_math_floor_div_f64`、`tz_math_ieee_remainder_f64`、`tz_math_ieee_remainder_f32`）, `src/runtime/math.ll`（再生成）, `tests/complex.rs`, `tests/math.mjs` |
| 再現 | 「現状」を参照 |

## 現状

行番号は HEAD `53d32133` のものです。A と B の原因は別ですが、どちらも、丸めた中間値で整数の商を決めています。

### A. `Math.floor_div` が、商の床より 1 小さい値を返す

- 再現プログラム（`Main.tz`）:

```text
def main :: unit -> i32 = \() ->
    do! IO.puts $"2.5 / 0.7: {Math.floor_div 2.5 0.7}, rest {Math.floor_mod 2.5 0.7}"
    do! IO.puts $"9.9 / 3.3: {Math.floor_div 9.9 3.3}, rest {Math.floor_mod 9.9 3.3}"
    do! IO.puts $"-0.7 / 0.1: {Math.floor_div (-0.7) 0.1}, rest {Math.floor_mod (-0.7) 0.1}"
    do! IO.puts $"-1 / -5: {Math.floor_div (-1.0) (-5.0)}"
    do! IO.puts $"-0 / 5: {Math.floor_div (-0.0) 5.0}"
    0
```

- 実際の結果（既定、`-O0`、`-O3`、`--backend fast` で同じ）:

```text
$ tsuzuri run Main.tz
2.5 / 0.7: 2, rest 0.40000000000000013
9.9 / 3.3: 2, rest 8.881784197001252e-16
-0.7 / 0.1: -8, rest 8.326672684688674e-17
-1 / -5: -0
-0 / 5: 0
```

- 期待する結果と根拠: 商は順に `3`、`3`、`-7`、`0`、`-0` です。余りは今の値で正しく、`2 * 0.7 + 0.4` が 1.8 にしかならないので、商だけが誤りです。Python 3 の `//` も、この 5 つの商を返します。
  - `tsuzuri-docs` の「Math」（`tsuzuri-docs/docs/stdlib/numeric/math.md`）: 「床除算商 $\lfloor x / y \rfloor$」
  - NC01（`_features/_completed/NC01-complex-and-extended-math.md`）: 「床除算・床剰余。NumPy の `np.floor_divide`・`np.remainder`/`np.mod` に相当し」

- 原因: `src/runtime/math_ext.c` の `tz_math_floor_div_f64`（340〜355 行）は、厳密な剰余 `r = fmod(x, y)` を求めた後、商を `(x - r) / y`（348 行）で計算し、354 行で床を取ります。`x - r` は `y` のちょうど整数倍なので、厳密に計算すれば商は整数になります。しかし、引き算と割り算がそれぞれ丸められるので、商が整数よりわずかに小さくなることがあり、そのときに床が 1 小さくなります。
  - `2.5` と `0.7`: 厳密な `x - r` は `0.7` の倍精度の値の 3 倍です。これは倍精度で表せないので小さい方へ丸められ、商が `2.9999999999999996`、床が 2 になります。
  - 商の絶対値が 2^52 以上のときは、`(x - r) / y` が次の整数へ丸められて、1 大きい値になることもあります。
  - `-0.7` と `0.1`: 商が `-6.000000000000001` になり、350 行で 1 を引いた後の床が -8 になります。
  - 0 の符号: 352 行は `x < 0.0` で符号を選ぶので、`-0.0` を正の数として扱います。`x` も `y` も負で `|x| < |y|` のときは、348 行の `0.0 / y` が `-0.0` になります。NumPy と Python は、`x / y` の符号を付けます。

- 同じ原因のほかの形:

| 呼び出し | 今の値 | 商の床 |
| --- | --- | --- |
| `Math.floor_div x 0.7`（`x` が 2.1、2.2、…、2.7） | 2 | 3 |
| `Math.floor_div 1.3 (-0.1)`、`Math.floor_div (-1.3) 0.1` | -14 | -13 |
| `Math.floor_div 570000000000000.0 0.1` | 5699999999999998 | 5699999999999999 |
| `Math.floor_div 5.0161175029956216e16 (-5.924906721255207)` | -8466154386870995 | -8466154386870996 |
| `Math.floor_div 1102893184.0f 1.9286786f` | 571838720 | 571838784（床の 571838753 を `f32` へ丸めた値） |
| `Math.floor_div (-1.0f) (-5.0f)`、`Math.floor_div (-0.0f) 5.0f` | -0、0 | 0、-0 |
| `Tensor.divmod_float` で `[2.5, 9.9, 7.0]` を `[0.7, 3.3, 2.0]` で割った商 | `[2, 2, 3]` | `[3, 3, 3]` |

`f32` は、`f64` で計算してから `f32` へ丸めます（357〜368 行）。乱数で調べた範囲では、0 以外の商が誤るのは絶対値が 2^29 を超えるときだけで、小数第 1 位までの数の組では正しい値になります。表の `f32` の大きい商は正確な整数で書きました。表示は `571838700` と `571838800` になります。

### B. `Math.ieee_remainder` が、最も近い整数商ではない余りを返す

- 再現プログラム（`Main.tz`）:

```text
def main :: unit -> i32 = \() ->
    let u = 5e-324     // f64 の最小の正の数（2^-1074）
    let v = 1e-45f     // f32 の最小の正の数（2^-149）
    do! IO.puts $"f64: {Math.ieee_remainder (6.0 * u) (11.0 * u) / u}"
    do! IO.puts $"f32: {Math.ieee_remainder (6.0f * v) (11.0f * v) / v}"
    do! IO.puts $"normal: {Math.ieee_remainder 1.1125369292536017e-308 2.225073858507203e-308}"
    0
```

- 実際の結果（既定、`-O0`、`-O3`、`--backend fast` で同じ）:

```text
$ tsuzuri run Main.tz
f64: 6
f32: 6
normal: 1.1125369292536017e-308
```

- 期待する結果と根拠: 順に `-5`、`-5`、`-1.112536929253601e-308` です。`6 / 11` に最も近い整数は 1 なので、余りは `6 - 11` です。`tsuzuri-docs` の「Math」は「最近接偶数整数商に基づく IEEE 754 `remainder`」と書いています。Python 3 の `math.remainder` も、`f64` の 2 つでこの値を返します。

- 原因: `tz_math_ieee_remainder_f64` は、`x` の指数が `y` の指数より 1 小さいとき（194〜205 行）、`ax > 0.5 * ay`（199 行）で商を 0 と 1 のどちらにするかを決めます。`|y|` が 2^-1021 より小さいと、`0.5 * ay` は最小の刻み 2^-1074 の整数倍に丸められます。`11u` の半分 `5.5u` は `6u` になり、`6u > 6u` は偽なので、商が 0 になります。`tz_math_ieee_remainder_f32` の 272 行も同じで、`|y|` が 2^-125 より小さいときに起きます。
  誤るのは、刻みの個数で表した `y` を 4 で割った余りが 3 で、`x` が `y` の半分のすぐ上の値になる組だけです。ほかの指数の組では、224 行が整数の `ux + ux > uy` で比べるので正しくなります。

### 見つけ方

- A と B の式を、有効桁 8 ビットの小さい形式の Lean 4 のモデルに写し、全部の組を厳密な値と比べました。A は 8,838,404 組のうち 125,330 組、B は 174,762 組のうち 57 組が誤りです。反例の核と、直した規則の証明は [GB35-appendix-model.md](GB35-appendix-model.md) にあります。
- 次のプログラムは、誤った組をコンパイラの上で数えます。今は、既定、`-O0`、`-O3`、`--backend fast` のどれでも `6373 44` を出力します（200,100 組のうち 6,373 組と、40,000 組のうち 44 組）。

```text
/// `i / 10` を `j / 10` で割った床が、f128 で計算した床（この範囲では厳密）と違う組を数える
def wrong_floors :: unit -> i32 = \() ->
    let mut wrong = 0
    for i in -1000 ..= 1000 do
        for j in 1 ..= 100 do
            let x = i as f64 / 10.0
            let y = j as f64 / 10.0
            let exact = Math.floor (x as f128 / y as f128)
            if Math.floor_div x y as f128 != exact then wrong = wrong + 1
    wrong

/// 最小の刻みの `a` 倍を `b` 倍で割った余りが、整数で計算した余りと違う組を数える
def wrong_remainders :: unit -> i32 = \() ->
    let u = 5e-324
    let mut wrong = 0
    for a in 1 ..= 200 do
        for b in 1 ..= 200 do
            let r = a % b
            let up = 2 * r > b || (2 * r == b && a / b % 2 == 1)
            let exact = if up then r - b else r
            if Math.ieee_remainder (a as f64 * u) (b as f64 * u) != exact as f64 * u then wrong = wrong + 1
    wrong

def main :: unit -> i32 = \() ->
    do! IO.puts $"{wrong_floors ()} {wrong_remainders ()}"
    0
```

- 今のテストで見つからなかった理由: `tests/math.mjs` の NC01 の部分（345 行から）は、native と wasm32 の結果が同じことだけを確かめ、正しい値と比べていません。`tests/complex.rs` の `extended_math_and_int_builtins_accuracy_and_edges` が確かめる商は `floor_div (-7.0) 3.0` だけです。

## 進め方

1. A: `tz_math_floor_div_f64` の 347〜354 行を、次のコードに置き換えます。NaN、0 の除数、無限大を扱う 341〜346 行は残します。`tz_math_floor_div_f32` は `f64` のルーチンを呼ぶので、変えません。

```c
    double q = x / y;
    double n = tz_math_floor_f64(q);
    /* Only a quotient that was rounded to an integer can lie on the wrong side of it. */
    if (n != q || tz_math_fabs_f64(q) >= 0x1p53) return n;
    double r = tz_math_fmod_f64(x, y);
    if (r == 0.0) return n;
    double twice = tz_math_fabs_f64(r) * 2.0, ay = tz_math_fabs_f64(y);
    int below = (r < 0.0) == (y < 0.0) ? twice > ay : twice < ay;
    return below ? n - 1.0 : n;
```

   - 商は 1 回だけ丸めます。丸めた商 `q` が整数でなければ、厳密な商と同じ 2 つの整数の間にあるので、床も同じです。`q` が整数 `n` になったときは、厳密な商は `n` から 1/2 以内にあるので、床は `n` か `n - 1` です。どちらかは、厳密な剰余が除数の半分より大きいかどうかで決まります（付録の `decision`）。
   - `twice` が無限大になっても、`ay` は有限なので判定は変わりません。345 行の、`y` が無限大の場合の処理を消すと、この前提が成り立たず、`x = -1.7976931348623157e308` と `y = inf` で、-1 ではなく -0 になります。
   - 商の絶対値が 2^53 以上のときは、隣り合う倍精度の値の間隔が 2 以上なので、`x / y` を丸めた値を返します。床に最も近い倍精度の値の 1 つです。
   - C のソースの複製では、上の表の値と、200,100 組、商の絶対値が 2^53 以下で、整数の近くに集めた乱数 60,000 組、0・無限大・非正規化数・最大値などの 400 組のすべてで、厳密な値と 0 の符号が一致しました。
   - 速さは、商が整数に丸められない限り `fmod` を呼ばないので上がります。同じ複製を `-O2` でビルドし、`y` が 0.01〜1.01 の乱数で測ると、1 回の時間は、`x < 10` で 23 ns から 7 ns、`x < 1e6` で 73 ns から 10 ns、`x < 1e100` で 950 ns から 3 ns になりました。商が整数に丸められる組では 60 ns から 58 ns で、変わりません。
   - NumPy と CPython の補正（348 行の後で `q - floor(q) > 0.5` なら床に 1 を足す）は使いません。商が 2^51 を超えると誤りが残り（Python 3 の `570000000000000.0 // 0.1` は `5699999999999998.0`）、必ず `fmod` を呼ぶので速くもなりません。

2. B: 199 行を `if (ax + ax > ay)`、272 行を同じ式に変えます。`ax` の指数は `ay` より 1 小さいので、`ax + ax` は丸められず、オーバーフローもしません。この枝では `ax < ay` で、ちょうど半分のときの商は 0（偶数）なので、`>` のままで正しくなります（付録の `nearest`）。

3. `src/runtime/math.ll` は手で直さず、LLVM 22.1.8 で再生成します（`_features/GUIDE.md` の 2.2）。

```text
$ TSUZURI_CLANG=/opt/homebrew/opt/llvm@22/bin/clang TSUZURI_LLVM_LINK=/opt/homebrew/opt/llvm@22/bin/llvm-link python3 -I src/runtime/generate_math.py
```

4. 回帰テストを足します。
   - `tests/complex.rs`: 「見つけ方」のプログラムを native の `-O0` と `-O3` で実行し、`0 0` を確かめる。A の再現プログラムと表の値（0 の符号は `1.0 / x` か `Math.signbit` で見る）、`wrong_remainders` の `f32` 版も、同じテストに入れる。
   - `tests/math.mjs` の NC01 の部分: `floor_div`・`floor_mod`・`fmod`・`ieee_remainder` の各組に、`BigInt` で計算した厳密な値との比較を足す。倍精度の値は整数と 2 のべきの積なので、指数をそろえれば、整数の割り算 1 回で商と余りが決まる。組は、今の 8 × 8 個に、`i / 10` と `j / 10` の組と、非正規化数の組を足す。

5. `tsuzuri-docs` の「Math」の `Math.floor_div` の説明に、「商の絶対値が 2^53 以上なら `x / y` を丸めた値を返す。商が 0 のときの符号は `x / y` と同じになる」を足します。言語仕様の「数学 API」にこの 2 つの関数の説明はないので、変えません。

## 受け入れ条件

- [x] A の再現プログラムが、`tsuzuri run` の既定、`-O0`、`-O3`、`--backend fast` で、商 `3`、`3`、`-7`、`0`、`-0` と、今と同じ余りを出力する。
- [x] B の再現プログラムが、同じ 4 つの設定で `f64: -5`、`f32: -5`、`normal: -1.112536929253601e-308` を出力する。
- [x] 「見つけ方」のプログラムが、同じ 4 つの設定で `0 0` を出力する。`u` を `1e-45f` に、`wrong_remainders` の `f64` を `f32` に変えても 0 になる。
- [x] 「同じ原因のほかの形」の表の呼び出しが、右の列の値を返す。
- [x] 商が 0 の符号と無限大: `Math.floor_div (-1.7976931348623157e308) (1.0 / 0.0)` が `-1`、`Math.floor_div 1.0 (1.0 / 0.0)` が `0`、`Math.floor_div 1.0 0.0` が `inf` になる（どれも今と同じ値）。
- [x] `python3 -I src/runtime/generate_math.py --check` が通る。
- [x] `node tests/math.mjs target/debug/tsuzuri --nc01-only` が、native と wasm32 の `-O0`・`-O3` で、厳密な値との比較を含めて通る。`cargo nextest run --locked --test suite_numeric complex::` が通る。

## 実装と検証（2026-12-25）

- 実装した内容:
  - `src/runtime/math_ext.c`:
    - A: `tsuzuri_math_floor_div_f64` で `(x - r) / y` の二重丸めをやめ、1 回丸めた商 `q = x / y` と `n = tsuzuri_math_floor_f64(q)` を使い、`n == q && |q| < 2^53` のときだけ `fmod` の剰余 `r` と `|y|` を `2 * |r|` で比較して `n` または `n - 1` を返す（`q == 0` 時の符号は `x / y` に一致）。
    - B: `tsuzuri_math_ieee_remainder_f64` と `tsuzuri_math_ieee_remainder_f32` の `ex + 1 == ey` 分岐を `ax + ax > ay` に変更（非正規化数付近での `0.5 * ay` の丸めを排除）。
  - `src/runtime/math.ll`: 固定版 LLVM/Clang 22.1.8（`/opt/homebrew/opt/llvm@22/bin`）で `generate_math.py` により再生成し、`--check` で一致を確認。
  - `tests/complex.rs`: `floor_div_and_ieee_remainder_gb35` を追加（再現 A・B、`wrong_floors` 200,100 組、`wrong_remainders_f64` 40,000 組、`wrong_remainders_f32` 40,000 組、表の全項目、符号付きゼロ・無限大境界、`-O0`/`-O3`）。
  - `tests/math.mjs`: NC01 節に `fmod`・`floor_div`・`floor_mod`・`ieee_remainder` の厳密な BigInt オラクル（10 分の 1 の組と非正規化数の組を含む）を追加。
- 変更前再現（HEAD `76f374a7`、macOS arm64）:
  - A: `2` / `2` / `-8` / `-0` / `0`。
  - B: `f64: 6` / `f32: 6` / `normal: 1.1125369292536017e-308`。
  - `wrong_floors` / `wrong_remainders`: `6373 44`。
- 変更後検証（macOS arm64、Node v26.15.1、LLVM 22.1.8）:
  - `generate_math.py --check`: `math.ll is up to date`。
  - `sh scripts/check-runtime-includes.sh`: `runtime includes are tracked: 73 files`。
  - `cargo fmt --all -- --check`: 通過。
  - `cargo nextest run --locked --test suite_numeric complex::`: 通過（`floor_div_and_ieee_remainder_gb35` を含む）。
  - `node tests/math.mjs target/debug/tsuzuri --nc01-only`: 通過（`786051 reference cases + 2250 NC01 extended cases`、native/WASM `-O0`/`-O3`）。
  - `node tests/size.mjs target/debug/tsuzuri`: 全項目通過（PM17/PM22/PM24/PM25）。
  - 再現 A・B・`wrong_floors`/`wrong_remainders` の既定・`--backend fast` 実行: 全件一致・`0 0`。
- `tsuzuri-docs` 同期: 要（`docs/stdlib/numeric/math.md` の `Math.floor_div` に、商の絶対値が `2^53` 以上なら `x / y` を丸めた値を返す点と、商が 0 のときの符号が `x / y` と同じになる点を追記）。
- 変更したファイル: `src/runtime/math_ext.c`, `src/runtime/math.ll`, `tests/complex.rs`, `tests/math.mjs`, `_features/_completed/GB35-floor-div-and-ieee-remainder-wrong-integer-quotient.md`, `_features/_completed/GB35-appendix-model.md`。

## 対象外

- `Math.floor (x / y)` の結果。丸めた商の床なので、`Math.floor (0.5 / 0.1)` は 5 で、`Math.floor_div 0.5 0.1` の 4 と違う（`0.1` の倍精度の値は 1/10 より大きいので、厳密な商は 5 より小さい）。どちらも正しい値で、変えない。
- `Math.floor_mod` と `Math.fmod`。今の値は正しく、変えない。
- `sinh` などの初等関数の 1 ulp を超える誤差。GB49 で直す。`src/runtime/math_ext.c` と `src/runtime/math.ll` を両方が変えるので、1 つずつマージする。
