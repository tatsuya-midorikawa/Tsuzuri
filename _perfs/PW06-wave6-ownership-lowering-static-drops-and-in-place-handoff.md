# PW06: Wave 6: 所有値のコード生成を「静的な解放」と「その場更新の受け渡し」に変え、関数値の複製と `IO` の入れ子の実行をなくす（`PX07`・`PR61`〜`PR66` の一括実装）

| 項目 | 内容 |
| --- | --- |
| ID | PW06 |
| 分類 | Wave（実装単位の親チケット。関数型の書き方のコードを、ソースを変えずに速くする Wave 6。計測 1 件と、汎用のコード生成の変更 6 件） |
| 優先度 | P0（`benchmarks/algorithm` の `Tsuzuri (FP)` と命令型 `Tsuzuri` の差のうち、コンパイラの下降方式が原因の分をなくす。解放の出力の変更は、命令型のプログラムの出力 IR とサイズにも効く） |
| 規模 | XL（子チケット 7 件：`PX07` S・`PR61` S・`PR62` L・`PR63` L・`PR64` L・`PR65` M・`PR66` M。同じファイルを変えるので、1 本の直列レーンになる） |
| 依存 | [PW04](_completed/PW04-wave4-idiomatic-functional-performance-parity.md), [PX07](_completed/PX07-owned-handoff-and-drop-measurement.md), [PR61](_completed/PR61-inline-null-check-in-free-wrapper.md), [PR62](_completed/PR62-static-drop-plan-for-moved-values.md), [PR63](PR63-owned-aggregate-slot-forwarding-within-functions.md), [PR64](PR64-in-place-owned-parameter-result-abi.md), [PR65](PR65-consuming-call-at-last-use-of-closure-values.md), [PR66](PR66-io-direct-run-workers-and-tail-loops.md) |
| 後続 | – |
| 関連 | [PW05](_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md)（Wave 5。子チケットの `E30`・`E32` と `src/llvm.rs`・`src/check.rs` が重なる。依存にはしない：D2）, [PR57](_completed/PR57-large-owned-value-internal-abi-and-sret-reuse.md), [PM29](_completed/PM29-non-escaping-ce-thunk-and-small-buffer-stack-promotion.md), [PB45](_completed/PB45-elide-static-dead-drops-and-nonrecursive-loop-blocks-in-ir.md), [PB49](_completed/PB49-dominant-codegen-unit-deterministic-split.md)・[PB50](_completed/PB50-finer-thinlto-partitions-for-edit-rebuilds.md)（自動 ThinLTO）, [G70](../_features/_completed/G70-batch-train-workflow-and-ci-sharding.md)（バッチトレイン） |
| 子チケット | PX07・PR61・PR62・PR63・PR64・PR65・PR66 |
| 状態 | todo |
| 起票 | 2026-12-17（`benchmarks/results.md` §5 の `Tsuzuri (FP)` が命令型より遅い原因を、実行命令数、`free(NULL)` の回数、出力 IR、逆アセンブリ、プロファイル、最小プログラムで調べた結果に基づく起票。HEAD `97017e1f`、コンパイラ `tsuzuri 2026.12.14+stable.1`、SHA-256 `abe82e4a…`。独立レビューは未実施） |
| 承認 | 不要（子チケット 7 件は、言語の意味・所有権と借用の規則・外部の ABI を変えない内部最適化と計測の追加である。各子チケットの決定事項と、この Wave の D1〜D6 に記録する。`PR62` は環境変数 `TSUZURI_DROP_PLAN` を足す） |
| 改善する劣位 | Wave 4 の後も、`Tsuzuri (FP)` は命令型 `Tsuzuri` に対して、3 種目の幾何平均で `deflate` 1.34 倍、`regex` 2.21 倍、`dijkstra` 1.64 倍遅い（`PW04-after`）。1 サンプルあたりの実行命令数は、`regex` 3.05 倍、`deflate` 1.44 倍、`dijkstra` 1.63 倍である。原因のうちコンパイラの側にあるのは、(A) ムーブ済みの値への解放呼び出しが実行されること、(B) 所有レコードを関数間で受け渡すたびに全体が複写されること、(C) 関数値の呼び出しが環境を複製し、`IO` の再帰が入れ子で実行されること、の 3 つである |
| 手本にする既存実装 | バッチトレインの PR（`AGENTS.md` の CI 節、G70）、`node scripts/repo-kb.mjs train`、直前の性能の Wave の構成と完了の記録（[PW04](_completed/PW04-wave4-idiomatic-functional-performance-parity.md)） |
| 主な影響ファイル | `benchmarks/results.md`, `benchmarks/results.html`, `benchmarks/algorithm/README.md`, `docs/benchmarks.md`, `docs/language.md`, `docs/architecture.md`, `_perfs/README.md`（締めくくりのコミットで再合成・更新する共有ホットスポット。ソースの変更は各子チケットの欄にある） |
| 計測対象 | `node benchmarks/run-handoff.mjs`（`PX07`。呼び出し 1 回あたりの命令数、1 サンプルあたりの命令数・`free(NULL)`・RSS の増分、出力 IR の個数）、`benchmarks/run-algorithm.mjs`（3 スイートの全 10 実装。時間、最大 RSS、`-O3`・`-O0` のビルド時間、サイズ、SLOC）、`benchmarks/run-apps.mjs`・`benchmarks/run-build.mjs`（遅くならないことの確認） |

