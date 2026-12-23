# GB94: `TensorCodec` の復号が重なった ZIP エントリと不正な Huffman 符号を受理し、Safetensors では自分が書いたヘッダーを読めないことがある

| 項目 | 内容 |
| --- | --- |
| ID | GB94 |
| 分類 | 不具合（標準ライブラリ。不正な入力の検査の漏れと、書き出しと読み込みの上限の不一致） |
| 優先度 | P2（A は、仕様が拒否を約束する細工された入力を受理する。配列の外は読まない。B〜E は P3 で、まれな入力でだけ起きる） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | NC11 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（仕様の約束と実装の比較、zlib との比較、Lean 4 のモデルで見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜5 の修正は、ソースの複製に当てて試した。リポジトリのテストは、関係するものだけを実行した。2026-12-24 に、既定案を性能を優先する案へ替え、HEAD `f9bf9498` の複製に当てて試した（D-75）） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。`Json` に公開関数 `parse_within` を足し、`Json.TooLarge` の表示の文を変える。`Json.parse` と復号は今より遅くしない |
| 影響 | `TensorCodec` の `decode_archive`・`inspect_entry`・`inflate`・`inspect`・`encode_raw`・`encode_archive` と、それを呼ぶ `TensorIO` の関数。native の `-O0`・`-O3` と `--backend fast` で同じ結果になる |
| 主な影響ファイル | `std/TensorCodec.tz`（`zip_entry`・`zip_index`・`inflate_tables`・`checked_count`・`checked_bytes`・`safetensors_index`・`encode_safetensors_impl`）, `std/Json.tz`（`parse`）, `tests/tensor_codec.rs`, `tests/fixtures/effects_sweep/Main.tz`, `docs/language/05-control-and-expressions.md` |
| 再現 | 「現状」を参照 |

## 現状

A〜E は同じモジュールの独立した欠陥で、1 つずつ直せます。行番号は HEAD `53d32133` のもの、引用する仕様は `docs/language/05-control-and-expressions.md` の「TensorCodec / TensorIO」です。

### A. `.npz` のエントリの重なりを受理する

`b` のローカルヘッダーの位置を、`a` のヘッダー（`same header`）か、`a` の要素の中（`nested`）に変えます。

```text
def bytes_of :: own [ubyte] -> TensorCodec.Raw = \data ->
    TensorCodec.Raw { dtype: TensorCodec.U8, shape: [data.length], data: data }

// `PK`、`third`、`fourth` で始まる記録の位置
def records :: own ubyte -> own ubyte -> ref [ubyte] -> [i64] = \third fourth bytes ->
    let mut found: Vec<i64> = Vec.empty()
    for at in 0 ..< bytes.length - 4 do
        if bytes[at] == 80 && bytes[at + 1] == 75 && bytes[at + 2] == third && bytes[at + 3] == fourth then found = Vec.push_owned at found
    Vec.to_array found

// 要素の中に `b` の記録を含む `a` と、`b`。`target` が 0 以上なら、中央ディレクトリーの `b` の位置を変える
def build :: own i64 -> [ubyte] = \target ->
    let inner = Result.get (TensorCodec.encode_archive TensorCodec.Npz [("b", bytes_of [1, 2, 3])])
    let mut bytes = Result.get (TensorCodec.encode_archive TensorCodec.Npz [("a", bytes_of inner), ("b", bytes_of [1, 2, 3])])
    if target >= 0 then
        let place = (records 3 4 (ref bytes))[target]
        let entry = (records 1 2 (ref bytes))[2]
        bytes[entry + 42] = (place % 256) as ubyte
        bytes[entry + 43] = (place / 256) as ubyte
    bytes

def show :: own string -> own [ubyte] -> string = \name bytes ->
    match TensorCodec.decode_archive bytes with
    | Error error -> $"{name}: {error}"
    | Ok archive ->
        match TensorCodec.archive_raw "b" (ref archive) with
        | Ok raw -> $"{name}: Ok {TensorCodec.archive_names (ref archive)} b={raw.data}"
        | Error error -> $"{name}: Ok {TensorCodec.archive_names (ref archive)} b: {error}"

def main :: unit -> i32 = \() ->
    do! IO.puts (show "separate" (build (-1)))
    do! IO.puts (show "same header" (build 0))
    do! IO.puts (show "nested" (build 1))
    0
```

