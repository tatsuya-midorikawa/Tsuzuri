# GB81: `Vec.append a b` は `b` の後に `a` をつなぐが、仕様は `append` が F# の順（`a`、`b`）だと書いている

| 項目 | 内容 |
| --- | --- |
| ID | GB81 |
| 分類 | 不具合（文書。引数の順序の規則と、std の関数の動作の食い違い） |
| 優先度 | P3（2 つの引数の型が同じなので、規則のとおりに書いたプログラムが、診断なしに逆の順の結果になる。関数の動作自体は、その関数の説明のとおりである） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW28](../_perfs/PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md) |
| 関連 | – |
| 親 | [PW28](../_perfs/PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルを仕様の規則どおりに書き、実行結果と比べて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。`Vec.append` の動作を変えず、引数の順序の規則に例外を書く |
| 影響 | `Vec.append` を直接 2 引数で呼ぶプログラムの読み手と書き手。パイプ `a \|> Vec.append b` は、期待どおり `a`、`b` の順になる |
| 主な影響ファイル | `docs/language/05-control-and-expressions.md`, `_features/GUIDE.md`（D-59）, `AGENTS.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def main :: unit -> i32 = \() ->
    let a = Array.append (ref [1, 2]) (ref [3])
    let l = List.append (ref [|1, 2|]) (ref [|3|])
    let v = Vec.append (Vec.of_array [1, 2]) (Vec.of_array [3])
    let p = Vec.of_array [1, 2] |> Vec.append (Vec.of_array [3])
    do! IO.puts $"{a} {l} {Vec.to_array v} {Vec.to_array p}"
    0
```

- 実際の結果: 3 つ目の `Vec.append` だけが逆の順になります。

```text
$ tsuzuri run Main.tz
[1, 2, 3] [|1, 2, 3|] [3, 1, 2] [1, 2, 3]
```

- 食い違う文:
  - `docs/language/05-control-and-expressions.md` の「標準ライブラリの引数の順序」: 「対象を複数取る関数（`append`・`zip`・`union`・`mul`）は F# の順に並べ、最後の対象が最後の引数です。」F# の `List.append a b` は `a`、`b` の順です。`_features/GUIDE.md` の D-59 と `AGENTS.md`（「Standard library API conventions」）にも同じ規則があります。`tsuzuri-docs/docs/stdlib/conventions.md` は、`append` を例に挙げて「F# と同じ自然な左右順（`left` が先、`right` が後）を維持します」と書いています。
  - `std/Vec.tz` の 347 行（HEAD `53d32133`）: `values |> Vec.append other` は `other` を `values` の後ろに置く、と書いています。`tsuzuri-docs/docs/stdlib/collections/vec.md` の表も、動作のとおりです。

- 原因: `Vec.append other values` は `values` を延ばす関数で、延ばす側を最後に取ります。コミット `e61c9f93` が、パイプで書けるように意図して順序を変えました。規則の文は同じ日の後のコミット `f64ca392` が書き、`append` を挙げたときに `Vec.append` を除きませんでした。規則の次の文「一方だけを書き換える関数は、書き換えられる方が最後です」に当たると読めますが、どの文書もそう書いていません。`tests/std_argument_order.rs` は型の位置だけを調べるので、同じ型の 2 つの引数の順は検査できません。

- 見つけ方: `Vec` の操作を Lean 4 のモデルに写すとき、`append` を規則の文のとおりに書くと、`push` と `append` の 2 つの操作の列で実行結果と食い違いました。原因は文書なので、付録はありません。

## 決定事項

- **D1**（既定案）: 動作を変えず、規則の文に例外を書きます。順序を変えると、型が同じなので、今の呼び出しが診断なしに逆の結果になるからです。
- 別案: `Vec.append left right` を `left`、`right` の順に変えます。`a |> Vec.append b` は `b`、`a` の順になり、`std/Vec.tz` の例と、下のフィクスチャも変わります。

## 進め方

1. `docs/language/05-control-and-expressions.md` の規則の文の後に、次の文を足し、`node scripts/gen-docs.mjs` を実行します: 「`Vec.append other values` は `values` の末尾へ `other` をつなぐ関数なので、延ばす `values` が最後です。`a |> Vec.append b` は `a`、`b` の順、直接書いた `Vec.append a b` は `b`、`a` の順になります。」
2. `_features/GUIDE.md` の D-59、`AGENTS.md`、`tsuzuri-docs/docs/stdlib/conventions.md` にも、同じ例外を 1 文で書きます。
3. テストは足しません。今の順序は `tests/fixtures/vec_dotnet/Main.tz`（188〜190 行、767〜768 行）が固定しています。

## 受け入れ条件

- [ ] 手順 1 と 2 の 4 つの文書の、`append` を F# の順と書く文のすぐ後に、`Vec.append` の例外がある。
- [ ] 再現プログラムが、今と同じ結果を表示する。
- [ ] `node scripts/gen-docs.mjs --check` と、`tsuzuri-docs` の `node scripts/check-docs.mjs`（変えたページを引数に渡す）が通る。

## 対象外

- `Vec.append` の改名。
