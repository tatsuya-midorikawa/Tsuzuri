# W38: トップレベルの `do`（`!` なし）を含むコードで、最後の式に場違いな `E1003` が出る

| 項目 | 内容 |
| --- | --- |
| ID | W38 |
| 優先度 | P3（回避策はある: 裸の `do` を外して `Debug.print "x"` と書く。スクリプトの形で、途中の表示に `do Debug.print ...` を書き、最後に値を置くと当たる） |
| 規模 | S |
| 依存 | – |
| 後続 | [W43](W43-plain-do-in-lambda-returns-unit.md)（このチケットの `entry_value` を `last_value` に改め、結果の型の注釈がないラムダ・ブロックに同じ規則を広げる） |
| 状態 | done（2026-12-03） |
| 起票 | 2026-11-22（D-63。W01〜W37 の起票中に見つけ、利用者の依頼「リスクについては修正が必要なものは修正用チケットを、改善が必要なものはあなたが考える中で最も良いと考えられる方法での改善チケットを作成して」に当たるので起票。HEAD `fa40eede` で確認） |
| 承認 | 不要（文書の規則「裸の `do expr` は `unit` の通常式です」（`computation-expressions.md` の「所有権」の末尾）と「最後の式が表示されます」（`io.md` の「終了コードとトップレベルの表示」）に実装を合わせる修正。今 `E1003` で拒否しているプログラムの一部を受け入れるだけで、受け入れていたプログラムの意味・IR・診断は変えない。台帳は [GUIDE D-63](GUIDE.md#d-63-tsuzuri-だけで-win32-のアプリを書くe12-d13-の狭い改訂w01w30)） |
| 手本にする既存実装 | `src/computation.rs` の `Checker::implicit_root` の `let Some(builder) = builder else` の `[Return]` の腕（ビルダーの無い本体の最後の値を `expected` で検査する）、`Checker::direct_root`・`Checker::implicit_prefix`（`#[inline(never)]` で `implicit_root` のフレームから出す補助） |
| 主な影響ファイル | `src/computation.rs`（`Checker::implicit_root`、新しい `Checker::entry_value`）、`tests/computations.rs`、`tests/computations.mjs`、`spec/rules/CTL.md`、`tests/conformance/CTL/`、`_tsuzuri/language-reference/computation-expressions/computation-expressions.md`、`_tsuzuri/language-reference/built-in-types-and-modules/io.md`、`docs/language.md` |

## 実装者向け早見

- 範囲: 式で終わるトップレベルのコード（`$implicit.root.$entry`）のうち、計算の文が裸の `do` だけで、`let!`・`do!` などの束縛が無いもの。0 桁目の裸の `do` がトップレベル全体を計算にする（`src/parser.rs` の `implicit_computation_ahead`）。
- 原因: `Checker::implicit_prefix` は、束縛の無い本体の文をすべて取り、最後の式の文も `_: unit` の束縛として検査する。`implicit_root` の `[] => ()` の腕が、入口の値を `()` にする。最後の式が `unit` でなければ `E1003` になる。整数リテラルの型なら、位置は `let` の右辺のリテラルになる。
- 直し方: `$entry` では、最後の文を `implicit_prefix` に渡さない。束縛が見つからなければ、新しい `Checker::entry_value` で最後の式を期待する型なしで検査する。型が `unit`・`Type::Error`・数値リテラルでない未定の型なら、今と同じ「`_: unit` の束縛と `()`」の形にする。それ以外なら、その値を入口の値にする。
- 最初に読む: `Checker::implicit_root` の `if builder.is_none()` の枝と `let Some(builder) = builder else` の match → `Checker::implicit_prefix` → `direct_entry`。最初に書くテストは `tests/computations.rs` の `entry_value_after_bare_do_statements`。
- 触ってはいけない: `unit` で終わる形の IR（「現状」の IR の比較）、ビルダーで組み立てる計算、`implicit_prefix` の今の呼び出し（`$entry` 以外）。
- 完了の見分け方: 次のプログラムの `tsuzuri run` が、標準出力に `0`、標準エラーに `x` を出して終了コード 0 で終わる（native の `-O0`・`-O3`）。

```tsuzuri
let mut n = 0
do Debug.print "x"
n
```

## 目的

文書は、裸の `do expr` を「`unit` の通常式」と定め、`do!` とは別だとしている。`main` の無いトップレベルのコードでは「最後の式が表示されます」。したがって、上のプログラムは `do` の無い同じコード（`Debug.print "x"` の行）と同じく `0` を表示するはずである。ところが実装は、裸の `do` があるだけで最後の式を `unit` の文として検査する。そして、関係の無い位置（`let mut n = 0` の `0`）に `E1003` を出す。

式で終わるトップレベルのコードで、裸の `do` の有無が最後の式の扱いを変えないようにする。

## 着手条件と停止条件

### 着手条件

- `node scripts/repo-kb.mjs brief W38`。「現状」の表を HEAD で繰り返し、同じ結果になることを確かめる。食い違えば、このチケットを直してから始める。
- [W31](W31-top-level-loop-before-do.md) と [W02](W02-break-in-do-function.md) が `main` に入っているかを確かめる（「W31・W02 との関係」）。入っていれば、その上に作る。

### 停止条件

- **S1** 修正の後、今受け入れているプログラムのどれかで IR か診断が 1 byte でも変わる。対象は `tests/fixtures`・`examples`・`tests/conformance`・std の例と、「現状」の c・s・p・p2、[W43](W43-plain-do-in-lambda-returns-unit.md) の「現状」の t1 である。とくに、最後の式を期待する型なしで検査することで、`unit` で終わる形の型付きの木が変わる場合。
- **S2** ビルダーで組み立てる計算（「現状」の b・j）の診断の文・kind・位置が変わる。
- **S3** GUIDE-LITE §9 の共通の条件。

## 現状（HEAD `fa40eede` で確認）

`target/debug/tsuzuri.exe check`（実行は同梱の MinGW の `TSUZURI_CLANG` で `run`）で確かめた。作業は `target/scratch/w-w38w40/` で行い、確認後に消した。行は `/` で区切って書く。

| # | トップレベルのコード | 今の結果 |
| --- | --- | --- |
| a | `let mut n = 0` / `do Debug.print "x"` / `n` | `1:13: error[E1003]: expected an integer, found unit`（`0` を指す） |
| e | `let n = 5` / `do Debug.print "x"` / `n` | `1:9` の `E1003`（`5` を指す） |
| f | `let n: i64 = 5` / `do Debug.print "x"` / `n` | `3:1: error[E1003]: expected unit, found i64` |
| g | `do Debug.print "x"` / `"s"` | `2:1` の `E1003`（`expected unit, found string`） |
| r | `do Debug.print "x"` / `IO.writeln "y"` | `2:1` の `E1003`（`expected unit, found IO<unit>`） |
| d | `let mut n = 0` / `Debug.print "x"` / `n`（`do` なし） | 受け入れる。`run` は標準出力 `0`、標準エラー `x` |
| c・p2 | c: `let mut n = 0` / `do Debug.print "x"`、p2: `do Debug.print "x"` / `do Debug.print "y"` | 受け入れる（c は `W1001` だけ） |
| s | `let xs = [1, 2]` / `do Debug.print "x"` / `Debug.print "y"` | 受け入れる |
| p | `do Debug.print "x"` / `unreachable ()` | 受け入れる（最後を `unit` として検査する）。`do` の無い同じコードは `2:1` の `E1015`（ambiguous polymorphic use） |
| k | `let mut n = 0` / `do! IO.writeln "x"` / `n` | 受け入れる（ビルダーが `IO` の直接実行） |
| b | `let mut n = 0` / `let! s = Maybe.Some 0` / `let! x = Maybe.Some n` / `x` | `1:13` の `E1003`（`expected an integer, found unit`） |
| j | `let n: i64 = 5` / `let! x = Maybe.Some n` / `x` | `3:1: error[E1003]: expected unit, found i64` |

- `do` の無い形（d・`Debug.print "x"` / `"s"`・`Debug.print "x"` / `IO.writeln "y"`・`let n = 5` / `Debug.print "x"` / `n`）を `run` すると、それぞれ `0`・`s`・`y`・`5` を標準出力に出し、終了コード 0。IR の比較（`build --emit llvm -O1`、native と `--target wasm32`）: c と、`do` を外した `let mut n = 0` / `Debug.print "x"` は違う。`do` のある形は `alloca i8` に最後の値を置いて `ret i8 0` を返し、無い形は `ret i8 %v4` を返す。s と p2 も、`do` を外した形と同じように違う。したがって、`unit` で終わる形は今の型付きの木（`_: unit` の束縛と `()`）を保たなければ、IR が変わる。

### 原因（コード）

- 構文と入口: `src/parser.rs` の `computation_statement` は、裸の `do expr` を `ComputationStatementKind::Expression(expr)` にする（3680 行目付近。`do` の無い式の文と区別がない）。0 桁目の `do` は `implicit_computation_ahead` を真にし、トップレベル全体を `$implicit` の計算にする。`src/check.rs` の `check_modules_collect` では、`computation::direct_entry` が、最後の文が式の計算を `$implicit.root.$entry` に変え（9534 行目付近）、`checker.expression(&expression, None)` の `body.ty` を入口の結果型にする。
- `src/computation.rs` の `Checker::implicit_root`: `$entry` は期待する型を持たず、`builder` は `None`。そのため `implicit_prefix(body, ..)` に進む。`implicit_prefix` は `Let(_, false)`・`Expression`・`let rec` の組を取り、`Expression` は `annotation: unit` の `_` の束縛として検査する。束縛の無い本体では最後の文まで取る。残りが空になるので、`let Some(builder) = builder else` の `[] => Unit` の腕が入口の値を `()` にする。
- 位置が `0` になる理由: `let mut n = 0` の `n` は数値リテラルの開いた型を持つ。`_: unit` との単一化は成功し、`Integer` の制約が残る。`src/polymorph.rs` の `Checker::finish` が最後に制約を検査し、`integer_literals` の枝がリテラルの位置で `expected an integer, found unit` を出す。f のように型が具体なら、位置は最後の式になる。
- b・j（ビルダーで組み立てる計算が式で終わる形）の拒否は文書どおりである（`computation-expressions.md` の表「末尾の通常式 … 通常式は `unit` に限り … 暗黙の `return` はない」）。b の位置がリテラルになる理由は上と同じ制約の検査で、通常のコードでも起きる（`def main` の中の `let n = 0` / `n` / `0` も `2:13` の `E1003`）。このチケットの原因（裸の `do` が最後の式を `unit` にすること）とは別である（「対象外」）。

## 仕様

1. 式で終わるトップレベルのコードで、束縛（`let!`・`do!`・`match!`・`return!`・`and!`）が無く、最後の文より前の文がすべて `implicit_prefix` の取る文（`let`・`let rec` の組・式の文。裸の `do` を含む）のとき、最後の式を入口の値にする。表示と終了コードは、`do` の無い同じコードと同じ規則（`io.md` の「終了コードとトップレベルの表示」）に従う。
2. ただし、最後の式の型が `unit`、`Type::Error`、または数値リテラルでない未定の型のときは、今と同じく `unit` の文として扱い、入口の値は `()` にする。これで c・s・p2 の IR と、p の受け入れが変わらない。p だけは `do` の無い同じコード（`E1015`）と結果が違うまま残る（D2）。
3. 次は今と同じ: 束縛のあるトップレベルのコード（k・b・j）、`do!`・`return` で終わるトップレベルのコード、評価の順序（文は書いた順、最後の式はその後）、受け入れていたプログラムの意味・IR・診断。ビルダーで組み立てる計算の末尾の通常式は、今どおり `unit` に限る（暗黙の `return` はない）。
4. 結果: a・e・f・g・r を受け入れ、それぞれ `0`・`5`・`5`・`s` を表示し、r は `IO.writeln "y"` を 1 回実行する。標準エラーには `x` が出る。

## 設計

### 着手時の再検討（2026-12-03、HEAD `42adf7c3`）

「現状」の表は HEAD でも同じ結果だった。起票時（`fa40eede`）の設計との食い違いは 2 点で、次のとおり改めた。

- **W31 は `main` に入っている**: `implicit_prefix` は第 3 引数 `direct_controls` を持つ。1 回目の呼び出しは `false` のまま呼ぶ。
- **最後の式を期待する型なし（`None`）で検査する起票時の設計は、S1 に当たる**（実測）: 「落とし穴」の t1（最後の `match` の腕が裸の `do` を含む `unit` の本体）の IR が native と wasm32 の両方で変わり、
  腕が `do! IO.writeln "t"` の形（今は受け入れる）が `E1003` で拒否に変わった。腕の暗黙の本体が `unit` を期待されなくなり、直接実行（`direct_root`）から素の `$implicit` の経路へ移るためである。
  そこで、[W43](W43-plain-do-in-lambda-returns-unit.md) の設計にあったヒントの推論変数をこのチケットで入れた（W43 の「前提とする他チケットのインターフェース」が想定していた形）。
  最後の式は新しい推論変数（ヒント）を期待する型にして検査し、`direct_context` はヒントを期待する入れ子の暗黙の本体を直接実行にする。影響ファイルに `src/check.rs`・`src/check/checker_expr.rs`（欄 `last_value_hints` と初期化）が加わる。

### 実装した形

`Checker`（`src/check.rs`）に欄 `last_value_hints: Vec<Type>`（`entry_value` が検査中の最後の式のヒント）を足す。`src/computation.rs` の `Checker::direct_context` は、`resolve` した期待する型が `Type::Infer` のとき、`last_value_hints` のどれかを `resolve` した型と等しいかを返す（以前は常に偽）。

`Checker::implicit_root` の `if builder.is_none()` の枝（`remaining` はすでに `body` の複製なので、複製は増やさない）:

```rust
// W38: the last statement of top-level code that ends in an expression is the entry's
// value, so the prefix stops before it.
let last = if entry { remaining.statements.pop() } else { None };
let count = self.implicit_prefix(&remaining, &mut prefix, false)?;
remaining.statements.extend(last);
remaining.statements.drain(..count);
```

`let Some(builder) = builder else` の match の `[Return]` の腕の後に、`[ComputationStatement { kind: ComputationStatementKind::Expression(value), span }] if entry => return self.entry_value(prefix, value, *span, body.span, expected)` の腕を足す。

```rust
#[inline(never)]
fn entry_value(&mut self, mut prefix: Vec<(Local, TypedExpr)>, value: &Expr, statement: Span,
               body: Span, expected: Option<&Type>) -> Result<TypedExpr, Diagnostic> {
    let hint = self.inference.fresh();
    self.last_value_hints.push(hint.clone());
    let checked = self.expression(value, Some(&hint));
    self.last_value_hints.pop();
    let checked = checked?;
    let ty = self.inference.resolve(&checked.ty);
    let unit = matches!(ty, Type::Unit | Type::Error)
        || (matches!(ty, Type::Infer(_)) && !self.inference.is_numeric_literal(&ty));
    if !unit {
        if let Some(expected) = expected {
            self.same(&checked.ty, expected, value.span)?;
        }
        return Ok(typed_block(prefix, checked, body));
    }
    self.same(&checked.ty, &Type::Unit, statement)?;
    let local = self.bind(&ident("_", statement), checked.ty.clone(), false);
    prefix.push((local, checked));
    let result = self.expression(&make(ExprKind::Unit, body, 1)?, expected)?;
    Ok(typed_block(prefix, result, body))
}
```

- `implicit_prefix` の署名は変えない。束縛があれば `implicit_prefix` は最後の文より前で止まるので、最後の文を外しても今と同じ数を返す。新しい腕に届くのは残りが最後の式の文 1 つのときだけで、仕様 1 の形と一致する。
- `unit` の形の手順（式の検査 → `_` の束縛 → `()` の検査）は、以前の `implicit_prefix` の最後の 1 回と `[]` の腕と同じ順である。違いは 2 つだけ。(a) 式を `Some(&Type::Unit)` ではなくヒントで検査し、後で `same` で `unit` にそろえる。(b) `annotation(unit)` を呼ばない（`unit` の注釈は制約も局所の番号も作らない）。
- ヒントが `unit` と同じ経路を保つ理由: `unit` と未定の変数で答えが変わる判定は `direct_context` だけである。`if`・`match`・ブロックは期待する型を下へ渡すので、以前 `unit` を受け取っていた入れ子の本体は、代わりにヒントを受け取って同じく直接実行に進む。IR が同じことは、手順 1 の比較で確かめた（S1）。
- 最後の式が値になる形でも、腕や枝の暗黙の本体は同じ規則で直接実行になる（最後の `match` の腕が `do Debug.print "some"` / `v` の形は、腕の値 `v` を入口の値にする）。

### レビューで改めた点（PR #186 の 1 往復目）

- **`do expr` と書いた最後の文は値にしない**: 構文解析器は `do expr` と `expr` をどちらも `ComputationStatementKind::Expression` にするので、上の形のままでは `do 42`・`do IO.writeln "y"` で終わるコード（以前は `E1003`）が値として受け入れられた。`ComputationStatement` に欄 `do_keyword: bool` を足し（`src/syntax.rs`・`src/parser.rs`・`src/syntax_codec.rs`、`FRONTEND_FORMAT` は 40 → 41）、`implicit_root` は最後の文が `do_keyword` のとき外さない（`entry_value` の腕のパターンも `do_keyword: false`）。その文は以前と同じく `implicit_prefix` が `unit` の文として検査する。
- **`unit` を作るビルダーがあるプロジェクトの腕の本体**: 結果が `unit` の操作（`def Zero :: unit` など）を持つ `.tc` があると、`unit` を期待する暗黙の本体は以前そのビルダーが組み立てていた（`implicit_candidates(unit)` が空でない）。ヒントを直接実行にすると、その `Zero` の呼び出しが消え、腕の `let!` が `IO.run` の引数になって拒否された（S1。実測で確認）。`check_implicit` の先頭の `Checker::keep_unit_context` が、ヒントを期待する素の `$implicit` の本体で `implicit_candidates(unit)` が空でないとき、ヒントを `unit` に解く。その後は以前と同じ経路で、IR も一致する。
- **入れ子の本体が `do expr` で終わる形**（2 往復目）: 最後の式がブロック `{ do 42i32 }` や、`do 42` で終わる `match` の腕だと、ヒントを期待する本体が直接実行（`direct_root`）になり、`direct_block` が最後の文を `do` と書いたかどうかによらず値にするので、以前の `E1003` が消えて受け入れられた（実測で確認）。`keep_unit_context` は、ヒントを期待する本体の最後の文が `do_keyword` のときもヒントを `unit` に解く（位置はその文）。その後は以前と同じく `unit` の本体として検査され、`E1003` の文言と位置は修正前と同じになる。値の腕の後の腕が `do 42` で終わる形も `E1003` のままである。期待する型が決まった直接実行の本体（`def main :: unit -> i32` の本体が `do 42` で終わる形）が修正前から受け入れられていることは、このチケットの外の既存の不具合で、[W45](../W45-direct-body-accepts-do-with-value.md) に起票した。
- **値の位置の判定を構文にした**（3 往復目）: 2 往復目の形（ヒントを期待する本体だけを `unit` に戻す）は、先の腕が `0i32` のような具体的な型でヒントを解いた後の腕（`| true -> 0i32 | false -> { do 42i32 }`）と、入れ子の本体の最後の `if` の文の枝（`{ do Debug.print "inner"; if true then do 42i32 else do 0i32 }`。直接実行の下げ方が作る `$direct` の本体）で、`do` のオペランドの検査をすり抜けた（どちらも修正前は `E1003`。実測で確認）。`keep_unit_context` の `do` の条件をやめ、`value_ends_in_do(value)` が最後の式の値の位置（`if` の枝、`match`・`select`・`try` の腕、ブロックの結果、計算の本体の最後の文とその `if`・`if let`・`match!` の枝）を構文でたどる。どれかの本体が `do_keyword` の文で終われば、`entry_value` はヒントを作らず最後の式を `unit` で検査する（修正前と同じ `unit` の文）。上の 2 形と 2 往復目の形は、`E1003` の文言と位置が修正前と一致する。たどる位置を広く取っても、結果は修正前の検査に戻るだけなので、受け入れていたプログラムは変わらない。
- **腕の順序**: 最後の `match` の先の腕が `IO<unit>` などビルダーの型の値だと、後の腕の本体は期待する型からそのビルダーの計算になる（文書の選定規則 1。裸の `do` が無い同じコードでも同じ）。その本体が通常式で終われば `E1003` で、本体を先の腕に書いた順序だけが値になる。修正前はどちらの順序も `E1003` だったので、受け入れていたプログラムは変わらない。値の位置を型によらず直接実行にすると、期待する型でビルダーを選ぶ規則と、`do!` を遅延させる計算の意味が変わるので、このチケットでは変えない（テストで両方の順序を固定した）。

### 採らない案

- **裸の `do` では計算にしない（`implicit_computation_ahead` で `do!` だけを数える）**: c・s・p2 が通常のブロックになり、IR が変わる（「現状」の IR の比較）。ほかのブロックの裸の `do` の扱いも変わる。
- **最後の式を常に入口の値にする、または `direct_root` に送る**（W31 の D4 と同じ経路。`direct_block` は最後の式をブロックの値にする）: c・s・p2 の IR が変わり、前者は p を `E1015` にする（受け入れていたプログラムを壊す）。
- **位置だけを最後の式に直す**: 文書の規則（裸の `do` は通常の `unit` 式、最後の式は表示される）と食い違いが残る。

## 前提とする他チケットのインターフェース

- なし。

### W31・W02 との関係

- [W02](W02-break-in-do-function.md) が変えるのは、`check_implicit` と `implicit_root` の先頭の判定（`runs_directly`）である。このチケットの行とは重ならず、意味も独立している（`$entry` の `normal_loop_depth` は 0 のまま）。
- [W31](W31-top-level-loop-before-do.md) は、`implicit_prefix` に `direct_controls` を足し、`if builder.is_none()` の枝に 2 回目の呼び出しと `assumed_direct` を足す。このチケットは同じ枝の 1 回目の呼び出しを変えるので、テキストは衝突する。
- 意味の上の関係: W31 の `direct_controls` の規則 (b)「最後の文は取らない」と、このチケットの `head` は、同じ規則（`$entry` の最後の文は入口の値）を別の呼び出しに当てる。両方が入った後は、`while` などの制御の文の後に裸の `do` と最後の式がある形は W31 の D4（`direct_root`）、制御の文の無い形はこのチケットの `entry_value` に進む。
- 推奨の順: W02 → W31 → W38（優先度の順）。後から入る方の PR が、組み合わせの形（`let mut n = 0` / `while n < 3 do n = n + 1` / `do Debug.print "x"` / `n` は W31 の経路、a はこのチケットの経路）をテストに足す。W31 の「対象外」の行（「素の `do` を含み束縛の無いトップレベルの計算の、最後の式」）と落とし穴の HEAD の注記は、このチケットを指す。

## 他チケットへ提供するインターフェース

- なし。W06・W12 などのスクリプトの形の例は、`do Debug.print ...` の後に値を置いてよい。

## 実装手順

1. **変更**: ブランチ `fix/w38-entry-value-after-bare-do`。基準の記録だけ。
   **内容**: 着手条件を確かめる。HEAD のコンパイラで、`tests/fixtures`・`examples` の `Main.tz` と、「現状」の c・s・p・p2、W43 の t1（落とし穴）を `--emit llvm -O1`（native と `--target wasm32`）にする。その結果を `check --json` の結果と一緒に `target/scratch/w38/before/` へ保存する。テスト計画の `do!` で終わる形の `check` の結果も記録する。
   **確認**: 保存した数を控える。
2. **変更**: `tests/computations.rs` に新しいテスト（テスト計画）を先に書く。
   **確認**: `cargo test --locked --test computations entry_value_after_bare_do` が `running 1 test` で失敗する。
3. **変更**: `src/computation.rs`（設計）。
   **確認**: 手順 2 のテストが通る。T0。`cargo test --locked --test computations` と `--test specs` の全件。手順 1 の IR と `check --json` が `cmp` で一致する（S1）。
4. **変更**: E2E（`tests/computations.mjs`）と適合性テスト（`spec/rules/CTL.md`・`tests/conformance/CTL/`）。
   **確認**: `node tests/computations.mjs target/debug/tsuzuri`。`node scripts/conformance.mjs target/debug/tsuzuri --rule CTL-0NN`（番号は着手時の次の番号）。
5. **変更**: 文書（下）。
   **確認**: 変更したページの `node scripts/check-docs.mjs`、`node scripts/check-spec.mjs --require-markers`、`node scripts/gen-docs.mjs --check`。T1、T2。`target/scratch/w38/` を消す。

## テスト計画

### Rust（`tests/computations.rs`）

`entry_value_after_bare_do_statements`: 既存の `accepts`（利用者のビルダーの `.tc` を置いたプロジェクトで解析し、native と wasm32 の IR を作って決定的であることを見る）と `rejects`。

- 受け入れる: a・e・f・g・r。`let rec even … and odd …` の組・`do Debug.print "x"`・`even 4` の順の形（今は `4:1` の `expected unit, found bool`）。
- 今と同じに受け入れる: c・s・p2・p・d・k と、`let n = 0` / `do if n == 0 then Debug.print "zero"` / `do Debug.print "x"`。c と p2 は、入口の結果型が `unit` であることも確かめる（`analyze_modules` の結果の `functions[entry]` の `signature.result`）。
- 拒否する（今と同じ）: b と j は `E1003`（コードだけを固定する。b の位置は「対象外」）。`do!` で終わるトップレベルのコード（`let mut n = 0` / `do Debug.print "x"` / `do! IO.writeln "y"`）は今と同じ結果（起票時には測っていないので、HEAD の結果を手順 1 で記録して固定する）。

### E2E（`tests/computations.mjs`）

一時プロジェクトを `tsuzuri run` で `-O0` と `-O3` の両方で動かす。期待値は手で書く（GUIDE-LITE §2 規則 10）。

| 内容 | 期待 |
| --- | --- |
| a | 標準出力 `0\n`、標準エラーに `x`、終了コード 0 |
| g | 標準出力 `s\n` |
| r | 標準出力 `y\n`（`IO` を 1 回実行） |

### 適合性テスト

- `spec/rules/CTL.md` に次の番号の規則を足す。文: 「In top-level code that ends in an expression, bare `do expr` statements MUST NOT change the value that the code prints.」
- `tests/conformance/CTL/CTL-0NN-bare-do-keeps-entry-value.tz`（`let n = 41` / `do Debug.print "x"` / `n + 1`。`// expect: stdout "42\n"`）。文書の規則の文（`computation-expressions.md` の裸の `do` の文）の直前に `<!-- rule: CTL-0NN -->` を置く。

## ドキュメント

- `_tsuzuri/language-reference/computation-expressions/computation-expressions.md` の「裸の `do expr` は `unit` の通常式です」（386 行目付近）に 1 文足す: トップレベルのコードに裸の `do` があっても、`let!`・`do!` が無ければ、最後の式は `do` が無いときと同じく表示される。`run=42` の例（適合性テストと同じプログラム）を 1 つ足す。
- `_tsuzuri/language-reference/built-in-types-and-modules/io.md` の「終了コードとトップレベルの表示」（229 行目付近）の箇条に同じ 1 文。
- `docs/language.md` の「ビルダーによるモナド合成を必要とせず…」（2499 行目付近）に、トップレベルの裸の `do` の後の最後の式の扱いを 1 文足す。README と `compiler/diagnostics.md`（`E1003` の kind を足さない）は変えない。

## 受け入れ条件

- [x] a・e・f・g・r が受け入れられ、仕様 4 のとおり表示する（`-O0`・`-O3`）。
- [x] c・s・p2・p・d・k を今と同じに受け入れ、b・j は今と同じ `E1003`。
- [x] 今受け入れているプログラム（`tests/fixtures`・`examples` のすべての `Main.tz` と c・s・p・p2・t1）の IR と `check --json` が、native と wasm32 で 1 byte も変わらない（手順 1 との比較）。
- [x] `tests/computations.rs` の新しいテストと、`tests/computations.rs`・`tests/specs.rs` の既存の全件、`node tests/computations.mjs target/debug/tsuzuri` が通る。（`tests/computations.mjs` の全体は PR #186 の CI の `suites` で確認）
- [x] 適合性テスト、`check-spec --require-markers`、変更した全ページの `check-docs`、T2 が通る。

## 落とし穴

- **`unit` の形と開いた型**: 型が `unit` なら必ず `_` の束縛と `()` にする（ブロックの値にすると c・s・p2 の IR が変わる）。`unreachable ()` のような開いた型を値にすると p が `E1015` になるが、数値リテラル（`is_numeric_literal`）は値にしないと a・e が直らない。
- **2 回検査しない**: 最後の式は 1 回だけ検査する（`Checker` は複製できない）。型を見てから形を選ぶ。
- **最後の `match` の腕の裸の `do`**: トップレベルの `let c = Maybe.Some 3` / `do Debug.print "x"` / `match c with`（腕が裸の `do` を含む `unit` の本体。[W43](W43-plain-do-in-lambda-returns-unit.md) の「現状」の t1）は今受け入れられ、`match` を `unit` で検査するので腕は `direct_root` に進む。最後の式を期待する型なしで検査すると腕が素の `$implicit` の経路に進み、IR が変わりうる（W43 の s1・s2 の比較）。手順 1 の集合と S1 の対象に t1 を入れてあるので、変わるなら止めて報告する（W43 の D2 のヒントの推論変数が直し方の案）。
- **`$entry` だけ**: `head` は `$entry` のときだけ使う。結果型の無いラムダやブロックの暗黙の計算に広げない（「対象外」。[W43](W43-plain-do-in-lambda-returns-unit.md) が広げる）。

## 対象外

- **結果型の無いラムダ・ブロックの、同じ形**: `def main` の中の `let f = \() ->` の本体が `let n = 5` / `do Debug.print "x"` / `n` の形だと、`f` は `unit` を返す。そのため `f () as i32` は `6:5: error[E1005]: no instance for Numeric<unit>` になる。原因は同じ `implicit_root` の枝だが、入口の表示の規則が無く、ラムダの型推論を変えるので、別に決める（[W43](W43-plain-do-in-lambda-returns-unit.md) が直す。W43 は `entry_value` を `last_value` に改め、`$entry` も同じヒントの推論変数で検査する）。
- **数値リテラルの制約の誤りが、リテラルの位置に出ること**: b の位置（`let mut n = 0` の `0`）は、`Checker::finish` が `Integer` の制約をリテラルの位置で報告するためである。通常のコードでも同じことが起きる（`def main` の中の `let n = 0` / `n` / `0`、`let n = 0` / `let u: unit = n` / `0` は、どちらも `0` を指す `E1003`）。[W44](W44-literal-constraint-error-location.md) が、主の位置を型を決めた単一化の位置にし、リテラルを `related` に回す。W44 の起票時の調べでは、位置の期待値が変わる既存のテストは `tests/parameter_conventions.rs` の 1 件で、CTL-002 は同じ行のままである。このチケットのテストは、b の誤りをコードだけで固定する。
- ビルダーで組み立てる計算の末尾の通常式に、暗黙の `return` を入れること（文書の表が否定している）。

## 決定事項

| ID | 決定 | 理由 | 状態 |
| --- | --- | --- | --- |
| D1 | 束縛の無い `$entry` では、最後の式を入口の値にする（a・e・f・g・r を受け入れる）。位置を直すだけにはしない | 文書は裸の `do` を通常の `unit` 式とし、トップレベルの最後の式を表示すると定める。`do` の無い同じコード（d）は受け入れて `0` を表示する。位置と文面だけを直すのが正しいのは、拒否が文書どおりの b の形だが、b の位置の原因は別（数値リテラルの制約）なので「対象外」に送った | 既定案（実装者はこの案に従う） |
| D2 | 最後の式の型が `unit`・`Type::Error`・数値リテラルでない未定の型なら、今と同じ `unit` の文と `()` にする | c・s・p2 の IR を 1 byte も変えず、p（`do` の無い同じコードは `E1015`）を受け入れたままにする。p の不一致は、受け入れていたプログラムを壊さないために残す | 既定案（実装者はこの案に従う） |
| D3 | `implicit_prefix` の署名は変えず、`$entry` では最後の文を除いた複製を渡す | W31 が同じ関数の署名を変えるので、衝突を減らす。束縛があるときの結果は今と同じ | 既定案（実装者はこの案に従う） |
| D4 | 規則 `CTL-0NN`（着手時の次の番号）と、受け入れる形の適合性テスト 1 つを足す | 裸の `do` の意味は文書の規則で、外れたことを CI（`conformance.mjs`）で捕まえるため（D-58 の形式。W31 の D5 と同じ） | 既定案（実装者はこの案に従う） |
| D5 | b の位置（数値リテラルの制約）とラムダ・ブロックの同じ形は、このチケットでは直さない | 原因が別か、規則を別に決める必要がある（「対象外」。前者は [W44](W44-literal-constraint-error-location.md)、後者は [W43](W43-plain-do-in-lambda-returns-unit.md)）。小さな修正の範囲を保つ | 既定案（実装者はこの案に従う） |

## 実装と検証（2026-12-03）

### 実装した内容

- 手順 1〜5 をすべて実装した（Phase は 1 つ）。基準は `origin/main` の `42adf7c3`。
- `src/computation.rs`: `Checker::implicit_root` は `$entry` の最後の文を `implicit_prefix` に渡さず、束縛が無く残りが最後の式の文 1 つのとき、新しい `Checker::entry_value` を呼ぶ。`entry_value` は最後の式をヒントの推論変数で検査し、型が `unit`・`Type::Error`・数値リテラルでない未定の型なら従来の「`_: unit` の束縛と `()`」、それ以外なら入口の値にする。`Checker::direct_context` は、ヒントを期待する入れ子の暗黙の本体を直接実行にする。
- `src/check.rs`・`src/check/checker_expr.rs`: `Checker` の欄 `last_value_hints` と初期化。

### チケットから外れた判断

- **ヒントの推論変数をこのチケットで入れた**（「設計」の「着手時の再検討」）。起票時の設計（最後の式を `None` で検査）をビルドして手順 1 の基準と比べると、t1 の IR が native・wasm32 とも変わり、最後の `match` の腕が `do! IO.writeln "t"` の形が `E1003` で拒否に変わった（S1）。W43 の D2 のヒントを前倒しして解決し、影響ファイルに `src/check.rs`・`src/check/checker_expr.rs` が加わった。W43 は `entry_value` を素の `$implicit` へ広げるだけになる。
- **`entry_value` は値の枝でも `expected` と照合する**（`$entry` の `expected` は常に `None` だが、引数を黙って無視しないため。W43 の設計の `last_value` と同じ形）。
- **`head` の複製を作らない**: `remaining`（すでに `body` の複製）から最後の文を外して `implicit_prefix` に渡し、戻す。
- **文書の置き場**: 利用者向けの言語リファレンスは別リポジトリ `Tsuzuri-Reference` に移っているので、チケットの `_tsuzuri/language-reference/...` の 2 ページは `docs/expressions/computation-expressions.md`・`docs/stdlib/sys/io.md` に読み替えた。`docs/language.md` は `docs/language/04-computation-and-concurrency.md` から `gen-docs.mjs` が結合する。

### テスト

- 追加: `tests/computations.rs` の `entry_value_after_bare_do_statements`（受け入れる 7 形と入口の結果型: a・e・f・g・r、`let rec` の組の後、最後の `match` の腕が値の形。今と同じに受け入れる 10 形と入口の結果型: c・p2・s・p・d・k、`do if` の形、t1、最後の `match` の腕が `do!` の形、`do!` で終わる形。b・j は `E1003`）、`tests/computations.mjs` の E2E（a・g・r を `tsuzuri run` の `-O0`・`-O3`）、`tests/conformance/CTL/CTL-034-bare-do-keeps-entry-value.tz`（規則 `CTL-034`）。
- レビュー対応で追加: `entry_value_after_bare_do_statements` に、括弧で囲んだ最後の式（値）、`do 42`・`do IO.writeln "y"`・`do 42` だけのコード（`E1003`、位置は `do` のオペランド）、最後の `match` の腕の順序の 2 形（本体が先なら `IO<unit>` の値、後なら `E1003`）。新しいテスト `entry_value_keeps_the_unit_context_of_a_unit_builder`（`def Zero :: unit` を持つ `Trace.tc` のプロジェクトで、腕の本体の IR が `Trace.Zero` を呼ぶ。`Bind` と `Zero` を持つ `Step.tc` のプロジェクトで、腕の `let!` が `Step.Bind` の呼び出しになる。同じプロジェクトでも、そういう本体の無いコードの最後の式は入口の値）。`tests/computations.mjs` に、`Trace.tc` の形の `tsuzuri run`（標準エラーが `outer`・`inner`・`zero` の順）と、`do 42` で終わるコードの `E1003`。
- レビュー対応（2 往復目）で追加: `entry_value_after_bare_do_statements` に、最後のブロック `{ do 42i32 }` と `do 42` で終わる腕（`E1003`、位置は `do` のオペランド）、値の腕の後の `do 42` で終わる腕（`E1003`）、`unit` の `do` で終わる入れ子のブロック（受け入れる。入口の結果型は `unit`）。
- レビュー対応（3 往復目）で追加: `entry_value_after_bare_do_statements` に、具体的な型の値の腕の後の `{ do 42i32 }`（`E1003`、位置は修正前と同じ先の腕の値）と、入れ子の本体の最後の `if` の文の枝が `do 42i32`・`do 0i32` の形（`E1003`、位置は `42i32`）。
- W31 との組み合わせ（`while` の後に裸の `do` と最後の式）は、W31 が足した `entry_statements_before_the_first_bind_run_directly` の 8 番目の形が固定している（W31 の経路のまま）。

### 実行したコマンドと結果

- 手順 1 の基準と S1: `tests/fixtures/*`・`examples/*` の `Main.tz` を持つ 182 件、`tests/conformance/` の 288 件、チケットの形 22 件の計 492 プログラムについて、`check --json` と `build --emit llvm -O1 --no-cache`（native・`--target wasm32`）を修正の前後で保存し、`diff -rq` で比べた。差が出たのは新たに受け入れる 7 形（a・e・f・g・r・`let rec` の形・最後の `match` の腕が値の形）だけで、残り 485 プログラムは 1 byte も変わらない（c・s・p・p2・t1 を含む）。
- `tsuzuri run`（native、`-O0`・`-O3`）: a は標準出力 `0`、g は `s`、r は `y`、適合性テストの形は `42`。どれも `Debug.print` の文字列を標準エラーに出し、終了コード 0。
- `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --all-targets -- -D warnings`: 通過。
- `cargo nextest run --locked --test suite_frontend computations::`: 32 件通過（新しいテストを含む）。
- `node scripts/slot.mjs -- cargo nextest run --locked --workspace`（T2）: 3,933 件を実行し、3,929 件通過、4 件失敗、4 件 skip。失敗の 4 件は `suite_numeric` の `tensor_stats`（2 件）と `tensor_codec`（2 件）で、別のセッションの負荷でディスクが飽和していた間の実行である（各 65〜82 秒）。負荷が下がった後の 4 件だけの再実行は、すべて通過した（20 秒）。このチケットの変更（暗黙の計算の検査）とは関係しない。
- レビュー対応（1 往復目）と `main`（`3f5cbb04`。W44・PB23・TZ16 を含む）の取り込みの後の再検証: 取り込みの前のコンパイラで、手順 1 の集合に `CTL-034` を足した 493 プログラムを基準と比べ直し、差は新たに受け入れる 7 形と新しい適合性テストだけだった。`unit` を作るビルダーの 2 形（`Trace.tc`・`Step.tc`）と `do` で終わる `unit` の形の IR（native・wasm32）も基準と一致した。取り込みの後の `cargo clippy --locked --workspace --all-targets -- -D warnings` は通過、`node scripts/slot.mjs -- cargo nextest run --locked --workspace` は 3,940 件すべて通過（4 件 skip）。`--area TYP` の適合性テストは 28 件通過、`check-spec --require-markers` は 275 active・280 tests。
- レビュー対応（2 往復目）の後: `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --all-targets -- -D warnings`、`cargo nextest run --locked --test suite_frontend`（528 件すべて通過）。493 プログラムに `main` の適合性テストを足した集合の `build --emit llvm -O1`（native・wasm32）は、1 往復目の後の記録と比べて IR の差が無い（記録の差は、取り込んだ W44 による `check --json` の 2 件（`CTL-002` と b の `E1003` の主位置）と、`main` の新しい適合性テスト `TYP-027` だけ）。全テストは CI で確かめる。
- レビュー対応（3 往復目）の後: `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --all-targets -- -D warnings`、`cargo nextest run --locked --test suite_frontend`（528 件すべて通過）。同じ集合の `check --json` と IR は 2 往復目の後の記録と一致し（494 プログラム、差なし）、レビューで調べた 16 形（`do` で終わる最後の文・入れ子の本体・腕・枝、`unit` を作るビルダー、腕の順序、括弧の値）のうち 14 形は、受け入れる・拒否するの別と `E1003` の文言・位置が修正前と一致し、`unit` を作るビルダーの 2 形は IR（native・wasm32）も一致する。残りの 2 形（本体が先の腕の順序、括弧で囲んだ最後の式）は、このチケットが新たに受け入れる形である。全テストは CI で確かめる。
- `node scripts/conformance.mjs target/debug/tsuzuri.exe --area CTL`: 34 件通過（`CTL-034` を含む）。`node scripts/check-spec.mjs --require-markers`: ok（274 active、279 tests。`spec/README.md` の表は `--write` で更新）。`node scripts/gen-docs.mjs --check`: 11 ブロック、stale 0。`node scripts/check-cli-docs.mjs`: 4 検査、失敗 0。
- `Tsuzuri-Reference`: `node scripts/check-docs.mjs docs/expressions/computation-expressions.md docs/stdlib/sys/io.md`: 2 ページ、32 リンク、11 例、native 20 run、すべて通過。
- この Windows のホストで実行できない `tests/computations.mjs` の全体（ホストの C を `-lm` でリンクする）は実行していない。追加した 3 形は上の `tsuzuri run` で個別に確かめた。CI の Linux の `suites` で確かめる。

### 更新した文書

- `docs/language.md`・`docs/language/04-computation-and-concurrency.md`（「ビルダー名を省略した本体」に、裸の `do` の後の最後の式の扱い。規則の印 `CTL-034`）。
- `spec/rules/CTL.md`（`CTL-034`）、`spec/README.md`（生成の表）。
- `Tsuzuri-Reference`: `docs/expressions/computation-expressions.md`（「ビルダー名の省略形」に裸の `do` の規則と `run=42` の例）、`docs/stdlib/sys/io.md`（「終了コードとトップレベル式の評価」の箇条）。
- `docs/architecture.md`・`docs/architecture/02-build-cache-and-platform.md`（direct style の段落に、`entry_value`・ヒント・`keep_unit_context`・`do_keyword` と `FRONTEND_FORMAT` 41）。
- `README.md`: 変更なし（記述が誤りになる箇所は無い）。

### 変更したファイル

`src/computation.rs`、`src/check.rs`、`src/check/checker_expr.rs`、`src/syntax.rs`、`src/parser.rs`、`src/syntax_codec.rs`、`src/frontend_cache.rs`、`docs/architecture.md`、`docs/architecture/02-build-cache-and-platform.md`、`tests/computations.rs`、`tests/computations.mjs`、`tests/conformance/CTL/CTL-034-bare-do-keeps-entry-value.tz`、`spec/rules/CTL.md`、`spec/README.md`、`docs/language.md`、`docs/language/04-computation-and-concurrency.md`、`_features/README.md`、`_features/W43-plain-do-in-lambda-returns-unit.md`・`_features/W44-literal-constraint-error-location.md`（W38 へのリンク）、このチケット。
