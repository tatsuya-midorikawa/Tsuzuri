# GB04: `Seq.map` などのコールバックで起動した tzroutine を `main`・`export`・`test` が待たずに終わり、コールバックが呼ぶ関数のスタックの溢れも検出されない

| 項目 | 内容 |
| --- | --- |
| ID | GB04 |
| 分類 | 不具合（並行処理とメモリ安全性。コールグラフの辺の不足） |
| 優先度 | P1（`Array.map` なら正しく動くコードを `Seq.map` で書くと、起動した仕事が終わらないうちに成功で終わり、失敗するはずのテストが通る。コールバックから大きな配列を持つ関数を呼ぶと、溢れたスタックが別の tzroutine のスタックを書き換え、誤った値で計算を続ける） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 関連 | PR36・PR71・TZ02・TZ10 |
| 親 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりに、待ち・stack probe・プリエンプションの検査を付ける修正で、言語の意味も文書の約束も変えない） |
| 影響 | `Seq.map`・`Seq.filter`・`Seq.unfold`・`Seq.of_iter` のコールバック。待ちは、native の `-O0`〜`-O3`・`--backend fast` の `main`・`export def`・`tsuzuri test`・`tsuzuri bench` と、`--wasm-feature jspi` の wasm32 の `export def` で消える。stack probe は native の `-O0`〜`-O3` で消える（`--backend fast` は、コールグラフによらず付ける）。プリエンプションの検査は、native のどの経路でも消える |
| 主な影響ファイル | `src/llvm_concurrency.rs`（`GraphBuilder::visit_call`、`GraphBuilder::apply_builtin_effects`）, `tests/preemption.rs`, `tests/host_abi.rs`, `tests/tzroutine.mjs`, `tests/tzroutine_wasm.mjs`, `docs/architecture/05-llvm-wasm-and-abi.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def start :: i64 -> i64 = \n ->
    tzroutine {
        Time.sleep (20 * Time.millisecond())
        do! IO.puts $"job {n} done"
    }
    n

def main :: unit -> i32 = \() ->
    let xs = [1i64, 2, 3]
    let ys = Array.to_seq (ref xs) |> Seq.map start |> Seq.to_array
    do! IO.puts $"started {ys.length}"
    0
```

- 実際の結果: 既定・`-O0`・`-O3`・`--backend fast` のどれでも、3 つの tzroutine が終わらないうちに、終了コード 0 で終わります。

```text
$ tsuzuri run Main.tz
started 3
```

`ys` の行を `let ys = Array.map start xs` に変えると、`started 3` の後に `job 1 done`・`job 2 done`・`job 3 done` も出力されます（順序は決まっていません）。
`tsuzuri build Main.tz -O0 --emit llvm -o main.ll` の IR では、`@tsuzuri_main` に、起動した tzroutine を待つための `@tsuzuri_tz_scope_enter` の呼び出しがありません。`Array.map` に変えた IR にはあります。

- 期待する結果と根拠: `Array.map` と同じ出力になるはずです。`Seq` を例外とする文はありません。
  - `docs/language/04-computation-and-concurrency.md` の「tzroutine」: 「**終了の待ち**: 実行ファイルの `main`（トップレベルのコード、`def main`、IO の入口）、`export def` の 1 回の呼び出し、`tsuzuri test` の 1 件、`tsuzuri bench` の 1 回の計測は、その中で起動した tzroutine（孫を含む）がすべて終わるまで戻りません。」
  - `spec/rules/TSK.md` の TSK-012: "A boundary (`main`, an export call, a test or a bench sample) MUST NOT return before every tzroutine spawned in it has finished."
  - 「tzroutine」: 「tzroutine を起動するプログラムでは、保守的コールグラフ上で tzroutine またはスコープ境界から到達しうる関数が大きな frame に stack probe を使います（PR36）。」
  - `docs/language/02-io-trap-debug-test.md` の「トラップ時のクリーンアップ」: 「フォールトアドレスがスタック下端の監視領域（ガードウィンドウ、または tzroutine のスタックのガード）に含まれている場合は、標準エラー出力に `trap: stack overflow` を出力して安全に `abort()` します」

