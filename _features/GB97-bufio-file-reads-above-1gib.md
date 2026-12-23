# GB97: `File.Handle` を `BufIo` で読むとき、1 GiB を超える読み込み先かバッファを渡すと、ファイルを読まずに `invalid input` になる

| 項目 | 内容 |
| --- | --- |
| ID | GB97 |
| 分類 | 不具合（標準ライブラリ。1 回のシステムコールの上限を、`ByteRead` のインスタンスが利用者に返す） |
| 優先度 | P2（正しい読み込みが拒否される。誤ったデータは返らず、$2^{30}$ バイトを超える指定だけで起きる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | E24・E27・GA23 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（`ByteRead` の約束に合わせる修正で、文書の約束を変えない） |
| 影響 | `BufIo.reader`・`BufIo.reader_cap` に `File.Handle` を渡したときの `fill`・`fill_more`・`read_byte`・`read_into`・`read_exact`・`read_until`・`read_line`。native のすべての最適化レベルと `--backend fast` |
| 主な影響ファイル | `std/BufIo.tz`（`instance ByteRead<File.Handle>`）, `tests/os.mjs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`。`printf abc > small.txt` で読むファイルを作ります。約 1 GiB のメモリを使います）:

```text
def first :: own i64 -> string = \capacity ->
    let! opened = File.open "small.txt" File.Read
    let mut reader = BufIo.reader_cap capacity (Result.get opened)
    match BufIo.read_byte (ref mut reader) with
    | Result.Ok byte -> $"{capacity}: {Maybe.get byte}"
    | Result.Error error -> $"{capacity}: {error}"

def main :: unit -> i32 = \() ->
    do! IO.puts (first 1073741824)
    do! IO.puts (first 1073741825)
    0
```

- 実際の結果: `-O0`・`-O3`・`--backend fast` のどれでも同じです。`--wasm-host wasi` では実行を確かめていません（`src/runtime/os-wasi.c` の 866 行に同じ上限があります）。

```text
$ tsuzuri run Main.tz
1073741824: 97
1073741825: invalid input
```

容量が $2^{30}$ を超えた `BufReader` では、すべての読み込みが失敗します。既定の容量でも、`BufIo.read_exact` の読み込み先が 1,073,741,825 バイトなら `invalid input` になります。同じ 1,073,741,825 バイトを 2 回の `read_exact` に分けると、読み込めます。

- 期待する結果と根拠: 2 行目も `97` になるはずです。
  - `std/ByteStream.tt` の `ByteRead.read_into`: "Reads up to `buffer.length` bytes into `buffer[0 ..< n]` and returns `Ok n`"、"`1 <= n < buffer.length` is a normal short read, not end of stream"。長さの上限はなく、短く読むことは許されています。
  - `docs/language/02-io-trap-debug-test.md` の「バッファ付きストリーム I/O（BufIo・ByteStream）」は、容量について「`capacity < 1` はトラップ」とだけ書いています。
- 原因（行番号は HEAD `53d32133` のもの）: `std/BufIo.tz` の `instance ByteRead<File.Handle>`（123〜127 行）は、`buffer` をそのまま `File.read_into` に渡します。`File.read_into` は、仕様どおり $2^{30}$ バイトを超える長さを `InvalidInput` で拒否します（`src/runtime/os.c` の 919 行、`src/runtime/os-windows.h` の 1044 行）。インスタンスは、`File.read_into` が拒否するもう 1 つの長さ `0` だけを処理しています。`fill`（256 行）はバッファの全体を、`fill_more`（287 行）はバッファの残りの空きを、`read_into`（316 行）と `read_exact`（377 行）はバッファ以上の長さの読み込み先を、そのまま渡します。
- 同じ原因のほかの形: ありません。`Net.TcpStream` と `BufIo.TcpTimeout` が使う `Net.read_into` は、長さを 1 GiB に切り詰めます。`File.write_slice` は分けて書きます。
- 見つけ方: `BufIo` の読み取りが正しいことを、`ByteRead` の約束を守るストリームについて Lean 4 のモデルで確かめた後、標準のインスタンスがその約束を守るかをソースで調べました。モデルは反例に関わりません。

## 進め方

1. `std/BufIo.tz` のインスタンスで、長さを切り詰めます。

```text
instance ByteRead<File.Handle> {
    fn read_into buffer handle =
        if buffer.length == 0 then Result.Ok 0
        else
            let limit = if buffer.length > 1073741824 then 1073741824 else buffer.length
            File.read_into (deref handle) (ref mut buffer[0 ..< limit])
}
```

   `File.Handle` を持つ利用者のレコードに同じ本体のインスタンスを書くと、容量 1,073,741,825 の `read_byte` が `97` を返しました。`std/BufIo.tz` への変更は試していません。
2. `File.read_into` の上限は変えません。`docs/language/02-io-trap-debug-test.md` の「File.Handle」が「$2^{30}$ 超過は `InvalidInput`」と約束しています。
3. `tests/os.mjs` の大きなファイルのテスト（GA23、2974 行から。既定では実行されない）に、再現プログラムを足します。1 GiB のメモリを使うので、既定のテストには入れません。

## 受け入れ条件

- [ ] 再現プログラムが、`-O0`・`-O3`・`--backend fast` で `1073741824: 97` と `1073741825: 97` を出力する。
- [ ] 1,100,000,000 バイトのスパースファイルで、既定の容量の `BufIo.read_exact` が、長さ 1,073,741,825 の読み込み先に `Ok` を返す。
- [ ] `File.read_into` に 1,073,741,825 バイトのスライスを直接渡すと、今と同じく `InvalidInput` を返す。
- [ ] `cargo nextest run --locked --test suite_stdlib buf_io::` が通る（`File.Handle` の読み取りの `@no_alloc` の検査を含む）。

## 対象外

- `File.read` と `Process.run` などの、ほかの関数の $2^{30}$ バイトの上限。
