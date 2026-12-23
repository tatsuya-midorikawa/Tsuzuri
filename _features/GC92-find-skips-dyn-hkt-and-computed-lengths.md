# GC92: `tsuzuri find` が、`dyn` の型・型構築子の変数（`'f<'a>`）・計算した配列の長さを持つ宣言を注記なしに検索から外し、定数の長さの配列をどの長さとも `exact` で一致させ、`SmallVec<'a, N>` の関数を `SmallVec<i64, 8>` で見つけない

| 項目 | 内容 |
| --- | --- |
| ID | GC92 |
| 分類 | 不具合（検索の結果の漏れと誤り） |
| 優先度 | P3（検索するだけのコマンドで、コンパイルには影響しない。標準ライブラリの公開の宣言 2,601 個は、すべて検索の対象に入り、一致しないのは `SmallVec` の長さを数で書いたときだけである） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | G25・G28・A14・A16・A45 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（実行して見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（文書が約束する検索の対象を満たす修正） |
| 影響 | `tsuzuri find --project`、`tsuzuri kg find`、MCP の `tz_find`（3 つとも同じ `src/kg/find.rs` を使う） |
| 主な影響ファイル | `src/kg/find.rs`（`Ty`・`Parser::atom`・`qualify`・`owner_type`・`entries`・`search`・`render`）, `tests/find.rs`, `docs/architecture/02-build-cache-and-platform.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム: `Tsuzuri.toml`（`name = "p"`、`version = "0.1.0"`）のあるディレクトリに、次の 3 つのファイルを置きます。

```text
== Shape.tt ==
class Shape<'a> {
    def area :: ref 'a -> i64
}

== Mapper.tt ==
class Mapper<'f: * -> *> {
    def map_over :: ('a -> 'b) -> 'f<'a> -> 'f<'b>
}

== Main.tz ==
const SIZE: i64 = 3

def total :: ref dyn Shape -> i64 = \s -> Shape.area s

def again :: Mapper<'f> => ('a -> 'a) -> 'f<'a> -> 'f<'a> = \f v -> Mapper.map_over f v

def computed :: ref [i64; (SIZE + 1)] -> i64 = \v -> v[0]

def fixed :: ref [i64; SIZE] -> i64 = \v -> v[0]

def any_length<const N: i64> :: ref [i64; N] -> i64 = \v -> v.length

def main :: unit -> i32 = \() -> 0
```

- 実際の結果: `tsuzuri check .` は受理します。型変数だけの問い合わせは、`Main` のすべての宣言に一致するはずですが、`total`・`again`・`computed` が出ません。JSON の `searched` も 4 で、外したことを示しません。

```text
$ tsuzuri find --project . --module Main "'q"
exact   P::Main.SIZE :: const SIZE: i64
partial P::Main.any_length :: ref [i64; N] -> i64  (+1)
partial P::Main.fixed :: ref [i64; SIZE] -> i64  (+1)
partial P::Main.main :: unit -> i32  (+1)
```

| 問い合わせ | 結果 | 期待する結果 |
| --- | --- | --- |
| `ref dyn Shape -> i64` | `E2000`（`cannot parse the type`）、終了コード 2 | `total` が `exact` |
| `('a -> 'a) -> 'f<'a> -> 'f<'a>` | `E2000`、終了コード 2 | `again` が `borrow`（`f` は読むだけの引数なので、`Maybe` で書いた同じ形の関数と同じく `ref` として比べる） |
| `ref [i64; (SIZE + 1)] -> i64` | `E2000`、終了コード 2 | `computed` が `exact` |
| `ref [i64; 4] -> i64` | `any_length` と `fixed` が `exact` | `any_length` だけ（`SIZE` は 3） |
| `ref SmallVec<i64, 8> -> i64`（標準ライブラリ。`--module SmallVec`） | `no matches` | `SmallVec.cap`・`inline_cap`・`len`（`ref SmallVec<'a, N> -> i64`）が `exact` |

最後の行は、`8` を `N` か `'n` に変えると 3 つとも見つかります。利用者の `record Buf<const N: i64> { data: [i64; N] }` でも同じで、`ref Buf<3> -> i64` は `def cap<const N: i64> :: ref Buf<N> -> i64` に、`ref Buf<3> -> [i64; 3]` はフィールドの読み出し `Buf.data` に一致しません。型引数に書いた式（`ref Buf<(SIZE + 1)> -> i64`）を持つ宣言は、`computed` と同じように検索から外れます。

- 期待する結果の根拠: `tsuzuri-docs/docs/compiler/cli.md` は「対象プロジェクト内）の関数・定数・`extern`・レコードフィールド読み出し・共用体ケース構築子を検索します」と書き、例外を挙げていません。`src/kg/find.rs` の先頭のコメントは、問い合わせを「a type in the same syntax」（署名と同じ構文の型）と定めています。
- 原因（行番号は HEAD `53d32133` のもの）: `src/kg/find.rs` は、コンパイラの構文解析器とは別の、小さい構文解析器で型を読みます。
  1. `Parser::atom`（205〜279 行）は、`dyn` を型の名前として読み、次の語で止まります。型変数の後の `<` も読みません。`[T; N]` の長さは名前か数字だけ（233 行）で、`(SIZE + 1)` を読めません。
  2. `entries`（1046〜1048 行）は、型を読めなかった宣言を、何も記録せずに `continue` で飛ばします。
  3. `[T; …]` の中の英字で始まる長さは、いつも変数として扱います（235〜239 行）。`SIZE` のような定数の名前も、どの長さとも一致します。逆に、型引数に書いた長さ（`SmallVec<'a, N>` の `N`）は型の名前として読むので、`8` と一致しません。`owner_type` は `record Buf<const N: i64>` の `const N: i64` を読めず、型引数のない `Buf` にします。

