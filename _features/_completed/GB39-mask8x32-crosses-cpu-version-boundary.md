# GB39: `@cpu ["avx2"]` の関数が `mask8x32` を関数に渡すか受け取ると、AVX2 のある x86-64 で値が壊れ、借りただけの配列が書き換わるか SIGSEGV で終わる

| 項目 | 内容 |
| --- | --- |
| ID | GB39 |
| 分類 | 不具合（メモリ安全性。CPU の版をまたぐ呼び出しのレジスタの不一致） |
| 優先度 | P1（安全なコードがメモリを壊すが、`@cpu` と `mask8x32` を使うプログラムを、AVX2 のある x86-64 で実行したときだけ起きる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 関連 | F08・F19・F21・GB55 |
| 親 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルと、LLVM が型ごとに使うレジスタの比較で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、LLVM 23.1.8。「進め方」1 の修正は、ソースの複製に当てて試し、x86-64 の結果は現状と同じ方法で確かめた。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりに呼び出し先も同じ命令セットでコンパイルする修正。関数値の扱いは、数値の 256-bit ベクトルの今の規則にそろえる） |
| 影響 | `"avx2"` か `"avx512"` を書いた `@cpu` 関数。Linux x64 と Windows x64 の native の exe と object で、AVX2 のある CPU で実行したとき。`-O0` では `Simd.to_bitmask`・`Simd.any`・`Simd.all` も壊れ、`-O1` 以上では、LLVM がインライン展開しない関数の呼び出しが壊れる。Arm64・macOS・WASM・`--emit llvm` では起きない |
| 主な影響ファイル | `src/llvm_simd.rs`（`WIDE_VECTORS`、`wide_types`、`holds_wide_vector`）, `src/llvm_cpu.rs`（`multiversion`、`version_at`）, `tests/multiversion.rs`, `tests/fixtures/cpu_versions/Main.tz`, `tests/cpu_kernels.mjs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
/// 先頭から `count` 個のレーンが真のマスク
@inline(never)
def below :: i64 -> mask8x32 = \count ->
    let index: i8ux32 = Simd.of_lanes32 0uy 1uy 2uy 3uy 4uy 5uy 6uy 7uy 8uy 9uy 10uy 11uy 12uy 13uy 14uy 15uy 16uy 17uy 18uy 19uy 20uy 21uy 22uy 23uy 24uy 25uy 26uy 27uy 28uy 29uy 30uy 31uy
    Simd.lt index (Simd.splat (count as ubyte))

/// `data` の先頭の `count` バイトのうち、`needle` の個数
@cpu ["avx2"]
def tally :: ref [ubyte] -> ubyte -> i64 -> i64 = \data needle count ->
    let block: i8ux32 = Simd.load data 0
    Int.count_ones (Simd.to_bitmask (Simd.eq block (Simd.splat needle) &&& below count))

/// `needle` がある最初の位置
@cpu ["avx2"]
def find :: ref [ubyte] -> ubyte -> i64 = \data needle ->
    let block: i8ux32 = Simd.load data 0
    Int.trailing_zeros (Simd.to_bitmask (Simd.eq block (Simd.splat needle)))

def main :: unit -> i32 = \() ->
    let data = Array.init 32 (\k -> (k % 5) as ubyte)
    do! IO.puts $"find {find (ref data) 3uy}"
    do! IO.puts $"tally {tally (ref data) 1uy 20}"
    do! IO.puts $"data {data[0]} {data[1]} {data[2]} {data[3]}"
    0
```

- 実際の結果: Linux x86-64 向けのビルドで、実行時に選ばれる版によって違います。`TSUZURI_CPU_FORCE` を設定しなければ、AVX2 のある CPU では AVX2 版が選ばれます。

| 版 | `-O3`（既定） | `-O0` |
| --- | --- | --- |
| portable（`baseline`）、`sse4.2` | `find 3`、`tally 4`、`data 0 1 2 3` | 同じ |
| `avx2` | `find 3`、`tally 7`、`data 255 255 15 0` | `find 0` を表示した後、SIGSEGV |

  macOS arm64 では、どの水準でも `find 3`、`tally 4`、`data 0 1 2 3` です。x86-64 の結果は、コンパイラが `x86_64-unknown-linux-gnu` 向けに作った LLVM IR と C ランタイムを、同じ clang と水準で x86-64 の macOS 向けにコンパイルし（呼び出し規約は Linux と同じ System V）、Rosetta 2 で実行して確かめました。Linux と Windows の実機では確かめていません。

