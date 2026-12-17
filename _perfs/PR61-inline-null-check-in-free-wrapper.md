# PR61: native の `@tz.free` の入口で null を判定し、ムーブ済みの値への解放呼び出しがランタイムへ届かないようにする

| 項目 | 内容 |
| --- | --- |
| ID | PR61 |
| 分類 | 実行速度（ランタイムの小さい変更。Wave 6 の子チケット。[PR62](PR62-static-drop-plan-for-moved-values.md) が入るまでの対症療法で、Wave の締めくくりで残すかを決める） |
| 優先度 | P0（既定のビルドで、`regex` の `Tsuzuri (FP)` の実行命令数が 34% 減ることを IR の差し替えで確かめてある。変更は数行） |
| 規模 | S |
| 依存 | [PW04](_completed/PW04-wave4-idiomatic-functional-performance-parity.md), ([PX07](PX07-owned-handoff-and-drop-measurement.md)) |
| 後続 | [PR62](PR62-static-drop-plan-for-moved-values.md), [PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) |
| 関連 | [PM11](_completed/PM11-small-allocator-inline-fast-path.md)（小アロケータの確保側の高速経路のインライン化）, [PM29](_completed/PM29-non-escaping-ce-thunk-and-small-buffer-stack-promotion.md)（`"alloc-family"="tz_small"` による確保と解放の対消滅）, [PB45](_completed/PB45-elide-static-dead-drops-and-nonrecursive-loop-blocks-in-ir.md)（静的に不要な解放の省略）, [PB49](_completed/PB49-dominant-codegen-unit-deterministic-split.md)・[PB50](_completed/PB50-finer-thinlto-partitions-for-edit-rebuilds.md)（自動 ThinLTO の分割） |
| 親 | [PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) |
| 状態 | todo |
| 起票 | 2026-12-17（`benchmarks/algorithm` の `Tsuzuri (FP)` の調査に基づく起票。HEAD `97017e1f`、コンパイラ SHA-256 `abe82e4a…`。独立レビューは未実施） |
| 承認 | 不要（ランタイムの内部関数の変更で、言語の意味・公開 ABI・解放の回数と順序を変えない。判断を D1〜D3 に記録する） |
| 改善する劣位 | コンパイラは、ムーブした値の格納場所にゼロを書き、スコープの出口で全フィールドに `@tz.free` を無条件に出力する。不要な呼び出しを消す仕事は LLVM に任せている。既定のビルド（`-O3` で IR が 192 KiB 以上のときの自動 ThinLTO）では LLVM がこれを消しきれず、`regex` の `tsuzuri_fp` は 1 サンプルあたり 1,867,766 回、`deflate` の `tsuzuri_fp` は 362,687 回の `free(NULL)` を実行する。native の既定のアロケータの `@tz.free` は null を判定せずに `noinline` の `tz_small_free` を呼ぶので、null でも表引きと libc の `free` まで進む |
| 手本にする既存実装 | `src/runtime/heap-counting.ll:23-26`（`@tz.free` の入口の null 判定）、`src/runtime/heap-wasm.ll:882`・`src/runtime/heap-host.ll:30`（同じ判定） |
| 主な影響ファイル | `src/runtime/heap-small-native.ll`, `src/runtime/heap-native.ll`, `src/runtime/heap-wasm-threads.ll`, `tests/small_allocator.mjs`, `tests/allocator.mjs`, `tests/allocator.rs`, `docs/architecture/05-llvm-wasm-and-abi.md` |
| 計測対象 | `node benchmarks/run-handoff.mjs --suite algorithm`（1 サンプルあたりの実行命令数と `free(NULL)` の回数、2 つの LTO 構成）、`benchmarks/algorithm/run.mjs`（`tsuzuri`・`tsuzuri_fp` の時間と `__text` の大きさ）、`benchmarks/run-apps.mjs`（遅くならないことの確認） |

## 実装者向け早見

