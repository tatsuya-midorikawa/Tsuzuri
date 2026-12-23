# GB55: `check` が受理する `@cpu` 関数のビルドが、`-O0` の LLVM の内部エラーか、`-O` とターゲットで変わる `E1005` で失敗する

| 項目 | 内容 |
| --- | --- |
| ID | GB55 |
| 分類 | 不具合（受理したプログラムを、一部のターゲットと水準のビルドが拒否する） |
| 優先度 | P2（ビルドが止まるだけで、誤ったコードは作られない。`@cpu` と SIMD を使うプログラムだけで起きる） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | F08・F19・F21・GB39 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（型・水準・ターゲットを変えたビルドの比較で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、LLVM 23.1.8。「進め方」1 と 2 の修正の試作を、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。`@cpu` 関数が呼ぶ関数の中の、256-bit ベクトルを渡す関数値の呼び出しを受理し、中継関数で動かす。今ビルドできるプログラムの IR は変わらない |
| 影響 | native の exe と object。A は Linux x64 と Windows x64 の `-O0` だけで、`"avx512"` を書いた `@cpu` 関数と、AVX-512 のあるビルド機での `--cpu native`。B は、Linux x64 と Windows x64 では `"avx2"` を書いた `@cpu` 関数、Linux Arm64 では `"sve"` を書いた `@cpu` 関数で確かめた（ほかの命令セット名は確かめていない）。macOS・WASM・`--emit llvm` では起きない |
| 主な影響ファイル | `src/driver.rs`（`build_complete_keyed`、`CpuFeatures`）, `src/llvm_cpu.rs`（`multiversion`、`version_at`、`version`）, `tests/multiversion.rs`, `tests/fixtures/cpu_versions/Main.tz`, `tests/cpu_kernels.mjs`, `docs/language/05-control-and-expressions.md`, `docs/architecture/01-overview-and-principles.md` |
| 再現 | 「現状」を参照 |

## 現状

2 つの欠陥は原因が違いますが、どちらも「`check` が受理した `@cpu` 関数のビルドが、一部のターゲットと水準でだけ失敗する」もので、直す場所が、CPU の版の作り方と、版の IR をコンパイルするコマンドに集まっています。行番号は HEAD `53d32133` のものです。どちらも `@cpu` を外せばビルドできます。

### A. マスクを返す関数を `"avx512"` の版から呼ぶと、`-O0` で LLVM が内部エラーで止まる

- 再現プログラム（`Main.tz`）:

```text
def below :: i64 -> mask32x4 = \limit ->
    let lanes: i32x4 = Simd.of_lanes4 0i32 1i32 2i32 3i32
    Simd.lt lanes (Simd.splat (limit as i32))

@cpu ["avx512"]
def count :: i64 -> i64 = \limit ->
    let hits = below limit
    if limit > 0 then Int.count_ones (Simd.to_bitmask hits) else 0

def main :: unit -> i32 = \() ->
    do! IO.puts (count 3)
    0
```

- 実際の結果: `tsuzuri check` は、`--target x86_64-unknown-linux-gnu` を付けても受理します。x86-64 の Linux 向けと Windows 向けのどちらも、`-O0` のビルドでは clang が次のエラーで止まります。`-O1` と `-O3` ではコンパイルできます。

```text
fatal error: error in backend: Cannot emit physreg copy instruction
```

- 期待する結果と根拠: `-O0` でもビルドでき、`3` を表示するはずです（macOS arm64 では `3` です）。`docs/language/05-control-and-expressions.md` の「CPU ごとの関数の版（`@cpu`）」が `E1005` にするのは 256-bit ベクトルの受け渡しだけで、`mask32x4` は当たりません。

- 原因: LLVM の誤りです。clang は `-O0` で、命令を速く選ぶ FastISel を使います。AVX-512 を使う関数で、`<4 x i1>` などのマスクを返す呼び出しの結果を別の基本ブロックで使うと、FastISel が、LLVM の後段で命令にできないレジスタ間のコピーを作ります。コンパイラは同じ誤りを、組み込みの比較と `Simd.splat` については、補助関数を呼ばずにその場で展開して避けています（`src/llvm_simd.rs` の 867〜900 行と 956〜957 行、`src/llvm/emitter_expr.rs` の 5995〜5998 行）。利用者の関数の呼び出しは避けていません。

- 同じ原因のほかの形: 5 種類のレーン数のマスクのどれでも起きます。マスクの入ったレコードかタプルを返す関数、マスクを返すラムダ式の呼び出しでも起きます。マスクを運ぶ union を返す関数、配列の要素、`Simd.select` と `Simd.replace` の結果では起きません。`--cpu native` では、AVX-512 のあるビルド機で `@cpu` がなくても起きます（clang に同じ機能を渡して確かめた）。

