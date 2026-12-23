# GB99: 無限大か NaN の `const` を使う緩い GPU カーネルが受理され、WebGPU デバイスで呼ぶとシェーダーの作成に失敗してトラップする

| 項目 | 内容 |
| --- | --- |
| ID | GB99 |
| 分類 | 不具合（誤ったトラップ。WGSL として無効なカーネルを出す） |
| 優先度 | P2（`const INF: f32 = 1.0f32 / 0.0f32` と比べるだけの緩いカーネルが、CPU 参照では動き、WebGPU では必ずトラップする。誤った値は返さない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | F09・NC13 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルと実行の照合で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（仕様の「緩いカーネルはトラップしません」を守る修正で、有限の定数の出力は変えない） |
| 影響 | `f32`・`f16` の無限大か NaN の `const` を使う `_relaxed` のカーネルの WebGPU での実行と、`--emit wgsl-relaxed`。最適化レベルによらない。CPU 参照と、SPIR-V の出力は正しい |
| 主な影響ファイル | `src/gpu.rs`（`Wgsl::expression`）, `tests/gpu.rs`, `tests/gpu.mjs`, `docs/language/05-control-and-expressions.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
const INF: f32 = 1.0f32 / 0.0f32

def kernel :: f32 -> f32
fn kernel x = if x < INF then x else 0.0f32

def on :: own Gpu.Backend -> f32 -> f32
fn on backend x =
    let device = Result.get (Gpu.request backend)
    let out = Gpu.to_array (Gpu.map_relaxed (ref device) kernel (Gpu.from_array (ref device) (ref [x])))
    out[0]

export def cpu :: f32 -> f32 = \x -> on Gpu.CpuReference x
export def webgpu :: f32 -> f32 = \x -> on Gpu.WebGpu x
```

- 実際の結果: `tsuzuri build Main.tz --target wasm32 --wasm-feature webgpu -o main.wasm` でビルドし、`src/runtime/webgpu.mjs` の `createGpuImports` をホストにして、WebKit の WebGPU で呼びました。`-O0` と `-O3` の結果は同じです。

| 呼び出し | 結果 |
| --- | --- |
| `cpu 2` | 2 |
| `webgpu 2` | 標準エラーに `tsuzuri gpu: webgpu: 8:20: value Infinity cannot be represented as 'f32'` を出してトラップ |

GPU がなくても、無効な WGSL は確かめられます。次の `Main.tz` に対する `tsuzuri build Main.tz --emit wgsl-relaxed -o kernel.wgsl` は成功し、`kernel.wgsl` の 8 行目は `let value_1: f32 = bitcast<f32>(2139095040u);` です。

```text
const INF: f32 = 1.0f32 / 0.0f32

export def kernel :: f32 -> f32
fn kernel x = if x < INF then x else 0.0f32
```

native の wgpu-native と、Tint を使う実装（Dawn、Chrome）では確かめていません。

- 期待する結果と根拠: `webgpu 2` は、トラップせずに終わるはずです。`docs/language/05-control-and-expressions.md` の「緩い f32・f16 カーネル（relaxed）」は次のように書いています。
  - 規則 3: 「入力・中間値・結果のどれかが NaN・無限大、またはオーバーフローしたとき、その要素の結果は未規定の `f32`・`f16`（比較なら未規定の `bool`）です。トラップはせず、ほかの要素には影響しません。」
  - 規則 6: 「緩いカーネルはトラップしません。」

- 原因（行番号は HEAD `53d32133` のもの）: `src/gpu.rs` の `Wgsl::expression`（964〜969 行）は、`Float` のノードを、値によらず `bitcast<f32>(<bit 列>u)` か `f16(bitcast<f32>(<bit 列>u))` で出します。引数がリテラルなので、WGSL はこの式をコンパイル時に評価し、結果が無限大か NaN ならシェーダーの作成をエラーにします。`const` の値は計算済みの `Float` のノードとしてカーネルに入るので、無限大と NaN もここに届きます。`validate_calls` は WGSL の文字列を作れるかだけを調べるので、`tsuzuri check` も受理します。
- 同じ原因のほかの形: 次のカーネルの出力も、WebKit がどれも `value … cannot be represented as 'f32'` で拒否します。`map` のほか、`init_relaxed`・`map2_relaxed`・`reduce_relaxed` も同じ関数で WGSL を作ります。

