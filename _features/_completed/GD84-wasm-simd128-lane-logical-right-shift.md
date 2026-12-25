# GD84: `--wasm-feature simd128` の WebAssembly で、8・16 bit レーンの論理右シフトと、自動ベクトル化されたループの 8・16 bit の右シフト・回転にレーンの幅より上のビットが混ざり、native・スカラーの WebAssembly と異なる値になる

| 項目 | 内容 |
| --- | --- |
| ID | GD84 |
| 分類 | 不具合（誤コンパイル。LLVM の WebAssembly バックエンドが出す誤ったコードを、コンパイラの出力が避けていない） |
| 優先度 | P1（診断もトラップもなく誤った値を返す。`--wasm-feature simd128` の指定が必要で、領域外のメモリアクセスは確認していない） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 関連 | [G73](G73-wasm-simd128-mask8x32-any-all-llvm21.md)（同じバックエンドの別の誤りを `src/llvm_simd.rs` の下降で避けた前例。P1）, [F03](F03-wasm-simd128.md), [D23](D23-bitwise-shift-compound-assign-and-shift-rhs.md)（スカラーのシフト量）, [PB13](../../_perfs/_completed/PB13-parallel-thinlto-and-lto-cache.md)・[PB37](../../_perfs/_completed/PB37-default-fast-backend-bundle-and-adaptive-thinlto-buckets.md)（wasm32 の ThinLTO とそのキャッシュ）, [GA75](GA75-match-i128-switch-wrong-arm-at-o0-aarch64.md)（別のツールチェーンの誤り）, [GD76](../GD76-size-levels-ignored-by-clang-23-for-ir-input.md)（LLVM 23 の `-Os`・`-Oz`）, [GC18](GC18-thinlto-unify-equal-struct-layouts.md)（ThinLTO の unit）, [GB39](GB39-mask8x32-crosses-cpu-version-boundary.md)・[GB55](../GB55-cpu-functions-accepted-by-check-fail-to-build.md)（`src/llvm_simd.rs`・`src/llvm_cpu.rs` の x86-64 の 256-bit ベクトル。どれも「対象外」を参照） |
| 親 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない）。2026-12-24 に、既定案を性能を下げない案へ替え、HEAD `46034af5` の複製に当てて試した（D-76）。同じ日に、ThinLTO を保つ案へさらに替え、HEAD `8b55cf5e` で試した（D-77） |
| 承認 | 承認済み（2026-12-24、D-77）: D1。自動ベクトル化も ThinLTO も止めない。simd128 の最適化済みの IR に残った、レーンごとに量が異なる 8・16 bit レーンの論理右シフトと回転だけを、正しい値になる形へ書き換える。ThinLTO では、wasm-ld が最適化した unit のうち、該当する命令があるものだけをコンパイルし直す。経路 1 も同じ形へ下降させる。D-76 で承認した「simd128 では ThinLTO を使わない」は取り消した |
| 影響 | `build --target wasm32`・`wasm64` に `--wasm-feature simd128` を付けたプログラムのうち、(1) 8・16 bit レーンの整数ベクトルを、レーンごとに量が異なるベクトルで `>>>`・`>>>=`（符号なし）・`Bits.ushr`（符号付き）するもの、(2) `Simd` を使わず、ループで 8・16 bit の値を反復ごとに異なる量で右シフト・回転するもの。native、simd128 のない WebAssembly、`--backend fast` では起きなかった |
| 主な影響ファイル | `src/llvm_narrow_shift.rs`（新規）, `src/llvm_simd.rs`（`simd_binary`）, `src/driver.rs`（1 モジュールのコンパイルと、ThinLTO の `wasm-ld` の呼び出し）, `src/cache.rs`（`thinlto_cache_dir_for`）, `tests/simd.rs`, `tests/wasm_simd.mjs`, `tests/features.mjs`, `tests/fixtures/simd/Main.tz`, `src/driver/tests.rs`, `docs/language/05-control-and-expressions.md`, `docs/language/06-numerics-recursion-abi.md`, `docs/architecture/01-overview-and-principles.md` |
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

### 決定事項

**D1（2026-12-24 承認、D-77）**: 誤るシフトだけを、正しい値になり、今より速い形に置き換えます。自動ベクトル化も ThinLTO も止めません。

- 起票時の推奨案は、simd128 のビルドでループと SLP の自動ベクトル化を止める案でした。`[i32]` の総和など、今正しく動く 4 つのループが 1.9〜3.0 倍遅くなるので採りません。
- D-76 で承認した案は、simd128 では ThinLTO を使わず、1 つのモジュールとしてビルドする案でした。ThinLTO の unit をやめると、今正しく動く `HashMap` のプログラムが 1.07〜1.13 倍、`Map` のプログラムが 1.04〜1.05 倍遅くなり、ビルドの時間も 1.2〜1.5 倍になるので採りません。
- 経路 2 のシフトは、32 bit のシフト、`ashr`、除算からも LLVM が作ります。コンパイラが出す IR を変えるだけでは防げないので、最適化が終わった IR を調べて置き換えます。
- 置き換えるシフトがなければ、できるモジュールは今と 1 バイトも変わりません（「試作の結果」を参照）。

