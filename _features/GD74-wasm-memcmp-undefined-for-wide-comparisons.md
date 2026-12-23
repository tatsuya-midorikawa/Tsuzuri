# GD74: 64 バイトを超える整数のレコードを `==` で比べると、WebAssembly の既定の build が `undefined symbol: memcmp` で失敗する

| 項目 | 内容 |
| --- | --- |
| ID | GD74 |
| 分類 | 不具合（正しいプログラムの build の失敗。WebAssembly に同梱する補助関数の不足） |
| 優先度 | P2（`i64` が 16 フィールドのレコードの `deriving (Eq)` と `==` だけで、既定の build が失敗する。誤った値は返さず、このプログラムは `-O2` 以下なら build できる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | D01・PR12・PR28 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（レコードの比較を、ターゲットと最適化レベルを変えて build して見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64、Clang と LLD は 23.1.8。「進め方」1・2 の修正は、ソースの複製に当てて試した。変えたテストと、`wasm64.mjs`・`host_imports.mjs`・`llvm_handoff.mjs`、`codegen_units.mjs` の WebAssembly のケースは通った。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様のとおり、追加のランタイムなしで build できるようにする修正。言語の意味は変えない） |
| 影響 | wasm32 と wasm64 の `build`（既定の `-O3`。比較の書き方によっては `-O1`・`-O2`・`-Os`・`-Oz` も）と、`test` の `-O3`。`--emit object` は成功するが、`memcmp` が未定義のオブジェクトになる。native は C ライブラリの `memcmp` とリンクされるので失敗しない。確かめた LLVM は 23.1.8 だけで、CI と配布するツールチェーンが使う 21 では確かめていない |
| 主な影響ファイル | `src/runtime/wasm-memcmp.ll`（新規）, `src/llvm.rs`, `src/driver.rs`（`build_complete_keyed`）, `src/test_runner.rs`（`build_runner`）, `src/abi.rs`（`reserved_symbols_cover_the_runtime_names`）, `tests/e2e.mjs`（`runtimeChecks`）, `tests/features.mjs`, `tests/fixtures/borrowed_comparisons/Main.tz`, `tests/wasm_memory.mjs`, `docs/architecture/05-llvm-wasm-and-abi.md`, `docs/architecture/01-overview-and-principles.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`。`repeats` は、隣の行と等しい行を数えます）:

```text
record Row {
    a: i64, b: i64, c: i64, d: i64, e: i64, f: i64, g: i64, h: i64,
    i: i64, j: i64, k: i64, l: i64, m: i64, n: i64, o: i64, p: i64
} deriving (Eq)

def row :: i64 -> Row = \x -> Row {
    a: x, b: 0, c: 0, d: 0, e: 0, f: 0, g: 0, h: 0,
    i: 0, j: 0, k: 0, l: 0, m: 0, n: 0, o: 0, p: 0
}

export def repeats :: i64 -> i64 = \n ->
    let rows = Array.init n (\i -> row (i / 2))
    let same = Array.init (n - 1) (\i -> rows[i] == rows[i + 1])
    Array.count (\s -> s) same
```

- 実際の結果（`tsuzuri check` は通ります。ディレクトリの名前は `…` に略しました）:

```text
$ tsuzuri build Main.tz --target wasm32 -o app.wasm
./Main.tz:1:1: error[E2002]: '…/wasm-ld' failed (exit status: 1):
wasm-ld: error: …/module.o: undefined symbol: memcmp
install LLVM LLD or set TSUZURI_WASM_LD to the wasm-ld executable
  1 | record Row {
    | ^
```

  wasm64 と、`--lto full`・`--wasm-feature threads`・`--wasm-feature tail-call`・`--wasm-host wasi` を付けた build も同じエラーになります。`-O0`・`-O1`・`-O2`・`-Os`・`-Oz` と、`--lto thin`・`--wasm-feature simd128` を付けた build は成功します。
