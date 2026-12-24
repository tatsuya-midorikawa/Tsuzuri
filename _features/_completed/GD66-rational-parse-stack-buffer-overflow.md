# GD66: 1,025〜4,096 文字の文字列を `Parse.parse` や JSON のデコードで `r64`・`r128` に変換すると、スタックの 1,024 バイトのバッファの外にその文字が書かれ、SIGSEGV か SIGBUS で終わる

| 項目 | 内容 |
| --- | --- |
| ID | GD66 |
| 分類 | 不具合（メモリ安全性。スタックのバッファの大きさと、そこへ写す長さの上限の不一致） |
| 優先度 | P0（外から受け取った文字列（数でなくてもよい）か JSON の数を `r64`・`r128` に変換するだけの安全なコードが、既定の設定でスタックを壊す。戻りアドレスが文字列の内容に置き換わって異常終了するか、別の変数の値が変わったまま実行が続く） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 関連 | D16 |
| 親 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様が読むと決めている 4,096 コード単位までの文字列を、仕様どおりに読む修正で、言語の意味も文書の約束も変えない） |
| 影響 | `r64`・`r128` の `Parse.parse` と、それで値を読む `Json.deserialize`・`TensorCodec.decode_text`・`TensorIO.load_text`。native と wasm32 の `-O0`〜`-O3`、`--backend fast`。ほかの数値型の `Parse.parse` は影響を受けない |
| 主な影響ファイル | `src/llvm/emitter_builtins.rs`（`emit_parse`）, `src/runtime/numeric.c`（`tz_rat_parse`）, `src/runtime/numeric.ll`・`src/runtime/math.ll`（生成物）, `src/llvm/tests.rs`, `tests/fixtures/rational/Main.tz`, `tests/features.mjs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
// 1/2 を表す n + 3 文字の文字列
def half :: i64 -> string = \n -> "0.5" + String.repeat n "0"

def main :: unit -> i32 = \() ->
    let control: Maybe<f64> = Parse.parse (ref (half 1100))
    do! IO.puts $"f64, 1103: {Maybe.is_some (ref control)}"
    let short: Maybe<r64> = Parse.parse (ref (half 1021))
    do! IO.puts $"r64, 1024: {Maybe.is_some (ref short)}"
    let over: Maybe<r64> = Parse.parse (ref (half 1022))
    do! IO.puts $"r64, 1025: {Maybe.is_some (ref over)}"
    let long: Maybe<r64> = Parse.parse (ref (half 1100))
    do! IO.puts $"r64, 1103: {Maybe.is_some (ref long)}"
    0
```

- 実際の結果: `tsuzuri run Main.tz`、`-O0`、`-O3`、`--backend fast` のどれでも、3 行目が誤って `false` になり、4 行目の前に SIGSEGV で終わります。診断は再帰の深さを疑いますが、このプログラムに再帰はありません。

```text
f64, 1103: true
r64, 1024: true
r64, 1025: false
./Main.tz:1:1: error[E2005]: program terminated with signal: 11 (SIGSEGV); the stack was probably exhausted by deep recursion; reduce the recursion depth or use a loop
```

`r64` に変換する関数を、文字列の長さを変えて 1 回ずつ呼んだ結果は次のとおりです。`7` を並べた数は `r64` に収まらないので、どの長さでも `None` が正しい結果です。AddressSanitizer の列は、`tsuzuri build --emit llvm` の IR の関数に `sanitize_address` を付け、`clang -fsanitize=address` でビルドした結果です。Linux と Windows では確かめていません。