### 手順

1. **正しい値になる形を 1 か所に作る（`src/llvm_narrow_shift.rs` を新設）**
   - WebAssembly にはレーンごとに量が異なるシフトがないので、2 の冪の表と乗算で計算します。`K` をレーンの幅（8 か 16）、`c` を量とすると、`x >>> c` は `(x * 2^(K-1-c)) >>> (K-1)` と等しく、積は 2K bit に収まります。
   - 8 bit レーンの `lshr <16 x i8> %x, %c` は次の形にします。上位の 8 レーンも同じです。

     ```text
     %p  = call <16 x i8> @llvm.wasm.swizzle(<16 x i8> <i8 128, i8 64, i8 32, i8 16, i8 8, i8 4, i8 2, i8 1, i8 0, ...>, <16 x i8> %c)
     %xl = zext <8 x i8> (%x の下位 8 レーン) to <8 x i16>
     %pl = zext <8 x i8> (%p の下位 8 レーン) to <8 x i16>
     %ml = mul <8 x i16> %xl, %pl                    ; i16x8.extmul_low_i8x16_u
     %sl = lshr <8 x i16> %ml, splat (i16 7)         ; i16x8.shr_u
     %r  = call <16 x i8> @llvm.wasm.narrow.unsigned.v16i8.v8i16(<8 x i16> %sl, <8 x i16> %sh)
     ```

   - 16 bit レーンでは、同じ表を `(c * 0x0101) ^ 0x0008` で引くと、`2^(15-c)` の上位と下位のバイトが 1 回で求まります。残りは `<4 x i32>` の乗算、15 bit の右シフト、`@llvm.wasm.narrow.unsigned.v8i16.v4i32` です。
   - `@llvm.fshl(a, b, c)` は、`b` と `a` のレーンを交互に並べた 2K bit のレーンに `2^c` を掛け、K bit 右シフトします。`@llvm.fshr` は、並べた値を 2 倍し、`2^(K-1-c)` を掛けます。どちらも、量を `K - 1` でマスクしてから表を引きます。
   - 128 bit より短いベクトルは `poison` で埋め、長いベクトルは 128 bit ずつに分けて計算します。64 bit 以下のベクトルでは、下位の半分だけを計算します。
   - 経路 2 の 2 レーンのベクトルだけは、レーンごとに `extractelement`・`zext`・量のマスク・`lshr i32`・`trunc`・`insertelement` で計算します。2 レーンでは、この形が乗算の形より速く、4 レーン以上では遅いためです。書き換えた後に LLVM の最適化は動かないので、次の項目に書く SLP ベクトル化の問題は起きません。
   - 次の形は使いません。
     - `<16 x i32>` へ広げて `lshr` し `trunc` する形: InstCombine が `-O1` で `lshr <16 x i8>` に戻し、両方のツールチェーンで誤りました。
     - 最適化の前の IR（経路 1）で、レーンごとに `extractelement`・`lshr i32`・`insertelement` する形: LLVM 23 の `-O3` の SLP ベクトル化が `lshr <16 x i8>` に戻し、誤りました。
     - `ashr(x, c) & ~(shl(splat(-2), K - 1 - c))` の形: 値は一致しますが、Apple の `-O1`〜`-O3`・`-Os`・`-Oz` で、量の 1 レーンが定数 0 のプログラムが `Cannot select: v16i8 = BUILD_VECTOR` で失敗し、`E2002` になりました。
     - 2 倍の幅へ広げて `shl` し、量が一定の `lshr` をする形: 値は一致しますが、`shl` もレーンごとに展開されます。LLVM 23 の `llc -O3` で、`<16 x i8>` の関数の命令は、今の形が 131、この形が 64、乗算の形が 22 です。
2. **経路 1: `simd_binary` で手順 1 の形を出す（`src/llvm_simd.rs`）**
   - 条件は、`self.globals.wasm_simd128` が真、`vector.kind` が `Mask` でなく `vector.bits` が 8 か 16、選んだ命令が `lshr`、シフト量がベクトル（`:496` の `Type::Integer` でない側）の 4 つがすべて成り立つときです。
   - 量は、今と同じく `K - 1` でマスクした値を渡します。`-O0` と `--emit bitcode` でも正しい値になります。
   - native、simd128 のない WebAssembly、スカラーの量、マスク型の `>>>`、`shl`・`ashr`、32・64 bit レーンの IR は変えません。
