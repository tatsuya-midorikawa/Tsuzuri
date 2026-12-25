# GA75: `i128`・`i128u` の整数リテラルを並べた `match` が `switch i128` として出力され、AArch64 ネイティブの `-O0` では対象の下位 64 bit だけで節が選ばれて、どのリテラルとも等しくない値でリテラルの節が実行される

| 項目 | 内容 |
| --- | --- |
| ID | GA75 |
| 分類 | 不具合（誤コンパイル。`-O0` のネイティブ実行で `match` が別の節を実行し、`-O1` 以上・WebAssembly と異なる値を返す） |
| 優先度 | P1（`tsuzuri test` と `tsuzuri repl` の既定である `-O0` で、診断もトラップもなく誤った値を返す。領域外のメモリアクセスは確認していない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 関連 | [PR67](../../_perfs/_completed/PR67-exhaustive-match-unreachable-default-and-tag-range.md)（同じ `switch_plan` に共用体の全ケースの判定を足したチケット）, [PB05](../../_perfs/_completed/PB05-fast-debug-backend.md)（fast バックエンド。`switch` の対応を `i64` までと定めた）, [G73](G73-wasm-simd128-mask8x32-any-all-llvm21.md)・[W42](W42-windows-i128-division.md)（ツールチェーンが誤ったコードを出す形を、コンパイラの出力を変えて避けた前例。どちらも P1）, [GA25](GA25-parallel-top-level-value-crashes-with-sigbus-on-apple-clang.md)（driver から Clang に `-mllvm -global-isel` を渡す案を採らなかったチケット） |
| 親 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（`docs/language.md` 3844 行目・3869 行目と CTL-013 が定める動作に、`-O0` の実行結果を合わせる修正。言語仕様と公開 API は変えない） |
| 影響 | AArch64 のネイティブ（確認したのは macOS arm64）で Clang の `-O0` を通るビルド（`tsuzuri test` と `tsuzuri repl` の既定、`build`・`run` の `-O0`）のうち、`i128`・`i128u` の値を、ガードのない整数リテラルの節で `match` するプログラム。実行した範囲では、連続するリテラルが 10 個以上あるとき、8 個のまとまりが 2 つあるとき、9 個のまとまりと離れた 1 個があるときに起きた。`-O1`〜`-O3`・`-Os`・`-Oz`、wasm32、wasm64 では起きなかった。x86-64 と、Linux・Windows の AArch64 は実行していない |
| 主な影響ファイル | `src/llvm_control.rs`（`match_expression`、`switch_plan`）, `tests/control.rs`, `tests/control.mjs`, `tests/fixtures/control/Main.tz`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

`FunctionEmitter::switch_plan`（`src/llvm_control.rs:506-571`）は、ガードがなく、どの選択肢も「対象 == 定数」の検査 1 個か検査なしである `match` に、`switch` の計画（`SwitchPlan`）を返します。対象の型の判定（`:507-511`）は `Type::Integer(..)` をビット幅によらず受け入れ、切り替える値の型 `selector` には対象の型をそのまま入れます（`:561-565`）。`match_expression`（`:1413`）は、計画があると `switch {selector の型} {対象}, label %{既定の節} [ ... ]` を出力します（`:1462-1491`）。対象が `i128`・`i128u` のとき、この命令は `switch i128` です。

再現の共通事項は次のとおりです。

- コマンドの `tsuzuri` は HEAD `e01404da` の `target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`）です。ホストは macOS arm64（Darwin 27.2.0）、Clang は `PATH` の `/usr/bin/clang`（Apple clang 21.0.0、clang-2100.5.3.3）で、`TSUZURI_CLANG` は設定していません。
- 各プログラムを `Main.tz` だけを置いたディレクトリに保存し、そのディレクトリで実行しました。`Debug.print` は標準エラーへ出力します。
- 結果の欄は、出力された行を上から順に並べたものです。

期待する動作の根拠は次の記述です。

- `docs/language.md` 3844 行目: 「マッチ対象の式、インデックス参照、または参照先ポインタの計算は厳密に 1 回だけ先行評価され、上から下へと記述順に走査されて最初に合致した節が実行されます。」
- `docs/language.md` 3869 行目（定数リテラルのパターン）: 「対象の型で比較され、NaN や符号付きゼロも通常の等価比較規則に従う。」対象が 128-bit なら 128 bit のすべてが比較されるので、`2^64` は `0` と等しくありません。
- `spec/rules/CTL.md` 19 行目の CTL-013: "`match` MUST try the arms in order and run the first arm whose pattern matches and whose guard holds."
- `docs/architecture.md` 1068 行目: 「ジャンプテーブルの範囲外の値も明示的な既定節（default）へ確実に分岐します。」

### 欠陥 1: `switch i128` のジャンプテーブルが、AArch64 の `-O0` で対象の下位 64 bit だけで引かれる

