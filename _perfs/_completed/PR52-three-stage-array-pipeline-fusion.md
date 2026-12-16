# PR52: `filter` を含む、または `map*` を 2 段以上つないだ `Array` パイプライン（`map |> filter |> fold` など）を 1 つのループに融合し（PR43 の対象外項目）、名前つきの関数を読み取りの callback へ渡すときの adapter を捕捉しない形にする

| 項目 | 内容 |
| --- | --- |
| ID | PR52 |
| 分類 | 実行速度・メモリ（`Array` の正格なパイプラインで、中間配列の確保と DRAM の往復を除く。名前つきの関数の callback の adapter が要素ごとに確保するのを除く） |
| 優先度 | P2（項目 A: 名前つきの 2 引数の関数（利用者の `def` と `Int.max` などの組み込み）を既定の `Array.fold`・`List.fold` に渡すと要素ごとに 1 回確保し、同じ意味のラムダより約 5.5 倍遅い【実測】。AGENTS.md の「同じ意味の書き方が別の性能の経路を選ばない」に反する。融合の拡張（Phase 1・2）だけなら P3: PR43 と `Iter`（C19）が主な場合を既に扱い、この形を使う既存のベンチマークがない） |
| 規模 | M（項目 A は S、Phase 1 は入れ子の呼び出しとパイプラインの形で M、Phase 2 は単一使用の `let` の連鎖で S） |
| 依存 | [PW02](PW02-wave2-runtime-and-formatter-measures.md), [PR43](PR43-direct-array-map-lowering-and-effect-proven-fold-fusion.md) |
| 後続 | [PR53](../PR53-closed-world-dyn-devirtualization.md)（弱い依存。同じレーンで PR52 の後に入る）, [PW03](../PW03-wave3-conditional-measures-after-remeasurement.md) |
| 関連 | [C19](../../_features/_completed/C19-zero-alloc-value-iterator-protocol.md), [PR39](PR39-native-alloc-noalias-literal-concat-fold-and-fold-direct-call.md), [F11](../../_features/_completed/F11-wasm-memory-limit.md) |
| 親 | [PW03](../PW03-wave3-conditional-measures-after-remeasurement.md) |
| 状態 | done |
| 起票 | 2026-12-14（性能改善計画（改訂 2）の独立検証に基づく起票。HEAD `81f331fe`。2026-12-15 のレビューで、融合の対象の範囲、確保とトラップと fast バックエンドの検査の方法、CI のラベルを改めた。同じ日に、名前つきの関数の callback の adapter（項目 A。D7）を範囲に加えた。HEAD `c4c1db8e`） |
| 承認 | 不要（PR43 の前例。生成コードだけを変え、結果・トラップ・副作用の順序を変えない。既定の生成 IR と、`Alloc` の計数で見える確保の回数が変わる判断を決定事項 D5 に記録する。項目 A は、`@no_alloc` の関数で名前つきの関数を読み取りの callback へ渡すプログラムの `E1031` もなくす。言語仕様は adapter の確保を定めておらず、`E1031` の help 自身が名前つきの関数を勧めるので、実装の誤りの修正として扱う判断を D7 に記録する） |
| 改善する劣位 | `map` と `filter` をつないで畳み込む `Array` のパイプラインは、PR43 の融合（`map*` 1 段 → `fold*`）の対象外で、段ごとに中間の配列を作る。1,000,000 要素の i64 の `map → filter → fold` は 1.40〜1.43 ms で、`filter` の条件を畳み込みの関数へ移して PR43 の形にすると 0.61〜0.63 ms、手書きのループは 0.61 ms（起票時の模擬、高負荷下）。項目 A: 値で受ける引数を持つ名前つきの 2 引数の関数を既定の `Array.fold`・`List.fold` に渡すと、捕捉つきの adapter が 1 引数ずつの段階適用で呼ぶので、1,000 要素で確保 1,001〜1,003 回（ラムダの形は 0 回）、200 回 × 1,000,000 要素の `map → fold` で 0.50 s（ラムダの形は 0.09 s）【実測、`-O3`、負荷平均 約 8】 |
| 手本にする既存実装 | PR43 の 2 段の融合: `src/llvm/emitter_expr.rs` の `extract_array_map`（:5184-5259）・`fusion_effects_allow`（:5305-5335）・`emit_fused_map_fold`（:5521-5668）・`try_fuse_inline_map_into_fold`（:5670-5735）。融合の効果の条件: `src/effects.rs:4659-4672`（`FUSION_FORBIDDEN_MAP`・`FUSION_FORBIDDEN_FOLD`）。テストの形: `tests/arrays.rs:951-1120`（`pr43_direct_array_map_and_effect_proven_map_fold_stream_fusion`）。トラップの境界のテストの形: `tests/fixtures/trap_return/Main.tz` の `fill_div` と `tests/trap_return_host.c` |
| 主な影響ファイル | `src/check/checker_expr.rs`（項目 A）, `src/llvm/emitter_expr.rs`, `src/llvm_escape.rs`, `src/llvm.rs`（Phase 2 だけ）, `tests/arrays.rs`, `tests/effects_higher_order.rs`（項目 A）, `tests/fixtures/trap_return/Main.tz`, `tests/trap_return_host.c`, `tests/trap_return.mjs`, `tests/benchmark_apps.mjs`, `benchmarks/apps/Main.tz`, `benchmarks/apps/host.c`, `benchmarks/apps/reference.c`, `benchmarks/apps/reference.cpp`, `benchmarks/apps/reference.rs`, `benchmarks/apps/reference.go`, `benchmarks/apps/reference.zig`, `benchmarks/apps/reference.mjs`, `docs/architecture/04-ownership-and-lowering.md`, `docs/language/03-types-and-memory.md`・`docs/language/05-control-and-expressions.md`（項目 A。ほかに Tsuzuri-Reference の docs/stdlib/collections/array.md・list.md と docs/expressions/contracts-and-attributes.md。生成物と計測の公開先は「ドキュメント」の節） |
| 計測対象 | 新設する `benchmarks/apps` の `filter_pipeline`（1,000,000 要素の `map → filter → fold`）の実行時間・確保回数・ピーク RSS（`node benchmarks/run-apps.mjs`）。項目 A: 「現状と計測」の再現のプログラム（名前つきの関数とラムダの `Array.fold`・`List.fold`・`Array.map`）の確保回数と、200 回 × 1,000,000 要素の `map → fold` の実行時間。非退行: apps の全種目（特に PR43 の `closure_pipeline`）、`tests/arrays.rs` の確保回数と IR の形 |

## 実装者向け早見

- 範囲: PR43 が融合する「`map*` 1 段 → 前向きの `fold*`」を、「`map*`（`map`・`mapi`・`mapr`・`mapir`）と `filter`（`where`）を任意の段数つないだ連鎖 → 前向きの `fold*`（`fold`・`foldr`）」へ一般化し、中間配列を作らない 1 つのループへ下降する。対象は、`filter`・`where` を 1 段以上含むか、`map*` を 2 段以上つないだ連鎖である（`map*` 1 段だけは PR43 の経路のまま）。Phase 1 は入れ子の呼び出しとパイプライン（`|>`）の形、Phase 2 は単一使用の `let` の連鎖。
- 項目 A（融合と独立。Phase 1 の前に実装する）: 名前つきの関数（利用者の `def`、std・組み込みの関数）を、読み取りの callback（2027 の既定の `Array`・`List` の `map`・`mapi`・`iter`・`iteri`・`fold`・`fold_back`）へ渡すと、引数の参照の有無を合わせる adapter（`src/check/checker_expr.rs:10041` の `callback_adapter`）が関数値を捕捉し、2 引数の関数を 1 引数ずつ段階適用で呼ぶ。そのため要素ごとに確保し、PR43 の融合も働かない。関数の参照（`TypedExprKind::Function`・`GenericFunction`）のときは捕捉せず、adapter の本体から直接呼ぶ（設計の項目 A、D7）。融合の Phase 1 が名前つきの関数の連鎖も扱えるようにする前提でもある。
- 健全性の条件は、PR43 の規則を段の数へ広げたものだけにする。
  - 先頭の段だけがトラップ・発散してよく、2 段目以降（`filter` の述語を含む）と畳み込みの関数、ループの前へ移る式は `PURE_FORBIDDEN | Alloc | Trap | Diverge` を含まない。
  - `filter` の入力の要素型と、段と段の間の要素型は drop を持たない。源の要素型は、先頭の段が `map*` なら PR43 と同じく drop を持ってよい。
  - WASM の上限つきヒープ（`--allocator host` 以外の WASM。既定。`src/llvm.rs:3484` の `wasm_limited_heap`）では `@tz.wasm.heap_fits`（F11）を保つ（D2）。
