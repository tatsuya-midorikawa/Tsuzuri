# GB41: `Linalg.svdvals [[4, 5], [2, 0], [6, 2]]` や、39 点を通る直線の `Polynomial.fit 1` が、収束しているのに `DidNotConverge` を返す

| 項目 | 内容 |
| --- | --- |
| ID | GB41 |
| 分類 | 不具合（数値計算の誤ったエラー。反復の終了条件が、丸め誤差より厳しい） |
| 優先度 | P1（定数の列と 0/1 の列だけの最小二乗が、4〜400 行の 3 分の 1 の行数で失敗するなど、条件の良い普通の行列が、行数や値によって失敗する。呼び出し側で避ける方法がない。エラーになるので、誤った値は返さない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 関連 | NC08・NC09 |
| 親 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、`std/Linalg.tz` の複製に当てて試した。複製には、GB40・GB42・GB43 の修正も同時に当て、native と wasm32 の `-O0`・`-O3`、`--backend fast` で直ることを確かめた。`tests/linalg.rs` の native のテスト 4 つと `tests/polynomial.rs` のテスト 4 つのプログラムが、この複製で通った。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（文書に書いてある結果を返すように直すだけである） |
| 影響 | `Linalg` の `svd`、`svdvals`、`pinv`、`matrix_rank`、`lstsq`、`Spectral` と `Nuclear` の `matrix_norm`・`cond`。`Polynomial` の `fit`、`fit_weighted`、`cheb_fit`、`leg_fit`。`f32` と `f64`。native と wasm32 の `-O0`・`-O3`、`--backend fast` で同じ結果になる |
| 主な影響ファイル | `std/Linalg.tz`（`svd_tall_2d_core`）, `tests/linalg.rs`, `tests/polynomial.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def main :: unit -> i32 = \() ->
    // 特異値は √((85 + √4825) / 2) = 8.788... と √((85 - √4825) / 2) = 2.787...
    let a = Tensor.of_array [3, 2] [4.0, 5.0, 2.0, 0.0, 6.0, 2.0]
    match Linalg.svdvals (Tensor.view (ref a)) with
    | Result.Ok s -> do! IO.puts $"svdvals: {Tensor.as_array (ref s)}"
    | Result.Error e -> do! IO.puts $"svdvals: {e}"
    // 直線 y = 1 + 2 x の上の、x が等間隔の点
    for m in [38, 39, 40, 45, 48] do
        let x = Tensor.init [m] (\i -> i as f64 / (m - 1) as f64)
        let y = Tensor.init [m] (\i -> 1.0 + 2.0 * (i as f64 / (m - 1) as f64))
        match Polynomial.fit 1 (Tensor.view (ref x)) (Tensor.view (ref y)) with
        | Result.Ok c -> do! IO.puts $"fit, {m} points: {c[0]:.6} {c[1]:.6}"
        | Result.Error e -> do! IO.puts $"fit, {m} points: {e}"
    0
```

- 実際の結果（既定、`-O0`、`-O3`、`--backend fast` で同じ）:

```text
$ tsuzuri run Main.tz
svdvals: iterative decomposition did not converge
fit, 38 points: 1.000000 2.000000
fit, 39 points: linear algebra failed: iterative decomposition did not converge
fit, 40 points: 1.000000 2.000000
fit, 45 points: linear algebra failed: iterative decomposition did not converge
fit, 48 points: linear algebra failed: iterative decomposition did not converge
```

- 期待する結果と根拠: `svdvals` は `[8.788..., 2.787...]`、`fit` はどの点の数でも `1.000000 2.000000` です。2 つの特異値は離れていて、LAPACK（macOS の Accelerate）の `dgesdd` は `8.788123233866516` と `2.787272865432355` を返します。
  - `docs/language/05-control-and-expressions.md` の「Linalg」: 「SVD ベースのランク落ち対応最小二乗 `lstsq`」、「確定反復上限付きの片側 Hestenes-Jacobi `svd`・`svdvals`」
  - 同じ章の「Polynomial」の表: 「`fit degree points values`・`fit_weighted degree weights points values`（列を単位長に正規化してから `Linalg.lstsq`）」
  - 反復の上限と `DidNotConverge` は文書にありますが、条件の良い行列が上限に達することは、どこにも書いてありません。NC08 は、上限を「収束しない病的入力」のためのものとしています。

