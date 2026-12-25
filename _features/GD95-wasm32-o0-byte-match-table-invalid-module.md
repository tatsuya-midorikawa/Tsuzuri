# GD95: wasm32 の `-O0`（LLVM バックエンド）で、要素が 1 バイトの静的な表（`match` の定数表と固定長配列の定数）を `i64` の添字で読むコードが出力され、`i32.load8_u` に `i64` のアドレスを渡す不正な WebAssembly モジュールになる

| 項目 | 内容 |
| --- | --- |
| ID | GD95 |
| 分類 | 不具合（誤コンパイル。型検査を通るプログラムから、WebAssembly の検証で拒否されるモジュールを出力する） |
| 優先度 | P2（`tsuzuri test --target wasm32` の既定の設定で起きるが、ホストがモジュールの読み込みを拒否するので誤った値は計算されず、`-O1` 以上では起きない。同じ症状の [G76](_completed/G76-wasm64-o0-overflow-hit-i32-gep.md) も P2） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW21](../_perfs/PW21-wave21-p2-codegen-tail-calls-wasm-coverage-and-compile-time.md) |
| 関連 | [G76](_completed/G76-wasm64-o0-overflow-hit-i32-gep.md)（wasm64 の `@tsuzuri_overflow_hits` で同じ種類の不具合を直したチケット）, [PR14](../_perfs/_completed/PR14-const-array-length-facts-and-static-indexing.md)（`[T]` の定数の添字に wasm32 用の `i32` の添字を入れたチケット）, [A16](_completed/A16-fixed-arrays.md)（固定長配列）, [PB42](../_perfs/_completed/PB42-windows-arm64-coff-fast-backend-and-default-o0-fast-build.md)（`--backend` を付けない `-O0` のビルドが高速バックエンドを先に試すようにしたチケット）, [GA75](_completed/GA75-match-i128-switch-wrong-arm-at-o0-aarch64.md)（同じ `match` のコード生成の別の不具合。表を使わない `switch i128` の修正で、どちらを先に直しても、もう一方の修正の内容は変わらない）, [GB49](GB49-elementary-functions-exceed-one-ulp.md)（`math.ll` の表の添字が同じ理由で wasm32 の `-O0` のモジュールを無効にすることを、「進め方」の注意に書いている） |
| 親 | [PW21](../_perfs/PW21-wave21-p2-codegen-tail-calls-wasm-coverage-and-compile-time.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（CTL-013 と `docs/language.md` 1173 行目・1176 行目が定める動作を wasm32 の `-O0` でも満たす修正。言語仕様と公開 API は変えない） |
| 影響 | wasm32 の `-O0` で Clang を通るビルド（`tsuzuri test --target wasm32` の既定と、`tsuzuri build --target wasm32 -O0` に `--backend llvm`・`-g`・`--wasm-feature`・`--overflow-report` を付けたビルド）のうち、次のどちらかを含むプログラム。(1) 結果が `ubyte`・`i8`・`bool`・`unit` の定数で、定数表になる `match`。(2) 要素が 1 バイトの固定長配列の定数（`const T: [ubyte; N]` など）を、実行時に決まる添字で読む式。該当する関数が 1 つあると、モジュール全体が読み込めず、同じファイルのすべてのテストが失敗する |
| 主な影響ファイル | `src/llvm_control.rs`（`lookup_match`）, `src/llvm/emitter_expr.rs`（`fixed_pointer`、`static_indexed_pointer`）, `tests/control.rs`, `tests/control.mjs`, `tests/fixtures/control/Main.tz` |
| 再現 | 「現状」を参照 |

## 現状

wasm32 のメモリ命令のアドレスは `i32` です。LLVM の WebAssembly 向けの `-O0` の命令選択（FastISel）は、グローバル変数を基底とし、要素が 1 バイトで、添字が変数の `getelementptr` を見つけると、グローバル変数のアドレスを `i32.load8_u` の即値に入れ、添字のレジスタをそのままアドレスのオペランドにします。このとき添字の幅は変換されないので、添字が `i64` だと `i32.load8_u` に `i64` が渡ります。

コンパイラはこの制約を知っていて、`[T]` の定数を読む `static_indexed_pointer`（`src/llvm/emitter_expr.rs:3084-3123`）では、wasm32 のときだけ添字を `i32` に切り詰めています（`:3106-3119`。理由は `:3107-3109` のコメントにあります）。次の 2 つの経路には、この処理がありません。

再現の共通事項は次のとおりです。

- コマンドの `tsuzuri` は `target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`）です。ホストは macOS arm64、Clang は `/usr/bin/clang`（Apple clang 21.0.0）、Node.js は v26.15.1 です。Linux と Windows のホスト、同梱ツールチェーンの LLVM では実行していません。
- 各プログラムを `Main.tz` だけを置いたディレクトリに保存し、そのディレクトリで実行しました。
- `TSUZURI_CLANG` に Homebrew の clang 23.1.7 を指定しても、経路 1 の再現は同じ `CompileError` になりました。Apple の版だけで起きる動作ではありません。

期待する動作の根拠は次の記述です。どれも、ターゲットや最適化レベルによる例外を定めていません。

- `spec/rules/CTL.md` 19 行目の CTL-013: "`match` MUST try the arms in order and run the first arm whose pattern matches and whose guard holds."
- `docs/architecture.md` 1068 行目: 「密な整数定数の match 結果に対しては、最大 256 要素かつ密度 1/2 以上の条件を満たす場合に静的ジャンプテーブルを生成し」「ジャンプテーブルの範囲外の値も明示的な既定節（default）へ確実に分岐します。」
- `docs/architecture.md` 2548 行目は、制御構文のテストが「ネイティブおよび WASM の `-O0`／`-O3`」で「密なジャンプテーブルの境界外アクセス」を実行すると書いています。
- `docs/language.md` 1173 行目: 「値が「Copy な静的対象データ」だけでできた定数は、バイナリに読み取り専用の 1 つの実体（`.rodata` 静的データ）として置かれます。読むだけの使い方と `ref` での借用は、定数を作り直さずにその実体を直接指します。」1176 行目は、その使い方に「添字 `C[i]`」を挙げています。

### 経路 1: `match` の定数表（`src/llvm_control.rs:618-682`）

- `lookup_match` は、`match` の結果の型が整数・`bool`・`unit` で（`:626`）、既定の節があり（`:633`）、どの節の結果も定数で（`:633`、`:644`）、リテラルの最小から最大までの幅が 4〜256 かつリテラルの個数の 2 倍以下（`:637-640`）のとき、節の結果を `@tz.match.table.N` に並べて添字で読みます。
- 添字は、対象の型によらず `i64` に変換され（`:655-659`）、`getelementptr inbounds [{width} x {ty}], ptr {name}, i64 0, i64 {index}` と `load` が出力されます（`:670-673`）。この関数は `self.globals.wasm` と `self.globals.memory64` を参照しません。

再現 1:

```text
def pick :: own i64 -> ubyte
fn pick n =
    match n with
    | 0 -> 10ubyte
    | 1 -> 20ubyte
    | 2 -> 30ubyte
    | 3 -> 200ubyte
    | _ -> 255ubyte

test "pick" = assert (pick 0 == 10ubyte && pick 3 == 200ubyte && pick 7 == 255ubyte && pick (-5) == 255ubyte)
test "unrelated" = assert (1 + 1 == 2)
```

| コマンド | 結果 |
| --- | --- |
| `tsuzuri test Main.tz --target wasm32`（`test` の既定は `-O0`） | `not ok 1 - Main pick`、`not ok 2 - Main unrelated`、`0 passed; 2 failed; 0 ignored`、`error[E2006]: 2 tests failed`。終了コード 1。どちらのテストの失敗理由も `CompileError: WebAssembly.Module(): Compiling function #0 failed: i32.load8_u[0] expected type i32, found local.get of type i64 @+176` |
| `tsuzuri test Main.tz --target wasm32 -O1`（`-O3` も同じ） | `2 passed; 0 failed; 0 ignored`。終了コード 0 |
| `tsuzuri test Main.tz --target wasm64`、`tsuzuri test Main.tz` | `2 passed; 0 failed; 0 ignored`。終了コード 0 |

期待する結果は、どのコマンドでも `2 passed; 0 failed; 0 ignored` です。`pick` を呼ばない `unrelated` も、同じモジュールに入るので失敗します。

### 経路 2: 固定長配列の定数の添字（`src/llvm/emitter_expr.rs:5206-5211`）

- 固定長配列の要素を読む式（`:3940-3964`）と、要素の場所を求める `emit_place`（`:4351-4360`）は、`fixed_element_pointer`（`:5216-5230`）で境界を検査してから `fixed_pointer` を呼びます。
- トップレベルの `const` の固定長配列では、基底が `@tz.static.N` になります（`:4302-4309`。`[T]` の定数だけがスタックへ置いたヘッダを経由します）。`fixed_pointer` は、基底とターゲットによらず `getelementptr inbounds {配列型}, ptr {base}, i64 0, i64 {index}` を出力します。
- この経路は、経路 1 を確かめるときに見つけたものです。形式モデルは扱っていません。

再現 2:

```text
const TABLE: [ubyte; 4] = [10, 20, 30, 200]

def pick :: own i64 -> ubyte
fn pick n = if n >= 0 && n < 4 then TABLE[n] else 255ubyte

test "pick" = assert (pick 0 == 10ubyte && pick 3 == 200ubyte && pick 7 == 255ubyte)
test "unrelated" = assert (1 + 1 == 2)
```

`tsuzuri test Main.tz --target wasm32` は、2 つのテストとも同じ `CompileError`（位置は `@+213`）で失敗し、終了コード 1 です。`--target wasm32 -O3`、`--target wasm64`、ターゲットの指定なしでは `2 passed; 0 failed; 0 ignored` で、これが期待する結果です。

### `build` の結果

再現 1 と再現 2 の `test` の行を消し、`def pick` を `export def pick` に変えたプログラムを `tsuzuri build Main.tz --target wasm32 <オプション> --no-cache -o out.wasm` でビルドし、`WebAssembly.validate` で調べました。2 つのプログラムの結果は同じです。`build` はどの場合も終了コード 0 で、診断を出力しません。

| オプション | `WebAssembly.validate` |
| --- | --- |
| `-O0 --backend llvm`、`-O0 -g`、`-O0 --wasm-feature simd128` | `false` |
| `-O0`（高速バックエンドが先に試される）、`-O0 --backend fast` | `true` |
| `-O1`、`-O3` | `true` |
| `--target wasm64 -O0 --backend llvm` | `true` |

経路 1 のプログラムは、`-O0` に `--wasm-feature threads`、`--wasm-feature jspi`、`--overflow-report` を付けても `false`、`-O0 --trap-info`、`-Os`、`-O` なし（既定は `-O3`）では `true` でした。`tsuzuri test --target wasm32 --backend fast` は `E2000`（`--backend fast tests only the native target; use --backend llvm to test a WebAssembly target`）になります。wasm32 の `test` でこの失敗を避けるには、`-O1` 以上を指定するか、表の要素を 2 バイト以上の型に変えます。

### 起きる条件と起きない条件

`tsuzuri test Main.tz --target wasm32`（`-O0`）の結果です。表のどのプログラムも、wasm32 の `-O1`・`-O3`、wasm64 の `-O0`、ネイティブの `-O0` では期待どおりの値になりました。

| 変えた点 | wasm32 の `-O0` |
| --- | --- |
| 経路 1: 結果の型が `ubyte`、`i8`、`bool`、`unit` | `CompileError` |
| 経路 1: 結果が `ubyte` で、対象の型が `i32`、`i128` | `CompileError` |
| 経路 1: 結果が `bool` で、対象が `ubyte`、または 6 ケースの共用体の 4 ケースと `_` | `CompileError` |
| 経路 1: 結果の型が `i16`（表の要素が 2 バイト） | 成功 |
| 経路 1: リテラルの節が 3 個（表にならず `switch` になる） | 成功 |
| 経路 1: 共用体の全ケースを書き、`_` がない（既定の節がないので表にならない） | 成功 |
| 経路 2: 要素が `ubyte`、`bool`、`ubyte` の欄を 1 つ持つレコード | `CompileError` |
| 経路 2: `TABLE[n + 1]`、`TABLE[^n]`、`for i in 0 ..< 4` の中の `TABLE[i]`、`let view = ref TABLE` の後の `view[n]` | `CompileError` |
| 経路 2: 要素が `i16`、添字がリテラル（`TABLE[2]`） | 成功 |
| 経路 2: `TABLE[1][n]`、`TABLE[row][n]`（`[[ubyte; 4]; 2]`）、レコードの定数の欄 `CONFIG.table[n]` | 成功 |
| 固定長配列の局所変数（基底がスタック）、`ref [ubyte; 4]` の引数で受け取った定数、固定長配列の定数のスライス | 成功 |
| `[ubyte]` の定数の添字（`static_indexed_pointer` を通る）、`u8"..."` と `"..."B` の添字 | 成功 |

- `TABLE[1][n]` と `CONFIG.table[n]` が成功するのは、基底を求める `getelementptr` と添字の `getelementptr` の間に境界検査の分岐が入り、別の基本ブロックになるためです。同じ 2 つの `getelementptr` を 1 つの基本ブロックに並べた IR を `/usr/bin/clang --target=wasm32-unknown-unknown -O0 -S` に渡すと、`local.get 0` の後に `i32.load8_u .Lt+4` が続く、同じ不正なコードになりました。
- `tests/fixtures/` の `Main.tz` のうち、`--target wasm32 -O0 --backend llvm` でビルドできた 148 個は、どれも `WebAssembly.validate` を通りました。1 バイトの要素の表をこの経路で読む fixture がないので、今のテストはこの不具合を検出しません。

### 形式モデルでの反例

モデルは、要素の幅・添字の型・ターゲットから、メモリ命令に渡るアドレスの型を求めます。FastISel の規則（`addressOperandTy`、`address_operand_ty`）は、コンパイラのコメントと実行結果から書いた定義で、LLVM のソースから証明したものではありません。

```text
theorem lookup_match_valid_wasm32_iff :
    ∀ e, validModule .wasm32 (lookupMatch .wasm32 e) = decide (stride e ≠ 1)
theorem cex_lookup_match_u8 : validModule .wasm32 (lookupMatch .wasm32 .i8) = false
theorem cex_lookup_match_bool : validModule .wasm32 (lookupMatch .wasm32 .i1) = false
```

```text
let lookup_match_valid_iff (t: target) (b: elem_bits)
  : Lemma (valid t (lookup_match t b) <==> (t = Wasm64 \/ b > 8))
let cex_lookup_match_u8 : unit = assert_norm (valid Wasm32 (lookup_match Wasm32 8) = false)
```

`static_indexed_pointer` の形（wasm32 では `i32`、wasm64 では `i64` の添字）は、どの要素の幅でも正しいことを証明しています（`static_indexed_valid`）。`lookup_match` に同じ変換を足した形も、両方のターゲットで正しくなります（`lookup_match_fixed_valid`）。

## 進め方

1. **グローバル変数の添字をポインタ幅にする関数を 1 つ作ります（`src/llvm/emitter_expr.rs`）**
   - `static_indexed_pointer` の `:3110-3114` を、`FunctionEmitter` のメソッドに切り出します。`i64` の添字を受け取り、`self.globals.wasm && !self.globals.memory64` のときは `("i32", 切り詰めた添字)` を、それ以外は `("i64", 元の添字)` を返します。添字が `i32` に収まるリテラルのときは、今と同じく `trunc` を出力せずにそのまま使います。
   - 切り詰めは、範囲の検査の後に置きます。`lookup_match` は対象の型の幅のまま `icmp ule` で（`:649`）、`fixed_element_pointer` は `i64` の `icmp ult` で（`:5226`）検査し、静的データは合計 4 MiB までなので、検査を通った添字は `i32` に収まります。
   - `:3107-3109` のコメントをこの関数へ移し、対象が `@tz.static.*.data` だけではないことと、確認した版（Apple clang 21.0.0、clang 23.1.7）を書きます。
2. **3 か所から使います**
   - `static_indexed_pointer`（`:3106-3119`）: 出力する IR は変わりません。
   - `lookup_match`（`src/llvm_control.rs:670-672`）: `getelementptr inbounds [{width} x {ty}], ptr {name}, {ity} 0, {ity} {index}` にします。`:655-659` の `i64` への変換は残します。`i8`・`i16` の対象を直接 `getelementptr` に渡すと、添字が符号付きとして読まれるためです。
   - `fixed_pointer`（`:5206-5211`）: `base` が `@` で始まるときだけ、同じ形にします。スタックの固定長配列（`%` で始まる基底）は不具合が起きないので、IR を変えません。`:5224-5228` の境界検査を、範囲の証明で省く変更を将来入れると、「起きる条件と起きない条件」で述べた `TABLE[1][n]` の形でも不具合が起きます。このことを `fixed_pointer` のコメントに書きます。
   - 要素が 2 バイト以上の表でも、wasm32 では同じ `i32` の添字にします。`static_indexed_pointer` と同じ扱いになり、要素の幅による分岐が要りません。
3. **修正の効果と、最適化後のコードが変わらないことを確かめます**
   - 起票時に、コンパイラが Clang に渡す IR の `@tz.match.table.N` と `@tz.static.N` の `getelementptr` を手順 2 の形に書き換えて試しました。「起きる条件と起きない条件」の `CompileError` のプログラムは、wasm32 の `-O0` と `-O3` で期待どおりの値になりました。範囲外の添字 `TABLE[4294967296]` は、書き換えた後もトラップしました。
   - 手順 4 の 3 つの関数だけのプログラムでは、`-O1`・`-O2`・`-O3`・`-Os` の wasm32 のモジュールが、書き換えの前後でバイト単位で一致しました。`tests/fixtures/control` の `-O3` の最適化後の IR も、値の名前のほかは同じでした。
   - 修正後のコンパイラで、手順 4 の 3 つの関数の wasm32 `-O3` のモジュールを修正前と比べ、結果を PR の説明に書きます。
4. **回帰テストを足します**
   - 実行のテスト（`tests/fixtures/control/Main.tz` と `tests/control.mjs`）: `dense_holes`（`tests/fixtures/control/Main.tz:356-363`）の後に次の宣言を足します。

     ```text
     def byte_arm :: own i64 -> ubyte
     fn byte_arm n =
         match n with
         | 0 -> 1uy
         | 1 -> 127uy
         | 2 -> 128uy
         | 3 -> 255uy
         | _ -> 7uy

     def bool_arm :: own i32 -> bool
     fn bool_arm n =
         match n with
         | 4 -> false
         | 5 -> true
         | 6 -> false
         | 7 -> true
         | _ -> false

     const EDGE_BYTES: [ubyte; 4] = [0, 127, 128, 255]

     export def dense_bytes :: own i64 -> i64
     fn dense_bytes n = byte_arm n as i64

     export def dense_bools :: own i32 -> i64
     fn dense_bools n = if bool_arm n then 1 else 0

     export def static_bytes :: own i64 -> i64
     fn static_bytes n = if n >= 0 && n < 4 then EDGE_BYTES[n] as i64 else 7
     ```

   - `tests/control.mjs:188-190` の後に `cases.push` を足します。`dense_bytes` と `static_bytes` は `min`・`-1n`・`0n`〜`4n`・`1n << 32n`・`max`、`dense_bools` は `-(2 ** 31)`・`0`・`3`〜`8`・`2 ** 31 - 1` で呼びます。期待する値は、`dense_bytes` が `0n`〜`3n` で `1n`・`127n`・`128n`・`255n`、`static_bytes` が `0n`・`127n`・`128n`・`255n`、どちらもそれ以外で `7n`、`dense_bools` が `5` と `7` で `1n`、それ以外で `0n` です。
   - `tests/control.mjs:544` の wasm32 のビルドは、`-O0` では高速バックエンドを使うので、この不具合を検出しません。`-O0` のときは、今のビルドに加えて `--backend llvm` を付けたビルドも作り、同じ `cases` と `traps` を実行します。起票時に `tests/control.mjs` の写しで `:544` に `--backend llvm` を付けて試したところ、今のコンパイラでは `CompileError` で失敗し、手順 3 の書き換えをした IR では 738 件が通りました。
   - `tests/control.mjs:466` が作る wasm32 の IR（`wasmIr`）に、`/getelementptr (inbounds )?(\[\d+ x )?i[18]\]?, ptr @[\w.]+(, i64 0)?, i64 %/` に一致する行がないことを確かめます。この正規表現は、手順 4 の 3 つの関数の修正前の IR では 3 行に一致し、`tests/fixtures/` の 176 個の wasm32 `-O0` の IR では 0 行でした。
   - IR のテスト（`tests/control.rs`。`suite_frontend` の `control` モジュール）: `byte_arm` と `EDGE_BYTES` を使うソースで、wasm32（`llvm::emit_target(&module, llvm::Entry::Library, true)`）では `@tz.match.table.` と `@tz.static.` の添字が `i32 0, i32 %`、ネイティブ（`accepts`）では `i64 0, i64 %` になることを確かめます。wasm64 は、`test` 宣言を 1 つ足したソースで `llvm::emit_test_runner_with` に `TestRunnerOptions { wasm: true, memory64: true, .. }` を渡し（`tests/value_layout.rs:726-734` と同じ方法）、`i64 0, i64 %` のままであることを確かめます。
5. **文書を更新します**
   - `docs/architecture/05-llvm-wasm-and-abi.md` 81 行目（`static_indexed_pointer` の説明）に、wasm32 ではグローバル変数の添字を `i32` にすることと、対象が `[T]` の定数、固定長配列の定数、`match` の定数表の 3 つであることを足し、`node scripts/gen-docs.mjs` を実行します。
   - `docs/language.md` と `tsuzuri-docs` は、書かれているとおりの動作に戻るだけなので変えません。PR の説明に、更新するページがないと書きます。

## 受け入れ条件

- [ ] 再現 1 と再現 2 の `tsuzuri test Main.tz` が、`--target wasm32` と `--target wasm64` の `-O0`・`-O1`・`-O3`、ネイティブの `-O0`・`-O3` で `2 passed; 0 failed; 0 ignored`、終了コード 0 になる。
- [ ] 「`build` の結果」の 2 つのプログラムが、wasm32 の `-O0 --backend llvm`、`-O0 -g`、`-O0 --wasm-feature simd128`、`-O0 --backend fast`、`-O3` で `WebAssembly.validate` を通る。
- [ ] 「起きる条件と起きない条件」の表で `CompileError` だった形が、`tsuzuri test Main.tz --target wasm32` で通る。
- [ ] `const TABLE: [ubyte; 4]` に対する `TABLE[n]` が、`n = 4294967296` のとき、wasm32 の `-O0`・`-O3` とネイティブの `-O0` でトラップする（添字を `i32` に切り詰めてから検査すると `TABLE[0]` を読むので、その誤りを検出する）。
- [ ] `tests/control.rs` に「進め方」4 の IR のテストがあり、`cargo nextest run --locked --test suite_frontend control` が通る。
- [ ] `tests/fixtures/control/Main.tz` と `tests/control.mjs` に「進め方」4 の 3 つの関数、`-O0 --backend llvm` の wasm32 のビルド、IR の正規表現の検査があり、`node tests/control.mjs target/debug/tsuzuri` が通る（`ci.yml` の Linux のジョブも、このスイートを実行する）。
- [ ] `node tests/wasm64.mjs target/debug/tsuzuri` と `node tests/wasm_simd.mjs target/debug/tsuzuri` が通る。
- [ ] `cargo nextest run --locked --workspace`、`node scripts/gen-docs.mjs --check`、`node scripts/check-pr-ready.mjs` が通る。

## 対象外

- `i128`・`i128u` の `match` が AArch64 のネイティブの `-O0` で別の節を実行する不具合は、[GA75](_completed/GA75-match-i128-switch-wrong-arm-at-o0-aarch64.md) で扱います。`switch i128` が原因で、`lookup_match` の表では起きません。
- `src/runtime/math.ll` は変えません。[GB49](GB49-elementary-functions-exceed-one-ulp.md) がこのファイルを作り直すときに同じ形の添字を避ける方法は、そのチケットの「進め方」にあります。
- 引数が 1,000 個を超える関数ができて WebAssembly のモジュールをロードできない不具合は、[GC32](GC32-wasm-more-than-1000-parameters.md) で扱います。
- wasm32 の `simd128` で、レーンごとの論理右シフトが `-O1` 以上で誤った値になる不具合は、[GD84](_completed/GD84-wasm-simd128-lane-logical-right-shift.md) で扱います。
- `src/llvm_bulk.rs:281-300` の `@tz.bytes.repeat_masks` と `@tz.bytes.repeat_rots` は `i64` の添字ですが、`<16 x i8>` を読む `load` で、監査の実行では wasm32 の `-O0` と `simd128` で正しく動いたので変えません。
- `src/llvm_overflow.rs` の `@tsuzuri_overflow_hits` は [G76](_completed/G76-wasm64-o0-overflow-hit-i32-gep.md) で修正済みで、変えません。
- LLVM の FastISel の修正と、`tsuzuri test --target wasm32` を高速バックエンドで実行できるようにする変更は扱いません。
