# GC70: x86-64 の `--freestanding` の object が、`Math.floor`・`Math.round` などを使うと、仕様の一覧にない libm の関数 `floor`・`ceil`・`trunc` を参照する

| 項目 | 内容 |
| --- | --- |
| ID | GC70 |
| 分類 | 不具合（文書が約束した外部シンボルの一覧との違い） |
| 優先度 | P2（丸めの関数を 1 つ使うだけで、C ライブラリのない x86-64 のプログラムがリンクできない。誤りはリンクのときに分かり、値は誤らない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | F13・NC13 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（object の未定義シンボルを調べて見つけ、起草の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64 からのクロスビルド。修正は試していない） |
| 承認 | 不要（仕様の一覧のとおりにする修正で、丸めの結果も文書の約束も変えない） |
| 影響 | x86-64 の Linux（gnu・musl）と Windows（MSVC・MinGW）の `--freestanding` の `--emit object` と、`--emit llvm` の出力を Clang でコンパイルした object。arm64 では起きない |
| 主な影響ファイル | `src/driver.rs`（IR の後処理の列）, `src/llvm_math.rs`（置き換える関数）, `tests/allocator.mjs`, `docs/architecture/05-llvm-wasm-and-abi.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
export def cells :: f64 -> f64 -> i64 = \width size -> Math.floor (width / size) as i64
```

- 呼び出す側（`start.c`。C ライブラリを使わない Linux のプログラム）:

```c
long tz_cells(double, double);
void _start(void) {
    __asm__ volatile("syscall" :: "a"(60L), "D"(tz_cells(7.5, 2.0)));
    __builtin_unreachable();
}
```

- 実際の結果: ビルドは終了コード 0 で終わりますが、リンクできません。`clang`・`llvm-nm`・`ld.lld` は LLVM 23.1.8 のものです。x86-64 の機械では実行していません。

```sh
tsuzuri build Main.tz --emit object --freestanding --allocator host --target x86_64-unknown-linux-gnu -o cells.o
llvm-nm -u cells.o
#                  U floor
clang --target=x86_64-unknown-linux-gnu -ffreestanding -c start.c -o start.o
ld.lld -static start.o cells.o -o prog
# ld.lld: error: undefined symbol: floor
```

- `-O0` と `-O3` で同じです。`--target aarch64-unknown-linux-gnu` では、未定義シンボルはありません。
- 同じ原因のほかの形（`x86_64-unknown-linux-gnu`、`-O3`）:

| 式 | 参照する libm の関数（`f64`） | `f32` |
| --- | --- | --- |
| `Math.floor x` と、修飾なしの `floor x`（`f64` だけ） | `floor` | `floorf` |
| `Math.ceil x` | `ceil` | `ceilf` |
| `Math.trunc x`・`Math.round x`・`Math.round_even x` | `trunc` | `truncf` |
| `Math.modf x` | `trunc` | `truncf` |

- `@cpu["sse4.2"]` を付けた関数でも `floor` を参照します。`--freestanding` は CPU ごとの版を作らないためです。
- `Math.sqrt`・`sin`・`exp`・`log`・`pow`・`fmod`・`floor_div`・`floor_mod` などは libm を参照しません。`Math.fma` が参照するのは、仕様の一覧にある `memcpy`・`memset` と、compiler-rt の `__ashlti3`・`__lshrti3` だけです。
- 期待する結果: libm の関数を参照しません。`docs/language/06-numerics-recursion-abi.md` の「ホスト提供の allocator」は、「生成コードが参照する外部の関数は、`tsuzuri_host_*`、プログラムが宣言した extern のホスト関数、freestanding な C 環境が提供する `memcpy`・`memmove`・`memset`・`memcmp`（中略）、コンパイラの組み込みランタイム（中略）だけです」と書いています。
- 原因（行番号は HEAD `53d32133` のもの）:
  1. `src/llvm_math.rs` は、`f32`・`f64` の丸めを `llvm.floor`・`llvm.ceil`・`llvm.trunc` にします（329〜335 行と、`Math.modf` の 139 行、`Math.round_even` の 347 行）。
  2. 丸めの命令 `roundsd`・`roundss` は SSE4.1 のもので、既定の x86-64 にはありません。このとき LLVM は、この intrinsic を libm の呼び出しに変えます。`--emit llvm` の出力を `clang --target=x86_64-unknown-linux-gnu -msse4.1` でコンパイルすると、参照は消えます。
  3. `--freestanding` の検査（`src/driver.rs` の 5078 行から）は、LLVM に渡す前の IR の文字列だけを調べるので、気付きません。
