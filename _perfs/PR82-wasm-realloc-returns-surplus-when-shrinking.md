# PR82: WebAssembly で `Vec.shrink` や `String.upper` の余ったメモリが返されず、残すデータが 2,000 バイトのプログラムでも 16 MiB の上限で中断する

| 項目 | 内容 |
| --- | --- |
| ID | PR82 |
| 分類 | 性能（WebAssembly のヒープ。`@tz.realloc` の縮小がメモリを返さない） |
| 優先度 | P2（値は正しいが、縮めて残した `Vec` が元の容量のメモリを、`String.upper` などが作る Latin-1 の文字列が 2 倍のメモリを使い続ける。native で動くプログラムが、WASM では上限に達して中断する） |
| 規模 | S |
| 依存 | PR78（返した余りが 528 バイトを超えると、今の解放は空きブロックの数に比例する走査をする。先にその走査をなくす） |
| 後続 | [PW14](PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | PR40・PM03・PM05・PM20 |
| 親 | [PW14](PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（ヒープの検証中に実行で見つけ、縮小しない原因をソースで確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64、Node.js 26。コンパイラへの修正は試していない。出力した LLVM IR を書き換えた結果は「進め方」1） |
| 承認 | 不要（ヒープの内部だけを変える。言語の意味も公開の API も変わらない） |
| 影響 | `--target wasm32` と `--target wasm64`。native は影響を受けない |
| 主な影響ファイル | `src/runtime/heap-wasm.ll`, `src/runtime/heap-wasm64.ll`, `tests/wasm_heap.mjs`, `docs/architecture/05-llvm-wasm-and-abi.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
/// `count` 個のメッセージ（10 バイト）を、`room` バイトのバッファで受け取り、`Vec.shrink` で縮めて残す
export def keep :: i64 -> i64 -> i64 = \count room ->
    let mut kept: Vec<Vec<ubyte>> = Vec.with_cap count
    for i in 0 ..< count do
        let mut message: Vec<ubyte> = Vec.with_cap room
        for k in 0 ..< 10 do Vec.push ((i + k) as ubyte) message
        Vec.push (Vec.shrink message) kept
    let mut total = 0
    for i in 0 ..< kept.length do total = total + Vec.cap (ref kept[i])
    total

/// `size` 文字の文字列を大文字にしたものを、`count` 個残す
export def upper :: i64 -> i64 -> i64 = \count size ->
    let line = String.repeat size "t"
    let mut texts: Vec<string> = Vec.with_cap count
    for _ in 0 ..< count do Vec.push (String.upper (ref line)) texts
    let mut total = 0
    for i in 0 ..< texts.length do total = total + texts[i].length
    total

/// 対照: 同じ文字列の複製を `count` 個残す
export def copies :: i64 -> i64 -> i64 = \count size ->
    let line = String.repeat size "t"
    let mut texts: Vec<string> = Vec.with_cap count
    for _ in 0 ..< count do Vec.push (strdup (ref line)) texts
    let mut total = 0
    for i in 0 ..< texts.length do total = total + texts[i].length
    total

test "keep" = Test.equal (keep 200 100000) 2000
test "upper" = Test.equal (upper 800 10000) 8000000
test "copies" = Test.equal (copies 800 10000) 8000000
```

- 実際の結果: `tsuzuri test Main.tz` は 3 つとも成功し、`tsuzuri test Main.tz --target wasm32` は `keep` と `upper` が `trapped or exited with code 1` で失敗します。線形メモリの大きさは、次のスクリプトで見られます。

```js
// node memory.mjs app.wasm: 新しいインスタンスで 1 回呼び、結果と線形メモリの大きさを出す
import { readFileSync } from "node:fs";
const module = new WebAssembly.Module(readFileSync(process.argv[2]));
for (const [name, ...args] of [["keep", 100n, 100000n], ["keep", 200n, 100000n], ["upper", 400n, 10000n], ["upper", 800n, 10000n], ["copies", 800n, 10000n]]) {
  const { exports } = new WebAssembly.Instance(module);
  const call = exports[`tz_${name}`];
  let result;
  try { result = call(...args); } catch (error) { result = error.message; }
  console.log(name, args.join(" "), "->", result, (exports.memory.buffer.byteLength / 1048576).toFixed(2), "MiB");
}
```

`tsuzuri build Main.tz --target wasm32 -o app.wasm` と `node memory.mjs app.wasm` の結果です。始めの大きさは 1.06 MiB です。wasm32 の `-O0` と、wasm64 の `-O3` でも同じ値になりました。

| 呼び出し | 残すデータ | 線形メモリ |
| --- | --- | --- |
| `keep 100 100000` | 1,000 バイト | 10.56 MiB |
| `keep 200 100000` | 2,000 バイト | 16 MiB の上限で中断（`unreachable`） |
| `upper 400 10000` | 4,000,000 バイト | 8.69 MiB |
| `upper 800 10000` | 8,000,000 バイト | 16 MiB の上限で中断（`unreachable`） |
| `copies 800 10000`（対照） | 8,000,000 バイト | 8.69 MiB |

- 期待する結果と根拠: 残すデータの大きさに近いメモリで終わるはずです。`std/Vec.tz:158` は `Vec.shrink` を「Shrinks the capacity to the length when the length is below 90% of the capacity.」と説明しています。`Vec.cap` は縮めた後の 10 を返しますが、ブロックの大きさは変わっていません。
- 原因（行番号は HEAD `53d32133` のもの）: `src/runtime/heap-wasm.ll` の `@tz.realloc` は、新しい大きさが今のブロックに収まると、余りの大きさを見ずに元のブロックを返します（1008〜1009 行の `%enough`）。`heap-wasm64.ll` の 1019〜1020 行も同じです。確保のときに使う `@tz.heap.take`（180 行）と、`@tz.realloc` が隣の空きブロックを吸収したとき（1048 行）は、32 バイト以上の余りを切り離して空きブロックにします。
- 同じ原因のほかの形: 縮小に `@tz.realloc` を使う処理すべてです。`Vec.set_cap` と `Vec.shrink` は `src/llvm_bulk.rs` の `VecSetCapacity` から、UTF-16 の作業領域を Latin-1 に縮める `@tz.string.from_units` は `src/runtime/string_compact.ll` の 817 行から呼びます。`docs/architecture/05-llvm-wasm-and-abi.md` の「WASM」には「容量が足りていればそのまま返し」とありますが、メモリが返らないことは利用者向けの文書にありません。
- 見つけ方: 同じプログラムの native と WASM の結果の違いから見つけました。`--allocator counting` は要求した大きさを数えるので、この余りは見えません。モデルの付録はありません。

## 進め方

1. `heap-wasm.ll` と `heap-wasm64.ll` の `@tz.realloc` で、`%enough` が真のとき、余り（`%capacity - %needed`）が 32 バイト以上なら切り離します。
   - 元のブロックのヘッダーに、`%needed` と今の PREV_FREE フラグ（`%flags` の 2）を書く。
   - 余りの先頭に、余りの大きさだけをヘッダーとして書き（前のブロックは使用中なので、フラグは 0）、`@tz.heap.release` に渡す。後ろの空きブロックとの結合と、ヒープの終端に触れたときの返却は、この関数がする。スレッド版（`heap-wasm-threads.ll`）は同じ `heap-wasm.ll` をロックの中で呼ぶので、変更は要らない。
   - 32 バイト未満の余りは、今と同じく残す。ポインターは変わらない。
   - 出力した LLVM IR の `@tz.realloc` だけをこのとおりに書き換え、同じ設定でリンクすると、上の表は順に 1.13、1.13、4.88、8.69、8.69 MiB になり、中断もなくなりました。書き換えない IR を同じ手順でリンクすると、元の表のとおりでした。
2. 64 バイト以下のスラブのブロックは変えません。スラブの 1 枠は最大 64 バイトなので、余りは小さいままです。
3. `Vec` の追加で容量を伸ばす処理は `%enough` が偽なので、手数は変わりません。`@tz.string.from_units` を使う文字列の処理には、余りを返す手数が増えます。10,000 文字の `String.upper` の時間を、修正の前後で手元で計測します。
4. `tests/wasm_heap.mjs` に、大きいブロックを縮めた後の余りを次の確保が使うことと、終端のブロックを縮めるとヒープの終端が下がることを確かめるケースを足します。287〜302 行の、縮めたときにポインターが変わらないことの検査は、そのまま残します。
5. `docs/architecture/05-llvm-wasm-and-abi.md` の `@tz.realloc` の説明に、余りを返す規則を書き、`node scripts/gen-docs.mjs` を実行します。

## 受け入れ条件

- [ ] `tsuzuri test Main.tz --target wasm32` が、3 つのテストとも成功する。
- [ ] `node memory.mjs app.wasm` の `keep 200 100000` が 2 MiB 以下、`upper 800 10000` が 9 MiB 以下で終わる（wasm32 と wasm64 の、`-O0` と `-O3`）。
- [ ] `node tests/wasm_heap.mjs both` が、進め方 4 のケースを含めて通る。
- [ ] `node tests/wasm_threads.mjs target/debug/tsuzuri` と `node tests/wasm_memory.mjs target/debug/tsuzuri` が通る。
- [ ] `Vec` に 1 要素ずつ 100 万回追加する処理の時間が、修正の前後で変わらない（手元で計測し、CI に時間の合否は置かない）。

## 対象外

- `Vec.to_array` が、`Vec` のバッファをそのまま配列にすること（仕様に書いてある動作）。
- 528 バイトを超えるブロックの解放の走査（PR78）と、大きい空きブロックを見送る規則（GC23）。
