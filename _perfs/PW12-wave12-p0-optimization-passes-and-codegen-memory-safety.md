# PW12: Wave 12: 最適化パス（範囲証明・簡約器・ストリーム融合・遅延文字列）とコード生成・解放計画・ABI のメモリ安全性を直す（P0 の 24 件の一括実装）

| 項目 | 内容 |
| --- | --- |
| ID | PW12 |
| 分類 | Wave（実装単位の親チケット。優先度 P0 × 機能領域「最適化パス（範囲証明・簡約器・ストリーム融合・遅延文字列）とコード生成・解放計画・ABI のメモリ安全性」） |
| 優先度 | P0（どの子チケットも、`check` を通る安全なコードが既定の設定で解放済みメモリや配列領域外を読み書きするか、誤った計算結果・異常終了を起こす） |
| 規模 | XL（子チケット 24 件：S 18 件・M 6 件） |
| 依存 | [GA68](../_features/GA68-ranges-flow-facts-after-own-assignment.md), [GA62](../_features/GA62-ranges-flow-cfg-soundness.md), [GD80](../_features/GD80-ensures-index-check-removed-after-early-return.md), [GB84](../_features/GB84-simplify-keep-value-when-place-replaces-it.md), [GA70](../_features/GA70-simplifier-lent-temporary-lifetime-and-release-order.md), [GA71](../_features/GA71-simplifier-pipe-block-copies-borrowed-place.md), [GB31](../_features/GB31-inlined-checked-body-caught-by-caller-try.md), [GA63](../_features/GA63-fusion-law-soundness.md), [GA72](../_features/GA72-fusion-moves-statements-across-producer.md), [GB18](../_features/GB18-fusion-pipe-argument-order-and-nested-drops.md), [GA90](../_features/GA90-fusion-ignores-casts-in-indexes-lengths-and-arguments.md), [GA92](../_features/GA92-fusion-misreads-reference-elements.md), [GB86](../_features/GB86-fusion-delays-drops-of-callee-locals.md), [GC26](../_features/GC26-fusion-replaces-borrowed-or-late-array-length-by-its-count.md), [GC57](../_features/GC57-unreachable-move-gives-away-live-slot.md), [GC58](../_features/GC58-pattern-takes-part-of-meeting-slot.md), [GA99](../_features/GA99-tail-call-argument-early-return-clobbers-result.md), [GB01](../_features/GB01-jump-after-record-wrapper-argument-double-free.md), [GC59](../_features/GC59-for-source-dropped-before-body-locals-on-return.md), [GD67](../_features/GD67-string-views-read-text-after-its-owner-is-freed.md), [GC60](../_features/GC60-recursive-cell-reused-while-value-is-bound.md), [GB32](../_features/GB32-nocapture-exclusive-slice-elements.md), [GA98](../_features/GA98-arm64-o0-aggregate-argument-layout.md), [GD66](../_features/GD66-rational-parse-stack-buffer-overflow.md) |
| 後続 | – |
| 関連 | [PW13](PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md)（次の Wave）、[PW06](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md)・[PW07](_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md)、[PW12-appendix-coverage.md](PW12-appendix-coverage.md)（形式モデル検証の調査範囲） |
| 子チケット | GA68・GA62・GD80・GB84・GA70・GA71・GB31・GA63・GA72・GB18・GA90・GA92・GB86・GC26・GC57・GC58・GA99・GB01・GC59・GD67・GC60・GB32・GA98・GD66 |
| 状態 | todo |
| 起票 | 2026-12-24（Lean 4 と F* の形式モデル検証 3 回（`GA62`〜`GA88`・`GD80`〜`GE11`・`PR74`〜`PR75`）と 71 領域網羅調査（`GA89`〜`GD79`・`PB53`〜`PB54`・`PR76`〜`PR97`）の全未着手 `todo` 369 件を、優先度×機能領域ごとに 15〜28 件のキリの良い実装単位 `PW12`〜`PW28` へ再編成。調査範囲は [PW12-appendix-coverage.md](PW12-appendix-coverage.md) を参照） |
| 承認 | 不要 |
| 改善する劣位 | 境界検査除去・簡約器・ストリーム融合・解放計画・ABI 下降の健全性欠陥により、型検査と借用検査を通った安全なコードでも領域外アクセスや解放後読み出しが起きる |
| 手本にする既存実装 | [PW08](_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md)・[PW10](_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md)・[PW11](_completed/PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md)（ファイル非重複レーンによるバッチトレイン実装と独立健全性レビュー） |
| 主な影響ファイル | `docs/architecture/04-ownership-and-lowering.md`（16 件）、`tests/features.mjs`（10 件）、`src/fusion_law.rs`（7 件）、`tests/fusion_law.rs`（7 件）、`src/llvm_simplify.rs`（4 件）、`src/llvm/emitter_expr.rs`（4 件）、`tests/simplify.rs`（4 件）、`docs/architecture/03-frontend-and-types.md`（3 件）、`src/ranges_flow.rs`（3 件）、`tests/bounds_checks.rs`（3 件）、`tests/fixtures/simplify/Main.tz`（3 件）、`docs/language/05-control-and-expressions.md`（2 件）。共有合成ホットスポット（`_features/README.md`・`_perfs/README.md`・`docs/language.md`・`docs/architecture.md`）はトレイン統合コミットで一括更新する（G70） |
| 計測対象 | なし（性能の向上は主張しない。D-75〜D-77 の方針に従い、今正しく動くプログラムの命令数・使用メモリ・確保回数・コードサイズを増やさないことを子チケットの受け入れ条件で確かめる） |

