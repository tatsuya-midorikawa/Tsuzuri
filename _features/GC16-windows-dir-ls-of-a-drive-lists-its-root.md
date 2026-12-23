# GC16: Windows で `Dir.ls "C:"` が、ドライブ C のカレントディレクトリではなく `C:\` の一覧を返す

| 項目 | 内容 |
| --- | --- |
| ID | GC16 |
| 分類 | 不具合（パスの変換の誤り） |
| 優先度 | P3（ドライブの文字だけのパスを渡したときだけ起きる。`C:\`・`C:.`・`C:名前` は正しい） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | W11 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（ランタイムのパスの変換を、Win32 の代わりの関数と組み合わせて列挙して見つけ、別の担当が確かめた。**Windows では実行していない**。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（仕様どおりに、相対パスの解釈を OS に任せる） |
| 影響 | Windows の native の `Dir.ls` と `Dir.walk`。ほかの OS には影響しない |
| 主な影響ファイル | `src/runtime/os-windows.h`（`tz_os_wide_ex`）, `std/Dir.tz`（`visit`）, `tests/os.mjs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現（`Main.tz`）: Windows で、ドライブのルートでないディレクトリから実行します。

```text
def show :: own Result<[string], Os.Error> -> string = \result ->
    match result with
    | Result.Ok names -> String.join ", " names
    | Result.Error error -> Os.message error

def main :: unit -> i32 = \() ->
    let! drive = Dir.ls "C:"
    do! IO.puts (show drive)
    let! here = Dir.ls "C:."
    do! IO.puts (show here)
    0
```

- 実際の結果: Windows での出力は見ていません。変換の関数 `tz_os_wide_ex` をソースから取り出し、`MultiByteToWideChar` だけを置き換えて macOS で実行した結果は、次のとおりです。

| `Dir.ls` に渡すパス | `FindFirstFileExW` に渡る検索パターン | `File.stat`・`Dir.make` が OS に渡すパス |
| --- | --- | --- |
| `C:` | `C:\*`（`C:\` の一覧） | `C:` |
| `C:.` | `C:.\*` | `C:.` |
| `C:w` | `C:w\*` | `C:w` |
| `C:\` | `C:\*` | `C:\` |

- 期待する結果: `C:` のパターンは `C:*` で、2 行の出力が同じになります。`docs/language/02-io-trap-debug-test.md` の「ファイルとディレクトリ」は「相対パスの基点や `..` の解釈は下位の OS に完全に委ねられ」と書いています。Win32 では、区切りのない `C:` は、ドライブ C のカレントディレクトリを指す相対パスです。
- 原因: `tz_os_wide_ex`（`src/runtime/os-windows.h` の 82 行から。行番号は HEAD `53d32133` のもの）は、パスに `\*` を付けます。`\` を省くのは、パスが `\` か `/` で終わるときだけです（120 行）。`C:` に `\` を付けると、相対パスが絶対パスに変わります。
- 同じ原因のほかの形: `Dir.walk "C:"` は、同じ一覧から始めます。続けて `Path.join`（`std/Path.tz` の 7 行）で `C:/名前` を作るので、`C:\` の下を全部たどります。
- 見つけ方: `a`・`\`・`/`・`.`・`?`・`C`・`:` からなる 6 文字までのパスを全部変換しました。別のディレクトリを指すパターンになるのは、末尾にドットが 2 つ以上続く名前（Windows では作れない）を除いて、このパスだけです。モデルではなく実際の関数を使ったので、付録はありません。

## 進め方

1. `tz_os_wide_ex` の `effective_suffix` の条件に、`wlen == 2 && base[1] == L':'` を足します。長いパスの側（147〜152 行）は、`GetFullPathNameW` の結果が `:` で終わらないので変えません。
2. `std/Dir.tz` の `visit` を、Windows でドライブの文字だけの `root` を渡されたとき、`/` を挟まずに `C:` と名前をつなぐように変えます。1 だけを直すと、カレントディレクトリの名前を `C:/名前` として調べるので、`Dir.walk "C:"` は `NotFound` になります。
   - Unix では `C:` は普通の名前なので、`/` が必要である。`root` が英字 1 つと `:` のときだけ `Os.__read 2i32`（カレントディレクトリ）を読み、`/` で始まらなければ Windows と判定する。読めないときは `/` を挟む（今と同じ）。`Path.join` は仕様が単なる連結と決めているので変えない。
3. `tests/os.mjs` の Windows の `dirs` に、カレントディレクトリのドライブの文字（`Env.cwd` の先頭の 2 文字）を渡すテストを足します。CI の作業ディレクトリは C とは限りません。

## 受け入れ条件

Windows の項目は、CI の `windows.yml` で確かめます。

- [ ] Windows で、カレントディレクトリのドライブを `D` とすると、`Dir.ls "D:"` と `Dir.ls "."` が同じ一覧を返す。
- [ ] Windows で、`Dir.walk "D:"` と `Dir.walk "."` が同じ一覧を返す。
- [ ] Windows で、`Dir.ls "D:\\"` は、今と同じくドライブのルートの一覧を返す。
- [ ] macOS と Linux で、`C:` という名前のディレクトリの `Dir.ls "C:"` と `Dir.walk "C:"` が、今と同じ結果を返す。
- [ ] `node tests/os.mjs target/debug/tsuzuri` が通る。

## 対象外

- `Path.join "C:" "x"` が `C:/x` になること。仕様は、`Path.join` を文字列の連結と決めている。
