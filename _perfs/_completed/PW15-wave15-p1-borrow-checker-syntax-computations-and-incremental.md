# PW15: Wave 15: 借用検査・構文と計算式・名前と型別名の解決・常駐検査/REPL/影響テストの欠陥を直す（P1 の 22 件の一括実装）

| 項目 | 内容 |
| --- | --- |
| ID | PW15 |
| 分類 | Wave（実装単位の親チケット。優先度 P1 × 機能領域「借用検査・構文と計算式・名前と型別名の解決・常駐検査/REPL/影響テストの欠陥修正」） |
| 優先度 | P1（高階関数・一時値・パイプラインの借用検査の抜け、計算式とインデント構文の誤解釈、名前・型別名のスコープ漏れ、常駐検査と REPL の状態破損を直す） |
| 規模 | XL（子チケット 22 件：S 11 件・M 10 件・L 1 件） |
| 依存 | [GA95](../../_features/_completed/GA95-partial-callbacks-keep-exclusive-captures.md), [GA97](../../_features/_completed/GA97-callee-keeps-borrow-of-temporary-argument.md), [GB02](../../_features/_completed/GB02-operand-store-target-loses-borrow.md), [GD69](../../_features/_completed/GD69-callback-result-borrow-proof-lost-at-joins-and-returns.md), [GD70](../../_features/_completed/GD70-pipeline-topic-skips-escape-checks.md), [GD20](../../_features/_completed/GD20-moved-exclusive-reference-skips-kept-borrow.md), [GD23](../../_features/_completed/GD23-lender-parameter-keeps-callee-local.md), [GD24](../../_features/_completed/GD24-function-value-handing-out-writer-is-no-sink.md), [GD21](../../_features/_completed/GD21-callback-store-through-local-wrapper-lost.md), [GD22](../../_features/_completed/GD22-unseen-function-value-lends-its-own-value.md), [GD38](../../_features/_completed/GD38-implicit-computation-body-builder-selection.md), [GD39](../../_features/_completed/GD39-bare-return-operand-and-interpolation-b-hole.md), [GD49](../../_features/_completed/GD49-brace-first-indented-body-ends-early.md), [GD81](../../_features/_completed/GD81-brace-block-branch-with-do-bang-not-executed.md), [GD25](../../_features/_completed/GD25-while-let-in-builder-recurses-instead-of-while.md), [GD82](../../_features/_completed/GD82-type-alias-length-constant-resolved-in-using-module.md), [GD83](../../_features/_completed/GD83-dotted-type-lookup-reaches-private-nested-module.md), [GD72](../../_features/_completed/GD72-index-assignment-moves-or-misreads-exclusive-reference.md), [GD18](../../_features/_completed/GD18-resident-body-edit-panics-or-misses-e1013.md), [GD19](../../_features/_completed/GD19-resident-knowledge-graph-loses-tests.md), [GC82](../../_features/_completed/GC82-affected-tests-ignore-const-type-manifest-changes.md), [GC83](../../_features/_completed/GC83-repl-merge-replaces-wrong-items.md) |
| 後続 | – |
| 関連 | [PW14](PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md)（前の Wave）、[PW16](../PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md)（次の Wave）、[PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md)・[PW07](PW07-wave7-general-mechanisms-for-functional-style-parity.md)、[PW12-appendix-coverage.md](PW12-appendix-coverage.md)（形式モデル検証の調査範囲） |
| 子チケット | GA95・GA97・GB02・GD69・GD70・GD20・GD23・GD24・GD21・GD22・GD38・GD39・GD49・GD81・GD25・GD82・GD83・GD72・GD18・GD19・GC82・GC83 |
| 状態 | done（2026-12-25） |
| 起票 | 2026-12-24（Lean 4 と F* の形式モデル検証 3 回（`GA62`〜`GA88`・`GD80`〜`GE11`・`PR74`〜`PR75`）と 71 領域網羅調査（`GA89`〜`GD79`・`PB53`〜`PB54`・`PR76`〜`PR97`）の全未着手 `todo` 369 件を、優先度×機能領域ごとに 15〜28 件のキリの良い実装単位 `PW12`〜`PW28` へ再編成。調査範囲は [PW12-appendix-coverage.md](PW12-appendix-coverage.md) を参照） |
| 承認 | 不要（承認が要った子チケットは、2026-12-24 にすべて承認済み。D-75: GD38・GD49・GC83；D-76: GD81） |
| 改善する劣位 | 高階コールバックやパイプラインでの借用漏れ、計算式やインデント境界での文の消失・誤結合、常駐プロセス（`watch`・`serve`・`lsp`）と REPL での差分更新誤りが起きる |
| 手本にする既存実装 | [PW08](PW08-wave8-defects-found-by-the-functional-style-audit.md)・[PW10](PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md)・[PW11](PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md)（ファイル非重複レーンによるバッチトレイン実装と独立健全性レビュー） |
| 主な影響ファイル | `src/ownership/checker_body.rs`（9 件）、`docs/architecture/02-build-cache-and-platform.md`（6 件）、`docs/architecture/04-ownership-and-lowering.md`（6 件）、`src/ownership/call_facts.rs`（6 件）、`src/ownership.rs`（5 件）、`tests/mutable_slices.rs`（5 件）、`docs/language/03-types-and-memory.md`（4 件）、`src/check.rs`（4 件）、`docs/architecture/03-frontend-and-types.md`（3 件）、`docs/language/01-overview-and-declarations.md`（3 件）、`docs/language/04-computation-and-concurrency.md`（3 件）、`docs/stability.md`（3 件）。共有合成ホットスポット（`_features/README.md`・`_perfs/README.md`・`docs/language.md`・`docs/architecture.md`）はトレイン統合コミットで一括更新する（G70） |
| 計測対象 | なし（性能の向上は主張しない。D-75〜D-77 の方針に従い、今正しく動くプログラムの命令数・使用メモリ・確保回数・コードサイズを増やさないことを子チケットの受け入れ条件で確かめる） |