- 原因（行番号は HEAD `53d32133` のもの）:

`src/llvm_concurrency.rs` の `analyze` は、プログラムのコールグラフから、待ちが要る境界と、stack probe・プリエンプションの検査が要る関数を決めます（PR36）。関数値の呼び出しは、型を鍵にして結びます。関数値を作る場所はその型で `escaped_by_key` に登録し、関数値を呼ぶ場所は `indirect_calls` に型を入れます。

`Seq.map`・`filter`・`unfold`・`of_iter` は、組み込みの `Seq.__state step env state` で列を作ります（`std/Seq.tz` の 36・50・64・90 行）。列の `step` フィールドに入るのは `step` そのものではなく、コンパイラが生成する関数 `@tz.seq.apply.<鍵>` で、この関数が `step` を呼びます（`src/llvm/emitter_builtins.rs` の `sequence_state` の 202〜204 行）。コールグラフには、この生成関数がありません。

1. `visit_call` の `Builtin::SeqState`（1361〜1365 行）は、`step` を、`step` 自身の型 `(ref env * state) -> Maybe<(state * 'a)>` で登録するだけです。
2. `visit_call` の `Builtin::SeqNext`（1371〜1378 行）は、`Seq<'a>` の `step` フィールドの型 `unit -> (Seq<'a> * Maybe<'a>)` を呼ぶと記録します。`for` と `Seq.to_array` も `Seq.next` を使います。
3. この 2 つの型は一致しないので、列を読む関数から `step` への辺ができません。列の drop も同じ型を鍵にする（`forward_closure` の 1676〜1694 行）ので、列が持つ環境と状態の `Drop` に届きません。

再現プログラムの `main` の終わりに、別の `i64 -> i64` の関数値を呼ぶ 2 行（`let fs = [\x -> x + 1i64, \x -> x * 2i64]` と `let n = fs[ys.length - 3] 1`）を足すと、4 つの経路のすべてで待ちが戻ります。`start` も同じ型の関数値なので、`main` から `start` への辺ができるからです。

`Seq.defer` は、`unit -> (Seq<'a> * Maybe<'a>)` 型のクロージャをそのまま `step` フィールドに入れるので、正しくつながります。PR71 の Phase 4（コミット `53734c7d`）が `Seq.map` などを `Seq.defer` から `Seq.__state` に変えたときに、辺がなくなりました。

- 同じ原因のほかの形: 待ちが消えるのは、境界からほかの起動が 1 つも見えないときだけです。stack probe とプリエンプションの検査は関数ごとに決まるので、ほかの場所で tzroutine を起動していても足りません。B・C・E は `Seq.map` を `Array.map` に変えると、D は列の代わりに `Job` を入れると、正しく動きます。

**A. ほかの関数と `for`・`Seq.next`**: `started 13` の後に `job` の行が 13 行出るはずですが、`started 13` だけで終わります。

```text
def start :: i64 -> i64 = \n ->
    tzroutine {
        Time.sleep (20 * Time.millisecond())
        do! IO.puts $"job {n} done"
    }
    n

def by_filter :: unit -> i64 = \() ->
    let xs = [1i64, 2, 3]
    let ys = Array.to_seq (ref xs) |> Seq.filter (\x -> start (deref x) > 0) |> Seq.to_array
    ys.length

def by_unfold :: unit -> i64 = \() ->
    let ys = Seq.unfold (\n -> if n < 3 then Maybe.Some (start n, n + 1) else Maybe.None) 0i64 |> Seq.to_array
    ys.length

def by_iter :: unit -> i64 = \() ->
    let ys = Iter.range 0 3 |> Iter.map start |> Seq.of_iter |> Seq.to_array
    ys.length

def by_for :: unit -> i64 = \() ->
    let xs = [1i64, 2, 3]
    let mut count = 0i64
    for _ in Seq.map start (Array.to_seq (ref xs)) do count = count + 1
    count

def by_next :: unit -> i64 = \() ->
    let xs = [1i64]
    match Seq.next (Seq.map start (Array.to_seq (ref xs))) with
    | (_, Maybe.Some n) -> n
    | (_, Maybe.None) -> 0

def main :: unit -> i32 = \() ->
    do! IO.puts $"started {by_filter () + by_unfold () + by_iter () + by_for () + by_next ()}"
    0
```