- 実際の結果: どのアーカイブも受理されます。

```text
separate: Ok ["a", "b"] b=[1, 2, 3]
same header: Ok ["a", "b"] b: corrupt data: the CRC-32 of an entry does not match
nested: Ok ["a", "b"] b=[1, 2, 3]
```

- 期待する結果と根拠: `same header` と `nested` は、`decode_archive` が `InvalidArchive` を返すはずです。仕様は「範囲外や重なった位置、名前の重複、Deflate が広げられる倍率（1032 倍）を超える大きさの申告は `InvalidArchive`」と定めています。1,118 バイトの圧縮データ 1 つを 2,000 個の名前で共有する 110,066 バイトのファイルも受理され、すべて取り出すと 2,097,152,000 バイトになりました。倍率の上限はエントリごとなので、これを防ぎません。
- 原因: `zip_entry`（1277 行）は、エントリの範囲を中央ディレクトリーの始まりとだけ比べます。`zip_index`（1325 行）がエントリどうしで比べるのは名前だけです（1368 行）。

### B. 2 ビット以上の符号 1 つだけの Huffman 符号を受理する

```text
def show :: own string -> own [ubyte] -> string = \name stream ->
    match TensorCodec.inflate 100 (ref stream) with
    | Ok bytes -> $"{name}: Ok {bytes}"
    | Error error -> $"{name}: {error}"

def main :: unit -> i32 = \() ->
    do! IO.puts (show "distance 1 bit" [13uy, 224uy, 129uy, 0uy, 0uy, 0uy, 0uy, 128uy, 32uy, 176uy, 230uy, 47uy, 241uy, 89uy])
    do! IO.puts (show "distance 2 bits" [13uy, 224uy, 129uy, 0uy, 0uy, 0uy, 0uy, 128uy, 32uy, 176uy, 230uy, 47uy, 241uy, 155uy, 0uy])
    do! IO.puts (show "literal 1 bit" [5uy, 224uy, 129uy, 8uy, 0uy, 0uy, 0uy, 0uy, 32uy, 248uy, 91uy, 31uy])
    do! IO.puts (show "literal 2 bits" [5uy, 224uy, 129uy, 8uy, 0uy, 0uy, 0uy, 128uy, 0uy, 248uy, 91uy, 31uy])
    0
```

- 実際の結果: 4 つとも受理されます。

```text
distance 1 bit: Ok [97, 97, 97, 97]
distance 2 bits: Ok [97, 97, 97, 97]
literal 1 bit: Ok []
literal 2 bits: Ok []
```

- 期待する結果と根拠: `2 bits` の 2 つは `CorruptData` になるはずです。仕様は「不正なストリームは `CorruptData`」と定めています。zlib は同じバイト列の `1 bit` を受理し、`2 bits` を `invalid distances set` と `invalid literal/lengths set` で拒否します。
- 原因: `inflate_tables` の 875 行は、不完全な符号の記号の数だけを調べ、その 1 つの記号の長さが 1 ビットかを調べません。

### C. 積がちょうど 2^62 の形が `ShapeOverflow` にならない

```text
def show :: own TensorCodec.Dtype -> own [i64] -> string = \dtype shape ->
    let text = $"{dtype} {shape}: "
    match TensorCodec.encode_raw (TensorCodec.Raw { dtype: dtype, shape: shape, data: [] }) with
    | Ok _ -> text + "Ok"
    | Error error -> text + Display.display (ref error)

def main :: unit -> i32 = \() ->
    // 2^62、2^31 * 2^31、2^59 * 8 バイト、2^62 + 1、0 * 2^62
    do! IO.puts (show TensorCodec.U8 [4611686018427387904])
    do! IO.puts (show TensorCodec.U8 [2147483648, 2147483648])
    do! IO.puts (show TensorCodec.F64 [576460752303423488])
    do! IO.puts (show TensorCodec.U8 [4611686018427387905])
    do! IO.puts (show TensorCodec.U8 [0, 4611686018427387904])
    0
```