- コンパイラが出力する IR は正しく、どのリテラルも 128-bit の値で並びます。再現 1 を `tsuzuri build Main.tz -O0 --emit llvm -o main.ll` でビルドすると、`@tz.fn.Main.pick` の先頭は `switch i128 %arg0, label %b18 [` で、`i128 0, label %b2` から `i128 107, label %b17` までの 16 行が続きます。
- Clang は AArch64 の `-O0` で命令選択に GlobalISel を使います。GlobalISel がこの `switch i128` をジャンプテーブルにすると、範囲の検査と表の添字に値の下位 64 bit（レジスタ `x0`）だけが使われ、上位 64 bit（`x1`）は読まれません。そのため、下位 64 bit がリテラルと同じ値は、そのリテラルの節へ分岐します（後の「Clang だけでの確認」）。
- fast バックエンドは、64 bit より広い整数の `switch` を翻訳しません（`crates/tsuzuri-fast-backend/src/lower.rs:874-876`）。`-O0` の既定のビルドは fast バックエンドを先に試しますが、この `switch` で Clang の `-O0` に切り替わるので、この欠陥に当たります。
- 定数の結果を静的な表から読む `lookup_match`（`:618-682`）は、`sub i128` と `icmp ule i128` で範囲を検査してから表を読む（`:648-649`）ので、この欠陥に当たりません。`lookup_match` が表を作るのは、`match` の結果の型が整数・`bool`・`unit` で（`:626`。カバレッジを数えるビルドでは作りません）、どの節の結果も定数で（`:633`、`:644`）、リテラルの最小から最大までの幅が 4〜256、かつリテラルの個数の 2 倍以下（`:637-640`）のときです。それ以外の、ガードのない整数リテラルの `match` が `switch` になります。

#### 再現 1: `i128u` の対象で、8 個のリテラルのまとまりが 2 つ

```text
def pick :: i128u -> i64 -> i64 = \value offset ->
    match value with
    | 0i128u -> offset + 1
    | 1i128u -> offset + 2
    | 2i128u -> offset + 3
    | 3i128u -> offset + 4
    | 4i128u -> offset + 5
    | 5i128u -> offset + 6
    | 6i128u -> offset + 7
    | 7i128u -> offset + 8
    | 100i128u -> offset + 9
    | 101i128u -> offset + 10
    | 102i128u -> offset + 11
    | 103i128u -> offset + 12
    | 104i128u -> offset + 13
    | 105i128u -> offset + 14
    | 106i128u -> offset + 15
    | 107i128u -> offset + 16
    | _ -> offset

test "two to the 64 takes the wildcard" = assert (pick 18446744073709551616i128u 0 == 0)
test "two to the 64 plus 1 takes the wildcard" = assert (pick 18446744073709551617i128u 0 == 0)
test "two to the 64 plus 101 takes the wildcard" = assert (pick 18446744073709551717i128u 0 == 0)
test "one takes its arm" = assert (pick 1i128u 0 == 2)

Debug.print (pick 18446744073709551616i128u 0)
Debug.print (pick 18446744073709551617i128u 0)
Debug.print (pick 18446744073709551717i128u 0)
Debug.print (pick 1i128u 0)
```

| コマンド | 結果 |
| --- | --- |
| `tsuzuri run Main.tz -O0` | `1`、`2`、`10`、`2` |
| `tsuzuri run Main.tz -O0 --backend llvm` | `1`、`2`、`10`、`2` |
| `tsuzuri run Main.tz -O1`（`-O2`、`-O3`、`-Os`、`-Oz`、`-O` なしも同じ） | `0`、`0`、`0`、`2` |
| `tsuzuri test Main.tz -O0`（`-O` なしも同じ。`test` の既定は `-O0`） | `not ok 1`〜`not ok 3`、`ok 4`、`1 passed; 3 failed; 0 ignored`、`./Main.tz:21:6: error[E2006]: 3 tests failed`。終了コード 1 |
| `tsuzuri test Main.tz -O3` | `4 passed; 0 failed; 0 ignored` |
| `tsuzuri test Main.tz --target wasm32 -O0`（`--target wasm64 -O0`、両ターゲットの `-O3` も同じ） | `4 passed; 0 failed; 0 ignored` |
| `tsuzuri build Main.tz -O0 --backend fast -o exe` | `error[E2002]: the fast backend cannot translate a switch on a 128-bit integer in @tz.fn.Main.pick; build with --backend llvm and report this program`。終了コード 1 |

期待する結果は、`run` が `0`、`0`、`0`、`2`、`test` が `4 passed; 0 failed; 0 ignored` です。`2^64`（`18446744073709551616`）、`2^64 + 1`、`2^64 + 101` はどのリテラルとも等しくないので、`_` の節が実行されます。`-O0` では、下位 64 bit が同じ `0`、`1`、`101` の節が実行されました。

`tsuzuri repl`（既定は `-O0`）でも同じ結果でした。再現 1 の 1〜19 行目を `Pick.tz` に保存し、`:load Pick.tz` の後に `pick 18446744073709551616i128u 0` を入力すると、`it: i64 = 1` が出力されました（期待する値は `0`）。

#### 再現 2: 符号付きの `i128`

