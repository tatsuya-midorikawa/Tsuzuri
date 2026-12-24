# GC12: `Gpu.reduce` は 3 要素以上でオペランドの順序を入れ替えるのに、`combine` に交換律が要ることがどの文書にもなく、`Parallel.reduce` と違う値が黙って返る

| 項目 | 内容 |
| --- | --- |
| ID | GC12 |
| 分類 | 不具合（仕様の抜け。`Gpu.reduce` の前提条件） |
| 優先度 | P3（結合律を満たすが交換律を満たさない `combine` でだけ起きる。書かれた約束には反しないが、`Array.fold`・`Parallel.reduce` と違う値が、診断もトラップもなく返る。和・最大・最小・XOR では起きない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW28](../_perfs/PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md) |
| 関連 | NC13・G67 |
| 親 | [PW28](../_perfs/PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルと実行の照合で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。`Gpu.reduce` の今の順序を変えず、`combine` に交換律が要ることを文書に書く |
| 影響 | `Gpu.reduce` と `Gpu.reduce_relaxed` の、3 要素以上のすべての長さ。CPU 参照と WebGPU・Vulkan は同じ値を返す |
| 主な影響ファイル | `docs/language/05-control-and-expressions.md`, `std/Gpu.tz`（`reduce` と `reduce_relaxed` のドキュメントコメント）, `tests/gpu_ops.mjs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）。`last` は結合律を満たし、0 が単位元なので、入力の順を保つ縮約は、どう括っても最後の 0 でない要素になります。

```text
def last :: i32 -> i32 -> i32
fn last a b = if b != 0 then b else a

def main :: unit -> i32 = \() ->
    let device = Result.get (Gpu.request Gpu.CpuReference)
    for n in [2i64, 3, 6, 300] do
        let xs = Array.init n (\i -> (i as i32) + 1)
        let fold = Array.fold (\a b -> last a b) 0 (ref xs)
        let parallel = Parallel.reduce 0 last (ref xs)
        let gpu = Gpu.reduce (ref device) 0 last (ref (Gpu.from_array (ref device) (ref xs)))
        do! IO.puts $"n={n} fold {fold} parallel {parallel} gpu {gpu}"
    0
```

- 実際の結果（`tsuzuri run` の既定・`-O0`・`-O3`・`--backend fast` で同じ）:

```text
n=2 fold 2 parallel 2 gpu 2
n=3 fold 3 parallel 3 gpu 2
n=6 fold 6 parallel 6 gpu 4
n=300 fold 300 parallel 300 gpu 288
```

同じ縮約を WebKit の WebGPU（wasm32）と SwiftShader の Vulkan（native）で実行しても、`gpu` の値は 2・2・4・288 です。

- 期待する結果と根拠: `Array.fold` と同じ値になるための条件が、文書にすべて書かれているはずです。`docs/language/05-control-and-expressions.md` の「GPU Kernel（実験的）」は、`Gpu.reduce` を「256 レーン完全二分木による決定論的縮約」とだけ書き、要素の順序にも交換律にも触れていません。`std/Gpu.tz` のドキュメントコメントと、`tsuzuri-docs` の `Gpu` のページも同じです。一方、同じ章の `Parallel` の表は、`reduce` を「結合律と単位元が成り立てば `fold` と同じ」と書いているので、同じ名前の `Gpu.reduce` も同じ条件だと読めます。

- 原因（行番号は HEAD `53d32133` のもの）: `std/Gpu.tz` の `reduce_pass_256`（123〜128 行）は、間隔 `stride` を 128 から 1 へ半分にしながら、`t < stride` の要素 `t` を要素 `t + stride` と結合します。要素 0 は、隣の要素 1 より先に、長さ未満で最大の 2 の累乗だけ離れた要素と結合します。6 要素では、式に現れる要素の番号は左から 0・4・2・1・5・3 です。WGSL（`src/gpu.rs` の `wgsl_reduce`、630〜635 行）と SPIR-V（`src/gpu/spirv.rs` の 1917〜1940 行）も同じ順なので、バックエンドの間では一致します。
- 今あるテストも、この順序を期待値にしています。`tests/gpu_ops.mjs` の 88 行は、`[10, 20, 30, 40, 50]` を `\_ elem -> elem` で縮約した結果を、最後の要素の 50 ではなく 40 としています。
- 見つけ方: 1 つのワークグループの縮約を、`combine` を計算しない式の木として Lean 4 で書き、長さ 0〜256 のすべてで CPU 参照とシェーダーの木が同じであることと、要素の並びが入力の順のままなのは長さ 2 までであることを確かめました。最小のモデル（長さ 0〜16）は [GC12-appendix-model.md](GC12-appendix-model.md) にあります。

## 進め方

1. `docs/language/05-control-and-expressions.md` の `Gpu.reduce` の説明の後に、次の内容を書き、`node scripts/gen-docs.mjs` を実行します。
   - `combine` が結合律と交換律を満たし、`identity` がその単位元のとき、結果は `Array.fold combine identity` と同じである。
   - 要素を結合する順序は、入力の順序ではない。交換律を満たさない `combine` では、結合律を満たしていても、`Array.fold` や `Parallel.reduce` と違う値になる。
   - 厳密な `Gpu.reduce` の値は、どの `combine` でも、CPU 参照と GPU のデバイスで同じである。
2. `std/Gpu.tz` の `reduce` と `reduce_relaxed` のドキュメントコメントに、「`combine` must be associative and commutative for the result to equal a sequential fold; the lanes are not combined in input order」に当たる文を足します。`tsuzuri-docs` の `Gpu` のページにある `Gpu.reduce` と `Gpu.reduce_relaxed` の行にも同じ条件を書きます。
3. `tests/gpu_ops.mjs` の `reduce` の検査に、`last` で `Array.init 300 (\i -> (i as i32) + 1)` を縮約した値が 288 になる行を足し、CPU 参照とデバイスの一致を固定します。88 行には、40 が入力の順序ではなく縮約の順序による値だと書くコメントを付けます。

## 決定事項

- **D1**（既定案）: 今の順序を変えず、交換律を前提条件として文書に書きます。実装も、`f32` の和を含む今の結果も変わりません。
  代わりの案は、間隔を 1 から 128 へ広げ、`t % (2 * stride) == 0` の要素を結合することです。段数とバリアの数は同じで、入力の順序が保たれ（付録の `kept`）、条件は `Parallel.reduce` と同じになります。ただし、結合律を満たさない関数の結果（`f32` の和のビット、`tests/gpu_ops.mjs` の 88 行の 40）が変わり、`std/Gpu.tz`・`src/gpu.rs`・`src/gpu/spirv.rs` を同時に変える必要があります。CPU 参照の内側のループが連続した要素を読まなくなるので、遅くなる可能性もあります【推定】。

## 受け入れ条件

- [ ] `docs/language/05-control-and-expressions.md`、`std/Gpu.tz` の `reduce` と `reduce_relaxed`、`tsuzuri-docs` の `Gpu` のページが、`Array.fold` と同じ値になる条件として結合律と交換律の両方を挙げている。
- [ ] `node scripts/gen-docs.mjs --check` が通る。
- [ ] `Main.tz` の `gpu` の値が、文書だけを変える D1 では今と同じ 2・2・4・288 である。
- [ ] `node tests/gpu_ops.mjs target/debug/tsuzuri` が、足した `last` の検査を含めて通る。

## 対象外

- `f32`・`f16` の和が、`Array.fold` とビットまで同じにならないこと。浮動小数点の加算は結合律を満たさないので、順序を保っても同じにはならない。