- ゼロ確保の遅延パイプラインは、`Iter`（C19）が既に提供している（`docs/language.md:4258` の `map`・`filter`・`fold` などのアダプタ）。計画の初版が勧めた `Seq` は、クロージャによる型消去のストリームで（`docs/language.md:4234`）、ゼロ確保ではない。本チケットは、利用者が書いた `Array` の正格なパイプラインを書き換えなしに速くする。
- Wave: 本チケットは Wave 3 の子チケットで、親は PW03。実装は Wave ごとに進め、各 Wave は 1 つのバッチトレインの PR（AGENTS.md の CI 節、G70）にまとめる。子チケットごとに 1 つの自己完結したコミットを作り、最後に PW03 の締めくくりのコミットを置く。本チケットは Wave 2 の親 PW02 に依存するので、`node scripts/repo-kb.mjs train` は Wave 2 が閉じてから本チケットを選ぶ。Wave 3 は Wave 2 の後の再計測で取捨選択する（PW03 の D1）。
- レーン: PR53 と `src/llvm/emitter_expr.rs`（Phase 2 では `src/llvm.rs` も）を共有するので、同じレーンで PR52 → PR53 の順に入れる。PR53 の依存の欄の弱い依存 `(PR52)` が、`repo-kb train` にこの順序を伝える。意味の依存はなく、同じファイルを順に変えて衝突を避けるための順序である。
- 計測と CI:
  - before／after は PX01 の形式で `target/perf/PR52-before`・`target/perf/PR52-after` に保存し、`node benchmarks/metrics.mjs report target/perf/PR52-after --baseline target/perf/PR52-before` の表を完了報告に添える。
  - 計測は専用の計測機で、負荷のない状態で行い、速度の閾値を共有 CI の合否にしない（AGENTS.md）。効果を計測で確かめられない場合は既定の経路にせず、結果を記録して判断を仰ぐ（`_perfs/README.md` の運用ルール）。
  - ラベル: `ci:targets`。`benchmarks/apps` の検証（`tests/benchmark_apps.mjs`・`run-apps.mjs --quick`）は `targets.yml` の `strings-tools` の群、`tests/trap_return.mjs` は `targets.yml` の `suites` の群と `windows.yml` だけで走り、`ci.yml` では走らない。Wave 3 のトレインが `ci:full` を付けるなら、それで覆われる。
- 最初に読む: ① `src/llvm/emitter_expr.rs:5131-5385`（`std_array_fold_target`・`std_array_map_target`・`peel_shared_borrow`・`extract_array_map`・`extract_forward_fold`・`fusion_effects_allow`・`try_defer_fused_map`） ② `:5521-5735`（`emit_fused_map_fold`・`try_fuse_inline_map_into_fold`） ③ `:5737-5846`（`try_emit_array_fold_call`・`try_emit_array_fold_pipe` からの呼び出し） ④ `src/effects.rs:4659-4760` ⑤ `std/Array.tz:293-308`（`where`・`filter`） ⑥ `tests/arrays.rs:951-1120`。

## 目的

`filter`（`where`）を 1 段以上含むか、`map*` を 2 段以上つないで前向きの畳み込みで終わる `Array` のパイプラインで、中間配列の確保と往復を除き、手書きのループと同じ速さにする。1,000,000 要素の i64 の `map → filter → fold` で、起票時の模擬では 1.40〜1.43 ms が 0.61〜0.63 ms（約 2.3 倍）になる。PR43 の 2 段の融合と同じ健全性の規則を保ち、結果・トラップ・副作用の順序を変えない。

## 着手条件と停止条件

### 着手条件

- PW02 が `done` で、Wave 2 の after（`target/perf/PW02-after`。Wave 3 の before）が記録されていること。PW03 の取捨選択で、本チケットを進めると決まっていること（PW03 の D1）。見送ると決まったら、`rejected` にして `_completed/` へ移し、同じコミットで PW03 の依存と PR53 の弱い依存 `(PR52)` を直す。
- PR43 の 2 段の融合が HEAD で働いていること（`tests/arrays.rs` の `pr43_direct_array_map_and_effect_proven_map_fold_stream_fusion` が通る）。
- 実装手順 1 の `filter_pipeline` を足したうえで、コンパイラを変える前の release ビルドで before を `target/perf/PR52-before` に保存していること。`filter_pipeline` は PW02-after にない種目なので、このチケットの before で測る。計測は専用の計測機で、負荷のない状態で、PW02-after と同じ手順で行う。

### 停止条件

- **S1**: 融合したプログラムで、結果、トラップの有無・種類・位置、副作用の順序が 1 件でも変わる場合（`--trap-mode return` と `Domain.run` を含む）。
- **S2**: WASM の上限つきヒープで、融合の前に起きた「単一の確保が上限を超える」トラップ（`@tz.wasm.heap_fits`）が起きなくなるか、新しく起きる場合。
- **S3**: `filter_pipeline` の after が before より 3 回の試行の幅を超えて速くならない場合。融合を既定の経路にせず、結果を記録して判断を仰ぐ（`_perfs/README.md` の運用ルール）。
- **S4**: 生成 IR が 2 回のビルドで一致しない場合（決定性）。
- **S5**（項目 A）: 名前つきの関数の形の確保の回数か値が、同じ意味のラムダの形と一致しない場合。関数の参照でない callback の adapter の形か、構築の評価の回数が変わる場合。原因を調べてから進め、即興で回避しない。

## 現状と計測

### 起票時の調査（2026-12-14、HEAD `81f331fe`）

- PR43 が融合する形: 前向きの `Array.fold*` の入力が `Array.map*` の結果のとき（入れ子の呼び出し、パイプライン、直前の単一使用の `let`）、`emit_fused_map_fold`（`src/llvm/emitter_expr.rs:5521-5668`）が中間配列なしの 1 つのループを出す。入口は `try_emit_array_fold_call`（:5737）と `try_emit_array_fold_pipe`（:5792）から呼ぶ `try_fuse_inline_map_into_fold`（:5670）と、`let` の処理（:1000-1008）が呼ぶ `try_defer_fused_map`（:5337）。
- 認識する `map` の段は `map`・`mapr`・`mapi`・`mapir` だけで（`src/llvm_escape.rs:34-49` の `is_std_array_map`。別名の `map_owned`・`mapi_owned` は `src/check.rs:5558-5576` の `BORROWING_APIS` で同じ関数になる）、前向きの畳み込みは `fold`・`foldr`（`extract_forward_fold`、:5261-5303）。
- `Array.filter` は std の関数で（`std/Array.tz:308`）、`where`（:293-299）が `Vec.push_owned` で `Vec` を伸ばし、`Vec.to_array` で配列にする。融合の対象外で、伸長のたびに再確保がある（伸長の規則は `src/llvm_bulk.rs` の `emit_vec_grow_one`）。
- PR43 の「対象外」: 「3 段以上の任意 `filter` / `flat_map` 一般ストリーム融合器（必要に応じて拡張可能な構造にとどめる）」。Tsuzuri の `flat_map` に当たるのは `Array.collect`（`std/Array.tz:547-553`）。
- 融合の効果の条件（PR43）: `FUSION_FORBIDDEN_MAP` = `PURE_FORBIDDEN`（`src/effects.rs:4662`）、`FUSION_FORBIDDEN_FOLD` = `PURE_FORBIDDEN | Alloc | Trap | Diverge`（:4667-4672）。
  - `fusion_effects_allow`（`src/llvm/emitter_expr.rs:5305-5335`）は、`map` の関数を前者で、`fold` の関数と、パイプラインの形で前へ移る `init` を後者で検査する。
  - `map` の結果の要素型は drop を持たないこと（`needs_drop`、:5354・:5710）、状態の型は drop も借用も持たないこと。源の要素型は drop を持ってよい（値で受ける `map` は要素を複製して渡す。:5632-5637）。
  - `-g`（`debug_scope`）と `--overflow-report`（`overflow_counted`）の本体では融合しない（:5343-5347・:5680-5686）。
  - WASM の上限つきヒープ（`wasm_limited_heap`）では、中間配列の大きさに対する `@tz.wasm.heap_fits` をループの前に 1 回出す（:5600-5604）。
