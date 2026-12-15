# PB46: `FixedArray.init` の直接呼び出しを要素数によらずインラインで下降し、定数の初期化子を memset にする（A45 の拡張）

| 項目 | 内容 |
| --- | --- |
| ID | PB46 |
| 分類 | ビルド速度・成果物サイズ・実行速度 |
| 優先度 | P0（起票時の調査で効果が最も大きい施策。regex `-O3` ビルド −1.6〜−2.1 s、`__text` −37,312 B、`regex_dfa` −6%（高負荷下の実測モデル）） |
| 規模 | S（memset と宛先への直接書き込みは S-M） |
| 依存 | [PW00](PW00-wave0-measurement-correction-and-rebaseline.md), [PX05](PX05-benchmark-cache-conditions-and-build-rebaseline.md), [A45](../../_features/_completed/A45-fixed-array-const-expr-length-and-byte-limit.md), [PR13](PR13-zero-init-array-calloc-and-memset.md) |
| 後続 | [PB49](../PB49-dominant-codegen-unit-deterministic-split.md), [PW01](PW01-wave1-approval-free-p0-measures.md) |
| 関連 | [A16](../../_features/_completed/A16-fixed-arrays.md), [PB33](PB33-on-demand-closure-adapters.md), [PR20](PR20-large-byvalue-readonly-pointer-promotion.md), [PM09](PM09-stack-and-tail-calls.md), [PB16](PB16-direct-ssa-immutable-locals.md)（承認の前例。D6）, [PM22](PM22-eliminate-remaining-data-section-in-single-thread-executables.md)（PM22 の Phase 2 の判定は、PB46 を入れた統合したブランチで deflate の `__TEXT` を測る） |
| 親 | [PW01](PW01-wave1-approval-free-p0-measures.md) |
| 状態 | done |
| 起票 | 2026-12-14（性能改善計画（改訂 2）の独立検証に基づく起票。HEAD `81f331fe`）。2026-12-15 に、独立したレビュアーのレビューと、それに基づく修正を受けた |
| 承認 | 不要（言語の意味・トラップ・C ABI・`--coverage` の数は変わらない。既定の生成 IR と `-O0` の機械語が変わるので、`_perfs/README.md` の運用ルールと PB16 の前例に照らした判断を決定事項 D6 に記録する） |
| 改善する劣位 | 要素数 N ≤ 512 の `FixedArray.init f` の直接呼び出しが、配列の型ごとの共有ラッパー `$builtin.FixedArray.init.*` を経由する。ラッパーは要素ごとにクロージャを間接呼び出しし、`[N x T]` を値で返す（AArch64 では sret になり、ラッパーの中と呼び出し側の両方で要素単位の複写が生じる）。起票時の実測モデルでは、regex の支配的なコード生成ユニットのコンパイル 1.92 s のうち約 1.46 s と、`__text` の 37,312 B（deflate は 19,584 B）がこの形による |
| 手本にする既存実装 | N > 512 の直接下降（A45: `src/closures.rs:860-883`・`:1272-1286`）、A16 の直接下降（`src/llvm/emitter_expr.rs:4588-4612` の `call` と、`fill_fixed_array` `:3741-3761`）、PR13 の定数初期化（`constant_array_fill` `:3421-3453`、`allocate_filled_array` `:3399-3419`、`memset_bytes` `src/llvm_bulk.rs:2003-2016`）、束縛の格納場所の付け替え（`bind_storage` `src/llvm/emitter_expr.rs:946-950`、契約の結果の束縛 `:1009-1045`） |
| 主な影響ファイル | `src/closures.rs`, `src/llvm/emitter_expr.rs`, `tests/fixed_arrays.rs`, `tests/trap_return.mjs`, `tests/trap_return_host.c`, `tests/fixtures/trap_return/Main.tz`, `tests/domain_host.c`, `tests/fixtures/domain_host/Main.tz`, `tests/server.mjs`, `docs/architecture/03-frontend-and-types.md`（生成物の docs/architecture.md は PW01 の締めくくりで作り直す） |
| 計測対象 | `benchmarks/run-algorithm.mjs`（deflate・regex・dijkstra の `-O3`・`-O0` ビルド時間、strip 後のサイズ、`__text`、`regex_dfa`・`regex_captures`・`deflate_fast`・`deflate_default`・`inflate`）、`-O0` の実行ファイルのサイズと `__TEXT`（`run-algorithm.mjs` は記録しないので別に測る）、ユニットごとの `.ll`・bitcode の大きさと pre-link・ThinLTO のリンクの時間、支配ユニットの `clang -ftime-report`、`nm`・`otool` によるラッパーの記号と `blr` の数 |

## 実装者向け早見

- Wave 1 の子チケット（親は [PW01](PW01-wave1-approval-free-p0-measures.md)）。実装は Wave の単位で進め、Wave 1 全体を 1 つのバッチトレインの PR（AGENTS.md の CI 節、G70）にする。このチケットは 1 つの自己完結したコミットで載せ、最後に PW01 の締めくくりのコミットが続く。
- このチケットは Wave 0 の親 PW00 に依存するので、`node scripts/repo-kb.mjs train` は Wave 0 が閉じた後にだけこのチケットを選ぶ。Wave 1 の子チケット（PB46・PM22・PR49・PM23・PB51・GA15〜GA19）のうち、PR49 とだけ `docs/architecture/03-frontend-and-types.md` を共有する（PB46 は `:595`、PR49 は `:94`）。両チケットが「主な影響ファイル」に挙げるので、`repo-kb train` は PB46 と PR49 を 1 つのレーンで順に進める。
- 範囲: Phase 1 で `src/closures.rs` の条件 2 か所から `n > 512` を外し、すべての直接呼び出しを既存の A16 の経路（呼び出し箇所で既知の初期化関数を直接呼ぶループ）に通す。効果の約 95% はこれで得られる。Phase 2 で、定数の初期化子を `@llvm.memset` にし、新しい `let` 束縛では埋めたスロットをそのまま束縛の格納場所にする。
- 最初に読む: `src/closures.rs:860-883`（`walk_relower`）と `:1272-1286`（`lower_expression`）、`src/llvm/emitter_expr.rs:4588-4612` と `:3741-3761`、`:2451-2489`（PR13 の `NewArray` の手本）。
- 健全性に関わるので、PR の前に独立したレビュアーのレビューを 1 回受ける（PW01 の設計）。

## 目的

要素数によらず、`FixedArray.init` の直接呼び出しを呼び出し箇所でインラインに下降し、共有ラッパーの間接呼び出しと集合体の値渡しをなくす。定数の初期化子は memset で埋め、新しい `let` 束縛では埋めたスロットをそのまま使う。これにより regex・deflate の `-O3` ビルド時間、`__text`、strip 後のサイズ、`regex_dfa`・`regex_captures` を改善し、`docs/architecture.md` の記述（直接の呼び出しはインライン展開）と実装を一致させる。

## 着手条件と停止条件

### 着手条件

- PW00 が `done` で、PX05 で是正した計測条件（ランタイムと std のキャッシュは warm、プロジェクトはコールド）での基準値が `docs/benchmarks.md` と `target/perf/PW00-after` にあること。是正前のハーネスでは、計測のたびに `numeric.ll` と C ランタイムがコンパイルされ、ビルド時間に約 2 秒が上乗せされる。
- 着手直前の release のコンパイラを `target/perf/PB46/tsuzuri-before` に複写し、before を `target/perf/PB46-before` に保存していること（手順 1、GUIDE §14）。
- 計測は専用の計測機で、アイドル状態で行う。速度の閾値を共有 CI の合否にしない（AGENTS.md）。

### 停止条件

- **S1**: `f` の呼び出し順・回数、トラップの種類・位置（`--trap-info`）・`--trap-mode return` の状態、所有する要素の解放の順序のどれかが変わる場合。
- **S2**: 常駐プロセスの増分再下降（`src/check_incremental.rs:1218` の `relower_function_in_place`）と通常の下降で IR が食い違う場合、または同じ入力から 2 回出力した IR が食い違う場合。
- **S3**: 関数値として使う `FixedArray.init` のラッパーが消える、または配列の型ごとに 1 つでなくなる場合（`tests/fixed_arrays.rs:239-254`）。
- **S4**: regex・deflate の `-O0` のビルド時間か実行ファイルのサイズが計測の揺らぎを超えて増え、Phase 2 でも戻らない場合。既定にせず、結果を記録して判断を仰ぐ。
- **S5**: `-O3` の効果（ビルド時間・`__text`）が計測で確かめられない場合。既定の経路にせず、結果を記録して判断を仰ぐ（`_perfs/README.md` の運用ルール）。

## 現状と計測

