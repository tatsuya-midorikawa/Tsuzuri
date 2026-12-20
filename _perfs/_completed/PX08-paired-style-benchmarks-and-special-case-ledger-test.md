# PX08: 同じ計算の命令型と関数型の書き方を対で測るランナーを足し、コンパイラが std の名前で判定する箇所を台帳のテストで固定する（`benchmarks/styles`、`benchmarks/run-styles.mjs`、`tests/std_name_ledger.rs`）

| 項目 | 内容 |
| --- | --- |
| ID | PX08 |
| 分類 | 計測基盤（Wave 7 の子チケット。後続の `PR67`〜`PR73` の受け入れ条件を、コマンドで確かめられるようにする。名前による判定の一覧を、テストで固定する） |
| 優先度 | P0（Wave 7 の全チケットが、このチケットの出力を before／after の根拠に使う） |
| 規模 | M |
| 依存 | [PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md), [PX07](PX07-owned-handoff-and-drop-measurement.md), [PX01](PX01-metrics.md) |
| 後続 | [PR67](../PR67-exhaustive-match-unreachable-default-and-tag-range.md), [PR68](../PR68-owned-list-cons-pattern-tail-consumes-at-last-use.md), [PR69](../PR69-self-tail-loop-normalization-before-analyses.md), [PR70](../PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md), [PR71](../PR71-single-law-stream-fusion-and-state-machine-seq.md), [PR72](../PR72-facts-across-lambda-and-internal-function-boundaries.md), [PR73](../PR73-per-function-specialization-budget-and-refusal-report.md), [PW07](../PW07-wave7-general-mechanisms-for-functional-style-parity.md) |
| 関連 | [PX06](PX06-measurement-records-config-notes-and-ledger-summary.md)（計測記録の規約）, [PR52](PR52-three-stage-array-pipeline-fusion.md)・[PR55](PR55-generic-pipeline-callback-specialization-and-uncurried-apply.md)・[PM29](PM29-non-escaping-ce-thunk-and-small-buffer-stack-promotion.md)（それぞれの「対象外」に残した書き方を、このチケットが測る）, [GA27](../../_features/_completed/GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md)・[GA28](../../_features/_completed/GA28-macos-realloc-doubling-retains-freed-large-blocks.md)・[GA29](../../_features/_completed/GA29-let-bound-lambda-as-callback-fails-with-e1003.md)（調査の中で見つけた不具合。計測のソースと RSS の読み方に関わる）, [GA30](../../_features/_completed/GA30-capturing-let-rec-first-round-drops-last.md)（捕捉のある `let rec` の最初の 1 回の解放の順序。`let-rec` の変種が同じ経路を通るが、計測のカーネルは解放の順序を観測しない） |
| 親 | [PW07](../PW07-wave7-general-mechanisms-for-functional-style-parity.md) |
| 状態 | done |
| 起票 | 2026-12-17（関数型と手続型の書き方の対を測った調査に基づく起票。HEAD `83f62df9`、コンパイラ `tsuzuri 2026.12.14+stable.1`。独立レビューは未実施） |
| 承認 | 不要（計測用のプログラム、スクリプト、テストの追加で、コンパイラの出力を変えない。判断を D1〜D11 に記録する） |
| 改善する劣位 | 起票時の調査は、作業ディレクトリのプログラムとシェルで、同じ計算の命令型と関数型の書き方の実行命令数を比べた。リポジトリには、(1) 書き方だけが違う対のプログラム、(2) 対ごとに結果の一致・実行命令数・最大 RSS・解放したブロックの数を出すランナー、(3) 「完走しない」を結果として記録する手段がない。コンパイラが std のモジュール名や関数名を見て速い経路を選ぶ箇所の一覧もなく、新しい名前の判定が足されても気づけない |
| 手本にする既存実装 | `benchmarks/run-list-memory.mjs`（`parseArguments` と本体の関数を export し、ファイルの末尾で直接の実行を判定する書き方）、`tests/benchmark_list_memory.mjs`（コンパイラのパスを引数に取るランナーのテスト）、`tests/std_argument_order.rs`（`MODULES` の表と、分類していない項目で失敗するテスト）、`tests/suite_tooling.rs` の `suite_completeness`（テストが実行時にリポジトリのファイルを読む書き方） |
| 主な影響ファイル | `benchmarks/styles/reduce/Main.tz`, `benchmarks/styles/arrays/Main.tz`, `benchmarks/styles/option/Main.tz`, `benchmarks/styles/state/Main.tz`, `benchmarks/styles/collections/Main.tz`, `benchmarks/styles/collections/Shape.tt`, `benchmarks/styles/list-scaling/Main.tz`, `benchmarks/styles/builders/Main.tz`, `benchmarks/styles/builders/Opt.tc`, `benchmarks/styles/builders/State.tc`, `benchmarks/styles/list-map/Main.tz`, `benchmarks/styles/cases.mjs`, `benchmarks/run-styles.mjs`, `benchmarks/metrics.mjs`, `benchmarks/run-handoff.mjs`, `tests/benchmark_styles.mjs`, `tests/std_name_ledger.rs`, `tests/suite_stdlib.rs`, `.github/workflows/targets.yml`, `README.md`, `docs/architecture/02-build-cache-and-platform.md` |
| 計測対象 | このチケット自身が計測手段である。Wave 6 の後のコンパイラで全グループを測り、起票時の値（「現状と計測」）との差を完了報告に載せる |

## 実装者向け早見

- Phase は 2 つで、別々のコミットにします。Phase 1 は計測のランナー、Phase 2 は台帳のテストです。Phase 2 は Phase 1 に依存しません。
- **Phase 1**: 「仕様」のソースを `benchmarks/styles/` にそのまま置きます。ソースは、起票時のコンパイラで `tsuzuri fmt --check`、`-O3` と `-O0` のビルド、グループごとの結果の一致を確かめてあります。ランナー `benchmarks/run-styles.mjs` は、[PX07](PX07-owned-handoff-and-drop-measurement.md) が足す指標 `instructions` と `free_probe.c` を使います。新しい指標は足しません。
- **Phase 2**: `tests/std_name_ledger.rs` は、`src/` のテキストを 7 つの型（K1〜K7）で走査し、見つけた箇所をテストの中の表（台帳）と照合します。正規表現のクレートは使いません（新しいクレートは足せません）。起票時の箇所は 130 で、分類は「仕様」の表にあります。
- 速さや命令数の閾値は、どのテストにも入れません。テストが確かめるのは、結果の一致、記録の形式、台帳との一致です。
- **最初に読む**: [PX07](PX07-owned-handoff-and-drop-measurement.md) の「仕様」と D2・D3、`benchmarks/metrics.mjs:14-19`（`METRICS`）・`138-221`（`captureRun`・`makeRecord`・`validateRecord`・`writeRecords`）・`292-344`（`measureProcess`）、`benchmarks/run-list-memory.mjs:19-53`・`231`、`tests/std_argument_order.rs:53-62`・`576-617`、`tests/suite_stdlib.rs:55-60`。

## 目的

1. 同じ計算を命令型の基準と関数型の書き方（変種）で書いた対について、変種ごとに、要素 1 個あたりの実行命令数、基準に対する比、最大 RSS、解放したブロックの数を、1 つのコマンドで出せるようにする。
2. `-O0` の結果と、「完走しない」（スタックオーバーフローのトラップ）を、結果として記録する。
3. リストの走査は長さを変えて測り、費用が長さに比例するかを記録する。
4. コンパイラが std のモジュール名・関数名・型名・ケース名で判定する箇所を台帳に固定し、台帳にない判定が足されたらテストが失敗するようにする。性能の経路を選ぶ判定には、それをなくす予定の Wave 7 のチケットを書く。

## 着手条件と停止条件

### 着手条件

- [PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) が閉じていること。[PX07](PX07-owned-handoff-and-drop-measurement.md) が `done` で、`METRICS` に `instructions` があり、`benchmarks/handoff/free_probe.c` と `benchmarks/run-handoff.mjs` があること（`grep -n "instructions" benchmarks/metrics.mjs` と `ls benchmarks/handoff/free_probe.c` で確かめる）。

### 停止条件

- **S1**: `reduce` の `imp-for` の 9 標本（`MODE 0` との差）で、最大と最小の差が中央値の 5% を超える場合。比の計算に使えないので、止めて報告する。起票時は、負荷平均 100〜230 の計測機で約 2% でした。
- **S2**: 「仕様」のソースのままで、あるグループの変種の出力が基準と一致しない場合。起票時のコンパイラでは全グループが一致しています。一致しないときは Wave 6 の後のコンパイラの不具合なので、ソースを直さずに、プログラム・`MODE`・引数・2 つの出力を報告する。
- **S3**: [PX07](PX07-owned-handoff-and-drop-measurement.md) の実装が、「仕様」の「PX07 から使うもの」と違う場合（指標の名前、`free_probe:` の行の形、Linux の測り方）。PX07 の実装に合わせ、違いを完了報告に書く。合わせ方が 1 つに決まらないときは止める。
- **S4**: Phase 2 の走査の結果が、実行のたびに、またはホストによって変わる場合。

## 現状と計測

### 計測条件

- 計測日: 2026-12-17。計測機: Apple M1 Max、macOS 27.2.1。
- コンパイラ: `target/release/tsuzuri`（`tsuzuri 2026.12.14+stable.1`、`main` の `83f62df9`、SHA-256 `1f071187e092242cf77fd4078f1c5cbacf535f0d0fecae53f27e3a4d25d32d51`）。`TSUZURI_CLANG` は未設定（Apple clang 21.0.0）。
- ビルドは `-O3 --cpu generic --no-kg`（IR が 192 KiB 以上なら自動で ThinLTO）と `-O0 --cpu generic --no-kg`。調査では、オプションの連鎖のプログラムで `--lto full` も測り、命令数は同じでした。
- 実行命令数は `/usr/bin/time -l` の `instructions retired` です。入力を作るだけの実行（`MODE 0`）の値を引き、要素を訪れた回数で割ります。入力は 1,000,000 要素で、`-O3` は 20 反復、`-O0` は 5 反復です。
- 「調査の比」は、起票の元になった調査の値です（1 回の実行。負荷平均 29〜55）。「再計測」は、このチケットを書くときに、下の「仕様」のソースで測り直した値です（1 回の実行。負荷平均 100〜230）。
- 同じ実行を 3 回くり返したときの命令数の幅は、`MODE 0` で 1.4 M、カーネルの実行で 0.1 M〜2.4 M でした（`reduce`、1,000,000 要素、10 反復。カーネルの実行の 0.1〜1.5%）。
- 「解放」は、`--allocator system` でビルドした実行ファイルに `free` を差し替えるライブラリを読み込ませて数えた、1 反復あたりの、null でないポインタの `free` の回数です。PX07 の `free_probe.c` と同じ方法です。
- Linux と Windows では測っていません。

### ケースと起票時の値

比は「変種の命令数 ÷ 基準の命令数」です。基準の行の「再計測」は、要素 1 個あたりの命令数です。RSS は、基準の行が最大 RSS、ほかの行が基準との差（2 MiB 未満は 0）です。「測る対象」の「対照」は、今は基準と同じ速さで、Wave 7 の変更で遅くならないことを確かめる変種です。

| プログラム | グループ | 変種 | `MODE` | 測る対象 | 調査の比 | 再計測 `-O3` | 再計測 `-O0` | RSS の差 | 解放 |
| --- | --- | --- | ---: | --- | ---: | ---: | ---: | ---: | ---: |
| `reduce` | `reduce` | `imp-for`（基準） | 1 | – | – | 7.04 命令 | 12.96 命令 | 9.5 MiB | 0 |
| | | `imp-foreach` | 2 | 対照 | – | 0.99 | 1.04 | 0 | 0 |
| | | `fold` | 3 | 対照 | 1.00 | 0.99 | 1.62 | 0 | 0 |
| | | `rec` | 4 | PR69 | 1.00 | 1.00 | 1.04 | 0 | 0 |
| | | `let-rec` | 5 | PR69 | 1.00 | 0.99 | 1.04 | 0 | 0 |
| | | `user-fold-rec` | 6 | PR69（Phase 4） | 1.00 | 1.00 | 完走しない | 0 | 0 |
| | | `user-fold-loop` | 7 | 対照 | 1.00 | 1.00 | 1.90 | 0 | 0 |
| | | `pipeline-fold` | 8 | 対照 | 1.00 | 0.99 | 2.60 | 0 | 0 |
| | | `pipeline-sum` | 9 | PR71 | 1.55 | 1.56 | 7.77 | +13 | 2 |
| | | `let-callbacks` | 10 | PR70 | 1.91 | 1.89 | 10.60 | +13 | 2 |
| | | `compose` | 11 | PR70 | 2.34 | 2.34 | 11.62 | +13 | 2 |
| | | `iter-slice-fold` | 12 | 対照 | – | 1.00 | 4.73 | 0 | 0 |
| | | `range-fold` | 13 | 対照 | – | 0.99 | 5.59 | 0 | 0 |
| | | `iter-chain` | 14 | PR71 | 1.65 | 1.64 | 13.31 | 0 | 0 |
| | | `iter-slice-chain` | 15 | PR71 | – | 1.28 | 9.33 | 0 | 0 |
| `arrays` | `dot` | `imp-dot`（基準） | 1 | – | – | 4.13 命令 | 24.96 命令 | 17.1 MiB | 0 |
| | | `fold2` | 2 | 対照 | 1.00 | 0.97 | 1.65 | 0 | 0 |
| | | `map2-sum` | 3 | PR71 | 1.70 | 1.69 | 3.59 | +8 | 1 |
| | | `zip-fold` | 4 | PR71 | 1.47 | 1.49 | 2.21 | +15 | 1 |
| | | `let-rec` | 5 | 対照 | – | 1.00 | 0.87 | 0 | 0 |
| `arrays` | `build` | `imp-build`（基準） | 10 | – | – | 5.28 命令 | 43.50 命令 | 24.8 MiB | 1 |
| | | `mapi` | 11 | 未割り当て | – | 1.37 | 0.52 | 0 | 1 |
| | | `init` | 12 | 未割り当て | – | 1.38 | 0.62 | 0 | 1 |
| | | `map-mapi` | 13 | PR71 | – | 1.09 | 0.96 | +8 | 2 |
| `arrays` | `filter-build` | `imp-filter`（基準） | 20 | – | – | 7.13 命令 | 29.37 命令 | 21.0 MiB | 1 |
| | | `filter-map` | 21 | PR71 | 1.46 | 1.49 | 3.26 | +10 | 2 |
| | | `choose` | 22 | 対照 | – | 1.08 | 3.65 | +4 | 1 |
| `arrays` | `scan` | `imp-scan`（基準） | 30 | – | – | 4.37 命令 | 48.54 命令 | 24.8 MiB | 1 |
| | | `scan` | 31 | PR71 | 2.85 | 2.78 | 2.66 | +150 | 1 |
| `arrays` | `count` | `imp-count`（基準） | 40 | – | – | 6.09 命令 | 15.27 命令 | 17.1 MiB | 0 |
| | | `map-count` | 41 | PR71 | 1.54 | 1.50 | 3.94 | +8 | 1 |
| `arrays` | `max` | `imp-max`（基準） | 50 | – | – | 6.13 命令 | 15.73 命令 | 17.1 MiB | 0 |
| | | `map-max` | 51 | PR71 | 1.55 | 1.56 | 2.17 | +8 | 1 |
| | | `map-fold-max` | 52 | 対照 | 1.00 | 1.00 | 2.10 | 0 | 0 |
| `option` | `option-chain` | `imp-opt`（基準） | 1 | – | – | 8.01 命令 | 14.46 命令 | 9.5 MiB | 0 |
| | | `maybe-match` | 2 | PR67 | 1.12 | 1.12 | 5.30 | 0 | 0 |
| | | `maybe-bind` | 3 | PR67・PR70 | 2.05 | 2.04 | 7.79 | 0 | 0 |
| | | `maybe-ce` | 4 | PR67・PR70 | 2.17 | 2.17 | 7.63 | 0 | 0 |
| | | `user-bind` | 5 | PR67・PR70 | 2.04 | 2.06 | 7.80 | 0 | 0 |
| | | `user-map-bind` | 6 | PR67・PR70 | – | 2.04 | 11.20 | 0 | 0 |
| `option` | `closures` | `imp-affine`（基準） | 10 | – | – | 3.95 命令 | 12.90 命令 | 9.4 MiB | 0 |
| | | `capture` | 11 | 対照 | 1.00 | 0.98 | 1.72 | 0 | 0 |
| | | `partial` | 12 | 対照 | 1.00 | 1.00 | 4.72 | 0 | 0 |
| | | `returned` | 13 | 対照 | 1.00 | 1.03 | 4.72 | 0 | 0 |
| | | `passed` | 14 | 対照 | – | 1.00 | 4.71 | 0 | 0 |
| | | `record-fn` | 15 | 対照 | 1.00 | 0.99 | 6.21 | 0 | 0 |
| | | `compose` | 16 | PR70 | – | 1.00 | 9.14 | 0 | 0 |
| `state` | `stats` | `imp-stats`（基準） | 1 | – | – | 4.00 命令 | 32.20 命令 | 9.4 MiB | 0 |
| | | `record-literal` | 2 | 対照 | 1.02 | 1.03 | 1.54 | 0 | 0 |
| | | `record-with` | 3 | 未割り当て | 2.5 | 2.50 | 1.55 | 0 | 0 |
| | | `tuple` | 4 | 対照 | – | 1.04 | 1.54 | 0 | 0 |
| `state` | `wide` | `imp-wide`（基準） | 10 | – | – | 13.99 命令 | 43.48 命令 | 9.5 MiB | 0 |
| | | `record-literal` | 11 | 対照 | – | 1.00 | 2.28 | 0 | 0 |
| | | `let-rec` | 12 | 対照 | – | 0.45 | 1.68 | 0 | 0 |
| `state` | `sum-recursion` | `imp-sum`（基準） | 20 | – | – | 1.02 命令 | 12.01 命令 | 9.5 MiB | 0 |
| | | `nontail` | 21 | 対照 | 同等 | 0.99 | 完走しない | 0 | 0 |
| | | `divide-conquer` | 22 | 参考 | – | 11.63 | 2.07 | 0 | 0 |
| `state` | `machine` | `imp-machine`（基準） | 30 | – | – | 12.13 命令 | 23.33 命令 | 9.5 MiB | 0 |
| | | `mutual-tail` | 31 | 未割り当て | 1.12 | 1.10 | 0.81 | 0 | 0 |
| `state` | `dispatch` | `imp-dispatch`（基準） | 40 | – | – | 6.51 命令 | 29.05 命令 | 9.4 MiB | 0 |
| | | `rec` | 41 | PR69 | – | 1.00 | 1.03 | 0 | 0 |
| `collections` | `list-reduce` | `imp-list`（基準） | 1 | – | – | 7.10 命令 | 15.42 命令 | 32.6 MiB | 0 |
| | | `fold` | 2 | 対照 | – | 0.99 | 2.80 | 0 | 0 |
| | | `pipeline` | 3 | PR71 | 2.07 | 2.06 | 7.15 | +10 | 3 |
| `collections` | `bsearch` | `imp-probe`（基準） | 10 | – | – | 215.18 命令 | 947.21 命令 | 32.6 MiB | 0 |
| | | `rec` | 11 | 未割り当て | 1.10 | 1.09 | 0.78 | 0 | 0 |
| `collections` | `class-generic` | `imp-area`（基準） | 20 | – | – | 3.00 命令 | 15.13 命令 | 32.6 MiB | 0 |
| | | `class-foldr` | 21 | 対照 | 1.00 | 1.00 | 2.08 | 0 | 0 |
| `collections` | `grid` | `imp-grid`（基準） | 30 | – | – | 3.89 命令 | 20.28 命令 | 32.6 MiB | 0 |
| | | `mapir-mapi-sum` | 31 | PR71 | 1.67 | 1.70 | 1.52 | 0 | 1,001 |
| `builders` | `state-builder` | `imp-state`（基準） | 1 | – | – | 7.03 命令 | 22.01 命令 | 9.4 MiB | 0 |
| | | `direct` | 2 | 対照 | 1.00 | 1.00 | 1.64 | 0 | 0 |
| | | `state-ce` | 3 | PR70 | 14.4 | 14.41 | 35.21 | 0 | 1,000,000 |
| `builders` | `option-builder` | `imp-opt`（基準） | 12 | – | – | 7.95 命令 | 14.82 命令 | 9.5 MiB | 0 |
| | | `std-ce` | 10 | PR67・PR70 | 2.17 | 2.19 | 7.48 | 0 | 0 |
| | | `user-ce` | 11 | PR70 | 1.50 | 1.51 | 9.53 | 0 | 0 |
| `builders` | `seq` | `imp-sum`（基準） | 20 | – | – | 6.94 命令 | 13.61 命令 | 9.5 MiB | 0 |
| | | `seq-map-filter` | 21 | PR71 | 27 | 27.43 | 98.74 | 0 | 2,000,003 |
| `list-map` | `list-map` | `imp-for`（基準） | 1 | – | – | 4.97 命令 | 14.79 命令 | 9.5 MiB | 0 |
| | | `map-fold` | 2 | PR71 | 1.5 | 1.50 | 4.93 | +8 | 1 |
| | | `mapi-fold` | 3 | PR71 | 6.0 | 6.23 | 32.54 | +16 | 262 |
| | | `fold` | 4 | 対照 | – | 1.01 | 2.90 | 0 | 0 |

