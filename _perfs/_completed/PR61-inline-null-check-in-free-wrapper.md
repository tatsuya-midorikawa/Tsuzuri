# PR61: native の `@tz.free` の入口で null を判定し、ムーブ済みの値への解放呼び出しがランタイムへ届かないようにする

| 項目 | 内容 |
| --- | --- |
| ID | PR61 |
| 分類 | 実行速度（ランタイムの小さい変更。Wave 6 の子チケット。[PR62](../PR62-static-drop-plan-for-moved-values.md) が入るまでの対症療法で、Wave の締めくくりで残すかを決める） |
| 優先度 | P0（既定のビルドで、`regex` の `Tsuzuri (FP)` の実行命令数が 34% 減ることを IR の差し替えで確かめてある。変更は数行） |
| 規模 | S |
| 依存 | [PW04](PW04-wave4-idiomatic-functional-performance-parity.md), ([PX07](PX07-owned-handoff-and-drop-measurement.md)) |
| 後続 | [PR62](../PR62-static-drop-plan-for-moved-values.md), [PW06](../PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) |
| 関連 | [PM11](PM11-small-allocator-inline-fast-path.md)（小アロケータの確保側の高速経路のインライン化）, [PM29](PM29-non-escaping-ce-thunk-and-small-buffer-stack-promotion.md)（`"alloc-family"="tz_small"` による確保と解放の対消滅）, [PB45](PB45-elide-static-dead-drops-and-nonrecursive-loop-blocks-in-ir.md)（静的に不要な解放の省略）, [PB49](PB49-dominant-codegen-unit-deterministic-split.md)・[PB50](PB50-finer-thinlto-partitions-for-edit-rebuilds.md)（自動 ThinLTO の分割） |
| 親 | [PW06](../PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) |
| 状態 | done |
| 起票 | 2026-12-17（`benchmarks/algorithm` の `Tsuzuri (FP)` の調査に基づく起票。HEAD `97017e1f`、コンパイラ SHA-256 `abe82e4a…`。独立レビューは未実施） |
| 承認 | 不要（ランタイムの内部関数の変更で、言語の意味・公開 ABI・解放の回数と順序を変えない。判断を D1〜D3 に記録する） |
| 改善する劣位 | コンパイラは、ムーブした値の格納場所にゼロを書き、スコープの出口で全フィールドに `@tz.free` を無条件に出力する。不要な呼び出しを消す仕事は LLVM に任せている。既定のビルド（`-O3` で IR が 192 KiB 以上のときの自動 ThinLTO）では LLVM がこれを消しきれず、`regex` の `tsuzuri_fp` は 1 サンプルあたり 1,867,766 回、`deflate` の `tsuzuri_fp` は 362,687 回の `free(NULL)` を実行する。native の既定のアロケータの `@tz.free` は null を判定せずに `noinline` の `tz_small_free` を呼ぶので、null でも表引きと libc の `free` まで進む |
| 手本にする既存実装 | `src/runtime/heap-counting.ll:23-26`（`@tz.free` の入口の null 判定）、`src/runtime/heap-wasm.ll:882`・`src/runtime/heap-host.ll:30`（同じ判定） |
| 主な影響ファイル | `src/runtime/heap-small-native.ll`, `src/runtime/heap-native.ll`, `src/runtime/heap-wasm-threads.ll`, `tests/small_allocator.mjs`, `tests/allocator.mjs`, `tests/allocator.rs`, `docs/architecture/05-llvm-wasm-and-abi.md` |
| 計測対象 | `node benchmarks/run-handoff.mjs --suite algorithm`（1 サンプルあたりの実行命令数と `free(NULL)` の回数、2 つの LTO 構成）、`benchmarks/algorithm/run.mjs`（`tsuzuri`・`tsuzuri_fp` の時間と `__text` の大きさ）、`benchmarks/run-apps.mjs`（遅くならないことの確認） |

## 実装者向け早見

