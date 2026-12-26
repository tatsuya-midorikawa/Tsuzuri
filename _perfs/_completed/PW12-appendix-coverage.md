# PW12 の付録: 調べた範囲、方法と、調べていない範囲

2026-12-23 に、コンパイラ・ランタイム・標準ライブラリ・ツールを 71 の領域に分け、領域ごとに規則を Lean 4 または F* でモデル化して、反例を探しました。この付録には、そのうち 71 領域について、調べたコード、確かめた性質、方法、結果、調べていないことを書きます。対象は HEAD `53d32133`（`2026.12.22+stable.1`）、実行環境は macOS arm64 です（2026-12-24 に、本調査の 309 件と別に行った 3 回の形式モデル検証チケット 60 件の計 369 件を、優先度×機能領域ごとの [PW12](PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md)〜[PW28](../PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md) へ再編成しました。一覧は [README.md](../README.md) を参照してください）。

手順は、どの領域も次のとおりです。

1. 仕様（`docs/language.md`・`docs/architecture.md`・`tsuzuri-docs`）から、守られるべき性質を書き出す。
2. 実装の規則をモデルに書き写し、仕様から独立に書いた参照実装と、範囲を限ったすべての入力で比べる。全数で調べられない部分は、乱数の入力で比べる。
3. モデルが実装と一致することを、生成したプログラムを実際のコンパイラで動かして確かめる。
4. 見つけた反例を、別の担当が自分で書いたプログラムで再現する。再現できたものだけをチケットにする。

## 1. 領域の一覧

| 領域 | 見つけた不具合のチケット |
| --- | --- |
| 関数内の借用検査 | [GB85](../../_features/_completed/GB85-simplify-preserve-explicit-ref-temporary-lifetime.md)・[GD42](../../_features/_completed/GD42-borrow-ends-after-last-use-within-a-statement.md)・[GD44](../../_features/_completed/GD44-tuple-assign-position-and-internal-names-in-diagnostics.md)・[GD64](../../_features/_completed/GD64-operand-of-operator-not-borrowed.md)・[GD69](../../_features/_completed/GD69-callback-result-borrow-proof-lost-at-joins-and-returns.md) |
| 関数呼び出しをまたぐ借用 | [GA95](../../_features/_completed/GA95-partial-callbacks-keep-exclusive-captures.md)・[GA97](../../_features/_completed/GA97-callee-keeps-borrow-of-temporary-argument.md)・[GB02](../../_features/_completed/GB02-operand-store-target-loses-borrow.md)・[GB15](../../_features/_completed/GB15-serial-callback-forwarding-and-list-fold-rejected.md)・[GB48](../../_features/_completed/GB48-function-type-alias-parameter-count.md)・[GC34](../../_features/_completed/GC34-operator-result-drops-operand-borrows.md)・[GC55](../../_features/_completed/GC55-dyn-method-callback-frees-stack-environment.md)・[GC56](../../_features/_completed/GC56-dyn-slot-adapter-parameter-count.md)・[GC61](../../_features/_completed/GC61-dyn-slot-store-facts-by-vtable-slot.md)・[GC67](../../_features/_completed/GC67-std-lambda-ownership-errors-without-call-site.md)・[GD20](../../_features/_completed/GD20-moved-exclusive-reference-skips-kept-borrow.md)・[GD21](../../_features/_completed/GD21-callback-store-through-local-wrapper-lost.md)・[GD22](../../_features/_completed/GD22-unseen-function-value-lends-its-own-value.md)・[GD23](../../_features/_completed/GD23-lender-parameter-keeps-callee-local.md)・[GD24](../../_features/_completed/GD24-function-value-handing-out-writer-is-no-sink.md)・[GD62](../../_features/_completed/GD62-recursive-and-list-move-functions-lose-stored-borrows.md)・[GD63](../../_features/_completed/GD63-chosen-references-and-shares-lose-borrows-early.md)・[GD69](../../_features/_completed/GD69-callback-result-borrow-proof-lost-at-joins-and-returns.md)・[GD70](../../_features/_completed/GD70-pipeline-topic-skips-escape-checks.md) |
| パターン・反復・スライスの借用 | [GA89](../../_features/_completed/GA89-list-literal-element-moved-without-relocation.md)・[GC07](../../_features/GC07-language-reference-contradictions.md)・[GD65](../../_features/_completed/GD65-pattern-copy-kept-as-view.md)・[PR95](PR95-list-tail-consumed-in-loops-copies-the-rest.md) |
| 並行処理での借用と Send・Sync | [GB17](../../_features/_completed/GB17-stored-callback-through-adapter-rejected-as-local-borrow.md)・[GB25](../../_features/GB25-parallel-map-over-closures-rejected-by-unrelated-functions.md)・[GB26](../../_features/GB26-routine-scope-rejects-shared-value-holding-references.md)・[GC46](../../_features/_completed/GC46-store-memo-key-skips-second-callback-call.md) |
| 借用検査の広い探索（5 文まで） | [GD49](../../_features/_completed/GD49-brace-first-indented-body-ends-early.md) |
| 純粋性と効果の属性の検査 | [GC35](../../_features/_completed/GC35-hidden-drops-in-effect-checks-and-fusion.md)・[GC36](../../_features/_completed/GC36-effect-check-counts-drops-that-never-run.md)・[GC37](../../_features/_completed/GC37-rec-required-on-std-function-from-instance.md)・[GC78](../../_features/_completed/GC78-pure-check-misses-element-instances.md)・[GC84](../../_features/_completed/GC84-terminates-recursion-through-function-values.md)・[GC85](../../_features/_completed/GC85-no-trap-accepts-negative-parallel-count.md)・[GC86](../../_features/_completed/GC86-no-trap-array-rest-and-active-pattern-index.md) |
| 式の途中からの脱出と一時値の解放 | [GB01](../../_features/_completed/GB01-jump-after-record-wrapper-argument-double-free.md)・[GB10](../../_features/_completed/GB10-jump-leaks-formatted-hole-buffer.md)・[GB83](../../_features/GB83-guide-denies-early-return-and-let-patterns.md)・[GC40](../../_features/_completed/GC40-counted-loop-rejected-in-computation-body.md) |
| 所有値を解放する時点と順序 | [GA71](../../_features/_completed/GA71-simplifier-pipe-block-copies-borrowed-place.md)・[GB27](../../_features/GB27-tail-jump-forwarded-parameter-drop-order.md)・[GB33](../../_features/_completed/GB33-simplifier-drop-order-when-a-later-argument-jumps.md)・[GB34](../../_features/_completed/GB34-simplifier-keeps-tail-call-kinds.md)・[GB46](../../_features/_completed/GB46-private-case-hides-own-active-pattern.md)・[GB84](../../_features/_completed/GB84-simplify-keep-value-when-place-replaces-it.md)・[GB85](../../_features/_completed/GB85-simplify-preserve-explicit-ref-temporary-lifetime.md)・[GB91](../../_features/_completed/GB91-drop-order-spec-and-implementation-mismatches.md)・[GC07](../../_features/GC07-language-reference-contradictions.md)・[GC57](../../_features/_completed/GC57-unreachable-move-gives-away-live-slot.md)・[GD35](../../_features/GD35-semicolon-discard-rejected-in-do-body.md) |
| 格納場所の再利用と引き継ぎ | [GA98](../../_features/_completed/GA98-arm64-o0-aggregate-argument-layout.md)・[GA99](../../_features/_completed/GA99-tail-call-argument-early-return-clobbers-result.md)・[GB03](../../_features/_completed/GB03-bindgen-narrow-stack-arguments-apple-arm64.md)・[GB27](../../_features/GB27-tail-jump-forwarded-parameter-drop-order.md)・[GB33](../../_features/_completed/GB33-simplifier-drop-order-when-a-later-argument-jumps.md)・[GB85](../../_features/_completed/GB85-simplify-preserve-explicit-ref-temporary-lifetime.md)・[GC32](../../_features/GC32-wasm-more-than-1000-parameters.md)・[GC57](../../_features/_completed/GC57-unreachable-move-gives-away-live-slot.md)・[GC58](../../_features/_completed/GC58-pattern-takes-part-of-meeting-slot.md)・[GC60](../../_features/_completed/GC60-recursive-cell-reused-while-value-is-bound.md)・[GC63](../../_features/_completed/GC63-ensures-body-needs-its-own-scope-for-early-return.md)・[GC64](../../_features/_completed/GC64-recursive-cell-leaf-lost-across-alternatives.md)・[PB54](../PB54-large-aggregates-compile-time.md) |
| クロージャ・部分適用・IO アクション | [GA71](../../_features/_completed/GA71-simplifier-pipe-block-copies-borrowed-place.md)・[GA93](../../_features/_completed/GA93-callback-through-two-wrappers-invalid-ir.md)・[GB31](../../_features/_completed/GB31-inlined-checked-body-caught-by-caller-try.md)・[GB33](../../_features/_completed/GB33-simplifier-drop-order-when-a-later-argument-jumps.md)・[GB45](../../_features/_completed/GB45-maybe-result-blocks-keep-arc-owners-and-drop-time.md)・[GB85](../../_features/_completed/GB85-simplify-preserve-explicit-ref-temporary-lifetime.md)・[GB91](../../_features/_completed/GB91-drop-order-spec-and-implementation-mismatches.md)・[GC07](../../_features/GC07-language-reference-contradictions.md)・[GC62](../../_features/_completed/GC62-let-rec-direct-call-sees-slice-writes-to-captured-array.md)・[GD43](../../_features/_completed/GD43-pipe-stage-checked-like-a-direct-call.md) |
| 参照カウント、Drop、トラップの隔離 | [GA76](../../_features/_completed/GA76-simplifier-unsubstituted-inlined-parameter-panics.md)・[GA94](../../_features/_completed/GA94-let-else-jump-in-value-block-invalid-ir.md)・[GB31](../../_features/_completed/GB31-inlined-checked-body-caught-by-caller-try.md)・[GB33](../../_features/_completed/GB33-simplifier-drop-order-when-a-later-argument-jumps.md)・[GB34](../../_features/_completed/GB34-simplifier-keeps-tail-call-kinds.md)・[GB84](../../_features/_completed/GB84-simplify-keep-value-when-place-replaces-it.md)・[GB85](../../_features/_completed/GB85-simplify-preserve-explicit-ref-temporary-lifetime.md)・[GB91](../../_features/_completed/GB91-drop-order-spec-and-implementation-mismatches.md)・[GC59](../../_features/_completed/GC59-for-source-dropped-before-body-locals-on-return.md)・[PB54](../PB54-large-aggregates-compile-time.md) |
| 標準コンテナへの所有値の出し入れ | [GB63](../../_features/_completed/GB63-pattern-view-of-owned-function-rejected.md)・[GB64](../../_features/_completed/GB64-consuming-list-arm-rejects-owned-functions.md)・[GB81](../../_features/GB81-vec-append-order-contradicts-argument-rule.md) |
| 境界検査の除去（変数とループの範囲） | [GA62](../../_features/_completed/GA62-ranges-flow-cfg-soundness.md)・[GA68](../../_features/_completed/GA68-ranges-flow-facts-after-own-assignment.md) |
| 関数の入口の範囲の事実と引数の属性 | [GA91](../../_features/_completed/GA91-let-rec-group-entry-facts.md)・[GC07](../../_features/GC07-language-reference-contradictions.md) |
| 型付き AST の簡約 | [GA71](../../_features/_completed/GA71-simplifier-pipe-block-copies-borrowed-place.md)・[GA76](../../_features/_completed/GA76-simplifier-unsubstituted-inlined-parameter-panics.md)・[GA96](../../_features/GA96-exponential-simplify-time-nested-over-application.md)・[GB31](../../_features/_completed/GB31-inlined-checked-body-caught-by-caller-try.md)・[GB33](../../_features/_completed/GB33-simplifier-drop-order-when-a-later-argument-jumps.md)・[GB34](../../_features/_completed/GB34-simplifier-keeps-tail-call-kinds.md)・[GB84](../../_features/_completed/GB84-simplify-keep-value-when-place-replaces-it.md)・[GB87](../../_features/_completed/GB87-simplify-borrowed-callback-copy-dangles.md) |
| ループの融合（配列とパイプライン） | [GA90](../../_features/_completed/GA90-fusion-ignores-casts-in-indexes-lengths-and-arguments.md)・[GA92](../../_features/_completed/GA92-fusion-misreads-reference-elements.md)・[GB18](../../_features/_completed/GB18-fusion-pipe-argument-order-and-nested-drops.md)・[GB86](../../_features/_completed/GB86-fusion-delays-drops-of-callee-locals.md)・[GB88](../../_features/_completed/GB88-fusion-panics-on-new-element-type-and-lost-binding.md)・[GB89](../../_features/_completed/GB89-fusion-loses-negative-length-and-heap-limit-traps.md)・[GB90](../../_features/_completed/GB90-no-trap-accepts-negative-vec-capacity.md)・[GC26](../../_features/_completed/GC26-fusion-replaces-borrowed-or-late-array-length-by-its-count.md)・[GD68](../../_features/_completed/GD68-fusion-moves-loop-header-pushes-past-exits.md) |
| コンパイル時評価と実行時の値の一致 | [GA65](../../_features/_completed/GA65-const-machine-fill-return-and-utf8-mask.md)・[GC24](../../_features/_completed/GC24-type-level-const-comparisons-evaluated-at-64-bits.md)・[GC33](../../_features/_completed/GC33-type-level-constant-expressions-rejected.md)・[GC50](../../_features/GC50-const-rejects-char-ascii-and-fixed-float-casts.md)・[GC66](../../_features/_completed/GC66-const-def-nested-vec-push-skips-nesting-limit.md)・[GD39](../../_features/_completed/GD39-bare-return-operand-and-interpolation-b-hole.md)・[PB53](../PB53-const-eval-quadratic-element-assignment.md) |
| 契約の証明と検査（tsuzuri prove） | [GA66](../../_features/_completed/GA66-prove-smt-contract-div-and-pattern-bind.md)・[GB05](../../_features/_completed/GB05-prove-ignores-traps-in-user-drop.md)・[GB06](../../_features/_completed/GB06-prove-skips-generic-and-active-pattern-contracts.md)・[GC97](../../_features/_completed/GC97-contract-tests-early-return.md)・[GD03](../../_features/_completed/GD03-prove-pipes-tuple-equality-pattern-parameters.md)・[GD09](../../_features/GD09-prove-counterexample-values-and-precondition-traps.md)・[GD10](../../_features/GD10-prove-inlining-work-limit.md)・[GD39](../../_features/_completed/GD39-bare-return-operand-and-interpolation-b-hole.md)・[GD44](../../_features/_completed/GD44-tuple-assign-position-and-internal-names-in-diagnostics.md) |
| 末尾呼び出しとスタック消費 | [GC07](../../_features/GC07-language-reference-contradictions.md)・[GD04](../../_features/GD04-mutual-tail-calls-lose-the-guarantee-and-overflow-the-stack.md) |
| コンパイル時間とメモリの増え方 | [PR85](../PR85-drop-code-inlined-per-site.md)・[PR86](PR86-type-walks-without-memo.md)・[PR87](PR87-borrow-checker-duplicate-loans.md)・[PR88](../PR88-interpolation-many-holes-compile-time.md)・[PR91](../PR91-fusion-analysis-cost-and-cap.md)・[PR92](../PR92-quadratic-in-statements.md) |
| 字句解析・構文解析・fmt・fix | [GC38](../../_features/_completed/GC38-fmt-refuses-accepted-layouts.md)・[GC39](../../_features/_completed/GC39-fix-certain-edits-punned-field-and-renamed-builtin.md)・[GC51](../../_features/GC51-fmt-prefix-operator-in-parentheses.md)・[GD51](../../_features/_completed/GD51-multiline-application-and-let-block-layouts.md)・[GD54](../../_features/GD54-let-if-else-owner.md)・[PR81](../PR81-fmt-quadratic-in-line-length.md)・[PR94](../PR94-exponential-parenthesized-type-arguments.md) |
| match の網羅性と分岐の選択 | [GA67](../../_features/_completed/GA67-exhaustiveness-long-bytestring-signature.md)・[GA80](../../_features/_completed/GA80-parenthesized-pattern-nested-negative-literal.md)・[GC07](../../_features/GC07-language-reference-contradictions.md)・[GC27](../../_features/_completed/GC27-function-guard-condition-read-as-pattern.md)・[GC47](../../_features/GC47-missing-unreachable-warning-anonymous-union-bigint.md)・[GD58](../../_features/_completed/GD58-bigint-wide-literals-type-alias-and-patterns.md) |
| レコードと共用体のメモリ配置 | なし |
| 型推論・匿名共用体・型クラス・dyn | [GB47](../../_features/_completed/GB47-instance-overlap-budget-counts-disjoint-heads.md)・[GB66](../../_features/GB66-pure-function-type-nested-lambda-rejected.md) |
| deriving と組み込みの Eq・Ord・Hash | [GB53](../../_features/GB53-nan-inside-keys-breaks-library-orders.md)・[GB67](../../_features/GB67-tensor-set-functions-merge-elements-with-nan.md)・[GC07](../../_features/GC07-language-reference-contradictions.md)・[PR96](../PR96-derived-order-and-display-quadratic-in-depth.md) |
| 総称関数の特殊化 | [GB65](../../_features/_completed/GB65-marker-constraints-not-entailed-structurally.md) |
| 評価順序とコンピュテーション式 | [GB16](../../_features/_completed/GB16-optional-index-of-temporary-rejected.md)・[GD38](../../_features/_completed/GD38-implicit-computation-body-builder-selection.md) |
| 利用者定義ビルダーのコンピュテーション式 | [GC07](../../_features/GC07-language-reference-contradictions.md)・[GD25](../../_features/_completed/GD25-while-let-in-builder-recurses-instead-of-while.md)・[GD34](../../_features/GD34-punned-literal-of-record-named-like-builder.md) |
| Cranelift と wasm の高速バックエンド | [GA98](../../_features/_completed/GA98-arm64-o0-aggregate-argument-layout.md)・[GC06](../../_features/GC06-default-o0-backend-documents.md)・[GC07](../../_features/GC07-language-reference-contradictions.md)・[GC25](../../_features/GC25-fast-backend-tzroutine-stack-bound.md)・[GC45](../../_features/GC45-fast-wasm-select-large-phi.md) |
| LLVM に渡す属性とメタデータ | [GB32](../../_features/_completed/GB32-nocapture-exclusive-slice-elements.md)・[GB54](../../_features/_completed/GB54-effects-callbacks-in-exclusive-slices.md)・[GB82](../../_features/GB82-checksum-runtime-functions-declared-readonly.md) |
| ビルドオプションの組み合わせ | [GC04](../../_features/GC04-macos-thin-lto-debug-info-lost.md)・[GC05](../../_features/GC05-macos-lld-thinlto-cache-flag.md)・[GC17](../../_features/GC17-freestanding-object-refers-to-memset-pattern16-and-bzero.md)・[GC70](../../_features/GC70-freestanding-x86-64-rounding-calls-libm.md) |
| SIMD 値、一括処理、@cpu の版 | [GB39](../../_features/_completed/GB39-mask8x32-crosses-cpu-version-boundary.md)・[GB55](../../_features/GB55-cpu-functions-accepted-by-check-fail-to-build.md) |
| GPU カーネル（WGSL・SPIR-V） | [GB99](../../_features/GB99-gpu-relaxed-nonfinite-constant-invalid-wgsl.md)・[GC01](../../_features/GC01-gpu-accepted-kernels-without-valid-wgsl-or-spirv.md)・[GC12](../../_features/GC12-gpu-reduce-operand-order-undocumented.md) |
| tzroutine のスタック上限と中断の検査 | [GB07](../../_features/_completed/GB07-tzroutine-stack-bound-undercounts-aggregate-spills.md)・[GB08](../../_features/_completed/GB08-net-read-frame-jumps-over-tzroutine-stack-guard.md)・[GB09](../../_features/_completed/GB09-tzroutine-stack-bound-ignores-llvm-inlining.md)・[GB21](../../_features/GB21-recursion-through-data-has-no-preemption-check.md)・[GB28](../../_features/GB28-main-stack-overflow-without-report.md) |
| WebAssembly とネイティブのヒープ | [GC07](../../_features/GC07-language-reference-contradictions.md)・[GC23](../../_features/_completed/GC23-wasm-heap-grows-every-round.md)・[PR78](../PR78-wasm-heap-linear-free-list-scans.md)・[PR82](../PR82-wasm-realloc-returns-surplus-when-shrinking.md) |
| C ABI とホスト言語向けバインディング | [GD56](../../_features/_completed/GD56-header-callback-types-panic.md)・[GD57](../../_features/_completed/GD57-export-replaces-runtime-helper.md)・[GD60](../../_features/GD60-python-bindings-names-and-views.md)・[GD61](../../_features/GD61-bool-view-gap-bytes.md) |
| WebAssembly 向けの生成コードと接続コード | [GC07](../../_features/GC07-language-reference-contradictions.md)・[GD74](../../_features/GD74-wasm-memcmp-undefined-for-wide-comparisons.md)・[GD75](../../_features/GD75-wasm-js-hosts-use-stale-instances-and-views.md) |
| Objective-C と COM の相互運用 | [GD26](../../_features/_completed/GD26-com-clone-cast-of-temporary-panics.md)・[GD27](../../_features/_completed/GD27-objc-block-state-lost-in-parallel-emission.md)・[GD28](../../_features/_completed/GD28-pin-callbacks-called-from-objc-release.md)・[GD30](../../_features/GD30-inherited-foreign-members-in-top-level-code.md)・[GD31](../../_features/_completed/GD31-effect-summary-limit-counts-whole-program.md)・[GD32](../../_features/GD32-bindgen-objc-system-headers.md)・[GD36](../../_features/GD36-com-object-iid-out-pointer-and-uncounted-buffer.md) |
| ホストへ戻るトラップと境界 | [GC80](../../_features/_completed/GC80-trap-return-stale-tracked-entry-double-free.md)・[GC81](../../_features/_completed/GC81-shared-libraries-share-tsuzuri-alloc.md)・[GC87](../../_features/GC87-file-close-hangs-after-trapped-read.md)・[GC91](../../_features/GC91-trap-kind-table-lists-18-of-20.md) |
| `.winmd` からのバインディング生成 | [GC68](../../_features/GC68-bindgen-prune-deletes-other-generated-modules.md)・[GC69](../../_features/GC69-winmd-shared-count-drops-length.md)・[GC73](../../_features/GC73-winmd-unchecked-limits-break-generated-module.md)・[GC74](../../_features/GC74-winmd-architecture-variants-take-the-name.md)・[GC75](../../_features/GC75-winmd-decodes-unused-attributes.md)・[GC76](../../_features/GC76-winmd-name-collisions-renamed-silently.md)・[GD29](../../_features/_completed/GD29-windows-extern-collides-with-runtime-declarations.md)・[GD37](../../_features/GD37-bindgen-std-type-name-shadow.md) |
| 整数演算、bigint、整数の表示と解析 | [GA87](../../_features/GA87-checked-lcm-i128-fast-backend-e2002.md)・[GC06](../../_features/GC06-default-o0-backend-documents.md)・[GD58](../../_features/_completed/GD58-bigint-wide-literals-type-alias-and-patterns.md) |
| 浮動小数点数・10 進数・固定小数点数・有理数 | [GB35](../../_features/_completed/GB35-floor-div-and-ieee-remainder-wrong-integer-quotient.md)・[GB49](../../_features/GB49-elementary-functions-exceed-one-ulp.md)・[GB50](../../_features/GB50-complex-functions-nan-from-intermediate-overflow.md)・[GC07](../../_features/GC07-language-reference-contradictions.md)・[GD66](../../_features/_completed/GD66-rational-parse-stack-buffer-overflow.md)・[GD71](../../_features/_completed/GD71-rational-approximate-and-zero-plus-min.md)・[GD73](../../_features/GD73-fixed-rounding-overflow-unreported.md)・[GD77](../../_features/GD77-fixed-rational-parse-exponent-remainder.md) |
| Tensor のビューと添字計算 | [GB56](../../_features/GB56-tensor-digitize-decreasing-bins-right-flag.md)・[GB57](../../_features/GB57-tensor-quantile-positions-and-interpolation.md)・[GB68](../../_features/GB68-tensor-correlate-same-shorter-left-window.md)・[GB69](../../_features/GB69-tensor-stack-cov-arange-edge-arguments.md)・[GD45](../../_features/GD45-linalg-edge-values.md)・[PR76](../PR76-tensor-parallel-broadcast-row-kernels.md) |
| 線形代数（Linalg・Blas・Lapack） | [GB40](../../_features/_completed/GB40-linalg-pivot-tolerance-false-singular.md)・[GB41](../../_features/_completed/GB41-svd-rotation-threshold-never-settles.md)・[GB42](../../_features/_completed/GB42-cholesky-solve-batched-factor-vector-rhs.md)・[GB43](../../_features/_completed/GB43-einsum-ellipsis-different-ranks-trap.md)・[GD40](../../_features/_completed/GD40-eig-scale-invariance.md)・[GD41](../../_features/_completed/GD41-eig-shared-blocks-and-shift-stalls.md)・[GD45](../../_features/GD45-linalg-edge-values.md)・[PR93](../PR93-einsum-path-cheapest-tree.md) |
| FFT と多項式 | [GB41](../../_features/_completed/GB41-svd-rotation-threshold-never-settles.md)・[GD50](../../_features/_completed/GD50-polynomial-roots-balance-companion-matrix.md)・[GD52](../../_features/GD52-fft-real-transforms-empty-axes.md)・[GD53](../../_features/GD53-polynomial-fit-column-lengths-and-least-norm.md)・[GD55](../../_features/GD55-fft-huge-plan-length-and-real-transform-overflow.md) |
| 順序付きコレクション（Map・Set・優先度付きキュー） | [GB52](../../_features/GB52-std-functions-reject-function-and-reference-elements.md)・[GB53](../../_features/GB53-nan-inside-keys-breaks-library-orders.md)・[GC07](../../_features/GC07-language-reference-contradictions.md)・[GC30](../../_features/GC30-parallel-fold-partial-combine-trap-contract.md) |
| HashMap・HashSet・SyncMap | [GB52](../../_features/GB52-std-functions-reject-function-and-reference-elements.md)・[GC07](../../_features/GC07-language-reference-contradictions.md)・[GC31](../../_features/_completed/GC31-new-fixed-array-reports-e1005.md)・[PB54](../PB54-large-aggregates-compile-time.md) |
| Vec・SmallVec・Arena・固定長配列 | [GB14](../../_features/_completed/GB14-move-of-shared-reference-holder-rejected-while-reborrowed.md)・[GB52](../../_features/GB52-std-functions-reject-function-and-reference-elements.md)・[GC07](../../_features/GC07-language-reference-contradictions.md)・[GC18](../../_features/_completed/GC18-thinlto-unify-equal-struct-layouts.md)・[PR79](../PR79-vec-bulk-growth-takes-needed-capacity.md)・[PR80](../PR80-assign-back-lends-slot-and-smallvec-complexity.md) |
| 配列、リスト、Vec、反復子の API | [GB52](../../_features/GB52-std-functions-reject-function-and-reference-elements.md)・[GB53](../../_features/GB53-nan-inside-keys-breaks-library-orders.md)・[GC07](../../_features/GC07-language-reference-contradictions.md)・[GC49](../../_features/GC49-iter-lines-keep-final-carriage-return.md)・[GC67](../../_features/_completed/GC67-std-lambda-ownership-errors-without-call-site.md) |
| 反復子と遅延シーケンス（Iter・Seq） | [GC42](../../_features/_completed/GC42-declared-capture-constraint-not-checked-at-calls.md)・[GC77](../../_features/_completed/GC77-captured-seq-closure-clone-calls-null.md)・[GC79](../../_features/_completed/GC79-seq-hidden-state-capture-check.md)・[PR83](PR83-iter-unfold-clones-step-closure.md) |
| 正規表現（Regex）と Unicode の表 | [GD17](../../_features/_completed/GD17-regex-nullable-loop-priority.md)・[PR84](../PR84-regex-counted-empty-body-compile-time.md)・[PR89](../PR89-regex-captures-cost-behind-match.md)・[PR90](../PR90-regex-find-all-quadratic-docs.md) |
| 文字列の内部表現と操作 | [GA78](../../_features/_completed/GA78-const-utf8string-of-str-lone-surrogate.md)・[GA81](../../_features/_completed/GA81-compound-assignment-to-let-mut-record-field.md)・[GC07](../../_features/GC07-language-reference-contradictions.md)・[GD59](../../_features/GD59-debug-info-lost-with-trap-info-in-wrappers.md)・[GD67](../../_features/_completed/GD67-string-views-read-text-after-its-owner-is-freed.md) |
| バイト列、UTF-8、Unicode、チェックサム | [GC72](../../_features/GC72-format-parse-fill-characters-in-specification.md) |
| JSON・CBOR・テンソルファイルの読み書き | [GB92](../../_features/GB92-packed-record-derived-decode-range-check.md)・[GB93](../../_features/GB93-tsv-empty-first-field-dropped.md)・[GB94](../../_features/GB94-tensor-codec-malformed-input-checks.md)・[GC08](../../_features/GC08-decoders-report-later-error-before-duplicate-key.md)・[GC09](../../_features/GC09-streaming-json-decode-misreads-user-error-offset.md)・[GC10](../../_features/GC10-json-put-raw-ignores-depth-limit.md) |
| チャンネルと select の実行時処理 | [GA62](../../_features/_completed/GA62-ranges-flow-cfg-soundness.md)・[GB38](../../_features/_completed/GB38-wasm-threads-false-deadlock-help-rule.md)・[GC18](../../_features/_completed/GC18-thinlto-unify-equal-struct-layouts.md)・[GC29](../../_features/GC29-select-first-choice-of-new-tzroutines-is-not-random.md)・[GC48](../../_features/GC48-timer-stop-discards-values-sent-by-the-program.md) |
| ロックと同期の型 | [GB36](../../_features/_completed/GB36-trap-boundary-restores-caller-thread-state.md)・[GB37](../../_features/_completed/GB37-false-deadlock-while-host-thread-will-wake.md)・[GB51](../../_features/GB51-idle-host-thread-silences-deadlock-report.md)・[GC28](../../_features/GC28-rwmutex-readers-starve-under-continuous-writers.md)・[GD47](../../_features/GD47-callback-results-through-patterns-rejected.md) |
| tzroutine のスケジューラーとタイマー | [GC19](../../_features/_completed/GC19-wake-an-idle-processor-after-handoff-and-yield.md)・[GC20](../../_features/_completed/GC20-refresh-running-record-after-blocking-call.md)・[GC21](../../_features/_completed/GC21-preempt-loops-of-bulk-copies-and-fills.md)・[GC22](../../_features/_completed/GC22-keep-readiness-for-every-waiter-of-a-socket.md) |
| 標準ライブラリの並行処理 | [GB04](../../_features/_completed/GB04-seq-callback-missing-from-concurrency-callgraph.md)・[GB19](../../_features/_completed/GB19-pure-def-callback-hidden-by-purity-cast.md)・[GB20](../../_features/GB20-context-done-outlives-last-handle.md) |
| 乱数・パス・アドレス・書式指定 | [GC07](../../_features/GC07-language-reference-contradictions.md)・[GC65](../../_features/GC65-random-binomial-small-p-and-btpe-acceptance.md)・[GC71](../../_features/GC71-random-uniform-high-and-extreme-parameters.md) |
| バッファ付き入出力・ファイル・プロセス・ソケット | [GB95](../../_features/GB95-io-try-functions-report-earlier-stdio-error.md)・[GB96](../../_features/GB96-bufio-read-line-resumed-after-error.md)・[GB97](../../_features/GB97-bufio-file-reads-above-1gib.md)・[GB98](../../_features/GB98-io-gets-then-file-stdin-loses-buffered-bytes.md)・[GC11](../../_features/GC11-wasi-env-var-nul-and-pre-1970-mtime.md)・[GC98](../../_features/_completed/GC98-process-run-overlap-sigpipe-and-inherited-pipe.md)・[GC99](../../_features/_completed/GC99-file-write-to-broken-pipe-ends-process-by-sigpipe.md)・[GD01](../../_features/_completed/GD01-concurrent-io-gets-mixes-lines-over-1025-bytes.md)・[GD02](../../_features/_completed/GD02-closed-std-descriptor-reused-by-opened-file.md) |
| ソケット通信とアドレスの解析 | [GB44](../../_features/_completed/GB44-net-accept-unix-drops-closed-client-on-macos.md)・[GB58](../../_features/GB58-net-wasm-close-wakes-read-and-write.md)・[GB70](../../_features/GB70-netpoller-retry-after-descriptor-exhaustion.md)・[GB71](../../_features/GB71-net-reuse-port-macos-documentation.md)・[GB72](../../_features/GB72-net-wasm-keepalive-and-unix-socket-results.md) |
| プログラム引数・ディレクトリ・アプリのバンドル | [GC02](../../_features/GC02-app-bundle-publication-deletes-or-refuses-existing-output.md)・[GC03](../../_features/GC03-plist-date-with-multibyte-character-panics.md)・[GC07](../../_features/GC07-language-reference-contradictions.md)・[GC13](../../_features/GC13-app-bundle-resource-checks-late-and-link-chain-escape.md)・[GC14](../../_features/GC14-plist-deep-data-lines-differ-from-plutil.md)・[GC15](../../_features/GC15-os-interrupted-reaches-the-caller.md)・[GC16](../../_features/GC16-windows-dir-ls-of-a-drive-lists-its-root.md) |
| 差分解析・ビルドキャッシュ・IR の分割と統合 | [GD18](../../_features/_completed/GD18-resident-body-edit-panics-or-misses-e1013.md)・[GD19](../../_features/_completed/GD19-resident-knowledge-graph-loses-tests.md)・[GD33](../../_features/GD33-build-cache-keeps-stale-link-library.md) |
| パッケージの版の解決・.tzlib・api-diff | [GC07](../../_features/GC07-language-reference-contradictions.md)・[GC41](../../_features/_completed/GC41-api-diff-active-pattern-payloads.md) |
| リファレンスの記述とコード例 | [GB73](../../_features/GB73-explain-pages-describe-removed-editions.md)・[GB74](../../_features/GB74-reference-names-missing-from-std.md)・[GB75](../../_features/GB75-lone-surrogate-trap-kind.md)・[GB76](../../_features/GB76-interpolated-ref-and-nullary-call-documents.md)・[PR77](PR77-pipeline-last-use-copies.md) |
| 影響テストの選別・権限の監査・知識グラフ | [GC07](../../_features/GC07-language-reference-contradictions.md)・[GC82](../../_features/_completed/GC82-affected-tests-ignore-const-type-manifest-changes.md)・[GC88](../../_features/_completed/GC88-kg-missing-implicit-call-edges.md)・[GC93](../../_features/GC93-audit-unclassified-gpu-and-main-thread-builtins.md)・[GC94](../../_features/GC94-kg-queries-stop-at-std-without-note.md) |
| 言語サーバーのリネーム・修正・定義ジャンプ | [GB61](../../_features/_completed/GB61-lsp-rename-misses-uses.md)・[GB62](../../_features/_completed/GB62-type-annotation-in-do-body-has-no-reference.md)・[GB78](../../_features/GB78-lsp-rename-across-path-dependents.md)・[GB79](../../_features/GB79-lsp-definition-of-generated-locals.md)・[GB80](../../_features/GB80-lsp-rename-edits-tzlib-cache.md) |
| テスト・カバレッジ・プロファイル・ベンチマーク | [GB22](../../_features/GB22-overflow-report-and-coverage-skip-instance-methods.md)・[GB23](../../_features/GB23-bench-hoists-work-out-of-measured-loop.md)・[GB24](../../_features/GB24-coverage-counts-lines-after-early-exit.md)・[GB29](../../_features/GB29-test-runner-cache-key-misses-link-attribute-names.md)・[GB30](../../_features/GB30-property-counterexample-lost-while-shrinking.md) |
| REPL・script・find・doc | [GC83](../../_features/_completed/GC83-repl-merge-replaces-wrong-items.md)・[GC89](../../_features/_completed/GC89-layout-block-span-and-repl-statement-boundaries.md)・[GC90](../../_features/_completed/GC90-trap-position-prefix-match.md)・[GC92](../../_features/GC92-find-skips-dyn-hkt-and-computed-lengths.md)・[GC95](../../_features/GC95-repl-output-lost-on-trap.md)・[GC96](../../_features/GC96-repl-display-name-captured.md) |
| 知識グラフの図（kg diagram） | [GB59](../../_features/_completed/GB59-diagram-types-escape-region-braces.md)・[GB60](../../_features/_completed/GB60-diagram-ownership-false-transitions-and-lost-events.md)・[GB77](../../_features/GB77-diagram-missing-transitions-effect-colors-packed-layout.md) |
| MCP サーバー（tsuzuri mcp） | [GC43](../../_features/_completed/GC43-mcp-tz-check-ignores-capabilities.md)・[GC44](../../_features/_completed/GC44-mcp-root-removed-from-wrong-paths.md)・[GC52](../../_features/GC52-mcp-server-writes-package-store.md)・[GC53](../../_features/GC53-mcp-text-limits-differ-from-schema.md)・[GC54](../../_features/GC54-mcp-follows-link-swapped-after-check.md) |

