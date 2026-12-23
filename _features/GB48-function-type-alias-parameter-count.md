# GB48: 関数型の別名をシグネチャの結果に書いた `def` やメソッドは、別名の中の引数を名前で受け取ると `E1006` で拒否される

| 項目 | 内容 |
| --- | --- |
| ID | GB48 |
| 分類 | 不具合（正しいプログラムの拒否。シグネチャの引数を数える時点の誤り） |
| 優先度 | P2（`type Step = i64 -> i64` と `def twice :: Step = \x -> x * 2` という、関数型の別名の普通の使い方が拒否される。型を直接書くと避けられる） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | A05・A14 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（借用検査の Lean 4 のモデルの反例を検証する途中で、実行して見つけ、起草のときに再現し直した。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（今は拒否されるプログラムを、仕様どおりに受理する。今受理されるプログラムの意味は変えない） |
| 影響 | 結果の型に関数型の別名を書いた `def`・`def` と `fn` の組・クラスのメソッドの実装と既定の実装。最適化レベルとターゲットによらない |
| 主な影響ファイル | `src/parser.rs`（`Parser::define`、`defined_function`）, `src/check.rs`（型別名を登録した後の処理、`expand_type_aliases`）, `src/polymorph.rs`（`instance_function`）, `tests/type_aliases.rs`, `tests/dyn_dispatch.rs`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
type Step = i64 -> i64

def twice :: Step = \x -> x * 2

def times :: i64 -> Step = \k x -> x * k

def main :: unit -> i32 = \() ->
    do! IO.puts $"{twice 7} {times 3 7}"
    0
