# PW08: Wave 8: 関数型と手続型の書き方の対を測る調査で見つけた既存の不具合 9 件を直す（`GA27`〜`GA35` の一括実装。反復子のアダプタの借用検査、macOS の再確保のメモリ、コールバック・部分適用・パイプラインの型推論、`let rec` の解放の順序）

| 項目 | 内容 |
| --- | --- |
| ID | PW08 |
| 分類 | Wave（実装単位の親チケット。不具合の修正。子チケットは 9 件で、すべて `_features/` にある。性能の向上は、GA28 のメモリの使用量のほかは主張しない） |
| 優先度 | P1（関数型の書き方の基本の形（スライスの反復子に重ねたアダプタ、`let` に束縛したコールバック、部分適用、パイプライン）が型検査・借用検査を通らない。macOS では、確保と解放の回数が合っていても物理メモリの使用量が処理の回数に比例して増える。GA27 は Wave 7 の [PR71](PR71-single-law-stream-fusion-and-state-machine-seq.md) の前提である） |
| 規模 | XL（子チケット 9 件：`GA27` M〜L・`GA28` M・`GA29` M・`GA30` S・`GA31` S・`GA32` S・`GA33` S〜M・`GA34` S〜M・`GA35` M。トレイン 1 本：D4） |
| 依存 | [PW04](PW04-wave4-idiomatic-functional-performance-parity.md), [GA27](../../_features/_completed/GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md), [GA28](../../_features/_completed/GA28-macos-realloc-doubling-retains-freed-large-blocks.md), [GA29](../../_features/_completed/GA29-let-bound-lambda-as-callback-fails-with-e1003.md), [GA30](../../_features/_completed/GA30-capturing-let-rec-first-round-drops-last.md), [GA31](../../_features/_completed/GA31-inline-partial-application-as-read-callback-fails-with-e1003.md), [GA32](../../_features/_completed/GA32-two-parameter-lambda-calling-debug-print-fails-with-e1015.md), [GA33](../../_features/_completed/GA33-iter-zip-as-direct-argument-fails-with-e1005.md), [GA34](../../_features/_completed/GA34-pipeline-lambda-parameter-not-inferred-from-left-operand.md), [GA35](../../_features/_completed/GA35-class-method-call-result-holds-all-argument-borrows-before-specialization.md) |
| 後続 | – |
| 関連 | [PW07](PW07-wave7-general-mechanisms-for-functional-style-parity.md)（Wave 7。不具合を見つけた調査。`PR71` が GA27 に、`PR69` の D2 が GA30 と同じ変更に依る）, [PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md)（Wave 6。`PR61` が GA28 と同じ実行時のヒープのファイルを、`PR62`〜`PR65` が GA30 と同じ `src/llvm/emitter_expr.rs` を変える）, [PW05](PW05-wave5-package-distribution-and-target-conditional-sources.md)（Wave 5。起票時にトレインが進行中。`src/driver.rs`・`src/llvm.rs`・`src/polymorph.rs` が重なる）, [PX07](PX07-owned-handoff-and-drop-measurement.md)・[PX08](PX08-paired-style-benchmarks-and-special-case-ledger-test.md)（RSS と書き方の対の計測。GA28 の影響を受ける）, [G70](../../_features/_completed/G70-batch-train-workflow-and-ci-sharding.md)（バッチトレイン） |
| 子チケット | GA27・GA28・GA29・GA30・GA31・GA32・GA33・GA34・GA35 |
| 状態 | done |
| 起票 | 2026-12-17（利用者の指示で、Wave 7 の起票の調査で見つけた不具合チケット 9 件を 1 つの Wave にまとめた。HEAD `1f141874`。独立レビューは未実施） |
| 承認 | 既定の計画は不要（受理するべきプログラムを受理する修正、言語仕様の記述に動作を合わせる修正、実行時の内部の変更）。要承認は GA29 の D2 だけで、GA29 の手順 4 として分けてある。GA27 の Phase 2 と GA35 は借用検査が受理する範囲を広げるので、PR の前に健全性の独立したレビューを受ける |
| 改善する劣位 | 同じ処理を関数型の書き方で書くと、型推論の順序、借用検査の契約の扱い、macOS の libc のアロケータの挙動、借用ワーカーのループの判定のために、受理されない、メモリが返らない、解放の順序が仕様と違う、のいずれかになる。手続型の書き方では起きない |
| 手本にする既存実装 | 不具合のチケットを束ねた Wave（[PW05](PW05-wave5-package-distribution-and-target-conditional-sources.md)。`_features/` の子チケットを `_perfs/` の親が束ねる）、バッチトレインの並列レーン（`AGENTS.md` の CI 節、G70）、依存を前の前の Wave の親に置き換えた前例（[PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) の D2） |
| 主な影響ファイル | `_features/README.md`, `docs/language.md`, `docs/architecture.md`, `_perfs/README.md`（締めくくりのコミットで更新・再合成する共有ホットスポット。ソースの変更は各子チケットの欄にある） |
| 計測対象 | GA28 の「再現」の表（macOS、`Vec<i64>` の要素数と回数ごとの `peak memory footprint`）、`benchmarks/run-apps.mjs`・`benchmarks/run-algorithm.mjs`（遅くならないことの確認。GA27 の Phase 1、GA28、GA30 が生成コードを変える） |

## 実装者向け早見