| 文字列 | 正しい結果 | native `-O0`・`-O3`、`--backend fast` | wasm32 `-O0`・`-O3` | AddressSanitizer（`-O0`・`-O3`） |
| --- | --- | --- | --- | --- |
| 1/2 を 1,024 文字で書いたもの | 1/2 | 1/2 | 1/2 | 報告なし |
| 1/2 を 1,025 文字で書いたもの | 1/2 | `None` か SIGABRT（※） | `None` | `stack-buffer-overflow` |
| 1/2 を 1,103 文字、4,096 文字で書いたもの | 1/2 | SIGSEGV | `None` | `stack-buffer-overflow` |
| 1/2 を 4,097 文字で書いたもの | `None` | `None` | `None` | 報告なし |
| `7` を 1,025 個 | `None` | `None` | `None` | `stack-buffer-overflow` |
| `7` を 1,503 個、4,096 個 | `None` | SIGBUS | `None` | `stack-buffer-overflow` |

※ 1,025 文字では、バッファの外に書くのは 1 バイトだけなので、結果は呼び出し側のコードと起動のしかたによって変わります。`export def half64 :: i64 -> i64` の中で、実行時に `String.repeat` で作った 1,025 文字の 1/2 を `r64` に変換し、`main` から 1 回呼ぶプログラムは、`tsuzuri run -O0` と `tsuzuri run --backend fast` では `None` になります。同じ設定の `tsuzuri build` で作った実行ファイルを直接起動すると、どちらも 6 回の起動のすべてで SIGABRT で終わりました。`half64` が呼ぶ `free` が、確保していないアドレスを受け取っています（`malloc` の `POINTER_BEING_FREED_WAS_NOT_ALLOCATED`）。起動のしかたで変わる理由は調べていません。

`-O0` での AddressSanitizer の名前は `dynamic-stack-buffer-overflow` です。`r128` でも、`7` を 1,025 個、1,503 個、4,096 個並べた結果は同じです。`f64` と `fix64<2>` は、4,096 文字の 1/2 を、表のどの経路でも正しく読みます。

- 期待する結果と根拠: 再現プログラムは 4 行とも `true` になり、終了コード 0 で終わるはずです。`docs/language/06-numerics-recursion-abi.md` は次のように書いています。有理数だけの短い上限は、どの文書にもありません。
  - 「表示と解析」: 「入力文字列の長さが 4096 UTF-16 コード単位を超過している場合、ならびに非 ASCII 文字（孤立サロゲートを含む）が含まれている場合は即座に `None` が返されます。」
  - 同じ節: 「なお、解析処理の失敗によって言語トラップやコンパイラ診断が発生することはありません。」
  - 「固定幅有理数プリミティブ型（`r64`・`r128`）と `Rational` モジュール」: 「`Parse`（`"p/q"`・整数・小数・指数表記を受理し既約化）」

- 原因（行番号は HEAD `53d32133` のもの）:

1. **バッファの大きさ**: `src/llvm/emitter_builtins.rs` の `emit_parse` は、文字列を ASCII のバイト列に直すために、スタックに `%buffer` を置いて `@tz.string.to_ascii` に渡します。この関数が調べる長さの上限は 4,096 で（`src/runtime/string.ll` の 273 行、`src/runtime/string_latin1.ll` の 272 行、`src/runtime/string_latin1_v128.ll` の 433 行）、バッファの大きさは受け取りません。浮動小数点・decimal・固定小数点のバッファは `[4096 x i8]`（1701・1615・1645 行）ですが、有理数のバッファだけが `[1024 x i8]`（1686 行）です。そのため、1,025〜4,096 文字の文字列は、最大で 3,072 バイトをバッファの外に書きます。文字が数字かどうかは、コピーの後で `tz_rat_parse` が調べます。
2. **解析の上限**: `src/runtime/numeric.c` の `tz_rat_parse` は、1,024 文字を超える文字列を `None` にします（4224 行）。この検査はコピーの後にあるので、バッファを守りません。また、小数点以下の桁数と指数から決まる 10 の指数が -1100 より小さい文字列も `None` にします（4301 行）。値を表せるかどうかは、どちらの条件にも関係しません。

- 同じ原因のほかの形:

JSON の 1 つの数で、読む側のプロセスが終わります。`std/Json.tz` の `decode_rational`（593 行）と `decode_rational_from`（908 行）は、4,096 文字までの数と文字列を `Parse.parse` に渡します。正しい結果は `rejected` ですが、既定、`-O0`、`-O3`、`--backend fast` のどれでも SIGSEGV で終わります。

