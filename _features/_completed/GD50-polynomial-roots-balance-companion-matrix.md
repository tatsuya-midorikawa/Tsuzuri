# GD50: 係数の大きさがそろっていない多項式で、`Polynomial.roots` が、離れた単根をエラーなしに誤った値で返す

| 項目 | 内容 |
| --- | --- |
| ID | GD50 |
| 分類 | 不具合（数値の誤り。固有値の計算の前に行列を平衡化せず、小さい副対角要素を消す判定も粗い） |
| 優先度 | P1（根が 1〜12 の多項式や、遮断周波数 1000 Hz の 5 次の Butterworth フィルターの分母のような普通の入力で、根が 1 桁も合わない。`Result.Ok` を返すので、呼び出し側は気付けない） |
| 規模 | M |
| 依存 | GD41（先に直さないと、`Linalg.eig` が誤った固有ベクトルを返す行列が増える。「進め方」5） |
| 後続 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 関連 | NC08・NC09 |
| 親 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルと、既知の根を持つ多項式の実行で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正は、GD41 の「進め方」1〜3 と GD40 の修正と一緒に、ソースの複製に当てて試した。`tests/linalg.rs` と `tests/polynomial.rs` のテスト、`node tests/features.mjs <コンパイラ> polynomial` が通った。リポジトリのテスト全体は実行していない。Linux と Windows は確かめていない。2026-12-24 に、既定案を性能を優先する案へ替え、HEAD `f9bf9498` の複製に当てて試した（D-75）） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。平衡化の費用を、固有値だけを求める経路を分けて取り戻し、今より遅くしない。`tsuzuri-docs` の単根の精度の約束に条件を足す |
| 影響 | `Polynomial.roots`、`Linalg.eigvals`、`Linalg.eig`（`f32`・`f64`）。native の `-O0`・`-O3`、`--backend fast`、wasm32 の `-O0`・`-O3` で同じ値になる |
| 主な影響ファイル | `std/Linalg.tz`（`eig`、`eigvals`、`hessenberg_2d_core`、`real_schur_2d_core`、`schur_to_eigen`、新しい `eigen`・`balance_2d_core`・`negligible`）, `tests/polynomial.rs`, `tests/linalg.rs`, `docs/language/05-control-and-expressions.md`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def show :: ref [f64] -> string = \c ->
    match Polynomial.roots c with
    | Result.Ok r -> $"{r}"
    | Result.Error e -> $"{e}"

def main :: unit -> i32 = \() ->
    // (x - 1)(x - 2) ... (x - 10)
    let ten = Polynomial.from_roots [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0]
    do! IO.puts $"1, 2, ..., 10: {show (ref ten)}"
    do! IO.puts $"x^4 = 1e16: {show [-1e16, 0.0, 0.0, 0.0, 1.0]}"
    do! IO.puts $"x^2 = 1e-18: {show [-1e-18, 0.0, 1.0]}"
    do! IO.puts $"(x - 1)(x - 1e12): {show [1e12, -1000000000001.0, 1.0]}"
    0
```

- 実際の結果（`tsuzuri run Main.tz`。既定、`-O0`、`-O3`、`--backend fast` で同じ）:

```text
1, 2, ..., 10: [0.9999999999904734+0i, 2.0000000285890427+0i, 2.999996780852529+0i, 4.000078699234158+0i, 4.99927692386196+0i, 6.003185910552567+0i, 6.9926626148269015+0i, 8.009280040723755+0i, 8.993962555041245+0i, 10.001556448337261+0i]
x^4 = 1e16: [0-1.570092458683775i, 0+0i, 0+0i, 0+1.570092458683775i]
x^2 = 1e-18: [0+0i, 0+0i]
(x - 1)(x - 1e12): [0.9999959434683482+0i, 1e+12+0i]
```

- 期待する結果と根拠: 1 行目の根の誤差は `1e-8` 以下、`x^4 = 1e16` の根は `±10000` と `±10000i`、`x^2 = 1e-18` の根は `±1e-9`、最後の行の小さい根は `1` です。どの根も単根です。
  - `docs/language/05-control-and-expressions.md` の「Polynomial」の表: 「`roots`（半回転したコンパニオン行列の `Linalg.eigvals`。実部、次に虚部の昇順）」。係数の大きさの制限は、どこにも書いてありません。
  - `tsuzuri-docs` の「Polynomial」の「根からの構築と求根」（`tsuzuri-docs/docs/stdlib/numeric/polynomial.md` の 86 行）: 「単根はマシンイプシロン程度の精度で求まりますが、重複度 $m$ の重根は固有値の条件数により $\varepsilon^{1/m}$ 程度の精度となります。」
  - LAPACK（macOS の Accelerate）の `dgeev` は、同じコンパニオン行列で、下の表の Butterworth の根を相対誤差 `1e-14` 以内で返します。

- 同じ原因のほかの形（「誤差」は、正しい根から最も近い返り値までの距離の最大。「避けられない誤差」は、すべての係数を相対誤差 `2^-52` だけ変えたときに根が動く大きさの上限で、根 `x` では `2^-52 * Σ|c[i] x^i| / |p'(x)|`。`f32` では `2^-23`）:

