# PW13: Wave 13: 所有権・借用検査・パターン分解・`dyn`・`Seq` のメモリ安全性を直す（P0 の 13 件＋前提 P1 の 2 件、計 15 件の一括実装）

| 項目 | 内容 |
| --- | --- |
| ID | PW13 |
| 分類 | Wave（実装単位の親チケット。優先度 P0 × 機能領域「所有権・借用検査・パターン分解・`dyn`・`Seq` のメモリ安全性」） |
| 優先度 | P0（借用検査の規則の抜けや `dyn`・`Seq`・パターン分解の下降欠陥により、解放済みメモリや変更不能領域へのアクセスが `check` を通る（直接の前提になる P1 の `GC61`・`GC79` を含む）） |
| 規模 | XL（子チケット 15 件：S 11 件・M 4 件） |
| 依存 | [GA69](../../_features/_completed/GA69-region-contract-stores-borrow-of-temporary.md), [GA74](../../_features/_completed/GA74-serial-callback-analysis-skips-active-pattern-steps.md), [GC46](../../_features/_completed/GC46-store-memo-key-skips-second-callback-call.md), [GD62](../../_features/_completed/GD62-recursive-and-list-move-functions-lose-stored-borrows.md), [GD63](../../_features/_completed/GD63-chosen-references-and-shares-lose-borrows-early.md), [GD64](../../_features/_completed/GD64-operand-of-operator-not-borrowed.md), [GC34](../../_features/_completed/GC34-operator-result-drops-operand-borrows.md), [GD48](../../_features/_completed/GD48-reject-writes-through-shared-references.md), [GA89](../../_features/_completed/GA89-list-literal-element-moved-without-relocation.md), [GD65](../../_features/_completed/GD65-pattern-copy-kept-as-view.md), [GC61](../../_features/_completed/GC61-dyn-slot-store-facts-by-vtable-slot.md), [GC56](../../_features/_completed/GC56-dyn-slot-adapter-parameter-count.md), [GC55](../../_features/_completed/GC55-dyn-method-callback-frees-stack-environment.md), [GC79](../../_features/_completed/GC79-seq-hidden-state-capture-check.md), [GC77](../../_features/_completed/GC77-captured-seq-closure-clone-calls-null.md) |
| 後続 | – |
| 関連 | [PW12](PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md)（前の Wave）、[PW14](../PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md)（次の Wave）、[PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md)・[PW07](PW07-wave7-general-mechanisms-for-functional-style-parity.md)、[PW12-appendix-coverage.md](PW12-appendix-coverage.md)（形式モデル検証の調査範囲） |
| 子チケット | GA69・GA74・GC46・GD62・GD63・GD64・GC34・GD48・GA89・GD65・GC61・GC56・GC55・GC79・GC77 |
| 状態 | done |
| 起票 | 2026-12-24（Lean 4 と F* の形式モデル検証 3 回（`GA62`〜`GA88`・`GD80`〜`GE11`・`PR74`〜`PR75`）と 71 領域網羅調査（`GA89`〜`GD79`・`PB53`〜`PB54`・`PR76`〜`PR97`）の全未着手 `todo` 369 件を、優先度×機能領域ごとに 15〜28 件のキリの良い実装単位 `PW12`〜`PW28` へ再編成。調査範囲は [PW12-appendix-coverage.md](PW12-appendix-coverage.md) を参照） |
| 承認 | 不要（承認が要った子チケットは、2026-12-24 にすべて承認済み。D-75: GC34） |
| 改善する劣位 | 借用検査の格納追跡・演算子オペランド借用・共有参照経由の書き込み拒否・パターン `Copy` ビュー・`dyn` と `Seq` の環境管理に抜けがあり、安全なコードのメモリ安全性が保証されない |
| 手本にする既存実装 | [PW08](PW08-wave8-defects-found-by-the-functional-style-audit.md)・[PW10](PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md)・[PW11](PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md)（ファイル非重複レーンによるバッチトレイン実装と独立健全性レビュー） |
| 主な影響ファイル | `docs/architecture/04-ownership-and-lowering.md`（8 件）、`src/ownership/checker_body.rs`（8 件）、`src/ownership/call_facts.rs`（5 件）、`docs/architecture/03-frontend-and-types.md`（4 件）、`docs/language/03-types-and-memory.md`（4 件）、`src/ownership.rs`（4 件）、`tests/features.mjs`（4 件）、`src/ownership/tests.rs`（3 件）、`src/polymorph/specializer.rs`（3 件）、`tests/ownership.rs`（3 件）、`src/check.rs`（2 件）、`src/ownership_control.rs`（2 件）。共有合成ホットスポット（`_features/README.md`・`_perfs/README.md`・`docs/language.md`・`docs/architecture.md`）はトレイン統合コミットで一括更新する（G70） |
| 計測対象 | なし（性能の向上は主張しない。D-75〜D-77 の方針に従い、今正しく動くプログラムの命令数・使用メモリ・確保回数・コードサイズを増やさないことを子チケットの受け入れ条件で確かめる） |