- `sum-recursion` の `divide-conquer` は木の形の再帰で、基準のループとは命令の並びが違います。参考として残し、対象のチケットはありません。
- 次の変種には、担当のチケットがありません。値を記録し、[PW07](../PW07-wave7-general-mechanisms-for-functional-style-parity.md) の締めくくりで扱いを決めます。
  - `build` の `mapi`・`init`: 原因を調べていません。
  - `stats` の `record-with`（`{ s with f = … }` の連鎖）: スカラーのループになり、ベクトル化されません（PW07 の D7）。
  - `bsearch` の `rec` と `machine` の `mutual-tail`: 原因は分かっていません（PW07 の D7）。二分探索は、範囲の事実の差ではありません（[PR72](../PR72-facts-across-lambda-and-internal-function-boundaries.md) の調査では、2 つの書き方とも `-O0` で `sorted[mid]` の検査が残る）。
- [PR72](../PR72-facts-across-lambda-and-internal-function-boundaries.md) には、主に測る変種がありません。基準の行が遅くならないことの確認と、`iter-chain`・`bsearch` の値の記録に使います。`iter-chain` に残る境界検査は、[PR71](../PR71-single-law-stream-fusion-and-state-machine-seq.md) の対象です。
- `iter-slice-chain`（`Iter.slice |> Iter.filter_map |> Iter.fold`）と `dispatch`（`benchmarks/control` の `match_dispatch` と同じ、要素ごとの 16 分岐の `match`）は、調査にはありません。前者は PR71 の受け入れ条件が使う「`Iter.slice` を源にする連鎖」、後者は [PR69](../PR69-self-tail-loop-normalization-before-analyses.md) の D9 が測る対として足しました。
- `-O0` で完走しないのは、`reduce` の `user-fold-rec` と `sum-recursion` の `nontail` です。どちらも `trap: stack overflow` を標準エラーに書き、終了コード 134 で終わります。1,000 要素では完走します。
  - `user-fold-rec` は、関数値の仮引数を持つ関数の自己末尾呼び出しです。関数値の型は借用を持ちうる型として扱われ（`carries_loans` の `Self::Function`、`src/check.rs:1095`）、`allows_self_tail_arguments`（`src/check.rs:3628`）が偽を返すので、ループにならず、通常の呼び出しのままになります。言語仕様に書いてある動作です（`docs/language/06-numerics-recursion-abi.md:370`）。コールバックが特殊化されないと、`-O3` でも完走しません（下の `budget` の `last`）。PR69 の Phase 4（要承認）が扱います。
  - `nontail` は末尾でない再帰です。`-O0` での変換は、Wave 7 に入っていません（PW07 の「調べたが、この Wave で扱わないもの」）。`-O3` の比を対照として使います。

### リストの走査（`list-scaling`）

所有するリストを 1 回走査します。値は、`MODE 0` の実行との命令数の差です（`-O3`）。

| 変種 | `MODE` | 測る対象 | 8,000 要素 | 16,000 要素 | 32,000 要素 | 1,000,000 要素 |
| --- | ---: | --- | ---: | ---: | ---: | ---: |
| `imp-for`（基準。`for v in xs`） | 1 | – | 2 M 未満 | 2 M 未満 | 2 M 未満 | 約 1 M |
| `pattern`（`v :: rest`、所有） | 2 | PR68 | 56.1 M | 215.4 M | 821.0 M | 測らない |
| `tail`（`List.head` と `List.tail`） | 3 | 対照 | 2 M 未満 | 2 M 未満 | 2 M 未満 | 18.1 M |
| `ref-pattern`（`v :: rest`、借用） | 4 | PR69（Phase 5） | 2 M 未満 | 2 M 未満 | 2 M 未満 | 完走しない |
| `fold`（`List.fold`） | 5 | 対照 | 2 M 未満 | 2 M 未満 | 2 M 未満 | 約 1 M |

- `pattern` は長さが 2 倍になると約 4 倍になります（調査の値は 57 M・214 M・820 M）。1,000,000 要素では終わらないので、32,000 要素までを測ります。
- 32,000 要素までは、ほかの変種の差が `MODE 0` の実行のばらつき（約 2 M）より小さく、値を読めません。1,000,000 要素では、`tail` が 1 要素あたり約 18 命令、`imp-for` と `fold` が約 1 命令です（`MODE 0` の 3 回の実行は 30.2 M〜31.4 M）。`tail` は長さに比例しますが、ループの約 18 倍です。この差の担当のチケットはありません。
- `ref-pattern` は、`-O3` でも 400,000 要素から完走しません（`trap: stack overflow`。200,000 要素では完走する）。部分のビューを仮引数に渡す自己末尾呼び出しが、ループにならないためです（PW07 の記録。PR69 の Phase 5、要承認）。
- `-O0` も同じ傾向です（`pattern` は 57.5 M・218.0 M・823.5 M。1,000,000 要素は、`imp-for` 12.2 M、`tail` 112.2 M、`fold` 39.6 M で、`ref-pattern` は完走しない）。

### 特殊化の予算（`budget`）

この値は調査にはなく、このチケットを書くときに測りました。生成したプログラム（「仕様」）は、1,100 個の関数が、それぞれ別のラムダを、1 つの再帰の高階関数 `my_fold` に渡します。コールバックの特殊化の予算（`MAX_SPECIALIZATIONS = 1024`、`src/call_specialization.rs:3`。`request` が `refused` を立てて `None` を返す、`203-211`）を使い切るので、最後の関数の呼び出しは特殊化されません。出力した IR の `@tz.specialized.` の定義は 1,024 個でした。

| グループ | 変種 | `MODE` | 測る対象 | 入力 | `-O3` | `-O0` |
| --- | --- | ---: | --- | --- | ---: | ---: |
| `budget-first` | `imp`（基準） | 1 | – | 100,000 要素 × 100 反復 | 5.70 命令 | 13.54 命令 |
| | `first`（最初の関数。特殊化される） | 2 | 対照 | 同じ | 1.01 | 4.08（RSS +8 MiB） |
| `budget-last` | `imp`（基準） | 3 | – | 同じ | 7.75 命令 | 13.82 命令 |
| | `last`（最後の関数。予算が尽きた後） | 4 | PR73 | 同じ | 6.87（RSS +8 MiB） | 完走しない |
| `budget-deep` | `imp`（基準） | 3 | – | 1,000,000 要素 × 1 反復 | 完走する | 完走する |
| | `last` | 4 | PR73 | 同じ | 完走しない | 完走しない |

- 完走しない実行は、`trap: stack overflow` を標準エラーに書き、終了コード 134 で終わります。`last` は、`-O3` でも 200,000 要素から完走しません。
- `first` の `-O0`（4.08、RSS +8 MiB）では、スタックが反復の数だけ伸びています。PR69 の調査では、特殊化されたワーカーでも、`user-fold-rec` と同じ理由で自己末尾呼び出しがループになりません（PR69 の Phase 4）。
- 関数が 900 個で予算に収まるプログラムでは、最後の関数も 1,000,000 要素で完走し、比は 1.01 でした。同じソースの関数が、プログラムのほかの部分の特殊化の数によって、完走しなくなります。
- `my_fold` をループで書いた版では、`-O3` の `last` の比は 0.87 で、遅くなりません。LLVM が `my_fold` をインライン化するためと見ています。`-O0` では `first` が 1.82、`last` が 3.45 でした。このため、計測には再帰の版を使います。

### 調査のソースから変えた点

- `arrays` の `imp_scan`: 調査のソースは n 要素の配列を作り、`Array.scan` は初期値を先頭に持つ n + 1 要素の配列を返すので、結果が一致しませんでした。基準を n + 1 要素に直しました。比は 2.85 から 2.78 になりました。
- `builders`: `std-ce`・`user-ce` の基準 `imp_opt`（`MODE 12`）を足しました。調査では、別のプログラムの基準と比べていました。
- `list-map`: 引数を `MODE N REPS` にしました（調査のソースは長さと反復数が固定でした）。
- `list-scaling`: 命令型の基準 `imp_for`（`MODE 1`）を足し、`MODE` の番号を 1 つずつ後ろへずらしました。
- `collections`: 使っていない配列 `xs` を消しました（未使用の仮引数の警告が出るため）。
- `reduce` に `iter-slice-chain`（`MODE 15`）を、`state` に `dispatch` の対（`MODE 40`・`41`）を足しました。

### 計測のソースと値の読み方に関わる、既知の問題

1. `Iter.slice` の結果に `Iter.filter` をつなぐ式は、HEAD でコンパイルできません（[GA27](../../_features/_completed/GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md)）。`reduce` の `iter-chain` は、調査と同じく `Iter.range 0 xs.length |> Iter.map (\i -> xs[i])` から始めます。`iter-slice-chain` は、`Iter.filter` を使わずに `Iter.filter_map` で書きます。
2. `let` で束縛したラムダを型注釈なしでコールバックに渡すと、`E1003` になる形があります（[GA29](../../_features/_completed/GA29-let-bound-lambda-as-callback-fails-with-e1003.md)）。edition 2027 以降では、`Array.map` は借用版の `Array.mapr` に解決されます（`BORROWING_APIS`、`src/check.rs:5577`）。仮引数の型が決まっていない `let` のラムダは、`callback_adapter`（`src/check/checker_expr.rs:10041`）の最初の試行で `ref T` に単一化されます。`let scale = \v -> v * 3 + 1` を `Array.map scale` に渡す形で、`E1003` を確かめました。`reduce` の `let-callbacks` は、`let keep: i64 -> bool = \v -> …` のように型注釈を付けます。
3. macOS では、`Vec` を再確保で 1,000,000 要素まで伸ばして解放すると、1 回につき約 7.7 MiB が最大 RSS に残ります（[GA28](../../_features/_completed/GA28-macos-realloc-doubling-retains-freed-large-blocks.md)）。命令型で書いても同じです。表では `scan` の +150 MiB（20 反復）がこれに当たります。RSS は、同じ反復数の値同士だけを比べ、この増分を書き方の差に数えません。

## 変えてはいけない意味

1. コンパイラ、ランタイム、標準ライブラリの出力を変えない。足すのは `benchmarks/`・`tests/` のファイルと文書で、変えるのは `benchmarks/metrics.mjs`・`benchmarks/run-handoff.mjs`（PX07 の処理を関数にして共有する）だけにする。
2. `benchmarks/run-handoff.mjs` の引数・出力・記録を変えない。`METRICS` に指標を足さない。
3. 1 つのグループの基準と変種は、同じ引数で同じ値を出力する。ランナーは、一致しないときに失敗する。
4. 「完走しない」は結果であり、ランナーの失敗ではない。基準が完走しないときだけ、ランナーは失敗する。
5. Phase 2 のテストは `src/` を読むだけで、書き換えない。台帳の期待値は、走査の出力の写しではなく、「仕様」の分類の表から書く。

## 仕様

### Phase 1: 書き方の対を測るランナー

#### 配置とプログラムの引数

```text
benchmarks/styles/
  cases.mjs                         グループと変種の表、budget のソースを作る関数
  reduce/Main.tz                    1 つの配列の畳み込み
  arrays/Main.tz                    2 つの配列、配列を返す計算、畳み込みでない終端
  option/Main.tz                    オプションの連鎖、クロージャ
  state/Main.tz                     レコードとタプルの状態、再帰の形、相互末尾再帰
  collections/Main.tz, Shape.tt     リスト、二分探索、型クラス、2 次元
  list-scaling/Main.tz              リストの走査（長さを変える）
  builders/Main.tz, Opt.tc, State.tc  利用者定義のビルダー、Seq
  list-map/Main.tz                  List.map と List.mapi
```

- 引数は `MODE N REPS` です（`list-scaling` は `MODE N`）。`MODE 0` は入力を作るだけで、`0` を出力します。ほかの `MODE` は、1 つのカーネルを `REPS` 回実行し、結果の合計を 1 行で出力します。
- `budget` はリポジトリに置かず、ランナーが一時ディレクトリに生成します。

