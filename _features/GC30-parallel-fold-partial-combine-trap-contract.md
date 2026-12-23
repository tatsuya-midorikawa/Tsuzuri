# GC30: 有理数の `Monoids.Sum` を `Parallel.fold` で畳み込むと、`Array.fold_monoid` が値を返す入力でトラップすることがあり、逆もあるのに、仕様は「トラップすること自体は同じ」と約束し、`--report parallel` も置き換えを勧める

| 項目 | 内容 |
| --- | --- |
| ID | GC30 |
| 分類 | 不具合（仕様の誤った約束と、それに基づく提案） |
| 優先度 | P2（コンパイラが勧める置き換えで、動いていたプログラムがトラップするようになる。起きるのは有理数の上限の近くだけで、両方が値を返せば値は同じ） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | F15・D16 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。起票のときは、修正を試していない。2026-12-24 に、既定案を書き直した（D-75）） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。仕様の約束を狭め、`--report parallel` は、有理数でも途中のトラップの注意を付けて提案を続ける。並列の計算は変わらない |
| 影響 | 途中の値によってトラップする `combine`（`r64`・`r128` の `Monoids.Sum`・`Monoids.Product` と、溢れを検査する利用者の instance）を使う `Parallel.fold`。すべてのバックエンドとターゲット |
| 主な影響ファイル | `docs/language/05-control-and-expressions.md`, `src/parallel_report.rs`（`REPLACEMENTS`、`suggestion`）, `std/Parallel.tz`（`fold` のコメント）, `tests/parallel_report.rs`, `tests/monoid.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
// 8,192 個は 4,096 個のチャンク 2 つになる。書いていない要素は 0
def sums :: r64 -> r64 -> r64 -> [Monoids.Sum<r64>] = \first second third ->
    new [Monoids.Sum<r64>] (8192, \i -> Monoids.Sum { value:
        if i == 0 then first elif i == 4096 then second elif i == 4097 then third else 0i64 as r64 })

def main :: [string] -> i32 = \args ->
    let a = Rational.make 1 1099511627776    // 1 / 2^40
    let b = Rational.make 1 847288609443     // 1 / 3^25。a + b の分母 2^40 * 3^25 は r64 に収まらない
    let xs = if args[0] == "1" then sums a b (-b) else sums a (-a) b
    let total = if args[1] == "seq" then Array.fold_monoid (ref xs) else Parallel.fold (ref xs)
    do! IO.puts $"{total.value}"
    0
```

- 実際の結果: `tsuzuri build Main.tz -o main` の後に実行した結果です。`-O0`・`-O3`・`--backend fast`・wasm32 の `-O0`・`-O3` でも同じです。トラップは、`--trap-info` を付けると `rational overflow` です。

| 入力（`\|` はチャンクの境界） | `./main 1 seq`・`./main 2 seq`（`Array.fold_monoid`） | `./main 1 par`・`./main 2 par`（`Parallel.fold`） |
| --- | --- | --- |
| 1: `a, 0, … \| b, -b, 0, …` | トラップ | `1/1099511627776` |
| 2: `a, 0, … \| -a, b, 0, …` | `1/847288609443` | トラップ |

`tsuzuri check Main.tz --report parallel` は、この `Array.fold_monoid` の置き換えを勧めます。

```text
./Main.tz:10:42: suggestion: Array.fold_monoid can be Parallel.fold: the result is the same by the laws of Monoid
  fix (maybe): replace 'Array.fold_monoid' with 'Parallel.fold'
```

- 期待する結果と根拠: 仕様どおりなら、同じ入力では両方がトラップするか、両方が値を返すはずです。`docs/language/05-control-and-expressions.md` の「逐次との同一と `Monoid`」は、条件を「途中で `combine` がトラップしないこと（トラップする入力では、トラップすること自体は同じですが、どの要素のトラップが報告されるかは未規定）」と書いています。
  `docs/language/06-numerics-recursion-abi.md` の「固定幅有理数プリミティブ型（`r64`・`r128`）と `Rational` モジュール」は、有理数の `Monoids.Sum`・`Monoids.Product` に対応すると書いています。

- 原因: かっこの中の文が誤りです。この文が成り立つのは、トラップが 1 つの要素だけで決まる場合です。有理数の `+` と `*` は、途中の和か積が範囲を超えるとトラップします。途中の値はチャンクの分け方で変わるので、範囲を超えるかどうかも変わります。
  `src/parallel_report.rs` の `REPLACEMENTS`（83 行）と `suggestion`（483 行付近の型の条件）も、この場合を分けていません。浮動小数点の `Array.sum` は、同じ条件の中で提案から除かれています。