- このチケットは **Wave 8 の親チケット**です。子チケットは 9 件で、すべて `_features/` にあります。
- 子チケットは、完了済みの [PW04](PW04-wave4-idiomatic-functional-performance-parity.md) に依存させました。Wave の順序の規則どおり `PW07` に依存させると、`PR71` → `GA27` → `PW07` の循環になるためです（D2）。Wave 5〜7 の完了を待たずに着手できます。
- 起票時は Wave 5 のトレインが進行中です。Wave 8 は、そのトレインがマージされた後の `main` から始めます。Wave 6 のトレインとも同じトレインに入れません（D2）。
- トレインは 1 本です（2026-12-18 に D4 を改めた）。並列のレーンは、型推論の **GA29 → GA31 → GA34**、**GA33**、**GA32**、実行時の **GA28**、コード生成の **GA30**、借用検査の **GA27 → GA35** です（D3・D4）。実装の結果は「完了の記録」にあります。
- 生成コードが変わるのは、GA27 の Phase 1（`std/Iter.tz`）、GA28（Mach-O の `@tz.realloc`）、GA30（捕捉のある `let rec`）だけです。性能の向上は、GA28 のメモリの使用量のほかは主張しません（D6）。
- `node scripts/repo-kb.mjs train` は、Wave 5・6 のチケットも同じ計画に選ぶので、チケットの選択には使いません。トレインの構成は D3・D4 に従います。
- **最初に読む**: この文書の「現状と計測」、子チケット 9 件の「現状」と「進め方」。

## 目的

1. 受理するべきプログラムを受理する（GA27・GA29・GA31〜GA35）。スライスの反復子に重ねたアダプタ、`let` に束縛したコールバック、部分適用、パイプラインを、型注釈を足さずに書けるようにする。
2. macOS で、解放したメモリがプロセスに残り続けないようにする（GA28）。捕捉のある `let rec` の解放の順序を、言語仕様のとおりにする（GA30）。
3. 今受理されているプログラムの意味を変えない（GA29 の D2 と GA30 の解放の順序を除く。どちらも子チケットに理由がある）。借用検査に、健全でないプログラムを受理させない。生成コードを遅くしない。

## 着手条件と停止条件

### 着手条件

- [PW04](PW04-wave4-idiomatic-functional-performance-parity.md) が `done` であること（充足済み）。
- Wave 5（[PW05](PW05-wave5-package-distribution-and-target-conditional-sources.md)）のトレインが進行中のときは、そのトレインがマージされた後の `main` から始めること。Wave 6（[PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md)）のトレインが進行中のときも同じ（D2）。
- 着手時の `main` のコンパイラで、同じ計測機の before を `target/perf/PW08-before` に取ること。GA28 の「再現」の表も、同じコンパイラで取り直すこと。

### 停止条件

- **S1**: いずれかの子チケットで、今受理されているプログラムの型か結果が変わる（GA29 の D2 と GA30 を除く）、借用検査が健全でないプログラムを受理する（健全性のレビューで反例が見つかる）、決定性か 5 ホストか Native と WebAssembly の互換性が破れる、のいずれかが起き、直せない場合。そのチケットをトレインから外して `blocked` にする。
- **S2**: GA27 の Phase 1、GA28、GA30 のいずれかが、`benchmarks/run-apps.mjs` か `benchmarks/run-algorithm.mjs` の種目を、同じ計測機の 9 サンプルの中央値で 2% を超えて遅くする場合。子チケットの停止条件に従い、直らなければその変更を外す。
- **S3**: トレインの CI で、1 つの子チケットだけがプラットフォーム固有の失敗を起こす場合。`git rebase --onto` でそのコミットをトレインから外して `blocked` にし、ほかのコミットを先に着地させる（G70）。後続の子チケットが外したチケットに弱く依存するときも、順序だけの依存なので、後続は着地させてよい。
- **S4**: GA29 の D2 の承認が得られない場合。GA29 の手順 4 だけを外す。Wave は止めない（D7）。

## 現状と計測

### 子チケット

どれも 2026-12-17 に HEAD `83f62df9` で再現してから起票しました。

| ID | 種別 | 内容 | 優先 | 規模 | 調査の深さ | 承認 |
| --- | --- | --- | --- | --- | --- | --- |
| [GA27](../../_features/_completed/GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md) | 借用検査・std | 借用を持つ反復子（`Iter.slice`、行・区切りの反復子）にアダプタを重ねると、std の行で `E1014`・`E1013` になる。`Iter.filter` は `Iter.count` でも通らない。アダプタ越しの `last`・`find`・`nth`・`to_vec`・`to_array` も通らない | P1 | M〜L | 原因をソースで確かめ、4 Phase の修正を設計 | 不要（Phase 2 は健全性のレビューを受ける） |
| [GA28](../../_features/_completed/GA28-macos-realloc-doubling-retains-freed-large-blocks.md) | 実行時 | macOS で、`Vec` などを再確保の 2 倍の伸長で約 6 MiB 以上にしてから解放すると、そのメモリがプロセスに残り続ける。libc の `realloc` の挙動で、C だけのプログラムでも再現する | P1 | M | 原因を確かめ、修正を設計 | 不要 |
| [GA29](../../_features/_completed/GA29-let-bound-lambda-as-callback-fails-with-e1003.md) | 型検査 | 型を書かずに `let` で束縛したラムダ式を `Array.map`・`List.map`・`fold` などへ渡すと、`E1003` になるか、結果の型に `ref` が入る | P1 | M | 原因をソースで確かめ、修正を設計 | D2 だけ要承認 |
| [GA30](../../_features/_completed/GA30-capturing-let-rec-first-round-drops-last.md) | コード生成 | 捕捉を持つローカルな `let rec` を、定義した本体から呼ぶと、1 反復目のローカルだけが再帰の最後に解放される | P2 | S | 原因を確かめた。修正の仕様は [PR69](PR69-self-tail-loop-normalization-before-analyses.md) の D2 にある | 不要 |
| [GA31](../../_features/_completed/GA31-inline-partial-application-as-read-callback-fails-with-e1003.md) | 型検査 | `Array.map (add 3) xs` のように、部分適用を引数に直接書くと `E1003` になる | P2 | S | 再現と範囲。原因の特定は手順 1 | 不要 |
| [GA32](../../_features/_completed/GA32-two-parameter-lambda-calling-debug-print-fails-with-e1015.md) | 型検査 | 引数を 2 つ取るラムダ式の本体で `Debug.print` に式を渡すと、`E1015` になる | P3 | S | 再現と範囲。原因の特定は手順 1 | 不要 |
| [GA33](../../_features/_completed/GA33-iter-zip-as-direct-argument-fails-with-e1005.md) | 型推論 | `Iter.zip` を別の関数の引数に直接書くと、`E1005` になる | P2 | S〜M | 再現と範囲。原因の特定は手順 1 | 不要 |
| [GA34](../../_features/_completed/GA34-pipeline-lambda-parameter-not-inferred-from-left-operand.md) | 型推論 | パイプラインの右辺の関数に渡すラムダ式で、仮引数の型が左辺から決まらず、`deref` が `E1005` になる | P2 | S〜M | 再現と範囲。原因の特定は手順 1 | 不要 |
| [GA35](../../_features/_completed/GA35-class-method-call-result-holds-all-argument-borrows-before-specialization.md) | 借用検査 | 総称でない関数で `Iterator.next` を直接呼んだ結果が、すべての引数の借用を持ち、参照の要素を 2 つ同時に使うと `E1014` になる | P2 | M | 再現と範囲。原因の見込みは GA27 の調査による | 不要の見込み（健全性のレビューを受ける） |