#### ソース（そのまま置く）

`benchmarks/styles/reduce/Main.tz`:

```tsuzuri
// Paired styles (PX08): one reduction over [i64], the sum of v * 3 + 1 for even v, written 15 ways.
// Usage: reduce MODE N REPS (MODE 0 only builds the input).

def mix :: own i64 -> i64 = \i -> (i ^ (Bits.ushr i 7)) * 6364136223846793005 + 1442695040888963407

def imp_for :: ref [i64] -> i64 = \xs ->
    let mut total = 0
    for i in 0 ..< xs.length do
        let v = xs[i]
        if (v & 1) == 0 then total = total + v * 3 + 1
    total

def imp_foreach :: ref [i64] -> i64 = \xs ->
    let mut total = 0
    for v in xs do
        if (v & 1) == 0 then total = total + v * 3 + 1
    total

def fp_fold :: ref [i64] -> i64 = \xs ->
    Array.fold (\acc v -> if (v & 1) == 0 then acc + v * 3 + 1 else acc) 0 xs

def rec go_top :: ref [i64] -> own i64 -> own i64 -> i64 = \xs i acc ->
    if i >= xs.length then acc
    else
        let v = xs[i]
        go_top xs (i + 1) (if (v & 1) == 0 then acc + v * 3 + 1 else acc)

def fp_rec :: ref [i64] -> i64 = \xs -> go_top xs 0 0

def fp_letrec :: ref [i64] -> i64 = \xs ->
    let rec go = \i acc ->
        | i >= xs.length -> acc
        | otherwise ->
            let v = xs[i]
            go (i + 1) (if (v & 1) == 0 then acc + v * 3 + 1 else acc)
    go 0 0

def rec my_fold_rec :: own ('s -> i64 -> 's) -> own 's -> own i64 -> ref [i64] -> 's = \f acc i xs ->
    if i >= xs.length then acc else my_fold_rec f (f acc xs[i]) (i + 1) xs

def fp_user_fold_rec :: ref [i64] -> i64 = \xs ->
    my_fold_rec (\acc v -> if (v & 1) == 0 then acc + v * 3 + 1 else acc) 0 0 xs

def my_fold_loop :: own ('s -> i64 -> 's) -> own 's -> ref [i64] -> 's = \f init xs ->
    let mut acc = init
    for v in xs do acc = f acc v
    acc

def fp_user_fold_loop :: ref [i64] -> i64 = \xs ->
    my_fold_loop (\acc v -> if (v & 1) == 0 then acc + v * 3 + 1 else acc) 0 xs

def fp_pipeline :: ref [i64] -> i64 = \xs ->
    xs |> Array.filter (\v -> (v & 1) == 0) |> Array.map (\v -> v * 3 + 1) |> Array.fold (\acc v -> acc + v) 0

def fp_pipeline_sum :: ref [i64] -> i64 = \xs ->
    xs |> Array.filter (\v -> (v & 1) == 0) |> Array.map (\v -> v * 3 + 1) |> Array.sum

def fp_let_cb :: ref [i64] -> i64 = \xs ->
    let keep: i64 -> bool = \v -> (v & 1) == 0
    let scale: i64 -> i64 = \v -> v * 3 + 1
    xs |> Array.filter keep |> Array.map scale |> Array.fold (\acc v -> acc + v) 0

def triple :: own i64 -> i64 = \v -> v * 3
def inc :: own i64 -> i64 = \v -> v + 1
def is_even :: own i64 -> bool = \v -> (v & 1) == 0

def fp_compose :: ref [i64] -> i64 = \xs ->
    xs |> Array.filter is_even |> Array.map (triple >> inc) |> Array.fold (\acc v -> acc + v) 0

def fp_iter :: ref [i64] -> i64 = \xs ->
    Iter.slice xs |> Iter.fold (\acc (v: ref i64) -> if ((deref v) & 1) == 0 then acc + (deref v) * 3 + 1 else acc) 0

def fp_iter_chain :: ref [i64] -> i64 = \xs ->
    Iter.range 0 xs.length |> Iter.map (\i -> xs[i]) |> Iter.filter (\v -> ((deref v) & 1) == 0) |> Iter.map (\v -> v * 3 + 1) |> Iter.fold (\acc v -> acc + v) 0

def fp_iter_slice_chain :: ref [i64] -> i64 = \xs ->
    Iter.slice xs |> Iter.filter_map (\(v: ref i64) -> if ((deref v) & 1) == 0 then Maybe.Some ((deref v) * 3 + 1) else Maybe.None) |> Iter.fold (\acc v -> acc + v) 0

def fp_range_fold :: ref [i64] -> i64 = \xs ->
    Iter.range 0 xs.length |> Iter.fold (\acc i -> if (xs[i] & 1) == 0 then acc + xs[i] * 3 + 1 else acc) 0

def run :: own i64 -> ref [i64] -> i64 = \mode xs ->
    match mode with
    | 0 -> 0
    | 1 -> imp_for xs
    | 2 -> imp_foreach xs
    | 3 -> fp_fold xs
    | 4 -> fp_rec xs
    | 5 -> fp_letrec xs
    | 6 -> fp_user_fold_rec xs
    | 7 -> fp_user_fold_loop xs
    | 8 -> fp_pipeline xs
    | 9 -> fp_pipeline_sum xs
    | 10 -> fp_let_cb xs
    | 11 -> fp_compose xs
    | 12 -> fp_iter xs
    | 13 -> fp_range_fold xs
    | 14 -> fp_iter_chain xs
    | 15 -> fp_iter_slice_chain xs
    | _ -> -1

def main :: unit -> i32 = \() ->
    let! args_res = Env.args ()
    match args_res with
    | Result.Error _ -> 2
    | Result.Ok args ->
        let m: Maybe<i64> = Parse.parse (ref args[0])
        let n: Maybe<i64> = Parse.parse (ref args[1])
        let r: Maybe<i64> = Parse.parse (ref args[2])
        let mode = Maybe.get m
        let count = Maybe.get n
        let reps = Maybe.get r
        let xs = new [i64](count, \i -> mix i)
        let mut total = 0
        for _ in 0 ..< reps do total = total + run mode (ref xs)
        do! IO.puts total
        0
```

`benchmarks/styles/arrays/Main.tz`:

```tsuzuri
// Paired styles (PX08): kernels over two arrays, kernels whose result is an array, and reductions that are not a fold.
// Usage: arrays MODE N REPS (MODE 0 only builds the inputs).

def mix :: own i64 -> i64 = \i -> (i ^ (Bits.ushr i 7)) * 6364136223846793005 + 1442695040888963407

// --- dot product ---
def imp_dot :: ref [i64] -> ref [i64] -> i64 = \xs ys ->
    let mut total = 0
    let n = Int.min xs.length ys.length
    for i in 0 ..< n do total = total + xs[i] * ys[i]
    total

def fp_dot_fold2 :: ref [i64] -> ref [i64] -> i64 = \xs ys ->
    Array.fold2 (\acc x y -> acc + x * y) 0 xs ys

def fp_dot_map2_sum :: ref [i64] -> ref [i64] -> i64 = \xs ys ->
    Array.map2 (\x y -> x * y) xs ys |> Array.sum

def fp_dot_zip :: ref [i64] -> ref [i64] -> i64 = \xs ys ->
    Array.zip xs ys |> Array.fold (\acc (x, y) -> acc + x * y) 0

def fp_dot_rec :: ref [i64] -> ref [i64] -> i64 = \xs ys ->
    let rec go = \i acc ->
        | i >= xs.length || i >= ys.length -> acc
        | otherwise -> go (i + 1) (acc + xs[i] * ys[i])
    go 0 0

// --- build an output array: ys[i] = xs[i] * 3 + i, then checksum = ys[n/2] + ys.length ---
def checksum :: ref [i64] -> i64 = \ys -> if ys.length == 0 then 0 else ys[ys.length / 2] + ys.length

def imp_build :: ref [i64] -> i64 = \xs ->
    let mut out = Array.zero_create xs.length
    for i in 0 ..< xs.length do Array.write i (xs[i] * 3 + i) (ref mut out)
    checksum (ref out)

def fp_build_mapi :: ref [i64] -> i64 = \xs ->
    let out = Array.mapi (\i x -> x * 3 + i) xs
    checksum (ref out)

def fp_build_init :: ref [i64] -> i64 = \xs ->
    let out = Array.init xs.length (\i -> xs[i] * 3 + i)
    checksum (ref out)

def fp_build_map_map :: ref [i64] -> i64 = \xs ->
    let out = xs |> Array.map (\x -> x * 3) |> Array.mapi (\i x -> x + i)
    checksum (ref out)

// --- filter into a new array (kept: even), checksum ---
def imp_filter :: ref [i64] -> i64 = \xs ->
    let mut out = Vec.with_cap xs.length
    for v in xs do
        if (v & 1) == 0 then Vec.push_mut (v * 3 + 1) (ref mut out)
    let arr = Vec.to_array out
    checksum (ref arr)

def fp_filter_map :: ref [i64] -> i64 = \xs ->
    let arr = xs |> Array.filter (\v -> (v & 1) == 0) |> Array.map (\v -> v * 3 + 1)
    checksum (ref arr)

def fp_choose :: ref [i64] -> i64 = \xs ->
    let arr = Array.choose (\v -> if (v & 1) == 0 then Maybe.Some (v * 3 + 1) else Maybe.None) xs
    checksum (ref arr)

// --- prefix sums: like Array.scan, the result has the initial state first (n + 1 elements) ---
def imp_scan :: ref [i64] -> i64 = \xs ->
    let mut out = Array.zero_create (xs.length + 1)
    let mut acc = 0
    for i in 0 ..< xs.length do
        acc = acc + xs[i]
        Array.write (i + 1) acc (ref mut out)
    checksum (ref out)

def fp_scan :: ref [i64] -> i64 = \xs ->
    let out = Array.scan (\acc x -> acc + x) 0 xs
    checksum (ref out)

// --- exists / count / max: early exit and non-fold reductions over a mapped array ---
def imp_count :: ref [i64] -> i64 = \xs ->
    let mut c = 0
    for v in xs do
        if ((v * 3 + 1) & 7) == 0 then c = c + 1
    c

def fp_count :: ref [i64] -> i64 = \xs ->
    xs |> Array.map (\v -> v * 3 + 1) |> Array.count (\v -> (v & 7) == 0)

def imp_max :: ref [i64] -> i64 = \xs ->
    let mut m = (0 - 9223372036854775807)
    for v in xs do
        let w = v * 3 + 1
        if w > m then m = w
    m

def fp_max :: ref [i64] -> i64 = \xs ->
    xs |> Array.map (\v -> v * 3 + 1) |> Array.max

def fp_max_fold :: ref [i64] -> i64 = \xs ->
    xs |> Array.map (\v -> v * 3 + 1) |> Array.fold (\m w -> if w > m then w else m) (0 - 9223372036854775807)

def run :: own i64 -> ref [i64] -> ref [i64] -> i64 = \mode xs ys ->
    match mode with
    | 0 -> 0
    | 1 -> imp_dot xs ys
    | 2 -> fp_dot_fold2 xs ys
    | 3 -> fp_dot_map2_sum xs ys
    | 4 -> fp_dot_zip xs ys
    | 5 -> fp_dot_rec xs ys
    | 10 -> imp_build xs
    | 11 -> fp_build_mapi xs
    | 12 -> fp_build_init xs
    | 13 -> fp_build_map_map xs
    | 20 -> imp_filter xs
    | 21 -> fp_filter_map xs
    | 22 -> fp_choose xs
    | 30 -> imp_scan xs
    | 31 -> fp_scan xs
    | 40 -> imp_count xs
    | 41 -> fp_count xs
    | 50 -> imp_max xs
    | 51 -> fp_max xs
    | 52 -> fp_max_fold xs
    | _ -> -1

def main :: unit -> i32 = \() ->
    let! args_res = Env.args ()
    match args_res with
    | Result.Error _ -> 2
    | Result.Ok args ->
        let m: Maybe<i64> = Parse.parse (ref args[0])
        let n: Maybe<i64> = Parse.parse (ref args[1])
        let r: Maybe<i64> = Parse.parse (ref args[2])
        let mode = Maybe.get m
        let count = Maybe.get n
        let reps = Maybe.get r
        let xs = new [i64](count, \i -> mix i)
        let ys = new [i64](count, \i -> mix (i + 77))
        let mut total = 0
        for _ in 0 ..< reps do total = total + run mode (ref xs) (ref ys)
        do! IO.puts total
        0
```

`benchmarks/styles/option/Main.tz`:

```tsuzuri
// Paired styles (PX08): option chains (match, Maybe.bind, a computation expression, a user-defined option) and closures.
// Usage: option MODE N REPS (MODE 0 only builds the input).

def mix :: own i64 -> i64 = \i -> (i ^ (Bits.ushr i 7)) * 6364136223846793005 + 1442695040888963407

// ---- option chains: step1 keeps even, step2 keeps (v & 6) != 0, result v * 3 + 1 or 0 ----
def imp_opt :: ref [i64] -> i64 = \xs ->
    let mut total = 0
    for v in xs do
        if (v & 1) == 0 then
            let w = v + 2
            if (w & 6) != 0 then total = total + w * 3 + 1
    total

def step1 :: own i64 -> Maybe<i64> = \v -> if (v & 1) == 0 then Maybe.Some (v + 2) else Maybe.None
def step2 :: own i64 -> Maybe<i64> = \w -> if (w & 6) != 0 then Maybe.Some (w * 3 + 1) else Maybe.None

def fp_maybe_match :: ref [i64] -> i64 = \xs ->
    Array.fold (\acc v ->
        match step1 v with
        | Maybe.None -> acc
        | Maybe.Some w ->
            match step2 w with
            | Maybe.None -> acc
            | Maybe.Some r -> acc + r) 0 xs

def fp_maybe_bind :: ref [i64] -> i64 = \xs ->
    Array.fold (\acc v -> acc + (step1 v |> Maybe.bind step2 |> Maybe.or 0)) 0 xs

def fp_maybe_ce :: ref [i64] -> i64 = \xs ->
    Array.fold (\acc v ->
        let r = Maybe {
            let! w = step1 v
            let! q = step2 w
            return q
        }
        acc + Maybe.or 0 r) 0 xs

// ---- the same with a user-defined option type and user-defined combinators ----
union Opt<'a> = Nope | Got of 'a

def ustep1 :: own i64 -> Opt<i64> = \v -> if (v & 1) == 0 then Opt.Got (v + 2) else Opt.Nope
def ustep2 :: own i64 -> Opt<i64> = \w -> if (w & 6) != 0 then Opt.Got (w * 3 + 1) else Opt.Nope

def obind :: own ('a -> Opt<'b>) -> own Opt<'a> -> Opt<'b> = \f o ->
    match o with
    | Opt.Nope -> Opt.Nope
    | Opt.Got v -> f v

def omap :: own ('a -> 'b) -> own Opt<'a> -> Opt<'b> = \f o ->
    match o with
    | Opt.Nope -> Opt.Nope
    | Opt.Got v -> Opt.Got (f v)

def oor :: own 'a -> own Opt<'a> -> 'a = \d o ->
    match o with
    | Opt.Nope -> d
    | Opt.Got v -> v

def fp_user_bind :: ref [i64] -> i64 = \xs ->
    Array.fold (\acc v -> acc + (ustep1 v |> obind ustep2 |> oor 0)) 0 xs

def fp_user_map_bind :: ref [i64] -> i64 = \xs ->
    Array.fold (\acc v -> acc + (ustep1 v |> omap (\w -> w + 0) |> obind (\w -> ustep2 w) |> oor 0)) 0 xs

// ---- closures: captured environment, partial application, returned closures, closures in data ----
def imp_affine :: own i64 -> own i64 -> ref [i64] -> i64 = \a b xs ->
    let mut total = 0
    for v in xs do total = total + (v * a + b)
    total

def fp_capture :: own i64 -> own i64 -> ref [i64] -> i64 = \a b xs ->
    Array.fold (\acc v -> acc + (v * a + b)) 0 xs

def affine :: own i64 -> own i64 -> own i64 -> i64 = \a b v -> v * a + b

def fp_partial :: own i64 -> own i64 -> ref [i64] -> i64 = \a b xs ->
    let f = affine a b
    Array.fold (\acc v -> acc + f v) 0 xs

def make_affine :: own i64 -> own i64 -> (i64 -> i64) = \a b -> \v -> v * a + b

def fp_returned :: own i64 -> own i64 -> ref [i64] -> i64 = \a b xs ->
    let f = make_affine a b
    Array.fold (\acc v -> acc + f v) 0 xs

def apply_all :: own (i64 -> i64) -> ref [i64] -> i64 = \f xs ->
    Array.fold (\acc v -> acc + f v) 0 xs

def fp_passed :: own i64 -> own i64 -> ref [i64] -> i64 = \a b xs -> apply_all (make_affine a b) xs

record Strategy { scale: i64 -> i64, shift: i64 -> i64 }

def fp_record_fn :: own i64 -> own i64 -> ref [i64] -> i64 = \a b xs ->
    let s = Strategy { scale: \v -> v * a, shift: \v -> v + b }
    Array.fold (\acc v -> acc + s.shift (s.scale v)) 0 xs

def fp_compose :: own i64 -> own i64 -> ref [i64] -> i64 = \a b xs ->
    let f = (\v -> v * a) >> (\v -> v + b)
    Array.fold (\acc v -> acc + f v) 0 xs

def run :: own i64 -> ref [i64] -> i64 = \mode xs ->
    match mode with
    | 0 -> 0
    | 1 -> imp_opt xs
    | 2 -> fp_maybe_match xs
    | 3 -> fp_maybe_bind xs
    | 4 -> fp_maybe_ce xs
    | 5 -> fp_user_bind xs
    | 6 -> fp_user_map_bind xs
    | 10 -> imp_affine (xs.length | 1) 7 xs
    | 11 -> fp_capture (xs.length | 1) 7 xs
    | 12 -> fp_partial (xs.length | 1) 7 xs
    | 13 -> fp_returned (xs.length | 1) 7 xs
    | 14 -> fp_passed (xs.length | 1) 7 xs
    | 15 -> fp_record_fn (xs.length | 1) 7 xs
    | 16 -> fp_compose (xs.length | 1) 7 xs
    | _ -> -1

def main :: unit -> i32 = \() ->
    let! args_res = Env.args ()
    match args_res with
    | Result.Error _ -> 2
    | Result.Ok args ->
        let m: Maybe<i64> = Parse.parse (ref args[0])
        let n: Maybe<i64> = Parse.parse (ref args[1])
        let r: Maybe<i64> = Parse.parse (ref args[2])
        let mode = Maybe.get m
        let count = Maybe.get n
        let reps = Maybe.get r
        let xs = new [i64](count, \i -> mix i)
        let mut total = 0
        for _ in 0 ..< reps do total = total + run mode (ref xs)
        do! IO.puts total
        0
```