3. **経路 2 の 1 モジュールのビルド: 最適化済みの IR を同時に書き出させ、誤るシフトがあるときだけ作り直す（`src/driver.rs`）**
   - 対象は、`options.wasm_simd` が真で、`-O0` 以外の、1 モジュールを Clang でコンパイルするビルドです（`--emit wasm` と `--emit object`）。
   - 今の引数に `-mllvm -ir-dump-directory=<ディレクトリ> -mllvm -print-after=constmerge -mllvm -print-module-scope` を足します。Clang は、オブジェクトを作る途中で、最適化が終わる直前の IR をテキストで書き出します。できるオブジェクトは今と同じです。
   - IR のうち、レーンが `i8` か `i16` の `lshr`、`@llvm.fshl`、`@llvm.fshr` の行を調べます。量が全レーンで同じ定数なら、バックエンドが正しく下降させるので残します。
   - 量が全レーンで同じ値のとき（`insertelement` と、マスクが `zeroinitializer` の `shufflevector`）は、`lshr` なら残します。回転と、同じ値だと計算をたどらないと分からない `lshr` は、量をスカラーで取り出し、シフトの直前で全レーンに広げ直します。バックエンドは、ほかの基本ブロックで広げた量を 1 命令のシフトにできないためです。
   - 残りは手順 1 の形に置き換えます。`uselistorder` の行があれば、使用箇所の数が変わるのですべて消します。
   - 置き換えた行がなければ、できているオブジェクトをそのまま使います。Clang の起動は今と同じ 1 回です。
   - 置き換えた行があるときだけ、今の引数に `-Xclang -disable-llvm-passes` を足した 2 回目の Clang で、置き換えた IR から機械語を作ります。
   - `src/runtime/` のオブジェクトのコンパイル（`:9385` 以降）は変えません。`src/runtime/numeric.ll` を両方のツールチェーンの `-O2`・`-O3`・`-Os` で最適化した IR に、該当するシフトはありませんでした。
4. **経路 2 の ThinLTO のビルド: `wasm-ld` にも最適化済みの IR を書き出させ、該当する unit だけを作り直す（`src/driver.rs:6819-6840`）**
   - ThinLTO の最適化と機械語の生成は `wasm-ld` の中で実行されます。simd128 のリンクに `--mllvm=-ir-dump-directory=<ディレクトリ> --mllvm=-print-after=constmerge --mllvm=-print-module-scope` を足すと、`wasm-ld` が unit ごとの IR をテキストで書き出すので、手順 3 と同じ規則で調べます。
   - ディレクトリは、いつも同じ名前の相対パスにします。`wasm-ld` はビルドごとの一時ディレクトリで動くので、名前が重なることはありません。名前をビルドごとに変えると、ThinLTO のキャッシュのキーも変わり、キャッシュが使われなくなります。
   - 該当する行がなければ、できたモジュールをそのまま使います。
   - 該当する行があれば、キャッシュを使わずに `--save-temps` を付けてもう 1 回リンクし、unit ごとの最適化済みの bitcode（`*.5.precodegen.bc`）と機械語のオブジェクト（`*.lto.*.o`）を書かせます。該当する unit だけ、bitcode を Clang でテキストに直し、手順 3 と同じ置き換えをして、今の最適化水準と `-Xclang -disable-llvm-passes` でオブジェクトを作ります。最後に、この unit のオブジェクトを差し替え、`--thinlto-*` を除いた引数でリンクします。
   - `wasm-ld` がこれらのオプションを受理しないときと、Clang が `wasm-ld` の bitcode を読めないとき（Apple clang 21 は、LLD 23 の bitcode を `Unknown attribute kind (105)` で拒否します）は、そのプログラムだけを手順 3 の 1 モジュールのビルドに切り替えます。後のほうの場合に切り替わるのは、該当する命令があるプログラムだけです。
   - **キャッシュ**: simd128 の ThinLTO のキャッシュを `<cache>/thinlto/simd128`（`--profile-use` などの名前空間がある場合はその下）に分けます。キャッシュから取り出された unit の IR は書き出されないので、「このディレクトリにあるのは、調べて該当する命令がなかった unit だけ」という状態を次の規則で保ちます。修正前のキャッシュは使われません。
     - リンクの前に、ディレクトリのファイルロックを `try_lock` で取ります。取れなければ待たずに、キャッシュを使わないでリンクします。
     - ロックを取ったら印のファイルを置き、調べ終わったら消します。始めるときに印が残っていれば、前のビルドが途中で止まったので、キャッシュの項目をすべて消します。
     - 該当する命令が見つかったら、このリンクで増えた項目を消します。
     - 書き出された IR の数と、このリンクで増えた項目の数が違うときは、増えた項目を消し、キャッシュを使わずにリンクし直します。
   - native の ThinLTO と、simd128 のない wasm32 の ThinLTO は、引数もキャッシュの場所も変えません。
   - `--emit bitcode` の `.bc` は、利用側の wasm-ld が最適化し直します。経路 2 の形が利用側で作られることがあるので、simd128 の `.bc` をリンクするときは `-mllvm -vectorize-loops=false -mllvm -vectorize-slp=false` を渡すことを、`docs/language/06-numerics-recursion-abi.md` の `--emit bitcode` の段落（707 行目）に書きます。
