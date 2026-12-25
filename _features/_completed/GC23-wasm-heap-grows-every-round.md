# GC23: 一時配列をまとめて作って捨てるループが、WebAssembly でだけ 1 回ごとにヒープを伸ばし、約 200 KB しか使わないのに 195 回で中断する

| 項目 | 内容 |
| --- | --- |
| ID | GC23 |
| 分類 | 不具合（WebAssembly のヒープの、空きブロックを選ぶ規則。メモリが足りるプログラムの中断） |
| 優先度 | P1（同時に使うデータが約 200 KB の普通のループが、wasm32 と wasm64 の既定の設定で、200 回ほどで `allocation failed` になる。native では中断しない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 関連 | PM05・PM20・F11 |
| 親 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 状態 | done |
| 起票 | 2026-12-23（実物のヒープに、確保の順序と大きさを変えた列を網羅的に与えて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64、Node.js 26.15.1。「進め方」1 の修正は、ソースの複製に当て、ヒープの 4 つのテストと `matrix` で確かめた。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（ヒープの中の規則だけを変える。言語の意味、公開の API、16 MiB の上限は変わらない） |
| 影響 | `--target wasm32` と `--target wasm64` の全部の最適化レベル（既定の allocator）。`--wasm-feature threads` も同じヒープのテキストを使う（再現プログラムでは確かめていない）。native は影響を受けない |
| 主な影響ファイル | `src/runtime/heap-wasm.ll` と `src/runtime/heap-wasm64.ll`（どちらも `@tz.heap.alloc_slow` と `@tz.slab.alloc_page`）, `tests/wasm_heap.mjs`（新しいケースと注釈）, `tests/fixtures/heap_churn/Main.tz`, `tests/features.mjs`（`heap_churn`）, `docs/architecture/05-llvm-wasm-and-abi.md`, `README.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）: 1 回の終わりに残るのは、`digests` に入れた 100 バイトの配列だけです。毎回 1 を 2 個足し、最後に回数を足すので、`rounds count` は `3 * count` です。

```text
def bytes :: i64 -> [ubyte] = \size -> Array.create size 1

/// 1 回ごとに、4,000 バイトの部品 20 個と 100,000 バイトの結果 1 個を作って解放し、100 バイトの要約 1 個だけを残す
export def rounds :: i64 -> i64 = \count ->
    let mut digests: Vec<[ubyte]> = Vec.with_cap count
    let mut total = 0
    for r in 0 ..< count do
        let parts = Array.init 20 (\_ -> bytes 4000)
        Vec.push (bytes 100) digests
        let joined = bytes 100000
        total = total + parts[r % 20][r] as i64 + joined[r] as i64
    total + digests.length

test "100 rounds" = assert (rounds 100 == 300)
test "300 rounds" = assert (rounds 300 == 900)
```

- 実際の結果: `tsuzuri test Main.tz`（native）は 2 件とも成功します。`--target wasm32` と `--target wasm64` では 2 件目が失敗します。

```text
$ tsuzuri test Main.tz --target wasm32
ok 1 - Main 100 rounds
not ok 2 - Main 300 rounds
  failure: trapped or exited with code 1

