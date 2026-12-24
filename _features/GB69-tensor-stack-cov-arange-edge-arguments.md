# GB69: `Tensor` の `stack`・`cov`・`arange_f64` が、極端な引数で、エラーの代わりのトラップ、形とデータの合わないテンソル、空の結果になる

| 項目 | 内容 |
| --- | --- |
| ID | GB69 |
| 分類 | 不具合（余分なトラップ、足りないトラップ、誤った結果。引数の検査の漏れ） |
| 優先度 | P3（入力自体が誤っているか、実用上現れない大きさの引数でだけ起きる。メモリの外は読み書きしない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW26](../_perfs/PW26-wave26-p3-stdlib-collections-serde-regex-numerics-and-tensor.md) |
| 関連 | NC02・NC05・NC07 |
| 親 | [PW26](../_perfs/PW26-wave26-p3-stdlib-collections-serde-regex-numerics-and-tensor.md) |
| 状態 | todo |
| 起票 | 2026-12-23（境界の引数を与えた呼び出しで見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（説明と仕様にある結果に合わせる修正） |
| 影響 | `Tensor.stack`、`Tensor.cov`・`cov_with`、`Tensor.arange_f64`。native の `-O0`・`-O3`・`--backend fast` と wasm32 の `-O0`・`-O3` で同じ結果になる |
| 主な影響ファイル | `std/tensor/03-elementwise-and-operators.part`（`stack`）, `std/tensor/06-cumulative-and-statistics.part`（`cov_with`）, `std/tensor/01-types-and-views.part`（`arange_f64`）, `std/Tensor.tz`（`std/tensor/` から自動生成される）, `tests/tensor_stats.rs`, `tests/tensor_ops.rs` |
| 再現 | 「現状」を参照 |

## 現状

3 つの独立した欠陥です。行番号は HEAD `53d32133` のものです。どれも実装を読むか、境界の引数で実行して見つけたので、モデルの付録はありません。

### A. `stack` が、階数の低いビューを渡すと、`Result.Error` ではなくトラップになる

```text
def show :: own i64 -> ref [Tensor.View<i64>] -> string = \axis views ->
    match Tensor.stack axis views with
    | Result.Ok _ -> "Ok"
    | Result.Error e -> $"Error: {e}"

def main :: unit -> i32 = \() ->
    let matrix = Tensor.init [2, 3] (\i -> i)
    let flat = Tensor.init [6] (\i -> i)
    let views = [Tensor.view (ref matrix), Tensor.view (ref flat)]
    let swapped = [Tensor.view (ref flat), Tensor.view (ref matrix)]
    do! IO.puts $"stack 0 [matrix, flat]: {show 0 (ref views)}"
    do! IO.puts $"stack 1 [matrix, flat]: {show 1 (ref views)}"
    do! IO.puts $"stack (-1) [flat, matrix]: {show (-1) (ref swapped)}"
    do! IO.puts $"stack 2 [matrix, flat]: {show 2 (ref views)}"
    0
```

```text
$ tsuzuri run Main.tz
stack 0 [matrix, flat]: Error: shape mismatch: [1, 2, 3] vs [1, 6]
stack 1 [matrix, flat]: Error: shape mismatch: [2, 1, 3] vs [6, 1]
stack (-1) [flat, matrix]: Error: shape mismatch: [6, 1] vs [2, 1, 3]
trap: assertion failed at ./Main.tz:2:11
```

- 期待する結果と根拠: 4 行目も `shape mismatch` のエラーになるはずです。`stack` の型は `Result<Tensor<'a>, Error>` で、説明（`std/tensor/03-elementwise-and-operators.part` 640 行）は「Joins views of identical shape along a new `axis` (in `[-(rank+1), rank]`).」です。軸 2 は、最初のビュー（階数 2）では範囲内です。同じ 2 つのビューは、ほかの軸でも、逆の順でも `ShapeMismatch` を返します。
- 原因: 661 行は、`concatenate` が階数を比べる（596 行）前に、すべてのビューに `expand_dims norm` を呼びます。`norm` は `views[0]` の階数でしか検査されていないので、`norm` が後のビューの階数より大きいと、`normalize_axis` の `assert` でトラップします。新しい軸が最後でなくても起きます（階数 3 と 1 では、軸 2 と 3）。後のビューの階数が 64 のときも、`expand_dims` の 190 行の `assert (new_rank <= 64)` で、どの軸でもトラップします。

### B. `cov` が、変数が 2^32 個で観測が 0 個のとき、形とデータの合わないテンソルを返す

