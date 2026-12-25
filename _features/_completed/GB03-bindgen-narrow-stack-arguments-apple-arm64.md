# GB03: macOS の arm64 で `tsuzuri bindgen` が生成した宣言を使って C の関数を呼ぶと、レジスターに載らない `bool` や 8・16 ビットの引数が、警告なしに別の値になって届く

| 項目 | 内容 |
| --- | --- |
| ID | GB03 |
| 分類 | 不具合（FFI。C の ABI と一致しない宣言の生成） |
| 優先度 | P1（警告なしに、C の関数とコールバックが誤った値を受け取る。起きるのは、整数の引数が 8 個を超え、その先に 32 ビット未満の引数が 2 つ続く宣言だけ） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 関連 | E11・E12・M07・M02 |
| 親 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 状態 | done |
| 起票 | 2026-12-23（値渡しの ABI を Clang と比べて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64、Apple Clang 21.0.0。「進め方」1 と 2 の修正は、`W2002` の本文の変更を除いて、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様が約束しているとおりに `// skipped` と `W2002` を出す修正。`extern def` の意味は変えない） |
| 影響 | macOS arm64 で `tsuzuri bindgen`（`--objc` を含む）が生成した宣言。すべての最適化レベルと、`--backend fast`・`llvm`。Linux と Windows の arm64、x86-64 は、スタックの引数が 8 バイトずつ並ぶので起きない（Linux と Windows では実行していない） |
| 主な影響ファイル | `src/bindgen.rs`（`function_line`、`callback`、`Emitter::new`）, `src/bindgen_objc.rs`（`Renderer::function`）, `src/bindgen_driver.rs`（`W2002` の本文）, `tests/bindgen.rs`, `tests/bindgen_objc.rs`, `tests/bindgen.mjs`, `docs/language/01-overview-and-declarations.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム: C のヘッダー `draw.h` と、その実装 `draw.c`。

```c
long style(long canvas, int x, int y, int width, int height, int size, int color, int align, _Bool bold, _Bool italic, _Bool underline);
long each_pixel(long (*visit)(long a, long b, long c, long d, long e, long f, long g, long h, unsigned char red, unsigned char green));
```

```c
#include "draw.h"
long style(long canvas, int x, int y, int width, int height, int size, int color, int align, _Bool bold, _Bool italic, _Bool underline) {
    return bold * 100 + italic * 10 + underline;
}
long each_pixel(long (*visit)(long a, long b, long c, long d, long e, long f, long g, long h, unsigned char red, unsigned char green)) {
    return visit(1, 2, 3, 4, 5, 6, 7, 8, 12, 34);
}
```

`tsuzuri bindgen draw.h -o Draw.tz` は、警告を出さずに、2 つの関数の宣言を生成します。`Main.tz` は、1 つのファイルで試せるように、その 2 行を貼ったものです。

```text
// 次の 2 行は、`tsuzuri bindgen draw.h -o Draw.tz` の出力をそのまま貼ったもの
extern "style" def style :: i64 -> i32 -> i32 -> i32 -> i32 -> i32 -> i32 -> i32 -> bool -> bool -> bool -> i64
extern "each_pixel" def each_pixel :: (i64 -> i64 -> i64 -> i64 -> i64 -> i64 -> i64 -> i64 -> i8u -> i8u -> i64) -> i64

def visit :: i64 -> i64 -> i64 -> i64 -> i64 -> i64 -> i64 -> i64 -> i8u -> i8u -> i64 =
    \_ _ _ _ _ _ _ _ red green -> (red as i64) * 1000 + (green as i64)

def main :: unit -> i32 = \() ->
    let s = style 1 2 3 4 5 6 7 8 true true true
    let p = each_pixel visit
    do! IO.puts $"style {s}, each_pixel {p}"
    0
```

- 実際の結果:

```text
$ clang -O1 -mmacosx-version-min=12.0 -c draw.c
$ tsuzuri run Main.tz --link draw.o
style 100, each_pixel 12001
```

`-O0`、`-O0 --backend llvm`、`-O1`、`-O3`、`-O0 -g` でも、`style` は `100` です。`each_pixel` の下 3 桁は、だれも書いていないスタックの値なので、環境によって変わります。
システムの関数でも起きます。`tsuzuri bindgen --objc --framework CoreFoundation` が生成した `CFUUIDCreateWithBytes` に、`00` から `FF` までの 16 バイトを渡すと、`00112233-4455-6677-8899-AABBCCDDEEFF` ではなく `00112233-4455-6677-0000-008800000099` の UUID ができます。

- 期待する結果と根拠: 同じ呼び出しを C で書くと `style 111, each_pixel 12034` です。`docs/language/01-overview-and-declarations.md` の「C ヘッダーからの生成」は、「C の ABI が上記のホスト ABI と一致すると確かめられる宣言だけを生成し、それ以外は推測で変換せず、その位置に `// skipped <C の名前>: <理由>` の行を残して警告 `W2002` を報告します。」と書いています。したがって、この 2 つの関数は生成されず、`W2002` になるはずです。

