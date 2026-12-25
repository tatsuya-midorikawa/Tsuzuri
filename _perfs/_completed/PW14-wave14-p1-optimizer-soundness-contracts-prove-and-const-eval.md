# PW14: Wave 14: 最適化パス（範囲入口・簡約器・ストリーム融合）・契約証明（`prove`）・純粋性・定数評価の欠陥を直す（P1 の 19 件＋関連 2 件、計 21 件の一括実装）

| 項目 | 内容 |
| --- | --- |
| ID | PW14 |
| 分類 | Wave（実装単位の親チケット。優先度 P1 × 機能領域「最適化パス（範囲入口・簡約器・ストリーム融合）・契約証明（`prove`）・純粋性・定数評価の欠陥修正」） |
| 優先度 | P1（最適化パスの残る異常終了・トラップ消失・寿命誤り、`tsuzuri prove` と純粋性検査の偽証明・迂回、コンパイル時評価の誤評価を直す（`GB89` の前提 `GA77` と直後に戻す `GD14` を含む）） |
| 規模 | XL（子チケット 21 件：S 19 件・M 2 件） |
| 依存 | [GA91](../../_features/_completed/GA91-let-rec-group-entry-facts.md), [GB85](../../_features/_completed/GB85-simplify-preserve-explicit-ref-temporary-lifetime.md), [GB87](../../_features/_completed/GB87-simplify-borrowed-callback-copy-dangles.md), [GA93](../../_features/_completed/GA93-callback-through-two-wrappers-invalid-ir.md), [GA94](../../_features/_completed/GA94-let-else-jump-in-value-block-invalid-ir.md), [GA76](../../_features/_completed/GA76-simplifier-unsubstituted-inlined-parameter-panics.md), [GB34](../../_features/_completed/GB34-simplifier-keeps-tail-call-kinds.md), [GA73](../../_features/_completed/GA73-fusion-ignores-exits-of-producer-and-consumer.md), [GD68](../../_features/_completed/GD68-fusion-moves-loop-header-pushes-past-exits.md), [GB88](../../_features/_completed/GB88-fusion-panics-on-new-element-type-and-lost-binding.md), [GA77](../../_features/_completed/GA77-fused-allocation-size-trap-kind.md), [GB89](../../_features/_completed/GB89-fusion-loses-negative-length-and-heap-limit-traps.md), [GD14](../../_features/_completed/GD14-fused-output-allocated-before-producer-traps.md), [GA66](../../_features/_completed/GA66-prove-smt-contract-div-and-pattern-bind.md), [GB05](../../_features/_completed/GB05-prove-ignores-traps-in-user-drop.md), [GB06](../../_features/_completed/GB06-prove-skips-generic-and-active-pattern-contracts.md), [GC97](../../_features/_completed/GC97-contract-tests-early-return.md), [GA64](../../_features/_completed/GA64-pure-rules-pipe-and-comprehension-bypass.md), [GC78](../../_features/_completed/GC78-pure-check-misses-element-instances.md), [GA65](../../_features/_completed/GA65-const-machine-fill-return-and-utf8-mask.md), [GC24](../../_features/_completed/GC24-type-level-const-comparisons-evaluated-at-64-bits.md) |
| 後続 | – |
| 関連 | [PW13](PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md)（前の Wave）、[PW15](../PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md)（次の Wave）、[PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md)・[PW07](PW07-wave7-general-mechanisms-for-functional-style-parity.md)、[PW12-appendix-coverage.md](PW12-appendix-coverage.md)（形式モデル検証の調査範囲） |
| 子チケット | GA91・GB85・GB87・GA93・GA94・GA76・GB34・GA73・GD68・GB88・GA77・GB89・GD14・GA66・GB05・GB06・GC97・GA64・GC78・GA65・GC24 |
| 状態 | done |
| 起票 | 2026-12-24（Lean 4 と F* の形式モデル検証 3 回（`GA62`〜`GA88`・`GD80`〜`GE11`・`PR74`〜`PR75`）と 71 領域網羅調査（`GA89`〜`GD79`・`PB53`〜`PB54`・`PR76`〜`PR97`）の全未着手 `todo` 369 件を、優先度×機能領域ごとに 15〜28 件のキリの良い実装単位 `PW12`〜`PW28` へ再編成。調査範囲は [PW12-appendix-coverage.md](PW12-appendix-coverage.md) を参照） |
| 承認 | 不要（承認が要った子チケットは、2026-12-24 にすべて承認済み。D-75: GD14） |
| 改善する劣位 | 複合条件での簡約器・融合パスのクラッシュやトラップ順序変化、`prove` と `pure def` の検査漏れ、`const` 評価の境界漏れが残っている |
| 手本にする既存実装 | [PW08](_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md)・[PW10](_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md)・[PW11](_completed/PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md)（ファイル非重複レーンによるバッチトレイン実装と独立健全性レビュー） |
| 主な影響ファイル | `docs/architecture/04-ownership-and-lowering.md`（9 件）、`tests/features.mjs`（8 件）、`src/fusion_law.rs`（7 件）、`src/llvm_simplify.rs`（7 件）、`tests/fixtures/simplify/Main.tz`（7 件）、`tests/fusion_law.rs`（7 件）、`src/llvm.rs`（4 件）、`tests/prove.rs`（3 件）、`tests/simplify.rs`（3 件）、`docs/language/05-control-and-expressions.md`（2 件）、`src/check.rs`（2 件）、`src/effects.rs`（2 件）。共有合成ホットスポット（`_features/README.md`・`_perfs/README.md`・`docs/language.md`・`docs/architecture.md`）はトレイン統合コミットで一括更新する（G70） |
| 計測対象 | なし（性能の向上は主張しない。D-75〜D-77 の方針に従い、今正しく動くプログラムの命令数・使用メモリ・確保回数・コードサイズを増やさないことを子チケットの受け入れ条件で確かめる） |

