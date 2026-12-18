# PX07: 所有値の受け渡しと解放の計測を足す（最小プログラム `benchmarks/handoff`、実行命令数、`free(NULL)` の回数、出力 IR の解放呼び出し数、RSS の増分）

| 項目 | 内容 |
| --- | --- |
| ID | PX07 |
| 分類 | 計測基盤（Wave 6 の子チケット。後続の `PR61`〜`PR66` の受け入れ条件を、コマンドで確かめられるようにする） |
| 優先度 | P0（Wave 6 の全チケットが、このチケットの出力を before／after の根拠に使う） |
| 規模 | S |
| 依存 | [PW04](PW04-wave4-idiomatic-functional-performance-parity.md), [PX01](PX01-metrics.md) |
| 後続 | [PR61](../PR61-inline-null-check-in-free-wrapper.md), [PR62](../PR62-static-drop-plan-for-moved-values.md), [PR63](../PR63-owned-aggregate-slot-forwarding-within-functions.md), [PR64](../PR64-in-place-owned-parameter-result-abi.md), [PR65](../PR65-consuming-call-at-last-use-of-closure-values.md), [PR66](../PR66-io-direct-run-workers-and-tail-loops.md), [PW06](../PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) |
| 関連 | [PX06](PX06-measurement-records-config-notes-and-ledger-summary.md)（計測記録の規約）, [PB49](PB49-dominant-codegen-unit-deterministic-split.md)・[PB50](PB50-finer-thinlto-partitions-for-edit-rebuilds.md)（自動 ThinLTO の分割。計測値がビルド構成で変わる） |
| 親 | [PW06](../PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) |
| 状態 | done |
| 起票 | 2026-12-17（`benchmarks/algorithm` の `Tsuzuri (FP)` が命令型より遅い原因の調査に基づく起票。HEAD `97017e1f`、コンパイラ `tsuzuri 2026.12.14+stable.1`、SHA-256 `abe82e4a…`。独立レビューは未実施） |
| 承認 | 不要（計測用のプログラムとスクリプトの追加で、コンパイラの出力を変えない。指標の追加は D2 に記録する） |
| 改善する劣位 | 起票時の調査は、作業ディレクトリのスクリプトで実行命令数と `free(NULL)` の回数を数えた。リポジトリには、(1) 所有値を関数間で受け渡す費用だけを取り出すプログラム、(2) 実行命令数を記録する指標、(3) ムーブ済みの値への解放呼び出しを数える手段がない。時間の中央値だけでは、計測機の負荷が高いときに差を判定できない |
| 手本にする既存実装 | `benchmarks/run-callbacks.mjs`（Tsuzuri だけを測るランナーの引数と記録の書式）、`benchmarks/metrics.mjs` の `parseTimeOutput`（`/usr/bin/time` の出力の解析）、`benchmarks/tracked_alloc.c`（計測用の C ソースの置き方） |
| 主な影響ファイル | `benchmarks/handoff/Main.tz`, `benchmarks/handoff/free_probe.c`, `benchmarks/run-handoff.mjs`, `benchmarks/metrics.mjs`, `tests/benchmark_handoff.mjs`, `tests/benchmark_report.mjs`, `.github/workflows/targets.yml`, `docs/benchmarks.md` |
| 計測対象 | このチケット自身が計測手段である。起票時の値（下の「現状と計測」）を、追加したランナーで再現できることを確かめる |

## 実装者向け早見

- 足すものは 3 つです。最小プログラム `benchmarks/handoff/Main.tz`、ランナー `benchmarks/run-handoff.mjs`、`free(NULL)` を数える `benchmarks/handoff/free_probe.c` です。
- 最小プログラムのソースは「仕様」に全文があります。起票時のコンパイラで `tsuzuri fmt --check` とビルドを通してあります。そのまま置いてください。
- 実行命令数は macOS の `/usr/bin/time -l` が出す `instructions retired` から読みます。Linux は `perf stat` が使えるときだけ測り、使えないときは測らずにその旨を表示します（D3）。
- **最初に読む**: `benchmarks/run-callbacks.mjs` の先頭 60 行（引数の扱い）、`benchmarks/metrics.mjs:14-19`（`METRICS`）と `benchmarks/metrics.mjs:240-262`（`parseTimeOutput`）。

## 目的

1. 所有値を関数の引数と戻り値で受け渡す費用を、同じデータ配置・同じアルゴリズムの「FP 形式」と「`ref mut` 形式」の差として、呼び出し 1 回あたりの実行命令数で測れるようにする。
2. `benchmarks/algorithm` の `tsuzuri`・`tsuzuri_fp` について、1 サンプルあたりの実行命令数、`free(NULL)` の回数、最大 RSS の増分を測れるようにする。
3. `--emit llvm` の出力に含まれる解放呼び出しとゼロ書き込みの個数を数えられるようにする。
4. 既定のビルド（自動 ThinLTO）と `--lto full` の両方で測り、ビルド構成の違いを記録に残す。

