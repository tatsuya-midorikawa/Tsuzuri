# PW21: Wave 21: コード生成・保証された末尾呼び出し・高速バックエンド・WebAssembly・カバレッジとコンパイル時間を改善する（P2 の 20 件の一括実装）

| 項目 | 内容 |
| --- | --- |
| ID | PW21 |
| 分類 | Wave（実装単位の親チケット。優先度 P2 × 機能領域「コード生成・保証された末尾呼び出し・高速バックエンド・WebAssembly・カバレッジとコンパイル時間の改善」） |
| 優先度 | P2（相互末尾呼び出し保証・解放計画・エスケープ判定・コンパイル時間膨張・WebAssembly 制限とアロケータ・カバレッジ/ベンチ・Clang 23 サイズ最適化を直す） |
| 規模 | XL（子チケット 20 件：S 13 件・M 5 件・L 2 件） |
| 依存 | [PR74](PR74-drop-plan-short-circuit-self-tail.md), [GD04](../_features/GD04-mutual-tail-calls-lose-the-guarantee-and-overflow-the-stack.md), [PR75](PR75-pipeline-function-value-callee-escape-classification.md), [GC32](../_features/GC32-wasm-more-than-1000-parameters.md), [PB54](PB54-large-aggregates-compile-time.md), [PR85](PR85-drop-code-inlined-per-site.md), [PR88](PR88-interpolation-many-holes-compile-time.md), [GB55](../_features/GB55-cpu-functions-accepted-by-check-fail-to-build.md), [GC70](../_features/GC70-freestanding-x86-64-rounding-calls-libm.md), [GC25](../_features/GC25-fast-backend-tzroutine-stack-bound.md), [GD59](../_features/GD59-debug-info-lost-with-trap-info-in-wrappers.md), [GD76](../_features/GD76-size-levels-ignored-by-clang-23-for-ir-input.md), [GB22](../_features/GB22-overflow-report-and-coverage-skip-instance-methods.md), [GB24](../_features/GB24-coverage-counts-lines-after-early-exit.md), [GB23](../_features/GB23-bench-hoists-work-out-of-measured-loop.md), [GD74](../_features/GD74-wasm-memcmp-undefined-for-wide-comparisons.md), [GD95](../_features/GD95-wasm32-o0-byte-match-table-invalid-module.md), [GD75](../_features/GD75-wasm-js-hosts-use-stale-instances-and-views.md), [PR78](PR78-wasm-heap-linear-free-list-scans.md), [PR82](PR82-wasm-realloc-returns-surplus-when-shrinking.md) |
| 後続 | – |
| 関連 | [PW20](_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md)（前の Wave）、[PW22](PW22-wave22-p2-runtime-concurrency-io-ffi-bindings-and-macos-bundle.md)（次の Wave）、[PW06](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md)・[PW07](_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md)、[PW12-appendix-coverage.md](_completed/PW12-appendix-coverage.md)（形式モデル検証の調査範囲） |
| 子チケット | PR74・GD04・PR75・GC32・PB54・PR85・PR88・GB55・GC70・GC25・GD59・GD76・GB22・GB24・GB23・GD74・GD95・GD75・PR78・PR82 |
| 状態 | todo |
| 起票 | 2026-12-24（Lean 4 と F* の形式モデル検証 3 回（`GA62`〜`GA88`・`GD80`〜`GE11`・`PR74`〜`PR75`）と 71 領域網羅調査（`GA89`〜`GD79`・`PB53`〜`PB54`・`PR76`〜`PR97`）の全未着手 `todo` 369 件を、優先度×機能領域ごとに 15〜28 件のキリの良い実装単位 `PW12`〜`PW28` へ再編成。調査範囲は [PW12-appendix-coverage.md](_completed/PW12-appendix-coverage.md) を参照） |
| 承認 | 不要（承認が要った子チケットは、2026-12-24 にすべて承認済み。D-75: GD04・GB55・GD76・GB24・GB23） |
| 改善する劣位 | 相互再帰の末尾呼び出し保証脱落、大サイズ固定長配列・解放展開・多ホール補間でのビルド時間増大、WebAssembly の多引数・`memcmp`・ヒープ走査・JS ホスト境界、カバレッジと `bench` の計測精度に課題がある |
| 手本にする既存実装 | [PW08](_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md)・[PW10](_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md)・[PW11](_completed/PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md)（ファイル非重複レーンによるバッチトレイン実装と独立健全性レビュー） |
| 主な影響ファイル | `docs/architecture/05-llvm-wasm-and-abi.md`（7 件）、`src/llvm.rs`（6 件）、`src/driver.rs`（5 件）、`docs/architecture/04-ownership-and-lowering.md`（4 件）、`docs/language/02-io-trap-debug-test.md`（4 件）、`src/llvm/emitter_expr.rs`（4 件）、`docs/architecture/01-overview-and-principles.md`（3 件）、`docs/architecture/03-frontend-and-types.md`（3 件）、`tests/features.mjs`（3 件）、`src/coverage.rs`（2 件）、`src/llvm_wide_params.rs`（2 件）、`src/runtime/heap-wasm.ll`（2 件）。共有合成ホットスポット（`_features/README.md`・`_perfs/README.md`・`docs/language.md`・`docs/architecture.md`）はトレイン統合コミットで一括更新する（G70） |
| 計測対象 | 性能の子チケット（`PR74`・`PR75`・`PB54`・`PR85`・`PR88`・`PR78`・`PR82`）は、それぞれの「現状」の計測を前後で比べる。不具合の修正は D-75〜D-77 に従い、今正しく動くプログラムの速度・メモリ・コードサイズを悪化させないことを確かめる |

