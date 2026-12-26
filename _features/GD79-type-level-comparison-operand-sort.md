# GD79: 型の中の定数式の比較で、`if` を入れ子にすると検査の時間が 1 段ごとに 2 倍になり、`bool` どうしの `<` が受理される

| 項目 | 内容 |
| --- | --- |
| ID | GD79 |
| 分類 | 不具合（型検査。比較の被演算子の型を、`i64` と `bool` の順に試して決める） |
| 優先度 | P3（時間が問題になるのは、比較の左辺の `if` の条件に、同じ形の比較を 20 段ほど重ねたときだけ。違う診断が出ても、入力は拒否されるべきもので、位置は正しい。受理しすぎる `<` も、値は `false < true` の順で決まり、誤ったコードは生成されない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 関連 | A45・A49・GC33・GC24 |
| 親 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 状態 | todo |
| 起票 | 2026-12-23（型の中の定数式を扱う別の 2 つのチケットを書くときに、ソースを読んで見つけた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜3 の修正は、ソースの複製に当てて試した。複製で、`suite_stdlib` の `fixed_arrays`（22 件）と `suite_frontend`（635 件）が通った。GC33 の修正に重ねた複製では、`suite_stdlib`（380 件）が通った。ほかのテストは実行していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。型の中でも、`bool` の `<`・`<=`・`>`・`>=` を `E1005` で拒否する |
| 影響 | `[T; (式)]` や `f::<(式)>` のように、型の中に比較を直接書くプログラム。型検査だけの問題で、バックエンドと最適化レベルには関係しない。名前付きの `const` の初期化式では起きない |
| 主な影響ファイル | `src/const_type_expr.rs`（`resolve_expr_in_type_mode`、`eval_apply`）, `tests/fixed_arrays.rs`, `docs/language/05-control-and-expressions.md` |
| 再現 | 「現状」を参照 |

## 現状

行番号は HEAD `53d32133` のものです。A と B は、同じ分岐の誤りです。

### A. 比較の左辺を 2 回調べる

- 再現プログラム: 次のスクリプトは、比較を `n` 段重ねた `Main.tz` を作ります（`python3 gen.py 22 > Main.tz`）。

```python
import sys
c = 'true'
for _ in range(int(sys.argv[1])):
    c = f'(if {c} then true else false) == true'
print(f'''def main :: unit -> i32 = \\() ->
    let xs: [i64; (if {c} then 1 else 2)] = [7]
    do! IO.puts $"{{xs.length}}"
    0''')
```

- 実際の結果: `tsuzuri check Main.tz` の user 時間は、18 段から先で 1 段ごとに約 2 倍になります。構文の入れ子の上限（128）は 61 段まで受理します。1 段ごとに 2 倍とすると、45 段の検査には 200 日以上かかる計算です（実行では 5 秒で打ち切りました）。

| 段数 | 1 | 14 | 18 | 20 | 21 | 22 |
| --- | --- | --- | --- | --- | --- | --- |
| user 時間（秒） | 0.05 | 0.08 | 0.17 | 0.61 | 1.20 | 2.31 |

- 期待する結果: 検査の時間が、式の大きさにほぼ比例します。同じ条件に `const FLAG: bool = …` と名前を付けて `[i64; (if FLAG then 1 else 2)]` に使うと、60 段でも 0.06 秒です。
- 原因: `src/const_type_expr.rs` の `resolve_expr_in_type_mode` の比較の分岐（784〜819 行）は、左辺を `ExpectedConstSort::I64` で調べ、結果が `Err` なら、理由を見ずに捨てて、左辺を `ExpectedConstSort::Bool` で初めから調べ直します。
  左辺が `if` のとき（828〜862 行）は、条件を `bool` として調べ終えた後、分岐の `true` で初めて `i64` ではないと分かります。調べ直しは、その条件をもう一度調べます。条件の中にも同じ比較があるので、回数は段ごとに 2 倍になります。
- 同じ原因のほかの形: 捨てた `Err` が本当の原因だった場合は、関係のない診断が出ます。また、暗黙のパラメーターの種類が、書いた順序で決まります。`LANES` は `const LANES: i64 = 0`、`pick` は `def pick<const WIDE: bool> :: i64 -> i64` です。

