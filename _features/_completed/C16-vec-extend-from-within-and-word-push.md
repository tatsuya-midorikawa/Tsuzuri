# C16: `Vec` の自己履歴コピー `Vec.extend_from_within` と `Vec<ubyte>` へのワード直接追記

| 項目 | 内容 |
| --- | --- |
| ID | C16 |
| 優先度 | P1（出力上限のゼロ埋め配列確保を不要にし、圧縮・伸長・バイナリシリアライザを `Vec<ubyte>` の未初期化スペア容量へ安全に直書きできる） |
| 規模 | M |
| 依存 | [C02](C02-growable-vec.md), [C14](C14-vec-bulk-extend-and-slice-views.md), [D18](D18-unaligned-byte-word-load-store.md) |
| 後続 | – |
| 関連 | [C13](C13-array-bulk-memcpy-and-copy-within.md), [PR13](../../_perfs/_completed/PR13-zero-init-array-calloc-and-memset.md), [D24](../D24-branchless-select-and-periodic-repeat-copy.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-deflate` を参考にした DEFLATE 実装の出力バッファ設計と [C14](C14-vec-bulk-extend-and-slice-views.md)・[D18](D18-unaligned-byte-word-load-store.md) の境界分析から起票） |
| 承認 | 委任で決定（公開 API 名と配置先は下の「決定事項」の D1・D2。`Vec.resize` は D8 で対象外） |
| 改善する劣位 | `Vec<ubyte>` に対して同一バッファ内の過去領域を末尾へ複写する手段（借用規則で `as_slice` と `extend_slice` を併用不能）と、64-bit ビットバッファ等を 1 回の容量検査でスペア容量へ直接書き込む手段がない |
| 主な影響ファイル | `std/Vec.tz`, `src/check.rs`, `src/check/builtins.rs`, `src/llvm.rs`, `src/llvm_bulk.rs`, `src/ownership/call_facts.rs`, `src/effects.rs`, `src/pinned_rules.rs`, `src/polymorph.rs`, `src/capabilities.rs`, `tests/vec.rs`, `tests/bytes.rs`, `tests/vec_dotnet.rs`, `tests/std_argument_order.rs`, `tests/features.mjs`, `docs/language.md`, `docs/architecture.md` |

## 目的

`unsafe` な `set_len` や未初期化メモリの露出を一切導入することなく、`Vec<'a>`（特に `Vec<ubyte>`）の未初期化スペア容量 `[length ..< capacity]` を 100% メモリ安全に活用する以下のプリミティブを提供する。

1. 同じ `Vec` の初期化済み領域 `[start ..< start + count]` を末尾へ一括追記する **`Vec.extend_from_within`**（LZ77 伸長向けの距離繰り返しコピーと `Vec.resize` は D8 で対象外）。
2. `ref mut Vec<ubyte>` の末尾スペア容量へ 16/32/64-bit 整数をリトル／ビッグエンディアンで 1 回の容量検査＋単一非整列 `store` で追記するワード書き込み API。

## 現状

- `libdeflate`（C）や `roc-deflate`（`List.with_capacity`）は、未初期化の動的バッファへ直接出力を書き込むため、出力バッファ全体の事前ゼロ初期化コストが一切かからない。
- 一方 Tsuzuri では、[C14](C14-vec-bulk-extend-and-slice-views.md)（`Vec.extend_slice`・`as_slice`・`as_mut_slice`）と [D18](D18-unaligned-byte-word-load-store.md)（`Bytes.store_u64_le`）が入っても、なお次の 2 つの壁が残る：
  1. **借用規則による自己参照追記の禁止**: `Vec.extend_slice (ref (Vec.as_slice (ref v))[start ..< start + count]) (ref mut v)` は、`v` の共有借用と排他借用が同時に生存するため `E1014` でコンパイルエラーになる。その結果、DEFLATE 伸長（`Inflate`）のバックリファレンス複写を `Vec<ubyte>` 上で行うには 1 バイトずつ `let b = v[src]; Vec.push b (ref mut v)` を回すしかない。
  2. **ワードフラッシュ時の 8 回 `push` または事前ゼロ埋め**: `BlockOut` で 64-bit ビットバッファを `Vec<ubyte>` に吐き出す際、`Bytes.store_u64_le` は初期化済みスライス `ref mut [ubyte..]` しか受け取れないため、8 回 `Vec.push` を呼ぶか、`[ubyte; 8]` 一時配列を作って `extend_slice` するか、あるいは最初に最大サイズ（Silesia `mozilla` で 50 MB）の `[ubyte]` を確保してゼロ埋めする必要があった。
- 照合（着手時、委任で訂正）: D18 の `Bytes.load_*`・`store_*` は std のファイルを持たない組み込みのモジュール `Bytes` の公開の組み込み（`src/check/builtins.rs` の `Builtin::bytes_word`、下降は `src/llvm/emitter_builtins.rs` の `bytes_word_access`）で、`std/Bytes.tz` は存在しない。起票時の「`std/Bytes.tz`（D18）」の前提は誤りで、D2 のとおり組み込みの配置に合わせた。

## 仕様

すべて標準ライブラリ規約（D-59: 対象 `Vec` を最後の引数）に従う：

1. **同一 `Vec` 内の範囲追記**:
   - `Vec.extend_from_within :: Copy<'a> => own i64 -> own i64 -> ref mut Vec<'a> -> unit`（std の公開関数。本体は非公開の組み込み `Vec.__extend_from_within`。D1）
     - 引数順は `(start, count, values)`（`Array.sub` / `String.sub` の `first count subject` と統一）。
     - `start < 0 || count < 0 || start + count > values.length`（オーバーフロー含む）のときは何も書き換えずに `TrapKind::BoundsCheck` でトラップする（検査は和を作らない符号なし比較。D3）。
     - `count == 0` なら（`start == values.length` を含め有効範囲検査通過後）何もしない。
     - 必要なら `values` の容量を拡張した**後に**、拡張後の自身のデータポインタ `ptr + start` から `ptr + length` へ `count` 要素を複写し（コピー元 `[start, start + count)` とコピー先 `[length, length + count)` は互いに素なので、`needs_drop` でない `Copy` 型は単一の `@llvm.memcpy`。借用含有 `Copy` 型でも同一 `Vec` 内の複製なので A31 の所有者借用集合は不変）、`length += count` する。
   - （起票時に「あわせて検討」とした `Vec.resize` と `Bytes.extend_lz_match` は対象外。D8）
2. **`Vec<ubyte>` へのエンディアン指定ワード追記**:
   - 配置先は [D18](D18-unaligned-byte-word-load-store.md) と同じ組み込みのモジュール `Bytes`（D2）: `Bytes.push_u16_le`・`push_u16_be :: i16u -> ref mut Vec<ubyte> -> unit`、`push_u32_le`・`push_u32_be :: i32u -> …`、`push_u64_le`・`push_u64_be :: i64u -> …`（値の型は `store_*` と同じ幅の符号なし整数）。
   - 下降: `len + W <= cap` のホットパス（事前 `Vec.with_capacity` 済み）では分岐 1 回＋`store i{16,32,64} ..., align 1` 1 命令＋`len + W` ストア 1 命令のみにインライン展開し、容量不足のスローパスのみ成長ヘルパー（`reallocate_vector`、`@tz.realloc`）を呼ぶ。

## 決定事項（実装時、委任で決定）

- D1: **`Vec.extend_from_within` は非公開の組み込み `Vec.__extend_from_within` と std の公開関数**（C14 の `extend_slice` → `__extend_slice` と同じ形）。理由: 設計 3 のとおり doc テスト・`@complexity`・`@since` を std に置け（`Vec` は `tests/std_tags.rs` の TAGGED）、`tests/vec_dotnet.rs` の公開関数の表と `E1022` の非公開の検査にそのまま乗る。`-O0` の呼び出しが 1 段追加されるが、一括の複製なので無視でき、`-O3` ではインライン展開される。
- D2: **ワード追記は組み込みのモジュール `Bytes` の公開の組み込み `Bytes.push_u{16,32,64}_{le,be}`**（`std/Bytes.tz` は作らない）。理由: D18 の決定 1 が `Bytes` を std のファイルを持たない組み込みのモジュールにし、std の公開のラッパーは `-O0` の呼び出しを 1 段追加し `E1022` の仕組みも要るとして避けた。追記はホットパスの関数なので同じ理由が強く当てはまる。`Vec` に置く案は、`Vec<ubyte>` 専用の関数を要素の型変数を持つ `Vec` に混ぜることになるので採らない。値の型は `store_*` と同じ幅の符号なし整数（起票時の例の `own i64u` は `u64` の場合）。組み込みの判別は `Builtin::bytes_push`（幅・バイト順）で、D18 の `bytes_word`（読み書きだけ）は変えない（lane 2 の PR15 が読み書きの下降を変えるため）。
- D3: **範囲の検査は `start <=u length && count <=u length - start` の論理積を 1 回の `guard`（`BoundsCheck`）**。`Vec.__splice` と同じ 2 つの符号なし比較で、負の `start`・`count` は大きな符号なしの値として検査に失敗し、`start + count` を作らないので折り返さない。検査はすべての引数の評価の後、何かを変える前。`count == 0` は検査の後で何もしない（容量も変えない）。
- D4: **容量の規則は両方とも `grow_vector`（.NET の `AddRange`: 2 倍、空なら 4、それでも不足なら必要な長さ）**。`push` の倍々の規則（`reserve_vector`）ではなく、複数要素の追記である `extend_slice` と同じにした。`grow_vector` の再確保の部分を `reallocate_vector` に切り出し、追記はそれを容量不足の側だけで呼ぶ（既存の組み込みの IR は 1 byte も変わらない）。新しい長さの `i64` 溢れは、符号なしの比較でどの容量より大きくなって再確保の側へ入り、`allocation_size` が `AllocationSize` でトラップするので、ホットパスに別の溢れの検査を置かない。
- D5: **`memcpy` の条件は `needs_drop` でないこと**（`__extend_slice` と同じ）。借用を持つが破棄の要らない要素（`ref i64` など）もビットの複製で正しいので `memcpy`、破棄の要る `Copy` 要素（`[i64]` など）は要素ごとの `clone_value`。
- D6: **A31 の種は追加しない**。`__extend_from_within` は同じ `Vec` の要素を複製するだけで持ち主の借用の集合は変わらず、`push_*` は整数しか格納しない。`store_seed` の監査のコメントに両方を記録した。
- D7: **効果**: `__extend_from_within` は B38（`alloc`＋範囲の `trap`）、`push_*` は `Vec.push_mut` と同じ B6（`alloc` だけ。確保の大きさのトラップは資源の枯渇で `trap` に数えない）。`push_*` は `@no_trap`・`@no_copy`・`@terminates` の関数から呼べ、`@no_alloc` は `E1031`。
- D8: **`Vec.resize` と `Bytes.extend_lz_match` は追加しない**。どちらも受け入れ条件にない。`resize` の値埋めは、このチケットが避けたい事前の初期化そのもので、2 つの壁のどちらも解かない。重複する LZ77 の一致（`distance < length`）は、[D24](../D24-branchless-select-and-periodic-repeat-copy.md) が `Bytes.copy_within_repeat`（と `Vec` 版の `Bytes.extend_repeat_within`）として SIMD の周期展開つきで計画している。それまでは `extend_from_within` を最大 `distance` 個ずつ繰り返して呼べば正しい（文書と `tests/fixtures/vec_extend_words` の `lz_expand` に書いた）。
- D9: **.NET との対応**: `tests/vec_dotnet.rs` の `MEMBERS` に `AddRange(GetRange(Int32, Int32))` の行（`extend_from_within`）を追加した（一時の `List<T>` を作らない同じ操作）。

## 設計

（実装は「決定事項」のとおり。起票時の案から、`std/Bytes.tz` を使わない点と、下降を `src/llvm_bulk.rs` に置いた点を直した）

1. `src/check.rs`・`src/check/builtins.rs` に `VecExtendFromWithin` および `BytesPushU{16,32,64}{Le,Be}` を追加し、下降は `src/llvm_bulk.rs`（`vector_builtin` の腕と `bytes_push`。`grow_vector`・`reallocate_vector` と同じモジュール）に置く。
2. 容量を拡張するケースで、**必ず `realloc` 完了後の新しいベースポインタから `src = new_ptr + start` を計算する**（`realloc` 前のポインタを握らないこと。ASan で強制検証）。
3. `std/Vec.tz` に公開関数・doc-test・`@complexity` を追加し、`tests/std_argument_order.rs`（`Bytes` の対象に `Vec<ubyte>` を含める）・`docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- `Vec.extend_from_within`:
  - 容量内の追記（`Alloc.count == 0`）と、**容量を超えて `realloc`（バッファ移動）が必ず発生する追記**の両方を ASan 有効下でテストし、解放済み旧バッファ参照が絶対に起きないことを検証する。
  - 境界値（`count == 0`、`start == len && count == 0`、`start < 0`、`count < 0`、`start + count > len`、`start + count` の `i64` オーバーフロー）を native / WASM の `-O0`・`-O3` で検証する。
  - `Copy` だが参照を含む要素型（例: `Vec<ref i64>`）で A31 の借用追跡が健全に保たれることを確認する。
- `push_u{16,32,64}_{le,be}`:
  - 非整列長さ（1, 2, 3, 5, 7 バイト時点）からの追記、容量境界ぴったり／1 バイト超過で `realloc` が走る境界、および [D18](D18-unaligned-byte-word-load-store.md) の `load_u*` での読み戻し一致を全 5 ホスト＋WASM で検証する。

## 受け入れ条件

- [x] `Vec.extend_from_within` が `realloc` 発生時を含め全境界で安全に動作し、平たい `Copy` 型で `@llvm.memcpy` に下降する。
- [x] `Vec<ubyte>` への 16/32/64-bit LE/BE 追記が容量確保済みホットパスで確保 0 回・単一非整列ストアに下降する。
- [x] 未初期化メモリが読み取られる経路が一切なく、ASan・`tests/std_argument_order.rs`・native / WASM 全テストが通過する（手元は macOS arm64 と wasm32。IR はどの native のターゲットでも同じで、ほかのホストの native と wasm32 の実行は CI の `cargo nextest`（`tests/vec.rs`・`tests/bytes.rs`）で確かめる。`features.mjs` の `vec_extend_words` と wasm64 はどのワークフローでも実行されない（[G74](../G74-features-suites-not-run-in-ci.md)）。ワークスペース全体の `cargo nextest` はバッチトレインの統合ブランチで実行した）。
- [x] `docs/language.md`・`Tsuzuri-Reference` が更新されている（`docs/language.md` は章のファイルを直し、生成はバッチトレインの統合で行う）。

## 対象外

- 利用者に未初期化スライスを生のまま渡す API や `unsafe set_len`。
- `Vec.resize` と、重複する LZ77 の一致を 1 回で展開する関数（D8。[D24](../D24-branchless-select-and-periodic-repeat-copy.md)）。

## 実装と検証（2026-12-07）

### 実装

- 組み込み（`src/check.rs`・`src/check/builtins.rs`）: `VecExtendFromWithin`（`Vec.__extend_from_within :: Copy<'a> => i64 -> i64 -> ref mut Vec<'a> -> unit`、`VecAtMut` の後）と `BytesPushU16Le`〜`BytesPushU64Be`（`Bytes.push_uN_xx :: iNu -> ref mut Vec<ubyte> -> unit`、`BytesStoreU64Be` の後）。`Builtin::bytes_push` が幅とバイト順を返し、型スキームと下降が読む。効果（`src/effects.rs`: B38 と B6）、W19（`src/pinned_rules.rs`: Escaping）、非公開の検査（`src/polymorph.rs`: `E1022`、メッセージに `Vec.extend_from_within`）、能力のない非公開の組み込み（`src/capabilities.rs`、63 → 64）、A31 の監査のコメント（`src/ownership/call_facts.rs`）。
- 下降（`src/llvm_bulk.rs`、振り分けは `src/llvm.rs` の `emit_builtin`・`emit_typed_builtin`）: `__extend_from_within` は D3 の 1 回の検査の後に `grow_vector`、拡張後の記述子の `extractvalue …, 0` から複製元と複製先の `getelementptr` を作り、`vector_copy_slots`（`llvm.memcpy`）か `clone_slots`。`bytes_push` は `add i64 length, W`・`icmp ule i64 required, capacity` で分岐し、容量が不足する側は `reallocate_vector` と記述子全体の格納、合流の `phi ptr` の先で語の `store iN …, align 1`（`_be` は `@llvm.bswap.iN` の後）と長さの欄（`getelementptr inbounds %tz.vec, ptr %arg1, i32 0, i32 1`）への `store i64` だけ。`grow_vector` から `reallocate_vector` を切り出した（既存の組み込みの命令列は同じ）。
- std（`std/Vec.tz`）: `extend_from_within`（`@complexity amortized O(m), worst O(n + m)`・`@since 0.1.0`・`@see Vec.extend_slice`・doc テスト）。モジュールの冒頭のコメントにも追記した。

### 検証

- `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`、`cargo clippy --workspace --all-targets -- -D warnings`: 通過。
- `cargo nextest run --locked --lib`: 834 件通過（1 件は既定で skip。`every_builtin_has_a_verdict`・`builtin_classification_covers_every_production_variant`・`every_private_builtin_is_classified`・`honors_the_exact_specialization_limit` を含む）。
- `cargo nextest run --locked --test suite_stdlib`: 258 件通過（追加 7 件）。`tests/vec.rs` の 3 件: 借用と型の規則（前の引数が同じ `Vec` を読む形・パイプライン・`count == 0` の受理、パイプラインで後ろの引数が読む形・生きているスライスと要素の参照・`i32` の位置・共有参照の `E1014`/`E1003`、`string` の要素の `E1005`、`Vec<ref i64>` の受理と、複製の後も `x` の代入が `E1014`・`x` より長く生きると `E1013`、`@no_copy @terminates` の受理と `@no_alloc`・`@no_trap` の `E1031`）、IR（検査の 4 命令が最初の分岐の前、`@tz.realloc` → 拡張後の記述子の `phi` → その `extractvalue …, 0` を基にした複製元の `getelementptr` の順、`llvm.memcpy` 1 回・`memmove`/`tz.alloc`/`tz.free` なし、native と wasm32 で決定的、std の関数が組み込みを呼ぶ）、確保の回数（native・wasm32 の `-O0`/`-O3`: 容量内は確保 0 回、容量超えは 1 回ごとに `realloc` 1 回で容量 4 → 8 → 16、`Vec<[i64]>` は要素ごとに 1 回）。`tests/bytes.rs` の 4 件: 型（6 関数 × パイプライン・`let mut` をそのまま渡す形・前の引数が読む形、`@no_trap @no_copy @terminates` の受理）、拒否（引数の取り違え・幅の違う値・符号付きの値・共有参照・`Vec<i8>`・配列・パイプラインで読む形・生きているスライス・`@no_alloc`・未知の関数）、IR（入口は比較 1 回、合流の後は語と長さの 2 回のストアだけ、再確保は 1 回、`_be` だけ `llvm.bswap`、native と wasm32 で同じ本体）、確保の回数（容量 29 に 1 バイトと 6 語で確保 0 回・`load_*` で読み戻し一致、容量 15 で 2 語目だけ `realloc` 1 回・容量 30）。`std_argument_order::the_builtins_take_the_subject_last` は `Bytes` の対象に `Vec<ubyte>` を追加して 6 関数も検査する。`vec_dotnet` は表の行と `E1022` の 1 行を追加した。
- `cargo nextest run --locked --test suite_types effects_alloc_conservative:: capabilities:: effects_alloc:: effects_trap:: effects_summary::`: 69 件通過（新しい fixture がコーパスに入り、`Vec.extend_from_within` の実例になる）。
- `node tests/features.mjs target/debug/tsuzuri vec_extend_words`（新しい suite と `tests/fixtures/vec_extend_words/Main.tz`）: 967 件と trap 33 件が native（macOS arm64）・WASM（wasm32）の `-O0`・`-O3` で通過し、確保の追跡（`live == 0`）と WASM のインポートなしも確かめた。期待値はすべて JavaScript の参照模型（要素の配列、`push_mut` と `AddRange` の容量の規則、語のバイト）から求めた。長さ 0・1・3・4・8 のすべての範囲 × 容量 0・長さちょうど・16、全体の倍化 6 回、`Vec<[i64]>`（複製への書き込みが元に影響しない）、`Vec<ref i64>`、LZ77 の展開（距離 1〜16 × 長さ 0〜258 を 1 バイトずつの参照定義と照合）、6 種の語 × 開始の長さ 0・1・2・3・5・7 × 1 語・3 語 × 容量ちょうど・1 バイト不足・0 のチェックサムと容量、`load_*` での読み戻し、6 種の混在。trap は負・長さ超え・和の超過・`i64` の両端（`[1, max]`・`[max, 1]`・`[min, 0]`・`[0, min]`・`[max, max]`）を容量 5 と 16 で、空の `Vec` で、入れ子・参照・LZ77 の手前への参照で確かめ、種類は `index out of bounds`。
- ASan: 同じ suite を `TSUZURI_ASAN=1` で通した（967 件）。容量が長さちょうどの範囲はすべて再確保し、ASan の `realloc` は常に移動して旧ブロックを隔離する。対照として、複製元を再確保の前の記述子から取るように下降を壊したコンパイラでは、`AddressSanitizer: heap-use-after-free … in tz.builtin.Vec.__extend_from_within.i64` で異常終了することを確かめた（ASan なしでも期待値の不一致で失敗した）。
- 既存の suite: `vec`（15 件）・`vec_views`（69 件）・`bytes`（392 件）通過。`TSUZURI_CLANG=$(brew --prefix llvm)/bin/clang target/debug/tsuzuri test --doc std --filter Vec`: `-O0`・`-O3` で 74 件通過。
- wasm64（Node.js 24 が要る）と Linux・Windows・x86-64 macOS は手元で実行していない。IR はどの native のターゲットでも同じで、ほかのホストの native と wasm32 の実行は CI の `cargo nextest`（`tests/vec.rs`・`tests/bytes.rs`）が確かめる。`features.mjs` の `vec_extend_words` と wasm64 はどのワークフローでも実行されない（[G74](../G74-features-suites-not-run-in-ci.md)）。

### 生成コード（`-O3`）

- AArch64（`tsuzuri build --emit object -O3`、局所の `Vec` への `push_u64_le` のループ）: ループの本体は `add x22, x22, #0x8`・`cmp x22, x20`・`b.ls` と `str x23, [x0, x23, lsl #3]` だけで、長さはレジスターに残り、長さのストアも除去される。`ref mut Vec<ubyte>` の引数を取る関数（`noinline` にして Homebrew Clang 23 の `-O3` で単独に出した）では、`add x25, x23, #4`・`cmp x25, x8`・`b.ls` の後に `rev w9, w22`・`str w9, [x0, x23]`（語）・`str x25, [x19, #8]`（長さ）で、データの番地と容量はレジスターに残る（関数の `ref mut` の仮引数は `noalias` で出力される）。x86-64 でも同じ関数が `cmpq %rcx, %r12`・`jbe` と `bswapl`・`movl %edx, -4(%rax,%r12)`・`movq %r12, 8(%rbx)` になる。wasm32 では語のストアは `i32.store 0:p2align=0` 1 回だが、`Vec` の 3 つの欄を反復ごとに再読み込みする。
- `extend_from_within` の 16 バイトの後方参照のループ（局所の `Vec`）: 範囲の検査は LLVM が消し、`add x22, x23, #0x10`・`cmp x22, x20`・`b.ls` と `ldur q0, [x8, #-0x10]`・`str q0, [x8]`（16 バイトの `memcpy` が 1 組のロード・ストア）になる。

### 計測（Apple M1 Max、Apple Clang 21、dev のコンパイラ。生成コードはコンパイラのビルドの種類に依らない）

`tsuzuri bench --samples 11 --allocs` の中央値。計測中は同じ機械でほかの 2 つの lane のビルドが動いていた（load average 約 110）。出力は 64 KiB で、どれも容量（または配列）を最初に 1 回だけ確保する（`alloc_calls 1`）。結果が同じことは同じプログラムの `test` で native・wasm32 について確かめた。

| 処理（64 KiB） | `-O0` | `-O3` |
| --- | --- | --- |
| 2048 バイトのリテラルの後、距離 64・長さ 16 の一致を `extend_from_within` | 58.8 µs | 13.7 µs |
| 同じ一致を 1 バイトずつ `v[i]` と `Vec.push_mut` | 379.2 µs | 43.0 µs |
| 距離 1024・長さ 258 の一致を `extend_from_within` | 14.1 µs | 2.02 µs |
| 同じ一致を 1 バイトずつ | 344.0 µs | 43.7 µs |
| `u64` の語 8192 個を `Bytes.push_u64_le` | 28.0 µs | 3.46 µs |
| 同じ語をシフトと 8 回の `Vec.push_mut` | 298.6 µs | 18.1 µs |
| ゼロ埋めした `[ubyte]`（`new [ubyte](n, \_ -> 0)`）と `Bytes.store_u64_le` | 239.7 µs | 2.35 µs |

`-O3` で `push_u64_le` は 8 回の `push_mut` の 5.2 倍速いが、大きさが分かっていて 64 KiB をゼロ埋めできる場合の `store_u64_le` よりは 1.5 倍遅い（追記は語ごとに容量を比べ、ゼロ埋めの書き込みはその比較を持たない）。追記の利点は、最終の大きさを知らずに書けることと、大きな出力でゼロ埋めのメモリの往復を省けることにある。性能の合否の閾値はテストに入れていない。

### 更新した文書

- `docs/language/05-control-and-expressions.md`（Vec の節に `extend_from_within`、自身を追記する方法と借用の段落、Bytes の節に 6 つの追記の関数・例・型の表・追記の項目、読み書きの効果の項目の限定）、`docs/language/03-types-and-memory.md`（A31 の数しか格納しない組み込みに `Bytes.store_*`・`Bytes.push_*`、`Vec.__extend_from_within` が借用の集合を変えないこと）、`docs/architecture/03-frontend-and-types.md`（Vec の非公開の組み込み 8 → 9 と `__extend_from_within` の下降、`reallocate_vector` と溢れの扱い、バイト列のワードの節に追記の下降）。`docs/language.md`・`docs/architecture.md` と `std` の複雑度の生成ブロックは、バッチトレインの統合で `node scripts/gen-docs.mjs` が組み立てる。
- Tsuzuri-Reference: `docs/stdlib/collections/vec.md`（要点・容量の規則の表・新しい節「自身の範囲の追記（`extend_from_within`）」・引数の順序の表・公開関数一覧（72 → 73）・複雑度の生成ブロック）、`docs/stdlib/encoding/bytes.md`（概要・要点・引数の順序・新しい節「`Vec<ubyte>` への追記」・関数一覧（12 → 18）・効果と属性・生成コード・関連項目）、`docs/stdlib/conventions.md`（`Bytes` の行）、`docs/index.md`（`Bytes` の説明）。`check-docs.mjs` で 4 ページ（16 例、native の `-O0`/`-O3` で 30 回の実行、生成ブロック 1 つ）が通過。

### 変更したファイル

- コンパイラ: `src/check.rs`、`src/check/builtins.rs`、`src/effects.rs`、`src/pinned_rules.rs`、`src/polymorph.rs`、`src/capabilities.rs`、`src/ownership/call_facts.rs`、`src/llvm.rs`、`src/llvm_bulk.rs`
- std: `std/Vec.tz`
- テスト: `tests/vec.rs`、`tests/bytes.rs`、`tests/vec_dotnet.rs`、`tests/std_argument_order.rs`、`tests/features.mjs`、`tests/fixtures/vec_extend_words/Main.tz`（新規）
- 文書: `docs/language/03-types-and-memory.md`、`docs/language/05-control-and-expressions.md`、`docs/architecture/03-frontend-and-types.md`
- チケット: `_features/C16-vec-extend-from-within-and-word-push.md`（`_features/_completed/` へ移動）
