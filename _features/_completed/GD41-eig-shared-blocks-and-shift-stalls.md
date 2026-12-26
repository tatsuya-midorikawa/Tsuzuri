# GD41: 同じ振動子が 2 つある系や 1 次遅れを 21 段以上つないだ系の行列で、`Linalg.eig` が固有ベクトルでない列や NaN を返し、下三角の射影行列では `DidNotConverge` か、`f32` で誤った固有値を返す

| 項目 | 内容 |
| --- | --- |
| ID | GD41 |
| 分類 | 不具合（数値の誤りと、誤ったエラー。固有ベクトルの後退代入、QR 反復のシフト、鏡映の長さ） |
| 優先度 | P1（対称な系や、同じ部品を並べた系の行列で起きる。A・C は誤った固有ベクトルを、D は誤った固有値を `Result.Ok` で返すので、呼び出し側は気付けない。B は、状態の半分が吸収状態である 10 状態のマルコフ連鎖の 6 % がエラーになり、避ける方法がない） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 関連 | NC08・NC09 |
| 親 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。C と、B の 2 つ目の原因は起草のときに、D は修正を試したときに見つけた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜4 の修正は、ソースの複製に当てて試し、native の `-O0`・`-O3`・`--backend fast`・AddressSanitizer と、wasm32 の `-O0`・`-O3` で直ることを確かめた。GD40 と GD45 の修正も同時に当てた複製で、`suite_numeric` の `linalg::`・`polynomial::`・`tensor_ops::` のテスト 11 個が通った。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（文書に書いてある結果を返すように直すだけである） |
| 影響 | `Linalg.eig`、`Linalg.eigvals`（B と D）、`Polynomial.roots`（B。D が起きるかは確かめていない）。`f32` と `f64`。native の `-O0`・`-O3`、`--backend fast`、wasm32 の `-O0`・`-O3` で同じ結果になる |
| 主な影響ファイル | `std/Linalg.tz`（`schur_to_eigen`、`real_schur_2d_core`、`hessenberg_2d_core`、新しい `solve_pair` と `lift`）, `tests/linalg.rs` |
| 再現 | 「現状」を参照 |

## 現状

- A〜C の再現プログラム（`Main.tz`）。返された固有値 `w` と固有ベクトル `v`（長さ 1）で、`A v` と `w v` の差の最大を表示します。

```text
// 固有値 w と固有ベクトル v の、|A v - w v| の成分の最大。正しければ 1e-14 以下
def check :: string -> own i64 -> Array<f64> -> i32 = \name n entries ->
    let a = Tensor.of_array [n, n] entries
    match Linalg.eig (Tensor.view (ref a)) with
    | Result.Error e -> do! IO.puts $"{name}: {e}"
    | Result.Ok (w, v) ->
        let ws = Tensor.as_array (ref w)
        let vs = Tensor.as_array (ref v)
        let mut worst = 0.0
        for k in 0 ..< n do
            for i in 0 ..< n do
                let mut d = Complex.mul (ref ws[k]) (ref vs[i * n + k])
                for j in 0 ..< n do
                    let x = entries[i * n + j]
                    d = Complex.of (d.re - x * vs[j * n + k].re) (d.im - x * vs[j * n + k].im)
                let size = Complex.abs (ref d)
                if size > worst || Math.is_nan size then worst = size
        do! IO.puts $"{name}: {worst}"
    0

// 1 次遅れ x' = -x + (次の x) を n 個つないだ行列。対角が -1、その右が 1
def chain :: own i64 -> Array<f64> = \n -> Array.init (n * n) (\i -> if i % n == i / n then -1.0 elif i % n == i / n + 1 then 1.0 else 0.0)

def main :: unit -> i32 = \() ->
    // A. 2 つの同じ振動子 x'' = -4 x、y'' = -4 y の、(x, y, x', y') の連立。固有値は 2i, -2i, 2i, -2i
    let _ = check "oscillators" 4 [0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, -4.0, 0.0, 0.0, 0.0, 0.0, -4.0, 0.0, 0.0]
    // B. 1 と 2、3 と 4 を入れ替える 2 つの置換を、1 本の辺でつないだ行列。固有値は 1, -1, 1, -1
    let _ = check "two swaps" 4 [0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 1.0, 0.0]
    // B. 射影行列（P * P = P）で、下三角。固有値は対角の 1, 1, 1, 0, 0
    let _ = check "projection" 5 [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0]
    // C. 固有値はすべて -1
    let _ = check "chain 20" 20 (chain 20)
    let _ = check "chain 22" 22 (chain 22)
    0
```

