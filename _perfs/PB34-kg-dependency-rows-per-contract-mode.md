# PB34: 知識グラフの依存パッケージの行の記録を契約のモードごとに使えるようにし、`check`・`run` と `build` の交互の実行でも縮小解析を使う

| 項目 | 内容 |
| --- | --- |
| ID | PB34 |
| 分類 | ビルド速度（フロントエンド: 知識グラフを書く既定の `check`・`build`・`run` の縮小解析の適用範囲） |
| 優先度 | P2（マニフェストのあるプロジェクトの既定の編集ループで、`check`・`run` と `build` を交互に実行すると、PB27・PB28・PB29 の縮小解析が切り替えのたびに外れる） |
| 規模 | M |
| 依存 | [PB27](_completed/PB27-dependency-summary-for-kg-and-resident.md), [PB28](_completed/PB28-dependency-body-skipping-in-builds.md), [PB29](_completed/PB29-dependency-summary-for-language-server-and-generic-graph-rows.md) |
| 後続 | – |
| 関連 | [PB20](_completed/PB20-dependency-package-analysis-and-object-cache.md), [A21](../_features/_completed/A21-contracts-requires-ensures.md), [G27](../_features/_completed/G27-build-time-kb.md) |
| 状態 | todo |
| 起票 | 2026-12-07（Tsuzuri-Reference #21 の記述を確かめるためにコンパイラを実行し、知識グラフを書く `check` と `build` を交互に実行すると毎回完全解析になることを見つけて起票） |
| 承認 | 不要（出力は変えず、frontend cache の記録の持ち方だけを変える） |
| 改善する劣位 | `g-<project key>.tzg` は 1 つの契約のモードの記録しか持たない。既定のモードが違う `build`（`--contracts off`）と `check`・`run`（`--contracts check`）を交互に実行すると、知識グラフを書く実行は記録を使えず、切り替えのたびに完全解析をして記録を書き直す |
| 主な影響ファイル | `src/kg/dependency.rs`, `src/lib.rs`, `src/frontend_cache.rs`, `tests/package_summary.rs`, `tests/frontend_cache.mjs`, `docs/architecture.md`, `docs/language.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/run-packages.mjs`（500 モジュールの依存パッケージ `sdk` と、そのうち 3 モジュールを使う `app`）で、root の本体を編集しながら `check` と `build -O0` を交互に実行したときの各回の wall・CPU 時間・最大 RSS |

## 目的

知識グラフを書く既定の実行で、`check`・`run`（`--contracts check`）と `build`（`--contracts off`）を交互に使う編集ループでも、PB27・PB28・PB29 の縮小解析を毎回使えるようにする。

## 現状と計測

- `src/kg/dependency.rs` の `DependencyGraph::decode` は、記録の契約のモード（`contract_mode_byte`）が今の実行のモードと違う記録を受け付けない。`src/lib.rs` の `plan_reduced` は、知識グラフを書く実行で記録を読めないと `Reduced::Failed` を返し、完全解析に戻る。完全解析は `capture.record`（`kg::dependency::Ticket { contracts, .. }`）で、今のモードの記録を同じ `g-<project key>.tzg` に書き直す。
- frontend cache の project key は解析の種類（`program` は `check`・`build`・`run`、`tests` は `test`、`docs` は `doc`）で分かれるが、契約のモードでは分かれない（`src/frontend_cache.rs` の `ProjectKey::new`、`graph_path`）。`build` の既定は `--contracts off`、`check`・`run` の既定は `check` である。
- 依存パッケージの要約（`s-<project key>.tzs`）はモードを持たない。知識グラフを書かない実行（`--no-kg`）は、交互でも縮小解析になる。
- 再現（2026-12-07、`main` の `4c144bff` の dev ビルド、macOS arm64）: パス依存パッケージ（総称の record・union を含む 2 モジュール）を持つプロジェクトで、各回の前に root の関数本体を編集してコマンドを実行した。解析の種類は `TSUZURI_TIME_PASSES=1` の段の名前で判定した（`summary-plan` があり `parse` がなければ縮小解析。`tests/package_summary.rs` の `Ran` と同じ分類）。

| 順 | コマンド | 解析 |
| --- | --- | --- |
| 1 | `check`（知識グラフあり、初回） | 完全（要約と記録を作る） |
| 2 | `check` | 縮小 |
| 3 | `build -O0` | 縮小を試して完全（記録のモードが `check`） |
| 4 | `check` | 縮小を試して完全（記録のモードが `off`） |
| 5 | `build -O0` | 縮小を試して完全 |
| 6 | `check --no-kg` | 縮小 |
| 7 | `build -O0 --no-kg` | 縮小 |
| 8 | `check --no-kg` | 縮小 |
| 9 | `build -O0 --contracts check`（知識グラフあり） | 縮小を試して完全（5 の記録が `off`） |
| 10 | `check` | 縮小 |

