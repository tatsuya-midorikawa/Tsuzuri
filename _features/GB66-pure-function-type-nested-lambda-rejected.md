# GB66: `pure` の関数型が期待される場所に `\a -> \b -> 式` を書くと `E1003`、`pure` な関数を返す普通の `def` を `\k -> \a -> 式` と書くと `E1006` で拒否される

| 項目 | 内容 |
| --- | --- |
| ID | GB66 |
| 分類 | 不具合（正しいプログラムの拒否。続けて書いたラムダの引数をまとめる処理の誤り） |
| 優先度 | P3（`pure` の関数型を明示したときだけ起きる。A は `\a b -> 式`、B は 2 つ目のラムダを `{ }` で囲むか次の行に書くと避けられる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 関連 | A19・A24 |
| 親 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルとコンパイラの照合で A を見つけ、別の担当が最初から再現した。B は、その担当が A を確かめる途中で見つけ、起草のときに再現し直した。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（仕様に同じ関数と書かれた 2 つの書き方を、どちらも受理する修正） |
| 影響 | `pure (A -> B -> C)` の引数・レコードのフィールド・型注釈に渡すラムダ（A）と、`pure (…)` を返す `def` とクラスのメソッドの実装（B）。型検査と構文解析の誤りなので、最適化レベルとターゲットによらない |
| 主な影響ファイル | `src/closures.rs`（`Checker::lambda`）, `src/parser.rs`（`normalize_definition`、`Parser::define`）, `src/polymorph.rs`（`instance_function`）, `tests/pure_functions.rs` |
| 再現 | 「現状」を参照 |

## 現状

### A. `pure` の関数型に渡すラムダ

- 再現プログラム（`Main.tz`）:

```text
def apply :: own pure (i64 -> i64 -> i64) -> i64 = \f -> f 7 2

def main :: unit -> i32 = \() ->
    do! IO.puts (apply (\a b -> a - b))
    do! IO.puts (apply (\a -> \b -> a - b))
    0
```

- 実際の結果: 既定・`-O0`・`-O3`・`--backend fast` のどれでも、5 行目だけが拒否されます。

```text
$ tsuzuri run Main.tz
./Main.tz:5:24: error[E1003]: expected pure (i64 -> i64 -> i64), found pure (i64 -> pure (i64 -> i64))
```

- 期待する結果と根拠: `5` を 2 行出力するはずです。1 行目の `pure` を消すと、そうなります。`docs/language/01-overview-and-declarations.md` の「匿名関数と捕捉」は「`\x y -> 式` のように複数の引数を並べることも、`\x -> \y -> 式` のようにネストして記述することも可能です。」、「関数の宣言と適用」は「`= \left -> \right -> body` と `= \left right -> body` は同一のカリー化関数を表現します。」と書いています。
- 原因（行番号は HEAD `53d32133` のもの）: `Checker::lambda`（`src/closures.rs` の 22 行から）は、`\a` を期待型の 1 つ目の引数に当てはめ、本体の `\b -> a - b` に残りの型 `pure (i64 -> i64)` を期待します。外側のラムダの型は 340〜352 行で `pure (i64 -> pure (i64 -> i64))` になります。`Type::function_with_conventions`（`src/check.rs`）が入れ子の矢印を 1 つにまとめるのは `!pure` のときだけ（478 行）で、`Inference::unify`（`src/polymorph.rs` の 863〜866 行）は、`pure` な関数型どうしに同じ引数の数を求めます。
- 同じ原因のほかの形（どれも `E1003`）:
  - `let sub: pure (i64 -> i64 -> i64) = \a -> \b -> a - b`
  - `record Op { run: pure (i64 -> i64 -> i64) }` の `Op { run: \a -> \b -> a - b }`
  - `let sub: pure (i64 -> i64 -> i64 -> i64) = \a b -> \c -> a - b - c`

### B. `pure` な関数を返す `def`

- 再現プログラム（`Main.tz`）:

```text
def adder :: i64 -> pure (i64 -> i64) = \k -> \a -> a + k

def main :: unit -> i32 = \() ->
    do! IO.puts (adder 5 2)
    0
```

- 実際の結果:

```text
$ tsuzuri run Main.tz
./Main.tz:1:5: error[E1006]: signature expects 1 parameters, definition has 2
```

- 期待する結果と根拠: `7` と出力するはずです。次のどの書き換えでも、そうなります: `def` を `pure def` にする、結果の型を `(i64 -> i64)` にする、`\k -> { \a -> a + k }` と書く、`\k ->` の後で改行する。`docs/language/01-overview-and-declarations.md` の「純粋関数（`pure def`）」は「返る関数も純粋なら `A -> pure (B -> C)` とします。通常の `def` の途中評価は変えません。」と、この形のシグネチャを認めています。
- 原因: `normalize_definition`（`src/parser.rs` の 333〜343 行）は、`pure def` ではシグネチャの引数の数で止まりますが、普通の `def` では、続くラムダの引数をすべて定義の引数に含めます。一方 `Parser::signature`（3962〜3971 行）は、結果が `TypeExprKind::Function` のときだけ引数をまとめるので、`pure (…)`（`TypeExprKind::Pure`）は別の段階として残ります。その結果、`define`（4163〜4177 行）で、定義の引数が 2 個、シグネチャの引数が 1 個になります。
- 同じ原因のほかの形:
  - `def inc :: pure (i64 -> i64) = \a -> a + 1`: `E1006`（`signature expects 0 parameters, definition has 1`）。`{ \a -> a + 1 }` と書くと受理され、`inc() 2` が 3 になる。
  - 結果の型の別名 `type P = pure (i64 -> i64)` を使う `def adder :: i64 -> P = \k -> \a -> a + k`: `E1006`。構文解析では別名の中身が分からないので、GB48 で直す。
  - クラスのメソッド `def make :: own 'a -> pure (i64 -> i64)` に対する `instance Makers.Factory<i64> { fn make k = \a -> a + k }`: `E1006`（`method 'make' expects 1 parameters`）。`src/polymorph.rs` の `instance_function`（2371〜2384 行）が同じ関数を使う。

