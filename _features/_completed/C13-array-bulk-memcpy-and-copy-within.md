# C13: `Array.blit`・`Array.fill` の `memcpy`/`memset` 直接下降と同一配列内コピー `Array.copy_within`

| 項目 | 内容 |
| --- | --- |
| ID | C13 |
| 優先度 | P1（大量バイト／数値バッファ操作・LZ 展開・リングバッファ等の基本性能とコード簡潔さに直結） |
| 規模 | M |
| 依存 | [C04](C04-bulk-array-api.md), [C08](C08-mutable-slices.md) |
| 後続 | – |
| 関連 | [D18](D18-unaligned-byte-word-load-store.md), [PR09](../../_perfs/_completed/PR09-collection-length-nonnegative-facts.md) |
| 状態 | done |
| 起票 | 2026-12-06（`roc-deflate` を参考にした DEFLATE 実装と `libdeflate` v1.25 の比較検証から起票） |
| 承認 | 委任で決定（2026-12-07。`Array.copy_within` の引数順は `source_index target_index count values`、LZ77 向けの重複繰り返しコピーは含めない。「実装と検証」の決定 1〜7） |
| 改善する劣位 | 現行の `std/Array.tz` の `Array.blit`・`Array.fill` は Tsuzuri の `while` 要素ループであり、同一配列内の部分コピー（`memmove` 相当や LZ 一致展開）は標準 API が存在せず自前ループ／SIMD 書出しが必要になる |
| 主な影響ファイル | `std/Array.tz`, `src/check.rs`, `src/check/builtins.rs`, `src/llvm.rs`, `src/llvm_bulk.rs`, `src/polymorph.rs`, `src/effects.rs`, `src/pinned_rules.rs`, `src/capabilities.rs`, `src/ownership/call_facts.rs`, `tests/array_bulk.rs`, `tests/mutable_slices.rs`, `tests/std_argument_order.rs`, `tests/features.mjs`, `docs/language.md`, `docs/architecture.md` |

## 目的

1. `std/Array.tz` の `Array.blit`（互いに素な配列間コピー）と `Array.fill`（一定値埋め）について、`Copy` かつ平たい要素型（`Drop` なし・ヒープ所有なし）の場合は組み込み経由で `@llvm.memcpy`／`@llvm.memset`（0 埋めまたは 1 バイト要素）へ直接下降し、`-O0`〜`-O3` および WASM（`memory.copy` / `memory.fill`）のすべてで最速のバルク操作にする。
2. 同一の排他スライス `ref mut ['a..]` 内で領域が重なりうるコピーを行う `Array.copy_within`（`memmove` 相当）を標準ライブラリへ追加する。

## 現状

- `std/Array.tz` の `Array.fill`（1731 行）および `Array.blit`（1750 行）は、`while offset < count do Array.write ...` による Tsuzuri 側の逐次ループ実装になっている。
- LLVM `-O3` が単純なケースでループイディオム認識に成功することもあるが、`-O0`・WASM・複雑な周囲条件や境界検査が残る場合は要素ごとのループになりやすい。
- 同一配列内での部分コピー（`memmove` 相当）が `std/Array.tz` にない。`Array.blit` は `ref ['a]` と `ref mut ['a..]` を別引数で取るため、同一配列の共有借用と排他借用を同時に渡すと `E1014` で拒否される。
- 今回の DEFLATE 実装では、Stored ブロックのバルクコピー・Huffman デコード表の倍増コピー（`table[0..<n]` → `table[n..<2n]`）・Inflate の LZ77 一致コピーをすべて自前コード（`Bytes.tz` の `copy_bytes`・`copy_match`、`Inflate.tz` の `double_table`）で書く必要があった。

## 仕様（案）