## 実装者向け早見

- このチケットは **Wave 21（PW21）の親チケット**です。優先度 **P2** のうち「**コード生成・保証された末尾呼び出し・高速バックエンド・WebAssembly・カバレッジとコンパイル時間の改善**」に属する子チケット **20 件**を束ねています。
- 全未着手 `todo` 369 件は、優先度順（P0: `PW12`〜`PW13`、P1: `PW14`〜`PW17`、P2: `PW18`〜`PW23`、P3: `PW24`〜`PW28`）かつ機能領域ごとに 17 個の Wave に分割しています（D1）。
- 「依存」のない子チケットは互いに独立して着手でき、同じファイル群を触るものだけ下の「レーン」の順に直列マージします。並列作業の前に `node scripts/repo-kb.mjs train --limit 20 --lanes <K>` でファイル非重複を確認してください（D2）。
- すべての修正は [GUIDE.md D-75〜D-77](../_features/GUIDE.md#d-75-性能を優先した決定の承認gc34-など-72-件) の性能最優先方針に従います。今正しく動くプログラムの実行命令数・メモリ使用量・確保回数・コードサイズを増やさない形を保ってください。

## 目的

1. 短絡評価自己末尾の `DropPlan`（`PR74`）、相互末尾呼び出しの保証維持（`GD04`、D-75）、パイプライン関数値呼び出しのエスケープ分類（`PR75`）を揃える。
2. 1,000 引数超の WebAssembly 受け渡しと 1,024 要素超の固定長配列集約体、解放コードのサイト別展開、多プレースホルダ補間のコンパイル時間・コードサイズ膨張を解消する。
3. `@cpu` 関数の 256-bit ベクトル中継と `-O0` ビルド、x86-64 `--freestanding` 丸め、高速バックエンドの `tzroutine` スタック上限、`-g --trap-info` ラッパー位置、Clang 23 の `-Os`/`-Oz` 属性、インスタンスの折り返し/カバレッジ計数・早期脱出後カバレッジ・`Bench` ループ最適化バリア、および WebAssembly の `memcmp`・`-O0` 1B 表添字・JS ホストビュー再取得・ヒープ走査と縮小返却を直す。

## 着手条件と停止条件

### 着手条件

- `main` の最新の `ci.yml` が成功していること。
- 着手する子チケットの再現プログラムが、その時点のコンパイラでも再現すること。先行する修正ですでに解消していた場合は、解消したコミットと回帰テストを子チケットに記録して閉じること。
- 別 Wave にある前提チケット（PR78 は [PW16](_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) の [GC23](../_features/_completed/GC23-wasm-heap-grows-every-round.md)）を先に `main` へ着地させてから、該当する子チケットに着手すること。
- 先行する優先度の Wave（`PW12`〜`PW20`）と同じファイルを変更するチケットは、先行 Wave 側の該当チケットが `main` にマージされた後に着手すること。

### 停止条件

- **S1**: 子チケットの修正で、今受理されて正しく動いているプログラムが拒否されるか結果が変わる場合（承認済みの仕様変更を除く）、または D-75〜D-77 に反する性能退行が見つかった場合。そのチケットをトレインから外し、測定値を添えて `blocked` にする。
- **S2**: バッチトレインの CI で 1 つの子チケットだけが失敗する場合。`git rebase --onto` でそのコミットを切り離し、健全なコミット群を先に着地させる（G70）。

## 現状と計測

再現手順・形式モデルの反例（`<ID>-appendix-model.md`）・根本原因の位置は各子チケットの「現状」にあります。

| ID | 種別 | 内容 | 優先 | 規模 |
| --- | --- | --- | --- | --- |
| [PR74](PR74-drop-plan-short-circuit-self-tail.md) | 性能改善（コード生成・静的解放計画） | `DropPlan`（`Planner::tail`）が `&&`・`\|\|` の自己末尾再帰を未対応の腕で動的解放へ落とし、Clang `-O3` でも残る冗長 `llvm.memset` と `readonly` 喪失、`-O0`・fast バックエンドでの毎反復解放呼び出しが起きる | P2 | S |
| [GD04](../_features/GD04-mutual-tail-calls-lose-the-guarantee-and-overflow-the-stack.md) | 深い再帰の異常終了。保証された末尾呼び出しの条件の実装の誤り | 相互再帰の末尾呼び出しが、3 つ目の関数・`&&` や `\|\|`・引数の型の違いによって診断なしに通常の呼び出しになり、深い再帰が `stack overflow` で止まる | P2 | L |
| [PR75](PR75-pipeline-function-value-callee-escape-classification.md) | 性能改善・効果検査（エスケープ分類） | `staying_locals_with` がパイプライン `x \|> f` を直接呼び出し `f x` と別に分類し、関数値呼び出しで左辺文字列の再確保と捕捉環境のヒープ確保が起き、`@no_alloc` 検査も確保する関数を受理する | P2 | S |
| [GC32](../_features/GC32-wasm-more-than-1000-parameters.md) | ロードできないモジュールの生成。WebAssembly の関数の引数の上限 | `[ubyte; 1000]` のような値を関数値に渡すと、WebAssembly の build は成功するのに、引数が 1,000 個を超える関数ができて、モジュールをロードできない | P2 | M |
| [PB54](PB54-large-aggregates-compile-time.md) | コンパイル時間。大きい値を `memcpy` に書き換える処理の対象の漏れ | 要素が 1,024 個を超える固定長配列を持つ値を返すか、`Vec.push`・関数値・`dyn` のメソッドに渡すか、代入の右辺の `if` で選ぶか、その型に `Drop` を付けると、最適化ビルドの時間が数秒から 1 分以上になる | P2 | L |
| [PR85](PR85-drop-code-inlined-per-site.md) | コンパイル時間と生成コードの大きさ。型ごとの解放関数がない | 値を破棄する場所ごとに、型の木全体の解放コードが展開され、0.7 KB のプログラムのビルドに 87 秒かかることがある | P2 | M |
| [PR88](PR88-interpolation-many-holes-compile-time.md) | コンパイル時間。文字列補間のコピーがすべて 1 つの関数にインライン化される | 1 つの文字列補間に 50 個のプレースホルダを書くと、既定のビルドが 0.5 秒から 9 秒に延び、600 MB のメモリーを使う | P2 | S |
| [GB55](../_features/GB55-cpu-functions-accepted-by-check-fail-to-build.md) | 受理したプログラムを、一部のターゲットと水準のビルドが拒否する | `check` が受理する `@cpu` 関数のビルドが、`-O0` の LLVM の内部エラーか、`-O` とターゲットで変わる `E1005` で失敗する | P2 | M |
| [GC70](../_features/GC70-freestanding-x86-64-rounding-calls-libm.md) | 文書が約束した外部シンボルの一覧との違い | x86-64 の `--freestanding` の object が、`Math.floor`・`Math.round` などを使うと、仕様の一覧にない libm の関数 `floor`・`ceil`・`trunc` を参照する | P2 | S |
| [GC25](../_features/GC25-fast-backend-tzroutine-stack-bound.md) | 高速バックエンド。`tzroutine` のスタックの見積もりの不足 | 大きい `Maybe` の値などを多く作る `tzroutine` が、`--backend fast` でビルドしたときだけスタックオーバーフローで終わる | P2 | S |
| [GD59](../_features/GD59-debug-info-lost-with-trap-info-in-wrappers.md) | デバッグ情報。ソース位置とトラップの目印を行に書く順序の誤り | `-g` と `--trap-info` を一緒に使うと、入口が `IO` のプログラムや、配列・文字列を受け渡す `export def` のデバッグ情報が LLVM にすべて捨てられ、ブレークポイントを設定できない | P2 | S |
| [GD76](../_features/GD76-size-levels-ignored-by-clang-23-for-ir-input.md) | 最適化レベルの指定が Clang に効かない。LLVM のバージョンへの追従 | LLVM 23 の Clang では、`-Os` と `-Oz` を付けてもコードサイズ優先の最適化が働かず、`tests/size.mjs` が失敗する | P2 | S |
| [GB22](../_features/GB22-overflow-report-and-coverage-skip-instance-methods.md) | テストの報告の漏れ。利用者が書いた関数を選ぶ条件の誤り | 具体的な型の `instance` に書いたメソッドが、`tsuzuri test` の折り返しの報告にもカバレッジにも入らない | P2 | S |
| [GB24](../_features/GB24-coverage-counts-lines-after-early-exit.md) | カバレッジの誤り。計数の単位の不足 | `tsuzuri test --coverage` が、`return`・`break`・`continue`・`let!`・`@checked` の例外で飛ばした後ろの行を、実行した行として数える | P2 | M |
| [GB23](../_features/GB23-bench-hoists-work-out-of-measured-loop.md) | 計測の誤り。最適化バリアの不足 | `tsuzuri bench` が、入力の変わらない計算をループの外へ移した後の時間を測り、数百マイクロ秒の処理を 0.3 ns と報告する | P2 | S |
| [GD74](../_features/GD74-wasm-memcmp-undefined-for-wide-comparisons.md) | 正しいプログラムの build の失敗。WebAssembly に同梱する補助関数の不足 | 64 バイトを超える整数のレコードを `==` で比べると、WebAssembly の既定の build が `undefined symbol: memcmp` で失敗する | P2 | S |
| [GD95](../_features/GD95-wasm32-o0-byte-match-table-invalid-module.md) | 誤コンパイル・WebAssembly | wasm32 の `-O0` で、結果が 1 バイトの `match` の定数表と固定長配列の定数を `i64` の添字で読み、モジュールが WebAssembly の検証で拒否される | P2 | S |
| [GD75](../_features/GD75-wasm-js-hosts-use-stale-instances-and-views.md) | 誤った値。WebAssembly を呼ぶ JavaScript が、呼び出しの途中で変わった状態を調べない | `createBoundary` と生成バインディングが、呼び出しの途中で捨てたインスタンスや無効になったビューを使い、誤った値を成功として返す | P2 | S |
| [PR78](PR78-wasm-heap-linear-free-list-scans.md) | WebAssembly のヒープ。定数時間のはずの確保と解放の線形走査 | WebAssembly のヒープで、64 バイト以下の一時配列の確保と、512 バイトを超えるブロックの解放に、空きブロックの数に比例する時間がかかる | P2 | M |
| [PR82](PR82-wasm-realloc-returns-surplus-when-shrinking.md) | WebAssembly のヒープ。`@tz.realloc` の縮小がメモリを返さない | WebAssembly で `Vec.shrink` や `String.upper` の余ったメモリが返されず、残すデータが 2,000 バイトのプログラムでも 16 MiB の上限で中断する | P2 | S |

## 仕様

### レーン

同じレーンの子チケットは変更ファイルや周辺ロジックが重なるため、表の順にコミット・統合します。異なるレーンを並列 Worktree で進める際は、共有ホットスポット（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`）を各レーンでは編集せず、章原稿（`docs/language/*.md`・`docs/architecture/*.md`・`std/tensor/*.part`）と `_completed/` への移動のみを行い、統合ブランチの最終コミットで一括合成します（G70）。

| レーン | 子チケット（着手の順） | 主に変えるファイル |
| --- | --- | --- |
| 解放計画・相互末尾呼び出し保証・パイプラインのエスケープ分類 | [PR74](PR74-drop-plan-short-circuit-self-tail.md) → [GD04](../_features/GD04-mutual-tail-calls-lose-the-guarantee-and-overflow-the-stack.md) → [PR75](PR75-pipeline-function-value-callee-escape-classification.md) | `docs/architecture/04-ownership-and-lowering.md`、`docs/architecture/05-llvm-wasm-and-abi.md`、`docs/language/06-numerics-recursion-abi.md`、`src/driver.rs`、`src/llvm_drop_plan.rs`、`src/llvm_escape.rs` |
| WebAssembly 多引数と大サイズ集約体・解放アウトライン化・多ホール補間のコンパイル時間 | [GC32](../_features/GC32-wasm-more-than-1000-parameters.md) → [PB54](PB54-large-aggregates-compile-time.md) → [PR85](PR85-drop-code-inlined-per-site.md) → [PR88](PR88-interpolation-many-holes-compile-time.md) | `src/llvm.rs`、`docs/architecture/03-frontend-and-types.md`、`src/llvm_wide_params.rs`、`docs/architecture/04-ownership-and-lowering.md`、`docs/architecture/05-llvm-wasm-and-abi.md`、`src/llvm_display.rs` |
| `@cpu` 多版化・`--freestanding`・高速バックエンド・デバッグ情報・Clang 23 サイズ属性 | [GB55](../_features/GB55-cpu-functions-accepted-by-check-fail-to-build.md) → [GC70](../_features/GC70-freestanding-x86-64-rounding-calls-libm.md) → [GC25](../_features/GC25-fast-backend-tzroutine-stack-bound.md) → [GD59](../_features/GD59-debug-info-lost-with-trap-info-in-wrappers.md) → [GD76](../_features/GD76-size-levels-ignored-by-clang-23-for-ir-input.md) | `src/driver.rs`、`docs/architecture/05-llvm-wasm-and-abi.md`、`crates/tsuzuri-fast-backend/src/call.rs`、`docs/architecture/01-overview-and-principles.md`、`docs/architecture/02-build-cache-and-platform.md`、`docs/language/02-io-trap-debug-test.md` |
| テスト折り返し報告・カバレッジ領域分割・`Bench` 最適化バリア | [GB22](../_features/GB22-overflow-report-and-coverage-skip-instance-methods.md) → [GB24](../_features/GB24-coverage-counts-lines-after-early-exit.md) → [GB23](../_features/GB23-bench-hoists-work-out-of-measured-loop.md) | `docs/language/02-io-trap-debug-test.md`、`src/coverage.rs`、`docs/architecture/03-frontend-and-types.md`、`src/llvm_overflow.rs`、`src/llvm.rs`、`src/llvm/emitter_expr.rs` |
| WebAssembly `memcmp`・`-O0` 1B 定数表・JS ホスト境界・ヒープ線形走査除去と縮小返却 | [GD74](../_features/GD74-wasm-memcmp-undefined-for-wide-comparisons.md) → [GD95](../_features/GD95-wasm32-o0-byte-match-table-invalid-module.md) → [GD75](../_features/GD75-wasm-js-hosts-use-stale-instances-and-views.md) → [PR78](PR78-wasm-heap-linear-free-list-scans.md) → [PR82](PR82-wasm-realloc-returns-surplus-when-shrinking.md) | `docs/architecture/05-llvm-wasm-and-abi.md`、`docs/architecture/01-overview-and-principles.md`、`src/runtime/heap-wasm.ll`、`src/runtime/heap-wasm64.ll`、`docs/architecture/04-ownership-and-lowering.md`、`docs/language/02-io-trap-debug-test.md` |

## 受け入れ条件

- [ ] 子チケット 20 件が完了し、それぞれの受け入れ条件を満たして `_completed/` に移動されている（トレインから外すチケットがある場合は、理由と状態を記録する）。
- [ ] 各子チケットの再現プログラムがすべて回帰テストとして `tests/` に追加されている。
- [ ] ローカル T2 検証、`node scripts/check-pr-ready.mjs`、および必要な `ci:*` ラベルを含む CI がすべて通過している。
- [ ] 公開文書（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`・`tsuzuri-docs`）が修正後の動作と同期している。

## 決定事項

- **D1**（2026-12-24、利用者の指示による再編成）: 全未着手 `todo` 369 件を、巨大 Wave を避けて優先度×機能領域ごとに 15〜28 件のキリの良い Wave（`PW12`〜`PW28` の全 17 Wave）へ再編成する。子チケット間の明示的な前提依存が優先度をまたぐ箇所（`GC61 → GC56`、`GC79 → GC77`、`GA77 → GB89 → GD14`）は先行側の Wave に同梱し、Wave 番号順（`PW12 → … → PW28`）だけで依存が逆転しない DAG にする。
- **D2**（既定案）: 子チケットの `依存` 欄には前の Wave の親 ID を入れず、真に前提となる個別チケットのみを書く。これにより `node scripts/repo-kb.mjs train` が個別チケットの完了状態から即座に並列レーンを計算できる。
- **D3**（既定案）: 各子チケットの修正と同じコミットに再現プログラムの回帰テストを含め、1 チケット = 1 自己完結コミットのバッチトレイン（G70）で着地させる。
