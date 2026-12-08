# PR25: 不変配列 `[T]`・文字列および `frozen` 共有参照配下の `!invariant.load` 付与（関数呼び出し越しの再ロード除去）

| 項目 | 内容 |
| --- | --- |
| ID | PR25 |
| 分類 | 実行速度（言語の不変性保証を活かした関数呼び出し跨ぎの LICM・CSE 強化） |
| 優先度 | P2（`@tz.realloc` や補助関数呼び出しを含む走査ループでも、不変テーブル記述子・要素のレジスタ保持とループ外ホイストを保証する） |
| 規模 | M |
| 依存 | [PR01](PR01-ownership-facts.md), ([PR16](PR16-record-field-and-byte-slice-scoped-noalias.md)), ([PR23](PR23-vec-push-hot-cold-split-and-single-check.md)) |
| 後続 | – |
| 関連 | [F10](../../_features/_completed/F10-concurrency-primitives.md), [A31](../../_features/_completed/A31-in-place-writes-keep-stored-borrows.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-regex` を参考にした正規表現エンジンの `Engine`/`Trie` テーブル参照と `src/llvm_facts.rs` 精査から起票） |
| 承認 | 不要（型と所有権から 100% 静的に不変と証明できるロードにのみ LLVM メタデータを付与する内部最適化） |
| 改善する劣位 | Scoped `noalias`（PR01 / PR16）は同一関数内のメモリアクセス対にしか効かず、ループ内に `@tz.realloc`（`Vec.push_mut` 成長経路）やアウトライン関数呼び出しが 1 つでもあると、`ref Engine` のフィールド記述子や不変配列 `[ubyte]` 要素が不変と分からず再ロードが残る |
| 主な影響ファイル | `src/llvm_facts.rs`, `src/llvm/emitter_expr.rs`, `tests/ownership_facts.rs`（または既存 PR01 テスト）, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | `Vec.push_mut` や外部ヘルパー呼び出しを伴う DFA／Trie 走査・構文解析ループの記述子再ロード数と `-O3` 実行時間（native / WASM） |

## 目的

[PR16](PR16-record-field-and-byte-slice-scoped-noalias.md)（引数・所有配列フィールド間の Scoped `!noalias`）では原理的にカバーできない **「不透明な関数呼び出し（`@tz.realloc`・アウトライン補助関数・I/O 等）を跨いだ不変データの再ロード」** を解消するため、Tsuzuri の型・所有権システムが保証する深い不変性（`Type::is_frozen` かつ共有借用／不変所有）に基づき、LLVM の **`!invariant.load !{}`**（または `llvm.invariant.start`）を健全に付与する。

## 現状

- C/C++ では `const T*` が別ポインタや `const_cast` で書き換えられうるため、コンパイラは関数呼び出しを跨いで構造体フィールドや配列要素を不変とみなせない。Rust でも `&Struct` 内部の `Vec<T>` / `Box<[T]>` のヒープ先ポインタには `readonly` / `!invariant.load` が付かない。
- 一方 Tsuzuri には `unsafe` も `const_cast` も存在せず、内部可変性（`Atomic`・`Mutex`・`RwMutex`・`SyncMap`・`Channel`・不透明ハンドル等、`!ty.is_frozen(&types)`）を持たない型 `T` の共有参照 `ref T` が生存している間、**`ref T` の構造体スロットおよびそこから到達する不変配列 `[U]`・`string`・`utf8string` の要素メモリは、プログラム内のいかなる関数呼び出し（`@tz.realloc` を含む）によっても絶対に書き換えられない**。
- しかし現在の `src/llvm_facts.rs` はこの事実を出力していないため、`tz-regex` の `Runs.find_all_runs_into` や `Dfa.ends_fast_into` のようにループ内で `Vec.push_mut` を呼ぶ関数では、プログラマが手動で `e.atable`・`e.st_nk_arr`・`t.ascii` 等を関数先頭でローカルへ束縛（SLOC 増）しない限り、マッチ記録のたびに構造体からの記述子再ロードが発生する。

## 仕様（案）

**健全性の絶対条件（1 件たりとも誤った `!invariant.load` を出さないための厳格なゲート）**：

- **注意すべき LLVM `!invariant.load` の仕様**: LLVM の `!invariant.load !{}` は「そのポインタが指すメモリ位置が、有効化されて以降**プログラム実行終了（または解放）まで二度と書き換わらない**」という強い表明である！
  - **危険な反例（絶対に `!invariant.load` を付けてはいけないケース！）**:
    - 呼び出し元で `let mut r = Record { x: 1 }; read_it (ref r); r.x = 2; read_it (ref r)` のように、**呼び出しの終了後に変更される `let mut` ローカルへの一時共有借用 `ref r`** に対して、`read_it` がインライン展開された後に `r.x` のロードに無条件の `!invariant.load` が付いていると、LLVM が `r.x = 2` のストアを跨いで古い `1` を再利用する誤最適化を起こす危険がある！
    - 同様に、`Array.write` / `ref mut [T..]` で後からインプレース変更されうる可変所有配列 `[T]` の要素もプログラム全体で不変ではない。
- **100% 健全な 2 つの手段（どちらか、または両方の安全な組み合わせを採用）**:
  1. **関数スコープ限定の `@llvm.invariant.start.p0` / `@llvm.invariant.end.p0` ペア**:
     - `frozen` な `ref T` 引数（レコード構造体サイズ `S` バイト、およびそのフィールドから取り出した `frozen` な `[U]` バッファ `len * sizeof(U)` バイト）に対し、**関数の入口で `tok = call ptr @llvm.invariant.start.p0(i64 S, ptr %p)`、すべての `ret`（および脱出経路）の直前で `call void @llvm.invariant.end.p0(ptr %tok, i64 S, ptr %p)`** を発行する！
     - これなら `read_it` が呼び出し元へインライン展開されても、不変区間は `invariant.start` から `invariant.end` の間（＝まさに Tsuzuri の共有借用が生存している期間！）に厳密に限定され、呼び出し後の `r.x = 2` と **100% 健全に両立**しつつ、ループ内の `@tz.realloc` や補助関数呼び出しを跨いで完全に LICM ホイストされる！
  2. **真に永続不変なメモリへの `!invariant.load !{}`**:
     - トップレベル `const` 静的データ（`@tz.static.*`）、および `string` / `utf8string` の文字データ領域（Tsuzuri の `string` / `utf8string` には `ref mut` スライスや要素書き換え API が一切存在せず、構築から `@tz.free` まで永続不変！ただし左オペランドを再利用する `@tz.string.append` 消費直前との順序だけ確認）には直接 `!invariant.load` を安全に付与できる。

## 設計

1. `src/llvm_facts.rs`（または `FunctionEmitter` のプロローグ／エピローグ）で、`isolated && frozen` な `ref Record` 引数スロットおよび読み出された不変フィールド配列記述子に対する `llvm.invariant.start` / `invariant.end` の効果を小規模ベンチマークと `-O3` IR で検証する（LLVM の LICM が `invariant.start` 区間内のロードを `@tz.realloc` 越しにホイストすることを確認）。
2. `@tz.static.*` 定数テーブルからのロードに `!invariant.load`（または `constant` グローバル属性の確認）を徹底する。

## テスト計画

- **最重要の健全性テスト（インライン展開後の変更）**:
  ```tsuzuri
  let mut st = State { table: [10, 20], offset: 1 }
  let a = scan_with_push (ref st) (ref mut out)
  st.offset = 2
  Array.write 0 99 (ref mut st.table)
  let b = scan_with_push (ref st) (ref mut out)
  ```
  において、`scan_with_push` が `-O3` で呼び出し元へインライン展開されても、`b` が必ず更新後の `offset = 2`・`table[0] = 99` を観測することを native / WASM / ASan で厳密に検証する！
- `scan_with_push` 単体およびインライン展開後の `-O3` 逆アセンブルで、`Vec.push_mut`（`@tz.vec.grow_one` / `@tz.realloc`）を含むループから `st.table` の記述子ロードがループ外へホイストされることを確認する。

## 受け入れ条件

- [x] 共有借用期間中のみ有効な関数スコープ不変性（`noalias.scope.decl` + `!alias.scope`/`!noalias`）および永続不変データ（`@tz.static.*`）の `!invariant.load` により、関数呼び出しを含むループから `frozen` 参照配下の記述子・要素再ロードが除去される。
- [x] 呼び出し前後に `let mut` レコードや可変配列・`Vec`・文字列（`@tz.string.append` を含む）を書き換えて再呼び出しするインライン展開テストで誤最適化が一切起きないことが検証されている。
- [x] native / WASM（`-O0` / `-O3`、ASan、`--backend fast`）の全テストが通過し、IR 出力が決定的である。

## 対象外

- 引数同士のメモリスコープ分離（[PR16](PR16-record-field-and-byte-slice-scoped-noalias.md) の範囲）。

## 実装と検証（2026-12-08）

### 設計判断（LLVM 21–23 実測に基づく選択）

1. **ペア `llvm.invariant.start` / `llvm.invariant.end` の検証結果**: Apple Clang 21 および LLVM 23 の `-O3` パイプラインと LLVM ソース（`LICM.cpp`, `EarlyCSE.cpp`, `AliasSetTracker.cpp`, `MemoryDependenceAnalysis.cpp`）を実測確認した結果、LLVM の LICM／EarlyCSE／AliasSetTracker はいずれも `!II->use_empty()`（すなわち `llvm.invariant.end` が存在するケース）で `invariant.start` を完全に無視し、`invariant.end` 付きの `invariant.start` ではループ外ホイストが 0 件であった。一方 `invariant.end` を省くとインライン展開後の呼び出し元ストアに対して不健全であり、さらに `i64 -1` サイズ指定は同一割当内の部分スライスと衝突しうる。
2. **関数スコープ限定の frozen `!alias.scope` / `!noalias`（`src/llvm_facts.rs`）**: PR01／PR16 の `llvm.experimental.noalias.scope.decl` 基盤を拡張し、`!callbacks` かつ clobber 呼び出し（純粋・メタデータ・`llvm.trap`・`musttail` 以外の `call` および `llvm.memcpy`/`memmove`/`memset`）または非根の非プライベートスタック `store` を含む関数で、ロードされる不変共有根（`ref scalar`・`ref [T]`・`ref Record` とその所有フィールドバッファ `[T]`/`Vec<T>`/`string`/`utf8string`・ネスト `Origin::Inside` バッファ・直接の `ref Vec<T>`/`ref string`/`ref utf8string`（`Utf8String.as_bytes`・`Vec.as_slice` ビュー含む）・PR20 昇格済み不変仮引数）に `!alias.scope` を、clobber 呼び出しおよび非根ストアに全不変スコープの `!noalias` を付与した。不変共有レコードは補助関数へ `ref` 渡ししてもフィールド置換されないため PR16 の `replaced` で除外しない。インライン展開時は LLVM インライナが呼び出しごとに `distinct` ドメインを複製するため、呼び出し前後の呼び出し元ストアはスコープ外（`MayAlias`）のまま保たれ 100% 健全である。また `string` は `@tz.string.append` によるインプレース拡張・ワイド化が存在するため `!invariant.load` ではなく関数スコープ不変性で扱う。
3. **静的定数 `@tz.static.*` の `!invariant.load !{}`**: `.rodata` に `private unnamed_addr constant` として配置される `@tz.static.*` グローバルおよびその `.data`／`.sub.*.data` バッファからのロードに限り、`!invariant.load !{}`（`!nonnull` と同一の空メタデータノードを共有）を付与した。

### IR・逆アセンブル・性能計測

- **対象ワークロード**: `record Engine { table: [i64], tags: [ubyte], bias: [i64], offset: i64 }` を `ref Engine` で受け取り、ループ内で `eng.table[k]`・`eng.tags[0]`・`eng.bias[k]`・`eng.offset` を参照しながら `Vec.push_mut`（`@tz.realloc` を含む）または補助関数呼び出しを実行する走査・出力ループ（`emit_all`, `scan_with_push`, `scan_with_helper`）。
- **LLVM `-O3` IR／ARM64 逆アセンブル確認**:
  - `scan_with_push`／`scan_with_helper`（Apple Clang 21 `-O3`）: `Vec.push_mut`／補助関数呼び出し直後の再ロード 3 件（`eng.table[k]`, `eng.tags[0]`, `eng.bias[k]`）が **3 → 0 件** へ削減。
  - `emit_all`（Apple Clang 21 `-O3`, `darwin-arm64`）: 関数内の ARM64 `ldr`/`ldrb` 命令数が **30 → 23 命令**、ループ本体の反復当たり再ロード 3 件が **0 件** へ削減。WASM `-O3`（LLVM 23）でもインライン展開された WASM アロケータ跨ぎの再ロード 3 件が **0 件** へ削減。
- **実行時間比較（`emit_all`、`darwin-arm64` Apple Silicon）**:
  - Native `-O3`（Apple Clang 21, `N = 10,000,000 × 2`, 7 回中央値）: **35.89 ms → 29.82 ms（-16.9%、1.20×）**（min 33.68 ms → 26.33 ms、チェックサム一致 `2437564736`）
  - WASM `-O3`（LLVM 23 + Node.js v20.19.6, `N = 500,000 × 2 × 20`, ウォームアップ後 9 回中央値）: **68.44 ms → 54.22 ms（-20.8%、1.26×）**（min 66.84 ms → 52.59 ms、チェックサム一致）
- **健全性・互換性検証**:
  - `tests/param_facts.rs`: `frozen_shared_refs_and_static_constants_emit_scoped_noalias_and_invariant_load`（native / WASM 双方の IR 陽性・陰性テストおよび決定性検証）および `frozen_ref_and_static_optimizations_are_sound_across_inlining_and_mutations`（インライン展開後の `st.offset` / `Array.write` / ネストレコード / スライス / `Vec` / `string`・`utf8string` 追記 / `musttail` 相互再帰を native `-O0`/`-O3`・WASM `-O0`/`-O3`・`--backend fast` で検証）。
  - `tests/fixtures/param_facts/Main.tz` + `tests/features.mjs`（`frozen_inline_mutation`）および AddressSanitizer（`-O0`/`-O3` `-fsanitize=address`）通過。