- 期待する結果と根拠: build でき、`repeats(1)`・`repeats(6)`・`repeats(7)` が 0・3・3 を返します（native の `-O0`・`-O3`・`-O0 --backend fast` と、wasm32 の `-O0`・`-O2` の値）。
  - `docs/language/06-numerics-recursion-abi.md` の「公開 ABI」: 「128-bit 整数の乗算・除算・剰余、および可変ビットシフト演算には同梱の最適化された補助関数がリンクされるため、ホスト環境依存の `compiler-rt` ランタイムを別途用意する必要はありません。」
  - `docs/language/01-overview-and-declarations.md` の配列どうしの比較の段落: 「WebAssembly（C ライブラリを使いません）は、要素ごとに比較します。」
- 原因:
  - LLVM の `MergeICmpsPass` が、隣り合うフィールドの等値比較を 1 回の `memcmp` にまとめます（この例では `call i32 @memcmp(…, i32 128)`）。コード生成の `ExpandMemCmpPass` が load に戻すのは、load 8 回で済む大きさ（64 バイト、`simd128` では 128 バイト）までです。それより大きい `memcmp` は、関数の呼び出しのまま残ります。コンパイラーが出す LLVM IR に `memcmp` はありません。
  - WebAssembly のモジュールに連結する `src/runtime/wasm.ll` には、128 ビット整数の補助関数が 9 個あるだけで、`memcmp` の定義がありません。連結する場所は、`src/driver.rs` の `build_complete_keyed`（4940 行）と `src/test_runner.rs` の `build_runner`（1064 行）の 2 か所です。
  - `_features/_completed/D01-display-parse-format.md` は「WASM で LLVM が `memcmp` や `printf` を導入したら失敗であり、ランタイムへ同梱するか IR を避ける。」と決めています。PR12 と PR28 が避けたのは、コンパイラーが自分で出す `memcmp` だけです。
- 同じ原因のほかの形: `deriving` もレコードも要りません。次のプログラムでは、既定のレベルで `same_key`・`same_wide`・`same_items` の 3 つとも `memcmp` を呼びます。

```text
record Key { a: i64, b: i64, c: i64, d: i64, e: i64, f: i64, g: i64, h: i64, i: i64 } deriving (Eq)
record Wide { a: i128, b: i128, c: i128, d: i128, e: i128 }

@inline(never)
def same_key :: ref Key -> ref Key -> bool = \x y -> deref x == deref y

@inline(never)
def same_wide :: ref Wide -> ref Wide -> bool = \x y ->
    x.a == y.a && x.b == y.b && x.c == y.c && x.d == y.d && x.e == y.e

@inline(never)
def same_items :: ref [i64; 9] -> ref [i64; 9] -> bool = \x y ->
    let mut i = 0
    while i < 9 && x[i] == y[i] do i = i + 1
    i == 9

def key :: i64 -> Key = \n -> Key { a: 1, b: 2, c: 3, d: 4, e: 5, f: 6, g: 7, h: 8, i: n }
def wide :: i64 -> Wide = \n -> Wide { a: 1, b: 2, c: 3, d: 4, e: n as i128 }

export def equal_key :: i64 -> i64 -> bool = \m n -> same_key (ref (key m)) (ref (key n))

export def equal_wide :: i64 -> i64 -> bool = \m n -> same_wide (ref (wide m)) (ref (wide n))

export def equal_items :: i64 -> i64 -> bool = \m n ->
    let x: [i64; 9] = [1, 2, 3, 4, 5, 6, 7, 8, m]
    let y: [i64; 9] = [1, 2, 3, 4, 5, 6, 7, 8, n]
    same_items (ref x) (ref y)
```

| 関数（それだけを含むプログラム） | 失敗する build | 成功する build |
| --- | --- | --- |
| `same_key` | 既定（wasm32・wasm64）、`--lto full`、`--wasm-feature threads`・`jspi`、`test` の `-O3` | `-O0`・`-O1`・`-O2`・`-Os`・`-Oz`、`--lto thin`、`simd128` |
| `same_wide` | `-O1`・`-O2`・`-O3`・`-Os`・`-Oz`、`--lto thin`・`full` | `-O0`、`simd128` |
| `same_items` | `-O2`・`-O3`（wasm32・wasm64）、`-Os`・`-Oz`、`--lto thin`・`full` | `-O0`・`-O1`、`simd128` |

  `if x.a != y.a then return false` を 9 個並べた関数も、既定のレベルで失敗します。`i64` 8 フィールド（64 バイト）のレコードは build できます。`simd128` では、16 フィールドは build でき、17 フィールドは失敗します。`i64` 9 フィールドに `bool` か `f64` のフィールドを 1 つ足したレコードは、比較がまとめられず、build できます。
