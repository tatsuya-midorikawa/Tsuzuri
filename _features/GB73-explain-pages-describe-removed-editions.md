# GB73: `tsuzuri explain` のページが、廃止した edition への移行や `--edition`・`--warn canonical` を勧め、そのとおりにするとコンパイラが拒否する

| 項目 | 内容 |
| --- | --- |
| ID | GB73 |
| 分類 | 不具合（文書。コンパイラに埋め込んだ診断の説明が、今の言語と違う） |
| 優先度 | P3（プログラムの動作は正しい。診断の直し方を読んだ利用者が、使えないコマンドと設定を試す） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW28](../_perfs/PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md) |
| 関連 | G81・G23・NC17・GA86（`mutate_immutable_value.md` の `## Why` に、捕捉した変数の説明を足す） |
| 親 | [PW28](../_perfs/PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md) |
| 状態 | todo |
| 起票 | 2026-12-23（診断コードのページの記述を 1 つずつコンパイラで試して見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（今の言語に説明を合わせるだけで、診断コードも kind も変えない） |
| 影響 | `tsuzuri explain <コード>` と `tsuzuri explain <kind>` の 16 ページ |
| 主な影響ファイル | `src/explain/codes/`（12 ページ）, `src/explain/`（4 ページ）, `tests/explain.rs`, `docs/language/03-types-and-memory.md`, `docs/language/05-control-and-expressions.md`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

### A. edition を前提にした 14 ページ

- 再現: `tsuzuri explain E0004` は「Migrate a 2026 package with `tsuzuri fix --edition 2027 --from 2026 PATH`」、`tsuzuri explain W1007` は「With `--warn canonical`」、`tsuzuri explain W1013` は「add `edition = "2028"` in `Tsuzuri.toml`」と書いています。そのとおりにした結果は次のとおりです。

```text
$ tsuzuri fix --edition 2027 --from 2026 .
<command line>:1:1: error[E2000]: unknown option '--edition' for fix; supported: --applicability, --dry-run, --json
$ tsuzuri check Main.tz --warn canonical
<command line>:1:1: error[E2000]: unknown warning 'canonical' for --warn; supported: implicit-copy, untrusted-extern, unwrap
$ tsuzuri check .
Tsuzuri.toml:4:1: error[E0002]: unknown package key; expected name, version, or namespace
  4 | edition = "2028"
```

- 期待する結果と根拠: ページは、今の 1 つの言語仕様だけを説明するはずです。`docs/language/01-overview-and-declarations.md` の「ローカルパッケージ」は「`[package]` セクションが受理するキーは `name`、`version`、`namespace` の 3 つのみであり」「単一の現行言語仕様で解析されます」と書き、`tests/editions.rs` は、このキーとオプションが拒否されることを確かめています。
- 直すページ:

| ページ | 今の誤り |
| --- | --- |
| `codes/E0004.md` | 題名と直し方の 2 項目。「What it covers」の、`for` の範囲の `..` も誤り（B を参照） |
| `codes/E0002.md` | `Tsuzuri.toml` の `edition` を有効なキーとして 2 か所で挙げる |
| `codes/E1005.md`・`codes/E1012.md`・`codes/E1021.md` | 規則を「in edition 2026」「in edition 2027」で分ける |
| `codes/E2008.md` | 題名、`tsuzuri fix --edition` の失敗の説明、直し方の 2 項目、「See also」の `migration_edition_*` |
| `codes/W1007.md`・`codes/W1012.md`・`codes/W1013.md` | 今は発行されないコードを、発行されるように説明する。`docs/language/07-diagnostics.md` は 3 つとも「予約済み診断コード」と書いている |
| `codes/W1014.md` | `^` を「In edition 2028」と限り、ほかの edition での直し方も示す |
| `assign_to_immutable_place.md`・`mutate_immutable_value.md`・`refutable_binding_pattern.md`・`slice_must_be_borrowed.md` | 規則を edition で分ける |

### B. 今の言語と違う 4 つの文

- 再現プログラム（`Main.tz`）: 4 つのページが「できない」と書くことだけをしています。

```text
record Point { x: i64 } deriving (Arbitrary)

const def double :: i64 -> i64 = \x -> x * 2
const def middle :: i64 -> i64 = \x ->
    let xs: [i64; 3] = [x, x + 1, x + 2]
    let part = ref xs[1..<2]
    part[0] |> double
const C: i64 = middle 5

let mut v: [i64; 3] = [1, 2, 3]
let r = ref mut v[1..<3]
r[0] = 40
let mut sum = 0
for i in 0 .. 2 do
    sum = sum + v[i]
$"{sum} {C}"
```