## 実装者向け早見

- このチケットは **Wave 12（PW12）の親チケット**です。優先度 **P0** のうち「**最適化パス（範囲証明・簡約器・ストリーム融合・遅延文字列）とコード生成・解放計画・ABI のメモリ安全性**」に属する子チケット **24 件**を束ねています。
- 全未着手 `todo` 369 件は、優先度順（P0: `PW12`〜`PW13`、P1: `PW14`〜`PW17`、P2: `PW18`〜`PW23`、P3: `PW24`〜`PW28`）かつ機能領域ごとに 17 個の Wave に分割しています（D1）。
- 「依存」のない子チケットは互いに独立して着手でき、同じファイル群を触るものだけ下の「レーン」の順に直列マージします。並列作業の前に `node scripts/repo-kb.mjs train --limit 24 --lanes <K>` でファイル非重複を確認してください（D2）。
- すべての修正は [GUIDE.md D-75〜D-77](../_features/GUIDE.md#d-75-性能を優先した決定の承認gc34-など-72-件) の性能最優先方針に従います。今正しく動くプログラムの実行命令数・メモリ使用量・確保回数・コードサイズを増やさない形を保ってください。

## 目的

1. 範囲フロー証明（`src/ranges_flow.rs`）・型付き AST 簡約器（`src/llvm_simplify.rs`）・ストリーム融合（`src/fusion_law.rs`）・遅延文字列最適化が、値の寿命・評価順・トラップ・境界検査を壊さないようにする。
2. 静的解放計画・スロット引き継ぎ・再帰共用体セル再利用・早期脱出時の解放順序・arm64 `-O0` 集約引数配置・有理数解析バッファのメモリ破壊をなくす。
3. 最適化レベル（`-O0`〜`-O3`）・バックエンド・ターゲットによらず、言語仕様が定める単一の安全な結果を返すようにする。

## 着手条件と停止条件

### 着手条件

- `main` の最新の `ci.yml` が成功していること。
- 着手する子チケットの再現プログラムが、その時点のコンパイラでも再現すること。先行する修正ですでに解消していた場合は、解消したコミットと回帰テストを子チケットに記録して閉じること。
- 先行する優先度の Wave（なし）と同じファイルを変更するチケットは、先行 Wave 側の該当チケットが `main` にマージされた後に着手すること。

### 停止条件

- **S1**: 子チケットの修正で、今受理されて正しく動いているプログラムが拒否されるか結果が変わる場合（承認済みの仕様変更を除く）、または D-75〜D-77 に反する性能退行が見つかった場合。そのチケットをトレインから外し、測定値を添えて `blocked` にする。
- **S2**: バッチトレインの CI で 1 つの子チケットだけが失敗する場合。`git rebase --onto` でそのコミットを切り離し、健全なコミット群を先に着地させる（G70）。

## 現状と計測

再現手順・形式モデルの反例（`<ID>-appendix-model.md`）・根本原因の位置は各子チケットの「現状」にあります。

| ID | 種別 | 内容 | 優先 | 規模 |
| --- | --- | --- | --- | --- |
| [GA68](../_features/GA68-ranges-flow-facts-after-own-assignment.md) | メモリ安全性・境界検査 | `src/ranges_flow.rs` が式の中の代入より後の `mut` ローカルの事実でその式を判定し、代入前に読んだオペランドの境界検査が消えて、`-O0`〜`-O3` で配列の領域外を読み書きする | P0 | S |
| [GA62](../_features/GA62-ranges-flow-cfg-soundness.md) | メモリ安全性・境界検査 | `src/ranges_flow.rs` の CFG 走査が短絡評価 `&&`/`\|\|`・`match` の `when` ガード・`try`・`select` の未実行代入を伝播し、配列境界検査が誤除去されてヒープ領域外読み書きになる | P0 | M |
| [GD80](../_features/GD80-ensures-index-check-removed-after-early-return.md) | メモリ安全性・境界検査 | `@ensures` のある関数で早期 `return` の値と状態が範囲の証明に合流しないため、条件の添字の境界検査が消え、`check` を通るプログラムが配列の領域外を読む | P0 | S |
| [GB84](../_features/GB84-simplify-keep-value-when-place-replaces-it.md) | メモリ安全性。型付き AST の簡約が、値を場所に置き換える条件の漏れ | `{ x }` や不変の `let` に写した値が、既定の最適化で元の変数そのものに戻り、`x` への代入の後に解放済みのメモリか別の値を読む | P0 | S |
| [GA70](../_features/GA70-simplifier-lent-temporary-lifetime-and-release-order.md) | メモリ安全性・誤コンパイル・panic | 簡約パス（`src/llvm_simplify.rs`）が貸した一時値を `let` 束縛へ移して本体より先に解放し、`-O1`〜`-O3` で解放済みヒープの読み出し・誤った計算結果・コンパイラの panic・解放順の逆転が起きる | P0 | M |
| [GA71](../_features/GA71-simplifier-pipe-block-copies-borrowed-place.md) | メモリ安全性・誤コンパイル | 簡約パスの `stage_piped_before_hoist` が `場所 \|> { let ..; f }` の左辺の借用先を場所のコピーに置き換え、`-O1`〜`-O3` で `ref mut` の書き込みが失われ、所有者が空になり、解放済みのバッファを読み出す | P0 | S |
| [GB31](../_features/GB31-inlined-checked-body-caught-by-caller-try.md) | 例外の行き先。関数の本体を呼び出し側へ埋め込む条件の漏れ。メモリ安全性を含む | `try` の中で、`@checked` を含むラムダや `Maybe { }` のブロックを実行してあふれると、トラップせずに呼び出し側のハンドラーへ進む | P0 | S |
| [GA63](../_features/GA63-fusion-law-soundness.md) | 最適化・誤コンパイル・ICE | `src/fusion_law.rs`（`PR71`）で可変長 `n` の `t.length` 置換（誤計算）、非ループ P1＋`continue`（コンパイラ ICE・外側ループの反復の打ち切り）、`if` 内ループ P1＋`continue`（後続文スキップ）が起きる | P0 | M |
| [GA72](../_features/GA72-fusion-moves-statements-across-producer.md) | メモリ安全性・誤コンパイル・panic | ストリーム融合（`src/fusion_law.rs`）が、プロデューサとコンシューマの間の文と平坦な builder の文を、ムーブと束縛の位置を検査せずに並べ替え、`-O1`〜`-O3` で解放済みメモリの読み出し・誤った計算結果・コンパイラの panic が起きる | P0 | M |
| [GB18](../_features/GB18-fusion-pipe-argument-order-and-nested-drops.md) | メモリ安全性と評価順序。ループの融合が、パイプの左辺を先に束縛しない誤りと、間の文が実行する `drop` を見落とす誤り | `lhs \|> f a` の `a` が `lhs` より先に評価されて別の値になるか解放済みのメモリを読み、`Drop` を持つ値を中に持つ値がトラップより先に解放される | P0 | S |
| [GA90](../_features/GA90-fusion-ignores-casts-in-indexes-lengths-and-arguments.md) | 最適化の誤り。ループの融合が、型変換を共有の借用と同じように外して式を比べる | 作った配列を後の 1 つのループで読むとき、添字・長さ・関数の引数に書いた型変換が無視され、別の値になるか、ビルドが `E2002` で失敗する | P0 | S |
| [GA92](../_features/GA92-fusion-misreads-reference-elements.md) | メモリ安全性。ループの融合が、要素の参照を 1 段余分に作るか、消した配列の代わりの変数への参照を残す | 参照の配列を後の `for` で読むとアドレスが要素の値として使われ、作った配列の要素への参照を `new` で集めるとすべてが最後の要素を指す | P0 | S |
| [GB86](../_features/GB86-fusion-delays-drops-of-callee-locals.md) | 誤った最適化。配列の融合が、関数やブロックの値を呼び出し元のスコープへ移す | ループで読む配列を作る関数か、配列を受け取って読む関数が持つ値の解放が、呼び出し元の残りの文の後まで遅れる | P0 | M |
| [GC26](../_features/GC26-fusion-replaces-borrowed-or-late-array-length-by-its-count.md) | メモリ安全性と、誤った最適化。融合が、消した配列の長さを借用ごと置き換え、初期化関数の捕捉を要素数の式より先に評価する | ループで読み終えた配列の `t.length` を文字列に埋め込むとコンパイラがパニックし、`ref` で渡すと SIGSEGV になり、要素数の式が変えた変数を初期化関数が変える前の値で読む | P0 | S |
| [GC57](../_features/GC57-unreachable-move-gives-away-live-slot.md) | メモリ安全性。解放計画が、経路の届かないムーブを、格納場所を引き継げるムーブと答える | `if` や `match` の分岐で、`continue`・`break`・`return` の後ろに変数を書くと、その変数の格納場所に別の分岐の値が書かれ、解放済みのメモリを読むか、2 回解放する | P0 | S |
| [GC58](../_features/GC58-pattern-takes-part-of-meeting-slot.md) | メモリ安全性。分岐が合流するスロットを、分岐の中のパターンが引き継がないようにする検査の誤り | 大きい値の一部として取り出したレコードを、`if` の片方の分岐でそのまま渡し、もう片方の分岐で分解して作り直すと、新しい値の一部が解放され、解放済みのメモリを読むか、2 回解放する | P0 | S |
| [GA99](../_features/GA99-tail-call-argument-early-return-clobbers-result.md) | メモリ安全性。待っている引数と関数の結果が、同じ置き場を使う | 末尾の呼び出しの引数の中で `return` すると、返した 64 バイト超のレコードが、空の文字列や null のポインターになって届く | P0 | S |
| [GB01](../_features/GB01-jump-after-record-wrapper-argument-double-free.md) | メモリ安全性。二重解放、解放後の読み出し、スタックのメモリの解放、解放漏れ。評価を終えた一時値の一覧に登録する値の誤り | コールバックを入れたレコードを引数に渡し、後の引数が `return`・`break`・`continue`・例外で抜けると、渡した値が 2 回解放されるか漏れるか、スタックのメモリが解放されて、別の値になるか異常終了する | P0 | S |
| [GC59](../_features/GC59-for-source-dropped-before-body-locals-on-return.md) | メモリ安全性。ジャンプで抜けるときの解放の順序の誤り | `for x in f () do` の本体から `return` か例外で抜けると、回していたコレクションが本体の変数より先に解放され、要素を借用した変数の `Drop` が解放済みのメモリを読み書きする | P0 | S |
| [GD67](../_features/GD67-string-views-read-text-after-its-owner-is-freed.md) | メモリ安全性。文字列を作らない最適化の条件の誤り | 借用した文字列を `String.split` や `+` に渡し、その結果を使い終わる前に元の文字列を解放すると、解放済みのメモリを読んで違う値を返す | P0 | S |
| [GC60](../_features/GC60-recursive-cell-reused-while-value-is-bound.md) | メモリ安全性。再帰共用体のセルを再利用する条件の誤り | `match` の腕が一致した値の全体を変数に束縛すると、腕の本体が作る再帰共用体のノードが、その値のセルを上書きするか null の指す場所へ書かれ、値が変わるか SIGSEGV で終わる | P0 | S |
| [GB32](../_features/GB32-nocapture-exclusive-slice-elements.md) | メモリ安全性。LLVM に伝える関数属性 `nocapture` の条件の誤り | 参照を排他スライス `ref mut [ref T..]` に書き込む関数を呼ぶと、既定の `-O3` で呼び出し元の変数が初期化されず、スタックの未初期化のメモリを読む | P0 | S |
| [GA98](../_features/GA98-arm64-o0-aggregate-argument-layout.md) | メモリ安全性。値渡しの引数の、スタック上の配置の食い違い | arm64 の Mac の `tsuzuri test`（`-O0`）で、レジスターに載らないレコードや配列の小さいフィールドが呼び出し先に正しく渡らず、別の値になるか SIGSEGV で終わる | P0 | M |
| [GD66](../_features/GD66-rational-parse-stack-buffer-overflow.md) | メモリ安全性。スタックのバッファの大きさと、そこへ写す長さの上限の不一致 | 1,025〜4,096 文字の文字列を `Parse.parse` や JSON のデコードで `r64`・`r128` に変換すると、スタックの 1,024 バイトのバッファの外にその文字が書かれ、SIGSEGV か SIGBUS で終わる | P0 | S |

## 仕様

### レーン

同じレーンの子チケットは変更ファイルや周辺ロジックが重なるため、表の順にコミット・統合します。異なるレーンを並列 Worktree で進める際は、共有ホットスポット（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`）を各レーンでは編集せず、章原稿（`docs/language/*.md`・`docs/architecture/*.md`・`std/tensor/*.part`）と `_completed/` への移動のみを行い、統合ブランチの最終コミットで一括合成します（G70）。

| レーン | 子チケット（着手の順） | 主に変えるファイル |
| --- | --- | --- |
| 範囲証明: 未実行代入の伝播・代入前オペランド・早期 return と `@ensures` | [GA68](../_features/GA68-ranges-flow-facts-after-own-assignment.md) → [GA62](../_features/GA62-ranges-flow-cfg-soundness.md) → [GD80](../_features/GD80-ensures-index-check-removed-after-early-return.md) | `src/ranges_flow.rs`、`docs/architecture/03-frontend-and-types.md`、`src/ranges.rs`、`docs/language/05-control-and-expressions.md`、`src/llvm/emitter_expr.rs`、`src/ranges_entry.rs` |
| 簡約器と計算式展開: 値と場所の置換・一時値の寿命・`try` 内 `@checked` | [GB84](../_features/GB84-simplify-keep-value-when-place-replaces-it.md) → [GA70](../_features/GA70-simplifier-lent-temporary-lifetime-and-release-order.md) → [GA71](../_features/GA71-simplifier-pipe-block-copies-borrowed-place.md) → [GB31](../_features/GB31-inlined-checked-body-caught-by-caller-try.md) | `src/llvm_simplify.rs`、`docs/architecture/04-ownership-and-lowering.md`、`src/llvm_ce_inline.rs`、`tests/features.mjs`、`tests/simplify.rs`、`tests/fixtures/simplify/Main.tz` |
| ストリーム融合: 可変長・制御脱出・文の移動・型変換・参照要素・局所解放 | [GA63](../_features/GA63-fusion-law-soundness.md) → [GA72](../_features/GA72-fusion-moves-statements-across-producer.md) → [GB18](../_features/GB18-fusion-pipe-argument-order-and-nested-drops.md) → [GA90](../_features/GA90-fusion-ignores-casts-in-indexes-lengths-and-arguments.md) → [GA92](../_features/GA92-fusion-misreads-reference-elements.md) → [GB86](../_features/GB86-fusion-delays-drops-of-callee-locals.md) → [GC26](../_features/GC26-fusion-replaces-borrowed-or-late-array-length-by-its-count.md) | `src/fusion_law.rs`、`docs/architecture/04-ownership-and-lowering.md`、`tests/fusion_law.rs`、`tests/features.mjs`、`tests/fixtures/fusion_order/Main.tz`、`tests/fixtures/user_drop/Main.tz` |
| 解放計画とスロット引き継ぎ: 到達不能ムーブ・合流スロット・末尾引数内 return | [GC57](../_features/GC57-unreachable-move-gives-away-live-slot.md) → [GC58](../_features/GC58-pattern-takes-part-of-meeting-slot.md) → [GA99](../_features/GA99-tail-call-argument-early-return-clobbers-result.md) | `docs/architecture/04-ownership-and-lowering.md`、`src/llvm_inplace.rs`、`src/llvm_drop_plan.rs`、`src/llvm_forward.rs`、`tests/fixtures/slot_forwarding/Main.tz`、`tests/slot_forwarding.rs` |
| 早期脱出と一時値・`for` 走査元の解放順序 | [GB01](../_features/GB01-jump-after-record-wrapper-argument-double-free.md) → [GC59](../_features/GC59-for-source-dropped-before-body-locals-on-return.md) | `docs/architecture/03-frontend-and-types.md`、`docs/architecture/04-ownership-and-lowering.md`、`docs/language/05-control-and-expressions.md`、`src/llvm_control.rs`、`src/llvm/emitter_expr.rs`、`tests/call_specialization.rs` |
| 遅延文字列・再帰セル再利用・`nocapture` 属性・arm64 `-O0` 引数・有理数解析バッファ | [GD67](../_features/GD67-string-views-read-text-after-its-owner-is-freed.md) → [GC60](../_features/GC60-recursive-cell-reused-while-value-is-bound.md) → [GB32](../_features/GB32-nocapture-exclusive-slice-elements.md) → [GA98](../_features/GA98-arm64-o0-aggregate-argument-layout.md) → [GD66](../_features/GD66-rational-parse-stack-buffer-overflow.md) | `docs/architecture/04-ownership-and-lowering.md`、`src/llvm/emitter_expr.rs`、`scripts/toolchain/clang.rs`、`src/call_specialization.rs`、`src/check.rs`、`src/driver.rs` |

## 受け入れ条件

- [ ] 子チケット 24 件が完了し、それぞれの受け入れ条件を満たして `_completed/` に移動されている（トレインから外すチケットがある場合は、理由と状態を記録する）。
- [ ] 各子チケットの再現プログラムがすべて回帰テストとして `tests/` に追加されている。
- [ ] ローカル T2 検証、`node scripts/check-pr-ready.mjs`、および必要な `ci:*` ラベルを含む CI がすべて通過している。
- [ ] 公開文書（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`・`tsuzuri-docs`）が修正後の動作と同期している。

## 決定事項

- **D1**（2026-12-24、利用者の指示による再編成）: 全未着手 `todo` 369 件を、巨大 Wave を避けて優先度×機能領域ごとに 15〜28 件のキリの良い Wave（`PW12`〜`PW28` の全 17 Wave）へ再編成する。子チケット間の明示的な前提依存が優先度をまたぐ箇所（`GC61 → GC56`、`GC79 → GC77`、`GA77 → GB89 → GD14`）は先行側の Wave に同梱し、Wave 番号順（`PW12 → … → PW28`）だけで依存が逆転しない DAG にする。
- **D2**（既定案）: 子チケットの `依存` 欄には前の Wave の親 ID を入れず、真に前提となる個別チケットのみを書く。これにより `node scripts/repo-kb.mjs train` が個別チケットの完了状態から即座に並列レーンを計算できる。
- **D3**（既定案）: 各子チケットの修正と同じコミットに再現プログラムの回帰テストを含め、1 チケット = 1 自己完結コミットのバッチトレイン（G70）で着地させる。