- 見つけ方: 整数のレコードの比較を、フィールドの型と数、比較の書き方、最適化レベルを変えて build し、native の値と比べて見つけました。モデルは使っていないので、付録はありません。

## 進め方

1. 次の `memcmp` を `src/runtime/wasm-memcmp.ll`（新規）に置き、`build_complete_keyed` と `build_runner` で `wasm.ll` の次に連結します。`iSIZE` は、wasm32 では `i32`、wasm64 では `i64` に置き換えます。置き換えた文字列を返す関数を `src/llvm.rs` に 1 つ作り、2 か所から呼びます。

```llvm
; LLVM merges the equality tests of adjacent fields into one memcmp (MergeICmps) and keeps the call above 64 bytes.
; "no-builtins" keeps LLVM from merging the comparisons of this body into a call of itself.
define weak hidden i32 @memcmp(ptr %a, ptr %b, iSIZE %n) nounwind noinline "no-builtins" {
entry:
  br label %words
words:
  %i = phi iSIZE [ 0, %entry ], [ %next, %word ]
  %left = sub iSIZE %n, %i
  %whole = icmp uge iSIZE %left, 8
  br i1 %whole, label %word, label %bytes
word:
  %pa = getelementptr inbounds i8, ptr %a, iSIZE %i
  %pb = getelementptr inbounds i8, ptr %b, iSIZE %i
  %wa = load i64, ptr %pa, align 1
  %wb = load i64, ptr %pb, align 1
  %next = add iSIZE %i, 8
  %equal = icmp eq i64 %wa, %wb
  br i1 %equal, label %words, label %bytes
bytes:
  %j = phi iSIZE [ %i, %words ], [ %i, %word ], [ %after, %byte ]
  %end = icmp eq iSIZE %j, %n
  br i1 %end, label %same, label %byte
byte:
  %qa = getelementptr inbounds i8, ptr %a, iSIZE %j
  %qb = getelementptr inbounds i8, ptr %b, iSIZE %j
  %ba = load i8, ptr %qa, align 1
  %bb = load i8, ptr %qb, align 1
  %after = add iSIZE %j, 1
  %match = icmp eq i8 %ba, %bb
  br i1 %match, label %bytes, label %different
different:
  %ea = zext i8 %ba to i32
  %eb = zext i8 %bb to i32
  %order = sub i32 %ea, %eb
  ret i32 %order
same:
  ret i32 0
}
```

   - `wasm.ll` には足しません。`src/llvm.rs` の `windows_i128_helpers` が、`wasm.ll` の中身を Windows のモジュールにも入れるからです。Windows のモジュールは、C ライブラリの `memcmp`（長さは `i64`）を宣言して呼びます。
   - モジュールに `@memcmp` の宣言があるときは連結しません。宣言の有無は、`wasm.ll` を足す前に調べます。`build_complete_keyed` では、`runtime_symbols` があればその一覧に `memcmp` があるかを、なければ IR に `@memcmp(` があるかを見ます。`build_runner` では、IR に `@memcmp(` があるかを見ます。`extern "memcmp"` を書いたプログラムは、今は import `tsuzuri.memcmp` を持つモジュールになりますが、定義を足すと Clang が `invalid redefinition of function 'memcmp'` で止まります。`RESERVED_HOST_SYMBOLS` に足すと、この宣言が拒否されるので足しません。`reserved_symbols_cover_the_runtime_names` が読むファイルの一覧には新しいファイルを入れず、理由をコメントに書きます。
   - 8 バイトずつ比べます。128 バイトの比較 1 回の CPU 時間（Node.js 26.15.1、最小値）は 8.9 ns で、`-O2` が呼び出しなしで出すコードは 7.0 ns、1 バイトずつの loop（`optnone`）は 80.6 ns でした。
   - `--lto thin` では、この定義もビットコードとしてリンカーに渡ります。23.1.8 の `wasm-ld` は、`memcmp` の呼び出しが後から作られても定義を残しました。
   - 全関数に `"no-builtin-memcmp"` を付ける案は採りません。build はできますが、64 バイト以下の比較をまとめる最適化も止まり、`i64` 8 フィールドの比較の `br_if` が 0 個から 7 個に増えます。