## 実装者向け早見

- このチケットは **Wave 6 の親チケット**です。子チケットは 7 件で、すべて `_perfs/` にあります。
- 強い依存は、完了済みの [PW04](_completed/PW04-wave4-idiomatic-functional-performance-parity.md) と子チケットだけです。Wave 5（[PW05](_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md)）の完了を待たずに着手できます（D2）。
- 子チケットは `src/llvm/emitter_expr.rs`・`src/llvm.rs`・`src/llvm_control.rs` を共有するので、並列レーンに分けません。**`PX07` → `PR61` → `PR62` → `PR63` → `PR64` → `PR65` → `PR66`** の順にコミットします（D3）。
- トレインは 2 本に分けます。1 本目は `PX07`・`PR61`・`PR62`、2 本目は `PR63`〜`PR66` と締めくくりです（D4）。
- この Wave は、FP 版のソース（`benchmarks/algorithm/*/tsuzuri_fp/`）を変えません。標準ライブラリの API も足しません（D1）。
- トレインの構成は D3・D4 で決めてあります。`node scripts/repo-kb.mjs train` は Wave 5 のチケットも同じ計画に選ぶので、チケットの選択には使いません（D2）。
- **最初に読む**: 子チケット 7 件の「実装者向け早見」、この文書の「現状と計測」。

## 目的

1. 関数型の書き方（所有値を引数と戻り値で受け渡す、自己末尾再帰で状態を回す、タプルで複数の値を返す、`IO` の CE で逐次処理を書く）のコードを、ソースを変えずに速くする。
2. その手段を、特定の関数・モジュール・ベンチマークに依存しない、コード生成の方式の変更にする。
3. 命令型のプログラムの実行速度・ビルド時間・サイズ・意味を悪くしない。

## 着手条件と停止条件

### 着手条件

- [PW04](_completed/PW04-wave4-idiomatic-functional-performance-parity.md) が `done` であること（充足済み）。
- Wave 5（[PW05](_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md)）のトレインが進行中のときは、そのトレインがマージされた後の `main` から始めること（D2）。
- 着手時の `main` のコンパイラで、同じ計測機の before を `target/perf/PW06-before` に取ること（D5）。

### 停止条件

- **S1**: いずれかの子チケットで、観測できる意味、解放の回数、トラップ、決定性、5 ホストまたは Native と WebAssembly の互換性が破れ、直せない場合。
- **S2**: いずれかの子チケットが、命令型の実装（`benchmarks/algorithm` の `tsuzuri`、`benchmarks/run-apps.mjs`）を有意に遅くする場合。各子チケットの停止条件に従い、閾値や対象を絞っても直らなければ、既定の経路にしない。
- **S3**: トレインの CI で、1 つの子チケットだけがプラットフォーム固有の失敗を起こす場合。`git rebase --onto` でそのコミットをトレインから外して `blocked` にし、ほかのコミットを先に着地させる（G70）。後続の子チケットが外したチケットに強く依存するときは、後続もトレインから外す。