- 見つけ方: 標準ライブラリの公開の宣言と、プロジェクトの宣言 305 個 × 問い合わせ 305 個の 93,025 組を調べました。後の組は、`dyn`・型構築子の変数・計算した長さを含まない型だけで、差はありませんでした。Lean のモデルは使っていません。

## 進め方

1. `Parser::atom` に、次の 3 つの形を足します。文字列は `docgen::type_text` が作るので、読む形はその出力と同じものだけで足ります。
   - `dyn C` と `dyn (C, D)`: class の名前の集合を持つ `Ty::Dyn` を足し、同じ集合とだけ一致させます。書いた順は比べません。class の名前は、型の名前と同じく `same_name` で比べます。
   - `'f<'a>`: 型変数への適用。引数の数が同じか多い `Ty::Named`、1 引数の `Ty::Array`（`Array`）と `Ty::List`（`List`）、別の適用とだけ一致させます。先頭の引数を順に照合し、変数には、型構築子と残りの引数を束縛します（仕様は、`Result<string>` のように末尾の引数を固定した形を型構築子と定めている）。1 回の照合の中で、同じ変数は同じ構築子になります。
   - `(式)`: `[T; (式)]` と型引数の `Buf<(式)>` の両方で読みます。式の文字列を、空白を整えてそのまま持ち、同じ文字列か、長さの変数か `_` とだけ一致させます。
2. 長さを、`[T; …]` の中と、型の宣言が `const` とした型引数の場所（型のノードの `signature` の `record SmallVec<'a, const N: i64>` から分かる）で、同じ規則で読みます。
   - `.` を含む名前（`Limits.SIZE`）と、宣言と同じモジュールに `const` のノードがある名前は、定数です。同じ定数か、長さの変数か `_` とだけ一致させます。ほかのモジュールの定数は必ず修飾して書くので（`using` が開くのは名前空間だけ）、同じ名前の定数がほかのモジュールにあっても、変数のままにします。問い合わせでは、ID の最後が一致する `const` のノードがある名前を定数とします。
   - それ以外の英字で始まる名前は変数で、`[T; N]` の `N` と `Buf<N>` の `N` は、1 つの署名の中で同じ変数です。`owner_type` は、`const N: i64` をこの変数として読みます。

   知識グラフは定数の値を持たないので、`ref [i64; 3] -> i64` で `fixed` は見つかりません。誤った `exact` よりも、見つからないほうが安全です。`'q` のように型全体が変数なら、今と同じように見つかります。
3. `entries` で、型を読めなかった宣言の数を数えます。1 つ以上のときは、テキストの最後に `1 declaration has a type that find cannot read`（2 つ以上は `declarations have types`）を、JSON の `summary` に `"skipped":1` を足します。手順 1 の後で `skipped` が 1 以上になるのは、`type_text` が新しい形を出すようになったときだけです。
4. `tests/find.rs` に、上のプログラムと表を足します。`src/kg/find.rs` の先頭のコメントの、長さの説明も直します。`docs/architecture/02-build-cache-and-platform.md` の「知識グラフの照会と変更の影響」の `kg find` の説明に、定数の長さの扱いを書き、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs/docs/compiler/cli.md` の `tsuzuri find` にも同じことを書きます。

## 受け入れ条件

- [ ] `tsuzuri find --project . --module Main --limit 50 "'q"` が、`Main` の 7 つの宣言をすべて答え、JSON の `searched` が 7 になる。
- [ ] 表の 5 つの問い合わせが、「期待する結果」の列のとおりになる。`ref [i64; SIZE] -> i64` は `any_length` と `fixed` を `exact` で答える。
- [ ] `ref dyn Other -> i64` は `total` に一致しない。
- [ ] `(i64 -> i64) -> Maybe<i64> -> Maybe<i64>`・`(i64 -> i64) -> [i64] -> [i64]`・`(i64 -> i64) -> Result<i64, string> -> Result<i64, string>` は `again` に `borrow` で一致し、`(i64 -> i64) -> Maybe<i64> -> [i64]` は一致しない。
- [ ] `Buf` のあるプロジェクトで、`ref Buf<3> -> i64` が `cap` を、`ref Buf<3> -> [i64; 3]` が `Buf.data` を `exact` で答え、`ref Buf<3> -> [i64; 4]` は `Buf.data` に一致しない。ほかのモジュールに `const N` を足しても、`any_length` は `ref [i64; 4] -> i64` に `exact` で一致する。
- [ ] 標準ライブラリに対する `tests/find.rs` の既存のテストの結果が変わらない（`std` の宣言に、手順 1 の 3 つの形はない）。
- [ ] `cargo nextest run --locked` で `find` と `kg_query` のテストが通る。

## 対象外

- `const SIZE` と同じモジュールの `def f<const SIZE: i64> :: ref [i64; SIZE] -> i64` のように、長さの変数が定数と同じ名前のとき。知識グラフの署名に `<const SIZE: i64>` がないので区別できず、定数として扱う。
- 定数の式の評価（`ref [i64; 3] -> i64` で `fixed` を見つけること）。知識グラフに定数の値がない。