- 変えるのは、ランタイムの `@tz.free` の定義です。入口で `icmp eq ptr %pointer, null` を判定し、null ならそのまま戻ります。null でないときだけ、今までの解放関数を呼びます。
- 対象は、null を判定していない 3 つの変種です。`src/runtime/heap-small-native.ll:19`、`src/runtime/heap-native.ll:17`、`src/runtime/heap-wasm-threads.ll:20` です。ほかの変種（`heap-counting.ll:23`、`heap-host.ll:30`、`heap-wasm.ll:882`、`heap-wasm64.ll:894`）は、すでに入口で判定しています。
- このチケットは対症療法です。解放を出力しないようにする変更は [PR62](../PR62-static-drop-plan-for-moved-values.md) で行います。`PR62` の後にこの判定を残すかは、Wave の締めくくりで計測して決めます（D3）。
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
  define internal void @tz.free(ptr allocptr %pointer) nounwind allockind("free") "alloc-family"="tz_small" {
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
- `alwaysinline` は付けない（D4）。LLVM がインライン化した呼び出し側に残るのは、比較と分岐と、null でないときの呼び出しになる。

## 設計

- 呼び出し箇所ごとに判定を出力する方法（コンパイラ側の変更）は取りません。IR の行数が増え、[PR62](../PR62-static-drop-plan-for-moved-values.md) が呼び出しそのものをなくすからです。
- `@tz.free` の `allockind("free")` は残します。インライン化の前に、LLVM が対消滅を判定できます。インライン化の後は、`tz_small_free` 側の `allockind("free")`（`src/runtime/heap-small.ll:263` 付近の定義）が同じ役割を持ちます。起票時の実験は `allockind("free")` を外した定義で測ったので、付けたままの定義で対消滅のテストと命令数を確かめ直します（D1）。
- ThinLTO の unit では、`@tz.free` の定義は unit `u00000` にあり、利用者の関数は別の unit にあります。小さい関数は、ThinLTO のインポートで呼び出し側へ入ります。`alwaysinline` は要りません（D4）。起票時の実験は、`alwaysinline` を付けた定義でこの経路の効果を確かめました。

## 実装手順

1. `node benchmarks/run-handoff.mjs target/release/tsuzuri --suite algorithm --metrics target/perf/PR61-before` で before を取る。
2. 「仕様」の 3 つの定義を変える。`heap-small-native.ll` は手書きのファイルで、`src/runtime/generate_heap.py` が作るのは `heap-small.ll` だけなので、再生成は要らない。確認: `sh scripts/check-runtime-includes.sh` が通る。
3. 確認: `cargo nextest run --locked --test suite_ownership --test suite_frontend --test suite_codegen allocator:: computations:: call_specialization::` と `node tests/small_allocator.mjs target/debug/tsuzuri`、`node tests/allocator.mjs target/debug/tsuzuri` が通る。
4. Native と WASM の `-O0`・`-O3` で、`node tests/primitives.mjs`・`node tests/json.mjs`（`live == 0` を確かめるスイート）を通す。
5. after を `target/perf/PR61-after` に取り、`node benchmarks/metrics.mjs report target/perf/PR61-after --baseline target/perf/PR61-before` の表を完了報告に添える。`benchmarks/algorithm/run.mjs` と `benchmarks/run-apps.mjs` も 9 サンプルで測り、S2・S3 を判定する。
6. `docs/architecture/05-llvm-wasm-and-abi.md` の「allocator の選択（F13）」に、`@tz.free` が入口で null を判定することを書く。

## テスト計画

- IR の検査（`tests/small_allocator.mjs` または `tests/allocator.mjs` に足す）: すべての heap の `@tz.free` の定義が、最初のブロックで `icmp eq ptr %pointer, null` を判定し、null なら戻ること（`tests/allocator.rs`）。
- 実行の検査: `Vec` を持つレコードをムーブしてからスコープを抜けるプログラムを、native の `-O0`・`-O3`、`wasm32`、`--allocator counting` で実行し、出力と `live == 0` が変更前と同じであること。
- 既存の対消滅のテスト（PM29）と、確保回数を確かめるテストが変更なしで通ること。
- サニタイザ: `TSUZURI_ASAN=1 node tests/user_drop.mjs target/debug/tsuzuri` が通ること。

## ドキュメント

- [docs/architecture/05-llvm-wasm-and-abi.md](../../docs/architecture/05-llvm-wasm-and-abi.md) の「allocator の選択（F13）」を更新する。Wave の締めくくりで `docs/architecture.md` を再合成する。
- 利用者から見える振る舞いは変わらないので、`docs/language.md` と `Tsuzuri-Reference` の更新は要らない。

## 受け入れ条件

- [x] native の既定のアロケータ、`heap-native.ll`、`heap-wasm-threads.ll` の `@tz.free` が、入口で null を判定する。
- [x] 既定のビルドの `regex` `tsuzuri_fp` で、libc に届く `free(NULL)` が 1 サンプルあたり 100 回未満になり、実行命令数が before より 25% 以上減る。
- [ ] `benchmarks/algorithm` の命令型 `tsuzuri` と `benchmarks/run-apps.mjs` が遅くならない（S2）。`__text` の増分が S3 の範囲に入る。
- [x] 対消滅と確保回数のテスト、`live == 0` のスイート、サニタイザのスイートが通る。
- [x] `sh scripts/check-runtime-includes.sh` が通る。

## 落とし穴

- ランタイムの `.ll` は、ビルド時に埋め込まれる経路と、事前ビルドのキャッシュの経路があります。変更後は `TSUZURI_CACHE_DIR` を空のディレクトリにして測ります。古いランタイムのオブジェクトがキャッシュから返ると、変更が効いていないように見えます。
- `tz_small_free` は unit に分けると `@tz.rt.tz_small_free` という名前になります。IR の検査は、呼び出し先の名前を固定の文字列で探さないでください。
- `alwaysinline` を付けると、`-O0` でも判定が呼び出し側に入り、`__text` が大きくなります（D4）。`-O0` の既定は fast バックエンド（Cranelift）で、インライン化をしません。LLVM の `-O0` は `--backend llvm` で測ります。

## 対象外

- 解放呼び出しを出力しないようにすること（[PR62](../PR62-static-drop-plan-for-moved-values.md)）。
- 自動 ThinLTO の分割の規則を変えること（PB49・PB50 の範囲）。
- unit の宣言に `allockind` などの属性を引き継ぐこと。起票時の実験では効果がなかったので、このチケットでは扱わない。

## 決定事項

- **D1**（委任で決定）: 判定は `@tz.free` の定義に入れ、`alwaysinline` と `allockind("free")` を両方付ける。対消滅のテストが失敗するときは、`allockind("free")` を外して `tz_small_free` 側の属性に任せる形にする。
- **D2**（委任で決定）: 対象は null を判定していない 3 つの変種だけにする。すでに判定している変種には `alwaysinline` を足さない。WebAssembly のコードサイズへの影響を測っていないためである。
- **D3**（委任で決定）: この判定は [PR62](../PR62-static-drop-plan-for-moved-values.md) までの対症療法として入れる。`PR62` の後に残すかは、[PW06](../PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) の締めくくりで、判定あり・なしの実行命令数と `__text` を測って決める。
- **D4**（委任で決定。実装時。D1 の `alwaysinline` を取りやめる）: 3 つの定義に `alwaysinline` を付けない。`allockind("free")` と `"alloc-family"` は、D1 のとおり残す。同じコンパイラの出力から `alwaysinline` だけを外して比べると、`-O3` では付けなくても LLVM がインライン化し、効果は同じだった。付けると、判定が複写される `-O0`（LLVM バックエンド）・`-Oz` と WebAssembly の threads で大きくなる。クロージャの `alwaysinline` を `-O0`・`-Os`・`-Oz` で外している PM02 の判断とも合う。比較の値は次の表のとおり（`regex` の `tsuzuri_fp`。threads の行は、`RegexEngine.tz` の `find_at` で文を走査する関数だけを書き出したモジュール）。

| 比べた値 | 変更前 | 判定＋`alwaysinline` | 判定だけ（採用） |
| --- | ---: | ---: | ---: |
| 1 サンプルあたりの命令数（既定の `-O3`） | 95.83 M | 62.74 M | 62.75 M |
| `__text`（既定の `-O3`、B） | 167,188 | 170,004 | 170,004 |
| `__text`（`-O3 --lto full`、B） | 172,404 | 176,180 | 176,180 |
| `__text`（`-Os`、B） | 148,736 | 153,088 | 153,088 |
| `__text`（`-Oz`、B） | 136,732 | 141,532 | 136,732 |
| `__text`（`-O0 --backend llvm`、B） | 793,380 | 893,156 | 793,444 |
| threads の CODE（wasm32、`-O3`、B） | 107,455 | 94,144 | 94,144 |
| threads の CODE（wasm32、`-O0`、B） | 639,412 | 851,157 | 639,425 |
| threads の CODE（wasm32、`-Oz`、B） | 103,480 | 103,335 | 98,976 |

## 完了の記録（2026-12-19）

- **実装内容**:
  - `src/runtime/heap-small-native.ll`・`heap-native.ll`・`heap-wasm-threads.ll` の `@tz.free` が、最初のブロックで null を判定する。null のときは、C ライブラリの `free` も `tz_small_free` も呼ばず、threads のロックも取らない。null でない値は、今までと同じ関数に同じ引数で渡す。
  - `alwaysinline` は付けていない（D4）。起票時の仕様と違うのはこの点だけである。
  - `docs/architecture/05-llvm-wasm-and-abi.md` の「allocator の選択（F13）」に、null の判定と `alwaysinline` を付けない理由を書いた。
- **計測条件**: 2026-12-19、Apple M1 Max、macOS 27.2.1、Apple clang 21.0.0（`TSUZURI_CLANG` は未設定、`distribution: none`）、`-O3 --cpu generic --no-kg`、9 標本の中央値。
  - 変更前: `origin/main` の `f74e03dd0` の release ビルド（SHA-256 `4a1b5073c1e0a8ad8baf70af50cf90785e47c99c115ed2e239e9abafe0038646`）。負荷（`uptime`）は `102.03 90.19 95.66` → `40.84 65.03 83.29`。生データは `target/perf/PR61-before`。
  - 変更後: このチケットの release ビルド（SHA-256 `4e257006f0d92a4ac6a119767059b968dbedbef442ddfa1d5d9dc70e7d2e66c1`、`target/perf/PR61-compiler/tsuzuri`）。負荷は `25.21 53.28 76.92` → `12.98 34.86 64.76`。生データは `target/perf/PR61-after`（コミットの前に測ったので `dirty: true`）。
  - 変更後のソースツリー識別: `src` `efae0f69aa24f17dc5078d02d07484cb446018cc` / `crates` `4288fcf4a56938be68192d16e2dc3148937e3162` / `std` `258cc3772ac4c4ce43232e83d5c64131c7b24c50` / `guide` `99f96874e6acde8d434b0a7ad795a3dddecb646e` / `Cargo.toml` `34233528ee5ec5a076e76ff4961444fa13f694ed` / `Cargo.lock` `cc9a51e3395a56916ccf890a39198987f21bf659`
- **`benchmarks/run-handoff.mjs` の結果**（1 サンプルあたり）:

| スイート・実装 | ビルド | 命令数（変更前） | 命令数（変更後） | 差 | `free(NULL)`（変更前 → 変更後） |
| --- | --- | ---: | ---: | ---: | ---: |
| `deflate` `tsuzuri` | 既定 | 113.50 M | 113.49 M | −0.01% | 0 → 0 |
| `deflate` `tsuzuri` | `--lto full` | 116.73 M | 116.75 M | +0.02% | 0 → 0 |
| `deflate` `tsuzuri_fp` | 既定 | 164.34 M | 154.41 M | **−6.0%** | 362,687 → 0 |
| `deflate` `tsuzuri_fp` | `--lto full` | 153.23 M | 153.20 M | −0.02% | 9 → 0 |
| `regex` `tsuzuri` | 既定 | 31.49 M | 31.49 M | 0.00% | 0 → 0 |
| `regex` `tsuzuri` | `--lto full` | 31.65 M | 31.65 M | 0.00% | 0 → 0 |
| `regex` `tsuzuri_fp` | 既定 | 95.83 M | 62.75 M | **−34.5%** | 1,868,137 → 0 |
| `regex` `tsuzuri_fp` | `--lto full` | 60.61 M | 60.80 M | +0.3% | 13 → 0 |
| `dijkstra` `tsuzuri` | 既定 | 79.61 M | 79.60 M | −0.02% | 0 → 0 |
| `dijkstra` `tsuzuri` | `--lto full` | 74.90 M | 74.87 M | −0.05% | 0 → 0 |
| `dijkstra` `tsuzuri_fp` | 既定 | 128.36 M | 128.46 M | +0.08% | 3 → 0 |
| `dijkstra` `tsuzuri_fp` | `--lto full` | 127.24 M | 127.18 M | −0.05% | 0 → 0 |

  - `handoff` の値は変わらない（既定のビルドの `fp` が 304.8 → 304.8 命令/呼び出し、`imp` が 38.0 → 38.2）。最小プログラムは、走査の途中で null を解放しないためである。
  - `regex` の `tsuzuri_fp` を `--lto full` でビルドすると、命令数が 0.3% 増える。1 つのモジュールで最適化すると null の解放はほとんど残っていないので、null でない値の判定の分だけ増える。
- **`__text` の大きさ（S3）**: 4 KiB を超えて増えた実行ファイルはない。

| スイート・実装 | 既定（変更前 → 変更後、B） | 差 | `--lto full`（変更前 → 変更後、B） | 差 |
| --- | ---: | ---: | ---: | ---: |
| `deflate` `tsuzuri` | 71,892 → 72,532 | +640 | 78,740 → 79,188 | +448 |
| `deflate` `tsuzuri_fp` | 84,820 → 85,012 | +192 | 91,444 → 92,404 | +960 |
| `regex` `tsuzuri` | 99,476 → 101,204 | +1,728 | 103,796 → 106,292 | +2,496 |
| `regex` `tsuzuri_fp` | 167,188 → 170,004 | +2,816 | 172,404 → 176,180 | +3,776 |
| `dijkstra` `tsuzuri` | 67,284 → 67,924 | +640 | 76,372 → 77,588 | +1,216 |
| `dijkstra` `tsuzuri_fp` | 83,092 → 84,116 | +1,024 | 85,972 → 87,316 | +1,344 |

  - `examples/hello` は、どの最適化レベルでも変わらない（`-O3` で 404 B）。`-O0` は、既定の fast バックエンドで変わらず、LLVM バックエンドで最大 +64 B である。`-Oz` は −576〜+64 B、`-Os` は +320〜+4,352 B（最大は `regex` の `tsuzuri_fp` で +2.9%）である。`-Os` では LLVM が判定をインライン化する。
- **`benchmarks/apps` の 11 種目の実行命令数（S2 の判定に使った値）**: `--emit object` の出力を、種目を決まった回数だけ呼ぶ C のホストにリンクし、回数を変えた 2 回の実行の差から 1 回あたりの命令数を求めた。C ライブラリの heap（`--allocator system`。`benchmarks/run-apps.mjs` の既定）で −0.30〜+0.39%、小アロケータ（`--allocator small`）で −0.47〜+0.19% だった。増えたのがいちばん多いのは `format_join`（80.82 M → 81.13 M）で、null でない文字列の解放の判定の分である。`tokenize`・`format_join`・`filter_pipeline`・`graph_bfs` は 5 回と 45 回の差の 15 標本、ほかの 7 種目は 2 回と 6 回の差の 5 標本の中央値である。初めに 4 種目も 2 回と 6 回の差で測ると、`graph_bfs` は +2.66%、`tokenize` は +1.21% だった。長い実行で測り直すと −0.01%、+0.06% で、負荷によるばらつきだった。
- **WebAssembly の threads**: `RegexEngine.tz` の `find_at` で文を走査する関数を、共有メモリのモジュールとして Node で実行した。1 回の走査の実行命令数は、`-O3` で 560,815 → 17,492（−96.9%）、`-O0` で 851,697 → 166,698（−80.4%）になった。変更前は、null の解放のたびにロックを取って放していた。結果の値と、解放し忘れの量（`tsuzuri_thread_heap_live_bytes` は 0）は変わらない。
- **停止条件**: S1 は起きていない（`tests/small_allocator.mjs` の対消滅の検査と、`call_specialization` の確保 0 回のテストが、変更なしで通る）。S3 も起きていない。S2 は、実行命令数で判定した（下の「残した項目」）。
- **テスト結果**:
  - 足したテスト（`tests/allocator.rs`）: `free_returns_for_null_before_it_touches_the_heap` は、7 つの heap の `@tz.free` がどれも最初に null を判定して戻ることを確かめる。`moved_values_are_freed_once_on_every_path` は、一部の経路だけで値をムーブするプログラム `tests/fixtures/moved_values` を、`--allocator counting` の native と wasm32 の `-O0`・`-O3` で実行し、結果と確保の回数が手計算の値（14,993 と 14,136。wasm32 の確保の回数は 14,136 以上）になり、解放の回数が確保の回数と同じことを確かめる。
  - 足したテスト（`tests/small_allocator.mjs`）: 同じプログラムで、小アロケータの全ブロックが戻ることと、`free_probe` で数えた `free(NULL)` が増えないことを、`--allocator small`・`system` の `-O0`・`-O3` で確かめる。`--allocator system` の `-O0` では、C ライブラリに届いた解放の数が手計算の 14,136 と一致する。変更前のコンパイラでは、この検査が `2858 !== 0` で失敗する。
  - 通ったテスト: `suite_ownership`・`suite_codegen` の全体、`computations`・`pattern_matching`・`timers`・`domain`・`compact_strings`・`vec`、`--lib llvm::`、`cargo clippy --workspace --lib --bins`、`sh scripts/check-runtime-includes.sh`。Node のスイートは `small_allocator`（ASan・UBSan・TSan の単体テストを含む）・`allocator`・`primitives`・`json`・`wasm_threads`・`wasm_heap`（wasm32）・`fast_backend`・`fast_backend programs`・`user_drop`・`computations` と、`TSUZURI_ASAN=1` の `user_drop`・`computations`。
  - `alloc_contracts::std_allocation_contracts_hold_on_native_and_wasm32_at_o0_and_o3` は、負荷平均が 110〜150 のとき `suite_ownership` の全体の実行で 2 回失敗した。記録を残した 2 回目の失敗は、5 件とも `timed out after 30000ms`（テストのランナーの 1 件あたりの上限）で、確保の回数の不一致はなかった。このテストだけを実行すると 9 秒で通る。
  - wasm64 の `wasm_heap` は、手元の Node.js 20 では動かないので実行していない。`heap-wasm64.ll` は変えていない。
- **残した項目**: S2 の時間での判定。計測中の負荷平均が 40〜140 で、2% の差を時間では判定できなかった。Wave の締めくくりで、ほかのビルドを止めて 9 標本の時間を測るときに判定する。