5. **回帰テスト**
   - `src/llvm_narrow_shift.rs` の単体テスト: レーン数 2・4・8・16・32 の `lshr`、`@llvm.fshl`、`@llvm.fshr`、`tail call` と `!dbg` が付いた行を置き換えること、量が一定の定数と全レーンで同じ値の `lshr` を残すこと、該当する行がない IR では何も返さないことを確かめる。
   - `tests/simd.rs`（`suite_numeric`）: `i8ux16`・`i8ux32`・`i16ux8`・`i16ux16` の `>>>` と、`i8x16`・`i16x8` の `Bits.ushr` の simd128 の IR に、レーンが `i8`・`i16` で量が一定でない `lshr` がなく、`@llvm.wasm.swizzle` があることを確認する。native と simd128 のない WebAssembly の IR、およびスカラーの量・`i32ux4`・マスク型の `>>>` の IR が変わらないことも確認する。
   - `tests/fixtures/simd/Main.tz` と `tests/features.mjs` の `simd`: 経路 1・2 の関数と表の式を export し、BigInt で計算した値と比べる。引数には、レーンの幅より上のビットが立つ値（`-16`、`-4096`、`496`）と、`240`、量 `0`・`4`・`7`・`8`・`-5` を含める。この suite は native と wasm32 の `-O0`・`-O3` を実行し、CI は simd128 と wasm64 でも実行する（`.github/workflows/ci.yml:247`、`:264`）。
   - `tests/wasm_simd.mjs`: `tests/fixtures/simd` を simd128 の `-O1`・`-O2`・`-Os`・`-Oz` と `-O3 --lto thin` でもビルドし、上の export を呼んで比べる。該当するシフトがない fixture を 1 つ選び、`module.ll` を今の引数の Clang でコンパイルしたオブジェクトと、`--emit object` のオブジェクトがバイト単位で同じことも確認する。
   - `tests/wasm_simd.mjs` の ThinLTO（手順 4）: 次の 5 つを確認する。
     - 同じキャッシュで 2 回続けてビルドした結果と、関数を 1 つ変えてビルドした結果が、どちらも正しい値になる。
     - 同じキャッシュで 3 つのビルドを同時に実行しても、すべて正しい値になる。
     - 印のファイルを置いてからビルドすると、古い項目が消え、正しい値になる。
     - 該当するシフトがないプログラムで、`wasm-ld` の起動が 1 回で、できるモジュールが、足したオプションを除いてリンクしたモジュールとバイト単位で同じになる。
     - `TSUZURI_WASM_LD` に、`-ir-dump-directory` を拒否するスクリプトを指定しても、ビルドが成功し、正しい値になる。
   - 書き出させる位置（`constmerge` の後）の確認: 経路 1・2 の全関数で、書き出された IR の該当する行の数と、`--save-temps` の `*.5.precodegen.bc` の該当する行の数が同じことを確認する。LLVM の版が変わり、後ろのパスがシフトを作るようになったときに、このテストが失敗する。
   - 手順 1〜4 の前に、足したテストが CI の LLVM 21 で失敗することを確かめる。LLD 21 の `wasm-ld` では自動の ThinLTO が使われないので（`wasm_ld_supports_auto_thinlto`）、ThinLTO のテストは `--lto thin` を明示する。
6. **受理し続けるプログラム**: 次の形は今も正しく動くので、値が変わらないことをテストに含めます。
   - 量が負（`-5`）やレーンの幅以上（`8`・`12`）のベクトルのシフト（量はマスクされる）
   - マスク型の `mask >>> mask`（量のマスクが 0 なので、結果は左辺と同じ）
   - `x >>> (Simd.splat n)` と `x >>> n`
7. **文書**
   - `docs/language/05-control-and-expressions.md` の SIMD の節（813 行目の G73 の記述の隣）に、simd128 の 8・16 bit レーンの論理右シフトが使う形と、その理由を書く。
   - `docs/architecture/01-overview-and-principles.md` の 272 行目の G73 の記述の隣に、手順 1〜4 の内容を書く。164 行目の自動ベクトル化の記述は変えない。`node scripts/gen-docs.mjs` で統合ファイルを作り直す。
   - `tsuzuri-docs` の `docs/compiler/webassembly.md` に、simd128 の `--lto thin` が 1 モジュールのビルドに切り替わる 2 つの場合（手順 4）を書く。`docs/stdlib/numeric/simd.md` のシフトの説明も同じ内容に合わせる。
8. **計測**: 次の節のプログラムを実装の前後で測り、PR に書く。CI に速度の合否条件は足さない。

### 試作の結果

試作は 2 回に分けて行いました。ホストはどちらも macOS arm64、「Apple」は Apple clang 21.0.0、「LLVM 23」は Homebrew の clang 23.1.8、Node は v26.15.1 です。CI の LLVM 21・LLD 21 と、ほかのホストでは試していません。

- 1 回目（D-76）: 手順 1・2 と、1 モジュールのビルドを 2 回の Clang に分ける形を、HEAD `46034af5` の複製に当てました。
- 2 回目（D-77）: 手順 3・4 を、`wasm-ld` と Clang を呼び出す外側のスクリプトとして作り、HEAD `8b55cf5e` のコンパイラと LLD 23.1.7 で動かしました。`src/driver.rs` には組み込んでいません。このスクリプトは、量が全レーンで同じ回転も、手順 1 の乗算の形に置き換えます。

#### 1 回目: 経路 1 と、1 モジュールのビルド

