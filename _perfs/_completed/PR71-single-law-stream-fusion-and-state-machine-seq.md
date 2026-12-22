# PR71: コレクションのパイプラインの融合を、関数名の組み合わせの照合から 1 つの法則（構築と走査の打ち消し）へ置き換える（`fold` 以外の終端、配列・リスト・`Vec` の結果、`Iter` の skip つきの step、要素ごとにクロージャを確保しない `Seq`）

| 項目 | 内容 |
| --- | --- |
| ID | PR71 |
| 分類 | 実行速度（中間のコレクションの確保と往復を除く。汎用のコード生成と std の変更。Wave 7 の子チケット） |
| 優先度 | P1（`fold` 以外の終端 1.5〜1.7 倍、`Array.scan` 2.85 倍、`List` 2.07〜6.0 倍、`Seq` 27 倍の差を、関数名の一覧を増やさずに除く） |
| 規模 | XL（Phase 1〜4。Phase ごとに実装・計測・コミットする） |
| 依存 | [PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md), [PR70](PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md), [GA27](../../_features/_completed/GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md), ([PX08](PX08-paired-style-benchmarks-and-special-case-ledger-test.md)), ([PR67](PR67-exhaustive-match-unreachable-default-and-tag-range.md)), ([PR72](PR72-facts-across-lambda-and-internal-function-boundaries.md)) |
| 後続 | [PW07](PW07-wave7-general-mechanisms-for-functional-style-parity.md) |
| 関連 | [PR43](_completed/PR43-direct-array-map-lowering-and-effect-proven-fold-fusion.md)・[PR52](_completed/PR52-three-stage-array-pipeline-fusion.md)（今の融合。効果の条件と WASM の規則を引き継ぐ）, [PR55](_completed/PR55-generic-pipeline-callback-specialization-and-uncurried-apply.md)（`Iter` の callback の特殊化）, [C19](../_features/_completed/C19-zero-alloc-value-iterator-protocol.md)（`Iterator` と `Iter`）, [C07](../_features/_completed/C07-iteration-protocol.md)（`Seq`）, [F08](../_features/_completed/F08-wide-simd-multiversioning.md)（`Array.sum`・`min`・`max` の核）, [F11](../_features/_completed/F11-wasm-memory-limit.md), [PR40](_completed/PR40-string-split-replace-single-pass-simd-and-vec-into-array.md)（`Vec.__into_array`）, [GA28](../_features/_completed/GA28-macos-realloc-doubling-retains-freed-large-blocks.md)（`Vec` の再確保による伸長が macOS で残すメモリ。Phase 2 が `Array.scan` の再確保をなくす）, [PR65](_completed/PR65-consuming-call-at-last-use-of-closure-values.md)（`Seq.next` が呼ぶ step のクロージャ） |
| 親 | [PW07](PW07-wave7-general-mechanisms-for-functional-style-parity.md) |
| 状態 | done |
| 起票 | 2026-12-17（関数型と手続型の書き方の対を測った調査に基づく起票。HEAD `83f62df9`、コンパイラ `tsuzuri 2026.12.14+stable.1`。独立レビューは未実施） |
| 承認 | Phase 1〜3 は不要（生成コードと std の本体だけを変える。公開の署名、引数の順序、結果、トラップ、副作用の順序、文書の計算量を変えない。判断を D1〜D12 に記録する）。Phase 4 は**要承認**（`Seq` を返す公開関数の戻り値の型を変える。D13） |
| 改善する劣位 | 融合は、std の `Array` の関数名（`map`系・`filter`・`where`）と前向きの `fold` の組み合わせを式の形で照合する実装で、その形から外れると中間のコレクションを作る。起票時の計測（手続型のループに対する 1 要素あたりの実行命令数の比）: `filter \|> map \|> Array.sum` 1.55、`map \|> count` 1.54、`map \|> max` 1.55、`map2 \|> sum` 1.70、`zip \|> fold` 1.47、配列を結果にする `filter \|> map` 1.46、`Array.scan` 2.85、入れ子の `mapir`・`mapi \|> sum` 1.67、`List.filter \|> List.map \|> List.fold` 2.07、`List.mapi` 6.0（組み込みの `List.map` は 1.5）、`Iter` の連鎖 1.65（`-O0` は 13.4）、`Seq` のパイプライン 27 |
| 手本にする既存実装 | 効果の条件: `src/effects.rs:4662`・`4667-4672`（`FUSION_FORBIDDEN_MAP`・`FUSION_FORBIDDEN_FOLD`）と `4675-4793`（`FusionEffects`）。今の融合: `src/llvm/emitter_expr.rs:7013-7129`（段を集める規則）・`7613`（`emit_fused_chain_fold`）。組み込みクラスの既定メソッド: `src/polymorph/classes.rs:1370-1440`（D29 の `Json.__encode_into_default`）。std 専用の builtin: `src/polymorph.rs:2920-2926`（`Vec.__into_array`）。テストの形: `tests/arrays.rs:1360`（`pr52_multi_stage_array_pipeline_fusion`）、`tests/iteration_protocol.rs:616`（`pr55_iter_pipeline_map_filter_map_fold_zero_callback_alloc`） |
| 主な影響ファイル | `std/Iter.tz`, `std/Array.tz`, `std/List.tz`, `std/Vec.tz`, `std/Seq.tz`, `std/Map.tz`, `std/Set.tz`, `std/HashMap.tz`, `std/HashSet.tz`, `std/SmallVec.tz`, `std/Arena.tz`, `std/PriorityQueue.tz`, `src/fusion_law.rs`, `src/polymorph/classes.rs`, `src/polymorph.rs`, `src/check.rs`, `src/check/builtins.rs`, `src/effects.rs`, `src/pinned_rules.rs`, `src/ownership/call_facts.rs`, `src/llvm_bulk.rs`, `src/llvm_concurrency.rs`, `src/llvm/emitter_expr.rs`, `src/llvm.rs`, `src/llvm_escape.rs`, `src/control.rs`, `src/llvm/emitter_builtins.rs`, `tests/fusion_law.rs`, `tests/suite_stdlib.rs`, `tests/arrays.rs`, `tests/array_bulk.rs`, `tests/iteration_protocol.rs`, `tests/lists.rs`, `tests/vec.rs`, `tests/fixtures/trap_return/Main.tz`, `tests/trap_return_host.c`, `tests/trap_return.mjs`, `benchmarks/styles/reduce/Main.tz`, `benchmarks/styles/cases.mjs`, `docs/architecture/03-frontend-and-types.md`, `docs/architecture/04-ownership-and-lowering.md`, `docs/language/05-control-and-expressions.md`, `docs/stability.md` |
| 計測対象 | `node benchmarks/run-styles.mjs`（[PX08](_completed/PX08-paired-style-benchmarks-and-special-case-ledger-test.md) が足す。書き方の対ごとの 1 要素あたりの実行命令数と比、最大 RSS、`-O0` の結果）、`node benchmarks/run-apps.mjs`（`closure_pipeline`・`filter_pipeline` の確保回数と時間、ほかの種目が遅くならないこと）、`benchmarks/run-build.mjs`（ビルド時間）、`Alloc.snapshot`・`Alloc.since` の確保回数 |

## 実装者向け早見

- 融合の規則を 1 つにします。**「構築したコレクションを、1 回だけ先頭から順に読む走査は、構築のループに、読む側の本体を埋め込んだものと同じ」**（構築と走査の打ち消し。仕様の Phase 2）。[PR70](_completed/PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md) の簡約器が std の関数を呼び出し側へ展開した後の型付き AST に、この規則を 1 つ足します。std の関数名の一覧は持ちません。
- 構築は 2 つの形だけです。`Vec` を builder として使う形（`Vec.with_cap`・`Vec.empty` → push → `Vec.to_array`・`Vec.__into_array`）と、内包の形（`new [T](n, \i -> e)`）です。走査は `for x in t`、`for i in 0 ..< t.length` で `t[i]` だけを読む形、`new [U](t.length, \i -> … t[i] …)` の 3 つです。どれも builtin と構文の節で、利用者が書いたループにも同じ規則が効きます。
- std の `Array`・`List`・`Vec` は、この 2 つと 3 つの形で書き直します。公開の署名、引数の順序、`@complexity`、doc の例は変えません。
- 起票の依頼にあった既定案（std の関数を `Iter` のアダプタの合成にする）は採りません（D1）。`Iter` は opt-in のモジュールで、常に読む `Array`・`List`・`Vec` からは名前を書けません（`src/stdlib.rs:916-925` のテスト）。アダプタの連鎖は `-O0` で 1 要素 61〜172 命令かかります（`Array.fold` は 21）。法則を反復子の値の上に置くと、単相化の後で型が変わります。
- `Iter` の連鎖（Phase 1）は別の問題です。`Filter.next` の中の探索のループが、LLVM の後も入れ子のループとして残ります（1.29〜1.65 倍）。組み込みクラス `Iterator` に、std 専用で既定実装つきのメソッド `__step`（`Done`・`Skip`・`Yield` の 3 分岐を返し、ループを持たない）を足します（D2）。
- 効果の条件は、PR43・PR52 が `FusionEffects` で確かめている条件をそのまま法則の前提にします（仕様の E1〜E7）。早期脱出する終端（`exists`・`forall`・`try_find`）には、前の段もトラップ・発散しない条件を足します（E5）。
- 今の `FusedStageKind` の経路と `is_std_array_map`・`is_std_array_filter` は、新しい経路が同じか、より良い IR を出すことを確かめてから、Phase 2 の最後に消します。
- **最初に読む**: `src/llvm/emitter_expr.rs:6846-6876`（`fusion_effects_allow`）・`7013-7129`・`7174-7316`・`7538-7546`、`src/effects.rs:4659-4860`、`src/llvm.rs:9418-9488`・`2017-2052`、`src/llvm_escape.rs:18-66`、`std/Iter.tz:435-470`、`std/Array.tz:293-308`・`434`・`722-730`・`1133-1172`、`std/List.tz:42-53`・`400-406`、`std/Seq.tz`、`src/control.rs:667`・`803`、`src/polymorph/classes.rs:505-524`・`2331-2420`。