- 実際の結果:

```text
uint8 [4611686018427387904]: invalid header: the data length is not the product of the shape times the element size
uint8 [2147483648, 2147483648]: invalid header: the data length is not the product of the shape times the element size
float64 [576460752303423488]: invalid header: the data length is not the product of the shape times the element size
uint8 [4611686018427387905]: the shape is too large
uint8 [0, 4611686018427387904]: Ok
```

- 期待する結果と根拠: 最初の 3 つも `the shape is too large`（`ShapeOverflow`）になるはずです。仕様は「`InvalidHeader`（積が 2^62 以上なら `ShapeOverflow`）」「要素数とバイト数は 2^62 未満」と定めています。同じ形の `.npy` のヘッダーを `inspect` に渡すと、`ShapeOverflow` ではなく `TruncatedData` になります。
- 原因: `checked_count` の `count > limit / extent`（238 行）と、`checked_bytes` の `count > size_limit () / size`（245 行）が、上限と等しい積を通します。

### D・E. 書き出した Safetensors を読めない

```text
// メタデータだけの Safetensors を書き、同じモジュールで読む
def round_trip :: own string -> own [(string * string)] -> string = \name metadata ->
    let none: [(string * TensorCodec.Raw)] = []
    match TensorCodec.encode_archive (TensorCodec.SafetensorsWith metadata) (ref none) with
    | Error error -> $"{name}: encode_archive: {error}"
    | Ok bytes ->
        match TensorCodec.decode_archive bytes with
        | Ok _ -> $"{name}: Ok"
        | Error error -> $"{name}: decode_archive: {error}"

// ヘッダーの JSON を `length` バイトにするメタデータ（値のほかに 25 バイト）
def note :: own i64 -> [(string * string)] = \length ->
    [("k", String.of_u16 (new [i16u] (length - 25, \_ -> 97i16u)))]

def main :: unit -> i32 = \() ->
    do! IO.puts (round_trip "67108864" (note 67108864))
    do! IO.puts (round_trip "67108865" (note 67108865))
    do! IO.puts (round_trip "100000000" (note 100000000))
    do! IO.puts (round_trip "100000001" (note 100000001))
    do! IO.puts (round_trip "two keys" [("step", "1"), ("epoch", "2")])
    do! IO.puts (round_trip "one key twice" [("step", "1"), ("step", "2")])
    0
```

- 実際の結果（数はヘッダーの JSON のバイト数）:

```text
67108864: Ok
67108865: decode_archive: invalid header: the header is not valid JSON
100000000: decode_archive: invalid header: the header is not valid JSON
100000001: decode_archive: invalid header: the header is larger than 100 MB
two keys: Ok
one key twice: decode_archive: invalid header: the header is not valid JSON
```

- **D** の期待と根拠: `67108865` と `100000000` は `Ok` になるはずです。仕様はヘッダーを「100 MB まで」と定めています。`100000001` は、読めないファイルを書かずに `encode_archive` がエラーを返すべきです。
- **D** の原因: `safetensors_index` は 100,000,000 バイトまで通した後で（1470 行）`Json.parse` を呼びます（1481 行）。`Json.parse` は 67,108,864 バイトを超える入力に `TooLarge` を返し（`std/Json.tz` の 364 行）、1521 行がすべてのエラーを「the header is not valid JSON」に変えます。`encode_safetensors_impl` はヘッダーの長さを調べません（1773〜1775 行）。
- **E** の期待と根拠: `one key twice` は、`encode_archive` が `InvalidHeader` を返すはずです。仕様はヘッダーに「キーの重複がないこと」を求めています。
- **E** の原因: `encode_safetensors_impl` は、メタデータについて整形式の文字列かだけを調べます（1745〜1748 行）。重複を調べるのはテンソルの名前だけです（1749 行）。

- 見つけ方: B は、動的ブロック 136,500 個を zlib と比べ、`inflate` だけが受理するもの 1,598 個を見つけました。逆の違いはありません。C は、上限を 4〜32 にしたモデルで 0〜3 階の形 53,240 個を列挙しました。B と C の判定のモデルは [GB94-appendix-model.md](GB94-appendix-model.md) にあります。A・D・E は実行して見つけたもので、モデルはありません。