- 標準ライブラリ規約（D-59: 書き込み先の排他スライスを最後の引数）に従う：
  - 既存 `Array.blit :: Copy<'a> => own i64 -> own i64 -> own i64 -> ref ['a] -> ref mut ['a..] -> unit`（境界検査・トラップ条件は現行どおり維持。平たい `Copy` 型で `@llvm.memcpy` を発行し、非平たい `Copy` 型は既存の複製・旧要素解放ループを保つ）。
  - 既存 `Array.fill :: Copy<'a> => own i64 -> own i64 -> own 'a -> ref mut ['a..] -> unit`（1 バイト型および 0 値埋めは `@llvm.memset`、その他平たい型は連続ストア、非平たい `Copy` 型は従来ループ）。
  - → 実装では、`blit`・`fill` の範囲の違反は従来どおり std の `assert`（`TrapKind::Assert`、`assertion failed`）のまま変えない。「0 値埋め」は、`i16`〜`i128` の整数型（文字・`f16`・固定小数点を含む）と `f32`・`f64` の値のビットがすべて 0 のとき（`-0.0` は含まない）とした。
  - 新規 `Array.copy_within :: Copy<'a> => own i64 -> own i64 -> own i64 -> ref mut ['a..] -> unit`
    - 引数順: `source_index` → `target_index` → `count` → `values`（`Array.blit` の `source_index target_index count` と同一順序）。
    - 境界検査: `count >= 0 && source_index >= 0 && target_index >= 0 && source_index <= values.length - count && target_index <= values.length - count`（違反は `TrapKind::BoundsCheck`）。
    - 重なり（`source_index < target_index < source_index + count` 等）があっても `memmove` と同一の意味（元区間 `[source_index, source_index + count)` のスナップショットを `[target_index, target_index + count)` へ書き込む）を保証する。
    - 平たい `Copy` 型は `@llvm.memmove` へ直接下降し、非平たい `Copy` 型は重なり方向に応じて昇順／降順で複製・旧要素解放を行う。
- （任意検討・着手時に判断）LZ77 系の「書き込みながら先頭を繰り返す重複コピー」（`target_index > source_index` で前から 1 バイトずつ書いた結果と等価）は、`memmove` と意味論が異なるため `copy_within` に混ぜず、必要なら別名（例: `Bytes.copy_overlapping`）として [D18](D18-unaligned-byte-word-load-store.md) 側で検討する。→ 含めない（委任で決定。「実装と検証」の決定 6）。

## 設計

1. `src/check/builtins.rs` に内部高速経路用の組み込み（`Array.__blit`・`Array.__fill`・`Array.__copy_within`、あるいは `Array.copy_within`）を追加する。→ `Array.__blit`・`Array.__fill`・`Array.__copy_within` を足し、結果を「書き込んだか」の `bool` にした。std の 3 関数はこれを呼び、`false` のときだけ従来の `Array.write` のループで書く（委任で決定。「実装と検証」の決定 1）。
2. `src/llvm/emitter_builtins.rs` で要素型が平たい `Copy` 型（`!ty.needs_drop(module)` かつ借用・所有バッファなし）か判定し、該当するときのみ `@llvm.memcpy.p0.p0.i64` / `@llvm.memmove.p0.p0.i64` / `@llvm.memset.p0.i64` を発行する。該当しない `Copy` 型（例: `[i64]` を要素とする配列）は要素単位の複製＋旧要素解放へフォールバックする。→ 配列の組み込みの下降は `src/llvm.rs` の `emit_typed_builtin` にあるので、そこから `src/llvm_bulk.rs` の `array_bulk_write` を呼ぶ。平たい型の判定は `!needs_drop && !carries_loans`。wasm32 では長さの型が `i32`（`@llvm.memcpy.p0.p0.i32` など）。
3. 借用追跡（A31、`src/ownership/call_facts.rs`）では、`Array.blit`・`Array.fill`・`Array.copy_within` が書き込む要素の借用をターゲット所有者に正しく残すことを保つ。→ 組み込みは借用を持つ要素型を書かないので `store_seed` に入れず、借用を持つ要素は std の本体に残る `Array.write` のループが書く（書き込みの事実は本体から従来どおり求まる）。
4. `docs/language.md`・`Tsuzuri-Reference`・`tests/std_argument_order.rs` を更新する。

## テスト計画

- `Array.blit`・`Array.fill`・`Array.copy_within` の境界テスト（`count = 0`、前方重なり、後方重なり、同一位置 `source_index == target_index`、範囲外・負の添字・オーバーフロー誘発でのトラップ）を native・WASM の `-O0`・`-O3` で検証する。
- 非平たい `Copy` 型（`[[i64]]` や借用を持つレコード）に対する `blit`・`fill`・`copy_within` で二重解放・リーク・ダングリング借用が起きないことを ASan 含め確認する。
- 平たい型（`ubyte`, `i32u`, `i64`, `f64`）の LLVM IR に `@llvm.memcpy`／`@llvm.memmove`／`@llvm.memset` が出力されることを確認する。

## 受け入れ条件