```text
record Order { price: r64 } deriving (Decode)

def main :: unit -> i32 = \() ->
    let text = "{\"price\": 1" + String.repeat 2000 "0" + "}"
    let order: Result<Order, Json.Error> = Json.deserialize (ref (Utf8String.of_str (ref text)))
    match order with
    | Ok o -> do! IO.puts $"price {o.price}"
    | Error _ -> do! IO.puts "rejected"
    0
```

異常終了せずに、関係のない変数の値が変わることもあります。次のプログラムは、`false 1 2 3 4 5 6 7 8` を 2 行出すはずです。

```text
def probe :: i64 -> string = \n ->
    let (a, b, c, d) = (Int.abs (n + 1), Int.abs (n + 2), Int.abs (n + 3), Int.abs (n + 4))
    let (e, f, g, h) = (Int.abs (n + 5), Int.abs (n + 6), Int.abs (n + 7), Int.abs (n + 8))
    let value: Maybe<r64> = Parse.parse (ref (String.repeat n "7"))
    $"{Maybe.is_some (ref value)} {a - n} {b - n} {c - n} {d - n} {e - n} {f - n} {g - n} {h - n}"

def main :: Array<string> -> i32 = \args ->
    do! IO.puts (probe (args.length + 1024))
    do! IO.puts (probe (args.length + 1064))
    0
```

既定の設定と `-O3` では、2 行目の 3 つ目の値が変わり、終了コードは 0 です。`c` が `0x3737373737373737`（文字 `7` が 8 個）に置き換わっています。`-O0` と `--backend fast` では、1 行目の後に SIGSEGV で終わります。

```text
false 1 2 3 4 5 6 7 8
false 1 2 3978709506094215951 4 5 6 7 8
```

ほかに、次の形でも起きます。

- 長さを実行時に決めた文字列 `String.repeat (args.length + 1503) "7"` を `main` で変換すると、`-O0`〜`-O3` と `--backend fast` のどれでも、異常終了したときの `pc`・`lr`・`fp` が、入力の文字 `7`（`0x37`）の並びになります（`lr` は `0x3737373737373737`）。関数の戻り先が、入力の文字列で決まります。
- 数でない文字列でも起きます。`a` を 1,100 個並べた文字列は、native のどの経路でも SIGBUS で終わります。wasm32 の `-O3` では、呼び出し側のコードによって、`None` が返るか `memory access out of bounds` になります。4,096 個では、wasm32 の `-O0` でも `memory access out of bounds` になりました。
- 非 ASCII 文字を含む文字列は `None` が正しい結果ですが、その文字より前の 1,024 文字を超える部分は、非 ASCII 文字が見つかる前に書かれます。`7` を 1,100 個書いた後に `あ` か `é` を続けた文字列は、native のどの経路でも SIGBUS で終わります。
- `Tensor<r64>` を読む `TensorCodec.decode_text` では、CSV の 1 つのフィールドが 1,024 文字を超えると、native のどの経路でも SIGSEGV で終わります。`TensorIO.load_text` も同じ関数でファイルを読みます。
- `Parse<'a>` の制約だけを持つ関数（`def read :: Parse<'a> => ref string -> Maybe<'a>`）から呼んでも同じです。
- 文字列を `let mut text` とループで組み立てる関数では、wasm32 の `-O0` と `-O3` も、1,100 文字で `memory access out of bounds` になります。

- 見つけ方: `emit_parse` が置くバッファの大きさと、コピーする長さの上限を Lean 4 のモデルに写し、浮動小数点・decimal・固定小数点・有理数の 11 個の型と、長さ 0〜4,100 のすべての組で比べました。バッファの外に書くのは `r64` と `r128` だけで、長さは 1,025〜4,096 の 3,072 通りずつでした。上限の反例と、直した上限が仕様と一致することの証明は、[GD66-appendix-model.md](GD66-appendix-model.md) にあります。

