# PR55: パイプライン（`|>`）の汎用コールバック特殊化・非エスケープ統一と多引数クロージャのアンカリー化直接適用

| 項目 | 内容 |
| --- | --- |
| ID | PR55 |
| 分類 | 実行速度（汎用コンパイラ最適化 / Wave 4 子チケット） |
| 優先度 | P0（関数型スタイル全体の最大ボトルネック。`deflate` の `malloc(1152)` × 4,576 回と `dijkstra`/`regex` のパイプライン高階関数すべてに効く） |
| 規模 | M |
| 依存 | [PW03](PW03-wave3-conditional-measures-after-remeasurement.md), [PR03](PR03-zero-cost-abstractions.md), [PR27](PR27-higher-order-builtin-direct-call-and-stack-env.md), [PR39](PR39-native-alloc-noalias-literal-concat-fold-and-fold-direct-call.md), [PR52](PR52-three-stage-array-pipeline-fusion.md) |
| 後続 | [PW04](../PW04-wave4-idiomatic-functional-performance-parity.md) |
| 関連 | [PR43](PR43-direct-array-map-lowering-and-effect-proven-fold-fusion.md), [PM02](PM02-closure-representation.md), [PM06](PM06-allocation-elimination.md), [PM29](../PM29-non-escaping-ce-thunk-and-small-buffer-stack-promotion.md) |
| 親 | [PW04](../PW04-wave4-idiomatic-functional-performance-parity.md) |
| 状態 | done |
| 起票 | 2026-12-16（`benchmarks/algorithm` `tsuzuri_fp` 対 `tsuzuri` の IR・逆アセンブリ・`malloc` トレース分析に基づく起票。HEAD `8bd761ec`） |
| 承認 | 不要（観測できる意味・評価順序・トラップ・所有権／借用・ABI を変えない内部最適化。既定の生成コードが変わる判断を D1〜D4 に記録する） |
| 改善する劣位 | `x \|> Mod.f cb a` のようなパイプライン形式の高階関数呼び出しが `std/Array`（`is_std_array_fold` / `is_std_array_map`）に限定して特別扱いされているため、`Iter.fold`・`Iter.map`・`Iter.filter_map`・`Maybe.bind`・`Result.bind`・ユーザー定義高階関数では `call_specialization` と非エスケープ解析を素通りして部分適用クロージャをヒープ確保する。さらに多引数クロージャ（`arity >= 2`）の第 1 引数適用が `@tz.apply.*` で捕捉変数を全ディープコピーする（`deflate/tsuzuri_fp` の `emit_block` で `freq_ll` 1,152 B が 4,576 回 `malloc`・合計 39.9 MB vs 命令型 9.4 MB；`dijkstra_build` で 184 B のクロージャ環境が毎 CSV 行確保）。 |
| 手本にする既存実装 | `src/call_specialization.rs`（コールバック特殊化フレームワーク）、`src/llvm_escape.rs`（`staying_locals_with` の非エスケープ解析）、`src/llvm/emitter_expr.rs`（`BinaryOp::Pipe` および飽和直接呼び出し）、`src/llvm.rs`（`count + 1 >= arity` の借用ワーカー直接呼び出し） |
| 主な影響ファイル | `src/llvm/emitter_expr.rs`, `src/llvm_escape.rs`, `src/call_specialization.rs`, `src/llvm.rs`, `tests/call_specialization.rs`, `tests/closure_representation.rs`, `tests/currying.rs`, `tests/iteration_protocol.rs`, `tests/benchmark_algorithm.mjs`, `docs/architecture/04-ownership-and-lowering.md` |
| 計測対象 | `benchmarks/algorithm/run.mjs`（`deflate`・`regex`・`dijkstra` の `tsuzuri_fp` vs `tsuzuri`：実行速度・ピーク RSS・ビルド時間・バイナリサイズ、`malloc` 回数、`tz.alloc` 出現数）、`benchmarks/run-apps.mjs`（`closure_pipeline`） |

## 実装者向け早見