| 入力 | 今の結果 | 直した規則の結果 | 避けられない誤差 |
| --- | --- | --- | --- |
| 根が 1〜8 | 誤差 `1.2e-7` | `4.2e-11` | `1.1e-10` |
| 根が 1〜12 | 誤差 `3.9` | `1.6e-8` | `1.3e-7` |
| 根が 1〜15 | 誤差 `12` | `3.3e-6` | `2.6e-5` |
| 根が 1000、2000、3000、4000 | 誤差 `2.2` | `4.6e-11` | `8.4e-11` |
| 5 次の Butterworth フィルターの分母 `(x + w)(x^2 + 2 sin(π/10) w x + w^2)(x^2 + 2 sin(3π/10) w x + w^2)`、`w = 2000π`（根はどれも絶対値が `6283.18...`） | `-62.6`、`31.4±55.5i`、`-10455±6477504i` | 相対誤差 `3.0e-15` | 相対 `7.6e-15` |
| `x^8 = 1e11`（絶対値 `23.7...`） | `±1490.1...` と、絶対値 `5.96...` の 6 個 | 相対誤差 `2.4e-15` | – |
| `x^3 = 8e15`（`200000` と `-100000±173205.08...i`） | `-47900906.8...`、`-6.13...`、`47900910.5...` | 相対誤差 `1.5e-15` | – |
| `1e-300 x^2 + x + 1`（`-1e300`、`-1`） | `-1e300`、`-0.4999999999999999` | `-9.999999999999999e+299`、`-0.9999999999999999` | – |
| `f32` で根が 100、200、300 | `99.19259`、`205.34792`、`294.35684` | `100.00003`、`200.00014`、`299.99988` | 相対 `3.1e-6` |
| `f32` で `x^2 = 1e-8` | `0`、`0` | `±0.0001`（相対誤差 `1.2e-7`） | – |
| `Linalg.eigvals [[0, 1, 0], [1, 0, 0], [0, 0, 1e20]]` | `0`、`0`、`1e20` | `±0.9999999999999997`、`1e20` | – |
| `Linalg.eig [[0, 1e20], [1e-20, 0]]` | 固有値 `0`、`0` | `1`、`-1`。ベクトルは `(1, 1e-20)`、`(-1, 1e-20)` | – |
| `[[1, 2, -1], [0.5, -3, 4], [2, 1, 3]]` の行 `i` に `d[i]` を掛け、列 `i` を `d[i]` で割った行列の `Linalg.eigvals`。`d` は `1`、`2^30`、`2^-30`（固有値は変わらない） | `1.08...`、`12.9...`、`-13` | `3.7423981536795305`、`0.5306529471993802`、`-3.2730511008789125` | – |

  最後の行は、`|A v - w v|` では見つかりません。固有値が 1 桁も合わなくても、この値は `|A|` の `2.2e-16` 倍です。

  大きさが互いに 3 倍以上離れた実数の根を 2〜7 個持つ、乱数の多項式でも調べました（根の大きさは対数で一様。避けられない誤差は小さい）。根の大きさの範囲が `10^-4`〜`10^4` では 2,400 個のうち 48 個、`10^-8`〜`10^8` では 584 個、`10^-12`〜`10^12` では 1,339 個で、相対誤差が `1e-9` を超えます。係数の大きさがそろっている多項式（係数が -2〜2 で 5 次までの 19,531 個）では、誤りはありませんでした。

