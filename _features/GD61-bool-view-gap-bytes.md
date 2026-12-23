# GD61: `ref Tensor.View<bool>` を受け取る `export def` に、要素の間のバイトが 0・1 でない正しいビューを渡すと、入口でトラップする

| 項目 | 内容 |
| --- | --- |
| ID | GD61 |
| 分類 | 不具合（ホスト ABI。値の検査の範囲の誤り） |
| 優先度 | P2（構造体の配列の `bool` の列だけを指すビューが、要素ではないバイトの値によって、プロセスごと終了する。`bool` のビューだけに起きる） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | NC14・NC02 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Python から渡すストライド付きビュー 3,579 個の結果を参照実装と比べて見つけ、別の担当が最初から再現して確かめた。要素のないビューの形（B）は起票のときに見つけた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜3 の D1 の既定案の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。`bool` のビューで、要素でないバイトに 0・1 以外があるときだけ、入口で複製を作る。今受理されるビューはゼロコピーのままである |
| 影響 | `ref Tensor.View<bool>` を受け取るネイティブの `export def` を、C・C++ か `--emit bindings-py` のモジュールから呼ぶとき。すべての最適化レベル。WebAssembly はテンソルの ABI を `E1008` で断るので関係しない |
| 主な影響ファイル | `src/llvm_abi.rs`（`read_host_tensor_view`、`wrapper`）, `tests/python_tensor_interop.rs`, `tests/host_bindings.mjs`, `docs/language/06-numerics-recursion-abi.md`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

行番号は HEAD `53d32133` のものです。

### A. 要素の間のバイトが 0・1 でないと、トラップする

- 再現プログラム（`Main.tz` と、それを呼ぶ C のホスト `host.c`）:

```text
export def last_flag :: ref Tensor.View<bool> -> bool = \flags -> flags[1]
```

```c
#include "kernel.h"
int printf(const char *format, ...);
/* { flag, level } の 2 組のうち、flag だけを指すビュー。level の 80 は要素ではない */
int main(void) {
    uint8_t pairs[4] = { 0, 80, 1, 80 };
    int64_t shape[1] = { 2 }, strides[1] = { 2 };
    tsuzuri_tensor_view_bool view = { pairs, 4, 0, 1, shape, strides };
    printf("%d\n", tz_last_flag(&view));
    return 0;
}
```

- 実際の結果: 何も出力せずに SIGTRAP（終了コード 133）で終わります。`-O0` と `-O3` で同じです。`80` を `1` に変えると、`1` を出力します。

```text
$ tsuzuri build Main.tz --emit header -o kernel.h
$ tsuzuri build Main.tz --emit object -o kernel.o
$ clang host.c kernel.o -o host && ./host
$ echo $?
133
```

  `--trap-mode return` で作ると、`tsuzuri_try_last_flag` は状態 1、`kind` 3（`index out of bounds`）を返します。`--emit bindings-py` のモジュールに `memoryview(bytes([0, 80, 1, 80])).cast("?")[::2]`（`tolist()` は `[False, True]`）を渡したときも、Python のプロセスが同じ終了コードで終わります。

- 期待する結果と根拠: 2 つの要素は `false` と `true` なので、`1` を出力するはずです。
  - `docs/language/06-numerics-recursion-abi.md` の「生成バインディング」: 「`ref Tensor.View<T>` は NumPy `ndarray`・`memoryview`・DLPack 0.8／1.0 CPU テンソルの任意ストライド／転置／負ストライドをゼロコピー借用し」
  - `docs/architecture/03-frontend-and-types.md` の「テンソル C ABI・Python DLPack 相互運用（NC14）と Swift バインディング（M11）」は、入口の検査を「`NULL`・`rank in 0..=64`・アライメント・負の軸長・任意の正／負／ゼロストライドに対する最小／最大要素インデックス」と書いていて、要素の間のバイトを調べるとは書いていません。

- 原因: `src/llvm_abi.rs` の `read_host_tensor_view` は、`bool` のときだけ、`data` の先頭から `data_len` バイトを 1 つずつ読み、1 より大きければ `TrapKind::BoundsCheck` でトラップします（2452〜2473 行）。ストライドが 1 でないビューでは、この範囲に、要素ではないバイトが含まれます。

### B. 要素のないビューでは、同じ検査が抜けている