- 実際の結果: `chain 20` だけが正しい結果です。

```text
$ tsuzuri run Main.tz
oscillators: 0.3007588663545725
two swaps: iterative decomposition did not converge
projection: iterative decomposition did not converge
chain 20: 2.220446049250313e-16
chain 22: nan
```

- 期待する結果と根拠: 5 行とも `1e-14` 以下の値になるはずです。LAPACK の `dgeev` は、`oscillators`・`two swaps`・`projection` を `1e-14` 以下の誤差で解きます。
  - `std/Linalg.tz` の `eig` の説明（3866 行）: 「General real nonsymmetric eigenvalue decomposition `A * V = V * diag(w)` returning complex `(w, V)`.」
  - `docs/language/05-control-and-expressions.md` の「Linalg」: 「実一般非対称固有値分解 `eig`・`eigvals`（上 Hessenberg 化＋Francis ダブルシフト実 Schur 分解、`Tensor<Complex<'a>>` 返却）を提供します。」`DidNotConverge` になる行列の種類は、どこにも書いてありません。NC08 は、このエラーを「収束しない病的行例」のためのものとしています。

原因の行番号は、HEAD `53d32133` の `std/Linalg.tz` のものです。

### A. 同じ固有値を持つ 2 行 2 列のブロックが 2 つあると、固有ベクトルが誤る

`schur_to_eigen` は、上三角に近い `T`（複素数の固有値は、対角の 2 行 2 列のブロックになる）で、`(T - w) x = 0` を下から順に解きます。途中の 2 行 2 列のブロックの連立方程式 `m x = r` は、クラメルの公式で解きます（3826〜3837 行）。
ブロックが固有値 `w` を持つと、`m` は特異です。解がある場合でも、行列式と 2 つの分子は、丸めがなくてもすべて 0 になります。3829 行は行列式だけを `smin` に置き換えるので、答えは、`r` が何でも `(0, 0)` か、丸め誤差どうしの比になり、方程式を満たしません。1 行 1 列のブロック（3846・3847 行）では、分母だけを置き換える方法で正しい答えになります。

行列が対角化できるかどうかには関係しません。次の行列でも起きます。

- `[[0, -1, 0, 1], [1, 0, 1, 0], [0, 0, 0, -1], [0, 0, 1, 0]]`（2 乗すると `-I`。固有値は `i, -i, i, -i`）: 3・4 列目の誤差が 0.707。計算に丸めは 1 回も入らない。
- 減衰のある同じ振動子を並べた系、四元数を掛ける行列、軌道上の相対運動（Clohessy-Wiltshire）の行列など、2 組の同じ複素数の固有値を持つ 4〜6 次の行列 72 個のうち 33 個で、誤差が `4e-4`〜`0.2` になる。LAPACK の誤差は `4.3e-16` 以下。

振動子の状態を `(x, x', y, y')` の順に並べると、`T` のブロックの間の要素が 0 になるので、正しい結果になります。

### B. QR 反復が進まず、`DidNotConverge` になる

`real_schur_2d_core` は、右下の 2 行 2 列の固有値 `s1`・`s2` をシフトに使い、`(T - s1)(T - s2)` の 1 列目から次の行列を作ります。右下の要素が切り離されるまで繰り返し、全体で `50 * n` 回（3615 行）を超えると `DidNotConverge` にします。進まない原因は 3 つあり、1 つだけを直しても残ります。

