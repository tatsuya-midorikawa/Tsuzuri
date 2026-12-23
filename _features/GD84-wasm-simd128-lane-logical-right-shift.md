# GD84: `--wasm-feature simd128` の WebAssembly で、8・16 bit レーンの論理右シフトと、自動ベクトル化されたループの 8・16 bit の右シフト・回転にレーンの幅より上のビットが混ざり、native・スカラーの WebAssembly と異なる値になる

| 項目 | 内容 |
| --- | --- |
| ID | GD84 |
| 分類 | 不具合（誤コンパイル。LLVM の WebAssembly バックエンドが出す誤ったコードを、コンパイラの出力が避けていない） |
| 優先度 | P1（診断もトラップもなく誤った値を返す。`--wasm-feature simd128` の指定が必要で、領域外のメモリアクセスは確認していない） |
| 規模 | M |
| 依存 | – |
| 関連 | [G73](_completed/G73-wasm-simd128-mask8x32-any-all-llvm21.md)（同じバックエンドの別の誤りを `src/llvm_simd.rs` の下降で避けた前例。P1）, [F03](_completed/F03-wasm-simd128.md), [D23](_completed/D23-bitwise-shift-compound-assign-and-shift-rhs.md)（スカラーのシフト量）, [PB13](../_perfs/_completed/PB13-parallel-thinlto-and-lto-cache.md)・[PB37](../_perfs/_completed/PB37-default-fast-backend-bundle-and-adaptive-thinlto-buckets.md)（wasm32 の ThinLTO とそのキャッシュ）, [GA75](GA75-match-i128-switch-wrong-arm-at-o0-aarch64.md)（別のツールチェーンの誤り）, [GD76](GD76-size-levels-ignored-by-clang-23-for-ir-input.md)（LLVM 23 の `-Os`・`-Oz`）, [GC18](GC18-thinlto-unify-equal-struct-layouts.md)（ThinLTO の unit）, [GB39](GB39-mask8x32-crosses-cpu-version-boundary.md)・[GB55](GB55-cpu-functions-accepted-by-check-fail-to-build.md)（`src/llvm_simd.rs`・`src/llvm_cpu.rs` の x86-64 の 256-bit ベクトル。どれも「対象外」を参照） |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 要承認: 経路 2 の直し方を選ぶ（案 A: simd128 のビルドで LLVM の自動ベクトル化を止める。案 B: 最適化後の IR にある 8・16 bit レーンのシフトと回転を書き換える。推奨は案 A。「進め方」の 2 を参照）。`docs/architecture.md` 164 行目が挙げる `-O3` の自動ベクトル化を、案 A は simd128 で使わなくするため。経路 1 の修正は NUM-011・NUM-012 が定める値に合わせるだけなので、承認は不要 |
| 影響 | `build --target wasm32`・`wasm64` に `--wasm-feature simd128` を付けたプログラムのうち、(1) 8・16 bit レーンの整数ベクトルを、レーンごとに量が異なるベクトルで `>>>`・`>>>=`（符号なし）・`Bits.ushr`（符号付き）するもの、(2) `Simd` を使わず、ループで 8・16 bit の値を反復ごとに異なる量で右シフト・回転するもの。native、simd128 のない WebAssembly、`--backend fast` では起きなかった |
| 主な影響ファイル | `src/llvm_simd.rs`（`simd_binary`）, `src/driver.rs`（`wasm_target_args`、wasm-ld の呼び出し）, `src/cache.rs`（`thinlto_cache_dir_for`）, `tests/simd.rs`, `tests/simd.mjs`, `tests/wasm_simd.mjs`, `tests/features.mjs`, `tests/fixtures/simd/Main.tz`, `src/driver/tests.rs`, `docs/language/05-control-and-expressions.md`, `docs/architecture/01-overview-and-principles.md` |
| 再現 | 「現状」を参照 |

## 現状

WebAssembly には、レーンごとに量が異なるシフト命令がありません。LLVM の WebAssembly バックエンドは、そのようなベクトルのシフトを、レーンを 1 つずつ `i32` に取り出して `i32.shr_u` でシフトするコードへ展開します。8・16 bit レーンの論理右シフトでは、取り出した `i32` のレーンの幅より上のビットを 0 にせず、シフトのあとでレーンの幅に切り詰めます。レーンの値を持つ `i32` の上位にビットが残っていると、そのビットがレーンへ入ります。

