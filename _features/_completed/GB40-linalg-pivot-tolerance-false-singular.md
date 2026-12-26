# GB40: 行ごとに大きさが違う正則行列で、`Linalg.det` が 0、`Linalg.slogdet` が `-inf` を返し、`Linalg.solve`・`Linalg.inv` が `SingularMatrix` を返す

| 項目 | 内容 |
| --- | --- |
| ID | GB40 |
| 分類 | 不具合（数値の誤り。特異行列の判定が、行と列の単位で変わる） |
| 優先度 | P1（単位の違う量を並べた行列や、平行移動を含む `f32` の座標変換で、エラーを出さずに行列式が 0 になる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 関連 | NC08 |
| 親 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜3 の修正は、`std/Linalg.tz` の複製に当てて試した。複製には、GB41・GB42・GB43 の修正も同時に当て、native と wasm32 の `-O0`・`-O3`、`--backend fast` で直ることを確かめた。`tests/linalg.rs` の native のテスト 4 つと `tests/polynomial.rs` のテスト 4 つのプログラムが、この複製で通った。リポジトリのテスト全体は実行していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。`det` と `slogdet` は LU 分解のピボットをそのまま掛け、結果が 0（`-inf`）になるのはピボットがちょうど 0 のときだけにする。`max_abs_slice` の走査がなくなり、`lu_solve` は速くなる |
| 影響 | `Linalg` の `det`、`slogdet`、`solve`、`inv`、`lu_solve`、`solve_triangular`、`cholesky_solve`、負の指数の `matrix_power`、`Spectral` 以外の `cond`。`f32` と `f64`。native と wasm32 の `-O0`・`-O3`、`--backend fast` で同じ結果になる |
| 主な影響ファイル | `std/Linalg.tz`（`det`、`slogdet`、`solve_tri_2d_core`、`lu_solve`）, `tests/linalg.rs`, `docs/language/05-control-and-expressions.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def show :: own Result<Tensor<f64>, Linalg.Error> -> string = \r ->
    match r with
    | Result.Ok t -> $"{Tensor.as_array (ref t)}"
    | Result.Error e -> $"error: {e}"

def main :: unit -> i32 = \() ->
    // 圧力の分散（1e10 Pa^2）と長さの分散（1e-8 m^2）を並べた共分散行列。行列式は 100
    let a = Tensor.of_array [2, 2] [1e10, 0.0, 0.0, 1e-8]
    let b = Tensor.of_array [2] [1.0, 1.0]
    do! IO.puts $"det    {show (Linalg.det (Tensor.view (ref a)))}"
    do! IO.puts $"inv    {show (Linalg.inv (Tensor.view (ref a)))}"
    do! IO.puts $"solve  {show (Linalg.solve (Tensor.view (ref a)) (Tensor.view (ref b)))}"
    match Linalg.slogdet (Tensor.view (ref a)) with
    | Result.Ok (sign, log) -> do! IO.puts $"slogdet {Tensor.as_array (ref sign)} {Tensor.as_array (ref log)}"
    | Result.Error e -> do! IO.puts $"slogdet error: {e}"
    // 0.01 倍して (30000, 20000) だけ動かす、平面の座標変換。行列式は 0.0001
    let map = Tensor.of_array [3, 3] [0.01f, 0.0f, 30000.0f, 0.0f, 0.01f, 20000.0f, 0.0f, 0.0f, 1.0f]
    match Linalg.det (Tensor.view (ref map)) with
    | Result.Ok d -> do! IO.puts $"f32 det {Tensor.as_array (ref d)}"
    | Result.Error e -> do! IO.puts $"f32 det error: {e}"
    // 下三角だけを使う。1e20 は上三角にあるので、解に関係しない
    let low = Tensor.of_array [2, 2] [1.0, 1e20, 1.0, 1.0]
    do! IO.puts $"lower  {show (Linalg.solve_triangular Linalg.Triangle.Lower false (Tensor.view (ref low)) (Tensor.view (ref b)))}"
    0
```