## 決定事項

- **D1**（既定案）: `Json` に、上限を引数に取る `parse_within :: own i64 -> ref utf8string -> Result<Value, Error>` を足し、`safetensors_index` が 100,000,000 を渡す。`Json.parse` の上限 64 MiB は変えない。`TooLarge` の表示 `input larger than 64 MiB` は、上限が 1 つでなくなるので `input too large` に変える。仕様の 100 MB を守れる。`Json.parse` の命令数は変わらない（「進め方」の表）。
- D1 の代わりに、Safetensors の上限を 64 MiB に下げて仕様と診断を直す案もある。公開関数は増えないが、文書が約束するファイルを読めないままになる。
- 採らない案（A の実装）: 全エントリの範囲を必ず集めて整列する（このチケットの元の手順）。2,000 エントリの `.npz` の一覧を読む命令数が 1.04〜1.06 倍になる。「進め方」1 の形では 1.00〜1.01 倍である。

## 進め方

1. **A**: `zip_entry` の結果にローカルヘッダーの位置 `local` を足します。`zip_index` は、エントリを読みながら、前のエントリの終わり（`offset + packed`）と `local` を比べ、`local` を `Vec<i64>` に記録します。どのエントリも前の終わり以降から始まれば、重なりはないので、整列しません。
   - 前の終わりより前から始まるエントリがあったときだけ、エントリごとの範囲 `(local, offset + packed)` を `Array.sort` で並べます。前の範囲の終わりより前から始まるものがあれば `InvalidArchive "two entries overlap"` を返します。中央ディレクトリーの順がファイルの中の順と違うだけの正しいアーカイブは、ここで受理されます。
   - 名前の重複は、今と同じく先に調べます。隙間は許します（データ記述子や、アーカイブの前に置かれたデータがあるため）。