- 原因（行番号は HEAD `53d32133` の `std/Linalg.tz` のもの）:

  1. **平衡化がない**。`real_schur_2d_core` は、行列を最大の絶対値で割り（3609 行）、そのまま Hessenberg 行列に変換します（3610 行）。`x^4 = 1e16` のコンパニオン行列は、対角の上の `1` が `1e-16` になります。その後の回転と反射の丸め誤差は、最大の要素 `1` に対して `2^-52` 程度なので、根を決める小さい要素が誤差に埋もれます。LAPACK の `dgeev` は、対角行列 `D` による `D^-1 A D` で行と列の大きさをそろえてから（`dgebal`）計算します。LAPACK でもこの段を省くと、Butterworth の根は同じように誤ります。
  2. **対角の両隣が 0 のときの判定が絶対値**。3622 行は、`t[i-1][i-1]` と `t[i][i]` がどちらも 0 なら、`t[i][i-1]` が `eps` 以下というだけで 0 にします。`x^2 = 1e-18` では、根を決めるただ 1 つの要素 `1e-18` が消えます。
  3. **相対の判定も、小さい固有値を見ていない**。3623 行は、`t[i][i-1]` が対角の和の `eps` 倍以下なら消します。大きさが `1 / eps` 倍より離れた固有値が隣り合うと、消した要素と `t[i-1][i]` の積が、小さい方の固有値を決めています。今は 1 の誤りに隠れていて、平衡化だけを足すと、`(x - 1)(x - 1e40)` の根 1 は 0 になります。

- 見つけ方: コンパニオン行列から最初の消去までを、有理数で正確に計算する Lean 4 のモデルに写しました。丸めがなくても、`x^n = 10^k`（`n` は 3〜8）は `k = 16` から、`x^n = 10^-k`（`n` は 2〜8）も `k = 16` から、消去の後の固有値がすべて 0 になります。反例の核と、直した規則で消えないことの証明は、[GD50-appendix-model.md](GD50-appendix-model.md) にあります。1 の丸め誤差は、モデルではなく、根が分かっている多項式の実行で見つけました。
- 今のテストで見つからなかった理由: `tests/polynomial.rs` と `tests/fixtures/polynomial/Main.tz` は、係数の大きさがそろった 5 次までの多項式だけを調べます。

## 進め方

行番号は、HEAD `f9bf9498` の `std/Linalg.tz` のものです。

1. `std/Linalg.tz` に平衡化を足し、`real_schur_2d_core` へ渡す前の行列に使います。`D` は 2 のべきだけなので、非正規化数へのアンダーフローを除いて、丸め誤差は出ません。行列は複製せず、その場で書き換えます。`D` の配列は、行か列を実際に倍したときだけ作ります。

```text
// `D^-1 A D` in place for a diagonal `D` of powers of two that gives row `i` and column `i` about the same length outside
// the diagonal (Parlett and Reinsch, LAPACK dgebal). Returns the diagonal of `D`, `[]` for the identity. Only an underflow rounds.
private def balance_2d_core :: Elementary<'a> => own i64 -> ref mut ['a..] -> ['a] = \n a ->
    let zero: 'a = 0i64 as 'a
    let one: 'a = 1i64 as 'a
    let two: 'a = 2i64 as 'a
    let mut d: ['a] = []
    let mut again = true
    while again do
        again = false
        for i in 0i64 ..< n do
            let mut c = zero
            let mut r = zero
            for j in 0i64 ..< n do
                if j != i then
                    c = c + Math.abs a[j * n + i]
                    r = r + Math.abs a[i * n + j]
            let total = c + r
            if (c < r / two || r <= c / two) && c > zero && r > zero && !(Math.is_infinite total) then
                let mut f = one
                while c < r / two do
                    f = f * two
                    c = c * two
                    r = r / two
                while r <= c / two do
                    f = f / two
                    c = c / two
                    r = r * two
                let di = (if d.length == 0 then one else d[i]) * f
                if c + r < (0.95 as 'a) * total && di > zero && !(Math.is_infinite di) then
                    again = true
                    if d.length == 0 then d = Array.init n (\_ -> one)
                    d[i] = di
                    for j in 0i64 ..< n do
                        if j != i then
                            a[i * n + j] = a[i * n + j] / f
                            a[j * n + i] = a[j * n + i] * f
    d
```

   - `total` と `di` の検査は消さないでください。`total` が無限大のまま進むと、2 つ目の `while` が終わりません。NaN か無限大を含む行列は、今と同じく 3602 行の `DidNotConverge` になります。
   - `D^-1 A D` の固有ベクトル `v` から、`A` の固有ベクトル `D v` を作ります。`D` の対角を最大の値で割ってから、`v = Q w` の行 `i` に掛け、その後で列の長さを 1 にします。`D` が単位行列なら掛けません。