- 実際の結果（既定、`-O0`、`-O3`、`--backend fast` で同じ）と、期待する結果:

| 行 | 実際の出力 | 期待する出力 |
| --- | --- | --- |
| `det` | `[0]` | `[100]` |
| `inv` | `error: singular matrix` | `[1e-10, 0, 0, 1e+8]` |
| `solve` | `error: singular matrix` | `[1e-10, 1e+8]` |
| `slogdet` | `[0] [-inf]` | `[1] [4.60517018598809]` |
| `f32 det` | `[0]` | `[0.0001]` |
| `lower` | `error: singular matrix` | `[1, 0]` |

- 期待する結果の根拠: `a` は対角行列、`map` は上三角行列なので、行列式は対角の積です。`lower` の解は、`x = 1` と `x + y = 1` から決まります。LAPACK（macOS の Accelerate）の `dgetrf` と `dgesv` も、行列式 100 と 0.0001、解 `[1e-10, 1e8]` を返します。
  - `std/Linalg.tz` の `///`: 「Determinant of square `[..., n, n]` matrices (`np.linalg.det`; 0-D tensor for 2-D inputs).」（2426 行）、「returning `SingularMatrix` when `A` is singular」（2326 行）
  - `tsuzuri-docs` の「Linalg」（`tsuzuri-docs/docs/stdlib/numeric/linalg.md`）: 「正方行列の行列式 $\det A$」、`slogdet` は「アンダーフロー/オーバーフロー耐性あり」、`solve` は「特異行列は `SingularMatrix`」
  - 相対的なしきい値は、`matrix_rank` と `pinv` の説明にはありますが、上の関数の説明にはどこにもありません。

- 原因（行番号は HEAD `53d32133` の `std/Linalg.tz` のもの）: ピボットか対角の要素の絶対値が `eps * n * max|A|` 以下のとき、0 とみなします。`max|A|` は、渡された行列全体の絶対値の最大なので、この判定は行と列の単位で変わります。
  1. `det`: 2455・2456 行でしきい値を計算し、2461 行で積を 0 にします。
  2. `slogdet`: 2406・2407 行と 2416 行。符号を 0、対数を `-inf` にします。
  3. `solve_tri_2d_core`: 2114・2115 行と、2123 行（下三角）・2138 行（上三角）。`solve_triangular` と `cholesky_solve` は渡された三角行列に、`solve`、`inv`、`lu_solve` は LU 分解の `L` と `U` に使います。2114 行の最大値は、読まない側の三角と、`unit_diagonal` が真のときの対角も含みます。

  しきい値は、`f64` の 2 次の行列で最大の要素の 4.4e-16 倍、`f32` の 3 次の行列で 3.6e-7 倍です。上の座標変換の `0.01` は `30000` の 3.3e-7 倍なので、0 とみなされます。

- 同じ原因のほかの形（`a` は上の再現プログラムの共分散行列）:

| 呼び出し | 今の結果 | 正しい結果 |
| --- | --- | --- |
| `Linalg.matrix_power (-1)` に `a` | `SingularMatrix` | `[1e-10, 0, 0, 1e+8]` |
| `Linalg.cond Linalg.MatrixNorm.Frobenius` に `a` | `SingularMatrix`（`Spectral` は `[1e+18]`） | `[1e+18]` |
| `Linalg.cholesky_solve` に `L = diag(1e10, 1e-8)` と `[1, 1]` | `SingularMatrix` | `[1e-20, 1e+16]` |
| `Linalg.det` に `[[1e20, 1], [1, 1]]` | `[0]` | `[1e+20]` |
| `Linalg.solve` に `[[1e20, 1], [1, 1]]` と `[1, 1]` | `SingularMatrix` | `[0, 1]` |
| `Linalg.solve_triangular Linalg.Triangle.Lower true` に `[[1, NaN], [1, 1]]` と `[1, 1]`（NaN は読まない要素） | `SingularMatrix` | `[1, 0]` |