2. **B**: 875 行の条件を、「不完全な符号は、記号が 1 つで、その長さが 1（`counts[1] == 1`）のときだけ受理する」に変えます。距離の記号が 0 個の符号は、今と同じく受理します。872 行のコメントも直します。
3. **C**: `checked_count` は、ループを変えず、最後に 0 の軸がなくて `count >= limit` なら -1 を返します。ループの条件を `(limit - 1) / extent` に変えると、今は正しく受理される `[0, 2^62]` までエラーになります（付録の `smaller_limit_rejects_empty`）。`checked_bytes` は `count > (size_limit () - 1) / size` にします。
4. **D**: `Json.parse` の本体を `parse_within` に移し、`parse` は 67108864 を渡して呼びます。`parse_within` には、`parse` と同じく doc コメントと実行できる例を付けます。`TooLarge` の表示（`std/Json.tz` の 558 行）は D1 のとおりに変えます。公開関数はどれもテストのプログラムから呼ばれている必要があるので（`tests/effects_alloc_conservative.rs` が確かめます）、`tests/fixtures/effects_sweep/Main.tz` の `Json.parse`（255 行）の隣に `Json.parse_within` の呼び出しを足します。`encode_safetensors_impl` は、空白を足したヘッダーの長さが 100,000,000 を超えたら `InvalidHeader "the header is larger than 100 MB"` を返します。
5. **E**: `encode_safetensors_impl` で、メタデータに同じキーがあれば `InvalidHeader "two metadata entries have the same key"` を返します。16 件までは、キーどうしを直接比べます。17 件以上は `Set<utf8string>` に入れ、数が合うかを調べます。いつも `Set` を使うと、小さいテンソル 1 つとメタデータ 3 件の書き出しが 1.10 倍になります。
6. `tests/tensor_codec.rs` に、A・B・C・E の再現プログラムを `run_tz_test` のテストとして足します。D は 100 MB の入力を作るので、境界の 67,108,865 バイトと、書き出しの 100,000,001 バイトの 2 つだけにします。
7. `docs/language/05-control-and-expressions.md` に、`Json.parse_within` と、`encode_archive` がメタデータの重複したキーと 100 MB を超えるヘッダーを `InvalidHeader` にすることを書き、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs/docs/stdlib/encoding/json.md` と `tsuzuri-docs/docs/stdlib/encoding/tensor-codec.md` も同じに直します。

1〜5 を当てたコンパイラでは、A〜E の再現プログラムが、`-O0` と `-O3` で「受け入れ条件」の結果になりました。A〜C は wasm32 の `-O0`・`-O3` でも確かめました。並べ替え・重なり・入れ子・隙間を含むアーカイブ 600 個の判定は、総当たりで比べるモデルと一致しました（今は 243 個で違います）。動的ブロック 30,000 個の判定は、zlib と一致しました（今は 10,657 個で違います）。`suite_numeric` の `tensor` を含むテスト 40 件と、`suite_stdlib` の全 380 件は成功しました。

正しい入力の命令数は、今を 1 とすると次のとおりです（`-O3`、macOS arm64、`/usr/bin/time -l`）。最大メモリ量は変わりません。

| 処理 | 命令数の比 |
| --- | --- |
| 2,000 エントリの `.npz` の `decode_archive`（一覧だけ） | 1.00〜1.01 |
| 同じ `.npz` で、中央ディレクトリーの順だけを変えたもの | 1.04〜1.05 |
| 圧縮したエントリの取り出し（大きい 1 個、小さい 200 個） | 1.00 |
| Safetensors の書き出し（100 テンソル、メタデータ 0 件と 5 件） | 1.00 |
| Safetensors の書き出し（要素 4 個のテンソル 1 つ、メタデータ 3 件） | 1.01 |
| Safetensors の読み込み、`encode_raw` | 1.00 |
| `Json.parse`（小さい入力、大きい入力） | 1.00 |

増える分は、エントリの位置とメタデータのキーを比べる処理そのもので、要素のデータの量に依存しません。中央ディレクトリーの順がファイルの中の順と違うアーカイブでは、重なりがないことを確かめるのに整列が要ります。NumPy と `TensorCodec` は、ファイルの中の順に書きます。

## 受け入れ条件

- [ ] A の `separate` は今と同じ出力で、`same header` と `nested` は `decode_archive` の `InvalidArchive` になる。
- [ ] B の `1 bit` の 2 つは今と同じ出力で、`2 bits` の 2 つは `CorruptData` になる。
- [ ] C の最初の 3 つは `the shape is too large` になり、`[0, 4611686018427387904]` は `Ok` のままである。`U8` の `[4611686018427387903]` と `F64` の `[576460752303423487]` は、今と同じ `InvalidHeader` になる。
- [ ] D の `67108864`・`67108865`・`100000000` は `Ok`、`100000001` は `encode_archive` の `InvalidHeader` になる。67,108,865 バイトの入力に対する `Json.parse` は、今と同じ `TooLarge` を返す。
- [ ] E の `two keys` は `Ok`、`one key twice` は `encode_archive` の `InvalidHeader` になる。
- [ ] 中央ディレクトリーの順がファイルの中の順と違い、重なりのない `.npz` は、今と同じく読める。
- [ ] 今より遅くならない: 圧縮したエントリの取り出し、100 テンソルの Safetensors の書き出しと読み込み、`Json.parse` の命令数（`-O3`、`/usr/bin/time -l` の `instructions retired`）が、修正前の 1.005 倍を超えない。2,000 エントリの `.npz` の `decode_archive` は 1.02 倍、中央ディレクトリーの順だけを変えたものは 1.06 倍を超えない。
- [ ] NumPy・`zipfile`・zlib が書いた既存の入力がすべて読める（`cargo nextest run --locked --test suite_numeric tensor_codec::`）。
- [ ] `cargo nextest run --locked --test suite_stdlib std_argument_order::` と `cargo nextest run --locked --test suite_types effects_alloc_conservative::` と、`node scripts/gen-docs.mjs --check` が通る。

## 対象外

- 0 の軸があり、残りの軸の積が 2^62 を超える形（`[0, 4611686018427387905]`）。積は 0 だが、今は `ShapeOverflow` になる。受理すると、`Tensor.of_array` の形の検査（`std/Tensor.tz` の `volume`）が 2^63 以上の積でトラップするので、ここでは変えない。
- ZIP のローカルヘッダーと中央ディレクトリーの名前の比較。仕様は約束していない。