- `Tensor.data` は、ビューの後ろにある配列の全体を返します（`std/Tensor.tz` のドキュメントコメント: 「The whole backing slice, including elements outside the window.」）。次の関数に、`shape = { 0 }`、`strides = { 1 }`、`data_len = 4`、`data = { 0, 80, 1, 0 }` のビューと `i = 1` を C から渡すと、`-O0` では 10、`-O3` では 20 を返します。

```text
export def peek :: ref Tensor.View<bool> -> i64 -> i64 = \flags i ->
    let raw = Tensor.data flags
    let two = [10i64, 20]
    two[if raw[i] then 1 else 0]
```

- 期待する結果と根拠: 最適化レベルで結果が変わってはいけません。生成コードは、`[bool]` の要素を LLVM の `i1` として読み、メモリのバイトが 0 か 1 であることを前提にしています。80 を読んだ値は定まりません。
- 原因: 要素の数が 0 のときのブロック（2382〜2387 行）は、`bool` の検査を通らずに `ready_lbl` へ進みます。Python のバインディングは、要素のないビューに `data_len = 0` を渡すので、この形は C のホストだけで起きます。

- 見つけ方: ビューを乱数で作って呼び、結果を比べました。検査の範囲の誤りなので、モデルの付録はありません。

## 進め方

A の検査を「ビューが指す要素だけを調べる」に置き換えるだけでは、正しくなりません。`Tensor.data` で要素の間のバイトも読めるからです。生成した LLVM IR からこの検査を外し、A の `pairs` を `peek` に `i = 1` で渡すと、`-O0` は 10、`-O3` は 20 を返しました。そのため、`Tensor.View<bool>` の `data` に入れる配列は、すべてのバイトを 0 か 1 にします。

1. 次の補助関数を `src/llvm_abi.rs` に足します。`tensor_free_ir` と同じく、`Tensor.View<bool>` を受け取る export があるモジュールにだけ、IR を 1 回出力します。`@tz.alloc` と `@tz.free` を使うので、`src/llvm.rs` がヒープのランタイムを選ぶ前に出力します。

   `ptr @tz.tensor.bool_data(ptr data, i64 data_len, i64 offset, i64 rank, ptr shape, ptr strides)`

   | 手順 | 内容 |
   | --- | --- |
   | 1 | `data_len` バイトの OR を求め、1 以下なら `data` をそのまま返す。今と同じくゼロコピーになる |
   | 2 | `data_len` バイトの領域を `@tz.alloc` で確保し、0 で埋める。手順 3 では、この領域を「ビューの要素である」という印の表として使う |
   | 3 | 長さが 0 の軸がなければ、`offset` の位置に印を付け、軸ごとに印を広げる（下の説明） |
   | 4 | `data_len` バイトを 1 回走査して、印を値に置き換える。0・1 のバイトは、要素でなくてもそのまま写す。1 より大きいバイトは、印がなければ 0 を書き、印があれば領域を解放して `null` を返す |
   | 5 | 領域を返す |

   手順 3 は、長さ `n`、ストライド `s` の軸について、`known = 1` から始め、`known < n` の間、`step = min(known, n - known)` として、`s * step` バイトずらした印を今の印に重ね、`known` に `step` を足します。ずらす前の印だけを読むように、`s` が正なら後ろから、負なら前から走査します。`s = 0` の軸は飛ばします。

   要素を 1 つずつ調べる方法は採りません。要素の数は `data_len` で抑えられないからです。`shape = { 2^40 }`、`strides = { 0 }` のほかに、NumPy の `sliding_window_view` のように要素が重なるビューでも、要素の数は `data_len` の 2 乗に近づきます。印を広げる方法の時間は、`data_len` × Σlog2（軸の長さ）に比例します。`data_len` が 2,000,000 で、`shape = { 990001, 10000 }`、`strides = { 2, 2 }`（約 99 億要素）のビューは、0.04 秒で終わりました。乱数で作った 300 万個のビューでも、要素を 1 つずつ調べる参照実装と結果が一致しました。

