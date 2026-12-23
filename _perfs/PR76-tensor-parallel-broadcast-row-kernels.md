# PR76: `Tensor.add_parallel` などに行やスカラーのブロードキャストを渡すと、要素ごとに整数の除算をくり返し、逐次版の 2.5〜3.5 倍の命令を実行する

| 項目 | 内容 |
| --- | --- |
| ID | PR76 |
| 分類 | 性能（文書が約束する高速経路がない。計算の結果は正しい） |
| 優先度 | P2（行列に行やスカラーを足すのは最も普通のブロードキャストで、並列版が逐次版に追いつくのに約 3 コアが要る） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW14](PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | NC13・NC15 |
| 親 | [PW14](PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（実行した命令の数の比較で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（結果のビットは変わらず、文書にある高速経路を実装する） |
| 影響 | `add_parallel`・`sub_parallel`・`mul_parallel`・`div_parallel`・`add_into_parallel`・`fma_parallel` と、逐次の `add`・`sub`・`mul`・`div`・`fma`、演算子 `+`・`-`・`*`・`/` に、形の違うビューか連続でないビューを渡すプログラム。命令の数は native の `-O3` で測った。x86-64 と wasm32 では測っていない |
| 主な影響ファイル | `std/tensor/04-manipulation-and-creation.part`（`add_parallel`、`add`、`add_or_trap` ほか）, `std/Tensor.tz`（`std/tensor/` から自動生成される）, `tests/tensor_accel.rs`, `benchmarks/run-tensor.mjs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）: 500 × 4000 の `f64` の行列に、同じ形の行列（`same`）、1 行（`row`）、1 要素（`scalar`）、幅の広い行列の `narrow`（`narrow`）を 10 回足します。`by_rows` は、1 行ごとにスライスを取って足す、安全なコードだけの手書きの関数です。

```text
def last :: own Tensor<f64> -> f64 = \t ->
    let a = Tensor.as_array (ref t)
    a[a.length - 1]

// 1 行ごとにスライスを取り、最終軸を 1 本のループで足す
def by_rows :: ref [f64] -> ref [f64] -> own i64 -> [f64] = \m row rows ->
    let cols = row.length
    let mut out = Array.init (rows * cols) (\_ -> 0.0)
    for r in 0 ..< rows do
        let source = ref m[r * cols ..< (r + 1) * cols]
        let target = ref mut out[r * cols ..< (r + 1) * cols]
        for c in 0 ..< cols do Array.write c (source[c] + row[c]) target
    out

def main :: Array<string> -> i32 = \args ->
    let form = ref args[args.length - 2]
    let which = ref args[args.length - 1]
    let rows = 500
    let cols = 4000
    let a = Tensor.init [rows, cols] (\i -> (i % 1000) as f64)
    let same = Tensor.init [rows, cols] (\i -> (i % 7) as f64)
    let row = Tensor.init [cols] (\i -> (i % 7) as f64)
    let one = Tensor.init [1] (\_ -> 3.0)
    let wide = Tensor.init [rows, cols + 8] (\i -> (i % 1000) as f64)
    let va = Tensor.view (ref a)
    let vw = Tensor.view (ref wide)
    let b = if form == "same" then Tensor.view (ref same) elif form == "row" then Tensor.view (ref row) elif form == "scalar" then Tensor.view (ref one) else Tensor.narrow 1 0 cols (ref vw)
    let mut sum = 0.0
    if which != "none" then
        for _k in 0 ..< 10 do
            sum = sum + (
                if which == "add" then last (Result.get (Tensor.add (ref va) (ref b)))
                elif which == "add_parallel" then last (Result.get (Tensor.add_parallel (ref va) (ref b)))
                elif which == "fma" then last (Result.get (Tensor.fma (ref va) (ref b) (ref va)))
                elif which == "fma_parallel" then last (Result.get (Tensor.fma_parallel (ref va) (ref b) (ref va)))
                else last (Tensor.of_array [rows, cols] (by_rows (Tensor.as_array (ref a)) (Tensor.as_array (ref row)) rows)))
    do! IO.puts $"{form} {which}: {sum}"
    0
```

- 実際の結果: `tsuzuri build Main.tz -O3 -o cost` で作り、`/usr/bin/time -l ./cost row add_parallel` のように実行して、全スレッドの命令の数（`instructions retired`）を読みました。表の値は、`./cost row none` の数を引いて、結果の要素数 2,000 万で割ったものです。マシンの負荷が高いと、値は 1〜2 増えます。

| 右のオペランド | `add` | `add_parallel` | `fma` | `fma_parallel` | `by_rows` |
| --- | --- | --- | --- | --- | --- |
| `same` | 5.8 | 12.0 | 6.1 | 12.3 | – |
| `row` | 49.9 | 149.0 | 164.8 | 164.8 | 11.1 |
| `scalar` | 49.9 | 127.2 | 164.9 | 164.8 | – |
| `narrow` | 49.8 | 176.2 | 164.9 | 164.9 | – |

`otool -tv cost` で見ると、`add_parallel` のチャンクの本体のうち、同じ形の経路にはベクトルの加算 `fadd.2d` がありますが、もう一方の経路にあるのはスカラーの `fadd` と整数の除算 8 個だけです。

演算子で書いた `va + vb` も、同じ測り方で `same` は 5.8、`row` は 50.4 です。

- 期待する結果と根拠: `row`・`scalar`・`narrow` も、最終軸の 1 行ごとにベクトル化したループで計算され、`same` と同じ程度の命令で終わるはずです。`by_rows` は、今のコンパイラでそれができることを示します。
  - `docs/language/05-control-and-expressions.md` の「Tensor」: 「さらに、C 連続・スカラーブロードキャスト・最終軸連続のビューに対する `@cpu ["avx2", "avx512"]` ベクトル化高速経路と、チャンク境界が形状のみで決まる決定論的データ並列 API（`add_parallel`・`sub_parallel`・`mul_parallel`・`div_parallel`・`fma_parallel`・`add_into_parallel`・`exp_parallel`・`log_parallel`・`sin_parallel`・`cos_parallel`・`sqrt_parallel`・`sum_axis_parallel`。いずれも逐次版とスレッド数に依存せずビット一致）を提供します。」
  - `tsuzuri-docs` の「Tensor」のページも、並列の 12 関数について「C 連続・スカラーブロードキャスト・最終軸連続のビューには `@cpu ["avx2", "avx512"]` のベクトル化高速経路が適用され」と書いています。

- 原因（行番号は `std/tensor/04-manipulation-and-creation.part` の HEAD `53d32133` のもの）:
  - `add_parallel`（564 行）が、`@cpu` のカーネル `add_slice_range`（508 行）を使うのは、2 つのビューが同じ形で、どちらも連続なときだけです（565 行）。それ以外は 593〜596 行のループで、要素ごとに `broadcast_offset_at`（527 行）を 2 回呼びます。この関数は、軸ごとに `(flat / out_strides[d]) % out_shape[d]` を計算します。除数が定数でないので、LLVM は除算を消せず、ループもベクトル化できません。
  - 同じループが、`sub_parallel`（670 行）、`mul_parallel`（746 行）、`div_parallel`（822 行）、`add_into_parallel`（1406 行）にあります。
  - `fma_parallel`（1021 行）は、同じ条件に合わなければ、最後の行で逐次の `fma` を呼びます。並列に実行されません。
  - 逐次の `add`・`sub`・`mul`・`div` は `map2` に進み、`map2_push_axis`（117 行）が 1 要素ごとに `Vec.push_mut` を呼びます。`fma` も `map3` で同じです。演算子 `+`・`-`・`*`・`/` は、別の関数 `add_or_trap`（599 行）などから `map2_or_trap` に進み、同じ `map2_push_axis` を使います。
  - 506 行のコメントは「direct `@cpu` slice and broadcast kernels」と書いていますが、ブロードキャストのカーネルはファイルにありません。

- 見つけ方: 並列の関数の結果を逐次版と比べ（65,536 要素以上の 193 通りの呼び出しで、すべてビットまで一致）、文書が約束する 3 つの形の命令の数を測りました。モデルの付録はありません。

## 進め方

1. 平らな添字の範囲 `[start, start + 長さ)` を、最終軸の行に分けて計算する private 関数を、演算ごとに作ります。チャンクの先頭の座標だけを除算で求め、その後は、最終軸の終わりまでを 1 行として処理し、外側の座標とオフセットは加算で進めます。1 行の計算は、最終軸のストライド（長さ 1 の軸と、ない軸は 0）で選びます。
   - 両方が 1: 今の `*_slice_range` に、その行のスライスを渡します。
   - 片方が 1、もう片方が 0: スカラーとスライスの `@cpu` カーネル（新しく作る。引き算と割り算は左右の両方）に渡します。
   - それ以外: ストライドを足して進むスカラーのループで計算します。除算はしません。
2. `add_parallel`・`sub_parallel`・`mul_parallel`・`div_parallel`・`add_into_parallel` の 5 つのループを、1 の関数に替えます。チャンクの境界（65,536 要素）と、各要素の演算の回数と順は変えないので、結果のビットは変わりません【推定】。
3. `fma_parallel` の、形が違う場合の枝にも、3 つのオペランドで同じ関数を作り、`Parallel.for_each_chunk_with` で並列に実行します。
4. 逐次の `add`・`sub`・`mul`・`div`・`fma` は、形が違う場合に、`[0, total)` を 1 つの範囲として 1 と 3 の関数に渡します。演算子が使う `add_or_trap`・`sub_or_trap`・`mul_or_trap`・`div_or_trap` の、形が違う場合の枝（611・687・763・839 行）も同じ関数に替えます。替えないと、`Tensor.add a b` と `a + b` で速さが変わります。要素が 0 個の結果は、出力の初期値のためにオペランドの先頭を読む前に返します。ほかの `map2` の関数は変えません。
5. 最終軸が短い形（`[100000, 2]` と `[2]` など）では、1 行ごとの処理の費用が残ります。隣り合う軸が、すべてのオペランドで連続している（外側のストライドが、内側のストライドと長さの積に等しい）ときは、先に 1 つの軸にまとめます。`scalar` の形は、これで全体が 1 行になります。
6. `tests/tensor_accel.rs` の 156〜159 行の確認を、5 つの並列の関数と `fma_parallel` に広げます。形は、行、列（`[260, 1]`）、1 要素、`narrow`、転置したビュー、負のストライド、左だけがブロードキャストされる形とし、並列版・逐次版・演算子を、`map2`（演算はラムダ）の結果とビットまで比べます。要素が 0 個になる形（`[0, 3]` と `[3]`、`[3, 0]` と `[1]`）も逐次版と演算子で確かめます。チャンクの境界が行の途中に来る形（最終軸が 260 など、65,536 を割り切らない長さ）を必ず入れます。
7. `benchmarks/run-tensor.mjs` に `row` と `scalar` の `add` と `add_parallel` を足します。共有の CI には、速さの合否の基準を入れません。506 行のコメントを、実装に合わせて直します。

## 受け入れ条件

- [ ] 再現プログラムを arm64 の native `-O3` で測ると、`row`・`scalar`・`narrow` の `add_parallel` と `fma_parallel` の命令の数が、同じ関数の `same` の 2 倍以下になる。`add`、演算子 `+`、`fma` は 20 以下になる
- [ ] 上の 3 つの形で、`add_parallel` のチャンクの本体に `fadd.2d` があり、要素ごとのループに `sdiv`・`udiv` がない
- [ ] 手順 6 のすべての形で、並列版・逐次版・演算子・`map2` の結果がビットまで一致し、`TSUZURI_MAXPROCS=1` と既定のスレッド数でも一致する
- [ ] `same` の `add`、演算子 `+`、`add_parallel` の命令の数（3 回の最小値）が、修正の前から 5 % を超えて増えない
- [ ] `cargo nextest run --locked --test suite_numeric tensor` と `node scripts/gen-docs.mjs --check` が成功する

## 対象外

- `Tensor.minimum`・`Tensor.pow` のように `map2` を使うほかの関数と、`map2` 自身の `Vec.push_mut`。文書の約束は、手順 1〜4 の関数で満たせる。
- `exp_parallel` などの 1 入力の関数。連続でないビューを先に詰めるので、この除算のループを使わない。
- `sum_axis_parallel`。連続でないビューでは結果の要素ごとに除算で位置を求めるが、除算は入力の要素ごとではなく、縮約する軸の長さに 1 回で済む。
