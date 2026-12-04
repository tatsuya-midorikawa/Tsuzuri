# PB27: 依存パッケージの要約（PB20）の適用範囲の拡張（知識グラフを構築する `check`・常駐プロセス・言語サーバー・名前の衝突・エラーのある実行）

| 項目 | 内容 |
| --- | --- |
| ID | PB27 |
| 分類 | ビルド速度（依存パッケージを持つ project の `check` のうち、PB20 の縮小解析が対象にしなかった経路） |
| 優先度 | P2 |
| 規模 | L（Phase 1 は知識グラフの依存パッケージ部分の再利用、Phase 2 は常駐プロセスと言語サーバー、Phase 3 は名前の衝突時の細分化、Phase 4 はエラーのある実行。互いに独立） |
| 依存 | [PB20](PB20-dependency-package-analysis-and-object-cache.md), [G27](../../_features/_completed/G27-build-time-kb.md), [PB11](PB11-resident-incremental-frontend.md) |
| 後続 | [PB29](../PB29-dependency-summary-for-language-server-and-generic-graph-rows.md) |
| 関連 | [PB08](PB08-lsp-refresh-cost.md), [PB06](PB06-build-server.md) |
| 状態 | done（Phase 1・3・4 と、Phase 2 のうち常駐プロセス（`watch check`・`serve`）。Phase 1 の受け入れ条件（`check-no-kg` の 1.5 倍以内）は未達で、残りの固定費を [PB29](../PB29-dependency-summary-for-language-server-and-generic-graph-rows.md) の Phase 1 に、Phase 2 の言語サーバーを PB29 の Phase 3 に分けた） |
| 起票 | 2026-12-03（PB20 の実装中に範囲を確認した。PB20 は診断だけを出す単発の `check` の縮小解析を実装した） |
| 承認 | Phase 1・3・4 は不要（出力を変えない内部最適化）。Phase 2 の D1（言語サーバーが依存パッケージの参照されない関数の検査を省く）は、2026-12-04 に利用者が承認した（PB20 の完了報告で、PB27 を次の選定の対象にする案とあわせて選んだ）。依存パッケージのファイルを開いたときの診断・補完の扱いは未決で、Phase 2 の着手時に、開いたファイルの診断と補完を変えない形を既定案として決め、このチケットに記録する |
| 改善する劣位 | PB20 の後も、次の経路は依存パッケージの全関数を毎回検査する。① マニフェストのある project の既定の `check`（知識グラフが既定で有効で、ソースの編集後は構築の計画が `Build` になり、`resident::is_check_only` が偽になる。構築は全宣言の捕捉を要する）。② `watch check`・`serve`・言語サーバー（常駐状態では PB20 の縮小解析を試さない）。③ 依存パッケージの本文が root パッケージの宣言名（`Main`・`Utils` などのモジュール名、型名、ケース名）と同じ単語を 1 つでも含む project（PB20 は何も除かない）。④ エラーのある実行（PB20 は縮小解析の結果を捨てて完全解析を実行するので、エラーを直している間の `check` は PB20 の前より縮小解析 1 回の分だけ遅い） |
| 主な影響ファイル | `src/package_summary.rs`, `src/lib.rs`, `src/kg/build.rs`, `src/check/kg_capture.rs`, `src/check_incremental.rs`, `src/lsp.rs`, `src/main.rs`, `tests/package_summary.rs`, `tests/kg.rs`, `benchmarks/run-packages.mjs`, `docs/architecture.md`, `docs/language.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/run-packages.mjs`（500 モジュールの依存パッケージのうち 3 モジュールを使う root）の `check`（知識グラフあり）の時間と最大 RSS、`watch check` の再実行、言語サーバーの `didChange` から診断までの時間 |

## 現状（PB20 の実装時に確認）