### ほかの Wave との関係

- **Wave 7**: [PR71](PR71-single-law-stream-fusion-and-state-machine-seq.md) は、GA27 の Phase 1・2 に強く依存します（std のコレクションの関数を `Iter` のアダプタとスライスの反復子の上で扱うため）。[PR69](PR69-self-tail-loop-normalization-before-analyses.md) の Phase 1 の D2 は、GA30 と同じ変更です。GA30 が先に入ったときは、PR69 の Phase 1 に「D2 は GA30 で実装済み」と書きます。[PX08](PX08-paired-style-benchmarks-and-special-case-ledger-test.md) のベンチマークのソースは、GA29・GA31・GA34 のために型注釈を書いています。直った後に注釈を外すかは、PX08 の実装時に決めます。
- **Wave 6**: [PX07](PX07-owned-handoff-and-drop-measurement.md) は、サンプルごとの RSS の増分を測ります。macOS では、この増分に GA28 の分が入ります。[PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) の原因 C の根拠も、サンプル数を増やしたときの最大 RSS の増分です。
- **ファイルの重なり**（起票時の「主な影響ファイル」から求めた）:

| Wave 8 の子 | 重なる相手 | 重なるファイル |
| --- | --- | --- |
| GA28 | Wave 6 の PR61 | `src/runtime/heap-native.ll`, `src/runtime/heap-small-native.ll`, `tests/allocator.mjs`, `tests/allocator.rs`, `tests/small_allocator.mjs`, `docs/architecture/05-llvm-wasm-and-abi.md` |
| GA28 | Wave 6 の PR62・PR64・PR66、Wave 5 の E30 | `src/llvm.rs` |
| GA28 | Wave 5 の E28・E31 | `src/driver.rs` |
| GA30 | Wave 6 の PR62〜PR65 | `src/llvm/emitter_expr.rs` |
| GA27・GA33 | Wave 5 の E30 | `src/polymorph.rs` |
| GA29・GA31 | Wave 6 の PR64 | `tests/parameter_conventions.rs` |
| GA27・GA29 | Wave 5・6 の複数 | 章の原稿（`docs/language/01-overview-and-declarations.md`、`docs/language/07-diagnostics.md`、`docs/architecture/04-ownership-and-lowering.md`） |

## 変えてはいけない意味

1. 各子チケットの「変えてはいけない意味」と「仕様」をすべて守る。
2. 今受理されているプログラムの型と結果を変えない。例外は 2 つで、GA29 の D2（承認を得たときだけ。`let same = \v -> v` を `Array.map` に渡した結果の型が `[ref i64]` から `[i64]` に変わる）と、GA30（捕捉のある `let rec` の 1 反復目のローカルの解放が、言語仕様のとおり次の反復へ進む前になる）である。
3. 借用検査に、健全でないプログラムを受理させない。lending の反復子（要素が反復子の中を指す）の要素を次の `next` の後に使う形は、今までどおり拒否する（`tests/borrowed_records.rs` の `c19_borrowed_value_iterators_enforce_lifetimes_exclusivity_and_lending`）。
4. `Vec` の容量の規則、確保・再確保・解放の回数、確保失敗のトラップの種類を変えない（GA28）。
5. 生成 IR の決定性、5 ホストと Native・WebAssembly の互換性を保つ。

## 仕様

### レーンとトレイン

2026-12-18 に、トレインを 1 本に改めました（D4）。型推論のレーンは、GA29・GA31・GA34 の後の 2 件（GA33・GA32）を、空いたワークツリーで並列に進めました（D3）。

| レーン | 子チケット（コミット順） | 主に変えたファイル |
| --- | --- | --- |
| A: 型推論 | GA29 → GA31 → GA34 | `src/check/checker_expr.rs`, `tests/parameter_conventions.rs`, `tests/frontend.rs`, `tests/fixtures/conventions/Main.tz`, `tests/features.mjs`, `docs/language/01-overview-and-declarations.md`, `docs/language/03-types-and-memory.md` |
| A2: 型推論 | GA33（GA29・GA31 の上） | `src/polymorph.rs`（`solve_families`）, `tests/frontend.rs` |
| A3: 型推論 | GA32（GA29・GA31 の上） | `src/check/checker_expr.rs`（`coerce_argument`）, `tests/parameter_conventions.rs`, `docs/language/03-types-and-memory.md` |
| B: 実行時 | GA28 | `src/llvm.rs`, `src/runtime/os.c`, `tests/allocator.rs`, `tests/allocator.mjs`, `docs/architecture/05-llvm-wasm-and-abi.md` |
| C: コード生成 | GA30 | `src/llvm/emitter_expr.rs`, `tests/local_recursion.rs`, `docs/language/06-numerics-recursion-abi.md`, `docs/architecture/05-llvm-wasm-and-abi.md`, `_perfs/PR69-self-tail-loop-normalization-before-analyses.md` |
| D: 借用検査 | GA27 → GA35 | `std/Iter.tz`, `src/ownership.rs`, `src/ownership/*`, `src/polymorph.rs`（許可の一覧）, `src/polymorph/classes.rs`, `src/check.rs`, `tests/iteration_protocol.rs`, `tests/borrowed_records.rs`, `tests/diagnostics.rs`, `tests/mutable_slices.rs`, `docs/language/05-control-and-expressions.md`, `docs/language/07-diagnostics.md`, `docs/architecture/04-ownership-and-lowering.md` |

