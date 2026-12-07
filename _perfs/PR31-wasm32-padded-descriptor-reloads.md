# PR31: wasm32 で詰め物のある記述子の再読み込みが統合されず境界検査が残る問題

| 項目 | 内容 |
| --- | --- |
| ID | PR31 |
| 分類 | 実行速度（WebAssembly の境界検査除去・ロード統合） |
| 優先度 | P3（wasm32 で `ref Vec`・`ref` の record の欄の配列を読むホットループに効く。native は影響なし） |
| 規模 | S |
| 依存 | [PR09](_completed/PR09-collection-length-nonnegative-facts.md) |
| 後続 | – |
| 関連 | [PR10](_completed/PR10-bounds-check-assert-mask-and-field-length.md), [PR03](_completed/PR03-zero-cost-abstractions.md) |
| 状態 | todo |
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

- [ ] wasm32 `-O3` で `vec4` の境界検査が消え、`tests/bounds_checks.rs` の wasm32 の例外を外せる。
- [ ] native と WASM（`-O0`／`-O3`）の既存テストが通り、IR が決定的である。
- [ ] native の `benchmarks/length_facts`・`benchmarks/bounds_shapes` に退行がない。
