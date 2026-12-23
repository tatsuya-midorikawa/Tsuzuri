# GA93: コールバックを `own` なしで受け取る関数を 2 段重ね、内側が `Array.map` などへ渡すと、既定の設定で無効な LLVM IR になり `E2002` で失敗する

| 項目 | 内容 |
| --- | --- |
| ID | GA93 |
| 分類 | 不具合（受理済みのプログラムのビルドの失敗。簡約器が、参照の変数にクロージャの値を入れる） |
| 優先度 | P1（`total f xs` が `scale f xs` を呼び、`scale` が `Array.map f xs` を呼ぶだけのコードが、`tsuzuri check` を通った後、既定のビルドと実行で必ず失敗する。`own` なしは、コールバックを受け取る普通の書き方である） |
| 規模 | S |
| 依存 | GB87（先に直さないと、「現状」の 3 つの関数がクラッシュするようになる。「進め方」1） |
| 後続 | [PW13](../_perfs/PW13-wave13-rare-unsafe-forms-deadlocks-false-proofs-and-compiler-crashes-found-by-models.md) |
| 関連 | PR70 |
| 親 | [PW13](../_perfs/PW13-wave13-rare-unsafe-forms-deadlocks-false-proofs-and-compiler-crashes-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（受理済みのプログラムをコンパイルできるようにする修正で、言語の意味も文書の約束も変えない） |
| 影響 | 型付き AST の簡約（PR70）が動く `-O1`〜`-O3`（既定を含む）の `run`・`build`。native と wasm32。簡約が動かない `-O0`・`-Os`・`-Oz`・`--backend fast` では起きない |
| 主な影響ファイル | `src/llvm_simplify.rs`（`peel_known_wrappers`、`materialize`、単体テスト）, `tests/fixtures/simplify/Main.tz`, `tests/features.mjs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def scale :: (i64 -> i64) -> ref [i64] -> [i64] = \f xs -> Array.map f xs
def total :: (i64 -> i64) -> ref [i64] -> i64 = \f xs -> scale f xs |> Array.sum

def main :: unit -> i32 = \() ->
    do! IO.puts $"{total (\x -> x * 2) (ref [1, 2, 3])}"
    0
```

- 実際の結果: `tsuzuri check` は何も出力せずに終了コード 0 で終わりますが、既定の `tsuzuri run` は Clang のエラーで失敗します（パスは短くしました）。

```text
$ tsuzuri run Main.tz
Main.tz:1:1: error[E2002]: '…/clang' failed (exit status: 1):
…/module.ll:46:32: error: '%v11' defined with type '%tz.closure = type { ptr, ptr }' but expected 'ptr'
   46 |   %v12 = load %tz.closure, ptr %v11
      |                                ^
1 error generated.
install LLVM/Clang 17+ or set TSUZURI_CLANG to its executable
```

| コマンド | 結果 |
| --- | --- |
| `run` と `build` の既定・`-O1`・`-O2`・`-O3`、`build --target wasm32 -O3` | `E2002`（終了コード 1） |
| `run` と `build` の `-O0`、`run` の `-Os`・`-Oz`・`--backend fast` | `12`（正しい） |

- 期待する結果と根拠: どの最適化レベルでも `12` を表示するはずです。`docs/language/01-overview-and-declarations.md` の「ソースと宣言」は、`-O1`〜`-O3` で動く簡約について「評価順序、トラップの種類と順序、解放の回数と順序、診断、終了コードは変わりません。」と書いています。

- 原因（行番号は HEAD `53d32133` のもの）: `src/llvm_simplify.rs` は、呼び出しを関数の本体に置き換える（展開する）とき、引数に渡された関数が分かっていれば `Known`（181〜187 行）に記録します。`ty` は引数の式の型、`borrowed` は「その引数は参照か」で、2 つは一致していなければなりません。`own` のない引数 `f` の型は、参照 `ref (i64 -> i64)` です。

  記録を作る `peel_known_wrappers`（511〜556 行）は、`borrowed` を式の型から正しく決めた後（517 行）、式の外側の `ref` と `*` を 1 つずつ剥がし、`ref` なら `borrowed = true`（523 行）、`*` なら `borrowed = false`（527 行）と上書きします。結果は、最後に剥がした、いちばん**内側**の 1 つで決まります。

  - `main` が `total` に渡す式は `ref (\x -> x * 2)` で、`borrowed` は `true` になります。正しい記録です。
  - `total` が `scale` に渡す `f` を、検査器は `ref *f`（`Borrow(Dereference(f))`）にします。型は参照なのに、`borrowed` は `false` になります。

  展開した本体で `f` が値として残ると、`inline_call`（3307〜3357 行）は `let f = …` を作ります。`borrowed` が `true` なら、クロージャを別の変数 `$fn_…` に置き、その参照を `f` に入れます。`false` なら、`materialize`（744 行）が作ったクロージャを、そのまま `f` に入れます。型が参照の `f` にクロージャの値が入るので、IR は `%tz.closure` の値を `ptr` として使います。
  `f` を呼ぶだけの本体では、呼び出しがラムダの本体に置き換わって `f` が残らないので、誤った記録は使われません。
  `f` を参照のまま使う本体（`f` を返す、ラムダに捕捉する、部分適用に渡して返す）では、誤った記録のために、捕捉した値を持つクロージャがそのままコピーされます。値は正しくなりますが、クロージャの解放は抜けることがあります。次の 3 つの関数は、今はコメントの値を返します。`two_levels 5 7` は、既定のビルドで 16 バイトを解放しません。

```text
def traced :: ref (i64 -> i64) -> i64 -> ref (i64 -> i64) = \action id ->
    Debug.print id
    action
def outer :: (i64 -> i64) -> i64 -> i64 = \f n ->
    let action = traced f 1
    let low = (deref action) n
    low * 1000 + (deref action) (n * 10)

// 借りた関数をそのまま返す: two_levels 5 7 = 75705
export def two_levels :: i64 -> i64 -> i64 = \x k -> outer (\y -> y * k + x) 10

def later :: (i64 -> i64) -> i64 -> (i64 -> i64) = \f k ->
    let j = k * 2
    Debug.print j
    \x -> f x + j
def lambda_outer :: (i64 -> i64) -> i64 -> i64 = \f n ->
    let g = later f 3
    g n * 1000 + g (n + 1)

// 借りた関数を捕捉したラムダを返す: lambda_two 5 7 = 18025
export def lambda_two :: i64 -> i64 -> i64 = \x k -> lambda_outer (\y -> y * k + x) 1

def add_to :: (i64 -> i64) -> i64 -> i64 -> i64 = \f s x -> s + f x
def keep_partial :: (i64 -> i64) -> i64 -> (i64 -> i64) = \f k ->
    Debug.print k
    add_to f k
def partial_outer :: (i64 -> i64) -> i64 -> i64 = \f n ->
    let g = keep_partial f 3
    g n * 1000 + g (n + 1)

// 借りた関数の部分適用を返す: partial_two 5 7 = 15022
export def partial_two :: i64 -> i64 -> i64 = \x k -> partial_outer (\y -> y * k + x) 1
```

  関数を重ねなくても、参照を変数に入れてから渡すと、同じ誤った記録になります。次の `by_variable` も `two_levels` と同じ値を返し、既定のビルドで同じ大きさのクロージャを解放しません（`--allocator host` で 300 回呼ぶと、どちらも 9,600 バイトが残り、`TSUZURI_SIMPLIFY=off` では 0 バイト）。

```text
// 参照を変数に入れてから渡す: by_variable 5 7 = 75705
export def by_variable :: i64 -> i64 -> i64 = \x k ->
    let scale = \y -> y * k + x
    let borrowed = ref scale
    let action = traced borrowed 1
    let low = (deref action) 10
    low * 1000 + (deref action) 100
```

- 同じ原因のほかの形: 誤るのは、`own` のない引数で受け取った関数が、`own` のない引数の関数へ `f` を渡し、その関数が `f` を値として使うときです。

| 内側の関数（`scale`）が `f` を使う場所 | `tsuzuri run` | `tsuzuri build` |
| --- | --- | --- |
| `Array.map f xs`、`Array.init 3 f`、`List.map f xs` | `E2002` | `E2002` |
| 再帰関数と `@inline(never)` の関数への引数、それらへ渡すラムダの中、部分適用（`step f`） | `E2002` | `E2002` |
| `Array.filter`、`Maybe.map`、`Array.fold (\s x -> s + f x) 0 xs` | `E2002` | 正しい（標準ライブラリの関数も展開され、`f` を呼ぶだけになる） |
| `f` を呼ぶだけ | 正しい | 正しい |

| 書き方 | 結果 |
| --- | --- |
| 3 段以上に重ねる、`ref (i64 -> i64)` と書く、`xs \|> scale f` と書く、名前付きの関数か、変数を捕捉したラムダを渡す | `E2002` |
| 最も外側だけを `own (i64 -> i64)` にした 3 段 | `E2002` |
| 1 段だけ、内側の `scale` を `own` にする、`total` を `own` にする | 正しい |

次の 4 つの関数は、どれか 1 つだけを残しても `E2002` になります。

```text
def rec run_down :: (i64 -> i64) -> own i64 -> own i64 -> i64 = \f n s -> if n == 0 then s else run_down f (n - 1) (s + f n)

@inline(never)
def keep :: (i64 -> i64) -> i64 -> i64 = \f n -> f n + 1

def step :: (i64 -> i64) -> i64 -> i64 -> i64 = \f s x -> s + f x
def double :: i64 -> i64 = \x -> x * 2

// 再帰関数へ渡す: by_recursion 2 = 12
def rec_inner :: (i64 -> i64) -> i64 -> i64 = \f n -> run_down f n 0
def rec_outer :: (i64 -> i64) -> i64 -> i64 = \f n -> rec_inner f n
export def by_recursion :: i64 -> i64 = \k -> rec_outer (\x -> x * k) 3

// `@inline(never)` の関数へ渡す: by_never_inlined 2 = 7
def keep_inner :: (i64 -> i64) -> i64 -> i64 = \f n -> keep f n
def keep_outer :: (i64 -> i64) -> i64 -> i64 = \f n -> keep_inner f n
export def by_never_inlined :: i64 -> i64 = \k -> keep_outer (\x -> x * k) 3

// `|>` で呼び、部分適用に渡す: by_partial 2 = 12
def fold_inner :: (i64 -> i64) -> ref [i64] -> i64 = \f xs -> Array.fold (step f) 0 xs
def fold_outer :: (i64 -> i64) -> ref [i64] -> i64 = \f xs -> xs |> fold_inner f
export def by_partial :: i64 -> i64 = \k -> fold_outer (\x -> x * k) (ref [1i64, 2, 3])

// 名前付きの関数を、3 段の先で渡す: by_three 3 = 6
def init_inner :: (i64 -> i64) -> i64 -> i64 = \f n -> Array.init n f |> Array.sum
def init_middle :: (i64 -> i64) -> i64 -> i64 = \f n -> init_inner f n
def init_outer :: ref (i64 -> i64) -> i64 -> i64 = \f n -> init_middle f n
export def by_three :: i64 -> i64 = \n -> init_outer double n
```

- 見つけ方: `borrowed` を決めるループと、式の型の規則を Lean 4 で書き、2 つが食い違う式を探しました。続けて、引数の書き方（`own` の有無）・呼び方（直接と `|>`）・最後の関数 6 種類・コールバック 4 種類を組み合わせた 1〜3 段の鎖 576 個を作り、`-O1` の IR を LLVM の検査に通しました。194 個が無効でした。この 576 個に合わせて直したモデルは、その後に作った 4 段の鎖 200 個でも、無効になる 86 個を過不足なく予測しました。反例の核と、直した規則では食い違いがないことの証明は、[GA93-appendix-model.md](GA93-appendix-model.md) にあります。

## 進め方

1. 先に GB87 の修正をマージします。場所の借用で渡された関数はコピーを作らず、その借用へ仮引数を束縛する修正です。手順 2 だけを当てると、「現状」の 3 つの関数 `two_levels`・`lambda_two`・`partial_two` は、展開したブロックの中のコピー `$fn_…` を指す参照を持ち出すようになります。ソースの複製で試すと、既定のビルドの IR でも wasm32 の `-O3` でも、3 つとも SIGSEGV かトラップで終わりました。両方を当てると、3 つとも正しい値を返し、`two_levels` が解放しない 16 バイトもなくなりました。`by_variable` も同じで、300 回呼んだ後に残るバイト数は、手順 1 だけでは 9,600、両方を当てると 0 です。
   GB87 の修正の条件 `known.borrowed` は、手順 2 の後は、`total` から `scale` へ渡る `ref *f` でも真になります。

2. `peel_known_wrappers` の `borrowed` を、式の型だけで決めます。517 行の `matches!(outer_ty, Type::Reference(_, false))` をそのまま返し、523 行と 527 行の代入を消します。`Known` を作るほかの場所（734 行、2817 行、3311 行）は、`borrowed` と `ty` をすでにそろえています。同じ食い違いをテストで見つけられるように、`materialize` の先頭に `debug_assert_eq!(known.borrowed, matches!(known.ty, Type::Reference(_, false)))` を足します。

3. 回帰テストを足します。
   - `tests/fixtures/simplify/Main.tz` と `tests/features.mjs` の `simplify`: `total` を呼ぶ `export def` と、上の 3 つと 4 つの関数を足し、コメントの値を `cases` に書く。native と wasm32 の `-O0`・`-O3` で実行され、Clang が IR を検査する。`emit_simplified` だけを呼ぶ `tests/simplify.rs` では、無効な IR でも文字列が返るので見つからない。
   - `src/llvm_simplify.rs` の単体テスト: `Main.tz` と上の 4 つの関数を簡約し、参照型の `Closure` と `Function` が木のどこにもないことを確かめる。

4. 直した後は、受け取った `f` をそのまま部分適用に渡す形（`let g = step f`）の `g` が、簡約器では追跡されなくなります（`extract_known_arg` の 649 行が、参照の関数を断るため）。今は `f` の記録が誤って「値」になるので、1 段の関数の中だけで追跡され、`g n` が展開されています。`-O3` では、LLVM が同じ展開をします。`let g = step f n` の後で `g n + g (n + 1)` を計算する関数と、`Array.fold (step f) 0 xs` を返す関数で、修正の前後の IR から Clang の `-O3` が作った arm64 の命令は同じでした（違いは、ラベルのコメントだけです）。
   両方の修正をソースの複製に当て、`examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` のうち `-O3 --emit llvm` だけを付けてビルドできる 291 個を比べると、出力が変わったのは `tests/fixtures/gpu_device_forms` の 1 個で、Clang の `-O3` が作る arm64 のアセンブリは 1 行も変わりませんでした。

## 受け入れ条件

- [ ] `Main.tz` が、`tsuzuri run` と `tsuzuri build` の既定・`-O0`・`-O1`・`-O2`・`-O3` で `12` を表示する。
- [ ] `by_recursion`・`by_never_inlined`・`by_partial`・`by_three` と、今は正しく動く `two_levels`・`lambda_two`・`partial_two` が、native と wasm32 の `-O0`・`-O3` で、コメントの値を返す（`node tests/features.mjs target/debug/tsuzuri simplify`）。`TSUZURI_ASAN=1` を付けて実行しても、何も報告されない。
- [ ] `Main.tz` の `scale` の `Array.map f xs` を `Array.filter (\x -> f x > 2) xs` に変えたものが、`tsuzuri run` の既定で `5` を表示する。
- [ ] `by_variable` が、native と wasm32 の `-O0`・`-O3` で `75705`（`by_variable 5 7`）を返す。`two_levels` と `by_variable` を `--allocator host` で 300 回ずつ呼んだ後に、解放されていないバイト数が 0 になる。
- [ ] 簡約が残る: `cargo test --locked --lib llvm::simplify::` と `cargo nextest run --locked --test suite_codegen simplify::` が通り、関数を足す前の `tests/fixtures/simplify/Main.tz` の `-O3 --emit llvm` の出力が、修正の前後で 1 バイトも変わらない（この fixture にも、そこから呼ぶ標準ライブラリの関数にも、`own` のないコールバックはない）。

## 対象外

- 1 段の関数が、借りた関数を返すか捕捉して返すと、参照先が先に解放される誤り（GB87）。
- `own` のないコールバックの部分適用を、簡約器で追跡できるようにすること。