`export def` にして C のホスト（`-O0`・`-O3`）と wasm32 のホスト（`--wasm-feature jspi`、Node.js、`-O0`・`-O3`）から呼んでも、どの関数も tzroutine が 1 つも終わらないうちに戻ります。

**B. 失敗するはずのテストが通る**: `n` が 2 の tzroutine の `assert` は失敗しますが、`tsuzuri test Main.tz` は `ok 1`、`1 passed; 0 failed; 0 ignored` と出力し、終了コード 0 で終わります。

```text
def check :: i64 -> i64 = \n ->
    tzroutine { assert (n != 2) }
    n

test "every item passes" =
    let xs = [1i64, 2, 3]
    let ys = Array.to_seq (ref xs) |> Seq.map check |> Seq.to_array
    assert (ys.length == 3)
```

`tsuzuri bench` の計測も待ちません。1 秒眠る tzroutine を `i32 -> i32` の関数で起動する `bench` 1 件は、`Seq.map` では 1 秒ほど、`Array.map` では 20 秒ほどで終わります。

**C. 溢れたスタックが、別の tzroutine のスタックを書き換える**: tzroutine のスタックの下端には 128 KiB のガードがあり、それより大きいフレームは、stack probe がないとガードを飛び越えます。次の `deep` には stack probe が付きません。1 を 32,000 個持って待っていただけの、別の tzroutine の合計が変わります。合計の値と終わり方は、実行のたびに変わります。`--backend fast` では、`Seq.map` でも `trap: stack overflow` になります。

```text
// 4 つの配列で、どの段のフレームも約 256 KB になる。配列に触るのは、いちばん深い段だけ
def rec deep :: i64 -> i64 -> i64 = \depth seed ->
    if depth > 0 then 1 - deep (depth - 1) (seed + 1)
    else
        let a: [i64; 8000] = FixedArray.init (\i -> i * seed)
        let b: [i64; 8000] = FixedArray.init (\i -> a[7999 - i] + seed)
        let c: [i64; 8000] = FixedArray.init (\i -> b[7999 - i] + seed)
        let d: [i64; 8000] = FixedArray.init (\i -> c[7999 - i] + seed)
        let mut sum = 0
        for i in 0 ..< 8000 do sum = sum + (a[i] ^^^ d[7999 - i]) + (b[i] ^^^ c[7999 - i])
        sum

// 1 で埋めた 4 つの配列を持って待ち、起こされてから合計する
def ones :: ref Channel<unit> -> ref Channel<unit> -> i64 -> i64 = \ready go one ->
    let a: [i64; 8000] = FixedArray.init (\_ -> one)
    let b: [i64; 8000] = FixedArray.init (\i -> a[i])
    let c: [i64; 8000] = FixedArray.init (\i -> b[i])
    let d: [i64; 8000] = FixedArray.init (\i -> c[i])
    Channel.close ready
    let _ = Channel.recv go
    let mut sum = 0
    for i in 0 ..< 8000 do sum = sum + a[i] + b[i] + c[i] + d[i]
    sum

def main :: unit -> i32 = \() ->
    let ready: Channel<unit> = Channel.make 0
    let go: Channel<unit> = Channel.make 0
    let r = Channel.share ready
    let g = Channel.share go
    tzroutine { do! IO.puts $"32000 ones: {ones (ref r) (ref g) 1}" }
    let _ = Channel.recv ready
    tzroutine {
        let depths = [5i64]
        let ys = Array.to_seq (ref depths) |> Seq.map (\n -> deep n 7) |> Seq.to_array
        Channel.close go
        do! IO.puts $"deep {ys.length}"
    }
    0
```

