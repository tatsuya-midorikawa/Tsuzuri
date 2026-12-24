# GC49: `Iter.lines_bytes`・`lines_utf8`・`lines_ranges` が、改行のない最後の行の末尾にある `\r` を捨てる

| 項目 | 内容 |
| --- | --- |
| ID | GC49 |
| 分類 | 不具合（標準ライブラリの誤った値） |
| 優先度 | P3（最後の行に `\n` がなく、末尾が `\r` のときだけ、1 バイトか 1 コード単位が失われる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW26](../_perfs/PW26-wave26-p3-stdlib-collections-serde-regex-numerics-and-tensor.md) |
| 関連 | C19 |
| 親 | [PW26](../_perfs/PW26-wave26-p3-stdlib-collections-serde-regex-numerics-and-tensor.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（文書のとおりの動作に直す） |
| 影響 | `Iter.lines_bytes`・`Iter.lines_utf8`・`Iter.lines_ranges`。すべてのバックエンド、最適化レベル、ターゲット |
| 主な影響ファイル | `std/Iter.tz`（`ByteLines` と `LineRanges` の `next`）, `tests/iteration_protocol.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def main :: unit -> i32 = \_ ->
    let bytes = "ab\r"B
    for line in Iter.lines_bytes (ref bytes) do
        do! IO.puts $"lines_bytes {line.length}"
    let utf8 = u8"ab\r"
    for line in Iter.lines_utf8 (ref utf8) do
        do! IO.puts $"lines_utf8 {line.length}"
    let text = "ab\r"
    for (first, last) in Iter.lines_ranges (ref text) do
        do! IO.puts $"lines_ranges {first}..{last}"
    let mut line: Vec<ubyte> = Vec.empty()
    let mut reader = BufIo.reader (BufIo.cursor [97uy, 98uy, 13uy])
    let _ = BufIo.read_line 64 (ref mut line) (ref mut reader) |> Result.get
    do! IO.puts $"read_line {Vec.len (ref line)}"
    0
```

- 実際の結果: 既定・`-O0`・`-O3`・`--backend fast` で同じです。同じ 3 バイトを `BufIo.read_line` で読むと、`\r` は残ります。

```text
$ tsuzuri run Main.tz
lines_bytes 2
lines_utf8 2
lines_ranges 0..2
read_line 3
```

- 期待する結果と根拠: 3 つとも長さ 3（`0..3`）の行を返すはずです。`std/Iter.tz:580` のコメントは、行を「(`\n` or `\r\n`), excluding line terminators」と定めています。`tsuzuri-docs/docs/stdlib/collections/iter.md` も、「`\n` および `\r\n` を行末デリミタとして除去し」と書いています。
  `\n` が続かない `\r` はどちらでもないので、行の内容です。行の途中の `\r` は、今も残ります（`"a\rb"` は長さ 3 の 1 行）。`docs/language/` は、この場合について書いていません。

- 原因（行番号は HEAD `53d32133` のもの）: `std/Iter.tz` の `ByteLines` の `next`（222〜228 行。`lines_bytes` と `lines_utf8` が使う）と、`LineRanges` の `next`（364〜370 行）です。次の `\n` が見つからなかった `Maybe.None` のアームも、`\n` が見つかったアームと同じく、末尾の 13（`\r`）を除きます。

```text
| Maybe.None ->
    self.pos = n
    self.done = true
    let line_end =
        if n > pos && bytes[n - 1] == 13uy then n - 1
        else n
    Maybe.Some (ref bytes[pos ..< line_end])
```

- 見つけ方: 行の分割の規則を Lean 4 で書き、`a`・`\r`・`\n` からなる長さ 0〜6 の文字列 1,093 個で、実際の反復子の結果と比べました。違ったのは、`\r` で終わる文字列だけです。原因は上のコードだけで分かるので、付録は付けません。

## 進め方

1. 2 つの `Maybe.None` のアームで、`line_end` の計算を消し、`Maybe.Some (ref bytes[pos ..< n])` と `Maybe.Some (pos, n)` を返します。
2. `tests/iteration_protocol.rs` の `Iter text/byte boundary cases` のテスト（native と WebAssembly で実行される）に、受け入れ条件の表の入力を 3 つの関数で足します。
3. 文書は直した後の動作のとおりなので、変えません。

## 受け入れ条件

- [ ] `Main.tz` を既定・`-O0`・`-O3`・`--backend fast` で実行すると、`lines_bytes 3`、`lines_utf8 3`、`lines_ranges 0..3`、`read_line 3` を出力する。
- [ ] 3 つの関数が、次の長さの行を返す。

| 入力 | 今 | 直した後 |
| --- | --- | --- |
| `"\r"` | 0 | 1 |
| `"a\nb\r"` | 1、1 | 1、2 |
| `"a\n\r"` | 1、0 | 1、1 |
| `"a\r\r"` | 2 | 3 |
| `"ab\r\n"`（変わらない） | 2 | 2 |
| `"a\r\r\n"`（変わらない） | 2 | 2 |
| `"a\rb"`（変わらない） | 3 | 3 |
| `""`（変わらない） | 行なし | 行なし |

- [ ] `cargo nextest run --locked --test suite_stdlib iteration_protocol::` が通る。

## 対象外

- `\r` だけを改行として扱うこと。文書は、改行を `\n` と `\r\n` だけと定めている。