- `--freestanding` のない object も `floor` を参照しますが、C ライブラリを使う前提なので問題ありません。実行ファイルのリンクには `-lm` が付きます（`src/driver.rs` の 6443 行）。
- 既存のテストが見逃した理由: `tests/allocator.mjs` は、`--freestanding` の object の未定義シンボルを 236 行の一覧と比べますが、プログラムが丸めを使いません。
- 見つけ方: モデルを使わないので、付録はありません。

## 進め方

1. `--freestanding` で、ターゲットが x86-64 で、`--cpu native` でないとき、IR の `llvm.floor`・`llvm.ceil`・`llvm.trunc`（`f32` と `f64`）の呼び出しを、`define internal` の関数の呼び出しに置き換えます。使う関数の定義だけを足し、使わなくなった `declare` を消します。定義の中で使う `llvm.fabs` と `llvm.copysign` の `declare` は、IR にまだないときだけ足します。
   - `--cpu native` を除くのは、SSE4.1 のある機械では丸めが 1 命令になり、libm を参照しないためです。SSE4.1 のない機械の `--cpu native` では、参照が残ります【推定】。
   - 置き換える場所は、`src/driver.rs` の IR の後処理の列（4861 行の `deduplicate_generated_functions` の後）です。`--emit object` と `--emit llvm` の両方に効きます。関数の名前が変わるので、同じ場所の処理と同じく `runtime_symbols` を `None` に戻します。
   - 関数の規則は次のとおりです。`f64` では `L` が 2^52、`I` が `i64`、`f32` では `L` が 2^23、`I` が `i32` です。

```text
|x| < L でない（NaN と無限大を含む） → x
t = sitofp (fptosi x to I)
floor: r = t > x なら t - 1、それ以外は t
ceil:  r = t < x なら t + 1、それ以外は t
trunc: r = t
結果 = copysign(r, x)
```

   - `fptosi` は範囲の外で poison になるので、`|x| < L` の分岐の中に置きます。最後の `copysign` は、`-0.0` と、`Math.ceil (-0.5)` の `-0.0` のために必要です。
   - この規則を LLVM IR で書き、arm64 で C の `floor`・`ceil`・`trunc` とビット列を比べました。`f32` は NaN 以外の全 4,278,190,082 個、`f64` は乱数の約 2 億個と、±0・±無限大・2^52 の近くなどの 13 個で、違いはありませんでした。
   - `--emit llvm` の出力をこの関数で手で書き換えると、x86-64 の Linux（gnu）と Windows（MSVC・MinGW）の `-O0`・`-O3` で libm の参照が消え、Linux では上の `start.c` とリンクできました。
2. C ライブラリを使うビルドは変えません。libm の実装は CPU に合う命令を選べるので、置き換えると遅くなることがあります【推定】。
3. `tests/allocator.mjs` に、上の表の式を `f64` と `f32` で 1 つずつ使う export を足します。
   - ホストのビルドでは、未定義シンボルの検査に加えて、戻り値を `--freestanding` のないビルドと比べます。値は `0.0`・`-0.0`・`0.5`・`-0.5`・`2.5`・`-2.5`・`4503599627370495.5`・`1e300`・無限大・NaN です。
   - 開発機が arm64 でも分かるように、`--target x86_64-unknown-linux-gnu` の `--emit llvm` の出力に `@llvm.floor.`・`@llvm.ceil.`・`@llvm.trunc.` がないことも確かめます。
4. `docs/architecture/05-llvm-wasm-and-abi.md` の `--freestanding` の段落に、この置き換えを書きます。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

## 受け入れ条件

- [ ] 上の `cells.o` に未定義シンボルがなく、`ld.lld -static start.o cells.o -o prog` が終了コード 0 で終わる。
- [ ] 上の表のすべての式の object が、x86-64 の Linux（gnu・musl）と Windows（MSVC・MinGW）の `-O0`・`-O3` で、`floor`・`ceil`・`trunc` と、その `f32` の関数を参照しない。
- [ ] 「進め方」3 の値で、`--freestanding` の結果のビット列が、NaN を除いて、`--freestanding` のないビルドと同じになる（x86-64 の Linux で実行する）。
- [ ] `--freestanding` のないビルドと、arm64 の `--freestanding` の `--emit llvm` の出力が、修正の前後で変わらない。
- [ ] `node tests/allocator.mjs target/debug/tsuzuri` が通る。

## 対象外

- macOS の `--freestanding` の object が `memset_pattern16` と `bzero` を参照すること。GC17 で扱う。
- Windows の object が参照する `RaiseFailFastException` と `_fltused`。丸めとは関係がない。
