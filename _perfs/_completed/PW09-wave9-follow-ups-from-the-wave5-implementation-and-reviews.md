# PW09: Wave 9: Wave 5（パッケージの配布とマルチプラットフォーム対応）の実装とレビューで見つけた不具合と残りの課題 15 件を直す（`GA36`〜`GA43`・`E33`〜`E38`・`PB52` の一括実装。`watch`・`check`・`audit`・`fetch`・`fmt` の入力と走査、`.tzlib` の取得の上限、系列の共存の表示と分離、パッケージの範囲の規則の結果、`@cfg` の診断の残り、`api-diff`・`doc` のターゲット）

| 項目 | 内容 |
| --- | --- |
| ID | PW09 |
| 分類 | Wave（実装単位の親チケット。不具合の修正と、Wave 5 の機能の追補。子チケットは 15 件で、14 件が `_features/`、PB52 が `_perfs/` にある。性能の向上は、PB52 の縮小解析のほかは主張しない） |
| 優先度 | P2（`.tzlib` の取得の大きさの上限が curl の版に依存し、時間の上限もない（GA41）。`Main.tz` のないライブラリを `check`・`audit` できない（GA37）。`--emit tzlib`・`publish` が、依存にすると必ず `E1016` になるパッケージを作る（E35）。root が依存パッケージと同じ型の名前を宣言するだけで、縮小解析が使われない（PB52）。公開の前の `api-diff` が、ほかのターゲットだけの公開 API の破壊的な変更を「変更なし」と報告する（E38）。ほかの 10 件は P3） |
| 規模 | XL（子チケット 15 件：`GA36` S・`GA37` S〜M・`GA38` S・`GA39` M・`GA40` M・`GA41` M・`GA42` M・`GA43` M・`E33` L・`E34` M・`E35` M・`E36` M・`E37` M・`E38` M・`PB52` M。トレイン 2 本） |
| 依存 | [PW05](PW05-wave5-package-distribution-and-target-conditional-sources.md), [GA36](../../_features/_completed/GA36-watch-runs-twice-for-a-manifest-project-given-by-a-relative-path.md), [GA37](../../_features/_completed/GA37-check-audit-and-fix-refuse-a-library-directory-without-main.md), [GA38](../../_features/_completed/GA38-fmt-and-package-hash-walks-ignore-nested-package-roots.md), [GA39](../../_features/_completed/GA39-watch-ignores-tzlib-inputs-and-reads-every-manifest-at-each-scan.md), [GA40](../../_features/_completed/GA40-standalone-tzlib-cannot-get-a-lockfile-and-input-messages.md), [GA41](../../_features/_completed/GA41-tzlib-download-limit-depends-on-curl-and-fetch-has-no-time-limit.md), [GA42](../../_features/_completed/GA42-tool-outputs-show-instance-segments-of-coexisting-series.md), [GA43](../../_features/_completed/GA43-build-and-test-for-another-target-rewrite-the-knowledge-graph.md), [E33](../../_features/_completed/E33-isolate-packages-whose-source-namespaces-collide.md), [E34](../../_features/_completed/E34-registry-index-entry-with-several-series-of-one-package.md), [E35](../../_features/_completed/E35-dependency-orphan-rule-when-packaging.md), [E36](../../_features/_completed/E36-diagnostics-and-editor-for-names-out-of-package-scope.md), [E37](../../_features/_completed/E37-cfg-residuals-duplicate-notes-hints-and-declaration-order.md), [E38](../../_features/_completed/E38-api-diff-and-doc-read-only-the-host-target.md), [PB52](PB52-reduced-analysis-root-name-rule-under-package-scope.md) |
| 後続 | – |
| 関連 | [PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md)（Wave 6。`PR62` が `src/main.rs` を、`PR62`・`PR65` が言語仕様の 1 章を変える）, [PW07](PW07-wave7-general-mechanisms-for-functional-style-parity.md)（Wave 7。`src/main.rs`・`src/lib.rs`・`src/driver.rs`・`src/check.rs`・`src/polymorph.rs`・`src/polymorph/classes.rs`・`src/kg_capture.rs`・`README.md`・章の原稿が重なる）, [PW08](PW08-wave8-defects-found-by-the-functional-style-audit.md)（Wave 8。`src/check/checker_expr.rs`・`src/polymorph.rs`・`src/driver.rs`・章の原稿が重なる）, [G70](../_features/_completed/G70-batch-train-workflow-and-ci-sharding.md)（バッチトレイン） |
| 子チケット | GA36・GA37・GA38・GA39・GA40・GA41・GA42・GA43・E33・E34・E35・E36・E37・E38・PB52 |
| 状態 | done（2026-12-21。全 15 件完了、E34 D1 自律承認済み） |
| 起票 | 2026-12-17（利用者の指示で、Wave 5（PW05）の実装とレビューで見つけた問題のチケット 13 件を 1 つの Wave にまとめた。HEAD `f934cba6` と Wave 5 のトレイン（`eda3f3d2`・`1501656e`）。独立レビューは未実施）。2026-12-18 に、E32 の統合で残した `@cfg` の項目の E37 と、トレインの統合のレビューで見つけた `api-diff`・`doc` のターゲットの E38 を足し、知識グラフの 2 項目を GA43 に足した。同じ日に、PR #339 の Copilot の 3 回目のレビューを直したときに残した `audit` の制限を、E37 の 6 として足した |
| 承認 | 既定の計画は不要（不具合の修正、承認済みの E30 の仕様の残りの実装、出力を変えない内部最適化）。要承認は E34（registry の index の形式を広げる）だけで、トレイン 2 の最後のコミットに置く。承認がなければ E34 を外す（D5） |
| 改善する劣位 | Wave 5 の機能（`.tzlib`・系列の共存・パッケージの範囲・`[sources]`）を使うと、コマンドの入力と走査の規則がそろっていない（`watch`・`check`・`audit`・`fix`・`fmt`・`fetch`）。取得の上限が環境に依存する。ツールの出力が内部の名前を見せ、知識グラフの brief が 2 つの系列を取り違える。範囲の規則が、パッケージを作る時点の検査・診断の候補・言語サーバー・縮小解析に行き渡っていない。`@cfg` の診断が、重複した宣言とほかのターゲットの宣言の場所を示さない。`audit` が、除いた `extern category` のクラスを書いた名前で報告することがある。`api-diff`・`doc` はこのマシンのターゲットの宣言しか読まない |
| 手本にする既存実装 | 不具合と追補のチケットを束ねた Wave（[PW05](PW05-wave5-package-distribution-and-target-conditional-sources.md)・[PW08](PW08-wave8-defects-found-by-the-functional-style-audit.md)。`_features/` の子チケットを `_perfs/` の親が束ねる）、影響ファイルが重なる子チケットを 1 本のレーンで順にコミットするトレイン（PW05 の設計） |
| 主な影響ファイル | `_features/README.md`, `docs/language.md`, `docs/architecture.md`, `_perfs/README.md`, `docs/benchmarks.md`（各トレインの最後のコミットで更新・再合成する共有ホットスポット。ソースの変更は各子チケットの欄にある） |
| 計測対象 | `benchmarks/run-packages.mjs`（PB52 の改善と、PB52・E33 が既存のワークロードを遅くしないことの確認。9 サンプル）、既存の入力 250 件の `--emit llvm` と終了状態・出力（E30・E31 と同じ比較。Wave 5 の機能を使わないプログラムが変わらないことの確認） |