- 期待する結果と根拠: どの版でも `find 3`、`tally 4`、`data 0 1 2 3` です。`data` は `ref` で貸しただけなので、変わりません。`docs/language/05-control-and-expressions.md` の「CPU ごとの関数の版（`@cpu`）」は、「どの版も同じ型付き IR から生成するため、整数の折り返し、浮動小数点の演算順序、NaN、符号付きゼロ、トラップは変わりません。」「256-bit ベクトルを渡して直接呼ぶ関数は同じ命令セットでコンパイルし、それ以外の呼び出し先は portable 版のままです。」と定めています。「SIMD 値型」は、`mask8x32` を「256-bit 用の」マスク型に数えています。

- 原因（行番号は HEAD `53d32133` のもの）: AVX2 版が呼ぶ関数のうち、どれを AVX2 でもコンパイルするかを、`src/llvm_cpu.rs` の `multiversion`（217〜218 行の `wide_edge`）が決め、`version_at`（514〜518 行）が呼び出しをその版に替えます。どちらも、呼び出しの行に 256-bit のベクトルがあるかを、`src/llvm_simd.rs` の `holds_wide_vector`（107 行）に尋ねます。この関数が探す `WIDE_VECTORS`（5〜12 行）は、数値の 6 つの型だけを持ち、`mask8x32` の LLVM の型 `<32 x i1>` を持ちません。そのため、AVX2 版の `tally` は portable 版の `below` を呼びます。

  LLVM は `<32 x i1>` を、AVX2 を使う関数では `ymm` レジスタ 1 つで渡し、使わない関数では 32 個の 1 バイトに分けて渡します。結果の型では、portable 版の `below` は、結果を書く場所のアドレスを `%rdi` で受け取ります。AVX2 版の `tally` はそのアドレスを渡さず、`%rdi` には `data` のアドレスが残っているので、`below` は配列の先頭に書き込みます。

```text
tz.fn.Main.below:                         # portable 版
	movq	%rdi, %rax
	movl	$1048575, (%rdi)
	retq
tz.fn.Main.tally.cpu.avx2:                # 呼び出しの前後
	callq	tz.fn.Main.below
	vpand	(%rsp), %ymm0, %ymm0        # 結果を ymm0 から読む
```

  引数では、portable 版は 6 個の汎用レジスタとスタックの 26 個の場所を読みます。AVX2 版はどちらにも書かないので、マスクも後ろの引数も、残っていた値になります。Windows x64 の `below` も、結果のアドレスを `%rcx` で受け取り、同じように食い違います（アセンブリーを読んで確かめた）。

- 同じ原因のほかの形: AVX2 版か AVX-512 版から `mask8x32` を渡すか受け取り、同じ行に数値の 256-bit ベクトルがない、すべての直接の呼び出しです。
  - 組み込みの `Simd.to_bitmask`・`Simd.any`・`Simd.all`（`-O0`。`find` の形）。`-O1` 以上ではインライン展開される。
  - `mask8x32` を引数か結果に持つ関数と、`mask8x32` の入ったレコード・タプル・固定長配列を渡す関数。`@inline(never)` がなくても、大きいか再帰する関数は `-O3` で壊れる。属性のない 33 行のトークナイザーの補助関数（`ref [ubyte] -> mask8x32 -> i64 -> mut Stats -> unit`、呼び出し 3 か所）で、AVX2 版が既定の `-O3` で SIGSEGV で終わるのを確かめた。
  - 関数値で `mask8x32` を渡す関数。数値のベクトルなら `E1005` になるが、`mask8x32` は検査を通る。次のプログラムは `62` を返すはずが、`-O0` の AVX2 版で SIGSEGV になる（`-O3` ではインライン展開されて正しい）。

```text
/// Counts the bytes of `text` (whole 32-byte blocks) that are one of `marks`.
@cpu ["avx2"]
def count :: ref [ubyte] -> ref [|ubyte|] -> i64 = \text marks ->
    let mut total = 0
    let mut i = 0
    while i + 32 <= text.length do
        let block: i8ux32 = Simd.load text i
        let none: mask8x32 = Simd.splat false
        let hits = List.fold (\seen mark -> seen ||| Simd.eq block (Simd.splat mark)) none marks
        total = total + Int.count_ones (Simd.to_bitmask hits)
        i = i + 32
    total

def main :: unit -> i32 = \() ->
    let text = Array.init 256 (\k -> if k % 6 == 5 then 44uy elif k % 11 == 0 then 32uy else 98uy)
    let marks = [|44uy, 32uy, 10uy|]
    do! IO.puts (count (ref text) (ref marks))
    0
```

  ほかの型は壊れません。30 種類の IR の型と 7 種類の引数・結果の並びについて、LLVM が使うレジスタとスタックの位置を各版で比べると、x86-64 で portable 版と違うのは、数値の 256-bit ベクトルと `<32 x i1>` だけでした（`f16x16` は、境界では `<16 x i16>` で渡すので、もう一覧にある）。レーン数が 16 以下のマスクは、どの版でも同じ `xmm` で渡します。Arm64 の SVE 版では、どの型も同じ位置です。