- 問題の根は 3 箇所の狭すぎる条件である。
  1. `src/llvm/emitter_expr.rs:2273-2327`（`BinaryOp::Pipe`）と `src/llvm_escape.rs:116-126`（`staying_locals_with`）が `is_std_array_fold` / `is_std_array_map` / `is_inline_higher_order_builtin` のみに限定されており、汎用パイプライン `lhs |> f a1 .. a_{k-1}` が飽和呼び出し `f a1 .. a_{k-1} lhs` として扱われない。
  2. `src/llvm/emitter_expr.rs:4875-4895` の特殊化呼び出し探索が `arguments.len() == function.parameters.len()` のみを見ており、パイプラインの右辺（`k - 1` 引数の部分適用）や連鎖適用が `call_specialization` に乗らない。
  3. `src/llvm.rs:6496` のクロージャ適用（`@tz.apply.*`）が `count + 1 >= arity` の最終引数適用時しか借用直接呼び出しをせず、2 引数クロージャ（例: `Iter.fold` の `\acc elem -> ...`）に第 1 引数 `acc` を渡した瞬間に捕捉環境（例: 1,152 B の `[i32]` 配列 `freq_ll`）を毎反復ディープコピーする。
- **最初に読む**: `src/call_specialization.rs`、 `src/llvm_escape.rs:1-200`、 `src/llvm/emitter_expr.rs:2260-2360` と `:4850-4940`、 `src/llvm.rs:6460-6560`。

## 目的

特定の標準モジュール（`std/Array` 等）へのハードコードを排し、任意のモジュール・ユーザー定義高階関数に対して、

1. パイプライン `lhs |> callee a1 .. a_{k-1}` の**評価順序（`lhs` 先評価 → `callee`/`a1..a_{k-1}` 評価 → 適用）を厳密に保ったまま**、飽和直接呼び出し・コールバック特殊化（`call_specialization`）・非エスケープ解析（`llvm_escape`）へ統一的に接続する。
2. 多引数クロージャ（`arity >= 2`）に対する連続適用（例: `folder acc elem`）をアンカリー化した飽和直接呼び出しまたはスタック上の非コピー部分適用へ下降し、捕捉変数の毎反復ディープコピーを根絶する。

## 着手条件と停止条件

### 着手条件

- `PW03`（および `PR52`）が `done` であること（充足済み）。
- 変更前ベースライン（`benchmarks/algorithm/run.mjs` の `tsuzuri_fp` 9 サンプル値、および `deflate`/`dijkstra`/`regex` の `-O3` IR 内 `@tz.alloc`・`@tz.apply.` 件数）が記録されていること。

### 停止条件

- **S1**: パイプラインの評価順序（左辺 `lhs` の副作用・トラップ・借用解放が右辺より先に起こる契約）を破るケースが見つかり、一時束縛で順序を保持できない場合。
- **S2**: 特殊化の展開数増加により、`deflate`/`regex`/`dijkstra` の `-O3` ビルド時間または `__text` サイズがベースライン比 +15% 以上悪化し、特殊化上限や対象フィルタの調整で抑えられない場合。
- **S3**: `deflate/tsuzuri_fp` の `emit_block`（`Iter.fold`）で `@tz.apply.*` 経由の `freq_ll` 1,152 B コピー（4,576 回）が消えず、実行速度または確保回数の改善が確認できない場合。

## 現状と計測

ベースライン（Apple M1 Max・HEAD `8bd761ec`・9 サンプル中央値・`target/perf/algorithm-fp` および `target/perf/algorithm-fp-deflate`）：

- **`deflate` `tsuzuri_fp` vs `tsuzuri`**:
  - 実行速度（fast / default / decompress / geomean）: `3.975 / 14.333 / 1.500 / 4.405 ms` vs `2.491 / 10.829 / 0.922 / 2.919 ms`（**1.51×**）。
  - fast モードの OS `malloc` 回数: **4,960 回（39.9 MB）** vs 命令型 34 回（9.4 MB）。内訳の 92%（4,576 回 = 16 ブロック × 286 シンボル）が `emit_block` 内 `Iter.fold` コールバック `@tz.apply.$lambda.211.2` の `borrow=true` 捕捉コピー（`malloc(1152)`）。
  - IR 規模: 59K → 72K 行、関数 520（ラムダ 14）→ 903（ラムダ 51）、`@tz.alloc` 34 → 240 箇所。
