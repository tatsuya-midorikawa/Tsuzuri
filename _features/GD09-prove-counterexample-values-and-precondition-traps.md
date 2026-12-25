# GD09: `tsuzuri prove` の反例に値の代わりに `(_ bv42 32)` や `p0` が出て、`@requires` の中のトラップが本体の反例として報告され、満たせない `@requires` でも `proved` になることを文書が説明していない

| 項目 | 内容 |
| --- | --- |
| ID | GD09 |
| 分類 | 不具合（A は診断の文、B は証明の前提の扱い、C は文書の漏れ） |
| 優先度 | P3（A は文だけの誤り。B は、条件の中の呼び出しがトラップしうる `@requires` だけで起き、偽の証明にはならない。C は、書き間違えた条件に利用者が気づけない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW27](../_perfs/PW27-wave27-p3-cli-cache-fmt-fix-lsp-mcp-kg-and-repl.md) |
| 関連 | A21・[GA66](_completed/GA66-prove-smt-contract-div-and-pattern-bind.md)（B は GA66 の欠陥 1 と同じ箇所を直す。「進め方」2 を参照） |
| 親 | [PW27](../_perfs/PW27-wave27-p3-cli-cache-fmt-fix-lsp-mcp-kg-and-repl.md) |
| 状態 | todo |
| 起票 | 2026-12-23（`tsuzuri prove` の手順を写した Lean 4 のモデルと、反例の文と実行結果の比較で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64、z3 5.5.0。「進め方」1 と 2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（A は反例の文を値に直し、B は誤った反例と証明を `unsupported` に変え、C は今の動作の説明を足すだけである） |
| 影響 | `tsuzuri prove` と `--contracts prove` の結果の行と `E1034` の文 |
| 主な影響ファイル | `src/prove.rs`（`render`、`prove_function`）, `tests/prove.rs`, `docs/language/05-control-and-expressions.md` |
| 再現 | 「現状」を参照 |

## 現状

行番号は HEAD `53d32133` のものです。

### A. 反例に SMT-LIB の項と内部の名前が出る

```text
def answer :: i32 -> i32 = \n ->
    @ensures \r -> r > n
    42

def sum :: fix64<2> -> fix64<2> -> fix64<2> = \a b ->
    @ensures \r -> r == a
    a + b

def main :: unit -> i32 = \() -> 0
```

```text
$ tsuzuri prove Main.tz
counterexample Main.answer
counterexample Main.sum
./Main.tz:2:5: error[E1034]: '@ensures \r -> r > n' of 'Main.answer' can fail: Main.answer 42 returns (_ bv42 32)
./Main.tz:6:5: error[E1034]: '@ensures \r -> r == a' of 'Main.sum' can fail: Main.sum p0 p1 returns t0
```

- 期待する結果と根拠: `Main.answer 42 returns 42` と、`Main.sum 0.00 (-0.01) returns (-0.01)` のような具体的な値です（どの反例が出るかはソルバーが決める）。`tsuzuri-docs` の「契約と属性」（`tsuzuri-docs/docs/expressions/contracts-and-attributes.md`）は「反例が存在する場合は具体的な引数と失敗理由を `E1034` で出力します」と書いています。
- 原因: `src/prove.rs` の `render`（331 行）は、値の項の名前をソルバーのモデルから探し、なければ項をそのまま出します。
  - どの経路でも同じ定数を返す結果の項はリテラル `(_ bv42 32)` で、モデルに名前がありません（整数は 345 行、union は 359 行の分岐）。
  - `Type::FixedPoint` の分岐がないので、最後の分岐（395 行）が、モデルに値があっても項の名前を出します。固定小数点の引数は必ず `p0` のように出て、反例の値が分かりません。
- 同じ原因のほかの形: レコードの欄 `Main.Size { w: (-8), h: (_ bv7 32) }`、組の成分 `((_ bv5 32), false)`、ペイロードのない union `(_ bv0 32)`（期待は `Main.Low`）。計算した整数の値は正しく出ます。

### B. `@requires` の中のトラップが本体の反例になり、結果が SMT-LIB の 0 除算の値に左右される