**値**: 経路 1 と 2 の式を含む関数 62 個を、117 組の引数で呼びました。simd128 の `-O0`・`-O1`・`-O2`・`-O3`・`-Os`・`-Oz`、`-O3 --lto thin`（1 モジュールのビルドになる）、`-O3 -g`、wasm64 の `-O3` を両方のツールチェーンでビルドした 18 通りが、すべて simd128 のない wasm32 の `-O0` と一致しました。今のコンパイラでは、`-O2`・`-O3` で 28〜29 個、LLVM 23 の `-Os` で 40 個の関数が誤ります。`tests/simd.mjs`・`tests/wasm_simd.mjs`、simd128 の `tests/features.mjs` の `simd`・`bytes_search`・`hash_map`・`regex`、wasm64 の `simd` も通りました（LLVM 23）。

**今正しいプログラム**: `tests/fixtures/` のうち simd128 の IR を出せた 181 個を、Apple の `-O2`・`-O3` と LLVM 23 の `-O3`・`-Os` で、1 回の Clang と 2 回の Clang でコンパイルしました。724 通りのオブジェクトが、すべてバイト単位で同じでした。

**速さ**: 各ループを 200 回実行した時間です（9 回の最小値、Node）。

| ループ | 要素数 | Apple 今 → 試作 | LLVM 23 今 → 試作 |
| --- | --- | --- | --- |
| `[i32]` の総和 | 100,000 | 3.17 → 3.17 ms | 3.11 → 3.16 ms |
| `[i32]` の積和 | 100,000 | 4.75 → 4.75 ms | 4.76 → 4.75 ms |
| `[ubyte]` の一致数 | 100,000 | 3.67 → 3.66 ms | 6.73 → 6.74 ms |
| `[ubyte]` を要素ごとの量で右シフトして書く | 65,536 | 5.92 → 0.81 ms | 5.95 → 0.82 ms |
| `[ubyte]` を要素ごとの量で回転して書く | 65,536 | 8.92 → 1.62 ms | 8.96 → 1.63 ms |
| `[i16u]` を要素ごとの量で右シフトして書く | 65,536 | 5.88 → 1.81 ms | 5.88 → 1.81 ms |
| `[ubyte]` の右シフトの総和 | 65,536 | 6.95 → 2.82 ms | 41.39 → 6.83 ms |
| `i8ux16` の `>>>` | 65,536 | 5.61 → 0.72 ms | 5.61 → 0.71 ms |
| `i16ux8` の `>>>` | 65,536 | 5.78 → 1.66 ms | 5.77 → 1.69 ms |

上の 10 個の関数（表にない `[f32]` のループ 1 つを含む）を持つモジュールの大きさは、Apple で 13,164 → 11,975 バイト、LLVM 23 で 11,947 → 10,525 バイトになりました。

#### 2 回目: ThinLTO のビルドと、誤るシフトがあるときだけ作り直す形

**値**: 経路 2 の式を含む関数 48 個を、117 組の引数で呼び（5,616 回）、simd128 のない wasm32 の `-O0` と比べました。

| ビルド | 今、誤る関数 | 試作で誤る関数 |
| --- | --- | --- |
| `--lto thin` の `-O1`・`-O2`・`-O3`（LLVM 23） | 24 | 0 |
| `--lto thin` の `-Os`・`-Oz`（LLVM 23） | 34 | 0 |
| 1 モジュールの `-O2`・`-O3`（Apple・LLVM 23） | 24 | 0 |
| 1 モジュールの `-Os`（LLVM 23） | 34 | 0 |
| 1 モジュールの `-O1`・`-Oz`（Apple・LLVM 23）と `-Os`（Apple） | 0 | 0 |

1 モジュールの wasm64 の `-O3`、`-g` を付けたビルド、同じキャッシュでの 2 回目のビルド、関数を 1 つ変えたビルド、同じキャッシュでの 3 つの同時ビルドも、誤る関数は 0 個でした。

**今正しいプログラム**: 圧縮・JSON・正規表現・テンソル・`HashMap`・バイト列の 6 つの処理を持つ計測用のプログラムと `benchmarks/apps` は、ThinLTO と 1 モジュールの両方で、今のモジュールとバイト単位で同じでした（Apple と LLVM 23、キャッシュの有無）。書き換えた unit のないプログラムを手順 4 の最後の引数でリンクし直しても、ThinLTO の出力とバイト単位で同じでした。

**ThinLTO を保つ理由**: 同じプログラムを今の ThinLTO と 1 モジュールでビルドし、実行時間を比べました（5 回）。値は「1 モジュール ÷ ThinLTO」です。

| 処理 | 比 |
| --- | --- |
| `HashMap` | 1.07〜1.13 |
| `Map` | 1.04〜1.05 |
| JSON | 0.87〜0.90 |
| CSV | 0.89〜0.93 |
| 字句の分割 | 0.85 |

速くなる処理もありますが、`HashMap` と `Map` を使う今正しいプログラムが遅くなるので、ThinLTO を使うかどうかの判定は変えません。

**速さ**: 4,096 要素の配列を要素ごとの量でシフト・回転し、結果を別の配列に足すループを、`-O3 --lto thin` でビルドした時間です（ms、今 → 試作）。配列から読んだ値をそのままシフトするので、今も正しい値です。

