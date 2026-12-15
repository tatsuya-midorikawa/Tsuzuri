# GA25: macOS（Arm64）の Apple clang 21 で、`Parallel.*` か spawn（`tzroutine { }` など）をどこか（呼ばれない `def` も含む）に持つプログラムのトップレベルのコードが、spawn に届かずに整数・文字・浮動小数点の値で終わると、`-O1` 以上の実行ファイルが SIGBUS（SP の整列違反）で落ちる（PR36 から、`@main` の表示用の `alloca` が入口の関数の呼び出しの後ろに残る）

| 項目 | 内容 |
| --- | --- |
| ID | GA25 |
| 分類 | 不具合（ネイティブの実行ファイルのクラッシュ。[PR36](../../_perfs/_completed/PR36-callgraph-scoped-tzroutine-boundaries-and-preemption.md) で入った退行で、[TZ02](TZ02-tzroutine-spawn.md) が直した不具合の再発） |
| 優先度 | P0（正しいプログラムが、既定の `-O3` と macOS の既定の Clang（Xcode・Command Line Tools 27.2 の Apple clang 21）で毎回落ちる。Tsuzuri-Reference の最初の章 `docs/overview/introduction.md` の `Parallel` の例が当たる。トップレベルのコードが `Parallel.*` を直接使う形だけでなく、`Matrix.mul_parallel` などの std の関数を使う形と、呼ばれない `def` だけが `Parallel.*` か spawn を持つ形も当たる（「範囲」）。CI はどの job もこの構成で Tsuzuri のプログラムをコンパイルしないので、見つけられない。落ちるのは値を出す前で、誤った値を出すことはない。VSIX の同梱ツールチェーンと Homebrew の LLVM では落ちない） |
| 規模 | S（`src/llvm.rs` の `console_main`・`console_def_main` が `alloca` を `entry:` の直後に出す変更と、`with_stack_probes_for` が probe の属性を付けない関数でも入口のブロックの定数の `alloca` を先頭へ集める変更。検査は `tests/tzroutine.rs` の 2 つ、`src/llvm/tests.rs` の単体テスト 1 つ、`tests/parallel.rs` の E2E 1 つ。文書は `docs/architecture/` の 2 章と `src/llvm.rs` のコメント 2 か所。ランタイムは変えない） |
| 依存 | [PR36](../../_perfs/_completed/PR36-callgraph-scoped-tzroutine-boundaries-and-preemption.md), [TZ02](TZ02-tzroutine-spawn.md) |
| 後続 | – |
| 関連 | [PR42](../../_perfs/_completed/PR42-parallel-reduce-ssa-accumulator-and-inline-sequential-cutoff.md)（n ≤ 512 の逐次カットオフ。定数の n では並列の分岐が消え、入口の関数が小さくなる）, [TZ11](TZ11-parallel-on-scheduler.md)（ネイティブの `Parallel.*` が tzroutine のランタイムで動き、spawn するプログラムと同じく probe が付く）, [E14](E14-trap-boundary.md)（`stack.c` と、SIGBUS を「深い再帰」と推定する `E2005` の文）, [PM12](../../_perfs/_completed/PM12-non-escaping-small-array-stack-promotion.md)・[PM13](../../_perfs/_completed/PM13-tzroutine-static-stack-sizing-and-tiered-pools.md)・[PR27](../../_perfs/_completed/PR27-higher-order-builtin-direct-call-and-stack-env.md)（確かめた。原因ではない）, [GA22](GA22-reference-not-synced-with-ks03-ks06-renames.md)（Tsuzuri-Reference の `Parallel` の例のもう 1 つの失敗 `String.length` の `E1040`）, [GA17](../GA17-macos-xcrun-shim-tool-memo-ignores-selected-clang.md)（Clang を切り替えて比べるときのキャッシュ）, [GA20](GA20-tensorio-docs-use-pre-ks05-open-mmap-names.md)（同じ `docs/architecture/` の 2 章を直す）, [PW00](../../_perfs/_completed/PW00-wave0-measurement-correction-and-rebaseline.md)（Wave 0 の親。D3） |
| 親 | なし（Wave の外。Wave 0 の前に単独の PR で直す） |
| 状態 | done |
| 起票 | 2026-12-15（性能改善計画（改訂 2）の起票中の検証で見つけた既存の問題。HEAD `c4c1db8e`） |
| 承認 | 不要（言語の仕様・既定値・診断・CLI を変えない。生成 IR の `@main` の中の `alloca` の位置と、PR36 の probe の局所化が `alloca` の移動も飛ばす点だけを直す） |
| 影響 | macOS（Arm64）で、ネイティブのコンパイルに Apple clang 21.0.0（`clang-2100.4.1.1`。Command Line Tools 27.2 と Xcode 27.2 の `clang`。`TSUZURI_CLANG` を設定しないときに `PATH` から使う既定の Clang）を使う場合。次の 3 つをすべて満たす Main.tz を `-O1`・`-O2`・`-O3`・`-Os`・`-Oz` でビルドした実行ファイルは、値を出す前に SIGBUS で終わる（終了コード 138。`tsuzuri run`・`tsuzuri script` は `E2005`）。`--lto thin`・`--lto full`・`--cpu native` でも同じ。① 利用者の関数（呼ばれない `def` も含む）か、トップレベルのコードが使う std の関数（`Parallel.sum`・`Parallel.fold`・`Matrix.mul_parallel`、`Linalg`・`Fft`・`Tensor` の一部）が、ネイティブで `Parallel.*` を使うか spawn する（`ConcurrencyTraits::of`、`src/llvm.rs:2651-2656`）。そのうえで、トップレベルのコードは spawn（`tzroutine { }`・`Routine.go`・`Routine.scope` など。`Parallel.*` のヘルパーの tzroutine は数えない）に届かない（届くと `@main` も probe の対象になり、`alloca` が先頭へ移るので落ちない）。② トップレベルのコードの値が、`@main` が大きさ 16 の倍数でない作業領域で表示する型である（整数（`i32`・`i64`・`i128` で実測）、`char`（実測）、浮動小数点（`f32`・`f64` で実測）。`utf8char` と、そのほかの `tz_soft_format` で表示する数値型は同じ経路だが未計測）。`bool`・`string`・配列・`IO`・`def main` は落ちない（実測）。`unit` は表示しないので作業領域を使わない（コードで確かめた）。③ LLVM が入口の関数を `@main` に inline し、表示の前に分岐かループが残る（`Parallel.init n` では n ≤ 64 で inline し、n ≥ 65 ではしなかった。`Array.init 3` の合計で終える形は `-O1` でだけ落ちた。どちらも実測。分岐が残るかどうかで決まることは推定）。`tsuzuri test`・`bench`・`repl`、`--emit shared` の export（IR で確かめた）、WebAssembly、VSIX の同梱ツールチェーン、Homebrew の LLVM の Clang は影響を受けない。Linux・Windows も影響を受けないと推定する（実行は未計測。「範囲」と「Clang と対象」） |
| 手本にする既存実装 | `src/llvm_io.rs:27-30`（IO の入口の `@tsuzuri_main` は `emitter.allocas` を `entry:` の直後に出してから本体を出す）、`src/llvm.rs:2955-2984`（TZ02 が入れた、入口のブロックの定数の `alloca` を先頭へ集める処理。可変長の `alloca` は動かさない）、`src/llvm/emitter_builtins.rs:1129-1140`（`emit_display` は `integer_text` の `alloca` を最初の呼び出しより前に置く）、`tests/tzroutine.rs:534-552`（TZ02 の検査: `@main` の `alloca` がすべて最初の `call` より前にある）、`tests/parallel.rs:234-254`（`tsuzuri run --no-cache` を `-O0`・`-O3` で回す E2E の形）、`src/llvm/tests.rs:669-706`（PR36 の `with_stack_probes_for` の単体テスト） |
| 主な影響ファイル | `src/llvm.rs`, `src/llvm/emitter_builtins.rs`, `src/llvm/tests.rs`, `tests/tzroutine.rs`, `tests/parallel.rs`, `docs/architecture/03-frontend-and-types.md`, `docs/architecture/05-llvm-wasm-and-abi.md`, `docs/architecture.md` |
| 再現 | 「現状」の「再現【実測】」（macOS Arm64 と Apple clang 21.0.0 で毎回。Reference の例の `-O3` の実行ファイルを 20 回実行して 20 回とも終了コード 138、`-O0` は 10 回とも 0。入口の関数が probe の対象でない形は「再現」の 8） |

## 現状

起票時の調査（2026-12-15、HEAD `c4c1db8e`）。条件は次のとおり。

- 機械: macOS 27.2.1（26B131）、Apple M1 Max。ほかの作業と並行して実行した（負荷平均 8〜13）。判定は終了コードと出力だけで行い、時間は測っていない。
- コンパイラー: `target/release/tsuzuri`（`tsuzuri 2026.12.14+stable.1`。HEAD と同じ `src/` から作ったもの）。
- Clang: `TSUZURI_CLANG` は設定していない。`tsuzuri toolchain info` は `TSUZURI_CLANG: path /usr/bin/clang (Apple clang version 21.0.0 (clang-2100.4.1.1))` を出す（Command Line Tools 27.2。Xcode 27.2 の Clang も同じ版）。
- 比べるために、Homebrew の `llvm@21`（21.1.8）・`llvm@22`（22.1.8）・`llvm`（23.1.1）の `clang` と、VSIX の配布物 `vsc/toolchain`（同梱の clang は Homebrew clang 21.1.8）を使った。
- キャッシュは作業ディレクトリの `TSUZURI_CACHE_DIR`。Clang を切り替えるときは別のディレクトリか `--no-cache` にした。
- 起票時のレビューで、入口の関数が probe の対象でないプログラム（「再現」の 8 と「範囲」の p1〜p6）と、`alloca` の大きさごとのローワリング（「再現」の 5）を足した。同じ機械・同じコンパイラーで確かめ直した。