## 目的

1. コレクションのパイプラインを、終端の種類（`fold`・`sum`・`count`・`max`・`exists`・`for`）と結果の種類（スカラー・配列・リスト・`Vec`）によらず、中間のコレクションなしの 1 つのループにする。
2. 融合の判定から std の関数名の一覧をなくし、callback の書き方（ラムダ、`let` に束縛した関数値、名前つきの関数、`>>`）で経路が変わらないようにする。
3. 大きさが分かる結果（`scan`・`map`系・`zip`）を、1 回の確保で作る。
4. `Iter` の連鎖を、`-O3` で手続型のループと同じ命令数にし、`-O0` の上限を決める。
5. `Seq` の要素ごとのクロージャの確保をなくす案を、公開 API への影響とともに示す（Phase 4。要承認）。

## 着手条件と停止条件

### 着手条件

- [PW06](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) と [PR70](_completed/PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md) が `done` で、仕様の「前提とする他チケットのインターフェース」の 1〜7 が使えること。足りない項目は、止めて報告する（S5）。
- [GA27](../_features/_completed/GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md) が `done` であること。Phase 1 は同じ `std/Iter.tz` の `Filter`・`FilterMap` のインスタンスを書き直す。GA27 の前の HEAD では、`Iter.slice (ref xs) |> Iter.filter p` が std の中の `E1014`（`std/Iter.tz:447`）でコンパイルできない【実測】。
- [PX08](_completed/PX08-paired-style-benchmarks-and-special-case-ledger-test.md) のランナーで、before を `target/perf/PR71-before` に取ってあること。専用の計測機で測る。
- Phase 4 は、D13 の承認があること。承認がなくても Phase 1〜3 は進める。

### 停止条件

- **S1**: 融合したプログラムで、結果、トラップの有無・種類・位置、副作用の順序、解放の回数が 1 件でも変わる場合（`--trap-mode return` と `Domain.run` を含む）。
- **S2**: WASM の上限つきヒープで、単一の確保が上限を超えるトラップ（`@tz.wasm.heap_fits`）が起きなくなるか、新しく起きる場合。
- **S3**: 融合しない経路が遅くなる場合。単独の `Array.map`・`Array.filter`・`Array.sum`・`Array.max`・`List.map` と、`benchmarks/run-apps.mjs` の 11 種目のどれかが、同じ計測機の中央値で 2% を超えて実行命令数が増える。その関数の std の書き直しを戻し、結果を記録する。
- **S4**: 生成 IR が 2 回のビルドで一致しない場合。
- **S5**: PR70 の簡約器が、仕様の「前提とする他チケットのインターフェース」の項目を持たない場合。このチケットで足すと範囲を超える項目（3・4）は、足さずに報告する。
- **S6**: `benchmarks/run-build.mjs` の `-O0`・`-O3` のビルド時間が、before より 5% を超えて増える場合。法則を適用する最適化レベルを絞るか、展開の上限を下げる（D10）。
- **S7**（Phase 1）: `__step` を使う終端が、[PX08](_completed/PX08-paired-style-benchmarks-and-special-case-ledger-test.md) の `Iter` の対で受け入れ条件に届かない場合。`next` の経路を残し、内訳を記録する。
- **S8**（Phase 3）: std で書いた `List.map` が、組み込みの `List.map` より実行命令数で遅い場合。組み込みを残す（D9）。

## 現状と計測

### 今の融合（HEAD `83f62df9`）

- 段の認識は関数名です。`is_std_array_fold`・`is_std_array_map`・`is_std_array_filter`（`src/llvm_escape.rs:18-66`）が、std の `Array` の `fold`・`foldr`・`fold_back`・`foldr_back`、`map`・`mapr`・`mapi`・`mapir`、`filter`・`where` を名前で判定します。
- 融合は、コード生成が式の形を照合します。直前の単一使用の `let` は `try_defer_fused_map`（`src/llvm/emitter_expr.rs:6878`）と `try_defer_fused_chain`（`7174`）、入れ子とパイプラインは `try_fuse_inline_map_into_fold`（`7851`）が扱い、段は `enum FusedStageKind { Map { … }, Filter { … } }`（`src/llvm.rs:9434`）の 2 種類です。終端は前向きの `fold`・`foldr` だけです（`extract_forward_fold`、`6802`）。
- 安全性の条件は次のとおりです。
  - 効果: 先頭の段は `FUSION_FORBIDDEN_MAP`（`PURE_FORBIDDEN` の 10 個。`src/effects.rs:94-105`・`4662`）を含まない。2 段目以降、畳み込みの関数、ループの前へ移る式（`init`、クロージャの式、束縛引数）は `FUSION_FORBIDDEN_FOLD`（`PURE_FORBIDDEN` と `Alloc`・`Trap`・`Diverge`。`4667-4672`）を含まない。融合しない実行は「段 1 を全要素、次に段 2 を全要素」の順で、融合した実行は要素ごとに段を交互に実行する。後ろの段が無音なら、先頭の段が i 番目でトラップしても、0..i-1 番目で後ろの段を実行済みであることは観測できない。
  - callback: 仮引数と捕捉が `ref mut` に届かない（`reaches_mut_ref`、`4704`・`4815`）。利用者定義の解放を持つ仮引数がない。既知の呼び出しである（`can_borrow_known_call`、`src/llvm/emitter_expr.rs:6508`）。後で評価する式の影響を受けない（`closure_unaffected_by`、`6340`。`chain_closures_unaffected`、`7131`）。
  - 型: 段と段の間の要素の型は解放を持たない（`needs_drop`）。状態の型は解放も借用も持たない。
  - 使用: 中間の `let` は不変・単一使用で、変更されない。
  - モード: デバッグ情報つき（`debug_scope`）と `overflow_counted` の関数では融合しない（`6884-6885`・`7181-7182`・`7861-7862`）。WASM の上限つきヒープ（`wasm_limited_heap`、`src/llvm.rs:3561`）では、`filter` を含む連鎖を融合せず（`7027`・`7084`）、`map` だけの連鎖は `@tz.wasm.heap_fits` を残す（`7542-7546`）。PR52 の D2 です。
  - 範囲: 条件を満たす最長の後ろ側だけを融合する（PR52 の D4。`collect_qualifying_stages_from_borrowed`、`7013`）。
- F08 の差し替え: `cpu_kernel`（`src/llvm.rs:2017-2052`）が、std の `Array` の `sum`・`min_index`・`max_index` を名前で判定し、8〜64 ビットの整数の特殊化の本体を C の核の呼び出しに差し替えます（`emit_body`、`src/llvm/emitter_expr.rs:461-476`）。

### std の関数の今の形

| 関数 | 実装 | 結果の大きさ |
| --- | --- | --- |
| `Array.map`・`mapi`・`mapr`・`mapir`・`map2`・`mapi2`・`map3`・`zip`・`zip3`・`rev`、`List.init` | std。内包 `new [T](n, \index -> …)`（`std/Array.tz:434`・`475`・`1346`・`1368`）。`map` の 4 つは名前で判定して直接のループにする（PR43） | ちょうど `n` |
| `Array.where`・`filter`・`choose` | std。`Vec.push_owned` で伸ばし、`Vec.to_array`（`293-308`・`562-570`） | 入力の長さ以下。実装は見込みを使わない |
| `Array.scan`・`scan_back` | std。`Vec.empty()` から `Vec.push_owned` で伸ばす（`722-730`） | ちょうど `n + 1`。実装は見込みを使わない |
| `Array.collect` | std。配列の `Vec` を作り、組み込みの `Array.concat` | 不明 |
| `Array.fold`・`fold_monoid`・`sum` | std。`for value in values`（`582`・`598`・`1078`） | — |
| `Array.foldr`・`fold2`・`sum_by`・`count`・`exists`・`forall`・`try_find`・`iter` | std。添字の `while`（`611`・`626`・`1090`・`841`・`761`・`801`・`927`・`345`） | — |
| `Array.min`・`max` | std。`values[min_index values]`（`1158-1172`）。添字を返す補助関数を F08 が差し替える | — |
| `List.map`・`mapr`・`foldr`・`rev`・`to_array`、`Array.to_list`・`concat` | コンパイラの組み込み（`src/check/builtins.rs:910-921`）。`List.map`・`mapr`・`foldr` は callback を `apply_value` で呼ぶ（`src/llvm_bulk.rs:2272-2372`） | ちょうど `n` |
| `List.mapi`・`mapir`・`choose` | std。`Vec` に集め、`of_vec` が要素ごとに `Vec.pop` と `List.cons` で作り直す（`std/List.tz:42-53`・`400-406`・`541`） | — |
| `List.where`・`scan`・`collect` | std。`Vec` に集め、`Array.to_list (Vec.to_array …)`（`274`・`655`・`527`） | — |
| `Vec.convert_all`・`find_all`・`exists`・`all`・`find`・`each` | std。添字の `while`（`std/Vec.tz:1213`・`1051`・`960`・`984`・`1013`・`1181`）。`Vec` に `map`・`filter`・`fold` という名前の関数はない | `convert_all` はちょうど `n` |
| `Vec.iter`・`Map.iter`・`Set.iter`・`HashMap.iter`・`HashSet.iter`・`SmallVec.iter`・`Arena.iter`・`PriorityQueue.iter`、`Array.to_seq`・`to_seqr`、`List.to_seq`・`to_seqr` | std。`Seq.defer` の再帰で、要素ごとにクロージャを作る（`std/Vec.tz:13-27` など） | — |

