# GD46: 時計を読むループのように、重い処理を関数値の中だけで呼ぶループがプリエンプトされず、`--backend fast` と `tsuzuri test` でほかの `tzroutine` がループの終わりまで待たされる

| 項目 | 内容 |
| --- | --- |
| ID | GD46 |
| 分類 | 不具合（`tzroutine` のプリエンプション。ループの検査の入れ漏れ） |
| 優先度 | P2（計算の結果は正しい。P と同じ数の `tzroutine` がこの形のループを続けると、`--backend fast` と `tsuzuri test` では、ほかの `tzroutine` がまったく走らない。ループがその `tzroutine` を待っていれば、プログラムは終わらない。既定の実行ファイルは信号で止まるので、測った範囲では、P が 10 個のとき 0.03〜0.7 秒、1 個のとき最大 5.9 秒の遅れで済んだ。ただし、この遅れに決まった上限はない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | TZ10・PR36 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（`src/llvm_preempt.rs` の規則を読んで見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様が約束する検査を足す。値・評価順序・所有権は変わらない） |
| 影響 | `tzroutine` を起動する native のプログラム。`--backend fast`、`tsuzuri test`、`-O0`、`-O3` と、C のプログラムから呼ぶ `--emit object`・`shared` で確かめた。`tsuzuri bench`・Windows・`--emit bitcode` も、仕様では検査だけなので `--backend fast` と同じになる【推定】。Linux は確かめていない。WebAssembly は、仕様のとおりプリエンプトしない |
| 主な影響ファイル | `src/llvm_preempt.rs`（`with_preemption_checks_for`、`classify` に渡す表、先頭の説明、単体テスト）, `tests/preemption.rs`, `tests/fast_backend.mjs`, `docs/architecture/03-frontend-and-types.md`, `docs/language/04-computation-and-concurrency.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）: P と同じ数の `tzroutine` が、合図か時間切れを待って時計を読み続けます。その間に、合図を出す `tzroutine` が走り始めるまでの時間を測ります。

```text
def now :: unit -> i64 = \() ->
    let! reading = Time.mono ()
    Result.get reading / 1000000

// `stop` が true になるか、時刻が `limit` を過ぎるまで待つ
def wait :: ref Atomic<bool> -> i64 -> unit = \stop limit ->
    while not (Atomic.load stop) && now () < limit do ()

// P と同じ数の tzroutine が待つ間に、もう 1 つの tzroutine が走り始めるまでの時間（ミリ秒）
def delay :: unit -> i64 = \() ->
    let stop = Arc.new (Atomic.create false)
    let ran: Channel<i64> = Channel.make 1
    let start = now ()
    for _ in 0 ..< Routine.max_procs () do
        let mine = Arc.share (ref stop)
        tzroutine { wait (Arc.get (ref mine)) (start + 5000) }
    let told = Channel.share (ref ran)
    tzroutine {
        Channel.send (ref told) (now () - start)
        Atomic.store (Arc.get (ref stop)) true
    }
    Maybe.or (-1) (Channel.recv (ref ran))

def main :: unit -> i32 = \() ->
    do! IO.puts $"{delay ()} ms"
    0