- 変えるのは、ランタイムの `@tz.free` の定義です。入口で `icmp eq ptr %pointer, null` を判定し、null ならそのまま戻ります。null でないときだけ、今までの解放関数を呼びます。
- 対象は、null を判定していない 3 つの変種です。`src/runtime/heap-small-native.ll:19`、`src/runtime/heap-native.ll:17`、`src/runtime/heap-wasm-threads.ll:20` です。ほかの変種（`heap-counting.ll:23`、`heap-host.ll:30`、`heap-wasm.ll:882`、`heap-wasm64.ll:894`）は、すでに入口で判定しています。
- このチケットは対症療法です。解放を出力しないようにする変更は [PR62](PR62-static-drop-plan-for-moved-values.md) で行います。`PR62` の後にこの判定を残すかは、Wave の締めくくりで計測して決めます（D3）。
- **最初に読む**: `src/runtime/heap-small-native.ll` の全体、`src/runtime/heap-counting.ll:23-30`、`src/runtime/heap-small.c:262-266`。

## 目的

1. 既定のビルドで、ムーブ済みの値（null）への解放が、関数呼び出しにならずに比較と分岐 1 組で終わるようにする。
2. `"alloc-family"="tz_small"` による確保と解放の対消滅（PM29）を保つ。
3. null でない値の解放の速さと、成果物のサイズを大きく変えない。

## 着手条件と停止条件

### 着手条件

- [PX07](PX07-owned-handoff-and-drop-measurement.md) が `done` であること（before の値を `target/perf/PR61-before` に取る）。

### 停止条件

- **S1**: `tests/small_allocator.mjs` の対消滅の検査、または `tests/call_specialization.rs` の `standard_maybe_result_continuations_use_allocation_free_workers` のように確保が 0 回であることを確かめるテストが、この変更で失敗する場合。`allockind("free")` を付けたまま判定を入れる書き方（D1）へ切り替えても直らなければ、止めて報告する。
- **S2**: `benchmarks/run-apps.mjs` の 11 種目、または `benchmarks/algorithm` の命令型 `tsuzuri` のいずれかで、同じ計測機の 9 サンプルの中央値が 2% を超えて遅くなる場合。
- **S3**: `benchmarks/algorithm` の 6 つの実行ファイルのいずれかで、`__text` が 4 KiB を超えて増える場合。

## 現状と計測

計測条件は [PX07](PX07-owned-handoff-and-drop-measurement.md) の「現状と計測」と同じです（2026-12-17、Apple M1 Max、コンパイラ SHA-256 `abe82e4a…`、Apple clang 21.0.0）。

- 既定のビルドは、`-O3` で IR が 192 KiB 以上のとき自動で ThinLTO になります（`src/driver.rs:5598-5616`、`src/driver/units.rs:122`）。`regex` の `tsuzuri_fp` は 16 個の unit に分かれます。
- unit に分けたビルドでは、ムーブ済みの値への `@tz.free` が最適化の後も残ります。`find_at` には解放の呼び出し箇所が 72 個あります。`--lto full` では、同じプログラムの `free(NULL)` が 1 サンプルあたり 13 回まで減ります。
- 分割で消えなくなる機構は特定していません。unit の宣言 `declare hidden void @tz.free(ptr allocptr)` には定義の `allockind("free")` がありませんが、宣言に属性を補っても命令数は変わりませんでした（95.86 M → 96.21 M）。

`@tz.free` の定義を、入口で null を判定して `alwaysinline` にした版へ差し替えて測った値（既定のビルドの unit `u00000.ll` を、`TSUZURI_CLANG` に置いた `clang` という名前のラッパーの中で書き換えた）:

| スイート・実装 | 既定の命令数 | 差し替え後の命令数 | `--lto full` の命令数 |
| --- | ---: | ---: | ---: |
| `regex` `tsuzuri` | 31.45 M | 31.44 M | 31.60 M |
| `regex` `tsuzuri_fp` | 95.86 M | 62.90 M（−34.4%） | 66.83 M |
| `deflate` `tsuzuri` | 113.46 M | 113.55 M | 116.75 M |
| `deflate` `tsuzuri_fp` | 162.88 M | 152.78 M（−6.2%） | 153.22 M |
| `dijkstra` `tsuzuri` | 79.56 M | 79.81 M | 74.88 M |
| `dijkstra` `tsuzuri_fp` | 129.71 M | 130.04 M | 126.30 M |

時間（21 サンプルの中央値、1 回の実行、ms。負荷平均 40〜50 での計測なので参考値）:

| 種目 | 命令型（既定） | FP（既定） | FP（差し替え後） | FP（`--lto full`） |
| --- | ---: | ---: | ---: | ---: |
| `regex_dfa` | 2.96 | 10.10 | 5.41 | 5.99 |
| `regex_captures` | 0.54 | 1.09 | 0.73 | 0.80 |
| `deflate_fast` | 2.06 | 2.93 | 2.52 | 2.57 |

`__text` の大きさ（B）:

| スイート・実装 | 既定 | 差し替え後 | 増分 |
| --- | ---: | ---: | ---: |
| `regex` `tsuzuri` | 98,708 | 100,436 | +1,728 |
| `regex` `tsuzuri_fp` | 191,316 | 194,388 | +3,072 |
| `deflate` `tsuzuri` | 71,700 | 72,340 | +640 |
| `deflate` `tsuzuri_fp` | 82,900 | 83,412 | +512 |
| `dijkstra` `tsuzuri` | 66,900 | 67,540 | +640 |
| `dijkstra` `tsuzuri_fp` | 83,924 | 84,884 | +960 |

`examples/hello` の `__text`（404 B）は変わりませんでした。

## 変えてはいけない意味

1. 解放の回数と順序を変えない。null でないポインタは、今までと同じ解放関数に同じ引数で渡す。
2. `--allocator counting` の統計を変えない。`heap-counting.ll` は今も null を数えない（`heap-counting.ll:24-26`）。
3. SSO の文字列、PB45 の非所有の値、スタックフレームの値は、今も `@tz.free` に届かない（`src/llvm/emitter_expr.rs:3974`・`3990-4001`・`8309`、`src/llvm_frame.rs:1686`）。この前提を変えない。
4. WebAssembly（`wasm32`・`wasm64`・threads）と 5 ホストで同じ意味にする。IR は決定的に保つ。

## 仕様

- `src/runtime/heap-small-native.ll` の `@tz.free` を次の形にする。

  ```llvm
  define internal void @tz.free(ptr allocptr %pointer) nounwind alwaysinline allockind("free") "alloc-family"="tz_small" {
  entry:
    %null = icmp eq ptr %pointer, null
    br i1 %null, label %done, label %release
  release:
    call void @tz_small_free(ptr %pointer)
    br label %done
  done:
    ret void
  }
  ```

- `src/runtime/heap-native.ll:17` の `@tz.free` も、入口で null を判定してから libc の `free` を呼ぶ形にする。
- `src/runtime/heap-wasm-threads.ll:20` の `@tz.free` は、ロックを取る前に null を判定する。
- 判定を足した 3 つの定義に `alwaysinline` を付ける。呼び出し側に残るのは、比較と分岐と、null でないときの呼び出しになる。

## 設計

- 呼び出し箇所ごとに判定を出力する方法（コンパイラ側の変更）は取りません。IR の行数が増え、[PR62](PR62-static-drop-plan-for-moved-values.md) が呼び出しそのものをなくすからです。
- `alwaysinline` と `allockind("free")` を同じ関数に付けると、インライン化の前に LLVM が対消滅を判定できます。インライン化の後は、`tz_small_free` 側の `allockind("free")`（`src/runtime/heap-small.ll:263` 付近の定義）が同じ役割を持ちます。起票時の実験は `allockind("free")` を外した定義で測ったので、付けたままの定義で対消滅のテストと命令数を確かめ直します（D1）。
- ThinLTO の unit では、`@tz.free` の定義は unit `u00000` にあり、利用者の関数は別の unit にあります。`alwaysinline` の関数は ThinLTO のインポートで呼び出し側へ入ります。起票時の実験でこの経路の効果を確かめてあります。

## 実装手順

1. `node benchmarks/run-handoff.mjs target/release/tsuzuri --suite algorithm --metrics target/perf/PR61-before` で before を取る。
2. 「仕様」の 3 つの定義を変える。`heap-small-native.ll` は手書きのファイルで、`src/runtime/generate_heap.py` が作るのは `heap-small.ll` だけなので、再生成は要らない。確認: `sh scripts/check-runtime-includes.sh` が通る。
3. 確認: `cargo nextest run --locked --test suite_ownership --test suite_frontend --test suite_codegen allocator:: computations:: call_specialization::` と `node tests/small_allocator.mjs target/debug/tsuzuri`、`node tests/allocator.mjs target/debug/tsuzuri` が通る。
4. Native と WASM の `-O0`・`-O3` で、`node tests/primitives.mjs`・`node tests/json.mjs`（`live == 0` を確かめるスイート）を通す。
5. after を `target/perf/PR61-after` に取り、`node benchmarks/metrics.mjs report target/perf/PR61-after --baseline target/perf/PR61-before` の表を完了報告に添える。`benchmarks/algorithm/run.mjs` と `benchmarks/run-apps.mjs` も 9 サンプルで測り、S2・S3 を判定する。
6. `docs/architecture/05-llvm-wasm-and-abi.md` の「allocator の選択（F13）」に、`@tz.free` が入口で null を判定することを書く。