- [x] `Array.copy_within` が重なりを含む全ケースで `memmove` と一致し、範囲外・負数で確実にトラップする。
- [x] 平たい `Copy` 型の `Array.blit`・`Array.fill`・`Array.copy_within` が `@llvm.memcpy`／`@llvm.memset`／`@llvm.memmove` へ下降する（`fill` は 1 バイトの要素と 0 の値が `@llvm.memset`、ほかの値は格納のループ。仕様のとおり）。
- [x] 非平たい `Copy` 型および借用を含む要素型でもメモリ安全性と A31 の借用規則が完全に保たれる。
- [x] `tests/std_argument_order.rs`・`docs/language.md`・`Tsuzuri-Reference` が更新・通過している（`docs/language.md` は章のファイル `docs/language/*.md` を直し、`node scripts/gen-docs.mjs` で組み立てる）。

## 対象外

- 非 `Copy` 要素型の `copy_within`（要素の複製ができないため対象外）。
- 境界検査のない `unsafe` メモリコピー API。

## 実装と検証（2026-12-07）

### 実装

- `std/Array.tz`: `Array.fill`・`Array.blit` は従来の `assert` のあとに非公開の組み込み `Array.__fill`・`Array.__blit` を呼び、`false` が返ったときだけ従来の `Array.write` のループで書く。新しい公開関数 `Array.copy_within :: Copy<'a> => own i64 -> own i64 -> own i64 -> ref mut ['a..] -> unit`（`@complexity O(n)`・`@since 0.1.0`・doc-test 付き）は `Array.__copy_within` を呼び、`false` のときは `target_index < source_index` なら昇順、それ以外は降順に `Array.write` で複製する（同じ位置なら何もしない）。
- 組み込み `Builtin::ArrayBlit`・`ArrayFill`・`ArrayCopyWithin`（`Array.__blit :: i64 -> i64 -> i64 -> ref ['a] -> ref mut ['a..] -> bool`、`Array.__fill :: i64 -> i64 -> ref 'a -> ref mut ['a..] -> bool`、`Array.__copy_within :: i64 -> i64 -> i64 -> ref mut ['a..] -> bool`、どれも `Copy<'a>`）を `src/check.rs`・`src/check/builtins.rs`（`ALL`・`name`・`scheme`、`Array.write` の隣）に足した。`src/polymorph.rs` の `Checker::builtin` が std の `Array` モジュールの外からの参照を `E1022`（`private_std_primitive`）で拒否する。効果の表は `Array.write` と同じ B4（トラップあり）、`pinned_rules` は `Escaping`、`capabilities::PRIVATE_WITHOUT_CAPABILITY` に 3 つを足した（53 → 56）。
- 下降は `src/llvm.rs` の `emit_typed_builtin` から `src/llvm_bulk.rs` の `array_bulk_write`。両方の範囲を符号なしの `count <= length` と `start <= length - count` で検査し（`TrapKind::BoundsCheck`）、要素型が `needs_drop` でも `carries_loans` でもなければ、`blit` は `vector_copy_slots`（`pub(super)` にした）の `llvm.memcpy`、`copy_within` は同じく `llvm.memmove`、`fill` は新しい `fill_slots`（`i8` の要素は値の `llvm.memset`、`i16`〜`i128` と `float`・`double` はビットが 0 なら `llvm.memset`、それ以外は格納のループ）で書いて `true` を返す。`llvm.memset` は新しい `memset_bytes` が出し、wasm32 では長さの型が `i32`。ほかの要素型は検査のあと `false` を返す。PR12 などは `vector_copy_slots`・`fill_slots`・`memset_bytes` をそのまま使える。
- `src/ownership/call_facts.rs`: `store_seed` の監査の一覧に、3 つの組み込みが借用を持つ値を書かないこと（借用を持つ要素型は断り、std のループの `Array.write` が書く）を足した。`store_seed` 自体は変えていない。

### 決定（委任で決定）