- 見つけ方: 版の作り方と呼び出しの替え方を Lean 4 で書き、関数 4 個の呼び出しグラフ 16,777,216 個を列挙して、AVX2 版からの呼び出しの両側が同じ場所を使うかを調べました。今の一覧では 13,653,407 個が食い違い、`<32 x i1>` を足すと 0 個になります。反例の核だけを取り出したモデルと、直した規則がどの大きさのグラフでも正しいことの証明は、[GB39-appendix-model.md](GB39-appendix-model.md) にあります。

## 進め方

1. `src/llvm_simd.rs` に、版の境界で広いとみなす型の一覧を、`WIDE_VECTORS` に `"<32 x i1>"` を足したものとして別に作ります。`wide_types` と `holds_wide_vector` は、どちらの一覧を使うかを引数で受け取ります。
   - 新しい一覧を使うのは、`"avx2"` と `"avx512"` の版だけです。`src/llvm_cpu.rs` の 218 行（版を作る判定と `E1005`）では、`collect_for_mask` に `X86_FMA_LEVELS` の水準を渡す呼び出し（244〜248 行）で使い、515 行（呼び出しの替え先）では、作る版がその水準のときに使います。121 行の `wide_types` は、一覧ごとに 1 回ずつ求めます。`wide_types` が最初に型を探す早期の `return` も、同じ一覧で判定します。
   - `"sse4.2"` と SVE の版は、今の一覧のままにします。これらの版は `<32 x i1>` を portable 版と同じ場所で渡すので、今も正しく動きます。すべての版で新しい一覧を使うと、上の `List.fold` のプログラムの命令セットを `"sse4.2"` か `"sve"` だけにしたものが、理由なく `E1005` になります（ソースの複製で確かめた）。
   - `with_vector_alignment` は、今の `WIDE_VECTORS` のままにします。この処理は、広い型の load と store に `align 16` を書きます。`<32 x i1>` の場所は 4 バイト境界までしか保証されないので、一緒に足すと、成り立たない境界を LLVM に伝えます。
2. `src/llvm_simd.rs` の `WIDE_VECTORS` の説明と、`src/llvm_cpu.rs` の `multiversion` の説明（93〜96 行）に、`mask8x32` が境界で広い型に入る理由（x86-64 では AVX2 の有無で渡し方が変わる）を書きます。
3. 上の `List.fold` の形は、`mask8x32` を渡す関数値の呼び出しなので、`i32x8` と同じく、x86-64 のビルドで、`-O0` でも `-O3` でも `E1005` になります。今 `-O3` で動いているのは、LLVM がインライン展開で境界を消しているからで、コンパイラが正しさを保証しているのではありません。今の `-O3` で動くプログラムが新しく拒否されるので、できれば GB55 の中継関数を先に入れます。`E1005` が `check` ではなくビルドで出ることは、GB55 で扱います。そのチケットの中継関数が先に入っているときは、`mask8x32` の呼び出しも中継関数を通し、`62` を返すようにします。
4. 回帰テストを足します。
   - `tests/multiversion.rs`: `below` と `tally` の形（`@cpu ["sse4.2", "avx2"]`）を x86-64 の版でビルドした IR に、`@"tz.fn.Main.below.cpu.avx2"` の定義があり、`tally.cpu.avx2` がそれを呼び、`below.cpu.sse4.2` がないこと。`with_vector_alignment` が `<32 x i1>` の load と store を変えないこと（`src/llvm_simd.rs` の単体テスト `only_the_lines_of_wide_vectors_are_read`）。
   - `tests/fixtures/cpu_versions/Main.tz` に `tally` と `find` を足し、表示に結果を加えます。`tests/cpu_kernels.mjs` の期待する行（`line`）も、JavaScript で同じ値を計算して直します。この行は、`-O0` と `-O3` で、CPU が持つすべての版について比べられます。CI の Linux x64 は AVX2 版を実行します。
5. `mask8x32` を渡す補助関数を持つ `@cpu` 関数では、補助関数の版が増えるので、コードが大きくなります。`mask8x32` を渡す呼び出しがないプログラムの IR は変わりません（付録の `unchanged`）。`tests/fixtures/cpu_versions` の、clang に渡す IR が、x86-64 と Arm64 の Linux 向けの `-O0` と `-O3` で 1 バイトも変わらないのを、ソースの複製で確かめました。仕様は直した後の動作のとおりなので変えません。

