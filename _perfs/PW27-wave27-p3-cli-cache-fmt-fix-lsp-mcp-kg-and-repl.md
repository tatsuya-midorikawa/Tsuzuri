# PW27: Wave 27: CLI・キャッシュ・証明表示・整形と自動修正・LSP・MCP・知識グラフ・図出力・REPL の軽微な不具合を直す（P3 の 23 件の一括実装）

| 項目 | 内容 |
| --- | --- |
| ID | PW27 |
| 分類 | Wave（実装単位の親チケット。優先度 P3 × 機能領域「CLI・キャッシュ・証明表示・整形と自動修正・LSP・MCP・知識グラフ・図出力・REPL の軽微な不具合修正」） |
| 優先度 | P3（CLI ヘルプとキャッシュキー、契約証明の表示と上限、診断キャレットと `fmt`/`fix`、LSP リネーム・定義移動、MCP サーバー、知識グラフ・図出力・REPL の細部を直す） |
| 規模 | XL（子チケット 23 件：S 20 件・M 3 件） |
| 依存 | [GB29](../_features/GB29-test-runner-cache-key-misses-link-attribute-names.md), [GD33](../_features/GD33-build-cache-keeps-stale-link-library.md), [GD16](../_features/GD16-help-test-options-and-stale-limits-in-documents.md), [GD09](../_features/GD09-prove-counterexample-values-and-precondition-traps.md), [GD10](../_features/GD10-prove-inlining-work-limit.md), [GE06](../_features/GE06-diagnostic-caret-column-shift.md), [GE07](../_features/GE07-fix-dry-run-repeats-ineffective-fix.md), [GE09](../_features/GE09-e1042-fix-offered-for-temporary-base.md), [GC51](../_features/GC51-fmt-prefix-operator-in-parentheses.md), [PR81](PR81-fmt-quadratic-in-line-length.md), [GB78](../_features/GB78-lsp-rename-across-path-dependents.md), [GB79](../_features/GB79-lsp-definition-of-generated-locals.md), [GB80](../_features/GB80-lsp-rename-edits-tzlib-cache.md), [GD12](../_features/GD12-rename-union-named-like-module.md), [GC52](../_features/GC52-mcp-server-writes-package-store.md), [GC53](../_features/GC53-mcp-text-limits-differ-from-schema.md), [GC54](../_features/GC54-mcp-follows-link-swapped-after-check.md), [GC92](../_features/GC92-find-skips-dyn-hkt-and-computed-lengths.md), [GC93](../_features/GC93-audit-unclassified-gpu-and-main-thread-builtins.md), [GC94](../_features/GC94-kg-queries-stop-at-std-without-note.md), [GB77](../_features/GB77-diagram-missing-transitions-effect-colors-packed-layout.md), [GC95](../_features/GC95-repl-output-lost-on-trap.md), [GC96](../_features/GC96-repl-display-name-captured.md) |
| 後続 | – |
| 関連 | [PW26](PW26-wave26-p3-stdlib-collections-serde-regex-numerics-and-tensor.md)（前の Wave）、[PW28](PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md)（次の Wave）、[PW06](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md)・[PW07](_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md)、[PW12-appendix-coverage.md](_completed/PW12-appendix-coverage.md)（形式モデル検証の調査範囲） |
| 子チケット | GB29・GD33・GD16・GD09・GD10・GE06・GE07・GE09・GC51・PR81・GB78・GB79・GB80・GD12・GC52・GC53・GC54・GC92・GC93・GC94・GB77・GC95・GC96 |
| 状態 | todo |
| 起票 | 2026-12-24（Lean 4 と F* の形式モデル検証 3 回（`GA62`〜`GA88`・`GD80`〜`GE11`・`PR74`〜`PR75`）と 71 領域網羅調査（`GA89`〜`GD79`・`PB53`〜`PB54`・`PR76`〜`PR97`）の全未着手 `todo` 369 件を、優先度×機能領域ごとに 15〜28 件のキリの良い実装単位 `PW12`〜`PW28` へ再編成。調査範囲は [PW12-appendix-coverage.md](_completed/PW12-appendix-coverage.md) を参照） |
| 承認 | 不要（承認が要った子チケットは、2026-12-24 にすべて承認済み。D-75: GC53・GC54・GC93；D-76: GE07） |
| 改善する劣位 | `@link` ライブラリ更新時のキャッシュヒット、長い 1 行の `fmt` 時間、パス依存横断や `.tzlib` キャッシュへの LSP リネーム、MCP の書き込み・上限・シンボリックリンク検査などの開発ツール体験を改善する |
| 手本にする既存実装 | [PW08](_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md)・[PW10](_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md)・[PW11](_completed/PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md)（ファイル非重複レーンによるバッチトレイン実装と独立健全性レビュー） |
| 主な影響ファイル | `docs/architecture/02-build-cache-and-platform.md`（7 件）、`tests/lsp.rs`（4 件）、`docs/language/01-overview-and-declarations.md`（3 件）、`src/driver.rs`（3 件）、`src/lsp.rs`（3 件）、`tests/mcp_knowledge.rs`（3 件）、`docs/language/05-control-and-expressions.md`（2 件）、`docs/language/07-diagnostics.md`（2 件）、`src/check.rs`（2 件）、`src/formatter.rs`（2 件）、`src/prove.rs`（2 件）、`src/repl.rs`（2 件）。共有合成ホットスポット（`_features/README.md`・`_perfs/README.md`・`docs/language.md`・`docs/architecture.md`）はトレイン統合コミットで一括更新する（G70） |
| 計測対象 | 性能の子チケット（`PR81`）は、それぞれの「現状」の計測を前後で比べる。不具合の修正は D-75〜D-77 に従い、今正しく動くプログラムの速度・メモリ・コードサイズを悪化させないことを確かめる |

