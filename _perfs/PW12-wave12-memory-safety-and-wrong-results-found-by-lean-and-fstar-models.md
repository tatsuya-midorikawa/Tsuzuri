# PW12: Wave 12: Lean 4 と F* のモデルで見つけた、安全なコードのメモリ破壊と誤った結果を直す（P0 の 28 件の一括実装）

| 項目 | 内容 |
| --- | --- |
| ID | PW12 |
| 分類 | Wave（実装単位の親チケット。不具合の修正） |
| 優先度 | P0（どの子チケットも、`check` を通る普通の安全なコードが、既定の設定で、解放済みのメモリや配列の外を読み書きするか、診断なしに誤った値を返す） |
| 規模 | XL（子チケット 28 件：S 22 件・M 6 件） |
| 依存 | [GB84](../_features/GB84-simplify-keep-value-when-place-replaces-it.md), [GB31](../_features/GB31-inlined-checked-body-caught-by-caller-try.md), [GA90](../_features/GA90-fusion-ignores-casts-in-indexes-lengths-and-arguments.md), [GA92](../_features/GA92-fusion-misreads-reference-elements.md), [GB18](../_features/GB18-fusion-pipe-argument-order-and-nested-drops.md), [GB86](../_features/GB86-fusion-delays-drops-of-callee-locals.md), [GC26](../_features/GC26-fusion-replaces-borrowed-or-late-array-length-by-its-count.md), [GC34](../_features/GC34-operator-result-drops-operand-borrows.md), [GC46](../_features/GC46-store-memo-key-skips-second-callback-call.md), [GD62](../_features/GD62-recursive-and-list-move-functions-lose-stored-borrows.md), [GD63](../_features/GD63-chosen-references-and-shares-lose-borrows-early.md), [GC55](../_features/GC55-dyn-method-callback-frees-stack-environment.md), [GC56](../_features/GC56-dyn-slot-adapter-parameter-count.md), [GC57](../_features/GC57-unreachable-move-gives-away-live-slot.md), [GC58](../_features/GC58-pattern-takes-part-of-meeting-slot.md), [GD64](../_features/GD64-operand-of-operator-not-borrowed.md), [GD65](../_features/GD65-pattern-copy-kept-as-view.md), [GA89](../_features/GA89-list-literal-element-moved-without-relocation.md), [GA98](../_features/GA98-arm64-o0-aggregate-argument-layout.md), [GA99](../_features/GA99-tail-call-argument-early-return-clobbers-result.md), [GC59](../_features/GC59-for-source-dropped-before-body-locals-on-return.md), [GD66](../_features/GD66-rational-parse-stack-buffer-overflow.md), [GD67](../_features/GD67-string-views-read-text-after-its-owner-is-freed.md), [GB32](../_features/GB32-nocapture-exclusive-slice-elements.md), [GC60](../_features/GC60-recursive-cell-reused-while-value-is-bound.md), [GC77](../_features/GC77-captured-seq-closure-clone-calls-null.md), [GB01](../_features/GB01-jump-after-record-wrapper-argument-double-free.md), [GD48](../_features/GD48-reject-writes-through-shared-references.md) |
| 後続 | – |
| 関連 | [PW06](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md)・[PW07](_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md)（欠陥の多くがある最適化を入れた Wave）、[PW13](PW13-wave13-rare-unsafe-forms-deadlocks-false-proofs-and-compiler-crashes-found-by-models.md)・[PW14](PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md)・[PW15](PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 子チケット | GB84・GB31・GA90・GA92・GB18・GB86・GC26・GC34・GC46・GD62・GD63・GC55・GC56・GC57・GC58・GD64・GD65・GA89・GA98・GA99・GC59・GD66・GD67・GB32・GC60・GC77・GB01・GD48 |
| 状態 | todo |
| 起票 | 2026-12-23（利用者の指示で、コンパイラ・実行時・std の 71 領域を Lean 4 と F* でモデル化し、反例を網羅的に探した。見つけた欠陥は、別の担当が最初から再現して確かめ、チケットにしてから、さらに別の担当が独立にレビューした。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。調べた範囲と、調べていない範囲は [PW12-appendix-coverage.md](PW12-appendix-coverage.md) に書いた） |
| 承認 | 次の子チケットだけ承認が要る: GC34（D1（算術演算子の結果は、インスタンスの本体がオペランドの中身だけを結果に入れると示せるときを除き、オペランドを借用する。今は正しく動くプログラムの一部が `E1013`・`E1014` になる））。ほかは不要 |
| 改善する劣位 | 借用検査と型検査を通ったプログラムでもメモリの安全性と計算結果を保証できず、利用者は誤りに診断からも実行時のエラーからも気づけない |
| 手本にする既存実装 | [PW08](_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md)・[PW11](_completed/PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md)（調査で見つけた不具合のチケットを束ねた Wave） |
| 主な影響ファイル | `src/ownership/checker_body.rs`（7 件）、`src/fusion_law.rs`（5 件）、`src/ownership.rs`（4 件）、`src/check.rs`（3 件）、`src/ownership/call_facts.rs`（3 件）、`src/llvm/emitter_expr.rs`（3 件）、`src/llvm_simplify.rs`（2 件）、`src/polymorph/specializer.rs`（2 件）、`src/ownership/tests.rs`（2 件）、`src/ownership_control.rs`（2 件）、`src/call_specialization.rs`（2 件）、`src/llvm.rs`（2 件）。すべての一覧は子チケットの欄にある |
| 計測対象 | なし（性能の向上は主張しない。修正で遅くなる経路があるときは、子チケットの受け入れ条件で確かめる） |

## 実装者向け早見

- このチケットは **Wave 12 の親チケット**です。子チケットは 28 件で、優先度は P0 です。
- 同じ調査で見つけた欠陥を、優先度で 4 つの Wave に分けました。P0 が [PW12](PW12-wave12-memory-safety-and-wrong-results-found-by-lean-and-fstar-models.md)、P1 が [PW13](PW13-wave13-rare-unsafe-forms-deadlocks-false-proofs-and-compiler-crashes-found-by-models.md)、P2 が [PW14](PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md)、P3 が [PW15](PW15-wave15-minor-defects-and-documentation-found-by-models.md) です（D1）。
- 「依存」のない子チケットは、互いに独立して着手できます。同じファイルを変えるものだけ、レーンの中で順にマージします（D2）。
- 行番号は、すべて HEAD `53d32133` のものです。着手時に位置が変わっているときは、関数名で探します。
- 調べた範囲と方法は [PW12-appendix-coverage.md](PW12-appendix-coverage.md) にあります。子チケットの付録（`<ID>-appendix-model.md`）は、反例の核だけを取り出したモデルで、`lean <ファイル>` で確かめられます。

## 目的

1. 既定の設定の `run`・`build`・`test` が、`check` を通る安全なコードで、解放済みのメモリ・配列の外・未初期化の値を読み書きしないようにする。
2. 最適化レベル・バックエンド・ターゲットによらず、言語リファレンスが定める 1 つの結果を返すようにする。
3. 同じ原因のほかの形も、同じ規則で直す（1 つの再現プログラムだけを通す修正にしない）。

## 着手条件と停止条件

### 着手条件

- `main` の最新の `ci.yml` が成功していること。
- 着手するチケットの再現プログラムが、その時点のコンパイラでも同じ結果になること。直っていたときは、直したコミットを子チケットに書いて閉じること。

### 停止条件

- **S1**: 子チケットの修正で、今受理されて正しく動いているプログラムが拒否されるか、結果が変わる場合。そのチケットをトレインから外し、`blocked` にする。
- **S2**: トレインの CI で、1 つの子チケットだけが失敗する場合。`git rebase --onto` でそのコミットを外し、ほかを先に着地させる（G70）。

## 現状と計測

次の表の不具合は、どれも既定の設定で再現します。多くは、最適化のパス（簡約器、ループの融合、値の解放の計画、境界検査の除去）が、書き換えた後のプログラムで、値の寿命か評価の順序を変えることが原因です。残りは、借用検査の規則の抜けと、標準ライブラリやランタイムの個別の誤りです。再現プログラムと原因の位置は、子チケットの「現状」にあります。

| ID | 種別 | 内容 | 規模 |
| --- | --- | --- | --- |
| [GB84](../_features/GB84-simplify-keep-value-when-place-replaces-it.md) | メモリ安全性。型付き AST の簡約が、値を場所に置き換える条件の漏れ | `{ x }` や不変の `let` に写した値が、既定の最適化で元の変数そのものに戻り、`x` への代入の後に解放済みのメモリか別の値を読む | S |
| [GB31](../_features/GB31-inlined-checked-body-caught-by-caller-try.md) | 例外の行き先。関数の本体を呼び出し側へ埋め込む条件の漏れ。メモリ安全性を含む | `try` の中で、`@checked` を含むラムダや `Maybe { }` のブロックを実行してあふれると、トラップせずに呼び出し側のハンドラーへ進む | S |
| [GA90](../_features/GA90-fusion-ignores-casts-in-indexes-lengths-and-arguments.md) | 最適化の誤り。ループの融合が、型変換を共有の借用と同じように外して式を比べる | 作った配列を後の 1 つのループで読むとき、添字・長さ・関数の引数に書いた型変換が無視され、別の値になるか、ビルドが `E2002` で失敗する | S |
| [GA92](../_features/GA92-fusion-misreads-reference-elements.md) | メモリ安全性。ループの融合が、要素の参照を 1 段余分に作るか、消した配列の代わりの変数への参照を残す | 参照の配列を後の `for` で読むとアドレスが要素の値として使われ、作った配列の要素への参照を `new` で集めるとすべてが最後の要素を指す | S |
| [GB18](../_features/GB18-fusion-pipe-argument-order-and-nested-drops.md) | メモリ安全性と評価順序。ループの融合が、パイプの左辺を先に束縛しない誤りと、間の文が実行する `drop` を見落とす誤り | `lhs \|> f a` の `a` が `lhs` より先に評価されて別の値になるか解放済みのメモリを読み、`Drop` を持つ値を中に持つ値がトラップより先に解放される | S |
| [GB86](../_features/GB86-fusion-delays-drops-of-callee-locals.md) | 誤った最適化。配列の融合が、関数やブロックの値を呼び出し元のスコープへ移す | ループで読む配列を作る関数か、配列を受け取って読む関数が持つ値の解放が、呼び出し元の残りの文の後まで遅れる | M |
| [GC26](../_features/GC26-fusion-replaces-borrowed-or-late-array-length-by-its-count.md) | メモリ安全性と、誤った最適化。融合が、消した配列の長さを借用ごと置き換え、初期化関数の捕捉を要素数の式より先に評価する | ループで読み終えた配列の `t.length` を文字列に埋め込むとコンパイラがパニックし、`ref` で渡すと SIGSEGV になり、要素数の式が変えた変数を初期化関数が変える前の値で読む | S |
| [GC34](../_features/GC34-operator-result-drops-operand-borrows.md) | メモリ安全性。算術演算子の結果に残るオペランドの借用を、借用検査が落とす | 利用者の型の `a + b` の結果がオペランドへの参照を残しても受理され、一時値のオペランドは破棄された後に読まれて異常終了し、変数のオペランドは後の代入で結果を変える | M |
| [GC46](../_features/GC46-store-memo-key-skips-second-callback-call.md) | メモリ安全性。借用検査が「調べ済みの呼び出し」を見分ける鍵の不足 | 高階関数がコールバックを 2 通りの引数で呼ぶと、借用検査が片方の呼び出しを調べず、ロックの外に残した参照から解放済みのメモリを読む | S |
| [GD62](../_features/GD62-recursive-and-list-move-functions-lose-stored-borrows.md) | メモリ安全性。借用検査が、検査に失敗した関数の呼び出しを「何も書き込まない」とみなす条件の誤り | 再帰する関数やリストを分解する関数が、引数の借用を `ref mut` の引数の先に書き込むと、呼び出し側の検査がその書き込みを見落とし、解放した文字列を読むプログラムを受理する | M |
| [GD63](../_features/GD63-chosen-references-and-shares-lose-borrows-early.md) | メモリ安全性。借用検査が、値がまだ持っている借用を捨てる条件の誤り | 引数の先から読んだ参照と別の引数を `if` で選ぶ関数を呼ぶと、検査が借用を忘れ、解放した文字列を読むプログラムを受理する（借用を早く終わらせる誤りがほかに 3 つある） | M |
| [GC55](../_features/GC55-dyn-method-callback-frees-stack-environment.md) | メモリ安全性。関数値の環境をスタックに置く条件と、捕捉した値を借用で渡す条件の誤り | `dyn` のメソッドにラムダ式を渡すと、スタックにある環境が `free` され、`dyn` のメソッドの部分適用を関数値として呼ぶと、捕捉した値が 2 回解放される | S |
| [GC56](../_features/GC56-dyn-slot-adapter-parameter-count.md) | 誤った値とメモリ安全性。vtable のアダプターの型が、ディスパッチの呼び出しの型と違う | インスタンスがメソッドの引数の一部だけを名前で受け取り、残りを受け取る関数を返すと、`dyn` の値で呼んだ結果がメモリのアドレスになるか、異常終了する | S |
| [GC57](../_features/GC57-unreachable-move-gives-away-live-slot.md) | メモリ安全性。解放計画が、経路の届かないムーブを、格納場所を引き継げるムーブと答える | `if` や `match` の分岐で、`continue`・`break`・`return` の後ろに変数を書くと、その変数の格納場所に別の分岐の値が書かれ、解放済みのメモリを読むか、2 回解放する | S |
| [GC58](../_features/GC58-pattern-takes-part-of-meeting-slot.md) | メモリ安全性。分岐が合流するスロットを、分岐の中のパターンが引き継がないようにする検査の誤り | 大きい値の一部として取り出したレコードを、`if` の片方の分岐でそのまま渡し、もう片方の分岐で分解して作り直すと、新しい値の一部が解放され、解放済みのメモリを読むか、2 回解放する | S |
| [GD64](../_features/GD64-operand-of-operator-not-borrowed.md) | メモリ安全性。借用検査が左のオペランドの借用を記録しない | 参照か関数値を持つ型の `a == b` や `a + b` で、右のオペランドが `a` を move・代入・排他借用しても受理され、解放済みのメモリか書き換わった値を読む | S |
| [GD65](../_features/GD65-pattern-copy-kept-as-view.md) | A・B: メモリ安全性。パターンが束縛する Copy の値の複製を省く条件の誤り。C: 正しいプログラムの拒否 | パターンを 2 段に分けるかアクティブパターンを使うと、取り出した `[i64]` などの Copy の値が複製されず、元の値を move するか置き換えた後に解放済みのメモリを読む（消費する腕の中では、2 段目で取り出した値の move が `E1012` になる） | M |
| [GA89](../_features/GA89-list-literal-element-moved-without-relocation.md) | メモリ安全性。スタックに置いた値をヒープへ移す処理の漏れ | リストリテラルを `first :: _` などで分解し、要素か `tail` を move すると、文字列の定数かスタックのメモリを解放して、プログラムが異常終了する | S |
| [GA98](../_features/GA98-arm64-o0-aggregate-argument-layout.md) | メモリ安全性。値渡しの引数の、スタック上の配置の食い違い | arm64 の Mac の `tsuzuri test`（`-O0`）で、レジスターに載らないレコードや配列の小さいフィールドが呼び出し先に正しく渡らず、別の値になるか SIGSEGV で終わる | M |
| [GA99](../_features/GA99-tail-call-argument-early-return-clobbers-result.md) | メモリ安全性。待っている引数と関数の結果が、同じ置き場を使う | 末尾の呼び出しの引数の中で `return` すると、返した 64 バイト超のレコードが、空の文字列や null のポインターになって届く | S |
| [GC59](../_features/GC59-for-source-dropped-before-body-locals-on-return.md) | メモリ安全性。ジャンプで抜けるときの解放の順序の誤り | `for x in f () do` の本体から `return` か例外で抜けると、回していたコレクションが本体の変数より先に解放され、要素を借用した変数の `Drop` が解放済みのメモリを読み書きする | S |
| [GD66](../_features/GD66-rational-parse-stack-buffer-overflow.md) | メモリ安全性。スタックのバッファの大きさと、そこへ写す長さの上限の不一致 | 1,025〜4,096 文字の文字列を `Parse.parse` や JSON のデコードで `r64`・`r128` に変換すると、スタックの 1,024 バイトのバッファの外にその文字が書かれ、SIGSEGV か SIGBUS で終わる | S |
| [GD67](../_features/GD67-string-views-read-text-after-its-owner-is-freed.md) | メモリ安全性。文字列を作らない最適化の条件の誤り | 借用した文字列を `String.split` や `+` に渡し、その結果を使い終わる前に元の文字列を解放すると、解放済みのメモリを読んで違う値を返す | S |
| [GB32](../_features/GB32-nocapture-exclusive-slice-elements.md) | メモリ安全性。LLVM に伝える関数属性 `nocapture` の条件の誤り | 参照を排他スライス `ref mut [ref T..]` に書き込む関数を呼ぶと、既定の `-O3` で呼び出し元の変数が初期化されず、スタックの未初期化のメモリを読む | S |
| [GC60](../_features/GC60-recursive-cell-reused-while-value-is-bound.md) | メモリ安全性。再帰共用体のセルを再利用する条件の誤り | `match` の腕が一致した値の全体を変数に束縛すると、腕の本体が作る再帰共用体のノードが、その値のセルを上書きするか null の指す場所へ書かれ、値が変わるか SIGSEGV で終わる | S |
| [GC77](../_features/GC77-captured-seq-closure-clone-calls-null.md) | メモリ安全性。`Seq` の状態のボックスを複製する関数の抜け | `Seq.map` や `Seq.unfold` の列を捕捉した関数値を 2 回呼び出すか複製すると、null を呼び出して異常終了するか、何も出力せずに終了コード 0 で終わる | S |
| [GB01](../_features/GB01-jump-after-record-wrapper-argument-double-free.md) | メモリ安全性。二重解放、解放後の読み出し、スタックのメモリの解放、解放漏れ。評価を終えた一時値の一覧に登録する値の誤り | コールバックを入れたレコードを引数に渡し、後の引数が `return`・`break`・`continue`・例外で抜けると、渡した値が 2 回解放されるか漏れるか、スタックのメモリが解放されて、別の値になるか異常終了する | S |
| [GD48](../_features/GD48-reject-writes-through-shared-references.md) | メモリ安全性。借用検査と型検査が、共有参照を通した代入と排他借用を受理する | 共有参照を、`ref mut` と一緒に貸すか、`ref mut` のレコードか `let mut` の変数に入れると、`view[0] = 9` が拒否されず、変更できない値が書き換わるか、解放後のメモリを読むか、異常終了する | S |

## 仕様

### レーン

同じレーンのチケットは、主に変えるファイルが重なるので、表の順にマージします。別のレーンのチケットも同じファイルを少し変えることがあるので、並列に進める前に `node scripts/repo-kb.mjs train --limit <N> --lanes <K>` で重なりを確かめます。

| レーン | 子チケット（着手の順） | 主に変えるファイル |
| --- | --- | --- |
| 簡約器: 値の位置に場所を置く・借用の一時値の寿命を変える | GB84 | `docs/architecture/04-ownership-and-lowering.md`、`src/llvm_simplify.rs` |
| 簡約器: 例外・解放の順・末尾呼び出し | GB31 | `src/llvm_ce_inline.rs`、`docs/architecture/04-ownership-and-lowering.md`、`src/llvm_simplify.rs` |
| ループの融合: 変換と参照の要素 | GA90・GA92 | `docs/architecture/04-ownership-and-lowering.md`、`src/fusion_law.rs` |
| ループの融合: 文の順と早い脱出 | GB18 | `docs/architecture/04-ownership-and-lowering.md`、`src/fusion_law.rs`、`src/effects.rs` |
| ループの融合: 局所変数・長さ・要素数 | GB86・GC26 | `docs/architecture/04-ownership-and-lowering.md`、`src/fusion_law.rs` |
| 借用検査: 「結果は何も借りない」の事実・メモ・演算子とパイプラインの結果 | GC34・GC46 | `src/ownership.rs`、`src/ownership/checker_body.rs`、`src/check.rs`、`src/polymorph/specializer.rs`、`docs/language/01-overview-and-declarations.md` |
| 借用検査: 関数の要約に載らない保存と、早く終わる借用の事実 | GD62・GD63 | `src/ownership/tests.rs`、`src/ownership.rs`、`docs/architecture/04-ownership-and-lowering.md`、`src/ownership/call_facts.rs`、`src/ownership/checker_body.rs` |
| 借用検査と降下: パターン・dyn・リストリテラル | GC55・GC56・GC57・GC58 | `docs/architecture/04-ownership-and-lowering.md`、`src/call_specialization.rs`、`src/check.rs`、`docs/architecture/03-frontend-and-types.md`、`src/polymorph/specializer.rs` |
| 借用検査と降下: 演算子のオペランド・パターンの借用・リストリテラル | GA89・GD64・GD65 | `src/ownership/checker_body.rs`、`docs/architecture/04-ownership-and-lowering.md`、`src/ownership_control.rs`、`src/last_use.rs`、`src/llvm_frame.rs` |
| 引数の渡し方: arm64 の `-O0` のスタック・末尾ジャンプ・bindgen | GA98・GA99 | `src/llvm/emitter_expr.rs`、`src/test_runner.rs`、`src/driver.rs`、`src/driver/tests.rs`、`src/llvm_inplace.rs` |
| `let rec`・契約・`for` の降下 | GC59 | `docs/architecture/03-frontend-and-types.md`、`docs/language/05-control-and-expressions.md`、`src/llvm_control.rs` |
| 数値の std: 有理数と固定小数点 | GD66 | `src/runtime/numeric.ll`、`docs/architecture/04-ownership-and-lowering.md`、`src/llvm/emitter_builtins.rs`、`src/runtime/math.ll`、`src/runtime/numeric.c` |
| 文字列の遅延分割と仮想連結 | GD67 | `src/llvm/emitter_expr.rs`、`src/llvm_control.rs`、`src/llvm.rs`、`src/call_specialization.rs`、`docs/architecture/04-ownership-and-lowering.md` |
| LLVM の関数属性と、CPU の版を選ぶ関数 | GB32 | `src/check.rs`、`src/llvm_facts.rs` |
| ヒープのセルの再利用 | GC60 | `src/llvm_recursive.rs`、`docs/architecture/04-ownership-and-lowering.md` |
| 反復子と std のハンドル | GC77 | `docs/architecture/03-frontend-and-types.md`、`docs/architecture/04-ownership-and-lowering.md`、`src/llvm/emitter_builtins.rs`、`src/llvm_tzroutine_stack.rs` |
| 早い脱出（return・break・continue・例外）と一時値の解放 | GB01 | `src/llvm/emitter_expr.rs`、`docs/architecture/04-ownership-and-lowering.md` |
| 借用検査: 共有参照を通した書き込みの受理 | GD48 | `docs/architecture/04-ownership-and-lowering.md`、`src/ownership/checker_body.rs`、`src/check/checker_expr.rs` |

## 受け入れ条件

- [ ] 子チケット 28 件が完了し、それぞれの受け入れ条件を満たして `_completed/` にある（外す場合は、理由と状態を書く）。
- [ ] 子チケットの再現プログラムが、すべて回帰テストとして `tests/` に入っている。
- [ ] T2 の検証、`node scripts/check-pr-ready.mjs`、`ci.yml` がすべて通る。
- [ ] 公開の文書（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`・`tsuzuri-docs`）が、直した動作と同じ内容になっている。

## 決定事項

- **D1**（既定案）: 欠陥を、原因の場所ではなく優先度で 4 つの Wave に分ける。メモリの安全性を壊す欠陥の修正を、軽い欠陥の修正より先に着地させるためである。同じファイルを変えるチケットが別の Wave に入るときは、先の Wave のチケットを先にマージする。子チケットの「依存」と「進め方」に書いた順番は、Wave の順とレーンの順より優先する。PW12 の 2 件は、PW13 のチケットを先に直す（GC56 は GC61 の後、GC77 は GC79 の後）。
- **D2**（既定案）: 子チケットを、前の Wave の親に依存させない。「依存」に書いた子チケットどうしの順番のほかは、欠陥が互いに独立していて、1 件ずつでも直せるためである。
- **D3**（既定案）: 修正と同じコミットに、再現プログラムの回帰テストを入れる。