起票時の調査（2026-12-14、HEAD `81f331fe`）の条件: Apple M1 Max（10 コア、64 GiB）、macOS 27.2、Apple clang 21（system clang の構成）、`target/release/tsuzuri`（`2026.12.14+stable.1`）、`-O3 --cpu generic --no-kg`、サイズは `--strip`。時間の値は、複数の計測が同時に走る高負荷下（負荷平均 9〜44）で変種を交互に実行したもので、相対差は 3〜7 往復で安定していたが、絶対値は暫定である。サイズはバイト単位で公開値と一致した。効果の値は、コンパイラの変更ではなく IR を書き換えたモデルの値であり、実装後に測り直す。

### 何が起きているか

- `src/closures.rs` は、`FixedArray.init` の直接呼び出しのうち `fixed_length().is_some_and(|n| n > 512)` を満たすものだけ、呼び出し先を組み込みのまま残す（`walk_relower` の `:862`、`lower_expression` の `:1274`。A45 が足した条件）。N ≤ 512 の呼び出しは、組み込みの参照として `:1104-1196` で型ごとのラッパー関数 `$builtin.FixedArray.init.<id>` に持ち上げられ、呼び出し箇所はすべてそのラッパーを呼ぶ。
- ラッパーの本体（`src/llvm.rs:10068-10079` の関数値の経路と同じ）は、要素ごとにクロージャの記述子から関数ポインタを読んで間接呼び出しし、`[N x T]` を値で返す。起票時に release のコンパイラで `--emit llvm -O0` を確かめた形は次のとおり。

  ```llvm
  %v5 = call fastcc [32 x i64] @tz.fn.$builtin.FixedArray.init.10(%tz.closure %v4)
  store [32 x i64] %v5, ptr %v6
  ; ラッパーの中: 要素ごとに
  %v9 = call i64 %v7(i64 %v3, ptr %v8, i1 true)
  ```

- 同じ確認で、N = 600 の直接呼び出しは既知の初期化関数を直接呼ぶループになり（`call fastcc i64 @tz.fn.$lambda.14(i64 %v12)`）、埋めた `[600 x i64]` を束縛のスロットへ `@llvm.memcpy` で複写していた（4 KiB を超える集合体は A45 の `rewrite_large_aggregates`、`src/llvm_return_slot.rs:91-96`）。パイプライン形 `(\i -> i * k) |> FixedArray.init`（`[i64; 16]`）は、要素数によらずラッパーを経由していた（型付きの木で `Binary(Pipe, …)` のまま残り、`:860`・`:1272` の `Call` の条件に当たらないため）。
- 性能改善計画の初版の診断（「未使用の合成関数が IR に残る」「PB33 と同様に生成を抑止する」）は誤りである。ラッパーは実際に呼ばれており、PB33（`@tz.apply`・`@tz.env`・`@tz.desc` のオンデマンド生成）とは別の機構である。`src/polymorph.rs` は N を推論するだけで、変更の対象ではない。

### ベンチマークでの数

| ベンチ | `FixedArray.init` の箇所 | うち N > 512（直接下降済み） | IR のラッパーの定義 / 呼び出し（`-O3`） | リンク後に残るラッパー |
| --- | ---: | --- | --- | --- |
| deflate | 26（`Deflate.tz`） | 5（`[_; 576]` × 3、`[i32u; 2048]`、`[i32u; 1024]`） | 13 / 21 | 6 個・16,640 B |
| regex | 22（`RegexEngine.tz` 21、`Main.tz:85`） | 0 | 6 / 22 | 5 個・21,492 B（`[512 x i32]` だけで 8,168 B。約 1,000 組の ldr/str と要素ごとの `blr`） |
| dijkstra | 0 | ― | ― | ― |

- IR の定義の数は、PB15 の同一本文の統合（LLVM の型が同じラッパーは 1 つになる）の後の値である。
- regex の `[i64; 32]` のラッパーは 268 命令・`blr` 33 個で、マッチの処理で呼ばれる関数（`onepass_exec_anchored` の `RegexEngine.tz:1291`、`pikevm_exec` の `:1234`・`:1272`、`pikevm_pair_fallback` の `:1384`、`scan_stats` の `:1622`）から呼ばれる。
- ベンチの全箇所は新しい `let`／`let mut` の束縛で、初期化子は `\_ -> 0` か `\_ -> -1` の定数である。
- `std/SmallVec.tz`（`:66`・`:76`・`:102`・`:431`）と `std/SmallBytes.tz:11` も `FixedArray.init` を使うので、これらを使うプログラムの IR も変わる。

### コンパイル時間（実測モデル）

モデルは、出力したユニットのラッパーを「宛先渡し＋`alwaysinline`」（または `alwaysinline` だけ）に書き換えた IR を、ビルドと同じ ThinLTO の引数で再リンクしたもの。ベンチのチェックサムは一致した。

| 対象 | 変更前 | モデル | 備考 |
| --- | --- | --- | --- |
| regex の支配ユニット `clang -x ir -O3 -c`（`.ll` 535,434 B） | 1.80〜1.89 s | 0.44〜0.52 s | 3 回 |
| 同 `-ftime-report` | 合計 1.92 s（22.3e9 命令）、ISel 455 ms、Greedy RA 310 ms、MI Scheduler 240 ms | 合計 0.46 s（4.1e9 命令）、82・23・14 ms | OptFunction 1,005〜1,089 ms（うちラッパー 377〜390 ms）→ 198 ms |
| 同 ThinLTO の pre-link / bitcode | 0.52〜0.95 s / 485,440 B | 0.21〜0.24 s / 154,928 B | |
| deflate の支配ユニット `-O3 -c` / bitcode | 1.49〜1.57 s / 410,864 B | 0.75〜0.97 s / 167,632 B | |
| regex のユニット 10 個の pre-link（並列）＋ThinLTO のリンク | 3.06〜3.19 s（リンク 2.17〜2.50 s） | 0.89〜1.13 s（`alwaysinline` だけ: 1.07〜1.13 s） | 新しい LTO キャッシュで再生 |
| deflate の同じ区間 | 1.79〜1.90 s（リンク 1.09〜1.17 s） | 0.99〜1.33 s（`alwaysinline` だけ: 1.14〜1.17 s） | |
| `tsuzuri build -O3` 全体（2 回） | regex 5.49 / 6.13 s、deflate 4.58 / 4.49 s | regex 3.78 / 4.57 s、deflate 3.76 / 3.70 s | 両変種とも是正前のハーネスの条件（`numeric.ll` と `runtime.c` を再ビルド）。モデルは約 0.1〜0.2 s の Python の処理を含む |

- まとめ: regex −1.6〜−2.1 s、deflate −0.7〜−0.85 s（高負荷下）。PX05 の基準へ換算すると、regex 約 −1.45〜−1.9 s、deflate 約 −0.6〜−0.75 s【推定】。換算は、公開値と高負荷下の是正前の実測の比をベンチごとに範囲の両端へ掛けたもの（PX05 の「現状と計測」の表の `-O3`。regex 4,737.7 / 5,172 ms ≈ 0.92、deflate 3,913.3 / 4,433 ms ≈ 0.88）。Wave 1 の後の見込みは regex 約 900〜1,350 ms、deflate 約 1,250〜1,400 ms【推定】。
- ラッパーをインライン化するだけで効果の約 95% が得られる。Phase 2 は主に `-O0` の IR と機械語の量に効く。
- 初版の `-ftime-trace` の値（700.5 / 846.6 / 264.6 ms）は HEAD では再現しなかった。

### サイズと実行速度（実測モデル）

| 指標 | 変更前 | モデル |
| --- | --- | --- |
| `__text`（strip なし） | deflate 106,552 B、regex 159,800 B | 86,968 B（−19,584 B）、122,488 B（−37,312 B。`alwaysinline` だけ: 123,704 B） |
| `RegexEngine.compile` | 27,512 B | 10,252 B |
| strip 後（`-Wl,-x` で再リンク、Apple ld） | deflate 184,344 B（`__TEXT` 147,456 B）、regex 217,864 B（`__TEXT` 180,224 B） | 151,304 B（114,688 B）、184,824 B（147,456 B）。各 −33,040 B（16 KiB の 2 ページ） |
| `blr` / `bzero` の数 | regex 101 / 32、deflate `blr` 144 | regex 60 / 46、deflate `blr` 68 |
| `regex_captures` / `regex_dfa` | 0.584 / 3.145 ms | 0.552 / 2.956 ms（−5.5% / −6%） |
| `deflate_fast` / `deflate_default` | 2.142 / 9.59 ms | 2.089 / 9.42 ms（−2.5% / −1.8%） |
| `prefilter` / `inflate` | 0.3725 / 0.911 ms | 0.374 / 0.919 ms（±0。揺らぎの範囲） |

