# GD45: `Linalg` の `matrix_power`・`trace`・`diagonal` が `i64` の最小値で単位行列やトラップになり、`vector_norm (P p)`・`matrix_power`・`eigh` が無限大かそれに近い要素で誤った値になり、`f32` の `eigh` が辺の少ないグラフの隣接行列で `DidNotConverge` を返す

| 項目 | 内容 |
| --- | --- |
| ID | GD45 |
| 分類 | 不具合（整数の符号反転のオーバーフロー、浮動小数点の途中の計算の桁あふれ、ごく小さい要素の扱い） |
| 優先度 | P2（C: 辺の少ないグラフの隣接行列で、`f32` の `eigh` が 0.3〜5 % の割合でエラーになる。まれに、誤った固有ベクトルを `Result.Ok` で返す。`f64` で計算すれば、ほぼ避けられる。A と B は、`i64` の最小値、無限大の要素、最大値の半分を超える要素でだけ起きる） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | NC02・NC08 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（A と B は、境界の引数を与えた呼び出しで見つけ、別の担当が最初から再現して確かめた。C は、GD41 の修正を試したときに見つけた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜5 の修正は、ソースの複製に当てて試し、native と wasm32 の `-O0`・`-O3`、`--backend fast`、AddressSanitizer で直ることを確かめた。GD40 と GD41 の修正も同時に当てた複製で、`suite_numeric` の `linalg::`・`polynomial::`・`tensor_ops::` のテスト 11 個が通った。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（文書に書いてある結果を返すように直すだけである） |
| 影響 | A: `Linalg` の `matrix_power`・`diagonal_view`・`diagonal`・`trace` と `Tensor.diagonal`。B: `Linalg` の `vector_norm (P p)`・`matrix_power`・`eigh`・`eigvalsh`・`eigh_complex`・`eigvalsh_complex`（`f32`・`f64`）。C: `qr`・`eigh`・`eigvalsh`・`eigh_complex`・`eigvalsh_complex`。native の `-O0`・`-O3`、`--backend fast`、wasm32 の `-O0`・`-O3` で同じ結果になる |
| 主な影響ファイル | `std/Linalg.tz`（`diagonal_view`、`matrix_power`、`slice_vec_norm`、`qr_2d_core`、`eigh_2d_core`、`eigh_complex_2d_core`、`tql2_tridiag`、新しい `lift`）, `std/tensor/01-types-and-views.part`（`diagonal`）, `std/Tensor.tz`（`std/tensor/` から自動生成される）, `tests/linalg.rs`, `tests/tensor_ops.rs` |
| 再現 | 「現状」を参照 |

## 現状

行番号は HEAD `53d32133` のものです。どの出力も、既定・`-O0`・`-O3`・`--backend fast` で同じです。

### A. `i64` の最小値の符号を反転している

```text
def main :: unit -> i32 = \() ->
    let t = Tensor.of_array [2, 2] [1.0, 1.0, 0.0, 1.0]
    let v = Tensor.view (ref t)
    let min = -9223372036854775807 - 1
    do! IO.puts $"matrix_power (min + 1): {Tensor.to_array (Result.get (Linalg.matrix_power (min + 1) (ref v)))}"
    do! IO.puts $"matrix_power min: {Tensor.to_array (Result.get (Linalg.matrix_power min (ref v)))}"
    do! IO.puts $"trace (min + 1): {Tensor.to_array (Result.get (Linalg.trace (min + 1) 0 1 (ref v)))}"
    do! IO.puts $"trace min: {Tensor.to_array (Result.get (Linalg.trace min 0 1 (ref v)))}"
    0
```

```text
$ tsuzuri run Main.tz
matrix_power (min + 1): [1, -9223372036854776000, 0, 1]
matrix_power min: [1, 0, 0, 1]
trace (min + 1): [0]
trap: assertion failed at ./Main.tz:8:59
```