## 着手条件と停止条件

### 着手条件

- 前提のチケット（[PW04](PW04-wave4-idiomatic-functional-performance-parity.md)・[PX01](PX01-metrics.md)）は完了済みで、すぐに着手できる（[PW06](../PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) の D2）。

### 停止条件

- **S1**: macOS で `/usr/bin/time -l` の `instructions retired` が、同じ実行ファイル・同じ引数の 5 回の実行で 1% を超えてばらつく場合。差の計算に使えないので、止めて報告する。起票時の計測では、同じ条件の 2 回の差は 0.3% 以下でした。
- **S2**: `DYLD_INSERT_LIBRARIES`（macOS）または `LD_PRELOAD`（Linux）で `free` を差し替えたとき、Tsuzuri の実行ファイルの出力が差し替えなしと変わる場合。

## 現状と計測

起票時の計測条件は次のとおりです。

- 計測日: 2026-12-17。計測機: Apple M1 Max、macOS（Darwin 27.2.0）。計測中の負荷平均は 30〜60 でした。
- コンパイラ: `target/perf/PW04-compiler/tsuzuri`（`tsuzuri 2026.12.14+stable.1`、SHA-256 `abe82e4a1e5e9a1c09ac0b6c3852ad46cfebf59fffefd0c8e5103a3b0b362ecd`）。HEAD `97017e1f` は、このコンパイラの後に文書とテストだけを変えています。
- `TSUZURI_CLANG` は未設定（`/usr/bin/clang`、Apple clang 21.0.0）。ビルドは `-O3 --cpu generic --no-kg`。
- 実行命令数は、サンプル数（または反復数）を変えた 2 回の実行の `instructions retired` の差から求めました。

最小プログラム（下の「仕様」のソース）の値:

| ビルド | 形式 | 呼び出し 1 回あたりの命令数 | 1 バイトあたりの命令数 |
| --- | --- | ---: | ---: |
| 既定（自動 ThinLTO） | `imp`（`ref mut`） | 36.7 | 23.03 |
| 既定（自動 ThinLTO） | `fp`（所有値の受け渡し） | 305.2 | 27.02 |
| `--lto full` | `imp` | 34.4 | 23.01 |
| `--lto full` | `fp` | 299.1 | 27.20 |

`benchmarks/algorithm` の 1 サンプルあたりの値（3 種目の合計。サンプル数 10 と 30 の差を 20 で割った値）:

| スイート・実装 | 既定（自動 ThinLTO）の命令数 | `--lto full` の命令数 | 既定の `free(NULL)` 回数 | `--lto full` の `free(NULL)` 回数 |
| --- | ---: | ---: | ---: | ---: |
| `regex` `tsuzuri` | 31.45 M | 31.60 M | 0 | 0 |
| `regex` `tsuzuri_fp` | 95.86 M | 66.83 M | 1,867,766 | 13 |
| `deflate` `tsuzuri` | 113.46 M | 116.75 M | 0 | 0 |
| `deflate` `tsuzuri_fp` | 162.88 M | 153.22 M | 362,687 | 9 |
| `dijkstra` `tsuzuri` | 79.56 M | 74.88 M | 0 | 0 |
| `dijkstra` `tsuzuri_fp` | 129.71 M | 126.30 M | 3 | 0 |

`--emit llvm` の出力（最適化前の IR）の個数:

| スイート・実装 | 行数 | `call void @tz.free(` | `zeroinitializer, ptr` |
| --- | ---: | ---: | ---: |
| `regex` `tsuzuri` | 69,152 | 772 | 1,020 |
| `regex` `tsuzuri_fp` | 116,362 | 5,352 | 4,747 |
| `deflate` `tsuzuri` | 58,850 | 326 | 492 |
| `deflate` `tsuzuri_fp` | 70,996 | 941 | 1,451 |
| `dijkstra` `tsuzuri` | 56,645 | 399 | 659 |
| `dijkstra` `tsuzuri_fp` | 67,796 | 1,070 | 1,317 |

最大 RSS（既定のビルド。サンプル数 20 と 40）:

| スイート・実装 | `bench … 0 20` | `bench … 0 40` | 1 サンプルあたりの増分 |
| --- | ---: | ---: | ---: |
| `regex` `tsuzuri` | 5.02 MiB | 5.02 MiB | 0 |
| `regex` `tsuzuri_fp` | 25.27 MiB | 48.02 MiB | 1.14 MiB |
| `deflate` `tsuzuri_fp` | 17.19 MiB | 26.06 MiB | 0.44 MiB |
| `dijkstra` `tsuzuri` | 9.89 MiB | 13.11 MiB | 0.16 MiB |
| `dijkstra` `tsuzuri_fp` | 34.19 MiB | 61.30 MiB | 1.36 MiB |