- 見つけ方: LU 分解と判定を、有理数の Lean 4 のモデルに写し、小さい行列を列挙して、行列式が 0 かどうかと比べました。要素が -4〜4 の 2 次の 6,561 個と、-1〜1 の 3 次の 19,683 個に誤りはありません。要素が 0、±1、±2^60 の 2 次の行列では、正則な 496 個のうち 272 個を特異と答えます。反例の核と、直した判定が単位によらないことの証明は、[GB40-appendix-model.md](GB40-appendix-model.md) にあります。

## 決定事項

- **D1**（既定案）: `det` と `slogdet` は、LU 分解のピボットをそのまま掛けます。結果が 0（`-inf`）になるのは、ピボットがちょうど 0 のときだけです。LAPACK の `dgetrf` の結果から計算する行列式と同じ規則です。
  - 変わる点: 今は 0 を返す特異行列の一部で、丸め誤差が残ります。`det [[1, 2, 3], [4, 5, 6], [7, 8, 9]]` は 0 から `6.661338147750939e-16` になります。要素が 0〜3 の 3 次の特異行列 49,246 個では、957 個が 0 でなくなり、絶対値は最大で 2.0e-15 です。
  - 代案: 「進め方」3 の `lost_pivot` を `det` と `slogdet` にも使い、真なら 0 と `-inf` を返します。上の 957 個は 0 のままですが、条件の悪い正則行列の `slogdet` が `-inf` のまま残ります。たとえば、14 次のヒルベルト行列の行列式の対数は -247.1 で、既定案は -245.9、代案は `-inf` を返します。対数尤度の計算では、`-inf` より近似値のほうが役に立つので、既定案を選びます。

## 進め方

1. `det` と `slogdet`: しきい値の計算（2448・2455・2456 行と、2398・2406・2407 行）を消します。`det` は常に `prod * d` とし、`slogdet` は `d == zero` のときだけ `(0, -inf)` にします。NaN の扱いは変えません。無限大を含む行列では、今の 0 の代わりに IEEE 754 の計算の結果を返します（`det [[inf, 0], [0, 1]]` は 0 から `inf` になります）。

2. `solve_tri_2d_core`: 2113〜2115 行のしきい値の計算を消し、2117・2123・2138 行の判定を、読む要素だけを見るように変えます。`SingularMatrix` になるのは、読む対角の要素がちょうど 0 のときと、読む要素（`tri` の側の三角。`unit_diag` が真なら対角を除く）に NaN があるときです。後者は今と同じ結果を残すための規則です。無限大を含む三角行列は、`unit_diag` が偽なら今は必ず `SingularMatrix` になりますが、直した後は、`unit_diag` が真のときと同じく IEEE 754 の計算の結果を返します。

3. `lu_solve`: 2285 行の前進代入の前に、次の関数が真なら `SingularMatrix` にします。`solve`、`inv`、`matrix_power`、`cond` は `lu_solve` を呼ぶので、ほかに変える場所はありません。