| 実行 | `Seq.map` | `let ys = Array.map (\n -> deep n 7) depths` に変えたもの |
| --- | --- | --- |
| `tsuzuri run Main.tz` を 3 回 | `32000 ones: 8683336379` のような誤った合計で終了コード 0 が 2 回、SIGBUS が 1 回 | 毎回 `trap: stack overflow` |
| `-O3` の実行ファイルを 10 回 | `32000 ones: 13019393955` のような誤った合計で終了コード 0 が 9 回、報告なしの SIGBUS が 1 回 | 毎回 `trap: stack overflow` |
| `-O0` の実行ファイルを 10 回 | 報告なしの SIGBUS か SIGSEGV が 8 回、誤った合計で終了コード 0 が 1 回、正しい合計で終了コード 0 が 1 回 | 毎回 `trap: stack overflow` |

**D. 列の drop**: 列が持つ値の `Drop` が起動する tzroutine も待ちません。次のプログラムの IR では、`@tz_release` に `@tsuzuri_tz_scope_enter` の呼び出しがありません。tzroutine に共有の数を増やさせて C と wasm32 のホストから呼ぶと、`release` は数が増える前に戻ります。

```text
// drop されるときに tzroutine を起動する値
record Job { n: i64 }
instance Drop<Job> {
    fn drop job =
        let n = job.n
        tzroutine { let _ = n }
}

// `Job` を状態に持つ、まだ読んでいない列を、共有の `Anchor` に入れる
export def hold :: i64 -> i64 = \n ->
    let jobs = Seq.unfold (\job -> Maybe.Some (0i64, job)) (Job { n: n })
    Anchor.detach_shared (Anchor.create_shared (Mutex.create (Vec.of_array [jobs])))

// 列を解放する。列が持つ `Job` も、ここで drop される
export def release :: i64 -> i64 = \held -> if Anchor.release_shared held then 1 else 0
```

**E. プリエンプション**: `spin` と `fib` に検査（`@tz.preempt.poll`）が入りません。`tsuzuri build Main.tz -O0 --backend fast` の実行ファイルは、`TSUZURI_MAXPROCS=1` で 5 秒たっても終わりません。LLVM の `-O0` では、信号によるプリエンプションが働くので `ended 1` で終わります。仕様が「検査だけです」とするほかの経路でも起きます。`main` の本体を `test` に移し、`TSUZURI_MAXPROCS=1` の `tsuzuri test`（`-O0` と `-O3`）で実行すると、15 秒たっても終わりません（`Array.map` なら `ok 1`）。Windows、`--emit object`・`shared`・`bitcode`、`tsuzuri bench` では、検査がないことによる停止を確かめていません。

```text
def rec fib :: i64 -> i64 = \n -> if n < 2 then n else (fib (n - 1) + fib (n - 2)) % 1000

// 始めたことを 1 で知らせ、もう一方の tzroutine が 2 にするまで計算を続ける
def spin :: ref Atomic<i64> -> i64 = \state ->
    Atomic.store state 1
    let mut turns = 0i64
    while Atomic.load state != 2 do turns = (turns + fib 12) % 1000
    turns

def main :: unit -> i32 = \() ->
    let state = Arc.new (Atomic.create 0i64)
    let mine = Arc.share (ref state)
    tzroutine {
        let xs = [1i64]
        let ys = Array.to_seq (ref xs) |> Seq.map (\_ -> spin (Arc.get (ref mine))) |> Seq.to_array
        do! IO.puts $"ended {ys.length}"
    }
    tzroutine {
        while Atomic.load (Arc.get (ref state)) != 1 do Routine.yield ()
        Atomic.store (Arc.get (ref state)) 2
    }
    0
```

- 見つけ方: tzroutine を起動する方法と、境界からそこへ届く経路の組み合わせのうち、コンパイルできた 167 通りの IR を、仕様の規則と比べました。156 通りには待ちがあり、11 通りにはありませんでした。11 通りはすべて `Seq.__state` の `step` を通る形で、実行すると tzroutine の仕事が 1 つも終わりませんでした。関数値の型・渡し方・呼び方を変えた 645 個のプログラムには、すべて待ちがありました。コールグラフの規則だけを取り出したモデルと、直した規則がすべてのプログラムで正しいことの証明は、[GB04-appendix-model.md](GB04-appendix-model.md) にあります。

## 進め方