| 式 | 実際 | 期待 |
| --- | --- | --- |
| `pick::<(LANE + 1 == 5)> 7`（`LANE` は書き誤り） | `E1003`（`expected a 'bool' constant expression, found 'i64'`） | `E1002`（`unknown constant 'LANE'; …`） |
| `pick::<(9223372036854775808 == 1)> 7` | `E1003`（`… found an integer literal`） | `E1009`（`integer literal is out of range for 'i64'`） |
| `pick::<(1i32 == 1)> 7` | `E1003`（`… found an integer literal`） | `E1005`（`a constant integer in type position must have type 'i64'`） |
| `pick::<(LANES / 0 == 1)> 7` | `E1003`（`… found 'i64'`） | `E1026`（ゼロ除算） |
| `def g :: [i64; (if B == true then 1 else 2)] -> i64 = \xs -> xs.length` の `g::<true> [1]` | `E1005`（`expected an 'i64' constant expression, found 'bool'`） | 受理。`true == B` と書くと、今も受理される |

`const T: i32 = 3` の `T == 3` は、正しく `E1005` で拒否されますが、メッセージが求める型は、`i64` ではなく `bool` です（`expected a compile-time constant of type 'bool'`）。
最後の行の `B` は、宣言していない名前です。仕様は、このような名前を長さ（`i64`）としてだけ説明しているので、仕様の違反ではなく、同じ意味の 2 つの書き方で受理が変わる不整合です。

### B. `bool` の `<`・`<=`・`>`・`>=` が受理される

- 再現プログラム（`Main.tz`）:

```text
const FLAG: bool = false

def main :: unit -> i32 = \() ->
    let xs: [i64; (if FLAG < true then 1 else 2)] = [7]
    do! IO.puts $"{xs.length}"
    0
```

- 実際の結果: 受理され、`1` を出力します。`(not FLAG) >= false` と、`const F: bool` パラメーターの `F < true` も受理されます。
- 期待する結果と根拠: 拒否されます。`docs/language/01-overview-and-declarations.md` の「多相関数と型クラス」にある組み込みの型クラスの表は、`Ord`（`<`・`<=`・`>`・`>=`）の対象を「全数値型、string、utf8string、char、utf8char。…」と書いていて、`bool` はありません。型の中では違うという文もありません。同じ式を値として書くと（`$"{FLAG < true}"`）、`E1005` の `no instance for Ord<bool>` になります。`tsuzuri-docs/docs/types/primitive-types.md` も、「`false < true` のような順序比較（`Ord<bool>`）は定義されておらず、`E1005` になります」と書いています。
- 原因: 上の分岐は、左辺と右辺が両方 `bool` なら、演算子を見ずに受理します。`eval_apply`（284〜304 行）には、`bool` の大小の計算があります。

- 見つけ方: ソースを読んで見つけ、上のプログラムを実行して確かめました。モデルは使っていないので、付録はありません。

## 決定事項

- **D1**（既定案）: 型の中でも、`bool` の `<`・`<=`・`>`・`>=` を `E1005` で拒否します。同じ演算子の規則が、値と型で 1 つになります。`std/`・`tests/`・`examples/`・`benchmarks/`・`docs/language/` に、この形はありません。今受理されている利用者のプログラムは、`not a && b`（`a < b`）などへの書き換えが要ります。別の案は、受理したままにして「型の中では `false < true`」と仕様に書くことです。A の修正は、どちらの案でも同じです。

## 進め方

1. `src/const_type_expr.rs` に、被演算子の型を構文と宣言だけから決める関数 `operand_sort(expr, module, names) -> Option<ExpectedConstSort>` を足します。式の値は計算しません。

   | 式 | 結果 |
   | --- | --- |
   | 整数リテラル、単項の `-`・`+`・`~~~`、二項の算術・ビット・シフト演算 | `I64` |
   | `true`・`false`、`not`（`x \|> not` を含む）、`&&`・`\|\|`、比較 | `Bool` |
   | 束縛のない `Block` | 中の式の結果 |
   | `if` | `then` の分岐の結果。決まらなければ `else` の分岐の結果。条件は見ない |
   | 名前 | `#?` で始まれば `Bool`、`#` で始まれば `I64`、`names.const_scalar` に値があればその型 |
   | それ以外（暗黙のパラメーター、知らない名前、ほかの型の定数） | `None` |

2. 比較の分岐は、`operand_sort(左辺)`、`operand_sort(右辺)` の順に調べ、どちらも `None` なら `I64` とします。決まった型で、両辺を 1 回ずつ `resolve_expr_in_type_mode` に渡し、`Err` はそのまま返します。
   - `operand_sort` は `if` の条件に入らず、比較で止まるので、1 つの式を何度もたどりません。`if` の条件を調べる形にすると、入れ子の段数の 2 乗の時間がかかります。
   - 分岐の型が違う `if`（`(if FLAG then 1 else true) == 1`）は、`else` の分岐の位置の `E1005` で拒否されます。2 つの辺の型が違う比較の診断（`true == 1` の `E1003`、`1 == true` の `E1005`）は変わりません。
   - 今受理されている比較の値は変わりません。リテラル・定数・`const` パラメーター・`if`・`not`・算術・比較など 23 種類の式を両辺に置いた `==` と `<`（1,058 個）を、修正の前後で比べました。受理されていた 234 個のうち 153 個は同じ値で、残りの 81 個は、すべて D1 が拒否する `bool` の `<` です。
