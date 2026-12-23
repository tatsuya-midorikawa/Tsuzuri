# GC28: 書き手が途切れない `RwMutex` では、待っている `with_read` が、書き込みが全部終わるまで入れない

| 項目 | 内容 |
| --- | --- |
| ID | GC28 |
| 分類 | 不具合（並行処理。読み手が待ち続ける） |
| 優先度 | P2（`with_write` を休まずに呼び続ける tzroutine があるときだけ起き、値は壊れない。書き手の進み具合を `with_read` か `SyncMap.load` で見て止めるプログラムは、終わらなくなる。順序を保証しない `Mutex` でも、同じ書き方のプログラムは終わらない） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | TZ06・TZ01 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルで見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜3 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない。2026-12-24 に、既定案を性能を優先する案へ替え、HEAD `f9bf9498` の複製に当てて試した（D-75）） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。書き込みの終わりに起こされても入れず、その後 1 ms たった読み手を、待つ書き手より先に入れる。遅れた読み手がいることは、ロックの語の 1 ビットで持つ |
| 影響 | `RwMutex.with_read` と、それを使う `SyncMap.load`・`with_value`・`len`・`each`。native の `-O0`・`-O3`・`--backend fast` と、`--wasm-feature jspi` の wasm32 で起きる。既定の WebAssembly には、待つ tzroutine がない |
| 主な影響ファイル | `src/runtime/tzroutine.c`（`tzr_waiter`、`tzr_addr_wait`、`TZR_RW_*`、`tsuzuri_tz_rw_read_lock`・`_read_unlock`・`_write_lock`・`_write_unlock`、`tzr_rw_wake`（新規）、`tzr_rw_read_wait`（新規）、`tzr_rw_write_wait`（新規））, `tests/tzroutine_runtime.c`, `tests/tzroutine_runtime.mjs`, `tests/fixtures/sync_types/Main.tz`, `tests/features.mjs`, `tests/tzroutine_wasm.mjs`, `docs/language/05-control-and-expressions.md`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

### A. 読み手が、書き手が止まるまで待つ

- 再現プログラム（`Main.tz`）:

```text
record Board { count: RwMutex<i64>, running: Atomic<bool> }

// 止められるまで書き続ける。1 回の書き込みは、ロックを 1 ms 持つ
def write :: ref Board -> i64
fn write board =
    while Atomic.load (ref board.running) do
        RwMutex.with_write (ref board.count) (\count -> {
            deref count = deref count + 1;
            Time.sleep (Time.millisecond())
        })
    0

// 20 ms 後に 1 回だけ読み、それまでの書き込みの回数を返す
def read :: ref Board -> i64
fn read board =
    Time.sleep (20 * Time.millisecond())
    RwMutex.with_read (ref board.count) (\count -> deref count)

// 1 秒後に書き込みを止める
def stop :: ref Board -> i64
fn stop board =
    Time.sleep (Time.second())
    Atomic.store (ref board.running) false
    0

def main :: unit -> i32 = \() ->
    let board = Board { count: RwMutex.create 0, running: Atomic.create true }
    let results = Routine.scope (ref board) 4 (\b index ->
        if index == 0 then read b elif index == 1 then stop b else write b)
    let total = RwMutex.into_inner board.count
    do! IO.puts $"the read came after {results[0]} of {total} writes"
    0
```

- 実際の結果: 読み手は約 20 ms の時点で頼みますが、どの実行でも、最後の書き込みの後に入ります。

| 経路 | 出力（3 回） |
| --- | --- |
| 既定（`-O3`） | `the read came after 395 of 395 writes`、`410 of 410`、`385 of 385` |
| `-O0` | `323 of 323`、`420 of 420`、`330 of 330` |
| `--backend fast` | `359 of 359`、`373 of 373`、`289 of 289` |

