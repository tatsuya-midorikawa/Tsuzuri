# PW18: Wave 18: 所有権・借用検査の誤拒否と解放順序・コピー省略・借用検査計算量を改善する（P2 の 24 件の一括実装）

| 項目 | 内容 |
| --- | --- |
| ID | PW18 |
| 分類 | Wave（実装単位の親チケット。優先度 P2 × 機能領域「所有権・借用検査の誤拒否と解放順序・コピー省略・借用検査計算量の改善」） |
| 優先度 | P2（仕様が受理を約束する安全な借用・移動の誤拒否、解放順序の仕様不一致、不要な複製、深い型や OR パターンでの借用検査の計算量悪化を直す） |
| 規模 | XL（子チケット 24 件：S 17 件・M 6 件・L 1 件） |
| 依存 | [GA81](../../_features/_completed/GA81-compound-assignment-to-let-mut-record-field.md), [GB14](../../_features/_completed/GB14-move-of-shared-reference-holder-rejected-while-reborrowed.md), [GB15](../../_features/_completed/GB15-serial-callback-forwarding-and-list-fold-rejected.md), [GB16](../../_features/_completed/GB16-optional-index-of-temporary-rejected.md), [GB17](../../_features/_completed/GB17-stored-callback-through-adapter-rejected-as-local-borrow.md), [GC42](../../_features/_completed/GC42-declared-capture-constraint-not-checked-at-calls.md), [GD88](../../_features/_completed/GD88-arena-bracket-write-without-base-guard.md), [GD42](../../_features/_completed/GD42-borrow-ends-after-last-use-within-a-statement.md), [GD43](../../_features/_completed/GD43-pipe-stage-checked-like-a-direct-call.md), [GD44](../../_features/_completed/GD44-tuple-assign-position-and-internal-names-in-diagnostics.md), [GC67](../../_features/_completed/GC67-std-lambda-ownership-errors-without-call-site.md), [GB63](../../_features/_completed/GB63-pattern-view-of-owned-function-rejected.md), [GB64](../../_features/_completed/GB64-consuming-list-arm-rejects-owned-functions.md), [GB33](../../_features/_completed/GB33-simplifier-drop-order-when-a-later-argument-jumps.md), [GB45](../../_features/_completed/GB45-maybe-result-blocks-keep-arc-owners-and-drop-time.md), [GB91](../../_features/_completed/GB91-drop-order-spec-and-implementation-mismatches.md), [GD90](../../_features/_completed/GD90-self-tail-forwarded-argument-listed-as-copy.md), [PR77](PR77-pipeline-last-use-copies.md), [PR83](PR83-iter-unfold-clones-step-closure.md), [PR95](PR95-list-tail-consumed-in-loops-copies-the-rest.md), [GD05](../../_features/_completed/GD05-simplify-inlined-lambda-copies.md), [PR86](PR86-type-walks-without-memo.md), [PR87](PR87-borrow-checker-duplicate-loans.md), [PR97](PR97-nested-or-patterns-exponential-ownership-check.md) |
| 後続 | – |
| 関連 | [PW17](_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md)（前の Wave）、[PW19](PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md)（次の Wave）、[PW06](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md)・[PW07](_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md)、[PW12-appendix-coverage.md](_completed/PW12-appendix-coverage.md)（形式モデル検証の調査範囲） |
| 子チケット | GA81・GB14・GB15・GB16・GB17・GC42・GD88・GD42・GD43・GD44・GC67・GB63・GB64・GB33・GB45・GB91・GD90・PR77・PR83・PR95・GD05・PR86・PR87・PR97 |
| 状態 | done |
| 起票 | 2026-12-24（Lean 4 と F* の形式モデル検証 3 回（`GA62`〜`GA88`・`GD80`〜`GE11`・`PR74`〜`PR75`）と 71 領域網羅調査（`GA89`〜`GD79`・`PB53`〜`PB54`・`PR76`〜`PR97`）の全未着手 `todo` 369 件を、優先度×機能領域ごとに 15〜28 件のキリの良い実装単位 `PW12`〜`PW28` へ再編成。調査範囲は [PW12-appendix-coverage.md](_completed/PW12-appendix-coverage.md) を参照） |
| 承認 | 不要（承認が要った子チケットは、2026-12-24 にすべて承認済み。D-75: GD43・GB64・GB45・GB91・GD05） |
| 改善する劣位 | 安全なレコード複合代入・共有参照保持値の移動・直列コールバック・`Owned.Function` パターン・パイプ段が拒否され、また一部のパターンやパイプで不要な複製や検査時間の爆発が起きる |
| 手本にする既存実装 | [PW08](_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md)・[PW10](_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md)・[PW11](_completed/PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md)（ファイル非重複レーンによるバッチトレイン実装と独立健全性レビュー） |
| 主な影響ファイル | `src/ownership/checker_body.rs`（9 件）、`docs/architecture/04-ownership-and-lowering.md`（7 件）、`docs/language/01-overview-and-declarations.md`（6 件）、`docs/language/03-types-and-memory.md`（5 件）、`src/check.rs`（5 件）、`src/check/checker_expr.rs`（5 件）、`src/ownership_control.rs`（5 件）、`src/ownership.rs`（5 件）、`tests/ownership.rs`（5 件）、`docs/architecture/03-frontend-and-types.md`（3 件）、`docs/language/05-control-and-expressions.md`（3 件）、`src/call_specialization.rs`（3 件）。共有合成ホットスポット（`_features/README.md`・`_perfs/README.md`・`docs/language.md`・`docs/architecture.md`）はトレイン統合コミットで一括更新する（G70） |
| 計測対象 | 性能の子チケット（`PR77`・`PR83`・`PR95`・`PR86`・`PR87`・`PR97`）は、それぞれの「現状」の計測を前後で比べる。不具合の修正は D-75〜D-77 に従い、今正しく動くプログラムの速度・メモリ・コードサイズを悪化させないことを確かめる |