- PR43 の今の制約: 既定の `Array.fold`（今の版では `foldr`。要素は `ref`。`BORROWING_APIS`）に、要素の引数が `own` の名前つきの `def` を渡すと、捕捉つきの適合用のラムダが作られ、PR43 の形でも融合しない。2026-12-15 の検証で、確保は adapter と段階適用の分だけでなく要素ごとにもあると分かったので、項目 A として範囲に加えた（次の節）。
- 今の融合しないパイプラインの IR（`map → filter → fold`、`--emit llvm -O3`）は、`map` のループを特殊化（`@tz.specialized.N`）で展開し、`filter`・`fold` を部分適用の記述子（`@tz.desc.Array.…`）を通した間接呼び出しで呼ぶ。核の関数の本体に `@tz.fn.Array.` の名前は出ない【実測、2026-12-15】。`--emit llvm` は LLVM の最適化の前の IR である（`-O3` でも、同じ本体のラムダと特殊化をまとめ、`alwaysinline` を付けるだけ）。
- 既存のベンチマーク: `benchmarks/` に 3 段のパイプラインはない。`Array.filter` を使うのは `benchmarks/tzroutine/Main.tz:64-66`（クイックソートの分割）だけで、畳み込みに続かない。apps の `closure_pipeline`（PR43 で 2.905 → 1.637 ms、確保 16 MB → 8 MB）は 2 段の形。

### 計測（模擬。既存のベンチマークの外の小さなプログラム）

条件: `target/release/tsuzuri`（`2026.12.14+stable.1`）、`-O3 --cpu generic`、Apple M1 Max、1,000,000 要素の i64。複数の計測が重なった高負荷下（負荷平均 10〜44）で、変種を交互に実行した。3 つの変種の結果は一致した。絶対値は暫定で、専用の計測機で取り直す。

| 変種 | 時間（中央値の範囲） |
| --- | ---: |
| `map → filter → fold` を段ごとに実行（今の下降。`map` の結果の配列と `filter` の `Vec` を作る） | 1.40〜1.43 ms |
| `filter` の条件を `fold` の関数の中へ移した `map → fold`（PR43 が融合する形） | 0.61〜0.63 ms |
| 手書きの 1 つのループ | 0.61 ms |

### 項目 A: 名前つきの関数の読み取りの callback（2026-12-15 の検証。HEAD `c4c1db8e`）

条件: `target/release/tsuzuri`（`2026.12.14+stable.1`）、macOS arm64（Apple M1 Max）、`--allocator counting`、1,000 要素の i64。確保は `Alloc.snapshot`・`Alloc.since` で数えた。native の `-O0` と `-O3` で同じ数だった（WebAssembly は未計測）。結果の値はどの形でも一致した。

| 書き方（`fold_own :: own i64 -> own i64 -> i64`、`fold_ref :: own i64 -> ref i64 -> i64`、`double_own :: own i64 -> i64`） | 確保の回数（バイト） |
| --- | ---: |
| `(ref xs) \|> Array.map (\x -> x * 2) \|> Array.fold (\total value -> total + value * 3) 0i64`（ラムダ） | 0 |
| 同じ連鎖の `Array.fold fold_own 0i64`（名前つき、`own` の要素） | 1,003（32,040） |
| 同じ連鎖の `Array.fold_owned fold_own 0i64`・`Array.fold fold_ref 0i64`（向きの合う名前つき） | 0 |
| 入れ子の `Array.fold fold_own 0i64 (ref (Array.map (\x -> x * 2) (ref xs)))` | 1,002（32,016） |
| `(ref xs) \|> Array.map double_own \|> Array.fold_owned (\total value -> total + value * 3) 0i64` | 2（8,016） |
| `Array.fold Int.max 0i64 (ref xs)`（組み込みの関数） | 1,001（24,016） |
| `Array.fold (\m v -> Int.max m v) 0i64 (ref xs)` | 0 |
| `List.fold fold_own 0i64 (ref ys)`（1,000 要素のリスト） | 1,001（24,016） |
| `List.fold (\t v -> t + v * 3) 0i64 (ref ys)` | 0 |

- 原因: `callback_adapter`（`src/check/checker_expr.rs:10041-10139`）は、引数の参照の有無が期待の型と違う関数値を、その値を捕捉するラムダで包み（`captures: vec![captured]`、本体は `Call(Local(captured), …)`）、`Block` で値を 1 回だけ評価する。`-O3` の IR（`--emit llvm`）では、adapter の本体（`@tz.fn.$lambda.N`）が捕捉した `fold_own` の closure を 1 引数ずつ呼び（`call %tz.closure %apply(i64 %total, …)` が部分適用の closure を返し、それを要素で呼ぶ）、要素ごとに 24 B の環境を確保する。パイプラインの形では、ほかに中間の配列、adapter の環境、`Array.foldr` の部分適用の環境（`@tz.desc.Array.foldr.$mono.N`）の 3 回を確保し、間接呼び出しで畳み込む（PR43 の融合が働かない）。
- 時間: 200 回 × 1,000,000 要素の `map → fold`（`-O3`）は、ラムダと `fold_owned` の形が 0.09 s、`Array.fold fold_own` が 0.50 s（約 5.5 倍）だった【実測、3 回とも同じ、負荷平均 約 8】。
- 効果の属性: `@no_alloc` の関数の `Array.fold fold_own 0i64 xs` は `E1031`（「this expression needs a closure environment; use a named function, or a lambda that captures nothing」）になり、ラムダの形は通る（`tsuzuri check`）。help が勧める名前つきの関数で失敗する。言語仕様の `alloc` の規則（`docs/language/05-control-and-expressions.md:829`）は「捕捉のあるクロージャの生成」と「部分適用」を数えるが、adapter はどちらも利用者が書いたものではなく、adapter について仕様が書くのは「構築を 1 回だけ評価する」こと（`docs/language/03-types-and-memory.md:176`）だけである。
- 再現: 上の表の書き方を 1 つの `main` に並べ、`tsuzuri run Main.tz -O3 --allocator counting` で `Alloc.since` の `allocs`・`bytes` を出す（`check` だけなら `@no_alloc` の関数を足す）。

### 期待効果

| 指標 | 今 | 本チケットの後 |
| --- | --- | --- |
| 1,000,000 要素の i64 の `map → filter → fold` | 1.40〜1.43 ms【実測、模擬、高負荷下】 | 約 0.61〜0.63 ms（約 2.3 倍）【実測モデル。PR43 の形と手書きのループ、高負荷下】 |
| 中間の確保 | `map` の結果（8 MB）、`filter` の `Vec` の伸長と配列化 | 0 回（native と `--allocator host` の WASM。既定の WASM では `filter` を含む連鎖を融合しない: D2） |
| キャッシュに収まる小さい入力 | ― | 差は小さい【未計測】 |
| 既存のベンチマーク | ― | 0（この形を使うものがない） |
| 項目 A: 名前つきの 2 引数の関数を渡す `Array.fold`・`List.fold`（1,000 要素） | 確保 1,001〜1,003 回【実測】 | 0 回（ラムダの形と同じ）【推定。adapter が捕捉しなければ、残る確保は段階適用と環境の分だけで、どちらもなくなる】 |
| 項目 A: 200 回 × 1,000,000 要素の `map → fold` | 0.50 s【実測、負荷平均 約 8】 | 約 0.09 s（ラムダの形と同じ。約 5.5 倍）【実測モデル。同じ条件のラムダの形】 |

### 計画の初版からの訂正（実装に関わるもの）

- 「中間確保の 100% 除去で 2〜5 倍」: 大きい入力で約 2〜2.3 倍。5 倍の根拠はない。
- 「全要素を同じ順に評価する形に限る」では足りない。PR43 の実際の規則（先頭の段だけがトラップ・発散してよく、後ろの段は `PURE_FORBIDDEN | Alloc | Trap | Diverge` を含まない）を全段へ適用し、F11 の `heap_fits` も保つ。
- 「ゼロ確保には `Seq` を使う」は誤り。`Iter`（C19）を案内する。
- 「変更対象は `src/llvm/emitter_builtins.rs`」は誤り。融合は `src/llvm/emitter_expr.rs`・`src/llvm_escape.rs`・`src/effects.rs` にあり、`emitter_builtins.rs` に `Array` の融合のコードはない。