（トラップの後に続く `E2005` の診断は省きました。）最後の 2 行を `Tensor.diagonal (min + 1) (ref v)` と `Tensor.diagonal min (ref v)` にすると、`[]` の後に `trap: allocation size overflow` で終わります。

- 期待する結果と根拠: `matrix_power min` は、`min + 1` 乗と同じ値（`f64` で区別できない）、`trace min` は `[0]`、`Tensor.diagonal min` は `[]` になるはずです。
  - `matrix_power` の説明（`std/Linalg.tz` の 2471 行）: 「Integer matrix power `A^power` (positive, zero, or negative) via binary exponentiation.」
  - `docs/language/05-control-and-expressions.md` の「Linalg」: 「数学的・形状的な失敗はトラップではなく `Result<_, Linalg.Error>`（…）で返します。」
  - `Tensor.diagonal` の説明（`std/tensor/01-types-and-views.part` の 1313 行）: 「Traps unless `rank view == 2`.」対角の番号によるトラップは書いてありません。
- 原因: `i64` の最小値は、符号を反転しても最小値のままです。
  - `matrix_power` の 2502 行: `0 - power` が負のままなので、2505 行のループが 1 回も回らず、単位行列を返します。
  - `diagonal_view` の 1136 行と `Tensor.diagonal` の 1323 行: `-offset` が負のままなので、`r_start < rows` が真になり、`rows - r_start` も負になります。対角の長さが負のビューを作って、トラップします。

### B. 無限大か、それに近い要素で、途中の計算が NaN か無限大になる

```text
def main :: unit -> i32 = \() ->
    let inf = 1.0 / 0.0
    let x = Tensor.of_array [2] [inf, 1.0]
    for (name, ord) in [("L2", Linalg.VectorNorm.L2), ("P 2", Linalg.VectorNorm.P 2.0)] do
        do! IO.puts $"vector_norm {name}: {Tensor.to_array (Result.get (Linalg.vector_norm ord Maybe.None false (Tensor.view (ref x))))}"
    let a = Tensor.of_array [2, 2] [1.0, inf, 2.0, 3.0]
    let va = Tensor.view (ref a)
    do! IO.puts $"matrix_power 1 a: {Tensor.to_array (Result.get (Linalg.matrix_power 1 (ref va)))}"
    do! IO.puts $"matrix_power 2 a: {Tensor.to_array (Result.get (Linalg.matrix_power 2 (ref va)))}"
    do! IO.puts $"matmul a a: {Tensor.to_array (Result.get (Linalg.matmul (ref va) (ref va)))}"
    // 固有値は 1.3e308 と 1.7e308
    let s = Tensor.of_array [2, 2] [1.5e308, 2e307, 2e307, 1.5e308]
    do! IO.puts $"eigvalsh: {Tensor.to_array (Result.get (Linalg.eigvalsh (Tensor.view (ref s))))}"
    // 固有値は 1.5e307 と 1.75e308
    let h = Tensor.of_array [2, 2] [Complex.of 9.5e307 0.0, Complex.of 0.0 8e307, Complex.of 0.0 (- 8e307), Complex.of 9.5e307 0.0]
    do! IO.puts $"eigvalsh_complex: {Tensor.to_array (Result.get (Linalg.eigvalsh_complex (Tensor.view (ref h))))}"
    // 固有値は -7.5e307, 1.5e308, 1.5e308
    let c = 7.5e307
    let g = Tensor.of_array [3, 3] [c, c, c, c, c, -c, c, -c, c]
    match Linalg.eigvalsh (Tensor.view (ref g)) with
    | Result.Ok w -> do! IO.puts $"eigvalsh 3x3: {Tensor.to_array w}"
    | Result.Error e -> do! IO.puts $"eigvalsh 3x3: {e}"
    0
```

```text
$ tsuzuri run Main.tz
vector_norm L2: [inf]
vector_norm P 2: [nan]
matrix_power 1 a: [1, inf, 2, nan]
matrix_power 2 a: [inf, nan, nan, nan]
matmul a a: [inf, inf, 8, inf]
eigvalsh: [inf, inf]
eigvalsh_complex: [9.5e+307, 9.5e+307]
eigvalsh 3x3: iterative decomposition did not converge
```