test "delay" = assert (delay () < 2500)
```

- 実際の結果（ミリ秒。ほかの処理で混んだマシンで測った）: `--backend fast` では、`wait` が時間切れで終わるまで、合図の `tzroutine` は走りません。

| 経路 | `TSUZURI_MAXPROCS=1` | `TSUZURI_MAXPROCS=2` | 指定なし（P は 10 個） |
| --- | --- | --- | --- |
| `--backend fast`（4 回ずつ） | 5,000〜5,014 | 5,000〜5,007 | 5,000 |
| `-O3`（既定。10〜14 回ずつ） | 508〜5,016 | 34〜332 | 31〜79 |
| `-O0`（10 回ずつ） | 43〜237 | 29〜135 | 24〜66 |
| 対照: `wait` の `do ()` を `do Routine.yield ()` に変える。`--backend fast` と `-O3`（5 回ずつ） | 0〜17 | – | 0〜1 |
| 「進め方」1 の修正を当てた複製。`--backend fast`（5 回ずつ） | 14〜20 | 11〜18 | 25〜40 |
| 同じ複製の `-O3`（10 回ずつ）と `-O0`（5 回ずつ） | 10〜21 | 10〜25 | 12〜33 |

  `tsuzuri test Main.tz` は、`TSUZURI_MAXPROCS=1` でも指定なしでも、`-O3` でも `not ok 1 - Main delay` になります（9 回中 9 回）。修正を当てた複製では `ok` です（9 回中 9 回）。
  `delay` を `export def` から呼び、`--emit object` か `shared` で C のプログラムにリンクすると、`--backend fast` と同じ 5,000〜5,040 ms です（修正を当てた複製では 10〜65 ms）。
  合図を読まず、時計だけを読むループ（`while now () < limit do ()`）では、P が 10 個の `-O3` でも 108〜706 ms でした（6 回。修正を当てた複製では 29〜55 ms）。
  `wait` の条件から時間切れを外すと（`while not (Atomic.load stop) do { let _t = now (); () }`）、`--backend fast` のプログラムは 10 秒待っても終わりません（3 回中 3 回）。`-O3` でも、`TSUZURI_MAXPROCS=1` では 285〜5,893 ms かかりました（6 回）。

- 期待する結果と根拠: どの経路でも、対照と同じように、合図の `tzroutine` は数十ミリ秒のうちに走るはずです。`docs/language/04-computation-and-concurrency.md` の「tzroutine」の「プリエンプション（TZ10）」は、次のように書いています。
  - 「検査（Phase 1、ネイティブのすべてのターゲット）: （中略）重い呼び出し（ランタイム・C ライブラリ・`extern` 関数・再帰する関数、またはそれらを呼ぶ関数）を含むループの後ろへの分岐で求めを読みます」。`Time.mono` は、ランタイムの `tsuzuri_os_clock` を呼びます。
  - 検査を入れないのは「呼び出しのないループ、インライン展開で消える関数・クロージャだけを呼ぶループ、確保だけを呼ぶループ」です。時計のクロージャはインライン展開で消えますが、`tsuzuri_os_clock` の呼び出しは残るので、どれにも当たりません。

- 原因（行番号は HEAD `53d32133` のもの）: `tsuzuri build Main.tz -O0 --emit llvm -o main.ll` の IR に、`call void @tz.preempt.poll()` は 1 つもありません。

  1. `IO` のアクションは関数値を持つレコードで、`let!` は `IO.run`（`std/IO.tc` の 32 行）を通してその関数値を呼びます。`src/llvm_preempt.rs` の `callee`（234 行）は、ポインターを通る呼び出しをすべて `Callee::Light` とします（244 行）。そのため、`now` も `wait` も重い関数に数えられず、`with_preemption_checks_for`（583 行）は `wait` のループを対象から外します。
  2. `callee` の説明は、クロージャが LLVM のインライン展開で直接の呼び出しになることを前提にしています。しかし、検査を入れるのはその前の IR なので、展開の後に残る `tsuzuri_os_clock` の呼び出しは見えません。
  3. TZ10 は、軽い呼び出しだけのループを Phase 2 の信号が止めると決めました。`--backend fast` と `tsuzuri test` に信号はありません。信号がある実行ファイルでも、ハンドラーの `tzr_async_stop`（`src/runtime/tzroutine.c` の 3213 行）は、PC が生成コードの外にあると何もせずに戻ります。`-O3` の `wait` のループは、1 周に約 370 命令を実行し、そのうち信号で止まる生成コードは 23 命令です。信号がそこに当たるまで、ループは続きます。

- 同じ原因のほかの形: `Main.tz` の `wait` を、次の `by_...` に置き換えます（`by_builder` は、`tzroutine { do! by_builder mine (start + 5000) }` で呼ぶ）。

```text
def now :: unit -> i64 = \() ->
    let! reading = Time.mono ()
    Result.get reading / 1000000