### B. 256-bit ベクトルを関数値で渡す関数を呼ぶと、`check` ではなくビルドが `E1005` を出す

- 再現プログラム（`Main.tz`）:

```text
def twice :: (i32x8 -> i32x8) -> i32x8 -> i32x8 = \f v -> f (f v)

@cpu ["avx2"]
def total :: ref [i32] -> i32 = \data ->
    let v: i32x8 = Simd.load data 0
    Simd.sum_lanes (twice (\x -> x + x) v)

def main :: unit -> i32 = \() ->
    let data = Array.init 8 (\k -> k as i32)
    do! IO.puts (total (ref data))
    0
```

- 実際の結果: `check` は `--target x86_64-unknown-linux-gnu` を付けても受理し、macOS arm64 では `112` を表示します。x86-64 の Linux 向けと Windows 向けの `-O0` のビルドは、次のエラーになります。指す場所は `twice` の `f` の呼び出しではなく、`total` の `def` です。`"avx2"` を `"sve"` に変えると、Linux Arm64 向けの `-O0` のビルドが同じエラーになります。

```text
Main.tz:4:5: error[E1005]: a '@cpu' function cannot pass a SIMD vector wider than 128 bits through a function value or an extern: its versions pass such vectors in different registers; call a named Tsuzuri function
```

- 同じ原因のほかの形: どれも `check` は受理します。最適化で関数値の呼び出しが消えるかどうかで、水準ごとの結果が変わります。

| `@cpu ["avx2"]` の関数の本体 | arm64 の結果 | x86-64 向けのビルド |
| --- | --- | --- |
| 上の `twice` | `112` | `-O0` は `E1005`、`-O1` と `-O3` は成功 |
| `Simd.sum_lanes (List.fold (\acc k -> acc + at k) (Simd.splat 0i32) [\|0, 8\|])`（`at` は `let at: i64 -> i32x8 = \k -> Simd.load data k`。`data` は 0〜15） | `120` | `-O0`・`-O1`・`-O3` で `E1005` |
| `Simd.sum_lanes (Array.fold f (Simd.splat 0i32) [1, 2])`（`f` は `@cpu` 関数の引数。`\acc k -> acc + Simd.splat (k as i32)` を渡す） | `24` | `-O0`・`-O1`・`-O3` で `E1005` |
| `Maybe.map (\v -> v + v) (Some (at data 1))` の中身の `Simd.sum_lanes`（`at` は `Simd.load data k` を返す、名前の付いた関数） | `72` | `-O0` でも成功（`Maybe.map` が関数値ごとに特殊化される） |

- 期待する結果と根拠: 仕様の「CPU ごとの関数の版（`@cpu`）」は、「本体は 256-bit ベクトルを渡す関数値を呼べません（いずれも `E1005`。ジェネリック関数は具体化した型で検査します）」と定めます。`total` の本体が呼ぶのは名前の付いた `twice` だけなので、この規則には当たりません。続く「256-bit ベクトルを渡して直接呼ぶ関数は同じ命令セットでコンパイルし」は、`twice` の AVX2 版を作ると定めるだけで、その中の関数値の呼び出しが拒否されるとは書いていません。どう読んでも、受理するかどうかが `-O` で変わるのは誤りです。

- 原因: 2 つの検査の範囲が違います。
  - 型検査の `validate_cpu_functions`（`src/check.rs` の 10231〜10275 行）は、`@cpu` 関数自身のシグネチャと本体だけを見ます。
  - ビルドの `multiversion`（`src/llvm_cpu.rs` の 200〜249 行）は、256-bit ベクトルを渡す直接の呼び出しを、呼び出し先の中まで順にたどります。最適化後の IR に関数値の呼び出しが残っていて、256-bit ベクトルを渡していれば、219〜225 行で `E1005` にします。ビルド先で選択できない命令セット名は無視されるので、`"avx2"` だけを書いた関数は、Arm64 のビルドでは検査されません。
  - x86-64 では、検査をなくすだけだと値が壊れます。関数値の指す関数は portable 版で、`<8 x i32>` を `xmm` 2 つで受け取りますが、AVX2 版の `twice` は `ymm` 1 つで渡すからです。Linux Arm64 では、portable 版と SVE 版が 256-bit ベクトルを同じレジスタで渡すので（LLVM が使う位置を比べて確かめた）、`E1005` は要りません。