- 期待する結果と根拠: `P 2` は `L2` と同じ `[inf]`、`a` の 1 乗は `a` 自身、2 乗は `matmul a a` と同じになるはずです。`eigvalsh` の結果は、どれも `f64` で表せる値（プログラムのコメント）になるはずです。`eigh` の説明（3289 行）は「Real symmetric eigenvalue decomposition `A = V * diag(w) * V^T`」で、要素の大きさの制限は書いてありません。
- 原因:
  - `slice_vec_norm` の 2553 行: `P p` の分岐だけ、最大の絶対値が無限大の場合を調べず、2557 行で `inf / inf` を計算します。`L2` の分岐（2529 行）は調べています。
  - `matrix_power` の 2503・2507 行: 単位行列から始めて `I * a` を計算するので、`0 * inf` が NaN になります。
  - `eigh_2d_core` の 3240 行の `src[i][j] + src[j][i]` と、3251 行と `tql2_tridiag` の 3167 行の足し算が、最大値を超えます。`eigh_complex_2d_core` の 3372 行と 3387 行も同じです。`f32` では `[[2e38, 1e37], [1e37, 2e38]]` で `[inf, inf]` になります。

### C. ごく小さい要素だけの列で、`qr` と `eigh` が誤った値か `DidNotConverge` を返す

```text
def main :: unit -> i32 = \() ->
    // 頂点が 7 個、辺が 0-6 と 5-6 のグラフの隣接行列。固有値は -√2、0（5 個）、√2
    let g = Tensor.init [7, 7] (\i -> if i == 6 || i == 42 || i == 41 || i == 47 then 1.0f else 0.0f)
    match Linalg.eigvalsh (Tensor.view (ref g)) with
    | Result.Ok w -> do! IO.puts $"graph: {Tensor.to_array w}"
    | Result.Error e -> do! IO.puts $"graph: {e}"
    let t = 5e-324
    let a = Tensor.of_array [2, 2] [t, 1.0, t, 2.0]
    match Linalg.qr Linalg.QrMode.Reduced (Tensor.view (ref a)) with
    | Result.Ok (q, _) -> do! IO.puts $"qr: Q = {Tensor.to_array q}"
    | Result.Error e -> do! IO.puts $"qr: {e}"
    // 固有値は 0.2798, 1, 10.7202
    let b = Tensor.of_array [3, 3] [1.0, t, t, t, 4.0, 5.0, t, 5.0, 7.0]
    do! IO.puts $"eigvalsh: {Tensor.to_array (Result.get (Linalg.eigvalsh (Tensor.view (ref b))))}"
    let c = Tensor.map (\x -> Complex.of x 0.0) (Tensor.view (ref b))
    do! IO.puts $"eigvalsh_complex: {Tensor.to_array (Result.get (Linalg.eigvalsh_complex (Tensor.view (ref c))))}"
    0
```

```text
$ tsuzuri run Main.tz
graph: iterative decomposition did not converge
qr: Q = [-1, -1, -1, 0.5]
eigvalsh: [0.31490411975345745, 1, 21.435095880246543]
eigvalsh_complex: [0.31490411975345745, 1, 21.435095880246543]
```