1. **組み込みは「書き込んだか」を返し、std の本体に従来のループを残す。** 平たい型かどうかは特殊化した要素型で決まるので、コード生成が `true`（バイト列で書いた）か `false`（何もしない）を選び、`false` のときだけ std のループが書く。これで (a) `blit`・`fill` の `assert` とその順序、(b) 平たくない要素の複製と旧要素の drop、(c) A31 の書き込みの事実（所有権検査は本体の `Array.write` から求める）がすべて従来のまま残る。組み込みを書き込みの種（`store_seed`）にする案は、種の表が「参照の先の要素」を表せず、`ref ['a]` の引数そのものを種にすると複写元の借用まで書き込み先の所有者に残り、`blit_then_write_source` のような正しいプログラムを拒むので採らなかった。`-O0` でも呼び出しが `true` を返してループは走らず、`-O3` ではインライン化のあとでループが消える。
2. **平たい型は `!needs_drop && !carries_loans`。** チケットの「`!ty.needs_drop` かつ借用・所有バッファなし」をそのまま型の述語にした。`needs_drop` でない型の `clone_value` は値そのもので、旧要素の drop も何もしないので、バイト列の複写・格納は要素ごとの複製・drop・格納と同じ結果になる。参照・関数など借用を持つ要素は、書き込みの事実を保つためにループへ回す。
3. **組み込みは std の `Array` モジュールに閉じる（`E1022`）。** `bool` を返す契約は std の内部のもので、利用者は `Array.blit`・`fill`・`copy_within` を使えばよい（`Os.__*`・`Net.__*` などと同じ扱い）。
4. **`copy_within` の範囲の違反は `BoundsCheck`、`blit`・`fill` は従来の `Assert`。** `copy_within` は仕様（案）のとおり組み込みの検査がそのまま範囲の検査になる。`blit`・`fill` は既存の振る舞い（`assertion failed`）を変えない。組み込みは呼び出し元の検査に頼らず常に範囲を検査する（`blit`・`fill` では `assert` の後なので失敗しない）。
5. **`fill` の値は `ref 'a` で組み込みへ渡す。** `own 'a` にすると、組み込みのあとでループも値を使うので、平たくない要素（`[i64]` など）では呼び出しごとに余分な複製と drop が 1 回増える。
6. **LZ77 の重なりを繰り返す複写は含めない。** `memmove` と意味が異なり、同じ名前に混ぜると誤用を招く。必要なら [D18](D18-unaligned-byte-word-load-store.md) 側で別の名前にする。
7. **`fill` の `memset` は 1 バイトの要素と 0 のビットの数値だけ。** `bool`（LLVM の `i1`）・レコード・タプル・`i128` 以外の幅の整数などは格納のループにした（`i1` のメモリ上の表現をバイト値で書かないため。`-O2` 以上では LLVM のループイディオム認識が定数の値をさらに `memset` にできる）。

### 既存のテストの変更

- `tests/mutable_slices.rs` の `writes_that_main_rejects_keep_their_diagnostics` は `std/Array.tz` の中の診断の行番号を固定しているので、`blit` の後ろに `copy_within` を足した 37 行だけ行番号を進めた（2003 → 2040、2084 → 2121、2098 → 2135。診断の種類と列は同じ）。

### 検証

