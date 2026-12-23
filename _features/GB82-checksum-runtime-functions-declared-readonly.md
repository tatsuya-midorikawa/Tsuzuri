# GB82: CRC-32・CRC-32C・Adler-32 の C の関数が、最初の呼び出しでメモリに書くのに、LLVM IR で `readonly` と宣言されている

| 項目 | 内容 |
| --- | --- |
| ID | GB82 |
| 分類 | 不具合（LLVM への誤った約束。今は結果に影響しない） |
| 優先度 | P3（誤った結果になるプログラムは見つかっていない。LLVM の最適化が変わるか、ランタイムの状態を読む IR が増えたときに、誤りになりうる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | D21・PM22 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（宣言した属性と C のソースを照合して見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（言語の意味も文書の約束も変えない） |
| 影響 | `Checksum.crc32`・`crc32c`・`adler32` を使う native の実行ファイルと `--emit object` の出力（`src/runtime/cpu.c` の関数を呼ぶ経路）。WebAssembly と `--emit llvm` の出力は、この宣言を使わない |
| 主な影響ファイル | `src/runtime/generate_checksum.py`（`CHECKSUM_CPU`）, `src/runtime/checksum_cpu.ll`（生成されるファイル）, `tests/checksum.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 宣言（`src/runtime/checksum_cpu.ll` の 3〜5 行。行番号は HEAD `53d32133` のもの）:

```text
declare i32 @tsuzuri_cpu_crc32(i32, ptr, i64) nounwind readonly
declare i32 @tsuzuri_cpu_crc32c(i32, ptr, i64) nounwind readonly
declare i32 @tsuzuri_cpu_adler32(i32, ptr, i64) nounwind readonly
```

- 再現プログラム（`probe.c`）:

```c
#include "cpu.c"
int main(void) {
    const uint8_t data[4] = {1, 2, 3, 4};
    int before = atomic_load(&tz_cpu_forced_cache);
    uint32_t crc = tsuzuri_cpu_crc32(0, data, 4);
    int after = atomic_load(&tz_cpu_forced_cache);
    printf("tz_cpu_forced_cache before %d, after %d (crc %08x)\n", before, after, crc);
    return 0;
}
```

- 実際の結果: 最初の呼び出しが、ランタイムの変数を書き換えます。

```text
$ clang -O1 -I src/runtime probe.c -o probe && ./probe
tz_cpu_forced_cache before 0, after -2 (crc b63cfbcd)
```

- 期待する結果と根拠: LLVM の関数の `readonly` は `memory(read)` と同じで、関数がどのメモリにも書かないという約束です。書く関数に付けてはいけません。

- 原因: `tsuzuri_cpu_crc32`（`src/runtime/cpu.c` の 1514 行）は、最初に `tz_cpu_level` を呼びます。`tz_cpu_level` は、初回だけ CPU の機能と環境変数 `TSUZURI_CPU_FORCE` を読み、結果を変数に保存します（211 行と 213 行。`tsuzuri_cpu_features` の中の 136 行も）。CRC の 2 つは、`tz_checksum_hw_flags`（1309 行）も保存します。
- 今は誤りにならない理由: 保存する変数は `cpu.c` の中だけで使われ、コンパイラが出力する IR は読みません。同じ呼び出しを LLVM が 1 回にまとめても、結果はバイト列だけで決まるので同じです。
- 見つけ方: `src/runtime/` の `.ll` にある C の関数の宣言を、C のソースと照合しました。`readonly` を付けた C の関数は、この 3 つだけです。モデルは使っていないので、付録はありません。

## 進め方

1. `src/runtime/generate_checksum.py` の `CHECKSUM_CPU`（658〜660 行）の 3 つの宣言を、`nounwind memory(argmem: read, inaccessiblemem: readwrite)` に変え、`python3 src/runtime/generate_checksum.py` で `checksum_cpu.ll` を作り直します。引数の先は読むだけで、書くのは IR から見えないメモリだけだという、実際の動作と同じ約束です。同じ事情の `tsuzuri_tz_preempt_check`（`src/llvm_preempt.rs` の 53 行）も、この形で宣言しています。
2. `tests/checksum.rs` で、native の IR の 3 つの宣言（今は引数の型までを確かめている）を、属性まで含めて確かめます。

この変更で、同じ引数の呼び出しが続くときに 1 回にまとめる最適化がなくなります（上の宣言と `opt -O3` で、2 回の呼び出しが、今は 1 回に、変えた後は 2 回になることを確かめました）。同じバイト列の検査和を続けて計算するプログラムだけの差なので、正しい宣言を優先します。

## 受け入れ条件

- [ ] `src/runtime/checksum_cpu.ll` の 3 つの宣言が `nounwind memory(argmem: read, inaccessiblemem: readwrite)` で、`readonly` は `ptr readonly %data` の引数だけに残る。
- [ ] `python3 src/runtime/generate_checksum.py <空のディレクトリ>` の出力が、コミットしたファイルと 1 バイトも違わない（`tests/cpu_kernels.mjs` も確かめる）。
- [ ] 次のプログラムが、`-O0` と `-O3` で今と同じ `907060870`、`true`、`2591144780`、`103547413` を表示する。

```text
def main :: unit -> i32 = \() ->
    let data = [104uy, 101uy, 108uy, 108uy, 111uy]
    let first = Checksum.crc32 (ref data)
    do! IO.puts first
    do! IO.puts (first == Checksum.crc32 (ref data))
    do! IO.puts (Checksum.crc32c (ref data))
    do! IO.puts (Checksum.adler32 (ref data))
    0
```

- [ ] `cargo nextest run --locked --test suite_stdlib checksum::` が通る。

## 対象外

- `cpu.c` の変数の保存のしかた。初回だけ書く今の動作は正しい。