```text
def pick :: i128 -> i64 -> i64 = \value offset ->
    match value with
    | -8i128 -> offset + 1
    | -7i128 -> offset + 2
    | -6i128 -> offset + 3
    | -5i128 -> offset + 4
    | -4i128 -> offset + 5
    | -3i128 -> offset + 6
    | -2i128 -> offset + 7
    | -1i128 -> offset + 8
    | 100i128 -> offset + 9
    | 101i128 -> offset + 10
    | 102i128 -> offset + 11
    | 103i128 -> offset + 12
    | 104i128 -> offset + 13
    | 105i128 -> offset + 14
    | 106i128 -> offset + 15
    | 107i128 -> offset + 16
    | _ -> offset

Debug.print (pick 18446744073709551615i128 0)
Debug.print (pick (-18446744073709551617i128) 0)
Debug.print (pick 18446744073709551716i128 0)
Debug.print (pick (-18446744073709551516i128) 0)
Debug.print (pick (-1i128) 0)
Debug.print (pick 100i128 0)
Debug.print (pick (-9i128) 0)
```

| コマンド | 結果 |
| --- | --- |
| `tsuzuri run Main.tz -O0` | `8`、`8`、`9`、`9`、`8`、`9`、`0` |
| `tsuzuri run Main.tz -O3` | `0`、`0`、`0`、`0`、`8`、`9`、`0` |

期待する結果は `0`、`0`、`0`、`0`、`8`、`9`、`0` です。最初の 4 つの引数は `-1 + 2^64`、`-1 - 2^64`、`100 + 2^64`、`100 - 2^64` で、どのリテラルとも等しくありません。

#### 再現 3: 結果が定数で表にならない形（9 個のまとまりと `2^128 - 1`）

```text
def pick :: i128u -> i64 = \value ->
    match value with
    | 0i128u -> 1
    | 1i128u -> 2
    | 2i128u -> 3
    | 3i128u -> 4
    | 4i128u -> 5
    | 5i128u -> 6
    | 6i128u -> 7
    | 7i128u -> 8
    | 8i128u -> 9
    | 340282366920938463463374607431768211455i128u -> 99
    | _ -> 0

Debug.print (pick 18446744073709551615i128u)
Debug.print (pick 170141183460469231731687303715884105727i128u)
Debug.print (pick 340282366920938463463374607431768211455i128u)
Debug.print (pick 3i128u)
```

| コマンド | 結果 |
| --- | --- |
| `tsuzuri run Main.tz -O0` | `99`、`99`、`99`、`4` |
| `tsuzuri run Main.tz -O3` | `0`、`0`、`99`、`4` |

期待する結果は `0`、`0`、`99`、`4` です。`2^64 - 1` と `2^127 - 1` は、下位 64 bit が `2^128 - 1` と同じなので、`-O0` では `2^128 - 1` の節が実行されました。リテラルの幅が 256 を超えるので `lookup_match` は表を作らず、IR には `switch i128` が出力されます。

#### Clang だけでの確認

`sw.ll` に、`define i64 @f(i128 %x)` が `switch i128 %x` で `0`〜`7` と `100`〜`107` を `ret i64 1`〜`ret i64 16` のブロックへ、既定を `ret i64 0` のブロックへ分岐する関数を書きました。`main.c` は `long long f(unsigned __int128 x);` を宣言し、`f(2^64)`、`f(2^64 + 1)`、`f(2^64 + 101)`、`f(1)` を `printf` で出力します。

```text
$ /usr/bin/clang -O0 -Wno-override-module sw.ll main.c -o sw && ./sw
1 2 10 2
$ /usr/bin/clang -O1 -Wno-override-module sw.ll main.c -o sw && ./sw
0 0 0 2
$ /usr/bin/clang -O0 -mllvm -global-isel=0 -Wno-override-module sw.ll main.c -o sw && ./sw
0 0 0 2
```

- `/usr/bin/clang -O0 -Wno-override-module -S sw.ll` のアセンブリでは、`_f` は `adds x8, x0, #0`、`subs x8, x8, #107`、`b.hi` で範囲を検査し、`ldrsw x9, [x10, x11, lsl #2]` で表を読みます（`x11` はスタックへ退避した `x0` の値です）。`_f` の中に `x1` を使う命令はありません。`-mllvm -global-isel=0` を付けたアセンブリは `x1` を使います。
- Homebrew の clang 23.1.7（`/opt/homebrew/opt/llvm/bin/clang`）でも、3 つのコマンドの結果は同じでした。Apple の版だけで起きる動作ではありません。

#### 起きる条件と起きない条件

この項の結果は、どれも macOS arm64 で実行したものです。再現 1 の一部を変えた形の結果は、次のとおりです。

