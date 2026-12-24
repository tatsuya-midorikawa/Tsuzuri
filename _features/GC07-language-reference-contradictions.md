# GC07: 言語仕様・アーキテクチャ文書・`tsuzuri-docs`・`E1015` のメッセージに、今のコンパイラと違う説明が残っている

| 項目 | 内容 |
| --- | --- |
| ID | GC07 |
| 分類 | 不具合（文書と診断メッセージ。後のチケットの変更が、文書の一部にしか反映されていない） |
| 優先度 | P3（生成されるコードは正しい。文書どおりに書いたプログラムがコンパイルエラーになるか、使える機能を使えないと読まれる） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW28](../_perfs/PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md) |
| 関連 | A45・A52・E38・GA39・NC01・NC03・NS04・PM13・PM15・PM20・PR67・PR68・PR69・PR71・PR73・TZ09・GA87・GA88、GC34、GB08、GD04 |
| 親 | [PW28](../_perfs/PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md) |
| 状態 | todo |
| 起票 | 2026-12-23（文書の文とコンパイラの動作を比べて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1 の案 A（匿名共用体の正準順序は、今の実装のまま文書に書く）と D2 の案 A（`tsuzuri test` で簡約と融合が動かないことを文書に書く） |
| 影響 | 言語仕様、アーキテクチャ文書、`tsuzuri guide` の出力、`tsuzuri-docs` を読む利用者と、`E1015` のメッセージに従う利用者 |
| 主な影響ファイル | `docs/language/01-overview-and-declarations.md`, `docs/language/03-types-and-memory.md`, `docs/language/04-computation-and-concurrency.md`, `docs/language/05-control-and-expressions.md`, `docs/language/06-numerics-recursion-abi.md`, `docs/architecture/01-overview-and-principles.md`, `docs/architecture/03-frontend-and-types.md`, `docs/architecture/04-ownership-and-lowering.md`, `docs/architecture/05-llvm-wasm-and-abi.md`, `docs/architecture/06-verification-and-roadmap.md`, `docs/benchmarks.md`, `guide/language.md`, `src/polymorph.rs`, `src/ownership/checker_body.rs`, `src/anonymous_union.rs`（コメント）, `tests/winres.rs`, `tests/compact_strings.mjs`, `tests/diagnostic_baseline/baseline.jsonl`, `scripts/check-cli-docs.mjs` と、`tsuzuri-docs` リポジトリの表 C のページ |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）。文書が「できない」と書くこと、または書いていないことをまとめたものです。

```text
record Money { cents: i64 }
instance Add<Money> { fn add l r = Money { cents: l.cents + r.cents } }

def rest :: own [|string|] -> [|string|] = \xs -> match xs with
    | _ :: tail -> tail
    | _ -> [||]

def main :: unit -> i32 = \() ->
    // 外側の `let mut` に、ラムダの中から代入する
    let mut total = 0
    [1, 2, 3] |> Array.iter (\x -> total = total + x)
    // `a` は `+` の後も使える
    let a = Money { cents: 10 }
    let b = a + Money { cents: 20 }
    // 文字列のリストの `tail` を所有値として取り出す
    let tail = rest [|"a", "b", "c"|]
    do! IO.puts $"{total} {a.cents} {b.cents} {List.len (ref tail)}"
    // 1,024 より大きい容量
    let mut small: SmallVec<i64, 1025> = SmallVec.empty()
    for i in 0 ..< 1025 do SmallVec.push_mut i (ref mut small)
    do! IO.puts $"{SmallVec.is_inline (ref small)}"
    // 整数以外の `Monoids.Sum`
    let shares = [Monoids.Sum { value: 0.25r }, Monoids.Sum { value: 0.5r }]
    do! IO.puts $"{(Array.fold_monoid (ref shares)).value}"
    // 匿名共用体の順序: 固定小数点と有理数は、文字より後ろ
    let decimals: [(d64 | char)] = ['a', 1.50m]
    let fixed: [(fix64<2> | char)] = ['a', 1.50fx]
    let ratios: [(r64 | char)] = ['a', 1.50r]
    do! IO.puts $"{Array.sort (ref decimals)} {Array.sort (ref fixed)} {Array.sort (ref ratios)}"
    // 引数の順は、`Fixed.clamp` だけ下限・上限・値。下限が上限より大きいとトラップする
    do! IO.puts $"{Int.clamp 7 0 5} {Math.clamp 7.0 0.0 5.0} {Fixed.clamp 0.00 5.00 7.25fx}"
    do! IO.puts $"{Fixed.clamp 5.00 0.00 7.25fx}"
    0
```

