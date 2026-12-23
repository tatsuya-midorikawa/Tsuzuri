# GC29: 新しい tzroutine の 1 回目の `select` は、すぐにできるアームが複数あると、ほとんどが同じアームを選ぶ

| 項目 | 内容 |
| --- | --- |
| ID | GC29 |
| 分類 | 不具合（並行処理。乱数の種の混ぜ方の不足） |
| 優先度 | P2（仕事ごとに tzroutine を起動し、`select` で 2 つのキューのどちらかへ送るプログラムで、仕事が片方に集まる。値は壊れない。1 つの tzroutine が何回も選ぶプログラムでは起きない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | TZ04・TZ01・TZ09 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルで見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（文書のとおりの一様乱数にする修正で、言語の意味も文書の約束も変えない） |
| 影響 | 新しい tzroutine と、`export` を呼ぶ新しい OS スレッドの 1 回目の `select`。native の `-O0`・`-O3`・`--backend fast` と、`--wasm-feature jspi` の wasm32 |
| 主な影響ファイル | `src/runtime/tzroutine.c`（種を作る 4 か所）, `src/runtime/tzroutine-jspi.h`（種を作る 1 か所）, `tests/tzroutine_runtime.c`, `tests/tzroutine_runtime.mjs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
record Queues { a: Channel<i64>, b: Channel<i64> }

// どちらのキューにも空きがある `select`。選んだアームの番号を返す
def pick :: ref Queues -> i64 -> i64
fn pick queues job =
    select
    | send job to queues.a -> 0
    | send job to queues.b -> 1

def main :: unit -> i32 = \() ->
    let queues = Queues { a: Channel.make 2000, b: Channel.make 2000 }
    // 同時に生きている 1000 個の tzroutine が、1 回ずつ選ぶ
    let fresh = Routine.scope (ref queues) 1000 (\q job -> {
        Time.sleep (10 * Time.millisecond());
        pick q job
    })
    // 対照: 1 つの tzroutine が 1000 回選ぶ
    let mut again = 0i64
    for job in 0i64 ..< 1000 do
        again += pick (ref queues) job
    do! IO.puts $"1000 tzroutines: {1000 - Array.sum (ref fresh)} / {Array.sum (ref fresh)}, one tzroutine: {1000 - again} / {again}"
    0
```

- 実際の結果: ほとんどの実行で、1000 個の tzroutine の 9 割以上が同じアームを選びます。少ない方のアームの回数は、下の 3 つの経路を 20 回ずつ実行すると、57 回で 100 以下、最大で 128 でした。どちらのアームに寄るかは、実行ごとに変わります。1 つの tzroutine が 1000 回選ぶと、ほぼ半分ずつです。

| 経路 | 1000 個の tzroutine（1 つ目 / 2 つ目のアーム。3 回） | 1 つの tzroutine（2 つ目のアーム。20 回の範囲） |
| --- | --- | --- |
| 既定（`-O3`） | 0 / 1000、9 / 991、990 / 10 | 480〜526 |
| `-O0` | 990 / 10、10 / 990、990 / 10 | 466〜530 |
| `--backend fast` | 990 / 10、974 / 26、1000 / 0 | 462〜548 |

- 期待する結果と根拠: 1000 個の tzroutine も、ほぼ半分ずつ選ぶはずです。`docs/language/04-computation-and-concurrency.md` の「select」は、「有効なアームのうちすぐにできるものから一様乱数で 1 つを選び」と決めています。

- 原因（行番号は HEAD `53d32133` のもの）: `src/runtime/tzroutine.c` は、G（tzroutine の記録）を作るときに、乱数の最初の状態を「定数 ^ G の番地」にします（2525 行）。`export` を呼ぶスレッドの擬似 G は、別の定数で同じように作ります（1979 行）。
  - `tzr_select` は、アームを調べる順を `tzr_rand` の値で並べ替えます（7429〜7434 行）。アームが 2 つのときに順を決めるのは、2 番目の値の最下位ビットだけです。
  - `tzr_rand`（929〜937 行。xorshift64*）を 2 回進めただけでは、種の違いが最下位ビットに広がりません。このビットは、番地の 9 個のビット（最下位を 0 として、0・2・4・24・26・28・41・53・54）のパリティで決まります。
  - G の記録は macOS では 384 バイトおきに並び、近くの記録の番地は、ビット 5〜23 だけが違います。どれも 9 個のビットに入らないので、多くの G が同じアームを選びます。

  2 回目からの `select` には偏りがありません（1000 個が 4 回ずつ選ぶと、2〜4 回目に 2 つ目のアームを選ぶのは 490〜507 個）。終わった tzroutine の記録は、乱数の状態を残したまま次の tzroutine に使われるので、後から起動した tzroutine では偏りが小さくなります（1 つのプロセスで 1000 個ずつ 4 回起動すると、0 / 1000、495 / 505、375 / 625、507 / 493 や 1000 / 0、627 / 373、502 / 498、506 / 494）。`tests/tzroutine_runtime.c` の `select` は、1 つの G で 20,000 回選ぶので、この偏りを見つけられません。

- 同じ原因のほかの形:

| 形 | 結果 |
| --- | --- |
| 3 つのアームがすべてできる `select` | 8 / 672 / 320、6 / 660 / 334、5 / 669 / 326。1 つ目のアームがほとんど選ばれない。実行によっては、2 つ目のアームが選ばれない側になる（付録のモデルの 675 / 0 / 325 がその例） |
| 3 つのうち 3 つ目ができない `select` | 659 / 341、353 / 647、312 / 688（2 : 1 に寄る） |
| `export` を呼ぶ 200 個の OS スレッド（1 つずつ順に） | 10 / 190、200 / 0、190 / 10 |
| `export` を呼ぶ 200 個の OS スレッド（同時） | 0 / 200、200 / 0、0 / 200 |
| `--wasm-feature jspi` の wasm32 で、新しいインスタンスの最初の 200 個 | `-O0` で 172 / 28、`-O3` で 177 / 23（作り直したインスタンスでも同じ値） |

- 見つけ方: `tzr_rand` と並べ替えを Lean 4 のモデルに写し、64 ビットの種のすべてについて、2 番目の値の最下位ビットが 9 個のビットのパリティになることを証明しました。モデルと、直した種の数え上げは [GC29-appendix-model.md](GC29-appendix-model.md) にあります。

## 進め方

1. `src/runtime/tzroutine.c` の `tzr_rand` の次に `static uint64_t tzr_seed(const void *record)` を足し、種を作る 4 か所（1377・1979・2251・2525 行）で使います。`src/runtime/tzroutine-jspi.h` は `tzr_rand` の複製（185 行）を持っているので、同じ関数をその次にも足し、292 行で使います。
   - 値は、「番地 + 番号 × `0x9E3779B97F4A7C15`」を splitmix64 の仕上げ（`x = (x ^ x >> 30) * 0xBF58476D1CE4E5B9`、`x = (x ^ x >> 27) * 0x94D049BB133111EB`、`x ^= x >> 31`）で混ぜたものです。0 になったら 1 にします（`tzr_rand` の状態は 0 にできない）。番号は、`static _Atomic uint64_t` を `memory_order_relaxed` で 1 ずつ増やします。
   - 番地だけを混ぜても直りません。終わったスレッドの番地が次のスレッドの擬似 G に使われるので、順に作る 200 個のスレッドが同じアームを選びます（番地だけを混ぜた種で 6 回試すと、0 / 200 が 5 回、200 / 0 が 1 回）。
   - 種は、G とワーカーの記録（`tzr_m`）を新しく確保するときだけ作るので、`tzr_rand` と `select` の速さは変わりません。
2. `tests/tzroutine_runtime.c` に `select_fresh` を足し、`tests/tzroutine_runtime.mjs` の一覧に入れます。同時に生きている 1000 個の tzroutine と、順に作る 200 個の OS スレッドが、2 つのアームの `select` を 1 回ずつ呼び、どちらのアームも全体の 1/4 より多く選ばれることを確かめます。スレッドは、同じファイルのほかのテストと同じく、POSIX では `pthread_create`、Windows では `CreateThread` で作ります。
3. 文書は、直した後の動作のとおりなので変えません。

この種を当てたコンパイラーでは、再現プログラムの 1000 個の tzroutine が、3 つの経路の 20 回ずつで、少ない方のアームも 453 回以上選びました。3 つのアームでは 312〜357 回ずつ、順に作る 200 個のスレッドは 91 / 109〜110 / 90、同時に作る 200 個は 89 / 111〜112 / 88、`--wasm-feature jspi` の最初の 200 個は `-O0` で 98 / 102、`-O3` で 96 / 104 です。
`select_fresh` は、今のランタイムでは tzroutine でもスレッドでも失敗し（990 / 10、191 / 9 など）、直した複製では `-O3`・`-O0`・AddressSanitizer・ThreadSanitizer のどれでも、P が 1 個でも 4 個でも通ります。今ある `select` のテストと `tests/features.mjs` の `select` も通ります。Linux と Windows では確かめていません。

## 受け入れ条件

- [ ] 再現プログラムを既定・`-O0`・`--backend fast` で 10 回ずつ実行すると、どの回も、1000 個の tzroutine の両方のアームが 400〜600 回になる。
- [ ] 3 つのアームがすべてできる `select` を 1000 個の新しい tzroutine が 1 回ずつ呼ぶプログラムを 10 回実行すると、どのアームも 233〜433 回になる。
- [ ] `--wasm-feature jspi` の wasm32 で、新しいインスタンスの最初の 200 個の tzroutine が、どちらのアームも 60〜140 回選ぶ。
- [ ] `node tests/tzroutine_runtime.mjs` が、足した `select_fresh` と今ある `select` を含めて通る。
- [ ] `node tests/features.mjs target/debug/tsuzuri select` が通る。

## 対象外

- 既定の WebAssembly の `select`（`src/runtime/tzroutine.c` の 61・7573 行）。1 本の実行で、種は定数なので、新しいインスタンスは毎回同じ順で選ぶ。乱数の元をホストからもらう必要がある。
- `--wasm-feature jspi` で、新しいインスタンスが毎回同じ順で選ぶこと。理由は同じ。
