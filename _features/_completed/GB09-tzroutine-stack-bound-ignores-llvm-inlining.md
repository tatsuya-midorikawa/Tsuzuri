# GB09: 大きいローカル配列を持つ関数を 2 段以上の関数から呼ぶ `tzroutine` が、既定の `-O3` でスタックオーバーフローになる

| 項目 | 内容 |
| --- | --- |
| ID | GB09 |
| 分類 | 不具合（`tzroutine` のスタックの上限の計算。LLVM のインライン展開で大きくなる frame を数えない） |
| 優先度 | P1（再帰も `extern` も属性もない正しいプログラムが、既定の設定で異常終了する。64 KiB の配列を使う関数を、入れ子の 2 つの関数が呼ぶだけで起きる。溢れはガードページで止まる。`Net.read` を呼ぶ場合に限り、止まらずにほかの `tzroutine` のスタックを書き換える） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 関連 | PM13・PM02・TZ02 |
| 親 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 状態 | done |
| 起票 | 2026-12-23（GB08 の再現を確かめているときに見つけ、別の担当が反証を試みて再現した。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（言語の意味も文書の約束も変えない。見積もりを、文書のとおり実際より小さくならない値に直す） |
| 影響 | `tzroutine { ... }` を起動する native のプログラムの `-O1`〜`-O3`（既定は `-O3`）。macOS arm64 で確かめた。`-O0` と `--backend fast` では起きない。見積もりとインライン展開はターゲットに共通なので、Linux と Windows でも起きる【推定】。WebAssembly は見積もりを使わない |
| 主な影響ファイル | `src/llvm_tzroutine_stack.rs`（`StackSolver::stack_of`、`with_sized_spawns`）, `tests/tzroutine.rs`, `tests/tzroutine.mjs`, `docs/architecture/05-llvm-wasm-and-abi.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def digest :: i64 -> i64 = \seed ->
    let mut table: [i64; 8192] = FixedArray.init (\i -> i * seed % 1009)
    let mut at = seed % 8192
    for _ in 0 ..< 3000 do
        table[at] = table[at] + 1
        at = (at * 7 + table[at]) % 8192
    table[at]

def third :: i64 -> i64 = \seed ->
    let key = digest (seed + 3)
    if key % 2 == 0 then digest (key / 2 + 1) else key

def second :: i64 -> i64 = \seed ->
    let key = digest (seed + 2)
    if key % 2 == 0 then third (key / 2) + 2 else third (3 * key + 1) + 1

def first :: i64 -> i64 = \seed ->
    let key = digest (seed + 1)
    if key % 2 == 0 then second (key / 2) + 2 else second (3 * key + 1) + 1

def main :: unit -> i32 = \() ->
    let done: Channel<i64> = Channel.make 1
    let out = Channel.share (ref done)
    tzroutine { Channel.send (ref out) (first 1 + first 2) }
    do! IO.puts (Maybe.or 0 (Channel.recv (ref done)))
    0
```

- 実際の結果: 既定の設定で、毎回失敗します。

```text
$ tsuzuri run Main.tz
trap: stack overflow
./Main.tz:1:1: error[E2005]: program terminated with signal: 6 (SIGABRT); stack overflow: the stack was exhausted by deep recursion; reduce the recursion depth or use a loop
```

| 経路 | 結果 |
| --- | --- |
| `-O3`（既定）、`-O2`、`-O1` | `trap: stack overflow`、終了コード 134 |
| `-O3`、`TSUZURI_TZROUTINE_STACK_KIB=1024` で実行（すべての `tzroutine` のスタックが 1 MiB になる） | `758` |
| `-O0`、`-O0 --backend fast` | `758` |

- 期待する結果と根拠: すべての経路で `758` です。ソースのとおりに実行すると、`digest` の `table`（65,536 バイト）は同時に 1 つしか生きません。`docs/architecture/05-llvm-wasm-and-abi.md` の「`tzroutine` の静的コールグラフスタック上限解析とサイズクラス別スタックプール（PM13）」は、見積もりを「**100% 保守的な静的コールグラフ解析**」と書いています。