```text
// Whether some pivot `U[k, k]` is not larger than `4 * n * eps * (|L| * |U|)[k, k]`, a multiple of its own rounding error.
private def lost_pivot :: Elementary<'a> => own i64 -> ref ['a] -> ref ['a] -> bool = \n l u ->
    let tol = machine_eps () * ((4 * n) as 'a)
    let mut lost = false
    for k in 0i64 ..< n do
        let mut size = Math.abs u[k * n + k]
        for j in 0i64 ..< k do size = size + Math.abs l[k * n + j] * Math.abs u[j * n + k]
        if !(Math.abs u[k * n + k] > tol * size) then lost = true
    lost
```

   - `(|L| |U|)[k, k]` は、ピボットの計算で足し引きした項の絶対値の和です。行と列に正の数を掛けると、ピボットの行の順が変わらない限り、ピボットと同じ倍率で変わるので、判定は単位によりません（付録の `lost_scale`）。
   - 比較を `!(… > …)` と書くので、NaN と無限大を含む行列は、今と同じ `SingularMatrix` になります。
   - LAPACK の `dgesv` のように、ちょうど 0 のピボットだけを特異とする規則は使いません。丸め誤差だけが残ったピボットで割った値を、解として返すからです。`tests/linalg.rs` の `[[1, 2, 3], [4, 5, 6], [7, 8, 9]]` のテストも失敗します。
   - 係数を 4 にするのは、特異行列の見逃しを、全体で今より増やさないためです。判定を C に写したプログラムで、次の 2 種類の整数の行列を調べました。A は、要素が 0〜3 の 3 次の行列のすべて（特異 49,246 個、正則 212,898 個）です。B は、要素の絶対値が 1、3、9、50 以下の 2〜8 次の乱数の行列で、半分は 1 行をほかの 2 行の整数倍の和に置き換えました（特異 925,614 個、正則 1,293,308 個）。「単位を変えた」の列は、A の行に 2^33、1、2^-27 を、B の行に 2^-30〜2^29 の乱数を掛けた結果です。

   | `solve` の判定 | A: 特異なのに解を返す・正則なのに拒否する | A、単位を変えた | B: 特異なのに解を返す・正則なのに拒否する | B、単位を変えた |
   | --- | --- | --- | --- | --- |
   | 今（`eps * n * max\|A\|`） | 0・0 | 0・212,898 | 3,570・0 | 4・275,180 |
   | ちょうど 0 だけ | 957・0 | 407・0 | 174,686・0 | 154,289・0 |
   | `lost_pivot` で係数が 1 | 0・0 | 0・0 | 7,757・0 | 7,293・0 |
   | `lost_pivot`（係数は 4） | 0・0 | 0・0 | 2,151・0 | 1,864・0 |

   - 見逃しは、直した後も残ります。前のピボットの丸め誤差が、後のピボットで拡大されることがあるからです。要素が -1〜1 の 4〜8 次の行列だけを見ると、特異な 222,816 個のうちの見逃しは、今の 4 個から 220 個に増えます。
   - 速さは落ちません。`lu_solve` の CPU 時間は、`-O3` で、8 次の 400,000 回が 0.35 秒から 0.20 秒、600 次の 400 回が 1.60 秒から 0.41 秒、2,000 次の 40 回が 1.77 秒から 0.49 秒になりました。`lu_solve` 1 回で 2 度あった `max_abs_slice` の走査がなくなります。

4. 回帰テストを `tests/linalg.rs` に足します（`run_tz_test` を使う `pivot_scaling`）。再現プログラムの 6 つの値、「同じ原因のほかの形」の 6 行、手順 3 の A の行列（`solve` の結果が `Ok` かどうかを、整数で計算した行列式と比べる）を入れます。

5. 文書: `docs/language/05-control-and-expressions.md` の「Linalg」に、「`solve`・`inv`・`lu_solve` は、どれかのピボット `U[k, k]` の絶対値が `4 * n * eps * (|L| |U|)[k, k]` 以下のとき `SingularMatrix` を返す。`solve_triangular` と `cholesky_solve` は、対角の要素がちょうど 0 のときと、読む要素に NaN があるときに返す。`det` と `slogdet` はしきい値を使わない」を足し、`node scripts/gen-docs.mjs` を実行します。`std/Linalg.tz` の `///` と `tsuzuri-docs` の「Linalg」にも同じ規則を書きます。

## 受け入れ条件

- [x] 再現プログラムが、`tsuzuri run` の既定、`-O0`、`-O3`、`--backend fast` で、表の「期待する出力」を出力する。
- [x] 「同じ原因のほかの形」の 6 つの呼び出しが、「正しい結果」の値を返す（`1e-20` と `1e+16` は、相対誤差 1e-15 まで許す）。
- [x] 要素が 0〜3 の 3 次の行列 262,144 個のすべてで、行に `[1, 1, 1]` と `[2^33, 1, 2^-27]` を掛けたどちらでも、`Linalg.solve` が `Ok` を返すのは行列式が 0 でないときだけである。正則な行列の `Linalg.det` の相対誤差が 1e-12 以下である。
- [x] `[[1, 2, 3], [4, 5, 6], [7, 8, 9]]` の `solve` と `inv` が、今と同じ `SingularMatrix` を返す。`det` の絶対値は 1e-14 以下である（D1 の既定案）。
- [x] `[[1, NaN], [0, 1]]` の `solve` が `SingularMatrix` を、`det` が NaN を返す（どちらも今と同じ）。
- [x] `cargo nextest run --locked --test suite_numeric linalg::` が通る。