- 実行速度は 7 往復の交互実行の中央値（各 30〜40 標本）で、チェックサムはすべて一致した。
- `-O3` では、N > 512 の経路は既に `bzero` になっている（`Deflate.decompress` に `bl _bzero` が 2 つ）。N ≤ 512 のラッパーは要素ごとに `blr` を 1 回出す。
- `inflate` は改善しない。展開は N ≤ 512 の小さな配列をブロックあたり数回しか作らない。初版の「inflate の高速化」は誤りである。
- サイズは 16 KiB のページ単位でしか変わらない。`__text` の減少を KiB で足し合わせない。`-O0` のビルド時間とサイズは起票時に測っていない（手順 9 で測る）。

## 変えてはいけない意味

- `FixedArray.init f` は `f 0` から `f (N - 1)` までを昇順に 1 回ずつ呼ぶ（`docs/language/05-control-and-expressions.md:556`、生成後の `docs/language.md:3913`）。Phase 2 で呼び出しを省くのは、初期化子が捕捉・副作用・添字の参照を持たない定数のとき（PR13 の判定）だけで、観測できる違いはない。
- トラップの種類・位置・`--trap-mode return` の状態 1。境界はその呼び出し以降の確保をすべて解放し、Tsuzuri のコードはアンワインドしない（`src/runtime/trap.c:1-7`）。途中まで埋めた要素の Drop が飛ばされることも、未初期化のスロットを解放することもない。
- 浮動小数: ゼロの判定は全ビット 0 だけで、`-0.0` は対象外（`is_zero_constant`、`src/llvm/emitter_expr.rs:3486-3490`）。均一バイトの判定は整数と `bool` だけで、浮動小数の値を memset にしない。
- 所有と解放: 所有する要素（`[string; N]` など）は、束縛のスコープの終わりに従来どおり 1 回ずつ解放される。
- シグネチャと ABI: 関数のシグネチャ、`fastcc`、PM09 の末尾呼び出しの保証、`@c_layout` の C ABI、export の形を変えない。
- `--coverage` の数: 定数の近道を使わず、初期化関数の領域を従来どおり数える。
- 生成 IR の決定性: 同じ入力から同じ IR。並列・常駐・増分の経路でも同じ。

## 仕様

### 前提とする他チケットのインターフェース

- A45: N > 512 の直接呼び出しは、呼び出し先を組み込みのまま残す（`src/closures.rs:860-883`・`:1272-1286`）。4 KiB を超える集合体の SSA の操作は、`rewrite_large_aggregates` がスロットと `@llvm.memcpy`・`@llvm.memset` に書き換える（`src/llvm_return_slot.rs:91-96`）。
- A16: 直接呼び出しの下降（`src/llvm/emitter_expr.rs:4588-4612`）、`fill_fixed_array`（`:3741-3761`）、関数値のラッパーの本体（`src/llvm.rs:10068-10079`）。
- PR13: `constant_array_fill`（`:3421-3453`）、`memset_bytes`（`src/llvm_bulk.rs:2003-2016`。wasm32 の幅を扱い、intrinsic の宣言を重複させない）、`--coverage` で近道を使わない規則（`src/llvm/emitter_expr.rs:2456`）。
- PX05・PW00: 是正後のハーネス（`.tsuzuri-cache` のマーカーの複写と、浮動小数の書式を使うプログラムでのプレウォーム）と Wave 0 の基準値。

### 後続に提供するインターフェース

- `FixedArray.init` の直接呼び出しの IR の形: ラッパーを経由せず、呼び出し箇所のループか memset で埋め、新しい `let` では束縛のスロットへ直接書く。
- 定数の埋め方と宛先のスロットを受け取る `fill_fixed_array` の拡張。レコードのフィールドの初期化など、ほかの直接下降から再利用できる。
- PB46 の後の支配ユニットの大きさとユニットごとの費用の記録（PB49 の可否の判断材料）。手順 9 で before と並べて取り、完了の記録に書く。

## 設計

### Phase 1: 2 か所の条件から要素数の閾値を外す（S）

1. **共通の述語**: `src/closures.rs` に、直接下降する `FixedArray.init` を判定する関数を 1 つ置き（例: `inline_fixed_array_init`）、`walk_relower` と `lower_expression` の両方から呼ぶ。条件は、結果の型の長さが確定していること（`fixed_length().is_some()`）、引数が 1 個、`peel_callable_cast`（`:991`）した呼び出し先が `Function(Builtin(FixedArrayInit))` であること。要素数の閾値は置かない。2 か所で同じ関数を使い、片方だけが変わることを防ぐ。
2. **パイプライン形（D2）**: `Binary(Pipe, f, callee)` で呼び出し先が同じ条件を満たすときは、`Call(callee, [f])` に書き換えてから同じ処理をする。呼び出し先は副作用のない組み込みの参照なので、評価順は変わらない。後段の解析（所有権、`src/llvm_escape.rs:113` の非エスケープの判定など）は直接呼び出しと同じ形を見る。
3. **関数値**: 上の形にならない `FixedArray.init`（`build FixedArray.init` など）は、従来どおり `:1104-1196` で型ごとのラッパーを作る。`walk_relower` は保存済みのラッパーの ID を使い、無ければ `None` を返して通常の下降に戻る（`:846-851`）。
4. **放出**: 呼び出し先が組み込みのまま残るので、`call` の A16 の経路（`src/llvm/emitter_expr.rs:4588-4612`）が既知の初期化関数を直接呼ぶループを出す。N > 512 で既に使っている経路で、放出のコードは変えない。

### Phase 2: 定数の初期化子の memset と、新しい `let` への直接書き込み（S-M）

1. **定数の初期化子**: A16 の経路で、`self.globals.coverage.is_none()` かつ `constant_array_fill(element, initializer)` が `Some(fill)` のとき、要素ループの代わりに埋めるスロット全体（N × 要素の stride のバイト）を `memset_bytes` で埋める（`Some(None)` は 0、`Some(Some(b))` は `b`）。初期化関数は呼ばず、`prepare_known_call` の後始末（`finish_borrowed_call`、または関数値の `drop_value`）は従来どおり行う。関数値のラッパー（`src/llvm.rs:10068-10079`）は初期化子が実行時の値なので変えない。`-O3` では、ラッパーのない形から LLVM が既に `bzero` を作るので、主な効果は `-O0` の IR と機械語の量である。
2. **新しい `let` への直接書き込み**: `bind_with_next`（`src/llvm/emitter_expr.rs:974`）の一般の経路（`:1047-1082`）で、束縛の式が A16 の経路で下降される直接呼び出しで、束縛がスロットを持つ（`holds_value` が偽、`:810-820`）とき、`fill_fixed_array` の埋めるスロットをそのまま束縛の格納場所にする（`bind_storage`）。束縛は新しい名前なので、初期化関数が宛先を読むことはない。
   - 一般の経路の処理は、直接書き込みでも同じ順に行う: `heap_initializer`・`array_heap_initializer`・`unmarked_frames` の設定と一時スコープ（`:1050-1065`）、`ranges.bind`・`bind_frames`・`unowned_slots`・`drop_scope(&temp_scope)`・`known_closures`（`:1067-1081`）。
   - `bind_slot`（`:891-944`）の処理も行う: `let mut` の `mutable_locals` への登録（`:893-895`）、`-g` のデバッグ変数の宣言（`llvm.dbg.declare`）、解放を要する要素型での scope への登録。
   - 配列の値を読み出さないので、`frame_inner` の `remember_temporary`（`src/llvm_frame.rs:269`）と `bind_slot` の `forget_temporary`（`:896`）の組を通さない。所有する要素は scope への登録だけで 1 回ずつ解放する。組の片方だけが残ると、早く抜ける経路（`?`・`return`・`break`）で二重解放か漏れになる。
   - 契約の結果の束縛（`:1009-1045`）は、`bind_storage` と scope への登録の手本である。`frame_value` の処理は持たないので、ほかの処理は一般の経路に倣う。
3. **従来の形のままにするもの（D4）**: 既存の宛先への代入（`x = FixedArray.init (\i -> x[N - 1 - i])`）、レコードのフィールドと更新式、引数、戻り値は、一時スロットに埋めてから複写する。初期化関数が宛先を読む場合に結果が変わり、所有する要素では古い値を右辺の評価が終わってから解放する必要があるためである。
4. 直接書き込みは N > 512 の束縛にも効く。起票時の確認では、`[i64; 600]` の束縛は 2 つの 4,800 B の `alloca` と `@llvm.memcpy` を出していた。

## 実装手順