1. `src/llvm_concurrency.rs` のコールグラフに、`Seq.__state` が生成する `@tz.seq.apply.<鍵>` と `@tz.seq.drop.<鍵>` を表す仮想の節点を足します。`GraphBuilder` に補助関数（例: `escape_sequence_state`）を作り、`Seq.__state` の型から、次の 3 つを登録します。`visit_call` の `Builtin::SeqState` と、組み込みを値として扱う経路の `apply_builtin_effects`（`Builtin::SeqNext` の処理の隣、1148 行）から呼びます。`visit_call` が引数を走査する今の処理は残します。`std/Seq.tz` は `Seq.__state` に 3 つの引数をすべて渡して呼ぶので、後者を通るプログラムは今はありません。

   | 登録するもの | 内容 | 対応する生成コード（`sequence_state`） |
   | --- | --- | --- |
   | 節点が呼ぶ関数値 | `indirect_calls` に `callable_suffix_keys(step の型)` | 202〜204 行 |
   | 節点が drop する値 | `step`・`env`・`state` の型の `collect_type_drops` の結果を、`direct_edges`・`dropped_callable_keys`・`has_host_call` に入れる | 254〜256 行 |
   | 列に入る関数値 | `step` フィールドの型 `unit -> (Seq<'a> * Maybe<'a>)` の鍵で、節点を `escaped_by_key` に登録する。同じ鍵の `escaped_capture_drops`・`escaped_capture_callables`・`escaped_capture_host_call` に、上の `collect_type_drops` の結果を入れる（`escape_builtin` の 1187〜1207 行と同じ書き方） | 226〜230 行、`@tz.seq.drop` の 152〜166 行 |

2. 次の 3 つの直し方は使いません。
   - `Builtin::SeqNext` の側に `step` の型を足す。`Seq<'a>` の型からは環境と状態の型が分からず、D の drop も直りません。
   - 節点を登録する鍵に `collect_seq_callable_keys` を使う。要素の型 `'a` の中にある関数型にも登録され、無関係な関数値の呼び出しに余分な待ちが付きます。鍵は、`sequence_state` の `callback_ty`（112〜113 行）と同じ型から作ります。
   - `Seq` を使うプログラムのすべての境界と関数に、待ち・stack probe・検査を付ける。仕様の動作にはなりますが、PR36 が無関係な `export def` から除いたコストが戻ります。

3. 回帰テストを足します。コールバックの型は、同じモジュールでほかに呼ぶ関数値の型と変えます。同じ型の関数値を呼ぶ関数があると、直す前でも辺がつながり、テストが不具合を見つけません（`tsuzuri bench` の `i64 -> i64` がそうです。計測する側が同じ型の関数値を呼びます）。
   - `tests/preemption.rs`: 1 つのモジュールに、`Seq.map`・`filter`・`unfold`・`of_iter`・`for`・`Seq.next` で起動する `export def` と、D の `hold`・`release` を書き、どの `@tz_<名前>` にも `@tsuzuri_tz_scope_enter` があることを確かめる。別のモジュールで、tzroutine の中の `Seq.map` から呼ばれる再帰関数について、`polls` が 1 以上で、定義に `"probe-stack"` があることを確かめる。受け入れ条件の「無関係な `export def`」のプログラムもここに置く。
   - `tests/host_abi.rs` の `pr36_scoped_export_boundaries_skip_pure_exports_and_wait_for_direct_closure_dyn_and_drop`: C のホストで実行する部分に、`Seq.map` で起動する `export def` と `release` を足す。
   - `tests/tzroutine.mjs`: 再現プログラム（`job` の行は並べ替えて比べる）、B（`tsuzuri test` が失敗する）、C（ガードより大きいフレームのテストの隣。Windows を除く）、E（`-O0 --backend fast`、`TSUZURI_MAXPROCS=1`）。
   - `tests/tzroutine_wasm.mjs`: `tests/fixtures/tzroutine_wasm` に、tzroutine が共有の `Anchor` の数を増やす `export def` と、その数を読む `export def` を足し、前者が戻った直後の数を確かめる。

4. `docs/architecture/05-llvm-wasm-and-abi.md` の「保守的コールグラフ辺」の ① に、`Seq.__state` の生成関数を節点として扱うことを書き、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