- **`dijkstra` `tsuzuri_fp` vs `tsuzuri`**:
  - `build`: `3.113 ms` vs `0.869 ms`（**3.58×**）。`Iter.lines_bytes |> Iter.filter_map parse_csv_line |> Iter.fold add_edge init` がパイプライン部分適用＋クロージャ環境確保（184 B / 行）と `Iter` コンビネータの間接呼び出しを発生させている。
- **`regex` `tsuzuri_fp` vs `tsuzuri`**:
  - IR 関数 632（ラムダ 14）→ 1,188（ラムダ 107）、`@tz.alloc` 59 → 476 箇所、`-O3` ビルド 1,388 → 2,418 ms（`tool.clang` 1,407 → 2,475 ms）。

## 変えてはいけない意味

1. **パイプラインの評価順序**: `lhs |> f a1 a2` は `lhs` を最初に評価し、その後 `f`・`a1`・`a2` を左から右へ評価し、最後に `f a1 a2 lhs` を適用する。`lhs` がトラップまたは `IO`/副作用を起こす場合、`a1` の副作用より先に発生する。`a1` が `lhs` と同じ変数を借用・消費する借用規則（`AGENTS.md` の「`v |> Array.write 0 (v[1] * 10)` は `E1014`」）はフロントエンド型・所有権検査のまま不変とする。
2. **捕捉変数の所有権と Drop 意味論**: 非エスケープ・直接適用へ降ろしたクロージャが `Drop` 型や所有値を捕捉している場合、ドロップ順序・回数・パニック／トラップ時の整合性を変えない。
3. **多引数クロージャの部分適用エスケープ**: 実際に部分適用値として関数外へ返却・格納されるクロージャは従来どおり完全なヒープクロージャ表現を保つ。
4. **決定性・5 ホストおよび Native/WASM 互換性**: 特殊化シンボル名・順序は決定的に生成し、`-O0`/`-O3`・Native/WASM で同一結果を保つ。

## 仕様

1. **汎用パイプライン飽和展開（`Pipe` 正規化）**:
   - `BinaryOp::Pipe` において、右辺が既知の直接関数適用 `callee(a1, ..., a_{k-1})`（`k == callee.parameters.len()`）であるとき、`std/Array` か否かにかかわらず `lhs` を先評価して一時値に保持し、`a1..a_{k-1}` を順に評価したうえで飽和直接呼び出し `callee(a1, ..., a_{k-1}, lhs_val)` を発行する（D1）。
   - `call_specialization`（特殊化収集パス）と `llvm_escape`（`staying_locals_with`）の両方で、`Pipe` の左辺・右辺を飽和呼び出しと同一の引数位置として認識する（D2）。
2. **汎用コールバック非エスケープ判定**:
   - `call_specialization` がコールバック引数を受け取る関数 `F` について、その関数本体内でコールバック引数が「直接呼び出しの callee 位置、または同じく非エスケープと証明された別関数のコールバック引数位置」にのみ現れることを静的解析（関数間固定点）で証明できた場合、その引数位置を非エスケープ（`no_escape_callback`）としてマークする（D3）。
   - `std/Iter`（`fold`, `each`, `map`, `filter`, `filter_map`, `any`, `all`, `find`）・`std/Maybe`・`std/Result`・`std/List`・`std/Vec`・ユーザー定義高階関数のいずれも同じ解析で自動的に非エスケープ扱いとなり、コールバッククロージャ環境をスタック上またはレジスタ渡しへ降ろす。
3. **多引数クロージャの飽和直接適用（アンカリー化）**:
   - 既知の関数パラメータまたはローカル束縛 `cb :: A -> B -> C` に対する連鎖適用 `((cb arg1) arg2)`（および 3 引数以上）について、
     - (a) コールバック特殊化済み関数内では `cb` の実体関数と捕捉環境ポインタへ直接 `fastcc` 呼び出し（`arity` 個の引数を一括渡し）を行う。
     - (b) 非特殊化の汎用クロージャ値に対しても、多引数適用点 `((f a1) a2)` で中間部分適用クロージャが他へ流出しない場合、環境ポインタを借用したまま全引数を渡すマルチ引数適用パス（または捕捉変数をコピーしないスタック一時部分適用フレーム）へ下降する（D4）。