`Vec.to_array` は `{ ptr, len }` を引き継ぐだけで、複写しません（`src/llvm_bulk.rs:997-1004`）。`Array.scan` の複写は、伸長のたびの `tz.realloc`（`@tz.vec.grow_one`、`src/llvm_bulk.rs:8-51`）で起きます。

### `Iter` と `Seq`

- `Iterator<Self, Item>` は組み込みクラスで、メソッドは `next :: ref mut Self -> Maybe<Item>` の 1 つです（`src/polymorph/classes.rs:505-524`、`src/polymorph.rs:3869-3892`）。`for x in 反復子` は `iterator_loop`（`src/control.rs:803`）が `while true` と `Iterator.next` の `match` に展開します。
- `Iter.fold` などの終端は、`for item in iter` で書いた std の関数です（`std/Iter.tz:713-834`）。`Filter`・`FilterMap` の `next` は、状態の変数 2 つと `while` を持ちます（`442-470`）。
- `Iter` は opt-in のモジュールです（`src/stdlib.rs:91-96`）。常に読むモジュールは、opt-in のモジュールの名前を書けません（`opt_in_modules_are_reached_only_through_their_names`、`916-925`）。`Array`・`List`・`Vec`・`Seq`・`HashMap`・`HashSet` は常に読むモジュールです。
- `Seq` は `record Seq { head: Maybe<'a>, step: Maybe<unit -> (Seq<'a> * Maybe<'a>)> }` です（`std/Seq.tz:1-4`）。組み込みの `Seq.next`（`sequence_next`、`src/llvm/emitter_builtins.rs:4`）が step を 1 回呼び、`for x in seq` は `sequence_loop`（`src/control.rs:667`）が展開します。型の判定は std のレコード名 `Seq.Seq` です（`src/check.rs:1043-1053`）。

### 起票時の計測

条件は [PW07](PW07-wave7-general-mechanisms-for-functional-style-parity.md) の「現状と計測」と同じです（Apple M1 Max、`target/release/tsuzuri`、既定の `-O3 --no-kg`、1,000,000 要素、実行命令数から準備だけの実行を引いた値、1 回の実行）。比は「改善する劣位」の行のとおりです。[PX08](_completed/PX08-paired-style-benchmarks-and-special-case-ledger-test.md) が対ごとの再計測を持ちます（`Array.scan` は、基準を n + 1 要素に直した後で 2.78）。同じ日に測り直した値と、設計を決めるために足した計測を次に示します（負荷平均 100 以上。実行命令数は負荷の影響を受けにくい）。

`Iter` の連鎖（`imp_for` は添字の `for`。`-O3`）:

| 形 | 1 要素あたりの命令数 | 比 |
| --- | ---: | ---: |
| 手続型の `for` | 6.97〜7.05 | 1.00 |
| `Iter.range 0 n \|> Iter.map (\i -> xs[i]) \|> Iter.filter \|> Iter.map \|> Iter.fold`（今） | 11.49 | 1.65 |
| 同じ連鎖で、`Filter.next` を `return` で抜ける形にした自作のアダプタ | 11.52 | 1.65 |
| `Iter.slice` を源にし、`return` の形の filter を使う連鎖 | 9.02 | 1.29 |
| `Iter.slice \|> Iter.filter_map \|> Iter.fold` | 9.06 | 1.30 |
| `Iter.slice \|> Iter.fold`（filter なし） | 7.01 | 1.00 |
| 模擬: `Done`・`Skip`・`Yield` の共用体を直接返す step を 3 段つなぎ、アダプタのレコードにクロージャを持たせた手書きの連鎖 | 5.94〜6.00 | 0.86 |
| 模擬: 同じ step を `Maybe<Step<'a>>` で返す（`Iterator.next` の結果に包む） | 31.0 | 4.4 |
| 模擬: 同じ step を `Maybe<Maybe<'a>>` で返す | 30.2 | 4.3 |
| 模擬: 同じ step を `(Maybe<'a> * bool)` で返す | 23.1 | 3.3 |

- 今の連鎖のアセンブリには、`Filter.next` の探索のループと消費側のループの入れ子、`\i -> xs[i]` の境界検査、誘導変数 3 個の更新が残ります。`Iter.slice` を源にすると境界検査は消え、入れ子だけが残ります。
- `match` の既定の分岐のトラップを IR から消して `clang -O3` にかけ直しても、この 2 つの核のアセンブリは変わりませんでした（[PR67](_completed/PR67-exhaustive-match-unreachable-default-and-tag-range.md) 相当の変更は、この核には効かない）。
- `Maybe` に共用体を入れた型は 1 つのタグに畳まれ、3 段を展開した後もタグの範囲の比較が残りました。step の結果は、`Maybe` で包まない 3 分岐の共用体にします（D2）。
- `-O0`: 手続型 12.98、`Array.fold` 21.0（1.6 倍）、融合した `filter |> map |> fold` 33.3（2.6 倍）、`Iter.slice |> Iter.fold` 61.1（4.7 倍）、`Iter` の連鎖 172.4（13.3 倍）、`filter |> map |> Array.sum` 100.1（7.7 倍）、模擬の 3 分岐の step 148.4。

構築の書き方（`-O3`）:

| 形 | 1 要素あたりの命令数 |
| --- | ---: |
| `Array.scan`（今） | 11.7〜12.5 |
| `Vec.with_cap (n + 1)` と `Vec.push_mut`、`Vec.to_array` | 9.3〜9.4 |
| 同じ形で、push の前に `assert (Vec.len < Vec.cap)` を置く（伸長しない push の模擬） | 4.69 |
| 手続型（`Array.zero_create` と `Array.write`。監査のプログラム） | 4.40 |
| `Array.filter`（今）／`Vec.with_cap n` に集める filter | 6.99／6.04 |
| `List.mapi f \|> List.fold`（今）／`List.map f \|> List.fold`／`Vec` に集めて `Array.to_list` で作る `mapi`／手続型 | 30.6／13.7／13.4／7.27 |

`Seq`: `for v in Seq.map f (Seq.filter p (Array.to_seq xs))` は 190.3 命令（手続型 7.13 の 26.7 倍）です。1,000 要素で確保は 2,003 回（72,120 B）、`for v in Array.to_seq xs` は 1,001 回（24,024 B）、`for v in Vec.iter v` は 1,001 回（16,016 B）でした（`--allocator counting`、`-O3`、native）。

測っていないもの: 法則を実装した後の値、WebAssembly の値、時間（実行命令数だけを測った）、`Vec.__push_within` を builtin にしたときの値（`assert` を使う模擬だけ）、Phase 4 の各案の値。

## 変えてはいけない意味

1. 結果の値と順序。整数の折り返し、浮動小数の丸め・NaN・符号付きゼロ。`Array.sum` は左から右へ足す（`sum_pairwise`・`sum_kahan` は変えない）。`min`・`max` は、等しい要素の最初のものを返す。
2. トラップの有無・種類と、トラップまでに起きた副作用。callback のトラップは、同じ要素で、同じ副作用の後に起きる。`map2`・`zip` の長さの検査は、どの callback より前に起きる。
3. 評価の順序のうち観測できるもの。融合で順序が入れ替わる式は、仕様の E3〜E5 を満たすものだけにする。
4. 解放の回数。中間の要素の型が解放を持つ連鎖は融合しない。
5. WASM の上限つきヒープで、単一の確保が上限を超えるときのトラップ（PR52 の D2）。融合しない `Array.filter` の確保の列（0 → 4 → 8 … の伸長）も変えない（D5）。
6. 公開の署名、引数の順序（主語は最後。`tests/std_argument_order.rs`）、`@complexity`、doc の例（Phase 4 を除く）。
7. `Parallel.*` の振る舞い。
8. デバッグ情報つきと `overflow_counted`（`tsuzuri test` の既定）のビルドでは融合しない。
9. Native と WebAssembly、`-O0` と `-O3`、fast バックエンドで同じ結果。IR は決定的に保つ。
10. `for x in 反復子` の展開と、利用者定義の `Iterator` のインスタンスの意味（Phase 1 は `for` の展開を変えない。D2）。

## 仕様

### 前提とする他チケットのインターフェース

[PR70](_completed/PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md) の簡約器（型付き AST の書き換え。新しい中間表現は足さない: PW07 の D6）に、次を求めます。名前は PR70 のチケットに従います。

1. std の関数（単相化の後の本体）を、引数の評価の順序を保って呼び出し側へ展開する。
2. 既知のクロージャ（ラムダ、関数の参照、部分適用、`let` に束縛した関数値、`>>`）の呼び出しを本体に置き換える。捕捉は、クロージャを作った時点の値を不変のローカルに束縛してから展開する。
3. 構築が見えているレコードの、代入されないフィールドの読み出しを、構築時の値に置き換える（Phase 1 のアダプタの `transform`・`predicate`）。
4. 既知のコンストラクタの `match` を除き、`match` の中の `match` を腕へ配る（Phase 1 の `Step`）。
5. 規則を足す場所と、規則が使う問い合わせ（ローカルが不変・単一使用か、式が読む・書くローカルの集合、`FusionEffects`）。
6. 規則が読めるビルドの設定: `wasm_limited_heap`、デバッグ情報の有無、`overflow_counted`。
7. `cpu_kernel` が差し替える関数を、汎用のインライン化の対象から外す（設計の「F08 の核との両立」）。