- 実際の結果: コンパイルが通ります。出力は、既定・`-O0`・`-O0 --backend llvm`・`-O3` で同じです。最後の `Fixed.clamp` は、下限が上限より大きいのでトラップします。

```text
6 10 30 2
true
3/4
[1.5, 'a'] ['a', 1.50] ['a', 3/2]
5 5 5.00
trap: numeric runtime trap at Main.tz:32:20
```

- 期待する結果: 文書が、この動作と同じことを書いているはずです。違う文は次のとおりです（行番号は HEAD `53d32133` のもの。「01」は `docs/language/` の 01 章、「設計 03」は `docs/architecture/` の 03 章）。

### A. 言語仕様と、同じ内容のアーキテクチャ文書

| 場所 | 今の説明 | 実際の動作と確かめ方 |
| --- | --- | --- |
| 01 の 1387 行、05 の 99・850 行、設計 03 の 170 行 | ラムダの引数と `for` のパターンの網羅性は検査せず、実行時にトラップする | `for Some x in`、`\x when x > 0 -> …`、`let! (Some x)` は、どれも `E1021`。05 の 142 行は正しい |
| 05 の 137 行、設計 03 の 179 行 | 05 は「全ケースを並べた `match` にはトラップのコードを出力しない」、設計 03 は「トラップは常に残る」 | 共用体そのものの `match` にはトラップがなく、`ref` を通した `match` には残る（`-O0` の IR）。条件は設計 04 の 147 行が正しい |
| 05 の 1178・1184・1261・1309 行 | `HashMap`・`HashSet`・`PriorityQueue`・`Arena` の `iter` は `Seq<…>` を返す | `Seq` の注釈は 4 つとも `E1003`。返るのは `HashMap.Iter<…>` などのレコード。`Seq` が要るときは `Seq.of_iter` を使う |
| 01 の 1267・1269・1872 行、03 の 32・259〜262・273・277〜281・290・325・326・333・343・350・418・678 行、05 の 699〜701・807・858・924・930・931・937・938・1167・1175・1177・1178・1181・1184・2328・2331 行 | `&x`・`&mut x`・`&*x` を、使える構文として説明する（`String.len &text`、`Map.at 1 (&map)` など） | `E0004`。03 の 245 行は正しい。03 の 678 行の例は `E1014` ではなく、01 の 1872 行の `Hold of &i64` は `E1013` ではなく、`E0004` になる |
| 01 の 1611 行 | 算術演算とビット演算のクラスは、値そのものを受け取る | 利用者が定義した型のオペランドは貸し出される。`a + b` の後も `a` を使える。組み込みの型は値のまま |
| 01 の 1394 行 | 匿名関数から、外側の `let mut` に代入できない | コールバックとして直接書いたラムダからは代入できる。03 の 492 行が正しい |
| 04 の 244 行、設計 06 の 127 行 | コールバックの特殊化は 1,024 個まで | 関数 1 つにつき 256 個、プログラム全体で 16,384 個（`src/call_specialization.rs` 3〜4 行）。1,200 個の関数がそれぞれ別のラムダを `own` の引数に渡すプログラムで、`tsuzuri check --report specialization` は「2400 workers, 0 refused calls」と報告する |
| 設計 05 の 133 行 | WASM で、0 バイトの要求も容量 32 のブロックを取る | 0・1・16 バイトの要求はどれも 16 バイト間隔で並び、17 バイトは 32 バイト間隔。設計 04 の 602 行が正しい |
| 04 の 415 行、設計 04 の 384 行 | WebAssembly の tzroutine と `Routine.scope` は `E2000` | `--wasm-feature jspi` を付けると、どちらも動く。付けなければ `E2000`。04 の 384 行が正しい |
| 設計 01 の 112・113 行、設計 03 の 306・504・669・670・678・679 行、設計 04 の 58・149 行、`docs/benchmarks.md` の 188 行、`tests/compact_strings.mjs`・`tests/compact_strings_raw.mjs` の先頭と `tests/strings.mjs` の 242 行のコメント | `TSUZURI_STRINGS` で文字列の形式を選べ、既定は `utf16` | この環境変数は無視される。未設定・`utf16`・`compact`・`nonsense` の IR は同じ。01 の 143 行が正しい |
| 05 の 1624 行 | 整列は、長さ 16 の小さな列に挿入ソートを使う | 20 要素のブロックに挿入ソートを使い、回転でマージする（`std/Array.tz` 2013 行から）。`Vec.sort`・`Vec.sort_range`・`Array.sort_mut` は作業領域を確保しない。`Array.sort` と `Vec.sort_with` は、1,000 個の `i64` で 16,000 バイトを確保する |
| 04 の 381 行、設計 03 の 464 行 | tzroutine のスタックは既定 1 MiB で、ガードは 128 KiB | 48 KiB・128 KiB・1 MiB の 3 種類で、ガードは 16・16・128 KiB。`TSUZURI_TZROUTINE_STACK_KIB` は 3 種類すべてを上書きする。設計 05 の 224〜226 行が正しい |
| 05 の 1271 行 | `SmallVec` の `N` は 1,024 まで | 65,536 まで（`src/check.rs` 93 行）。ほかに、全体の大きさ 64 KiB の上限がある |
| 01 の 433 行（98 行にも `.tzlib` の記述がない） | `tsuzuri watch` は `.tzlib` の差し替えを監視しない | 差し替えると、2 回目の実行が始まる |
| 06 の 689 行 | マニフェストの例の名前空間が `http://schemas.microsoft-com/…` | `http://schemas.microsoft.com/…` の誤り。`tests/fixtures/windows_resources/app.manifest` との違いはこの行だけ。Windows での影響は確かめていない |
| 05 の 95 行 | `const` の初期化式の `return` は `E1023` | `const LIMIT: i64 = return 3` は `E1026` |
| 05 の 1239〜1253 行 | 1223〜1238 行の内容を古い言い回しでくり返す。1238 行と 1253 行は、並行の `HashMap` を未実装と書く | 同じ章の 1477 行が `SyncMap` を説明している |
| 06 の「数学 API」（151 行） | 組み込み関数 23 個の説明がない | `Math` の `acosh`・`asinh`・`atanh`・`cosh`・`degrees`・`expm1`・`floor_div`・`floor_mod`・`fmod`・`frexp`・`ieee_remainder`・`ldexp`・`log1p`・`logaddexp`・`logaddexp2`・`modf`・`nextafter`・`radians`・`sign`・`signbit`・`sinc`・`sinh`・`tanh` |
| 06 の 77 行 | `Fixed.clamp` は名前だけを書く | 引数は下限・上限・値の順で、`Int.clamp` と `Math.clamp`（値・下限・上限）と違う。下限が上限より大きいとトラップする（`src/llvm/emitter_expr.rs` 8081 行） |
| 01 の 1934〜1940 行（Canonical Stream の表）と 1961 行（匿名共用体の正準順序） | 固定小数点数、有理数、C の関数ポインタ（順序だけ）がない | D1 を参照 |
| 設計 04 の 472 行の最後の文 | `tsuzuri test -O1..-O3` でも同じ簡約・融合が動く | D2 を参照 |