## 変えてはいけない意味

- 結果の値（整数の折り返し、浮動小数の丸め・NaN・符号付きゼロ）。畳み込みの関数は添字の昇順に適用する。
- トラップの有無・種類・位置。先頭の段が i 番目の要素でトラップするとき、2 段目以降と畳み込みの関数が 0..i-1 の要素で既に実行されていても観測できないこと（純粋・確保なし・トラップなし・停止する）が、融合の前提である。
- 副作用の順序。`PURE_FORBIDDEN`（`Io`・`Debug`・`Extern`・`Atomic` など）を含む関数のある連鎖は融合しない。
- `filter` の後の `mapi`・`mapir` の添字は、絞り込んだ後の配列の添字（0 から数え直す）。元の配列の添字ではない。
- 評価の順序のうち観測できるもの。式の評価の順序は元の順序を保ち、ループだけを 1 つにまとめる。後ろの段のクロージャの式・部分適用の束縛引数・`init` がループの前へ移る場合は、それらが `FUSION_FORBIDDEN_FOLD` を含まないことを確かめる。
- WASM の F11: 単一の確保がメモリの上限を超えるときのトラップ（`@tz.wasm.heap_fits`）。累積の使用量によるメモリ不足は、中間の確保を省くと起きなくなりうる。これは PR43 と同じ扱いである。
- トラップの境界（`Domain.run`・`--trap-mode return`）で、境界の中の block がすべて解放されること。
- `-g` と `--overflow-report`（`test` では既定）のビルドでは融合しない（PR43 と同じ）。
- 融合しない形の下降と、PR43 の 2 段の融合の出力は変えない（`map*` 1 段 → `fold*` の IR は今と同じ）。
- 項目 A: adapter の引数の変換（`coerce_argument` による読み取りビューから値への変換と、その Copy・loan の検査）と、関数の参照でない callback（局所の closure、部分適用、ラムダ、`if` の結果などの式）の捕捉と構築の 1 回だけの評価（`docs/language/03-types-and-memory.md:176`）は変えない。

## 仕様

### 前提とする他チケットのインターフェース

- PR43: `extract_array_map`・`fusion_effects_allow`・`emit_fused_map_fold`・`DeferredFusedMap`（`src/llvm.rs:9186-9199`）と、`deferred_maps`（`src/llvm.rs:9136`）。
- PR39・PR27: 既知の呼び出し（`prepare_known_call`・`reserve_known_call`・`materialize_borrowed_call`、`src/llvm/emitter_expr.rs:5012-5100`）と、クロージャ環境をスタックに置く規則。
- A20: `FusionEffects`（`src/effects.rs:4674-4760`）の `callback_disjoint_from`・`expr_disjoint_from`。
- F11: `@tz.wasm.heap_fits`（`src/llvm.rs:4724-4757`）。
- E14: `--trap-mode return` の `tsuzuri_try_<name>` と、そのテストの土台（`tests/trap_return.mjs`）。
- PW02: Wave 2 の after（`target/perf/PW02-after`）。Wave 3 の before。

### 後続に提供するインターフェース

- 段の連鎖の認識（`map*`・`filter`・`where`）と、連鎖を 1 つのループへ下降する関数。Phase 2 の単一使用の `let` の連鎖と、`Array.choose` を段に足すときの土台。
- apps の `filter_pipeline` のワークロード（C・C++・Rust・Go・Zig・JavaScript の参照実装つき）。

## 設計

### 項目 A: 名前つきの関数の callback の adapter（`src/check/checker_expr.rs`。Phase 1 の前）

1. `callback_adapter`（`:10041`）で、型を合わせた後の `value` が関数の参照（`TypedExprKind::Function(FunctionRef::User(_) | FunctionRef::Builtin(_))`、`TypedExprKind::GenericFunction(..)`。型の注釈の cast を外して判定する）のときは、`Block` の束縛と捕捉を作らない。adapter のラムダは `captures: vec![]` にし、本体を `Call(<value の複製>, arguments)`（関数を直接、全部の引数で呼ぶ）にする。引数（`coerce_argument` の結果）と結果の型は今と同じにする。
2. それ以外の値は今の形（捕捉と `Block`）のままにする。関数の参照の評価には効果がないので、本体の中で呼び出しごとに参照しても、構築を 1 回だけ評価する規則と観測できる違いはない。
3. 捕捉のないラムダは、閉包の環境を確保しない（`docs/language/05-control-and-expressions.md:829` の「捕捉のあるクロージャの生成」に当たらない）。下降では直接呼び出しになり、`-O3` で畳み込みの関数へインライン化できる。PR43 の `extract_forward_fold`・`fusion_effects_allow` は、関数を直接呼ぶ捕捉のないラムダを、利用者が書いたラムダと同じに扱う見込みである（効果は呼び先の関数の効果）。実装の最初に、手順 A の IR で確かめる。
4. 同じ経路は `List` の 6 関数と、引数の参照の有無を合わせるほかの呼び出し（`callback_adapter` の 2 つの呼び出し元 `:833`・`:6409`）にも効く。どの呼び出し元でも値と評価の順序は変わらないので、分けない。

### Phase 1: 入れ子の呼び出しとパイプラインの連鎖

1. **段の認識**: `src/llvm_escape.rs` に `is_std_array_filter`（std の `Array` モジュールの 2 引数の `filter`・`where`。利用者の同名の関数を拾わないよう、`is_std_array_map` と同じく `ModuleOrigin::Std` と `module == "Array"` を確かめる）を足す。`src/llvm/emitter_expr.rs` に `std_array_filter_target` を足す。
2. **連鎖の取り出し**: 畳み込みの入力（`peel_shared_borrow` で共有の借用をはがした式）から内側へ、段を 1 つずつはがす `extract_array_chain` を作る。各段は `Map { id, indexed, by_ref, transform, src_elem, dst_elem, pipe_order }` か `Filter { id, predicate, elem, pipe_order }` で、呼び出しの形とパイプラインの形の両方を受ける（`extract_array_map` の 2 つの腕と同じ）。段と段の間の一時配列は `BorrowOperand`・`Borrow(_, false)` で借りられているので、`peel_shared_borrow` ではがす。最も内側の段の配列の式が連鎖の源である。
3. **融合する範囲（D4）**: 畳み込みから内側へ段を集め、`FUSION_FORBIDDEN_FOLD` を満たす段は集め続ける。`FUSION_FORBIDDEN_FOLD` は満たさないが `FUSION_FORBIDDEN_MAP` を満たす段に出会ったら、その段を融合の先頭の段として含めて止まる。どちらも満たさない段か、認識しない式に出会ったら、そこを源にして止まる。源より内側の段は今の下降（`emit_array_map_loop` か std の `filter`）で中間配列を作り、融合したループはその配列を源として借りる。集めた段が「`map*` 1 段だけ」のときは PR43 の経路をそのまま使い、IR を変えない。
4. **条件**:
   - 各段の関数は既知の呼び出し（`reserve_known_call` が受け、`closure_unaffected_by` を満たす）であること。
   - `filter` の入力の要素型と、段と段の間の要素型は、`needs_drop` が偽であること。源の要素型は、先頭の段が `map*` なら PR43 と同じく drop を持ってよい（値で受ける `map`・`mapi` は要素を複製して渡し、`mapr`・`mapir` は借りる）。PR43 より厳しくすると、`strings |> map len |> fold` は融合するのに `strings |> map len |> filter even |> fold` は融合しない、という経路の分かれが生じる。
   - 状態の型の条件、`-g`・`--overflow-report` の条件は PR43 と同じ。
   - 後ろの段のクロージャの式・部分適用の束縛引数・`init` は、形（入れ子かパイプラインか）によらずすべて `FUSION_FORBIDDEN_FOLD` で検査する（既定案。形ごとに移るかどうかを細かく判定するより単純で、ラムダと関数の参照なら制約にならない）。