## 現状と計測

### 計測条件

- 計測日: 2026-12-17。計測機: Apple M1 Max、macOS（Darwin 27.2.0）。計測中の負荷平均は 30〜60 でした。
- コンパイラ: `target/perf/PW04-compiler/tsuzuri`（`tsuzuri 2026.12.14+stable.1`、SHA-256 `abe82e4a1e5e9a1c09ac0b6c3852ad46cfebf59fffefd0c8e5103a3b0b362ecd`）。Apple clang 21.0.0。`-O3 --cpu generic --no-kg`。
- 実行命令数は `/usr/bin/time -l` の `instructions retired` で、サンプル数を変えた 2 回の差から 1 サンプルあたり（3 種目の合計）を求めました。負荷に左右されにくいので、こちらを主な根拠にします。
- 時間は 21 サンプルの中央値で、1 回の実行です。負荷が高かったので参考値です。公表値は `PW04-after`（[benchmarks/results.md](../benchmarks/results.md) §5）です。
- 作業ディレクトリのスクリプトで測った値です。[PX07](_completed/PX07-owned-handoff-and-drop-measurement.md) が、同じ計測をリポジトリのランナーにします。

### 命令型との差

| スイート | 命令型の命令数 | FP の命令数 | 比 | FP の `free(NULL)` |
| --- | ---: | ---: | ---: | ---: |
| `regex` | 31.45 M | 95.86 M | 3.05 倍 | 1,867,766 |
| `deflate` | 113.46 M | 162.88 M | 1.44 倍 | 362,687 |
| `dijkstra` | 79.56 M | 129.71 M | 1.63 倍 | 3 |

命令型の `free(NULL)` は、3 スイートとも 1 サンプルあたり 0 回です。

### 原因 A: ムーブ済みの値への解放呼び出しが実行される

- コード生成は、ムーブを「読み出し＋ゼロ書き込み」、スコープの出口を「全フィールドへの無条件の `@tz.free`」として出力します。「ムーブ済みなので解放しない」という判定は、基本ブロックの中だけで働きます（`moved_slots`。`src/llvm/emitter_expr.rs:636` で、ブロックが変わるたびに消える）。
- 不要な呼び出しを消すのは LLVM です。既定のビルドは、`-O3` で IR が 192 KiB 以上のとき自動で ThinLTO になり（`src/driver.rs:5598-5616`）、`regex` の `tsuzuri_fp` は 16 個の unit に分かれます。この構成では呼び出しが残ります。

| 構成 | `regex` FP の命令数 | `free(NULL)` | `regex_dfa` | `regex_captures` | `deflate_fast` |
| --- | ---: | ---: | ---: | ---: | ---: |
| 既定（自動 ThinLTO） | 95.86 M | 1,867,766 | 10.10 ms | 1.09 ms | 2.93 ms |
| `--lto full` | 66.83 M | 13 | 5.99 ms | 0.80 ms | 2.57 ms |
| 既定＋ `@tz.free` の入口の null 判定（IR の差し替え） | 62.90 M | 0 | 5.41 ms | 0.73 ms | 2.52 ms |
| 命令型（既定） | 31.45 M | 0 | 2.96 ms | 0.54 ms | 2.06 ms |

- 起票時の調査の途中で、「LLVM 23 なら不要な解放が消える」と報告しましたが、これは誤りでした。その計測は、`TSUZURI_CLANG` に拡張子つきのラッパーを指定していて、自動 ThinLTO が切れていました（`is_llvm_clang_tool`、`src/driver.rs:2294`）。差の原因は LLVM の版ではなく、unit に分けるかどうかです。Apple clang 21 でも、`--lto full` なら 13 回まで減ります。
- 出力 IR の `@tz.free` の呼び出しは、`regex` の `tsuzuri_fp` で 5,352 個（命令型 772 個）、ゼロ書き込みは 4,747 個（命令型 1,020 個）です。命令型でも、`Main.main` に解放の呼び出し箇所が 394 個残ります。
- 対応: [PR61](_completed/PR61-inline-null-check-in-free-wrapper.md)（対症療法）と [PR62](_completed/PR62-static-drop-plan-for-moved-values.md)（出力しない）。

### 原因 B: 所有レコードを受け渡すたびに全体が複写される