`guide/language.md`（`tsuzuri guide` の出力）の 42 行は、自己末尾呼び出しが、借用（`ref T`）や関数値を取るとループにならないと書いています。実際には、`ref mut`、関数値、`ref xs[1..]` を渡す呼び出しも、`-O0` でループになります。条件は 06 の 370〜380 行が正しく書いています。

### B. 診断メッセージ

`src/polymorph.rs` 4350 行の `E1015` は、次のプログラムで「write '&x' to borrow the reference itself or '&*x' to reborrow」と勧めます。

```text
def g :: ref string -> i64 = \t -> (\x -> { let y = ref x; let z: ref string = x; String.len z }) t
```

勧めに従って `String.len &*t` のように書くと、`E0004` が 2 件出ます。`src/ownership/checker_body.rs` の `E1014` のメッセージ（1852・1884・1911・1928 行）も `'&mut'` を挙げます。

### C. `tsuzuri-docs`

| 場所 | 今の説明 | 実際の動作 |
| --- | --- | --- |
| `tsuzuri-docs/docs/expressions/computation-expressions.md` 279 行、`tsuzuri-docs/docs/stdlib/collections/array.md` 349 行 | 特殊化は 1,024 個まで | 表 A の 04 の 244 行と同じ |
| `tsuzuri-docs/docs/ownership/memory-layout.md` 10・88・92 行、`tsuzuri-docs/docs/compiler/options.md` 77・204 行、`tsuzuri-docs/docs/stdlib/testing/alloc.md` 94 行 | 既定のアロケータは `system` | 64 ビットネイティブの単独の実行ファイルでは `small`。既定の実行ファイルに `tz_small` のシンボルが 7 個あり、`--allocator system` では 0 個。`tsuzuri test` の既定は `system` |
| `tsuzuri-docs/docs/ownership/memory-layout.md` 112 行 | WASM のブロックは 16 バイトのヘッダを含み、最小 32 バイト | 表 A の設計 05 の 133 行と同じ |
| `tsuzuri-docs/docs/expressions/functions.md` 227 行 | `ref mut`、関数値、`mut p`、切り直したスライスの自己末尾呼び出しは、通常の呼び出しになる | ループになる。例外は 06 の 370〜380 行の 5 つ |
| `tsuzuri-docs/docs/types/anonymous-unions.md` 35 行 | 正準順序に固定小数点数・有理数・C の関数ポインタがない | D1 を参照 |
| `tsuzuri-docs/docs/stdlib/collections/small-vec.md` 183 行 | `N` は `0..=1024` | 65,536 まで。同じページの 12 行は正しい |
| `tsuzuri-docs/docs/stdlib/numeric/tensor.md` 215 行 | `Tensor.diagonal` は 2 次元以上のビューを受け取る | 2 次元だけを受け取る。形が `[2, 2, 2]` のテンソルではトラップする（`std/tensor/01-types-and-views.part` 1320 行の `assert`）。1313 行の説明が正しい |
| `tsuzuri-docs/docs/stdlib/core/monoid.md` 33・37〜40 行 | `Sum`・`Product`・`MaxOf`・`MinOf` は整数だけ | `Integer` を求めるのは `BitAnd`・`BitOr`・`BitXor` だけ（`std/Monoids.tz` 28・33・38・47 行） |
| `tsuzuri-docs/docs/expressions/pattern-matching.md` 191 行、`tsuzuri-docs/docs/stdlib/collections/list.md` 42 行 | 要素が Copy でないリストの `tail` は所有値として取り出せない（`E1012`）。取り出すと複製する | 所有するリストからは、複製せずに取り出せる。05 の 165〜170 行が正しい |
| `tsuzuri-docs/docs/modules/namespaces-and-modules.md` 72・154 行 | `Domain/Result.tz`、`namespace App::Result`、`Domain/Billing/Invoice.tz` は使える | `App` が既定の名前空間のとき、3 つとも `E1011`。01 の 303 行が正しい |
| `tsuzuri-docs/docs/compiler/stability.md` 79 行、`tsuzuri-docs/docs/compiler/directives.md` 95 行 | `api-diff` は `--target` を取らず、ほかのターゲットの変更を報告しない。`directives.md` は `tsuzuri doc` も同じと書く | どちらも `--target` を取る。`api-diff` は、`[windows]` の破壊的変更を報告して終了コード 1 を返す。01 の 227 行が正しい |

