# GB07: `ubyte` や `bool` の配列を値として渡す `tzroutine` が、スタックの見積もりが小さすぎるためにスタックオーバーフローで終わる

| 項目 | 内容 |
| --- | --- |
| ID | GB07 |
| 分類 | 不具合（`tzroutine` のスタックの上限の計算。集約の値の退避を実際より小さく数える） |
| 優先度 | P1（再帰も `extern` もない正しいプログラムが異常終了する。`-O0` と `tsuzuri test` の既定では 640 バイトの `[ubyte; 640]` で、既定の `-O3` では `[[bool; 48]; 48]` を入れ替える関数の入れ子で起きる。溢れはガードページで止まる） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 関連 | PM13・A45・TZ02 |
| 親 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（言語の意味も文書の約束も変えない。見積もりを、文書のとおり実際より小さくならない値に直す） |
| 影響 | `tzroutine { ... }` を起動する native のプログラム。`tzroutine` から届く関数が、4 バイトより小さい要素（`bool`・`ubyte`・`byte`・`i16` など）の配列を値として読む、返す、チャンネルで送る、`match` や `if` の結果にするとき。AArch64 で確かめた。x86-64 では、`-O0` の `phi` だけで見積もりが小さい（Linux 向けにコンパイルして frame を測っただけで、実行はしていない）。WebAssembly は見積もりを使わない |
| 主な影響ファイル | `src/llvm_tzroutine_stack.rs`（`TypeTable`、`ssa_result_spill_bytes`、`parse_parameter_bytes`、呼び出しの引数領域）, `tests/tzroutine.rs`, `tests/tzroutine.mjs`, `docs/architecture/05-llvm-wasm-and-abi.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def last :: i64 -> ubyte = \kind ->
    let page: [ubyte; 640] =
        match kind with
        | 0 -> FixedArray.init (\_ -> 10uy)
        | 1 -> FixedArray.init (\_ -> 11uy)
        | 2 -> FixedArray.init (\_ -> 12uy)
        | 3 -> FixedArray.init (\_ -> 13uy)
        | 4 -> FixedArray.init (\_ -> 14uy)
        | 5 -> FixedArray.init (\_ -> 15uy)
        | 6 -> FixedArray.init (\_ -> 16uy)
        | _ -> FixedArray.init (\_ -> 17uy)
    page[639]

def main :: unit -> i32 = \() ->
    let done: Channel<ubyte> = Channel.make 1
    let out = Channel.share (ref done)
    tzroutine { Channel.send (ref out) (last 2) }
    do! IO.puts (Maybe.or 0uy (Channel.recv (ref done)))
    0
```

- 実際の結果: Clang の `-O0` だけが失敗します。

```text
$ tsuzuri build Main.tz -O0 -o main && ./main
trap: stack overflow
```

| 経路 | 結果 |
| --- | --- |
| `-O0`（3 回） | `trap: stack overflow`、終了コード 134（3 回とも） |
| `-O0`、`TSUZURI_TZROUTINE_STACK_KIB=1024` で実行（すべての `tzroutine` のスタックが 1 MiB になる） | `12` |
| `-O3`（既定） | `12` |
| `-O0 --backend fast` | `12` |

- 期待する結果と根拠: すべての経路で `12` です。
  - `docs/architecture/05-llvm-wasm-and-abi.md` の「`tzroutine` の静的コールグラフスタック上限解析とサイズクラス別スタックプール（PM13）」: 「**100% 保守的な静的コールグラフ解析**: （中略）各 `define` のプロローグ・仮引数退避枠・`entry:` ブロックの静的 `alloca`・全 SSA 値定義の保守的スピル上限・最大呼び出し実引数領域を合算し」。見積もりは、実際に使うスタックより小さくならないはずです。
  - `docs/language/04-computation-and-concurrency.md` の「tzroutine」: 「各 tzroutine のスタックの予約は `TSUZURI_TZROUTINE_STACK_KIB`（64〜1048576、既定 1024）で」。このプログラムが使うスタックは約 50 KiB です。

- 原因（行番号は HEAD `53d32133` のもの）:

`src/llvm_tzroutine_stack.rs` の `with_sized_spawns` は、Clang を呼ぶ前の LLVM IR から各関数の frame を見積もり、最も深い経路の合計に 32 KiB を足した値を `tsuzuri_tz_spawn_sized` に渡します。ランタイムの `tzr_select_class`（`src/runtime/tzroutine.c` の 957 行）は、値が 48 KiB 以下なら 48 KiB、128 KiB 以下なら 128 KiB、それ以外は 1 MiB のスタックを選びます。