### Wave との関係

- 性能改善の Wave の外の不具合である。Wave 0 のトレインを待たずに、単独の PR で先に直す。
- Wave 0 のトレインを組む時点でまだ `todo` なら、トレインに入れてよい（`node scripts/repo-kb.mjs train` で `--exclude` しない）。その場合、[GA20](GA20-tensorio-docs-use-pre-ks05-open-mmap-names.md) と `docs/architecture/03-frontend-and-types.md`・`docs/architecture/05-llvm-wasm-and-abi.md` が重なるので、同じレーンになる。[PR47](../../_perfs/_completed/PR47-r64-alternating-harmonic-same-machine-ab-and-bisect.md) も、修正が要る場合は `src/llvm.rs` が重なりうる（D3）。

### 再現【実測】

#### 1. Tsuzuri-Reference の例

```sh
R=<Tsuzuri のチェックアウト>; S=<作業ディレクトリ>; T=$R/target/release/tsuzuri
export TSUZURI_CACHE_DIR=$S/cache
mkdir -p $S/intro && cat > $S/intro/Main.tz <<'EOF'
let totals = Parallel.init 3 (\index -> (index + 1) * 7)
Array.sum totals
EOF
$T run $S/intro -O0          # 42
$T run $S/intro -O1          # 下の E2005
$T run $S/intro              # 既定（-O3）も同じ E2005。tsuzuri script も同じ（-O2・-Os・-Oz は build の実行ファイルで 138）
$T build $S/intro -O3 -o $S/prog && $S/prog; echo $?    # 何も出さず 138（128 + SIGBUS）
$T build $S/intro -O0 -o $S/prog0 && $S/prog0; echo $?  # 42 と 0
```

`-O1` 以上の `tsuzuri run` の出力:

```text
Main.tz:1:1: error[E2005]: program terminated with signal: 10 (SIGBUS); the stack was probably exhausted by deep recursion; reduce the recursion depth or use a loop
  1 | let totals = Parallel.init 3 (\index -> (index + 1) * 7)
    | ^
```

- この 2 行は Tsuzuri-Reference の `docs/overview/introduction.md:136-139`（`run=42`）の例そのままである。
- `E2005` の「深い再帰」は推定の文で（`src/driver.rs:8402-8405`）、このプログラムに再帰はない。`stack.c` の `trap: stack overflow` も出ない。

#### 2. 落ちる命令

- `objdump -d --no-show-raw-insn --disassemble-symbols=_main $S/prog` の `-O3` の `_main`（要点だけ）:

```text
bl    _tz_small_free           ; @main に inline された入口の関数の本体の終わり
mov   x9, sp
sub   x8, x9, #0x28            ; 40 バイト。16 の倍数に切り上げていない
sub   sp, sp, #0x1, lsl #12    ; probe のループ（4 KiB ずつ）
...
mov   sp, x8                   ; main+0x98。SP は 16 の倍数 + 8 になる
ldr   xzr, [sp]                ; main+0x9c。ここで落ちる
```

- lldb はこの機械では使えなかった。Developer Mode が無効で、`lldb -b -o run ./prog` は attach できずに止まった（`/bin/echo` でも `Not allowed to attach to process`）。
- 代わりに、macOS のクラッシュレポート（`~/Library/Logs/DiagnosticReports/prog-*.ips`）を読んだ。
  - `-O3`: `"type":"EXC_BAD_ACCESS","signal":"SIGBUS","subtype":"EXC_ARM_SP_ALIGN at 0x000000016bc164c8"`。落ちた位置は `main` + 156（上の `ldr xzr, [sp]`）。
  - `-O1`: 同じく `EXC_ARM_SP_ALIGN at 0x000000016b6b6478`、`main` + 152 の `ldr xzr, [sp]`。SP は `0x16b6b6478` で、16 で割った余りは 8。命令の列（`instructionByteStream`）は上と同じ `mov x9, sp; sub x8, x9, #40; …; mov sp, x8; ldr xzr, [sp]` だった。
- AArch64 は、SP を基底にするメモリアクセスで SP が 16 の倍数でなければ例外にする（SP の整列の検査）。probe の読み込みがそれに当たる。

#### 3. Clang に渡る IR

- `--emit llvm` の出力は `-O0`・`-O1`・`-O3` で同じバイト列（227,350 B）で、`@main` を含まない（コンソールの `@main` は実行ファイルのビルドでだけ足される）。入口の関数 `@tz.fn.Main.$entry` は `"probe-stack"="inline-asm"` を持つ。
- ビルドが Clang に渡す `module.ll` は、`TSUZURI_CLANG` に置いた包みのスクリプトで取り出した。スクリプトは、引数の `.ll` を写してから `/usr/bin/clang` を exec する。

```sh
mkdir -p $S/wrap $S/ir
cat > $S/wrap/clang <<'EOF'
#!/bin/sh
# <作業ディレクトリ> は実際のパスに置き換える
for a in "$@"; do case "$a" in *.ll) cp "$a" <作業ディレクトリ>/ir/ ;; esac; done
exec /usr/bin/clang "$@"
EOF
chmod +x $S/wrap/clang
TSUZURI_CLANG=$S/wrap/clang $T build $S/intro -O1 --no-cache -o $S/prog1
grep -n -A3 '^define i32 @main' $S/ir/module.ll
```

- `-O1`・`-O3` で取り出した `module.ll` の `@main` は同じで、次の形である。`@main` は `"probe-stack"` を持たず、`alloca` は入口の関数の呼び出しの後ろにある。

```llvm
define i32 @main() {
entry:
  %result = call fastcc i64 @tz.fn.Main.$entry()
  %buffer = alloca [40 x i8], align 16
  ...
```

- 同じ `module.ll` の `@tz.fn.Main.$entry` は `"probe-stack"="inline-asm"` を持つ。`Parallel.init 3` の `$entry` は、PR42 の逐次カットオフ（`icmp ule i64 3, 512`）の分岐と逐次の初期化のループを持つ。配列は `@tz.alloc.fast` でヒープに確保する（PM12 のスタックの配列ではない）。
- 呼び出しの後ろに `alloca` を持つ関数を、取り出した IR 全体から探した（入口のブロックで最初の `call` の後ろにある `alloca`、または入口の外の `alloca`）。見つかったのは `@main` だけだった。調べた IR は、この例、`def main :: unit -> i32` の形、`IO` の入口、`tsuzuri test`・`tsuzuri bench` の実行器、`--emit shared` の export 4 つ、`src/runtime/*.ll` のすべてである。
- `def main :: Array<string> -> i32` が `Env.args` も使う形は調べていない。その `@main` は `%slot = alloca %tz.array, align 8` を `call void @tsuzuri_os_set_args` の後ろに置く（コードで確かめた。「原因」の 1）。

#### 4. 最適化の後の IR

- `/usr/bin/clang -x ir -O1 -S -emit-llvm -mmacosx-version-min=12.0 module.ll` の出力で、`@main` は `$entry` を inline している。
- そのうえで、`@main` は `attributes #2 = { "probe-stack"="inline-asm" }` を持つ（呼び出し先から移った）。
- `%buffer = alloca [40 x i8], align 16` は、入口のブロックではなく `"tz.fn.Main.$entry.exit"` のブロックにある（動的な `alloca`）。inline で入口のブロックが呼び出しの位置で分かれ、その後ろの部分に残ったためである。ブロックが 1 つにまとまらないのは、`$entry` の本体がループと確保の分岐を持つためと推定する。

#### 5. Apple clang のローワリング（最小の IR）

```sh
cat > $S/v.ll <<'EOF'
declare void @use(ptr)
define void @v(i64 %n) "probe-stack"="inline-asm" {
entry:
  %buffer = alloca i8, i64 %n, align 16
  call void @use(ptr %buffer)
  ret void
}
EOF
/usr/bin/clang -x ir -O1 -S -target arm64-apple-macosx12.0 $S/v.ll -o -
$(brew --prefix llvm@21)/bin/clang -x ir -O1 -S -target arm64-apple-macosx12.0 $S/v.ll -o -
```

| Clang（`-O1`、`arm64-apple-macosx12.0`） | 大きさの 16 の倍数への切り上げ |
| --- | --- |
| Apple clang 21.0.0 | なし（`mov x8, sp; sub x0, x8, x0`） |
| Homebrew clang 21.1.8・22.1.8・23.1.1 | あり（`add x9, x0, #15; and x9, x9, #0xfffffffffffffff0; sub x0, x8, x9`） |

- Apple clang 21.0.0 でも、次の場合は切り上げる。
  - `"probe-stack"` を外す。
  - `-O0`（GlobalISel）にする。`-O1 -mllvm -global-isel=1` でも切り上げる。
  - target を `aarch64-unknown-linux-gnu` か `x86_64-apple-macosx12.0` にする。
- `arm64-apple-ios15.0` と `arm64e-apple-macosx12.0` では切り上げない。
- 定数の大きさの `alloca` を入口の外に置いた関数でも確かめた。次の関数の `<型>` を変え、`-O1`、`arm64-apple-macosx12.0` でコンパイルした。

```llvm
declare void @use(ptr)
declare i1 @cond()
define void @v() "probe-stack"="inline-asm" {
entry:
  %c = call i1 @cond()
  br i1 %c, label %late, label %done
late:
  %buffer = alloca <型>
  call void @use(ptr %buffer)
  br label %done
done:
  ret void
}
```

