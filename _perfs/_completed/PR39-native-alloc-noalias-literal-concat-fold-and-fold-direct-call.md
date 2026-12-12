# PR39: @tz.alloc の noalias 属性統一・文字列リテラル連結の定数畳み込み・Array.fold 系の既知クロージャ直接展開

| 項目 | 内容 |
| --- | --- |
| ID | PR39 |
| 分類 | 実行速度・省メモリ（アロケータ別名解析属性の統一・短命文字列連結除去・高階配列畳み込みの間接呼び出し削減） |
| 優先度 | P2 |
| 規模 | M |
| 依存 | [PR01](PR01-ownership-facts.md), [PR27](PR27-higher-order-builtin-direct-call-and-stack-env.md), [PR34](PR34-sort-with-comparator-call-allocations.md), [PM06](PM06-allocation-elimination.md) |
| 後続 | – |
| 関連 | [PM03](PM03-compact-strings.md), [PM11](PM11-small-allocator-inline-fast-path.md) |
| 状態 | done（2026-12-13。全ヒープ断片の `@tz.alloc` 戻り値へ `noalias` を付与（`@tz.realloc` は除外）、`src/constants.rs` で文字列リテラル連結の定数畳み込みと `src/llvm_frame.rs` で WASM ヒープ上限ガードを維持した連鎖 `(s1 + s2).length` 確保除去を実装、`src/llvm/emitter_expr.rs` で `Array.fold` / `fold_owned` / `foldr` / `fold_back` / `foldr_back` の既知 2 引数クロージャ直接・パイプライン呼び出しをインライン直接ループ展開。`computations/std_option_owned` は起票時 `0.019009 ms`（PM16 後変更前 `0.001588 ms`）→ `0.001576 ms`（Rust `0.001864 ms` を上回る、確保回数 `0`）、交互実行の `apps/closure_pipeline` は `2.9094 ms` → `2.8909 ms`（起票時 `2.9529 ms`）、`apps/record_sort` は `3.1908 ms` → `3.1653 ms`） |
| 起票 | 2026-12-11（`v2026.12.10` `computations/std_option_owned`・`apps/closure_pipeline` の生成 IR 監査に基づく起票、HEAD `a285eb64`） |
| 承認 | 不要（外部仕様・トラップ条件・評価順序を一切変えないコンパイラ内部最適化） |
| 改善する劣位 | ① `computations/std_option_owned` が 0.0190 ms と Rust（0.0019 ms）比で 10 倍遅い。`"hello" + " world"` のような文字列リテラル同士の `+` が実行時ヒープ連結のまま残っており、さらに `(text + "!").length` のように長さのみを取得して即破棄する連結もヒープ確保を行っている。② `src/runtime/heap-small-native.ll` には `noalias` がある一方、既定の `src/runtime/heap-native.ll`・`heap-wasm.ll`・`heap-wasm64.ll` の `@tz.alloc` 戻り値に `noalias` が付与されていない。③ `std/Array.tz` の `Array.fold` / `Array.fold_owned` 等が 2 引数関数をカリー化 `%tz.closure` として 2 段間接呼び出ししており、`apps/closure_pipeline`（2.95 ms vs C 2.42 ms / Rust 2.43 ms）等で余分なクロージャ呼び出し層が生じている |
| 手本にする既存実装 | `small` ヒープの関数属性: `src/runtime/heap-small-native.ll:7`。同期高階関数の非エスケープラムダ直接展開: `src/llvm/emitter_expr.rs`（`PR27`・`PR34`）。文字列長さ畳み込み: `src/llvm.rs` の `StringLength` |
| 主な影響ファイル | `src/runtime/heap-native.ll`, `src/runtime/heap-wasm.ll`, `src/runtime/heap-wasm64.ll`, `src/llvm/emitter_expr.rs`, `src/llvm_strings.rs`, `std/Array.tz`, `tests/strings.rs`, `tests/arrays.rs`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/run-managed.mjs` の `computations/std_option_owned`、および `benchmarks/run-apps.mjs` の `closure_pipeline`・`record_sort`（末尾 `Array.fold_owned`）のウォールタイムと確保回数 |

## 実装者向け早見

- 範囲: ① 全ヒープ断片の `@tz.alloc` 戻り値への `noalias` 属性付与、② コンパイル時リテラル連結 `"a" + "b"` の静的リテラル化および一時所有連結 `(s1 + s2).length` の確保なし長さ計算への簡約、③ `Array.fold` / `Array.fold_owned` 等の 2 引数高階配列操作に対する既知関数直接呼び出し化。
- 最初に読む: ① `src/runtime/heap-native.ll:1-20` と `src/runtime/heap-small-native.ll:1-15` ② `src/llvm.rs` の文字列 `+` 連結・`.length` 下降箇所 ③ `src/llvm/emitter_expr.rs:4275-4310` と `apps.ll` の `@tz.fn.Array.fold.$mono`。

## 目的

新規確保ポインタの不変条件（`noalias`）を LLVM オプティマイザへ正確に伝えてプログラム全体のロード／ストア最適化を促進するとともに、定数文字列連結・長さ専用一時連結・2 引数 `fold` における不要なヒープ確保と 2 段カリー化呼び出しを除去する。

## 着手条件と停止条件

### 着手条件
- `computations/std_option_owned` および `apps/closure_pipeline` の変更前計測値を `target/perf/PR39-before/` に保存していること。

### 停止条件
- **S1（長さ上限トラップの意味論保持）**: `(s1 + s2).length` の確保除去において、`s1.length + s2.length` が文字列最大長（または WASM ヒープ上限 `LATIN1_FITS_LIMITED`）を超える異常入力で従来発生していた `AllocationFailure` トラップが消えてしまう場合（必ず同じ上限比較ガードを残すこと！上限以内が証明されるかガードを通過した場合のみ確保を省く）。
- **S2（評価順序と副作用の保持）**: `f() + g()` の `.length` 簡約で `f()` と `g()` の評価順序や所有権解放順序が変わる場合。
- **S3**: `@tz.realloc`（既存領域と同じアドレスを返しうる）に誤って無条件 `noalias` を付けて不正な最適化を誘発する場合（`noalias` は新規確保 `@tz.alloc` の戻り値に限定するか、LLVM 仕様に厳密に従うこと）。

## 現状と計測

1. **`heap-native.ll` の属性欠落**:
   - `src/runtime/heap-small-native.ll:7` は `define internal noalias ptr @tz.alloc(i64 %size) nounwind allockind("alloc,uninitialized") allocsize(0)` を持つが、既定の `src/runtime/heap-native.ll:5` は `define internal ptr @tz.alloc(i64 %size) nounwind` となっており、`@tz.alloc` がインライン化されない箇所で既存ポインタとの非エイリアス証明が切れている。
2. **`computations/std_option_owned`**:
   - `Some ("hello" + " world")` と `(text + "!").length` で 1 反復あたり 2 回の文字列ヒープ確保・コピー・`free` が走り、`0.0190 ms` vs Rust `0.0019 ms` となっている。
3. **`Array.fold` / `Array.fold_owned` の 2 段カリー化**:
   - `apps.ll`（lines 3604–3609）で確認されたとおり、`std/Array.tz` の `fold` ループは各要素で `%v15 = call %tz.closure %v13(i64 %v11, ...)` と `%v20 = call i64 %v18(Item %v16, ...)` の 2 段間接呼び出しを生成しており、インライン化が飽和した関数や `-O0` / `--backend fast` で大きなオーバーヘッドになる。

## 変えてはいけない意味

- 文字列最大長・WASM メモリ上限超過時のトラップ発生条件とトラップ種別。
- 式評価順序（左から右）および一時値の Drop 順序。
- `sh scripts/check-runtime-includes.sh` のランタイム断片整合性と WASM インポート集合。

## 仕様

### 前提とする他チケットのインターフェース
- `PR01` / `PM06`: 所有権に基づく非エイリアス条件と一時連結フレーム最適化。
- `PR27` / `PR34`: `prepare_known_call(closure, arity)` による多引数クロージャの直接呼び出し機構。

### 後続に提供するインターフェース
- 全ターゲット共通の `@tz.alloc` `noalias` 保証と、ゼロ確保の文字列リテラル連結・2 引数 `fold` 展開。

## 設計

1. **`@tz.alloc` への `noalias` 付与**:
   - `heap-native.ll`・`heap-wasm.ll`・`heap-wasm64.ll`・`heap-wasm-threads.ll`・`heap-host.ll`・`heap-counting.ll` の `@tz.alloc` 定義の戻り値に `noalias` を付与する（`@tz.alloc` は常に新規の非重複ブロックを返すかトラップするため 100% 健全）。
2. **文字列リテラル連結の定数畳み込みと `.length` 確保除去**:
   - フロントエンド定数畳み込み（または LLVM 出力段）で `"lit1" + "lit2"` を単一の静的リテラル `"lit1lit2"` に結合する。
   - `TypedExpr` の `(a + b).length`（`a + b` が他に移動・借用されない純粋な長さ取得）では、`a` と `b` を評価して上限検査（`a.len + b.len` が最大長および WASM 上限以内）を行った後、バッファ確保と `memcpy` を行わずに `a`・`b` を通常どおり Drop して `a.len + b.len` を返す（`PM06` の `StringLength` 畳み込みの拡張確認を含む）。
3. **`Array.fold` / `Array.fold_owned` の直接展開**:
   - `Array.__sort_with_value`（`PR34`）と同様に、`Array.fold` / `Array.fold_owned`（または内部組み込み `Array.__fold`）に対して呼び出し側で既知の 2 引数ラムダ・関数が渡された場合、`apply_value` 2 段カリー化ではなく `emit_borrowed_call` による 1 回の `fastcc` 直接呼び出し（さらに小ラムダは完全インライン展開）へ下降させる。

## 実装手順

1. **変更**: `src/runtime/heap-*.ll`。**内容**: `@tz.alloc` 戻り値へ `noalias` を付与する。**確認**: `sh scripts/check-runtime-includes.sh` および `node scripts/slot.mjs -- cargo nextest run --locked --test suite_codegen`。
2. **変更**: `src/llvm.rs`, `src/llvm/emitter_expr.rs`, `std/Array.tz`。**内容**: リテラル文字列連結畳み込み・`(a + b).length` 確保除去・`Array.fold` 直接呼び出しを実装する。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib -E 'test(/string|array/)'`。