`ssa_result_spill_bytes`（692 行）は、集約（配列・タプル・レコード）の SSA 値を、型の大きさで 1 回だけ数えます（呼び出しの結果は 697 行、`load` は 724 行、`phi` は 738 行、`select` は 752 行、`insertvalue` は 756 行）。Clang が作るコードは、次の 3 点でそれより多く使います。

1. LLVM は、集約の葉（スカラーの要素）の 1 つずつに仮想レジスタを割り当てます。AArch64 の汎用レジスタの最小の幅は 4 バイトなので、`i1`・`i8`・`i16` の葉も 4 バイトの枠に退避します。`[640 x i8]` の値 1 つは、640 バイトではなく 2,560 バイトです。
2. `-O0` では、`phi` の合流元ごとに写しが残ります。1 バイトの葉では、合流元の `load` の結果も別に残ります。
3. 値渡しの集約の引数は葉ごとに引数の枠を使いますが、呼び出しの領域（1044〜1047 行）は引数 1 つを 24 バイトと数えます。仮引数（`parse_parameter_bytes` の 612 行）も、型の大きさで 1 回だけ数えます。

`e` 個のブロックで `[512 x i8]` を `load` し、1 つの `phi` に合流させる関数の frame を `clang -O0 -fstack-usage` で測ると、次のとおりです。葉の枠は 1 つの値につき 2,048 バイトで、`load` が `e` 個、`phi` が `e + 1` 個の写しを持つと考えた値が、1 バイトの葉での下限になります。

| `e` | 今の数え方（`load` と `phi`） | 葉の枠 × (2`e` + 1) | arm64 macOS | aarch64 Linux | x86-64 Linux |
| --- | --- | --- | --- | --- | --- |
| 1 | 1,024 | 6,144 | 7,968 | 7,952 | 1,440 |
| 2 | 1,536 | 10,240 | 11,840 | 11,808 | 1,936 |
| 5 | 3,072 | 22,528 | 23,488 | 23,408 | 3,440 |
| 8 | 4,608 | 34,816 | 35,136 | 34,992 | 4,936 |

2 バイト以上の葉では、写しは約 `e` + 2 個です。`e` = 8 の arm64 macOS の frame は、`[512 x i16]`（葉の枠 2,048 バイト）で 19,600 バイト、`[512 x i64]`（4,096 バイト）で 39,072 バイトでした。今の数え方は、`[512 x i16]` で 9,216 バイト、`[512 x i64]` で 36,864 バイトです。

`last` の `match` は、`-O0` の IR で 8 個の `load [640 x i8]` と、8 個のブロックからの `phi [640 x i8]` になります。frame は 50,032 バイトですが、`tzroutine` 全体の要求は 46,520 バイト（32 KiB の余裕を含む）なので、48 KiB（49,152 バイト）のスタックが選ばれ、`last` だけで溢れます。

- 同じ原因のほかの形:

**チャンネルで配列を渡す。** `-O0` で `trap: stack overflow`、終了コード 134 になります。1 MiB のスタックと `--backend fast` では `255` です。

```text
def main :: unit -> i32 = \() ->
    let blocks: Channel<[ubyte; 8192]> = Channel.make 1
    let done: Channel<ubyte> = Channel.make 1
    let input = Channel.share (ref blocks)
    let out = Channel.share (ref done)
    tzroutine {
        match Channel.recv (ref input) with
        | Some block -> Channel.send (ref out) block[8191]
        | None -> ()
    }
    Channel.send (ref blocks) (FixedArray.init (\i -> (i % 256) as ubyte))
    do! IO.puts (Maybe.or 0uy (Channel.recv (ref done)))
    0
```

要求は 119,440 バイト（128 KiB のスタック）で、frame の合計は 286,720 バイトです。4,096 バイトを超える集約は、`src/llvm_return_slot.rs` の `rewrite_large_aggregates`（105 行）が `memcpy` に変えますが、チャンネルの組み込み関数（`tz.builtin.Channel.recv.*` など）の中には SSA 値のまま残ります。このような値では、葉の枠のほかに、4,095 バイトより遠い葉のアドレスを持つレジスタの退避も加わります（受信の関数で、葉 1 つあたり約 17 バイト）。