- `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`: 通過。
- `cargo nextest run --locked --lib`: 829 件通過（`E1022` の検査を足したあとの 2 回目は、機械の負荷で時間切れになった `driver::test_runner::tests::runner_rejects_malformed_indices_and_reaps_timed_out_children` の 1 件だけ失敗し、単独の再実行で通過）。
- `cargo nextest run --locked --no-fail-fast --test suite_stdlib --test suite_ownership --test suite_types --test suite_codegen`: 1,419 件中 1,418 件通過。失敗の 1 件は `main` でもこの機械で失敗する `gpu_spirv::integer_kernels_match_the_reference_on_a_vulkan_device`（G71）。足したテストは `array_bulk::copy_within_takes_the_slice_last_and_copy_elements`（型・引数順・`E1005`・`E1003`・`E1014`・非公開の組み込みの `E1022`）、`array_bulk::bulk_writers_lower_plain_elements_to_memory_intrinsics`（native と wasm32 の IR で `llvm.memcpy`・`memmove`・`memset` の宣言が 1 つずつ、`i64`・`ubyte`・タプルの本体、`f64` の 0 の判定、`bool`・タプルの `fill` の格納のループ、`[i64]`・関数の要素が `false` を返して何も書かないこと、IR の決定性）、`mutable_slices::writes_that_store_nothing_new_stay_accepted` の 2 例（借用の要素と借用を捕捉した関数の `copy_within`）、`std_argument_order` の 2 例（新しい順とパイプライン）。`effects_alloc_conservative` のコーパスは新しい fixture で `Array.copy_within` を含む。
- `cargo nextest run --locked --features fast-backend --test fast_backend_ops --test fast_backend`: 19 件通過。`tsuzuri run --backend fast` でも 3 関数の例の結果が LLVM のバックエンドと一致した。
- `node tests/features.mjs target/debug/tsuzuri array_copy`（新しい suite と `tests/fixtures/array_copy/Main.tz`）: 441 件が native・WASM の `-O0`・`-O3` で通過し、`TSUZURI_ASAN=1` の native でも通過した。要素は `i64`・`ubyte`・`i32u`・`f64`（`+0.0`・`-0.0` を含む）・`bool`・数値のレコード・`i128`（ここまで平たい型）・`[i64]`・配列を持つレコード・関数（平たくない型）の 10 種。`copy_within` は空の配列・長さ 0・全体・同じ位置・前方と後方の重なり・重ならない範囲・長さ 64、`fill` は 0 の値・0 でない値・`-0.0`、`blit` は空・全体・部分、さらに先頭からでないスライス上の 3 関数と借用の要素。期待値は JavaScript で元の添字を動かす模型（`copy_within` は書く前に複写元を写し取る `memmove` の意味）から求めた。トラップは 66 件（負の個数・負の添字・末尾の外・`i64` の最大値での溢れ・空の配列）を native と WASM で確かめ、wasm32 の `--trap-info` で種類も照合した（`copy_within` は `index out of bounds`、`fill`・`blit` は `assertion failed`）。IR の検査（`inspect`）で、平たい型の本体の `llvm.memmove`・`memcpy`・`memset` と、平たくない型の本体が `ret i1 false` だけで `llvm.mem*` を持たないことを確かめた。
- `node tests/features.mjs target/debug/tsuzuri in_place_writes`（85 件）・`mutable_slices`（49 件）: native・WASM の `-O0`・`-O3` で通過（A31 の既存の例）。
- `TSUZURI_CLANG=$(brew --prefix llvm)/bin/clang target/debug/tsuzuri test --doc std --filter Array -O0`・`-O3`: どちらも 156 件通過（`copy_within#1` を含む）。
- `TSUZURI_BIN=target/debug/tsuzuri node scripts/gen-docs.mjs --check`・`node scripts/check-cli-docs.mjs`: 通過。
- WebAssembly: fixture の wasm32 の IR を `-O0` で Clang（`-mbulk-memory`）に通し、`memory.copy`（15 箇所）・`memory.fill`（5 箇所）になり、`memcpy` などの呼び出しがないことを確かめた。
- 性能（Apple M1 Max、Homebrew Clang 23.1.1、他の作業と共有した機械、`tsuzuri bench --samples 11` の中央値）: C13 前の std の本体（`assert` と `Array.write` のループ）を同じプログラムに写した関数と新しい関数を、同じ大きさ・同じ添字の列で比べた。`-O0` では `blit`（`i64`、65,536 要素）296.9 µs → 8.85 µs、`fill`（`ubyte`、65,536 要素）240.3 µs → 0.93 µs、`fill`（`i64`、4,096 要素、0 でない値の格納のループ）14.6 µs → 4.07 µs、`copy_within`（`ubyte`、65,536 要素、3 要素ずらし）306.9 µs → 0.96 µs、64 要素では `blit` 268.8 → 23.7 ns・`fill` 218.7 → 17.8 ns・`copy_within` 299.5 → 20.8 ns。`-O3` では LLVM のループイディオム認識が旧ループも `memcpy`・`memset`・`memmove` にするので差は誤差の範囲（`blit` 65,536 要素 9.12 µs と 9.04 µs、`fill` 65,536 byte 1.026 µs と 1.029 µs など）で、64 byte の `copy_within` だけ 6.56 ns → 1.82 ns だった。

### 文書

- `docs/language/05-control-and-expressions.md`（配列の API とその場の更新、`copy_within` の意味とトラップ、まとめての書き込みの経路）、`docs/language/03-types-and-memory.md`（A31 の書き込みの事実）、`docs/language/07-diagnostics.md`（`E1022` の非公開の組み込み）、`docs/architecture/03-frontend-and-types.md`（排他配列ビュー）、`docs/architecture/02-build-cache-and-platform.md`（組み込みの引数の順）。`docs/language.md`・`docs/architecture.md` は `node scripts/gen-docs.mjs` で組み立てる（Array の計算量の表を含む）。
- Tsuzuri-Reference: `docs/stdlib/collections/array.md`（`copy_within` の節・一覧・引数の順序・計算量の生成ブロック）、`docs/ownership/borrowing.md`（排他スライスの API の表）。