- 512 B 以下の所有集約値は、LLVM の集約値のまま値渡しされ、256 B を超える戻り値は `sret` へ全体が書かれます（`src/llvm_facts.rs:14`・`21`）。関数の中でも、タプルの組み立てと分解、`match` の合流、自己末尾再帰の引数が、集約値の `insertvalue` と `phi` になります。
- 同じデータ配置・同じアルゴリズムで、書き方だけを変えた最小プログラム（[PX07](_completed/PX07-owned-handoff-and-drop-measurement.md) の `benchmarks/handoff`）の値:

| 形式 | 呼び出し 1 回あたりの命令数 | 1 バイトあたりの命令数 |
| --- | ---: | ---: |
| `imp`（`ref mut`） | 36.7 | 23.03 |
| `fp`（所有値の受け渡し） | 305.2 | 27.02 |

- `--lto full` でも、LLVM 23.1.1 でも、`fp` は 299〜303 命令です。LLVM の側では直りません。
- `regex` の `tsuzuri_fp` では、原因 A を除いた後の命令型との差が、`find_at` の呼び出し 1 回あたり約 100 ns（`regex_dfa`）、約 80 ns（`regex_captures`）になります。
- 既定のビルドの `find_at` は、4,571 命令のうち 2,856（62%）がスタックの読み書きで、フレームは 2,144 B です。`__text` は 191,316 B で、命令型（98,708 B）の 1.94 倍です。
- 対応: [PR63](PR63-owned-aggregate-slot-forwarding-within-functions.md)（関数の中）と [PR64](PR64-in-place-owned-parameter-result-abi.md)（関数の間）。

### 原因 C: 関数値の呼び出しが環境を複製し、`IO` の再帰が入れ子で実行される

- 変数やフィールドの関数値を呼ぶと、本体が捕捉を消費する関数値では、呼び出しのたびに環境が深く複製されます。`IO` の値の実行（`std/IO.tc:32` の `action.work ()`）がこの形です。
- `IO` で書いた再帰（`return! f …`）は、反復ごとにサンクの本体が入れ子になります。
- FP 版のハーネスは、サンプル数を 20 から 40 にすると、最大 RSS が `regex` で 25.27 MiB から 48.02 MiB、`deflate` で 17.19 MiB から 26.06 MiB、`dijkstra` で 34.19 MiB から 61.30 MiB に増えます。命令型の `regex` は 5.02 MiB のままです。400 サンプルでスタックは 406 段になります。
- 公表している最大 RSS は 1 回だけ実行する `rss` モードの値なので、この増分を含みません。時間への影響は 1〜3% です。
- 対応: [PR65](PR65-consuming-call-at-last-use-of-closure-values.md) と [PR66](PR66-io-direct-run-workers-and-tail-loops.md)。

### 調べたが、この Wave で扱わない原因

- **データ表現**: FP 版は共用体とレコードで、命令型はビットを詰めた整数で表を持ちます。`regex` の遷移表は `DfaTarget`（8 B。`tsuzuri_fp/RegexEngine.tz:159`）と `[i32]`（4 B。`tsuzuri/RegexEngine.tz:712`）、`deflate` の復号表は `DecodeEntry`（`i64` 3 個の共用体。`tsuzuri_fp/Deflate.tz:60`）と `[i32u]` です。最大 RSS の差（`regex` の DFA で 4.27 MiB と 3.56 MiB）はこれです。速度には効いていません（同じ共用体の表を 2 つの書き方で走査すると、どちらも 9.3 サイクル/バイト）。共用体を 1 つの整数に詰めるレイアウトは、効果を確かめていないので起票しません。
- **標準コレクション**: `dijkstra` の FP 版は標準の `HashMap`・`PriorityQueue` を使い、命令型は専用のハッシュ表と 4 分木ヒープを手書きしています。FP 版の時間の約 3 割が `PriorityQueue.pop` です。所有値の `pop`（`std/PriorityQueue.tz:305`）は入れ替えと `sift_down`、`pop_mut`（`336`）は hole sift で、実装が別です。`dijkstra` の命令数は、null 判定の実験でも `--lto full` でも変わりませんでした（129.71 M → 130.04 M・126.30 M）。この Wave の変更では、`dijkstra` の差は縮まらない見込みです。モジュール個別の改善なので、この Wave に入れません（D1）。
- **`deflate` の確保**: FP 版は 1 サンプルあたり約 244 回・8.5 MB を OS のアロケータから確保し、命令型は 1 回未満です。内訳を分解していません。
- **unit の宣言の属性**: ThinLTO の unit の宣言 `declare hidden void @tz.free(ptr allocptr)` には、定義の `nounwind allockind("free") "alloc-family"="tz_small"` がありません。`@tz.free` の宣言に補っても命令数は変わりませんでした。`@tz.alloc` の宣言と、PM29 の対消滅への影響は確かめていません。
- **SLOC**: ソースを変えない改善では変わりません。`dijkstra` の FP 版（384 行）はコンパイル言語で最小で、`deflate`・`regex` は命令型より 4〜7% 多い値です。