## テスト計画

- `"hello" + " world"` が静的リテラルになり確保回数 0 回であること、および `(s + "!").length` がヒープ確保 0 回で正しい長さを返し、かつ巨大文字列同士の `(huge1 + huge2).length`（WASM メモリ上限超過）では従来どおり `AllocationFailure` トラップになることを `tests/strings.rs` / `tests/wasm_memory.mjs` で検証する。
- キャプチャあり・キャプチャなしの 2 引数クロージャを渡した `Array.fold` / `Array.fold_owned` で部分適用クロージャ確保が 0 回であることを検証する。

## ドキュメント

- `docs/benchmarks.md` の `computations/std_option_owned`・`apps/closure_pipeline` の計測値と解説を更新する。

## 受け入れ条件

- [x] `computations/std_option_owned` のウォールタイムが `0.0190 ms` から `0.003 ms` 以下へ短縮されること。
- [x] `apps/closure_pipeline` のウォールタイムが改善し、全ホスト・WASM テストスイートが通過すること。

## 落とし穴

- `heap-wasm.ll` / `heap-wasm64.ll` には `with_wasm_heap_limit` や `.unlocked` 文字列置換が依存する行があるため（`PM05` 参照）、置換対象の行テキストを崩さないよう既存の `wasm_heap_limit_lines_are_unique` 単体テストで必ず確認すること。

## 対象外

- 任意のループを跨ぐ一般的な文字列ビルダー自動変換（明示的な `ByteWriter` / `String.join` の領域）。

## 決定事項

- **D1（既定案）**: WASM での `(a + b).length` 確保除去では、既存の `@tz.string.latin1_fits` / UTF-16 サイズ上限ガードと同一の比較式を通すことで境界トラップ互換性を 100% 維持する。