次のチケットの不具合は、領域の調査の後、ほかの不具合の起票・修正の試行・レビューのときに見つけ、プログラムの実行で再現しました: [GD05](../../_features/_completed/GD05-simplify-inlined-lambda-copies.md)・[GD06](../../_features/_completed/GD06-dyn-partial-application-order.md)・[GD07](../../_features/GD07-link-c-source-stale-binary.md)・[GD08](../../_features/GD08-f16-mean-and-variance-of-many-elements.md)・[GD11](../../_features/GD11-exclusive-reference-in-tuple-parameter.md)・[GD12](../../_features/GD12-rename-union-named-like-module.md)・[GD13](../../_features/GD13-jump-drops-waiting-argument-first.md)・[GD14](../../_features/_completed/GD14-fused-output-allocated-before-producer-traps.md)・[GD15](../../_features/GD15-accept-flood-test-counts-refused-connections.md)・[GD16](../../_features/GD16-help-test-options-and-stale-limits-in-documents.md)・[GD46](../../_features/GD46-clock-loop-has-no-preemption-check.md)・[GD48](../../_features/_completed/GD48-reject-writes-through-shared-references.md)・[GD72](../../_features/_completed/GD72-index-assignment-moves-or-misreads-exclusive-reference.md)・[GD76](../../_features/GD76-size-levels-ignored-by-clang-23-for-ir-input.md)・[GD78](../../_features/GD78-derived-union-instance-moves-borrow-carrying-payload.md)・[GD79](../../_features/GD79-type-level-comparison-operand-sort.md)・[PR97](PR97-nested-or-patterns-exponential-ownership-check.md)。

## 2. 所有権と借用の検査

### 関数内の借用検査

- **調べたコード**: `src/ownership.rs`、`src/ownership/checker_body.rs`、`src/ownership_control.rs`、`src/copies.rs`、`src/check/checker_expr.rs`、`src/llvm_simplify.rs`
- **確かめた性質**: 受理されたプログラムは、解放済み、move 済み、または借用と競合して変更されたメモリを使ってはいけません。借用は最後の使用で終わり、仕様が認めるプログラムは受理される必要があります。
- **方法**: 借用検査の規則を Lean 4 に書き写し、仕様だけから書いた参照意味論と比べました。35 種の文を 2〜4 個並べた 4,264,680 本と比較演算子の 12,250 本を列挙し、うち 104,580 本で実物の受理・拒否と照合しました。広い語彙の 568,721 本（多くは参照意味論が危険と判定したもの）は、実物の判定を直接比べました。一時値の寿命は 18,723 本を、既定（-O3）、簡約器を止めた設定、--backend fast で照合しました。値は 2,120 本、5,438 本、1,099 本を、解放の誤りを記録するヒープと AddressSanitizer で確認しました。
- **すべての入力について証明したこと**:
  - 現在の実装ではなく、合流と代入で論理積を取るように直した規則では、「結果が借用を持たない」と判定した関数の結果は、モデルの全プログラムで借用を持ちません。
  - モデル化した関数本体では、末尾の式とすべての return を調べて「借用を持たない」と判定すれば、どの実行の結果も借用を持ちません。
  - 移す式が自身の一時値を登録せず（現在の簡約器はこの条件を調べません）、変数名も衝突しなければ、モデル化した簡約規則の 1 回の適用は、値、作成と解放の記録、メモリ安全性を変えません。
- **範囲を限って確かめたこと**: 場所、二段階借用、代入、分岐、ループ、例外、タプル代入の列挙では、危険なプログラムの受理は見つかりませんでした。演算子のオペランドと「結果が借用を持たない」という印は、この結果に含みません。語彙ごとの値の確認では、差は 0 件でした。
- **調べていないこと**:
  - macOS arm64 以外のネイティブ環境
  - 5 文の直線プログラムと、広い語彙と制御構文の 4 文の全列挙（1/10〜2/8 だけ実行）
  - 例外を含む広い語彙の無作為な検査と、checker_body.rs の 5656〜7115 行
  - 関数呼び出しをまたぐ借用、パターンとスライス、並行処理
  - 一時値の寿命のモデルでの、ループ、変更、return、利用者関数の展開

### 関数呼び出しをまたぐ借用

- **調べたコード**: `src/ownership/call_facts.rs`、`src/ownership/checker_body.rs`、`src/ownership.rs`、`src/regions.rs`、`src/ownership_control.rs`、`src/constants.rs`、`src/check/builtins.rs`
- **確かめた性質**: 呼び出した関数が借用を返すとき、格納するとき、コールバックへ渡すときは、呼び出し元の検査がその借用を把握している必要があります。受理されたプログラムが、解放済みの値や借用中に書き換えられた値を読んではなりません。
- **方法**: 関数ごとの事実の計算、格納と結果の規則、コールバックの判定を 12 個の Lean 4 モデルに書き写しました。2 関数のプログラム 28,561 個と呼び出し元 3 種（85,683 件）、深さ 2 までの本体 6,362 個などを列挙し、この 2 組の判定は実コンパイラと全て一致しました。既存テストから集めた 8,559 プログラムとその変異も検査に通しました。誤って受理されたものと、網羅的に作った組で受理されたものは、AddressSanitizer で実行しました（最適化なし（-O0）、一部は -O3）。
- **すべての入力について証明したこと**:
  - 検査が単調で、更新後の事実が毎回の検査結果を覆うなら、収束した事実は任意の深さの呼び出しの動作を覆います。
  - 事実が増えても報告が減らない検査で、使う事実が全ての呼び出しを覆うなら、受理されたプログラムは任意の深さで違反を起こしません。
  - 早期の return がない本体では、借用を返さないと判定されたコールバックは借用を返しません（モデルの構文の範囲）。
  - 参照の選択で候補の借用を省かない修正案の規則では、モデルのどの参照式でも、参照先になりうる場所が漏れません。
- **範囲を限って確かめたこと**: 標準ライブラリのジェネリック関数 561 個を使う 3,498 プログラムに、誤った受理は見つかりませんでした。イテレーターの 9,226 プログラムでは、危険な 6,454 個が全て拒否されました。借用の受け渡し方、文脈、無効化の方法を組み合わせた 13,560 個も、全て拒否されました。
- **調べていないこと**:
  - Linux、Windows、x86-64 のネイティブ環境（実行の記録がない）
  - WebAssembly と Cranelift のバックエンドでの網羅的な実行（個別の再現だけ）
  - モデルの上限を超える本体（例: 5 文以上の本体、5 個以上のラムダ式）
  - 変異テストの 1 系統の残り（23,970 個のうち 1,800 個だけ実行）
  - 関数名の直後にブロックを置く変異（別の構文と解釈され、検査できていない）

### パターン・反復・スライスの借用

- **調べたコード**: `src/control.rs`、`src/ownership_control.rs`、`src/ownership/checker_body.rs`、`src/last_use.rs`、`src/llvm_control.rs`、`src/llvm_frame.rs`、`std/Iter.tz`
- **確かめた性質**: 受理されたプログラムでは、パターンの束縛、反復の要素、スライスが解放済みの値を読まず、所有値は 1 回だけ解放される必要があります。Copy 型の束縛は、元の値から独立した複製でなければなりません。
- **方法**: 束縛がビュー・move・複製のどれになるかの規則と、複製を省く解析（last_use.rs）を Lean 4 に書き写しました。10,765 プログラムを列挙し、判定と -O0 での値を実コンパイラと比べ、配列をヒープに置く形で全て一致しました。さらに 15 系統の生成で 205,049 プログラムを作り、受理された 122,374 個を実行して、仕様から求めた値と比べました。大半は -O0 だけで、一部は既定（-O3）、AddressSanitizer、Cranelift のバックエンド（--backend fast）、WebAssembly でも実行しました。
- **すべての入力について証明したこと**:
  - ビューと重ならない場所への書き込みは、何回続いても、ビューから読める値を変えません（モデル上の定理）。
  - スタックフレーム内の部分を示す情報が値と合っていれば、relocate の後の値はフレームを指しません。
  - その情報が合っていれば、フィールドだけをたどって取り出した値も、relocate の後にフレームを指しません。
  - frame_of_store_place のたどり方なら、定数の添字で取り出した要素も、relocate の後にフレームを指しません。
- **範囲を限って確かめたこと**: 反復中にコレクションを書き換えるプログラム（受理 22,527 個）では、仕様から求めた値との違いは見つかりませんでした。長さ 0〜70 のリストを分解する 480 個と、乱数で作った 22,200 個（受理 7,298 個）でも、違いは 0 件でした。
- **調べていないこと**:
  - macOS arm64 以外のネイティブ環境（Linux、Windows、x86-64）
  - 3 段以上のパターンと、2 段の反復アダプターの全列挙（後者は 76 分割中 10 だけ実行）
  - -O3 での AddressSanitizer と WebAssembly による列挙（不具合の再現と個別の例だけ）
  - スレッドをまたぐビュー、Tensor と Matrix のビュー、match の網羅性検査と決定木
  - 巨大な要素型、32 ビット環境のメモリ不足、--incremental との組み合わせ

### 並行処理での借用と Send・Sync

- **調べたコード**: `src/check.rs`、`src/recursive.rs`、`src/ownership.rs`、`src/ownership/checker_body.rs`、`src/ownership/call_facts.rs`、`src/llvm_facts.rs`
- **確かめた性質**: 受理されたプログラムでは、2 つのスレッドが同期なしに同じメモリを書き換えず、ロックやスコープが貸した借用がコールバックの外に残らないことが必要です。
- **方法**: Send・Sync・捕捉の判定（src/check.rs、src/recursive.rs）を Lean 4 に書き写し、2 つのスレッドから届くメモリの参照意味論と比べました。深さ 3 までの 20,925 型を探索し、深さ 2 の 3,375 判定と、深さ 3 の「可」15,177 件、「不可」15,165 件中の標本 1,500 件を実際の検査器と照合しました。借用の規則は、生成したプログラムの受理と拒否で調べました（2 段の受け渡し 15,876 件、ロックからの持ち出し 7,086 件など）。受理された move のプログラムなどは、-O0 と -O3 の AddressSanitizer でも実行しました。
- **すべての入力について証明したこと**:
  - Send と判定される型の値は、モデルの型文法のどの深さでも、別スレッドへ移した後に競合するメモリを持ちません（再帰型は 5 つの形だけです）。
  - Sync と判定される型の値は、同じ文法のどの深さでも、2 つのスレッドが参照を共有したときに競合するメモリを持ちません。
  - 関数値が捕捉できると判定される型も、どの深さでも競合するメモリを持ちません（借用を持つ値と GPU のハンドルは対象外です）。
- **範囲を限って確かめたこと**: move した値の不正な再使用、Arc や Rc から得た参照の持ち出し、共有された値への書き込みは、生成した範囲ですべて拒否されました。Arc の参照カウントは、1 本のプログラムを 4 通りの構成で実行し、期待どおりの値になりました。
- **調べていないこと**:
  - macOS arm64 以外のホスト、WebAssembly のスレッド、ThreadSanitizer での実行
  - 借用の持ち出しを調べる規則の形式モデル（2 段の受け渡しはまとめて検査しただけ）
  - デッドロック（ロックの順序など）と、深さ 3 の「不可」の残り 13,665 件
  - ロック・チャネル・スケジューラーの内部、GPU のハンドル、Domain.run
  - タスクとセルを共有する dyn 値の複製、Anchor.update からの持ち出し

### 借用検査の広い探索（5 文まで）

- **調べたコード**: `src/ownership/checker_body.rs`、`src/ownership_control.rs`、`src/ownership.rs`
- **確かめた性質**: 受理されたプログラムは、終了した借用や移動済みの値を使ってはなりません。コンテナ、クロージャ、`dyn` に入れた借用や、`Drop` が読む借用でも同じです。
- **方法**: 借用が終わる条件を定めた参照意味論を Lean 4 で書きました。検査器のアルゴリズムは書き写していません。11 種類の語彙から 2〜5 文のプログラムを 6,388,368 本作り、入力 0、1、2 のどれかで違反する 367,813 本を実際の検査器に渡しました。合法なプログラムは標本を選び、2,778 回の呼び出しの値を、最適化なし（-O0）と AddressSanitizer、一部は既定（-O3）でも比べました。手書きの 170 本も試しました。
- **すべての入力について証明したこと**:
  - 参照意味論では、2 つの場所が重なるかどうかは、比べる順序によりません。
  - 参照意味論では、読み取りが共有参照を終わらせることはありません。
  - 参照意味論では、ある参照の再借用を通したアクセスは、その参照を終わらせません。
  - 参照意味論では、再借用の連鎖の外から重なる場所に後で書き込むと、共有参照も排他参照も終わります。