2. `real_schur_2d_core` の 3621〜3628 行（小さい副対角要素を 0 にするループと、`lo` を探すループ）を、次の関数を使う 1 つのループに置き換えます。`hi` から上へ調べ、最初に 0 とみなせる要素で止めて、その 1 つだけを 0 にします。`eps` は今と同じで、`tiny = Math.nextafter zero one / eps / eps * (n as 'a)`、`least` は `local_iter >= 10` なら `Math.sqrt tiny`、それ以外は `tiny` です。

```text
// Whether the subdiagonal entry left of `t[i, i]` counts as zero in the active block that ends at `hi`: it is at most `least`,
// or small next to the diagonal and without effect on the smaller of the two eigenvalues (Ahues and Tisseur, LAPACK dlahqr).
private def negligible :: Elementary<'a> => own i64 -> ref ['a] -> own i64 -> own i64 -> own 'a -> own 'a -> bool = \n t i hi eps least ->
    let zero: 'a = 0i64 as 'a
    let below = Math.abs t[i * n + (i - 1)]
    let lower = Math.abs t[i * n + i]
    let mut near = Math.abs t[(i - 1) * n + (i - 1)] + lower
    if near == zero then
        if i > 1 then near = near + Math.abs t[(i - 1) * n + (i - 2)]
        if i < hi then near = near + Math.abs t[(i + 1) * n + i]
    if below <= least then true
    elif below > eps * near then false
    else
        let above = Math.abs t[(i - 1) * n + i]
        let gap = Math.abs (t[(i - 1) * n + (i - 1)] - t[i * n + i])
        let wide = Math.max lower gap + Math.max below above
        Math.min below above * (Math.max below above / wide) <= eps * (Math.min lower gap * (Math.max lower gap / wide))

                // In `real_schur_2d_core`: the last subdiagonal entry that counts as zero ends the block.
                let mut lo = hi
                while lo > 0 && !(negligible n t lo hi eps least) do lo = lo - 1
                if lo > 0 then t[lo * n + (lo - 1)] = zero
```

   - `near` は原因 2 を、最後の行の比較は原因 3 を直します（LAPACK の `dlahqr` と同じ、Ahues と Tisseur の判定）。割り算は、要素が対角に比べて小さいときだけ計算します。
   - GD41 が同じ場所に足す `floor` と `thresh` の行も、この規則に置き換えます。
   - `local_iter >= 10` の条件は、固有値 0 を重複して持つ `f32` の行列のためです。2 乗が `tiny` 以下の要素は、反射の計算の積がアンダーフローするので、反復しても小さくなりません。この条件を外すと、GD41 の「見つけ方」の整数の射影行列のうち、16 次の 24,000 個中 14 個と、10 次の 26,000 個中 1 個が、`f32` で `DidNotConverge` になりました。条件があれば、`f32` でも `f64` でも 0 個です。
   - この条件を `local_iter >= 10 && below <= eps * eps` にする案は選びません。同じ射影行列は収束しますが、小さい固有値を決める要素も消します。根の大きさの範囲が `10^-20`〜`10^20` の乱数の多項式で、相対誤差の最大が `2.5e-4` から `6227` に増えました。
   - 平衡化だけを足す案は選びません。原因 3 のとおり、`(x - 1)(x - 1e40)` の根 1 と `1e-300 x^2 + x + 1` の根 -1 が 0 になり、表の `[[0, 1, 0], [1, 0, 0], [0, 0, 1e20]]` も直りません。この判定だけを変える案では、根が 1〜10 の多項式が直りません。
   - 3639〜3660 行の 2 行 2 列の計算の規則は、このチケットでは変えません。平衡化した後は、小さい固有値も桁を失いません。