## 変えてはいけない意味

1. 各子チケットの「変えてはいけない意味」をすべて守る（評価順序、オーバーフロー、トラップ、所有権と借用、解放の回数と順序、外部の C と WebAssembly の ABI、決定性、5 ホストと Native・WebAssembly の互換性）。
2. `benchmarks/algorithm/*/tsuzuri_fp/` のソースを変えない。ベンチマークの入力・出力・比較の公平性（`.github/instructions/benchmarks.instructions.md`）を変えない。
3. 標準ライブラリの公開 API を足さない、変えない。

## 仕様

### 子チケット一覧と責務分担

| 原因 | ID | 内容 | 優先 | 規模 | 根拠 |
| --- | --- | --- | --- | --- | --- |
| 計測 | [PX07](_completed/PX07-owned-handoff-and-drop-measurement.md) | 最小プログラム `benchmarks/handoff`、実行命令数の指標、`free(NULL)` の回数、出力 IR の個数、RSS の増分を測るランナー | P0 | S | 起票時の計測をリポジトリで再現する |
| A | [PR61](_completed/PR61-inline-null-check-in-free-wrapper.md) | native の `@tz.free` の入口の null 判定 | P0 | S | 実測（IR の差し替え）: `regex` FP の命令数 −34.4%、`deflate` FP −6.2% |
| A | [PR62](_completed/PR62-static-drop-plan-for-moved-values.md) | 関数ごとの解放計画で、ムーブ済みの値の解放とゼロ書き込みを出力しない | P0 | L | 実測: 出力 IR の `@tz.free` 5,352 個・ゼロ書き込み 4,747 個（`regex` FP）。実行時の効果は `PR61` と同じ分を、ビルド構成によらず得る |
| B | [PR63](PR63-owned-aggregate-slot-forwarding-within-functions.md) | 関数の中で、所有集約値の格納場所を引き継ぐ | P1 | L | 実測: 1 バイトあたり 27.02 と 23.03 命令。`find_at` に集約値の `phi` 39 個 |
| B | [PR64](PR64-in-place-owned-parameter-result-abi.md) | 所有引数と同じ型の戻り値を対にして、その場更新の規約にする | P0 | L | 実測: 呼び出し 1 回あたり 305.2 と 36.7 命令 |
| C | [PR65](PR65-consuming-call-at-last-use-of-closure-values.md) | 関数値の最後の使用の呼び出しを、複製なしの消費にする | P2 | M | 実測: RSS の増分 1.14 MiB/サンプル（`regex` FP） |
| C | [PR66](PR66-io-direct-run-workers-and-tail-loops.md) | 作ってすぐ実行する `IO` の値を直接呼び出しにし、末尾の自己再帰をループにする | P2 | M | 実測: 400 サンプルでスタック 406 段 |

### 見込み

実装後の値は測っていません。次は、起票時の実測から計算した値です。

- `regex` の FP 版: `PR61`・`PR62` の後は、実測の差し替えの値（`regex_dfa` 5.41 ms、`regex_captures` 0.73 ms、`regex_prefilter` 0.47 ms）から、幾何平均は約 1.23 ms（命令型 0.817 ms の 1.5 倍）になります。`PR64` で `find_at` の呼び出しの費用が `imp` と同じ水準になると、約 0.88 ms（1.1 倍）になります。
- `deflate` の FP 版: `PR61`・`PR62` の実測は、命令数 −6.2%、`deflate_fast` 2.93 ms → 2.52 ms です。`PR63`・`PR64` の効果は測っていません。
- `dijkstra` の FP 版: この Wave の変更では縮まらない見込みです（上の「標準コレクション」）。
- サイズとビルド時間: `PR62`〜`PR64` は、FP 版の出力 IR と `__text` を減らします。量は測っていません。

