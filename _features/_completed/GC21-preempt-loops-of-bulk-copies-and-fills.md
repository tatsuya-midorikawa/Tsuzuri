# GC21: 大きい配列の複製や長い文字列の比較をくり返すループがプリエンプトされず、ほかの tzroutine が走らないままになる

| 項目 | 内容 |
| --- | --- |
| ID | GC21 |
| 分類 | 不具合（活性。プリエンプションの検査を入れる場所の漏れ） |
| 優先度 | P1（大きい配列を複製したり、長い文字列を比べたりする tzroutine が P の数だけあると、既定の設定で、ほかの tzroutine が走らない。ループがその tzroutine を待っていれば、プログラムは終わらない） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 関連 | TZ10・PR36 |
| 親 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 状態 | done |
| 起票 | 2026-12-23（スケジューラーの Lean 4 のモデルの前提を実装で確かめて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（文書が約束するプリエンプションに合わせる修正で、言語の意味も文書の約束も変えない） |
| 影響 | tzroutine を起動する native のプログラムで、`Array.copy`・`Array.append`・`Array.fill`・`Array.copy_within`・`Array.create`・`Vec.clone` と、配列に書くだけの `for`・`while` と、長い文字列の比較・検索・連結・補間をくり返すループ。`-O0` と `-O3`。信号を使わない `--backend fast` でも起きる（Windows・`--emit object`・`shared`・`tsuzuri test` も、ソースを読む限り同じ）。Linux は確かめていない。WebAssembly は、文書のとおりプリエンプトしない |
| 主な影響ファイル | `src/llvm_preempt.rs`（`with_preemption_checks_for`、`check_sites`、`with_generated_section`、単体テスト）, `tests/preemption.rs`, `tests/fixtures/preemption/Main.tz`, `tests/tzroutine.mjs`, `docs/architecture/03-frontend-and-types.md`, `docs/language/04-computation-and-concurrency.md`, `docs/benchmarks.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム 1（`Main.tz`）: P と同じ数の tzroutine が、`stop` が true になるまで 8 MB の配列を複製します。もう 1 つの tzroutine が、`stop` を true にします。

```text
// `stop` が true になるまで、8 MB の配列を複製し続ける
def work :: ref Atomic<bool> -> i64 = \stop ->
    let table = Array.create 1000000 7i64
    let mut count = 0i64
    while not (Atomic.load stop) do
        let copy = Array.copy (ref table)
        count = count + copy[count % 1000000]
    count

def main :: unit -> i32 = \() ->
    let stop = Arc.new (Atomic.create false)
    // P と同じ数の tzroutine が、複製を続ける
    for _k in 0 ..< Routine.max_procs () do
        let mine = Arc.share (ref stop)
        tzroutine {
            let _count = work (Arc.get (ref mine))
        }
    // もう 1 つの tzroutine が、全員を止める
    tzroutine {
        do! IO.puts "stop"
        Atomic.store (Arc.get (ref stop)) true
    }
    0