## 実装者向け早見

- このチケットは **Wave 18（PW18）の親チケット**です。優先度 **P2** のうち「**所有権・借用検査の誤拒否と解放順序・コピー省略・借用検査計算量の改善**」に属する子チケット **24 件**を束ねています。
- 全未着手 `todo` 369 件は、優先度順（P0: `PW12`〜`PW13`、P1: `PW14`〜`PW17`、P2: `PW18`〜`PW23`、P3: `PW24`〜`PW28`）かつ機能領域ごとに 17 個の Wave に分割しています（D1）。
- 「依存」のない子チケットは互いに独立して着手でき、同じファイル群を触るものだけ下の「レーン」の順に直列マージします。並列作業の前に `node scripts/repo-kb.mjs train --limit 24 --lanes <K>` でファイル非重複を確認してください（D2）。
- すべての修正は [GUIDE.md D-75〜D-77](../_features/GUIDE.md#d-75-性能を優先した決定の承認gc34-など-72-件) の性能最優先方針に従います。今正しく動くプログラムの実行命令数・メモリ使用量・確保回数・コードサイズを増やさない形を保ってください。

## 目的

1. `let mut` フィールド複合代入、再借用中の共有参照保持値の move、直列コールバック転送、一時値オプショナル添字、アダプタ経由コールバック保存、`Owned.Function` パターン/リスト分解、`Capture` 制約検査、文内最終使用後の借用終了、パイプ段の引数検査、`Arena` ブラケット書き込みガードを正す。
2. 標準ライブラリ内ラムダ所有権エラーとタプル代入診断の位置・内部名表示を改善する。
3. 解放順序の仕様・実装整合（`GB33`・`GB45`・`GB91`）、自己末尾転送・パイプ・`Iter.unfold`・リスト `tail` ループ・簡約インラインラムダの不要複製除去、および型走査メモ化・重複 loan 抑制・入れ子 OR パターン所有権検査の計算量改善を行う。

## 着手条件と停止条件

### 着手条件

- `main` の最新の `ci.yml` が成功していること。
- 着手する子チケットの再現プログラムが、その時点のコンパイラでも再現すること。先行する修正ですでに解消していた場合は、解消したコミットと回帰テストを子チケットに記録して閉じること。
- 別 Wave にある前提チケット（GD42 は [PW13](_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) の [GD64](../_features/_completed/GD64-operand-of-operator-not-borrowed.md)、PR97 は [PW13](_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) の [GD65](../_features/_completed/GD65-pattern-copy-kept-as-view.md)）を先に `main` へ着地させてから、該当する子チケットに着手すること。
- 先行する優先度の Wave（`PW12`〜`PW17`）と同じファイルを変更するチケットは、先行 Wave 側の該当チケットが `main` にマージされた後に着手すること。

### 停止条件

- **S1**: 子チケットの修正で、今受理されて正しく動いているプログラムが拒否されるか結果が変わる場合（承認済みの仕様変更を除く）、または D-75〜D-77 に反する性能退行が見つかった場合。そのチケットをトレインから外し、測定値を添えて `blocked` にする。
- **S2**: バッチトレインの CI で 1 つの子チケットだけが失敗する場合。`git rebase --onto` でそのコミットを切り離し、健全なコミット群を先に着地させる（G70）。

## 現状と計測

再現手順・形式モデルの反例（`<ID>-appendix-model.md`）・根本原因の位置は各子チケットの「現状」にあります。

| ID | 種別 | 内容 | 優先 | 規模 |
| --- | --- | --- | --- | --- |
| [GA81](../../_features/_completed/GA81-compound-assignment-to-let-mut-record-field.md) | 所有権検査の誤拒否 | `let mut` レコードのフィールドへの複合代入（`o.n += 1`、`report.title += "x"`）で、所有権検査がレコード全体をガードし、`string` フィールドの古い値をムーブ済みにするため、仕様が受理するプログラムを `E1014`・`E1012` で拒否する | P2 | S |
| [GB14](../../_features/_completed/GB14-move-of-shared-reference-holder-rejected-while-reborrowed.md) | 正しいプログラムの拒否。move の検査が、共有借用と排他借用を区別しない | 同じ共有参照をほかの場所でも借りていると、その参照を持つ値を move できず、`parts = Vec.add text parts` のような安全なコードが `E1014` になる | P2 | S |
| [GB15](../../_features/_completed/GB15-serial-callback-forwarding-and-list-fold-rejected.md) | 正しいプログラムの拒否。直列に実行されるコールバックを見分ける判定の不足 | コールバックを `Array.iter` に渡すだけの関数と、`List.map`・`List.fold` に、外側の `let mut` を変えるラムダを渡すと拒否される | P2 | S |
| [GB16](../../_features/_completed/GB16-optional-index-of-temporary-rejected.md) | 正しいプログラムの拒否。オプショナル添字の変換が、一時値を早く終わらせる | 関数の結果やリテラルに `?[k]`・`k?@[…]` を使うと、要素が `Copy` でも `E1013` になる | P2 | S |
| [GB17](../../_features/_completed/GB17-stored-callback-through-adapter-rejected-as-local-borrow.md) | 正しいプログラムの拒否。書き込みの事実の「参照」と「参照の先の中身」の取り違え | 引数をセルに保存する関数の部分適用をレコードのフィールドに入れて `hold.set f` と呼ぶと、局所値の借用を渡していないのに `E1013` で拒否される | P2 | M |
| [GC42](../../_features/_completed/GC42-declared-capture-constraint-not-checked-at-calls.md) | 型検査。宣言した制約の検査の抜け | 関数の型に書いた `Capture<'a>` が呼び出しで検査されず、`Rc` や `Drop` 型の値を渡しても受理される | P2 | S |
| [GD88](../../_features/_completed/GD88-arena-bracket-write-without-base-guard.md) | 所有権検査の誤受理・評価順 | `Arena` の要素へのブラケット形の書き込み `g[key].f = v` が、キーの評価中にベースへガードを置かず、キーで `g` を排他借用・代入するプログラムを `E1014` にしないで受理する | P2 | S |
| [GD42](../../_features/_completed/GD42-borrow-ends-after-last-use-within-a-statement.md) | 借用検査の誤った拒否。A: 借用が終わる位置の決め方、B: 借用を 1 つも持たない参照の扱い | 参照を最後に使った後、同じ文の中で元の変数を書き換えると `E1014`、`None` で始めた変数から参照を取り出すと `E1013` になり、正しいプログラムが拒否される | P2 | M |
| [GD43](../../_features/_completed/GD43-pipe-stage-checked-like-a-direct-call.md) | 誤った拒否。A: パイプを実引数にしたときの型の決め方、B: パイプの段が一時値を貸す条件 | 参照を返すパイプを `ref T` の引数に書くと `E1003`、パイプの右辺に文字列リテラルやラムダを渡すと `E1013` になり、同じ意味の関数呼び出しと違って拒否される | P2 | M |
| [GD44](../../_features/_completed/GD44-tuple-assign-position-and-internal-names-in-diagnostics.md) | A: 診断とデバッグ情報の位置の誤り、B: 診断に内部の名前が表示される | タプル代入 `(a, b) = deref pair` の借用エラーとデバッガーの行がファイルの先頭（1 行 1 列）になり、`E1031` などの診断が `Main.$instance.161.drop` のような内部の名前を表示する | P2 | S |
| [GC67](../../_features/_completed/GC67-std-lambda-ownership-errors-without-call-site.md) | 診断。位置の欠落 | `Seq.of_iter` のように、標準ライブラリの関数の中のラムダで所有権エラーが見つかると、利用者の呼び出しの位置がどこにも示されない | P2 | S |
| [GB63](../../_features/_completed/GB63-pattern-view-of-owned-function-rejected.md) | 仕様が受理すると書いているプログラムの拒否。型が借用を持つかの判定の誤り | 借用した `Maybe`・リスト・配列の中の `Owned.Function` を、パターンで変数に束縛すると `E1012` で拒否される | P2 | S |
| [GB64](../../_features/_completed/GB64-consuming-list-arm-rejects-owned-functions.md) | 仕様が受理すると書いているプログラムの拒否）と、仕様の記載漏れ（関数値を持つ要素の扱い | 所有する `Owned.Function` のリストを `job :: rest` で分解すると、消費する腕にならず `E1012` で拒否される | P2 | S |
| [GB33](../../_features/_completed/GB33-simplifier-drop-order-when-a-later-argument-jumps.md) | 値の解放の順。呼び出しをブロックへ展開する条件の漏れ | 後ろの引数の中で `return` などで抜けると、既定の最適化で、評価を終えた引数の解放の順が変わる | P2 | S |
| [GB45](../../_features/_completed/GB45-maybe-result-blocks-keep-arc-owners-and-drop-time.md) | 観測できる値と、解放の時点。ビルダーの操作をインライン展開する条件の漏れ | `Maybe { }` と `Result { }` のブロックは、捕捉した `Arc` の所有者の数と `Drop` の動く時点が、同じ処理を `Maybe.map` や自作のビルダーで書いたときと違う | P2 | S |
| [GB91](../../_features/_completed/GB91-drop-order-spec-and-implementation-mismatches.md) | `Drop` の実行順。A〜C は実装の誤り、D・E と B の一部は仕様の記述の誤り | 値を解放する時点か順序が、仕様の文と実際の動作で 5 か所違い、そのうち 2 か所は最適化レベルで順序が変わる | P2 | L |
| [GD90](../../_features/_completed/GD90-self-tail-forwarded-argument-listed-as-copy.md) | 検査の誤り・有効なプログラムの拒否 | 自己末尾呼び出しでそのまま転送する関数値の実引数を、実際には作らない複製として数え、`@no_alloc`・`@no_copy` の誤った `E1031` と誤った `W1006` を出す | P2 | S |
| [PR77](PR77-pipeline-last-use-copies.md) | 性能の不具合（最後の使用の解析が、パイプの左辺と、パイプで貸した変数を扱わない） | `xs = xs \|> Array.update_at i v` と書くと、呼び出しの形では起きない配列全体の複製が、更新のたびに起きる | P2 | S |
| [PR83](PR83-iter-unfold-clones-step-closure.md) | 性能の不具合（関数値の不要な複製） | `Iter.unfold` が 1 歩ごとにステップ関数の環境を複製し、捕捉した配列の長さに比例する時間とメモリを使う | P2 | S |
| [PR95](PR95-list-tail-consumed-in-loops-copies-the-rest.md) | 性能。仕様が約束する move が起きず、複製が残る | `while let head :: tail = todo do` の本体で `todo = tail` と書いてリストを先頭から処理すると、1 要素ごとに残りのリストがすべて複製され、時間とメモリ確保が要素数の 2 乗で増える | P2 | S |
| [GD05](../../_features/_completed/GD05-simplify-inlined-lambda-copies.md) | 最適化。インライン展開の後の「1 回だけ使う変数」の判定が、展開の前の判定と違う | 配列を受け取るローカルのラムダを簡約がインライン展開すると、`@no_copy` の検査を通った関数が `-O1` 以上で配列全体を複製し、`Arc.strong_count` の値も変わる | P2 | S |
| [PR86](PR86-type-walks-without-memo.md) | コンパイル時間。型の走査の結果を記憶していない | 型の性質を調べる処理が、同じ型を経路の数だけ調べ直し、型が 1 段深くなるごとに `tsuzuri check` の時間が 2 倍近くになる | P2 | M |
| [PR87](PR87-borrow-checker-duplicate-loans.md) | コンパイル時間。所有権検査が、同じ場所の借用をまとめていない | 借用した引数のどちらかを返す関数の結果を続けて使うと、同じ場所の借用が増え続け、`tsuzuri check` の時間が 1 行ごとに約 2.8 倍になる | P2 | M |
| [PR97](PR97-nested-or-patterns-exponential-ownership-check.md) | コンパイル時間。所有権検査がアームの本体を候補ごとに調べ直す | 変数を束縛する OR パターンが重なるたびに `tsuzuri check` の時間が候補の数だけ掛け合わされ、`let A n \| B n \| C n \| D n = … else return` を 7 行続けた正しい関数が `E1017` で拒否される | P2 | M |

## 仕様

### レーン

同じレーンの子チケットは変更ファイルや周辺ロジックが重なるため、表の順にコミット・統合します。異なるレーンを並列 Worktree で進める際は、共有ホットスポット（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`）を各レーンでは編集せず、章原稿（`docs/language/*.md`・`docs/architecture/*.md`・`std/tensor/*.part`）と `_completed/` への移動のみを行い、統合ブランチの最終コミットで一括合成します（G70）。

| レーン | 子チケット（着手の順） | 主に変えるファイル |
| --- | --- | --- |
| 借用検査の誤拒否と制約: 複合代入・共有参照移動・直列コールバック・アダプタ・`Arena` ガード | [GA81](../../_features/_completed/GA81-compound-assignment-to-let-mut-record-field.md) → [GB14](../../_features/_completed/GB14-move-of-shared-reference-holder-rejected-while-reborrowed.md) → [GB15](../../_features/_completed/GB15-serial-callback-forwarding-and-list-fold-rejected.md) → [GB16](../../_features/_completed/GB16-optional-index-of-temporary-rejected.md) → [GB17](../../_features/_completed/GB17-stored-callback-through-adapter-rejected-as-local-borrow.md) → [GC42](../../_features/_completed/GC42-declared-capture-constraint-not-checked-at-calls.md) → [GD88](../../_features/_completed/GD88-arena-bracket-write-without-base-guard.md) | `src/ownership/checker_body.rs`、`src/check.rs`、`src/check/checker_expr.rs`、`docs/architecture/04-ownership-and-lowering.md`、`docs/language/03-types-and-memory.md`、`src/check_std_template.rs` |
| 借用検査と診断: 文内借用終了・パイプ段・`Owned.Function` パターンとリスト・診断位置 | [GD42](../../_features/_completed/GD42-borrow-ends-after-last-use-within-a-statement.md) → [GD43](../../_features/_completed/GD43-pipe-stage-checked-like-a-direct-call.md) → [GD44](../../_features/_completed/GD44-tuple-assign-position-and-internal-names-in-diagnostics.md) → [GC67](../../_features/_completed/GC67-std-lambda-ownership-errors-without-call-site.md) → [GB63](../../_features/_completed/GB63-pattern-view-of-owned-function-rejected.md) → [GB64](../../_features/_completed/GB64-consuming-list-arm-rejects-owned-functions.md) | `src/ownership_control.rs`、`docs/language/03-types-and-memory.md`、`docs/language/05-control-and-expressions.md`、`src/check/checker_expr.rs`、`src/ownership.rs`、`src/ownership/checker_body.rs` |
| 解放順序の整合と不要複製の除去（`copies`・`last_use`・簡約インライン） | [GB33](../../_features/_completed/GB33-simplifier-drop-order-when-a-later-argument-jumps.md) → [GB45](../../_features/_completed/GB45-maybe-result-blocks-keep-arc-owners-and-drop-time.md) → [GB91](../../_features/_completed/GB91-drop-order-spec-and-implementation-mismatches.md) → [GD90](../../_features/_completed/GD90-self-tail-forwarded-argument-listed-as-copy.md) → [PR77](PR77-pipeline-last-use-copies.md) → [PR83](PR83-iter-unfold-clones-step-closure.md) → [PR95](PR95-list-tail-consumed-in-loops-copies-the-rest.md) → [GD05](../../_features/_completed/GD05-simplify-inlined-lambda-copies.md) | `docs/architecture/04-ownership-and-lowering.md`、`docs/language/01-overview-and-declarations.md`、`src/call_specialization.rs`、`src/last_use.rs`、`docs/architecture/01-overview-and-principles.md`、`src/llvm_simplify.rs` |
| 型走査メモ化と借用検査のコンパイル時間計算量 | [PR86](PR86-type-walks-without-memo.md) → [PR87](PR87-borrow-checker-duplicate-loans.md) → [PR97](PR97-nested-or-patterns-exponential-ownership-check.md) | `docs/architecture/03-frontend-and-types.md`、`src/ownership_control.rs`、`src/ownership.rs`、`src/ownership/checker_body.rs`、`src/check.rs`、`src/recursive.rs` |

## 受け入れ条件

- [x] 子チケット 24 件が完了し、それぞれの受け入れ条件を満たして `_completed/` に移動されている（トレインから外すチケットがある場合は、理由と状態を記録する）。
- [x] 各子チケットの再現プログラムがすべて回帰テストとして `tests/` に追加されている。
- [x] ローカル T2 検証、`node scripts/check-pr-ready.mjs`、および必要な `ci:*` ラベルを含む CI がすべて通過している。
- [x] 公開文書（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`・`tsuzuri-docs`）が修正後の動作と同期している。

## 決定事項

- **D1**（2026-12-24、利用者の指示による再編成）: 全未着手 `todo` 369 件を、巨大 Wave を避けて優先度×機能領域ごとに 15〜28 件のキリの良い Wave（`PW12`〜`PW28` の全 17 Wave）へ再編成する。子チケット間の明示的な前提依存が優先度をまたぐ箇所（`GC61 → GC56`、`GC79 → GC77`、`GA77 → GB89 → GD14`）は先行側の Wave に同梱し、Wave 番号順（`PW12 → … → PW28`）だけで依存が逆転しない DAG にする。
- **D2**（既定案）: 子チケットの `依存` 欄には前の Wave の親 ID を入れず、真に前提となる個別チケットのみを書く。これにより `node scripts/repo-kb.mjs train` が個別チケットの完了状態から即座に並列レーンを計算できる。
- **D3**（既定案）: 各子チケットの修正と同じコミットに再現プログラムの回帰テストを含め、1 チケット = 1 自己完結コミットのバッチトレイン（G70）で着地させる。