- **範囲を限って確かめたこと**: 検査器に渡した違反プログラムは、全て拒否されました。値を比べた標本では、誤った値、リーク、AddressSanitizer の報告は 0 件でした。拒否された合法なプログラムのうち 224 本は手作業で原因を分類し、別の 31 本（E1014）は判定していません。
- **調べていないこと**:
  - WebAssembly での実行と、macOS arm64 以外の環境
  - 6 種類の語彙の 5 文、`Drop` の 5 文（直線の半分だけ実行）、5 文での一部の制御構造
  - 複数ファイル、利用者定義のクラス、借用を扱う `Index` や `Iterator` の実装
  - リスト・タプル・`Map` 内の借用、`Rc`・ロック、例外、tzroutine（個別の例だけ）
  - 検査器のアルゴリズム自体のモデルと、列挙で本体を作った関数

### 純粋性と効果の属性の検査

- **調べたコード**: `src/pure_rules.rs`、`src/effects.rs`、`src/polymorph/classes.rs`、`std`
- **確かめた性質**: 受理された `pure def` に観測できる効果がないこと。`@no_alloc`、`@no_copy`、`@no_trap`、`@terminates` を付けて受理された関数が、禁止された効果を起こさないこと。
- **方法**: `pure_rules.rs` の走査と `effects.rs` の呼び出しグラフの規則を Lean 4 に書き写し、効果を数える実行モデルと比べました。純粋性は 850,404 本、属性は 302,760 本（いずれも 3 関数以下）を列挙し、判定は実際のコンパイラと 6,496 本と 7,290 本で一致しました。実際のコンパイラでは、呼び出しの 103 形、式の 129 形、演算の 1,029 個、標準ライブラリを呼ぶ 1,404 個の関数を検査しました。受理された関数の一部は、既定の IR を clang の `-O0` と `-O3` でコンパイルし、確保を数えて実行しました。
- **すべての入力について証明したこと**:
  - モデルでは、関数を呼ぶ全ての形を走査する規則（現在の規則とは別）なら、受理されたプログラムは効果を起こしません。
  - モデルでは、直接の呼び出しだけを使うプログラムなら、現在の `pure` の走査で受理されたものは効果を起こしません。
  - モデルでは、保存した関数値の呼び出しを現在の規則で除外しても、確保やトラップなど関数本体が持つ効果は見逃されません。
- **範囲を限って確かめたこと**: `@no_alloc` で受理された標準ライブラリの 699 個と式の 75 形（入力は 1 組ずつ）を実行し、確保は 0 回でした。699 個のうち 113 個は途中でトラップしました。`@no_trap` で受理された演算 720 個は、境界値でトラップしませんでした。
- **調べていないこと**:
  - macOS 以外の環境、WebAssembly、Cranelift、AddressSanitizer での実行
  - `src/pinned_rules.rs`、契約、`@trusted`、`@cpu`、`const def`
  - `@no_copy` と実際のコピー回数の一致
  - `@terminates` で受理された標準ライブラリの関数の停止
  - 標準ライブラリの 216 関数、GPU、OS、通信、JSON などのモジュール、`BigInt` の演算子

### 式の途中からの脱出と一時値の解放

- **調べたコード**: `src/llvm/emitter_expr.rs`、`src/llvm_control.rs`、`src/llvm_display.rs`、`src/llvm_recursive.rs`、`src/llvm_simplify.rs`、`src/call_specialization.rs`
- **確かめた性質**: 式の途中で `return`、`break`、`continue`、例外によって抜けても、評価済みの値は仕様の順序で 1 回だけ解放され、結果と次の周の状態は変わりません。
- **方法**: コード生成器が評価済みの一時値を記録する処理を Lean 4 に書き写し、仕様から書いた規則と比べました。6 ノードまでの全 187,030 式を列挙し、5 ノードまでの式から抽出した 482 本（2,310 回の呼び出し）を -O0 の実物と照合しました。別に、脱出 1 回の 788 本を、-O0、既定（-O3）、簡約器を止めた設定、Cranelift のバックエンド（--backend fast）、WebAssembly（-O0）で実行しました。式を 2 段重ねた 3,954 本は、-O3 と WebAssembly を除いて実行しました。期待値は独自の解釈器で求め、その誤りを直した後は、記録済みの結果と比べ直しました。
- **すべての入力について証明したこと**:
  - 値、ローカルの move、2 引数の呼び出し、入れ子の `let`、脱出からなる式では、一般の経路は脱出時に、残った値だけを仕様の順に解放します。
  - 一般の経路を通らない 2 つの形も、モデル上で一時値の記録を修正すると、モデルのどの式でも同じ性質を満たします。
- **範囲を限って確かめたこと**: 脱出 1 回と 2 段の生成プログラムでは、簡約器による既知の解放順の違いを除き、実物の誤りによる差は出ませんでした。証明した修正案をそのまま実物に入れると、コールバックに move した値の解放が漏れます。モデルの証明だけでは、修正の確認に足りません。
- **調べていないこと**:
  - `finally`、契約、計算式、tzroutine、`dyn`、クラス、`select`、自己末尾呼び出しと脱出の列挙
  - 式を 2 段重ねた組み合わせの残り 3 分の 2 と、2 段での例外・`continue`
  - モデルでのループ、`match`、例外、借用した引数、呼び出し先の中の解放順
  - Linux と Windows での実行、生成プログラムの AddressSanitizer と WebAssembly -O3 での実行
  - 配列の一括処理、構造比較、並列式のコードの確認、1 つの式で 2 回脱出する形の列挙

## 3. 値の解放と領域の再利用

### 所有値を解放する時点と順序

- **調べたコード**: `src/llvm_drop_plan.rs`、`src/llvm_forward.rs`、`src/llvm_simplify.rs`、`src/self_tail.rs`、`src/llvm/emitter_expr.rs`、`src/control.rs`
- **確かめた性質**: 所有値は、どの経路で抜けても 1 回だけ解放されます。`Drop` は仕様の順序で呼ばれ、簡約器は解放の回数と順序を変えません。
- **方法**: 解放計画、格納場所の引き渡し（2 種類）、簡約器の規則を 4 つの Lean 4 モデルに書き写しました。解放計画は 5 文までの全プログラム（5 文で 1,965,200 個）を列挙しました。別に、723 個の乱数シードから 184,566 個のプログラムを生成し、値と解放順を独立した解釈器と比べました。既定の IR を -O0 と -O3 でコンパイルした実行、簡約器を止めた設定、Cranelift のバックエンド（--backend fast）、AddressSanitizer、WebAssembly から、試験ごとに選んで使いました。
- **範囲を限って確かめたこと**: 5 文までの列挙では、到達する move について、解放計画に二重解放も解放漏れもありませんでした。契約、`IO` ブロック、`Rc`・`Arc`・`dyn`、独自の `Drop` を持つ型の乱数試験では、処理系の誤りによる差は出ませんでした。
- **調べていないこと**:
  - Windows と Linux での実行（WebAssembly は一部の乱数試験だけ）
  - 借用を保持する `Drop` 型、`Rc.Weak`、`Mutex` の中身、`Map`・`Arena` などからの move
  - 既知の不具合 5 件を起こす形のプログラム（乱数生成で除外する設定を使用）
  - モデルでの再帰型、文字列、クロージャ、末尾呼び出し、匿名共用体
  - 6 回以上回るループの乱数試験、tzroutine の本体（少数の確認だけ）

### 格納場所の再利用と引き継ぎ

- **調べたコード**: `src/llvm_forward.rs`、`src/llvm_inplace.rs`、`src/llvm_return_slot.rs`、`src/llvm_byvalue.rs`、`src/llvm_frame.rs`、`src/llvm_escape.rs`、`src/llvm_recursive.rs`
- **確かめた性質**: ローカル変数、引数、戻り値、再帰 union のセルの領域を再利用しても、まだ読まれる値は変わらず、各値は仕様の順序で 1 回だけ解放されます。
- **方法**: スロットの引き継ぎ、借用した一時値の寿命、セルの再利用、パターンの選択肢ごとの move 元を、4 つの Lean 4 モデルに書き写しました。引き継ぎは、現在の規則で 1,882,602 個、修正した規則で 1,314,307 個のプログラムを列挙しました（主に 1〜7 ノード）。セルのモデルは、生成した 31,732 関数の IR と照合しました。実物では、2〜3 文の組み合わせ 12,313 本（3 文は抽出）と乱数生成の 18,542 本などを、-O0、既定（-O3）、Cranelift のバックエンド（--backend fast）、WebAssembly、AddressSanitizer から選んで実行しました。
- **すべての入力について証明したこと**:
  - 借用した一時値を直接含む式を簡約の対象から外した規則では、モデルのどのプログラムでも、一時値の寿命と解放順が保たれます。
  - セル再利用の判定を修正した規則では、どの制御フローグラフでも、null への書き込み、上書き後の読み出し、解放漏れが起きません。
  - move 元の判定を修正した規則では、union の形と選択肢の数によらず、move 済みと数えた部分は実際に move されています。
- **範囲を限って確かめたこと**: 引き継ぎを修正した規則では、列挙した全プログラムと、乱数生成の 621,831 個に誤りがありませんでした。現在の実物では、フレームへの配置 26,685 本（未実行の呼び出し 600 回を除く）と、代入先の古い値を使う更新 4,200 本に差が出ませんでした。証明は修正後の規則が対象で、現在の実装には当てはまりません。
- **調べていないこと**:
  - Windows と x86-64 での実行、wasm64 での動作の比較
  - 引き継ぎのモデルでのループ、例外、クロージャ、`Drop` 型（実物の試験だけ）
  - 生成途中の IR でセルの再利用を判定する処理とループの補正の証明（実物の試験だけ）
  - `@packed` レコード、GPU カーネル、大きな値を渡す `Domain.run`
  - 複数の選択肢を持つパターンの組の列挙（結果の記録なし）、3 文の組み合わせの全数

### クロージャ・部分適用・IO アクション

- **調べたコード**: `src/closures.rs`、`src/closures_rec.rs`、`src/llvm_io_direct.rs`、`src/llvm_ce_inline.rs`、`src/call_specialization.rs`、`src/llvm_simplify.rs`、`src/llvm/emitter_expr.rs`
- **確かめた性質**: 関数値は、作った時点の捕捉を保ち、環境は 1 回だけ解放される必要があります。継続の展開、呼び出しの特殊化、IO の直接実行は、値、副作用の順序、トラップ、解放の順序を変えてはいけません。
- **方法**: クロージャ変換、呼び出しの特殊化、継続の展開、IO の直接実行、簡約器の規則を Lean 4 に書き写し、仕様から書いた意味論と比べました。延べ 80,952 本を生成し、受理された 74,571 本で値、副作用の記録、解放などを照合しました（うち 200 本は IR の検証だけです）。関数値は構成子 5 個、継続の展開は大きさ 3、IO は大きさ 4 まで全列挙し、IO のそれより大きい範囲は無作為に選びました。最適化なし（-O0）、既定（-O3）、簡約器を止めた設定、Cranelift のバックエンド（--backend fast）、WebAssembly、AddressSanitizer から、種類ごとに選んで実行しました。
- **すべての入力について証明したこと**:
  - IO の直接実行は、省く引数に副作用がなければ、引数の個数によらず、引数の副作用と渡す捕捉の値を変えません。
  - 捕捉した変数への書き込みをすべて検出できれば、モデル化したローカルな let rec の変換は、手順の長さによらず結果を変えません。
  - 所有者数を読まない Maybe / Result のブロックでは、継続を展開しても、例外の扱いを除いて、副作用とその順序、値は変わりません。
  - 簡約器が展開の対象にする呼び出しでは、展開後の解放順は、貸し出した一時値が 1 個以下のときに限り、文書の順序と一致します。
- **範囲を限って確かめたこと**: 関数値の複製と捕捉の 8,296 本、IO の式の 5,446 本、IO 内の資源の 9,977 本では、期待値との差がありませんでした。Maybe と同じ定義の利用者定義ビルダーの 4,810 本にも差がありませんでしたが、簡約器を通す設定では実行していません。
- **調べていないこと**:
  - Windows、wasm64、tzroutine・Objective-C・COM・dyn メソッドと関数値の組み合わせ
  - Maybe の写し以外の利用者定義ビルダー（and!、while、for、継続の複数回実行）
  - IO 内の try / finally、|?>、パターン付き match! の列挙（手書きの確認だけ）
  - 継続の展開の大きさ 4 以上と、追加の引数が 2 個の呼び出しの全列挙（後者は無作為な抽出だけ）
  - llvm_io.rs の 620〜910 行、fusion_law.rs、llvm_forward.rs など

### 参照カウント、Drop、トラップの隔離

- **調べたコード**: `src/llvm_shared.rs`、`src/llvm_recursive.rs`、`src/llvm_exception.rs`、`src/llvm_control.rs`、`src/llvm/emitter_expr.rs`、`src/domain_rules.rs`、`src/runtime/trap.c`
- **確かめた性質**: 所有する値は、通常の終了、脱出、例外のどの経路でも、仕様の順序で 1 回だけ解放される必要があります。Rc・Arc の値は、強い参照がある間は解放されてはいけません。
- **方法**: 参照カウントのアトミック操作を Lean 4 の状態機械に書き写し、2～3 スレッドの 26 構成と、操作を増やして時間内に終わった 21 構成の全状態を調べました。解放順序は仕様から評価器を書き、無作為に生成した 14,342 本を 2 通りの入力で実物と比べました。値の途中状態と脱出を組み合わせた 14,284 本は、-O0、-O3、Cranelift のバックエンド、WebAssembly で実行しました。Domain.run は 20 通りの成功とトラップを -O0 と -O3 で調べました。tzroutine を使う 3 本は ThreadSanitizer でも実行しました。
- **範囲を限って確かめたこと**: 参照カウントのモデルでは、調べた全状態で二重解放、解放後の読み取り、データ競合、リークが見つかりませんでした。途中状態からの脱出 14,284 本でも、リークと二重解放は 0 件でした。Domain.run の結果は、実行した範囲で仕様と一致しました。
- **調べていないこと**:
  - Windows、Linux、x86-64、wasm64
  - 参照カウントが i64::MAX を超えるときと、ロック保持中のトラップ（ソースを読んだだけ）
  - 3 スレッドの長い操作列の一部と、load buffering を許すメモリモデル
  - Drop を持つ値を入れた Vec・Map・List・Mutex・チャネルの解放順序のモデル化
  - コンピュテーション式、IO、キャンセルされる tzroutine、総称関数、契約の解放順序

### 標準コンテナへの所有値の出し入れ

- **調べたコード**: `std/Vec.tz`、`std/List.tz`、`std/HashMap.tz`、`std/Map.tz`、`std/Arena.tz`、`std/PriorityQueue.tz`、`src/ownership_control.rs`
- **確かめた性質**: コンテナに入れた所有値は、どの操作列でも 1 回だけ解放されます。中身と解放順は要素の大きさや形に左右されず、借用元より長く残るコンテナは拒否されます。
- **方法**: 6 種類のコンテナ（`Vec`、`HashMap`、`Map`、`Arena`、`PriorityQueue`、`List`）の動作を、参照用モデルとして Lean 4 で書きました。長さ 1 から上限（8 バイトの要素で 4〜6）までの全操作列 1,909,313 個を、-O0、既定（-O3）、簡約器を止めた設定、Cranelift のバックエンド（--backend fast）と比べました。ほかの 10 種類の要素は、上限を下げて比べました。別に、20 種類の要素型の 1,366 回の呼び出しと、乱数生成の 3,530 本を、WebAssembly と AddressSanitizer も加えて実行しました。
- **範囲を限って確かめたこと**: 列挙した操作列は、中身、戻り値、解放の記録がモデルと一致しました。要素型ごとの試験は、WebAssembly の既知の問題と打ち切りを除き、経路間で一致しました。乱数生成の 3,530 本も、結果を得た呼び出しに差がありませんが、全経路に共通する誤りは検出できません。借用元より長く残る 54 通りは、すべて拒否されました。
- **調べていないこと**:
  - Linux、Windows、x86-64、wasm64 での実行、4 KiB 以上の要素の -O3
  - `Set`、`HashSet`、`BumpArena` の全体と、`SmallVec` の `Copy` 用の 11 関数以外
  - `Owned.Function` を持つ要素と、通常の関数値の要素
  - コンテナの操作中に、利用者定義の `Eq`、`Ord`、`Hash`、`Drop` で起きるトラップ
  - `Arc`、`Mutex`、チャネルの操作列の列挙と乱数試験、並行処理の実行順の列挙

## 4. 最適化とコンパイル時の計算

### 境界検査の除去（変数とループの範囲）

- **調べたコード**: `src/ranges_flow.rs`、`src/ranges.rs`、`src/llvm_ranges.rs`、`src/llvm/emitter_expr.rs`
- **確かめた性質**: 境界検査を省いた添字は、その地点に届く全ての実行で範囲内であること。整数の範囲から付ける桁あふれなしのフラグ（`nsw`・`nuw`）が、実際の計算と矛盾しないこと。
- **方法**: `ranges.rs` と `ranges_flow.rs` の走査と添字の規則を Lean 4 に書き写し、仕様から書いた 4 ビットのインタープリターと比べました。整数の入力 2 個は -8〜7、配列長は 0〜7、反復は 120 回以下で、654,757 本を列挙しました。モデルは、`@no_trap` の判定と 65,637 本で、生成 IR の境界検査の数と 40,708 本で一致しました。別に、型変換を含む 118,480 本の判定を多倍長整数の計算と比べ、フラグを調べる 12,340 個の関数を、既定の IR を clang の `-O0` と `-O3` でコンパイルして実行しました。
- **すべての入力について証明したこと**:
  - 64 ビットの全ての値で、範囲内の添字に `>>>` や 1 以上の数での `/` を適用した値と、範囲内の値との `&` は範囲内です。
  - 長さが 1 以上なら、`h & (長さ - 1)` は範囲内です。
  - b が 0 以上で b + k が長さ以下なら、b から b + k - 1 までの位置は範囲内で、k 以下の前進は折り返しません。
  - 二分探索の区間の条件は各段で保たれ、中央の位置は範囲内です。
- **範囲を限って確かめたこと**: 添字の式、条件、`for` の境界、`try`、`match` のガードの中に代入がない集合では、範囲内とした判定に反例がありませんでした。型変換の集合に誤った受理はなく、フラグの集合は参照実装と一致しました。
- **調べていないこと**:
  - Linux、Windows、wasm64（実行は macOS arm64 と wasm32）
  - 関数の引数の事実、自己末尾呼び出し、`Parallel`、`select`、tzroutine の本体
  - 3 段以上のループ、3 個以上の可変の添字、レコードや `Vec` などのモデル化
  - 32・64 ビットのフラグ（16 ビットは n が 12 値だけ）と、一部の集合での事実の検査
  - `Simd.load`・`Simd.store` と、範囲計算の量の上限（ソースを読んだだけ）

### 関数の入口の範囲の事実と引数の属性

- **調べたコード**: `src/ranges_entry.rs`、`src/llvm_facts.rs`、`src/llvm/emitter_expr.rs`、`src/llvm_simplify.rs`、`src/ranges_flow.rs`、`src/llvm_control.rs`
- **確かめた性質**: 関数の入口で仮定する値の範囲と配列の長さは、その関数のすべての呼び出しで成り立つ必要があります。引数に付ける noalias と readonly も、受理されるすべての呼び出しで成り立つ必要があります。
- **方法**: 入口の事実の計算と引数の属性の規則を Lean 4 に書き写しました。2～3 個のラムダの相互再帰 7,443 組と、引数 1～4 個の呼び出し 82,740 通りを列挙しました。実物とは事実 17,973 件、受理の判定 7,488 件を比べました。別に乱数で作った 12,424 本（146,127 回の呼び出し）を、-O3 と --backend fast に加え、事実を実行時に検査する設定か -O0 で動かし、設定の間で結果を比べました。
- **すべての入力について証明したこと**:
  - 呼び出しグラフのモデルで、外部からの呼び出しで成り立ち、内部の各呼び出しで保たれる事実は、到達するすべての呼び出しで成り立ちます。
  - 関数が引数をそのまま渡して自分自身を呼ぶとき、その引数の事実は保たれます。
- **範囲を限って確かめたこと**: 借用検査の規則を前提にすると、引数 1～4 個で受理される 14,912 通りの呼び出しに属性の違反はありませんでした。乱数のプログラムの結果は、時間切れの 6,271 回を除き、設定の間で一致しました。別モジュールの変更後のキャッシュの再利用も、8 回の実行で問題がありませんでした。
- **調べていないこと**:
  - 4 個以上のラムダの相互再帰、事実の異なる 2 つの捕捉、符号なし整数の捕捉（モデル）
  - 別パッケージからの呼び出し、--trap-mode return、--freestanding、wasm64
  - 乱数のプログラムの wasm32 での実行。ホストの OS と CPU は報告に記載がない
  - レコードに入れた排他参照と、5 個以上の引数の属性
  - 解析の計算量の上限、長さの仮定、memory 属性の要約（ソースを読んだだけ）

### 型付き AST の簡約

- **調べたコード**: `src/llvm_simplify.rs`、`src/llvm/emitter_expr.rs`、`src/llvm_control.rs`
- **確かめた性質**: 簡約の前後で、式の値、副作用の順序、トラップの種類と順序、解放の回数と順序が変わってはいけません。書き換えの量は、決められた上限で抑えられる必要があります。
- **方法**: 簡約規則とその条件・上限を Lean 4 に書き写し、仕様から書いた評価器で簡約の前後を比べました。小さなプログラム 53,160 本と、1 段大きい範囲の 276,628 本を列挙しました。モデルは、簡約後の AST を 24,180 本、-O1 の実行結果を 23,734 本で実物と照合しました。モデルにない機能を含む無作為な 16,022 本と、値の複製を組み合わせた 17,482 本は、不具合を検査用に修正した版と、簡約器を止めた設定を -O1 で比べました。
- **範囲を限って確かめたこと**: モデルが作る簡約後の AST は、照合した 24,180 本で実物と一致しました。副作用・move・メモリ確保の重複と、変数名の衝突は見つかりませんでした。現在の実物には簡約の前後で差があり、検査用に修正した版では、列挙と生成の範囲に差が残りませんでした。
- **調べていないこと**:
  - macOS arm64 と WebAssembly 以外の環境
  - 再帰、早期 return、while、Rc、スライス、総称関数のモデル化（生成プログラムの実行だけ）
  - 一時値への明示的な借用（ref (f x)）、引数の途中での脱出、保証された末尾呼び出しの維持
  - IO、利用者定義ビルダー、tzroutine、finally、dyn、SIMD、複数ファイルのプログラム
  - 無作為に生成したプログラムの -O3、WebAssembly、AddressSanitizer での実行

### ループの融合（配列とパイプライン）

- **調べたコード**: `src/fusion_law.rs`、`src/effects.rs`、`src/llvm.rs`、`src/llvm_parallel.rs`、`src/parallel_report.rs`、`std/Array.tz`、`std/List.tz`
- **確かめた性質**: 配列を作るループと読むループを 1 つにしても、値、コールバックの順序、トラップの種類と位置、解放の回数と時点が変わらないこと。
- **方法**: 融合の法則を Lean 4 で書き、`fusion_law.rs` の書き換えを書き写しました。11 種類、906,372 本を、7 個（1 種類は 8 個）の入力で、仕様から書いたインタープリターと比べました。標本の約 5,800 回の呼び出しで、モデルの予測は既定（-O3）の結果と、参照の値は簡約器を止めた設定と Cranelift のバックエンド（--backend fast）の結果と一致しました。標準関数のパイプラインは、380,817 本のうち 1,777 本を実行しました。配列、リスト、`Vec`、`Seq`、`Iter` を混ぜた 2,524 本は、設定の間で結果を比べました。
- **すべての入力について証明したこと**:
  - 読む側が出力もトラップも途中の脱出もしなければ、作る側がトラップや `return` をしても、融合の前後で結果は同じです。
  - 読む側が脱出しても、出力もトラップもせず、作る側が必ず値を返し、後続が作る側の状態を読まなければ、結果は同じです。
  - 読む側が出力もトラップもせず、作る側の反復で追加の後に処理がなければ、読む側の `continue` は結果を変えません。
  - 後段のコールバックが出力もトラップもしなければ、2 つの `map` を 1 つにしても、出力とトラップは同じです。