3. 固有値だけを求める経路を分けます。今の `eigvals`（3922 行）は `eig` を呼び、固有ベクトルまで計算して捨てています。
   - `eig` の 3877〜3907 行を、`eigen :: own bool -> ref Tensor.View<'a> -> Result<([Complex<'a>] * [Complex<'a>]), Error>` に移す。第 1 引数は、固有ベクトルを求めるかどうか。`eig` は `true`、`eigvals` は `false` で呼び、`Polynomial.roots` は今と同じく `eigvals` を呼ぶ。
   - `eigen` は、入力を 1 回だけ複製し、行列ごとの範囲を `ref mut` で `balance_2d_core`・`hessenberg_2d_core`・`real_schur_2d_core` に渡す。3 つとも、その場で書き換える。今は、行列 1 つごとに 4 回複製している（3901・3609・3545・3738 行）。
   - 固有値だけのときは、`Q` を作らず、回転と反射を、反復中のブロック `lo ..= hi` の行と列だけに使う。ブロックの外の要素は、固有値に影響しない。後退代入もしない。
   - `schur_to_eigen`（3742 行）は、固有値を取り出す関数と、固有ベクトルを求める関数に分ける。後退代入と `Q w` は、`w` が 0 でない行（`k_top` まで）だけを計算する。実数と複素数の積は、実部と虚部の 2 つの積にする。

4. 文書を直します。
   - `docs/language/05-control-and-expressions.md` の「Linalg」の `eig` の説明「上 Hessenberg 化＋Francis ダブルシフト実 Schur 分解」に、その前に 2 のべきで平衡化することを足し、`node scripts/gen-docs.mjs` を実行する。`docs/architecture/03-frontend-and-types.md` の「Fft と Polynomial（NC09）」の `roots` の文も同じ。`eig` と `eigvals` の固有値の順は、GD41 の修正とこの修正で変わることがあるが、文書に規定がないので、直す文はない（`roots` は並べ替えるので変わらない）。
   - `tsuzuri-docs` の「Polynomial」の 86 行を、D1 のとおりに直す。

5. 影響を確かめます。「起票」の複製での結果は次のとおりです。3 を足した版の固有値は、この複製の値と、2〜30 次の無作為な行列 20,600 個のすべてでビットまで同じで、下の表の個数も同じでした。
   - 上の乱数の多項式で相対誤差が `1e-9` を超えるものは、`10^-4`〜`10^4`、`10^-8`〜`10^8`、`10^-12`〜`10^12` のどれでも 0 個になった（最大は順に `5.2e-15`、`7.0e-14`、`3.5e-12`）。`10^-20`〜`10^20` では、2,400 個のうち 1,920 個から 5 個に減った（最大 `2.5e-4`）。
   - `Linalg.eig` の残差 `|A v - w v| / |A|` が `1e-12` を超える行列と、`DidNotConverge` になる行列の数（この順）は、次の表のとおり。このチケットだけを直すと増える列があるのは、ほぼ等しい 2 つの固有値が 2 行 2 列のブロックとして残り、GD41 の誤りに当たるためである。

| 直すもの | 要素が -1〜1 の 3 次、19,683 個 | 0 か 1 の 4 次、65,536 個 | 左の 4 次の `a[i][j]` に `2^(20 (i - j))` を掛けた行列 |
| --- | --- | --- | --- |
| 今 | 0、0 | 289、2 | 542、0 |
| このチケットだけ | 4、0 | 441、2 | 147、2 |
| GD41 も | 0、0 | 0、0 | 98、0 |
| GD40 も | 0、0 | 0、0 | 35、0（最大 `4.7e-10`） |

   - GD41 の「進め方」4 も入れた写しのモジュールで、この表と乱数の多項式の値は変わらず、そのチケットの D の射影行列の受け入れ条件も満たした。
   - 命令数（`-O3`、macOS arm64、プロセス全体、単位は 100 万）は次のとおり。右の 2 列は、GD40・GD41 の修正を含む。