### 子チケットの間で受け渡すインターフェース

- `PX07` → 全チケット: `node benchmarks/run-handoff.mjs` と、指標 `instructions`。
- `PR62` → `PR63`: `DropPlan::is_static`・`moved_at`・`dead_after`。
- `PR63` → `PR64`: 束縛が格納場所を引き継ぐ方式と、「結果の格納場所が第 j 仮引数の格納場所と同じか」を答える関数。
- `PR62` → `PR65`: 消費の呼び出しでムーブした関数値を、解放計画がムーブ済みとして扱うこと。

## 設計

### レーン構成とコミット計画（G70）

- 1 本の直列レーンを、1 つのウォームワークツリーで進めます。1 チケット 1 コミットにし、各コミットで子チケットを `_perfs/_completed/` へ移します。
- 1 本目のトレイン: `PX07` → `PR61` → `PR62`。`PR61` がランタイムの `.ll` を変えるので、CI を回すコミットには `ci:full` を付けます。
- 2 本目のトレイン: `PR63` → `PR64` → `PR65` → `PR66` → `PW06` の締めくくり。`PR64` が内部の呼び出し規約を全ホストで変えるので、`ci:full` を付けます。
- `docs/language.md`・`docs/architecture.md` の再合成、`benchmarks/results.*`・`benchmarks/algorithm/README.md`・`docs/benchmarks.md`・`_perfs/README.md` の更新は、各トレインの最後のコミットにまとめます。
- マージは `gh pr merge <PR> --rebase`（または `--merge`）にして、子チケットのコミットを 1 つずつ `git bisect`・`git revert` できるようにします。

### コミット順の理由（D3）

- `PX07` が先頭なのは、各チケットの before／after を同じランナーで取るためです。
- `PR61` → `PR62` の順は、小さい変更で先に効果を得て、`PR62` の受け入れ条件（null 判定を外しても `free(NULL)` が残らない）の比較対象にするためです。
- `PR62` → `PR63` → `PR64` の順は、インターフェースの依存の順です。
- `PR65` → `PR66` は、同じ呼び出しの下降（`src/llvm/emitter_expr.rs:5786-5815`）と、`src/llvm_ce_inline.rs` の隣の書き換えを変えるので、`PR64` の後に置きます。

### 締めくくりの判定

- `PR61` の null 判定を `PR62` の後も残すかを、判定あり・なしの実行命令数と `__text` で決めます（`PR61` の D3）。
- `PR64` の閾値（`INOUT_THRESHOLD`、既存の 512 B・256 B）の決定を、完了の記録に計測値つきで書きます。

## 実装手順

1. トレインのブランチを最新の `origin/main` から作り、同じ計測機で before を取る: `node benchmarks/run-algorithm.mjs target/release/tsuzuri --metrics target/perf/PW06-before`、`node benchmarks/run-apps.mjs target/release/tsuzuri --metrics target/perf/PW06-before`。コンパイラを `target/perf/PW06-compiler/tsuzuri` に保存する。
2. 1 本目のトレイン（`PX07`・`PR61`・`PR62`）を実装する。各コミットで、そのチケットの T0・T1 のテストを通す。
3. 1 本目のトレインの T2 を通す: `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --workspace`、`sh scripts/check-runtime-includes.sh`、`node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`、`node scripts/check-pr-ready.mjs`。PR を作り、レビューの後に `ci:full` で CI を回してマージする。
4. 2 本目のトレイン（`PR63`〜`PR66`）を実装し、同じ T2 を通す。
5. release のビルドで、同じ計測機・9 サンプルの after を `target/perf/PW06-after` に取る（`run-algorithm.mjs` の 3 スイート全 10 実装、`run-apps.mjs`、`run-handoff.mjs`、`run-build.mjs`）。
6. `benchmarks/algorithm/README.md`・`benchmarks/results.md`・`benchmarks/results.html`（`WORKLOADS` と `ALGO_SUITES`）・`docs/benchmarks.md`・`_perfs/README.md` を更新し、このチケットに完了の記録を書いて `_perfs/_completed/` へ移す。
7. `Tsuzuri-Reference` の該当ページ（`PR62` の環境変数、`PR65`・`PR66` の性能の説明）を同じ内容にし、`check-docs.mjs` で確かめる。