- 原因（行番号は HEAD `53d32133` のもの）: Tsuzuri のホスト ABI は、`bool` と 8・16 ビットの整数を 32 ビットに広げて渡します（`src/llvm.rs` の `abi_type`、9155〜9157 行。引数は `src/llvm_imports.rs` の 720〜729 行、コールバックの仮引数は `src/llvm_abi.rs` の 1688 行）。これは仕様どおりの動作で、手書きの `extern def` の `bool` は C の `int32_t` を表します（同じ文書の「ホスト関数のインポート」）。
  macOS の arm64 の C は、スタックの引数を値の大きさのまま詰めます。レジスターに載る引数と、8 バイトずつ並ぶほかのターゲットでは、広げても位置は変わりません。32 ビット未満の引数がスタックに 2 つ続くと、2 つ目の位置が変わります。

| `style` の引数 | C の関数が読む位置 | Tsuzuri が書く位置 |
| --- | --- | --- |
| `bold` | `sp + 0` | `sp + 0` |
| `italic` | `sp + 1` | `sp + 4` |
| `underline` | `sp + 2` | `sp + 8` |

  `src/bindgen.rs` の `Scalar::of`（1505 行）と `in_role`（1544 行）は、引数を 1 つずつ見て `unsigned char` を `i8u` などに対応させ、並びの中の位置を調べません。`src/bindgen_objc.rs` の `function_types`（2914 行）も同じです。

- 起きる条件: スタックに載る引数のうち、32 ビット未満のものが 2 つ続くことです。32 ビット未満の引数が 1 つだけのとき、または次が 32 ビット以上のときは、どちらの詰め方でも次の引数の位置が同じになります。たとえば `CGImageCreate` は、`bool` の次が enum なので正しく動きます。
  macOS 27.3 の SDK のヘッダーでは、CoreFoundation の `CFUUIDCreateWithBytes` と `CFUUIDGetConstantUUIDWithBytes` の 2 個の関数が当てはまります。CoreGraphics・CoreText・CoreServices・AudioToolbox・Accelerate・Security・IOKit・sqlite3・zlib の関数の引数には 1 個もありません。
  Objective-C のメッセージとブロックは、幅を保って渡すので正しく動きます（`src/llvm_imports.rs` の 711〜719 行と `src/llvm_objc.rs` の 1117〜1121 行、M02）。

- 見つけ方: 値渡しのレコードの ABI を Clang と比べる検査の途中で、実行して見つけました。モデルは関わらないので、付録はありません。

## 進め方

1. `src/bindgen.rs` に、C の引数の並びを先頭から数え、位置が変わる最初の引数を返す関数を足します。
   - 整数・ポインター・ハンドルは整数レジスターを 1 つ、`float`・`double` は浮動小数点レジスターを 1 つ使います。どちらも 8 個で、使い切った後の引数はスタックに載ります。
   - スタックに載る引数が `_Bool` か 8・16 ビットの整数で、スタックに載る直前の引数も同じなら、その引数の位置が変わります。
   - 調べるのは、`clang -dumpmachine` のターゲットが Apple の arm64 のときだけです。`Emitter::new`（2069 行）が受け取るターゲットから決めます。
   - `function_line`（2586 行）は、該当する関数を `parameter N is …` の理由で `Err` にします。`callback`（2788 行）は、該当する関数ポインターで `None` を返し、それを受け取る関数を今の `unsupported type` の理由で `// skipped` にします。
   - `--buffer` の組も、C の引数の並びのまま（ポインターと長さで 2 つ）数えます。
   - `W2002` の本文は、最後に「declare it by hand or wrap it in a C function with a supported signature」（`src/bindgen_driver.rs` の 139 行。Objective-C では 1011 行の「declare it by hand if you need it」）と勧めます。手書きの `extern def` でも引数の位置は同じくずれるので、この理由では、C の関数で包むことだけを勧めます。
2. `src/bindgen_objc.rs` の `Renderer::function`（3908 行）で、同じ関数を使って C の関数を調べます。値渡しの struct は、同じ型の浮動小数点数 1〜4 個なら浮動小数点レジスターをその数だけ、それ以外は 16 バイト以下なら整数レジスターを 1〜2 個、16 バイトを超えれば 1 個（アドレス）使います。残りのレジスターが足りない struct は全体がスタックに載り、その後の同じ種類の引数もすべてスタックに載ります。メッセージは調べません。
3. 回帰テストを足します。
   - `tests/bindgen.rs`（ターゲットは `arm64-apple-darwin27.0.0`）: `style` と `each_pixel` が `// skipped` になる。受け入れ条件の 4 つの関数は生成される。同じ関数が、`x86_64-unknown-linux-gnu` では今までどおり生成される。`reports_skip_reasons_in_order`（587 行）に、新しい理由を足す。
   - `tests/bindgen_objc.rs`: `CFUUIDCreateWithBytes` と同じ形の関数が `// skipped` になる。
   - `tests/bindgen.mjs`: 受け入れ条件の 4 つの関数を C でコンパイルしてリンクし、値を確かめる。
