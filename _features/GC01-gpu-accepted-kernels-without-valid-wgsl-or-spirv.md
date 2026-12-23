# GC01: 受理された GPU カーネルに有効な WGSL か SPIR-V がなく、WebGPU か Vulkan のデバイスで呼ぶとトラップする（`()` の比較、8,192 バイトを超える変数、別の整数型のシフト量）

| 項目 | 内容 |
| --- | --- |
| ID | GC01 |
| 分類 | 不具合（誤ったトラップ。カーネルの出力の抜け） |
| 優先度 | P2（C: シフト量を `i32` で受け取る普通の補助関数を使うカーネルが、CPU 参照では動き、Vulkan では必ずトラップする。A と B だけなら P3。A は人が書かない形、B は生成された大きなカーネルでだけ起きる。誤った値は返さない） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | F09・NC13・D23 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルと実行の照合で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。`var` の合計が 8,192 バイトを超える緩いカーネルを `E1017` にする。ほかのカーネルの WGSL と SPIR-V は変わらない |
| 影響 | A: WebGPU と Vulkan。B: WebGPU。C: Vulkan と `--emit spirv`・`--emit spirv-relaxed`。どれも最適化レベルによらない。CPU 参照は正しい |
| 主な影響ファイル | `src/gpu.rs`（`Wgsl::expression`、`Wgsl::bind_local`、`emit_wgsl`、`emit_wgsl_functions`）, `src/gpu/spirv.rs`（`Emitter::expression`、`Emitter::binary`）, `tests/gpu.rs`, `tests/gpu_spirv.rs`, `docs/language/05-control-and-expressions.md` |
| 再現 | 「現状」を参照 |

## 現状

行番号は HEAD `53d32133` のものです。WebGPU の結果は、`--target wasm32 --wasm-feature webgpu` でビルドし、`src/runtime/webgpu.mjs` の `createGpuImports` をホストにして、WebKit の WebGPU で呼んだものです。Vulkan の結果は、`TSUZURI_VULKAN_LIBRARY` に SwiftShader を指定した native の実行です。wgpu-native と Tint では確かめていません。

### A. `()` の比較と代入

- 再現プログラム（`Main.tz`）:

```text
export def kernel :: i32 -> i32
fn kernel x = if () == () then x else 0
```

- 実際の結果: `tsuzuri build Main.tz --emit wgsl -o kernel.wgsl` は成功し、6 行目に無効な `let value_0: bool = ( == );` を出します。`--emit spirv` は `E1018`（`a GPU kernel expression has no value`）です。同じ関数を `Gpu.map` に渡すと、`x = 7` で CPU 参照は 7 を返し、WebGPU は `6:23: Expected one of '(', a literal, or an identifier` を出してトラップします。
  `let mut mark = ()` の後の `mark = ()` も同じで、WGSL に `local_1 = ;` を出し、SPIR-V は `E1018` です。
- 期待する結果と根拠: 7 です。`docs/language/05-control-and-expressions.md` の「WebGPU デバイスでの実行」の規則 1 は、「厳密な呼び出しは、lane が `i32`・`i32u` で、コールバックが厳格な WGSL に出せるときだけ GPU で動き、CPU 参照とビット単位で一致します。」と書いています。
- 原因: `src/gpu.rs` の `Wgsl::expression` は、`()` の式の値として空の文字列を返します（970 行と 1206〜1208 行）。`Binary` の最後のアーム（1074 行）と `Assign`（1144 行）は、空の文字列をそのまま式に入れます。`src/gpu/spirv.rs` では、`binary`（1208〜1209 行）と `Assign` のアームが `value` で値を求め、値がないので `E1018` を返します。

### B. 1 つの関数の変数が 8,192 バイトを超える

- 再現プログラム: 次のスクリプトを `node gen.mjs 2049 > Main.tz` で実行して作ります。`(if x > 0 then 1 else x)`、`(if x > 1 then 2 else x)`、… の 2,049 項の和で、深い入れ子はありません。

```js
let t = Array.from({ length: Number(process.argv[2]) }, (_, i) => `(if x > ${i} then ${i + 1} else x)`);
while (t.length > 1) t = t.flatMap((v, i) => (i % 2 ? [] : i + 1 < t.length ? [`(${v} + ${t[i + 1]})`] : [v]));
console.log(`def kernel :: i32 -> i32
fn kernel x = ${t[0]}

def on :: own Gpu.Backend -> i32 -> i32
fn on backend x =
    let device = Result.get (Gpu.request backend)
    let out = Gpu.to_array (Gpu.map_relaxed (ref device) kernel (Gpu.from_array (ref device) (ref [x])))
    out[0]

