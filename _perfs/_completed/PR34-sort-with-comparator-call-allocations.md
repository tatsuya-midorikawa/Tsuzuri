# PR34: 比較関数を渡す安定整列（`Array.sort_with`・`sort_by`・`Vec.sort_with`）が比較の呼び出しごとにヒープ確保する

| 項目 | 内容 |
| --- | --- |
| ID | PR34 |
| 分類 | 実行速度・確保数（比較関数の呼び出しの下降） |
| 優先度 | P2（比較関数を渡す整列は、比較 1 回あたり約 1 回の確保で、1000 要素で約 1 万回の余分な確保になる） |
| 規模 | S〜M |
| 依存 | – |
| 後続 | – |
| 関連 | [D28](../../_features/_completed/D28-json-zero-alloc-byte-pull-reader-and-dup-key-fastpath.md), [PB33](../PB33-on-demand-closure-adapters.md) |
| 状態 | done |
| 起票 | 2026-12-07（D28 の実装で、`Json.parse` の重複キー検査に組み込みの `Array.__sort_with` を使うと 1000 キーで 14,866 回確保・約 152 µs となり、独自のマージソートに切り替えた調査から起票） |
| 承認 | 不要（整列の結果・安定性・比較の回数と順序・トラップを変えない内部の下降の変更） |
| 改善する劣位 | `src/llvm_bulk.rs` の `stable_array_sort` が比較関数を呼ぶたびに、環境か `ref` の要素を複製してヒープ確保する。8 要素の `i64` の整列で 15 回（288 バイト）確保し、期待される 3 回（入力の配列、`stable_array_sort` の複製、作業用の領域）を大きく超える |
| 主な影響ファイル | `src/llvm_bulk.rs`, `src/llvm.rs`, `src/llvm/emitter_expr.rs`, `src/call_specialization.rs`, `src/check.rs`, `src/check/builtins.rs`, `src/capabilities.rs`, `src/effects.rs`, `src/pinned_rules.rs`, `std/Array.tz`, `tests/arrays.rs`, `tests/vec.rs`, `docs/architecture/02-build-cache-and-platform.md`, `docs/architecture/04-ownership-and-lowering.md` |
| 計測対象 | `Alloc.since` による確保数、1000 要素の `i64` と文字列のキーの整列（native `-O3`・WASM `-O3`） |

## 目的

比較関数を渡す安定整列の確保数を、比較の回数によらず入力の大きさに見合う一定の回数（入力の複製と作業用の領域）にし、整列の速度を上げる。

## 現状

- 再現（native `-O3`、`Alloc.since`）: `Array.__sort_with (\l r -> if deref r < deref l then 1i64 else 0i64) (new [i64](8, \i -> 8 - i))` は 15 回（288 バイト）確保する。期待は 3 回。
- 捕捉した `ref Vec<(string * i64)>` で補助関数を呼ぶ比較関数では、同じ 8 要素で 32 回確保する。
- D28 の 1000 キーの重複キー検査に使うと、約 11,800 回（比較 1 回あたり約 1.2 回）の余分な確保になった。D28 はこれを避けて `std/Json.tz` に独自のマージソート（`key_order`）を書いた。

## 仕様（案）

- `stable_array_sort` の比較関数の呼び出し（クロージャの呼び出しの下降）が呼び出しごとに何を複製しているかを特定し、環境と `ref` の要素を複製せずに渡す。
- 整列の結果・安定性・比較の回数と順序・比較関数のトラップの伝わり方は変えない。

## テスト計画

- `Alloc.since` で、1000 要素の `i64` の `Array.sort_with` の確保が入力の複製と作業用の領域の分（入力の外で 2 回）だけであることを、native と WASM の `-O0`／`-O3` で検証する。
- 環境を捕捉する比較関数・文字列のキーの比較関数でも、確保数が比較の回数に比例しないことを検証する。
- 安定性（等しいキーの元の順序）と、比較関数がトラップしたときの振る舞いが変わらないことを検証する。

## 受け入れ条件

- [x] 比較関数を渡す整列の確保数が、比較の回数によらず一定になる。
- [x] 結果・安定性・トラップの振る舞いが変わらず、native と WASM の全テストが通る。
- [x] 1000 要素の整列の前後の時間と確保数を計測し、記録する。

## 対象外

- 整列のアルゴリズム自体の変更（マージソートの方式・閾値）。

## 決定事項（実装時、委任で決定）

### 根本原因の特定