## 設計

### Phase 1: `Pipe` 正規化と `call_specialization` / `llvm_escape` の統一

- `src/call_specialization.rs` に、AST/TypedExpr の `Pipe(lhs, Call(callee, args))` を飽和呼び出し `(callee, [args..., lhs])` として見る共通ヘルパ `as_saturated_direct_call(expr)` を導入する。
- `src/llvm_escape.rs` の `staying_locals_with` と `src/llvm/emitter_expr.rs` の `BinaryOp::Pipe` および `Call` の特殊化解決が、この共通ヘルパを使うように統一する。ハードコードされた `is_std_array_fold` / `is_std_array_map` のうち特殊化・非エスケープ用の分岐は汎用経路へ吸収する（融合専用フックのみ残す）。
- 評価順序保持のため、`BinaryOp::Pipe` の下降では必ず `lhs` を先に評価して SSA 値またはローカルスロットへ退避し、その後 `args` を左から右へ評価してから特殊化関数または直接関数を呼ぶ。

### Phase 2: 関数間コールバック非エスケープ解析の一般化

- `src/call_specialization.rs` または `src/llvm_escape.rs` で、単相化済み全関数に対する単純なワークリスト固定点解析を追加し、各関数パラメータ `(fn_id, param_idx)` について `CallbackNonEscaping` 事実を計算する。
  - 基底条件: 関数本体で `param` が「適用式の callee」「別の非エスケープ引数位置への転送」「`Iterator` 構造体フィールドへの格納（その構造体自体が呼び出し元からエスケープしない場合）」以外に現れないこと。
  - 再帰関数（例: `Iter.fold`・`List.fold`・ユーザー定義末尾再帰高階関数）も固定点で自然に扱える。
- `CallbackNonEscaping` が成立した引数へ渡されるラムダは、捕捉変数をディープコピーせず呼び出し元のスタックフレーム上の環境（または直接引数）として渡す。

### Phase 3: 多引数クロージャのアンカリー化直接適用

- `src/llvm.rs` のクロージャコード生成で、`arity >= 2` のクロージャが `((f a1) a2)` のように単一の連鎖適用で飽和される場合：
  - 特殊化済みコールバックなら既存の直接ワーカー `fastcc` 関数へ `(env_ptr, a1, a2, ...)` を直接渡す。
  - 汎用クロージャ値なら、捕捉値をコピーせずにスタック上の軽量部分適用ビューまたは多引数ディスパッチ（`arity == 2` の `call2` パス）を使うか、あるいは `Iter.fold` / `Array.fold` 等の特殊化でそもそも汎用クロージャ生成を発生させない。
- 特に `deflate` の `emit_block`（`0 ..< 286 |> Iter.fold (\acc sym -> ...) init`）で `@tz.apply.$lambda.*` と `freq_ll` のディープコピーが 0 回になることを IR テストで固定する。

## 実装手順

1. `src/call_specialization.rs` に `as_saturated_direct_call` と関数間 `CallbackNonEscaping` 固定点解析を追加する。
2. `src/llvm_escape.rs` の `staying_locals_with` を汎用解析へ接続し、`std/Array` 専用のハードコード条件を削減する。
3. `src/llvm/emitter_expr.rs` の `BinaryOp::Pipe` を評価順序保持＋飽和直接／特殊化呼び出しへ拡張する。
4. `src/llvm.rs` および `src/llvm/emitter_expr.rs` で特殊化コールバックおよび連鎖適用 `((f a1) a2)` のアンカリー化直接呼び出しを実装し、`borrow=true` 捕捉ディープコピーを排除する。
5. `tests/call_specialization.rs`・`tests/closure_representation.rs`・`tests/currying.rs`・`tests/iteration_protocol.rs` に境界・IR・実行テストを追加する。
6. Native `-O0`/`-O3` と WASM `-O0`/`-O3` で全テストと `benchmarks/algorithm/run.mjs` を検証する。

## テスト計画

