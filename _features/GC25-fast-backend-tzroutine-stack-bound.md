# GC25: 大きい `Maybe` の値などを多く作る `tzroutine` が、`--backend fast` でビルドしたときだけスタックオーバーフローで終わる

| 項目 | 内容 |
| --- | --- |
| ID | GC25 |
| 分類 | 不具合（高速バックエンド。`tzroutine` のスタックの見積もりの不足） |
| 優先度 | P2（無限に再帰しない正しいプログラムが、高速バックエンドだけで異常終了する。溢れはガードページで止まるので、メモリは壊れない。frame が見積もりを約 32 KiB 以上超える関数だけで起きる。リポジトリの `tests/fixtures`・`benchmarks`・`examples` から作った native の module 293 個のうち、翻訳できる 279 個の 50,465 関数では、超過は最大 656 バイトで、該当するものはない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | PM13・PB05・PB42・A45 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正と 2 のテストは、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（言語の意味も、利用者向けの文書の約束も変えない。高速バックエンドの `tzroutine` のスタックは、今の既定の 1 MiB になる） |
| 影響 | `tzroutine { ... }` を起動する native のプログラムのうち、次のもの。(1) `--backend fast` の `build`・`run`・`test`。(2) `--backend` を付けない `-O0 --emit object`（高速バックエンドが自動で使われる。PB42）。(3) Windows の `-O0` の実行ファイル（同じ理由。ソースで確かめただけで、実行していない）。macOS と Linux の実行ファイルは、`tzroutine` を起動するときは `--backend` がなければ Clang で作られるので（`src/driver.rs` の 5183〜5187 行）、影響を受けない。Linux では実行していない |
| 主な影響ファイル | `crates/tsuzuri-fast-backend/src/call.rs`（`Lower::call`）, `tests/fast_backend.mjs`（`checks`）, `docs/architecture/05-llvm-wasm-and-abi.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def main :: unit -> i32 = \() ->
    let done: Channel<i64> = Channel.make 1
    let out = Channel.share (ref done)
    tzroutine {
        let rows: [Maybe<[i64; 500]>] = [None, None, None, None, None, None, None, None, None, None, None, None, None, None, None, None, None, None, None, None]
        Channel.send (ref out) rows.length
    }
    do! IO.puts (match Channel.recv (ref done) with | Some v -> v | None -> -1)
    0
```

- 実際の結果: 高速バックエンドだけが失敗します。`-O0`（`--backend` なし）と `-O3`（既定）も `20` を出力します。

```text
$ tsuzuri run Main.tz -O0 --backend fast
trap: stack overflow
./Main.tz:1:1: error[E2005]: program terminated with signal: 6 (SIGABRT); stack overflow: the stack was exhausted by deep recursion; reduce the recursion depth or use a loop
  1 | def main :: unit -> i32 = \() ->
    | ^
$ tsuzuri run Main.tz -O0 --backend llvm
20
```

`tzroutine` のブロックを `export def run :: i64 -> i64` の中に移し、`tsuzuri build Main.tz --emit object -O0 -o lib.o` の object を C のホストから呼ぶと、`--backend` を付けなくても SIGBUS（終了コード 138）で、何も表示せずに終わります。`--backend llvm` を足すと正しい値を返します。

- 期待する結果と根拠: すべての経路で `20` です。
  - `docs/language/01-overview-and-declarations.md` の冒頭の「高速バックエンド」の段落: 「IR・診断・終了コード、整数の折り返し・NaN・符号付きゼロ・トラップ・`E2005` の報告・`--trap-info` の位置表は `llvm` と同一で」
  - `docs/architecture/05-llvm-wasm-and-abi.md` の「`tzroutine` の静的コールグラフスタック上限解析とサイズクラス別スタックプール（PM13）」は、見積もりを「100% 保守的な静的コールグラフ解析」と書いています。見積もりは、実際に使うスタックより小さくならないはずです。

- 原因（行番号は HEAD `53d32133` のもの）:

`src/llvm_tzroutine_stack.rs` の `with_sized_spawns`（`src/llvm.rs` の 3192 行が呼ぶ）は、バックエンドを選ぶ前の LLVM IR から各関数の frame を見積もり、最も深い経路の合計に 32 KiB を足した値を `tsuzuri_tz_spawn_sized` に渡します。ランタイムの `tzr_select_class`（`src/runtime/tzroutine.c` の 957 行）は、値が 48 KiB 以下なら 48 KiB、128 KiB 以下なら 128 KiB、それ以外は既定の 1 MiB のスタックを選びます。

見積もりの `ssa_result_spill_bytes`（692 行）は、命令の結果 1 つにつき、LLVM の型の大きさを 1 回だけ数えます。高速バックエンド（`crates/tsuzuri-fast-backend/src/`）の frame には、ほかに次の領域があります（「見積もり」は `--emit llvm` の出力から計算した、その関数だけの値で、単位はバイト）。