`Fixed` と `Rational` の関数の説明は `tsuzuri-docs` にありません。`scripts/check-cli-docs.mjs` の `STD_PAGES` は `numeric` の下の `fixed.md` と `rational.md` を挙げますが（126 行と 161 行）、2 つのファイルはなく、`--reference-dir` を付けた検査も通ります。

- 原因: 関連に挙げたチケットが動作を変えたとき、その機能を主に説明する節だけが直され、同じ内容を書いたほかの節とページが残りました。どの検査も、文書の文の意味を実行結果と比べていません。
- 見つけ方: 文書の文ごとに小さいプログラムを実行して比べました。モデルの反例ではないので、付録はありません。

## 決定事項

- **D1 匿名共用体の正準順序**: `src/anonymous_union.rs` の `rank`（129〜163 行）は、C の関数ポインタを 25、固定小数点数を 26、有理数を 27 とし、`Rc`／`Arc` の 24 の後ろに置きます。127 行のコメントと設計 04 の 67 行は「`Type` の宣言順」と書きますが、`Type` の宣言では、固定小数点数と有理数は 10 進浮動小数点数の直後です。このため、再現プログラムの `d64` は `char` の前、`fix64<2>` と `r64` は `char` の後に並びます。
  - 案 A（既定）: 今の順序を文書とコメントに書く。プログラムの動作は変わらない。
  - 案 B: `rank` を宣言順に直す。数値の型が 1 か所にまとまるが、これらの型を含む匿名共用体の `Ord` の結果と `Hash` の値が変わる。