1. **カリー化 2 引数クロージャの逐次適用（`stable_array_sort`）**: `src/llvm_bulk.rs` の `stable_array_sort` は `Array.__sort_with` 組み込み本体として生成され、未知の `%tz.closure` に対し `apply_value` を 2 回（`left` と `right`）逐次実行していた。第 1 引数 `left`（`ref T`＝`ptr`、非即値）の適用で毎回部分適用クロージャ環境をヒープ確保し、捕捉を持つ比較関数ではさらに `@tz.apply.*` の借用分岐（`count + 1 < arity`）が `@tz.env.clone.*` で一時環境を複製して直後に解放するため、比較 1 回あたり 2 確保（`Array.sort_with` の仲介クロージャ経由では 4 確保）になっていた。
2. **`Array.sort_with` の仲介クロージャ（`sort_with_borrowed`）**: `std/Array.tz` の `Array.sort_with` が `sort_with_borrowed (ref comparer)` を経由し `(\left right -> (deref comparer) (deref left) (deref right))` を生成していたため、`call_specialization` が比較関数に到達せず、特に wasm32（32 ビットポインタで `i64` が即値捕捉不可）では非捕捉比較関数でも比較ごとにヒープ確保が発生していた。
3. **`BorrowOperand` 呼び出しでの特殊化バイパス（`comparison_call`）**: `Array.sort_by`（`key_order` 内の `Array.__sort_with (\left right -> ...) (indices keys.length)`）や一時配列リテラルを渡す呼び出しは `TypedExprKind::BorrowOperand` を含み、`src/llvm/emitter_expr.rs` の `comparison_call` 経路がコールバック特殊化と `borrowed_call` を一切行っていなかった。
4. **`ref mut` スライス引数による特殊化抑止（`may_mutate`）**: `Vec.sort_with` → `sort_view_with` → `Array.sort_in_place_with` および `Vec.sort_withr` → `sort_view_by` → `insertion_by` / `merge_by` で、不変ローカル関数値 `comparison` の後続に `ref mut ['a..]` 引数があるため `may_mutate` が真となり、特殊化および借用呼び出しが遮断され、`Vec.insertion_by` / `merge_by` では比較ごとに `@tz.closure.clone` まで発行されていた。

### 採用方針

- **D1 `%tz.closure.desc` レイアウト維持**: PM02 で固定された `%tz.closure = { ptr, ptr }` および `%tz.closure.desc = { ptr, ptr, ptr }`（DWARF・LLDB・`tests/closure_representation.rs`・`llvm_split`・`llvm_dedup` の契約）は一切変更しない。
- **D2 組み込み `Array.__sort_with_value`（`Builtin::ArraySortWith`）の追加と直接特殊化**: `Copy<'a> => ('a -> 'a -> i64) -> ref ['a] -> ['a]` を受け取る内部組み込み `Array.__sort_with_value` を追加し、`std/Array.tz` の `Array.sort_with` から `sort_with_borrowed` を廃止して直接委譲する。`call_specialization::non_escaping` に `ArraySortBy` / `ArraySortWith` の第 0 引数を登録し、`emitter_expr.rs` で `prepare_known_call(comparator, 2)` が成功した場合は `stable_array_sort` を借用直接呼び出しで生成する（1 引数カリー化ファクトリ等の非飽和関数値は従来どおり動的フォールバックへ分岐）。`Copy + Drop` 要素には `clone_value` を適用し、NaN 末尾規則・安定性・トラップ伝播を完全維持する。
- **D3 `comparison_call` の特殊化対応と `closure_unaffected_by` 導入**: `comparison_call` に `borrowed_call` とコールバック特殊化（`stack_closure` + LIFO 解放）を追加し、`Array.sort_by`（`key_order`）や一時配列引数でも特殊化を有効化する。また、`FunctionEmitter::closure_unaffected_by` により、後続引数で参照されない不変ローカル関数値（`!mutated_locals && !mentions_local`）および先に捕捉をスタック退避する一時クロージャについては、後続の `ref mut` 引数による不要な特殊化抑止・`@tz.closure.clone` を解消する（`opt_callee_replaced` のような可変ローカル関数値は従来どおり保護）。
- **D4 借用部分適用の一時環境複製除去**: `src/llvm.rs` の `closure_wrappers` で `count + 1 < arity` の借用分岐では `@tz.env.clone` + `@tz.free` の一時ヒープ往復を行わず、`%env` から各捕捉を直接複製して次の環境を構築する。

## 検証・計測結果

### テスト結果（2026-12-08）

