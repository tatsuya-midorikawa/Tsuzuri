# G47: Tsuzuri-Reference に `Linalg` のページがなく、`tensor.md` が `Tensor` の公開関数 140 個を挙げていない

| 項目 | 内容 |
| --- | --- |
| ID | G47 |
| 優先度 | P2（利用者向けのリファレンスに、出荷済みの std の 185 関数の記述がない。`Linalg` はモジュールごとページがなく、`Tensor` の還元・統計・累積・ソート・集合演算と複合代入のスカラー版は、ページに名前が一度も出ない。`tsuzuri doc` と `tsuzuri guide std` には出るので使えなくはないが、AGENTS.md の「`Tsuzuri-Reference` を同期させる」に反した状態が残っている） |
| 規模 | M（`Linalg` の新しいページ 1 つと `tensor.md` の追記。文の量が多いが、仕様は std の `///` と出荷済みのチケットに揃っている） |
| 依存 | NC07, NC08, NC20 |
| 後続 | – |
| 状態 | done（2026-11-30） |
| 起票 | 2026-11-29（M16 の Reference の PR（tatsuya-midorikawa/Tsuzuri-Reference#9）で `check-cli-docs` の `std` の食い違いを直したとき、量が多くて残した 2 件。`ExternAddr`・`ZUtf8String` のページはその PR で足したが、Reference の `STD_PAGES` への `Blas`・`Lapack`・`ExternAddr`・`ZUtf8String` の登録は外した（「Reference の `STD_PAGES` に残った登録」）。利用者の依頼「判断が必要なものがあれば、あなたが考える最高の選択肢で実装することを常に許可します」の下で、コーディネーターの指示により起票。`main` の `73facbd3` と M16 の枝で確かめた） |
| 承認 | 不要（文書だけ。コンパイラと std は変えない） |
| 改善する劣位 | リファレンスの欠け: 線形代数（`matmul`・`einsum`・分解・求解・固有値）と、NumPy の `sum`/`mean`/`var`/`median`/`quantile`/`histogram`/`sort`/`unique` 相当の関数を、リファレンスから探せない |
| 手本にする既存実装 | Reference の `docs/stdlib/numeric/blas-lapack.md`・`fft.md`・`polynomial.md`（NC09・NC12 のページの形: 要点、引数の順序、型と公開関数の表、計算量、例）、`docs/stdlib/numeric/tensor.md` の既存の節 |
| 主な影響ファイル | Tsuzuri-Reference: `docs/stdlib/numeric/linalg.md`（新規）、`docs/stdlib/numeric/tensor.md`、`docs/index.md`、`docs/stdlib/conventions.md`（モジュールの表に `Linalg`）、`scripts/check-cli-docs.mjs`（`STD_PAGES` に `Linalg`・`Blas`・`Lapack`・`ExternAddr`・`ZUtf8String` の 5 つ）。Tsuzuri: なし（`scripts/check-cli-docs.mjs` の `STD_PAGES` は 5 つとも登録済み） |

## 実装者向け早見

- 範囲: 文書だけ。(1) `Linalg` の 45 関数のページを作る。(2) `tensor.md` に、下の表の `Tensor` の 140 関数を書く（名前が一度は出ること。`check-cli-docs` はそれを調べる）。(3) Reference の `STD_PAGES` に `Linalg` と、M16 の PR で外した `Blas`・`Lapack`・`ExternAddr`・`ZUtf8String` を、(1)(2) と同じ PR で登録する（Tsuzuri の `STD_PAGES` は 5 つとも登録済み）。
- 最初に読む: `std/Linalg.tz` と `std/Tensor.tz` の `///`、[NC07](NC07-tensor-reductions-stats-and-sorting.md)・[NC08](NC08-linalg-core-and-einsum.md)・[NC20](NC20-compound-assignment-and-mutable-index-views.md) の仕様、Reference の `blas-lapack.md`（形の手本）。
- 触ってはいけない: `std/` とコンパイラ。生成ブロック（`<!-- generated:complexity:Tensor -->` などがあれば `node scripts/gen-docs.mjs` で作る）。
- 完了の見分け方: Reference で `TSUZURI_BIN=<コンパイラ> TSUZURI_REPO=<Tsuzuri> node scripts/check-cli-docs.mjs` が `ok std` になり、Tsuzuri で `node scripts/check-cli-docs.mjs --reference-dir <Reference>` の `std` も通る。変更したページの `node scripts/check-docs.mjs` が通る（例は `tsuzuri run=` で実行される）。