| `<型>`（`console_main` での使い道） | Apple clang 21.0.0 | Homebrew clang 21.1.8 |
| --- | --- | --- |
| `[40 x i8], align 16`（整数の表示） | `sub x0, sp, #40` | `sub x0, sp, #48`（22.1.8・23.1.1 も 48） |
| `[4 x i8], align 4`（`char`・`utf8char`） | `sub x0, sp, #4` | `sub x0, sp, #16` |
| `double, align 16`（`f64` の `%slot`） | `sub x0, sp, #8` | `sub x0, sp, #16` |
| `[16 x i8], align 16`、`{ ptr, i64 }, align 8`（`string` の `%result_slot`・`def main` の `%slot` と同じ 16 B） | `sub x0, sp, #16` | `sub x0, sp, #16` |
| `[48 x i8], align 16` | `sub x0, sp, #48` | `sub x0, sp, #48` |
| `[128 x i8], align 16`（`Decimal`・`tz_soft_format` の領域） | `sub x0, sp, #128` | `sub x0, sp, #128` |

- 以上から、Apple clang 21.0.0 の Darwin の Arm64 の SelectionDAG（`-O1` 以上の既定の命令選択）は、probe 付きの動的な `alloca` の大きさを切り上げない。大きさが 16 の倍数なら、切り上げなくても SP は 16 の倍数のままである。LLVM IR としては、Tsuzuri の IR は正しい（`alloca` は `align 16` を求めている）。

#### 6. 手で `alloca` を前へ移すと直る

- 取り出した `-O3` の `module.ll` と C のランタイム（`runtime.c`・`stack.c`・`oslog-darwin.c`）を、ビルドと同じ引数で Apple clang でリンクし直した。終了コードは 138 だった。

```sh
clang -std=c11 -c -fPIC -mmacosx-version-min=12.0 -O3 -pthread -DTZ_STACK_GUARD -DTZ_REPORT_OSLOG -ffunction-sections -fdata-sections runtime.c -o runtime.o
clang -std=c11 -c -O1 -fPIC -mmacosx-version-min=12.0 oslog-darwin.c -o report-darwin.o
clang -x ir -Wno-override-module -Wno-pass-failed -O3 -fPIC -mmacosx-version-min=12.0 module.ll -o prog \
  -lm -Wl,-dead_strip -x none runtime.o -pthread -x c -std=c11 stack.c -DTZ_REPORT_OSLOG -pthread -x none report-darwin.o
```

- `@main` の `%buffer = alloca` を `%result = call` の前へ移しただけの `module.ll` では、42 を出して終了コード 0 になった。`_main` から probe 付きの動的な `alloca`（`ldr xzr, [sp]`）も消えた。`@main` に `"probe-stack"` は足していない。
- レビューでは、`TSUZURI_CLANG` の包みのスクリプトで `@main` の `alloca` を呼び出しの前へ移してから Apple clang に渡し、`-O1`・`-O2`・`-O3`・`-Os`・`-Oz` で 42 を出すことも確かめた。

#### 7. PR36 より前のコンパイラー

- PR36（`d9ed69d6`、2026-12-12）より前の 2026-12-07 に、別の作業ツリーでビルドしたコンパイラー（`tsuzuri 0.1.0`）がある。それでは、同じ例が `-O0`〜`-O3` で 42 を出した。
- そのコンパイラーが Clang に渡す `module.ll` の `@main` は、`define i32 @main() "probe-stack"="inline-asm" {` で始まる。`%buffer = alloca [40 x i8], align 16` が `%result = call i64 @tz.fn.Main.$entry()` の前にある。
- 同じコンパイラーで、「再現」の 8 の p4・p6 も `-O1`・`-O3` で 111 を出した。
- 原因のコミットは、PR36 の差分と、この IR から特定した。コミットを二分探索してビルドし直してはいない。

#### 8. 入口の関数が probe の対象でないプログラム

- p4 では、呼ばれない `def` だけが spawn し、トップレベルのコードは並行の処理に届かない。

```sh
mkdir -p $S/p4 && cat > $S/p4/Main.tz <<'EOF'
def helper :: unit -> i64 = \() ->
    tzroutine { () }
    0

let mut n = 27
let mut steps = 0
while n != 1 do
    n = if n % 2 == 0 then n / 2 else 3 * n + 1
    steps = steps + 1
steps
EOF
$T build $S/p4 -O0 -o $S/p4/prog0 && $S/p4/prog0; echo $?   # 111 と 0
$T build $S/p4 -O1 -o $S/p4/prog1 && $S/p4/prog1; echo $?   # 何も出さず 138（-O2・-O3 も同じ）
$T run $S/p4                                                 # E2005
```

- p6 は、p4 の `helper` の本体を `let t = Parallel.init 3 (\i -> i)` と `Array.sum t` にしたもので、結果は p4 と同じである。p5 は p4 から `helper` を除いたもので、`-O0`〜`-O3` で 111 を出す。
- 「再現」の 3 の包みのスクリプトで取り出した p4 の `-O1` の `module.ll`:
  - `@tz.fn.Main.$entry`（`define internal fastcc i32 @tz.fn.Main.$entry() nounwind {`）と `@main` は `"probe-stack"` を持たない。`helper` は呼ばれないので IR にない。
  - `"probe-stack"="inline-asm"` を持つのは、IR のランタイムの補助関数 6 つ（`@tz.console.write`・`@tz.console.put`・`@tz.integer.pair`・`@tz.integer.digits`・`@tz.integer.sign`・`@tz.integer.format`）である。
  - `@main` は Reference の例と同じく、`%result = call fastcc i32 @tz.fn.Main.$entry()` の後ろに `%buffer = alloca [40 x i8], align 16` を持つ。
- `/usr/bin/clang -x ir -O1 -S -emit-llvm` の後の `@main` は `$entry` を inline し、`attributes #1 = { nofree "probe-stack"="inline-asm" }` を持つ。`%buffer` は `"tz.fn.Main.$entry.exit"` のブロックにある。
- `-O3` の `_main` は `bl _tz.fn.Main.$entry` を持たず、`sub x9, x10, #0x28; …; mov sp, x9; ldr xzr, [sp]` を持つ（Reference の例と同じ形）。
- Reference の例の `module.ll` でも、`$entry` のほかに `@tz.console.write`・`@tz.integer.format`・`@tz.alloc.fast` などの補助関数が `"probe-stack"` を持つ（`"probe-stack"` を持つ `define` は 19 個）。

### 範囲【実測】

Apple clang 21.0.0 で `tsuzuri build -O<n>` してから実行ファイルを直接実行した終了コードを示す（138 は SIGBUS）。「-O0 の出力」は、落ちない場合の出力で、-O1 以上で落ちなかったものも同じ値を出した。

| プログラム（トップレベルの最後の式） | -O0 の出力 | -O1 | -O2 | -O3 |
| --- | --- | --- | --- | --- |
| `Parallel.init 3 (\index -> (index + 1) * 7)` → `Array.sum totals`（Reference の例） | 42 | 138 | 138 | 138 |
| 同じ、`Parallel.init n`（n = 1・2・8・32・64） | – | 138 | 138（n = 64） | 138（n = 64） |
| 同じ、`Parallel.init n`（n = 65・100・128・200・255・256・300・512・513・4096） | 316050（n = 300） | 0 | 0（n = 65・256） | 0（n = 65・256・300） |
| `Parallel.map (\x -> x * 2) (ref [1, 2, 3])` → `Array.sum (ref doubled)` | 12 | 138 | 138 | 138 |
| `Parallel.sum (ref [1, 2, 3])` | 6 | 138 | 0 | 0 |
| `Parallel.reduce 0 (\a b -> a + b) (ref [1, 2, 3])` | 6 | 138 | 0 | 0 |
| `Parallel.fold`（`Monoids.Sum` 10 個）→ `folded.value` | 55 | 138 | 0 | 0 |
| `Parallel.init_with`（Reference の例を `Array.sum (ref sums)` で終える） | 66 | 138 | 0 | 0 |
| `Parallel.for_each_chunk`（Reference の `run=56` の例） | 56 | 0 | 0 | 0 |
| `export def total` が `Parallel.init n` を包み、最後の式が `total 3` | 42 | 138 | 138 | 138 |
| `Parallel.init 3` → `(Array.sum totals) as i32` | 42 | 138 | 138 | 138 |
| `Parallel.init 3` → `(Array.sum totals) as i128` | 42 | – | – | 138 |
| `Parallel.init 3` → `if s > 0 then 'y' else 'n'`（`char`） | y | 138 | 138 | 138 |
| `Parallel.init 3`（要素が `f64`）→ `Array.sum totals` | 42 | 138 | 138 | 138 |
| `Parallel.init 3`（要素が `f32`）→ `Array.sum totals` | 42 | – | – | 138 |
| `Parallel.init 3` → `Array.len totals` | 3 | 138 | 138 | 138 |
| `Parallel.init 3` → `Array.sum totals > 0`（`bool`） | true | 0 | 0 | 0 |
| `Parallel.init 3` → `$"sum={s}"`・`if s > 0 then "y" else "n"`（`string`） | sum=42・y | 0 | 0 | 0 |
| `Parallel.init 3` → `totals`（配列。`Display` で表示） | [7, 14, 21] | 0 | 0 | 0 |
| `Parallel.init 3` → `IO.puts (str (Array.sum totals))`（`IO` の入口） | 42 | 0 | 0 | 0 |
| p4: 呼ばれない `def` が `tzroutine { () }` を持ち、トップレベルは 27 から始める Collatz の `while` の手数で終える（「再現」の 8） | 111 | 138 | 138 | 138 |
| p6: 同じ、呼ばれない `def` が `Parallel.init 3` を使う | 111 | 138 | 138 | 138 |
| p1・p2: 呼ばれない `def` が spawn するか（p1）`Parallel.init 3` を使い（p2）、トップレベルは `Array.init 3 (\index -> (index + 1) * 7)` → `Array.sum totals` | 42 | 138 | 0 | 0 |
| m1: `Matrix.mul_parallel`（4×4 の `f64`）→ `Matrix.rows (ref p)`（std の関数がネイティブで `Parallel.*` を使う） | 4 | 138 | 138 | 138 |
| p5: 並行の処理をどこにも持たない、p4 と同じ `while` | 111 | 0 | 0 | 0 |
| トップレベルのコードが spawn に届く: tzroutine と `Channel`（Reference の `run=30` の例）、または同じものに `Parallel.init 3` を足し、整数で終える | 30・43 | 0 | 0 | 0 |
| 並行の処理のないループの合計で終える | 14 | 0 | 0 | 0 |