- 期待する結果と根拠: `graph` と `eigvalsh` は、プログラムのコメントの固有値になるはずです。`qr` の `Q` の列は、長さが 1 で直交するはずです。`qr` の説明（2064 行）は「Householder QR decomposition `A = Q * R`」、`eigh` の説明は B で引用したとおりです。
- 原因 1（`graph`）: `tql2_tridiag` の 3168 行は、副対角の要素 `e[m]` を「対角の 2 つの要素の絶対値の和の `eps` 倍」以下のときに 0 とみなします。隣接行列のように対角が 0 だと、この値も 0 になるので、丸め誤差だけの `e[m]` が残ります。この例では、対角がすべて 0、副対角が `1`、`1`、`6e-8`、`7e-15`、`4e-22`、`5e-29` で、反復は符号を変えるだけです。
- 原因 2（ほかの 3 行）: 列の長さが最小の正の数に近いと、`v / |v|` の長さが 1 にならず、`I - 2 v v^T` が直交行列でなくなります。GD41 の D と同じ誤りです。`qr_2d_core` の 2015〜2028 行、`eigh_2d_core` の 3244〜3255 行、`eigh_complex_2d_core` の 3376〜3392 行、`tql2_tridiag` の回転（3197・3198 行）にあります。`f32` では、丸め誤差だけの列でも起きます。要素が -18〜18 の整数で階数が 2 以下の 24 次の行列 600 個のうち 10 個で、`qr` の `Q` の列が直交しませんでした（内積か、長さの 2 乗と 1 の差が `1e-4` を超える）。

2 つの頂点を確率 `1/n` で結んだグラフの隣接行列での `eigh` の結果です。誤りは、`|A v - w v|` か `|V^T V - I|` が `1e-4` を超えるものです。

| 頂点の数 `n` | 個数 | `f32` の `DidNotConverge` | `f32` の誤り |
| --- | --- | --- | --- |
| 7 | 10,000 | 30 | 0 |
| 10 | 10,000 | 198 | 7 |
| 14 | 1,500 | 63 | 2 |
| 20 | 1,500 | 78 | 5 |
| 30 | 1,500 | 45（`f64` は 1） | 4 |

## 進め方

1. A の対角: `diagonal_view` の 1136 行を `let r_start = if offset <= -rows then rows elif offset < 0 then -offset else 0` にします。`Tensor.diagonal` の 1323 行も、同じ形で `k` を調べます。`std/tensor/01-types-and-views.part` を直した後で、`node scripts/gen-tensor-operators.mjs` を実行して `std/Tensor.tz` を作り直します。
2. `matrix_power`（A と B）: 2502 行を `let mut exp_left = Int.unsigned_abs power` にし、ループの定数を `0i64u`・`1i64u`・`2i64u` にします。最初に立っているビットでは、`I * base` を計算せずに `acc = Tensor.clone (ref base)` とします。`-0.0` の要素は、今は 1 乗で `0` になりますが、修正の後は `-0` のまま残ります。
3. `slice_vec_norm`: 2553 行の条件に `|| Math.is_infinite scale` を足します。
4. `eigh`: `eigh_2d_core` と `eigh_complex_2d_core` の初めで、最大の要素の指数 `k` を `Math.frexp` で求め、全要素を `Math.ldexp x (0 - k)` で `1` 以下にしてから計算し、固有値だけを `Math.ldexp w k` で戻します。最大の要素が 0・NaN・無限大なら `k` は 0 にします。割り算ではなく 2 のべきを使うので、普通の行列の結果は 1 ビットも変わりません（要素が整数の 3 次の 15,625 個と 7 次の 2,000 個で確かめました）。乱数の 4 次 40,000 個、10 次 6,000 個、60 次 60 個の `eigh` の CPU 時間は、4 と 5 を合わせて 0.17〜0.18 秒から 0.18〜0.19 秒になりました（`-O3`）。
5. C: 列が小さすぎるときだけ、2 のべき倍してから `v` を作ります。倍率は GD41 の「進め方」4 の関数 `lift` で求めます（先にマージする方で足します）。普通の大きさの列では倍率が 1 なので、結果は 1 ビットも変わりません。
   - `qr_2d_core` の 2018 行と `eigh_2d_core` の 3247 行の `if … > zero then` の中の先頭で `let up = lift eps norm_x`（`eigh_2d_core` では `sigma`）を求め、`up > one` なら、`up` 倍した列の長さを計算し直します。`x0` と `v` は、行列から読む値に `up` を掛けて作ります。`eps` は、ループの前に `machine_eps ()` で求めます。
   - `eigh_complex_2d_core` の 3379 行も同じです。複素数の要素の実部と虚部に `up` を掛けます。
   - `eigh_2d_core` の 3271・3272 行と `eigh_complex_2d_core` の 3420・3421 行は、`alpha` を行列に書き戻すので、`up` で割ります。
   - `tql2_tridiag` の 3197・3198 行を次の行に置き換えます。