- **範囲を限って確かめたこと**: 実装に不足していた 17 個の条件をモデルで補うと、列挙した範囲で反例は 0 本でした。標準関数だけのパイプラインは、ビルドできた 12,418 回の呼び出しが全て参照と一致しました。`Parallel` は、試した大きさで全ての設定の結果が一致しました。
- **調べていないこと**:
  - Linux、Windows、x86-64（実行は macOS arm64 と wasm32）
  - モデルに無い形（長さの借用、長さの式での代入、`i64` 以外のループ変数など）
  - WebAssembly のヒープ上限の列挙と `--allocator host`
  - コンピュテーション式、利用者の `Seq`・`Iterator`、tzroutine、GPU カーネル
  - 融合の反復回数の上限、コンパイル時間、実行速度

### コンパイル時評価と実行時の値の一致

- **調べたコード**: `src/const_machine.rs`、`src/constants.rs`、`src/const_type_expr.rs`、`src/const_rules.rs`、`src/const_static.rs`
- **確かめた性質**: 定数の値は、同じ const def を実行時に呼んだ結果と一致する必要があります。型の中の定数式も同じ値を持ち、実行時にトラップする計算だけがコンパイル時の診断になる必要があります。
- **方法**: 整数演算（constants.rs）、型の中の定数式（const_type_expr.rs）、評価器のタスクスタック（const_machine.rs）を Lean 4 に書き写しました。大きさ 10 以下の全 805,641 プログラムを列挙し、2,632 個の式と 1,100 プログラムを -O0 と既定（-O3）の実コンパイラと比べ、全てモデルの予測と一致しました。また、988 個の表（272,074 要素）と乱数で作った 3,200 個の const def（受理 2,292 個）などで、定数と実行時の値を比べました。多くは Cranelift のバックエンド（--backend fast）と WebAssembly でも実行しました。
- **すべての入力について証明したこと**:
  - 整数の + と * と ** の値は、128 ビットまでの全ての幅で、2 の補数の計算と一致します。
  - 幅 8・16・32・64・128 の減算、ビット演算、シフト、比較、整数間のキャストは、2 の補数の計算と一致します。
  - 正規形が等しい 2 つの長さの式は、64 ビットの計算では、パラメーターがどの値でも同じ値になります。
  - 型の中の式を先に全て評価する方式が値を返すときは、選ばれた側だけを 64 ビットで評価した値と同じです。
- **範囲を限って確かめたこと**: 整数、浮動小数点数、固定小数点数、有理数、文字列の表では、定数と実行時の値の違いは見つかりませんでした。整数の / と % の値と、/ と % と ** のトラップ条件は、幅 8 の全 131,072 組だけをモデルで列挙し、違いは 0 件でした。
- **調べていないこと**:
  - x86-64 と wasm64（実行したのは macOS arm64 と wasm32 だけ）
  - prove の中、インクリメンタルビルド、言語サーバーでの定数評価
  - 長さの推論と名前解決のモデル（個別の例だけ）、複数モジュールの生成試験
  - モデルでの文字列、浮動小数点数、match、参照、要素への代入、評価の予算
  - 幅 8 より広い / と % のモデル検査、Unicode.* の全入力、packed レコードの全配置

### 契約の証明と検査（tsuzuri prove）

- **調べたコード**: `src/prove.rs`、`src/prove_smt.rs`、`src/contracts.rs`
- **確かめた性質**: proved と表示された関数は、事前条件を満たすどの入力でもトラップせず、事後条件を守る必要があります。反例は実際に起こる入力でなければなりません。
- **方法**: SMT-LIB への変換（src/prove_smt.rs）と、整数・bool・制御構造の意味を Lean 4 に書き写し、幅 4 の 463,284 項（match と Drop を除く）を全 256 入力で調べました。モデルと実物は 3,299 本で照合しました。実際の変換器の出力は、48,857 関数・467,981,152 入力で、既定（-O3）でコンパイルしたプログラムと比べました。prove と z3 の判定は 1,992 関数で総当たりの結果と照合しました。実行時の契約検査は 948 関数を既定（-O3）で調べ、F* では 19 関数の判定を比べました。
- **すべての入力について証明したこと**:
  - モデルにした構文（整数・bool・制御構造）で利用者の Drop を含まない関数では、proved の判定は、すべてのビット幅と入力で健全です。
  - 整数の演算・比較・シフト・型変換のモデルの変換は、すべてのビット幅で言語の意味と一致します。
  - 3 か所を直した変換のモデルは、利用者の Drop を含む全項で意味と両方向に一致します（現行の変換ではありません）。
- **範囲を限って確かめたこと**: レコード・組・共用体・参照・固定小数点の変換と、実行時の契約検査は、試した入力で差がありませんでした。異常な応答を返すものを含む 23 種の代役ソルバーでも、誤って proved にはなりませんでした。
- **調べていないこと**:
  - macOS arm64 以外のホスト、WebAssembly、cvc5 での実行
  - -O0 での大規模な比較（契約検査の 16 本などに限る）
  - 8 ビットより広い整数の全入力（約 45 個の境界値だけ）
  - レコード・組・共用体・参照・固定小数点の変換の証明
  - 契約テストの乱数の分布、doc・ホバー・言語サーバーでの契約の表示、api-diff

### 末尾呼び出しとスタック消費

- **調べたコード**: `src/llvm/emitter_expr.rs`、`src/llvm_facts.rs`
- **確かめた性質**: 末尾呼び出しでは、全引数を古い値で評価してから仮引数を同時に更新し、不要な値を 1 度だけ破棄します。仕様が保証する呼び出しのスタック消費は、深さによらず一定です。
- **方法**: 仮引数の更新と、相互再帰を musttail にする条件を Lean 4 に書き写しました。後者は、関数 3 個・大きな仮引数 2 個までの 2,439,368 グループを列挙し、7,500 グループの 31,209 呼び出しを実際の LLVM IR と照合しました（差は 0 件）。実行では、生成した 24,365 本の 219,126 結果を参照インタープリターと比べました。構成は --backend fast、LLVM の -O0 と -O3、WebAssembly で、項目により異なります。AddressSanitizer は -O0 の 265 本だけです。
- **すべての入力について証明したこと**:
  - その場で作る引数より後の引数が同じ仮引数を読まなければ、何個の仮引数でも、更新は古い値からの同時代入と一致します。
- **範囲を限って確かめたこと**: 生成したプログラムでは、値と Drop の順序が参照と一致しました。自己末尾呼び出しは、|| と && の右辺を含む 516 本すべてでループになりました。上の証明の前提をコンパイラが守ることは、実行で調べただけです。
- **調べていないこと**:
  - x86-64・Linux・Windows での実行（コンパイルだけ）
  - 引数の途中で return や try により抜ける式と、4 個以上の関数の相互再帰
  - 仮引数の型が異なる関数どうしの、仕様を基準にした比較（参照は実装に合わせた）
  - -O3 での AddressSanitizer と LeakSanitizer
  - 簡約器による書き換えと末尾呼び出しの組み合わせ

### コンパイル時間とメモリの増え方

- **調べたコード**: `src/check.rs`、`src/ownership.rs`、`src/ownership/checker_body.rs`、`src/llvm/emitter_expr.rs`、`src/fusion_law.rs`、`src/llvm_display.rs`、`src/runtime/format_compact.ll`
- **確かめた性質**: 検査とビルドの時間・メモリが、ソースの大きさにほぼ比例するか、文書にある上限の診断で止まること。100 KB 未満のソースで、1 分、4 GB、スタックの上限を超えず、panic もしないこと。
- **方法**: 型の走査、借用の集合、文ごとの集合、配列処理の融合の上限、文字列補間の位置計算を、コストのモデルとして Lean 4 に書きました。各 2 フィールド以下のレコード 1〜4 個の宣言（4 個で 461,433 通り）、1〜5 回の呼び出しの列（5 回で 518,400 通り）、1〜5 文のブロック（5 文で 32,768 通り）を列挙しました。実際のコンパイラでは、入れ子 71 種類、パターン 15 種類などの大きさを変え、`check`、-O0 と -O1 の LLVM IR 生成の命令数か CPU 時間を測りました。既定のビルドは 12 種類と文字列補間で測りました。
- **すべての入力について証明したこと**:
  - モデルでは、1 段下のレコードの `Vec` を 2 個持つ n 段の型の走査は 5·2^n - 3 回で、レコードの宣言は n + 1 個です。
  - モデルでは、同じ借用を 2 引数に渡す呼び出しを n 回重ねると借用は 2^n 個、1 個ずつ足す列では n + 1 個です。
  - モデルでは、1 関数で融合される配列処理は 96 個までで、n が 96 を超えると n - 96 個が残ります。
  - モデルでは、書き込み位置を順に足して渡す方法は、毎回先頭から長さを合計する方法と同じ位置になります。
- **範囲を限って確かめたこと**: 測定した範囲では、panic とスタックの使い切りは見つかりませんでした。融合されずに残る個数と解放の呼び出し数は、測定した例でモデルの予測と一致しました。時間とメモリの条件には、満たさない例がありました。
- **調べていないこと**:
  - macOS arm64 以外の環境と、WebAssembly
  - Cranelift のバックエンド（--backend fast）、`prove`、`fmt`、言語サーバー
  - 入れ子・パターン・データフローの各集合での、既定のビルドの LLVM の処理
  - 構文どうしの組み合わせ、多数のモジュール・パッケージ・インスタンス・クラス
  - 多フィールドのレコードでコストが増える原因と、`deriving` の E1017 と文書の照合

## 5. 構文・型・式

### 字句解析・構文解析・fmt・fix

- **調べたコード**: `src/parser.rs`、`src/parse_control.rs`、`src/formatter.rs`、`src/lexer.rs`、`src/fix.rs`、`src/warnings.rs`、`src/hints.rs`
- **確かめた性質**: 整形の前後で構文木が変わらず、もう一度整形しても結果が変わらない必要があります。演算子の優先順位は仕様の表と一致し、確実とされた自動修正は意味を変えない必要があります。
- **方法**: 式の構文解析と、インデントの規則、整形後の字下げを Lean 4 に書き写しました。式の木 453,063 本（うち 360,000 本は乱数）と、3～5 行の配置 1,420,000 本を、実物の構文解析器と整形器の結果と比べました。リポジトリのソース 831 本と文書のコード 1,685 個も整形し、単独でコンパイルできる 602 本と 1,064 個は LLVM IR を比べました。
- **すべての入力について証明したこと**:
  - 構文解析の費用のモデルで、n 段の入れ子の型引数を読むトークン数は、括弧がなければ 3n+1、括弧があれば 6×2^n−5 です。
- **範囲を限って確かめたこと**: 列挙と乱数で作った式では、優先順位と結合の向きが仕様の表と一致しました。配置の判定もモデルと実物で一致しました。LLVM IR は比べたすべてで整形の前後が同一でした。壊したソース 633,780 本で、構文解析器のパニックと 1 秒を超える実行はありませんでした。
- **調べていないこと**:
  - 6 行以上の配置と、Lean のモデルでの match と where の配置
  - 深さ 3 の if と 2 引数の適用の全演算子の組（代表の演算子だけ）
  - select、try … with、use、計算ブロックの配置（既存ソースの変異だけ）
  - リテラルの値への変換、言語サーバーの修正、2 つのパッケージが要る修正
  - 60 段以上の入れ子の build と run。ホストの OS と CPU は報告に記載がない

### match の網羅性と分岐の選択

- **調べたコード**: `src/exhaustiveness.rs`、`src/parse_control.rs`、`src/llvm_tag_facts.rs`、`src/llvm_control.rs`、`src/control.rs`、`src/anonymous_union.rs`
- **確かめた性質**: match は、すべての値がどれかのアームに一致するときだけ受理される必要があります。実行時には、一致する最初のアームが選ばれ、到達しないとした既定の分岐には入らない必要があります。
- **方法**: 網羅性の検査と、パターンか式かを見分ける字句の走査を Lean 4 に書き写しました。23 種類の型とパターンの組で、行数の上限を 1～5 行とした 2,471,027 通りを値の総当たりと比べました。実物とは判定と警告を 113,597 件比べました。選ばれるアームは、生成した自己テストを -O0、-O3 と、多くは --backend fast、WebAssembly、AddressSanitizer でも動かして調べました。
- **すべての入力について証明したこと**:
  - モデルの文法のどの深さの条件式でも、関数ガードの走査が条件と判定するのは、小文字の名前の呼び出しで始まるか、決められた演算子を含むとき、かつそのときだけです。
- **範囲を限って確かめたこと**: 列挙した範囲では、網羅性のモデルの判定と警告が値の総当たりと一致しました（要素数が 128 以上の配列パターンは別です）。比べた範囲では、実物の判定もモデルと一致しました。選ばれるアームの誤りは、構文解析で意図どおりに読まれたパターンと条件では見つかりませんでした。
- **調べていないこと**:
  - 列挙より行数の多い、または型の深い match
  - 匿名共用体、BigInt、文字列、浮動小数点数の網羅性の総当たり
  - 検査の資源の上限（E1017）と、大きな match のコンパイル時間
  - SIMD と dyn の値、GPU カーネル、手書きの 1 本以外のジェネリック関数、fmt によるパターンの整形
  - wasm64、x86-64、Windows。タグの事実の計算のモデル化

### レコードと共用体のメモリ配置

- **調べたコード**: `src/llvm_layout.rs`、`src/llvm_recursive.rs`、`src/soa.rs`、`src/llvm/emitter_expr.rs`、`src/llvm_debug.rs`、`src/kg/layout.rs`、`src/const_static.rs`
- **確かめた性質**: どの型でも、値を格納して読み戻すと元の値になり、2 つの値が同じ表現になりません。サイズと整列は、配置を計算するすべての箇所で一致します。
- **方法**: 配置の規則、構築、タグの読み取り、`ref mut` による書き込みを、バイト単位の Lean 4 モデルに書き写しました。深さ 1 の 2,880 型、1 つの payload を包む 21,307 型（深さ 2）と 36,564 型（深さ 3）、payload が 2 つの 91,368 型（64 分割のうち 9）を調べました（深さ 2 以上は配置ごとの代表）。LLVM の型の文字列は 4,455 型を 2 ターゲットで比べました。実行では、payload 2 つの共用体 4,095 型などを、-O0、-O3、Cranelift のバックエンド（--backend fast）、WebAssembly から選んで確かめました。
- **すべての入力について証明したこと**:
  - 空き値でタグを表す方式では、空き値が足りる限り、ケースの数と位置によらず、空のケースを復号でき、payload と混同しません。
  - 空き値の番号はケースごとに異なり、入れ子の共用体が使う範囲とも重なりません。
  - 8〜64 ビットの `@packed` では、語に収まる任意の位置と幅で、書いた下位ビットを読み戻せ、ほかのビットは変わりません。
  - 8・64 ビットのフィールドを 128 ビットの `@packed` に入れても、書いた下位ビットを読み戻せます。
- **範囲を限って確かめたこと**: 列挙した型と、参照モデルと比べて実行したプログラムでは、値の不一致は 0 件でした。`@soa`、再帰共用体、定数データ、C との受け渡しも、試験した範囲で一致しました。
- **調べていないこと**:
  - x86-64、wasm64、`i128` を 8 バイトに整列するターゲットでの実行
  - 深さ 4 以上、異なる payload が 3 つ以上、payload が 2 つの型の残り（64 分割のうち 55）の列挙
  - payload が 4,096 バイト付近の型の大半（114 型のうち 35 型だけ実行）
  - 再帰共用体のノード再利用のモデル化（乱数試験だけ）
  - デバッグ情報のメンバー位置、COM と Objective-C のハンドル

### 型推論・匿名共用体・型クラス・dyn

- **調べたコード**: `src/anonymous_union.rs`、`src/polymorph.rs`、`src/polymorph/classes.rs`、`src/polymorph/specializer.rs`、`src/check.rs`、`src/check/checker_expr.rs`、`src/closures.rs`
- **確かめた性質**: 受理されたプログラムは、ある型の値を別の型として扱わない必要があります。匿名共用体の正規形は書いた順序に依存せず、型クラスのインスタンスは一意に決まる必要があります。
- **方法**: 匿名共用体の正規化と、インスタンスの単一化と選択を Lean 4 に書き写しました。型の組を 2 種類の範囲（一方は型構築子 2 層まで）で 2,353,365 組と 1,631,721 組、インスタンスの組を 31,375 組列挙しました。実物とは共用体 21,440 件と、プログラム 10,438 本（うち 3,936 本は別の規則で先に拒否）の判定を比べました。葉 5 個以下の関数適用の全 7,284 項や、dyn の関数 1,484 個の値は、主に -O0、-O3、--backend fast、WebAssembly、AddressSanitizer で確かめました。
- **範囲を限って確かめたこと**: 列挙した範囲では、共用体の要素の順序は型の代入で変わらず、受理されたインスタンスの組に重なりはありませんでした。実行した値はすべて期待値と一致しました。受理されたプログラムを変異させた 42,000 本（構文解析を通ったのは 12,340 本）で、コンパイラーのパニックと時間切れは起きませんでした。
- **調べていないこと**:
  - own、ref、mut の区別、リージョン、SIMD、固定小数点、extern 型のモデル化
  - パッケージ間のインスタンスの一貫性と、別々にキャッシュされたモジュール間のタグの一致（読んだだけ）
  - 未確定の型変数を含む共用体の拡大変換（要素の注入の列挙で間接的に試しただけ）
  - 共用体の拡大変換の 60 分の 59 と、要素の注入の 3 要素の組の 6 分の 5
  - wasm64。ホストの OS と CPU は報告に記載がない

### deriving と組み込みの Eq・Ord・Hash

- **調べたコード**: `src/derive.rs`、`src/llvm_compare.rs`、`src/llvm_hash.rs`、`src/llvm_display.rs`、`std/Monoids.tz`、`std/SmallVec.tz`、`std/Array.tz`
- **確かめた性質**: Eq は対称的かつ推移的で、Ord は Eq と矛盾せず、等しい値のハッシュは等しい必要があります。Display は文書どおりの表記を返し、Monoid は結合律と単位元の法則を満たす必要があります。
- **方法**: 生成される比較とハッシュの処理を、derive.rs、llvm_compare.rs、llvm_hash.rs から Lean 4 に書き写しました。モデルでは 9,291 個の型（3 段の入れ子は乱数で選択）について、型ごとに最大 7 個の値の全ての組を調べました。これとは別に 3,902 個の型を実際のプログラムにして、演算子、表示、ハッシュ値をモデルと比べました。型の集合ごとに、-O0、-O3、AddressSanitizer、Cranelift のバックエンド（--backend fast）、WebAssembly から 2〜5 通りを選んで実行しました。
- **すべての入力について証明したこと**:
  - コンパイラが作る Eq は、全ての型と値で対称的かつ推移的で、NaN を含まない値では反射的です。
  - コンパイラが作る < は推移的で、a < b と b < a は同時に成り立ちません。<= は「< または ==」と一致します。
  - コンパイラが作る Hash では、ハッシュの混合関数が何であっても、等しい値のハッシュは等しくなります。
  - Monoids の整数と bool の演算は、全てのビット幅で結合律と単位元の法則を満たします。
- **範囲を限って確かめたこと**: 生成したプログラムの結果はモデルと一致し、NaN を含む SmallVec 以外では法則の違反は 0 件でした。@packed の 6 種類の配置は、8 ビットの全 256×256 組でフィールドの値と一致しました。char の 65,536 値と utf8char の 1,112,064 値は、表示した文字列から元の値に戻りました。
- **調べていないこと**:
  - Linux、Windows、wasm64、SIMD を有効にした WebAssembly
  - 8 ビットより広い @packed、4 段以上に入れ子にした型の実行
  - パッケージをまたぐ deriving、pure def と prove での利用、深い値のスタック使用量
  - Rust の実装そのものの証明（定理の対象は書き写したモデル）
  - unique・isin・intersect1d・sort 以外の Tensor 関数と複合型の要素

### 総称関数の特殊化

- **調べたコード**: `src/polymorph/specializer.rs`、`src/polymorph/classes.rs`、`src/polymorph.rs`、`src/call_specialization.rs`
- **確かめた性質**: 総称関数のインスタンスは、型を直接書いた関数と同じ値、move、解放、比較、書式化の結果になります。限りなく型が増える再帰は拒否されます。
- **方法**: 特殊化器の定数式の畳み込みと、インスタンスの登録・生成を、2 つの Lean 4 モデルに書き写しました。後者は、小さなプログラム 15,498 個を型 3 種類ずつで列挙しました。実物では、61 種類の操作（2 種類は総称の形が拒否され、直接の形だけ）に要素型を当てはめた 5,405 個の関数を、型を直接書いた関数と比べました。定数引数の 3,561 件はモデルの値と、実行時に計算する同じ式の両方と、コールバックの 1,456 本は独立した計算と比べました。試験ごとに、-O0、既定（-O3）、Cranelift のバックエンド（--backend fast）、AddressSanitizer、WebAssembly から選びました。
- **すべての入力について証明したこと**:
  - `i64` と `bool` の定数式のモデルでは、どの式、引数、状態でも、畳み込みの前後で評価結果が一致します。
  - 必要なインスタンスがすべて表にあれば、モデルのどのプログラムと型でも、型を渡す評価と特殊化後の評価が一致します。
- **範囲を限って確かめたこと**: 両方の形が受理された組では、値と解放順に差がありませんでした。型が増え続ける再帰の 5 本は、すべて拒否されました。不正な借用を含む 256 本は、総称と直接の両方の形で拒否されました。
- **調べていないこと**:
  - Linux と Windows での実行、型引数としての `bigint` と `dyn`（`dyn` は手書きの 1 本だけ）
  - モデルでの所有権、解放、型推論、制約と、`i64` と `bool` 以外の定数引数
  - 高カインドのクラス、スーパークラスのメソッド、tzroutine のキャプチャの実行
  - コールバック生成での総称高階関数、2 組目の操作の WebAssembly -O3、重複関数の統合（読んだだけ）
  - 有効なはずの借用が両方の形で拒否された 114 組の理由、モデルが拒否した 44 本の確認

### 評価順序とコンピュテーション式

- **調べたコード**: `src/computation.rs`、`src/parser.rs`、`src/parse_control.rs`、`src/control.rs`、`src/exceptions.rs`、`src/llvm_exception.rs`、`src/llvm/emitter_expr.rs`
- **確かめた性質**: 式の各部分が、文書の順序で 1 回ずつ評価されること。途中の `return`、`break`、例外でも同じであること。コンピュテーション式が、文書の表のとおりに展開されること。
- **方法**: 式の意味と展開表を仕様から Lean 4 に書き、ビルダー名を省いた本体の変換は `computation.rs` から書き写しました。式は、多くの種類で 4〜6 ノード以下を全て列挙し、標本と乱数の木を加えました。計 89,115 本の値とログを、既定の IR を clang の `-O0` と `-O3` でコンパイルして比べ、一部は Cranelift のバックエンド（--backend fast）と WebAssembly でも比べました。コンピュテーション式は、4 文以下の 2,500 本と、標本と乱数の 811 本を、20 個のビルダーのどれかで、名前の有無の両方を最適化なし（-O0）で調べました。
- **範囲を限って確かめたこと**: 比べた式は全てモデルの値とログに一致し、リークもありませんでした。ビルダー名を書いた本体は、`Delay` がなく拒否されたものを除き、展開表と一致しました。標準関数は、順序を観測できた 1,707 回の呼び出しが文書どおりでした。
- **調べていないこと**:
  - Linux、Windows、x86-64、wasm64、`-O1`、`-O2`
  - `use`、`use!`、`yield`、`TryWith`、`TryFinally` の網羅的な列挙
  - コンピュテーション式の WebAssembly、Cranelift での実行（-O3 は一部だけ）
  - 利用者の `Drop` の順序、`Index`、`const def`、5 ノードの代入とトラップの大部分
  - `Map`、`Set`、`HashMap`、`Result`、`Math` などの大半の引数の順序

### 利用者定義ビルダーのコンピュテーション式

- **調べたコード**: `src/computation.rs`、`src/llvm_ce_inline.rs`、`src/llvm_simplify.rs`
- **確かめた性質**: ブロックは、仕様の変換表が定める項と同じ意味になる必要があります。最適化は演算の呼び出しの回数と順序を変えてはならず、継続が捕捉した所有値は 1 回だけ解放される必要があります。
- **方法**: ブロックの変換処理を Lean 4 に書き写し、仕様の変換表から書いた項と比べました。24 種のビルダーで、4 文以下の全ブロック 240,108 件を項として比べました。3 文以下の 10,584 件と、6 文・9 文の無作為なブロック 1,916 件は、-O0 と -O3 で実行し、値、呼び出しの記録、リークを調べました。一部は Cranelift のバックエンド、WebAssembly、AddressSanitizer、簡約器を止めた設定でも実行しました。
- **すべての入力について証明したこと**:
  - while let を除き、入れ子を展開済みの計算とみなした文の列では、文の数、ビルダー、演算の意味によらず、変換処理のモデルの結果が仕様の変換表の項と一致します。