## 実装者向け早見

- このチケットは **Wave 14（PW14）の親チケット**です。優先度 **P1** のうち「**最適化パス（範囲入口・簡約器・ストリーム融合）・契約証明（`prove`）・純粋性・定数評価の欠陥修正**」に属する子チケット **21 件**を束ねています。
- 全未着手 `todo` 369 件は、優先度順（P0: `PW12`〜`PW13`、P1: `PW14`〜`PW17`、P2: `PW18`〜`PW23`、P3: `PW24`〜`PW28`）かつ機能領域ごとに 17 個の Wave に分割しています（D1）。
- 「依存」のない子チケットは互いに独立して着手でき、同じファイル群を触るものだけ下の「レーン」の順に直列マージします。並列作業の前に `node scripts/repo-kb.mjs train --limit 21 --lanes <K>` でファイル非重複を確認してください（D2）。
- すべての修正は [GUIDE.md D-75〜D-77](../../_features/GUIDE.md#d-75-性能を優先した決定の承認gc34-など-72-件) の性能最優先方針に従います。今正しく動くプログラムの実行命令数・メモリ使用量・確保回数・コードサイズを増やさない形を保ってください。

## 目的

1. `let rec` 入口範囲事実、簡約器の `ref` 一時値寿命・借りたコールバック・末尾呼び出し種別・未置換仮引数・値を返さない腕の不正 IR を直す。
2. ストリーム融合の脱出検査・型変更パニック・確保サイズトラップ種別（`GA77`）・負長/上限トラップ保持（`GB89`）と融合維持（`GD14`、D-75）を一体で仕上げる。
3. `tsuzuri prove` の契約内除算・`Drop` トラップ・総称/アクティブパターン契約・早期 `return` 契約テスト、`pure_rules.rs` のパイプ/内包表記/要素インスタンス検査、コンパイル時評価の `return` 境界と 64-bit 比較を正す。

## 着手条件と停止条件

### 着手条件

- `main` の最新の `ci.yml` が成功していること。
- 着手する子チケットの再現プログラムが、その時点のコンパイラでも再現すること。先行する修正ですでに解消していた場合は、解消したコミットと回帰テストを子チケットに記録して閉じること。
- 別 Wave にある前提チケット（GC97 は [PW12](PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) の [GD80](../../_features/_completed/GD80-ensures-index-check-removed-after-early-return.md)）を先に `main` へ着地させてから、該当する子チケットに着手すること。
- 先行する優先度の Wave（`PW12`〜`PW13`）と同じファイルを変更するチケットは、先行 Wave 側の該当チケットが `main` にマージされた後に着手すること。

### 停止条件

- **S1**: 子チケットの修正で、今受理されて正しく動いているプログラムが拒否されるか結果が変わる場合（承認済みの仕様変更を除く）、または D-75〜D-77 に反する性能退行が見つかった場合。そのチケットをトレインから外し、測定値を添えて `blocked` にする。
- **S2**: バッチトレインの CI で 1 つの子チケットだけが失敗する場合。`git rebase --onto` でそのコミットを切り離し、健全なコミット群を先に着地させる（G70）。

## 現状と計測

再現手順・形式モデルの反例（`<ID>-appendix-model.md`）・根本原因の位置は各子チケットの「現状」にあります。

| ID | 種別 | 内容 | 優先 | 規模 |
| --- | --- | --- | --- | --- |
| [GA91](../../_features/_completed/GA91-let-rec-group-entry-facts.md) | 誤った値とメモリ安全性。関数の入口で成り立つ事実を集める規則の誤り | `if` の両側からローカルな `let rec … and …` の別々の関数を呼ぶと、then 側で分かった値の範囲が else 側の値にも使われ、既定のビルドが誤った値を返すか配列の外を読み書きする | P1 | S |
| [GB85](../../_features/_completed/GB85-simplify-preserve-explicit-ref-temporary-lifetime.md) | メモリ安全性。型付き AST の簡約が、明示的な `ref (値)` の一時値の寿命を変える | `ref (値)` の一時値が、既定の最適化で、文の終わりを過ぎても解放されず、`Drop` が解放済みのメモリを読むか、デッドロックになる | P1 | S |
| [GB87](../../_features/_completed/GB87-simplify-borrowed-callback-copy-dangles.md) | メモリ安全性。型付き AST の簡約が、借りた関数値を、寿命の短いコピーに置き換える | 借りた関数 `ref f` をそのまま返す関数を呼ぶと、既定の最適化で、結果が解放済みのコピーを指し、呼び出すとクラッシュする | P1 | S |
| [GA93](../../_features/_completed/GA93-callback-through-two-wrappers-invalid-ir.md) | 受理済みのプログラムのビルドの失敗。簡約器が、参照の変数にクロージャの値を入れる | コールバックを `own` なしで受け取る関数を 2 段重ね、内側が `Array.map` などへ渡すと、既定の設定で無効な LLVM IR になり `E2002` で失敗する | P1 | S |
| [GA94](../../_features/_completed/GA94-let-else-jump-in-value-block-invalid-ir.md) | 受理済みのプログラムのビルドの失敗。値を返さないアームの扱いの誤り | 値を返すブロックの中で `let … else { continue }` か `else { break }` を書くと、既定の設定で無効な LLVM IR になり `E2002` で失敗する | P1 | S |
| [GA76](../../_features/_completed/GA76-simplifier-unsubstituted-inlined-parameter-panics.md) | コンパイラの panic・簡約パス | 簡約パスが、規則 H で残す腕と深さの上限に達したプレースでインライン展開した仮引数を置き換えず、`check` を通るプログラムが `-O1`〜`-O3` でコンパイラの panic（終了コード 101）になる | P1 | S |
| [GB34](../../_features/_completed/GB34-simplifier-keeps-tail-call-kinds.md) | 末尾呼び出しの種類。簡約器が、名前での呼び出しと関数値を介した呼び出しを書き換え合う | 既定の最適化で、捕捉のないローカルな `let rec` がループにならずスタックがあふれ、関数値を介した再帰呼び出しは逆にループになって `Drop` が早く動く | P1 | S |
| [GA73](../../_features/_completed/GA73-fusion-ignores-exits-of-producer-and-consumer.md) | 最適化・誤コンパイル | ストリーム融合が `return`・`break`・`continue` を前提の検査に入れておらず、`-O1`〜`-O3` でプロデューサのトラップが起きなくなるか、`-O0` と異なる値を返す | P1 | S |
| [GD68](../../_features/_completed/GD68-fusion-moves-loop-header-pushes-past-exits.md) | 最適化の誤り。ループの融合が、push の場所を調べる条件の漏れ | 配列を作るループの見出しかパターンの引数に `Vec.push_mut` があり、読むループが途中で抜けると、既定の設定で別の値になるか、コンパイラがパニックする | P1 | S |
| [GB88](../../_features/_completed/GB88-fusion-panics-on-new-element-type-and-lost-binding.md) | コンパイラのパニック。配列の融合が、コード生成の受け取れない型付き AST を作る | `Array.filter` の後に要素の型を変える `Array.map` と、作った配列を写して読み返す関数が、既定の設定でコンパイラのパニックになる | P1 | S |
| [GA77](../../_features/_completed/GA77-fused-allocation-size-trap-kind.md) | トラップの種別・報告位置 | ストリーム融合が残す確保サイズの検査のトラップに種別が付かず、`-O1`〜`-O3` で種別 4（`allocation size overflow`）が種別 10（`numeric runtime trap`）と報告される | P2 | S |
| [GB89](../../_features/_completed/GB89-fusion-loses-negative-length-and-heap-limit-traps.md) | 最適化の誤り。前の融合が残した長さの検査を、次の融合がトラップしない式として扱う | 配列の融合を重ねると、負の長さやメモリーの上限のトラップが消えるか、別のトラップが先に起きる | P1 | S |
| [GD14](../../_features/_completed/GD14-fused-output-allocated-before-producer-traps.md) | 最適化。融合がトラップの順序を変える | 配列を作る 2 つのループを融合すると、2 つ目の配列の確保が先に実行され、1 つ目のループのゼロ除算が確保の失敗として報告される | P3 | M |
| [GA66](../../_features/_completed/GA66-prove-smt-contract-div-and-pattern-bind.md) | 契約証明器 `prove` | `src/prove_smt.rs` が契約内ヘルパー展開で `in_contract` を消してゼロ除算契約を誤って `proved` にし、`PatternStep::Bind` が `test_path` を無視して偽の反例を出す | P1 | S |
| [GB05](../../_features/_completed/GB05-prove-ignores-traps-in-user-drop.md) | 誤った証明。値の破棄で実行されるコードの変換の漏れ | 値の破棄で実行される利用者の `Drop.drop` がトラップする関数を、`tsuzuri prove` が `proved` と報告する | P1 | S |
| [GB06](../../_features/_completed/GB06-prove-skips-generic-and-active-pattern-contracts.md) | 検査の漏れ。証明の対象の選び方の誤り | ジェネリック関数とアクティブパターンの契約を、`tsuzuri prove` が何も表示せずに調べないまま、終了コード 0 で成功にする | P1 | M |
| [GC97](../../_features/_completed/GC97-contract-tests-early-return.md) | A・B は契約のテストの生成の誤り、C は最適化による `@ensures` の検査の漏れ | 早期 `return` のある関数の契約を `tsuzuri test --contracts test` が誤って判定するか `E1003` で拒否し、関数値を返す関数では `tsuzuri run` が `@ensures` の検査を飛ばす | P1 | S |
| [GA64](../../_features/_completed/GA64-pure-rules-pipe-and-comprehension-bypass.md) | 純粋性・隔離検査 | `src/pure_rules.rs` が `\|>`・`NewArray`・`NewList` を無視し、`pure def`・`pure` 関数値・`Domain.run`・`pure def` 内 `Parallel.*`（および `PR42` 純粋判定）の検査を迂回できる | P1 | S |
| [GC78](../../_features/_completed/GC78-pure-check-misses-element-instances.md) | 純粋性の検査の抜け。`Domain.run` ではメモリ安全性 | `pure def` と `Domain.run` の検査が、文字列補間と、タプル・配列・リストの比較・`Hash`・`Display` が呼ぶ要素のインスタンスを見逃し、副作用のある関数を受理する | P1 | S |
| [GA65](../../_features/_completed/GA65-const-machine-fill-return-and-utf8-mask.md) | コンパイル時評価 | `src/const_machine.rs` の `Task::Fill` が `return` 境界を積まず、実行時と異なる値に評価するか、不正な LLVM IR を生成する。`Utf8StringValidateDetail` が `-1i64` を `u128::MAX` のまま格納する（この腕に到達するプログラムは見つかっていない） | P1 | S |
| [GC24](../../_features/_completed/GC24-type-level-const-comparisons-evaluated-at-64-bits.md) | 誤った値。型の位置で使う定数を、リテラルの型を決めずに 64 ビットで計算する | `65536 * 65536 > 0` のように `i64` の被演算子がない比較を含む定数が、配列の長さと `::<B>` の引数では、値として使うときと違う値になる | P1 | S |

## 仕様

### レーン

同じレーンの子チケットは変更ファイルや周辺ロジックが重なるため、表の順にコミット・統合します。異なるレーンを並列 Worktree で進める際は、共有ホットスポット（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`）を各レーンでは編集せず、章原稿（`docs/language/*.md`・`docs/architecture/*.md`・`std/tensor/*.part`）と `_completed/` への移動のみを行い、統合ブランチの最終コミットで一括合成します（G70）。

| レーン | 子チケット（着手の順） | 主に変えるファイル |
| --- | --- | --- |
| 範囲入口事実と簡約器: `let rec` 入口・一時値寿命・コールバック・不正 IR・末尾種別 | [GA91](../../_features/_completed/GA91-let-rec-group-entry-facts.md) → [GB85](../../_features/_completed/GB85-simplify-preserve-explicit-ref-temporary-lifetime.md) → [GB87](../../_features/_completed/GB87-simplify-borrowed-callback-copy-dangles.md) → [GA93](../../_features/_completed/GA93-callback-through-two-wrappers-invalid-ir.md) → [GA94](../../_features/_completed/GA94-let-else-jump-in-value-block-invalid-ir.md) → [GA76](../../_features/_completed/GA76-simplifier-unsubstituted-inlined-parameter-panics.md) → [GB34](../../_features/_completed/GB34-simplifier-keeps-tail-call-kinds.md) | `src/llvm_simplify.rs`、`docs/architecture/04-ownership-and-lowering.md`、`docs/architecture/05-llvm-wasm-and-abi.md`、`src/fusion_law.rs`、`src/llvm_control.rs`、`src/llvm.rs` |
| ストリーム融合: 制御脱出・見出し push・型変更パニック・確保トラップと順序 | [GA73](../../_features/_completed/GA73-fusion-ignores-exits-of-producer-and-consumer.md) → [GD68](../../_features/_completed/GD68-fusion-moves-loop-header-pushes-past-exits.md) → [GB88](../../_features/_completed/GB88-fusion-panics-on-new-element-type-and-lost-binding.md) → [GA77](../../_features/_completed/GA77-fused-allocation-size-trap-kind.md) → [GB89](../../_features/_completed/GB89-fusion-loses-negative-length-and-heap-limit-traps.md) → [GD14](../../_features/_completed/GD14-fused-output-allocated-before-producer-traps.md) | `docs/architecture/04-ownership-and-lowering.md`、`src/fusion_law.rs`、`src/llvm.rs`、`src/effects.rs`、`src/llvm_bulk.rs`、`src/llvm_traps.rs` |
| 契約テストと `tsuzuri prove` の健全性 | [GA66](../../_features/_completed/GA66-prove-smt-contract-div-and-pattern-bind.md) → [GB05](../../_features/_completed/GB05-prove-ignores-traps-in-user-drop.md) → [GB06](../../_features/_completed/GB06-prove-skips-generic-and-active-pattern-contracts.md) → [GC97](../../_features/_completed/GC97-contract-tests-early-return.md) | `docs/language/05-control-and-expressions.md`、`src/prove_smt.rs`、`src/prove.rs`、`src/capabilities.rs`、`src/check.rs`、`src/check/checker_expr.rs` |
| 純粋性検査（`src/pure_rules.rs`）の抜け | [GA64](../../_features/_completed/GA64-pure-rules-pipe-and-comprehension-bypass.md) → [GC78](../../_features/_completed/GC78-pure-check-misses-element-instances.md) | `src/pure_rules.rs`、`docs/architecture/04-ownership-and-lowering.md`、`docs/stability.md`、`tests/domain.rs`、`tests/pure_functions.rs`、`tests/parallel.rs` |
| コンパイル時評価と型レベル定数比較 | [GA65](../../_features/_completed/GA65-const-machine-fill-return-and-utf8-mask.md) → [GC24](../../_features/_completed/GC24-type-level-const-comparisons-evaluated-at-64-bits.md) | `docs/architecture/03-frontend-and-types.md`、`src/const_machine.rs`、`src/const_type_expr.rs`、`tests/const_eval.rs`、`tests/fixed_arrays.rs` |

## 受け入れ条件

- [x] 子チケット 21 件が完了し、それぞれの受け入れ条件を満たして `_completed/` に移動されている（トレインから外すチケットがある場合は、理由と状態を記録する）。
- [x] 各子チケットの再現プログラムがすべて回帰テストとして `tests/` に追加されている。
- [x] ローカル T2 検証、`node scripts/check-pr-ready.mjs`、および必要な `ci:*` ラベルを含む CI がすべて通過している。
- [x] 公開文書（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`・`tsuzuri-docs`）が修正後の動作と同期している。

## 決定事項

- **D1**（2026-12-24、利用者の指示による再編成）: 全未着手 `todo` 369 件を、巨大 Wave を避けて優先度×機能領域ごとに 15〜28 件のキリの良い Wave（`PW12`〜`PW28` の全 17 Wave）へ再編成する。子チケット間の明示的な前提依存が優先度をまたぐ箇所（`GC61 → GC56`、`GC79 → GC77`、`GA77 → GB89 → GD14`）は先行側の Wave に同梱し、Wave 番号順（`PW12 → … → PW28`）だけで依存が逆転しない DAG にする。
- **D2**（既定案）: 子チケットの `依存` 欄には前の Wave の親 ID を入れず、真に前提となる個別チケットのみを書く。これにより `node scripts/repo-kb.mjs train` が個別チケットの完了状態から即座に並列レーンを計算できる。
- **D3**（既定案）: 各子チケットの修正と同じコミットに再現プログラムの回帰テストを含め、1 チケット = 1 自己完結コミットのバッチトレイン（G70）で着地させる。

## 実装と検証（2026-12-25）

- 連結成分レーン並列・バッチトレイン（G70）手順により、PW13 完了後の `main`（`df10c90e`）上で Stage 1（14 件: `GA64`, `GC78`, `GA65`, `GC24`, `GA66`, `GB05`, `GA91`, `GB85`, `GB87`, `GA93`, `GA94`, `GA76`, `GA73`, `GD68`）と Stage 2（7 件: `GB34`, `GC97`, `GB88`, `GA77`, `GB89`, `GD14`, `GB06`）の全 21 チケットを 1 チケット = 1 自己完結コミットとして統合。
- PR #373 レビュー（Round 1〜3）で検出された実害指摘（`src/llvm_simplify.rs` の `inspect_rule_h_tails` 内側 `Match` の `lends_temporary` 検査、`tests/prove.rs` の Windows `#[cfg]` 分割、`src/pure_rules.rs` の `closed_callable` エイリアス・遅延コールバック判定、`src/prove_smt.rs` の集約フィールド `Drop` 宣言順・条件付き `DropId::Choice` 保持・非 `Drop` グルーピング保持・`own` 引数の callee スコープ移譲）をすべて修正済み。
- `docs/architecture/04-ownership-and-lowering.md` の `GC78` 旧記述（`StructuralCompare` のタプル比較が要素インスタンスを辿らない旨）を更新し、範囲外で発見した `Effects::expr_disjoint_with_env` の要素インスタンス未走査を [GE12](../../_features/GE12-effects-expr-disjoint-skips-structural-and-interpolation-element-instances.md) として別起票。
- `GD14` による `benchmarks/apps/Main.tz -O3 --emit llvm` 差分は 0 バイト（`@tz.alloc(` 55 行不変）、macOS arm64 `-O3` 命令数増分は `+0.036%`（`100,000 × 2,000`）・`+0.0056%`（`8 × 5,000,000`）。