- **D2 `tsuzuri test` での簡約**: `src/main.rs` 2594〜2599 行は、`-g` がなければ常にオーバーフローの報告を有効にし、`src/test_runner.rs` 983〜986 行は、報告が有効なら簡約を実行しません。`tsuzuri test -O3` の IR は、`--allow-overflow` を付けても、`TSUZURI_SIMPLIFY` の `on` と `off` で同じでした。`tsuzuri build -O3` の IR は違います。
  - 案 A（既定）: 設計 04 の 472 行を「オーバーフローを報告する `tsuzuri test` では簡約と融合を実行しない」に直す。
  - 案 B: `--allow-overflow` のときは報告を無効にし、簡約を実行する。テストを速くできる可能性があるが【推定】、オーバーフローの報告が出なくなる。

## 進め方

1. 表 A の文を、章のファイル（`docs/language/*.md` と `docs/architecture/*.md`）で直します。正しい説明がほかの節にあるときは、その節へのリンクに置き換えます。`docs/language.md` と `docs/architecture.md` は直接編集せず、`node scripts/gen-docs.mjs` で作り直します。
2. 記号の例は、03 の 245〜253 行の対応表のとおり、`&x` を `ref x`、`&mut x` を `ref mut x`、`&*x` を `ref x`、`*x` を `deref x` に書き換えます。2 つの形式を混ぜて使えると書いた 03 の 259〜262 行の説明は削ります。Rust と比べる 03 の 328 行と 480 行は、そのまま残します。
3. 06 章に関数 23 個の型・定義域・トラップの条件と、`Fixed.clamp` の引数の順とトラップを書きます。
4. `E1015` のメッセージから `&` の記法を消し、型注釈を書くことを勧めます。参照そのものを借用する書き方を勧めるなら、その書き方がコンパイルを通ることを先に確かめます。`checker_body.rs` の 4 つのメッセージからも `'&mut'` を消し、`tests/diagnostic_baseline/baseline.jsonl` などの期待値を合わせます。
5. D1 と D2 の決定を反映します。
6. `tests/winres.rs` に、06 章のマニフェストの例と `tests/fixtures/windows_resources/app.manifest` が同じことを確かめるテストを足します。
7. `tsuzuri-docs` の表 C のページを直し、`Fixed` と `Rational` のページを作ります。`STD_PAGES` のファイルがなければ、`--reference-dir` を付けた `scripts/check-cli-docs.mjs` が失敗するようにします。
8. 01 の 1611 行は GC34 も編集します。先に進むほうが直します。スタックのガードの大きさは GB08 が変えるので、書く時点の `src/runtime/tzroutine.c` の値に合わせます。