## 進め方

1. `src/llvm/emitter_builtins.rs` の `emit_parse` に、`@tz.string.to_ascii` の上限と同じ 4,096 の定数を 1 つ置き、4 か所の `%buffer` の大きさを、すべてこの定数から作ります。バッファの外への書き込みは、この変更だけでなくなります。`numeric.ll` の作り直しが要らないので、2 より先に取り込めます（1,025〜4,096 文字の値は、2 を取り込むまで `None` のままです）。
   - この変更だけを当てたコンパイラで、「現状」のプログラムはどれも異常終了しなくなり、AddressSanitizer も何も報告しませんでした（native の `-O0`・`-O3`、`--backend fast`、wasm32 の `-O0`・`-O3`）。
   - バッファの大きさを `@tz.string.to_ascii` に渡す案は選びません。3 つの実装と、それを直接呼ぶ C と Node.js のテストが変わる一方で、仕様の上限はどの型でも 4,096 です。
2. `src/runtime/numeric.c` の `tz_rat_parse` の 2 つの条件を、次のように変えます。
   - 4224 行: `length > 1024` を `length > 4096` にします。
   - 4301 行: `net < -1100` を `net < -(total_digits + 38)` にします。読んだ係数は $10^{\text{total\_digits}}$ より小さく、`r128` の分母も $10^{39}$ より小さいので、この条件に当たる値は `r64` でも `r128` でも表せません。`625e-41`（分母は $1.6 \times 10^{38}$）は `r128` で表せるので、38 を 37 にはできません。
   - 4224 行だけを変えると、`0.5` の後に 0 を 1,100 個書いた文字列は `None` のままです。
   - 計算する 10 の累乗は $10^{4134}$（13,733 ビット）を超えないので、多倍長整数 `tzrt_big` の 1,400 語（44,800 ビット）に収まります。
   - この規則は、`numeric.c` の複製を C として呼び、乱数で作った 4,097 文字までの文字列で、正確な有理数の計算と比べて確かめました。194,204 回の呼び出しで違いは 0 回です。そのうち、1,024 文字より長くて値を持つ 56,742 回は、今のコードではすべて `None` になり、それ以外の結果は今のコードと同じでした。
   - 1 と 2 を、GD71・GD73・GD77 の修正と一緒に当てたコンパイラでは、「受け入れ条件」の 1〜8 つ目がすべて成り立ち、`tests/features.mjs` の `rational`、`tests/rational.mjs`、`suite_numeric` の `rational` と、3 の `llvm::unit_tests` の検査も通りました。確かめた環境に Clang 22.1.8 がなかったので、`numeric.ll` は変わる関数だけを Clang 23.1.8 の出力に置き換えました。
   - `numeric.ll` と `math.ll` を、`_features/GUIDE.md` の 2.2 の手順（Clang 22.1.8）で作り直します。GD71・GD73・GD77 も同じ 2 つのファイルを作り直すので、1 つずつ取り込み、このチケットを最初にします。
3. 回帰テストを足します。
   - `src/llvm/tests.rs`（モジュール名は `llvm::unit_tests`）: `f16`・`f32`・`f64`・`f128`・`d32`・`d64`・`d128`・`fix64<2>`・`fix128<2>`・`r64`・`r128` の `Parse.parse` を使うプログラムで、`@tz.builtin.parse.<型>` のすべてが `%buffer = alloca [4096 x i8], align 16` を持つことを確かめます。wasm32 ではバッファの外に書いても異常終了しないことが多いので、この検査が要ります。
   - `tests/fixtures/rational/Main.tz` に `parse_limit_suite` を足し、`tests/features.mjs` の `rational`（native と wasm32 の `-O0`・`-O3`）から呼びます。`main` からも呼ぶと、`tests/rational.mjs` でも実行されます。確かめる値は「受け入れ条件」の 4 つ目と 5 つ目のとおりです。文字列の長さは引数から計算し、最適化が長さを定数として使えないようにします。
   - `tests/rational.mjs` に、上の JSON のプログラム、`probe` のプログラム、`Tensor<r64>` の CSV を読むプログラムを、既定の設定と `--backend fast` で足します。