- 期待する結果と根拠: 読み手は、頼んだときの書き込みと、多くても次の数回の書き込みの後に入るはずです。
  - `docs/language/05-control-and-expressions.md` の「同期の型（TZ06）」は、「Go の `sync` と `x/sync/semaphore` に当たる型です。」と書き、`RwMutex<T>` を Go の `sync.RWMutex` に対応させています。`sync.RWMutex` は、書き込みが終わると、そこで待っている読み手を次の書き手より先に入れます。
  - 順序を保証しない型には、そう書いてあります（`Semaphore` は「先着順は保証しません。」、`Mutex` は「順序（公平性）は保証しません。」）。`RwMutex` には書いてありません。
  - `src/runtime/tzroutine.c:4209-4211` のコメントは、書き手を先にする理由を "so readers cannot starve the writers (Go's policy)" と書いています。逆の向きに読み手が待ち続けることは、どこにも書いてありません。

- 原因（行番号は HEAD `53d32133` のもの）: `src/runtime/tzroutine.c` の `tsuzuri_tz_rw_read_lock` は、待つ書き手の数が 0 でない限り読み手を断ります（4226 行）。書き手が出るとき、`tsuzuri_tz_rw_write_unlock`（4268〜4272 行）は、書き手のビットを下ろして全員を起こすだけで、待っていた読み手を中に入れません。起こされた読み手は、4226 行で新しく来た読み手と同じ扱いになります。次の書き手がもう待っているか、ロックを取っていれば、また眠ります。
  - 書き手が 2 人以上いれば、1 人が出たときに、もう 1 人が待っています。起こされた読み手が先に走っても断られます。
  - 書き手が 1 人でも、出てすぐに取り直し、ロックを持ったまま待つ（`Time.sleep` など）なら、起こされた読み手が走るのは取り直した後なので断られます。

- 同じ原因のほかの形:
  - 書き手が 1 人: 再現プログラムの `Routine.scope (ref board) 4` を `3` にすると、`374 of 374`、`374 of 374`、`329 of 329` です。
  - 書き手が 1 人で、読み手が 10 ms ごとに `with_read` で回数を見て、100 回以上なら書き手を止めるプログラム: 8 秒たっても終わりません。
  - `SyncMap`: 16 個の tzroutine がそれぞれのキーに `SyncMap.store` し続け、1 つが 20 ms 後に `SyncMap.load` を 1 回呼びます。`load` が見たのは、2 秒間の書き込みの最後の値でした（`-O3` で 1,181,665 回中 1,181,665 回目、1,040,158 回中 1,040,158 回目、719,098 回中 719,098 回目。`-O0` で 226,362 回中 226,362 回目）。
  - `--wasm-feature jspi` の wasm32: 書き手が 2 人で `231 of 231`、1 人で `360 of 360` です。

  書き手が 1 人でロックの中で待たないプログラムでは、起こされた読み手が書き手より先に走ることがあり、読み手は途中で入ります。

- 見つけ方: 同期の型の手順を Lean 4 のモデルに書き、全員を順番に 1 手ずつ動かしました。書き手 2〜6 個と読み手 1 個の 25 通りの設定のすべてで、読み手は 1 回も入れません。A と B の反例と、直した規則の証明は [GC28-appendix-model.md](GC28-appendix-model.md) にあります。

### B. 待つのをやめた書き手が、読み手を眠らせたままにする（今のプログラムからは見えない）

- 起きること: 読み手が 1 人中にいて、書き手と 2 人目の読み手が待っています。デッドロックの検出が書き手の待ちを終わらせると、語は「読み手 1、待つ書き手 0」になり、2 人目の読み手は入れるはずですが、眠り続けます。
- 原因: `tsuzuri_tz_rw_write_lock` は、待ちをやめるときに自分の数を引くだけで、誰も起こしません（4260 行）。同じファイルのコメント（4212〜4214 行）の "Every change that can let a waiter in wakes them all" と食い違います。
- 見えない理由: 既定のビルドは、`with_write` がデッドロックを報告してトラップし、プロセスが終わります。`--trap-mode return` は `RwMutex` を `E2000` で断ります。`src/runtime/tzroutine.c` を直接呼ぶ C のプログラムで、`tsuzuri_tz_rw_write_lock` が 2 を返した後を見ると、2 人目の読み手は 1 秒後も眠っています。時間切れか取り消しのある `with_write` を足すと、プログラムから見える不具合になります。

## 決定事項