**既定の `-O3` で、`bool` の盤面を入れ替える。** 次の `phase6` のほかに、`let below = 0` を `let below = phase6 rounds` に変えた `phase5` から、同じように次の番号を呼ぶ `phase1` までを書き、`tzroutine { Channel.send (ref out) (phase1 3) }` から呼びます。既定の `tsuzuri build` の実行ファイルが、3 回とも `trap: stack overflow`、終了コード 134 で終わります。1 MiB のスタックでは `13824` です。

```text
def blank :: unit -> [[bool; 48]; 48] = \() -> FixedArray.init (\_ -> FixedArray.init (\_ -> false))

def step :: ref [[bool; 48]; 48] -> ref mut [[bool; 48]; 48] -> unit = \source target ->
    for y in 0 ..< 48 do
        for x in 0 ..< 48 do
            target[y][x] = !source[y][x]

def alive :: ref [[bool; 48]; 48] -> i64 = \board ->
    let mut count = 0
    for y in 0 ..< 48 do
        for x in 0 ..< 48 do
            if board[y][x] then count = count + 1
    count

def phase6 :: i64 -> i64 = \rounds ->
    let mut now = blank ()
    let mut next = blank ()
    for _ in 0 ..< rounds do
        step (ref now) (ref mut next)
        let old = now
        now = next
        next = old
    let below = 0
    alive (ref now) + below
```

要求は 126,016 バイト（128 KiB = 131,072 バイトのスタック）で、`-O3` の frame は `phase` 1 つが 22,624 バイト、6 つで 135,744 バイトです。1 の理由だけで起きるので、`-O0` だけを直す修正では残ります。

**`tsuzuri test`。** 既定が `-O0` なので、`last 2` を `tzroutine` で計算する関数を `test` から呼ぶと、フラグなしで失敗します。

```text
not ok 1 - Main last byte
  failure: terminated by signal 10; the stack was probably exhausted by deep recursion
```

`tsuzuri test` は、`tzroutine` の中に整数の `+`・`-`・`*` があると失敗しません。オーバーフローの報告が、上限を持たない C の `write` を呼ぶので、1 MiB のスタックが選ばれるためです。

- 見つけ方: 見積もりの計算を Lean 4 に写し、要素の型と個数を変えて、実際の frame（`clang -fstack-usage`）と比べました。呼び出しグラフの最長経路の計算には、列挙した 12,879,384 個のグラフで誤りはなく、誤りは値 1 つの数え方だけにありました。反例の核と、直した数え方が下限より小さくならないことの証明は、[GB07-appendix-model.md](GB07-appendix-model.md) にあります。

## 進め方

1. `src/llvm_tzroutine_stack.rs` で、集約（型が `[`・`{`・`<{`・`%` で始まるもの）の数え方を次のように変えます。`TypeTable` に、型の葉を数える関数を足します。葉 1 つの枠は `max(4, 大きさ)` バイトを 4 の倍数に切り上げた値、集約の「葉の枠」はその合計です。スカラーとベクターの数え方は変えません。

   | IR の値 | 直した後に数えるバイト数 |
   | --- | --- |
   | `load`・`insertvalue`・`select`・`freeze` の結果、仮引数 | 今の値と、2 × 葉の枠の、大きいほう |
   | 呼び出しの結果 | 今の値 + 2 × 葉の枠（メモリーで返り、レジスタに読まれる） |
   | `phi`（合流元が `e` 個） | 今の値と、(`e` + 2) × 葉の枠の、大きいほう |
   | 呼び出しの実引数 | 今の 1 つ 24 バイトに、葉ごとに 8 の倍数へ切り上げた大きさの合計を足す |
   | 4,096 バイトを超える集約の結果と実引数 | その関数を上限なし（`has_unbounded_op`）にする。`tzroutine` は `@tsuzuri_tz_go`（1 MiB）で起動される |

   最後の行の境界は `rewrite_large_aggregates` と同じ 4,096 バイトです。これより大きい集約は、ソースの関数では `memcpy` になっているので、上限なしになるのは、チャンネルの組み込み関数のように SSA 値で残る場所だけです。

   ターゲットや最適化レベルでは分けません。見積もりは Clang の前に 1 回だけ作られるので、x86-64 と `-O3` では実際より大きく数えます。`load` と `phi` を別々に数えるので、arm64 の `-O0` でも、2 バイト以上の葉の `phi` は約 2.7 倍に数えます（`e` = 8 の `[512 x i64]` で 106,496 バイト）。

   LLVM が報告する実際の frame（`-fstack-usage`）を使う案は採りません。コンパイルした後にしか分からないので、要求の値を埋め込むために Clang をもう 1 回実行することになります。

