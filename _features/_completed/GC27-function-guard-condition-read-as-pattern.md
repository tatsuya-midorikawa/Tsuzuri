# GC27: 関数ガードの条件に `s.ready` や `String.has_pfx "--" word` を書くと、パターンとして読まれてコンパイルエラーになる

| 項目 | 内容 |
| --- | --- |
| ID | GC27 |
| 分類 | 不具合（正しいプログラムの拒否。パーサーが、関数ガードのアームを条件とパターンのどちらに読むかの判定の誤り） |
| 優先度 | P2（モジュールの関数の呼び出し、`bool` のフィールド、添字、`\|>` という普通の条件が拒否される。値の誤りはなく、`\| _ when 条件 ->` と書けば避けられる） |
| 規模 | S |
| 依存 | GA80 |
| 後続 | [PW19](../_perfs/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 関連 | A08・A24・B04 |
| 親 | [PW19](../_perfs/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正は、GA80 の修正と一緒にソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。大文字の名前に引数を付けた関数ガードのアームは、いつもパターンと読む |
| 影響 | 関数ガード（ラムダ式の `->` か、`fn` の引数の直後に並べる `\|` 節）。`match` のアームは条件を直接書けないので、関係しない。構文解析の判定なので、ターゲットと最適化レベルによらない |
| 主な影響ファイル | `src/parse_control.rs`（`guard_predicate`、`match_arms`）, `src/parser.rs`（`type_tests_end`）, `tests/control.rs`, `docs/language/05-control-and-expressions.md` |
| 再現 | 「現状」を参照 |

## 現状

```text
def kind :: string -> string = \word ->
    | String.has_pfx "--" word -> "option"
    | otherwise -> "word"

def main :: unit -> i32 = \() ->
    do! IO.puts (kind "--help")
    0
```

- 実際の結果: 構文エラーになり、終了コード 1 になります。

```text
$ tsuzuri run Main.tz
./Main.tz:2:22: error[E0002]: expected '->' after the pattern and optional guard
```

- 期待する結果と根拠: `option` を出力するはずです。2 行目を `| _ when String.has_pfx "--" word -> "option"` に変えると、受理されて `option` を出力します。`docs/language/05-control-and-expressions.md` の「関数ガード」は、「Haskell スタイルの純粋な `bool` 条件式によるガードと、`pattern [when condition] -> result` によるパターンマッチングの双方をシームレスに記述可能です」とし、条件の書き方を制限していません。
- 同じ原因のほかの形: どの条件も、`| _ when 条件 ->` と書くと受理されます。`s` は `bool` のフィールド `ready` を持つ record、`is_big` は `bool` を返す関数です。

| 拒否される条件 | 結果 |
| --- | --- |
| `Main.is_big n`、`Char.is_digit c`、`Array.contains 3 xs`、`Maybe.is_some m`、`bs[0]`、`n \|> is_big` | `E0002` `expected '->' after the pattern and optional guard` |
| `s.ready`、`(s.ready)`、`o.inner.ready`、`s.ready when n > 3` | `E1020` `a pattern binding cannot be a qualified name` |
| `(is_big n)`、`(Main.is_big n)` | `E1020` `expressions are only allowed as recognizer arguments; use 'when' for a guard` |
| `if s.ready then true else false`、`(match n with \| 0 -> true \| _ -> false)` | `E0002` `expected a pattern` |

  - `is_big n`、`n > 3`、`(n > 3)`、`s.ready && s.busy`、`s.ready == true`、`not s.ready`、`!s.ready` は、今も条件として受理されます。
  - 逆に、`match` では受理されるパターンが、関数ガードでは条件として読まれる形もあります。引数を取る部分アクティブパターンの `| Flag (k > 3) ->` と `| Above (ref limit) ->` は `E1002` `unknown value 'Flag'`、型注釈の `| (x: Maybe<i64>) ->` は `E0002` `expected the closing delimiter` になります。

- 原因（行番号は HEAD `53d32133` のもの）: `src/parse_control.rs` の `match_arms`（1475 行）は、アームごとに `guard_predicate`（1535 行）を呼び、条件かパターンかを字句の表で決めます。条件とするのは、次のどちらかのときだけです。
  - 小文字で始まる名前の直後に、名前・`(`・リテラルなどが続く（1541〜1564 行）。`String.has_pfx "--" word` は大文字で始まり、`s.ready` は直後が `.` なので当たりません。
  - 最初の `->` か `when` までに、`==`・`!=`・`<`・`<=`・`>`・`>=`・`&&`・`||`・`!`・`ref`・`deref` のどれかがある（1565〜1581 行）。`|>`・`[`・`if` は表にありません。括弧の深さを見ないので、アクティブパターンの引数や型注釈の中の `>`・`ref`・`<` にも当たります。
- 見つけ方: `guard_predicate` を Lean 4 に写し、名前・フィールド・呼び出し・添字・比較など 8 種類の条件と、括弧・ブロック・`not`・`&&`・`||`・`==`・`|>`・`if` の 8 種類の組み合わせを深さ 3 まで並べると、4,680 通りの条件のうち 749 通りがパターンと判定されました。原因は字句の表で、上の説明で足りるので、付録はありません。

## 進め方

1. `guard_predicate` は、字句の表を使わず、アームを `Parser::probe` の上で `pattern(0)` として読んで決めます。次の字句が `->` か `when` なら、パターンです。ただし、次の 2 つは条件です。
   - 読めたパターンが、小文字で始まる名前で終わる修飾名だけのとき（`s.ready`、`(s.ready)`）。パターンの束縛に修飾名は書けないので、受理されるパターンが条件に変わることはありません。
   - 式としてしか読めない `( … )`（`GA80` の修正の後の、パターンとしての読みを持たない `PatternKind::Argument`）が、大文字の名前の引数の外にあるとき（`(is_big n)`、`(n > 3)`）。
2. それ以外は、今と同じ `expression_inner(0, true, true)` で条件として読みます。条件としても読めなければ、先まで読めた方の誤りを報告します。`( … )` の読み方と、読んだ結果を `(` の位置ごとに覚える仕組みは、`GA80` の「追加の調査結果」のものを使います。
   - この修正を試すと、上の表の条件は全部受理され、真になる引数でも偽になる引数でも `| _ when 条件 ->` と同じ値を返しました（`s.ready when n > 3` は受理だけを確かめた）。今受理される 54 通りのアームのうち、拒否に変わったのは D1 の 2 つの形だけです。
   - `type_test_ahead`・`annotation_end`（`src/parse_control.rs`）と `type_tests_end`（`src/parser.rs`）は、使う場所がなくなります。残すと `cargo clippy -- -D warnings` が失敗するので消します。`src/parser.rs` の単体テスト `probes_carry_no_records` の説明からも、`type_test_ahead` を消します。
   - 字句の表に `.`・`[`・`|>` を足す案は選びません。`Maybe.None`（パターン）と `Maybe.is_some m`（条件）のように、同じ字句で始まる両方の形があり、演算子が増えるたびに同じ誤りも起きるためです。
3. `docs/language/05-control-and-expressions.md` の「関数ガード」に、パターンとして読めるアームはパターンになると書き、`node scripts/gen-docs.mjs` を実行します。名前だけの `| ready ->` は変数のパターンで、いつも選ばれることと、`bool` の変数を条件にするときは `| _ when ready ->` と書くことも足します。`tsuzuri-docs/docs/expressions/functions.md` の「関数ガードと where 節」にも同じ説明を足します。
4. 回帰テストは `tests/control.rs` に足します。上の表の条件ごとに、`| 条件 ->` と `| _ when 条件 ->` が同じ値を返すことを、条件が真になる引数と偽になる引数で確かめます。

## 決定事項

- **D1**（既定案）: 大文字の名前に引数を付けたアームは、いつもパターンと読みます。`| Flag (k > 3) ->` と `| Above (ref limit) ->` を、`match` と同じく書けるようになります。設定を `ref` で渡す書き方は、`tsuzuri-docs` のアクティブパターンのページが勧めているものです。代わりに、名前が大文字で始まる関数を条件にした `| Big (n > 3) ->` と `| Huge (ref n) ->` は、今は受理されますが、今の `| Big n ->` と同じ `E1020` になります。`| _ when Big (n > 3) ->` と書けば受理されます。仕様は関数名に `snake_case` を推奨しているので、書き直しが要るプログラムは少ないと見込みます【推定】。
- もう 1 つの案: 大文字の名前の引数に比較や `ref` があるアームは、今と同じく条件と読みます。受理されなくなるプログラムはありませんが、`| Flag (k > 3) ->` は関数ガードでは `E1002` のままで、`match` との違いを仕様に書く必要があります。

## 受け入れ条件

- [x] 上のプログラムが、`tsuzuri run` で `option` を出力する（`tests/control.rs` の `gc27_function_guard_conditions_and_patterns` で検証）。
- [x] 表の「拒否される条件」が全部受理され、`| _ when 条件 ->` と書いたときと同じ値を返す。
- [x] `| Flag (k > 3) ->`、`| Above (ref limit) ->`、`| (x: Maybe<i64>) ->` が、`match` と同じく受理される。
- [x] 今受理される条件が、今と同じ値を返す: `is_big n`、`n > 3`、`(n > 3)`、`s.ready && s.busy`、`s.ready == true`、`not s.ready`、`!s.ready`、`yes ()`（`yes` は `unit -> bool` の関数）、`Some n == m`、`xs.length == 0`、`(n & 1) == 0`、`n > 3 when b`。
- [x] 今受理されるパターンが、今と同じアームを選ぶ: `0`、`value when value < 0`、`(a, b)`、`Some x`、`x :: _`、`[x, ..]`、`:? i64 as n`、`Divisible (k + 1)`、`otherwise`。
- [x] `bool` の引数の名前だけのアーム `| ready ->` は、変数のパターンのままである（今と同じ `W1001` と `W1003` が出る）。
- [x] D1 の既定案では、`| Big (n > 3) ->` が `E1020` になり、`| _ when Big (n > 3) ->` は受理される。
- [ ] `cargo nextest run --locked --test suite_frontend` と `node scripts/gen-docs.mjs --check` が通る（`control::`・`anonymous_union`・`gc27_` 通過。`gen-docs.mjs` は統合ブランチで実行）。

## 対象外

- 名前だけのアーム `| ready ->` を、`bool` の変数の条件として読むこと。仕様の表の変数パターンと区別できません。
- `match` のアームに、`when` なしで条件を書けるようにすること。

## 実装と検証（2026-12-26）

- 実装:
  - `src/parse_control.rs`: 字句走査の `guard_predicate` と不要になった `type_test_ahead`・`annotation_end` を削除し、GA80 のチェックポイント（`take_checkpoint` / `reset_to_checkpoint` / `restore_records` / `restore_checkpoint`）および `pattern_expr_memo` を再利用する `function_guard_arm` を導入。`pattern(0)` が `->` または `when` で終わり、かつ小文字識別子で終わる修飾名単体（`s.ready` 等）および大文字名引数外の式専用丸括弧（`PatternKind::Argument(_, None)`）でない場合のみパターン節とし、それ以外は `expression_inner(0, true, true)` で条件節として解析（両方失敗時は到達位置の遠い診断を返す）。D1 に従い大文字名に引数を付けたアームは常にパターン節。
  - `src/parser.rs`: 未使用となった `type_tests_end` フィールドと関連記述を削除し、`probes_carry_no_records` のコメントを更新（プローブ数は 41 のまま、持ち越し 0）。
  - `tests/control.rs`: `gc27_function_guard_conditions_and_patterns` を追加し、再現表の全条件の `when` 版との値一致、パターン節（`Flag (k > 3)`、`Above (ref limit)`、`(x: Maybe<i64>)`）、`Big (n > 3)` の `E1020`、`| ready ->` の `W1001`・`W1003` を検証。
- 検証コマンドと結果:
  - `cargo fmt --all -- --check`: 成功。
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --all-targets -- -D warnings`: 成功（警告 0 件）。
  - `cargo nextest run --locked --profile ci --lib -E 'test(probes_carry_no_records) | test(nested_active_pattern_match_uses_bounded_probes)'`: 2 件通過。
  - `cargo nextest run --locked --profile ci --test suite_frontend -E 'test(gc27_) | test(control::) | test(anonymous_union)'`: 初回 45/46 通過（新規テストの引数カリー化・`Big` 型注釈・ガード順序の記述ミスを修正後、`test(gc27_)` 1 件通過）。
- 文書:
  - 更新済み（分割章のみ）: `docs/language/05-control-and-expressions.md`。
  - 未実施（統合ブランチで実行）: `node scripts/gen-docs.mjs`、`_features/README.md` 台帳更新、`tsuzuri-docs` 同期（対象: `docs/expressions/functions.md` の「関数ガードと where 節」）。