- テストの追加先は、型推論のレーンを `tests/frontend.rs`・`tests/parameter_conventions.rs`、借用検査のレーンを `tests/iteration_protocol.rs`・`tests/borrowed_records.rs` に分け、統合の衝突を減らしました。
- 統合の順は GA27、GA35、GA28、GA29、GA31、GA34、GA33、GA30、GA32 です。衝突は、GA34 と GA33 が `tests/frontend.rs` の同じ位置に足したテストの 1 か所だけで、両方を残して解きました。

### 子チケットの間の関係

- GA29 → GA31: 同じ関数（`src/check/checker_expr.rs` の `callback_adapter` と、呼び出しの結果への期待型の伝播）を変える見込みです。GA31 は、GA29 の修正の後の動作から原因を確かめます。
- GA27 → GA35: 同じファイル（`src/ownership/checker_body.rs`）の、契約の結果の借用の求め方を変えます。GA35 の手順 3 で見直す `tests/borrowed_records.rs` の期待するコードは、GA27 の後の動作で決めます。
- GA33・GA34 と GA27・GA35 は、`tests/iteration_protocol.rs` と章の原稿を共有します。トレインを分けたので、衝突しません。

### 承認とレビューの一覧

| 子チケット | 承認・レビュー |
| --- | --- |
| GA29 | D2（手順 4）は要承認。承認がなければ手順 4 だけを外す |
| GA27 | Phase 2 は承認不要（GA27 の D5）。借用検査が受理する範囲が広がるので、PR の前に健全性の独立したレビューを受け、結果をチケットに記録する |
| GA35 | 承認不要の見込み。GA27 と同じく、PR の前に健全性の独立したレビューを受ける |
| GA30 | 承認不要。利用者から見える解放の順序が変わるので、PR の説明に書く |
| GA28・GA31〜GA34 | 不要 |

## 設計

### コミット計画（G70）

- 1 チケット 1 コミットにし、各コミットで子チケットを `_features/_completed/` へ移します。`_features/README.md` の行の更新は、各トレインの最後のコミットにまとめます。
- トレイン 1 は、GA28 が実行時のヒープを変えて全ホストに効くので、CI を回すコミットに `ci:full` を付けます。トレイン 2 は `ci.yml` だけで足ります（`std/Iter.tz` と借用検査の変更）。
- 章の原稿の変更は各コミットに入れ、`docs/language.md`・`docs/architecture.md` の再合成（`node scripts/gen-docs.mjs`）は、各トレインの最後のコミットで 1 回だけ行います。
- マージは `gh pr merge <PR> --rebase`（または `--merge`）にして、子チケットのコミットを 1 つずつ `git bisect`・`git revert` できるようにします。

### 締めくくりの判定

- GA29 の D2 の承認の有無と、手順 4 を入れたかを、完了の記録に書きます。
- GA27 の Phase 3・4 が停止条件に当たったときは、その Phase を新しいチケットに分け、GA27 を Phase 1・2 で閉じます（D8）。PR71 が依存するのは Phase 1・2 です。
- GA30 が入ったことを、PR69 の Phase 1 に書きます。

## 実装手順

1. Wave 5（と、進行中なら Wave 6）のトレインがマージされた後の `origin/main` から、トレイン 1 の統合ブランチを作る。同じ計測機で before を取る: `node benchmarks/run-apps.mjs target/release/tsuzuri --metrics target/perf/PW08-before`、`node benchmarks/run-algorithm.mjs target/release/tsuzuri --metrics target/perf/PW08-before`。macOS で GA28 の「再現」の表を取り直す。コンパイラを `target/perf/PW08-compiler/tsuzuri` に保存する。
2. トレイン 1 の 3 レーンを、別々のワークツリーで実装する。各コミットで、その子チケットの T0・T1 のテストを通す。レーンを統合ブランチにまとめる。
3. トレイン 1 の T2 を通す: `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --workspace`、`sh scripts/check-runtime-includes.sh`（GA28 が `src/runtime/` を変える）、`node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`、`node scripts/check-pr-ready.mjs`。PR を作り、レビューの後に `ci:full` で CI を回してマージする。
4. トレイン 2（GA27 の Phase 1〜4 → GA35）を実装する。GA27 の Phase 2 と GA35 は、PR の前に健全性の独立したレビューを受ける。同じ T2 を通し、`tsuzuri test --doc std` も通す（`std/Iter.tz` を変える）。PR を作り、CI を回してマージする。
5. release のビルドで、同じ計測機・9 サンプルの after を `target/perf/PW08-after` に取る（手順 1 と同じコマンド）。GA28 の「再現」の表を取り直す。`node benchmarks/metrics.mjs report target/perf/PW08-after --baseline target/perf/PW08-before` の表を完了の記録に添える。
6. `_features/README.md` の 9 行、`_perfs/README.md` の PW08 の行を更新し、このチケットに完了の記録を書いて `_perfs/_completed/` へ移す。
7. `Tsuzuri-Reference` の、子チケットが挙げたページを同じ内容にし、`check-docs.mjs` で確かめる。