```text
                                let up = lift eps r
                                let size = if up > one then Math.hypot (f * up) (g * up) else r
                                s = f * up / size
                                c = g * up / size
```

   - `tql2_tridiag` の 3168 行の条件に `|| (iter >= 10 && Math.abs e[m] <= eps * eps)` を足します。4 で最大の要素を 1 以下にしてあるので、`eps * eps` 以下の要素を消しても、固有値は丸め誤差より小さくしか動きません。4 を当てずにこの条件だけを足すと、小さい行列の正しい要素を消します。3197・3198 行を直さずにこの条件だけを足すと、`n = 10` のグラフ 10,000 個で、`DidNotConverge` は 0 個になりますが、誤りは 7 個から 16 個に増えました。

   4 と 5 を当てると、表のグラフの `DidNotConverge` と誤りは、`f32` でも `f64` でも 0 個になりました。
6. `tests/linalg.rs` に、A〜C のプログラムの値と、`f32` の `[[2e38, 1e37], [1e37, 2e38]]` と、`f32` のグラフ（`n = 10`、確率 `1/n`、10,000 個）の `eigh` を足します。`tests/tensor_ops.rs` に `Tensor.diagonal` の最小値を足します。

## 受け入れ条件

- [ ] A のプログラムが、`matrix_power min: [1, -9223372036854776000, 0, 1]` と `trace min: [0]` を表示し、終了コード 0 で終わる（native の `-O0`・`-O3`、`--backend fast`）。`Tensor.diagonal min` は `[]` を返す。
- [ ] B のプログラムが、`vector_norm P 2: [inf]`、`matrix_power 1 a: [1, inf, 2, 3]`、`matrix_power 2 a: [inf, inf, 8, inf]` を表示する。`eigvalsh` の 3 行は、コメントの固有値と相対誤差 `1e-14` 以内で一致する。
- [ ] `f32` の `eigvalsh [[2e38, 1e37], [1e37, 2e38]]` が `1.9e38` と `2.1e38` を、相対誤差 `1e-6` 以内で返す。
- [ ] C のプログラムの `graph` が、`-1.4142135` と `1.4142135` を誤差 `1e-6` 以内で、残りの 5 つを絶対値 `1e-6` 以下で返す。`qr` の `Q` は、2 つの列の長さが 1 で、内積が 0 になる（どちらも誤差 `1e-14` 以内）。`eigvalsh` と `eigvalsh_complex` は、`0.2798467455447242`、`1`、`10.720153254455276` を相対誤差 `1e-14` 以内で返す。
- [ ] C の表のように作ったグラフの隣接行列で、`f32` と `f64` の `eigh` が `DidNotConverge` を返さず、`|A v - w v|` と `|V^T V - I|` が `f32` で `1e-4` 以下、`f64` で `1e-11` 以下になる。
- [ ] 要素が普通の大きさの行列で、`eigh` と `eigh_complex` の結果のビットが、修正の前後で変わらない。無限大か NaN を含む行列は、今と同じ結果になる。
- [ ] `cargo nextest run --locked --test suite_numeric linalg:: polynomial:: tensor_ops::` と `node scripts/gen-tensor-operators.mjs --check` が通る。

## 対象外

- `Linalg.eig` の、とても大きい要素と小さい要素の誤り（GD40）と、ごく小さい要素の列の誤り（GD41 の D）。どちらも `std/Linalg.tz` を変えるので、1 つずつマージする。
- `Tensor` のほかの関数の、極端な引数の誤り（GB69）。
- `Tensor.diag`・`diag_flat` に最小値を渡したときのトラップ。結果の行列が大きすぎるので、正しいトラップである。
