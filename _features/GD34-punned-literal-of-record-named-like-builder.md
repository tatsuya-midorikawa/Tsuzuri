# GD34: ビルダーと同じ名前でフィールドが 1 つのレコードは、省略記法のリテラル `Result { value }` がコンピュテーション式と解釈されて `E1003` になる

| 項目 | 内容 |
| --- | --- |
| ID | GD34 |
| 分類 | 不具合（仕様が受理を約束するプログラムの拒否と、原因の分からない診断） |
| 優先度 | P3（コンパイル時の拒否だけで、`Result { value: value }` と書けば通る。レコードの名前が見えるビルダーの名前と同じで、フィールドが 1 つのときだけ起きる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 関連 | C15 |
| 親 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 状態 | todo |
| 起票 | 2026-12-23（コンピュテーション式の展開を Lean 4 のモデルに写すときに見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様が約束している受理に合わせる修正で、今受理される書き方の意味は、下の「進め方」1 の 2 つの例外のほかは変えない） |
| 影響 | 名前が `Result`・`Maybe`・`IO` か利用者の `.tc` のビルダーと同じで、フィールドが 1 つか 0 個のレコード。`tsuzuri check` の段階で起きるので、ターゲットと最適化レベルによらない |
| 主な影響ファイル | `src/computation.rs`（`expand`）, `src/check/names_lookup.rs`（`empty_block_is_computation`）, `src/check.rs`（`Names`）, `tests/generic_records.rs`, `docs/language/01-overview-and-declarations.md`, `docs/language/04-computation-and-concurrency.md`, `docs/language/05-control-and-expressions.md`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`。ほかのファイルは要らない）:

```text
record Result { value: i64 }

def long :: i64 -> Result = \value -> Result { value: value }

def short :: i64 -> Result = \value -> Result { value }

def main :: unit -> i32 = \() ->
    do! IO.puts $"{(long 1).value} {(short 2).value}"
    0
```

- 実際の結果: `long` は通り、`short` だけが拒否されます。診断は、波括弧がコンピュテーション式と解釈されたことを伝えません。

```text
$ tsuzuri run Main.tz
./Main.tz:5:40: error[E1003]: expected Main.Result, found Result<an undetermined type, an undetermined type>
  5 | def short :: i64 -> Result = \value -> Result { value }
    |                                        ^
