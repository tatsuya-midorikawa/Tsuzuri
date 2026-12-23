# GB21: レコードのフィールドや配列に入れた関数を通る再帰がプリエンプトされず、`--backend fast` と `tsuzuri test` でほかの `tzroutine` が計算の終わりまで待たされる

| 項目 | 内容 |
| --- | --- |
| ID | GB21 |
| 分類 | 不具合（`tzroutine` のプリエンプション。再帰の検査の入れ漏れ） |
| 優先度 | P2（計算の結果は正しい。`--backend fast`・`tsuzuri test`・`tsuzuri bench` では、20 ms のスリープが計算の終わりまで数秒延びる。計算の側がほかの `tzroutine` の合図を待つプログラムは、P が 1 つのとき終わらない。既定の実行ファイルは、信号によるプリエンプションがあるので 0.2〜0.3 秒の遅れで済む） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | TZ10・PR36・PR53 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様が約束する検査を足す。値・評価順序・所有権は変わらない） |
| 影響 | `tzroutine` を起動する native のプログラムのうち、信号によるプリエンプションがないもの。`--backend fast`、`tsuzuri test`・`bench` で確かめた。Windows と、`--emit object`・`shared`・`bitcode` も、仕様では検査だけなので同じになる【推定】 |
| 主な影響ファイル | `src/llvm_preempt.rs`（`opaque_functions`）, `src/llvm_concurrency.rs`（`GraphBuilder`、`ConcurrencyPlan`）, `src/llvm.rs`, `tests/preemption.rs`, `tests/fast_backend.mjs`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）: P の数の 2 倍の `tzroutine` がフィボナッチ数を計算する間に、20 ms のスリープが実際にかかった時間を測ります。`fib` は自分の名前で再帰し、`split` は、レコードのフィールドに入れた自分を呼びます。

```text
record Rules { split: (ref Rules -> i64 -> i64) }

// 再帰の呼び出しは、レコードのフィールドの関数値を通る
def split :: ref Rules -> i64 -> i64 = \rules n ->
    if n < 2 then n else rules.split rules (n - 1) + rules.split rules (n - 2)

def rec fib :: i64 -> i64 = \n ->
    if n < 2 then n else fib (n - 1) + fib (n - 2)

def now :: unit -> i64 = \() ->
    let! reading = Time.mono ()
    Result.get reading / 1000000

// 20 ms のスリープが、計算する tzroutine と並んで実際にかかった時間（ミリ秒）
def nap :: bool -> i64 = \by_name ->
    let workers = 2 * Routine.max_procs ()
    let sums: Channel<i64> = Channel.make 256
    let naps: Channel<i64> = Channel.make 1
    let slept = Channel.share (ref naps)
    tzroutine {
        let start = now ()
        Time.sleep (20 * Time.millisecond())
        Channel.send (ref slept) (now () - start)
    }
    for _ in 0 ..< workers do
        let sum = Channel.share (ref sums)
        tzroutine { Channel.send (ref sum) (if by_name then fib 35 else split (ref (Rules { split: split })) 35) }
    for _ in 0 ..< workers do
        let _ = Channel.recv (ref sums)
    Maybe.or (-1) (Channel.recv (ref naps))

def main :: unit -> i32 = \() ->
    do! IO.puts $"by name: {nap true} ms"
    do! IO.puts $"by record: {nap false} ms"
    0
```

- 実際の結果（ミリ秒。ほかの処理が動いているマシンで測ったので、比べられるのは同じ行の 2 つの値だけです）:

| 経路 | `by name` | `by record` |
| --- | --- | --- |
| `--backend fast`（3 回） | 49・41・38 | 7,199・7,385・8,506 |
| `--backend fast`、`TSUZURI_MAXPROCS=1`（2 回） | 48・43 | 6,583・5,944 |
| `-O3`（既定。3 回） | 41・42・51 | 241・174・252 |

`nap true < 500` と `nap false < 500` を `assert` する 2 つの `test` は、フラグなしの `tsuzuri test` で、前者が `ok`、後者が `not ok` になります。