- **範囲を限って確かめたこと**: 実行したブロックでは、値と、演算の呼び出しの回数・順序が評価器と一致し、リークは見つかりませんでした。参照を捕捉する 2 文のブロック 714 件は、関数形式とブロック形式の両方で、拒否の有無がモデルの予測と一致しました。
- **調べていないこと**:
  - macOS arm64 と WebAssembly 以外の環境
  - while let のモデル化（手書きのプログラムだけ）
  - 継続の中のトラップと @checked、ブロックの中から外側の関数への return・break・try
  - ビルダーを使う const def と、ビルダーの値を使う tzroutine、TryWith と TryFinally
  - 演算が足りないビルダーに出る診断と、インライン展開の上限を超えるプログラム

## 6. コード生成・ABI・対象環境

### Cranelift と wasm の高速バックエンド

- **調べたコード**: `crates/tsuzuri-fast-backend/src`、`src/runtime/wasm.ll`、`src/llvm_tzroutine_stack.rs`、`src/driver.rs`、`src/cache.rs`
- **確かめた性質**: LLVM IR の命令は、LLVM と同じ意味のコードに変換されるか、E2002 で拒否される必要があります。--backend fast と --backend llvm の結果は、一致する必要があります。
- **方法**: 整数演算、phi の代入、ローカル変数の再利用など、2 つの高速バックエンドの変換規則を Lean 4 に、wasm 用ランタイムの 128 ビット除算を F* に書き写しました。整数、浮動小数点、SIMD、アトミックの演算は、--backend fast、最適化なし（-O0）、既定（-O3）、WebAssembly などの 6 または 8 経路で、1 経路あたり 9,764,785 件の結果を比べました。呼び出し、集成体、トラップ、分割コンパイルは、無作為な 750 本で確認しました。無作為な IR は、ネイティブ 289 本と WebAssembly 227 本を clang -O2 と比べました。
- **すべての入力について証明したこと**:
  - 上位ビットを 0 に保つ整数の変換は、書き写した演算では、任意のビット幅と全オペランドで元の整数演算と一致します。
  - 128 ビット除算と剰余の手順は、0 以外の除数なら、任意のワード幅と全オペランドで、商と余りをワード幅に収めた値を返します。
  - 一時領域を経由する phi の代入は、格納先と一時領域が重ならなければ、phi の個数や入力の別名によらず、辺に入る前の値を渡します。
  - is.fpclass の変換式は、32・64 ビットの全ビット列と全マスクで、LLVM の定義と一致します。
- **範囲を限って確かめたこと**: 演算の比較、無作為な 750 本、無作為な IR では、高速バックエンドの誤った値は見つかりませんでした。大域データの 15,237 個も、Clang の出力と一致しました。書き写したローカル変数の再利用の手順は、1〜5 ブロックの全グラフで違反が 0 件でした。
- **調べていないこと**:
  - Linux と Windows での、高速バックエンドのコードの実行（変換結果の検証だけ）
  - 6 ブロックの制御フローグラフの列挙（311 分割のうち 302 分割）
  - f16、f128、十進浮動小数点数、Math の関数の値の正しさ（経路どうしの比較だけ）
  - 変数のデバッグ情報と、--backend fast でのスタック区分以外の tzroutine の動作
  - IR パーサー、Cranelift のレジスタ割り当て、wasm エンコーダーの証明（テストだけ）

### LLVM に渡す属性とメタデータ

- **調べたコード**: `src/llvm_facts.rs`、`src/llvm_tag_facts.rs`、`src/llvm_control.rs`、`src/llvm_frame.rs`、`src/llvm_bulk.rs`、`src/llvm/emitter_expr.rs`、`src/runtime/`
- **確かめた性質**: noalias、readonly、nocapture、nonnull、inbounds、llvm.assume など、コンパイラが LLVM に伝える約束は、どの実行でも成り立つ必要があります。
- **方法**: 引数の属性と別名スコープの規則（llvm_facts.rs）を Lean 4 に書き写し、33 種の引数型で、引数 2 個・2 手順までの 4,501 呼び出しを列挙しました。修正案の規則では、引数 3 個・2 手順までの 263,014 呼び出しも調べました。さらに、出力された LLVM IR を解釈実行して約束の違反を報告する検査器を作り、文書と std の例で 2,163 回、テストのプログラムで 1,903 回、生成した 1,491 プログラムで 7,455 回の呼び出しを調べました。検査器の値は、22 プログラムの 110 呼び出しで -O0 と -O3 の実行結果と一致しました。
- **すべての入力について証明したこと**:
  - 各アクセスが自分の根の領域に収まり、排他の根の領域が他と重ならないなら、互いに別名なしとしたアクセスは同じ場所に触れません。
  - 借用したレコードの、別々のバッファーを所有する配列フィールドは、本体が書き換えない限り、分岐や反復によらず異なるバッファーを指します。
  - 格納命令が 1 つだけで外部に渡らないスロットから読み直したポインターは、格納した値と同じ根を持ちます。
- **範囲を限って確かめたこと**: 検査器で実行した範囲では、noalias、引数の readonly、nonnull、align、TBAA、!invariant.load、nsw、inbounds、lifetime、tail に違反はありませんでした。文書・std の例とテストだけで、noalias 引数は約 186 万個、readonly 引数は約 143 万個です。
- **調べていないこと**:
  - スレッド、tzroutine、Domain.run、ネットワークと OS の呼び出し
  - WebAssembly、NEON と x86 の組み込み命令、インラインアセンブリ、既定の small アロケーターの属性の実行
  - 借用したレコード・スライス・Vec の生成プログラムでの、検査器と実ビルドの比較（時間切れ）
  - 受理されたテストの残り 1,310 プログラムと、複数モジュールのプロジェクト
  - ThinLTO や同一関数の統合の後の属性と、reuse_pure_calls のモデル化

### ビルドオプションの組み合わせ

- **調べたコード**: `src/driver.rs`、`src/driver/lto.rs`、`src/driver/units.rs`、`src/llvm_traps.rs`、`src/llvm_debug.rs`、`src/coverage.rs`、`src/profile.rs`
- **確かめた性質**: 受理される全てのオプションの組み合わせで、出力、トラップ、終了コードが同じであること。使えない組み合わせは明確なエラーになり、同じ入力からは同じバイト列が生成されること。
- **方法**: `driver.rs` のオプション検査を Lean 4 に書き写し、実行ファイル用の 14 項目、331,776 通りを列挙しました。受理される 141,312 通りから、値の全ペア 616 組を含む 29 行と、影響の大きい 8 項目の 3 つ組も含む 93 行を作りました。受理の判定は、最初のペア 277 組だけを実際のコンパイラと比べ、差は 0 件でした。29 行を 57 ケースで 1,653 回、93 行を 51 ケースで 4,743 回実行し、最適化なし（-O0）と比べました。リポジトリの 46 プログラム、ライブラリ、WebAssembly（36 構成）、テスト実行、プロファイル、再現性も調べました。
- **範囲を限って確かめたこと**: macOS arm64 と WebAssembly で比べた実行では、出力、トラップ、終了状態が基準と一致しました。同じ入力の 2 回のビルドは、`-g` と `--profile-generate` の一部の出力を除いて同じバイト列でした。受理・拒否を調べた 712 通りは、時間切れの 1 通りを除き、panic なしで終わりました。
- **調べていないこと**:
  - Linux と Windows での実行（クロスビルドした object のシンボルだけを確認）
  - Windows 専用のオプションと BOLT（macOS で拒否されることだけを確認）
  - 受理・拒否の表の残り（wasm32・wasm64、一部の出力形式、オプションのペア）と、無作為な組での受理判定
  - 46 プログラムでの計画 10 構成のうち 5 構成、別ディレクトリの再現性 15 構成のうち 11 構成
  - `repl`・`script`・`bench`、大半の構成でのビルドサーバー、2 GiB 超の WebAssembly、並行プロファイル

### SIMD 値、一括処理、@cpu の版

- **調べたコード**: `src/simd.rs`、`src/llvm_simd.rs`、`src/llvm_cpu.rs`、`src/llvm_bulk.rs`、`src/runtime/cpu.c`、`std/Matrix.tz`
- **確かめた性質**: Simd の演算はレーンごとのスカラー演算と、一括処理はスカラーのループと同じ結果になる必要があります。@cpu の各版も同じ結果を返し、check が受理したプログラムは全ターゲットでビルドできなければなりません。
- **方法**: swizzle とシフト量の命令列、@cpu の版を作る関数の選び方を Lean 4 に書き写し、4 関数の呼び出しグラフ 16,777,216 個を列挙しました。実コンパイラでは、生成した 15 プログラムを -O0 と -O3、baseline・sse4.2・avx2 で実行し、3,240 件の結果を arm64 と比べました。整数などの演算表は arm64 で -O0、-O3、Cranelift のバックエンド（--backend fast）、WebAssembly でも実行しました。cpu.c は、読めないページに接する入力で参照実装と比べました。x86-64 のコードは Rosetta で実行しました。
- **すべての入力について証明したこと**:
  - swizzle の 3 つの命令列（SSSE3、NEON・WebAssembly、代替コード）は、8 ビットの添字 256 通り全てで仕様と同じ選択をします。
  - 8〜128 ビットのシフト量を変換してからマスクしても、調べた 9 通りの幅の組では、どの値でも仕様と同じ量になります。
  - mask8x32 も数える修正案では、版の集合が呼び出しについて閉じていれば、グラフの大きさによらず、256-bit 値の渡し先も同じ版に入ります。
- **範囲を限って確かめたこと**: 生成した @cpu プログラムの 3,240 件は、mask8x32 と avx512 を除き arm64 と一致しました。cpu.c のチェックサムは長さ 0〜700 と 9,000 までの一部で参照実装と一致しました（138,680 回）。arm64 の -O0 では、16 バイト境界の検査 707 か所に違反はありませんでした。
- **調べていないこと**:
  - AVX-512、SVE、SVE2、Windows x64 の実行、x86-64 の実機と --cpu native
  - f16 の演算表の再実行（全環境）、x86-64 での浮動小数点の演算表と反復コピー
  - cpu.c の 16 ビット型の最小・最大と、UTF-8 検査の 4 分割のうち 3 つ（-O3）
  - cpu.c の最小・最大と UTF-8 検査の -O0、16 バイト境界の検査の -O3
  - f16 の変換、反復コピー、最小・最大の先頭位置の規則のモデル化

### GPU カーネル（WGSL・SPIR-V）

- **調べたコード**: `src/gpu.rs`、`src/gpu/spirv.rs`、`src/runtime/gpu-vulkan.c`、`src/runtime/gpu.c`、`src/runtime/webgpu.mjs`、`std/Gpu.tz`
- **確かめた性質**: 厳格なカーネルは、GPU でも CPU の参照実装と同じ値を返す必要があります。WGSL や SPIR-V に変換できないカーネルは、コンパイル時に拒否される必要があります。
- **方法**: 式の変換、整数演算と型変換、ディスパッチと縮約を、`src/gpu.rs`、`src/gpu/spirv.rs`、ランタイムから Lean 4 に書き写しました。WGSL は、生成したカーネルを既定の設定でビルドし、macOS の WebKit の WebGPU を通して実際の GPU で 3,372 回呼び出し、CPU の参照実装と比べました。内訳は、厳格なカーネル 1,548 回、緩いカーネル 460 回、`matmul` や縮約など 1,364 回です。SPIR-V は、仕様の知識をもとに自作した検証器とインタープリターで 800 個のモジュールを調べました。
- **すべての入力について証明したこと**:
  - モデル化した式の文法では、WGSL の文の列は元の式と同じ値を計算し、変数にも同じ変更を加えます。
  - カウントをマスクしたシフト、符号反転、整数の拡張は、全ての値で元の演算と一致します。
  - 厳格な SPIR-V での `f32` から 32・64 ビット整数への変換は、全ビット列で飽和変換の定義と一致します。
  - 分割したディスパッチは、全グループを順に 1 回ずつ実行し、2^31 未満の要素数では添字が折り返しません。
- **範囲を限って確かめたこと**: WebGPU の 3,372 回のうち 3,364 回が一致し、残りは長さ 1 と 0 の `map2` のトラップです。SPIR-V の 800 個は全て一致しましたが、命令を誤らせた 150 個のうち、値の比較では 64 個だけを検出しました。縮約の 1 グループのモデルは、要素数 0〜256 で CPU と同じ木になりました。
- **調べていないこと**:
  - Vulkan の実機（ソフトウェア実装で少数だけ実行）と、`spirv-val` による検証
  - wgpu-native を使うネイティブの WebGPU と、WebKit 以外の WGSL 処理系
  - `Gpu.Auto` の選択規則、適合性の検査、複数スレッドからの呼び出し、デバイスの喪失
  - 16,776,960 を超える要素数、`Gpu.Surface`、`createWebGpu` の直接利用
  - 緩いカーネルで許される誤差の範囲と、`matmul` のモデル化

### tzroutine のスタック上限と中断の検査

- **調べたコード**: `src/llvm_tzroutine_stack.rs`、`src/llvm_preempt.rs`、`src/runtime/tzroutine.c`、`src/runtime/stack.c`、`src/runtime/net.c`、`src/driver.rs`
- **確かめた性質**: 静的に計算したスタックの上限は、実際の使用量以上である必要があります。超過時はメモリを壊さずにトラップで停止し、終わらないループと再帰には中断の検査が入る必要があります。
- **方法**: 呼び出しグラフからスタックの上限を求める処理と、中断の検査を入れる位置を決める処理を Lean 4 に書き写しました。前者は関数 4 個以下のグラフ（4 個では 12,582,912 通り）、後者は基本ブロック 5 個以下の 163,521 グラフ（5,029,057 通り）で列挙しました。実物の処理とは、上限 274,432 個と検査の位置 36,475 通り（4 ブロック以下）が一致しました。配列を持つレコードの 16 操作では、LLVM が報告するスタック使用量 480 通りを macOS arm64 の -O0 と -O3、x86-64 Linux 向けの -O0 で上限と比べました。
- **すべての入力について証明したこと**:
  - arm64 の退避領域のモデルでは、phi を含まない i32・i64・i128 の配列値 1 個について、見積もりは要素数によらず必要量以上です。
- **範囲を限って確かめたこと**: 列挙した呼び出しグラフでは、上限が最も深い経路を下回る例はありませんでした（LLVM のインライン展開は含みません）。重い呼び出しを含むループの検査漏れも、入口が 1 つのループだけのグラフでは 0 件でした。関数を値として渡す 12 通りの経路を試した 1 本のプログラムでは、全ての関数にスタックプローブが入りました。
- **調べていないこと**:
  - Linux、Windows、WebAssembly、サニタイザー付きビルドでの実行（Linux はフレームの大きさだけ）
  - LLVM のインライン展開後のフレームの列挙（検証時に数本のプログラムを実行しただけ）
  - IO.map などの IO の連鎖に対する上限のモデル化（ソースを読んだだけ）
  - スタックの再利用、スケジューラーの競合、スタックの終わり付近でのシグナルによる中断
  - C ライブラリ、math.c、numeric.c のフレームの大きさ

### WebAssembly とネイティブのヒープ

- **調べたコード**: `src/runtime/heap-wasm.ll`、`src/runtime/heap-wasm64.ll`、`src/runtime/heap-wasm-threads.ll`、`src/runtime/heap-small.c`、`src/runtime/heap-small.ll`、`src/runtime/heap-host.ll`、`src/runtime/heap-counting.ll`
- **確かめた性質**: 確保したブロックは 16 バイト境界に揃い、互いに重ならず、要求したサイズ以上である必要があります。realloc は内容を保ち、解放した領域は再利用できる必要があります。
- **方法**: heap-wasm.ll の処理を、定数を縮小した Lean 4 のモデルに書き写し、5 種類のサイズによる長さ 6 の全操作列と、3 種類ずつのサイズによる長さ 7 の全操作列を調べました（計 128,270,005 状態）。サイズの計算式は Lean 4 と F* で検証しました。ロックのモデルは、スレッド 2〜5 個で到達できる全状態を調べました。実物の WebAssembly のヒープでも長さ 5〜7 の操作列を列挙し、乱数の 180,000 操作でモデルとアドレスまで一致しました。コンパイラが出力した 7 モジュール（-O0、-O3、-Os、Cranelift、wasm64）でも、乱数の操作を実行しました。
- **すべての入力について証明したこと**:
  - ドライバーが受け付ける全てのメモリ上限で、WebAssembly のヒープの終端とページ数の計算は桁あふれしません。
  - WebAssembly の小サイズ用スロットはページ内に収まり、異なるページが同じ管理ビットを使うことはありません。
  - ネイティブの small では、512 バイト以下の全てのサイズに、収まる最小のサイズ区分が選ばれます。
  - ネイティブの small では、同じ領域のブロックは互いに重ならず、領域の終わりを越えません。
- **範囲を限って確かめたこと**: 調べた操作列では、ブロックの重なり、内容の破損、単独の要求に対する誤った拒否は見つかりませんでした。WebAssembly の 1〜7 個のワーカーで約 1 億 600 万ブロックを確保する試験でも、破損は 0 件でした。
- **調べていないこと**:
  - Linux、Windows、x86-64（実行したのは macOS arm64 と WebAssembly だけ）
  - 弱いメモリ順序と、ネイティブのヒープでの ThreadSanitizer
  - 4 GiB を超える wasm64 のヒープ（計算式の検証だけ）
  - モデルの列挙中の、ヒープの終端と上限の自動比較（出力した最大値の確認だけ）
  - サイズ計算が桁あふれする要素数での Cranelift、16 バイトより広いベクトルの境界合わせ

### C ABI とホスト言語向けバインディング

- **調べたコード**: `src/abi.rs`、`src/llvm_abi.rs`、`src/llvm_byvalue.rs`、`src/llvm_imports.rs`、`src/bindings.rs`、`src/bindings_native.rs`、`src/bindgen.rs`
- **確かめた性質**: C との間で渡す引数と結果は、各プラットフォームの C ABI と同じレジスタとスタックに置かれる必要があります。生成したヘッダーとバインディングは、出力した関数と一致する必要があります。
- **方法**: 値渡しレコードの分類処理と、System V、AAPCS64、Windows x64（大きさだけ）の規則を Lean 4 に書き、1〜4 フィールドのレイアウト 40,053,216 個で比べました。実物では、レコードの受け渡し 700 ケースを C と双方向に実行しました（macOS arm64 の -O0 と -O3、Rosetta 上の x86-64 の -O0 と -O2）。5 ターゲットで、関数の型 7,000 件を clang の出力と、ヘッダーの宣言 8,800 件を LLVM IR と比べました。Python、Swift、C# では、値の受け渡しを計 19,596 回検査しました。
- **すべての入力について証明したこと**:
  - System V では、分類処理が返す形の引数なら、個数とレジスタの空きによらず、LLVM の規約のモデルでの配置が ABI の規則と一致します。
- **範囲を限って確かめたこと**: 列挙したレイアウト、受け渡しの実行、比べたヘッダーの宣言では、不一致は 0 件でした。関数の型の 162 件には ptr と i64 の表記の差がありましたが、使うレジスタは同じでした。3 言語の値の検査と、AddressSanitizer を使ったコールバックの検査 11,735 回も通りました。
- **調べていないこと**:
  - Windows と Linux arm64 での実行（型の比較だけ）、可変長引数、__vectorcall、COM のコールバック
  - レコードや配列を受け取るコールバックのヘッダー宣言の比較、配列を含むレコードの列挙（乱数の試験だけ）
  - JavaScript と WebAssembly での値の範囲、bindgen の関数宣言、Objective-C、winmd
  - @count、@last_error、ゼロ終端文字列、実物の NumPy、C++ ラッパーの実行
  - コールバックの引数の NULL と境界の揃わないポインター（ソースを読んだだけ）

### WebAssembly 向けの生成コードと接続コード

- **調べたコード**: `src/llvm/emitter_expr.rs`、`src/llvm.rs`、`src/llvm_abi.rs`、`src/runtime/heap-wasm.ll`、`src/runtime/wasm.ll`、`src/runtime/trap-boundary.mjs`、`src/runtime/bindings-core.mjs`
- **確かめた性質**: WebAssembly でも native と同じ値になり、範囲外の添字・大きすぎる確保・スタックの超過は、ほかのメモリを壊さずトラップになる必要があります。
- **方法**: wasm32 のアドレス計算・確保・スタック検査を Lean 4 に書き写しました。実物では、確保するブロックの大きさを 20,152 通りで照合しました。生成した 183 本の 11,988 回の呼び出しを、native と、wasm32・wasm64 の複数の最適化レベルで比べました（一部は --backend fast、simd128、threads）。リポジトリの 141 本の 5,400 回も比べ、うち 297 回は import が必要などの理由で対象外です。JavaScript の接続コードは、6 構成で各 366 項目を調べました。
- **すべての入力について証明したこと**:
  - wasm32 では、ブロックが 4 GiB の範囲に収まるなら、境界検査を通った 64 ビットの添字の要素は、どの長さと要素サイズでもブロックの内側です。
  - ヒープの上限が 128 KiB 以上、4 GiB − 64 KiB 以下なら、上限の検査を通った確保サイズは、32 ビットへ切り詰めても変わりません。
  - スタックが 1 GiB 以下、メモリと 1 フレームが 2 GiB 以下なら、スタックを越えたアクセスは、静的データにもヒープにも届きません。
  - スタックが 1 MiB 以下なら、入口の検査を通ったフレームはその中に収まり、検査のないコード用に 4,096 バイトが残ります。
- **範囲を限って確かめたこと**: 生成した 183 本のうち 181 本は、比べた全構成で値が一致しました。深い再帰の 130 回の実行では、超過がすべてトラップか RangeError になり、ヒープの監視用の値は変わりませんでした。拡張が拒否された確保はトラップしました。
- **調べていないこと**:
  - V8 以外のエンジンと、arm64 macOS 以外のホスト
  - wasm64 の 4 GiB を超える配列と、wasm64 のアドレス計算の証明
  - WASI・net・webgpu・--wasm-opt と、threads のブラウザ用接続コード
  - JSPI と threads でのタスクの実行順、threads 用のヒープの実装
  - host・counting・small の各アロケーター、LLVM が挿入する C 関数の網羅

### Objective-C と COM の相互運用

- **調べたコード**: `src/llvm_objc.rs`、`src/objc_encoding.rs`、`src/check/ffi_objc_com.rs`、`src/llvm_com.rs`、`src/bindgen_objc.rs`、`src/llvm.rs`、`src/runtime/tzroutine.c`
- **確かめた性質**: オブジェクトと Block は、プラットフォームの所有権規則どおりに retain と release が行われる必要があります。型エンコーディング、ABI、スレッドの規則も、clang と仕様に一致しなければなりません。
- **方法**: 参照カウント、autorelease pool とスレッド、Block の型情報の並列出力を 3 つの Lean 4 モデルに書き写しました。長さ 4 の 707,281 プログラム、11 イベントまでの 873,329 状態、5 関数までの構成を列挙しました。参照カウントは、生成した 800 プログラムを -O3、-O0 とほかの 2 設定で計 1,300 回実行し、モデルと一致しました。Block は、2 関数の全 100 プログラムの IR がモデルの予測と一致しました。所有権の扱いと型エンコーディングは、macOS arm64 で clang と比べました。
- **すべての入力について証明したこと**:
  - 参照カウントのモデルでは、解放済みのオブジェクトに触れない限り、操作の列の長さによらず、カウントは所有者の数に等しくなります。
- **範囲を限って確かめたこと**: メソッド 1,020 個の所有権の扱いは、clang の ARC 属性と一致しました。COM の長さ付きバッファーは、-O3 と -O0 の各 1,204 件の検査で誤りがありませんでした。スレッド規則の 1,020 プログラムの判定も、全て仕様どおりでした。
- **調べていないこと**:
  - Windows での動作全般（Com.create と ole32 を含む）と、Intel Mac の ABI
  - モデルの上限を超えるプログラムとイベント列
  - bindgen が生成したバインディングを使うプログラムの実行
  - AppKit、Foundation、WebKit のうち、先に出るエラーに隠れた部分
  - NSZombieEnabled による検査と bindgen --winmd

### ホストへ戻るトラップと境界

