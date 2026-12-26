# PW20: Wave 20: 効果属性・契約証明・整形と自動修正（`fmt`・`fix`）・LSP/MCP/知識グラフ/REPL を改善する（P2 の 23 件の一括実装）

| 項目 | 内容 |
| --- | --- |
| ID | PW20 |
| 分類 | Wave（実装単位の親チケット。優先度 P2 × 機能領域「効果属性・契約証明・整形と自動修正（`fmt`・`fix`）・LSP/MCP/知識グラフ/REPL の改善」） |
| 優先度 | P2（効果属性・契約証明・警告の過不足、`fmt`・`fix` の誤拒否・誤編集、LSP・MCP・知識グラフ・図出力・`api-diff`・REPL の不整合を直す） |
| 規模 | XL（子チケット 23 件：S 16 件・M 7 件） |
| 依存 | [GB54](../../_features/_completed/GB54-effects-callbacks-in-exclusive-slices.md), [GB90](../../_features/_completed/GB90-no-trap-accepts-negative-vec-capacity.md), [GC85](../../_features/_completed/GC85-no-trap-accepts-negative-parallel-count.md), [GC86](../../_features/_completed/GC86-no-trap-array-rest-and-active-pattern-index.md), [GC84](../../_features/_completed/GC84-terminates-recursion-through-function-values.md), [GC36](../../_features/_completed/GC36-effect-check-counts-drops-that-never-run.md), [GC35](../../_features/_completed/GC35-hidden-drops-in-effect-checks-and-fusion.md), [GD31](../../_features/_completed/GD31-effect-summary-limit-counts-whole-program.md), [GD03](../../_features/_completed/GD03-prove-pipes-tuple-equality-pattern-parameters.md), [GD89](../../_features/_completed/GD89-while-let-false-w1003-on-in-place-slice-update.md), [GC38](../../_features/_completed/GC38-fmt-refuses-accepted-layouts.md), [GD93](../../_features/_completed/GD93-formatter-keyword-member-names-and-and-bang.md), [GC39](../../_features/_completed/GC39-fix-certain-edits-punned-field-and-renamed-builtin.md), [GB61](../../_features/_completed/GB61-lsp-rename-misses-uses.md), [GB62](../../_features/_completed/GB62-type-annotation-in-do-body-has-no-reference.md), [GC43](../../_features/_completed/GC43-mcp-tz-check-ignores-capabilities.md), [GC44](../../_features/_completed/GC44-mcp-root-removed-from-wrong-paths.md), [GC88](../../_features/_completed/GC88-kg-missing-implicit-call-edges.md), [GB59](../../_features/_completed/GB59-diagram-types-escape-region-braces.md), [GB60](../../_features/_completed/GB60-diagram-ownership-false-transitions-and-lost-events.md), [GC41](../../_features/_completed/GC41-api-diff-active-pattern-payloads.md), [GC89](../../_features/_completed/GC89-layout-block-span-and-repl-statement-boundaries.md), [GC90](../../_features/_completed/GC90-trap-position-prefix-match.md) |
| 後続 | – |
| 関連 | [PW19](PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md)（前の Wave）、[PW21](../PW21-wave21-p2-codegen-tail-calls-wasm-coverage-and-compile-time.md)（次の Wave）、[PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md)・[PW07](PW07-wave7-general-mechanisms-for-functional-style-parity.md)、[PW12-appendix-coverage.md](PW12-appendix-coverage.md)（形式モデル検証の調査範囲） |
| 子チケット | GB54・GB90・GC85・GC86・GC84・GC36・GC35・GD31・GD03・GD89・GC38・GD93・GC39・GB61・GB62・GC43・GC44・GC88・GB59・GB60・GC41・GC89・GC90 |
| 状態 | done（2026-12-26。PW20 バッチトレインで全 23 件を完了） |
| 起票 | 2026-12-24（Lean 4 と F* の形式モデル検証 3 回（`GA62`〜`GA88`・`GD80`〜`GE11`・`PR74`〜`PR75`）と 71 領域網羅調査（`GA89`〜`GD79`・`PB53`〜`PB54`・`PR76`〜`PR97`）の全未着手 `todo` 369 件を、優先度×機能領域ごとに 15〜28 件のキリの良い実装単位 `PW12`〜`PW28` へ再編成。調査範囲は [PW12-appendix-coverage.md](PW12-appendix-coverage.md) を参照） |
| 承認 | 不要（承認が要った子チケットは、2026-12-24 にすべて承認済み。D-75: GB90・GC85・GC84・GC35・GD31・GB60） |
| 改善する劣位 | `@no_trap`・`@terminates` や効果要約の上限判定、`tsuzuri fmt`/`fix`、LSP リネーム、MCP 権限・パス処理、知識グラフと図生成、REPL の境界処理に誤判定がある |
| 手本にする既存実装 | [PW08](PW08-wave8-defects-found-by-the-functional-style-audit.md)・[PW10](PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md)・[PW11](PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md)（ファイル非重複レーンによるバッチトレイン実装と独立健全性レビュー） |
| 主な影響ファイル | `src/effects.rs`（8 件）、`docs/language/05-control-and-expressions.md`（7 件）、`docs/stability.md`（6 件）、`src/parse_control.rs`（3 件）、`src/semantic.rs`（3 件）、`tests/effects_trap.rs`（3 件）、`tests/fusion_law.rs`（3 件）、`tests/kg.rs`（3 件）、`docs/architecture/02-build-cache-and-platform.md`（2 件）、`docs/architecture/03-frontend-and-types.md`（2 件）、`docs/architecture/04-ownership-and-lowering.md`（2 件）、`docs/language/01-overview-and-declarations.md`（2 件）。共有合成ホットスポット（`_features/README.md`・`_perfs/README.md`・`docs/language.md`・`docs/architecture.md`）はトレイン統合コミットで一括更新する（G70） |
| 計測対象 | なし（性能の向上は主張しない。D-75〜D-77 の方針に従い、今正しく動くプログラムの命令数・使用メモリ・確保回数・コードサイズを増やさないことを子チケットの受け入れ条件で確かめる） |