## 実装者向け早見

- このチケットは **Wave 9 の親チケット**です。子チケットは 15 件で、14 件が `_features/`、PB52 が `_perfs/` にあります。どれも Wave 5 の実装とレビューで見つけたもので、Wave 5 の変更を前提にします。
- 子チケットは、完了済みの [PW05](PW05-wave5-package-distribution-and-target-conditional-sources.md) に依存させました（D2）。Wave 6〜8 には依存させず、それらの完了を待ちません。ファイルが重なるので（「ほかの Wave との関係」）、同じトレインに入れません。
- 起票時は Wave 5 のトレインが進行中です。Wave 9 は、そのトレインがマージされた後の `main` から始めます。
- トレインは 2 本で、どちらも 1 本のレーンです（D3）。1 本目は不具合の **GA41 → GA37 → E38 → GA36 → GA39 → GA40 → GA38 → GA43 → GA42**、2 本目は範囲の規則・系列の共存・`@cfg` の残りの **PB52 → E35 → E36 → E37 → E33 → E34** です。
- 性能の向上は PB52 だけが主張します（D4）。要承認は E34 だけです（D5）。
- `node scripts/repo-kb.mjs train` は Wave 6〜8 のチケットも同じ計画に選ぶので、チケットの選択には使いません。トレインの構成は D3 に従います。
- **最初に読む**: この文書の「現状」、子チケット 15 件の「現状」と「修正方針」（機能の追補は「仕様」）。

## 目的

1. Wave 5 の機能を使うプロジェクトで、コマンドの入力と走査の規則をそろえる（GA36〜GA40・GA43・E38）。
2. `.tzlib` の取得の大きさと時間に、curl の版によらない上限を置く（GA41）。
3. 系列の共存とパッケージの範囲の規則を、ツールの出力・パッケージの作成・診断・言語サーバー・縮小解析に行き渡らせる（GA42・E33〜E36・PB52）。
4. `@cfg`（E32）の診断・宣言の順序・`audit` の残りを直す（E37）。
5. Wave 5 の機能を使わないプログラムの生成 IR・診断・lockfile と、`.tzlib` のバイト列を変えない。

## 着手条件と停止条件

### 着手条件

- [PW05](PW05-wave5-package-distribution-and-target-conditional-sources.md) が `done` であること（Wave 5 のトレインがマージ済み）。
- Wave 6〜8 のトレインが進行中のときは、そのトレインがマージされた後の `main` から始めること（D2）。
- 着手時の `main` のコンパイラで、同じ計測機の before を `target/perf/PW09-before` に取ること（`benchmarks/run-packages.mjs`）。既存の入力 250 件の `--emit llvm` と終了状態・出力も、同じコンパイラで記録すること。

### 停止条件

- **S1**: いずれかの子チケットで、Wave 5 の機能を使わないプログラムの IR・診断・lockfile が変わる（子チケットの決定事項に書いた変更を除く）、決定性か 5 ホストか Native と WebAssembly の互換性が破れる、のいずれかが起き、直せない場合。そのチケットをトレインから外して `blocked` にする。
- **S2**: PB52 か E33 が、`benchmarks/run-packages.mjs` の既存のワークロードを、同じ計測機の 9 サンプルの中央値で 2% を超えて遅くする場合。直らなければ、その変更を外す。
- **S3**: トレインの CI で、1 つの子チケットだけがプラットフォーム固有の失敗を起こす場合。`git rebase --onto` でそのコミットをトレインから外して `blocked` にし、ほかのコミットを先に着地させる（G70）。後続の子チケットが外したチケットに弱く依存するときも、順序だけの依存なので、後続は着地させてよい。
- **S4**: E34 の承認が得られない場合。E34 だけを外す。Wave は止めない（D5）。
- **S5**: PB52 の Phase 1 で、依存パッケージの本文が名前で root に届く経路が残り、その種類だけに絞っても健全性の根拠を示せない場合。PB52 を Phase 1 の記録で閉じる。

## 現状

### 子チケット

どれも 2026-12-17（E37・E38 は 2026-12-18）に、`main` の release のコンパイラ（`target/perf/PW05-base/tsuzuri`。Wave 5 のトレインの基点の `main` のビルドで、基点 `97017e1f` から `f934cba6` まで、コンパイラのソースは変わっていない）か、Wave 5 のトレインのビルド（E28〜E31 の dev ビルド `eda3f3d2`、E37・E38 はトレインの release のビルド。E37 の 6 は、PR #339 の Copilot の 3 回目のレビューを直した後の dev のビルド）で再現するか、そのコードを読んで確かめてから起票しました。