`benchmarks/styles/state/Main.tz`:

```tsuzuri
// Paired styles (PX08): record and tuple accumulators, recursion shapes, a state machine by mutual tail
// recursion, and a 16-way match.
// Usage: state MODE N REPS (MODE 0 only builds the input).

def mix :: own i64 -> i64 = \i -> (i ^ (Bits.ushr i 7)) * 6364136223846793005 + 1442695040888963407

// ---- baseline: sum with stats (min, max, sum, count of even) ----
record Stats { lo: i64, hi: i64, sum: i64, evens: i64 }
record Wide { lo: i64, hi: i64, sum: i64, evens: i64, odds: i64, last: i64, xor: i64 }

def imp_stats :: ref [i64] -> i64 = \xs ->
    let mut lo = 9223372036854775807
    let mut hi = 0 - 9223372036854775807
    let mut sum = 0
    let mut evens = 0
    for v in xs do
        if v < lo then lo = v
        if v > hi then hi = v
        sum = sum + v
        if (v & 1) == 0 then evens = evens + 1
    lo ^ hi ^ sum ^ evens

def fp_stats_record :: ref [i64] -> i64 = \xs ->
    let s = Array.fold (\s v -> Stats { lo: (if v < s.lo then v else s.lo), hi: (if v > s.hi then v else s.hi), sum: s.sum + v, evens: (if (v & 1) == 0 then s.evens + 1 else s.evens) }) (Stats { lo: 9223372036854775807, hi: 0 - 9223372036854775807, sum: 0, evens: 0 }) xs
    s.lo ^ s.hi ^ s.sum ^ s.evens

def fp_stats_with :: ref [i64] -> i64 = \xs ->
    let s = Array.fold (\s v ->
        let s1 = if v < s.lo then { s with lo = v } else s
        let s2 = if v > s1.hi then { s1 with hi = v } else s1
        let s3 = { s2 with sum = s2.sum + v }
        if (v & 1) == 0 then { s3 with evens = s3.evens + 1 } else s3) (Stats { lo: 9223372036854775807, hi: 0 - 9223372036854775807, sum: 0, evens: 0 }) xs
    s.lo ^ s.hi ^ s.sum ^ s.evens

def fp_stats_tuple :: ref [i64] -> i64 = \xs ->
    let (lo, hi, sum, evens) = Array.fold (\(lo, hi, sum, evens) v -> ((if v < lo then v else lo), (if v > hi then v else hi), sum + v, (if (v & 1) == 0 then evens + 1 else evens))) (9223372036854775807, 0 - 9223372036854775807, 0, 0) xs
    lo ^ hi ^ sum ^ evens

// 7 fields (56 B): above the 32 B / 4-leaf small-aggregate SSA limit
def imp_wide :: ref [i64] -> i64 = \xs ->
    let mut lo = 9223372036854775807
    let mut hi = 0 - 9223372036854775807
    let mut sum = 0
    let mut evens = 0
    let mut odds = 0
    let mut last = 0
    let mut x = 0
    for v in xs do
        if v < lo then lo = v
        if v > hi then hi = v
        sum = sum + v
        if (v & 1) == 0 then evens = evens + 1 else odds = odds + 1
        last = v
        x = x ^ v
    lo ^ hi ^ sum ^ evens ^ odds ^ last ^ x

def fp_wide :: ref [i64] -> i64 = \xs ->
    let s = Array.fold (\s v -> Wide { lo: (if v < s.lo then v else s.lo), hi: (if v > s.hi then v else s.hi), sum: s.sum + v, evens: (if (v & 1) == 0 then s.evens + 1 else s.evens), odds: (if (v & 1) == 0 then s.odds else s.odds + 1), last: v, xor: s.xor ^ v }) (Wide { lo: 9223372036854775807, hi: 0 - 9223372036854775807, sum: 0, evens: 0, odds: 0, last: 0, xor: 0 }) xs
    s.lo ^ s.hi ^ s.sum ^ s.evens ^ s.odds ^ s.last ^ s.xor

def fp_wide_rec :: ref [i64] -> i64 = \xs ->
    let rec go = \i (s: Wide) ->
        | i >= xs.length -> s
        | otherwise ->
            let v = xs[i]
            go (i + 1) (Wide { lo: (if v < s.lo then v else s.lo), hi: (if v > s.hi then v else s.hi), sum: s.sum + v, evens: (if (v & 1) == 0 then s.evens + 1 else s.evens), odds: (if (v & 1) == 0 then s.odds else s.odds + 1), last: v, xor: s.xor ^ v })
    let s = go 0 (Wide { lo: 9223372036854775807, hi: 0 - 9223372036854775807, sum: 0, evens: 0, odds: 0, last: 0, xor: 0 })
    s.lo ^ s.hi ^ s.sum ^ s.evens ^ s.odds ^ s.last ^ s.xor

// ---- non-tail recursion vs loop (sum) ----
def imp_sum :: ref [i64] -> i64 = \xs ->
    let mut total = 0
    for v in xs do total = total + v
    total

def rec nontail :: ref [i64] -> own i64 -> i64 = \xs i ->
    if i >= xs.length then 0 else xs[i] + nontail xs (i + 1)

def fp_nontail :: ref [i64] -> i64 = \xs -> nontail xs 0

// divide and conquer (tree recursion)
def rec dc :: ref [i64] -> own i64 -> own i64 -> i64 = \xs lo hi ->
    if hi - lo <= 8 then
        let mut t = 0
        for i in lo ..< hi do t = t + xs[i]
        t
    else
        let mid = lo + (hi - lo) / 2
        dc xs lo mid + dc xs mid hi

def fp_dc :: ref [i64] -> i64 = \xs -> dc xs 0 xs.length

// ---- mutual tail recursion: state machine over the array ----
def imp_machine :: ref [i64] -> i64 = \xs ->
    let mut state = 0
    let mut acc = 0
    for v in xs do
        if state == 0 then
            acc = acc + v
            if (v & 3) == 0 then state = 1
        else
            acc = acc ^ v
            if (v & 3) == 1 then state = 0
    acc

def rec st_a :: ref [i64] -> own i64 -> own i64 -> i64 = \xs i acc ->
    if i >= xs.length then acc
    else
        let v = xs[i]
        if (v & 3) == 0 then st_b xs (i + 1) (acc + v) else st_a xs (i + 1) (acc + v)
and st_b :: ref [i64] -> own i64 -> own i64 -> i64 = \xs i acc ->
    if i >= xs.length then acc
    else
        let v = xs[i]
        if (v & 3) == 1 then st_a xs (i + 1) (acc ^ v) else st_b xs (i + 1) (acc ^ v)

def fp_machine :: ref [i64] -> i64 = \xs -> st_a xs 0 0

// ---- a 16-way match per element, by a loop and by a self tail call (the shape of control/match_dispatch) ----
def classify :: own i64 -> i64 = \tag ->
    match tag with
    | 0 -> 17
    | 1 -> 3
    | 2 -> 29
    | 3 -> 7
    | 4 -> 61
    | 5 -> 11
    | 6 -> 83
    | 7 -> 5
    | 8 -> 47
    | 9 -> 19
    | 10 -> 101
    | 11 -> 31
    | 12 -> 53
    | 13 -> 23
    | 14 -> 97
    | _ -> 13

def imp_dispatch :: ref [i64] -> i64 = \xs ->
    let mut total = 0
    for i in 0 ..< xs.length do total = total + classify (xs[i] & 15) * (i + 1)
    total

def rec dispatch_go :: ref [i64] -> own i64 -> own i64 -> i64 = \xs i total ->
    if i >= xs.length then total else dispatch_go xs (i + 1) (total + classify (xs[i] & 15) * (i + 1))

def fp_dispatch :: ref [i64] -> i64 = \xs -> dispatch_go xs 0 0

def run :: own i64 -> ref [i64] -> i64 = \mode xs ->
    match mode with
    | 0 -> 0
    | 1 -> imp_stats xs
    | 2 -> fp_stats_record xs
    | 3 -> fp_stats_with xs
    | 4 -> fp_stats_tuple xs
    | 10 -> imp_wide xs
    | 11 -> fp_wide xs
    | 12 -> fp_wide_rec xs
    | 20 -> imp_sum xs
    | 21 -> fp_nontail xs
    | 22 -> fp_dc xs
    | 30 -> imp_machine xs
    | 31 -> fp_machine xs
    | 40 -> imp_dispatch xs
    | 41 -> fp_dispatch xs
    | _ -> -1

def main :: unit -> i32 = \() ->
    let! args_res = Env.args ()
    match args_res with
    | Result.Error _ -> 2
    | Result.Ok args ->
        let m: Maybe<i64> = Parse.parse (ref args[0])
        let n: Maybe<i64> = Parse.parse (ref args[1])
        let r: Maybe<i64> = Parse.parse (ref args[2])
        let mode = Maybe.get m
        let count = Maybe.get n
        let reps = Maybe.get r
        let xs = new [i64](count, \i -> mix i)
        let mut total = 0
        for _ in 0 ..< reps do total = total + run mode (ref xs)
        do! IO.puts total
        0
```

`benchmarks/styles/collections/Main.tz`:

```tsuzuri
// Paired styles (PX08): list reductions, binary search by recursion, generic code through a class, and a 2-D sum.
// Usage: collections MODE N REPS (MODE 0 only builds the inputs; MODE 4 is quadratic until PR68).

def mix :: own i64 -> i64 = \i -> (i ^ (Bits.ushr i 7)) * 6364136223846793005 + 1442695040888963407

// ---- list: sum of v*3+1 for even v ----
def imp_list :: ref [|i64|] -> i64 = \xs ->
    let mut total = 0
    for v in xs do
        if (v & 1) == 0 then total = total + v * 3 + 1
    total

def fp_list_fold :: ref [|i64|] -> i64 = \xs ->
    List.fold (\acc v -> if (v & 1) == 0 then acc + v * 3 + 1 else acc) 0 xs

def fp_list_pipeline :: ref [|i64|] -> i64 = \xs ->
    xs |> List.filter (\v -> (v & 1) == 0) |> List.map (\v -> v * 3 + 1) |> List.fold (\acc v -> acc + v) 0

def rec list_go :: own [|i64|] -> own i64 -> i64 = \xs acc ->
    match xs with
    | [||] -> acc
    | v :: rest -> list_go rest (if (v & 1) == 0 then acc + v * 3 + 1 else acc)

def fp_list_match :: ref [|i64|] -> i64 = \xs -> list_go (List.copy xs) 0

// ---- binary search: count how many of the first K probes are found ----
def imp_bsearch :: ref [i64] -> own i64 -> bool = \sorted key ->
    let mut lo = 0
    let mut hi = sorted.length
    while lo < hi do
        let mid = lo + (hi - lo) / 2
        if sorted[mid] < key then lo = mid + 1 else hi = mid
    lo < sorted.length && sorted[lo] == key

def rec bs_go :: ref [i64] -> own i64 -> own i64 -> own i64 -> bool = \sorted key lo hi ->
    if lo >= hi then lo < sorted.length && sorted[lo] == key
    else
        let mid = lo + (hi - lo) / 2
        if sorted[mid] < key then bs_go sorted key (mid + 1) hi else bs_go sorted key lo mid

def fp_bsearch :: ref [i64] -> own i64 -> bool = \sorted key -> bs_go sorted key 0 sorted.length

def imp_probe :: ref [i64] -> i64 = \sorted ->
    let mut found = 0
    for i in 0 ..< 200000 do
        if imp_bsearch sorted (i * 7) then found = found + 1
    found

def fp_probe :: ref [i64] -> i64 = \sorted ->
    Iter.range 0 200000 |> Iter.fold (\found i -> if fp_bsearch sorted (i * 7) then found + 1 else found) 0

// ---- generic code through a user class ----
record Sq { side: i64 }
instance Shape<Sq> {
    fn area s = s.side * s.side
}

def total_area :: Shape<'a> => ref ['a] -> i64 = \shapes ->
    Array.foldr (\acc s -> acc + Shape.area s) 0 shapes

def imp_area :: ref [Sq] -> i64 = \shapes ->
    let mut total = 0
    for i in 0 ..< shapes.length do total = total + shapes[i].side * shapes[i].side
    total

// ---- 2-D: sum of a[i][j] * (i + j) over rows x cols stored as array of arrays ----
def imp_grid :: ref [[i64]] -> i64 = \grid ->
    let mut total = 0
    for i in 0 ..< grid.length do
        for j in 0 ..< grid[i].length do total = total + grid[i][j] * (i + j)
    total

def fp_grid_mapi :: ref [[i64]] -> i64 = \grid ->
    Array.mapir (\i row -> Array.mapi (\j v -> v * (i + j)) row |> Array.sum) grid |> Array.sum

def run :: own i64 -> ref [|i64|] -> ref [i64] -> ref [Sq] -> ref [[i64]] -> i64 = \mode ls sorted shapes grid ->
    match mode with
    | 0 -> 0
    | 1 -> imp_list ls
    | 2 -> fp_list_fold ls
    | 3 -> fp_list_pipeline ls
    | 4 -> fp_list_match ls
    | 10 -> imp_probe sorted
    | 11 -> fp_probe sorted
    | 20 -> imp_area shapes
    | 21 -> total_area shapes
    | 30 -> imp_grid grid
    | 31 -> fp_grid_mapi grid
    | _ -> -1

def main :: unit -> i32 = \() ->
    let! args_res = Env.args ()
    match args_res with
    | Result.Error _ -> 2
    | Result.Ok args ->
        let m: Maybe<i64> = Parse.parse (ref args[0])
        let n: Maybe<i64> = Parse.parse (ref args[1])
        let r: Maybe<i64> = Parse.parse (ref args[2])
        let mode = Maybe.get m
        let count = Maybe.get n
        let reps = Maybe.get r
        let ls = new [|i64|](count, \i -> mix i)
        let sorted = new [i64](count, \i -> i * 3)
        let shapes = new [Sq](count, \i -> Sq { side: i & 1023 })
        let grid = new [[i64]](1000, \i -> new [i64](count / 1000, \j -> mix (i * 1000 + j)))
        let mut total = 0
        for _ in 0 ..< reps do total = total + run mode (ref ls) (ref sorted) (ref shapes) (ref grid)
        do! IO.puts total
        0
```

`benchmarks/styles/collections/Shape.tt`:

```tsuzuri
class Shape<'a> {
    def area :: ref 'a -> i64
}
```

`benchmarks/styles/list-scaling/Main.tz`:

```tsuzuri
// Paired styles (PX08): one traversal of an owned list, to see how the cost grows with the length.
// Usage: list-scaling MODE N (MODE 0 only builds the list; 1 for, 2 pattern, 3 List.tail, 4 ref pattern, 5 List.fold).

def imp_for :: ref [|i64|] -> i64 = \xs ->
    let mut total = 0
    for v in xs do total = total + v
    total

def rec by_pattern :: own [|i64|] -> own i64 -> i64 = \xs acc ->
    match xs with
    | [||] -> acc
    | v :: rest -> by_pattern rest (acc + v)

def rec by_tail :: own [|i64|] -> own i64 -> i64 = \xs acc ->
    if List.is_empty (ref xs) then acc
    else
        let v = List.head (ref xs)
        by_tail (List.tail xs) (acc + v)

def rec by_ref_pattern :: ref [|i64|] -> own i64 -> i64 = \xs acc ->
    match xs with
    | [||] -> acc
    | v :: rest -> by_ref_pattern (ref rest) (acc + v)

def by_fold :: ref [|i64|] -> i64 = \xs -> List.fold (\acc v -> acc + v) 0 xs

def rec build :: own i64 -> own [|i64|] -> [|i64|] = \n acc ->
    if n == 0 then acc else build (n - 1) (List.cons n acc)

def main :: unit -> i32 = \() ->
    let! args_res = Env.args ()
    match args_res with
    | Result.Error _ -> 2
    | Result.Ok args ->
        let m: Maybe<i64> = Parse.parse (ref args[0])
        let n: Maybe<i64> = Parse.parse (ref args[1])
        let mode = Maybe.get m
        let count = Maybe.get n
        let ls = build count [||]
        let r = match mode with
            | 0 -> 0
            | 1 -> imp_for (ref ls)
            | 2 -> by_pattern ls 0
            | 3 -> by_tail ls 0
            | 4 -> by_ref_pattern (ref ls) 0
            | _ -> by_fold (ref ls)
        do! IO.puts r
        0
```

`benchmarks/styles/builders/Main.tz`:

```tsuzuri
// Paired styles (PX08): a user-defined State builder, a user-defined option builder next to std Maybe, and Seq.
// Usage: builders MODE N REPS (MODE 0 only builds the input).

def mix :: own i64 -> i64 = \i -> (i ^ (Bits.ushr i 7)) * 6364136223846793005 + 1442695040888963407

// ---- State-like builder (user-defined) vs direct state threading ----
def get :: own i64 -> (i64 * i64) = \s -> (s, s)
def put :: own i64 -> (i64 -> (unit * i64)) = \v -> \_s -> ((), v)

def st_step :: own i64 -> (i64 -> (i64 * i64)) = \v -> State {
    let! s = get
    do! put (s * 31 + v)
    return s ^ v
}

def direct_step :: own i64 -> own i64 -> (i64 * i64) = \v s -> (s ^ v, s * 31 + v)

def imp_state :: ref [i64] -> i64 = \xs ->
    let mut s = 7
    let mut out = 0
    for v in xs do
        out = out + (s ^ v)
        s = s * 31 + v
    out + s

def fp_direct :: ref [i64] -> i64 = \xs ->
    let (out, s) = Array.fold (\(out, s) v ->
        let (r, s1) = direct_step v s
        (out + r, s1)) (0, 7) xs
    out + s

def fp_state_ce :: ref [i64] -> i64 = \xs ->
    let (out, s) = Array.fold (\(out, s) v ->
        let (r, s1) = (st_step v) s
        (out + r, s1)) (0, 7) xs
    out + s

// ---- user-defined option builder (same body as std Maybe) vs std Maybe CE ----
def step1 :: own i64 -> Maybe<i64> = \v -> if (v & 1) == 0 then Maybe.Some (v + 2) else Maybe.None
def step2 :: own i64 -> Maybe<i64> = \w -> if (w & 6) != 0 then Maybe.Some (w * 3 + 1) else Maybe.None

def imp_opt :: ref [i64] -> i64 = \xs ->
    let mut total = 0
    for v in xs do
        if (v & 1) == 0 then
            let w = v + 2
            if (w & 6) != 0 then total = total + w * 3 + 1
    total

def fp_std_ce :: ref [i64] -> i64 = \xs ->
    Array.fold (\acc v ->
        let r = Maybe {
            let! w = step1 v
            let! q = step2 w
            return q
        }
        acc + Maybe.or 0 r) 0 xs

def fp_user_ce :: ref [i64] -> i64 = \xs ->
    Array.fold (\acc v ->
        let r = Opt {
            let! w = step1 v
            let! q = step2 w
            return q
        }
        acc + Maybe.or 0 r) 0 xs

// ---- Seq (lazy) vs loop ----
def imp_sum :: ref [i64] -> i64 = \xs ->
    let mut total = 0
    for v in xs do
        if (v & 1) == 0 then total = total + v * 3 + 1
    total

def fp_seq :: ref [i64] -> i64 = \xs ->
    let mut total = 0
    for v in Seq.map (\v -> v * 3 + 1) (Seq.filter (\v -> ((deref v) & 1) == 0) (Array.to_seq (deref xs))) do total = total + v
    total

def run :: own i64 -> ref [i64] -> i64 = \mode xs ->
    match mode with
    | 0 -> 0
    | 1 -> imp_state xs
    | 2 -> fp_direct xs
    | 3 -> fp_state_ce xs
    | 10 -> fp_std_ce xs
    | 11 -> fp_user_ce xs
    | 12 -> imp_opt xs
    | 20 -> imp_sum xs
    | 21 -> fp_seq xs
    | _ -> -1

def main :: unit -> i32 = \() ->
    let! args_res = Env.args ()
    match args_res with
    | Result.Error _ -> 2
    | Result.Ok args ->
        let m: Maybe<i64> = Parse.parse (ref args[0])
        let n: Maybe<i64> = Parse.parse (ref args[1])
        let r: Maybe<i64> = Parse.parse (ref args[2])
        let mode = Maybe.get m
        let count = Maybe.get n
        let reps = Maybe.get r
        let xs = new [i64](count, \i -> mix i)
        let mut total = 0
        for _ in 0 ..< reps do total = total + run mode (ref xs)
        do! IO.puts total
        0
```

`benchmarks/styles/builders/Opt.tc`:

```tsuzuri
def Return :: own 'a -> Maybe<'a>
fn Return value = Maybe.Some value

def Bind :: own Maybe<'a> -> own ('a -> Maybe<'b>) -> Maybe<'b>
fn Bind m next =
    match m with
    | Maybe.None -> Maybe.None
    | Maybe.Some v -> next v
```

`benchmarks/styles/builders/State.tc`:

```tsuzuri
def Return :: own 'a -> (i64 -> ('a * i64))
fn Return value = \s -> (value, s)

def Bind :: own (i64 -> ('a * i64)) -> own ('a -> (i64 -> ('b * i64))) -> (i64 -> ('b * i64))
fn Bind m next = \s ->
    let (a, s1) = m s
    (next a) s1
```

`benchmarks/styles/list-map/Main.tz`:

```tsuzuri
// Paired styles (PX08): List.map (a compiler builtin) and List.mapi (std code) before a fold.
// Usage: list-map MODE N REPS (MODE 0 only builds the list).

def mix :: own i64 -> i64 = \i -> (i ^ (Bits.ushr i 7)) * 6364136223846793005 + 1442695040888963407

def imp :: ref [|i64|] -> i64 = \xs ->
    let mut total = 0
    for v in xs do total = total + v * 3 + 1
    total

def fp_map :: ref [|i64|] -> i64 = \xs ->
    List.map (\v -> v * 3 + 1) xs |> List.fold (\acc v -> acc + v) 0

def fp_mapi :: ref [|i64|] -> i64 = \xs ->
    List.mapi (\_i v -> v * 3 + 1) xs |> List.fold (\acc v -> acc + v) 0

def fp_fold :: ref [|i64|] -> i64 = \xs ->
    List.fold (\acc v -> acc + v * 3 + 1) 0 xs

def run :: own i64 -> ref [|i64|] -> i64 = \mode ls ->
    match mode with
    | 0 -> 0
    | 1 -> imp ls
    | 2 -> fp_map ls
    | 3 -> fp_mapi ls
    | 4 -> fp_fold ls
    | _ -> -1

def main :: unit -> i32 = \() ->
    let! args_res = Env.args ()
    match args_res with
    | Result.Error _ -> 2
    | Result.Ok args ->
        let m: Maybe<i64> = Parse.parse (ref args[0])
        let n: Maybe<i64> = Parse.parse (ref args[1])
        let r: Maybe<i64> = Parse.parse (ref args[2])
        let mode = Maybe.get m
        let count = Maybe.get n
        let reps = Maybe.get r
        let ls = new [|i64|](count, \i -> mix i)
        let mut total = 0
        for _ in 0 ..< reps do total = total + run mode (ref ls)
        do! IO.puts total
        0
```

`budget` のソースを作る関数（`benchmarks/styles/cases.mjs` に置く）:

```js
// The source of the generated program `budget`: `kernels` functions that each pass a lambda of their own to one
// recursive higher-order fold, so that each asks for a callback specialisation of its own.
export function budgetSource(kernels) {
  const lines = [
    "// Paired styles (PX08), generated by benchmarks/styles/cases.mjs: more callback specialisations than the budget.",
    `// Usage: budget MODE N REPS (MODE 0 only builds the input; 1 and 2 use the first kernel, 3 and 4 the last of ${kernels}).`,
    "",
    "def mix :: own i64 -> i64 = \\i -> (i ^ (Bits.ushr i 7)) * 6364136223846793005 + 1442695040888963407",
    "",
    "def imp :: own i64 -> ref [i64] -> i64 = \\c xs ->",
    "    let mut total = 0",
    "    for v in xs do",
    "        if (v & 1) == 0 then total = total + v * 3 + c",
    "    total",
    "",
    "def rec my_fold :: own ('s -> i64 -> 's) -> own 's -> own i64 -> ref [i64] -> 's = \\f acc i xs ->",
    "    if i >= xs.length then acc else my_fold f (f acc xs[i]) (i + 1) xs",
    "",
  ];
  for (let k = 0; k < kernels; ++k) {
    lines.push(`def k${k} :: ref [i64] -> i64 = \\xs ->`,
      `    my_fold (\\acc v -> if (v & 1) == 0 then acc + v * 3 + ${k} else acc) 0 0 xs`, "");
  }
  lines.push("def touch :: ref [i64] -> i64 = \\xs ->", "    let mut total = 0");
  for (let k = 0; k < kernels; ++k) lines.push(`    total = total + k${k} xs`);
  lines.push("    total", "",
    "def run :: own i64 -> ref [i64] -> i64 = \\mode xs ->",
    "    match mode with",
    "    | 0 -> 0",
    "    | 1 -> imp 0 xs",
    "    | 2 -> k0 xs",
    `    | 3 -> imp ${kernels - 1} xs`,
    `    | 4 -> k${kernels - 1} xs`,
    "    | _ -> -1",
    "",
    "def main :: unit -> i32 = \\() ->",
    "    let! args_res = Env.args ()",
    "    match args_res with",
    "    | Result.Error _ -> 2",
    "    | Result.Ok args ->",
    "        let m: Maybe<i64> = Parse.parse (ref args[0])",
    "        let n: Maybe<i64> = Parse.parse (ref args[1])",
    "        let r: Maybe<i64> = Parse.parse (ref args[2])",
    "        let mode = Maybe.get m",
    "        let count = Maybe.get n",
    "        let reps = Maybe.get r",
    "        let xs = new [i64](count, \\i -> mix i)",
    "        let one = new [i64](1, \\i -> mix i)",
    "        let mut total = touch (ref one)",
    "        for _ in 0 ..< reps do total = total + run mode (ref xs)",
    "        do! IO.puts total",
    "        0");
  return `${lines.join("\n")}\n`;
}
```

#### `benchmarks/styles/cases.mjs` の表

- `GROUPS` は、「現状と計測」の 3 つの表の、プログラム・グループ・変種・`MODE`・測る対象の列をそのまま持ちます。1 つの要素の形は次のとおりです。

  ```js
  // One group: the formulations of one computation in one program. `measures` lists the Wave 7 tickets that a
  // formulation measures; an empty list is a control.
  { program: "reduce", group: "reduce", reference: { variant: "imp-for", mode: 1 },
    formulations: [{ variant: "fold", mode: 3, measures: [] }, { variant: "pipeline-sum", mode: 9, measures: ["PR71"] }] }
  ```

- 「測る対象」が「対照」「参考」「未割り当て」の変種は、`measures` を空にします。括弧の中の Phase の番号は、`measures` に入れません（`user-fold-rec` は `["PR69"]`）。
- 変種に `maxN` があるとき、ランナーは、それより大きい `N` でその変種を測りません。`list-scaling` の `pattern` に `maxN: 32000` を付けます。[PR68](../PR68-owned-list-cons-pattern-tail-consumes-at-last-use.md) が、費用が長さに比例するようになった後に外します。
- 大きさは次のとおりです。`visits` は、要素 1 個あたりの値を求めるときの割る数です。

  | グループ | 通常（`-O3`） | 通常（`-O0`） | `--quick` | `visits` |
  | --- | --- | --- | --- | --- |
  | 下の行以外 | `N` 1,000,000、`REPS` 20 | `REPS` 5 | `N` 1,000、`REPS` 2 | `N × REPS` |
  | `bsearch` | 同じ | 同じ | 同じ | `200000 × REPS`（探索の回数は `N` によらず 200,000） |
  | `list-scaling` | `N` 8,000・16,000・32,000・1,000,000（`pattern` は 32,000 まで） | 同じ | `N` 100・200・400 | `N` |
  | `budget-first`・`budget-last` | 関数 1,100 個、`N` 100,000、`REPS` 100 | `REPS` 100 | 関数 40 個、`N` 1,000、`REPS` 2 | `N × REPS` |
  | `budget-deep` | 関数 1,100 個、`N` 1,000,000、`REPS` 1 | `REPS` 1 | 測らない | `N × REPS` |

- `collections` の `MODE 4`（`v :: rest` のパターンによるリストの畳み込み）は、表に入れません。今は長さの 2 乗の費用で、1,000,000 要素では終わらないためです。[PR68](../PR68-owned-list-cons-pattern-tail-consumes-at-last-use.md) の後に、`list-reduce` の変種 `pattern` として足せます。

#### PX07 から使うもの

| PX07 が足すもの | このチケットでの使い方 |
| --- | --- |
| 指標 `instructions`（単位 `count`、PX07 D2） | 記録の `metric` にそのまま使う。指標は足さない |
| 実行命令数の読み方（PX07 D3。macOS は `/usr/bin/time -l` の `instructions retired`、Linux は `perf stat -x, -e instructions:u`。`perf` のないホストと Windows では測らず、「測れない」と表示して終了コード 0） | 同じ読み方を使う。PX07 が `benchmarks/run-handoff.mjs` の中に書いた処理を、関数として `benchmarks/metrics.mjs` へ移し、2 つのランナーが呼ぶ |
| `benchmarks/handoff/free_probe.c` と、その読み込ませ方（macOS は `DYLD_INSERT_LIBRARIES`、Linux は `LD_PRELOAD`）、出力の行 `free_probe: null=<N> nonnull=<M>` | ソースを変えずに使う。ビルドして読み込ませる処理を、関数として `benchmarks/metrics.mjs` へ移す |
| ランナーの引数の形（`[compiler] [--samples N] [--metrics DIR]`、既定の標本数 9）、ビルドの引数 `-O3 --cpu generic --no-kg`、ビルド構成ごとに別の `TSUZURI_CACHE_DIR` | 同じにする |
| PX01 形式の記録（`captureRun`・`makeRecord`・`writeRecords`、`language` は `tsuzuri`、`variant` は書き方の名前） | 同じにする。ファイルは `DIR/styles.jsonl`、`suite` は `styles` |

使わないものは 2 つです。

- 反復数を変えた 2 回の実行の差で求める方法。このチケットは、`MODE 0` の実行との差で求めます（D2）。
- LTO の構成を `phase` に書く方法。`validateRecord` は、`phase_time` 以外の指標の `phase` を null に限ります（`benchmarks/metrics.mjs:195-196`）。このチケットは既定のビルドだけを測り、`phase` を書きません。

#### `benchmarks/metrics.mjs` に置く共有の関数

PX07 の実装を読み（`grep -n "instructions retired\|perf\|free_probe" benchmarks/run-handoff.mjs`）、同じ処理を次の 3 つの関数にまとめて export します。`benchmarks/run-handoff.mjs` は、これを import して呼ぶ形に変えます。出力は変えません。PX07 が同じ役割の関数をすでに export しているときは、その名前のまま使い、足りない戻り値だけを足します。

```js
// One run of a program: its exit status, output, retired instructions and peak RSS. A run that fails is a
// result, not an error. `instructions` and `peak_rss_bytes` are null on a host that cannot measure them.
export function measureRun(command, args, { env = process.env, timeoutMs = 120_000, system = platform() } = {})
// -> { status, signal, timedOut, stdout, stderr, instructions, peak_rss_bytes }

