# PW14: Wave 14: Lean 4 と F* のモデルで見つけた、誤った拒否・まれな誤りの値・計算量の約束の違反を直す（P2 の 117 件の一括実装）

| 項目 | 内容 |
| --- | --- |
| ID | PW14 |
| 分類 | Wave（実装単位の親チケット。不具合の修正） |
| 優先度 | P2（仕様が受理すると書いた形の拒否、まれな入力での誤った値、文書が約束する計算量や複製の有無との食い違い） |
| 規模 | XL（子チケット 117 件：S 74 件・M 41 件・L 2 件） |
| 依存 | [GB33](../_features/GB33-simplifier-drop-order-when-a-later-argument-jumps.md), [GB45](../_features/GB45-maybe-result-blocks-keep-arc-owners-and-drop-time.md), [GB90](../_features/GB90-no-trap-accepts-negative-vec-capacity.md), [GD42](../_features/GD42-borrow-ends-after-last-use-within-a-statement.md), [GD43](../_features/GD43-pipe-stage-checked-like-a-direct-call.md), [GD44](../_features/GD44-tuple-assign-position-and-internal-names-in-diagnostics.md), [GB14](../_features/GB14-move-of-shared-reference-holder-rejected-while-reborrowed.md), [GB15](../_features/GB15-serial-callback-forwarding-and-list-fold-rejected.md), [GB16](../_features/GB16-optional-index-of-temporary-rejected.md), [GB17](../_features/GB17-stored-callback-through-adapter-rejected-as-local-borrow.md), [GB91](../_features/GB91-drop-order-spec-and-implementation-mismatches.md), [GC25](../_features/GC25-fast-backend-tzroutine-stack-bound.md), [GC27](../_features/GC27-function-guard-condition-read-as-pattern.md), [GB46](../_features/GB46-private-case-hides-own-active-pattern.md), [GB47](../_features/GB47-instance-overlap-budget-counts-disjoint-heads.md), [GB48](../_features/GB48-function-type-alias-parameter-count.md), [GD73](../_features/GD73-fixed-rounding-overflow-unreported.md), [GB49](../_features/GB49-elementary-functions-exceed-one-ulp.md), [GB50](../_features/GB50-complex-functions-nan-from-intermediate-overflow.md), [GB51](../_features/GB51-idle-host-thread-silences-deadlock-report.md), [GC28](../_features/GC28-rwmutex-readers-starve-under-continuous-writers.md), [GC29](../_features/GC29-select-first-choice-of-new-tzroutines-is-not-random.md), [GB19](../_features/GB19-pure-def-callback-hidden-by-purity-cast.md), [GB20](../_features/GB20-context-done-outlives-last-handle.md), [GD03](../_features/GD03-prove-pipes-tuple-equality-pattern-parameters.md), [GB52](../_features/GB52-std-functions-reject-function-and-reference-elements.md), [GB53](../_features/GB53-nan-inside-keys-breaks-library-orders.md), [PR96](PR96-derived-order-and-display-quadratic-in-depth.md), [GC30](../_features/GC30-parallel-fold-partial-combine-trap-contract.md), [GC31](../_features/GC31-new-fixed-array-reports-e1005.md), [PR78](PR78-wasm-heap-linear-free-list-scans.md), [GC32](../_features/GC32-wasm-more-than-1000-parameters.md), [GD74](../_features/GD74-wasm-memcmp-undefined-for-wide-comparisons.md), [GD75](../_features/GD75-wasm-js-hosts-use-stale-instances-and-views.md), [GD04](../_features/GD04-mutual-tail-calls-lose-the-guarantee-and-overflow-the-stack.md), [GC33](../_features/GC33-type-level-constant-expressions-rejected.md), [GC84](../_features/GC84-terminates-recursion-through-function-values.md), [GC85](../_features/GC85-no-trap-accepts-negative-parallel-count.md), [GC86](../_features/GC86-no-trap-array-rest-and-active-pattern-index.md), [GC35](../_features/GC35-hidden-drops-in-effect-checks-and-fusion.md), [GC36](../_features/GC36-effect-check-counts-drops-that-never-run.md), [GC37](../_features/GC37-rec-required-on-std-function-from-instance.md), [GB92](../_features/GB92-packed-record-derived-decode-range-check.md), [GB93](../_features/GB93-tsv-empty-first-field-dropped.md), [GB94](../_features/GB94-tensor-codec-malformed-input-checks.md), [PR84](PR84-regex-counted-empty-body-compile-time.md), [GC38](../_features/GC38-fmt-refuses-accepted-layouts.md), [GC39](../_features/GC39-fix-certain-edits-punned-field-and-renamed-builtin.md), [GB21](../_features/GB21-recursion-through-data-has-no-preemption-check.md), [GC40](../_features/GC40-counted-loop-rejected-in-computation-body.md), [GD51](../_features/GD51-multiline-application-and-let-block-layouts.md), [GB54](../_features/GB54-effects-callbacks-in-exclusive-slices.md), [GB55](../_features/GB55-cpu-functions-accepted-by-check-fail-to-build.md), [GD58](../_features/GD58-bigint-wide-literals-type-alias-and-patterns.md), [PR95](PR95-list-tail-consumed-in-loops-copies-the-rest.md), [GD59](../_features/GD59-debug-info-lost-with-trap-info-in-wrappers.md), [GB95](../_features/GB95-io-try-functions-report-earlier-stdio-error.md), [GB96](../_features/GB96-bufio-read-line-resumed-after-error.md), [GB97](../_features/GB97-bufio-file-reads-above-1gib.md), [GB98](../_features/GB98-io-gets-then-file-stdin-loses-buffered-bytes.md), [GC65](../_features/GC65-random-binomial-small-p-and-btpe-acceptance.md), [PR82](PR82-wasm-realloc-returns-surplus-when-shrinking.md), [GC66](../_features/GC66-const-def-nested-vec-push-skips-nesting-limit.md), [GC67](../_features/GC67-std-lambda-ownership-errors-without-call-site.md), [GC41](../_features/GC41-api-diff-active-pattern-payloads.md), [GC42](../_features/GC42-declared-capture-constraint-not-checked-at-calls.md), [PR83](PR83-iter-unfold-clones-step-closure.md), [GC87](../_features/GC87-file-close-hangs-after-trapped-read.md), [GB99](../_features/GB99-gpu-relaxed-nonfinite-constant-invalid-wgsl.md), [GC01](../_features/GC01-gpu-accepted-kernels-without-valid-wgsl-or-spirv.md), [GD60](../_features/GD60-python-bindings-names-and-views.md), [GD61](../_features/GD61-bool-view-gap-bytes.md), [GD52](../_features/GD52-fft-real-transforms-empty-axes.md), [GD53](../_features/GD53-polynomial-fit-column-lengths-and-least-norm.md), [GD45](../_features/GD45-linalg-edge-values.md), [GB56](../_features/GB56-tensor-digitize-decreasing-bins-right-flag.md), [PR76](PR76-tensor-parallel-broadcast-row-kernels.md), [GB57](../_features/GB57-tensor-quantile-positions-and-interpolation.md), [GD30](../_features/GD30-inherited-foreign-members-in-top-level-code.md), [GD31](../_features/GD31-effect-summary-limit-counts-whole-program.md), [GD32](../_features/GD32-bindgen-objc-system-headers.md), [GB58](../_features/GB58-net-wasm-close-wakes-read-and-write.md), [GC88](../_features/GC88-kg-missing-implicit-call-edges.md), [PR85](PR85-drop-code-inlined-per-site.md), [PR86](PR86-type-walks-without-memo.md), [PR87](PR87-borrow-checker-duplicate-loans.md), [PR88](PR88-interpolation-many-holes-compile-time.md), [PR77](PR77-pipeline-last-use-copies.md), [GB59](../_features/GB59-diagram-types-escape-region-braces.md), [GB60](../_features/GB60-diagram-ownership-false-transitions-and-lost-events.md), [GC68](../_features/GC68-bindgen-prune-deletes-other-generated-modules.md), [GC69](../_features/GC69-winmd-shared-count-drops-length.md), [GC70](../_features/GC70-freestanding-x86-64-rounding-calls-libm.md), [GC43](../_features/GC43-mcp-tz-check-ignores-capabilities.md), [GC44](../_features/GC44-mcp-root-removed-from-wrong-paths.md), [GB61](../_features/GB61-lsp-rename-misses-uses.md), [GB62](../_features/GB62-type-annotation-in-do-body-has-no-reference.md), [GB22](../_features/GB22-overflow-report-and-coverage-skip-instance-methods.md), [GB23](../_features/GB23-bench-hoists-work-out-of-measured-loop.md), [GB24](../_features/GB24-coverage-counts-lines-after-early-exit.md), [GC89](../_features/GC89-layout-block-span-and-repl-statement-boundaries.md), [GC90](../_features/GC90-trap-position-prefix-match.md), [GC02](../_features/GC02-app-bundle-publication-deletes-or-refuses-existing-output.md), [GC03](../_features/GC03-plist-date-with-multibyte-character-panics.md), [GC04](../_features/GC04-macos-thin-lto-debug-info-lost.md), [GC05](../_features/GC05-macos-lld-thinlto-cache-flag.md), [GB63](../_features/GB63-pattern-view-of-owned-function-rejected.md), [GB64](../_features/GB64-consuming-list-arm-rejects-owned-functions.md), [GB65](../_features/GB65-marker-constraints-not-entailed-structurally.md), [PB54](PB54-large-aggregates-compile-time.md), [GD46](../_features/GD46-clock-loop-has-no-preemption-check.md), [GD05](../_features/GD05-simplify-inlined-lambda-copies.md), [GD06](../_features/GD06-dyn-partial-application-order.md), [GD07](../_features/GD07-link-c-source-stale-binary.md), [GD08](../_features/GD08-f16-mean-and-variance-of-many-elements.md), [PR97](PR97-nested-or-patterns-exponential-ownership-check.md), [GD76](../_features/GD76-size-levels-ignored-by-clang-23-for-ir-input.md) |
| 後続 | – |
| 関連 | [PW12](PW12-wave12-memory-safety-and-wrong-results-found-by-lean-and-fstar-models.md)・[PW13](PW13-wave13-rare-unsafe-forms-deadlocks-false-proofs-and-compiler-crashes-found-by-models.md)・[PW15](PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 子チケット | GB33・GB45・GB90・GD42・GD43・GD44・GB14・GB15・GB16・GB17・GB91・GC25・GC27・GB46・GB47・GB48・GD73・GB49・GB50・GB51・GC28・GC29・GB19・GB20・GD03・GB52・GB53・PR96・GC30・GC31・PR78・GC32・GD74・GD75・GD04・GC33・GC84・GC85・GC86・GC35・GC36・GC37・GB92・GB93・GB94・PR84・GC38・GC39・GB21・GC40・GD51・GB54・GB55・GD58・PR95・GD59・GB95・GB96・GB97・GB98・GC65・PR82・GC66・GC67・GC41・GC42・PR83・GC87・GB99・GC01・GD60・GD61・GD52・GD53・GD45・GB56・PR76・GB57・GD30・GD31・GD32・GB58・GC88・PR85・PR86・PR87・PR88・PR77・GB59・GB60・GC68・GC69・GC70・GC43・GC44・GB61・GB62・GB22・GB23・GB24・GC89・GC90・GC02・GC03・GC04・GC05・GB63・GB64・GB65・PB54・GD46・GD05・GD06・GD07・GD08・PR97・GD76 |
| 状態 | todo |
| 起票 | 2026-12-23（利用者の指示で、コンパイラ・実行時・std の 71 領域を Lean 4 と F* でモデル化し、反例を網羅的に探した。見つけた欠陥は、別の担当が最初から再現して確かめ、チケットにしてから、さらに別の担当が独立にレビューした。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。調べた範囲と、調べていない範囲は [PW12-appendix-coverage.md](PW12-appendix-coverage.md) に書いた） |
| 承認 | 次の子チケットだけ承認が要る: GB45（D1（仕様に合わせて展開をやめるか、今の動作を仕様に書くか。既定案では、`Arc` などを持ったまま `return!` で自分を呼ぶ `Maybe { }`・`Result { }` の再帰が、深さに比例してスタックを使うようになる））、GB90（D1（負の容量を、`@no_trap` が禁じるトラップに数える。今は受理されるプログラムの一部が `E1031` になる））、GD43（D1（パイプの段を、完全な関数呼び出しと同じに検査する））、GB91（D1〜D5（それぞれ、実装を仕様に合わせるか、仕様を実装に合わせるか））、GC27（D1（大文字の名前に引数を付けたアームをいつもパターンと読むか。既定案では `\| Flag (k > 3) ->` が `match` と同じく書けるようになり、今受理される `\| Big (n > 3) ->` は `E1020` になる））、GD73（D1（結果が型の範囲を超えたときの扱いを決めて、仕様に書く））、GB49（D1（`Math.logaddexp` と `Math.logaddexp2` の誤差の約束を、結果が 0 に近いときだけ緩める））、GC28（D1（待ち続ける読み手をどの時点で次の書き手より先に入れるか。入れずに文書に書く案もある））、GB20（D1（残っている `done` と `AfterFunc` にも取り消しと期限を届けるか、最後の `Context` のハンドルの drop で `done` を閉じるか、制限として文書に書くか））、GB53（D1 `sort_by`・`rsort_by`・`sort_by_mut` は、NaN を含むキーを昇順でも降順でも最後に入力の順で置く（仕様の 1 文を変える。A・C・D・E は D1 を待たずに直せる））、GC30（D1（仕様の約束を狭める））、GD04（D1（`&&`・`\|\|` の右辺を保証の位置に加えるか、文書で除くか）・D2（メモリで渡す引数とポインターの値の引数の組を、文書で保証から除く））、GC84（D1（関数値の型から、自分を呼び戻せるかどうかを判定する。今は受理され、実際には終わるプログラムの一部が `E1031` になる））、GC85（D1（負の個数を、`@no_trap` が禁じるトラップに数える。今は受理されるプログラムの一部が `E1031` になる））、GC35（D1（型が中身を表さない値を捨てる関数は、プログラムの中のどの `Drop` も実行しうるとみなす。今は受理されるプログラムの一部が `E1031` になる））、GB92（D1（ビット幅に入らない数値を `NumberRange` で拒否するか、切り詰めを仕様に書くか））、GB94（D1（`Json` に公開関数 `parse_within` を 1 つ足す））、GD51（D1 引数が改行を越えるのを `( … )` の中だけにするか、`[ … ]` と `[\| … \|]` の中でも越えるか（既定案は `( … )` の中だけ））、GB55（D1（256-bit ベクトルを渡す関数値の呼び出しを、`@cpu` 関数が呼ぶ関数の中で受理するか））、GD58（D1 公開の宣言で型名 `bigint` を受理するか（A・C と、B の型別名の修正は、承認を待たずに進められる））、GB98（D1（実行ファイルと WASI で先読みバッファを共有し、共有できない場合を仕様に書く。文書だけを直す案もある））、GC01（D1（B で、今は CPU 参照と Vulkan で動く大きな緩いカーネルが `E1017` になる。A と C は、承認を待たずに進められる））、GD61（D1（要素でないバイトに 0・1 以外があるときに、呼び出しの間だけの複製を渡すか、ホストに 0・1 を求めるか））、GD53（D1（B で、「ノルムが最小の解」という文書の約束を、実装が返している解の説明に直す））、GD31（D1（文書に書かれている上限の数え方と値を変える））、GB60（D1（`ownership` の図が実行のパスを区別しないことを文書に書く））、GB23（D1（`Bench.of` の値に、関数呼び出し 1 回の時間が加わる））、GB24（D1（仕様が列挙している計数の単位を増やす））、GB64（D1（借用を持ちうる要素のリストを受理するか、拒否すると仕様に書くか））、GD05（D1（最後の使用と判定する条件を広げ、`docs/language/01-overview-and-declarations.md` の文を直す））、GD06（D1（`dyn` のメソッドの段階について、言語仕様に例外を書く））、GD07（D1（リンク入力があるときのキャッシュについて、仕様の文を実装に合わせて書き直す））、GD08（D1（`f16` の和を `f64` で累積するか）。0 と NaN をなくす「進め方」1 は不要）、GD76（D1 PM08 の決定 D3「`optsize`・`minsize` 属性は付けない」を変え、`-Os`・`-Oz` で Clang に渡す IR の関数定義に属性を付ける（`--emit llvm` の出力は変えない））。ほかは不要 |
| 改善する劣位 | 仕様どおりに書いたプログラムが拒否され、利用者が不要な書き換えをする。文書の計算量を信じて書いた処理が、大きい入力で遅くなる |
| 手本にする既存実装 | [PW08](_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md)・[PW11](_completed/PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md)（調査で見つけた不具合のチケットを束ねた Wave） |
| 主な影響ファイル | `src/check.rs`（12 件）、`src/driver.rs`（10 件）、`src/effects.rs`（9 件）、`src/ownership/checker_body.rs`（8 件）、`src/check/checker_expr.rs`（8 件）、`src/llvm.rs`（8 件）、`src/ownership.rs`（7 件）、`src/parse_control.rs`（7 件）、`src/ownership_control.rs`（6 件）、`src/llvm/emitter_expr.rs`（6 件）、`src/parser.rs`（6 件）、`src/polymorph.rs`（6 件）。すべての一覧は子チケットの欄にある |
| 計測対象 | 性能の子チケット（`PR`・`PM`・`PB`）は、それぞれの「現状」の計測を前後で比べる |

## 実装者向け早見

- このチケットは **Wave 14 の親チケット**です。子チケットは 117 件で、優先度は P2 です。
- 同じ調査で見つけた欠陥を、優先度で 4 つの Wave に分けました。P0 が [PW12](PW12-wave12-memory-safety-and-wrong-results-found-by-lean-and-fstar-models.md)、P1 が [PW13](PW13-wave13-rare-unsafe-forms-deadlocks-false-proofs-and-compiler-crashes-found-by-models.md)、P2 が [PW14](PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md)、P3 が [PW15](PW15-wave15-minor-defects-and-documentation-found-by-models.md) です（D1）。
- 「依存」のない子チケットは、互いに独立して着手できます。同じファイルを変えるものだけ、レーンの中で順にマージします（D2）。
- 行番号は、すべて HEAD `53d32133` のものです。着手時に位置が変わっているときは、関数名で探します。
- 調べた範囲と方法は [PW12-appendix-coverage.md](PW12-appendix-coverage.md) にあります。子チケットの付録（`<ID>-appendix-model.md`）は、反例の核だけを取り出したモデルで、`lean <ファイル>` で確かめられます。

## 目的

1. 仕様が受理すると書いた形を受理する。
2. 文書が約束する計算量・確保の回数に、実装を合わせる。
3. まれな入力で誤った値を返す std の関数を直す。

## 着手条件と停止条件

### 着手条件

- `main` の最新の `ci.yml` が成功していること。
- 着手するチケットの再現プログラムが、その時点のコンパイラでも同じ結果になること。直っていたときは、直したコミットを子チケットに書いて閉じること。

### 停止条件

- **S1**: 子チケットの修正で、今受理されて正しく動いているプログラムが拒否されるか、結果が変わる場合。そのチケットをトレインから外し、`blocked` にする。
- **S2**: トレインの CI で、1 つの子チケットだけが失敗する場合。`git rebase --onto` でそのコミットを外し、ほかを先に着地させる（G70）。

## 現状と計測

次の表の不具合では、メモリの安全性は保たれます。仕様が受理すると書いた形の拒否、まれな入力での誤った値、文書と異なる計算量の 3 種類です。

| ID | 種別 | 内容 | 規模 |
| --- | --- | --- | --- |
| [GB33](../_features/GB33-simplifier-drop-order-when-a-later-argument-jumps.md) | 値の解放の順。呼び出しをブロックへ展開する条件の漏れ | 後ろの引数の中で `return` などで抜けると、既定の最適化で、評価を終えた引数の解放の順が変わる | S |
| [GB45](../_features/GB45-maybe-result-blocks-keep-arc-owners-and-drop-time.md) | 観測できる値と、解放の時点。ビルダーの操作をインライン展開する条件の漏れ | `Maybe { }` と `Result { }` のブロックは、捕捉した `Arc` の所有者の数と `Drop` の動く時点が、同じ処理を `Maybe.map` や自作のビルダーで書いたときと違う | S |
| [GB90](../_features/GB90-no-trap-accepts-negative-vec-capacity.md) | 効果の検査の誤り。`@no_trap` が、トラップする関数を受理する | `@no_trap` の検査が、負の容量でトラップする `Vec.with_cap`・`Vec.reserve`・`Vec.reserve_mut` を受理する | S |
| [GD42](../_features/GD42-borrow-ends-after-last-use-within-a-statement.md) | 借用検査の誤った拒否。A: 借用が終わる位置の決め方、B: 借用を 1 つも持たない参照の扱い | 参照を最後に使った後、同じ文の中で元の変数を書き換えると `E1014`、`None` で始めた変数から参照を取り出すと `E1013` になり、正しいプログラムが拒否される | M |
| [GD43](../_features/GD43-pipe-stage-checked-like-a-direct-call.md) | 誤った拒否。A: パイプを実引数にしたときの型の決め方、B: パイプの段が一時値を貸す条件 | 参照を返すパイプを `ref T` の引数に書くと `E1003`、パイプの右辺に文字列リテラルやラムダを渡すと `E1013` になり、同じ意味の関数呼び出しと違って拒否される | M |
| [GD44](../_features/GD44-tuple-assign-position-and-internal-names-in-diagnostics.md) | A: 診断とデバッグ情報の位置の誤り、B: 診断に内部の名前が表示される | タプル代入 `(a, b) = deref pair` の借用エラーとデバッガーの行がファイルの先頭（1 行 1 列）になり、`E1031` などの診断が `Main.$instance.161.drop` のような内部の名前を表示する | S |
| [GB14](../_features/GB14-move-of-shared-reference-holder-rejected-while-reborrowed.md) | 正しいプログラムの拒否。move の検査が、共有借用と排他借用を区別しない | 同じ共有参照をほかの場所でも借りていると、その参照を持つ値を move できず、`parts = Vec.add text parts` のような安全なコードが `E1014` になる | S |
| [GB15](../_features/GB15-serial-callback-forwarding-and-list-fold-rejected.md) | 正しいプログラムの拒否。直列に実行されるコールバックを見分ける判定の不足 | コールバックを `Array.iter` に渡すだけの関数と、`List.map`・`List.fold` に、外側の `let mut` を変えるラムダを渡すと拒否される | S |
| [GB16](../_features/GB16-optional-index-of-temporary-rejected.md) | 正しいプログラムの拒否。オプショナル添字の変換が、一時値を早く終わらせる | 関数の結果やリテラルに `?[k]`・`k?@[…]` を使うと、要素が `Copy` でも `E1013` になる | S |
| [GB17](../_features/GB17-stored-callback-through-adapter-rejected-as-local-borrow.md) | 正しいプログラムの拒否。書き込みの事実の「参照」と「参照の先の中身」の取り違え | 引数をセルに保存する関数の部分適用をレコードのフィールドに入れて `hold.set f` と呼ぶと、局所値の借用を渡していないのに `E1013` で拒否される | M |
| [GB91](../_features/GB91-drop-order-spec-and-implementation-mismatches.md) | `Drop` の実行順。A〜C は実装の誤り、D・E と B の一部は仕様の記述の誤り | 値を解放する時点か順序が、仕様の文と実際の動作で 5 か所違い、そのうち 2 か所は最適化レベルで順序が変わる | M |
| [GC25](../_features/GC25-fast-backend-tzroutine-stack-bound.md) | 高速バックエンド。`tzroutine` のスタックの見積もりの不足 | 大きい `Maybe` の値などを多く作る `tzroutine` が、`--backend fast` でビルドしたときだけスタックオーバーフローで終わる | S |
| [GC27](../_features/GC27-function-guard-condition-read-as-pattern.md) | 正しいプログラムの拒否。パーサーが、関数ガードのアームを条件とパターンのどちらに読むかの判定の誤り | 関数ガードの条件に `s.ready` や `String.has_pfx "--" word` を書くと、パターンとして読まれてコンパイルエラーになる | S |
| [GB46](../_features/GB46-private-case-hides-own-active-pattern.md) | 正しいプログラムの拒否。名前の解決の順序の誤り | 自分で宣言したアクティブパターンのケース名（`Empty` など）が、ほかのモジュールの `private` な共用体のケース名と同じだと、パターンに書けず `E1022` になる | S |
| [GB47](../_features/GB47-instance-overlap-budget-counts-disjoint-heads.md) | 正しいプログラムの拒否。インスタンスの重複検査の数え方の誤り | `Iterator` を実装したレコードが 43 個あるか、`dyn` 型を使うプログラムに数百のインスタンスがあると、重なり得ないインスタンスまで重複検査の上限に数えられ、`E1017` で拒否される | S |
| [GB48](../_features/GB48-function-type-alias-parameter-count.md) | 正しいプログラムの拒否。シグネチャの引数を数える時点の誤り | 関数型の別名をシグネチャの結果に書いた `def` やメソッドは、別名の中の引数を名前で受け取ると `E1006` で拒否される | M |
| [GD73](../_features/GD73-fixed-rounding-overflow-unreported.md) | 計算の結果の誤り。オーバーフローを呼び出し側に伝えない | `Fixed.ceil 9.1` のように、正しい結果が型の範囲を超える丸めと `Fixed.mul_trunc`・`Fixed.div_trunc` が、`@checked` でも `--overflow-report` でも分からないまま、折り返した誤った値を返す | M |
| [GB49](../_features/GB49-elementary-functions-exceed-one-ulp.md) | 数値の精度。文書の精度の約束との不一致 | `f64` の `Math.sinh`・`cosh`・`tanh`・`asinh`・`acosh`・`atanh`・`sinc` と `f32` の `Math.atan2` の誤差が、文書の約束の 1 ulp を超え、`Math.logaddexp` は打ち消し合う引数で 1 桁も合わない | M |
| [GB50](../_features/GB50-complex-functions-nan-from-intermediate-overflow.md) | 数値の誤り。途中の値のオーバーフローとアンダーフロー | `Complex.pow` で 0 を 2 乗すると NaN になり、`Complex.tanh`・`exp`・`sqrt`・`log` と複素除算も、途中の値がオーバーフローかアンダーフローすると、NaN・`inf`・桁を失った値を返す | M |
| [GB51](../_features/GB51-idle-host-thread-silences-deadlock-report.md) | デッドロックの判定の誤り。PR36 によるデグレ | `Mutex` などを使う `export` を 1 度呼んだホストのスレッドが残っていると、誰も起こせない待ちが報告されず、止まったままになる | M |
| [GC28](../_features/GC28-rwmutex-readers-starve-under-continuous-writers.md) | 並行処理。読み手が待ち続ける | 書き手が途切れない `RwMutex` では、待っている `with_read` が、書き込みが全部終わるまで入れない | M |
| [GC29](../_features/GC29-select-first-choice-of-new-tzroutines-is-not-random.md) | 並行処理。乱数の種の混ぜ方の不足 | 新しい tzroutine の 1 回目の `select` は、すぐにできるアームが複数あると、ほとんどが同じアームを選ぶ | S |
| [GB19](../_features/GB19-pure-def-callback-hidden-by-purity-cast.md) | 正しいプログラムの拒否、報告の誤り、最適化の漏れ。型の `pure` だけを変える `Cast` の見落とし | `pure def` の名前をコールバックに渡すと、GPU の操作が `E1018`、リージョン量化の引数が `E1013` で拒否され、小さい `Parallel.*` の逐次の経路も使われない | S |
| [GB20](../_features/GB20-context-done-outlives-last-handle.md) | 並行処理。取り消しと期限の通知が届かない | `Context` のハンドルが drop された後は、親を取り消しても期限が来ても `done` のチャンネルが閉じず、待っている tzroutine が終わらない | S |
| [GD03](../_features/GD03-prove-pipes-tuple-equality-pattern-parameters.md) | 仕様が対応すると書いている正しいプログラムの拒否 | `tsuzuri prove` が `x \|> f` と組の `==` を `unsupported` にし、引数を `_`・`()`・分解パターン・型注釈で書いた関数では契約の行そのものが `E1033` になる | M |
| [GB52](../_features/GB52-std-functions-reject-function-and-reference-elements.md) | 正しいプログラムの拒否。std の本体の書き方 | コレクションの 44 関数が、要素・値・優先度に関数や参照を入れると `E1013`・`E1014` で使えない | M |
| [GB53](../_features/GB53-nan-inside-keys-breaks-library-orders.md) | 誤った結果。std の比較関数が、整列と二分探索に必要な順序になっていない | NaN を含むタプルやレコードをキーにすると、`PriorityQueue`・`sort_by`・`bsearch`・`SmallVec` の比較の順が狂う | M |
| [PR96](PR96-derived-order-and-display-quadratic-in-depth.md) | 実行時間とメモリ割り当て。`deriving` が生成するコードの計算量 | 再帰型の `deriving (Ord)` の `<` と `deriving (Display)` の表示が、値の深さの 2 乗に比例する時間とメモリを使う | L |
| [GC30](../_features/GC30-parallel-fold-partial-combine-trap-contract.md) | 仕様の誤った約束と、それに基づく提案 | 有理数の `Monoids.Sum` を `Parallel.fold` で畳み込むと、`Array.fold_monoid` が値を返す入力でトラップすることがあり、逆もあるのに、仕様は「トラップすること自体は同じ」と約束し、`--report parallel` も置き換えを勧める | S |
| [GC31](../_features/GC31-new-fixed-array-reports-e1005.md) | 誤ったプログラムでのコンパイラのパニック | `new [T; N] (count, initializer)` と書くと、`E1005` を報告せずに、コンパイラと言語サーバーがパニックして終わる | S |
| [PR78](PR78-wasm-heap-linear-free-list-scans.md) | WebAssembly のヒープ。定数時間のはずの確保と解放の線形走査 | WebAssembly のヒープで、64 バイト以下の一時配列の確保と、512 バイトを超えるブロックの解放に、空きブロックの数に比例する時間がかかる | M |
| [GC32](../_features/GC32-wasm-more-than-1000-parameters.md) | ロードできないモジュールの生成。WebAssembly の関数の引数の上限 | `[ubyte; 1000]` のような値を関数値に渡すと、WebAssembly の build は成功するのに、引数が 1,000 個を超える関数ができて、モジュールをロードできない | M |
| [GD74](../_features/GD74-wasm-memcmp-undefined-for-wide-comparisons.md) | 正しいプログラムの build の失敗。WebAssembly に同梱する補助関数の不足 | 64 バイトを超える整数のレコードを `==` で比べると、WebAssembly の既定の build が `undefined symbol: memcmp` で失敗する | S |
| [GD75](../_features/GD75-wasm-js-hosts-use-stale-instances-and-views.md) | 誤った値。WebAssembly を呼ぶ JavaScript が、呼び出しの途中で変わった状態を調べない | `createBoundary` と生成バインディングが、呼び出しの途中で捨てたインスタンスや無効になったビューを使い、誤った値を成功として返す | S |
| [GD04](../_features/GD04-mutual-tail-calls-lose-the-guarantee-and-overflow-the-stack.md) | 深い再帰の異常終了。保証された末尾呼び出しの条件の実装の誤り | 相互再帰の末尾呼び出しが、3 つ目の関数・`&&` や `\|\|`・引数の型の違いによって診断なしに通常の呼び出しになり、深い再帰が `stack overflow` で止まる | M |
| [GC33](../_features/GC33-type-level-constant-expressions-rejected.md) | 正しいプログラムの拒否。型の中の定数式の単一化・評価・名前の解決 | 型の中の定数式で、期待する型がある呼び出し、選ばれない分岐のゼロ除算、別のモジュールの定数が、正しいプログラムでも拒否される | M |
| [GC84](../_features/GC84-terminates-recursion-through-function-values.md) | 効果の検査の誤り。データに入れた関数値を通る再帰を `diverge` に数えない | レコードなどに入れた関数値を通して自分を呼び続ける関数を `@terminates` が受理し、配列の融合も「終わる」と扱って先に起きるトラップを消す | S |
| [GC85](../_features/GC85-no-trap-accepts-negative-parallel-count.md) | 効果の検査の誤り。`@no_trap` が、トラップする関数を受理する | `@no_trap` の検査が、個数が負だとトラップする `Parallel.init`・`Parallel.init_with`・`Parallel.init_with_worker` の呼び出しを受理する | S |
| [GC86](../_features/GC86-no-trap-array-rest-and-active-pattern-index.md) | 効果の検査の誤り。正しい関数の拒否と、トラップする関数の受理 | `@no_trap` の検査が、トラップしない配列パターン `[.., last]`・`[head, ..rest]` を拒否し、逆に、アクティブパターンの引数にある範囲外の添字を受理する | S |
| [GC35](../_features/GC35-hidden-drops-in-effect-checks-and-fusion.md) | 効果の解析の誤り。属性が禁じる効果を持つ関数を受理し、融合の条件も誤る | 関数値やチャネルの中に残った値の `Drop` が数えられず、それを捨てる関数が `@no_trap`・`@no_alloc`・`@terminates` の検査で受理され、ループの融合が `Drop` をトラップより先に実行する | M |
| [GC36](../_features/GC36-effect-check-counts-drops-that-never-run.md) | 効果の検査の誤り。`E1031` と `E1033` の誤った拒否 | 効果の検査が、実行されない `Drop` を数え、`Drop` を持つ値を借用して読むだけの関数と契約を拒否する | S |
| [GC37](../_features/GC37-rec-required-on-std-function-from-instance.md) | 再帰の検査の誤り。正しいプログラムを `E1019` で拒否し、利用者には直せない | `Array.contains` などの std の関数を `Eq`・`Ord`・`Hash`・`Display` の実装から呼ぶと、`fn rec` と書いても `E1019` で拒否される | S |
| [GB92](../_features/GB92-packed-record-derived-decode-range-check.md) | `deriving (Decode)` が作るコード。入力の範囲の検査がない。仕様に決まりがないので、決定が要る | `@packed` のレコードの `deriving (Decode)` が、ビット幅に入らない数値を下位ビットだけに切り詰めて `Ok` を返す | M |
| [GB93](../_features/GB93-tsv-empty-first-field-dropped.md) | 標準ライブラリ。不正な入力の検査の漏れ | `TensorCodec.decode_text` が TSV の行頭の空のフィールドをエラーにせずに捨て、値が左の列へずれる | S |
| [GB94](../_features/GB94-tensor-codec-malformed-input-checks.md) | 標準ライブラリ。不正な入力の検査の漏れと、書き出しと読み込みの上限の不一致 | `TensorCodec` の復号が重なった ZIP エントリと不正な Huffman 符号を受理し、Safetensors では自分が書いたヘッダーを読めないことがある | M |
| [PR84](PR84-regex-counted-empty-body-compile-time.md) | 計算量。資源上限が数えない繰り返しの展開 | 空の本体の回数指定を入れ子にしたパターン（`(?:(?:(?:){1000}){1000}){1000}` など）で、`Regex.compile` の時間が回数の積に比例して増え、資源上限でも止まらない | S |
| [GC38](../_features/GC38-fmt-refuses-accepted-layouts.md) | 誤った拒否。フォーマッタの出力が、元と同じ構文木にならない | コンパイラが受理するプログラムを `tsuzuri fmt` が `E2000 … please report a bug` で拒否する（`{` で始まるプレースホルダー、縦に揃えた `match` のアーム、4 つのまれなレイアウト） | M |
| [GC39](../_features/GC39-fix-certain-edits-punned-field-and-renamed-builtin.md) | 診断の `certain` の修正案の誤り | `tsuzuri fix` の「確実な」修正案が、省略記法のフィールド `{ x, y }` を `{ x, _y }` に変えて全体を止め、`to_string` を同じ名前のローカル変数 `str` の呼び出しに変えて結果を変える | S |
| [GB21](../_features/GB21-recursion-through-data-has-no-preemption-check.md) | `tzroutine` のプリエンプション。再帰の検査の入れ漏れ | レコードのフィールドや配列に入れた関数を通る再帰がプリエンプトされず、`--backend fast` と `tsuzuri test` でほかの `tzroutine` が計算の終わりまで待たされる | S |
| [GC40](../_features/GC40-counted-loop-rejected-in-computation-body.md) | 仕様が受理を約束するプログラムの拒否。構文解析の抜け | 同じ本体に `do!`・`let!`・`do` の文か末尾の `return 式` があると、`for i = 1 to 3 do` と `downto` のループが `E0002` の構文エラーになる | S |
| [GD51](../_features/GD51-multiline-application-and-let-block-layouts.md) | 誤った拒否。構文解析での改行の扱い | 丸括弧で囲んだ複数行の関数適用 `(f⏎ a⏎ b)` と、`let y =` の次の行から始まる複数の文のブロックが、仕様とヘルプのとおりに書いても `E0002` か `E1003` になる | M |
| [GB54](../_features/GB54-effects-callbacks-in-exclusive-slices.md) | 効果の検査の誤り。属性が禁じる効果を持つ関数を受理する | `@no_trap`・`@no_alloc`・`@terminates` の検査が、排他スライス `ref mut [(T -> U)..]` で受け取った関数値を呼ぶ関数を受理する | S |
| [GB55](../_features/GB55-cpu-functions-accepted-by-check-fail-to-build.md) | 受理したプログラムを、一部のターゲットと水準のビルドが拒否する | `check` が受理する `@cpu` 関数のビルドが、`-O0` の LLVM の内部エラーか、`-O` とターゲットで変わる `E1005` で失敗する | M |
| [GD58](../_features/GD58-bigint-wide-literals-type-alias-and-patterns.md) | 正しいプログラムの拒否。構文解析と名前解決の抜け | 2^128 以上のサフィックスなしの整数リテラル、型別名を宣言したプログラムの型名 `bigint`、パターンの `0n` が、仕様どおりに書いてもコンパイルエラーになる | M |
| [PR95](PR95-list-tail-consumed-in-loops-copies-the-rest.md) | 性能。仕様が約束する move が起きず、複製が残る | `while let head :: tail = todo do` の本体で `todo = tail` と書いてリストを先頭から処理すると、1 要素ごとに残りのリストがすべて複製され、時間とメモリ確保が要素数の 2 乗で増える | S |
| [GD59](../_features/GD59-debug-info-lost-with-trap-info-in-wrappers.md) | デバッグ情報。ソース位置とトラップの目印を行に書く順序の誤り | `-g` と `--trap-info` を一緒に使うと、入口が `IO` のプログラムや、配列・文字列を受け渡す `export def` のデバッグ情報が LLVM にすべて捨てられ、ブレークポイントを設定できない | S |
| [GB95](../_features/GB95-io-try-functions-report-earlier-stdio-error.md) | 標準入出力。前の呼び出しのエラーを、今の呼び出しの結果として返す | `IO.try_puts` が一度失敗すると、その後は書き込めても `WriteFailed` を返し続け、`IO.try_gets` が一度失敗すると、入力の終端が `None` にならず `ReadFailed` のままになる | S |
| [GB96](../_features/GB96-bufio-read-line-resumed-after-error.md) | 標準ライブラリ。行の区切りの判定が、今回の呼び出しで読んだバイトだけを見る | `BufIo.read_line` をタイムアウトなどのエラーの後に呼び直すと、行末の `\r` が残ることと、改行のない最後の行が `Ok false` になることがある | S |
| [GB97](../_features/GB97-bufio-file-reads-above-1gib.md) | 標準ライブラリ。1 回のシステムコールの上限を、`ByteRead` のインスタンスが利用者に返す | `File.Handle` を `BufIo` で読むとき、1 GiB を超える読み込み先かバッファを渡すと、ファイルを読まずに `invalid input` になる | S |
| [GB98](../_features/GB98-io-gets-then-file-stdin-loses-buffered-bytes.md) | 標準入出力。同じ標準入力を読む 2 つの API の片方だけが先読みバッファを持つ | `IO.gets` の後に `File.stdin ()` から読むと、行と一緒に届いた続きのバイトが読めず、終端と報告されるか、入力を待ち続ける | M |
| [GC65](../_features/GC65-random-binomial-small-p-and-btpe-acceptance.md) | 値の誤り。二項分布の標本 | `Random.pcg64_binomial` が、`p` が約 1e-13 より小さいと小さい標本や常に 0 を返すことがあり、`n * p > 30` では棄却するはずの値を約 1 万回に 1 回受理する | S |
| [PR82](PR82-wasm-realloc-returns-surplus-when-shrinking.md) | WebAssembly のヒープ。`@tz.realloc` の縮小がメモリを返さない | WebAssembly で `Vec.shrink` や `String.upper` の余ったメモリが返されず、残すデータが 2,000 バイトのプログラムでも 16 MiB の上限で中断する | S |
| [GC66](../_features/GC66-const-def-nested-vec-push-skips-nesting-limit.md) | コンパイラの異常終了。定数評価の資源上限の検査漏れ | `const def` がレコードか配列の中の `Vec` に `Vec.push_mut` で深い値を入れると、入れ子 128 の上限が働かず、40,000 段でコンパイラがスタックオーバーフローで異常終了する | S |
| [GC67](../_features/GC67-std-lambda-ownership-errors-without-call-site.md) | 診断。位置の欠落 | `Seq.of_iter` のように、標準ライブラリの関数の中のラムダで所有権エラーが見つかると、利用者の呼び出しの位置がどこにも示されない | S |
| [GC41](../_features/GC41-api-diff-active-pattern-payloads.md) | A: 互換性の検査の抜け。B: 報告の文 | `api-diff --effective` が、アクティブパターンのケースのペイロードの変更を報告せず、型検査の後にだけ現れる変更は前後が同じ文で報告する | S |
| [GC42](../_features/GC42-declared-capture-constraint-not-checked-at-calls.md) | 型検査。宣言した制約の検査の抜け | 関数の型に書いた `Capture<'a>` が呼び出しで検査されず、`Rc` や `Drop` 型の値を渡しても受理される | S |
| [PR83](PR83-iter-unfold-clones-step-closure.md) | 性能の不具合（関数値の不要な複製） | `Iter.unfold` が 1 歩ごとにステップ関数の環境を複製し、捕捉した配列の長さに比例する時間とメモリを使う | S |
| [GC87](../_features/GC87-file-close-hangs-after-trapped-read.md) | ハング。トラップで飛ばされる後始末 | `--trap-mode return` で `File.read` がメモリ不足でトラップすると、同じハンドルの `File.close` が永久に戻らない | S |
| [GB99](../_features/GB99-gpu-relaxed-nonfinite-constant-invalid-wgsl.md) | 誤ったトラップ。WGSL として無効なカーネルを出す | 無限大か NaN の `const` を使う緩い GPU カーネルが受理され、WebGPU デバイスで呼ぶとシェーダーの作成に失敗してトラップする | S |
| [GC01](../_features/GC01-gpu-accepted-kernels-without-valid-wgsl-or-spirv.md) | 誤ったトラップ。カーネルの出力の抜け | 受理された GPU カーネルに有効な WGSL か SPIR-V がなく、WebGPU か Vulkan のデバイスで呼ぶとトラップする（`()` の比較、8,192 バイトを超える変数、別の整数型のシフト量） | M |
| [GD60](../_features/GD60-python-bindings-names-and-views.md) | 生成コード。インデントの誤りと、名前の衝突 | `--emit bindings-py` が、テンソルのビューとハンドルを一緒に受け取る `export def` でインポートできないモジュールを、フィールド `__x` と `tz__x` を持つレコードで属性が 1 つ足りないクラスを出力する | S |
| [GD61](../_features/GD61-bool-view-gap-bytes.md) | ホスト ABI。値の検査の範囲の誤り | `ref Tensor.View<bool>` を受け取る `export def` に、要素の間のバイトが 0・1 でない正しいビューを渡すと、入口でトラップする | M |
| [GD52](../_features/GD52-fft-real-transforms-empty-axes.md) | 仕様が定める空の結果の代わりのトラップと、誤ったエラーの値 | 長さ 0 の軸があると、実数の `Fft` の変換が、空のテンソルを返さずに 0 除算でトラップするか、`EmptyAxis` ではなく `InvalidLength (-2)` を返す | S |
| [GD53](../_features/GD53-polynomial-fit-column-lengths-and-least-norm.md) | A: 数値の誤り。途中の値のオーバーフローとアンダーフロー。B: 仕様と実装の不一致 | `Polynomial.fit` が、べきの 2 乗がオーバーフローかアンダーフローする列の係数をエラーなしに 0 にし、点が係数より少ないときに、文書と違って最小ノルムでない解を返す | S |
| [GD45](../_features/GD45-linalg-edge-values.md) | 整数の符号反転のオーバーフロー、浮動小数点の途中の計算の桁あふれ、ごく小さい要素の扱い | `Linalg` の `matrix_power`・`trace`・`diagonal` が `i64` の最小値で単位行列やトラップになり、`vector_norm (P p)`・`matrix_power`・`eigh` が無限大かそれに近い要素で誤った値になり、`f32` の `eigh` が辺の少ないグラフの隣接行列で `DidNotConverge` を返す | M |
| [GB56](../_features/GB56-tensor-digitize-decreasing-bins-right-flag.md) | 誤った結果。二分探索の側の選び方の誤り | `Tensor.digitize` に単調減少の `bins` を渡すと、`right` の意味が逆になり、境界に等しい値が隣のビンに入る | S |
| [PR76](PR76-tensor-parallel-broadcast-row-kernels.md) | 文書が約束する高速経路がない。計算の結果は正しい | `Tensor.add_parallel` などに行やスカラーのブロードキャストを渡すと、要素ごとに整数の除算をくり返し、逐次版の 2.5〜3.5 倍の命令を実行する | M |
| [GB57](../_features/GB57-tensor-quantile-positions-and-interpolation.md) | 誤った結果。要素の型での位置の計算と、補間の式の誤り | `Tensor.median` と分位点が、大きい `f16`・`f32` のテンソルで違う要素を選び、無限大や大きな値のデータで NaN や無限大を返す | S |
| [GD30](../_features/GD30-inherited-foreign-members-in-top-level-code.md) | 正しいプログラムの拒否。名前の収集が最上位のコードを調べない | `Main.tz` の最上位のコードで、継承した COM のメソッドか Objective-C のメンバーを派生の名前で呼ぶと、`E1002`（未知の名前）になる | S |
| [GD31](../_features/GD31-effect-summary-limit-counts-whole-program.md) | 正しいプログラムの拒否。上限を数える単位の誤り | 効果の要約の上限（4,096 関数）がプログラム全体の関数の数で数えられ、`extern class` を 1 つ宣言しただけの大きいプログラムが `E1017` で拒否される | S |
| [GD32](../_features/GD32-bindgen-objc-system-headers.md) | Objective-C のヘッダーからの生成。ヘッダーの順序、宣言し直したメンバー、セレクターの検査 | `tsuzuri bindgen --objc` が、macOS の SDK のヘッダーの 4 つの普通の書き方で、何も生成しないか、`check` を通らないモジュールを生成する | M |
| [GB58](../_features/GB58-net-wasm-close-wakes-read-and-write.md) | 誤った結果と、終わらない待機。Node.js のグルーの、閉じたハンドルの扱い | wasm32（Node.js）で、ほかの `tzroutine` がソケットを閉じると、待っている `Net.read` は「相手の送信終了」を返し、待っている `Net.write` は終わらない | S |
| [GC88](../_features/GC88-kg-missing-implicit-call-edges.md) | ツールの誤った答え。呼び出しの関係の漏れ | 演算子・タプルの比較・`Drop`・class の既定のメソッド・関数制約・`dyn` を通る呼び出しの辺が知識グラフになく、`kg callers`・`kg tests-for` が 0 件と答え、`test --affected` が失敗するテストを選ばない | M |
| [PR85](PR85-drop-code-inlined-per-site.md) | コンパイル時間と生成コードの大きさ。型ごとの解放関数がない | 値を破棄する場所ごとに、型の木全体の解放コードが展開され、0.7 KB のプログラムのビルドに 87 秒かかることがある | M |
| [PR86](PR86-type-walks-without-memo.md) | コンパイル時間。型の走査の結果を記憶していない | 型の性質を調べる処理が、同じ型を経路の数だけ調べ直し、型が 1 段深くなるごとに `tsuzuri check` の時間が 2 倍近くになる | M |
| [PR87](PR87-borrow-checker-duplicate-loans.md) | コンパイル時間。所有権検査が、同じ場所の借用をまとめていない | 借用した引数のどちらかを返す関数の結果を続けて使うと、同じ場所の借用が増え続け、`tsuzuri check` の時間が 1 行ごとに約 2.8 倍になる | M |
| [PR88](PR88-interpolation-many-holes-compile-time.md) | コンパイル時間。文字列補間のコピーがすべて 1 つの関数にインライン化される | 1 つの文字列補間に 50 個のプレースホルダを書くと、既定のビルドが 0.5 秒から 9 秒に延び、600 MB のメモリーを使う | S |
| [PR77](PR77-pipeline-last-use-copies.md) | 性能の不具合（最後の使用の解析が、パイプの左辺と、パイプで貸した変数を扱わない） | `xs = xs \|> Array.update_at i v` と書くと、呼び出しの形では起きない配列全体の複製が、更新のたびに起きる | S |
| [GB59](../_features/GB59-diagram-types-escape-region-braces.md) | ツールの出力。Mermaid のエスケープの漏れ | 名前付き Region の型（`ref {r} T`）をフィールドに持つ型が 1 つあると、`tsuzuri kg diagram types` と `views/types.mmd` の図全体を Mermaid が読めない | S |
| [GB60](../_features/GB60-diagram-ownership-false-transitions-and-lost-events.md) | ツールの誤った出力。所有権の図と表 | `tsuzuri kg diagram ownership` が、受理されたプログラムの変数を「移動か解放の後に借用した」と描き、100 件より後の出来事を知らせずに省く | M |
| [GC68](../_features/GC68-bindgen-prune-deletes-other-generated-modules.md) | ファイルの消失。古い生成ファイルを見分ける条件の誤り | `tsuzuri bindgen --winmd … -o DIR` が、`DIR` の下にある C ヘッダーと Objective-C の生成モジュールと、空のディレクトリ（`.git/refs` を含む）を、何も表示せずに消す | S |
| [GC69](../_features/GC69-winmd-shared-count-drops-length.md) | FFI。長さの情報を失う宣言の生成 | 2 つのバッファが 1 つの長さの引数を共有する関数を `tsuzuri bindgen --winmd` で生成すると、長さの引数が宣言から消え、C の関数が短い方の配列の外を読み書きする | S |
| [GC70](../_features/GC70-freestanding-x86-64-rounding-calls-libm.md) | 文書が約束した外部シンボルの一覧との違い | x86-64 の `--freestanding` の object が、`Math.floor`・`Math.round` などを使うと、仕様の一覧にない libm の関数 `floor`・`ceil`・`trunc` を参照する | S |
| [GC43](../_features/GC43-mcp-tz-check-ignores-capabilities.md) | 診断の抜け。MCP サーバーが権限の検査を呼ばない | MCP の `tz_check` は、`[capabilities]` で許可していない権限を使うプロジェクトに「OK: 0 errors」と答える（`tsuzuri check` は `E1036` で拒否する） | S |
| [GC44](../_features/GC44-mcp-root-removed-from-wrong-paths.md) | 診断の表示。ルートのパスを消す範囲の誤り | MCP サーバーの答えのパスが誤る（`../app-lib` を `.-lib` と表示し、相対パスとソースの行からルートと同じ文字列を消し、ルートの外の依存は絶対パスか `.` で表示する） | M |
| [GB61](../_features/GB61-lsp-rename-misses-uses.md) | 言語サーバー。名前の索引の抜け | `do! IO.puts cost` などにある名前を言語サーバーの名前の変更が書き換えず、変更後のプログラムが黙って別の値を返す | M |
| [GB62](../_features/GB62-type-annotation-in-do-body-has-no-reference.md) | 型の参照の収集の抜け。言語サーバー・警告・知識グラフ | `do!` か `let!` のある本体の `let item: Item = …` の `Item` が参照として記録されず、レコードの名前の変更が拒否され、非推奨の型の警告 `W1005` も出ない | S |
| [GB22](../_features/GB22-overflow-report-and-coverage-skip-instance-methods.md) | テストの報告の漏れ。利用者が書いた関数を選ぶ条件の誤り | 具体的な型の `instance` に書いたメソッドが、`tsuzuri test` の折り返しの報告にもカバレッジにも入らない | S |
| [GB23](../_features/GB23-bench-hoists-work-out-of-measured-loop.md) | 計測の誤り。最適化バリアの不足 | `tsuzuri bench` が、入力の変わらない計算をループの外へ移した後の時間を測り、数百マイクロ秒の処理を 0.3 ns と報告する | S |
| [GB24](../_features/GB24-coverage-counts-lines-after-early-exit.md) | カバレッジの誤り。計数の単位の不足 | `tsuzuri test --coverage` が、`return`・`break`・`continue`・`let!`・`@checked` の例外で飛ばした後ろの行を、実行した行として数える | M |
| [GC89](../_features/GC89-layout-block-span-and-repl-statement-boundaries.md) | A: 構文木の範囲の誤りによる、正しい入力の拒否と診断の位置の誤り。B: REPL の文の区切りの誤り | `;` で終わるインデントのブロックの範囲が次の文の先頭まで含むので、REPL の `:load` が正しいファイルを壊して読み、`check` のエラーが次の正しい宣言を指す | S |
| [GC90](../_features/GC90-trap-position-prefix-match.md) | 診断の位置の誤り。トラップの地点を文字列の部分一致で探す | 1 行に同じ種類のトラップの位置が 2 つあると、`tsuzuri run` の `E2005` が、トラップした式ではなく行の前のほうの式を指すことがある | S |
| [GC02](../_features/GC02-app-bundle-publication-deletes-or-refuses-existing-output.md) | データの消失と誤った拒否。出力先にあるものの判定の誤り | `build --emit app` の配置が失敗すると、出力先に後から現れた他人のディレクトリや別のビルドのバンドルが消え、自分が作ったバンドルが次のビルドで `E2003` になることもある | M |
| [GC03](../_features/GC03-plist-date-with-multibyte-character-panics.md) | コンパイラのパニック | `Info.plist` に足すファイルの `<date>` が 20 バイトで、ASCII でない文字を含むと、コンパイラがパニックする | S |
| [GC04](../_features/GC04-macos-thin-lto-debug-info-lost.md) | デバッグ情報の消失 | macOS で `-g --lto thin` を付けたビルドが成功しても、`.dwarf` と `.dSYM` に関数も行も 1 つも入らない | S |
| [GC05](../_features/GC05-macos-lld-thinlto-cache-flag.md) | リンカーに渡す引数の誤り。正しいプログラムがビルドできない | macOS で `TSUZURI_LINKER=lld` を設定すると、`--lto thin` のビルドと、IR が 192 KiB 以上のプログラムの既定のビルドが `E2002` で失敗する | S |
| [GB63](../_features/GB63-pattern-view-of-owned-function-rejected.md) | 仕様が受理すると書いているプログラムの拒否。型が借用を持つかの判定の誤り | 借用した `Maybe`・リスト・配列の中の `Owned.Function` を、パターンで変数に束縛すると `E1012` で拒否される | S |
| [GB64](../_features/GB64-consuming-list-arm-rejects-owned-functions.md) | 仕様が受理すると書いているプログラムの拒否）と、仕様の記載漏れ（関数値を持つ要素の扱い | 所有する `Owned.Function` のリストを `job :: rest` で分解すると、消費する腕にならず `E1012` で拒否される | S |
| [GB65](../_features/GB65-marker-constraints-not-entailed-structurally.md) | 正しいプログラムの拒否。型クラスの制約の含意の判定の漏れ | インスタンスの文脈に `Copy<'a>` を書いても、`'a` のレコードやタプルが `Copy` だと認められず、`E1027` で拒否される | M |
| [PB54](PB54-large-aggregates-compile-time.md) | コンパイル時間。大きい値を `memcpy` に書き換える処理の対象の漏れ | 要素が 1,024 個を超える固定長配列を持つ値を返すか、`Vec.push`・関数値・`dyn` のメソッドに渡すか、代入の右辺の `if` で選ぶか、その型に `Drop` を付けると、最適化ビルドの時間が数秒から 1 分以上になる | L |
| [GD46](../_features/GD46-clock-loop-has-no-preemption-check.md) | `tzroutine` のプリエンプション。ループの検査の入れ漏れ | 時計を読むループのように、重い処理を関数値の中だけで呼ぶループがプリエンプトされず、`--backend fast` と `tsuzuri test` でほかの `tzroutine` がループの終わりまで待たされる | S |
| [GD05](../_features/GD05-simplify-inlined-lambda-copies.md) | 最適化。インライン展開の後の「1 回だけ使う変数」の判定が、展開の前の判定と違う | 配列を受け取るローカルのラムダを簡約がインライン展開すると、`@no_copy` の検査を通った関数が `-O1` 以上で配列全体を複製し、`Arc.strong_count` の値も変わる | S |
| [GD06](../_features/GD06-dyn-partial-application-order.md) | 仕様と実装の不一致。`dyn` のメソッドの段階の実行時点 | 最初の引数だけを名前で受け取るメソッドを部分適用すると、レコードではその時点で実行される最初の段階が、`dyn` の値では残りの引数がそろうまで実行されない | S |
| [GD07](../_features/GD07-link-c-source-stale-binary.md) | ビルドキャッシュ。内容だけでは結果が決まらないファイルをキーに使う | `--link answer.c` で渡した C のソースが読み込むヘッダーを変えても、`run`・`build`・`test` が変更前の実行ファイルをキャッシュから使う | S |
| [GD08](../_features/GD08-f16-mean-and-variance-of-many-elements.md) | 標準ライブラリの数値計算。個数の変換のオーバーフローと、和の精度の不足 | `f16` の `Array.average`・`Tensor.mean`・`Tensor.var` などが、65,520 要素以上で 0 か NaN を返し、それより短くても平均から大きく外れる | S |
| [PR97](PR97-nested-or-patterns-exponential-ownership-check.md) | コンパイル時間。所有権検査がアームの本体を候補ごとに調べ直す | 変数を束縛する OR パターンが重なるたびに `tsuzuri check` の時間が候補の数だけ掛け合わされ、`let A n \| B n \| C n \| D n = … else return` を 7 行続けた正しい関数が `E1017` で拒否される | M |
| [GD76](../_features/GD76-size-levels-ignored-by-clang-23-for-ir-input.md) | 最適化レベルの指定が Clang に効かない。LLVM のバージョンへの追従 | LLVM 23 の Clang では、`-Os` と `-Oz` を付けてもコードサイズ優先の最適化が働かず、`tests/size.mjs` が失敗する | S |

## 仕様

### レーン

同じレーンのチケットは、主に変えるファイルが重なるので、表の順にマージします。別のレーンのチケットも同じファイルを少し変えることがあるので、並列に進める前に `node scripts/repo-kb.mjs train --limit <N> --lanes <K>` で重なりを確かめます。

| レーン | 子チケット（着手の順） | 主に変えるファイル |
| --- | --- | --- |
| 簡約器: 例外・解放の順・末尾呼び出し | GB33・GB45 | `docs/architecture/04-ownership-and-lowering.md`、`src/llvm_simplify.rs`、`src/llvm_ce_inline.rs`、`src/llvm_io_direct.rs` |
| ループの融合: パニックと消えるトラップ | GB90 | `docs/stability.md`、`src/ranges.rs`、`docs/language/05-control-and-expressions.md`、`src/ranges_flow.rs`、`std/List.tz` |
| 借用検査: 仕様が受理を約束する形の拒否と診断（その 1） | GD42・GD43・GD44 | `docs/language/03-types-and-memory.md`、`src/ownership/checker_body.rs`、`src/check/checker_expr.rs`、`src/ownership_control.rs`、`src/explain/reference_without_owner.md` |
| 借用検査: 仕様が受理を約束する形の拒否（その 1） | GB14・GB15・GB16 | `src/ownership/checker_body.rs`、`src/check.rs`、`src/ownership/call_facts.rs`、`docs/language/03-types-and-memory.md`、`src/check/checker_expr.rs` |
| 借用検査: 仕様が受理を約束する形の拒否（その 2） | GB17 | `docs/architecture/04-ownership-and-lowering.md`、`src/ownership.rs`、`src/ownership/checker_body.rs` |
| 解放の順の規則と文書の食い違い | GB91 | `src/llvm/emitter_expr.rs`、`docs/language/05-control-and-expressions.md`、`docs/language/01-overview-and-declarations.md`、`docs/architecture/04-ownership-and-lowering.md`、`src/llvm_simplify.rs` |
| 高速バックエンド | GC25 | `crates/tsuzuri-fast-backend/src/call.rs`、`docs/architecture/05-llvm-wasm-and-abi.md` |
| パターンの構文と網羅性 | GC27 | `docs/language/05-control-and-expressions.md`、`src/parser.rs`、`src/parse_control.rs` |
| 名前の解決と型の検査 | GB46・GB47・GB48 | `src/polymorph.rs`、`docs/architecture/03-frontend-and-types.md`、`src/control.rs`、`src/polymorph/classes.rs`、`src/check.rs` |
| 数値の std: 有理数と固定小数点 | GD73 | `src/llvm/emitter_expr.rs`、`docs/language/06-numerics-recursion-abi.md`、`src/llvm_exception.rs`、`docs/language/05-control-and-expressions.md`、`src/runtime/numeric.ll` |
| 数値の std: Math と Complex | GB49・GB50 | `src/runtime/math_dd.h`、`docs/language/06-numerics-recursion-abi.md`、`src/runtime/generate_math.py`、`src/runtime/math_ext.c`、`src/runtime/math.ll` |
| tzroutine: 境界の捕捉とデッドロックの検出 | GB51 | `docs/architecture/03-frontend-and-types.md`、`src/check/builtins.rs`、`src/llvm_concurrency.rs`、`src/llvm.rs`、`src/runtime/tzroutine.c` |
| tzroutine: 同期の型・select・タイマー | GC28・GC29 | `src/runtime/tzroutine.c`、`docs/architecture/03-frontend-and-types.md`、`docs/language/05-control-and-expressions.md`、`src/runtime/tzroutine-jspi.h` |
| tzroutine: Seq のコールバック・pure def・Context | GB19・GB20 | `src/check.rs`、`src/gpu.rs`、`src/const_machine.rs`、`src/ownership.rs`、`src/fusion_law.rs` |
| 契約のテストと prove の未対応・表示 | GD03 | `src/prove_smt.rs`、`src/parse_control.rs`、`docs/language/05-control-and-expressions.md`、`src/warnings.rs`、`src/contracts.rs` |
| std のコレクション（その 1）: 要素の型の受理・NaN の順序・`deriving` の比較 | GB52・GB53・PR96 | `std/PriorityQueue.tz`、`std/SmallVec.tz`、`docs/language/05-control-and-expressions.md`、`std/Vec.tz`、`std/Array.tz` |
| std のコレクション（その 2）: 容量・SmallVec・行の反復子・並列の畳み込み | GC30・GC31 | `docs/language/05-control-and-expressions.md`、`std/Parallel.tz`、`src/parallel_report.rs`、`src/check/checker_expr.rs` |
| WebAssembly のアロケーターと引数の上限 | PR78・GC32 | `docs/architecture/05-llvm-wasm-and-abi.md`、`src/runtime/heap-wasm.ll`、`src/runtime/heap-wasm64.ll`、`docs/architecture/04-ownership-and-lowering.md`、`src/runtime/heap-wasm-threads.ll` |
| WebAssembly の libc の呼び出しと JavaScript のホスト | GD74・GD75 | `docs/architecture/01-overview-and-principles.md`、`src/abi.rs`、`src/llvm.rs`、`src/test_runner.rs`、`docs/architecture/05-llvm-wasm-and-abi.md` |
| 保証された末尾呼び出し | GD04 | `src/llvm/emitter_expr.rs`、`docs/language/06-numerics-recursion-abi.md`、`src/llvm_inplace.rs`、`src/llvm.rs`、`docs/architecture/04-ownership-and-lowering.md` |
| コンパイル時評価 | GC33 | `src/polymorph.rs`、`src/check.rs`、`src/const_type_expr.rs` |
| 純粋性・停止性・`@no_trap` の検査 | GC84・GC85・GC86 | `src/effects.rs`、`docs/stability.md`、`docs/language/05-control-and-expressions.md`、`src/llvm_concurrency.rs`、`src/ranges.rs` |
| 効果の検査: 値の破棄の数え方と、`rec` の要求 | GC36・GC35・GC37 | `src/effects.rs`、`docs/stability.md`、`docs/language/05-control-and-expressions.md`、`docs/language/06-numerics-recursion-abi.md`、`src/recursion.rs` |
| 直列化と TensorCodec | GB92 | `docs/language/01-overview-and-declarations.md`、`std/Json.tz`、`src/derive.rs`、`src/package_summary.rs` |
| TSV と TensorCodec の入力の検査 | GB93・GB94 | `std/TensorCodec.tz`、`docs/language/05-control-and-expressions.md`、`std/Json.tz` |
| 正規表現 | PR84 | `std/Regex.tz` |
| fmt と fix | GC38・GC39 | `docs/architecture/03-frontend-and-types.md`、`src/syntax_codec.rs`、`src/parse_control.rs`、`src/kg_capture.rs`、`src/const_type_expr.rs` |
| スタックの使用量 | GB21 | `docs/architecture/03-frontend-and-types.md`、`src/llvm_concurrency.rs`、`src/llvm.rs`、`src/llvm_preempt.rs` |
| 構文: 計算式の本体の計数ループ | GC40 | `src/parse_control.rs`、`src/parser.rs`、`docs/language/04-computation-and-concurrency.md` |
| 構文: 改行と字下げの規則 | GD51 | `docs/stability.md`、`src/parse_control.rs`、`docs/language/01-overview-and-declarations.md`、`src/parser.rs` |
| LLVM の関数属性と、CPU の版を選ぶ関数 | GB54・GB55 | `src/check.rs`、`docs/stability.md`、`src/effects.rs`、`docs/language/05-control-and-expressions.md`、`docs/architecture/01-overview-and-principles.md` |
| bigint のリテラル・リストの残りの複製・IO の入口のデバッグ情報 | GD58・PR95・GD59 | `src/check.rs`、`src/anonymous_union.rs`、`src/syntax_codec.rs`、`src/constants.rs`、`src/const_type_expr.rs` |
| 標準入出力・ファイル（その 2）: エラーの残り・BufIo・標準入力の先読み | GB95・GB96・GB97・GB98 | `docs/architecture/02-build-cache-and-platform.md`、`src/runtime/io.c`、`std/BufIo.tz`、`docs/language/02-io-trap-debug-test.md`、`src/runtime/os-windows.h` |
| 乱数の分布・書式の文書・WASM の再確保・診断の文 | GC65・PR82・GC66・GC67 | `std/Random.tz`、`src/runtime/heap-wasm64.ll`、`docs/architecture/05-llvm-wasm-and-abi.md`、`src/runtime/heap-wasm.ll`、`src/const_machine.rs` |
| api-diff と `Capture` の制約の検査 | GC41・GC42 | `docs/language/01-overview-and-declarations.md`、`docs/stability.md`、`docs/architecture/02-build-cache-and-platform.md`、`src/api_diff.rs`、`src/check.rs` |
| 反復子と std のハンドル | PR83 | `src/llvm/emitter_expr.rs`、`std/Iter.tz`、`src/call_specialization.rs`、`docs/language/01-overview-and-declarations.md`、`docs/architecture/04-ownership-and-lowering.md` |
| 境界の捕捉（--trap-mode return） | GC87 | `src/runtime/os.c`、`src/runtime/os-windows.h` |
| GPU のカーネル | GB99・GC01 | `src/gpu.rs`、`docs/language/05-control-and-expressions.md`、`src/gpu/spirv.rs` |
| 公開 ABI と生成バインディング | GD60・GD61 | `src/bindings_native.rs`、`docs/language/06-numerics-recursion-abi.md`、`docs/architecture/03-frontend-and-types.md`、`src/llvm_abi.rs` |
| Fft と Polynomial | GD52・GD53 | `std/Fft.tz`、`std/Polynomial.tz`、`docs/language/05-control-and-expressions.md` |
| Linalg: 固有値・縮約の順・境界値 | GD45 | `std/Linalg.tz`、`std/Tensor.tz`、`std/tensor/`、`std/tensor/01-types-and-views.part` |
| Tensor: 統計・相関・並列の演算 | GB56・PR76・GB57 | `std/Tensor.tz`、`std/tensor/`、`std/tensor/06-cumulative-and-statistics.part`、`std/tensor/04-manipulation-and-creation.part`、`std/tensor/01-types-and-views.part` |
| Objective-C のブロックと COM | GD30・GD31・GD32 | `src/check.rs`、`src/check/ffi_objc_com.rs`、`docs/language/05-control-and-expressions.md`、`docs/architecture/04-ownership-and-lowering.md`、`src/effects.rs` |
| ソケット | GB58 | `src/runtime/bindings-net.mjs` |
| テストの選別と知識グラフ・権限の監査 | GC88 | `src/kg_capture.rs`、`src/kg/impact.rs`、`src/kg/facts.rs`、`src/kg/model.rs`、`src/recursion.rs` |
| コンパイル時間とコードの大きさ（値の解放・型の走査・借用の検査） | PR86・PR85・PR87・PR88 | `src/ownership/checker_body.rs`、`docs/architecture/03-frontend-and-types.md`、`src/llvm/emitter_expr.rs`、`src/llvm_recursive.rs`、`src/llvm_shared.rs` |
| 文書の例と診断の説明・パイプの最後の読み出し | PR77 | `docs/language/01-overview-and-declarations.md`、`docs/architecture/01-overview-and-principles.md`、`src/last_use.rs` |
| `tsuzuri diagram` | GB59・GB60 | `src/diagram/escape.rs`、`src/diagram/validate.rs`、`src/ownership_control.rs`、`src/kg/dependency.rs`、`src/diagram/ownership.rs` |
| WinMD からの生成 | GC68・GC69 | `docs/language/01-overview-and-declarations.md`、`src/bindgen_driver.rs`、`src/bindgen_winmd.rs` |
| 検証者が後から見つけた不具合 | GC70 | `src/driver.rs`、`docs/architecture/05-llvm-wasm-and-abi.md`、`src/llvm_math.rs` |
| MCP サーバー | GC43・GC44 | `src/mcp/check.rs`、`docs/language/01-overview-and-declarations.md`、`docs/architecture/02-build-cache-and-platform.md`、`src/mcp/knowledge.rs`、`src/mcp/path.rs` |
| 名前の変更 | GB61・GB62 | `src/semantic.rs`、`src/computation.rs`、`src/lsp.rs`、`src/check/checker_expr.rs` |
| テストの報告・カバレッジ・ベンチマーク | GB22・GB23・GB24 | `src/coverage.rs`、`docs/language/02-io-trap-debug-test.md`、`src/llvm_overflow.rs`、`std/Bench.tz`、`src/llvm/emitter_expr.rs` |
| REPL の宣言の差し替えと入力の区切り・トラップの位置 | GC89・GC90 | `src/repl.rs`、`src/parse_control.rs`、`src/driver.rs` |
| アプリのバンドル・Info.plist・割り込みの再試行 | GC02・GC03・GC04・GC05 | `src/driver.rs`、`src/plist.rs`、`docs/language/06-numerics-recursion-abi.md`、`src/app_bundle.rs`、`src/package.rs` |
| 所有する値の借用・派生の制約・属性の宣言・組み込みのガイド | GB63・GB64・GB65 | `src/check.rs`、`src/ownership_control.rs`、`docs/language/05-control-and-expressions.md`、`src/llvm_control.rs`、`src/polymorph/classes.rs` |
| コンパイル時間 | PB54 | `docs/architecture/03-frontend-and-types.md`、`src/llvm_return_slot.rs`、`src/llvm.rs`、`src/llvm_layout.rs`、`src/llvm_wide_params.rs` |
| tzroutine: 時計を読むループのプリエンプション | GD46 | `docs/architecture/03-frontend-and-types.md`、`src/llvm_preempt.rs`、`docs/language/04-computation-and-concurrency.md` |
| 残りの指摘 A: 単純化・dyn・キャッシュ・診断・借用・名前変更・解放の順 | GD05・GD06・GD07 | `docs/language/01-overview-and-declarations.md`、`src/call_specialization.rs`、`docs/language/03-types-and-memory.md`、`src/driver.rs`、`docs/architecture/01-overview-and-principles.md` |
| 残りの指摘 B: 融合の確保の順・f16 の平均・テスト・文書 | GD08 | `std/tensor/05-slice-and-reductions.part`、`std/Tensor.tz`、`std/List.tz`、`std/tensor/06-cumulative-and-statistics.part`、`std/Array.tz` |
| コンパイル時間: 入れ子の OR パターン | PR97 | `src/ownership_control.rs`、`docs/architecture/03-frontend-and-types.md`、`src/ownership.rs` |
| テスト: LLVM 23 での大きさの比較 | GD76 | `src/driver/lto.rs`、`docs/architecture/02-build-cache-and-platform.md`、`src/driver.rs`、`docs/language/02-io-trap-debug-test.md` |

## 受け入れ条件

- [ ] 子チケット 117 件が完了し、それぞれの受け入れ条件を満たして `_completed/` にある（外す場合は、理由と状態を書く）。
- [ ] 子チケットの再現プログラムが、すべて回帰テストとして `tests/` に入っている。
- [ ] T2 の検証、`node scripts/check-pr-ready.mjs`、`ci.yml` がすべて通る。
- [ ] 公開の文書（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`・`tsuzuri-docs`）が、直した動作と同じ内容になっている。

## 決定事項

- **D1**（既定案）: 欠陥を、原因の場所ではなく優先度で 4 つの Wave に分ける。メモリの安全性を壊す欠陥の修正を、軽い欠陥の修正より先に着地させるためである。同じファイルを変えるチケットが別の Wave に入るときは、先の Wave のチケットを先にマージする。子チケットの「依存」と「進め方」に書いた順番は、Wave の順とレーンの順より優先する。PW12 の 2 件は、PW13 のチケットを先に直す（GC56 は GC61 の後、GC77 は GC79 の後）。
- **D2**（既定案）: 子チケットを、前の Wave の親に依存させない。「依存」に書いた子チケットどうしの順番のほかは、欠陥が互いに独立していて、1 件ずつでも直せるためである。
- **D3**（既定案）: 修正と同じコミットに、再現プログラムの回帰テストを入れる。