## 実装者向け早見

- このチケットは **Wave 27（PW27）の親チケット**です。優先度 **P3** のうち「**CLI・キャッシュ・証明表示・整形と自動修正・LSP・MCP・知識グラフ・図出力・REPL の軽微な不具合修正**」に属する子チケット **23 件**を束ねています。
- 全未着手 `todo` 369 件は、優先度順（P0: `PW12`〜`PW13`、P1: `PW14`〜`PW17`、P2: `PW18`〜`PW23`、P3: `PW24`〜`PW28`）かつ機能領域ごとに 17 個の Wave に分割しています（D1）。
- 「依存」のない子チケットは互いに独立して着手でき、同じファイル群を触るものだけ下の「レーン」の順に直列マージします。並列作業の前に `node scripts/repo-kb.mjs train --limit 23 --lanes <K>` でファイル非重複を確認してください（D2）。
- すべての修正は [GUIDE.md D-75〜D-77](../_features/GUIDE.md#d-75-性能を優先した決定の承認gc34-など-72-件) の性能最優先方針に従います。今正しく動くプログラムの実行命令数・メモリ使用量・確保回数・コードサイズを増やさない形を保ってください。

## 目的

1. テストランナーとビルドキャッシュの `@link` ライブラリ識別、`tsuzuri --help` オプション網羅、`tsuzuri prove` の反例表示とインライン展開仕事量上限を整える。
2. 診断引用のキャレット列ずれ、`tsuzuri fix` の無効修正反復防止と一時値 `E1042` 提案抑止、`tsuzuri fmt` の丸括弧前置演算子と長行の線形時間化を直す。
3. LSP のパス依存横断リネーム・生成ローカル変数より利用者定義優先・`.tzlib` 展開先保護・モジュール同名共用体リネーム、MCP の読み取り専用ストア・出力上限・TOCTOU 防止、`find`/`audit`/`kg` 注記・`diagram` 遷移/色/ビット配置・REPL トラップ時出力保持と `Display` 捕捉回避を仕上げる。

## 着手条件と停止条件

### 着手条件

- `main` の最新の `ci.yml` が成功していること。
- 着手する子チケットの再現プログラムが、その時点のコンパイラでも再現すること。先行する修正ですでに解消していた場合は、解消したコミットと回帰テストを子チケットに記録して閉じること。
- 別 Wave にある前提チケット（GC51 は [PW20](_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) の [GC38](../_features/_completed/GC38-fmt-refuses-accepted-layouts.md)）を先に `main` へ着地させてから、該当する子チケットに着手すること。
- 先行する優先度の Wave（`PW12`〜`PW26`）と同じファイルを変更するチケットは、先行 Wave 側の該当チケットが `main` にマージされた後に着手すること。

### 停止条件

- **S1**: 子チケットの修正で、今受理されて正しく動いているプログラムが拒否されるか結果が変わる場合（承認済みの仕様変更を除く）、または D-75〜D-77 に反する性能退行が見つかった場合。そのチケットをトレインから外し、測定値を添えて `blocked` にする。
- **S2**: バッチトレインの CI で 1 つの子チケットだけが失敗する場合。`git rebase --onto` でそのコミットを切り離し、健全なコミット群を先に着地させる（G70）。

## 現状と計測

再現手順・形式モデルの反例（`<ID>-appendix-model.md`）・根本原因の位置は各子チケットの「現状」にあります。

| ID | 種別 | 内容 | 優先 | 規模 |
| --- | --- | --- | --- | --- |
| [GB29](../_features/GB29-test-runner-cache-key-misses-link-attribute-names.md) | ビルドキャッシュ。キーの不足 | `@link` のライブラリ名だけを変えて `tsuzuri test` か `bench` を実行すると、前の名前でリンクした古い実行ファイルがキャッシュから実行される | P3 | S |
| [GD33](../_features/GD33-build-cache-keeps-stale-link-library.md) | ビルドキャッシュ。キーの不足 | `@link` で名前を指定したライブラリのファイルを新しい内容に置き換えても、`tsuzuri build`・`run`・`test` が、古いライブラリをリンクした実行ファイルをキャッシュから使う | P3 | M |
| [GD16](../_features/GD16-help-test-options-and-stale-limits-in-documents.md) | 文書とヘルプ。後の変更が一部にしか反映されていない | `tsuzuri --help` に `test` の `--doc` と `--allow-overflow` がなく、README に古い上限が、`E1008` の文に古い制限が残っている | P3 | S |
| [GD09](../_features/GD09-prove-counterexample-values-and-precondition-traps.md) | A は診断の文、B は証明の前提の扱い、C は文書の漏れ | `tsuzuri prove` の反例に値の代わりに `(_ bv42 32)` や `p0` が出て、`@requires` の中のトラップが本体の反例として報告され、満たせない `@requires` でも `proved` になることを文書が説明していない | P3 | S |
| [GD10](../_features/GD10-prove-inlining-work-limit.md) | 性能。翻訳の量の上限の数え漏れ | 演算のない関数を何段も呼ぶと、`tsuzuri prove` の翻訳が大きさの上限（`E1017`）で止まらず、14 行のプログラムに CPU 時間で 10 秒近くかかる | P3 | S |
| [GE06](../_features/GE06-diagnostic-caret-column-shift.md) | 診断の表示の誤り | テキスト形式の診断のキャレットが、10 行目以降では行番号の桁数に応じて左にずれ、タブの後でもずれる。見出しの列と `--json` の位置は正しい | P3 | S |
| [GE07](../_features/GE07-fix-dry-run-repeats-ineffective-fix.md) | 診断の修正案の適用 | `tsuzuri fix --dry-run` と `tz_fix_plan` が、`E1021` を消さない同じアームを 5 回足した差分を返し、再実行を勧める | P3 | S |
| [GE09](../_features/GE09-e1042-fix-offered-for-temporary-base.md) | 診断の `certain` の修正案と助言の誤り | `E1042` の `certain` の修正案 `(ref ...)` が一時値を基底にした添字にも付き、適用すると `E1013` になるので、`tsuzuri fix` がほかの修正も適用せずに `E2008` で止まる | P3 | S |
| [GC51](../_features/GC51-fmt-prefix-operator-in-parentheses.md) | 整形の規則の不統一 | `tsuzuri fmt` が、丸括弧の先頭の前置演算子の後ろに空白を入れる（`f (-1)` が `f (- 1)`、`(!ok)` が `(! ok)` になる） | P3 | S |
| [PR81](PR81-fmt-quadratic-in-line-length.md) | フォーマッタの計算量 | `tsuzuri fmt` の時間が、1 行の長さの 2 乗に比例する（数値 16,000 個を 1 行に書いた 62 KB のファイルで約 2 秒） | P3 | S |
| [GB78](../_features/GB78-lsp-rename-across-path-dependents.md) | 言語サーバー。複数のプロジェクトにまたがる参照の抜け | パス依存のライブラリのファイルから名前を変えると、開いている利用側のプロジェクトの呼び出しが古い名前のまま残り、`E1002` になる | P3 | M |
| [GB79](../_features/GB79-lsp-definition-of-generated-locals.md) | 言語サーバー。コンパイラが作ったローカル変数の情報が、利用者の名前の情報を隠す | `Array.map halve` の `halve` や `let! x = m` の `m` で「定義へ移動」が動かないか別の名前へ移動し、ホバーが違う型を表示する | P3 | S |
| [GB80](../_features/GB80-lsp-rename-edits-tzlib-cache.md) | 言語サーバー。書き換えてはいけないファイルへの編集 | `.tzlib` の依存にある関数の名前を変えると、言語サーバーがビルドキャッシュの展開先を編集し、次のビルドで元に戻って `E1002` になる | P3 | S |
| [GD12](../_features/GD12-rename-union-named-like-module.md) | 言語サーバー。モジュール名としても読める修飾子を書き換える | モジュールと同じ名前の共用体は、ほかのファイルに `Shape.Circle` と書いてあるだけで、言語サーバーの名前の変更が `E1002` か `E1020` を理由に拒否される | P3 | S |
| [GC52](../_features/GC52-mcp-server-writes-package-store.md) | 文書の約束に反するファイルの書き込み | 読み取り専用のはずの `tsuzuri mcp` が、`.tzlib` に依存するプロジェクトを読むと、ビルドキャッシュを作って `.tzlib` を展開する | P3 | S |
| [GC53](../_features/GC53-mcp-text-limits-differ-from-schema.md) | ツールの出力と、スキーマ・文書の数値の誤り | MCP のツールの本文が、宣言した上限に従わない（`tz_callers` は `limit` を上げると行が減り、`tz_search` は件数を切ったことを書かず、`tz_brief` の既定の `budget` は 6000 ではない） | P3 | S |
| [GC54](../_features/GC54-mcp-follows-link-swapped-after-check.md) | 検査と使用の間の競合。ルートの外のファイルの読み込み | `tsuzuri mcp` の検査と読み込みの間に、ルートの下のファイルがシンボリックリンクに置き換わると、ルートの外のファイルの内容が答えに現れる | P3 | S |
| [GC92](../_features/GC92-find-skips-dyn-hkt-and-computed-lengths.md) | 検索の結果の漏れと誤り | `tsuzuri find` が、`dyn` の型・型構築子の変数（`'f<'a>`）・計算した配列の長さを持つ宣言を注記なしに検索から外し、定数の長さの配列をどの長さとも `exact` で一致させ、`SmallVec<'a, N>` の関数を `SmallVec<i64, 8>` で見つけない | P3 | S |
| [GC93](../_features/GC93-audit-unclassified-gpu-and-main-thread-builtins.md) | 権限の監査の漏れ。分類の表の更新漏れ | `Gpu.map2`・`Gpu.reduce`・`Gpu.matmul` と `MainThread.after` に権限の分類がなく、`tsuzuri audit` が `used: none` と報告する。ジェネリック関数が解析されなかったことも表示されない | P3 | S |
| [GC94](../_features/GC94-kg-queries-stop-at-std-without-note.md) | ツールの出力と文書の説明の不足 | `tsuzuri kg path`・`callees`・`callers` は、標準ライブラリの関数の中の呼び出しをたどらず、それを知らせずに「no path within depth 8」や少ない件数を答える | P3 | S |
| [GB77](../_features/GB77-diagram-missing-transitions-effect-colors-packed-layout.md) | ツールの誤った出力。図と表の内容の漏れと誤り | `tsuzuri kg diagram` の `transitions` が関数のする遷移を省き、`calls` が確保・コピー・トラップの色を付けず、`layout` が `@packed` の位置を誤る | P3 | M |
| [GC95](../_features/GC95-repl-output-lost-on-trap.md) | 出力の消失 | REPL で `do!` のアクションがトラップするか時間切れになると、それまでに表示した出力が捨てられる | P3 | S |
| [GC96](../_features/GC96-repl-display-name-captured.md) | 正しい入力の拒否。生成したコードの名前が、利用者の名前に隠される | REPL で `let Display = 3` と入力すると、`:reset` するまで、どの式も `E1007` で拒否される | P3 | S |

## 仕様

### レーン

同じレーンの子チケットは変更ファイルや周辺ロジックが重なるため、表の順にコミット・統合します。異なるレーンを並列 Worktree で進める際は、共有ホットスポット（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`）を各レーンでは編集せず、章原稿（`docs/language/*.md`・`docs/architecture/*.md`・`std/tensor/*.part`）と `_completed/` への移動のみを行い、統合ブランチの最終コミットで一括合成します（G70）。

| レーン | 子チケット（着手の順） | 主に変えるファイル |
| --- | --- | --- |
| ビルド/テストキャッシュキー・CLI `--help`・`tsuzuri prove` の反例表示と展開上限 | [GB29](../_features/GB29-test-runner-cache-key-misses-link-attribute-names.md) → [GD33](../_features/GD33-build-cache-keeps-stale-link-library.md) → [GD16](../_features/GD16-help-test-options-and-stale-limits-in-documents.md) → [GD09](../_features/GD09-prove-counterexample-values-and-precondition-traps.md) → [GD10](../_features/GD10-prove-inlining-work-limit.md) | `docs/language/05-control-and-expressions.md`、`src/prove.rs`、`src/test_runner.rs`、`docs/language/01-overview-and-declarations.md`、`README.md`、`scripts/check-cli-docs.mjs` |
| 診断キャレット表示・`tsuzuri fix`・`tsuzuri fmt` | [GE06](../_features/GE06-diagnostic-caret-column-shift.md) → [GE07](../_features/GE07-fix-dry-run-repeats-ineffective-fix.md) → [GE09](../_features/GE09-e1042-fix-offered-for-temporary-base.md) → [GC51](../_features/GC51-fmt-prefix-operator-in-parentheses.md) → [PR81](PR81-fmt-quadratic-in-line-length.md) | `docs/language/07-diagnostics.md`、`src/formatter.rs`、`benchmarks/`、`crates/tsuzuri-diagnostics/src/diagnostic.rs`、`docs/architecture/01-overview-and-principles.md`、`docs/stability.md` |
| 言語サーバー（LSP）のリネームと定義移動 | [GB78](../_features/GB78-lsp-rename-across-path-dependents.md) → [GB79](../_features/GB79-lsp-definition-of-generated-locals.md) → [GB80](../_features/GB80-lsp-rename-edits-tzlib-cache.md) → [GD12](../_features/GD12-rename-union-named-like-module.md) | `src/lsp.rs`、`docs/architecture/02-build-cache-and-platform.md`、`src/semantic.rs`、`tests/lsp.rs` |
| MCP サーバーのストア保護・上限・シンボリックリンク検査 | [GC52](../_features/GC52-mcp-server-writes-package-store.md) → [GC53](../_features/GC53-mcp-text-limits-differ-from-schema.md) → [GC54](../_features/GC54-mcp-follows-link-swapped-after-check.md) | `docs/architecture/02-build-cache-and-platform.md`、`docs/language/01-overview-and-declarations.md`、`src/driver.rs`、`src/driver/project.rs`、`src/mcp/backend.rs`、`src/mcp/knowledge.rs` |
| 知識グラフ・`find`・`audit`・`diagram`・REPL | [GC92](../_features/GC92-find-skips-dyn-hkt-and-computed-lengths.md) → [GC93](../_features/GC93-audit-unclassified-gpu-and-main-thread-builtins.md) → [GC94](../_features/GC94-kg-queries-stop-at-std-without-note.md) → [GB77](../_features/GB77-diagram-missing-transitions-effect-colors-packed-layout.md) → [GC95](../_features/GC95-repl-output-lost-on-trap.md) → [GC96](../_features/GC96-repl-display-name-captured.md) | `docs/architecture/02-build-cache-and-platform.md`、`src/repl.rs`、`docs/language/01-overview-and-declarations.md`、`src/capabilities.rs`、`src/check.rs`、`src/diagram/calls.rs` |

## 受け入れ条件

- [ ] 子チケット 23 件が完了し、それぞれの受け入れ条件を満たして `_completed/` に移動されている（トレインから外すチケットがある場合は、理由と状態を記録する）。
- [ ] 各子チケットの再現プログラムがすべて回帰テストとして `tests/` に追加されている。
- [ ] ローカル T2 検証、`node scripts/check-pr-ready.mjs`、および必要な `ci:*` ラベルを含む CI がすべて通過している。
- [ ] 公開文書（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`・`tsuzuri-docs`）が修正後の動作と同期している。

## 決定事項

- **D1**（2026-12-24、利用者の指示による再編成）: 全未着手 `todo` 369 件を、巨大 Wave を避けて優先度×機能領域ごとに 15〜28 件のキリの良い Wave（`PW12`〜`PW28` の全 17 Wave）へ再編成する。子チケット間の明示的な前提依存が優先度をまたぐ箇所（`GC61 → GC56`、`GC79 → GC77`、`GA77 → GB89 → GD14`）は先行側の Wave に同梱し、Wave 番号順（`PW12 → … → PW28`）だけで依存が逆転しない DAG にする。
- **D2**（既定案）: 子チケットの `依存` 欄には前の Wave の親 ID を入れず、真に前提となる個別チケットのみを書く。これにより `node scripts/repo-kb.mjs train` が個別チケットの完了状態から即座に並列レーンを計算できる。
- **D3**（既定案）: 各子チケットの修正と同じコミットに再現プログラムの回帰テストを含め、1 チケット = 1 自己完結コミットのバッチトレイン（G70）で着地させる。