| 定数 | カーネル（`export def`） | 出力 |
| --- | --- | --- |
| `const NONE: f32 = 0.0f32 / 0.0f32` | `f32 -> f32`: `if x > 1.0f32 then NONE else x` | `bitcast<f32>(2143289344u)` |
| `const LOW: f16 = -1.0f16 / 0.0f16` | `f32 -> f32`: `if (x as f16) > LOW then x else 0.0f32` | `f16(bitcast<f32>(4286578688u))` |
| `const BIG: f32 = 1.0f32 / 0.0f32` | `i32 -> i32`: `if (x as f32) < BIG then x else 0` | `bitcast<f32>(2139095040u)` |

`INF` の符号を変えて使う `if x > -INF then x else 0.0f32` も、`bitcast<f32>(2139095040u)` が出て、同じエラーになります。カーネルの中に `1.0f32 / 0.0f32` と直接書いた形は、各オペランドが先に `let` に入るので、受理されます。

- 見つけ方: 整数・浮動小数点の定数の出力を Lean 4 のモデルと照合し、残った「非有限の値は WGSL の定数式にできない」という条件を、上のプログラムで確かめました。欠陥は出力の文字列そのものに見えるので、モデルの付録は付けません。

## 進め方

1. `src/gpu.rs` の `Wgsl::expression` の `Float` の 2 つのアームで、bit 列の値が有限なら今の出力のままにします。無限大か NaN なら、bit 列を先に `let` に入れます。WGSL の `let` は実行時の値なので、コンパイル時の評価の対象になりません。名前は `self.fresh()` で作り、文は `self.emit` で書きます。

```text
let value_1: u32 = 2139095040u;
let value_2: f32 = bitcast<f32>(value_1);
```

   上の 4 つのカーネルの出力を手でこの形に書き換えると、WebKit はどれも受理しました。wgpu-native と Tint でも受理されます【推定】。

2. `docs/language/05-control-and-expressions.md` の「緩い f32・f16 カーネル（relaxed）」にあるリテラルの形の説明（「`f32` のリテラルは `bitcast<f32>(<bit 列>u)`、`f16` のリテラルは `f16(bitcast<f32>(<bit 列>u))` で出し」）に、無限大と NaN では bit 列を先に `let` に入れることを足し、`node scripts/gen-docs.mjs` を実行します。
3. 回帰テストを足します。
   - `tests/gpu.rs`: `relaxed_wgsl` で 4 つのカーネルの WGSL を作り、非有限の bit 列が `bitcast<f32>(` の直後に現れず、`let value_N: u32 = <bit 列>u;` があることを確かめる。`f16` の最大値と `f32` の最大値の定数は、今の形のまま出ることも確かめる。
   - `tests/gpu.mjs` の `shapes`: 無限大の `const` と比べる `f32` のカーネルを足す（`TSUZURI_WEBGPU=1` のとき、実デバイスでも実行される）。

`E1018` で拒否する案は採りません。CPU 参照と Vulkan で動いているプログラムが、コンパイルできなくなるためです。

## 受け入れ条件

- [ ] 「現状」の 4 つのカーネルの `--emit wgsl-relaxed` の出力が、WebGPU の実装の `createShaderModule` と `createComputePipelineAsync` でエラーにならない。
- [ ] `Main.tz` の `webgpu 2` が、`-O0` と `-O3` のどちらでも、トラップせずに値を返す。
- [ ] 有限の定数だけを使う緩いカーネルの WGSL が、修正の前後で 1 バイトも変わらない（`tests/gpu.rs` の、今ある `bitcast<f32>(1073741824u)` などの期待値を変えずに通る）。
- [ ] `cargo nextest run --locked --test suite_codegen gpu::` と `node tests/gpu.mjs target/debug/tsuzuri` が通る。

## 対象外

- NaN・無限大を含む計算の結果の値。規則 3 のとおり未規定のままにする。
- 変数の合計サイズと、`()` のオペランドで無効になる WGSL（GC01）。
