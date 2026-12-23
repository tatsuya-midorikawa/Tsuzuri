# GB28: 大きいローカル配列でメインスレッドのスタックが溢れると、`trap: stack overflow` を出さずに SIGSEGV で終わる

| 項目 | 内容 |
| --- | --- |
| ID | GB28 |
| 分類 | 不具合（診断。スタックオーバーフローの報告の漏れと、原因を取り違える `E2005` の文面） |
| 優先度 | P3（溢れたプログラムは必ず止まり、メモリは壊れない。失われるのは、直接実行したときの報告の 1 行だけである。1 段で約 200 KiB を超える frame が要る） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | E14・TZ02・A45 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（スタックのモデルを確かめる実行で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正は、ソースの複製に当てて試した。3 は試していない。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（文書が約束する報告を出す。言語の意味は変えない） |
| 影響 | macOS と Linux の native の実行ファイル（`build --emit exe`、`run`）のメインスレッド。macOS arm64 で確かめた。Linux は同じ `stack.c` を使うが、確かめていない。Windows は別の仕組み（例外ハンドラー）を使うので、2 と 3 だけが関係する。オブジェクトとライブラリは、今もハンドラーを持たない |
| 主な影響ファイル | `src/runtime/stack.c`（`tz_stack_fault`）, `src/llvm_abi.rs`（`has_recursion`）, `src/driver.rs`（`stack_runtime`、`E2005` の文面）, `src/test_runner.rs`（`termination_reason`）, `src/runtime/test-runner.mjs`, `src/explain/codes/E2005.md`, `tests/stack_overflow.mjs`, `tests/trap_locations.rs`, `tests/overflow_report.rs`, `docs/language/02-io-trap-debug-test.md`, `docs/language/06-numerics-recursion-abi.md`, `docs/architecture/01-overview-and-principles.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）: 64,000 バイトの配列を 7 つ持つ関数が、100 段再帰します（約 45 MB）。

```text
def table :: i64 -> [i64; 8000] = \seed -> FixedArray.init (\k -> k * seed % 1000)

def rec solve :: i64 -> i64 = \level ->
    if level == 0 then 1
    else
        let a = table (level + 1)
        let b = table (level + 2)
        let c = table (level + 3)
        let d = table (level + 4)
        let e = table (level + 5)
        let f = table (level + 6)
        let g = table (level + 7)
        let at = solve (level - 1) % 8000
        a[at] + b[at] + c[at] + d[at] + e[at] + f[at] + g[at] + level

def main :: unit -> i32 = \() ->
    do! IO.puts (solve 100)
    0
```

- 実際の結果: 既定の `-O3` では、何も表示せずに SIGSEGV（終了コード 139）で終わります（3 回とも）。`-O0` では報告が出ます。スタックを 64 MiB にすると（`ulimit -s 65520`）、正しい値の `3404` を出力します。

```text
$ tsuzuri build Main.tz -o main && ./main; echo $?
139
$ tsuzuri build Main.tz -O0 -o main && ./main; echo $?
trap: stack overflow
134
```

再帰がないプログラムも、報告なしで溢れます。`table` の配列を 14 個持つ関数 `level1`〜`level12` が、順に次の関数を呼ぶプログラム（合計 10.7 MB）は、`-O0` でも `-O3` でも終了コード 139 で終わります。`level1` は次のとおりで、`level2`〜`level11` も番号だけが違います。`level12` は `at` を `seed % 8000` にし、`main` は `level1 1` を表示します。スタックを 64 MiB にすると `6616` を出力します。

```text
def level1 :: i64 -> i64 = \seed ->
    let a = table (seed + 1)
    let b = table (seed + 2)
    // c〜m も同じ形で、加える数を 3〜13 にする
    let n = table (seed + 14)
    let at = level2 (seed + 1) % 8000
    a[at] + b[at] + n[at] + seed    // c[at]〜m[at] も足す