1. **2 つの実数の固有値を両方使う**（3673・3674 行）。`two swaps` では `s1 = 1`、`s2 = -1` です。左上と右下のブロックがどちらも固有値 1 と -1 を持つので、多項式 `(T - 1)(T + 1)` は両方のブロックを同じように小さくし、どちらも切り離されません。10 回ごとの例外シフト（3675〜3678 行）でも抜け出せません。LAPACK の `dlahqr` は、2 つの固有値が実数なら、右下の要素に近い方だけを 2 回使います。
2. **1 列目の計算の桁落ち**（3684 行）。`x = h00 * h00 + h01 * h10 - tr_s * h00 + det_s` は、`(h00 - s1)(h00 - s2) + h01 * h10` を展開した式です。固有値が近い値に集まると、大きさ 1 の項が打ち消し合い、結果は `2^-52` 程度の丸め誤差だけになります。`projection` の 2 回目の反復では、正しい `x` が `-6.7e-32` なのに `-2.2e-16` になり、`y`（`-5.9e-31`）と `z_b` は無視されます。それ以後の反復は、ほぼ行列の符号を変えるだけで、副対角の要素は小さくなりません。
3. **`f32` で、小さい要素の積の桁がなくなる**（3622 行）。対角も副対角も `1e-22` 程度のブロックでは、`f32` の 2 乗が非正規化数か 0 になってシフトと `x` の桁がなくなり、副対角の要素は「対角の `eps` 倍」より大きいまま残ります。

固有値がどれも離れている行列（要素が一様乱数の行列や、巡回置換）では起きません。1 と 0、1 と -1 のように、少ない種類の固有値が重複する行列で起きます（「見つけ方」の表）。

### C. 等しい固有値が 21 個以上（`f32` では 7 個以上）つながると、後退代入が桁あふれする

`schur_to_eigen` の後退代入は、分母が `smin` より小さければ `smin`（約 `2^-52`）で割ります（3846・3847 行）。`T` の対角がすべて等しい `chain` では、1 段ごとに `w` の要素が `2^52` 倍になり、20 段で `f64` の最大値 `2^1024` を超えます。`f32` では `2^23` 倍で、6 段で `2^128` を超えます。無限大になった後の引き算と割り算で、列の要素が NaN になるか、固有ベクトルでない単位ベクトルになります。

| 行列（対角が -1、その右が 1） | 今の結果 |
| --- | --- |
| `f64` の 20 次、`f32` の 6 次 | 正しい |
| `f64` の 21 次、`f32` の 7 次 | 最後の列が NaN |
| `f64` の 22 次以上、`f32` の 8 次以上 | NaN の列と、誤差が 1 の列がある |

対角が 0 の行列（`x[i] = x[i + 1]` とずらす行列）でも同じです。1 を対角の左に置いた行列は、変換の途中の丸め誤差で固有値が少しずつ離れるので、桁あふれしません。

### D. ごく小さい要素だけの列で鏡映の計算が狂い、誤った固有値を返す

```text
def main :: unit -> i32 = \() ->
    // `f32` の 7 次の射影行列。0 でない要素は 3 つだけで、固有値は 0（5 個）と 1（2 個）
    let a = Tensor.init [7, 7] (\i -> if i == 42 then -1.0f elif i == 40 || i == 48 then 1.0f else 0.0f)
    do! IO.puts $"f32: {Tensor.to_array (Result.get (Linalg.eigvals (Tensor.view (ref a))))}"
    // `f64` の 3 次。1 列目の 2 つの要素が、`f64` の最小の正の数。固有値は 1、1.25、0.25
    let t = 5e-324
    let b = Tensor.of_array [3, 3] [1.0, 0.5, 0.25, t, 0.5, 0.75, t, 0.25, 1.0]
    do! IO.puts $"f64: {Tensor.to_array (Result.get (Linalg.eigvals (Tensor.view (ref b))))}"
    // `t` を 0 にした行列
    let c = Tensor.of_array [3, 3] [1.0, 0.5, 0.25, 0.0, 0.5, 0.75, 0.0, 0.25, 1.0]
    do! IO.puts $"f64, 0: {Tensor.to_array (Result.get (Linalg.eigvals (Tensor.view (ref c))))}"
    0
```

`f32` の最後の値は 1 のはずが 5 に、`f64` の 1.25 は 2.46 になります。