- そのほかに確かめたこと:
  - `-Os`・`-Oz`、`-O3` の `--lto thin`・`--lto full`・`--cpu native` は、Reference の例で 138。
  - オプションなしの `tsuzuri run`・`tsuzuri script` は `E2005`、オプションなしの `tsuzuri build` の実行ファイルは 138（既定が `-O3` のため）。p4 もオプションなしの `tsuzuri run` で `E2005`。
  - `def main :: unit -> i32 = \_ -> ...` で同じ計算を `(Array.sum totals) as i32` で返す形は、`-O1` で終了コード 42 になり、落ちない。
  - `tsuzuri test`（`test` 宣言の中で同じ計算）は `-O0`・`-O1`・`-O3` で通る。`tsuzuri bench` も通る（`-O1`）。
  - `tsuzuri repl` に `Array.sum (Parallel.init 3 (\index -> (index + 1) * 7))` を渡すと、既定でも `-O3` でも `it: i64 = 42` を出す。
  - レビューでは、m1 を要素の和（`f64`、-O0 で 552）で終える形も、`-O1`〜`-O3` で 138 だった。
- n の境界:
  - n ≤ 64 では、`_main` に `bl _tz.fn.Main.$entry` がない（`$entry` が `@main` に inline されている）。
  - n ≥ 65 では、呼び出しが残る（`alloca` は入口のブロックに残る）。
  - n = 3 も n = 300 も PR42 の逐次の経路（n ≤ 512）を通るので、境界はカットオフではなく inline の判断で決まる。
- Tsuzuri-Reference の `run=` の例のうち `Parallel.` を含む 10 個を、`tsuzuri run <例> -O<n>` で実行した（Reference の `check-docs.mjs` と同じく、出力を前後の空白を除いて比べた）。
  - `-O1`・`-O2`・`-O3` で落ちるのは 2 個。`docs/overview/introduction.md` の 8 番目の例（`:136-139`）が `E2005`（この不具合）で、`docs/stdlib/sync/parallel.md` の最初の例が `E1040`（`String.length` の改名。[GA22](GA22-reference-not-synced-with-ks03-ks06-renames.md) の範囲）である。
  - `-O0` で落ちるのは `parallel.md` の最初の例だけである。
  - レビューでは、並行の処理を使う `run=` の例をすべて `-O1`〜`-O3` で実行した。SIGBUS は introduction の 8 番目の例だけで、ほかの多くは `E1040`（GA22）で止まるので、それらが落ちるかどうかは分からない。
  - 報告では、2026-12-12 の Tsuzuri-Reference の nightly（Linux）はこの例を通した（確かめていない）。

### Clang と対象

| 構成 | 結果 | 根拠 |
| --- | --- | --- |
| macOS Arm64、Apple clang 21.0.0（既定の `PATH` の `clang`） | 落ちる | 実測（上の「再現」と「範囲」） |
| macOS Arm64、`TSUZURI_CLANG` に Homebrew の clang 21.1.8・22.1.8・23.1.1 | `-O1`・`-O3` で 42 | 実測。21.1.8 の `-O1` の `_main` は、同じく `$entry` を inline した probe 付きの動的な `alloca` を持つが、`sub x8, x9, #0x30`（48）に切り上げる。レビューでは、21.1.8 で p4 も `-O1`・`-O3` で通った |
| macOS Arm64、VSIX の配布物 `vsc/toolchain`（同梱の clang 21.1.8） | `-O1`・`-O3` で 42 | 実測 |
| Linux x86-64・AArch64（gnu） | 実行は未計測。落ちないと推定 | 配布物の launcher で cross build した ELF の `main` の機械語を見た（実測）。どちらも `$entry` を inline した probe 付きの動的な `alloca` を持つが、x86-64 は `subq $0x30, %r14`、AArch64 は `sub x8, x9, #0x30` で 48 に切り上げる。Clang に渡る `@main` の IR は macOS と同じ形（呼び出しの後ろの `alloca`）。Docker の daemon が動いておらず、実行していない |
| Windows | 未計測。落ちないと推定 | Windows には `"probe-stack"` を付けない（`src/llvm.rs:2826`）。`@main` へ移る属性がなく、残る動的な `alloca` は通常のローワリング（大きさを切り上げる）になる |
| WebAssembly | 影響なし | トップレベルの値で終わるプログラムは WebAssembly のモジュールにできない（`E2004`、実測）。`Parallel.*` だけを使う wasm32 の IR は `"probe-stack"` を 1 つも持たない（実測） |

- Apple の target のうち、Tsuzuri が支えるのは `aarch64-apple-darwin` だけである（`tsuzuri build --help` の TRIPLE の一覧に Intel の macOS はない）。
- Apple clang のほかの版（Xcode 16 の Apple clang 17 など）は未計測である。

### テストと CI の現状

- TZ02 の検査は `tests/tzroutine.rs:534-552`（`probes_the_stack_only_when_the_program_spawns` の後半）にある。
  - この検査は、spawn するプログラム（`tzroutine { () }\n42\n`）の `@main` だけを見る。
  - その `@main` は PR36 の後も probe の対象である（入口が spawn に届く）。そのため `alloca` の移動も残り、検査は通る。
  - 入口が spawn に届かないプログラムの `@main` を見る検査はない。
- PR36 の単体テスト `src/llvm/tests.rs:669-706` は、見出しの属性だけを見て、`alloca` の位置を見ない。
- PR36 は Windows x64 で検証した（PR36 のチケットの「実装と検証」）。Windows は `"probe-stack"` を付けないので、この経路を通らない。
- CI は、どの job も Apple clang で Tsuzuri のプログラムをコンパイルしない。
  - `ci.yml` は Linux（`ubuntu-24.04`）だけで走り、`/usr/lib/llvm-21`（`ci.yml:104`・`:192`）を使う。
  - `targets.yml` の macOS の job は、各 step で `export TSUZURI_CLANG="$LLVM_PREFIX/bin/clang"`（Homebrew の `llvm@21`）にする。darwin-arm64 の Rust のテストも同じ（`targets.yml:743-751`）。`targets.yml` は、`main` へのマージの後か、`ci:targets`・`ci:full` のラベルを付けた PR でだけ走る。
  - どちらの Clang も大きさを切り上げるので、修正の前でも E2E は通る。
- `tests/features.mjs` の `parallel` などの E2E は、`export def` を呼ぶ形（ライブラリ）で、`@main` の表示の経路を通らない。
- `tests/tzroutine_wasm.mjs`（`ci.yml:243`）は、wasm32 の `--wasm-feature jspi` の spawn するモジュールを `-O0`・`-O3` で作って走らせる。WebAssembly で `with_stack_probes_for` が走るのは spawn するモジュールだけなので（`Parallel.*` は数えない。`src/llvm.rs:2809`）、既定案 B の WebAssembly の経路を通るのはこの suite である。`tests/features.mjs` の `parallel` の WebAssembly は通らない。
- `node tests/codegen_units.mjs` は `ci.yml` になく、マージの後の `targets.yml:631`・`windows.yml:361` で走る。

### 文書との食い違い

- `docs/architecture/03-frontend-and-types.md:464` は、spawn するか `Parallel.*` に届くプログラムでは「`with_stack_probes` がすべての `define` に `"probe-stack"="inline-asm"` を付け」「入口のブロックの定数の `alloca` をブロックの先頭へ集めます」と書く。
  - PR36 の後は、probe の対象でない `@main`・`tsuzuri_main`・`tsuzuri_test_run`・`tsuzuri_bench_sample`・`tz_<名前>`・ソースの関数には属性を付けず、`alloca` も集めない。
  - 常に属性を持つ IR のランタイムの補助関数が、inline された先の関数へ `"probe-stack"` を移すことも書いていない。
  - 同じ段落の「AArch64 の probe 付きのローワリングで SP の 16 バイトの整列が崩れる」は、上の実測では Apple clang 21.0.0 の Darwin のローワリングに限られる。
  - 同じ段落の条件「ネイティブのプログラムが `Parallel.*` に届くとき（`scheduler_parallel`…）」と、`src/llvm.rs:8713` の `scheduler_parallel` のコメント（`a function that the program reaches calls Parallel.*`）は、到達する関数だけを数えるように読める。コード（`scheduler_parallel`・`ConcurrencyTraits::of`）は、利用者の関数を呼ばれなくても数える（「原因」の 4）。
- `docs/architecture/05-llvm-wasm-and-abi.md:226` は PR36 の局所化と、共有ランタイム補助関数にも probe を付けることを書く。しかし、`alloca` の移動が一緒に外れることと、補助関数が inline された先へ `"probe-stack"` を移すことを書かない。
- `docs/architecture/05-llvm-wasm-and-abi.md:98` は「スロットを持つ局所変数…およびスタック上のリテラル領域は、必ず関数のエントリーブロックに配置されます」と書く。`console_main` の表示用の領域は入口のブロックにあるが、呼び出しの後ろにあるので、inline の後は入口の外へ出る。既定案 A の後は、記述どおりになる。

## 原因