3. D1: 決まった型が `Bool` で、演算子が `==`・`!=` でなければ、比較の位置に `DiagnosticKind::NoInstance`（`E1005`）を出します。型の中では利用者のインスタンスを使わないので、メッセージの後半は「define an instance」ではなく、`no instance for Ord<bool>; compare 'bool' constants with '==' or '!='` にします。この検査は両辺を調べる前にするので、`true < 1` の診断も、`E1003` からこの `E1005` に変わります。`eval_apply` の `bool` の分岐には、`==` と `!=` だけを残します。
4. 同じ分岐を変えるチケットがあります。先に GC33（P2）をマージし、その上でこのチケットを直します。
   - あちらの B は、トラップを `Err` ではなく値として返すので、上の表のゼロ除算の行はあちらだけで直ります。2 回調べる分岐は残るので、A のほかの行、時間、B は直りません。
   - あちらの修正の上に 1〜3 を重ねたコンパイラでも、下の受け入れ条件のプログラムと、あちらの B の表の 4 つの式は、期待どおりになりました。逆の順でマージすると、あちらの B の表の 4 つは、あちらを直すまで `E1026` になります。
   - 名前付きの定数の比較は `fast_eval_expr` が計算します。その `bool` の分岐（1502〜1516 行）は GC24 が消すので、ここでは変えません。
5. `tests/fixed_arrays.rs` の `a49_const_generic_function_specialization_pruning_and_e2e` の「Negative diagnostics」の表に、A の表の上の 4 行と、B の 4 つの演算子を足します。受理される形は、`B == true` と `true == B`、`bool` の `==`・`!=`、61 段の入れ子を、1 つのテストで検査します（61 段の式を `analyze_with_edition` に渡しても、テストのスレッドのスタックは足りました）。時間のしきい値は書きません。2 倍になる規則が戻れば、61 段の検査は終わりません。
6. `docs/language/05-control-and-expressions.md` の「固定長配列 `[T; N]`」に、「型の中の定数式の `<`・`<=`・`>`・`>=` は `i64` だけを比べ、`==`・`!=` は `i64` か `bool` を比べます」と書き、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs/docs/types/primitive-types.md` の「定数式による長さ指定と 64 KiB レイアウト上限」に同じ文を足します。

## 受け入れ条件

- [ ] A のスクリプトの 61 段のプログラムが `tsuzuri check` で受理され、user 時間が 1 秒以内である（修正を試したコンパイラでは、1 段でも 61 段でも 0.1 秒以下）。
- [ ] A の表の 5 行が「期待」の列のとおりになる。`g::<true> [1]` と `g::<false> [1, 2]` は、`B == true` と `true == B` のどちらの書き方でも受理される。
- [ ] `const T: i32 = 3` の `T == 3` の `E1005` が、`expected a compile-time constant of type 'i64'` と表示する。
- [ ] B の再現プログラムと、`<` を `<=`・`>`・`>=` に変えたもの、`(not FLAG) >= false`、`const F: bool` の `F < true` が、比較の位置の `E1005` で拒否される（D1）。
- [ ] `FLAG == true`、`(1 < 2) != FLAG`、`(FLAG |> not) == false`、`N == 1`、`1 == N`（`N` は暗黙の長さパラメーター）、`(if FLAG then 1 else 2) == 1` を型の中に書いたプログラムが、今と同じ値で受理される。
- [ ] `cargo nextest run --locked --test suite_stdlib` と `--test suite_frontend` が通る。

## 対象外

- 型の中の定数式で、選ばれない分岐のトラップや別のモジュールの定数が拒否される問題は [GC33.md](_completed/GC33-type-level-constant-expressions-rejected.md) で直します。
- 名前付きの定数の比較が 64 ビットで計算される問題は [GC24.md](_completed/GC24-type-level-const-comparisons-evaluated-at-64-bits.md) で直します。
- 両辺とも宣言していない名前の比較（`B == C`）は、今と同じく、両方を `i64` とします。`bool` を比べるときは `def g<const B: bool, const C: bool>` と宣言します。
- `bool` に `Ord` のインスタンスを足すことは扱いません。
