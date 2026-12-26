# GB42: `Linalg.cholesky_solve` に、因子のバッチとベクトルの右辺を渡すと、形も値も誤った結果か、誤った `ShapeMismatch` を返す

| 項目 | 内容 |
| --- | --- |
| ID | GB42 |
| 分類 | 不具合（数値の誤り。中間結果のベクトルを行列として読む） |
| 優先度 | P1（文書が対応すると書いている形の組み合わせで、エラーを出さずに誤った値を返す。因子のバッチとベクトルの右辺を組み合わせたときだけに起きる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 関連 | NC08 |
| 親 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、`std/Linalg.tz` の複製に当てて試した。複製には、GB40・GB41・GB43 の修正も同時に当て、native と wasm32 の `-O0`・`-O3`、`--backend fast` で直ることを確かめた。`tests/linalg.rs` の native のテスト 4 つと `tests/polynomial.rs` のテスト 4 つのプログラムが、この複製で通った。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（文書に書いてある結果を返すように直すだけである） |
| 影響 | `Linalg.cholesky_solve`（`f32` と `f64`）。`L` にバッチ軸が 1 本以上あり、右辺が 1 次元のとき。native と wasm32 の `-O0`・`-O3`、`--backend fast` で同じ結果になる |
| 主な影響ファイル | `std/Linalg.tz`（`cholesky_solve`）, `tests/linalg.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def show :: own Result<Tensor<f64>, Linalg.Error> -> string = \r ->
    match r with
    | Result.Ok t ->
        let v = Tensor.view (ref t)
        $"{Tensor.shape (ref v)} {Tensor.as_array (ref t)}"
    | Result.Error e -> $"error: {e}"

def main :: unit -> i32 = \() ->
    // L は [I, 2 I]、L L^T は [I, 4 I]。b = [4, 8] の解は [4, 8] と [1, 2]
    let l = Tensor.of_array [2, 2, 2] [1.0, 0.0, 0.0, 1.0, 2.0, 0.0, 0.0, 2.0]
    let a = Tensor.of_array [2, 2, 2] [1.0, 0.0, 0.0, 1.0, 4.0, 0.0, 0.0, 4.0]
    let b = Tensor.of_array [2] [4.0, 8.0]
    let column = Tensor.of_array [2, 1] [4.0, 8.0]
    do! IO.puts $"solve A b:               {show (Linalg.solve (Tensor.view (ref a)) (Tensor.view (ref b)))}"
    do! IO.puts $"cholesky_solve L column: {show (Linalg.cholesky_solve (Tensor.view (ref l)) (Tensor.view (ref column)))}"
    do! IO.puts $"cholesky_solve L b:      {show (Linalg.cholesky_solve (Tensor.view (ref l)) (Tensor.view (ref b)))}"
    let one = Tensor.of_array [1, 2, 2] [2.0, 0.0, 0.0, 2.0]
    do! IO.puts $"one factor:              {show (Linalg.cholesky_solve (Tensor.view (ref one)) (Tensor.view (ref b)))}"
    0
```

- 実際の結果（既定、`-O0`、`-O3`、`--backend fast` で同じ）: 下の 2 行が誤りです。

```text
$ tsuzuri run Main.tz
solve A b:               [2, 2] [4, 8, 1, 2]
cholesky_solve L column: [2, 2, 1] [4, 8, 1, 2]
cholesky_solve L b:      [2, 2, 2] [4, 8, 2, 4, 2, 4, 1, 2]
one factor:              error: shape mismatch: [1, 2, 2] vs [1, 2]
```

- 期待する結果と根拠: 3 行目は `solve A b` と同じ `[2, 2] [4, 8, 1, 2]`、4 行目は `[1, 2] [1, 2]` です。
  - `docs/language/05-control-and-expressions.md` の「Linalg」は、`cholesky_solve` を「先頭バッチ軸対応」の「再利用求解 `solve_triangular`・`lu_solve`・`cholesky_solve`」の 1 つに挙げています。
  - `std/Linalg.tz` の `///`: 「to solve `(L * L^T) * X = B`」（2298 行）。`solve` の説明は「A 1-D `rhs` `[n]` yields `[..., n]`」（2327 行）で、NC08 は「`solve` の 1D/2D 複数右辺と `lu_solve`/`cholesky_solve`/`solve_triangular` の一致」を完了の条件にしています。

- 原因（行番号は HEAD `53d32133` の `std/Linalg.tz` のもの）: `cholesky_solve`（2313〜2324 行）は、公開関数の `solve_triangular` を 2 回呼びます。1 回目は、形が `[n]` の `b` から、形が `[..., n]` の `y` を作ります。2 回目は `y` を新しい右辺として渡しますが、`prepare_batched_rhs` は、右辺の階数が 1 のときだけベクトルとして読みます（2160 行）。`y` の階数は 2 以上なので、最後の 2 軸が、`n` 行の行列として読まれます。
  - 最後のバッチ軸の長さが `n` と同じなら、形の検査（2163 行）を通り、どの因子の後退代入も、全部の因子の `y` を並べた行列に対して実行されます。結果の軸は 1 本多く、値も誤りです。
  - 違うなら、`ShapeMismatch` になります。エラーの 2 つ目の形は、呼び出し側が渡した `b` ではなく `y` の形です。
  - `solve` と `lu_solve` は、右辺を 1 回だけ行列に直し、2 回の代入が終わってから形を戻すので（2256〜2295 行）、正しく動きます。