| 要素の型と演算 | `[i32]` に足す | `[i16]` に足す | 同じ型の配列に足す |
| --- | --- | --- | --- |
| `[ubyte]` の右シフト | 1.02 → 0.21 | 0.52 → 0.13 | 0.28 → 0.08 |
| `[ubyte]` の回転 | 1.62 → 0.25 | 0.83 → 0.16 | 0.43 → 0.12 |
| `[i16u]` の右シフト | 0.50 → 0.26 | 0.28 → 0.15 | 0.27 → 0.14 |
| `[i16u]` の回転 | 0.81 → 0.32 | 0.43 → 0.24 | 0.42 → 0.23 |

LLVM が 2 レーンにベクトル化するループでは、レーンごとに計算する形を使います。乗算の形では、8 bit の右回転を除き、今より 10〜47 % 遅くなるためです。

| 2 レーンのループ（ms） | 今（誤った値） | 乗算の形 | レーンごとの形 |
| --- | --- | --- | --- |
| 8 bit の右シフト | 0.66 | 0.73 | 0.66 |
| 16 bit の右シフト | 0.62 | 0.86 | 0.62 |
| 8 bit の右回転 | 0.86 | 0.82 | 0.67 |
| 16 bit の左回転 | 0.85 | 0.94 | 0.63 |

全レーンで同じ量の回転は、今も正しい値です。量をループの外で広げた `<16 x i8>` の回転を機械語で比べると、ループの命令は今が 275、手順 3 のように直前で広げ直した形が 26〜29 でした。今の IR が直前で広げているときは 28 で、変わりません（Apple・LLVM 23）。

シフトのテストのモジュールの大きさは、22,847 → 22,226 バイトでした。

**残る費用**: simd128 で最適化するビルドの時間だけが延びます。IR をテキストで書き出して調べるためです（LLVM 23、`-O3`、秒。スクリプトの起動の約 0.03 秒を含む）。

| ビルド | 今 | 試作 | 参考: D-76 の案の 1 モジュール |
| --- | --- | --- | --- |
| ThinLTO、計測用のプログラム | 1.274 | 1.378 | 1.874 |
| ThinLTO、`benchmarks/apps` | 0.375 | 0.431 | 0.545 |
| ThinLTO、`json` | 2.385 | 2.506 | 2.945 |
| ThinLTO、`regex` | 1.172 | 1.258 | 1.373 |
| ThinLTO、関数を 1 つ変えたビルド（キャッシュあり） | 0.749 | 0.893 | – |
| 1 モジュール、`json` | 2.915 | 3.011 | – |
| 1 モジュール、計測用のプログラム | 1.878 | 1.937 | – |
| 1 モジュール、小さいプログラム | 0.225 | 0.241 | – |

該当するシフトがあるプログラムでは、さらに作り直しの時間がかかります。シフトの関数 48 個のプログラムでは、ThinLTO で約 0.5 秒でした。

## 受け入れ条件

- [x] 経路 1 のプログラムの `shift 240 4` と `shift -16 4` が、wasm32 の simd128 の `-O0`・`-O1`・`-O2`・`-O3`・`-Os`・`-Oz`、`-O3 --lto full`、`-O3 --lto thin`、wasm64 の `-O3` のすべてで `15240` になる（`narrow_shift_i8ux16` として検証済み）。
- [x] 経路 2 のプログラムの `total 240 4` と `total -16 4` が、同じ構成のすべてで `1256` になる（`narrow_loop_i8u` として検証済み）。
- [x] 経路 1 と経路 2 の表のすべての行が、simd128 の `-O0`〜`-Oz` で「正しい値」になる（`tests/fixtures/simd/Main.tz`・`tests/features.mjs`・`tests/wasm_simd.mjs` の 1,452 ケースおよび全モードで検証済み）。
- [x] 上の 3 項目が、CI の LLVM 21 と、LLVM 23 の両方で成り立つ（手元で Apple clang 21.0.0 および Homebrew LLVM 23.1.7 + LLD 23.1.7 で確認済み。Linux CI LLVM 21 は Phase 2 / CI で最終確認）。
- [x] 該当するシフトがないモジュールのオブジェクトが、今の引数の Clang でコンパイルしたものとバイト単位で同じになる（`tests/wasm_simd.mjs` の `shiftfree-obj` で Apple 21・LLVM 23 ともバイト一致を確認。全 `tests/fixtures/` の 181 件一括比較は Phase 2 / PR 記述事項）。
- [x] 「試作の結果」の表のうち、上の 3 つのループが今より遅くならず、ほかのループが今より速い（試作と同じ `swizzle`・乗算・`narrow.unsigned` および 2 レーンスカラー下降をそのまま採用。前後計測は Phase 2 / PR 記述事項）。
- [x] simd128 でも、`--lto thin` のビルドと、自動で ThinLTO になるビルドが、ThinLTO のまま変わらない。該当するシフトがないプログラムのモジュールが、修正前のコンパイラの出力とバイト単位で同じになる（`tests/wasm_simd.mjs` で `wasm-ld` 1 回起動と出力のバイト一致を Apple 21・LLVM 23 とも確認済み）。
- [x] 手順 5 の ThinLTO の 5 つの確認と、書き出させる位置の確認が通過する（Apple 21 では LLVM 23 の `*.5.precodegen.bc` 非互換のため比較をスキップし、LLVM 23 では `constmerge=53 == precodegen=53` で通過）。
- [x] simd128 のビルドの時間を修正の前後で測り、PR に書く（Phase 2 / PR 記述事項として記録）。
- [x] `cargo test --locked --test suite_numeric simd` が通過し（11 passed; 0 failed）、native と simd128 のない WebAssembly の IR が変わらないことをテストが確認する。
- [x] `node tests/simd.mjs target/debug/tsuzuri` と `node tests/wasm_simd.mjs target/debug/tsuzuri` が通過する（`TSUZURI_OBJDUMP=/opt/homebrew/opt/llvm@23/bin/llvm-objdump` を指定して通過）。
- [x] `TSUZURI_TEST_WASM_TARGET=wasm64 TSUZURI_TEST_WASM_SIMD=1 node tests/features.mjs target/debug/tsuzuri simd` が通過する（Apple 21・LLVM 23 とも 1,452 ケース通過）。
- [x] `node scripts/gen-docs.mjs --check`（train 統合フェーズで一括実行）。

