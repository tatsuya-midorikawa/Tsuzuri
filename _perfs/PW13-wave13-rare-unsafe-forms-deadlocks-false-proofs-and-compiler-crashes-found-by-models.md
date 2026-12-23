# PW13: Wave 13: Lean 4 と F* のモデルで見つけた、まれな形のメモリ破壊・デッドロック・誤った証明・コンパイラの異常終了を直す（P1 の 77 件の一括実装）

| 項目 | 内容 |
| --- | --- |
| ID | PW13 |
| 分類 | Wave（実装単位の親チケット。不具合の修正） |
| 優先度 | P1（P0 と同じ種類の誤りが、まれな書き方か限られた条件で起きるもの、並行処理が止まるもの、`tsuzuri prove` が誤った契約を証明済みとするもの、もっともなプログラムでコンパイラが異常終了するもの） |
| 規模 | XL（子チケット 77 件：S 57 件・M 19 件・L 1 件） |
| 依存 | [GA91](../_features/GA91-let-rec-group-entry-facts.md), [GB85](../_features/GB85-simplify-preserve-explicit-ref-temporary-lifetime.md), [GB87](../_features/GB87-simplify-borrowed-callback-copy-dangles.md), [GB34](../_features/GB34-simplifier-keeps-tail-call-kinds.md), [GA93](../_features/GA93-callback-through-two-wrappers-invalid-ir.md), [GA94](../_features/GA94-let-else-jump-in-value-block-invalid-ir.md), [GD68](../_features/GD68-fusion-moves-loop-header-pushes-past-exits.md), [GB88](../_features/GB88-fusion-panics-on-new-element-type-and-lost-binding.md), [GB89](../_features/GB89-fusion-loses-negative-length-and-heap-limit-traps.md), [GD69](../_features/GD69-callback-result-borrow-proof-lost-at-joins-and-returns.md), [GD70](../_features/GD70-pipeline-topic-skips-escape-checks.md), [GA95](../_features/GA95-partial-callbacks-keep-exclusive-captures.md), [GA97](../_features/GA97-callee-keeps-borrow-of-temporary-argument.md), [GB02](../_features/GB02-operand-store-target-loses-borrow.md), [GC61](../_features/GC61-dyn-slot-store-facts-by-vtable-slot.md), [GB03](../_features/GB03-bindgen-narrow-stack-arguments-apple-arm64.md), [GC62](../_features/GC62-let-rec-direct-call-sees-slice-writes-to-captured-array.md), [GC63](../_features/GC63-ensures-body-needs-its-own-scope-for-early-return.md), [GC18](../_features/GC18-thinlto-unify-equal-struct-layouts.md), [GD71](../_features/GD71-rational-approximate-and-zero-plus-min.md), [GB35](../_features/GB35-floor-div-and-ieee-remainder-wrong-integer-quotient.md), [GB36](../_features/GB36-trap-boundary-restores-caller-thread-state.md), [GB37](../_features/GB37-false-deadlock-while-host-thread-will-wake.md), [GB38](../_features/GB38-wasm-threads-false-deadlock-help-rule.md), [GC19](../_features/GC19-wake-an-idle-processor-after-handoff-and-yield.md), [GC20](../_features/GC20-refresh-running-record-after-blocking-call.md), [GC21](../_features/GC21-preempt-loops-of-bulk-copies-and-fills.md), [GC22](../_features/GC22-keep-readiness-for-every-waiter-of-a-socket.md), [GB04](../_features/GB04-seq-callback-missing-from-concurrency-callgraph.md), [GB05](../_features/GB05-prove-ignores-traps-in-user-drop.md), [GB06](../_features/GB06-prove-skips-generic-and-active-pattern-contracts.md), [GC97](../_features/GC97-contract-tests-early-return.md), [GC23](../_features/GC23-wasm-heap-grows-every-round.md), [GC24](../_features/GC24-type-level-const-comparisons-evaluated-at-64-bits.md), [GC78](../_features/GC78-pure-check-misses-element-instances.md), [GD17](../_features/GD17-regex-nullable-loop-priority.md), [GD18](../_features/GD18-resident-body-edit-panics-or-misses-e1013.md), [GD19](../_features/GD19-resident-knowledge-graph-loses-tests.md), [GB07](../_features/GB07-tzroutine-stack-bound-undercounts-aggregate-spills.md), [GB08](../_features/GB08-net-read-frame-jumps-over-tzroutine-stack-guard.md), [GB09](../_features/GB09-tzroutine-stack-bound-ignores-llvm-inlining.md), [GD38](../_features/GD38-implicit-computation-body-builder-selection.md), [GD39](../_features/GD39-bare-return-operand-and-interpolation-b-hole.md), [GD49](../_features/GD49-brace-first-indented-body-ends-early.md), [GB39](../_features/GB39-mask8x32-crosses-cpu-version-boundary.md), [GC64](../_features/GC64-recursive-cell-leaf-lost-across-alternatives.md), [GD20](../_features/GD20-moved-exclusive-reference-skips-kept-borrow.md), [GD21](../_features/GD21-callback-store-through-local-wrapper-lost.md), [GD22](../_features/GD22-unseen-function-value-lends-its-own-value.md), [GD23](../_features/GD23-lender-parameter-keeps-callee-local.md), [GD24](../_features/GD24-function-value-handing-out-writer-is-no-sink.md), [GC98](../_features/GC98-process-run-overlap-sigpipe-and-inherited-pipe.md), [GC99](../_features/GC99-file-write-to-broken-pipe-ends-process-by-sigpipe.md), [GD01](../_features/GD01-concurrent-io-gets-mixes-lines-over-1025-bytes.md), [GD02](../_features/GD02-closed-std-descriptor-reused-by-opened-file.md), [GC79](../_features/GC79-seq-hidden-state-capture-check.md), [GC80](../_features/GC80-trap-return-stale-tracked-entry-double-free.md), [GC81](../_features/GC81-shared-libraries-share-tsuzuri-alloc.md), [GB10](../_features/GB10-jump-leaks-formatted-hole-buffer.md), [GD25](../_features/GD25-while-let-in-builder-recurses-instead-of-while.md), [GD56](../_features/GD56-header-callback-types-panic.md), [GD57](../_features/GD57-export-replaces-runtime-helper.md), [GD50](../_features/GD50-polynomial-roots-balance-companion-matrix.md), [GB40](../_features/GB40-linalg-pivot-tolerance-false-singular.md), [GB41](../_features/GB41-svd-rotation-threshold-never-settles.md), [GB42](../_features/GB42-cholesky-solve-batched-factor-vector-rhs.md), [GB43](../_features/GB43-einsum-ellipsis-different-ranks-trap.md), [GD40](../_features/GD40-eig-scale-invariance.md), [GD41](../_features/GD41-eig-shared-blocks-and-shift-stalls.md), [GD26](../_features/GD26-com-clone-cast-of-temporary-panics.md), [GD27](../_features/GD27-objc-block-state-lost-in-parallel-emission.md), [GD28](../_features/GD28-pin-callbacks-called-from-objc-release.md), [GD29](../_features/GD29-windows-extern-collides-with-runtime-declarations.md), [GB44](../_features/GB44-net-accept-unix-drops-closed-client-on-macos.md), [GC82](../_features/GC82-affected-tests-ignore-const-type-manifest-changes.md), [GC83](../_features/GC83-repl-merge-replaces-wrong-items.md), [GD72](../_features/GD72-index-assignment-moves-or-misreads-exclusive-reference.md) |
| 後続 | – |
| 関連 | [PW12](PW12-wave12-memory-safety-and-wrong-results-found-by-lean-and-fstar-models.md)・[PW14](PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md)・[PW15](PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 子チケット | GA91・GB85・GB87・GB34・GA93・GA94・GD68・GB88・GB89・GD69・GD70・GA95・GA97・GB02・GC61・GB03・GC62・GC63・GC18・GD71・GB35・GB36・GB37・GB38・GC19・GC20・GC21・GC22・GB04・GB05・GB06・GC97・GC23・GC24・GC78・GD17・GD18・GD19・GB07・GB08・GB09・GD38・GD39・GD49・GB39・GC64・GD20・GD21・GD22・GD23・GD24・GC98・GC99・GD01・GD02・GC79・GC80・GC81・GB10・GD25・GD56・GD57・GD50・GB40・GB41・GB42・GB43・GD40・GD41・GD26・GD27・GD28・GD29・GB44・GC82・GC83・GD72 |
| 状態 | todo |
| 起票 | 2026-12-23（利用者の指示で、コンパイラ・実行時・std の 71 領域を Lean 4 と F* でモデル化し、反例を網羅的に探した。見つけた欠陥は、別の担当が最初から再現して確かめ、チケットにしてから、さらに別の担当が独立にレビューした。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。調べた範囲と、調べていない範囲は [PW12-appendix-coverage.md](PW12-appendix-coverage.md) に書いた） |
| 承認 | 次の子チケットだけ承認が要る: GB37（D1（共有の `Anchor` が生きている間と、メインスレッドへ投入した関数が残っている間は、デッドロックを判定しない））、GB38（D1（チャネルで待つスレッドが、未着手のチャンクを手伝う条件を、ほかのスレッドもすべて待っているときだけに狭める））、GD38（D1（無修飾の `do` のある `match` のアームと分岐の扱い）、D2（`IO` 以外のビルダーの型を返す関数の中の `do! IO…` の扱い））、GD49（D1 キーワードと同じ行で始まる本体の次の行が、そのキーワードの行の先頭より深い列にあるとき、`E0002` にするか、本体に含めるか、今の読み方を仕様に書くか（既定案は `E0002`））、GC99（D1（`IO.try_puts` などで壊れたパイプから回復できるという利用者向けの文書を直すか、実装を文書に合わせるか。A と B は不要））、GD57（D1（ランタイムの名前を `tsuzuri_` に変えるか、当たる公開名を `check` で断るか））、GD50（D1（`tsuzuri-docs` の、単根の精度の約束に条件を足す））、GB40（D1 `det`・`slogdet` はしきい値を使わず、整数の特異行列でも丸めのために 0 にならないことがある）、GC83（D1（同じファイルを `:load` し直したとき、前の `:load` が入れた項目を、名前のない文も含めて全部置き換えるか。B〜E と A の手順 1 は承認を待たずに進められる））。ほかは不要 |
| 改善する劣位 | 条件がそろったときだけ、メモリの破壊・停止・誤った証明・コンパイラの異常終了が起き、テストで見つけにくい |
| 手本にする既存実装 | [PW08](_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md)・[PW11](_completed/PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md)（調査で見つけた不具合のチケットを束ねた Wave） |
| 主な影響ファイル | `src/ownership/checker_body.rs`（9 件）、`src/runtime/tzroutine.c`（8 件）、`src/llvm.rs`（7 件）、`src/ownership/call_facts.rs`（7 件）、`std/Linalg.tz`（7 件）、`src/llvm_simplify.rs`（6 件）、`src/ownership.rs`（5 件）、`src/fusion_law.rs`（4 件）、`src/llvm_tzroutine_stack.rs`（4 件）、`src/llvm/emitter_expr.rs`（3 件）、`src/runtime/math.ll`（3 件）、`src/check.rs`（3 件）。すべての一覧は子チケットの欄にある |
| 計測対象 | なし（性能の向上は主張しない） |

## 実装者向け早見

- このチケットは **Wave 13 の親チケット**です。子チケットは 77 件で、優先度は P1 です。
- 同じ調査で見つけた欠陥を、優先度で 4 つの Wave に分けました。P0 が [PW12](PW12-wave12-memory-safety-and-wrong-results-found-by-lean-and-fstar-models.md)、P1 が [PW13](PW13-wave13-rare-unsafe-forms-deadlocks-false-proofs-and-compiler-crashes-found-by-models.md)、P2 が [PW14](PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md)、P3 が [PW15](PW15-wave15-minor-defects-and-documentation-found-by-models.md) です（D1）。
- 「依存」のない子チケットは、互いに独立して着手できます。同じファイルを変えるものだけ、レーンの中で順にマージします（D2）。
- 行番号は、すべて HEAD `53d32133` のものです。着手時に位置が変わっているときは、関数名で探します。
- 調べた範囲と方法は [PW12-appendix-coverage.md](PW12-appendix-coverage.md) にあります。子チケットの付録（`<ID>-appendix-model.md`）は、反例の核だけを取り出したモデルで、`lean <ファイル>` で確かめられます。

## 目的

1. 限られた条件で起きるメモリ破壊と誤った結果を、P0 と同じ基準で直す。
2. tzroutine の偽のデッドロックの報告と、起きるはずの起床の遅れをなくす。
3. `tsuzuri prove` と、純粋性・停止性・`@no_trap` の検査が、成り立たない性質を受理しないようにする。
4. `check` を通るプログラムで、コンパイラが panic せず、LLVM が拒否する IR を出さないようにする。

## 着手条件と停止条件

### 着手条件

- `main` の最新の `ci.yml` が成功していること。
- 着手するチケットの再現プログラムが、その時点のコンパイラでも同じ結果になること。直っていたときは、直したコミットを子チケットに書いて閉じること。
- [PW12](PW12-wave12-memory-safety-and-wrong-results-found-by-lean-and-fstar-models.md) と同じファイルを変えるチケットは、PW12 のチケットがマージされた後の `main` から始めること。ただし GC61 と GC79 は、PW12 の GC56 と GC77 が依存するので、PW12 を待たずに始める（D1）。

### 停止条件

- **S1**: 子チケットの修正で、今受理されて正しく動いているプログラムが拒否されるか、結果が変わる場合。そのチケットをトレインから外し、`blocked` にする。
- **S2**: トレインの CI で、1 つの子チケットだけが失敗する場合。`git rebase --onto` でそのコミットを外し、ほかを先に着地させる（G70）。

## 現状と計測

次の表の不具合は、P0 と同じ原因の別の形、並行処理のランタイムの状態遷移の抜け、`tsuzuri prove` などの検査の抜け、コンパイラの異常終了の 4 種類です。発生の条件は、子チケットの「現状」にあります。

| ID | 種別 | 内容 | 規模 |
| --- | --- | --- | --- |
| [GA91](../_features/GA91-let-rec-group-entry-facts.md) | 誤った値とメモリ安全性。関数の入口で成り立つ事実を集める規則の誤り | `if` の両側からローカルな `let rec … and …` の別々の関数を呼ぶと、then 側で分かった値の範囲が else 側の値にも使われ、既定のビルドが誤った値を返すか配列の外を読み書きする | S |
| [GB85](../_features/GB85-simplify-preserve-explicit-ref-temporary-lifetime.md) | メモリ安全性。型付き AST の簡約が、明示的な `ref (値)` の一時値の寿命を変える | `ref (値)` の一時値が、既定の最適化で、文の終わりを過ぎても解放されず、`Drop` が解放済みのメモリを読むか、デッドロックになる | S |
| [GB87](../_features/GB87-simplify-borrowed-callback-copy-dangles.md) | メモリ安全性。型付き AST の簡約が、借りた関数値を、寿命の短いコピーに置き換える | 借りた関数 `ref f` をそのまま返す関数を呼ぶと、既定の最適化で、結果が解放済みのコピーを指し、呼び出すとクラッシュする | S |
| [GB34](../_features/GB34-simplifier-keeps-tail-call-kinds.md) | 末尾呼び出しの種類。簡約器が、名前での呼び出しと関数値を介した呼び出しを書き換え合う | 既定の最適化で、捕捉のないローカルな `let rec` がループにならずスタックがあふれ、関数値を介した再帰呼び出しは逆にループになって `Drop` が早く動く | S |
| [GA93](../_features/GA93-callback-through-two-wrappers-invalid-ir.md) | 受理済みのプログラムのビルドの失敗。簡約器が、参照の変数にクロージャの値を入れる | コールバックを `own` なしで受け取る関数を 2 段重ね、内側が `Array.map` などへ渡すと、既定の設定で無効な LLVM IR になり `E2002` で失敗する | S |
| [GA94](../_features/GA94-let-else-jump-in-value-block-invalid-ir.md) | 受理済みのプログラムのビルドの失敗。値を返さないアームの扱いの誤り | 値を返すブロックの中で `let … else { continue }` か `else { break }` を書くと、既定の設定で無効な LLVM IR になり `E2002` で失敗する | S |
| [GD68](../_features/GD68-fusion-moves-loop-header-pushes-past-exits.md) | 最適化の誤り。ループの融合が、push の場所を調べる条件の漏れ | 配列を作るループの見出しかパターンの引数に `Vec.push_mut` があり、読むループが途中で抜けると、既定の設定で別の値になるか、コンパイラがパニックする | S |
| [GB88](../_features/GB88-fusion-panics-on-new-element-type-and-lost-binding.md) | コンパイラのパニック。配列の融合が、コード生成の受け取れない型付き AST を作る | `Array.filter` の後に要素の型を変える `Array.map` と、作った配列を写して読み返す関数が、既定の設定でコンパイラのパニックになる | S |
| [GB89](../_features/GB89-fusion-loses-negative-length-and-heap-limit-traps.md) | 最適化の誤り。前の融合が残した長さの検査を、次の融合がトラップしない式として扱う | 配列の融合を重ねると、負の長さやメモリーの上限のトラップが消えるか、別のトラップが先に起きる | S |
| [GD69](../_features/GD69-callback-result-borrow-proof-lost-at-joins-and-returns.md) | メモリ安全性。借用検査の「コールバックの結果は借用を持たない」の証明の誤り | `Mutex.with_lock` や `Anchor.read` のコールバックを、分岐で代入した変数・途中の `return`・パイプで渡すと、ロック中の値の借用を返しても受理され、解放済みのメモリを読む | S |
| [GD70](../_features/GD70-pipeline-topic-skips-escape-checks.md) | メモリ安全性。借用検査を省く条件の誤り | `値 \|> Channel.send jobs $` と書くと、チャネル・アンカー・ロックの借用検査が省かれ、残した関数が解放済みのメモリを読む | S |
| [GA95](../_features/GA95-partial-callbacks-keep-exclusive-captures.md) | メモリ安全性。借用検査が、部分適用として残るラムダに排他借用の捕捉を許す条件の抜け | `new [T] (n, f)` に引数が 1 つ多いラムダを渡すと、排他で捕捉した変数を持つ関数が配列に残り、要素の中で別の要素を呼ぶと解放した配列を読む | S |
| [GA97](../_features/GA97-callee-keeps-borrow-of-temporary-argument.md) | メモリ安全性。借用検査が、一時値への参照を保存する呼び出しを見落とす | `$"…"` や計算の結果を参照の引数に渡すと、呼び出し先がその参照を、値で受け取った `Rc`・`Arc` のセル、添字の結果、`Anchor` に残しても受理され、破棄済みの値を読む | M |
| [GB02](../_features/GB02-operand-store-target-loses-borrow.md) | メモリ安全性。借用検査が、演算子と添字のオペランドへの格納を記録しない | `a == b` や `sizes[key]` の `instance` が、片方のオペランドの借用をもう片方のオペランドのセルに保存しても記録されず、解放済みのメモリを読む | S |
| [GC61](../_features/GC61-dyn-slot-store-facts-by-vtable-slot.md) | メモリ安全性。借用検査が、`dyn` のメソッドの呼び出し先を引数の数で探す。同じ誤りで、安全なプログラムも拒否する | 引数の一部だけを名前で受け取るインスタンスの `dyn` のメソッドが参照を格納しても借用検査が見落とし、解放済みのメモリを読むプログラムが受理される | S |
| [GB03](../_features/GB03-bindgen-narrow-stack-arguments-apple-arm64.md) | FFI。C の ABI と一致しない宣言の生成 | macOS の arm64 で `tsuzuri bindgen` が生成した宣言を使って C の関数を呼ぶと、レジスターに載らない `bool` や 8・16 ビットの引数が、警告なしに別の値になって届く | S |
| [GC62](../_features/GC62-let-rec-direct-call-sees-slice-writes-to-captured-array.md) | 誤った結果。捕捉した変数が書き換えられないことの判定の漏れ | `let rec` の関数が捕捉した固定長配列を `Array.sort_mut` などで書き換えると、後で定義した `let rec` の関数からの呼び出しだけが、書き換え後の値を使う | S |
| [GC63](../_features/GC63-ensures-body-needs-its-own-scope-for-early-return.md) | メモリ安全性。早期リターンで解放する範囲の誤り | `@ensures` のある関数で、呼び出しの引数の中から `return` すると、まだ作っていない一時値が解放されるか、作り終えた引数が解放されない | S |
| [GC18](../_features/GC18-thinlto-unify-equal-struct-layouts.md) | コード生成の誤りと性能。ThinLTO が関数をほかの unit へ取り込むときに、呼び出しと呼ばれる関数の型がずれる | レコードや文字列の固定長配列を関数に渡すと、wasm32 の既定のビルドが `unreachable` でトラップし、同じ原因で native の小さい関数の呼び出しがインライン展開されない | S |
| [GD71](../_features/GD71-rational-approximate-and-zero-plus-min.md) | 計算の結果の誤り。A: 分母の上限を分子に当てる誤り。B: 範囲検査の抜け | `Rational.approximate` が、整数部が分母の上限より大きい値に上限の数をそのまま返し、`0r` と整数の最小値の足し算と引き算が、オーバーフローにならずに範囲外の値を返す | S |
| [GB35](../_features/GB35-floor-div-and-ieee-remainder-wrong-integer-quotient.md) | 数値の誤り。丸めた中間値で整数の商を決める | `Math.floor_div 2.5 0.7` が 3 ではなく 2 を返し、`Math.ieee_remainder` が非正規化数に近い除数で、最も近い整数商ではない余りを返す | S |
| [GB36](../_features/GB36-trap-boundary-restores-caller-thread-state.md) | メモリ安全性と排他制御。捕捉したトラップの後始末の誤り | ホストの関数の中で呼んだ `tsuzuri_try_<name>` がトラップすると、呼び出し元が持つ `Mutex` が解放され、tzroutine のワーカーではプロセスが SIGSEGV で終わる | M |
| [GB37](../_features/GB37-false-deadlock-while-host-thread-will-wake.md) | デッドロックの判定の誤り。正しいプログラムを終わらせる | ホストのスレッドが共有の `Anchor` か `MainThread.post` を通して終わらせる待ちが、デッドロックと判定され、プロセスがトラップで終わる | M |
| [GB38](../_features/GB38-wasm-threads-false-deadlock-help-rule.md) | デッドロックの判定の誤り。待つスレッドがほかのチャンクを手伝う条件の誤り | `--wasm-feature threads` で、`DataChannel` で受け渡しをする 2 つのチャンクのほかに、Worker の数以上のチャンクがあると、デッドロックと判定されてトラップする | S |
| [GC19](../_features/GC19-wake-an-idle-processor-after-handoff-and-yield.md) | 活性。スケジューラーの起こし忘れ | ほかの tzroutine がブロッキング呼び出しに入ると、空いた P が使われず、走れる tzroutine がその呼び出しの終わりまで走らないことがある | S |
| [GC20](../_features/GC20-refresh-running-record-after-blocking-call.md) | 活性。プリエンプションの信号を別の OS スレッドに送る | ブロッキング呼び出しから戻った tzroutine がプリエンプトされなくなり、ほかの tzroutine が走らないままになることがある | S |
| [GC21](../_features/GC21-preempt-loops-of-bulk-copies-and-fills.md) | 活性。プリエンプションの検査を入れる場所の漏れ | 大きい配列の複製や長い文字列の比較をくり返すループがプリエンプトされず、ほかの tzroutine が走らないままになる | M |
| [GC22](../_features/GC22-keep-readiness-for-every-waiter-of-a-socket.md) | 活性。netpoller の起こし忘れ | 同じソケットを 2 つ以上の tzroutine が待つと、データや接続が届いているのに、1 つが起こされないままになることがある | S |
| [GB04](../_features/GB04-seq-callback-missing-from-concurrency-callgraph.md) | 並行処理とメモリ安全性。コールグラフの辺の不足 | `Seq.map` などのコールバックで起動した tzroutine を `main`・`export`・`test` が待たずに終わり、コールバックが呼ぶ関数のスタックの溢れも検出されない | S |
| [GB05](../_features/GB05-prove-ignores-traps-in-user-drop.md) | 誤った証明。値の破棄で実行されるコードの変換の漏れ | 値の破棄で実行される利用者の `Drop.drop` がトラップする関数を、`tsuzuri prove` が `proved` と報告する | S |
| [GB06](../_features/GB06-prove-skips-generic-and-active-pattern-contracts.md) | 検査の漏れ。証明の対象の選び方の誤り | ジェネリック関数とアクティブパターンの契約を、`tsuzuri prove` が何も表示せずに調べないまま、終了コード 0 で成功にする | M |
| [GC97](../_features/GC97-contract-tests-early-return.md) | A・B は契約のテストの生成の誤り、C は最適化による `@ensures` の検査の漏れ | 早期 `return` のある関数の契約を `tsuzuri test --contracts test` が誤って判定するか `E1003` で拒否し、関数値を返す関数では `tsuzuri run` が `@ensures` の検査を飛ばす | S |
| [GC23](../_features/GC23-wasm-heap-grows-every-round.md) | WebAssembly のヒープの、空きブロックを選ぶ規則。メモリが足りるプログラムの中断 | 一時配列をまとめて作って捨てるループが、WebAssembly でだけ 1 回ごとにヒープを伸ばし、約 200 KB しか使わないのに 195 回で中断する | S |
| [GC24](../_features/GC24-type-level-const-comparisons-evaluated-at-64-bits.md) | 誤った値。型の位置で使う定数を、リテラルの型を決めずに 64 ビットで計算する | `65536 * 65536 > 0` のように `i64` の被演算子がない比較を含む定数が、配列の長さと `::<B>` の引数では、値として使うときと違う値になる | S |
| [GC78](../_features/GC78-pure-check-misses-element-instances.md) | 純粋性の検査の抜け。`Domain.run` ではメモリ安全性 | `pure def` と `Domain.run` の検査が、文字列補間と、タプル・配列・リストの比較・`Hash`・`Display` が呼ぶ要素のインスタンスを見逃し、副作用のある関数を受理する | S |
| [GD17](../_features/GD17-regex-nullable-loop-priority.md) | 誤った値。正規表現の繰り返しの優先順位の誤り | `<(.*?)+>` のように、空に一致できる本体を `+`・`{n,}`・`*` で繰り返すと、`Regex.find` と `Regex.captures` が違う範囲を返すか、どちらも Rust の `regex` より長い範囲を返す | S |
| [GD18](../_features/GD18-resident-body-edit-panics-or-misses-e1013.md) | コンパイラのパニックと、メモリ安全性。常駐プロセスの解析の、差分の更新の漏れ | 関数の本体を編集すると、`tsuzuri watch`・`lsp` がパニックで終わるか、`watch`・`serve`・`lsp` が、単独の `check` なら `E1013` で拒否するメモリ安全でないプログラムを受理する | S |
| [GD19](../_features/GD19-resident-knowledge-graph-loses-tests.md) | ツールの誤った答え。常駐プロセスが知識グラフを作るときの、テストの抜け | `tsuzuri watch`・`serve` が編集の後に書く知識グラフから、すべてのテストが消え、`tsuzuri test --affected` が、失敗するテストを実行せずに「0 of 0 tests」と終了コード 0 で終わる | S |
| [GB07](../_features/GB07-tzroutine-stack-bound-undercounts-aggregate-spills.md) | `tzroutine` のスタックの上限の計算。集約の値の退避を実際より小さく数える | `ubyte` や `bool` の配列を値として渡す `tzroutine` が、スタックの見積もりが小さすぎるためにスタックオーバーフローで終わる | M |
| [GB08](../_features/GB08-net-read-frame-jumps-over-tzroutine-stack-guard.md) | メモリ安全性。ランタイムの `tzroutine` のスタックのガードが、C の関数の frame より小さい | 128 KiB のスタックで動く `tzroutine` が溢れた状態で `Net.read` を呼ぶと、エラーにならずに、受信したデータがほかの `tzroutine` のスタックに書き込まれる | S |
| [GB09](../_features/GB09-tzroutine-stack-bound-ignores-llvm-inlining.md) | `tzroutine` のスタックの上限の計算。LLVM のインライン展開で大きくなる frame を数えない | 大きいローカル配列を持つ関数を 2 段以上の関数から呼ぶ `tzroutine` が、既定の `-O3` でスタックオーバーフローになる | M |
| [GD38](../_features/GD38-implicit-computation-body-builder-selection.md) | コンピュテーション式。ビルダー名を省略した本体の、ビルダーの選択と展開の誤り | ビルダー名を省略した本体は、束縛の位置や `do` の有無で読み方が変わり、`IO` の値を作るだけで入出力が実行されるか、名前を書いた本体と違う値になるか、正しい本体が `E1003`・`E1018` になる | M |
| [GD39](../_features/GD39-bare-return-operand-and-interpolation-b-hole.md) | 構文解析。オペランドの有無の判定の抜けと、字句解析での `B` 接尾辞の検査位置の誤り | `do!` のある本体で、オペランドのない `return` が次の行の式をオペランドとして読み、結果が黙って変わるか構文エラーになり、`$"…"` の最初の `{B}` も `E0001` になる | S |
| [GD49](../_features/GD49-brace-first-indented-body-ends-early.md) | 構文解析。インデント本体の終わりの判定の誤り | `do`・`then`・`else`・`->` の次の行が `{ … }` で始まると本体が `}` で終わり、同じ字下げの残りの文がループや分岐の外で実行される | M |
| [GB39](../_features/GB39-mask8x32-crosses-cpu-version-boundary.md) | メモリ安全性。CPU の版をまたぐ呼び出しのレジスタの不一致 | `@cpu ["avx2"]` の関数が `mask8x32` を関数に渡すか受け取ると、AVX2 のある x86-64 で値が壊れ、借りただけの配列が書き換わるか SIGSEGV で終わる | S |
| [GC64](../_features/GC64-recursive-cell-leaf-lost-across-alternatives.md) | 所有権。空になったセルだけを解放する条件の誤り | `match` の 1 つの腕の候補が、同じ変数を再帰共用体の違う深さに束縛すると、セルに残った値が解放されず、利用者定義の `Drop` が実行されないか、メモリが漏れる | S |
| [GD20](../_features/GD20-moved-exclusive-reference-skips-kept-borrow.md) | メモリ安全性。借用検査が、排他参照を値として渡すときに、残っている共有の借用を調べる条件の抜け | 参照先の借用をほかの変数に残した後で、排他参照を持つレコードを関数に渡しても拒否されず、残した借用が解放後の配列を読む | M |
| [GD21](../_features/GD21-callback-store-through-local-wrapper-lost.md) | メモリ安全性。書き込みの事実（A31）が、ローカル変数を通して引数の先に届く書き込みを記録しない | 引数の参照をローカル変数のレコードに入れてコールバックに貸すと、コールバックが書き込んだ借用を呼び出し元が記録せず、解放後の配列を読む | M |
| [GD22](../_features/GD22-unseen-function-value-lends-its-own-value.md) | メモリ安全性。本体の見えない関数値を呼ぶときの規則に、関数値が自分で作った値を渡す場合がない | レコードのフィールドの関数が、自分のローカル変数の借用をコールバックに渡すと、コールバックがそれを外に残しても拒否されず、解放後の配列を読む | L |
| [GD23](../_features/GD23-lender-parameter-keeps-callee-local.md) | メモリ安全性。書き込みの事実（A31）の置き換えが、借用の持ち主と書き込み先が別の関数のローカル変数であることを区別しない | 引数で受け取った関数に、ローカル変数の借用を渡す関数を渡すと、その借用が呼び出し元の関数のローカル変数に残っても拒否されず、解放後の配列を読む | M |
| [GD24](../_features/GD24-function-value-handing-out-writer-is-no-sink.md) | メモリ安全性。環境へ書き込む関数値の型を集める走査が、捕捉した値から作った関数を渡す形を数えない | レコードの関数が、捕捉したセルに書き込む関数を作ってコールバックに渡すと、呼び出しがセルに残した借用が記録されず、解放後の配列を読む | S |
| [GC98](../_features/GC98-process-run-overlap-sigpipe-and-inherited-pipe.md) | 異常終了。プロセス全体の設定を、重なる呼び出しがそれぞれ保存して戻す競合 | `Process.run` の呼び出しが 2 つ重なると、プロセス全体が SIGPIPE で終わるか、後で起動する子プロセスが SIGPIPE を無視したままになる | S |
| [GC99](../_features/GC99-file-write-to-broken-pipe-ends-process-by-sigpipe.md) | 異常終了。SIGPIPE を止める場所の誤り | 読み手が閉じたパイプへ `File` で書くと、`Result.Error` が返らずにプロセスが SIGPIPE で終わる（macOS では tzroutine を使うプログラム、`File.write_all` ではすべての POSIX） | S |
| [GD01](../_features/GD01-concurrent-io-gets-mixes-lines-over-1025-bytes.md) | データの混入。1 行を読む途中でロックを放す | 2 つ以上の tzroutine が `IO.gets` を呼ぶと、1,025 バイトを超える行が途中で切れ、別の行の一部とつながって返る | S |
| [GD02](../_features/GD02-closed-std-descriptor-reused-by-opened-file.md) | データの混入。閉じた標準ストリームの記述子の番号を、別のファイルが受け取る | 標準入出力を閉じて起動したプログラムで、`IO.puts` などの出力が最初に開いたファイルかソケットへ書かれ、`IO.gets` がそのファイルの中身を入力として返す | S |
| [GC79](../_features/GC79-seq-hidden-state-capture-check.md) | メモリ安全性。データ競合。`Seq` が隠す値の `Capture` の検査の抜け | `Rc` を状態に持つ `Seq` を別の tzroutine へ渡しても拒否されず、所有者の数の更新が競合して、解放したメモリを読む | S |
| [GC80](../_features/GC80-trap-return-stale-tracked-entry-double-free.md) | メモリ安全性。トラップの境界の追跡表に、解放済みのブロックが残る | `--trap-mode return` の呼び出しの中で確保されたブロックを、通常の object の関数か別のスレッドが解放した後でトラップすると、同じブロックがもう一度解放される | M |
| [GC81](../_features/GC81-shared-libraries-share-tsuzuri-alloc.md) | メモリ安全性。公開アロケータのシンボルの解決の誤り | `--emit shared` の共有ライブラリを、ほかの Tsuzuri の実行ファイルかライブラリと同じプロセスで使うと、メモリの確保が相手の `tsuzuri_alloc` に解決され、異常終了かメモリの漏れになる | S |
| [GB10](../_features/GB10-jump-leaks-formatted-hole-buffer.md) | メモリの解放漏れ。評価を終えた一時値の一覧への登録漏れ | `$"{price:.2} …"` のように `d128`・`f128` を小数の桁数付きで埋め込み、同じ補間の後のプレースホルダーで `return`・`break`・`continue`・例外が起きると、書式のバッファ（`d128` では約 6 KB）が毎回漏れる | S |
| [GD25](../_features/GD25-while-let-in-builder-recurses-instead-of-while.md) | コンピュテーション式の展開の誤り。解放の順序、スタックとメモリの消費、呼ばれるビルダー操作 | `Maybe { }`・`Result { }`・利用者のビルダーの中の `while let` は、各回の値をループが終わるまで解放せず、回数が多いとスタックを使い切って異常終了する | M |
| [GD56](../_features/GD56-header-callback-types-panic.md) | コンパイラのパニックと、誤った C プロトタイプ。型の網羅の漏れ | 可変借用・スライス・`@c_layout` レコードの値を受け渡すコールバックの型が 1 つでもあると、`--emit header` がパニックして C ヘッダーを出せない | S |
| [GD57](../_features/GD57-export-replaces-runtime-helper.md) | 黙って間違った値・メモリの破壊・正しいプログラムをビルドできない。シンボル名の衝突 | `export def bid64_mul` のように、公開名がランタイムの内部関数と同じになると、`-O0` では関係のない計算の結果が黙って変わり、既定の設定ではビルドできない | M |
| [GD50](../_features/GD50-polynomial-roots-balance-companion-matrix.md) | 数値の誤り。固有値の計算の前に行列を平衡化せず、小さい副対角要素を消す判定も粗い | 係数の大きさがそろっていない多項式で、`Polynomial.roots` が、離れた単根をエラーなしに誤った値で返す | M |
| [GB40](../_features/GB40-linalg-pivot-tolerance-false-singular.md) | 数値の誤り。特異行列の判定が、行と列の単位で変わる | 行ごとに大きさが違う正則行列で、`Linalg.det` が 0、`Linalg.slogdet` が `-inf` を返し、`Linalg.solve`・`Linalg.inv` が `SingularMatrix` を返す | S |
| [GB41](../_features/GB41-svd-rotation-threshold-never-settles.md) | 数値計算の誤ったエラー。反復の終了条件が、丸め誤差より厳しい | `Linalg.svdvals [[4, 5], [2, 0], [6, 2]]` や、39 点を通る直線の `Polynomial.fit 1` が、収束しているのに `DidNotConverge` を返す | S |
| [GB42](../_features/GB42-cholesky-solve-batched-factor-vector-rhs.md) | 数値の誤り。中間結果のベクトルを行列として読む | `Linalg.cholesky_solve` に、因子のバッチとベクトルの右辺を渡すと、形も値も誤った結果か、誤った `ShapeMismatch` を返す | S |
| [GB43](../_features/GB43-einsum-ellipsis-different-ranks-trap.md) | 誤ったトラップ。`...` を、オペランドの軸の数より多いラベルに置き換える | `Linalg.einsum "...i,...i->..."` に、`...` の軸の数が違うオペランドを渡すと、エラーではなくトラップになる | S |
| [GD40](../_features/GD40-eig-scale-invariance.md) | 数値の誤り。行列の大きさによらない計算に、絶対値のしきい値と、桁あふれする式を使っている | 要素が 1e-8（`f32` では 3e-4）程度より小さい行列や、1e154 より大きい行列で、`Linalg.eig` が誤った固有値と固有ベクトルを `Result.Ok` で返す | S |
| [GD41](../_features/GD41-eig-shared-blocks-and-shift-stalls.md) | 数値の誤りと、誤ったエラー。固有ベクトルの後退代入、QR 反復のシフト、鏡映の長さ | 同じ振動子が 2 つある系や 1 次遅れを 21 段以上つないだ系の行列で、`Linalg.eig` が固有ベクトルでない列や NaN を返し、下三角の射影行列では `DidNotConverge` か、`f32` で誤った固有値を返す | M |
| [GD26](../_features/GD26-com-clone-cast-of-temporary-panics.md) | コンパイラーの panic。型検査が受理した呼び出しの LLVM への変換漏れ | `Com.clone (make 7)` のように、一時値を `Com.clone`・`Com.cast` へ渡すと、`check` は通るのに `run` と `build` でコンパイラーが panic する | S |
| [GD27](../_features/GD27-objc-block-state-lost-in-parallel-emission.md) | コード生成。並列の IR の出力が、worker の表を捨てる | `ObjC.block` を使うプログラムが、出力する関数が 64 個以上になると、ビルドに失敗するか、別の型の署名を持つ Block を作る | S |
| [GD28](../_features/GD28-pin-callbacks-called-from-objc-release.md) | メモリ安全性。ホストの frame を持つ tzroutine が OS スレッドを手放す | tzroutine の中で Objective-C のオブジェクトを手放すと、`-dealloc` から呼ばれたコールバックがスレッドの固定なしに待ち、ホストの autorelease したオブジェクトが先に解放されるか、プロセスが異常終了する | S |
| [GD29](../_features/GD29-windows-extern-collides-with-runtime-declarations.md) | 正しいプログラムをビルドできない。LLVM IR の宣言の重複 | Windows 向けで、`GetStdHandle`・`WriteFile`・`RaiseFailFastException` などを `@link("kernel32")` 付きの `extern` で宣言して使うと、ビルドが `invalid redefinition` で失敗する | S |
| [GB44](../_features/GB44-net-accept-unix-drops-closed-client-on-macos.md) | データの消失。`accept` の後の `setsockopt` の失敗を、切れた接続とみなす判断の誤り | macOS で、Unix ソケットのクライアントが書き込んですぐ閉じると、`Net.accept_unix` がその接続を届いたデータごと捨て、次の接続を待ち続ける | S |
| [GC82](../_features/GC82-affected-tests-ignore-const-type-manifest-changes.md) | ツールの誤った答え。変更の影響を調べる対象の漏れ | `tsuzuri test --affected BASE` が、`const` の値・型の宣言・`Tsuzuri.toml` の変更や、宣言の削除で失敗するようになったテストを選ばず、「0 of N tests」と終了コード 0 で終わる | M |
| [GC83](../_features/GC83-repl-merge-replaces-wrong-items.md) | 値の誤り、受理した定義の消失、正しい入力の拒否。REPL が置き換える項目の選び方と置く位置の誤り | REPL で編集したファイルを `:load` し直すと、正しいファイルが `E1002` で拒否されるか値が変わり、再定義していない名前が消えることもある | M |
| [GD72](../_features/GD72-index-assignment-moves-or-misreads-exclusive-reference.md) | 正しいプログラムの拒否と、メモリ安全性。添字代入の対象を、場所ではなく参照の値として渡す | `ref mut` の変数 `g` への `g[0] = 9` が、`g` をムーブして次の使用を `E1012` にするか、二重の参照のまま `index_mut` へ渡して SIGSEGV になる | S |

## 仕様

### レーン

同じレーンのチケットは、主に変えるファイルが重なるので、表の順にマージします。別のレーンのチケットも同じファイルを少し変えることがあるので、並列に進める前に `node scripts/repo-kb.mjs train --limit <N> --lanes <K>` で重なりを確かめます。

| レーン | 子チケット（着手の順） | 主に変えるファイル |
| --- | --- | --- |
| 境界検査の除去の誤り | GA91 | `src/ranges_entry.rs`、`docs/architecture/05-llvm-wasm-and-abi.md` |
| 簡約器: 値の位置に場所を置く・借用の一時値の寿命を変える | GB85・GB87 | `src/llvm_simplify.rs`、`docs/architecture/04-ownership-and-lowering.md`、`src/fusion_law.rs` |
| 簡約器: 例外・解放の順・末尾呼び出し | GB34 | `src/llvm.rs`、`docs/architecture/04-ownership-and-lowering.md`、`src/llvm_simplify.rs` |
| 簡約器: パニック・不正な IR・指数時間 | GA93・GA94 | `src/llvm_simplify.rs`、`src/llvm_control.rs` |
| ループの融合: 文の順と早い脱出 | GD68 | `docs/architecture/04-ownership-and-lowering.md`、`src/fusion_law.rs` |
| ループの融合: パニックと消えるトラップ | GB88・GB89 | `docs/architecture/04-ownership-and-lowering.md`、`src/fusion_law.rs`、`src/llvm.rs`、`src/effects.rs` |
| 借用検査: 「結果は何も借りない」の事実・メモ・演算子とパイプラインの結果 | GD69・GD70 | `src/ownership/checker_body.rs`、`src/ownership_control.rs`、`docs/architecture/03-frontend-and-types.md` |
| 借用検査: 関数の要約に載らない保存と、早く終わる借用の事実 | GA95 | `src/ownership.rs`、`src/ownership/call_facts.rs`、`docs/language/03-types-and-memory.md`、`src/ownership/checker_body.rs` |
| 借用検査: 呼び出し先が保存する一時値の借用 | GA97・GB02 | `src/ownership/checker_body.rs`、`src/constants.rs`、`docs/architecture/02-build-cache-and-platform.md`、`src/ownership/call_facts.rs`、`docs/language/03-types-and-memory.md` |
| 借用検査と降下: パターン・dyn・リストリテラル | GC61 | `src/ownership/tests.rs`、`src/llvm_concurrency.rs`、`src/ownership/call_facts.rs`、`docs/language/03-types-and-memory.md` |
| 引数の渡し方: arm64 の `-O0` のスタック・末尾ジャンプ・bindgen | GB03 | `src/bindgen_objc.rs`、`src/bindgen.rs`、`docs/language/01-overview-and-declarations.md`、`src/bindgen_driver.rs` |
| `let rec`・契約・`for` の降下 | GC62・GC63 | `src/closures_rec.rs`、`src/closures.rs`、`src/llvm/emitter_expr.rs` |
| 同じ形の LLVM 名前付き構造体と ThinLTO | GC18 | `docs/architecture/02-build-cache-and-platform.md`、`src/llvm_split.rs`、`src/driver/units.rs` |
| 数値の std: 有理数と固定小数点 | GD71 | `src/runtime/numeric.ll`、`src/runtime/math.ll`、`src/runtime/numeric.c` |
| 数値の std: Math と Complex | GB35 | `src/runtime/math_ext.c`、`src/runtime/math.ll` |
| tzroutine: 境界の捕捉とデッドロックの検出 | GB36・GB37・GB38 | `docs/language/05-control-and-expressions.md`、`src/runtime/tzroutine.c`、`docs/architecture/03-frontend-and-types.md`、`src/runtime/trap.c`、`docs/architecture/01-overview-and-principles.md` |
| tzroutine: スケジューラーとネットワーク待ち | GC19・GC20・GC21・GC22 | `docs/architecture/03-frontend-and-types.md`、`src/runtime/tzroutine.c`、`docs/benchmarks.md`、`src/llvm_preempt.rs`、`docs/language/04-computation-and-concurrency.md` |
| tzroutine: Seq のコールバック・pure def・Context | GB04 | `src/llvm_concurrency.rs`、`docs/architecture/05-llvm-wasm-and-abi.md` |
| prove の誤った判定 | GB05・GB06 | `src/prove.rs`、`docs/language/05-control-and-expressions.md`、`src/prove_smt.rs`、`src/check.rs`、`src/polymorph/specializer.rs` |
| 契約のテストと prove の未対応・表示 | GC97 | `src/llvm/emitter_expr.rs`、`src/contracts.rs`、`src/llvm_simplify.rs`、`src/check/checker_expr.rs` |
| WebAssembly のアロケーターと引数の上限 | GC23 | `src/runtime/heap-wasm.ll`、`src/runtime/heap-wasm64.ll`、`docs/architecture/05-llvm-wasm-and-abi.md` |
| コンパイル時評価 | GC24 | `docs/architecture/03-frontend-and-types.md`、`src/const_type_expr.rs` |
| 純粋性・停止性・`@no_trap` の検査 | GC78 | `docs/stability.md`、`src/pure_rules.rs`、`docs/architecture/04-ownership-and-lowering.md` |
| 正規表現 | GD17 | `std/Regex.tz` |
| 常駐の検査（serve・watch） | GD18・GD19 | `src/check_incremental.rs`、`src/polymorph/specializer.rs`、`src/ownership.rs`、`docs/architecture/02-build-cache-and-platform.md`、`src/ownership/call_facts.rs` |
| スタックの使用量 | GB07・GB08・GB09 | `src/llvm_tzroutine_stack.rs`、`docs/architecture/05-llvm-wasm-and-abi.md`、`src/runtime/tzroutine.c` |
| 構文: 計算式・補間・return | GD38・GD39 | `src/check.rs`、`docs/stability.md`、`docs/architecture/03-frontend-and-types.md`、`src/computation.rs`、`docs/language/04-computation-and-concurrency.md` |
| 構文: 改行と字下げの規則 | GD49 | `docs/stability.md`、`src/parse_control.rs`、`docs/language/01-overview-and-declarations.md`、`src/parser.rs` |
| LLVM の関数属性と、CPU の版を選ぶ関数 | GB39 | `src/llvm_simd.rs`、`src/llvm_cpu.rs` |
| ヒープのセルの再利用 | GC64 | `src/llvm_recursive.rs`、`docs/architecture/04-ownership-and-lowering.md` |
| 借用検査: 値で受け取った関数値・見えない関数値・貸し手の引数 | GD20・GD21・GD23・GD24・GD22 | `docs/architecture/04-ownership-and-lowering.md`、`src/ownership/checker_body.rs`、`src/ownership.rs`、`src/ownership/call_facts.rs`、`docs/language/03-types-and-memory.md` |
| 標準入出力・ファイル・子プロセス（その 1）: プロセスの異常終了とデータの混入 | GC98・GC99・GD01・GD02 | `docs/architecture/02-build-cache-and-platform.md`、`src/runtime/os.c`、`src/runtime/io.c`、`docs/language/02-io-trap-debug-test.md`、`src/runtime/std-reserve.c` |
| 反復子と std のハンドル | GC79 | `docs/architecture/03-frontend-and-types.md`、`std/Seq.tz`、`docs/language/05-control-and-expressions.md`、`src/polymorph/specializer.rs`、`src/polymorph.rs` |
| 境界の捕捉（--trap-mode return） | GC80・GC81 | `src/llvm.rs`、`src/llvm/tests.rs`、`src/runtime/trap.c`、`docs/language/02-io-trap-debug-test.md`、`src/llvm_imports.rs` |
| 早い脱出（return・break・continue・例外）と一時値の解放 | GB10 | `docs/architecture/03-frontend-and-types.md`、`src/llvm_display.rs` |
| 利用者が書くビルダーと計算式 | GD25 | `docs/stability.md`、`docs/architecture/03-frontend-and-types.md`、`src/computation.rs`、`src/stdlib.rs`、`docs/language/04-computation-and-concurrency.md` |
| 公開 ABI と生成バインディング | GD56・GD57 | `src/abi.rs`、`docs/language/01-overview-and-declarations.md`、`src/llvm_abi.rs`、`docs/language/06-numerics-recursion-abi.md`、`src/driver.rs` |
| Fft と Polynomial | GD50 | `docs/architecture/03-frontend-and-types.md`、`std/Linalg.tz`、`docs/language/05-control-and-expressions.md` |
| Linalg: 連立方程式・行列式・特異値分解 | GB40・GB41・GB42・GB43 | `std/Linalg.tz`、`docs/language/05-control-and-expressions.md` |
| Linalg: 固有値・縮約の順・境界値 | GD40・GD41 | `std/Linalg.tz` |
| Objective-C のブロックと COM | GD26・GD27・GD28・GD29 | `src/llvm.rs`、`src/llvm/emitter_expr.rs`、`docs/architecture/05-llvm-wasm-and-abi.md`、`src/llvm_objc.rs`、`docs/architecture/03-frontend-and-types.md` |
| ソケット | GB44 | `src/runtime/net.c` |
| テストの選別と知識グラフ・権限の監査 | GC82 | `src/kg/manifest.rs`、`src/kg/store.rs`、`src/kg_capture.rs`、`src/syntax_codec.rs`、`src/kg/impact.rs` |
| REPL の宣言の差し替えと入力の区切り・トラップの位置 | GC83 | `src/check.rs`、`docs/architecture/02-build-cache-and-platform.md`、`src/repl.rs` |
| 添字代入: IndexMut を通した代入が排他参照の変数をムーブする | GD72 | `src/check/checker_expr.rs` |

## 受け入れ条件

- [ ] 子チケット 77 件が完了し、それぞれの受け入れ条件を満たして `_completed/` にある（外す場合は、理由と状態を書く）。
- [ ] 子チケットの再現プログラムが、すべて回帰テストとして `tests/` に入っている。
- [ ] T2 の検証、`node scripts/check-pr-ready.mjs`、`ci.yml` がすべて通る。
- [ ] 公開の文書（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`・`tsuzuri-docs`）が、直した動作と同じ内容になっている。

## 決定事項

- **D1**（既定案）: 欠陥を、原因の場所ではなく優先度で 4 つの Wave に分ける。メモリの安全性を壊す欠陥の修正を、軽い欠陥の修正より先に着地させるためである。同じファイルを変えるチケットが別の Wave に入るときは、先の Wave のチケットを先にマージする。子チケットの「依存」と「進め方」に書いた順番は、Wave の順とレーンの順より優先する。PW12 の 2 件は、PW13 のチケットを先に直す（GC56 は GC61 の後、GC77 は GC79 の後）。
- **D2**（既定案）: 子チケットを、前の Wave の親に依存させない。「依存」に書いた子チケットどうしの順番のほかは、欠陥が互いに独立していて、1 件ずつでも直せるためである。
- **D3**（既定案）: 修正と同じコミットに、再現プログラムの回帰テストを入れる。