1 passed; 1 failed; 0 ignored
```

`tsuzuri build Main.tz --target wasm32` の `.wasm` で、毎回新しいインスタンスの `tz_rounds` を呼んだ後の線形メモリの大きさは、回数に比例します。

| 回数 | 50 | 100 | 150 | 194 | 195 |
| --- | --- | --- | --- | --- | --- |
| 線形メモリ | 4.94 MiB | 8.81 MiB | 12.63 MiB | 16.00 MiB | 中断（`RuntimeError: unreachable`） |

同時に使うバイト数の最大は、100 回で 191,600、150 回で 197,400 です（`--allocator counting`）。`-O0`、`-O0 --backend llvm`、`-O3`、`--target wasm64` も、194 回まで値を返し、195 回で中断します。`--trap-info` の位置表では、中断の種類は `allocation failed` です。`--wasm-max-memory 64MiB` を付けても、800 回で 62.50 MiB になり、900 回で中断します。

- 期待する結果と根拠: 同時に使うデータが上限よりずっと小さいので、何回でも完走するはずです。
  - `tests/fixtures/heap_churn/Main.tz` の 3〜6 行（一時配列が 1 回に 1 個の形）: 「At most 3 MB are live at a time, so the program must run any number of rounds in a heap of 16 MiB.」
  - `tests/wasm_heap.mjs` の 991〜992 行: 「Here the number of holes stays about the number of sizes, and the heap stays within twice the largest temporary and the kept blocks.」
  - `docs/architecture/05-llvm-wasm-and-abi.md` の「WASM」: 「生きているデータより大きなヒープを使うことがあります。」 大きくなることは認めていますが、回数に比例して伸びるとは書いていません。

- 原因（行番号は HEAD `53d32133` の `src/runtime/heap-wasm.ll` のもの。`heap-wasm64.ll` にも同じ規則があります）:

`@tz.heap.alloc_slow` は、528 バイトを超える空きブロックを番地の低い順に探します（394〜430 行）。次の 3 つがすべて成り立つ空きブロックは、要求が入る大きさでも使わずに、次へ進みます（`%keep`、417〜424 行）。

1. 切った残りが 64 KiB 以上になる
2. その残りが、要求の 4 倍以上になる
3. 大きさが、最近の最大の要求（`@tz.heap.largest`）の 2 倍以下である

1 回の探索で見送る個数に上限がないので、全部の空きブロックが当てはまると、要求は終端から取られます（452〜454 行、431〜441 行）。上のプログラムは、次のように進みます。大きさは 16 バイトのヘッダーを含みます。

1. 1 回目の部品（4,016 バイトが 20 個）、要約（128 バイト）、`joined`（100,016 バイト）が、この順に終端に置かれます。
2. 回の終わりに部品が全部解放され、80,320 バイトの空きブロック 1 個になります。上に要約が残るので、終端には返りません。
3. 2 回目の部品がこの空きブロックを切ると 76,304 バイト余り、空きブロックの半分（40,160 バイト）は `joined` の要求より小さいので、3 つとも当てはまります。部品 20 個は、どれも終端に置かれます。
4. `joined` は 80,320 バイトに入らないので、やはり終端に置かれます。2 回目の終わりには、80,320 バイトの空きブロックが 2 個になります。

3 回目からも同じなので、空きブロックは 1 回に 1 個ずつ増えます。ヒープが上限に達すると、部品は見送った空きブロックを切って使いますが（447〜451 行）、`joined` が入る空きブロックはないので、確保に失敗します。空きブロックを切らずに残すのは次の大きい要求のためですが（411〜416 行の注釈）、`joined` はそのどれにも入りません。
0〜64 バイトのブロックのページを取る `@tz.slab.alloc_page` にも同じ規則があります（541〜554 行。`heap-wasm64.ll` の `%keep` は 553 行）。

- 同じ原因のほかの形: 1 回に作るものと順序を変えて、`rounds` と同じループを wasm32 の既定の設定で 3,000 回まで動かしました。「直した規則」は、「進め方」1 の修正を当てたヒープで、同じプログラムを動かした結果です。

| 1 回に作るもの（作る順。最後まで残すものに「残す」と書く） | HEAD | 直した規則 |
| --- | --- | --- |
| 4,096 バイト 80 個（640 × 480 の画像を 64 × 64 に分けたもの）、残す 128 バイト、1,228,800 バイト | 44 回で中断 | 3,000 回完走、3.31 MiB |
| 1,500 バイト 100 個、残す 100 バイト、1,000,000 バイト | 96 回で中断 | 3,000 回完走、2.69 MiB |
| 4,000 バイト 20 個、残す 100 バイト、60,000 バイト（空きブロックに入る） | 完走するが、上限の 16.00 MiB まで伸びる | 1.63 MiB |
| 100,000 バイト、4,000 バイト 20 個、残す 100 バイト | 完走するが、上限の 16.00 MiB まで伸びる | 1.69 MiB |
| 64 バイト 2,000 個（`@tz.slab.alloc_page`）、残す 100 バイト、200,000 バイト | 完走するが、13.44 MiB まで伸びる | 1.94 MiB |

部品の合計が 64 KiB より小さい形（3,000 バイト 20 個）や、部品が 4 個の形（20,000 バイト 4 個）は、条件の 1 か 2 が成り立たないので、HEAD でも 1.63 MiB のままです。

- 見つけ方: ヒープのアルゴリズムを Lean 4 に写して `malloc`・`free`・`realloc` の列を列挙したときは、ブロックの重なりやリストの不整合は見つかりませんでした。次に、実物のヒープに 1 回分の確保の形をくり返し与え、回数とともに伸び続ける形を探しました。部品の個数（8〜200）と大きさ（1,000〜16,000 バイト）、大きい配列（100,000〜2,000,000 バイト）、作る順（6 通り）を変えた 336 通りを 300 回ずつ動かすと、HEAD では 27 通りが中断し、直した規則では 0 通りです。[GC23-appendix-model.md](GC23-appendix-model.md) は、探索と解放の規則だけを写したモデルで、今の規則では空きブロックが 1 回に 1 個増え、直した規則では 2 個を超えないことを示します。

## 進め方

1. `src/runtime/heap-wasm.ll` と `src/runtime/heap-wasm64.ll` の `@tz.heap.alloc_slow` と `@tz.slab.alloc_page` で、2 個目からの空きブロックを見送る回数を制限します。1 個目を見送る規則は変えません。
   - **数える値**: 新しい大域変数 `@tz.heap.skipped` に、空きブロックがあるのに終端に置いたバイト数を足します。足す場所は、`@tz.heap.alloc_slow` の `topallocated`、`@tz.heap.free` が 0 でないときの `allocated`、`@tz.slab.alloc_page` の `from_top_pref` です。値が 16,384 を超えたら、もう足しません（足し続けると桁があふれ、0 に近い値に戻ります）。
   - **0 に戻す場所**: 64 KiB 以上の要求が空きブロックに入ったとき（`@tz.heap.alloc_slow` の `reuse`）です。残しておいた空きブロックが役に立っているので、また見送れるようにします。
   - **判定**: 2 個目からの見送りは、`@tz.heap.skipped` と要求の合計が 16,384 以下のときだけ許します。超えるときは探索をやめ、最初に見送った空きブロック（番地が一番低いもの）を切ります。

   次は `heap-wasm.ll` の変更の中心です。`%advance` の `%heldnext` は、`%hold` から `%block` を、`%another` から `%held` を受け取ります。`heap-wasm64.ll` では `i32` が `i64` になります。

```llvm
hold:
  %unheld = icmp eq i32 %held, 0
  br i1 %unheld, label %advance, label %another
