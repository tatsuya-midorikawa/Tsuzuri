# GE11: `Tensor.arange_f64`・`arange_f32` の説明は `stop` を含まないと書くが、丸めで `stop` 以上の要素が入ることがあり、言語仕様が `Regex.compile` の誤りの一覧とメッセージの参照先とするページには、その一覧がない

| 項目 | 内容 |
| --- | --- |
| ID | GE11 |
| 分類 | 文書（標準ライブラリの説明と `tsuzuri-docs` が、実装の結果と合わない・参照先の内容がない） |
| 優先度 | P3（欠陥 1 の結果は設計チケットの式のとおりで、欠陥 2 の実装は正しい。誤るのは文書だけである） |
| 規模 | S |
| 依存 | (GB69)（案 B を選んだときだけ、先にマージする。GB69 の C が `arange` の個数の同じ行を変える） |
| 関連 | [NC02](_completed/NC02-tensor-core-views-and-broadcasting.md)（`arange_*` の式を決めた）, [D09](_completed/D09-regex-unicode.md)（`Regex` の誤りの表を文書に載せると決めた）, [GB69](GB69-tensor-stack-cov-arange-edge-arguments.md)（同じ `arange_f64` で、商が 0 に丸められて空になる不具合を直す）, [GC07](GC07-language-reference-contradictions.md)（`tensor.md` の `Tensor.diagonal` の説明を直す）, [PR90](../_perfs/PR90-regex-find-all-quadratic-docs.md)・[PR89](../_perfs/PR89-regex-captures-cost-behind-match.md)・[GD17](GD17-regex-nullable-loop-priority.md)（`regex.md` の計算量と優先順位の文を直す）, [GA88](GA88-docs-mismatches-range-flags-generics-example-const-callable.md)（別の文書の食い違いを直す） |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 要承認: 欠陥 1 の直し方。公開の説明（`[start, stop)`）と設計チケット NC02 の式が、丸めが起きる引数で食い違う。案 A（推奨）: 式を変えず、説明に、丸めで `stop` 以上の要素が入りうることを書く。案 B: 末尾から `stop` 以上の要素を取り除く（既存のプログラムの結果の長さが変わる）。欠陥 2 は承認不要（仕様が参照する一覧を、削除前の文書から戻すだけである） |
| 影響 | 欠陥 1: 刻みが 2 進数で正確に表せない `Tensor.arange_f64`・`arange_f32` の、結果の長さか最後の要素に頼るプログラム。欠陥 2: `Regex.compile` の `offset` と `message` の意味を文書で調べる利用者とエージェント |
| 主な影響ファイル | `std/tensor/01-types-and-views.part`（`:1161`・`:1177` の説明）, `std/Tensor.tz`（自動生成）, `tests/tensor_stats.rs`, `tsuzuri-docs` の `docs/stdlib/numeric/tensor.md` と `docs/stdlib/text/regex.md` |
| 再現 | 「現状」を参照 |

## 現状

以下の結果は、`target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`、macOS arm64）で、プログラムを 1 個ずつ別のディレクトリに `Main.tz` として置いて実行したものです。Linux、Windows、x86-64 では実行していません。`tsuzuri-docs` は `3d6dd08` を調べました。

### 欠陥 1: `arange_f64`・`arange_f32` の結果に、`stop` 以上の要素が入る

`arange_f64`（`std/tensor/01-types-and-views.part:1167-1175`）は、個数を商の切り上げで、要素を積と和で求めます。`arange_f32`（`:1183-1191`）は、同じ計算を `f64` で行ってから `f32` に丸めます。

```text
        let span = (stop - start) / step
        assert (Math.is_finite span && span >= 0.0 && span <= 9007199254740991.0)
        let count = Math.ceil span as i64
        Tensor { shape: [count], data: new [f64](count, \i -> start + (i as f64) * step) }
```

最後の要素を `stop` と比べる処理はないので、`start + i * step` の丸めが `stop` に届くと、その値が結果に入ります。

再現プログラムは次のとおりです。

```text
let xs = Tensor.to_array (Tensor.arange_f64 1.0 1.3 0.1)
Debug.print xs
Debug.print (xs[xs.length - 1] < 1.3)
```