- 同じ原因のほかの形: 利用者の instance でも起きます。次の `Exact` の 8,192 個を `i64` の最大値、0、… `|` 1、-1、0、… とすると、`Array.fold_monoid` はトラップし、`Parallel.fold` は 9223372036854775807 を返します。整数の `Monoids.Sum` は折り返すので、トラップも差もありません。

```text
record Exact { value: i64 }
instance Monoid<Exact> {
    let empty = \() -> Exact { value: 0 }
    fn combine left right = Exact { value: Maybe.get (Int.checked_add left.value right.value) }
}
```

- 見つけ方: `combine` を「値かトラップ」を返す関数として Lean 4 で書き、分子と分母が 6 以下の有理数 3 個の列と 2 通りの分け方をすべて調べました。207,646 通りのうち 11,356 通りで片方だけがトラップし、両方が値を返して値が違うものは 0 通りでした。
  反例の核は [GC30-appendix-model.md](GC30-appendix-model.md) にあります。

## 決定事項

- **D1**（既定案）: `Parallel.fold` の動作と有理数の対応は変えず、仕様の約束を直します。`--report parallel` は、有理数の `Array.fold_monoid` にも並列化の提案を続け、理由の文に「途中の値がトラップしなければ」という条件を書きます。提案は `maybe` で、自動では書き換わらないので、利用者が条件を読んで選べます。
- 採らない案 1: 有理数の提案をやめる。範囲を超えない `MaxOf<r64>`・`MinOf<r64>` を含めて、並列化で速くできる場所が報告に出なくなります。
- 採らない案 2: 有理数の `Monoids.Sum`・`Monoids.Product` を `E1039` で拒否する。仕様が対応すると書いた使い方と、逐次の `Array.fold_monoid` まで使えなくなり、利用者の instance の差は残ります。

## 進め方

1. `docs/language/05-control-and-expressions.md` の「逐次との同一と `Monoid`」のかっこの中を、次の内容に直します。「`combine` が途中の値によってトラップするとき（`r64`・`r128` の `Sum`・`Product`、溢れを検査する instance など）は、`Parallel.fold` と `Array.fold_monoid` の片方だけがトラップすることがあり、どの位置のトラップが報告されるかも未規定」。
   同じ節の表の `fold` の条件に「`combine` がトラップしないこと」を足し、`node scripts/gen-docs.mjs` を実行します。
2. `std/Parallel.tz` の `fold` のコメントと、`tsuzuri-docs/docs/stdlib/sync/parallel.md`・`tsuzuri-docs/docs/stdlib/core/monoid.md`・`tsuzuri-docs/docs/compiler/cli.md` に、同じ条件を書きます。
3. `src/parallel_report.rs` の `REPLACEMENTS` の理由の文を、`the result is the same by the laws of Monoid unless combine traps` に変えます。有理数と利用者の instance の両方に当てはまるので、型による場合分けは足しません。今の文を期待する `tests/parallel_report.rs` の 73 行も直します。仕様の「`--report parallel`」の説明（`docs/language/07-diagnostics.md`）に、`combine` が途中の値でトラップするときは、片方だけがトラップすることがあると書き足します。
4. 回帰テスト: `tests/parallel_report.rs` に、`[Monoids.Sum<r64>]` と `[Monoids.Sum<i64>]` の `Array.fold_monoid` への提案が、どちらも新しい理由の文で出ることを足します。`tests/monoid.rs` に、`Main.tz` の 4 通りの結果を足します。

## 受け入れ条件

- [ ] 仕様・`std/Parallel.tz`・`tsuzuri-docs` に、「トラップすること自体は同じ」という約束が残っていない（`grep -rn 'トラップすること自体は同じ' docs` が 0 件）。
- [ ] `tsuzuri check Main.tz --report parallel` が、`Array.fold_monoid` への提案を、手順 3 の理由の文で出す。`[Monoids.Sum<i64>]` の提案も同じ文になる。
- [ ] `Main.tz` の 4 通りの実行結果は、「現状」の表と同じである（`Parallel.fold` の動作を変えていない）。
- [ ] `cargo nextest run --locked --test suite_concurrency parallel_report::`、`cargo nextest run --locked --test suite_types monoid::`、`node scripts/gen-docs.mjs --check` が通る。

## 対象外

- `Parallel.sum` に有理数を渡したときの `Array.sum` との差。仕様が `Array.sum` との同一を約束するのは整数だけで、`--report parallel` も整数だけを提案する。
- `combine` がトラップしうるかをコンパイラが解析して、提案から除くこと。