`TSUZURI_CLANG` に拡張子つきのラッパー（`clang.sh` など）を指定すると、`is_llvm_clang_tool`（`src/driver.rs:2294`）が偽になり、自動 ThinLTO が使われません。起票時の調査では、これに気づく前の比較に `--lto full` 相当の値が混ざりました。ランナーは LTO の構成を引数で受け取り、記録に書きます。

## 変えてはいけない意味

1. コンパイラ、ランタイム、標準ライブラリの出力を変えない。足すのは `benchmarks/` と `tests/` のファイルと、`METRICS` の 1 行だけにする。
2. `benchmarks/algorithm` の既存のランナー（`benchmarks/algorithm/run.mjs`）の入力・出力・記録を変えない。
3. 最小プログラムの `fp` と `imp` は、同じ引数で同じ値を出力する。

## 仕様

### 最小プログラム `benchmarks/handoff/Main.tz`

次のソースをそのまま置きます。引数は `fp|imp MODE WINDOW REPS` です。`MODE` は表の遷移の種類（`0`: `Next`、`1`: `MatchNext`）、`WINDOW` は 1 回の呼び出しが走査するバイト数、`REPS` は 1 MiB の入力を走査する回数です。出力は一致した長さの合計で、`fp` と `imp` で同じ値になります（`MODE 1`・`REPS 2` のとき `2097152`）。