ほかに、[PR72](PR72-facts-across-lambda-and-internal-function-boundaries.md)（ラムダ式の中の `xs[i]` の境界検査。Phase 1 の `Iter.range` を源にする対）、PR43・PR52 の `FusionEffects`（`callback_disjoint_from`・`expr_disjoint_from`）、F11 の `@tz.wasm.heap_fits`、PR40 の `Vec.__into_array` を使います。Wave 6 との関係: 融合した後に残る builder のローカルの解放は [PR62](_completed/PR62-static-drop-plan-for-moved-values.md) の解放計画に任せ、ここでは解放の出力を足しません。アダプタのレコードの受け渡しの複写は PR63・PR64 の範囲で、ここでは扱いません。

### Phase 1: `Iter` の連鎖（skip つきの step）

- 組み込みクラス `Iterator<Self, Item>` に、2 つ目のメソッド `__step :: ref mut Self -> Iter.Step<Item>` を足す。`Step` は `std/Iter.tz` の `private union Step<'a> = | Done | Skip | Yield of 'a` とする。
- `__step` は std 専用にする。std の `Iter` モジュールのインスタンスだけが定義でき、std の `Iter` モジュールの式だけが呼べる。ほかのモジュールが書くと `E1022`（`PrivateStdPrimitive`）にする。
- 既定実装は「`next` を 1 回呼び、`Some x` を `Yield x`、`None` を `Done` にする」。std の `Iter` を読み込んだビルドだけで合成する（`Iter` を読まないビルドでは、`__step` を呼ぶ式がない）。
- `std/Iter.tz` のアダプタ `MapIter`・`Filter`・`FilterMap`・`Enumerate`・`Take`・`Skip`・`StepBy`・`Chain`・`Zip` は、ループを持たない `__step` を定義する。`Filter` は、述語が偽のとき `Skip` を返す。`Skip`・`StepBy` は、読み飛ばす要素で `Skip` を返す。`Zip` は、1 つ目が `Skip` なら `Skip` を返し、`Yield a` なら 2 つ目を `Iterator.next` で読む。
- `__step` を定義したアダプタの `next` は、共通の補助関数（`__step` を `Yield`・`Done` まで呼ぶ `while`。`return` で抜ける）にする。要素を次の `next` の呼び出しまで持ち越さない。
- 終端 `count`・`fold`・`each`・`any`・`all`・`find`・`nth`・`last`・`collect_into`・`to_vec` は、`for item in iter` を「`while true` と `Iterator.__step` の `match`（`Yield` で本体、`Skip` で何もしない、`Done` で `break`）」に書き直す。
- `for x in 反復子`（`iterator_loop`）と、利用者定義のインスタンスは変えない。

### Phase 2: 法則と、`Array` の終端・構築

**法則（構築と走査の打ち消し）**。簡約器が std の関数を展開した後の、1 つの関数の本体に適用します。

構築 P は次のどちらかです。

- **P1（builder）**: ローカル `b` を `Vec.with_cap n`（上限つき）か `Vec.empty()`（伸長）で作る。`b` の使用は、push（上限つきは `Vec.__push_within e (ref mut b)`、伸長は `Vec.push_mut e (ref mut b)`）と、最後の 1 回の仕上げだけである。仕上げは、配列なら `Vec.to_array b`・`Vec.__into_array b`、リストならその配列を渡す `Array.to_list`、`Vec` なら `b` そのもの。
- **P2（内包）**: `new [T](n, \i -> e)`・`new [|T|](n, \i -> e)`（`TypedExprKind::NewArray`・`NewList`）。要素数はちょうど `n`。

走査 C は次のどれかです。`t` は、P の結果を束縛した不変のローカルか、P の式そのものです。

- **C1**: `for x in t do K`（`TypedExprKind::ForEach`）。
- **C2**: `for i in 0 ..< t.length do K`（`ForRange`）で、`K` の中の `t` の使用が `t[i]` だけ。
- **C3**: `new [U](t.length, \i -> e)` で、`e` の中の `t` の使用が `t[i]` だけ。

前提は次の 7 つです。

- **E1（使用）**: `t` の使用は、C の形 1 つだけである（共有の借用をはがして数える）。`t` の参照が、ほかの値・クロージャ・関数の外へ渡らない。P が P2 のときだけ、ほかの `t.length` の読み出しを許し、`n` に置き換える。
- **E2（要素の型）**: `t` の要素の型は解放を持たない。
- **E3（後ろが無音）**: `K`（C3 では `e`）と、P と C の間で評価される式は、`FUSION_FORBIDDEN_FOLD` を含まない。builder の生成・push・仕上げは、この検査から除く（確保の順序の違いは、native では観測できない。PR43・PR52 と同じ扱い）。
- **E4（前）**: P のループの本体は、`FUSION_FORBIDDEN_MAP` を含まない。
- **E5（早期脱出）**: `K` が `break` か外側への `return` を含むとき、P のループの本体も `FUSION_FORBIDDEN_FOLD` を含まない（融合しない実行は、P を全要素について実行する）。あわせて、push の場所が P の最も外側の 1 つのループの中だけにあり、そのループの後に仕上げ以外の式がない。`continue` を含むときは、push の場所がループの本体の末尾にある。
- **E6（書き込みと読み出しの分離）**: `K` と間の式は、`ref mut` を通した書き込みをしない（builder への push を除く）。`K` と間の式が代入するローカルを、P は読まない。
- **E7（モード）**: デバッグ情報つきの関数と `overflow_counted` の関数では適用しない。WASM の上限つきヒープでは、伸長の builder を消す融合をしない。上限つきの builder と P2 を消すときは、消した確保ごとの検査を残す（設計の「WASM の上限つきヒープ」）。

結果は次のとおりです。

- P のループを残し、push の場所（P2 では要素の式の場所）へ「`x` を push の引数に束縛した `K`」を置く。builder の生成・push・仕上げを消す。融合したループは P の位置に置き、P と C の間の束縛（終端の状態の初期化など）はループの前へ移す。
- C2・C3 の `i` を `K` が `t[i]` 以外でも使うときは、0 から数えるローカルを足し、要素を 1 つ出すたびに 1 を足す（絞り込んだ後の添字。PR52 と同じ）。
- C3 は結果の builder を作り直す。P が上限つき（上限 `n_P`）なら `Vec.with_cap n_P`・`Vec.__push_within`・`Vec.__into_array`、伸長なら `Vec.empty()`・`Vec.push_mut`・`Vec.to_array` にする。P が P2 のときは、内包のまま合成する（`new [U](n, \i -> e[t[i] := e_P])`）。
- 1 つの関数の中で、最後に読む側から上流へ順に適用する。前提を満たさない組で止まるので、条件を満たす最長の後ろ側だけが融合する（PR52 の D4 と同じ結果）。

**std の builtin**: `Vec.__push_within :: own 'a -> ref mut Vec<'a> -> unit` を足す。`len < cap` を検査し、偽ならトラップする（`TrapKind::BoundsCheck`）。伸長しない。std のモジュールだけが呼べる（`Vec.__into_array` と同じ制限）。効果の分類は、`Alloc` を持たない `Vec` の操作の群に入れる（D4）。

**std の書き直し**（`std/Array.tz`）:

- 構築: `scan`・`scan_back` を、上限つきの builder（`Vec.with_cap (values.length + 1)`、`Vec.__push_within`、`Vec.__into_array`）にする。`where`・`choose` を、伸長の builder と `for value in values` にする（`Vec.empty()`、`Vec.push_mut`、`Vec.to_array`。確保の列は今と同じ: D5）。`map`系・`map2`系・`zip`系・`rev` は内包のまま変えない。
- 終端: `count`・`countr`・`exists`・`existsr`・`forall`・`forallr`・`try_find`・`find`・`iter`・`iterr`・`sum_by`・`foldr` を、`for value in values` の形にする（`exists`・`forall`・`try_find` は `break` で抜ける）。`fold`・`fold_monoid`・`sum` は今の形のまま法則に合う。
- `min`・`max` を、「`Maybe` の状態で値を追う `for`、最後に空の検査（`assert`）」にする。`minr`・`maxr` と補助関数 `min_index`・`max_index` は変えない。

**古い経路の削除**（Phase 2 の最後の手順）: 次の条件を満たしたら、`FusedStageKind`・`FusedStage`・`ReservedStage`・`DeferredFusedMap`・`DeferredFusedChain`・`deferred_maps`・`deferred_chains`・`skipped_chain_locals`（`src/llvm.rs`）、`extract_array_map`・`extract_array_stage`・`extract_forward_fold`・`fusion_effects_allow`・`try_defer_fused_map`・`try_defer_fused_chain`・`take_deferred_chain`・`emit_fused_map_fold`・`emit_fused_chain_fold`・`try_fuse_inline_map_into_fold`・`std_array_map_target`・`std_array_filter_target`・`try_emit_array_map_call`・`try_emit_array_map_pipe`・`emit_array_map_loop`（`src/llvm/emitter_expr.rs`）、`is_std_array_map`・`is_std_array_filter`（`src/llvm_escape.rs`）を消す。`is_std_array_fold` と `try_emit_array_fold_call`・`try_emit_array_fold_pipe` は、PR70 の Phase 3 が消していなければ、同じ条件で消す。 効果の解析も `is_std_array_map` を読み、直接の下降が出す確保を呼び出し元に記録している（`src/effects.rs:1905-1909`）。直接の下降を消すと、この記録は要らなくなるので、同じコミットで外す（PR70 の Phase 3 の表は、この参照を理由に、PR70 の中では述語の関数を残している）。