## 現状（M16 の枝 `d1f03160`、Reference の `bc1df36` で確認）

`check-cli-docs` の `std` の検査は、std の公開関数ごとに、`STD_PAGES` が指すページに名前が出るかを調べる。

```text
$ cd Tsuzuri-Reference
$ TSUZURI_BIN=<Tsuzuri>/target/debug/tsuzuri TSUZURI_REPO=<Tsuzuri> node scripts/check-cli-docs.mjs --only std
FAIL std: 1543 public functions in 64 modules (141 drift)
  Linalg has 45 public functions but no page in STD_PAGES
  Tensor.add_scalar_in_place is not mentioned in docs/stdlib/numeric/tensor.md
  … （Tensor の 140 行）
check-cli-docs: 1 checks, 1 failed

$ cd Tsuzuri
$ node scripts/check-cli-docs.mjs --reference-dir ../Tsuzuri-Reference
FAIL std: Linalg has 45 public functions but no page in STD_PAGES
FAIL std: Tensor.add_scalar_in_place is not mentioned in stdlib/numeric/tensor.md
…
```

- `Linalg`（NC08。`std/Linalg.tz`。opt-in）の公開関数 45 個: `matmul`・`matmul_into`・`matmul_complex`・`dot`・`vdot`・`vdot_complex`・`inner`・`outer`・`outer_complex`・`kron`・`cross`・`diagonal_view`・`diagonal`・`trace`・`tensordot`・`tensordot_complex`・`einsum_path`・`einsum`・`einsum_complex`・`lu`・`cholesky`・`qr`・`solve_triangular`・`lu_solve`・`cholesky_solve`・`solve`・`inv`・`slogdet`・`det`・`matrix_power`・`norm`・`vector_norm`・`svd`・`svdvals`・`pinv`・`matrix_rank`・`matrix_norm`・`cond`・`lstsq`・`eigh`・`eigvalsh`・`eigh_complex`・`eigvalsh_complex`・`eig`・`eigvals`。Reference では `blas-lapack.md`・`polynomial.md`・`random-tensor.md` と `modules/` の 2 ページが名前を挙げるだけで、ページがない（Tsuzuri の `STD_PAGES` にも登録がない）。
- `tensor.md` に名前が出ない `Tensor` の公開関数 140 個:

| 由来 | 関数 |
| --- | --- |
| NC20（複合代入のスカラー版） | `add_scalar_in_place`・`sub_scalar_in_place`・`mul_scalar_in_place`・`div_scalar_in_place`・`rem_scalar_in_place` |
| NC07（還元） | `sum`・`sum_axis`・`sum_with`・`sum_axes`・`sum_kahan`・`sum_kahan_axis`・`sum_kahan_with`・`prod`・`prod_axis`・`prod_with`・`prod_axes`・`mean`・`mean_axis`・`mean_with`・`mean_axes`・`average`・`average_axis`・`var`・`var_axis`・`var_with`・`std`・`std_axis`・`std_with`・`min`・`min_axis`・`min_with`・`min_axes`・`max`・`max_axis`・`max_with`・`max_axes`・`argmin`・`argmin_axis`・`argmin_with`・`argmax`・`argmax_axis`・`argmax_with`・`ptp`・`ptp_axis`・`ptp_with`・`all`・`all_axis`・`all_with`・`all_axes`・`any`・`any_axis`・`any_with`・`any_axes`・`count_nonzero`・`count_nonzero_axis`・`count_nonzero_with` |
| NC07（NaN を飛ばす還元） | `nansum`・`nansum_axis`・`nansum_with`・`nanprod`・`nanprod_axis`・`nanprod_with`・`nanmean`・`nanmean_axis`・`nanmean_with`・`nanvar`・`nanvar_axis`・`nanvar_with`・`nanstd`・`nanstd_axis`・`nanstd_with`・`nanmin`・`nanmin_axis`・`nanmin_with`・`nanmax`・`nanmax_axis`・`nanmax_with`・`nanargmin`・`nanargmin_axis`・`nanargmax`・`nanargmax_axis` |
| NC07（累積・差分・積分・畳み込み・補間） | `cumsum`・`cumsum_flat`・`cumprod`・`cumprod_flat`・`nancumsum`・`nancumprod`・`diff`・`diff_n`・`ediff1d`・`gradient`・`gradient_1d`・`trapezoid`・`trapezoid_x`・`convolve`・`correlate`・`interp`・`interp_extrap` |
| NC07（順序統計・分位数・ヒストグラム・共分散） | `median`・`median_axis`・`median_with`・`nanmedian`・`nanmedian_axis`・`nanmedian_with`・`quantile`・`quantile_with`・`quantiles`・`percentile`・`percentile_with`・`nanquantile`・`nanquantile_with`・`nanpercentile`・`nanpercentile_with`・`histogram`・`histogram_edges`・`histogram_weighted`・`histogram2d`・`histogramdd`・`bincount`・`bincount_weighted`・`digitize`・`cov`・`cov_with`・`corrcoef`・`corrcoef_with` |
| NC07（ソート・探索・集合演算） | `sort`・`sort_flat`・`argsort`・`argsort_flat`・`lexsort`・`partition`・`argpartition`・`searchsorted`・`unique`・`unique_full`・`isin`・`intersect1d`・`union1d`・`setdiff1d`・`setxor1d` |

### Reference の `STD_PAGES` に残った登録

Reference の `scripts/check-cli-docs.mjs` の `STD_PAGES`（`origin/main` の `b354ea7`、M16 の Reference の PR #9 のマージの後で確認）には、`Linalg` のほかに、ページのある 4 つのモジュールの登録がない。

| モジュール | ページ（Reference） | Tsuzuri の `STD_PAGES` |
| --- | --- | --- |
| `Blas` | `docs/stdlib/numeric/blas-lapack.md` | 登録済み |
| `Lapack` | `docs/stdlib/numeric/blas-lapack.md` | 登録済み |
| `ExternAddr` | `docs/stdlib/memory/externaddr.md` | 登録済み |
| `ZUtf8String` | `docs/stdlib/text/zutf8string.md` | 登録済み |
| `Linalg` | なし（このチケットで作る） | 登録済み |

- 外した理由: Reference の CI（`.github/workflows/reference.yml` の「Determine pages to verify」）は、`scripts/` が基点から変わった PR と push では、変わったページだけでなくすべてのページを検査し、`node scripts/gen-docs.mjs --check` と `node scripts/check-cli-docs.mjs`（`std` を含む全部）を走らせる。`STD_PAGES` の登録は `scripts/` の変更なので、4 つを足しただけの PR も全体の `std` の検査に入り、このチケットの `Linalg` と `Tensor` の 141 件の食い違いで落ちる。だから M16 の PR #9 は、ページ（`externaddr.md`・`zutf8string.md`）だけを入れて 4 つの登録を外した。
- 登録が無いあいだ、4 つのモジュールの公開関数がページに出ているかは Reference の `check-cli-docs` で調べられない（Tsuzuri の `check-cli-docs --reference-dir` は Tsuzuri の `STD_PAGES` で調べるので、4 つは見る）。
- 4 つのページ自体に食い違いはない: 2026-11-29 に、Reference の `STD_PAGES` に 4 つを仮に足して `node scripts/check-cli-docs.mjs --only std`（Tsuzuri の `main` の `ae0b625b` のコンパイラ）を走らせ、食い違いが上の 141 件のまま（`Linalg` の 1 件と `Tensor` の 140 件）で増えないことを確かめた。
- このチケットの PR は `Linalg` の登録で `scripts/` を変えるので、同じ PR で 4 つも登録すれば、全体の `std` の検査が 1 回で通る（食い違いが 0 になった後なので）。