コンパイラが出す IR は仕様どおりで、誤るのは命令選択です。次の IR（最小の再現）を Apple clang 21.0.0 と LLVM 23.1.7 の `llc` に渡すと、どちらも `%a` を切り詰めずに `i32.shr_u` へ渡します。

```text
%t = trunc i32 %a to i8          ; 全レーンへ複製して %s にする
%m = and <16 x i8> %c, splat (i8 7)
%r = lshr <16 x i8> %s, %m       ; %a = 0xFFFFFFF0、量 4 のレーンが 0x0F でなく 0xFF
```

再現の共通事項は次のとおりです。

- コマンドの `tsuzuri` は `target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`）です。ホストは macOS arm64、Node は v26.15.1 です。
- 「Apple」は `/usr/bin/clang`（Apple clang 21.0.0、`TSUZURI_CLANG` 未設定のときの既定）、「LLVM 23」は `TSUZURI_CLANG` に Homebrew の clang 23.1.7 を指定したビルドです。`wasm-ld` はどちらも LLD 23.1.7 です。CI の LLVM 21（Linux）と、ほかのホストでは実行していません。
- `tsuzuri run` と `tsuzuri test` は `--wasm-feature` を `E2000`（`--wasm-feature is only valid with build`）で拒否します。モジュールをビルドし、次の `call.mjs` で export を実行時の引数で呼びます。

```text
import { readFileSync } from "node:fs";
const [file, name, ...values] = process.argv.slice(2);
const { instance } = await WebAssembly.instantiate(readFileSync(file), {});
console.log(String(instance.exports[`tz_${name}`](...values.map(BigInt))));
```

### 経路 1: 明示的な SIMD の `>>>`・`>>>=`・`Bits.ushr`

`FunctionEmitter::simd_binary`（`src/llvm_simd.rs:405-520`）は、符号なしベクトルの `>>>` と `Bits.ushr` に `lshr` を選びます（`:487`）。シフト量が同じ型のベクトルなら、量をレーンのビット幅 - 1 でマスクし（`:513-514`）、`lshr <N x iK>` を 1 つ出します（`:519`）。この形に simd128 向けの分岐はありません。

```text
export def shift :: i64 -> i64 -> i64 = \value count ->
    let x: i8ux16 = Simd.splat (value as i8u)
    let zero: i8ux16 = Simd.splat 0uy
    let c = Simd.replace zero 1 (count as i8u)
    let r = x >>> c
    ((Simd.extract r 1) as i64) * 1000 + ((Simd.extract r 0) as i64)

Debug.print (shift 240 4)
Debug.print (shift (-16) 4)
```

`value as i8u` は下位 8 bit だけを残すので、`240` と `-16` は同じベクトルになります。レーン 1 は `240 >>> 4 = 15`、量が 0 のレーン 0 は `240` なので、どちらの呼び出しも `15240` になるのが正しい結果です。

```sh
tsuzuri build Main.tz --target wasm32 -O3 --wasm-feature simd128 -o simd.wasm
node call.mjs simd.wasm shift 240 4     # 15240
node call.mjs simd.wasm shift -16 4     # 255240（正しい値は 15240）
```

`docs/language.md` 6119〜6120 行目（NUM-011・NUM-012）は「ビットシフト量は `count & (bit_width - 1)` のマスクによって安全に制限されます」「符号なし整数では論理右シフトとして機能します（符号付き整数に対する論理右シフトは `Bits.ushr value count` を使用します）」と定め、左辺に整数 SIMD ベクトル型を含めています。4532 行目は、同型ベクトルのシフト量を受理し、量をレーンごとにマスクすると定めています。4540 行目の simd128 の記述は使う命令についてのもので、値が変わる例外は書かれていません。

`-16` の結果は、Apple と LLVM 23 の両方で、`-O1`・`-O2`・`-O3`・`-Os`・`-Oz`、`-O3 --lto full`、`-O3 --lto thin`、`--target wasm64 -O3` のどれでも `255240` になります。次の構成では `15240` になります: simd128 の `-O0`、simd128 のない wasm32 の `-O0`・`-O3`、wasm32 の `-O0 --backend fast`、native の `run`（`-O0`、`-O0 --backend fast`、`-O3`）。