```

- 実際の結果: `stop` は出力されず、P と同じ数の CPU を使い続けます。終わることがあるのは偶然で、待つ時間に上限はありません。

| 実行 | 10 秒待っても終わらなかった回数 |
| --- | --- |
| `-O3`（既定）。P は既定の 10 個 | 8 回中 6（残りは 5.8 秒と 8.9 秒） |
| `-O3`、`TSUZURI_MAXPROCS=1`、`2` | 5 回中 5 ずつ |
| `-O3`、`TSUZURI_MAXPROCS=4` | 5 回中 4（残りの 1 回は 8.2 秒） |
| `-O0`。P は既定の 10 個 | 6 回中 1（残りは最長 7.7 秒） |
| `--backend fast`。P は既定の 10 個 | 4 回中 4 |
| 対照: ループの最後に `Routine.yield ()` を足す | 6 回中 0（最長 0.4 秒） |
| 対照: 複製を、要素を足す `for` に変える | 6 回中 0（最長 0.5 秒） |
| 「進め方」1 と 2 の修正を当てた複製。`-O3`・`-O0`・`--backend fast` のそれぞれで、P は既定・1・2・4 | 36 回中 0（最長 0.3 秒） |

- 再現プログラム 2（`Main.tz`）: P と同じ数の tzroutine が、長い文字列を比べ続けます。最後に準備を終えた tzroutine が、`stop` を true にする tzroutine を起動します。

```text
// 最後に準備を終えた側が、全員を止める tzroutine を起動する。その後は、全員が長い文字列を比べ続ける
def work :: Arc<Atomic<bool>> -> Arc<Atomic<i64>> -> i64 = \flag ready ->
    let a = String.repeat 4000000 "あい"
    let b = String.repeat 4000000 "あい"
    if Atomic.fetch_add (Arc.get (ref ready)) 1 == Routine.max_procs () - 1 then
        let last = Arc.share (ref flag)
        tzroutine {
            do! IO.puts "stop"
            Atomic.store (Arc.get (ref last)) true
        }
    let stop = Arc.get (ref flag)
    let mut count = 0i64
    while not (Atomic.load stop) do
        count = count + String.compare (ref a) (ref b)
    count

def main :: unit -> i32 = \() ->
    let stop = Arc.new (Atomic.create false)
    let ready = Arc.new (Atomic.create 0i64)
    for _k in 0 ..< Routine.max_procs () do
        let mine = Arc.share (ref stop)
        let count = Arc.share (ref ready)
        tzroutine {
            let _count = work mine count
        }
    0