- 原因（行番号は HEAD `53d32133` のもの）:

`src/llvm.rs` の 3192 行は、Clang を呼ぶ前の LLVM IR に `with_sized_spawns` を実行し、`tzroutine` のスタックの大きさを決めます。`src/llvm_tzroutine_stack.rs` の `StackSolver::stack_of`（1304〜1354 行）は、関数のスタックを「自分の frame + 呼び出し先の最大」と計算します。関数を呼び終わればその frame はなくなる、という前提です。

その後で、LLVM が `digest` を `first`・`second`・`third` のそれぞれにインライン展開します。展開された `table` は呼び出し元の frame の一部になり、呼び出し元が別の関数を呼んでいる間も残ります。

| 関数 | 見積もり | `-O3` の実際（`clang -fstack-usage`） |
| --- | --- | --- |
| `tzroutine` の本体と `first` | 1,888 | 65,616（`first` と `digest` が展開された） |
| `second` と `third` | 1,168 | 65,552（`third` と `digest` が展開された） |
| `digest` | 66,904（1 回だけ数える） | 0（すべて展開された） |
| 合計 | 69,960（要求は 32 KiB を足した 102,728） | 131,168 |

要求が 128 KiB 以下なので 128 KiB（131,072 バイト）のスタックが選ばれ、2 つの frame だけで溢れます。余裕の 32 KiB は、大きい配列が 1 つ余分に残るだけで足りなくなります。

- 同じ原因のほかの形:
  - `digest` を呼ぶ関数に `@inline(never)` を付けても変わらない。次の `outer` を `tzroutine` から `outer 1` で呼ぶと、`-O0` は `399`、`-O1`〜`-O3` は `trap: stack overflow` になる。`digest` のほうに `@inline(never)` を付けると `-O3` でも `399` になるので、原因は `digest` の展開である。

```text
def digest :: i64 -> i64 = \seed ->
    let mut table: [i64; 8192] = FixedArray.init (\i -> i * seed % 1009)
    let mut at = seed % 8192
    for _ in 0 ..< 3000 do
        table[at] = table[at] + 1
        at = (at * 7 + table[at]) % 8192
    table[at]

@inline(never)
def inner :: i64 -> i64 = \seed -> digest (seed + 2)

@inline(never)
def outer :: i64 -> i64 = \seed -> inner (digest (seed + 1)) + 1
```

  - 展開されるのは、名前で呼ぶ関数だけではない。IO アクションのクロージャも、`let!` の場所に展開される。次の `inner`・`outer` を上のものと置き換えると、`-O0` は `400`、`-O3` は `trap: stack overflow`（終了コード 134）になる。要求は 104,504 バイトである。`IO { return digest (seed + 2) }` を `let!` で実行する形も、同じく `-O3` で溢れる。

```text
@inline(never)
def inner :: i64 -> i64 = \seed ->
    let! key = IO.map (\z -> digest (seed + z)) (IO.pure 2)
    key + 1

@inline(never)
def outer :: i64 -> i64 = \seed ->
    let! key = IO.map (\z -> digest (seed + z)) (IO.pure 1)
    inner key + 1
```

  - 一番奥の関数が `Net.read` を呼ぶと、溢れがガードで止まらず、ほかの `tzroutine` のローカル変数が書き換わる（GB08 の再現プログラム。21,600 バイトの表と 4 段の関数）。
- 回避方法: 大きいローカル配列を持つ関数に `@inline(never)` を付けるか、`TSUZURI_TZROUTINE_STACK_KIB=1024` を付けて実行します。
- 見つけ方: 別のチケットの再現プログラムを、見積もりの誤りを含まない要素の型で書き直したときに、実行で見つけました。見積もりのモデルは IR の呼び出しグラフを実行時の姿と同じとみなしていたので、この誤りを示しません。原因の説明にモデルは要らないので、付録はありません。