```text
$ tsuzuri run Main.tz
f32: [2.9802322e-8+0i, 0.9999999+0i, 3.5527145e-15+0i, 5.0487092e-29+0i, 1.81e-43+0i, -0+0i, 5+0i]
f64: [1+0i, 2.4647247358851683+0i, 0.2852752641148316+0i]
f64, 0: [1+0i, 0.24999999999999997+0i, 1.25+0i]
```

`hessenberg_2d_core`（3549〜3560 行）と QR 反復（3689〜3701 行）は、列から長さ 1 のベクトル `v` を作り、行列の両側に `I - 2 v v^T` を掛けます。`v` の長さが 1 のときだけ、この変換は固有値を変えません。
列の長さが最小の正の数（`f32` では `1.4e-45`、`f64` では `4.9e-324`）に近いと、要素に 1〜数ビットしか残らないので、`v` の長さの 2 乗は 1 ではなく 2 などになり、固有値が変わります。2 行 2 列の回転（3642〜3646 行）の `cs` と `sn` も同じです。

`f32` では、要素が 0 と ±1 だけの行列でも起きます。変換のたびに、丸め誤差だけの列がさらに小さくなるためです。上の 7 次の行列では、列の長さが順に `1`、`6e-8`、`4e-22`、`3e-36`、`1.4e-45` になります。
`f64` で確かめたのは、`5e-324` のような要素を持つ行列だけです。

| `f32` の整数の射影行列（「見つけ方」の作り方で、行と列の変形を次数と同じ回数くり返す） | 個数 | `\|A v - w v\|` が最大の要素の `1e-3` 倍を超えた数 |
| --- | --- | --- |
| 10 次 | 4,000 | 14 |
| 16 次 | 1,500 | 12 |
| 30 次 | 200 | 7 |

A〜C の修正だけでは、この数は変わりません。

### 見つけ方

QR 反復と後退代入を、実行ファイルと 1 ビットも違わない計算をする Lean 4 のモデルに写し、要素が 0 か 1 の 4 次の行列 65,536 個をすべて調べました。その後、同じ形を含む行列を乱数で作って実行しました（`f64`）。誤りは、`|A v - w v|` が行列の最大の要素の `1e-12` 倍（乱数の行列は `1e-11` 倍）を超えるものです。

| 行列 | 個数 | `DidNotConverge` | 誤った固有ベクトル |
| --- | --- | --- | --- |
| 要素が 0 か 1 の 4 次のすべて | 65,536 | 2 | 289 |
| 要素の 1/4 が 1、残りが 0 の 3〜10 次 | 4,000 | 0 | 154 |
| 要素の半分が 1、残りが 0 の 3〜10 次 | 4,000 | 0 | 12 |
| 要素が -1〜1 の整数の 3〜10 次 | 4,000 | 0 | 4 |
| 2 つずつ入れ替える置換を、一方向の辺でつないだ 4 次 | 5,000 | 116 | – |
| 整数の射影行列、16 次 | 4,000 | 83（`f32` は 25） | – |
| 最初の 5 状態が吸収状態の、10 状態のマルコフ連鎖 | 4,000 | 242（`f32` は 268） | – |
| 0 か 1 だけの上二重対角行列を、整数の行列で相似変換した 10 次 | 3,000 | 75（`f32` は 72） | – |

下の 3 行の行列は、次のように作りました。

- 射影行列: 0 か 1 を対角に並べた行列に、「行 `i` に行 `j` の `c` 倍を足し、列 `j` から列 `i` の `c` 倍を引く」（`c` は -1〜1）を 16 回くり返す。最後の行は、対角の右隣も 0 か 1 にした行列に、20 回くり返す。
- マルコフ連鎖: 吸収状態の行は単位行列と同じで、残りの行は、0〜3 の乱数の整数を行の合計で割る。

「進め方」1〜3 の修正を当てると、どの行も、`f64` と `f32` の両方で `DidNotConverge` が 0 個になり、固有ベクトルを調べた 4 行の誤りも 0 個になりました（誤差の最大は `f64` で `1.8e-14`）。4 も当てると、D の表の行列の `f32` の誤差は最大 `1.8e-6` になり、誤りは 0 個になりました。
原因の核だけを取り出したモデルと証明は、[GD41-appendix-model.md](GD41-appendix-model.md) にあります。

## 進め方