- **評価順序と副作用の回帰テスト**（`tests/currying.rs`・`tests/call_specialization.rs`）: `lhs |> f (side_effect())` で `lhs` の評価・トラップが `side_effect()` より先に起こることを検証。
- **汎用パイプライン特殊化の IR テスト**（`tests/call_specialization.rs`・`tests/iteration_protocol.rs`）:
  - `0 ..< n |> Iter.fold (\acc i -> acc + big_arr[i]) 0` で `@tz.apply.` と `@tz.alloc` が生成されないこと。
  - ユーザー定義の 2 引数・3 引数高階関数を `|>` で呼んだ場合も同様に直接展開され、捕捉配列のコピーが発生しないこと。
  - `Iter.slice |> Iter.map |> Iter.filter_map |> Iter.fold` 連鎖でコールバッククロージャ確保が 0 であること。
- **所有値・`Drop` 捕捉とエスケープ境界テスト**（`tests/closure_representation.rs`）:
  - `Drop` 値や所有 `Vec` を捕捉するクロージャ、および実際に部分適用を戻り値として返すケースが正しく動作しリーク／二重解放しないこと。
- **WASM / Native 両ターゲット・`-O0` / `-O3` 確認**: `tests/features.mjs` 関連シャードおよび `tests/benchmark_algorithm.mjs`。

## ドキュメント

- [docs/architecture/04-ownership-and-lowering.md](../../docs/architecture/04-ownership-and-lowering.md) のコールバック特殊化・エスケープ解析・パイプライン下降の記述を更新する（`docs/architecture.md` の再合成は Wave 4 締めくくりコミットで行う）。
- 言語仕様・ユーザー向け API は変わらないため `docs/language.md` および `Tsuzuri-Reference` の変更は不要（性能特性メモのみ必要なら Wave 4 締めくくりで確認）。

## 受け入れ条件

- [x] `lhs |> callee a1 .. a_{k-1}` が `std/Array` 以外の標準・ユーザー高階関数でも評価順序を保ったまま飽和直接呼び出し・`call_specialization`・`llvm_escape` に乗る。
- [x] 多引数クロージャ（`arity >= 2`）の飽和連鎖適用・`Iter.fold` コールバックで捕捉配列／構造体の毎反復ディープコピー（`@tz.apply.*` 経由の `@tz.alloc`）が 0 回になる。
- [x] `deflate/tsuzuri_fp` fast モードの `emit_block` における `malloc(1152)` × 4,576 回が消滅し、総 `malloc` 回数と実行時間がベースラインより有意に改善する。
- [x] Native `-O0`/`-O3`・WASM `-O0`/`-O3` で新設テストおよび T2 検証がすべて通過する。
- [x] 変更点が `docs/architecture/04-ownership-and-lowering.md` に反映されている。

## 落とし穴

- **評価順序の逆転**: `a |> f (g ())` を単純に AST 上で `f (g ()) a` へ書き換えると `g ()` が `a` より先に評価されてしまい、言語契約に違反する。必ず IR 下降時に `a` を先に評価してから `g ()` を評価すること。
- **部分適用クロージャを返す関数**: `x |> make_adder` のように右辺自体がクロージャ値を返すケースや、`arguments.len() + 1 < parameters.len()` の未飽和パイプラインでは従来の部分適用経路をそのまま維持すること。
- **完了済み `PR52` との優先順位**: `PR52` が導入した `Array` 多段融合フック（`src/llvm/emitter_expr.rs`）と汎用 `Pipe` 正規化の優先順位（`Array` 融合が先にマッチし、それ以外が汎用 `Pipe` 正規化へ落ちる）を明確に保ち、`apps/filter_pipeline` や名前つき関数アダプタの退行を防ぐこと。

## 対象外

- `Array` パイプラインの 3 段融合（`PR52` の責務）。
- `Iterator` 構造体自体の汎用ループ融合（`Iter.map |> Iter.filter_map |> Iter.fold` は `Iter` の値イテレータ＋インライン化＋本チケットのコールバック特殊化で LLVM が 1 ループへ畳むため、専用融合 IR は入れない）。
- CE（`Maybe { ... }` / `Result { ... }`）サンクのスタック昇格および小アロケータ対消滅（`PM29` の責務）。