5. **ループの形**: 源の添字 i について 1 つのループを出す。各段の値はレジスタ（SSA の値）で受け渡す。

   ```text
   for i in 0 ..< len(src):
       v = src[i]                          ; by_ref の先頭の段は src[i] を借りる
       ; Map 段: v = f(v)、添字つきなら v = f(k_s, v) の後に k_s += 1
       ; Filter 段: if !p(v) then continue
       state = g(state, v)                 ; foldr は v をスタックの枠に置いて借りる
   ```

   - `k_s` は添字つきの段ごとの数え数で、その段に届いた要素の数（絞り込んだ後の配列の添字）。最初の `filter` より前の添字つきの段では `k_s = i` でよい。
   - `mapr`・`mapir`・`foldr` は、PR43 の `mapped_ref_slot` と同じく、値をスタックの枠に置いて `borrowed_element` で借りる。
   - `cover_call` を段ごとに呼び、カバレッジの数え方を保つ。源の借用と一時の解放（`release_operands`・`temporaries` の切り詰め）は PR43 と同じ位置で行う。
6. **WASM の上限つきヒープ（D2）**: `filter` を含む連鎖は融合しない（今の下降）。`--allocator counting` の WASM も上限つきヒープである（`src/llvm.rs:3484`）。`map*` だけの連鎖は、融合前の順序で確保していた中間配列ごとに `@tz.wasm.heap_fits` を出す。最初の中間配列の検査はループの前（融合前も、先頭の段の関数を呼ぶ前に確保していた）、2 番目以降の検査はループの後に段の順で置く（融合前は、前の段の関数をすべて呼び終えてから確保していた。間に実行される後ろの段の関数は観測できない）。空の配列は PR43 と同じく 1 バイトで検査する（:5600-5604）。

### Phase 2: 単一使用の `let` の連鎖（任意。Phase 1 の効果を確かめてから）

- `let a = Array.map f xs` → `let b = Array.filter p (ref a)` → `Array.fold g init (ref b)` のように、各段が直前の単一使用・不変・変更されない `let` でつながる形を、`try_defer_fused_map`（:5337）と `deferred_maps`（`src/llvm.rs:9136`）を連鎖へ一般化して融合する。`DeferredFusedMap`（`src/llvm.rs:9186`）を段の列を持つ形にする。
- `Array.choose`（`std/Array.tz:562-570`。`'a -> Maybe<'b>` で、`Some` の値だけを次へ渡す）を段に足すかは、Phase 1 の後に決める（D1）。

## 実装手順

### 項目 A（Phase 1 の前）

A1. **変更**: なし。**内容**: before を測る。「現状と計測」の項目 A の表の書き方を `target/scratch/PR52/adapter/Main.tz` の `main` に並べ、確保の回数を記録する。200 回 × 1,000,000 要素の `map → fold` の 3 つの形（ラムダ、`Array.fold fold_own`、`Array.fold_owned fold_own`）を別々の実行ファイルにし、専用の計測機で交互に 3 回ずつ測る。**確認**: `target/release/tsuzuri run target/scratch/PR52/adapter/Main.tz -O3 --allocator counting`、`target/release/tsuzuri build <形ごとの Main.tz> -O3 -o <exe>` と `/usr/bin/time -p <exe>`。