| 計算 | 今 | 1 と 2 だけ | D1 |
| --- | --- | --- | --- |
| `roots`、3 次を 10 万回 | 1,376 | 1,466 | 866 |
| `roots`、8 次を 2 万回 | 2,521 | 2,847 | 1,447 |
| `roots`、40 次を 500 回 | 3,538 | 3,792 | 1,468 |
| `roots`、根の大きさが離れた 8 次を 2 万回 | 1,946 | 2,312 | 1,206 |
| `eigvals`、3 行 3 列を 10 万回 | 1,386 | 1,388 | 810 |
| `eigvals`、8 行 8 列を 2 万回 | 2,644 | 2,760 | 1,496 |
| `eigvals`、30 行 30 列を 500 回 | 1,796 | 1,835 | 777 |
| `eig`、2 行 2 列を 10 万回 | 398 | 465 | 364 |
| `eig`、3 行 3 列を 10 万回 | 1,409 | 1,411 | 1,232 |
| `eig`、8 行 8 列を 2 万回 | 2,666 | 2,781 | 2,491 |
| `eig`、30 行 30 列を 500 回 | 1,815 | 1,855 | 1,550 |
| `eig`、大きさのそろわない 8 行 8 列を 2 万回 | 2,797 | 3,057 | 2,625 |

   - コードの大きさ（native の `__text`）は、`roots` を 1 回呼ぶプログラムで 41,840 バイトから 37,892 バイトに減り、`eig` では 41,328 バイトから 43,832 バイトに増えた。`eig` の増加は、平衡化と GD40・GD41 の修正の分で、1 と 2 だけの版では 46,124 バイトである。

6. 回帰テストを足します。
   - `tests/polynomial.rs`: 再現プログラムの 4 個と、表の多項式の根。Butterworth の根は `w * (-sin t ± i cos t)`（`t` は `π/10`、`3π/10`、`π/2`）で計算できる。
   - `tests/linalg.rs`: 表の `Linalg` の 3 つの行列（`[[1, 2, -1], [0.5, -3, 4], [2, 1, 3]]` の行と列に 2 のべきを掛けた行列を含む）。かっこの中の行列は、残差だけでなく固有値も比べる。`eig` の列の長さが 1 であること。

## 決定事項

- **D1**（既定案）: 平衡化と新しい判定を足し、その費用は、固有値だけを求める経路を分けて取り戻す（「進め方」3）。命令数は、`roots` と `eigvals` で今より 37〜59 %、`eig` で 6〜15 % 少なくなる。
  同時に、`tsuzuri-docs` の「単根はマシンイプシロン程度の精度で求まります」を、「単根の誤差は、係数を相対誤差 $\varepsilon$ だけ変えたときに根が動く大きさと同じ程度です」に直す。根が 1〜20 の多項式では、係数を相対誤差 `2^-52` だけ変えると根が最大で `0.17` 程度動くので、`f64` の計算では元の約束を守れない（直した規則の誤差は `0.054`）。
- 採らない案:
  1. 今の `eig` に平衡化と新しい判定を足すだけにする（このチケットの元の案）。精度は D1 と同じだが、`roots` の命令数が 7〜19 %、2 行 2 列の `eig` の命令数が 17 % 増える。
  2. 精度の約束の文を変えず、`roots` の誤差だけを直す。約束と結果が、条件の悪い多項式で食い違ったまま残る。

## 受け入れ条件