// The shared library of benchmarks/handoff/free_probe.c, built in `directory`; null on a host where PX07 does
// not load the probe.
export function buildFreeProbe(directory, clang = process.env.TSUZURI_CLANG ?? "clang")

// One run with the probe loaded: the counts of its `free_probe: null=<N> nonnull=<M>` line.
export function countFrees(library, command, args, { env = process.env, timeoutMs = 120_000 } = {})
// -> { status, null: N, nonnull: M }
```

- `measureRun` は、macOS では 1 回の `/usr/bin/time -l -o <file>` の実行から、`instructions retired` と `maximum resident set size` の両方を読みます。Linux の実行命令数は PX07 の実装のままにし、最大 RSS は `parseTimeOutput` の linux の分岐（`/usr/bin/time -v`）で読みます。1 回の実行で両方を読めないときは、別々に 1 回ずつ実行します。
- `measureProcess`（`benchmarks/metrics.mjs:292-344`）は、終了コードが 0 でないと例外を投げます（`327-330`）。カーネルの実行には使いません。

#### ランナー `benchmarks/run-styles.mjs`

- 使い方: `node benchmarks/run-styles.mjs [compiler] [--quick] [--samples N] [--only GROUP,...] [--opt O3|O0|both] [--no-frees] [--metrics DIR] [--json FILE]`。既定は、コンパイラが `target/release/tsuzuri`、`--samples 9`（`--quick` は 1）、`--opt both`。`--quick` なしで `--metrics` があるとき、標本数が 9 未満なら拒否します。
- `parseArguments(args)` と `runStyles(options)` を export し、ファイルの末尾で直接の実行を判定します（`benchmarks/run-list-memory.mjs:19-53`・`231` と同じ書き方）。`runStyles` は、下の集計のオブジェクトを返します。
- ビルド: プログラムごとに、`tsuzuri build <dir> -O3 --cpu generic --no-kg -o <out>`、`-O0` の同じコマンド、解放の数を数えるための `-O3 --cpu generic --no-kg --allocator system` の 3 つです。構成ごとに別の `TSUZURI_CACHE_DIR`（一時ディレクトリの下）を使います。
- 計測（グループ、最適化の水準、大きさごと）:
  1. `MODE 0` を標本数だけ実行し、実行命令数の中央値 `S` と、最大と最小の差 `W` を求める。
  2. 基準、変種の順に、標本数だけ実行する。終了コードが 0 でない、またはタイムアウト（1 回 120 秒）の変種は「完走しない」とし、残りの標本を実行しない。理由は、標準エラーの最初の空でない行（なければシグナル名、タイムアウトなら `timeout`）にする。
  3. 完走した実行の標準出力が、基準の標準出力と違えば、プログラム・`MODE`・引数・2 つの出力を示して失敗する。
  4. 標本の値は `max(0, 実行命令数 − S)`（整数）にする。
  5. `--no-frees` がなく、`buildFreeProbe` がライブラリを返すとき、`--allocator system` の実行ファイルで `MODE 0` と各変種を 1 回ずつ `countFrees` で実行し、1 反復あたりの解放の数 `(変種の nonnull − MODE 0 の nonnull) / REPS` を求める。`-O3` だけで測る。
- 記録（`--metrics DIR` があるとき、`DIR/styles.jsonl`）:
  - `suite` は `styles`、`workload` はグループ名、`size` は `visits`、`language` は `tsuzuri`、`variant` は変種の名前、`target` は `native`、`opt` は `O3` か `O0`、`cpu_mode` は `generic`。
  - 指標は `instructions`（標本は上の 4 の値）と `peak_rss`（その実行の最大 RSS）の 2 つ。完走しない変種の記録は書かない。実行命令数を測れないホストでは、`peak_rss` だけを書く。
  - `DIR/styles.jsonl` がすでにあるときは、計測の前に失敗する（`writeRecords` は上書きしない、`benchmarks/metrics.mjs:219`）。
- 集計（`--json FILE`。`--metrics` があって `--json` がないときは `DIR/styles-summary.json`）:

  ```json
  { "schema": 1, "mode": "benchmark", "samples": 9, "compiler_sha256": "…", "instructions": "measured", "frees": "measured",
    "groups": [ { "program": "reduce", "group": "reduce", "opt": "O0", "n": 1000000, "reps": 5, "visits": 5000000,
      "setup_spread": 1400000, "reference": "imp-for",
      "formulations": [
        { "variant": "imp-for", "measures": [], "status": "ok", "checksum": "5198034274794608320",
          "instructions_per_visit": 12.81, "ratio": 1, "peak_rss_bytes": 9977856 },
        { "variant": "user-fold-rec", "measures": ["PR69"], "status": "trap: stack overflow", "exit": 134 } ] } ] }
  ```

  - `-O3` の要素の各変種には、`"frees_per_rep"`（1 反復あたりの解放の数）も書く。
  - `instructions` と `frees` は、測れないホストでは `"unavailable"` にし、値のキーを省く。
  - `ratio` は「変種の標本の中央値 ÷ 基準の標本の中央値」。基準の中央値が `W` 以下のときは、`ratio` を省き、`"below_noise": true` を書く（`list-scaling` の線形の変種と、`--quick` の実行がこれに当たる）。
  - `list-scaling` は長さごとに 1 つの要素を書く。2 番目以降の長さの要素の各変種に、`"growth"`（その長さの中央値 ÷ 1 つ前の長さの中央値）を足す。どちらかが `W` 以下か、どちらかで完走しないときは省く。
- 標準出力: グループ、変種、測る対象、`-O3` の要素 1 個あたりの命令数、`-O3` の比、最大 RSS（MiB）、1 反復あたりの解放の数、`-O0` の比（完走しないときは `完走しない（<理由>）`）の表を書く。macOS では、表の後に、RSS の注意（「現状と計測」の既知の問題 3）を 1 行で書く。
- 「完走しない」の判定は、`classifyRun({ status, signal, timedOut, stderr })` として export します。戻り値は `{ completed: true }` か `{ completed: false, reason }` です。

#### 後続のチケットの使い方

- before と after: `node benchmarks/run-styles.mjs target/release/tsuzuri --only option-chain,option-builder --metrics target/perf/PR67-before`。比べるときは `node benchmarks/metrics.mjs report target/perf/PR67-after --baseline target/perf/PR67-before` を使います。
- 受け入れ条件には、同じ計測機の `styles-summary.json` の `ratio`、`status`、`frees_per_rep` を使います。

### Phase 2: 名前による判定の台帳のテスト

#### 走査

`tests/std_name_ledger.rs`（新規）は、`src/` の下の `.rs` を、パスの順に 1 行ずつ読みます。テストは `Path::new(env!("CARGO_MANIFEST_DIR")).join("src")` から読みます（`tests/suite_tooling.rs:51-56` の `suite_completeness` と同じ書き方）。

1. 名前が `tests.rs` のファイルは読まない。
2. 行が `#[cfg(test)]` だけで、次の行が `mod ` で始まり `{` で終わるとき、次に `}` だけの行が来るまでを読み飛ばす。
3. 文字列リテラルの外の最初の `//` から行末までを取り除く。文字列の中かどうかは、`"` で切り替え、文字列の中の `\` の次の 1 文字を飛ばして判定する。行ごとに判定をやり直す。
4. 行の先頭の空白と、`pub`・`pub(…)`・`const`・`async`・`unsafe`・`extern "C"` を取り除いた残りが `fn ` と識別子で始まり、行が `;` で終わらないとき、「字下げの幅と関数名」をスタックに積む。行が「その字下げの空白 + `}`」だけのとき、スタックから下ろす。
5. 判定の行（下の表）は、スタックの一番上の関数のものにする。スタックが空なら、関数名を `(file)` にする。同じファイルの同じ名前の関数は、1 つの箇所にまとめる。
6. スタックの一番上の関数には、その本体の行にある、識別子の形の文字列リテラル（`[A-Za-z_][A-Za-z0-9_]*`）も集める（「本体の名前」）。

| 型 | 行の条件 | 集める名前 |
| --- | --- | --- |
| K1 | `.module == "` か `.module != "` の後に、大文字で始まる英数字だけのリテラルが続く | そのリテラル |
| K2 | `.module.as_str()` と `match` を含み、文字列リテラルがないか、大文字で始まる英数字だけのリテラルがある | その行の、大文字で始まる英数字だけのリテラル |
| K3 | `.split(".$mono.")` を含む | なし |
| K4 | `ModuleOrigin::Std`・`names_std_module(`・`.origin("` のどれかと、大文字で始まる英数字だけのリテラルを含む。同じ行に K1 がなく、`fn names_std_module` を含まない | その行の、大文字で始まる英数字だけのリテラル |
| K5 | `name == "` か `name != "` の後に `大文字始まり.大文字始まり` の形のリテラルが続く。または、`.name.as_str()` と `match` を含み、その形のリテラルがある | その形のリテラル |
| K6 | `== "` か `!= "` の後に、`Some`・`None`・`Ok`・`Error` のどれかのリテラルが続く | そのリテラル |
| K7 | 関数の見出しの行が `(builtin: Builtin)` を含み、関数名が `callback` か `higher_order` を含む | その関数の本体の、`Builtin::` に続く識別子（1 つもなければ箇所にしない） |

走査の結果は、箇所（ファイルと関数名）ごとの、型の集合、名前の集合、本体の名前の集合です。集合は `BTreeSet` で持ちます。

#### 台帳

```rust
/// Why a place may decide by a std name.
enum Class {
    /// A faster path that the compiler chooses by a name. `owners` are the Wave 7 tickets that are expected
    /// to remove the check (empty when none is assigned yet); `path` says which path the name selects.
    Performance { owners: &'static [&'static str], path: &'static str },
    /// Kept, for the reason given.
    Kept(&'static str),
}

struct Entry {
    file: &'static str,
    function: &'static str,
    /// The kinds that the scan finds, in order: "K1 K3".
    kinds: &'static str,
    /// The names, sorted. Of a `Performance` entry: the names of the trigger lines and of the body.
    names: &'static [&'static str],
    class: Class,
}

const LEDGER: &[Entry] = &[/* sorted by file, then function */];
```

- `Performance` の項目は、名前を「判定の行の名前 ∪ 本体の名前」と照合します。`Kept` の項目は、判定の行の名前だけと照合します。
- `Kept` の理由は、`tests/std_argument_order.rs:53-58` の `HANDLE` などと同じく、定数にして共有します。定数の名前は下の表の「区分」です。

#### 起票時の台帳（HEAD `83f62df9`、130 か所）

性能の経路を選ぶ判定（`Performance`）は 17 か所です。行は、関数の中で最初に一致した行です。

| ファイル: 関数（行） | 型 | 名前 | 選ばれる経路 | 担当 |
| --- | --- | --- | --- | --- |
| `src/llvm_escape.rs`: `is_std_array_fold`（20） | K1 K3 | `Array`、`fold`・`fold_back`・`foldr`・`foldr_back` | 配列のパイプラインのループ融合（PR52・PR55） | PR70・PR71 |
| `src/llvm_escape.rs`: `is_std_array_map`（37） | K1 K3 | `Array`、`map`・`mapi`・`mapir`・`mapr` | 同じ | PR70・PR71 |
| `src/llvm_escape.rs`: `is_std_array_filter`（54） | K1 K3 | `Array`、`filter`・`where` | 同じ | PR70・PR71 |
| `src/llvm/emitter_expr.rs`: `std_array_fold_target`（6674） | K3 | `fold`・`fold_back`・`foldr`・`foldr_back` | 同じ | PR70・PR71 |
| `src/llvm/emitter_expr.rs`: `std_array_map_target`（6696） | K3 | `map`・`mapi`・`mapir`・`mapr` | 同じ | PR70・PR71 |
| `src/llvm/emitter_expr.rs`: `extract_std_string_split`（10538） | K1 | `String`、`split` | `for` の対象の `String.split` を、配列を作らずに回す | - |
| `src/llvm_ce_inline.rs`: `std_sync_op`（50） | K2 K3 | `Maybe`・`Result`、`Bind`・`Bind2`・`BindReturn`・`Combine`・`Delay`・`Return`・`ReturnFrom`・`Run`・`Zero` | 標準のビルダーの CE を `match` へ直接下降する（PM29 D1） | PR70 |
| `src/llvm_ce_inline.rs`: `module_uses_std_sync_ce`（90） | K2 K4 | `Maybe`・`Result` | 同じ | PR70 |
| `src/llvm_ce_inline.rs`: `inline_std_sync_ces`（104） | K2 | `Maybe`・`Result` | 同じ | PR70 |
| `src/llvm/emitter_expr.rs`: `try_emit_std_len`（5333） | K2 | `Array`・`String`・`Utf8String`、`len` | std の `len` の呼び出しを、長さの読み出しにする | - |
| `src/llvm/emitter_expr.rs`: `is_std_string_len_of`（9988） | K1 | `String`、`len` | 連結した文字列の使い道が `String.len` と比較だけのとき、連結を作らない | - |
| `src/call_specialization.rs`: `is_domain_run_wrapper`（515） | K1 | `Domain`、`run` | std の `Domain.run` を、組み込みの直接の呼び出しにする | - |
| `src/llvm_frame.rs`: `promoted_array`（590） | K1 K3 | `Array`、`create`・`init`・`replicate`・`zero_create` | 長さが定数の配列を作る std の関数の結果を、スタックに置く | - |
| `src/ranges.rs`: `is_collection_length_callee`（1392） | K2 K3 | `Array`・`String`・`Utf8String`、`len` | std の `len` の結果を、範囲の事実の長さとして扱う | - |
| `src/llvm.rs`: `cpu_kernel`（2021） | K1 K3 | `Array`、`max`・`max_index`・`min`・`min_index`・`sum`・`u` | `Array.sum` と `min_index`・`max_index` の本体を、CPU のカーネルに差し替える（F08） | PR71 |
| `src/llvm_io.rs`: `std_io_name`（53） | K1 K3 | `IO` | `IO.run (IO.puts 値)` の形を、1 回の書き込みにする（PM24） | - |
| `src/llvm_io.rs`: `find_result_get`（263） | K1 K3 | `Result`、`get` | 同じ | - |

- 担当は、[PW07](../PW07-wave7-general-mechanisms-for-functional-style-parity.md) の「特別扱いの一覧」の割り当てです。表の `-` は、`owners` が空の項目です。担当のチケットは、判定をなくしたコミットで項目を消します。判定を残すと決めたときは、理由を書いて `Kept` に変えます。名前の集合を変えたときは、同じコミットで項目を直します。
- `is_std_array_*` と `std_array_*_target` の 5 か所は、PR70 と PR71 の両方が関わります。PR70 は、経路を止めた版の IR と命令数を測って PR71 に渡します。PR71 は、融合を 1 つの法則に置き換えた後に、判定を消します。
- `cpu_kernel` は、PR71 が残します。PR71 は、融合の終端と両立させ、表に `min`・`max` を足します（PR71 の D6）。PR71 のコミットで、名前の集合を直し、`Kept` に変えます。
- 担当が `-` の 8 か所には、担当のチケットがありません。`extract_std_string_split` は、PW07 の D8 が Wave 7 に入れないと決めています。`std_io_name`・`find_result_get` は、`IO.run (IO.puts 値)` の形を識別します。ほかの 5 か所（std の `len`、`Domain.run`、配列を作る std の関数）は、このチケットの走査で見つけたものです。PW07 の締めくくりで、消すか `Kept` にするかを決めます。
- 調査が特別扱いに挙げたもののうち、次の 2 つは `Kept` に入れます。担当の PR70 が、残すと決めているためです。高階の組み込みの一覧（`builtin_callback_params`・`inline_builtin_callback_params`）は、組み込みがコールバックを外へ持ち出さない事実の記述です（`RULE`）。標準の `IO { }` の直接のサンク（`src/computation.rs` の `lower`・`lower_in_module`）は、B12 で承認した構文の展開で、速い経路ではありません（`SYNTAX`。PR70 の D10）。

残す判定（`Kept`）は 113 か所です。

| 区分（か所） | 理由（テストの定数の文） | 型 | ファイル: 関数 |
| --- | --- | --- | --- |
| `PRIVATE`（2） | `a primitive or an opaque record that only its std module may use: the check rejects other callers` | K1 K5 K6 | `src/check/checker_expr.rs`: `record_storage`; `src/polymorph.rs`: `builtin` |
| `RULE`（13） | `an effect, purity, ownership, borrow or concurrency rule about a std function, type or builtin` | K1 K3 K5 K7 | `src/call_specialization.rs`: `builtin_callback_params`・`inline_builtin_callback_params`; `src/check.rs`: `scoped_serial_builtin_callback_params`; `src/domain_rules.rs`: `runs`; `src/effects.rs`: `open_type`・`validate_trusted`; `src/llvm_concurrency.rs`: `is_sync_higher_order_builtin`; `src/ownership/call_facts.rs`: `compute_serial_callbacks`; `src/ownership/checker_body.rs`: `eval_value`; `src/pure_rules.rs`: `io_function`・`opaque_input`・`scan`・`standard_io` |
| `TYPE`（42） | `the identity of a std type that the language, the FFI or the ABI defines` | K5 | `src/abi.rs`: `com_out_result`・`complex_float`・`extern_addr`・`objc_boundary_payload`・`std_maybe_payload`・`tensor_owned`・`tensor_view`・`zstring`・`zutf8string`; `src/bindgen_objc.rs`: `is_object`; `src/check.rs`: `com_iid_target`・`instance_case_error`・`is_mutex`・`is_noncopy_record`・`is_owned_function`・`is_shared_cell`・`is_unsend_record`・`is_unsync_record`・`objc_block_signature`・`objc_weak_target`・`resolve_type_with_kinds`・`sequence_element`; `src/check/checker_expr.rs`: `arena_cyclic_expression`・`is_std_arena`・`is_std_arena_handle`・`optional_index_concrete_pair`・`std_arena_handle_type`・`std_maybe_union`; `src/check/ffi_objc_com.rs`: `com_iid_misuse`・`objc_block_misuse`・`objc_weak_misuse`; `src/effects.rs`: `expr_disjoint_with_env`・`scan`・`scan_root`; `src/llvm.rs`: `io_entry`・`program_build_flags`・`uses_objc_blocks`・`validate_objc_target`; `src/llvm_concurrency.rs`: `canonical_callable_type`; `src/objc_encoding.rs`: `is_objc_block_record`; `src/polymorph.rs`: `validate_drop_instance`; `src/semantic_api.rs`: `collect` |
| `CASES`（20） | `builds or reads a Maybe or Result value that a builtin, an FFI boundary or a language construct defines` | K6 | `src/const_machine.rs`: `maybe_value`; `src/control.rs`: `active_pattern`; `src/llvm/emitter_builtins.rs`: `emit_character_conversion`・`emit_parse`・`integer_none_on`・`integer_some`; `src/llvm_abi.rs`: `nullable_from_c`・`nullable_to_c`・`wrapper`; `src/llvm_anchor.rs`: `anchor_result_cases`; `src/llvm_bulk.rs`: `return_none_unless_utf8`・`string_buffer_builtin`・`vector_builtin`; `src/llvm_com.rs`: `com_finish_out_result`; `src/llvm_domain.rs`: `emit_domain_run_body`; `src/llvm_imports.rs`: `data_symbol`; `src/llvm_io.rs`: `io_output_result_layout`; `src/llvm_objc.rs`: `result_case`; `src/llvm_strings.rs`: `slice_body`; `src/polymorph/classes.rs`: `collect` |
| `SYNTAX`（2） | `the expansion of the std IO block that B12 approved: it accepts let mut and loops in the block and is not a faster path` | K4 | `src/computation.rs`: `lower`・`lower_in_module` |
| `SEMANTICS`（5） | `numeric semantics, the compact string representation, an element check or compile-time evaluation of a std function` | K1 K2 K3 | `src/const_rules.rs`: `const_std_op`; `src/llvm_exception.rs`: `fixed_scalar_oei_call`・`rational_scalar_oei_call`; `src/llvm_strings.rs`: `compact_replacement`; `src/polymorph/specializer.rs`: `request` |
| `CONFIG`（7） | `chooses a backend, an allocator, a runner or synthesized instances from the std modules that a program uses` | K1 K4 K5 | `src/driver.rs`: `build_complete_keyed`; `src/gpu.rs`: `validate_calls`; `src/gpu_devices.rs`: `constructed_backends`・`instances`・`std_gpu_function`; `src/polymorph/classes.rs`: `instances`; `src/test_runner.rs`: `build_runner` |
| `DIAGNOSTIC`（6） | `a diagnostic or a hint that names a std module, function or type` | K2 K4 K5 | `src/check/checker_expr.rs`: `data_channel_spellings`・`renamed_io_function`; `src/polymorph.rs`: `monoid_inexact_product`; `src/polymorph/classes.rs`: `assign_op_rhs_hint`・`operator_literal_hint`; `src/warnings.rs`: `of_std_function` |
| `REPORT`（16） | `reads the declared name of a function for a report, a diagnostic or debug information; no code depends on it` | K2 K3 | `src/capabilities.rs`: `declared`; `src/contracts.rs`: `purity`・`writes`; `src/effects.rs`: `attribute_span`・`declared_name`; `src/kg/facts.rs`: `chain_names`・`collect`; `src/kg_capture.rs`: `std_function_id`; `src/llvm.rs`: `normalize`; `src/llvm_debug.rs`: `subprogram_name`; `src/ownership/checker_body.rs`: `callee_subject`; `src/parallel_report.rs`: `inspect`・`suggestion`; `src/prove.rs`: `shown`; `src/pure_rules.rs`: `shown`; `src/regions.rs`: `written_name` |

- FFI の null を許す ABI（`src/llvm_abi.rs` の `nullable_to_c`・`nullable_from_c`、`src/llvm_imports.rs` の `data_symbol`。`.expect("std::Maybe has Some")` の箇所）は `CASES` に入ります。std の非公開の基本操作の門（`src/polymorph.rs` の `builtin` にある 22 個のモジュール名の比較）は `PRIVATE` に入ります。
- 箇所ごとの型と名前は、走査の出力（下の失敗の文）で確かめます。Wave 6 の変更で、箇所は増減します（例: [PR66](PR66-io-direct-run-workers-and-tail-loops.md) が足す `src/llvm_io_direct.rs`）。増えた箇所は、同じ基準で分類します。名前で速い経路を選ぶものは `Performance` にし、担当が決まらないものは `owners` を空にして完了報告に挙げます。

#### 失敗の文

- 台帳にない箇所: `{file}: fn {function} decides by a std name ({kinds}: {names}; string literals of the body: {body}). Add an entry to LEDGER in tests/std_name_ledger.rs: Performance with the ticket that will remove the check, or Kept with the reason why the name must be read. Prefer a general mechanism to a new name check (AGENTS.md, "Development policy").`
- 走査にない項目: `{file}: fn {function} is in LEDGER, but the scan finds no std name check there: remove the entry`
- 型か名前が違う項目: `{file}: fn {function}: LEDGER has {kinds} {names}, the scan finds {kinds} {names}: update the entry and its reason`

## 設計

- **`MODE 0` との差で求める理由**: 起票の元になった調査と同じ方法にして、起票時の値と比べられるようにします。確保をする変種は、反復数で 1 反復あたりの値が変わります（`pipeline-sum` の比は、10 反復で 1.61、20 反復で 1.54〜1.57）。最初の確保の費用が、反復数で薄まるためと見ています（原因は確かめていません）。このため、グループの中の全変種を同じ `N` と `REPS` で測り、記録の `size` に `visits` を書きます。
- **`MODE 0` のばらつき**: `MODE 0` の実行命令数は、同じ引数でも実行のたびに変わります（1,000,000 要素で 23.1 M〜24.5 M）。`S` に中央値を使い、差が `W` 以下の値には比を書きません。
- **標本を整数にする理由**: `validateRecord` は、単位が `ms` でない指標の標本を整数に限ります（`benchmarks/metrics.mjs:198`）。要素 1 個あたりの値は、記録には書かず、`size` で割って求めます。
- **解放の数を記録の指標にしない理由**: `alloc_calls` は確保の呼び出しの数で、解放したブロックの数とは違います（`Vec` の伸長は、確保の呼び出しが 18 回でも、解放は 1 回です）。指標を足さずに、集計の JSON に書きます。`benchmarks/run-callbacks.mjs` が `latency-summary.json` を記録の横に書くのと同じ置き方です。
- **`budget` を生成する理由**: 約 4,400 行のソースをリポジトリに置かないためです。生成の関数は決定的で、同じ引数から同じソースを作ります。
- **走査を行単位のテキストにする理由**: 新しいクレートを足せないので、構文木は使えません。`cargo fmt --all -- --check` がソースの形をそろえているので、「関数の終わりは、見出しと同じ字下げの `}` だけの行」と決められます。
- **箇所を関数の単位にする理由**: 行番号は変更のたびに動きます。関数名は、名前を変えない限り動きません。
- **`Performance` だけ本体の名前を照合する理由**: 速い経路を選ぶ関数は小さく、本体の文字列リテラルが、照合する関数名の集合になっています（`is_std_array_fold` の `fold`・`foldr`・`fold_back`・`foldr_back`）。名前が 1 つ増えたことを検出できます。`Kept` の関数には大きいものがあり、本体のリテラルを照合すると、関係のない変更でテストが失敗します。

## 実装手順

### Phase 1: 書き方の対を測るランナー

1. 「仕様」のソースを `benchmarks/styles/` に置く。確認: `cargo build` の後、8 つのディレクトリのそれぞれで `target/debug/tsuzuri fmt --check benchmarks/styles/<名前>` が 0 で終わる。`target/debug/tsuzuri build benchmarks/styles/reduce -O3 --no-kg -o target/scratch/px08/reduce` の後、`target/scratch/px08/reduce 1 1000 2` と `target/scratch/px08/reduce 9 1000 2` が、どちらも `7377890841691812240` を出力する。
2. `benchmarks/styles/cases.mjs` に、`GROUPS`、大きさの表、`budgetSource` を書く。確認: `node -e 'import("./benchmarks/styles/cases.mjs").then((m) => console.log(m.GROUPS.length, m.budgetSource(3).split("\n").length))'` が、`26 57` を出力する（グループの数と、関数 3 個の `budget` のソースを改行で分けた数）。
3. `benchmarks/metrics.mjs` に 3 つの共有の関数を置き、`benchmarks/run-handoff.mjs` をそれを呼ぶ形に変える。確認: `node tests/benchmark_handoff.mjs target/debug/tsuzuri` と `node tests/benchmark_report.mjs` が通る。
4. `benchmarks/run-styles.mjs` を書く。確認: `node benchmarks/run-styles.mjs target/debug/tsuzuri --quick --only reduce,scan` が、2 つのグループの表を出して 0 で終わる。
5. `tests/benchmark_styles.mjs` を書く（「テスト計画」）。確認: `node tests/benchmark_styles.mjs target/debug/tsuzuri` が通る。
6. `.github/workflows/targets.yml` の「Benchmark correctness and metric records」の段（`575` 行から）で、`node tests/benchmark_list_memory.mjs target/release/tsuzuri`（`598` 行）の次の行に `node tests/benchmark_styles.mjs target/release/tsuzuri` を足す。確認: `node tests/platforms.mjs` が通る。PR には `ci:targets` のラベルを付ける。
7. `README.md` の「検証と性能測定」に 2 行を足す（「ドキュメント」）。
8. 同じ計測機で、`cargo build --release` の後に `node benchmarks/run-styles.mjs target/release/tsuzuri --metrics target/perf/PX08-before` を実行する。完了報告に、標準出力の表、計測条件（[docs/benchmarks.md](../../docs/benchmarks.md) の「記録の規約」1・2）、「現状と計測」の値との差を載せる。比が 10% を超えて違う変種には、その差を説明する Wave 6 のチケットを添える。説明できないものは、その旨を書く。

### Phase 2: 名前による判定の台帳のテスト

1. `tests/std_name_ledger.rs` に、走査の関数と、走査の単体テスト（「テスト計画」）を書く。`tests/suite_stdlib.rs` の `std_examples` と `std_tags` の間に、次の 2 行を足す。

   ```rust
   #[path = "std_name_ledger.rs"]
   mod std_name_ledger;
   ```

   確認: `cargo nextest run --locked --test suite_stdlib std_name_ledger::` で、走査の単体テストが通る。
2. `LEDGER` を空にして `every_std_name_check_is_in_the_ledger` を実行し、失敗の文が出す箇所の一覧を控える。「仕様」の 2 つの表と突き合わせ、表にない箇所（Wave 6 で増えたもの）と、表にあって一覧にない箇所（Wave 6 で消えたもの）を書き出す。
3. `LEDGER` を、「仕様」の表の分類で書く。表にない箇所は、関数を読んで分類する。確認: `cargo nextest run --locked --test suite_stdlib std_name_ledger::` が通る。`cargo nextest run --locked --test suite_tooling suite_completeness::` が通る。
4. 文書を更新する（「ドキュメント」）。完了報告に、箇所の数、`Performance` の項目の一覧と担当、手順 2 で書き出した差を載せる。

## テスト計画

- `tests/benchmark_styles.mjs`（新規。`tests/benchmark_list_memory.mjs:11-13` と同じく、コンパイラのパスを引数に取り、ないときは失敗する）:
  - `GROUPS` の検査: 基準の変種の名前が `imp` で始まる。変種の名前が `^[a-z0-9-]+$` に合う。1 つのグループの中で、変種の名前と `MODE` が重ならない。`measures` の要素が `PR67`〜`PR73` のどれかである。`budget` 以外のプログラムのディレクトリに `Main.tz` がある。
  - `budgetSource(3)` が `def k2 ::` と `| 4 -> k2 xs` を含み、`def k3 ::` を含まない。
  - `parseArguments` が、`--quick` の既定の標本数 1、未知の旗の拒否、`--metrics` と 9 未満の標本数の拒否を守る。
  - `classifyRun`: `{ status: 0 }` は完走、`{ status: 134, stderr: "trap: stack overflow\n" }` は理由 `trap: stack overflow`、`{ timedOut: true }` は理由 `timeout`。期待値は、この文に書いた値を手で書く。
  - `runStyles(parseArguments([compiler, "--quick", "--metrics", <一時ディレクトリ>]))` が終わり、全グループの全変種が `status: "ok"` で、`checksum` が基準と同じである。`readRecords` が `styles.jsonl` を読め、全記録の `suite` が `styles`、`mode` が `quick`、`metric` が `instructions` か `peak_rss` である。実行命令数を測れないホストでは、集計の `instructions` が `"unavailable"` で、`instructions` の記録がない。
- `tests/std_name_ledger.rs`（新規。`tests/suite_stdlib.rs` に登録する）:
  - `every_std_name_check_is_in_the_ledger`: 走査の箇所が、すべて `LEDGER` にある。
  - `the_ledger_has_no_stale_entry`: `LEDGER` の項目が、すべて走査にあり、型と名前が一致する。
  - `the_ledger_is_sorted_and_unique`: ファイル、関数名の順に並び、重複がない。
  - `every_entry_gives_its_reason`: `Kept` の理由と `Performance` の `path` が 20 文字より長い。`owners` の要素が `PR67`〜`PR73` のどれかである（空でもよい）。
  - `the_scan_reads_the_compiler_sources`: 読んだファイルが 200 より多く、箇所が 50 以上ある（読み取りが壊れたときに、空の一致で通らないようにする）。
  - `the_scan_recognises_each_pattern`: テストの中に書いた短い Rust のテキストに対して、K1〜K7 のそれぞれが 1 か所ずつ見つかる。`//` の後、`#[cfg(test)] mod` の中、`"$lambda"` だけの `matches!` は見つからない。入れ子の関数の後の行が、外側の関数の箇所になる。期待値は手で書く。
- 速さ、命令数、比の閾値は、どのテストの合否条件にもしない（`AGENTS.md` の方針）。

## ドキュメント

- `README.md` の「検証と性能測定」: テストの一覧の `node tests/benchmark_list_memory.mjs …` の行（`1274`）の次に `node tests/benchmark_styles.mjs target/release/tsuzuri` の行を、ランナーの一覧の `node benchmarks/run-list-memory.mjs …` の行（`1388`）の次に `node benchmarks/run-styles.mjs target/release/tsuzuri --metrics target/perf/<run_id>` の行を、それぞれ 1 行の説明つきで足す。「変更の種類別」の表（`1161` 行から）に、「コンパイラが std の名前で判定する箇所」の行（Rust テストは `tests/std_name_ledger.rs`）を足す。
- [docs/architecture/02-build-cache-and-platform.md](../../docs/architecture/02-build-cache-and-platform.md) の「引数の順序とコンパイラのフック」（`349` 行）に、台帳のテストの段落を足す。書く内容は、走査の 7 つの型、`Performance` と `Kept` の違い、新しい判定を足すときの手順です。Wave の締めくくりで `docs/architecture.md` を再合成する。
- `docs/benchmarks.md` は、このチケットでは変えない（D1）。計測の結果と使い方は、[PW07](../PW07-wave7-general-mechanisms-for-functional-style-parity.md) の締めくくりで、新しい節に書く。
- 利用者から見える振る舞いは変わらないので、`docs/language.md` と `Tsuzuri-Reference` の更新は要らない。

## 受け入れ条件

- [x] `benchmarks/styles/` の 8 つのプログラムが `fmt --check` と `-O3`・`-O0` のビルドを通り、全グループで基準と変種の出力が一致する。
- [x] `node benchmarks/run-styles.mjs target/release/tsuzuri --metrics target/perf/PX08-before` が、macOS の計測機で、全グループの要素 1 個あたりの命令数、比、最大 RSS、解放の数、`-O0` の結果を出し、`styles.jsonl` と `styles-summary.json` を書く。
- [x] 完走しない変種が、理由つきで集計に載る。起票時のコンパイラでは、`-O0` の `user-fold-rec`・`nontail`・`budget-last` の `last` と、`budget-deep` の `last`・`list-scaling` の 1,000,000 要素の `ref-pattern`（どちらも `-O3` と `-O0`）がこれに当たる。完了報告に、その時点の一覧を載せる。
- [x] 完了報告に、「現状と計測」の値との差と、その説明がある。
- [x] `node tests/benchmark_styles.mjs target/debug/tsuzuri`、`node tests/benchmark_handoff.mjs target/debug/tsuzuri`、`node tests/benchmark_report.mjs` が通る。
- [x] `cargo nextest run --locked --test suite_stdlib std_name_ledger::` が通り、`LEDGER` が走査の全箇所を持つ。`Performance` の項目に、担当（なければ空）と、選ばれる経路の説明がある。
- [x] `README.md` と `docs/architecture/02-build-cache-and-platform.md` が更新されている。
- [x] Phase 1 と Phase 2 が、別々のコミットになっている。

## 落とし穴

- 変種の名前に `_` を使うと、`validateRecord` が拒否します（`variant` は `^[a-z0-9-]+$`、`benchmarks/metrics.mjs:189`）。ソースの関数名（`fp_pipeline_sum`）ではなく、表の名前（`pipeline-sum`）を使います。
- `--quick` の大きさでは、カーネルの費用が `MODE 0` のばらつきより小さく、差が負になります。標本は 0 で切り、比を書きません。`--quick` の値は性能の根拠になりません。
- グループの中で `REPS` を変えると、確保をする変種の比が変わります。RSS も、同じ `REPS` の値だけを比べます（[GA28](../../_features/_completed/GA28-macos-realloc-doubling-retains-freed-large-blocks.md)）。
- `budget` の `-O3` のビルドは、起票時の計測機で 13〜21 秒かかりました。`--quick` は関数を 40 個にします。40 個では予算を使い切らないので、`last` も特殊化されます。
- `free_probe` を読み込ませた実行は、実行命令数の計測に使いません。`--allocator system` のビルドも同じです。既定のビルドは `small` アロケータを使い（`src/driver.rs:4177-4193`、`uses_alloc_counter` の前後）、512 バイト以下の確保は libc に届きません。
- `TSUZURI_CLANG` と `DYLD_INSERT_LIBRARIES` の注意は、[PX07](PX07-owned-handoff-and-drop-measurement.md) の「落とし穴」と同じです。
- Phase 2 の走査は、`str::lines` で行に分けます。`\n` で分けると、CRLF のチェックアウトで「`}` だけの行」の判定が外れます。
- 走査は行ごとに文字列の状態をやり直すので、複数行の文字列、生文字列、`'"'` の文字リテラルのある行を正しく読めません。その行に判定の型が重なったときは、見つかった箇所を台帳に `Kept` で書きます。
- 走査が見つけない形があります。補助関数を通した比較、`starts_with` による比較、`builder == "IO"`（`src/computation.rs:2539`）のような変数との比較、`ident("IO.thunk", span)`（`src/computation.rs:674`、`io_direct_thunk`）のような、名前を指定した呼び出しの生成です。台帳は、7 つの型で見つかる箇所の一覧であり、名前による判定の全部ではありません。
- `Builtin::` を列挙する関数は多数あります（効果、純粋性、定数評価の表）。K7 が見るのは、コールバックの扱いを一覧で決める関数だけです。

## 対象外

- `benchmarks/results.md`・`benchmarks/results.html` への掲載と、ほかの言語の実装（D1）。
- `docs/benchmarks.md` への結果の掲載（Wave の締めくくりで行う）。
- `--lto full` の構成、`--cpu native`、WebAssembly、Windows での計測。
- 名前による判定そのものをなくすこと（[PR70](../PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md)・[PR71](../PR71-single-law-stream-fusion-and-state-machine-seq.md)・[PR72](../PR72-facts-across-lambda-and-internal-function-boundaries.md)）。
- [GA27](../../_features/_completed/GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md)・[GA28](../../_features/_completed/GA28-macos-realloc-doubling-retains-freed-large-blocks.md)・[GA29](../../_features/_completed/GA29-let-bound-lambda-as-callback-fails-with-e1003.md) の修正。直った後に変種を足すことも、このチケットでは行わない。
- 構文の形による判定（`>>` の展開、`for` の対象の形、末尾位置）の台帳。Phase 2 が扱うのは、std の名前による判定だけである。

## 決定事項

- **D1**（委任で決定）: この計測は Tsuzuri の書き方同士の比較で、9 言語比較の表（`benchmarks/results.md`・`benchmarks/results.html`）には載せない。結果は、Wave の締めくくりで `docs/benchmarks.md` の新しい節に書く。`.claude/rules/benchmarks.md` の同期の規則は `benchmarks/algorithm` の下のスイートが対象で、この計測には当たらない。公開する値に計測条件を添える規則（`docs/benchmarks.md` の「記録の規約」1・2）は、この計測にも当たる。
- **D2**（委任で決定）: 実行命令数は、`MODE 0` の実行（標本の中央値）との差で求め、`N` と `REPS` を固定する。PX07 の「反復数を変えた 2 回の差」は使わない。起票の元になった調査と同じ方法にして、起票時の値と比べられるようにするためである。
- **D3**（委任で決定）: 記録に書く指標は `instructions` と `peak_rss` だけにし、`METRICS` に指標を足さない。標本は整数の差、`size` は `visits` にする。比、要素 1 個あたりの値、解放の数、完走しない理由、長さに対する増え方は、集計の JSON（`styles-summary.json`）に書く。
- **D4**（委任で決定）: 確保の量は、PX07 の `free_probe.c` を変えずに使い、`--allocator system` のビルドで「1 反復あたりの、null でない `free` の回数」として数える。読み込ませられないホストでは数えず、集計に `"unavailable"` と書く。
- **D5**（委任で決定）: 「完走しない」は結果として集計に書き、ランナーは 0 で終わる。基準が完走しないときと、完走した変種の出力が基準と違うときは、ランナーが失敗する。
- **D6**（委任で決定）: 計測のソースは「仕様」の全文に固定する。調査のソースからの変更は、「現状と計測」の「調査のソースから変えた点」に挙げたものだけである。`budget` は生成し、関数の数は通常 1,100、`--quick` は 40 にする。
- **D7**（委任で決定）: Linux と Windows の扱いは PX07 D3 に従う。実行命令数を測れないホストでも、ビルド、結果の一致の検査、最大 RSS の記録（macOS と Linux）は行う。異なる OS の値は並べて比べない（「記録の規約」8）。
- **D8**（委任で決定）: Phase 2 の走査は、「仕様」の K1〜K7 の型による、行単位のテキストの走査にする。正規表現のクレートと構文解析は使わない。箇所はファイルと関数名で識別する。型を足す、または変えるときは、台帳の全項目を走査の結果で確かめ直す。
- **D9**（委任で決定）: 台帳の区分は、速い経路を選ぶ判定（`Performance`。担当のチケットを書く。決まっていなければ空にする）と、残す判定（`Kept`。理由を書く）の 2 つにする。[PW07](../PW07-wave7-general-mechanisms-for-functional-style-parity.md) の締めくくりでは、`Performance` の全項目が、消えているか、理由つきの `Kept` になっていることを確かめる。
- **D10**（委任で決定）: Phase 2 のテストは `tests/std_name_ledger.rs` に書き、`tests/std_argument_order.rs` と同じ `suite_stdlib` に登録する。Phase 1 のテストは `targets.yml` の「Benchmark correctness and metric records」の段で実行する。どちらのテストにも、速さの閾値を入れない。
- **D11**（委任で決定）: Phase 1 と Phase 2 は 1 つのチケットで扱い、別々のコミットにする。Phase 2 は PX07 にも Phase 1 にも依存しないので、先に入れてよい。

## 完了記録（2026-12-20、HEAD `cdc08e95` 基点）

- Phase 1 コミット: `ddc40ce1`（`benchmarks/styles/` 全 8 プログラム・`cases.mjs`、`benchmarks/metrics.mjs` への共有ヘルパー移動、`benchmarks/run-handoff.mjs` の再利用、`benchmarks/run-styles.mjs`、`tests/benchmark_styles.mjs`、`.github/workflows/targets.yml`、`README.md`）。
  - `benchmarks/styles/` の 8 ディレクトリで `tsuzuri fmt --check` が成功（`target/perf/PW07-compiler/tsuzuri`）。
  - `node -e 'import("./benchmarks/styles/cases.mjs")...'` が `26 57` を出力。
  - `reduce 1 1000 2` と `reduce 9 1000 2` がともに `7377890841691812240` を出力。
  - `node tests/benchmark_report.mjs`、`node tests/platforms.mjs`、`node tests/benchmark_handoff.mjs target/debug/tsuzuri`、`node benchmarks/run-styles.mjs target/debug/tsuzuri --quick --only reduce,scan`、`node tests/benchmark_styles.mjs target/debug/tsuzuri` が成功。
  - `target/perf/PW07-compiler/tsuzuri` でも `--quick --no-frees` で全 27 グループ・サイズ組の `-O3` と `-O0` 出力が一致（不一致 0）。
- Phase 2 コミット: `tests/std_name_ledger.rs`、`tests/suite_stdlib.rs`、`README.md`、`docs/architecture/02-build-cache-and-platform.md`、本チケットの移動。
  - 起票時（`83f62df9`、130 か所: `Performance` 17・`Kept` 113）に対し、HEAD（`cdc08e95`）での走査は **132 か所（`Performance` 18・`Kept` 114）**。削除された項目と、既存 17 件の `Performance` の型・名前の変更は 0。
  - Wave 6 で追加された 2 か所:
    - `src/llvm_io_direct.rs`: `io_operation`（`K1 K3`、`["IO"]`）→ `Performance`（`owners: &[]`。PR66 の `IO.run (f ...)` 直接呼び出し最適化）。
    - `src/ownership.rs`: `instance_call_site`（`K3`、`&[]`）→ `Kept(REPORT)`（GA27 の所有権エラー位置の報告用）。
  - `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins --test suite_stdlib -- -D warnings`、`std_name_ledger::`（6 passed; 0 failed）、`suite_completeness::`（1 passed; 0 failed）が成功。
- フルサイズ計測（受け入れ条件 2〜4、`target/perf/PW07-before/`）:
  - 計測条件: 2026-12-20（`2026-12-20T06:47:12.784Z`）、Apple M3（8 cores）、macOS 27.2.1（arm64）。ツールチェーン: `TSUZURI_CLANG` = Homebrew clang 23.1.7（`/opt/homebrew/Cellar/llvm/23.1.7_1/bin/clang-23`）、`rustc 1.100.1`、Node `v24.24.0`。コンパイラ: `PW07-compiler/tsuzuri`（HEAD `cdc08e95` ビルド、`tsuzuri 2026.12.14+stable.1`、SHA-256 `35bae32513ec95684527481c104f2a116e6e1850c58fd0a9f709ef74671eeab7`）。実行時のランナー HEAD は Phase 2 修正前コミット `2409246b`（`dirty: false`）。標本数 9、負荷平均 `19.01 17.93 14.25 → 9.01 14.92 13.50`。
  - 出力: `styles.jsonl`（416 レコード: `instructions` 208・`peak_rss` 208）、`styles-summary.json`（`instructions: "measured"`・`frees: "measured"`・58 グループ要素）。
  - S1 検査（`reduce` の `imp-for` 9 標本）:
    - `-O3`: min `139,961,936` / median `140,032,901` / max `140,500,380`、幅 `538,444`（中央値の **0.385%** ≤ 5%、通過）。
    - `-O0`: min `64,862,356` / median `64,997,448` / max `65,020,840`、幅 `158,484`（中央値の **0.244%** ≤ 5%、通過）。
  - 完走しない変種（全 6 件、すべて `status: "trap: stack overflow"`・`signal: "SIGABRT"`）:
    - `list-scaling`（`-O3`、`N=1,000,000`）: `ref-pattern`
    - `reduce`（`-O0`、`N=1,000,000`、`REPS=5`）: `user-fold-rec`
    - `sum-recursion`（`-O0`、`N=1,000,000`、`REPS=5`）: `nontail`
    - `list-scaling`（`-O0`、`N=1,000,000`）: `ref-pattern`
    - `budget-last`（`-O0`、`N=100,000`、`REPS=100`）: `last`
    - `budget-deep`（`-O0`、`N=1,000,000`、`REPS=1`）: `last`
  - 起票時（「現状と計測」、`83f62df9`・Apple M1 Max・Apple clang 21.0.0）との差（比が 10% を超えて変化したもの、状態変化、解放数の変化）:
    - `budget-last` `last` `-O3`: `6.87 → 0.87`（−87.3%）、`budget-deep` `last` `-O3`: `完走しない → 0.88`（7.01 vs 8.00 命令/要素）。起票時と異なり `-O3` で完走する（`-O0` は依然 `trap: stack overflow`）。同一計測機での `83f62df9` 再計測は未実施のため、Wave 6 の変更（PR63〜PR66）と Homebrew clang 23.1.7 / Apple M3 の寄与は分離できていない。
    - `state-builder` `state-ce`: `-O3` 比 `14.41 → 18.86`（+30.9%。基準 `imp-state` が `7.03 → 5.25` に下がった一方、`state-ce` は `99.03` 命令/要素）、`-O0` 比 `35.21 → 25.91`（−26.4%）、解放/反復 `1,000,000 → 0`。原因（Wave 6 の PR63〜PR66 か clang 23.1.7 か）は未切り分け。
    - `option-chain` の `maybe-bind`（`2.04 → 1.45`、−28.7%）・`user-bind`（`2.06 → 1.45`、−29.4%）・`user-map-bind`（`2.04 → 1.45`、−28.8%）の `-O3` 比が改善（すべて `11.81` 命令/要素）。同一計測機での再比較がないため、Wave 6 と clang 23.1.7 の寄与は未分離。
    - `scan` `scan`: `-O3` 比 `2.78 → 2.28`（−18.0%）、`-O0` 比 `2.66 → 2.29`（−14.1%）、解放/反復 `1 → 4`。`reduce`（`pipeline-sum`・`let-callbacks`・`compose`）は解放/反復 `2 → 4`、`filter-build` の `filter-map` は `2 → 4`・`choose` は `1 → 3`、`list-reduce` の `pipeline` は `3 → 5`。`free` 増加の原因は未調査。
    - `-O0` 比のみ >10% 低下（`-O3` 比はほぼ同等）: `reduce` `pipeline-sum`（`7.77 → 6.86`、−11.7%）、`seq` `seq-map-filter`（`98.74 → 79.10`、−19.9%）、`list-map` `mapi-fold`（`32.54 → 19.91`、−38.8%）。同一計測機での再計測がないため、Wave 6 と環境差の寄与は未分離。
    - `list-scaling`: `pattern` の倍増ごとの増分は `-O3` で `3.75`・`3.81`（`-O0` で `3.72`・`3.80`、引き続き長さの 2 乗）。`ref-pattern`（`1.94`・`2.09`）、`tail`（`-O0` `1.98`・`1.99`）、`fold`（`-O0` `1.84`・`1.99`）は線形。`-O3` の `N=8,000〜1,000,000` は基準 `imp-for` の命令数が `setup_spread` 以下（`1.49`・`0.30`・`0.90`・`1.17` 命令/要素）のため `below_noise` 扱い。
