# GB30: `Gen.for_all` が反例を見つけても、縮小の途中で性質がトラップするか時間切れになると、反例・シード・ケース番号が何も出力されない

| 項目 | 内容 |
| --- | --- |
| ID | GB30 |
| 分類 | 不具合（標準ライブラリ `Gen`。診断の出力の順序） |
| 優先度 | P3（配列の先頭を読むなど、縮小した値でトラップする性質で起きる。テストは正しく失敗するが、失敗した値が分からない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW26](../_perfs/PW26-wave26-p3-stdlib-collections-serde-regex-numerics-and-tensor.md) |
| 関連 | G18・A21 |
| 親 | [PW26](../_perfs/PW26-wave26-p3-stdlib-collections-serde-regex-numerics-and-tensor.md) |
| 状態 | todo |
| 起票 | 2026-12-23（縮小のモデルと実際の報告を比べる調査の中で、縮小の候補がトラップするプログラムを試して見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。縮小の前に `property failed ...` と `failing value: ...` の 2 行を書く |
| 影響 | `Gen.check`・`Gen.check_where` と、それを使う `for_all`・`for_all_cases`・`for_all_where`。native の `-O0`・`-O3` と wasm32 |
| 主な影響ファイル | `std/Gen.tz`（`check`、`check_where`）, `tests/property.rs`, `docs/language/02-io-trap-debug-test.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def largest :: ref [i64] -> i64 = \xs ->
    let mut best = xs[0]
    for x in xs do
        best = Int.max best x
    best

test "limit" =
    Gen.for_all (Gen.array (Gen.range 0 100)) (\xs -> largest (ref xs) <= 90)

test "empty holds" =
    Gen.for_all (Gen.array (Gen.range 0 100)) (\xs -> xs.length == 0 || largest (ref xs) <= 90)

test "valid values" =
    Gen.for_all_where (Gen.array (Gen.range 0 100)) (\xs -> Some (largest (ref xs) <= 90))
```

- 実際の結果: 3 つのテストは、同じシードで同じ値を試します。1 つ目と 3 つ目は、反例を出力しません。`-O3` と `--target wasm32` でも同じです（wasm32 の理由の文は `trapped or exited with code 1`）。

```text
$ tsuzuri test Main.tz
not ok 1 - Main limit
  failure: trapped or terminated by signal
not ok 2 - Main empty holds
  failure: trapped or terminated by signal
  property failed at case 1 of 100 (seed 11400714819323198485)
  counterexample: [91]
  shrunk 10 times from [99, 100, 17, 92, 89, 36, 9, 9, 96, 97, 14, 37, 73, 33, 62, 7, 56, 75, 82, 44, 85, 17, 78, 29, 23, 40]
not ok 3 - Main valid values
  failure: trapped or terminated by signal
```

- 期待する結果と根拠: `limit` の性質も、最初の 26 要素の配列で `false` になっています。`docs/language/02-io-trap-debug-test.md` の「プロパティテスト」は、「`false` になる値が見つかると、最も単純な反例まで縮小し、`property failed at case N of M (seed S)`、`counterexample: ...`、`shrunk K times from ...` の 3 行を標準エラーへ書いてトラップします」と書いています。
  縮小を最後まで続けられないときも、見つけた値・シード・ケース番号は出力されるべきです。

- 原因（行番号は HEAD `53d32133` のもの）: `check`（`std/Gen.tz:434`）は、`false` を見つけた後に `shrink`（447 行）を呼び、戻ってから 3 行を書きます（452〜454 行）。`shrink` は、より単純な候補で性質をもう一度実行します。`limit` では、縮小が空の配列を試し、`xs[0]` がトラップしてプロセスが終わるので、3 行に到達しません。`check_where` も同じ順序です（512〜519 行）。
- 同じ原因のほかの形: 縮小の候補で 0 除算が起きる性質（`Gen.range 0 1000` の値で割るなど。`assert` やほかのトラップも同じ経路）と、遅い性質です。1 回に 6,000 万回のループを実行する性質では、縮小が 1 件の制限時間（30 秒）を超え、出力は `failure: timed out after 30000ms` だけになりました。
- 見つけ方: 縮小の規則を Lean 4 に書き写し、実際の報告と比べる調査の中で見つけました。縮小の規則は正しく、誤りは出力の順序だけなので、モデルの付録はありません。

## 進め方

1. `check` と `check_where` で、`shrink` を呼ぶ前に、`property failed ...` の行と、見つけた値の行 `failing value: ...` を書きます。`shrink` が戻ったら、今と同じ `counterexample: ...` と `shrunk K times from ...` を書きます。縮小の途中でプロセスが終わっても、先に書いた 2 行は残ります。
   `std/Gen.tz` を利用者のモジュールとして書き写し（シードは既定値の定数に置き換えた）、この順序に変えると、native の `-O0` と `-O3` で、`limit` と `valid values` にこの 2 行が表示され、`empty holds` の残りの 2 行は今と同じでした。上の時間切れになる性質でも、`timed out after 30000ms` の下に 2 行が表示されました（`-O0`）。標準ライブラリそのものは変えていません。wasm32 では、`Gen` を使うプログラムだけが報告を書けるので、この方法では確かめられず、同じ結果になるのは【推定】です。
2. `check` のドキュメントコメントの「A property that traps itself ends the test without shrinking.」に、縮小の途中で性質がトラップしたときは、見つけた値までを出力して終わることを書き足します。仕様の「プロパティテスト」の「3 行」を 4 行に直して `node scripts/gen-docs.mjs` を実行し、`tsuzuri-docs` の `Gen` のページの出力例も直します。
3. 回帰テストを `tests/property.rs` に足します。上の 3 つのテストを native と wasm32 で実行します。行数と位置を調べる既存の検査（`lines.len()` が 3 であること、`lines[1]`・`lines[2]`）は、4 行に合わせます。

## 決定事項

- **D1**（既定案）: 縮小の前に `property failed ...` と `failing value: ...` の 2 行を書き、出力を 4 行にする。代わりの案は、`property failed ...` の行だけを縮小の前へ移すこと。出力は 3 行のままだが、縮小が終わらないときに失敗した値が分からないので採らない。

## 受け入れ条件

- [ ] `tsuzuri test Main.tz` の `limit` の出力に、`property failed at case 1 of 100 (seed 11400714819323198485)` と `failing value: [99, 100, 17, ...]`（上の 26 要素）が含まれる。`-O3` と `--target wasm32` でも同じである。
- [ ] `valid values` の出力に、`property failed after 1 tries (seed 11400714819323198485)` と、同じ `failing value: ...` の行が含まれる。
- [ ] `empty holds` の `counterexample: [91]` と `shrunk 10 times from ...` の 2 行が、今と同じ内容で残る。
- [ ] 縮小が制限時間を超えるテストの出力に、`timed out after 30000ms` のほかに `property failed ...` と `failing value: ...` が含まれる（手元で 1 回確かめ、30 秒かかるので CI には入れない）。
- [ ] `cargo nextest run --locked --test suite_stdlib property::` と `cargo nextest run --locked --test suite_types contracts_property::` が通る。

## 対象外

- トラップした候補を失敗として扱い、縮小を続けること。トラップはプロセスを終わらせるので、候補ごとに別のプロセスが要る。
- 見つけた値を最初に試した時点で性質がトラップする場合（`false` が返っていない）。