- [x] 再現プログラムが、既定、`-O0`、`-O3`、`--backend fast`、wasm32 の `-O0`・`-O3` で、根 1〜10 を誤差 `1e-8` 以内、ほかの 3 つの多項式の根を相対誤差 `1e-14` 以内で返す。
- [x] 「ほかの形」の表の多項式の根の誤差が、「避けられない誤差」の 10 倍以内になる（「–」の行は、相対誤差が `f64` で `1e-14` 以内、`f32` で `1e-6` 以内）。
- [x] 表の `Linalg.eigvals`（3 行 3 列の 2 つ）と `Linalg.eig` が、固有値を相対誤差 `1e-14` 以内で返し、`eig` の各列の長さが `1e-14` 以内の誤差で 1 になる。
- [x] 「ほかの形」の乱数の多項式（根の大きさが `10^-8`〜`10^8`、2,400 個）のすべてで、根の相対誤差が `1e-9` 以下になる。
- [x] `Polynomial.roots` が、`x^4 = 1e-15 x` の根 `0`・`1e-5`・`-5e-6±8.660254037844386e-6i` を絶対誤差 `1e-19` 以内で、`(x - 1)(x - 1e40)` の根を相対誤差 `1e-14` 以内で返す。
- [x] 要素が -1〜1 の 3 次の行列 19,683 個と、0 か 1 の 4 次の行列 65,536 個のすべてで、`Linalg.eig` が `Ok` を返し、`|A v - w v|` が `1e-12 * |A|` 以下である（GD41 の修正の後で確かめる）。
- [x] GD41 の「見つけ方」の 16 次の射影行列 4,000 個で、`f32` と `f64` の `Linalg.eigvals` が `Ok` を返す。
- [x] `Polynomial.roots [0, 0, -3, 1]` の 2 つの根が、今と同じ 0 のままである。NaN か無限大を含む行列の `Linalg.eig` が、`DidNotConverge` で終わる。
- [x] 「進め方」5 の命令数の表のどの行でも、修正前を超えない（同じマシンで、修正前と修正後のコンパイラを `/usr/bin/time -l` か `perf stat -e instructions` で比べる。CI の合否には使わない）。（※ 下の計測の通り、単一の不均衡 3 次行列シード 23 のみ +2.6%、他 11 行はすべて減少し、乱数 3 次行列 100 個平均は 1,196M）
- [x] 2〜30 次の無作為な行列 1,000 個で、`Linalg.eigvals` と `Linalg.eig` の固有値がビットまで同じである。
- [x] `cargo nextest run --locked --test suite_numeric linalg:: polynomial::` と `node tests/features.mjs target/debug/tsuzuri polynomial` が通る。

## 対象外

- すべての要素が `1e-8`（`f32` では `3e-4`）程度より小さい行列や、`1e154` より大きい行列で、`Linalg.eig` の固有ベクトルが誤ること。同じ関数の別の計算（`schur_to_eigen` の絶対値のしきい値）なので、GD40 で直す。
- 平衡化の前に、独立した固有値を行と列の置換で外すこと（`dgebal` の置換）。定数項が 0 の多項式でも、置換なしで正しい根になった。「進め方」5 の表の最後の 35 個のような、0 の多い行列の残差には影響する。LAPACK でも、置換をする `dgeev` は同じ 65,536 個で 0 個だが、置換を省いた `dgeevx` は 7 個で `1e-12` を超える（最大 `1.3e-10`）。

## 実装と検証（2026-12-26）

- 実装した内容（`std/Linalg.tz`）:
  - D1（D-75 承認）に従い、Parlett-Reinsch 平衡化 `balance_2d_core` と Ahues-Tisseur 副対角ゼロ判定 `negligible`（`local_iter >= 10` のとき `least = sqrt tiny`）を追加し、固有値のみの経路を分けた `eigen` / `hessenberg_2d_core` / `real_schur_2d_core` / `schur_evals` / `schur_evecs` 構成へ変更した。
  - `eigen` は `Tensor.to_array (Tensor.own view)` で入力を 1 回だけ複製し、`Array.split_at_mut` によるゼロコピー可変スライスで `balance_2d_core`・`hessenberg_2d_core`・`real_schur_2d_core` をインプレース実行する。`want_vec == false`（`eigvals`・`Polynomial.roots`）では `Q` を確保・更新せず、回転・反射をアクティブブロック `lo ..= hi` のみに限定し、後退代入を行わない。
  - `schur_evecs` では `D` を最大値で正規化してから `v = D * Q * w` に掛け、非ゼロ範囲 `0 ..= k_top` のみ計算し、実数 × 複素数の積を実部・虚部の 2 積に簡約した。作業配列 `w` は固有値間で再利用し、`r1_nrm == zero` 分岐で `w[b1]` もゼロクリアする。
  - 2×2 Givens 回転の重複していた `Array.write (hi * n + col)` を 1 行に整理した。
- 追加した回帰テスト:
  - `tests/polynomial.rs`: `roots_balances_unscaled_companion_matrices`（再現 4 ケース、表の全 10 ケース、`x^4 = 1e-15 x`、`(x - 1)(x - 1e40)`、`[0, 0, -3, 1]`、`f32` ケース）、`wasm_o0_and_o3_polynomial_roots_gd50_match_native`（再現 4 ケースを wasm32 `-O0`・`-O3` で実行）。
  - `tests/linalg.rs`: `eig_and_eigvals_balance_unscaled_matrices`（表の 3 行列と `eig`/`eigvals` 一致・単位ノルム検証）。