```tsuzuri
// Hand-off benchmark (PX07): the same table walk over the same record layout, written twice.
// "fp" threads the owned state through arguments and result tuples; "imp" updates it through ref mut.
// Usage: handoff fp|imp MODE WINDOW REPS (MODE 0: Next transitions, 1: MatchNext transitions).

union Tgt =
    | Next of i32
    | MatchNext of i32
    | Stop
    | Uncompiled

record St {
    a: Vec<i32>,
    b: Vec<i32>,
    c: Vec<i32>,
    d: Vec<bool>,
    e: Vec<bool>,
    f: Vec<bool>,
    n: i64,
    t: Vec<Tgt>
}

def make_st :: own i64 -> St = \mode ->
    let table =
        Array.init 1024 (\i ->
            if mode == 0 then Next (((i * 7 + 256) & 768) as i32)
            else MatchNext (((i * 7 + 256) & 768) as i32))
    St {
        a: Vec.of_array (Array.create 16 0i),
        b: Vec.of_array (Array.create 16 0i),
        c: Vec.of_array (Array.create 16 0i),
        d: Vec.of_array (Array.create 16 false),
        e: Vec.of_array (Array.create 16 false),
        f: Vec.of_array (Array.create 16 false),
        n: 0,
        t: Vec.of_array table
    }

@inline(never)
def compile_fp :: own i64 -> own St -> own Vec<i32u> -> own i32u -> (Tgt * St * Vec<i32u> * i32u) = \idx st vis gen ->
    let t1 = Vec.set idx (Next 0i) st.t
    (Next 0i, { st with t = t1; n = st.n + 1 }, Vec.set 0 gen vis, Int.wrapping_add gen 1u)

union Slot =
    | Unseeded
    | Seeded of St

record Cache {
    fwd: Slot,
    rev: Slot,
    vis: Vec<i32u>,
    gen: i32u,
    work: Vec<i64>,
    outs: Vec<i64>
}

record Sc {
    fwd: St,
    rev: St,
    vis: Vec<i32u>,
    gen: i32u,
    work: Vec<i64>,
    outs: Vec<i64>
}

def rec fp_span :: ref [ubyte] -> own i64 -> own i64 -> own i64 -> own i64 -> own St -> own Vec<i32u> -> own i32u -> (i64 * St * Vec<i32u> * i32u) = \text p limit state last st vis gen ->
    if p >= limit then (last, st, vis, gen)
    else
        let idx = (state | (text[p] as i64)) & 1023
        let (tgt, st1, vis1, gen1) =
            match st.t[idx] with
            | Uncompiled -> compile_fp idx st vis gen
            | cached -> (cached, st, vis, gen)
        match tgt with
        | Next ns -> fp_span text (p + 1) limit (ns as i64) last st1 vis1 gen1
        | MatchNext ns -> fp_span text (p + 1) limit (ns as i64) (p + 1) st1 vis1 gen1
        | Stop -> (p, st1, vis1, gen1)
        | Uncompiled -> (last, st1, vis1, gen1)

def take_fwd :: own i64 -> own Cache -> (St * Slot * Vec<i32u> * i32u * Vec<i64> * Vec<i64>) = \mode c ->
    match c.fwd with
    | Seeded d -> (d, c.rev, c.vis, c.gen, c.work, c.outs)
    | Unseeded -> (make_st mode, c.rev, c.vis, c.gen, c.work, c.outs)

@inline(never)
def find_fp :: ref [ubyte] -> own i64 -> own i64 -> own i64 -> own Cache -> (Maybe<(i64 * i64)> * Cache) = \text mode start limit c ->
    let (fwd, rev, vis, gen, work, outs) = take_fwd mode c
    let (last, fwd1, vis1, gen1) = fp_span text start limit 0 start fwd vis gen
    let c1 = Cache { fwd: Seeded fwd1, rev: rev, vis: vis1, gen: gen1, work: work, outs: outs }
    if last > start then (Maybe.Some (start, last), c1) else (Maybe.None, c1)

def rec scan_fp :: ref [ubyte] -> own i64 -> own i64 -> own i64 -> own i64 -> own Cache -> (i64 * Cache) = \text mode window pos count c ->
    if pos + window > text.length then (count, c)
    else
        let (hit, c1) = find_fp text mode pos (pos + window) c
        match hit with
        | Maybe.Some (s, e) -> scan_fp text mode window (pos + window) (count + e - s) c1
        | Maybe.None -> scan_fp text mode window (pos + window) count c1

@inline(never)
def compile_imp :: own i64 -> ref mut Sc -> Tgt = \idx sc ->
    let slots = Vec.as_mut_slice (ref mut sc.fwd.t)
    slots[idx] = Next 0i
    sc.fwd.n += 1
    let v = Vec.as_mut_slice (ref mut sc.vis)
    v[0] = sc.gen
    sc.gen = Int.wrapping_add sc.gen 1u
    Next 0i

@inline(never)
def find_imp :: ref [ubyte] -> own i64 -> own i64 -> ref mut Sc -> (i64 * i64) = \text start limit sc ->
    let mut p = start
    let mut state = 0
    let mut last = start
    let mut running = true
    while running && p < limit do
        let idx = (state | (text[p] as i64)) & 1023
        let mut tgt = sc.fwd.t[idx]
        match tgt with
        | Uncompiled -> tgt = compile_imp idx sc
        | _ -> ()
        match tgt with
        | Next ns ->
            state = ns as i64
            p += 1
        | MatchNext ns ->
            state = ns as i64
            last = p + 1
            p += 1
        | Stop ->
            last = p
            running = false
        | Uncompiled -> running = false
    if last > start then (start, last) else (-1, -1)

def main :: unit -> i32 = \() ->
    let! args_res = Env.args ()
    match args_res with
    | Result.Error _ -> 2
    | Result.Ok args ->
        if args.length != 4 then 2
        else
            let style = ref args[0]
            let parsed_mode: Maybe<i64> = Parse.parse (ref args[1])
            let parsed_window: Maybe<i64> = Parse.parse (ref args[2])
            let parsed_reps: Maybe<i64> = Parse.parse (ref args[3])
            let mode = Maybe.get parsed_mode
            let window = Maybe.get parsed_window
            let reps = Maybe.get parsed_reps
            let text: [ubyte] = Array.init 1048576 (\i -> ((i * 31 + (i >>> 7)) & 255) as ubyte)
            if style == "fp" then
                let c0 = Cache { fwd: Unseeded, rev: Unseeded, vis: Vec.of_array (Array.create 16 0u), gen: 1u, work: Vec.of_array (Array.create 16 0), outs: Vec.of_array (Array.create 16 0) }
                let (total, _c) =
                    Iter.range 0 reps
                    |> Iter.fold (\acc _r ->
                        let (sum, c) = acc
                        let (count, c1) = scan_fp (ref text) mode window 0 0 c
                        (sum + count, c1)) (0, c0)
                do! IO.puts ($"{total}")
                0
            else
                let mut sc = Sc { fwd: make_st mode, rev: make_st mode, vis: Vec.of_array (Array.create 16 0u), gen: 1u, work: Vec.of_array (Array.create 16 0), outs: Vec.of_array (Array.create 16 0) }
                let mut total = 0
                let mut r = 0
                while r < reps do
                    let mut pos = 0
                    while pos + window <= text.length do
                        let (s, e) = find_imp (ref text) pos (pos + window) (ref mut sc)
                        if s >= 0 then total += e - s
                        pos += window
                    r += 1
                do! IO.puts ($"{total}")
                0
```

- `find_fp` は、368 B の所有レコード `Cache` を値で受け取り、`(Maybe<(i64 * i64)> * Cache)` で返します。`benchmarks/algorithm/regex/tsuzuri_fp/RegexEngine.tz` の `find_at` と同じ形です。
- `find_imp` は、同じフィールドを持つ `Sc` を `ref mut` で受け取ります。
- `compile_fp`・`compile_imp` は実行時には呼ばれませんが、表に `Uncompiled` が残りうるので、コンパイラは呼び出しを消せません。

### ランナー `benchmarks/run-handoff.mjs`