## テスト計画

- IR の検査（`tests/small_allocator.mjs` または `tests/allocator.mjs` に足す）: native の既定のアロケータでビルドした IR の `@tz.free` の定義に、`icmp eq ptr %pointer, null` と `alwaysinline` があること。
- 実行の検査: `Vec` を持つレコードをムーブしてからスコープを抜けるプログラムを、native の `-O0`・`-O3`、`wasm32`、`--allocator counting` で実行し、出力と `live == 0` が変更前と同じであること。
- 既存の対消滅のテスト（PM29）と、確保回数を確かめるテストが変更なしで通ること。
- サニタイザ: `TSUZURI_ASAN=1 node tests/user_drop.mjs target/debug/tsuzuri` が通ること。

## ドキュメント

- [docs/architecture/05-llvm-wasm-and-abi.md](../docs/architecture/05-llvm-wasm-and-abi.md) の「allocator の選択（F13）」を更新する。Wave の締めくくりで `docs/architecture.md` を再合成する。
- 利用者から見える振る舞いは変わらないので、`docs/language.md` と `Tsuzuri-Reference` の更新は要らない。

## 受け入れ条件

- [ ] native の既定のアロケータ、`heap-native.ll`、`heap-wasm-threads.ll` の `@tz.free` が、入口で null を判定する。
- [ ] 既定のビルドの `regex` `tsuzuri_fp` で、libc に届く `free(NULL)` が 1 サンプルあたり 100 回未満になり、実行命令数が before より 25% 以上減る。
- [ ] `benchmarks/algorithm` の命令型 `tsuzuri` と `benchmarks/run-apps.mjs` が遅くならない（S2）。`__text` の増分が S3 の範囲に入る。
- [ ] 対消滅と確保回数のテスト、`live == 0` のスイート、サニタイザのスイートが通る。
- [ ] `sh scripts/check-runtime-includes.sh` が通る。

## 落とし穴

- ランタイムの `.ll` は、ビルド時に埋め込まれる経路と、事前ビルドのキャッシュの経路があります。変更後は `TSUZURI_CACHE_DIR` を空のディレクトリにして測ります。古いランタイムのオブジェクトがキャッシュから返ると、変更が効いていないように見えます。
- `tz_small_free` は unit に分けると `@tz.rt.tz_small_free` という名前になります。IR の検査は、呼び出し先の名前を固定の文字列で探さないでください。
- `alwaysinline` を付けると、`-O0` でも判定が呼び出し側に入ります。`-O0` の fast バックエンド（`--backend fast`）が `alwaysinline` の内部関数を扱えることを、`node tests/fast_backend.mjs target/debug/tsuzuri` で確かめます。

## 対象外

- 解放呼び出しを出力しないようにすること（[PR62](PR62-static-drop-plan-for-moved-values.md)）。
- 自動 ThinLTO の分割の規則を変えること（PB49・PB50 の範囲）。
- unit の宣言に `allockind` などの属性を引き継ぐこと。起票時の実験では効果がなかったので、このチケットでは扱わない。

## 決定事項

- **D1**（委任で決定）: 判定は `@tz.free` の定義に入れ、`alwaysinline` と `allockind("free")` を両方付ける。対消滅のテストが失敗するときは、`allockind("free")` を外して `tz_small_free` 側の属性に任せる形にする。
- **D2**（委任で決定）: 対象は null を判定していない 3 つの変種だけにする。すでに判定している変種には `alwaysinline` を足さない。WebAssembly のコードサイズへの影響を測っていないためである。
- **D3**（委任で決定）: この判定は [PR62](PR62-static-drop-plan-for-moved-values.md) までの対症療法として入れる。`PR62` の後に残すかは、[PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) の締めくくりで、判定あり・なしの実行命令数と `__text` を測って決める。