| 再現 1 から変えた点 | `-O0` | `-O3` | `-O0` の IR |
| --- | --- | --- | --- |
| 変えない | `1`、`2`、`10`、`2` | `0`、`0`、`0`、`2` | `switch i128` がある |
| 最初の節に `when offset >= 0` を付けて `0i128u when offset >= 0 -> offset + 1` にする（`switch_plan` が `:518-520` で `None` を返す） | `0`、`0`、`0`、`2` | `0`、`0`、`0`、`2` | `switch i128` がなく、`icmp eq i128` の比較が節の順に並ぶ |
| 節を `0i128u`〜`3i128u` の 4 個と `_` にする | `0`、`0`、`0`、`2` | `0`、`0`、`0`、`2` | `switch i128` がある |
| 節を `0i128u`〜`7i128u` の 8 個と `_` にする | `0`、`0`、`0`、`2` | `0`、`0`、`0`、`2` | `switch i128` がある |
| 対象とリテラルを `i64` にし、`2^32`、`2^32 + 1`、`2^32 + 101`、`1` で呼ぶ | `0`、`0`、`0`、`2` | `0`、`0`、`0`、`2` | `switch i64` がある |

`when` を付けた形は、`tsuzuri run Main.tz -O0 --backend fast` でも `0`、`0`、`0`、`2` を出力し、`tsuzuri test Main.tz --backend fast` は `4 passed; 0 failed; 0 ignored` でした。

節を `0i128u` から連続する N 個のリテラル（結果は `offset + 1`〜`offset + N`）と `_` にし、`2^64`、`2^64 + 1`、`1` で呼んだ結果は、次のとおりです。期待する結果は `0`、`0`、`2` です。

| N | `-O0` | `-O3` |
| --- | --- | --- |
| 8 | `0`、`0`、`2` | `0`、`0`、`2` |
| 9 | `0`、`0`、`2` | `0`、`0`、`2` |
| 10 | `1`、`2`、`2` | `0`、`0`、`2` |
| 12 | `1`、`2`、`2` | `0`、`0`、`2` |
| 16 | `1`、`2`、`2` | `0`、`0`、`2` |

- N が 9 と 10 のどちらも、IR には `switch i128` があります。結果が変わるのは、Clang が `-O0` でその `switch` をジャンプテーブルにしたときです。Clang だけでの確認でも、`sw.ll` のリテラルを `0`〜`3` の 4 個、または `0`〜`7` の 8 個にすると、`-O0` のアセンブリにジャンプテーブルがなく、`_f` に `x1` を使う命令があり、結果は `0 0 0 2` でした。
- 再現 3 の結果を定数のまま、リテラルを `0i128u`〜`11i128u` にした形（`lookup_match` が表を作る形）は、`2^64`、`2^64 + 1`、`1` に対して `-O0` と `-O3` のどちらも `0`、`0`、`2` を出力しました。IR には `@tz.match.table.` があり、`switch i128` はありません。
- 対象を実行時に 2 つの `i64` から作る形（`(high as i128u) * 18446744073709551616i128u + (low as i128u)`）でも、`-O0` で同じ誤りが出ました（「進め方」4 の値のテストの形です）。
- x86-64 のホスト、Linux と Windows の AArch64、配布物に同梱する LLVM、クロスターゲットは実行していません。

### 形式モデルでの反例

モデル（`MatchCompile.lean`、`MatchCompileSpec.fst`）は、`switch_plan` の `:517-559` を写した `switchPlan`（F* は `plan`）、記述順に最初に合致した節を選ぶ `seqSelect`（`seq_select`）、値の全体を比べる `switch` の `switchSelect`（`select`）、値を `2^64` で割った余りで選ぶ `switchSelectLow64`（`select_low64`）を定義します。`switchSelectLow64` は、Clang の実行で観測した AArch64 の `-O0` のジャンプテーブルの動作を表したもので、LLVM のソースを写したものではありません。Lean の `clusterArms` は再現 1 の節（`0`〜`7`、`100`〜`107`、`_`）で、`some 16` は `_` の節、`some 0` は `0` の節です。

```text
theorem cex_i128_switch :
    seqSelect clusterArms (2 ^ 64) = some 16
      ∧ switchSelect (switchPlan clusterArms) (2 ^ 64) = some 16
      ∧ switchSelectLow64 (switchPlan clusterArms) (2 ^ 64) = some 0
```

```text
let low64_wrong_whenever_aliased (arms: list (list alt)) (v: nat)
  : Lemma (requires v >= two64 /\ seq_select arms 0 v <> seq_select arms 0 (v % two64))
          (ensures select_low64 (plan arms 0 [] None) v <> seq_select arms 0 v)
```

F* の `cex_i128_switch` は 2 節の `| 0 -> a | _ -> d` を反例にしていますが、この形は実際の Clang ではジャンプテーブルにならず、正しい値を返します。実際に誤るのは、Lean の `clusterArms` のようにジャンプテーブルになる形です。

`switch_plan_refines_first_match` は、計画と値の全体を比べる `switch` の組が最初に合致した節を選ぶことを示しており（F* は任意の節の並びと対象について帰納法で証明し、Lean は 3 節までの 8421 通りの並びと 4 つの対象を `native_decide` で全数検査しています）、`switch_plan` の計画に誤りはありません。`low64_ok_below`（F* は `narrow_switch_ok` も）は `2^64` 未満の対象（`i8`〜`i64`）では下位 64 bit で選んでも結果が同じであることを、Lean の `lookup_table_refines_first_match` は 8-bit の対象で `lookup_match` の表が最初に合致した節と一致することを示しています。