- `tests/arrays.rs` の `pr43_direct_array_map_and_effect_proven_map_fold_stream_fusion`・`pr52_named_function_read_callback_adapter`・`pr52_multi_stage_array_pipeline_fusion`、`tests/array_bulk.rs` の `ordered_reductions_preserve_float_types_and_explicit_fusion` が、確保の回数と結果の期待値を変えずに通る（IR の関数名に頼る検査は、同じ意味の検査に直す）。
- `benchmarks/run-apps.mjs` の `closure_pipeline`・`filter_pipeline` で、確保の回数が before 以下、実行命令数が before の 1.02 倍以下である。
- [PX08](_completed/PX08-paired-style-benchmarks-and-special-case-ledger-test.md) の名前の判定の一覧から、消した判定の行を同じコミットで消す。

### Phase 3: `List` と `Vec`

- `std/List.tz`: `mapi`・`mapir`・`choose`・`where`・`scan`・`collect` を、builder と `Array.to_list (Vec.__into_array …)`（伸長の builder は `Vec.to_array`）の形にする。`of_vec` を使う経路をなくす。`exists`・`fold`・`sum` などの終端は、今の `for value in values` のまま法則に合う。
- 組み込みの `List.map`・`List.mapr`・`List.foldr` を、std の定義（`map`・`mapr` は上限つきの builder、`foldr` は `for`）に置き換える。S8 に当たる関数は組み込みを残す（D9）。
- `std/Vec.tz`: `convert_all`・`convert_allr` を上限つきの builder に、`find_all` を伸長の builder に、`exists`・`existsr`・`all`・`allr`・`find`・`findr`・`each`・`eachr` を `for value in values` の形にする。

### Phase 4（要承認）: `Seq`

決めるのは D13 です。案と公開 API への影響を示します。

| 案 | 内容 | 公開 API | 残る費用 |
| --- | --- | --- | --- |
| A | 公開の型 `Seq<'a>` と関数を保ち、内部表現を「状態をその場で進める状態機械」にする。`Seq.unfold`・`Seq.map`・`Seq.filter` と std の各 `iter`・`to_seq` は、状態（生成関数と現在の状態、callback と内側の `Seq`、借用と添字）を 1 つ持ち、`Seq.next` がその場で進める。`Seq.defer` に渡す任意のクロージャは今の表現（呼ぶと残りの `Seq` を返す）のまま残す | 変わらない | 段ごとに 1 要素 1 回の間接呼び出し。型消去した状態を持つための、コンパイラの内部の仕組み（`dyn Iterator` は `E1028` で、今は書けない）が要る |
| B | std のコレクションの `iter` が、具体的な `Iterator` の型を返す。`for` は `Iterator` をそのまま受けるので、`for x in Vec.iter v` は書き換えなしで通る。`Seq` は、利用者が作る遅延列のために残す | 8 関数の戻り値の型が変わる | `Seq` 自身のパイプラインは変わらない |
| C（既定案） | B を先に、A を後に入れる。`Seq.of_iter :: Iterator<'it, 'a> => own 'it -> Seq<'a>` を足し、`Seq` を受ける関数へ渡していたコードの移行先にする | B と同じ。`Seq.of_iter` の追加 | A と同じ |

- B・C で署名が変わる公開関数（8 個）: `Vec.iter`（`std/Vec.tz:27`）、`Map.iter`（`std/Map.tz:521`）、`Set.iter`（`std/Set.tz:542`）、`HashMap.iter`（`std/HashMap.tz:1004`）、`HashSet.iter`（`std/HashSet.tz:247`）、`SmallVec.iter`（`std/SmallVec.tz:213`）、`Arena.iter`（`std/Arena.tz:475`）、`PriorityQueue.iter`（`std/PriorityQueue.tz:245`）。戻り値は、各モジュールが宣言する反復子のレコード（`Vec.Iter<'a>` など）にする。`Vec`・`HashMap`・`HashSet` は常に読むモジュールで `Iter` の型を書けないので、自分のモジュールにレコードと `Iterator` のインスタンスを置く。
- 名前が `Seq` を表す `Array.to_seq`・`to_seqr`、`List.to_seq`・`to_seqr` と、`Seq` を受ける `Array.of_seq`・`List.of_seq`・`Vec.of_seq`・`Vec.add_range_seq`・`Vec.insert_range_seq`・`PriorityQueue.of_seq`、`Seq` モジュールの関数の署名は変えない。
- 壊れる利用者のコード: 戻り値に `Seq<…>` の型注釈を書いたもの、戻り値を `Seq.map`・`Seq.filter`・`Seq.to_array`・`Seq.next`・`*.of_seq` へ渡したもの。`for` で読むだけのコードは壊れない。
- 互換性の規則: `docs/stability.md` は、std の公開した宣言の署名を変えないと定め、例外を「既知の例外」に書く。B・C は、この節への追記とリリースノートの告知が要る。言語は単一の仕様で、edition で切り替える仕組みはない（`docs/stability.md` の「バージョンと互換性」）。`tsuzuri api-diff` は署名の変更を互換性のない変更として報告する。`E1040`（`renamed_std_function`）と `tsuzuri fix` は、署名が同じ改名だけを直せるので、この変更には使えない。
- Tsuzuri-Reference の対象のページ: `docs/stdlib/collections/seq.md`（比較の表、コレクションごとの `iter` の表）、`vec.md`、`map.md`、`set.md`、`hashmap.md`、`hashset.md`、`small-vec.md`、`priority-queue.md`、`array.md`、`list.md`、`iter.md`、`docs/stdlib/memory/arena.md`、`docs/expressions/loops.md`、`docs/concurrency/lazy.md`、`docs/compiler/stability.md`。
- Phase 4 で併せて決めること: `Iterator.__step` を、利用者が定義・呼び出しできる公開のメソッドにするか（利用者定義のアダプタと、`for x in Iter.filter …` の入れ子のループに効く）。大きさの見込みを返すメソッドを `Iterator` に足すか（`Iter.to_array` の確保を 1 回にする）。

### 後続へ提供するインターフェース

- 法則の入口（`src/fusion_law.rs`）と、P1・P2・C1〜C3 の形の定義。新しい std の関数は、この形で書けば融合の対象になる。
- `Vec.__push_within`（std 専用）。
- [PX08](_completed/PX08-paired-style-benchmarks-and-special-case-ledger-test.md) の対の before／after。

## 設計

### 法則を反復子の合成ではなくループの上に置く理由（D1）

- **型**: 単相化の後、`Iter.slice` の反復子と、アダプタを重ねた反復子は別のレコード型です。「集めた配列の反復子を、集める前の反復子に置き換える」規則は、消費側の関数を別の型で特殊化し直さないと型が合いません。ループの上の規則は、読む側の本体 `K` が要素の型だけに依存するので、型を変えずに書き換えられます。
- **`-O0`**: 法則の後の型付き AST は、手で書いたループと同じ形です。アダプタの `next` の連鎖を展開する必要がありません。融合しない関数は、今の本体に近い直接のループのままです。
- **読み込み**: `Array`・`List`・`Vec` は、opt-in の `Iter` の名前を書けません。
- **一般性**: 形は builtin と構文の節で決まるので、利用者が `Vec.with_cap`・`Vec.push_mut`・`Vec.to_array` と `for` で書いたコードにも同じ規則が効きます。

### builder の扱い

- 上限つきの builder は、`Vec.__push_within` が伸長しないので、バッファのポインタと容量がループの中で変わりません。模擬（push の前の `assert`）では、`Array.scan` が 11.7〜12.5 命令から 4.69 命令になりました。
- 仕上げは `Vec.__into_array`（長さと容量が同じなら `{ ptr, len }` を引き継ぎ、違えば縮める。`src/llvm_bulk.rs:1005`）にします。法則で上流が絞り込みになり、要素数が上限より少なくなった builder も、この仕上げで正しく縮みます。
- 伸長の builder の仕上げは、今と同じ `Vec.to_array` です。

### 終端の書き方

- 終端は、入力を `for value in values` だけで読みます。`for` の外で `values.length` や `values[k]` を読む終端は、融合の対象にならないだけで、誤りにはなりません（`average` は `sum` を呼ぶ今の形のままにします）。
- 終端の本体を呼び出し側へ展開するのは、引数が構築 P で、E1〜E7 を満たすときだけにします。満たさない呼び出しは、PR70 の汎用の規則に任せます。

### F08 の核との両立

- `Array.sum xs` のように引数が構築でない呼び出しは、法則が展開しません。PR70 の汎用のインライン化も、`cpu_kernel(function)` が `Some` を返す関数を展開しないようにします（前提 7）。呼び出しが残るので、今と同じく特殊化の本体が核に差し替わります。
- `Array.sum (Array.map f xs)` のように引数が構築のときは、`sum` の本体（`for`）を展開して融合します。この形は、今も中間配列を作ってから核を呼んでいて、融合の後は 1 つのスカラーのループになります（LLVM が自動でベクトル化するかは保証しません）。
- `min`・`max` は、`values[min_index values]` の形のままでは融合できません（添字で中間配列を読み直す）。本体を、値を追う `for` にします。整数の配列を直接渡す呼び出しのために、`cpu_kernel` の表に `min`・`max` を足します（D6）。差し替えの本体は「長さが 0 なら通常の本体へ進む（`assert` のトラップは std の式のまま）。そうでなければ核の添字で要素を読んで返す」にします（`emit_body`）。`min_index`・`max_index` の行は、`minr`・`maxr` のために残します。