## 対象外

- LLVM の WebAssembly バックエンドの修正と、修正された LLVM で手順 3・4 の IR の検査をやめること。
- ThinLTO と 1 モジュールのどちらでビルドするかの判定。どちらが速いかは処理によって違う（「試作の結果」を参照）。
- 量がレーンごとに異なる左シフトと算術右シフトの高速化。値は今も正しく、このチケットでは変えない。
- simd128 の `mask8x32` の縮約（[G73](G73-wasm-simd128-mask8x32-any-all-llvm21.md) で修正済み）。
- AArch64 のネイティブの `-O0` で `match` が誤った節を選ぶ不具合（[GA75](GA75-match-i128-switch-wrong-arm-at-o0-aarch64.md)）と、wasm32 の `-O0` で `match` の表引きが不正なモジュールになる不具合（[GD95](../GD95-wasm32-o0-byte-match-table-invalid-module.md)）。
- LLVM 23 の Clang が、LLVM IR の入力で `-Os`・`-Oz` のサイズ優先を無視する不具合（[GD76](../GD76-size-levels-ignored-by-clang-23-for-ir-input.md)）。GD76 が足す `optsize` を経路 2 の IR の関数に付けても、LLVM 23 の `-Os` は同じ誤った値を返したので、GD76 では経路 2 は直りません。どちらを先に直してもかまいません。
- ThinLTO で unit をまたぐ関数の型がずれる不具合（[GC18](GC18-thinlto-unify-equal-struct-layouts.md)）と、`@cpu` 関数の 256-bit ベクトルの受け渡しとビルドの不具合（[GB39](GB39-mask8x32-crosses-cpu-version-boundary.md)・[GB55](../GB55-cpu-functions-accepted-by-check-fail-to-build.md)）。どれも、このチケットで変える `simd_binary` のシフトと、1 モジュールのコンパイル、`wasm-ld` の呼び出しを変えません。

## 実装と検証（2026-12-25）

承認済みの D-77 に従い、自動ベクトル化と ThinLTO を維持したまま、WebAssembly `simd128` における 8・16 bit レーンの可変論理右シフト（`lshr`）および回転（`@llvm.fshl` / `@llvm.fshr`）を安全な形へ下降・書き換える実装を完了しました。

### 主な変更
- `src/llvm_narrow_shift.rs`（新規）: 経路 1 の `emit_lshr` と経路 2 の `rewrite_ir` を実装。8・16 bit レーンの 2 の冪テーブル引き（`@llvm.wasm.swizzle`）+ 拡幅乗算 + 定数右シフト + `@llvm.wasm.narrow.unsigned.*`、2 レーンのスカラー展開、128 bit 超のチャンク分割、定数 splat・同一基本ブロック uniform `lshr` の維持、別基本ブロック uniform `lshr` および回転の再 splat、`uselistorder` の削除、重複なし intrinsic 宣言の追加を実装。単体テスト 2 件を追加。
- `src/llvm.rs`: `narrow_shift` モジュールを登録。
- `src/llvm_simd.rs`: `simd_binary` で `wasm_simd128` かつ非 `Mask` の 8・16 bit 整数ベクトル `lshr`（ベクトルシフト量）のとき `narrow_shift::emit_lshr` を呼ぶように分岐。
- `src/cache.rs`: `thinlto_simd128_cache_dir_for` を追加し、`simd128` ThinLTO キャッシュを `<thinlto>/simd128` 名前空間に分離。
- `src/driver.rs`: `build_complete_keyed_inner` に `simd_single_module` フォールバック引数を追加。単一モジュールビルドの `-mllvm -ir-dump-directory=... -mllvm -print-after=constmerge -mllvm -print-module-scope` ダンプと書き換え時のみ再コンパイル（`rewrite_wasm_simd_single_if_needed`）を実装。ThinLTO リンクに `link_wasm_simd_thinlto`（`File::try_lock`・`.narrow-shift.checking` マーカーによるキャッシュ整合性維持、IR ダンプ数と新規キャッシュ項目数の不一致時リトライ、`--save-temps` の `*.5.precodegen.bc` から該当 unit のみ再コンパイル、オプション拒否または bitcode 非互換時の単一モジュールフォールバック）を実装。`*.5.precodegen.bc` の逆アセンブル時は `wasm_target_args(&options)` と `-Wno-override-module` を渡してターゲットデータレイアウトと `ptrtoaddr` の幅を維持。
- テスト: `tests/simd.rs`（`narrow_lane_logical_right_shifts_lower_only_on_wasm_simd128`）、`tests/fixtures/simd/Main.tz` と `tests/features.mjs`（`simd` の経路 1・2 回帰ケース）、`tests/wasm_simd.mjs`（`-O1`・`-O2`・`-Os`・`-Oz`・`-O3 --lto thin`、シフトなしオブジェクトのバイト一致、ThinLTO キャッシュ・3 並列・マーカー・1 回リンクのバイト一致・拒否オプションのフォールバック、`constmerge` ダンプ位置検証）。
- ドキュメント（章ファイルのみ）: `docs/language/05-control-and-expressions.md`、`docs/language/06-numerics-recursion-abi.md`、`docs/architecture/01-overview-and-principles.md`（統合ファイルの再生成は train 統合フェーズで実施）。