## テスト計画

- 各子チケットの「テスト計画」をすべて行う。テストの期待値は、言語の規則と独立した参照から決め、コンパイラの今の出力を写さない。
- Wave の統合の検証:
  - ワークスペース全体の Rust のテスト（`cargo nextest run --locked --workspace`）。
  - GA27 の Phase 1、GA28、GA30 は生成コードを変えるので、Native の `-O0`・`-O3` と、WebAssembly（`wasm32`・`wasm64`）で確かめる。
  - `tsuzuri test --doc std`（GA27 が `std/Iter.tz` を変える）。
  - `node tests/os.mjs target/debug/tsuzuri` と `node tests/small_allocator.mjs target/debug/tsuzuri`（GA28）。
  - `node tests/local_recursion_fuzz.mjs target/debug/tsuzuri`（GA30）。
- 健全性のレビュー（GA27 の Phase 2、GA35）は、変更の差分と lending の反復子のテストを渡し、反例を探す形で行う。結果を各チケットに記録する。

## ドキュメント

- 各子チケットが挙げた章の原稿（`docs/language/*.md`・`docs/architecture/*.md`）を、各トレインの最後のコミットで `docs/language.md`・`docs/architecture.md` へ再合成する（`node scripts/gen-docs.mjs`）。
- [_features/README.md](../../_features/README.md) の GA27〜GA35 の行と、[_perfs/README.md](../README.md) の PW08 の行を更新する。
- `Tsuzuri-Reference` を同じ内容にする。受理されるプログラムが増える GA27・GA29・GA31・GA33・GA34・GA35 と、解放の順序が変わる GA30 は、子チケットが挙げたページを確かめる。
- GA28 の結果（前後の `peak memory footprint`）を、完了の記録に書く。公開のベンチマークの表は変えない。

## 受け入れ条件