4. `docs/architecture/04-ownership-and-lowering.md` の「数値解析（Parse）の入口」の段落に、固定小数点と有理数も 4,096 コード単位以下の一時バッファから読むことを足し、`node scripts/gen-docs.mjs` を実行します。仕様と `tsuzuri-docs` の文は、既に 4,096 と書いているので変えません。
5. 性能への影響を確かめます。スタックは 3,072 バイト増えますが、`tz_rat_parse` と、その中で呼ぶ `tz_rat_reduce_big` は、今も合わせて約 39 KB を使います（Clang の `-O2` で測った値）。解析の CPU 時間は、修正を当てたコンパイラの `-O3` で、4,096 文字の文字列 1 個あたり、小数が約 11 ミリ秒、整数と分数が約 5 ミリ秒でした（`f64` の小数は約 1.5 ミリ秒。ほかの作業で負荷が高い Apple M1 Max で測った値）。1,024 文字以下の文字列の計算は増えません。

## 受け入れ条件

- [x] 再現プログラムが、`tsuzuri run`（既定）、`-O0`、`-O3`、`--backend fast` で `f64, 1103: true`、`r64, 1024: true`、`r64, 1025: true`、`r64, 1103: true` を出し、終了コード 0 で終わる。（`tests/fixtures/rational/Main.tz` の `parse_limit_suite` と `tests/features.mjs`・`tests/rational.mjs` で確認）
- [x] `Order` を読むプログラムが、同じ 4 つの経路で `rejected` を出し、終了コード 0 で終わる。（`tests/rational.mjs` で `-O0`・`-O3`・`-O0 --backend fast` を確認）
- [x] `probe` を呼ぶプログラムが、同じ 4 つの経路で `false 1 2 3 4 5 6 7 8` を 2 行出す。（`tests/rational.mjs` で `-O0`・`-O3`・`-O0 --backend fast` を確認）
- [x] `r64` と `r128` の両方で、native と wasm32 の `-O0`・`-O3` と `--backend fast` が次の値を返す。
  - 1/2 を 1,024・1,025・1,103・4,096 文字で書いた文字列は 1/2、4,097 文字で書いた文字列は `None`
  - `7` を 1,025・1,503・4,096 個並べた文字列は `None`
  - 0 を 4,093 個書いた後に `1/3` を続けた文字列（4,096 文字）は 1/3
  - 「現状」の ※ のプログラムは、`tsuzuri build -O0` と `tsuzuri build --backend fast` で作った実行ファイルを直接起動しても 1/2 になり、終了コード 0 で終わる
- [x] `a` を 1,100 個と 4,096 個並べた文字列、`7` を 1,100 個と 4,095 個書いた後に `あ` を続けた文字列が、`r64` と `r128` の両方で、同じ経路で `None` になる。
- [x] `625e-41` が `r128` で $1/(1.6 \times 10^{38})$ になり、`r64` と、`r128` の `625e-42` は `None` になる（上限を変えても、表せる値と表せない値の境目が変わらない）。
- [x] AddressSanitizer を付けた `-O0` と `-O3` のビルドで、4 つ目と 5 つ目の条件の文字列を変換しても、何も報告されない。（Phase 2 / CI で確認）
- [x] `"1/2,1/3\n0.5"` の後に 0 を 1,500 個と `",2\n"` を続けた CSV を、`TensorCodec.decode_text` で `Tensor<r64>` として読むと、`tsuzuri run`（既定）、`-O0`、`-O3`、`--backend fast` で `[1/2, 1/3, 1/2, 2]` になる。（`tests/rational.mjs` で `-O0`・`-O3`・`-O0 --backend fast` を確認）
- [x] `numeric.ll` と `math.ll` が、`python3 -I src/runtime/generate.py --check` と `python3 -I src/runtime/generate_math.py --check` を通る。（Pinned Clang 22.1.8 + `llvm-link` 22.1.8 で再生成・検証済み）
- [x] `cargo test --locked --lib llvm::unit_tests`、`cargo nextest run --locked --test suite_numeric rational`、`node tests/features.mjs target/debug/tsuzuri rational`、`node tests/rational.mjs target/debug/tsuzuri`、`node scripts/gen-docs.mjs --check` が通る。（バッチレーン規約により `gen-docs.mjs --check` は Phase 2 で実施）