- **D1**（既定案）: 書き込みの終わりに起こされ、断られてから 1 ms たってもまだ入れない読み手を「遅れた読み手」とし、待つ書き手より先に入れる。書き手が中にいなければすぐに入り、いれば、その書き込みの終わりに入る。このとき、そのロックで眠っている読み手は全員、一緒に入る。ほかの読み手は、今までどおり、待つ書き手を抜かない。
  - 遅れた読み手がいることは、ロックの語の 1 ビットで持つ。書き手の解放の `fetch_and` がこのビットを返すので、ロックと解放の命令は増えない。
  - 約束できるのは「待ち続けないこと」で、見送る書き込みの回数ではない。起こされた読み手が走り出すまでに終わる書き込みは、数えられないためである。読み手 1・書き手 16 の測定では、最も長い待ちは約 10〜20 ms だった（今は測定が終わるまで）。
  - 競合しないときの性能（macOS arm64、`-O3`、ロックと解放の 1 組の命令数。「数える案」は採らない案 1）:

    | 操作 | 今 | 数える案 | D1 |
    | --- | ---: | ---: | ---: |
    | 読み | 175 | 205 | 172 |
    | 書き | 226 | 231 | 225 |
    | `Mutex` | 170 | 172 | 170 |
    | `Semaphore` | 187 | 188 | 187 |

  - 競合するときの性能（1 秒あたりの回数、100 万回。平均と標準誤差。`src/runtime/tzroutine.c` を取り込んだ C のプログラムで、各 tzroutine が 100 ms の間、ロックの中と外で掛け算のループを回す。今と D1 を交互に 100〜120 回）。ほかの処理が動いている 10 コアの macOS で測り、今の実装どうしを比べても数 % から 1 割の差が出た:

    | 読み手・書き手の数（ロックの中・外のループの回数） | 読み: 今 | 読み: D1 | 書き: 今 | 書き: D1 |
    | --- | ---: | ---: | ---: | ---: |
    | 0・8（50・50） | – | – | 3.886 ± 0.039 | 3.833 ± 0.045 |
    | 1・16（50・50） | 0.000 | 0.001 | 4.094 ± 0.036 | 4.065 ± 0.043 |
    | 8・1（50・50） | 3.042 ± 0.041 | 3.020 | 0.339 ± 0.035 | 0.311 |
    | 8・1（1000・1000） | 1.773 ± 0.045 | 1.813 | 0.051 | 0.048 |
    | 8・2（50・50） | 2.387 ± 0.028 | 2.506 | 0.501 ± 0.022 | 0.406 ± 0.031 |
    | 4・4（200・2000） | 0.371 | 0.382 | 0.482 | 0.467 |
    | 1・1（50・50） | 1.823 ± 0.024 | 1.621 | 2.928 ± 0.025 | 3.449 |

    読みと書きの合計は、どの条件でも、測定の誤差の範囲で今と同じか、今より多い。内訳は変わる。8・2 では書きが約 2 割減って読みが増え、1・1 では読みが約 1 割減って書きが約 2 割増える。
  - 避けられない費用: `RwMutex` か `SyncMap` を使うプログラムの実行ファイルの `__text` が 704 B 増える（`-O3` で 42,848 B から 43,552 B。`--wasm-feature jspi` の wasm32 は約 315 B）。遅れた読み手の処理と、B の修正の分である。使わないプログラムの大きさは変わらない。
  - 採らない案 1: 遅れた読み手の数を parking lot のバケットに持たせ、解放のたびに読む。待つ読み手が入る時期は同じだが、競合しない読みが 30 命令、書きが 5 命令増え、バケットの表も約 2 KB 大きくなる。
  - 採らない案 2: 書き込みが終わるたびに、待っている読み手を先に入れる（Go と同じ）。短い読み書きが重なるプログラムで、読みも書きも減る（8・1（50・50）で、読みが 6.164 から 3.829、書きが 0.627 から 0.254。200 ms を 41 回測った中央値）。`rw_writers_first` のテストが確かめている順も変わる。
  - 採らない案 3: 動作を変えず、書き手が途切れない間は読み手が待ち続けることを、`docs/language/05-control-and-expressions.md` と `tsuzuri-docs` の `RwMutex`・`SyncMap` のページに書く。