`tsuzuri run Main.tz -O0` は、標準エラー出力に次を書き、終了コード 0 で終わります。`-O3` と `-O0 --backend fast` でも同じで、wasm32 の `-O0`・`-O3` でも要素は 4 個です。

```text
[1, 1.1, 1.2, 1.3]
false
```

文書どおりなら、結果は `[1, 1.1, 1.2]` と `true` です。文書の記述は次のように食い違っています。

- `std/tensor/01-types-and-views.part:1161`（`:1177` は `f32`）: 「Evenly spaced `f64` values in `[start, stop)` separated by `step`」。
- `tsuzuri-docs` の `docs/stdlib/numeric/tensor.md:206-207`: 「`start` から `stop` 手前まで `step` 刻みの 1 次元 `f64` テンソル」。
- NC02 の仕様: 「浮動小数点版は `Math.ceil ((stop - start) / step)` が有限かつ `0 <= count <= i64::MAX` に収まることを検証してから `start + (i as f64) * step` で生成する」。実装はこの式のとおりですが、`stop` が入りうることは書かれていません。`docs/language.md` に `arange_*` の説明はありません。

| 呼び出し | 結果 | `stop` 以上の要素（`step` が負なら `stop` 以下） |
| --- | --- | --- |
| `arange_f64 1.0 1.3 0.1` | `[1, 1.1, 1.2, 1.3]` | 1 個（`stop` と等しい） |
| `arange_f64 (-1.0) (-1.3) (-0.1)` | `[-1, -1.1, -1.2, -1.3]` | 1 個（`stop` と等しい） |
| `arange_f64 0.3 0.9 0.1` | 7 個で、最後は `0.9000000000000001` | 1 個（`stop` を超える） |
| `arange_f64 0.6 1.8 0.1` | 13 個で、最後は `1.8000000000000003` | 1 個（`stop` を超える） |
| `arange_f64 1.0e16 1.0000000000000004e16 0.5` | 8 個で、最後の 2 個は `10000000000000004` | 2 個（`stop` と等しい） |
| `arange_f32 0.0f32 0.3f32 0.1f32` | `[0, 0.1, 0.2, 0.3]` | 1 個（`stop` と等しい） |
| `arange_f64 0.0 0.3 0.1`、`arange_f64 0.0 1.0 0.1`、`arange_f32 1.0f32 1.3f32 0.1f32` | 3 個、10 個、3 個 | なし |
| `arange_f64 0.0 1.0 0.25`（刻みが正確に表せる） | `[0, 0.25, 0.5, 0.75]` | なし |

`start` を 0.0〜2.9、`stop` を `start` の 0.1〜2.0 先に取った、刻み 0.1 の 600 通りの `arange_f64` では、107 通りに `stop` 以上の要素が入り、うち 2 通りは `stop` を超えます。引数の正確な値で計算すると、107 通りのうち 101 通りの最後の点は `stop` より手前にあります。この場合は個数は正しく、要素の丸めだけが `stop` に届いています。残りの 6 通りでは、商の丸めで個数が 1 つ増えています。

整数の `arange_i64` は、距離を `i64u` で計算するので丸めがなく、この問題は起きません。

### 欠陥 2: `Regex.compile` の誤りの一覧とメッセージが、参照先のページにない

- `docs/language.md:5284`（`docs/language/05-control-and-expressions.md:1562`）: 「誤りの一覧と message は言語リファレンスの Regex にあります」。リンク先は `tsuzuri-docs` の `docs/stdlib/text/regex.md` です。
- `std/Regex.tz:2398` の `compile` の説明: 「(the error tables are in the language reference)」。
- そのページの「エラー型と資源上限」（`:217-228`）には、`ErrorKind` の 3 種類と 6 つの上限の値だけがあり、メッセージと、誤りごとの `offset` の意味はありません。

`tsuzuri-docs` のディレクトリで次を実行すると、何も見つかりません（終了コード 1）。

```sh
grep -rnE 'unclosed|unmatched|nothing to repeat|exceeds 1000|unknown flag|unknown escape' docs
```

一覧は以前ありました。この文書がこのリポジトリの `_tsuzuri/language-reference/` にあったときの「エラー」と「資源上限」の節に、条件・メッセージ・`offset` の表があり、`tsuzuri-docs` へ移した 2026-11-26 の `7052b18d` で消えています。移す前の内容は、このリポジトリで次のコマンドを実行すると読めます。