上のプログラムの一部を変えた結果は次のとおりです。各行は両方のツールチェーンの `-O0`〜`-O3`・`-Os`・`-Oz` で実行し、「正しい値」は simd128 のない wasm32 の結果です。

| 変更点 | 引数 | 正しい値 | simd128 の値 | 誤るビルド |
| --- | --- | --- | --- | --- |
| 型を `i8ux32` にする | `-16 4` | 15240 | 255240 | `-O0` 以外 |
| 型を `i16ux8`・`i16ux16` にする（`i16u`、`0us`） | `-4096 12` | 76440 | 65596440 | `-O0` 以外 |
| 型を `i8x16` にし、`Bits.ushr x c` を `i8u` 経由で `i64` にする | `-16 4` | 15240 | 255240 | `-O0` 以外 |
| `let mut r = x` のあと `r >>>= c` | `-16 4` | 15240 | 255240 | `-O0` 以外 |
| `(x * x) >>> c`（`i8ux16`・`i8ux32`） | `20 2` | 36144 | 100144 | Apple は `-O0` を含むすべて、LLVM 23 は `-O0` 以外 |
| `(x * x) >>> c`（`i16ux8`） | `300 2` | 6140464 | 22524464 | `-O0` 以外 |
| シフト量をスカラー（`count`）または `Simd.splat` にする | `-16 4` | 15015 | 15015 | なし |
| `x <<< c` | `-16 4` | 240 | 240 | なし |
| 型を `i8x16` にし、算術の `x >>> c` にする | `-16 4` | -1016 | -1016 | なし |
| 型を `i32ux4` にする（`i32u`、`0u`） | `-268435456 28` | 4026546840 | 4026546840 | なし |

配列から読んだベクトルをそのままシフトする場合と、読んだ値に `+`・`^^^`・`Simd.saturating_add` を適用してからシフトする場合は、誤りませんでした。読んだレーンは `i8x16.extract_lane_u` で取り出され、上位のビットが 0 だからです。読んだベクトルでも、8 bit レーンの `*` を適用したあとや、`Simd.replace` で 1 レーンを置き換えたあとにシフトすると、Apple では誤りました。

### 経路 2: 自動ベクトル化されたスカラーのループ

`Simd` を使わないプログラムでも起きます。スカラーの `>>>`（`src/llvm/emitter_expr.rs:9032-9044` と `:9116-9123`）と `Int.rotate_left`・`rotate_right`（`src/llvm/emitter_builtins.rs:402-413` の `@llvm.fshl`・`@llvm.fshr`）を、LLVM のループベクトル化が `lshr <2 x i8>` などの狭いレーンのシフトや回転へ変え、バックエンドが経路 1 と同じ展開をします。

```text
export def total :: i64 -> i64 -> i64 = \value count ->
    let xs = new [i8u](64, \i -> ((value + i) as i8u) >>> ((count + i) as i8u))
    let mut sum = 0
    for x in xs do
        sum = sum + (x as i64)
    sum

Debug.print (total 240 4)
Debug.print (total (-16) 4)
```

```sh
tsuzuri build Main.tz --target wasm32 -O3 --wasm-feature simd128 -o simd.wasm
node call.mjs simd.wasm total 240 4     # 2780（正しい値は 1256）
node call.mjs simd.wasm total -16 4     # 4332（正しい値は 1256）
```

正しい値は native の `run`（`-O0`・`-O3`）と simd128 のない wasm32（`-O0`・`-O3`、`-O0 --backend fast`）の結果です。誤るのは、Apple では `-O2`・`-O3`、LLVM 23 では `-O2`・`-O3`・`-Os` です。`-O3 --lto full`・`-O3 --lto thin`・`--target wasm64 -O3` も誤ります。`-O0`・`-O1`・`-Oz` と、Apple の `-Os` では正しい値でした。

ラムダの本体を次の式に置き換えた結果を示します。誤る最適化水準は、上のプログラムと同じです。

