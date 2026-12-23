# GC17: macOS の `--freestanding` の object が、仕様の一覧にない C の関数 `memset_pattern16` と `bzero` を参照する

| 項目 | 内容 |
| --- | --- |
| ID | GC17 |
| 分類 | 不具合（文書が約束した外部シンボルの一覧との違い） |
| 優先度 | P3（配列を定数で埋めるだけで起きるが、どちらも libSystem にあるので、失敗するのは libSystem なしでリンクする場合だけ。誤りはリンクのときに分かる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | F13・PR13 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（シンボルの一覧を列挙して見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。Apple のターゲットの `--freestanding` で `memset_pattern16` を生成しないようにし、`bzero` を仕様の一覧に足す。定数で埋めるループは遅くならない |
| 影響 | macOS（arm64）の `--freestanding` の `--emit object` と、`--emit llvm` の出力を Clang でコンパイルした object |
| 主な影響ファイル | `src/driver.rs`（`--freestanding` の IR）, `src/llvm_traps.rs`（`with_function_attribute`）, `tests/allocator.mjs`, `docs/language/06-numerics-recursion-abi.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現: 2 つのファイル（`Fill.tz` と `Zeros.tz`。別々のディレクトリに置く）を、別々にビルドします。

```text
export def filled :: i64 -> i64 = \n ->
    let xs = Array.init n (\_ -> 77)
    xs[n / 2]
```

```text
export def zeros :: i64 -> i64 = \n ->
    let xs: [i64] = Array.zero_create n
    xs[n / 2]
```

- 実際の結果: `tsuzuri build <ファイル> --emit object --freestanding --allocator host` の object を `nm -u` で調べました。`tsuzuri_host_*` は省きます。

| プログラム | `-O0` | `-O1`・`-O3`・`-Oz` |
| --- | --- | --- |
| `filled` | なし | `_memset_pattern16` |
| `zeros` | `_bzero` | `_bzero` |

仕様が挙げる関数だけを定義したホストと `-nostdlib` でリンクすると、どちらも失敗します（`Fill.tz` の object が `fs.o` の場合）。

```text
Undefined symbols for architecture arm64:
  "_memset_pattern16", referenced from:
      _tz_filled in fs.o
```

- 期待する結果: 一覧にない関数を参照しません。`docs/language/06-numerics-recursion-abi.md` の「ホスト提供の allocator」は、「生成コードが参照する外部の関数は、`tsuzuri_host_*`、プログラムが宣言した extern のホスト関数、freestanding な C 環境が提供する `memcpy`・`memmove`・`memset`・`memcmp`（中略）、コンパイラの組み込みランタイム（中略）だけです」と書いています。`tsuzuri-docs` の `compiler/options.md` にも同じ一覧があります。
- 原因: LLVM に、C ライブラリがないことを伝えていません。`--freestanding` の検査（`src/driver.rs` の 5078 行から。行番号は HEAD `53d32133` のもの）は、LLVM に渡す前の IR の文字列だけを調べます。macOS をターゲットにした LLVM は、定数で埋めるループを `memset_pattern16` に、`llvm.memset` の 0 埋めを `bzero` に置き換えます。
- ほかのターゲット: Linux（x86-64・arm64）では、この 2 つのプログラムが参照するのは `memset` までです。Windows（x86-64、MSVC）では、トラップのために `RaiseFailFastException` を参照します。これは `docs/architecture/02-build-cache-and-platform.md` に書いてありますが、仕様の同じ段落は「トラップは `llvm.trap` だけです」と書いています。
- Intel の Mac では実行していません。`--emit llvm` の出力を、LLVM 23.1.8 の Clang で x86-64 の macOS 用にコンパイルすると、`memset_pattern16` と、`bzero` の代わりに `__bzero`（シンボルは `___bzero`）を参照します。
- 既存のテストが見逃した理由: `tests/allocator.mjs` の 236 行の一覧は、仕様にない `bzero` を許しています。プログラムに、定数で埋める配列はありません。
- 見つけ方: モデルを使わないので、付録はありません。

## 決定事項

- **D1**（既定案）: `memset_pattern16` は生成しないようにし、`bzero` は Apple のターゲットで参照することがあると仕様に書く。`bzero` は、試した関数の属性では消えない。0 埋めを別の形で出すと、速い 0 埋めを失う。Linux の `bcmp` も、同じ理由で一覧にある。定数で埋めるループは、`memset_pattern16` を呼ばなくても遅くならない。4〜4,194,304 個の `i64` と、その 2 倍の個数の `i32` を埋める C のループを `-O3` で測ると、`memset_pattern16` を呼ばない形の命令数は、呼ぶ形の 0.65〜0.86 倍で、CPU 時間は 0.75〜1.0 倍だった（macOS arm64）。
- **D2**: 両方を仕様に書き、コードを変えない。`memset_pattern16` は Apple だけの拡張で、libSystem を使わないホストが実装する負担が増える。

## 進め方

1. ターゲットが Mach-O の `--freestanding` のとき、IR のすべての `define` に属性 `"no-builtin-memset_pattern16"` を付けます。`with_frame_pointers`（`src/llvm_traps.rs` の 446 行）と同じく `with_function_attribute` を使います。`--emit llvm` の出力にも付けます。
   - 出力した IR のすべての `define` にこの属性を付けて `clang -O3` でコンパイルすると、`memset_pattern16` への参照が消えるのを確かめた。
   - Clang の `-ffreestanding`・`-fno-builtin`・`-fno-builtin-memset_pattern16` は、入力が IR のときは効かなかった。
2. 仕様と `compiler/options.md` に、Apple のターゲットの `bzero`（x86-64 では `__bzero`）と、Windows のトラップの `RaiseFailFastException` を書きます。
3. `tests/allocator.mjs` の `--freestanding` のプログラムに `filled` と `zeros` を足し、`bzero`・`__bzero` は macOS のときだけ許すように変えます。

## 受け入れ条件

- [ ] macOS（arm64）の `-O0`・`-O1`・`-O3`・`-Oz` で、`filled` の object の未定義シンボルが `tsuzuri_host_*` だけになる。
- [ ] `zeros` の object の未定義シンボルが、`tsuzuri_host_*` と `bzero` だけになる。
- [ ] `--freestanding` のない object と、Linux の `--freestanding` の object が、修正の前後で変わらない。
- [ ] `node tests/allocator.mjs target/debug/tsuzuri` が通る。

## 対象外

- x86-64 の `--freestanding` で `Math.floor` などが libm の `floor` を参照すること。同じ文に反するが、原因と直し方が違うので、GC70 で扱う。