- 使い方: `node benchmarks/run-handoff.mjs [compiler] [--samples N] [--metrics DIR] [--lto default|full|both] [--suite handoff|algorithm|all]`。既定は `--lto both`・`--suite all`・`--samples 9`。
- ビルドは `tsuzuri build <dir> -O3 --cpu generic --no-kg -o <out>` で、`--lto full` の構成ではこれに `--lto full` を足します。
- `handoff` の計測:
  1. `fp`・`imp` のそれぞれを、`MODE 1` で `WINDOW 32` と `WINDOW 4096`、`REPS 10` と `REPS 30` の 4 通りに実行し、`instructions retired` を読む。
  2. `WINDOW` ごとに、反復 1 回あたりの命令数 `(REPS 30 の値 − REPS 10 の値) / 20` を求める。
  3. 呼び出し 1 回あたりの命令数を `(WINDOW 32 の値 − WINDOW 4096 の値) / (32768 − 256)` で、1 バイトあたりの命令数を `(WINDOW 4096 の値 − 呼び出し 1 回あたり × 256) / 1048576` で求める。
- `algorithm` の計測:
  1. `benchmarks/algorithm/corpus.mjs`・`regex_corpus.mjs`・`dijkstra_corpus.mjs` の既定のコーパス（1 MiB）を作る。
  2. `deflate`・`regex`・`dijkstra` の `tsuzuri`・`tsuzuri_fp` を、`bench <コーパス> 0 10` と `bench <コーパス> 0 30` で実行する（`deflate` はコーパスが 2 つ）。
  3. 1 サンプルあたりの命令数を `(30 の値 − 10 の値) / 20` で求める。`free(NULL)` の回数も同じ式で求める。
  4. `bench <コーパス> 0 20` と `bench <コーパス> 0 40` の最大 RSS（`maximum resident set size`）の差を 20 で割り、1 サンプルあたりの RSS の増分を求める。
  5. `tsuzuri build <dir> -O3 --cpu generic --no-kg --emit llvm -o <file>` の出力から、行数、`call void @tz.free(` の個数、`zeroinitializer, ptr` の個数を数える。
- 出力: 表を標準出力に書く。`--metrics DIR` があるときは、PX01 形式の `DIR/handoff.jsonl` も書く。

### `free(NULL)` を数える `benchmarks/handoff/free_probe.c`

- `free` を差し替え、引数が null の呼び出しと null でない呼び出しを別々に数えます。終了時に `free_probe: null=<N> nonnull=<M>` を標準エラーに 1 行で書きます。
- macOS は `__DATA,__interpose` 節で差し替え、`DYLD_INSERT_LIBRARIES` で読み込ませます。Linux は `dlsym(RTLD_NEXT, "free")` で元の `free` を呼び、`LD_PRELOAD` で読み込ませます。
- 数えるのは libc の `free` に届いた呼び出しです。native の既定のアロケータ（`src/runtime/heap-small-native.ll:19` の `@tz.free`）は、null を `tz_small_free` に渡し、`tz_small_free` が libc の `free(NULL)` を呼びます（`src/runtime/heap-small.c:262-266`）。[PR61](../PR61-inline-null-check-in-free-wrapper.md) の後は null が libc に届かなくなるので、この数は 0 になります。その後の判定には IR の個数と実行命令数を使います。

### 指標の追加

- `benchmarks/metrics.mjs:14-19` の `METRICS` に `instructions: "count"` を足します（D2）。`validateRecord`（`benchmarks/metrics.mjs:193-194`）は `METRICS` を見るので、ほかの変更は要りません。
- 記録する `workload` は `handoff-call`・`handoff-byte`（`variant` は `fp`・`imp`）と、`algorithm-<スイート>-sample`（`variant` は `tsuzuri`・`tsuzuri-fp`）です。LTO の構成は、`variant` の末尾に `-lto-default`・`-lto-full` を付けて書きます（D4）。

## 設計

- `instructions retired` は、macOS の `/usr/bin/time -l` の出力にある `<数> instructions retired` の行から読みます。`parseTimeOutput` には手を入れず、ランナーの中で同じ出力から読みます。既存の呼び出し元の検証（`assert.ok([wall, user, sys, rss].every(...))`）を変えないためです。
- 差で求める理由は、プロセスの起動、コーパスの読み込み、正規表現のコンパイルなどの固定費を消すためです。
- 最小プログラムは 9 言語の比較に入れません。Tsuzuri の 2 つの書き方の差だけを見る計測で、`benchmarks/results.md` の表には載せません（D1）。

## 実装手順