## 受け入れ条件

- [x] `tests/fixtures/cpu_versions/Main.tz` と `tests/cpu_kernels.mjs` に `find`・`tally`・`bytes[0]` を追加し、macOS arm64 で `node tests/cpu_kernels.mjs target/debug/tsuzuri` が通過（Linux x86-64 AVX2 実行は CI で検証）。
- [x] x86-64 向け IR に `@"tz.fn.Main.below.cpu.avx2"` の定義があり、`tally.cpu.avx2` がそれを呼び、`below.cpu.sse4.2` および `below.cpu.sve` が生成されない（`tests/multiversion.rs::gb39_mask8x32_versions_avx2_not_sse42` で検証）。
- [x] `List.fold` のプログラムは `GB55` の先行実装により直接呼び出しへ特殊化され、`avx2` 版も `.cpu.avx2` 付きで生成される。特殊化されない関数値経由の `apply` は `avx2` で `E1005` になる（`GB55` が `analyze` で一様に検査）。
- [x] `"sse4.2"` および `"sve"` では `below` が portable 版のまま受理される。
- [x] `Simd.any`・`Simd.all`・`Simd.to_bitmask` の `<32 x i1>` 直接呼び出しは `avx2`/`avx512` の境界判定に含まれる。
- [x] `<32 x i1>` の load と store に `align 16` が足されない（`llvm::simd::tests::only_the_lines_of_wide_vectors_are_read` で検証）。
- [x] `WIDE_VECTORS` 自体は変更していないため、`mask8x32` を使わない既存関数のアライメントと版生成は不変。
- [x] `cargo test --locked --test suite_codegen multiversion::`（既存 7 passed + 新規 1 passed）、`cargo test --locked --lib llvm::simd`（1 passed）、`node tests/cpu_kernels.mjs target/debug/tsuzuri` が通る。

## 実装と検証（2026-12-25）

### 変更内容
- `src/llvm_simd.rs`: `WIDE_VECTORS`（`with_vector_alignment` 用 6 型）を維持したまま、`<32 x i1>` を加えた `WIDE_BOUNDARY_VECTORS`（7 型）を追加。`wide_types_for`・`holds_wide_vector_for` を追加し、既存 `wide_types`・`holds_wide_vector` は `WIDE_VECTORS` へ委譲。単体テスト `only_the_lines_of_wide_vectors_are_read` に `<32 x i1>` 不変検証を追加。
- `src/llvm_cpu.rs`: `multiversion` で `wide_avx = simd::wide_types_for(&ir, &simd::WIDE_BOUNDARY_VECTORS)` を算出し、`collect_for_mask` の `X86_FMA_LEVELS`（`avx2`/`avx512`）および `version_at`（`hw_fma` 時）でのみ `WIDE_BOUNDARY_VECTORS` と `wide_avx` を使用。`sse4.2`・`sve`・`sve2` は従来どおり `WIDE_VECTORS` と `wide` を使用。
- `tests/multiversion.rs`: `gb39_mask8x32_versions_avx2_not_sse42` を追加。
- `tests/fixtures/cpu_versions/Main.tz`, `tests/cpu_kernels.mjs`: `below`・`tally`・`find` と JavaScript 参照値の確認を追加。

### 検証コマンドと結果
- `cargo fmt --all -- --check`: 通過。
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 通過（警告 0 件）。
- `node scripts/slot.mjs -- cargo test --locked --lib llvm::simd`: `1 passed; 0 failed`。
- `node scripts/slot.mjs -- cargo test --locked --test suite_codegen multiversion::`: 既存 7 passed、修正後新規 `gb39_mask8x32_versions_avx2_not_sse42` が `1 passed; 0 failed`。
- `node tests/cpu_kernels.mjs target/debug/tsuzuri`: generic/native `-O0`/`-O3` 通過、Linux x86 変種クロスコンパイル通過。

### チケットからの差異・備考
- `GB55` が先行して `main` に入っていたため、`List.fold` は直接呼び出しへ特殊化されて `.cpu.avx2` 版が生成され、非特殊化の関数値 `apply` は `analyze` 段階で `E1005` となった。テストもその挙動に合わせて記述した。
- macOS arm64 環境のため、Linux x86-64 AVX2 実機での実行は CI で確認する。ワークスペース T2 は統合フェーズへ保留。

## 対象外

- 関数値を通して 256-bit のベクトルを渡す関数を、`check` とビルドで同じ判定にすること。GB55 で扱う。
- `avx512` を書いた関数の `-O0` のビルドが、マスクを返す関数の呼び出しで失敗すること。別の LLVM の誤りで、GB55 で扱う。
