# GB83: `tsuzuri guide --level 1` が、早期リターンの `return` と `let (a, b) = pair` は使えないと説明している

| 項目 | 内容 |
| --- | --- |
| ID | GB83 |
| 分類 | 不具合（コンパイラに組み込んだガイドの文が、言語の変更に追いついていない） |
| 優先度 | P3（プログラムの動作には影響しない。ガイドで言語を学ぶ AI と利用者が、普通の書き方を 2 つ避ける） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW28](../_perfs/PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md) |
| 関連 | G21・NS04・B11 |
| 親 | [PW28](../_perfs/PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md) |
| 状態 | todo |
| 起票 | 2026-12-23（ガイドと仕様を読み比べて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（ガイドを仕様と動作に合わせる） |
| 影響 | `tsuzuri guide --level 1` と、`language` の章の出力 |
| 主な影響ファイル | `guide/language.md`, `tests/guide.rs` |
| 再現 | 「現状」を参照 |

## 現状

- ガイドの文（`guide/language.md` の 35 行と 96 行。行番号は HEAD `53d32133` のもの）:

```text
- There is no `let (a, b) = pair`: use `match` or a lambda pattern.
- `return` only ends a builder block; it is not an early exit. `and!` runs left to right. `match! m with` unwraps, then matches.
```

- 再現プログラム（`Main.tz`）: ガイドが「ない」と書く 2 つの書き方を使います。

```text
def divide :: i64 -> i64 -> i64 * i64 = \n d -> (n / d, n % d)

def first_multiple :: i64 -> [i64] -> i64 = \d xs ->
    if d == 0 then return -1
    for x in xs do
        let (_quotient, rest) = divide x d
        if rest == 0 then return x
    0

def main :: unit -> i32 = \() ->
    do! IO.puts $"{first_multiple 4 [6, 7, 8, 12]} {first_multiple 0 [6]}"
    0
```

- 実際の結果: `tsuzuri check --deny-warnings Main.tz` は警告なしで受理し、`tsuzuri run` の既定・`-O0`・`-O3`・`-O0 --backend fast` は `8 -1` を表示します。
- 期待する結果と根拠: 動作は仕様のとおりで、誤りはガイドの文です。`docs/language/05-control-and-expressions.md` は次のように書いています。
  - 「早期リターン（`return`）」: 「最も内側の包含関数から確定的にスコープを破棄して即座に値を返却する語彙的早期リターン `return <expr>`（`unit` 返却時はオペランド省略の単独 `return` も可）を記述できます。」
  - 「match と分解」: 「不変の `let <pattern> [: Type] = <expr>` でもタプル・レコード・単一ケース union などの反駁不可能なパターン分解を書くことができ」
- 原因: 2 つの文は G21 で書かれ、`let` のパターン（NS04）と早期リターン（B11）を足したときに直されませんでした。`scripts/check-guide.mjs` と `tests/guide.rs` は、ガイドの例・エラーコード・文字数などを検査しますが、「機能がない」と書いた文が正しいかは検査しません。
- 見つけ方: ガイドを読みながらプログラムを書いて見つけました。モデルは使っていないので、付録はありません。

## 進め方

1. `guide/language.md` の 2 つの文を、次のように直します（96 行の 2 文目以降は残します）。

```text
- `let (a, b) = pair` takes a tuple or record apart.
- `return e` leaves the fn or lambda early; in a builder block it ends the block.
```

   `language` の章には 8,500 文字の上限があり（`src/guide.rs` の `CHAPTER_LIMITS` と `scripts/check-guide.mjs` の `LIMITS`）、今は 8,489 文字です。上の文に替えると 8,493 文字になります。文を変えるときは、増える分を 11 文字以内にします。
2. `tests/guide.rs` に、再現プログラムを警告なしで受理することと、`language` の章に直す前の 2 つの文がないことを確かめるテストを足します。

## 受け入れ条件

- [ ] `tsuzuri guide --level 1` の出力に ``There is no `let`` と `not an early exit` がなく、手順 1 の 2 つの文がある。
- [ ] `cargo nextest run --locked --test suite_tooling guide::` と `node scripts/check-guide.mjs` が通る（文字数の上限と、ガイドの例を含む）。

## 対象外

- レベル 0 のカードの「The last expression is the value (no `return`)」。最後の式に `return` が要らないという意味では正しい。
