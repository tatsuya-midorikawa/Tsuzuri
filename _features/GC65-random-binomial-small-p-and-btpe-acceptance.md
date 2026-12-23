# GC65: `Random.pcg64_binomial` が、`p` が約 1e-13 より小さいと小さい標本や常に 0 を返すことがあり、`n * p > 30` では棄却するはずの値を約 1 万回に 1 回受理する

| 項目 | 内容 |
| --- | --- |
| ID | GC65 |
| 分類 | 不具合（値の誤り。二項分布の標本） |
| 優先度 | P2（A: 試行回数が約 1e14 を超え、`p` が約 1e-13 より小さいと、`p` の値によっては、トラップも警告もなく標本が小さくなり、`p` が $2^{-54}$ 以下では常に 0 になる。B は P3 相当で、普通の引数で起きるが、ずれは確率の 0.7 % 以下） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | NC10 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルで見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（文書のとおりの分布に直す。同じシードの標本が変わるが、版をまたいで同じ標本を返す約束はない） |
| 影響 | `Random.pcg64_binomial` と、それを呼ぶ `RandomTensor.binomial`。すべての最適化レベルとターゲット |
| 主な影響ファイル | `std/Random.tz`（`binomial_inversion`、`stirling_tail`、`binomial_btpe`）, `tests/random-cases.mjs`（`binomialInversion`、`binomialBtpe`） |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def mean :: i64 -> f64 -> f64 = \n p ->
    let mut state = Random.pcg64 42i64u
    let mut sum = 0.0
    for _ in 0 ..< 1000 do
        let (count, next) = Random.pcg64_binomial n p state
        state = next
        sum = sum + (count as f64)
    sum / 1000.0

// `Random.pcg64_binomial 1000 0.12` が、`draw` 回目に返す値
def nth :: i64 -> i64 = \draw ->
    let mut state = Random.pcg64 2i64u
    let mut value = 0
    for _ in 0 ..= draw do
        let (count, next) = Random.pcg64_binomial 1000 0.12 state
        state = next
        value = count
    value

def main :: unit -> i32 = \() ->
    do! IO.puts $"A: n * p = 16:   {mean 1000000000000 1.6e-11}"
    do! IO.puts $"A: n * p = 16:   {mean 100000000000000000 1.6e-16}"
    do! IO.puts $"A: n * p = 23.1: {mean 2305843009213693952 1e-17}"
    do! IO.puts $"B: {nth 3184}"
    0