```text
def per :: i32 -> i32 = \n -> 100 / n

def few :: i32 -> i32 = \n ->
    @requires per n > 0
    @ensures \r -> r != 0
    n

def many :: i32 -> i32 = \n ->
    @requires per n < 50
    @ensures \r -> r != 0
    n

def main :: unit -> i32 = \() -> many 0
```

```text
$ tsuzuri prove Main.tz
proved Main.few
counterexample Main.many
./Main.tz:8:5: error[E1034]: 'the body' of 'Main.many' can fail: Main.many 0 traps: integer division by zero
$ tsuzuri run Main.tz
trap: integer division by zero at ./Main.tz:1:31
```

- 期待する結果と根拠: 2 つの関数は、条件の比較の向きだけが違うので、同じ結果になるはずです。しかも、どちらの本体も `n` を返すだけでトラップしないので、本体の反例は誤りです。`n = 0` でトラップするのは `@requires` の評価です。`docs/language/05-control-and-expressions.md` の「契約（`@requires`・`@ensures`）」は、`trap_free` を「`@requires` のもとで本体がトラップしない」と定め、契約の条件に直接書いた除算を `unsupported` にすると定めています。この 2 つに合う結果は、条件を評価できない引数があることを理由にした `unsupported` です（`proved` にする案を選ばない理由は「進め方」2 に書く）。
- 原因: `src/prove.rs` の `prove_function` は、`@requires` の条件の値を前提に加えます（440〜444 行）。しかし、その条件を訳すときに記録したトラップの条件（ソースでは義務 `Obligation`、スクリプトでは `o<k>`）は、本体の義務と同じ `traps`（518 行）に入ります。そのため、前提が真で、どれかの義務が真になる引数が、本体の反例になります。SMT-LIB は 0 除算にも値を決めていて、`bvsdiv 100 0` は -1 です。`few` では `-1 > 0` が偽なので `n = 0` が除かれ、`many` では `-1 < 50` が真なので残ります。
- 同じ原因のほかの形: `assert` で引数を確かめる関数を `@requires` から呼ぶと、`'the body' of 'Main.inverse' can fail: Main.inverse (-1145315744) traps: assertion failed` のような、本体の反例になります（引数の値はソルバーが選ぶ）。`@requires n != 0 && per n < 50` は `proved`、条件に直接書いた除算は仕様のとおり `unsupported (a division in a contract)` です。
- 見つけ方: 証明の手順のモデルで、前提が同じ引数でトラップする 2 つの関数の結果が分かれることを示しました。原因は `bvsdiv` の定義だけで説明できるので、付録はありません。

### C. 満たす引数がない `@requires` でも `proved` になることが、文書に書かれていない

```text
/// `percent` を 0〜100 に限るつもりで、どの引数も満たさない条件を書いた
def discount :: i32 -> i32 -> i32 = \price percent ->
    @requires percent < 0 && percent > 100
    @ensures \r -> r <= price
    price - price * percent / 100

def main :: unit -> i32 = \() -> discount 200 15 - 170
```

- 実際の結果: `tsuzuri prove Main.tz` は、注意を出さずに `proved Main.discount` と出し、終了コード 0 で終わります。正しい条件 `percent >= 0 && percent <= 100` では反例（`Main.discount 536870912 4 returns 558345748`）が出ます。`tsuzuri test Main.tz --contracts test` は、同じ書き間違いを `property gave up: 0 of 100 values were valid after 1000 tries` で知らせます。
- 期待する結果と根拠: 結果は「`@requires` のもとで」という定義のとおりで、変えません。しかし、`docs/language/` にも `tsuzuri-docs` にも説明がなく、`proved` を見た利用者は `@ensures` が成り立つと読みます。A21 の付録（`_features/_completed/A21-appendix.md` の 176 行と 622 行）は、これを文書に書くと決めていましたが、書かれていません。

## 進め方