- 計測値は [PB20 の「実装と検証」](PB20-dependency-package-analysis-and-object-cache.md#実装と検証2026-12-03) にある。root の本体を編集した後の `check` は、`--no-kg` では縮小解析になるが、既定（知識グラフあり）では完全解析と知識グラフの構築の両方を実行する。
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

- build・run・test の依存パッケージの本体検査の省略（[PB28](../PB28-dependency-body-skipping-in-builds.md)）。

## 着手時の再検討（2026-12-04）

HEAD `7e8cc58e` のコードと照合し、仕様を次のとおり改めてから実装しました。

1. **知識グラフの形式（Phase 1）**: G27 のファイル（`nodes.jsonl`・`edges.jsonl`・`tests.jsonl` は全モジュールの行を 1 つのファイルに整列して持ち、brief カードと図は全体から作る）は、依存パッケージの部分を別のファイルとして書く形ではありません。形式は変えず（D-60 の改訂なし）、依存パッケージのソースの行を frontend cache に別に記録して、縮小解析のグラフを書くときに併合する形にしました（決定事項 D1）。
2. **総称宣言（Phase 1）**: 依存パッケージの node の事実（効果、箇所、特殊化の数）と layout は、総称宣言では呼び出し側が選ぶ具体化の集合で決まります。起票時の「依存パッケージの部分を key ごとに保存する」は、総称宣言に root が届かない project に限って成立します（決定事項 D2）。
3. **主な影響ファイル**: `src/check/kg_capture.rs` は `src/kg_capture.rs`（`check` のサブモジュールとして読み込まれる）です。`src/lsp.rs` は変えていません（下の 5）。新規に `src/kg/dependency.rs` を足しました。
4. **常駐プロセス（Phase 2）**: PB11 の snapshot は全関数を持つ解析のもので、関数本体だけの編集には今も増分で答えます（依存パッケージの大きさによらず、編集したモジュールだけを検査し直す）。起票時の「snapshot の key に計画を含める」（縮小解析が自分の snapshot を持つ）は、増分検査が答えたときに `Summary::accept` へ渡すプログラム全体の計数の上限を示せないので採らず、PB11 が答えられない編集に縮小解析を使う順序にしました（決定事項 D4）。
5. **言語サーバー（Phase 2）**: 言語サーバーは意味索引（`SemanticIndex`）を、補完（`Module.` の後のメンバーの一覧）、ワークスペースのシンボル、参照の検索、名前の変更に使います。関数を除くと、開いているファイルが root パッケージだけでも、補完とシンボルから除いた関数が消え、参照の検索から除いた本体の中の参照が消えます。「開いたファイルの診断と補完を変えない」には、完全解析の索引の依存パッケージの部分を保持して縮小解析の索引と併合する実装と、応答の一致を確かめる検査が要るので、この PR では実装せず、[PB29](../PB29-dependency-summary-for-language-server-and-generic-graph-rows.md) の Phase 3 に分けました（決定事項 D5）。
6. **root の interface の hash（全 Phase の前提）**: 着手時の計測で、root の関数本体の長さを変える編集（リテラルの桁数の変更、コメントの追加）の後の `check` が縮小解析にならないことを見つけました。パターンで受ける引数（`\() -> ..`）に構文解析器が付ける名前がパターンの byte 位置を含み（`$lambda149`）、関数の引数の名前が interface の符号に入るので、上にある本体の長さが変わると `def main :: unit -> i32 = \() -> ..` の interface hash が変わっていました。PB20 の計測（`benchmarks/run-packages.mjs`）は編集ごとにリテラルを 1 ずつ増やすので、桁が変わる 1 回だけ完全解析に戻っていました。`Mode::Interface` の符号から位置の数字を除いて直しました（決定事項 D8）。G17 の `FrontendDelta` と PB11 の interface の比較も同じ符号を使うので、同じ編集で「interface が変わった」と判定されなくなります。

## 決定事項

- **D1（Phase 1。知識グラフの形式は変えない）**: 依存パッケージのソースの行（位置が依存パッケージのソースにある node・edge の行と、依存パッケージのモジュールの `facts`・`layout` のファイル。test・bench の行は、縮小解析もすべて持ち、番号がプログラム全体の順序で決まるので、記録せずに縮小解析のものを使う）を、完全解析のグラフを書くときに frontend cache の `g-<project key>.tzg` へ保存する（key と root の interface の hash は要約と同じ。compiler の同一性と SHA-256 で検証）。縮小解析のグラフは、root の行を自分の解析から作り、依存パッケージの行を記録で置き換えて併合する。brief カード・図・件数・manifest は、併合したファイルから従来のコードで作る。採らない案: グラフのディレクトリを依存パッケージごとに分ける（D-60 の改訂と読み手の変更が要る）、前のグラフのディレクトリを記録として読む（利用者が消せる場所で、行の所有の判定に JSON の解析が要る）。
- **D2（Phase 1。記録を使える条件）**: 依存パッケージの行が root の本体に依存しないことを、総称宣言に root が届かないことで保証する。依存パッケージが総称型・総称 instance・既定メソッドを持つ class・関数でない総称の宣言・名前を書かない構文が呼ぶ総称関数（計算式の builder の演算 `Return`・`Bind` など、演算子、active recognizer）を持つときは記録しない。root のソースが依存パッケージの総称関数の名前とモジュール名の最後の区切りを書いているか、その名前のメンバー関数制約があるときは、記録しない（記録する完全解析の root）か、記録を使わずに完全解析を実行する（使う縮小解析の root）。root の宣言名を書くために残した依存関数（D6、`Plan::reaches_root`）があるときも、その関数は root の関数を呼ぶか root の型の値を作れるので、記録を使わずに完全解析を実行する（知識グラフを書かない `check` は縮小解析のまま）。採らない案: 具体化の集合の同一性を照合して総称関数の行も使う（同じ node の具体化の間で効果の根拠が並ぶとき、今の集計は関数の番号の小さいほうを採るので、具体化の順序まで一致させる証明が要る。PB29 の Phase 2）。
- **D3（Phase 1。走査の予算）**: グラフ全体で予算（`VIEW_NODES`）を共有する 3 つの走査の訪問数を記録し、縮小解析の訪問数との和が予算に届くときは、グラフを作った後でも完全解析をやり直す（`kg::build::analyze` が縮小解析のグラフを先に作って判定する）。
- **D4（Phase 2。常駐プロセスの順序）**: プロセスが解析を保持しているとき、PB11 の増分検査、縮小解析、完全解析の順に試す。保持していないとき（起動直後）は、単発の `check` と同じく縮小解析、完全解析の順。縮小解析は snapshot を読まず、置き換えない。採らない案: 縮小解析の snapshot を計画ごとに持つ（再検討 4）。
- **D5（Phase 2。言語サーバー）**: 言語サーバーは完全解析のままにする（再検討 5）。利用者が 2026-12-04 に承認した D1（言語サーバーが依存パッケージの参照されない関数の検査を省く）の実装は PB29 の Phase 3 に移した。未決だった「依存パッケージのファイルを開いたときの扱い」は、PB29 の仕様に「開いているときは完全解析」として写した。
- **D6（Phase 3。細分化の範囲）**: root の宣言名を書く依存関数と、その関数を名前で参照できる関数（`plan` の (1)・(2) の規則の逆向きの閉包）を残す。除ける関数の外の本文が root の宣言名を書くか、残した関数を名前で参照できる場合と、残した関数の名前を持つメンバー関数制約がある場合は、何も除かない（instance のメソッドと定数は、名前を書かない関数から到達されるため）。
- **D7（Phase 4。エラーの判定）**: 候補の提示の有無は、診断の種類で判定する（`unknown_value`・`unknown_function`・`unknown_module_member`・`typed_hole`）。縮小解析で候補が見つからなくても、完全解析では見つかりうるため。関数を含む候補の集合を使う箇所は `find::with_function_suggestions` に集め、種類の一覧と debug assertion で結び付けた。効果の要約の有無の照合のために計数 `EffectChecks`（全関数の効果の要約を決める `pinned_rules` の検査の直前で数える。具体化の後の検査のエラーは解析を止めないので、そこまで進んだ縮小解析は、要約の有無が完全解析と同じときだけエラーを採用する）を足し、要約の形式番号を 3 にした。
- **D8（既存の不具合の修正）**: `Mode::Interface` の符号で、構文解析器が付けた引数の名前（`Provenance::Generated`）から末尾の位置の数字を除く（再検討 6）。この PR の検証（長さの変わる編集の後の縮小解析）に必須で、変更は `src/syntax_codec.rs` の 1 か所と検査です。

## 実装と検証（2026-12-04）

### 実装した内容

- **Phase 1（知識グラフを書く `check`）**: `src/main.rs` が、診断だけを読む `check` であること（`diagnostics_only`）を `kg::build::analyze` へ渡し、capture の `reducible` が縮小解析を許します。`src/lib.rs` は、要約に加えて frontend cache の `g-<project key>.tzg`（`src/kg/dependency.rs`。依存パッケージのソースの行、総称関数の名前、走査の訪問数）を検証し、root が依存パッケージの総称関数を名前で参照できず、root の宣言名を書くために残す依存関数がないときに縮小解析を実行します（`plan_reduced`・`parse_reduced`・`judge_reduced`）。`KgModel::build` は、縮小解析の行のうち依存パッケージのソースのもの（test を除く）を記録で置き換え（`splice`）、`nodes.jsonl`・`edges.jsonl` を整列の順に併合して書きます。完全解析のグラフは、要約を記録した実行で、依存パッケージが総称型・総称 instance・既定メソッドを持つ class を宣言しておらず、root が依存パッケージの総称関数を名前で参照できなければ、行を記録します（`record_dependencies`）。
- **Phase 2（常駐プロセス）**: `analyze_inputs_unannotated` は、プロセスが解析を保持しているとき、全ソースの構文解析の後に PB11 の増分検査を試し（`check::check_modules_resident`）、答えられなければ解析済みのプログラムから縮小解析を試します（`elide_parsed`）。縮小解析は snapshot を読まず、置き換えません（`resident::ReducedScope`）。言語サーバーは変えていません（決定事項 D5）。
- **Phase 3（名前の重なり）**: `Summary::plan` は、root の宣言名を書く依存関数と、その関数を名前で参照できる関数を残します（`RootNames::spelled`・`Summary::reaching`）。
- **Phase 4（エラー）**: `Summary::accept_errors` が成立するとき、縮小解析のエラーをそのまま返します（`Reduced::Errors`）。計数 `EffectChecks` と `find::with_function_suggestions` を足し、要約の形式番号を 3 にしました。
- **既存の不具合の修正**: `src/syntax_codec.rs` の `Mode::Interface` が、構文解析器の付けた引数の名前から位置の数字を除きます（決定事項 D8）。
- **検査**: `tests/package_summary.rs` に 6 件を足し、1 件を細分化後の期待値へ改めました（`a_dependency_with_a_generic_builder_or_recognizer_records_no_rows_of_the_graph`、`a_dependency_that_spells_a_name_of_the_root_keeps_what_could_reach_it`、`errors_of_the_root_are_those_of_the_full_analysis`、`an_error_that_comes_to_the_summaries_of_every_function_is_the_full_analysis`、`the_graph_of_a_reduced_check_is_the_graph_of_the_full_analysis`、`a_graph_that_follows_the_bodies_of_the_root_is_built_from_the_full_analysis`、`a_graph_with_a_dependency_that_reaches_the_root_is_built_from_the_full_analysis`。知識グラフの検査は、cache の有無で、マーカーを除く全ファイルが byte 単位で一致することを確かめます）。`tests/server.mjs` に、依存パッケージを持つ project の 10 の状態で、常駐サーバーと単発のコマンドの出力と知識グラフが一致する検査を足しました。単体テストは `src/package_summary.rs`（逆向きの閉包）、`src/kg/dependency.rs`（符号の往復と破損の拒否、総称宣言の判定）、`src/kg/model.rs`（併合の順序、予算の判定）、`src/syntax_codec.rs`（パターン引数の位置）です。

### 計測結果（Apple M1 Max、macOS 27.2.1、release ビルド。共有機の参考値）

- **条件**: Apple M1 Max（10 コア）、macOS 27.2.1、`cargo build --release` のコンパイラ。変更前は `main` の `7e8cc58e`、変更後はブランチの `764a7cca`（計測の後の変更は、文書と検査と単体テストだけです）。`node benchmarks/run-packages.mjs COMPILER --out DIR`（PB20 と同じ: 各 20 関数のモジュール 500 個の依存パッケージ `sdk` と、そのうち 3 モジュールの `run` を呼ぶ root パッケージ `app`。場面ごとに root の関数本体の数値リテラルを変えてからコマンドを実行する操作を 10 回行い、最初の 1 回を捨てた 9 回の中央値）。記録は `target/perf/PB27-before/`・`target/perf/PB27-after/` です。
- **負荷**: ほかの作業と共有した機械で、計測中の 1 分の load average は 21〜45 でした。変更後（1 回目）、変更前、変更後（2 回目）の順に続けて測り、表は変更前と変更後の 1 回目です（2 回目は負荷が高く、既定の `check` の wall は 1,610 ms、CPU 時間は 1,550 ms でした）。キャッシュを使わない参照の `check` が、コードの変わらない経路で wall 870 → 940 ms、CPU 時間 1,840 → 1,870〜1,920 ms だったので、4〜8% の差は負荷の範囲です。着手時に load average 270 前後で測った最初の記録（`target/perf/PB27-before-load270/`。既定の `check` の wall 4,817 ms）は、比較に使っていません。専用機の測定と、共有 CI の速度の合否閾値はありません。

| 場面 | 指標 | 変更前 | 変更後 | 変更後 ／ 変更前 | 変更後の範囲 |
| --- | --- | ---: | ---: | ---: | ---: |
| `check`（知識グラフあり。既定） | wall ms | 2,835 | 1,488 | **0.525** | 1,248〜2,096 |
| `check`（知識グラフあり。既定） | CPU ms（user+sys） | 3,970 | 1,580 | **0.398** | 1,510〜1,670 |
| `check`（知識グラフあり。既定） | 最大 RSS MB | 684 | 352 | **0.515** | 350〜354 |
| `check --no-kg` | wall ms | 201 | 207 | 1.03 | 180〜297 |
| `check --no-kg` | CPU ms（user+sys） | 320 | 340 | 1.06 | 320〜360 |
| `check --no-kg` | 最大 RSS MB | 89 | 88 | 0.99 | 87〜91 |
| `build -O0` | wall ms | 3,449 | 3,945 | 1.14 | 3,497〜4,790 |
| `build -O0` | CPU ms（user+sys） | 4,480 | 4,690 | 1.05 | 4,490〜4,750 |
| `build -O3` | wall ms | 3,614 | 3,978 | 1.10 | 3,730〜5,312 |
| `build -O3` | CPU ms（user+sys） | 4,680 | 4,760 | 1.02 | 4,670〜4,940 |

| 既定の `check` の段（ms、中央値） | `load` | `cache` | `parse` | `summary-plan` | `check`（うち `kg-capture`） | `specialize` | `closures` | `ownership` | `kg-model` | `kg-write` | `kg-facts` | `kg-brief` | `kg-views` | `kg-publish` | total |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 変更前 | 37 | 9 | 16 | – | 817（248） | 85 | 22 | 115 | 400 | 101 | 55 | 162 | 37 | 417 | 2,817 |
| 変更後 | 44 | 17 | – | 163 | 82（17） | 9 | 0 | 1 | 10 | 2 | 2 | 179 | 39 | 636 | 1,466 |

- 既定の `check` は、解析の段（`check`・`specialize`・`closures`・`ownership`）が 1,039 → 92 ms、グラフの行を作る段（`kg-model`・`kg-write`・`kg-facts`）が 556 → 14 ms になりました。`summary-plan` の 163 ms は、`--no-kg` の 30 ms に、依存パッケージの行の記録（19.7 MB）の読み込み・SHA-256 の検証・復号が加わった時間です。
- 残りの大半は、縮小解析では減らない固定費です。`kg-publish`（1,767 ファイルの書き出しと前のディレクトリの削除。変更前 417 ms、変更後 636 ms で、実行ごとの揺れが大きい）と `kg-brief`（併合したファイルから全モジュールのカードを作る。179 ms）で、変更後の total の 56% を占めます。
- `build` は完全解析のままで、コードの経路は変わっていません（表の差は、上の参照の `check` と同じ負荷の範囲と読みます。CPU 時間の比は 1.02〜1.05）。
- 記録の書き込み（完全解析のグラフを書く実行の `summary-record`）は、この project で 19.7 MB のファイル 1 つです。記録するのは、要約を記録した実行（依存パッケージか root の interface が変わった後の最初の `check`）で、記録がその interface のものでないときだけです。

`serve` 経由の `check --no-kg`（同じ依存パッケージと、root に instance を持つモジュールを 1 つ足した project。クライアントのコマンドの wall、各 9 回の中央値。`target/scratch/` の一時的なスクリプトで測り、リポジトリには入れていません）:

| 場面 | 変更前 | 変更後 |
| --- | ---: | ---: |
| サーバーの最初の `check`（要約なし） | 1,504 ms | 1,705 ms |
| サーバーの最初の `check`（単発の `check` が要約を記録済み） | 1,504 ms（要約を使わない） | 190 ms |
| 関数本体の編集（長さが変わらず、下の関数の位置が動かない） | 95 ms（PB11 が答える） | 140 ms（下の注） |
| 関数本体の編集（長さが変わり、下の関数の位置が動く） | 1,511 ms（PB11 が答えず、完全解析） | 139 ms |
| instance を持つモジュールの関数本体の編集 | 1,369 ms（PB11 の対象外で、完全解析） | 128 ms |
| サーバーが保持するメモリ（`serve --status` の `resident_bytes`、計測の終わり） | 85.7 MB | 1.8 MB |

- 注: 変更後の「長さが変わらない編集」の 140 ms は、その前の長さの変わる編集で PB11 の増分検査が成立せず snapshot を手放した後の値です。変更前は、成立しなかった編集で完全解析（約 1.5 秒）を実行して snapshot を作り直すので、その後の長さの変わらない編集に 95 ms で答えます。変更後は、縮小解析が答えるので snapshot を作り直さず、以後の編集はどれも縮小解析（130〜150 ms）になります。PB11 が答え続けられる編集だけを続ける場合は、変更前より 1.5 倍遅くなります（[PB29](../PB29-dependency-summary-for-language-server-and-generic-graph-rows.md) の Phase 4）。
- 要約なしの最初の `check` の 1,504 → 1,705 ms は、要約の記録（`summary-record`）を含む 1 回の値で、負荷の揺れと区別できていません。

### 受け入れ条件との照合

- 「Phase 1: `check`（知識グラフあり）が、PB20 の後の `check-no-kg` の 1.5 倍以内」: **未達です**。変更後の既定の `check` は 1,488 ms で、`check --no-kg`（207 ms）の 7.2 倍です（変更前は 14.1 倍）。解析とグラフの行の作成は 1,595 → 106 ms になりましたが、グラフの全ファイルの書き出し（636 ms）、brief カード（179 ms）、記録の読み込み（約 130 ms）が残ります。書き出しとカードを前のグラフから引き継ぐ作業を PB29 の Phase 1 に分け、この条件を引き継ぎました。
- 「各 Phase で、診断・警告・終了コード・知識グラフのファイルが、縮小解析の有無で byte 単位で一致する」: 達成（`tests/package_summary.rs` の 13 件、`tests/server.mjs` の 10 状態、計測の project（500 モジュール、1,767 ファイル）での手元の照合）。
- 「PB20 の停止条件 S1〜S3 を保つ」: 成立しています。S1: 出力の一致は上の検査。S2: instance は除かず、コヒーレンスは全 instance で検査します。S3: 記録は要約と同じ key（依存パッケージのソースの本文を含む）に結び付きます。

### 既知の制約

- 知識グラフを書く `check` の縮小解析は、依存パッケージが総称型・総称 instance・既定メソッドを持つ class・総称の builder の演算・演算子・active pattern を宣言している project、root のソースが依存パッケージの総称関数の名前とそのモジュール名の最後の区切りの両方を書いている project（その名前のメンバー関数制約がある場合を含む）、依存パッケージの本文が root の宣言名を書いていてその関数を残す project（Phase 3）では働きません（完全解析のまま。診断だけの `check` には影響しません）。
- 知識グラフを書かない `check` が別の root の interface の要約を記録した後の最初の知識グラフは、完全解析から作ります（記録が interface の hash に結び付くため）。
- 依存パッケージの行の記録は、project と解析の種類ごとに 1 ファイルで、依存パッケージの行の大きさに比例します（500 モジュールで 19.7 MB）。frontend cache の上限（合計 1 GiB、30 日）で掃除されます。
- 言語サーバーは完全解析のままです。常駐プロセスは、PB11 の増分検査が成立しなかった後、snapshot を作り直しません（上の注）。
- 未解決の名前（`E1002`）と型付きホール（`E1030`）を含むエラーは、完全解析で報告します（縮小解析 1 回の分だけ遅い点は PB20 と同じです）。

### 実行した検証と結果

最終の変更（下のセルフレビューと Copilot のレビュー 3 往復の修正を含む `ec1cc5b3`。この記録の更新だけが後に続きます）に対して、2026-12-04 に Apple M1 Max（macOS 27.2.1）の dev ビルドで実行しました。セルフレビューの修正の後の 1 回目（4,053 件）も、同じ表のとおりすべて通っています。

| 検証 | 結果 |
| --- | --- |
| `cargo fmt --all -- --check` | 通過 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 通過（警告 0 件） |
| `cargo nextest run --locked --workspace` | 4,055 件すべて通過。skip 4 件は `#[ignore]` の計測・調査用の検査です（`llvm::split::tests::split_corpus`、`copy_inventory::inventory_of_implicit_copies`、`kg::dump_kg_for_inspection`、`kg::measure_kg_cost_for_shipped_projects`） |
| `node tests/server.mjs target/debug/tsuzuri` | 通過（依存パッケージを持つ project の 10 状態を含む。`--backend fast` の 2 項目は、fast backend を含まないビルドのため対象外と表示） |
| `node tests/repo_kb.mjs` | 88 件通過 |
| `node tests/frontend_cache.mjs`・`cache.mjs`・`packages.mjs`・`watch.mjs`・`lsp_sessions.mjs`（`target/debug/tsuzuri`） | すべて通過 |
| `node scripts/gen-docs.mjs --check` | 11 ブロックを検査し、古いもの 0 件 |
| `node scripts/check-cli-docs.mjs` | 4 検査、失敗 0 件 |
| `TSUZURI_BIN=target/debug/tsuzuri node scripts/check-pr-ready.mjs` | 9 検査すべて通過（`TSUZURI_BIN` を与えたので、dev バイナリの構築の検査は含みません） |

セルフレビューで直した点:

- `Counter::EffectChecks` を数える位置を、効果の属性の検査の中から、全関数の効果の要約を作る `pinned_rules::validate` の直前へ移しました。効果の属性の検査は `Scope::Reachable` の要約を作り、全関数の要約（`WholeEffectSummaries`）を決めるのは `pinned_rules` です。前の位置では、効果の属性を持たない program で計数が 0 のままになり、具体化の後の検査（`Domain.run` の規則など。エラーを出しても解析を止めません）がエラーを出した縮小解析を、要約の有無を照合せずに採用していました。除いた依存関数だけが `ObjC.Object` を書く project では、完全解析だけが全関数の要約を作るので、その上限の判定が縮小解析と食い違いえます（手元で、修正前のコンパイラがこの project の `E1038` を縮小解析から報告することを確かめました）。検査 `an_error_that_comes_to_the_summaries_of_every_function_is_the_full_analysis` を足し、`docs/architecture.md`（と分割コピー）と D7 の記述を改めました。
- `src/package_summary.rs` の冒頭の説明に残っていた PB20 の記述（縮小解析のエラーは報告しない）を、Phase 4 の条件に改めました。

Copilot のレビューで直した点（1 往復目。どれも手元で、修正前のコンパイラのグラフが完全解析のものと異なることを確かめました）:

- 依存パッケージの test・bench の行を記録しないようにしました。番号（`index`）はプログラム全体の順序で決まり、test は interface に入らないので、root のモジュールに test を足すと、記録した依存パッケージの test の番号が古くなっていました。縮小解析もすべての test を持つので、その行を使います。
- root が依存パッケージの総称関数を名前で参照できる完全解析では、行を記録しないようにしました。root だけが求める具体化（`Sdk::Shapes.twice 1.5`）の特殊化の数が記録に入り、その呼び出しを消した後の縮小解析が古い行を使っていました。
- root の宣言名を書くために残した依存関数があるとき（`Plan::reaches_root`）は、知識グラフを書く `check` が記録を使わずに完全解析を実行するようにしました。残した関数が root の関数を呼ぶ場合、その関数の facts は root の本体に従うのに、記録の行で置き換えていました。
- 3 件とも `tests/package_summary.rs` に回帰の段階を足しました（依存パッケージの test の前に root の test を足す段階、root だけの具体化を求める状態から記録を始める段階、新しい検査 `a_graph_with_a_dependency_that_reaches_the_root_is_built_from_the_full_analysis`）。文書（`docs/architecture.md`・`docs/language.md` と分割コピー、D1・D2、PB29 の劣位 ②）も改めました。

Copilot のレビューで直した点（2 往復目）:

- 依存パッケージが、名前を書かない構文が呼ぶ総称関数（計算式の builder の演算 `Return`・`Bind` など、演算子）を持つときは、行を記録しないようにしました。`Sdk::Identity { return 1.5 }` は `Identity.Return` を呼びますが、root のソースは `Return` を書かないので `Summary::root_names` が見落とし、新しい具体化を含まない記録の行を使っていました（手元で再現を確かめました）。判定は、縮小解析で除けない名前の規則（`package_summary::plain_name`）と同じです。検査 `a_dependency_with_a_generic_builder_or_recognizer_records_no_rows_of_the_graph` を足しました。

Copilot のレビューで直した点（3 往復目。これで終え、4 往復目は依頼していません）:

- 依存パッケージが総称の active recognizer（`def (|Present|_|) :: 'a -> Maybe<'a>`）を持つときも、行を記録しないようにしました。recognizer は構文解析器が生成する関数（`$active.Present.partial`）なので、検査済みの module の総称宣言（`generic_declarations`）に入らず、root の新しいパターン（`bool` に対する `Present`）の具体化を含まない記録の行を使っていました（手元で再現を確かめました）。構文解析の結果の宣言で、recognizer の引数か結果の型に型変数があるかを判定します（`kg::dependency::closed`）。単体テストと、上の検査の段階（i64 の照合の後に bool の照合を足す）を足しました。
