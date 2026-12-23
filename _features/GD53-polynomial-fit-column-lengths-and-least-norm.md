# GD53: `Polynomial.fit` が、べきの 2 乗がオーバーフローかアンダーフローする列の係数をエラーなしに 0 にし、点が係数より少ないときに、文書と違って最小ノルムでない解を返す

| 項目 | 内容 |
| --- | --- |
| ID | GD53 |
| 分類 | 不具合（A: 数値の誤り。途中の値のオーバーフローとアンダーフロー。B: 仕様と実装の不一致） |
| 優先度 | P2（A: `f32` で `x` が 0〜1700 の 6 次の当てはめのように、入力も答えも普通の大きさの値で、最高次の係数が 0 になる。`f64` では、べきが約 `1e154` を超えるときに限られる。B は P3 で、返る多項式は点を通る） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | NC09 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（係数が分かっている多項式の当てはめと、分数で計算した最小ノルム解との比較で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当て、作り直したコンパイラで試した。`tests/polynomial.rs` と `node tests/features.mjs <コンパイラ> polynomial` が通った。リポジトリのテスト全体は実行していない。Linux と Windows は確かめていない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。点が係数より少ない `Polynomial.fit` の動作を変えず、文書を実装が返す解の説明に直す。普通の大きさの列の計算は変わらない |
| 影響 | `Polynomial.fit`・`fit_weighted`・`cheb_fit`・`leg_fit`（`f32`・`f64`）。native の `-O0`・`-O3`、`--backend fast`、wasm32 の `-O0`・`-O3` で同じ値になる |
| 主な影響ファイル | `std/Polynomial.tz`（`solve_weighted`、`fit` の文書コメント）, `tests/polynomial.rs`, `docs/language/05-control-and-expressions.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def show :: Result<[f64], Polynomial.Error> -> string = \r ->
    match r with
    | Result.Ok c -> $"{c}"
    | Result.Error e -> $"{e}"

def main :: unit -> i32 = \() ->
    // A: 3 点とも、直線 y = x / 1e200 の上にある
    let x = Tensor.of_array [3] [0.0, 1e200, 2e200]
    let y = Tensor.of_array [3] [0.0, 1.0, 2.0]
    do! IO.puts $"A: {show (Polynomial.fit 1 (Tensor.view (ref x)) (Tensor.view (ref y)))}"
    // B: 点は (2, 1) だけ。c0 + 2 c1 = 1 の解のうち、ノルムが最小のものは [0.2, 0.4]
    let p = Tensor.of_array [1] [2.0]
    let q = Tensor.of_array [1] [1.0]
    do! IO.puts $"B: {show (Polynomial.fit 1 (Tensor.view (ref p)) (Tensor.view (ref q)))}"
    0
```

- 実際の結果（`tsuzuri run Main.tz`。既定、`-O0`、`-O3`、`--backend fast` で同じ）:

```text
A: [1.0000000000000002, 0]
B: [0.5, 0.25]
```

- 期待する結果: A は `[0, 1e-200]`（丸め誤差を除く）です。B は、今の文書のとおりなら `[0.2, 0.4]` です。

### A. 列の長さの計算のオーバーフローとアンダーフロー

- 根拠: `std/Polynomial.tz` の 347〜348 行（`fit` の文書コメント）: 「The coefficients of the polynomial of `degree` that is closest to the values at the points in the sense of least squares」。285〜286 行は、列の正規化の目的を「so that the powers of a wide range stay comparable」と書いています。
- 原因（行番号は HEAD `53d32133` のもの）: `solve_weighted` は、設計行列の列を、その長さで割ってから `Linalg.lstsq` に渡します。長さは、2 乗の和の平方根です（313〜318 行）。
  - 要素が有限でも、2 乗の和がオーバーフローすると、長さは無限大になります。割った後の列は 0 だけになり、`lstsq` は階数の不足とみなして、その係数を 0 にします。
  - 2 乗の和がアンダーフローして 0 になると、318 行がその列を正規化せずに残します。ほかの列と比べて小さすぎるので、`lstsq` はやはり係数を 0 にします。
- 境は、列の最大の要素で、`f32` では約 `1.8e19` と `1e-23`、`f64` では約 `1.3e154` と `1e-162` です。`fit_weighted`（重みがすべて 1）、`cheb_fit`、`leg_fit` も、再現プログラムの A の点で同じ `[1.0000000000000002, 0]` を返します。

| 当てはめ（値は、その多項式の正確な値） | 正しい係数 | 今の結果 |
| --- | --- | --- |
| `f32`、6 次、`x` が 0〜1500 の等間隔の 9 点、`(x / 1000)^6` | 6 次が `1e-18` | `9.999672e-19` |
| 同じ形で `x` が 0〜1700 | 6 次が `1e-18` | 0（5 次までの当てはめになる） |
| 同じ形で `x` が 0〜4000 | 定数項が 0、6 次が `1e-18` | 定数項が `-0.34`、6 次が 0 |
| `f32`、2 次、`x` が 0、`1e10`、`2e10`、`y` が 0、1、4 | `[0, 0, 1e-20]` | `[-0.3333334, 2e-10, 0]` |
| `f32`、3 次、`x` が 0、`1e-9`、`2e-9`、`3e-9`、`y` が 0、1、8、27 | `[0, 0, 0, 1e27]` | `[0.30000043, -4.7e+9, 4.4999996e+18, 0]` |
| `f64`、1 次、`x` が 0、`1e-200`、`2e-200`、`y` が 0、1、2 | `[0, 1e200]` | `[1.0000000000000002, 0]` |