```

- 実際の結果: `tsuzuri run Main.tz` の出力です。`-O0` と `--backend fast` でも同じで、wasm32 の `-O0` と `-O3` でも、2・3・4 行目の値は同じです。

```text
$ tsuzuri run Main.tz
A: n * p = 16:   15.964
A: n * p = 16:   6.181
A: n * p = 23.1: 0
B: 99
```

- 期待する結果と根拠: A は 2 行目が約 16、3 行目が約 23.1、B は 119 になるはずです。`std/Random.tz:606` の説明は「The number of successes in `n` trials that each succeed with probability `p` (mean `n * p`): inversion when `n * min p (1 - p) <= 30`, otherwise BTPE (exact, a constant number of steps on average).」です。`docs/language/02-io-trap-debug-test.md` の「環境・時刻・乱数・プロセス」も同じ方法を挙げ、`p` の下限は書いていません。

行番号は HEAD `53d32133` のものです。

### A. `1.0 - p` を丸めてから対数を取る

- 原因: `binomial_inversion` は、逆関数法の始めの値 $(1 - p)^n$ を `let q = 1.0 - p`（500 行）と `Math.exp (trials * Math.log q)`（502 行）で求めます。`1.0 - p` は $2^{-53}$ の倍数に丸められるので、別の `p` の値になります。指数の誤差は最大で約 $n \times 2^{-54}$ です。`p` が $2^{-54}$（約 5.6e-17）以下なら `q` は 1.0、始めの値も 1.0 になり、`while unit > mass` が 1 回も回らずに 0 を返します。始めの値が正しい値より大きいと、確率の和が 1 に早く達するので、分布の上側の裾がなくなり、平均が小さくなります。
- 平均が小さくなるのは、`1.0 - p` が大きい側に丸められる `p` だけです。小さい側に丸められる `p`（`1e-16` など）では、始めの値が小さくなり、足りない確率の分だけ引き直しになるので、平均はほとんど変わりません（`n * p = 16` の 200,000 回の平均が 16.008）。回帰テストには、大きい側に丸められる `1.6e-16` か `1e-17` を使います。
- `n * p > 30` では `binomial_btpe` が使われ、この始めの値は使いません。`pcg64_geometric` は、既に `Math.log1p (0.0 - p)` を使っています。

### B. BTPE の最後の判定で、引くはずの補正項を足している

- 原因: BTPE は、候補 `y` を、一様乱数から作った値 `v` が確率の比 $P(y) / P(mode)$ 以下のときだけ受理します。最頻値から 20 を超えて離れた候補では、比の対数を `limit`（590 行）で求めます。比は
  $mode!\,(n - mode)!\,/\,(y!\,(n - y)!)$ と累乗の積なので、分母の $y!$ と $(n - y)!$ に当たる `stirling_tail x1` と `stirling_tail w` は引くはずですが、足しています。
- `stirling_tail`（526 行）の定数も誤りです。スターリングの級数の最初の項は $1 / (12 v)$ なので、`166320` で割る前の定数は 166320 / 12 = 13860 ですが、13680 と書いています。
- 再現プログラムの 3184 番目（0 から数える）の標本では、`v` が 0.120286、正しい比が 0.120088 なので、`y = 99` は棄却するはずです。今の式の比は 0.120308 なので、受理されます。符号と定数を直すと 0.120088 になります。同じシードの 100 万回のうち、比を積で直接計算した結果と違うのは 88 回です。
- `tests/random-cases.mjs` のモデルの 251 行と 284 行も同じ定数と符号なので、テストでは見つかりません。

### 見つけ方

A は、同じ漸化式を `f64` で計算して各結果の確率を足す Lean 4 のモデルで、`n` と `p` の 1,437 通りの平均を求めて見つけました。B は、`limit` と、比の対数を直接足した値を、12 通りの `n` と `p` の 19,682 点で比べて見つけました。`limit` は最大で 0.0066 大きくなります（`n * p = 45`、`y = 24`）。
どちらの原因も上の式で確かめられるので、モデルの付録はありません。

## 進め方

1. A: `std/Random.tz` の 502 行を `let none = Math.exp (trials * Math.log1p (0.0 - p))` に変えます。漸化式と `bound` の `q` は、相対誤差が $2^{-53}$ なので変えません。関数の複製をこの式に変えて再現プログラムの A と同じ計算をすると、平均は 15.964・15.964・23.03 になりました。
2. B: 526 行の `13680.0` を `13860.0` に、590 行を `ratio + stirling_tail f1 + stirling_tail z - stirling_tail x1 - stirling_tail w` に変えます。関数の複製では、上の 100 万回で、比を積で計算した結果との違いが 0 回になりました。
3. `tests/random-cases.mjs` の 212 行（`Math.log1p(-p)`）、251 行、284 行を同じ式に変えます。モデルの複製で試すと、今の期待値の表（`cases` の 585 個と `tensorCases` の 466 個）は 1 つも変わらず、NumPy の値と比べる `assert` も通りました。
4. 今の表では直す前の式も通るので、回帰テストを足します。
   - `tests/random-cases.mjs` の `counts` に `[0, 1e17, 1.6e-16]` を足す。`n` は `f64` で正確に表せる値にする。
   - `cases` に、`count_at` の `binomial 1000 0.12`、シード 2、添字 3184、期待値 119 を足す。期待値はモデルから作らず、定数で書く。

## 受け入れ条件

- [ ] `Main.tz` を `tsuzuri run` の既定・`-O0`・`--backend fast` で実行すると、A の 3 行が順に 15.5〜16.5、15.5〜16.5、22.5〜23.7 の値になり、B が `119` になる。
- [ ] `node tests/features.mjs target/debug/tsuzuri random random_tensor` が、進め方 4 のケースを含めて通る。足したケースは、直す前の `std/Random.tz` では失敗する。
- [ ] `cases` と `tensorCases` の今ある期待値が、修正の前後で変わらない。

## 対象外

- NumPy の `Generator.binomial` と同じ標本を返すこと。仕様は「分布の標本は NumPy の `Generator` と一致しません（算法が違います）。」と書いている。
- `pcg64_poisson` の、`lam` が非常に大きいときの精度（仕様に書いてある制限）。

## 追加の調査結果（2026-12-24）

HEAD `f9bf9498` のコンパイラ（`2026.12.22+stable.1`、macOS arm64）で確かめました。`std/Random.tz` と `tests/random-cases.mjs` は `53d32133` から変わっていません。x86-64 の Linux・macOS と Windows では実行していません。

### C. 試行回数が約 1e15 以上だと、BTPE の比の対数が丸めで失われる

```text
// 平均、69 以下の個数、111 以上の個数
def tails :: i64 -> f64 -> (f64 * i64 * i64) = \n p ->
    let mut state = Random.pcg64 2024i64u
    let mut sum = 0
    let mut low = 0
    let mut high = 0
    for _ in 0 ..< 400000 do
        let (count, next) = Random.pcg64_binomial n p state
        state = next
        sum = sum + count
        if count <= 69 then low = low + 1
        if count >= 111 then high = high + 1
    ((sum as f64) / 400000.0, low, high)