## 受け入れ条件

- [ ] 「現状」の再現プログラムが同じ結果になり、そこで使う機能を「できない」と書いた文が、表 A と表 C の場所にない。
- [ ] ``grep -nE '[(` ]&(mut |\*)?[a-zA-Z{*]' docs/language/*.md`` に残る行が、`E0004` の説明（03 の 245〜254 行の対応表を含む）か、Rust との比較か、HTML の文字参照か、ほかの言語のコードだけである。
- [ ] `grep -rn "TSUZURI_STRINGS" docs/architecture docs/benchmarks.md` に残る行が、廃止の説明だけである。
- [ ] `E1015` と `checker_body.rs` の 4 つの `E1014` のメッセージに `&` の記法がなく、`E1015` が勧める書き方に従ったプログラムがコンパイルできることをテストが確かめる。
- [ ] 上に挙げた 23 個の関数の名前が、すべてバッククォートで囲んで、`docs/language/06-numerics-recursion-abi.md` の「数学 API」の節にある。
- [ ] D1 と D2 の決定が、`src/anonymous_union.rs` のコメント、01 章、設計 04、`tsuzuri-docs` で同じ内容になっている。
- [ ] `node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs --reference-dir ../tsuzuri-docs`、変えたページの `scripts/check-docs.mjs` が通る。

## 対象外

- `tsuzuri explain` のページ（GB73）。
- `TSUZURI_RANGE_FLAGS` の既定を `off` と書く文、`identity` と `add` の部分適用の例、`const def` から呼べる文字列関数の一覧（GA88）と、「整数 API」の表にない `Int.gcd` などの 6 個の関数（GA87）。
- 相互末尾呼び出しの保証の条件（GD04）、`random.md` の `Int.max_i64`（GB74）、レコード更新の省略記法（GD34）、設計 04 の 511 行（GA89）。
- `Fixed.clamp` の引数の順を、`Int.clamp` と `Math.clamp` にそろえること。

## 追加の調査結果（2026-12-24）

HEAD `f9bf9498` のコンパイラ（`2026.12.22+stable.1`、macOS arm64）で確かめました。章のファイルと `README.md` は `53d32133` から変わっていません。原因は「現状」と同じで、記法や規則を変えたときに、一部の文と例が残りました。

### 表 A にない場所

バックスラッシュのないラムダは、`&x` と同じく `E0004` で拒否されます。`Main.tz` に `let sized = new [i64](4, i -> i)` と `Debug.print sized` を書いて `tsuzuri run Main.tz` を実行すると、次のエラーになります（`-O0` と `-O3` で同じ）。`\i -> i` に直すと `[0, 1, 2, 3]` を表示します。

```text
./Main.tz:1:26: error[E0004]: 'i ->' is not allowed; write '\i ->'
```

| 場所 | 今の説明 | 直した後の説明 |
| --- | --- | --- |
| 03 の 68 行、`README.md` の 143 行 | `new [i64](4, i -> i)` | `new [i64](4, \i -> i)` |
| 05 の 363 行 | `new [i64](count, i -> i * i)` | `new [i64](count, \i -> i * i)` |
| 05 の 452 行 | `new [\|i32\|](count, i -> (i * i) as i32)` | `new [\|i32\|](count, \i -> (i * i) as i32)` |
| `README.md` の 170 行 | `new [i32](count, i -> i as i32)` | `new [i32](count, \i -> i as i32)` |
| 05 の 396 行 | `Array.update index (old -> replacement) values` | `Array.update index (\old -> replacement) values` |
| 04 の 147 行 | `B.Using source (value -> rest)` | `B.Using source (\value -> rest)` |
| `README.md` の 99 行 | 「（`ref T`／`ref mut T`、Rust 互換の `&T`／`&mut T` も可）」 | 「（`ref T`／`ref mut T`）」 |
| `README.md` の 126 行 | 「Rust との互換性のため、`&x`／`&mut x`／`*r` や `&T`／`&mut T` という表記も同等に解釈されます。」 | この文を削る |
| 03 の 807 行 | `Maybe<&T>`、`Result<&T, E>` | `Maybe<ref T>`、`Result<ref T, E>`（どちらも受理される） |
| 01 の 1272 行、03 の 328 行 | `a *b` は、関数 `a` に `*b` を渡す関数適用になる | `a *b` は、`*` の位置の `E0004`（`write 'deref'`）になる。積は `a * b` か `a*b` と書く |
| 設計 03 の 112〜116 行 | 記号の記法とキーワードの記法は、同じ型付き IR になる | 「記号の記法は、`src/canonical.rs` の `rejections` が `E0004` で拒否する」を足す |
| 01 の 1735 行（ジェネリックなレコードの例） | `def swap :: Pair<'a, 'b> -> Pair<'b, 'a>` | `def swap :: own Pair<'a, 'b> -> Pair<'b, 'a>`。今の例は `swap p` の位置の `E1005`（`no instance for Copy<string>`）になる。`own` を付けると、例の全体が `42` を表示する |

最後の行の原因は、A18 が無修飾の引数を共有借用に変えたことです。同じ原因の例を集めた GA88 には、この例がありません。

### 表 C にない場所

| 場所 | 今の説明 | 直した後の説明 |
| --- | --- | --- |
| `tsuzuri-docs/docs/stdlib/numeric/tensor.md` 214 行（`Tensor.diag`） | 「1D ビューからは対角行列を生成、2D ビューからは第 `k` 対角線を抽出」 | 「1D ビューの要素を第 `k` 対角線に置いた 2D テンソルを生成（ほかのランクはトラップ。対角線の抽出は `Tensor.diagonal`）」 |

`Tensor.diag 0` に `[2, 2]` のビューを渡すと、`std/tensor/01-types-and-views.part` の 1299 行の `assert` でトラップします（`trap: assertion failed`、`-O0` と `-O3` で同じ）。`[1, 2]` のビューでは `[1, 0, 0, 2]` になります。

### 「進め方」の変更

- 1 に `README.md` を足します。`README.md` は章のファイルから作られないので、直接編集します。
- 2 に、上の表の書き換えを足します。2 は 03 の 328 行をそのまま残すと決めていますが、この行は Rust との比較ではなく、今の動作と違うので直します。480 行は残します。
- 7 に、`tensor.md` の 214 行を足します。

### 追加する受け入れ条件

- [ ] ``grep -nE '(new \[[^`]*\]\([^,`]*, |Array\.update index \(|Using source \()[a-z_]+ -> ' docs/language/*.md README.md`` が 0 行になる（今は 7 行）。
- [ ] 2 つ目の受け入れ条件の `grep` を ``grep -nE '[(`< ]&(mut |\*)?[a-zA-Z{*]' docs/language/*.md README.md`` に替えても、残る行の条件が成り立つ（今は 03 の 807 行と `README.md` の 99・126 行が増える）。
- [ ] `docs/language.md` と `README.md` の、`text`・`tsuzuri`・言語名なしのコードブロックを 1 つずつ `Main.tz` にして `tsuzuri check` に渡すと、`E0004` が 0 件になる（今は 131 個のうち 6 個）。
- [ ] 01 の 1272 行と 03 の 328 行が `a *b` を、設計 03 の 112〜116 行が記号の記法を、`E0004` になると説明している。
- [ ] 01 の 1735 行を含む例が `42` を表示する。
- [ ] `tensor.md` の 214 行と 215 行が、`Tensor.diag` は 1D、`Tensor.diagonal` は 2D のビューだけを受け取ると書いている。