- **調べたコード**: `src/runtime/trap.c`、`src/llvm_traps.rs`、`src/llvm_abi.rs`、`src/llvm_domain.rs`、`src/domain_rules.rs`、`src/bindings_native.rs`、`std/Domain.tz`
- **確かめた性質**: 境界の中でトラップが起きたら、その呼び出しで確保したメモリだけが 1 回ずつ解放される必要があります。結果が書きかけで残ってはならず、ホストは次の呼び出しを続けられなければなりません。
- **方法**: `trap.c` のヒープ追跡を Lean 4 に書き写し、確保、解放、再確保、境界の出入り、トラップの列を調べました。1 スレッド・3 アドレス・入れ子 3 の 5,434 遷移と、2 スレッド・2 アドレス・入れ子 2 の 8,206 遷移は、長さの制限なしで列挙しました。追跡を通らない解放などの 3 条件は、長さ 8 以下で列挙しました。前者の 5,434 遷移と、範囲を狭めた 3 条件の計 30,898 遷移を、実際の `trap.c` で再生して比べました。6 プログラムの 139 回の呼び出しを、最適化なし（-O0）、既定（-O3）、AddressSanitizer で実行しました。
- **すべての入力について証明したこと**:
  - モデルでは、1 スレッドで全ての解放が追跡を通り、境界の外で確保したブロックを中で再確保しなければ、操作列の長さや入れ子の深さによらず、解放済みのブロックは再び解放されません。
  - 同じ条件のモデルでは、生きているブロックは仕様から書いた意味と一致し、トラップは最も内側の境界のブロックだけを解放します。
- **範囲を限って確かめたこと**: 長さの制限なしで列挙した 2 つの範囲に、違反はありませんでした。`trap.c` の再生では、モデルとの不一致は 0 件でした。28 個のトラップの種類と位置は、3 つの設定で一致しました。1,600 万回のトラップでも、状態と種類は全て期待どおりで、ブロック数は 100 万回の時点と同じでした。
- **調べていないこと**:
  - WebAssembly、Linux、Windows、x86-64 での実行（WebAssembly の境界は読んだだけ）
  - 生成されたバインディングの実行（Python で一部だけ実行し、ほかは読んだだけ）
  - トラップする利用者の `Drop` と、別スレッドで境界に入るコールバック
  - 1 つのホストに境界付きオブジェクトを 2 個リンクする構成と、ThinLTO
  - 2 スレッドの列挙の再生、境界の中での tzroutine の切り替え（読んだだけ）、大半の確保失敗

### `.winmd` からのバインディング生成

- **調べたコード**: `src/winmd.rs`、`src/bindgen_winmd.rs`、`src/bindgen_driver.rs`、`src/llvm_traps.rs`、`src/llvm.rs`
- **確かめた性質**: 読み取りは ECMA-335 に従い、壊れたファイルでも異常終了しない必要があります。生成したモジュールは検査を通り、レコードの配置は C と一致し、対応できない宣言は推測せずに省く必要があります。
- **方法**: `src/winmd.rs` の圧縮整数、索引の幅、表の行サイズと、`src/bindgen_winmd.rs` のバッファと長さの対応付けを Lean 4 に書き写しました。後者は引数 5 個以下の 8,476 個の形を列挙しました。実物では、読み取りと生成の関数を直接呼び出し、壊したファイル 464,173 個を渡しました。構造体 2,940 個の配置は、x64 と Arm64 のそれぞれで 13,285 個の静的検査を clang に渡して比べました。引数、結果、フィールドなどの約 17,000 個の形は、生成したモジュールを `check` に渡しました。
- **すべての入力について証明したこと**:
  - モデルでは、0x1FFFFFFF 以下の全ての符号なし圧縮整数が元の値に戻り、0xE0 以上の先頭バイトは拒否されます（Lean のコンパイラも信頼します）。
  - モデルでは、7、14、29 ビットの範囲の全ての符号付き圧縮整数が元の値に戻ります（同じく Lean のコンパイラも信頼します）。
  - モデルでは、複数の表を指す索引の幅の判定が、全ての行数で規格の規則と一致します。
  - モデルでは、45 個の表の行サイズが、可変の列の幅によらず、規格の列の定義と一致します。
- **範囲を限って確かめたこと**: 壊したファイルでパニックと 2 秒を超える実行はありませんでした。索引の幅の境界の 177 ファイル、構造体の配置、Constant 表の 3,626 個の値に不一致はなく、依存する宣言の範囲は、無作為な 400 グラフで参照実装と一致しました。約 17,000 個の形は、x64 と Arm64 で `check` を通りました。
- **調べていないこと**:
  - 公開されている `Windows.Win32.winmd`（自作かテスト用のデータだけで確認）
  - Windows での実行、Windows 向けのリンク、MinGW
  - 生成した IR の COM の vtable の順序と、生成したインターフェイスの呼び出し
  - 壊したファイルで出力が変わった 29,231 件の内容と、型の対応表の一部の仕様との照合
  - Arm64 での名前の組み合わせと、同じディレクトリへの同時実行

## 7. 数値

### 整数演算、bigint、整数の表示と解析

- **調べたコード**: `src/llvm/emitter_builtins.rs`、`src/llvm_control.rs`、`src/llvm_exception.rs`、`src/runtime/integer.ll`、`src/runtime/integer_compact.ll`、`src/runtime/wasm.ll`、`std/BigInt.tz`
- **確かめた性質**: 整数の演算子、Int の関数、キャスト、表示、解析は、全入力で仕様どおりの値かトラップになる必要があります。桁あふれの検査と報告は、実際にあふれたときだけ働く必要があります。
- **方法**: 手書きの 128 ビット演算、除算、べき乗、gcd、表示、解析、範囲ループを Lean 4 に、bigint の桁演算を F* に書き写しました。Lean の定義で計算した 193,532 件の結果は、実物と照合しました。演算子と Int の関数は、8 ビットでは全 65,536 対、16 ビット以上では境界値などで、仕様から書いた参照実装と比べました。-O0 から -O3、-Os、-Oz、Cranelift のバックエンド、WebAssembly（wasm32 と wasm64）を使いました。
- **すべての入力について証明したこと**:
  - 手書きの 128 ビットの乗算（下位 128 ビット）と除算は、0 除算を除く全オペランドで定義どおりの値になり、検査付き乗算の桁あふれの判定も厳密です。
  - べき乗、gcd、lcm は、どのビット幅と値でも、検査付きの形が結果の収まるときだけ値を返し、検査なしの形が折り返した値を返します。
  - 10 進表示は全値で標準の表記になり、2・8・16 進の各桁の計算も全値で一致します。空でない数字列の解析が拒否するのは、どの長さでも、不正な列と上限を超える値だけです。
  - bigint の加減乗除は、0 除算を除き、どの桁数でも数学的な値と一致し、途中の i64 の計算はあふれません。
- **範囲を限って確かめたこと**: キャスト、@checked、桁あふれの報告、定数評価は、比較した入力で参照実装と一致しました。範囲外アクセスを検出するヒープで整数の表示・解析と bigint を実行し、メモリエラーとリークは見つかりませんでした。
- **調べていないこと**:
  - Linux、Windows、x86-64 での実行
  - 16 ビット以上の値の全組み合わせの実行（境界値と無作為な値だけ）
  - bigint のべき乗・表示・解析・ハッシュ・to_i64 と、整数の符号・接頭辞の解析の証明
  - スタック渡しになる引数
  - SIMD の整数ベクトルと、整数と decimal の間の定数キャスト

### 浮動小数点数・10 進数・固定小数点数・有理数

- **調べたコード**: `src/runtime/numeric.c`、`src/runtime/math_ext.c`、`src/runtime/musl`、`std/Fixed.tz`、`std/Rational.tz`、`std/Math.tz`、`std/Complex.tz`
- **確かめた性質**: 演算と変換の丸めが仕様どおり 1 回であること。範囲外の結果が仕様どおりに扱われること。初等関数の誤差が 1 ulp 以内であること。表示した値を解析すると元の値に戻ること。
- **方法**: `numeric.c` と `math_ext.c` の計算を小さいビット幅の Lean 4 モデルに書き写し、有理数（4〜6 ビット）20,232,540 演算、固定小数点数（4〜8 ビット）2,444,288 演算などを列挙しました。有理数の加減算は F* でも書きました。ランタイムの関数は、乱数と境界値で Python の正確な計算と比べました。コンパイルしたプログラムでは、25 型の間の変換 38,275 件、演算 149,762 件などを、最適化なし（-O0）、既定（-O3）、Cranelift のバックエンド（--backend fast）で比べ、一部は WebAssembly でも実行しました。
- **すべての入力について証明したこと**:
  - どのビット幅でも、0 でない 2 つの有理数の和と差は、範囲内の正確な値かオーバーフローになります。
  - 0 でない 2 つの有理数の和と差が、約分した後にオーバーフローになるなら、その値を表せる分子と分母の組はありません。
  - 片方が 0 のときにも範囲を検査すれば、全ての和と差が、範囲内の正確な値かオーバーフローになります。
- **範囲を限って確かめたこと**: f16 は、全 65,536 値で表示と解析の往復が一致しました。f32 を経由した f16 の四則は、C のプログラムで全ての組が直接の計算と一致しました。型変換と 10 進数の演算に参照との差はありませんでした。言語仕様の表にある f64 の初等関数は、標本での最大誤差が 0.944 ulp でした。
- **調べていないこと**:
  - x86-64（SSE、F16C、AVX512-FP16）、Linux、Windows
  - f64 と f32 の初等関数の誤差の上限（標本での最大値だけ）
  - f128 と d128 の多数の乱数による試験
  - `Tensor`、`Simd`、FFT、線形代数から呼ぶ演算
  - `const` での 10 進数の計算と BigInt

### Tensor のビューと添字計算

- **調べたコード**: `std/Tensor.tz`、`std/tensor/`、`std/MatrixView.tz`、`std/TensorElement.tt`
- **確かめた性質**: ビューを通した読み書きは、定義どおりの要素を指し、データの範囲内に収まる必要があります。可変ビューは各要素を 1 回だけ指し、形状の積の桁あふれはトラップかエラーになる必要があります。
- **方法**: ビューの範囲検査、アドレス計算、スライスの解決を `std/tensor/` から Lean 4 に書き写し、4〜6 ビットの整数で 4,436,886 件列挙しました。実物は、おもに階数 3 以下、各軸の長さ 0〜3 の全形状と最大 5 種のメモリ配置で動かし、定義から JavaScript と Python で書いた参照実装などと既定（-O3）で比べました。並列関数以外は、最適化なし（-O0）と Cranelift のバックエンド（--backend fast）の全出力も -O3 と一致しました。AddressSanitizer や WebAssembly などでは、抜き出した 114 個の呼び出しを確認しました。
- **すべての入力について証明したこと**:
  - 長さ 0 の軸がなく、計算が桁あふれしなければ、範囲検査が受理することと、全要素がデータの範囲内にあることは同値です。
  - 検査済みのビューから軸の切り出し、反転、ステップ、添字の固定で作ったビューも、データの範囲内に収まります。
  - 元のビューが各要素を 1 回だけ指すなら、切り出し、反転、0 以外のステップ、添字の固定の後も 1 回だけ指します。
  - 有効な要素のアドレスは、折り返す `i64` の計算でも正確な値になります。
- **範囲を限って確かめたこと**: モデルの列挙と、ビュー、ブロードキャスト、添字、演算子、`MatrixView`、並列関数の結果の比較では、差は 0 件でした。集約、集合、統計の小さな入力で残った差は、仕様に書かれた差と、チケットに記録した差だけです。可変ビューの別名を試した 50 本は、借用検査の受理と拒否が期待どおりでした。
- **調べていないこと**:
  - macOS（arm64）以外のネイティブ環境、AVX2・AVX-512 版のカーネル、GPU の経路
  - 階数 5 以上（個別の境界値を除く）と、多くの全列挙での長さ 4 以上の軸
  - 全件での AddressSanitizer と WebAssembly の実行（抜き出しだけ）
  - 初等関数の精度、`*_into` のヒープ確保の有無、`TensorIO`、`RandomTensor` の分布
  - 実物の NumPy との比較（文書の定義とだけ比較）

### 線形代数（Linalg・Blas・Lapack）

- **調べたコード**: `std/Linalg.tz`、`std/Matrix.tz`、`std/Blas.tz`、`std/Lapack.tz`
- **確かめた性質**: 積と縮約は、定義どおりの値と形状を返す必要があります。分解と求解は、文書どおりの精度の結果か `Error` を返し、どの入力でも停止してトラップしない必要があります。
- **方法**: `einsum` の解析と縮約、`diagonal_view` の添字、`cholesky_solve` の形状、LU、`eig`、`svd` を `std/Linalg.tz` から Lean 4 に書き写し、`einsum` は 3 項の 1,088,000 件などを定義と比べました。実物は、Python で求めた期待値と比べました。積は階数 3 以下、長さ 0〜3 の全組と階数 4 の標本を `matmul` などで各 8,225 件、`einsum` は 20,318 件です。整数の積はおもに最適化なし（-O0）と既定（-O3）で、`Blas` と `Lapack` は macOS の Accelerate を使い -O0 で実行しました。
- **すべての入力について証明したこと**:
  - オフセットが `i64` の最小値でなければ、`diagonal_view` が選ぶ対角成分は行列の範囲内です。
  - 右辺が行列なら、`cholesky_solve` の結果の形状は、階数と長さによらず 1 回の求解の形状と一致します。
  - `...` を 1 個含む項の軸参照が全て範囲内になるのは、展開後の `...` の軸数がその項の持つ軸数以下のとき、かつそのときに限ります。
- **範囲を限って確かめたこと**: 整数の積と、`...` の軸数が揃う `einsum` では、差は 0 件でした。求解の残差は、チケットに記録した場合を除き許容範囲内でした。`eigh` は 4 次 59,049 個などで残差が 3e-15 以下でした。16 個の関数の 224 回の結果は、ネイティブと WebAssembly でビット単位で一致しました。
- **調べていないこと**:
  - macOS の Accelerate 以外の BLAS・LAPACK と、長さが 2^31 に近い行列
  - 複素数と `f32` の版（1 本のプログラムと個別の再現だけ）
  - `Matrix.mul`、`matmul_into` の別名、スレッド数の固定、ブロック処理のモデル化
  - 8 次を超える `eig` の精度と、要素の桁が大きく異なる行列の `eig`
  - 極端な桁での `norm`・`cond` と、`lstsq` の値の網羅的な比較

### FFT と多項式

- **調べたコード**: `std/Fft.tz`、`std/Polynomial.tz`、`std/Linalg.tz`、`std/Complex.tz`
- **確かめた性質**: 各変換は、指定した正規化で DFT の定義と一致し、失敗を `Result` で返す必要があります。多項式の演算は係数の定義と一致し、`roots` と `fit` は文書どおりの解を返す必要があります。
- **方法**: `std/Fft.tz` の表、各段、Bluestein、実数変換と、`std/Polynomial.tz` の演算を Lean 4 に書き写し、素数を法とする誤差のない計算で定義と比べました。変換は n = 1〜160 の全基底ベクトルで 77,520 回、多項式の組は Z/3、Z/5、Z/7 で計 70,311,340 組です。実物は、精度を 200 ビット固定小数点の DFT と比べ、軸や長さなどの指定を 1 次元変換で 73,296 通り、多次元変換で 108,888 通り調べました。NaN や非正規化数を含む 255 回の呼び出しは、最適化なし（-O0）、既定（-O3）、--backend fast、WebAssembly で比べました。
- **すべての入力について証明したこと**:
  - 混合基数の各段は、全ての長さで 0 から n - 1 の要素を重複なく 1 回ずつ処理します。
  - 回転因子と、基数 3・5 の定数の読み出しは、全ての長さで表の範囲内です。
  - 桁反転の並べ替えは、正の基数のどの並びでも置換になります。
  - 畳み込み長が 2n - 1 以上なら、Bluestein のフィルターは範囲内に、重複なく書き込まれます。
- **範囲を限って確かめたこと**: モデルが返した値に、定義との差はありませんでした。実物の `f64` の変換の誤差は、最大で入力のノルムの 18.3 × 2^-53 倍でした。255 回の結果は、NaN の内部ビットを除き、全ての設定で一致しました。並列版と逐次版の結果も、試した形状でビット単位で一致しました。
- **調べていないこと**:
  - Linux、Windows、wasm64、スレッドや simd128 を使う WebAssembly
  - 丸め誤差の上限の証明（測定だけで、n > 130 は一部の出力だけ）
  - 変換の値についての全ての長さでの証明（n > 160 は乱数ベクトルだけ）
  - 6,561 点を超える変換の精度と、実行速度（n log n の計算量）
  - Z/7 での 5 係数の除数と、全件での AddressSanitizer（255 回のうち 10 回だけ）

## 8. コレクション・文字列・直列化

### 順序付きコレクション（Map・Set・優先度付きキュー）

- **調べたコード**: `std/Map.tz`、`std/Set.tz`、`std/PriorityQueue.tz`、`std/Monoids.tz`、`std/Json.tz`、`src/llvm_bulk.rs`
- **確かめた性質**: 操作のたびに、分割した配列（チャンク）の大きさの規則とヒープの順序が保たれ、内容が整列済みの連想リストと一致すること。キー、値、要素が 1 回だけ解放されること。
- **方法**: 操作を Lean 4 に書き写し、`Map` と `Set` は 5 通りの小さい定数で 14〜21 件まで、`PriorityQueue` は 6〜9 件までの全状態に全操作を適用しました。定数だけを変えた `Map` と `Set` のコピーとは、76 個の照合値が全て一致しました。変更のないライブラリでは、操作列 224,804,618 本を配列による実装と比べました。このうち 1,586,146 本は既定（-O3）、AddressSanitizer、Cranelift のバックエンド（--backend fast）、WebAssembly で、残りは既定だけで実行しました。
- **すべての入力について証明したこと**:
  - チャンクの大きさのモデルでは、拡大、分割、併合、削除と、和・積・差の一括構築は、どの大きさでもチャンクの規則を保ちます。
  - チャンクの規則が成り立てば、n 件のときのチャンク数は 2n/257 + 1 以下です。
  - 重複のない整列済みの整数の列の二分探索は、どの長さでも、キーの位置か、順序を保つ挿入位置を返します。
  - 64 ビットの折り返す加算と乗算は結合的です。
- **範囲を限って確かめたこと**: 列挙と実行の範囲で、内容の誤りとチャンクの規則の違反はありませんでした。整数の優先度では、ヒープの順序も保たれました。3,201 本の操作列で、解放は 1 回ずつでした。1 操作の時間が件数に比例しないことを、100 万件までの CPU 時間で確認しました。
- **調べていないこと**:
  - wasm64、スレッド付き WebAssembly、x86-64、Linux、Windows
  - メモリ確保の失敗とメモリ使用量
  - 4,349 件を超える内容の照合と、検索時間が log n に比例することの計測
  - ソースの処理が、証明したチャンクの変化と一致することの証明（比較だけ）
  - 副作用のある利用者定義の `Ord`（一部の例だけ）

### HashMap・HashSet・SyncMap

- **調べたコード**: `std/HashMap.tz`、`std/HashSet.tz`、`std/SyncMap.tz`、`src/llvm_hash.rs`、`src/derive.rs`、`src/llvm_bulk.rs`
- **確かめた性質**: 各操作の結果と反復順序は、連想リストで書いた参照実装と一致する必要があります。等しいキーは等しいハッシュ値を持ち、NaN のキーはトラップする必要があります。
- **方法**: ハッシュ表の探索、拡張、削除を std/HashMap.tz から Lean 4 に書き写し、到達する全状態を調べました（5 キーと 16 個の理想位置で 15,135,312 状態、6 キーは配置の 6 分の 1）。実物とは、キー 3～5 個で長さ 3～4 の操作列の結果（5 個のときは配置の 50 分の 1）を -O0、-O3、--backend fast、WebAssembly で比べました。API と型の組 763 本、借用の検査のプログラム 1,258 本（うち 30 本は検査として無効）、乱数の関数 975 個も調べました。
- **すべての入力について証明したこと**:
  - 使用率が 1/2 以下でサイズが 2^31 以下の表では、サイズで選んだスロットの整数幅に、すべての添字が収まります。
  - 使用率が 1/2 以下でサイズが 1 以上の表には、必ず空きスロットがあります（探索が終わるための条件です）。
  - n 件分の容量を確保した表は、n 件目の挿入まで拡張の条件を満たしません。
  - 要素数が 2^60 以下なら、その 2 倍は 2^61 以下です。
- **範囲を限って確かめたこと**: 列挙した状態では、検索、順序、使用率に参照実装との違いがありませんでした。decimal32 の全 2^32 通りの符号化で、正規形に違反はありませんでした。SyncMap は長さ 5 までの全操作列 111,110 本で参照実装と一致しました。
- **調べていないこと**:
  - 17 個以上の理想位置での削除、6 キーの配置の残り 6 分の 5、8 バイト幅のスロットの実行
  - decimal64、decimal128、f128 の等値とハッシュの全数検査（標本だけ）
  - SyncMap の公平性、弱いメモリ順序、ThreadSanitizer での実行
  - Linux、Windows、x86-64 での実行
  - マップの JSON と CBOR の符号化（一部を読んだだけ）、randomized の乱数の質

### Vec・SmallVec・Arena・固定長配列

- **調べたコード**: `std/Vec.tz`、`std/SmallVec.tz`、`std/SmallBytes.tz`、`std/Arena.tz`、`std/BumpArena.tz`、`src/llvm_bulk.rs`、`src/llvm/emitter_expr.rs`
- **確かめた性質**: 各操作の結果はリストと同じになり、範囲外の添字はトラップします。`Arena` の古いハンドルは別の値を指さず、`BumpArena` の領域は重なりません。
- **方法**: 範囲検査、`SmallVec`、`Arena`、`BumpArena`、値渡しの規則などを 9 つの Lean 4 モデルに書きました。操作列は `SmallVec` が 5 操作、`Arena` が 8 操作（最大 39,636,252 列）、`BumpArena` が 5 操作（1,048,576 列）までです。実物では、`Vec` の 3 操作の全列（`i64` で 125,000 列）などを、-O0、-O3、AddressSanitizer、Cranelift のバックエンド（--backend fast）、WebAssembly の最大 8 設定で比べました。
- **すべての入力について証明したこと**:
  - 添字とスライスの検査は、長さが 2^63-1 未満なら、すべての 64 ビット入力で、桁あふれのない整数での範囲条件と一致します。
  - `BumpArena` の高速経路が返す領域は、どのサイズでも、16 バイトまでのどの整列でも、現在のチャンクの中に収まります。
  - 固定長配列をポインターで渡しても、呼び出し先は評価時の値を読みます（借用検査が競合を拒否する前提）。
  - `Vec` の容量を増やす計算の結果は、負でないどの 64 ビットの入力でも、要求数と現在の容量を下回りません。
- **範囲を限って確かめたこと**: ネイティブと Cranelift の試験では、メモリの誤り、解放漏れ、誤った値は見つかりませんでした。`Arena` の古いハンドルが別の値に届く操作列も、上限内ではありませんでした。
- **調べていないこと**:
  - macOS（arm64）と wasm32 以外での実行（x86-64、Windows、wasm64 など）
  - 既定と計数用を除く `--allocator` の設定
  - `Arena` のスロットの実際の廃止（2^63 回の削除）と ID の枯渇
  - 操作の途中でメモリ確保に失敗する場合
  - `Copy` でない要素を持つ固定長配列の値渡しの組み合わせ

### 配列、リスト、Vec、反復子の API

- **調べたコード**: `std/Array.tz`、`std/List.tz`、`std/Vec.tz`、`std/Iter.tz`、`std/Seq.tz`、`std/Parallel.tz`、`src/llvm_bulk.rs`
- **確かめた性質**: 公開関数は、空の入力や範囲外の引数でも、仕様どおりの値かトラップになる必要があります。整列の順序、コールバックの呼び出し順、計算量も、仕様の記述と一致する必要があります。
- **方法**: Array・List の 132 関数と、Vec・その場更新の 98 関数の期待値を、仕様から Lean 4 で書きました。整列は実装から書き写し、3 種のキーの長さ 0～9 の全配列で 236,192 回調べました。実物は、{0,1,2} の長さ 0～5 の全配列と小さな引数で 37,849 件、Vec などを 13,195 件比べました（関数と設定の組ごとに 1 件）。Iter、Seq、Parallel も別に比べました。-O0、-O3、AddressSanitizer、Cranelift のバックエンド、WebAssembly を使いました。
- **範囲を限って確かめたこと**: Array・List・Vec の表の比較では、ビルドできた全件で値とトラップが参照と一致しました。整列のモデルは、NaN のないキーの列挙で誤りが 0 件でした。矛盾した比較関数を渡しても、範囲外アクセスは見つかりませんでした。
- **調べていないこと**:
  - x86-64（SIMD 処理の切り替えを含む）、Linux、Windows
  - wasm64、WebAssembly のスレッド、GPU、WebAssembly での 32 MiB 以上の i64 配列の並列処理
  - 長さに上限のない証明と、衝突を狙ったハッシュ入力
  - Iter のアダプター 3 段の全組み合わせ（13,500 通りのうち 240 通りだけ）
  - 並列関数の実行順序の探索と、複数の区間が同時に失敗したときのトラップの選択