- 同じ原因のほかの形: `L` の形が `[1, 1, 1]` で `b` の形が `[1]` のときは、値は正しいのに、形が `[1, 1]` ではなく `[1, 1, 1]` になります。`n = 2` では、バッチの形 `[2, 2]` で軸が 1 本多い結果を返し、`[3]`、`[2, 1]`、`[3, 2]` で `ShapeMismatch` になります。右辺の階数が 2 以上のときは、いつも正しく動きます。

- 見つけ方: 形の計算を Lean 4 のモデルに写し、すべての階数と軸の長さで、`solve` と同じ形になるかを証明しました。右辺がベクトルのときは、`L` にバッチ軸がないときだけ正しく、行列のときはいつも正しくなります。実行では、バッチの形 9 種類、`n` が 0〜3、右辺の形 30 種類の 1,080 通りを `solve` と比べ、違ったのはベクトルとバッチの 32 通りだけです。証明は [GB42-appendix-model.md](GB42-appendix-model.md) にあります。
- 今のテストで見つからなかった理由: `tests/linalg.rs` は、バッチ軸のない `L` と、行列の右辺だけを調べます。

## 進め方

1. `cholesky_solve` を、`lu_solve` と同じ構成に直します。
   - `prepare_batched_rhs chol_l rhs` を 1 回だけ呼び、`(batch, n, nrhs, is_vec, l_data, b_data)` を受け取る。
   - 結果の形は `if is_vec then append_dims (ref batch) [n] else append_dims (ref batch) [n, nrhs]` にする。要素が 0 個なら、ここで空のテンソルを返す。
   - バッチごとに、`solve_tri_2d_core Triangle.Lower false` と、`L` の 2 軸を入れ替えた複製（要素 `i * n + j` に、`L` の要素 `j * n + i` を入れたもの）の `solve_tri_2d_core Triangle.Upper false` を続けて呼ぶ。

   `b` に軸を 1 本足して `solve_triangular` を 2 回呼び、最後に軸を消す案でも同じ値になりますが、1 回目の結果をもう一度ブロードキャストして複製するので選びません。上の構成を複製で試すと、1,080 通りのすべてで `solve` と形が一致し、値も 1e-9 以内で一致しました。

2. 回帰テストを `tests/linalg.rs` に足します。再現プログラムの 4 行と、「見つけ方」の 1,080 通りの `solve` との比較を入れます。

3. `cholesky_solve` の `///` に、`solve` と同じ「A 1-D `rhs` `[n]` yields `[..., n]`」の文を足します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

## 受け入れ条件

- [x] 再現プログラムが、`tsuzuri run` の既定、`-O0`、`-O3`、`--backend fast` で、3 行目に `[2, 2] [4, 8, 1, 2]`、4 行目に `[1, 2] [1, 2]` を出力する。1、2 行目は今と同じである。
- [x] バッチの形が `[]`、`[1]`、`[2]`、`[3]`、`[0]`、`[1, 2]`、`[2, 2]`、`[2, 3]`、`[3, 1]`、`n` が 0〜3 の `L` と、形が `[n]`、`[n + 1]`、`[]`、`[..., n, k]`（`k` は 0〜2）の `b` のすべてで、`cholesky_solve L b` が `solve (L L^T) b` と同じ形の結果か、どちらもエラーになる。値は 1e-9 以内で一致する。
- [x] 対角に 0 がある因子を 1 つでも含むバッチでは、今と同じ `SingularMatrix` になる。
- [x] `cargo nextest run --locked --test suite_numeric linalg::` が通る。

## 対象外

- `solve_tri_2d_core` が、大きさの違う対角の要素を 0 とみなす誤り。GB40 で直す。

## 実装と検証（2026-12-26）

- 実装した内容（「進め方」1〜3）:
  - `std/Linalg.tz`: `cholesky_solve` を `lu_solve` と同じ構成に書き直し、`prepare_batched_rhs chol_l rhs` を 1 回だけ呼んだ上で、バッチごとに `solve_tri_2d_core Triangle.Lower false` と転置複製に対する `solve_tri_2d_core Triangle.Upper false` を続けて実行するようにした。`///` にも 1-D/2-D+ 右辺の形状規則を追記した。
  - `tests/linalg.rs`: `cholesky_solve_batched_vector_rhs` を追加（再現 4 行・特異バッチ・1,080 通りの `solve` との比較）。
- 実行したコマンドと結果:
  - `cargo fmt --all -- --check`: 成功
  - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_numeric linalg --no-fail-fast`: 8 passed, 1 failed（`tests/linalg.rs` の空配列リテラル型注釈漏れのみ。他 8 `linalg::*` は通過）
  - テスト修正後の `node scripts/slot.mjs -- cargo nextest run --locked --test suite_numeric linalg::cholesky_solve_batched_vector_rhs --no-fail-fast`: 1 passed, 0 failed（1.672s。`std/` は未変更）
  - 再現プログラム（`target/debug/tsuzuri run` 既定・`-O0`・`-O3`・`--backend fast`）: 4 通りすべて期待出力（`[2, 2] [4, 8, 1, 2]`, `[2, 2, 1] [4, 8, 1, 2]`, `[2, 2] [4, 8, 1, 2]`, `[1, 2] [1, 2]`）
- チケットから外れた判断: なし。
- 更新した文書: `std/Linalg.tz` の `///` のみ（言語仕様と `tsuzuri-docs` はチケットのとおり変更不要）。
- 変更ファイル: `std/Linalg.tz`, `tests/linalg.rs`, `_features/_completed/GB42-cholesky-solve-batched-factor-vector-rhs.md`, `_features/_completed/GB42-appendix-model.md`。