- 期待する結果と根拠: `by record` も `by name` と同じ程度の時間です。`docs/language/04-computation-and-concurrency.md` の「tzroutine」の「プリエンプション（TZ10）」: 「sysmon は、同じ tzroutine を 10 ms 以上走らせている P にプリエンプションを要求し」「検査（Phase 1、ネイティブのすべてのターゲット）: （中略）再帰する関数の再帰の呼び出しの前と、重い呼び出し（中略）を含むループの後ろへの分岐で求めを読みます」。検査を入れない場所として書かれているのは、ループだけです。

- 原因（行番号は HEAD `53d32133` のもの）: `tsuzuri build Main.tz -O0 --emit llvm` の IR では、`@tz.fn.Main.fib` に `call void @tz.preempt.poll()` が 1 つあり、`@tz.fn.Main.split` には 1 つもありません。`src/llvm_preempt.rs` は、再帰を次の 2 つの方法で見つけます。

  1. IR の直接の呼び出しの循環。`callee`（244 行）は、ポインターを通る呼び出しを `Callee::Light` とし、どの関数にも結びつけません。
  2. IR に見えない循環を探す `opaque_functions`（117〜166 行）。関数の本体が名前を書いた関数とラムダだけを辺にします。`split` の本体が読むのは `rules.split` で、名前はどこにもないので、循環になりません。

  さらに、2 で見つけた関数でも、同じ関数が 1 の循環にもあれば、入口の検査を入れません（628〜629 行の `opaque && !cycles`）。このとき検査があるのは直接の呼び出しの前だけなので、関数値を通る循環には検査がありません。PR53 は `dyn` のディスパッチの関数だけを、この条件から外しました（`always_entry`）。

- 同じ原因のほかの形（`--backend fast`、`TSUZURI_MAXPROCS=1`、4 つの `tzroutine` で計算したときの、20 ms のスリープの時間）:

| 形 | 時間 |
| --- | --- |
| 関数値を配列に入れる: `record Table { steps: [(ref Table -> i64 -> i64)] }` の `table.steps[0] table (n - 1)` | 6,826・3,418 |
| 自分の名前でも再帰する（下の `both`。`n > 1000` の経路は通らない） | 2,557・1,815 |
| 対照: `both` から `n > 1000` の経路を消したもの（入口に検査が入る） | 88・99 |

```text
def rec both :: i64 -> i64 = \n ->
    let steps: [(i64 -> i64)] = [both]
    if n < 2 then n
    else
        if n > 1000 then both (n - 1000) + 1
        else steps[0] (n - 1) + steps[0] (n - 2)
```

- 合図を待つ形: 20 ms 後に別の `tzroutine` が 1 にする `Atomic` を、`split` と同じ形の再帰（深さ 60）が呼び出しのたびに読み、1 になったら終わるプログラムは、`--backend fast`、`TSUZURI_MAXPROCS=1` で、2 回とも 12 秒で終わらなかった。「進め方」1 の修正を当てると、1 秒以内に終わる。
- 見つけ方: 検査を置く規則を Lean 4 に写し、直接の呼び出しのグラフと、関数値も含むグラフの組を列挙して、検査を 1 つも通らない循環を探しました。関数 3 個の 19,683 組のうち 4,542 組で見つかり、最小の形は `both` です。ループの検査には、5,029,057 組の列挙で漏れはありませんでした（支配関係で後ろへの分岐が決まる制御フローグラフだけ。コンパイラが作った 7,511 個の関数は、すべてこれに当たります）。原因の説明にモデルは要らないので、付録はありません。

## 進め方

