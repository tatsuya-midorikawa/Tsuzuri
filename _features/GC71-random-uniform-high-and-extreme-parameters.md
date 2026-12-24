# GC71: `Random.pcg64_uniform` が狭い区間で上端 `high` を返し、`Random.pcg64_f_dist` と `Random.pcg64_beta` が極端に小さいか大きい正の引数で NaN か 0 を返す

| 項目 | 内容 |
| --- | --- |
| ID | GC71 |
| 分類 | 不具合（A: 仕様の文の誤り。B: 値の誤り。計算の途中のアンダーフローとオーバーフロー） |
| 優先度 | P3（A は、`high` が出る条件を文書が逆に書いている。B が起きるのは、自由度が両方とも約 0.01 以下の F 分布か、`f64` の範囲の端に近い引数だけ） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW26](../_perfs/PW26-wave26-p3-stdlib-collections-serde-regex-numerics-and-tensor.md) |
| 関連 | NC10 |
| 親 | [PW26](../_perfs/PW26-wave26-p3-stdlib-collections-serde-regex-numerics-and-tensor.md) |
| 状態 | todo |
| 起票 | 2026-12-23（A は Lean 4 のモデル、B は実行で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。`Random.pcg64_uniform` の計算を変えず、`high` が出る条件を文書に書く。B は、今の式の結果が有限でないときだけ別の式で計算する |
| 影響 | A: `Random.pcg64_uniform`・`RandomTensor.uniform`。B: `Random.pcg64_f_dist`・`Random.pcg64_beta`・`RandomTensor.dirichlet`・`RandomTensor.choice_weighted`（復元なし）。すべての最適化レベルとターゲット |
| 主な影響ファイル | `std/Random.tz`, `std/RandomTensor.tz`, `docs/language/02-io-trap-debug-test.md`, `tests/random-cases.mjs`, `tests/fixtures/random/Main.tz`, `tests/fixtures/random_tensor/Main.tz` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
// 1,000 個の標本のうち、NaN になった数と、条件を満たした数
def count :: (Random.Pcg64 -> (f64 * Random.Pcg64)) -> (f64 -> bool) -> string = \draw wrong ->
    let mut state = Random.pcg64 42i64u
    let mut nan = 0
    let mut hits = 0
    for _ in 0 ..< 1000 do
        let (value, next) = draw state
        state = next
        if Math.is_nan value then nan = nan + 1
        elif wrong value then hits = hits + 1
    $"NaN {nan}, wrong {hits}"

def main :: unit -> i32 = \() ->
    do! IO.puts $"A uniform 1766442000 + 1us: {count (\g -> Random.pcg64_uniform 1766442000.0 1766442000.000001 g) (\x -> x >= 1766442000.000001)}"
    do! IO.puts $"A uniform 1.0 1e300:        {count (\g -> Random.pcg64_uniform 1.0 1e300 g) (\x -> x >= 1e300)}"
    do! IO.puts $"B f_dist 0.001 0.001:       {count (\g -> Random.pcg64_f_dist 0.001 0.001 g) (\_ -> false)}"
    do! IO.puts $"B f_dist 5.0 1e308:         {count (\g -> Random.pcg64_f_dist 5.0 1e308 g) (\_ -> false)}"
    do! IO.puts $"B beta 1e-310 1e-310:       {count (\g -> Random.pcg64_beta 1e-310 1e-310 g) (\_ -> false)}"
    do! IO.puts $"B beta 1e308 1e308:         {count (\g -> Random.pcg64_beta 1e308 1e308 g) (\x -> x == 0.0)}"
    0