## テスト計画

- 各子チケットの「テスト計画」をすべて行う。
- Wave の統合の検証:
  - ワークスペース全体の Rust のテスト（`cargo nextest run --locked --workspace`）。
  - Native の `-O0`・`-O3` と、WebAssembly（`wasm32`・`wasm64`・`simd128`）。
  - `TSUZURI_DROP_PLAN=audit` で、ワークスペース全体のテストと `tsuzuri test --doc std` を通す（`PR62` の S1）。
  - `tests/benchmark_algorithm.mjs`（3 スイートの境界ケース、1 MiB のコーパスの一致、純粋関数型の静的な検査）と `tests/benchmark_handoff.mjs`。
  - 9 サンプルの before／after で、FP 版の改善と、命令型と `run-apps.mjs` が遅くならないことを確かめる。

## ドキュメント

- 各子チケットが変える章の原稿（`docs/architecture/*.md`・`docs/language/*.md`）を、各トレインの最後のコミットで `docs/architecture.md`・`docs/language.md` へ再合成する（`node scripts/gen-docs.mjs`）。
- 再計測の結果を [benchmarks/algorithm/README.md](../benchmarks/algorithm/README.md)・[benchmarks/results.md](../benchmarks/results.md)・[benchmarks/results.html](../benchmarks/results.html)・[docs/benchmarks.md](../docs/benchmarks.md) に反映する（`.claude/rules/benchmarks.md`、記録の規約 1・2）。
- [_perfs/README.md](README.md) の表と、Wave 6 の実測の要約を更新する。
- `Tsuzuri-Reference` を同じ内容にする。

## 受け入れ条件

- [ ] 子チケット 7 件が完了し、それぞれの受け入れ条件を満たして `_perfs/_completed/` にある（外す場合は、理由と状態を書く）。
- [ ] `target/perf/PW06-after`（9 サンプル、`dirty: false`）で、`regex` の `Tsuzuri (FP)` の 3 種目の幾何平均が、命令型 `Tsuzuri` の 1.3 倍以下になる（`PW04-after` は 2.21 倍）。届かないときは、残りの差の内訳を完了の記録に書く。
- [ ] `deflate` と `dijkstra` の `Tsuzuri (FP)` が `PW06-before` より遅くならず、値を記録してある。
- [ ] 既定のビルドの FP 版 3 スイートで、`free(NULL)` が 1 サンプルあたり 1,000 回未満である。
- [ ] 命令型 `Tsuzuri`（`benchmarks/algorithm` と `benchmarks/run-apps.mjs`）が有意に遅くならず、`-O0` のビルド時間が増えない。
- [ ] FP 版のソースと標準ライブラリの公開 API が、Wave の前後で変わっていない。
- [ ] T2 の検証、`node scripts/check-pr-ready.mjs`、`ci.yml` と `ci:full`（5 ホストと WebAssembly）がすべて通る。
- [ ] 公開の文書（`docs/language.md`・`docs/architecture.md`・`docs/benchmarks.md`・`benchmarks/results.*`・`_perfs/README.md`・`Tsuzuri-Reference`）が同じ内容になっている。

## 落とし穴