## 進め方

1. **64 bit より広い整数の対象には `switch` を出力しません（`src/llvm_control.rs` の `match_expression`）**
   - `:1456` の `let switch = self.switch_plan(local, arms);` の結果から、`plan.selector` が `Type::Integer(bits, _)` で `bits > 64` の計画を外します（例: `.filter(|plan| !matches!(plan.selector, Type::Integer(bits, _) if bits > 64))`）。共用体のタグの計画は `selector` が `Type::Integer(32, true)`（`:561-562`）なので残ります。
   - `switch` が `None` になると、`:1567` の `if switch.is_none() && dispatched_by_seq.is_none()` の経路が、節ごとに `icmp eq i128` の比較と分岐を記述順に出力します。「現状」の表で `when` を付けた形が通った経路で、`-O0`・`-O3`・`--backend fast` の結果は期待どおりでした。
   - `:1457-1461` の `seq_dispatch_plan` は、整数の対象に `None` を返します（`:855` と、`seq_subject` の `:692-697`）。
   - `switch_plan` は変えません。監査の修正案は「`switch_plan` が 64 bit より広い整数に `None` を返す」でしたが、`lookup_match`（`:629`）が同じ計画から表を作るので、その案では 128-bit の対象の表（`tests/fixtures/control/Main.tz:356-363` の `dense_holes` が使います）も作られなくなります。表の経路は「現状」で確認したとおり正しく動きます。
   - target によらず同じ IR にします。AArch64 だけで切り替えると IR が target で変わり、実行していない target の `-O0` の結果も確かめられないためです。
   - 変更した場所に、LLVM の AArch64 の `-O0` の命令選択（GlobalISel）が `switch i128` のジャンプテーブルを下位 64 bit で引くことと、確認した版（Apple clang 21.0.0、clang 23.1.7）をコメントで書きます。既存の回避のコメント（`src/llvm_simd.rs:867-869`、`src/llvm/emitter_expr.rs:3107-3109`、`:5995-5998`）と同じ書き方にします。
   - driver から Clang に `-mllvm -global-isel=0` を渡す方法は採りません。生成コード全体の命令選択が変わるためで、[GA25](GA25-parallel-top-level-value-crashes-with-sigbus-on-apple-clang.md) の D1 の「採らない案 2」と同じ判断です。
2. **ほかの `switch` は変えません**。`src/llvm_control.rs` の `emit_seq_trie` の `switch`（`:1290`）は 8 バイト以下のワード（キーは `u64`。`:1268`）、長さの `switch`（`:1321`）は `i64`、共用体のタグは `i32` で、どれも 64 bit 以下です。`src/` のほかのファイルが出力する `switch` は `i32` です。
3. **最適化後のコードを確かめます**
   - `-O1` 以上では、LLVM が比較の列を `switch i128` にまとめ直します。`when` を付けた形の `@tz.fn.Main.pick` の定義を IR から取り出し、`internal fastcc` を外して `/usr/bin/clang -O1 -Wno-override-module -S -emit-llvm -x ir` に通すと、`switch i128 %arg0, label %common.ret [` になりました（`-O3` も同じ）。
   - 修正後の再現 1 の `pick` でも同じ手順で確かめ、結果を PR の説明に書きます。`-O0` では、リテラルの個数だけ比較が並びます。