- 失う時間の目安: PB27 の計測（Apple M1 Max、`run-packages.mjs`、root の本体を編集した後）で、知識グラフありの `check` は完全解析 2,835 ms、縮小解析 1,488 ms だった。PB28 の計測（Windows 11、AMD Ryzen AI 7 PRO 350、同じワークロード）では、知識グラフありの `build-o0` の解析フロントエンドは 1,570 → 246 ms、`emit` は 600 → 15 ms だった。交互の実行では、各回がこれらの完全解析の側になる（`docs/benchmarks.md` の PB27・PB28 の節）。

## 目標と指標

- 交互の実行（`check` → `build -O0` → `check` → …、各回の前に root の本体を編集）で、各モードの最初の 1 回を除く各回が縮小解析になる。
- `run-packages.mjs` の 500 モジュールで、交互の実行の各回の wall が、同じコマンドを続けて実行したときの縮小解析の wall の 1.1 倍以内になる。
- 記録の合計の大きさは、使うモードの数（縮小解析が使うのは `off` と `check` の 2 つ）倍までにとどめ、frontend cache の上限（1 GiB、未使用 30 日）の削除の対象に含める。

## 変えてはいけない意味

- 診断・警告・その順序・終了コード・知識グラフのファイル・生成 IR・実行結果は、記録の有無とモードの組み合わせによらず、完全解析と byte 単位で一致する（PB20 の停止条件 S1）。
- 依存パッケージの行が契約のモードで変わる場合（依存パッケージの関数が `@requires`・`@ensures` を持つ場合など）に、別のモードの記録を使わない。

## 仕様（案）

- 案 A: 記録を契約のモードごとに持つ（`g-<project key>-<mode>.tzg`、または 1 つのファイルにモードごとの節）。`plan_reduced` と記録の `Ticket` は、今のモードの記録だけを読み書きする。単純で、記録はモードの数だけ増える。
- 案 B: 依存パッケージの行が契約のモードに依存しない場合（依存パッケージのどの関数も契約を持たない場合など）は記録のモードの照合を省き、1 つの記録を両方のモードで使う。記録は増えないが、行を作るすべての経路（効果・トラップの箇所・確保・所有権の行、`S_dep` の具体化、型の layout）で、モードに依存しないことを示す必要がある。
- 案を決める前に、契約を持たない依存パッケージで `off` と `check` の記録の行が一致するかを確かめる。一致しない行があれば、その原因をこのチケットに書いてから選ぶ。

## 設計

1. 案 A: `FrontendCache::graph_path` にモードを渡し、`plan_reduced` と記録の作成（`src/lib.rs` の `capture.record`）は今のモードのパスを使う。使わなくなったモードの記録も frontend cache の削除（`evict`）の対象にする。
2. 案 B: 依存パッケージの行が契約のモードに依存しないと示せた記録にだけ印を立て、`DependencyGraph::decode` は印がある記録に限ってモードの照合を省く。印のない記録は今と同じく、記録したときと同じモードの実行だけが使う。印を立てる条件は、依存パッケージの関数と instance のメソッドが契約を持たないことに加え、上で確かめた結果による。
3. 記録の形を変える場合は `GRAPH_FORMAT` を上げる。

## 計測手順

1. 変更前に `run-packages.mjs` を拡張した交互の場面（`check` と `build -O0`、各回の前に root の本体を編集）を `target/perf/PB34-before/` に記録する。
2. 変更後に同じ場面を `target/perf/PB34-after/` に記録し、`node benchmarks/metrics.mjs report target/perf/PB34-after --baseline target/perf/PB34-before` の表を完了報告と `docs/benchmarks.md` に載せる。
3. 生成 IR は変わらないことを、`tests/frontend_cache.mjs` の PB28 の 1 byte 一致の検査で確かめる。

## テスト計画

- `tests/package_summary.rs` に、知識グラフを書く `check`・`run`・`build` を、root の本体を編集しながら交互に実行する検査を足す。各モードの 2 回目以降が縮小解析（`Ran::Reduced`）で、知識グラフのファイルがキャッシュなしの実行と byte 単位で一致すること（`Scratch::graphs` と同じ比較）を確かめる。
- 契約を持つ依存パッケージで、`off` の記録を `check` の実行が使わないこと（または使っても完全解析と一致すること）を検査する。
- `tests/frontend_cache.mjs` の PB28 の検査（native の `-O0`・`-O3`・`-g`、`wasm32`）を、交互の実行でも通す。

## 受け入れ条件

- [ ] 知識グラフを書く `check`・`run` と `build` の交互の実行で、各モードの最初の 1 回を除く各回が縮小解析になる。
- [ ] 出力（診断・警告・知識グラフのファイル・生成 IR・実行結果）が完全解析と byte 単位で一致する。
- [ ] 計測を `docs/benchmarks.md` に記録し、`docs/architecture.md`・`docs/language.md` と Tsuzuri-Reference の `docs/compiler/cli.md` の「記録は 1 つのモードの分だけ」の記述を更新する。

## 対象外

- `test`（project key が別で、記録も別）と `doc`（常に完全解析）。
- `--contracts prove`・`--contracts test` の縮小解析（PB20 の対象外のまま）。
- 言語サーバー（要約をプロセス内に持ち、契約のモードは `check` だけ）。