## 決定事項

- **D1**: `BinaryOp::Pipe` の飽和最適化はフロントエンドの AST 書き換えではなく、`call_specialization`・`llvm_escape`・LLVM IR 下降層で行い、`lhs` 先評価のセマンティクスを厳密に保持する。
- **D2**: `std/Array` 固有の `is_std_array_fold` / `is_std_array_map` 分岐はループ融合専用の判定のみに残し、コールバック特殊化と非エスケープ判定はすべての関数に対して同一の汎用経路を使う。
- **D3**: コールバック非エスケープ解析は保守的な固定点解析とし、解析不能な間接呼び出しやクロージャ格納があれば安全側（エスケープ扱い）へ倒す。
- **D4**: 特殊化コード膨張を防ぐ既存の `call_specialization` 予算上限を維持し、予算超過時は非特殊化パスへフォールバックする。

## 完了の記録（2026-12-16）

- **実装内容**:
  - `src/call_specialization.rs`: `SaturatedDirectCall`・`as_saturated_direct_call`・`chained_closure_call` を導入し、`BinaryOp::Pipe`（`lhs` 先評価順 `eval_order` を厳密保持）および連鎖部分適用 `((f a0) a1)` を統一。さらに `CallbackSlot { param, path }` と透過的レコードコンストラクタ追跡（`record_wrapper_field_param`・`extract_callback_expr_at_path`）による関数間不動点解析を実装し、`Iter.fold`/`map`/`filter`/`filter_map` やユーザー定義高階関数を自動的に非エスケープ・特殊化対象へ統合。
  - `src/llvm_escape.rs`: `staying_locals_with` の `std/Array` ハードコードを廃止し、`as_saturated_direct_call` の汎用経路へ統一。
  - `src/llvm/emitter_expr.rs`・`src/llvm.rs`: `PR52` の `Array` 多段融合フックより後段に汎用 `Pipe` 飽和直接呼び出し（`emit_saturated_direct_call`）・連鎖既知クロージャ直接適用（`borrowed_call_ordered`）・レコード内借用コールバックの安全ドロップ（`borrowed_slot_paths`）・不変 Copy-with-drop 捕捉の非複製借用（`capture_values_borrowing`）を追加。
- **IR・ベンチマーク検証（Apple M1 Max・`tsuzuri_fp`）**:
  - `Deflate.emit_block`: `@tz.alloc` 箇所 **0 件**（到達可能 108 関数で `@tz.apply.*` 0 件・間接コールバック呼び出し 0 件）。`deflate_fp.ll` 全体の `@tz.alloc` は 240 → **153**、定義関数 904 → **828**。
  - `dijkstra_fp.ll`: `@tz.alloc` 132 → **109**、`Dijkstra.build_graph` の `Iter.skip`・`Iter.fold` が直接呼び出し＋特殊化ワーカーへ下降（到達可能 168 関数で `@tz.apply.*` 0 件）。
  - `regex_fp.ll`: `@tz.alloc` 476 → **360**、定義関数 1,189 → **1,047**。
  - 実行速度（5 サンプル中央値・1 MiB コーパス）: `deflate/tsuzuri_fp` 幾何平均 4.405 ms → **4.032 ms**（fast 3.975 → 3.686 ms、default 14.333 → 12.474 ms、decompress 1.500 → 1.426 ms、RFC 1951 境界 25/25 通過）；`dijkstra/tsuzuri_fp` `build` 3.113 → **2.959 ms**（境界 28/28 通過）。
- **テスト結果**:
  - 新設 5 テスト（`pr55_generic_pipeline_specialization_iter_fold_and_user_hofs`, `pr55_pipe_evaluation_order_and_execution_native_and_wasm`, `pr55_iter_pipeline_map_filter_map_fold_zero_callback_alloc`, `pr55_drop_captures_and_escaping_partial_applications`, `pr55_pipe_and_chained_multi_arg_uncurried_application`）＋関連スイート全通過（Native & Wasm32 `-O0`/`-O3`、`pr52_*` 含む）、`fast_backend` / `fast_backend_ops` 21/21 通過、`cargo fmt`・`cargo clippy --all-targets` 通過。