A2. **変更**: `src/check/checker_expr.rs`、`tests/arrays.rs`、`tests/effects_higher_order.rs`。**内容**: 設計の項目 A。テスト計画の項目 A のテストを足す。`--emit llvm -O0` の IR で、名前つきの関数の adapter（`@tz.fn.$lambda.N`）が環境を受け取らず、`fold_own` を直接呼び、`@tz.closure.drop` と環境の `@tz.alloc(` がないことを確かめる。PR43 の `pr43_direct_array_map_and_effect_proven_map_fold_stream_fusion` がそのまま通ることも確かめる。**確認**: `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib -E 'test(/pr43|pr52/)'`、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_types -E 'test(/effects/)'`。

A3. **変更**: `docs/language/03-types-and-memory.md`、`docs/language/05-control-and-expressions.md`（と Tsuzuri-Reference）。**内容**: 「ドキュメント」の項目 A。after を A1 と同じ方法で測り、完了報告に before と並べる。**確認**: Tsuzuri-Reference で `TSUZURI_BIN=<Tsuzuri>/target/debug/tsuzuri TSUZURI_REPO=<Tsuzuri> node scripts/check-docs.mjs docs/stdlib/collections/array.md docs/stdlib/collections/list.md docs/expressions/contracts-and-attributes.md`。`node scripts/gen-docs.mjs --check` は統合したブランチで通す。

### Phase 1

1. **変更**: `benchmarks/apps/Main.tz`、`benchmarks/apps/host.c`、`benchmarks/apps/reference.c`・`reference.cpp`・`reference.rs`・`reference.go`・`reference.zig`・`reference.mjs`、`tests/benchmark_apps.mjs`。**内容**:
   - `filter_pipeline`（D3）を足す。Tsuzuri は `(ref values) |> Array.map f |> Array.filter p |> Array.fold g 0i64u` の形で書き、`f`・`p`・`g` はラムダにする（`closure_pipeline` と同じ書き方。名前つきの `def` の形は、項目 A の後に融合することをテストで確かめる）。大きさは `closure_pipeline` と同じ（通常 1,000,000、quick 1,024、上限 10,000,000）。
   - 参照実装は `closure_pipeline` と同じく、ソースの段ごとに中間配列を作る。`reference.mjs` の BigInt の独立した参照でチェックサムを照合する。
   - `tests/benchmark_apps.mjs` の種目の数の検査（`:49` の `assert.equal(workloads.length, 10)`）を 11 にする。
   - そのうえで、コンパイラを変える前の release ビルドで before を測る。

   **確認**: `node tests/benchmark_apps.mjs`、`node benchmarks/run-apps.mjs target/release/tsuzuri --quick`（全言語のチェックサムの一致）、専用の計測機で `node benchmarks/run-apps.mjs target/release/tsuzuri --metrics target/perf/PR52-before`。
2. **変更**: `src/llvm_escape.rs`、`src/llvm/emitter_expr.rs`。**内容**: `is_std_array_filter`・`std_array_filter_target`・`extract_array_chain` と、段ごとの効果の検査（`fusion_effects_allow` を段の列へ一般化）を足す。この段階では下降を変えず、PR43 の IR が変わらないことを確かめる。**確認**: `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib -E 'test(/pr43/)'`。
3. **変更**: `src/llvm/emitter_expr.rs`。**内容**: 連鎖を 1 つのループへ下降する `emit_fused_chain_fold`（`emit_fused_map_fold` を一般化したもの）を作り、`try_fuse_inline_map_into_fold` の呼び出し元（呼び出しの形とパイプラインの形）から使う。融合する範囲の規則（設計 3）、添字の数え数、借用の枠、WASM の `heap_fits` の規則（設計 6）を入れる。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib -E 'test(/arrays/)'`。
4. **変更**: `tests/arrays.rs`、`tests/fixtures/trap_return/Main.tz`、`tests/trap_return_host.c`、`tests/trap_return.mjs`。**内容**: `pr52_multi_stage_array_pipeline_fusion` と、`--trap-mode return` のケースを足す（テスト計画）。fast バックエンドは `run_tests` で確かめる（テスト計画）。CLI の `tsuzuri test` は `--overflow-report` を既定で付け、融合しないので、融合の確認には使わない。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib -E 'test(/pr43|pr52/)'`、`cargo build` の後に `node tests/trap_return.mjs target/debug/tsuzuri`。
5. **変更**: なし。**内容**: `filter_pipeline` の after を測り、生成コードを確かめる。
   - `@tz.fn.Main.filter_pipeline` の本体（`--emit llvm` は LLVM の最適化の前の IR）に、源以外の `@tz.alloc(`、`@tz.desc.Array.`、間接呼び出し、`@tz.fn.Array.`・`@tz.fn.Vec.` の呼び出しがないことを記録する。export の `@tz_filter_pipeline` は、この関数を 1 回呼ぶだけのラッパーなので見ない。
   - 最適化の後のコードは、`--emit object -O3` のオブジェクトを `llvm-objdump -d` で読み、1 つのループであることを記録する。

   **確認**: `node benchmarks/run-apps.mjs target/release/tsuzuri --metrics target/perf/PR52-after`、`node benchmarks/metrics.mjs report target/perf/PR52-after --baseline target/perf/PR52-before`、`target/release/tsuzuri build benchmarks/apps --emit llvm -O3 -o target/scratch/PR52/apps.ll`、`target/release/tsuzuri build benchmarks/apps --emit object -O3 -o target/scratch/PR52/apps.o`。
6. **変更**: `docs/architecture/04-ownership-and-lowering.md`。**内容**: 「ドキュメント」の節のとおり、章の原稿だけを直す。`docs/architecture.md` の再生成は、統合したトレインのブランチで 1 回行う（AGENTS.md の G70。PW03 の締めくくり）。**確認**: 統合したブランチで `node scripts/gen-docs.mjs --check`。

### Phase 2（任意）

7. **変更**: `src/llvm.rs`（`deferred_maps`・`DeferredFusedMap`）、`src/llvm/emitter_expr.rs`（`try_defer_fused_map`、:1000-1008 の `let` の処理）、`tests/arrays.rs`。**内容**: 単一使用の `let` の連鎖を融合する。D1 で決めた場合は `Array.choose` を段に足す。**確認**: 手順 4 と同じテストに `let` の連鎖の場合を足して通す。

### PR の前

8. **変更**: なし。**内容**: T2 を実行する。作業用の `target/scratch/PR52/` を消す。**確認**: `cargo clippy --workspace --all-targets -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --workspace`、`cargo build` の後に `node tests/features.mjs target/debug/tsuzuri array_bulk stdlib`（native と WASM の `-O0`・`-O3`）・`node tests/fast_backend.mjs target/debug/tsuzuri`・`node tests/trap_return.mjs target/debug/tsuzuri`・`node tests/benchmark_apps.mjs`、統合したブランチで `node scripts/gen-docs.mjs --check`、`node scripts/check-pr-ready.mjs`。

## テスト計画

項目 A: `tests/arrays.rs` に `pr52_named_function_read_callback_adapter` を足す（PR43 のテストと同じく IR の検査と、`run_tests` による native・Wasm32 × `-O0`・`-O3` と fast バックエンドの `-O0` の実行）。

- **確保の回数**（`Alloc.snapshot`・`Alloc.since`）: `Array.fold fold_own 0 (ref xs)`、`Array.fold Int.max 0 (ref xs)`、`List.fold fold_own 0 (ref ys)`、`Array.iteri` に名前つきの `own` の関数を渡す形が 0 回で、同じ意味のラムダの形と同じこと。パイプラインの `(ref xs) |> Array.map double_own |> Array.fold fold_own 0` と入れ子の形が、ラムダの連鎖と同じく融合して 0 回になること（PR43 の経路を名前つきの関数でも選ぶこと）。結果の値が、ラムダの形・`_owned` の形と一致すること。
- **IR の形**: 名前つきの関数の adapter が環境を受け取らず、関数を全部の引数で直接呼ぶこと（`@tz.closure.drop`・環境の `@tz.alloc(`・`@tz.desc.` の段階適用がない）。2 回の出力が一致すること。
- **変えない場合**: 関数の参照でない callback（局所の closure、部分適用 `fold_with k`、構築に副作用のある `make_folder ()`）は今と同じく捕捉の adapter を作り、構築を 1 回だけ評価すること（`make_folder` の出力が 1 回）。
- **効果の属性**（`tests/effects_higher_order.rs`）: `@no_alloc` の関数の中の `Array.fold fold_own 0i64 xs`（`fold_own` は確保しない）が `check` を通ること。今は `E1031` になる。`@no_alloc` の関数で、確保する名前つきの関数や部分適用を渡す形は、今と同じく `E1031` であること。

融合の拡張: `tests/arrays.rs` に `pr52_multi_stage_array_pipeline_fusion` を足す。PR43 のテスト（:951-1120）と同じく、`llvm::emit_with_options` の IR の検査（2 回の出力が一致することを含む）と、`run_tests` による native・Wasm32 × `-O0`・`-O3` の実行を行う。

- **形の網羅**: 入れ子の呼び出し、パイプライン、両者の混在。`filter → fold`、`map → filter → fold`、`filter → map → fold`、`map → map → fold`、`map → filter → map → fold`。`filter` と `where`、`map` と `map_owned`、`fold` と `foldr` の組。空の配列、すべてが落ちる場合、すべてが残る場合。源の要素型が drop を持つ連鎖（`string` の配列 → `map` で長さ → `filter` → `fold`）。
- **添字**: `filter` の後の `mapi`・`mapir` が、絞り込んだ後の添字（0 から）を受けること。
- **確保**:
  - native の `run_tests` で、融合した連鎖の `Alloc.since` が源の確保だけであること。
  - WASM の `run_tests` では、`Alloc` を使うテストに計数の allocator が自動で連結され、上限つきヒープになる（`src/llvm.rs:3484`、`docs/language/06-numerics-recursion-abi.md:735`）。`map*` だけの連鎖は融合して中間の確保がなく、`filter` を含む連鎖は融合前と同じ確保の回数であること（D2）。
  - `run_tests` は `--allocator host` の WASM を走らせない（`run`・`test` は `--allocator counting` だけを受ける。`docs/language/06-numerics-recursion-abi.md:699`）。`--allocator host` の WASM での融合は、`llvm::emit_with_options`（`wasm: true`、`allocator: llvm::Allocator::Host`）の IR だけで確かめる。
- **IR の検査**: `@tz.fn.Main.<核の関数>(` の本体で、`@tz.alloc(` の数が源の確保の数だけであること、`@tz.desc.Array.`（部分適用の記述子）と間接呼び出しがないこと、`@tz.fn.Array.`・`@tz.fn.Vec.` の呼び出しがないことを確かめる。名前の検査だけでは足りない（今の融合しない形でも、本体に `@tz.fn.Array.` は出ない【実測】）。native と、`allocator: llvm::Allocator::Host` の WASM で行う。
- **融合しない場合**: 後ろの段がトラップしうる（`\x -> 100 / x > 0` の述語）、`Debug.trace` を呼ぶ、確保する（文字列を作る `map`）、段と段の間の要素型が drop を持つ。いずれも結果とトラップが融合前と同じで、確保の回数で融合していないことを確かめる。
- **一部の融合（D4）**: 先頭側の段だけが条件を満たさない連鎖で、条件を満たす後ろ側だけが融合し、前側の中間配列だけが確保されること。
- **トラップの順序**（`Domain.run`。PR43 の別の源と同じく macOS・Linux）: 先頭の段が 1 番目でトラップし、後ろの段が 0 番目でトラップしうる連鎖（融合しない）と、後ろの段がトラップしない連鎖（融合する）の両方で、報告されるトラップが融合前と同じであること。
- **`--trap-mode return`**（native。E14 の `tests/trap_return.mjs`。`fill_div` と同じ形）:
  - `tests/fixtures/trap_return/Main.tz` に、先頭の段が途中の要素でトラップしうる（例: 0 での除算）融合した連鎖の結果を返す export を足す。
  - `tests/trap_return_host.c` から `tsuzuri_try_<name>` で呼ぶ。トラップする引数では status 1 と期待した位置（`tests/trap_return.mjs` の表に足す）が返り、境界の中の block がすべて解放される（`LIVE_IS(0)`）こと、トラップしない引数では結果が正しいことを確かめる。
- **WASM の上限つきヒープ**: `map*` だけの連鎖で、2 番目の中間配列が上限を超える大きさのとき、融合の前と同じく確保の失敗でトラップすること。`filter` を含む連鎖が WASM の上限つきヒープで融合しないこと（`allocator: llvm::Allocator::Counting` の `wasm: true` の IR）。
- **`-g`・`--overflow-report`**: 融合しないこと。
- **fast バックエンド**: `run_tests` に `TestOptions { target: Target::Native, optimization: 0, backend: tsuzuri::driver::Backend::Fast, ..Default::default() }` を渡す（`#[cfg(all(feature = "fast-backend", unix))]`。`tests/bytes.rs:1613-1622` と同じ形）。`overflow` は既定で `None` なので融合する。CLI の `tsuzuri test` は `--overflow-report` を既定で付け（`src/main.rs:2509`）、利用者のパッケージの関数で融合しない（`src/llvm/emitter_expr.rs:31-34`・`:5344`・`:5681`）。
- **非退行**: PR43 のテストがそのまま通ること。`map*` 1 段 → `fold*` の IR が変わらないこと。

## ドキュメント

- `docs/architecture/04-ownership-and-lowering.md:437`（PR43 の融合の段落。`docs/architecture.md` の生成元）に、`filter`・`where` を含む連鎖の融合、融合する範囲の規則（D4）、WASM の上限つきヒープの規則（D2）を書く。子のコミットでは章の原稿だけを直し、`node scripts/gen-docs.mjs` による再生成は統合したトレインのブランチで 1 回行う（AGENTS.md の G70）。`docs/architecture.md` を直接編集しない。
- 融合の拡張について、言語の文書（`docs/language/*.md`）と Tsuzuri-Reference は、変更が要らない見込みである。PR43 の融合も言語の文書に書いていない（確保の回数は言語が約束しない）。
- 項目 A は利用者に見える（`@no_alloc` の関数で受理するプログラムが増える）ので、文書を直す（D7）。
  - 章の原稿 `docs/language/03-types-and-memory.md:176`（callback の adapter の文）に、名前つきの関数（トップレベルの `def`、std と組み込みの関数）を渡すときの adapter は関数を捕捉せず直接呼ぶので、確保しないことを足す。
  - `docs/language/05-control-and-expressions.md:829`（`alloc` の規則の「捕捉のあるクロージャの生成」）に、読み取りの callback の adapter は、名前つきの関数では捕捉を作らないことを添える。
  - Tsuzuri-Reference は、`docs/stdlib/collections/array.md` と `list.md` の「コールバックの借用モード」の節、`docs/expressions/contracts-and-attributes.md` の高階関数の効果の段落（`:208`）を同じトレインの Reference の PR で同期する。GA22（Wave 0）が改名を直した後のページに重ねる。
  - `docs/language.md` の再生成は、統合したトレインのブランチで 1 回行う（G70）。
- `filter_pipeline` の公開値（`benchmarks/results.md`・`docs/benchmarks.md` の apps の表）は、PW03 の締めくくりのコミットで記録する（D3）。
  - apps の幾何平均の対象が 10 種目から 11 種目に変わる。連続性のため、従来の 10 種目の幾何平均も併記する。
  - 表の注記に、参照実装は段ごとに中間配列を作り、Tsuzuri は融合で作らないことを書く（`closure_pipeline` と同じ）。あわせて、Rust の反復子の連鎖など、中間配列を作らない慣用的な書き方が各言語にあることを書く（`_perfs/README.md:31` の「そろえられない差は結果の表に明記する」）。

## 受け入れ条件

- [x] 項目 A: 名前つきの関数（利用者の `def`、`Int.max` などの組み込み）を読み取りの callback へ渡す `Array.fold`・`List.fold`・`Array.iteri` が、同じ意味のラムダの形と同じく確保 0 回で、同じ値を返すこと（native・Wasm32 × `-O0`・`-O3`、fast バックエンドの `-O0`。注: Wasm32 の `i64` 累積 `List.fold` は 32-bit `ptr` に収まらないためラムダ形と同じく要素あたり 1 回確保、`i32` 累積は 0 回）。名前つきの関数のパイプライン（`map → fold`）がラムダの連鎖と同じく融合すること。関数の参照でない callback の adapter と構築の 1 回だけの評価が変わらないこと。`@no_alloc` の関数の `Array.fold fold_own 0i64 xs` が `check` を通ること。A1 の before と after の確保の回数と時間が完了報告にあること。
- [x] 項目 A の文書（章の原稿 2 か所と Tsuzuri-Reference の 3 ページ。Reference は統合 PR 側で同期）が直り、Reference の `check-docs.mjs` が通ること。

- [x] `filter`・`where` を 1 段以上含むか、`map*` を 2 段以上つないで前向きの畳み込みで終わる連鎖（`filter` 1 段 → 畳み込みを含む）が、入れ子の呼び出しとパイプラインの両方の形で 1 つのループに下降すること。native の `run_tests` で中間の確保が 0 回で、`--allocator host` の WASM の IR に源以外の確保がないこと。既定の WASM（上限つきヒープ）では、`map*` だけの連鎖が融合し、`filter` を含む連鎖の確保の回数が融合前と同じであること。
- [x] 後ろの段がトラップ・確保・副作用・発散のいずれかを持ちうる連鎖では、条件を満たす後ろ側だけを融合するか融合せず、結果とトラップが融合前と同じであること。
- [x] `filter` の後の `mapi`・`mapir` の添字が、絞り込んだ後の添字であること。
- [x] WASM の上限つきヒープで、F11 の単一の確保のトラップが融合前と同じであること。
- [x] native と WASM の `-O0`・`-O3`、fast バックエンドの `-O0`（`run_tests`）でテストが通り、IR が決定的であること。`--trap-mode return` の E14 のケース（native）が通ること。
- [x] PR43 の 2 段の融合の IR が変わらないこと。
- [x] `filter_pipeline` の before／after の比較表（PX01 の形式）が完了報告にあり、after が before より 3 回の試行の幅を超えて速いこと。速くならない場合は既定にせず、結果を記録して判断を仰いだこと。
- [x] `tests/benchmark_apps.mjs` が 11 種目で通り、PR に `ci:targets`（またはトレインの `ci:full`）を付けたこと。
- [x] 決定事項 D5 の判断が記録されていること。

## 計測結果（2026-12-16、Apple M1 Max、`-O3 --cpu generic`）

### 項目 A（1,000 要素の `--allocator counting` と 200 × 1,000,000 要素の実行時間）

- `pipe_fold_own`: 1,003 allocs (32,040 B) → 0 allocs (0 B)
- `nest_fold_own`: 1,002 allocs (32,016 B) → 0 allocs (0 B)
- `pipe_double_own`: 2 allocs (8,016 B) → 0 allocs (0 B)
- `array_int_max`: 1,001 allocs (24,016 B) → 0 allocs (0 B)
- `list_fold_own`: 1,001 allocs (24,016 B) → 0 allocs (0 B)
- 200 × 1,000,000 `map -> fold` (`Array.fold fold_own`): user 0.51 s → 0.06 s（8.5× 高速化、ラムダ形 0.06 s と同等）

### Phase 1・2（`benchmarks/apps` `filter_pipeline`、1,000,000 要素、`PR52-before` → `PR52-after`）

- `alloc_calls`: 19 → 1（0.053×、改善）
- `alloc_bytes`: 20,194,272 B → 8,000,000 B（0.396×、改善）
- `peak_rss`: 19,939,328 B → 9,814,016 B（0.492×、改善）
- `cpu_time`: 1.007 ms → 0.600 ms（0.596×、1.68× 高速化、改善）
- `wall_time`: 1.017 ms → 0.680 ms（0.668×、1.50× 高速化、改善）
- `closure_pipeline` 非退行: `alloc_calls` 5 → 5、`alloc_bytes` 8,000,064 B → 8,000,064 B、`cpu_time` 1.642 → 1.673 ms（差なし）

## 落とし穴

- `filter` の後の添字つきの段で、元の配列の添字 i を渡してしまう。絞り込んだ後の配列の添字は、その段に届いた要素の数で数える。
- パイプラインの形では、後ろの段のクロージャの式と `init` の評価がループの前へ移る。PR43 は `map_first`・`map_pipe_order` でこれを扱っている。段が増えると形の組み合わせが増えるので、設計 4 の「移る可能性のある式はすべて `FUSION_FORBIDDEN_FOLD` で検査する」規則にそろえる。
- `reserve_known_call` で予約する順と、`materialize_borrowed_call` で実体化する順を、元の式の評価の順にそろえる。PR43 も予約を `map` → `fold` の順で行っている。
- `filter` は std の関数なので、名前だけで認識すると利用者の `filter` という名前の関数を拾う。`ModuleOrigin::Std` と `module == "Array"` を確かめる。
- 「同じ意味の書き方は同じ性能の経路を選ぶ」（AGENTS.md）。入れ子の呼び出しとパイプライン、`filter` と `where`、`map` と `map_owned` で、融合の有無が変わらないようにする。
- 項目 A の前は、既定の `Array.fold`（`foldr`、要素は `ref`）に、要素の引数が `own` の名前つきの `def` を渡すと、捕捉つきの適合用のラムダが作られ、PR43 も本チケットも融合しない。項目 A を Phase 1 より先に入れる。`filter_pipeline` はラムダで書き、名前つきの関数の形はテストで確かめる。項目 A の前のコンパイラで測る before では、名前つきの関数の形は融合しない経路を測ることになる。
- 項目 A で、関数の参照かどうかを型だけで決めない。関数型の局所の変数や部分適用も関数型を持つが、捕捉の値である。`TypedExprKind::Function`・`GenericFunction` の式だけを直接呼ぶ。`if` の結果など、評価に効果のありうる式を adapter の本体へ写すと、構築を 1 回だけ評価する規則を破る。
- 項目 A は `E1031` の結果を変える。`@no_alloc` の関数で確保する名前つきの関数を渡す形は、呼び先の効果で今と同じく `E1031` になる。adapter の捕捉だけが理由の `E1031` がなくなることを、`tests/effects_higher_order.rs` の正例と負例の両方で確かめる。
- 確保の回数の検査を WASM で書くとき、`Alloc` を使うテストは計数の allocator（上限つきヒープ）で走る。`filter` を含む連鎖は融合しないので、「WASM でも確保 0 回」と書くと落ちる。`--allocator host` の融合は IR で確かめる。
- IR の検査を `@tz.fn.Array.` の名前だけで書くと、今の融合しないパイプラインでも通ってしまう。`@tz.alloc(` の数と、`@tz.desc.Array.`・間接呼び出しがないことを確かめる。
- WASM の上限つきヒープで `filter` を含む連鎖を融合するには、`Vec` の伸長の要求の列（`src/llvm_bulk.rs` の `emit_vec_grow_one` の規則）をループの後に再現する必要があり、伸長の規則と結合する。既定案（D2）では融合しない。
- `cover_call` を段ごとに呼ばないと、カバレッジの報告から呼び出しが消える。
- 生成 IR が変わるので、IR を比べる既存のテスト（`tests/arrays.rs` の PR43 のテストなど）の期待を、意図した差だけに限って確かめる。

## 対象外

- `Array.collect`（F# の `flat_map`）。段の関数が要素ごとに配列を確保するので、後ろの段の条件（確保しない）を満たさない。
- 後ろ向きの畳み込み（`fold_back`・`foldr_back`）と、`Array.sum`・`count`・`exists` などの終端。必要になれば、終端ごとの意味（浮動小数の加算の順など）を確かめて別のチケットで足す。
- 結果が配列になるパイプライン（`map → filter` の結果を配列として使う形）の 1 ループ化。
- `List`・`Vec`・`Seq` のパイプライン。ゼロ確保の遅延パイプラインは `Iter`（C19）で書ける。
- 関数の参照でない callback（局所の closure、部分適用、式）の adapter の確保を除くこと。捕捉の値なので、項目 A の対象にしない。
- WASM の PGO の計測（`benchmarks/run-wasm-pgo.mjs`）への `filter_pipeline` の追加。大きさの表（`:39-41`）に載せない種目は走らない（`:64`・`:76`）。既定の WASM のヒープでは `filter` を含む連鎖を融合しない（D2）ので、測る効果がない。
- 暗黙の並列化（言語は自動並列化をしない: `docs/language.md:3226`）と、SIMD 化の保証。

## 決定事項

- **D1（既定案）**: 対象の段と終端。
  - 段は `map`・`mapi`・`mapr`・`mapir`（別名 `map_owned`・`mapi_owned`）と `filter`・`where`。終端は前向きの `fold`・`foldr`（別名 `fold_owned`）。
  - `Array.choose` は Phase 2 で、Phase 1 の効果を確かめた後に足すかを決める。`collect` は対象外。
  - 理由: PR43 の認識の仕組みをそのまま広げられ、計測した模擬（`map → filter → fold`）を覆う。
- **D2（既定案）**: WASM の上限つきヒープの扱い。
  - `filter` を含む連鎖は融合しない。`map*` だけの連鎖は、最初の中間配列の `heap_fits` をループの前、2 番目以降をループの後に段の順で出す。
  - 理由: `filter` の中間の大きさはデータで決まり、融合前の確保の要求の列を再現するには `Vec` の伸長の規則と結合する。native と `--allocator host` の WASM（上限つきヒープではない。`src/llvm.rs:3484`）では、PR43 と同じく中間の確保を省く。既定の WASM と `--allocator counting` の WASM（上限つきヒープ）では、`filter` を含む連鎖の効果はない。
- **D3（既定案）**: 計測のワークロード。
  - `benchmarks/apps` に `filter_pipeline` を足し、C・C++・Rust・Go・Zig・JavaScript の参照実装をそろえる。参照実装は `closure_pipeline` と同じく、ソースの段ごとに中間配列を作る。
  - 公開値では、従来の 10 種目の幾何平均も併記して連続性を保つ。`filter_pipeline` の注記に、Tsuzuri だけが融合で中間配列を省くことと、Rust の反復子の連鎖など中間配列を作らない慣用的な書き方が参照実装の言語にあることを書く。
  - 理由: 既存のベンチマークにこの形がなく、apps の計測基盤（`--metrics`、確保の数え、RSS）をそのまま使える。参照実装が段ごとに確保するのは、ソースの形をそろえるためで、確保の方針の差はそろえられないので表に明記する（`_perfs/README.md:31`）。apps の幾何平均の対象が 11 種目に変わることは、PW03 の締めくくりで公開値とともに記録する。
- **D4（既定案）**: 連鎖の全体が条件を満たさないときは、条件を満たす最長の後ろ側（畳み込みに近い側）だけを融合し、前側は今の下降で中間配列を作る。
  - 理由: 前側を融合前と同じ順に完了させてから後ろ側を実行するので、観測できる順序は融合前と同じである。
- **D5（既定案。承認不要の判断の記録）**: 既定の生成 IR が変わるが、承認は不要とする。
  - 変わるもの: 条件を満たす連鎖を含む関数の IR と機械語、`Alloc` の計数で見える確保の回数（PR43 と同じ）。
  - 理由: PR43（融合）と、PR13・PR17 の前例に倣う。観測できる結果・トラップ・副作用の順序を変えない内部の下降である。
- **D6（既定案）**: Phase の分け方。
  - Phase 1 は入れ子の呼び出しとパイプラインの形。Phase 2（単一使用の `let` の連鎖と `choose`）は、Phase 1 が停止条件 S3 に当たらなかった場合だけ行う。
- **D7（既定案。承認不要の判断の記録。2026-12-15、委任で決定）**: 名前つきの関数の callback の adapter（項目 A）を範囲に加える。
  - 内容: 関数の参照（`TypedExprKind::Function`・`GenericFunction`）を読み取りの callback へ適合させるときは、捕捉しない adapter から直接呼ぶ。それ以外の callback の adapter は変えない。
  - 変わるもの: 名前つきの関数を渡す呼び出しの生成 IR と、`Alloc` の計数で見える確保の回数（要素ごとの確保がなくなる）。`@no_alloc` の関数で、確保しない名前つきの関数を読み取りの callback へ渡すプログラムは `E1031` にならなくなる。
  - 承認が要らない理由: 値・トラップ・副作用の順序は変わらない。`E1031` の変化は、利用者が書いていない adapter の捕捉が原因の誤りの修正である。言語仕様の `alloc` の規則（`docs/language/05-control-and-expressions.md:829`）は利用者が書いた捕捉のあるクロージャと部分適用を数え、adapter については構築を 1 回だけ評価することしか定めていない（`docs/language/03-types-and-memory.md:176`）。`E1031` の help も名前つきの関数を勧めている。PR13・PR17・PR43 の前例と同じく、観測できる意味を変えない内部の下降として扱い、文書に adapter が確保しないことを書く。
  - 本チケットに入れる理由: 名前つきの関数の連鎖を融合の対象にする前提で、同じ `Array` のパイプラインの性能の経路の分かれ（AGENTS.md の「同じ意味の書き方が別の性能の経路を選ばない」）を直す。融合と独立しているので、PW03 の取捨選択で PR52 の Phase 1・2 を見送る場合も、項目 A だけを入れるかを別に決める（停止条件 S3 は融合の効果の判定で、項目 A には効かない。項目 A の停止条件は S5）。