another:
  %skipped = load i32, ptr @tz.heap.skipped
  %sum = add i32 %skipped, %needed
  %allowed = icmp ule i32 %sum, 16384
  br i1 %allowed, label %advance, label %reuseheld
```

   `--wasm-feature threads` は同じ関数を使うので、`src/runtime/heap-wasm-threads.ll` は変えません。注釈（26〜32 行、411〜416 行、427 行）は新しい規則に直します。

   次の 2 つの案は採りません。
   - 見送る規則を消す案: `tests/wasm_heap.mjs` の 804〜809 行の、大きい空きブロックに次の大きい要求が戻るケースが失敗します。
   - 見送るのを 1 回の探索で 1 個までにする案: 再現プログラムは直りますが、今動いているプログラムが中断します。次の `layers` は、HEAD では 300 回まで 12.63 MiB で動きます。この案では、残す 100 バイトが 4,000,000 バイトの空きブロックを切るので、2 回目で中断します（付録の `one_breaks_layers`）。「進め方」1 の規則では、HEAD と同じ 12.63 MiB です。

```text
def bytes :: i64 -> [ubyte] = \size -> Array.create size 1

/// 1 回ごとに、4,000,000 バイトの配列 3 個と、それぞれの後に 100 バイトの要約 1 個を作る
export def layers :: i64 -> i64 = \count ->
    let mut digests: Vec<[ubyte]> = Vec.with_cap (3 * count)
    let mut total = 0
    for r in 0 ..< count do
        let all = Array.init 3 (\_ -> { let layer = bytes 4000000; Vec.push (bytes 100) digests; layer })
        total = total + all[r % 3][r] as i64
    total + digests.length