## 実装者向け早見

- このチケットは **Wave 13（PW13）の親チケット**です。優先度 **P0** のうち「**所有権・借用検査・パターン分解・`dyn`・`Seq` のメモリ安全性**」に属する子チケット **15 件**を束ねています。
- 全未着手 `todo` 369 件は、優先度順（P0: `PW12`〜`PW13`、P1: `PW14`〜`PW17`、P2: `PW18`〜`PW23`、P3: `PW24`〜`PW28`）かつ機能領域ごとに 17 個の Wave に分割しています（D1）。
- 「依存」のない子チケットは互いに独立して着手でき、同じファイル群を触るものだけ下の「レーン」の順に直列マージします。並列作業の前に `node scripts/repo-kb.mjs train --limit 15 --lanes <K>` でファイル非重複を確認してください（D2）。
- すべての修正は [GUIDE.md D-75〜D-77](../../_features/GUIDE.md#d-75-性能を優先した決定の承認gc34-など-72-件) の性能最優先方針に従います。今正しく動くプログラムの実行命令数・メモリ使用量・確保回数・コードサイズを増やさない形を保ってください。

## 目的

1. リージョン契約・直列コールバック・再帰/リスト関数・条件選択・コールバックメモ化で、格納または返却された借用を見落とさないようにする。
2. 共有参照越しの書き込み・左オペランド未借用・演算子結果の借用脱落を借用検査と型検査で確実に防ぐ。
3. リストリテラル分解と 2 段パターン `Copy` ビュー、`dyn` メソッドのアダプタ/環境、`Seq` 隠蔽状態の `Capture` 検査と複製関数を健全にする。

## 着手条件と停止条件

### 着手条件

- `main` の最新の `ci.yml` が成功していること。
- 着手する子チケットの再現プログラムが、その時点のコンパイラでも再現すること。先行する修正ですでに解消していた場合は、解消したコミットと回帰テストを子チケットに記録して閉じること。
- 先行する優先度の Wave（`PW12`〜`PW12`）と同じファイルを変更するチケットは、先行 Wave 側の該当チケットが `main` にマージされた後に着手すること。

### 停止条件

- **S1**: 子チケットの修正で、今受理されて正しく動いているプログラムが拒否されるか結果が変わる場合（承認済みの仕様変更を除く）、または D-75〜D-77 に反する性能退行が見つかった場合。そのチケットをトレインから外し、測定値を添えて `blocked` にする。
- **S2**: バッチトレインの CI で 1 つの子チケットだけが失敗する場合。`git rebase --onto` でそのコミットを切り離し、健全なコミット群を先に着地させる（G70）。

## 現状と計測

再現手順・形式モデルの反例（`<ID>-appendix-model.md`）・根本原因の位置は各子チケットの「現状」にあります。

| ID | 種別 | 内容 | 優先 | 規模 |
| --- | --- | --- | --- | --- |
| [GA69](../../_features/_completed/GA69-region-contract-stores-borrow-of-temporary.md) | メモリ安全性・所有権検査 | `ref mut {r} T {s}` へ入力を格納する関数に一時値を貸す呼び出しを `Checker::store_arguments` が受理し、解放後の値を読み出すプログラムが `check` を通る | P0 | S |
| [GA74](../../_features/_completed/GA74-serial-callback-analysis-skips-active-pattern-steps.md) | メモリ安全性・所有権検査 | 直列コールバックの解析が `match` のパターンに書いたアクティブパターン認識関数の呼び出しを調べず、コールバックの複製の返却・重複渡し・再入でも `E1005` にならないので、解放後のヒープ領域を読むプログラムが `check` を通る | P0 | S |
| [GC46](../../_features/_completed/GC46-store-memo-key-skips-second-callback-call.md) | メモリ安全性。借用検査が「調べ済みの呼び出し」を見分ける鍵の不足 | 高階関数がコールバックを 2 通りの引数で呼ぶと、借用検査が片方の呼び出しを調べず、ロックの外に残した参照から解放済みのメモリを読む | P0 | S |
| [GD62](../../_features/_completed/GD62-recursive-and-list-move-functions-lose-stored-borrows.md) | メモリ安全性。借用検査が、検査に失敗した関数の呼び出しを「何も書き込まない」とみなす条件の誤り | 再帰する関数やリストを分解する関数が、引数の借用を `ref mut` の引数の先に書き込むと、呼び出し側の検査がその書き込みを見落とし、解放した文字列を読むプログラムを受理する | P0 | M |
| [GD63](../../_features/_completed/GD63-chosen-references-and-shares-lose-borrows-early.md) | メモリ安全性。借用検査が、値がまだ持っている借用を捨てる条件の誤り | 引数の先から読んだ参照と別の引数を `if` で選ぶ関数を呼ぶと、検査が借用を忘れ、解放した文字列を読むプログラムを受理する（借用を早く終わらせる誤りがほかに 3 つある） | P0 | M |
| [GD64](../../_features/_completed/GD64-operand-of-operator-not-borrowed.md) | メモリ安全性。借用検査が左のオペランドの借用を記録しない | 参照か関数値を持つ型の `a == b` や `a + b` で、右のオペランドが `a` を move・代入・排他借用しても受理され、解放済みのメモリか書き換わった値を読む | P0 | S |
| [GC34](../../_features/_completed/GC34-operator-result-drops-operand-borrows.md) | メモリ安全性。算術演算子の結果に残るオペランドの借用を、借用検査が落とす | 利用者の型の `a + b` の結果がオペランドへの参照を残しても受理され、一時値のオペランドは破棄された後に読まれて異常終了し、変数のオペランドは後の代入で結果を変える | P0 | M |
| [GD48](../../_features/_completed/GD48-reject-writes-through-shared-references.md) | メモリ安全性。借用検査と型検査が、共有参照を通した代入と排他借用を受理する | 共有参照を、`ref mut` と一緒に貸すか、`ref mut` のレコードか `let mut` の変数に入れると、`view[0] = 9` が拒否されず、変更できない値が書き換わるか、解放後のメモリを読むか、異常終了する | P0 | S |
| [GA89](../../_features/_completed/GA89-list-literal-element-moved-without-relocation.md) | メモリ安全性。スタックに置いた値をヒープへ移す処理の漏れ | リストリテラルを `first :: _` などで分解し、要素か `tail` を move すると、文字列の定数かスタックのメモリを解放して、プログラムが異常終了する | P0 | S |
| [GD65](../../_features/_completed/GD65-pattern-copy-kept-as-view.md) | A・B: メモリ安全性。パターンが束縛する Copy の値の複製を省く条件の誤り。C: 正しいプログラムの拒否 | パターンを 2 段に分けるかアクティブパターンを使うと、取り出した `[i64]` などの Copy の値が複製されず、元の値を move するか置き換えた後に解放済みのメモリを読む（消費する腕の中では、2 段目で取り出した値の move が `E1012` になる） | P0 | M |
| [GC61](../../_features/_completed/GC61-dyn-slot-store-facts-by-vtable-slot.md) | メモリ安全性。借用検査が、`dyn` のメソッドの呼び出し先を引数の数で探す。同じ誤りで、安全なプログラムも拒否する | 引数の一部だけを名前で受け取るインスタンスの `dyn` のメソッドが参照を格納しても借用検査が見落とし、解放済みのメモリを読むプログラムが受理される | P1 | S |
| [GC56](../../_features/_completed/GC56-dyn-slot-adapter-parameter-count.md) | 誤った値とメモリ安全性。vtable のアダプターの型が、ディスパッチの呼び出しの型と違う | インスタンスがメソッドの引数の一部だけを名前で受け取り、残りを受け取る関数を返すと、`dyn` の値で呼んだ結果がメモリのアドレスになるか、異常終了する | P0 | S |
| [GC55](../../_features/_completed/GC55-dyn-method-callback-frees-stack-environment.md) | メモリ安全性。関数値の環境をスタックに置く条件と、捕捉した値を借用で渡す条件の誤り | `dyn` のメソッドにラムダ式を渡すと、スタックにある環境が `free` され、`dyn` のメソッドの部分適用を関数値として呼ぶと、捕捉した値が 2 回解放される | P0 | S |
| [GC79](../../_features/_completed/GC79-seq-hidden-state-capture-check.md) | メモリ安全性。データ競合。`Seq` が隠す値の `Capture` の検査の抜け | `Rc` を状態に持つ `Seq` を別の tzroutine へ渡しても拒否されず、所有者の数の更新が競合して、解放したメモリを読む | P1 | S |
| [GC77](../../_features/_completed/GC77-captured-seq-closure-clone-calls-null.md) | メモリ安全性。`Seq` の状態のボックスを複製する関数の抜け | `Seq.map` や `Seq.unfold` の列を捕捉した関数値を 2 回呼び出すか複製すると、null を呼び出して異常終了するか、何も出力せずに終了コード 0 で終わる | P0 | S |

## 仕様

### レーン

同じレーンの子チケットは変更ファイルや周辺ロジックが重なるため、表の順にコミット・統合します。異なるレーンを並列 Worktree で進める際は、共有ホットスポット（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`）を各レーンでは編集せず、章原稿（`docs/language/*.md`・`docs/architecture/*.md`・`std/tensor/*.part`）と `_completed/` への移動のみを行い、統合ブランチの最終コミットで一括合成します（G70）。

| レーン | 子チケット（着手の順） | 主に変えるファイル |
| --- | --- | --- |
| 借用検査: リージョン契約・直列コールバック・メモ鍵・未収束関数・早期借用消失 | [GA69](../../_features/_completed/GA69-region-contract-stores-borrow-of-temporary.md) → [GA74](../../_features/_completed/GA74-serial-callback-analysis-skips-active-pattern-steps.md) → [GC46](../../_features/_completed/GC46-store-memo-key-skips-second-callback-call.md) → [GD62](../../_features/_completed/GD62-recursive-and-list-move-functions-lose-stored-borrows.md) → [GD63](../../_features/_completed/GD63-chosen-references-and-shares-lose-borrows-early.md) | `src/ownership/checker_body.rs`、`docs/architecture/04-ownership-and-lowering.md`、`src/ownership.rs`、`src/ownership/call_facts.rs`、`docs/language/03-types-and-memory.md`、`src/ownership/tests.rs` |
| 借用検査: 演算子オペランドと結果の借用・共有参照を通した書き込み拒否 | [GD64](../../_features/_completed/GD64-operand-of-operator-not-borrowed.md) → [GC34](../../_features/_completed/GC34-operator-result-drops-operand-borrows.md) → [GD48](../../_features/_completed/GD48-reject-writes-through-shared-references.md) | `src/ownership/checker_body.rs`、`docs/architecture/04-ownership-and-lowering.md`、`docs/language/01-overview-and-declarations.md`、`docs/language/03-types-and-memory.md`、`src/check.rs`、`src/check/checker_expr.rs` |
| パターン分解とリストリテラル: ヒープ移送と `Copy` ビューの複製条件 | [GA89](../../_features/_completed/GA89-list-literal-element-moved-without-relocation.md) → [GD65](../../_features/_completed/GD65-pattern-copy-kept-as-view.md) | `docs/architecture/04-ownership-and-lowering.md`、`src/last_use.rs`、`src/llvm_frame.rs`、`src/ownership_control.rs`、`src/ownership/checker_body.rs`、`tests/features.mjs` |
| `dyn` ディスパッチ: vtable スロット格納事実・アダプタ引数数・スタック環境 | [GC61](../../_features/_completed/GC61-dyn-slot-store-facts-by-vtable-slot.md) → [GC56](../../_features/_completed/GC56-dyn-slot-adapter-parameter-count.md) → [GC55](../../_features/_completed/GC55-dyn-method-callback-frees-stack-environment.md) | `docs/architecture/03-frontend-and-types.md`、`docs/architecture/04-ownership-and-lowering.md`、`docs/language/03-types-and-memory.md`、`src/call_specialization.rs`、`src/check.rs`、`src/llvm_concurrency.rs` |
| `Seq` 状態クロージャ: 隠蔽状態の `Capture` 検査とボックス複製関数 | [GC79](../../_features/_completed/GC79-seq-hidden-state-capture-check.md) → [GC77](../../_features/_completed/GC77-captured-seq-closure-clone-calls-null.md) | `docs/architecture/03-frontend-and-types.md`、`docs/architecture/04-ownership-and-lowering.md`、`docs/language/05-control-and-expressions.md`、`src/llvm_tzroutine_stack.rs`、`src/llvm/emitter_builtins.rs`、`src/polymorph.rs` |

## 受け入れ条件

- [x] 子チケット 15 件が完了し、それぞれの受け入れ条件を満たして `_completed/` に移動されている（トレインから外すチケットがある場合は、理由と状態を記録する）。
- [x] 各子チケットの再現プログラムがすべて回帰テストとして `tests/` に追加されている。
- [x] ローカル T2 検証、`node scripts/check-pr-ready.mjs`、および必要な `ci:*` ラベルを含む CI がすべて通過している。
- [x] 公開文書（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`・`tsuzuri-docs`）が修正後の動作と同期している。

## 決定事項

- **D1**（2026-12-24、利用者の指示による再編成）: 全未着手 `todo` 369 件を、巨大 Wave を避けて優先度×機能領域ごとに 15〜28 件のキリの良い Wave（`PW12`〜`PW28` の全 17 Wave）へ再編成する。子チケット間の明示的な前提依存が優先度をまたぐ箇所（`GC61 → GC56`、`GC79 → GC77`、`GA77 → GB89 → GD14`）は先行側の Wave に同梱し、Wave 番号順（`PW12 → … → PW28`）だけで依存が逆転しない DAG にする。
- **D2**（既定案）: 子チケットの `依存` 欄には前の Wave の親 ID を入れず、真に前提となる個別チケットのみを書く。これにより `node scripts/repo-kb.mjs train` が個別チケットの完了状態から即座に並列レーンを計算できる。
- **D3**（既定案）: 各子チケットの修正と同じコミットに再現プログラムの回帰テストを含め、1 チケット = 1 自己完結コミットのバッチトレイン（G70）で着地させる。

## 実装と検証（2026-12-25）

- 3 並列ウォーム Worktree（Lane A: `GA69 -> GA74 -> GC46 -> GD62 -> GD63 -> GD64 -> GC34 -> GD48`、Lane B: `GA89 -> GD65 -> GC61 -> GC56 -> GC55`、Lane C: `GC79 -> GC77`）のバッチトレイン（G70）として、全 15 子チケットを 1 チケット = 1 完結コミットで実装・統合しました。
- PR #370（`train/pw13-wave-1`）の Copilot Round 1 指摘 4 件（`Value::non_direct_share`、`pointing_local(owner)`、`LOAN_DIRECT_SHARE` / `LoopSummary`、`scrutinee_is_stable_for_arm` の `memo`）を修正・回帰テスト化し、`GD62` × GA27 の `std` 内エラー重複防止（`Contract::in_std`）を追加しました。
- 遅延ホットスポット（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`・関連相対リンク）と `repo-kb` を本コミットで一括合成しました。