```

- 実際の結果: 既定・`-O0`・`-O3`・`--backend fast` のどれでも拒否されます。

```text
$ tsuzuri run Main.tz
./Main.tz:3:5: error[E1006]: signature expects 0 parameters, definition has 1
./Main.tz:5:5: error[E1006]: signature expects 1 parameters, definition has 2
```

- 期待する結果と根拠: `14 21` と出力するはずです。シグネチャの `Step` を `i64 -> i64` に書き換えると、そうなります。`docs/language/01-overview-and-declarations.md` の「型別名」は「型別名は定義元の型と完全に同一のものとして扱われ、所有権、借用、型クラス解決、公開 ABI、および実行時表現に何ら差異を生じさせることはありません」と書いています。

- 原因（行番号は HEAD `53d32133` のもの）: シグネチャの引数は、構文解析のときに、書かれた矢印だけから数えられます（`Parser::signature`、`src/parser.rs` の 3957〜3971 行）。別名の中身は、ほかのモジュールにあるかもしれないので、この時点では分かりません。それなのに `Parser::define`（4148〜4177 行）は、その数を定義の引数の数と比べて、`E1006` を返します。別名は、後の型検査で `expand_type_aliases`（`src/check.rs` の 11671 行）が展開します。クラスのメソッドでは、結果の型は展開済みですが、`instance_function`（`src/polymorph.rs` の 2371〜2384 行）が、宣言に書かれた引数の数とだけ比べます。

- 同じ原因のほかの形:

| 形 | 結果 |
| --- | --- |
| `def times :: i64 -> Step` と `fn times k x = x * k` | `E1006` |
| `type Fun<'a, 'b> = 'a -> 'b` と `def times :: i64 -> Fun<i64, i64> = \k x -> x * k` | `E1006` |
| `type Pred<'a> = ref 'a -> bool` と `def long :: i64 -> Pred<string> = \n text -> text.length > n` | `E1006` |
| `type More = i64 -> Step` と `def f :: More = \a b -> a - b` | `E1006` |
| `type Thunk = unit -> i64` と `def run :: i64 -> Thunk = \k () -> k` | `E1006` |
| `type P = pure (i64 -> i64)` と `def adder :: i64 -> P = \k -> \a -> a + k` | `E1006` |
| `Makers.tt` の `class Maker<'a> { def make :: ref 'a -> Main.Step }` と `instance Makers.Maker<R> { fn make r x = x * r.k }`（`fn make r = \x -> x * r.k` も同じ） | `E1006`（`method 'make' expects 1 parameters`） |
| 同じクラスの中の既定の実装 `fn make _r x = x` | `E1006`（同上） |

次の形は、今も受理されます。直した後も、意味を変えてはいけません。

- `def times :: i64 -> Step = \k -> { \x -> x * k }`（`times 3 7` が 21）
- `def inc :: Step = add 1`（引数のない定義で、値が関数。`inc() 7` と呼ぶ）
- `type Thunk = unit -> i64` と `def seven :: Thunk = \() -> { \() -> 7 }`（`seven() ()` が 7）。`{ … }` の代わりに、`unit -> i64` の関数 `nine` を書いた `\() -> nine` も同じ
- `fn make r = { \x -> x * r.k }` と書いたインスタンス。`dyn Makers.Maker` の値で呼んでも正しい

- 見つけ方: 借用検査のモデルの反例を検証するプログラムを、別名で書いたときに見つけました。モデルは構文解析を扱わないので、付録はありません。

## 進め方

1. `def`: 引数の数の判定を、型別名が分かる時点まで遅らせます。
   - `Parser::define` は、`pure def` でも `const def` でもない定義の引数がシグネチャの引数より多く、シグネチャの結果が別名かもしれない型（組み込みの型ではない `TypeExprKind::Named`・`Apply`）のとき、`E1006` を返しません。シグネチャにある数だけを引数にし、余った引数を `ExprKind::Lambda` として本体に戻します。それ以外の型では、今までどおり、その場で `E1006` を返します。引数のない定義の `\() -> 式` を `式` に変える処理（`unit_lambda_body`、4160〜4162 行）は変えません。変えると、今受理される `def seven :: Thunk = \() -> nine` が壊れます。この変換をした定義では、余った引数を戻さず、今の `E1006` を返します。
   - `src/check.rs` で、型別名を登録して検査した後（7086 行からのループの後）、`function_declarations` を 1 回走査します。`pure def` でなく、本体が直接 `ExprKind::Lambda` の関数について、結果の型を `expand_type_aliases` で展開します。普通の `def` の本体に直接のラムダが残るのは、前の項目で戻したときだけです（`{ }` や改行の後のラムダは `Block` になる）。GB66 を先に直したときは、結果に `pure (…)` を直接書いた定義にも残ります。これは、次の項目の `pure (…)` の規則のとおり、何も変えません。
   - 展開した型が関数型なら、余った引数の数だけ、型の先頭の引数を関数の引数に移し、残りを結果の型にします。結果がまた `pure` でない関数型なら続けます。足りないときと、関数型でないとき（`type Id = i64`）は、今と同じ文の `E1006` を定義の名前の位置に返します。展開した型が `pure (…)` のときは、本体のラムダを値として残します。`\k a -> …` と `\k -> \a -> …` は、ここでは区別できないので、どちらも受理します。
   - 移した引数の型の位置（`span`）は、シグネチャの別名の位置にします。別名の宣言はほかのファイルにあることがあり、診断の注記が誤ったファイルを指すからです。
   - `defined_function`（2127〜2165 行）は、契約の行が関数の本体にあるかを、残ったラムダの数で判定します。余った引数を戻した定義では、この判定も展開の後に移します。
2. クラスのメソッド: `instance_function` で、実装とクラスの宣言のどちらも `pure` でなく、定義の引数が多く、型変数を置き換える前の `signature.result` が `pure` でない関数型で、`signature.parameters` が空でないとき、余った引数をラムダとして本体に戻します。`fn make r x = 式` が `fn make r = { \x -> 式 }` と同じ関数になります。結果の関数型の引数より多いときは `E1006` です。既定の実装も `instance_function` を通るので、同じ規則で直ります。
   - ここで `def` のように引数を増やしてはいけません。`dyn` のアダプターは、実装の引数の数で型を作り（`src/llvm.rs` の `dyn_adapter`、7459〜7468 行）、ディスパッチの関数は、クラスの宣言の引数の数で作られます（`src/polymorph/classes.rs` の 2044〜2047 行）。実装の引数だけが増えると、2 つの型が食い違います。
3. `tests/type_aliases.rs` に、再現プログラムと上の表の形を足します。`non_generic_aliases_are_transparent` と同じ方法で、`def` の形は、型を直接書いたプログラムと LLVM IR が等しいことを確かめます。`tests/dyn_dispatch.rs` に、別名を結果に持つメソッドを `fn make r x = …` で実装し、`dyn` の値で呼ぶプログラムを足します。
4. `docs/architecture/03-frontend-and-types.md` に、引数の数を別名の展開の後で決めることを書き、`node scripts/gen-docs.mjs` を実行します。言語仕様は変えません。

## 受け入れ条件

- [ ] 再現プログラムを `tsuzuri run` の既定・`-O0`・`-O3`・`--backend fast` で実行すると、`14 21` と出力する。
- [ ] 「同じ原因のほかの形」の表のすべての形を、`tsuzuri check` が受理する。別名が `pure (…)` でない `def` の形の `-O0` の LLVM IR は、別名を展開して書いたプログラムのものと等しい。
- [ ] `fn make r x = x * r.k`（`k` は 3）のメソッドに 7 を渡すと、レコードの値で呼んでも、`dyn Makers.Maker` の値で呼んでも 21 になる。
- [ ] `def inc :: Step = add 1`、`def seven :: Thunk = \() -> { \() -> 7 }`、`def seven :: Thunk = \() -> nine` は、今と同じように受理され、`inc() 7` が 8、`seven() ()` がそれぞれ 7 と `nine ()` の値になる。
- [ ] `type Id = i64` と `def times :: i64 -> Id = \k x -> x * k` は、`signature expects 1 parameters, definition has 2` の `E1006` のままになる。
- [ ] `cargo nextest run --locked --test suite_types type_aliases:: dyn_dispatch:: pure_functions::` が通る。

## 対象外

- `def seven :: Thunk = \() -> 7`（今は `E1003`）。引数のない定義の `\() -> 式` は `式` と同じ意味で受理されていて、`式` が関数の値かどうかは構文では分からない。`{ \() -> 7 }` と書くか、型を直接書くと避けられる。
- `const def dbl :: Step = \x -> x * 2`（今は `E1006`）。型の長さに使う定数は、別名の検査より前に計算される（`src/check.rs` の 7080 行）。型を直接書くと受理される。
- `pure` なメソッドの実装 `pure fn make r x = …` と、宣言の全体が別名のメソッド（`def make :: Main.Un<'a>`）。どちらも `E1006` のままにする。
- `def inc :: Step = add 1` と `def twice :: Step = { \x -> x * 2 }` を、引数が 1 つの関数にすること。今は `inc() 7` と呼ぶプログラムが受理されるので、変えると、そのプログラムが壊れる。
- `pure def` のシグネチャの別名。`pure def g :: Step = \x -> x * 2` は、引数のない関数として受理され、`g() 7` と呼ぶ。`pure def` は宣言した段階を区別するので、別に決める。