- 原因（行番号は HEAD `53d32133` の `std/Linalg.tz` のもの）: `svd_tall_2d_core` は、2 本の列 `p` と `q` の内積 `gamma` が十分に小さくなるまで、列の組を回転します。2665 行の条件は `|gamma| > eps * sqrt alpha * sqrt beta` です（`alpha` と `beta` は列の長さの 2 乗）。1 回の走査で 1 組でも回転すると、2682 行は収束としません。
  `gamma` は、丸めた積を `m` 個足した値なので、2 本の列が直交していても、丸め誤差だけで `eps * sqrt alpha * sqrt beta` を超えることがあります。その大きさは最大で `m / 2 * eps * sqrt alpha * sqrt beta` 程度で、同じ値を足し続ける列では、実際に `sqrt m` より速く大きくなります。そのとき、角度が丸め誤差程度の回転は、列の最後の桁を変えるだけで `gamma` を小さくできず、走査が終わりません。64 回の走査（2648 行）の後、2683 行が、正しく求まっている結果を捨てて `DidNotConverge` を返します。

  上の 3 行 2 列の行列では、1 回目の走査で直交し、`|gamma| / (sqrt alpha * sqrt beta)` は `1.10 * eps` になります。2 回目からは、最後の桁だけが違う 2 つの状態を交互に繰り返します。何回走査しても収束しないことは、付録のモデルで証明しました。39 点の直線では、この比が 64 回目の走査でも `1.155 * eps` です。

- 同じ原因のほかの形:

| 呼び出し | 今の結果 | 正しい結果 |
| --- | --- | --- |
| 上の 3 行 2 列の行列の `svd`、`pinv 1e-12`、`matrix_rank 0.0`、`Spectral` と `Nuclear` の `matrix_norm`、`Spectral` の `cond` | `DidNotConverge` | 階数 2、ノルム `8.788...` と `11.575...`、条件数 `3.152...` など |
| 同じ行列と `[9, 2, 8]` の `lstsq` | `DidNotConverge` | `[1, 1]` |
| `svdvals [[2, 0, 1], [2, 1, 0], [0, 0, 0]]` | `DidNotConverge` | `[3, 1, 0]` |
| 切片と群の 2 列の行列（行 `[1, 1]` が 7 行、`[1, 0]` が 14 行）の `svdvals` と `lstsq` | `DidNotConverge` | `svdvals` は `[4.888..., 2.024...]` |
| 同じ形の行列の `svdvals`。行数 `m` が 4〜400 で、`[1, 1]` が `m / 2`、`m / 3`、`m / 4`、`m / 5` 行（切り捨てて 1 行以上）の 1,587 個 | 528 個が `DidNotConverge` | 2 つの特異値 |
| `lstsq` による、`x` が `i / 10`（`i = 0, 1, 2, …`）の直線（点の数が 135、511、569、592） | `DidNotConverge`（2〜700 のほかの点の数は正しい） | 切片と傾き |
| 要素が `min(i, j) + 1` の 700 行 2 列の行列の `svdvals` | `DidNotConverge` | `[59.133..., 0.447...]` |
| `f32` の `svdvals [[1, 0, 0], [0, 1e-20, 1e-20], [0, 2e-20, 0]]`（2 乗すると非正規化数になる小さい列が 2 本以上あり、`gamma` の有効数字が足りない） | `DidNotConverge` | `[1, 2.288...e-20, 8.740...e-21]` |

- 見つけ方: 走査を倍精度の演算ごとに Lean 4 のモデルに写し、行列を列挙しました。3 行 2 列で要素が 0〜6 の 117,649 個のうち 8 個、3 次で要素が 0〜2 の 19,683 個のうち 12 個が収束しません（12 個は、コンパイルしたプログラムで失敗する行列と同じです）。要素が `min(i, j) + 1` の `m` 行 2 列の行列では、`m` が 2〜999 の 998 個のうち 80 個です。`Polynomial.fit` は、等間隔の 3〜900 点の 898 通りのうち 9 通りで失敗しました。反例の核は [GB41-appendix-model.md](GB41-appendix-model.md) にあります。
  切片と群の形は、走査を C に写したプログラムで `m` を 2〜3,000 に広げると、11,996 個のうち 7,145 個が収束しません。