1. **変更**: なし。**内容**: before を保存する。着手直前の release のコンパイラを作って `target/perf/PB46/tsuzuri-before` に複写し、PX05 で是正したハーネスで deflate・regex・dijkstra を測る。あわせて、regex と deflate の Tsuzuri のソースを `target/scratch/pb46/` に複写して `--emit llvm` を出し、ラッパーの定義と呼び出しの数を記録する。手順 9 の `-O0` のサイズと支配ユニットの記録の before も、このコンパイラで取る。**確認**: `node scripts/slot.mjs -- cargo build --release --locked`、`mkdir -p target/perf/PB46 target/scratch/pb46/regex target/scratch/pb46/deflate`、`cp target/release/tsuzuri target/perf/PB46/tsuzuri-before`、`cp benchmarks/algorithm/regex/tsuzuri/*.tz target/scratch/pb46/regex/`、`cp benchmarks/algorithm/deflate/tsuzuri/*.tz target/scratch/pb46/deflate/`、`node benchmarks/run-algorithm.mjs target/perf/PB46/tsuzuri-before --suites deflate,regex,dijkstra --languages tsuzuri --cpu generic --metrics target/perf/PB46-before`、`target/perf/PB46/tsuzuri-before build target/scratch/pb46/regex -O3 --cpu generic --no-kg --emit llvm -o target/scratch/pb46/regex-before.ll`、`grep -c '^define .*FixedArray.init' target/scratch/pb46/regex-before.ll`、`grep -c 'call .*FixedArray.init' target/scratch/pb46/regex-before.ll`。

### Phase 1

2. **変更**: `src/closures.rs`。**内容**: 設計の Phase 1 の 1〜3。`walk_relower`（`:860-883`）と `lower_expression`（`:1272-1286`）の条件を共通の述語に置き換え、パイプライン形の書き換えを足す。**確認**: `cargo fmt --all -- --check`、`node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib fixed_arrays`。
3. **変更**: `tests/fixed_arrays.rs`。**内容**: テスト計画の 1〜4 と 7（Phase 1 の分）を足す。Phase 1 だけの release のコンパイラを `target/perf/PB46/tsuzuri-phase1` に複写する（手順 9 の比較に使う）。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib fixed_arrays`、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_codegen stack_frames`、`node scripts/slot.mjs -- cargo build --release --locked` の後に `cp target/release/tsuzuri target/perf/PB46/tsuzuri-phase1`。

### Phase 2

4. **変更**: `src/llvm/emitter_expr.rs`。**内容**: 設計の Phase 2 の 1（定数の初期化子）。`fill_fixed_array` を、埋めるスロットを返す部分と値を読み出す部分に分け、定数の埋め方を受け取れるようにする。memset まで入れた release のコンパイラを `target/perf/PB46/tsuzuri-memset` に複写する。**確認**: テスト計画の 5 と、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib fixed_arrays`、`node scripts/slot.mjs -- cargo build --release --locked` の後に `cp target/release/tsuzuri target/perf/PB46/tsuzuri-memset`。
5. **変更**: `src/llvm/emitter_expr.rs`。**内容**: 設計の Phase 2 の 2〜3（新しい `let` への直接書き込み）。**確認**: テスト計画の 6 と、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_codegen debug_info`。
6. **変更**: `tests/fixtures/trap_return/Main.tz`, `tests/trap_return.mjs`, `tests/trap_return_host.c`, `tests/fixtures/domain_host/Main.tz`, `tests/domain_host.c`, `tests/server.mjs`。**内容**: テスト計画の 8〜10。`tests/domain.mjs` と `tests/fixtures/domain/Main.tz` は変えない。**確認**: `node scripts/slot.mjs -- cargo build` の後に `node tests/trap_return.mjs target/debug/tsuzuri`、`node tests/domain.mjs target/debug/tsuzuri`、`node tests/server.mjs target/debug/tsuzuri`。
7. **変更**: `docs/architecture/03-frontend-and-types.md`。**内容**: `:595` を実装に合わせる（ドキュメントの節）。章の原稿だけを直し、`docs/architecture.md` の再生成と `node scripts/gen-docs.mjs --check` は PW01 の締めくくりのコミットで行う（AGENTS.md の G70 の 2）。生成後のファイルは直接編集しない。**確認**: `git diff docs/architecture/03-frontend-and-types.md` が `:595` の段落だけを変えていること。
8. **変更**: なし。**内容**: T2 と生成コードの確認。regex・deflate の `--emit llvm` にラッパーの定義も呼び出しもないこと、実行ファイルの `nm` にラッパーの記号がないこと、`otool -tV` で `onepass_exec_anchored` の `blr` が減ったことを確かめる。`node scripts/check-pr-ready.mjs` は、PW01 の締めくくりの後の統合したブランチで通す（このコミットは生成物を作り直さないので、生成物の検査はここでは落ちる）。**確認**: `node scripts/slot.mjs -- cargo clippy --workspace --all-targets -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --workspace`、`node tests/primitives.mjs target/debug/tsuzuri`、`node tests/e2e.mjs target/debug/tsuzuri`、`node tests/codegen_units.mjs target/debug/tsuzuri`、`node tests/fast_backend.mjs target/debug/tsuzuri`、`node tests/tzroutine.mjs target/debug/tsuzuri`、`node tests/stack.mjs target/debug/tsuzuri`、`node tests/size.mjs target/debug/tsuzuri`、`node tests/progfuzz.mjs target/debug/tsuzuri`。
9. **変更**: なし。**内容**: after を専用の計測機で測る。手順 3・4 で保存したコンパイラと最終のコンパイラで、Phase 1 だけ、memset まで、全体の 3 点を測り、Phase 2 の各部分の効果を分けて記録する（D7）。
   - `-O0` の大きさ: `run-algorithm.mjs` は `-O0` の実行ファイルのサイズを記録しない（`benchmarks/algorithm/run.mjs:606-643`。サイズは `-O3` と `-O3 --strip` のビルドだけから取る）。before と 3 点のコンパイラで `build target/scratch/pb46/<ベンチ> -O0 --cpu generic --no-kg -o …` を行い、`stat -f %z` の値と `size -m` の `__TEXT` を記録する。
   - 支配ユニットの記録（PB49 の Phase 1 の比較に使う）: 落とし穴の「計測のラッパー」のとおり、stem が `clang` のラッパーを `TSUZURI_CLANG` に置き、before と全体のコンパイラで regex・deflate を `-O3 --cpu generic --no-kg` でビルドする。ユニットごとの `.ll`・bitcode の大きさ、pre-link の時間、ThinLTO のリンクの時間を記録し、最大のユニットを `clang -x ir -O3 -c -ftime-report` で測る。

   **確認**: `node scripts/slot.mjs -- cargo build --release --locked`、`node benchmarks/run-algorithm.mjs target/release/tsuzuri --suites deflate,regex,dijkstra --languages tsuzuri --cpu generic --metrics target/perf/PB46-after`（`tsuzuri-phase1`・`tsuzuri-memset` でも同じく `target/perf/PB46-phase1`・`target/perf/PB46-memset` へ）、`node benchmarks/metrics.mjs report target/perf/PB46-after --baseline target/perf/PB46-before`。
10. **変更**: このチケット。**内容**: 独立したレビュアーのレビュー（2 か所の条件の同期、直接書き込みの条件と一般の経路の処理（一時値の組・scope・`mutable_locals`）、定数の判定、`--coverage`）を受ける。比較表と支配ユニットの記録を完了の記録に添え、状態を `done` にして `git mv` で `_perfs/_completed/` へ移す（AGENTS.md の G70 の 2。台帳とほかのチケットからのリンクは PW01 の締めくくりで直す）。`docs/benchmarks.md`・`benchmarks/results.md`・`benchmarks/results.html` への反映は、PW01 の締めくくりのコミットでまとめて行う（G70 の共有ファイルの扱い）。作業用の `target/scratch/pb46/` を消す。**確認**: `rm -rf target/scratch/pb46`。`node scripts/repo-kb.mjs build`（警告なし）は、PW01 の締めくくりの後の統合したブランチで行う。

## テスト計画