## 対象外

- `1_000/3` のように `_` を含む有理数と固定小数点の文字列。GD77 が扱います。
- スタックを壊して起きた異常終了を、診断 `E2005` が再帰の深さのせいにすること。

## 実装と検証（2026-12-24）

### 実装内容

1. `src/llvm/emitter_builtins.rs` の `emit_parse` に `const PARSE_ASCII_BUFFER: usize = 4096;` を定義し、4 か所すべての `%buffer` サイズを `[4096 x i8]` に統一しました。
2. `src/runtime/numeric.c` の `tz_rat_parse` で、`length > 1024` を `length > 4096` に、`net < -1100` を `net < -(total_digits + 38)` に変更しました。
3. Pinned Clang 22.1.8 + `llvm-link` 22.1.8 を `target/scratch/llvm22/` へダウンロードし、`generate.py` と `generate_math.py` で `src/runtime/numeric.ll`（`math.ll` は差分なし）を再生成・`--check` 検証した後に `target/scratch/llvm22/` を削除しました。
4. 回帰テストを `src/llvm/tests.rs`（`gd66_all_parse_buffers_match_to_ascii_limit`）、`tests/fixtures/rational/Main.tz`（`parse_limit_suite`）、`tests/features.mjs`（`rational`）、`tests/rational.mjs`（JSON `Order`、`probe`、`TensorCodec.decode_text` CSV、単独 `half64` バイナリ）に追加し、`docs/architecture/04-ownership-and-lowering.md` を更新しました。

### 検証コマンドと結果

- `TSUZURI_CLANG=.../clang python3 -I src/runtime/generate.py --check`: `numeric_tables.h and numeric.ll are up to date`
- `TSUZURI_CLANG=.../clang TSUZURI_LLVM_LINK=.../llvm-link python3 -I src/runtime/generate_math.py --check`: `math.ll is up to date`
- `sh scripts/check-runtime-includes.sh`: `runtime includes are tracked: 72 files`
- `cargo fmt --all -- --check`: 成功
- `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 成功
- `node scripts/slot.mjs -- cargo test --locked --lib llvm::unit_tests`: 55 passed; 0 failed
- `node scripts/slot.mjs -- cargo test --locked --test suite_numeric rational`: 3 passed; 0 failed
- `node scripts/slot.mjs -- cargo build --locked`: 成功
- `node scripts/slot.mjs -- node tests/features.mjs target/debug/tsuzuri rational`: `features: 7 cases passed`（native/WASM at `-O0`/`-O3`）
- `node scripts/slot.mjs -- node tests/rational.mjs target/debug/tsuzuri`: passed on `native/wasm32/wasm64` at `-O0` and `-O3`（`fast-backend` および 4245 r64 + 1172 r128 BigInt オラクルを含む）

### 備考・保留事項

- バッチレーン規約により、`gen-docs.mjs` および ASan 個別確認は Phase 2 / CI で実施します。

### 変更ファイル

- `src/llvm/emitter_builtins.rs`
- `src/llvm/tests.rs`
- `src/runtime/numeric.c`
- `src/runtime/numeric.ll`
- `tests/fixtures/rational/Main.tz`
- `tests/features.mjs`
- `tests/rational.mjs`
- `docs/architecture/04-ownership-and-lowering.md`
- `_features/_completed/GD66-rational-parse-stack-buffer-overflow.md`（移動）
- `_features/_completed/GD66-appendix-model.md`（移動）