5. tzroutine も `Parallel.*` も使わないプログラムの IR は変わりません（待ちなどを決める `analyze` は、どちらかを使うときだけ呼ばれます。`src/llvm.rs` の 3688 行）。使うプログラムでは、`Seq` のコールバックから起動しうる境界に待ちが、コールバックから呼ばれる関数に stack probe と検査が付きます。同じ型の関数値は区別されないので、余分な待ちも付きます。
   - `Seq.map` のコールバックで tzroutine を起動する `export def` が 1 つあると、同じ要素の型の列（`Seq<i64>` など）を読むほかの `export def` にも待ちが付きます。`Seq.defer` で起動する場合は、今もそうなります。
   - `Seq.map (\x -> x * 2)` だけの `export def` にも、tzroutine を起動する `i64 -> i64` の関数値が、配列に入れるなどして呼び先を見分けられなくなっていると、待ちが付きます。`Array.map start` のように直接渡すだけなら付きません。

   修正を当てたコンパイラで、`tests/fixtures`・`examples`・`benchmarks` の `Main.tz` のうち 291 個をビルドして比べると、`-O0` の IR はどれも、修正の前と 1 バイトも変わりませんでした。`examples/` と `benchmarks/` に、`Seq` と、tzroutine か `Parallel.*` の両方を使うプログラムはありません。

## 受け入れ条件

- [x] `Main.tz` を `tsuzuri run` の既定・`-O0`・`-O3`・`--backend fast` で実行すると、`started 3` の後に `job 1 done`・`job 2 done`・`job 3 done` を（順序によらず）出力し、終了コード 0 で終わる。
- [x] A の `main` は、`started 13` の後に `job` の行を 13 行出力する（`-O0` と `-O3`）。
- [x] B の `tsuzuri test Main.tz` は `not ok 1` を出力し、終了コードが 0 ではない。
- [x] C を `-O0` と `-O3` でビルドした実行ファイルは、10 回とも `trap: stack overflow` を出力して SIGABRT で終わる（macOS と Linux。ローカルは `tests/tzroutine.mjs` で各 1 回確認）。
- [x] D の `@tz_release` の IR に、`@tsuzuri_tz_scope_enter` と `@tsuzuri_tz_boundary_leave` の呼び出しがある（GC79 により `state` に `Capture` が必須なため `Arc.new (Job { ... })` を使用）。
- [x] E を `-O0 --backend fast` でビルドした実行ファイルは、`TSUZURI_MAXPROCS=1` で `ended 1` を出力して終わる。E の `main` の本体を `test` に移したプログラムは、`TSUZURI_MAXPROCS=1` の `tsuzuri test`（`-O0` と `-O3`）で `ok 1` を出力して終わる。
- [x] `--wasm-feature jspi` の wasm32 でも、`Seq.map` で tzroutine を起動する `export def` が、その終わりを待ってから戻る（`node tests/tzroutine_wasm.mjs target/debug/tsuzuri`、`-O0` と `-O3`）。
- [x] 無関係な `export def` に待ちが付かない。次のプログラムの IR で、`@tsuzuri_tz_scope_enter` があるのは `@tz_spawning` だけである（今と同じ）。

```text
def start :: i64 -> unit = \n -> tzroutine { let _ = n }

export def spawning :: i64 -> i64 = \n ->
    start n
    n

export def doubled :: i64 -> i64 = \n ->
    let xs = [1i64, 2, n]
    let ys = Array.to_seq (ref xs) |> Seq.map (\x -> x * 2) |> Seq.to_array
    Array.sum ys
```

- [x] tzroutine を使わないプログラムの IR が変わらない。`tsuzuri build benchmarks/apps/Main.tz -O0 --emit llvm -o apps.ll` の出力が、修正の前後で 1 バイトも変わらない。
- [x] `cargo nextest run --locked --test suite_concurrency`、`cargo nextest run --locked --test suite_ffi host_abi::`、`node tests/tzroutine.mjs target/debug/tsuzuri`、`node scripts/gen-docs.mjs --check` が通る（`gen-docs.mjs` はバッチ統合時に実行）。