| ラムダの本体（`i` は添字） | 要素の型 | 引数 | 正しい値 | simd128 `-O3` の値 |
| --- | --- | --- | --- | --- |
| `((value + i) as i16u) >>> ((count + i) as i16u)` | `i16u` | `-4096 12` | 491720 | 4161744 |
| `Bits.ushr ((value + i) as i8) ((count + i) as i8)` | `i8` | `-16 4` | 744 | 236 |
| `((((value + i) as i8u) as i32u) >>> (((count + i) &&& 7) as i32u)) as i8u` | `i8u` | `-16 4` | 1256 | 4332 |
| `if ((value + i) as i8) >= 0y then ((value + i) as i8) >>> ((count + i) as i8) else 0y` | `i8` | `240 4` | 275 | 1799 |
| `((value + i) as i8u) / (1uy <<< ((count + i) as i8u))` | `i8u` | `-16 4` | 1256 | 4332 |
| `Int.rotate_right ((value + i) as i8u) (count + i)` | `i8u` | `-16 4` | 8152 | 8896 |
| `Int.rotate_left ((value + i) as i8u) (count + i)` | `i8u` | `-16 4` | 7144 | 8136 |
| `((value + i) as i8) >>> ((count + i) as i8)` | `i8` | `-16 4` | 236 | 236 |
| `((value + i) as i8u) <<< ((count + i) as i8u)` | `i8u` | `-16 4` | 6544 | 6544 |
| `((value + i) as i8u) >>> (count as i8u)`（どの反復でも同じ量） | `i8u` | `-16 4` | 288 | 288 |
| `((value + i) as i32u) >>> ((count + i) as i32u)` | `i32u` | `-268435456 28` | 16106127429 | 16106127429 |

3〜5 行目は、ソースに 8 bit の論理右シフトがなくても起きる例です。3 つとも、Clang の `-O3` の最適化後の IR では `lshr <2 x i8>` になります。32 bit のシフト、負でないと分かった値の `ashr`、2 の冪での符号なし除算を、LLVM が 8 bit レーンの `lshr` に変えるからです。そのため、コンパイラが出すスカラーの `lshr` の形だけを変えても、経路 2 は直りません。

`tests/fixtures/` のうち wasm32 の simd128 でビルドできた 176 個では、Apple の `-O3` の最適化後の IR に、量が一定でない 8・16 bit レーンの `lshr`・`fshl`・`fshr` はありませんでした。既存のテストが失敗しないのは、この形を含むプログラムがないためです。

### 形式モデルでの反例

レーンの値を持つ 32 bit のレジスタ `w` と量 `n` から、バックエンドが出すコードの結果（`llvmLShr8`）と仕様の結果（`specLShr`）を定義し、一致しない値を示しました。

```text
-- Lean 4
theorem cex_simd128_lshr8 :
    llvmLShr8 0xFFFFFFF0#32 4#32 ≠ specLShr (lane8 0xFFFFFFF0#32) (lane8 4#32)
theorem cex_simd128_lshr16 :
    llvmLShr16 0xFFFFF000#32 12#32 = 0xFFFF#16 ∧
    (lane16 0xFFFFF000#32) >>> 12 = 0x000F#16
theorem llvm_lshr8_fixed (w n : BitVec 32) :
    llvmLShr8 (canon8 w) n = specLShr (lane8 w) (lane8 n)
```

```text
(* F* *)
let cex_simd128_lshr8 ()
  : Lemma (llvm_lshr8 0xFFFFFFF0 4 == 0xFF /\ spec_lshr8 (trunc8 0xFFFFFFF0) 4 == 0x0F)
```

`w` の上位 24 bit が 0 なら展開されたコードは正しいこと（`llvm_lshr8_ok_when_canonical`）、先に下位 8 bit だけを残せばすべての入力で正しくなること（`llvm_lshr8_fixed`）、`--backend fast` の wasm32 の 8 bit シフトは上位のビットを 0 に保ち正しいこと（`lshr_refines`）は証明できました。経路 2 はモデルの対象外で、起票時の差分実行で確認しました。

## 進め方