## 対象外

- 部分ピボット選択が、行の大きさの違いのために悪いピボットを選ぶ形。`[[1, 1e20, 1e20], [1, 1, 0], [1, 0, 1]]` の行列式は約 `-2e20` だが、1 列目がどの行も 1 なので 1 行目がピボットになり、2・3 行目の情報が丸めで消えて、3 番目のピボットがちょうど 0 になる。今も直した後も、`det` は 0、`solve` は `SingularMatrix` を返す。LAPACK の `dgetrf` と `dgesv` も同じ結果になる。直すには、分解の前に行と列の大きさをそろえる処理が要る。
- `det` の積の途中のオーバーフロー。`diag(1e200, 1e200, 1e-200, 1e-200)` の行列式は 1 だが、今は 0 で、直した後は `inf` になる。`slogdet` は、直した後に正しい `(1, 0)` を返す。
- `matrix_rank`、`pinv`、`lstsq` のしきい値。最大の特異値に比例することが説明に書いてあり、変えない。
- `cholesky` の対称性の判定（1904 行）。同じ形のしきい値だが、正則な行列を拒否する原因にはならない。

## 実装と検証（2026-12-26）

- 実装した内容（「進め方」1〜5、D-75 承認の D1）:
  - `std/Linalg.tz`: `det` と `slogdet` の `max_abs_slice` としきい値判定を削除し、`det` はピボット積をそのまま返し、`slogdet` は `d == zero` のときだけ `(0, -inf)` を返すようにした。
  - `std/Linalg.tz`: `solve_tri_2d_core` の `max_abs_slice` としきい値判定を削除し、読む対角がちょうど 0 のとき（`unit_diag` が偽の場合のみ）と読む三角の要素（`unit_diag` が真なら対角を除く）に NaN があるときだけ `SingularMatrix` を返すようにした。
  - `std/Linalg.tz`: `lost_pivot` を追加し、`lu_solve` の前進代入の前に `!(Math.abs u[k * n + k] > 4 * n * eps * (|L| * |U|)[k, k])` が真なら `SingularMatrix` を返すようにした。
  - `std/Linalg.tz` の `///`（`solve_triangular`・`lu_solve`・`solve`・`slogdet`・`det`）と `docs/language/05-control-and-expressions.md` の「Linalg」を更新した（`docs/language.md` の再生成は train 統合時に実施）。
  - `tests/linalg.rs` に `pivot_scaling` を追加した。
- 実行したコマンドと結果:
  - `cargo fmt --all -- --check`: 成功
  - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_numeric linalg --no-fail-fast`: 7 passed, 0 failed（3.990s。`pivot_scaling` および `wasm_o0_and_o3_linalg_einsum_solve_svd_and_eig_match_native` を含む）
  - 再現プログラム（`target/debug/tsuzuri run` 既定・`-O0`・`-O3`・`--backend fast`）: 4 通りすべて期待出力（`[100]`, `[1e-10, 0, 0, 1e+8]`, `[1e-10, 1e+8]`, `[1] [4.60517018598809]`, `[0.0001]`, `[1, 0]`）と一致
- チケットから外れた判断: なし（`docs/language.md` と `scripts/gen-docs.mjs` はバッチ統合時の担当のため本コミットでは未更新）。
- 更新した文書: `docs/language/05-control-and-expressions.md`（`tsuzuri-docs` の `docs/stdlib/numeric/linalg.md` は別リポジトリで要同期）。
- 変更ファイル: `std/Linalg.tz`, `tests/linalg.rs`, `docs/language/05-control-and-expressions.md`, `_features/_completed/GB40-linalg-pivot-tolerance-false-singular.md`, `_features/_completed/GB40-appendix-model.md`。