- 見つけ方: A と B は、型・水準・ターゲットを変えたビルドの結果を比べて見つけました。モデルは原因の説明に要らないので、付録はありません。A の x86-64 向けの結果は、コンパイラが作った IR を macOS arm64 の clang で各ターゲット向けにコンパイルして確かめました。B の `E1005` は、macOS arm64 で `--target` を付けたビルドの結果です。Linux と Windows の実機と、AVX-512 の版の実行は確かめていません。

## 進め方

1. A: `src/driver.rs` の `build_complete_keyed` で、次の条件がそろうときに、プログラムの IR をコンパイルする clang に `-mllvm -fast-isel=false` を渡します。コンパイルする場所は、ユニットごとのもの（6038 行付近）と、リンクと一緒のもの（6339 行付近）です。
   - 条件は、ビルド先が x86-64 で、水準が `-O0` で、`module.functions` のどれかの `cpu` に `avx512` の水準があるか、`--cpu native` のビルド機に AVX-512F があることです。`CpuFeatures` に `avx512f` を足して判定します。C ランタイムと、条件に当たらないプログラムのコマンドは変えません。
   - 6291 行のコンパイルは `-O1` 以上でしか使われないので、変えません。`tsuzuri test` と `tsuzuri bench` は CPU の版を作らないので、これも変えません。
   - 試作では、上のプログラム、ほかの 4 種類のレーン数、レコード・タプル・ラムダ式の形の IR が、このオプションを付けた `-O0` でどれもコンパイルでき、`"avx512"` を書かないプログラムと `-O3` のコマンドは変わりませんでした。`tests/fixtures/cpu_versions` の IR では、clang の CPU 時間は 0.07〜0.08 秒から 0.09〜0.10 秒に、object は 93,096 バイトから 93,560 バイトに増えました。同梱のツールチェーンの clang（`zig cc`）がこのオプションを受け取るかは確かめていないので、先に確かめます。
   - 組み込みの演算をその場で展開する今の処理は残します。`Simd.eq` などを補助関数に戻す理由がないからです。
2. B: D1 の既定案では、`multiversion` の `E1005` のうち関数値の呼び出しの分を、中継関数の呼び出しに替えます。中継関数は、呼び出しの型（引数と結果の LLVM の型の並び）ごとに 1 つ作る、portable な内部関数です。関数のアドレスと、引数を入れた場所、結果を書く場所をポインターで受け取り、引数を読んで、portable の規約で関数値を呼び、結果を書きます。256-bit ベクトルがレジスタで版の境界を越えないので、値は壊れません。`twice` の中継関数は次のとおりです。

```text
define internal void @"tz.cpu.relay.0"(ptr %f, ptr %a, ptr %out) noinline {
  %x = load <8 x i32>, ptr %a, align 16
  %p1 = getelementptr inbounds { <8 x i32>, ptr, i1 }, ptr %a, i32 0, i32 1
  %env = load ptr, ptr %p1
  %p2 = getelementptr inbounds { <8 x i32>, ptr, i1 }, ptr %a, i32 0, i32 2
  %borrowed = load i1, ptr %p2
  %r = call <8 x i32> %f(<8 x i32> %x, ptr %env, i1 %borrowed)
  store <8 x i32> %r, ptr %out, align 16
  ret void
}
```

   - 呼び出しの最後の 2 つの引数（環境と、環境を借りて呼ぶかを表す `i1`）も、ほかの引数と同じく渡します。`i1` は呼び出しごとに `true` と `false` のどちらもあるので、中継関数に定数で書きません。
   - 引数を 2 つ取る関数値は、引数 1 つごとに呼ばれます。`List.fold` の `\acc k -> …` では、`acc` を受け取って関数値を返す呼び出しと、ベクトルを返す呼び出しの両方を、別の中継関数に替えます。
   - `"target-features"` を付けず、`noinline` にします。版の中に展開されると、版の規約で呼ぶことになるからです。引数と結果の `alloca` は、ループの中で増えないように、版の入口のブロックに置きます。
   - この処理は `with_vector_alignment` の後に動くので、中継関数と版に書く、256-bit ベクトルの load と store には、自分で `align 16` 以下を書きます。
   - 試作を当てたコンパイラで、上の 4 つのプログラムは、x86-64 向けの `-O0` と `-O3` のどちらでも、`baseline` と `avx2` の版が同じ値（`112`・`120`・`24`・`72`）を表示しました（IR を x86-64 の macOS 向けにコンパイルし、Rosetta 2 で実行した）。`"sve"` に変えた `twice` も、Linux Arm64 向けの IR をコンパイルできました（実行はしていない）。
   - Linux Arm64 の SVE 版でも同じ中継関数を使います。渡し方は portable 版と同じなので要りませんが、ターゲットで規則を分けないためです。
   - 中継関数の名前と並びは、IR に現れる順に決めます。`musttail` の付いた呼び出しは置き換えられないので、`E1005` のまま残します。`extern` の呼び出しも、今の `E1005` のままにします。
   - 今ビルドできるプログラムには、替える呼び出しがないので、IR は変わりません（`tests/fixtures/cpu_versions` で、x86-64 と Arm64 の Linux 向けの `-O0` と `-O3` を確かめた）。