1. 検査の規則を「呼び出しの循環は、どれも検査を 1 つ以上通る」にします。
   - **グラフ**: IR の直接の呼び出しのグラフ（`classify` が使うもの）に、関数値を通る呼び出しの辺を足します。PR36 の `GraphBuilder`（`src/llvm_concurrency.rs` の 539 行）が、値として使われる関数を型ごとに集めた表（`escaped_by_key`）と、関数ごとの間接呼び出しの型（`indirect_calls`）を持っているので、同じ型の関数すべてを呼び出し先とみなします。この辺を `analyze` の結果の `ConcurrencyPlan` に入れて渡します。関数値として使われる組み込み関数の仮想のノードは、`GraphBuilder` の辺をそのまま使います。
   - **入口の検査**: 上のグラフから「両端が直接の呼び出しの同じ循環にある、直接の呼び出しの辺」を除きます。この辺の前には、今も検査が入ります。残ったグラフの循環にある関数は、`always_entry` の関数と同じに扱い、入口に検査を入れます。`both` は残ったグラフで自分への循環を持つので、入口の検査が入ります。
   - `dyn` のディスパッチの扱いと、名前だけで再帰する関数（`fib`）の検査の位置は変えません。

   除いた辺を通る循環には呼び出しの前の検査があり、通らない循環には入口の検査があるので、漏れる循環はありません。

   直接の呼び出しの辺に、`GraphBuilder` の `direct_edges` は使いません。`direct_edges` は、関数が持つ型の `Drop` の関数も呼び出し先に含めるので、`Channel.__release` と `Channel` の `Drop` のように、実際にはない循環ができます。2 の 15 個のプログラムで検査の数を比べると、`direct_edges` を使う案は 57 から 140 に、IR の辺を使う案は 57 から 62 に増えました。

   直した版の、20 ms のスリープの時間（`--backend fast`、`TSUZURI_MAXPROCS=1`、1 回ずつ）は、`by name` が 52 ms、`by record` が 52 ms、配列の形が 149 ms、`both` が 108 ms です。

2. 性能への影響を確かめます。`src/llvm_preempt.rs` の先頭のコメントによると、入口の検査は `fib` のような小さい関数で 9 % かかります。型で結ぶので、実際には再帰しない関数にも検査が入ることがあります。`tests/fixtures` と `benchmarks` の、`tzroutine` を起動する 15 個のプログラムでは、検査が増えた関数は 5 個でした。どれも、IO アクションを実行した結果をほかの関数値に渡すラムダです。`benchmarks` の実行時間への影響は測っていません。`benchmarks/run-tzroutine.mjs` の `fib`・`gcd`・`squares`・`map_fold`・`chain`・`sort` が、測定の誤差を超えて遅くならないことを確かめます。

3. 回帰テストを足します。
   - `tests/preemption.rs`（`preemption::` と `dyn_dispatch::` の今のテストは、直した版でも通る）: `split`・配列の形・`both` の `entry:` ブロックに `@tz.preempt.poll()` があり、`fib` では今と同じく再帰の呼び出しの前だけにある。
   - `tests/fast_backend.mjs`: 計算する側が、20 ms 後に別の `tzroutine` が 1 にする `Atomic` を読み、1 になったら再帰をやめるプログラムを、`--backend fast`、`TSUZURI_MAXPROCS=1` で実行し、10 秒以内に終わることを確かめる。時間の長さを比べるテストにはしない。

4. `docs/architecture/03-frontend-and-types.md` の「tzroutine のランタイム（TZ01）」の「プリエンプション（TZ10）」の段落に 1 の規則を書き、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

## 受け入れ条件

- [ ] `tsuzuri build Main.tz -O0 --emit llvm -o main.ll` の `@tz.fn.Main.split` の `entry:` ブロックに `call void @tz.preempt.poll()` がある。`table.steps[0]` を呼ぶ関数と `both` でも同じである。
- [ ] `@tz.fn.Main.fib` の IR が、修正の前後で変わらない。
- [ ] 実際にはない循環に検査を入れない: `Main.tz` の IR で、`Channel` を解放する関数（`@tz.fn.$builtin.Channel.__release.*` と `@tz.fn.Channel.$instance.*.drop.*`）に `@tz.preempt.poll` の呼び出しがない。
- [ ] `Main.tz` を `--backend fast` でビルドして実行すると、`by record` が `by name` の 10 倍以下になる（HEAD `53d32133` では 100 倍以上）。
- [ ] 「進め方」3 の、`Atomic` を待つ再帰が、`--backend fast`、`TSUZURI_MAXPROCS=1` で終わる。
- [ ] `tzroutine` を起動しないプログラムの IR が、修正の前後で 1 バイトも変わらない。
- [ ] `cargo nextest run --locked --test suite_concurrency preemption::`、`cargo nextest run --locked --test suite_types dyn_dispatch::`、`node tests/fast_backend.mjs target/debug/tsuzuri` が通る。

## 対象外

- 時間を C ライブラリで使うループがプリエンプトされない欠陥（GC21）。
- `--backend fast` と `tsuzuri test` に、信号によるプリエンプションを足すこと。仕様は、これらを「検査だけです」と書いている。