4. `docs/language/01-overview-and-declarations.md` の「C ヘッダーからの生成」と「Objective-C のヘッダーからの生成」の、生成しない宣言の一覧に、この条件を足して `node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs` のネイティブ連携のページ（`compiler/native-interop`）も同じ内容にします。
5. `extern def` の引数を、スタックに載るときだけ元の幅で渡す直し方は採りません。C の `int32_t` を `bool` で受ける手書きの宣言が動かなくなるからです。

## 受け入れ条件

macOS の arm64 で確かめます。

- [x] `tsuzuri bindgen draw.h -o Draw.tz` が、`style` と `each_pixel` に `W2002` を 1 つずつ出し、`Draw.tz` に `extern` の行はなく、`// skipped style: …` と `// skipped each_pixel: …` がある。`style` の `W2002` の本文に「declare it by hand」がない。
- [x] `tsuzuri bindgen --objc --framework CoreFoundation --api list.txt -o .`（`list.txt` は `CFUUIDCreateWithBytes` の 1 行）が、`W2002` を出し、`CFUUIDCreateWithBytes` の宣言を生成しない。
- [x] 次の 4 つの関数の宣言は今と同じように生成され、Tsuzuri から呼んだ結果が C から呼んだ結果と一致する（`tests/bindgen.mjs` で `81 1234 909 -1655` を検証）。
- [x] ターゲットが Linux のときの `bindgen` の出力は変わらない（`tests/bindgen.rs::gb03_skips_narrow_stack_pairs_only_on_apple_arm64`）。
- [x] `cargo test --locked --test suite_ffi bindgen`（85 passed）、`node tests/bindgen.mjs target/debug/tsuzuri`、`node tests/bindgen_objc.mjs target/debug/tsuzuri` が通る。

## 実装と検証（2026-12-25）

### 変更内容
- `src/bindgen.rs`: 共通ヘルパー `AbiParam`・`is_apple_arm64`・`narrow_stack_pair`・`c_abi_param` を追加。`Emitter` に `apple_arm64` を保持し、`function_line` では生パラメータ配列から判定して `parameter N is a bool or 8-/16-bit integer packed on the stack on Apple arm64` を返し、`callback` では該当する関数ポインタパラメータを `None` にする。
- `src/bindgen_objc.rs`: `Renderer::function` で `objc_narrow_stack_pair` を呼び、`Base::Struct` は HFA（同一浮動小数点 1〜4 要素なら浮動小数点レジスタ消費）および LP64 レイアウト（16 バイト以下は 1〜2 汎用レジスタ、超過は間接 1 レジスタ）を判定して `crate::bindgen::narrow_stack_pair` を共用。
- `src/bindgen_driver.rs`: C と Objective-C の `W2002` で理由に `"packed on the stack"` を含む場合は `"declare it by hand"` を省き、`"wrap it in a C function with a supported signature"` のみを案内。
- `docs/language/01-overview-and-declarations.md`: C および Objective-C のヘッダー生成のスキップ条件一覧に本制約を追記（`docs/language.md` の再生成は統合フェーズへ保留）。
- `tests/bindgen.rs`, `tests/bindgen_objc.rs`, `tests/bindgen.mjs`: `gb03_skips_narrow_stack_pairs_only_on_apple_arm64`（Apple arm64 vs Linux x86-64、`across_float` 境界含む）、`gb03_skips_narrow_stack_pairs_in_c_functions`、および C リンク実行検証（`last`・`then_int`・`eight`・`apart`）と `style` の `W2002` 文面検査を追加。

### 検証コマンドと結果
- `cargo fmt --all -- --check`: 通過。
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 通過（警告 0 件）。
- `node scripts/slot.mjs -- cargo test --locked --test suite_ffi bindgen`: `85 passed; 0 failed`。
- `node tests/bindgen.mjs target/debug/tsuzuri`: 全項目通過（GB03 `81 1234 909 -1655` 含む）。
- `node tests/bindgen_objc.mjs target/debug/tsuzuri`: `Fixture.h`・`AppKit list` 通過。
- `CoreFoundation` 実 SDK 確認: `CFUUIDCreateWithBytes` が `W2002`（`parameter 10 is a bool or 8-/16-bit integer packed on the stack on Apple arm64; wrap it in a C function with a supported signature`）でスキップされた。

### チケットからの差異・備考
- `tsuzuri-docs`（`docs/compiler/native-interop.md`）の同期と `docs/language.md` の再生成、およびワークスペース T2 は統合フェーズへ保留。

## 対象外

- 幅を保って渡す宣言（C の `unsigned char` をそのまま表す属性など）を `extern def` に足し、該当する関数も生成すること。言語の変更なので、必要になったときに別のチケットで決める。それまでは、`int` で受ける C の関数で包む。
- Tsuzuri の関数どうしの呼び出しで、レコードの小さいフィールドがずれる不具合。GA98 で直す。