4. **回帰テストを足します**
   - IR のテスト（`tests/control.rs`。`suite_frontend` の `control` モジュール）: `control_lowering_is_direct_and_tail_calls_stay_loops`（`:1185`）の後に新しいテストを足し、`accepts` が返す IR で次の 3 点を確かめます。このテストは host と Clang によらないので、`ci.yml`（Linux）でも `switch i128` の出力が戻ったことを検出できます。
     - 再現 1 の `pick`（`i128u`）と再現 2 の `pick`（`i128`）の定義に `switch i128` がなく、`icmp eq i128` があります。`tsuzuri build --emit llvm` の出力では、ランタイムの `@tz.integer.parse128.utf16` と `@tz.integer.parse128.latin1` にも `icmp eq i128` があります。そのため、`control_lowering_is_direct_and_tail_calls_stay_loops` の `:1189-1195` と同じ方法で `@tz.fn.Main.pick(` の定義を切り出して調べます。
     - 再現 1 の対象とリテラルを `i64` にした形の IR に `switch i64` があります。
     - 再現 3 のリテラルを `0i128u`〜`11i128u` にした形の IR に `@tz.match.table.` があります。
   - 値のテスト（`tests/fixtures/control/Main.tz` と `tests/control.mjs`）: `dense_holes`（`tests/fixtures/control/Main.tz:356-363`）の後に、2 つの `own i64` の引数 `high`・`low` から 128-bit の対象を作る `export def` を 3 つ足し、`tests/control.mjs:185-190` の後に `cases.push` を足します。`tests/control.mjs` は fixture の IR を Clang の `-O0` と `-O3` で直接ビルドし（`:534-537`）、wasm32 も `-O0` と `-O3` でビルドする（`:543-544`）ので、fast バックエンドを通さずに Clang の `-O0` の命令選択を確かめられます。
     - `wide_switch`: 対象は `(high as i128u) * 18446744073709551616i128u + (low as i128u)`、節は `0i128u`〜`9i128u`（結果は `low + 1`〜`low + 10`）と `_ -> -1` です。`(high, low)` が `(1, 0)`・`(1, 9)`・`(0, 9)`・`(0, 10)` のとき、期待する値は `-1`・`-1`・`19`・`-1` です。修正前の `tsuzuri run Main.tz -O0` は `1`・`19`・`19`・`-1` を出力しました。
     - `wide_switch_signed`: 対象は `(high as i128) * 18446744073709551616i128 + (low as i128)`、節は再現 2 と同じリテラル（結果は `high + 1`〜`high + 16`）と `_ -> -100` です。`(1, -1)`・`(-1, -1)`・`(1, 100)`・`(0, -1)`・`(0, 100)` のとき、期待する値は `-100`・`-100`・`-100`・`8`・`9` です。修正前の `tsuzuri run Main.tz -O0` は `9`・`7`・`10`・`8`・`9` を出力しました。
     - `wide_table`: `wide_switch` と同じ対象で、節は `0i128u`〜`9i128u`（結果は定数 `1`〜`10`）と `_ -> 0` です。`(1, 0)`・`(1, 9)`・`(0, 9)`・`(0, 10)` のとき、期待する値は `0`・`0`・`10`・`0` です。`lookup_match` の表の範囲の検査が 128 bit 幅のままであることを確かめます（修正前も修正後も同じ値です）。
5. **文書を更新します**
   - `docs/architecture/03-frontend-and-types.md` 200 行目（`docs/architecture.md` 1068 行目の元）の「それ以外の整数定数選択は `switch` 命令へ」に、64 bit より広い整数（`i128`・`i128u`）の定数選択は `switch` にせず順序付きの条件分岐にすることと、その理由（LLVM の AArch64 の `-O0` の命令選択）を足し、`node scripts/gen-docs.mjs` で `docs/architecture.md` を作り直します。
   - `docs/language.md` は、3844 行目・3869 行目のとおりの動作に戻るだけなので変えません。
   - `tsuzuri-docs` には整数の `match` の lowering を説明するページがありません（`docs/expressions/pattern-matching.md` の `switch` の記述は、文字列・バイト列リテラルの長さの分岐です）。PR の説明に、更新するページがないと書きます。
6. **T2 の検証を実行します**（`AGENTS.md` の Verification）
   - macOS arm64 で `node tests/control.mjs target/debug/tsuzuri` を実行します。Apple clang での結果は CI では得られない（CI の darwin-arm64 は `$LLVM_PREFIX/bin/clang` を使います）ので、ローカルの結果を PR の説明に書きます。
   - PR に `ci:targets` ラベルを付けます。`targets.yml` の「Integer range proofs」のステップ（`.github/workflows/targets.yml:470-477`）が、darwin-arm64 と linux-arm64 でも `tests/control.mjs` を実行するためです。

## 受け入れ条件

- [x] macOS arm64 で、再現 1 を `tsuzuri run Main.tz` に `-O0`、`-O0 --backend llvm`、`-O0 --backend fast`、`-O1`、`-O2`、`-O3` を付けた場合と `-O` を付けない場合で実行すると、どれも `0`、`0`、`0`、`2` を出力します。
- [x] 再現 1 の `tsuzuri test Main.tz` が、`-O` なし、`-O0`、`-O3`、`--target wasm32` と `--target wasm64` の `-O0`・`-O3` のどれでも `4 passed; 0 failed; 0 ignored` で終わります。
- [x] macOS arm64 の `tsuzuri run Main.tz -O0 --backend llvm` と `tsuzuri run Main.tz -O3` で、再現 2 が `0`、`0`、`0`、`0`、`8`、`9`、`0` を、再現 3 が `0`、`0`、`99`、`4` を出力します。
- [x] 「現状」の N が 10・12・16 の形が、macOS arm64 の `tsuzuri run Main.tz -O0 --backend llvm` で `0`、`0`、`2` を出力します。
- [x] 再現 1・2・3 の `tsuzuri build Main.tz -O0 --emit llvm -o main.ll` で、`grep -c "switch i128" main.ll` が 0 になります。
- [x] `tests/control.rs` に「進め方」4 の IR のテストがあり、`cargo nextest run --locked --test suite_frontend control` が通ります（本レーンでは `cargo test --locked --test suite_frontend control` で検証）。
- [x] `tests/fixtures/control/Main.tz` と `tests/control.mjs` に「進め方」4 の 3 つの関数の場合があり、macOS arm64 で `node tests/control.mjs target/debug/tsuzuri` が通ります。
- [ ] `ci:targets` ラベルを付けた PR の `targets.yml` で、darwin-arm64 と linux-arm64 の `tests/control.mjs` が通ります（CI / Phase 2 で検証）。
- [ ] `node scripts/gen-docs.mjs --check` が通ります（統合フェーズで実行）。
- [ ] `cargo nextest run --locked --workspace` と `node scripts/check-pr-ready.mjs` が通ります（統合フェーズで実行）。

