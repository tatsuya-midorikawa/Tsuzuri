# PR90: `Regex.find_all`・`replace_all`・`split` は文字列の長さの 2 乗の時間がかかることがあるのに、文書は線形時間を約束し、2 乗になると書いた文は D27 で消えている

| 項目 | 内容 |
| --- | --- |
| ID | PR90 |
| 分類 | 文書の誤り（計算量の記載。D27 で消えた文） |
| 優先度 | P3（結果は正しく、動作は D09 で決めたとおり。外部の文字列を `replace_all` に渡すプログラムが、文書を信じて長さを制限しないと、6 万文字で 1.3 秒の CPU 時間（`-O3`）を使う） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW28](PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md) |
| 関連 | D09・D27・PR89 |
| 親 | [PW28](PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md) |
| 状態 | todo |
| 起票 | 2026-12-23（文書の計算量の文を実測と比べて見つけ、別の担当が最初から再現して、文が消えた変更を特定した。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の文はソースの複製の仕様に足し、`node scripts/gen-docs.mjs --check` が通った。`tsuzuri-docs` の修正は試していない） |
| 承認 | 不要（D09 が決めて文書に書いた文を戻し、`tsuzuri-docs` の約束を同じ決定に合わせて 1 回の探索に限る。実装は変えない） |
| 影響 | 探索を繰り返すすべての関数（`find_all`・`find_all_into`・`replace_all`・`split`・`find_iter` と、その `_utf8`・`_bytes`・`_text`）についての、仕様と `tsuzuri-docs` の計算量の説明 |
| 主な影響ファイル | `docs/language/05-control-and-expressions.md`, `docs/language.md`（生成） |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`。閉じていないコメントの始まり `/* ` を繰り返した文字列から、コメントか `/` を探します）:

```text
def main :: unit -> i32 = \() ->
    let re = Result.get (Regex.compile "(?s)/\\*.*?\\*/|/")
    for n in [2500, 5000, 10000] do
        let text = String.repeat n "/* "
        let! start = Time.mono ()
        let first = Regex.find (ref re) (ref text)
        let! middle = Time.mono ()
        let all = Regex.find_all (ref re) (ref text)
        let! end = Time.mono ()
        let find_us = (Result.get middle - Result.get start) / 1000
        let all_us = (Result.get end - Result.get middle) / 1000
        do! IO.puts $"{text.length} characters: find {first} {find_us} us, find_all {all.length} matches {all_us} us"
    0
```

- 実際の結果: `find` は長さに比例し、`find_all` は長さが 2 倍になると 4 倍になります（ほかの処理も動いているマシンでの 1 回の値）。

```text
7500 characters: find Some (0, 1) 18 us, find_all 2500 matches 27062 us
15000 characters: find Some (0, 1) 33 us, find_all 5000 matches 113654 us
30000 characters: find Some (0, 1) 68 us, find_all 10000 matches 448117 us
```

`-O3` の実行ファイル 1 回の命令数（`/usr/bin/time -l` の `instructions retired`。単位は 100 万）でも、繰り返す関数はどれも同じ増え方です。`find` の値は、ほとんどが `Regex.compile` とプログラムの起動です。

| 文字数 | 7,500 | 15,000 | 30,000 |
| --- | --- | --- | --- |
| `find` | 14 | 14 | 14 |
| `find_all` | 362 | 1,404 | 5,574 |
| `replace_all` | 361 | 1,405 | 5,571 |
| `split` | 361 | 1,404 | 5,571 |
| `find_iter`（全部を数える） | 361 | 1,403 | 5,568 |

- 期待する結果と根拠: 動作は変えません。i 番目の探索は、その後ろに `*/` がないと分かるまで文字列の終わりまで読んでから、1 文字の `/` を返すので、全体では長さの 2 乗になります。leftmost-first の探索を繰り返す限り避けられず、D09 の「資源上限」は「`find_all`・`replace_all`・`split` は一致ごとに探索を繰り返すので、最悪 O(命令数 × n²)（Rust の `regex` の反復と同じ）。文書に明記する。」と決めています。今の文書は、この決定と合いません。
  - `docs/language/05-control-and-expressions.md` の「Regex」（1542〜1543 行）は「`Regex` は線形時間の正規表現です。」と書き、1 回の探索の計算量だけを書いています。繰り返す関数の計算量は書いていません。
  - `tsuzuri-docs/docs/stdlib/text/regex.md` の 3 行目は、「線形時間保証付きの正規表現検索・捕捉・置換・分割を提供する」、「任意のパターンと入力の組み合わせに対して計算量爆発（ReDoS）が構造的に発生しません。」と書いています。置換と分割では誤りです。
- 原因: D09（コミット `a5e5deba`）は、仕様に「`find_all`・`replace_all`・`split` は一致ごとに探索を繰り返すので、最悪 $O(\text{命令数} \times n^2)$ です。」と書きました。D27（コミット `4aa9192a`）が、この段落を今の 1542〜1544 行に書き換えたときに、この文が消えました。`tsuzuri-docs` のページは、書き直したとき（コミット `f088be5`）から、この文を持っていません。
- 見つけ方: 文書の計算量の文を、パターンと文字列の長さを変えて測りました。モデルは使っていないので、付録はありません。

## 進め方

1. `docs/language/05-control-and-expressions.md` の 1543 行の後に、次の文を戻し、`node scripts/gen-docs.mjs`（コンパイラを使うので、`TSUZURI_BIN` に実行ファイルを指定する）で `docs/language.md` を作り直します: 「`find_all`・`replace_all`・`split` と反復子（`find_iter` など）は一致ごとに探索を繰り返すので、入力のスカラー数を $n$ として、最悪 $O(\text{命令数} \times n^2)$ です。」PR89 は `std/Regex.tz` だけを変え、この段落を変えないので、どちらを先にマージしても構いません。
2. `tsuzuri-docs/docs/stdlib/text/regex.md` の 3 行目の約束を 1 回の探索に限り（「1 回の探索が線形時間で終わる正規表現検索・捕捉・置換・分割」、「1 回の探索で計算量爆発（ReDoS）は発生しません」）、10 行目の計算量の後に手順 1 の文を足します。長さの分からない外部の文字列に使うときは、文字列の長さか一致の数を制限すると書きます。
3. 計算量を直す実装の変更はしません。

## 受け入れ条件

- [ ] `grep -n '一致ごとに探索を繰り返す' docs/language/05-control-and-expressions.md docs/language.md` が、両方のファイルで 1 行ずつ見つける。
- [ ] `tsuzuri-docs/docs/stdlib/text/regex.md` に、`find_all`・`replace_all`・`split` が最悪で長さの 2 乗になると書いてあり、「線形時間保証付き」と「任意のパターンと入力の組み合わせに対して」の文が 1 回の探索に限られている。
- [ ] `node scripts/gen-docs.mjs --check` が通る。
- [ ] `std/Regex.tz` を変えない（`git diff --stat origin/main -- std/` が空）。

## 対象外

- `captures` が一致の後ろを読み、グループの数だけ遅くなる実装（PR89）。
- `Regex.compile` の時間（PR84）。