1. **ラッパーがないこと（`tests/fixed_arrays.rs`）**: N ∈ {0, 1, 32, 256, 512, 513, 600} の直接呼び出しで、native と wasm32 の IR（`llvm::emit_target`）に `@tz.fn.$builtin.FixedArray.init` の定義も呼び出しもない。
2. **関数値**: 既存の `tests/fixed_arrays.rs:239-254`（型ごとにラッパーが 1 つ）がそのまま通る。
3. **パイプライン形（D2）**: `(\i -> i * k) |> FixedArray.init` でラッパーがなく、値が直接呼び出しと同じ。
4. **境界と値**: N = 0（初期化関数を呼ばない）・1・512・513 で値が正しい。`f` の呼び出し順と回数を、`Rc<Atomic<i64>>` に `i` を記録する初期化子で確かめる（`tests/fixed_arrays.rs:443-524` の `Guard` と同じ仕組み）。
5. **定数の初期化子（Phase 2）**: `\_ -> 0`（`i64`・`f64` の `0.0`・`bool`・ゼロのフィールドだけのレコード）と `\_ -> -1`（`i32`・`i64`）で `@llvm.memset` が出る。`\_ -> 1`（`i32`）と `\_ -> -0.0`（`f64`）ではループが残る。`--coverage` の IR（`tsuzuri::llvm::emit_test_runner_covered`、`src/llvm.rs:2334`。`tests/coverage.rs:299` が手本）に `@llvm.memset` が出ず、`TestOptions { coverage: true, .. }` の native の実行（`--coverage` は native だけ）で、値と初期化関数の領域の数が変わらない。
6. **直接書き込み（Phase 2）**: `let a: [i64; 64] = FixedArray.init f` で、埋めるスロットと束縛のスロットの間に `load [64 x i64]`・`store [64 x i64]`・`@llvm.memcpy` がない。`-g` の IR に束縛の `llvm.dbg.declare` がある。代入 `a = FixedArray.init (\i -> a[63 - i])` は一時スロットを経由し、結果が逆順になる。既存の `tests/fixed_arrays.rs:1145`（`local = FixedArray.init ...`）と `:1428`・`:1435`（更新式）がそのまま通る。`[string; N]` の新しい `let` の後で早く抜ける（`?`・`return`・`break`）関数で、所有する要素が 1 回ずつ解放される（`Alloc.since` の確保と解放の数が一致する）。
7. **実行と決定性**: native・wasm32 × `-O0`・`-O3`、fast バックエンドの `-O0`（`TestOptions { backend: Backend::Fast, .. }`）、`coverage: true` で値・呼び出し順・`Alloc.since` の確保 0 回（Copy の要素）・`[string; N]` の解放を確かめる（`:443-524` が手本）。同じモジュールを 2 回出力して IR が一致する（`:1166-1174` が手本）。
8. **途中のトラップ（`--trap-mode return`）**: `tests/fixtures/trap_return/Main.tz` に、`[string; 8]` を `FixedArray.init` で作る途中（i = 4）でトラップする関数を足し、`tests/trap_return.mjs` の期待表に加える。`-DCOUNTING` のホスト（`tests/trap_return_host.c`）で、呼び出しが確保したブロックがすべて解放されることを `-O0`・`-O3` で確かめる。初版のリスク 3（初期化途中のスロットの Drop による不正な解放）は誤りなので、解放のブロックは足さず、このテストで確かめる。
   - ホストは自分が呼ぶ export だけを確かめる（`tests/trap_return_host.c:1-3`）。`tests/trap_return_host.c` に、新しい `tsuzuri_try_<name>` の成功と途中のトラップの呼び出し、`trapped("<name>", …)`、`LIVE_IS(0)` を足す。
   - `tests/fixtures/trap_return_plain` には無い関数なので、呼び出しは `#ifndef PLAIN_ONLY` の中に置く（plain は `-DPLAIN_ONLY` でビルドする。`tests/trap_return.mjs:170`・`:179`）。`expectedPlain` は変えない。
9. **途中のトラップ（`Domain.run`）**: `tests/fixtures/domain_host/Main.tz` に、`[string; 8]` を `FixedArray.init` で作る途中（i = 4）でトラップする関数と、それを `Domain.run` で包む export（`guarded` と同じ形）を足す。`tests/domain_host.c` の 10,000 回のループ（`:52-57`）から成功とトラップを交互に呼び、`assert(live == 0)` で生き残るブロックがないことを確かめる。
   - `tests/domain.mjs:100-116` が、このホストを `src/runtime/trap.c` の確保を数える構成と ASan・UBSan の下で走らせる。言語の数える確保器（`Alloc`）は `Domain.run` と併用できない（`tests/domain.rs:411-414`）ので、このホストを使う。
   - `tests/fixtures/domain/Main.tz` は `run`・`build`・`test` の出力を確かめるフィクスチャ（`tests/domain.mjs:36-47`）なので変えない。
10. **常駐の増分再下降**: `tests/server.mjs` に、本体の編集で再下降される関数に N ≤ 512 の直接呼び出しを含む状態を足し、serve 経由と単独の `build --emit llvm` の結果が一致することを確かめる。
11. **既存のスイート**: `tests/tzroutine.mjs`（固定長配列を持つ再帰関数のスタック、`:500-520`・`:935-945`）、`tests/stack_frames.rs`、`tests/fast_backend.mjs`、`tests/codegen_units.mjs`、`tests/size.mjs`。ベンチの正しさは `run-algorithm.mjs` のチェックサム（境界のケースを含む）で確かめる。
   - CI で走る場所: `tests/trap_return.mjs`・`tests/domain.mjs`・`tests/server.mjs`・`tests/codegen_units.mjs`・`tests/fast_backend.mjs`・`tests/stack.mjs`・`tests/size.mjs`・`tests/progfuzz.mjs` は `ci.yml` では走らず（`tests/features.mjs` の組にも入っていない）、`targets.yml` で走る（`progfuzz.mjs` 以外は `windows.yml` でも走る）。`targets.yml` は PR では `ci:targets` か `ci:full` のラベルがあるときだけ走るので、D8 のとおり `ci:full` のトレインで確かめる。

## ドキュメント

- `docs/architecture/03-frontend-and-types.md:595`（生成後の `docs/architecture.md:1418`）を実装に合わせる。現在の記述「直接の呼び出しは `fill_fixed_array` が…インライン展開になり」は N ≤ 512 で実装と食い違っている（起票時の調査の発見 F-3）。書く内容: 直接の呼び出しとパイプライン形は要素数によらずインライン展開になること、定数の初期化子（PR13 の判定）は `@llvm.memset` で埋め、`--coverage` では使わないこと、新しい `let` 束縛ではスロットへ直接書くこと、関数値は型ごとのラッパーのままであること。このチケットのコミットは章の原稿だけを直し、生成物の `docs/architecture.md` は PW01 の締めくくりのコミットが `node scripts/gen-docs.mjs` で 1 回だけ作り直す（AGENTS.md の G70 の 2）。
- 同じ章の `:94`（PB36 の段落）は PR49 が直す。段落は離れている。
- `docs/language/*.md` の意味の記述（`05-control-and-expressions.md:556`）は変わらない。
- Tsuzuri-Reference: `docs/stdlib/collections/array.md:47-60` と `docs/types/overview.md:136` は意味だけを書き、性能特性を書いていないので、更新は不要の見込み。`grep -rn 'FixedArray.init' docs/` で確かめ、PR の説明に「Reference の更新なし（理由）」を書く。
- 計測の結果は PW01 の締めくくりで `docs/benchmarks.md`・`benchmarks/results.md`・`benchmarks/results.html` に反映する。

## 受け入れ条件

- [x] regex・deflate の `--emit llvm` と実行ファイルに、`$builtin.FixedArray.init` のラッパーの定義・呼び出し・記号がないこと（ベンチには関数値の使用がない）。
- [x] 関数値のラッパーが型ごとに 1 つ残り（`tests/fixed_arrays.rs:239-254`）、パイプライン形が直接呼び出しと同じ経路になること（D2）。
- [x] 定数の初期化子が memset になり（`--coverage` を除く）、新しい `let` 束縛で埋めるスロットと束縛のスロットの間の複写がないこと（Phase 2。D7 で既定から外した部分を除く）。
- [x] テスト計画の 1〜11 が通ること。native と WASM の `-O0`・`-O3`（llvm）と fast バックエンドの `-O0` を含む。
- [x] 生成 IR が決定的で、常駐の増分再下降の経路でも通常の下降と一致すること。
- [x] 専用の計測機で測った before / after の比較表（`node benchmarks/metrics.mjs report target/perf/PB46-after --baseline target/perf/PB46-before`）が完了の記録にあり、regex・deflate の `-O3` ビルド時間と `__text` が計測の揺らぎを超えて減っていること。`regex_dfa`・`regex_captures`・strip 後のサイズの変化、`-O0` のビルド時間とサイズ（手順 9 で別に測った値）、対照の dijkstra と `inflate` が変わらないことも記録されていること。Phase 1 だけ・memset まで・全体の 3 点の値があり、D7 で既定から外した部分がその値で説明されていること。
- [x] PB46 の後のユニットごとの `.ll`・bitcode の大きさ、pre-link・ThinLTO のリンクの時間、支配ユニットの `-ftime-report` が、before と並べて完了の記録にあること（PB49 の Phase 1 の比較に使う）。
- [x] `docs/architecture/03-frontend-and-types.md:595` の記述が実装と一致すること。`docs/architecture.md` の再生成と `node scripts/gen-docs.mjs --check` は、統合したブランチで PW01 の締めくくりが行う。
- [x] 独立したレビュアーのレビューを受け、T2 が通ること。`node scripts/check-pr-ready.mjs` は統合したブランチで通ること。

## 落とし穴