```sh
git show '7052b18d^:_tsuzuri/language-reference/built-in-types-and-modules/regex.md'
```

D09 の「ドキュメント」の節は、このページに「上限と `Regex.Error` の表」を載せると決めています。消した理由の記録は見つかっていません。

実装は、移す前の表のとおりに動きます。`tests/regex-cases.mjs` の `compileCases` のうちパターンの文字列を直接書いた 78 個の誤りと、表の行に当たるほかの 24 個のパターンを `Regex.compile` に渡し、`kind`・`offset`・`message` を表と比べて、違いはありませんでした。`compileCases` が固定する 23 種類のメッセージは、すべて表にあります。

### 形式モデルでの反例

欠陥 1 の Lean 4 の定理（`Float` で計算する）と F* の補題（2^-55 を単位とする整数で計算する）です。欠陥 2 は文書の欠落なので、モデルはありません。

```text
theorem cex_arange_f64 :
    (arangeF64 1.0 1.3 0.1 == [1.0, 1.1, 1.2, 1.3] && !inHalfOpen 1.0 1.3 (arangeF64 1.0 1.3 0.1)) = true
theorem grid_bad_count :
    grid.length = 600 ∧ (grid.filter fun (s, e) => !inHalfOpen s e (arangeF64 s e 0.1)).length = 107
theorem exact_arange (d s : Int) (hs : 0 < s) :
    let count := (d + s - 1) / s
    (count - 1) * s < d ∧ d ≤ count * s
```

```text
let exact_fourth_element_is_inside () : Lemma (start_u + 3 * step_u < stop_u)
```

`exact_arange` は、丸めがなければ個数の式が正しいことを示します。F* の補題は、`1.0 1.3 0.1` の 4 番目の点が、丸める前は `stop` より手前にあることを示します。

## 進め方

1. **欠陥 1 の案 A を実装します（承認後）**。
   - `std/tensor/01-types-and-views.part:1161-1162` の `arange_f64` の説明を、次のように変えます。`arange_f32`（`:1177-1178`）も、例の数値を `0.0f32 0.3f32 0.1f32` と `[0, 0.1, 0.2, 0.3]` に変えて同じ内容にします。

     ```text
     /// Evenly spaced `f64` values `start + i * step` from `start` towards `stop`; traps on `step == 0.0`,
     /// non-finite inputs, or overflowing length. Because of rounding, the last elements can equal `stop` or
     /// pass it slightly (`arange_f64 1.0 1.3 0.1` is `[1, 1.1, 1.2, 1.3]`). Use `linspace_open`, which takes
     /// the number of elements, when the length matters.
     ```

   - `node scripts/gen-tensor-operators.mjs` で `std/Tensor.tz` を作り直します。`std/Tensor.tz` は直接編集しません。
   - `tsuzuri-docs` の `docs/stdlib/numeric/tensor.md:206-207` の説明に、「要素は `start + i * step` を丸めた値なので、末尾の要素が `stop` に等しいか、わずかに超えることがあります。個数を決めたいときは `Tensor.linspace_open` を使います」と足します。`arange_i64` の行は変えません。
   - `Tensor.linspace_open 1.0 1.3 3` は、今 `[1, 1.1, 1.2]` を返します。
2. **欠陥 1 の結果を固定するテストを足します（`tests/tensor_stats.rs`、`suite_numeric`）**。上の表のすべての呼び出しの長さと最後の要素を、`run_tz_test` で確かめます。

   案 B を選ぶ場合は、代わりに次のとおりにします。
   - 個数を求めた後、`count > 1` で、最後の要素が `stop` 以上（`step` が負なら `stop` 以下）のあいだ、`count` を 1 ずつ減らします。`1.0e16` の行のように 2 個以上取り除く場合があるので、1 回の比較では足りません。`arange_f32` は、`f32` に丸めた後の値を比べます。
   - 101 通りでは、丸める前は区間の中にある点を取り除くことになります。
   - [GB69](GB69-tensor-stack-cov-arange-edge-arguments.md) の C が同じ行の個数の下限を 1 にするので、GB69 を先にマージします。案 A は説明だけを変えるので、順序は問いません。