### WASM の上限つきヒープ（PR52 の D2 を引き継ぐ）

- 伸長の builder（`where`・`choose` など）を消す融合はしません。確保の要求の列がデータで決まるためです。
- 上限つきの builder と内包を消すときは、消した確保の大きさ（要素の大きさ × 上限。0 のときは 1 バイト）の `@tz.wasm.heap_fits` を残します。最初に消した確保の検査はループの前、2 番目以降はループの後に、段の順で置きます。簡約器は、この検査を表す内部の builtin（ソースから書けない）を型付き AST に置き、コード生成が今と同じ呼び出しにします（`src/llvm/emitter_expr.rs:7542-7546` の形）。

### `Iter` の `__step`

- `Step` は、`Maybe` で包まない 3 分岐の共用体にします。包む形は、模擬で 23〜31 命令かかりました（「現状と計測」）。
- 既定メソッドは、D29 の前例（`src/polymorph/classes.rs:1370-1440`。組み込みクラスの既定メソッドを、std の private の補助関数を呼ぶ定義として合成する）と同じ作り方にします。補助関数は `std/Iter.tz` の `private def __step_default` です。
- 組み込みクラスのメソッドの型を作る箇所（`src/polymorph.rs:3869-3892`）は、メソッドの番号によらず `next` の型を返します。番号 1 のときに `ref mut Self -> Iter.Step<Item>` を返すようにします。インスタンスの登録（`register_iterator_instance`、`src/polymorph/classes.rs:2331`）は、`next` のほかに `__step` を任意で受けます。
- `Iter` を読まないビルドでは、`__step` の型（`Iter.Step`）が解決できません。メソッドの型は、使うときに初めて誤りになる作りです（`Arbitrary` が `Gen` を要る前例。`src/polymorph/classes.rs:471-497`）。
- `-O3` は、LLVM のインライン化だけで 1 つのループになる見込みです（模擬で 0.86 倍）。`-O0` は、PR70 の規則 1（`__step` の展開）、3（アダプタの callback のフィールド）、4（`Step` の `match`）で、`Step` の値と呼び出しがなくなります。残るのは、反復子の状態のレコードをメモリで読み書きする分です。

### ビルド時間（D10）

- 法則は、P と C の組が見つかった呼び出しだけを展開します。組のない関数の本体は変わりません。
- `-O0` で簡約器を走らせるかは、PR70 の Phase 4 の決定に従います。走らせない設定では、`-O0` の受け入れ条件は「before より遅くならない」に読み替えます。

## 実装手順

### Phase 1

1. **変更**: なし。**内容**: before を取る。**確認**: `node benchmarks/run-styles.mjs target/release/tsuzuri --metrics target/perf/PR71-before`、`node benchmarks/run-apps.mjs target/release/tsuzuri --metrics target/perf/PR71-before`。
2. **変更**: `std/Iter.tz`、`src/polymorph/classes.rs`、`src/polymorph.rs`。**内容**: `Step`、`__step`（std 専用の検査、既定メソッドの合成、型の作成）を足す。この段階では、どのインスタンスも `__step` を定義しない。**確認**: `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib iteration_protocol::`。
3. **変更**: `std/Iter.tz`、`tests/iteration_protocol.rs`、`benchmarks/styles/reduce/Main.tz`、`benchmarks/styles/cases.mjs`。**内容**: アダプタの `__step` と `next`、終端の書き直し。テスト計画の Phase 1 を足す。`benchmarks/styles` の `reduce` に、`Iter.slice xs |> Iter.filter … |> Iter.map … |> Iter.fold` の変種 `iter-slice-chain` を、PX08 の一覧の規約に従って足す（GA27 の前は書けなかった形）。**確認**: 手順 2 のテスト、`cargo build` の後に `node tests/features.mjs target/debug/tsuzuri iteration_protocol`、`target/debug/tsuzuri test --doc std`。
4. **変更**: `docs/architecture/04-ownership-and-lowering.md`。**内容**: after を測り、S7 を判定する。アセンブリで、`Iter` の対の核が入れ子のループを持たないことを記録する（`tsuzuri build <dir> -O3 --no-kg --emit llvm -o <file>` の出力を `clang -O3 -S` にかける）。**確認**: 手順 1 のコマンドを `target/perf/PR71-phase1` に取り、`node benchmarks/metrics.mjs report target/perf/PR71-phase1 --baseline target/perf/PR71-before`。

### Phase 2

5. **変更**: `src/check.rs`、`src/check/builtins.rs`、`src/effects.rs`、`src/pinned_rules.rs`、`src/ownership/call_facts.rs`、`src/llvm_bulk.rs`、`src/llvm_escape.rs`、`src/polymorph.rs`。**内容**: `Vec.__push_within` と、`@tz.wasm.heap_fits` の検査を表す内部の builtin を足す。`Builtin` を列挙する `match` を、`grep -rn "VecPushMutStd" src/` で全部たどる（起票時は、ここに挙げた 8 ファイル）。**確認**: T0、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib vec::`。
6. **変更**: `std/Array.tz`。**内容**: 構築と終端の書き直し（`min`・`max` は手順 8）。関数を 1 つ直すたびに、その関数だけを呼ぶプログラムの実行命令数を before と比べる（S3）。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib arrays:: array_bulk:: array_fsharp:: std_argument_order:: std_examples:: std_tags::`、`target/debug/tsuzuri test --doc std`。
7. **変更**: `src/fusion_law.rs`（新規）、PR70 の簡約器の規則の表、`tests/fusion_law.rs`（新規）、`tests/suite_stdlib.rs`。**内容**: 法則を実装する。古い経路は残し、新しい経路を先に試す。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib fusion_law:: arrays::`、`node tests/features.mjs target/debug/tsuzuri array_bulk stdlib`。
8. **変更**: `std/Array.tz`、`src/llvm.rs`、`src/llvm/emitter_expr.rs`。**内容**: `min`・`max` の本体と、`cpu_kernel` の表・`emit_body`。**確認**: `cargo build --release` の後に `node tests/cpu_kernels.mjs target/release/tsuzuri`、手順 6 のテスト。
9. **変更**: `tests/fixtures/trap_return/Main.tz`、`tests/trap_return_host.c`、`tests/trap_return.mjs`。**内容**: 法則で融合した連鎖の `--trap-mode return` のケース（PR52 のケースと同じ形）。**確認**: `node tests/trap_return.mjs target/debug/tsuzuri`。
10. **変更**: `src/llvm.rs`、`src/llvm/emitter_expr.rs`、`src/llvm_escape.rs`、`tests/arrays.rs`、`tests/array_bulk.rs`。**内容**: 削除の条件を確かめ、古い経路を消す。**確認**: `node benchmarks/run-apps.mjs target/release/tsuzuri --metrics target/perf/PR71-phase2`、`node tests/benchmark_apps.mjs`、`node scripts/slot.mjs -- cargo nextest run --locked --workspace`。
11. **変更**: `docs/architecture/04-ownership-and-lowering.md`。**内容**: after を測り、S3・S6 を判定する。**確認**: `node benchmarks/run-styles.mjs target/release/tsuzuri --metrics target/perf/PR71-phase2`。

### Phase 3

12. **変更**: `std/List.tz`、`std/Vec.tz`、`tests/lists.rs`、`tests/vec.rs`。**内容**: 仕様の Phase 3 の書き直し。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib lists:: list_fsharp:: vec:: vec_dotnet:: std_examples::`、`node tests/features.mjs target/debug/tsuzuri list_chunks vec stdlib`。
13. **変更**: `std/List.tz`、`src/check.rs`、`src/check/builtins.rs`、`src/effects.rs`、`src/pinned_rules.rs`、`src/llvm.rs`、`src/llvm_bulk.rs`、`src/llvm_concurrency.rs`。**内容**: 組み込みの `List.map`・`mapr`・`foldr` を std の定義に置き換え、S8 を関数ごとに判定する。**確認**: 手順 12 のテストと、`node benchmarks/run-styles.mjs target/release/tsuzuri --metrics target/perf/PR71-phase3`。

### Phase 4（承認の後）

14. **変更**: `std/Vec.tz`・`std/Map.tz`・`std/Set.tz`・`std/HashMap.tz`・`std/HashSet.tz`・`std/SmallVec.tz`・`std/Arena.tz`・`std/PriorityQueue.tz`、`std/Seq.tz`、`docs/stability.md`、`docs/language/05-control-and-expressions.md`。**内容**: 案 B（各 `iter` の戻り値、`Seq.of_iter`）。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib iteration_protocol:: map_set:: hash_map:: small_vec:: priority_queue:: vec::`、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership arena::`、`target/debug/tsuzuri test --doc std`、Tsuzuri-Reference で `TSUZURI_BIN=<Tsuzuri>/target/debug/tsuzuri TSUZURI_REPO=<Tsuzuri> node scripts/check-docs.mjs <直したページ>`。
15. **変更**: `std/Seq.tz`、`src/control.rs`、`src/check.rs`、`src/llvm/emitter_builtins.rs`、`docs/architecture/03-frontend-and-types.md`。**内容**: 案 A（`Seq` の内部表現）。承認のときに決めた表現に従う。**確認**: 手順 14 のテストと、`Seq` の対の確保の回数。