- **2 か所の条件の同期**: `walk_relower`（`:860-883`）と `lower_expression`（`:1272-1286`）の片方だけを変えると、常駐の増分再下降と通常の下降で IR が変わり、決定性とユニットのキャッシュが壊れる。共通の述語関数を 2 か所から呼ぶ。
- **長さの確定**: 述語は `fixed_length().is_some()` を残す。長さが確定しない型で `fill_fixed_array` を呼ぶと `fixed_length` が失敗する。
- **既存の宛先**: 代入・フィールド・更新式に直接書き込むと、初期化関数が宛先を読む場合に結果が変わる。直接書き込みは `bind_with_next` が束縛する新しい名前だけに限る（D4）。
- **`--coverage`**: 定数の近道を使うと初期化関数の本体の実行回数が 0 になり、カバレッジの数が変わる。`NewArray`（`src/llvm/emitter_expr.rs:2456`）と同じく、カバレッジがあるときは使わない。
- **フレームの大きさ**: 埋めるスロットは呼び出し側のフレームに置かれる。要素型が大きい N ≤ 512（例: `[[i64; 16]; 512]` は 64 KiB）では、Phase 1 の段階で束縛のスロットと合わせて 2 つ分の領域になる（変更前も、呼び出し側に sret の一時領域と束縛のスロットがあった）。Phase 2 の直接書き込みで 1 つ分になる。`tests/tzroutine.mjs` と `tests/stack_frames.rs` を通す。
- **`-O0` の量**: Phase 1 では、4 KiB 以下の `load [N x T]` がラッパーから各呼び出し箇所へ移る。`-O0` の SelectionDAG は要素ごとの load/store に分けるので、呼び出し箇所が多いと `-O0` のコードが増えうる。Phase 2 の直接書き込みで新しい `let` からは消える。`-O0` の値は必ず測る（S4）。
- **確保の数のテスト**: 捕捉の多い初期化子でクロージャの環境を確保していた場合は、直接呼び出しでその確保がなくなる。`Alloc.since` や `--allocator counting` の期待値が変わったら、意味の変化ではなく確保の減少であることを IR で確かめてから直す。
- **計測のラッパー**: `TSUZURI_CLANG` に計測用のラッパーを差し込むときは、ファイル名の stem を `clang`（または `clang-NN`）にする。ほかの名前では自動 ThinLTO が黙って無効になり、全体が単一モジュールでコンパイルされる（`src/driver.rs:2265-2290`）。ラッパーのパスと中身はツールの識別としてキャッシュの鍵に入る（`src/cache.rs:352-391`）ので、ランタイムと std のキャッシュはラッパーを通したビルドで温めてから測る。
- **計測の中断**: 計測の途中でビルドを中断すると、キャッシュの保存のロックが残り、そのキーが保存されなくなる（[GA18](../../_features/_completed/GA18-cache-lock-left-by-interrupted-store-blocks-key-for-thirty-days.md)。同じ Wave 1 で直す）。GA18 が入るまでは、中断したら計測用の `TSUZURI_CACHE_DIR` を作り直す。
- **サイズの構成**: サイズは Apple ld の構成で測る。VSIX の同梱ツールチェーン（zig の Mach-O リンカー）は `__DATA` を 1 ページ多く持つ（[GA16](../../_features/_completed/GA16-macos-bundled-toolchain-executables-keep-extra-data-page.md)）。`__TEXT` の減少は同梱ツールチェーンでも現れる見込みだが、起票時は測っていない。

## 対象外

- 利用者の関数が大きな `[T; N]` を値で返す場合（PR20 は引数の側だけ）。戻り値の規約は変えない（D5）。
- 関数値として使う `FixedArray.init`（型ごとのラッパーのまま）。
- ヒープの配列（`new [T](n, f)`、`Array.zero_create`。PR13 で対応済み）と、`const` の初期化（コンパイル時の評価、`src/const_machine.rs`）。
- 支配的なコード生成ユニットの分割（PB49。PB46 の後に再計測して判断する）。
- `inflate` の速度（別の要因。`inflate_table_loop` の分岐）と、同梱ツールチェーンの `__DATA` のページ（[GA16](../../_features/_completed/GA16-macos-bundled-toolchain-executables-keep-extra-data-page.md)）。

## 決定事項

- **D1（既定案）**: `src/closures.rs` の 2 か所の条件を、要素数の閾値のない共通の述語に置き換える（`fixed_length().is_some()`、引数 1 個、呼び出し先が `FixedArrayInit`）。A45 の 512 という値は IR の膨張と SelectionDAG の時間を避けるために置いたが、4 KiB を超える集合体は `rewrite_large_aggregates` が扱い、起票時の実測モデルでは、閾値を外した方が `-O3` のコンパイル時間・サイズ・実行速度のすべてで良い（`-O0` は未計測で、S4 で確かめる）。
- **D2（既定案）**: パイプライン形 `f |> FixedArray.init` も同じ述語で直接呼び出しの形に書き換える。AGENTS.md の「同等な組み込みと演算子の形が、意図せず別の性能経路を選ばない」に合わせる。書き換えで後段の解析に問題が出た場合は、パイプライン形だけを別チケットに分け、PR の説明と PW01 に記録する。
- **D3（既定案）**: 定数の初期化子は PR13 の `constant_array_fill` で判定し、`memset_bytes` で埋める。ゼロは全ビット 0 だけ（`-0.0` は対象外）、非ゼロは整数と `bool` の均一バイトだけ。`--coverage` では使わない（`NewArray` と同じ）。
- **D4（既定案）**: 宛先への直接書き込みは、`bind_with_next` が束縛する新しい `let`（`let mut` を含む）で、スロットを持つ（`holds_value` が偽の）束縛だけに行う。既存の宛先への代入、レコードのフィールドと更新式、引数、戻り値は、一時スロットと複写のままにする。
- **D5（既定案）**: 一般の関数の大きな集合体の戻り値を sret にする代替案は採らない。PM09 の末尾呼び出しの保証、fast バックエンド（大きな戻り値を返す末尾呼び出しを扱わない。`crates/tsuzuri-fast-backend/src/abi.rs:196-202`）、`@c_layout` の C ABI（`src/llvm_byvalue.rs`、W36）と衝突するためである。初版が挙げたリスク 1・2（sret の閾値の不一致、末尾呼び出しの崩れ）はこの代替案のリスクで、本チケットはシグネチャを変えない。
- **D6（既定案。承認不要の判断の記録）**: 承認は要らないと判断する。既定の生成 IR と `-O0` の機械語は変わる。
  - `_perfs/README.md` の運用ルールは、言語仕様・内部表現・既定の出力を変える施策を要承認とする。台帳の運用では、観測できる意味・トラップ・ABI・文書化された契約を変えず、生成コードだけを変える内部の下降の最適化を承認不要としてきた（PR13 の calloc と memset、PR17 の内部の呼び出しの受け渡し、PR43 の `Array.map` の直接下降）。
  - PB16 は、生成 IR と `-O0` の機械語が変わることを理由に要承認とした（委任で承認済み）。PB16 は、すべてのプログラムの不変のスカラーの局所変数について、IR での表し方をスロットから SSA の値へ変える施策だった。本チケットは新しい表し方を作らない。A45 が N > 512 で既に採っている下降（A16 の経路）と PR13 の memset の判定を、全要素数とパイプライン形へ広げ、`docs/architecture/03-frontend-and-types.md:595` が既に書いている動作（直接の呼び出しはインライン展開）に実装を合わせる。シグネチャ・ABI・`fastcc`・トラップ・`--coverage` の数・`-g` の変数の宣言は変えない（「変えてはいけない意味」とテスト計画）。
  - この判断を採らない場合は、D6 を要承認に改め、承認（委任を含む）を得てから Phase 1 に着手する。そのときは PW01 の承認の行も直す。
- **D7（既定案）**: Phase 1・2 を 1 つのコミットにする（Wave 1 のトレインでは子チケットごとに 1 コミット、G70）。Phase 2 の各部分（memset、直接書き込み）は、`-O0` か `-O3` のどれかの指標（ビルド時間、サイズ、IR の量、実行速度）で効果を計測で確かめたものだけを既定にする。確かめられない部分は外し、その結果を記録する。
- **D8（既定案）**: CI。Wave 1 のトレインの PR は、`src/runtime/` か `src/cache.rs` を変える子チケット（PM22・PM23・PB51・GA18・GA19）と PR49 のために `ci:full` を付けるので、PB46 も全ホストで検証される（テスト計画 11 のスイートは `targets.yml`・`windows.yml` で走る）。PB46 を単独の PR にする場合も、全ターゲット（Windows の COFF と fast バックエンドを含む）の生成コードが変わるので `ci:full` を付ける。

## 実装と検証（2026-12-15）

### 実装の概要