1. `benchmarks/handoff/Main.tz` を「仕様」のソースで作る。確認: `cargo build && target/debug/tsuzuri fmt --check benchmarks/handoff/Main.tz` が 0 で終わる。`target/debug/tsuzuri build benchmarks/handoff -O3 --no-kg -o target/scratch/px07/handoff` の後、`target/scratch/px07/handoff fp 1 32 2` と `target/scratch/px07/handoff imp 1 32 2` がどちらも `2097152` を出力する。
2. `benchmarks/handoff/free_probe.c` を作る。確認: macOS で `clang -O2 -dynamiclib` でビルドし、`DYLD_INSERT_LIBRARIES` を付けて手順 1 の実行ファイルを動かすと、標準エラーに `free_probe:` の行が 1 行出る。
3. `benchmarks/metrics.mjs` の `METRICS` に `instructions` を足す。確認: `node tests/benchmark_report.mjs` が通る。
4. `benchmarks/run-handoff.mjs` を作る。確認: `cargo build --release && node benchmarks/run-handoff.mjs target/release/tsuzuri --suite handoff --samples 1` が、`fp`・`imp` の 2 行と 2 つの LTO 構成の表を出す。
5. `tests/benchmark_handoff.mjs` を作る（「テスト計画」）。確認: `node tests/benchmark_handoff.mjs target/debug/tsuzuri` が通る。
6. `docs/benchmarks.md` に、ランナーの使い方と、起票時の値を計測条件つきで記録する。
7. 完了報告に、同じ計測機での `node benchmarks/run-handoff.mjs target/release/tsuzuri --metrics target/perf/PX07-after` の表を添える。

## テスト計画

- `tests/benchmark_handoff.mjs`（新規。`tests/benchmark_algorithm.mjs` と同じく、コンパイラのパスを引数に取る）:
  - `benchmarks/handoff` をビルドし、`fp`・`imp` を `MODE 0`・`MODE 1`、`WINDOW 32`・`WINDOW 4096`・`WINDOW 1048576`、`REPS 2` で実行して、同じ `MODE`・`WINDOW` の出力が `fp` と `imp` で一致することを確かめる。
  - 引数の個数が違うときに終了コード 2 を返すことを確かめる。
  - `benchmarks/run-handoff.mjs --suite handoff --samples 1 --metrics <一時ディレクトリ>` が `handoff.jsonl` を書き、`readRecords` で読めることを確かめる。実行命令数を測れないホストでは、ランナーが「測れない」と表示して終了コード 0 で終わることを確かめる。
- `tests/benchmark_report.mjs`: `instructions` の記録を `validateRecord` が受け付けることを足す。
- 速さや命令数の閾値は、テストの合否条件にしない（`AGENTS.md` の方針）。

## ドキュメント

- [docs/benchmarks.md](../../docs/benchmarks.md) の「性能指標の記録」に、`instructions` の指標と `benchmarks/run-handoff.mjs` の使い方を足す。「現状と計測」の表を、計測条件（記録の規約 1・2）つきで載せる。
- 利用者から見える振る舞いは変わらないので、`docs/language.md` と `Tsuzuri-Reference` の更新は要らない。

## 受け入れ条件

- [x] `benchmarks/handoff/Main.tz` が `fmt --check` とビルドを通り、`fp` と `imp` の出力が一致する。
- [x] `node benchmarks/run-handoff.mjs` が、macOS で `handoff` の呼び出し 1 回あたりの命令数（`fp`・`imp`）と、`algorithm` 3 スイートの 1 サンプルあたりの命令数・`free(NULL)` の回数・RSS の増分・IR の個数を、2 つの LTO 構成について出す。
- [x] 起票時と同じコンパイラ（SHA-256 `abe82e4a…`）で測ると、`handoff` の `fp` が 290〜320 命令/呼び出し、`imp` が 30〜42 命令/呼び出しに入り、`regex` `tsuzuri_fp` の既定の構成の `free(NULL)` が 1 サンプルあたり 180 万回台になる。
- [x] `node tests/benchmark_handoff.mjs target/debug/tsuzuri` と `node tests/benchmark_report.mjs` が通る。
- [x] `docs/benchmarks.md` に使い方と起票時の値がある。

## 落とし穴

- `TSUZURI_CLANG` を拡張子つきのスクリプトにすると自動 ThinLTO が切れ、既定の構成の値が `--lto full` と同じになります。ランナーは `TSUZURI_CLANG` を変えずに使い、LTO は `--lto` で切り替えます。
- 既定のキャッシュ（`TSUZURI_CACHE_DIR`）が同じだと、IR を差し替える実験の 2 回目のビルドがキャッシュから返ります。ランナーは構成ごとに別のキャッシュディレクトリを使います。
- `free_probe` は、`fprintf` の中で起きる `free` も数えます。終了時の報告の前に数を読み出してから書きます。
- macOS の SIP が効く実行ファイル（`/usr/bin` のもの）には `DYLD_INSERT_LIBRARIES` が渡りません。Tsuzuri がビルドした実行ファイルには渡ります。
- **記録の形式の検査との食い違い**（2026-12-17 追記。[PX08](../PX08-paired-style-benchmarks-and-special-case-ledger-test.md) の起票の調査での指摘）: `validateRecord` は、指標が `phase_time` でない記録の `phase` を `null` に限ります（`benchmarks/metrics.mjs:195-196`）。「仕様」の「LTO の構成は `phase` に書く」は、このままでは検査を通りません。LTO の構成は `variant` に入れます（`fp-lto-full` のように、`variant` の形式 `[a-z0-9-]+` に合う名前にする）。
- **整数でない標本**（同じ追記）: 単位が `ms` でない記録の標本は、整数に限られます（`benchmarks/metrics.mjs:198`）。呼び出し 1 回あたりの命令数（36.7 など）は、そのまま標本にできません。命令数の合計を標本にし、回数で割った値はレポートの側で計算します。
- **テストが CI で走らない**（同じ追記）: `tests/benchmark_handoff.mjs` を、`.github/workflows/targets.yml` のベンチマークの正しさを確かめる段（`tests/benchmark_list_memory.mjs` などを走らせている段）に足します。足さないと、どのワークフローもこのテストを走らせません。`.github/workflows/targets.yml` を「主な影響ファイル」に足してあります。