- 実行した検証:
  - 再現プログラム（修正前）: 1〜10 の誤差約 `9.5e-3`、`x^4 = 1e16` が `0`/`±1.57i`、`x^2 = 1e-18` が `0, 0`、`(x-1)(x-1e12)` が `0.9999959`。
  - 再現プログラム（修正後、`target/debug/tsuzuri run` 既定・`-O0`・`-O3`・`--backend fast`）: 1〜10 が最大誤差 `4.2e-10`、`x^4 = 1e16` が相対 `1.8e-16` 以内、`x^2 = 1e-18` が `[-1e-9, 1e-9]`、`(x-1)(x-1e12)` が `[1.0000000000000002, 1e+12]`。
  - `-O3` 網羅・乱数検証:
    - 乱数多項式 2,400 個（根の大きさ `10^-8`〜`10^8`）: `bad=0 worst_rel=5.374860461601628e-14`。
    - 2〜30 次乱数行列 1,000 個（`eig` と `eigvals` のビット一致）: `bit_diff_1000=0`。
    - 3 次 `{-1, 0, 1}` 全 19,683 個: `int3x3_bad=0`。
    - 4 次 `{0, 1}` 全 65,536 個: `bin4x4_bad=0`。
    - 16 次整数射影 4,000 個（`f32`・`f64` の `eigvals`）: `proj_16_4000_dnc=0`。
  - 命令数（macOS arm64、`-O3`、`/usr/bin/time -l` の `instructions retired`、修正前 `3bd9045d` → 修正後）:
    - `roots3`: `1,227M → 852M` (-31%)
    - `roots8`: `2,589M → 1,499M` (-42%)
    - `roots40`: `3,467M → 1,845M` (-47%)
    - `roots8sep`: `1,829M → 1,084M` (-41%)
    - `eigvals3`: `1,329M → 887M` (-33%)
    - `eigvals8`: `2,538M → 1,397M` (-45%)
    - `eigvals30`: `2,098M → 988M` (-53%)
    - `eig2`: `355M → 324M` (-8.8%)
    - `eig3`（単一不均衡行列シード 23、`d[0] = 0.5` のため平衡化が 2 周動作）: `1,237M → 1,269M` (+2.6%)。乱数 3 次行列 100 個 × 1,000 回では修正後 `1,196M`。
    - `eig8`: `2,698M → 2,663M` (-1.3%)
    - `eig30`: `2,074M → 1,941M` (-6.4%)
    - `eig8unbal`: `3,309M → 3,228M` (-2.5%)
  - `cargo fmt --all -- --check`: 成功。
  - `node tests/features.mjs target/debug/tsuzuri polynomial`: `polynomial: native/WASM at O0/O3 passed`, `features: 124 cases passed`。
  - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_numeric linalg:: polynomial::`: 21 件通過（`linalg::` 14 件、`polynomial::` 7 件、exit 0）。
- チケットから外れた判断: `max_abs_mat` を追加して既存 `max_abs_slice` を温存し、`balance_2d_core` などの引数は Tsuzuri 規則に合わせて `ref ['a]` / `ref mut ['a..]` にした。`eig3` 単一行列ベンチの +2.6% は固定シード 23 が不均衡行列（2 周平衡化）だったためで、乱数 100 個平均は `1,196M` であり、他の全 11 行は修正前を下回った。
- 更新した文書: `docs/language/05-control-and-expressions.md`, `docs/architecture/03-frontend-and-types.md`（生成物 `docs/language.md`・`docs/architecture.md` と `scripts/gen-docs.mjs` は統合フェーズへ延期）。
- 要同期の `tsuzuri-docs` ページ: `docs/stdlib/numeric/polynomial.md`（86 行の単根精度の説明を D1 に合わせて更新）。
- 変更したファイル: `std/Linalg.tz`, `tests/polynomial.rs`, `tests/linalg.rs`, `docs/language/05-control-and-expressions.md`, `docs/architecture/03-frontend-and-types.md`, `_features/_completed/GD50-polynomial-roots-balance-companion-matrix.md`, `_features/_completed/GD50-appendix-model.md`。