## 進め方

1. `src/llvm_tzroutine_stack.rs` で、「呼び出し元に展開されて、frame に残ることがある呼び出し先」を足します。関数 `f` の frame の見積もり（今の `raw_frame`）を `F(f)` とします。

   | 値 | 計算 |
   | --- | --- |
   | `I(g)`: `g` が展開されたときに、呼び出し元の frame へ足される大きさ | `noinline` の関数、再帰する関数、本体が IR にない関数は 0。それ以外は `E(g)` と、`g` の中の呼び出しの `I` の最大の和 |
   | `E(f)`: `f` 自身の frame | `F(f)` と、`f` の中の `alwaysinline` の関数の呼び出しごとの `E` の合計の和 |
   | `IO.run` の呼び出しの `I` | 実行する IO アクションのクロージャの `apply` の関数の `I`。`IO.map` では、変換の関数の `I` と、元の IO アクションの `I` の大きいほう。関数が返す IO アクションでは、その関数が返すものの最大 |
   | `D(f)`: `f` から先のスタック（`stack_of` の結果） | `E(f)` と、`f` の中の呼び出し `c` ごとの「`D(c の呼び出し先)` + `c` 以外の呼び出しの `I` の最大」の、最大の和 |
   | 呼び出し先が `alwaysinline` の関数 `h` のとき | `E(h)` はもう `E(f)` に入っているので、`I(h)` と `D(h)` から `E(h)` を引いた値を使う |

   同じ関数を 2 か所で呼ぶときは、もう片方の呼び出しも「`c` 以外の呼び出し」に数えます。呼び出しの数は、`with_sized_spawns` が `define` の本体を走査するところ（1482 行から）で、呼び出し先ごとに数えます。`noinline` は `define` の行から読みます。`IO.run` の経路（1331〜1349 行）と、`leaf_helper_max` にも、同じく「ほかの呼び出しの `I` の最大」を足します。

   表の `IO.run` の行を省くと、`IO.map` の形が残ります。その行がない規則では、要求は 108,192 バイトで、`-O3` の実行は溢れたままでした。IO アクションの形は、すでに `IoExpr`（`LeafDesc`・`FromCall`・`Map`）として集めてあるので、それをたどります。

   ほかの呼び出しの `I` を合計ではなく最大にするのは、`-O1`〜`-O3` の LLVM が、同時に生きない配列に同じ場所を使うからです。1 つの関数に、12,000 バイトの表を持つ 15 個の関数（途中の `return`、表の貸し出し、表の複製を含む 5 種類）を展開させると、frame は `-O1` で 24,080 バイト、`-O3` で 24,064 バイトになり、一番大きい関数 1 つ分（表 2 つ）でした。最大で数えた見積もりは 53,592 バイトです。

   `alwaysinline` の関数だけは合計にします。`-O0` でも展開され、`-O0` では場所を共有しないためです（1,000 バイトの `alloca` を持つ `alwaysinline` の関数を 6 回呼ぶ関数の frame は、`-O0` で 6,080 バイト、`-O1` と `-O3` で 1,040 バイト）。

   表の最後の行を省くと、`alwaysinline` の関数の frame を 2 回数えます。既定の `-O3` の IR では `tz.apply.*` がどれも `alwaysinline` なので、影響は小さくありません。GB07 の修正と合わせたとき、`tests/tzroutine.rs` の `sizes_bounded_tzroutines_and_falls_back_for_recursion_indirect_and_extern` にある `Net.read_into` の `tzroutine` の要求は 50,772 バイトになり、48 KiB を超えてテストが失敗しました。`docs/architecture/05-llvm-wasm-and-abi.md` の PM13 の節は、この経路に「Class 0」（48 KiB）を選ぶと書いています。最後の行を入れると 48,424 バイトに収まります（余りは 728 バイト）。

   採らない案は次の 2 つです。
   - すべての呼び出しを合計にする: 下の測定で、1 MiB になる `tzroutine` が 23 から 27 に増えます。
   - 大きい配列を持つ関数に `noinline` を付ける: `tzroutine` を起動しない経路の性能まで変わります。