## 対象外

- `benchmarks/results.md`・`benchmarks/results.html` への掲載（D1）。
- Windows での実行命令数の計測。
- 9 言語の実装を足すこと。

## 決定事項

- **D1**（委任で決定）: 最小プログラムは Tsuzuri の 2 つの書き方の差を測る計測用で、9 言語比較の `benchmarks/algorithm` には入れない。`.claude/rules/benchmarks.md` の同期の対象にもしない。
- **D2**（委任で決定）: 実行命令数の指標を `METRICS` に `instructions`（単位 `count`）として足す。`writable_data_bytes` を足した前例（PM22）と同じ手順にする。
- **D3**（委任で決定）: 実行命令数は macOS では `/usr/bin/time -l`、Linux では `perf stat -x, -e instructions:u` で測る。`perf` が使えないホストと Windows では測らず、表に「測れない」と書く。命令数を CI の合否に使わない。
- **D4**（委任で決定。実装時）: 記録の形式を、`validateRecord` の検査に合わせて決めた。起票時の仕様は LTO の構成を `phase` に書くとしていたが、`phase_time` 以外の記録の `phase` は null に限られるので、`variant` の末尾に書く。`variant` に使える文字は `[a-z0-9-]` なので、`tsuzuri_fp` は `tsuzuri-fp` と書く。標本は命令数の差（整数）で、`size` はその差に含まれる回数にする。1 回あたりの値は、標本を `size` で割れば求まる。
- **D5**（委任で決定。実装時）: 実行命令数と `free` の回数は、別の実行で測る。`free_probe` を読み込ませた実行では、`free` の呼び出しごとに数える処理の命令が加わるためである。`free` の回数は実行のたびに同じなので、構成ごとに 1 回だけ数える。記録に書く指標は `instructions` だけにし、`free(NULL)` の回数、RSS、IR の個数は標準出力の表に出す（D2 の「足すのは 1 行」を守る）。
- **D6**（委任で決定。実装時）: `--samples` が 9 未満の記録は、`mode` を `quick` にする。`benchmark` の記録は 9 標本以上に限られ、`tests/benchmark_handoff.mjs` は 1 標本で記録を書くためである。

## 完了の記録（2026-12-19）

- **実装内容**:
  - `benchmarks/handoff/Main.tz`（「仕様」のソースのまま）、`benchmarks/handoff/free_probe.c`、`benchmarks/run-handoff.mjs` を足した。`benchmarks/metrics.mjs` の変更は、`METRICS` の `instructions: "count"` の 1 行である。コンパイラ、ランタイム、標準ライブラリは変えていない。
  - `tests/benchmark_handoff.mjs` を足し、`.github/workflows/targets.yml` の「Benchmark correctness and metric records」の段で走らせる。`tests/benchmark_report.mjs` に、`instructions` の記録の検査を足した。
  - `docs/benchmarks.md` の「性能指標の記録」に、「実行命令数と所有値の受け渡しの計測（PX07）」の節を足した。
- **停止条件の確認**:
  - S1: 負荷平均 67〜150 のとき、同じ実行ファイル・同じ引数の 5 回の `instructions retired` の差は、`fp` で 0.10%、`imp` で 0.18% だった。
  - S2: `free_probe` を読み込ませても、`benchmarks/handoff` の出力は変わらなかった（`fp`・`imp`、`MODE 0`・`1`）。
- **起票時のコンパイラ（SHA-256 `abe82e4a…`）での再現**（9 標本の中央値、生データ `target/perf/PX07-ticket-compiler`。全部の値と計測条件は [docs/benchmarks.md](../../docs/benchmarks.md) にある）:
  - `handoff` の呼び出し 1 回あたりの命令数は、`fp` が 305.6（既定）・303.9（`--lto full`）、`imp` が 37.4・37.8 だった。受け入れ条件の範囲（290〜320、30〜42）に入る。
  - `free(NULL)` の回数（`regex` `tsuzuri_fp` の既定のビルドで 1 サンプルあたり 1,867,766 回）と IR の個数は、起票時の値とすべて一致した。`algorithm` の命令数は、起票時の値との差が 0.4% 以内だった。