## 進め方

1. `src/runtime/tzroutine.c` の語と待ちを変えます。
   - **語**: 0〜31 ビットを中にいる読み手の数、32 ビット目を `TZR_RW_LATE`（遅れた読み手が眠っている）、33〜62 ビットを待つ書き手の数、63 ビット目を書き手にします。読み手を断る条件は、今と同じ「上位 32 ビットが 0 でない」です。書き手を断る条件には、`TZR_RW_LATE` を加えます。
   - **読み手の待ち方**: 読み手は、書き手と同じバケットで、アドレスを `word + 1` として眠ります。`tzr_waiter` に、起きた理由（書き込みの終わり・書き手が中に数えた・それ以外）を入れる `how` を足します。`how` は `RwMutex` の読み手だけが使い、`tzr_addr_wait` は初期化しません。
   - **断られた読み手**（`tzr_rw_read_wait`、`noinline`）: 書き込みの終わりに起こされた後で断られたら、その時刻を覚えます。1 ms（`TZR_RW_LATE_NS`）より後にまた断られたら、遅れた読み手になります。遅れた読み手は、書き手が中にいなければ、待つ書き手がいても入ります。中にいれば、バケットのロックを持って `TZR_RW_LATE` を立ててから眠ります。このビットは、書き手のビットが立っている間だけ立てます。時間だけで決めてはいけません。最後の読み手の解放で起こされただけの読み手まで遅れた読み手になり、待っていた 2 つの書き手の間に入って、`rw_writers_first` が失敗します。
   - **断られた書き手**（`tzr_rw_write_wait`、`noinline`）: 今の `tsuzuri_tz_rw_write_lock`（4242 行）の、待つ部分を移します。`tsuzuri_tz_rw_write_lock` は、比較交換の前に語を読みます。読まずに比較交換から始めると、書き手が競合するときの回数が 11〜16 % 減ります。
2. 起こす側を変えます。どれも `tzr_rw_wake(word, how)`（`noinline`）を呼びます。
   - `tsuzuri_tz_rw_write_unlock`（4268 行）: 今の `fetch_and` の戻り値に `TZR_RW_LATE` がなければ、今と同じ順で全員を起こします。あれば、バケットのロックを持って、眠っている読み手 n 人を数え、`atomic_fetch_sub(word, TZR_RW_LATE - n)` でビットを下ろすのと同時に n 人を中に数えて、読み手だけを起こします。ビットを下ろすのは、この場所だけです。ビットが立っている間は、どの書き手も入れないので、`fetch_and` とこの引き算の間に語を取られません。n が 0 なら、全員を起こします。
   - `tsuzuri_tz_rw_read_unlock`（4236 行）: 起こす条件は変えません。
   - 待つ人がいないときにバケットを調べない形にはしません。書きの 1 組は 190 命令に減りますが、1・1（50・50）の読みが約 3 分の 1 に減ります。
3. B: 待つのをやめる書き手（4260 行）は、引いた後の語の上位 32 ビットが 0 なら、全員を起こします。
4. テスト:
   - `tests/tzroutine_runtime.c` に `rw_late_reader` を足し、`tests/tzroutine_runtime.mjs` の一覧に入れます。書き込みのロックを持ったまま読み手を 2 ms 待たせ、放してすぐに取り直し、書き手を 2 つ待たせてから放します。読み手が 1 番目に入ることを 20 回確かめます。今のランタイムでは失敗します。
   - 同じファイルの `detector` に、B の状態を作る子プロセスを足します。
   - `tests/fixtures/sync_types/Main.tz` に、読み手が入るか合わせて 10,000 回書くまで 2 つの書き手が書き続け（1 回の書き込みはロックを 0.1 ms 持つ）、読み手が 5,000 回より前に入れば 1 を返す関数を足します。`tests/features.mjs` と `tests/tzroutine_wasm.mjs` の `sync_types` に、同じ名前と値を書きます。今のランタイムでは 3〜10 秒後に 0 を返しますが、偶然に読み手が入って 1 を返すこともあります（18 回中 1 回）。直っていないことを必ず見つけるのは `rw_late_reader` です。