- **Phase 1（`src/closures.rs`）**: 共通述語 `is_inline_fixed_array_init` と正規化関数 `inline_fixed_array_init` を導入し、通常下降（`lower_expression`）と常駐サーバーの増分再下降（`walk_relower`）の両方から呼び出して要素数閾値 `n > 512` を撤廃した。パイプライン形 `f |> FixedArray.init` も `Call(callee, [f])` に正規化して同一のインライン展開経路へ統合した（D1・D2）。関数値として使う `FixedArray.init` は型ごとのラッパー生成を維持している。
- **Phase 2（`src/llvm/emitter_expr.rs`）**:
  - `fill_fixed_array_slot` と `emit_fixed_array_init_slot` を追加し、`--coverage` 無効時に PR13 の `constant_array_fill` が定数初期化子（全ビット 0 または整数・`bool` の均一バイト）を検出した場合は要素ループを `@llvm.memset`（`memset_bytes`、`length > 0`）へ下降するようにした（D3）。
  - `bind_with_next` の一般経路で、新しい `let`／`let mut` 束縛（`!holds_value(local)`）の初期化式が直接 `FixedArray.init` 呼び出し（`direct_fixed_array_init`）の場合に埋めたスロットを直接 `bind_storage` へ割り当て、`mutable_locals`・`-g` デバッグ宣言（`declare_debug_slot`）・ドロップ用 `scopes`・`ranges`・`temp_scope` 解放を一般経路と同一の順序で維持した（D4）。既存宛先への代入・レコードフィールド・更新式・引数・戻り値は一時スロット経由を維持している。
- **ドキュメント（`docs/architecture/03-frontend-and-types.md`）**: `:595` の固定長配列節の段落を更新した（`docs/architecture.md` の再生成は PW01 締めくくりで一括実行）。`Tsuzuri-Reference` は意味仕様のみで性能特性を記述していないため更新不要。

### 検証結果

- `cargo fmt --all -- --check`: PASS
- `cargo clippy --workspace --all-targets -- -D warnings`: PASS
- `cargo nextest run --locked --test suite_stdlib fixed_arrays`: 22 passed（新規 `pb46_direct_and_pipe_init_lower_inline_with_memset_and_direct_binding`・`pb46_fixed_array_init_e2e_boundaries_drops_coverage_and_fast_backend` を含む。native・wasm32 × `-O0`/`-O3`、fast バックエンド `-O0`、native `--coverage` で `const_zero_fn` カウント 32 を検証）
- `cargo nextest run --locked --test suite_codegen stack_frames` (11 passed) / `debug_info` (20 passed)
- `cargo nextest run --locked --workspace`: **4,577 passed, 0 failed, 4 skipped**
- Node E2E スイート（`target/debug/tsuzuri`）: `trap_return.mjs`（`[string; 8]` 途中トラップ + `-DCOUNTING` `LIVE_IS(0)`）・`domain.mjs`（10,000 往復 `Domain.run` + ASan/UBSan `live == 0`）・`server.mjs`（増分 `relower_function_in_place` IR 一致）・`features.mjs fixed_arrays` (27 cases)・`primitives.mjs`・`e2e.mjs`・`codegen_units.mjs` (32 cases)・`fast_backend.mjs`・`tzroutine.mjs` (188 runs)・`stack.mjs`・`size.mjs`・`progfuzz.mjs` (800 executions) すべて PASS
- IR・バイナリ検査（`-O3 --cpu generic --no-kg`）:
  - `regex` / `deflate` の `--emit llvm` ラッパー定義・呼び出し数: `regex` 6 / 22 → **0 / 0**、`deflate` 13 / 21 → **0 / 0**。2 回出力の `cmp` 完全一致（決定性 OK）。
  - `nm` による実行ファイルの `FixedArray.init` 記号数: `regex` 5 → **0**、`deflate` 6 → **0**。
  - `otool -tV`: `regex` `blr` 101 → **60** / `bzero` 32 → **46**、`deflate` `blr` 144 → **68**。`onepass_exec_anchored` から `_tz.fn.$builtin.FixedArray.init.*` 呼び出しが完全消滅。

### 計測結果（Step 9）

- 環境: Apple M1 Max（arm64, 10 cores, darwin 27.2.1）, Apple clang 21.0.0, ベースライン `ba36102e`, `--cpu generic`, PX05 是正後条件（std・ランタイムキャッシュ warm / プロジェクト cold, 9 サンプル中央値）。
- 保存先: `target/perf/PB46-before`, `target/perf/PB46-phase1`, `target/perf/PB46-memset`, `target/perf/PB46-after`。

#### 3 点比較と `-O0` 実行ファイルサイズ（D7 判定根拠）

| ベンチ・指標 | before | Phase 1 のみ | Phase 1 + memset | 全体（+ 直接 `let` 書込み） | before → 全体 |
| --- | ---: | ---: | ---: | ---: | ---: |
| `regex` `-O3` ビルド (ms) | 3027.7 | 1263.4 | 1268.1 | **1195.2** | **−1832.5 ms (0.395×)** |
| `deflate` `-O3` ビルド (ms) | 2080.7 | 1407.7 | 1279.0 | **1094.5** | **−986.2 ms (0.526×)** |
| `dijkstra` `-O3` ビルド (ms) | 801.0 | 720.6 | 800.3 | 723.9 | 差なし (0.904×) |
| `regex` `-O3` `__text` (B) | 159,812 | 118,532 | 118,532 | **118,468** | **−41,344 B (−25.9%)** |
| `deflate` `-O3` `__text` (B) | 106,628 | 87,044 | 87,044 | **87,044** | **−19,584 B (−18.4%)** |
| `regex` `-O3 --strip` (B) | 217,864 | 184,824 | 184,824 | **184,824** | **−33,040 B (−2 pages)** |
| `deflate` `-O3 --strip` (B) | 184,344 | 151,304 | 151,304 | **151,304** | **−33,040 B (−2 pages)** |
| `regex` `-O0` file / `__TEXT` / `__text` (B) | 358,728 / 294,912 / 265,344 | 356,552 / 294,912 / 263,872 | 355,784 / 294,912 / 262,784 | **339,272 / 278,528 / 261,184** | **−19,456 / −16,384 / −4,160 B** |
| `deflate` `-O0` file / `__TEXT` / `__text` (B) | 287,128 / 229,376 / 195,472 | 284,792 / 229,376 / 193,424 | 283,880 / 229,376 / 191,760 | **283,880 / 229,376 / 188,752** | **−3,248 / 0 / −6,720 B** |
| `regex_dfa` / `regex_captures` (ms) | 3.137 / 0.585 | 3.068 / 0.516 | 2.959 / 0.517 | **2.940 / 0.498** | **−6.3% / −14.9%** |
| `deflate_fast` / `deflate_default` / `inflate` (ms) | 2.165 / 9.438 / 0.874 | 2.033 / 9.287 / 0.888 | 2.100 / 9.339 / 0.938 | **2.088 / 9.236 / 0.895** | −3.6% / −2.1% / 差なし |

- **D7 判定**: `memset` は `-O0` `__text` を両ベンチで追加削減（regex −1,088 B・deflate −1,664 B）かつ `deflate` `-O3` ビルドを 1407.7 → 1279.0 ms へ短縮し、直接 `let` 書き込みは `regex` `-O0` `__TEXT` をさらに 1 ページ（−16,384 B）削減しつつ `deflate` `-O0` `__text` −3,008 B・`-O3` ビルド 1279.0 → 1094.5 ms・`regex` `-O3` ビルド 1268.1 → 1195.2 ms を達成したため、Phase 2 の両機構とも既定採用とした。

#### `metrics.mjs report target/perf/PB46-after --baseline target/perf/PB46-before`