2. テストを足します。
   - `tests/e2e.mjs` の `runtimeChecks` で、新しい `memcmp` を直接呼び、結果の符号を `Buffer.compare` と比べます。長さは 0〜40 と 128、違いは各位置に置き、0x80 以上のバイトと、8 の倍数でないアドレスを含めます。CI の LLVM は 21.1.8 で、この版が `memcmp` の呼び出しを作るかは確かめていないので、LLVM の版に左右されないこのテストが要ります。
   - 上の 2 つのプログラムの関数を `tests/fixtures/borrowed_comparisons/Main.tz` に足し、`tests/features.mjs` の `borrowed_comparisons` の `cases` に値を足します。
   - `tests/wasm_memory.mjs` の 151 行は、スタックの検査が付かない補助関数の数として、`wasm.ll` の `define` だけを数えます。新しいファイルの `define` も数えないと、152 行が `99 !== 100` で失敗します。
3. `docs/architecture/05-llvm-wasm-and-abi.md` の「WASM」に、LLVM が作る `memcmp` と、その定義を同梱する理由を書きます。`docs/architecture/01-overview-and-principles.md` のランタイムの表にも行を足し、`node scripts/gen-docs.mjs` を実行します。言語仕様の文は変えません。

## 受け入れ条件

- [ ] `Main.tz` が、wasm32 と wasm64 の既定のレベルと `--lto full`、wasm32 の `--wasm-feature threads` で build でき、`repeats(1)`・`repeats(6)`・`repeats(7)` が 0・3・3 を返す。`threads` 以外のモジュールの import は 0 個のまま。
- [ ] 「ほかの形」のプログラムが、wasm32 と wasm64 の `-O0`・`-O1`・`-O2`・`-O3`・`-Os`・`-Oz`・`--lto full` と、wasm32 の `--lto thin`（wasm64 では `E2000` で拒否される）で build でき、`equal_key`・`equal_wide`・`equal_items` が `(1, 1)` で真、`(1, 2)` で偽を返す。
- [ ] `i64` 17 フィールドのレコードの `==` が、`--wasm-feature simd128` で build できる。
- [ ] `same_key` を呼ぶ `test` が、`tsuzuri test Main.tz --target wasm32 -O3` で成功する。
- [ ] `runtimeChecks` の `memcmp` の検査が `-O0` と `-O3` で通る。`tests/wasm_memory.mjs` も通る。
- [ ] `memcmp` を呼ばないモジュールは変わらない。`Main.tz` の `-O2` と、`i64` 8 フィールドのレコードの `==` の既定のレベルの wasm32 の出力が、修正の前と同じバイト列になる。
- [ ] `extern "memcmp"` を宣言したプログラムが、今と同じく import `tsuzuri.memcmp` を持つ wasm32 のモジュールになる。
- [ ] `Main.tz` が `--target wasm32 -O0 --backend fast` で build でき、同じ値を返す（新しい定義を高速バックエンドが翻訳できる）。
- [ ] Windows のモジュールに新しい定義が入らない。`cargo nextest run --locked --test suite_ffi windows::` が通り、`[i64]` どうしの `==` の `--target x86_64-pc-windows-msvc --emit llvm` と `--target aarch64-pc-windows-msvc --emit llvm` の出力が、修正の前と同じになる。

## 対象外

- 配列の `==` を、WebAssembly でも `memcmp` の 1 回の呼び出しにする最適化。
- `wasm-ld` のすべての失敗に付く案内文「install LLVM LLD or set TSUZURI_WASM_LD to the wasm-ld executable」の見直し。