5. 文書:
   - `docs/language/05-control-and-expressions.md` の「同期の型（TZ06）」に、D1 の `RwMutex` の順（新しい読み手は待つ書き手を抜かない。書き込みが終わっても入れず、1 ms たった読み手は、待つ書き手より先に入る）を書きます。
   - `docs/architecture/03-frontend-and-types.md` の「tzroutine のランタイム（TZ01）」の「最後のリーダとライタの解放が全員を起こす」に、遅れた読み手がいるときの順を足します。
   - 語の説明のコメント（4209〜4216 行）を直し、`node scripts/gen-docs.mjs` を実行します。
   - `tsuzuri-docs` の `RwMutex` と `SyncMap` のページも直します。`RwMutex` のページは語を「リーダ数 62 bit＋待機・保持フラグ 2 bit」と書いていますが、直した後の語は読み手 32・遅れた読み手 1・待つ書き手 30・書き手 1 ビットです。

`--wasm-feature jspi` では `TZR_RW_LATE_NS` を 0 にし、時刻を読みません。1 つのスレッドで動くので、読み手を先に入れても書き手は遅くなりません。モジュールの import は今と同じで、`clock` は増えません。

この設計の試作では、再現プログラムの読み手は、`-O3`・`-O0`・`--backend fast` で、約 660 回の書き込みのうち 15〜17 回の後に入りました。書き手が 1 人の形も同じで、回数を見て止めるプログラムは 100〜108 回で終わります。`SyncMap` の `load` は、330 万〜970 万回の書き込みのうち 3.5 万〜15 万回の後に返りました。
`tests/tzroutine_runtime.c` の `rwmutex`・`rw_writers_first`・`rw_late_reader`・`detector`・`mutex32`・`cond`・`semaphore`・`once` は、`-O3`・`-O0`・AddressSanitizer・ThreadSanitizer で通りました。`rw_late_reader` と B の子プロセスは、今のランタイムでは失敗します。`TZR_RW_LATE_NS` を 0 にして読み手と書き手を競合させる負荷試験も、P が 2・4・10 で通りました。足した関数を含む `tests/features.mjs` の `sync_types` と `tests/tzroutine_wasm.mjs` も通りました。Linux と Windows では確かめていません。

## 受け入れ条件

- [ ] 再現プログラムを既定・`-O0`・`--backend fast` で 5 回ずつ実行すると、どの回も、読み手が全体の 20 % 以下の書き込みの後に入る。
- [ ] 書き手を 1 人にした形でも、5 回とも 20 % 以下になる。書き手が 1 人で、読み手が回数を見て止めるプログラムは、5 回とも 8 秒以内に終わる。
- [ ] 「同じ原因のほかの形」の `SyncMap.load` が、既定と `-O0` の 5 回ずつで、全体の半分以下の書き込みの後に返る。
- [ ] `node tests/tzroutine_runtime.mjs` が、`rw_late_reader` と B の子プロセスを含めて通る。`rw_writers_first`（書き手が 2 つ待つ間に来た読み手は、その 2 つの後に入る）は、変えずに通る。
- [ ] `node tests/features.mjs target/debug/tsuzuri sync_types` と `node tests/tzroutine_wasm.mjs target/debug/tsuzuri` が、足した関数を含めて通る。
- [ ] 競合しないときの読み・書き・`Mutex`・`Semaphore` のロックと解放の命令数が、修正前を超えない。`src/runtime/tzroutine.c` を取り込んで `-O3` でコンパイルした C のプログラムで、`proc_pid_rusage` の `ri_instructions` を、修正前と交互に測った最小値で比べる。手元で 1 度確かめ、CI には入れない。
- [ ] 静かな計算機で D1 の競合する 7 つの条件を、修正前と交互に 100 回以上測り直し、読みと書きの回数の合計が、測定の誤差の範囲で今を下回らない（共有の CI には入れない）。

## 対象外

- `Mutex` と `Semaphore` の順。どちらも、順を保証しないことが文書にある。
- 書き手が出るたびに、待つ書き手を全員起こすこと。
