# PB27: 依存パッケージの要約（PB20）の適用範囲の拡張（知識グラフを構築する `check`・常駐プロセス・言語サーバー・名前の衝突・エラーのある実行）

| 項目 | 内容 |
| --- | --- |
| ID | PB27 |
| 分類 | ビルド速度（依存パッケージを持つ project の `check` のうち、PB20 の縮小解析が対象にしなかった経路） |
| 優先度 | P2 |
| 規模 | L（Phase 1 は知識グラフの依存パッケージ部分の再利用、Phase 2 は常駐プロセスと言語サーバー、Phase 3 は名前の衝突時の細分化、Phase 4 はエラーのある実行。互いに独立） |
| 依存 | [PB20](_completed/PB20-dependency-package-analysis-and-object-cache.md), [G27](../_features/_completed/G27-build-time-kb.md), [PB11](_completed/PB11-resident-incremental-frontend.md) |
| 後続 | – |
| 関連 | [PB08](_completed/PB08-lsp-refresh-cost.md), [PB06](_completed/PB06-build-server.md) |
| 状態 | todo |
| 起票 | 2026-12-03（PB20 の実装中に範囲を確認した。PB20 は診断だけを出す単発の `check` の縮小解析を実装した） |
| 承認 | Phase 1・3・4 は不要（出力を変えない内部最適化）。Phase 2 の D1（言語サーバーが依存パッケージの参照されない関数の検査を省く）は、2026-12-04 に利用者が承認した（PB20 の完了報告で、PB27 を次の選定の対象にする案とあわせて選んだ）。依存パッケージのファイルを開いたときの診断・補完の扱いは未決で、Phase 2 の着手時に、開いたファイルの診断と補完を変えない形を既定案として決め、このチケットに記録する |
| 改善する劣位 | PB20 の後も、次の経路は依存パッケージの全関数を毎回検査する。① マニフェストのある project の既定の `check`（知識グラフが既定で有効で、ソースの編集後は構築の計画が `Build` になり、`resident::is_check_only` が偽になる。構築は全宣言の捕捉を要する）。② `watch check`・`serve`・言語サーバー（常駐状態では PB20 の縮小解析を試さない）。③ 依存パッケージの本文が root パッケージの宣言名（`Main`・`Utils` などのモジュール名、型名、ケース名）と同じ単語を 1 つでも含む project（PB20 は何も除かない）。④ エラーのある実行（PB20 は縮小解析の結果を捨てて完全解析を実行するので、エラーを直している間の `check` は PB20 の前より縮小解析 1 回の分だけ遅い） |
| 主な影響ファイル | `src/package_summary.rs`, `src/lib.rs`, `src/kg/build.rs`, `src/check/kg_capture.rs`, `src/check_incremental.rs`, `src/lsp.rs`, `src/main.rs`, `tests/package_summary.rs`, `tests/kg.rs`, `benchmarks/run-packages.mjs`, `docs/architecture.md`, `docs/language.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/run-packages.mjs`（500 モジュールの依存パッケージのうち 3 モジュールを使う root）の `check`（知識グラフあり）の時間と最大 RSS、`watch check` の再実行、言語サーバーの `didChange` から診断までの時間 |

## 現状（PB20 の実装時に確認）

- 計測値は [PB20 の「実装と検証」](_completed/PB20-dependency-package-analysis-and-object-cache.md#実装と検証2026-12-03) にある。root の本体を編集した後の `check` は、`--no-kg` では縮小解析になるが、既定（知識グラフあり）では完全解析と知識グラフの構築の両方を実行する。
- `src/main.rs` は `check_only` を、知識グラフの計画が `Off` か `Fresh` のときだけ真にする。`Build` の実行は `analyze_inputs_core` に `capture`（`check::kg_capture::Capture`）を渡し、全モジュールの宣言と参照を捕捉する。
- 常駐状態（`resident::is_active`）は PB11 の増分検査の snapshot を持つ。snapshot の key は全ソースを前提にしており、関数を除いた `Program` を渡すと別の解析として扱う必要がある。
- PB20 は、縮小解析がエラーを報告した場合に結果を使わない。エラーの候補の提示がプログラム全体の名前（除いた関数を含む）から作られ、診断の件数の上限と順序も全体で決まるためである。
- PB20 の `RootNames::apart_from` は、依存パッケージの単語表と root の宣言名が 1 つでも重なると計画を作らない。重なった名前を書く関数と、その関数を名前で参照できる関数（逆向きの閉包）だけを残す細分化は実装していない。関数以外の宣言（instance の method の本体、定数）が重なった名前を書く場合は、名前を書かない関数からも dispatch で到達できるので、細分化の対象外にする必要がある。

## 仕様

| Phase | 内容 |
| --- | --- |
| Phase 1 | 知識グラフの依存パッケージ部分（宣言・参照・索引）を PB20 の key（依存パッケージのソース・edition・compiler）ごとに保存し、root の編集後の構築では root パッケージの捕捉だけをやり直す。知識グラフを構築する `check` でも縮小解析を使えるようにする |
| Phase 2 | `watch check`・`serve`・言語サーバーで、依存パッケージの参照されない関数の検査を省く。PB11 の snapshot の key に計画（除いた関数の集合）を含める |
| Phase 3 | root の宣言名と重なる単語を書く依存パッケージの関数と、その関数を参照できる関数だけを残し、ほかの関数は除く |
| Phase 4 | 縮小解析のエラーが root パッケージのソースだけにあり、どのエラーもプログラム全体の名前から作る候補の提示（`did you mean` など）を持たない場合に、完全解析を省いて縮小解析の診断を出す。候補の提示を持つエラーが 1 件でもあれば、今のとおり完全解析を実行する |

## 進め方

1. Phase ごとに、上の「計測対象」を変更前に `target/perf/PB27-before/` へ記録する。
2. Phase 1: 知識グラフのファイル（G27）が依存パッケージの部分を root の部分と分けて書けるかを確かめる。書けない形式なら、形式を変える決定（D-60 の改訂）を起票してから実装する。
3. Phase 2: 言語サーバーが依存パッケージのファイルを開いた場合は完全解析に戻す（除いた関数に診断・hover・定義への移動が届かなくなるため）。
4. Phase 3: `tests/package_summary.rs` の「a_dependency_that_spells_a_name_of_the_root_is_analyzed_whole」を、細分化後の期待値に更新する。
5. Phase 4: 候補の提示を作る箇所（`src/hints.rs` と検査器の `did you mean`）を列挙し、提示の有無を診断から判定できるようにしてから実装する。

## 受け入れ条件

- [ ] Phase 1: `benchmarks/run-packages.mjs` の `check`（知識グラフあり）が、PB20 の後の `check-no-kg` の 1.5 倍以内になる。
- [ ] 各 Phase で、診断・警告・終了コード・知識グラフのファイルが、縮小解析の有無で byte 単位で一致する（`tests/package_summary.rs` と `tests/kg.rs`）。
- [ ] PB20 の停止条件 S1〜S3 を保つ。

## 対象外

- build・run・test の依存パッケージの本体検査の省略（[PB28](PB28-dependency-body-skipping-in-builds.md)）。