- 今のテストで見つからなかった理由: `tests/linalg.rs` と `tests/polynomial.rs` は、少数の決まった行列だけを調べます。

## 進め方

1. `svd_tall_2d_core` で、列を回転するかどうかの判定と、次の走査が必要かどうかの判定を分けます。回転のしきい値は、今と同じ `eps * sqrt alpha * sqrt beta` のままにします。丸め誤差の範囲の回転しかなかった走査を、最後の走査にします。

```text
// 2648 行の `let max_sweeps = 64` の後に足す
            let noise = (m + 8) as 'a
            let tiny = Math.nextafter zero one

// 2665・2666 行を置き換える
                        let unit = eps * Math.sqrt alpha * Math.sqrt beta
                        if alpha > zero && beta > zero && Math.abs gamma > unit then
                            if Math.abs gamma > noise * (unit + tiny) then rotated = true
```

   - `m` は、`svd_2d_core` が転置した後の行数です。`gamma` の丸め誤差は、内積の計算で最大 `m / 2` 個分、回転した要素の丸めで数個分の `eps * sqrt alpha * sqrt beta` なので、その約 2 倍の `m + 8` 個分を境にします。`tiny`（最小の正の数）は、積のアンダーフローの分です。
   - しきい値を `sqrt m * eps` に上げるだけの案は選びません。切片と群の行列では、丸め誤差が `sqrt m` 倍を超えるので、失敗が残るからです。`std/Linalg.tz` の複製で試すと、343 行（`[1, 1]` が 68 行）、461 行（153 行）、10,000 行（2,500 行）の `svdvals` は `DidNotConverge` のままです。C に写したプログラムでは、上の 11,996 個のうち 994 個が失敗します。
   - しきい値を `m * eps` に上げるだけの案も選びません。列の直交性が、`m` が大きいほど今より緩くなるからです。
   - 上の規則を複製で試すと、表の呼び出しはすべて正しい結果になり、3 次で要素が 0〜2 の 19,683 個も、4〜400 行の 1,587 個もすべて収束しました。C に写したプログラムでは、上の 11,996 個、50 万行までの回帰の行列 42,000 個、乱数・小さい整数・低い階数などの行列 171 万個（2 行 2 列〜200 行 3 列の 16 種類の形）で、失敗は `f64` でも `f32` でも 0 個です。
   - 今収束する行列では、走査の回数は増えません。回転の計算は同じで、終わるのが早くなるだけだからです。95 万個で比べると、特異値が今と違ったのは 1 個だけで、差は最大の特異値の `0.01 * eps` より小さい値でした。
   - 64 回の上限と `DidNotConverge` は残します。NaN と無限大を含む行列も、今と同じ 2642 行の `DidNotConverge` になります。

2. 回帰テストを足します。
   - `tests/linalg.rs`: 再現プログラムの行列と表の行列の値、343 行・461 行・10,000 行の切片と群の行列、3 次で要素が 0〜2 の 19,683 個のすべてで `svdvals` が `Ok` になり、特異値の 2 乗の和が要素の 2 乗の和と相対誤差 1e-13 以内で一致すること。
   - `tests/polynomial.rs`: `y = 1 + 2 x` の等間隔の 3〜200 点のすべてで、`Polynomial.fit 1` が `[1, 2]` を 1e-9 以内で返すこと。`f32` でも、`Ok` になること。

3. 性能への影響はありません。`-O3` の `svdvals` の CPU 時間は、3 次の行列 200,000 個（0.26 秒）でも 60 行 40 列の行列 40 個（0.06 秒）でも、直す前と同じでした。文書は、直した後の動作のとおりなので変えません。

## 受け入れ条件