- `repo-kb` はこの食い違いを警告しない（`check-cli-docs` だけが見る）。Tsuzuri の `docs.yml` は `check-cli-docs` を `--reference-dir` なしで走らせるので CI では落ちず、Reference の CI も変更したページの一覧があるときは `check-cli-docs` を走らせない（全ページの検査のときだけ）。

## 仕様

1. `docs/stdlib/numeric/linalg.md`: 既存の std のページの形（要点、引数の順序、型と公開関数の表（シグネチャ・失敗・計算量）、例、関連項目）で 45 関数を書く。例は `tsuzuri run=` で実行できるものにする（`std/Linalg.tz` の `///` の例を使ってよい）。`Linalg` は移植可能な実装で、外部の BLAS・LAPACK を呼ぶ `Blas`・`Lapack`（`blas-lapack.md`）との違いを書く。
2. `docs/stdlib/numeric/tensor.md`: 上の表の 140 関数を、NC07 の分類（還元・NaN・累積・順序統計・ソートと集合）と NC20 の複合代入の節に足す。`AxisOptions`・`AxesOptions` などの選択肢の型も説明する。
3. 登録: Reference の `scripts/check-cli-docs.mjs` の `STD_PAGES` に `Linalg: 'docs/stdlib/numeric/linalg.md'`、`Blas: 'docs/stdlib/numeric/blas-lapack.md'`、`Lapack: 'docs/stdlib/numeric/blas-lapack.md'`、`ExternAddr: 'docs/stdlib/memory/externaddr.md'`、`ZUtf8String: 'docs/stdlib/text/zutf8string.md'`（Reference の形は `docs/` から始まる）を足す。1 つの PR で 1 と 2 と一緒に入れる（`scripts/` を変える PR は全体の検査に入るため。「Reference の `STD_PAGES` に残った登録」）。Tsuzuri の `STD_PAGES` は 5 つとも登録済みなので変えない。`docs/index.md` と `docs/stdlib/conventions.md` のモジュールの表に `Linalg` へのリンク。

## 受け入れ条件

- [x] Reference の `check-cli-docs.mjs` の `std` が `ok` になる（ほかの食い違いが増えていない）。Reference の `STD_PAGES` に `Linalg`・`Blas`・`Lapack`・`ExternAddr`・`ZUtf8String` がある。
- [x] Tsuzuri の `check-cli-docs.mjs --reference-dir <Reference>` の `std` が通る。
- [x] 変更したページの `check-docs.mjs` が通る（例の実行を含む）。

## 対象外

- `std/` とコンパイラの変更。関数の挙動の修正（書いている途中で食い違いを見つけたら、別のチケットにする）。

## 実装と検証（2026-11-30）

- `Tsuzuri-Reference` に `docs/stdlib/numeric/linalg.md`（公開型 7 個・公開関数 45 個・実行例付き）を新規追加し、`docs/stdlib/numeric/tensor.md` に公開オプション／結果型 8 個および未掲載だった公開関数 140 個（複合代入スカラー版 5 個、還元・NaN 還元・累積/差分/積分/畳み込み/補間・順序統計/分位数/ヒストグラム/共分散・ソート/探索/集合演算の 135 個、合計 398 関数）を追記した。
- `Tsuzuri-Reference` の `scripts/check-cli-docs.mjs` の `STD_PAGES` に `Linalg`・`Blas`・`Lapack`・`ExternAddr`・`ZUtf8String` の 5 モジュールを登録し、`docs/index.md` と `docs/stdlib/conventions.md` に `Linalg` への導線を追加した。
- `Tsuzuri-Reference` 側および `Tsuzuri` 側（`--reference-dir ../Tsuzuri-Reference`）の双方で `check-cli-docs.mjs` が `ok std: 1543 public functions in 64 modules (0 failed)` となり、`check-docs.mjs`（O0/O3 ネイティブ実行検証を含む）が全変更ページで通過することを確認した。