2. 影響は、複製したソースで次のように確かめました。
   - `Main.tz` と `inner`・`outer` のプログラムは、`-O0`・`-O1`・`-O3` の 3 回ずつで `758` と `399` になる。`IO.map` の形は `400` になる。どれも要求が 128 KiB を超え、1 MiB のスタックになる。`Net.read` のプログラムも 1 MiB になり、`changed 0` を出力する。
   - `tests/fixtures` と `benchmarks` の 15 個のプログラムにある 76 か所の `tzroutine` のうち、選ばれるスタックが変わるのは 2 か所（48 KiB から 128 KiB）だけである。48 KiB・128 KiB・1 MiB の数は、修正前が 49・4・23、修正後が 47・6・23 になる。GB07 の修正と合わせると 47・5・24 で、`tests/fixtures/net_tzroutine` の 1 か所が 128 KiB から 1 MiB に変わる。どちらの場合も、`-O3` の実際の経路（`clang -fstack-usage`）が見積もりを超える `tzroutine` はない。
   - GB07 の修正と合わせた版で、`suite_concurrency` の `tzroutine::`・`preemption::`・`concurrency_pruning` の 35 個、`tests/tzroutine.mjs`、`tests/fast_backend.mjs`、`tests/stack_overflow.mjs` が通る。`tzroutine_stack::` の単体テストは、表の最後の行を入れる前の版で通った（テストの IR に `alwaysinline` の関数はない）。
   - `digest` に `@inline(never)` を付けた `Main.tz` の要求は 106,608 バイトで、128 KiB のスタックのままになる。

3. 回帰テストを足します。
   - `src/llvm_tzroutine_stack.rs` の単体テスト: 60,000 バイトの `alloca` を持つ `@tz.fn.Main.leaf` を、`@tz.fn.Main.a` と、`a` を呼ぶ `@tz.fn.Main.b` の両方が呼ぶ IR で、`b` を呼ぶ `tzroutine` が `@tsuzuri_tz_go`（1 MiB）のまま残る。`leaf` を `noinline` にすると `@tsuzuri_tz_spawn_sized` になる。`leaf` を 1 つの関数から 2 回呼ぶ形と、`alwaysinline` の関数を 3 回呼ぶ形も入れ、要求に入るその関数の frame が 3 回分で、4 回分にならないことを確かめる。
   - `tests/tzroutine.mjs`: `Main.tz`、`inner`・`outer` のプログラム、`IO.map` の形を `-O0` と `-O3` で実行し、`758`・`399`・`400` を確かめる。

4. `docs/architecture/05-llvm-wasm-and-abi.md` の PM13 の節に、見積もりは LLVM の最適化の前に作るので、展開されうる呼び出し先の frame を呼び出し元に足すことを書き、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は変えません。

## 受け入れ条件

- [x] `TSUZURI_TZROUTINE_STACK_KIB` を付けずに `Main.tz` を `-O0`・`-O1`・`-O2`・`-O3`・`-O0 --backend fast` で実行すると、どれも `758` を出力して終了コード 0 で終わる。
- [x] `inner`・`outer` のプログラムが、`-O0` と `-O3` で `399` を出力して終了コード 0 で終わる。
- [x] 「現状」の `IO.map` の形が、`-O0` と `-O3` で `400` を出力して終了コード 0 で終わる。
- [x] GB08 の `Main.tz` が、既定の設定で 5 回とも `changed 0` を出力する。
- [x] `digest` に `@inline(never)` を付けた `Main.tz` では、`tsuzuri build -O0 --emit llvm` の出力に `@tsuzuri_tz_spawn_sized` の呼び出しが残る（展開されない関数の分は足さない）。
- [x] 小さいスタックが選ばれるプログラムが減らない: `tests/tzroutine.rs` の `sizes_bounded_tzroutines_and_falls_back_for_recursion_indirect_and_extern` が、GB07 の修正を当てる前も後も、期待する値を変えずに通る。
- [x] `cargo test --locked --lib tzroutine_stack::`、`cargo nextest run --locked --test suite_concurrency tzroutine::`、`node tests/tzroutine.mjs target/debug/tsuzuri` が通る。

