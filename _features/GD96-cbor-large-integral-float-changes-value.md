# GD96: `std/Cbor.tz` と `std/Json.tz` が、整数値の浮動小数点数を最短の 10 進表記にしてから正確な整数として扱い、`Cbor` の読み書きで `2^60` が `2^60 + 24` に、`65504.0f16` が `65500` に変わる

| 項目 | 内容 |
| --- | --- |
| ID | GD96 |
| 分類 | 不具合（標準ライブラリの誤った結果。CBOR の整数項目の値が元の浮動小数点数と異なる） |
| 優先度 | P2（エラーなしに値が変わるが、隣り合う値の間隔が 4 以上になる大きさの整数値に限られ、同じ浮動小数点型へ読み戻せば元の値になり、メモリ安全性に影響しないため） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW23](../_perfs/PW23-wave23-p2-stdlib-collections-serde-numerics-tensor-and-gpu.md) |
| 関連 | [D08](_completed/D08-json-serialization.md)（`Json`・`Cbor` と `Encode`／`Decode` を追加した）, [D29](_completed/D29-direct-streaming-utf8-json-derive.md)（`encode_into` を追加し、`Json.serialize` と `Json.encode_utf8` の出力を同じにすると決めた）, [GC08](GC08-decoders-report-later-error-before-duplicate-key.md)（同じ `std/Cbor.tz` の `members_at` で、返すエラーの順序を直すチケット。変える関数が違うので、どちらを先に直してもよい） |
| 親 | [PW23](../_perfs/PW23-wave23-p2-stdlib-collections-serde-numerics-tensor-and-gpu.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない）。2026-12-24 に、既定案を今より遅くならない形へ書き直し、HEAD `46034af5` の複製に当てて試した（D-76）。同じ日に、書く桁が変わる値も今より速くなる形へさらに替え、`f128` を含めて試した（D-77） |
| 承認 | 承認済み（2026-12-24、D1 は D-77、D2 は D-76）: D1・D2。D1: `f16`〜`f128` の `Encode` は、最短表記が別の整数になる値だけ、整数の全桁を書く。`Json` の出力も同じ値で変わる。最短表記に指数が付かないと値から分かる整数は、最短の桁を探さずに全桁を書くので、書く桁が変わる `f16`・`f32`・`f64` の値も今より速い。D2: `Cbor.deserialize` は、浮動小数点の項目を今と同じ範囲で整数型へ受理し、正確な値を返す |
| 影響 | 次の範囲の整数値を持つ `f16`（4112 以上）・`f32`（33554448 以上）・`f64`（`2^54` 以上）・`f128`（`2^114` 以上）を `Cbor.serialize` で書くプログラムと、その範囲の浮動小数点の項目を `Cbor.decode`・`Cbor.deserialize` で読むプログラム。負の値も同じ。レコードや配列の要素でも起きる。最短表記が正確な値と一致する値、指数表記になる値、小数部のある値は、整数の項目にならないか、正しい整数の項目になる。`f16`・`f32` の小数と指数表記になる `f32` の値は、別の規則で値が変わる（「文書が一つに決めていない動作」を参照） |
| 主な影響ファイル | `std/Cbor.tz`（`simple`）, `std/Json.tz`（`encode_number`・`encode_number_into` と浮動小数点の `Encode`）, `tests/fixtures/cbor/Main.tz`, `tests/fixtures/json/Main.tz`, `tests/features.mjs`, `docs/language/05-control-and-expressions.md` |
| 再現 | 「現状」を参照 |

## 現状

`Cbor.encode` は、`Json.Numeral` の字句に `.`・`e`・`E` がなければ、その数字列を正確な整数として書きます（`std/Cbor.tz:22-29` の `is_integer_text`、`:100-119` の `number`）。一方、浮動小数点数から字句を作る 2 か所は、`str` と同じ最短表記を使います。最短表記は「同じ型へ解析し直すと元の値に戻る最短の桁数」で（`docs/language.md:6384`）、大きな整数では下位の桁が 0 で埋められ、正確な値と異なります。指数表記になるのは、指数が「有効桁数 + 6」以上のときだけなので（`docs/language.md:6390`）、それより小さい値は別の整数の数字列になります。

以下の `tsuzuri` は `target/debug/tsuzuri` です。プログラムは 1 つずつ別のディレクトリに `Main.tz` として置き、そのディレクトリで実行しました。2 つのプログラムの出力は、native の `-O0`・`-O1`・`-O2`・`-O3` と `-O0 --backend fast` で同じでした。同じ値を調べる `tsuzuri test` は、native と wasm32 の `-O0`・`-O3`、wasm64 の `-O3` で同じ結果でした。実行したホストは macOS（AArch64）だけで、Linux・Windows・x86-64 では実行していません。

### 経路 1: `Cbor.decode` が浮動小数点の項目を最短表記の字句にする（`std/Cbor.tz:291`）

`simple`（`:281-297`）は、読んだ `f64` を `numeral_of (str number)` で `Json.Number` にします。その値を `Cbor.encode` に渡すと別の整数になり、`Cbor.deserialize` で整数型へ読んでも別の整数になります。

```text
def hex :: ref [ubyte] -> string
fn hex bytes =
    let digits = "0123456789abcdef"
    let mut units = Vec.empty()
    for byte in bytes do
        units = Vec.push_owned digits[(byte >>> 4ubyte) as i64] units
        units = Vec.push_owned digits[(byte &&& 15ubyte) as i64] units
    String.of_u16 (Vec.to_array units)

def main :: unit -> i32 = \() ->
    let two64: [ubyte] = [0xfa, 0x5f, 0x80, 0x00, 0x00]
    let two60: [ubyte] = [0xfa, 0x5d, 0x80, 0x00, 0x00]
    let value = Cbor.decode (ref two64) |> Result.get
    let again = Cbor.encode (ref value) |> Result.get
    do! IO.puts $"decode fa5f800000 -> {Json.to_utf8 (ref value)}"
    do! IO.puts $"encode again -> {hex (ref again)}"
    let whole: Result<i64, Json.Error> = Cbor.deserialize (ref two60)
    do! IO.puts $"deserialize<i64> fa5d800000 -> {Result.get whole}"
    0
```

`tsuzuri run Main.tz -O0` の stdout は次のとおりです。stderr は空で、終了コードは 0 です。

```text
decode fa5f800000 -> 18446744073709552000
encode again -> c249010000000000000180
deserialize<i64> fa5d800000 -> 1152921504606847000
```

入力は単精度の `2^64`（18446744073709551616）と `2^60`（1152921504606846976）です。2 行目は `2^64 + 384` の bignum、3 行目は `2^60 + 24` です。期待する結果は、2 行目が `2^64` を表す項目（進め方 1 では `c249010000000000000000`）、3 行目が `1152921504606846976` です。

### 経路 2: `Cbor.serialize` が浮動小数点数を最短表記の字句にする（`std/Json.tz:574-576`）

`Cbor.serialize`（`std/Cbor.tz:394-397`）は `Encode.encode` の結果を `Cbor.encode` に渡します。`f16`・`f32`・`f64`・`f128` の `Encode`（`std/Json.tz:1630-1645`）は `encode_number` を呼び、`Display.display value` を字句にします。

```text
def hex :: ref [ubyte] -> string
fn hex bytes =
    let digits = "0123456789abcdef"
    let mut units = Vec.empty()
    for byte in bytes do
        units = Vec.push_owned digits[(byte >>> 4ubyte) as i64] units
        units = Vec.push_owned digits[(byte &&& 15ubyte) as i64] units
    String.of_u16 (Vec.to_array units)

def main :: unit -> i32 = \() ->
    let double: f64 = 1152921504606846976.0
    let single: f32 = 134217728.0f32
    let half: f16 = 65504.0f16
    let quad: f128 = 41538374868278621028243970633760768.0f128
    let double_bytes = Cbor.serialize (ref double) |> Result.get
    let single_bytes = Cbor.serialize (ref single) |> Result.get
    let half_bytes = Cbor.serialize (ref half) |> Result.get
    let quad_bytes = Cbor.serialize (ref quad) |> Result.get
    do! IO.puts $"f64 2^60 -> {hex (ref double_bytes)}"
    do! IO.puts $"f32 2^27 -> {hex (ref single_bytes)}"
    do! IO.puts $"f16 65504 -> {hex (ref half_bytes)}"
    do! IO.puts $"f128 2^115 -> {hex (ref quad_bytes)}"
    let back: Result<f64, Json.Error> = Cbor.deserialize (ref half_bytes)
    do! IO.puts $"f16 65504 read as f64 -> {Result.get back}"
    0
```

`tsuzuri run Main.tz -O0` の結果です。stderr は空で、終了コードは 0 です。

| 出力の行 | 書かれた整数 | 正しい整数の項目 |
| --- | --- | --- |
| `f64 2^60 -> 1b1000000000000018` | `2^60 + 24` | `1b1000000000000000` |
| `f32 2^27 -> 1a08000002` | 134217730（`2^27 + 2`） | `1a08000000` |
| `f16 65504 -> 19ffdc` | 65500 | `19ffe0` |
| `f128 2^115 -> c24f080000000000000000000000000002` | `2^115 + 2` | `c24f` の後に `08` と 14 個の `00` |
| `f16 65504 read as f64 -> 65500` | 65500 | 65504 |

`f16`・`f32` では、最短表記が `f16`・`f32` としての最短なので、書かれた整数を `f64` で読んでも元の値になりません。`f16` の 0 から 65504 までの整数値を全部調べると、2456 個が別の数として書かれます。

### 仕様との関係

個々の段階は文書に書かれています。`Encode` の数値は `str` の最短表記で（`docs/language.md:4345`）、整数の字句は CBOR の整数になります（`:4353`）。整数値の浮動小数点数が CBOR の整数項目になること（`1.0` が `01`）も、D08 の既知の制限に記録されています。しかし、数値そのものが変わることを書いた文書はなく、次の記述に反します。

- `docs/language.md:4353`: 「RFC 8949 の決定的な符号化（最短の引数、長さを前置、値を保つ最短の浮動小数点、符号化したキーの辞書順）」「整数の字句は整数（64 ビットを超えれば bignum）、それ以外の数値は `f64` に一度だけ丸めた値です。」
- `_features/_completed/D08-json-serialization.md:814`: 「CBOR は数値を値で保存するので JSON の字句（`1.0` と `1`）は残らない。」
- `tsuzuri-docs` の `docs/stdlib/encoding/cbor.md:9` と `:11`: 「同じ論理値からは常に同一のバイト列が得られます。」「浮動小数点数は値を正確に保持できる最短精度（…）へ自動短縮され」

### 起きる条件と起きない条件

影響を受けるのは、整数値で、隣り合う値の間隔が 4 以上あり、最短表記が指数のない別の整数になる値です。間隔が 2 以下の範囲では、10 の倍数がすべてその型の値なので、最短表記は正確な値になります。見つかった最小の値は、`f16` が 4112（`4110` になる）、`f32` が 33554448（`33554450`）、`f64` が 18014398509481992（`18014398509481990`）です。`f128` の 2 のべき乗では `2^115` が最小です。

`Cbor.decode` した値の JSON の字句、`Cbor.encode` し直したバイト列、整数型への `Cbor.deserialize` は、native の `-O0`・`-O3` で次のとおりです。

| 入力の項目（値） | 字句 | 再符号化 | `i64`／`i128` で読む | 正誤 |
| --- | --- | --- | --- | --- |
| `f93c00`（1.0） | `1` | `01` | 1 / 1 | 正（型だけが変わる既知の制限） |
| `fa5a000000`（`2^53`） | `9007199254740992` | `1b0020000000000000` | 同じ値 | 正 |
| `fa5a800000`（`2^54`） | `18014398509481984` | `1b0040000000000000` | 同じ値 | 正 |
| `fa5b000000`（`2^55`） | `36028797018963970` | `1b0080000000000002` | 字句と同じ値 | 誤（+2） |
| `fadd800000`（`-2^60`） | `-1152921504606847000` | `3b1000000000000017` | 字句と同じ値 | 誤（-24） |
| `fa5f000000`（`2^63`） | `9223372036854776000` | `1b80000000000000c0` | `NumberRange` / 字句と同じ値 | 誤（+192） |
| `fa62800000`（`2^70`） | `1180591620717411300000` | `c2493ffffffffffffff2a0` | `NumberRange` / 字句と同じ値 | 誤（-3424） |
| `fb4415af1d78b58c40`（1e20） | `1e+20` | 入力と同じ | どちらも `ExpectedType "integer"` | 正 |
| `f93e00`（1.5）、`f98000`（-0.0） | `1.5`、`-0` | 入力と同じ | 1.5 は `ExpectedType "integer"`、-0.0 は 0 | 正 |

同じ型の浮動小数点数へ読み戻すと元の値になります（`f64` と `f16` のフィールドを持つレコードの往復で確認）。`i128`・`d64`・`d128` の `Cbor.serialize` は、調べた値（それぞれ 18446744073709552000、1152921504606847、`2^64`）では正確でした。

### 文書が一つに決めていない動作: `f16`・`f32` の小数と指数表記

`Cbor.serialize 0.1f32` は `fb3fb999999999999a`（倍精度の 0.1）を書き、`f32` の値を正確に表す `fa3dcccccd` にはなりません。字句 `0.1` を `f64` に一度だけ丸めるという `docs/language.md:4345`・`:4353` の規則どおりですが、`cbor.md:11` の「値を正確に保持できる最短精度」とは合いません。`f16` の正の有限値 31743 個のうち、小数部のある 23214 個が `f64` で読むと別の値になります。指数表記になる `f32` の整数値も同じ規則を通り、`18446744073709551616.0f32`（`2^64`）は字句 `1.8446744e+19` から倍精度の 18446744000000000000（`fb43effffffddad230`）になります。これは不具合と確定していません。今のまま残します（「決定事項」D1）。

### 決定事項（2026-12-24 承認、D1 は D-77、D2 は D-76）

**D1: 経路 2 は、`f16`・`f32`・`f64`・`f128` の `Encode` で直します。** 最短表記が別の整数になる値だけ、整数の全桁を書きます。

- `Json.serialize` などの JSON の出力も同じ値で変わります。例えば、`1152921504606846976.0` の出力は `1152921504606847000` から `1152921504606846976` に、`134217728.0f32` は `134217730` から `134217728` に、`65504.0f16` は `65500` から `65504` に変わります。桁数は同じです。変更後の JSON も同じ型へ読み戻せば元の値になり、`f64` や整数型で読む側にも正確に渡ります。
- `docs/language.md:4345` の「数値は `str` の最短表現」に例外を足し、`tests/features.mjs:4137` の期待値 `{"Blue":1.5,"Red":65500}` を `65504` に変えます。`f16`・`f32` の小数と指数表記になる `f32` の値は今のままとし、その規則を `cbor.md` に書きます。
- 今の実装は、`inf` と `nan` を見つけるために、書いた字句を全文字調べます。`f16`・`f32`・`f64` では、値の大きさを比べるだけで有限だと分かるので、この検査を省きます。
- `str` が整数値を指数表記にするのは、最短表記を整数として書くと末尾に 0 が 7 個以上並ぶときだけです（`docs/language/06-numerics-recursion-abi.md:312`）。隣り合う値の間隔の半分以内に 10,000,000 の倍数がなければ、最短表記の末尾に 0 は 7 個並びません。その整数は、最短の桁を探さずに全桁をそのまま書きます。命令数の多い、最短の桁を探す計算が要らなくなるので、書く桁が変わる値も今より速くなります（「試作の結果」を参照）。

採らない案は次の 4 つです。

- D-76 で承認した案（どの値でも最短表記を先に求め、桁が変わる値だけを書き直す）: 値は正しくなりますが、桁が変わる値の命令数が今より増えます（`2^63` 程度の `Json.encode_utf8` で 1 個あたり 1,133 → 1,529 命令、`Json.serialize` で 1,527 → 2,049 命令）。
- `Encode` に CBOR 用の 3 番目のメソッドを足す案: JSON の出力は変わらず、`f16`・`f32` の小数も正確に書けます。ただし、`dyn Encode` のスロットが 1 つ増え、`src/polymorph/classes.rs:425-465` のシグネチャ、`src/derive.rs`、`src/anonymous_union.rs`、std の全コレクションのインスタンスを変えます。`encode` だけを手書きしたインスタンスの内側では、誤った値が残ります。
- 実装を変えず、`Cbor.serialize` の整数が最短表記の値になることを文書に書く案: CBOR を読む他の実装へ誤った整数が渡り続けます。
- `Json.serialize` だけを `encode_into` 経由に変えて JSON の出力を保つ案: `Json.serialize` と `Json.encode_pretty` の数値の字句が食い違います。

**D2: 浮動小数点の項目を整数型へ読むとき、受理する範囲を変えずに正確な値を返します。** 今は、字句に指数がなければ受理し（1.0 は 1）、指数があれば整数値でも `ExpectedType "integer"` です（1e7 と 1e20 で確認）。この規則を `cbor.md` に書きます。浮動小数点の項目をすべて拒否すると、`f93c00` を `i64` で読む今のプログラムが失敗するので採りません。

### 形式モデルでの反例

Lean 4 の定理です。`implIntegerOfFloat m k` は `m * 2^k` の最短表記を整数として読んだ値、`specIntegerOfFloat m k` は `m * 2^k` です。

```text
theorem cex_float_2p60 :
    implIntegerOfFloat (2 ^ 52) 8 = 1152921504606847000 ∧
    specIntegerOfFloat (2 ^ 52) 8 = 1152921504606846976 ∧
    implIntegerOfFloat (2 ^ 52) 8 < 2 ^ 63
theorem impl_exact_below_2p53 (m : Nat) (_hm : m < 2 ^ 53) :
    implIntegerOfFloat m 0 = specIntegerOfFloat m 0
```

F* の補題です。

```text
let shortest_text_of_2p60 (n:nat)
  : Lemma (requires (reads_back_as_2p60 n /\ n % 1000 = 0)) (ensures n = 1152921504606847000)
let cex_float_2p64 ()
  : Lemma (reads_back_as_2p64 18446744073709552000 /\ 18446744073709552000 <> two64 /\
           distance 18446744073709552000 = 384)
```

`f64` の `2^53` 未満では字句が正確な値になること（上の 2 番目の定理）と、CBOR のヘッダの往復（`head_roundtrip`）は証明できました。モデルは `f64` だけを扱い、`str` が指数表記へ切り替える条件を含みません。

## 進め方

1. **`std/Json.tz` の `f16`・`f32`・`f64` の `Encode`（`:1630-1641`）を変えます**。`encode_number`（`:574-576`）と `encode_number_into`（`:783-788`）は、整数・10 進・固定小数点の型も使うので変えません。浮動小数点用に、次の関数を `encode_number_into` の後に足します。

   ```text
   /// Whether `text`, the shortest text of a finite float, has a point or an exponent.
   private def has_point :: ref string -> bool = \text ->
       let mut index = 0
       while index < text.length && text[index] != 46i16u && text[index] != 101i16u do index = index + 1
       index < text.length

   /// Writes every digit of `value`, an integer whose magnitude is below 1e23, with 64-bit arithmetic.
   private def write_whole :: own f64 -> ref mut Vec<ubyte> -> unit = \value output ->
       let magnitude = if value < 0.0 then - value else value
       if value < 0.0 then Vec.push_mut 45uy output
       if magnitude < 18446744073709551616.0 then write_u64_ascii (magnitude as i64u) output
       else
           let high = (magnitude / 18446744073709551616.0) as i64u
           let low = (magnitude - (high as f64) * 18446744073709551616.0) as i64u
           // 2^64 = 18446744073 * 10^9 + 709551616
           let rest = high * 709551616i64u + low % 1000000000i64u
           write_u64_ascii (high * 18446744073i64u + low / 1000000000i64u + rest / 1000000000i64u) output
           let mut part = rest % 1000000000i64u
           let mut place = 100000000i64u
           while place > 0i64u do
               Vec.push_mut ((part / place) as ubyte + 48uy) output
               part = part % place
               place = place / 10i64u

   /// The value of `magnitude` when it is an integer whose shortest text has no exponent, and 0 when that is not certain.
   /// A float is shown with an exponent when its shortest text would end in seven zeros. `precision` is the number of
   /// significand bits, so `whole >>> precision` is at least half the distance to the next value: without a multiple of
   /// 10^7 that near, the shortest text cannot end in seven zeros.
   private def plain_whole :: own i64u -> own f64 -> i64u = \precision magnitude ->
       if !(magnitude < 18446744073709551616.0) then 0i64u
       else
           let whole = magnitude as i64u
           let rest = whole % 10000000i64u
           let near = whole >>> precision
           if whole as f64 == magnitude && rest > near && 10000000i64u - rest > near then whole else 0i64u

   /// Whether every digit of a value that `plain_whole` left open has to be written: it is an integer above the exact
   /// range, and its shortest text has no exponent.
   private def needs_digits :: own i64u -> own f64 -> ref string -> bool = \precision magnitude text ->
       if magnitude < 18446744073709551616.0 then
           let whole = magnitude as i64u
           whole >>> precision != 0i64u && whole as f64 == magnitude && !(has_point text)
       else magnitude < 1e23 && !(has_point text)

   /// Whether `number` has a fraction. Every float of at least 2^53 is an integer, so 2^64 bounds the conversion.
   private def fractional :: own f64 -> bool = \number ->
       let magnitude = if number < 0.0 then - number else number
       magnitude < 18446744073709551616.0 && (magnitude as i64u) as f64 != magnitude

   private def rec encode_whole :: Display<'a> => ref 'a -> own f64 -> own i64u -> Result<Value, Error> = \value number precision ->
       let magnitude = if number < 0.0 then - number else number
       let whole = plain_whole precision magnitude
       if whole != 0i64u then
           let mut digits: Vec<ubyte> = Vec.with_cap 24
           if number < 0.0 then Vec.push_mut 45uy (ref mut digits)
           write_u64_ascii whole (ref mut digits)
           Result.Ok (Number (Numeral { text: text_of digits }))
       elif !(magnitude < 1.0 / 0.0) then Result.Error (failure NonFinite (- 1))
       else
           let text = Display.display value
           if needs_digits precision magnitude (ref text) then
               let mut digits: Vec<ubyte> = Vec.with_cap 24
               write_whole number (ref mut digits)
               Result.Ok (Number (Numeral { text: text_of digits }))
           else Result.Ok (Number (Numeral { text: Utf8String.of_str (ref text) }))

   private def rec encode_float :: Display<'a> => ref 'a -> own f64 -> own i64u -> Result<Value, Error> = \value number precision ->
       if fractional number then Result.Ok (Number (Numeral { text: Utf8String.of_str (ref (Display.display value)) }))
       else encode_whole value number precision

   private def rec encode_whole_into :: Display<'a> => ref 'a -> own f64 -> own i64u -> ref mut Vec<ubyte> -> Result<unit, Error> = \value number precision output ->
       let magnitude = if number < 0.0 then - number else number
       let whole = plain_whole precision magnitude
       if whole != 0i64u then
           if number < 0.0 then Vec.push_mut 45uy output
           write_u64_ascii whole output
           Result.Ok ()
       elif !(magnitude < 1.0 / 0.0) then Result.Error (failure NonFinite (- 1))
       else
           let text = Display.display value
           if needs_digits precision magnitude (ref text) then write_whole number output
           else push_ascii_string_into (ref text) output
           Result.Ok ()

   private def rec encode_float_into :: Display<'a> => ref 'a -> own f64 -> own i64u -> ref mut Vec<ubyte> -> Result<unit, Error> = \value number precision output ->
       if fractional number then
           push_ascii_string_into (ref (Display.display value)) output
           Result.Ok ()
       else encode_whole_into value number precision output
   ```

   - インスタンスは `encode_float value ((deref value) as f64) precision` と `encode_float_into value ((deref value) as f64) precision output` を呼びます。`precision` は仮数部のビット数です（`f16` は `11i64u`、`f32` は `24i64u`、`f64` は `53i64u`）。
   - 小数部のある値は、`fractional` の比較と変換だけで見分け、最短表記をそのまま書きます。`2^53` 以上の値に小数部はないので、`i64u` に変換できない `2^64` 以上の値を調べる必要はありません。
   - `plain_whole` の `whole >>> precision` は、隣り合う値の間隔の半分以上、間隔未満の値です。`rest` は 10,000,000 で割った余りなので、2 つの比較で、間隔の半分以内に 10,000,000 の倍数がないことが分かります。倍数が近くにある値と `2^64` 以上の値は 0 を返し、最短表記を求める側に進みます。`0.0` と `-0.0` もこちらに進み、今と同じ `0` と `-0` になります。
   - 有限の浮動小数点数の表示は必ず JSON の数値なので、`is_numeral` の検査は要りません。無限大と NaN は `!(magnitude < 1.0 / 0.0)` で `NonFinite` になります。
   - 有効桁数が 17 以下なので、指数のない字句は 1e23 未満です。`magnitude >= 1e23` の値は、指数のある字句をそのまま使います。
   - 全桁は 64 bit の演算だけで作ります。`str (value as i128)` を使う形も試しましたが、128 bit の除算が桁ごとに実行され、`2^53` 以上の整数値の `Json.encode_utf8` が 1 個あたり 1,163 命令から 11,477 命令になりました。
   - `encode` と `encode_into` の両方を変えます。片方だけを変えると、`Json.serialize` と `Json.encode_utf8` の出力が同じだと定める `docs/language.md:4351` に反します。
2. **`f128` の `Encode`（`:1642-1645`）を変えます**。`f128` の比較と変換は 1 回で 1 万命令を超えることがあり、値の大きさを比べると普通の値が遅くなります。そのため、`f128` の演算を使わず、最短表記の字句から全桁を作ります。

   ```text
   private def digits_value :: own i64 -> own i64 -> ref Vec<ubyte> -> i64u = \start finish digits ->
       let mut value = 0i64u
       for index in start ..< finish do value = value * 10i64u + ((digits[index] - 48uy) as i64u)
       value

   /// Turns `digits[start ..]`, the shortest text of an integer `f128` with 35 to 42 digits, into every digit of the
   /// value. The value is that integer rounded to 113 bits, and the rounding only touches the low 64 bits, so no `f128`
   /// arithmetic is needed.
   private def exact_f128 :: own i64 -> ref mut Vec<ubyte> -> unit = \start digits ->
       let split = digits.length - 19
       let first = Int.max start (split - 19)
       let tail = (digits_value first split digits as i128u) * 10000000000000000000i128u + (digits_value split digits.length digits as i128u)
       let upper = digits_value start first digits
       // 10^38 modulo 2^64, and 10^38 / 2^38 = 5^38.
       let low = tail as i64u + upper * 687399551400673280i64u
       let mut head = (((upper as i128u) * 363797880709171295166015625i128u + (tail >>> 38)) >>> 75) as i64u
       let mut shift = 0
       while head != 0i64u do
           shift = shift + 1
           head = head >>> 1
       if shift > 0 then
           let size = 1i64u <<< shift
           let below = low &&& (size - 1i64u)
           let half = size >>> 1
           let up = below > half || (below == half && ((low >>> shift) &&& 1i64u) == 1i64u)
           let mut rest = if up then (size - below) as i64 else 0 - (below as i64)
           let mut index = digits.length - 1
           while rest != 0 && index >= start do
               let sum = rest + (digits[index] as i64) - 48
               let last = sum % 10
               let digit = if last < 0 then last + 10 else last
               digits[index] = (digit + 48) as ubyte
               rest = (sum - digit) / 10
               index = index - 1

   private def write_f128 :: own f128 -> ref mut Vec<ubyte> -> Result<unit, Error> = \number output ->
       let text = str number
       // `nan`, `inf` and `-inf` are the texts that do not end in a digit.
       if text[text.length - 1] > 57i16u then Result.Error (failure NonFinite (- 1))
       else
           let sign = if text[0] == 45i16u then 1 else 0
           let start = output.length + sign
           push_ascii_string_into (ref text) output
           // Integers of at most 34 digits are below 2^113 and exact.
           if text.length - sign > 34 && !(has_point (ref text)) then exact_f128 start output
           Result.Ok ()
   ```

   - `encode` は `Vec.with_cap 48` のバッファに `write_f128` で書き、`text_of` で字句にします。`encode_into` は `write_f128 (deref value) output` を呼びます。
   - 34 桁以下の整数は `2^113` 未満なので、最短表記が正確な値です。指数のない字句は 42 桁までです。
   - 最短表記の整数を 113 bit に丸めると（ちょうど中間なら偶数側）、元の値に戻ります。`exact_f128` は、丸めで変わる差を下位 64 bit だけで計算し、字句の末尾の桁に足します。128 bit の乗算は 2 回で、除算はしません。
   - `BigInt` は使いません（`src/stdlib.rs:109-114` で `Json` は `BigInt` を読み込みません）。
3. **`std/Cbor.tz` の `simple`（`:291`）が `f64` の `Encode` を使うようにします**（経路 1）。`Result.Ok (numeral_of (str number), next)` を次の形に替えます。手順 1 の規則がそのまま使われます。

   ```text
   match Encode.encode (ref number) with
   | Result.Ok json -> Result.Ok (json, next)
   | Result.Error error -> Result.Error error
   ```

   - `Cbor.number` の規則は変えません。`18446744073709552000i128` は、今と同じ `c249010000000000000180` になる必要があります。
4. **既存の期待値を変えます**。`tests/features.mjs:4137` の `65500` を `65504` にします（`tests/fixtures/json/Main.tz:283` の `65504.0f16`）。この行のほかに期待値の変更が必要になったら、変わった値が「決定事項」D1 の範囲にあるか確認します。試作では、`json` と `cbor` の suite で変わったのはこの行だけでした。
5. **`tests/fixtures/cbor/Main.tz` と `tests/features.mjs` の `cbor`（`:4183`）にテストを足します**。
   - `cbor_input` の `| _ -> "f93c00"` を `| 34 -> "f93c00"` にし、`fa5f800000`・`fa5d800000`・`fa5b000000`・`fa62800000`・`fadd800000`・`fa5a000000`・`fb4415af1d78b58c40` を足します。`decode_hash` の期待値は、順に `18446744073709551616`・`1152921504606846976`・`36028797018963968`・`1180591620717411303424`・`-1152921504606846976`・`9007199254740992`・`1e+20` です。
   - `fa5d800000` を `i64`、`fa5f800000` を `i128` で読み、`1152921504606846976` と `18446744073709551616i128` に等しいかを `bool` で返す `export def` も足します。`f93c00` は `i64` で 1、`fb4415af1d78b58c40` は `i128` で `ExpectedType "integer"` のままであることも確認します。
   - 次の関数を足します。

   ```text
   def serialized :: Encode<'a> => ref 'a -> i64
   fn serialized value = fnv (ref (Result.get (Cbor.serialize value)))

   /// The FNV-1a hash of `Cbor.serialize` of the integer-valued float of case `case`.
   export def float_bytes :: own i64 -> i64
   fn float_bytes case =
       match case with
       | 0 -> serialized (ref 65504.0f16)
       | 1 -> serialized (ref 134217728.0f32)
       | 2 -> serialized (ref 18014398509481992.0)
       | 3 -> serialized (ref (-1152921504606846976.0))
       | 4 -> serialized (ref 18446744073709551616.0)
       | 5 -> serialized (ref 41538374868278621028243970633760768.0f128)
       | 6 -> serialized (ref 9007199254740992.0)
       | 7 -> serialized (ref 1e22)
       | _ -> serialized (ref 18446744073709552000i128)

   /// The number of `f16` integers from 0 to 65504 that `Cbor.serialize` writes as another number.
   export def half_integers :: i64
   fn half_integers =
       let mut wrong = 0
       for n in 0 ..= 65504 do
           let half = n as f16
           if (half as f64) == (n as f64) then
               let bytes = Result.get (Cbor.serialize (ref half))
               let back: Result<f64, Json.Error> = Cbor.deserialize (ref bytes)
               if Result.get back != (n as f64) then wrong = wrong + 1
       wrong
   ```

   - `float_bytes` の期待値は、順に `19ffe0`・`1a08000000`・`1b0040000000000008`・`3b0fffffffffffffff`・`c249010000000000000000`・`c24f08` と 14 個の `00`・`1b0020000000000000`・`fb4480f0cf064dd592`・`c249010000000000000180` の `fnv64(hexBytes(...))`、`half_integers` は `0n` です。今のコンパイラでは、`float_bytes` の 0〜5 が一致せず、6〜8 は一致し、`half_integers` は 2456 です（wasm32 の `-O0`・`-O3` と wasm64 の `-O3` で確認）。
6. **`tests/fixtures/json/Main.tz` と `tests/features.mjs` の `json` にテストを足します**。`1152921504606846976.0`・`134217728.0f32`・`65504.0f16`・`41538374868278621028243970633760768.0f128` について、`Json.serialize` と `Json.encode_utf8` が全桁の同じ字句を返すことを確認します。`f128` の NaN と無限大が `NonFinite` のままであることも足します（`f64` の NaN と `f32` の無限大は `text_rules` の 2・3 にあります）。
   - `plain_whole` の境界も足します。全桁を書く整数と、指数表記のままの整数の両方が要ります: 10,000,000 の倍数（`10000000.0` は `1e+7`、`90000000.0` は `9e+7`、`100000001.0` は `100000001`）、`2^53`・`2^64` とその前後の値、`1e22`、`1e23`、それぞれの負の値。`f128` は、`2^113`・`2^114` の前後の値、繰り上がりで桁が続けて変わる値、`1e41f128`、`1e42f128` を足します。
   - 疑似乱数の整数値と、10,000,000 の倍数の前後の値について、`Json.serialize` の字句が、`str` の字句に小数点か指数があればその字句と、なければ `str (value as i128)` と同じことを、`-O0` と `-O3` で確認します。
   - `tests/json.mjs` の `cbor_hash`（`:468-484`）には、これらの値の入力を足せません。この関数は再符号化したバイト列が最初と同じことを求めますが、小数の字句で書いた整数値は、整数の項目に変わるためです。
7. **文書を直します**。
   - `docs/language/05-control-and-expressions.md:623`: 「数値は `str` の最短表現」に、`f16`・`f32`・`f64`・`f128` の整数値で最短表現が指数のない別の整数になるときは全桁を書く、という例外を足します。
   - 同 `:631`: `Cbor.decode` が浮動小数点の項目を同じ規則の字句にすること、整数型へ読めるのは字句に小数部と指数がないときだけであることを足し、`node scripts/gen-docs.mjs` で `docs/language.md` を作り直します。
   - `tsuzuri-docs` の `docs/stdlib/encoding/json.md:90` と `cbor.md:11`・`:66-72` を同じ内容に合わせます。`f16`・`f32` の小数と、指数表記になる `f32` の値は、最短表記を `f64` に丸めた値になることも書きます。
8. **検証します**。`cargo build` の後に「受け入れ条件」のコマンドを実行します。

### 試作の結果

手順 1〜4 を HEAD `8b55cf5e` の複製に当てて確かめました。ホストは macOS arm64、Clang は Apple clang 21.0.0 です。Linux・Windows・x86-64 では試していません。

**値**: `Json.serialize` と `Json.encode_utf8` の字句を、別のプログラムで計算した正しい字句と比べました。`f64`・`f32`・`f16` の 200,785 個（うち、書く桁が変わる値は 68,489 個）と、`f128` の 24,008 個（同じく 9,092 個）は、`-O0` と `-O3` のどちらでも、すべて一致しました。`plain_whole` の判定の境界も別に調べました。`2^64` までの 10,000,000 の倍数と 2 のべき乗について、`f64` は前後 3 つ、`f32` は前後 2 つまでの値、合わせて 288,280 個（書く桁が変わる値は 50,782 個）が、`-O0` と `-O3` ですべて一致しました。

`node tests/json.mjs`、`tests/features.mjs` の `json`・`cbor`（native と wasm32 の `-O0`・`-O3`、および wasm64）、`cargo nextest run --locked --test suite_stdlib json:: std_examples:: std_argument_order::` の 51 個も通りました。`tests/features.mjs` の期待値は、`65500` を `65504` に変えただけです。

**速さ**: 1 要素あたりの命令数です（今 → 試作。native の `-O3`、10,000 要素の配列を 20 回処理）。

| 値 | `Json.encode_utf8` | `Json.serialize` | `Cbor.serialize` | `Cbor.deserialize` |
| --- | --- | --- | --- | --- |
| 小数（`i * 0.37 + 0.001`） | 897 → 760 | 1,259 → 1,153 | 2,078 → 1,994 | 1,999 → 1,779 |
| 小さい整数値 | 411 → 209 | 712 → 523 | 1,325 → 1,138 | 996 → 992 |
| 指数表記（`1e40` 程度） | 938 → 834 | 1,350 → 1,249 | 2,213 → 2,135 | 2,066 → 1,866 |
| `f32` の小数 | 657 → 542 | 1,004 → 908 | 1,780 → 1,705 | 1,832 → 1,653 |
| `2^63` 程度の整数値（書く桁が変わる） | 1,133 → 416 | 1,527 → 964 | 2,843 → 2,283 | 1,722 → 1,719 |
| `2^53` 以上の整数値 | 1,039 → 368 | 1,389 → 852 | 2,539 → 1,991 | 1,570 → 1,565 |
| `f32` の `2^27` 以上の整数値 | 681 → 275 | 1,032 → 664 | 1,878 → 1,511 | 1,240 → 1,240 |

`f128` は、次のとおりです（1,000 要素の配列）。

| 値 | `Json.encode_utf8` | `Json.serialize` | `Cbor.serialize` | `Cbor.deserialize` |
| --- | --- | --- | --- | --- |
| 小数 | 20,691 → 20,669 | 21,043 → 20,993 | 23,187 → 23,144 | 19,667 → 19,524 |
| 小さい整数値 | 13,069 → 12,994 | 13,359 → 13,332 | 13,930 → 13,878 | 15,015 → 15,018 |
| `2^115` 程度の整数値（書く桁が変わる） | 65,787 → 66,198 | 66,396 → 66,922 | 438,779 → 439,454 | 31,755 → 31,661 |
| 指数表記（`1e60` 程度） | 25,412 → 25,288 | 25,878 → 25,792 | 28,103 → 28,022 | 24,147 → 23,878 |

**残る費用**: `f128` の `2^114` 以上の整数値で、書く桁が変わる値だけ、書き込みの命令数が 0.2〜0.8 % 増えます。今は求めていない正確な桁を計算するためです。実行ファイルの大きさは、`f64`・`f32` の計測用のプログラムで 496 バイト（175,416 → 175,912）、`f128` の計測用のプログラムで 304 バイト増えました。

## 受け入れ条件

- [ ] 経路 1 の再現プログラムが `18446744073709551616`、`c249010000000000000000`、`1152921504606846976` を出力し、stderr が空で、終了コードが 0 です（native の `-O0`・`-O3`）。
- [ ] 経路 2 の再現プログラムの 5 行が、表の「正しい整数の項目」の列と一致します（native の `-O0`・`-O3`）。
- [ ] `node tests/features.mjs target/debug/tsuzuri json cbor` が、追加したケースを含めて通ります（native と wasm32 の `-O0`・`-O3`）。`TSUZURI_TEST_WASM_TARGET=wasm64` を付けた実行も通ります。
- [ ] `half_integers` が 0 を返します。
- [ ] 「試作の結果」の 1 つ目の表のすべての行で、`Json.encode_utf8`・`Json.serialize`・`Cbor.serialize` の命令数が今より減り、`Cbor.deserialize` の命令数が測定の誤差（0.5 %）を超えて増えません。`f128` の表では、どの値でも増加が 1 % 未満です。同じ Clang で測った前後の値を PR に書きます。
- [ ] 今の正しい結果が変わりません。「起きる条件と起きない条件」の表の「正」の行、`Json.parse u8"1.8446744073709551616e19"` の `Cbor.encode`（`fa5f800000`）、`18446744073709552000i128` の `Cbor.serialize`（`c249010000000000000180`）、`Json.serialize` の `0.1f32`（`0.1`）・`10000000.0`（`1e+7`）・`-0.0`（`-0`）・`1e22`（`1e+22`）を、テストか実行で確認します。
- [ ] NaN と無限大の `Json.encode`・`Json.encode_utf8`・`Cbor.serialize` が、4 つの型とも `NonFinite` を返します。
- [ ] `node tests/json.mjs target/debug/tsuzuri` が通ります。
- [ ] `cargo nextest run --locked --test suite_stdlib json:: std_examples:: std_argument_order::` が通ります。
- [ ] `node scripts/gen-docs.mjs --check` と、`tsuzuri-docs` の `node scripts/check-docs.mjs docs/stdlib/encoding/json.md docs/stdlib/encoding/cbor.md` が通ります。
- [ ] `node scripts/slot.mjs -- cargo nextest run --locked --workspace` と `node scripts/check-pr-ready.mjs` が通ります。

## 対象外

- 整数値の浮動小数点数が CBOR の整数項目になること（`1.0` が `01`）は、D08 の既知の制限のまま変えません。
- `f64` の項目を `f32` で読むとき、値が隣り合う 2 つの `f32` のちょうど中間にあると、`x as f32` と異なる側へ丸められることがあります。`1 + (2k + 1) / 2^24` の 2000 個では 1009 個が異なりました（native の `-O3`）。最短表記の小数を `f32` へ丸めるためで、このチケットの変更では直りません。
- 重複キーの後ろに別の誤りがあるとき、`Json.decode_utf8` と `Cbor.decode` が後ろの誤りを返す不具合は、[GC08](GC08-decoders-report-later-error-before-duplicate-key.md) で扱います。
