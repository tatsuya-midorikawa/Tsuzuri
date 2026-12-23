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
| 起票 | 2026-12-23（Lean 4 のモデルで見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜3 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 要承認: D1（待ち続ける読み手をどの時点で次の書き手より先に入れるか。入れずに文書に書く案もある） |
| 影響 | `RwMutex.with_read` と、それを使う `SyncMap.load`・`with_value`・`len`・`each`。native の `-O0`・`-O3`・`--backend fast` と、`--wasm-feature jspi` の wasm32 で起きる。既定の WebAssembly には、待つ tzroutine がない |
| 主な影響ファイル | `src/runtime/tzroutine.c`（`tzr_waiter`、`tzr_buckets`、`tzr_bucket_unlink`、`tzr_addr_wake`、`tsuzuri_tz_rw_read_lock`、`tsuzuri_tz_rw_write_lock`、`tsuzuri_tz_rw_write_unlock`）, `tests/tzroutine_runtime.c`, `tests/tzroutine_runtime.mjs`, `tests/fixtures/sync_types/Main.tz`, `tests/features.mjs`, `tests/tzroutine_wasm.mjs`, `docs/language/05-control-and-expressions.md`, `docs/architecture/03-frontend-and-types.md` |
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

- **D1**（既定案）: 頼んでから 1 ms たち、書き込みの終わりに起こされても入れなかった読み手は、次に眠った後の最初の書き込みの終わりに入れる。このとき、そのロックで眠っている読み手は全員、次の書き手より先に入る。書き手が待つ間に新しく来た読み手は、今までどおり入れない。
  - 約束できるのは「待ち続けないこと」で、見送る書き込みの回数ではない。起こされた読み手が走り出すまでに終わる書き込みは数えられないためである。試した実装では、ロックを 1 ms 持つ書き手では、1 ms たった後に終わった書き込みは多くても 2 回だった。1 回が 1 µs に満たない書き込みでは数百〜数十万回になったが、待ち時間は中央値で 1〜13 ms、最大で 90 ms だった（負荷の高い 10 コアの macOS）。
  - 別の案 1: 書き込みが終わるたびに、待っている読み手を先に入れる（Go と同じ）。規則は簡単だが、短い読み書きが重なるプログラムで、読みも書きも減る（下の表）。`rw_writers_first` のテストが確かめている順も変わる。
  - 別の案 2: 動作を変えず、書き手が途切れない間は読み手が待ち続けることを、`docs/language/05-control-and-expressions.md` と `tsuzuri-docs` の `RwMutex`・`SyncMap` のページに書く。

  3 つの実装で、1 秒あたりの回数（100 万回。読み・書き）を測りました。`src/runtime/tzroutine.c` を取り込んだ C のプログラムで、各 tzroutine が 200 ms の間、ロックの中と外で掛け算のループを回します。41 回の中央値ですが、ほかの処理が動いている macOS（10 コア）で測ったので、同じ実装でも書きの回数は 2 倍ほどばらつきます。

  | 読み手・書き手の数（ロックの中・外のループの回数） | 今 | 既定案 | 別の案 1 |
  | --- | --- | --- | --- |
  | 8・1（50・50） | 6.164・0.627 | 6.015・0.756 | 3.829・0.254 |
  | 8・1（1000・1000） | 1.368・0.049 | 1.368・0.048 | 0.744・0.048 |
  | 1・16（50・50） | 0.004・5.902 | 0.003・5.436 | 0.275・4.600 |
  | 0・8（1000・1000） | –・0.374 | –・0.384 | –・0.367 |

## 進め方

1. `src/runtime/tzroutine.c` の parking lot に、読み手の待ちを区別する情報を足します。
   - `tzr_waiter` に、読み手かどうか、次の書き込みの終わりに入れる読み手（`late`）かどうか、起きた理由（ふつうの起床・書き込みの終わり・書き手が中に数えた）を足します。バケット（`tzr_buckets`）には `late` の数を持たせます。数は、バケットのロックを持って変えます。待ちを列から外す場所（`tzr_bucket_unlink`、`tzr_addr_wake`、手順 2 の列外し）は、どれも `late` の数を減らします。
   - `tsuzuri_tz_rw_read_lock` は、初めて断られた時刻と、「書き込みの終わり」で起こされたことがあるかを覚えます。1 ms たっていて、起こされたこともあるときだけ、`late` として眠ります。時間だけで決めてはいけません。最後の読み手の解放で起こされただけの読み手まで `late` になり、待っていた 2 つの書き手の間に入ります（この版では `rw_writers_first` が 72 回中 19 回失敗し、既定案の版では 72 回とも通りました）。
   - 眠るかどうかは、バケットのロックを持って、書き手のビットか待つ書き手の数が残っているかで決めます。`tzr_addr_wait` のように語が前と同じ値かで決めると、待つ書き手の数が変わるたびに眠り損ねます。
   - 起きた理由が「書き手が中に数えた」なら、語を変えずに中に入ります。