```

`tsuzuri run` は、再帰がないのに次のように表示します。

```text
./Main.tz:1:1: error[E2005]: program terminated with signal: 11 (SIGSEGV); the stack was probably exhausted by deep recursion; reduce the recursion depth or use a loop
```

- 期待する結果と根拠: どちらも `trap: stack overflow` を出し、終了コード 134 で終わるはずです。`docs/language/06-numerics-recursion-abi.md` の「再帰とスタック」: 「再帰を含むプログラムの実行ファイルは、標準エラーに `trap: stack overflow` を出して `abort()` します（`tsuzuri run` は `E2005`）」

- 原因（行番号は HEAD `53d32133` のもの）:

1. **報告する範囲より遠いアドレスで落ちる。** `src/runtime/stack.c` のハンドラー `tz_stack_fault` は、フォールトのアドレスが「スタックの下端の 128 KiB 下から 64 KiB 上まで」（`TZ_STACK_REACH`、`tz_stack_register`）にあるときだけ、溢れと判定します。`solve` の frame は 448,000 バイトを超えます。`tzroutine` を起動しないプログラムの関数にはスタックプローブが付かない（`src/llvm.rs` の `with_stack_probes_for` は `spawning` のときだけ呼ばれる）ので、最初の書き込みが frame の下のほうに当たり、範囲の外で落ちます。
2. **ハンドラーがリンクされない。** `src/driver.rs` の `stack_runtime`（5171 行）は、直接の呼び出しで再帰するか、`tzroutine` のランタイムを使うプログラムにだけ `stack.c` をリンクします。5168 行のコメント「a program without recursion cannot exhaust its stack」と、`docs/architecture/01-overview-and-principles.md` の「性能設計の原則」の「再帰しないプログラムではスタックオーバーフローが発生し得ず」は誤りです。値 1 つは 65,536 バイトまで持てるので、128 個を同時に持てば 8 MiB を超えます。
3. **文面が原因を再帰と決めつける。** `src/driver.rs` の 4274・4278・8363・8367 行と、`src/test_runner.rs` の 921 行は、どの溢れにも「deep recursion」と書きます。再帰のない `tzroutine` が溢れたとき（GC25、GB07、GB09）も同じです。

- 見つけ方: スタックのモデルが 1 MiB のスタックに入ると答えたプログラムを、大きさを増やしながら実行して見つけました。報告の仕組みはモデルに入っていないので、付録はありません。

## 進め方

1. `src/runtime/stack.c` の `tz_stack_fault` で、`context` から、落ちたときのスタックポインター `sp` を読みます（今は `(void)context;` で捨てています）。次の条件も溢れと判定します。`low` は登録したスタックの下端です。

   ```c
   sp < low && low - sp <= 16 * 1024 * 1024 && address >= sp - 16384 && address < low + TZ_STACK_REACH / 2
   ```

   `sp` がスタックの下端より下にあるのは、溢れたときだけです。16 MiB の上限は、`tzroutine` のスタックなど、メインスレッドのスタックより下にある別のスタックの `sp` を除くためです。1 つの frame は、同時に持てるローカルの値が多くても 16 MiB にはなりません【推定】。`sp` の読み方は、macOS と Linux、arm64 と x86-64 の 4 通りが `src/runtime/tzroutine.c` の `TZR_UC_SP`（3161〜3170 行）にあります。Linux では `<ucontext.h>` も読み込みます。

   1 と 2 の修正を macOS arm64 で試すと、`Main.tz` と `level1`〜`level12` のプログラムは、`-O0` と `-O3` の 3 回とも `trap: stack overflow`、終了コード 134 で終わりました。スタックを 64 MiB にすると、どちらも正しい値を出力します。`tests/stack_overflow.mjs` も通ります。

   再帰するプログラムの関数にもスタックプローブを付ける案は採りません。`tzroutine` を起動しないプログラムの生成コードが変わるためです。

2. `src/driver.rs` の `stack_runtime` の条件に、「生成コードの `entry:` ブロックの `alloca` の大きさを、すべての関数で合計すると 1 MiB 以上」を足します。再帰がなければ、1 つの経路に同じ関数は 1 回しか現れないので、合計は最も深い経路より小さくなりません。計算は `has_recursion`（`src/llvm_abi.rs` の 1019 行）と同じ走査でできます。`direct_sections` があるときは、すべてのセクションを合計します。名前の付いた型の定義はほかのセクションにあることがあるので、型もすべてのセクションから集めます。

   `examples` と `benchmarks` のうちビルドできた 54 個のプログラムでは、合計は最大 806,983 バイトなので、`stack.c` を新しくリンクするものはありません（`stack.c` をいつもリンクすると、ビルドが 20〜60 ms 延びると `docs/architecture/01-overview-and-principles.md` が書いています）。

3. `E2005` の 4 か所と `src/test_runner.rs` の文面を、`the stack was (probably) exhausted by deep recursion or large local values; reduce the recursion depth, use a loop, or keep large arrays on the heap` に変えます。`src/runtime/test-runner.mjs` の 30 行（WebAssembly のテスト）も同じ文面にします。`src/explain/codes/E2005.md` の 9 行目に、大きいローカル配列の場合を足します。文面を確かめるテスト（`tests/stack_overflow.mjs` の 88・129 行、`tests/trap_locations.rs` の 135 行、`tests/overflow_report.rs` の 639 行、`src/test_runner.rs` の 2610 行）を直します。

4. `tests/stack_overflow.mjs` に、`Main.tz` と `level1`〜`level12` のプログラム（JavaScript で文字列を作る）を足し、`-O0` と `-O3` で SIGABRT と `trap: stack overflow` を確かめます。

5. 文書を直して `node scripts/gen-docs.mjs` を実行します。
   - `docs/language/02-io-trap-debug-test.md` の「トラップ時のクリーンアップ」: ハンドラーを持つプログラムの条件、「監視領域外のフォールトは OS のデフォルト動作へ委ねられます」の条件（1 で足すスタックポインターの判定）、`E2005` の文面。
   - `docs/language/06-numerics-recursion-abi.md` の「再帰とスタック」: 「再帰を含むプログラム」を「直接の呼び出しで再帰するプログラムと、大きいローカルの値を持つプログラム」に直す。
   - `docs/architecture/01-overview-and-principles.md` の「性能設計の原則」と、`src/driver.rs` の 5168 行のコメント。
   - `tsuzuri-docs` で `deep recursion` と `stack overflow` を検索し、同じ説明のページ。

## 受け入れ条件

- [ ] `Main.tz` の実行ファイルが、`-O0` と `-O3` で標準エラーに `trap: stack overflow` を 1 回だけ出し、SIGABRT（終了コード 134）で終わる。`ulimit -s 65520` では `3404` を出力する。
- [ ] `level1`〜`level12` のプログラムの実行ファイルが、`-O0` と `-O3` で同じ報告を出し、SIGABRT で終わる。
- [ ] `tests/stack_overflow.mjs` の `foreign`（C の関数が NULL に書き込む）と `signals` は、`stack overflow` を表示せず、今と同じシグナルで終わる。
- [ ] `tests/stack_overflow.mjs` の `hello` の実行ファイルに、今と同じく `sigaltstack` と `sigaction` がない。
- [ ] `level1`〜`level12` のプログラムを `tsuzuri run` で実行したときの `E2005` に、`large local values` が含まれる。
- [ ] `node tests/stack_overflow.mjs target/debug/tsuzuri`、`cargo nextest run --locked --workspace`、`node scripts/check-cli-docs.mjs` が通る。

## 対象外

- 関数値だけを通る再帰（レコードのフィールドに自分を入れて呼ぶ関数など）が溢れたときの報告。「トラップ時のクリーンアップ」は、ハンドラーを持つのは「関数が直接の呼び出しによって自分自身へ再帰するプログラム」だと書いている。引数と結果の型が合う関数値をすべて呼び出し先とみなして検出すると、`examples` と `benchmarks` の 37 個のうち、再帰のない 12 個までハンドラーをリンクする。
- `tzroutine` のスタックの見積もりとガードの誤り（GB07、GB09、GB08）。