export def cpu :: i32 -> i32 = \\x -> on Gpu.CpuReference x
export def webgpu :: i32 -> i32 = \\x -> on Gpu.WebGpu x`);
```

- 実際の結果: どちらも `tsuzuri check` は成功します。

| 項の数 | `cpu 5000` | `webgpu 5000` |
| --- | --- | --- |
| 2,048 | 2098176 | 2098176 |
| 2,049 | 2100225 | `The combined byte size of all variables in this function exceeds 8192 bytes` を出してトラップ |

- 期待する結果と根拠: コンパイル時のエラーか、正しい値です。「緩い f32・f16 カーネル（relaxed）」の規則 6 は「緩いカーネルはトラップしません。」と書いています。「GPU Kernel（実験的）」が挙げる上限（深度 128、関数呼び出し 1024、式 65536、文の入れ子 127 段）に、変数のサイズはありません。
- 原因: `src/gpu.rs` は、値を持つ `if` ごと（1156 行）、`&&`・`||` ごと（998 行）、`let mut` ごと（941 行）、`mut` の引数ごと（`emit_wgsl` と `emit_wgsl_functions` の `var local_N`）に、関数スコープの `var` を 1 つ出します。WGSL は 1 つの関数の `var` の合計を 8,192 バイトまでに制限しますが、コンパイラは文の入れ子（`MAX_STATEMENT_DEPTH`）しか数えません。
  WebKit で測ると、`i32` は 4 バイト、`f16` は 2 バイト、`bool` は 1 バイトとして数えられます（`i32` 2,047 個と `bool` 4 個は受理、`bool` 5 個は拒否。`bool` だけなら 8,192 個まで受理）。関数ごとに別々に数えられます。

### C. 左辺と違う整数型のシフト量

- 再現プログラム（`Main.tz`）:

```text
def rotl :: i32u -> i32 -> i32u
fn rotl x count = (x <<< count) ||| (x >>> (32 - count))

def rotate :: i32u -> i32u
fn rotate x = rotl x 13

def on :: own Gpu.Backend -> string
fn on backend =
    match Gpu.request backend with
    | Result.Error Gpu.Unavailable -> "Unavailable"
    | Result.Ok device ->
        let input = Gpu.from_array (ref device) [1i32u, 0x80000001i32u]
        $"{Gpu.to_array (Gpu.map (ref device) rotate input)}"

def main :: unit -> i32 = \() ->
    do! IO.puts $"cpu {on Gpu.CpuReference}"
    do! IO.puts $"vulkan {on Gpu.Vulkan}"
    0
```

- 実際の結果（`-O0` と `-O3` で同じ。終了コードは 133）:

```text
cpu [8192, 12288]
tsuzuri: Vulkan: the kernel has no SPIR-V module for Vulkan
```

`export def` 1 つの関数にすると、`x <<< 3i32u`（`x` は `i32`）と `x >>> 3i32`（`x` は `i64`）の `--emit spirv` は、`E1018`（`a GPU shift count must have the type of the value`）です。`x <<< 3i32u` の `--emit wgsl` は正しい WGSL を出します。`i64` は WGSL にないので、`i32` のシフト量を使う `i64` のカーネルは、どの GPU でも動きません。

- 期待する結果と根拠: 2 行目は `vulkan [8192, 12288]` になるはずです。`docs/language/05-control-and-expressions.md` は、`<<<`・`>>>` は「左辺と同一型に加え任意のスカラー整数型の右辺を受理し」と書いています。「Vulkan デバイスでの実行」の規則 1 は、出せない演算として整数の `/`・`%`・`**` と `f32` の `/` だけを挙げ、シフトを挙げていません。
- 原因: `src/gpu/spirv.rs` の `Emitter::binary`（1277〜1284 行）が、`rhs.kind != kind` のシフトを `E1018` で拒否します。厳密な呼び出しのカーネルは `src/gpu_devices.rs` の `blob`（415〜424 行）が `.ok()` で受けるので、エラーは表示されず、カーネルのない呼び出しになります。D23 が別の整数型のシフト量を許したとき、WGSL の出力は対応しましたが、SPIR-V の出力は変わりませんでした。

- 見つけ方（A〜C）: 出力した WGSL を WebKit の WebGPU で、SPIR-V を検査器と SwiftShader で実行し、CPU 参照の値と比べました。どれも出力の抜けを実行で見つけたもので、モデルは反例に関わらないので、付録はありません。

## 進め方