- `cargo fmt --all -- --check`: 本チケット変更ファイルすべて差分なし（ベース `train/batch-4-wave-2` の無関係ファイル `src/control.rs:1588` のみ既存差分あり、本コミットでは未変更）。
- `node scripts/slot.mjs -- cargo clippy --workspace --all-targets -- -D warnings`: 警告 0 件で通過。
- `node scripts/slot.mjs -- cargo nextest run --locked --lib -E 'test(capabilities) | test(pure_rules) | test(effects) | test(closure)'`: 30/30 通過。
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib --test suite_codegen -E 'test(array) | test(vec) | test(sort) | test(closure) | test(call_specialization)'`: `closure_representation`・`call_specialization` 全件通過。
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib --test suite_codegen -E 'test(array) | test(vec) | test(sort)'`: **76/76 通過**（新規回帰テスト `arrays::sort_with_and_sort_by_do_not_allocate_per_comparison`・`arrays::sort_with_comparator_traps_propagate_on_native_and_wasm`・`vec::vec_sort_with_and_sort_withr_do_not_allocate_per_comparison`・`vec::vec_sort_with_comparator_traps_propagate` を含む、native / wasm32 × `-O0` / `-O3` 全通過）。
- `node tests/features.mjs target/debug/tsuzuri.exe array_bulk`（20 ケース、native/WASM O0/O3、`live == 0`・WASM 無インポート）および `vec`（15 ケース、native/WASM O0/O3）: 全件通過。

### 1,000 要素整列の前後計測（2026-12-08、Windows x64 / Node.js v26.13.0 V8）

同一入力（疑似乱数 `i64` 1,000 要素、および `Vec<(string * i64)>` 1,000 要素の文字列キー `key_<k>_<i>`）・同一条件で変更前後のバイナリを交互に 5 回実行した中央値（`Alloc.since` は `--allocator counting`、時間は既定アロケータで計測。`-O0` の確保数も `-O3` と完全一致）。

#### Native `-O3`（Windows x64、5 回交互実行の中央値）

| 種目（1,000 要素） | 変更前 確保数 | 変更後 確保数 | 変更前 時間 (µs/op) | 変更後 時間 (µs/op) | 倍率 |
| --- | ---: | ---: | ---: | ---: | ---: |
| `Array.__sort_with`（`i64`） | 8,730 | **2** | 320.7 | **21.3** | **15.0×** |
| `Array.sort_with`（`i64`） | 17,459 | **2** | 606.7 | **20.8** | **29.1×** |
| `Array.__sort_with`（`ref Vec<(string * i64)>` 捕捉・文字列キー） | 17,411 | **2** | 639.2 | **71.1** | **9.0×** |
| `Array.sort_with`（`ref Vec<(string * i64)>` 捕捉・文字列キー） | 34,820 | **2** | 1,224.0 | **72.0** | **17.0×** |
| `Array.sort_by`（文字列キー；射影 1,000 + 構造 5） | 18,414 | **1,005** | 723.1 | **121.0** | **6.0×** |
| `Vec.sort_with`（`i64`） | 17,459 | **2** | 617.3 | **25.6** | **24.1×** |
| `Vec.sort_withr`（`Vec<string>`・インプレース） | 12,423 | **0** | – | – | – |

#### WebAssembly (`wasm32`) `-O3`（Node.js V8、5 試行の中央値）

| 種目（1,000 要素） | 変更前 確保数 | 変更後 確保数 | 変更前 時間 (µs/op) | 変更後 時間 (µs/op) | 倍率 |
| --- | ---: | ---: | ---: | ---: | ---: |
| `Array.__sort_with`（`i64`） | 8,730 | **2** | 66.0 | **23.0** | **2.9×** |
| `Array.sort_with`（`i64`） | 26,187 | **2** | 148.7 | **22.9** | **6.5×** |
| `Array.__sort_with`（`ref Vec<(string * i64)>` 捕捉・文字列キー） | 17,411 | **2** | 169.7 | **66.4** | **2.6×** |
| `Array.sort_with`（`ref Vec<(string * i64)>` 捕捉・文字列キー） | 34,820 | **2** | 247.6 | **69.9** | **3.5×** |
| `Array.sort_by`（文字列キー；射影 1,000 + 構造 5） | 18,414 | **1,005** | 168.1 | **60.6** | **2.8×** |
| `Vec.sort_with`（`i64`） | 26,187 | **2** | 177.4 | **23.2** | **7.6×** |
| `Vec.sort_withr`（`Vec<string>`・インプレース） | 12,423 | **0** | – | – | – |

### 変更ファイル一覧

- `src/check.rs`, `src/check/builtins.rs`, `src/capabilities.rs`, `src/effects.rs`, `src/pinned_rules.rs`
- `src/call_specialization.rs`, `src/llvm.rs`, `src/llvm_bulk.rs`, `src/llvm/emitter_expr.rs`
- `std/Array.tz`
- `tests/arrays.rs`, `tests/vec.rs`
- `docs/architecture/02-build-cache-and-platform.md`, `docs/architecture/04-ownership-and-lowering.md`
- `_perfs/_completed/PR34-sort-with-comparator-call-allocations.md`（`_perfs/` から移動）

※ 共有合成ファイル（`_perfs/README.md`・`docs/architecture.md`・`docs/benchmarks.md` 等）はバッチトレイン Phase 2 で一括更新する。