```

- 期待する結果と根拠: `1 2` を表示するはずです。
  - `docs/language/01-overview-and-declarations.md` の「ジェネリックなレコード」: 「レコードリテラル（`Pair { first, second: expr }`）…では、フィールド名と同名の通常識別子を用いる場合に `:`／`=` 以降を省略するフィールド省略記法（Field Punning、C15）を使用でき、…型・所有権・評価順序・生成 IR は明示記法と同一です。」例外に挙がっているのは `to` と `downto` だけです。
  - 同じ章の「名前空間（namespace／using）」: 「同一ファイル内に `record Result` が宣言されている場合、そのファイル内での `Result` はそのレコード型を指し」

- 同じ原因のほかの形（それぞれ `tsuzuri check` で確かめた）:

| 書き方 | 結果 |
| --- | --- |
| `record Maybe { value: i64 }` の `Maybe { value }`、`record IO { value: i64 }` の `IO { value }` | `E1003` |
| `Result { value, }`（コンピュテーション式には書けない末尾のカンマ） | `E1003` |
| `Step.tc` に `record Step<'a> { run: unit -> 'a }` を持つ利用者のビルダーの `Step { run }`（`Step.tc` の中と、別のファイル） | `E1003` が 2 件（`expected Step<i64>, found Step<unit>` と `expected unit, found unit -> i64`） |
| `record Result {}` の `Result {}` | `E1003` |
| `record Result { value: i64, code: i64 }` の `Result { value }`（`code` の書き忘れ） | 同じ `E1003`。`Result { value: value }` と書いたときの `E1007`（`missing fields: code`）にならない |
| `Result { value: value }`、`Main.Result { value }`、フィールドが 2 つの `Result { value, code }`、パターンの `let Result { value } = r`、ビルダーの名前でない `Answer { value }` | 受理 |

`Step` の形は、状態・読み取り・遅延の計算を作るビルダーの普通の書き方です。

- 原因（行番号は HEAD `53d32133` のもの）: `src/computation.rs` の `expand`（207〜210 行）は、フィールドがないか、省略記法のフィールドが 1 つだけの `ExprKind::Record` を、`empty_block_is_computation`（`src/check/names_lookup.rs` の 1070 行）が真ならコンピュテーション式に変えます。この関数は、`builder_name` が std を含めてどれかのビルダーを見つけると真を返し、同じ名前のレコードがあるかどうかを見ません（見るのは、小文字で始まる名前だけです）。
  1 つの変数だけのコンピュテーション式 `Result { u }` は、`u` が `unit` のときだけ型が合い、`Zero` を返します。C15 は、この書き方との互換のために今の規則を選びましたが、仕様には書かれていません。

- 見つけ方: `expand` をモデルに写すときに、ソースを読んで見つけました。モデルは反例に関わらないので、付録はありません。

## 進め方

1. `empty_block_is_computation` に、省略記法のフィールドの名前（なければ `None`）を渡し、ビルダーを探す前に、次のどちらかなら偽（レコードリテラル）を返します。
   - `Name { x }`: `Name` が型の名前の解決（`type_choice`）でレコードに決まり、そのレコードに `x` という名前のフィールドがある。フィールドがほかにもあれば、レコードリテラルの検査が `E1007` で足りないフィールドを伝える。
   - `Name {}`: `Name` が同じファイルで宣言したフィールドのないレコードに決まり、見つかったビルダーが std のものである。利用者の `Name.tc` があるときは、仕様（04 章の「構文・評価順序・所有権」: 「空の波括弧を持つ `Name {}` は、同一プロジェクト内に `Name.tc` が存在する場合は空のコンピュテーション式」）のとおり、今のままコンピュテーション式とする。

   `Names` はレコードのフィールドを持たないので、`record_aliases` を作る場所（`src/check.rs` の 6816〜6822 行）で、レコードの完全名からフィールドの名前の一覧への表を足します。
   `Result { u }` のように、レコードのフィールドの名前と違う変数だけの本体は、今と同じくコンピュテーション式のままです。意味が変わるのは、レコードのフィールドと同じ名前の `unit` の変数を 1 つだけ書いた計算と、空のレコード `Result` を宣言したファイルで、std の計算として書いた `Result {}` だけです。

2. 文書を直して `node scripts/gen-docs.mjs` を実行します。
   - 04 章の「構文・評価順序・所有権」の `Name {}` の文と、`docs/architecture/03-frontend-and-types.md` の「空の `Name {}` 構文は」の文: 手順 1 の規則。
   - 05 章の「配列・連結リストとレコード」: 「空の更新 `{ point with }` やフィールド名のみを記述する省略記法はサポートされていません」から、省略記法の部分を消す。01 章と実装は `{ p with x }` を受理する。
   - `tsuzuri-docs/docs/types/records.md`: 「`{ x }` のようなフィールド名省略記法はありません」を、省略記法の説明に変える。

3. `tests/generic_records.rs` の `c15_record_field_punning_matches_explicit_ir_and_diagnostics` の隣に、受け入れ条件の形のテストを足します。

## 受け入れ条件

- [ ] `Main.tz` を `tsuzuri run` で実行すると `1 2` を表示する。
- [ ] 表の最初の 4 行の書き方を `tsuzuri check` が受理し、`short` の LLVM IR が `long` と同じになる。
- [ ] 表の 5 行目の書き方（`code` の書き忘れ）が、`E1007`（`missing fields: code`）になる。
- [ ] `def f :: unit -> Result<unit, string> = \u -> Result { u }` が、`record Result` を宣言しないファイルでも、`record Result { value: i64 }` を宣言して結果の型を `std::Result<unit, string>` と書いたファイルでも、今と同じようにコンピュテーション式として受理される。
- [ ] 利用者の `Step.tc` があるときの `Step {}` が、今と同じように空のコンピュテーション式になる。
- [ ] `cargo nextest run --locked --test suite_types generic_records::` と `cargo nextest run --locked --test suite_frontend computations::` が通る。

## 対象外

- `expand` に来る前に決まる書き方（フィールドを 2 つ以上書いたリテラル、`Name { x: e }`、`Module.Name { x }`）。今も正しくレコードになる。