1. A: `render` で、モデルを引く前にリテラルの項を値として読みます（`(_ bvN w)`・`true`・`false`）。`Bool`・`Integer`・`Union` の 3 つの分岐が同じ関数を使います。`Type::FixedPoint` の分岐を足し、2 の補数の値を 10 のスケール乗で割った 10 進の値を、`Display` と同じ桁数で出します（`fix64<2>` は `1.20`、`fix64<0>` は `6`）。負の値は、整数と同じく括弧で囲みます（`(-1.25)`）。この形は、そのまま関数の引数に書けます。
2. B: `prove_function` で、`@requires` の行ごとに、条件を訳している間に増えた義務を覚えます。`trap_free` を問う前に、義務のある行ごとに「それより前の行がすべて真で、この行の義務のどれかが真になる」引数があるかをソルバーに問います。
   - あれば、関数の結果を `unsupported (a contract condition that can trap)` にし、位置はその行にします。なければ次へ進みます。時間切れとソルバーの誤りは、ほかの問いと同じく `unknown` と `error` にします。
   - 全部の行で「ない」と分かれば、`@requires` の義務は前提のもとで真にならないので、`traps`（518 行）は変えなくても正しい答えになります。
   - 行の順番で結果が変わります。`@requires n != 0` の次に `@requires per n < 50` を書けば `proved`、逆の順に書けば `unsupported` です。実行時も宣言の順に評価するので、逆の順では `n = 0` でトラップします。
   - この規則は、[GA66](_completed/GA66-prove-smt-contract-div-and-pattern-bind.md) の「追加の調査結果」が欠陥 1 のために勧める規則と同じです。先にマージしたほうが実装し、もう一方は回帰テストだけを足します。GA66 の「進め方」1（呼び先の除算もすべて `a division in a contract` で断る）は、正しく `proved` になる `n != 0 && per n < 50` まで `unsupported` に変え、`assert` のトラップを見逃すので選びません。
   - トラップする引数を「`@requires` を満たさない引数」とみなして `proved` にする案も試しました。`few` と `many` は `proved` になりますが、GA66 の受け入れ条件（`helper_div` を `proved` にしない）と両立しないので選びません。
3. C: 仕様の「契約（`@requires`・`@ensures`）」の `tsuzuri prove` の段落に、次の内容を足し、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs` の「契約と属性」の SMT ソルバーの項にも足します。
   - `@requires` の行をすべて真にする引数がない関数は、どの `@ensures` でも `proved` になる。`@requires` の評価がトラップする引数がある関数は `unsupported` になる。
   - 満たす引数があるかは、`tsuzuri test --contracts test` で確かめられる（`property gave up: 0 of 100 values were valid`）。
4. `tests/prove.rs` に、受け入れ条件の A と B を足します。A の固定小数点は、`counterexample_breaks_the_contract_natively` と同じく、反例の文の引数を `main` から渡して実行します。

## 受け入れ条件

- [ ] A: `Main.answer` の文が `returns 42` で終わる。`Main.sum` の文の引数と結果が 10 進の値になり、その引数で `sum` を呼ぶ `main` を `tsuzuri run` すると、`contract ensures failed` でトラップする。「ほかの形」の文にも、`(_ bv`・`p0`・`t0` が出ない。
- [ ] B: `few`・`many`・`assert` で確かめる関数が、どれも `unsupported (a contract condition that can trap)` になる。`@requires n != 0 && per n < 50` の関数と、`@requires n != 0`・`@requires per n < 50` の 2 行に分けた関数は `proved` になる。
- [ ] B: `@requires n != 0 && per n < 50` と本体 `100 / (n - 60)` の関数は、今と同じ `'the body' of 'Main.bad' can fail: Main.bad 60 traps: integer division by zero` の `counterexample` になる。条件に直接書いた除算は `unsupported` のままである。
- [ ] C: 仕様と `tsuzuri-docs` に手順 3 の 2 つの内容があり、`node scripts/gen-docs.mjs --check` が通る。`Main.discount` は `proved` のままである。
- [ ] `cargo nextest run --locked --test suite_types prove::` が通る。

## 対象外

- 前提だけをソルバーに問う 1 問を足して、満たす引数がないときに警告する機能。新しい警告になるので、別に決める。
- `@ensures` と `@old` の中のトラップの報告（今も、実際にトラップする引数を出す）。