1. **`@main` が表示用の `alloca` を入口の関数の呼び出しの後ろに置く【実測】。**
   - `console_main`（`src/llvm.rs:10417`）は、トップレベルの値を表示する `@main` を次の順に出す。
     - `entry:`
     - spawn に届くときの `tsuzuri_tz_scope_enter`、Objective-C の pool の push
     - `%result = call fastcc … @tz.fn.Main.$entry()`（`:10479`）
     - 表示の処理
   - 表示の処理は、作業領域の `alloca` から始まる。
     - 整数: `integer_text`（`src/llvm/emitter_builtins.rs:1001`）の `%buffer = alloca [40 x i8], align 16`（`:1015`）。幅によらず 40 B である。`src/llvm.rs:10551` から呼ぶ。
     - `char`・`utf8char`: `%buffer = alloca [4 x i8], align 4`（`:10492`）。
     - そのほかの数値（`f64` など）: `%slot = alloca <型>, align 16` と `%buffer = alloca [128 x i8], align 16`（`:10605`）。
     - 大きさが 16 の倍数の領域も、同じく呼び出しの後ろにある。`string` の SSO の `%result_slot`（`:10513`。`%tz.string` は `{ ptr, i64 }` の 16 B）、`Decimal` の `[128 x i8]`（`:10557`）、固定小数点の `[64 x i8]`（`:10575`）、有理数の `[96 x i8]`（`:10599`）である。これらは動的になっても SP の整列を崩さない。16・48・128 B と `{ ptr, i64 }` は命令の水準で確かめた（「再現」の 5）。64・96 B は同じ形と推定する。どれも実行はしていない。
   - `def main` の `@main`（`console_def_main`、`src/llvm.rs:10305`）も、`def main :: Array<string> -> i32` が `Env.args` などで引数を読むか（`uses_args`、`src/llvm.rs:3945`）spawn に届くとき、`%slot = alloca %tz.array, align 8`（`:10322`）を `call void @tsuzuri_os_set_args`（`:10316`）か `tsuzuri_tz_scope_enter` の後ろに置く（`:10357`。コードで確かめた）。`%tz.array` は 16 B なので、動的になっても SP はずれない（上と同じ命令の水準の実測）。spawn に届くときは `@main` が probe の対象なので、TZ02 の移動が先頭へ移す。
   - トップレベルの値の型は `entry_result`（`src/check/ffi_objc_com.rs:740`）が決める。スカラー・`string`・`IO` はそのまま `$entry` の結果になり、`@main` が表示する。`IO` で終える形は `@main` が `@tsuzuri_main` を呼ぶだけで、`@tsuzuri_main` は `alloca` を先頭に置く（`src/llvm_io.rs:27-30`）ので落ちない。
2. **TZ02 は、この形を probe の pass で直していた【実測】。**
   - TZ02（`83c36e1d`）は、spawn するプログラムの `-O3` で同じ SIGBUS を見つけた（TZ02 のチケットのレビューの (5)）。
   - そして、`with_stack_probes` が `"probe-stack"` を付ける `define` ごとに、入口のブロックの定数の `alloca` を先頭へ集めるようにした（`src/llvm.rs:2955-2984`）。
3. **PR36 の局所化が、属性と一緒に `alloca` の移動も飛ばす【実測】。**
   - PR36（`d9ed69d6`、2026-12-12）は `with_stack_probes_for`（`src/llvm.rs:2913`）に局所化を入れた。
   - 境界（`main`・`tsuzuri_main`・`tsuzuri_test_run`・`tsuzuri_bench_sample`）・ソースの関数・export のうち、probe の対象（`probe_ir_targets`）にないものは、見出しの行をそのまま書いて `continue` する（`:2939-2948`）。
   - この `continue` は、属性を付けないだけでなく、その後ろの `alloca` の移動（`:2955-2984`）も飛ばす。
4. **`@main` は、inline した呼び出し先から `"probe-stack"` を受け継ぐ。入口が spawn に届かないと、`@main` 自身は probe の対象でなく、`alloca` も呼び出しの後ろに残る【実測】。**
   - `with_stack_probes_for` が走るかどうかは、プログラム全体で決まる。`ConcurrencyTraits::of`（`src/llvm.rs:2651-2656`）は、利用者の関数をすべて（呼ばれない `def` も）見て、std の関数は到達するものだけを見る。そのどれかが spawn するか、ネイティブで `Parallel.*` を使えば、`spawning` が真になる（`:2809`）。
   - `with_stack_probes_for` は、境界・ソースの関数・export でない IR のランタイムの補助関数には、必ず `"probe-stack"` を付ける（`:2939-2948` の局所化の外）。`@main` が表示に呼ぶ `@tz.integer.format`・`@tz.console.write` や、入口の関数が呼ぶ `@tz.alloc.fast` もそれに当たる。
   - LLVM がこれらを `@main` に inline すると、`@main` は `"probe-stack"` を受け継ぐ。したがって、`@main` が属性を持つかどうかは、入口の関数が probe の対象かどうかによらない。呼ばれない `def` だけが spawn する p4 では、`module.ll` の `$entry` と `@main` は属性を持たず、補助関数 6 つが持つ。最適化の後の `@main` は持つ（「再現」の 8）。
   - Reference の例では、入口の関数も probe の対象である。入口の関数はネイティブで `Parallel.*` に届くので scope の根になり（`needs_scope`、`src/llvm_concurrency.rs:1923-1924`・`:1941-1947`）、`"probe-stack"` を持つ。これは上の場合の 1 つである。
   - `@main` が probe の対象になるのは、入口が spawn に届くときだけである（`src/llvm_concurrency.rs:132` の `bare == "main" && self.entry_reaches_spawn`、`:1938-1940`）。`console_main` が scope を開くのも同じ条件である（`src/llvm.rs:4031` が `entry_reaches_spawn` を渡す）。
   - したがって、トップレベルのコードが spawn に届くプログラムでは、`@main` も対象なので TZ02 の移動が効く。並行の処理をどこにも持たないプログラムでは、どの関数にも `"probe-stack"` がない。どちらも落ちない（p5 と「範囲」の spawn に届く行）。
5. **LLVM の inline が、`@main` を probe 付きの動的な `alloca` を持つ関数にする【実測】。**
   - `-O1` 以上で LLVM が `$entry` を `@main` に inline すると、入口のブロックが呼び出しの位置で分かれる。呼び出しの後ろの `alloca` は後ろの部分（`tz.fn.Main.$entry.exit`）へ移り、動的な `alloca` になる（Reference の例と p4 の最適化の後の IR で確かめた）。
   - 同じ `@main` は、4 のとおり `"probe-stack"` を受け継いでいる。受け継ぐことは最適化の後の IR で確かめた。LLVM の中の処理は `AttributeFuncs::mergeAttributesForInlining`（`adjustCallerStackProbes`）と推定する。
   - inline の後に分岐やループが残らなければ、ブロックは 1 つにまとまり、`alloca` は入口のブロックに戻ると推定する。`Array.init 3` の合計で終える p1・p2 が `-O2`・`-O3` で落ちないのは、そのためと推定する（確かめていない）。
6. **Apple clang 21.0.0 が、probe 付きの動的な `alloca` の大きさを切り上げない【実測】。**
   - 最小の IR で確かめた（「再現」の 5）。Homebrew の LLVM 21.1.8・22.1.8・23.1.1 は切り上げる。
   - 40 バイトの領域で SP が 8 ずれ、直後の probe の `ldr xzr, [sp]` が SP の整列の検査に当たって `EXC_ARM_SP_ALIGN`（SIGBUS）になる。`char` の 4 B と `f64` の `%slot` の 8 B も、切り上げずに引く。
   - Apple clang の中のどの処理が原因かは確かめていない（Darwin の probe 付きの `DYNAMIC_STACKALLOC` のローワリングと推定する）。
7. **n の境界は inline の判断で決まる。**
   - `Parallel.init n` の n ≤ 64 では `$entry` が inline され、n ≥ 65 では inline されない（実測）。
   - 境界が 64 なのは、配列の大きさ 8n B が small allocator の上限 512 B 以下になり、確保の速い経路が `$entry` に inline されることと関係すると推定する（確かめていない）。
   - PR42 の逐次カットオフ（`PARALLEL_INLINE_CUTOFF` = 512、`src/llvm_parallel.rs:3`）は、定数の n ≤ 512 で並列の分岐を消して `$entry` を小さくする。しかし n = 65〜512 では落ちないので、直接の原因ではない。
   - TZ11 は、`Parallel.*` だけのプログラムにも probe を付ける理由（条件の 1 つ）である。PM12・PM13・PR27 の変更は関係しない（`$entry` の IR に PM12 のスタックの配列も PM13 の spawn もない。実測）。

## 進め方