- 実際の結果: `tsuzuri run Main.tz` は `44 12` を表示します。

| ページの文 | 今の言語 |
| --- | --- |
| `codes/E0004.md`: 正準形でない書き方に「a bare `..` as the last operator of a `for` range」を挙げる | `for i in 0 .. 2` を受理し、終端を含む |
| `codes/E1005.md`: 「index a fixed-length array instead of iterating or exclusively slicing it」 | `ref mut v[1..<3]` を受理する（`docs/language/05-control-and-expressions.md` の固定長配列の節にある）。反復できないことは正しい |
| `codes/E1025.md`: 「Derive only `Eq`, `Ord`, `Display`, `Hash`, `Default`, `Encode`, and `Decode`」 | `deriving (Arbitrary)` も受理する。`E1025` のメッセージも「only Eq, Ord, Display, Hash, Default, Encode, Decode and Arbitrary can be derived」 |
| `codes/E1026.md`: 「without pipes, borrows, or `@checked` operations」 | `const def` の本体で、`\|>` と共有スライスの借用を受理する。`@checked`、`ref mut` の借用、`ref` の引数、部分適用が `E1026` なのは正しい |

- 原因: G81 が edition を廃止したときに、`src/explain/` のページが直されませんでした。`tests/explain.rs` は、kind のページの `Bad`・`Good` の例をコンパイルしますが、コードのページの文と、文に出てくるコマンドは確かめません。
- 見つけ方: モデルは使わず、診断コードの 74 ページの記述を短いプログラムにして実行しました。付録はありません。

## 進め方

1. 16 ページを書き直します。
   - edition で分けた規則は、今の規則（旧 edition 2028 の側）だけを残します。
   - `W1007`・`W1012`・`W1013` は、発行されない予約済みのコードであることと、代わりに起きること（`E0004`、`E1021`、`..` が終端を含むこと）を書きます。
   - B の 4 つの文を、表の右の列に合わせます。
   - 診断の kind（`migration_edition_*` など）は、G23 の約束で残すので削除しません。「See also」から外すだけにします。
2. `tests/explain.rs` に、`KIND_PAGES` と `CODE_PAGES` のすべてのページについて次を確かめるテストを足します。
   - `edition` の語（大文字と小文字を区別しない）を含まない。
   - バッククォートの中の `--` で始まるオプションが、すべて `tsuzuri --help` の出力にある。例外は 2 つで、理由を付けた表に書く。`unknown_option.md` の `--release` は、間違ったオプションの例である。`E2006.md` と `E2011.md` の `--doc` は、`tsuzuri test` が受理するが、`--help` に載っていない。
   - `E1025.md` が、`E1025` のメッセージの挙げるクラスをすべて含む。
3. `docs/language/03-types-and-memory.md`（150・173・179 行）と `docs/language/05-control-and-expressions.md`（390・465・470・560 行）に残る「2027 の」「2027 は」「2027 以降は」を消し、`docs/architecture/04-ownership-and-lowering.md`（403・434・451・577 行）の「2026 の」「2027 の」「2026 では」「2027 では」も今の 1 つの規則に直して、`node scripts/gen-docs.mjs` を実行します。

## 受け入れ条件

- [ ] `grep -rniE "edition|--warn canonical" src/explain/` が 0 件になる。
- [ ] `grep -nE "202[67] (の|は|では|以降)" docs/language/*.md docs/architecture/*.md` が 0 件になる。
- [ ] 手順 2 のテストが、今のページでは失敗し、直した後に通る（`cargo nextest run --locked --test suite_frontend explain::`）。
- [ ] B の `Main.tz` が `44 12` を表示し、`E0004`・`E1005`・`E1025`・`E1026` のページに、これを禁止する文がない。
- [ ] `node scripts/gen-docs.mjs --check` が通る。

## 対象外

- 利用者の入力からは使われない内部の文と型（`src/parser.rs` の `EDITION_2028_RANGE_HELP`、`src/canonical.rs` の `BareSliceRangeMeaningChanged` の文、`Edition` 型）。G81 が、単体テストのために残すと決めている。
