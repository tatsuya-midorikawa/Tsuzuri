# PR78: WebAssembly のヒープで、64 バイト以下の一時配列の確保と、512 バイトを超えるブロックの解放に、空きブロックの数に比例する時間がかかる

| 項目 | 内容 |
| --- | --- |
| ID | PR78 |
| 分類 | 性能（WebAssembly のヒープ。定数時間のはずの確保と解放の線形走査） |
| 優先度 | P2（値は正しい。空きブロックが 4,000 個あると、16 バイトの配列を 1 個作って捨てる時間が約 50 ns から約 54 µs になる。20,000 個のブロックの解放は、512 バイトなら 1.0 ms、513 バイトなら 1.3 秒かかる） |
| 規模 | M |
| 依存 | GC23（「進め方」1 は同じ探索を変える。「進め方」1 と 4 は、そこで変えた規則とテストを前提にする） |
| 後続 | [PW14](PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | PM05・PM20・PR06 |
| 親 | [PW14](PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（ヒープのソースから、リストを走査する回数を数えて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64、Node.js 26.15.1。「進め方」1〜4 の修正は、ソースの複製に当て、ヒープ・スレッド・allocator のテストと `vec` で確かめた。`matrix` とリポジトリのテスト全体は実行していない） |
| 承認 | 不要（ヒープの中のデータ構造だけを変える。言語の意味も公開の API も変わらない） |
| 影響 | `--target wasm32` と `--target wasm64` の既定の allocator（`--wasm-feature threads` も同じテキストを使う）。native は影響を受けない |
| 主な影響ファイル | `src/runtime/heap-wasm.ll`, `src/runtime/heap-wasm64.ll`, `src/runtime/heap-wasm-threads.ll`（`tsuzuri_thread_heap_live_bytes`）, `tests/wasm_heap.mjs`, `tests/features.mjs`（`wasmReallocationChecks`）, `docs/architecture/05-llvm-wasm-and-abi.md`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
record Page { key: [ubyte], body: [ubyte] }

def bytes :: i64 -> [ubyte] = \size -> Array.create size 1
def pages :: i64 -> i64 -> [Page] = \count size -> Array.init count (\_ -> Page { key: bytes 100, body: bytes size })

/// A: 隣り合わない空きブロックを `count` 個作ってから、`size` バイトの配列を作って捨てることを `n` 回くり返す
export def temporaries :: i64 -> i64 -> i64 -> i64 = \count size n ->
    let mut all = pages count 600
    for i in 1 ..= count do all[count - i].body = []
    let mut total = all.length
    for i in 0 ..< n do
        let one = bytes size
        total = total + one[i % size] as i64
    total

/// B: `count` 個の本文（`size` バイト）を、作った順に解放する
export def release :: i64 -> i64 -> i64 = \count size ->
    let mut all = pages count size
    for i in 0 ..< count do all[i].body = []
    all.length
```

```js
// node time.mjs: 新しいインスタンスで 1 回呼ぶ CPU 時間（ミリ秒）。5 回の最小値
import { readFileSync } from "node:fs";
const module = new WebAssembly.Module(readFileSync("app.wasm"));
const time = (call) => Math.min(...Array.from({ length: 5 }, () => {
  const exports = new WebAssembly.Instance(module).exports, start = process.threadCpuUsage().user;
  call(exports);
  return (process.threadCpuUsage().user - start) / 1000;
}));
const a = (count, size, n) => time((e) => e.tz_temporaries(count, size, n));
for (const size of [16n, 65n]) for (const count of [1n, 1000n, 2000n, 4000n])
  console.log("A", size, count, (a(count, size, 5000n) - a(count, size, 0n)) * 200, "ns");
for (const size of [512n, 513n]) for (const count of [5000n, 10000n, 20000n])
  console.log("B", size, count, time((e) => e.tz_release(count, size)), "ms");
```

### A. 64 バイト以下の配列を作って捨てるたびに、空きブロックのリストを 2 回走査する

- 実際の結果（`tsuzuri build Main.tz --target wasm32 -o app.wasm`、既定の `-O3`。`tz_temporaries` の 1 回あたり）:

| 空きブロックの数 | 1 | 1,000 | 2,000 | 4,000 |
| --- | --- | --- | --- | --- |
| 16 バイト | 50 ns | 3,541 ns | 8,369 ns | 53,683 ns |
| 65 バイト | 8 ns | 8 ns | 8 ns | 7 ns |

- 期待する結果と根拠: `docs/language/05-control-and-expressions.md` の「標準コレクションの計算量」は「計算量は 1 回の呼び出しの最悪の時間で」と書き、`Array.singleton` を $O(1)$ としています。PM05 の目標 G1 は「WASM の小さな確保・解放を、空きブロックの数によらない一定の手数にする。」です。PM20 の前のヒープのテキストを同じプログラムにリンクすると、16 バイトも 6〜10 ns で、数によりません。
- 原因（行番号は HEAD `53d32133` の `src/runtime/heap-wasm.ll` のもの）: 0〜64 バイトのブロックは、PM20 の 4 KiB のページから取ります。ページの最後のブロックを解放すると、`@tz.free`（898〜900 行）がすぐに `@tz.slab.release_empty` を呼び、ページをヒープに返します。次の確保は `@tz.slab.alloc_page`（742〜743 行の呼び出し）でページを作り直します。
  - ページを作るとき: ページを切り出せる空きブロックを、リスト `@tz.heap.free` の先頭から探します（523〜540 行）。
  - ページを返すとき: `@tz.heap.release` が呼ぶ `@tz.heap.insert` が、番地の順の挿入位置を先頭から探します（87〜101 行）。
  - 上のプログラムで数えると、空きブロックが 4,000 個のとき、1 回につき 3,999 個と 3,999 個をたどります。
- 同じ原因のほかの形: 同じ大きさの生きているブロックがページをちょうど満たすとき（16・32・48・64 バイトなら、252・126・84・63 個の倍数）も、次の 1 個を作って捨てるたびにページを作り直します。逆に、ページに空きがあるときと、番地の低い所にページが入る大きい空きブロックがあるときは、走査が短いので目立ちません。

### B. 512 バイトを超える N 個のブロックの解放に、N の 2 乗に比例する時間がかかる

- 実際の結果（同じビルド。`tz_release`）:

| ブロックの数 | 5,000 | 10,000 | 20,000 |
| --- | --- | --- | --- |
| 512 バイト | 0.2 ms | 0.4 ms | 1.0 ms |
| 513 バイト | 72.2 ms | 336.5 ms | 1,375.8 ms |
| 513 バイトで、たどった空きブロックの数 | 12,492,501 | 49,985,001 | 199,970,001 |

- 期待する結果と根拠: `docs/architecture/05-llvm-wasm-and-abi.md` の「WASM」は「解放は前後の空きブロックを定数時間で結合します。」と書いています。「標準コレクションの計算量」は `Vec.clear_mut` を $O(n)$ としています。しかし、間に生きているブロックがある 20,000 個の配列を持つ `Vec` を `Vec.clear_mut` で空にすると、配列が 512 バイトなら約 1 ms、513 バイトなら約 1,500 ms かかります。
- 原因: A と同じ `@tz.heap.insert` の走査です（87〜101 行）。容量が 528 バイト（16 バイトのヘッダーを含む）を超える空きブロックは、番地の順の 1 本のリスト `@tz.heap.free` に入ります。コレクションの要素は添字の昇順、つまり多くは番地の昇順に解放されるので、挿入位置は毎回リストの末尾です。間に生きているブロックがあって、空きブロックが 1 つにまとまらないときに起きます。

- 見つけ方: ヒープの 3 か所のリスト走査に数える命令を足し、空きブロックの数と確保の大きさを変えて数えました。B は PM20 の前からあります。モデルの付録はありません。

## 進め方

1. A と B の走査をなくします。528 バイトを超える空きブロックのリストを、容量で 8 本（`@tz.heap.large`）と、空でないリストのビットマスク（`@tz.heap.largemask`）に分けます。
   - **64 KiB より小さい空きブロック**は、容量の 2 のべき乗ごとの 7 本に入れます。リストの先頭に入れるので、入れる時間は空きブロックの数によりません。
   - **64 KiB 以上の空きブロック**は 1 本にまとめ、今と同じ番地の順を保ちます。ヒープの大きさが 16 MiB なら 256 個より多くならないので、走査は短く終わります。
   - `@tz.heap.unlink` は、先頭が変わるときに表とマスクを直します。`@tz.heap.carve` は、ブロックを外してから残りを入れ直します（`@tz.heap.unlink` と `@tz.heap.take`）。
   - `@tz.heap.alloc_slow` は要求の区分のリストから、`@tz.slab.alloc_page` は 4,096 バイトの区分のリストから、大きいほうへ探します。GC23 の規則で見送るのは、64 KiB より大きい空きブロックだけなので、最後の 1 本の中だけで働きます。`@tz.heap.free` が 0 かどうかの判定は、マスクが 0 かどうかに変えます。
   - 64 KiB 以上も先頭に入れる案は採りません。番地の順でなくなり、大きい一時配列が別の大きさの空きブロックを使うので、今動いているプログラムが中断します。例えば「（3,470,000 バイト、残す 100 バイト）、（3,480,000 バイト、残す 100 バイト）、（3,490,000 バイト、残す 100 バイト）を確保し、大きい 3 個を解放する」のくり返しは、HEAD では 300 回まで 10.19 MiB で動き、この案では 3 回目で中断します。
2. A のページの作り直しをなくします。空になったページを、4 つのサイズ区分ごとに 1 枚だけ残します。
   - 区分ごとに空のページを覚える `@tz.slab.spare`（4 個）を足します。`@tz.free` の `slab_empty` は、その区分に空のページが残っていなければ、ページを `@tz.slab.partial` のリストに置いたままにします。既に残っていれば、今までどおり `@tz.slab.release_empty` を呼びます。
   - `@tz.heap.flush` は、残した空のページも返します。flush するかどうかの判定は、今は `@tz.heap.fastmask` だけを見ています（`@tz.heap.alloc_slow` の 456 行、`@tz.slab.alloc_page` の 561 行、`@tz.realloc` の 1038 行）。3 か所とも、残した空のページも見るようにします。見ないと、上限の近くで、結合すれば足りる要求を断ります。
3. `heap-wasm64.ll` にも同じ変更をします。`tsuzuri_thread_heap_live_bytes` は、`@tz.heap.flush` を呼んでから、ヒープを始まりから終端までたどり、空きでないブロックの容量を足す方法に変えます。リストの種類を数えなくて済み、残した空のページも引けます。全部解放した後の値は 0 のままになります。
4. テストを直します。番地の順や、すぐに返ることを決めている所です。
   - `tests/wasm_heap.mjs`: `inspectHeap`（168〜169 行と 188〜192 行）、`reuseCases` の 234〜244 行（最後に解放したものを先に使う）、`trimCases` の 385〜396 行（flush の後に返る）、`holeCases` の 866〜872 行（同じ大きさの区分の、最後に解放したものを使う）。
   - `tests/features.mjs` の `wasmReallocationChecks`（6329 行）: 残した空のページを次の 48 バイトが使うので、期待する番地は `allocated` ではなく `slabGrown` になります。
   - A と B の回帰テストとして、空きブロックを 1 個と 4,000 個作った後の同じ回数の確保と解放について、たどった空きブロックの数を比べるケースを足します。リストをたどる所に数える命令を足したヒープを `buildHeap` で作ると、時間を測らずに判定できます。
5. `docs/architecture/05-llvm-wasm-and-abi.md` の「WASM」（131 行の「1 本のアドレス順のリスト」）と、`docs/architecture/04-ownership-and-lowering.md` の PM20 の節（602 行の「アドレス順の大ブロックフリーリスト」と「即座に `@tz.heap.release` へ返却・隣接結合され」）を直し、`node scripts/gen-docs.mjs` を実行します。

複製で試した結果です（測り方は「現状」と同じ。A は 16 バイト、B は 513 バイト）。

| 修正 | A: 1 個 | A: 4,000 個 | B: 5,000 個 | B: 20,000 個 |
| --- | --- | --- | --- | --- |
| なし | 50 ns | 53,683 ns | 70.3 ms | 1,613.7 ms |
| 1 だけ（GC23 の修正を含む） | 59 ns | 61 ns | 0.2 ms | 1.3 ms |
| 2 だけ | 15 ns | 45 ns | 71.4 ms | 1,469.0 ms |
| 1 と 2（GC23 の修正を含む） | 15 ns | 11 ns | 0.2 ms | 1.2 ms |

`tests/wasm_heap.mjs` の `boundedLiveCases` の 12 通りの線形メモリは、1 と 2 で 3.69〜7.81 MiB（HEAD は 4.25〜9.69 MiB）です。最大は小さくなりますが、12 通りのうち 5 通りは HEAD より大きくなります。GC23 を直さずに 1 と 2 を入れると、7 通りが HEAD より大きくなりました（5.06〜8.69 MiB）。

## 受け入れ条件

- [ ] A: `tz_temporaries` の 16 バイトと 64 バイトの 1 回あたりの時間が、空きブロック 1 個でも 4,000 個でも、65 バイトのときの 5 倍以下である。
- [ ] B: `tz_release` の 20,000 個の時間が、513 バイトで、512 バイトのときの 5 倍以下である。
- [ ] `node tests/wasm_heap.mjs both` が、進め方 4 のケースを含めて通る。全部のブロックを解放して flush した後、ヒープの終端は始まりに戻る。
- [ ] `node tests/wasm_threads.mjs target/debug/tsuzuri` と `node tests/wasm_memory.mjs target/debug/tsuzuri` が通る（全部解放した後の `tsuzuri_thread_heap_live_bytes` は 0 のまま）。
- [ ] `node tests/features.mjs target/debug/tsuzuri heap_churn matrix vec` が通り、`tests/wasm_heap.mjs` の `boundedLiveCases` の 12 通りの線形メモリの最大が、HEAD の 9.69 MiB を超えない。
- [ ] 今動いているプログラムが動く: 進め方 1 の 3,470,000・3,480,000・3,490,000 バイトのくり返しを `tests/wasm_heap.mjs` に足し、300 回まで確保に失敗しない。

## 対象外

- 528 バイトを超える要求が、同じ区分の小さすぎる空きブロックをたどる時間。
- `--wasm-max-memory` で上限を大きくしたときの、64 KiB 以上の空きブロックの走査。
- native の allocator。