2. 修正の効果と影響は、複製したソースで次のように確かめました。
   - `bool`・`ubyte`・`i16`・`i32`・`i64`・`i128`・`f32`・`f64` の配列 9 種類の、16 種類の操作（受信・送信・`match`・入れ替えなど）と、上のプログラムを arm64 の `-O0` でコンパイルした。見積もりより frame が大きい関数は 3,709 個のうち 194 個、見積もりを超える `tzroutine` の経路は 152 本のうち 34 本、選ばれたスタックに入らない経路は 6 本あった。修正後はどれも 0 になる。
   - `tests/fixtures` と `benchmarks` の 15 個のプログラムの `tzroutine`（起動される関数で数えて 74 個）は、選ばれるスタックが 1 つも変わらない（48 KiB が 47、128 KiB が 4、1 MiB が 23）。
   - `last` は 128 KiB（要求 107,400 バイト）、`[ubyte; 8192]` のチャンネルと `phase1` は 1 MiB になる。直したコンパイラで 3 回ずつ実行すると、`last` は `-O0` で `12`、チャンネルは `-O0` で `255`、`phase1` は `-O3` で `13824` を出力した。`tsuzuri test` も `ok` になる。
   - GB09 の修正と合わせた版で、`tzroutine_stack::` の単体テスト、`suite_concurrency` の `tzroutine::`、`tests/tzroutine.mjs`、`tests/fast_backend.mjs` が通る。

3. 回帰テストを足します。
   - `src/llvm_tzroutine_stack.rs` の単体テスト: 8 個のブロックで `load [640 x i8]` して `phi` に合流させる関数を `tzroutine` から呼ぶ IR で、要求が 43,520 + 32,768 バイト以上になる。`[8192 x i8]` の `load` を含む関数を呼ぶ `tzroutine` は `@tsuzuri_tz_go` のまま残る。
   - `tests/tzroutine.mjs`: `Main.tz` を `-O0` と `-O3` で、`[ubyte; 8192]` のチャンネルを `-O0` で、`phase1` のプログラムを `-O3` で実行して値を確かめる。`phase1` のプログラムの `-O3` のビルドは CPU 時間で 17 秒かかるので、1 回だけにする。`[ubyte; 8192]` のチャンネルは、`-O3` のビルドが 100 秒で終わらなかったので、`-O0` だけにする。
   - `tests/tzroutine.mjs`: LLVM が変わっても数え方の誤りに気付けるように、`last` の `match` を `bool`・`ubyte`・`i16`・`i64` の要素で作り、`--emit llvm -O0` の出力を同じ Clang で `-O0 -fstack-usage` を付けてコンパイルし、`tz.tzroutine.start.*` から `last` までの frame の合計が「要求 − 32,768」以下であることを確かめる。

4. `docs/architecture/05-llvm-wasm-and-abi.md` の PM13 の節の「全 SSA 値定義の保守的スピル上限」に、葉の枠と `phi` の数え方、4,096 バイトを超える集約の扱いを書き、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は変えません。

## 受け入れ条件

- [x] `TSUZURI_TZROUTINE_STACK_KIB` を付けずに `Main.tz` を `-O0`・`-O3`・`-O0 --backend fast` で実行すると、どれも `12` を出力して終了コード 0 で終わる。
- [x] `[ubyte; 8192]` をチャンネルで渡すプログラムが、`-O0` で `255` を出力して終了コード 0 で終わる。
- [x] `phase1`〜`phase6` のプログラムを既定の `tsuzuri build`（`-O3`）でビルドした実行ファイルが、`13824` を出力して終了コード 0 で終わる。
- [x] `last 2` を `tzroutine` で計算する関数を呼ぶ `test` が、フラグなしの `tsuzuri test` で `ok` になる。
- [x] 「進め方」3 の `-fstack-usage` の比較が、`bool`・`ubyte`・`i16`・`i64` の要素で通る（HEAD `53d32133` では、`ubyte` で合計が「要求 − 32,768」= 13,752 バイトを超える）。
- [x] 小さいスタックが選ばれるプログラムが減らない: `tests/tzroutine.rs` の `sizes_bounded_tzroutines_and_falls_back_for_recursion_indirect_and_extern` が、GB09 の修正を当てる前も後も、期待する値を変えずに通る。
- [x] `cargo test --locked --lib tzroutine_stack::`、`cargo nextest run --locked --test suite_concurrency tzroutine::`、`node tests/tzroutine.mjs target/debug/tsuzuri` が通る。