### PR の前

16. **変更**: なし。**内容**: T2 を実行する。作業用の `target/scratch/PR71/` を消す。**確認**: `cargo clippy --workspace --all-targets -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --workspace`、`node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`、`node scripts/check-pr-ready.mjs`。

## テスト計画

`tests/fusion_law.rs`（新規。`tests/suite_stdlib.rs` に `#[path = "fusion_law.rs"] mod fusion_law;` を足す。`tests/arrays.rs:1360` のテストと同じく、`llvm::emit_with_options` の IR を検査し、`run_tests` で native・Wasm32 × `-O0`・`-O3` と fast バックエンドの `-O0` を実行する）:

- **形の網羅**: `filter |> map |> sum`、`map |> count`、`map |> max`、`map |> exists`、`map2 |> sum`、`zip |> fold`、`mapir (… mapi … |> sum) |> sum`、配列を結果にする `filter |> map` と `map |> map`、入れ子の呼び出し・パイプライン・単一使用の `let` の連鎖。callback は、ラムダ、`let` に束縛した関数値、名前つきの関数、`f >> g` の 4 通り。空の配列、すべて落ちる、すべて残る。
- **利用者のループ**: `Vec.with_cap`・`Vec.push_mut`・`Vec.to_array` で作った配列を `for` で 1 回読むコードが融合すること。2 回読むコード、参照を保存するコードが融合しないこと。
- **IR の検査**: 核の関数の本体で、`@tz.alloc(` の数が源と結果の確保の数だけであること、ループが 1 つであること（戻り辺の数）、`@tz.desc.`・間接呼び出しがないこと。2 回の出力が一致すること。
- **確保の回数**（`Alloc.snapshot`・`Alloc.since`）: 融合した連鎖は源と結果だけ。`Array.scan` は 1 回。配列を結果にする `filter |> map` は、伸長の builder 1 つの分だけ。
- **融合しない場合**: 後ろの段が `IO`・`Debug.trace` を呼ぶ、トラップしうる（`\x -> 100 / x`）、確保する。中間の要素の型が解放を持つ。`K` が `ref mut` へ書く。どれも結果・出力の順序・トラップが変更前と同じで、確保の回数で融合していないことを確かめる。出力の順序は、段ごとに `Debug.trace` を置いたプログラムで照合する。
- **早期脱出**: 前の段が途中の要素でトラップしうる `map |> exists` は融合せず、トラップが変更前と同じであること。前の段が無音なら融合し、結果が同じであること。
- **添字**: `filter` の後の `mapi` が、絞り込んだ後の添字を受けること。
- **トラップの位置**: `map2` の長さの違いのトラップが、どの callback より前に起きること。先頭の段が i 番目でトラップする連鎖で、報告されるトラップが変更前と同じであること（`Domain.run`）。
- **WASM の上限つきヒープ**: 上限つきの builder を消した連鎖で、2 番目の中間配列が上限を超える大きさのとき、変更前と同じくトラップすること。`filter` を含む連鎖が融合しないこと（`allocator: llvm::Allocator::Counting`、`wasm: true` の IR）。`--allocator host` の WASM では融合すること（IR だけで確かめる）。
- **`-g`・`--overflow-report`**: 融合しないこと。
- **`min`・`max`**: 空の配列のトラップの種類、等しい要素の最初のものを返すこと、NaN を含む `f64` の結果が変更前と同じであること。整数の配列の単独の `Array.max` の特殊化の本体が、核を呼ぶこと。

`tests/iteration_protocol.rs`（Phase 1）:

- `Iter.slice |> Iter.filter |> Iter.map |> Iter.fold`、`filter_map`、`skip`、`step_by`、`take`、`chain`、`zip`、`enumerate` の結果が、`next` を 1 つずつ呼んで集めた結果と同じであること。
- 利用者定義の `Iterator`（`next` だけ）を std のアダプタと終端に渡した結果が変わらないこと。
- 利用者のモジュールが `__step` を定義・呼び出しすると `E1022` になること。
- 既存の `c19_value_iterators_run_native_and_wasm_with_zero_allocations`・`pr55_iter_pipeline_map_filter_map_fold_zero_callback_alloc` がそのまま通ること。

Phase 3: `tests/lists.rs`・`tests/vec.rs` に、`List.filter |> List.map |> List.fold`・`List.mapi |> List.fold`・`Vec.convert_all` を `for` で読む形の、結果と確保の回数の検査を足す。

既存のテスト: `tests/std_argument_order.rs`・`tests/std_examples.rs`・`tests/std_tags.rs` は、署名と例を変えないので、期待値を変えません。`tests/call_specialization.rs` の `pr55_generic_pipeline_specialization_iter_fold_and_user_hofs` は、`Iter.fold` の本体が変わるので、検査している IR の形を確かめ、意図した差だけを直します。

## ドキュメント

- [docs/architecture/04-ownership-and-lowering.md](../docs/architecture/04-ownership-and-lowering.md) の PR43 の融合の段落（`441` 行の周辺）を、法則（形、前提 E1〜E7、WASM の規則、F08 との両立）の説明に置き換える。「値型反復子 `Iterator<Self, Item>` の単相化と借用分離（C19）」（`507`）に `__step` を足す。子のコミットでは章の原稿だけを直す。
- Phase 1〜3 は、利用者から見える振る舞いを変えないので、`docs/language/*.md` と Tsuzuri-Reference の更新は要らない（確保の回数は言語が約束しない。PR43・PR52 と同じ）。
- Phase 4 は、`docs/language/05-control-and-expressions.md` の「Seq と明示的な反復」（`851`）と「値型 Iterator と Iter モジュール（C19）」（`877`）、`docs/stability.md` の「既知の例外」、`docs/architecture/03-frontend-and-types.md` の「遅延反復（Seq）」（`363`）、仕様の Phase 4 に挙げた Tsuzuri-Reference のページを直す。
- 計測の公開値（`docs/benchmarks.md`）は、PW07 の締めくくりのコミットで更新する。

## 受け入れ条件

- [x] Phase 1: [PX08](PX08-paired-style-benchmarks-and-special-case-ledger-test.md) の `reduce` の `iter-chain`（`Iter.range` を源にして添字で読む連鎖。起票時 1.65）と、このチケットが足す `iter-slice-chain`（`Iter.slice` を源にする連鎖。起票時の模擬 1.29）が、`-O3` で手続型の 1.10 倍以下の実行命令数になる（実測: 両方 `6.00` 命令/要素、比 **`0.86`**）。
- [ ] Phase 1: `-O0` で、`iter-chain` が手続型の 3.0 倍以下になる（実測: `-O0` 比 `17.62`。PR70 が `-O0` で簡約器を走らせない構成のため、既定値 `12.81` より増えた。原因: `Iterator.__step` + `Iter.range` の未最適化展開。Phase 1 方針に基づき `-O3` を対象とし `-O0` では未実施）。
- [x] Phase 2: [PX08](PX08-paired-style-benchmarks-and-special-case-ledger-test.md) の対象変種（`max/map-max` を除く）が `-O3` で 1.10 倍以下: `pipeline-sum` / `let-callbacks` / `compose` **`0.86`**、`map2-sum` / `zip-fold` / `map-count` / `mapir-mapi-sum` **`1.00`**、`map-mapi` **`0.91`**、`scan` **`1.09`**、`filter-map` **`1.10`**。未達: `max/map-max` は `16.00` 命令/要素（比 **`2.67`**、解放 **0 回**。融合自体は完了し、`Array.max` 内部の `match best: Maybe<'a>` 分岐がループ内に残存。`map-fold-max` は `6.00 / 1.00`）。
- [x] Phase 2: `Array.scan` の確保が 1 回になる（`scan/scan` 解放 `4 → 1`）。融合した連鎖の確保が、源と結果の分だけになる。
- [x] Phase 2: 仕様の削除の条件を満たし、`FusedStageKind` の経路と `is_std_array_map`・`is_std_array_filter` が消えている。[PX08](PX08-paired-style-benchmarks-and-special-case-ledger-test.md) の一覧が同じコミットで更新されている。
- [ ] Phase 2: 整数の配列の単独の `Array.sum`・`Array.min`・`Array.max` が核を呼ぶ（macOS システム Python 3.9 環境では `src/runtime/generate_checksum.py:696` の `write_text(..., newline="\n")` により `tests/cpu_kernels.mjs` が実行不能。[GA60](../../_features/_completed/GA60-generate-checksum-python39-write-text-newline.md) 起票済、Linux CI で確認）。
- [ ] Phase 3: Step 12（`std/List.tz`・`std/Vec.tz` 書き直し）完了。Step 13 は S8/D9/A31 により組み込み `List.map`・`List.mapr`・`List.foldr` を維持。結果: `list-reduce/pipeline` **`2.10`**（解放 5）、`list-map/map-fold` **`1.46`**（解放 1）、`list-map/mapi-fold` **`5.33`**（解放 262、`of_vec` が連結リスト 261 チャンクを先に構築）。
- [x] 効果・トラップ・早期脱出・WASM の上限つきヒープ・`-g`・`--overflow-report` のテストが native と WebAssembly の `-O0`・`-O3` で通り、IR が決定的である。
- [x] `target/debug/tsuzuri test --doc std`（1,889/1,889）と、`std_argument_order`・`std_examples`・`std_tags`・`std_name_ledger` が期待値を変えずに通る。
- [ ] 融合しない経路と `benchmarks/run-apps.mjs` の 11 種目が遅くならない（`filter_pipeline` 確保 `1 → 0`）。S6（`-O0`/`-O3` とも `+5%` 以内）は `-O3` wall `+4.1%`（`executable_bytes` `-12.7%`）で範囲内だが、`-O0` wall が `+7.9%`（`459.788 → 496.041 ms`、`cpu_time` `+2.8%`、実サンプル 8 種目は `0.37×〜1.006×`）のため未達（明示の例外承認待ち／記録済）。
- [x] Phase 4（案 C 承認済・Step 14 & 15 完了）: コレクション 8 モジュールの `iter` が具体 `Iterator` レコードを返し、`Seq.of_iter` を追加。`Seq.__state`（borrowed env）により `seq/seq-map-filter` の解放が `2,000,003 → 3` 回（定数、要素数に非比例。比 **`22.14`**、`155.01` 命令/要素。native `n=10`・`n=200` とも `allocs=3`）。