3. **欠陥 2 の一覧を `tsuzuri-docs` の `docs/stdlib/text/regex.md` に戻します**。「エラー型と資源上限」の節の 1 つ目の段落の後に、次の表を足します。

   ```markdown
   誤りが複数あるときは、パターンを前から読んで最初の誤りを返します。`offset` はパターンの UTF-16 コード単位の位置です。

   | kind | 条件 | message | offset |
   | --- | --- | --- | --- |
   | `Syntax` | `(` が閉じない | `unclosed group; add ')'` | `(` |
   | `Syntax` | 対応のない `)` | `unmatched ')'; escape it as '\)'` | `)` |
   | `Syntax` | `[` が閉じない／空のクラス | `unclosed character class; add ']'`／`empty character class; escape ']' as '\]'` | `[` |
   | `Syntax` | エスケープしていない `}`・`]`、繰り返す対象のない位置の、回数指定の形でない `{` | `unescaped 'X'; escape it as '\X'` | その文字 |
   | `Syntax` | 繰り返す対象がない（先頭、`(` や `\|` の直後、`^`・`\b` などの後、量指定子の後） | `repetition operator has nothing to repeat; add an expression before it or escape it` | 量指定子 |
   | `Syntax` | 回数指定の形が不正、`n > m`（どちらも 1,000 以下のとき） | `invalid counted repetition; use {n}, {n,} or {n,m} with n <= m` | `{` |
   | `Syntax` | クラスの範囲が逆順、端点が `\d` などのクラス、途中の `-` | `invalid class range; use single characters with start <= end` | 範囲の始点 |
   | `Syntax` | 未知のエスケープ（クラスの中の `\b` を含む）／末尾の `\` | `unknown escape '\X'; escape only syntax characters`／`pattern ends with '\'; escape a backslash as '\\'` | `\` |
   | `Syntax` | `\x`・`\u` の値が不正 | `invalid code point escape; use \u{0} through \u{10FFFF}` | `\` |
   | `Syntax` | 未知のフラグ（`(?)` の `)` のように、フラグの位置にある別の文字を含む） | `unknown flag 'X'; use i, m, s or u` | その文字 |
   | `Unsupported` | `(?=`・`(?!`・`(?<=`・`(?<!`・`(?<name>`・`(?P<`・`(?>`・`(?#` | `unsupported group syntax; lookaround, named groups and atomic groups are not supported` | `(` |
   | `Unsupported` | `\1`〜`\9`、`\k<`、`\0` の後の数字 | `backreferences are not supported; the engine guarantees linear time` | `\` |
   | `Unsupported` | 先頭以外の `(?flags)` | `inline flags are allowed only at the start; use (?flags:...)` | `(` |
   | `Unsupported` | 未対応のプロパティ（`\p` の後に `{...}` がない形を含む） | `unknown Unicode property 'X'; use a general category such as Lu, or Alphabetic, White_Space, Join_Control` | `\` |
   | `Unsupported` | クラスの中の `[`・`&&`、所有的量指定子 `*+` など、`\G`・`\Z`・`\X`・`\R`・`\K` | `unsupported syntax 'X'` | その位置（所有的量指定子は量指定子の先頭） |
   ```

   同じ節の上限の表は、次の表に置き換えます。

   ```markdown
   | 資源上限項目 | 上限値 | message（`kind` はどれも `TooLarge`） | offset |
   | --- | --- | --- | --- |
   | パターン長 | 65,536 コード単位 | `pattern is longer than 65536 code units` | 0 |
   | 回数指定 `{n,m}` の `n`, `m` | 1,000 | `repetition count exceeds 1000` | `{` |
   | グループの最大ネスト深さ | 64 段 | `groups are nested deeper than 64` | 65 段目の `(` |
   | 展開後の VM 命令数 | 10,000 命令 | `compiled program exceeds 10000 instructions; simplify the pattern or reduce counted repetitions` | 0 |
   | 文字クラス区間数の総計 | 65,536 区間 | `character classes exceed 65536 ranges in total` | 0 |
   | スレッド捕捉スロット数（`命令数 * 2 * (group_count + 1)`） | 262,144 | `too many capture groups for the pattern size; use (?:...) for groups that are not read` | 0 |
   ```

   表の後に、「パターン長の上限は、構文を調べる前に検査します。回数指定・ネスト・区間数の上限は、構文の誤りと同じく前から読んだ順に、命令数とスロット数の上限は、解析が終わってから検査します。」と書きます（`std/Regex.tz:2408`・`:2409-2414`）。`)` だけのパターンは `Syntax 0: unmatched ')'; escape it as '\)'` ですが、`)` の後に `a` を 65,536 個続けると `TooLarge 0: pattern is longer than 65536 code units` になります。移す前の文書にあった説明で、`(?:a{1000}){1000})` は命令数の上限ではなく `Syntax` の 17（`)` の位置）になります。

   その後に、メッセージを出力する実行例を 1 つ足します。`"(a"` を渡して `$"{err.kind} {err.offset}: {err.message}"` を出力すると、`Syntax 0: unclosed group; add ')'` になります。
4. `docs/language/05-control-and-expressions.md:1562` と `std/Regex.tz:2398` は、一覧が戻れば正しくなるので変えません。

[PR89](../_perfs/PR89-regex-captures-cost-behind-match.md)・[PR90](../_perfs/PR90-regex-find-all-quadratic-docs.md)・[GD17](GD17-regex-nullable-loop-priority.md) も `regex.md` を変えますが、3 行目・10 行目と優先順位の文で、この節とは重なりません。

## 受け入れ条件

- [ ] 案 A: `arange_f64`・`arange_f32` の説明と `tensor.md:206-207` に、末尾の要素が `stop` に等しいか超える場合があることと、`linspace_open` の案内がある。欠陥 1 の表の結果は変わらない。
- [ ] 案 B を選んだ場合: 欠陥 1 の表のすべての呼び出しと 600 通りの呼び出しで、`stop` 以上（`step` が負なら `stop` 以下）の要素がなく、`arange_f64 0.0 1.0 0.25` は `[0, 0.25, 0.5, 0.75]` のまま。
- [ ] `node scripts/gen-tensor-operators.mjs --check` が通る。
- [ ] `cargo nextest run --locked --test suite_numeric tensor_stats` と `target/debug/tsuzuri test --doc std --filter Tensor.arange`（1 件以上が実行されること）が通る。
- [ ] 次の `check-regex-page.mjs` をリポジトリの `target/scratch/GE11/` に置き、`node target/scratch/GE11/check-regex-page.mjs ../tsuzuri-docs/docs/stdlib/text/regex.md` を実行すると、`23 messages; 0 missing` を出力して終了コード 0 で終わる。今のページでは `23 missing` になる。

  ```js
  import { readFileSync } from "node:fs";
  import { compileCases } from "../../../tests/regex-cases.mjs";
  const page = readFileSync(process.argv[2], "utf8");
  const general = (message) => message
    .replace(/^(unknown (?:flag|Unicode property)|unsupported syntax) '[^']*'/, "$1 'X'")
    .replace(/^unknown escape '\\[^']*'/, "unknown escape '\\X'")
    .replace(/^unescaped '(.)'; escape it as '\\\1'/, "unescaped 'X'; escape it as '\\X'");
  const messages = [...new Set(compileCases.filter((item) => item.kind).map((item) => general(item.message)))];
  const missing = messages.filter((message) => !page.includes(message));
  console.log(`${messages.length} messages; ${missing.length} missing`, missing);
  process.exit(missing.length ? 1 : 0);
  ```

- [ ] `tsuzuri-docs` で `node scripts/check-docs.mjs docs/stdlib/numeric/tensor.md docs/stdlib/text/regex.md`（`TSUZURI_BIN` と `TSUZURI_REPO` を指定）が通る。

## 対象外

- `arange_f64` が、商が 0 に丸められると空になること（[GB69](GB69-tensor-stack-cov-arange-edge-arguments.md) の C）。
- `Regex` の計算量の説明（[PR90](../_perfs/PR90-regex-find-all-quadratic-docs.md)、[PR89](../_perfs/PR89-regex-captures-cost-behind-match.md)）と、`7052b18d` で同じく消えた、他の正規表現との違いの表。言語仕様はこの表を参照していません。
- `Regex.compile` のメッセージ・`offset`・上限の値の変更。空の本体の回数指定でコンパイルが終わらない問題は [PR84](../_perfs/PR84-regex-counted-empty-body-compile-time.md) で直します。
- `linspace`・`linspace_open`・`logspace`・`geomspace` の値。