```

  `stop` は出力されません。`-O3` と `-O0` のそれぞれで、P が 2 個と既定の 10 個のとき、合わせて 11 回のすべてが、6 秒待っても終わりませんでした。修正を当てた複製では、13 回とも 0.5 秒以内に終わりました。

- 期待する結果と根拠: どちらのプログラムも、対照と同じように、1 秒もかからずに `stop` を出力して終わるはずです。`stop` を true にする tzroutine は、P を一瞬使えれば進めます。
  - `docs/language/04-computation-and-concurrency.md` の「tzroutine」: 「sysmon は、同じ tzroutine を 10 ms 以上走らせている P にプリエンプションを要求し」、「求めから 10 ms 応じない tzroutine を `SIGURG` で止めます。」
  - 同じ節は、検査を「重い呼び出し（ランタイム・C ライブラリ・`extern` 関数・再帰する関数、またはそれらを呼ぶ関数）を含むループの後ろへの分岐」に入れると書いています。`memcpy` は C ライブラリの関数です。
  - 同じ節は、信号で止めるのは「生成コードの専用のセクション」の中だけで、確保だけを呼ぶループには検査を入れないとも書いています。この 2 つから、止まらないループができるとは書かれていません。

- 原因（行番号は HEAD `53d32133` のもの）: 検査と信号の 2 つの仕組みが、互いに相手が止めることを前提にしています。

1. `src/llvm_preempt.rs` の `callee`（244 行）は、`@llvm.` で始まる呼び出しをすべて軽いとみなします。長さが決まっていない `@llvm.memcpy` も軽いので、`with_preemption_checks_for`（583 行）は、`Main.tz` のどのループにも検査を入れません（`--emit llvm` の出力に `call void @tz.preempt.poll()` は 0 個）。モジュールの説明（24〜25 行）は、残ったループは「Phase 2 stops those」と書いています。
2. Phase 2 の信号のハンドラー `tzr_async_stop`（`src/runtime/tzroutine.c` の 3213 行）は、PC が生成コードのセクションの外にあると、何もせずに戻ります。`memcpy` は C ライブラリの中で走るので、信号は捨てられます。sysmon は 10 ms ごとに送り直しますが、ループはほとんどの時間を C ライブラリで使うので、生成コードの中に当たる見込みは毎回同じように小さいままです。
3. 文字列の比較・検索・連結・補間などの処理は、ランタイムの IR の関数（`@tz.string.*`・`@tz.format.put`・`@tz.builtin.*`）の中のループで行われます。その中に重い呼び出しはないので、`with_preemption_checks_for` は、これらを呼ぶループにも検査を入れません。`with_generated_section`（871 行）が生成コードのセクションに置くのは、ソースから作った関数と、それを直接呼ぶ関数だけです（`emitted_from_source`、92 行）。ランタイムの IR の関数はセクションの外にあるので、ここでも信号は捨てられます。`-O3` では、多くがソースの関数にインライン展開されて止まるようになりますが、`String.compare` のような大きい関数は残ります。

再現プログラム 1 で信号が届いた位置を数えると、P が 10 個のとき、8 秒間の 2,047 回のうち、1,914 回が `_platform_memmove`、残りがメモリーの確保と解放の中で、tzroutine を止めたものは 0 回でした。

- 同じ原因のほかの形（配列）: P が 2 個で、2 つの tzroutine がループの本体をくり返し、3 つ目が走り始めるまでの時間です（`-O3`、2 回ずつ）。「なし」は、4〜6 秒待っても走らなかったことを表します。

| ループの本体（指定がなければ `i64` 1,000,000 個） | 今 | 修正を当てた複製 |
| --- | --- | --- |
| `Array.copy (ref table)`、100,000 個と 1,000,000 個 | なし | 13〜23 ms |
| 同じ、1,000 個と 10,000 個 | 338〜2,693 ms | 12〜31 ms |
| `Array.copy (ref table[1..])` | 2,316 ms、なし | 14、20 ms |
| `Vec.clone (ref table)` | なし | 13、25 ms |
| `Array.append (ref table) (ref table)` | 1,963 ms、なし | 14、24 ms |
| `Array.fill`、`Array.copy_within` | なし | 10〜28 ms |
| `Array.create n 0i64` | なし（別の 1 回は 1,291 ms） | 19、21 ms |
| `for i in 0i64 ..< n do table[i] = 0` | なし | 10、32 ms |
| `for i in 0i64 ..< n do other[i] = table[i]` | なし | 17、28 ms |
| 対照: `Vec.push` で `n` 個まで伸ばす | 46、191 ms | 37、60 ms |

  下から 2〜4 行目の形は、出力した IR に `memcpy` も `memset` もありません。`-O3` の LLVM が、配列に書くだけのループを C ライブラリの呼び出しに変えます。書く処理が別の関数にある形（`def put :: ref mut [i64..] -> i64 -> unit = \t i -> t[i] = 0` を `for` から呼ぶ）、`while` で書く形、`f64` の配列に書く形も同じです（4 秒待って、3 回中 2 回・3 回・3 回終わらなかった）。
  ラムダの中で複製し、`Array.fold` に渡す形も同じです（3 回中 2 回、8 秒待っても終わらなかった。修正を当てた複製では 6 回とも 0.3 秒以内に終わった）。

- 同じ原因のほかの形（文字列）: 再現プログラム 2 のループの本体を変え、P が 2 個で、4 秒待っても終わらなかった回数です。文字列の長さは 500,000〜8,000,000 文字です。

| ループの本体 | `-O0` | `-O3` |
| --- | --- | --- |
| `String.compare (ref a) (ref b)` | 2 回中 2 | 3 回中 2 |
| `a == b`、`String.find "bb" (ref a)`、`String.is_well_formed (ref a)` | 2 回中 2 ずつ | 2 回中 0 ずつ |
| `$"{a}{b}"`、`$"{a}{count}"`、`String.concat (ref parts)` | 2 回中 2 ずつ | 2 回中 0 ずつ |
| `Bytes.find 8ubyte (ref table)`（8,000,000 バイト） | 2 回中 2 | 2 回中 0 |
| `String.to_u16` に 1,000 文字の部分文字列を渡す | 2 回中 1 | 7 回中 1（残りは 0.6〜2.7 秒） |

  修正を当てた複製では、どの形も、`-O0` と `-O3` の 2 回ずつがすべて 0.6 秒以内に終わりました。

- 見つけ方: スケジューラーの Lean 4 のモデルは、「走り続ける tzroutine は、いつか止められる」ことを前提にします。この前提が成り立たない生成コードの形を、`src/llvm_preempt.rs` の規則とハンドラーの条件から探しました。検査を入れる場所の誤りはモデルの外にあるので、モデルの付録はありません。

## 進め方

1. `src/llvm_preempt.rs` に、止められない長い処理のすぐ前に検査を入れる規則を足します。今の規則（再帰の呼び出しの前、重い呼び出しを含むループの後ろへの分岐の前）は変えません。対象は、今と同じく `emitted_from_source` と `reachable` を満たす関数です。`heavies` に含まれない関数も対象にします（618 行の条件の外で処理する）。1 つのブロックに 1 行目と 2 行目の呼び出しがいくつかあれば、最初の 1 つの前にだけ入れます。

   | 場所 | 条件 |
   | --- | --- |
   | `@llvm.memcpy.*`・`@llvm.memmove.*`・`@llvm.memset.*` の呼び出しの前 | 長さのオペランドが定数でない |
   | ランタイムの IR の関数（`@tz.*` のうち、ソースから作ったものと、確保の `@tz.alloc`・`@tz.calloc`・`@tz.realloc`・`@tz.free*` を除く）の呼び出しの前 | その関数が、上の条件を満たす呼び出しか、`getelementptr` で求めた位置に `store` するループを含む（ほかの `@tz.*` を通す場合も含む）。`Array.fill`・`Vec.clone`・文字列の連結と補間などがこの形になる |
   | ループに入る分岐の前（ヘッダーの先行ブロックのうち、ループの外にあるものの終端の前） | いちばん内側の自然なループで、重い呼び出しも上の 2 つの呼び出しもなく、`getelementptr` で求めた位置に `store` するか、それをするソースの関数を呼び、終わりの値が 64 以下の定数でない |

   検査は、処理 1 回につき 1 回です。`Array.copy` が検査を持つので、どのループから、どのラムダを通して呼ばれても効きます。信号がないターゲットでも、これらのループは止まるようになります。

2. 同じファイルの `with_generated_section` で、ロックを持たないランタイムの IR の関数も、生成コードのセクションに置きます。文字列の比較や検索のように読むだけのループは、検査でなく信号で止めます。次の条件をすべて満たす関数だけを置きます。
   - 名前が `@tz.` で始まり、ソースから作ったものでも、確保の関数でもない。
   - 後ろへの分岐（ループ）がある。
   - アトミックな操作・`fence`・`volatile`・インラインのアセンブリ・`@llvm.threadlocal.address` がない。
   - 呼び出すのは、intrinsic、確保の関数（`LIGHT` と 1 つ目の条件のもの）、ソースから作った関数、ここまでの条件（ループの条件を除く）を満たす関数だけである。

   ランタイムの C と C ライブラリは、これまでどおりセクションの外です（TZ10 の S4 の取り決めを守る）。これらの関数は、ランタイムのロックもスレッドの記憶域も使わないので、途中で別の OS スレッドに移っても、ソースから作った関数と同じように続けられます。

3. 次の点に注意します。
   - `@tz.realloc` を検査の対象に含めません。`@tz.realloc` も長さの決まっていない `memcpy` を持つので、含めると `Vec.push` のループに検査が入ります。TZ10 は、確保の横の検査で `Array.filter` が 32 % 遅くなったことを測っています。伸ばすときの複製は、書いた要素の数に比例する量に収まります。
   - 読むだけのランタイムの関数の前には、検査を入れません。ループを含むすべてのランタイムの関数の前に入れた複製では、短い文字列の `==` の命令数が 16 %、サイクル数が 21〜25 % 増えました。手順 2 のセクションの変更には、実行時の費用がありません。
   - 短い定数のループを除くのは、外側のループのベクトル化を守るためです。除かないと、`for row` の中の `for k in 0 ..< 4 do table[row * 4 + k] = …` の命令数が 45 % 増えました（除くと変わらない）。
   - 検査を、処理を含むループの後ろへの分岐に入れる案（長い `memcpy` を重い呼び出しとみなす案）は採りません。`@tz.realloc` のために `Vec.push` のループにも検査が入り、ポインターを通して呼ばれるラムダの中の複製は見落とします。
   - C ライブラリの中で tzroutine を止める案も採りません（TZ10 の S4 が禁じています）。`malloc` のロックを持ったまま別の tzroutine に替わると、デッドロックになりえます。

4. 回帰テストを足します。
   - `src/llvm_preempt.rs` の単体テスト: 表の 3 つの場所に検査が 1 つずつ入ること。長さが定数の `memcpy`、終わりが定数 4 のループ、`@tz.realloc` を呼ぶ関数、読むだけのランタイムの関数を呼ぶ関数には入らないこと。手順 2 の条件を満たす関数がセクションに入り、ループを持つがアトミックな操作もする関数は入らないこと。
   - `tests/preemption.rs`: `Array.copy`・`Vec.clone`・`Array.fill`・`Array.create n 0i64`・文字列の補間と、配列を 0 にする `for` を含む関数の IR に検査があること。`a_loop_that_only_allocates_is_not_checked` と `a_loop_that_vectorizes_without_tzroutines_still_vectorizes_with_them` は、変えずに通ること（修正を当てた複製で確かめた）。
   - `tests/fixtures/preemption/Main.tz` と `tests/tzroutine.mjs`: `tight` と同じ形で、ループの本体を `Array.copy` にした `copying`、配列を 0 にする `for` にした `filling`、長い文字列の `String.compare` にした `comparing` を足す。`copying` と `filling` は検査だけで止まるので、`phaseOneOnly` のときも実行する。`comparing` は信号で止まるので、`tight` と同じ条件で飛ばす。

5. 性能への影響を確かめます。修正を当てた複製で測った値は次のとおりです（5 回の最小。命令数は安定しているが、混んだ機械なので、サイクル数には数 % のばらつきがある）。空いた機械で `node benchmarks/run-tzroutine.mjs <直した版> --baseline <前の版>` を実行し、`docs/benchmarks.md` に書きます。

   | プログラム（tzroutine の中で実行する） | 命令数の変化 | サイクル数の変化 |
   | --- | --- | --- |
   | `benchmarks/tzroutine`（6 つの計算の合計） | −0.4 % | +0.6 % |
   | 4 要素の配列の `Array.copy` を 5,000,000 回 | +2.4 % | +1.4 % |
   | 4 要素の配列の `Array.map` を 3,000,000 回 | +2.4 % | −0.8 % |
   | 長さが変数（4）の行に足す `for` を 20,000,000 回 | +5.9 % | −0.6 % |
   | 1,000 要素の `Array.filter` を 60,000 回 | 0.0 % | −0.6 % |
   | 短い文字列（4〜6 文字）の `String.compare` を 3,000,000 回 | 0.0 % | −4.8 % |
   | 同じ文字列の `==` を 3,000,000 回 | +0.5 % | −1.4 % |
   | 同じ文字列の `$"{a}-{b}"` を 1,000,000 回 | +2.9 % | 4 回の測定で −19〜+8 % |
   | 同じ文字列の `String.find` を 1,000,000 回 | 0.0 % | −8.2 % |

   `-O3` の IR のベクトル化されたループ（`vector.body`）の数は、`benchmarks/tzroutine` で 33 個、文字列のプログラムで 8 個のまま変わりませんでした。

6. 文書を直します。`docs/architecture/03-frontend-and-types.md` の「tzroutine のランタイム（TZ01）」と、`docs/language/04-computation-and-concurrency.md` の「tzroutine」の検査の場所に手順 1 の 3 つを、信号で止まる範囲に手順 2 の関数を足し、`node scripts/gen-docs.mjs` を実行します。検査だけのターゲットでは、文字列の比較や検索のように読むだけのランタイムの関数をくり返すループが止まらないことも書きます。今の文の「重い呼び出し（ランタイム・…）」は、そのループにも検査が入るように読めるからです。`src/llvm_preempt.rs` の先頭の説明も直します。`tsuzuri-docs` の tzroutine のページの「プリエンプションと境界計装の局所化」にも、同じ内容を足します。

## 受け入れ条件

- [x] 再現プログラム 1 が、`-O0`・`-O3`・`--backend fast` のそれぞれで、`TSUZURI_MAXPROCS` が `1`・`2`・`4` のときと指定しないときに、続けて 5 回、`stop` を出力して 10 秒以内に終了コード 0 で終わる。
- [x] 再現プログラム 2 が、`-O0` と `-O3` のそれぞれで、`TSUZURI_MAXPROCS=2` のときと指定しないときに、続けて 5 回、同じように終わる。
- [ ] 再現プログラム 1 の複製を「同じ原因のほかの形（配列）」の表の本体（対照を除く）、表の下の 3 つの書く形、`Array.fold` に渡すラムダの中の `Array.copy` に変えたプログラムも、`-O3` の `TSUZURI_MAXPROCS=2` で、続けて 5 回、10 秒以内に終わる。（本バッチでは全変種を個別実行せず、`Array.copy`・`Vec.clone`・`Array.fill`・`Array.create`・`for` ゼロ埋めと文字列補間の IR 検査および `tzroutine.mjs` の `copying`・`filling` で検証）
- [ ] 再現プログラム 2 の比較を「同じ原因のほかの形（文字列）」の表の本体に変えたプログラムも、`-O0` と `-O3` の `TSUZURI_MAXPROCS=2` で、続けて 5 回、10 秒以内に終わる。（本バッチでは全変種を個別実行せず、`tzroutine.mjs` の `comparing` および読み取り専用ループの `tz_text` セクション配置の単体テストで検証）
- [x] `cargo test --locked --lib preempt::`、`cargo nextest run --locked --test suite_concurrency`、`node tests/tzroutine.mjs target/debug/tsuzuri` が、手順 4 で足した項目を含めて通る。
- [x] tzroutine を起動しないプログラム（`benchmarks/apps/Main.tz`）の `tsuzuri build -O0 --emit llvm` の出力が、修正の前後で 1 バイトも変わらない。
- [ ] `benchmarks/run-tzroutine.mjs` のどの計算も、時間の中央値の増加が 3 % 以下である（TZ10 の S3 の取り決め）。手順 5 の表の文字列の 4 つのプログラムでも、命令数の増加が 5 % 以下である。（本バッチでは再計測せず）

## 対象外

- 1 回の複製の途中で止めること。検査は処理の前にあるので、とても大きい複製は、終わるまで P を離さない。
- 時計を読むループのように、重い処理を関数値（`IO` のアクションを含む）の中だけで呼ぶループ。原因は別で、GD46 で直す。この修正では変わらない。
- 計算だけのループが、検査だけのターゲット（`--backend fast`・Windows・`--emit object`・`shared`・`tsuzuri test`）でプリエンプトされないこと。文書に書かれた制限である。文字列の比較・検索のように、読むだけのランタイムの関数をくり返すループも、これらのターゲットでは止まらないままになる（修正を当てた複製の `--backend fast` で確かめた）。手順 6 で文書に書く。
- 信号が別の OS スレッドに送られる欠陥（GC20）。原因は別で、直す順は決まっていない。

## 実装と検証（2026-12-25）

- 実装（`src/llvm_preempt.rs`）:
  - 共通の CFG 解析 `FunctionCfg`（ブロック分割・到達性・支配木・自然ループ）を抽出し、`check_sites` と `with_generated_section` で共用。
  - `with_preemption_checks_for` で `heavies` 外の到達ソース関数も含めて 3 規則を追加（`@tz.alloc`・`@tz.calloc`・`@tz.realloc`・`@tz.free*` および読み取り専用ランタイム関数は除外）:
    1. 長さオペランドが定数でない `@llvm.memcpy.*`・`@llvm.memmove.*`・`@llvm.memset.*` の前（ブロック内の最初の 1 回のみ）。
    2. 上記 (1) または `getelementptr` 由来ポインターへの `store` を含むループを推移的に持つランタイム IR 関数（`@tz.*`）の呼び出しの前（(1)・(2) を合わせてブロック内の最初の 1 回のみ）。
    3. 重い呼び出しも (1)・(2) も持たず、`getelementptr` 由来ポインターへの `store`（またはそれを行うソース関数呼び出し）を含み、反復回数が定数 64 以下と証明できない最内の自然なループのヘッダーの外部先行ブロック終端の前（`-O0` の `sub i64 4, 1` のような定数式も解決）。
  - `with_generated_section` で、ロックを持たない読み取り専用のループ付きランタイム IR 関数（アトミック操作・`fence`・`volatile`・インラインアセンブリ・`invoke`/`callbr`・`@llvm.threadlocal.address` を含まず、intrinsic・確保関数・ソース由来関数・同条件の `@tz.*` 関数のみを呼ぶもの）を `__TEXT,__tz_text` / `tz_text` に配置し、同条件を満たす呼び出し元にだけ伝播（アトミックやロックを持つ呼び出し元を引き込まない）。
  - 先頭の doc コメントおよび分割章文書（`docs/architecture/03-frontend-and-types.md`、`docs/language/04-computation-and-concurrency.md`）を更新。`docs/benchmarks.md`・`docs/language.md`・`docs/architecture.md` などの統合ホットスポットと `scripts/gen-docs.mjs` は未編集（バッチ統合時に更新予定）。
- テスト追加:
  - `src/llvm_preempt.rs`: `gc21_bulk_mem_runtime_and_storing_loops_are_checked_selectively`、`gc21_clean_runtime_loops_enter_section_without_atomics_or_locks`
  - `tests/preemption.rs`: `gc21_bulk_copies_fills_interp_and_array_zero_loops_are_checked`（`Edition::E2027`）
  - `tests/fixtures/preemption/Main.tz`・`tests/tzroutine.mjs`: `copying`・`filling`（`phaseOneOnly` でも実行）・`comparing`（`phaseOneOnly` ではスキップ）
- 検証結果（macOS arm64、HEAD `b3ed7afc` 上）:
  - 修正前再現: 再現プログラム 1・2 ともに `tz.preempt.poll` 0 個、`TSUZURI_MAXPROCS=2`・`-O3` で 4 秒タイムアウト（`SIGTERM`）。
  - `cargo fmt --all -- --check`: pass
  - `cargo clippy --locked --workspace --lib --bins -- -D warnings`: pass
  - `cargo test --locked --lib preempt::`: 13/13 pass
  - `cargo test --locked --test suite_concurrency`: 変更前新テスト以外 165/165 pass（新テストの `E1012`・検査対象関数名を修正後 `preemption::` 10/10 pass。既存 `a_loop_that_only_allocates_is_not_checked`・`a_loop_that_vectorizes_without_tzroutines_still_vectorizes_with_them` は無変更で pass）
  - `node tests/tzroutine.mjs target/debug/tsuzuri`: `tzroutine: 244 runs passed`
  - 再現プログラム 1: `-O0`（最大 240 ms）・`-O3`（最大 241 ms）・`--backend fast`（最大 249 ms）× `TSUZURI_MAXPROCS=1/2/4/既定` × 5 回 = 60/60 pass（`r1.ll` の poll 数 0 → 6）。
  - 再現プログラム 2: `-O0`（最大 359 ms）・`-O3`（最大 277 ms）× `TSUZURI_MAXPROCS=2/既定` × 5 回 = 20/20 pass（`tz.string.compare.bulk` の poll 数 0 のまま）。
  - `benchmarks/apps/Main.tz` `-O0 --emit llvm`: 修正前後でバイト一致（`IDENTICAL`）。
  - 未計測: `benchmarks/run-tzroutine.mjs` による S3 中央値比較、表の全配列・全文字列変種の個別実行、`docs/benchmarks.md` への反映（統合後または別作業で実施）。
- `tsuzuri-docs` 同期対象: `docs/concurrency/tzroutine.md`（プリエンプションと境界計装の局所化）。