## 実装者向け早見

- このチケットは **Wave 20（PW20）の親チケット**です。優先度 **P2** のうち「**効果属性・契約証明・整形と自動修正（`fmt`・`fix`）・LSP/MCP/知識グラフ/REPL の改善**」に属する子チケット **23 件**を束ねています。
- 全未着手 `todo` 369 件は、優先度順（P0: `PW12`〜`PW13`、P1: `PW14`〜`PW17`、P2: `PW18`〜`PW23`、P3: `PW24`〜`PW28`）かつ機能領域ごとに 17 個の Wave に分割しています（D1）。
- 「依存」のない子チケットは互いに独立して着手でき、同じファイル群を触るものだけ下の「レーン」の順に直列マージします。並列作業の前に `node scripts/repo-kb.mjs train --limit 23 --lanes <K>` でファイル非重複を確認してください（D2）。
- すべての修正は [GUIDE.md D-75〜D-77](../../_features/GUIDE.md#d-75-性能を優先した決定の承認gc34-など-72-件) の性能最優先方針に従います。今正しく動くプログラムの実行命令数・メモリ使用量・確保回数・コードサイズを増やさない形を保ってください。

## 目的

1. 排他スライス内コールバック・負の `Vec` 容量・負の `Parallel` 個数・残り配列パターン・関数値経由再帰・隠れた `Drop` と未実行 `Drop`・効果要約上限（65,536 関数、D-75）を正確に判定する。
2. `tsuzuri prove` のパイプとタプル等値対応、`while let` 排他スライス更新の偽 `W1003` 解消、`tsuzuri fmt` の受理レイアウト対応とキーワードメンバー/`and!` 整形、`tsuzuri fix` の安全な編集条件を整える。
3. LSP リネームと `do!` 内型参照、MCP の `[capabilities]` 検査とルートパス除去、知識グラフの暗黙呼び出し辺、`kg diagram` のエスケープと所有権遷移、`api-diff` のアクティブパターン、REPL 区切りと同一行トラップ位置を正す。

## 着手条件と停止条件

### 着手条件

- `main` の最新の `ci.yml` が成功していること。
- 着手する子チケットの再現プログラムが、その時点のコンパイラでも再現すること。先行する修正ですでに解消していた場合は、解消したコミットと回帰テストを子チケットに記録して閉じること。
- 別 Wave にある前提チケット（GC35 は [PW14](PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) の [GB89](../../_features/_completed/GB89-fusion-loses-negative-length-and-heap-limit-traps.md)）を先に `main` へ着地させてから、該当する子チケットに着手すること。
- 先行する優先度の Wave（`PW12`〜`PW19`）と同じファイルを変更するチケットは、先行 Wave 側の該当チケットが `main` にマージされた後に着手すること。

### 停止条件

- **S1**: 子チケットの修正で、今受理されて正しく動いているプログラムが拒否されるか結果が変わる場合（承認済みの仕様変更を除く）、または D-75〜D-77 に反する性能退行が見つかった場合。そのチケットをトレインから外し、測定値を添えて `blocked` にする。
- **S2**: バッチトレインの CI で 1 つの子チケットだけが失敗する場合。`git rebase --onto` でそのコミットを切り離し、健全なコミット群を先に着地させる（G70）。

## 現状と計測

再現手順・形式モデルの反例（`<ID>-appendix-model.md`）・根本原因の位置は各子チケットの「現状」にあります。

| ID | 種別 | 内容 | 優先 | 規模 |
| --- | --- | --- | --- | --- |
| [GB54](../../_features/_completed/GB54-effects-callbacks-in-exclusive-slices.md) | 効果の検査の誤り。属性が禁じる効果を持つ関数を受理する | `@no_trap`・`@no_alloc`・`@terminates` の検査が、排他スライス `ref mut [(T -> U)..]` で受け取った関数値を呼ぶ関数を受理する | P2 | S |
| [GB90](../../_features/_completed/GB90-no-trap-accepts-negative-vec-capacity.md) | 効果の検査の誤り。`@no_trap` が、トラップする関数を受理する | `@no_trap` の検査が、負の容量でトラップする `Vec.with_cap`・`Vec.reserve`・`Vec.reserve_mut` を受理する | P2 | S |
| [GC85](../../_features/_completed/GC85-no-trap-accepts-negative-parallel-count.md) | 効果の検査の誤り。`@no_trap` が、トラップする関数を受理する | `@no_trap` の検査が、個数が負だとトラップする `Parallel.init`・`Parallel.init_with`・`Parallel.init_with_worker` の呼び出しを受理する | P2 | S |
| [GC86](../../_features/_completed/GC86-no-trap-array-rest-and-active-pattern-index.md) | 効果の検査の誤り。正しい関数の拒否と、トラップする関数の受理 | `@no_trap` の検査が、トラップしない配列パターン `[.., last]`・`[head, ..rest]` を拒否し、逆に、アクティブパターンの引数にある範囲外の添字を受理する | P2 | S |
| [GC84](../../_features/_completed/GC84-terminates-recursion-through-function-values.md) | 効果の検査の誤り。データに入れた関数値を通る再帰を `diverge` に数えない | レコードなどに入れた関数値を通して自分を呼び続ける関数を `@terminates` が受理し、配列の融合も「終わる」と扱って先に起きるトラップを消す | P2 | S |
| [GC36](../../_features/_completed/GC36-effect-check-counts-drops-that-never-run.md) | 効果の検査の誤り。`E1031` と `E1033` の誤った拒否 | 効果の検査が、実行されない `Drop` を数え、`Drop` を持つ値を借用して読むだけの関数と契約を拒否する | P2 | S |
| [GC35](../../_features/_completed/GC35-hidden-drops-in-effect-checks-and-fusion.md) | 効果の解析の誤り。属性が禁じる効果を持つ関数を受理し、融合の条件も誤る | 関数値やチャネルの中に残った値の `Drop` が数えられず、それを捨てる関数が `@no_trap`・`@no_alloc`・`@terminates` の検査で受理され、ループの融合が `Drop` をトラップより先に実行する | P2 | M |
| [GD31](../../_features/_completed/GD31-effect-summary-limit-counts-whole-program.md) | 正しいプログラムの拒否。上限を数える単位の誤り | 効果の要約の上限（4,096 関数）がプログラム全体の関数の数で数えられ、`extern class` を 1 つ宣言しただけの大きいプログラムが `E1017` で拒否される | P2 | S |
| [GD03](../../_features/_completed/GD03-prove-pipes-tuple-equality-pattern-parameters.md) | 仕様が対応すると書いている正しいプログラムの拒否 | `tsuzuri prove` が `x \|> f` と組の `==` を `unsupported` にし、引数を `_`・`()`・分解パターン・型注釈で書いた関数では契約の行そのものが `E1033` になる | P2 | M |
| [GD89](../../_features/_completed/GD89-while-let-false-w1003-on-in-place-slice-update.md) | 誤った警告・有効なプログラムの拒否 | `while let` の本体が `Array.write` などの排他スライスで配列を更新しても、`W1003` が「更新されない」と報告し、`--deny-warnings` で有効なプログラムが拒否される | P2 | S |
| [GC38](../../_features/_completed/GC38-fmt-refuses-accepted-layouts.md) | 誤った拒否。フォーマッタの出力が、元と同じ構文木にならない | コンパイラが受理するプログラムを `tsuzuri fmt` が `E2000 … please report a bug` で拒否する（`{` で始まるプレースホルダー、縦に揃えた `match` のアーム、4 つのまれなレイアウト） | P2 | M |
| [GD93](../../_features/_completed/GD93-formatter-keyword-member-names-and-and-bang.md) | 整形・正しいファイルの拒否 | `tsuzuri fmt` が `Set.union(a, b)` や `>>` の後の `(` の前に空白を入れ、行頭の `and!` を列 0 に出力して、`E2000` になるか字下げを崩す | P2 | S |
| [GC39](../../_features/_completed/GC39-fix-certain-edits-punned-field-and-renamed-builtin.md) | 診断の `certain` の修正案の誤り | `tsuzuri fix` の「確実な」修正案が、省略記法のフィールド `{ x, y }` を `{ x, _y }` に変えて全体を止め、`to_string` を同じ名前のローカル変数 `str` の呼び出しに変えて結果を変える | P2 | S |
| [GB61](../../_features/_completed/GB61-lsp-rename-misses-uses.md) | 言語サーバー。名前の索引の抜け | `do! IO.puts cost` などにある名前を言語サーバーの名前の変更が書き換えず、変更後のプログラムが黙って別の値を返す | P2 | M |
| [GB62](../../_features/_completed/GB62-type-annotation-in-do-body-has-no-reference.md) | 型の参照の収集の抜け。言語サーバー・警告・知識グラフ | `do!` か `let!` のある本体の `let item: Item = …` の `Item` が参照として記録されず、レコードの名前の変更が拒否され、非推奨の型の警告 `W1005` も出ない | P2 | S |
| [GC43](../../_features/_completed/GC43-mcp-tz-check-ignores-capabilities.md) | 診断の抜け。MCP サーバーが権限の検査を呼ばない | MCP の `tz_check` は、`[capabilities]` で許可していない権限を使うプロジェクトに「OK: 0 errors」と答える（`tsuzuri check` は `E1036` で拒否する） | P2 | S |
| [GC44](../../_features/_completed/GC44-mcp-root-removed-from-wrong-paths.md) | 診断の表示。ルートのパスを消す範囲の誤り | MCP サーバーの答えのパスが誤る（`../app-lib` を `.-lib` と表示し、相対パスとソースの行からルートと同じ文字列を消し、ルートの外の依存は絶対パスか `.` で表示する） | P2 | M |
| [GC88](../../_features/_completed/GC88-kg-missing-implicit-call-edges.md) | ツールの誤った答え。呼び出しの関係の漏れ | 演算子・タプルの比較・`Drop`・class の既定のメソッド・関数制約・`dyn` を通る呼び出しの辺が知識グラフになく、`kg callers`・`kg tests-for` が 0 件と答え、`test --affected` が失敗するテストを選ばない | P2 | M |
| [GB59](../../_features/_completed/GB59-diagram-types-escape-region-braces.md) | ツールの出力。Mermaid のエスケープの漏れ | 名前付き Region の型（`ref {r} T`）をフィールドに持つ型が 1 つあると、`tsuzuri kg diagram types` と `views/types.mmd` の図全体を Mermaid が読めない | P2 | S |
| [GB60](../../_features/_completed/GB60-diagram-ownership-false-transitions-and-lost-events.md) | ツールの誤った出力。所有権の図と表 | `tsuzuri kg diagram ownership` が、受理されたプログラムの変数を「移動か解放の後に借用した」と描き、100 件より後の出来事を知らせずに省く | P2 | M |
| [GC41](../../_features/_completed/GC41-api-diff-active-pattern-payloads.md) | A: 互換性の検査の抜け。B: 報告の文 | `api-diff --effective` が、アクティブパターンのケースのペイロードの変更を報告せず、型検査の後にだけ現れる変更は前後が同じ文で報告する | P2 | S |
| [GC89](../../_features/_completed/GC89-layout-block-span-and-repl-statement-boundaries.md) | A: 構文木の範囲の誤りによる、正しい入力の拒否と診断の位置の誤り。B: REPL の文の区切りの誤り | `;` で終わるインデントのブロックの範囲が次の文の先頭まで含むので、REPL の `:load` が正しいファイルを壊して読み、`check` のエラーが次の正しい宣言を指す | P2 | S |
| [GC90](../../_features/_completed/GC90-trap-position-prefix-match.md) | 診断の位置の誤り。トラップの地点を文字列の部分一致で探す | 1 行に同じ種類のトラップの位置が 2 つあると、`tsuzuri run` の `E2005` が、トラップした式ではなく行の前のほうの式を指すことがある | P2 | S |

## 仕様

### レーン

同じレーンの子チケットは変更ファイルや周辺ロジックが重なるため、表の順にコミット・統合します。異なるレーンを並列 Worktree で進める際は、共有ホットスポット（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`）を各レーンでは編集せず、章原稿（`docs/language/*.md`・`docs/architecture/*.md`・`std/tensor/*.part`）と `_completed/` への移動のみを行い、統合ブランチの最終コミットで一括合成します（G70）。

| レーン | 子チケット（着手の順） | 主に変えるファイル |
| --- | --- | --- |
| 効果属性（`@no_trap`・`@terminates`・`Drop` 計数・要約上限）の検査 | [GB54](../../_features/_completed/GB54-effects-callbacks-in-exclusive-slices.md) → [GB90](../../_features/_completed/GB90-no-trap-accepts-negative-vec-capacity.md) → [GC85](../../_features/_completed/GC85-no-trap-accepts-negative-parallel-count.md) → [GC86](../../_features/_completed/GC86-no-trap-array-rest-and-active-pattern-index.md) → [GC84](../../_features/_completed/GC84-terminates-recursion-through-function-values.md) → [GC36](../../_features/_completed/GC36-effect-check-counts-drops-that-never-run.md) → [GC35](../../_features/_completed/GC35-hidden-drops-in-effect-checks-and-fusion.md) → [GD31](../../_features/_completed/GD31-effect-summary-limit-counts-whole-program.md) | `src/effects.rs`、`docs/language/05-control-and-expressions.md`、`docs/stability.md`、`docs/architecture/04-ownership-and-lowering.md`、`src/ranges_flow.rs`、`src/ranges.rs` |
| 契約証明 `prove` の対応拡張と `while let` 警告精度 | [GD03](../../_features/_completed/GD03-prove-pipes-tuple-equality-pattern-parameters.md) → [GD89](../../_features/_completed/GD89-while-let-false-w1003-on-in-place-slice-update.md) | `docs/language/05-control-and-expressions.md`、`src/contracts.rs`、`src/control.rs`、`src/ownership.rs`、`src/parse_control.rs`、`src/prove_smt.rs` |
| コード整形 `tsuzuri fmt` と自動修正 `tsuzuri fix` | [GC38](../../_features/_completed/GC38-fmt-refuses-accepted-layouts.md) → [GD93](../../_features/_completed/GD93-formatter-keyword-member-names-and-and-bang.md) → [GC39](../../_features/_completed/GC39-fix-certain-edits-punned-field-and-renamed-builtin.md) | `docs/architecture/03-frontend-and-types.md`、`src/formatter.rs`、`docs/language/03-types-and-memory.md`、`docs/language/07-diagnostics.md`、`src/api_diff.rs`、`src/check.rs` |
| LSP・MCP・知識グラフ・`diagram`・`api-diff`・REPL・トラップ位置 | [GB61](../../_features/_completed/GB61-lsp-rename-misses-uses.md) → [GB62](../../_features/_completed/GB62-type-annotation-in-do-body-has-no-reference.md) → [GC43](../../_features/_completed/GC43-mcp-tz-check-ignores-capabilities.md) → [GC44](../../_features/_completed/GC44-mcp-root-removed-from-wrong-paths.md) → [GC88](../../_features/_completed/GC88-kg-missing-implicit-call-edges.md) → [GB59](../../_features/_completed/GB59-diagram-types-escape-region-braces.md) → [GB60](../../_features/_completed/GB60-diagram-ownership-false-transitions-and-lost-events.md) → [GC41](../../_features/_completed/GC41-api-diff-active-pattern-payloads.md) → [GC89](../../_features/_completed/GC89-layout-block-span-and-repl-statement-boundaries.md) → [GC90](../../_features/_completed/GC90-trap-position-prefix-match.md) | `docs/architecture/02-build-cache-and-platform.md`、`docs/language/01-overview-and-declarations.md`、`src/mcp/check.rs`、`src/semantic.rs`、`docs/stability.md`、`src/api_diff.rs` |

## 受け入れ条件

- [x] 子チケット 23 件が完了し、それぞれの受け入れ条件を満たして `_completed/` に移動されている（トレインから外すチケットがある場合は、理由と状態を記録する）。
- [x] 各子チケットの再現プログラムがすべて回帰テストとして `tests/` に追加されている。
- [x] ローカル T2 検証、`node scripts/check-pr-ready.mjs`、および必要な `ci:*` ラベルを含む CI がすべて通過している。
- [x] 公開文書（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`・`tsuzuri-docs`）が修正後の動作と同期している。

## 決定事項

- **D1**（2026-12-24、利用者の指示による再編成）: 全未着手 `todo` 369 件を、巨大 Wave を避けて優先度×機能領域ごとに 15〜28 件のキリの良い Wave（`PW12`〜`PW28` の全 17 Wave）へ再編成する。子チケット間の明示的な前提依存が優先度をまたぐ箇所（`GC61 → GC56`、`GC79 → GC77`、`GA77 → GB89 → GD14`）は先行側の Wave に同梱し、Wave 番号順（`PW12 → … → PW28`）だけで依存が逆転しない DAG にする。
- **D2**（既定案）: 子チケットの `依存` 欄には前の Wave の親 ID を入れず、真に前提となる個別チケットのみを書く。これにより `node scripts/repo-kb.mjs train` が個別チケットの完了状態から即座に並列レーンを計算できる。
- **D3**（既定案）: 各子チケットの修正と同じコミットに再現プログラムの回帰テストを含め、1 チケット = 1 自己完結コミットのバッチトレイン（G70）で着地させる。