- **Wave 6 の before**（`PR61`・`PR62` の比較に使う値。9 標本の中央値）:
  - コンパイラ: `origin/main` の `f74e03dd0` の release ビルド（`tsuzuri 2026.12.14+stable.1`、SHA-256 `4a1b5073c1e0a8ad8baf70af50cf90785e47c99c115ed2e239e9abafe0038646`、`target/perf/PW06-compiler/tsuzuri`）。
  - 計測条件: 2026-12-19、Apple M1 Max、macOS 27.2.1、Apple clang 21.0.0（`TSUZURI_CLANG` は未設定、`distribution: none`）、`-O3 --cpu generic --no-kg`。負荷（`uptime`）は `11.80 37.27 63.09` → `21.14 28.21 54.22`。生データは `target/perf/PX07-after`（このチケットの変更をコミットする前に測ったので `dirty: true`）。

| ビルド | 形式 | 呼び出し 1 回あたりの命令数 | 1 バイトあたりの命令数 |
| --- | --- | ---: | ---: |
| 既定（自動 ThinLTO） | `fp` | 305.2 | 27.01 |
| 既定（自動 ThinLTO） | `imp` | 37.8 | 23.02 |
| `--lto full` | `fp` | 304.0 | 27.02 |
| `--lto full` | `imp` | 38.1 | 23.01 |

| スイート・実装 | ビルド | 1 サンプルあたりの命令数 | 1 サンプルあたりの `free(NULL)` | 最大 RSS（20 サンプル） | 最大 RSS（40 サンプル） | 1 サンプルあたりの RSS の増分 |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| `deflate` `tsuzuri` | 既定 | 113.53 M | 0 | 5.77 MiB | 5.75 MiB | 0.00 MiB |
| `deflate` `tsuzuri` | `--lto full` | 116.75 M | 0 | 5.75 MiB | 6.73 MiB | 0.05 MiB |
| `deflate` `tsuzuri_fp` | 既定 | 164.32 M | 362,687 | 18.45 MiB | 26.00 MiB | 0.38 MiB |
| `deflate` `tsuzuri_fp` | `--lto full` | 153.24 M | 9 | 18.13 MiB | 27.33 MiB | 0.46 MiB |
| `regex` `tsuzuri` | 既定 | 31.51 M | 0 | 4.97 MiB | 4.97 MiB | 0.00 MiB |
| `regex` `tsuzuri` | `--lto full` | 31.65 M | 0 | 4.95 MiB | 4.95 MiB | 0.00 MiB |
| `regex` `tsuzuri_fp` | 既定 | 95.86 M | 1,868,137 | 24.97 MiB | 47.72 MiB | 1.14 MiB |
| `regex` `tsuzuri_fp` | `--lto full` | 60.64 M | 13 | 26.11 MiB | 48.06 MiB | 1.10 MiB |
| `dijkstra` `tsuzuri` | 既定 | 79.61 M | 0 | 11.78 MiB | 12.06 MiB | 0.01 MiB |
| `dijkstra` `tsuzuri` | `--lto full` | 74.92 M | 0 | 11.78 MiB | 11.72 MiB | 0.00 MiB |
| `dijkstra` `tsuzuri_fp` | 既定 | 128.46 M | 3 | 34.48 MiB | 61.70 MiB | 1.36 MiB |
| `dijkstra` `tsuzuri_fp` | `--lto full` | 127.28 M | 0 | 33.52 MiB | 60.55 MiB | 1.35 MiB |

| スイート・実装 | `--emit llvm` の行数 | `call void @tz.free(` | `zeroinitializer, ptr` |
| --- | ---: | ---: | ---: |
| `deflate` `tsuzuri` | 58,870 | 326 | 492 |
| `deflate` `tsuzuri_fp` | 71,060 | 949 | 1,439 |
| `regex` `tsuzuri` | 69,193 | 772 | 1,005 |
| `regex` `tsuzuri_fp` | 116,840 | 5,392 | 4,643 |
| `dijkstra` `tsuzuri` | 56,661 | 399 | 659 |
| `dijkstra` `tsuzuri_fp` | 67,891 | 1,084 | 1,315 |

- **テスト結果**: `node tests/benchmark_handoff.mjs target/debug/tsuzuri`、`node tests/benchmark_report.mjs`、`node tests/platforms.mjs` が通る。`tests/benchmark_handoff.mjs` は、テスト計画の項目に加えて、`-O0` のビルドでも `fp` と `imp` の出力が一致すること、`free` を決まった回数だけ呼ぶ C のプログラムで `free_probe` の数が合うこと、命令数を測れないホストでの表示を確かめる。
- **確かめていないこと**: Linux での計測は実行していない。`free_probe.c` は、glibc のヘッダーで x86-64 と AArch64 向けに警告なしでコンパイルできることだけを確かめた。`perf stat` の出力の読み取りは、出力の例を使ったテストで確かめた。Linux での実行は `targets.yml` が最初になる。