| 種目 | 言語 | variant | target | opt | 指標 | before 中央値 | after 中央値 | after/before | 広がり | 判定 |
| --- | --- | --- | --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| algorithm/deflate | tsuzuri | default | native | O3 | executable_bytes (bytes) | 191336 | 157736 | 0.824 | 0 | 改善 |
| algorithm/deflate | tsuzuri | default | native | O3 | rodata_bytes (bytes) | 23698 | 23602 | 0.996 | 0 | 改善 |
| algorithm/deflate | tsuzuri | default | native | O3 | text_bytes (bytes) | 106628 | 87044 | 0.816 | 0 | 改善 |
| algorithm/deflate | tsuzuri | strip | native | O3 | executable_bytes (bytes) | 184344 | 151304 | 0.821 | 0 | 改善 |
| algorithm/deflate-build (955) | tsuzuri | build-cold | native | O0 | wall_time (ms) | 236.946 | 328.499 | 1.386 | 134.792 | 差なし |
| algorithm/deflate-build (955) | tsuzuri | build-cold | native | O3 | wall_time (ms) | 2080.650 | 1094.469 | 0.526 | 412.666 | 改善 |
| algorithm/deflate-compress-default (1048576) | tsuzuri | default | native | O3 | peak_rss (bytes) | 4325376 | 4276224 | 0.989 | 229376 | 差なし |
| algorithm/deflate-compress-default (1048576) | tsuzuri | default | native | O3 | wall_time (ms) | 9.438 | 9.236 | 0.979 | 0.371 | 差なし |
| algorithm/deflate-compress-fast (1048576) | tsuzuri | default | native | O3 | wall_time (ms) | 2.165 | 2.088 | 0.964 | 0.261 | 差なし |
| algorithm/deflate-decompress (1048576) | tsuzuri | default | native | O3 | peak_rss (bytes) | 3473408 | 3424256 | 0.986 | 49152 | 差なし |
| algorithm/deflate-decompress (1048576) | tsuzuri | default | native | O3 | wall_time (ms) | 0.874 | 0.895 | 1.024 | 0.114 | 差なし |
| algorithm/dijkstra | tsuzuri | default | native | O3 | executable_bytes (bytes) | 141448 | 141448 | 1.000 | 0 | 差なし |
| algorithm/dijkstra | tsuzuri | default | native | O3 | rodata_bytes (bytes) | 11610 | 11610 | 1.000 | 0 | 差なし |
| algorithm/dijkstra | tsuzuri | default | native | O3 | text_bytes (bytes) | 82436 | 82436 | 1.000 | 0 | 差なし |
| algorithm/dijkstra | tsuzuri | strip | native | O3 | executable_bytes (bytes) | 134744 | 134744 | 1.000 | 0 | 差なし |
| algorithm/dijkstra-bidir (1048576) | tsuzuri | default | native | O3 | peak_rss (bytes) | 6078464 | 6062080 | 0.997 | 425984 | 差なし |
| algorithm/dijkstra-bidir (1048576) | tsuzuri | default | native | O3 | wall_time (ms) | 5.964 | 5.505 | 0.923 | 0.886 | 差なし |
| algorithm/dijkstra-build (733) | tsuzuri | build-cold | native | O0 | wall_time (ms) | 340.522 | 292.014 | 0.858 | 171.721 | 差なし |
| algorithm/dijkstra-build (733) | tsuzuri | build-cold | native | O3 | wall_time (ms) | 801.049 | 723.889 | 0.904 | 318.747 | 差なし |
| algorithm/dijkstra-graph-build (1048576) | tsuzuri | default | native | O3 | wall_time (ms) | 1.082 | 1.089 | 1.006 | 0.854 | 差なし |
| algorithm/dijkstra-sssp (1048576) | tsuzuri | default | native | O3 | peak_rss (bytes) | 5455872 | 5455872 | 1.000 | 1064960 | 差なし |
| algorithm/dijkstra-sssp (1048576) | tsuzuri | default | native | O3 | wall_time (ms) | 4.319 | 4.232 | 0.980 | 0.378 | 差なし |
| algorithm/regex | tsuzuri | default | native | O3 | executable_bytes (bytes) | 225944 | 192312 | 0.851 | 0 | 改善 |
| algorithm/regex | tsuzuri | default | native | O3 | rodata_bytes (bytes) | 12658 | 12594 | 0.995 | 0 | 改善 |
| algorithm/regex | tsuzuri | default | native | O3 | text_bytes (bytes) | 159812 | 118468 | 0.741 | 0 | 改善 |
| algorithm/regex | tsuzuri | strip | native | O3 | executable_bytes (bytes) | 217864 | 184824 | 0.848 | 0 | 改善 |
| algorithm/regex-build (1684) | tsuzuri | build-cold | native | O0 | wall_time (ms) | 445.408 | 395.909 | 0.889 | 240.809 | 差なし |
| algorithm/regex-build (1684) | tsuzuri | build-cold | native | O3 | wall_time (ms) | 3027.684 | 1195.164 | 0.395 | 585.749 | 改善 |
| algorithm/regex-captures (1048576) | tsuzuri | default | native | O3 | peak_rss (bytes) | 5095424 | 5029888 | 0.987 | 16384 | 改善 |
| algorithm/regex-captures (1048576) | tsuzuri | default | native | O3 | wall_time (ms) | 0.585 | 0.498 | 0.851 | 0.087 | 差なし |
| algorithm/regex-dfa (1048576) | tsuzuri | default | native | O3 | peak_rss (bytes) | 4882432 | 4816896 | 0.987 | 32768 | 改善 |
| algorithm/regex-dfa (1048576) | tsuzuri | default | native | O3 | wall_time (ms) | 3.137 | 2.940 | 0.937 | 0.240 | 差なし |
| algorithm/regex-prefilter (1048576) | tsuzuri | default | native | O3 | wall_time (ms) | 0.379 | 0.367 | 0.968 | 0.048 | 差なし |

#### 支配ユニットの記録（PB49 Phase 1 判定用、stem=`clang` ラッパー計測・`-O3 --cpu generic --no-kg`）

##### `regex`（全 10 ユニット）

| ユニット | before `.ll` (B) | after `.ll` (B) | before `.bc` (B) | after `.bc` (B) | before pre-link (ms) | after pre-link (ms) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `u00005.ll`（支配） | 535,434 | 522,779 | 485,440 | **147,360** | 541.2 | **228.9** |
| `u00008.ll` | 263,684 | 263,316 | 98,688 | 97,408 | 257.8 | 156.9 |
| `u00001.ll` | 92,250 | 92,250 | 43,216 | 43,216 | 163.8 | 100.5 |
| `u00000.ll` | 57,084 | 56,642 | 27,392 | 26,992 | 118.8 | 68.6 |
| `u00002.ll` | 53,621 | 53,621 | 26,112 | 26,112 | 137.2 | 79.1 |
| `u00009.ll` | 46,740 | 46,740 | 18,688 | 18,688 | 98.6 | 65.0 |
| `u00003.ll` | 46,431 | 45,366 | 25,248 | 23,216 | 159.7 | 92.5 |
| `u00004.ll` | 13,679 | 13,679 | 6,240 | 6,240 | 125.7 | 80.3 |
| `u00007.ll` | 10,540 | 10,540 | 7,520 | 7,520 | 89.5 | 56.1 |
| `u00006.ll` | 1,143 | 1,143 | 2,752 | 2,752 | 70.0 | 56.2 |
| ThinLTO リンク | — | — | 225,944（exe） | **192,312**（exe） | 2,497.6 | **533.5** |

- 支配ユニット `u00005.ll` の `clang -x ir -O3 -c -ftime-report`:
  - before: 合計 **1.8687 s**（22.26e9 命令、wall 2078.9 ms）、AArch64 ISel **450.7 ms**、Greedy RA **303.6 ms**、MI Scheduler **241.9 ms**
  - after: 合計 **0.4307 s**（3.97e9 命令、wall 573.0 ms）、AArch64 ISel **77.5 ms**、Greedy RA **22.1 ms**、MI Scheduler **13.3 ms**

##### `deflate`（全 10 ユニット）

| ユニット | before `.ll` (B) | after `.ll` (B) | before `.bc` (B) | after `.bc` (B) | before pre-link (ms) | after pre-link (ms) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `u00008.ll`（支配） | 457,896 | 435,779 | 410,864 | **148,656** | 727.7 | **266.7** |
| `u00001.ll` | 66,356 | 66,356 | 32,688 | 32,688 | 108.2 | 76.5 |
| `u00000.ll` | 54,352 | 54,352 | 24,656 | 24,656 | 94.6 | 83.3 |
| `u00002.ll` | 50,017 | 50,017 | 24,352 | 24,352 | 108.2 | 82.1 |
| `u00009.ll` | 46,740 | 46,740 | 18,688 | 18,688 | 84.8 | 59.6 |
| `u00003.ll` | 42,245 | 42,245 | 21,952 | 21,952 | 112.0 | 86.4 |
| `u00004.ll` | 16,532 | 16,532 | 6,800 | 6,800 | 87.8 | 77.6 |
| `u00007.ll` | 10,540 | 10,540 | 7,520 | 7,520 | 80.9 | 78.0 |
| `u00006.ll` | 1,143 | 1,143 | 2,752 | 2,752 | 94.2 | 73.4 |
| `u00005.ll` | 512 | 512 | 2,416 | 2,416 | 81.2 | 60.8 |
| ThinLTO リンク | — | — | 191,336（exe） | **157,736**（exe） | 1,015.8 | **481.2** |

- 支配ユニット `u00008.ll` の `clang -x ir -O3 -c -ftime-report`:
  - before: 合計 **1.5200 s**（15.97e9 命令、wall 1811.1 ms）、AArch64 ISel **421.0 ms**、Greedy RA **62.0 ms**、MI Scheduler **60.3 ms**
  - after: 合計 **0.5194 s**（4.79e9 命令、wall 655.3 ms）、AArch64 ISel **77.6 ms**、Greedy RA **34.1 ms**、MI Scheduler **10.3 ms**

- **PB49 判定への引き継ぎ**: PB46 後も支配ユニット 1 個（`regex` `u00005.ll` 523 KB / bitcode 147 KB、`deflate` `u00008.ll` 436 KB / bitcode 149 KB）が ThinLTO リンク（481〜534 ms）と単独 `-O3 -c`（573〜655 ms）の大半を占めており、PB49 の分割余地が残る。