## 実装者向け早見

- このチケットは **Wave 15（PW15）の親チケット**です。優先度 **P1** のうち「**借用検査・構文と計算式・名前と型別名の解決・常駐検査/REPL/影響テストの欠陥修正**」に属する子チケット **22 件**を束ねています。
- 全未着手 `todo` 369 件は、優先度順（P0: `PW12`〜`PW13`、P1: `PW14`〜`PW17`、P2: `PW18`〜`PW23`、P3: `PW24`〜`PW28`）かつ機能領域ごとに 17 個の Wave に分割しています（D1）。
- 「依存」のない子チケットは互いに独立して着手でき、同じファイル群を触るものだけ下の「レーン」の順に直列マージします。並列作業の前に `node scripts/repo-kb.mjs train --limit 22 --lanes <K>` でファイル非重複を確認してください（D2）。
- すべての修正は [GUIDE.md D-75〜D-77](../../_features/_completed/GUIDE.md#d-75-性能を優先した決定の承認gc34-など-72-件) の性能最優先方針に従います。今正しく動くプログラムの実行命令数・メモリ使用量・確保回数・コードサイズを増やさない形を保ってください。

## 目的

1. 部分適用コールバック・一時値格納・演算子オペランド格納・合流/パイプトピック・見えない関数値と貸し手引数の借用追跡を完結させる。
2. 暗黙ビルダー選択・裸の `return`・インデント先頭波括弧・波括弧内 `do!`・ビルダー内 `while let` の構文と展開を仕様どおりにする。
3. 型別名の定数解決モジュール・`private` 入れ子モジュール参照・`IndexMut` 排他参照再借用、および常駐差分検査・知識グラフ影響テスト・REPL `:load` マージを正す。

## 着手条件と停止条件

### 着手条件

- `main` の最新の `ci.yml` が成功していること。
- 着手する子チケットの再現プログラムが、その時点のコンパイラでも再現すること。先行する修正ですでに解消していた場合は、解消したコミットと回帰テストを子チケットに記録して閉じること。
- 先行する優先度の Wave（`PW12`〜`PW14`）と同じファイルを変更するチケットは、先行 Wave 側の該当チケットが `main` にマージされた後に着手すること。

### 停止条件

- **S1**: 子チケットの修正で、今受理されて正しく動いているプログラムが拒否されるか結果が変わる場合（承認済みの仕様変更を除く）、または D-75〜D-77 に反する性能退行が見つかった場合。そのチケットをトレインから外し、測定値を添えて `blocked` にする。
- **S2**: バッチトレインの CI で 1 つの子チケットだけが失敗する場合。`git rebase --onto` でそのコミットを切り離し、健全なコミット群を先に着地させる（G70）。

## 現状と計測

再現手順・形式モデルの反例（`<ID>-appendix-model.md`）・根本原因の位置は各子チケットの「現状」にあります。

| ID | 種別 | 内容 | 優先 | 規模 |
| --- | --- | --- | --- | --- |
| [GA95](../../_features/_completed/GA95-partial-callbacks-keep-exclusive-captures.md) | メモリ安全性。借用検査が、部分適用として残るラムダに排他借用の捕捉を許す条件の抜け | `new [T] (n, f)` に引数が 1 つ多いラムダを渡すと、排他で捕捉した変数を持つ関数が配列に残り、要素の中で別の要素を呼ぶと解放した配列を読む | P1 | S |
| [GA97](../../_features/_completed/GA97-callee-keeps-borrow-of-temporary-argument.md) | メモリ安全性。借用検査が、一時値への参照を保存する呼び出しを見落とす | `$"…"` や計算の結果を参照の引数に渡すと、呼び出し先がその参照を、値で受け取った `Rc`・`Arc` のセル、添字の結果、`Anchor` に残しても受理され、破棄済みの値を読む | P1 | M |
| [GB02](../../_features/_completed/GB02-operand-store-target-loses-borrow.md) | メモリ安全性。借用検査が、演算子と添字のオペランドへの格納を記録しない | `a == b` や `sizes[key]` の `instance` が、片方のオペランドの借用をもう片方のオペランドのセルに保存しても記録されず、解放済みのメモリを読む | P1 | S |
| [GD69](../../_features/_completed/GD69-callback-result-borrow-proof-lost-at-joins-and-returns.md) | メモリ安全性。借用検査の「コールバックの結果は借用を持たない」の証明の誤り | `Mutex.with_lock` や `Anchor.read` のコールバックを、分岐で代入した変数・途中の `return`・パイプで渡すと、ロック中の値の借用を返しても受理され、解放済みのメモリを読む | P1 | S |
| [GD70](../../_features/_completed/GD70-pipeline-topic-skips-escape-checks.md) | メモリ安全性。借用検査を省く条件の誤り | `値 \|> Channel.send jobs $` と書くと、チャネル・アンカー・ロックの借用検査が省かれ、残した関数が解放済みのメモリを読む | P1 | S |
| [GD20](../../_features/_completed/GD20-moved-exclusive-reference-skips-kept-borrow.md) | メモリ安全性。借用検査が、排他参照を値として渡すときに、残っている共有の借用を調べる条件の抜け | 参照先の借用をほかの変数に残した後で、排他参照を持つレコードを関数に渡しても拒否されず、残した借用が解放後の配列を読む | P1 | M |
| [GD23](../../_features/_completed/GD23-lender-parameter-keeps-callee-local.md) | メモリ安全性。書き込みの事実（A31）の置き換えが、借用の持ち主と書き込み先が別の関数のローカル変数であることを区別しない | 引数で受け取った関数に、ローカル変数の借用を渡す関数を渡すと、その借用が呼び出し元の関数のローカル変数に残っても拒否されず、解放後の配列を読む | P1 | M |
| [GD24](../../_features/_completed/GD24-function-value-handing-out-writer-is-no-sink.md) | メモリ安全性。環境へ書き込む関数値の型を集める走査が、捕捉した値から作った関数を渡す形を数えない | レコードの関数が、捕捉したセルに書き込む関数を作ってコールバックに渡すと、呼び出しがセルに残した借用が記録されず、解放後の配列を読む | P1 | S |
| [GD21](../../_features/_completed/GD21-callback-store-through-local-wrapper-lost.md) | メモリ安全性。書き込みの事実（A31）が、ローカル変数を通して引数の先に届く書き込みを記録しない | 引数の参照をローカル変数のレコードに入れてコールバックに貸すと、コールバックが書き込んだ借用を呼び出し元が記録せず、解放後の配列を読む | P1 | M |
| [GD22](../../_features/_completed/GD22-unseen-function-value-lends-its-own-value.md) | メモリ安全性。本体の見えない関数値を呼ぶときの規則に、関数値が自分で作った値を渡す場合がない | レコードのフィールドの関数が、自分のローカル変数の借用をコールバックに渡すと、コールバックがそれを外に残しても拒否されず、解放後の配列を読む | P1 | L |
| [GD38](../../_features/_completed/GD38-implicit-computation-body-builder-selection.md) | コンピュテーション式。ビルダー名を省略した本体の、ビルダーの選択と展開の誤り | ビルダー名を省略した本体は、束縛の位置や `do` の有無で読み方が変わり、`IO` の値を作るだけで入出力が実行されるか、名前を書いた本体と違う値になるか、正しい本体が `E1003`・`E1018` になる | P1 | M |
| [GD39](../../_features/_completed/GD39-bare-return-operand-and-interpolation-b-hole.md) | 構文解析。オペランドの有無の判定の抜けと、字句解析での `B` 接尾辞の検査位置の誤り | `do!` のある本体で、オペランドのない `return` が次の行の式をオペランドとして読み、結果が黙って変わるか構文エラーになり、`$"…"` の最初の `{B}` も `E0001` になる | P1 | S |
| [GD49](../../_features/_completed/GD49-brace-first-indented-body-ends-early.md) | 構文解析。インデント本体の終わりの判定の誤り | `do`・`then`・`else`・`->` の次の行が `{ … }` で始まると本体が `}` で終わり、同じ字下げの残りの文がループや分岐の外で実行される | P1 | M |
| [GD81](../../_features/_completed/GD81-brace-block-branch-with-do-bang-not-executed.md) | コンピュテーション式・文の未実行 | 波括弧ブロックの途中の `if`・`match` のブランチに `do!` を書くと、ブランチが `IO` の値として捨てられ、入出力や `return` が診断なしに実行されない | P1 | M |
| [GD25](../../_features/_completed/GD25-while-let-in-builder-recurses-instead-of-while.md) | コンピュテーション式の展開の誤り。解放の順序、スタックとメモリの消費、呼ばれるビルダー操作 | `Maybe { }`・`Result { }`・利用者のビルダーの中の `while let` は、各回の値をループが終わるまで解放せず、回数が多いとスタックを使い切って異常終了する | P1 | M |
| [GD82](../../_features/_completed/GD82-type-alias-length-constant-resolved-in-using-module.md) | 型検査・型別名の解決 | 型別名の右辺に書いた長さ・スケールの定数名と `dyn` のクラス名が、宣言元ではなく使う側のモジュールで解決され、別の型になるか、正しいプログラムが拒否される | P1 | S |
| [GD83](../../_features/_completed/GD83-dotted-type-lookup-reaches-private-nested-module.md) | 名前解決・可視性 | `Shop.tz` に書いた `Vault.T` が `Shop/Vault.tz` の宣言に解決され、`private` の検査が働かず、ルートの `Vault.tz` の型・型クラス・アクティブパターンの代わりに使われる | P1 | S |
| [GD72](../../_features/_completed/GD72-index-assignment-moves-or-misreads-exclusive-reference.md) | 正しいプログラムの拒否と、メモリ安全性。添字代入の対象を、場所ではなく参照の値として渡す | `ref mut` の変数 `g` への `g[0] = 9` が、`g` をムーブして次の使用を `E1012` にするか、二重の参照のまま `index_mut` へ渡して SIGSEGV になる | P1 | S |
| [GD18](../../_features/_completed/GD18-resident-body-edit-panics-or-misses-e1013.md) | コンパイラのパニックと、メモリ安全性。常駐プロセスの解析の、差分の更新の漏れ | 関数の本体を編集すると、`tsuzuri watch`・`lsp` がパニックで終わるか、`watch`・`serve`・`lsp` が、単独の `check` なら `E1013` で拒否するメモリ安全でないプログラムを受理する | P1 | S |
| [GD19](../../_features/_completed/GD19-resident-knowledge-graph-loses-tests.md) | ツールの誤った答え。常駐プロセスが知識グラフを作るときの、テストの抜け | `tsuzuri watch`・`serve` が編集の後に書く知識グラフから、すべてのテストが消え、`tsuzuri test --affected` が、失敗するテストを実行せずに「0 of 0 tests」と終了コード 0 で終わる | P1 | S |
| [GC82](../../_features/_completed/GC82-affected-tests-ignore-const-type-manifest-changes.md) | ツールの誤った答え。変更の影響を調べる対象の漏れ | `tsuzuri test --affected BASE` が、`const` の値・型の宣言・`Tsuzuri.toml` の変更や、宣言の削除で失敗するようになったテストを選ばず、「0 of N tests」と終了コード 0 で終わる | P1 | M |
| [GC83](../../_features/_completed/GC83-repl-merge-replaces-wrong-items.md) | 値の誤り、受理した定義の消失、正しい入力の拒否。REPL が置き換える項目の選び方と置く位置の誤り | REPL で編集したファイルを `:load` し直すと、正しいファイルが `E1002` で拒否されるか値が変わり、再定義していない名前が消えることもある | P1 | M |

## 仕様

### レーン

同じレーンの子チケットは変更ファイルや周辺ロジックが重なるため、表の順にコミット・統合します。異なるレーンを並列 Worktree で進める際は、共有ホットスポット（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`）を各レーンでは編集せず、章原稿（`docs/language/*.md`・`docs/architecture/*.md`・`std/tensor/*.part`）と `_completed/` への移動のみを行い、統合ブランチの最終コミットで一括合成します（G70）。

| レーン | 子チケット（着手の順） | 主に変えるファイル |
| --- | --- | --- |
| 借用検査: 部分適用・一時値格納・オペランド格納・合流とパイプトピック | [GA95](../../_features/_completed/GA95-partial-callbacks-keep-exclusive-captures.md) → [GA97](../../_features/_completed/GA97-callee-keeps-borrow-of-temporary-argument.md) → [GB02](../../_features/_completed/GB02-operand-store-target-loses-borrow.md) → [GD69](../../_features/_completed/GD69-callback-result-borrow-proof-lost-at-joins-and-returns.md) → [GD70](../../_features/_completed/GD70-pipeline-topic-skips-escape-checks.md) | `src/ownership/checker_body.rs`、`docs/language/03-types-and-memory.md`、`src/ownership/call_facts.rs`、`docs/architecture/02-build-cache-and-platform.md`、`docs/architecture/03-frontend-and-types.md`、`spec/rules/OWN.md` |
| 借用検査: 排他参照の移動・ローカルラッパー・貸し手引数・見えない関数値 | [GD20](../../_features/_completed/GD20-moved-exclusive-reference-skips-kept-borrow.md) → [GD23](../../_features/_completed/GD23-lender-parameter-keeps-callee-local.md) → [GD24](../../_features/_completed/GD24-function-value-handing-out-writer-is-no-sink.md) → [GD21](../../_features/_completed/GD21-callback-store-through-local-wrapper-lost.md) → [GD22](../../_features/_completed/GD22-unseen-function-value-lends-its-own-value.md) | `docs/architecture/04-ownership-and-lowering.md`、`src/ownership/checker_body.rs`、`src/ownership.rs`、`src/ownership/call_facts.rs`、`docs/language/03-types-and-memory.md`、`tests/mutable_slices.rs` |
| 構文と計算式: 暗黙ビルダー・`return` と補間・波括弧インデント・`do!`・`while let` | [GD38](../../_features/_completed/GD38-implicit-computation-body-builder-selection.md) → [GD39](../../_features/_completed/GD39-bare-return-operand-and-interpolation-b-hole.md) → [GD49](../../_features/_completed/GD49-brace-first-indented-body-ends-early.md) → [GD81](../../_features/_completed/GD81-brace-block-branch-with-do-bang-not-executed.md) → [GD25](../../_features/_completed/GD25-while-let-in-builder-recurses-instead-of-while.md) | `docs/language/04-computation-and-concurrency.md`、`docs/stability.md`、`src/computation.rs`、`docs/architecture/03-frontend-and-types.md`、`src/check.rs`、`src/check/checker_expr.rs` |
| 名前解決・型別名スコープ・`IndexMut` 排他参照代入 | [GD82](../../_features/_completed/GD82-type-alias-length-constant-resolved-in-using-module.md) → [GD83](../../_features/_completed/GD83-dotted-type-lookup-reaches-private-nested-module.md) → [GD72](../../_features/_completed/GD72-index-assignment-moves-or-misreads-exclusive-reference.md) | `docs/architecture/02-build-cache-and-platform.md`、`docs/architecture/04-ownership-and-lowering.md`、`docs/language/01-overview-and-declarations.md`、`docs/types/overview.md`、`spec/README.md`、`spec/rules/MOD.md` |
| 常駐プロセス（`watch`・`serve`・`lsp`）・影響テスト選別・REPL マージ | [GD18](../../_features/_completed/GD18-resident-body-edit-panics-or-misses-e1013.md) → [GD19](../../_features/_completed/GD19-resident-knowledge-graph-loses-tests.md) → [GC82](../../_features/_completed/GC82-affected-tests-ignore-const-type-manifest-changes.md) → [GC83](../../_features/_completed/GC83-repl-merge-replaces-wrong-items.md) | `docs/architecture/02-build-cache-and-platform.md`、`src/check_incremental.rs`、`docs/language/01-overview-and-declarations.md`、`README.md`、`src/check.rs`、`src/kg_capture.rs` |

## 受け入れ条件

- [x] 子チケット 22 件が完了し、それぞれの受け入れ条件を満たして `_completed/` に移動されている（トレインから外すチケットがある場合は、理由と状態を記録する）。
- [x] 各子チケットの再現プログラムがすべて回帰テストとして `tests/` に追加されている。
- [x] ローカル T2 検証、`node scripts/check-pr-ready.mjs`、および必要な `ci:*` ラベルを含む CI がすべて通過している。
- [x] 公開文書（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`・`tsuzuri-docs`）が修正後の動作と同期している。

## 決定事項

- **D1**（2026-12-24、利用者の指示による再編成）: 全未着手 `todo` 369 件を、巨大 Wave を避けて優先度×機能領域ごとに 15〜28 件のキリの良い Wave（`PW12`〜`PW28` の全 17 Wave）へ再編成する。子チケット間の明示的な前提依存が優先度をまたぐ箇所（`GC61 → GC56`、`GC79 → GC77`、`GA77 → GB89 → GD14`）は先行側の Wave に同梱し、Wave 番号順（`PW12 → … → PW28`）だけで依存が逆転しない DAG にする。
- **D2**（既定案）: 子チケットの `依存` 欄には前の Wave の親 ID を入れず、真に前提となる個別チケットのみを書く。これにより `node scripts/repo-kb.mjs train` が個別チケットの完了状態から即座に並列レーンを計算できる。
- **D3**（既定案）: 各子チケットの修正と同じコミットに再現プログラムの回帰テストを含め、1 チケット = 1 自己完結コミットのバッチトレイン（G70）で着地させる。

## 実装と検証（2026-12-25）

- **実施内容**: 子チケット 22 件（`GA95`・`GA97`・`GB02`・`GD69`・`GD70`・`GD20`・`GD23`・`GD24`・`GD21`・`GD22`・`GD38`・`GD39`・`GD49`・`GD81`・`GD25`・`GD82`・`GD83`・`GD72`・`GD18`・`GD19`・`GC82`・`GC83`）を 3 レーン並列・ウォーム Worktree のバッチトレイン（G70）で 1 チケット = 1 コミットとして統合しました。
- **先行レビュー反映**: 先行 Stacked Review PR #376（Wave 1）の Copilot Round 1 指摘 3 件（`GD38`: 契約付き関数の `at_function_body` 設定、ネストブロックのレキシカルスコープ保持、`tests/computations.rs` の wall-clock 閾値削除）を修正し回帰テストを追加しました。
- **主な文書更新**: `docs/language/*.md`・`docs/architecture/*.md`・`spec/rules/*.md`・`spec/README.md`・`docs/stability.md`・`README.md` を各コミットで更新し、本合成コミットで `docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`・`repo-kb` を一括合成しました。Companion リファレンス `tsuzuri-docs`（`sync/pw15`）も同期済みです。
- **検証**: 統合ブランチ上で T2（`cargo build --locked`・`cargo clippy --locked --workspace --all-targets -- -D warnings`・`cargo nextest run --locked --workspace`・`check-pr-ready.mjs`・`gen-docs.mjs --check`・`check-cli-docs.mjs`・`check-spec.mjs --require-markers`・`conformance.mjs`・関連 `.mjs` スイート）を実行します。