2. `tsuzuri_tz_rw_write_unlock` を変えます。
   - バケットの `late` が 0 なら、今と同じくビットを下ろしてから全員を起こします。起きた理由は「書き込みの終わり」です。
   - 0 でなければ、バケットのロックを持って、その語で待つ読み手 n 人を列から外し、1 回の `atomic_fetch_sub(word, TZR_RW_WRITER - n)`（release）でビットを下ろすのと同時に n 人を中に数え、「書き手が中に数えた」にして起こします。n が 0（`late` は別の語の読み手だった）なら、`late` が 0 のときと同じ動作をします。
   - `late` の数は、ロックなしで先に読みます。数を読んだ直後に眠った読み手は、続く全員の起床で起こされ、次の機会に入ります。
   - `tsuzuri_tz_rw_read_unlock` は変えません。
3. B: `tsuzuri_tz_rw_write_lock` が待ちをやめるときは、引いた後の語に書き手のビットも待つ書き手も残っていなければ、全員を起こします。
4. テスト:
   - `tests/tzroutine_runtime.c` に `rw_late_reader` を足し、`tests/tzroutine_runtime.mjs` の一覧に入れます。書き込みのロックを持ったまま読み手を 2 ms 待たせ、放してすぐに取り直し、書き手を 2 つ待たせてから放します。読み手が 1 番目に入ることを 20 回確かめます。今のランタイムでは失敗します。
   - 同じファイルの `detector` に、B の状態を作る子プロセスを足します。
   - `tests/fixtures/sync_types/Main.tz` に、読み手が入るか合わせて 10,000 回書くまで 2 つの書き手が書き続け（1 回の書き込みはロックを 0.1 ms 持つ）、読み手が 5,000 回より前に入れば 1 を返す関数を足します。`tests/features.mjs` と `tests/tzroutine_wasm.mjs` の `sync_types` に、同じ名前と値を書きます。試した関数は、直した複製では 18 回とも 0.1 秒以内に 1 を返しました。今のランタイムでは 3〜10 秒後に 0 を返しますが、偶然に読み手が入って 1 を返すこともあります（18 回中 1 回）。直っていないことを必ず見つけるのは `rw_late_reader` です。
5. 文書:
   - `docs/language/05-control-and-expressions.md` の「同期の型（TZ06）」に、D1 の `RwMutex` の順（新しい読み手は待つ書き手を抜かない。1 ms 待っても入れない読み手は、待つ書き手より先に入る）を書きます。
   - `docs/architecture/03-frontend-and-types.md` の「tzroutine のランタイム（TZ01）」では、2 か所を直します。「最後のリーダとライタの解放が全員を起こす」と、「タイマーを作らないプログラムのモジュールは `clock`・`timer` を import しません」です。`with_read` が時刻を読むので、`--wasm-feature jspi` で `RwMutex` か `SyncMap` を使うモジュールは、タイマーがなくても `clock` を import するようになります（`timer` は今までどおり）。生成したグルーは `clock` をいつも渡すので、動作は変わりません。
   - 語の説明のコメント（4209〜4216 行）を直し、`node scripts/gen-docs.mjs` を実行します。
   - `tsuzuri-docs` の `RwMutex` と `SyncMap` のページも直します。`RwMutex` のページは語を「リーダ数 62 bit＋待機・保持フラグ 2 bit」と書いていますが、実際は読み手 32・待つ書き手 31・書き手 1 ビットです。

既定案を当てたコンパイラーでは、再現プログラムの読み手は、`-O3`・`-O0`・`--backend fast` の 15 回とも、全体の 1.4〜5.1 % の書き込みの後に入りました。書き手が 1 人の形と `--wasm-feature jspi` も同じで、回数を見て止めるプログラムは終わります。`SyncMap` の形は、`-O3` で全体の 0.2〜13 %、`-O0` で 1〜9 %、P が 1 個のときは 39 % の書き込みの後に読みました。
`tests/tzroutine_runtime.c` の `rwmutex`・`rw_writers_first`・`rw_late_reader`・`detector`・`mutex32`・`cond`・`semaphore`・`once` は、`-O3`・`-O0`・AddressSanitizer・ThreadSanitizer で通りました。足した関数を含む `tests/features.mjs` の `sync_types` と `tests/tzroutine_wasm.mjs` も通りました。Linux と Windows では確かめていません。

## 受け入れ条件

- [ ] 再現プログラムを既定・`-O0`・`--backend fast` で 5 回ずつ実行すると、どの回も、読み手が全体の 20 % 以下の書き込みの後に入る。
- [ ] 書き手を 1 人にした形でも、5 回とも 20 % 以下になる。書き手が 1 人で、読み手が回数を見て止めるプログラムは、5 回とも 8 秒以内に終わる。
- [ ] 「同じ原因のほかの形」の `SyncMap.load` が、既定と `-O0` の 5 回ずつで、全体の半分以下の書き込みの後に返る。
- [ ] `node tests/tzroutine_runtime.mjs` が、`rw_late_reader` と B の子プロセスを含めて通る。`rw_writers_first`（書き手が 2 つ待つ間に来た読み手は、その 2 つの後に入る）は、変えずに通る。
- [ ] `node tests/features.mjs target/debug/tsuzuri sync_types` と `node tests/tzroutine_wasm.mjs target/debug/tsuzuri` が、足した関数を含めて通る。
- [ ] 静かな計算機で D1 の表の 4 つの条件を測り直し、読みの回数と書きの回数が、どちらも今の 8 割以上になる（共有の CI には入れない。1・16 の読みは、今がほぼ 0 なので比べない）。

## 対象外

- `Mutex` と `Semaphore` の順。どちらも、順を保証しないことが文書にある。
- 書き手が出るたびに、待つ書き手を全員起こすこと。