1. **回帰テストを先に足し、HEAD で失敗することを確かめる。**
   - `tests/tzroutine.rs` の TZ02 の検査（`:534-552`）を広げる。
     - 対象のプログラムは次のとおり（p4・p5・p6 は「再現」の 8 のもの）。
       - トップレベルが `Parallel.*` に届く形: `let t = Parallel.init 3 (\i -> i)\nArray.sum t\n`（`i64`）。同じ配列で `(Array.sum t) as i32`・`(Array.sum t) as i128`・`if Array.sum t > 0 then 'y' else 'n'`（`char`）。要素を `f64`・`f32` にした `Array.sum t`。
       - 入口の関数が probe の対象でない形: p4（呼ばれない `def` が spawn する）と p6（呼ばれない `def` が `Parallel.init` を使う）。
       - `console_main` の残りの分岐: p6 の `helper` を持ち、最後の式を `u8'y'`（`utf8char`）・`"abc"`（`string`。SSO の `%result_slot`）・`1.5m`（`d64`）・`12.50fx`（`fix64<2>`）・`0.1r`（`r64`）にしたもの。
       - `console_def_main`: `def main :: Array<string> -> i32` が `Env.args` も使う形（`tests/os_api.rs:215-218` の `both`）と、その本体に `tzroutine { () }` を足した形。
       - 今の `tzroutine { () }\n42\n` と、並行の処理をどこにも持たない p5。
     - `llvm::emit(&module, llvm::Entry::Console)` の `@main`（`definition(&console, "main")`）で、`= alloca ` の行がすべて最初の ` call ` の行より前にあることを確かめる。
     - 同じ module を 2 回 emit して、IR が同じであることも確かめる。
     - 修正の前（`c4c1db8e`）では、spawn に届く 2 つ（TZ02 のプログラムと、`tzroutine { () }` を足した `def main`）を除くすべてで失敗することを確かめる。
     - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_concurrency tzroutine::probes_the_stack`
   - 同じファイルに、生成 IR 全体の不変条件の検査を足す。上のプログラムを `Entry::Console` と `Entry::Library` で emit し、`define` ごとに、定数の `alloca` が入口のブロックの最初の `call` より前にあり、入口の外に定数の `alloca` がないことを確かめる。可変長の `alloca`（`, i64 %`・`, i32 %`）は数えない。Windows のホストで動かす場合は、`tests/preemption.rs:997-999` と同じく Linux の `PlatformScope` に入る。
   - `src/llvm/tests.rs` の PR36 の単体テスト（`:669-706`）の隣に、`with_stack_probes_for` の単体テストを足す。
     - 入力: `@main` が probe の対象にない IR（`define i32 @main() {\nentry:\n  %r = call i64 @f()\n  %b = alloca [40 x i8], align 16\n  ...`）。
     - 確かめること: `probe` が真でも偽でも、属性を付けず、`alloca` を `call` の前へ移す。
     - 今の `pr36_stack_probes_skip_non_concurrent_source_and_exports` も、そのまま通ることを確かめる。
   - `tests/parallel.rs` に E2E を足す。
     - 形は `tests/parallel.rs:234-254` と同じ。`tsuzuri run --no-cache` を `-O0`・`-O1`・`-O3` で回す。
     - プログラムは Reference の例（`42`）、`char`（`y`）、`f64`（`42`）、`Parallel.map` の例（`12`）、p4（`111`）、p6（`111`）。
     - この E2E は、CI では修正の前でも通る。Apple clang 21 の macOS では修正の前に失敗する（D2）。
2. **`console_main` と `console_def_main` の `alloca` を `entry:` の直後に出す（既定案 A）。**
   - `console_main`（`src/llvm.rs:10417-10620`）で、型ごとの作業領域の `alloca` を、`{enter}`・`{push}`・`%result = call` より前の `entry:` の直後に出す。
   - 対象は、上の「原因」の 1 にある型ごとの `alloca`（大きさが 16 の倍数のものも含む）である。
   - `console_def_main`（`src/llvm.rs:10305`）の `%slot = alloca %tz.array, align 8`（`:10322`）も `entry:` の直後に出す。`call void @tsuzuri_os_set_args` と `call void @tsuzuri_arguments(i32 %argc, ptr %argv, ptr %slot)` の順と行の文字列は変えない（「落とし穴」）。
   - `integer_text`（`src/llvm/emitter_builtins.rs:1001-1025`）は `emit_display`（`:1136`）と共有している。`alloca` の行と本体を分けて呼べるようにし、`emit_display` の出力はバイト単位で変えない。
3. **`with_stack_probes_for` で、`alloca` の移動を属性と切り離す（既定案 B）。**
   - `src/llvm.rs:2945-2948` の `continue` をやめる。probe の対象でない関数は、見出しの行をそのまま書いたうえで、`:2955-2984` の移動を通す。
   - 属性は今までどおり付けない。PR36 の局所化の範囲は変えない。
   - probe の対象でない関数は、どの target でも属性を付けずに移動だけを通す。Windows（`probe` が偽）では、probe の対象の関数も今までどおり移動だけである。WebAssembly（`probe` は真。`:2826`）で `with_stack_probes_for` が走るのは spawn するモジュールだけで（`:2809`。`Parallel.*` は数えない）、その経路は `node tests/tzroutine_wasm.mjs` が通る。
   - `:2955-2957` のコメントは、実測に合わせて直す。動的な `alloca` の大きさを切り上げないのは Apple clang 21.0.0 の Darwin のローワリングであること、PR36 の後も属性と独立に移すこと、常に属性を持つ補助関数が inline された先へ属性を移すことを書く。
4. **確かめる。**
   - T0・T1 として、次を回す。
     - `cargo fmt --all -- --check`
     - `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`
     - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_concurrency`（`tzroutine`・`parallel`・`preemption`）
     - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ffi`（PR36 の `host_abi`、`@main` の並びを見る `objc_pools`）
     - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib os_api` と `node scripts/slot.mjs -- cargo nextest run --locked --test suite_frontend modules`（`def main` の `@main` の呼び出しの順と行）
     - `node scripts/slot.mjs -- cargo nextest run --locked --lib -E 'test(/llvm::/)'`
   - native と WebAssembly の `-O0`・`-O3`、IR の決定性として、次を回す。
     - `node scripts/slot.mjs -- cargo build`
     - `node scripts/slot.mjs -- node tests/features.mjs target/debug/tsuzuri parallel`（native と WebAssembly）
     - `node scripts/slot.mjs -- node tests/features.mjs target/debug/tsuzuri parallel_scheduler`
     - `node scripts/slot.mjs -- node tests/features.mjs target/debug/tsuzuri tzroutine`
     - `node scripts/slot.mjs -- node tests/tzroutine.mjs target/debug/tsuzuri`（`tests/fixtures/preemption` は `Array<string>` を受ける `def main` で spawn する）
     - `node scripts/slot.mjs -- node tests/tzroutine_wasm.mjs target/debug/tsuzuri`（wasm32 の spawn するモジュールを `-O0`・`-O3` で。既定案 B の WebAssembly の経路）
     - `node scripts/slot.mjs -- node tests/codegen_units.mjs target/debug/tsuzuri`（PB07 の分割。PR36 の到達のフラグと単位のキー。`ci.yml` にないのでローカルで回す）
   - Apple clang 21 の macOS で、ローカルで確かめる。`tsuzuri toolchain info` が `TSUZURI_CLANG: path /usr/bin/clang (Apple clang version 21.0.0 …)` を出すことを先に見る。
     - 「範囲」の表で 138 だったプログラムを、新しいコンパイラーで `-O0`〜`-O3`・`-Os`・`-Oz` でビルドして実行する。
     - Reference の例の `-O3` の実行ファイルを 20 回実行する。
     - Tsuzuri-Reference の作業ツリーで `TSUZURI_BIN=<新しいコンパイラー> TSUZURI_REPO=<このリポジトリ> node scripts/check-docs.mjs docs/overview/introduction.md` を走らせる。Reference の `main` では、同じページの 7 番目の例（`:123-128` の `IO.writeln`）が改名の `E1040`（[GA22](GA22-reference-not-synced-with-ks03-ks06-renames.md) の範囲）でも止まるので、GA22 の Reference の PR がマージされる前は、その PR のブランチか、7 番目の例の `IO.writeln` だけを `IO.puts` に直した作業用の写しで走らせる。
   - IR の差を確かめる。修正の前後で、次のプログラムの IR を比べる。native は Clang に渡る `module.ll`（「再現」の 3 の包みのスクリプトで取り出す）、WebAssembly は `--emit llvm` の出力を使う。
     - spawn するプログラム（`examples/tzroutines`）
     - `Parallel.*` だけのプログラム（Reference の例）
     - p4
     - 並行の処理のないプログラム（p5）
     - wasm32 の spawn するモジュール（`tsuzuri build tests/fixtures/tzroutine_wasm --target wasm32 --wasm-feature jspi --emit llvm -O3 -o <出力>`）
     - どれも、差は `alloca` の行の位置だけである（属性・呼び出し・ほかの行は変わらない）。spawn するプログラムの `@main` は変わらない（今も移動の後の形）。
   - T2 として、次を回す。
     - `node scripts/slot.mjs -- cargo clippy --workspace --all-targets -- -D warnings`
     - `node scripts/slot.mjs -- cargo nextest run --locked --workspace`
     - `node scripts/gen-docs.mjs --check`
     - `node scripts/check-cli-docs.mjs`
     - `node scripts/check-pr-ready.mjs`
5. **文書と説明を直す。**
   - `docs/architecture/03-frontend-and-types.md:464` の `with_stack_probes` の記述を、次のとおり直す。
     - PR36 の後は、到達する関数・境界・export と、IR のランタイムの補助関数にだけ属性を付けること。
     - 常に属性を持つ補助関数は、inline された先の関数（`@main` など）へ `"probe-stack"` を移すこと。
     - 入口のブロックの定数の `alloca` は、属性によらず、すべての `define` で先頭へ集めること（B）。`console_main`・`console_def_main` は `alloca` を `entry:` の直後に出すこと（A）。
     - 整列が崩れるのは Apple clang 21.0.0 の Darwin のローワリングであること（GA25）。
     - 条件の「ネイティブのプログラムが `Parallel.*` に届くとき」を、コードどおり「利用者の関数（呼ばれないものも含む）か、到達する std の関数がネイティブで `Parallel.*` を使うとき」にすること。
   - `src/llvm.rs:8713` の `scheduler_parallel` のコメントも、利用者の関数は呼ばれなくても数えることに合わせる（`spawns` のコメント `src/llvm.rs:8689-8692` と同じ書き方）。
   - `docs/architecture/05-llvm-wasm-and-abi.md:226` の PR36 の段落に、2 つを足す。`alloca` の移動は局所化の外でも行うこと。共有ランタイム補助関数は inline された先へ `"probe-stack"` を移すこと。
   - `docs/architecture/05-llvm-wasm-and-abi.md:98` は直さない。A の後は、`@main` の表示用の領域も入口のブロックの先頭に置くので、記述どおりになる。
   - `node scripts/gen-docs.mjs` で `docs/architecture.md` を作り直す。
   - `docs/language.md` と Tsuzuri-Reference は変えない。言語の振る舞いは文書どおりに戻るだけで、文書に書いた制限もない。PR の説明にそう書く。
6. **PR を出す。**
   - Wave 0 の前に、このチケットだけの PR にする（D3）。
   - `src/runtime/` を変えないので、`ci:full` は付けない。`ci:targets` も付けない（`targets.yml` の macOS は Homebrew の LLVM 21 で、この不具合を再現しない）。`targets.yml`・`windows.yml` の nextest は、マージの後に走る。
   - `docs/` を変えるので、PR では `docs.yml`（`gen-docs --check`・`check-cli-docs`）も走る。
   - Apple clang 21 のローカルの確認（手順 4）の結果は、PR の説明に書く。

## 受け入れ条件

- [x] 【ローカルだけ。macOS と Apple clang 21.0.0】Reference の例が、新しいコンパイラーの `tsuzuri run` で `-O0`・`-O1`・`-O2`・`-O3`・`-Os`・`-Oz` と既定のすべてで `42` を出す。`build -O3` の実行ファイルは 20 回とも終了コード 0 である。PR の説明に、`tsuzuri toolchain info` の `TSUZURI_CLANG` の行と結果を書く。
- [x] 【ローカルだけ。同じ構成】「範囲」の表で 138 だったプログラムが、`-O1`・`-O2`・`-O3` で `-O0` と同じ値を出して終了コード 0 になる。
  - 対象: `Parallel.map`・`sum`・`reduce`・`fold`・`init_with`、`i32`・`i128`・`char`・`f32`・`f64`・`Array.len`、`export def` の形、n = 1・2・8・32・64、p1・p2・p4・p6、m1。
- [x] 【`ci.yml`（Linux）。マージの後は `targets.yml`・`windows.yml` の nextest でも走る】`tests/tzroutine.rs` の検査が通る。
  - 手順 1 のすべてのプログラムで、`@main` の `alloca` がすべて最初の `call` より前にある。
  - 生成 IR 全体の不変条件の検査が通る。
  - 2 回の emit で IR が同じである。
  - 修正の前の `c4c1db8e` では、spawn に届く 2 つを除くすべてのプログラムで失敗する（ローカルで確かめ、PR の説明に書く）。
- [x] 【`ci.yml`（Linux）。マージの後は `targets.yml`・`windows.yml` の nextest でも走る】`src/llvm/tests.rs` に `with_stack_probes_for` の単体テストを足す。probe の対象にない `@main` に、`probe` が真でも偽でも属性を付けずに、`alloca` を `call` の前へ移すことを確かめる。`pr36_stack_probes_skip_non_concurrent_source_and_exports` も通る。
- [x] 【`ci.yml`（Linux の LLVM 21）。マージの後は `targets.yml` の darwin-arm64（Homebrew の LLVM 21）と `windows.yml` の nextest でも走る】`tests/parallel.rs` の新しい E2E が `-O0`・`-O1`・`-O3` で通る。Apple clang 21 の macOS では、修正の前に失敗し、修正の後に通る（ローカル）。
- [x] 【`ci.yml`】既存の検査が通る。
  - `cargo nextest run`（`rust` の 8 つのスライス。ワークスペース全体）
  - `node tests/features.mjs target/debug/tsuzuri`（`suites` の 4 つのシャード。`parallel` の native と WebAssembly の `-O0`・`-O3`、`parallel_scheduler`・`tzroutine` を含む）
  - `node tests/tzroutine.mjs target/debug/tsuzuri`
  - `node tests/tzroutine_wasm.mjs target/debug/tsuzuri`（wasm32 の spawn するモジュールの `-O0`・`-O3`。既定案 B の WebAssembly の経路）
- [x] 【ローカル。マージの後は `targets.yml`・`windows.yml`】`node tests/codegen_units.mjs target/debug/tsuzuri` が通る。
- [x] 【ローカル】IR の差が手順 4 のとおりである。native と wasm32 のどのプログラムでも差は `alloca` の行の位置だけで、spawn するプログラムの `@main` は変わらない。
- [x] 【ローカル。macOS と Apple clang 21.0.0】Tsuzuri-Reference の `node scripts/check-docs.mjs docs/overview/introduction.md` が、新しいコンパイラーで通る（GA22 の Reference の PR の前は、手順 4 のとおり 7 番目の例の改名を当てた写しで）。
- [x] 【PR のレビュー】`docs/architecture/03-frontend-and-types.md`・`docs/architecture/05-llvm-wasm-and-abi.md` と、`src/llvm.rs` の 2 つのコメント（`:2955-2957` の移動の説明と `:8713` の `scheduler_parallel`）が、手順 3・5 のとおりに直っている。
- [x] 【`docs.yml`】`node scripts/gen-docs.mjs --check`・`node scripts/check-cli-docs.mjs` が通る（`docs/architecture.md` の再合成と `gen-docs.mjs --check`・`check-pr-ready.mjs` は Wave 0 バッチトレイン統合フェーズで一括実行）。
- [x] 【ローカル】`node scripts/check-pr-ready.mjs` が通る（同上、Wave 0 統合フェーズで実行）。

## 対象外

- Apple clang の不具合そのもの。Apple に報告するなら、Feedback Assistant に「再現」の 5 の最小の IR を添える（任意。D5）。
- `E2005` の推定の文を変えること。今は SIGSEGV・SIGBUS を「深い再帰」と推定する（`src/driver.rs:8402-8405`、`docs/language/02-io-trap-debug-test.md:342`）。
- PR36 の局所化の範囲（probe の属性を付ける関数の集合）を変えること。
- 呼ばれない利用者の関数を `ConcurrencyTraits::of`・`spawns`・`scheduler_parallel` で数えないようにすること（到達で絞ること）。A と B で落ちなくなるうえ、Reference の例（入口が `Parallel.*` に届く）は絞っても直らない。絞ると tzroutine のランタイムを連結する条件も変わる。要るなら別のチケットにする。
- `library_def_main`（`src/llvm.rs:10375`）の WebAssembly だけの `%slot = alloca %tz.array, align 8`（`:10394`）。`@tz.main_thread.check` の呼び出し（`:10384`）の後ろに来ることがある。WebAssembly はこの Apple clang の AArch64 のローワリングを通らない。16 B なので動的になっても SP の 16 の倍数を保ち、spawn するモジュールでは B が先頭へ移す。
- CI に Apple clang の経路（`TSUZURI_CLANG` を設定しない macOS のビルド）を足すこと。GitHub の macOS ランナーの Apple clang が同じ不具合を持つかは確かめていない。持たなければ検査として働かない。要るなら別のチケットにする。
- 可変長の `alloca`（`alloca i8, i64 %n`）。今の生成コードとランタイムの IR は出さない（`src/` と `src/runtime/*.ll` を `rg` で確かめた）。しかし、probe 付きの関数で出せば、Apple clang 21 で同じく SP がずれる（「再現」の 5）。出す変更を入れるときは、その変更の中で扱う。
- Tsuzuri-Reference の `docs/stdlib/sync/parallel.md` の最初の例の `String.length`（`E1040`）。[GA22](GA22-reference-not-synced-with-ks03-ks06-renames.md) の範囲である。
- Linux・Windows での実行の確認。この変更で、そこでの振る舞いは変わらない見込みで、`ci.yml`・`windows.yml` の既存の検査が確かめる。

## 落とし穴

- **CI では再現しない。**
  - `ci.yml` と `targets.yml` の Clang（LLVM 21）は動的な `alloca` の大きさを切り上げるので、修正の前でも E2E は通る（「テストと CI の現状」）。
  - 確かめるときは、`tsuzuri toolchain info` が Apple clang 21.0.0 を出す macOS で、`TSUZURI_CLANG` を設定しない。
  - VSIX の同梱ツールチェーン（clang 21.1.8）でも再現しない。
- **`--emit llvm` は `@main` を含まない。** テストは `llvm::emit(&module, llvm::Entry::Console)` を使う（`tests/tzroutine.rs:537` と同じ）。手で調べるときは、「再現」の 3 の包みのスクリプトで、Clang に渡る `module.ll` を取り出す。
- **呼ばれない `def` も数える。** 並行の処理のない対照のプログラム（p5）を作るときは、呼ばれない `def` にも `Parallel.*`・spawn を書かない。書くと `spawning` が真になり、IR のランタイムの補助関数に `"probe-stack"` が付く（「原因」の 4）。
- **落ちるかどうかは LLVM の inline の判断で変わる。**
  - `Parallel.init 65` では落ちない。`Parallel.sum`・`reduce`・`fold`・`init_with` と p1・p2 は `-O1` でだけ落ちる。
  - 検査は IR の不変条件で行い、クラッシュの有無に頼らない。
- **lldb が使えないことがある。** Developer Mode が無効の macOS では、lldb は実行ファイルに attach できない。macOS のクラッシュレポート（`~/Library/Logs/DiagnosticReports/<実行ファイル名>-*.ips` の `exception.subtype` と `instructionByteStream`）か `objdump -d --disassemble-symbols=_main` を使う。再現のたびにレポートが 1 つ増える。
- **`@main` の並びの検査がある。**
  - `tests/objc_pools.rs:452-462` は、値で終えるトップレベルの `@main` で、pool の push の次の行が `%result = call` であることを確かめる。`alloca` は push と呼び出しの間ではなく、`entry:` の直後（push より前）に置く。
  - `def main` の `@main` は、`tests/os_api.rs:215-227`（`@tsuzuri_os_set_args` の呼び出しが `@tsuzuri_arguments` の呼び出しより前）と `tests/modules.rs:790-796`（`call void @tsuzuri_arguments(i32 %argc, ptr %argv, ptr %slot)` の行）が見る。`%slot` の `alloca` だけを `entry:` の直後へ移し、呼び出しの順と行の文字列は変えない。
- **`integer_text` は `emit_display` と共有している**（`src/llvm/emitter_builtins.rs:1136`）。形を変えても、`emit_display` の出力はバイト単位で変えない。
- **Windows では属性を足さない。** Windows では `with_stack_probes_for` が `probe` を偽で走る。既定案 B で属性を足してはいけない。LLVM は Windows で `probe-stack` の値を呼ぶ関数の名前として読み、リンクが `inline-asm` を探す（`src/llvm.rs:2816-2817` のコメント）。
- **`-g` の `@main` を確かめる。** `console_main` の出力は `debug::wrapper`（`src/llvm.rs:4026-4040`）が包む。`-g` でも `alloca` が最初の呼び出しより前にあることを確かめる（不変条件の検査で `llvm.dbg.*` の呼び出しを数えるかどうかを決める）。
- **Clang を切り替えて比べるときは、キャッシュを分ける**（`--no-cache` か別の `TSUZURI_CACHE_DIR`）。`/usr/bin/clang` のシムは、`xcode-select -s` の切り替えで走る Clang が変わっても、古い識別でキャッシュを使うことがある（[GA17](../GA17-macos-xcrun-shim-tool-memo-ignores-selected-clang.md)）。
- **`E2005` の「深い再帰」に引きずられない。** この SIGBUS は再帰と関係がない。

## 決定事項（起票時、委任で決定）

- **D1（直し方）**: 既定案 A（`console_main` と `console_def_main` が `alloca` を `entry:` の直後に出す）と既定案 B（`with_stack_probes_for` が probe の属性を付けない関数でも、入口のブロックの定数の `alloca` を先頭へ集める）の両方を入れる。
  - A の理由: 不具合の元である `@main` の生成を直す。probe の有無や target によらず、入口の関数が probe の対象かどうかにもよらず、`@main` に呼び出しの後ろの `alloca` がなくなる。`console_def_main` の `%slot` は 16 B で今は落ちないが、同じ不変条件を `@main` のすべての形で保つために一緒に直す（起票時のレビューで足した）。
  - B の理由: PR36 で外れた TZ02 の不変条件を戻す。`spawning` が真のプログラムでは、属性を付けるかどうかによらず `alloca` を先頭へ集める。今後ほかの生成器が呼び出しの後ろに `alloca` を書いても、LLVM の inline が `probe-stack` を移した先で動的な `alloca` にならない。
  - どちらも小さく、IR の差は `alloca` の行の位置だけである。「再現」の 6 で、`@main` の `alloca` を前へ移すだけで直ることを確かめている。
  - 採らない案 1: `@main` を `needs_scope` でも probe の種にする（`src/llvm_concurrency.rs:132`）。`@main` の `alloca` の位置の問題が残り、PR36 の局所化を広げるからである。そのうえ、入口が並行の処理に届かないプログラム（呼ばれない `def` だけが spawn するか `Parallel.*` を使う p4・p6）は、`needs_scope` が偽なので直らない。
  - 採らない案 2: driver が Apple clang に `-mllvm -global-isel` を渡す。生成コード全体の命令選択を変えるからである。
- **D2（検査の場所。起票時のレビューで改めた）**: 退行の検査は IR の不変条件にし、PR では `ci.yml`（Linux）で走らせる。同じ Rust のテストは、マージの後に `targets.yml`（darwin-arm64 などの nextest。Clang は Homebrew の LLVM 21）と `windows.yml` の nextest でも走る。IR の不変条件は host と Clang によらないので、Linux だけでも退行を見つけられる。CI には Apple clang を使う job がなく、実行の E2E は修正の前でも通るからである。Apple clang 21 での確認はローカルで行い、PR の説明に記録する。起票時の案は「`ci.yml` で全ホスト共通」としていたが、`ci.yml` は Linux だけで走る。
- **D3（Wave との関係）**: 性能改善の Wave の外の不具合として扱い、Wave 0 のトレインより前に単独の PR で直す。Wave 0 のトレインを組む時点でまだ `todo` なら、トレインに入れてよい（`node scripts/repo-kb.mjs train` で `--exclude` しない）。その場合は、GA20 と `docs/architecture/` の 2 章が重なるので同じレーンになる。
- **D4（優先度）**: P0 とする。理由は次の 4 つである。誤った値を出さないことは、優先度の欄に書いた。
  - 既定の `-O3` と macOS の既定の Clang で、正しいプログラムが毎回落ちる。
  - Tsuzuri-Reference の最初の章の例が当たる。`Matrix.mul_parallel` などの std の関数を使う形と、呼ばれない `def` だけが並行の処理を持つ形も当たる（起票時のレビューで範囲が広がった）。
  - CI では見つけられない。
  - 直す規模が S である。
- **D5（Apple clang の扱い）**: Apple への報告はこのチケットの対象外とし、Tsuzuri の側で動的な `alloca` を作らないことで避ける。Apple clang の版を調べて警告する処理は足さない。影響する版の範囲を確かめていないからである。

## 実装と検証（2026-12-15）

### 変更点
- `src/llvm/emitter_builtins.rs`: `INTEGER_TEXT_BUFFER` と `integer_text_in_buffer` を分離し、`emit_display` 向けの `integer_text` の出力をバイト単位で維持しつつ `console_main` から `alloca` を先行出力できるようにした。
- `src/llvm.rs`:
  - 既定案 A: `console_main` の型別表示バッファ `alloca` と `console_def_main` の `%slot = alloca %tz.array, align 8` を `entry:` 直後（`tsuzuri_tz_scope_enter`・`tsuzuri_os_set_args`・autorelease pool push・エントリ呼び出しの前）に出力。
  - 既定案 B: `with_stack_probes_for` でプローブ属性の付与対象外としたスコープ関数でも `entry:` 内の定数 `alloca` 先頭移動を実行（プローブ属性は付与しない）。`with_stack_probes_for` および `scheduler_parallel` のコメントを実態に合わせて更新。
- `tests/tzroutine.rs`: `probes_the_stack_only_when_the_program_spawns` を 17 プログラムへ拡張（修正前 `7530e6af` では spawn 到達の 2 件を除く 15 件すべて失敗することを確認）、および生成 IR 全体の定数 `alloca` 配置不変条件（`Entry::Console`/`Entry::Library` × `debug_output=false/true`）を検証する `every_defined_function_places_constant_allocas_before_calls_in_entry` を追加。
- `src/llvm/tests.rs`: `ga25_stack_probes_hoist_entry_allocas_for_unprobed_scoped_functions` を追加（`probe=true/false` 双方で属性未付与・`alloca` 先頭移動を検証）。
- `tests/parallel.rs`: `top_level_value_with_parallel_or_unused_concurrency_runs_at_o0_o1_o3`（6 プログラム × `-O0`/`-O1`/`-O3`）を追加。
- `docs/architecture/03-frontend-and-types.md`, `docs/architecture/05-llvm-wasm-and-abi.md`: PR36 局所化後のプローブ属性伝播・定数 `alloca` 先頭移動・Apple clang 21.0.0 Darwin ローワリングおよび `scheduler_parallel` の集計範囲を追記（`docs/architecture.md` の再合成は Wave 0 統合フェーズで実施）。

### 検証結果
- `TSUZURI_CLANG: path /usr/bin/clang (Apple clang version 21.0.0 (clang-2100.4.1.1))`
- 修正前確認: `probes_the_stack_only_when_the_program_spawns` は 15/17 失敗（`tzroutine_i64`・`def_main_args_env_spawn` のみ通過）、`intro`/`p4` 実行ファイルは SIGBUS（終了コード 138）。
- 修正後テスト:
  - `cargo fmt --all -- --check`: 通過
  - `cargo clippy --workspace --lib --bins -- -D warnings`: 通過
  - `cargo nextest run --locked --lib -E 'test(/llvm::/)'`: 159 passed
  - `cargo nextest run --locked --test suite_concurrency`: 162 passed
  - `cargo nextest run --locked --test suite_ffi`: 392 passed
  - `cargo nextest run --locked --test suite_stdlib os_api`: 12 passed
  - `cargo nextest run --locked --test suite_frontend modules`: 27 passed
  - Apple clang 21.0.0 実機再現全件: Reference 例（`-O0`/`-O1`/`-O2`/`-O3`/`-Os`/`-Oz`/既定 + `-O3` 20 回連続実行で 20/20 終了コード 0・出力 `42`）、および表の 138 ケース全 22 件（`n1`/`n2`/`n8`/`n32`/`n64`/`map`/`sum`/`reduce`/`fold`/`init_with`/`export_def`/`i32`/`i128`/`char`/`f64`/`f32`/`len`/`p1`/`p2`/`p4`/`p6`/`m1`）が `-O0`/`-O1`/`-O2`/`-O3` すべて通過。
  - IR 差分・決定性: `examples/tzroutines`・`tzroutine_wasm` は 0 バイト差分、`intro`・`p4`・`p5` は `@main` の `%buffer = alloca` 移動のみ。`--emit llvm` 2 回比較 `cmp` 一致。
  - `node tests/features.mjs target/debug/tsuzuri parallel` (39 passed), `parallel_scheduler` (65 passed), `tzroutine` (16 passed)
  - `node tests/tzroutine.mjs target/debug/tsuzuri` (188 runs passed)
  - `node tests/tzroutine_wasm.mjs target/debug/tsuzuri` (passed; JSPI runs skipped on Node 20)
  - `node tests/codegen_units.mjs target/debug/tsuzuri` (32 cases passed)
  - `Tsuzuri-Reference` の `docs/overview/introduction.md`: `check-docs.mjs` 通過（10 checked examples, 20 native runs O0/O3）。

