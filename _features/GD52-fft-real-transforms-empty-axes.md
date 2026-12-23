# GD52: 長さ 0 の軸があると、実数の `Fft` の変換が、空のテンソルを返さずに 0 除算でトラップするか、`EmptyAxis` ではなく `InvalidLength (-2)` を返す

| 項目 | 内容 |
| --- | --- |
| ID | GD52 |
| 分類 | 不具合（仕様が定める空の結果の代わりのトラップと、誤ったエラーの値） |
| 優先度 | P2（条件で選んだチャンネルが 0 本のときのように、データによって空になるバッチで、プログラムが止まる。誤った値は返さない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | NC09 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索と、仕様から書いた参照実装との比較で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1・2 の修正は、`std/Fft.tz` の複製に当ててコンパイラを作り直して試し、`tests/fft.rs` と `node tests/features.mjs` の `fft` が通った。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（文書に書いてある結果とエラーを返すように直すだけである） |
| 影響 | A: 最後でない軸を変換する `r2c_axis`・`r2c_with`・`c2r_with`・`r2h_with`・`h2r_with`・`r2cn_with`・`c2rn_with`。B: 出力長を書かない `c2r`・`c2r_with`・`h2r`・`h2r_with`。native の `-O0`・`-O3`、`--backend fast`、wasm32 の `-O0`・`-O3` で同じ |
| 主な影響ファイル | `std/Fft.tz`（`real_forward`、`real_inverse`、`real_inverse_1d`）, `tests/fft.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def complex :: Result<Tensor<Complex<f64>>, Fft.Error> -> string = \r ->
    match r with
    | Result.Ok y ->
        let view = Tensor.view (ref y)
        $"ok, shape {Tensor.shape view}"
    | Result.Error e -> $"{e}"

def real :: Result<Tensor<f64>, Fft.Error> -> string = \r ->
    match r with
    | Result.Ok y ->
        let view = Tensor.view (ref y)
        $"ok, shape {Tensor.shape view}"
    | Result.Error e -> $"{e}"

def main :: unit -> i32 = \() ->
    let z: Tensor<Complex<f64>> = Tensor.of_array [4, 0] []
    let x: Tensor<f64> = Tensor.of_array [4, 0] []
    // B: 変換する軸 1 の長さが 0
    do! IO.puts $"fwd: {complex (Fft.fwd (Tensor.view z))}"
    do! IO.puts $"c2r: {real (Fft.c2r (Tensor.view z))}"
    // A: 変換しない軸 1 の長さが 0
    do! IO.puts $"fwd_axis 0: {complex (Fft.fwd_axis 0 (Tensor.view z))}"
    do! IO.puts $"r2c_axis 0: {complex (Fft.r2c_axis 0 (Tensor.view x))}"
    0
```

- 実際の結果（`tsuzuri run Main.tz`。既定、`-O0`、`-O3`、`--backend fast` で同じ。トラップの後に続く `E2005` の診断は省きました）:

```text
fwd: axis 1 has no elements to transform
c2r: invalid transform length: -2
fwd_axis 0: ok, shape [4, 0]
trap: integer division by zero at ./Main.tz:23:40
```

- 期待する結果: `c2r` の行は `fwd` と同じ `axis 1 has no elements to transform`、最後の行は `ok, shape [3, 0]` です。
- 根拠: `docs/language/05-control-and-expressions.md` の「Fft」: 「失敗はトラップではなく `Result<_, Fft.Error>`（`EmptyAxis axis`・`InvalidAxis (axis, rank)`・`RepeatedAxis axis`・`InvalidLength n`・`LengthMismatch (expected, found)`）で返します。長さ 0 の変換軸は NumPy と同じく誤り（`EmptyAxis`）で、変換しない軸の長さが 0 のときは空のテンソルを返します。」

### A. 変換しない軸の長さが 0 のときのトラップ

原因（行番号は HEAD `53d32133` の `std/Fft.tz` のもの）: `real_forward` の 785 行と `real_inverse` の 830 行は、線の本数を `source.length / (n * stride)`（逆変換は `kept * stride`）で求めます。`stride` は、変換する軸より後ろの軸の長さの積です。後ろの軸の 1 つが長さ 0 なら `stride` も 0 になり、除算がトラップします。複素数の変換の `apply_axis` には、436 行に `data.length > 0` の検査がありますが、実数の 2 つの関数にはありません。