### B. 点が係数より少ないときの解

- 根拠: `docs/language/05-control-and-expressions.md` の「Polynomial」: 「`fit` は点の数が係数の数より少ないとき、ノルムが最小の解を返します」。`std/Polynomial.tz` の 348〜349 行と、`tsuzuri-docs` の「Polynomial」（`tsuzuri-docs/docs/stdlib/numeric/polynomial.md` の 102 行）も同じ約束をしています。
- 原因: `lstsq` が返すのは、列を正規化した後の方程式の最小ノルム解です。`solve_weighted` は、それを列の長さで割って返します（330 行）。最小になるのは、係数そのもののノルムではなく、係数に列の長さを掛けた値のノルムです。列の数だけ独立な行があるとき、解は 1 つなので、違いは出ません。
- 同じ章の表は、`fit` を「列を単位長に正規化してから `Linalg.lstsq`」と説明しています。2 つの文が矛盾しています。
- `Linalg.lstsq` に `Polynomial.vander` の行列をそのまま渡すと、B は `[0.19999999999999998, 0.39999999999999997]` になります。

- 見つけ方: 係数が分かっている多項式の当てはめの実行と、分数で計算した解との比較です。モデルが原因の説明に要らないので、付録はありません。

## 進め方

1. A: `std/Polynomial.tz` の `solve_weighted` で、2 乗の和が範囲の端に来た列だけ、長さを `Math.hypot` で計算し直します。312 行の後に次の 3 行を足します。

```text
    let one = 1.0 as 'a
    let eps = Math.nextafter one (2.0 as 'a) - one
    let low = Math.nextafter zero one / eps / eps
```

   317〜318 行（`Math.sqrt total` からの 2 行）を、次の行に置き換えます。

```text
        let mut length = Math.sqrt total
        // The squares leave the range long before the entries do.
        if Math.is_infinite total || total < low then
            length = zero
            for row in 0i64 ..< rows do
                length = Math.hypot length matrix[row * terms + term]
        if length == zero then one else length)
```

   - `low` は `f64` で `2^-970`、`f32` で `2^-103` です。和がこれ以上なら、アンダーフローで失う分は丸め誤差より小さくなります。
   - 普通の大きさの列は今と同じ計算をするので、結果のビットは変わりません。2,001 点の 4 次の `fit` を 2,000 回呼ぶ CPU 時間も、今と同じ約 1.7 秒でした（macOS arm64、`-O3`）。すべての列に `Math.hypot` を使う案は、同じ測定で約 2.2 秒になるので選びません。
   - 正しい係数が型の最大値を超えるときは、その係数が `inf` になります。例えば、`x` が 0、`5e-324`、`1e-323` で `y` が 0、1、2 のときの傾きです。今は、点を通らない定数の多項式 `[1.0000000000000002, 0]` が返ります。

2. B: D1 のとおりに、次の 3 か所の文を直します。直した後に `node scripts/gen-docs.mjs` を実行します。
   - `docs/language/05-control-and-expressions.md` の「Polynomial」の、`fit` の箇条書き
   - `std/Polynomial.tz` の `fit` の文書コメント（347〜349 行）
   - `tsuzuri-docs` の「Polynomial」の 102 行

3. `tests/polynomial.rs` に、A の表の当てはめと、B の `[0.5, 0.25]` を足します。`f32` の期待値は、係数ごとではなく、各点での値を比べます。

## 決定事項

- **D1**（既定案）: B は、実装を変えずに文を直す。新しい文は「`fit` は点の数が係数の数より少ないとき、係数に列の長さを掛けた値のノルムが最小の解を返します（列を正規化した方程式の、最小ノルムの解です）」とする。
- D1 の別案: 点の数が係数の数より少ないとき、列を正規化せずに `lstsq` に渡し、係数のノルムが最小の解を返す。`x` が 1000、2000、…、5000、`y` が 1、2、1、2、1 の 5 点に 6 次を当てはめると、正規化しない解は点を通らない（残差の最大が `8.1e-2`。今の実装は `3.1e-14`）ので、選ばない。点を通ることの方が、係数のノルムより大切である。

## 受け入れ条件

- [ ] 再現プログラムの A の行が、既定、`-O0`、`-O3`、`--backend fast`、wasm32 の `-O0`・`-O3` で、`[0, 1e-200]`（傾きは相対誤差 `1e-14` 以内、切片の絶対値は `1e-14` 以下）になる。
- [ ] A の表の当てはめの多項式が、すべての点で、与えた値の最大の `1e-5` 倍以内の誤差で値を返す。
- [ ] `fit_weighted`・`cheb_fit`・`leg_fit` も、再現プログラムの A の点で同じ直線を返す。
- [ ] 再現プログラムの B の行が `[0.5, 0.25]` のままであり、3 か所の文が D1 の文になっている。
- [ ] `cargo nextest run --locked --test suite_numeric polynomial::`、`node tests/features.mjs target/debug/tsuzuri polynomial`、`node scripts/gen-docs.mjs --check` が通る。

## 対象外

- 39 点を通る直線などで、`Polynomial.fit` が `DidNotConverge` を返すこと。原因は `Linalg.lstsq` の中の特異値分解の終了条件なので、GB41 で直す。