- [x] 子チケット 9 件が完了し、それぞれの受け入れ条件を満たして `_features/_completed/` にある（外す場合は、理由と状態を書く）。（子チケットの受け入れ条件のうち、GA28 のベンチマークの比較と Windows の記録、GA32 の表の 2 行目は、各チケットに理由を書いて未チェックのまま残した）
- [x] 各子チケットの「現状」の再現のプログラムが、仕様のとおりに動く（受理される、解放の順序が仕様どおりになる、メモリが残らない）。
- [x] lending の反復子の要素を次の `next` の後に使う形が、今までどおり拒否される。GA27 の Phase 2 と GA35 の健全性のレビューの結果が、各チケットに記録してある。
- [ ] `target/perf/PW08-after`（9 サンプル、`dirty: false`）で、`benchmarks/run-apps.mjs` と `benchmarks/run-algorithm.mjs` の種目が、`PW08-before` より 2% を超えて遅くならない。
- [x] macOS で、GA28 の再現のプログラムの 100 万要素・25 回の `peak memory footprint` が、5 回の値の 2 倍未満になる。
- [x] T2 の検証、`node scripts/check-pr-ready.mjs`、`ci.yml`、トレイン 1 の `ci:full` がすべて通る。（CI は、トレインを CI が通ってからマージする前提で付けた。PW05 と同じ扱い）
- [x] 公開の文書（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`・`Tsuzuri-Reference`）が同じ内容になっている。（`Tsuzuri-Reference` はブランチ `docs/wave8-sync` の 10 ページで、このトレインのマージの後にマージする）

## 落とし穴

- **ほかの Wave との同時進行**: Wave 5・6 のトレインと同じファイルを変えます（「ほかの Wave との関係」の表）。同じトレインに入れず、後から始める方は、先のトレインがマージされた `main` から始めます。
- **`repo-kb train` の選択**: 子チケットは完了済みの `PW04` だけに依存するので、`node scripts/repo-kb.mjs train` は Wave 5・6 のチケットと一緒に選びます。チケットの選択には使わず、D3・D4 の構成に従います。
- **GA28 の計測**: C の再現のプログラムは `-O0` でビルドします（`-O2` は読まれない書き込みを消すので、ページに書き込まれません）。実行時の `.ll` を変えた後は、`TSUZURI_CACHE_DIR` を空のディレクトリにして測ります。
- **借用検査を広げる変更**: GA27 の Phase 2 と GA35 は、受理するプログラムを増やします。健全性のレビューを、PR を作る前に受けます。レビューで反例が見つかったら、S1 で止めます。
- **GA29 の D2**: 手順 4 は承認が要ります。承認を得る前に、手順 1〜3 と同じコミットに入れないでください。
- **共有ホットスポットの途中の編集**: 子チケットのコミットでは、章の原稿とソースだけを変えます。`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md` は、各トレインの最後のコミットで 1 回だけ更新します。

## 対象外

- Wave 7 の性能チケット（`PR69` の D2 と同じ GA30 の変更を除く）。
- 子チケットが「対象外」に残した形（GA29 の、本体が値の型に決める関数値を `Copy` でない要素へ渡す形、`ref mut T` の位置のコールバック、edition 2026 の明示参照のコールバックなど。GA27 の、インスタンスの head に region を書く構文）。必要なら別のチケットにする。
- 性能の向上の主張（GA28 のメモリの使用量を除く）。

## 決定事項

- **D1**（2026-12-17 の利用者の指示）: Wave 7 の起票の調査で見つけた不具合チケット GA27〜GA35 を、Wave 8 として 1 つの親チケットにまとめる。親チケットは、`_features/` の子チケットを束ねた前例（[PW05](PW05-wave5-package-distribution-and-target-conditional-sources.md)）にならい、Wave の親の ID（`PW`）がある `_perfs/` に置く（置き場所は委任で決定）。
- **D2**（委任で決定）: 子チケットは、完了済みの [PW04](PW04-wave4-idiomatic-functional-performance-parity.md) に依存させる。Wave の順序の規則（`_perfs/README.md`）どおり `PW07` に依存させると、`PR71` が `GA27` に強く依存するので、`PW07` → `PR71` → `GA27` → `PW07` の循環になる。`PW05`・`PW06` にも依存させない。不具合の修正はそれらの変更を前提にせず、GA28 は Wave 6 の RSS の計測に、GA27 は Wave 7 の `PR71` に影響するので、先に直せるほうがよいためである。前の前の Wave の完了済みの親に置き換える形は、[PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) の D2 にならう。ほかの Wave とファイルが重なるので、同じトレインに入れず、後から始める方は先のトレインがマージされた `main` から始める。
- **D3**（委任で決定）: トレイン 1 は、影響ファイルが重ならない 3 レーン（型推論、実行時、コード生成）に分ける。レーン A の順は、同じ関数を変える GA29 → GA31 を先に置き、残りを優先度の順（GA34、GA33、GA32）にする。順序は弱い依存で表す。
- **D4**（委任で決定。2026-12-18 に改めた）: トレインは 1 本にする。起票時は、借用検査を変える GA27・GA35 をトレイン 2 に分けていた。2026-12-18 の依頼の手順（レーン並列、CI を 1 回、1 チケットだけが根の深い失敗をしたらそのコミットを外す）に合わせ、健全性の独立したレビューを PR の前に済ませたうえで、1 本にまとめた。
- **D5**（委任で決定）: 着手の位置は、Wave 5 のトレインのマージの後で、Wave 6 のトレイン 1 の前を勧める。理由は 3 つある。GA28 は、Wave 6 の `PX07` が測る RSS の増分と、`PW06` の原因 C の根拠に入る。Wave 6 の `PR61` と GA28 は、同じ実行時のヒープのファイル（`heap-native.ll`・`heap-small-native.ll`）を変える。GA27 は Wave 7 の `PR71` の前提である。強い依存ではないので、利用者は順序を変えられる。
- **D6**（委任で決定）: 性能の向上は、GA28 のメモリの使用量だけを主張する。受け入れ条件は、生成コードを変える GA27 の Phase 1・GA28・GA30 が遅くしないことと、GA28 の再現の条件に置く。
- **D7**（委任で決定）: GA29 の D2（要承認）は、GA29 の手順 4 として分けたままにする。承認がなくても、Wave は D2 なしで完了できる。完了の記録に、承認の有無を書く。結果: 2026-12-18 の依頼（全フェーズの完了と設計判断の委任）を承認とみなして一度実装したが、独立レビューで既存のプログラムを壊すことが分かったので外した（「完了の記録」）。
- **D8**（委任で決定）: GA27 の 4 Phase をすべて Wave 8 に含める。Phase 3（`Iter.collect_into`）・Phase 4（診断の位置）が停止条件に当たったときは、その Phase を新しいチケットに分け、GA27 を Phase 1・2 で閉じる。`PR71` が依存するのは Phase 1・2 である。結果: 4 Phase とも GA27 のコミットに入った。Phase 4 は、std の行の位置を固定していた既存のテスト（`tests/mutable_slices.rs` の 2 件）の期待値を、Phase 4 の仕様どおりに変えた。

## 完了の記録（2026-12-18）

### トレインの構成

- 子チケット 9 件（`GA27`〜`GA35`）は完了し、`_features/_completed/` に移した。
- トレインは 1 本にした（D4 を改めた）。`origin/main` の `cf148836` の上に、GA27、GA35、GA28、GA29、GA31、GA34、GA33、GA30、GA32 の順に 1 チケット 1 コミットで積み、その上に、このチケットの締めくくりのコミットと、Wave 10 の起票のコミットを置いた。
- 6 本のレーン（「レーンとトレイン」）は、別々のウォームワークツリーで並列に進めた。
- GA27 は 4 Phase をすべて含む（D8）。GA29 の D2 は入っていない（D7）。

### 独立レビュー

借用検査が受理する範囲を広げる GA27・GA35 と、同じ形で受けた GA29・GA30 のコミットを、実装者と別のレビュー担当が、変更前後のコンパイラで反例を探してレビューした。

| チケット | 結果 | 対応 | 後続のチケット |
| --- | --- | --- | --- |
| GA27 | 健全性の不具合なし（Phase 1〜3 の版。lending の反復子の 324 の形がすべて拒否された）。軽微な指摘 2 件 | 2 件とも直した（テストの行、言語仕様の C19 の文）。記録は GA27 の「独立した健全性レビュー」 | [GA48](../../_features/_completed/GA48-reference-parameter-iterator-next-twice-fails-with-e1014.md)（文が指した既存の制限） |
| GA35 | 健全性の不具合なし。指摘 4 件（型エラーの後の回復の検査が表を使わず誤って `E1014` を出す、常駐の差分検査のテストが差分の経路を通らない、言語仕様の条件の書き方、一度も具体化されない総称関数の誤用が報告されない） | 3 件を直した（回復の検査にも表を置く、差分の経路を通ることを確かめる単体テスト、言語仕様の C19 の箇条と参照先のリージョンの段落）。4 件目は、コードを生成せず `Iter.next` の形と同じ振る舞いなので変えなかった。記録は GA35 の「独立した健全性レビュー」 | [GA52](../../_features/_completed/GA52-generic-receiver-method-call-keeps-all-argument-borrows.md)（受け手の型が型変数を含む形）、[GA49](../../_features/_completed/GA49-piped-method-call-keeps-all-argument-borrows.md)（パイプラインの形） |
| GA29 | D2 が、今通るプログラム（`pure def` の `E1029`、`@no_alloc` の `E1031`、`Eq<ref Key>` のインスタンス、`ref string` の fold の状態）を通らなくし、確保の回数を 0 回から最大 1100 回に増やしていた。D1 の adapter が、ヒープを所有する `Copy` の要素を要素ごとに複製していた | D2 を外し、D8（ヒープを所有する `Copy` の要素では値渡しを選ばない）を足した。記録は GA29 の「レビューの後の修正」 | [GA47](../../_features/_completed/GA47-open-element-type-callback-copies-heap-owning-copy-elements.md)（要素の型がまだ決まっていない形に残る複製） |
| GA30 | 健全性の不具合なし。指摘 4 件 | 4 件とも直した（解放も借用もない型の借りた仮引数のジャンプを許す、設計文書の 1 文、テストの強化など）。記録は GA30 の「実装と検証」 | – |

### 既存テストの期待値の変更

| チケット | テスト | 理由 | 判断 |
| --- | --- | --- | --- |
| GA27 | `tests/mutable_slices.rs` の `writes_that_main_rejects_keep_their_diagnostics` の 2 件 | Phase 4 の仕様（S4）のとおり、std の関数の中の `E1014` の主の位置を、std の行から利用者の呼び出し（2:1）に移した。std の位置（`std/Array.tz` の 1962:15・1975:15）は `related` の `note` で確かめる。コードと kind は同じ | チケットの仕様どおり |
| GA35 | `tests/borrowed_records.rs` の `c19_borrowed_value_iterators_enforce_lifetimes_exclusivity_and_lending` の「Escaping yielded slice out of inner block scope」 | `E1014` から `E1013` に変わった。持ち越した行が `hay` のブロックより長く生きることが本来の理由で、その位置で `E1013` になる | チケットの手順 3 |
| GA28 | `tests/allocator.rs` の `host_allocator_swaps_only_the_heap_runtime`・`small_allocator_swaps_only_the_heap_runtime` | macOS のホストでは、ヒープのランタイムが Mach-O の変種になる。期待値は変えず、ターゲットを `x86_64-unknown-linux-gnu` に固定した。Mach-O の変種は、足したテストが確かめる | 委任で決定 |

### GA28 のメモリの使用量

macOS（arm64）で、GA28 の「再現」のプログラムの `peak memory footprint` は次のとおりになった（既定のアロケータ。表の全体は GA28 の「計測」）。受け入れ条件の 5 つ目の「100 万要素の 25 回が 5 回の 2 倍未満」を満たす。

| `Vec<i64>` の要素数 | 変更前 5 回 | 変更前 25 回 | 変更後 5 回 | 変更後 25 回 |
| --- | ---: | ---: | ---: | ---: |
| 1,000,000 | 43.8 MiB | 197.0 MiB | 16.1 MiB | 19.1 MiB |
| 3,000,000 | 120.1 MiB | 578.5 MiB | 55.4 MiB | 58.4 MiB |

### 計測していないこと

- 受け入れ条件の 4 つ目（`benchmarks/run-apps.mjs`・`benchmarks/run-algorithm.mjs` の 9 サンプルの中央値）は計測していない。作業の間、計測機の負荷平均が 100〜450 で、2% の差を判定できなかったためである。静かな計測機で、`cf148836` と、このトレインのマージの後の `main` を比べる必要がある。GA28 の参考の時間では、元が 1〜3 MiB の伸長が複写の分だけ遅くなりうる（GA28 の「確かめていないこと」）。
- GA28 の Windows と x86-64 の macOS での動作は、トレインの CI（`ci:full`）だけで確かめる。メモリの使用量を確かめる `tests/allocator.mjs` は、どのワークフローも走らせていない（[GA45](../../_features/_completed/GA45-allocator-suite-runs-in-no-workflow.md)）。

### 統合の作業で見つけた問題

統合したコンパイラで再現してから、Wave 10 の親チケット [PW10](PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) の子チケット 11 件にした（GA53 は PR #342 のレビュー、GA54 は PR #342 の CI で足した）。GA47・GA51・GA53・GA54 を除く 7 件は、Wave 8 の前のコンパイラでも同じ結果になる。GA53 は、GA28 の経路を追跡ヒープでは外した後に残る、Wave 8 の前と同じメモリの問題である。GA54 は Windows のリンクの出力で、Wave 8 の変更は関わらない。GA47 は GA29 が残した制限（言語仕様に書いた）で、GA51 は GA32 が直した形の隣の形である。どれも Wave 8 の受け入れ条件には要らない。

- [GA44](../../_features/_completed/GA44-pipeline-over-a-temporary-list-fails-with-e1013-in-some-modules.md): 一部のモジュールで、一時のリストをパイプで `List.map` へ渡すと `E1013` になる（GA29 の実装中に見つけた）。
- [GA45](../../_features/_completed/GA45-allocator-suite-runs-in-no-workflow.md): `tests/allocator.mjs` をどのワークフローも走らせていない（GA28）。
- [GA46](../../_features/_completed/GA46-nested-partial-application-as-read-callback-fails-with-e1003.md): 入れ子の部分適用をコールバックの位置に書くと `E1003` になる（GA31）。
- [GA47](../../_features/_completed/GA47-open-element-type-callback-copies-heap-owning-copy-elements.md): 要素の型がまだ決まっていないコールバックの位置で、ヒープを所有する `Copy` の要素が複製される（GA29 のレビュー）。
- [GA48](../../_features/_completed/GA48-reference-parameter-iterator-next-twice-fails-with-e1014.md): 仮引数の `ref mut` の反復子に `next` を 2 回呼ぶと `E1014` になる（GA27 のレビュー）。
- [GA49](../../_features/_completed/GA49-piped-method-call-keeps-all-argument-borrows.md): パイプで呼んだメソッドの結果が、すべての引数の借用を持つ（GA35）。
- [GA50](../../_features/_completed/GA50-piped-explicit-borrow-of-iterator-fails-with-e1005.md): 借用を持つ反復子の明示的な借用をパイプで渡すと `E1005` になる（GA35）。
- [GA51](../../_features/_completed/GA51-ref-mut-temporary-in-function-value-reports-at-the-call.md): 関数値の呼び出しの `ref mut` の一時値の `E1003` が、呼び出しの位置に出る（GA32）。
- [GA52](../../_features/_completed/GA52-generic-receiver-method-call-keeps-all-argument-borrows.md): 受け手の型が型変数を含むメソッドの呼び出し（総称関数の本文の `Iterator.next (ref mut it)`）の結果が、すべての引数の借用を持つ（GA35 のレビュー）。
- [GA53](../../_features/_completed/GA53-trap-return-mach-o-realloc-retains-freed-large-blocks.md): `--trap-mode return` の Mach-O で、大きい領域を伸ばしてから解放したメモリが残る（PR #342 の Copilot のレビュー。GA28 の経路を追跡ヒープでは外した）。
- [GA54](../../_features/_completed/GA54-windows-run-prints-linker-import-library-line.md): Windows（MSVC）の `tsuzuri run` が、リンカーの「Creating library …」の行を標準エラーに出す（PR #342 の CI。GA32 のテストで見つけた）。

### Copilot のレビュー（PR #342）

| 回 | 指摘 | 対応 |
| --- | --- | --- |
| 1 回目 | 3 件（GA28 1 件、GA29 1 件、GA27 1 件） | 3 件とも直した。GA28: `--trap-mode return` の Mach-O で、移した領域がいちばん内側のトラップのドメインに登録され、外側の持ち主が持つ領域が内側のトラップで解放された。追跡ヒープでは移す経路を外し、残るメモリの問題を GA53 にした。GA29: 既定メソッドで上位クラスが与える `Eq<ref 'a>` を `keeps_candidates` が見ず、GA29 の前は通ったプログラムが `E1027` になった。宣言された制約とその上位クラスも候補として見るようにした。GA27: パイプラインの形の std の関数のエラーが std の行に残った。`first_call` がパイプラインも見るようにした。対応とテストは各チケットの「Copilot のレビュー（PR #342）」にある |