def main :: unit -> i32 = \() ->
    do! IO.puts $"n = 9e6:  {tails 9000000 1e-5}"
    do! IO.puts $"n = 9e18: {tails 9000000000000000000 1e-17}"
    0
```

- 実際の結果: `tsuzuri run Main.tz` の `-O0`・`-O3`・`-O0 --backend fast` で同じです。wasm32 の `-O0`・`-O3` でも、2 行目の個数は同じです。

```text
n = 9e6:  (90.00658, 5200, 7023)
n = 9e18: (89.2499, 12811, 2936)
```

- 期待する結果: 2 行目も、平均が約 90、69 以下が約 5103 個、111 以上が約 7097 個になるはずです。この個数は、二項分布の確率を 60 桁で足した値です（標準誤差は平均が 0.015、個数が 71 と 83）。
- 原因: `binomial_btpe` の 589 行は、`Math.log (z / w)` に約 `n` を掛けます。`z - w` は `y - mode` で、`z / w` は $2^{-53}$ の倍数に丸められます。`n = 9e18` では商が 1.0、積が 0 になり、`limit` が `y - mode` だけずれるので、最頻値より小さい候補を多く受理し、大きい候補を多く棄却します。
- 起きる条件: `n` が約 1e15 以上で、`n * p * (1 - p)` が 44 を超えるときです。579 行の条件（`distance > 20 && k < spread / 2.0 - 1.0`）は、それより小さい分散では成り立ちません。`n = 9e18` では、`p` が大きいほど平均のずれが小さくなります。400,000 回の平均のずれは、平均 90 で標準誤差の 50 倍、900 で 30 倍、9 万で 2.3 倍です。
- A・B とは別の式なので、A と B を直しても、2 行目の値は変わりません。

### 「進め方」への追加

- 589 行の `Math.log (z / w)` を `Math.log1p (((y - mode) as f64) / w)` に変えます。符号に注意します。`(mode - y)` と書くと、今は期待値に近い `n = 9e6` の行も `(89.24992, 12811, 2937)` になります。
- `tests/random-cases.mjs` の 283 行も `Math.log1p((y - m) / w)` に変えます。
- `counts` に `[0, 9e18, 1e-17]` を足します。直す前の `std/Random.tz` では、この行から作られる `count_mix`（シード 7 の 400 回の標本）が失敗します。
- モデルと std が同じ式なので、両方が誤っていると `count_mix` は通ります。モデルの側に、シード 2024 で `binomial(9e18, 1e-17)` を 400,000 回引き、個数が下の受け入れ条件の範囲にあることを確かめる `assert` を足します（Node.js で約 0.1 秒）。

A・B・C をソースの複製に当てると、上の出力は `(90.006635, 5184, 7009)` と `(90.00665, 5184, 7009)` になりました。`cases` の 585 個と `tensorCases` の 466 個の期待値は変わらず、`node tests/features.mjs` の `random` と `random_tensor` が通りました。C だけを当てた関数の複製は、`n = 9e6` の 400,000 回で今と同じ個数を返します。

### 追加する受け入れ条件

- [ ] 上の `Main.tz` の 2 行とも、`-O0`・`-O3`・`-O0 --backend fast` で、平均が 89.92〜90.08、69 以下が 4748〜5458 個、111 以上が 6682〜7512 個になる。wasm32 の `-O0`・`-O3` でも同じ個数になる。
- [ ] `counts` に `[0, 9e18, 1e-17]` があり、`node tests/features.mjs target/debug/tsuzuri random random_tensor` が通る。直す前の `std/Random.tz` では失敗する。
- [ ] `cases` と `tensorCases` の今ある期待値が、C を足しても変わらない。