1. A: `std/Linalg.tz` に、2 元の連立方程式を完全ピボット選択の消去で解く関数を足し、`schur_to_eigen` の 3826〜3837 行を、この関数の呼び出しに置き換えます。

```text
// Solves the 2x2 system `m * x = rhs` (`m` row by row) by elimination with complete pivoting. A pivot smaller than
// `smin` counts as `smin`, so the result solves a system whose matrix differs by a small multiple of `smin` (LAPACK `dlaln2`).
private def solve_pair :: (Elementary<'a>, Neg<'a>) => own 'a -> ref [Complex<'a>] -> ref [Complex<'a>] -> (Complex<'a> * Complex<'a>) = \smin m rhs ->
    let zero: 'a = 0i64 as 'a
    let mut top = 0i64
    for i in 1i64 ..< 4 do
        if Complex.abs (ref m[i]) > Complex.abs (ref m[top]) then top = i
    let row = top / 2
    let col = top % 2
    let first = if Complex.abs (ref m[top]) < smin then Complex.of smin zero else m[top]
    let right = m[row * 2 + (1 - col)]
    let factor = Complex.div (ref m[(1 - row) * 2 + col]) (ref first)
    let cut = Complex.mul (ref factor) (ref right)
    let rest = Complex.sub (ref m[(1 - row) * 2 + (1 - col)]) (ref cut)
    let second = if Complex.abs (ref rest) < smin then Complex.of smin zero else rest
    let moved = Complex.mul (ref factor) (ref rhs[row])
    let low = Complex.sub (ref rhs[1 - row]) (ref moved)
    let y = Complex.div (ref low) (ref second)
    let part = Complex.mul (ref right) (ref y)
    let high = Complex.sub (ref rhs[row]) (ref part)
    let x = Complex.div (ref high) (ref first)
    if col == 0 then (x, y) else (y, x)
```

```text
                    let (x0, x1) = solve_pair smin [m00, m01, m10, m11] [rhs0, rhs1]
                    Array.write r0 x0 (ref mut w)
                    Array.write r1 x1 (ref mut w)
```

2. C: 1 と同じ `while cur >= 0 do` のループ（3808 行）で、1 つのブロックを解くたびに、`w` が大きくなりすぎていれば全体を割ります。固有ベクトルは定数倍してもよいので、最後に長さを 1 にそろえれば同じ値になります。ループの先頭に `let solved = cur` を、最後に次の行を足します。1 の修正の後は、特異なブロックでも `w` が `1 / smin` 倍になります。同じ回転 `[[0, -1], [1, 0]]` を単位行列で 22 個つないだ行列は、1 だけを直すと誤差が 1 になり、2 も直すと `1.6e-16` になりました。

```text
                // One step grows `w` at most by about `1 / smin`: scale it down before the next step can overflow.
                let mut size = zero
                for j in (cur + 1) ..= solved do size = Math.max size (Complex.abs (ref w[j]))
                if size > one / smin then
                    for j in (cur + 1) ..= k_top do
                        Array.write j (Complex.of (w[j].re / size) (w[j].im / size)) (ref mut w)
```

3. B: `real_schur_2d_core` の 3 か所を変えます。
   - 3673〜3686 行を次の行に置き換えます。`(T - s1)(T - s2)` を展開せず、`(T - mid)^2 + rest` として計算します。固有値が実数なら、`mid` は右下の要素に近い方の固有値で、`rest` は 0 です。複素数なら、`mid` は実部、`rest` は虚部の 2 乗です。例外シフトの値は、今と同じ（和が `1.5 w_ex`、積が `w_ex^2`）です。