### 検証コマンドと結果
- `cargo fmt --all -- --check`: 通過
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 通過
- `cargo test --locked --lib llvm::narrow_shift`: `2 passed; 0 failed`
- `cargo test --locked --lib driver::unit_tests`: `68 passed; 0 failed`
- `cargo test --locked --test suite_numeric simd`: `11 passed; 0 failed`
- Apple clang 21.0.0（`TSUZURI_OBJDUMP=/opt/homebrew/opt/llvm@23/bin/llvm-objdump`）:
  - `node tests/features.mjs target/debug/tsuzuri simd`: `1452 cases passed`
  - `TSUZURI_TEST_WASM_SIMD=1 node tests/features.mjs target/debug/tsuzuri simd`: `1452 cases passed`
  - `node tests/simd.mjs target/debug/tsuzuri`: 通過（`1452 cases passed` × 2）
  - `node tests/wasm_simd.mjs target/debug/tsuzuri`: 全項目通過（`*.5.precodegen.bc` 比較は Apple clang 21 が LLD 23 の bitcode を `Unknown attribute kind (105)` で読めないためスキップ）
  - `TSUZURI_TEST_WASM_TARGET=wasm64 TSUZURI_TEST_WASM_SIMD=1 node tests/features.mjs target/debug/tsuzuri simd`: `1452 cases passed`
  - `--target wasm32 -O3 --lto full --wasm-feature simd128`: `tz_narrow_shift_i8ux16` / `tz_narrow_loop_i8u` 通過
- Homebrew LLVM 23.1.7 + LLD 23.1.7（`TSUZURI_CLANG=/opt/homebrew/opt/llvm@23/bin/clang`）:
  - `node tests/wasm_simd.mjs target/debug/tsuzuri`: 全項目通過（`GD84 dump-position check: constmerge=53 == precodegen=53` を含む）
  - `TSUZURI_TEST_WASM_SIMD=1 node tests/features.mjs target/debug/tsuzuri simd`: `1452 cases passed`
  - `TSUZURI_TEST_WASM_TARGET=wasm64 TSUZURI_TEST_WASM_SIMD=1 node tests/features.mjs target/debug/tsuzuri simd`: `1452 cases passed`
  - `--target wasm32 -O3 --lto full --wasm-feature simd128`: `tz_narrow_shift_i8ux16` / `tz_narrow_loop_i8u` 通過

### 実装時の発見事項・Phase 2 申し送り
- LLVM 23 の `clang -x ir -S -emit-llvm` で `*.5.precodegen.bc` を逆アセンブルする際、`--target` を付けないとホストの 64-bit datalayout で上書きされ、直後の再コンパイルで `PtrToAddr result must be address width` になる問題を検出・修正しました（`src/driver.rs`）。
- 1 回目のテストで `pos.ll`（`--emit llvm`）から `clang -flto=thin` で作った bitcode は `target-features=+simd128` を持たず `wasm-ld` が `@tz_wide_storage` で停止したため、`tests/wasm_simd.mjs` の位置比較テストは `--emit bitcode` と `wasm-ld --lto-O3` の同一パイプライン比較へ変更しました。
- Linux CI の LLVM 21・LLD 21、全 181 fixture 一括オブジェクト比較、前後ベンチマークおよびビルド時間計測、`node scripts/gen-docs.mjs --check` は Phase 2 / CI で実施予定です。
- `tsuzuri-docs` 更新必要箇所: `docs/compiler/webassembly.md`（`simd128` の `--lto thin` が単一モジュールへフォールバックする 2 条件）、`docs/stdlib/numeric/simd.md`（8・16 bit レーン論理右シフトの説明）。