```

- 実際の結果: `-O0` と `--backend fast` でも同じです。wasm32 の `-O0` と `-O3` では、1 行目の 122 と 3 行目の 484 が同じになることを確かめました。

```text
$ tsuzuri run Main.tz
A uniform 1766442000 + 1us: NaN 0, wrong 122
A uniform 1.0 1e300:        NaN 0, wrong 0
B f_dist 0.001 0.001:       NaN 484, wrong 0
B f_dist 5.0 1e308:         NaN 875, wrong 0
B beta 1e-310 1e-310:       NaN 960, wrong 0
B beta 1e308 1e308:         NaN 0, wrong 1000
```

行番号は HEAD `53d32133` のものです。

### A. `high` が出るのは区間が狭いときなのに、文書は「広いとき」と書いている

- 期待する結果と根拠: `docs/language/02-io-trap-debug-test.md` の「環境・時刻・乱数・プロセス」は「`[low, high)` の一様分布。`low + (high - low) * u`（幅が `low` に比べて非常に大きいと、丸めで `high` が出ることがあります）」と書いています。`std/Random.tz:281` と `tsuzuri-docs/docs/stdlib/sys/random.md` も同じ条件です。実際は逆で、UNIX 時刻の 1 マイクロ秒の区間では 1,000 回に 122 回 `high` が出て、幅が `low` の 1e300 倍の区間では 1 回も出ません。
- 原因: 290 行の `low + (high - low) * unit` は、和を `high` の近くの `f64` の間隔 `ulp(high)` に丸めます。`high` になる確率は約 `ulp(high) / (2 * (high - low))` で、区間が狭いほど大きくなります。隣り合う 2 つの数（`1.0` と `1.0000000000000002`）では約半分です。`low` が 0 の区間では出ません（`pcg64_uniform 0.0 1e-300` は 10,000 回で 0 回）。例外は `high` が非正規化数のときで、`pcg64_uniform 0.0 5e-324` は 1,000 回に 497 回 `high` を返します。

### B. 結果は `f64` の範囲にあるのに、途中の値が範囲を外れる

- 期待する結果と根拠: `std/Random.tz` の説明は、`pcg64_beta` を「A beta number in `[0, 1]`」、`pcg64_f_dist` を 2 つのカイ二乗の比とし、トラップする引数に上の値を挙げていません。`std/RandomTensor.tz:193` は `dirichlet` の各ベクトルを「non-negative and sums to 1」と書いています。`beta 1e308 1e308` は約 0.5 になるはずです。
- 原因: 次の 5 か所です。

| 箇所 | 起きること |
| --- | --- |
| `std/Random.tz:365`（`gamma_unit`）と 484 行（`pcg64_f_dist`） | 形状が小さいと `u ** (1 / shape)` が 0 になり、0 / 0 で NaN になる |
| 484 行 | 割る前に掛けるので、`2.0 * above * dfden` と `2.0 * below * dfnum` が無限大になり、NaN か 0 になる |
| 402〜406 行（`pcg64_beta`、両方が 1 以下） | `Math.log u / a` が負の無限大になり、負の無限大どうしの引き算で NaN になる |
| 413 行（`pcg64_beta`、どちらかが 1 を超える）と `std/RandomTensor.tz:241-242`（`dirichlet`） | 和が無限大になり、割った結果が 0 になる |
| `std/RandomTensor.tz:391`（`choice_weighted` の復元なし） | 重みが約 2e-307 より小さいと時計が無限大になり、同点として添字の順に選ばれる |

- `RandomTensor` での結果（1,000 回、シード 42）: `dirichlet` の和が 1 になるベクトルは、`[1e-310, 1e-310]` で 40 個、`[1e308, 1e308]` で 0 個です。`choice_weighted 1 false` で最初のスライスが選ばれる回数は、重み `[1.0, 1.0]` で 518 回、`[1e-309, 1e-309]` で 861 回です。

### 見つけ方

A は、仮数部が 4〜6 ビットの浮動小数点数で、すべての `low < high` の組と `u` を列挙した Lean 4 のモデル（7,543,920 回の計算）で見つけました。B は、引数を `f64` の範囲の端にして実行して見つけました。原因は上の式で確かめられるので、モデルの付録はありません。

## 決定事項

- **D1**（既定案）: A は計算を変えず、文書の条件を直す。同じシードの標本が変わらず、`high` が出ることがある点は今の文書も認めているため。別の案は、結果が `high` 以上の間、引き直すこと。常に `value < high` になるが、狭い区間で消費する乱数の数が変わる。

## 進め方

1. A: `std/Random.tz:281`、`docs/language/02-io-trap-debug-test.md` の表、`tsuzuri-docs/docs/stdlib/sys/random.md` の条件を、「幅が `high` の近くの `f64` の間隔に近いほど、丸めで `high` が出やすくなります（確率は約 `ulp(high) / (2 * (high - low))`）」に変えます。`std/RandomTensor.tz:24` と `tsuzuri-docs/docs/stdlib/numeric/random-tensor.md` にも同じ注意を足し、`node scripts/gen-docs.mjs` を実行します。
2. B: 今の式の途中の値が有限で、0 / 0 にならないときは今の式のまま返し、それ以外だけを次の式で計算します。普通の引数の標本は 1 ビットも変わりません。
   - `pcg64_f_dist`: 割られる数と割る数が、どちらも正で有限なら今の式を使う。それ以外は、同じ生成器からガンマの対数（形状が 1 未満なら `log boosted + log unit / shape`）を求め直し、`exp ((log_above - log_below) + (log dfden - log dfnum))` を返す。`unit` が 0 のときは $2^{-54}$ を使い、負の無限大どうしの引き算を避ける。返す生成器は今と同じにする。
     自由度が両方とも約 1e-307 より小さいと、`unit` が 0 でなくても `log unit / shape` が両方とも負の無限大になることがあり、この式も NaN を返す。そのときは、`s = min dfnum dfden` として `exp ((log unit_above / (dfnum / s) - log unit_below / (dfden / s)) / s * 2)` を返す（結果はほぼ必ず 0 か無限大になる）。`shape` の代わりに自由度を使うのは、`5e-324 / 2` が 0 になるため。
   - `pcg64_beta`（両方が 1 以下）: `largest` が負の無限大のとき、`s = min a b` として `1 / (1 + exp ((log v / (b / s) - log u / (a / s)) / s))` を返す。
   - `pcg64_beta`（それ以外）: `x + y` が無限大のとき、両方を 0.5 倍してから割る。
   - `dirichlet`: `total` が無限大のとき、各標本を最大の標本で割ってから、和を取り直して割る。
   - `choice_weighted`: 並べ替えの比較で、時計が両方とも無限大のとき、`log (指数乱数) - log (重み)` を比べる。
3. `pcg64_f_dist` と `pcg64_beta` の式は、関数の複製で試しました。10,000 回ずつの結果です。`f_dist` で対数が両方とも負の無限大になるときの式は、`tests/random-cases.mjs` のモデルの複製で試し、自由度が `1e-309` と `3e-309`、両方 `1e-310`、両方 `5e-324` の 10,000 回ずつで NaN が 0 回でした。`RandomTensor` の 2 つの式は試していません。

| 引数 | NaN | 有限な値の平均 | 今の標本と違う数 |
| --- | --- | --- | --- |
| `f_dist 4.0 12.0`、`f_dist 1.0 5.0` | 0 | 1.209、1.643 | 0 |
| `f_dist 5.0 1e308` | 0 | 1.010 | 10,000 |
| `beta 0.5 0.7`、`beta 2.0 5.0`、`beta 1e-300 1e-300` | 0 | 0.419、0.287、0.502 | 0 |
| `beta 1e-310 1e-310`、`beta 1e-310 3e-310` | 0 | 0.502、0.250 | 9,640、9,287 |
| `beta 1e308 1e308` | 0 | 0.5 | 10,000 |

4. `tests/random-cases.mjs` のモデルに同じ分岐を足し、`reals` に B の引数を足します。今の `reals` は期待値が有限であることを `assert` するので、`f_dist 0.001 0.001` は次の受け入れ条件の値で確かめます。`dirichlet` と `choice_weighted` のケースは `tests/fixtures/random_tensor/Main.tz` に足します。

## 受け入れ条件

- [ ] A: `docs/language/02-io-trap-debug-test.md`・`std/Random.tz`・`std/RandomTensor.tz`・`tsuzuri-docs` の 2 ページの `uniform` の説明に、区間が狭いときに `high` が出ることが書いてあり、「非常に大きいと」「far larger」「極端に大きい場合」の条件が残っていない。`node scripts/gen-docs.mjs --check` が通る。（D1 の別の案を選んだときは、代わりに `Main.tz` の 1 行目が `wrong 0` になる。）
- [ ] B: `Main.tz` の B の 4 行が、既定・`-O0`・`--backend fast` でどれも `NaN 0, wrong 0` になる。
- [ ] B: シード 8・22・29 の `Random.pcg64_f_dist 0.001 0.001` が、相対誤差 1e-9 以内で 7.405241099580855e-176、3.333218901378459e139、4.504197184337717e93 になる（今はどれも NaN）。`Random.pcg64_f_dist 1e-310 1e-310` は、シード 42 の 1,000 回で NaN が 0 回になる（今は 1,000 回とも NaN）。
- [ ] B: `dirichlet` の `[1e-310, 1e-310]` と `[1e308, 1e308]` で、1,000 個のベクトルの和がすべて 1（誤差 1e-9 以内）になる。`choice_weighted 1 false` の重み `[1e-309, 1e-309]` で、最初のスライスが選ばれる回数が 1,000 回中 440〜560 回になる。
- [ ] `node tests/features.mjs target/debug/tsuzuri random random_tensor` が通り、今ある期待値が変わらない。

## 対象外

- 文書の式をそのまま計算した結果が 0 か無限大に丸められる形（`pcg64_standard_t 0.001` の無限大、形状の小さい `pcg64_gamma` と `pcg64_chisquare` の 0）。
- `choice_weighted` の復元ありで、重みが非正規化数のときの丸め。