```text
                    // The step uses `(T - mid)^2 + rest`: expanding it would cancel when the eigenvalues are close.
                    let last = t[hi * n + hi]
                    let gap = half * (t[(hi - 1) * n + (hi - 1)] - last)
                    let disc = gap * gap + t[(hi - 1) * n + hi] * t[hi * n + (hi - 1)]
                    let mut mid = last + gap
                    let mut rest = zero - disc
                    if disc >= zero then
                        // Two real eigenvalues: the one closer to `t[hi, hi]`, twice (LAPACK `dlahqr`).
                        let root = Math.sqrt disc
                        mid = last + (if gap >= zero then gap - root else gap + root)
                        rest = zero
                    // Exceptional shift every 10 local steps.
                    if local_iter % 10 == 0 then
                        let w_ex = Math.abs t[hi * n + (hi - 1)] + Math.abs t[(hi - 1) * n + (hi - 2)]
                        mid = (3i64 as 'a) / (4i64 as 'a) * w_ex
                        rest = (7i64 as 'a) / (16i64 as 'a) * w_ex * w_ex
                    let d0 = t[lo * n + lo] - mid
                    let d1 = t[(lo + 1) * n + (lo + 1)] - mid
                    let h10 = t[(lo + 1) * n + lo]
                    let mut x = d0 * d0 + rest + t[lo * n + (lo + 1)] * h10
                    let mut y = h10 * (d0 + d1)
                    let mut z_b = h10 * t[(lo + 2) * n + (lo + 1)]
```

   - 3622 行のしきい値に、10 回以上進まないときだけの下限を足します。行列は最大の要素が 1 になるように割ってあるので、`eps * eps` より小さい要素を消しても、固有値は丸め誤差より小さくしか動きません。

```text
                    let floor = if ref_mag == zero then eps elif local_iter >= 10 then eps * eps else zero
                    let thresh = Math.max floor (eps * ref_mag)
```

   - `dlahqr` のシフトだけを使う案（`tr_s` と `det_s` を、近い方の固有値の 2 倍と 2 乗にする）は選びません。原因 2 が残ります。`two swaps` と `projection` は直りますが、「見つけ方」の表のマルコフ連鎖は 88 個、射影行列は 57 個が失敗したままです。今は収束する `[[0, 0, 0, 0, 0], [0, 1, 0, 0, 0], [0, 0, 1, 0, 0], [-1, 0, 1, 0, 1], [-1, 0, 0, 0, 1]]` は、新しく失敗します。

   GD50 は、このチケットの後で、3621〜3624 行を別の判定に置き換えます。その判定の `local_iter >= 10` の条件が、ここで足す下限の代わりになります。この条件を外すと、`f32` の整数の射影行列のうち、10 次の 4,000 個中 8 個と、16 次の 1,500 個中 14 個が `DidNotConverge` になりました。

4. D: 列が小さすぎるときだけ、2 のべき倍してから `v` を作ります。`v` は列の向きだけで決まるので、倍率は結果に影響しません。倍率を返す関数 `lift` を `max_abs_slice` の前に足します。GD45 も同じ関数を使うので、先にマージする方で足します。

```text
// The factor (a power of two) for a vector of length `size` before a reflector is made from it. Entries near the smallest
// numbers have few bits, so that the normalized vector would not have length 1. Only the direction of the vector counts.
private def lift :: Elementary<'a> => own 'a -> own 'a -> 'a = \eps size ->
    let one: 'a = 1i64 as 'a
    let least: 'a = Math.nextafter (0i64 as 'a) one
    if size < least / eps / eps then one / eps / eps else one
```

   倍率が 1 でなくなるのは、列の長さが `f32` で `2^-103`、`f64` で `2^-970` より小さいときだけです。
   - `hessenberg_2d_core`: 3547 行の前に `let eps = machine_eps ()` を足し、3552 行の `if sigma > zero then` の中の先頭に次の行を足します。3553 行の `x0` と 3556 行の `v` では、`h` から読む値に `up` を掛けます。

```text
            let up = lift eps sigma
            if up > one then
                sigma = zero
                for i in 0i64 ..< v_len do sigma = Math.hypot sigma (h[(k + 1 + i) * n + k] * up)
```

   - `real_schur_2d_core` の QR 反復: 3691 行の `if sigma > zero then` の前に、次の行を足します。

```text
                        let up = lift eps sigma
                        if up > one then
                            x = x * up
                            y = y * up
                            z_b = z_b * up
                            sigma = Math.hypot x y
                            if nr == 3 then sigma = Math.hypot sigma z_b
```

   - `real_schur_2d_core` の 2 行 2 列の回転: 3642〜3646 行を次の行に置き換えます。直さないと、16 次の射影行列の誤差が最大 `1.4e-4` 残ります。

