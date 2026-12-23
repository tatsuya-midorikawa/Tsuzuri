# PW15: Wave 15: Lean 4 と F* のモデルで見つけた、軽い不具合と文書の食い違いを直す（P3 の 87 件の一括実装）

| 項目 | 内容 |
| --- | --- |
| ID | PW15 |
| 分類 | Wave（実装単位の親チケット。不具合の修正） |
| 優先度 | P3（診断の文、まれな入力の軽い誤り、文書と実装の食い違い） |
| 規模 | XL（子チケット 87 件：S 76 件・M 11 件） |
| 依存 | [GA96](../_features/GA96-exponential-simplify-time-nested-over-application.md), [GD47](../_features/GD47-callback-results-through-patterns-rejected.md), [GB25](../_features/GB25-parallel-map-over-closures-rejected-by-unrelated-functions.md), [GB26](../_features/GB26-routine-scope-rejects-shared-value-holding-references.md), [GB27](../_features/GB27-tail-jump-forwarded-parameter-drop-order.md), [GC06](../_features/GC06-default-o0-backend-documents.md), [GC07](../_features/GC07-language-reference-contradictions.md), [GC45](../_features/GC45-fast-wasm-select-large-phi.md), [GC47](../_features/GC47-missing-unreachable-warning-anonymous-union-bigint.md), [GB66](../_features/GB66-pure-function-type-nested-lambda-rejected.md), [GD77](../_features/GD77-fixed-rational-parse-exponent-remainder.md), [GC48](../_features/GC48-timer-stop-discards-values-sent-by-the-program.md), [GD09](../_features/GD09-prove-counterexample-values-and-precondition-traps.md), [GD10](../_features/GD10-prove-inlining-work-limit.md), [GB67](../_features/GB67-tensor-set-functions-merge-elements-with-nan.md), [PR79](PR79-vec-bulk-growth-takes-needed-capacity.md), [PR80](PR80-assign-back-lends-slot-and-smallvec-complexity.md), [GC49](../_features/GC49-iter-lines-keep-final-carriage-return.md), [GC50](../_features/GC50-const-rejects-char-ascii-and-fixed-float-casts.md), [PB53](PB53-const-eval-quadratic-element-assignment.md), [GC08](../_features/GC08-decoders-report-later-error-before-duplicate-key.md), [GC09](../_features/GC09-streaming-json-decode-misreads-user-error-offset.md), [GC10](../_features/GC10-json-put-raw-ignores-depth-limit.md), [PR89](PR89-regex-captures-cost-behind-match.md), [PR90](PR90-regex-find-all-quadratic-docs.md), [GD33](../_features/GD33-build-cache-keeps-stale-link-library.md), [GC51](../_features/GC51-fmt-prefix-operator-in-parentheses.md), [PR81](PR81-fmt-quadratic-in-line-length.md), [GB28](../_features/GB28-main-stack-overflow-without-report.md), [GD54](../_features/GD54-let-if-else-owner.md), [PR94](PR94-exponential-parenthesized-type-arguments.md), [GC11](../_features/GC11-wasi-env-var-nul-and-pre-1970-mtime.md), [GC71](../_features/GC71-random-uniform-high-and-extreme-parameters.md), [GC72](../_features/GC72-format-parse-fill-characters-in-specification.md), [GC91](../_features/GC91-trap-kind-table-lists-18-of-20.md), [GD34](../_features/GD34-punned-literal-of-record-named-like-builder.md), [GD35](../_features/GD35-semicolon-discard-rejected-in-do-body.md), [GC12](../_features/GC12-gpu-reduce-operand-order-undocumented.md), [GD55](../_features/GD55-fft-huge-plan-length-and-real-transform-overflow.md), [PR93](PR93-einsum-path-cheapest-tree.md), [GB68](../_features/GB68-tensor-correlate-same-shorter-left-window.md), [GB69](../_features/GB69-tensor-stack-cov-arange-edge-arguments.md), [GD36](../_features/GD36-com-object-iid-out-pointer-and-uncounted-buffer.md), [GB70](../_features/GB70-netpoller-retry-after-descriptor-exhaustion.md), [GB71](../_features/GB71-net-reuse-port-macos-documentation.md), [GB72](../_features/GB72-net-wasm-keepalive-and-unix-socket-results.md), [GC92](../_features/GC92-find-skips-dyn-hkt-and-computed-lengths.md), [GC93](../_features/GC93-audit-unclassified-gpu-and-main-thread-builtins.md), [GC94](../_features/GC94-kg-queries-stop-at-std-without-note.md), [PR91](PR91-fusion-analysis-cost-and-cap.md), [PR92](PR92-quadratic-in-statements.md), [GB73](../_features/GB73-explain-pages-describe-removed-editions.md), [GB74](../_features/GB74-reference-names-missing-from-std.md), [GB75](../_features/GB75-lone-surrogate-trap-kind.md), [GB76](../_features/GB76-interpolated-ref-and-nullary-call-documents.md), [GB77](../_features/GB77-diagram-missing-transitions-effect-colors-packed-layout.md), [GC73](../_features/GC73-winmd-unchecked-limits-break-generated-module.md), [GD37](../_features/GD37-bindgen-std-type-name-shadow.md), [GC74](../_features/GC74-winmd-architecture-variants-take-the-name.md), [GC75](../_features/GC75-winmd-decodes-unused-attributes.md), [GC76](../_features/GC76-winmd-name-collisions-renamed-silently.md), [GC52](../_features/GC52-mcp-server-writes-package-store.md), [GC53](../_features/GC53-mcp-text-limits-differ-from-schema.md), [GC54](../_features/GC54-mcp-follows-link-swapped-after-check.md), [GB78](../_features/GB78-lsp-rename-across-path-dependents.md), [GB79](../_features/GB79-lsp-definition-of-generated-locals.md), [GB80](../_features/GB80-lsp-rename-edits-tzlib-cache.md), [GB29](../_features/GB29-test-runner-cache-key-misses-link-attribute-names.md), [GB30](../_features/GB30-property-counterexample-lost-while-shrinking.md), [GC95](../_features/GC95-repl-output-lost-on-trap.md), [GC96](../_features/GC96-repl-display-name-captured.md), [GC13](../_features/GC13-app-bundle-resource-checks-late-and-link-chain-escape.md), [GC14](../_features/GC14-plist-deep-data-lines-differ-from-plutil.md), [GC15](../_features/GC15-os-interrupted-reaches-the-caller.md), [GC16](../_features/GC16-windows-dir-ls-of-a-drive-lists-its-root.md), [GC17](../_features/GC17-freestanding-object-refers-to-memset-pattern16-and-bzero.md), [GB81](../_features/GB81-vec-append-order-contradicts-argument-rule.md), [GB82](../_features/GB82-checksum-runtime-functions-declared-readonly.md), [GB83](../_features/GB83-guide-denies-early-return-and-let-patterns.md), [GD11](../_features/GD11-exclusive-reference-in-tuple-parameter.md), [GD12](../_features/GD12-rename-union-named-like-module.md), [GD13](../_features/GD13-jump-drops-waiting-argument-first.md), [GD14](../_features/GD14-fused-output-allocated-before-producer-traps.md), [GD15](../_features/GD15-accept-flood-test-counts-refused-connections.md), [GD16](../_features/GD16-help-test-options-and-stale-limits-in-documents.md), [GD78](../_features/GD78-derived-union-instance-moves-borrow-carrying-payload.md), [GD79](../_features/GD79-type-level-comparison-operand-sort.md) |
| 後続 | – |
| 関連 | [PW12](PW12-wave12-memory-safety-and-wrong-results-found-by-lean-and-fstar-models.md)・[PW13](PW13-wave13-rare-unsafe-forms-deadlocks-false-proofs-and-compiler-crashes-found-by-models.md)・[PW14](PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 子チケット | GA96・GD47・GB25・GB26・GB27・GC06・GC07・GC45・GC47・GB66・GD77・GC48・GD09・GD10・GB67・PR79・PR80・GC49・GC50・PB53・GC08・GC09・GC10・PR89・PR90・GD33・GC51・PR81・GB28・GD54・PR94・GC11・GC71・GC72・GC91・GD34・GD35・GC12・GD55・PR93・GB68・GB69・GD36・GB70・GB71・GB72・GC92・GC93・GC94・PR91・PR92・GB73・GB74・GB75・GB76・GB77・GC73・GD37・GC74・GC75・GC76・GC52・GC53・GC54・GB78・GB79・GB80・GB29・GB30・GC95・GC96・GC13・GC14・GC15・GC16・GC17・GB81・GB82・GB83・GD11・GD12・GD13・GD14・GD15・GD16・GD78・GD79 |
| 状態 | todo |
| 起票 | 2026-12-23（利用者の指示で、コンパイラ・実行時・std の 71 領域を Lean 4 と F* でモデル化し、反例を網羅的に探した。見つけた欠陥は、別の担当が最初から再現して確かめ、チケットにしてから、さらに別の担当が独立にレビューした。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。調べた範囲と、調べていない範囲は [PW12-appendix-coverage.md](PW12-appendix-coverage.md) に書いた） |
| 承認 | 次の子チケットだけ承認が要る: GB26（D1（参照を持つ値を受理するか、拒否を仕様に書くか））、GC07（D1（匿名共用体の正準順序を今の実装のまま文書に書くか）、D2（`tsuzuri test` で簡約が動かないことを文書の側で直すか））、GD77（D1（固定小数点の最小値の `%` を、0 にするか、トラップのまま仕様に書くか））、GC48（D1（プログラムが送った値を残すか、捨てることを文書に書くか、受信専用の型にするか））、GB67（D1 7 関数の型の制約に `Hash<'a>` を足し、NaN を含む要素を `Array.distinct` と同じ規則で区別する）、PR79（D1（仕様の「Vec」の節に、`reserve` の例外を書き足す））、PR80（D1（標準ライブラリの計算量の記載を変える））、PR89（D1（`captures` の計算量の文に、グループの数の係数を足す））、GD54（D1 `let` の値を始める `if` に `else` がないとき、次の行の `else`・`elif` を `if` のものにするか、`E0002` にするか（既定案は `if` のもの））、GC11（D1（WASI で 1970 年より前の時刻を正しく返す代わりに、2262 年より後の時刻を区別できないことを仕様に書く））、GC71（D1（A を文書で直すか、`high` を返さないようにするか））、GC12（D1（交換律を前提条件として文書に書くか、順序を保つ縮約に変えるか））、PR93（D1（オペランド 3〜6 個で掛け算が最も少ない順を探し、上限を仕様に書くか、実装を変えずに仕様の「最適」を「貪欲」に直すか））、GD36（D1（今は受理している `@count(k, none)` のメソッドの実装を拒否する））、GB72（D1（close_unix_listener がソケットファイルを消すことを、wasm32 の違いとして文書に書くか、消さないようにするか））、GC93（D1 `Gpu.map2`・`Gpu.reduce`・`Gpu.matmul`（と `_relaxed`）に `gpu`、`MainThread.after` に `time` を必ず求める（今は受理される依存パッケージが `E1036` になる））、GC76（D1（今は `_2` の名前で生成される宣言を、`W2002` で省く））、GC53（D1（`tz_brief` のスキーマの既定値を、実装に合わせて直す））、GC54（D1（途中のディレクトリの置き換えを防がないことを、文書に書く））、GB30（D1（仕様が決めている出力に 1 行を足す））、GC17（D1（Apple のターゲットで `bzero` を仕様の一覧に足す））、GB81（D1（引数の順序の規則に `Vec.append` の例外を書くか、関数の順序を変えるか））、GD11（D1（承認済みの A13 の D6 にある「タプルのパラメーターは既存どおり共有」を変える））、GD13（D1（解放の順についての仕様の文を直す））、GD14（D1（トラップの順序を守るか、確保の失敗を文書の約束から外すか））、GD79（D1（型の中の `bool` の `<`・`<=`・`>`・`>=` を拒否する））。ほかは不要 |
| 改善する劣位 | 文書の例や診断の文をそのまま信じると、利用者が誤った修正をする |
| 手本にする既存実装 | [PW08](_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md)・[PW11](_completed/PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md)（調査で見つけた不具合のチケットを束ねた Wave） |
| 主な影響ファイル | `src/ownership/checker_body.rs`（5 件）、`src/driver.rs`（5 件）、`src/check.rs`（5 件）、`src/bindgen_winmd.rs`（5 件）、`src/llvm/emitter_expr.rs`（4 件）、`src/parser.rs`（4 件）、`src/polymorph.rs`（3 件）、`std/Tensor.tz`（3 件）、`std/tensor/`（3 件）、`std/Json.tz`（3 件）、`src/test_runner.rs`（3 件）、`src/llvm_traps.rs`（3 件）。すべての一覧は子チケットの欄にある |
| 計測対象 | なし（性能の子チケットがあるときは、その「現状」の計測を前後で比べる） |

## 実装者向け早見

- このチケットは **Wave 15 の親チケット**です。子チケットは 87 件で、優先度は P3 です。
- 同じ調査で見つけた欠陥を、優先度で 4 つの Wave に分けました。P0 が [PW12](PW12-wave12-memory-safety-and-wrong-results-found-by-lean-and-fstar-models.md)、P1 が [PW13](PW13-wave13-rare-unsafe-forms-deadlocks-false-proofs-and-compiler-crashes-found-by-models.md)、P2 が [PW14](PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md)、P3 が [PW15](PW15-wave15-minor-defects-and-documentation-found-by-models.md) です（D1）。
- 「依存」のない子チケットは、互いに独立して着手できます。同じファイルを変えるものだけ、レーンの中で順にマージします（D2）。
- 行番号は、すべて HEAD `53d32133` のものです。着手時に位置が変わっているときは、関数名で探します。
- 調べた範囲と方法は [PW12-appendix-coverage.md](PW12-appendix-coverage.md) にあります。子チケットの付録（`<ID>-appendix-model.md`）は、反例の核だけを取り出したモデルで、`lean <ファイル>` で確かめられます。

## 目的

1. 文書の文と実装の動作を一致させる。
2. 診断が、利用者のコードの正しい位置と名前を指すようにする。

## 着手条件と停止条件

### 着手条件

- `main` の最新の `ci.yml` が成功していること。
- 着手するチケットの再現プログラムが、その時点のコンパイラでも同じ結果になること。直っていたときは、直したコミットを子チケットに書いて閉じること。

### 停止条件

- **S1**: 子チケットの修正で、今受理されて正しく動いているプログラムが拒否されるか、結果が変わる場合。そのチケットをトレインから外し、`blocked` にする。
- **S2**: トレインの CI で、1 つの子チケットだけが失敗する場合。`git rebase --onto` でそのコミットを外し、ほかを先に着地させる（G70）。

## 現状と計測

次の表の不具合は、メモリの安全性にも、通常の入力の計算結果にも影響しません。文書だけを直すチケットと、診断や端の値の扱いを直すチケットがあります。

| ID | 種別 | 内容 | 規模 |
| --- | --- | --- | --- |
| [GA96](../_features/GA96-exponential-simplify-time-nested-over-application.md) | コンパイル時間。簡約器が、書き換え済みの引数を捨てて、もう一度書き換える | 関数を返す関数の呼び出しを引数の中に重ねると、既定の設定のビルド時間が 1 段ごとに 2 倍になる | S |
| [GD47](../_features/GD47-callback-results-through-patterns-rejected.md) | 借用検査の誤った拒否。「結果が借用を持たない」と証明する関数に、`match` の規則がない | `Mutex.with_lock`・`OnceValue.get`・`Parallel.map` などのコールバックがパターンを使うと、値のコピーだけを捕捉した関数を返しても `E1013` になる | S |
| [GB25](../_features/GB25-parallel-map-over-closures-rejected-by-unrelated-functions.md) | 正しいプログラムの拒否。`Parallel` がコールバックに渡す要素の、借用の事実の誤り | 関数値の配列を `Parallel.map_ref` で呼ぶ関数が、同じモジュールに無関係な関数を足すと `E1013` になる | S |
| [GB26](../_features/GB26-routine-scope-rejects-shared-value-holding-references.md) | 正しいプログラムの拒否。共有する値の検査の条件の誤り | `Routine.scope` に参照を持つレコード・タプル・`Tensor.View` を共有させると、関数値がなくても `E1013` で拒否される | S |
| [GB27](../_features/GB27-tail-jump-forwarded-parameter-drop-order.md) | `Drop` の実行順の誤り | 末尾呼び出しにそのまま渡す 64 バイト超の仮引数が、後の引数の `return` で抜けると、最初ではなく最後に解放される | S |
| [GC06](../_features/GC06-default-o0-backend-documents.md) | 文書。PB42 の変更が反映されていない | 言語仕様と README が、`-O0` のビルドの既定のコード生成器を `llvm` と書き、Windows AArch64 では高速バックエンドを使えないと書いている | S |
| [GC07](../_features/GC07-language-reference-contradictions.md) | 文書と診断メッセージ。後のチケットの変更が、文書の一部にしか反映されていない | 言語仕様・アーキテクチャ文書・`tsuzuri-docs`・`E1015` のメッセージに、今のコンパイラと違う説明が残っている | M |
| [GC45](../_features/GC45-fast-wasm-select-large-phi.md) | 高速バックエンドの wasm32。phi の同時代入の誤り | 高速バックエンドの wasm32 が、大きい aggregate の phi に `select` の結果を渡す LLVM IR を、誤った値を返すコードに翻訳する | S |
| [GC47](../_features/GC47-missing-unreachable-warning-anonymous-union-bigint.md) | 到達不能の警告の抜け。網羅性検査が、リテラルどうしと、型テストとリテラルを比べていない | 匿名共用体と `BigInt` の `match` で、前のアームに覆い隠されたリテラルのアームに、到達不能の警告 `W1003` が出ない | S |
| [GB66](../_features/GB66-pure-function-type-nested-lambda-rejected.md) | 正しいプログラムの拒否。続けて書いたラムダの引数をまとめる処理の誤り | `pure` の関数型が期待される場所に `\a -> \b -> 式` を書くと `E1003`、`pure` な関数を返す普通の `def` を `\k -> \a -> 式` と書くと `E1006` で拒否される | S |
| [GD77](../_features/GD77-fixed-rational-parse-exponent-remainder.md) | 仕様との食い違い。原因の違う 3 件 | 固定小数点と有理数の `Parse.parse` が `1_234.5` を読まず、有理数の指数表記が `5.0e-02` になり、固定小数点の最小値の `%` がトラップし、どれも仕様の記述と違う | S |
| [GC48](../_features/GC48-timer-stop-discards-values-sent-by-the-program.md) | 値の消失。捨てる値の区別の不足 | `Timer.stop` と `Timer.reset` が、プログラムがタイマーのチャンネルに送った値も捨てる | S |
| [GD09](../_features/GD09-prove-counterexample-values-and-precondition-traps.md) | A は診断の文、B は証明の前提の扱い、C は文書の漏れ | `tsuzuri prove` の反例に値の代わりに `(_ bv42 32)` や `p0` が出て、`@requires` の中のトラップが本体の反例として報告され、満たせない `@requires` でも `proved` になることを文書が説明していない | S |
| [GD10](../_features/GD10-prove-inlining-work-limit.md) | 性能。翻訳の量の上限の数え漏れ | 演算のない関数を何段も呼ぶと、`tsuzuri prove` の翻訳が大きさの上限（`E1017`）で止まらず、14 行のプログラムに CPU 時間で 10 秒近くかかる | S |
| [GB67](../_features/GB67-tensor-set-functions-merge-elements-with-nan.md) | 誤った結果。等値の判定 | `Tensor.unique` などの集合の関数が、NaN を含むタプルやレコードをすべて同じ要素とみなして消す | S |
| [PR79](PR79-vec-bulk-growth-takes-needed-capacity.md) | メモリの使用量。標準ライブラリが、仕様と違う容量の規則を使う | `Vec.push_n`・`Vec.resize`・`Vec.extend_within`・`HashMap.reserve_mut` が、必要な個数の 2 倍近い容量を確保し、WebAssembly では収まるはずの大きさでトラップする | S |
| [PR80](PR80-assign-back-lends-slot-and-smallvec-complexity.md) | その場で更新できる呼び出しの前後に、値全体の複製が残る。計算量の記載の誤り | `v = SmallVec.set i x v` のように結果を同じ変数へ代入すると、`O(1)` と書かれた操作が 1 回ごとにインライン容量 N 個分のメモリを 2 回以上複製する | M |
| [GC49](../_features/GC49-iter-lines-keep-final-carriage-return.md) | 標準ライブラリの誤った値 | `Iter.lines_bytes`・`lines_utf8`・`lines_ranges` が、改行のない最後の行の末尾にある `\r` を捨てる | S |
| [GC50](../_features/GC50-const-rejects-char-ascii-and-fixed-float-casts.md) | 正しいプログラムの拒否。コンパイル時評価の未対応 | 仕様が定数の計算に使えると書いている `Char` の ASCII 関数と、固定小数点・有理数と 2 進浮動小数点の間の `as` が、`const` で拒否される | M |
| [PB53](PB53-const-eval-quadratic-element-assignment.md) | コンパイル時間。定数の評価器が、要素の代入のたびに表全体を走査する | `const def` の中の表で、要素を浅い値に置き換える代入（`table[i] = None` など）を繰り返すと、`tsuzuri check` の時間が要素数の 2 乗で増える | S |
| [GC08](../_features/GC08-decoders-report-later-error-before-duplicate-key.md) | 標準ライブラリ。エラーの種類と位置の誤り | 重複キーの後ろに別の誤りがある入力で、`Json.decode_utf8` と `Cbor.decode` が重複キーではなく後ろの誤りを返す | S |
| [GC09](../_features/GC09-streaming-json-decode-misreads-user-error-offset.md) | 標準ライブラリ。エラーの種類と位置の誤り | 手書きの `decode` が位置のあるエラーを返すと、`Json.decode_utf8` が外側のテキストの誤りとして扱い、本当の誤りを報告しない | S |
| [GC10](../_features/GC10-json-put-raw-ignores-depth-limit.md) | 標準ライブラリ。上限の検査がない | `Json.put_raw` が入れ子の上限 128 段を検査せず、`Json.parse` が読めない JSON を書いて `Ok` を返す | S |
| [PR89](PR89-regex-captures-cost-behind-match.md) | 実行時間。仕様に書いた処理の範囲と計算量に実装が合わない | `Regex.captures` と、`${1}` などを含む `replace_all` が、一致より後ろの文字列まで Pike VM で読み、1 文字あたりの時間がグループの数とともに増える | S |
| [PR90](PR90-regex-find-all-quadratic-docs.md) | 文書の誤り（計算量の記載。D27 で消えた文） | `Regex.find_all`・`replace_all`・`split` は文字列の長さの 2 乗の時間がかかることがあるのに、文書は線形時間を約束し、2 乗になると書いた文は D27 で消えている | S |
| [GD33](../_features/GD33-build-cache-keeps-stale-link-library.md) | ビルドキャッシュ。キーの不足 | `@link` で名前を指定したライブラリのファイルを新しい内容に置き換えても、`tsuzuri build`・`run`・`test` が、古いライブラリをリンクした実行ファイルをキャッシュから使う | M |
| [GC51](../_features/GC51-fmt-prefix-operator-in-parentheses.md) | 整形の規則の不統一 | `tsuzuri fmt` が、丸括弧の先頭の前置演算子の後ろに空白を入れる（`f (-1)` が `f (- 1)`、`(!ok)` が `(! ok)` になる） | S |
| [PR81](PR81-fmt-quadratic-in-line-length.md) | フォーマッタの計算量 | `tsuzuri fmt` の時間が、1 行の長さの 2 乗に比例する（数値 16,000 個を 1 行に書いた 62 KB のファイルで約 2 秒） | S |
| [GB28](../_features/GB28-main-stack-overflow-without-report.md) | 診断。スタックオーバーフローの報告の漏れと、原因を取り違える `E2005` の文面 | 大きいローカル配列でメインスレッドのスタックが溢れると、`trap: stack overflow` を出さずに SIGSEGV で終わる | S |
| [GD54](../_features/GD54-let-if-else-owner.md) | 構文解析。`else` の持ち主の判定と、仕様の抜け | `let x = if … then …` の `else` を、次の行の `if` より左に書くと、`let … else` の `else` として読まれ、`E1003` になるか、`else` の本体が実行されない | S |
| [PR94](PR94-exponential-parenthesized-type-arguments.md) | 構文解析の計算量 | 丸括弧で始まる型引数 `Maybe<(i64 * …)>` を入れ子にすると、構文解析の時間が 1 段ごとに 2 倍になり、30 段の 500 バイトほどのソースが終わらない | S |
| [GC11](../_features/GC11-wasi-env-var-nul-and-pre-1970-mtime.md) | WASI のランタイム。native と同じ規則の一部が実装されていない | `--wasm-host wasi` では、NUL を含む名前の `Env.var` が `InvalidInput` ではなく `None` を返し、1970 年より前のファイルの `modified_ns` が 2262 年の値になる | S |
| [GC71](../_features/GC71-random-uniform-high-and-extreme-parameters.md) | A: 仕様の文の誤り。B: 値の誤り。計算の途中のアンダーフローとオーバーフロー | `Random.pcg64_uniform` が狭い区間で上端 `high` を返し、`Random.pcg64_f_dist` と `Random.pcg64_beta` が極端に小さいか大きい正の引数で NaN か 0 を返す | M |
| [GC72](../_features/GC72-format-parse-fill-characters-in-specification.md) | 仕様書の誤記 | 仕様は `Format.parse` が制御文字の埋め文字を拒否すると書いているが、実際に拒否されるのは改行（CR・LF）だけで、タブや ESC は受理される | S |
| [GC91](../_features/GC91-trap-kind-table-lists-18-of-20.md) | 文書の誤り（トラップの番号の表と式） | `TrapKind` の番号の表が 18 種類のままで、書いてある式で `site` から種類を求めると、20 種類を使う実際の番号と合わない | S |
| [GD34](../_features/GD34-punned-literal-of-record-named-like-builder.md) | 仕様が受理を約束するプログラムの拒否と、原因の分からない診断 | ビルダーと同じ名前でフィールドが 1 つのレコードは、省略記法のリテラル `Result { value }` がコンピュテーション式と解釈されて `E1003` になる | S |
| [GD35](../_features/GD35-semicolon-discard-rejected-in-do-body.md) | 仕様が受理を約束するプログラムの拒否 | 本体に `do!` か `do` の文が 1 つでもあると、値を捨てる文 `x + 10;` が `E1003` で拒否される | S |
| [GC12](../_features/GC12-gpu-reduce-operand-order-undocumented.md) | 仕様の抜け。`Gpu.reduce` の前提条件 | `Gpu.reduce` は 3 要素以上でオペランドの順序を入れ替えるのに、`combine` に交換律が要ることがどの文書にもなく、`Parallel.reduce` と違う値が黙って返る | S |
| [GD55](../_features/GD55-fft-huge-plan-length-and-real-transform-overflow.md) | A: 整数のラップアラウンドによる無限ループ。B: 数値の誤り。途中の値のオーバーフロー | `Fft.plan` が `2^61` を超える長さで終わらなくなり、偶数長の `Fft.r2c`・`Fft.c2r` が、`Fft.fwd`・`Fft.inv` なら有限の値になる `1e308` 程度の入力で `inf` と NaN を返す | S |
| [PR93](PR93-einsum-path-cheapest-tree.md) | 縮約の順の選び方）と、文書の誤り（仕様は「最適」、`tsuzuri-docs` は「貪欲」と書いている | `Linalg.einsum "ni,nj,j->i"` が、行列どうしを先に掛ける順を選び、行列とベクトルを先に掛ける順の 30 倍の掛け算をする | M |
| [GB68](../_features/GB68-tensor-correlate-same-shorter-left-window.md) | 誤った結果。切り出す位置の誤り | `Tensor.correlate` の `Same` で、第 1 引数が短くて長さが偶数のとき、結果が 1 つずれた範囲になる | S |
| [GB69](../_features/GB69-tensor-stack-cov-arange-edge-arguments.md) | 余分なトラップ、足りないトラップ、誤った結果。引数の検査の漏れ | `Tensor` の `stack`・`cov`・`arange_f64` が、極端な引数で、エラーの代わりのトラップ、形とデータの合わないテンソル、空の結果になる | S |
| [GD36](../_features/GD36-com-object-iid-out-pointer-and-uncounted-buffer.md) | COM オブジェクトの実装。検査の不足と、thunk の早期の戻り | `Com.object` が、IID の重なり、失敗したときの出力ポインター、長さのないバッファの 3 つで、COM の約束と違う動きを診断なしにする | S |
| [GB70](../_features/GB70-netpoller-retry-after-descriptor-exhaustion.md) | ランタイム。一時的な失敗を、プロセスが終わるまで覚えている | `tzroutine` が初めてソケットを待つときに記述子が足りないと、記述子が空いた後も、ソケットを待つ `tzroutine` が 1 つにつき OS スレッドを 1 本ずつ使い続ける | S |
| [GB71](../_features/GB71-net-reuse-port-macos-documentation.md) | 文書の誤り。実装は変えない | `Net.ListenOptions` の `reuse_port` は macOS でも接続を負荷分散すると文書にあるが、実際は、最後に `bind` した listener がすべての接続を受け取る | S |
| [GB72](../_features/GB72-net-wasm-keepalive-and-unix-socket-results.md) | 文書と違う結果。Node.js のグルーの 3 件 | wasm32（Node.js）で、`Net.set_keepalive` が 1 秒未満の時間を設定せずに `Ok` を返し、`Net.bind_unix` と `Net.close_unix_listener` の結果も文書と違う | S |
| [GC92](../_features/GC92-find-skips-dyn-hkt-and-computed-lengths.md) | 検索の結果の漏れと誤り | `tsuzuri find` が、`dyn` の型・型構築子の変数（`'f<'a>`）・計算した配列の長さを持つ宣言を注記なしに検索から外し、定数の長さの配列をどの長さとも `exact` で一致させ、`SmallVec<'a, N>` の関数を `SmallVec<i64, 8>` で見つけない | S |
| [GC93](../_features/GC93-audit-unclassified-gpu-and-main-thread-builtins.md) | 権限の監査の漏れ。分類の表の更新漏れ | `Gpu.map2`・`Gpu.reduce`・`Gpu.matmul` と `MainThread.after` に権限の分類がなく、`tsuzuri audit` が `used: none` と報告する。ジェネリック関数が解析されなかったことも表示されない | S |
| [GC94](../_features/GC94-kg-queries-stop-at-std-without-note.md) | ツールの出力と文書の説明の不足 | `tsuzuri kg path`・`callees`・`callers` は、標準ライブラリの関数の中の呼び出しをたどらず、それを知らせずに「no path within depth 8」や少ない件数を答える | S |
| [PR91](PR91-fusion-analysis-cost-and-cap.md) | コンパイル時間と、配列の融合の上限 | 1 つの関数の中の配列のパイプラインの融合に、数のほぼ 3 乗の時間がかかり、97 個目からは融合されずに中間の配列が残る | M |
| [PR92](PR92-quadratic-in-statements.md) | コンパイル時間。文ごとに、残りの文の数に比例する処理をする | 1 つの関数の文の数が 2 倍になると、`tsuzuri check` とコード生成の時間がほぼ 4 倍になる | S |
| [GB73](../_features/GB73-explain-pages-describe-removed-editions.md) | 文書。コンパイラに埋め込んだ診断の説明が、今の言語と違う | `tsuzuri explain` のページが、廃止した edition への移行や `--edition`・`--warn canonical` を勧め、そのとおりにするとコンパイラが拒否する | S |
| [GB74](../_features/GB74-reference-names-missing-from-std.md) | 文書。`tsuzuri-docs` の本文にある関数名の誤り | 利用者向けリファレンスが、存在しない 7 つの標準ライブラリの名前（`Seq.init`・`Gen.map2`・`Once.do_` など）を使うように書いている | S |
| [GB75](../_features/GB75-lone-surrogate-trap-kind.md) | 診断。トラップの種別の誤り | 孤立サロゲートを含む文字列を `Debug.print` や `Utf8String.of_str` に渡すと、トラップの理由が `invalid Unicode encoding` ではなく `numeric runtime trap` になる | S |
| [GB76](../_features/GB76-interpolated-ref-and-nullary-call-documents.md) | 文書。補間の借用の規則と、引数のない関数の型と呼び方の誤り | 文書が、受理される補間 `$"{ref (f x)}"` を `E1013` と書き、`E1006` になる `Fft.options ()` を正しい呼び方として書いている | S |
| [GB77](../_features/GB77-diagram-missing-transitions-effect-colors-packed-layout.md) | ツールの誤った出力。図と表の内容の漏れと誤り | `tsuzuri kg diagram` の `transitions` が関数のする遷移を省き、`calls` が確保・コピー・トラップの色を付けず、`layout` が `@packed` の位置を誤る | M |
| [GC73](../_features/GC73-winmd-unchecked-limits-break-generated-module.md) | 生成器。省く条件の抜け | `tsuzuri bindgen --winmd` が型検査の上限や範囲を超える宣言を警告なしに書き出し、その 1 つのために生成したモジュール全体が `check` で拒否される | M |
| [GD37](../_features/GD37-bindgen-std-type-name-shadow.md) | 生成器。予約する型名の抜け | C の構造体の名前が `Maybe`（`--winmd` では `Result`・`ZString`・`ExternAddr` も）だと、`tsuzuri bindgen` の生成したモジュールの中で標準の型が隠れ、`check` が失敗するか、文字列の引数が別の型になる | S |
| [GC74](../_features/GC74-winmd-architecture-variants-take-the-name.md) | 生成器。`SupportedArchitecture` の確認の抜けと、名前を割り当てる順の誤り | `tsuzuri bindgen --winmd` が x86 だけの定数を省かずに生成し、x86 の値が元の名前を取る。省いた関数も名前を取り、使える方が `_2` になる | S |
| [GC75](../_features/GC75-winmd-decodes-unused-attributes.md) | 生成器。正しいメタデータの拒否と、過大なメモリ使用量 | `tsuzuri bindgen --winmd` が、使わない属性まですべて復号するので、配列の引数を持つ属性が 1 つあるだけでファイル全体が `E2002` になり、368 KB のファイルで 900 MB 以上のメモリを使う | S |
| [GC76](../_features/GC76-winmd-name-collisions-renamed-silently.md) | 生成器。文書の命名規則と、名前の衝突の扱いの違い | `tsuzuri bindgen --winmd` が、名前の衝突した宣言を警告なしに `_2` へ改名する。`--api` の一覧に 1 行足すと、既存の呼び出しが別の関数を呼ぶ | S |
| [GC52](../_features/GC52-mcp-server-writes-package-store.md) | 文書の約束に反するファイルの書き込み | 読み取り専用のはずの `tsuzuri mcp` が、`.tzlib` に依存するプロジェクトを読むと、ビルドキャッシュを作って `.tzlib` を展開する | S |
| [GC53](../_features/GC53-mcp-text-limits-differ-from-schema.md) | ツールの出力と、スキーマ・文書の数値の誤り | MCP のツールの本文が、宣言した上限に従わない（`tz_callers` は `limit` を上げると行が減り、`tz_search` は件数を切ったことを書かず、`tz_brief` の既定の `budget` は 6000 ではない） | S |
| [GC54](../_features/GC54-mcp-follows-link-swapped-after-check.md) | 検査と使用の間の競合。ルートの外のファイルの読み込み | `tsuzuri mcp` の検査と読み込みの間に、ルートの下のファイルがシンボリックリンクに置き換わると、ルートの外のファイルの内容が答えに現れる | S |
| [GB78](../_features/GB78-lsp-rename-across-path-dependents.md) | 言語サーバー。複数のプロジェクトにまたがる参照の抜け | パス依存のライブラリのファイルから名前を変えると、開いている利用側のプロジェクトの呼び出しが古い名前のまま残り、`E1002` になる | M |
| [GB79](../_features/GB79-lsp-definition-of-generated-locals.md) | 言語サーバー。コンパイラが作ったローカル変数の情報が、利用者の名前の情報を隠す | `Array.map halve` の `halve` や `let! x = m` の `m` で「定義へ移動」が動かないか別の名前へ移動し、ホバーが違う型を表示する | S |
| [GB80](../_features/GB80-lsp-rename-edits-tzlib-cache.md) | 言語サーバー。書き換えてはいけないファイルへの編集 | `.tzlib` の依存にある関数の名前を変えると、言語サーバーがビルドキャッシュの展開先を編集し、次のビルドで元に戻って `E1002` になる | S |
| [GB29](../_features/GB29-test-runner-cache-key-misses-link-attribute-names.md) | ビルドキャッシュ。キーの不足 | `@link` のライブラリ名だけを変えて `tsuzuri test` か `bench` を実行すると、前の名前でリンクした古い実行ファイルがキャッシュから実行される | S |
| [GB30](../_features/GB30-property-counterexample-lost-while-shrinking.md) | 標準ライブラリ `Gen`。診断の出力の順序 | `Gen.for_all` が反例を見つけても、縮小の途中で性質がトラップするか時間切れになると、反例・シード・ケース番号が何も出力されない | S |
| [GC95](../_features/GC95-repl-output-lost-on-trap.md) | 出力の消失 | REPL で `do!` のアクションがトラップするか時間切れになると、それまでに表示した出力が捨てられる | S |
| [GC96](../_features/GC96-repl-display-name-captured.md) | 正しい入力の拒否。生成したコードの名前が、利用者の名前に隠される | REPL で `let Display = 3` と入力すると、`:reset` するまで、どの式も `E1007` で拒否される | S |
| [GC13](../_features/GC13-app-bundle-resource-checks-late-and-link-chain-escape.md) | 診断の時期と、入力の検査の漏れ | `build --emit app` が `resources` のディレクトリの中の誤りをコンパイルとリンクの後まで報告せず、別のリンクを通って外へ出るシンボリックリンクはコピーしてしまう | M |
| [GC14](../_features/GC14-plist-deep-data-lines-differ-from-plutil.md) | 文書が約束したバイト列との違い | 9 段以上の深さにある `<data>` が、`plutil -convert xml1` と違う短い行で `Info.plist` に書かれる | S |
| [GC15](../_features/GC15-os-interrupted-reaches-the-caller.md) | 文書の誤りと、再試行の抜け | 仕様が「返すことはありません」と書いている `Os.ErrorKind.Interrupted` が、`Net` の `*_ctx` 関数のキャンセルと、割り込まれた `Dir.ls`・`Dir.make` などから返る | S |
| [GC16](../_features/GC16-windows-dir-ls-of-a-drive-lists-its-root.md) | パスの変換の誤り | Windows で `Dir.ls "C:"` が、ドライブ C のカレントディレクトリではなく `C:\` の一覧を返す | S |
| [GC17](../_features/GC17-freestanding-object-refers-to-memset-pattern16-and-bzero.md) | 文書が約束した外部シンボルの一覧との違い | macOS の `--freestanding` の object が、仕様の一覧にない C の関数 `memset_pattern16` と `bzero` を参照する | S |
| [GB81](../_features/GB81-vec-append-order-contradicts-argument-rule.md) | 文書。引数の順序の規則と、std の関数の動作の食い違い | `Vec.append a b` は `b` の後に `a` をつなぐが、仕様は `append` が F# の順（`a`、`b`）だと書いている | S |
| [GB82](../_features/GB82-checksum-runtime-functions-declared-readonly.md) | LLVM への誤った約束。今は結果に影響しない | CRC-32・CRC-32C・Adler-32 の C の関数が、最初の呼び出しでメモリに書くのに、LLVM IR で `readonly` と宣言されている | S |
| [GB83](../_features/GB83-guide-denies-early-return-and-let-patterns.md) | コンパイラに組み込んだガイドの文が、言語の変更に追いついていない | `tsuzuri guide --level 1` が、早期リターンの `return` と `let (a, b) = pair` は使えないと説明している | S |
| [GD11](../_features/GD11-exclusive-reference-in-tuple-parameter.md) | 正しいプログラムの拒否と、誤った説明の診断 | タプルの引数で受け取ったレコードの排他参照に `deref c.value = v` と書き込むと、排他参照なのに「排他参照が必要」という `E1014` で拒否される | S |
| [GD12](../_features/GD12-rename-union-named-like-module.md) | 言語サーバー。モジュール名としても読める修飾子を書き換える | モジュールと同じ名前の共用体は、ほかのファイルに `Shape.Circle` と書いてあるだけで、言語サーバーの名前の変更が `E1002` か `E1020` を理由に拒否される | S |
| [GD13](../_features/GD13-jump-drops-waiting-argument-first.md) | 仕様と実装の不一致。ジャンプのときの解放の順 | 引数の途中で `return` などで抜けると、`Some (ref (値))` のように貸した一時値が、先に作った `own` の引数より後に解放され、仕様の「作った逆の順」と違う | S |
| [GD14](../_features/GD14-fused-output-allocated-before-producer-traps.md) | 最適化。融合がトラップの順序を変える | 配列を作る 2 つのループを融合すると、2 つ目の配列の確保が先に実行され、1 つ目のループのゼロ除算が確保の失敗として報告される | S |
| [GD15](../_features/GD15-accept-flood-test-counts-refused-connections.md) | テスト。OS に切られた接続を、届いたものとして数える | `tests/net_wasm.mjs` の `accept_flood` が、macOS が接続を 1 つでも切ると、コンパイラが正しくても失敗する | S |
| [GD16](../_features/GD16-help-test-options-and-stale-limits-in-documents.md) | 文書とヘルプ。後の変更が一部にしか反映されていない | `tsuzuri --help` に `test` の `--doc` と `--allow-overflow` がなく、README に古い上限が、`E1008` の文に古い制限が残っている | S |
| [GD78](../_features/GD78-derived-union-instance-moves-borrow-carrying-payload.md) | 仕様が受理すると書いているプログラムの拒否。`deriving` が合成した本体で、ペイロードの束縛をムーブと数える | 所有値と関数値（または参照）を両方持つ値を `Maybe`・`Result`・共用体に入れると、`==` や `deriving` が `E1012` で拒否される | S |
| [GD79](../_features/GD79-type-level-comparison-operand-sort.md) | 型検査。比較の被演算子の型を、`i64` と `bool` の順に試して決める | 型の中の定数式の比較で、`if` を入れ子にすると検査の時間が 1 段ごとに 2 倍になり、`bool` どうしの `<` が受理される | S |

## 仕様

### レーン

同じレーンのチケットは、主に変えるファイルが重なるので、表の順にマージします。別のレーンのチケットも同じファイルを少し変えることがあるので、並列に進める前に `node scripts/repo-kb.mjs train --limit <N> --lanes <K>` で重なりを確かめます。

| レーン | 子チケット（着手の順） | 主に変えるファイル |
| --- | --- | --- |
| 簡約器: パニック・不正な IR・指数時間 | GA96 | `src/llvm_simplify.rs` |
| 借用検査: 仕様が受理を約束する形の拒否と診断（その 1） | GD47 | `src/ownership.rs` |
| 借用検査: 仕様が受理を約束する形の拒否（その 1） | GB25 | `src/ownership/checker_body.rs` |
| 借用検査: 仕様が受理を約束する形の拒否（その 2） | GB26 | `docs/architecture/03-frontend-and-types.md`、`src/ownership/checker_body.rs` |
| 引数の渡し方: arm64 の `-O0` のスタック・末尾ジャンプ・bindgen | GB27 | `src/llvm/emitter_expr.rs` |
| 解放の順の規則と文書の食い違い | GC06・GC07 | `docs/language/01-overview-and-declarations.md`、`docs/stability.md`、`docs/language/06-numerics-recursion-abi.md`、`docs/architecture/03-frontend-and-types.md`、`docs/benchmarks.md` |
| 高速バックエンド | GC45 | `crates/tsuzuri-fast-backend/src/wasm/lower.rs` |
| パターンの構文と網羅性 | GC47 | `docs/architecture/03-frontend-and-types.md`、`src/exhaustiveness.rs`、`src/exceptions.rs` |
| 名前の解決と型の検査 | GB66 | `src/polymorph.rs`、`src/parser.rs`、`src/closures.rs` |
| 数値の std: 有理数と固定小数点 | GD77 | `src/llvm/emitter_expr.rs`、`src/constants.rs`、`docs/language/05-control-and-expressions.md`、`src/runtime/numeric.ll`、`src/runtime/math.ll` |
| tzroutine: 同期の型・select・タイマー | GC48 | `docs/language/05-control-and-expressions.md`、`src/runtime/tzroutine.c` |
| 契約のテストと prove の未対応・表示 | GD09・GD10 | `src/prove.rs`、`docs/language/05-control-and-expressions.md`、`src/prove_smt.rs` |
| std のコレクション（その 1）: 要素の型の受理・NaN の順序・`deriving` の比較 | GB67 | `docs/language/05-control-and-expressions.md`、`std/tensor/07-sorting-and-sets.part`、`std/Tensor.tz`、`std/tensor/04-manipulation-and-creation.part`、`std/tensor/` |
| std のコレクション（その 2）: 容量・SmallVec・行の反復子・並列の畳み込み | PR79・PR80・GC49 | `std/HashMap.tz`、`std/Vec.tz`、`docs/language/05-control-and-expressions.md`、`src/llvm/emitter_expr.rs`、`src/llvm_inplace.rs` |
| コンパイル時評価 | GC50・PB53 | `src/constants.rs`、`std/Char.tz`、`src/const_rules.rs`、`src/const_machine.rs` |
| 直列化と TensorCodec | GC08・GC09・GC10 | `std/Json.tz`、`std/Cbor.tz` |
| 正規表現 | PR89・PR90 | `docs/language/05-control-and-expressions.md`、`std/Regex.tz`、`docs/language.md` |
| 常駐の検査（serve・watch） | GD33 | `docs/language/01-overview-and-declarations.md`、`src/test_runner.rs`、`src/driver.rs`、`src/cache.rs` |
| fmt と fix | GC51・PR81 | `src/formatter.rs`、`std/tensor/*.part` |
| スタックの使用量 | GB28 | `docs/language/06-numerics-recursion-abi.md`、`src/runtime/test-runner.mjs`、`src/test_runner.rs`、`src/runtime/stack.c`、`docs/architecture/01-overview-and-principles.md` |
| 構文: 改行と字下げの規則 | GD54・PR94 | `src/parser.rs`、`docs/stability.md`、`docs/language/05-control-and-expressions.md` |
| 標準入出力・ファイル（その 2）: エラーの残り・BufIo・標準入力の先読み | GC11 | `src/runtime/os-wasi.c`、`docs/language/02-io-trap-debug-test.md` |
| 乱数の分布・書式の文書・WASM の再確保・診断の文 | GC71・GC72 | `std/Random.tz`、`std/RandomTensor.tz`、`docs/language/02-io-trap-debug-test.md`、`docs/language/03-types-and-memory.md`、`docs/language.md` |
| 境界の捕捉（--trap-mode return） | GC91 | `docs/architecture/02-build-cache-and-platform.md`、`docs/language/02-io-trap-debug-test.md`、`src/llvm_traps.rs` |
| 利用者が書くビルダーと計算式 | GD34・GD35 | `src/check.rs`、`src/computation.rs`、`docs/language/05-control-and-expressions.md`、`docs/language/04-computation-and-concurrency.md`、`docs/architecture/03-frontend-and-types.md` |
| GPU のカーネル | GC12 | `std/Gpu.tz`、`docs/language/05-control-and-expressions.md` |
| Fft と Polynomial | GD55 | `std/Fft.tz` |
| Linalg: 固有値・縮約の順・境界値 | PR93 | `docs/language/05-control-and-expressions.md`、`docs/language.md`、`std/Linalg.tz` |
| Tensor: 統計・相関・並列の演算 | GB68・GB69 | `std/Tensor.tz`、`std/tensor/`、`std/tensor/06-cumulative-and-statistics.part`、`std/tensor/03-elementwise-and-operators.part`、`std/tensor/01-types-and-views.part` |
| Objective-C のブロックと COM | GD36 | `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`、`docs/language/01-overview-and-declarations.md`、`src/check/ffi_objc_com.rs`、`src/llvm_com.rs` |
| ソケット | GB70・GB71・GB72 | `docs/language/02-io-trap-debug-test.md`、`std/Net.tz`、`src/runtime/tzroutine.c`、`src/runtime/bindings-net.mjs`、`src/runtime/bindings-net-host.mjs` |
| テストの選別と知識グラフ・権限の監査 | GC92・GC93・GC94 | `docs/architecture/02-build-cache-and-platform.md`、`src/kg/find.rs`、`src/polymorph/specializer.rs`、`docs/language/01-overview-and-declarations.md`、`src/capabilities.rs` |
| コンパイル時間とコードの大きさ（値の解放・型の走査・借用の検査） | PR91・PR92 | `docs/architecture/04-ownership-and-lowering.md`、`src/fusion_law.rs`、`src/llvm/emitter_expr.rs`、`src/ownership/checker_body.rs` |
| 文書の例と診断の説明・パイプの最後の読み出し | GB73・GB74・GB75・GB76 | `docs/language/03-types-and-memory.md`、`docs/language/05-control-and-expressions.md`、`docs/architecture/04-ownership-and-lowering.md`、`src/explain/`、`src/explain/codes/` |
| `tsuzuri diagram` | GB77 | `src/diagram/transitions.rs`、`src/kg/layout.rs`、`src/kg/dependency.rs`、`src/diagram/calls.rs`、`src/diagram/layout.rs` |
| WinMD からの生成 | GC73・GD37・GC74・GC75 | `src/bindgen_winmd.rs`、`src/bindgen_objc.rs`、`src/bindgen.rs`、`docs/language/01-overview-and-declarations.md`、`src/winmd.rs` |
| 検証者が後から見つけた不具合 | GC76 | `src/bindgen_winmd.rs` |
| MCP サーバー | GC52・GC53・GC54 | `docs/architecture/02-build-cache-and-platform.md`、`docs/language/01-overview-and-declarations.md`、`src/mcp/backend.rs`、`src/mcp/knowledge.rs`、`src/mcp/tools.json` |
| 名前の変更 | GB78・GB79・GB80 | `src/lsp.rs`、`docs/architecture/02-build-cache-and-platform.md`、`src/semantic.rs` |
| テストの報告・カバレッジ・ベンチマーク | GB29・GB30 | `src/test_runner.rs`、`docs/language/02-io-trap-debug-test.md`、`std/Gen.tz` |
| REPL の宣言の差し替えと入力の区切り・トラップの位置 | GC95・GC96 | `src/repl.rs`、`src/driver.rs`、`docs/architecture/02-build-cache-and-platform.md` |
| アプリのバンドル・Info.plist・割り込みの再試行 | GC13・GC14・GC15・GC16・GC17 | `src/app_bundle.rs`、`src/plist.rs`、`src/runtime/os-wasi.c`、`src/runtime/os.c`、`docs/language/02-io-trap-debug-test.md` |
| 所有する値の借用・派生の制約・属性の宣言・組み込みのガイド | GB81・GB82・GB83 | `docs/language/05-control-and-expressions.md`、`src/runtime/checksum_cpu.ll`、`src/runtime/generate_checksum.py` |
| 残りの指摘 A: 単純化・dyn・キャッシュ・診断・借用・名前変更・解放の順 | GD11・GD12・GD13 | `src/ownership/checker_body.rs`、`src/lsp.rs`、`docs/language/05-control-and-expressions.md`、`docs/architecture/04-ownership-and-lowering.md`、`docs/language/03-types-and-memory.md` |
| 残りの指摘 B: 融合の確保の順・f16 の平均・テスト・文書 | GD14・GD15・GD16 | `docs/architecture/04-ownership-and-lowering.md`、`src/fusion_law.rs`、`src/check.rs`、`src/check/ffi_objc_com.rs`、`src/main.rs` |
| 派生したインスタンス: 借用と所有値を両方持つペイロードの共用体 | GD78 | `src/check.rs`、`src/ownership_control.rs`、`docs/architecture/03-frontend-and-types.md`、`src/ownership.rs`、`src/derive.rs` |
| 型の中の定数式: 比較の被演算子の型を 2 回調べる | GD79 | `src/const_type_expr.rs`、`docs/language/05-control-and-expressions.md` |

## 受け入れ条件

- [ ] 子チケット 87 件が完了し、それぞれの受け入れ条件を満たして `_completed/` にある（外す場合は、理由と状態を書く）。
- [ ] 子チケットの再現プログラムが、すべて回帰テストとして `tests/` に入っている。
- [ ] T2 の検証、`node scripts/check-pr-ready.mjs`、`ci.yml` がすべて通る。
- [ ] 公開の文書（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`・`tsuzuri-docs`）が、直した動作と同じ内容になっている。

## 決定事項

- **D1**（既定案）: 欠陥を、原因の場所ではなく優先度で 4 つの Wave に分ける。メモリの安全性を壊す欠陥の修正を、軽い欠陥の修正より先に着地させるためである。同じファイルを変えるチケットが別の Wave に入るときは、先の Wave のチケットを先にマージする。子チケットの「依存」と「進め方」に書いた順番は、Wave の順とレーンの順より優先する。PW12 の 2 件は、PW13 のチケットを先に直す（GC56 は GC61 の後、GC77 は GC79 の後）。
- **D2**（既定案）: 子チケットを、前の Wave の親に依存させない。「依存」に書いた子チケットどうしの順番のほかは、欠陥が互いに独立していて、1 件ずつでも直せるためである。
- **D3**（既定案）: 修正と同じコミットに、再現プログラムの回帰テストを入れる。