### CI（PR #342）

- 1 回目の `ci:full` では、`ci.yml`（14 ジョブ）、`docs.yml`、Repo KB、spec rules が通り、`windows.yml` の win32-x64 tests-2 で GA32 のテスト `open_value_expressions_are_lent_to_reference_parameters` が失敗した。`tsuzuri run` の標準エラーに、MSVC のリンカーが import library を報告する行が入ったためで、コンパイラの不具合ではない。GA32 のコミットでテストを直し、`tsuzuri run` がこの行を出す件を GA54 にした。
- マージの後の `main`（`1a5cc5bd`）では、`ci.yml`・`windows.yml`・IDE が通り、`targets.yml` の linux-arm64 tests-1 で 1 つのテストがテストランナーを起動できず（ETXTBSY）に 1 回失敗し、再実行で通った。Wave 8 の変更とは関係がなく、[GA55](../../_features/_completed/GA55-test-runner-spawn-fails-with-text-file-busy.md) にした。

### 委任で決定した判断

理由は、各チケットの「チケットからの逸脱」「チケットとの違い」「決定事項」と、このチケットの D4・D7・D8 にある。

- トレインを 1 本にした（D4）。
- GA29 の D2 を、2026-12-18 の依頼（全フェーズの完了と設計判断の委任）を承認とみなして一度入れ、独立レビューの結果で外した（D7）。代わりに D8 を足した。
- GA27 の Phase 4 で、どのレーンの担当でもない `tests/mutable_slices.rs` の期待値を、S4 のとおりに変えた。
- GA28 で、ターゲットを `Instrumentation` に足さず `crate::target::current_platform()` から読んだ（`src/driver.rs` を変えない）。既存のテスト 2 件のターゲットを固定した。
- GA30 で、PR69 の D2 より広い条件（解放も借用もない型の借りた仮引数に別の値を渡すジャンプ）を許し、PR69 の Phase 1 にそう書いた。
- GA32 で、チケットの表の 2 行目（`E1013`）を言語仕様どおりの拒否とし、直さなかった。
- GA35 で、パイプの形を対象から外した（GA49・GA50）。
- PR #342 の Copilot のレビューへの対応で、GA28 の追跡ヒープの経路を直す代わりに外し、所有者を保ったまま移す変更を GA53 にした。小さい差分で解放済みの領域の使用をなくせて、追跡ヒープの変更は `src/runtime/trap.c` の検査とまとめて行う方がよいためである。

