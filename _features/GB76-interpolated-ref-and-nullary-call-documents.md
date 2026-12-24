# GB76: 文書が、受理される補間 `$"{ref (f x)}"` を `E1013` と書き、`E1006` になる `Fft.options ()` を正しい呼び方として書いている

| 項目 | 内容 |
| --- | --- |
| ID | GB76 |
| 分類 | 不具合（文書。補間の借用の規則と、引数のない関数の型と呼び方の誤り） |
| 優先度 | P3（コンパイラの動作は正しい。`Fft` のページのとおりに書くとコンパイルできない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW28](../_perfs/PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md) |
| 関連 | D07・D13・NC09 |
| 親 | [PW28](../_perfs/PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md) |
| 状態 | todo |
| 起票 | 2026-12-23（仕様とリファレンスの記述を 1 つずつコンパイラで試して見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（今の動作に文書を合わせるだけ） |
| 影響 | 仕様の「文字列補間」の節と、`tsuzuri-docs` の 4 ページ |
| 主な影響ファイル | `docs/language/03-types-and-memory.md` と、`tsuzuri-docs` リポジトリの 4 ページ（「現状」の A と B に示す） |
| 再現 | 「現状」を参照 |

## 現状

### A. 補間の中の `ref` を付けた一時値

- 再現プログラム（`Main.tz`）:

```text
def label :: i64 -> string = \n -> "n" + str n
let inline = $"{ref (label 5)}"
let array = $"{ref (Array.init 3 (\i -> i))}"
$"{inline} {array}"
```

- 実際の結果: `-O0`・`-O3`・`-O0 --backend fast` のどれでも、`n5 [0, 1, 2]` を表示します。
- 文書の記述: `docs/language/03-types-and-memory.md` の「文字列補間」（677 行）は「`ref` を付けた一時値は `E1013`」と書き、`tsuzuri-docs/docs/syntax/string-interpolation.md`（178 行）は、`E1012`／`E1013`／`E1014` の原因に「一時値への明示 `ref`」を挙げています。
- 正しいのはコンパイラです。同じ節が、`ref` のない一時値を「一時値として評価して隠れた領域へ置き、結合後に drop します」と書いていて、`ref` を付けた一時値も同じ扱いになります。`$"{ref (label 5):>5}"` と `u8$"{ref (label 5)}"` も受理されます。補間の外の `let r = ref (label 5)` と、補間の中の `$"{ref mut (label 6)}"` は `E1013` で、これは正しい動作です。
- 次の行（678 行）の例 `$"{x}{bump (&mut x)}"` は、`&mut` が今は使えない書き方（`E0004`）です。`$"{x}{bump (ref mut x)}"` と書くと、本文のとおり `E1014` になります。

### B. 引数のない関数の型と呼び方

- 再現プログラム（`Main.tz`）:

```text
let o = Fft.options ()
o.axis
```

- 実際の結果: `Fft.nd_options ()` も同じ `E1006` です。`Fft.options()` と `Fft.nd_options()` は受理されます。

```text
./Main.tz:1:9: error[E1006]: cannot apply 1 arguments to a function accepting 0 arguments
  help: remove the 1 extra argument(s)
```

- 文書の記述: `docs/language/01-overview-and-declarations.md` の「匿名関数と捕捉」は「`f ()` は `unit` 型の値を 1 つ渡す呼び出しであり、引数なしの呼び出し `f()` とは厳密に区別されます」と書いています。次の行は、この区別に合いません（行番号は `tsuzuri-docs` のコミット `3d6dd08` のもの）。

| ページ | 今の記述 | 正しい記述 |
| --- | --- | --- |
| `tsuzuri-docs/docs/stdlib/numeric/fft.md` 63 行 | `Fft.options ()`、`Fft.nd_options ()` | `Fft.options()`、`Fft.nd_options()` |
| `fft.md` 153・154 行 | `unit -> Fft.Options`、`unit -> Fft.NdOptions` | `Fft.Options`、`Fft.NdOptions`。説明に「`Fft.options()` として呼び出す」と「`Fft.nd_options()` として呼び出す」を足す |
| `tsuzuri-docs/docs/stdlib/numeric/math.md` 41〜43 行（`Math.pi`・`Math.e`・`Math.zero`） | `Float<'a> => unit -> 'a`、`unit -> f64` | `Float<'a> => 'a`、`f64` |
| `tsuzuri-docs/docs/stdlib/numeric/slice.md` 76・83・90・91 行（`Slice.rest`・`Slice.all`・`Slice.rev`・`Slice.new_axis`） | `pure unit -> Slice.Sel`、`pure unit -> Slice.Axis` | `pure Slice.Sel`、`pure Slice.Axis` |

`math.md` と `slice.md` は、同じ行の説明に `Math.pi()` のような正しい呼び方があるので、誤りは型だけです。

- 原因: どちらも文の誤りです。`tsuzuri-docs` の `scripts/check-docs.mjs` はコードブロックだけをコンパイルし、本文と表は調べません。
- 見つけ方: モデルは使わず、文書の記述をプログラムにして実行しました。`tsuzuri-docs` の表で型が `unit ->` で始まる 27 個の関数を `f()` と `f ()` の両方で呼び、型の誤りがこの 9 個だけであることも確かめました。付録はありません。

## 進め方

1. `docs/language/03-types-and-memory.md` の 677 行の「`ref` を付けた一時値は `E1013`、」を「`ref mut` を付けた一時値は `E1013`、」に変え、その文の前に「`ref` を付けた一時値も、同じ隠れた領域へ置いて借用します。」を足します。678 行の `&mut x` を `ref mut x` に変え、`node scripts/gen-docs.mjs` を実行します。
2. `string-interpolation.md` の 178 行の「一時値への明示 `ref`」を「一時値への `ref mut`」に変えます。`E1013` は `ref mut` の一時値で起きるので、コードの列は変えません。
3. B の表の行を直します。型は、`std/Fft.tz`・`std/Math.tz`・`std/Slice.tz` の宣言（`pure def options :: Options` など）と同じく、引数のない形で書きます。
4. `fft.md` に、`Fft.options()` を呼んで結果を表示する `tsuzuri run=` のコードブロックを 1 つ足します。`check-docs.mjs` が実行するので、呼び方の誤りが次から検出されます。

## 受け入れ条件

- [ ] A の `Main.tz` が `n5 [0, 1, 2]` を表示し、`grep -n '、`ref` を付けた一時値は\|。`ref` を付けた一時値は' docs/language/03-types-and-memory.md` と、`tsuzuri-docs` の `grep -rn "一時値への明示" docs/` が 0 件になる。
- [ ] `$"{ref mut (label 6)}"` は今と同じく `E1013` になり、直した 2 つの文がそう書いている。
- [ ] `tsuzuri-docs` で `grep -rnE "Fft\.(nd_)?options \(\)" docs/` が 0 件になる。
- [ ] `tsuzuri-docs` で `grep -nE "^\| .(Math\.(pi|e|zero)|Slice\.(rest|all|rev|new_axis)|Fft\.(nd_)?options). .*unit ->" docs/stdlib/numeric/{math,slice,fft}.md` が 0 件になる。
- [ ] `node scripts/gen-docs.mjs --check` と、`tsuzuri-docs` の `node scripts/check-docs.mjs` に、直した 4 ページを渡した検査が通る。

## 対象外

- `Math.pi ()` と書いたときの診断。結果の型が型変数なので、`E1006` ではなく `no instance for Float<unit -> f64>`（`E1005`）になる。拒否することは正しく、文言の改善は別の変更にする。