- **ビルド構成の取り違え**: `TSUZURI_CLANG` に拡張子つきのスクリプトを指定すると、自動 ThinLTO が切れます。IR を差し替える実験は、`clang` という名前のラッパーを使い、構成ごとに `TSUZURI_CACHE_DIR` を分けます。起票時の調査は、これに気づく前の比較を 1 回誤りました。
- **負荷による見かけの差**: 9 サンプルの計測は、ほかのビルドとテストを止めて行い、`uptime`、コンパイラの SHA-256、`dirty: false` を記録します。負荷が高いときは、実行命令数で判定します。
- **共有ホットスポットの途中の編集**: 子チケットのコミットでは、章の原稿とソースだけを変えます。`docs/language.md`・`docs/architecture.md`・`benchmarks/results.*`・`_perfs/README.md` は、各トレインの最後のコミットで 1 回だけ更新します。
- **IR の形を固定しているテスト**: `tests/tail_recursion.rs`・`tests/stack_frames.rs`・`tests/param_facts.rs`・`tests/direct_locals.rs`・`tests/call_specialization.rs` は、今の IR の形を文字列で確かめています。期待値を変えるときは、意味（解放の回数、定数スタック）を確かめる実行のテストが同じコミットで通ることを確かめます。

## 対象外

- FP 版のソース、標準ライブラリの API とコレクションの実装の変更（D1）。
- 共用体のレイアウトの変更と、値域にもとづくフィールドの幅の縮小。
- 自動 ThinLTO の分割の規則の変更（PB49・PB50 の範囲）。
- 型付き AST と LLVM IR の間に、汎用の中間表現を足すこと。性能改善計画の B-05（独自 MIR と libLLVM の同梱）は見送り済みで、この Wave は LLVM をそのまま使い、前処理の表を足すだけにする。
- SLOC を減らすための言語機能の追加。

## 決定事項

- **D1**（委任で決定）: この Wave は、コード生成の方式の変更だけを扱う。FP 版のソース、標準ライブラリ、データ表現は変えない。依頼の条件（特定のモジュールや関数だけが速くなる改善ではなく、関数型のコードを変えずに速くなる改善）に合わせる。
- **D2**（2026-12-17 の利用者の指示）: 親チケットと子チケット 7 件の依存から `PW05` を外す。Wave 6 は、Wave 5 の完了を待たずに着手できる。起票時は、`_perfs/README.md` の Wave の順序の規則どおり、[PW05](_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md) に強く依存させていた。外した後は、完了済みの [PW04](_completed/PW04-wave4-idiomatic-functional-performance-parity.md) を前の Wave の親として依存に置く（この置き換えは委任で決定）。`PW05` の子チケット（`E30`・`E32`）も `src/llvm.rs`・`src/check.rs` を変えるので、2 つの Wave のチケットを同じトレインに入れない。後から着手する Wave は、先の Wave のトレインがマージされた `main` から始める。 2026-12-17 の時点で、`node scripts/repo-kb.mjs train --limit 7 --lanes 1` は、`PX07`・`PR61`〜`PR64` と Wave 5 の `E28`・`E31` を 1 本のレーンに選ぶ。`--exclude E28,E29,E30,E31,E32,G64` を付けると、除いたチケットと同じファイル（`src/llvm.rs`・`src/main.rs` など）を変える `PR62`・`PR64`・`PR65`・`PR66` も選ばれなくなる。このため、トレインの構成は D3・D4 に従い、計画の出力はファイルの重なりの確認にだけ使う。計画の出力で 2 つの Wave を分けるには、`PW05` の子チケットを `PW06` に依存させる方法がある（未実施。Wave 5 が Wave 6 の完了を待つことになる）。
- **D3**（委任で決定）: コミット順は `PX07` → `PR61` → `PR62` → `PR63` → `PR64` → `PR65` → `PR66` にする。Wave の中の順序は、`_perfs/README.md` の規則どおり、子チケットの弱い依存で表す。`PR62` → `PR63` → `PR64` は、順序だけでなくインターフェースの依存でもあるので、各チケットの着手条件に「前のチケットが `done` であること」を書いてある。
- **D4**（委任で決定）: トレインは 2 本に分ける。規模 L の `PR63`・`PR64` が CI で失敗しても、計測済みの効果がある `PR61`・`PR62` の着地を妨げないためである。
- **D5**（委任で決定）: before は、着手時の `main` のコンパイラで取り直す。着手時のコンパイラの SHA-256 が `PW04-after` のもの（`abe82e4a…`）と同じときだけ、`PW04-after` を before に使う。
- **D6**（委任で決定）: Wave の受け入れ条件の数値は `regex` だけに置く。`deflate` と `dijkstra` は、この Wave の変更で縮まる量を実測で裏づけていないので、「遅くならない」ことと値の記録を条件にする。