## 対象外

- `Int.checked_lcm` の `i128`・`i128u` が `llvm.umul.with.overflow.i128` を出力し、`--backend fast` が `E2002` で拒否する件は、[GA87](../GA87-checked-lcm-i128-fast-backend-e2002.md) で扱います。
- `match` の節を書き換えずに残す単純化の規則 H による `-O1`〜`-O3` のコンパイラのパニックは [GA76](GA76-simplifier-unsubstituted-inlined-parameter-panics.md)、括弧付きパターンの中の負のリテラルの構文解析は [GA80](../GA80-parenthesized-pattern-nested-negative-literal.md)、残りパターンを持つ OR の節に出る誤った `W1003` は [GA85](../GA85-false-w1003-rest-pattern-intersect-nesting-limit.md) で扱います。
- LLVM の GlobalISel の修正は扱いません。
- fast バックエンドに 64 bit より広い整数の `switch` の翻訳を足すことは扱いません。修正後はコンパイラが `switch i128` を出力しないので、`match` ではこの `E2002` が出なくなります。
- x86-64 と、Linux・Windows の AArch64 の `-O0` で同じ誤りが起きるかの調査は扱いません。修正は target によらず `switch i128` を出力しなくします。
- `-O0` での 128-bit の `match` の比較の回数を減らすこと（上位 64 bit を先に検査してから `i64` の `switch` にする案）は扱いません。性能の測定で必要になったときに `_perfs/` で起票します。
- 言語全体の差分ファズ（`tests/progfuzz.mjs`）に 128-bit の整数の `match` を足すことは扱いません。

## 追加の調査結果（2026-12-23）

HEAD `53d32133` のコンパイラ（`2026.12.22+stable.1`、macOS arm64）で確かめました。「進め方」1 は、ソースの複製に当てて試しました。再現 1〜3 は、`-O0 --backend llvm`・`-O0 --backend fast`・`-O3` のどれでも期待する結果になります。

### `--backend fast` は、リテラルが 1 つの `match` でも失敗し、同じ修正で直る

`i128`・`i128u` の `match` は、腕がリテラル、`|` でつないだリテラル、`_`、名前だけのどれかなら、リテラルが 1 つでも `switch i128` になり、`--backend fast` のビルドが `E2002` で失敗します。連続するリテラルの結果がどれも定数で、表の参照に変わる `match`（`lookup_match`。例: `0`〜`3` に整数を返す 4 つの腕）だけは、今もビルドでき、正しい値を返します。wasm32 でも失敗し、メッセージは `the fast backend cannot translate a switch on a value of more than one scalar in …` です（`crates/tsuzuri-fast-backend/src/wasm/lower.rs` の `terminator`、1276〜1278 行）。

```text
def near :: i128 -> string = \k ->
    match k with
    | 18446744073709551614 -> "2^64 - 2"
    | 18446744073709551615 -> "2^64 - 1"
    | 18446744073709551616 -> "2^64"
    | _ -> "other"

def ends :: i128u -> string = \k ->
    match k with
    | 0 | 340282366920938463463374607431768211455 -> "end"
    | 7 -> "seven"
    | other -> str other

test "near" = assert (near 18446744073709551614 == "2^64 - 2" && near 18446744073709551615 == "2^64 - 1" && near 18446744073709551616 == "2^64" && near 0 == "other")
test "ends" = assert (ends 0 == "end" && ends 340282366920938463463374607431768211455 == "end" && ends 7 == "seven" && ends 18446744073709551615 == "18446744073709551615")
```

`tsuzuri test Main.tz --backend fast` は、今は `E2002`、「進め方」1 の後は 2 つとも成功します。wasm32 の `--backend fast` でも、同じ種類の腕を持つ `export def` が `--backend llvm` と同じ値を返しました。

高速バックエンドに `switch i128` の翻訳を足す必要はありません。後で足すときは、native の `switch`（`crates/tsuzuri-fast-backend/src/lower.rs` の 874〜876 行）の拒否を消すだけにしてはいけません。使っている `cranelift-frontend` 0.121.2 の `Switch` は、続いた case の先頭が 2^63 より大きく 2^64 より小さいと、先頭を引く計算の即値が 64 ビットで折り返します。拒否を消すだけの修正を試すと、`near` は 2^64 - 2・2^64 - 1・2^64 のどれにも `other` を返しました。

### GA98 が先にマージされた場合

GA98 は、別の不具合を直すために、arm64 の `-O0` で Clang に `-fno-global-isel` を渡します。`0`〜`9` の 10 個の `switch i128` を持つ IR を Clang の `-O0` で直接コンパイルすると、2^64・2^64 + 1・1 の結果は `1`・`2`・`2` で、`-fno-global-isel` を付けると `0`・`0`・`2` です（Apple clang 21 と Homebrew の clang 23）。先にマージされると、再現 1〜3 は `tsuzuri run` と `tsuzuri test` で起きなくなります。`E2002` は残るので、「進め方」1 の修正と IR のテストは、そのときも必要です。