- 見つけ方: 型の単一化とインスタンスの選択の Lean 4 のモデルを、6,270 個のプログラムで照合しました。関数の値を入れ子のラムダで書いた 1,242 個が、モデルでは受理なのに `E1003` になりました。モデルは 2 つの書き方を区別しないので、付録はありません。

## 進め方

1. A: `Checker::lambda` の先頭で、`kind` が `LambdaKind::Function` で、解決した期待型（共有参照は外す）が `pure` な関数型で、その引数の数が `names.len()` より多いとき、本体が直接 `ExprKind::Lambda` である間、その引数を `names` に足し、本体を内側の本体に置き換えます。
   - 足した後の数が期待型の引数の数を超えるときと、`_` 以外の同じ名前が重なるとき（`\x -> \x -> x`）は、まとめずに今の処理に進みます。`\x -> \x -> x` は今の `E1003` のまま残ります。まとめると、`E1001`（名前の重複）に変わります。
   - `pure` でない期待型では何も変えません。型の側ですでにまとまるので、必要がありません。
   - `Type::function_with_conventions` や `unify` で `pure` の矢印をまとめてはいけません。仕様は「入れ子の純粋な結果の境界」を保持すると書いていて、`pure (A -> B -> C)` と `pure (A -> (B -> C))` は、保証する範囲が違う型です。
2. B: `normalize_definition` のループを、「`pure` な定義か、結果が `pure` な関数型なら、シグネチャの引数の数で止まる」に変えます。引数の不足を `E1029` にする後半の検査には、今までどおり定義が `pure` かどうかだけを使います。
   - `define` は `signature.result.kind` が `TypeExprKind::Pure` かどうか、`instance_function` は `signature.result.function_purity() == Some(true)` かどうかを渡します。ほかの呼び出し元（演算子、`Index`、`Iterator` など）は変えません。
   - `define` が、引数のない定義の `\() -> 式` を `式` に変える処理（`unit_lambda_body`、4160〜4162 行）は変えません。`def seven :: pure (unit -> i64) = \() -> { \() -> 7 }` は、この変換があるので今は受理され、`seven() ()` が 7 になります。変換をやめると、このプログラムが拒否されます。
3. `tests/pure_functions.rs` の `pure_function_values_keep_effects_and_call_stage_boundaries` に、A と B の再現プログラムと「ほかの形」を足します。内側のラムダが `Debug.print` を呼ぶ形が、A でも B でも拒否されることも確かめます。

仕様は変えません。`tsuzuri-docs` のラムダのページも、直した後の動作のとおりです。

## 受け入れ条件

- [ ] A の再現プログラムが `5` を 2 行、B の再現プログラムが `7` を出力する（`tsuzuri run` の既定・`-O0`・`-O3`・`--backend fast`）。
- [ ] A と B の「ほかの形」（別名を使う形を除く）を、`tsuzuri check` が受理する。`inc() 2` は 3 になる。
- [ ] `def seven :: pure (unit -> i64) = \() -> { \() -> 7 }` が今と同じように受理され、`seven() ()` は 7 になる。
- [ ] A の `\a -> \b -> { Debug.print (ref a); a - b }` と、B の `\k -> \a -> { Debug.print (ref a); a + k }` は、`E1029`（`it prints debug output`）になる。
- [ ] `let f: pure (i64 -> pure (i64 -> i64)) = \a -> \b -> a - b` が、今と同じように受理される。
- [ ] `pure def f :: i64 -> i64 -> i64 = \a -> { \b -> a - b }` は `E1029`、`def bad :: i64 -> i64 = \k x -> x * k` は `E1006` のままになる。
- [ ] `cargo nextest run --locked --test suite_types pure_functions::` が通る。

## 対象外

- 2 つ目のラムダを `{ }` で囲むか、前に `let` を書いた形を `pure (A -> B -> C)` に渡すこと。途中で計算する関数は別の段階になり、`pure def` でも `E1029` で拒否される。
- `def seven :: pure (unit -> i64) = \() -> 7`。引数のない定義の `\() -> 式` は `式` と同じなので、`E1003` になる。`{ \() -> 7 }` と書けば受理される。
- 引数にパターン（`()` を含む）か型注釈のある `\(x, y) -> \z -> 式`・`\(a: i64) -> \(b: i64) -> 式`。本体が `match` などに包まれるので、`pure def` の本体でも `E1029` になる。
- `\a b -> 式` を、段階を分けた型 `pure (A -> (B -> C))` や `A -> pure (B -> C)` に当てはめること。段階の境界をまたぐので、今は `E1003` か `E1006` になる。
