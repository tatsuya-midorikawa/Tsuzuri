# PR31: wasm32 で詰め物のある記述子の再読み込みが統合されず境界検査が残る問題

| 項目 | 内容 |
| --- | --- |
| ID | PR31 |
| 分類 | 実行速度（WebAssembly の境界検査除去・ロード統合） |
| 優先度 | P3（wasm32 で `ref Vec`・`ref` の record の欄の配列を読むホットループに効く。native は影響なし） |
| 規模 | S |
| 依存 | [PR09](PR09-collection-length-nonnegative-facts.md) |
| 後続 | – |
| 関連 | [PR10](PR10-bounds-check-assert-mask-and-field-length.md), [PR03](PR03-zero-cost-abstractions.md) |
| 状態 | done |
| 起票 | 2026-12-07（PR09 の検証で、wasm32 の `ref Vec<ubyte>` の読み出しだけ `-O3` で境界検査が残ることから起票） |
| 承認 | 不要（意味論・トラップ・ABI を変えない内部 LLVM IR の形の変更） |
| 改善する劣位 | wasm32 では `%tz.array`・`%tz.vec`・`%tz.string` がポインター（4 バイト）の後に 4 バイトの詰め物を持つため、LLVM の `InstCombine` が `load %tz.vec, ptr %p` を欄ごとの読み出しに分割しない。`Vec.length` の組み込みが（引数の昇格の後に）読む `load i64` と、添字の経路が読む集成体の再読み込みが別の値のままになり、`pos <= Vec.length v - 4` の内側の `v[pos]`〜`v[pos + 3]` の境界検査が残る |
| 主な影響ファイル | `src/llvm/emitter_expr.rs`（`read_operand`・場所の読み出し）, `src/llvm_bulk.rs`（`Vec` の組み込み）, `tests/bounds_checks.rs` |
| 計測対象 | `tests/bounds_checks.rs` の `LENGTH_GUARDED` の `vec4`（wasm32 `-O3` の IR と asm）、`ref Vec`・`ref` record の欄を読むバイト列カーネル（wasm32 `-O3`） |

## 現状

- PR09 の `llvm_removes_the_checks_that_a_guarded_length_covers` は、native では `vec4` の 4 つの境界検査が消えることを確かめるが、wasm32 では 4 つとも残る（同じテストが例外として扱っている）。
- 同じ形の `ref string`（`text2`）は wasm32 でも消える。`.length` と添字の両方が同じ型の集成体 `load %tz.string` を読み、GVN が 2 つを 1 つにまとめるため。
- `vec4` では、`Vec.length` の組み込みの `load %tz.vec, ptr %arg0` が inline と引数の昇格の後に `load i64`（欄 1 だけ）になり、呼び出し元の添字の経路の `load %tz.vec` とは型が違うので GVN が転送しない。`InstCombine` の `unpackLoadToAggregate` は詰め物のある構造体のロードを分割しない（詰め物が undef である知識を失わないため）。
- PR09 で境界検査の箇所（`checked_element_pointer`）にも長さの事実を書いて試したが、効果はなかった。原因は事実の欠如ではなく、2 つの読み出しが同じ値だと LLVM が知らないことにある。

## 仕様（案）

- メモリ上の記述子（`ref` の引数・record の欄・`Vec` の組み込み）から長さだけ・データポインターだけを読む箇所を、集成体の `load` + `extractvalue` ではなく、欄の GEP と `load i64`／`load ptr` で出す（どちらの読み出しも同じ形になり、GVN がまとめられる）。または、集成体を読む箇所をすべて欄ごとの読み出しに揃える。
- PR01 の TBAA・`!nonnull`・scoped alias の付与（`src/llvm_facts.rs` の `access`・`provenance`）が新しい読み出しの形を扱えることを確かめる。
- 意味論（値・トラップの有無と位置・評価順序・所有権）は変えない。native の生成コードを悪化させない。

## 受け入れ条件

- [x] wasm32 `-O3` で `vec4` の境界検査が消え、`tests/bounds_checks.rs` の wasm32 の例外を外せる。
- [x] native と WASM（`-O0`／`-O3`）の既存テストが通り、IR が決定的である。
- [x] native の `benchmarks/length_facts`・`benchmarks/bounds_shapes` に退行がない。

## 実装サマリー

- **フロントエンド外 `Vec` 記述子ロードのフィールド単位スカラー化**:
  - `src/llvm/emitter_expr.rs`: メモリ常駐 `%tz.vec` プレース（`ref Vec<T>`・`ref mut Vec<T>`・レコード内 `Vec<T>` フィールド・`alloca` スロット）に対する添字参照（`emit_expression_mode`・`emit_place` の `indexed_vec_slot`）、`.length`（`TypedExprKind::Length`）、`unchecked_vec_at`、および直接呼び出しの `Vec.length`・`Vec.capacity`・`Vec.is_empty` を、パディングを含む 24 バイト集成体 `load %tz.vec` ではなく `getelementptr inbounds %tz.vec, ptr ..., i32 0, i32 0/1/2` ＋ スカラー `load ptr`／`load i64` として生成するよう統一。`Vec.length` と `.length` が同一の 2 命令スカラー GEP ロードを生成するため、CGSCC 前段の `EarlyCSE`／`ConstraintElimination` でもレコード内 `Vec` フィールドのロード統合が成立する。
  - `src/llvm_bulk.rs`: `VecLength`・`VecCapacity`・`VecIsEmpty`・`VecClone`・`VecPushMut`・`VecAt`・`VecGet`・`VecView`・`VecAsSlice`・`VecAtMut` のメモリ常駐 `%tz.vec` 読み取りをフィールド単位の GEP ＋ スカラーロードへ統一。
- **エイリアス・プロヴェナンス解析の拡張（`src/llvm_facts.rs`）**:
  - `Origin` に `VecParamData`・`VecFieldData`・`VecNestedData` を追加し、`%tz.vec` のフィールド 0（`data` ポインタ）GEP 経由の `load ptr` に対して、既存の集成体ロード経路と同等のスコープ付き `!alias.scope`・`!noalias`・スカラー要素 `!tbaa` を保持しつつ、空 `Vec` の `null` データポインタに誤って `!nonnull` を付与しない閉じた文法を維持。
- **検証・計測**:
  - `tests/bounds_checks.rs`: フロントエンドの範囲証明が意図的に残す `ref Vec<ubyte>`・`ref mut Vec<ubyte>`・`ref Packet`（`Vec<ubyte>` および `[ubyte]` フィールド）の 4 バイト合成カーネルについて、Clang `-O3`（native および `wasm32`）で全 4 件の `@llvm.trap()` が消去され、WebAssembly アセンブリで単一の `i64.load` ＋ `i64.load32_u` へ LoadCombine 結合されること、および `-O0`／`-O3` 実行値の一致を検証する `wasm32_unifies_scalar_vec_and_record_field_descriptor_loads` を追加。
  - 64 KiB × 200 反復の `ref Vec<ubyte>` ＋ `ref Packet` 4 バイト合成カーネル（`wasm32 -O3`、Node.js V8 交互 11 回計測）で中央値 **67.28 ms → 36.64 ms（−45.5%、1.84×）**、最小値 **66.59 ms → 36.28 ms**（`.wasm` サイズ 4,484 → 4,171 B）を確認。`benchmarks/length_facts`・`benchmarks/bounds_shapes` の native `-O3` 生成オブジェクトおよび実行時間に退行なし。