### 追加する受け入れ条件

- [x] 上のプログラムが、`tsuzuri test Main.tz` の `--backend fast`・`--backend llvm`・`-O3` と `--target wasm32` で `2 passed; 0 failed; 0 ignored` になる。
- [x] `i128` の引数を `match` で分ける `export def` が、`tsuzuri build Main.tz --target wasm32 -O0 --backend fast` でビルドでき、`--backend llvm` と同じ値を返す。

## 実装と検証（2026-12-25）

- 実装:
  - `src/llvm_control.rs`（`match_expression`）: `self.switch_plan(local, arms)` に `.filter(|plan| !matches!(plan.selector, Type::Integer(bits, _) if bits > 64))` を適用し、64 bit 超の整数（`i128`・`i128u`）の定数選択では `switch i128` を出力せず順序付きの `icmp eq i128` 分岐へ落とすようにした。`switch_plan` 自体は変更していないため、`lookup_match` の静的テーブル参照（`wide_table` / `dense_holes`）は維持される。LLVM AArch64 `-O0` の GlobalISel 問題（Apple clang 21.0.0、clang 23.1.7）と fast バックエンドの制約をコメントで明記した。
  - テスト:
    - `tests/control.rs` に `i128_match_avoids_switch_and_keeps_wide_lookup_table` を追加し、`i128u`・`i128` の `pick` が `switch i128` を含まず `icmp eq i128` を含むこと、`i64` は `switch i64` を維持すること、定数結果の `i128u`（`0..=11`）は `@tz.match.table.` を維持することを検証した。
    - `tests/fixtures/control/Main.tz` と `tests/control.mjs` に `wide_switch`・`wide_switch_signed`・`wide_table` を追加した。
  - 文書: `docs/architecture/03-frontend-and-types.md` に 64 bit より広い整数の定数選択を順序付きの条件分岐へ lowering する旨と理由を追記した。`docs/architecture.md` と `node scripts/gen-docs.mjs` は統合フェーズへ遅延。言語仕様と `tsuzuri-docs` は仕様どおりの動作への復帰のため変更なし。
- 検証コマンドと結果:
  - 修正前（`8e1ac0f2`）: `GA98` が既にマージ済みのため `r1 -O0` の実行結果は `0, 0, 0, 2` だったが、`r1-before.ll` の `switch i128` は 1 件、かつ `r1` と `near` の `--backend fast` は `E2002` で失敗した。
  - `cargo fmt --all -- --check`・`cargo clippy --workspace --lib --bins -- -D warnings`: passed。
  - `cargo test --locked --test suite_frontend control`: `43 passed; 0 failed; 0 ignored`。
  - `node tests/control.mjs target/debug/tsuzuri`: `724 cases, ownership cleanup, traps, loop boundaries and unroll hints passed on native/WASM at O0/O3`。
  - 再現 1（既定・`-O0`・`-O0 --backend llvm`・`-O0 --backend fast`・`-O1`・`-O2`・`-O3`）: すべて `0, 0, 0, 2`。`tsuzuri test`（既定・`-O0`・`-O3`・`wasm32` `-O0`/`-O3`・`wasm64` `-O0`/`-O3`）: すべて `4 passed; 0 failed; 0 ignored`。
  - 再現 2（`-O0 --backend llvm`・`-O3`）: `0, 0, 0, 0, 8, 9, 0`。再現 3: `0, 0, 99, 4`。N=10・12・16（`-O0 --backend llvm`）: `0, 0, 2`。
  - 再現 1・2・3 の `-O0 --emit llvm` における `switch i128` 件数: すべて `0`。
  - `near`/`ends`（`--backend fast`・`--backend llvm`・`-O3`・`--target wasm32`）: すべて `2 passed; 0 failed; 0 ignored`。
  - `wasm32 -O0` の `pick_near`（`--backend fast` vs `--backend llvm`）: 両方 `99,99,99,1,2,3,99`。
  - `/usr/bin/clang -O1` の再最適化確認: `r1` の `@tz.fn.Main.pick` が `switch i128 %arg0, label %common.ret [` に再びまとめ直されることを確認した。
- 変更ファイル:
  - `src/llvm_control.rs`
  - `tests/control.rs`
  - `tests/fixtures/control/Main.tz`
  - `tests/control.mjs`
  - `docs/architecture/03-frontend-and-types.md`
  - `_features/_completed/GA75-match-i128-switch-wrong-arm-at-o0-aarch64.md`
- チケットからの逸脱: なし（`GA98` マージ済みのため修正前の再現確認は IR と `--backend fast` の `E2002` で実施。`ci:targets`・`gen-docs.mjs`・ワークスペース全体 T2・`check-pr-ready.mjs` は Phase 2 / CI で実施）。