1. **経路 1: `simd_binary` で、狭いレーンの可変量の `lshr` を出さない（`src/llvm_simd.rs`）**
   - 条件は、`self.globals.wasm_simd128` が真、`vector.kind` が `Mask` でなく `vector.bits` が 8 か 16、選んだ命令が `lshr`、シフト量がベクトル（`:496` の `Type::Integer` でない側）の 4 つがすべて成り立つときです。`Globals::wasm_simd128` は simd128 の WebAssembly だけで真です（`src/llvm.rs:3853`）。
   - マスク済みの量 `%m` を使い、2 倍の幅へ広げた左シフトと、量が一定の右シフトに置き換えます。`K` は `vector.bits` です。

     ```text
     %x.wide = zext <N x iK> %left to <N x i2K>
     %c.wide = zext <N x iK> %m to <N x i2K>
     %up     = sub <N x i2K> splat (i2K K), %c.wide      ; 1 以上 K 以下
     %high   = shl <N x i2K> %x.wide, %up
     %low    = lshr <N x i2K> %high, splat (i2K K)       ; i16x8.shr_u・i32x4.shr_u
     %result = trunc <N x i2K> %low to <N x iK>
     ```

   - この形は、`module.ll` の該当する `lshr` を置き換えた Clang のラッパーで確かめました。`i8ux16`・`i8ux32`・`i16ux8`・`i16ux16` と、`Bits.ushr` の符号付きの 4 型について、量が実行時の値・定数・`Simd.splat`、元の値が配列リテラル・`Simd.splat`・配列からの読み込み・`*` の結果の場合を、Apple と LLVM 23 の `-O0`〜`-Oz`、`--lto thin`、wasm64 で実行し、どれも simd128 のない wasm32 と一致しました。
   - 次の形は使いません。
     - `<16 x i32>` へ広げて `lshr` し `trunc` する形: InstCombine が `-O1` で `lshr <16 x i8>` に戻し、両方のツールチェーンで誤りました。
     - レーンごとに `extractelement`・`lshr i32`・`insertelement` する形: LLVM 23 の `-O3` の SLP ベクトル化が `lshr <16 x i8>` に戻し、誤りました。
     - `ashr(x, c) & ~(shl(splat(-2), K - 1 - c))` の形: 値は一致しますが、Apple の `-O1`〜`-O3`・`-Os`・`-Oz` で、量の 1 レーンが定数 0 のプログラムが `Cannot select: v16i8 = BUILD_VECTOR` で失敗し、`E2002` になりました。
   - native、simd128 のない WebAssembly、スカラーの量、マスク型の `>>>`、`shl`・`ashr`、32・64 bit レーンの IR は変えません。
2. **経路 2: 直し方を選ぶ（要承認）**

   | 案 | 内容 | 確認した結果 | 欠点 |
   | --- | --- | --- | --- |
   | A（推奨） | simd128 のビルドで、ループベクトル化と SLP ベクトル化を止める | 手順 1 と組み合わせ、経路 2 の表の式を含む検証用の関数 32 個（1 個につき 117 組の引数）が、Apple・LLVM 23 の `-O1`〜`-Oz`・`--lto thin`・wasm64 で一致。`tests/simd.mjs` と `tests/wasm_simd.mjs` も両方で通過 | `Simd` を使わないループが、simd128 のない WebAssembly と同じ速さになる。`[i32]` の総和・`[i32]` の積和・`[f32]` の積和・`[ubyte]` の一致数の 4 つのループで、所要時間が 1.9〜3.0 倍になった（Apple `-O3`、100,000 要素を 300 回、7 回の最小値） |
   | B | Clang を 2 回起動する。1 回目の最適化後の IR で、量が一定でない 8・16 bit レーンの `lshr`・`fshl`・`fshr` を手順 1 の形に書き換え、2 回目（`-Xclang -disable-llvm-passes`）で機械語にする | 同じ関数が、Apple・LLVM 23 の `-O1`〜`-Oz` で一致 | 最適化後の IR のテキストを書き換える処理と、Clang の起動が 1 回増える。ThinLTO は最適化を wasm-ld の中で行うので、別に案 A が要る |

   - 案 A を推奨するのは、変更が小さく、ThinLTO を含むすべてのビルドの形に使えるからです。simd128 でもループを自動ベクトル化したい場合は、案 B を別の性能チケットで扱います。
   - 関数に `noimplicitfloat` 属性を付けてベクトル化を止める方法は使いません。全関数に付けると、Apple と LLVM 23 の両方が `__ashlti3` で `Cannot select` になりました。