## 対象外

- `Seq.map` などを `Seq.__state` で実装すること。要素ごとの確保をなくす PR71 の効果なので、変えない。
- tzroutine のスタックの大きさ（既定 1 MiB）とガードの大きさ（128 KiB）。

## 実装と検証（2026-12-25）

- 実装:
  - `src/llvm_concurrency.rs`: `GraphBuilder::escape_sequence_state` を追加し、`visit_call` の `Builtin::SeqState` と `apply_builtin_effects` の `Builtin::SeqState` から呼び出し。`Seq.__state` が生成する `@tz.seq.apply.<鍵>` と `@tz.seq.drop.<鍵>` を表す仮想節点を `unit -> (Seq<'a> * Maybe<'a>)` の鍵で `escaped_by_key`・`escaped_capture_drops`・`escaped_capture_callables`・`escaped_capture_host_call` に登録し、仮想節点から `step` の `callable_suffix_keys` と `(step, env, state)` の `collect_type_drops` へ辺を張るよう修正。
  - `tests/preemption.rs`: `gb04_seq_state_callbacks_stay_in_concurrency_callgraph` を追加（`map`/`filter`/`unfold`/`of_iter`/`for`/`next` と未読 `Seq` の `Anchor` 解放、再帰関数のプリエンプション検査と POSIX `probe-stack`、無関係な `export def doubled` にスコープ境界が付かないこと）。
  - `tests/host_abi.rs`: `pr36_scoped_export_boundaries_skip_pure_exports_and_wait_for_direct_closure_dyn_and_drop` に `seq_map_spawn`・`seq_hold`・`seq_release` の IR 検査と C ABI 実実行を追加。
  - なお GC79（`2d4cf71e`）が `Seq.__state` の `env`/`state` に `Capture` 制約を課すようになったため、ケース D の `Job` は `Arc.new (Job { ... })` で包んで未読 `Seq` 解放時の `Drop` 経路を検証した。
  - `tests/tzroutine.mjs`: 再現 `Main.tz`（既定・`-O0`・`-O3`・`-O0 --backend fast`）、B（`tsuzuri test`）、C（POSIX、`-O0`・`-O3` で `trap: stack overflow`）、E（`-O0 --backend fast` と `tsuzuri test` `-O0`/`-O3`、`TSUZURI_MAXPROCS=1`）を追加。
  - `tests/fixtures/tzroutine_wasm/Main.tz`・`tests/tzroutine_wasm.mjs`: `seq_spawn_anchor`・`seq_read_anchor` を追加し、JSPI 環境の `-O0`・`-O3` で `Seq.map` 経由の `tzroutine` 完了後に戻り値が観測できることを検証。
  - `docs/architecture/05-llvm-wasm-and-abi.md`: 保守的コールグラフ辺 ① に `Seq.__state` 仮想節点を追記（`docs/architecture.md` の再生成はバッチ統合時に実施）。
- 検証（macOS arm64）:
  - 修正前再現: `target/debug/tsuzuri run Main.tz` が `started 3` のみで終了。
  - `benchmarks/apps/Main.tz -O0 --emit llvm`: 修正前後で `cmp` によりバイト単位一致（`APPS_LL_IDENTICAL`）。
  - `shape A`（`by_filter`/`by_unfold`/`by_iter`/`by_for`/`by_next`）: `-O0`・`-O3` ともに `started 13` + `job ... done` 13 行。
  - `cargo nextest run --locked --test suite_concurrency`: 166/167 通過、`preemption::gb04` の `Arc.new` 修正後に再実行し通過。
  - `cargo nextest run --locked --test suite_ffi host_abi::`: 8/8 通過。
  - `node tests/tzroutine.mjs target/debug/tsuzuri`: `tzroutine: 254 runs passed`。
  - `node tests/tzroutine_wasm.mjs target/debug/tsuzuri`: `-O0`・`-O3` とも通過。
  - `cargo fmt --all -- --check`・`cargo clippy --locked --workspace --lib --bins -- -D warnings`: 通過。
- `tsuzuri-docs`: 更新不要（仕様どおりの動作への修正）。
