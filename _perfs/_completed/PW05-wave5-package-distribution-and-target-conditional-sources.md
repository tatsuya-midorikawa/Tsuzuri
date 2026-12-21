# PW05: Wave 5: パッケージの配布とマルチプラットフォーム対応（`.tzlib`・MVS・系列別アイソレーション・`[sources]`・`@cfg`）と、macOS の CI で起きた異常終了の調査を閉じる判定（`E28`〜`E32`・`G64` の一括実装）

| 項目 | 内容 |
| --- | --- |
| ID | PW05 |
| 分類 | Wave（実装単位の親チケット。Wave 4 の対象外で未完了のまま残る `_features/`・`_perfs/` のチケット 6 件をすべて束ねる Wave 5。性能施策は含まない） |
| 優先度 | P2（子チケット 6 件はすべて P2。Git リポジトリなしでのライブラリ配布、バージョンの違う共通依存の共存、1 つのパッケージへの OS 別バックエンドの同居を実現する。あわせて、原因が確定していない macOS の CI の異常終了の調査を閉じる） |
| 規模 | XL（子チケット 6 件：`E28` M・`E29` M・`E30` L・`E31` M・`E32` M・`G64` S。`E28`〜`E32` は影響ファイルが重なるので並列にできず、1 本の直列レーンが M 4 件と L 1 件になる） |
| 依存 | [PW04](PW04-wave4-idiomatic-functional-performance-parity.md), [E28](../../_features/_completed/E28-tzlib-portable-package-archive.md), [E29](../../_features/_completed/E29-tzlib-distribution-registry-and-mvs.md), [E30](../../_features/_completed/E30-package-series-isolation-and-scoped-deps.md), [E31](../../_features/_completed/E31-manifest-target-sources-and-check-target.md), [E32](../../_features/_completed/E32-cfg-conditional-compilation-attribute.md) |
| 後続 | [PW09](PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)（Wave 9。この Wave の実装とレビューで残した問題の修正） |
| 関連 | [PW00](PW00-wave0-measurement-correction-and-rebaseline.md)・[PW01](PW01-wave1-approval-free-p0-measures.md)（`_features/` の子チケットを束ねた Wave の前例）, [G70](../../_features/_completed/G70-batch-train-workflow-and-ci-sharding.md)（バッチトレイン）, [G57](../../_features/_completed/G57-analysis-determinism-test-aborts-without-stderr.md)（`G64` の crash report の手順）, [E04](../../_features/_completed/E04-packages.md), [E10](../../_features/_completed/E10-package-registry.md), [E15](../../_features/_completed/E15-trust-boundary-and-capabilities.md), [G15](../../_features/_completed/G15-platform-targets.md), [PB20](PB20-dependency-package-analysis-and-object-cache.md)（依存パッケージの縮小解析。`E30`・`E31` がキャッシュキーを変える）, [GUIDE D-73](../../_features/GUIDE.md#d-73-単一ファイルライブラリパッケージ-tzlib-とパッケージ系列別アイソレーションe28e30), [GUIDE D-74](../../_features/GUIDE.md#d-74-ターゲット別ソース選択と条件付きコンパイル属性e31e32) |
| 子チケット | E28・E29・E30・E31・E32（5 件とも `_features/` にある。条件付きの子チケットだった G64 は、締めくくりで外した。「完了の記録」） |
| 状態 | done |
| 起票 | 2026-12-17（Wave 4 の対象外で未完了のまま残るチケットの棚卸しに基づく起票。HEAD `dde4eed2`。`G64` の待ち条件は同じ日に CI の記録から数え直した） |
| 承認 | 不要（Wave として新しく決める仕様はない。`E28`〜`E30` は GUIDE D-73、`E31`・`E32` は GUIDE D-74 で確定済み。`G64` は調査で、承認は要らない。束ね方の判断は D1〜D8 に記録する） |
| 改善する劣位 | (1) ライブラリをディレクトリか Git リポジトリの単位でしか受け渡せず、GitHub Releases のアセット、オフライン環境への持ち込み、`vendor/` への単一ファイルのベンダリングができない（`E28`・`E29`）。(2) 「1 パッケージ名 = 1 バージョン」の制約で、2 つのライブラリが共通依存の `1.x` と `2.x` を要求するとビルドできない（`E30`）。(3) `collect_sources` がパッケージ配下の `.tz` を無条件に集めるので、`MacOS/`・`Windows/`・`Linux/` のバックエンドを 1 つのパッケージに置くと、非対応 OS 側の宣言でビルドが失敗する（`E31`）。(4) 数行の OS 別の分岐のために、OS の数だけディレクトリと中継ファイルが要る（`E32`）。(5) macOS arm64 の runner で 4 回起きたテストプロセスの異常終了の原因が確定していない（`G64`） |
| 手本にする既存実装 | バッチトレインの PR（`AGENTS.md` の CI 節、G70）、`node scripts/repo-kb.mjs train`、`_features/` の子チケットを束ねた Wave の完了記録（[PW00](PW00-wave0-measurement-correction-and-rebaseline.md)・[PW01](PW01-wave1-approval-free-p0-measures.md)）、直前の Wave の構成（[PW04](PW04-wave4-idiomatic-functional-performance-parity.md)） |
| 主な影響ファイル | `docs/language.md`, `docs/architecture.md`, `_features/README.md`, `_features/GUIDE.md`, `_perfs/README.md`（締めくくりのコミットで再合成・更新する共有ホットスポット。ソースの変更は各子チケットの欄にある） |
| 計測対象 | 性能の向上は主張しない（D8）。確かめるのは次の 2 つ。(1) この Wave の機能を使わない既存プロジェクトの生成 LLVM IR が Wave の前後でバイト一致すること（実行速度・メモリ・サイズが変わらない根拠）。(2) `benchmarks/run-build.mjs`（`--languages tsuzuri`）のビルド時間が、Wave の前後で遅くならないこと |

## 実装者向け早見

- このチケットは **Wave 5 の親チケット**です。子チケットは 6 件で、すべて `_features/` にあります。`E28`〜`E32` の 5 件を **1 本のバッチトレイン PR（G70）** で実装し、`G64` は着手時と締めくくり時の 2 回、閉じられるかを判定します（D1・D4）。
- 着手できるのは [PW04](PW04-wave4-idiomatic-functional-performance-parity.md) が `done` になってからです。`E28`〜`E32` は `PW04` に強く依存させてあり、`node scripts/repo-kb.mjs train` は `PW04` の完了まで選びません（D2）。
- `E28`〜`E32` は `src/package.rs`・`src/fetch.rs`・`src/driver/project.rs` などを共有するので、並列レーンに分けません。1 つのウォームワークツリーで **`E28` → `E29` → `E30` → `E31` → `E32`** の順にコミットします（D3）。
- 1 チケット 1 コミットにし、各コミットで子チケットを `_features/_completed/` へ移します。`docs/language.md`・`docs/architecture.md` の再合成と、`_features/README.md`・`_features/GUIDE.md`・`_perfs/README.md` の更新は、締めくくりのコミットにまとめます（D6）。
- **最初に読む**: 子チケット 6 件の「実装者向け早見」（`G64` は「進め方」と「判断」）、GUIDE D-73・D-74、`node scripts/repo-kb.mjs train --limit 6 --lanes 1` の出力。

## 目的

1. ライブラリを、Git リポジトリなしで、検証済みの単一ファイル `.tzlib` として配布・取得・ベンダリングできるようにする（`E28`・`E29`）。
2. 複数のライブラリが同じ依存パッケージの違うバージョンを要求しても、互換範囲内は MVS で 1 つにまとめ、非互換のメジャーバージョンは別のインスタンスとして共存させる（`E29`・`E30`）。
3. 1 つのパッケージ・1 つの `.tzlib` の中に OS 別のバックエンドを置き、ディレクトリ単位（`[sources]`）と宣言単位（`@cfg(...)`）でターゲットごとに切り替えられるようにする（`E31`・`E32`）。
4. macOS arm64 の runner で起きたテストプロセスの異常終了（`G64`）を、原因を直すか、発生しないまま完了が 150 回を超えた記録を残すかのどちらかで閉じる。
5. これらの機能を使わない既存プロジェクトの生成 LLVM IR・診断出力・`Tsuzuri.lock`・`tsuzuri fmt` の出力を 1 byte も変えず、ビルド時間を遅くしない。

## 着手条件と停止条件

### 着手条件

- `PW04` が `done` であること。Wave 4 のトレイン（PR #331）は、2026-12-16 23:49 UTC に `main` へマージされた（`610ed2f1`）。起票の時点では CI を実行中だったが、いまはこの条件を満たしている。
- トレインの起点にする `origin/main` の最新の `ci.yml` が通っていること（`gh run list --branch main --workflow ci.yml --limit 1`）。この結果を基準にし、`main` にない失敗はトレインの変更によるものとして扱う。
- 子チケット 6 件の「変えてはいけない意味」「停止条件」「テスト計画」を読んでいること。
- `G64` の再集計（実装手順 1）を済ませ、経路 A〜C のどれで進めるかを決めていること。

### 停止条件

- **S1**: 子チケットの停止条件に当たり、設計を直しても解消できない場合。当たった子チケットはコミットせず、状態を `blocked`（理由と再開の条件）にして、それに強く依存しない後続へ進む。`E30` で止まれば `E31`・`E32` へ進める。`E28` で止まれば `E29`・`E30` は進められず、`E31`・`E32` だけを進める（`E31` は着手条件の「`E28` が未マージの場合」の手順を使う）。`E30` の停止条件のうち、間接依存を直接参照している既存のテストが「既存テストへの影響」の 2 ケースのほかに見つかった場合は、テストを書き換えずに、見つかった箇所を整理して判断を仰ぐ。
- **S2**: この Wave の機能を使わない既存プロジェクト（`examples/`、`benchmarks/`、既存の `tests/features.mjs` の入力）で、生成 LLVM IR・診断出力・`tsuzuri fmt` の出力・`Tsuzuri.lock`（`format: 1`／`2`）が 1 byte でも変わる場合。または、`benchmarks/run-build.mjs` の before／after で、ビルド時間が計測の揺らぎの幅を超えて遅くなる場合。原因のコミットを特定して直し、直せなければそのコミットを S3 の手順で外す。
- **S3**: トレインの CI で、1 件の子チケットだけがプラットフォーム固有の深い失敗を起こした場合。そのコミットと、それに強く依存するコミットをトレインから外し（`git rebase --onto`。G70）、外したチケットを `blocked` にする。外す範囲は依存で決まる（`E28` を外すと `E29`・`E30` も、`E29` を外すと `E30` も、`E31` を外すと `E32` も外す）。残したコミットは、外したコミットと同じファイルを変えているので、`rebase` の後に T2 をやり直す。

## 現状

### 起票時の棚卸し（2026-12-17、HEAD `dde4eed2`）

`_features/` と `_perfs/` にある未完了のチケットは 15 件です。9 件は Wave 4（`PW04` と子チケット 8 件）で、残りの 6 件がこの Wave の子チケットです。

| ID | 内容 | 優先 | 規模 | 状態 | 未完了の依存 | 決定 |
| --- | --- | --- | --- | --- | --- | --- |
| [E28](../../_features/_completed/E28-tzlib-portable-package-archive.md) | 単一ファイルライブラリパッケージ `.tzlib`（Thin 正規化ソースアーカイブの出力・検証・ローカル参照・CLI 対応） | P2 | M | todo | – | 確定（D-73） |
| [E29](../../_features/_completed/E29-tzlib-distribution-registry-and-mvs.md) | `.tzlib` のリモート配布・レジストリ統合と MVS 単一バージョン解決 | P2 | M | todo | E28 | 確定（D-73） |
| [E30](../../_features/_completed/E30-package-series-isolation-and-scoped-deps.md) | パッケージ系列別アイソレーションと直接依存スコープ解決 | P2 | L | todo | E28, E29 | 確定（D-73） |
| [E31](../../_features/_completed/E31-manifest-target-sources-and-check-target.md) | マニフェストのターゲット別ソース選択 `[sources]` と `check`／`audit` のターゲット対応 | P2 | M | todo | （E28。弱い依存） | 確定（D-74） |
| [E32](../../_features/_completed/E32-cfg-conditional-compilation-attribute.md) | トップレベル宣言の条件付きコンパイル属性 `@cfg(...)` | P2 | M | todo | E31 | 確定（D-74） |
| [G64](../../_features/G64-macos-test-process-heap-corruption-abort.md) | macOS arm64 の runner で、フロントエンドの解析を実行するテストのプロセスが異常終了する | P2 | S | blocked | – | 承認不要（調査） |

表の依存は、Wave 5 に束ねる前のものです。束ねた後は、`E28`〜`E32` の依存に `PW04` を、`E31` の依存に弱い依存 `(E30)` を足しています（D2・D3）。

### Wave 4 とのファイルの重なり

各チケットの「主な影響ファイル」の欄を突き合わせた結果です（共有ホットスポットは除く）。`E30` と `E32` が Wave 4 の子チケットと同じファイルを変えるので、Wave 5 は Wave 4 の後に進めます（D2）。

| Wave 5 の子 | Wave 4 の子 | 重なるファイル |
| --- | --- | --- |
| E30 | PR55・PR57・PM28・PM29 | `src/llvm.rs` |
| E30 | PR56 | `src/check.rs` |
| E30・E32 | PM28 | `docs/architecture/03-frontend-and-types.md` |

Wave 5 の中では、`E28`〜`E32` のどの 2 件も 5 個以上のファイルを共有します。5 件すべてが変えるのは `src/driver/project.rs`、`crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`、`tests/packages.mjs`、`docs/language/01-overview-and-declarations.md`、`docs/language/07-diagnostics.md` で、`E28`〜`E31` は `src/package.rs` と `tests/packages.rs` も変えます。このため、ファイルが重ならないレーンには分けられません。

### `G64` の待ち条件の再集計（2026-12-17）

`G64` は、次の発生の crash report（手順 1）か、`targets (darwin-arm64, tests-1)` の完了が 150 回を超えること（手順 4）を待っています。起票時に、`G64` が数え始めた run 47522490691（2026-12-05 12:58 UTC）からの回数を数え直しました。

- 数え方: `gh run list --workflow targets.yml --created '>=2026-12-05T12:58:00Z'` が返す 150 個の run（52 個は skipped）について、各 attempt の job の一覧（`gh api repos/{owner}/{repo}/actions/runs/<id>/attempts/<n>/jobs`）から `targets (darwin-arm64, tests-1)` を数えた。
- 結果: 2026-12-16 22:32 UTC までに完了した job は **98 回**（成功 89、失敗 9）。ほかにキャンセルが 2 回、実行中が 1 回ある。150 回まで、あと 52 回である。
- `G64` の 2026-12-09 の記録と同じ範囲（run 48300689964 まで）を数え直すと 48 回（成功 43、失敗 5）で、記録の 47 回（成功 42、失敗 5）より成功が 1 回多い。差の理由は確かめていない。
- 2026-12-09 より後に増えた失敗は 4 回で、ログに `SIGABRT`・`SIGSEGV`・`SIGBUS`・`signal:` の文字列はどれにもない。

  | run | ブランチ | 失敗の内容 |
  | --- | --- | --- |
  | 48416282752 | `train/batch-11-all` | nextest の終了コード 100。crash report の artifact はない |
  | 48859024873 | `train/batch-16-all` | nextest の終了コード 100。crash report の artifact はない |
  | 49160742040 | `train23/all` | 検査の panic（`tests/fast_backend.rs:825` など 3 件） |
  | 48888790366 | `main`（2026-12-11 の push。attempt 1） | 検査 `effects_trap::ir_trap_sites_are_covered_by_the_rule_6_of_6` が失敗した（4,474 件通過、1 件失敗）。検査が起動した `tsuzuri` の子プロセスが、標準エラーに何も書かずに失敗した。attempt 2 は通過した |

- run 48888790366 の 1 回は、`G64` の現象の候補である。コンパイラは、通常のエラーでも panic でも標準エラーに文を書くので、何も書かずに失敗するのは signal による終了と見るのが自然だが、確定はできない。検査は終了ステータスを表示せず、G57 の crash report の収集は `tsuzuri` 本体の report を拾わないためである（`G64` の「判断」の 2026-12-17 の項）。
- このため、150 回は数え直す。数え始めは、終了ステータスと `tsuzuri` 本体の crash report を残す変更が `main` に入った最初の runである（「`G64` の扱い」）。上の 98 回は、数え直す前の記録である。
- 完了は 1 日あたり 3〜14 回（平均は約 8.6 回）だった。この頻度が続くと、数え直しの 150 回には約 17 日かかる【推定】。Wave 5 のトレインの `ci:full` の実行も回数に入る。
- この節は 2026-12-17 に訂正した。起票時は run 48888790366 を「nextest の Summary は 4,475 件すべて通過で、失敗の理由は確かめていない」と書いていたが、読んだのは attempt 2 のログだった。

## 変えてはいけない意味

1. 各子チケットの「変えてはいけない意味」をすべて保つ。要点は次のとおり。
   - `E28`: `.tzlib` には、ルートパッケージの `Tsuzuri.toml` と正規化済みの `.tz`／`.tt`／`.tc` だけを入れ、依存パッケージの実体を入れない（Thin パッケージ原則）。`[capabilities]` の積集合規則と `@trusted` の監査は、ディレクトリ形式の `path` 依存と同じに適用する。
   - `E29`: SHA-256 の検証を通っていないバイト列をパッケージストアへコミットしない。`https://` で取得したパッケージからの `file:///` 参照を `E2007` で拒否する。
   - `E30`: 同じ `(name, Version::series())` の要求は必ず 1 つのインスタンスにまとめる。違うメジャー系列の同名の型は別の公称型として扱い、暗黙に変換しない。
   - `E31`: `package::content_sha256` は、ホスト OS と `--target` に依存しない。ローカルディレクトリ・Git 依存の取得・`.tzlib` の間で、同じ SHA-256 になる。
   - `E32`: 予約語を追加しない。アクティブな `@cfg` 付きの宣言への純粋性・所有権・効果表明・`@trusted` の検査は、`@cfg` のない宣言と同じに適用する。
2. `.tzlib`、`tzlib` の URL 依存、複数系列の同居、`[sources]`、`@cfg`、`check`／`audit` の `--target` を使わない既存プロジェクトでは、収集するファイルの順序、内部のモジュールキー、生成 LLVM IR、診断出力、`tsuzuri fmt` の出力、`Tsuzuri.lock`（`format: 1`／`2`）を 1 byte も変えない。
3. ネットワークと外部の取得コマンドに触れるのは `tsuzuri fetch` と `tsuzuri publish` だけにする。`check`・`build`・`run`・`test`・`doc`・`lsp` は、`Tsuzuri.lock` とローカルストアの SHA-256 の照合だけで、オフラインで動く（`E29`）。
4. 新しい診断コード番号・予約語・外部クレート・`unsafe` を追加しない（GUIDE D-73・D-74、各子チケットの停止条件）。
5. `G64` の調査のために、CI の設定を変えない（`G64` の「判断」。`MallocScribble` などを常設すると、macOS の runner の時間が毎回増える）。

## 仕様

### 子チケット一覧と責務分担

| 順 | ID | 内容 | 規模 | 利用者から見える主な変更 |
| --- | --- | --- | --- | --- |
| 0 | [G64](../../_features/G64-macos-test-process-heap-corruption-abort.md) | 異常終了の調査を閉じる判定（条件付き。「`G64` の扱い」） | S | なし（調査の記録。原因が分かった場合はその修正） |
| 1 | [E28](../../_features/_completed/E28-tzlib-portable-package-archive.md) | Thin 正規化ソースアーカイブ `.tzlib` の出力・検証・ローカル参照 | M | `tsuzuri build --emit tzlib`、`path = ".../*.tzlib"` 依存、`check`／`api-diff`／`doc`／`audit` の `.tzlib` 入力、診断 kind `tzlib_invalid`・`tzlib_checksum_mismatch`（`E2007`）・`tzlib_too_large`（`E1017`） |
| 2 | [E29](../../_features/_completed/E29-tzlib-distribution-registry-and-mvs.md) | `.tzlib` の URL 取得・レジストリ公開と、MVS による互換バージョンの統合 | M | `{ tzlib = "https://...", sha256 = "..." }` 依存、`tsuzuri publish --tzlib-url`・`--tzlib`、環境変数 `TSUZURI_CURL`、`Tsuzuri.lock` `format: 3`、診断 kind `tzlib_download_failed`（`E2007`） |
| 3 | [E30](../../_features/_completed/E30-package-series-isolation-and-scoped-deps.md) | `(name, series)` 単位の複数メジャーバージョンの共存、直接依存スコープ、パッケージ単位のオーファン規則 | L | `[dependencies]` の `package`／`namespace` エイリアス、`duplicate_dependency_namespace`（`E1011`）、版番号付きの `E1003`、全型クラスへの `E1016` の拡張 |
| 4 | [E31](../../_features/_completed/E31-manifest-target-sources-and-check-target.md) | `Tsuzuri.toml` の `[sources]`（`common`・`excludes`・ターゲット 5 キー）と、`check`／`audit` の `--target` | M | `[sources]` セクション、`tsuzuri check --target`・`tsuzuri audit --target`、診断 kind `invalid_sources_entry`・`duplicate_sources_entry`・`nested_sources_directory`（`E0002`） |
| 5 | [E32](../../_features/_completed/E32-cfg-conditional-compilation-attribute.md) | トップレベル宣言の `@cfg(...)` 属性（全分岐をパースし、型検査の前に除く） | M | `@cfg(os = ...)`・`arch`・`family`・`all`／`any`／`not`、診断 kind `misplaced_cfg_attribute`・`cfg_attribute_syntax`・`unknown_cfg_target_value`（`E0002`）・`cfg_predicate_limit`（`E1017`） |

### この Wave で変わる既存の振る舞い

追加ではなく、既存の振る舞いが変わるのは次の 4 点です。どれも GUIDE D-73・D-74 と各子チケットで決まっています。締めくくりの文書と `Tsuzuri-Reference` の同期では、この 4 点が書かれていることを確かめます。

- 各パッケージから名前解決できる外部パッケージが、自身の `[dependencies]` に書いた直接依存だけになる。間接依存の名前空間を直接参照していたコードは、`[dependencies]` への追記が要る（`E30` の D2）。
- 依存パッケージの中の `export def` が、ホストの C シンボルとして出力されなくなる（`E30`）。
- オーファン規則（`E1016` `orphan_instance`）の対象が、全型クラス × パッケージ単位に広がる（`E30` の D3）。
- `tsuzuri check <入力> --target <TRIPLE>` が受理される。これまではコマンドラインのエラーだった（`E31` の「既存テストへの影響」）。

### 子チケットの間で受け渡すインターフェース

| 提供する側 | 受け取る側 | インターフェース |
| --- | --- | --- |
| E28 | E29・E30・E31 | `crate::tzlib::Archive`（`encode`・`decode`・`materialize_in_store`・`content_sha256`・`manifest`） |
| E29 | E30 | `IndexEntrySource`（`Git { git, rev }`／`Tzlib { url }`）、`LockEntry` の `format: 3` の読み書き、`.tzlib` を含む MVS の解決グラフ |
| E31 | E32 | `tsuzuri_diagnostics::target::TargetProfile`（`from_target`・`os`・`arch`・`family`・`matches_source_key`・`cache_key`）、`Project` の非アクティブな AST の `extern` の監査、ターゲット別の `package_summary` のキャッシュキー |

### コミット順から決まる追加の確認

D3 の順では、`E31`・`E32` を `E28`〜`E30` の上に実装します。子チケットが単独では書いていない組み合わせを、ここで決めます。どれも各子チケットの仕様の範囲で、新しい仕様ではありません。

- `E31` は、`AllTargets` と `excludes` の規則を `E28` の `src/tzlib.rs`（アーカイブの生成と `tzlib::decode`）に適用する（`E31` の仕様 3 の 4、設計 2。`E28` が先に入っているので、`E31` の着手条件の「`E28` が先にマージされている場合」に当たる）。
- `E31` は、同じ規則を `E29` が足す経路（URL とレジストリからの `.tzlib` の取得、`tsuzuri publish --tzlib`・`--tzlib-url` の `content_sha256` の照合）にも適用する。`E29` の仕様 2 は、この照合が `E31` の規則を含むことを前提にしている。
- `E31` は、`E30` が作る `(name, series)` のパッケージインスタンスごとに、そのインスタンスの `Tsuzuri.toml` の `[sources]` を評価する（`E31` の「ルートパッケージおよび全依存パッケージ」に、複数系列のインスタンスが含まれる）。
- `src/package_summary.rs` のキャッシュキーは、`E30` の系列の構成と `E31` のターゲットの両方を含める。`E30` が複数系列の同居するグラフで縮小解析をスキップする実装を選んだ場合は、そのスキップを `E31` の後も保つ（`E30` の「落とし穴」）。
- `E32` の `@cfg` のフィルタは、`E30` のパッケージインスタンスのモジュールにも、`E31` の `Selected(profile)` で集めたソースにも、同じ `TargetProfile` で適用する。

### `G64` の扱い（条件付きの子チケット）

`G64` は外部の出来事（次の発生か、150 回の完了）を待つ調査です。Wave の実装の量では決まらないので、このチケットの弱い依存にし、着手時と締めくくり時に次の 3 つの経路のどれかを選びます（D4）。

| 経路 | 条件（数え始めの run からの集計） | すること |
| --- | --- | --- |
| A. 回数で閉じる | `targets (darwin-arm64, tests-1)` の完了が 150 回を超え、signal による終了と、`tsuzuri` の子プロセスの理由の分からない失敗が 0 回 | `G64` の手順 4 のとおり、回数と結果を `G64` に記録して `done` にし、`_features/_completed/` へ移す。文書だけのコミットを、トレインの最初（着手時）か締めくくりのコミット（締めくくり時）に入れる |
| B. 発生した | signal による終了か、`tsuzuri` の子プロセスの理由の分からない失敗が 1 回以上ある | `G64` の手順 1〜3 を進める。原因が分かり、修正と回帰テストが Wave の中で作れる場合は、トレインの最初のコミットにする。修正がコンパイラの振る舞いを変える場合は、`G64` の「承認」の欄のとおり内容で判断し、単独の PR にする。原因が分からない場合は、読んだ内容を `G64` に記録して、経路 C に移る |
| C. まだ待つ | 150 回未満で、どちらも 0 回 | `G64` は `blocked` のままにする。締めくくり時にもう一度数え、条件を満たせば経路 A か B に移る。満たさなければ `G64` を Wave から外す（実装手順 7） |

- 数え始めの run は、終了ステータスと `tsuzuri` 本体の crash report を残す変更が `main` に入った最初の runである（PR #334）。run の番号は、着手時の再集計（実装手順 1）で求めて、`G64` の「判断」に書く。起票時は run 47522490691 から数えていたが、2026-12-11 の候補の 1 回（「`G64` の待ち条件の再集計」）の説明がつかないので改めた。
- 経路の判定では、範囲内の失敗した job をすべて読み、signal による終了でも、標準エラーが空の `tsuzuri` の失敗でもないことを確かめる。再実行した run は、attempt ごとのログ（`gh api repos/{owner}/{repo}/actions/jobs/<job id>/logs`）を読む。`gh run view --job <job id> --log-failed` は、最新の attempt のログを返す。
- `G64` の手順 1（次の発生の nextest の標準エラーと crash report を読む）は、Wave の着手を待たない。発生した時点で読み、`G64` に記録する。crash report は artifact `crash-reports-darwin-arm64-tests-1` にあり、artifact の保存期間を過ぎると読めなくなる。

## 設計

### レーン構成とコミット計画（G70）

- トレインのブランチ（例: `feat/wave5-packages-and-targets`）を 1 つのウォームワークツリーで運用し、`target/` の増分ビルドを使い続ける。レーンは 1 本で、並列にしない。
- コミットは最大 7 個になる。

  0. `G64`（経路 A か B の場合だけ）
  1. `E28`（`.tzlib` の出力・検証・ローカル参照）
  2. `E29`（`.tzlib` の URL 取得・レジストリ・MVS の統合）
  3. `E30`（系列別アイソレーション・直接依存スコープ・オーファン規則）
  4. `E31`（`[sources]` と `check`／`audit` の `--target`）
  5. `E32`（`@cfg(...)`）
  6. `PW05` の締めくくり（`docs/language.md`・`docs/architecture.md` の再合成、`_features/README.md`・`_features/GUIDE.md`・`_perfs/README.md` の更新、`PW05` の `_perfs/_completed/` への移動）

- `node scripts/repo-kb.mjs train` の最初の計画に出るのは、強い依存が満たされた `E28` と `E31` だけである。`E29`・`E30`・`E32` は強い依存（`E28`、`E29`、`E31`）の完了の後に選ばれるが、計画を作り直さず、同じレーンで上の順に続けて実装する（PW00 の PX06 と同じ扱い）。`--exclude` は使わない（外したチケットの影響ファイルがロックされ、同じファイルを変える子チケットまで外れる）。

```mermaid
graph LR
  PW04 --> E28
  PW04 --> E31
  E28 --> E29
  E28 --> E30
  E29 --> E30
  E28 -.-> E31
  E30 -.-> E31
  E31 --> E32
  E28 --> PW05
  E29 --> PW05
  E30 --> PW05
  E31 --> PW05
  E32 --> PW05
  G64 -.-> PW05
```

実線は強い依存、点線は弱い依存（Wave の中の順序と、`G64` の条件付きの扱い）です。`E29`・`E30`・`E32` も `PW04` に強く依存させていますが、図では省いています。

### コミット順の理由（D3）

- `E28` → `E29` → `E30` と `E31` → `E32` は強い依存で決まる。決める必要があるのは、`E31`・`E32` を `E29`・`E30` の前に置くか後に置くかである。
- 後に置く。`E31` の仕様は、適用先を「ルートパッケージおよび全依存パッケージ（`path`・`git`・レジストリ・`.tzlib`）」とし、`src/tzlib.rs`・`src/fetch.rs`・`tsuzuri publish` への適用を具体的に書いている。一方、`E29` と `E30` の仕様は `[sources]` と `@cfg` の扱いをほとんど書いていない（`E29` が `publish` の照合で `E31` の規則に触れるだけで、`E30` には記述がない）。`E31` を先に置くと、`E29`・`E30` の実装者が、チケットにない組み合わせを自分で決めることになる。
- この順は、GUIDE の決定の順（D-73 の 3 件、次に D-74 の 2 件）と、`_features/README.md` の「進め方」の順（`E28` → `E29` → `E30`、`E31` → `E32`）にも一致する。
- この順を `repo-kb train` の出力にも反映するため、`E31` の依存に弱い依存 `(E30)` を足す。

### CI

- トレインの PR の CI を起動するコミットに、`ci:full` ラベルを付ける（D5）。この Wave は、`AGENTS.md` の CI 節が `ci:full` の対象に挙げる変更を含む。改行コード（`E28` の CRLF の正規化）、子プロセス（`E29` の `curl`。Windows は `System32` の `curl.exe`）、パス（`E28` の `..` の拒否、`E29` の `file:///`、`E31` のディレクトリ名の大文字・小文字の一致とシンボリックリンク）、キャッシュ（`E31` のターゲット別のキャッシュキー、`E32` の `FRONTEND_FORMAT`）、複数のホスト（`E31`・`E32` のターゲット別の選択）である。
- レビューの間のコミットは `[skip ci]` で push し、レビューが収束してから `[skip ci]` のないコミットを 1 つ push する（`AGENTS.md` の CI 節）。マージは `gh pr merge <PR> --rebase`（または `--merge`）にし、子チケットのコミットを個別に `git bisect`・`git revert` できる履歴を保つ。

### 計測（D8）

- 起点のコンパイラは、`PW04-after` を測った `target/perf/PW04-compiler/tsuzuri` にする。トレインの起点の `main` に、それより後のコンパイラの変更がある場合は、起点の `main` のリリースビルドを `target/perf/PW05-base/tsuzuri` に保存して使う（Wave の順序の規則。`_perfs/README.md` の第6フェーズ）。
- IR の一致: `examples/` と `benchmarks/algorithm/*/tsuzuri`・`benchmarks/algorithm/*/tsuzuri_fp` を、起点のコンパイラと Wave の後のコンパイラの両方で `tsuzuri build <入力> --emit llvm -o <出力>.ll` し、出力を比べる。差が出た場合は、コンパイラの版の文字列など Wave と関係のない行かどうかを確かめてから、S2 を判定する。
- ビルド時間: 同じ計測機で、ほかのビルドとテストを止めて、`node benchmarks/run-build.mjs <起点のコンパイラ> --languages tsuzuri --out target/perf/PW05-before` と `node benchmarks/run-build.mjs target/release/tsuzuri --languages tsuzuri --out target/perf/PW05-after` を続けて実行する。`node benchmarks/metrics.mjs report target/perf/PW05-after --baseline target/perf/PW05-before` の表を完了の記録に添える。
- 公開しているベンチマークの値（`benchmarks/results.md`・`docs/benchmarks.md`）は更新しない。この Wave は実行速度・メモリ・サイズ・ビルド時間の向上を主張しない。

## 実装手順

1. **`G64` の再集計**: 「`G64` の待ち条件の再集計」と同じ数え方で、数え始めの run（「`G64` の扱い」）からの `targets (darwin-arm64, tests-1)` の完了の回数と、失敗した job のログを確かめ、経路 A〜C を選ぶ。結果（日付、run の範囲、完了・成功・失敗の回数、signal による終了と `tsuzuri` の子プロセスの理由の分からない失敗の回数）を `G64` の「判断」に追記する。
2. **トレインの準備**: 最新の `origin/main` からトレインのブランチを作り、起点のコンパイラを決める（「計測」）。`node scripts/repo-kb.mjs train --limit 6 --lanes 1` で、`E28` と `E31` が選ばれることを確かめる。
3. **`G64`（経路 A か B の場合）**: 経路 A は、`G64` を `done` にして `_features/_completed/` へ移すコミットを作る。経路 B は、`G64` の手順 1〜3 を進め、修正と回帰テストをコミットする。
4. **`E28` → `E29` → `E30` → `E31` → `E32`**: 順に、各チケットの「実装手順」のとおり実装する。
   - 各コミットで、そのチケットの T0・T1（対象の Rust テスト、`node tests/packages.mjs target/debug/tsuzuri`、チケットが指定する Native／`wasm32` の `-O0`／`-O3`）を通す。
   - 各コミットで、チケットを `_features/_completed/` へ移し、状態を `done` にして、受け入れ条件にチェックを付ける。移したチケットへのリンクのうち、共有ホットスポットでないファイルにあるもの（ほかの子チケットとこのチケット）を同じコミットで直す。
   - 各コミットでは、章のソース（`docs/language/*.md`・`docs/architecture/*.md`）と `README.md` だけを編集する。`<!-- generated:diagnostic-kinds -->` のブロックは手で編集しない（締めくくりで `gen-docs` が作る）。
   - `E31` と `E32` は、「コミット順から決まる追加の確認」の項目をテストにする。
5. **T2 の検証**: 5 個のコミットがそろったら、「テスト計画」の Wave 5 の統合検証を実行する。
6. **独立レビュー**: PR の前に、`E28`・`E29`（細工された `.tzlib`、URL、SHA-256 の照合、ストアへの展開）と `E30`（名前解決のスコープ、型クラスのコヒーレンス、シンボルの分離）を、実装者と別のレビュアーに、差分を渡してレビューさせる。指摘と対応を完了の記録に書く。
7. **締めくくりのコミット**:
   - `node scripts/gen-docs.mjs` で `docs/language.md`・`docs/architecture.md` と、章の中の生成ブロックを作り直す。
   - `_features/README.md`（`E28`〜`E32`・`G64` の行、2 つの「追加チケット」の節のリンクと状態）、`_features/GUIDE.md`（D-73・D-74 のリンクと、D-55 の識別子の表）、`_perfs/README.md`（`PW05` の行と第8フェーズ）を更新する。
   - `G64` をもう一度数え、経路 A か B に移れるなら移る。移れなければ、`G64` の「親」「後続」の欄から `PW05` を外し、このチケットの依存と子チケットの表から `G64` を外して、その時点の回数と、外した理由を完了の記録に書く。
   - 「計測」の IR の一致とビルド時間の比較を実行し、結果を完了の記録に書く。
   - このチケットに完了の記録を追記し、`_perfs/_completed/` へ移す。
8. **PR**: `TSUZURI_BIN=target/release/tsuzuri node scripts/check-pr-ready.mjs` を通し、`[skip ci]` で PR を作る。レビューが収束したら、`ci:full` ラベルを付けて CI を起動し、すべて通ってから `--rebase` でマージする。
9. **`Tsuzuri-Reference` の同期**: 「ドキュメント」の表のページを更新し、`TSUZURI_BIN=<tsuzuri> TSUZURI_REPO=<Tsuzuri> node scripts/check-docs.mjs <変更したページ>` で確かめる。

## テスト計画

- **各子チケットのテスト**: 各子チケットの「テスト計画」の項目をすべて実施する。`E30` は「既存テストへの影響」の 2 ケース（`registry_rejects_incompatible_and_missing_versions` の先頭 2 ケース）だけ、`E31` は `src/main.rs` の `check --target` の 1 か所だけ、既存のテストの期待値を更新する。ほかの既存のテストの期待値は変えない。
- **Wave 5 の統合検証（T2）**:
  - `cargo fmt --all -- --check`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `node scripts/slot.mjs -- cargo nextest run --locked --workspace`
  - `cargo build` の後、`node tests/packages.mjs target/debug/tsuzuri`
  - `node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`
  - `TSUZURI_BIN=target/release/tsuzuri node scripts/check-pr-ready.mjs`
- **機能を組み合わせた確認**（「コミット順から決まる追加の確認」。`E31`・`E32` のテストに入れる）:
  - `[sources]` に `excludes` と OS 別のディレクトリを持つパッケージを `.tzlib` にし、ローカルディレクトリ・Git 依存・`.tzlib` の 3 つで `content_sha256` が一致する。
  - 上の `.tzlib` を、`path` 依存と、`file:///` の `tzlib` URL 依存の両方で参照し、`tsuzuri check --target aarch64-apple-darwin` と `tsuzuri check --target x86_64-pc-windows-msvc` が、それぞれの OS のディレクトリだけを検査する。
  - `common 1.x` と `common 2.x` が同居するグラフで、両方のインスタンスが `[sources]` と `@cfg` を持つとき、`--target` を変えた 2 回の `check` が互いのキャッシュを使わず、どちらも正しい結果を返す。
- **不変性の確認**: 「計測」の IR の一致と、ビルド時間の before／after の比較。
- **CI**: `ci.yml` と、`ci:full` による `targets.yml`・`windows.yml`・`vscode.yml`（5 つのホストと WebAssembly）。

## ドキュメント

- 各子チケットが変える章のソースを、締めくくりのコミットで `docs/language.md`・`docs/architecture.md` に再合成する（`node scripts/gen-docs.mjs`）。対象の章は、`docs/language/01-overview-and-declarations.md`、`docs/language/07-diagnostics.md`、`docs/architecture/02-build-cache-and-platform.md`、`docs/architecture/03-frontend-and-types.md` である。
- `README.md`（`--emit` の説明、CLI の概要）は、各子チケットのコミットで更新する。
- `_features/README.md`・`_features/GUIDE.md`・[_perfs/README.md](../README.md) を、締めくくりのコミットで更新する。
- `Tsuzuri-Reference` の対象ページは、各子チケットの「ドキュメント」にある。まとめると次のとおり。実装の際に、機能名・診断 kind・CLI のフラグで全ページを検索して、ほかに記述が要るページがないかを確かめる。

  | 子チケット | ページ |
  | --- | --- |
  | E28 | `docs/modules/packages.md`、`docs/compiler/options.md`、`docs/compiler/cli.md`、`docs/compiler/diagnostics.md` |
  | E29 | `docs/modules/packages.md`、`docs/compiler/cli.md`、`docs/compiler/options.md` |
  | E30 | `docs/modules/packages.md`、`docs/modules/imports-and-visibility.md`、`docs/types/type-classes.md`、`docs/compiler/diagnostics.md` |
  | E31 | `docs/modules/packages.md`、`docs/compiler/cli.md`、`docs/compiler/options.md`、`docs/compiler/platforms.md`、`docs/compiler/directives.md`、`docs/compiler/diagnostics.md` |
  | E32 | `docs/expressions/contracts-and-attributes.md`、`docs/compiler/directives.md`、`docs/compiler/diagnostics.md` |

## 受け入れ条件

- [x] `E28`・`E29`・`E30`・`E31`・`E32` が完了し、それぞれの受け入れ条件を満たして、`_features/_completed/` に移っている。外したチケットがある場合は、理由と状態（`blocked` と再開の条件）を書いている。
- [x] `G64` が、経路 A か B で閉じているか、Wave から外した理由とその時点の回数が完了の記録にある。
- [x] この Wave の機能を使わない既存プロジェクトの生成 LLVM IR が、Wave の前後でバイト一致している。`Tsuzuri.lock` の `format: 1`／`2` の出力が変わっていない。
- [x] `benchmarks/run-build.mjs` の before／after の比較で、ビルド時間が計測の揺らぎの幅を超えて遅くなっていない。
- [x] T2 の検証と `node scripts/check-pr-ready.mjs` が通り、`ci.yml` と `ci:full`（5 つのホストと WebAssembly）がすべて通っている。（CI は、トレインを CI が通ってからマージする前提で付けた。PW04 と同じ扱い）
- [x] `docs/language.md`・`docs/architecture.md`・`README.md`・`_features/README.md`・`_features/GUIDE.md`・`_perfs/README.md`・`Tsuzuri-Reference` が同期していて、「この Wave で変わる既存の振る舞い」の 4 点が文書にある。

## 落とし穴

- **`Tsuzuri-Reference` の同期の漏れ**: 複数のチケットを 1 つの PR にまとめると、チケットごとの Reference の更新が抜けやすい。子チケットごとに、機能名・診断 kind・CLI のフラグ（`--emit tzlib`、`--tzlib-url`、`TSUZURI_CURL`、`[sources]`、`--target`、`@cfg` など）で Reference の全ページを検索する。
- **新しいテストファイルの登録**: Rust の統合テストは `tests/suite_*.rs` が `#[path]` で取り込む（`tests/packages.rs` は `tests/suite_tooling.rs`）。`E32` の `tests/cfg_attribute.rs` は、`suite_*.rs` のどれかに登録しないと実行されない。`cargo nextest run` の出力で、足したテストの件数を確かめる。
- **プラットフォームに依存する検査**: `E28` の CRLF の正規化、`E29` の `file:///` の URL と Windows のドライブ文字、`E31` の大文字・小文字の一致（macOS と Windows のファイルシステムは既定で大文字・小文字を区別しない）は、開発機と違う結果になりやすい。CI を起動する前に、テストがホストごとの期待値を持っているかを確かめる。CI でだけ失敗するトラップは原因を読み取りにくいので、Windows でだけ動く経路には段階ごとの出力を入れておく。
- **キャッシュキーの組み合わせ**: `E30`（系列の構成）と `E31`（ターゲット）は、どちらも `src/package_summary.rs` のキーを変える。後から入る `E31` が `E30` のキーを上書きすると、複数系列のグラフで古い要約を使う。両方を含むことを「機能を組み合わせた確認」の 3 番目のテストで確かめる。
- **`FRONTEND_FORMAT`**: `E32` は `src/syntax_codec.rs` の AST の符号化を変える。`FRONTEND_FORMAT` を上げないと、古い構文キャッシュを新しい形式として読む。
- **外したコミットの影響**: S3 でコミットを外すと、後ろのコミットが同じファイル（`src/package.rs` など）で衝突する。衝突を解いた後は、対象のテストだけでなく T2 をやり直す。
- **生成ブロック**: 診断 kind を足したコミットで `docs/language/07-diagnostics.md` の生成ブロックを手で直すと、締めくくりの `gen-docs` の出力と食い違う。

## 対象外

- 完了済みの Wave 0〜3 と、Wave 4（`PW04` と、子チケット `PR55`〜`PR60`・`PM28`・`PM29`）の施策。
- 性能の向上を目的にした変更と、公開しているベンチマークの値の更新。
- 各子チケットの「対象外」に書かれた項目（ソースコードの難読化・暗号化、事前ネイティブオブジェクトの同梱、`pub use` による再エクスポート、`namespace`・式・フィールド単位の `@cfg` など）。
- `G57` が足した CI の手順の変更（`G64` の「対象外」）。

## 決定事項

- **D1**: Wave 4 の対象外で未完了のまま残る 6 件（`E28`〜`E32`・`G64`）を Wave 5 として束ねる。`E28`〜`E32` は 1 本のバッチトレイン PR（G70。1 チケット 1 コミットと締めくくりの 1 コミット）で実装し、`--rebase` でマージする。
- **D2**: 親チケットは `_perfs/` に `PW05` として置く。Wave の親の ID は `PW` で `_perfs/` にあり、`_features/` の子チケットを束ねた前例（PW00・PW01）がある。`E28`〜`E32` は `PW04` に強く依存させる。理由は 2 つある。`E30` と `E32` が Wave 4 の子チケットと同じファイルを変える（「Wave 4 とのファイルの重なり」）。依存にしないと、Wave 4 のトレインの計画に `E28` と `E31` が出る（2026-12-17 の `repo-kb train` で確認した）。
- **D3**: コミット順は `E28` → `E29` → `E30` → `E31` → `E32` にする。理由は「コミット順の理由」にある。`E31` の依存に弱い依存 `(E30)` を足す。
- **D4**: `G64` は条件付きの子チケットにし、このチケットの弱い依存にする。`G64` は `PW04` に依存させない（待っているのは CI の回数と発生で、コードの衝突ではない。状態が `blocked` なので、`repo-kb train` は選ばない）。着手時と締めくくり時に経路 A〜C を選び、どちらの時点でも条件を満たさなければ Wave から外す。`G64` の手順 1 は Wave を待たない。2026-12-17 に、150 回の数え始めを、記録の手順を広げた run に改めた（2026-12-11 の候補の 1 回の説明がつかないため。利用者の承認）。
- **D5**: トレインの PR の CI には `ci:full` ラベルを付ける。理由は「CI」にある。
- **D6**: 共有ホットスポット（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_features/GUIDE.md`・`_perfs/README.md`）の更新は、締めくくりのコミットにまとめる。レーンは 1 本だが、Wave 4 までと同じ運用にして、子チケットのコミットを外すときの衝突を減らす。このため、各子チケットの受け入れ条件にある `node scripts/check-pr-ready.mjs` と `node scripts/gen-docs.mjs --check` は、締めくくりのコミットの後のトレインの先頭で 1 回判定する。`Tsuzuri-Reference` の同期は、Wave の完了に合わせる。
- **D7**: `E31` と `E32` は、起票時には「テスト計画」の節で終わっていた。2026-12-17 に、利用者の指示で、2 件に「ドキュメント」「決定事項」「受け入れ条件」「落とし穴」「対象外」の節を足した。内容は GUIDE D-74 と 2 件の既存の節をもとにしていて、新しい仕様は足していない。2 件の完了は、ほかの子チケットと同じく、チケットの受け入れ条件で判定する。
- **D8**: この Wave は性能の向上を主張しない。既存プロジェクトの IR の一致と、ビルド時間が遅くならないことだけを確かめ、公開しているベンチマークの値は更新しない。

## 完了の記録（2026-12-18）

### トレインの構成

- 子チケット 5 件（`E28`〜`E32`）は完了し、`_features/_completed/` に移した。
- レーンは 1 本で、`origin/main` の `f934cba6` の上に、`E28` → `E29` → `E30` → `E31` → `E32` の順に 1 チケット 1 コミットで積んだ。その上に、このチケットの締めくくりのコミットと、Wave 9 の起票のコミットを置いた（D1・D3）。
- 前半の 3 件（`E28`〜`E30`）は、マージしない中間 PR #338 で Copilot のレビューを受けた。
- `G64` は経路 C で Wave から外した（下の「`G64`」）。

### 独立レビュー（実装手順 6）

実装手順 6 が求める `E28`〜`E30` と、同じ形で受けた `E31`・`E32` の各コミットを、実装者と別のレビュアーが差分を読んでレビューした。指摘は合計 38 件で、対応とテストは各チケットの「レビュー指摘への対応」にある。

| チケット | 指摘 | 対応 | 後続のチケット |
| --- | --- | --- | --- |
| E28 | 8 件 | 8 件とも直した（出力による依存の `.tzlib` の上書き、ストアの修復とほかのプロセスの読み込みの競合、ストアの有無で変わるパッケージの同一性、展開したファイルの検証、パスの規則など） | – |
| E29 | 8 件 | 不具合とリスクの 4 件（curl が URL の `[1-3]` を展開する、Windows のドライブのない `file:///`、ホストだけの URL、読めない `file:///` の診断）を直し、テストの不足 2 件を埋め、文書の誤り 2 件を直した。文書の誤りの 1 件（取得の 64 MiB の上限が curl の版に依存する）は、コードで直す作業を後続に回した | [GA41](../../_features/_completed/GA41-tzlib-download-limit-depends-on-curl-and-fetch-has-no-time-limit.md) |
| E30 | 6 件 | 6 件とも直した（依存パッケージが `dyn <組み込みクラス>` を書くと `E1016` になる不具合、2 つの系列の診断に出る内部のセグメント、曖昧な名前の案内、依存の `namespace` を隠すルートのディレクトリ、キーの順で変わる結果、文とテスト）。直す途中で見つけた同じ原因の `overlapping instance for` も直した。実装者が判断を仰いだ 2 点は、委任で決定した（下の判断 A・B） | [E35](../../_features/_completed/E35-dependency-orphan-rule-when-packaging.md)、[PB52](PB52-reduced-analysis-root-name-rule-under-package-scope.md) |
| E31 | 8 件 | 7 件に対応した（不具合 2 件、リスク 3 件、軽微 1 件、文書 1 件）。性能の 1 件（`watch` が走査のたびにマニフェストを読む）は変えなかった | [GA38](../../_features/_completed/GA38-fmt-and-package-hash-walks-ignore-nested-package-roots.md)、[GA43](../../_features/_completed/GA43-build-and-test-for-another-target-rewrite-the-knowledge-graph.md)、[GA39](../../_features/_completed/GA39-watch-ignores-tzlib-inputs-and-reads-every-manifest-at-each-scan.md) |
| E32 | 8 件 | 7 件を直した（`test --doc`・`prove`・`kg diagram transitions` が除いた宣言を読む、`def rec` の組の `@cfg` が途中の `fn` で失われる、active pattern の内部の名前、キャッシュを分ける判定、`W1010` の文）。`os = $"macos"` を受け付けることは、文書に書いて残した | [E37](../../_features/_completed/E37-cfg-residuals-duplicate-notes-hints-and-declaration-order.md)（「残した課題」）、[GA43](../../_features/_completed/GA43-build-and-test-for-another-target-rewrite-the-knowledge-graph.md)（統合で見つけた `E2009` の理由と `test --affected` の比較） |

- 後続のチケット: 実装・レビュー・統合で残した問題と、Wave 5 より前からある問題は、Wave 9 の親チケット [PW09](PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md) の子チケット 15 件にした。
  - `E28`・`E29` の残り: [GA39](../../_features/_completed/GA39-watch-ignores-tzlib-inputs-and-reads-every-manifest-at-each-scan.md)（`.tzlib` の監視。`E31` の `watch` のマニフェストの読み直しも含む）、[GA40](../../_features/_completed/GA40-standalone-tzlib-cannot-get-a-lockfile-and-input-messages.md)（版の要求を持つ `.tzlib` の lockfile と、入力の文）、[GA41](../../_features/_completed/GA41-tzlib-download-limit-depends-on-curl-and-fetch-has-no-time-limit.md)（取得の大きさと時間の上限）。
  - `E30` の残り: [E33](../../_features/_completed/E33-isolate-packages-whose-source-namespaces-collide.md)・[E34](../../_features/_completed/E34-registry-index-entry-with-several-series-of-one-package.md)（Copilot の 1 回目）、[E35](../../_features/_completed/E35-dependency-orphan-rule-when-packaging.md)（判断 B）、[PB52](PB52-reduced-analysis-root-name-rule-under-package-scope.md)（判断 A の後の縮小解析の判定）、[E36](../../_features/_completed/E36-diagnostics-and-editor-for-names-out-of-package-scope.md)（範囲の外の名前の診断と言語サーバー）、[GA42](../../_features/_completed/GA42-tool-outputs-show-instance-segments-of-coexisting-series.md)（ツールの出力に出る系列のセグメント。`E29` の `.tzlib` の版のメッセージも含む）。
  - `E31`・`E32` の残り: [GA38](../../_features/_completed/GA38-fmt-and-package-hash-walks-ignore-nested-package-roots.md)（`fmt` とハッシュの走査）、[GA43](../../_features/_completed/GA43-build-and-test-for-another-target-rewrite-the-knowledge-graph.md)（ほかのターゲットの知識グラフ）、[E37](../../_features/_completed/E37-cfg-residuals-duplicate-notes-hints-and-declaration-order.md)（`@cfg` の残り）、[E38](../../_features/_completed/E38-api-diff-and-doc-read-only-the-host-target.md)（`api-diff` と `doc` がこのマシンのターゲットの宣言だけを読む。トレインの統合のレビューの指摘）。
  - Wave 5 より前からある問題（実装中に見つけた）: [GA36](../../_features/_completed/GA36-watch-runs-twice-for-a-manifest-project-given-by-a-relative-path.md)（`watch` の 2 回目の実行）、[GA37](../../_features/_completed/GA37-check-audit-and-fix-refuse-a-library-directory-without-main.md)（`Main.tz` のないライブラリのディレクトリ）。

**Copilot のレビュー（中間 PR #338、`E28`〜`E30`）**: 3 回で 11 件の指摘を受け、すべてのスレッドに返信して解決済みにした。

| 回 | 指摘 | 対応 |
| --- | --- | --- |
| 1 回目 | 5 件（E28 2 件、E30 3 件） | 4 件を直した。ソースの `namespace` 宣言が同じ名前空間を作る 2 つの系列の分離は直さず、[E33](../../_features/_completed/E33-isolate-packages-whose-source-namespaces-collide.md) にした。名前を変えた依存を持つパッケージの `publish` は直し、同じパッケージの 2 つの系列を要求するパッケージの `publish` は `E1011` で拒否した。index の項目に複数の系列を書ける形は [E34](../../_features/_completed/E34-registry-index-entry-with-several-series-of-one-package.md) にした |
| 2 回目 | 3 件（E28 2 件、E30 1 件） | 3 件とも直した（`kg build --force` が依存の `.tzlib` を消す、内容が同じ `.tzlib` のコピーの path 依存の違い、`api-diff --effective` が 2 つの系列を区別しない） |
| 3 回目 | 3 件（E28 2 件、E30 1 件） | 3 件とも直した（シンボリックリンクを通る path の比較、比較で読んだ `.tzlib` の出力保護、使わない 2 つ目の系列で変わる `api-diff --effective` の比較）。4 回目のレビューは求めず、CI の前に直した |

**Copilot のレビュー（PR #339、`E31`・`E32`）**: 1 回目で 6 件の指摘を受け、6 件とも直した（`E31` の 4 件: `[sources]` の検査が項目の数の 2 乗の比較をする、`fmt` が `..` を含む path 依存のファイルを整形する、git の commit の `[sources]` の場所のファイルとシンボリックリンク、ターゲットを交互に変えた検査がパックを書き換える。`E32` の 2 件: 除いた `extern category` のクラスの実行時の名前、active pattern のケースの span）。2 回目の 3 件も直した（`E31` の 2 件: `[sources]` の検査がディレクトリの一覧を項目の部分ごとに読み直す、ほかのターゲットのソースだけのパッケージの `test --doc` が std の例を扱う。`E32` の 1 件: 修飾した名前で別のモジュールのクラスを拡張するカテゴリーの実行時の名前）。3 回目の 5 件も直した（`E31` の 3 件: `excludes` に書いたソースの名前のシンボリックリンクを走査と git の選択が除かない、git の commit の名前の大文字・小文字の照合が tree を何度も調べる。`E32` の 2 件: 名前空間のあるモジュールのクラスを拡張するカテゴリー、言語サーバーが `@cfg` の下の `using` を読まない）。4 回目のレビューは求めず、CI の前に直した。対応とテストは、各チケットの「Copilot のレビュー（PR #339）」にある。

**CI（PR #339）**: Windows の 2 つのホストで `E28` の 2 つのテストが失敗した。どちらもテストの前提の誤り（`watch` のテストが渡したルートの綴りと、`audit` の場所の区切り文字）で、`E28` のコミットでテストを直した（[E28](../../_features/_completed/E28-tzlib-portable-package-archive.md) の「CI（PR #339）で直したこと」）。

**統合の作業で見つけた不具合（2 件）**:

- `E31`: `E28` の `Project::input_files`（出力が置き換えてはいけないファイル）が、ほかのターゲットのソース（`Project::inactive`）を含んでいなかった。ほかのターゲットのソースのハードリンクへの `build -o` が止まらず、そのソースを含むディレクトリを `doc -o` が置き換えると、ソースが消えた。`input_files` にほかのターゲットのソースを含めて直した（テスト `packages::outputs_leave_the_sources_of_other_targets_alone`）。
- `E32`: `@cfg` を使うプロジェクトで、知識グラフが新しいかどうかの判定（`kg::input::source_hash`）がターゲットを含まず、ほかのターゲットで書いたグラフを、このマシンの `kg` のコマンドが使った。`Project::cache_target` が `Some` のとき、ターゲットをハッシュに加えて直した（テスト `cfg_attribute::a_graph_written_for_another_target_is_rebuilt_for_this_machine`）。

**統合したトレインの独立したレビュー（2026-12-18）**: チケットごとのレビューと Copilot の 3 回のレビューの後で、統合したトレインを、実装者と別のレビュアーがレビューした。見たのは 5 件のチケットの組み合わせである（「コミット順から決まる追加の確認」の 5 項目、テスト計画の「機能を組み合わせた確認」の 3 項目、キャッシュと鮮度の判定、出力からの入力の保護、`E30` と `E32` をまたぐ名前と同一性、決定性）。マージを止める不具合はなかった。

| 指摘 | 直したコミット | 対応 |
| --- | --- | --- |
| D1. ソースがすべてほかのターゲットのディレクトリにあるパッケージは、ホストがそのどのターゲットでもないとき、`.tzlib` にできず、公開できず、その `.tzlib` も読めなかった（`E2000`。`input directory has no .tz, .tt, or .tc sources`）。すべてのターゲットのソースを読むコマンドの結果が、ホストで変わっていた | E31 | 直した（テスト `packages::a_package_with_sources_for_other_targets_only_is_packed_on_every_machine`） |
| D2. `watch` が、ほかのターゲットのソースを監視しなかった | E31 | 直した（テスト `watch::tests::a_source_of_another_target_is_watched`） |
| D2b. `watch build <ライブラリ> --emit tzlib` が 1 回しか実行されなかった | E28 | 直した（`tests/watch.mjs` の 7c） |
| N1. `.tzlib` の読み込みが `[sources]` の項目を全体で調べ、ストアは部分ごとに調べていた。手作りのアーカイブが、path 依存としては読み込めるのに、`fetch` の後は失敗した | E31 | 直した（テスト `tzlib::tests::sources_entries_are_checked_part_by_part`） |
| 言語仕様の `api-diff` の節が、このマシンのターゲットだけを読むことの結果を書いていなかった | E31 | 文書に書いた。`api-diff` は `doc` と同じくこのマシンのターゲットだけを読むので、ほかのターゲットの宣言やディレクトリだけの変更は報告されず、終了コードは 0 のままである。`--target` は [E38](../../_features/_completed/E38-api-diff-and-doc-read-only-the-host-target.md) で足す |
| R1. パッケージの順序が変わり、`[native]` のリンクの順序が変わる | – | 取り下げた。起点のコンパイラも名前空間の順にパッケージを並べていて、Wave 5 の機能を使わないプロジェクトでは、順序と最初の読み込みのエラーが同じである |

- 直した 4 件のテストは、直す前のコードで失敗することを確かめた。
- テスト計画の「機能を組み合わせた確認」の 3 番目（2 つの系列が、どちらも `[sources]` と `@cfg` を持つ）: 結果の正しさは、`package_summary::package_instances_filter_their_cfg_declarations_for_each_target` と、`E31` の `package_instances_select_their_own_sources_for_each_target` が確かめる。キャッシュについての検査は、このテストでは失敗しえない。2 つの系列を持つグラフは、依存パッケージの要約を使わない（`E30` のスキップ）ためである。キャッシュを取り違えないことは作りで成り立ち（`dependency_key` がターゲットと各入力の `PackageScope` をハッシュに入れる）、1 つの軸ずつのテストが確かめる。

### 既存テストの期待値の変更

テスト計画が認めたのは、`E30` の `registry_rejects_incompatible_and_missing_versions` の先頭 2 ケースと、`E31` の `src/main.rs` の `check --target` の 1 か所である。この 2 つは計画どおりに変えた（`E30` は、共存を実行結果でも確かめるために、同じテストの `beta`・`eta` のソースも変えた）。ほかに変えた期待値は次のとおりである。

| チケット | テスト | 理由 | 判断 |
| --- | --- | --- | --- |
| E28 | `src/main.rs` の単体テストと `tests/bindings.mjs`（`--emit` の値の一覧の文字列。1 か所ずつ） | 一覧に `tzlib` が増えた | 委任で決定 |
| E29 | `tests/packages.rs` の `lock_rejects_invalid_files` の 1 ケース | `format: 3` が有効になったので、拒否する例を `"format": 4`（`format must be 1, 2, or 3`）にした | チケットの「既存テストへの影響」を直した |
| E29 | `tests/packages.rs` の `manifest_rejects_invalid_git_dependencies` の 1 ケース | 依存の形に `tzlib` が増え、文が `expected a path, git, version, or tzlib dependency` になった | 同上 |
| E30 | `tests/capabilities.rs` の `a_dependency_key_after_native_must_be_capabilities`、`src/package.rs` の `parses_the_native_opt_in_of_a_dependency` | path 依存のキーを並べる文に `namespace` が加わった | 文に合わせた変更（チケットの「既存テストへの影響」） |
| E30 | `tests/package_summary.rs` の `a_graph_with_a_dependency_that_reaches_the_root_uses_reduced_analysis` | 依存パッケージがルートのモジュールを名指ししていた。D2 では名指しできないので、ルートのコードに届く経路を型クラスのインスタンスに変えた | 委任で決定（判断 A） |
| E30 | `tests/api_diff.rs` の `effective_path_dependencies_resolve_without_becoming_root_api` | `api-diff --effective` が依存パッケージの型を版の互換の範囲で区別するようになった。テストの目的を保つため、`shapes-new` の版を `0.2.0` から同じ範囲の `0.1.1` にした | 委任で決定（Copilot の 3 回目への対応） |
| E31 | `src/package.rs` の `rejects_malformed_native_link_section`・`rejects_malformed_capabilities`、`tests/packages.rs` の `manifest_accepts_registry_dependencies_and_index` | 節の順序の文が受け付ける節を並べ、`[sources]` が加わった | 文に合わせた変更（チケットの「既存テストへの影響」） |
| E32 | `syntax_codec::tests::pins_encoding_format` | 符号に `Program::cfg_attributes` の長さの 1 byte が加わった。`FRONTEND_FORMAT` と一緒に更新する決まりの固定値である | 委任で決定 |

型と引数の変更に合わせた書き方の変更（期待する値は同じ）は、各チケットの「既存テストへの影響」にある（`E29` の `LockEntry`・`IndexEntry`、`E30` の `LockKey`・`ModuleInput::scope`、`E31` の `AuditArguments`・`Project` のリテラルと呼び出し）。

### 委任で決定した判断

理由は各チケットの「チケットが決めていなかった点の判断」「チケットから外れた判断」「決定事項」「レビュー指摘への対応」にある。

- E28: ソースのパスをモジュールのパスに限り、件数・大きさ・パス・ディレクトリの数の上限の超過をすべて `E1017` にした。
- E28: マニフェストの path 依存の `\`・`:` と、`\n` の続かない `\r` を `E2007` で拒否する。
- E28: `.tzlib` の git 依存を `E1011`、`[native]` を `E2000` で拒否する。
- E28: ストアの展開先が壊れていれば `.tzlib` の内容で置き換え、ストアを使えなければメモリの上で読む。
- E28: 内容が同じ `.tzlib` は 1 つのパッケージにし、path 依存が違うコピーは `E1011`（`conflicting_dependency_source`）にする。
- E28: `build`・`run`・`test`・`bench` に `.tzlib` を渡すと `E2000`（`input_extension_invalid`）にする。
- E29: kind `invalid_tzlib_dependency`（`E0002`）と `invalid_publish_tzlib_url`（`E2000`）を足した。
- E29: `.tzlib` は URL の依存を持てる。URL で読んだ `.tzlib` の path・git 依存は `E1011` にする。
- E29: 入力の `.tzlib` は、同じディレクトリの `Tsuzuri.lock` を使う。
- E29: ルートが `.tzlib` で名指ししたパッケージは、registry の index に問い合わせない。
- E29: curl に `--globoff` を渡し、利用者の `.curlrc` は無効にしない。
- E29: `guide/language.md` は変えない（上限 8,500 字に対して 8,489 字で、足す余地がない）。
- E30（判断 A）: 依存パッケージがルートのモジュールを名指しできない規則を保ち、既存テスト 1 件を型クラスのインスタンスで届く形に書き換えた。
- E30（判断 B）: 依存パッケージのインスタンスの規則をルートには適用しない。パッケージを作る時点での適用は [E35](../../_features/_completed/E35-dependency-orphan-rule-when-packaging.md) にした。
- E30: パッケージ名と系列で区別できない 2 つのパッケージは、従来どおり `E1011`（`ambiguous_package_root`）で拒否する。
- E30: 複数の系列が同居するグラフでは縮小解析を使わない（`SUMMARY_FORMAT` は 5）。
- E30: 診断の型名に付ける `(package <名前> <版>)` は、名前空間を別のパッケージと共有するパッケージの型だけに付ける。
- E30: 同じパッケージの 2 つの系列を要求するパッケージの `publish` は、`E1011`（`incompatible_dependency_versions`）で拒否する。
- E30: `api-diff --effective` は、依存パッケージの型をパッケージ名と版の互換の範囲で区別する。
- E31（D6）: 解析のキャッシュのキーにターゲットを入れるのは、ソースがターゲットで変わるプロジェクトだけにする。
- E31（D7）: `fmt <directory>` がすべてのターゲットのソースを整形するのは、`[sources]` のあるディレクトリだけにする。
- E31（D8）: 読み込みは常にすべてのターゲットのソースを走査し、ほかのターゲットのソースも読んで保持する。
- E31（D9）: ストアのパッケージでは、`[sources]` のディレクトリがなくてもエラーにしない。
- E31（D10）: `audit` は、ほかのターゲットのソースの `extern` を、使われるものとして扱う。
- E31: ソースがターゲットで変わるプロジェクトでは、ホストと違うターゲットの `check` は知識グラフを書かない（`--kg` のときは書く）。
- E32（D4・D5）: `@cfg` を付けられる `def` は本体を続けて書いたものに限り、`def rec` の組の `and` は組の最初の宣言の `@cfg` を引き継ぐ。
- E32（D6）: 解析のキャッシュは、`[sources]` にターゲットのキーを持つプロジェクトに加えて、利用者のソースの本文に語の `cfg` があるプロジェクトでも、ターゲットごとに分ける（レビューで、部分文字列から語の判定に直した）。
- E32（D7〜D10）: `audit` は `@cfg` で除いた `extern` を E31 と同じ報告にし、`W1010` の文だけを分ける。`filter_cfg` は宣言を複製せず、`cfg_attributes` は宣言を列と添字で指し、`fmt` は `@cfg(...)` を `@link(...)` と同じ規則で整形する。
- E32: `{...}` を含まない `$"…"` は普通の文字列なので、`@cfg` の値として受け付け、文書に書いた。
- E32: 知識グラフの判定がターゲットを含まない不具合（統合で見つけた）を、E32 で直した。

### 変えていないことの確認（D8）

- **LLVM IR**: この Wave の機能を使わない既存の入力 250 件（`examples/`・`benchmarks/algorithm/`・`tests/fixtures/` の `Main.tz` を持つディレクトリ）を、起点のコンパイラとトレインのリリースビルド（SHA-256 `8144d5f8…`）の両方で `tsuzuri build <入力> --emit llvm` し、IR・終了状態・標準出力・標準エラーを比べた。違いは 0 件だった。245 件はビルドが成功し、5 件は両方のコンパイラで同じ診断で失敗する。
  - 起点のコンパイラは `target/perf/PW05-base/tsuzuri`（`main` の `97017e1f` のコンパイラのリリースビルド。SHA-256 `1f071187…`。`f934cba6` までコンパイラのソースは変わっていない）にした。`target/perf/PW04-compiler/tsuzuri` は Wave 4 のマージより前のビルドで、IR が 70 件違ったので使わなかった（「計測」の規則）。
  - トレインのリリースビルドは、E32 の `audit` の `--help` の 1 文を直す前の木から作った。この文は IR と診断に関わらない。
  - 失敗する 5 件: `tests/fixtures/bindgen/basic` と `tests/fixtures/bindgen/extended`（bindgen の期待値のファイル `expected.tz` が、モジュール名の規則に合わない。`E1011`）、`tests/fixtures/domain` と `tests/fixtures/domain_host`（`Domain.run` を使うプログラムの `--emit llvm` には `--trap-mode return` が要る。`E1038`）、`tests/fixtures/parallel_report/error`（型の誤りを書いた入力。`E1003`）。
  - 各子チケットのコミットでも、dev ビルドで同じ比較をして、違いは 0 件だった（各チケットの「実装と検証」）。統合したトレインのレビューの指摘を直した後も、そのトレインの dev ビルドで比べ直し、違いは 0 件だった。
- **`Tsuzuri.lock`**: `format: 1`／`2` の出力は変わっていない。`tests/packages.rs` の `lock_format_2_records_registry_versions_and_reads_format_1` は、期待する文字列を変えずに通る（変えたのは `LockEntry` を作る書き方だけである）。
- **`tsuzuri fmt`**: 既存の 441 ファイル（`examples/` 12、`benchmarks/algorithm/` 12、`std/` 97、`tests/fixtures/` 320）を、起点のコンパイラとトレインのリリースビルドで整形した。出力はバイト単位で一致し、どちらのコンパイラも整形に失敗したファイルはない。
- **ビルド時間**: 計測の揺らぎを超えて遅くなっていない（受け入れ条件 4）。生データは、メインのチェックアウトの `target/perf/PW05-before`・`target/perf/PW05-after` にある（コミットしていない）。
  - `node benchmarks/run-build.mjs <コンパイラ> --languages tsuzuri --out …` を、既定の大きさ（200 と 1,000 モジュール、9 回）で、同じ Apple M1 Max で続けて実行した。before は起点のコンパイラ（14:59〜15:32 UTC）、after はトレインのリリースビルド（15:32〜16:03 UTC）である。
  - `node benchmarks/metrics.mjs report target/perf/PW05-after --baseline target/perf/PW05-before` の 2,977 行は、差なし 2,738 行、改善 231 行、悪化 8 行だった。時間の指標で悪化した行はない。
  - 悪化の 8 行は、小さな例 8 個の `build-warm`（native、`-O0`）のピーク RSS で、+1.4〜+2.4%（約 100〜160 KB。例: 6.93 MB → 7.09 MB）である。1,000 モジュールの合成プロジェクトの `build-warm` の RSS は変わらない（12.93 MB）。トレインのコンパイラの実行ファイルは 421 KB 大きい（32,684,800 → 33,105,984 バイト）。
  - 改善の行は、この Wave の効果ではない。after は、Wave が変えていない段（clang、バックエンド、IR の出力）を含むすべての段で速かった（例: 1,000 モジュールの `build -O3` が 6,407 → 5,725 ms）。ほかのアプリケーションが 2〜3 コアを使っていて、負荷平均は before の開始時の約 20 から after の終了時の約 12 に下がった。この Wave は速度の向上を主張しない（D8）。
  - 交互の確認: 1,000 モジュールの合成プロジェクトで、2 つのコンパイラを 12 回ずつ交互に、キャッシュなしで実行した。負荷は上の計測より重かった（負荷平均 13 → 43）。`build -O0` の CPU 時間の中央値は、起点が 10.905 秒、トレインが 10.930 秒（1.002 倍）だった。`check` の最速は、wall で 1.31 秒と 1.32 秒、CPU で 2.96 秒と 3.02 秒（どちらも起点、トレインの順）だった。`check` の中央値は、この負荷ではばらつきが大きく、比べられなかった。

### この Wave で変わる既存の振る舞いの記載

| 変わる振る舞い | 言語仕様（`docs/language.md`） | Tsuzuri-Reference（ブランチ `docs/wave5-packages-and-targets`） |
| --- | --- | --- |
| 各パッケージから名前解決できる外部パッケージが、直接依存だけになる（`E30` の D2） | 「直接依存だけを名指しできる名前解決と版の共存」の「以前との違い」 | `docs/compiler/stability.md`、`docs/modules/packages.md` の「以前との違い」 |
| 依存パッケージの `export def` が、ホストの C シンボルにならない（`E30`） | 同じ節の「依存パッケージの `export def`（以前との違い）」 | 同上 |
| オーファン規則（`E1016`）の対象が、全型クラス × パッケージ単位に広がる（`E30` の D3） | 同じ節の「依存パッケージのインスタンス（以前との違い）」 | 同上 |
| `tsuzuri check <入力> --target <TRIPLE>` が受理される（`E31`） | 「ターゲット別のソース（`[sources]`）」の「`check` と `audit` の `--target`」と、「ネイティブのターゲットとクロスコンパイル」の `--target` を受けるコマンドの一覧 | `docs/compiler/stability.md`、`docs/modules/packages.md` の「`check` と `audit` の `--target`」 |

### `G64`（経路 C）

- 150 回の数え始めは、PR #334 の squash コミット `97017e1f` を含む `main` の最初の `targets.yml` の run #863（run 49954983681）にした。着手時の再集計で決め、`G64` の「判断」の 2026-12-18 の項に書いた。
- 締めくくりの再集計（2026-12-17 16:05 UTC まで）: `targets.yml` の run は #863 の 1 個だけで、`targets (darwin-arm64, tests-1)` の完了は 1 回（成功 1、失敗 0）だった。signal による終了と、`tsuzuri` の子プロセスの理由の分からない失敗は、どちらも 0 回である。
- 経路 A にも B にも当たらないので経路 C とし、`G64` を Wave から外した。このチケットの「依存」と「子チケット」の欄から `G64` を、`G64` の「親」と「後続」の欄から `PW05` を外した。`G64` は blocked のままで、次の発生か、#863 からの完了が 150 回を超えるのを待つ。

### T2 の検証

- PR に載せた最終のトレイン（7 コミット）で、2026-12-18 に T2 を 1 回実行した。すべて通過した。
  - `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo nextest run --locked --workspace`: 4,730 件が通過した（スキップ 4 件）
  - `node tests/<スイート>.mjs target/debug/tsuzuri`: `packages`・`watch`・`frontend_cache`・`cache`・`server`・`bindings`・`macos_bundle`
  - `node scripts/gen-docs.mjs --check`: 11 ブロックで、古いものは 0 件
  - `node scripts/check-cli-docs.mjs`: 4 項目。`--reference-dir ../Tsuzuri-Reference` を付けても 4 項目が通過した
  - `node scripts/check-pr-ready.mjs --base origin/main`: 9 項目
- `src/runtime/` は変えていないので、`sh scripts/check-runtime-includes.sh` は実行していない。