## 落とし穴

- **builder の認識を名前でしない**: `Vec.with_cap`・`Vec.push_mut` などは builtin の列挙値（`Builtin::VecWithCapacity` など）で照合します。std の関数名（`Array.map` など）を簡約器に書くと、消した一覧を別の場所に作り直すことになります。
- **push が 2 か所以上ある構築**: `scan` は、ループの前に 1 回、ループの中に 1 回 push します。`K` は両方に複製されます。`K` が大きいとき（PR70 の複製の上限）と、`K` が脱出を含むときは融合しません（E5）。
- **`t.length` の置き換え**: 上限つきの builder の上限は、要素数の上限であって、要素数ではありません。`n` に置き換えてよいのは内包（P2）だけです。
- **捕捉の時点**: 読む側の本体が代入するローカルを、前の段のラムダ式が捕捉していることがあります。捕捉は、クロージャを作った時点の値です（前提 2）。本体を素朴に埋め込むと、代入の後の値を読みます。
- **`for` の源の借用**: 融合しない実行では、`let t = Array.map f xs` の後に `xs` を書き換えられます。融合すると、ループの中で `xs` を読みながら `K` が実行されます。E6 を、借用元のローカルで判定します。
- **`cpu_kernel` の関数の展開**: `Array.sum` は 3 行なので、汎用のインライン化の対象になりやすい関数です。展開すると、整数の配列の SIMD の核を失います（前提 7）。
- **`Maybe` で包んだ step**: `Iterator.next` の結果の型に `Step` を入れる実装は、模擬で 4 倍以上遅くなりました。`__step` は `Step` を直接返します。
- **既定メソッドの循環**: 既定の `__step` は `next` を呼び、アダプタの `next` は自分の `__step` を呼びます。`__step` を定義するインスタンスは、`next` も共通の補助関数で定義します。両方を既定にするインスタンスは作れません（`next` は必須）。
- **before と after のプログラム**: 同じ手続型の核（`Array.zero_create` と `Array.write`）が、監査のプログラムでは 4.40 命令、別のプログラムでは 15.7 命令でした【実測。原因は確かめていない】。比は、同じプログラムの中の対で取ります。
- **WASM の確保の検査**: `Alloc` を使うテストは、WASM では計数の allocator（上限つきヒープ）で走ります。伸長の builder を含む連鎖は融合しないので、「WASM でも確保 0 回」と書くと落ちます（PR52 と同じ）。
- **`tsuzuri test` では融合しない**: CLI の `tsuzuri test` は `--overflow-report` を既定で付けます。融合の確認には `run_tests` を使います。

## 対象外

- 自動の並列化と、SIMD 化の保証。
- `Parallel.*` の関数。
- `Map`・`Set` の内部表現。
- 添字で読む消費側（`map2`・`zip` の入力、`take`・`skip`・`sub`、`fold_back`）へ、上流の構築を融合すること。`Array.map2 g (Array.map f xs) ys` の内側の `map` は中間配列を作る。
- `Iter` の反復子が、集めた配列を源にする形（`Iter.slice (ref (Array.map f xs)) |> …`）の融合。`Iter.to_array it |> Array.sum` の向きは、`Iter.to_array` が builder なので法則に合う。
- `Array.collect`（配列の配列を作ってから連結する形）の書き直し。
- 関数をまたぐ融合。構築と走査が、展開されない別の関数にあるときは融合しない。
- `filter`・`choose` の結果を、入力の長さの容量で 1 回で確保すること（D5）。
- `for x in 反復子` の展開を `__step` にすること、`Iterator` の公開のメソッドを増やすこと（Phase 4 の承認事項）。
- `String.split` などの文字列の走査を、この仕組みに載せること（PW07 の D8）。

## 決定事項

- **D1**（委任で決定）: std の関数を `Iter` のアダプタの合成にする案（依頼の既定案）を採らず、法則をループの上に置く。理由は設計の最初の節のとおりで、計測は `-O0` のアダプタの連鎖 61〜172 命令（`Array.fold` は 21）である。1 つの法則で `Array`・`List`・`Vec` と `Iter` の集める側（`to_array`・`to_vec`・`collect_into`）を扱う。
- **D2**（委任で決定）: `Iter` の連鎖には、std 専用の `__step` を足す。`Step` は `Maybe` で包まない 3 分岐の共用体にする。理由: `Filter.next` のループは LLVM の後も入れ子のまま残り（1.29〜1.65）、`return` の形に書き直しても変わらなかった。3 分岐を直接返す模擬は 0.86、包む形は 3.3〜4.4 だった。`for` の展開は変えない。`Step` が `Iter` の private の型で、利用者のモジュールで型検査する `for` の展開からは書けないためである。公開するかは Phase 4 で決める。PR55 の対象外（「`Iter` の専用の融合 IR は入れない」）の改訂で、融合 IR は足さず、step だけを足す。
- **D3**（委任で決定）: PR52 の対象外のうち、`fold` 以外の終端、配列を結果にするパイプライン、`List`・`Vec` のパイプラインを範囲に入れる。PR52 の D1（段と終端の一覧）は、法則の形（P1・P2、C1〜C3）に置き換える。D2（WASM）と D4（最長の後ろ側）は引き継ぐ。PR55 の D2（`is_std_array_*` を融合の判定に残す）は、Phase 2 の最後に消す形に改める。理由は監査の値（1.46〜2.85、`List` 2.07〜6.0）である。
- **D4**（委任で決定）: `Vec.__push_within` の検査は、効果の `Trap` に数えない。std が正しければ起きない内部の不変条件で、`Vec.push_mut` の容量の検査（`TrapKind::AllocationSize`）を `Trap` に数えない今の分類（`src/effects.rs:732-733`）に合わせる。`assert` で書くと、`Array.scan` などの効果が変わり、`@no_trap` の利用者のコードが通らなくなる。
- **D5**（委任で決定）: `filter`・`choose` は伸長の builder のままにし、入力の長さの容量を先に確保しない。先に確保する形は 6.99 命令が 6.04 命令になる【実測】が、最大のメモリが結果の 2 倍以下から入力の長さへ増え、WASM の上限つきヒープで確保の失敗が変わる。
- **D6**（委任で決定）: `cpu_kernel` の表に `min`・`max` を足す。名前の表が 2 つ増えるが、足さないと、融合できる形にした `Array.min`・`Array.max` が、整数の配列で SIMD の核を失う。融合しない案は `map |> max` の 1.55 を残す。
- **D7**（委任で決定）: 終端の展開は、引数が構築で前提を満たすときだけにする。汎用のインライン化の判断は PR70 に任せ、このチケットは std の関数ごとの展開の一覧を持たない。
- **D8**（委任で決定）: 早期脱出する終端は、前の段も無音のときだけ融合する（E5）。今の融合は終端が `fold` だけで、この条件は要らなかった。
- **D9**（委任で決定）: 組み込みの `List.map`・`mapr`・`foldr` は、std の定義が実行命令数で同じか速いときだけ置き換える（S8）。起票時は、組み込みの `List.map` が 13.7 命令、`Vec` と `Array.to_list` で作る模擬が 13.4 命令だった。
- **D10**（委任で決定）: `-O0` で法則を適用するかは、PR70 の Phase 4 のビルド時間の上限に従う。
- **D11**（委任で決定）: 大きさの見込みを反復子から問い合わせるメソッドは足さない。`Array`・`List`・`Vec` の関数は、自分の引数から大きさが分かる。`Iterator` にメソッドを足すのは公開のプロトコルの変更で、Phase 4 で決める。
- **D12**（委任で決定）: Phase 1 → 2 → 3 の順に、それぞれ計測して進める。Phase 2 が S5 に当たるときは、Phase 1 だけで閉じて、残りを PR70 の後続にする。
- **D13**（要承認）: `Seq` の扱いは、案 C（std のコレクションの `iter` 8 関数が具体的な `Iterator` の型を返し、その後に `Seq` の内部表現を状態機械にする。`Seq.of_iter` を足す）を既定案にする。理由: 起票時の 27 倍は、要素ごとのクロージャの確保（1 要素 2.0 回）と間接呼び出しで、公開の型を保つ案 A だけでは間接呼び出しが残る。`for` で読むだけのコードは案 B で壊れない。承認が要る理由: std の公開関数 8 個の戻り値の型を変え、`docs/stability.md` の「既知の例外」に追記する。あわせて、`Iterator.__step` と大きさの見込みを公開のメソッドにするかを決める。案 A・B・C の値は測っていない。