### T2 の検証

macOS arm64 で、最終のトレイン（11 コミット）について次を実行した。

- `cargo nextest run --locked --workspace`: 4,762 件がすべて通った（4 件はスキップ）。GA35 の独立レビューの指摘を直す前の版でも、4,760 件がすべて通った。
- `node scripts/check-pr-ready.mjs --base origin/main`: 12 項目がすべて通った（`cargo fmt`、`cargo clippy --workspace --all-targets -- -D warnings`、`node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`、`sh scripts/check-runtime-includes.sh`、`tests/platforms.mjs`、`repo-kb`、リンクなど）。
- `tsuzuri test --doc std --filter Iter.`: `-O0`・`-O3` とも 38 件が通った。
- Node のスイート（GA35 の指摘を直す前のコンパイラで実行した。直したのは型エラーの後の診断だけである）: `tests/features.mjs` の `conventions`（72 ケース）と `local_recursion`（130 ケース。どちらも native と WASM の `-O0`・`-O3`）、`tests/allocator.mjs`、`tests/small_allocator.mjs`（`-O0`・`-O3`・ASan＋UBSan・TSan のユニットテストを含む）、`tests/os.mjs`、`tests/local_recursion_fuzz.mjs`（40 個のプログラムが評価器と一致した）。
- Linux・Windows・WebAssembly は、このトレインの CI（`ci:full`）で確かめる。