1. **A**: 両方の出力で、`left.ty == Type::Unit` の `==`・`!=` は、左右を順に評価して中の代入を出した後、結果を定数（`==` は `true`、`!=` は `false`）にします。`()` は値が 1 つしかないためです。`()` の `<` などは `E1005` なので、ここには届きません。`()` のローカルへの `Assign` は、右辺を評価するだけで、代入の文を出しません。SPIR-V では、`()` の側を `value` ではなく `expression` で評価します。`()` のローカルは `bind_local` が `locals` に登録しないので、`Assign` は変数を探す前に終わらせます。
2. **B**: `Wgsl` に、その関数の `var` の合計バイト数を持たせます。`var` を出す 5 か所を 1 つの関数にまとめ、型ごとのサイズ（`i32`・`u32`・`f32` は 4、`f16` は 2、`bool` は 1）を足し、8,192 を超えたら `GpuKernelLimit`（`E1017`）を返します。個数では数えません。`emit_wgsl` と `emit_wgsl_functions` は関数ごとに `Wgsl` を作り直すので、合計は関数ごとに 0 から始まります。厳密な呼び出しは、127 段の制限と同じく WGSL のカーネルを持たなくなります。
3. **C**: `Emitter::binary` のシフトで、`rhs.kind != kind` の検査を消します。マスクの定数 `kind.width() - 1` と `BITWISE_AND` の結果の型を、シフト量の型（`rhs.kind`）にし、その値を `OpShift*` に渡します。マスクの幅は左辺のもの（32 か 64）のままにします。`OpShift*` は、ベースと違う幅と符号のシフト量を許します【推定】。`spirv-val` で確かめます。
4. `docs/language/05-control-and-expressions.md` の、127 段の制限を書いた段落と「WebGPU デバイスでの実行」の規則 1 に、8,192 バイトの制限を足し、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs` の `Gpu` のページで `E1017` を説明する文にも足します。
5. 回帰テストを足します。
   - `tests/gpu.rs`: A の 2 つのカーネルの WGSL に `( == )` と `= ;` がないこと。`if` 2,048 個は受理、2,049 個は `E1017`。`if` 2,047 個に `&&` 4 個は受理、5 個は `E1017`。2,049 個を 2 つの関数に分けると受理。
   - `tests/gpu_spirv.rs` の `cases`: A の 2 つと、`i32 <<< i32u`、`i32u >>> i32`、`i64 >>> i32`、`i32 <<< i64`。シフト量には、負の数と幅以上の数も入れる。

## 決定事項

- **D1**（既定案）: B は、`E1017` で知らせる。文の入れ子の 127 段と同じ扱いで、緩いカーネルは、CPU 参照や Vulkan だけで使うプログラムでもコンパイル時に `E1017` になる。代わりの案は、`if` の値を `let` に移した後の `var` を使い回して個数を減らすことだが、受理された大きなカーネルが別の上限に当たるまでの余地が増えるだけで、`let mut` の数には効かず、出力の WGSL もすべて変わるので採らない。

## 受け入れ条件

- [ ] A: `()` の `==` のカーネルを `Gpu.map` に渡すと、WebGPU と Vulkan のデバイスで `x = 7` に 7 を返す。`let mut mark = ()` と `mark = ()` の後の `x + 1` は 8 を返す。どちらも `--emit wgsl` と `--emit spirv` が成功する。
- [ ] A: `let mut y = x` の後の `if (y = y + 1) == (y = y * 2) then y else 0` が、`x = 7` で CPU 参照と同じ 16 を返す（オペランドの中の代入が消えない）。
- [ ] B: 2,049 項の `Main.tz` の `tsuzuri check` が `E1017` になり、2,048 項の `Main.tz` は今と同じく受理され、`webgpu 5000` が 2098176 を返す。
- [ ] C: `Main.tz` が、Vulkan のデバイスで `vulkan [8192, 12288]` を出力し、終了コード 0 で終わる。
- [ ] C: `x <<< 3i32u`（`i32`）と `x >>> 3i32`（`i64`）の `--emit spirv` が成功し、`spirv-val --target-env vulkan1.1` を通る。
- [ ] シフト量が左辺と同じ型のカーネルの SPIR-V と、8,192 バイト以内で `()` のオペランドがないカーネルの WGSL が、修正の前後で 1 バイトも変わらない。
- [ ] `cargo nextest run --locked --test suite_codegen gpu` が通る。

## 対象外

- 無限大と NaN の定数で無効になる WGSL（GB99）。
- WGSL の変数の数を減らす最適化。
- 8・16・128 ビットの整数のシフト量（カーネルが受け付ける型ではなく、今も `E1018`）と、WGSL での 64 ビットのシフト量（WGSL に型がなく、今も `E1018`）。
