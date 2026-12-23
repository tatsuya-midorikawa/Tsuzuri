# GD10: 演算のない関数を何段も呼ぶと、`tsuzuri prove` の翻訳が大きさの上限（`E1017`）で止まらず、14 行のプログラムに CPU 時間で 10 秒近くかかる

| 項目 | 内容 |
| --- | --- |
| ID | GD10 |
| 分類 | 不具合（性能。翻訳の量の上限の数え漏れ） |
| 優先度 | P3（作ったプログラムだけで起き、証明の結果は誤らない。普通の呼び先は演算を含むので、今の上限に早く達する） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | A21 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（`tsuzuri prove` の上限を調べる箇所を読み、数えられない展開を作って見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64、z3 5.5.0。「進め方」1 と 2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（既にある上限 `E1017` を、数え漏れている式とトラップの条件にも当てる） |
| 影響 | `tsuzuri prove` と `--contracts prove`。コードの生成と実行には影響しない |
| 主な影響ファイル | `src/prove_smt.rs`（`translate`、`obligation`）, `src/prove.rs`（`prove_function`）, `tests/prove.rs`, `docs/language/05-control-and-expressions.md` |
| 再現 | 「現状」を参照 |

## 現状

`h1`〜`h7` と `f` が、1 つ下の段の関数を 10 回ずつ呼びます。どの関数も引数をそのまま返します。

```text
private def h0 :: i32 -> i32 = \x -> x
private def h1 :: i32 -> i32 = \x -> h0 (h0 (h0 (h0 (h0 (h0 (h0 (h0 (h0 (h0 x)))))))))
private def h2 :: i32 -> i32 = \x -> h1 (h1 (h1 (h1 (h1 (h1 (h1 (h1 (h1 (h1 x)))))))))
private def h3 :: i32 -> i32 = \x -> h2 (h2 (h2 (h2 (h2 (h2 (h2 (h2 (h2 (h2 x)))))))))
private def h4 :: i32 -> i32 = \x -> h3 (h3 (h3 (h3 (h3 (h3 (h3 (h3 (h3 (h3 x)))))))))
private def h5 :: i32 -> i32 = \x -> h4 (h4 (h4 (h4 (h4 (h4 (h4 (h4 (h4 (h4 x)))))))))
private def h6 :: i32 -> i32 = \x -> h5 (h5 (h5 (h5 (h5 (h5 (h5 (h5 (h5 (h5 x)))))))))
private def h7 :: i32 -> i32 = \x -> h6 (h6 (h6 (h6 (h6 (h6 (h6 (h6 (h6 (h6 x)))))))))

def f :: i32 -> i32 = \x ->
    @ensures \r -> r == x
    h7 (h7 (h7 (h7 (h7 (h7 (h7 (h7 (h7 (h7 x)))))))))

def main :: unit -> i32 = \() -> 0
```

`tsuzuri check Main.tz` は 0.06 秒で終わりますが、`tsuzuri prove Main.tz --prove-timeout 5` は、CPU 時間を 9.64 秒使ってから `proved Main.f` を出します。1 段の呼び出しの数 N を変えた結果は、次のとおりです（負荷の高い計算機で測ったので、z3 を含むユーザー CPU 時間を書く。式の数は、各段の本体の式の数から計算した）。

| N | 翻訳する式の数 | CPU 時間 | 結果 |
| --- | --- | --- | --- |
| 6 | 約 403 万 | 0.35 秒 | `proved` |
| 7 | 約 1,345 万 | 0.72 秒 | `proved` |
| 8 | 約 3,835 万 | 1.79 秒 | `proved` |
| 10 | 約 2 億 2,222 万 | 9.64 秒 | `proved` |
| 12 | 約 9 億 3,814 万 | 41.05 秒 | `proved` |
| 10（`h0` を `\x -> x + 0` に変えた） | 約 21 万 | 0.19 秒 | `error[E1017]: a proof script is limited to 50000 definitions; split the function or its callees` |