// 条件を関数値で受け取る
def until :: (unit -> bool) -> unit = \done ->
    while not (done ()) do ()

def by_callback :: ref Atomic<bool> -> i64 -> unit = \stop limit ->
    until (\() -> Atomic.load stop || now () >= limit)

// `IO { }` の中のループ
def by_builder :: Arc<Atomic<bool>> -> i64 -> IO<unit> = \stop limit ->
    IO {
        while not (Atomic.load (Arc.get (ref stop))) && now () < limit do
            let! _t = Time.mono ()
            return ()
    }

// 再帰する関数を値で渡す。`fib 1` は再帰しないので、`fib` の中の検査も通らない
def rec fib :: i64 -> i64 = \n -> if n < 2 then n else fib (n - 1) + fib (n - 2)

def poll :: (i64 -> i64) -> ref Atomic<bool> -> unit = \f stop ->
    while not (Atomic.load stop) && f 1 == 1 do ()

def by_recursion :: ref Atomic<bool> -> i64 -> unit = \stop _limit -> poll fib stop
```

| 形（`TSUZURI_MAXPROCS=1`、ミリ秒） | `--backend fast` | `-O3`（6 回） | 修正を当てた複製の `--backend fast` と `-O3`（3 回ずつ） |
| --- | --- | --- | --- |
| `by_callback` | 5,001・5,034 | 53〜4,578 | 11〜23 |
| `by_builder` | 5,000〜5,028 | 46〜1,388 | 11〜24 |
| `now` の `Time.mono` を `Time.unix` に変える | 5,000・5,001 | 235〜1,249 | 13〜25 |
| `by_recursion` | 10 秒で終わらない（3 回中 3 回） | 12〜22 | 11〜35 |

  `Seq.unfold` に渡す関数の中で時計を読み、`for` で回すループも同じです（`--backend fast` で 5,009 ms、`-O3` で 434・1,970 ms。修正を当てた複製では 13〜21 ms）。
  `Random.next_u64` と `Env.var` をくり返すループでは、`--backend fast` でも 11〜227 ms でした（4 回ずつ）。ランタイムがブロッキング呼び出しとして P を手放すからです。
  `tsuzuri test` では、ループの中に `now () - start` のような整数の加減算があると、オーバーフローを報告する関数が重い呼び出しとみなされて検査が入るので、この欠陥は起きません。

- 見つけ方: 検査を入れる規則を読み、実行して確かめました。モデルは使っていないので、付録はありません。

## 進め方

1. `src/llvm_preempt.rs` の `with_preemption_checks_for` で、関数値のアダプター `@tz.apply.<名前>.<番号>` にも検査を入れます。関数値の呼び出しは、`IO` のアクションも含めて、必ずアダプターを通ります。
   - 対象: 名前が `tz.apply.` で始まり、`reachable` に含まれ、次の数え方で重い関数。`tz.apply.$once.` で始まるもの（`tzroutine { }` の本体）は、1 回しか走らないので除きます。
   - 数え方: `unreachable` で終わるブロックの中の呼び出しを除いた表を作り（`-g` では行が `unreachable, !dbg …` になる）、`classify` をもう 1 回呼びます。除かないと、`tsuzuri run` と `--trap-info` のビルドで、`@tz.trap.report`（トラップの位置を報告する関数）を呼ぶラムダが、すべて重くなります。`\x -> x % 3 == 1` や `\x -> xs[x]` もこれに当たり、手順 3 の表のとおり遅くなります。
   - 場所: 各ブロックで、この数え方で重い関数への最初の呼び出しの前。入口の検査を持つ関数（628〜629 行の `entry` が真になる関数）への呼び出しは数えません。`check_sites` に、`heavy` が常に偽、`recursive` がこの判定、`entry` が偽の `Rules` を渡すと、この場所が返ります。
   - `callee`・`heavies` と、ソースの関数に検査を入れる規則は変えません。

   関数値を通して重い処理に届く呼び出しでは、最後に通るアダプターから先が直接の呼び出しだけになります。そのアダプターは重い関数に数えられるので、必ず検査があります。軽いラムダのアダプターには検査が入りません。

   次の 2 つの案は採りません。
   - `callee` でポインターの呼び出しをすべて重いとみなす案: 軽いラムダを呼ぶ `Array.filter` のループにも検査が入ります。TZ10 は、検査で `Array.filter` のインライン展開が止まり、32 % 遅くなったことを測っています。
   - `IO.run` の中の呼び出しだけを重いとみなす案: `by_callback`・`by_builder`・`by_recursion` のループは、`IO.run` でない関数値を呼ぶので直りません。

2. 回帰テストを足します。1 つ目と 2 つ目は、修正を当てた複製で通りました。今ある `preemption::`・`tzroutine::`・`dyn_dispatch::` のテストと、`tests/tzroutine.mjs`・`tests/fast_backend.mjs` も通りました。
   - `src/llvm_preempt.rs` の単体テスト: ランタイムの関数に届くアダプターと、再帰する関数を呼ぶアダプターに検査が 1 つずつ入ること。軽い関数を呼ぶアダプター、`$once` のアダプター、入口の検査を持つ関数を呼ぶアダプター、重い呼び出しが `unreachable` で終わるブロックにしかない関数を呼ぶアダプターには入らないこと。
   - `tests/preemption.rs`: 関数値を受け取ってループの中で呼ぶ関数に、`extern` の関数を呼ぶ `tick`・`fib`・`square` を渡すプログラムで、`@tz.apply.Main.tick.0` と `@tz.apply.Main.fib.0` に検査が 1 つずつあり、`@tz.apply.Main.square.0` にはないことを確かめる。
   - `tests/fast_backend.mjs`: 時間切れを外した `wait` と `by_recursion` を、`--backend fast`、`TSUZURI_MAXPROCS=1` で実行し、10 秒以内に終わることを確かめる。時間の長さを比べるテストにはしない。

3. 性能への影響を確かめます。修正を当てた複製の `-O3` で測った値は次のとおりです（3〜5 回の平均。サイクル数には数 % のばらつきがある。最後の行だけは、出力した LLVM IR に検査を足して測った）。

   | プログラム（`tzroutine` の中で実行する） | 命令数 | サイクル数 |
   | --- | --- | --- |
   | `benchmarks/tzroutine`（6 つの計算の合計） | 0 % | −1 % |
   | `Time.mono` を 20,000,000 回読む | +0.5 % | −3 % |
   | 1,000 要素の `Array.map` に、値で選んだ `\x -> fib (x % 3)` を渡し、20,000 回くり返す（ごく小さい重い関数） | +30 % | 0 % |
   | `--trap-info`: 1,000 要素の `Array.filter (\x -> x % 3 == 1)`、`Array.map (\x -> x / 3 + 1)`、`Array.map (\x -> xs[x])` を 200,000 回 | どれも 0 % | −4〜0 % |
   | 同じ 3 つで、`unreachable` で終わるブロックの呼び出しも数えた場合 | +18 %・+53 %・+18 % | +25 %・+77 %・+25 % |

   `benchmarks/tzroutine` の `-O3` の IR で検査が増えるのは、時計と `IO.puts` のアダプターの 2 つだけで、6 つの計算には入りません。ベクトル化されたループ（`vector.body`）の数は 32 個のままです。

4. 文書を直し、`node scripts/gen-docs.mjs` を実行します。
   - `docs/language/04-computation-and-concurrency.md` の「tzroutine」と `docs/architecture/03-frontend-and-types.md` の「tzroutine のランタイム（TZ01）」: 検査の場所に、関数値を通して呼ばれる重い関数の手前を足す（トラップの報告は数えないことも書く）。「ポインターの呼び出しは軽い」は、ループの判定の説明として残す。
   - `src/llvm_preempt.rs` の先頭の説明と、`tsuzuri-docs` の tzroutine のページの「プリエンプションと境界計装の局所化」にも、同じ場所を足す。

## 受け入れ条件

- [ ] `Main.tz` を `--backend fast` でビルドし、`TSUZURI_MAXPROCS=1` と指定なしで 5 回ずつ実行すると、どれも 1,000 ms 未満になる（HEAD `53d32133` では 5,000 ms）。`-O3` でビルドし、`TSUZURI_MAXPROCS=1` で 10 回実行しても、どれも 1,000 ms 未満になる。
- [ ] `tsuzuri test Main.tz` が、`TSUZURI_MAXPROCS=1` と指定なしで `ok 1 - Main delay` になる。
- [ ] 「同じ原因のほかの形」の表の 4 つの形が、`--backend fast`、`TSUZURI_MAXPROCS=1` で 1,000 ms 未満になる。
- [ ] `by_recursion` の形の `-O0 --emit llvm` の IR で、`@tz.apply.Main.fib.0` に `call void @tz.preempt.poll()` が 1 つある。`fib` の代わりに `def square :: i64 -> i64 = \n -> n * n` を渡すと、`@tz.apply.Main.square.0` にはない。
- [ ] 軽い関数値の速さを保つ: `fib` の代わりに `def third :: i64 -> i64 = \n -> 7 / (n + 2)` を渡し、`-O0 --trap-info --emit llvm` でビルドすると、`@tz.apply.Main.third.0` に `@tz.preempt.poll` の呼び出しがない。
- [ ] `fib` と `square` を渡した 2 つのプログラムと `Main.tz` の `-O0 --emit llvm` の IR で、`@tz.fn.*` の関数の本体が、修正の前後で 1 バイトも変わらない。
- [ ] `tzroutine` を起動しないプログラム（`benchmarks/apps/Main.tz`）の `-O0 --emit llvm` の出力が、修正の前後で 1 バイトも変わらない。
- [ ] `cargo test --locked --lib preempt::`、`cargo nextest run --locked --test suite_concurrency preemption::`、`node tests/fast_backend.mjs target/debug/tsuzuri`、`node tests/tzroutine.mjs target/debug/tsuzuri` が通る。`a_loop_that_only_allocates_is_not_checked` と `a_loop_that_vectorizes_without_tzroutines_still_vectorizes_with_them` は変えない。
- [ ] `node benchmarks/run-tzroutine.mjs <直した版> --baseline <前の版>` を、ほかの処理が動いていないマシンで実行すると、どの計算も、時間の中央値の増加が 3 % 以下である（TZ10 の S3 の取り決め）。

## 対象外

- 大きい配列の複製や長い文字列の処理をくり返すループ（GC21）。補間のような、重い呼び出しのないランタイムの IR の関数をくり返すラムダも、そちらで扱う。
- 関数値を通る再帰（GB21）。
- `Seq.unfold`・`Seq.map` などに渡す関数が、`fib` のような重い関数を直接呼ぶ形。コールグラフ（PR36）がその関数を `tzroutine` から届かないとみなすので、`reachable` に含まれず、この修正だけでは検査が入らない（修正を当てた複製の `--backend fast` で、`fib 1` を呼ぶ形が 6 秒待っても終わらなかった）。GB04 も直すと検査が入る【推定】。
- 関数値を呼ばずに捨てるときの、環境の解放だけが重いループ（`Drop` の実装が `fib` を呼ぶ値を `Arc` に入れて捕捉した関数値を、1 周ごとに作って捨てる形）。解放はアダプターでなく `@tz.env.drop.*` を通るので、この修正の後も、`--backend fast` では終わらない（2 回中 2 回、6 秒待った）。`-O3` では 30〜745 ms で走った。
- GC21 と GB21 も `src/llvm_preempt.rs` と同じ段落の文書を変える。互いに依存しないので、1 つずつマージする。優先度の高い GC21 を先にし、`Rules` に項目が増えていれば、アダプターでは常に偽にする。
- `--backend fast` と `tsuzuri test` に、信号によるプリエンプションを足すこと。仕様は、これらを「検査だけです」と書いている。