### 反復子と遅延シーケンス（Iter・Seq）

- **調べたコード**: `std/Iter.tz`、`std/Seq.tz`、`src/fusion_law.rs`、`src/computation.rs`、`src/llvm/emitter_builtins.rs`、`src/runtime/closure.ll`、`src/check.rs`
- **確かめた性質**: パイプラインの値は同じリスト処理の値と一致し、要素の取り出し、コールバック、解放は、要素が要求された順に起きる必要があります。終端や `break` の後に `next` を呼んではならず、各要素は 1 回だけ解放されなければなりません。
- **方法**: 標準ライブラリの反復子から、アダプターの 13 形（利用者定義の 1 形を含む）と 16 種類の消費側を Lean 4 に書き写しました。仕様から書いた意味とは、`for` で深さ 3 以下の 1,948,160 件（同じ条件を 2 回ずつ数えた値）を比べました。実コンパイラでは 3,296 個の関数のログを、最適化なし（-O0）、既定（-O3）、Cranelift のバックエンド（--backend fast）、WebAssembly のうち 1〜4 通りで比べました。`Seq` の状態の複製と解放、`Iter.unfold` のコピー量もモデル化しました。
- **すべての入力について証明したこと**:
  - モデルでは、`Seq` の状態を持つ箱を捕捉していない関数値は、何回呼んでも、複製に失敗しません。
  - モデルでは、1 回だけ呼ばれ、その呼び出しへ環境が移動される関数値は、捕捉した資源をそれぞれ 1 回だけ解放します。
  - モデルでは、捕捉した値が `Seq` の箱 1 個だけで、箱に複製関数があり、状態が解放の必要な資源を持たなければ、何回呼んでも複製に失敗しません。
- **範囲を限って確かめたこと**: 列挙した範囲では、値と順序の違いも二重解放も 0 件でした。22 種類の要素型の比較 4,928 回（テスト自身が起こすトラップ 2 件を除く）と、期待するログを手で書いた 30 プログラムでも、違いは見つかりませんでした。貸し出しの規則で拒否すべき 747 プログラムは、全て拒否されました。
- **調べていないこと**:
  - macOS arm64 以外のネイティブ環境（x86-64 のベクトルの整列を含む）、wasm64、WebAssembly のスレッド
  - `for` 以外の消費側と、終端後に再び値を返す入力の、仕様から書いた意味との比較（実装の写しとの比較だけ）
  - 深さ 4 以上のパイプラインと長い入力（深さ 3 の実行は 97 本ごとに 1 本）
  - `const` 評価でのシーケンス、確保の失敗、プリエンプションのある tzroutine
  - `yield` をあらゆる文の位置に置く生成（利用者のビルダーは数本だけ）

### 正規表現（Regex）と Unicode の表

- **調べたコード**: `std/Regex.tz`、`std/Unicode.tz`、`src/llvm_bytes_search.rs`
- **確かめた性質**: 全ての検索関数は、RE2 や Rust の regex と同じ左端優先の一致を返す必要があります。高速化の経路は結果を変えず、1 回の探索時間は入力の長さに比例する必要があります。
- **方法**: Regex.tz の Pike VM とバイト単位の DFA を Lean 4 に書き写しました。基本構文は大きさ 3〜5 の全パターンと大きさ 6 の 600 分割中 90 分割、表明・改行・UTF-8 は大きさ 3〜4 の全パターンを列挙し、短いテキストとの 15,148,246 組で実物とモデルを比べ、説明できない違いは 0 件でした。モデルにない高速化は、乱数の 195,880 件で、高速化を通らない同じ意味のパターンと比べました。別の 1,200 パターンは -O3、AddressSanitizer、Cranelift、WebAssembly で結果が一致しました。
- **すべての入力について証明したこと**:
  - 本体が空文字列に一致しないループでは、x* と x+ が候補を試す順序は RE2・Rust の構成と同じです。
  - x* の順序が RE2・Rust と同じになるのは、本体の最初の空の経路より後に文字を読む経路がないときに限ります。
  - x* を (x+)? として組み立てると、どの本体でも RE2・Rust の構成と同じ順序になります。
- **範囲を限って確かめたこと**: 空文字列に一致しうる本体のループを含まないパターンでは、列挙の範囲で RE2・Rust の構成との違いは見つかりませんでした。40 種類の Unicode プロパティは、17.0 で割り当て済みの全スカラー値で V8 の結果と一致しました。
- **調べていないこと**:
  - wasm64、x86-64、Windows
  - RE2 本体との比較（Rust の regex と V8 だけを使用）
  - プリフィルターと遅延 DFA のキャッシュのモデル（比較試験だけ）
  - 大きさ 6 の残り 510 分割、表明・改行・UTF-8 の大きさ 5 以上のパターン
  - 約 400 万単位を超えるテキスト、1 つの Regex の並行利用、to_title・case_fold・category

### 文字列の内部表現と操作

- **調べたコード**: `src/llvm_strings.rs`、`src/runtime/string_compact.ll`、`src/llvm/emitter_expr.rs`、`src/const_machine.rs`、`std/String.tz`
- **確かめた性質**: 文字列の値と操作の結果は、内部表現（短い文字列の埋め込み、Latin-1、UTF-16、ビュー、静的データ）によって変わらず、解放済みのメモリを読まないことが必要です。
- **方法**: 16 バイトの記述子、検索の手順、連結と split で新しい文字列を作らない最適化の条件を Lean 4 に書き写しました。記述子は 12,559,767 件、検索は 20,300,892 件を列挙し、最適化の条件の 737 本は実物でも実行しました。実物の操作は JavaScript と比べました（6 文字種の短い文字列の組 3,148,200 件、詰め物で境界をずらした 8,906,934 件など）。構成は -O0、-O3、AddressSanitizer、--backend fast、wasm32 で、項目により異なります。乱数で生成した 15,771 本も実行しました。
- **すべての入力について証明したこと**:
  - 記述子に埋め込む Latin-1 文字列の符号化は、すべての内容と長さ 1〜15 で、内容を保ち、余りを 0 で埋めます。
  - 同じ形式（Latin-1 か UTF-16）で埋め込んだ文字列どうしの等しさは、すべての内容で、記述子の 16 バイトの比較と一致します。
  - 64 ビット語をまとめて調べる検索の判定は、すべての語で、0 のレーンだけに印を付けます（8 ビットと 16 ビット）。
- **範囲を限って確かめたこと**: 比較・検索・分割・置換・切り出し・UTF-8 との変換を単独で試した範囲では、表現と長さの組によらず、結果が JavaScript などの基準と一致しました。追記は、別名や静的データがある例でも元の値を変えませんでした。
- **調べていないこと**:
  - arm64 macOS 以外のホスト、x86-64 専用の検索処理、wasm64
  - 実際のブロック幅（8 と 16）での検索手順の証明（モデルの幅は 1〜4）
  - ホストとの境界を渡る文字列、ZString、tzroutine や Parallel で共有する文字列
  - 文字列操作での --debug-output、--overflow-report、--lto の指定
  - 220 単位を超える文字列の検索と、native でのメモリ確保の失敗

### バイト列、UTF-8、Unicode、チェックサム

- **調べたコード**: `std/Bytes.tz`、`std/ByteWriter.tz`、`std/Unicode.tz`、`std/Checksum.tz`、`std/Format.tz`、`src/llvm_bytes_search.rs`、`src/runtime`
- **確かめた性質**: バイト列の読み書き、検索、UTF-8 の検証、チェックサムは、どの長さと位置でも素朴な処理と同じ結果になる必要があります。Unicode の分割と正規化は、規格の規則に従う必要があります。
- **方法**: 範囲検査、整数の解析、Unicode の分割と正規化を Lean 4 に書き写しました。文字の分類を並べた列を列挙し、書記素は長さ 5 以下の 1,508,598 列、単語は長さ 5 以下の 2,613,660 列、正規化は長さ 7 以下の 960,800 列を調べました。実物の関数は、素朴な参照実装と 135,037,806 回比べ（-O0、-O3、AddressSanitizer、Cranelift のバックエンド）、WebAssembly でも 4,766,581 回比べました。Unicode の表は ICU と Perl のデータと比べました。
- **すべての入力について証明したこと**:
  - 2・4・8 バイトの読み取りの範囲検査は、位置が 0 以上で、読み取りの終わりが長さ以下のときだけ通ります。
  - read_u64 と read_i64 の桁あふれの判定は、どの長さのテキストでも厳密です。read_hex の 1 桁ごとの判定も、全ての 64 ビット値で厳密です。
  - ASCII の大文字を小文字にする処理は、全バイト値で大文字だけを変換します。
  - スカラー版の Adler-32 の計算は、剰余を取るまでの 5,552 バイト以内で 32 ビットの範囲を超えません。
- **範囲を限って確かめたこと**: バイト列、UTF-8、チェックサムの関数は、比較した入力で参照実装と一致しました。所有者を変更しながらビューを使う 465 本では、AddressSanitizer の報告がありませんでした。ICU・Perl との差は、Unicode の版の違いと判断しました。
- **調べていないこと**:
  - Windows、Linux、wasm64、x86-64（チェックサムを除く）、AVX2 と SSE4.2 の指定
  - 検索と UTF-8 検証のモデル化（実行の比較だけ）
  - Unicode 17.0 の公式データとの照合（データが手元になかったため）
  - 70,000 バイトを超える入力（チェックサムと計算量の測定を除く）
  - クロージャ、レコード、チャネル、タスクに格納したビュー

### JSON・CBOR・テンソルファイルの読み書き

- **調べたコード**: `std/Json.tz`、`std/Cbor.tz`、`std/TensorCodec.tz`、`std/TensorIO.tz`、`std/ByteWriter.tz`、`src/derive.rs`
- **確かめた性質**: 書いた値は読み戻せます。復号は規格どおりの入力だけを受け付け、不正な入力にはトラップせずに、最初の誤りの位置を持つエラーを返します。
- **方法**: JSON の構文解析、表の 1 行、Huffman 符号の検査、形の積を Lean 4 に、CBOR の先頭部を F* に書き写しました。JSON は 8 記号で長さ 8 までの 19,173,961 文字列、6 記号で長さ 10 までの 72,559,411 文字列などを列挙し、実物の判定と比べました。さらに、乱数の JSON 600,000 個を 56 の型で読み、CBOR は Python、DEFLATE は zlib と比べました。既定の設定で実行し、一部だけ AddressSanitizer と WebAssembly を使いました。
- **すべての入力について証明したこと**:
  - CBOR の先頭部は、主型 0〜6 と 2^64 未満の全引数で読み戻せ、受理される表現の中で最短です（算術モデル）。
  - JSON の空白、16 進数字、エスケープ文字の判定は、256 通りのすべてのバイトで定義と一致します。
  - 形の積の計算では、上限の検査を通った 1 回の乗算の結果は、上限を超えません。
- **範囲を限って確かめたこと**: 木を作る `Json.parse` は、列挙した全文字列で、受理と誤りの位置が参照と一致しました。壊れた入力の 300 回の呼び出しでは、トラップもメモリの誤りも解放漏れもありませんでした。
- **調べていないこと**:
  - Windows と wasm64 での実行、AddressSanitizer と -O0 の組み合わせ
  - CBOR の先頭部以外、逐次ライター、`derive` で生成した復号のモデル化
  - 64 MiB 近い JSON 本文（Safetensors のヘッダーを除く）
  - `mmap` 中に切り詰められるファイル
  - `fix64`・`fix128`、`ByteWriter.f64`、`Format` の独立した参照との比較

## 9. 並行処理のランタイム

### チャンネルと select の実行時処理

- **調べたコード**: `src/runtime/tzroutine.c`、`src/runtime/task-wasm-threads.c`、`src/select.rs`、`src/llvm_select.rs`、`src/llvm_channel.rs`、`src/ranges_flow.rs`、`std/DataChannel.tz`
- **確かめた性質**: 送った値は失われず、重複せず、送信者ごとの順序で届く必要があります。完了できる送受信と select は必ず完了し、select はアームを 1 つだけ実行する必要があります。
- **方法**: C の実装をロックとアトミック操作の単位で Lean 4 に書き写し、Channel と select の 390,855 本（2～4 タスク、2 チャンネルまで、容量 0～2）と DataChannel の 4,452 本の全実行順を調べました（前者の一部は標本で、結果が同じとみなした実行順は省きました）。select の添字の解析と WebAssembly スレッドの待機もモデル化しました。Channel の C の実装は実行順を乱して 691,300 回動かし、モデルと比べました。生成した select は -O0、-O3、WebAssembly、AddressSanitizer などで動かしました。
- **すべての入力について証明したこと**:
  - when を使わない select では、解析が範囲内と判定した添字は、モデルの中で必ず範囲内です。
  - when で飛ばす経路を合流させる修正案の規則（未実装）では、when があっても、範囲内と判定した添字はモデルの中で必ず範囲内です。
  - 乱数生成器のモデルで、2 択の最初の選択を決めるビットは、シードの 9 個のビットのパリティです（全 64 ビット値）。
- **範囲を限って確かめたこと**: 列挙した Channel と DataChannel のプログラムでは、値の消失、重複、順序の入れ替わり、起こし忘れ、二重の再開は見つかりませんでした。Channel の C の実装の結果はすべてモデルの結果の集合に入りました。負荷テストでは、ThreadSanitizer と AddressSanitizer の報告がありませんでした。
- **調べていないこと**:
  - Windows、Linux、x86-64、wasm64 での実行
  - 3 つ以上のチャンネル、3 以上の容量、2 つ以上の操作をする 4 タスク以上
  - 弱いメモリ順序、タイマー、Context のモデル化（ソースの読解とテストだけ）
  - DataChannel のモデルと C の実装の、実行による比較（ソースを読んだだけ）
  - ジェネリック関数やクロージャの中の select、WebAssembly スレッドの仕事の失敗と close

### ロックと同期の型

- **調べたコード**: `src/runtime/tzroutine.c`、`src/runtime/trap.c`、`src/llvm_sync.rs`、`src/llvm_wait.rs`、`src/llvm_domain.rs`、`std/RwMutex.tz`、`std/OnceValue.tz`
- **確かめた性質**: 排他は破れず、起床の通知は失われず、`Once` は 1 回だけ実行されます。デッドロックは、誰も起こせない待ちのときだけ報告されます。
- **方法**: C ランタイムの同期処理を、アトミック操作 1 回を 1 手とする Lean 4 モデルに書き写しました。2〜5 スレッド、1〜6 周の 53 構成で、全実行順序の 33,988,635 状態を調べました。メモリ順序、デッドロック判定、保持中のロックの一覧は別のモデルです。実物の C 関数の実行記録 344,000 回分をモデルで再生しました。ランタイム全体の負荷試験 23,508 周には、AddressSanitizer と ThreadSanitizer も使いました。
- **すべての入力について証明したこと**:
  - 待ち行列は、どの長さでも、追加、起床、取り外しのあとに先頭からの順序と末尾のポインターを正しく保ちます。
  - 1 個だけ起こす操作は、同じアドレスを待つ最も古い待機者を選びます。
  - `Domain.run` のように保持中のロックの一覧を入口の深さまで戻すと、外側の呼び出しのロックは、どの一覧でも残ります。
  - `Semaphore` の 64 ビットの残数は、取得と返却の条件を守る限り、容量を超えず、桁あふれもしません。
- **範囲を限って確かめたこと**: 調べた構成では、排他の破れも許可数の誤りもなく、`Once` の二重実行もありませんでした。アトミック演算 1,074,536 回は、6 つの実行設定で参照実装と一致しました。
- **調べていないこと**:
  - Linux と Windows（実装を読んだだけ）、x86-64 での実行
  - スレッドを使う WebAssembly（実装を読んだだけ）
  - 6 スレッド以上の実行順序
  - `RwMutex` の読み手 2・書き手 2 と、`Cond` の 2 対 2 を、それぞれ 2 周する構成
  - スケジューラーの内部と、同期処理の途中のプリエンプションのモデル化

### tzroutine のスケジューラーとタイマー

- **調べたコード**: `src/runtime/tzroutine.c`、`src/runtime/net.c`、`src/runtime/os.c`、`src/runtime/io.c`、`src/llvm_preempt.rs`
- **確かめた性質**: 実行可能な tzroutine は必ずいつか実行され、1 回の起床につき 1 回だけ動く必要があります。タイマーは期限より前に発火せず、ソケットの準備完了の通知は失われてはなりません。
- **方法**: tzroutine.c の待機と起床、実行待ちの環、タイマー、ソケット待ち、デッドロック検出、Linux 用ロックを 7 個の Lean 4 モデルに書き写し、状態を探索しました（一部は上限で打ち切り）。スケジューラーは tzroutine 2〜3 個、プロセッサー 1〜2 個で調べました。環は 38,400 プログラム、タイマーのヒープは長さ 7 以下の全 990,727,144 操作列です。環の 2,400,000 操作とタイマーの 3,929,276 操作では、実物とモデルを比べました。乱数のプログラムを ThreadSanitizer でも実行し、tzroutine の起動方法の 95 プログラムを -O0 と -O3 で確かめました。
- **範囲を限って確かめたこと**: 探索した範囲では、環での消失や重複、タイマーの早すぎる発火や順序の誤りは見つかりませんでした。スケジューラーのモデルに修正案を入れると、列挙した範囲で違反は 0 件でした。実物の試験で記録したロックの取得順序にも、循環は見つかりませんでした。
- **調べていないこと**:
  - Linux（epoll、io_uring、futex）と Windows での実行（ソースを読んだだけ）
  - 実機の x86-64（Rosetta 2 で小さな再現試験を 1 種類実行しただけ）
  - WebAssembly と JSPI のスケジューラー、スレッドの確保失敗、記述子とポートの枯渇
  - 弱いメモリ順序（全モデルが逐次一貫性を仮定）、extern のコールバックと connect のモデル
  - プロセッサー 2 個・操作 2 個以下での修正前のコードの全列挙（40 分割中 3 だけ実行）

### 標準ライブラリの並行処理

- **調べたコード**: `std/Context.tz`、`std/ErrGroup.tz`、`std/Job.tz`、`std/SyncMap.tz`、`src/runtime/tzroutine.c`、`src/llvm_concurrency.rs`、`src/llvm_parallel.rs`
- **確かめた性質**: 取り消しと期限は子孫へ伝わり、結果とエラーは 1 度だけ届く必要があります。並列処理は各要素を 1 度ずつ処理し、main などの境界は起動した tzroutine をすべて待つ必要があります。
- **方法**: Context・ErrGroup・Job・SyncMap の手順と、並列処理の分割式を Lean 4 に書き写しました。全実行順を、Context は 608 と 8,272 構成、ErrGroup は 3 関数までの 620 構成、Job は 6 手順、SyncMap は 2 キーの 44,048 通りで探索しました。実物では、期待値を求めたプログラムを -O0、-O3、Cranelift のバックエンド（--backend fast）で実行し、一部は AddressSanitizer と WebAssembly でも実行しました。境界の待ち合わせは、645 本の生成コードと 163 形式の実行で調べました。
- **すべての入力について証明したこと**:
  - 並列処理の分割では、すべての要素数とチャンク数（1 以上）で、各添字がちょうど 1 つのチャンクに入ります。
  - チャンクの大きさの差は、すべての要素数とチャンク数（1 以上）で 1 以下です。
  - 分割の 64 ビット演算は、要素数が 2^63 未満でチャンク数が 1,024 以下なら桁あふれしません。
- **範囲を限って確かめたこと**: 探索した範囲では、SyncMap の結果は逐次に実行した結果のどれかと一致し、ErrGroup と Job のモデルに結果の欠落も上限の超過もありませんでした。OnceValue・Timer・Ticker は、実行した例で期待値と一致しました。
- **調べていないこと**:
  - Linux と Windows、--trap-mode return での Seq、tsuzuri bench の待ち合わせ
  - Timer・Ticker・OnceValue・DataChannel と WebAssembly ワーカーの通信のモデル
  - 2 段より深い Context の親子と、3 つ以上の tzroutine が使う Context
  - SyncMap のロック中に同じ SyncMap を使う Eq・Hash・Drop
  - RwMutex・Cond・WaitGroup・Channel の内部（正しく動く前提でモデル化）

## 10. 入出力とそのほかの標準ライブラリ

### 乱数・パス・アドレス・書式指定

- **調べたコード**: `std/Random.tz`、`std/RandomTensor.tz`、`std/Path.tz`、`std/Net.tz`、`std/Format.tz`、`std/Gen.tz`、`src/lexer.rs`
- **確かめた性質**: 乱数は文書どおりの範囲と分布に従います。パス、IP アドレス、書式指定の解析と出力は、文書と RFC の定義に一致します。
- **方法**: 範囲つき乱数、並べ替え、二項分布、IP アドレス、パス、書式指定などを Lean 4 に、範囲つき乱数の方式を F* にも書き写しました。乱数は 8 ビットに縮めて 32,640 範囲の 8,355,840 回を、書式は長さ 5 までの 111,111 個を列挙しました。実物では、IP アドレス 111,819 個を Python と比べ、13 関数の 48 組の分布を各 5,000 万回の抽出で検定しました。主に最適化なし（-O0）か -O3 で、一部は Cranelift のバックエンド（--backend fast）と WebAssembly でも実行しました。
- **すべての入力について証明したこと**:
  - 範囲つき整数乱数の方式では、語長と範囲の幅によらず、採用される入力の個数がどの値でも同じです。
  - 同じ方式の結果は必ず範囲の幅より小さく、除算を省く近道は結果を変えません。
- **範囲を限って確かめたこと**: 7 要素までの並べ替えは、理想的な乱数列からすべての順序が 1 回ずつ出ました。パス 5,461 個と IP アドレスは参照と一致しました。48 組の分布の検定では、この抽出数でのずれは検出されませんでした。
- **調べていないこと**:
  - x86-64、Linux、Windows、wasm64 での実行
  - PCG64 自体の品質と、生の乱数列の一様性
  - `Time` のタイマーと期限、ソケット、`Env.cwd`・`Env.exe`・`Env.os`、`Test`、`Bench`
  - 検定した 48 組以外の分布のパラメーター（範囲の端の一部を除く）
  - 利用者定義型を入れ子にした文字列補間、`Complex` の一部の値以外の計算

### バッファ付き入出力・ファイル・プロセス・ソケット

- **調べたコード**: `std/BufIo.tz`、`std/File.tz`、`std/Process.tz`、`std/Net.tz`、`src/runtime/io.c`、`src/runtime/os.c`、`src/runtime/os-wasi.c`
- **確かめた性質**: 読み書きが途中で分割されても、バイト列は欠落・重複せず、順序どおりに届く必要があります。OS 操作の失敗は、プロセスの終了ではなく、文書どおりのエラー値で返る必要があります。
- **方法**: BufIo、IO.gets、標準入出力のエラー処理、SIGPIPE の設定を Lean 4 に書き写しました。BufIo は容量 1～3、3 種の文字による 0～5 バイトのデータ、1 回の呼び出しにつきエラー 1 回以下で、不変条件を満たす全状態から読み取り 1,068,118 回と書き込み 3,292 回を列挙しました。実物の BufIo とは、6 操作のプログラム 2,417,772 本の結果を、既定のビルド、-O0、WebAssembly（wasm32）でハッシュ 30 個により照合しました。行の入力 16,188 行と、ファイルなどの 523 操作はネイティブと WASI で実行しました。
- **すべての入力について証明したこと**:
  - 呼び出しの前にエラー状態を消す修正案のモデルでは、出力の成否がその呼び出し自身の書き込みの成否と一致します（現在の実装の性質ではありません）。
  - 同じ修正案のモデルでは、残りの行がないときの成功した読み取りは、必ず入力の終端を返します。
- **範囲を限って確かめたこと**: 途中でエラーが起きない読み取りと、BufWriter の書き込みでは、列挙した範囲で欠落・重複・順序の誤りがありませんでした。ソケットの双方向通信、タイムアウト、計約 47 MB の転送も、試したプログラムでは期待どおりでした。
- **調べていないこと**:
  - Linux と Windows での実行（Linux 用の Process.run の行だけは macOS でコンパイルして確認）
  - net.c のモデル化と、名前解決、IPv6、Unix ソケット、`*_ctx` の呼び出しの実行
  - 実際のディスク満杯、EIO、EINTR と、1 GiB を超える File.read_all
  - 読み取り権限のないディレクトリなど、ファイルの権限の違い
  - WebAssembly の threads ビルド、ブラウザーの入出力ホスト、Node.js（JSPI）のソケット

### ソケット通信とアドレスの解析