- 期待する結果と根拠: 表の最後の行と同じように、翻訳が上限で止まり、`E1017` になることです。A21 の付録（`_features/_completed/A21-appendix.md` の 234 行）は、上限を「台本の定義（`t<N>`・`o<k>`）が 50,000 個を超えたら `E1017`」と決めています。仕様と `tsuzuri-docs` には、この上限の説明がありません。`--prove-timeout` は、`tsuzuri-docs` の「コンパイラオプションと環境変数」が「1 検証あたりのソルバー制限時間」と書くとおり、ソルバーだけの制限です。
- 原因: 行番号は HEAD `53d32133` のものです。`src/prove_smt.rs` の `call`（751 行）は、呼び出しのたびに呼び先の本体を訳し直します。上限 `MAX_DEFINITIONS` を調べるのは、定義 `t<N>` を足す `define`（141 行）だけです。演算のない本体は定義を作らないので、訳した式がいくつになっても上限に達しません。
- 同じ原因のほかの形（式の数は少なく、値の写しが多い）: 上のプログラムの `i32` を `i32` の欄が 100 個あるレコード `R` に変え、`f` の契約と本体を `r == x.f0` と `(h7 (…)).f0` にすると、N = 6 の CPU 時間は 0.35 秒から 3.98 秒に延びます。式の数はほぼ同じ約 403 万ですが、`translate` は変数を読むたびに、100 個の欄の値を写すからです。
- 同じ原因のほかの形（トラップの条件）: トラップの条件の定義 `o<k>` を足す `obligation`（169 行）も、上限を調べません。上のプログラムの `h0` の本体を `assert true` と `x` の 2 行に、`f` の契約の行を `@requires true` に変え、`h7` を除いて `f` から `h6` を呼び（`assert` も 1 段に数えられる）、N を 5 にすると、`o<k>` が 78,125 個、約 4.1 MB のスクリプトがソルバーに渡され、`proved` になります。
- モデルの反例ではないので、付録はありません。

## 進め方

1. `src/prove_smt.rs` の `Translator` に、訳した式の数の欄を足します。すべての式が通る `translate`（349 行）の最初で 1 を足します。変数（`K::Local`）を読むときは、写す組とレコードの成分の個数（入れ子を含む）も、写す前に足します。合計が定数 `MAX_EXPRESSIONS`（既定案は 10,000,000）を超えたら、理由 `a proof that is too large` で止めます。`src/prove.rs` の `prove_function`（464 行）は、この理由も `E1017` にし、文を `a proof is limited to 10000000 expressions after inlining calls; split the function or its callees` にします。
   - この上限を当てたソースの複製では、N = 7・8・10・12 のどれも、約 1.1 秒の CPU 時間で `E1017` になりました（最適化の弱い開発用のビルド。リリースのビルドなら、上の表から約 0.5 秒【推定】）。欄が 100 個のレコードの N = 6 は 0.44 秒で `E1017` になり、成分を数えないと上限に達しません。
   - この上限は、表の最後の行のプログラムが定義の上限に達するまでの約 21 万個の 40 倍以上なので、演算を含む普通の関数には、今の上限が先に効きます。
   - 今 0.72 秒で `proved` になる N = 7（約 1,345 万個）は、`E1017` に変わります。
   - 経過時間で止める案は、同じプログラムの結果が計算機の速さで変わるので選びません。
   - 関数と引数が同じ呼び出しの結果を使い回す案は、この例を速くしますが、トラップの条件は呼び出しの経路ごとに作り直す必要があり、上限も別に要るので選びません。
2. `obligation` の戻り値を `Result<(), Unsupported>` にし、`define` と同じ条件と理由で失敗を返します。呼び出しの 5 か所（482・701・705・813・817 行）に、式の位置と `?` を足します。
3. 仕様の「契約（`@requires`・`@ensures`）」の `tsuzuri prove` の段落に、1 つの関数の証明の上限が定義 50,000 個と式 10,000,000 個（読んだ組とレコードの成分も数える）で、超えると `E1017` になることを足し、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs` の「契約と属性」にも足します。
4. 回帰テストは `tests/prove.rs` に足し、プログラムはテストの中で組み立てます。`E1017` を確かめるテストは、存在しないパスをソルバーとして渡します（ソルバーが起動されれば、`E1017` の代わりに `cannot execute` の誤りが出る）。`proved` を確かめるテストは、`unsat` を返す偽のソルバー（`fake`）を使います。時間の上限は、CI の計算機で結果が変わるので、テストに入れません。

## 受け入れ条件

- [ ] N = 10 と N = 12 のプログラムで、`TSUZURI_SMT=/nonexistent/solver tsuzuri prove Main.tz` が手順 1 の文の `E1017` を出し、終了コード 1 で終わる。`tsuzuri check Main.tz --contracts prove` でも同じ `E1017` になる。
- [ ] 欄が 100 個のレコードを渡す「ほかの形」のプログラムは、N = 6 で手順 1 の `E1017`、N = 4 で `proved` になる。
- [ ] N = 6 のプログラムは `proved` のままで、`h0` を `\x -> x + 0` に変えた N = 10 は、今と同じ `a proof script is limited to 50000 definitions` の `E1017` のままである。
- [ ] 「ほかの形」の `assert` のプログラムは、N = 5（78,125 個）で `a proof script is limited to 50000 definitions` の `E1017`、N = 3（2,187 個）で `proved` になる。
- [ ] 仕様と `tsuzuri-docs` に 2 つの上限があり、`node scripts/gen-docs.mjs --check` が通る。
- [ ] `cargo nextest run --locked --test suite_types prove::` が通る。

## 対象外

- 展開の深さの上限（8）と、定義の上限（50,000 個）の変更。
- `--prove-timeout` を翻訳の時間にも使う変更。