| 数えていない領域 | 例の関数 | 見積もり | 実際の frame |
| --- | --- | --- | --- |
| 17 個以上のスカラーからなる aggregate の定数。使う場所ごとに slot を 1 つ取る（`lower.rs` の `large_const`、655 行） | 上の `tzroutine` のブロック。`None` 1 つは `insertvalue %Union zeroinitializer, ...` で、4,008 バイトの slot が、数えた結果と、数えない定数の 2 つになる | 81,040 | 160,464 |
| 同じブロックに大きい phi が 2 つ以上あるときの、辺ごとのコピー先（`lower.rs` の `edge_args`、728〜736 行） | `Maybe<[i64; 60]>`（488 バイト）の引数 4 つを、30 か所の末尾の再帰呼び出しで入れ替える関数（下の `step`） | 65,144 | 123,104 |
| vector のレーン。レーン 1 つが Cranelift の 1 つの値になり（`types.rs` の 57 行）、退避に 8 バイトを使う | `i8ux32` の値が 176 個同時に生きる関数。1 個を 32 バイトと数えるが、256 バイトを使う | 8,848 | 45,216 |
| 16 個以下のスカラーからなる aggregate。スカラー 1 つが Cranelift の 1 つの値になり、退避に 8 バイトを使う | `i8u` のフィールド 16 個の record（16 バイト）を引数 8 つで受け取る関数の呼び出しを、45 段に入れ子にした関数 | 6,384 | 46,288 |

上のプログラムが要求するのは、`--emit llvm` の出力では 118,136 バイト（呼び出し先を含む見積もり 85,368 と 32 KiB）、`--backend fast` の実行ファイルの中では 119,856 バイトなので、どちらでも 128 KiB のスタックになり、160,464 バイトの frame が入りません。`None` の数を 1〜26 個で試すと、溢れるのは 11 個と 17〜22 個です。ほかの数では、frame が選ばれたスタックに収まるか、既定の 1 MiB が選ばれるので動きます。Clang の `-O0` では、同じブロックの frame は 208 バイトです。4,096 バイトより大きい aggregate は、`src/llvm_return_slot.rs` の `rewrite_large_aggregates`（105 行）が先に `alloca` に変えるので、見積もりに入ります。高速バックエンドは frame を確保するときに 4 KiB ごとに触れるので、溢れは必ずガードページで止まります。

- 同じ原因のほかの形（どれも `--backend fast` だけがスタックオーバーフローになる）:
  - `Maybe<[i64; 500]>` を返し、`if`・`elif` の `None` の出口が 13 個ある関数を、`tzroutine` から呼ぶ（12 個なら動く）。
  - `i8ux32` の値が 176 個同時に生きる関数を、`tzroutine` から呼ぶ（175 個なら動く）。
  - `record Row { a: i8u, …, p: i8u }`（フィールド 16 個）を 8 つ受け取り、フィールドごとに 8 つの値の `^^^` を取った `Row` を返す `join` の呼び出しを、最後の引数で 45 段に入れ子にし、残りの引数を `make 1`・`make 2`…（各フィールドは `(n + 0) as i8u`・`(n + 1) as i8u`…）で作る関数を、`tzroutine` から呼ぶ（40 段なら動く）。
  - 次の `step` を、`tzroutine` から `step 5 None row None None`（`row` は `Some (FixedArray.init (\i -> i + 7))`）で呼ぶ。`| 1` から `| 29` までの腕は同じ形なので、2 つだけ書きます。`--backend llvm` は `7` を返します。
  - 再現プログラムのブロックを `test` の中に書く。`tsuzuri test --backend fast` では `not ok` になり、`tsuzuri test` では通る。

```text
def rec step :: i64 -> Maybe<[i64; 60]> -> Maybe<[i64; 60]> -> Maybe<[i64; 60]> -> Maybe<[i64; 60]> -> i64 = \n a b c d ->
    match n with
    | 0 -> (match a with | Some v -> v[0] | None -> -1)
    | 1 -> step (n - 1) b c d a
    | 2 -> step (n - 1) b c d a
    | _ -> step (n - 1) b a d c
```

- 回避方法: 環境変数 `TSUZURI_TZROUTINE_STACK_KIB=1024` を付けて実行すると、失敗する実行ファイルも `20` を出力します（値を指定すると、見積もりは使われません）。
- 見つけ方: 見積もりと高速バックエンドの、vector の値が使う大きさの式を Lean 4 に写し、差に上限がない（どんな定数の余裕を足しても足りない）ことを証明しました（レーン 8〜64 ビット、1〜32 本、同時に生きる値は 4,096 個まで）。定数・phi・小さい aggregate の領域は、再現の確認のときにソースから見つけ、frame を測って確かめました。原因の説明にモデルは要らないので、付録はありません。

## 進め方