## 対象外

- LLVM が見積もりの後で関数をインライン展開し、呼び出し元の frame が大きくなる誤り。同じファイルの別の原因なので、GB09 で直す。`ssa_result_spill_bytes` と `StackSolver` の両方を触るので、1 つずつマージする。両方を当てると、`Net.read_into` の `tzroutine` の要求は 48,424 バイトで、48 KiB の上限まで 728 バイトしか残らない。どちらの数え方も、この余りを超えて大きくしない。
- `--backend fast` の frame が見積もりより大きくなる誤り（GC25）。
- 見積もりが小さいときに、ガードを飛び越えてほかの `tzroutine` のスタックを壊す誤り（GB08）。

## 実装と検証（2026-12-25）

- 実装:
  - `src/llvm_tzroutine_stack.rs`: `LARGE_AGGREGATE_BYTES = 4096`、`TypeTable::leaf_bytes`（`leaf_memo` 付きでスカラー／ベクター葉ごとに `slot = align_up(max(4, size), 4)`、`arg = align_up(size, 8)` を合計）、`is_aggregate_type`、`aggregate_spill_bytes` を追加。集約型について、`load`・`insertvalue`・`select`・`freeze`・仮引数は `max(base, 2 × 葉の枠)`、呼出し結果は `base + 2 × 葉の枠`、`phi`（合流元 `e` 個）は `max(base, (e + 2) × 葉の枠)`、呼出し実引数は既存 24 バイトに葉の引数バイト合計を加算し、4,096 バイト超の集約型の結果・実引数・仮引数は `Unbounded`（`@tsuzuri_tz_go` / 1 MiB）にフォールバックするよう修正。`freeze` と `fneg` を分離。
  - 単体テスト `aggregate_phi_and_large_aggregates_are_sized_conservatively` を追加（8 ブロックの `load [640 x i8]` + `phi` で `>= 43,520 + 32,768` バイト、`[8192 x i8]` の `load` で `@tsuzuri_tz_go`）。
  - `tests/tzroutine.mjs`: `Main.tz`（`[ubyte; 640]`、`-O0`・`-O3`・`-O0 --backend fast`）、`[ubyte; 8192]` のチャンネル（`-O0`）、`phase1`〜`phase6`（`[[bool; 48]; 48]`、`-O3`）、フラグなしの `tsuzuri test`、および POSIX 向け Clang `-O0 -fstack-usage` 検査（`bool`・`ubyte`・`i16` は 640 要素、`i64` は 384 要素で 4,096 バイト以内に収めて有界経路を直接検証）を追加。
  - `docs/architecture/05-llvm-wasm-and-abi.md`: PM13 の保守的スピル上限記述を更新（`docs/architecture.md` の再生成はバッチ統合時に実施）。
- 検証（macOS arm64）:
  - 修正前再現: `Main.tz` の `-O0` IR は要求 `47,400` バイト（実フレーム `50,032 + 16 = 50,048` バイト超過）、`[ubyte; 8192]` のチャンネルは `-O0` で `trap: stack overflow`（終了コード 134）。
  - 修正後: `Main.tz` の `-O0` IR は要求 `108,280` バイト（`50,048 <= 75,512`）。
  - `cargo fmt --all -- --check`・`cargo clippy --locked --workspace --lib --bins -- -D warnings`: 通過。
  - `cargo test --locked --lib tzroutine_stack::`: 6/6 通過。
  - `cargo nextest run --locked --test suite_concurrency tzroutine::`: 通過（`sizes_bounded_tzroutines_and_falls_back_for_recursion_indirect_and_extern` を変更なしで維持）。
  - `node scripts/slot.mjs -- node tests/tzroutine.mjs target/debug/tsuzuri`: `tzroutine: 264 runs passed`。
- `tsuzuri-docs`: 更新不要（文書どおりの保守的見積もりへの修正）。