3. **案 A の実装（`src/driver.rs`・`src/cache.rs`）**
   - `wasm_target_args`（`src/driver.rs:2721`）で、`options.wasm_simd` のとき `-fno-vectorize`・`-fno-slp-vectorize` を足します。1 モジュールのコンパイル（`:6350`）と、分割した単位のコンパイル（`:6053`）の両方に届きます。
   - 2 つのオプションは `-O` の後に置きます。Apple clang 21.0.0 は、`-O3` より前に置いた `-fno-vectorize`・`-fno-slp-vectorize` を無視し、誤った値のままでした（LLVM 23 は順序によらず効きました）。上の 2 か所は、どちらも `-O` の後に `wasm_target_args` の結果を足しているので、今の順序を保ちます。
   - ThinLTO では、Clang のオプションに効果がありません。最適化は wasm-ld が行うため、wasm-ld の引数を組み立てる箇所（`:6827`、`effective_lto == LtoMode::Thin`）で、`options.wasm_simd` のとき `-mllvm -vectorize-loops=false -mllvm -vectorize-slp=false` を足します。`--lto` を指定しない wasm32 の `-O2`・`-O3` のビルドも、同梱のツールチェーンの Clang を使わず、IR が 192 KiB 以上で LLD が 22 以上なら ThinLTO になります（`:5770-5789`、`units::AUTO_THINLTO_MIN_BYTES`）。
   - wasm-ld の ThinLTO のキャッシュは、キーに `-mllvm` の値を含みません。オプションなしで作ったキャッシュを使うと、オプションを足しても誤ったコードのままになることを確かめました。`thinlto_cache_dir_for`（`src/cache.rs:1984`）に、PGO の `pgo-use-*` と同じ方法で、simd128 用のサブディレクトリを足します。
   - `src/runtime/` のオブジェクトのコンパイル（`:9385` 以降）は変えません。`src/runtime/numeric.ll` を両方のツールチェーンの `-O2`・`-O3`・`-Os` で最適化した IR に、該当するシフトはありませんでした。
   - `--emit bitcode` は、利用側の wasm-ld が最適化します。上の 4 つの `-mllvm` の引数をリンクに渡す必要があることを、`docs/language/06-numerics-recursion-abi.md` の `--emit bitcode` の段落（707 行目）に書きます。
4. **回帰テスト**
   - `tests/simd.rs`（`suite_numeric`）: `i8ux16`・`i8ux32`・`i16ux8`・`i16ux16` の `>>>` と、`i8x16`・`i16x8` の `Bits.ushr` について、simd128 の IR が手順 1 の形になることを確認する。8 bit レーンの関数には `lshr <N x i8>` がなく、`shl <N x i16>` と、量が 8 で一定の `lshr <N x i16>` がある。16 bit レーンの関数には `lshr <N x i16>` がなく、`shl <N x i32>` と、量が 16 で一定の `lshr <N x i32>` がある。native と simd128 のない WebAssembly の IR、およびスカラーの量・`i32ux4`・マスク型の `>>>` の IR が変わらないことも確認する。
   - `tests/fixtures/simd/Main.tz` と `tests/features.mjs` の `simd`: 経路 1・2 の関数と表の式を export し、BigInt で計算した値と比べる。引数には、レーンの幅より上のビットが立つ値（`-16`、`-4096`、`496`）と、`240`、量 `0`・`4`・`7`・`8`・`-5` を含める。この suite は native と wasm32 の `-O0`・`-O3` を実行し、CI は simd128 と wasm64 でも実行する（`.github/workflows/ci.yml:247`、`:264`）。
   - `tests/wasm_simd.mjs`: `tests/fixtures/simd` を simd128 の `-O1`・`-O2`・`-Os`・`-Oz` と `-O3 --lto thin` でもビルドし、上の export を呼んで比べる。
   - `src/driver/tests.rs` の `webassembly_compiles_get_the_target_and_feature_flags_of_one_function`（`:503`）: simd128 のときだけ 2 つのオプションが付くことを確認する。
   - 手順 1〜3 の前に、足したテストが CI の LLVM 21 で失敗することを確かめる。
5. **受理し続けるプログラム**: 次の形は今も正しく動くので、値が変わらないことをテストに含めます。
   - 量が負（`-5`）やレーンの幅以上（`8`・`12`）のベクトルのシフト（量はマスクされる）
   - マスク型の `mask >>> mask`（量のマスクが 0 なので、結果は左辺と同じ）
   - `x >>> (Simd.splat n)` と `x >>> n`