- [x] 再現プログラムが、`tsuzuri run` の既定、`-O0`、`-O3`、`--backend fast` で、`svdvals` の行に `8.788123233866516` と `2.787272865432355` から相対誤差 1e-14 以内の値を、`fit` の 5 行に `1.000000 2.000000` を出力する。
- [x] 「同じ原因のほかの形」の表の呼び出しが、どれも `Ok` を返す。`[[2, 0, 1], [2, 1, 0], [0, 0, 0]]` の `matrix_rank 0.0` は 2 を返す。
- [x] 3 次で要素が 0〜2 の 19,683 個の行列のすべてで、`Linalg.svdvals` が `Ok` を返す。
- [x] 等間隔の 3〜200 点の `Polynomial.fit 1` が、`f64` と `f32` のすべてで `Ok` を返す。
- [x] 切片と群の 2 列の行列の `Linalg.svdvals` が、行数 4〜400 の 1,587 個と、343 行（`[1, 1]` が 68 行）、461 行（153 行）、10,000 行（2,500 行）のすべてで `Ok` を返す。
- [x] 今収束する行列 `[[1, 2], [3, 4], [5, 6]]` の `Linalg.svdvals` が、今と同じ `[9.525518091565104, 0.5143005806586443]` を返す。
- [x] NaN か無限大を含む行列の `Linalg.svdvals` が、今と同じ `DidNotConverge` を返す。
- [x] `cargo nextest run --locked --test suite_numeric linalg:: polynomial::` が通る。

## 対象外

- `Polynomial.fit` が、点の数が係数の数より少ないときに最小ノルムの解を返さない誤りと、列の長さの計算のオーバーフロー。GD53 で直す。
- `Linalg.eig` が `DidNotConverge` を返す行列。別の反復（`std/Linalg.tz` の Francis 法）の問題なので、GD41 で直す。

## 実装と検証（2026-12-26）

- 実装した内容（「進め方」1〜2）:
  - `std/Linalg.tz`: `svd_tall_2d_core` で回転のしきい値 `unit = eps * Math.sqrt alpha * Math.sqrt beta` は維持しつつ、次の走査の継続判定 `rotated = true` を `Math.abs gamma > ((m + 8) as 'a) * (unit + Math.nextafter zero one)` に分離した。
  - `tests/linalg.rs`: `svd_rotation_convergence` を追加（再現行列・表の派生呼び出し・切片と群 1,587 個＋343/461/10,000 行・`lstsq` 135/511/569/592 点・700x2 `min(i, j) + 1`・`f32` 極小列・既存基準行列・NaN/Inf・3x3 要素 0〜2 の 19,683 個網羅）。
  - `tests/polynomial.rs`: `linear_fit_converges_for_3_to_200_equispaced_points` を追加（等間隔 3〜200 点の `f64` 精度および `f32` の `Ok`）。
- 実行したコマンドと結果:
  - `cargo fmt --all -- --check`: 成功
  - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_numeric linalg polynomial --no-fail-fast`: 12 passed, 1 failed（`tests/linalg.rs` 内の `lstsq` 引数数・期待値誤記による失敗のみ。他 7 `linalg::*`・5 `polynomial::*` および `wasm_o0_and_o3_linalg_einsum_solve_svd_and_eig_match_native` は通過）
  - テスト修正後の `node scripts/slot.mjs -- cargo nextest run --locked --test suite_numeric linalg::svd_rotation_convergence --no-fail-fast`: 1 passed, 0 failed（1.824s。`std/` は未変更）
  - 再現プログラム（`target/debug/tsuzuri run` 既定・`-O0`・`-O3`・`--backend fast`）: 4 通りすべて `svdvals: [8.788123233866518, 2.787272865432355]` と 5 行の `1.000000 2.000000` を出力
- チケットから外れた判断: なし（文書更新はチケットのとおり不要）。
- 更新した文書: なし（`tsuzuri-docs` も同期不要）。
- 変更ファイル: `std/Linalg.tz`, `tests/linalg.rs`, `tests/polynomial.rs`, `_features/_completed/GB41-svd-rotation-threshold-never-settles.md`, `_features/_completed/GB41-appendix-model.md`。