```text
                        let z_raw = if p_half >= zero then p_half + Math.sqrt disc else p_half - Math.sqrt disc
                        let up = lift eps (Math.hypot z_raw a21)
                        let z_rt = z_raw * up
                        let r_giv = Math.hypot z_rt (a21 * up)
                        if r_giv > zero then
                            let cs = z_rt / r_giv
                            let sn = a21 * up / r_giv
```

5. `tests/linalg.rs` に回帰テストを足します。
   - 再現プログラムの 5 つと、A の 2 乗すると `-I` になる行列。`f32` の `chain 8` も入れる。誤差は `f64` で `1e-13`、`f32` で `1e-5` 以下であること。
   - 要素が 0 か 1 の 4 次の行列 65,536 個のすべてで、`eig` が `Ok` を返し、誤差が `1e-12` 以下であること（`-O3` で `f64` と `f32` を合わせて 0.3 秒）。
   - D のプログラムの 3 つの行列の固有値。

6. 影響は次のとおりです。
   - シフトが変わるので、返す固有値の並び順と、最後の数桁が変わることがあります。`eig` の並び順は、仕様で決まっていません。`Polynomial.roots` は並べ替えてから返します。
   - D の修正は、普通の大きさの行列の結果を変えません。1〜3 だけを当てたときと 1〜4 を当てたときで、要素が 0 か 1 の 4 次のすべてと、一様乱数の 4・10・30 次の 4,060 個の `eig` の値が、`f64` と `f32` の両方で 1 ビットも違いませんでした。
   - 乱数の 4 次 40,000 個、10 次 6,000 個、60 次 60 個の `eigvals` の CPU 時間は、0.40〜0.43 秒から 0.40〜0.45 秒になりました（`-O3`、1〜4 をすべて当てたとき）。

## 受け入れ条件

- [x] A〜C の再現プログラムを `tsuzuri run` の既定・`-O0`・`-O3`・`--backend fast` で実行すると、5 行とも `1e-14` 以下の値を表示する。wasm32 の `-O0` と `-O3` でも同じ計算の結果が `1e-14` 以下になる。
- [x] A: `[[0, -1, 0, 1], [1, 0, 1, 0], [0, 0, 0, -1], [0, 0, 1, 0]]` の 4 列とも、`|A v - w v|` が `1e-14` 以下になる。
- [x] B: 要素が 0 か 1 の 4 次の行列 65,536 個のすべてで、`Linalg.eig` が `Ok` を返し、`|A v - w v|` が `1e-12` 以下になる（`f32` では `1e-4` 以下）。
- [x] B: 「見つけ方」の表の下の 4 行のように作った行列で、`f64` と `f32` の `DidNotConverge` が 0 個になる。
- [x] C: `chain n` の誤差が、`f64` の `n = 21`・`22`・`40`・`60` で `1e-14` 以下、`f32` の `n = 7`・`8`・`15` で `1e-6` 以下になり、NaN を含まない。
- [x] D: D のプログラムの `f32` の行が、絶対値 `1e-6` 以下の値を 5 つと、1 との差が `1e-6` 以下の値を 2 つ返す。`f64` の行の 3 つの値は、1、1.25、0.25 と `1e-14` 以内で一致する。
- [x] D: D の表のように作った `f32` の射影行列（10 次 4,000 個、16 次 1,500 個、30 次 200 個）で、`Linalg.eig` が `Ok` を返し、`|A v - w v|` が最大の要素の `1e-5` 倍以下になる。
- [x] 要素が -1〜1 の 3 次の行列 19,683 個で、`|A v - w v|` が今と同じく、すべて `1e-12` 以下である。NaN か無限大を含む 2 次以上の行列は、今と同じく `DidNotConverge` を返す。
- [x] `cargo nextest run --locked --test suite_numeric linalg:: polynomial::` が通る。

## 対象外

