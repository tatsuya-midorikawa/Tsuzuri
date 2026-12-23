# PR89: `Regex.captures` と、`${1}` などを含む `replace_all` が、一致より後ろの文字列まで Pike VM で読み、1 文字あたりの時間がグループの数とともに増える

| 項目 | 内容 |
| --- | --- |
| ID | PR89 |
| 分類 | 性能（実行時間。仕様に書いた処理の範囲と計算量に実装が合わない） |
| 優先度 | P3（結果は正しく、1 回の探索の時間は入力の長さに比例する。一致の後ろを長く読むパターンで、`captures` が `find` の 17 倍、`${1}` の `replace_all` が `${0}` の 21 倍の命令を使う） |
| 規模 | S |
| 依存 | GD17 |
| 後続 | [PW15](PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | D09・D27・PR90 |
| 親 | [PW15](PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（仕様の計算量の文を実測と比べて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜3 の修正・テスト・仕様の文は、GD17 の修正と一緒にソースの複製に当てて試し、`regex` の E2E テスト（native と wasm32 の `-O0`・`-O3`）と `tests/regex.rs` が通った。`tsuzuri-docs` の変更とリポジトリのテスト全体は試していない） |
| 承認 | 要承認: D1（`captures` の計算量の文に、グループの数の係数を足す）。「進め方」1 と 2 は、承認を待たずに進められる |
| 影響 | グループのあるパターンの `captures`・`captures_utf8`・`captures_bytes`・`captures_text` と、`${1}` 以降を含む `replace_all`・`replace_all_utf8`・`replace_all_text`。最適化レベルとターゲットによらない（WebAssembly と x86-64 では測っていない） |
| 主な影響ファイル | `std/Regex.tz`（`search` とその呼び出し元）, `tests/regex-cases.mjs`, `tests/regex-v8.mjs`, `tests/fixtures/regex/Cases.tz`, `docs/language/05-control-and-expressions.md` |
| 再現 | 「現状」を参照 |

## 現状

### A. 一致より後ろを読む

- 再現プログラム（`Main.tz`。一致は、いつも先頭の 1 文字です）:

```text
def main :: unit -> i32 = \() ->
    let re = Result.get (Regex.compile "(a+b|a)")
    for n in [100000, 200000, 400000] do
        let text = String.repeat n "a"
        let! start = Time.mono ()
        let found = Regex.find (ref re) (ref text)
        let! middle = Time.mono ()
        let groups = Regex.captures (ref re) (ref text)
        let! end = Time.mono ()
        let find_us = (Result.get middle - Result.get start) / 1000
        let captures_us = (Result.get end - Result.get middle) / 1000
        do! IO.puts $"{n} characters: find {found} {find_us} us, captures {groups} {captures_us} us"
    0
```

- 実際の結果: `captures` の時間が、一致の後ろの長さに比例して増えます（ほかの処理も動いているマシンでの 1 回の値）。

```text
$ tsuzuri run Main.tz
100000 characters: find Some (0, 1) 613 us, captures Some [(0, 1), (0, 1)] 3766 us
200000 characters: find Some (0, 1) 420 us, captures Some [(0, 1), (0, 1)] 8346 us
400000 characters: find Some (0, 1) 2641 us, captures Some [(0, 1), (0, 1)] 13719 us
```

マシンの負荷によらない値として、`-O3` の実行ファイルが使った命令数を `/usr/bin/time -l` の `instructions retired` で比べました。文字列を作る分を引くと、100 万・200 万・400 万文字で、`find` は 35・74・148、`captures` は 620・1,242・2,481（単位は 100 万命令）です。`(?s)(/\*.*?\*/|/)` を `/* ` の 5,000 回の繰り返しに使う `replace_all` は、置換が `<${0}>` なら 14 億、`<${1}>` なら 300 億命令を使います。

- 期待する結果と根拠: `docs/language/05-control-and-expressions.md` の「Regex」は、`captures` と、グループ参照を含む `replace_all` について「まず高速経路で全体一致区間 `[start, end)` を特定してから、その区間に対してのみアンカー付き Pike VM を実行します。」と書いています。1 文字の一致なら、`captures` の時間は `find` とほぼ同じになるはずです。
- 原因（行番号は HEAD `53d32133` の `std/Regex.tz` のもの）: Pike VM の `search`（2599 行）には、終わりを渡す引数がありません。`fast_captures_bytes`（3649 行）、`fast_captures_utf16`（4167 行）、`replace_all`（4321 行）、`replace_all_utf8`（4472 行）は、DFA が見つけた範囲の始まりだけを渡します。VM は、見つけた一致より優先順位の高いスレッドがすべて止まるまで進みます。上の例の `a+b` は、文字列の終わりまで止まりません。

### B. 1 文字あたりの時間が、グループの数とともに増える

- 実際の結果: 正規表現の命令の数を変えずに、グループの数だけを変えました。パターンは `(?:a|…|a)*(b)|c…`（`a` は 40 個。`c` の後ろに `(x)` を k 個、`xxx` を 128 − k 個並べる。`(x)` と `xxx` はどちらも 3 命令）、文字列は 20,000 個の `a` と `b` で、`c` 以降は 1 度も一致しません。`captures` を 1 回呼ぶプロセス全体の値（`-O3`、100 万単位。サイクル数は 3 回の中央値）は、グループの数とともに増えます。

| グループの数（k + 1） | 1 | 16 | 32 | 64 | 128 |
| --- | --- | --- | --- | --- | --- |
| CPU の命令数 | 422 | 457 | 495 | 571 | 722 |
| CPU のサイクル数 | 67 | 75 | 98 | 150 | 293 |

- 期待する結果と根拠: 同じ節は「1 回の探索（`is_match`・`find`・`find_at`・`captures`）の最悪時間計算量は $O(\text{命令数} \times \text{入力のスカラー数})$」と書いています。グループの数の係数は、どこにも書かれていません。
- 原因: スレッドはグループの範囲を `2 * (グループの数 + 1)` 個の値で持ち、`copy_slots`（2531 行）が、スレッドを足すたび（2591 行）と文字を読むたび（2636 行）に全部を写します。資源上限の「命令数 × 2 ×（group 数 + 1）が 262,144」が、1 文字あたりの仕事を抑えます。

- 見つけ方（A・B）: 仕様の計算量の文を、パターンと文字列の長さを変えて測りました。モデルは使っていないので、付録はありません。

## 決定事項

- **D1**（既定案）: B は、文書を実装に合わせます。`docs/language/05-control-and-expressions.md` の文を、「1 回の探索（`is_match`・`find`・`find_at`）の最悪時間計算量は $O(\text{命令数} \times \text{入力のスカラー数})$ です。`captures` は、これに、一致の範囲で Pike VM を実行する $O(\text{命令数} \times (\text{group 数} + 1) \times (\text{一致のスカラー数} + 1))$ を足した時間です。」に変えます。「+ 1」は、空の一致でも作業領域を初期化する分です。同じ文の後半（「通常のパターンでは SIMD プレフィルタとバイト DFA により高速に走査します」）は残します。もう 1 つの案は、変わったグループだけを写すようにスレッドの持ち方を変えて、今の文を守ることです。係数は資源上限で抑えられていて、実装が大きくなるので、既定案にはしません。

## 進め方

1. `search` に、読むのをやめる位置 `stop: own i64`（この位置の文字は読まない）を足し、文字を読む条件を `if pos < stop && consumes re op re.code[3 * target + 1] code then` にします。`captures` と `replace_all` の 4 か所は、DFA が見つけた終わり（`last`、`m_last`）を渡します。ほかの 8 か所（3329・3337・3466・3476・3891・3899・4039・4377 行）は、文字列の長さを渡します。
   - `stop` の後ろの文字は、今と同じく読み込みます。`$`・`(?m)$`・`\b` が、次の文字を見て成り立つかどうかを決めるからです。文字列そのものを切り詰めて渡すと、`(?m)(a+?)$` のようなパターンで結果が変わります。
   - GD17 の後に入れます。今は `(|a)+(ab|)` のようなパターンで DFA と Pike VM の終わりが違います。先に終わりで止めると、`ab` に使った `captures` が、正しい `[(0, 2), (0, 0), (0, 2)]` から `[(0, 0), (0, 0), (0, 0)]` に変わります。
2. `tests/regex-cases.mjs` の `matchCases` に、一致の終わりの判定が後ろの文字で決まるパターンを足し、`node tests/regex-cases.mjs --write`（Unicode 17.0 の Node が必要）で参照を作り直します: `(?m)(a+?)$`（入力 `aa\nb`）、`(\w+?)\b`（入力 `aa b`）、`(a+?)(b|$)`（入力 `aab`）。`js` には、既存の行と同じく `EOL`・`B`・`W` の書き換えを使います。
3. D1 の文を仕様と `tsuzuri-docs/docs/stdlib/text/regex.md` の 10 行目に書き、`node scripts/gen-docs.mjs` を実行します。A の文は、1 で正しくなるので変えません。

1 を、GD17 の修正と一緒に複製に当てると、400 万文字の `captures` の命令数は、文字列を作る分を引いて 25 億から 1.1 億に減り、`<${1}>` の `replace_all` は 300 億から 11 億に減りました。`find` と `<${0}>` の `replace_all` と、それぞれ同じ程度です。結果は、節が 5 個以下のパターン 46,356 個を 4 文字以下の `a`・`b` の列 31 個に使ったすべての組、グループと `^`・`$`・`\b` を含む無作為なパターン 5,500 個、上の 3 つのパターンのどれでも、グループの範囲も含めて変わりませんでした。

## 受け入れ条件

- [ ] `Main.tz` の 400,000 文字の行で、`captures` の時間が `find` の時間の 3 倍以下になる（手元で確かめ、CI の合否には使わない）。
- [ ] 「進め方」2 の 3 つのパターンの `captures` が、今と同じ `[(0, 2), (0, 2)]`、`[(0, 2), (0, 2)]`、`[(0, 3), (0, 2), (2, 3)]` を返す。
- [ ] `node tests/regex-cases.mjs`、`node tests/features.mjs target/debug/tsuzuri regex`、`cargo nextest run --locked --test suite_stdlib regex::` が、既存の期待値を変えずに通る。
- [ ] 仕様と `tsuzuri-docs` のページが、`captures` の計算量をグループの数の係数を付けて書いている。

## 対象外

- `find` 自身が一致の後ろを読むこと。優先順位の高い選択肢が一致しないと分かるまで読む必要がある。
- `find_all`・`replace_all`・`split` が探索を繰り返す時間（PR90）。