```text
def main :: unit -> i32 = \() ->
    let n = 4294967296
    let t: Tensor<f64> = Tensor.zeros [n, 0]
    let c = Tensor.cov (Tensor.view (ref t))
    let v = Tensor.view (ref c)
    do! IO.puts $"cov: shape {Tensor.shape (ref v)}, {(Tensor.as_array (ref c)).length} elements"
    let z: Tensor<f64> = Tensor.zeros [n, n]
    do! IO.puts $"zeros: {(Tensor.as_array (ref z)).length} elements"
    0
```

```text
$ tsuzuri run Main.tz
cov: shape [4294967296, 4294967296], 0 elements
trap: assertion failed at ./Main.tz:7:26
```

- 期待する結果と根拠: `cov` も、同じ形の `zeros` と同じくトラップするはずです。`docs/language/05-control-and-expressions.md` の「Tensor」は「軸は 64 本までで、長さは 0 以上、長さが 0 の軸を除いた積は `i64` に収まる必要があります。長さが 0 の軸があれば要素は 0 個、軸が 0 本なら 1 個です。」と書いています。返ったテンソルには長さ 0 の軸がなく、積は 2^64 です。要素の読み出し `c[0, 0]` はトラップするので、メモリの外は読みません。
- 原因: `cov_with`（`std/tensor/06-cumulative-and-statistics.part` 782 行）は、要素数を折り返す積 `n_vars * n_vars` で求め、`volume` を通さずに `Tensor` を作ります。`corrcoef*` は、続く `cd[i * p + i]`（828 行）の添字の検査でトラップします。

### C. `arange_f64` が、商がアンダーフローすると空になる

```text
def main :: unit -> i32 = \() ->
    do! IO.puts $"{Tensor.to_array (Tensor.arange_f64 0.0 1e-300 1e10)}"
    do! IO.puts $"{Tensor.to_array (Tensor.arange_f64 0.0 1e-300 1e300)}"
    do! IO.puts $"{Tensor.to_array (Tensor.arange_f64 0.0 (-1e-300) (-1e300))}"
    0
```

```text
$ tsuzuri run Main.tz
[0]
[]
[]
```

- 期待する結果と根拠: 3 行とも `[0]` になるはずです。説明（`std/tensor/01-types-and-views.part` 1161 行）は「Evenly spaced `f64` values in `[start, stop)` separated by `step`」で、`start` の 0 は区間に入ります。
- 原因: 1172 行の `(stop - start) / step` が 0 に丸められると、1174 行の `Math.ceil` も 0 になります。この枝は、区間が空でないときだけ実行されるので、個数は必ず 1 以上です。`arange_f32` は `f64` で割るので起きません。

## 進め方

1. A: `stack` は、`expand_dims` の前に、すべてのビューの形を `same_shape` で `views[0]` と比べ、違えば `Error.ShapeMismatch` を、渡された形のまま（`[2, 3]` と `[6]`）返します。今のエラーの形は軸を足した後の `[1, 2, 3]` と `[1, 6]` なので、表示が変わります。どちらの形を返すかは文書にありません。空の配列、65 軸以上、軸の範囲の検査の順は変えません。
2. B: `cov_with` の `n_vars == 0` の枝の後で、`volume [n_vars, n_vars]` を 1 回呼び、782 行と 792 行の確保に使います。
3. C: 1174 行の個数を、`Math.ceil span as i64` と 1 の大きい方にします。
4. A の 4 つの呼び出しを `tests/tensor_ops.rs` に、B のトラップ（`assert_tz_traps`）と C の 3 つの結果を `tests/tensor_stats.rs` に足します。`node scripts/gen-docs.mjs` で `std/Tensor.tz` を作り直します。

## 受け入れ条件

- [ ] A のプログラムが、`-O0`・`-O3`・`--backend fast` で、4 行とも `shape mismatch` のエラーを出力して終了コード 0 で終わる
- [ ] 階数 3 と 1 の 2 つのビューの `stack` が、軸 0〜3 のすべてで `Error.ShapeMismatch` を返し、軸 4 と -5 では `Error.InvalidAxis` を返す。階数 1 と 64 の 2 つのビューの `stack 0` も `Error.ShapeMismatch` を返す
- [ ] B の `Tensor.cov` がトラップし、形 `[3, 0]` の `cov` は、今と同じく NaN 9 個の `[3, 3]` を返す
- [ ] C のプログラムが 3 行とも `[0]` を出力し、`Tensor.arange_f64 0.0 2.0 0.5` は `[0, 0.5, 1, 1.5]` のままである
- [ ] `cargo nextest run --locked --test suite_numeric tensor_stats:: tensor_ops::` と `node scripts/gen-docs.mjs --check` が成功する

## 対象外

- `Tensor.diagonal` に `i64` の最小値を渡したときのトラップ（GD45）。