```

2. `tests/wasm_heap.mjs` にケースを足します。今あるケースは、変えずに通ります。789〜795 行の注釈は新しい規則に直します。
   - 「部品 k 個、残すブロック、大きい配列を確保し、残すブロック以外を解放する」を 300 回くり返し、空きブロックが 2 個以下で、ヒープが「残したブロックの合計と、1 回分の部品と大きい配列の合計の 2 倍」以下であることを確かめます。形は（4,000 バイト 20 個、100、100,000）、（4,096 バイト 80 個、128、1,228,800）、（1,500 バイト 100 個、100、1,000,000）の 3 つです。HEAD では、どれも途中で中断します。
   - 「4,000,000 バイトと残す 100 バイトを 3 回確保し、4,000,000 バイトの 3 個を解放する」を 300 回くり返し、最後のヒープの大きさ（終端から始まりを引いた値）が 12,115,248 バイト（3 × 4,000,016 + 900 × 128）であることを確かめます。HEAD でも通るケースで、上の 1 個までにする案を防ぎます。
3. `tests/fixtures/heap_churn/Main.tz` に「現状」の `bytes` と、`rounds` を `grouped` の名前で足し、`tests/features.mjs` の `heap_churn` に `["grouped", [3000n], 9000n]` を足します。このスイートは、線形メモリが 8 MiB を超えると失敗します。直した規則では、`churn` と `steady_churn` の後に同じインスタンスで呼んでも、5.31 MiB のままです。
4. `docs/architecture/05-llvm-wasm-and-abi.md` の「WASM」（131 行）の、飛ばしたブロックを「覚えながらリストを先へ進み」から後の 2 文を新しい規則に直し、`node scripts/gen-docs.mjs` で `docs/architecture.md` を作り直します。`README.md` の `tests/wasm_heap.mjs` の説明（1338 行の「穴を複数残す確保」）も直します。利用者向けの `tsuzuri-docs` の「メモリレイアウトとアロケータ」は、規則の詳細を書いていないので変えません。

ほかの使い方のメモリは、次のとおりです。

- `tests/wasm_heap.mjs` の `boundedLiveCases` の 12 通りの線形メモリは、4.06〜6.38 MiB（HEAD は 4.25〜9.69 MiB）で、どれも HEAD 以下です。
- 1 回分の形（同時に使うデータは最大 5 MB）を乱数で作った 4,500 通りを 400 回ずつ動かすと、HEAD では 299 通り、直した規則では 0 通りが中断します。
- 同時に使うデータが 6〜11 MB の 2,400 通りでは、HEAD で 275 通り、直した規則で 3 通りが中断します。3 通りのうち 1 通りは、HEAD では中断しません。どの形でも HEAD 以下になるわけではありません。

## 受け入れ条件

- [x] 「現状」のプログラムの `tsuzuri test` が、`--target wasm32` と `--target wasm64` で 2 件とも成功する（`2 passed; 0 failed; 0 ignored` × 2）。
- [x] `tsuzuri build Main.tz --target wasm32` の `tz_rounds(3000n)` が、`-O0` と `-O3` で 9000 を返し、線形メモリが 2 MiB 以下である（どちらも `1,769,472` bytes = `1.69 MiB`）。
- [x] 進め方 2 の部品の 3 つの形が、`node tests/wasm_heap.mjs both`（wasm32 と wasm64、`-O0` と `-O3`）で通る。`grouped` を足した `heap_churn` が通る（`features: 3 cases passed`）。
- [x] 規則の目的が残る: `tests/wasm_heap.mjs` の今あるケースが、1 つも変えずに通る。`node tests/features.mjs target/debug/tsuzuri matrix` が、既定の上限の 16 MiB で通る（`features: 529 cases passed`）。
- [x] 今動いているプログラムが動く: `layers` を `--target wasm32` でビルドした `tz_layers(300n)` が 1200 を返し、線形メモリが 13 MiB 以下である（`-O0`・`-O3` とも `13,238,272` bytes = `12.63 MiB`）。
- [x] `node tests/wasm_memory.mjs target/debug/tsuzuri` と `node tests/wasm_threads.mjs target/debug/tsuzuri` が通る。

## 対象外

- 空きブロックの数に比例して遅くなる確保と解放（PR78）。
- 小さくした `Vec` や文字列のメモリが返らないこと（PR82）。
- 大きさと寿命が不規則なプログラムの断片化を、どの場合にもなくすこと。

## 実装と検証（2026-12-25）

`@tz.heap.alloc_slow` および `@tz.slab.alloc_page` における 2 個目以降の空きブロック見送り上限（16 KiB 予算 `@tz.heap.skipped`）を実装しました。

### 主な変更
- `src/runtime/heap-wasm.ll` / `src/runtime/heap-wasm64.ll`:
  - `@tz.heap.skipped`（`i32` / `i64`、初期値 `0`）を追加。
  - `@tz.heap.count_skipped` 補助関数を追加し、空きブロックがあるのに終端へ配置したバイト数を加算（16,384 を超えたら `16385` で飽和させてオーバーフローを防止）。`alloc_slow` の `topallocated`、`allocated`（`@tz.heap.free != 0` 時）、`slab.alloc_page` の `from_top_pref` から呼び出し。
  - `alloc_slow` の `reuse` でリクエスト容量が `65536` 以上のとき `@tz.heap.skipped` を `0` にリセット。
  - `alloc_slow` および `slab.alloc_page` の `hold` で、2 個目以降の見送りは `@tz.heap.skipped <= 16384` かつ `needed <= 16384 - skipped` のときのみ許可し、超過時は `%reuseheld` で最初に見送った空きブロックを切り出す。
  - 冒頭コメントおよび `alloc_slow` 内コメントを更新。`src/runtime/heap-wasm-threads.ll` は同一関数を共有するため変更なし。
- `tests/wasm_heap.mjs`: 冒頭コメントを更新し、`grouped` 3 パターン（300 回、空きブロック `<= 2`、メモリ上限検証）と `layers`（300 回、`probe_end - start == 12,115,248`）を追加。
- `tests/fixtures/heap_churn/Main.tz` / `tests/features.mjs`: `bytes`・`grouped` と `["grouped", [3000n], 9000n]` を追加。
- `docs/architecture/05-llvm-wasm-and-abi.md` / `README.md`: 見送り上限規則の説明を更新（`docs/architecture.md` の再生成は train 統合フェーズで実施）。

### 検証コマンドと結果
- `sh scripts/check-runtime-includes.sh`: `runtime includes are tracked: 72 files`
- `cargo fmt --all -- --check`: 通過
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 通過
- `node scripts/slot.mjs -- cargo build --locked`: 通過
- `node tests/wasm_heap.mjs both`: wasm32 / wasm64 とも O0/O3 で通過
- `node tests/features.mjs target/debug/tsuzuri heap_churn`: `3 cases passed`（8 MiB 上限内）
- `node tests/features.mjs target/debug/tsuzuri matrix`: `529 cases passed`（WASM threads の `mul_parallel` を含む）
- `node tests/wasm_memory.mjs target/debug/tsuzuri`: O0/O3 全項目通過
- `node tests/wasm_threads.mjs target/debug/tsuzuri`: O0/O3 全項目通過
- `GC23` 再現プログラム:
  - `tsuzuri test --target wasm32` / `--target wasm64`: どちらも `2 passed; 0 failed; 0 ignored`
  - `tz_rounds(3000n)`: `-O0`・`-O3` とも `9000`、`1,769,472` bytes（`1.69 MiB`）
  - `tz_layers(300n)`: `-O0`・`-O3` とも `1200`、`13,238,272` bytes（`12.63 MiB`）

### 備考・申し送り
- `src/runtime/` のシンボル名 `tz_*` は一切変更していません。
- `tsuzuri-docs` は変更不要です（チケット記載どおり規則の詳細を記述していないため）。
- `node scripts/gen-docs.mjs --check` は train 統合フェーズで実施予定です。