形が `[4, 0]` の軸 0 の変換と、`[2, 4, 0]` の `axes: Maybe.Some [0, 1]` の変換の結果は、次のとおりです。

| 呼び出し | 今 | 正しい結果 |
| --- | --- | --- |
| `r2c_axis`・`r2c_with`・`r2h_with`・`r2cn_with` | トラップ | `[3, 0]` |
| `c2r_with`・`h2r_with`・`c2rn_with` | トラップ | `[6, 0]` |
| `[2, 4, 0]` の `r2cn_with`・`c2rn_with` | トラップ | `[2, 3, 0]`・`[2, 6, 0]` |

長さ 0 の軸が変換する軸より前にあるとき（`[0, 4]` の軸 1）は、`stride` が 1 なので、どれも正しく空のテンソルを返します。`tests/fft.rs` の `strided_windows_and_empty_axes` は、この形だけを調べています。

### B. 変換する軸の長さが 0 のときの `InvalidLength (-2)`

原因: `real_inverse_1d` は、出力長を書かないとき `2 * (shape[axis] - 1)` を使います（911 行）。軸の長さが 0 なら `-2` で、912 行の負の長さの検査が先に `InvalidLength (-2)` を返します。同じ値を N 次元で計算する `resolve_real_nd`（952〜955 行）は、0 以下なら `EmptyAxis` にするので、`Fft.c2rn` は正しいエラーを返します。`EmptyAxis` で空の入力を見分けるプログラムは、`c2r`・`h2r` の場合を見落とします。

- 見つけ方: `std/Fft.tz` の変換を、素数を法とする整数で正確に計算する Lean 4 のモデルに写し、階数 1〜4、各軸の長さ 0〜3 の形と、長さ 1 以上の変換軸の組 939 個を列挙しました。値の誤りは 0 個で、実数の変換は 279 個で 0 除算になりました。279 個は、変換する軸より後ろに長さ 0 の軸がある組とちょうど一致します。B は、軸・出力長・正規化の組み合わせ 73,296 個を、仕様から書いた参照実装と比べて見つけました。原因が 1 行の抜けなので、付録はありません。

## 進め方

1. A: 785 行と 830 行を、`stride` が 0 なら `outer` を 0 にする形に直します。出力の要素数も 0 になり、ループは 1 回も回りません。

```text
    let outer = if stride == 0 then 0 else source.length / (n * stride)       // real_forward
    let outer = if stride == 0 then 0 else source.length / (kept * stride)    // real_inverse
```

2. B: 911 行を `| Maybe.None -> if shape[axis] == 0 then 0 else 2 * (shape[axis] - 1)` にします。0 は 913 行で `EmptyAxis axis` になります。呼び出し側が書いた負の長さは、今と同じ `InvalidLength` のままです。長さ 0 の軸に長さを書いた `c2r_len 4` は、0 で埋めて成功するのが正しい動作なので、軸の長さだけを見て先にエラーにしないでください。

3. `tests/fft.rs` の `strided_windows_and_empty_axes` に、受け入れ条件の呼び出しを足します。`docs/language/05-control-and-expressions.md` と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

## 受け入れ条件

- [ ] 再現プログラムが、既定、`-O0`、`-O3`、`--backend fast` で、`fwd`・`c2r` の行に `axis 1 has no elements to transform`、`fwd_axis 0` の行に `ok, shape [4, 0]`、`r2c_axis 0` の行に `ok, shape [3, 0]` を出力する。
- [ ] A の表の呼び出しが、native と wasm32 の `-O0`・`-O3` で、どれも表の形の空のテンソルを返す。
- [ ] 形が `[4, 0]` の `c2r`・`h2r` と、`axis: -1`・`n: Maybe.None` の `c2r_with`・`h2r_with` が、`EmptyAxis 1` を返す。
- [ ] 同じ入力で、`Fft.c2r_len 4` が形 `[4, 4]` の 0 のテンソルを返し、`n: Maybe.Some (-2)` の `c2r_with` が `InvalidLength (-2)` を返す（どちらも今と同じ）。
- [ ] `cargo nextest run --locked --test suite_numeric fft::` と `node tests/features.mjs target/debug/tsuzuri fft` が通る。

## 対象外

- 変換しない軸の長さが 0 で、変換長が `2^61` より大きいときに `Fft.fwd_with` が終わらないこと。畳み込み長の計算の問題なので、GD55 で直す。そのチケットも `real_forward` と `real_inverse` の別の行を変えるので、1 つずつマージする。