6. **文書**
   - `docs/language/05-control-and-expressions.md` の SIMD の節（813 行目の G73 の記述の隣）に、simd128 の 8・16 bit レーンの論理右シフトが使う形と、その理由を書く。
   - `docs/architecture/01-overview-and-principles.md` の 164 行目に、simd128 の WebAssembly では自動ベクトル化を使わないことと、その理由を書く。272 行目の G73 の記述の隣に手順 1 の下降を書く。`node scripts/gen-docs.mjs` で統合ファイルを作り直す。
   - `README.md` 21 行目の「自動ベクトル化」と、`tsuzuri-docs` の `docs/compiler/webassembly.md`・`docs/stdlib/numeric/simd.md` を、変更後の動作に合わせる。
7. **計測**: 案 A の前後で、simd128 の WebAssembly の実行時間を測り、PR に書く。CI に速度の合否条件は足さない。

## 受け入れ条件

- [ ] 経路 1 のプログラムの `shift 240 4` と `shift -16 4` が、wasm32 の simd128 の `-O0`・`-O1`・`-O2`・`-O3`・`-Os`・`-Oz`、`-O3 --lto full`、`-O3 --lto thin`、wasm64 の `-O3` のすべてで `15240` になる。
- [ ] 経路 2 のプログラムの `total 240 4` と `total -16 4` が、同じ構成のすべてで `1256` になる。
- [ ] 経路 1 と経路 2 の表のすべての行が、simd128 の `-O0`〜`-Oz` で「正しい値」になる。
- [ ] 上の 3 項目が、CI の LLVM 21 と、LLVM 23 の両方で成り立つ（LLVM 23 は CI にないので、`TSUZURI_CLANG` を指定した手元の結果を PR に書く）。
- [ ] simd128 で修正前の ThinLTO のキャッシュが残っていても、`--lto thin` のビルドが正しい値になる。
- [ ] `cargo nextest run --locked --test suite_numeric simd` が通過し、native と simd128 のない WebAssembly の IR が変わらないことをテストが確認する。
- [ ] `node tests/simd.mjs target/debug/tsuzuri` と `node tests/wasm_simd.mjs target/debug/tsuzuri` が通過する（`llvm-objdump` が `PATH` になければ `TSUZURI_OBJDUMP` を指定する）。
- [ ] `TSUZURI_TEST_WASM_TARGET=wasm64 TSUZURI_TEST_WASM_SIMD=1 node tests/features.mjs target/debug/tsuzuri simd` が通過する。
- [ ] `cargo nextest run --locked --lib webassembly_compiles_get_the_target_and_feature_flags_of_one_function` が通過する。
- [ ] `node scripts/gen-docs.mjs --check` が通過し、案 A の前後の計測結果が PR にある。

## 対象外

- LLVM の WebAssembly バックエンドの修正と、修正された LLVM で自動ベクトル化を元に戻すこと。
- 案 B の実装（案 A を採る場合は、別の性能チケットにする）。
- simd128 の `mask8x32` の縮約（[G73](_completed/G73-wasm-simd128-mask8x32-any-all-llvm21.md) で修正済み）。
- AArch64 のネイティブの `-O0` で `match` が誤った節を選ぶ不具合（[GA75](GA75-match-i128-switch-wrong-arm-at-o0-aarch64.md)）と、wasm32 の `-O0` で `match` の表引きが不正なモジュールになる不具合（[GD95](GD95-wasm32-o0-byte-match-table-invalid-module.md)）。
- LLVM 23 の Clang が、LLVM IR の入力で `-Os`・`-Oz` のサイズ優先を無視する不具合（[GD76](GD76-size-levels-ignored-by-clang-23-for-ir-input.md)）。GD76 が足す `optsize` を経路 2 の IR の関数に付けても、LLVM 23 の `-Os` は同じ誤った値を返したので、GD76 では経路 2 は直りません。どちらを先に直してもかまいません。
- ThinLTO で unit をまたぐ関数の型がずれる不具合（[GC18](GC18-thinlto-unify-equal-struct-layouts.md)）と、`@cpu` 関数の 256-bit ベクトルの受け渡しとビルドの不具合（[GB39](GB39-mask8x32-crosses-cpu-version-boundary.md)・[GB55](GB55-cpu-functions-accepted-by-check-fail-to-build.md)）。どれも `simd_binary` と wasm-ld の引数を変えません。