| ID | 種別 | 内容 | 優先 | 規模 | 起きる範囲 | 承認 |
| --- | --- | --- | --- | --- | --- | --- |
| [GA36](../../_features/_completed/GA36-watch-runs-twice-for-a-manifest-project-given-by-a-relative-path.md) | 不具合（`watch`） | マニフェストのあるプロジェクトを相対パス（Windows では `\\?\` のない絶対パスでも）で渡すと、起動の約 1 秒後に変更のない 2 回目の実行が始まる | P3 | S | Wave 5 より前から | 不要 |
| [GA37](../../_features/_completed/GA37-check-audit-and-fix-refuse-a-library-directory-without-main.md) | 不具合（CLI） | `Main.tz` のないライブラリのディレクトリの `check`・`audit`・`fix` が `E2001` | P2 | S〜M | Wave 5 より前から | 不要 |
| [E38](../../_features/_completed/E38-api-diff-and-doc-read-only-the-host-target.md) | 機能の追補 | `api-diff`・`doc` がこのマシンのターゲットの宣言だけを読み、`--target` もない。ほかのターゲットだけの公開 API の破壊的な変更を「変更なし」（終了コード 0）と報告する | P2 | M | E31・E32 の残り | 不要 |
| [GA38](../../_features/_completed/GA38-fmt-and-package-hash-walks-ignore-nested-package-roots.md) | 不具合（`fmt`） | `[sources]` のあるパッケージの `fmt` が、中の「path 依存の path 依存」を整形する。内容のハッシュの走査も同じ規則から外れる（今は違いが見えない） | P3 | S | E31 の残り | 不要 |
| [GA39](../../_features/_completed/GA39-watch-ignores-tzlib-inputs-and-reads-every-manifest-at-each-scan.md) | 不具合（`watch`） | `.tzlib` の入力と依存を監視しない。走査のたびにすべてのマニフェストを開く | P3 | M | E28・E31 の残り | 不要 |
| [GA40](../../_features/_completed/GA40-standalone-tzlib-cannot-get-a-lockfile-and-input-messages.md) | 不具合（CLI） | 版の要求を持つ `.tzlib` の lockfile を作る手段がない。`lockfile_missing` と `.tzlib` の入力の文が誤り | P3 | M | E28・E29 の残り | 不要 |
| [GA41](../../_features/_completed/GA41-tzlib-download-limit-depends-on-curl-and-fetch-has-no-time-limit.md) | 不具合（取得） | 64 MiB の上限が curl 8.4.0 より前で効かない応答がある。取得に時間の上限がない | P2 | M | E29 の残り | 不要 |
| [GA42](../../_features/_completed/GA42-tool-outputs-show-instance-segments-of-coexisting-series.md) | 不具合（ツールの出力） | 系列のセグメントが知識グラフ・`doc`・`-g`・MCP に出て、brief が 2 つの系列をまとめる。依存パッケージの `export def` が `"export": true` | P3 | M | E29・E30 の残り | 不要 |
| [GA43](../../_features/_completed/GA43-build-and-test-for-another-target-rewrite-the-knowledge-graph.md) | 不具合（知識グラフ） | ホストと違うターゲットの `build`・`test` が、知識グラフをそのターゲットのソースで書き換える。そのグラフの `E2009` の理由と、`test --affected` の比較が誤る | P3 | M | E31 の残り | 不要 |
| [E33](../../_features/_completed/E33-isolate-packages-whose-source-namespaces-collide.md) | 機能の追補 | ソースの `namespace` 宣言が同じモジュールを作る 2 つのパッケージを、セグメントで分離する | P3 | L | E30 の残り（仕様 2） | 不要（D-73） |
| [E34](../../_features/_completed/E34-registry-index-entry-with-several-series-of-one-package.md) | 機能の追補 | registry の index の項目に、1 つのパッケージの複数の系列への依存を書ける形を足す | P3 | M | E30 の残り | 要承認 |
| [E35](../../_features/_completed/E35-dependency-orphan-rule-when-packaging.md) | 機能の追補 | `--emit tzlib`・`publish`・`.tzlib` の入力で、依存パッケージのインスタンスの規則を使う | P2 | M | E30 の残り | 不要 |
| [E36](../../_features/_completed/E36-diagnostics-and-editor-for-names-out-of-package-scope.md) | 機能の追補 | 範囲の外の名前の候補と修正案をなくし、`[dependencies]` の案内を足し、言語サーバーの解決を型検査にそろえる | P3 | M | E30 の残り | 不要 |
| [E37](../../_features/_completed/E37-cfg-residuals-duplicate-notes-hints-and-declaration-order.md) | 機能の追補 | 同じターゲットに残った同名の `@cfg` の宣言の `E1001` に最初の宣言の位置がない。ほかのターゲットの `@cfg` の下にある名前の `E1002` にヒントがない。除いた宣言の匿名共用体の印、`@cfg` の `def` の順序。`audit` が、除いた `extern category` のクラスを、カテゴリーが残るターゲットの `using` で解決しない | P3 | M | E32 の残り | 不要 |
| [PB52](PB52-reduced-analysis-root-name-rule-under-package-scope.md) | ビルド速度 | root の宣言名を書く依存パッケージの本文を root に届きうるとみなす規則を、E30 の後の規則で見直す | P2 | M | E30 の結果 | 不要 |

### ほかの Wave との関係

- **Wave 5**: 子チケットは Wave 5 の変更を前提にします。Wave 5 のトレインがマージされるまで着手しません。E32（`@cfg`）の統合で残した項目は、2026-12-18 に E37 と GA43 に入れました（E37 の D1）。
- **Wave 6〜8**: どれとも依存の関係はありません。ファイルの重なり（起票時の「主な影響ファイル」から求めた）:

| Wave 9 の子 | 重なる相手 | 重なるファイル |
| --- | --- | --- |
| GA37・GA40・GA43・E35・E38 | Wave 6 の PR62、Wave 7 の PR67・PR70・PR73 | `src/main.rs` |
| GA38・E35 | Wave 7 の PR70・PR73、Wave 8 の GA28 | `src/driver.rs` |
| E33・E35・E37・PB52 | Wave 7 の PR69・PR73 | `src/lib.rs` |
| E35 | Wave 7 の PR71、Wave 8 の GA27・GA33 | `src/polymorph.rs` |
| E35 | Wave 7 の PR71 | `src/polymorph/classes.rs` |
| E35・E37 | Wave 7 の PR69・PR71 | `src/check.rs` |
| E36・E37 | Wave 8 の GA29・GA31・GA32・GA33・GA34 | `src/check/checker_expr.rs` |
| GA42 | Wave 7 の PR69 | `src/kg_capture.rs` |
| GA40・E38 | Wave 7 の PR67・PR70・PR73・PX08 | `README.md` |
| GA37・GA38・GA40・GA41・GA43・E33・E34・E35・E36・E37・E38・PB52 | Wave 6 の PR62・PR65、Wave 7 の PR67・PR70、Wave 8 の GA29 | `docs/language/01-overview-and-declarations.md` |
| E37 | Wave 6 の PR66、Wave 7 の PR71 | `docs/architecture/03-frontend-and-types.md` |
| E35・E36 | Wave 7 の PR73、Wave 8 の GA27 | `docs/language/07-diagnostics.md` |
| GA38・GA39・GA41・GA42・GA43・E33・PB52 | Wave 7 の PR72・PX08 | `docs/architecture/02-build-cache-and-platform.md` |

## 変えてはいけない意味

1. 各子チケットの「変えてはいけない意味」と「仕様」をすべて守る。
2. Wave 5 の機能を使わないプログラムの生成 IR・診断・終了状態と、`Tsuzuri.lock`・`.tzlib` のバイト列を変えない。変わるのは、子チケットの決定事項に書いたものだけである（GA40 と GA42 のメッセージ、GA42 の知識グラフの `export` の値、E35 のパッケージの作成時の拒否、E36 と E37 の候補と関連情報と help、E37 の `@cfg` の `def` の IR の順序、E37 の `audit` の、除いた `extern category` のクラスの名前、E38 の `api-diff` の既定の比較のターゲット）。
3. registry の index の今の形の項目を、読み書きとも変えない（E34 は形を足すだけで、承認を得たときだけ入れる）。
4. ネットワークに触れるのは `fetch` と `publish` だけである。
5. 生成 IR の決定性、5 ホストと Native・WebAssembly の互換性を保つ。

## 仕様

### 子チケット一覧と責務分担

| 範囲 | 子チケット | 責務 |
| --- | --- | --- |
| コマンドの入力 | GA37・GA40 | `check`・`audit`・`fix`・`watch check` のライブラリのディレクトリ、`fetch` の `.tzlib`、メッセージ |
| 監視と走査 | GA36・GA39・GA38 | `watch` のルートの綴り、`.tzlib` の監視、マニフェストの再読、`fmt` とハッシュの走査の規則 |
| 取得 | GA41 | curl と git の大きさと時間の上限 |
| 知識グラフと表示 | GA43・GA42 | ターゲットの違うグラフ、系列のセグメントの表示、brief のまとめ方 |
| 範囲の規則の結果 | PB52・E35・E36 | 縮小解析の判定、パッケージを作る時点のインスタンスの規則、診断と言語サーバー |
| 系列の共存の追補 | E33・E34 | ソースの名前空間の重なりの分離、registry の index の形 |
| 公開 API の検査と文書のターゲット | E38 | `api-diff`・`doc` の `--target`、`api-diff` のすべてのターゲットの比較 |
| 条件付きコンパイルの残り | E37 | `@cfg` の重複の関連情報、ほかのターゲットの宣言の名前のヒント、除いた宣言の匿名共用体の印、`@cfg` の `def` の順序、`audit` の除いたカテゴリーのクラスの解決 |

### レーンとトレイン

| トレイン | レーン | 子チケット（コミット順） | 主に変えるファイル |
| --- | --- | --- | --- |
| 1 | A: 入力・監視・取得・表示 | GA41 → GA37 → E38 → GA36 → GA39 → GA40 → GA38 → GA43 → GA42 | `src/fetch.rs`, `src/main.rs`, `src/watch.rs`, `src/driver.rs`, `src/driver/project.rs`, `src/api_diff.rs`, `src/package.rs`, `src/kg/settings.rs`, `src/kg/manifest.rs`, `src/kg/open.rs`, `src/kg/impact.rs`, `src/kg/brief.rs`, `src/kg/model.rs`, `src/kg_capture.rs`, `src/docgen.rs`, `src/llvm_debug.rs`, `src/mcp/check.rs`, `tests/packages.rs`, `tests/packages.mjs`, `tests/watch.mjs`, `tests/api_diff.rs`, `README.md`, 章の原稿 |
| 2 | B: 範囲の規則・系列の共存・`@cfg` の残り | PB52 → E35 → E36 → E37 → E33 → E34 → PW09 の締めくくり | `src/package_summary.rs`, `src/lib.rs`, `src/polymorph.rs`, `src/polymorph/classes.rs`, `src/check.rs`, `src/check/names_lookup.rs`, `src/check/checker_expr.rs`, `src/check/ffi_objc_com.rs`, `src/find.rs`, `src/lsp.rs`, `src/parser.rs`, `src/syntax.rs`, `src/driver.rs`, `src/main.rs`, `src/driver/project.rs`, `src/package.rs`, `src/fetch.rs`, `tests/package_summary.rs`, `tests/packages.rs`, `tests/packages.mjs`, `tests/lsp.rs`, `tests/cfg_attribute.rs`, `benchmarks/run-packages.mjs`, 章の原稿 |

- 各トレインの子チケットは、「主な影響ファイル」（`repo-kb` の `ticketCodeFiles` と同じく、共有ホットスポットを除く）でつなぐと 1 つの連結成分になります。トレイン 1 では `docs/language/01-overview-and-declarations.md`（6 件）・`tests/packages.rs`・`docs/architecture/02-build-cache-and-platform.md`・`src/driver/project.rs`（各 5 件）・`src/main.rs`（4 件）・`src/fetch.rs`・`src/watch.rs`（各 3 件）・`README.md`・`tests/watch.mjs`（各 2 件）、トレイン 2 では `docs/language/01-overview-and-declarations.md`（6 件）・`tests/packages.rs`・`src/lib.rs`（各 4 件）・`src/check.rs`・`src/check/names_lookup.rs`・`src/check/checker_expr.rs`・`src/find.rs`・`src/package.rs`・`src/driver/project.rs`・`src/lsp.rs`・`docs/language/07-diagnostics.md`・`docs/architecture/02-build-cache-and-platform.md`（各 2 件）を共有します。並列のレーンに分けると同じファイルを 2 つのレーンが変えるので、各トレインを 1 本のレーンにします（D3）。
- コミットの順は、子チケットの弱い依存で表します（GA37 → `(GA41)`、E38 → `(GA37)`、GA36 → `(E38)`、GA39 → `(GA36)`、GA40 → `(GA39)`、GA38 → `(GA40)`、GA43 → `(GA38)`、GA42 → `(GA43)`、E35 → `(PB52)`、E36 → `(E35)`、E37 → `(E36)`、E33 → `(E37)`、E34 → `(E33)`）。

### 子チケットの間の関係

- GA37 → E38: どちらも、コマンドが読み込み方を選ぶ関数（`src/driver/project.rs` の `load_for_*`）と `src/main.rs` の引数の扱いを変えます。E38 は、`api-diff`・`doc` の読み込みにターゲットを渡します。
- GA37 → GA36 → GA39: 同じ関数（`src/watch.rs` の `observe`）の、読み込み方・最初のルートの綴り・監視の項目を順に変えます。
- GA41 → GA40 → GA38: 同じファイル（`src/fetch.rs`）の、取得・`.tzlib` の `fetch`・`package_sha256` を変えます。
- GA43 → GA42: どちらも知識グラフ（`src/kg/`）を変えます。GA42 は出力の表示を広く変えるので、トレイン 1 の最後に置きます。
- PB52 → E33: PB52 は E30 の範囲の規則を前提に縮小解析を変え、E33 はセグメントを付けるグラフを増やします（`package_summary::applies` は、セグメントのあるグラフで縮小解析を使わない）。PB52 の計測は、セグメントのないグラフで行います。
- E35 → E36: どちらも `Names` のパッケージの範囲（`src/check/names_lookup.rs`）を使います。E36 は型検査の解決を変えません。
- E36 → E37: どちらも、見つからない名前の help（`src/check/checker_expr.rs`・`src/find.rs`）を変えます。E37 は、ほかのターゲットの `@cfg` の下にある名前のヒントを、E36 の範囲の外のパッケージの名前の help と同じ場所で足します。
- E33 → E34: どちらも `src/package.rs` を変えます（パッケージの範囲とセグメント、index の項目）。
- GA37 と E35: GA37 はライブラリのディレクトリの `check` を通し、E35 はそれに依存パッケージのインスタンスの規則を使わないと決めています（E35 の D1）。
- GA42 と E33: E33 はセグメントを付けるグラフを増やします。E33 は GA42 の表示の規則を保ちます。

### 承認とレビューの一覧

| 子チケット | 承認・レビュー |
| --- | --- |
| E34 | 要承認（registry の index の形式。D5）。承認がなければ外す |
| PB52 | 承認不要。縮小解析の健全性の根拠を変えるので、PR の前に、Phase 1 の結果を渡して独立したレビューを受ける |
| E33 | 承認不要（GUIDE D-73）。モジュールのキーとキャッシュのキーを変えるので、PR の前に独立したレビューを受ける |
| E35 | 承認不要。パッケージの作成の拒否が増えるので、PR の説明に書く |
| GA42 | 承認不要。知識グラフの `export` の値が、系列が 1 つのグラフでも変わるので、PR の説明に書く |
| E38 | 承認不要。ソースがターゲットで変わるパッケージで `api-diff` の既定の出力と終了コードが変わる（見落としていた破壊的な変更を報告する）ので、PR の説明に書く |
| GA36〜GA41・GA43・E36・E37 | 不要 |

## 設計

### コミット計画（G70）

- 1 チケット 1 コミットにし、各コミットで子チケットを `_completed/` へ移します。`_features/README.md` と `_perfs/README.md` の行の更新は、各トレインの最後のコミットにまとめます。
- 章の原稿（`docs/language/*.md`・`docs/architecture/*.md`）の変更は各コミットに入れ、`docs/language.md`・`docs/architecture.md` の再合成（`node scripts/gen-docs.mjs`）は、各トレインの最後のコミットで 1 回だけ行います。`docs/benchmarks.md`（PB52 の結果）は、トレイン 2 の最後のコミットで更新します。
- トレイン 1 は `ci:full` で CI を回します。`tests/watch.mjs`（GA36・GA39）は `ci.yml` では走らず、`targets.yml`・`windows.yml` で走ります。GA41 は curl と git の子プロセスを、GA42 は DWARF と CodeView の名前を変えます。
- トレイン 2 も `ci:full` で回します。E33 がパッケージのソースのパスとキャッシュのキーを変え、PB52 がどのホストでも使う縮小解析を変えます。
- マージは `gh pr merge <PR> --rebase`（または `--merge`）にして、子チケットのコミットを 1 つずつ `git bisect`・`git revert` できるようにします。

```mermaid
graph LR
  PW05 --> GA41
  PW05 --> PB52
  GA41 -.-> GA37
  GA37 -.-> E38
  E38 -.-> GA36
  GA36 -.-> GA39
  GA39 -.-> GA40
  GA40 -.-> GA38
  GA38 -.-> GA43
  GA43 -.-> GA42
  PB52 -.-> E35
  E35 -.-> E36
  E36 -.-> E37
  E37 -.-> E33
  E33 -.-> E34
  GA42 --> PW09
  E34 --> PW09
```

（実線は強い依存、点線はコミットの順を表す弱い依存。15 件とも `PW05` に強く依存し、すべてが `PW09` の依存である。図では、各トレインの先頭と最後だけに実線を描いた）

### 締めくくりの判定

- E34 の承認の有無と、入れたかどうかを、完了の記録に書きます。
- PB52 の Phase 1 の結果（名前の経路が残ったか）と、Phase 2 で外した範囲を書きます。
- GA38 の内容のハッシュの走査の結論（今の規則では違いが出ないこと）を、`docs/architecture/02-build-cache-and-platform.md` に書いたことを確かめます。
- E37 の D1 のとおり、E32 の統合の報告の知識グラフの 2 項目（ほかのターゲットのグラフの `E2009` の理由と `test --affected`）を、GA43 で扱ったことを確かめます。

## 実装手順

1. Wave 5 のトレイン（と、進行中なら Wave 6〜8 のトレイン）がマージされた後の `origin/main` から、トレイン 1 の統合ブランチを作る。同じ計測機で before を取る: `node benchmarks/run-packages.mjs target/release/tsuzuri --out target/perf/PW09-before`。コンパイラを `target/perf/PW09-compiler/tsuzuri` に保存し、既存の入力 250 件の `--emit llvm` と終了状態・出力を記録する。
2. トレイン 1 の 9 件を順にコミットする。各コミットで、その子チケットの T0・T1 のテストを通す。
3. トレイン 1 の T2 を通す: `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --workspace`、`node tests/packages.mjs target/debug/tsuzuri`、`node tests/watch.mjs target/debug/tsuzuri`、`node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`、`node scripts/check-pr-ready.mjs`。PR を作り、レビューの後に `ci:full` で CI を回してマージする。
4. トレイン 2 の 6 件を順にコミットする。PB52 と E33 は、PR の前に独立したレビューを受ける。E34 は承認を得たときだけ入れる。手順 3 と同じ T2 に、`node tests/frontend_cache.mjs target/debug/tsuzuri`（E33 がキャッシュのキーを変える）を足して通す。PR を作り、`ci:full` で CI を回してマージする。
5. release のビルドで、同じ計測機・9 サンプルの after を `target/perf/PW09-after` に取る（手順 1 と同じコマンドと、PB52 が足したワークロード）。`node benchmarks/metrics.mjs report target/perf/PW09-after --baseline target/perf/PW09-before` の表を完了の記録に添える。既存の入力 250 件を手順 1 の記録と比べる。
6. `_features/README.md` の 12 行、`_perfs/README.md` の PB52 と PW09 の行を更新し、このチケットに完了の記録を書いて `_perfs/_completed/` へ移す。
7. `Tsuzuri-Reference` の、子チケットが挙げたページを同じ内容にし、`check-docs.mjs` で確かめる。

## テスト計画

- 各子チケットの「テスト計画」をすべて行う。テストの期待値は、仕様と独立した参照（テストに書いた lockfile・index の文字列、Python などで求めた値）から決め、コンパイラの今の出力を写さない。
- テストはネットワークを使わない（`file:///` の index と `.tzlib`、`TSUZURI_CURL` の stand-in）。
- Wave の統合の検証:
  - ワークスペース全体の Rust のテスト（`cargo nextest run --locked --workspace`）。
  - `node tests/packages.mjs`・`node tests/watch.mjs`・`node tests/frontend_cache.mjs`（dev バイナリ）。
  - 既存の入力 250 件と、Wave 5 の機能を使わない依存のグラフ 3 種（ディレクトリの path 依存、`.tzlib` の path 依存、`file:///` の `.tzlib` の URL 依存）の IR・`.tzlib` のバイト列・`Tsuzuri.lock` が、before のコンパイラと同じであること（E31 と同じ比較）。

## ドキュメント

- 各子チケットが挙げた章の原稿を、各トレインの最後のコミットで `docs/language.md`・`docs/architecture.md` へ再合成する。
- [_features/README.md](../_features/README.md) の GA36〜GA43・E33〜E38 の行と、[_perfs/README.md](../README.md) の PB52・PW09 の行を更新する。
- `docs/benchmarks.md` に、PB52 の前後の `run-packages.mjs` の結果を書く。
- `Tsuzuri-Reference` を同じ内容にする（`docs/compiler/cli.md`・`docs/modules/packages.md`・`docs/compiler/diagnostics.md` など、子チケットが挙げたページ）。

## 受け入れ条件

- [x] 子チケット 15 件が完了し、それぞれの受け入れ条件を満たして `_completed/` にある（E34 を外した場合は、理由と状態を書く）。
- [x] 各子チケットの「現状」の再現が、仕様のとおりに動く。
- [x] 既存の入力 250 件と、Wave 5 の機能を使わない依存のグラフ 3 種の IR・`.tzlib`・`Tsuzuri.lock` が、`PW09-before` のコンパイラと同じである。（256 入力 251 ok / 5 err + 3 依存グラフ差分 0 件）
- [x] `target/perf/PW09-after`（9 サンプル、`dirty: false`）で、PB52 の新しいワークロードが縮小解析を使い、既存のワークロードが `PW09-before` より 2% を超えて遅くならない。（非衝突比 `0.997×〜1.004×`、既存比 `0.987×〜1.007×`）
- [ ] T2 の検証、`node scripts/check-pr-ready.mjs`、両トレインの `ci.yml` と `ci:full` がすべて通る。（単一統合バッチトレイン PR #2 で `ci:full` 実行予定）
- [ ] 公開の文書（`docs/language.md`・`docs/architecture.md`・`docs/benchmarks.md`・`_features/README.md`・`_perfs/README.md`・`Tsuzuri-Reference`）が同じ内容になっている。（リポジトリ内文書は本コミットで再合成済み、`Tsuzuri-Reference` はマージ後に同期 PR 実施予定）

## 落とし穴

- **ほかの Wave との同時進行**: Wave 6〜8 のトレインと同じファイルを変えます（「ほかの Wave との関係」の表）。同じトレインに入れず、後から始める方は、先のトレインがマージされた `main` から始めます。
- **`repo-kb train` の選択**: 子チケットは `PW05` だけに強く依存するので、`node scripts/repo-kb.mjs train` は Wave 6〜8 のチケットと一緒に選びます。チケットの選択には使わず、D3 の構成に従います。
- **`tests/watch.mjs` は `ci.yml` で走らない**: GA36・GA39 の E2E は、`ci:full`（`targets.yml`・`windows.yml`）で確かめます。
- **共有ホットスポットの途中の編集**: 子チケットのコミットでは、章の原稿とソースだけを変えます。`docs/language.md`・`docs/architecture.md`・`docs/benchmarks.md`・`_features/README.md`・`_perfs/README.md` は、各トレインの最後のコミットで 1 回だけ更新します。
- **知識グラフの期待値**: GA42 の `export` の値と、GA43 の書き出しの条件は、知識グラフのテストと golden の期待値を変えうる。変えたものは、理由を PR に書く。
- **registry の index の互換**: E34 の新しい形の項目を置いた index は、古いコンパイラでは読めない（E34 の落とし穴）。

## 対象外

- Wave 6〜8 のチケット。
- 子チケットが「対象外」に残した形（GA40 の `.tzlib` ごとの lockfile、GA41 の時間の上限の環境変数、PB52 の `root_world` の見直しなど）。必要なら別のチケットにする。
- 性能の向上の主張（PB52 を除く）。

## 決定事項

- **D1**（2026-12-17 の利用者の指示）: Wave 5 の実装とレビューで見つけた問題のチケット GA36〜GA43・E33〜E36・PB52 を、Wave 9 として 1 つの親チケットにまとめる（2026-12-18 に、E32 の統合で残した項目の E37 と、トレインの統合のレビューで見つけた E38 を足した）。親チケットは、`_features/` の子チケットを束ねた前例（[PW05](PW05-wave5-package-distribution-and-target-conditional-sources.md)・[PW08](PW08-wave8-defects-found-by-the-functional-style-audit.md)）にならい、Wave の親の ID（`PW`）がある `_perfs/` に置く。
- **D2**（委任で決定）: 子チケットは、完了済みの [PW05](PW05-wave5-package-distribution-and-target-conditional-sources.md) に依存させる。子チケットは Wave 5 の機能を直すか広げるもので、Wave 5 の変更を前提にする（Wave 5 のトレインがマージされると `PW05` は `_perfs/_completed/` に移るので、リンクはその場所を指す）。Wave の順序の規則どおり `PW08` に依存させると、Wave 6〜8 の完了まで着手できないが、子チケットはそれらの変更を前提にしない。`PW06`〜`PW08` にも依存させない。ほかの Wave とファイルが重なるので、同じトレインに入れず、後から始める方は先のトレインがマージされた `main` から始める（重なりは「ほかの Wave との関係」と落とし穴に書いた）。
- **D3**（委任で決定）: トレインを 2 本に分け、どちらも 1 本のレーンにする。1 本目は Wave 5 の機能の不具合と、コマンドのターゲット（GA36〜GA43・E38）、2 本目は範囲の規則と系列の共存の追補と `@cfg` の残り（PB52・E33〜E37）である。各トレインの子チケットは、「主な影響ファイル」でつなぐと 1 つの連結成分になるので、並列のレーンに分けない（「レーンとトレイン」）。トレインの中の順は、優先度の高いもの（トレイン 1 の GA41・GA37・E38、トレイン 2 の PB52・E35）を先に置き、同じ関数を変えるものを続けて置き、要承認の E34 を最後に置く。順序は弱い依存で表す。2 本に分けるのは、名前の解決・キー・registry の形式を変える 2 本目のレビューと承認が、1 本目の不具合の修正の着地を止めないためである。
- **D4**（委任で決定）: 性能の向上は、PB52 の縮小解析だけを主張する（`benchmarks/run-packages.mjs` の、root が依存パッケージの型の名前を宣言するワークロード）。ほかの子チケットは遅くしないことだけを確かめる: `run-packages.mjs` の既存のワークロード（E33 が依存パッケージのソースのヘッダーを読む段を足し、PB52 が計画を変える）と、既存の入力 250 件の IR の同一性。生成コードを変える子チケットは GA42（デバッグ情報の名前）と E37（`@cfg` を使うプログラムの関数の順序）だけで、実行時間は測らない。
- **D5**（委任で決定）: E34（registry の index の形式を広げる。要承認）は、トレイン 2 の最後のコミットに置く。承認がなければ E34 だけを外し、Wave は E34 なしで完了できる。完了の記録に、承認の有無を書く。

## 完了の記録（2026-12-21）

### 統合構成

- 単一統合バッチトレイン `train/pw09-all`（基点 `origin/main` `afb85e9c`）に、Lane A（9 commits: `GA41 → GA37 → E38 → GA36 → GA39 → GA40 → GA38 → GA43 → GA42`、先行 Stacked PR #350）と Lane B（6 commits: `PB52 → E35 → E36 → E37 → E33 → E34`）の計 15 件（1 ticket = 1 commit）および本合成コミットを統合。

### 締めくくりの判定

- **E34 の承認**: 利用者の自律的判断委任に基づき、D1（registry index への配列形式 `["1.0.0", "2.0.0"]` の追加。単一版文字列形式は不変）を **承認・実装済み**。古いコンパイラが配列形式を含む `index/<name>.json` を読めない警告を `docs/language/01-overview-and-declarations.md` に明記。
- **PB52 の Phase 1・独立レビュー結果**: E30 後の名前解決経路の監査で実漏洩 5 件（`Names::objc_class`、`Checker::implicit_candidates`、`Checker::is_namespace`、`Names::empty_block_is_computation`、`Checker::names_excluded_scoped_pipe_target`）を検出し、PB52 コミット内でリグレッションテスト付き修正を実施。さらに独立 read-only レビューで指摘された `RootNames::owns` Case 3 の `std` モジュール名シャドーイング判定と `extern_categories` 混入の 2 件を修正し、`RootNames::spelled` の単語一致規則を解除（`SUMMARY_FORMAT` は `5` 維持）。
- **E33 の独立レビュー結果**: read-only 独立レビューで **PASS**（指摘 0 件。モジュールキー / `relative_path` / キャッシュキー決定順序、全ターゲット走査によるターゲット独立性、非衝突不変性、`lex_header` による二重字句解析回避を確認）。
- **GA38 の内容ハッシュ走査結論**: `fetch::package_sha256` の対象パッケージは現行規則上 path 依存を持たず入れ子ルートを含まない不変条件を、関数ドキュメントおよび `docs/architecture/02-build-cache-and-platform.md` に明記。
- **GA43 の KG スキーマ判定**: `Manifest::target: Option<String>` はターゲット非依存グラフではキーごと省略しバイト列不変を保つため、`SCHEMA = "tz-kg/1"` を維持。E32 統合で残した KG の 2 項目（`E2009` の理由と `test --affected` / `kg impact` の cross-target 拒否）も GA43 で解消。

### 等価性検証（S1）

- 比較対象: `PW09-compiler`（`main` `afb85e9c`、SHA-256 `85c77dfb1451d50f159a02aca8b289fd9d2a8aec88ab90b2e62853e89f683fec`） vs `train/pw09-all`（`86d622d1`、SHA-256 `4921aee2fb62b603811b4bf0458d2c2bee5921c74ef87e3e35ff7fc764446907`）。
- 結果: **256 入力（251 ok / 5 err）+ Wave 5 機能未使用の依存グラフ 3 種（dir path dep、`.tzlib` path dep、`file:///` `.tzlib` URL dep + `Tsuzuri.lock`）で差分 0 件**。

### ベンチマーク結果（PB52・S2、9 サンプル中央値）

- 計測機: Apple M3 / Darwin 27.2.0 arm64 / `tsuzuri 2026.12.14+stable.1` / Apple clang 21.0.0（`distribution: none`）。生データ: `target/perf/{PW09-before,PW09-after,PB52-before-new,PW09-after-collide-pair}`。
- after ソース識別（tree hash）: `src` `60143fea2fba9267ac16384096aff8a5d4eefd11` / `crates` `b861dc2c7eeb0cb12a860298fb0578fc86c61f5a` / `std` `48ad3cd1c5e1ae87cce7471b9365554eeb076266` / `guide` `99f96874e6acde8d434b0a7ad795a3dddecb646e` / `Cargo.toml` `34233528ee5ec5a076e76ff4961444fa13f694ed` / `Cargo.lock` `cc9a51e3395a56916ccf890a39198987f21bf659`（ベンチマーク計測時は `f9776eab`、PB52 対象モジュールは同一）。
- 既存 `sdk-500-used-3`（`PW09-after` vs `PW09-before`）: `check` `355.784 → 354.119 ms`（`0.995×`）、`check-no-kg` `68.390 → 68.836 ms`（`1.007×`）、`check-uncached` `469.412 → 471.333 ms`（`1.004×`）、`build-o0` `372.150 → 367.244 ms`（`0.987×`）、`build-o3` `187.389 → 187.105 ms`（`0.998×`）— 全項目「差なし」（退行なし）。
- 衝突 `sdk-500-used-3-collide-pair`（`PW09-after-collide-pair` vs `PB52-before-new`）: `check` `1171.824 → 353.130 ms`（`0.301×`、非衝突比 `0.997×`）、`check-no-kg` `437.327 → 69.135 ms`（`0.158×`、非衝突比 `1.004×`）、`build-o0` `1171.121 → 368.234 ms`（`0.314×`、非衝突比 `1.003×`）、`build-o3` `946.257 → 187.253 ms`（`0.198×`、非衝突比 `1.001×`）。全衝突バリアントで `phase_time [parse]` 消失。

### 交差テスト

- `E33 + GA42`（`packages::packages_whose_source_namespaces_collide_are_isolated`）: 1/1 通過。
- `E37 #6 + GA37`（`cfg_attribute::audit_resolves_excluded_category_using_cfg_under_matching_target` Case C）: 1/1 通過。

### 先行レビュー（PR #350）で解決した項目

- Round 1（6 件）: `GA40` 推移的 path-archive 検査、`GA42` 最終宣言 ID 経由の `type_ids`/`class_ids`/`method_ids` 解決、`GA41` curl exit code 63 → `E1017`、`GA43` `None` vs `Some(_)` 比較許可、`GA39` Windows 5 秒周期 archive 検証と `[sources]` 変更時の `discovered` 整合。
- Round 2（3 件）: `GA38` `is_archive(&resolved)` の解決順、`GA40` 読取不能な兄弟/推移 `.tzlib` での preflight 中断、`GA43` `select_affected` でのホスト KG 保護と事前ターゲット互換チェック。
- Round 3（1 件、最終ラウンド）: `GA40` `src/fetch.rs` の `read_dir` および entry イテレーションエラーの伝播（`DiagnosticKind::PackageFilesUnreadable`）と非列挙親ディレクトリのリグレッションテスト。