- 要素がとても小さい行列と大きい行列の誤り（GD40）と、要素の大きさがそろっていない行列の誤り（GD50）。3 つとも `std/Linalg.tz` の同じ関数を変えるので、1 つずつマージする。
- `qr`・`eigh`・`eigh_complex` の、D と同じ原因の誤り（GD45）。
- `svd` の `DidNotConverge`。別の反復なので、GB41 で直す。
- 固有値が重複するときの、固有ベクトルどうしの 1 次独立。対角化できる行列でも、返す列が 1 次独立になるとは限らない（LAPACK も同じ）。各列は `A v = w v` を満たす。

## 実装と検証（2026-12-26）

- 実装した内容（`std/Linalg.tz`）:
  - A: 完全ピボット選択による 2 元複素連立方程式ソルバー `solve_pair` を追加し、`schur_to_eigen` のクラメルの公式を置き換えた。ヒープ確保を避けるためスカラー引数 `m00..m11, rhs0, rhs1` で受け渡し、演算順序とピボット判定はチケット通りにした。
  - C: `schur_to_eigen` の後退代入ループで各ブロック求解後に `w` の最大絶対値が `one / smin` を超えたらスケーリングして桁あふれを防いだ。
  - B: `real_schur_2d_core` で副対角のゼロ判定に `local_iter >= 10` の下限 `eps * eps` を追加し、Francis ダブルシフトを `(T - mid)^2 + rest` 形式（実固有値 2 つのときは右下に近い方を 2 回使う LAPACK `dlahqr` 規則）に置き換えた。
  - D: `lift` を `max_abs_slice` の直前に追加し、`hessenberg_2d_core`、`real_schur_2d_core` の 2×2 Givens 回転および QR バルジ追跡の鏡映に適用した。
- 追加した回帰テスト（`tests/linalg.rs`）:
  - `eig_handles_shared_blocks_shift_stalls_chains_and_tiny_columns`: A〜C の再現 5 行、`A^2 = -I`、`chain n`（`f64`: 20・21・22・40・60、`f32`: 7・8・15）、D の 3 行、`4x4 {0, 1}` の代表サンプル（全件 65,536 は下で確認）。
  - `wasm_o0_and_o3_eig_gd41_cases_match_native`: A〜C の再現 5 行を `wasm32-unknown-unknown` `-O0`・`-O3` で実行検証。
- 実行した検証:
  - 再現プログラム（修正前）: `oscillators: 0.878966...`、`two swaps` / `projection`: `DidNotConverge`、`chain 22: nan`、D の `f32`: `5+0i`、`f64`: `2.4647...` / `0.2852...` で再現を確認。
  - 再現プログラム（修正後、`target/debug/tsuzuri run` 既定・`-O0`・`-O3`・`--backend fast`）: 5 行とも `2.78e-15` 以下、D の `f32` は 0（`<= 2.98e-8`）が 5 個と `0.9999999` が 2 個、`f64` は `1`・`1.2499999999999993`・`0.24999999999999994`。
  - `-O3` 網羅・乱数検証:
    - 4 次 `{0, 1}` 全 65,536 個: `b64=0 w64=1.3211653993039363e-14 b32=0 w32=0.000005364418`（`two swaps` 系の `{0, 1}` 4 次 5,000 個もこの全件集合に含まれる）。
    - `f32` 整数射影行列（10 次 4,000・16 次 1,500・30 次 200）: `dnc=0 bad=0 worst_rel=0.0000025629997`。
    - 16 次射影 4,000・10 状態マルコフ連鎖 4,000・10 次上二重対角相似変換 3,000（`f64`・`f32` 計 22,000 件）: `fam_dnc=0`。
    - 3 次 `{-1, 0, 1}` 全 19,683 個: `int3x3_bad=0`。
  - `cargo fmt --all -- --check`: 成功。
  - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_numeric linalg:: polynomial::`: 18 件通過（`linalg::` 13 件、`polynomial::` 5 件、exit 0）。
- チケットから外れた判断: `solve_pair` は内部配列のヒープ確保を避けるためスカラー引数版にした（演算順・結果は同一）。
- 更新した文書: なし（既存の仕様記述は変更不要）。`tsuzuri-docs` も変更不要。
- 変更したファイル: `std/Linalg.tz`, `tests/linalg.rs`, `_features/_completed/GD41-eig-shared-blocks-and-shift-stalls.md`, `_features/_completed/GD41-appendix-model.md`。