3. 仕様の「CPU ごとの関数の版（`@cpu`）」に、「`@cpu` 関数から呼ぶ関数の中では、256-bit ベクトルを渡す関数値を呼べる。呼び出し先の関数値は portable 版で動く」を足します。`docs/architecture/01-overview-and-principles.md` の 267 行の「関数値や extern へ渡す呼び出しは `E1005` にします」も直し、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs` の `@cpu` のページにも同じ文を足します。
4. 回帰テスト: `tests/multiversion.rs` の 485〜509 行（`apply_wide` を呼ぶ `bad_root` が `E1005` になるテスト）を、ビルドが成功し、`apply_wide` の AVX2 版が中継関数を呼ぶことのテストに変えます。`tests/fixtures/cpu_versions/Main.tz` に A の `count` と B の `total` を足し、`tests/cpu_kernels.mjs` の期待する行を直します。このテストは CI の Linux x64 で、`-O0` と `-O3` の、CPU が持つ版をすべて実行します。`-fast-isel=false` を渡す条件は、`src/driver/tests.rs` の単体テストで確かめます。

## 決定事項

- **D1**（既定案）: 受理する。`@cpu` 関数の本体が関数値で 256-bit ベクトルを渡す形は今の `E1005` のままにし、呼び出し先の中の関数値の呼び出しは、中継関数を通して動かす。仕様の今の文と `check` の今の判定に合い、`-O` とターゲットによって結果が変わらない。関数値の呼び出しが 1 段増え、ベクトルがメモリを通る。
  - 選ばない案 1: `check` が呼び出し先の中も型でたどり、`E1005` にする。今 `-O0` でもビルドできる `Maybe.map` の形と、macOS や `-O1` 以上で動いている `twice` の形が、新しく拒否される。
  - 選ばない案 2: 版を作れない関数を portable 版だけにする。書いた命令セットが、診断なしで使われなくなる。
  - 選ばない案 3: 今の `E1005` を仕様に書くだけにする。受理するかどうかが `-O` で変わるままになる。

## 受け入れ条件

- [ ] A: `Main.tz` と、`below` の型をほかの 4 種類のレーン数のマスクにした形、`below` がレコード・タプルでマスクを返す形、マスクを返すラムダ式を呼ぶ形が、Linux x64 と Windows x64 の `-O0`・`-O1`・`-O3` でビルドできる。Linux x64 で `tsuzuri run -O0 Main.tz` が `3` を表示する。
- [ ] A: `@cpu` に `avx512` を書かない、`--cpu native` でないプログラムと、`-O1` 以上のビルドでは、clang のコマンドが修正の前後で変わらない。
- [ ] B: 表の `twice`・`List.fold`・`Array.fold`・`Maybe.map` の 4 つのプログラムが、Linux x64 の `-O0` と `-O3` で、`TSUZURI_CPU_FORCE` が `baseline` のときも `avx2` のときも、`112`・`120`・`24`・`72` を表示する。`"avx2"` を `"sve"` に変えた `twice` のプログラムが、`--target aarch64-unknown-linux-gnu` の `-O0` と `-O3` で `E1005` にならない。
- [ ] B: `@cpu` 関数の本体が 256-bit ベクトルを関数値で直接渡す形は、今と同じく `check` で `E1005` になる（`tests/multiversion.rs` の `cpu_attributes_are_validated`）。
- [ ] `tests/fixtures/cpu_versions` の今の 3 つの関数の IR が、修正の前後で変わらない。
- [ ] `cargo nextest run --locked --test suite_codegen multiversion::` と、Linux x64 の `node tests/cpu_kernels.mjs target/debug/tsuzuri` が通る。

## 対象外

- `mask8x32`（`<32 x i1>`）を、版の境界で広い型とみなすこと。GB39 で直す。後から入る方が、`mask8x32` を渡す関数値の呼び出しも中継関数を通すようにする。
- `@cpu` 関数の本体と `extern` で、256-bit ベクトルを関数値や C の関数に渡せるようにすること。
- LLVM の FastISel の修正。