2. `read_host_tensor_view` は、`bool` のとき、`ready_lbl` の後で、`data_len` が 0 より大きければこの関数を呼びます（要素のないビューの `data` は `NULL` でもよいので、`data_len` が 0 のときは呼びません）。`null` が返れば今と同じ `TrapKind::BoundsCheck` でトラップし、それ以外は返った領域を `data` に入れます。2452〜2473 行のループは消します。`offset`・`shape`・`strides`・`data_len` は変えません。
3. `wrapper` は、本体の呼び出しから戻った後、返った領域が元の `data` と違えば `@tz.free` で解放します（`@tz.free` は `null` を受け付けるので、`select` で選んで分岐なしで呼べます）。結果の `Tensor<T>` は所有する値で、入力の領域を指さないので、解放しても安全です。`--trap-mode return` で本体がトラップしたときは、呼び出しの間に確保した領域を境界がまとめて解放するので、複製も残りません。
4. `docs/language/06-numerics-recursion-abi.md` の公開 ABI の表の `ref Tensor.View<T>` の行の後に、`bool` のビューの規則（要素が 0・1 以外ならトラップ、要素でないバイトが 0・1 以外なら、そのバイトを 0 にした複製を、呼び出しの間だけ渡す）を書き、「生成バインディング」のゼロコピーの文に例外を足します。`docs/architecture/03-frontend-and-types.md` の NC14 の段落と、`tsuzuri-docs` の native-interop のページの `bindings-py` の説明も直します。
5. テストを足します。`tests/python_tensor_interop.rs` には、`bool` のビューがないモジュールの IR に補助関数がないことを書きます。`tests/host_bindings.mjs` の NC14 の部分には、受け入れ条件の値を C と Python から確かめる呼び出しを足します。

## 決定事項

- **D1**（既定案）: 要素でないバイトに 0・1 以外があるときだけ、入口で `data_len` バイトの複製を作る。C と Python のどちらから呼んでも、正しいビューはすべて動く。このときだけ、ゼロコピーではなくなる。
- 代案: 今の検査を残し、「`bool` のビューでは、`data` の `data_len` バイトがすべて 0 か 1 でなければならない」と仕様に書いて、Python のバインディングだけが、呼ぶ前に要素を詰めて複製する。入口は簡単なままだが、構造体の配列を持つ C のホストは、自分で複製しなければならない。この案でも、B の検査の抜けは直す。

## 受け入れ条件

- [ ] A の `host` が、`-O0` と `-O3` で `1` を出力して終了コード 0 で終わる。Python から同じ `memoryview` を渡した `last_flag` も `True` を返す。
- [ ] A の `pairs` のビューを渡した `peek` は、`i = 1` で 10、`i = 2` で 20 を、`-O0` と `-O3` の両方で返す。B のビューでも、同じ 2 つの値を返す。
- [ ] `pairs` を `{ 0, 80, 2, 80 }`（要素が 2）に変えると、今と同じく `kind` 3 でトラップする。`tests/host_bindings.mjs` の今の `bad_bool` と `FakeBool` の検査も通る。
- [ ] `shape = { 2^40 }`、`strides = { 0 }`、`data = { 1, 80, 0, 0 }`、`data_len = 4` のビューで、最初の要素を返す関数が 1 秒以内に `true` を返す。転置したビューと、負のストライドのビューでも、要素の間が 80 のときの結果が、間が 0 のときと同じになる。
- [ ] `data_len` が 2,000,000、`shape = { 990001, 10000 }`、`strides = { 2, 2 }` で、間のバイトが 80 のビューも、1 秒以内に正しい要素を返す。
- [ ] `--allocator counting` の共有ライブラリで、A の呼び出しの後の `live_bytes` が 0 になる。すべてのバイトが 0・1 のビューでは、呼び出しの前後で `allocations` が増えない。`--trap-mode return` で、複製を作った後に本体がトラップする呼び出しをくり返しても、プロセスのメモリが増え続けない。
- [ ] `bool` のビューを受け取らないモジュールの `--emit llvm` の出力が、修正の前後で 1 バイトも変わらない。
- [ ] `cargo nextest run --locked --test suite_numeric python_tensor_interop::` と `node tests/host_bindings.mjs target/debug/tsuzuri` が通る。

## 対象外

- 要素が 0・1 以外のときのトラップの種別。範囲の誤りと同じ `index out of bounds` になり、原因が分かりにくいが、NC14 のテストが今の動作を固定している。
- 入口の検査の時間が、要素の数ではなく `data_len` に比例すること。今と同じで、文書は時間を約束していない。