## 対象外

- 配列やタプルの値の退避を小さく数える誤り。同じファイルの別の原因なので、GB07 で直す。1 つずつマージする。
- C のランタイムを IR として結合する出力（`--emit bitcode` と、macOS の `-g --emit object`）で、ランタイムの関数が展開される場合。`Net.read` の 64 KiB のバッファが呼び出し元の frame に残る可能性がある【推定】。確かめていない。

## 実装と検証（2026-12-26）

- 実装:
  - `src/llvm_tzroutine_stack.rs`: `FunctionSummary` に `noinline`・`alwaysinline`・`call_counts`（`BTreeMap<&str, usize>`）、`StackSolver` に `edge_counts`・`effective_memo`・`inline_memo`、`IoBounds` に `inline_bytes` を追加。`effective_frame_of`（`E(f)`）、`inline_of`（`I(g)`）、`callee_inline_contribution`（`alwaysinline` 呼び出し先から `E(h)` を差し引く）、および `stack_of` の上位 2 つのインライン増分（`best1` / `best2`）を用いた兄弟増分加算（`leaf_helper_max`・`extra_leaf_bytes`・`io_runs` を含む）を実装。
  - 単体テスト `accounts_for_llvm_inlining_and_avoids_double_counting_alwaysinline` を追加（60,000 バイト `alloca` の入れ子呼出しが `@tsuzuri_tz_go`、`noinline` なら `@tsuzuri_tz_spawn_sized`、同一関数 2 回呼出しが `@tsuzuri_tz_go`、10,000 バイト `alwaysinline` 関数 3 回呼出しが 3 回分で 4 回分にならないこと）。
  - `tests/tzroutine.mjs`: `Main.tz`（`-O0`・`-O1`・`-O2`・`-O3`・`-O0 --backend fast` → `758`）、`inner`/`outer`（`-O0`・`-O3` → `399`）、`IO.map`（`-O0`・`-O3` → `400`）、`@inline(never) digest`（`-O0 --emit llvm` に `@tsuzuri_tz_spawn_sized` が残る）を追加。
  - `docs/architecture/05-llvm-wasm-and-abi.md`: PM13 の節にインライン展開増分 `I(g)` と `alwaysinline` の二重計上防止を追記（`docs/architecture.md` の再生成はバッチ統合時に実施）。
- 検証（macOS arm64）:
  - 修正前再現: `Main.tz` の `-O3` 実行が `trap: stack overflow`（終了コード 1）。
  - `cargo fmt --all -- --check`・`cargo clippy --locked --workspace --lib --bins -- -D warnings`: 通過。
  - `cargo test --locked --lib tzroutine_stack::`: 7/7 通過。
  - `cargo nextest run --locked --test suite_concurrency tzroutine::`: 通過（`sizes_bounded_tzroutines_and_falls_back_for_recursion_indirect_and_extern` を変更なしで維持）。
  - GB08 の `Main.tz`（`-O3` 既定）: 5/5 回 `changed 0`。
  - `node scripts/slot.mjs -- node tests/tzroutine.mjs target/debug/tsuzuri`: `tzroutine: 274 runs passed`。
- `tsuzuri-docs`: 更新不要（文書どおりの保守的見積もりへの修正）。
