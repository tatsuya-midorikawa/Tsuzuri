# GB79: `Array.map halve` の `halve` や `let! x = m` の `m` で「定義へ移動」が動かないか別の名前へ移動し、ホバーが違う型を表示する

| 項目 | 内容 |
| --- | --- |
| ID | GB79 |
| 分類 | 不具合（言語サーバー。コンパイラが作ったローカル変数の情報が、利用者の名前の情報を隠す） |
| 優先度 | P3（エディターの表示と移動だけの誤り。コードは変わらない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | G12・GA10・GA08・GA29 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（言語サーバーへの定義のリクエストの列挙で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（README にある定義ジャンプと型ホバーの誤りを直す） |
| 影響 | `tsuzuri lsp` の `textDocument/definition` と `textDocument/hover` |
| 主な影響ファイル | `src/semantic.rs`（`index_function`、`SemanticIndex::at`）, `tests/lsp.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def halve :: i64 -> i64 = \n -> n / 2

def by_ref :: ref i64 -> i64 = \n -> deref n / 2

def next :: Maybe<i64> -> Maybe<i64> = \m ->
    let! x = m
    return x + 1

def both :: Maybe<i64> -> Maybe<i64> -> Maybe<i64> = \p q ->
    Maybe {
        let! x = p
        and! y = q
        return x + y
    }

def main :: unit -> i32 = \() ->
    let xs = [2, 4]
    let a = Array.map halve xs
    let b = Array.map by_ref xs
    do! IO.puts (a[0] + b[0] + halve 6)
    do! IO.puts (Maybe.or 0 (next (Some 1)) + Maybe.or 0 (both (Some 1) (Some 2)))
    0
```

- 実際の結果と期待する結果:

| 名前（行） | 定義の移動先 | 期待する移動先 | ホバー | 期待するホバー |
| --- | --- | --- | --- | --- |
| `Array.map halve` の `halve`（18） | その `halve` 自身 | 1 行目の `halve` | `ref i64` | `i64 -> i64` |
| `let! x = m` の `m`（6） | その `m` 自身 | 5 行目の `m` | `Maybe<i64>` | `m: Maybe<i64>` |
| `let! x = p` の `p`（11） | `x` | 9 行目の `p` | `Maybe<i64>` | `p: Maybe<i64>` |
| `and! y = q` の `q`（12） | `y` | 9 行目の `q` | `Maybe<i64>` | `q: Maybe<i64>` |
| `Array.map by_ref` の `by_ref`（19）、`halve 6` の `halve`（20） | 正しい | – | 正しい | – |

`union Tree = Leaf of i64 | Empty` の `Leaf` を `Array.map Leaf xs` と渡したときも、移動先は `Leaf` 自身で、ホバーは `ref i64` です。ローカル変数に入れたラムダ `f` の `Array.map f xs` も同じです。部分適用 `Array.map (add 1) xs` では、`(` の上のホバーが `ref i64` になります。`README.md` の「言語サーバー (`tsuzuri lsp`)」は、主要機能に「型ホバー表示、定義ジャンプ」を挙げています。`halve`・`m`・`Leaf` では、参照の検索は正しい定義を返します。

- 原因（行番号は HEAD `53d32133` のもの）: コンパイラは、次のローカル変数を作ります。どれも、読み出す式の範囲が利用者の書いた名前と同じです。
  - `i64 -> i64` の関数を `ref i64` を受け取るコールバックに合わせるラムダの引数（`src/check/checker_expr.rs` の `callback_adapter`、10345〜10358 行）
  - `let!` の右辺を受ける `$implicit.source.N`（`src/computation.rs` の 2885〜2892 行）と、`and!` の右辺を受ける `$computation_source_…`（1331〜1347 行）

`src/semantic.rs` の `index_function` は、`TypedExprKind::Local` の情報を、作られた変数でも利用者の変数と同じ優先順位 0 で登録します（2023〜2052 行）。`SemanticIndex::at`（224〜233 行）は、同じ範囲では優先順位の数が小さいものを選ぶので、関数の情報（優先順位 1）より先に選ばれます。移動先は作られた変数の範囲、つまり名前自身か、束縛する `x`・`y` になります。GA10 は、省略した `$` の変数だけをこの登録から除きました。

- 見つけ方: 名前の束縛と使用の書き方を並べたプログラムで、定義のリクエスト 1,386 件の答えを、期待する位置と比べました。モデルは関わらないので、付録はありません。

## 進め方

1. `index_function` で、`provenance` が `Provenance::Generated` のローカル変数を読む式の情報を、優先順位 3 で登録します。登録をやめないのは、ほかに情報のない範囲のホバーを残すためです。`index.receivers` への登録は変えません。`@ensures` の結果の名前は、この処理の前に別に扱われるので、変わりません。
2. 1 だけでは、`halve` の範囲に、合わせるためのラムダ（`ref i64 -> i64`）とその中の呼び出し（`i64`）が、関数と同じ優先順位 1 で残ります。`callback_adapter` が作った式の情報も優先順位 3 にします。対象は、引数がすべて作られた変数で、引数とラムダの範囲が同じラムダと、その本体の一番外側の呼び出しです。関数の名前でない値（`f`・`Leaf`・`(add 1)`）では、値を作られた変数に束縛してからラムダを返す `Block`（10427〜10455 行）も対象です。
   - 包まれた元の値の情報は、今の優先順位のまま残します。範囲だけで選ぶと、`(add 1)` のような利用者の式も優先順位 3 になり、ホバーが `i64 -> i64` になりません【推定】。
3. `Leaf` のように移動先を持たない情報が選ばれたときは、`textDocument/definition` の今の処理（`src/lsp.rs` の 1004〜1018 行）が索引の定義を使います【推定】。
4. `tests/lsp.rs` に、上の表と、`Array.map` に `Leaf`・`f`・`(add 1)` を渡す形の定義とホバーを確かめるテストを足します。

## 受け入れ条件

- [ ] 上の表のすべての名前で、定義の移動先とホバーが「期待する」列のとおりになる。
- [ ] `Array.map Leaf xs` の `Leaf` の定義の移動先が、`union Tree` の `Leaf` になる。
- [ ] ローカル変数に入れたラムダ `f` を `Array.map f xs` と渡したとき、定義の移動先が `f` の束縛になる。
- [ ] `def add :: i64 -> i64 -> i64` の部分適用 `Array.map (add 1) xs` で、`(` の上のホバーが `i64 -> i64` になる。`add` の移動先とホバー（`i64 -> i64 -> i64`）は今と同じである。
- [ ] `cargo nextest run --locked --test suite_tooling lsp::` が通る（GA08・GA10 の、暗黙の参照外しと `$` のホバーのテストを含む）。

## 対象外

- `and!` の右辺の参照の検索と名前の変更（GB61 の B）。
- `let` の型注釈の中の型名の定義とホバー（GB62）。