1. `crates/tsuzuri-fast-backend/src/call.rs` の `Lower::call` で、`Callee::Direct` の呼び出し先の名前が `tsuzuri_tz_spawn_sized` のときは、3 つ目の引数を IR の値ではなく 0 にします。引数は 3 つともスカラーなので、先頭の 2 つを `scalar_op` で読み、`iconst` の 0 を足して呼び出します。ランタイムは 0 を「見積もりなし」として扱い、既定の大きさ（1 MiB か、`TSUZURI_TZROUTINE_STACK_KIB` の値）を選びます。見積もりに上限がない `tzroutine` に、今も使われている経路です。この修正を試すと、再現プログラム、C のホストから呼ぶ object、「ほかの形」の 5 つは、どれも `--backend llvm` と同じ結果になりました。

   この案を選ぶ理由は次の 3 つです。
   - IR を変えないので、Clang でビルドする `tzroutine` は小さいスタックのままで、翻訳できずに Clang へフォールバックしたときも見積もりがそのまま使われます。
   - 高速バックエンドの割り付けが変わっても、見積もりを合わせ直す必要がありません。
   - 増えるのは仮想アドレスの予約だけです。チャンネルを待つ `tzroutine` を 10,000 個起動するプログラムを `--backend fast` でビルドし、今の 48 KiB のスタックと、修正したコンパイラの 1 MiB のスタックで 3 回ずつ実行すると、最大 RSS はどちらも約 170 MB、CPU 時間は 0.11〜0.16 秒と 0.13〜0.18 秒でした（ほかの処理が動いているマシンでの値）。

   もう 1 つの案は、`src/llvm_tzroutine_stack.rs` で上の 4 つの領域も数えることです。見積もりはバックエンドを選ぶ前に 1 回だけ作られるので、Clang の `tzroutine` のスタックまで大きくなり、高速バックエンドの割り付けを変えるたびに見積もりも直すことになるので、採りません。

   関数名の比較なので、ランタイムの関数の名前を変えると、この規則は何も言わずに効かなくなります。2 のテストがそれを検出します。

2. 回帰テストとして、`tests/fast_backend.mjs` の `checks` に `step` を 1 つ足します。次の 3 つを `--backend fast` と `--backend llvm` でビルドして実行し、`observe` の結果が同じで、終了コードが 0 であることを確かめます。どれも、直す前は `--backend fast` が失敗し、修正を試したときは 3 つとも通りました。
   - 上の `Main.tz`（`tzroutine` の中の配列）
   - 30 か所で自分を呼ぶ `step` を、`tzroutine` から呼ぶプログラム（腕は JavaScript で文字列を作る）
   - `let v1 = v0 + k` の形の行で `i8ux32` の値を 200 個作り、最後に逆の順で `Simd.sum_lanes` を合計する関数を、`tzroutine` から呼ぶプログラム（JavaScript で文字列を作る）

3. `docs/architecture/05-llvm-wasm-and-abi.md` の PM13 の節で、「WebAssembly（JSPI）は既存の…」の文の後に、高速バックエンドは見積もりを使わずに既定のスタックを使うことと、その理由（定数・phi・レーン・小さい aggregate の領域が見積もりに入らない）を書き、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は変えません。

## 受け入れ条件

- [ ] 環境変数 `TSUZURI_TZROUTINE_STACK_KIB` を付けずに `tsuzuri run Main.tz -O0 --backend fast` を実行すると、`20` を出力して終了コード 0 で終わる。
- [ ] 再現プログラムのブロックを `export def run :: i64 -> i64` に移したものを `tsuzuri build Main.tz --emit object -O0 -o lib.o` でビルドし、C のホストから `tz_run` を呼ぶと、`--backend llvm` の object と同じ値を返す。
- [ ] 「同じ原因のほかの形」の 5 つが、`--backend fast` で `--backend llvm` と同じ結果になる。
- [ ] `tsuzuri build Main.tz -O0 --emit llvm -o main.ll` の出力が、修正の前後で 1 バイトも変わらない（HEAD `53d32133` では、`@tsuzuri_tz_spawn_sized` の呼び出しの 3 つ目の引数が `i64 118136`）。
- [ ] `tzroutine` を起動しないプログラムを `-O0 --backend fast --emit object` でビルドした object が、修正の前後で 1 バイトも変わらない（修正を試したときに変わったのは、翻訳できる 279 個の module のうち、`tsuzuri_tz_spawn_sized` を呼ぶ 14 個だけだった）。
- [ ] `node tests/fast_backend.mjs target/debug/tsuzuri`、`cargo nextest run --locked --test fast_backend`、`cargo nextest run --locked --test suite_concurrency tzroutine::` が通る。

## 対象外

- 高速バックエンドの frame が既定の 1 MiB にも入らない関数。再現プログラムの `None` を 135 個にすると、見積もりは使われず、frame は 1,082,304 バイトになり、修正の後も `--backend fast` だけがスタックオーバーフローになる（`TSUZURI_TZROUTINE_STACK_KIB=2048` を付ければ動く）。frame を小さくするには、定数の slot を使い回すなど、割り付けの変更が要る。
- 見積もりが Clang の `-O0` の frame より小さくなる誤り。同じ `src/llvm_tzroutine_stack.rs` の別の原因なので、GB07 で直す。
- 再帰がないのに「deep recursion」と表示する `E2005` の文面。GB28 で扱う。
- `docs/language/04-computation-and-concurrency.md` の「tzroutine」が、スタックの予約を常に 1024 KiB と書いていること。GC07 で直す。