- **調べたコード**: `std/Net.tz`、`src/runtime/net.c`、`src/runtime/tzroutine.c`、`src/runtime/bindings-net.mjs`
- **確かめた性質**: データが分割や遅延を受けても、バイト列は欠落・重複せず順に届く必要があります。期限切れ、キャンセル、別の tzroutine による close では、待機が文書どおりの結果で終わる必要があります。
- **方法**: net.c の読み書きと接続の受け付け、ハンドル表、アドレスの解析、WebAssembly 用の接続コードの待機を Lean 4 に書き写しました。読み書きは定数を縮小して 5,901,984 通り、アドレスは 60,381,728 文字列を列挙し、どちらも実物の結果と一致しました。WebAssembly 用の待機は長さ 6 までの応答の列を列挙し、長さ 4 までは実物と一致しました。ハンドル表は、3 タスクの 120 構成のうち 111 構成で全状態を調べました。同じプログラムをネイティブ（-O0、-O3、Cranelift のバックエンド（--backend fast））と wasm32（-O0、-O3）で実行し、結果を比べました。
- **すべての入力について証明したこと**:
  - write のループのモデルでは、送信済みのバイト列は常に元のデータの先頭部分であり、成功したときは全データと一致します。
- **範囲を限って確かめたこと**: 列挙した読み書きでは、バイトの欠落と重複は 0 件でした。ハンドル表の調べた状態にも、別のソケットの操作や二重の close はありませんでした。アドレスの解析は、列挙した全文字列で文法と一致しました。接続 4,000 本の待機と、記述子を 64 個に制限した試験も、期待どおりでした。
- **調べていないこと**:
  - Linux と Windows での実行（epoll、Winsock）、ブラウザー
  - 3 タスクのハンドル表の残り 9 構成、ハンドル表と実物の自動比較（ソースとの照合とストレス試験だけ）
  - 2 GiB を超える 1 個のデータの送信、31 ビットの世代番号の一周、ThreadSanitizer
  - WebAssembly 用の接続コードの accept、connect、データグラムのモデル化（実行しただけ）
  - with_* に渡した処理の中でのトラップ、localhost の名前解決がまれに止まる原因

### プログラム引数・ディレクトリ・アプリのバンドル

- **調べたコード**: `src/runtime/arguments-split.h`、`src/runtime/arguments.c`、`src/runtime/os.c`、`src/runtime/os-windows.h`、`src/plist.rs`、`src/app_bundle.rs`、`src/winres.rs`
- **確かめた性質**: 引数は、分割と文字コードの変換の後も、文書どおりの値で届く必要があります。バンドルの生成は、失敗しても既存の出力を壊さず、不正な入力を診断で報告する必要があります。
- **方法**: Windows の引数の分割、UTF-8 の変換、plist のエスケープ、バンドルの公開手順、リンクの検査を Lean 4 に書き写しました。分割は 5 文字による 9 文字以下の全 2,441,406 文字列で、実物の C と一致しました。実物の main args と Env.args は、引数の並び 1,209 件を -O0 と -O3 で実行しました。plist は、乱数の文書 20,000 件の出力と 140,072 件の読み取りを Core Foundation と比べました。Windows リソースは、.res と .ico を変形した 215,542 件を読み込み処理に渡しました。
- **すべての入力について証明したこと**:
  - plist のエスケープのモデルでは、XML で使える文字だけの文字列は、書いて読み戻すと元に戻ります。
  - 同じモデルでは、異なる文字列のエスケープ結果は必ず異なり、長さは元の 5 倍以下です。
- **範囲を限って確かめたこと**: 引用符で囲んで分割し直すと、列挙した 3,820,909 件と乱数の 1,000,000 件が元に戻りました。引数の受け取りと、乱数の木 120 個の Dir.walk に誤りはありませんでした。plist の出力は、深さ 9 以上の <data> を除いて一致しました。Windows リソースの読み込みでは、パニックは 0 件でした。
- **調べていないこと**:
  - Windows での実行（実物の UCRT、リンカー、長いパス、アイコン）と Linux
  - 実物の codesign、notarytool、stapler（署名は代役のプログラムで確認）
  - リンクや権限のない exFAT などのファイルシステム、UTF-8 でないファイル名
  - OS が実際に返す EINTR（エラーを注入して確認しただけ）
  - Dir.walk の途中で消えるエントリと、バンドルの公開中に起きるディスク障害の列挙

## 11. コマンドとツール

### 差分解析・ビルドキャッシュ・IR の分割と統合

- **調べたコード**: `src/check_incremental.rs`、`src/ownership.rs`、`src/ownership/call_facts.rs`、`src/llvm_dedup.rs`、`src/llvm_split.rs`、`src/cache.rs`、`src/package_summary.rs`
- **確かめた性質**: 編集後の差分解析、キャッシュ、IR の分割と関数の統合を使っても、診断・警告・終了コード・実行結果・知識グラフが、空のキャッシュからの完全なビルドと一致する必要があります。
- **方法**: 差分解析の再利用条件と関数の統合条件を Lean 4 に書き写しました。前者は、3 関数のプログラム 32,768 本のうち受理される 3,420 本に、1 関数の編集 328,320 通りを試し、後者は 68,590 組を列挙しました。実物では、差分解析と完全な解析を 4,496 状態で比べました（3,708 状態は診断と警告だけ）。乱数で作った IR 790 モジュールは、分割と統合の前後で実行結果を比べました。-O0 のキャッシュの有無と、-O2 の LTO の thin と full は 101 本、乱数の編集列での check、build（-O0、-O1）、run、test は 508 回比べました。
- **すべての入力について証明したこと**:
  - モジュール全体の事実をすべて比較するという前提を置いたモデルでは、どの大きさのプログラムとどの長さの編集列でも、差分解析の合否が完全な解析と一致します。
  - 正規化した本体と、通し番号を除いた名前が等しい関数を統合しても、関数値を比較しないモデルでは、値・トラップ・バックトレース・状態が変わりません。
  - キーが等しい入力の出力が必ず等しいという前提では、キャッシュを使う一連のビルドは、毎回のクリーンビルドと同じ結果になります。
- **範囲を限って確かめたこと**: IR の分割と統合による差は、790 モジュールと、比較できた既存プログラムで見つかりませんでした。標準ライブラリの要約の有無を比べた 482 本（要約による省略は 424 本）と、制限時間内に終わった乱数の編集列でも、診断や結果の差はありませんでした。
- **調べていないこと**:
  - Linux、Windows、WebAssembly 向けのキャッシュのキー（--target の切り替えは約 9 回だけ）
  - 壊れたキャッシュ、同じキャッシュへの同時ビルド、ビルド中の削除
  - 構文木の符号化と復号の実行、乱数の IR でのスレッドローカル変数・musttail・デバッグ情報
  - REPL での編集列と、サーバー・ファイル監視・LTO の実装の通読
  - 時間の都合で省いた既存プログラム（LTO の比較で 105 本、要約の比較で 31 本）

### パッケージの版の解決・.tzlib・api-diff

- **調べたコード**: `src/fetch.rs`、`src/package.rs`、`src/tzlib.rs`、`src/api_diff.rs`、`src/package_summary.rs`
- **確かめた性質**: 版の選択は文書の最小版選択に従い、宣言の順序に依存しません。壊れた .tzlib は、パニックも保存先の外への書き込みもなく拒否されます。api-diff は、文書の例外を除き、利用側を壊す変更を報告します。依存の要約は診断を変えません。
- **方法**: 版の選択と解析、api-diff の判定を Lean 4 に書き写しました。3 パッケージ × 3 版・依存 3 本以下の 86,482 構成（選択 5,448,366 通り）などを全列挙し、より大きい構成は一部を調べました。版の文字列は 6 種の文字による 7 文字以下の 335,923 個、api-diff は宣言の変種 60 個の 794 組です。実物では、乱数の 360 構成のうち 160 構成で fetch が選んだ版をモデルと照合しました。api-diff は 2,236 組を両モードで、利用側の check 2,191 件と照合しました。.tzlib は 82 個、依存の要約は編集 258 件で調べました。
- **すべての入力について証明したこと**:
  - 版の大小関係は、モデルのすべての版で全順序です。
  - ある版が要求を満たすなら、同じ互換範囲のより新しい版も、その要求を満たします。
- **範囲を限って確かめたこと**: 列挙した範囲では、版の選択は仕様の条件を満たし、宣言を逆順にしても変わりませんでした。82 個の .tzlib でパニックと保存先の外への書き込みはなく、要約の有無による終了コードの差は 258 件で 0 件でした。
- **調べていないこと**:
  - Linux、Windows のパス、ネットワーク経由の取得、同じ保存先への同時の fetch
  - 4 パッケージ × 3 版で依存 3 本以上の全列挙（3 本の一部だけを調べた）
  - git・パス・registry の依存の混在、名前空間の共有、版の要求を満たすルートの .tzlib
  - api-diff での @cfg と [sources]、ロックファイルの全バイトの改変と format 番号の変更
  - canonical.rs、semantic_api.rs、bundle_identity.rs と、test・言語サーバーでの要約

### リファレンスの記述とコード例

- **調べたコード**: `docs/language`、`src/explain`、`std`、`src/last_use.rs`、`src/call_specialization.rs`
- **確かめた性質**: リファレンス、`tsuzuri explain` のページ、std のコメントが述べる値、型、関数名、診断コード、計算量は、コンパイラの実際の動作と一致する必要があります。
- **方法**: `src/last_use.rs` の最後の使用の解析と、文書の演算子表を Lean 4 に書き写しました。前者は 5,856 プログラムの `@no_copy` の検査結果と、後者は 49,368 式の受理・拒否と照合しました。式の値は、Cranelift のバックエンド（--backend fast）で 6,308 式、既定（-O3）で 2,103 式を比べました。文字列から数値への変換は、8 文字のアルファベットで 5 文字以下の入力 374,490 件を試しました。文章の主張 539 件をテストに直し、関数名 2,334 個とシグネチャ 2,404 件（92 件は型を比較できず）を調べました。
- **すべての入力について証明したこと**:
  - 2 変数の代入、分岐、ループからなるモデルでは、どの経路でも、何回くり返しても、move 済みの変数は読まれません。
- **範囲を限って確かめたこと**: 演算子表と数値への変換は、調べた範囲で実装との差が 0 件でした（`f32` と `d64` への変換は受理の可否だけを比較）。最後の使用のモデルも、5,856 プログラムの全てで実装と一致しました。計算量のタグは約 620 個のうち約 20 個だけを、各 1 回測りました。
- **調べていないこと**:
  - WebAssembly、Windows、Linux、-O1、-O2 での実行（多くの表は 1 つのバックエンドだけ）
  - 言語仕様 1、2、4、5 章の残りの文章、6 章の「再帰とスタック」以降、アーキテクチャ文書の章
  - 残る約 600 個の計算量のタグと `docs/benchmarks.md`
  - 借用、フィールド、`match`、`return`、クロージャを含む最後の使用のモデル
  - `tsuzuri guide` と診断の種別ページの例、複数ファイルの例 34 件、出力付きの例 632 件

### 影響テストの選別・権限の監査・知識グラフ

- **調べたコード**: `src/kg`、`src/kg_capture.rs`、`src/capabilities.rs`、`src/test_runner.rs`、`src/watch.rs`、`src/find.rs`
- **確かめた性質**: `test --affected` は編集で結果が変わりうるテストを全て選び、`kg` は静的な呼び出しを全て示す必要があります。`audit` は到達できる権限を全て報告し、`watch` は監視対象の変更で再実行する必要があります。
- **方法**: `src/kg_capture.rs` と `src/kg/impact.rs` の選別を Lean 4 に書き写し、11 種類の使用と 13 モジュールの小さな言語で、285,120 プログラムと編集の 3,801,600 組を列挙しました。このうち 150 組を実物と照合し、手書きの編集 66 件も実物で試しました。権限は、依存の中での使用 252 件と、4 パッケージの 324 プロジェクトで調べました。`kg callers` は 273 件、`find` は 93,025 組、`watch check` は 9 回の実行で調べました。実物は macOS arm64 の既定の設定で動かしました。
- **範囲を限って確かめたこと**: モデルは、選ばれないテストも含めて、150 組の全てで実物の選別を再現しました。権限の許可と拒否は 324 プロジェクトで仕様の規則と一致し、受理された 248 件の使用 266 か所は全て報告されました。`find` の差は 0 件でしたが、100 件で打ち切られた検索の漏れは調べていません。
- **調べていないこと**:
  - macOS arm64 以外での実行（Linux、Windows の権限と `watch` を含む）と、`watch build`
  - `--affected` と WebAssembly、`[sources]`、`@cfg`、`--doc`、`--coverage`
  - 1,048,576 ノードを超える関数での呼び出しの欠落（ソースを読んだだけ）
  - `src/diagram` と、`ffi` の Objective-C・COM の経路
  - 権限の解析、`tests-for`、`watch` の Lean 4 によるモデル化

### 言語サーバーのリネーム・修正・定義ジャンプ

- **調べたコード**: `src/lsp.rs`、`src/semantic.rs`、`src/computation.rs`
- **確かめた性質**: 受け付けたリネームはプログラムの意味を変えず、変えうるリネームは拒否される必要があります。クイックフィックスは新しいエラーなしで診断を消し、サーバーは入力の途中でも停止してはなりません。
- **方法**: `src/semantic.rs` と `src/lsp.rs` のリネームを、`let` と 1 関数だけの言語として Lean 4 に書き写しました。4 文以下の 7,780 プログラムと 47,320 件のリネームを列挙し、2 文以下の 576 件を実物のサーバーと照合しました。参照は、201 モジュールから無効な 36 個を除いた 1,610 トークンで、定義は 1,386 件のリクエストで調べました。索引の漏れは 762 プログラムで探しました。修正は 55 件を適用しました。入力の途中の状態は、非 ASCII、CRLF、BOM を含む 10,363 件の編集と 41,452 件のリクエストで調べました。
- **すべての入力について証明したこと**:
  - 索引が全ての使用を記録しているモデルでは、プログラムの大きさによらず、受け付けたリネームの後も全ての名前の参照先は変わりません。
- **範囲を限って確かめたこと**: モデルは、結果が変わる 21 件も含めて、576 件の判定と編集位置の全てで実物と一致しました。エディター経由の修正 28 件では、診断が消え、新しい診断は出ませんでした。入力の途中の調査では、20 秒を超える停止はなく、サーバーの異常終了は 4 回とも既知の同じパニックでした。
- **調べていないこと**:
  - ホスト以外のターゲット、レジストリの依存を通したリネーム、3 つ以上のワークスペースフォルダー
  - パターン、モジュール、フィールドを含むリネームのモデル
  - マクロの中と、2 段以上に入れ子になったビルダーの中での参照の漏れ
  - 補完、シグネチャ、シンボル検索、範囲整形の結果の正しさ
  - `src/find.rs` の候補、`src/hints.rs` の ref の修正、複数ファイルの一括修正

### テスト・カバレッジ・プロファイル・ベンチマーク

- **調べたコード**: `src/test_runner.rs`、`src/coverage.rs`、`src/llvm_overflow.rs`、`src/profile.rs`、`src/doctest.rs`、`std/Gen.tz`、`std/Bench.tz`
- **確かめた性質**: 失敗したテストは必ず失敗と報告され、行の回数は実行した回数と一致する必要があります。プロファイルの利用で結果が変わってはならず、ベンチマークは渡した処理の時間を測る必要があります。
- **方法**: `std/Gen.tz` の値の生成と縮小、`src/coverage.rs` の行の数え方を Lean 4 に書き写しました。カバレッジは 5 行以下・条件 4 個以下で、ジャンプなしの 3,062 個とありの 42,758 個を列挙しました。実物とは、生成値 1,200 個、縮小の報告 450 件、616 プログラムの 3,018 行（-O0、-O2、-O3、Cranelift のバックエンド（--backend fast））で比べました。整数の折り返しは、17 種類の文脈の 750 テストを最適化なし（-O0）と既定（-O3）で実行しました。
- **すべての入力について証明したこと**:
  - モデルでは、文、`if`、回数の決まったループだけの全てのプログラムで、条件の真偽によらず、報告する行の回数が実行した回数と一致します。
  - モデルでは、縮小が使う「より単純」の順序に、無限に下り続ける列はありません。
  - モデルでは、記録した 1 回の選択は、上限が 0 でなく、値が上限以下なら、再生しても同じ値になります。
- **範囲を限って確かめたこと**: 折り返す 750 テストは全て失敗と報告され、モデルと実物の不一致は 0 件でした。50,000 シードの乱数に、文書と違う偏りは見つかりませんでした。失敗する 15 個の性質の報告は、ネイティブと wasm32 で一致しました。試したプログラムの結果は、プロファイルを使っても変わりませんでした。
- **調べていないこと**:
  - Windows、Linux、wasm64 での実行（シグナルの処理、`TSUZURI_RUNNER` を含む）
  - wasm32 の書き出し処理が作るプロファイル、BOLT、`--cpu native` との併用
  - `test --affected`、`--contracts test`、`Gen.f64` の縮小のモデル、`ref mut` 入力の計測
  - wasm32 と --backend fast での折り返しの残りの文脈（17 のうち 6 と 7 だけ実行）
  - `match`、ハンドラー、`&&`／`||`、ラムダの行の数え方のモデル（生成プログラムの実行だけ）

### REPL・script・find・doc

- **調べたコード**: `src/repl.rs`、`src/driver.rs`、`src/driver/project.rs`、`src/parse_control.rs`、`src/kg/find.rs`、`src/docgen.rs`
- **確かめた性質**: REPL の入力は、定義した名前だけを変え、文の順序を保つ必要があります。診断とトラップは利用者のソースの位置を指し、`find` は全ての公開宣言を検索する必要があります。
- **方法**: `src/repl.rs` のキー（置き換える相手を決める名前など）の計算と宣言の置き換えを Lean 4 に書き写し、17 種類の入力を最大 4 個並べた列を全て調べました（長さ 4 は 83,521 列）。モデルは、評価を省いた `src/repl.rs` の写しに実際の型検査をつないだものと、289 組の全てと無作為な 500 個の 3 入力の列で比べました。ほかに、生成したプログラムの再解析を 42,789 入力、宣言のキーを 10,943 入力、`doc` の型の表示を 80,334 個の型で調べました。`script` と REPL の値の表示は、手作業で確かめました。
- **すべての入力について証明したこと**:
  - モデルでは、1 項目だけの入力は、キーを共有しない既存の項目を、どのセッションからも消しません。
- **範囲を限って確かめたこと**: 比べた 789 件で、宣言の一覧と受理の判定がモデルと一致しました。診断の位置の対応は、34,534 プログラムの 3,383,112 トークンで反例がありませんでした。`script` の引数、終了コード、shebang も、試した範囲で反例がありませんでした。`find` は `std` の公開宣言 2,601 件を全て検索します。
- **調べていないこと**:
  - Linux と Windows での実行、端末での対話的なプロンプト
  - `diagram` コマンド、`script` のキャッシュのキーのうち `-O` と契約の本文以外の設定
  - `--timeout 0`、パイプを開いたままの子プロセス、REPL の `--no-cache` の比較
  - `doc` のリンク、エスケープ、`--target` と、`find` の部分一致の順位と網羅性
  - REPL のモデルでの型、ムーブ、名前のない文による値の変更と、実物との評価結果の比較

### 知識グラフの図（kg diagram）

- **調べたコード**: `src/diagram/transitions.rs`、`src/diagram/ownership.rs`、`src/diagram/graph.rs`、`src/diagram/layout.rs`、`src/diagram/escape.rs`、`src/diagram/module.rs`、`src/kg/algo.rs`
- **確かめた性質**: 図は、プログラムが持つ遷移、所有権の変化、呼び出し、循環、レイアウトを過不足なく示す必要があります。省略は folded で示され、出力は Mermaid で読める必要があります。
- **方法**: case の遷移の抽出、所有権の状態図、強連結成分、畳み込みを src/diagram と src/kg/algo.rs から Lean 4 に書き写しました。3 ケースの union を受け取る 1〜3 腕の関数 3,482,741 個、1〜3 文の本体 44,958 個、4・5 ノードの有向グラフ 1,052,672 個、4 ノードの畳み込み 663,552 通りを列挙しました。実物とは、遷移図と最適化なし（-O0）の実行結果を 240 関数、借用検査の判定を 2,168 本、所有権の図を 247 枚で照合しました。乱数で作った呼び出しの図 72 枚とモジュールの図 61 枚は、元のグラフと比べました。
- **すべての入力について証明したこと**:
  - モデルでは、ガード、値の検査、_x の腕がなく、本体が構築子、if、match だけの関数なら、腕の数と本体の大きさによらず、起こりうる遷移はすべて図の矢印になります。
- **範囲を限って確かめたこと**: 列挙の範囲で、強連結成分は到達可能性による定義と一致し、畳み込みは辺の重みの合計を保ちました。符号付き整数、浮動小数点数、bool の 3 フィールドのレコード 343 個で、レイアウトの表の中に矛盾はありませんでした。ノードと辺のラベル 2,380 種類は、Mermaid 12.2.0 で元どおりに読み戻されました。
- **調べていないこと**:
  - Graphviz による DOT の構文解析と、Mermaid の描画（SVG）
  - 所有権の図の総称関数、キャプチャを持つクロージャ、break を含むループ、ガード付きの腕（個別の例だけを確認）
  - 依存パッケージ、@cfg の宣言、辺 400 本と 45,000 文字の上限
  - concurrency と types の畳み込みのモデルとの照合、レイアウトの表と生成コードの照合
  - macOS 以外の環境、4 モジュールのプロジェクト 1 個以外での出力の決定性

### MCP サーバー（tsuzuri mcp）

- **調べたコード**: `src/mcp/path.rs`、`src/mcp/session.rs`、`src/mcp/rpc.rs`、`src/mcp/schema.rs`、`src/mcp/check.rs`、`src/mcp/knowledge.rs`、`src/mcp/cache.rs`
- **確かめた性質**: サーバーはルートの中だけを読み、何も書かず、絶対パスを見せてはいけません。各リクエストに 1 回だけ応答し、取り消されたものには応答せず、CLI と同じ内容を返す必要があります。
- **方法**: パスの検査、ルートの文字列の除去、セッションの状態機械を path.rs と session.rs から Lean 4 に書き写しました。4 項目以下のツリーと 4 要素以下のパスの組 15,843,895 個、8 文字以下の文字列 87,381 個、6 メッセージ以下の入力とキュー設定の組 313,730 通り（6 メッセージではキュー長 1 だけ）を列挙しました。実物とは、パスの判定を 64,491 組、4 メッセージの列を 2,401 本、引数の検査を 4,431 回照合しました。CLI とは、check を 250 プロジェクト、グラフの照会を 191 件で比べました。無作為な編集後の応答 690 件は、新しいサーバーと比べました。
- **すべての入力について証明したこと**:
  - モデルでは、検査から読み取りまでファイルが変わらなければ、受理されたパスは、どのファイル構成と深さでも、リンクを通らずルートの下のその位置に解決されます。
- **範囲を限って確かめたこと**: セッションの列挙では、停止した状態も応答の過不足も見つからず、実物の応答順もモデルの範囲内でした。パスの判定、引数の検査、CLI との比較、編集後の応答の比較では、上記の件数の中に差はありませんでした。
- **調べていないこと**:
  - Linux と Windows（ジャンクション、\\?\ 形式のパス）
  - ファイル名の Unicode 正規化の違い、別ボリュームでの大文字と小文字の規則
  - 実際のキュー長 8 と保留上限 64、7 メッセージ以上の列のモデル化
  - 破損・偽造されたグラフ、git とレジストリの依存、呼び出し間の環境変数の変更
  - 時間のかかるツールの実行中を狙った取り消し、2025-06-18 以外のプロトコル版（版の交渉だけを確認）

## 12. どの領域でも調べていない範囲

- 次のファイルは、どの領域にも含めていません: `src/explain.rs`、`src/guide_std.rs`、`src/diff.rs`、`src/notarize.rs`、`src/specialization_report.rs`、`src/runtime/backtrace.c`、`src/runtime/oslog-darwin.c`、`src/driver/project.rs` の大部分。
- x86-64、Linux、Windows では、ほとんどのプログラムを実行していません。これらの対象環境は、生成した IR とソースを読んで調べました。例外は、各領域の「方法」に書いてあります。
- wasm64 では、プログラムを実行していません。
- 弱いメモリ順序は、ほとんどの並行処理のモデルに含めていません。モデルは、操作が 1 つずつ順に起きると仮定しています。
- `vsc/`（VS Code の拡張機能）と `scripts/` は調べていません。

## 13. 結果の読み方

- 「範囲を限って確かめたこと」は、書いてある大きさまでの入力で反例がなかったという意味です。それより大きい入力での正しさは示していません。
- 「すべての入力について証明したこと」は、モデルについての証明です。モデルと実装が一致することは、テストで確かめた範囲でだけ分かっています。
- 不具合のチケットが「なし」の領域にも、調べていない範囲があります。
- 1 つの不具合が複数の領域で見つかったときは、同じチケットを複数の行に書いています。
